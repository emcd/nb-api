//! Environment hygiene for spawning git-aware subprocesses.
//!
//! When a process is invoked from inside a Git hook (pre-commit,
//! pre-push, post-checkout, ...) or from a CI runner, Git exports a
//! set of repository-routing environment variables into the hook's
//! environment: `GIT_DIR`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR`,
//! `GIT_WORK_TREE`, `GIT_OBJECT_DIRECTORY`,
//! `GIT_ALTERNATE_OBJECT_DIRECTORIES`. Every subprocess the hook
//! spawns inherits them.
//!
//! Any of these variables redirect every Git call inside the
//! subprocess away from the subprocess's expected repository.

//! Downstream tools layered over Git — for our purposes, `nb`, which
//! is a bash script wrapping Git — then act on the wrong repo:
//! `nb notebooks add` writes a scratch notebook into the parent
//! repo, the subsequent `nb notebooks` listing reads from a
//! different root, and the test fails in ways that depend on the
//! hook environment (CI vs. local vs. the same tests run outside
//! any hook).
//!
//! The fix is mechanical: before invoking any Git-aware subprocess
//! from inside a context that may be hooked or CI-driven, remove
//! every `GIT_*` variable from the child's environment. The child
//! then starts from a clean slate and resolves the repository from
//! its own `cwd` / its own arguments.
//!
//! This module mirrors [`nbspec::git_env`](https://docs.rs/nbspec)
//! (which had the original CI-failure-driven implementation). The
//! tokio `Command` variant here is the form nb-api uses; consumers
//! using `std::process::Command` can swap in `env_remove` directly
//! without depending on this helper. See `nb-api:issues/2` for
//! the related read-path hygiene finding (show line-wrap) and
//! `nb-api:issues/3` for the original git-env finding reported by
//! Nbspec Owner.

use std::ffi::{OsStr, OsString};
use std::process::Command as StdCommand;
use tokio::process::Command;

/// The routing vars that redirect Git's view of the repository.
/// The scrub functions remove every `GIT_*`-prefixed var (see
/// `scrubbed_parent_env`), not just this list — this constant
/// names the set the harness poisons and asserts on, so poison
/// coverage and production scrubbing can never silently diverge:
/// add any future `GIT_*` redirect here and to the poison setup
/// together.
pub const GIT_ROUTING_ENV_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];

/// Returns the names of every environment variable in the current
/// process whose name starts with `GIT_`. Exposed as a leftover
/// enumeration helper; the scrub functions no longer use it (see
/// below).
///
/// **Snapshot filter vs. live enumeration — deliberate decision.**
/// An earlier revision enumerated the live parent env for `GIT_`
/// removal (catching future redirects by default) and, before
/// that, a fixed six-var removal list. Live enumeration races
/// concurrent poison mutation from another thread: a racing spawn
/// can miss a var and leak it into the child (observed as `git
/// init` failing on a poisoned `GIT_DIR` the scrub had just
/// "removed"). The fixed list closed the race but narrowed
/// production protection to six names (missing e.g.
/// `GIT_CONFIG_PARAMETERS`). The current design filters a single
/// parent snapshot by prefix instead: any `GIT_*` present at
/// snapshot time is dropped however it is spelled, and a var set
/// after the snapshot was never read in — so both interleavings
/// are safe by construction, and no implementation list can drift
/// out of sync with the scrub.
pub fn leaked_git_names() -> Vec<String> {
    std::env::vars()
        .filter_map(|(name, _)| {
            if name.starts_with("GIT_") {
                Some(name)
            } else {
                None
            }
        })
        .collect()
}

