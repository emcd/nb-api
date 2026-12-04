## Why

The `note_identity` suite (22 tests: mangling, numeric ids, collisions, timestamps, delete/move/add-folder, concurrency, wrong-kind coverage, virtual tree, backslash paths, snapshots, rollback) still builds every notebook through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb`. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, gating native-behavior coverage on a live harness it does not need. The EOL, lists, and guard batches (pushed, qualified) proved the replay pattern: hermetic fixture plus settled-repo postconditions, per-batch Windows evidence.

## What Changes

- Convert all 22 `note_identity` tests from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn, one strict baseline postcondition (HEAD peels, tree clean) at each test's closure start — before any test-owned mutation.
- Test-only change: no production code, no API, no behavior change. All identity assertions stay byte-identical; only fixture construction and added postconditions change.
- Keep the Unix gates where they are (5 tests: delete_blanks, list_empty_subfolder, backslash resolution, snapshot, rollback). Hermetic setup works under both.
- Close issues/27 (un-gate note_identity after Windows spike) alongside, on exact-tip Windows evidence.

## Capabilities

### New Capabilities

- `note-identity-coverage`: note-identity scenarios run hermetically with an explicit settled-baseline postcondition per test.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/note_identity.rs` only (fixture lines + shared postcondition helper). No `src/` changes expected.
- CI: removes 22 live-`nb` setups from the Windows path for this file — the largest native-only batch so far; evidence is named-test execution on Windows plus the full Linux suite. Later batches (tasks_tags, transaction, show-misc, native_reads) are out of scope.
