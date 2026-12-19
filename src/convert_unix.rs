//! Direct Unix converter launch: pre-fork preparation
//! (atomic-CLOEXEC descriptor creation per target branch,
//! staging, signal masking), the async-signal-safe child
//! sequence ending in `execve`, and the parent spawn step
//! that hands the pid to the single-owner reaper.

use super::convert_reaper::{UnixHandle, kill_and_reap_raw, spawn_reaper};
use super::{
    CAT_SPAWN_FAILED, CONVERT_ARGS, ConvertChild, ConvertLimits, SpawnSeam,
    Spawned, convert_failed,
};
use crate::error::NbError;
use crate::git_env::scrubbed_parent_env;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Highest exclusive signal number to sanitize, per target —
/// one past the highest signal in the target's actual
/// application `sigaction` range, from signal-header constants
/// (never `NSIG` alone, never the RT subrange alone, never
/// runtime APIs such as glibc `SIGRTMAX()`). `None` marks an
/// unqualified target: no source-backed bound (and, on Android
/// ILP32, no mask coverage either — 32-bit `sigset_t` cannot
/// block upper handlers), so spawn fails closed before fork.
/// Qualification requires both mask and scan coverage.
#[cfg(all(unix, target_os = "android", not(target_pointer_width = "64")))]
pub(super) const SCAN_BOUND: Option<u32> = None;
#[cfg(all(
    unix,
    any(target_os = "linux", target_os = "android"),
    not(all(target_os = "android", not(target_pointer_width = "64"))),
    any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6"
    )
))]
pub(super) const SCAN_BOUND: Option<u32> = Some(129);
#[cfg(all(
    unix,
    any(target_os = "linux", target_os = "android"),
    not(all(target_os = "android", not(target_pointer_width = "64"))),
    not(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6"
    ))
))]
pub(super) const SCAN_BOUND: Option<u32> = Some(65);
#[cfg(all(unix, any(target_os = "freebsd", target_os = "netbsd")))]
pub(super) const SCAN_BOUND: Option<u32> = Some(129);
#[cfg(all(unix, target_os = "openbsd"))]
pub(super) const SCAN_BOUND: Option<u32> = Some(33);
#[cfg(all(unix, target_os = "macos"))]
pub(super) const SCAN_BOUND: Option<u32> = Some(32);
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "macos"
    ))
))]
pub(super) const SCAN_BOUND: Option<u32> = None;

// Coverage assertions encoding the table above (FreeBSD
// `_SIG_MAXSIG` = 128 demands an exclusive bound of at least
// 129; MIPS `_NSIG` = 128 likewise; OpenBSD admits slots
// < 33 including SIGTHR = 32).
#[cfg(all(unix, any(target_os = "freebsd", target_os = "netbsd")))]
const _: () = assert!(matches!(SCAN_BOUND, Some(129)));
#[cfg(all(unix, target_os = "openbsd"))]
const _: () = assert!(matches!(SCAN_BOUND, Some(33)));
#[cfg(all(
    unix,
    target_os = "linux",
    any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "mips32r6",
        target_arch = "mips64r6"
    )
))]
const _: () = assert!(matches!(SCAN_BOUND, Some(129)));
#[cfg(all(unix, target_os = "android", not(target_pointer_width = "64")))]
const _: () = assert!(SCAN_BOUND.is_none());

/// Spawn serialization lock for the non-atomic creation
/// branch (macOS and other Unix without atomic CLOEXEC
/// creation): held from first fd creation through the
/// parent's return from `fork()`, serializing overlapping
/// library conversion spawns against each other. Host
/// launches outside this lock remain under host contract H2.
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))
))]
static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))
))]
fn acquire_spawn_lock() -> std::sync::MutexGuard<'static, ()> {
    SPAWN_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Creates one pipe/socket pair with CLOEXEC on both ends,
