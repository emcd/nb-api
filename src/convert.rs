//! Guarded, sandboxed HTML-to-Markdown conversion for URL
//! import (`import_url` with `convert: true`): bounded `pandoc`
//! exec over stdin/stdout under the `add-url-import-convert`
//! specification.
//!
//! The converter runs with fixed argv (including `--sandbox`),
//! so fetched HTML cannot make it retrieve additional file or
//! network content. The drive is concurrent (stdin write,
//! stdout drain, exit wait) under one deadline, stderr is
//! nulled, and cleanup distinguishes termination requested,
//! exit observed, and reaped — post-kill reap waits are
//! bounded by a grace period, and cleanup failure never masks
//! the primary failure category. The converter executable
//! itself is trusted host software; sandboxing confines what
//! fetched content can make it do.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::error::NbError;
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
    /// Overall deadline across stdin write, stdout drain, and
    /// exit wait.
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
    let Ok(md) = fs::metadata(path) else {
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
/// shell script instead of refusing it. Launching the resolved
/// path directly has no shell fallback — an unlaunchable file
/// (missing interpreter, exec format error) fails the spawn
/// typed `spawn_failed`. Returns `None` only when no
/// executable candidate exists on the search path, which is
/// the sole `pandoc_missing` condition.
///
/// Policies, pinned by tests: an unset `PATH` (and no injected
/// value) resolves nothing. Every accepted candidate is
/// returned as an absolute path — empty `PATH` components and
/// relative entries resolve against the current directory and
/// are absolutized, so a relative or empty component can never
/// reintroduce bare-name launch. Accepted candidates must
/// also pass the launchable-magic screen
/// ([`has_launchable_magic`]); present-but-unlaunchable files
/// are skipped (search continues) and reported only when no
/// launchable candidate exists anywhere on the path. On
/// Windows the only candidate forms are `.EXE` (the name
/// itself when already `.exe`-suffixed): `.BAT`/`.CMD`
/// candidates are deliberately excluded because the platform
/// spawner dispatches batch files through `cmd.exe` even on
/// direct-path launch, which would break the no-shell
/// guarantee.
pub(super) fn resolve_on_path(
    name: &str,
    path_var: Option<&OsStr>,
) -> ResolveOutcome {
    let Some(path_var) = (match path_var {
        Some(v) => Some(v.to_os_string()),
        None => std::env::var_os("PATH"),
    }) else {
        return ResolveOutcome::NotFound;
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
    let mut saw_unlaunchable = false;
    for dir in std::env::split_paths(&path_var) {
        for candidate in &candidates {
            let path = dir.join(candidate);
            if !is_executable_file(&path) {
                continue;
            }
            if !has_launchable_magic(&path) {
                saw_unlaunchable = true;
                continue;
            }
            if let Ok(abs) = std::path::absolute(&path) {
                return ResolveOutcome::Found(abs);
            }
            saw_unlaunchable = true;
        }
    }
    if saw_unlaunchable {
        ResolveOutcome::UnlaunchablePresent
    } else {
        ResolveOutcome::NotFound
    }
}

/// Whether `program` names a path directly (contains a path
/// separator) rather than a bare name to resolve on `PATH`.
/// Explicit-path launches (the crate-internal test seam)
/// skip resolution and its missing-program classification:
/// any spawn failure is `spawn_failed`.
fn has_path_separator(program: &str) -> bool {
    program.contains('/') || program.contains('\\')
}

/// Whether the file at `path` begins with a launch-direct
/// format: a `#!` shebang line, or a known executable binary
/// magic (ELF, Mach-O including fat binaries, PE `MZ`).
/// Screening by magic closes the remaining spawner shell
/// fallback: on macOS the platform launch path shell-executes
/// even absolute shebang-less executable files (observed in
/// hosted qualification), so absolutizing alone does not
/// guarantee no-shell launch there. Files failing the screen
/// are never handed to the spawner.
fn has_launchable_magic(path: &Path) -> bool {
    use std::io::Read as _;
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    let mut filled = 0;
    while filled < magic.len() {
        match f.read(&mut magic[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return false,
        }
    }
    let m = &magic[..filled];
    if m.len() >= 2 && &m[..2] == b"#!" {
        return true;
    }
    if m.len() < 4 {
        return false;
    }
    matches!(
        m,
        [0x7f, b'E', b'L', b'F'] // ELF
        | [0xfe, 0xed, 0xfa, 0xce] // Mach-O 32-bit BE
        | [0xfe, 0xed, 0xfa, 0xcf] // Mach-O 64-bit BE
        | [0xce, 0xfa, 0xed, 0xfe] // Mach-O 32-bit LE
        | [0xcf, 0xfa, 0xed, 0xfe] // Mach-O 64-bit LE
        | [0xca, 0xfe, 0xba, 0xbe] // Mach-O fat BE
        | [0xbe, 0xba, 0xfe, 0xca] // Mach-O fat LE
        | [b'M', b'Z', ..] // PE/DOS
    )
}

/// Outcome of [`resolve_on_path`].
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ResolveOutcome {
    /// A launchable executable candidate, as an absolute path.
    Found(PathBuf),
    /// No candidate file exists on the search path.
    NotFound,
    /// Candidate file(s) exist but none is launchable (wrong
    /// format for direct launch, e.g. shebang-less text).
    UnlaunchablePresent,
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
async fn terminate_bounded(
    child: &mut tokio::process::Child,
    grace: Duration,
) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(grace, child.wait()).await;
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
/// condition, and any spawn failure after resolution —
/// including a missing interpreter on an installed executable
/// file — is `spawn_failed`). Programs containing a path
/// separator launch directly at that path.
pub(super) async fn convert_html_on_path(
    input: &str,
    program: &str,
    path_var: Option<&OsStr>,
    limits: &ConvertLimits,
) -> Result<String, NbError> {
    let resolved: PathBuf = if has_path_separator(program) {
        PathBuf::from(program)
    } else {
        match resolve_on_path(program, path_var) {
            ResolveOutcome::Found(p) => p,
            ResolveOutcome::NotFound => {
                return Err(convert_failed(CAT_PANDOC_MISSING));
            },
            ResolveOutcome::UnlaunchablePresent => {
                return Err(convert_failed(CAT_SPAWN_FAILED));
            },
        }
    };
    let mut cmd = Command::new(&resolved);
    cmd.args(CONVERT_ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    scrub_git_env(&mut cmd);
    let mut child =
        cmd.spawn().map_err(|_| convert_failed(CAT_SPAWN_FAILED))?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    let mut stdout = child.stdout.take().expect("stdout piped");

    // The writer runs concurrently with the drain/wait drive
    // so a child emitting output before consuming input (or a
    // large input against a slow reader) cannot deadlock on
    // full pipe buffers. It closes stdin on completion
    // (explicit EOF) and ends on broken pipe when the child
    // exits early; its outcome is classified by the drive
    // loop, never trusted on its own. The writer future is
    // owned by this drive (pinned, polled in the select
    // below) — never a detached task: dropping the drive
    // drops the writer and its stdin handle with it, so a
    // blocked write cannot outlive caller cancellation.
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
        // the deadline never admits as success.
        if tokio::time::Instant::now() >= deadline {
            if !exit_ok {
                terminate_bounded(&mut child, limits.reap_grace).await;
            }
            return Err(convert_failed(CAT_TIMEOUT));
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
                            terminate_bounded(
                                &mut child,
                                limits.reap_grace,
                            ).await;
                            return Err(convert_failed(
                                CAT_PIPE_FAILED,
                            ));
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
                                                        if !exit_ok {
                                terminate_bounded(
                                    &mut child,
                                    limits.reap_grace,
                                ).await;
                            }
                            return Err(convert_failed(
                                CAT_OUTPUT_TOO_LARGE,
                            ));
                        }
                        out.extend_from_slice(&buf[..n]);
                    },
                    Err(_) => {
                                                if !exit_ok {
                            terminate_bounded(
                                &mut child,
                                limits.reap_grace,
                            ).await;
                        }
                        return Err(convert_failed(
                            CAT_PIPE_FAILED,
                        ));
                    },
                }
            },
            status = child.wait(), if !exit_ok => {
                match status {
                    Ok(status) if status.success() => {
                        // Exit observed (and reaped by the
                        // completed wait); keep draining
                        // stdout to EOF for the content.
                        exit_ok = true;
                    },
                    Ok(_) => {
                                                return Err(convert_failed(
                            CAT_PANDOC_FAILED,
                        ));
                    },
                    Err(_) => {
                                                terminate_bounded(
                            &mut child,
                            limits.reap_grace,
                        ).await;
                        return Err(convert_failed(
                            CAT_PIPE_FAILED,
                        ));
                    },
                }
            },
            _ = tokio::time::sleep_until(deadline) => {
                                if !exit_ok {
                    terminate_bounded(
                        &mut child,
                        limits.reap_grace,
                    ).await;
                }
                return Err(convert_failed(CAT_TIMEOUT));
            },
        }
    }

    String::from_utf8(out).map_err(|_| convert_failed(CAT_INVALID_UTF8))
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "convert_import_tests.rs"]
mod import_tests;
