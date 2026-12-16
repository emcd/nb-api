//! Hermetic regression tests for child-env canonicalization at
//! every `git` spawn site in `nb-api`. `GIT_*` routing vars are
//! stripped so hook/CI environments cannot redirect the child's
//! repository.
//!
//! (Pre-0.5.0 this module also covered the `NbClient::exec`
//! `TERM=dumb` contract for spawned `nb` children; the native
//! cutover removed `exec` and its `nb` children, so that test is
//! gone with its vehicle. The remaining Spawn sites are `git`
//! only.)
//!
//! Per the test-infrastructure specification, every subprocess
//! spawn site in the crate requires a regression test. Currently:
//! the fixture's `configure_std` (child-env blast-by-prefix),
//! `git_rev_parse` (the direct `git` spawn probe), and both
//! fixture builders under decoy poison in an isolated child
//! process (`nb_test_env_new_hermetic_ignores_decoy_git_dir` and
//! its `live_nb_` twin), with a positive control proving the
//! poison redirects an unsanitized spawn.
//!
//! No project repository config used by this reproduction; the
//! `NbTestEnv` fixture provides an isolated `NB_DIR`.

use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};

use crate::common::with_isolated_env;
use crate::common::{GIT_ROUTING_VARS, lock_env, with_leaked_git_env};
use nb_api::testing::{NbTestEnv, git_binary};
use nb_api::{Config, NbClient};

/// Every `NbClient` public method funnels through the native
/// pipeline (no `nb` spawns remain after the 0.5.0 cutover).
/// A successful native `show_notebook_status` (porcelain via the
/// local `git` spawn) under a leaked `GIT_DIR=/poison` proves the
/// git spawn site stripped the poison before exec. Hermetic
/// (`NbTestEnv::new_hermetic()`), all platforms: native commits
/// have no background checkpoint to race.
#[tokio::test]
async fn nb_client_exec_does_not_inherit_leaked_git_dir() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, true, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            ..Config::default()
        })
        .expect("client construction");

        let result = client.show_notebook_status(None).await;
        assert!(
            result.is_ok(),
            "NbClient::show_notebook_status under leaked GIT_* failed: {:?}",
            result.err()
        );
    })
    .await;
}

/// Assert on the built child command itself — not by spawning a
/// probe child — that no `GIT_*` routing var reaches it: the parent
/// is poisoned process-globally under the harness lock (the file's
/// established idiom) with the six routing vars plus an unknown
/// future `GIT_*` name, `configure_std` rebuilds the child env from
/// a cleared slate plus a prefix-filtered parent snapshot, and
/// `get_envs` must show none of the seeded names — unknown ones
/// included, so the expectation does not depend on the scrub's
/// implementation list. The fixture's own deliberate `GIT_CONFIG_*`
/// entries (deterministic git config, set after the scrub) are
/// unaffected and unasserted here. No child is spawned, so there
/// is no platform executable or exit status to assert — and
/// nothing to be flaky.
///
/// This is the blast-by-prefix coverage: a regression to a
/// single-var allowlist (e.g. only scrubbing `GIT_DIR`) would let
/// `GIT_OBJECT_DIRECTORY` or one of the other routing vars leak
/// through and break this test under a different poison. The
/// earlier `..._leaked_git_dir` test covers the most-cited var
/// specifically; this one is the all-vars coverage.
///
/// The ordering contract is pinned too: a `GIT_*` var set on the
/// command *after* `configure_std` survives (the scrub documents
/// pass-before-chaining), proving removal applies to inherited
/// state, not to explicit per-child overrides.
#[test]
fn configure_std_scrubs_all_git_routing_vars() {
    use std::ffi::OsStr;

    use crate::common::{EnvSnapshot, lock_env};
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let _guard = lock_env();
    let mut snapshot_vars: Vec<&str> = GIT_ROUTING_VARS.to_vec();
    snapshot_vars.push("GIT_FUTURE_REDIRECT");
    let _snap = EnvSnapshot::capture(&snapshot_vars);
    // SAFETY: serialized by ENV_LOCK; EnvSnapshot restores on drop.
    // Poison the six routing vars plus an unknown future `GIT_*`
    // name: the prefix filter must drop all of them.
    for var in GIT_ROUTING_VARS
        .iter()
        .chain(["GIT_FUTURE_REDIRECT"].iter())
    {
        unsafe { std::env::set_var(var, "/nonexistent-git-routing-poison") };
    }
    let mut cmd = StdCommand::new("true");
    env.configure_std(&mut cmd);
    let envs: Vec<_> = cmd.get_envs().collect();
    let mut forbidden: Vec<&str> = GIT_ROUTING_VARS.to_vec();
    // An unknown future `GIT_*` name, seeded in the parent like the
    // rest: the prefix filter must drop it too, so this expectation
    // does not depend on the scrub's implementation list.
    forbidden.push("GIT_FUTURE_REDIRECT");
    for var in forbidden {
        assert!(
            !envs.iter().any(|(k, _)| *k == OsStr::new(var)),
            "child env should not carry {var}"
        );
    }
    // Explicit per-child override after the scrub must survive.
    cmd.env("GIT_DIR", "/explicit-override");
    let envs: Vec<_> = cmd.get_envs().collect();
    let entries: Vec<_> = envs
        .iter()
        .filter(|(k, _)| *k == OsStr::new("GIT_DIR"))
        .collect();
    assert_eq!(entries.len(), 1, "exactly one GIT_DIR entry expected");
    assert_eq!(
        entries[0].1,
        Some(OsStr::new("/explicit-override")),
        "explicit post-scrub override must survive"
    );
}