/// atomically where the platform offers it (compile-time
/// per-target branches; no runtime probing is claimed to
/// close an inheritance window):
/// `pipe2(O_CLOEXEC)` on Linux/Android, `socketpair` with
/// `SOCK_CLOEXEC` on BSDs whose pinned libc exposes it
/// (FreeBSD/NetBSD/OpenBSD), otherwise `pipe` + immediate
/// `fcntl(FD_CLOEXEC)` under the spawn lock (macOS branch).
#[cfg(unix)]
pub(super) fn create_pipe_pair() -> std::io::Result<(OwnedFd, OwnedFd)> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut fds = [0 as RawFd; 2];
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe {
            (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
        })
    }
    #[cfg(any(
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    {
        let mut fds = [0 as RawFd; 2];
        let rc = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe {
            (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
        })
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    {
        let mut fds = [0 as RawFd; 2];
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        for fd in fds {
            if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
            {
                let err = std::io::Error::last_os_error();
                for fd in fds {
                    unsafe { libc::close(fd) };
                }
                return Err(err);
            }
        }
        Ok(unsafe {
            (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
        })
    }
}

#[cfg(unix)]
pub(super) fn set_nonblocking(fd: RawFd) -> std::io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Raw-fd registry with close-on-drop until disarmed; the
/// preparation error paths close everything through it.
#[cfg(unix)]
struct FdGuard {
    fds: Vec<RawFd>,
    armed: bool,
}

#[cfg(unix)]
impl FdGuard {
    fn new() -> Self {
        Self {
            fds: Vec::new(),
            armed: true,
        }
    }

    fn track(&mut self, fd: RawFd) {
        self.fds.push(fd);
    }

    /// Replaces `old` with `new` in the registry (staging).
    fn replace(&mut self, old: RawFd, new: RawFd) {
        if let Some(slot) = self.fds.iter_mut().find(|f| **f == old) {
            *slot = new;
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(unix)]
impl Drop for FdGuard {
    fn drop(&mut self) {
        if self.armed {
            for fd in self.fds.drain(..) {
                unsafe { libc::close(fd) };
            }
        }
    }
}

/// Everything the child sequence needs, prepared pre-fork.
/// `fds` order: [stdin_r, stdin_w, stdout_r, stdout_w, err_r,
/// err_w, kill_r, kill_w, null_fd]. Until `disarmed`, Drop
/// closes every fd (parent-side preparation failure cleanup);
/// the child never runs Drop (exec / `_exit` only).
#[cfg(unix)]
pub(super) struct PreparedSpawn {
    _argv: Vec<std::ffi::CString>,
    argv_ptrs: Vec<*const libc::c_char>,
    _envp: Vec<std::ffi::CString>,
    envp_ptrs: Vec<*const libc::c_char>,
    exe_ptr: *const libc::c_char,
    pub(super) fds: [RawFd; 9],
    disarmed: bool,
    #[cfg(all(
        unix,
        not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))
    ))]
    _spawn_guard: Option<std::sync::MutexGuard<'static, ()>>,
}

#[cfg(unix)]
impl Drop for PreparedSpawn {
    fn drop(&mut self) {
        if !self.disarmed {
            for fd in self.fds {
                unsafe { libc::close(fd) };
            }
        }
    }
}

#[cfg(unix)]
fn dup_cloexec_at_least(fd: RawFd, min: RawFd) -> std::io::Result<RawFd> {
    let got = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, min) };
    if got < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(got)
    }
}

