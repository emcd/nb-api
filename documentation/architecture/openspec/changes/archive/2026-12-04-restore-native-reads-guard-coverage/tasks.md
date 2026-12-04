## 1. Shared postcondition helpers

- [x] 1.1 Add file-local `assert_notebook_settled` (strict: HEAD peels, tree clean) + `assert_notebook_settled_untracked_ok` (HEAD peels, no non-`??` entries) + `git_capture` to `tests/integration/native_reads_guard.rs` in the lists shape.
- [x] 1.2 Convert `native_reads_never_create_notebooks` to `NbTestEnv::new_hermetic()` with a strict setup postcondition; keep policy assertions byte-identical (pilot replay for this file).

## 2. Transaction-seeded conversions (strict)

- [x] 2.1 Convert `native_reads_stay_consistent_under_contention`, `native_non_utf8_keeps_requested_selector` (assert after the seed commit only — the raw overwrite after is the test subject), `native_backslash_traversal_is_platform_scoped` (assert after the seed commit only — platform blocks after), `native_write_oneshots_spawn_no_nb` (keeps `#[cfg(unix)]` shim gate) to `hermetic()`; keep assertions byte-identical.

## 3. Seed-based + special conversions

- [x] 3.1 Convert `native_classify_reports_entity_kinds` (relaxed), `native_oneshot_resolution_matches_native_table` (seed then `git_commit_all` — strict holds), `native_oneshot_duplicates_are_not_found` (relaxed) to `hermetic()` with matching postconditions; convert `native_reads_resolve_default_without_nb_dir` to `hermetic()` with NO settled assert (subject notebook missing by design — document why inline).

## 4. Validation

- [x] 4.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `native_reads_guard` execution on Linux. (Linux recorded: 12/12 plus hermetic proof.)
- [x] 4.2 Record named `native_reads_guard` execution on Windows for the exact tip and attach the run reference to the change. (Recorded 2026-12-04 at pushed SHA `4c80bfb`, code-identical to master: run 47274260318 fully green attempt-1 — 10 `native_reads_guard::` green by name on Windows, tripwire statically absent.)
