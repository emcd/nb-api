//! Behavioral pins for `Config::disable_commit_signatures`.
//!
//! The signing requirement is configured in the fixture's isolated
//! `HOME` gitconfig *before* any client creation, so it is
//! effective for the empty-directory initializer (which creates and
//! commits in one operation) as well as for transaction commits —
//! never via a pre-created repo. Invocation is observable: on Unix
//! a stub signer records each invocation to a marker file and
//! fails deterministically; on all platforms an absent signer
//! program pins the same reach-the-git-invocation property.
//! Default mode must never invoke the signer; opt-out mode must —
//! a failure attributed to anything else (ambient agent, missing
//! identity, skipped initializer) cannot pass these pins.

use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::Command as StdCommand;

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NbError};

use crate::common::with_isolated_env;

/// Append signing sections to the fixture HOME gitconfig. The
/// fixture already wrote `[user]` identity at construction; these
/// sections are effective before any client-side initialization.
fn augment_home_signing_config(
    env: &NbTestEnv,
    gpgsign: bool,
    signer_program: Option<&Path>,
) {
    let mut text = format!(
        "[commit]\n\tgpgsign = {}\n",
        if gpgsign { "true" } else { "false" }
    );
    if let Some(program) = signer_program {
        let program = program.to_string_lossy().replace('\\', "/");
        text.push_str(&format!(
            "[gpg]\n\tprogram = {program}\n[gpg \"openpgp\"]\n\tprogram = {program}\n"
        ));
    }
    let gitconfig = env.home_dir().join(".gitconfig");
    let mut existing =
        fs::read_to_string(&gitconfig).expect("read fixture gitconfig");
    existing.push_str(&text);
    fs::write(&gitconfig, existing).expect("write augmented gitconfig");
}

/// Unix stub signer: records invocations to `marker`, always fails.
#[cfg(unix)]
fn make_stub_signer(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let marker = dir.join("signer-invocations.marker");
    let program = dir.join("stub-signer.sh");
    let marker_str = marker.to_string_lossy();
    assert!(
        !marker_str.contains('\''),
        "tempdir path unexpectedly contains a quote: {marker_str}"
    );
    let script =
        format!("#!/bin/sh\nprintf 'invoked\\n' >> '{marker_str}'\nexit 1\n");
    fs::write(&program, script).expect("write stub signer");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod stub signer");
    (program, marker)
}

fn git_ok(root: &Path, args: &[&str]) -> bool {
    let mut cmd = StdCommand::new("git");
    nb_api::scrub_git_env_std(&mut cmd);
    cmd.current_dir(root).args(args);
    cmd.output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn git_stdout(root: &Path, args: &[&str]) -> String {
    let mut cmd = StdCommand::new("git");
    nb_api::scrub_git_env_std(&mut cmd);
    let output = cmd.current_dir(root).args(args).output().expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// `None` inherits `Config::default()` for the signing field, so
/// default-labeled pins prove the public default itself, not an
/// explicit `true`.
fn config_for(env: &NbTestEnv, disable: Option<bool>, create: bool) -> Config {
    let mut config = Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: create,
        allow_top_level_notes: true,
        ..Config::default()
    };
    if let Some(disable) = disable {
        config.disable_commit_signatures = disable;
    }
    config
}

/// Require the promised typed commit failure — not any error.
/// Returns the captured stderr for diagnostic assertions.
fn expect_commit_command_failed<T: std::fmt::Debug>(
    result: Result<T, NbError>,
    context: &str,
) -> String {
    match result {
        Err(NbError::CommandFailed { stderr, .. }) => stderr,
        other => panic!(
            "{context}: expected CommandFailed from the commit, got {other:?}"
        ),
    }
}

/// Initialization pin (Unix marker): default suppression means the
/// stub signer is never invoked while creation succeeds under a
/// signing-required HOME config effective before creation.
#[cfg(unix)]
#[tokio::test]
async fn init_default_never_invokes_stub_signer() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = tempfile::tempdir().expect("signer tempdir");
    let (stub, marker) = make_stub_signer(dir.path());
    augment_home_signing_config(&env, true, Some(&stub));
    with_isolated_env(&env, false, || async {
        // Inherit Config::default(): this pin proves the public default.
        let client =
            NbClient::new(&config_for(&env, None, true)).expect("client");
        let root = client
            .create_notebook(Some("sign-init-default"))
            .await
            .expect("creation succeeds under suppression");
        assert!(
            git_ok(&root, &["rev-parse", "HEAD"]),
            "HEAD resolves after suppressed init"
        );
        assert!(
            !marker.exists(),
            "stub signer must not be invoked by default"
        );
    })
    .await;
}

/// Initialization pin (Unix marker): opt-out defers — the stub is
/// invoked through the real empty-directory initializer, its
/// deterministic failure surfaces typed, and no committable
/// notebook results.
#[cfg(unix)]
#[tokio::test]
async fn init_optout_invokes_stub_signer_and_fails_typed() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = tempfile::tempdir().expect("signer tempdir");
    let (stub, marker) = make_stub_signer(dir.path());
    augment_home_signing_config(&env, true, Some(&stub));
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, Some(false), true))
            .expect("client");
        let result = client.create_notebook(Some("sign-init-optout")).await;
        expect_commit_command_failed(result, "opt-out init");
        assert!(marker.exists(), "stub signer must be invoked on opt-out");
        let root = env.nb_dir().join("sign-init-optout");
        assert!(
            !git_ok(&root, &["rev-parse", "HEAD"]),
            "failed init must not leave a committable notebook"
        );
    })
    .await;
}

