//! Setup-inclusive no-`nb` proof for the native read path.
//!
//! Unix-only (`#![cfg(unix)]`): the counting shim relies on
//! executable-bit script dispatch. The hermetic behavior it guards
//! runs on Windows too, via the ungated pinned battery in
//! `native_reads`.
//!
//! The parent test builds a counting `nb` shim, then re-executes
//! this test binary with a marker env var so the battery runs in a
//! fresh child process: controlled environment, cold resolver cache.
//! The child binds both dispatch routes to the shim (bare `PATH`
//! lookup and the fixture locator behind the explicit override),
//! proves interception with a positive control through each route,
//! then runs the read battery from fixture construction through
//! cleanup with a frozen tree.

#![cfg(unix)]

use std::path::PathBuf;

use nb_api::testing::{NbTestEnv, nb_binary};
use nb_api::{NbClient, NoteTarget};

use crate::native_reads_support::{config_for, quiesce, seed, tree_listing};

/// Marker selecting the child branch: the parent re-executes this
/// test binary with it set, so the battery runs isolated from the
/// suite process (no shared resolver cache, no ambient overrides).
const CHILD_MARKER: &str = "NB_API_TRIPWIRE_CHILD";

/// Child-only env var carrying the counter-log path to the shim.
/// The script reads it at runtime (quoted), so holder paths with
/// spaces or other shell words never break the redirection.
const LOG_ENV: &str = "NB_API_TRIPWIRE_LOG";

/// No `nb` subprocess may spawn on the native path, from fixture
/// construction through cleanup. The parent arms a counting shim
/// and delegates to a fresh child process; the child verifies both
/// dispatch routes, proves interception, and runs the battery.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn native_show_spawns_no_nb() {
    if std::env::var_os(CHILD_MARKER).is_some() {
        tripwire_child_main().await;
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    use crate::common::lock_env;

    // The stub holder lives outside any fixture root, so the
    // frozen-tree comparison needs no exclusion for it. Canonicalize
    // it up front: the fixture locator canonicalizes too, so a
    // symlinked `TMPDIR` would otherwise spell the same shim two
    // different ways and fail the identity check below.
    let stub_holder = tempfile::Builder::new()
        .prefix("nb-dead-")
        .tempdir()
        .expect("stub dir");
    let holder = stub_holder
        .path()
        .canonicalize()
        .expect("canonical stub dir");
    let log = holder.join("calls.log");
    let shim = holder.join("nb");
    // The log path reaches the script through its environment
    // (quoted at runtime), never as a baked-in shell word, so
    // holder paths containing spaces stay intact.
    std::fs::write(
        &shim,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$NB_API_TRIPWIRE_LOG\"\nexit 127\n",
    )
    .expect("stub script");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
        .expect("chmod stub");

    // Armed `PATH` for the child: the shim shadows every real `nb`.
    // The ambient explicit override, when present (CI sets it), is
    // replaced below by the shim binding, so the child always runs
    // in a controlled environment. Capture and spawn while holding
    // the harness env lock: outside it, a concurrent poison window
    // could hand the fresh child a Git-less `PATH` that its seeding
    // step needs. Release the lock before waiting.
    let kid = {
        let _guard = lock_env();
        let armed = std::env::join_paths(
            std::iter::once(holder.clone()).chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            )),
        )
        .expect("join PATH");
        let exe = std::env::current_exe().expect("test binary path");
        // `module_path!` carries the crate prefix
        // (`integration::...`) while the harness lists modules
        // without it: strip the first segment so `--exact` selects
        // this test and no other.
        let here = module_path!();
        let here = here.split_once("::").map(|(_, rest)| rest).unwrap_or(here);
        let target = format!("{here}::native_show_spawns_no_nb");
        std::process::Command::new(exe)
            .arg("--exact")
            .arg(target)
            .env("PATH", &armed)
            .env("NB_API_TEST_NB", &shim)
            .env(LOG_ENV, &log)
            .env(CHILD_MARKER, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn tripwire child")
    };
    let out = kid.wait_with_output().expect("wait tripwire child");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "tripwire child failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "tripwire child ran no tests (vacuous green):\n{stdout}\n{stderr}"
    );
    // Through cleanup: the child dropped its fixture before
    // exiting, so an absent log covers construction, operation,
    // and teardown alike.
    assert!(
        !log.exists(),
        "native path spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
}

