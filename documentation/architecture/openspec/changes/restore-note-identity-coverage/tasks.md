## 1. Shared baseline helper + pilot

- [x] 1.1 Add file-local `assert_notebook_settled` + `git_capture` to `tests/integration/note_identity.rs` (strict: HEAD peels, tree clean; plain `git`, scrubbed env, no client, no `nb`, no loops).
- [x] 1.2 Convert all 22 tests to `NbTestEnv::new_hermetic()` with one strict baseline assert at each closure start; keep Unix gates and all assertions byte-identical.

## 2. Validation

- [x] 2.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `note_identity` execution on Linux. (Linux recorded: 22/22 plus hermetic proof.)
- [ ] 2.2 Record named `note_identity` execution on Windows for the exact tip and attach the run reference to the change.
