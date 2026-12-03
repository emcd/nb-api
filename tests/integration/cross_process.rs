//! Cross-process coexistence regressions for the 0.4.0 REVISE round.
//!
//! An external writer racing our commit must lose neither its note
//! file nor its `.index` line. The external writer is simulated
//! deterministically in-process via `NB_API_SIMULATE_EXTERNAL_WRITER`
//! (create AND commit after our snapshot, before materialize) or by
//! explicit filesystem-plus-git writes; the splice windows use
//! explicit phase handoffs (`NB_API_INDEX_SPLICE_HANDSHAKE_DIR`).
//!
//! The four coexistence bodies run hermetically, each inside a fresh
//! child process under a setup-inclusive dead-`nb` tripwire on Unix
//! (both dispatch routes bound and probed; see the file-local
//! machinery below) and as plain hermetic tests elsewhere. All
//! assertions are platform-independent.

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NoteTarget};

use crate::common::with_isolated_env;

fn config_for(env: &NbTestEnv) -> Config {
    Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        ..Config::default()
    }
}

fn index_lines(root: &std::path::Path, folder: &str) -> Vec<String> {
    let rel = if folder.is_empty() {
        ".index".to_string()
    } else {
        format!("{folder}/.index")
    };
    let bytes = std::fs::read(root.join(&rel)).expect("read .index");
    let text = String::from_utf8(bytes).expect("index utf8");
    let mut lines: Vec<String> =
        text.split('\n').map(str::to_string).collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Portable quiet assert for the converted bodies: with a tripwire
/// log present (Unix child) it proves zero spawn attempts at that
/// stage; without one (plain platform run) it is a no-op.
fn assert_quiet(log: Option<&std::path::Path>, stage: &str) {
    if let Some(log) = log {
        assert!(
            !log.exists(),
            "stage {stage} spawned nb: {:?}",
            std::fs::read_to_string(log).unwrap_or_default()
        );
    }
}

/// Marker selecting the child branch: the parent re-executes this
/// test binary with it set, so each body runs isolated from the
/// suite process (no shared resolver cache, no ambient overrides).
#[cfg(unix)]
const XPROC_CHILD: &str = "NB_API_XPROC_TRIPWIRE_CHILD";

/// Child-only env var carrying the counter-log path to the shim.
/// The script reads it at runtime (quoted), so holder paths with
/// spaces or other shell words never break the redirection.
#[cfg(unix)]
const XPROC_LOG: &str = "NB_API_XPROC_TRIPWIRE_LOG";

/// Build the counting `nb` shim in a canonicalized holder outside
/// any fixture root (canonical up front: the fixture locator
/// canonicalizes too, so a symlinked `TMPDIR` would otherwise spell
/// the same shim two different ways). Returns the holder (kept
/// alive by the caller), the log path, and the shim path.
#[cfg(unix)]
fn build_tripwire_shim()
-> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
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
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${XPROC_LOG}\"\nexit 127\n"
        ),
    )
    .expect("stub script");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
        .expect("chmod stub");
    (stub_holder, log, shim)
}

/// Child branch: fresh process, controlled env, cold resolver
/// cache. Verifies both dispatch routes, proves interception with
/// one probe per route, and returns the log path cleared for the
/// body's zero-call verdict.
#[cfg(unix)]
fn tripwire_child_setup() -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let shim = std::path::PathBuf::from(
        std::env::var_os("NB_API_TEST_NB").expect("shim binding"),
    );
    let log =
        std::path::PathBuf::from(std::env::var_os(XPROC_LOG).expect("log"));
    // Route 1: bare `PATH` dispatch resolves to the shim itself.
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
    // Route 2: the fixture locator binds to the shim as well (cold
    // cache plus the parent's explicit binding).
    assert_eq!(
        nb_api::testing::nb_binary(),
        shim.as_path(),
        "fixture locator must bind to the shim"
    );
    // Positive control through BOTH routes, then clear the log: the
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
    log
}

