## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed. The `native_lists` tests exercise purely native behavior (typed listings over a seeded corpus, git status surface) but still pay live-`nb` setup via `NbTestEnv::new_nb_wrapper()`. Quasar's audit (`nb-api:issues/13`, tracked as `nb-api:issues/25` for this family) splits by what each test proves: native-behavior tests go hermetic with postcondition asserts. The EOL batch proved the replay shape (file-local settled helper, `new_hermetic()` setup, per-batch Windows evidence) and archived cleanly. Master holds all 12 `native_lists` tests nb-backed.

## Goals / Non-Goals

**Goals:**

- All 12 `native_lists` tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns in setup or assertions.
- Each test keeps its exact listing assertions and adds a settled-repo postcondition after seeding (HEAD resolvable, tree clean).
- Default Linux suite, clippy (both configs), and fmt stay green; Windows evidence is named-test execution for the file.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` as-is).
- No oracle, coexistence, or mixed-family conversions — those stay gated; later batches are separate.
- No `#[cfg(unix)]` removals: `native_listings_skip_special_files` stays Unix-gated, the non-UTF8 block stays inline-gated.

## Decisions

**D1 — Replay the EOL shape verbatim.**
`NbTestEnv::new_hermetic()` plus a file-local settled helper (HEAD peels to a commit, `status --porcelain` clean, plain `git` with scrubbed env, no client, no `nb`, no loops). The EOL Windows qualification is the pattern's evidence.
*Alternative (shared helper in `common/mod.rs` now): rejected — keep the batch self-contained; promote on second consumer.*

**D2 — Convert all 12 including the Unix-gated test.**
Hermetic setup works on Unix too; the gate stays on the special-file assertions, not the fixture. No test stays nb-backed in this file after the batch.
*Alternative (leave the gated test nb-backed): rejected — splits the file across two fixture shapes for no isolation benefit.*

**D3 — Read-path postconditions after seeding only.**
Listings are read-path; the tree is clean after `seed()`. Mutation-free tests need no post-mutation check. The todo-state test writes raw files then reads — seed-point plus pre-assert check covers it.
*Alternative (postcondition after every assertion block): rejected — noise without new signal; EOL needed mutation points, lists do not.*

## Risks / Trade-offs

- [Risk] A test depends on `nb`-created layout and fails hermetic → Mitigation: file it, keep that test nb-backed, note the inventory exception; listing logic is not expected to hit this.
- [Risk] Non-UTF8/special-file behavior differs hermetic vs nb-created → Mitigation: gates already isolate platform behavior; hermetic changes setup, not the filesystem semantics under test.
- [Risk] Helper drift across batches → Mitigation: promotion trigger remains second consumer; no action now.

## Migration Plan

Test-only change on a working branch off `master`, single commit plus Tier-1 fixups held unsquashed. No flags, no rollback beyond revert. Validation: full Linux suite `--all-features`, clippy both configs, fmt, `openspec validate`, named Windows execution for the file before Tier-1 review.

## Open Questions

None. EOL batch settled the pattern; this is a replay.
