# native-lists-coverage Specification

## Purpose
Define hermetic listing coverage: every listing scenario runs on the git-only fixture with settled-repo postconditions and no `nb` spawns.

## Requirements

### Requirement: Listing scenarios run on the hermetic fixture

Each `native_lists` scenario SHALL construct its notebook via `NbTestEnv::new_hermetic()` (synchronous git setup, no `nb` spawn) and SHALL exercise the public client against that notebook.

#### Scenario: Hermetic setup for every lists test

- **WHEN** any `native_lists` test initializes its environment
- **THEN** no `nb` process is spawned during setup and the notebook root is a git worktree with a resolvable `HEAD`.

#### Scenario: Existing listing assertions preserved

- **WHEN** the converted tests run
- **THEN** every pre-existing listing assertion (paths, scopes, filters, counts, states, edge posture) holds unchanged from the nb-backed version.

### Requirement: Settled-repo postconditions accompany listing assertions

Each converted test SHALL assert the notebook repo is settled (HEAD peels to a commit, no tracked dirt) after seeding, before the listing assertions run. The lists corpus seeds raw files straight to disk (untracked by design), so untracked `??` entries are expected; modified/tracked entries are not.

#### Scenario: Postconditions fail loudly on dirt

- **WHEN** `HEAD` is unresolvable or `git status --porcelain` shows any entry that is not an untracked `??` entry
- **THEN** the test fails with the HEAD/tree output attached, without retry loops or sleeps.

#### Scenario: Postcondition checks spawn no `nb`

- **WHEN** the settled-repo probe runs
- **THEN** it invokes only plain `git` with scrubbed env and never the `nb` CLI or the client under test.

#### Scenario: Unix gates stay scoped to platform assertions

- **WHEN** the special-files test or the non-UTF8-name block runs
- **THEN** the `#[cfg(unix)]` gates remain on the platform-specific assertions while fixture setup itself is hermetic on all platforms.