/// Parent-side pre-fork preparation. Caller has already run
/// resolution and the unqualified-target check.
#[cfg(unix)]
pub(super) fn prepare_spawn(
    resolved: &Path,
) -> Result<PreparedSpawn, NbError> {
    use std::os::unix::ffi::OsStrExt;

    let spawn_failed = || {
        super::record_spawn_diagnostic(super::DIAG_STAGE_PREP, child_errno());
        convert_failed(CAT_SPAWN_FAILED)
    };

    // argv: resolved path as argv[0] (parity with
    // `Command::new(resolved)`), then the fixed list.
    let mut argv: Vec<std::ffi::CString> =
        Vec::with_capacity(CONVERT_ARGS.len() + 1);
    argv.push(
        std::ffi::CString::new(resolved.as_os_str().as_bytes())
            .map_err(|_| spawn_failed())?,
    );
    for arg in CONVERT_ARGS {
        argv.push(std::ffi::CString::new(*arg).map_err(|_| spawn_failed())?);
    }
    let mut argv_ptrs: Vec<*const libc::c_char> =
        argv.iter().map(|s| s.as_ptr()).collect();
    argv_ptrs.push(std::ptr::null());
    let exe_ptr = argv[0].as_ptr();

    // envp: the GIT_*-scrubbed parent snapshot as KEY=VALUE.
    let mut envp: Vec<std::ffi::CString> = Vec::new();
    for (key, value) in scrubbed_parent_env() {
        let mut bytes = Vec::with_capacity(
            key.as_os_str().as_bytes().len()
                + 1
                + value.as_os_str().as_bytes().len(),
        );
        bytes.extend_from_slice(key.as_os_str().as_bytes());
        bytes.push(b'=');
        bytes.extend_from_slice(value.as_os_str().as_bytes());
        envp.push(std::ffi::CString::new(bytes).map_err(|_| spawn_failed())?);
    }
    let mut envp_ptrs: Vec<*const libc::c_char> =
        envp.iter().map(|s| s.as_ptr()).collect();
    envp_ptrs.push(std::ptr::null());

    // Descriptor creation (spawn lock held on the non-atomic
    // branch from here through the fork in `spawn_unix`).
    #[cfg(all(
        unix,
        not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))
    ))]
    let spawn_guard = Some(acquire_spawn_lock());

    let mut guard = FdGuard::new();
    let tracked_pair = |guard: &mut FdGuard| {
        create_pipe_pair().map(|(a, b)| {
            let (ra, rb) = (a.as_raw_fd(), b.as_raw_fd());
            std::mem::forget(a);
            std::mem::forget(b);
            guard.track(ra);
            guard.track(rb);
            (ra, rb)
        })
    };
    let (stdin_r, stdin_w) =
        tracked_pair(&mut guard).map_err(|_| spawn_failed())?;
    let (stdout_r, stdout_w) =
        tracked_pair(&mut guard).map_err(|_| spawn_failed())?;
    let (err_r, err_w) =
        tracked_pair(&mut guard).map_err(|_| spawn_failed())?;
    let (kill_r, kill_w) =
        tracked_pair(&mut guard).map_err(|_| spawn_failed())?;

    let null_file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open("/dev/null")
            .map_err(|_| spawn_failed())?
    };
    let null_fd = null_file.as_raw_fd();
    guard.track(null_fd);
    std::mem::forget(null_file);

    // Parent ends are nonblocking (data plane + errpipe +
    // kill writes never block the drive); converter ends stay
    // blocking.
    for fd in [stdin_w, stdout_r, err_r, kill_w] {
        set_nonblocking(fd).map_err(|_| spawn_failed())?;
    }

    // Stage every prepared fd to >= 3 so a closed-stdio host
    // cannot produce dup2 source/target collisions in the
    // child, and the CLOEXEC-on-stdio edge cannot arise.
    let all: [RawFd; 9] = [
        stdin_r, stdin_w, stdout_r, stdout_w, err_r, err_w, kill_r, kill_w,
        null_fd,
    ];
    let mut staged = [0 as RawFd; 9];
    for (slot, fd) in staged.iter_mut().zip(all.iter()) {
        let fd = *fd;
        if fd < 3 {
            let moved =
                dup_cloexec_at_least(fd, 3).map_err(|_| spawn_failed())?;
            unsafe { libc::close(fd) };
            guard.replace(fd, moved);
            *slot = moved;
        } else {
            *slot = fd;
        }
    }
    guard.disarm();

    Ok(PreparedSpawn {
        _argv: argv,
        argv_ptrs,
        _envp: envp,
        envp_ptrs,
        exe_ptr,
        fds: staged,
        disarmed: false,
        #[cfg(all(
            unix,
            not(any(
                target_os = "linux",
                target_os = "android",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "openbsd"
            ))
        ))]
        _spawn_guard: spawn_guard,
    })
}

