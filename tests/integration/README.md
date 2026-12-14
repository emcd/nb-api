# Integration test fixtures: `NbTestEnv` setup flows

This note covers how integration fixtures get built. The reference
docs live in `src/testing/mod.rs` and `src/testing/env.rs`; what
follows is the call chain from a test's first line to a ready
fixture, for both setup paths.

Rule of the house: production code never spawns `nb`. The
`nb`-backed setup below exists only to build fixtures (and oracle
comparisons) inside the test harness.

## Constructors

| constructor | terminal | initializer | spawns |
|---|---|---|---|
| `NbTestEnv::new_nb_wrapper()` | `build_nb_wrapper()` | `initialize_notebook_wrapped()` | real `nb` |
| `NbTestEnv::new_hermetic()` | `build_hermetic()` | `initialize_notebook_hermetic()` | `git` only |

Both constructors take no knobs. For non-default configuration
(notebook name, caller-owned cwd) use `NbTestEnv::builder()`,
chain the knobs, and pick a terminal. The builder is consumed by
the terminal; products never flow back into builders.

## Shared prefix: constructor to ready struct

```
test
 │  NbTestEnv::new_nb_wrapper()          (or ::new_hermetic())
 │  (one line, all defaults)
 ▼
NbTestEnvBuilder { notebook, working_directory }
 │  pure config — no dirs, no processes, no side effects
 │  .build_nb_wrapper()  /  .build_hermetic()   (consumes builder)
 ▼
scaffold()
 │  fresh temp root  →  <root>/.nb   (NB_DIR)
 │                      <root>/work  (execution cwd)
 │                      <root>/home  (fixture HOME)
 │  validates the notebook name (refuses escapes)
 │  spawns NOTHING
 ▼
ScaffoldedEnv { root, nb_dir, working_dir, home_dir, notebook }
(private: dirs exist, no notebook yet — uninitialized state
is unobservable from tests)
 │  moved field-by-field into the product
 ▼
NbTestEnv { root, nb_dir, working_dir, home_dir, notebook }
 │  then ONE initializer below runs against it
```

## Wrapped terminal: `initialize_notebook_wrapped`

```
NbTestEnv (dirs exist, no notebook yet)
 │  1. write <home>/.gitconfig (deterministic author — stops nb's
 │     interactive Name/Email prompt, which hangs headless)
 │  2. mkdir <NB_DIR>/.init_stub  (hidden dir: short-circuits nb's
 │     first-run welcome screen; invisible to `nb notebooks` listing)
 │  3. SPAWN nb ──► `nb notebooks add <name>`
 │        env: absolute nb path · safe PATH · NB_DIR ·
 │             NB_NOTEBOOK_PATH=stub · scrubbed GIT_* ·
 │             deterministic author · stdin=null
 │        (built on `nb_command()`; only the init command
 │        sets NB_NOTEBOOK_PATH, explicitly to the stub —
 │        `configure_std` scrubs any inherited value, so later
 │        children always resolve through `.current`)
 │  4. write <NB_DIR>/.current = <name>
 │  5. synchronous baseline commit with the fixture git env
 │     (nb checkpoints in a background subshell that Windows
 │     launchers tear down → DirtyBaseline; we commit
 │     synchronously so the baseline matches on Unix/Windows)
 ▼
NbTestEnv — notebook created BY nb, baseline committed, ready.
```

## Hermetic terminal: `initialize_notebook_hermetic`

```
NbTestEnv (dirs exist, no notebook yet)
 │  1. write <home>/.gitconfig  (same deterministic author)
 │  2. mkdir <NB_DIR>/<name>
 │  3. SPAWN git ──► init · write empty .index · add ·
 │     config core.autocrlf=false · commit --no-gpg-sign
 │     -m "[nb] Initialize"
 │        env: scrubbed GIT_* · fixture HOME · deterministic
 │        author/committer
 │  4. write <NB_DIR>/.current = <name>  (same marker, same contract)
 │  nb is never spawned, not even for discovery
 ▼
NbTestEnv — notebook created NATIVELY in the production creation
shape (git worktree + empty .index + Initialize commit), ready.
```

## After setup (both paths)

```rust
let env = NbTestEnv::new_hermetic().expect("native fixture");
with_isolated_env(&env, false, || async {
    let native = NbClient::new(&config_for(&env)).expect("native");
    // ... seed, assert, exercise the client ...
})
.await;
```

`with_isolated_env` pins `NB_DIR`/`HOME` (plus optional `GIT_*`
poison) for the closure; the client runs against the fixture
store. `seed()` (in `native_reads_support`) commits the corpus
through `Transaction` plus raw files written straight to disk.

## Why one product type, not two

Post-construction the values are indistinguishable in
capability — identical fields, identical accessors, identical
consumers. The setup path is history, not state: nothing
downstream branches on it, so it is not stored. Two product
types behind a trait would push generics through every test
and helper to abstract over implementations that never
diverge. See `home:reviews/41` for the advisory behind this
call.

## Environment scrubbing and tool resolution (closed)

