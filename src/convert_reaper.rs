//! Single-owner converter child reaping: the reaper thread
//! owns the child pid exclusively and is the only component
//! that ever signals or reaps it (host contract H1 in the
//! crate documentation).

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Terminal outcome of a wait on the converter child.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RawExit {
    Exited(i32),
    Signaled(i32),
    /// Reaped outside library ownership (ECHILD under an
    /// H1-violating host) or otherwise unobservable.
    Gone,
}

/// Unix child handle. Holds **no pid**: the reaper thread owns
/// the pid exclusively and is the only component that signals
/// or reaps it (see the single-owner protocol in
/// `spawn_reaper`). The handle requests kills over a pipe;
/// a shared completion flag (set by the reaper only on
/// terminal reap/gone outcomes) suppresses requests after
/// reap. Drop requests a kill when completion was never
/// observed, mirroring `kill_on_drop` semantics.
#[cfg(unix)]
pub(super) struct UnixHandle {
    pub(super) kill_write: OwnedFd,
    pub(super) _guard_read: OwnedFd,
    pub(super) completion: Arc<AtomicBool>,
    pub(super) exit_rx: Option<tokio::sync::oneshot::Receiver<RawExit>>,
    pub(super) cached: Option<RawExit>,
    pub(super) kill_requests: usize,
    pub(super) errpipe: Option<tokio::io::unix::AsyncFd<std::fs::File>>,
    pub(super) _retained: Vec<OwnedFd>,
}

#[cfg(unix)]
impl UnixHandle {
    pub(super) fn kill(&mut self) {
        if self.cached.is_some() || self.completion.load(Ordering::SeqCst) {
            return;
        }
        self.kill_requests += 1;
        let byte = [1u8; 1];
        // kill_write is O_NONBLOCK (set post-fork parent-side),
        // so this never meaningfully blocks; errors (EPIPE
        // against the guard reader cannot happen, EAGAIN on a
        // full pipe) are discarded by design.
        let _ = unsafe {
            libc::write(self.kill_write.as_raw_fd(), byte.as_ptr().cast(), 1)
        };
    }

    #[cfg(test)]
    pub(super) fn completion(&self) -> bool {
        self.completion.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(super) fn kill_requests(&self) -> usize {
        self.kill_requests
    }
}

#[cfg(unix)]
impl Drop for UnixHandle {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Decodes a `waitpid` status word into `RawExit`.
#[cfg(unix)]
fn decode_status(status: libc::c_int) -> RawExit {
    if libc::WIFEXITED(status) {
        RawExit::Exited(libc::WEXITSTATUS(status))
    } else if libc::WIFSIGNALED(status) {
        RawExit::Signaled(libc::WTERMSIG(status))
    } else {
        RawExit::Gone
    }
}

/// Blocking reap (EINTR-retried) used by the reaper after it
/// has issued SIGKILL. Returns the terminal outcome.
#[cfg(unix)]
fn reap_blocking(pid: libc::pid_t) -> RawExit {
    loop {
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc == pid {
            return decode_status(status);
        }
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return RawExit::Gone;
        }
    }
}

/// Pre-reaper cleanup: SIGKILL + poll-reap bounded by `grace`.
/// Only called while nothing has reaped the child (no reaper
/// thread exists), so the raw pid is still ours under H1.
#[cfg(unix)]
pub(super) fn kill_and_reap_raw(pid: libc::pid_t, grace: Duration) {
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let deadline = std::time::Instant::now() + grace;
    loop {
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if rc != 0 {
            return;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The single-owner reaper: owns `pid` and the kill-pipe read
/// end, is the only component that signals or reaps the child,
/// sets shared completion only on terminal reap/gone outcomes,
/// and reports the outcome over the oneshot. Detached: lives
/// exactly as long as the child (to reap) and exits.
#[cfg(unix)]
pub(super) fn spawn_reaper(
    pid: libc::pid_t,
    kill_read: OwnedFd,
    completion: Arc<AtomicBool>,
) -> Option<tokio::sync::oneshot::Receiver<RawExit>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("nb-api-convert-reaper".to_string())
        .spawn(move || {
            let outcome = reaper_loop(pid, &kill_read);
            completion.store(true, Ordering::SeqCst);
            let _ = tx.send(outcome);
        });
    match spawned {
        Ok(_) => Some(rx),
        Err(e) => {
            super::record_spawn_diagnostic(
                super::DIAG_STAGE_REAPER,
                e.raw_os_error().unwrap_or(-1),
            );
            None
        },
    }
}

#[cfg(unix)]
fn reaper_loop(pid: libc::pid_t, kill_read: &OwnedFd) -> RawExit {
    let fd = kill_read.as_raw_fd();
    loop {
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if rc == pid {
            return decode_status(status);
        }
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            // ECHILD (foreign reap under H1 violation) or any
            // other terminal wait failure: gone without exit.
            return RawExit::Gone;
        }
        // Child still running: poll the kill pipe briefly.
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, 5) };
        if pr > 0 && pfd.revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 16];
            let _ =
                unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            unsafe { libc::kill(pid, libc::SIGKILL) };
            return reap_blocking(pid);
        }
        // pr == 0 (timeout) or pr < 0 (EINTR): loop and retry.
    }
}
