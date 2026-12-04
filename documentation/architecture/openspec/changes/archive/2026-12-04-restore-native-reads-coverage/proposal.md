## Why

The `native_show_spawns_no_nb` test in `tests/integration/native_reads.rs` still builds its notebook through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb` during fixture setup, then arms a counting `PATH` shim only for the read battery. That setup preserves the Windows checkpoint-race family Quasar scoped in `nb-api:issues/13`, and the armed window proves at most no spawns through that shim after setup — not setup-inclusive independence. Quasar arbitration (agentmux `e65fe9c5`, ruling Q1) requires the conversion: hermetic fixture and seed with the tripwire armed before fixture construction, an executable-override check, and a positive control proving interception works. The lists, guard, identity, tags, and transaction batches (all pushed, qualified) proved the replay pattern.

## What Changes

- Convert `native_show_spawns_no_nb` from `NbTestEnv::new_nb_wrapper()` to `NbTestEnv::new_hermetic()`: synchronous-git setup, no `nb` spawn from construction through cleanup.
- Restructure the tripwire per the ruling as refined by Tier-1 (reviews/134): the parent test builds the counting shim and re-executes the test binary in a fresh child process with a controlled environment (child `PATH` armed with the shim first; `NB_API_TEST_NB` bound to the shim, replacing any ambient CI-set override). The child verifies both dispatch routes (bare `PATH` lookup and the fixture locator `nb_binary()` with a cold cache), runs a positive control through each route (exactly two log lines, then cleared) separate from the zero-call verdict, then runs the read battery and asserts zero spawn attempts plus a frozen tree, including after fixture drop.
- Keep the 3 ignored oracle twins (`oracle_show_matches_live_nb`, `oracle_pairs_for_path_exactness`, `oracle_pairs_for_documented_divergences`) nb-backed in the unix extended profile; keep the hermetic native counterparts in the default suite. No oracle, gate, or ignore-attribute changes in this change.
- Test-only change: no production code, no API, no behavior change. All read assertions stay byte-identical.
- Close issues/31 (un-gate native_reads tests after Windows spike) alongside, on exact-tip Windows evidence.

## Capabilities

### New Capabilities

- `native-reads-coverage`: native read-path scenarios run hermetically with a setup-inclusive no-spawn tripwire (override check plus positive control) and explicit settled-repo postconditions.

### Modified Capabilities

- None: no product requirement changes.

## Impact

- `tests/integration/native_reads.rs` only (fixture lines, tripwire restructure, shared postcondition helpers). No `src/` changes expected.
- CI: removes the last live-`nb` setup from the default-suite path of this file; evidence is named-test execution on Windows plus the full Linux suite. The 3 oracle twins stay live-`nb` in the extended profile by design.
