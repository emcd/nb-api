# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3] - 2026-12-19

### Fixed

- URL-import conversion launch on Unix is now direct:
  the resolved converter is executed via `fork` + `execve`
  with a CLOEXEC error pipe instead of the platform process
  spawner, whose ENOEXEC handling shell-dispatches even
  absolute paths on macOS and pre-2.24-glibc Linux. Conversion
  therefore runs on macOS and on Linux of any libc/version
  (qualified Unix targets: Linux generic/MIPS, Android LP64,
  macOS, FreeBSD, NetBSD, OpenBSD) under the unchanged bounded,
  sanitized contract — same fixed sandboxed argv, deadlines,
  caps, and `ConvertFailed` taxonomy. Unqualified Unix targets
  (no source-backed signal-coverage bound, including Android
  ILP32) refuse `spawn_failed` before fork after resolution,
  so `pandoc_missing` precedence is preserved; this
  availability loss and the new embedding host contracts
  (exclusive converter-child reaping, launch coordination
  during conversions, `pthread_atfork` handler compatibility —
  see crate documentation) are disclosed here despite
  unchanged public signatures. Windows launch is unchanged.
- Store-resolution rc read errors again match the pre-0.5.0
  baseline: a missing rc (custom `NBRC_PATH` or default
  `~/.nbrc`) is treated as absent and falls through per mode
  precedence, and every other rc read failure (unreadable,
  invalid UTF-8) hard-errors with typed `NbError::Io` naming
  the rc path instead of warning and silently resolving to
  the default store.

#### Breaking-change audit (pre-1.0)

- A missing custom `NBRC_PATH` no longer fails with
  `ValidationError`; it falls through like a missing default
  rc (explicit `NB_DIR` seeding wins, else the default
  store). Consumers that classified the missing-custom case
  locally can delete that logic.
- An unreadable or invalid-UTF-8 rc now fails resolution
  with `NbError::Io` in `ParseNbrc` and `EvaluateNbrc`
  instead of warning and falling back; consumers that
  degraded around unreadable rc files will now see the typed
  error at first resolution, as on 0.4.x.

## [0.5.2] - 2026-12-17

### Added

- URL-import conversion: `NbClient::import_url` gains a
  `convert: bool` parameter (ordered before `notebook`,
  mirroring the pre-0.5.0 import shape). With `convert: true`,
  admitted fetched HTML transforms to Markdown via guarded,
  sandboxed `pandoc` exec (fixed argv `--sandbox --from html
  --to markdown --wrap=preserve`; a sandbox-capable pandoc
  2.15 or later on `PATH` is required, and builds without
  sandbox support fail closed — there is no unsandboxed
  retry). Conversion is bounded (one 30-second deadline,
  10 MiB converted-output cap) and commits through the
  identical admission/collision pipeline; the destination
  name is unchanged (a derived `page.html` holds Markdown,
  matching `nb`). Conversion is unsupported on macOS and on
  Linux with glibc below 2.24 — both refuse `spawn_failed`
  before spawn (on old glibc, after resolution, so a missing
  converter still reports `pandoc_missing`) because their
  launch paths cannot guarantee direct no-shell execution.
  `convert: false` is byte-identical to
  0.5.1 behavior, and file import (`import_note`) remains
  verbatim-only. The `pandoc` executable itself is trusted
  host software: sandboxing confines what fetched content
  can make it do, not the binary.

#### Breaking-change audit (pre-1.0)

- `import_url` gains the `convert` argument; call sites pass
  `false` for 0.5.1 behavior or `true` to request conversion.
- `NbError` gains the `ConvertFailed { reason }` variant
  with fixed sanitized categories (`pandoc_missing`,
  `spawn_failed`, `pandoc_failed`, `pipe_failed`, `timeout`,
  `invalid_utf8`, `output_too_large`); exhaustive downstream
  matches must add an arm. `pandoc_missing` carries install
  remediation in its Display text.

## [0.5.1] - 2026-12-16

### Added

