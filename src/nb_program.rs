//! Cross-platform `nb` executable name candidates for child-process
//! spawning by the test harness.
//!
//! Unix: `nb` is a shebang bash script; the harness resolves it
//! through `PATH` exactly as the shell would, so no extra work is
//! needed.
//!
//! Windows: `nb` is installed as a `.cmd`/`.bat` launcher (npm's, or the
//! Git Bash shim from our `setup-nb` CI action) or a native `.exe`.
//! Rust's `std::process::Command` on Windows only searches for `.exe`
//! files and does **not** honor `PATHEXT`, so the harness resolves
//! `nb` to an explicit spawnable path on Windows.
//!
//! (Production `nb` spawning is gone as of the 0.5.0 native cutover;
//! this module now serves the retained true-oracle test harness only.)
//!
//! See `nb-api:todos/api/9` and the `spike/windows-nb-viability` branch
//! for the empirical findings (npm `nb.cmd` segfault, bash.exe MSYS path
//! trap, `autocrlf=false` requirement).

use std::ffi::OsString;

/// `PATHEXT` fallback when the environment variable is unset (matches
/// cmd.exe's default). Used by `nb_candidate_names` on Windows;
/// compiled on all platforms so the unit tests below can exercise
/// the parsing anywhere.
#[allow(dead_code)] // Harness-only helpers (see module docs): only the testing-feature's resolver references these, so default-feature builds on every platform would otherwise warn; the lint gates deny warnings.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Candidate file names for the `nb` executable within a single PATH
/// directory, in the order a Windows shell would try them (PATHEXT
/// order). Unix yields only the bare `nb` shebang script.
#[allow(dead_code)] // Harness-only helpers (see module docs): only the testing-feature's resolver references these, so default-feature builds on every platform would otherwise warn; the lint gates deny warnings.
pub(crate) fn nb_candidate_names() -> Vec<OsString> {
    #[cfg(windows)]
    {
        let pathext = std::env::var("PATHEXT")
            .unwrap_or_else(|_| DEFAULT_PATHEXT.to_string());
        pathext_names(&pathext)
    }
    #[cfg(not(windows))]
    {
        vec![OsString::from("nb")]
    }
}

/// Parse a `PATHEXT`-style value into `nb` + extension candidate names
/// (e.g. `.COM;.EXE;.BAT;.CMD` → `nb.com`, `nb.exe`, `nb.bat`,
/// `nb.cmd`). Not cfg-gated so the parsing is unit-testable on any host;
/// dead-code-allow on Unix where the resolver is absent.
#[allow(dead_code)] // Harness-only helpers (see module docs): only the testing-feature's resolver references these, so default-feature builds on every platform would otherwise warn; the lint gates deny warnings.
fn pathext_names(pathext: &str) -> Vec<OsString> {
    pathext
        .split(';')
        .map(|ext| ext.trim())
        .filter(|ext| !ext.is_empty())
        .map(|ext| OsString::from(format!("nb{}", ext.to_lowercase())))
        .collect()
}

#[cfg(test)]
mod nb_program_tests {
    use super::*;

    #[test]
    fn pathext_names_default_order() {
        assert_eq!(
            pathext_names(".COM;.EXE;.BAT;.CMD"),
            vec!["nb.com", "nb.exe", "nb.bat", "nb.cmd"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn pathext_names_tolerates_spacing_and_empty_segments() {
        assert_eq!(
            pathext_names("  .CMD ;; .BAT ;"),
            vec!["nb.cmd", "nb.bat"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn pathext_names_empty_yields_no_candidates() {
        assert!(pathext_names("").is_empty());
    }
}
