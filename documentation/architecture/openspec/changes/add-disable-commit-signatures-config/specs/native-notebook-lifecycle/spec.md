## MODIFIED Requirements

### Requirement: Pinned notebook layout and immediate usability

A notebook SHALL be a `$NB_DIR/<name>` directory containing `.git` (the existing validity probe) with a resolvable `HEAD` (initial commit at create time). `.index` files are created lazily by the index code as today; no other marker files are required. Initialization signing is governed by `disable_commit_signatures` (see the signing control requirement): suppression applies only in the default mode.

#### Scenario: Created notebook is immediately committable

- **WHEN** a notebook is created and a `Transaction` adding a note commits against it with no intervening steps
- **THEN** the commit SHALL succeed and `HEAD` SHALL advance past the initial commit

#### Scenario: Initialization commits without signing

- **WHEN** the isolated git config requires commit signing and `disable_commit_signatures` is `true` (the default)
- **THEN** native creation SHALL still succeed: the initial commit is made with signing explicitly suppressed, matching the transaction commit policy

#### Scenario: Initialization defers signing when opted out

- **WHEN** the isolated git config requires commit signing and `disable_commit_signatures` is `false`
- **THEN** creation SHALL be subject to configured git success: the flag is omitted and a signing failure SHALL surface as the existing typed git failure instead of being suppressed into success

#### Scenario: Existing unrelated directory is never initialized

- **WHEN** ensure/create targets a path that exists but is not a valid notebook (plain directory without `.git`)
- **THEN** the system SHALL refuse with a typed not-a-notebook failure and SHALL NOT run `git init` inside it or remove anything

#### Scenario: Malformed repo surfaces verbatim

- **WHEN** the notebook directory has `.git` but `HEAD` is unresolvable or git operations fail
- **THEN** the underlying git failure SHALL surface unmasked (no reclassification to `NotFound`)

#### Scenario: Discovery I/O propagates

- **WHEN** probing the notebook directory hits an I/O error other than missing (permissions, etc.)
- **THEN** the system SHALL return a typed `Io` failure rather than treating it as absence

## ADDED Requirements

### Requirement: Commit signing suppression control

`Config` SHALL carry `disable_commit_signatures: bool`, defaulting
to `true`. When `true`, every automated commit the library creates
(notebook initialization and checkpoint/transaction commits) SHALL
pass `--no-gpg-sign` to git, exactly as before this change. When
`false`, the library SHALL omit the flag entirely and SHALL NOT
read, set, or override any signing configuration: whether git
signs is decided solely by the user's git configuration. The
library SHALL NOT perform key selection, agent management, or
pinentry handling in either mode.

#### Scenario: Default suppresses signing

- **WHEN** `disable_commit_signatures` is unset (default `true`),
  the isolated HOME git config sets `commit.gpgsign=true` with a
  stub signing program, and a notebook is created and committed
  against
- **THEN** initialization and transaction commits SHALL succeed
  and the stub signer SHALL NOT be invoked (marker absent),
  proving suppression reaches both git invocations

#### Scenario: Opt-out defers to user configuration

- **WHEN** `disable_commit_signatures` is `false` under the same
  signing-required isolated config whose stub signer fails
  deterministically
- **THEN** the stub signer SHALL be invoked (marker present) and
  the commit SHALL fail with the existing typed git failure,
  proving git attempted to sign with the flag omitted; no library
  signing machinery SHALL intervene

#### Scenario: Opt-out transaction failure rolls back

- **WHEN** an opted-out (`false`) transaction commit fails at the
  signer on an existing notebook
- **THEN** `HEAD`, `.index`, and worktree contents SHALL be
  unchanged (no partial note effects), consistent with the
  existing transaction rollback contract

#### Scenario: Opt-out with non-signing configuration

- **WHEN** `disable_commit_signatures` is `false` and the user git
  configuration does not require signing
- **THEN** commits SHALL succeed unsigned, identical in outcome to
  the default mode under such a configuration
