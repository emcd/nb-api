//! Typed Rust interface to `nb` notebooks, implemented natively.
//!
//! Reads and writes resolve against the notebook filesystem plus
//! `.index` scans under a process-shared gate — no `nb` subprocess
//! is spawned in production code paths. Production child processes
//! are `git` (with env scrubbing) plus one `date` probe with a
//! silent fallback, and — only when a caller requests URL-import
//! conversion — one sandboxed `pandoc` exec; opt-in `EvaluateNbrc` executes caller-selected
//! rc code, which may launch commands of its own. The `nb` CLI is
//! needed only for the retained true-oracle test harness, and
//! `~/.nbrc` evaluation is opt-in (`ResolutionMode::EvaluateNbrc`,
//! off by default).
//!
//! A minimal flow creates a client, adds a note, and reads it
//! back:
//!
//! ```no_run
//! # use nb_api::{Config, NbClient};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! #     tokio::runtime::Runtime::new()?.block_on(async {
//! let config = Config {
//!     notebook: Some("myproject".to_string()),
//!     ..Default::default()
//! };
//! let client = NbClient::new(&config)?;
//! let outcome = client
//!     .add_note(
//!         Some("My Note"),
//!         "Note content works fine.",
//!         &["design".to_string(), "api".to_string()],
//!         Some("docs"),
//!         None,
//!     )
//!     .await?;
//! println!("{:?}", outcome.ops[0].path);
//! #         Ok::<(), Box<dyn std::error::Error>>(())
//! #     })
//! # }
//! ```
//!
//! The underlying document model is directly usable for pure
//! in-memory parsing and fingerprinting:
//!
//! ```
//! use nb_api::{compute_fingerprint, parse, DocumentKind, ParseContext};
//!
//! let doc = parse(
//!     b"# Title\n\nBody text\n",
//!     ParseContext::Explicit(DocumentKind::Note),
//! )
//! .expect("document parses");
//! assert_eq!(doc.kind(), DocumentKind::Note);
//! assert_eq!(doc.title_str(), Some(Ok("# Title\n")));
//! assert!(compute_fingerprint(&doc).to_string().starts_with("b3:"));
//! ```
//!
//! # Windows host precondition
//!
//! Production child processes (`git` capture/status probes, one
//! `date` probe with a silent fallback, and the conditional
//! sandboxed `pandoc` conversion exec) are spawned with no
//! inherited stdio of our own: piped or nulled on all three
//! handles (conversion feeds stdin and drains stdout by design
//! and nulls stderr), so they never read or write the host
//! console and hooks observe EOF. What this does NOT do: these call sites leave general inheritance enabled
//! (the Rust std default; stdio configuration does not alter it),
//! so a host inherit-window held open across a library
//! call can still be adopted by our `git` children. The
//! enforceable contract is therefore coordinated, not unilateral:
//! hosts MUST NOT hold inherit-sensitive handles (e.g.
//! extension-spawn windows that mark handles inheritable) open
//! across library calls unless those calls are serialized against
//! the window. Downstream hosts (e.g. MCP servers) may cite this
//! section as nb-api's guarantee: our own stdio hygiene with handle isolation resting on the
//! host-side serialization above.
//!
//! # Conversion host contracts (Unix)
//!
//! URL-import conversion launches `pandoc` by direct
//! `fork`/`execve` on qualified Unix targets (Linux generic and
//! MIPS ABIs, Android LP64, macOS, FreeBSD, NetBSD, OpenBSD);
//! other Unix targets refuse typed `spawn_failed` before fork.
//! Three embedding-process obligations bound that launch:
//!
//! - **Exclusive reaping.** No code outside this library — host
//!   process, its other libraries, or its runtimes — may reap a
//!   converter child owned by this library, by any mechanism:
//!   no wildcard `waitpid(-1, …)` harvesting insofar as it can
//!   take the converter child, and no SIGCHLD ignore /
//!   `SA_NOCLDWAIT` auto-reaping. The obligation runs from
//!   converter fork until the library reaper retires the child,
//!   including after the conversion future is dropped or its
//!   reap grace expires. Reaping the host's own `Command`
//!   children does not violate it. Violation voids the
//!   kill/cleanup guarantees: a foreign reaper can reap the
//!   converter between the library reaper's checks, after which
//!   a converter-intended signal may reach a recycled pid; the
//!   library surfaces the common case as `pipe_failed` but
//!   cannot make a violating host safe, and such a host is
//!   unsupported for conversion.
//! - **Launch coordination.** While a conversion is in flight,
//!   the embedding process must not fork workers that retain
//!   inherited descriptors (fork without prompt exec) on any
//!   Unix — retained copies hold live converter endpoints
//!   regardless of close-on-exec creation. Prompt-exec launches
//!   need no coordination on atomic-creation targets. On macOS
//!   (the documented non-atomic creation branch), no subprocess
//!   launch — host forks/launches or concurrent nb-api calls
//!   that spawn `git` — may overlap a conversion spawn outside
//!   the library's own serialized conversion spawns.
//! - **`pthread_atfork` compatibility.** Handlers registered by
//!   the embedding process must preserve the signal mask,
//!   dispositions, and descriptors they do not own in every
//!   phase; child handlers must be fork-safe and signal-neutral;
//!   no handler may invoke nb-api conversion (directly or
//!   indirectly); prepare and parent handlers must return
//!   promptly. Incompatible callbacks void the pre-exec
//!   no-handler and spawn-window guarantees.
//!
//! # Concurrency
//!
//! Notebook-scoped reads and [`Transaction::commit`] are serialized by a
//! **process-shared**, **in-process** gate registry keyed by the realpath of
//! the notebook Git common directory. Independently constructed [`NbClient`]
//! values that resolve to the same repository share one gate. Cross-process
//! `index.lock` wait is deferred.