/// Blocks every blockable signal in the calling thread and
/// returns the prior mask for later restoration.
#[cfg(unix)]
fn block_all_signals() -> Result<libc::sigset_t, NbError> {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut set);
        libc::sigdelset(&mut set, libc::SIGKILL);
        libc::sigdelset(&mut set, libc::SIGSTOP);
        let mut old: libc::sigset_t = std::mem::zeroed();
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old) != 0 {
            return Err(convert_failed(CAT_SPAWN_FAILED));
        }
        Ok(old)
    }
}

#[cfg(unix)]
fn restore_mask(old: &libc::sigset_t) {
    unsafe {
        libc::pthread_sigmask(libc::SIG_SETMASK, old, std::ptr::null_mut());
    }
}

/// AsyncFd-backed pipe reader for the drive.
#[cfg(unix)]
struct PipeReader(tokio::io::unix::AsyncFd<std::fs::File>);

#[cfg(unix)]
impl tokio::io::AsyncRead for PipeReader {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let mut guard = match self.0.poll_read_ready(cx) {
            Poll::Ready(Ok(guard)) => guard,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending => return Poll::Pending,
        };
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let mut chunk = [0u8; 4096];
        let want = chunk.len().min(buf.remaining());
        match guard.try_io(|inner| {
            let n = unsafe {
                libc::read(
                    inner.get_ref().as_raw_fd(),
                    chunk.as_mut_ptr().cast(),
                    want,
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }) {
            Ok(Ok(n)) => {
                buf.put_slice(&chunk[..n]);
                Poll::Ready(Ok(()))
            },
            Ok(Err(e)) => Poll::Ready(Err(e)),
            Err(_) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            },
        }
    }
}

/// AsyncFd-backed pipe writer for the drive.
#[cfg(unix)]
struct PipeWriter(tokio::io::unix::AsyncFd<std::fs::File>);

