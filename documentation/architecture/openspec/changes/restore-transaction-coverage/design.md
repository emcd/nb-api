## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed; lists + guard + identity + tags batches pushed and qualified (identity and tags fully green on both platforms). The `transaction` suites exercise purely native behavior (single-checkpoint commits, collision/rollback discipline, pinned-store races) but all 31 tests still pay live-`nb` setup via `NbTestEnv::new_nb_wrapper()`. Quasar's audit (`nb-api:issues/13`, tracked as `nb-api:issues/29` for this family) splits by what each test proves: native-behavior tests go hermetic with postcondition asserts. Five batches proved the replay shape.

## Goals / Non-Goals

**Goals:**

- All 31 tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns in setup or assertions.
- Each test keeps its exact assertions and adds one strict baseline postcondition (HEAD resolvable, tree clean) at closure start — before any test-owned mutation, fault injection, or env flip.
- Default Linux suite, clippy (both configs), and fmt stay green; Windows evidence is named-test execution for both files.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` as-is).
- No post-mutation asserts: crafted dirt, injected failures, and flipped env are the tests' subjects; the baseline pin is the setup proof. Later batches are separate.
- No `#[cfg(unix)]` removals.

## Decisions

**D1 — Uniform closure-start baselines, as in identity/tags.**
All 31 closures open identically; every mutation commits through `Transaction` or is the test's deliberate subject. The pinning tests flip rc/`NB_DIR` mid-test — the baseline still holds at start because the fixture's own store is untouched until the test acts.
*Alternative (per-test dirt matching): rejected — same reasoning as identity D1.*

**D2 — Pinning rides with transaction.**
Pinned-store races are transaction-commit races (resolve-once, commit-pinned); splitting them would strand 6 tests with no natural batch. Both files share the setup shape and the helper shape.

## Risks / Trade-offs

- [Risk] A test depends on `nb`-created layout and fails hermetic → Mitigation: file it, keep that test nb-backed, note the inventory exception.
- [Risk] Pinning tests that flip `NB_DIR`/rc behave differently without an `nb`-created store → Mitigation: baseline asserts only pre-flip state; the flip behavior is the test subject, unchanged by setup.

## Migration Plan

Test-only change, single commit plus Tier-1 fixups held unsquashed. Validation: full Linux suite `--all-features`, clippy both configs, fmt, `openspec validate`, named Windows execution for both files before Tier-1 review.

## Open Questions

None. Sixth replay of the proven pattern; largest batch so far.
