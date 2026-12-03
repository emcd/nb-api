//! Shared test helpers for the integration test suite.
//!
//! All env-mutating helpers share a single `std::sync::Mutex`
//! (`ENV_LOCK`) that serializes process-env mutations across
//! concurrent tests in this binary. The mutex is **not reentrant**,
//! so helpers must never be nested; combined helpers ([`with_isolated_env`])
//! acquire the lock once and apply every override inside the same
//! critical section.

use std::ffi::OsString;
use std::future::Future;
use std::sync::{Mutex, MutexGuard};

use nb_api::testing::NbTestEnv;
use nb_api::testing::git_binary;

/// All env vars the env-mutating helpers may read, write, or
/// restore. `PATH` and `SHIM_OUTPUT` are included so the
/// RAII `EnvSnapshot` handles them automatically (panic-safe
/// restoration on drop). Adding `PATH` is also a hardening
/// for `with_isolated_env`: a panic inside the closure no
/// longer leaks a mutated PATH to subsequent tests.
const ENV_VARS_OF_INTEREST: &[&str] = &[
    "NB_DIR",
    "HOME",
    "NBRC_PATH",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "PATH",
    "SHIM_OUTPUT",
    // Transaction rollback fault-injection (testing feature only).
    "NB_API_FAIL_AFTER_STAGE",
    "NB_API_FAIL_RESTORE_HEAD",
    "NB_API_FAIL_RESTORE_DIRTY",
    // Notebook-initialization fault-injection (testing feature only).
    "NB_API_PAUSE_BEFORE_INIT_COMMIT_MS",
    "NB_API_PAUSE_AFTER_MKDIR_MS",
    "NB_API_NOTEBOOK_INIT_FAIL",
    // Notebook-init two-way handshake (testing feature only).
    "NB_API_INIT_HANDSHAKE_FILE",
    // Deterministic external-writer simulation (testing feature only).
    "NB_API_SIMULATE_EXTERNAL_WRITER",
    "NB_API_SIMULATE_EXTERNAL_SAME_PATH",
    "NB_API_INDEX_SPLICE_HANDSHAKE_DIR",
];

/// Single source of truth for the routing-var set lives in the
/// crate (`nb_api::GIT_ROUTING_ENV_VARS`, the fixed scrub list);
/// this alias keeps the established test-side name stable.
pub use nb_api::GIT_ROUTING_ENV_VARS as GIT_ROUTING_VARS;

/// Serializes environment mutations across integration tests so that
/// concurrent tests cannot observe each other's poison vars or
/// restore each other's `NB_DIR` / `HOME` overrides.
pub static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Acquire [`ENV_LOCK`]. Tolerates a poisoned mutex by recovering
/// the inner guard; tests intentionally mutate process env and we
/// do not want a panic in one test to permanently lock out the rest.
pub fn lock_env() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Configure the parent process env for a test invocation that
/// exercises `NbClient` against an isolated `NbTestEnv`. Sets
/// `NB_DIR` and `HOME` to the fixture's paths, and (when
/// `poison_git` is `true`) sets every `GIT_*` routing var to a
/// poison (non-existent, non-repo) path so the test can verify
/// they are scrubbed at every spawn site.
///
/// Holds `ENV_LOCK` for the entire closure (which may `.await`) so
/// concurrent tests cannot observe each other's env mutations. The
/// `await_holding_lock` allow is justified because all integration
/// tests use `#[tokio::test]` with the default current-thread
/// flavor and the closures do not spawn tasks; the alternative
/// (drop-and-reacquire with shared state) is racy.
///
/// The mutex is **not reentrant**. Do not nest this helper with
/// itself or with [`with_leaked_git_env`].
///
/// Env restoration runs via [`EnvSnapshot`]'s `Drop` impl, so
/// `NB_DIR`, `HOME`, and the `GIT_*` poison vars are restored to
/// their pre-call values even if the closure panics. Without that
/// guard an assertion failure inside a `with_isolated_env` closure
/// would leak the fixture's `NB_DIR` / `HOME` and the poison vars
/// into the next test that acquires `ENV_LOCK` (notably
/// `with_leaked_git_env`, which does not overwrite `NB_DIR` or
/// `HOME`).
#[allow(clippy::await_holding_lock)]
pub async fn with_isolated_env<F, Fut, R>(
    env: &NbTestEnv,
    poison_git: bool,
    f: F,
) -> R
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = R>,
{
    let _guard = lock_env();
    // `_snap` is an RAII guard: its `Drop` impl restores the env
    // (see [`EnvSnapshot`]). Holding the binding until end of scope
    // is the whole point.
    let _snap = EnvSnapshot::capture(ENV_VARS_OF_INTEREST);
    // SAFETY: serialized by ENV_LOCK; restoration runs via `_snap`'s
    // Drop impl on both normal return and panic unwinding.
    unsafe { std::env::set_var("NB_DIR", env.nb_dir()) };
    unsafe { std::env::set_var("HOME", env.home_dir()) };
    if poison_git {
        set_poison();
    }
    f().await
}

