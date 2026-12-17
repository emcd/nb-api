use super::*;
use std::fs;
#[cfg(feature = "testing")]
use std::io::{Read, Write};
#[cfg(feature = "testing")]
use std::net::TcpListener;
#[cfg(any(feature = "testing", unix))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(feature = "testing")]
use std::sync::Arc;
#[cfg(feature = "testing")]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicU64, Ordering};

static STUB_SEQ: AtomicU64 = AtomicU64::new(0);

/// Serializes stub-spawning tests within this binary: parallel
/// fixture spawns under `cargo test` thread pools intermittently
/// failed at spawn (fork/resource pressure); production error
/// handling is unchanged — the lock only removes fixture-level
/// parallelism. Nextest (process-per-test) is unaffected.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn test_dir(tag: &str) -> PathBuf {
    let seq = STUB_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir()
        .join(format!("nb-api-convert-{tag}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("stub dir");
    dir
}

fn limits(timeout_ms: u64, max_output: usize) -> ConvertLimits {
    ConvertLimits {
        timeout: Duration::from_millis(timeout_ms),
        max_output,
        reap_grace: Duration::from_millis(500),
    }
}

#[cfg(unix)]
fn write_stub(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("stub-pandoc.sh");
    fs::write(&program, body).expect("write stub");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod stub");
    program
}

fn reason_of(err: &NbError) -> &str {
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
        &limits(1000, 1024),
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
    // Executable file resolves to its concrete path.
    fs::write(&plain, "#!/bin/sh\nexit 0\n").expect("write executable");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o755))
        .expect("chmod executable");
    let resolved =
        resolve_on_path("pandoc", Some(dir.as_os_str())).expect("resolves");
    assert_eq!(resolved, dir.join("pandoc"));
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
    let program = dir.join("pandoc");
    fs::write(&program, "echo passthrough-marker\n").expect("write text");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &limits(5000, 1024),
    )
    .await
    .expect_err("shebang-less candidate must not shell-execute");
    assert_eq!(reason_of(&err), "spawn_failed");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn missing_interpreter_is_spawn_failed_not_missing() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("nointerp");
    let program = dir.join("pandoc");
    fs::write(&program, "#!/nonexistent/nb-api-no-interpreter\necho hi\n")
        .expect("write interpreter stub");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .expect("chmod");
    let err = convert_html_on_path(
        "<p>x</p>",
        "pandoc",
        Some(dir.as_os_str()),
        &limits(5000, 1024),
    )
    .await
    .expect_err("missing interpreter must fail spawn");
    // Resolution found the candidate; the interpreter NotFound
    // at spawn is spawn_failed, never pandoc_missing.
    assert_eq!(reason_of(&err), "spawn_failed");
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
        &limits(1000, 1024),
    )
    .await
    .expect_err("non-executable program must fail");
    assert_eq!(reason_of(&err), "spawn_failed");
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
    // name to the spawner (which would shell-fallback a
    // shebang-less file). Cwd-relative fixture is safe under
    // the serial lock and removed on every path below.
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
        &limits(5000, 1024),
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
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\nprintf '# converted\\n'\n",
        argv_file.display(),
        stdin_file.display()
    );
    let program = write_stub(&dir, &body);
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
    let body = "#!/bin/sh\nhead -c 204800 /dev/zero | tr '\\0' 'b'\ncat > /dev/null\n";
    let program = write_stub(&dir, body);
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
    let body = "#!/bin/sh\necho 'secret-stderr-token' >&2\nexit 3\n";
    let program = write_stub(&dir, body);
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
    let body = "#!/bin/sh\nprintf 'early\\n'\nexit 0\n";
    let program = write_stub(&dir, body);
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
    .expect("early zero exit converts");
    assert_eq!(out, "early\n");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
fn pid_exited(pid: i32) -> bool {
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
async fn wait_pid_exited(pid: i32, budget: Duration) -> bool {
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
    let body = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
        pid_file.display()
    );
    let program = write_stub(&dir, &body);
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
    let body = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
        pid_file.display()
    );
    let program = write_stub(&dir, &body);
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
    let body = "#!/bin/sh\nhead -c 64 /dev/zero | tr '\\0' 'x'\n";
    let program = write_stub(&dir, body);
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
    let body = "#!/bin/sh\nprintf '\\377\\376'\n";
    let program = write_stub(&dir, body);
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

// ---------- import-level pins (testing feature) ----------

#[cfg(feature = "testing")]
fn serve_once(body: &[u8]) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_thread = hits.clone();
    let owned = body.to_vec();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        hits_thread.fetch_add(1, Ordering::SeqCst);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let mut seen: Vec<u8> = Vec::new();
        while seen.len() < 16384 && !seen.windows(4).any(|w| w == b"\r\n\r\n")
        {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            owned.len()
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.write_all(&owned);
        let _ = stream.flush();
    });
    (port, hits)
}

