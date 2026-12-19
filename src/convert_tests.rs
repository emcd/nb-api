use super::*;
use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static STUB_SEQ: AtomicU64 = AtomicU64::new(0);

/// Serializes stub-spawning tests within this binary: parallel
/// fixture spawns under `cargo test` thread pools intermittently
/// failed at spawn (fork/resource pressure); production error
/// handling is unchanged — the lock only removes fixture-level
/// parallelism. Nextest (process-per-test) is unaffected.
pub(super) static SERIAL: tokio::sync::Mutex<()> =
    tokio::sync::Mutex::const_new(());

pub(super) fn test_dir(tag: &str) -> PathBuf {
    let seq = STUB_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir()
        .join(format!("nb-api-convert-{tag}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("stub dir");
    dir
}

pub(super) fn limits(timeout_ms: u64, max_output: usize) -> ConvertLimits {
    ConvertLimits {
        timeout: Duration::from_millis(timeout_ms),
        max_output,
        reap_grace: Duration::from_millis(500),
    }
}

/// Links the checked-in conversion stub script into a
/// test's private directory under a mode name and returns
/// the symlink path to pass as the converter program. The
/// script dispatches on its $0 basename and reads parameter
/// data files (`count`, `exitcode`, `output`, `pid.txt`)
/// beside the symlink — no process-global environment is
/// mutated, and the checked-in executable is never opened
/// for writing during tests, so no writable fd to it can
/// exist at launch time (no ETXTBSY window).
#[cfg(unix)]
pub(super) fn stub_program_for(dir: &Path, mode: &str) -> PathBuf {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/convert_stub.sh");
    let link = dir.join(mode);
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(&script, &link)
        .expect("symlink checked-in stub");
    link
}

pub(super) fn reason_of(err: &NbError) -> &str {
    match err {
        NbError::ConvertFailed { reason } => reason,
        other => panic!("expected ConvertFailed, got {other:?}"),
    }
}

#[tokio::test]
async fn absent_explicit_path_is_spawn_failed() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("missing");
    let program = dir.join("no-such-pandoc");
    let err = convert_html(
        "<p>x</p>",
        program.to_str().expect("utf8 path"),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("absent explicit path must fail");
    // Explicit paths skip resolution: a missing file is a
    // spawn failure, never pandoc_missing (resolution absence
    // is the sole missing condition, pinned next).
    assert_eq!(reason_of(&err), "spawn_failed");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bare_name_without_candidate_is_pandoc_missing() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("bare-missing");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &limits(1000, 1024),
    )
    .await
    .expect_err("unresolvable bare name must fail");
    assert_eq!(reason_of(&err), "pandoc_missing");
    assert!(
        format!("{err}").contains("install sandbox-capable pandoc"),
        "missing display carries sanitized remediation: {err}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn resolve_on_path_finds_only_executable_files() {
    let dir = test_dir("resolve");
    // No candidate yet.
    assert_eq!(resolve_on_path("pandoc", Some(dir.as_os_str())), None);
    // Non-executable file is not a candidate.
    let plain = dir.join("pandoc");
    fs::write(&plain, "text").expect("write plain");
    assert_eq!(resolve_on_path("pandoc", Some(dir.as_os_str())), None);
    // Executable file resolves to its concrete absolute path.
    fs::write(&plain, "#!/bin/sh\nexit 0\n").expect("write executable");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o755))
        .expect("chmod executable");
    let resolved =
        resolve_on_path("pandoc", Some(dir.as_os_str())).expect("resolves");
    assert_eq!(resolved, dir.join("pandoc"));
    assert!(resolved.is_absolute());
    let _ = fs::remove_dir_all(&dir);

    // A directory with the candidate name never resolves.
    let dir2 = test_dir("resolve-dir");
    fs::create_dir(dir2.join("pandoc")).expect("mkdir candidate");
    assert_eq!(resolve_on_path("pandoc", Some(dir2.as_os_str())), None);
    let _ = fs::remove_dir_all(&dir2);
}

