## 1. Shared postcondition helper

- [x] 1.1 Add file-local `assert_notebook_settled` + `git_capture` to `tests/integration/native_lists.rs` in the EOL shape (plain `git rev-parse --verify HEAD^{commit}` non-empty, `git status --porcelain` showing no non-`??` entries, scrubbed env, no client, no `nb`, no loops).
- [x] 1.2 Convert `native_list_notes_typed_covers_scope` to `NbTestEnv::new_hermetic()` with a setup postcondition; keep all listing assertions byte-identical (pilot replay for this file).

## 2. Scope listings conversions

- [x] 2.1 Convert `native_list_folders_typed_covers_scope`, `native_show_notebook_status_reports_git_state`, `native_search_notes_typed_matches_text` to `hermetic()` with setup postconditions; keep assertions byte-identical.
- [x] 2.2 Convert `native_task_surfaces_enumerate_todos`, `native_read_side_audit_pins_edge_posture` (keeping the inline `#[cfg(unix)]` non-UTF8 block gated), `native_todo_state_prefers_explicit_checkbox` to `hermetic()`; keep assertions byte-identical.

## 3. Gated + remaining conversions

- [x] 3.1 Convert `native_listings_skip_special_files` (stays `#[cfg(unix)]`), `native_document_kind_matches_parser_dispatch`, `native_leading_slash_scopes_are_not_found`, `native_virtual_index_rejects_nested_basenames`, `native_list_todos_surfaces_malformed` to `hermetic()`; keep gates and assertions byte-identical.

## 4. Validation

- [x] 4.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `native_lists` execution on Linux. (Linux recorded: 12/12 plus hermetic proof.)
- [x] 4.2 Record named `native_lists` execution on Windows for the exact tip and attach the run reference to the change. (Exact-tip master run 46574780722 at 2f3fadc: native_lists 11/11 Windows-applicable — 12th is Unix-only — overall Windows 144 passed with only the 2 pre-existing checkpoint-race reds; Ubuntu green.)