- Opt-in URL import: `Config.access_network` (default `false`)
  and `NbClient::import_url`. When opted in, `http`/`https` URLs
  are fetched with bounded redirects (5), one overall 30-second
  deadline, and a 10 MiB decoded-body cap, then admitted through
  the identical pipeline as file import. This API is for trusted
  URL sources: an initial URL check does not authorize
  server-generated redirects, and consumers must not expose it to
  untrusted URL selection without enforcing destination policy
  per actual connection outside the API. Fetch failures return
  sanitized `FetchFailed` diagnostics (host projection plus fixed
  category; no URL tokens or raw client errors). Adds the `ureq`
  HTTP client (rustls) dependency.

#### Breaking-change audit (pre-1.0)

- `Config` gains `access_network`; exhaustive `Config { .. }`
  literals downstream must add it or use `..Default::default()`
  (default preserves zero-network behavior).
- `NbError` gains the `FetchFailed` variant; exhaustive
  downstream matches must add an arm.

- `Config.disable_commit_signatures` (default `true`): `true`
  keeps today's behavior — every automated commit (notebook
  initialization and checkpoint commits) passes `--no-gpg-sign`.
  `false` omits the flag and defers to the untouched user git
  configuration, so git signs exactly when the user's setup says
  so; the library itself never signs or manages keys/agents.
  With `false`, git may invoke the configured signer/agent inside
  library subprocesses — server deployments pairing `false` with
  `commit.gpgsign=true` own their agent/pinentry setup.

#### Breaking-change audit (pre-1.0)

- `Config` gains a field. Downstream exhaustive `Config { .. }`
  literals must add `disable_commit_signatures` or use
  `..Default::default()`; the default preserves prior behavior
  byte-identically (same git argv), so `..Default::default()`
  adopters see no behavior change. The frozen 0.5.0 audit's
  reference to the removed `disable_git_signing` field is
  historical and unchanged.

- Detailed task listing: `TaskEntry` and
  `NbClient::list_tasks_detailed` carry each checklist item's
  text and open/closed state plus a raw-bytes snapshot
  fingerprint of its todo file, alongside the unchanged typed
  listing. `TaskStatus` now also serializes (`"open"` /
  `"closed"`). Purely additive; no breaking changes.

## [0.5.0] - 2026-12-10

### Added

- Direct notebook lifecycle: create, ensure/exists, and path
  resolution against `NB_DIR` with no `nb` subprocess
  (Git verification permitted). Reads never create; missing
  notebooks are terminal `NotFound`.
- Direct file import: `import_note(&Path, folder, filename,
  notebook) -> CommitOutcome` reading file bytes directly and
  committing through the transaction pipeline. File-only v1;
  URL-shaped sources refuse with no network activity, and the
  `convert` parameter is removed outright.
- Windows host precondition (crate rustdoc): production spawns
  use no inherited stdio, but the runtime still broad-inherits
  handles, so hosts must serialize inherit-windows around
  library calls.

### Removed

- **BREAKING**: the `nb`-backed verbatim `String` surfaces
  (`list_notebooks`, `list_notes`, `list_folders`, `list_tasks`,
  `search_notes`). Typed replacements: `list_notebook_names`
  (sorted names only; no text rendering equivalent by design),
  `list_notes_typed`, `list_folders_typed`, `list_tasks_typed`,
  `search_notes_typed`. Parameter shapes are unchanged; output is
  now `Vec<ListEntry>` (or `Vec<String>` for notebook names) with
  native scope/query/filter semantics (leading slashes fail closed
  as `NotFound`, empty scopes return empty lists).
- **BREAKING**: `Config::disable_git_signing` is removed (it only
  fed the deleted `nb` spawn env; library git ops never sign).
  Delete the field from `Config` literals. Downstream
  (`nb-mcp-server`): also drop the `convert` argument threading
  (`ImportArgs.convert` and both `import_note` pass-throughs — see
  the S2 removal of `convert`) and migrate the retired-surface
  `text_result` call sites above to a `ListEntry` rendering of your
  own (exact sites and scope/query/filter deltas: see the S3
  `nb-mcp-audit.md` in the cutover change).
