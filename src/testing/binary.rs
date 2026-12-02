use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::nb_program::nb_candidate_names;

use super::home::login_home_dir;

/// System / platform directories always injected into fixture child
/// `PATH` so shebang interpreters (`env bash`) and common `nb`
/// install locations resolve under PATH poison tests.
///
/// Includes Apple Silicon Homebrew (`/opt/homebrew/bin`) and
/// Intel Homebrew / manual prefixes (`/usr/local/bin`).
pub(super) const SAFE_PATH_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];

static NB_BINARY: OnceLock<PathBuf> = OnceLock::new();
static CHILD_PATH: OnceLock<OsString> = OnceLock::new();
static GIT_BINARY: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Absolute path to the `git` executable used by fixture setup,
/// resolved once from a clean environment and immune to later
/// process-global `PATH` mutation (concurrent poison windows,
/// `issues/api/7`). Resolution order: inherited `PATH`, then the
/// platform system dirs. `None` when unresolvable (callers fall
/// back to plain `git`, preserving old behavior).
///
/// Poison tests MUST call this before poisoning (clean ambient
/// under the harness lock), so off-list `git` installations keep
/// working under poison; without priming, poisoned first-use on
/// off-list hosts still fails. Call it before mutating `PATH`.
pub fn git_binary() -> Option<&'static Path> {
    GIT_BINARY.get_or_init(resolve_git_binary).as_deref()
}

fn resolve_git_binary() -> Option<PathBuf> {
    resolve_git_binary_with(
        std::env::var_os("PATH"),
        &platform_fallback_dirs(),
    )
}

/// Platform system dirs consulted after `PATH`, in order.
fn platform_fallback_dirs() -> Vec<PathBuf> {
    // `mut` only used on Windows (extra Git locations below).
    #[allow(unused_mut)]
    let mut dirs: Vec<PathBuf> =
        SAFE_PATH_DIRS.iter().map(PathBuf::from).collect();
    #[cfg(windows)]
    for d in ["C:\\Program Files\\Git\\bin", "C:\\Program Files\\Git\\cmd"] {
        let p = PathBuf::from(d);
        if !dirs.iter().any(|x| x == &p) {
            dirs.push(p);
        }
    }
    dirs
}

/// `PATH`-value-taking core of [`git_binary`], split out so the
/// precedence order is unit-testable without the process-global
/// cache (which parallel tests may prime first): inherited `PATH`
/// entries first (absolute-anchored — relative entries resolve
/// against the child's cwd, never the resolver's, so they are
/// anchored before caching), then the platform system dirs.
/// `fallback_dirs` is injectable so tests need no host `git`.
/// Anchor a `PATH` entry to an absolute path against `cwd`.
///
/// Relative entries must never be cached: a cached relative path
/// would resolve against each child process's cwd instead of the
/// resolver's. Absolute entries pass through untouched.
fn anchor_dir(cwd: &Path, dir: &Path) -> PathBuf {
    if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        cwd.join(dir)
    }
}

fn resolve_git_binary_with(
    path_var: Option<OsString>,
    fallback_dirs: &[PathBuf],
) -> Option<PathBuf> {
    #[cfg(windows)]
    const GIT_NAMES: &[&str] = &["git.exe", "git.cmd", "git.bat", "git"];
    #[cfg(not(windows))]
    const GIT_NAMES: &[&str] = &["git"];

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_var) = path_var {
        dirs.extend(std::env::split_paths(&path_var));
    }
    for p in fallback_dirs {
        if !dirs.iter().any(|x| x == p) {
            dirs.push(p.clone());
        }
    }
    let Ok(cwd) = std::env::current_dir() else {
        return None;
    };
    for dir in &dirs {
        // Anchor relative entries before caching (see
        // [`anchor_dir`]); skip entries that cannot hold the binary
        // without touching the filesystem twice.
        let dir = anchor_dir(&cwd, dir);
        if !dir.is_dir() {
            continue;
        }
        for name in GIT_NAMES {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                // Canonicalize so symlinked installs (stow,
                // managers, off-list prefixes) resolve to the real
                // binary once, not per spawn.
                if let Ok(canonical) = candidate.canonicalize() {
                    return Some(canonical);
                }
                return Some(candidate);
            }
        }
    }
    None
}
/// Absolute canonical path to the `nb` executable used by fixtures.
///
/// Resolution order: absolute `NB_API_TEST_NB`, fixed install
/// locations (incl. Homebrew), login-home `~/.local/bin/nb` (macOS
/// `id -P` / `dscl`, then `/etc/passwd`), then absolute non-poisoned
/// `PATH` entries. Relative override/PATH candidates are rejected.
/// Concurrent tests may poison process `PATH` (`issues/api/7`);
/// discovery does not rely on it alone.
pub fn nb_binary() -> &'static Path {
    NB_BINARY.get_or_init(discover_nb_binary).as_path()
}

