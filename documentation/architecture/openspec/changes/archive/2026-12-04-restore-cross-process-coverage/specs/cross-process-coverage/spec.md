## ADDED Requirements

### Requirement: Converted flows run hermetically under a setup-inclusive tripwire on Unix, plain hermetic elsewhere

Each converted `cross_process` test SHALL construct its notebook via `NbTestEnv::new_hermetic()`. On Unix the body SHALL run inside a fresh child process under an already-armed dead-`nb` tripwire and prove zero `nb` spawn attempts from fixture construction through an explicit drop; on other platforms the identical body SHALL run plain hermetic with identical assertions.

#### Scenario: Tripwire runs isolated with a controlled environment (Unix)

- **WHEN** each converted test starts in the suite process on Unix
- **THEN** it builds the counting `nb` shim, arms a child `PATH` with the shim first, binds `NB_API_TEST_NB` to the shim, and re-executes the test binary with `--exact` plus a marker; the parent fails unless the child reports exactly one passed test and leaves no counter log behind.

#### Scenario: Both dispatch routes bind to the shim (Unix)

- **WHEN** the child starts (cold resolver cache)
- **THEN** it asserts bare `PATH` lookup for `nb` resolves to the shim itself AND `nb_binary()` returns the shim, spawns one probe per route, requires exactly two probe lines in the counter log, and clears the log before the body, so the final verdict (log absent) means zero attempts, not a dead shim.

#### Scenario: Non-Unix platforms run the identical hermetic bodies plain

- **WHEN** a converted test runs where executable-bit script dispatch is unavailable
- **THEN** it executes the same body with the same assertions and the same settled postconditions, without tripwire stages; the Windows evidence contract is green-by-name execution in the N-run plus zero `new_nb_wrapper()` uses remaining in the file. This satisfies the Q2 nb-free definition on those platforms: the hermetic fixture spawns only `git` by construction and the native path never resolves `nb` — the interception mechanism itself is proven by the Unix tripwire in the same binary, per the Q1 platform principle (unix-only shim, hermetic behavior everywhere).

#### Scenario: Converted assertions preserved under zero spawns

- **WHEN** the hermetic bodies run (external-note preservation with both-sides assertions, delete-rewrite with the preexisting external line surviving the actual delete, growing-rename refusal plus shorter-rename success, same-path collision with the writer's commit before refusal handling)
- **THEN** every pre-existing assertion holds unchanged from the nb-backed version, with settled-repo postconditions at each body's start and no log at the end, including after the explicit fixture drop.

#### Scenario: Gates removed on hermetic ground

- **WHEN** the change lands
- **THEN** none of the 4 converted tests carries `#[cfg(unix)]`, and no `new_nb_wrapper()` remains in `cross_process.rs`.

### Requirement: Splice windows are phase handoffs, not sleeps

The `splice_window_append_is_preserved` test SHALL place both concurrent batches via explicit handoffs with the production splice gates, with no timing assumption on either side, under the explicit strict/fallback placement rule in the scenario below (strict: both batches in the tail gate with collapse-proving retention; elsewhere: both batches riding window-1 sightings with narrowed retention).

#### Scenario: Production gates on sentinel handoffs when armed

- **WHEN** `NB_API_INDEX_SPLICE_HANDSHAKE_DIR` is set (testing only)
- **THEN** each splice window creates its sentinel and waits for its deletion (bounded, loud timeout), and the test appender waits for each sentinel, lands its batch inside the window, and acks; unset means zero behavior change.

#### Scenario: Splice assertions preserved with per-window placement

- **WHEN** the handoff-driven run completes
- **THEN** every pre-existing assertion (retention per platform below, deletes still blanked, surviving ids stable) holds unchanged, AND both placement flags are true — the stop file alone does not prove the appender serviced both windows. On strict, window 1 is acked empty so the settle iteration reaches the tail gate, which must open with both batches placed inside it; retention of those tail-placed bytes proves collapse engaged, since the truncate fallback would destroy them. Elsewhere both batches ride window-1 sightings (absorbed into the next base) and retention stays narrowed to the pre-splice batch. No timing assumption on either side (1 ms poll steps are synchronization, not placement).

### Requirement: issues/35 closes on the N-run proof only

The issues/35 close SHALL require 3 consecutive green Windows runs at the pushed SHA via normal concurrent QA with both qualification cases green by name, plus 1 Ubuntu run at the same SHA, with every attempt preserved and unrelated reds distinguished rather than rerun.

#### Scenario: Evidence gates the close

- **WHEN** the N-run completes
- **THEN** the run references attach to the change and issues/35 closes with Tier-1 sign-off; a single green run is qualification signal, not the close.
