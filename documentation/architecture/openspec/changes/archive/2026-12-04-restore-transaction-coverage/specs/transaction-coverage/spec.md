## ADDED Requirements

### Requirement: Transaction scenarios run on the hermetic fixture

Each `transaction` and `transaction_pinning` scenario SHALL construct its notebook via `NbTestEnv::new_hermetic()` (synchronous git setup, no `nb` spawn) and SHALL exercise the public client against that notebook.

#### Scenario: Hermetic setup for every transaction test

- **WHEN** any converted `transaction`/`transaction_pinning` test initializes its environment
- **THEN** no `nb` process is spawned during setup and the notebook root is a git worktree with a resolvable `HEAD`.

#### Scenario: Existing transaction assertions preserved

- **WHEN** the converted tests run
- **THEN** every pre-existing assertion (commit outcomes, collisions, rollbacks, pinning, revision checks) holds unchanged from the nb-backed version.

### Requirement: Settled baselines pin the hermetic setup

Each converted test SHALL assert the notebook repo is settled (HEAD peels to a commit, worktree clean) at closure start, before any test-owned mutation, fault injection, or env flip.

#### Scenario: Baselines fail loudly on dirt

- **WHEN** `HEAD` is unresolvable or `git status --porcelain` is non-empty at the baseline point
- **THEN** the test fails with the HEAD/tree output attached, without retry loops or sleeps.

#### Scenario: Baseline checks spawn no `nb`

- **WHEN** the baseline probe runs
- **THEN** it invokes only plain `git` with scrubbed env and never the `nb` CLI or the client under test.

#### Scenario: Gates stay put

- **WHEN** the Unix-gated tests run
- **THEN** the `#[cfg(unix)]` gates remain while fixture setup itself is hermetic on all platforms.