- **BREAKING**: `Config::require_explicit_nb_dir` is removed, with
  no strict equivalent. Store selection moved to the three-mode
  `Config::nbrc_mode` policy (`IgnoreNbrc` / `ParseNbrc` /
  `EvaluateNbrc`) with `NBRC_PATH` override and seeded-`NB_DIR`
  semantics; note that `IgnoreNbrc` still falls back instead of
  refusing. See `ResolutionMode` rustdoc for the mode contract.
- **BREAKING**: `import_note` signature and return change.
  `source: &str` becomes `source: &Path`, the `convert: bool`
  parameter is gone (never silently ignored), and the result is
  now `Result<CommitOutcome, NbError>` instead of
  `Result<String, NbError>`. Only local UTF-8 regular files are
  accepted; directories, symlinks, special files, binary content,
  and URL-shaped sources refuse typed.
- **BREAKING** (`testing` feature): `NbTestEnv::new` is replaced
  by the explicit `NbTestEnv::new_hermetic` (git-only setup, no
  `nb` spawn) and `NbTestEnv::new_nb_wrapper` (true-`nb` oracle
  and harness smoke only); `NbTestEnvBuilder::build` is replaced
  by `build_hermetic` and `build_nb_wrapper`. Use `builder()`
  plus the matching terminal in all cases.

## [0.4.5] - 2026-11-14

### Fixed

- `CommandFailed` display renders the exit code as a bare number
  (`exit 1`) or `exit unknown` instead of leaking the `Option`
  `Debug` shape (`exit Some(1)`) into user-facing errors.

## [0.4.4] - 2026-11-10

### Fixed

- Subcommand-colliding selectors (`todos`, `notebooks`, `list`, ...)
  resolve existing filesystem entries directly instead of shelling to
  `nb show <sel> --path` (which misdispatches into tasks/notebooks/list
  listings). `note_target_for_selector` and `resolve_item_path` now
  fast-path existing files and directories, falling back to `nb` only
  for numeric ids/titles; `show_note` on a folder is a typed
  `UnsupportedShowTarget` without spawning. Removes reconciling CLI
  reads from the hot path.

## [0.4.3] - 2026-11-10

### Added

- `delete_folder` plan op + one-shot (`recursive` flag, no `force`):
  removes a folder subtree, blanks the parent `.index` line, and
  refuses non-empty folders without `recursive` (contents listed).
  `delete_note` and `move_note` now refuse folder targets.
- `Transaction::assert_revision` optimistic-concurrency
  precondition on notebook HEAD: mismatch refuses cleanly with
  `revision_mismatch` and deletes nothing.
- Index-wedge guard relaxation: `commit` absorbs tracked-only
  `.index` dirt instead of `DirtyBaseline`-refusing; live
  `.nb-api-index.lock`, untracked files, and note-content dirt
  still refuse. `show_notebook_status` annotates the harmless case.

## [0.4.2] - 2026-11-02

### Fixed

- `list_tasks` invokes `nb todos tasks` per scope instead of legacy
  `nb tasks` (identical output; notebook/folder scope resolves on
  the split verb), and an empty scope returns the normalized empty
  signal (`0 open tasks.`) instead of a `ValidationError`. Recursive
  notebook-scope listing now covers subfolder todos.
- Shrinking Note tags to a single tag no longer orphans it into the
  body: a single `#tag` line directly after the title is recognized
  as the tags prefix (nb parity), so `show` tags and file bytes
  agree. Titleless position keeps the two-token rule.

## [0.4.1] - 2026-09-17

### Fixed

- `add_folder` now records the folder basename in the parent `.index`,
  mirroring `nb` (nb records folders it creates the same way). Without
  the folder line, `nb list <notebook>:<folder>/` fails at depth >= 2,
  so `list_notes` on empty subfolders of indexed folders errored.
