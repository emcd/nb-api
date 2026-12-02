## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed; lists + guard batches pushed and qualified. The `note_identity` tests exercise purely native behavior (filename mangling, numeric identity, folder operations, kind mismatches, virtual tree, rollback) but all 22 still pay live-`nb` setup via `NbTestEnv::new_nb_wrapper()`. Quasar's audit (`nb-api:issues/13`, tracked as `nb-api:issues/27` for this family) splits by what each test proves: native-behavior tests go hermetic with postcondition asserts. Three batches proved the replay shape (file-local settled helper, `new_hermetic()` setup, per-batch Windows evidence).

## Goals / Non-Goals

**Goals:**

- All 22 `note_identity` tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns in setup or assertions.
- Each test keeps its exact identity assertions and adds one strict baseline postcondition (HEAD resolvable, tree clean) at closure start — before any test-owned mutation.
- Default Linux suite, clippy (both configs), and fmt stay green; Windows evidence is named-test execution for the file.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` as-is).
- No post-mutation settled asserts: mid-test dirt (raw subject files, half-applied moves under fault injection) is the test's own business; the baseline pin is the setup proof. Later batches are separate.
- No `#[cfg(unix)]` removals.

## Decisions

**D1 — Baseline asserts at closure start, uniformly.**
All 22 closures open identically, so one insertion rule covers the file: strict HEAD+clean assert first, test body untouched after. Hermetic setup always leaves a committed clean baseline; anything later is test-owned.
*Alternative (per-test dirt-matched asserts like guard): rejected — this file has no seed corpus and no missing-notebook subject; per-test analysis of 22 bodies buys nothing over the uniform rule.*

**D2 — Convert the 5 Unix-gated tests' setups too.**
Gates stay on the platform assertions; hermetic setup applies under both, as in every prior batch.

## Risks / Trade-offs

- [Risk] A test depends on `nb`-created layout and fails hermetic → Mitigation: file it, keep that test nb-backed, note the inventory exception.
- [Risk] Fault-injection/rollback tests observe different mid-test dirt without `nb` background checkpoints → Mitigation: asserts pin only the pre-mutation baseline, never mid-test state; hermetic removes the race source.

## Migration Plan

Test-only change, single commit plus Tier-1 fixups held unsquashed. Validation: full Linux suite `--all-features`, clippy both configs, fmt, `openspec validate`, named Windows execution for the file before Tier-1 review.

## Open Questions

None. Fourth replay of the proven pattern.