/// Parent branch: arm the child environment (shim-first `PATH`,
/// `NB_API_TEST_NB` bound to the shim, replacing any ambient
/// override) and re-execute this test binary with `--exact` plus
/// the marker. Capture and spawn while holding the harness env
/// lock (a concurrent poison window could otherwise hand the fresh
/// child a Git-less `PATH`); wait on the piped output after
/// release. Requires exactly one passed test (no vacuous green)
/// and no counter log (through cleanup: the child drops its
/// fixture before exiting).
#[cfg(unix)]
async fn run_under_tripwire(test: &str) {
    use crate::common::lock_env;
    let (_holder, log, shim) = build_tripwire_shim();
    let kid = {
        let _guard = lock_env();
        let armed = std::env::join_paths(
            std::iter::once(shim.parent().expect("shim dir").to_path_buf())
                .chain(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                )),
        )
        .expect("join PATH");
        let exe = std::env::current_exe().expect("test binary path");
        std::process::Command::new(exe)
            .arg("--exact")
            .arg(test)
            .env("PATH", &armed)
            .env("NB_API_TEST_NB", &shim)
            .env(XPROC_LOG, &log)
            .env(XPROC_CHILD, "1")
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
    assert!(
        !log.exists(),
        "native path spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
}

/// External-writer preservation under the tripwire: an external add
/// racing our commit loses neither its note file nor its `.index`
/// line. Runs everywhere (hermetic); on Unix the body runs in a
/// tripwire child proving zero `nb` spawns end to end.
#[tokio::test]
async fn external_note_and_index_line_survive_our_commit() {
    #[cfg(unix)]
    {
        if std::env::var_os(XPROC_CHILD).is_some() {
            let log = tripwire_child_setup();
            external_note_body(Some(&log)).await;
        } else {
            let here = module_path!();
            let here =
                here.split_once("::").map(|(_, rest)| rest).unwrap_or(here);
            run_under_tripwire(&format!(
                "{here}::external_note_and_index_line_survive_our_commit"
            ))
            .await;
        }
        return;
    }
    #[cfg(not(unix))]
    external_note_body(None).await;
}

/// Hermetic body: the external writer is simulated deterministically
/// (create AND commit after our snapshot); our commit must preserve
/// both the file and the index line.
async fn external_note_body(log: Option<&std::path::Path>) {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    assert_quiet(log, "setup");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        unsafe {
            std::env::set_var("NB_API_SIMULATE_EXTERNAL_WRITER", "1");
        }
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("ours.md", None, "our body\n", &[]).unwrap();
        let outcome = tx.commit().await.expect("commit");
        unsafe {
            std::env::remove_var("NB_API_SIMULATE_EXTERNAL_WRITER");
        }

        let root = env.nb_dir().join(env.notebook());
        let external = format!("external-{}.md", std::process::id());
        // External file preserved byte-for-byte (never deleted, never rewritten).
        assert_eq!(
            std::fs::read(root.join(&external)).expect("external file"),
            b"# External\n\nexternal body\n"
        );
        // Both index lines present: external (pre-existing at our read) and ours.
        let lines = index_lines(&root, "");
        assert!(lines.contains(&external), "{lines:?}");
        assert!(lines.contains(&"ours.md".to_string()), "{lines:?}");
        // Our outcome still reports its actual post-write position.
        let id = outcome.ops[0].numeric_id.expect("numeric id");
        assert_eq!(lines[(id - 1) as usize], "ours.md", "{lines:?}");
        // External note reads back through the public surface.
        let shown = client.show_note(&external, None).await.expect("show");
        assert!(shown.body.contains("external body"), "{:?}", shown.body);
    })
    .await;
    assert_quiet(log, "battery");
    drop(env);
    assert_quiet(log, "cleanup");
}

