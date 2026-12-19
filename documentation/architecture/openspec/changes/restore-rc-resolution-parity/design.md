## Context

`src/nbrc/mod.rs` `resolve_with` reads the rc with
`read_to_string` in `ParseNbrc`/`EvaluateNbrc` modes and
matches three ways: `Ok(text)` proceeds to parse/evaluate;
`NotFound` resolves to a `ValidationError` when the path came
from a custom `NBRC_PATH`, otherwise absent; any other error
warns and is treated as absent. Store selection then falls
through explicit `NB_DIR` seeding to the default store when
the rc text is absent.

Verified against tag `v0.4.6` (`resolve_store_dir`): baseline
maps `Err(NotFound)` to `~/.nb` unconditionally (no
custom/default distinction) and every other `Err(e)` to
`return Err(NbError::Io { path: rc_path, source: e })`. The
0.5.x line (via the nbrc-mode rework) swapped both treatments.
Downstream repro (Nbspec Owner): `NBRC_PATH` naming a
one-shot FIFO rc whose single writer supplies invalid UTF-8
hard-errored at first resolution on 0.4.6 (`InvalidData`) and
silently loads the default store on 0.5.2. The same
warn-and-absent applies to permission-denied and
directory rc paths in `ParseNbrc`, and in `EvaluateNbrc` it
additionally skips evaluation entirely for such rc files
(baseline evaluated-or-errored).

## Goals / Non-Goals

**Goals:**

- Restore baseline first-resolution semantics exactly: rc
  `NotFound` (custom or default) → absent, fallthrough per
  existing precedence; any other rc read error → typed hard
  `NbError::Io` naming the rc path, in both parse and
  evaluate modes.
- Delete the consumer-side workarounds this enables
  downstream (their own probe/classification layer becomes
  unnecessary for first-resolution parity).

**Non-Goals:**

- Per-client store-root caching (repeated resolution of a
  one-shot stream remains the caller's known constraint;
  separately tracked as `issues/37` ask 2).
- Any bytes-injection API (ask 3).
- Precedence restructuring: explicit-seeding order, mode
  selection, parse/evaluate behavior, and the absolute-path
  gate are untouched. The baseline's `~/.nb` fallthrough
  lands in the current architecture's absent flow (explicit
  seeding first, then default store), which is the 0.5.x
  precedence-correct equivalent.

## Decisions

### D1: Swap the two read-match arms, keep the absent flow

In the `read_to_string` match:

- `Err(NotFound)` → `None` (absent) unconditionally — the
  custom-path `ValidationError` arm is deleted. The existing
  `(mode, None)` fallthrough then applies explicit seeding
  or the default store, for custom and default rc paths
  alike.
- `Err(e)` (any other kind) → `return Err(NbError::Io {
  path: rc_path.clone(), source: e })`, mirroring the
  baseline arm's shape and the crate's `Io` error
  convention (path + boxed source, no raw text beyond the
  standard io error rendering already used by sibling arms).

No other arm changes: relative custom `NBRC_PATH` still
refuses `ValidationError` before the read; relative selected
store still refuses at the absolute gate; `IgnoreNbrc` never
reads the rc and is untouched.

### D2: Uniform across modes; evaluation errors unchanged

The swap lives in the single shared read, so `ParseNbrc` and
`EvaluateNbrc` gain identical first-read semantics. The
evaluate path's own file sourcing (second read via shell
evaluation, errors propagated with `?`) is unchanged — an rc
that becomes unreadable between the reads still errors from
evaluation, and an rc unreadable at first read now errors
before evaluation is attempted, as baseline did.

### D3: Test pins flip, FIFO repro becomes a regression pin

- Flip: `resolve_explicit_rc_path` missing-custom expectation
  (was `expect_err`, now fallthrough to default store with
  empty seeding; add the explicit-seeding variant returning
  the seeded store), and any matrix/integration pins encoding
  missing-custom `ValidationError` (grep at implementation).
- Add hard-error pins: directory-as-rc (portable, root-proof),
  mode-000 regular rc where the test user is non-root (guarded
  by an effective-uid probe or cfg — directory + invalid-UTF-8
  pins carry the portable weight), invalid-UTF-8 regular rc in
  `ParseNbrc` (typed `Io`, source kind `InvalidData` in the
  rendered chain), and the downstream FIFO repro: writer
  thread supplies invalid UTF-8 once and closes; resolution
  returns typed `Io` and never the default store. Missing
  default `~/.nbrc` fallthrough stays pinned by existing
  matrix coverage.

## Risks / Trade-offs

- [Risk] Hosts relying on warn-and-absent degradation now
  hard-fail on unreadable rc (e.g. transient permission
  issues) → Accepted as parity restoration: baseline behavior
  for the entire 0.4.x line; disclosed in the 0.5.3 breaking
  audit. The alternative (silent wrong-store resolution) is
  the defect being fixed.
- [Risk] Missing-custom fallthrough hides operator typo in
  `NBRC_PATH` (resolves to default store instead of erroring)
  → Accepted as baseline semantics (0.4.x fell through
  unconditionally); downstream accepted the same trade when
  dropping their local classification. The relative-path
  refusal still catches the common typo shape.
- [Risk] FIFO pin flakiness (writer/reader synchronization)
  → Mitigation: writer thread writes once and closes; reader
  blocks in `read_to_string` until data/EOF — deterministic
  rendezvous on pipe semantics, no sleeps or timing polls;
  run under the existing nbrc test fixtures (tempfile homes).

## Migration Plan

No signature migration. Behavior deltas (both disclosed in
the 0.5.3 breaking audit): (1) missing custom `NBRC_PATH` no
longer errors — falls through like a missing default rc;
(2) unreadable/invalid rc hard-errors `NbError::Io` instead
of warning and falling back. Consumers with exhaustive
error handling need no new arms (`Io` and `ValidationError`
already exist); consumers who built missing-custom typed
classification locally can delete it. Rollback before release
is a plain revert; after release, corrections land as new
commits per project policy.

## Open Questions

None blocking. Per-client caching (ask 2) remains a separate
operator sequencing decision tracked on `issues/37`.