/// `PATH` value applied to every fixture-spawned child: the `nb`
/// dir when discoverable, always the system dirs. Stays usable
/// when `nb` is absent or undiscoverable (hermetic runs, invalid
/// ambient): children that never spawn `nb` — `git`, `env` probes —
/// do not need its directory. Spawning `nb` itself still goes
/// through [`nb_binary`], which fails loudly on invalid override.
pub fn fixture_child_path() -> &'static OsString {
    CHILD_PATH.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(parent) =
            locate_nb_binary().as_deref().and_then(Path::parent)
        {
            dirs.push(parent.to_path_buf());
        }
        for d in SAFE_PATH_DIRS {
            let p = PathBuf::from(d);
            if !dirs.iter().any(|x| x == &p) {
                dirs.push(p);
            }
        }
        std::env::join_paths(dirs)
            .unwrap_or_else(|_| OsString::from("/usr/bin:/bin"))
    })
}

/// Best-effort `nb` location without panicking: explicit override
/// (validated), else the fixed-install / login-home / non-poisoned
/// `PATH` search. `None` when undiscoverable or the override is
/// invalid — callers that must spawn `nb` use [`nb_binary`], which
/// turns the invalid-override case into a loud failure.
fn locate_nb_binary() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("NB_API_TEST_NB") {
        return resolve_nb_override(Path::new(&explicit)).ok();
    }
    find_nb_in_candidates()
}

fn discover_nb_binary() -> PathBuf {
    if std::env::var_os("NB_API_TEST_NB").is_some() {
        return locate_nb_binary().unwrap_or_else(|| {
            // Re-run for the exact reason string (the validated
            // search above already failed).
            let explicit =
                std::env::var_os("NB_API_TEST_NB").expect("override is set");
            let reason = resolve_nb_override(Path::new(&explicit))
                .expect_err("override just failed validation");
            panic!("nb-api testing: invalid NB_API_TEST_NB: {reason}");
        });
    }

    find_nb_in_candidates().unwrap_or_else(|| {
        panic!(
            "nb-api testing: could not locate an executable `nb` binary. \
             Install nb 7.24.0 or set NB_API_TEST_NB to its absolute path."
        );
    })
}

/// Shared candidate search behind [`nb_binary`] (panicking) and
/// [`locate_nb_binary`] (lenient): fixed install locations, login
/// home, then absolute non-poisoned `PATH` entries. `None` when
/// nothing resolves.
fn find_nb_in_candidates() -> Option<PathBuf> {
    // Candidate file names per directory. On Windows this is the PATHEXT
    // set (`nb.cmd`, `nb.exe`, …) because CreateProcess cannot spawn an
    // extensionless bash script; on Unix it is the bare `nb`.
    let names = nb_candidate_names();

    let mut candidates: Vec<PathBuf> = Vec::new();
    for d in SAFE_PATH_DIRS {
        for name in &names {
            candidates.push(PathBuf::from(d).join(name));
        }
    }

    if let Some(home) = login_home_dir() {
        for name in &names {
            candidates.push(home.join(".local/bin").join(name));
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if path_dir_looks_poisoned(&dir) || !dir.is_absolute() {
                continue;
            }
            for name in &names {
                candidates.push(dir.join(name));
            }
        }
    }

    for c in &candidates {
        if let Some(abs) = canonicalize_executable(c) {
            return Some(abs);
        }
    }
    None
}

/// Validate `NB_API_TEST_NB`: must be absolute, exist, be executable,
/// and is returned in canonical form.
pub(super) fn resolve_nb_override(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!(
            "path must be absolute (got relative {:?}); \
             relative overrides break after fixture current_dir changes",
            path
        ));
    }
    canonicalize_executable(path).ok_or_else(|| {
        format!(
            "path is not an executable file after canonicalize: {:?}",
            path
        )
    })
}

/// Canonical absolute executable, or `None` if `path` is relative,
/// missing, or not executable.
pub(super) fn canonicalize_executable(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    if !is_executable_file(&canonical) {
        return None;
    }
    Some(canonical)
}