#[cfg(unix)]
impl tokio::io::AsyncWrite for PipeWriter {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        use std::task::Poll;
        let mut guard = match self.0.poll_write_ready(cx) {
            Poll::Ready(Ok(guard)) => guard,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending => return Poll::Pending,
        };
        match guard.try_io(|inner| {
            let n = unsafe {
                libc::write(
                    inner.get_ref().as_raw_fd(),
                    buf.as_ptr().cast(),
                    buf.len(),
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }) {
            Ok(Ok(n)) => Poll::Ready(Ok(n)),
            Ok(Err(e)) => Poll::Ready(Err(e)),
            Err(_) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            },
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

/// Current thread errno as a raw code (child-side helper;
/// `Error::last_os_error` reads errno without allocating).
#[cfg(unix)]
fn child_errno() -> libc::c_int {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EINVAL)
}

/// Child-side failure reporting: best-effort 4-byte errno
/// frame to the errpipe, then `_exit(127)`. Async-signal-safe
/// calls only.
#[cfg(unix)]
unsafe fn child_fail(err_w: RawFd, errno: libc::c_int) -> ! {
    unsafe {
        let bytes = errno.to_ne_bytes();
        libc::write(err_w, bytes.as_ptr().cast(), bytes.len());
        libc::_exit(127);
    }
}

/// The child sequence between `fork()` and `execve()`.
/// Diverges always (successful exec replaces the image;
/// every failure exits via `child_fail`). Only
/// async-signal-safe calls on precomputed values — no
/// allocation, locking, Rust stdio, or panicking paths.
/// SAFETY: `prep` and `old_mask` were prepared pre-fork by
/// the parent; the fd/pointer values are read-only here.
#[cfg(unix)]
unsafe fn child_exec(
    prep: &PreparedSpawn,
    old_mask: &libc::sigset_t,
    stop_pre_exec: bool,
) -> ! {
    unsafe {
        if stop_pre_exec {
            libc::raise(libc::SIGSTOP);
        }
        let fds = &prep.fds;
        let err_w = fds[5];
        // Close unneeded ends (parent data ends, errpipe read
        // end, both kill-pipe copies).
        libc::close(fds[1]);
        libc::close(fds[2]);
        libc::close(fds[4]);
        libc::close(fds[6]);
        libc::close(fds[7]);
        // Install stdio.
        if libc::dup2(fds[0], 0) < 0
            || libc::dup2(fds[3], 1) < 0
            || libc::dup2(fds[8], 2) < 0
        {
            child_fail(err_w, child_errno());
        }
        // Staging guarantees sources were >= 3, so dup2 always
        // installed fresh fds and cleared CLOEXEC on targets;
        // clear explicitly regardless (harmless when already
        // clear).
        for target in [0, 1, 2] {
            if libc::fcntl(target, libc::F_SETFD, 0) < 0 {
                child_fail(err_w, child_errno());
            }
        }
        // Close the remaining prepared sources above 2.
        for fd in [fds[0], fds[3], fds[8]] {
            if fd > 2 {
                libc::close(fd);
            }
        }
        // Sanitize dispositions so no application handler can
        // run at the mask restore or afterwards pre-exec.
        // EINVAL query = reserved/nonexistent slot: skip.
        // Any installation failure fails closed.
        if let Some(bound) = SCAN_BOUND {
            let mut signo: u32 = 1;
            while signo < bound {
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(
                    signo as libc::c_int,
                    std::ptr::null(),
                    &mut old,
                ) == 0
                {
                    if old.sa_sigaction != libc::SIG_DFL
                        && old.sa_sigaction != libc::SIG_IGN
                    {
                        let mut act: libc::sigaction = std::mem::zeroed();
                        act.sa_sigaction = libc::SIG_DFL;
                        if libc::sigaction(
                            signo as libc::c_int,
                            &act,
                            std::ptr::null_mut(),
                        ) != 0
                        {
                            child_fail(err_w, child_errno());
                        }
                    }
                } else if child_errno() != libc::EINVAL {
                    child_fail(err_w, child_errno());
                }
                signo += 1;
            }
        } else {
            child_fail(err_w, libc::ENOSYS);
        }
        // SIGPIPE to default disposition (std spawn parity);
        // the mask still blocks it until the restore below.
        if libc::signal(libc::SIGPIPE, libc::SIG_DFL) == libc::SIG_ERR {
            child_fail(err_w, child_errno());
        }
        if libc::pthread_sigmask(
            libc::SIG_SETMASK,
            old_mask,
            std::ptr::null_mut(),
        ) != 0
        {
            child_fail(err_w, child_errno());
        }
        libc::execve(
            prep.exe_ptr,
            prep.argv_ptrs.as_ptr(),
            prep.envp_ptrs.as_ptr(),
        );
        child_fail(err_w, child_errno());
    }
}

/// Unix spawn: prepare, block signals, fork, restore the
/// parent mask, hand the pid to the sole-owner reaper, and
/// wrap the parent pipe ends. Returns immediately after the
/// child exists; exec confirmation runs concurrently in the
/// drive (D3).
#[cfg(unix)]
pub(super) fn spawn_unix(
    resolved: &Path,
    limits: &ConvertLimits,
    mut seam: SpawnSeam,
) -> Result<Spawned, NbError> {
    let mut prep = prepare_spawn(resolved)?;
    let old_mask = block_all_signals()?;
    // SAFETY: prep values are fully initialized pre-fork; the
    // child branch only reads them via async-signal-safe calls
    // and diverges (exec/_exit).
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        super::record_spawn_diagnostic(super::DIAG_STAGE_FORK, child_errno());
        restore_mask(&old_mask);
        return Err(convert_failed(CAT_SPAWN_FAILED));
    }
    if pid == 0 {
        unsafe {
            child_exec(&prep, &old_mask, seam.stop_pre_exec);
        }
    }
    // Parent.
    restore_mask(&old_mask);
    prep.disarmed = true;
    let fds = prep.fds;
    let (
        stdin_r,
        stdin_w,
        stdout_r,
        stdout_w,
        err_r,
        err_w,
        kill_r,
        kill_w,
        null_fd,
    ) = (
        fds[0], fds[1], fds[2], fds[3], fds[4], fds[5], fds[6], fds[7], fds[8],
    );
    if let Some(tx) = seam.pid_tx.take() {
        let _ = tx.send(pid);
    }
    // Seam-retained dups (test-only simulations of leaked
    // writers; production seams never retain).
    let mut retained: Vec<OwnedFd> = Vec::new();
    if seam.withhold_errpipe_eof
        && let Ok(dup) = dup_cloexec_at_least(err_w, 3)
    {
        retained.push(unsafe { OwnedFd::from_raw_fd(dup) });
    }
    if seam.retain_stdin_writer
        && let Ok(dup) = dup_cloexec_at_least(stdin_w, 3)
    {
        retained.push(unsafe { OwnedFd::from_raw_fd(dup) });
    }
    // Close child ends in the parent.
    for fd in [stdin_r, stdout_w, err_w, null_fd] {
        unsafe { libc::close(fd) };
    }
    // Guard read-end dup for the kill pipe (keeps a reader
    // present while the handle lives; never read).
    let guard_read = match dup_cloexec_at_least(kill_r, 3) {
        Ok(fd) => unsafe { OwnedFd::from_raw_fd(fd) },
        Err(e) => {
            super::record_spawn_diagnostic(
                super::DIAG_STAGE_WRAP,
                e.raw_os_error().unwrap_or(-1),
            );
            kill_and_reap_raw(pid, limits.reap_grace);
            for fd in [stdin_w, stdout_r, err_r, kill_r, kill_w] {
                unsafe { libc::close(fd) };
            }
            return Err(convert_failed(CAT_SPAWN_FAILED));
        },
    };
    // Register parent pipe ends before the reaper exists, so
    // a registration failure still takes the pre-reaper
    // raw-kill cleanup (nothing has reaped yet).
    let stdin_async = tokio::io::unix::AsyncFd::new(unsafe {
        std::fs::File::from_raw_fd(stdin_w)
    });
    let stdout_async = tokio::io::unix::AsyncFd::new(unsafe {
        std::fs::File::from_raw_fd(stdout_r)
    });
    let err_async = tokio::io::unix::AsyncFd::new(unsafe {
        std::fs::File::from_raw_fd(err_r)
    });
    let registration = (
        stdin_async.map_err(|_| ()),
        stdout_async.map_err(|_| ()),
        err_async.map_err(|_| ()),
    );
    let (stdin_async, stdout_async, err_async) = match registration {
        (Ok(w), Ok(r), Ok(e)) => (w, r, e),
        _ => {
            super::record_spawn_diagnostic(
                super::DIAG_STAGE_WRAP,
                child_errno(),
            );
            kill_and_reap_raw(pid, limits.reap_grace);
            unsafe {
                libc::close(kill_r);
                libc::close(kill_w);
            }
            return Err(convert_failed(CAT_SPAWN_FAILED));
        },
    };
    let kill_read = unsafe { OwnedFd::from_raw_fd(kill_r) };
    let kill_write = unsafe { OwnedFd::from_raw_fd(kill_w) };
    let completion = Arc::new(AtomicBool::new(false));
    let exit_rx = match spawn_reaper(pid, kill_read, Arc::clone(&completion)) {
        Some(rx) => rx,
        None => {
            kill_and_reap_raw(pid, limits.reap_grace);
            return Err(convert_failed(CAT_SPAWN_FAILED));
        },
    };
    let handle = UnixHandle {
        kill_write,
        _guard_read: guard_read,
        completion,
        exit_rx: Some(exit_rx),
        cached: None,
        kill_requests: 0,
        errpipe: Some(err_async),
        _retained: retained,
    };
    Ok(Spawned {
        child: ConvertChild::Unix(handle),
        stdin: Box::new(PipeWriter(stdin_async)),
        stdout: Box::new(PipeReader(stdout_async)),
    })
}