`configure_std` (and hence `nb_command()`) scrubs `GIT_*`
(case-sensitive on Unix, ASCII case-insensitive on Windows —
mixed-case spellings redirect there too), `NBRC_PATH`, and
`NB_NOTEBOOK_PATH`: `env_clear` plus a filtered parent snapshot
means a leaked parent value for any of them cannot reach the
child, by construction rather than by enumerating what happens
to be observable. Only the init command sets `NB_NOTEBOOK_PATH`,
explicitly to the stub; every other child resolves through
`.current`. Pre-existing command entries do not survive the
clear — only post-scrub overrides do.

`git` itself resolves once per process via `git_binary()`
(inherited `PATH`, then platform system dirs with executable
checks, absolute-anchored before caching), cached and immune to
later `PATH` mutation: fixture creation runs outside the harness
env lock while poison tests hold a git-less `PATH`, and hermetic
init cannot skip its commits. Poison tests prime the resolution
after locking and before poisoning (ambient is clean only under
the lock, by lock discipline), so off-list `git` installations
also survive poison windows; without priming, poisoned first-use
on off-list hosts still fails. The resolver core is unit-covered
for `PATH` precedence, both `PATH` spellings, and cold-cache
ordering.

## Platform gating record (cutover 4.4)

The Windows-viability spike (`spike/windows-nb-viability`,
`nb-api:todos/api/9`) gated tests with `#[cfg(unix)]` for two
distinct reasons. The 0.5.0 native cutover removes the first
family entirely; the second family stays, as documented per site:

**Gone — nb-under-Git-Bash races (un-gated by the cutover).**
Every `#[cfg(unix)]` whose justification cited nb 7.24.0's
background auto-checkpoint, qualified-selector `[[ =~ ]]` regex,
or `nb (...)` enumeration failures is removed: native commits
have no background checkpoint to race and no qualified-selector
regex to trip. Converted to `new_hermetic()` and un-gated:
`duplicate_title` (whole module, 21 tests),
`edit_mode_required`, the 10 `show_probe` extension tests
(`nb add --type` setup replaced by native transactions with
explicit `<title>.<ext>` paths; `.org` is a documented native
divergence — commit refuses `UnsupportedDocumentFormat` per the
P3+ format roadmap — so that test now asserts the refusal),
plus un-gating of already-hermetic tests with stale race
comments: `git_env_scrub::nb_client_exec_does_not_inherit_leaked_git_dir`,
`tasks_tags::list_tasks_notebook_scope_covers_nested_folders`,
`transaction::index_only_status_annotates`,
`note_identity::delete_blanks_index_line_and_ids_stay_stable`,
`note_identity::list_empty_subfolder_with_parent_index_succeeds`.
Stale `shells nb` / `fire-and-forget checkpoint` comments in
`transaction` (`index_only_dirt_is_absorbed`,
`live_index_lock_still_refuses`) and the `show_probe` module docs
now describe the native pipeline.

**Stays — genuine platform semantics (not nb bugs).**
- Symlinks: `transaction` symlink refusal tests,
  `transaction_pinning` symlink-swap tests,
  `native_lifecycle` linked-root refusal, `native_reads`
  divergence pairs, `cross_process` inner `cfg(unix)` branches,
  `note_identity` backslash-rejection tests — `std::os::unix`
  symlink creation needs privileges on Windows.
- Permission bits: `native_reads_guard` unreadable-file tests
  (+ oracle twins), `native_lifecycle_hardening` permission tests
  — Unix mode bits; the tests self-skip for privileged users.
- `mkfifo`: `native_import::import_fifo_refused_without_hanging`,
  `native_lists` fifo/device hang-read tests — no `mkfifo` on
  Windows.
- Non-UTF-8 names (`native_lists`), `bad:name` dirs, executable-bit
  counting shims (`native_reads_tripwire`, `cross_process`
  tripwire helpers, `native_lifecycle` dead-`nb` tripwire) —
  platform-specific OS/proc semantics; the hermetic behavior they
  guard executes on Windows via the pinned battery.
- Backslash expectations (`note_identity`, `native_reads_guard`
  traversal test): both `cfg(unix)` and `cfg(windows)` branches
  are present — the platform split IS the coverage.
- Oracle set (7 `#[ignore]`-gated `oracle_*` tests, extended
  profile only): intentional true-`nb` comparisons. Selection is
  by ignore/profile, not compilation: only
  `oracle_pairs_for_documented_divergences` and
  `oracle_pairs_for_unreadable_files` carry `#[cfg(unix)]`
  (symlink/permission-bit bodies); the other five compile on all
  platforms and are selected out by the `oracle_` filter.
- Live-`nb` harness smoke (3 `#[ignore]`-gated `live_nb_*`
  tests, Unix-only): `async_helpers::
  live_nb_command_async_spawns_with_fixture_env` (real `nb`
  spawn via the harness), `common::
  live_nb_env_new_survives_poisoned_process_path` (Unix-PATH
  poison model plus real-`nb` init), and
  `git_env_scrub::live_nb_env_new_ignores_decoy_git_dir`
  (decoy-`GIT_*` poison from exec in an isolated child process
  plus real-`nb` fixture init). Explicit opt-in, separate
  from the oracle set — the default suite proves hermetic with
  no real `nb` available:
  `cargo nextest run --locked --all-features --run-ignored all
  -E 'test(live_nb_)' --no-tests=fail`.
- The `#[ignore]`d `probe_*` manual probes likewise stay.
