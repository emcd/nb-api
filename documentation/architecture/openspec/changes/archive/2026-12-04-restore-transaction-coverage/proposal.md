## Why

The `transaction` + `transaction_pinning` suites (31 tests: collect-then-commit, collisions, dirt handling, folder ops, lock contention, pinned-store races, revision asserts) still build every notebook through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb`. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, gating native-behavior coverage on a live harness it does not need. The EOL, lists, guard, identity, and tags batches (all pushed, qualified — identity and tags fully green) proved the replay pattern: hermetic fixture plus settled-repo postconditions, per-batch Windows evidence.

## What Changes

- Convert all 31 tests (`transaction.rs` × 25, `transaction_pinning.rs` × 6) from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn, one strict baseline postcondition (HEAD peels, tree clean) at each test's closure start.
- Test-only change: no production code, no API, no behavior change. All transaction assertions stay byte-identical.
- Keep the Unix gates where they are (5 tests across both files: symlink replacement/refusal, canonical drift, index status annotation). Hermetic setup works under both.
- Close issues/29 (un-gate transaction mutating tests after Windows spike) alongside, on exact-tip Windows evidence.

## Capabilities

### New Capabilities

- `transaction-coverage`: transaction and pinned-store scenarios run hermetically with an explicit settled-baseline postcondition per test.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/transaction.rs` and `tests/integration/transaction_pinning.rs` only (fixture lines + shared postcondition helpers). No `src/` changes expected.
- CI: removes 31 live-`nb` setups from the Windows path — the largest batch so far; evidence is named-test execution on Windows plus the full Linux suite. Later batches (show-misc, native_reads) are out of scope.