/// Sync counterpart to [`with_isolated_env`] for tests that do not
/// exercise the `nb` CLI through `NbClient` (e.g., the
/// `git_rev_parse` test and the per-var child-env probe). The
/// mutex is released before returning so subsequent tests can
/// acquire it. Env restoration runs via [`EnvSnapshot`]'s `Drop`
/// impl on panic as well as normal return.
pub fn with_leaked_git_env<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    let _guard = lock_env();
    let _snap = EnvSnapshot::capture(ENV_VARS_OF_INTEREST);
    // SAFETY: see with_isolated_env.
    set_poison();
    f()
}

fn set_poison() {
    // SAFETY: see with_isolated_env.
    unsafe { std::env::set_var("GIT_DIR", "/nonexistent-GIT_DIR-poison") };
    unsafe {
        std::env::set_var(
            "GIT_INDEX_FILE",
            "/nonexistent-GIT_INDEX_FILE-poison",
        )
    };
    unsafe {
        std::env::set_var(
            "GIT_COMMON_DIR",
            "/nonexistent-GIT_COMMON_DIR-poison",
        )
    };
    unsafe {
        std::env::set_var("GIT_WORK_TREE", "/nonexistent-GIT_WORK_TREE-poison")
    };
    unsafe {
        std::env::set_var(
            "GIT_OBJECT_DIRECTORY",
            "/nonexistent-GIT_OBJECT_DIRECTORY-poison",
        )
    };
    unsafe {
        std::env::set_var(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "/nonexistent-GIT_ALTERNATE_OBJECT_DIRECTORIES-poison",
        )
    };
}

/// Captures the current value of a fixed set of env vars and
/// restores them on [`restore`](Self::restore) or on `Drop`.
///
/// Uses [`std::env::var_os`] so non-UTF-8 values round-trip
/// faithfully. (`var().ok()` would silently treat non-UTF-8 as
/// absent and drop the bytes on restore.)
pub struct EnvSnapshot {
    vars: Vec<(String, Option<OsString>)>,
}

impl EnvSnapshot {
    pub fn capture(names: &[&str]) -> Self {
        let vars = names
            .iter()
            .map(|name| (name.to_string(), std::env::var_os(name)))
            .collect();
        Self { vars }
    }

    pub fn restore(&self) {
        for (name, value) in &self.vars {
            match value {
                Some(v) => unsafe { std::env::set_var(name, v) },
                None => unsafe { std::env::remove_var(name) },
            }
        }
    }
}

impl Drop for EnvSnapshot {
    fn drop(&mut self) {
        // Idempotent with `restore()`: callers that invoke
        // `restore()` explicitly then drop will write the same
        // values twice, which is harmless. The Drop impl exists so
        // restoration also runs on panic unwinding.
        self.restore();
    }
}

/// Panic-restoration regression for the RAII `EnvSnapshot`.
///
/// `EnvSnapshot` captures and restores `PATH` / `SHIM_OUTPUT` /
/// `NB_DIR` / `HOME` / `GIT_*` on `Drop`. This test exercises the
/// `Drop` restoration directly inside one locked critical section
/// so it is not subject to races from concurrent helper
/// invocations. Reading env vars before/after the helper
/// outside `ENV_LOCK` is racy; the test asserts that a panic
/// inside the locked scope triggers `Drop` and restores the
/// captured values, including `PATH` and `SHIM_OUTPUT` entries
/// tracked in `ENV_VARS_OF_INTEREST`.
#[test]
fn env_snapshot_restores_path_and_shim_output_on_panic() {
    // Hold ENV_LOCK for the ENTIRE test (baseline read, capture,
    // panic, and post-catch assertions). The lock is acquired
    // OUTSIDE the catch_unwind closure so it is still held
    // when the post-catch assertions run — without this,
    // another helper that acquires the lock between catch_unwind
    // returning and the assertions reading env could
    // interleave and the post-catch reads could observe that
    // helper's values rather than ours. This is not a
    // self-locking helper call (no `with_isolated_env` inside
    // the closure), so there is no reentrancy concern.
    let _guard = lock_env();

    let path_before = std::env::var_os("PATH").expect("PATH must be set");
    let shim_output_before = std::env::var_os("SHIM_OUTPUT");

    let result = std::panic::catch_unwind(|| {
        let _snap = EnvSnapshot::capture(ENV_VARS_OF_INTEREST);
        // Prime absolute `git` resolution before poisoning (clean
        // ambient under the harness lock): concurrent lock-free
        // fixture setup must not resolve — or miss — `git` inside a
        // poisoned window.
        let _ = git_binary();
        // SAFETY: serialized by ENV_LOCK (held by `_guard`
        // declared outside this closure).
        unsafe {
            std::env::set_var("PATH", "/poisoned/path");
            std::env::set_var("SHIM_OUTPUT", "poisoned-output");
        }
        // Verify the poisoning is observable before the panic.
        assert_eq!(
            std::env::var_os("PATH").as_deref(),
            Some(std::ffi::OsStr::new("/poisoned/path"))
        );
        assert_eq!(
            std::env::var_os("SHIM_OUTPUT").as_deref(),
            Some(std::ffi::OsStr::new("poisoned-output"))
        );
        panic!(
            "env_snapshot_restores_path_and_shim_output_on_panic: deliberate panic"
        );
    });

    assert!(
        result.is_err(),
        "the closure should have panicked; if it returned Ok, the panic did not propagate"
    );

    // Lock is still held (`_guard` not yet dropped) — assertions
    // run inside the same critical section as the baseline.
    let path_after = std::env::var_os("PATH").expect("PATH must be set");
    let shim_output_after = std::env::var_os("SHIM_OUTPUT");
    assert_eq!(
        path_after, path_before,
        "PATH must be restored to its pre-helper value after a panic; \
         EnvSnapshot::Drop must run on unwind"
    );
    assert_eq!(
        shim_output_after, shim_output_before,
        "SHIM_OUTPUT must be restored to its pre-helper value after a panic; \
         EnvSnapshot::Drop must run on unwind"
    );
}