/// Delete-rewrite preservation under the tripwire (issues/35
/// qualification): a preexisting external index line survives the
/// actual whole-file rewrite of a delete. Runs everywhere
/// (hermetic); on Unix the body runs in a tripwire child proving
/// zero `nb` spawns end to end.
#[tokio::test]
async fn delete_rewrite_preserves_preexisting_external_index_line() {
    #[cfg(unix)]
    {
        if std::env::var_os(XPROC_CHILD).is_some() {
            let log = tripwire_child_setup();
            delete_rewrite_body(Some(&log)).await;
        } else {
            let here = module_path!();
            let here =
                here.split_once("::").map(|(_, rest)| rest).unwrap_or(here);
            run_under_tripwire(&format!(
                "{here}::delete_rewrite_preserves_preexisting_external_index_line"
            ))
            .await;
        }
        return;
    }
    #[cfg(not(unix))]
    delete_rewrite_body(None).await;
}

/// Hermetic body: splice in an external line as an external add
/// would, commit it so the baseline is clean, then prove the
/// delete rewrite preserves it while blanking the deleted id.
async fn delete_rewrite_body(log: Option<&std::path::Path>) {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    assert_quiet(log, "setup");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = env.nb_dir().join(env.notebook());
        // Seed two notes, then splice in an external line as an external
        // `nb add` would (appended after our last read).
        for name in ["keep_a.md", "drop_b.md"] {
            let mut tx = client.transaction(None).await.expect("tx");
            tx.add_note(name, None, "x\n", &[]).unwrap();
            tx.commit().await.expect("commit");
        }
        let external = "external-late.md";
        std::fs::write(root.join(external), b"# E\n\n late\n").unwrap();
        {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(root.join(".index"))
                .unwrap();
            writeln!(f, "{external}").unwrap();
        }
        // An external `nb add` commits its files; do the same so the
        // baseline is clean and only the rewrite path is under test.
        git_add_commit(&root, "external add");
        // Delete goes through the whole-file rewrite path (blank, not append).
        let mut tx = client.transaction(None).await.expect("tx");
        tx.delete_note(NoteTarget::path("drop_b.md")).unwrap();
        tx.commit().await.expect("delete");
        // External line survived the rewrite; deleted id stayed blank.
        let lines = index_lines(&root, "");
        assert!(lines.contains(&external.to_string()), "{lines:?}");
        assert_eq!(lines[1], "", "{lines:?}");
        assert!(root.join(external).is_file());
    })
    .await;
    assert_quiet(log, "battery");
    drop(env);
    assert_quiet(log, "cleanup");
}

