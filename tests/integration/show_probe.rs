//! Regression tests for the show probe: native textual
//! classification by extension, with a typed error variant for
//! non-textual targets.
//!
//! `NbClient::show_note` classifies the resolved path natively: folders
//! and non-textual extensions yield
//! [`NbError::UnsupportedShowTarget`] carrying the `actual_type`
//! (extension or `"folder"`); missing selectors fall through to the
//! typed [`NbError::NotFound`] with the qualified selector verbatim.
//!
//! See `nb-api:proposals/add-0-2-0-foundation/specifications/13`
//! (public-api-surface specification) and
//! `nb-api:proposals/add-0-2-0-foundation/designs/2` design note D4.

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NbError};

use crate::common::with_isolated_env;

fn show_text(note: &nb_api::ShowNote) -> String {
    note.source.clone()
}

/// Add a note with an explicit extension to the fixture's notebook.
///
/// Hermetic (all platforms): goes through the native transaction
/// pipeline with an explicit `<title>.<extension>` path, so the
/// note lands in `.index` with numeric id 1 like the old
/// `nb add --type` setup did — without spawning `nb`.
async fn add_note_with_type(
    client: &nb_api::NbClient,
    title: &str,
    content: &str,
    extension: &str,
) {
    let mut tx = client.transaction(None).await.expect("tx");
    tx.add_note(&format!("{title}.{extension}"), Some(title), content, &[])
        .unwrap();
    tx.commit().await.expect("commit");
}

