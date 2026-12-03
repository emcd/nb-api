## Context

S1–S4 shipped; EOL, lists, guard, identity, tags, transactions, and native_reads batches shipped and qualified (change 1 closed issues/31 with a parent/child both-routes tripwire, Tier-1 reviews/136). `tests/integration/cross_process.rs` holds the last nb-backed fixtures in the default suite outside the oracle twins: 4 `new_nb_wrapper()` uses, all unix-gated. Two are the issues/35 qualification pair (same-path collision, delete-rewrite); the other two batch with them (external-note preservation, growing-folder rename refusal). The splice-window test is already hermetic but timing-driven (test sleeps 50/350 ms vs a 300 ms production pause). Quasar Q2 defines nb-free end-to-end and names the qualification pair; the proof bar demands the tripwire with positive control, both-sides assertions, phase handoffs, and the N-run evidence. Tier-1's change-1 rounds settled the tripwire mechanics (child process for a cold resolver cache, canonical holder, env-derived log, lock-held capture+spawn with piped wait, `1 passed` anti-vacuous guard) — this change replays that shape file-locally per the self-contained-batch precedent.

## Goals / Non-Goals

**Goals:**

- All 4 converted tests run on `NbTestEnv::new_hermetic()` with zero `nb` spawns from fixture construction through seeding, the body, and an explicit drop, with settled-repo postconditions at each body's start.
- Each converted body runs in a fresh child process under the tripwire on Unix: bare-`PATH` lookup and the fixture locator (`nb_binary()`, cold cache) both bind to the shim; one probe per route (two log lines, then cleared) separate from the verdict; parent requires exactly one passed test and no log after exit.
- The tripwire executes on Unix only (executable-bit script dispatch has no Windows equivalent). On Windows the converted bodies run plain hermetic with identical assertions; the Windows contract is green-by-name N-run execution plus zero nb-backed fixtures remaining in the file. This satisfies Q2's nb-free definition on those platforms (proven mechanism plus identical hermetic construction) per the Q1 platform principle.
- The splice windows become phase handoffs: production gates on sentinel create + wait-for-deletion (loud timeout, testing-only, inert when unset); the test appender services both windows until a stop file, each batch landing once, with both landed flags asserted before success. No timing assumptions on either side: 1 ms poll steps are synchronization, not placement.
- Default Linux suite, clippy (both configs), and fmt stay green with and without `NB_API_TEST_NB` set; the pushed SHA then carries the N-run proof (3× Windows + 1× Ubuntu, qualification pair green by name, every attempt preserved).

**Non-Goals:**

- No product behavior change; the handshake gate is testing-only and inert when unset. No fixture API changes (reuse `new_hermetic()` as-is).
- No oracle-twin changes; no changes outside `cross_process.rs`, the harness env list, and the two splice gate sites.
- No `#[cfg(unix)]` retained on the converted tests; the splice and stale-lock tests keep their current gates (already hermetic, already ungated).
- No module-wide claim beyond what the file proves: after this change no `new_nb_wrapper()` remains in the file; the tripwire verdict covers all 4 converted flows on Unix, and the identical hermetic bodies run on every platform.

## Decisions

**D1 — Per-test parent/child, file-local mechanics (no cross-file reuse).**
Each converted test keeps its name and assertions; the body moves to a `*_body` async fn run in the child, and the test fn becomes parent-or-child dispatch on a file-local marker. The shim mechanics (canonical holder, env-derived log, armed `PATH`, override+log binding, lock-held capture+spawn with piped wait, `1 passed` guard) live file-locally in `cross_process.rs`, mirroring `native_reads_tripwire.rs`.
*Alternative (shared helper in the tripwire file): rejected — the self-contained-batch precedent (lists D1, second-consumer promotion) keeps review scope to this file; consolidation is a follow-up, not this change.*