/// `git_rev_parse` is the only direct `git` subprocess spawn in the
/// crate. With leaked `GIT_DIR=/poison`, the spawned `git` would
/// try to resolve the repository under `/poison` and fail. A `Some`
/// return proves the scrub removed the poison before exec and the
/// command resolved the local repo from its own cwd.
#[test]
fn git_rev_parse_does_not_inherit_leaked_git_dir() {
    with_leaked_git_env(|| {
        let toplevel = nb_api::git_rev_parse(&["--show-toplevel"]);
        assert!(
            toplevel.is_some(),
            "git_rev_parse returned None under leaked GIT_DIR; scrub regressed"
        );
        let toplevel = toplevel.unwrap();
        assert!(
            toplevel.is_absolute(),
            "git_rev_parse returned non-absolute path: {}",
            toplevel.display()
        );
    });
}

/// `configure_std` owns the child env for `nb` routing too: vars it
/// must scrub stay scrubbed even when the caller seeds them
/// explicitly. Only the init command sets `NB_NOTEBOOK_PATH`,
/// explicitly to its stub; every other child resolves through
/// `.current`. Asserts on the built command itself — no process
/// globals, no spawned probe, no platform executable.
#[test]
fn configure_std_scrubs_nb_routing_vars() {
    use std::ffi::OsStr;
    let env = NbTestEnv::new_hermetic().expect("fixture");
    let mut cmd = StdCommand::new("true");
    for var in ["NB_NOTEBOOK_PATH", "NBRC_PATH"] {
        cmd.env(var, "/nonexistent-nb-routing-poison");
    }
    env.configure_std(&mut cmd);
    let envs: Vec<_> = cmd.get_envs().collect();
    for var in ["NB_NOTEBOOK_PATH", "NBRC_PATH"] {
        assert!(
            !envs
                .iter()
                .any(|(k, v)| *k == OsStr::new(var) && v.is_some()),
            "child env should not carry {var}"
        );
    }
}

/// Env gate + results directory for the isolated-child decoy
/// regression: when set (on the child process only), the test
/// body runs in child mode and reports to the parent through
/// this directory. The parent sets it per-child with
/// `Command::env` — never process-global — so no harness lock
/// covers the value itself.
const CHILD_RESULTS_ENV: &str = "NB_API_FIXTURE_SPAWN_POISON_RESULTS";

/// Which fixture builder the isolated child must exercise.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Clone, Copy)]
enum FixtureBuilder {
    Hermetic,
    Wrapper,
}

impl FixtureBuilder {
    /// libtest `--exact` filter for the child. A rename would
    /// match zero tests, which the parent's `1 passed` check
    /// turns into a loud failure rather than silent coverage.
    fn test_filter(self) -> &'static str {
        match self {
            FixtureBuilder::Hermetic => {
                "git_env_scrub::nb_test_env_new_hermetic_ignores_decoy_git_dir"
            },
            FixtureBuilder::Wrapper => {
                "git_env_scrub::live_nb_env_new_ignores_decoy_git_dir"
            },
        }
    }

    /// The wrapper variant is the `#[ignore]`-gated `live_nb_`
    /// test, so the child spawn also needs `--ignored` or
    /// libtest deselects the only test.
    fn run_ignored(self) -> bool {
        matches!(self, FixtureBuilder::Wrapper)
    }
}

