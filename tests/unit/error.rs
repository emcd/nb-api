//! Unit tests for `NbError` display rendering.
//!
//! Covers the `CommandFailed` exit-code formatting: a present code
//! renders as a bare number, an absent code as `unknown` — never
//! the `Option` `Debug` shape (`Some(1)`).

use nb_api::NbError;

#[test]
fn command_failed_renders_present_exit_code_bare() {
    let err = NbError::CommandFailed {
        command: "nb search".to_string(),
        stderr: "! Not found".to_string(),
        exit_code: Some(1),
    };
    let text = err.to_string();
    assert!(
        text.contains("(exit 1):"),
        "present code renders bare: {text:?}"
    );
    assert!(!text.contains("Some("), "no Option Debug leak: {text:?}");
}

#[test]
fn command_failed_renders_missing_exit_code_unknown() {
    let err = NbError::CommandFailed {
        command: "nb search".to_string(),
        stderr: "! Not found".to_string(),
        exit_code: None,
    };
    let text = err.to_string();
    assert!(
        text.contains("(exit unknown):"),
        "absent code renders unknown: {text:?}"
    );
    assert!(!text.contains("None"), "no Option Debug leak: {text:?}");
}

#[test]
fn convert_failed_display_and_serde_round_trip() {
    let err = NbError::ConvertFailed {
        reason: "pandoc_missing".to_string(),
    };
    let text = err.to_string();
    assert!(text.contains("pandoc_missing"), "{text:?}");
    assert!(
        text.contains("install sandbox-capable pandoc"),
        "missing display carries sanitized remediation: {text:?}"
    );
    let other = NbError::ConvertFailed {
        reason: "timeout".to_string(),
    };
    let other_text = other.to_string();
    assert!(other_text.contains("timeout"), "{other_text:?}");
    assert!(
        !other_text.contains("install"),
        "non-missing categories carry no remediation: {other_text:?}"
    );
    let json = serde_json::to_string(&err).unwrap();
    assert!(json.contains("\"convert_failed\""), "{json}");
    let back: NbError = serde_json::from_str(&json).unwrap();
    assert_eq!(back, err);
}

#[test]
fn fetch_failed_display_and_serde_round_trip() {
    let err = NbError::FetchFailed {
        url: "https://example.com:8443".to_string(),
        reason: "timeout".to_string(),
    };
    let text = err.to_string();
    assert!(text.contains("https://example.com:8443"), "{text:?}");
    assert!(text.contains("timeout"), "{text:?}");
    let json = serde_json::to_string(&err).unwrap();
    assert!(json.contains("\"fetch_failed\""), "{json}");
    let back: NbError = serde_json::from_str(&json).unwrap();
    assert_eq!(back, err);
}
