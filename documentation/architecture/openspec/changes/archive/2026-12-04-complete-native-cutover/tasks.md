## 1. Native notebook lifecycle

- [x] 1.1 Replicate `nb` notebook on-disk layout for create (git init + initial commit so `HEAD` resolves; `.index` lazily as today) behind a single create entry point
- [x] 1.2 Rewire ensure/exists/path resolution to the `NB_DIR` probe; remove the `nb notebooks show --path` fallback; implement the `create_notebook` true/false × read/write matrix with no `nb` CLI references
- [x] 1.3 Enforce name/root confinement (dot-segment, absolute/drive, separator rejection; symlink roots refused) before any mutation
- [x] 1.4 Implement atomic concurrent create (single winner, idempotent ensure) with retain-on-failure (partial directories are retained for inspection, never recursively deleted)
- [x] 1.5 Add typed notebook enumeration (`list_notebook_names`, sorted valid names)
- [x] 1.6 Add purely-native layout/validity/matrix/concurrency tests (hermetic lifecycle default tests: native fixture setup, dead-`nb` tripwire) plus two-way `nb`/native interop checks classified into the ignore-gated oracle set for the extended profile
- [x] 1.7 Gate validity on usable `HEAD` (verified to peel to a commit) with convergence waits, post-init barrier, retain-and-report on failure, and deterministic pause/fail injection hooks
- [x] 1.8 Separate query-only paths from explicit create; centralize `NB_DIR` validation with canonical paths; skip non-notebooks in enumeration; suppress signing on init
- [x] 1.9 Replace the fixed-pause plus `.index`-poll with a two-way init handshake (`NB_API_INIT_HANDSHAKE_FILE`: creator reports git-add return, competitor acks after its own git work) in the three injected-failure tests; bound waits are diagnostic tripwires only

## 2. Native import

- [x] 2.1 Implement the `import_note(&Path, folder, filename, notebook) -> CommitOutcome` signature reading file bytes natively
- [x] 2.2 Enforce the admission contract: regular files only (dirs/symlinks/special refused), UTF-8 text stored byte-identical, binary refused typed, `://` sources refused with no network, destination confined
- [x] 2.3 Remove the `convert` parameter (no silent ignore); refuse `PathCollision` destinations; guarantee refusal purity (`HEAD`/index/worktree unchanged)
- [x] 2.4 Cover with refusal/rollback/collision/content-identity/confinement tests for both happy and refusal paths

## 3. String surface retirement

- [x] 3.1 Remove `nb`-backed String methods (`list_notebooks`, `list_notes`, `list_folders`, `list_tasks`, `search_notes`); add typed `list_notebook_names`; document each retired method's typed replacement
- [x] 3.2 Audit `nb-mcp-server` call sites: record exact impacted String, lifecycle, import, and `convert` call sites with migration disposition for each, including scope/query/filter deltas, in the change

## 4. Machinery removal and test conversion

- [x] 4.1 Add purely-native layout and behavior assertions to the default suite, replacing `nb`-oracle differentials
- [x] 4.2 Add a dedicated Nextest profile running the retained true-`nb` oracle checks as the complete/extended suite
- [x] 4.3 Remove `exec`/`exec_vec`, `nb_program` resolution, and `nb`-only fixture spawns from production paths; retain `ExecutableNotFound` and the integration harness
- [x] 4.4 Re-evaluate the Windows-viability spike gating against the hermetic suite and record what remains

## 5. Validation

- [x] 5.1 Default suite green on the exact entry points with `--all-features` throughout: `cargo test --locked --all-features`, `cargo nextest run --locked --all-features --no-tests=warn`, doctests, release run; clippy clean (default + testing), fmt clean, specs validate; align hook commands to match
- [x] 5.2 Classify true independent `nb` comparisons into an explicit oracle set (`#[ignore]`-gated; pure-native safety tests stay unignored in default); extended command `cargo nextest run --locked --all-features --profile oracle --run-ignored all -E '<oracle-set filter>' --no-tests=fail`, failing on empty oracle selection and visibly when `nb` is missing; define `[profile.oracle]` in `.config/nextest.toml`
- [x] 5.3 Prove default hermeticity with the logging dead-`nb` tripwire (zero invocations while git-backed tests pass). (Proven 2026-12-04 with `NB_API_TEST_NB=/nonexistent/nb` — any live-wrapper call fails loudly on the invalid override: `cargo test --locked --all-features` fully green incl. integration 204/0/9, `cargo nextest run --locked --all-features --no-tests=warn` 430 passed / 14 skipped; the 2 live-`nb` harness smoke tests sit behind the separate `live_nb_` opt-in. Tripwire verdicts green in-suite.)
- [ ] 5.4 CI green on ubuntu and Windows before requesting review
