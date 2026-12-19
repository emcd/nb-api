//! Guarded, sandboxed HTML-to-Markdown conversion for URL
//! import (`import_url` with `convert: true`): bounded `pandoc`
//! exec over stdin/stdout under the `add-url-import-convert`
//! specification, launched directly (no shell) under the
//! `add-direct-converter-launch` specification.
//!
//! The converter runs with fixed argv (including `--sandbox`),
//! so fetched HTML cannot make it retrieve additional file or
//! network content. On Unix the resolved converter path is
//! executed with `fork` + `dup2` + `execve` — never through a
//! platform spawner, whose ENOEXEC handling can dispatch a
//! shell — and exec failure is reported over a CLOEXEC error
//! pipe consumed concurrently by the drive. The drive is
//! concurrent (stdin write, stdout drain, exit wait, launch
//! watch) under one deadline, stderr is nulled, and cleanup
//! distinguishes termination requested, exit observed, and
//! reaped — post-kill reap waits are bounded by a grace period,
//! and cleanup failure never masks the primary failure category.
//! The converter executable itself is trusted host software;
//! sandboxing confines what fetched content can make it do.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(not(unix))]
use std::process::Stdio;

#[cfg(unix)]
#[path = "convert_reaper.rs"]
mod convert_reaper;
#[cfg(unix)]
#[path = "convert_unix.rs"]
mod convert_unix;
#[cfg(unix)]
use convert_reaper::{RawExit, UnixHandle};
#[cfg(unix)]
use convert_unix::{SCAN_BOUND, spawn_unix};

#[cfg(not(unix))]
use tokio::process::Command;

use crate::error::NbError;
#[cfg(not(unix))]
use crate::git_env::scrub_git_env;

/// Production converter program, resolved on `PATH`.
pub(super) const CONVERT_PROGRAM: &str = "pandoc";

/// Fixed converter argv: sandbox mode first, then the format
/// selection mirroring `nb`'s download conversion. No shell
/// and no caller-supplied arguments ever reach this list.
const CONVERT_ARGS: &[&str] = &[
    "--sandbox",
    "--from",
    "html",
    "--to",
    "markdown",
    "--wrap=preserve",
];

const CAT_PANDOC_MISSING: &str = "pandoc_missing";
const CAT_SPAWN_FAILED: &str = "spawn_failed";
const CAT_PANDOC_FAILED: &str = "pandoc_failed";
const CAT_PIPE_FAILED: &str = "pipe_failed";
const CAT_TIMEOUT: &str = "timeout";
const CAT_INVALID_UTF8: &str = "invalid_utf8";
const CAT_OUTPUT_TOO_LARGE: &str = "output_too_large";

/// Injectable conversion bounds (crate-internal test seam,
/// mirroring `FetchLimits`).
#[derive(Clone, Copy)]
pub(super) struct ConvertLimits {
    /// Overall deadline across spawn, stdin write, stdout
    /// drain, and exit wait.
    pub(super) timeout: Duration,
    /// Maximum converted stdout bytes (exact cap admits).
    pub(super) max_output: usize,
    /// Bounded reap grace after a termination request; total
    /// call latency is at most deadline plus this grace on
    /// cleanup paths.
    pub(super) reap_grace: Duration,
}

impl Default for ConvertLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            max_output: 10 * 1024 * 1024,
            reap_grace: Duration::from_secs(5),
        }
    }
}

fn convert_failed(reason: &str) -> NbError {
    NbError::ConvertFailed {
        reason: reason.to_string(),
    }
}

