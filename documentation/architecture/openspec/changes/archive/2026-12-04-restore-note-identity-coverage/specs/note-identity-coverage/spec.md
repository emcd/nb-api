## ADDED Requirements

### Requirement: Identity scenarios run on the hermetic fixture

Each `note_identity` scenario SHALL construct its notebook via `NbTestEnv::new_hermetic()` (synchronous git setup, no `nb` spawn) and SHALL exercise the public client against that notebook.

#### Scenario: Hermetic setup for every identity test

- **WHEN** any `note_identity` test initializes its environment
- **THEN** no `nb` process is spawned during setup and the notebook root is a git worktree with a resolvable `HEAD`.

#### Scenario: Existing identity assertions preserved

- **WHEN** the converted tests run
- **THEN** every pre-existing identity assertion (mangled names, numeric ids, folder lines, kind mismatches, tree resolution, rollback) holds unchanged from the nb-backed version.

### Requirement: Settled baselines pin the hermetic setup

Each converted test SHALL assert the notebook repo is settled (HEAD peels to a commit, worktree clean) at closure start, before any test-owned mutation.

#### Scenario: Baselines fail loudly on dirt

- **WHEN** `HEAD` is unresolvable or `git status --porcelain` is non-empty at the baseline point
- **THEN** the test fails with the HEAD/tree output attached, without retry loops or sleeps.

#### Scenario: Baseline checks spawn no `nb`

- **WHEN** the baseline probe runs
- **THEN** it invokes only plain `git` with scrubbed env and never the `nb` CLI or the client under test.

#### Scenario: Gates stay put

- **WHEN** the Unix-gated tests run
- **THEN** the `#[cfg(unix)]` gates remain on the platform-specific parts while fixture setup itself is hermetic on all platforms.
