//! Git repository detection and notebook-repo helpers.
//!
//! Consumed by `nb-api` directly and by downstream tools (e.g.,
//! `nb-mcp-server`'s `paths.rs`) via the published crate.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::NbError;

/// Derive the notebook name from the current Git repository.
///
/// Returns the directory name of the master repository (not the worktree).
/// Used as a fallback when no explicit notebook name is configured.
pub fn derive_git_notebook_name() -> Option<String> {
    let current_root = git_rev_parse(&["--show-toplevel"])?;
    let git_common_dir = git_rev_parse(&["--git-common-dir"])?;
    let git_common_dir = if git_common_dir.is_relative() {
        current_root.join(&git_common_dir)
    } else {
        git_common_dir
    };
    let git_common_dir = git_common_dir.canonicalize().ok()?;
    let master_root =
        if git_common_dir.file_name().is_some_and(|n| n == ".git") {
            git_common_dir.parent()?.to_path_buf()
        } else {
            return None;
        };
    master_root
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.to_string())
}

/// Run `git rev-parse` with the given arguments and return the output as a path.
///
/// Returns `None` if git is not available, the command fails, or the output is empty.
///
/// Strips inherited `GIT_*` routing vars before spawning so the git
/// invocation resolves the repository from its own cwd/args, not from
/// the parent hook or CI environment. See `nb-api:issues/3`.
pub fn git_rev_parse(args: &[&str]) -> Option<PathBuf> {
    git_rev_parse_in(Path::new("."), args)
}

/// `git rev-parse` with an explicit working directory.
pub fn git_rev_parse_in(cwd: &Path, args: &[&str]) -> Option<PathBuf> {
    let output = git_capture(cwd, &{
        let mut v = vec!["rev-parse".to_string()];
        v.extend(args.iter().map(|s| (*s).to_string()));
        v
    })
    .ok()?;
    let value = output.trim();
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

/// Run git in `cwd` with scrubbed `GIT_*` routing vars. Returns stdout on success.
pub fn git_capture(cwd: &Path, args: &[String]) -> Result<String, NbError> {
    git_capture_inner(cwd, args, None)
}

/// Run git bound to the notebook at `cwd`: `GIT_DIR` is set to
/// `cwd/.git` and `GIT_WORK_TREE` to `cwd` after scrubbing, so a
/// malformed local repository can never resolve an ancestor's
/// `HEAD` through parent discovery. Used by readiness and
/// fallback verification, where the marker check alone does not
/// bind Git identity.
pub fn git_capture_local(
    cwd: &Path,
    args: &[String],
) -> Result<String, NbError> {
    git_capture_inner(cwd, args, Some(cwd))
}

fn git_capture_inner(
    cwd: &Path,
    args: &[String],
    local: Option<&Path>,
) -> Result<String, NbError> {
    let mut command = Command::new("git");
    crate::git_env::scrub_git_env_std(&mut command);
    // No inherited stdio of our own: stdout/stderr are piped by
    // `output()` below and stdin is not inherited by `output()`s
    // default, so git never reads or writes the host console and
    // hooks observe EOF. NOTE: this does NOT take Windows spawns
    // off the broad-inherit path — these call sites leave general
    // inheritance enabled (the Rust std default; stdio
    // configuration does not alter it) — so a host
    // inherit-window held open across the call can still be
    // adopted. Hosts must serialize such windows against library
    // calls per the crate-level precondition.
    // Preserve fixture git identity / signing overrides after scrub.
    if let Ok(v) = std::env::var("GIT_AUTHOR_NAME") {
        command.env("GIT_AUTHOR_NAME", v);
    }
    if let Ok(v) = std::env::var("GIT_AUTHOR_EMAIL") {
        command.env("GIT_AUTHOR_EMAIL", v);
    }
    if let Ok(v) = std::env::var("GIT_COMMITTER_NAME") {
        command.env("GIT_COMMITTER_NAME", v);
    }
    if let Ok(v) = std::env::var("GIT_COMMITTER_EMAIL") {
        command.env("GIT_COMMITTER_EMAIL", v);
    }
    if let Some(root) = local {
        command.env("GIT_DIR", git_env_path(&root.join(".git")));
        command.env("GIT_WORK_TREE", git_env_path(root));
    }
    command.current_dir(cwd);
    command.args(args);
    let joined = format!("git {}", args.join(" "));
    let output = command.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            NbError::ExecutableNotFound {
                path: "git".to_string(),
            }
        } else {
            NbError::Io {
                path: cwd.to_path_buf(),
                source: e.into(),
            }
        }
    })?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr_text = if stderr.is_empty() {
            stdout.into_owned()
        } else {
            stderr.into_owned()
        };
        Err(NbError::CommandFailed {
            command: joined,
            stderr: stderr_text,
            exit_code: output.status.code(),
        })
    }
}

