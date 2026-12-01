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
    let env = NbTestEnv::new_nb_wrapper().expect("fixture initialization");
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

/// Spawn a child via the fixture's `configure_std` and assert that
/// none of the `GIT_*` routing vars are present in the child's env.
///
/// This is the blast-by-prefix coverage: a regression to a
/// single-var allowlist (e.g. only scrubbing `GIT_DIR`) would let
/// `GIT_OBJECT_DIRECTORY` or one of the other routing vars leak
/// through and break this test under a different poison. The
/// earlier `..._leaked_git_dir` test covers the most-cited var
/// specifically; this one is the all-vars coverage.
///
/// The probe is the Unix `env` command which prints every inherited
/// variable to stdout in `NAME=VALUE` form.
#[test]
fn configure_std_scrubs_all_git_routing_vars() {
    let env = NbTestEnv::new_nb_wrapper().expect("fixture initialization");
    with_leaked_git_env(|| {
        let mut cmd = StdCommand::new("env");
        env.configure_std(&mut cmd);
        let output = cmd.output().expect("spawn env probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        for var in GIT_ROUTING_VARS {
            let prefix = format!("{var}=");
            assert!(
                !stdout.lines().any(|l| l.starts_with(&prefix)),
                "child env should not contain {var}, but it leaked; \
                 full child env:\n{stdout}"
            );
        }
    });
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
