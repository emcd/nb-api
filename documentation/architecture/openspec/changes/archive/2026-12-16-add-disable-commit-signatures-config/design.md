## Context

Signing is suppressed at exactly two production sites in
`src/git.rs`: the checkpoint commit (`notebook_commit_all`, with
`--no-gpg-sign` appended to the commit argv) and the notebook
initialization commit (`--no-gpg-sign` before `[nb] Initialize`).
Both helpers are free functions over the notebook root; neither
sees `Config`. The name and default were settled upstream of this
proposal (operator + downstream, 2026-12-14): the rejected
alternative `sign_commits` implied the library could turn signing
on, which it cannot — it owns no identity or agent relationship.
The real choice is override-the-user-config (today) versus
defer-to-the-user-config.

## Goals / Non-Goals

**Goals:**

- `disable_commit_signatures: bool = true` on `Config`; default
  behavior byte-identical (same argv at both commit sites).
- `false` literally omits `--no-gpg-sign`: no flag substitution, no
  library-side config reads, no signer machinery.

**Non-Goals:**

- No key management, agent lifecycle, pinentry handling, or
  signing-identity selection — deferral needs none of these because
  the library never signs.
- No per-call override: the control lives on `Config` only (the
  same pattern as `access_network`), letting consumers map their
  own CLI/env surface onto it.
- No timeout or stdio changes to git spawns.

## Decisions

### D1: Thread a plain `bool` from `Config` through `NbClient`

`NbClient` stores the value at construction (beside
`default_notebook`); the two `src/git.rs` helpers take it as a
parameter and append `--no-gpg-sign` iff `true`. No environment
variables, no globals — behavior stays a pure function of the
client's configuration, testable per client.

### D2: `false` means "omit and defer", nothing more

The helpers must not substitute `--gpg-sign`, set
`-c commit.gpgsign=...`, or read `user.signingkey`. Whatever the
user's repo/global config says is what git does; failures (missing
key, dead agent) surface through the existing typed
`CommandFailed` path unchanged.

### D3: Document the agent/pinentry consequence on the field

Rustdoc on the field states: with `false`, git may invoke the
configured signer or agent from inside library subprocesses;
server/daemon deployments pairing `false` with
`commit.gpgsign=true` own their pinentry/agent story (an
unattended prompt surface is a deployment misconfiguration, not a
library hang to engineer around here). This is guidance, not a
new runtime behavior.

### D4: Behavioral pin tests through the real initializer, stub signer

Pins must reach the actual lifecycle paths, so signing
requirement is configured **before creation** via the isolated
fixture `HOME` gitconfig (the seam that is effective for both
`git init`-time and later commits — a pre-created repo would
bypass the initializer, since `src/git.rs` initializes an empty
directory and commits in one operation):

- HOME config: `commit.gpgsign=true`, `gpg.program` (and
  `gpg.openpgp.program`) pointing at a test stub signer script in
  a tempdir. The stub appends an invocation record to a marker
  file and exits 1: deterministic, noninteractive, and observable
  — failures cannot be attributed to ambient agents, missing
  author identity, or a skipped initializer.
- Default (`true`): client creation initializes the missing
  notebook and a transaction commits; stub marker stays absent.
- Opt-out (`false`): initialization against the missing notebook
  invokes the stub (marker present) and surfaces the typed git
  failure; no committable notebook results. Pinned separately for
  the transaction path on an existing notebook: signer failure
  fails the commit typed with `HEAD`/index/worktree unchanged
  (existing rollback contract).
- Opt-out with `commit.gpgsign=false` in HOME config: stub never
  invoked, commits succeed unsigned — deferral's common case.

The stub lives in test tempdirs only; shipped fixture setup is
unchanged. Production spawn env scrubbing already strips
`GIT_CONFIG_*` env overrides, so HOME-file config is the correct
effective channel and doubles as proof the scrub does not defeat
the pin.

## Risks / Trade-offs

- **Deferred signing can fail or stall in server contexts** —
  accepted and documented (D3); the default never defers, and
  opting out is explicit. Existing spawn stdio posture is
  unchanged (see crate docs on the Windows host precondition,
  which now also covers agent/pinentry descendants under `false`).
- **Exhaustive `Config` literals downstream break** — pre-1.0
  policy accepts this with audit notes; `..Default::default()`
  keeps the default identical.
- **Two-site threading risk** — mitigated by D4's behavioral pins
  at both the init and checkpoint paths (a missed site fails one
  of the two `false` cases).