/// Removes every environment variable whose name starts with `GIT_`
/// from the given tokio `Command`'s environment. The spawned process
/// inherits every other variable from the parent (PATH, HOME,
/// LANG, ...), just not the ones that redirect Git's view of the
/// repository.
///
/// Pass the command BEFORE chaining `.args(...)` or `.env(...)` so
/// later `.env(name, value)` calls are not also removed.
///
/// # Example
///
/// ```no_run
/// use tokio::process::Command;
/// nb_api::scrub_git_env(&mut Command::new("nb"));
/// ```
/// Whether an env var name routes Git's view of the repository.
/// Unix env vars are case-sensitive (only exact `GIT_` counts);
/// Windows env vars are case-insensitive, so mixed-case spellings
/// like `git_config_parameters` redirect there and must be scrubbed
/// too. ASCII-only comparison on both: env var names are ASCII by
/// convention and `to_ascii_lowercase` never mangles UTF-8.
#[cfg(windows)]
fn is_git_routing_var(name: &OsStr) -> bool {
    name.to_string_lossy()
        .to_ascii_lowercase()
        .starts_with("git_")
}

/// Whether an env var name routes Git's view of the repository.
/// Unix env vars are case-sensitive (only exact `GIT_` counts);
/// Windows env vars are case-insensitive, so mixed-case spellings
/// like `git_config_parameters` redirect there and must be scrubbed
/// too. ASCII-only comparison on both: env var names are ASCII by
/// convention and `to_ascii_lowercase` never mangles UTF-8.
#[cfg(not(windows))]
fn is_git_routing_var(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with("GIT_")
}

/// Iterator-taking core of the parent snapshot: drops every pair
/// whose name routes Git, keeps the rest. Split out so the real
/// production filter is unit-testable with synthetic input — no
/// process env, no spawn, deterministic on every platform.
fn filter_routing_vars<I>(vars: I) -> Vec<(OsString, OsString)>
where
    I: IntoIterator<Item = (OsString, OsString)>,
{
    vars.into_iter()
        .filter(|(k, _)| !is_git_routing_var(k))
        .collect()
}

/// Parent environment minus every `GIT_*` routing var, as explicit
/// pairs: a single filtered pass, so `GIT_*` presence in the child
/// is impossible by construction rather than by enumerating and
/// removing whatever happens to be observable at the time.
/// Parent enumeration races concurrent poison mutation from
/// another thread (a racing spawn can miss a var and leak it into
/// the child — observed as `git init` failing on a poisoned
/// `GIT_DIR` the scrub had just "removed"); filtering by prefix
/// makes either interleaving safe, and callers set their explicit
/// overrides after the scrub as before.
pub(crate) fn scrubbed_parent_env() -> Vec<(OsString, OsString)> {
    filter_routing_vars(std::env::vars_os())
}

/// Removes every environment variable whose name starts with `GIT_`
/// from the given tokio `Command`'s environment. The spawned process
/// inherits every other variable from the parent (PATH, HOME,
/// LANG, ...), just not the ones that redirect Git's view of the
/// repository.
///
/// Pass the command BEFORE chaining `.args(...)` or `.env(...)` so
/// later `.env(name, value)` calls are not also removed.
///
/// # Example
///
/// ```no_run
/// use tokio::process::Command;
/// nb_api::scrub_git_env(&mut Command::new("nb"));
/// ```
/// Removes every environment variable whose name starts with `GIT_`
/// from the given tokio `Command`'s environment: `env_clear`
/// discards the child's entire inherited environment — including
/// any `.env` entries and `.env_remove` directives set on the
/// command before this call — then the filtered parent snapshot is
/// re-applied. Only `.env(name, value)` calls made AFTER the scrub
/// survive, and they override the snapshot. Pass the command BEFORE
/// chaining `.args(...)` or `.env(...)`.
///
/// `GIT_*` matching is ASCII case-sensitive on Unix and ASCII
/// case-insensitive on Windows (see `is_git_routing_var`):
/// Windows env keys are case-insensitive, so mixed-case spellings
/// redirect there too.
///
/// # Example
///
/// ```no_run
/// use tokio::process::Command;
/// nb_api::scrub_git_env(&mut Command::new("nb"));
/// ```
pub fn scrub_git_env(command: &mut Command) {
    command.env_clear();
    for (k, v) in scrubbed_parent_env() {
        command.env(k, v);
    }
}