/// `Some(results_dir)` in child mode; `None` in the parent.
fn child_gate() -> Option<PathBuf> {
    std::env::var_os(CHILD_RESULTS_ENV).map(PathBuf::from)
}

/// Value for one poisoned routing var, pointing inside the decoy:
/// a real repository the parent can prove stayed untouched.
/// Default-deny: a new routing var must make an explicit
/// decoy-placement decision here, not point somewhere arbitrary.
fn poison_value(var: &str, decoy: &Path) -> String {
    let git_dir = decoy.join(".git");
    let target = match var {
        "GIT_DIR" | "GIT_COMMON_DIR" => git_dir,
        "GIT_WORK_TREE" => decoy.to_path_buf(),
        "GIT_INDEX_FILE" => git_dir.join("index"),
        "GIT_OBJECT_DIRECTORY" | "GIT_ALTERNATE_OBJECT_DIRECTORIES" => {
            git_dir.join("objects")
        },
        other => panic!("no decoy placement for routing var {other}"),
    };
    path_env_value(&target)
}

/// Scrub ambient `GIT_*` from a parent-side `git`
/// command so hook/CI routing cannot redirect scaffolding.
/// Blast by prefix, like the production scrub; identity and
/// settings stay fixture-local via explicit `-c` flags, not
/// ambient env. The positive control scrubs first and injects
/// the deliberate poison on top, so it stays unsanitized
/// exactly w.r.t. the injected values.
fn scrub_baseline_git_env(cmd: &mut StdCommand) {
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(&key);
        }
    }
}

/// Inject the exact six-var decoy poison into `cmd`. Shared by
/// the child spawn and the positive control so the control
/// proves that exact combination redirects.
fn poison_decoy_env(cmd: &mut StdCommand, decoy: &Path) {
    for var in GIT_ROUTING_VARS {
        cmd.env(var, poison_value(var, decoy));
    }
}

