## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed; the lists batch is pushed and qualified. The `native_reads_guard` tests exercise purely native behavior (shadow fallback, never-create policy, contention consistency, error shapes, platform confinement, default-store resolution, one-shot parity) but 9 of the 11 fixture-backed tests still pay live-`nb` setup via `NbTestEnv::new_nb_wrapper()`. Quasar's audit (`nb-api:issues/13`, tracked as `nb-api:issues/26` for this family) splits by what each test proves: native-behavior tests go hermetic with postcondition asserts. The EOL and lists batches proved the replay shape (file-local settled helper, `new_hermetic()` setup, per-batch Windows evidence). Master holds 9 guard tests nb-backed, 2 already hermetic from S4.

## Goals / Non-Goals

**Goals:**

- All 11 fixture-backed `native_reads_guard` default tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns in setup or assertions.
- Each test keeps its exact guard assertions and adds a settled postcondition matched to its dirt shape: strict (HEAD + clean tree) after committing setups, untracked-allowing after `seed()`, none for the missing-notebook test.
- Default Linux suite, clippy (both configs), and fmt stay green; Windows evidence is named-test execution for the file.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` as-is).
- No oracle, coexistence, or unit-test conversions — oracle twins stay nb-backed and ignored; the serde round-trip test has no fixture. Later batches are separate.
- No `#[cfg(unix)]` removals.

## Decisions

**D1 — Postcondition shape follows the test's dirt, not one rule.**
Transaction-seeded tests assert strict clean-tree (commits leave nothing behind); `seed()`-based tests allow untracked `??` (raw corpus files by design); `resolve_default_without_nb_dir` gets no settled assert (its subject notebook is missing by design — asserting on it would test the fixture, not the guard). One helper, three call shapes.
*Alternative (single strict rule): rejected — proved wrong by the lists batch, whose seed corpus is untracked by design.*

**D2 — Convert the Unix tripwire's setup too.**
`native_write_oneshots_spawn_no_nb` proves zero spawns with a PATH shim; building its notebook hermetically removes a live-`nb` setup from the very test that proves independence. Gate stays for the shim.
*Alternative (leave nb-backed): rejected — splits the file and keeps a setup spawn in the independence proof.*

**D3 — Batch is the 9 remaining, no more.**
The 2 S4 hermetic tests, the 2 ignored oracle twins, and the fixtureless serde test are out of scope. Converting fewer than 9 leaves a mixed file; converting more mixes dependency inventories.

## Risks / Trade-offs

- [Risk] A test depends on `nb`-created layout and fails hermetic → Mitigation: file it, keep that test nb-backed, note the inventory exception.
- [Risk] Contention timing differs without `nb` background checkpoints → Mitigation: the test asserts convergence, not timing; hermetic removes the race source, making it strictly more deterministic.
- [Risk] Windows greens on the tip do not transfer → Mitigation: per-batch Windows evidence required, not assumed.

## Migration Plan

Test-only change on a working branch off `master`, single commit plus Tier-1 fixups held unsquashed. No flags, no rollback beyond revert. Validation: full Linux suite `--all-features`, clippy both configs, fmt, `openspec validate`, named Windows execution for the file before Tier-1 review.

## Open Questions

None. Third replay of the proven pattern.
