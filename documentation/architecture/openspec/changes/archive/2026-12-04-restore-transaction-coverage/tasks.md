## 1. Shared baseline helpers + conversions

- [x] 1.1 Add file-local `assert_notebook_settled` to `tests/integration/transaction.rs` (strict, reusing `git_capture`) and to `tests/integration/transaction_pinning.rs` (strict, reusing its `git_capture`).
- [x] 1.2 Convert all 25 `transaction.rs` tests and all 6 `transaction_pinning.rs` tests to `NbTestEnv::new_hermetic()` with one strict baseline assert at each closure start; keep the Unix gates and all assertions byte-identical.

## 2. Validation

- [x] 2.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `transaction` + `transaction_pinning` execution on Linux. (Linux recorded: 31/31 plus hermetic proof.)
- [x] 2.2 Record named execution on Windows for the exact tip and attach the run reference to the change. (Recorded 2026-12-04 at pushed SHA `4c80bfb`, code-identical to master: run 47274260318 fully green attempt-1 — 23 `transaction::` + 4 `transaction_pinning::` green by name on Windows, tripwire statically absent.)