#[tokio::test]
async fn splice_window_append_is_preserved() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    // Handshake dir outside the notebook root: sentinels never
    // pollute the tree the assertions compare.
    let handshake = tempfile::Builder::new()
        .prefix("nb-splice-")
        .tempdir()
        .expect("handshake dir");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = env.nb_dir().join(env.notebook());
        // Strict tail-window assertions apply where the amended spec's
        // no-loss guarantee holds (aligned range-collapse available);
        // elsewhere the spec covers only the narrowed truncate boundary,
        // so only the pre-splice batch is asserted there.
        let block = collapse_block_size(&root);
        let strict = block.is_some();
        // Strict workload: B victim lines of 9 bytes each
        // ("v%04d.md" plus newline, B from the probe and at most
        // 8192 so names fit). Base is 9*B bytes (18 blocks),
        // rendered is B bytes (10 blocks), stale is 8 blocks:
        // every collapse bound is a multiple of the block size, so
        // the tail splice genuinely engages range-collapse. The
        // non-strict workload keeps the small victim/other pair.
        let deletes: Vec<String>;
        let victim_count: usize;
        if let Some(bsize) = block {
            let bsize = bsize as usize;
            victim_count = bsize;
            let mut tx = client.transaction(None).await.expect("tx");
            for i in 0..bsize {
                tx.add_note(&format!("v{i:04}.md"), None, "x\n", &[])
                    .unwrap();
            }
            tx.commit().await.expect("seed big");
            deletes = (0..bsize).map(|i| format!("v{i:04}.md")).collect();
        } else {
            victim_count = 1;
            for name in ["victim.md", "other.md"] {
                let mut tx = client.transaction(None).await.expect("tx");
                tx.add_note(name, None, "x\n", &[]).unwrap();
                tx.commit().await.expect("seed");
            }
            deletes = vec!["victim.md".to_string()];
        }
        // Both splice windows are explicit phase handoffs: the
        // production gates create one sentinel per window and wait
        // for the appender's ack, so placement is causal, not timed.
        // Loop math forces the choreography (growth retries before
        // the tail; clean tail iterations follow applied prefixes
        // and otherwise early-return), so each platform exercises
        // what it guarantees: on strict, window 1 is acked empty so
        // the settle iteration reaches the tail gate, which opens
        // deterministically and holds both batches while real
        // collapse shifts them left; elsewhere both batches ride
        // window-1 sightings (absorbed into the next base and
        // preserved) and window 2 is acked empty if it opens. No
        // timing assumptions on either side: the 1 ms poll steps are
        // synchronization, and both sides fail loudly on bounds.
        unsafe {
            std::env::set_var(
                "NB_API_INDEX_SPLICE_HANDSHAKE_DIR",
                handshake.path(),
            );
        }
        let appender_root = root.clone();
        let appender_handshake = handshake.path().to_path_buf();
        let stop = handshake.path().join("stop");
        let stop_appender = stop.clone();
        // Both sides run on dedicated OS threads: the committer
        // blocks its thread inside the gates (the test runtime is
        // single-threaded, so a tokio-task appender would starve
        // while the gate holds the executor). The appender services
        // both windows until told to stop.
        std::thread::scope(|s| {
            let committer = s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                rt.block_on(async {
                    let client =
                        NbClient::new(&config_for(&env)).expect("client");
                    let mut tx = client.transaction(None).await.expect("tx");
                    for target in &deletes {
                        tx.delete_note(NoteTarget::path(target)).unwrap();
                    }
                    tx.commit().await
                })
            });
            // Strict: window 1 only ever opens (acked empty); the
            // tail window takes every batch at once. Elsewhere:
            // window 1 takes one batch per sighting; window 2 only
            // ever acks.
            let strict_appender = strict;
            let appender = s.spawn(move || {
                use std::io::Write as _;
                let mut pending: Vec<&[&str]> = vec![
                    &["ext-w1.md", "ext-w2.md", "ext-w3.md"],
                    &["ext-w4.md", "ext-w5.md", "ext-w6.md"],
                ];
                let mut placed = 0u8;
                let mut saw_window_2 = false;
                for _ in 0..60000 {
                    if stop_appender.exists() {
                        return (placed, saw_window_2);
                    }
                    for window in [1u8, 2u8] {
                        let sentinel = appender_handshake
                            .join(format!("splice-window-{window}"));
                        if std::fs::symlink_metadata(&sentinel).is_err() {
                            continue;
                        }
                        if window == 2 {
                            saw_window_2 = true;
                        }
                        let take = match (strict_appender, window) {
                            (true, 2) => pending.len(),
                            (false, 1) => usize::from(!pending.is_empty()),
                            _ => 0,
                        };
                        for _ in 0..take {
                            let mut f = std::fs::OpenOptions::new()
                                .append(true)
                                .open(appender_root.join(".index"))
                                .expect("open .index");
                            for name in pending.remove(0) {
                                writeln!(f, "{name}").expect("append");
                            }
                            drop(f);
                            placed += 1;
                        }
                        // Ack the window: the gate proceeds only on
                        // deletion.
                        std::fs::remove_file(&sentinel)
                            .expect("ack splice window");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                panic!("appender outlived its bound without a stop");
            });
            let outcome = committer.join().expect("committer thread");
            // The commit returned, so every gate passed: stop the
            // appender and join it. (The harness snapshot restores
            // the handshake var on closure exit.)
            std::fs::write(&stop, b"").expect("stop appender");
            let (placed, saw_window_2) =
                appender.join().expect("appender thread");
            // Both batches were serviced before the successful stop:
            // the stop file alone does not prove it. On strict the
            // tail window must also have opened: placing both
            // batches there while real collapse shifts them is the
            // collapse-engagement proof (retention below would fail
            // on a truncate fallback that destroys them).
            assert_eq!(placed, 2, "both batches must land mid-splice");
            assert!(
                !strict || saw_window_2,
                "tail window must open on strict"
            );
            outcome.expect("delete");
        });

        // Nothing appended mid-splice was lost; the deletes still
        // blanked; surviving ids stayed stable. Strict workload:
        // every victim line blank, then both batches (collapse
        // engaged, so nothing was lost). Small workload: the single
        // blank plus the survivor, then the pre-splice batch.
        let lines = index_lines(&root, "");
        if strict {
            assert!(
                lines[..victim_count].iter().all(|l| l.is_empty()),
                "victims blanked: {lines:?}"
            );
            let mut tail = lines[victim_count..].to_vec();
            tail.sort();
            assert_eq!(
                tail,
                vec![
                    "ext-w1.md",
                    "ext-w2.md",
                    "ext-w3.md",
                    "ext-w4.md",
                    "ext-w5.md",
                    "ext-w6.md"
                ],
                "{lines:?}"
            );
            for i in 0..victim_count {
                assert!(
                    !root.join(format!("v{i:04}.md")).exists(),
                    "victim gone"
                );
            }
        } else {
            assert_eq!(lines[0], "", "{lines:?}");
            assert_eq!(lines[1], "other.md", "{lines:?}");
            let mut tail = lines[2..].to_vec();
            tail.sort();
            // Non-collapse platforms: the amended spec's guarantee covers
            // the narrowed truncate boundary (retry + refusal), so only
            // the pre-splice batch is asserted there.
            for name in ["ext-w1.md", "ext-w2.md", "ext-w3.md"] {
                assert!(tail.contains(&name.to_string()), "{lines:?}");
            }
            assert!(!root.join("victim.md").exists());
            assert!(root.join("other.md").is_file());
        }
    })
    .await;
}

