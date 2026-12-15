//! Detailed task listing (`list_tasks_detailed` / `TaskEntry`):
//! text+state carriage, byte-scan parity with the typed listing,
//! snapshot fingerprint staleness, and whole-file UTF-8 discipline.
//!
//! Hermetic on all platforms: fixtures are `new_hermetic()` and
//! corpus files are written directly into the fixture notebook
//! (scope listing reads the worktree), so edge-shaped lines and
//! malformed bytes are under exact test control.

use std::fs;
use std::path::Path;

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NbError, TaskStatus};

use crate::common::with_isolated_env;

fn config_for(env: &NbTestEnv) -> Config {
    Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        ..Config::default()
    }
}

fn notebook_root(env: &NbTestEnv) -> std::path::PathBuf {
    env.nb_dir().join(env.notebook())
}

fn write_todo(root: &Path, rel: &str, bytes: &[u8]) {
    let abs = root.join(rel);
    if let Some(parent) = abs.parent() {
        fs::create_dir_all(parent).expect("create corpus folder");
    }
    fs::write(&abs, bytes).expect("write corpus todo");
}

const EDGE_CORPUS: &[u8] = concat!(
    "- [ ] Buy milk\r\n",
    "- [x] Done thing\n",
    "- [X] Also done\n",
    "- [ ]\n",
    "- [ ]  double spaced\n",
    "  - [ ] indented not counted\n",
    "plain prose\n",
    "- [ ]last adjacent\n",
)
.as_bytes();

#[tokio::test]
async fn detailed_carries_text_state_and_matches_typed_filters() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let root = notebook_root(&env);
        write_todo(&root, "chores.todo.md", EDGE_CORPUS);
        let client = NbClient::new(&config_for(&env)).expect("client");

        let detailed = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("detailed listing");
        let texts: Vec<(&str, TaskStatus)> = detailed
            .iter()
            .map(|e| (e.text.as_str(), e.state))
            .collect();
        assert_eq!(
            texts,
            vec![
                ("Buy milk", TaskStatus::Open),
                ("Done thing", TaskStatus::Closed),
                ("Also done", TaskStatus::Closed),
                ("", TaskStatus::Open),
                (" double spaced", TaskStatus::Open),
                ("last adjacent", TaskStatus::Open),
            ],
            "detailed texts/states: {detailed:?}"
        );
        // Ordinals are 1-based in file order (indented line skipped).
        for (i, entry) in detailed.iter().enumerate() {
            assert!(
                entry.selector.ends_with(&format!("#task-{}", i + 1)),
                "selector ordinal: {}",
                entry.selector
            );
            assert_eq!(entry.path, "chores.todo.md");
        }
        // One fingerprint per file revision, stable across listings.
        let fp = detailed[0].fingerprint.clone();
        assert!(detailed.iter().all(|e| e.fingerprint == fp));
        let again = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("relist");
        assert_eq!(
            again[0].fingerprint, fp,
            "unchanged file, same fingerprint"
        );
        // Byte-exact domain pin: reported hash equals BLAKE3 of the
        // exact corpus bytes (CRLF, prose, and indented lines
        // included) — item-only or document-body hashing would differ.
        let expected = format!("b3:{}", blake3::hash(EDGE_CORPUS).to_hex());
        assert_eq!(
            fp.to_string(),
            expected,
            "fingerprint must be BLAKE3 of exact file bytes"
        );

        // Parity via separate typed filter calls (unfiltered typed
        // entries carry no state).
        let typed_open = client
            .list_tasks_typed(None, Some(TaskStatus::Open), false, None)
            .await
            .expect("typed open");
        let typed_closed = client
            .list_tasks_typed(None, Some(TaskStatus::Closed), false, None)
            .await
            .expect("typed closed");
        let detailed_open: Vec<&str> = detailed
            .iter()
            .filter(|e| e.state == TaskStatus::Open)
            .map(|e| e.selector.as_str())
            .collect();
        let detailed_closed: Vec<&str> = detailed
            .iter()
            .filter(|e| e.state == TaskStatus::Closed)
            .map(|e| e.selector.as_str())
            .collect();
        assert_eq!(
            detailed_open,
            typed_open
                .iter()
                .map(|e| e.selector.as_str())
                .collect::<Vec<_>>(),
            "open partition matches typed Open filter (with ordinal gaps)"
        );
        assert_eq!(
            detailed_closed,
            typed_closed
                .iter()
                .map(|e| e.selector.as_str())
                .collect::<Vec<_>>(),
            "closed partition matches typed Closed filter"
        );
        // Filtered detailed listings agree with their partitions.
        let open_only = client
            .list_tasks_detailed(None, Some(TaskStatus::Open), false, None)
            .await
            .expect("detailed open");
        assert_eq!(
            open_only
                .iter()
                .map(|e| e.selector.as_str())
                .collect::<Vec<_>>(),
            detailed_open
        );

        // Unfiltered typed count agrees (indented line not counted).
        let typed_all = client
            .list_tasks_typed(None, None, false, None)
            .await
            .expect("typed all");
        assert_eq!(typed_all.len(), detailed.len());
    })
    .await;
}