**D2 — Un-gate all 4 conversions, qualify the pair by name.**
Hermetic setup is platform-independent; the tripwire executes on Unix only (no Windows equivalent for executable-bit script interception), so the Windows branches run the identical bodies plain with identical assertions. All 4 gates go. The N-run proof still names only the issues/35 pair for the close decision; the other two ride the same runs as batch signal and fail the runs loudly if Windows disagrees.
*Alternative (un-gate only the pair, leave the batch gated): rejected — splits the file across two shapes for no isolation benefit; hermetic setup works on Windows or the N-run will say so.*

**D3 — Handshake gate replaces the pause sleep at both splice sites.**
`NB_API_INDEX_SPLICE_HANDSHAKE_DIR` gates `merge_index_rewrite`'s two windows with the init-handshake protocol (create sentinel, poll deletion at 10 ms up to 30 s, loud `Io` timeout naming the window). `NB_API_INDEX_SPLICE_PAUSE_MS` is removed everywhere (sole consumer was this test). The test appender runs on a dedicated OS thread (the single-threaded runtime would starve a task inside the blocking gates) and places per window: on strict, window 1 is acked empty so the settle iteration reaches the tail gate, which opens deterministically and takes both batches while real collapse shifts them left; elsewhere both batches ride window-1 sightings (absorbed into the next base) and window 2 only ever acks. The strict workload is sized in whole blocks (B victim lines of 9 bytes: base 18 blocks, rendered 10, stale 8, verified by an aligned statvfs-gated probe), so retention of window-2-placed bytes proves collapse actually engaged — a truncate fallback would destroy them and fail loudly instead. Both placement flags are asserted before success (plus tail-open on strict); retention assertions stay platform-scoped.
*Alternative (keep the pause with tightened sleeps): rejected — Quasar explicitly ruled sleeps out; any sleep bound still assumes scheduling latency. Alternative (drive one window only): rejected — both windows are the test's subject; handoffs cover both.*

**D4 — Roots via the fixture, never via the client.**
Converted bodies resolve the notebook root as `env.nb_dir().join(env.notebook())`, replacing `show_notebook_path`. Rationale: resolution-independent roots keep the bodies free of any spawn-capable path, matching the hermetic conversions before them.
*Alternative (keep `show_notebook_path` — it is native and spawn-free): rejected — the file-local rule stays absolute so the nb-free claim needs no per-call audit.*

## Risks / Trade-offs

- [Risk] Four child re-execs add suite time (~1 s each for fixture+battery) → Mitigation: no sleeps or quiesce in these bodies; measured, not assumed — record the named runtime.
- [Risk] The handshake gate's 30 s timeout masks a stuck test as a slow pass → Mitigation: timeouts fail loudly (`Io` naming the window); the appender side also fails loudly on its own bound. No silent waiting anywhere.
- [Risk] Un-gating all 4 exposes a Windows-only rename/git quirk in the batch pair → Mitigation: intended — the N-run is the discovery mechanism; unrelated reds are distinguished, never rerun away (proof-bar rule).
- [Risk] `nb_binary()` cold-cache assumption in children → Mitigation: children are fresh processes (same guarantee as the approved tripwire test); the parent additionally asserts `1 passed` so a filter miss fails instead of passing vacuously.

## Migration Plan

One commit (tests + harness list + testing-only seam) plus Tier-1 fixups held unsquashed. Validation: full Linux suite `--all-features` with and without `NB_API_TEST_NB` set, clippy both configs, fmt, `openspec validate`, named `cross_process` execution on Linux (including symlinked/spaced-`TMPDIR` spot checks for the reused mechanics). Push only with operator approval; then the N-run proof (3× Windows + 1× Ubuntu, same SHA, normal concurrent QA, every attempt preserved); then close issues/35 with Tier-1 sign-off and proceed to task 4.4 + S5.

## Open Questions

None. The tripwire shape is Tier-1-approved twice over; the handshake mirrors the shipped init-handshake precedent.
