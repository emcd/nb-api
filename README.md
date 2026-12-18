# nb-api

[![Tests Status](https://github.com/emcd/nb-api/actions/workflows/tester.yaml/badge.svg?branch=master&event=push)](https://github.com/emcd/nb-api/actions/workflows/tester.yaml)
[![Project License](https://img.shields.io/github/license/emcd/nb-api)](https://github.com/emcd/nb-api/blob/master/LICENSE)
[![Package Version](https://img.shields.io/crates/v/nb-api)](https://crates.io/crates/nb-api/)
[![Documentation](https://docs.rs/nb-api/badge.svg)](https://docs.rs/nb-api/)

📓 **Typed Rust client for [nb](https://github.com/xwmx/nb) notebooks that reads and writes the notebook store directly.**

`nb-api` provides a programmatic Rust client for `nb` notebooks.
Reads and writes operate directly on the notebook store — no `nb`
subprocess runs in production paths — and writes commit as Git
transactions through a collect-then-commit pipeline. This crate
is pre-1.0: breaking changes ship without compatibility surface,
so opting into a release means opting into its behavior; release
chronology and per-release migration notes live in the
[changelog](https://github.com/emcd/nb-api/blob/master/CHANGELOG.md).

The crate is designed for use by:

- **`nb-mcp-server`** — the MCP server that exposes `nb` to LLM assistants
- **`nbspec`** — notebook-first spec-driven development
- Any Rust application that needs to drive `nb` programmatically

`nb-api` is intentionally free of MCP-specific dependencies
(`rmcp`, `schemars`); JSON Schema generation for MCP tool
parameters is available as the optional `schemars` feature.

## Key Features ⭐

- Native structured reads and writes against the notebook store,
  spawning zero `nb` subprocesses in production paths (Git
  remains the only production child process family, plus the
  conditional converter below)
- Collect-then-commit `Transaction` plans: one-shot mutators,
  a single checkpoint commit, and structured `CommitOutcome`
  values for every write
- A lossless document model (`NoteDocument`) with BLAKE3 body
  fingerprints, so concurrent edits fail typed instead of
  silently overwriting
- Typed listings, search, and task surfaces (`list_notes_typed`,
  `list_tasks_typed`, `list_tasks_detailed`, `TaskEntry`, and kin)
  with stable numeric selectors
- Opt-in URL import (`access_network`) with bounded fetch, and
  HTML-to-Markdown conversion via sandboxed `pandoc` when
  `convert: true` is requested

## Installation 📦

Add the crate to your project:

```sh
cargo add nb-api
```

With optional JSON Schema support:

```sh
cargo add nb-api --features schemars
```

Runtime prerequisites:

- Git — library commits shell out to `git` with environment
  scrubbing; library consumers do not need the `nb` CLI
- `pandoc` 2.15 or later — only for callers requesting
  `import_url` conversion. On Unix, conversion launches the
  converter directly (`execve`, no shell fallback) on qualified
  targets (Linux, Android LP64, macOS, FreeBSD, NetBSD,
  OpenBSD); other Unix targets refuse typed before fork.
  Embedding processes should also observe the conversion host
  contracts in the crate documentation (exclusive child
  reaping, launch coordination during conversions, and
  `pthread_atfork` handler compatibility)

## Usage 💡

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

The full API surface — inventory mutators as `Transaction`
plan ops with one-shot `NbClient` wrappers, structured reads
(`show_note` and kin), typed list/search surfaces, the document
model, and error taxonomy — is catalogued in the
[API documentation](https://docs.rs/nb-api).

### Configuration

`Config` controls notebook resolution, commit signing, and
network/gate bounds:

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `notebook` | `Option<String>` | `None` | Default notebook name |
| `create_notebook` | `bool` | `true` | Automatically create missing notebooks |
| `allow_top_level_notes` | `bool` | `false` | Allow notes at notebook root without a folder |
| `nbrc_mode` | `ResolutionMode` | parse-when-present | `~/.nbrc` handling (never executes by default) |
| `gate_timeout` | `Duration` | `60s` | Max wait for the internal notebook gate |
| `disable_commit_signatures` | `bool` | `true` | Suppress signing on automated commits (`--no-gpg-sign`); `false` defers entirely to user git configuration |
| `access_network` | `bool` | `false` | Allow `import_url` fetches (default: zero network activity) |

Notebook resolution order: per-command `notebook` argument,
then `Config.notebook`, then a Git-derived default from the
master worktree path. The `NB_MCP_NOTEBOOK` environment variable
is not read by `nb-api`; consumer servers resolve it themselves
before constructing `Config`.

### Cargo Features

| Feature | Default | Description |
|---------|---------|-------------|
| `schemars` | disabled | Adds `JsonSchema` derive to public wire types (`ShowNote`, `NoteTarget`, `LineEdit`, `NbError`, `Fingerprint`, `SearchMode`, `TaskStatus`, …) for MCP tool schemas |
| `testing` | disabled | Exposes the `nb_api::testing` module with `NbTestEnv` and friends; pulls in `tempfile` as a dependency. Use for integration tests of consumers. |
| `testing-tokio` | disabled | Within `nb_api::testing`, reveals the async helpers `NbTestEnv::configure_tokio` and `NbTestEnv::nb_command_async`. Pair with `testing` to reach the async helpers. |

## Documentation 📚

- API reference: <https://docs.rs/nb-api>
- Changelog: <https://github.com/emcd/nb-api/blob/master/CHANGELOG.md>

## Contribution 🤝

Contribution to this project is welcome! However, it must follow the [code of
conduct](https://emcd.github.io/documentation-common/v1/sphinx-html/common/conduct.html)
for the project.

Please file bug reports and feature requests in the [issue
tracker](https://github.com/emcd/nb-api/issues) or submit
[pull requests](https://github.com/emcd/nb-api/pulls) to
improve the source code or documentation.

For development guidance and standards, please see the [development
guide](https://emcd.github.io/documentation-common/v1/sphinx-html/common/contribution.html).

## Additional Indicia

[![Last Commit](https://img.shields.io/github/last-commit/emcd/nb-api)](https://github.com/emcd/nb-api/)
[![Copier](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/copier-org/copier/master/img/badge/badge-grayscale-inverted-border-orange.json)](https://github.com/copier-org/copier)
[![pre-commit](https://img.shields.io/badge/pre--commit-enabled-brightgreen?logo=pre-commit)](https://github.com/pre-commit/pre-commit)
[![Rust](https://img.shields.io/badge/language-Rust-orange?logo=rust)](https://www.rust-lang.org/)
[![Downloads](https://img.shields.io/crates/d/nb-api)](https://crates.io/crates/nb-api/)

## Other Projects by This Author 🌟

* [agentmux](https://github.com/emcd/agentmux/) ([agentmux](https://crates.io/crates/agentmux/) on crates.io)

  📡 Provides **relays for inter-agent communication** and a single pane of glass for managing multiple agent harness sessions.

* [cistella](https://github.com/emcd/cistella/) ([cistella](https://crates.io/crates/cistella/) on crates.io)

  🧺 A **sandboxing application** which **isolates agent sessions** via various technologies.

* [nb-mcp-server](https://github.com/emcd/nb-mcp-server/) ([nb-mcp-server](https://crates.io/crates/nb-mcp-server/) on crates.io)

  📓 An MCP server for `nb` notebooks offering **LLM-friendly note-taking**.

* [python-accretive](https://github.com/emcd/python-accretive/) ([accretive](https://pypi.org/project/accretive/) on PyPI)

  🌌 A Python library package which provides **accretive data structures** - collections which can grow but never shrink.

* [python-classcore](https://github.com/emcd/python-classcore/) ([classcore](https://pypi.org/project/classcore/) on PyPI)

  🏭 A Python library package which provides **foundational class factories and decorators** for providing classes with attributes immutability and concealment and other custom behaviors.

* [python-detextive](https://github.com/emcd/python-detextive/) ([detextive](https://pypi.org/project/detextive/) on PyPI)

  🕵️ A Python library which provides consolidated text detection capabilities for reliable content analysis. Offers MIME type detection, character set detection, and line separator processing.

* [python-dynadoc](https://github.com/emcd/python-dynadoc/) ([dynadoc](https://pypi.org/project/dynadoc/) on PyPI)

  📝 A Python library package which bridges the gap between **rich annotations** and **automatic documentation generation** with configurable renderers and support for reusable fragments.

* [python-falsifier](https://github.com/emcd/python-falsifier/) ([falsifier](https://pypi.org/project/falsifier/) on PyPI)

  🎭 A very simple Python library package which provides a **base class for falsey objects** - objects that evaluate to `False` in boolean contexts.

* [python-frigid](https://github.com/emcd/python-frigid/) ([frigid](https://pypi.org/project/frigid/) on PyPI)

  🔒 A Python library package which provides **immutable data structures** - collections which cannot be modified after creation.

* [python-ictr](https://github.com/emcd/python-ictr/) ([ictr](https://pypi.org/project/ictr/) on PyPI)

  🖋️ **Non-Intrusive Debugging** - A Python library which provides flavored traces, configuration hierarchies, customized outputs, and ready-made recipes for logging and debug printing.

## License 📄

This project is licensed under the terms of the Apache-2.0 license.