#[tokio::test]
async fn snapshot_fingerprint_detects_staleness() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let root = notebook_root(&env);
        write_todo(&root, "snap.todo.md", b"- [ ] before\n");
        let client = NbClient::new(&config_for(&env)).expect("client");
        let first = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("first listing");
        write_todo(&root, "snap.todo.md", b"- [x] before\n");
        let second = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("second listing");
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_ne!(
            first[0].fingerprint, second[0].fingerprint,
            "state toggle must be fingerprint-visible (byte-exact)"
        );
        assert_eq!(first[0].state, TaskStatus::Open);
        assert_eq!(second[0].state, TaskStatus::Closed);

        // Title/prose-only edit: emitted text/state unchanged, but
        // the byte-exact fingerprint must still move (the disclosed
        // domain difference from document-body hashing).
        write_todo(&root, "snap.todo.md", b"# Title one\n- [x] before\n");
        let titled = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("titled listing");
        write_todo(&root, "snap.todo.md", b"# Title two\n- [x] before\n");
        let retitled = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("retitled listing");
        assert_eq!(titled[0].text, retitled[0].text);
        assert_eq!(titled[0].state, retitled[0].state);
        assert_ne!(
            titled[0].fingerprint, retitled[0].fingerprint,
            "prose-only edit must be fingerprint-visible (byte-exact domain)"
        );
        assert_ne!(titled[0].fingerprint, second[0].fingerprint);
    })
    .await;
}

#[tokio::test]
async fn malformed_item_payload_counts_typed_but_fails_detailed() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let root = notebook_root(&env);
        write_todo(&root, "bad-item.todo.md", b"- [ ] ok\n- [ ] \xffbad\n");
        let client = NbClient::new(&config_for(&env)).expect("client");

        let typed = client
            .list_tasks_typed(None, None, false, None)
            .await
            .expect("typed listing keeps byte-based counting");
        assert_eq!(
            typed.len(),
            2,
            "malformed payload still counts typed: {typed:?}"
        );
        assert!(typed[1].selector.ends_with("#task-2"));

        let detailed =
            client.list_tasks_detailed(None, None, false, None).await;
        match detailed {
            Err(NbError::NonUtf8 {
                selector,
                path,
                kind,
                ..
            }) => {
                assert_eq!(path, "bad-item.todo.md");
                assert_eq!(kind, "todo");
                assert!(
                    selector.contains("bad-item.todo.md"),
                    "selector must identify the failing container: {selector}"
                );
            },
            other => panic!("detailed must fail typed NonUtf8, got {other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn malformed_non_task_prose_fails_detailed_only() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let root = notebook_root(&env);
        write_todo(
            &root,
            "bad-prose.todo.md",
            b"# Heading \xff prose\n- [ ] fine\n",
        );
        let client = NbClient::new(&config_for(&env)).expect("client");

        let typed = client
            .list_tasks_typed(None, None, false, None)
            .await
            .expect("typed listing unaffected by prose bytes");
        assert_eq!(typed.len(), 1, "{typed:?}");

        let detailed =
            client.list_tasks_detailed(None, None, false, None).await;
        match detailed {
            Err(NbError::NonUtf8 {
                selector,
                path,
                kind,
                ..
            }) => {
                assert_eq!(path, "bad-prose.todo.md");
                assert_eq!(kind, "todo");
                assert!(
                    selector.contains("bad-prose.todo.md"),
                    "selector must identify the failing container: {selector}"
                );
            },
            other => {
                panic!(
                    "whole-file validation must fail detailed, got {other:?}"
                )
            },
        }
    })
    .await;
}

#[tokio::test]
async fn scope_recursion_and_missing_scope_match_typed() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        // Empty scope: empty vec, not an error.
        let empty = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("empty detailed");
        assert!(empty.is_empty());

        let root = notebook_root(&env);
        write_todo(&root, "root.todo.md", b"- [ ] root item\n");
        write_todo(&root, "sub/deep.todo.md", b"- [x] deep item\n");

        let shallow = client
            .list_tasks_detailed(None, None, false, None)
            .await
            .expect("shallow");
        assert_eq!(shallow.len(), 1);
        assert_eq!(shallow[0].path, "root.todo.md");

        let recursive = client
            .list_tasks_detailed(None, None, true, None)
            .await
            .expect("recursive");
        assert_eq!(recursive.len(), 2, "{recursive:?}");

        let sub = client
            .list_tasks_detailed(Some("sub"), None, false, None)
            .await
            .expect("sub scope");
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].path, "sub/deep.todo.md");
        assert_eq!(sub[0].text, "deep item");
        assert_eq!(sub[0].state, TaskStatus::Closed);

        // Missing scope: NotFound parity with typed listing.
        let detailed_missing = client
            .list_tasks_detailed(Some("nope"), None, false, None)
            .await;
        assert!(
            matches!(detailed_missing, Err(NbError::NotFound { .. })),
            "detailed missing scope, got {detailed_missing:?}"
        );
        let typed_missing = client
            .list_tasks_typed(Some("nope"), None, false, None)
            .await;
        assert!(
            matches!(typed_missing, Err(NbError::NotFound { .. })),
            "typed missing scope, got {typed_missing:?}"
        );
    })
    .await;
}