/// `NbTestEnv::new_nb_wrapper` must succeed while process `PATH` lacks `bash`/`nb`.
///
/// `nb` is resolved without the parent process `PATH`, so fixture
/// init succeeds even under concurrent PATH poisoning.
///
/// Live-`nb` harness smoke, Unix-only (the poison model — a `PATH`
/// without `bash` — is Unix-PATH-shaped, and the init spawns the
/// real `nb` CLI, which has no Windows standing per the
/// no-`nb`-on-Windows directive): `#[ignore]`-gated behind the
/// explicit `live_nb_` opt-in, separate from the seven `oracle_*`
/// comparisons — the default suite must prove hermetic with no
/// real `nb` available. Run it with:
///
/// ```sh
/// cargo nextest run --locked --all-features \
///   --run-ignored all -E 'test(live_nb_)' --no-tests=fail
/// ```
#[cfg(unix)]
#[ignore]
#[test]
fn live_nb_env_new_survives_poisoned_process_path() {
    let _guard = lock_env();
    let _snap = EnvSnapshot::capture(ENV_VARS_OF_INTEREST);
    // Prime absolute `git` resolution before poisoning (clean
    // ambient under the harness lock); see the hermetic test below.
    let _ = git_binary();
    // SAFETY: serialized by ENV_LOCK; EnvSnapshot restores on drop.
    unsafe {
        std::env::set_var("PATH", "/poisoned/path/issues-api-7");
    }
    let env = NbTestEnv::new_nb_wrapper()
        .expect("fixture must init despite poisoned process PATH");
    assert!(
        env.nb_dir().join(".current").is_file(),
        "notebook fixture must exist on disk"
    );
}

/// Hermetic counterpart to the `issues/api/7` regression above:
/// `new_hermetic` cannot skip its commits the way the `nb`-backed
/// path skips its baseline, so its `git` resolves once via
/// `git_binary()` — primed here before poisoning, while the ambient
/// is clean under the harness lock — and stays immune to the poison
/// window. Unix-only, mirroring the test above (same PATH-poison
/// model; hermetic Windows coverage comes from the hermetic
/// behavior tests).
#[cfg(unix)]
#[test]
fn nb_test_env_new_hermetic_survives_poisoned_process_path() {
    let _guard = lock_env();
    let _snap = EnvSnapshot::capture(ENV_VARS_OF_INTEREST);
    // Prime absolute `git` resolution AFTER locking (ambient is
    // clean only under the lock: every `PATH` mutator serializes on
    // it, lock-free code never mutates) and BEFORE poisoning, so
    // off-list `git` installations keep working under poison.
    let _ = git_binary();
    // SAFETY: serialized by ENV_LOCK; EnvSnapshot restores on drop.
    unsafe {
        std::env::set_var("PATH", "/poisoned/path/issues-api-7");
    }
    let env = NbTestEnv::new_hermetic()
        .expect("hermetic fixture must init despite poisoned PATH");
    // `expect` above is the proof: hermetic init runs `git init`
    // plus the Initialize commit and errors on any failure, so
    // success means HEAD peels. (Deliberately no `git` probe here:
    // the probe itself would need a PATH the test just poisoned.)
    assert!(
        env.nb_dir().join(".current").is_file(),
        "notebook fixture must exist on disk"
    );
}