mod client;
mod convert;
mod error;
mod fetch;
pub mod fingerprint;
mod gate;
mod git;
mod git_env;
mod lines;
mod native;
mod nb_program;
mod nbrc;
pub mod parser;
pub(crate) mod scope;
pub(crate) mod tokenizer;
mod transaction;
mod types;
mod validate;

#[cfg(feature = "testing")]
pub mod testing;

#[cfg(feature = "testing")]
pub use gate::registry_len;

pub use error::{IoError, IoErrorKind, NbError, ParseErrorKind};
pub use fingerprint::{Fingerprint, fingerprint as compute_fingerprint};
pub use git::{derive_git_notebook_name, git_rev_parse};
pub use git_env::{
    GIT_ROUTING_ENV_VARS, leaked_git_names, scrub_git_env, scrub_git_env_std,
};
pub use nbrc::ResolutionMode;
pub use parser::{
    BodyFragments, DocumentKind, NoteDocument, ParseContext,
    SUPPORTED_DOCUMENT_EXTENSIONS, TagsIter, TagsStrIter, TodoState, parse,
};
pub use transaction::Transaction;
pub use types::{
    BodyFragment, BoundaryAt, Classify, CommitOutcome, EntityKind, KindSet,
    LineAnchor, LineEdit, LineEol, LinePosition, LineRef, ListEntry, NoteLine,
    NoteLineHit, NoteTarget, Occurrence, OpOutcome, SearchNoteLines, ShowNote,
    ShowNoteLines, TaskEntry, TodoSummary,
};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::path::PathBuf;
use std::time::Duration;

/// Configuration for constructing an [`NbClient`].
///
/// Contains only nb-relevant fields. MCP-specific fields
/// (e.g., `show_paths`) remain in the server's config.
#[derive(Clone, Debug)]
pub struct Config {
    /// Default notebook name (overrides Git-derived fallback).
    pub notebook: Option<String>,
    /// Automatically create missing notebooks.
    pub create_notebook: bool,
    /// Allow new notes to be created at notebook root.
    pub allow_top_level_notes: bool,
    /// How the notebook store is resolved from the environment and
    /// `~/.nbrc` (default: parse the rc when present, never execute).
    pub nbrc_mode: ResolutionMode,
    /// Maximum time to wait on the process-shared gate queue.
    pub gate_timeout: Duration,
    /// Suppress commit signing on every automated commit
    /// (default: `true`).
    ///
    /// `true` passes `--no-gpg-sign` to git for notebook
    /// initialization and checkpoint commits, overriding any user
    /// signing configuration — the historical behavior. `false`
    /// omits the flag entirely and defers to the untouched user git
    /// configuration (`commit.gpgsign`, signing key, agent): git
    /// may then sign or not, per that configuration. The library
    /// never signs anything itself, selects no keys, and manages
    /// no agent.
    ///
    /// With `false`, git may invoke the configured signer or agent
    /// from inside library subprocesses. Server or daemon
    /// deployments pairing `false` with `commit.gpgsign=true` own
    /// their agent/pinentry setup; an unattended prompt surface is
    /// a deployment misconfiguration, not library behavior.
    pub disable_commit_signatures: bool,
    /// Allow URL import to perform network fetches (default:
    /// `false` — zero network activity).
    ///
    /// `NbClient::import_url` refuses before any DNS, connection,
    /// or TLS activity unless this is `true`. This API is for
    /// trusted URL sources: an initial URL check does not
    /// authorize server-generated redirects, and consumers SHALL
    /// NOT expose URL import to untrusted URL selection unless
    /// they independently enforce destination policy for every
    /// actual connection (including redirects and DNS resolution)
    /// outside this API. Fetches are bounded (redirect cap,
    /// overall deadline, decoded-body cap) and diagnostics are
    /// sanitized (`NbError::FetchFailed` projections only).
    pub access_network: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            notebook: None,
            create_notebook: true,
            allow_top_level_notes: false,
            nbrc_mode: ResolutionMode::default(),
            gate_timeout: gate::DEFAULT_GATE_TIMEOUT,
            disable_commit_signatures: true,
            access_network: false,
        }
    }
}

/// Client for notebook operations against the native store.
#[derive(Clone)]
pub struct NbClient {
    /// Default notebook to use if not specified per-command.
    default_notebook: Option<String>,
    /// Automatically create missing notebooks.
    create_notebook: bool,
    /// How the notebook store is resolved from the environment and
    /// `~/.nbrc` (default: parse the rc when present, never execute).
    nbrc_mode: ResolutionMode,
    /// Allow new notes to be created at notebook root.
    allow_top_level_notes: bool,
    /// Gate queue timeout.
    gate_timeout: Duration,
    /// Suppress signing on automated commits (from `Config`).
    disable_commit_signatures: bool,
    /// Allow URL import fetches (from `Config`).
    access_network: bool,
    /// Test-only store-root override: when set (unit tests only),
    /// store resolution returns it verbatim instead of consulting
    /// process environment/`~/.nbrc`, so threaded `cargo test`
    /// runs never mutate process-global env to aim a client.
    #[cfg(test)]
    store_root_override: Option<PathBuf>,
}

/// Matching mode for `nb search` query terms.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    /// Match any query term (`OR` semantics).
    #[default]
    Any,
    /// Require all query terms (`AND` semantics).
    All,
}

/// Status filter for `nb tasks`.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    /// Return open tasks.
    Open,
    /// Return closed tasks.
    Closed,
}
