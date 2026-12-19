## Why

0.5.x store resolution swapped the two error arms of the rc
read against the v0.4.6 baseline (verified at tag `v0.4.6`,
`resolve_store_dir`): baseline maps `NotFound` to the default
store unconditionally and every other read error to a hard
`NbError::Io { path, source }`; 0.5.2 instead hard-errors
`ValidationError` for a missing *custom* `NBRC_PATH` and
warns-and-treats-as-absent every other read failure
(`src/nbrc/mod.rs`, the `read_to_string` match in
`resolve_with`). Consequences proven by downstream repro
(Nbspec Owner, escalated 2026-12-18; tracked as
`nb-api:issues/37`): an unreadable rc — permission denied,
a directory, or invalid UTF-8 arriving over a one-shot FIFO —
silently resolves to the default store and exits clean,
where baseline hard-errored at first resolution. Nbspec's
adoption stack is held pending this upstream fix in a
lockable 0.5.x; no app-level compatibility layer can close it
with the current API (validating a one-shot stream consumes
the source the resolver then reopens).

## What Changes

- **BREAKING** (pre-1.0, parity restoration): the rc read
  error arms swap back to baseline semantics in both
  `ParseNbrc` and `EvaluateNbrc` modes:
  - `NotFound` — for a custom `NBRC_PATH` or the default
    `~/.nbrc` alike — is treated as an absent rc: resolution
    falls through to the explicit `NB_DIR` seeding, else the
    default store. The missing-custom-`NBRC_PATH`
    `ValidationError` is deleted.
  - Every other read error (permission denied, is-a-directory,
    invalid UTF-8, …) fails the resolution typed
    `NbError::Io { path: <rc path>, source }` — no fallback,
    no warn-and-absent.
- Precedence, mode semantics, rc parsing/evaluation, and the
  selected-path absolute gate are unchanged: only the two
  error arms of the read match change treatment. In
  `EvaluateNbrc` the evaluation read already propagates
  errors; the first-read hard error now precedes it uniformly
  (previously an invalid-UTF-8 rc silently skipped evaluation
  entirely in both modes).
- Out of scope (explicitly): per-client store-root caching
  and any bytes-injection surface. This change restores
  first-resolution parity only; repeated per-operation
  re-resolution semantics are unchanged.
- Ships in 0.5.3 together with the execve converter launch
  (operator sequencing 2026-12-18) so downstream adoption
  unblocks without waiting for the regex/binary cycles.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nbrc-resolution`: the No-refusal requirement gains the rc
  read-error contract (absent on `NotFound`, hard `Io` error
  otherwise) with scenarios for missing custom/default rc and
  unreadable/invalid rc.

## Impact

- `src/nbrc/mod.rs`: the two read-match arms swap treatments
  (missing-custom `ValidationError` arm deleted; the
  warn-and-absent arm becomes `return Err(NbError::Io { … })`
  mirroring the baseline shape). Module rustdoc updated where
  it describes the old treatments.
- Tests: flip the pinned missing-custom expectations
  (`resolve_explicit_rc_path` and matrix pins), add hard-error
  pins for directory rc, invalid-UTF-8 regular rc, and the
  downstream FIFO repro (one-shot writer supplies invalid
  UTF-8 → typed `Io`, never silent default store), plus
  missing-custom fallthrough pins (explicit seeding and
  default store).
- Docs: CHANGELOG `[Unreleased]` breaking-audit entries for
  both behavior changes (missing-custom now falls through;
  unreadable rc now hard-errors), recorded with the 0.5.3
  release audit. No API signature changes; `ResolutionMode`
  rustdoc gains the read-error contract where it describes
  preset/fallback behavior.
- Deferred (separate decisions, not this change): per-client
  resolution caching, bytes injection (`issues/37` asks 2–3).