/// Path form suitable for `GIT_DIR`/`GIT_WORK_TREE`: Rust
/// `canonicalize` yields verbatim `\\?\` paths on Windows, which
/// msysgit does not parse, so a bound git invocation would fail
/// even for a valid repository. The OS APIs behind `current_dir`
/// accept verbatim paths; only the env values need the win32 form.
#[cfg(windows)]
fn git_env_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Path form suitable for `GIT_DIR`/`GIT_WORK_TREE`. Only Windows
/// produces verbatim paths; elsewhere the path passes through.
#[cfg(not(windows))]
fn git_env_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// HEAD revision (`git rev-parse HEAD`) for a notebook worktree.
pub fn notebook_head(notebook_root: &Path) -> Result<String, NbError> {
    let out =
        git_capture(notebook_root, &["rev-parse".into(), "HEAD".into()])?;
    let rev = out.trim().to_string();
    if rev.is_empty() {
        return Err(NbError::CommandFailed {
            command: "git rev-parse HEAD".into(),
            stderr: "empty HEAD".into(),
            exit_code: None,
        });
    }
    Ok(rev)
}

/// True when `git status --porcelain` is non-empty (any dirty state).
pub fn notebook_is_dirty(notebook_root: &Path) -> Result<bool, NbError> {
    let out = git_capture(
        notebook_root,
        &[
            "status".into(),
            "--porcelain".into(),
            "-uall".into(),
            "--ignored=no".into(),
        ],
    )?;
    if !out.trim().is_empty() {
        return Ok(true);
    }
    // Belt-and-suspenders: unstaged or staged diffs against HEAD.
    // Exit code only; stdio fully nulled so the child performs no
    // host-console I/O. NOTE: this is hygiene, not isolation —
    // general inheritance stays enabled (see the note on
    // `git_capture_inner`); the host precondition in the crate
    // docs governs inherit-windows.
    let mut command = Command::new("git");
    crate::git_env::scrub_git_env_std(&mut command);
    command.stdin(Stdio::null());
    command.stdout(Stdio::null());
    command.stderr(Stdio::null());
    command.current_dir(notebook_root);
    command.args(["diff-index", "--quiet", "HEAD", "--"]);
    let status = command.status().map_err(|e| NbError::Io {
        path: notebook_root.to_path_buf(),
        source: e.into(),
    })?;
    match status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(NbError::CommandFailed {
            command: "git diff-index --quiet HEAD --".into(),
            stderr: format!("unexpected exit {status}"),
            exit_code: status.code(),
        }),
    }
}