/// Whether `path` is a regular file the current user can
/// execute (any execute bit on Unix; existence as a regular
/// file elsewhere).
fn is_executable_file(path: &Path) -> bool {
    let Ok(md) = std::fs::metadata(path) else {
        return false;
    };
    if !md.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        md.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Resolves a bare converter name on `path_var` (default: the
/// process `PATH` environment) to a concrete executable path,
/// mirroring platform `PATH` search order without ever
/// delegating the search to the process spawner: launching a
/// bare name lets the platform lookup fall back to a shell for
/// shebang-less executable files (observed with glibc
/// `execvp`), which would execute a malformed installation as
/// shell script instead of refusing it. On Unix the resolved
/// absolute path is then executed directly with `execve`,
/// which has no shell fallback on any errors (a malformed,
/// wrong-platform, or unlaunchable file fails the launch typed
/// `spawn_failed` with no shell involvement, on macOS and
/// old-glibc Linux included); on Windows it is launched at the
/// resolved `.EXE` path. Returns `None` only when no executable
/// candidate exists on the search path, which is the sole
/// `pandoc_missing` condition.
///
/// Policies, pinned by tests: an unset `PATH` (and no injected
/// value) resolves nothing. Every accepted candidate is
/// returned as an absolute path — empty `PATH` components and
/// relative entries resolve against the current directory and
/// are absolutized, so a relative or empty component can never
/// reintroduce bare-name launch. On Windows the only candidate
/// forms are `.EXE` (the name itself when already
/// `.exe`-suffixed): `.BAT`/`.CMD` candidates are deliberately
/// excluded because the platform spawner dispatches batch
/// files through `cmd.exe` even on direct-path launch, which
/// would break the no-shell guarantee.
///
/// A file replaced between resolution and launch by a different
/// *valid* executable still executes as that program: the
/// resolved `PATH` entry is trusted host software. The
/// no-shell guarantee covers unlaunchable replacements, which
/// refuse typed without executing.
pub(super) fn resolve_on_path(
    name: &str,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    let path_var = match path_var {
        Some(v) => v.to_os_string(),
        None => std::env::var_os("PATH")?,
    };
    let candidates: Vec<String> = {
        #[cfg(windows)]
        {
            if name.to_ascii_lowercase().ends_with(".exe") {
                vec![name.to_string()]
            } else {
                vec![format!("{name}.EXE")]
            }
        }
        #[cfg(not(windows))]
        {
            vec![name.to_string()]
        }
    };
    for dir in std::env::split_paths(&path_var) {
        for candidate in &candidates {
            let path = dir.join(candidate);
            if is_executable_file(&path)
                && let Ok(abs) = std::path::absolute(&path)
            {
                return Some(abs);
            }
        }
    }
    None
}

/// Whether `program` names a path directly (contains a path
/// separator) rather than a bare name to resolve on `PATH`.
/// Explicit-path launches (the crate-internal test seam)
/// skip resolution and its missing-program classification:
/// any launch failure is `spawn_failed`.
fn has_path_separator(program: &str) -> bool {
    program.contains('/') || program.contains('\\')
}

/// Test-seam controls for the Unix spawn path (production:
/// all defaults). `withhold_errpipe_eof` retains a dup of the
/// errpipe write end in the parent across the drive,
/// simulating a leaked writer; `retain_stdin_writer` retains a
/// dup of the converter stdin write end past the drive's own
/// close; `stop_pre_exec` stops the child with SIGSTOP as its
/// first pre-exec step; `pid_tx` reports the child pid to the
/// test right after fork.
#[derive(Default)]
#[allow(dead_code)]
pub(super) struct SpawnSeam {
    pub(super) withhold_errpipe_eof: bool,
    pub(super) retain_stdin_writer: bool,
    pub(super) stop_pre_exec: bool,
    pub(super) pid_tx: Option<tokio::sync::oneshot::Sender<i32>>,
}

/// Classified wait outcome shared by both launch paths:
/// `Success` (exit 0), `Failure` (nonzero exit or signal
/// death), `Gone` (wait failure / foreign reap — maps to
/// `pipe_failed` when no primary category applies).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitOutcome {
    Success,
    Failure,
    Gone,
}

#[cfg(unix)]
fn outcome_of(raw: RawExit) -> WaitOutcome {
    match raw {
        RawExit::Exited(0) => WaitOutcome::Success,
        RawExit::Exited(_) | RawExit::Signaled(_) => WaitOutcome::Failure,
        RawExit::Gone => WaitOutcome::Gone,
    }
}

/// Converter child abstraction: the direct-launch Unix handle
/// or, off Unix (Windows), the platform child with today's
/// construction preserved. The bounded drive is written once
/// against this type.
enum ConvertChild {
    #[cfg(unix)]
    Unix(UnixHandle),
    #[cfg(not(unix))]
    Platform(tokio::process::Child),
}

impl ConvertChild {
    async fn wait(&mut self) -> WaitOutcome {
        #[cfg(unix)]
        match self {
            ConvertChild::Unix(handle) => {
                if let Some(cached) = handle.cached {
                    return outcome_of(cached);
                }
                match handle.exit_rx.as_mut() {
                    Some(rx) => match rx.await {
                        Ok(raw) => {
                            handle.cached = Some(raw);
                            handle.exit_rx = None;
                            outcome_of(raw)
                        },
                        Err(_) => {
                            handle.cached = Some(RawExit::Gone);
                            handle.exit_rx = None;
                            WaitOutcome::Gone
                        },
                    },
                    None => WaitOutcome::Gone,
                }
            },
        }
        #[cfg(not(unix))]
        match self {
            ConvertChild::Platform(child) => match child.wait().await {
                Ok(status) if status.success() => WaitOutcome::Success,
                Ok(_) => WaitOutcome::Failure,
                Err(_) => WaitOutcome::Gone,
            },
        }
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        match self {
            ConvertChild::Unix(handle) => handle.kill(),
        }
        #[cfg(not(unix))]
        match self {
            ConvertChild::Platform(child) => {
                let _ = child.start_kill();
            },
        }
    }

    #[cfg(all(unix, test))]
    fn completion(&self) -> bool {
        match self {
            ConvertChild::Unix(handle) => handle.completion(),
        }
    }

    #[cfg(all(unix, test))]
    fn kill_requests(&self) -> usize {
        match self {
            ConvertChild::Unix(handle) => handle.kill_requests(),
        }
    }

    /// Takes the errpipe readiness registration out of the
    /// handle for the drive loop (Unix only; `None` off Unix).
    fn take_errpipe(&mut self) -> Option<ErrPipe> {
        #[cfg(unix)]
        match self {
            ConvertChild::Unix(handle) => handle.errpipe.take(),
        }
        #[cfg(not(unix))]
        {
            let _ = self;
            None
        }
    }
}

/// Requests termination of the child and performs a bounded
/// reap wait. The kill result is deliberately not propagated:
/// an already-exited child is the normal race here, and the
/// subsequent wait observes and reaps it. When the grace
/// expires or the wait errors, cleanup is unverified: the
/// child remains unreaped for runtime/OS orphan handling,
/// callers must not report a verified reap on this path, and
/// the primary failure category is returned unchanged —
/// unverified cleanup is never observable in the error value
/// and never masks the category that brought the caller here.
async fn terminate_bounded(child: &mut ConvertChild, grace: Duration) {
    child.kill();
    let _ = tokio::time::timeout(grace, child.wait()).await;
}

/// Spawn-failure stage codes for test-only diagnostics
/// (which launch stage produced a `spawn_failed`, with the
/// raw errno; production errors stay sanitized).
#[cfg(unix)]
pub(super) const DIAG_STAGE_PREP: u8 = 0;
#[cfg(unix)]
pub(super) const DIAG_STAGE_FORK: u8 = 1;
#[cfg(test)]
pub(super) const DIAG_STAGE_FRAME: u8 = 2;
#[cfg(unix)]
pub(super) const DIAG_STAGE_REAPER: u8 = 3;
#[cfg(unix)]
pub(super) const DIAG_STAGE_WRAP: u8 = 4;

#[cfg(test)]
static LAST_SPAWN_DIAGNOSTIC: std::sync::Mutex<Option<(u8, i32)>> =
    std::sync::Mutex::new(None);

/// Records the most recent spawn-failure stage/errno for
/// test diagnostics. No-op outside tests.
#[cfg(any(unix, test))]
pub(super) fn record_spawn_diagnostic(stage: u8, errno: i32) {
    #[cfg(test)]
    if let Ok(mut slot) = LAST_SPAWN_DIAGNOSTIC.lock() {
        *slot = Some((stage, errno));
    }
    #[cfg(not(test))]
    {
        let _ = (stage, errno);
    }
}

#[cfg(all(test, unix))]
pub(super) fn spawn_diagnostic() -> Option<(u8, i32)> {
    LAST_SPAWN_DIAGNOSTIC
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .to_owned()
}

/// Chooses the terminal category: a present launch frame
/// (complete or partial) overrides the primary category with
/// `spawn_failed`; otherwise the primary stands.
fn classify_launch(
    frame: bool,
    watch: &LaunchWatch,
    primary: &'static str,
) -> &'static str {
    #[cfg(not(test))]
    let _ = watch;
    #[cfg(test)]
    if frame {
        record_spawn_diagnostic(
            DIAG_STAGE_FRAME,
            watch.frame_errno().unwrap_or(-1),
        );
    }
    if frame { CAT_SPAWN_FAILED } else { primary }
}