#[cfg(unix)]
#[tokio::test]
async fn shebangless_bare_name_fails_spawn_not_shell() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("shebangless");
    // Executable text file without a shebang: bare-name spawner
    // lookup would shell-fallback it (glibc execvp); library
    // resolution + direct launch must refuse typed instead.
    // The payload would create a marker file if any shell
    // interpreted it, so marker absence proves non-execution
    // beyond the spawn_failed classification alone.
    let marker = dir.join("shell-ran.marker");
    let program = dir.join("pandoc");
    fs::write(
        &program,
        format!("touch '{}'\necho passthrough-marker\n", marker.display()),
    )
    .expect("write text");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("shebang-less candidate must not shell-execute");
    assert_eq!(reason_of(&err), "spawn_failed");
    assert!(
        !marker.exists(),
        "shebang-less candidate must never execute as shell"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn missing_interpreter_is_spawn_failed_not_missing() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("nointerp");
    // Immutable checked-in fixture via symlink: the candidate
    // is never written during the test, so no writable fd to
    // it can exist at launch (no ETXTBSY window racing the
    // ENOENT diagnostic assertion below).
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/missing_interpreter.sh");
    std::os::unix::fs::symlink(&fixture, dir.join("pandoc"))
        .expect("symlink missing-interpreter fixture");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("missing interpreter must fail spawn");
    // Resolution found the candidate; the interpreter NotFound
    // at spawn is spawn_failed, never pandoc_missing.
    assert_eq!(reason_of(&err), "spawn_failed");
    // The buffered errno frame (written before the child's
    // _exit, before any reactor polling) decodes to ENOENT.
    let diag = spawn_diagnostic().expect("frame diagnostic recorded");
    assert_eq!(diag.0, DIAG_STAGE_FRAME);
    assert_eq!(diag.1, libc::ENOENT);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn non_executable_program_is_spawn_failed() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("noexec");
    let program = dir.join("stub-not-executable");
    fs::write(&program, "not a program").expect("write file");
    let err = convert_html(
        "<p>x</p>",
        program.to_str().expect("utf8 path"),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("non-executable program must fail");
    assert_eq!(reason_of(&err), "spawn_failed");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn malformed_magic_candidate_fails_spawn_not_shell() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("badmagic");
    // ELF magic followed by shell text: a prefix screen would
    // wave this through to the spawner (the /192 defect class).
    // Direct `execve` launch must fail spawn_failed with no
    // shell execution and no passthrough output on every
    // qualified Unix platform (the payload's marker-file touch
    // proves non-execution).
    let marker = dir.join("shell-ran.marker");
    let program = dir.join("pandoc");
    let mut bytes = vec![0x7f, b'E', b'L', b'F'];
    bytes.extend_from_slice(
        format!("\ntouch '{}'\necho passthrough-marker\n", marker.display())
            .as_bytes(),
    );
    fs::write(&program, bytes).expect("write malformed candidate");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod candidate");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("malformed candidate must not shell-execute");
    assert_eq!(reason_of(&err), "spawn_failed");
    assert!(
        !marker.exists(),
        "malformed candidate must never execute as shell"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn resolve_never_returns_bare_name() {
    for pv in ["", ":", "relative-never-exists-xyz", "/nonexistent-xyz"] {
        if let Some(p) = resolve_on_path("pandoc", Some(pv.as_ref())) {
            assert!(p.is_absolute(), "pv={pv:?} resolved bare: {p:?}");
        }
    }
    if let Some(p) = resolve_on_path("pandoc", None) {
        assert!(p.is_absolute(), "unset PATH resolved bare: {p:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn empty_component_resolves_absolute_and_refuses_shell() {
    let _serial = SERIAL.lock().await;
    // Probe planted at the process cwd root under a unique
    // name; an empty PATH component denotes cwd (POSIX), and
    // resolution must absolutize it — never return the bare
    // name to a spawner lookup (which would shell-fallback a
    // shebang-less file). Direct execve launch of the resolved
    // shebang-less candidate refuses spawn_failed.
    // Cwd-relative fixture is safe under the serial lock and
    // removed on every path below.
    let cwd = std::env::current_dir().expect("cwd");
    let probe_name = format!("nb-api-emptyseg-{}", std::process::id());
    let probe = cwd.join(&probe_name);
    fs::write(&probe, "echo passthrough-marker\n").expect("write probe");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o755))
        .expect("chmod probe");
    let absent = test_dir("emptyseg-absent");
    let path_var = format!(":{}", absent.display());
    let path_os = std::ffi::OsStr::new(&path_var);
    let resolved = resolve_on_path(&probe_name, Some(path_os))
        .expect("empty component resolves via cwd");
    assert!(
        resolved.is_absolute(),
        "launch path must be absolute: {resolved:?}"
    );
    assert_eq!(resolved.parent(), Some(cwd.as_path()));
    let err = convert_html_on_path(
        "<p>x</p>",
        &probe_name,
        Some(path_os),
        &ConvertLimits::default(),
    )
    .await
    .expect_err("shebang-less cwd candidate must not shell-execute");
    assert_eq!(reason_of(&err), "spawn_failed");
    let _ = fs::remove_file(&probe);
    let _ = fs::remove_dir_all(&absent);
}

#[cfg(unix)]
#[tokio::test]
async fn relative_entry_resolves_absolute() {
    let _serial = SERIAL.lock().await;
    let cwd = std::env::current_dir().expect("cwd");
    let rel_dir_name = format!("nb-api-relfix-{}", std::process::id());
    let rel_dir = cwd.join(&rel_dir_name);
    fs::create_dir_all(&rel_dir).expect("relative fixture dir");
    let probe_name = format!("nb-api-relprobe-{}", std::process::id());
    let probe = rel_dir.join(&probe_name);
    fs::write(&probe, "#!/bin/sh\nexit 0\n").expect("write probe");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o755))
        .expect("chmod probe");
    let resolved = resolve_on_path(
        &probe_name,
        Some(std::ffi::OsStr::new(&rel_dir_name)),
    )
    .expect("relative entry resolves");
    assert!(
        resolved.is_absolute(),
        "relative entry must absolutize: {resolved:?}"
    );
    assert_eq!(resolved.parent(), Some(rel_dir.as_path()));
    let _ = fs::remove_dir_all(&rel_dir);
}

#[cfg(windows)]
#[test]
fn resolve_windows_excludes_batch_candidates() {
    let dir = test_dir("win-resolve");
    fs::write(dir.join("pandoc.bat"), "@echo off\r\n").expect("write bat");
    fs::write(dir.join("pandoc.cmd"), "@echo off\r\n").expect("write cmd");
    assert_eq!(
        resolve_on_path("pandoc", Some(dir.as_os_str())),
        None,
        "batch candidates are excluded (cmd.exe dispatch)"
    );
    fs::write(dir.join("pandoc.exe"), b"MZ").expect("write exe");
    let resolved = resolve_on_path("pandoc", Some(dir.as_os_str()))
        .expect("exe candidate resolves");
    assert!(resolved.is_absolute(), "launch path absolute: {resolved:?}");
    assert!(
        resolved
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("pandoc.exe"),
        "only .EXE candidates resolve: {resolved:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn success_records_exact_argv_and_stdin() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("success");
    let argv_file = dir.join("argv.txt");
    let stdin_file = dir.join("stdin.txt");
    let program = stub_program_for(&dir, "stub-record");
    let out = convert_html(
        "<html><body>hi</body></html>",
        program.to_str().expect("utf8 path"),
        &limits(5000, 1024),
    )
    .await
    .expect("stub conversion succeeds");
    assert_eq!(out, "# converted\n");
    let argv = fs::read_to_string(&argv_file).expect("argv record");
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        vec![
            "--sandbox",
            "--from",
            "html",
            "--to",
            "markdown",
            "--wrap=preserve"
        ]
    );
    assert_eq!(
        fs::read_to_string(&stdin_file).expect("stdin record"),
        "<html><body>hi</body></html>"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn output_before_input_completes_without_deadlock() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("interleave");
    fs::write(dir.join("count"), "204800").expect("write count");
    let program = stub_program_for(&dir, "stub-output-before-input");
    let input = "a".repeat(204800);
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        convert_html(
            &input,
            program.to_str().expect("utf8 path"),
            &limits(10000, 1024 * 1024),
        ),
    )
    .await
    .expect("watchdog: conversion deadlocked")
    .expect("interleaved conversion succeeds");
    assert_eq!(out.len(), 204800);
    assert!(out.bytes().all(|b| b == b'b'));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn early_nonzero_exit_is_pandoc_failed_sanitized() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("earlyfail");
    fs::write(dir.join("exitcode"), "3").expect("write exitcode");
    let program = stub_program_for(&dir, "stub-early-nonzero");
    let input = "a".repeat(204800);
    let err = tokio::time::timeout(
        Duration::from_secs(15),
        convert_html(
            &input,
            program.to_str().expect("utf8 path"),
            &limits(10000, 1024 * 1024),
        ),
    )
    .await
    .expect("watchdog: conversion hung")
    .expect_err("early nonzero exit must fail");
    assert_eq!(reason_of(&err), "pandoc_failed");
    assert!(
        !format!("{err}").contains("secret-stderr-token"),
        "stderr must never surface: {err}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn early_zero_exit_converts_without_reading_input() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("earlyzero");
    let program = stub_program_for(&dir, "stub-early-zero");
    let input = "a".repeat(204800);
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        convert_html(
            &input,
            program.to_str().expect("utf8 path"),
            &limits(10000, 1024 * 1024),
        ),
    )
    .await
    .expect("watchdog: conversion hung")
    .unwrap_or_else(|e| {
        panic!(
            "early zero exit converts: {e:?} diag={:?}",
            spawn_diagnostic()
        )
    });
    assert_eq!(out, "early\n");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
pub(super) fn pid_exited(pid: i32) -> bool {
    if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
        if let Some(idx) = stat.rfind(')') {
            let rest = stat[idx + 1..].trim_start();
            if let Some(c) = rest.chars().next() {
                return matches!(c, 'Z' | 'X' | 'x');
            }
        }
        return false;
    }
    let rc = unsafe { libc::kill(pid, 0) };
    rc == -1
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(unix)]
pub(super) async fn wait_pid_exited(pid: i32, budget: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        if pid_exited(pid) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return pid_exited(pid);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn hang_times_out_and_child_exits() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("hang");
    let pid_file = dir.join("pid.txt");
    let program = stub_program_for(&dir, "stub-hang");
    let started = tokio::time::Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(10),
        convert_html(
            "<p>x</p>",
            program.to_str().expect("utf8 path"),
            &limits(200, 1024),
        ),
    )
    .await
    .expect("watchdog: timeout path hung")
    .expect_err("hanging converter must time out");
    assert_eq!(reason_of(&err), "timeout");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout+grace bound regressed: {:?}",
        started.elapsed()
    );
    let pid: i32 = fs::read_to_string(&pid_file)
        .expect("pid record")
        .trim()
        .parse()
        .expect("pid parses");
    assert!(
        wait_pid_exited(pid, Duration::from_secs(5)).await,
        "child {pid} must be observed exited after deadline kill"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn caller_cancellation_observed_child_exit() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("cancel");
    let pid_file = dir.join("pid.txt");
    let program = stub_program_for(&dir, "stub-hang");
    let program_str = program.to_str().expect("utf8 path").to_string();
    // Blocked-write shape: the stub never reads stdin and the
    // input far exceeds pipe capacity, so the writer is parked
    // in write_all when cancellation lands. The writer future
    // is owned by the drive (no detached task), so aborting
    // the drive ends the write with it.
    let input = "a".repeat(4 * 1024 * 1024);
    let task = tokio::spawn(async move {
        convert_html(&input, &program_str, &limits(30000, 1024)).await
    });
    // Synchronize on the child's observable start (pid record),
    // never on elapsed-time guesses.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !pid_file.exists() {
        if task.is_finished() {
            panic!(
                "converter exited before pid publish: diag={:?}",
                spawn_diagnostic()
            );
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "stub must record its pid"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pid: i32 = fs::read_to_string(&pid_file)
        .expect("pid record")
        .trim()
        .parse()
        .expect("pid parses");
    task.abort();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("watchdog: cancelled drive (incl. blocked writer) must end")
        .expect_err("cancelled task reports cancellation");
    assert!(
        wait_pid_exited(pid, Duration::from_secs(5)).await,
        "direct child {pid} must be observed exited after cancellation"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn exact_cap_admits_and_cap_plus_one_refuses() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("cap");
    fs::write(dir.join("count"), "64").expect("write count");
    let program = stub_program_for(&dir, "stub-cap");
    let program_str = program.to_str().expect("utf8 path");
    let out = convert_html("<p>x</p>", program_str, &limits(5000, 64))
        .await
        .expect("exact-cap output admits");
    assert_eq!(out.len(), 64);
    let err = convert_html("<p>x</p>", program_str, &limits(5000, 63))
        .await
        .expect_err("cap+1 output must refuse");
    assert_eq!(reason_of(&err), "output_too_large");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn invalid_utf8_stdout_is_sanitized() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("badutf8");
    let program = stub_program_for(&dir, "stub-badutf8");
    let err = convert_html(
        "<p>x</p>",
        program.to_str().expect("utf8 path"),
        &limits(5000, 1024),
    )
    .await
    .expect_err("non-UTF-8 stdout must fail");
    assert_eq!(reason_of(&err), "invalid_utf8");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn launch_watch_classification_table() {
    // Clean EOF confirms exec.
    let mut watch = LaunchWatch::new();
    assert_eq!(watch.verdict(), LaunchVerdict::Pending);
    watch.feed_eof();
    assert_eq!(watch.verdict(), LaunchVerdict::Confirmed);
    assert!(!watch.frame_present());

    // Complete frame latches launch failure.
    let mut watch = LaunchWatch::new();
    watch.feed(&[2, 0, 0, 0]);
    assert_eq!(watch.verdict(), LaunchVerdict::Failed);
    assert!(watch.frame_present());

    // Partial frame is pending mid-drive but present at the
    // terminal drain (spawn_failed precedence).
    let mut watch = LaunchWatch::new();
    watch.feed(&[2, 0]);
    assert_eq!(watch.verdict(), LaunchVerdict::Pending);
    assert!(watch.frame_present());
    watch.feed_eof();
    assert!(watch.frame_present());

    // Protocol error latches failure.
    let mut watch = LaunchWatch::new();
    watch.feed_error();
    assert_eq!(watch.verdict(), LaunchVerdict::Failed);

    // Overfeeding caps at the 4-byte frame.
    let mut watch = LaunchWatch::new();
    watch.feed(&[0u8; 16]);
    assert_eq!(watch.frame_len(), 4);
}