/// True when `git status --porcelain` output shows dirt consisting
/// solely of tracked `.index` modifications (root or nested).
///
/// Reviewer-confirmed safety case, stated verbatim: with porcelain
/// `-uall --ignored=no` plus the `diff-index` belt-and-suspenders in
/// `notebook_is_dirty`, index-only dirt implies no uncommitted note
/// bytes and no untracked files — and the transaction's own
/// `git add -A` checkpoint absorbs the reconciliation. Tolerated
/// forms are `M `/` M`/`MM` on paths whose basename is `.index`.
/// Never tolerated: untracked files (including a live
/// `.nb-api-index.lock`, whose presence means a concurrent writer
/// holds the notebook — tolerating it would break mutual
/// exclusion), deletions, renames, or anything else.
pub(crate) fn status_is_index_only(status: &str) -> bool {
    let mut saw_any = false;
    for line in status.lines() {
        saw_any = true;
        // Porcelain v1: two XY columns, a space, then the path.
        // The three-byte ASCII prefix guarantees index 3 is a
        // char boundary for the path slice.
        if line.len() < 4 || line.as_bytes()[2] != b' ' {
            return false;
        }
        let (xy, path) = (&line[..2], line[3..].trim());
        if xy != "M " && xy != " M" && xy != "MM" {
            return false;
        }
        let path = path.trim();
        let path = path
            .strip_prefix('"')
            .and_then(|p| p.strip_suffix('"'))
            .unwrap_or(path);
        if path.is_empty() {
            return false;
        }
        let base = path.rsplit('/').next().unwrap_or(path);
        if base != ".index" {
            return false;
        }
    }
    saw_any
}

/// Concise porcelain status for recovery errors.
///
/// Only trailing whitespace is trimmed: leading XY columns are
/// significant (a leading space marks an unstaged-only entry),
/// so callers that classify dirt must see them intact.
pub fn notebook_status_porcelain(
    notebook_root: &Path,
) -> Result<String, NbError> {
    git_capture(
        notebook_root,
        &["status".into(), "--porcelain".into(), "-uall".into()],
    )
    .map(|s| s.trim_end().to_string())
}

/// Stage paths and create one commit. Returns `Ok(true)` if a commit was
/// created, `Ok(false)` if there was nothing to commit (pure no-op tree).
///
/// `force_paths` are always `git add -f`'d so transaction-owned outputs that
/// match ignore rules (e.g. `.gitkeep`, new ignored filenames) enter the
/// checkpoint. Pre-existing ignored mutators must be rejected before calling.
///
/// When the `testing` feature is enabled, `NB_API_FAIL_AFTER_STAGE=1` makes
/// this return an error after staging (for rollback isolation regressions).
pub fn notebook_commit_all(
    notebook_root: &Path,
    message: &str,
    force_paths: &[String],
    disable_commit_signatures: bool,
) -> Result<bool, NbError> {
    git_capture(notebook_root, &["add".into(), "-A".into()])?;
    for rel in force_paths {
        // `-f` stages ignored paths; missing paths are skipped (delete cases).
        let abs = notebook_root.join(rel);
        if abs.is_file() {
            git_capture(
                notebook_root,
                &["add".into(), "-f".into(), "--".into(), rel.clone()],
            )?;
        }
    }
    #[cfg(feature = "testing")]
    if std::env::var_os("NB_API_FAIL_AFTER_STAGE").is_some() {
        return Err(NbError::CommandFailed {
            command: "nb-api://fail-after-stage".into(),
            stderr: "injected staging failure for rollback tests".into(),
            exit_code: Some(1),
        });
    }
    // Detect empty commit: diff --cached --quiet exits 1 when there are staged changes.
    // Exit code only; stdio fully nulled so the child performs no
    // host-console I/O. NOTE: this is hygiene, not isolation —
    // general inheritance stays enabled (see the note on
    // `git_capture_inner`); the host precondition in the crate
    // docs governs inherit-windows.
    let mut command = Command::new("git");
    crate::git_env::scrub_git_env_std(&mut command);
    command.stdin(Stdio::null());
    command.stdout(Stdio::null());
    command.stderr(Stdio::null());
    command.current_dir(notebook_root);
    command.args(["diff", "--cached", "--quiet"]);
    let status = command.status().map_err(|e| NbError::Io {
        path: notebook_root.to_path_buf(),
        source: e.into(),
    })?;
    // exit 0 = no staged diff; exit 1 = has staged changes; other = error
    match status.code() {
        Some(0) => Ok(false),
        Some(1) => {
            let mut args: Vec<String> =
                vec!["commit".into(), "-m".into(), message.to_string()];
            if disable_commit_signatures {
                args.push("--no-gpg-sign".into());
            }
            git_capture(notebook_root, &args)?;
            Ok(true)
        },
        _ => Err(NbError::CommandFailed {
            command: "git diff --cached --quiet".into(),
            stderr: format!("unexpected exit {status}"),
            exit_code: status.code(),
        }),
    }
}