- Numeric ids count every `.index` line including folders, matching
  `nb show <id>` numbering. In trees containing folders, `numeric_id`
  and numeric selectors may differ from 0.4.0 values.

## [0.4.0] - 2026-09-05

Breaking pre-1.0 release. The 0.4.0 migration guide was removed
pre-1.0 per the no-accumulation policy; its content is preserved
at the `v0.4.0` tag
(`documentation/migration-0.4.0.md` as of that tag).

### Changed

- Text-first wire types: `ByteString` removed entirely; all structured
  textual fields are JSON `String` (`ShowNote` title/body/source,
  `BodyFragment` bytes plus `start_byte`/`end_byte` offsets into `source`,
  `NoteLine` text, bare-text `LineEdit` content, search hits, substring
  pattern/replacement). The `base64` dependency is dropped.
- Per-line terminators replaced by document-level
  `ShowNoteLines { eol: Option<LineEol>, has_final_eol }` with
  first-supported-occurrence detection; bare `\r` preserved verbatim;
  exact-span line anchors; edits on `eol: None` documents adopt `Lf`.
- One-shot creates use nb-faithful filenames (ASCII-locale title mangling
  with Unicode preserved, local-time titleless names, `-N` collision
  retries); the opaque `{epoch}-{seq}` scheme is removed.
- `Transaction` maintains folder `.index` files with stable positional ids
  (append, blank-on-delete, in-place rename, blank+append across folders).
- Outcomes and reads expose numeric `<folder>/<id>` selectors plus
  `numeric_id`; `NoteTarget::Selector` accepts numeric ids. Same-folder
  growing renames are refused at plan validation.
- Cross-process `.index` safety: `O_APPEND` appends, atomic range removal
  where the platform offers it, nonce lock with heartbeat
  (`IndexLockTimeout` on contention).

### Added

- `NbError::NonUtf8` for non-UTF-8 files on the text-only surface, with
  `NbClient::read_note_source_bytes` as the raw-bytes escape hatch.
- `NbError::IndexLockTimeout` for `.index` lock contention.

## [0.3.1] - 2026-08-15

### Added

- Windows support: `CreateProcess`-aware `nb` resolution, `setup-nb`
  GitHub Action, and a Windows live-`nb` test harness, with hardened
  `NbTestEnv` fixture initialization.

## [0.3.0] - 2026-08-13

### Added

- Collect-then-commit `Transaction` plan model (validates-all, applies-all,
  at most one Git checkpoint) with one-shot `NbClient` wrappers returning
  `CommitOutcome`.
- Body-aware editing: contiguous-body reads (`ShowNote`, `ShowNoteLines`),
  fingerprint preconditions, anchor-checked line edits, substring edits, and
  `FragmentedBody` refusal for multi-fragment documents.
- Lossless note document model with BLAKE3 body fingerprints.
- `gate_timeout` configuration for the process-shared notebook gate.

### Removed

- `NbClient::edit_note` and `EditMode`; use `replace_note_body`,
  `edit_note_substring`, or `edit_note_lines`.

## [0.2.1] - 2026-07-18

### Fixed

- Git commit-signing overrides when the parent process defines Git
  configuration environment entries.

## [0.2.0] - 2026-07-17

### Added

- Native textual-classification show probe with typed errors for
  non-textual targets.
- Empty-result hint block sanitization for list and folder responses.
- Duplicate-title H1 rejection on note creation.
- Hermetic `NbTestEnv` integration test fixture.

## [0.1.3] - 2026-07-11

### Fixed

- Scrubbed inherited `GIT_*` routing variables at every spawn site so
  notebook Git operations cannot redirect into the caller's repository.

## [0.1.2] - 2026-07-11

### Fixed

- Passed `--print` to `nb show` to preserve stored bytes (e.g. long lines)
  on read.

## [0.1.1] - 2026-07-04

### Changed

- First release developed and published from this repository after the
  split from `nb-mcp-server` (where `0.1.0` was published).
