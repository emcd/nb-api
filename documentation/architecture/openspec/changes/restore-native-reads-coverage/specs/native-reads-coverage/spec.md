## ADDED Requirements

### Requirement: Read-path no-spawn proof is setup-inclusive

The `native_show_spawns_no_nb` test SHALL construct its notebook via `NbTestEnv::new_hermetic()` inside a fresh child process under an already-armed dead-`nb` tripwire, and SHALL prove zero `nb` spawn attempts from fixture construction through cleanup.

#### Scenario: Tripwire runs isolated with a controlled environment

- **WHEN** the test starts in the suite process
- **THEN** it creates the counting `nb` shim, arms a child `PATH` with the shim first, binds `NB_API_TEST_NB` to the shim (replacing any ambient override, including the CI-set one), and re-executes the test binary with `--exact` plus a marker env var; the parent fails unless the child reports exactly one passed test.

#### Scenario: Both dispatch routes bind to the shim

- **WHEN** the child starts (cold resolver cache)
- **THEN** it asserts bare `PATH` lookup for `nb` resolves to the shim itself AND `nb_binary()` (the fixture locator) returns the shim, so neither dispatch route can reach a real binary.

#### Scenario: Positive control proves interception on each route

- **WHEN** both routes are bound
- **THEN** the child spawns one probe per route (bare name and absolute locator path), asserts both fail, requires exactly two probe lines in the counter log, and clears the log before the battery, so the final verdict (log absent) means zero attempts, not a dead shim.

#### Scenario: Read battery preserves assertions under zero spawns

- **WHEN** the battery runs (show, lines, search, and source-bytes surfaces over representative ids, plus folder and missing typed errors)
- **THEN** every pre-existing assertion holds unchanged and the counter log remains absent, with the notebook tree frozen across the run.

#### Scenario: Cleanup spawns nothing

- **WHEN** the battery is done
- **THEN** the child drops the fixture under the armed tripwire and asserts the log is still absent, and the parent re-asserts absence after child exit, covering construction, operation, and teardown.

### Requirement: Oracle twins stay live in the extended profile

The 3 ignored oracle twins SHALL keep their `new_nb_wrapper()` fixtures, gates, and ignore attributes; the hermetic native counterparts SHALL stay in the default suite.

#### Scenario: No oracle drift in this change

- **WHEN** the change lands
- **THEN** `oracle_show_matches_live_nb`, `oracle_pairs_for_path_exactness`, and `oracle_pairs_for_documented_divergences` are byte-identical in fixture, gate, and ignore status, and the extended oracle profile still selects them by name with pinned `nb`.