/// Initialize an empty notebook worktree at `root`, which must be an
/// empty directory: `git init`, an empty `.index`, and an initial
/// `[nb] Initialize` commit so `HEAD` resolves immediately.
/// Replicates the `nb notebooks add` layout exactly. Only the
/// `.index` file itself is staged, never a directory sweep, so
/// late-arriving foreign files are not collected. Returns the
/// initial commit hash for ownership checks.
///
/// Two-way init handshake for concurrent-creator tests (testing
/// feature only): after the successful `git add` above, the
/// creator reports arrival by creating the file named by
/// `NB_API_INIT_HANDSHAKE_FILE`, then waits for its deletion
/// (the competitor's ack after finishing its own git work)
/// before proceeding to the injected failure or commit. The
/// bound keeps a stuck competitor a diagnostic failure, never a
/// hang. Unset (all non-test paths): zero behavior change.
#[cfg(feature = "testing")]
fn await_init_ack(root: &Path) -> Result<(), NbError> {
    let Some(path) = std::env::var_os("NB_API_INIT_HANDSHAKE_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    else {
        return Ok(());
    };
    std::fs::write(&path, b"").map_err(|e| NbError::Io {
        path: path.clone(),
        source: e.into(),
    })?;
    for _ in 0..3000 {
        // Only disappearance counts as the ack: any other
        // metadata error propagates instead of reading as consent.
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(());
            },
            Err(e) => {
                return Err(NbError::Io {
                    path: path.clone(),
                    source: e.into(),
                });
            },
            Ok(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
    Err(NbError::Io {
        path: root.to_path_buf(),
        source: std::io::Error::other(
            "init handshake timed out waiting for competitor ack",
        )
        .into(),
    })
}

/// Initialize an empty notebook worktree at `root`, which must be an
/// empty directory: `git init`, an empty `.index`, and an initial
/// `[nb] Initialize` commit so `HEAD` resolves immediately.
/// Replicates the `nb notebooks add` layout exactly. Only the
/// `.index` file itself is staged, never a directory sweep, so
/// late-arriving foreign files are not collected. Returns the
/// initial commit hash for ownership checks.
pub fn notebook_init_empty(
    root: &Path,
    disable_commit_signatures: bool,
) -> Result<String, NbError> {
    git_capture(root, &["init".into()])?;
    std::fs::write(root.join(".index"), b"").map_err(|e| NbError::Io {
        path: root.join(".index"),
        source: e.into(),
    })?;
    git_capture(root, &["add".into(), "--".into(), ".index".into()])?;
    #[cfg(feature = "testing")]
    await_init_ack(root)?;
    #[cfg(feature = "testing")]
    if let Some(ms) = std::env::var_os("NB_API_PAUSE_BEFORE_INIT_COMMIT_MS")
        && let Ok(ms) = ms.to_string_lossy().parse::<u64>()
        && ms > 0
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    #[cfg(feature = "testing")]
    if std::env::var_os("NB_API_NOTEBOOK_INIT_FAIL").is_some() {
        return Err(NbError::Io {
            path: root.to_path_buf(),
            source: std::io::Error::other("injected notebook init failure")
                .into(),
        });
    }
    // Signing follows the client's suppression control (see
    // `notebook_commit_all`): suppressed by default, deferred to
    // user git configuration when opted out.
    let mut args: Vec<String> = vec!["commit".into()];
    if disable_commit_signatures {
        args.push("--no-gpg-sign".into());
    }
    args.push("-m".into());
    args.push("[nb] Initialize".into());
    git_capture(root, &args)?;
    Ok(git_capture(root, &["rev-parse".into(), "HEAD".into()])?
        .trim()
        .to_string())
}

/// Hard-reset worktree/index to `revision` and remove untracked files.
pub fn notebook_reset_clean(
    notebook_root: &Path,
    revision: &str,
) -> Result<(), NbError> {
    git_capture(
        notebook_root,
        &["reset".into(), "--hard".into(), revision.to_string()],
    )?;
    git_capture(notebook_root, &["clean".into(), "-fd".into()])?;
    Ok(())
}

/// List tracked + untracked (non-ignored) notebook-relative paths, excluding `.git`.
pub fn list_notebook_paths(
    notebook_root: &Path,
) -> Result<Vec<String>, NbError> {
    let mut paths = Vec::new();
    let tracked =
        git_capture(notebook_root, &["ls-files".into(), "-z".into()])?;
    for p in tracked.split('\0') {
        if !p.is_empty() {
            paths.push(p.to_string());
        }
    }
    let untracked = git_capture(
        notebook_root,
        &[
            "ls-files".into(),
            "--others".into(),
            "--exclude-standard".into(),
            "-z".into(),
        ],
    )?;
    for p in untracked.split('\0') {
        if !p.is_empty() && !paths.iter().any(|e| e == p) {
            paths.push(p.to_string());
        }
    }
    // Also include empty directories that exist on disk (folders).
    fn walk_dirs(
        base: &Path,
        rel: &Path,
        out: &mut Vec<String>,
    ) -> Result<(), NbError> {
        let entries = std::fs::read_dir(base).map_err(|e| NbError::Io {
            path: base.to_path_buf(),
            source: e.into(),
        })?;
        for entry in entries {
            let entry = entry.map_err(|e| NbError::Io {
                path: base.to_path_buf(),
                source: e.into(),
            })?;
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let file_type = entry.file_type().map_err(|e| NbError::Io {
                path: entry.path(),
                source: e.into(),
            })?;
            if file_type.is_dir() {
                let child_rel = rel.join(&name);
                // Platform-scoped: on Windows the disk form uses
                // `\` separators, which are normalized here. On
                // Unix a backslash is an ordinary filename
                // character (e.g. a literal `a\b` directory) and
                // must be preserved verbatim.
                let rel_str = {
                    let s = child_rel.to_string_lossy();
                    #[cfg(windows)]
                    {
                        s.replace('\\', "/")
                    }
                    #[cfg(not(windows))]
                    {
                        s.into_owned()
                    }
                };
                if !out.iter().any(|p| {
                    p == &rel_str || p.starts_with(&format!("{rel_str}/"))
                }) {
                    out.push(rel_str);
                }
                walk_dirs(&entry.path(), &child_rel, out)?;
            }
        }
        Ok(())
    }
    walk_dirs(notebook_root, Path::new(""), &mut paths)?;
    Ok(paths)
}

/// Existing ignored paths on disk (not part of the editable virtual tree).
pub fn list_ignored_paths(
    notebook_root: &Path,
) -> Result<Vec<String>, NbError> {
    let ignored = git_capture(
        notebook_root,
        &[
            "ls-files".into(),
            "--others".into(),
            "--ignored".into(),
            "--exclude-standard".into(),
            "-z".into(),
        ],
    )?;
    let mut paths = Vec::new();
    for p in ignored.split('\0') {
        if !p.is_empty() {
            paths.push(p.to_string());
        }
    }
    Ok(paths)
}
