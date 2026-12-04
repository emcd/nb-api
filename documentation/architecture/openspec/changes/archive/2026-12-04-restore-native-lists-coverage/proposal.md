## Why

The `native_lists` suite (12 typed listing tests: notes, folders, search, tasks, todos, status, edge posture) still builds notebooks through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb`. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, gating native-behavior coverage on a live harness it does not need. The EOL batch (`restore-eol-native-coverage`, archived 2026-12-01) proved the replay pattern: hermetic fixture plus settled-repo postconditions, per-batch Windows evidence.

## What Changes

- Convert the full `native_lists` batch (all 12 tests) from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn, settled postconditions after seeding.
- Test-only change: no production code, no API, no behavior change. All listing assertions stay byte-identical; only fixture construction and added postconditions change.
- Keep Unix gates where they are: `native_listings_skip_special_files` stays `#[cfg(unix)]` (special files need Unix), the non-UTF8-name block stays `#[cfg(unix)]`-gated inline. Hermetic setup works under both.
- Close eol issues/18-19 alongside (EOL batch already hermetic; un-gate tracking no longer needed).

## Capabilities

### New Capabilities

- `native-lists-coverage`: typed listing scenarios run hermetically with explicit settled-repo postconditions.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/native_lists.rs` only (fixture lines + shared postcondition helper). No `src/` changes expected.
- CI: removes 12 live-`nb` setups from the Windows path for this file; evidence for this batch is named-test execution on Windows plus the full Linux suite. Later batches (reads/guard, identity, tasks_tags, transaction, show-misc) are out of scope.
