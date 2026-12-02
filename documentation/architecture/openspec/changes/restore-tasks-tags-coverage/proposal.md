## Why

The `tasks_tags` suite (5 tests: notebook-scoped task listing, empty-scope behavior, tag shrink/remove edits) still builds every notebook through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb`. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, gating native-behavior coverage on a live harness it does not need. The EOL, lists, guard, and identity batches (all pushed, qualified — identity fully green) proved the replay pattern: hermetic fixture plus settled-repo postconditions, per-batch Windows evidence.

## What Changes

- Convert all 5 `tasks_tags` tests from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn, one strict baseline postcondition (HEAD peels, tree clean) at each test's closure start.
- Test-only change: no production code, no API, no behavior change. All task/tag assertions stay byte-identical.
- Keep the Unix gate on `list_tasks_notebook_scope_covers_nested_folders`. Hermetic setup works under both.
- Close issues/28 (un-gate tasks_tags after Windows spike) alongside, on exact-tip Windows evidence.

## Capabilities

### New Capabilities

- `tasks-tags-coverage`: task/tag scenarios run hermetically with an explicit settled-baseline postcondition per test.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/tasks_tags.rs` only (fixture lines + shared postcondition helper). No `src/` changes expected.
- CI: removes 5 live-`nb` setups (4 Windows-applicable; the 5th is Unix-gated) from the Windows path for this file; evidence is named-test execution on Windows plus the full Linux suite. Later batches (transaction, show-misc, native_reads) are out of scope.