/// Transaction pin (Unix marker): default suppression reaches the
/// checkpoint commit — the stub is never invoked.
#[cfg(unix)]
#[tokio::test]
async fn transaction_default_never_invokes_stub_signer() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = tempfile::tempdir().expect("signer tempdir");
    let (stub, marker) = make_stub_signer(dir.path());
    augment_home_signing_config(&env, true, Some(&stub));
    with_isolated_env(&env, false, || async {
        // Inherit Config::default(): proves default checkpoint suppression.
        let root = env.nb_dir().join(env.notebook());
        let head_before = git_stdout(&root, &["rev-parse", "HEAD"]);
        let client =
            NbClient::new(&config_for(&env, None, false)).expect("client");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("sign-default.md", Some("SignDefault"), "body\n", &[])
            .expect("plan");
        tx.commit()
            .await
            .expect("commit succeeds under suppression");
        assert_ne!(
            head_before,
            git_stdout(&root, &["rev-parse", "HEAD"]),
            "default checkpoint actually created a commit"
        );
        assert!(
            !marker.exists(),
            "stub signer must not be invoked by default"
        );
    })
    .await;
}

/// Transaction pin (Unix marker): opt-out invokes the stub, the
/// commit fails typed, and HEAD/index/worktree are unchanged
/// (existing rollback contract — no partial note effects).
#[cfg(unix)]
#[tokio::test]
async fn transaction_optout_fails_and_rolls_back() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = tempfile::tempdir().expect("signer tempdir");
    let (stub, marker) = make_stub_signer(dir.path());
    augment_home_signing_config(&env, true, Some(&stub));
    with_isolated_env(&env, false, || async {
        let root = env.nb_dir().join(env.notebook());
        let head_before = git_stdout(&root, &["rev-parse", "HEAD"]);
        let index_before = fs::read(root.join(".index")).expect("read index");
        let client = NbClient::new(&config_for(&env, Some(false), false))
            .expect("client");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("sign-optout.md", Some("SignOptout"), "body\n", &[])
            .expect("plan");
        let result = tx.commit().await;
        expect_commit_command_failed(result, "opt-out transaction");
        assert!(marker.exists(), "stub signer must be invoked on opt-out");
        assert_eq!(
            head_before,
            git_stdout(&root, &["rev-parse", "HEAD"]),
            "HEAD unchanged"
        );
        assert_eq!(
            index_before,
            fs::read(root.join(".index")).expect("read index"),
            ".index unchanged after rollback"
        );
        assert!(
            !root.join("sign-optout.md").exists(),
            "no partial note remains"
        );
    })
    .await;
}

/// Cross-platform absent-program pins: a nonexistent signer program
/// under `gpgsign=true` fails any commit that attempts signing.
/// Default succeeds (never attempts); opt-out fails typed (the
/// flag was omitted at the real git invocation). These run on
/// Windows too, where stub shell scripts are unavailable.
#[tokio::test]
async fn absent_signer_program_pins_both_modes_all_platforms() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = tempfile::tempdir().expect("signer tempdir");
    let absent = dir.path().join("no-such-signer-program");
    augment_home_signing_config(&env, true, Some(&absent));
    with_isolated_env(&env, false, || async {
        // Default (inherited): init + transaction succeed and
        // actually create commits.
        let client =
            NbClient::new(&config_for(&env, None, true)).expect("client");
        let created = client
            .create_notebook(Some("sign-absent-default"))
            .await
            .expect("suppressed init succeeds");
        assert!(
            git_ok(&created, &["rev-parse", "HEAD"]),
            "default init actually created a commit"
        );
        let root = env.nb_dir().join(env.notebook());
        let head_before = git_stdout(&root, &["rev-parse", "HEAD"]);
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("absent-default.md", Some("AbsentDefault"), "body\n", &[])
            .expect("plan");
        tx.commit().await.expect("suppressed commit succeeds");
        assert_ne!(
            head_before,
            git_stdout(&root, &["rev-parse", "HEAD"]),
            "default checkpoint actually created a commit"
        );

        // Opt-out init: attempts signing, fails CommandFailed tied
        // to the configured missing signer program.
        let client = NbClient::new(&config_for(&env, Some(false), true))
            .expect("client");
        let result = client.create_notebook(Some("sign-absent-optout")).await;
        let stderr = expect_commit_command_failed(
            result,
            "absent-program opt-out init",
        );
        assert!(
            stderr.contains("no-such-signer-program"),
            "diagnostic must name the missing signer: {stderr}"
        );

        // Opt-out checkpoint (same all-platform fixture): the
        // transaction commit attempts signing and fails with the
        // missing-signer diagnostic, HEAD unchanged.
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("absent-optout.md", Some("AbsentOptout"), "body\n", &[])
            .expect("plan");
        let head_before = git_stdout(&root, &["rev-parse", "HEAD"]);
        let stderr = expect_commit_command_failed(
            tx.commit().await,
            "absent-program opt-out checkpoint",
        );
        assert!(
            stderr.contains("no-such-signer-program"),
            "diagnostic must name the missing signer: {stderr}"
        );
        assert_eq!(
            head_before,
            git_stdout(&root, &["rev-parse", "HEAD"]),
            "HEAD unchanged after opt-out checkpoint failure"
        );
    })
    .await;
}

/// Opt-out common case: with `gpgsign=false` in user config,
/// deferral commits succeed unsigned on both paths.
#[tokio::test]
async fn optout_with_non_signing_config_succeeds() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    augment_home_signing_config(&env, false, None);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, Some(false), true))
            .expect("client");
        let root = client
            .create_notebook(Some("sign-defer-ok"))
            .await
            .expect("deferred init succeeds");
        assert!(git_ok(&root, &["rev-parse", "HEAD"]), "HEAD resolves");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("defer-ok.md", Some("DeferOk"), "body\n", &[])
            .expect("plan");
        tx.commit().await.expect("deferred commit succeeds");
    })
    .await;
}
