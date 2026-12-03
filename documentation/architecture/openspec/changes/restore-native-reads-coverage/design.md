## Context

S1 lifecycle is done; S2/S3/S4 shipped and pushed; EOL, lists, guard, identity, tags, and transaction restore batches shipped and qualified (identity, tags, and the final hardening tip fully green on both platforms). `tests/integration/native_reads.rs` held 4 remaining `new_nb_wrapper()` uses: 3 ignored oracle twins (extended profile, intentional) plus `native_show_spawns_no_nb` (unix-gated), whose shim armed after wrapper setup and seeding. Quasar arbitration (agentmux `e65fe9c5`, Q1) rules the twin shape and the tripwire restructure: keep the twins live-`nb` in the unix extended profile (fail closed if `nb` is missing; ignored in defaults means scheduled, not unscheduled), keep hermetic native counterparts in the default suite, and convert the spawns test to a setup-inclusive hermetic tripwire with override check and positive control. Tier-1 (reviews/134) blocked the first implementation round: the default CI legs set `NB_API_TEST_NB`, which the loud-fail override check rejected, and the bare-`PATH` control did not cover the fixture's own `nb_binary()` route (cached, fixed/login-home lookup precedes `PATH`).

## Goals / Non-Goals

**Goals:**

- `native_show_spawns_no_nb` runs on `NbTestEnv::new_hermetic()` with zero `nb` spawns from fixture construction through seeding, the read battery, and cleanup (explicit drop, then re-check).
- The tripwire runs in a fresh child process (re-executed test binary, marker env var): controlled environment plus cold resolver cache, so the ambient CI override is replaced by a shim binding instead of failing the suite.
- Both dispatch routes bind to the shim and are verified: bare `PATH` lookup and the fixture locator (`nb_binary()` with a cold cache behind the explicit override). A positive control probes each route (log count proves both landed), cleared before the battery and separate from the zero-call verdict.
- Each read assertion stays byte-identical; the pinned battery (`native_show_resolves_pinned_cases`, hermetic, ungated) keeps covering the same paths on Windows, where the `sh` shim cannot run.
- Default Linux suite, clippy (both configs), and fmt stay green, including with `NB_API_TEST_NB` set as CI sets it; Windows evidence is the named pinned battery plus the tripwire's absence there.

**Non-Goals:**

- No production code changes; no fixture API changes (reuse `new_hermetic()` and `nb_binary()` as-is).
- No oracle-twin changes: the 3 ignored twins keep `new_nb_wrapper()`, their gates, and their ignore attributes. No new oracle coverage, no extended-profile changes.
- No `#[cfg(unix)]` removal on the tripwire: the counting shim relies on executable-bit script dispatch, so the whole tripwire file is unix-gated. The hermetic behavior it guards already executes on Windows via the pinned battery.
- No splice-window or cross-process work — change 2 owns that.

## Decisions

**D1 — Parent arms, child proves (fresh process, controlled env).**
The parent test builds the counting shim (stub tempdir outside any fixture root, canonicalized up front so a symlinked `TMPDIR` spells the shim identically on both route checks; the script reads its log path from a child-only env var, quoted at runtime, so spaces survive), arms a child `PATH` with the shim first, binds `NB_API_TEST_NB` to the shim, and re-executes the test binary with `--exact` plus a marker env var. Capture and spawn happen while holding the harness env lock (a concurrent poison window could otherwise hand the fresh child a Git-less `PATH` its seeding step needs); the lock releases before waiting on the piped child output. The child runs the battery in a fresh process: no shared `nb_binary()` cache, no ambient overrides, and the CI-set override is replaced rather than rejected. The parent asserts the child succeeded, ran exactly one test (no vacuous green), and left no counter log behind.
*Alternative (in-process tripwire with loud-fail on the override): rejected — Tier-1 showed default CI sets the override on both legs, so fail-closed breaks the suite it guards.*

**D2 — Bind and verify both dispatch routes, control through both.**
The child checks route 1 (first executable `nb` on the armed `PATH` is the shim) and route 2 (`nb_binary()` returns the shim: cold cache plus explicit binding, the actual fixture resolution path). The positive control then spawns one probe per route (bare name and absolute locator path) and requires exactly two log lines before clearing the log: each route demonstrably lands in the counter.
*Alternative (bare-`PATH` control only): rejected — Tier-1 showed the fixture locator can precede `PATH` (fixed/login-home lookup, process cache), so a single-route control leaves the setup-inclusive claim half-proved. Narrowing the guarantee to bare-`PATH` attempts was the other option; binding both routes keeps the full claim.*

**D3 — Through-cleanup verdict with drop-then-recheck.**
The child drops the hermetic fixture explicitly under the armed tripwire and checks the log once more (cleanup spawns nothing), and the parent re-checks after child exit. The verdict log-absent therefore covers construction, seeding, operation, and teardown — zero attempts, not merely zero successful spawns.
*Alternative (assert before drop only): rejected — Tier-1 explicitly requires the post-drop check for the cleanup half of the claim.*

**D4 — Battery stays a representative subset; Windows coverage rides the pinned test.**
Keep the converted battery (6 ids across show/lines/search/bytes plus folder and missing typed errors): every id and surface is also covered by the ungated hermetic pinned battery, so no new Windows hermetic test is needed. Windows evidence names the pinned battery and notes the tripwire's unix-gated absence there.
*Alternative (expand the tripwire battery to the full corpus): rejected — noise without new signal; the pinned test already pins the full corpus hermetically on Windows.*

## Risks / Trade-offs

- [Risk] Re-executed binary path fragile across harnesses (nextest vs libtest arg handling) → Mitigation: plain `--exact <module>::<test>` libtest invocation plus the `1 passed` stdout guard, so a harness that runs zero tests fails loudly instead of passing vacuously. Both harnesses run standard test binaries.
- [Risk] A read path spawns `nb` on an undiscovered third route → Mitigation: both known dispatch routes (bare `PATH`, absolute locator) are bound and probed; production native code never resolves `nb` at all, and any new spawn route would need its own resolution, visible in review.
- [Risk] Test-file line pressure (linecheck error at 1000) → Mitigation: the tripwire lives in its own unix-gated file (`native_reads_tripwire.rs`), which is also the natural separation the gate message asks for; `native_reads.rs` drops back to ~820 lines.

## Migration Plan

Test-only change, single commit plus Tier-1 fixups held unsquashed. Validation: full Linux suite `--all-features` with and without `NB_API_TEST_NB` set (CI shape), clippy both configs, fmt, `openspec validate`, named file execution on Linux before Tier-1 review; exact-tip Windows qualification after push (normal concurrent QA, pinned battery green by name, tripwire absent).

## Open Questions

None. Tier-1's two blockers dictate this shape; the re-exec mechanics are proven by the passing suite plus the manual negative control (child without the armed env fails fast).
