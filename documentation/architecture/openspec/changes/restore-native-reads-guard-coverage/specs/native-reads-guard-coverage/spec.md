## ADDED Requirements

### Requirement: Guard scenarios run on the hermetic fixture

Each `native_reads_guard` default scenario SHALL construct its notebook via `NbTestEnv::new_hermetic()` (synchronous git setup, no `nb` spawn) and SHALL exercise the public client against that notebook.

#### Scenario: Hermetic setup for every guard test

- **WHEN** any converted `native_reads_guard` test initializes its environment
- **THEN** no `nb` process is spawned during setup and the notebook root is a git worktree with a resolvable `HEAD`.

#### Scenario: Existing guard assertions preserved

- **WHEN** the converted tests run
- **THEN** every pre-existing guard assertion (selectors, policies, error shapes, confinement, consistency) holds unchanged from the nb-backed version.

### Requirement: Settled-repo postconditions match each test's dirt shape

Each converted test SHALL assert the repo state its setup guarantees: HEAD peels to a commit everywhere; the tree is clean after committing setups, untracked-only after `seed()`, and unchecked for the missing-notebook test whose subject exists nowhere by design.

#### Scenario: Postconditions fail loudly on dirt

- **WHEN** `HEAD` is unresolvable, or the tree shows dirt the setup shape forbids (any entry after a committing setup; any non-`??` entry after `seed()`)
- **THEN** the test fails with the HEAD/tree output attached, without retry loops or sleeps.

#### Scenario: Postcondition checks spawn no `nb`

- **WHEN** the settled-repo probe runs
- **THEN** it invokes only plain `git` with scrubbed env and never the `nb` CLI or the client under test.

#### Scenario: Gates and twins stay put

- **WHEN** the Unix-gated tests and ignored oracle twins run
- **THEN** the `#[cfg(unix)]` gates remain on the platform-specific parts and the oracle twins stay nb-backed and ignored; hermetic setup applies under both.