/// Pure launch-watch state machine for the errpipe protocol:
/// a single 4-byte errno frame (accumulated across reads; no
/// transport atomicity assumed), EOF, or a protocol error.
/// `Failed` (complete frame, partial frame at terminal, or
/// protocol error) latches `spawn_failed`; EOF with no frame
/// confirms exec; clean terminal drain classifies by exit.
pub(super) struct LaunchWatch {
    #[allow(dead_code)]
    frame: [u8; 4],
    frame_len: usize,
    eof: bool,
    proto_error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LaunchVerdict {
    Pending,
    Confirmed,
    Failed,
}

impl LaunchWatch {
    fn new() -> Self {
        Self {
            frame: [0u8; 4],
            frame_len: 0,
            eof: false,
            proto_error: false,
        }
    }

    #[cfg(any(unix, test))]
    fn feed(&mut self, chunk: &[u8]) {
        let want = 4usize.saturating_sub(self.frame_len);
        let take = want.min(chunk.len());
        self.frame[self.frame_len..self.frame_len + take]
            .copy_from_slice(&chunk[..take]);
        self.frame_len += take;
    }

    /// Decodes the errno from a *complete* frame only;
    /// partial frames and protocol errors yield `None`
    /// (test diagnostics; production consumes presence only).
    #[cfg(test)]
    fn frame_errno(&self) -> Option<i32> {
        if self.frame_len >= 4 && !self.proto_error {
            Some(i32::from_ne_bytes(self.frame))
        } else {
            None
        }
    }