/// Path form for `GIT_*` env values: on Windows, git prefers
/// forward-slash paths, so normalize there. Unix paths pass
/// through untouched (a literal backslash is legal on Unix).
#[cfg(windows)]
fn path_env_value(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(not(windows))]
fn path_env_value(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Read a repository's HEAD hash straight from disk, never via a
/// `git` spawn: a spawn under the decoy poison would resolve the
/// decoy instead of the intended repo, which is exactly the
/// failure this regression guards against. Reads only the
/// files-backend layout `git init` writes by default; a worktree
/// gitdir or reftable backend fails loudly here.
fn repo_head_from_disk(repo_root: &Path) -> String {
    let git_dir = repo_root.join(".git");
    let head_path = git_dir.join("HEAD");
    let head = std::fs::read_to_string(&head_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", head_path.display()));
    let head = head.trim();
    let Some(refname) = head.strip_prefix("ref: ") else {
        // Detached HEAD: the file is the hash itself.
        return head.to_string();
    };
    let ref_path = git_dir.join(refname);
    let hash = std::fs::read_to_string(&ref_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", ref_path.display()));
    hash.trim().to_string()
}

/// Parent-verified snapshot of the decoy: HEAD hash, the two
/// writable git files this fixture flow touches (config and
/// index), and the full relative path list under the root (so an
/// object file leaked into the decoy also shows). Deliberately
/// spawn-free: no `git` child of the parent can mutate the
/// baseline between snapshots.
#[derive(Debug, PartialEq, Eq)]
struct DecoySnapshot {
    head: String,
    config: Vec<u8>,
    index: Vec<u8>,
    files: Vec<PathBuf>,
}

fn snapshot_decoy(decoy: &Path) -> DecoySnapshot {
    let git_dir = decoy.join(".git");
    DecoySnapshot {
        head: repo_head_from_disk(decoy),
        config: std::fs::read(git_dir.join("config"))
            .expect("read decoy .git/config"),
        index: std::fs::read(git_dir.join("index"))
            .expect("read decoy .git/index"),
        files: list_files_recursive(decoy),
    }
}

fn list_files_recursive(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read decoy directory") {
            let path = entry.expect("read decoy entry").path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            out.push(
                path.strip_prefix(root)
                    .expect("decoy path under root")
                    .to_path_buf(),
            );
        }
    }
    out.sort();
    out
}

/// Run `git` with `args` in `cwd`, expecting success; returns
/// stdout. Used only for decoy setup (clean parent env under
/// the harness lock) and the unsanitized positive control
/// (where the poison is the point).
fn run_git(git: &Path, cwd: &Path, args: &[&str]) -> String {
    let mut cmd = StdCommand::new(git);
    scrub_baseline_git_env(&mut cmd);
    let output = cmd.current_dir(cwd).args(args).output().expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} in {} failed: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Create the decoy repository with a committed sentinel file.
/// The absolute `git_binary()` path (passed by the caller under
/// the lock) keeps it immune to concurrent `PATH` poison
/// (`issues/api/7`), mirroring `fixture_git`.
fn init_decoy_repo(decoy: &Path, git: &Path) {
    std::fs::create_dir_all(decoy).expect("create decoy dir");
    run_git(git, decoy, &["init", "-q"]);
    // Deterministic snapshot domain: disable detached
    // auto-maintenance/gc so no transient lock files (e.g.
    // `.git/objects/maintenance.lock`) can appear or vanish
    // between the before/after snapshots for reasons unrelated
    // to fixture spawns (observed on hosted Ubuntu runners).
    run_git(git, decoy, &["config", "maintenance.auto", "false"]);
    run_git(git, decoy, &["config", "gc.auto", "0"]);
    std::fs::write(decoy.join("sentinel.txt"), "decoy sentinel\n")
        .expect("write decoy sentinel");
    run_git(git, decoy, &["add", "--", "sentinel.txt"]);
    run_git(
        git,
        decoy,
        &[
            "-c",
            "user.name=fixture-decoy",
            "-c",
            "user.email=fixture-decoy@localhost",
            "commit",
            "--no-gpg-sign",
            "-q",
            "-m",
            "decoy baseline",
        ],
    );
}

/// Spawn the child process for `builder`: a re-exec of this very
/// test binary, filtered to the one test, with the decoy poison
/// in its env from exec — supplied BEFORE any fixture spawn
/// exists, so fixture OnceLocks and `git` children all see the
/// ambient poison. The poison is set per-child only; the parent
/// process env is never mutated.
fn spawn_child(
    builder: FixtureBuilder,
    decoy: &Path,
    results_dir: &Path,
) -> std::process::Output {
    let exe = std::env::current_exe().expect("current test binary path");
    let mut cmd = StdCommand::new(&exe);
    cmd.arg("--exact").arg(builder.test_filter());
    if builder.run_ignored() {
        cmd.arg("--ignored");
    }
    cmd.stdin(Stdio::null());
    poison_decoy_env(&mut cmd, decoy);
    cmd.env(CHILD_RESULTS_ENV, results_dir);
    cmd.output().expect("spawn child test process")
}

/// Child half of the decoy regression: build the fixture under
/// the inherited poison and report facts; the parent asserts.
/// Reporting is spawn-free (HEAD from disk) so the report
/// itself cannot be redirected by the poison it documents.
fn child_main(builder: FixtureBuilder, results_dir: &Path) {
    let env = match builder {
        FixtureBuilder::Hermetic => NbTestEnv::new_hermetic()
            .expect("hermetic fixture under decoy poison"),
        FixtureBuilder::Wrapper => NbTestEnv::new_nb_wrapper()
            .expect("nb-wrapper fixture under decoy poison"),
    };
    let repo_root = env.nb_dir().join(env.notebook());
    let head = repo_head_from_disk(&repo_root);
    let git_dir_seen = std::env::var("GIT_DIR").unwrap_or_default();
    std::fs::write(
        results_dir.join("results.txt"),
        format!(
            "git_dir_seen={git_dir_seen}\n\
             nb_dir={}\n\
             head={head}\n",
            env.nb_dir().display(),
        ),
    )
    .expect("write child results");
}

/// Facts the child reported about its own fixture build.
struct ChildResults {
    git_dir_seen: String,
    nb_dir: PathBuf,
    head: String,
}

fn read_child_results(results_dir: &Path) -> ChildResults {
    let path = results_dir.join("results.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!("read child results {}: {e}", path.display())
    });
    let mut git_dir_seen = None;
    let mut nb_dir = None;
    let mut head = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            panic!(
                "malformed child results line: {line:?}\nfull report:\n{text}"
            );
        };
        match key {
            "git_dir_seen" => git_dir_seen = Some(value.to_string()),
            "nb_dir" => nb_dir = Some(PathBuf::from(value)),
            "head" => head = Some(value.to_string()),
            other => panic!(
                "unknown child results key {other:?}\nfull report:\n{text}"
            ),
        }
    }
    ChildResults {
        git_dir_seen: git_dir_seen.unwrap_or_else(|| {
            panic!("missing git_dir_seen in child results:\n{text}")
        }),
        nb_dir: nb_dir.unwrap_or_else(|| {
            panic!("missing nb_dir in child results:\n{text}")
        }),
        head: head.unwrap_or_else(|| {
            panic!("missing head in child results:\n{text}")
        }),
    }
}

