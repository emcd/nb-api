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
