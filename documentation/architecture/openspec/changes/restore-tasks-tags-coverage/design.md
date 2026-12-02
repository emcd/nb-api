## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed; lists + guard + identity batches pushed and qualified (identity fully green on both platforms). The `tasks_tags` tests exercise purely native behavior (typed task listing, tag edits through `Transaction`/one-shots) but all 5 still pay live-`nb` setup via `NbTestEnv::new_nb_wrapper()`. Quasar's audit (`nb-api:issues/13`, tracked as `nb-api:issues/28` for this family) splits by what each test proves: native-behavior tests go hermetic with postcondition asserts. Four batches proved the replay shape.

## Goals / Non-Goals

**Goals:**

- All 5 `tasks_tags` tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns in setup or assertions.
- Each test keeps its exact assertions and adds one strict baseline postcondition (HEAD resolvable, tree clean) at closure start.
- Default Linux suite, clippy (both configs), and fmt stay green; Windows evidence is named-test execution for the file.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` as-is).
- No post-mutation asserts: one-shot/tag-edit commits are the test bodies; the baseline pin is the setup proof. Later batches are separate.
- No `#[cfg(unix)]` removals.

## Decisions

**D1 — Uniform closure-start baselines, as in identity.**
All 5 closures open identically and every mutation goes through committing one-shots/transactions; a single insertion rule covers the file.
*Alternative (per-test dirt matching): rejected — no seed corpus, no missing subject; same reasoning as identity D1.*

## Risks / Trade-offs

- [Risk] A test depends on `nb`-created layout and fails hermetic → Mitigation: file it, keep that test nb-backed, note the inventory exception.

## Migration Plan

Test-only change, single commit plus Tier-1 fixups held unsquashed. Validation: full Linux suite `--all-features`, clippy both configs, fmt, `openspec validate`, named Windows execution for the file before Tier-1 review.

## Open Questions

None. Fifth replay of the proven pattern.