    #[cfg(any(unix, test))]
    fn feed_eof(&mut self) {
        self.eof = true;
    }

    fn feed_error(&mut self) {
        self.proto_error = true;
    }

    #[cfg(any(unix, test))]
    fn frame_len(&self) -> usize {
        self.frame_len
    }

    fn verdict(&self) -> LaunchVerdict {
        if self.proto_error || self.frame_len >= 4 {
            LaunchVerdict::Failed
        } else if self.eof {
            LaunchVerdict::Confirmed
        } else {
            LaunchVerdict::Pending
        }
    }

    fn is_pending(&self) -> bool {
        self.verdict() == LaunchVerdict::Pending
    }

    /// Terminal-drain classification input: any frame bytes
    /// (complete or partial) or a protocol error mean exec
    /// never succeeded.
    #[cfg(any(unix, test))]
    fn frame_present(&self) -> bool {
        self.proto_error || self.frame_len > 0
    }
}

/// Errpipe readiness registration type (unit off Unix).
#[cfg(unix)]
type ErrPipe = tokio::io::unix::AsyncFd<std::fs::File>;
#[cfg(not(unix))]
type ErrPipe = ();

/// Errpipe readiness guard (Unix); unit off Unix.
#[cfg(unix)]
type ErrGuard<'a> = tokio::io::unix::AsyncFdReadyGuard<'a, std::fs::File>;
#[cfg(not(unix))]
type ErrGuard<'a> = ();

/// Waits until the errpipe is readable, retaining the guard
/// so the branch arm can drain through it (a WouldBlock from
/// the guard-scoped drain clears readiness instead of
/// leaving stale readiness to spin on). Off Unix the watch
/// can never become ready and this stays pending.
async fn wait_errpipe_guard<'a>(
    errpipe: &'a Option<ErrPipe>,
) -> Option<std::io::Result<ErrGuard<'a>>> {
    #[cfg(unix)]
    match errpipe.as_ref() {
        Some(ep) => Some(ep.readable().await),
        None => std::future::pending().await,
    }
    #[cfg(not(unix))]
    {
        let _ = errpipe;
        std::future::pending().await
    }
}