/// Filesystem block size for aligned range-collapse, if this
/// kernel/filesystem can collapse an aligned range at all. The
/// splice's stale range must be block-aligned for `collapse_range`
/// to engage (offset and length both multiples of the block size),
/// so an unaligned single-byte probe proves nothing about the
/// splice: probe with two full blocks, collapse the first away, and
/// require exactly one block left. Returns `None` when collapse is
/// unavailable, the block size is absurd (workload sizing guard),
/// or the probe itself fails.
#[cfg(target_os = "linux")]
fn collapse_block_size(dir: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let cdir = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat: std::mem::MaybeUninit<libc::statvfs> =
        std::mem::MaybeUninit::zeroed();
    if unsafe { libc::statvfs(cdir.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    let bsize = unsafe { stat.assume_init() }.f_bsize;
    if bsize == 0 || bsize > 8192 {
        return None;
    }
    let probe = dir.join(".collapse-probe");
    if std::fs::write(&probe, vec![b'a'; (2 * bsize) as usize]).is_err() {
        return None;
    }
    let ok = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&probe)
        .map(|f| {
            use std::os::fd::AsRawFd;
            let collapsed = unsafe {
                libc::fallocate(f.as_raw_fd(), 0x08, 0, bsize as libc::off_t)
                    == 0
            };
            collapsed
                && f.metadata().map(|m| m.len() == bsize).unwrap_or(false)
        })
        .unwrap_or(false);
    let _ = std::fs::remove_file(&probe);
    ok.then_some(bsize)
}

/// Non-collapse platforms use the truncate fallback: strict
/// tail-window assertions do not apply there.
#[cfg(not(target_os = "linux"))]
fn collapse_block_size(_dir: &std::path::Path) -> Option<u64> {
    None
}

/// Growing-rename refusal under the tripwire: a same-folder rename
/// to a longer name cannot splice losslessly and is refused at plan
/// validation, while a shorter rename splices in place. Runs
/// everywhere (hermetic); on Unix the body runs in a tripwire child
/// proving zero `nb` spawns end to end.
#[tokio::test]
async fn growing_in_folder_rename_is_refused() {
    #[cfg(unix)]
    {
        if std::env::var_os(XPROC_CHILD).is_some() {
            let log = tripwire_child_setup();
            growing_in_folder_body(Some(&log)).await;
        } else {
            let here = module_path!();
            let here =
                here.split_once("::").map(|(_, rest)| rest).unwrap_or(here);
            run_under_tripwire(&format!(
                "{here}::growing_in_folder_rename_is_refused"
            ))
            .await;
        }
        return;
    }
    #[cfg(not(unix))]
    growing_in_folder_body(None).await;
}

/// Hermetic body: growing same-folder renames refuse; shorter ones
/// splice in place with stable ids.
async fn growing_in_folder_body(log: Option<&std::path::Path>) {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    assert_quiet(log, "setup");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_folder("foo").unwrap();
        tx.commit().await.expect("folder");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("foo/a.md", None, "x\n", &[]).unwrap();
        tx.commit().await.expect("seed");

        // Same-folder rename to a LONGER name cannot splice losslessly:
        // refuse at plan validation (delete + recreate instead).
        let mut tx = client.transaction(None).await.expect("tx");
        tx.move_note(
            NoteTarget::path("foo/a.md"),
            "foo/a_much_longer_name.md",
        )
        .unwrap();
        let err = tx.commit().await.expect_err("growing rename");
        assert!(
            matches!(err, nb_api::NbError::PlanValidation { .. })
                || matches!(err, nb_api::NbError::ValidationError { .. }),
            "{err:?}"
        );
        let root = env.nb_dir().join(env.notebook());
        assert!(root.join("foo/a.md").is_file());
        assert!(!root.join("foo/a_much_longer_name.md").exists());
        assert_eq!(index_lines(&root, "foo"), vec!["a.md"]);

        // Same-folder rename to a SHORTER name still splices in place.
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("foo/longname.md", None, "x\n", &[]).unwrap();
        tx.commit().await.expect("seed2");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.move_note(NoteTarget::path("foo/longname.md"), "foo/s.md")
            .unwrap();
        let outcome = tx.commit().await.expect("shorter rename");
        assert_eq!(outcome.ops[0].numeric_id, Some(2));
        assert_eq!(index_lines(&root, "foo"), vec!["a.md", "s.md"]);
    })
    .await;
    assert_quiet(log, "battery");
    drop(env);
    assert_quiet(log, "cleanup");
}