fn path_dir_looks_poisoned(dir: &Path) -> bool {
    let s = dir.to_string_lossy();
    s.contains("poisoned")
        || s.contains("nb-shim-")
        || s == "/nonexistent"
        || s.starts_with("/nonexistent")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(windows)]
    {
        // CreateProcess cannot spawn an extensionless bash script; only
        // accept files with a PATHEXT-style executable extension
        // (nb.cmd, nb.exe, nb.bat, nb.com). See `nb-api:todos/api/9`.
        has_spawnable_windows_extension(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

/// True when `path`'s file name carries a CreateProcess-spawnable
/// extension from the PATHEXT set (case-insensitive).
#[cfg(windows)]
fn has_spawnable_windows_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        let ext = ext.to_string_lossy().to_ascii_lowercase();
        matches!(ext.as_str(), "com" | "exe" | "bat" | "cmd")
    })
}

/// Unit coverage for the resolver core behind [`git_binary`].
/// A single test function (project rule: at most one `#[test]` per
/// inline block): precedence order and both `PATH` spellings cannot
/// be covered deterministically through the cached [`git_binary`]
/// entry point, which parallel tests may prime first — the only
/// inline-`#[test]`-worthy seam in this module (private by design,
/// unreachable deterministically through public contracts). All
/// fixtures are synthetic and test-owned (tempdir only, never the
/// repo tree or the host): the fake `git` is metadata-only and
/// never executed.
#[cfg(test)]
mod git_resolver_tests {
    use super::*;

    /// Synthetic executable named like `git` for the resolver to
    /// find: a shebang script with the exec bit on Unix, a bare
    /// `.exe` name on Windows (the platform check is extension-only
    /// there). Never executed — resolution only.
    fn make_fake_git(dir: &Path) -> PathBuf {
        #[cfg(windows)]
        let name = "git.exe";
        #[cfg(not(windows))]
        let name = "git";
        let fake = dir.join(name);
        std::fs::create_dir_all(dir).expect("fake git dir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::write(&fake, "#!/bin/sh\nexit 0\n").expect("write fake");
            std::fs::set_permissions(
                &fake,
                std::fs::Permissions::from_mode(0o755),
            )
            .expect("chmod fake");
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&fake, []).expect("write fake");
        }
        fake
    }

    #[test]
    fn resolve_git_binary_prefers_path_and_anchors() {
        let root = tempfile::Builder::new()
            .prefix("nb-api-git-resolver-")
            .tempdir()
            .expect("tempdir");

        // `PATH`-first with an absolute synthetic entry: the fake
        // shadows everything behind it, with no host `git` involved.
        let path_dir = root.path().join("path-bin");
        let path_fake = make_fake_git(&path_dir);
        let fallback_dir = root.path().join("fallback-bin");
        let fallback_fake = make_fake_git(&fallback_dir);
        let path_var = std::env::join_paths([&path_dir]).expect("join PATH");
        let fallback = vec![fallback_dir.clone()];
        let found = resolve_git_binary_with(Some(path_var), &fallback)
            .expect("synthetic off-list git must resolve");
        assert!(found.is_absolute(), "resolved path must be absolute");
        assert_eq!(
            found.canonicalize().expect("canonicalize"),
            path_fake.canonicalize().expect("canonicalize"),
            "PATH entries precede fallback dirs"
        );

        // Empty `PATH` falls back to the injected dirs (still no
        // host `git`): the fallback fake resolves.
        let found = resolve_git_binary_with(
            Some(std::ffi::OsString::new()),
            &fallback,
        )
        .expect("fallback git must resolve with empty PATH");
        assert_eq!(
            found.canonicalize().expect("canonicalize"),
            fallback_fake.canonicalize().expect("canonicalize"),
            "empty PATH falls back to injected system dirs"
        );

        // No `PATH`, no fallback dirs: nothing resolves.
        assert!(
            resolve_git_binary_with(None, &[]).is_none(),
            "empty PATH with no fallback dirs resolves nothing"
        );

        // Relative spelling anchors to a tempdir-derived absolute
        // cwd (real platform path semantics, not a fictional one):
        // the pure layer is deterministic without touching the
        // filesystem beyond the tempdir it already owns.
        let cwd = root.path().canonicalize().expect("canonicalize");
        assert_eq!(
            anchor_dir(&cwd, Path::new("rel/git-dir")),
            cwd.join("rel/git-dir"),
        );
        let abs = cwd.join("abs/git-dir");
        assert_eq!(anchor_dir(&cwd, &abs), abs);
    }
}