/// Parent half: build the decoy, run the positive control, spawn
/// the poisoned child, and assert (a) the poison was present in
/// the child at fixture-build time, (b) the builder chose its
/// own repo — its HEAD is not the decoy's — and (c) the decoy
/// matches its pre-spawn snapshot (resolved HEAD, `.git/config`
/// and `.git/index` bytes, recursive path inventory). The harness
/// lock is held throughout so concurrent env-mutating tests
/// cannot perturb the spawns or the inherited child env mid-run.
fn parent_main(builder: FixtureBuilder) {
    let _guard = lock_env();
    let git: PathBuf = git_binary()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("git"));
    let tmp = tempfile::TempDir::new().expect("create shared tempdir");
    let decoy = tmp.path().join("decoy");
    let results_dir = tmp.path().join("results");
    std::fs::create_dir_all(&results_dir).expect("create results dir");
    init_decoy_repo(&decoy, &git);
    let before = snapshot_decoy(&decoy);

    // Positive control: an unsanitized `git` with the same
    // poisoned env resolves the decoy's HEAD, proving the poison
    // genuinely redirects repo selection — so a builder whose
    // fixture spawns forgot the scrub could not pass the
    // decoy-untouched check below by luck. Ambient routing is
    // scrubbed first; the control stays unsanitized exactly
    // w.r.t. the injected six.
    let mut control = StdCommand::new(&git);
    scrub_baseline_git_env(&mut control);
    control.current_dir(tmp.path());
    poison_decoy_env(&mut control, &decoy);
    let control = control
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("spawn positive-control git");
    assert!(
        control.status.success(),
        "positive-control git failed: {}",
        String::from_utf8_lossy(&control.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&control.stdout).trim(),
        before.head,
        "positive control did not resolve the decoy HEAD; the poison would not redirect"
    );

    let output = spawn_child(builder, &decoy, &results_dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child test process failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "child did not run exactly one test:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let results = read_child_results(&results_dir);
    assert_eq!(
        results.git_dir_seen,
        poison_value("GIT_DIR", &decoy),
        "child did not see the GIT_DIR poison at fixture-build time"
    );
    assert!(
        !results.nb_dir.starts_with(&decoy),
        "fixture nb_dir {:?} resolved inside the decoy",
        results.nb_dir
    );
    assert_ne!(
        results.head, before.head,
        "fixture repo HEAD equals the decoy HEAD; builders redirected"
    );
    let after = snapshot_decoy(&decoy);
    assert_eq!(
        before, after,
        "decoy mutated by fixture spawns under poison"
    );
}

/// Hermetic half of the decoy-poison regression (deterministic,
/// Quasar methodology — no stress loops, no timing): an isolated
/// child process runs with every `GIT_*` routing var pointed at
/// a real decoy repository from exec, then builds the fixture.
/// Builder success alone is not proof (a redirected `git init` +
/// `add` + `commit` succeeds too), so the parent asserts the
/// fixture's own HEAD differs from the decoy's and the decoy
/// matches its pre-spawn snapshot (HEAD, config/index bytes,
/// path inventory), while a positive control proves the same
/// poison does redirect an unsanitized spawn.
#[test]
fn nb_test_env_new_hermetic_ignores_decoy_git_dir() {
    if let Some(results_dir) = child_gate() {
        child_main(FixtureBuilder::Hermetic, &results_dir);
        return;
    }
    parent_main(FixtureBuilder::Hermetic);
}

/// `live_nb_` twin of the decoy-poison regression: same shape,
/// exercising `new_nb_wrapper` (real-`nb` init through
/// `configure_std` plus the synchronous baseline git spawns).
/// `#[ignore]`-gated behind the explicit `live_nb_` opt-in on
/// Unix like every live-`nb` harness check — the default suite
/// proves hermetic with no real `nb` available; the extended
/// profile runs this with the pinned `nb`.
#[cfg(unix)]
#[ignore]
#[test]
fn live_nb_env_new_ignores_decoy_git_dir() {
    if let Some(results_dir) = child_gate() {
        child_main(FixtureBuilder::Wrapper, &results_dir);
        return;
    }
    parent_main(FixtureBuilder::Wrapper);
}
