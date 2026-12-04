## Why

The `native_reads_guard` suite (guardrails: shadowed ids, never-create policy, I/O failures, contention consistency, non-UTF8 selectors, platform backslashes, default-store resolution, entity kinds, one-shot writes/reads) still builds most notebooks through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb`. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, gating native-behavior coverage on a live harness it does not need. The EOL and native_lists batches (both archived/pushed) proved the replay pattern: hermetic fixture plus settled-repo postconditions, per-batch Windows evidence. Two guard tests are already hermetic from S4 (shadowed ids, I/O failures); this batch converts the remaining 9 fixture-backed default tests.

## What Changes

- Convert 9 `native_reads_guard` tests from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn, settled postconditions matched to each test's dirt shape (strict clean-tree where the setup commits, untracked-allowing where `seed()` leaves raw files, none where the test's subject is a missing notebook).
- Test-only change: no production code, no API, no behavior change. All guard assertions stay byte-identical; only fixture construction and added postconditions change.
- Keep the 2 ignored oracle twins nb-backed, keep the Unix gates where they are (`native_io_failures_are_not_not_found`, `oracle_pairs_for_unreadable_files`, `native_write_oneshots_spawn_no_nb`, inline backslash blocks). Hermetic setup works under both.
- `entity_kind_wire_shapes_round_trip` needs no fixture (pure serde round-trip) and is untouched.
- Close issues/26 (un-gate native_reads_guard after Windows spike) alongside, on exact-tip Windows evidence.

## Capabilities

### New Capabilities

- `native-reads-guard-coverage`: read-path guardrail scenarios run hermetically with explicit settled-repo postconditions matched to each test's dirt shape.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/native_reads_guard.rs` only (fixture lines + shared postcondition helper). No `src/` changes expected.
- CI: removes 9 live-`nb` setups from the Windows path for this file; evidence for this batch is named-test execution on Windows plus the full Linux suite. Later batches (note_identity, tasks_tags, transaction, show-misc, native_reads) are out of scope.