/// Same-path collision under the tripwire (issues/35
/// qualification): the external writer takes the exact path our plan
/// is about to create, and our commit refuses loudly instead of
/// overwriting. Runs everywhere (hermetic); on Unix the body runs
/// in a tripwire child proving zero `nb` spawns end to end.
#[tokio::test]
async fn same_path_external_create_refuses_collision() {
    #[cfg(unix)]
    {
        if std::env::var_os(XPROC_CHILD).is_some() {
            let log = tripwire_child_setup();
            same_path_body(Some(&log)).await;
        } else {
            let here = module_path!();
            let here =
                here.split_once("::").map(|(_, rest)| rest).unwrap_or(here);
            run_under_tripwire(&format!(
                "{here}::same_path_external_create_refuses_collision"
            ))
            .await;
        }
        return;
    }
    #[cfg(not(unix))]
    same_path_body(None).await;
}

/// Hermetic body: the external writer commits its file first; our
/// same-path create refuses as `IndeterminateCommit` with the writer
/// commit visible in `HEAD`, our bytes never landed.
async fn same_path_body(log: Option<&std::path::Path>) {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    assert_quiet(log, "setup");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = env.nb_dir().join(env.notebook());
        let pre = git_head(&root);
        // External writer takes the exact path our plan is about to create.
        unsafe {
            std::env::set_var("NB_API_SIMULATE_EXTERNAL_WRITER", "1");
            std::env::set_var("NB_API_SIMULATE_EXTERNAL_SAME_PATH", "race.md");
        }
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("race.md", None, "our body\n", &[]).unwrap();
        let err = tx.commit().await.expect_err("same-path race");
        unsafe {
            std::env::remove_var("NB_API_SIMULATE_EXTERNAL_WRITER");
            std::env::remove_var("NB_API_SIMULATE_EXTERNAL_SAME_PATH");
        }
        // Refuse loudly: HEAD moved under us (external commit), so the
        // failure surfaces as IndeterminateCommit — never a silent
        // overwrite, never a checkpoint, never duplicate index entries.
        // Our bytes never landed; the external note is byte-intact.
        match err {
            nb_api::NbError::IndeterminateCommit {
                pre_revision,
                post_revision_observed,
                ..
            } => {
                assert_eq!(pre_revision, pre);
                assert!(
                    post_revision_observed.is_some_and(|h| h != pre),
                    "HEAD must show the external commit"
                );
            },
            other => panic!("expected IndeterminateCommit, got {other:?}"),
        }
        assert_eq!(
            std::fs::read(root.join("race.md")).expect("external file"),
            b"# External\n\nexternal body\n"
        );
        assert_eq!(index_lines(&root, ""), vec!["race.md".to_string()]);
        let shown = client.show_note("race.md", None).await.expect("show");
        assert!(shown.body.contains("external body"), "{:?}", shown.body);
    })
    .await;
    assert_quiet(log, "battery");
    drop(env);
    assert_quiet(log, "cleanup");
}

