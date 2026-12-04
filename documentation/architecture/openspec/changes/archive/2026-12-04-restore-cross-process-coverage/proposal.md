## Why

Four `cross_process` tests still build notebooks through `NbTestEnv::new_nb_wrapper()`, which spawns real `nb` during fixture setup — including the issues/35 qualification pair (`same_path_external_create_refuses_collision`, `delete_rewrite_preserves_preexisting_external_index_line`), whose Windows checkpoint races keep the file's determinism story unproven. All four exercise purely native behavior (external-writer preservation, index-rewrite survival, rename refusal) that the hermetic fixture plus settled-repo postconditions already cover elsewhere. Separately, the already-hermetic `splice_window_append_is_preserved` still places its concurrent writes with 50/350 ms sleeps against a 300 ms production pause — timing, not determinism. Quasar arbitration (agentmux `e65fe9c5`, Q2 + proof bar) requires hermetic conversion with a setup-inclusive tripwire plus positive control for the proof, and explicit phase handoffs before the splice case may be called deterministic.

## What Changes

- Convert all 4 nb-backed tests to `NbTestEnv::new_hermetic()`: `external_note_and_index_line_survive_our_commit`, `delete_rewrite_preserves_preexisting_external_index_line`, `growing_in_folder_rename_is_refused`, `same_path_external_create_refuses_collision`. Roots resolve via `env.nb_dir().join(env.notebook())`, never `show_notebook_path`. All assertions stay byte-identical.
- Run each converted body in a fresh child process under a setup-inclusive dead-`nb` tripwire on Unix (parent/child shape as in `native_reads_tripwire`: canonical stub holder, env-derived log path, child `PATH` armed first, `NB_API_TEST_NB` bound to the shim, lock-held capture+spawn with piped wait). The child verifies both dispatch routes, probes each (two log lines, then cleared), runs the body from fixture construction through an explicit drop, and re-checks the log; the parent requires exactly one passed test and no log after exit. On other platforms the identical bodies run plain hermetic (see design for the Q2 scope note).
- Un-gate all 4 converted tests (remove `#[cfg(unix)]`): hermetic setup runs on every platform; the tripwire runs on Unix only. The issues/35 N-run proof names the qualification pair; the other two ride the same runs as batch signal.
- Replace the splice-window timing with explicit phase handoffs: a testing-only `NB_API_INDEX_SPLICE_HANDSHAKE_DIR` gate at both pause points in `merge_index_rewrite` (sentinel create + wait-for-deletion with a loud timeout, mirroring the `NB_API_INIT_HANDSHAKE_FILE` precedent; zero behavior change when unset), driven by the test's appender (wait for window, land the batch, ack). Remove `NB_API_INDEX_SPLICE_PAUSE_MS` (sole consumer was this test) from production, the test, and the harness env list; add the handshake var to the harness list.
- Test assertions plus one testing-only production seam: no API, no behavior change. All splice assertions stay byte-identical.
- Close issues/35 alongside, on the N-run proof (3 consecutive green Windows runs at the pushed SHA via normal concurrent QA + 1 Ubuntu run same SHA, both qualification cases green by name, every attempt preserved).

## Capabilities

### New Capabilities

- `cross-process-coverage`: external-writer coexistence scenarios run hermetically under a setup-inclusive both-routes tripwire, with settled-repo postconditions and explicit phase handoffs for the splice windows.

### Modified Capabilities

- None: no product requirement changes (the handshake gate is testing-only and inert when unset).

## Impact

- `tests/integration/cross_process.rs` (4 conversions + tripwire bodies + handshake-driven appender), `tests/integration/common/mod.rs` (harness env list: handshake var in, pause var out), `src/transaction/index.rs` (testing-only handshake gates replacing the pause sleeps).
- CI: removes the last live-`nb` setups from this file; the N-run proof is 3× Windows + 1× Ubuntu at the pushed SHA. S5 validation and task 4.4 follow after.
