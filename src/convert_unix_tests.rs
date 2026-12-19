//! Unix direct-launch boundary pins, split from
//! `convert_tests` for the line-count gate: spawn
//! ownership, the concurrent handshake, the pre-exec signal
//! protocol, descriptor staging, and creation-strategy
//! coverage.

use super::convert_unix::{SCAN_BOUND, create_pipe_pair, prepare_spawn};
use super::tests::{
    SERIAL, limits, reason_of, stub_program_for, test_dir, wait_pid_exited,
};
use super::*;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

#[cfg(unix)]
#[test]
fn scan_bound_matches_documented_coverage() {
    #[cfg(all(
        target_os = "linux",
        not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "mips32r6",
            target_arch = "mips64r6"
        ))
    ))]
    assert_eq!(SCAN_BOUND, Some(65));
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "mips32r6",
            target_arch = "mips64r6"
        )
    ))]
    assert_eq!(SCAN_BOUND, Some(129));
    #[cfg(target_os = "android")]
    {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(SCAN_BOUND, Some(65));
        #[cfg(not(target_pointer_width = "64"))]
        assert_eq!(SCAN_BOUND, None);
    }
    #[cfg(any(target_os = "freebsd", target_os = "netbsd"))]
    assert_eq!(SCAN_BOUND, Some(129));
    #[cfg(target_os = "openbsd")]
    assert_eq!(SCAN_BOUND, Some(33));
    #[cfg(target_os = "macos")]
    assert_eq!(SCAN_BOUND, Some(32));
}

#[cfg(unix)]
#[test]
fn prepared_fds_are_cloexec_and_staged() {
    let prep = prepare_spawn(Path::new("/bin/true")).expect("prepare");
    for fd in prep.fds {
        assert!(fd >= 3, "prepared fd {fd} must be staged above stdio");
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        assert!(
            flags >= 0 && flags & libc::FD_CLOEXEC != 0,
            "fd {fd} must carry FD_CLOEXEC (flags {flags})"
        );
    }
}