#[cfg(feature = "testing")]
fn git_stdout(root: &Path, args: &[&str]) -> String {
    let mut cmd = std::process::Command::new("git");
    crate::git_env::scrub_git_env_std(&mut cmd);
    let output = cmd.current_dir(root).args(args).output().expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Pins a repo-local git identity on the fixture notebook so
/// committing imports succeed on hosts without a configured
/// global identity (hosted runners). In-crate tests aim the
/// client via the store-root override instead of isolated
/// environment/HOME, so the hermetic fixture identity in its
/// HOME gitconfig is not in effect here.
#[cfg(feature = "testing")]
fn ensure_git_identity(root: &Path) {
    for (key, value) in [
        ("user.email", "nb-api-test@example.com"),
        ("user.name", "nb-api test"),
    ] {
        let mut cmd = std::process::Command::new("git");
        crate::git_env::scrub_git_env_std(&mut cmd);
        let out = cmd
            .current_dir(root)
            .args(["config", "--local", key, value])
            .output()
            .expect("git config runs");
        assert!(
            out.status.success(),
            "git config {key} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(feature = "testing")]
fn tree_snapshot(root: &Path) -> (String, Vec<u8>) {
    (
        git_stdout(root, &["rev-parse", "HEAD"]),
        fs::read(root.join(".index")).expect("read index"),
    )
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn converted_import_commits_stub_markdown() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-ok");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf '# converted\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    ensure_git_identity(&env.nb_dir().join(env.notebook()));
    let url = format!("http://127.0.0.1:{port}/page.html");
    let outcome = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits {
                timeout: Duration::from_secs(5),
                max_output: 1024,
                reap_grace: Duration::from_millis(500),
            },
            &program_str,
            None,
        )
        .await
        .0
        .expect("converted import commits");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let dest = outcome.ops[0]
        .path
        .clone()
        .expect("committed destination path");
    assert!(
        dest.ends_with("page.html"),
        "derived name retained incl. extension: {dest:?}"
    );
    let root = env.nb_dir().join(env.notebook());
    let committed = fs::read_to_string(root.join(&dest)).expect("read note");
    assert_eq!(committed, "# converted\n");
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
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn missing_program_conversion_is_pure() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-missing");
    // Bare-name production resolution against an empty PATH
    // value: no candidate exists, the sole pandoc_missing
    // condition, exercised through the public seam shape.
    let path_var = dir.as_os_str().to_os_string();
    let root = env.nb_dir().join(env.notebook());
    let before = tree_snapshot(&root);

    let (port, _hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            "pandoc",
            Some(path_var.clone()),
        )
        .await;
    let err = result.expect_err("missing converter must fail");
    assert_eq!(reason_of(&err), "pandoc_missing");
    assert_eq!(tree_snapshot(&root), before, "HEAD/.index unchanged");

    // Missing notebook is not created by the refused conversion.
    let mut client2 = NbClient::new(&Config {
        notebook: Some("convert-missing-nb".to_string()),
        create_notebook: true,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client2");
    client2.store_root_override = Some(env.nb_dir().to_path_buf());
    let (port2, _hits2) = serve_once(b"<html><body>hi</body></html>");
    let url2 = format!("http://127.0.0.1:{port2}/page.html");
    let (result2, _done2) = client2
        .import_url_seamed(
            &url2,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            "pandoc",
            Some(path_var.clone()),
        )
        .await;
    assert!(result2.is_err(), "missing converter refuses pre-create");
    assert!(
        !env.nb_dir().join("convert-missing-nb").exists(),
        "refused conversion creates no notebook"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn non_utf8_body_refuses_before_spawn() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-nonutf8");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf 'unreachable\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, _hits) = serve_once(&[0xff, 0xfe, 0x00, 0x01]);
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::ValidationError { .. })),
        "non-UTF-8 refuses as unconverted import: {result:?}"
    );
    assert!(
        !argv_file.exists(),
        "converter must not spawn for non-UTF-8 input"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn opted_out_convert_spawns_nothing() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-optout");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf 'unreachable\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: false,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::ValidationError { .. })),
        "opted-out import refuses: {result:?}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "opted-out import performs zero connections"
    );
    assert!(!argv_file.exists(), "opted-out import spawns no converter");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn converted_override_wins_and_collision_is_hard() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-override");
    let body = "#!/bin/sh\ncat > /dev/null\nprintf '# converted\\n'\n";
    let program = write_stub(&dir, body);
    let program_str = program.to_str().expect("utf8 path").to_string();
    let root = env.nb_dir().join(env.notebook());
    ensure_git_identity(&root);

    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());

    // Override wins under conversion: converted Markdown lands
    // at the override destination, not the derived name.
    let (port, _hits) = serve_once(b"<html><body>hi</body></html>");
    let url = format!("http://127.0.0.1:{port}/page.html");
    let outcome = client
        .import_url_seamed(
            &url,
            None,
            Some("custom.md"),
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await
        .0
        .expect("converted override import commits");
    let dest = outcome.ops[0]
        .path
        .clone()
        .expect("committed destination path");
    assert!(
        dest.ends_with("custom.md"),
        "override destination wins: {dest:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join(&dest)).expect("read note"),
        "# converted\n"
    );

    // Taken destination collides hard after conversion,
    // changing nothing from the second import.
    let before = tree_snapshot(&root);
    let (port2, _hits2) = serve_once(b"<html><body>again</body></html>");
    let url2 = format!("http://127.0.0.1:{port2}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url2,
            None,
            Some("custom.md"),
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::PathCollision { .. })),
        "taken destination collides hard: {result:?}"
    );
    assert_eq!(tree_snapshot(&root), before, "HEAD/.index unchanged");
    let _ = fs::remove_dir_all(&dir);
}