#[tokio::test]
async fn stale_foreign_lock_is_reaped_but_live_lock_is_not() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        assert_notebook_settled(&env);
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = client.show_notebook_path(None).await.expect("path");
        let lock = root.join(".nb-api-index.lock");

        // Ancient foreign lock: reaped, commit proceeds, lock file gone.
        std::fs::write(&lock, "pid=1 nonce=1 ns=1").unwrap();
        let f = std::fs::File::options().write(true).open(&lock).unwrap();
        f.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        drop(f);
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("reaped.md", None, "x\n", &[]).unwrap();
        tx.commit().await.expect("commit with stale lock");
        assert!(!lock.exists(), "reaped lock must be gone");
        assert!(root.join("reaped.md").is_file());

        // Fresh foreign lock: NOT reaped (left for its live owner); the
        // untracked lock file correctly fails the dirty baseline instead.
        std::fs::write(&lock, "pid=1 nonce=2 ns=2").unwrap();
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("blocked.md", None, "x\n", &[]).unwrap();
        let err = tx.commit().await.expect_err("live lock");
        assert!(
            matches!(err, nb_api::NbError::DirtyBaseline { .. }),
            "{err:?}"
        );
        assert!(lock.exists(), "live lock must not be reaped");
        assert_eq!(
            std::fs::read_to_string(&lock).unwrap(),
            "pid=1 nonce=2 ns=2"
        );
        std::fs::remove_file(&lock).unwrap();
    })
    .await;
}

fn git_head(root: &std::path::Path) -> String {
    git_capture(root, &["rev-parse", "HEAD"]).trim().to_string()
}

fn git_add_commit(root: &std::path::Path, message: &str) {
    git_capture(root, &["add", "-A"]);
    git_capture(root, &["commit", "-m", message, "--no-gpg-sign"]);
}

fn git_capture(root: &std::path::Path, args: &[&str]) -> String {
    let mut cmd = std::process::Command::new("git");
    nb_api::scrub_git_env_std(&mut cmd);
    cmd.current_dir(root).args(args);
    let out = cmd.output().expect("git");
    assert!(out.status.success(), "git {args:?} failed: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_notebook_settled(env: &NbTestEnv) {
    let root = env.nb_dir().join(env.notebook());
    let head = git_capture(&root, &["rev-parse", "--verify", "HEAD^{commit}"]);
    assert!(!head.trim().is_empty(), "HEAD peels to a commit");
    let status = git_capture(&root, &["status", "--porcelain"]);
    assert!(status.trim().is_empty(), "tracked tree dirty: {status:?}");
}