#[cfg(unix)]
#[test]
fn closed_stdio_preparation_stages_fds() {
    use std::os::fd::AsRawFd;
    let (report_r, report_w) = create_pipe_pair().expect("report pipe pair");
    let (rr, rw) = (report_r.as_raw_fd(), report_w.as_raw_fd());
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork for staging probe");
    if pid == 0 {
        unsafe {
            libc::close(0);
            libc::close(1);
            libc::close(2);
            let code = match prepare_spawn(Path::new("/bin/true")) {
                Ok(prep) => {
                    let byte = if prep.fds.iter().all(|fd| *fd >= 3) {
                        1u8
                    } else {
                        2u8
                    };
                    libc::write(rw, [byte].as_ptr().cast(), 1);
                    0
                },
                Err(_) => {
                    libc::write(rw, [3u8].as_ptr().cast(), 1);
                    4
                },
            };
            libc::_exit(code);
        }
    }
    drop(report_w);
    // Bounded read of the report byte (watchdog via poll so a
    // wedged child fails the test instead of hanging it).
    let mut byte = [0u8; 1];
    let polled = unsafe {
        let mut pfd = libc::pollfd {
            fd: rr,
            events: libc::POLLIN,
            revents: 0,
        };
        libc::poll(&mut pfd, 1, 5000)
    };
    if polled <= 0 {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    let nread = if polled > 0 {
        unsafe { libc::read(rr, byte.as_mut_ptr().cast(), 1) }
    } else {
        -1
    };
    drop(report_r);
    let mut status: libc::c_int = 0;
    loop {
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc == pid {
            break;
        }
        assert!(rc < 0, "waitpid for staging child");
        assert_ne!(
            std::io::Error::last_os_error().kind(),
            std::io::ErrorKind::Interrupted,
            "waitpid interrupted unexpectedly"
        );
    }
    assert_eq!(nread, 1, "staging child must report a byte");
    assert_eq!(byte[0], 1, "every prepared fd staged >= 3");
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "staging child exit status {status}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn withheld_errpipe_eof_conversion_completes() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("withheld-eof");
    // Output-before-input at >pipe-buffer scale in both
    // directions: the concurrent handshake must not gate the
    // data plane on errpipe EOF (the seam retains a writer
    // dup in the parent past child exit).
    fs::write(dir.join("count"), "204800").expect("write count");
    let program = stub_program_for(&dir, "stub-output-before-input");
    let input = "a".repeat(204800);
    let seam = SpawnSeam {
        withhold_errpipe_eof: true,
        ..SpawnSeam::default()
    };
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        convert_html_seamed(
            &input,
            program.to_str().expect("utf8 path"),
            None,
            &limits(10000, 1024 * 1024),
            seam,
        ),
    )
    .await
    .expect("watchdog: withheld-EOF conversion deadlocked")
    .expect("withheld-EOF conversion completes");
    assert_eq!(out.len(), 204800);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn retained_stdin_writer_times_out_bounded() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("retained-stdin");
    let program = stub_program_for(&dir, "stub-pid-cat");
    // The seam retains a dup of the stdin write end in the
    // parent past the drive's own close, so the converter
    // never sees EOF (an H2-violating fork-retained copy):
    // the conversion must surface bounded `timeout`, not hang.
    let seam = SpawnSeam {
        retain_stdin_writer: true,
        ..SpawnSeam::default()
    };
    let started = tokio::time::Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(10),
        convert_html_seamed(
            "<p>x</p>",
            program.to_str().expect("utf8 path"),
            None,
            &limits(400, 1024),
            seam,
        ),
    )
    .await
    .expect("watchdog: retained-writer conversion hung")
    .expect_err("retained stdin writer must deny EOF");
    assert_eq!(reason_of(&err), "timeout");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "retained-writer timeout must stay bounded: {:?}",
        started.elapsed()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn git_env_never_reaches_converter() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("gitenv");
    let program = stub_program_for(&dir, "stub-envprobe");
    let prior = std::env::var_os("GIT_DIR");
    unsafe { std::env::set_var("GIT_DIR", "/poison") };
    let result = convert_html(
        "<p>x</p>",
        program.to_str().expect("utf8 path"),
        &limits(5000, 1024),
    )
    .await;
    unsafe {
        match &prior {
            Some(value) => std::env::set_var("GIT_DIR", value),
            None => std::env::remove_var("GIT_DIR"),
        }
    }
    let out = result.expect("env-probe conversion succeeds");
    assert_eq!(out, "absent\n", "GIT_* must be scrubbed from converter env");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn reaped_unobserved_exit_suppresses_kill_requests() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("reaped-unobserved");
    let pid_file = dir.join("pid.txt");
    let program = stub_program_for(&dir, "stub-pid-exit");
    let spawned =
        spawn_convert(&program, &limits(5000, 1024), SpawnSeam::default())
            .expect("spawn immediate-exit stub");
    // Synchronize on reaper completion (exit reaped, still
    // unobserved by any wait), then drop: the completion flag
    // must suppress any kill request deterministically.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !spawned.child.completion() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "reaper must report completion"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let pid: i32 = fs::read_to_string(&pid_file)
        .expect("pid record")
        .trim()
        .parse()
        .expect("pid parses");
    assert!(
        wait_pid_exited(pid, Duration::from_secs(5)).await,
        "reaped pid {pid} must be gone"
    );
    assert_eq!(
        spawned.child.kill_requests(),
        0,
        "no kill request may be issued after reap completion"
    );
    drop(spawned);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn running_child_cancellation_still_requests_kill() {
    let _serial = SERIAL.lock().await;
    let dir = test_dir("running-cancel");
    let pid_file = dir.join("pid.txt");
    let program = stub_program_for(&dir, "stub-hang");
    let mut spawned =
        spawn_convert(&program, &limits(5000, 1024), SpawnSeam::default())
            .expect("spawn hanging stub");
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
    assert!(
        !spawned.child.completion(),
        "running child must not report completion"
    );
    spawned.child.kill();
    assert_eq!(
        spawned.child.kill_requests(),
        1,
        "cancellation of a live child must still request kill"
    );
    assert_eq!(
        spawned.child.wait().await,
        WaitOutcome::Failure,
        "SIGKILLed child classifies by signal death"
    );
    assert!(
        wait_pid_exited(pid, Duration::from_secs(5)).await,
        "killed pid {pid} must be observed exited"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn overlapping_conversions_complete_concurrently() {
    // No serial lock and no shared env: each conversion gets
    // its own symlink+parameter dir; the two conversions run
    // genuinely concurrently.
    // Exercises overlapping spawn windows (internal
    // serialization on the non-atomic branch).
    let dir1 = test_dir("overlap1");
    let dir2 = test_dir("overlap2");
    let p1 = stub_program_for(&dir1, "stub-success");
    let p2 = stub_program_for(&dir2, "stub-success");
    let lim = limits(5000, 1024);
    let (r1, r2) = tokio::join!(
        convert_html("<p>a</p>", p1.to_str().expect("utf8 path"), &lim),
        convert_html("<p>b</p>", p2.to_str().expect("utf8 path"), &lim),
    );
    assert_eq!(r1.expect("first conversion"), "ok\n");
    assert_eq!(r2.expect("second conversion"), "ok\n");
    let _ = fs::remove_dir_all(&dir1);
    let _ = fs::remove_dir_all(&dir2);
}

#[cfg(unix)]
static HANDLER_FD: AtomicI32 = AtomicI32::new(-1);

#[cfg(unix)]
extern "C" fn record_pid_handler(_sig: i32) {
    let fd = HANDLER_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    let mut pid = unsafe { libc::getpid() as u32 };
    let mut tmp = [0u8; 12];
    let mut i = 11usize;
    if pid == 0 {
        i -= 1;
        tmp[i] = b'0';
    } else {
        while pid > 0 {
            i -= 1;
            tmp[i] = b'0' + (pid % 10) as u8;
            pid /= 10;
        }
    }
    tmp[11] = b'\n';
    let slice = &tmp[i..12];
    unsafe {
        libc::write(fd, slice.as_ptr().cast(), slice.len());
    }
}

#[cfg(unix)]
#[allow(function_casts_as_integer)]
fn install_pid_handler(signo: i32) -> libc::sigaction {
    let mut act: libc::sigaction = unsafe { std::mem::zeroed() };
    act.sa_sigaction = record_pid_handler as libc::sighandler_t;
    unsafe { libc::sigemptyset(&mut act.sa_mask) };
    act.sa_flags = 0;
    let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::sigaction(signo, &act, &mut old) };
    assert_eq!(rc, 0, "install recording handler for signal {signo}");
    old
}

/// Delivers `signo` to the pre-exec child (stopped via the
/// seam) and resumes it until the drive finishes. Returns
/// (error reason, handler marker contents, child pid, dir).
#[cfg(unix)]
async fn child_signal_case(signo: i32) -> (String, String, i32, PathBuf) {
    use std::os::fd::AsRawFd;

    let dir = test_dir("childsig");
    let marker = dir.join("handler-marker.txt");
    let marker_file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&marker)
        .expect("marker open");
    HANDLER_FD.store(marker_file.as_raw_fd(), Ordering::SeqCst);
    let old_handler = install_pid_handler(signo);
    let program = stub_program_for(&dir, "stub-success");
    let program_str = program.to_str().expect("utf8 path").to_string();
    let (pid_tx, pid_rx) = tokio::sync::oneshot::channel();
    let seam = SpawnSeam {
        stop_pre_exec: true,
        pid_tx: Some(pid_tx),
        ..SpawnSeam::default()
    };
    let case_limits = limits(10000, 1024);
    let mut task = tokio::spawn(async move {
        convert_html_seamed("<p>x</p>", &program_str, None, &case_limits, seam)
            .await
    });
    let child_pid = tokio::time::timeout(Duration::from_secs(5), pid_rx)
        .await
        .expect("pid watchdog")
        .expect("child pid reported");
    unsafe { libc::kill(child_pid, signo) };
    // Resume repeatedly until the drive finishes: a SIGCONT
    // sent before the child reaches SIGSTOP is a no-op, so
    // re-issue until completion (synchronized on task end,
    // never on elapsed-time guesses for the outcome).
    loop {
        unsafe { libc::kill(child_pid, libc::SIGCONT) };
        tokio::time::sleep(Duration::from_millis(25)).await;
        if task.is_finished() {
            break;
        }
    }
    let outcome = tokio::time::timeout(Duration::from_secs(10), &mut task)
        .await
        .expect("drive watchdog")
        .expect("drive task join");
    let reason = match &outcome {
        Err(e) => reason_of(e).to_string(),
        Ok(out) => {
            panic!("signaled-child conversion must not succeed: {out:?}")
        },
    };
    HANDLER_FD.store(-1, Ordering::SeqCst);
    unsafe { libc::sigaction(signo, &old_handler, std::ptr::null_mut()) };
    drop(marker_file);
    let contents = fs::read_to_string(&marker).unwrap_or_default();
    (reason, contents, child_pid, dir)
}

