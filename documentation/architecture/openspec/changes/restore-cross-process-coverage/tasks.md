## 1. Tripwire conversions (the issues/35 pair + batch)

- [x] 1.1 Convert `same_path_external_create_refuses_collision` and `delete_rewrite_preserves_preexisting_external_index_line` to `new_hermetic()` bodies run in tripwire children (file-local parent/child mechanics mirroring `native_reads_tripwire`: canonical holder, env-derived log, armed `PATH`, override binding, lock-held capture+spawn with piped wait, both routes verified, one probe per route with a two-line control, drop + recheck); roots via `env.nb_dir().join(env.notebook())`; settled postconditions at each body start; assertions byte-identical; remove `#[cfg(unix)]`.
- [x] 1.2 Convert `external_note_and_index_line_survive_our_commit` and `growing_in_folder_rename_is_refused` the same way (batched, same mechanics, same root/settled rules, assertions byte-identical, un-gated).

## 2. Splice-window phase handoffs

- [x] 2.1 Add the testing-only `NB_API_INDEX_SPLICE_HANDSHAKE_DIR` gate at both `merge_index_rewrite` windows (sentinel create + wait-for-deletion with a loud bounded timeout, init-handshake protocol; inert when unset); remove `NB_API_INDEX_SPLICE_PAUSE_MS` from production, the test, and the harness env list; add the handshake var to the harness list.
- [x] 2.2 Drive `splice_window_append_is_preserved` through the handoffs (committer + appender on dedicated OS threads via `std::thread::scope`, appender services both windows until a stop file, each batch lands once; no sleeps); assertions byte-identical.

## 3. Validation

- [x] 3.1 Run `cargo test --locked --all-features` (default suite), `cargo clippy --all-targets` (default + testing), `cargo fmt --check`, and `openspec validate --all --strict`; record named `cross_process` execution on Linux, with and without `NB_API_TEST_NB` set, plus symlinked/spaced-`TMPDIR` spot checks. (Linux recorded: full suite 435 passed / 0 failed all targets both with the override unset AND with `NB_API_TEST_NB=/usr/local/bin/nb`; `cross_process` 6 passed / 0 failed in both shapes; symlinked and spaced `TMPDIR` each 6/0; clippy both configs clean; fmt clean; validate 11 passed / 0 failed. Note: the first splice-handoff cut deadlocked on the single-threaded executor — committer + appender now run on dedicated OS threads via `std::thread::scope`, mirroring the init-handshake tests. Final splice policy: strict path places both batches in window 2 over a block-aligned 8-block stale range so retention proves real collapse engagement (an aligned statvfs probe gates strict; the first queue policy fed batch1 to window 2 unaligned and the truncate fallback destroyed it here while the commit still returned Ok); elsewhere both batches ride window-1 sightings and window 2 only ever acks.)
- [ ] 3.2 Record the N-run proof at the pushed SHA (3× Windows + 1× Ubuntu, normal concurrent QA, qualification pair green by name, every attempt preserved) and attach the run references to the change; close issues/35 with Tier-1 sign-off.

## 4. Tier-1 round (reviews/137)

- [x] 4.1 Scope the tripwire requirement to Unix with an explicit non-Unix contract (identical hermetic bodies plain; Windows evidence is green-by-name execution plus zero nb-backed fixtures), satisfying Q2 per the Q1 platform principle; fix the D2 platform-independence overclaim.
- [x] 4.2 Assert per-window placement (both batches placed before stop; tail-window opening asserted on strict) with retention decoupled (strict asserts w2-placed bytes, elsewhere batch1 only); add the aligned-collapse probe and the block-aligned strict workload so the tail splice genuinely engages range-collapse; move `splice_window_gate` out of the `merge_index_rewrite` doc block (plus restore the split doc line byte-identical).