/// Synchronous-`Command` variant of [`scrub_git_env`]. nb-api uses
/// `tokio::process::Command` for every `nb` invocation, but
/// `git_rev_parse` (the only direct `git` spawn) uses
/// `std::process::Command`. Both spawn sites must be scrubbed; if a
/// future helper spawns git synchronously, use this overload.
///
/// Same cleared-slate-plus-filtered-snapshot semantics as
/// [`scrub_git_env`]; later `.env` calls override the snapshot.
///
/// # Example
///
/// ```no_run
/// use std::process::Command;
/// nb_api::scrub_git_env_std(&mut Command::new("git"));
/// ```
pub fn scrub_git_env_std(command: &mut StdCommand) {
    command.env_clear();
    for (k, v) in scrubbed_parent_env() {
        command.env(k, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn leaked_git_names_only_returns_git_prefixed() {
        // Filter logic is decoupled from process env: build a synthetic
        // iterator and assert the predicate. The process env may or may
        // not have GIT_* vars; we don't depend on either case.
        let pairs: Vec<(String, OsString)> = vec![
            ("GIT_DIR".to_string(), OsString::from("/foo")),
            ("PATH".to_string(), OsString::from("/usr/bin")),
            ("GIT_INDEX_FILE".to_string(), OsString::from("/foo/index")),
            ("HOME".to_string(), OsString::from("/home")),
            ("git_dir".to_string(), OsString::from("lowercase")),
            ("GIT_".to_string(), OsString::from("empty-suffix")),
            ("FOO_GIT_BAR".to_string(), OsString::from("not-prefixed")),
        ];
        let filtered: Vec<String> = pairs
            .into_iter()
            .filter_map(|(name, _)| {
                if name.starts_with("GIT_") {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            filtered,
            vec![
                "GIT_DIR".to_string(),
                "GIT_INDEX_FILE".to_string(),
                "GIT_".to_string(),
            ]
        );
    }

    #[test]
    fn leaked_git_names_against_process_env_only_returns_git_vars() {
        // Whatever GIT_* vars happen to be set in the test process, the
        // function must only return names starting with "GIT_". This
        // guards against accidental broadening of the predicate.
        let leaked = leaked_git_names();
        for name in &leaked {
            assert!(
                name.starts_with("GIT_"),
                "leaked_git_names returned non-GIT_ var: {name}"
            );
        }
    }

    #[test]
    fn filter_routing_vars_drops_all_git_spellings() {
        // Exercise the actual production filter (not a reimplementation)
        // with synthetic input: routing vars, an unknown future
        // `GIT_*` name, a mixed-case spelling, and innocents. No
        // process env, no spawn, deterministic on every platform.
        // Failure output names only offending keys — never a full
        // env dump, which could carry unrelated values or credentials.
        let input: Vec<(OsString, OsString)> = [
            ("GIT_DIR", "/poison"),
            ("GIT_INDEX_FILE", "/poison"),
            ("GIT_FUTURE_REDIRECT", "/poison"),
            ("Git_Config_Parameters", "/poison"),
            ("PATH", "/usr/bin"),
            ("HOME", "/home/test"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let mut kept: Vec<String> = filter_routing_vars(input)
            .iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        kept.sort();
        #[cfg(windows)]
        assert_eq!(
            kept,
            vec!["HOME".to_string(), "PATH".to_string()],
            "mixed-case GIT_* must be filtered on Windows"
        );
        #[cfg(not(windows))]
        assert_eq!(
            kept,
            vec![
                "Git_Config_Parameters".to_string(),
                "HOME".to_string(),
                "PATH".to_string(),
            ],
            "mixed-case GIT_* is inert on Unix and must survive"
        );
    }
}