#[cfg(unix)]
#[tokio::test]
async fn child_sigusr1_never_runs_parent_handler() {
    let _serial = SERIAL.lock().await;
    let (reason, contents, child_pid, dir) =
        child_signal_case(libc::SIGUSR1).await;
    assert_eq!(
        reason, "pandoc_failed",
        "sanitized SIG_DFL default action classifies by signal death"
    );
    for line in contents.lines() {
        assert_ne!(
            line.trim(),
            child_pid.to_string(),
            "parent handler must never run in the child"
        );
        assert_eq!(
            line.trim(),
            std::process::id().to_string(),
            "only the test process pid may ever be recorded"
        );
    }
    assert!(
        wait_pid_exited(child_pid, Duration::from_secs(5)).await,
        "signaled child {child_pid} must be observed reaped"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(unix, target_os = "linux"))]
#[tokio::test]
async fn child_rtmin_never_runs_parent_handler() {
    let _serial = SERIAL.lock().await;
    let signo = libc::SIGRTMIN();
    let (reason, contents, child_pid, dir) = child_signal_case(signo).await;
    assert_eq!(reason, "pandoc_failed");
    for line in contents.lines() {
        assert_ne!(
            line.trim(),
            child_pid.to_string(),
            "parent handler must never run in the child (SIGRTMIN)"
        );
        assert_eq!(line.trim(), std::process::id().to_string());
    }
    assert!(
        wait_pid_exited(child_pid, Duration::from_secs(5)).await,
        "signaled child {child_pid} must be observed reaped"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// ETXTBSY experiment helper, executed only in an isolated
/// re-exec of this test binary (see the parent pin below):
/// in that process there are no concurrent forks, and the
/// stub under test is a private disposable copy — never the
/// shared checked-in inode other tests exec concurrently.
/// Held-writer arm must refuse ETXTBSY (decoded from the
/// complete errpipe frame); the closed-writer control on
/// the same copy/inputs converts.
#[cfg(all(unix, target_os = "linux"))]
#[tokio::test]
async fn held_writer_helper_inner() {
    if std::env::var_os("NB_API_HELD_WRITER_HELPER").is_none() {
        return;
    }
    let dir = test_dir("etxtbsy-helper");
    let program = dir.join("stub-success");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/convert_stub.sh");
    fs::copy(&script, &program).expect("copy stub script");
    let program_str = program.to_str().expect("utf8 path");
    let writer = fs::OpenOptions::new()
        .write(true)
        .open(&program)
        .expect("hold private copy writable");
    let err = convert_html("<p>x</p>", program_str, &limits(5000, 1024))
        .await
        .expect_err("held-writable stub must refuse exec");
    assert_eq!(reason_of(&err), "spawn_failed");
    let diag = spawn_diagnostic().expect("launch diagnostic recorded");
    assert_eq!(
        diag.0, DIAG_STAGE_FRAME,
        "failure decoded from errpipe frame"
    );
    assert_eq!(diag.1, libc::ETXTBSY, "complete frame carries ETXTBSY");
    drop(writer);
    let out = convert_html("<p>x</p>", program_str, &limits(5000, 1024))
        .await
        .expect("closed-writer control converts with same copy/inputs");
    assert_eq!(out, "ok\n");
    let _ = fs::remove_dir_all(&dir);
    println!("ETXTBSY-ARM-OK");
}

/// Controlled ETXTBSY signature, run in an isolated helper
/// process (above) so no sibling process/thread can observe
/// or inherit the held writer. Demonstrates sufficiency of
/// the mechanism, not historical attribution for any
/// specific threaded-mode failure.
#[cfg(all(unix, target_os = "linux"))]
#[tokio::test]
async fn held_writable_stub_fd_refuses_exec_then_clean_control() {
    let exe = std::env::current_exe().expect("current exe");
    let dir = test_dir("etxtbsy-parent");
    let stdout_path = dir.join("helper.stdout");
    let stderr_path = dir.join("helper.stderr");
    let run_paths = (stdout_path.clone(), stderr_path.clone());
    // Bounded helper wait with output to private files (piped
    // streams unread until exit could wedge a verbose helper
    // on a full pipe; wait_with_output after kill could wait
    // on inherited pipe writers unboundedly).
    let output = tokio::task::spawn_blocking(move || {
        let (stdout_path, stderr_path) = run_paths;
        let stdout_file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&stdout_path)?;
        let stderr_file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&stderr_path)?;
        let mut child = std::process::Command::new(exe)
            .args([
                "--exact",
                "convert::unix_tests::held_writer_helper_inner",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("NB_API_HELD_WRITER_HELPER", "1")
            .stdout(stdout_file)
            .stderr(stderr_file)
            .spawn()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut grace_deadline: Option<std::time::Instant> = None;
        let mut first_error: Option<std::io::Error> = None;
        let mut kill_failed = false;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ok::<_, std::io::Error>((
                        grace_deadline.is_some(),
                        kill_failed,
                        first_error.take(),
                        Some(status),
                    ));
                },
                Ok(None) => {
                    let now = std::time::Instant::now();
                    if grace_deadline.is_none() && now >= deadline {
                        if child.kill().is_err() {
                            kill_failed = true;
                        }
                        grace_deadline = Some(now + Duration::from_secs(5));
                    } else if let Some(grace) = grace_deadline
                        && now >= grace
                    {
                        // Grace expired with reap unconfirmed:
                        // report unknown outcome, never assert
                        // the kill succeeded.
                        return Ok((
                            true,
                            kill_failed,
                            first_error.take(),
                            None,
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                },
                Err(e) => {
                    // Preserve the first wait error and enter
                    // the same bounded cleanup instead of
                    // abandoning the child.
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                    let now = std::time::Instant::now();
                    match grace_deadline {
                        None => {
                            if child.kill().is_err() {
                                kill_failed = true;
                            }
                            grace_deadline =
                                Some(now + Duration::from_secs(5));
                        },
                        Some(grace) if now >= grace => {
                            return Ok((
                                true,
                                kill_failed,
                                first_error.take(),
                                None,
                            ));
                        },
                        Some(_) => {},
                    }
                    std::thread::sleep(Duration::from_millis(10));
                },
            }
        }
    })
    .await
    .expect("helper task")
    .expect("helper spawn io");
    let (timed_out, kill_failed, first_error, status) = output;
    let stdout = fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    if let Some(e) = first_error {
        panic!(
            "helper wait failed ({e}); kill_failed={kill_failed} \
             reaped={status:?}: {stdout} {stderr}"
        );
    }
    assert!(
        !timed_out,
        "helper exceeded deadline (kill_failed={kill_failed}, \
         reap observed={}): {stdout} {stderr}",
        status.is_some()
    );
    let status = status.expect("helper exited before deadline");
    assert!(status.success(), "helper failed: {stdout} {stderr}");
    assert!(
        stdout.contains("ETXTBSY-ARM-OK"),
        "helper must execute both arms: {stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Terminal-drain regression: a complete errno frame already
/// buffered in the pipe (written before any reactor polling)
/// must decode synchronously in `drain_launch_watch` on a
/// current-thread runtime, before the test ever yields.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn terminal_drain_decodes_buffered_frame_before_polling() {
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};

    use super::convert_unix::set_nonblocking;

    let (read_end, write_end) = create_pipe_pair().expect("errpipe pair");
    set_nonblocking(read_end.as_raw_fd()).expect("nonblocking read end");
    let ep = tokio::io::unix::AsyncFd::new(unsafe {
        std::fs::File::from_raw_fd(read_end.into_raw_fd())
    })
    .expect("register errpipe");
    let frame = libc::ENOENT.to_ne_bytes();
    let written = unsafe {
        libc::write(write_end.as_raw_fd(), frame.as_ptr().cast(), frame.len())
    };
    assert_eq!(written, 4, "frame write must be complete");
    // No await between write and drain: readiness was never
    // polled, so this exercises the raw terminal path only.
    let mut watch = LaunchWatch::new();
    let present = drain_launch_watch(&mut watch, &Some(ep));
    assert!(present, "buffered frame must be present");
    assert_eq!(watch.frame_errno(), Some(libc::ENOENT));
}