/// Drains available errpipe bytes through a readiness guard
/// (branch-arm path). Guard-scoped `try_io` clears readiness
/// on WouldBlock, so a false-positive wake cannot spin.
#[cfg(unix)]
fn drain_errpipe_guard(watch: &mut LaunchWatch, guard: &mut ErrGuard<'_>) {
    let mut eintr_retries = 0u32;
    loop {
        if watch.frame_len() >= 4 || watch.eof {
            break;
        }
        let want = 4 - watch.frame_len();
        let mut buf = [0u8; 4];
        let result = guard.try_io(|inner| {
            let n = unsafe {
                libc::read(
                    inner.get_ref().as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    want,
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        });
        match result {
            Ok(Ok(0)) => {
                watch.feed_eof();
                break;
            },
            Ok(Ok(n)) => {
                eintr_retries = 0;
                watch.feed(&buf[..n]);
            },
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::Interrupted => {
                eintr_retries += 1;
                if eintr_retries > 32 {
                    break;
                }
            },
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                break;
            },
            Ok(Err(_)) => {
                watch.feed_error();
                break;
            },
            Err(_) => break,
        }
    }
}

#[cfg(not(unix))]
fn drain_errpipe_guard(_watch: &mut LaunchWatch, _guard: &mut ErrGuard<'_>) {}

/// Result of a successful spawn: the child handle plus the
/// boxed stdin/stdout drive ends and, on Unix, the errpipe
/// readiness registration (taken from the handle by the
/// drive via `take_errpipe`).
struct Spawned {
    child: ConvertChild,
    stdin: Box<dyn tokio::io::AsyncWrite + Send + Unpin>,
    stdout: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
}

// ---------------------------------------------------------------------------
// Unix direct launch
// ---------------------------------------------------------------------------

/// Non-Unix spawn (Windows): today's platform construction
/// verbatim — resolved `.EXE` path, fixed argv, piped
/// stdin/stdout, nulled stderr, `kill_on_drop`, scrubbed env.
#[cfg(not(unix))]
fn spawn_platform(resolved: &Path) -> Result<Spawned, NbError> {
    let mut cmd = Command::new(resolved);
    cmd.args(CONVERT_ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    scrub_git_env(&mut cmd);
    let mut child =
        cmd.spawn().map_err(|_| convert_failed(CAT_SPAWN_FAILED))?;
    let stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");
    Ok(Spawned {
        child: ConvertChild::Platform(child),
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
    })
}

/// Spawn dispatch: direct execve launch on Unix, platform
/// spawner elsewhere.
fn spawn_convert(
    resolved: &Path,
    limits: &ConvertLimits,
    seam: SpawnSeam,
) -> Result<Spawned, NbError> {
    #[cfg(unix)]
    {
        spawn_unix(resolved, limits, seam)
    }
    #[cfg(not(unix))]
    {
        let _ = (limits, seam);
        spawn_platform(resolved)
    }
}

/// Converts admitted HTML text to Markdown by executing the
/// converter program (production: `pandoc` resolved on
/// `PATH`) with the fixed sandboxed argv, feeding `input` on
/// stdin and returning stdout as UTF-8 text. Every failure
/// maps to a sanitized `ConvertFailed` category; no raw OS
/// error, stderr, or exit text surfaces.
#[cfg(test)]
pub(super) async fn convert_html(
    input: &str,
    program: &str,
    limits: &ConvertLimits,
) -> Result<String, NbError> {
    convert_html_on_path(input, program, None, limits).await
}

/// [`convert_html`] with an injectable `PATH` value for bare
/// program names. Bare names are resolved by
/// [`resolve_on_path`] before launch (no spawner shell
/// fallback; no candidate is the sole `pandoc_missing`
/// condition, and any launch failure after resolution —
/// including a missing interpreter on an installed executable
/// file — is `spawn_failed`). Programs containing a path
/// separator launch directly at that path.
pub(super) async fn convert_html_on_path(
    input: &str,
    program: &str,
    path_var: Option<&OsStr>,
    limits: &ConvertLimits,
) -> Result<String, NbError> {
    convert_html_seamed(input, program, path_var, limits, SpawnSeam::default())
        .await
}

/// [`convert_html_on_path`] with test-seam spawn controls.
pub(super) async fn convert_html_seamed(
    input: &str,
    program: &str,
    path_var: Option<&OsStr>,
    limits: &ConvertLimits,
    seam: SpawnSeam,
) -> Result<String, NbError> {
    convert_html_inner(input, program, path_var, limits, seam).await
}

async fn convert_html_inner(
    input: &str,
    program: &str,
    path_var: Option<&OsStr>,
    limits: &ConvertLimits,
    seam: SpawnSeam,
) -> Result<String, NbError> {
    let resolved: PathBuf = if has_path_separator(program) {
        PathBuf::from(program)
    } else {
        resolve_on_path(program, path_var)
            .ok_or_else(|| convert_failed(CAT_PANDOC_MISSING))?
    };
    // Unqualified Unix targets (no source-backed signal
    // bound) fail closed before any descriptor creation or
    // fork; resolution already ran, so a missing converter
    // still reports pandoc_missing above.
    #[cfg(unix)]
    if SCAN_BOUND.is_none() {
        return Err(convert_failed(CAT_SPAWN_FAILED));
    }
    let spawned = spawn_convert(&resolved, limits, seam)?;
    let Spawned {
        mut child,
        stdin,
        stdout,
    } = spawned;
    let mut errpipe = child.take_errpipe();
    let mut watch = LaunchWatch::new();

    let drive = convert_drive(
        input,
        &mut child,
        stdin,
        stdout,
        &mut errpipe,
        &mut watch,
        limits,
    );
    drive.await
}

/// Reads available errpipe bytes into the watch without
/// blocking; returns true when a frame (complete or partial)
/// or a protocol error is present afterwards.
#[cfg(unix)]
fn drain_launch_watch(
    watch: &mut LaunchWatch,
    errpipe: &Option<ErrPipe>,
) -> bool {
    if let Some(ep) = errpipe {
        let mut eintr_retries = 0u32;
        loop {
            if watch.frame_len() >= 4 || watch.eof {
                break;
            }
            let want = 4 - watch.frame_len();
            let mut buf = [0u8; 4];
            // Raw read on the O_NONBLOCK errpipe fd: bypasses
            // mio readiness state. `AsyncFd::try_io` can skip
            // the syscall and report WouldBlock when readiness
            // has not been registered yet (e.g. exit observed
            // before the reactor polls) despite bytes being
            // buffered — the raw read is the authority for
            // terminal classification. EINTR retries are
            // bounded; terminal drains have no next attempt.
            let result = {
                let n = unsafe {
                    libc::read(
                        ep.get_ref().as_raw_fd(),
                        buf.as_mut_ptr().cast(),
                        want,
                    )
                };
                if n < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(n as usize)
                }
            };
            match result {
                Ok(0) => {
                    watch.feed_eof();
                    break;
                },
                Ok(n) => {
                    eintr_retries = 0;
                    watch.feed(&buf[..n]);
                },
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                    eintr_retries += 1;
                    if eintr_retries > 32 {
                        // Exhaustion is a drain error, not a
                        // clean no-frame observation: no
                        // successful read ever happened.
                        watch.feed_error();
                        break;
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    break;
                },
                Err(_) => {
                    watch.feed_error();
                    break;
                },
            }
        }
    }
    watch.frame_present()
}

#[cfg(not(unix))]
fn drain_launch_watch(
    _watch: &mut LaunchWatch,
    _errpipe: &Option<ErrPipe>,
) -> bool {
    false
}

/// The concurrent bounded drive: stdin write, stdout drain,
/// exit wait, and launch watch under one deadline. The
/// writer future is pinned and owned by this drive — never a
/// detached task: dropping the drive drops the writer and its
/// stdin handle with it, so a blocked write cannot outlive
/// caller cancellation (dropping the child handle requests
/// termination via its drop guard).
async fn convert_drive(
    input: &str,
    child: &mut ConvertChild,
    mut stdin: Box<dyn tokio::io::AsyncWrite + Send + Unpin>,
    mut stdout: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
    errpipe: &mut Option<ErrPipe>,
    watch: &mut LaunchWatch,
    limits: &ConvertLimits,
) -> Result<String, NbError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let owned_input = input.to_string();
    let mut writer = Box::pin(async move {
        let result = async {
            stdin.write_all(owned_input.as_bytes()).await?;
            stdin.flush().await?;
            Ok::<(), std::io::Error>(())
        }
        .await;
        drop(stdin);
        result
    });

    let deadline = tokio::time::Instant::now() + limits.timeout;
    let mut out: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    let mut stdout_done = false;
    let mut exit_ok = false;
    let mut writer_done = false;

    loop {
        // Deterministic expiry before admission: when a
        // completion branch and the timer are both ready, the
        // deadline wins — a conversion finishing at or after
        // the deadline never admits as success. The terminal
        // drain arbitrates launch failure vs timeout.
        if tokio::time::Instant::now() >= deadline {
            let frame = drain_launch_watch(watch, errpipe);
            if !exit_ok {
                terminate_bounded(child, limits.reap_grace).await;
            }
            return Err(convert_failed(classify_launch(
                frame,
                watch,
                CAT_TIMEOUT,
            )));
        }
        // A complete errno frame latches spawn failure even
        // if the exit branch would classify the death.
        if watch.verdict() == LaunchVerdict::Failed {
            #[cfg(test)]
            record_spawn_diagnostic(
                DIAG_STAGE_FRAME,
                watch.frame_errno().unwrap_or(-1),
            );
            if !exit_ok {
                terminate_bounded(child, limits.reap_grace).await;
            }
            return Err(convert_failed(CAT_SPAWN_FAILED));
        }
        if exit_ok && stdout_done {
            break;
        }
        tokio::select! {
            result = &mut writer, if !writer_done => {
                writer_done = true;
                match result {
                    Ok(()) => {},
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::BrokenPipe => {
                        // The child closed stdin early; its
                        // exit outcome (wait branch, bounded
                        // by the same deadline) arbitrates.
                    },
                    Err(_) => {
                        if !exit_ok {
                            let frame = drain_launch_watch(watch, errpipe);
                            terminate_bounded(child, limits.reap_grace).await;
                            return Err(convert_failed(classify_launch(frame, watch, CAT_PIPE_FAILED)));
                        }
                    },
                }
            },
            read = stdout.read(&mut buf), if !stdout_done => {
                match read {
                    Ok(0) => {
                        stdout_done = true;
                    },
                    Ok(n) => {
                        if out.len() + n > limits.max_output {
                            let frame = drain_launch_watch(watch, errpipe);
                            if !exit_ok {
                                terminate_bounded(child, limits.reap_grace).await;
                            }
                            return Err(convert_failed(classify_launch(frame, watch, CAT_OUTPUT_TOO_LARGE)));
                        }
                        out.extend_from_slice(&buf[..n]);
                    },
                    Err(_) => {
                        let frame = drain_launch_watch(watch, errpipe);
                        if !exit_ok {
                            terminate_bounded(child, limits.reap_grace).await;
                        }
                        return Err(convert_failed(classify_launch(frame, watch, CAT_PIPE_FAILED)));
                    },
                }
            },
            status = child.wait(), if !exit_ok => {
                match status {
                    WaitOutcome::Success => {
                        // Exit observed (and reaped by the
                        // completed wait); keep draining
                        // stdout to EOF for the content.
                        exit_ok = true;
                    },
                    WaitOutcome::Failure => {
                        let frame = drain_launch_watch(watch, errpipe);
                        return Err(convert_failed(classify_launch(frame, watch, CAT_PANDOC_FAILED)));
                    },
                    WaitOutcome::Gone => {
                        let frame = drain_launch_watch(watch, errpipe);
                        if !exit_ok {
                            terminate_bounded(child, limits.reap_grace).await;
                        }
                        return Err(convert_failed(classify_launch(frame, watch, CAT_PIPE_FAILED)));
                    },
                }
            },
            ready = wait_errpipe_guard(errpipe), if watch.is_pending() && errpipe.is_some() => {
                match ready {
                    Some(Ok(mut guard)) => {
                        drain_errpipe_guard(watch, &mut guard);
                    },
                    Some(Err(e))
                        if e.kind() == std::io::ErrorKind::Interrupted => {},
                    Some(Err(_)) => watch.feed_error(),
                    None => {},
                }
            },
            _ = tokio::time::sleep_until(deadline) => {
                let frame = drain_launch_watch(watch, errpipe);
                if !exit_ok {
                    terminate_bounded(child, limits.reap_grace).await;
                }
                return Err(convert_failed(classify_launch(frame, watch, CAT_TIMEOUT)));
            },
        }
    }

    // Success is never admitted over a launch frame (a failed
    // exec exits nonzero, so this is defense in depth).
    if drain_launch_watch(watch, errpipe) {
        #[cfg(test)]
        record_spawn_diagnostic(
            DIAG_STAGE_FRAME,
            watch.frame_errno().unwrap_or(-1),
        );
        return Err(convert_failed(CAT_SPAWN_FAILED));
    }
    String::from_utf8(out).map_err(|_| convert_failed(CAT_INVALID_UTF8))
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "convert_import_tests.rs"]
mod import_tests;

#[cfg(all(test, unix))]
#[path = "convert_unix_tests.rs"]
mod unix_tests;
