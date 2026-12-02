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
//! the fixture's `configure_std` (child-env blast-by-prefix) and
//! `git_rev_parse` (the direct `git` spawn probe).
//!
//! No project repository config used by this reproduction; the
//! `NbTestEnv` fixture provides an isolated `NB_DIR`.

use std::process::Command as StdCommand;

#[cfg(unix)]
use crate::common::with_isolated_env;
use crate::common::{GIT_ROUTING_VARS, with_leaked_git_env};
use nb_api::testing::NbTestEnv;
#[cfg(unix)]
use nb_api::{Config, NbClient};

/// Every `NbClient` public method funnels through the native
/// pipeline (no `nb` spawns remain after the 0.5.0 cutover).
/// A successful native `show_notebook_status` (porcelain via the
/// local `git` spawn) under a leaked `GIT_DIR=/poison` proves the
/// git spawn site stripped the poison before exec.
///
/// Unix-only: `show_notebook_status` reads the notebook git repo,
/// which nb 7.24.0's background checkpoint races under Git Bash on
/// Windows (see todos/api/9).
#[cfg(unix)]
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