// Hermetic (`NbTestEnv::new_hermetic()`, all platforms): setup and
// reads are fully native, so the pre-0.5.0 Unix gate (nb 7.24.0
// qualified-selector `[[ =~ ]]` regex failing under Git Bash on
// Windows, see todos/api/9) is gone with the `nb` dependency.
#[tokio::test]
async fn show_accepts_md_extension() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        client
            .add_note(Some("alpha"), "hello md", &[], None, None)
            .await
            .expect("add .md note");

        let output = show_text(
            &client.show_note("1", None).await.expect("show .md note"),
        );
        assert!(
            output.contains("hello md"),
            "show output missing content: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_txt_extension() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "beta", "hello txt", "txt").await;

        let output = show_text(
            &client.show_note("1", None).await.expect("show .txt note"),
        );
        assert!(
            output.contains("hello txt"),
            "show output missing content: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_org_extension_via_direct_seed() {
    // Native read compatibility: pre-existing `.org` files open by
    // path like any other text (native classifier marks them
    // textual; the read path retries unsupported structured
    // formats as Note). Seeded by direct write — the transaction
    // pipeline refuses `.org` at commit time (see the
    // commit-refusal test below), so direct seeding is the only
    // way to exercise the read side. Mirrors the pinned battery's
    // `noorg.org → Path` case in `native_reads.rs`.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        std::fs::write(
            env.nb_dir().join(env.notebook()).join("gamma.org"),
            "# gamma\nhello org\n",
        )
        .expect("seed .org file");

        let output = show_text(
            &client
                .show_note("gamma.org", None)
                .await
                .expect("show .org"),
        );
        assert!(
            output.contains("hello org"),
            "show .org output missing content: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn commit_refuses_org_extension_as_unsupported_format() {
    // Native write refusal (distinct from read compatibility
    // above): the transaction pipeline rejects recognized-yet-
    // unparseable formats at commit time with
    // `UnsupportedDocumentFormat` (P3+ roadmap in
    // `src/parser/dispatch.rs`: Org, AsciiDoc, LaTeX land as
    // separate parser modules). The `.org` note never lands, so
    // there is nothing to show.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note("gamma.org", Some("gamma"), "hello org", &[])
            .unwrap();
        let err = format!("{:?}", tx.commit().await.expect_err("org refused"));
        assert!(
            err.contains("UnsupportedDocumentFormat")
                || err.contains("unsupported document format"),
            "expected format refusal, got: {err:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_text_extension() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "delta", "hello text", "text").await;

        let output = show_text(
            &client.show_note("1", None).await.expect("show .text note"),
        );
        assert!(
            output.contains("hello text"),
            "show output missing content: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_todo_via_md_extension() {
    // `*.todo.md` todo files are textual: the native classifier
    // resolves the multi-dot `todo.md` suffix to the todo kind.
    // This test verifies the API accepts todos independently of
    // any external reporting.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        client
            .add_todo("task one", None, &[], &[], None, None)
            .await
            .expect("add todo");

        let output =
            show_text(&client.show_note("1", None).await.expect("show todo"));
        assert!(
            output.contains("task one"),
            "show output missing todo title: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_source_data_markup_extensions() {
    // Source, data, and markup extensions (`json`, `py`, `rs`,
    // `yaml`, `csv`, etc.) are textual and must be accepted by
    // `show`. The native classifier carries the extension table, so
    // unrecognized-but-harmless suffixes fall through to the
    // Markdown-note fallback.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "jsonnote", "{\"k\":\"v\"}", "json").await;
        add_note_with_type(&client, "pynote", "def f(): pass", "py").await;
        add_note_with_type(&client, "rsnote", "fn main() {}", "rs").await;
        add_note_with_type(&client, "yamlnote", "k: v", "yaml").await;
        add_note_with_type(&client, "csvnote", "a,b,c", "csv").await;

        let json_out =
            show_text(&client.show_note("1", None).await.expect("show .json"));
        assert!(
            json_out.contains("\"k\":\"v\""),
            "json output: {json_out:?}"
        );

        let py_out =
            show_text(&client.show_note("2", None).await.expect("show .py"));
        assert!(py_out.contains("def f()"), "py output: {py_out:?}");

        let rs_out =
            show_text(&client.show_note("3", None).await.expect("show .rs"));
        assert!(rs_out.contains("fn main()"), "rs output: {rs_out:?}");

        let yaml_out =
            show_text(&client.show_note("4", None).await.expect("show .yaml"));
        assert!(yaml_out.contains("k: v"), "yaml output: {yaml_out:?}");

        let csv_out =
            show_text(&client.show_note("5", None).await.expect("show .csv"));
        assert!(csv_out.contains("a,b,c"), "csv output: {csv_out:?}");
    })
    .await;
}

#[tokio::test]
async fn show_accepts_uppercase_extension_via_native_classification() {
    // The native classifier matches extensions ASCII
    // case-insensitively: an uppercase extension (e.g. `.MD`) is
    // still text, with no case-normalized whitelist to maintain.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "uppermd", "uppercase content", "MD")
            .await;

        let output =
            show_text(&client.show_note("1", None).await.expect("show .MD"));
        assert!(
            output.contains("uppercase content"),
            "show .MD output: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_accepts_extensionless_file() {
    // Extensionless files are text by default under the native
    // classifier (no recognized suffix falls through to the
    // Markdown-note fallback).
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        // Write an extensionless file directly into the notebook
        // dir. The transaction pipeline requires an extension, so
        // direct write is the canonical way to create an
        // extensionless item.
        let note_path = env.nb_dir().join(env.notebook()).join("extless");
        std::fs::write(&note_path, b"extensionless content\n")
            .expect("write extensionless file");

        let output = show_text(
            &client
                .show_note("extless", None)
                .await
                .expect("show extensionless"),
        );
        assert!(
            output.contains("extensionless content"),
            "show extless output: {output:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn show_rejects_audio_extension() {
    // Audio files are non-textual per `nb`'s classification.
    // The semantic check rejects them with `actual_type` equal
    // to the `nb`-reported extension. This is the canonical
    // "non-textual extension rejected" path; `.zip` is exercised
    // in a separate test for the same reason.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "mp3file", "x", "mp3").await;

        let result = client.show_note("1", None).await;
        match result {
            Err(NbError::UnsupportedShowTarget { actual_type, .. }) => {
                assert_eq!(
                    actual_type, "mp3",
                    "expected actual_type=mp3, got {actual_type:?}"
                );
            }
            other => {
                panic!("expected UnsupportedShowTarget {{ actual_type: \"mp3\" }}, got: {other:?}")
            }
        }
    })
    .await;
}

#[tokio::test]
async fn show_rejects_zip_extension() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        add_note_with_type(&client, "epsilon", "x", "zip").await;

        let result = client.show_note("1", None).await;
        match result {
            Err(NbError::UnsupportedShowTarget { actual_type, .. }) => {
                assert_eq!(
                    actual_type, "zip",
                    "expected actual_type=zip, got {actual_type:?}"
                );
            }
            other => {
                panic!("expected UnsupportedShowTarget {{ actual_type: \"zip\" }}, got: {other:?}")
            }
        }
    })
    .await;
}

