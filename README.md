# nb-api

[![Tests Status](https://github.com/emcd/nb-api/actions/workflows/tester.yaml/badge.svg?branch=master&event=push)](https://github.com/emcd/nb-api/actions/workflows/tester.yaml)
[![Project License](https://img.shields.io/badge/license-Apache--2.0-blue)](https://spdx.org/licenses/Apache-2.0.html)
Typed Rust client for [nb](https://github.com/xwmx/nb) notebooks that reads and writes the notebook store directly.

## Purpose

`nb-api` provides a programmatic Rust client for [`nb`](https://github.com/xwmx/nb) notebooks.
Reads resolve natively from the notebook filesystem plus `.index` scans
inside a process-shared gate — spawning zero `nb` subprocesses — with
side-effect-free notebook discovery (missing notebooks are terminal
`NotFound`, never created). Writes are collect-then-commit Git
transactions (git subprocesses with env scrubbing stay). The `nb` CLI
is needed only for the retained true-oracle test harness (its
dedicated profile lands with the cutover's validation section);
`~/.nbrc` evaluation is opt-in (`EvaluateNbrc`).
Pre-1.0 breaking changes ship without compatibility surface: opting
into a release means opting into its behavior.

This crate is designed for use by:

- **`nb-mcp-server`** — the MCP server that exposes `nb` to LLM assistants
- **`nbspec`** — notebook-first OpenSpec orchestration
- Any Rust application that needs to drive `nb` programmatically

`nb-api` is intentionally free of MCP-specific dependencies (`rmcp`,
`schemars`). The `schemars` feature is available as an optional add-on for
consumers that need JSON Schema generation (e.g., MCP tool parameters).

## Quick Start

### Prerequisites

Runtime: Git (library git ops shell out with env scrubbing; no
`nb` subprocess runs in production paths), plus pandoc (2.15 or
later) only for callers requesting `import_url` conversion.
Conversion is unsupported on macOS and on Linux with glibc
below 2.24 (typed `spawn_failed` refusal before spawn): those
platform launch paths cannot guarantee direct no-shell
execution. The `nb` CLI
(7.24.0) is needed only to run the retained true-oracle test
harness — library consumers do not install it:

[nb installation guide](https://github.com/xwmx/nb#installation).

### Usage

Add to your `Cargo.toml`:

```toml
[dependencies]
nb-api = "0.5"
```

With optional JSON Schema support:

```toml
[dependencies]
nb-api = { version = "0.5", features = ["schemars"] }
```

### Example

Create the client with a default notebook folded into the config:

```rust
use nb_api::{Config, NbClient};

let config = Config {
    notebook: Some("myproject".to_string()),
    ..Default::default()
};
let client = NbClient::new(&config)?;
```

Create a note with tags in a folder:

```rust
let outcome = client.add_note(
    Some("My Note"),
    "Note content with `backticks` works fine.",
    &["design".to_string(), "api".to_string()],
    Some("docs"),
    None,
).await?;
println!("{:?}", outcome.ops[0].path);
```

Show the note again and print its fingerprint:

```rust
let shown = client.show_note("docs/…", None).await?;
println!("{}", shown.fingerprint);
```

Search notes with the typed search API:

```rust
let results = client.search_notes_typed(
    &["API".to_string()],
    nb_api::SearchMode::Any,
    &[],
    None,
    None,
).await?;
println!("{}", results.len());
```

## API Surface

`0.5.0` centers on a collect-then-commit [`Transaction`], native
structured reads, and typed listings. Inventory mutators are plan ops
on `Transaction` with one-shot `NbClient` wrappers that return
[`CommitOutcome`]. Structured reads (`show_note`, `show_note_lines`,
`search_note_lines`, `read_note_source_bytes`, `show_notebook_status`)
and the typed list/search/task/todo surfaces never spawn `nb`; the
verbatim `String` list/search surfaces (`list_notebooks`,
`list_notes`, `list_folders`, `list_tasks`, `search_notes`) are
**removed** — use `list_notebook_names`, `list_notes_typed`,
`list_folders_typed`, `list_tasks_typed`, `search_notes_typed`.
`edit_note` / `EditMode` are **removed** — use
`replace_note_body`, `edit_note_substring`, or `edit_note_lines`.
Kind mismatches fail typed [`NbError::WrongKind`] (accepted-kinds
set, actual kind, canonical selector) instead of string-matched
validation errors.

Structured text is `String` throughout (no base64 in the library;
non-UTF-8 files surface as `NonUtf8`, raw bytes via
`read_note_source_bytes`). Body lines are declared once per document
(`eol` + `has_final_eol`). One-shot creates use nb-faithful filenames
(title-mangled, local-time titleless) and outcomes/read results expose
stable numeric `<folder>/<id>` selectors via maintained `.index` files.

Concurrency: notebook-scoped reads and `Transaction::commit` serialize on a
**process-shared, in-process** gate keyed by the notebook Git common-dir
realpath. `.index` updates additionally take a notebook-scoped
`.nb-api-index.lock` (nb-api writers only) with `O_APPEND` appends and
post-write selector derivation for cross-process safety.

### Notes

| Method | Description |
|--------|-------------|
| `transaction` | Build a collect-then-commit plan (plan ops defer note writes until `commit`; construction may ensure/create the notebook when `create_notebook` is set) |
| `create_notebook` | Explicitly create and initialize a notebook |
| `add_note` | Create a note (one-shot transaction; nb-mangled filename, numeric outcome) |
| `show_note` | Structured [`ShowNote`] (path, kind, body fragments, fingerprint, source) |
| `show_note_lines` | Windowed body lines with `b3l1:` anchors and document `eol` (contiguous body only) |
| `search_note_lines` | Text search over body line text (contiguous body only) |
| `replace_note_body` | Replace contiguous body with fingerprint precondition |
| `edit_note_substring` | Substring edit with occurrence + expected_count |
| `edit_note_lines` | Batch insert/delete/replace lines by number+anchor |
| `retitle_note` | Change title without moving path |
| `edit_note_tags` | Add/remove tags |
| `delete_note` | Delete a note |
| `move_note` | Move or rename a note (folder destinations keep basename; numeric outcome) |
| `classify` | Kind, path, and shadow-aware canonical selector for one id, no content read |
| `list_notes_typed` | Typed `ListEntry` notes in a scope: lexical order, tag/limit filters, zero `nb` spawns |
| `search_notes_typed` | Typed case-insensitive title/body search, recursive, zero `nb` spawns |
| `list_folders_typed` | Typed `Folder` entries for direct child directories |
| `list_notebook_names` | Sorted notebook names (no text-rendering equivalent) |

### Todos

| Method | Description |
|--------|-------------|
| `add_todo` | Create a todo item with optional checklist |
| `mark_task_done` | Mark a todo (or specific task) as complete |
| `unmark_task_done` | Reopen a completed todo (or specific task) |
| `list_tasks_typed` | Typed per-item `ListEntry` values with `#task-<n>` fragment selectors, optional status filter |
| `list_todos` | Typed per-file `TodoSummary` values with counts and explicit open/closed state |

### Organization

| Method | Description |
|--------|-------------|
| `add_bookmark` | Save a URL as a bookmark |
| `import_note` | Import a local file as a note (path-typed source, file-only, no `convert`) |
| `import_url` | Import an `http`/`https` URL as a note behind the `access_network` opt-in; `convert: true` transforms fetched HTML to Markdown via sandboxed `pandoc` (2.15+) when available (unsupported on macOS / pre-2.24 glibc) |
| `add_folder` | Create a folder |
| `show_notebook_status` | Show notebook status (native git porcelain) |
| `show_notebook_path` | Get the filesystem path for a notebook |

### Types

| Type | Description |
|------|-------------|
| `NbClient` | Async native notebook client (production child processes are `git` plus one `date` probe, plus sandboxed `pandoc` only when URL-import conversion is requested; `nb` solely for the true-oracle test harness) |
| `Transaction` | Collect-then-commit plan; drop discards; `commit` validates-all / apply-all / ≤1 Git checkpoint |
| `CommitOutcome` / `OpOutcome` | Structured commit results |
| `ShowNote` / `ShowNoteLines` / `SearchNoteLines` | Structured read results |
| `NoteTarget` / `LineEdit` / `LineEol` / `Occurrence` / … | Text-first wire types for MCP lockstep (see body-aware-editing spec) |
| `EntityKind` / `KindSet` | Entity taxonomy (`Note`, `Todo`, `Bookmark`, `Folder`, `Other { reason }`) plus accepted-kinds sets for `WrongKind` |
| `ListEntry` / `Classify` / `TodoSummary` | Typed list entries with shadow-aware canonical selectors, single-id classify records, and per-file todo summaries with explicit state |
| `NbError` | Structured errors including `WrongKind` (typed kind mismatch), `DirtyBaseline`, `IndeterminateCommit`, `RecoveryRequired`, `FragmentedBody`, `NonUtf8`, `IndexLockTimeout`, fingerprint/anchor/occurrence mismatches. Serde is internally tagged (`"type": "…"`). |
| `Config` | Configuration for constructing `NbClient` |
| `SearchMode` | Query matching mode (any, all) |
| `TaskStatus` | Todo status filter (open, closed) |

### Document model (new in 0.3.0)

| Type | Description |
|------|-------------|
| `NoteDocument` | Lossless byte-range partition of a parsed `nb` note, todo, or bookmark. Accessors: `source`, `emit`, `kind`, `title`, `title_str`, `tags_prefix`, `tag_section`, `tags`, `tags_str`, `body`, `url`, `url_str`, `todo_state`. |
| `DocumentKind` | Discriminator: `Note`, `Todo`, `Bookmark`. |
| `TodoState` | Checkbox state for Todo: `Open`, `Done`. |
| `ParseContext` | How the parser determines kind: `FromPath(PathBuf)` (inferred from extension) or `Explicit(DocumentKind)` (caller-specified). |
| `TagsIter` / `TagsStrIter` | Iterators over tag tokens (raw bytes or `&str` with UTF-8 errors surfaced). |
| `BodyFragments` | Iterator over body byte ranges in source order. |
| `parse(bytes, context)` | The parser entry point. Permissive acceptance per the P1 spec; refusal only on the no-nonblank-line case for Todo/Bookmark. |
| `Fingerprint` | Versioned public token authenticating exactly the concatenated body_ranges bytes. Canonical form `b3:<64 lowercase hex>` (BLAKE3-256). |
| `fingerprint(&NoteDocument)` | Compute the BLAKE3-256 fingerprint over body_ranges bytes in source order. |

## Configuration

`Config` contains only notebook-resolution and gate fields:

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `notebook` | `Option<String>` | `None` | Default notebook name (overrides Git-derived fallback) |
| `create_notebook` | `bool` | `true` | Automatically create missing notebooks |
| `allow_top_level_notes` | `bool` | `false` | Allow notes at notebook root without a folder |
| `nbrc_mode` | `ResolutionMode` | parse-when-present | How the notebook store is resolved from the environment and `~/.nbrc` (parse the rc when present, never execute; `EvaluateNbrc` opts into real evaluation) |
| `gate_timeout` | `Duration` | `60s` | Max wait on the process-shared gate queue and the `.index` lock |

### Notebook Resolution

Priority order:

1. Per-command `notebook` argument (highest)
2. `Config.notebook` field
3. Git-derived default from the master worktree path

The `NB_MCP_NOTEBOOK` environment variable is **not** read by `nb-api`.
That is an MCP-server-specific convention resolved by `nb-mcp-server` before
constructing `Config`.

## Features

| Feature | Default | Description |
|---------|---------|-------------|
| `schemars` | disabled | Adds `JsonSchema` derive to public wire types (`ShowNote`, `NoteTarget`, `LineEdit`, `NbError`, `Fingerprint`, `SearchMode`, `TaskStatus`, …) for MCP tool schemas |
| `testing` | disabled | Exposes the `nb_api::testing` module with `NbTestEnv` and friends; pulls in `tempfile` as a dependency. Use for integration tests of consumers. |
| `testing-tokio` | disabled | Within `nb_api::testing`, reveals the async helpers `NbTestEnv::configure_tokio` and `NbTestEnv::nb_command_async`. The crate's own tokio usage (in `NbClient`) is unconditional and does not depend on this flag. Pair with `testing` to reach the async helpers. |

## Migrating to 0.5.0

Pre-1.0 breaking changes ship without compatibility surface. The
0.5.0 set: the `nb`-backed verbatim `String` surfaces are removed
(use the `*_typed` counterparts), `import_note` takes a `&Path`
with no `convert` parameter (file-only), and
`Config::disable_git_signing` is removed (library git ops never
sign). See the `0.5.0` section of
[`CHANGELOG.md`](CHANGELOG.md) for the complete list with
per-call-site migration notes.

## License

[Apache 2.0](https://github.com/emcd/nb-api/blob/master/LICENSE)

## Repository History

This crate was extracted from
[`emcd/nb-mcp-server`](https://github.com/emcd/nb-mcp-server), where it lived
as a workspace member at `nb-api/`. The `nb-api 0.1.0` release was published
from that repository.

Starting with `0.1.1`, `nb-api` is developed and published from this
repository (`emcd/nb-api`). The split is governed by the
[`split-nb-api-repository`](https://github.com/emcd/nb-mcp-server/blob/master/openspec/changes/split-nb-api-repository)
OpenSpec proposal.

Git history begins fresh in this repository. Pre-split history (the work
extracted from `nb-mcp-server/nb-api/`) is preserved at
[`emcd/nb-mcp-server`](https://github.com/emcd/nb-mcp-server) on the
`master` branch. Archaeologists tracing the lineage of a particular change
should look there first.