/// Child branch: fresh process, controlled env, cold resolver cache.
/// Verifies both dispatch routes, proves interception through each,
/// then runs the read battery under the tripwire.
async fn tripwire_child_main() {
    use std::os::unix::fs::PermissionsExt;

    // The parent binds the fixture locator to the shim through the
    // explicit override. The cache is cold in this process, so the
    // check below verifies the actual resolution route.
    let shim = PathBuf::from(
        std::env::var_os("NB_API_TEST_NB").expect("shim binding"),
    );
    // The shim reads this path from its own environment at runtime,
    // so the probes below exercise the same redirection the verdict
    // checks (and holder paths with spaces stay intact).
    let log = PathBuf::from(std::env::var_os(LOG_ENV).expect("log binding"));
    // Route 1: bare `PATH` dispatch resolves to the shim itself, so
    // no earlier entry shadows it and it is executable.
    let hit =
        std::env::split_paths(&std::env::var_os("PATH").expect("PATH is set"))
            .map(|dir| dir.join("nb"))
            .find(|candidate| {
                std::fs::metadata(candidate).is_ok_and(|meta| {
                    meta.is_file() && meta.permissions().mode() & 0o111 != 0
                })
            })
            .expect("an executable `nb` must resolve on the armed PATH");
    assert_eq!(hit, shim, "armed PATH must resolve `nb` to the shim");
    // Route 2: the fixture locator binds to the shim as well, so a
    // regression spawning through it would land in the log too.
    assert_eq!(
        nb_binary(),
        shim.as_path(),
        "fixture locator must bind to the shim"
    );

    // Positive control through BOTH routes: each probe must land in
    // the counter log and fail, proving interception works on each
    // dispatch path. The log is cleared before the battery, so the
    // final verdict (log absent) means zero attempts, not a dead
    // shim.
    for argv0 in [
        std::ffi::OsString::from("nb"),
        shim.clone().into_os_string(),
    ] {
        let probe = std::process::Command::new(&argv0)
            .arg("--tripwire-probe")
            .output()
            .expect("probe spawn");
        assert!(
            !probe.status.success(),
            "shim must fail the {argv0:?} probe"
        );
    }
    let logged = std::fs::read_to_string(&log).expect("control logged");
    assert_eq!(
        logged
            .lines()
            .filter(|line| line.contains("--tripwire-probe"))
            .count(),
        2,
        "both routes must log the probe: {logged:?}"
    );
    std::fs::remove_file(&log).expect("clear control log");

    // Fixture setup itself runs under the tripwire.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    assert!(
        !log.exists(),
        "fixture setup spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
    unsafe { std::env::set_var("NB_DIR", env.nb_dir()) };
    unsafe { std::env::set_var("HOME", env.home_dir()) };
    let native = NbClient::new(&config_for(&env)).expect("native");
    let root = env.nb_dir().join(env.notebook());
    seed(&native, &root).await;
    assert!(
        !log.exists(),
        "seed spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );

    // Frozen oracle: quiesce seeding checkpoints, then require the
    // hash unchanged after the run.
    let frozen = quiesce(&root);

    let nb = env.notebook();
    let root_one = format!("{nb}:1");
    // All four read surfaces, Selector and Path targets: every
    // success below proves its path spawned zero `nb` processes,
    // since any spawn is recorded in the counter log and fails.
    for id in [
        "hello_title.md",
        "Hello Title",
        "work/a.md",
        "work/do_the_thing.todo.md",
        root_one.as_str(),
        "plain",
    ] {
        let shown = native
            .show_note(id, None)
            .await
            .expect("native show must succeed with dead nb");
        assert!(!shown.path.is_empty(), "empty path for {id:?}");
        for target in [
            NoteTarget::selector(id),
            NoteTarget::path(shown.path.as_str()),
        ] {
            native
                .show_note_lines(target.clone(), Some(1), Some(10), None)
                .await
                .expect("native lines must succeed with dead nb");
            native
                .search_note_lines(target.clone(), "body", None)
                .await
                .expect("native search must succeed with dead nb");
            native
                .read_note_source_bytes(target, None)
                .await
                .expect("native bytes must succeed with dead nb");
        }
    }
    // Folders and missing selectors stay typed without spawns.
    let err = format!(
        "{:?}",
        native
            .show_note("todos", None)
            .await
            .expect_err("folder show")
    );
    assert!(err.contains("folder"), "{err:?}");
    let err = format!(
        "{:?}",
        native
            .show_note("nope-missing.md", None)
            .await
            .expect_err("missing show")
    );
    assert!(err.contains("NotFound"), "{err:?}");
    // The counter log must not exist: zero spawn attempts, not
    // merely zero successful spawns.
    assert!(
        !log.exists(),
        "native path spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
    // The tree must not have moved under the comparison.
    assert_eq!(
        tree_listing(&root).expect("oracle must read"),
        frozen,
        "notebook tree moved during native reads"
    );
    drop(env);
    assert!(
        !log.exists(),
        "cleanup spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
}
