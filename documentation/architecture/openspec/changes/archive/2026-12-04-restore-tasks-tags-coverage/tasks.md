## 1. Shared baseline helper + conversions

- [x] 1.1 Add file-local `assert_notebook_settled` + `git_capture` to `tests/integration/tasks_tags.rs` (strict: HEAD peels, tree clean; plain `git`, scrubbed env, no client, no `nb`, no loops).
- [x] 1.2 Convert all 5 tests to `NbTestEnv::new_hermetic()` with one strict baseline assert at each closure start; keep the Unix gate and all assertions byte-identical.

## 2. Validation

- [x] 2.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `tasks_tags` execution on Linux. (Linux recorded: 5/5 plus hermetic proof.)
- [x] 2.2 Record named `tasks_tags` execution on Windows for the exact tip and attach the run reference to the change. (Recorded 2026-12-04 at pushed SHA `4c80bfb`, code-identical to master: run 47274260318 fully green attempt-1 — 5 `tasks_tags::` green by name on Windows, tripwire statically absent.)