#[tokio::test]
async fn show_rejects_folder_selector() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        client
            .add_folder("subfolder", None)
            .await
            .expect("create folder");

        let result = client.show_note("subfolder", None).await;
        match result {
            Err(NbError::UnsupportedShowTarget { actual_type, .. }) => {
                assert_eq!(
                    actual_type, "folder",
                    "expected actual_type=folder, got {actual_type:?}"
                );
            }
            other => panic!(
                "expected UnsupportedShowTarget {{ actual_type: \"folder\" }}, got: {other:?}"
            ),
        }
    })
    .await;
}

#[tokio::test]
async fn show_probe_failure_falls_through_to_command_failed() {
    // When the `--type` probe itself fails (selector not found),
    // the show method MUST fall through to the original read so
    // the existing missing-selector diagnostic is preserved. The
    // probe error MUST NOT be substituted with UnsupportedShowTarget.
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        let result = client.show_note("does-not-exist", None).await;
        match result {
            // Genuine `nb` selector
            // absence is now surfaced as typed `NbError::NotFound`,
            // not `CommandFailed`. The selector field carries the
            // original `<notebook>:id` selector string.
            Err(NbError::NotFound { selector }) => {
                assert!(
                    selector.contains("does-not-exist"),
                    "expected missing-selector diagnostic in NotFound, got: {selector:?}"
                );
            }
            Err(NbError::UnsupportedShowTarget { actual_type, .. }) => {
                panic!(
                    "probe failure must not be substituted with UnsupportedShowTarget; got actual_type={actual_type:?}"
                );
            }
            other => panic!("expected NotFound for missing selector, got: {other:?}"),
        }
    })
    .await;
}

/// Sanity: a single sweep with mixed textual + non-textual members
/// confirms ordering and that classification is consistent across
/// items. The per-extension focused tests above cover each member
/// in isolation; this one confirms classification stays cheap as
/// the notebook grows.
#[tokio::test]
async fn show_probe_sweep_over_mixed_items() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        let alpha = client
            .add_note(Some("alpha"), "alpha body", &[], None, None)
            .await
            .expect("add .md");
        let alpha_path = alpha.ops[0].path.as_deref().expect("alpha path");
        add_note_with_type(&client, "beta", "beta body", "txt").await;
        add_note_with_type(&client, "gamma", "gamma body", "zip").await;

        let ok = show_text(
            &client.show_note(alpha_path, None).await.expect("show .md"),
        );
        assert!(ok.contains("alpha body"));
        let ok = show_text(
            &client.show_note("beta.txt", None).await.expect("show .txt"),
        );
        assert!(ok.contains("beta body"));

        let err = client
            .show_note("gamma.zip", None)
            .await
            .expect_err("show .zip must reject");
        match err {
            NbError::UnsupportedShowTarget { actual_type, .. } => {
                assert_eq!(actual_type, "zip");
            },
            other => panic!("expected UnsupportedShowTarget, got: {other:?}"),
        }
    })
    .await;
}

// ---------- narrow error mapping for show_note / check_notebook ----------

/// `show_note` with a missing id surfaces typed `NotFound`. The
/// `selector` field carries the original resolved selector
/// (e.g., `home:does-not-exist`) verbatim — without any
/// decorative verb suffix added by the client. Under the
/// previous implementation the selector was rewritten
/// as `format!("{} show", selector)` (e.g.,
/// `home:does-not-exist show`), which leaked the subcommand
/// into the diagnostic.
#[tokio::test]
async fn show_note_missing_selector_notfound_carries_qualified_id_verbatim() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        let result = client.show_note("does-not-exist", None).await;
        match result {
            Err(NbError::NotFound { selector }) => {
                let expected = format!("{}:does-not-exist", env.notebook());
                assert_eq!(
                    selector, expected,
                    "NotFound.selector must carry the original \
                     `<notebook>:<id>` string verbatim; got: {selector:?}"
                );
                // The previous bug suffix " show" must NOT be
                // present under any conditions.
                assert!(
                    !selector.ends_with(" show"),
                    "NotFound.selector must not contain a decorative \
                     verb suffix; got: {selector:?}"
                );
            },
            other => panic!(
                "expected NotFound for missing selector, got: {other:?}"
            ),
        }
    })
    .await;
}

/// When `show_note` is called with an explicit notebook that
/// does not exist, reads never create notebooks: the missing
/// notebook is terminal `NotFound` carrying the qualified
/// selector, regardless of `create_notebook`.
#[tokio::test]
async fn show_note_nonexistent_notebook_returns_not_found_when_create_disabled()
 {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        // Pass an explicit notebook name that is not registered
        // with the test fixture.
        let result = client
            .show_note("anything", Some("nonexistent-notebook-for-absence-mapping"))
            .await;
        match result {
            Err(NbError::NotFound { selector }) => {
                assert_eq!(
                    selector,
                    "nonexistent-notebook-for-absence-mapping:",
                    "unexpected selector: {selector:?}"
                );
            }
            Err(other) => panic!("expected NotFound for missing notebook, got: {other:?}"),
            Ok(s) => panic!(
                "expected NotFound for missing notebook, got Ok with content: {s:?}"
            ),
        }
        assert!(
            !env.nb_dir().join("nonexistent-notebook-for-absence-mapping").exists(),
            "reads must not create notebooks"
        );
    })
    .await;
}

/// Qualified-selector path (`<notebook>:<item>`) calls
/// `ensure_existing_notebook`, which propagates typed
/// `NbError::NotFound` verbatim rather than converting to
/// `ValidationError`. Notebook-field validation:
/// the typed `NotFound` was erased to `ValidationError` at the
/// qualified-selector boundary under the previous
/// implementation, losing the variant distinction.
#[tokio::test]
async fn show_note_qualified_selector_nonexistent_notebook_propagates_typed_not_found()
 {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        // `<nonexistent-notebook>:any-item` exercises the
        // qualified-selector path: `parse_qualified_selector`
        // returns Some(("nonexistent-notebook", "any-item")),
        // and `ensure_existing_notebook("nonexistent-notebook")`
        // is called. Under the corrected rework, the typed
        // `NotFound` propagates to the caller as typed
        // NotFound, not as ValidationError or CommandFailed.
        let result = client
            .show_note("nonexistent-notebook-for-absence-mapping:item", None)
            .await;
        match result {
            Err(NbError::NotFound { selector }) => {
                // The selector carries the notebook name with a
                // trailing colon (the shape produced by
                // `check_notebook`'s notebook probe). It
                // identifies the missing notebook without
                // conflating with the path component of the
                // user's qualified selector.
                assert_eq!(
                    selector, "nonexistent-notebook-for-absence-mapping:",
                    "NotFound.selector must carry the missing notebook \
                     identifier with trailing colon (check_notebook's \
                     pinned shape)"
                );
            }
            Err(NbError::ValidationError { reason, .. }) => panic!(
                "qualified-selector path must propagate typed NotFound, \
                 not erase to ValidationError: got reason={reason:?}"
            ),
            Err(NbError::CommandFailed { stderr, .. }) => panic!(
                "qualified-selector path must map to typed NotFound, \
                 not surface raw CommandFailed: stderr={stderr:?}"
            ),
            Err(other) => panic!("expected typed NotFound for qualified selector, got: {other:?}"),
            Ok(_) => panic!("qualified-selector notebook absence must not return Ok"),
        }
    })
    .await;
}

// ---------- show_notebook_path without NB_DIR ----------
//
// Native contract: path queries never spawn `nb`. With `NB_DIR`
// unset, resolution falls back to the default store; a notebook
// absent there reports typed `NotFound`, never a refusal.

#[tokio::test]
async fn show_notebook_path_without_nb_dir_uses_default_store() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        // Drop NB_DIR so resolution falls back to the default
        // store: no refusal, no shell-out to the CLI. Restored by
        // the harness on exit.
        // SAFETY: serialized by ENV_LOCK; restored on drop.
        unsafe { std::env::remove_var("NB_DIR") };
        std::fs::create_dir_all(env.home_dir().join(".nb"))
            .expect("default store exists");
        let client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            ..Config::default()
        })
        .expect("client construction");

        let err = client
            .show_notebook_path(Some(env.notebook()))
            .await
            .expect_err("notebook is absent from the default store");
        match err {
            NbError::NotFound { .. } => {},
            other => {
                panic!("expected NotFound, got: {other:?}");
            },
        }
    })
    .await;
}
