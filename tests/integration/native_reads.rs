//! Native read path: parity against the live `nb` CLI oracle,
//! plus a no-spawn proof and confinement coverage.
//!
//! The battery covers paths, numeric ids (root and
//! folder-qualified), exact titles, basenames, colliding folders,
//! missing selectors, canonical selectors, and the
//! line-level/source-bytes surfaces.

use nb_api::testing::NbTestEnv;
use nb_api::{NbClient, NbError, NoteTarget};

use crate::common::with_isolated_env;
use crate::native_reads_support::{config_for, quiesce, seed, tree_listing};

/// Native show battery with pinned expectations (no oracle): every
/// case asserts the exact native outcome — resolved path with
/// disk-equal bytes, terminal `NotFound`, folder/file refusal, or
/// non-UTF-8 refusal — plus the canonical-selector table and the
/// line/bytes surfaces. The live-`nb` agreement for these cases is
/// kept separately by the ignored `oracle_show_matches_live_nb`
/// twin (oracle set: extended profile only).
#[tokio::test]
async fn native_show_resolves_pinned_cases() {
    /// Pinned native outcome per case: the variant the spec
    /// requires (precedence table, confinement rules, strict
    /// text rule). `Ok` carries the resolved path. Provenance:
    /// paths follow the precedence table; title scope follows
    /// the md-only root-title rule; text classifications follow
    /// the strict rule documented in `seed`; each entry was
    /// verified against the agreed behavior (and the oracle twin
    /// keeps the live agreement).
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Expect {
        Path(&'static str),
        NotFound,
        UnsupportedDir,
        UnsupportedFile,
        NonUtf8,
    }

    fn pinned(id: &str, nb: &str) -> Expect {
        if let Some(rest) = id.strip_prefix(&format!("{nb}:")) {
            return match rest {
                "1" => Expect::Path("hello_title.md"),
                "work/1" => Expect::Path("work/a.md"),
                _ => panic!("unexpected qualified case {id:?}"),
            };
        }
        match id {
            "hello_title.md" => Expect::Path("hello_title.md"),
            "Hello Title" => Expect::Path("hello_title.md"),
            // `.txt` notes have no matchable title (md-only
            // title table, like `nb`): the path resolves below,
            // the title does not.
            "Notes" => Expect::NotFound,
            "Root Todo" => Expect::Path("rootodo.todo.md"),
            "[ ] Root Todo" => Expect::Path("rootodo.todo.md"),
            "Setext Title" => Expect::Path("setext.md"),
            "Front Matter" => Expect::Path("front.md"),
            "Mark Down" => Expect::Path("mark.markdown"),
            "Upper" => Expect::Path("upper.MD"),
            "Trail" => Expect::NotFound,
            // Trailing-space titles match trailing-space inputs
            // byte-exactly (same as `nb`).
            "Trail  " => Expect::Path("trail.md"),
            "No Org" => Expect::NotFound,
            // Path resolution is extension-agnostic (only title
            // matching is md-gated): the `.org` note opens by
            // path on both sides.
            "noorg.org" => Expect::Path("noorg.org"),
            "work/a.md" => Expect::Path("work/a.md"),
            // Step 3: no cross-folder basename search — a bare
            // basename resolves only as an existing root entry
            // (step 0). Both sides miss `a.md`.
            "a.md" => Expect::NotFound,
            // Step 2 is root-scope only: non-root titles never
            // match on either side; the exact path above does.
            "Work Note" => Expect::NotFound,
            "work/do_the_thing.todo.md" => {
                Expect::Path("work/do_the_thing.todo.md")
            },
            // Step 2 is root-scope only, including the
            // checkbox-stripped todo form.
            "Do the thing" => Expect::NotFound,
            "work/example.bookmark.md" => {
                Expect::Path("work/example.bookmark.md")
            },
            "todos" => Expect::UnsupportedDir,
            "work" => Expect::UnsupportedDir,
            "nope-missing.md" => Expect::NotFound,
            "../evil.md" | "C:/evil.md" => Expect::NotFound,
            "plain" => Expect::Path("plain"),
            "notes.txt" => Expect::Path("notes.txt"),
            "mystery.xyz" => Expect::Path("mystery.xyz"),
            // Unknown extensions consult the magic table, then
            // the strict text rule; only a text-classified file
            // with invalid UTF-8 refuses as NonUtf8 (utf16.txt:
            // `.txt` forces text, the BOM bytes are not UTF-8;
            // latin1.txt: high bytes classify as text like
            // `file`, but lone 0xe9 is not valid UTF-8).
            // Everything else binary is kind-refused instead.
            "blob.xyz" => Expect::UnsupportedFile,
            "fakepdf.xyz" => Expect::UnsupportedFile,
            "fakepng.xyz" => Expect::UnsupportedFile,
            "empty.xyz" => Expect::UnsupportedFile,
            "utf16.txt" => Expect::NonUtf8,
            "gif89a.xyz" => Expect::UnsupportedFile,
            "flac.xyz" => Expect::UnsupportedFile,
            "bzh.xyz" => Expect::UnsupportedFile,
            "riff.xyz" => Expect::UnsupportedFile,
            "id3.xyz" => Expect::Path("id3.xyz"),
            "mz.xyz" => Expect::Path("mz.xyz"),
            "del_nonl.xyz" => Expect::Path("del_nonl.xyz"),
            "del_nl.xyz" => Expect::UnsupportedFile,
            "onebyte.xyz" => Expect::UnsupportedFile,
            "latin1.xyz" => Expect::NonUtf8,
            _ => panic!("case {id:?} missing from the pinned table"),
        }
    }

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = env.nb_dir().join(env.notebook());
        seed(&client, &root).await;
        let nb = env.notebook();

        // Frozen battery: per-attempt quiesce plus snapshot, with
        // verification after the battery. A moving tree invalidates
        // that attempt instead of silently comparing across a
        // checkpoint; persistent movement fails loudly.
        let cases = vec![
            "hello_title.md".to_string(),
            format!("{nb}:1"),
            "Hello Title".to_string(),
            "Notes".to_string(),
            "Root Todo".to_string(),
            "[ ] Root Todo".to_string(),
            "Setext Title".to_string(),
            "Front Matter".to_string(),
            "Mark Down".to_string(),
            "Upper".to_string(),
            "Trail".to_string(),
            format!("Trail{}", "  "),
            "No Org".to_string(),
            "noorg.org".to_string(),
            "work/a.md".to_string(),
            format!("{nb}:work/1"),
            "a.md".to_string(),
            "Work Note".to_string(),
            "work/do_the_thing.todo.md".to_string(),
            "Do the thing".to_string(),
            "work/example.bookmark.md".to_string(),
            "todos".to_string(),
            "work".to_string(),
            "nope-missing.md".to_string(),
            "../evil.md".to_string(),
            "C:/evil.md".to_string(),
            "plain".to_string(),
            "notes.txt".to_string(),
            "mystery.xyz".to_string(),
            "blob.xyz".to_string(),
            "fakepdf.xyz".to_string(),
            "fakepng.xyz".to_string(),
            "empty.xyz".to_string(),
            "utf16.txt".to_string(),
            "gif89a.xyz".to_string(),
            "flac.xyz".to_string(),
            "bzh.xyz".to_string(),
            "riff.xyz".to_string(),
            "id3.xyz".to_string(),
            "mz.xyz".to_string(),
            "del_nonl.xyz".to_string(),
            "del_nl.xyz".to_string(),
            "onebyte.xyz".to_string(),
            "latin1.xyz".to_string(),
        ];
        for _ in 0..3u32 {
            let frozen = quiesce(&root);
            let mut outs = Vec::with_capacity(cases.len());
            for id in &cases {
                outs.push(client.show_note(id, None).await);
            }
            if tree_listing(&root).expect("oracle must read") != frozen {
                continue;
            }
            for (id, out) in cases.iter().zip(outs) {
                match (pinned(id, nb), out) {
                    (Expect::Path(want), Ok(shown)) => {
                        assert_eq!(shown.path, want, "path for {id:?}");
                        assert_eq!(
                            shown.source.as_bytes(),
                            std::fs::read(root.join(&shown.path))
                                .expect("read resolved file")
                                .as_slice(),
                            "source bytes mismatch for {id:?}"
                        );
                    },
                    (Expect::NotFound, Err(NbError::NotFound { .. })) => {},
                    (
                        Expect::UnsupportedDir,
                        Err(NbError::UnsupportedShowTarget {
                            actual_type,
                            ..
                        }),
                    ) => {
                        assert_eq!(actual_type, "folder", "{id:?}");
                        assert!(
                            root.join(id).is_dir(),
                            "{id:?} is not a directory"
                        );
                    },
                    (
                        Expect::UnsupportedFile,
                        Err(NbError::UnsupportedShowTarget {
                            actual_type,
                            ..
                        }),
                    ) => {
                        assert_ne!(actual_type, "folder", "{id:?}");
                        assert!(root.join(id).is_file(), "{id:?}");
                    },
                    (Expect::NonUtf8, Err(NbError::NonUtf8 { .. })) => {
                        let bytes = std::fs::read(root.join(id))
                            .expect("read refused file");
                        assert!(
                            std::str::from_utf8(&bytes).is_err(),
                            "{id:?} refuses as NonUtf8 but bytes are valid UTF-8"
                        );
                    },
                    (want, got) => {
                        panic!(
                            "case {id:?}: pinned {want:?}, native gave {got:?}"
                        );
                    },
                }
            }

            // Canonical selectors on slot-stable cases (transaction
            // order fixes root slots 1-7 and work slots 1-2; raw
            // files gain background-`nb` slots, so only these
            // inputs have deterministic expectations): numeric when
            // the slot round-trips, exact path otherwise.
            for (id, expected) in [
                ("hello_title.md", format!("{nb}:1")),
                ("Hello Title", format!("{nb}:1")),
                ("Root Todo", format!("{nb}:3")),
                ("Setext Title", format!("{nb}:4")),
                ("Front Matter", format!("{nb}:5")),
                ("Mark Down", format!("{nb}:6")),
                ("Upper", format!("{nb}:7")),
                ("notes.txt", format!("{nb}:2")),
                ("work/a.md", format!("{nb}:work/1")),
                (format!("{nb}:work/1").as_str(), format!("{nb}:work/1")),
                ("work/do_the_thing.todo.md", format!("{nb}:work/2")),
            ] {
                let shown = client
                    .show_note(id, None)
                    .await
                    .unwrap_or_else(|e| panic!("{id}: {e:?}"));
                assert_eq!(shown.selector, expected, "selector for {id:?}");
            }

            // Line-level and raw-bytes surfaces ride the same path.
            let target = NoteTarget::path("work/a.md");
            let lines = client
                .show_note_lines(target.clone(), None, None, None)
                .await
                .expect("lines surface");
            assert_eq!(lines.total_lines, 1, "{lines:?}");
            assert_eq!(lines.lines.len(), 1, "{lines:?}");
            assert!(lines.lines[0].text.contains("work body"), "{lines:?}");
            let hits = client
                .search_note_lines(target.clone(), "work", None)
                .await
                .expect("search surface");
            assert!(!hits.hits.is_empty(), "{hits:?}");
            assert_eq!(
                client
                    .read_note_source_bytes(
                        NoteTarget::path("work/a.md"),
                        None
                    )
                    .await
                    .expect("bytes surface")
                    .as_slice(),
                std::fs::read(root.join("work/a.md"))
                    .expect("read work note")
                    .as_slice(),
                "source bytes mismatch"
            );
            assert_eq!(
                tree_listing(&root).expect("oracle must read"),
                frozen,
                "tree moved during native battery"
            );
            return;
        }
        panic!("notebook tree would not settle across retries");
    })
    .await;
}
/// Oracle set: live-`nb` parity for the show battery. The battery
/// compares native resolution against the real CLI for the same
/// corpus; it runs only in the extended oracle profile (and fails
/// visibly when `nb` is missing). The default suite pins the same
/// behavior natively in `native_show_resolves_pinned_cases`.
#[ignore]
#[tokio::test]
async fn oracle_show_matches_live_nb() {
    use crate::native_reads_support::NbOracle;

    let env = NbTestEnv::new_nb_wrapper().expect("fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        let oracle = NbOracle::new(&env);
        let root = env.nb_dir().join(env.notebook());
        seed(&client, &root).await;
        let nb = env.notebook();

        // Frozen oracle: per-attempt quiesce plus snapshot, with
        // verification after each battery. A moving tree invalidates
        // that attempt instead of silently comparing across a
        // checkpoint; persistent movement fails loudly.
        let cases = vec![
            "hello_title.md".to_string(),
            format!("{nb}:1"),
            "Hello Title".to_string(),
            "Notes".to_string(),
            "Root Todo".to_string(),
            "[ ] Root Todo".to_string(),
            "Setext Title".to_string(),
            "Front Matter".to_string(),
            "Mark Down".to_string(),
            "Upper".to_string(),
            "Trail".to_string(),
            format!("Trail{}", "  "),
            "No Org".to_string(),
            "noorg.org".to_string(),
            "work/a.md".to_string(),
            format!("{nb}:work/1"),
            "a.md".to_string(),
            "Work Note".to_string(),
            "work/do_the_thing.todo.md".to_string(),
            "Do the thing".to_string(),
            "work/example.bookmark.md".to_string(),
            "todos".to_string(),
            "work".to_string(),
            "nope-missing.md".to_string(),
            "../evil.md".to_string(),
            "C:/evil.md".to_string(),
            "plain".to_string(),
            "notes.txt".to_string(),
            "mystery.xyz".to_string(),
            "blob.xyz".to_string(),
            "fakepdf.xyz".to_string(),
            "fakepng.xyz".to_string(),
            "empty.xyz".to_string(),
            "utf16.txt".to_string(),
            "gif89a.xyz".to_string(),
            "flac.xyz".to_string(),
            "bzh.xyz".to_string(),
            "riff.xyz".to_string(),
            "id3.xyz".to_string(),
            "mz.xyz".to_string(),
            "del_nonl.xyz".to_string(),
            "del_nl.xyz".to_string(),
            "onebyte.xyz".to_string(),
            "latin1.xyz".to_string(),
        ];
        for _ in 0..3u32 {
            // One oracle read as warmup: it triggers any pending
            // one-time `nb` reconciliation before the window opens.
            let _ = oracle.resolve_path("hello_title.md");
            let frozen = quiesce(&root);
            let mut outs = Vec::with_capacity(cases.len());
            for id in &cases {
                outs.push(client.show_note(id, None).await);
            }
            if tree_listing(&root).expect("oracle must read") != frozen {
                continue;
            }
            for (id, out) in cases.iter().zip(outs) {
                match out {
                    Ok(shown) => {
                        assert_eq!(
                            oracle.resolve_path(id),
                            Some(shown.path.clone()),
                            "oracle target mismatch for {id:?}"
                        );
                        assert!(
                            oracle.is_textual(id),
                            "oracle calls {id:?} non-text"
                        );
                        assert_eq!(
                            shown.source.as_bytes(),
                            std::fs::read(root.join(&shown.path))
                                .expect("read resolved file")
                                .as_slice(),
                            "source bytes mismatch for {id:?}"
                        );
                    },
                    Err(NbError::NotFound { .. }) => {
                        assert_eq!(
                            oracle.resolve_path(id),
                            None,
                            "oracle resolves {id:?}, native is NotFound"
                        );
                    },
                    Err(NbError::UnsupportedShowTarget {
                        actual_type,
                        ..
                    }) => {
                        // Folders: the input names a directory on
                        // disk (`nb --path`/`--type` disagree on
                        // folders, so the filesystem is the oracle).
                        // Non-text files: `nb` refuses the text type.
                        if actual_type == "folder" {
                            assert!(
                                root.join(id).is_dir(),
                                "{id:?} is not a directory"
                            );
                        } else {
                            assert!(
                                root.join(id).is_file(),
                                "{id:?} is not a file"
                            );
                            assert!(
                                !oracle.is_textual(id),
                                "oracle calls {id:?} text"
                            );
                        }
                    },
                    Err(NbError::NonUtf8 { .. }) => {
                        assert!(
                            oracle.resolve_path(id).is_some(),
                            "oracle misses {id:?}, native is NonUtf8"
                        );
                    },
                    Err(other) => {
                        panic!("unexpected variant for {id:?}: {other:?}")
                    },
                }
            }

            // Canonical selectors on representative cases: numeric
            // when the slot round-trips, exact path otherwise.
            // Canonical selectors on slot-stable cases (transaction
            // order fixes root slots 1-7 and work slots 1-2; raw
            // files gain background-`nb` slots, so only these
            // inputs have deterministic expectations): numeric when
            // the slot round-trips, exact path otherwise.
            for (id, expected) in [
                ("hello_title.md", format!("{nb}:1")),
                ("Hello Title", format!("{nb}:1")),
                ("Root Todo", format!("{nb}:3")),
                ("Setext Title", format!("{nb}:4")),
                ("Front Matter", format!("{nb}:5")),
                ("Mark Down", format!("{nb}:6")),
                ("Upper", format!("{nb}:7")),
                ("notes.txt", format!("{nb}:2")),
                ("work/a.md", format!("{nb}:work/1")),
                (format!("{nb}:work/1").as_str(), format!("{nb}:work/1")),
                ("work/do_the_thing.todo.md", format!("{nb}:work/2")),
            ] {
                let shown = client
                    .show_note(id, None)
                    .await
                    .unwrap_or_else(|e| panic!("{id}: {e:?}"));
                assert_eq!(shown.selector, expected, "selector for {id:?}");
            }

            // Line-level and raw-bytes surfaces ride the same path.
            let target = NoteTarget::path("work/a.md");
            let lines = client
                .show_note_lines(target.clone(), None, None, None)
                .await
                .expect("lines surface");
            assert_eq!(lines.total_lines, 1, "{lines:?}");
            assert_eq!(lines.lines.len(), 1, "{lines:?}");
            assert!(lines.lines[0].text.contains("work body"), "{lines:?}");
            let hits = client
                .search_note_lines(target.clone(), "work", None)
                .await
                .expect("search surface");
            assert!(!hits.hits.is_empty(), "{hits:?}");
            assert_eq!(
                client
                    .read_note_source_bytes(
                        NoteTarget::path("work/a.md"),
                        None
                    )
                    .await
                    .expect("bytes surface")
                    .as_slice(),
                std::fs::read(root.join("work/a.md"))
                    .expect("read work note")
                    .as_slice(),
                "source bytes mismatch"
            );
            assert_eq!(
                tree_listing(&root).expect("oracle must read"),
                frozen,
                "tree moved during native battery"
            );
            return;
        }
        panic!("notebook tree would not settle across retries");
    })
    .await;
}

/// No `nb` subprocess may spawn on the native path: the shim logs
/// every invocation to a file and fails, so an empty log plus
/// successful reads proves zero spawns. A frozen tree hash before
/// and after proves no background checkpoint moved the comparison.
///
/// Unix-only: relies on a `sh` counting shim on `PATH`.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn native_show_spawns_no_nb() {
    use std::os::unix::fs::PermissionsExt;

    use crate::common::{EnvSnapshot, lock_env};

    let env = NbTestEnv::new_nb_wrapper().expect("fixture");
    // Seed before poisoning `PATH` (transactions never spawn `nb`).
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        let root = env.nb_dir().join(env.notebook());
        seed(&client, &root).await;
    })
    .await;

    let root = env.nb_dir().join(env.notebook());
    // Frozen oracle: quiesce background checkpoints from seeding,
    // then require the content hash unchanged after the run.
    let frozen = quiesce(&root);

    let _guard = lock_env();
    let _snap = EnvSnapshot::capture(&["NB_DIR", "HOME", "PATH"]);
    let dir = env.nb_dir().join("deadbin");
    std::fs::create_dir_all(&dir).expect("deadbin");
    let log = dir.join("calls.log");
    let shim = dir.join("nb");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\nexit 1\n",
            log.display()
        ),
    )
    .expect("write shim");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
        .expect("chmod shim");
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut new_path = dir.into_os_string();
    new_path.push(":");
    new_path.push(path_var);
    // SAFETY: serialized by ENV_LOCK; restored by `_snap` on drop.
    unsafe { std::env::set_var("PATH", new_path) };
    unsafe { std::env::set_var("NB_DIR", env.nb_dir()) };
    unsafe { std::env::set_var("HOME", env.home_dir()) };

    let native = NbClient::new(&config_for(&env)).expect("native");
    let nb = env.notebook();
    let root_one = format!("{nb}:1");
    // All four read surfaces, Selector and Path targets: every
    // success below proves its path spawned zero `nb` processes,
    // since any spawn is recorded in the counter log and fails.
    for id in [
        "hello_title.md",
        "Hello Title",
        "work/a.md",
        "work/do_the_thing.todo.md",
        root_one.as_str(),
        "plain",
    ] {
        let shown = native
            .show_note(id, None)
            .await
            .expect("native show must succeed with dead nb");
        assert!(!shown.path.is_empty(), "empty path for {id:?}");
        for target in [
            NoteTarget::selector(id),
            NoteTarget::path(shown.path.as_str()),
        ] {
            native
                .show_note_lines(target.clone(), Some(1), Some(10), None)
                .await
                .expect("native lines must succeed with dead nb");
            native
                .search_note_lines(target.clone(), "body", None)
                .await
                .expect("native search must succeed with dead nb");
            native
                .read_note_source_bytes(target, None)
                .await
                .expect("native bytes must succeed with dead nb");
        }
    }
    // Folders and missing selectors stay typed without spawns.
    let err = format!(
        "{:?}",
        native
            .show_note("todos", None)
            .await
            .expect_err("folder show")
    );
    assert!(err.contains("folder"), "{err:?}");
    let err = format!(
        "{:?}",
        native
            .show_note("nope-missing.md", None)
            .await
            .expect_err("missing show")
    );
    assert!(err.contains("NotFound"), "{err:?}");
    // The counter log must not exist: zero spawn attempts, not
    // merely zero successful spawns.
    assert!(
        !log.exists(),
        "native path spawned nb: {:?}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
    // The tree must not have moved under the comparison.
    assert_eq!(
        tree_listing(&root).expect("oracle must read"),
        frozen,
        "notebook tree moved during native reads"
    );
}

/// Intended native divergences from `nb` behavior (each is a
/// specified migration, not a differential case): Path targets are
/// exact-only, lookups never escape the notebook, and crafted
/// `.index` lines are dead slots.
#[tokio::test]
async fn native_path_exactness_and_confinement() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let native = NbClient::new(&config_for(&env)).expect("native");
        let root = env.nb_dir().join(env.notebook());
        seed(&native, &root).await;

        // A literal file named `7` beats numeric slot 7 (step 0).
        std::fs::write(root.join("7"), "lucky\n").expect("literal 7");
        let shown = native
            .show_note("7", None)
            .await
            .expect("literal 7 resolves");
        assert_eq!(shown.path, "7".to_string(), "{shown:?}");

        // `Path` never falls back to the numeric table: no file
        // named `1` exists, even though slot 1 is occupied (the
        // paired `nb` resolution lives in the ignored
        // `oracle_pairs_for_path_exactness` twin).
        let err = format!(
            "{:?}",
            native
                .read_note_source_bytes(NoteTarget::path("1"), None)
                .await
                .expect_err("path must be exact")
        );
        assert!(err.contains("NotFound"), "{err:?}");

        // `..` escapes are terminal `NotFound`, never resolved.
        // Absolute, drive-letter, and UNC forms are rejected the
        // same way on every platform.
        for evil in [
            "../evil.md",
            "work/../../evil.md",
            "..",
            "/evil.md",
            "C:/evil.md",
            "C:evil.md",
            "\\\\server\\share",
            "\\evil",
        ] {
            let err = format!(
                "{:?}",
                native
                    .show_note(evil, None)
                    .await
                    .expect_err("escape must not resolve")
            );
            assert!(err.contains("NotFound"), "{evil}: {err:?}");
            let err = format!(
                "{:?}",
                native
                    .read_note_source_bytes(NoteTarget::path(evil), None)
                    .await
                    .expect_err("escape must not read")
            );
            assert!(err.contains("NotFound"), "{evil}: {err:?}");
        }

        // A crafted `.index` line pointing outside the notebook is
        // a dead slot, not a traversal. Appended last, so its slot
        // is lines-count (slots before it stay valid).
        let index = root.join(".index");
        let mut text = std::fs::read_to_string(&index).expect("index");
        text.push_str("../evil.md\n");
        std::fs::write(&index, &text).expect("craft index");
        let slot = text.lines().count();
        let err = format!(
            "{:?}",
            native
                .show_note(&format!("{}:{slot}", env.notebook()), None)
                .await
                .expect_err("crafted slot is dead")
        );
        assert!(err.contains("NotFound"), "{err:?}");

        // A missing notebook is `NotFound` without creating it.
        let err = format!(
            "{:?}",
            native
                .show_note("whatever", Some("no-such-notebook"))
                .await
                .expect_err("missing notebook")
        );
        assert!(err.contains("NotFound"), "{err:?}");
        assert!(
            !env.nb_dir().join("no-such-notebook").exists(),
            "native reads must not create notebooks"
        );
    })
    .await;
}

/// Oracle set: the paired `nb` divergences for path exactness
/// above (numeric-looking paths and crafted dead slots). Runs
/// only in the extended oracle profile.
#[ignore]
#[tokio::test]
async fn oracle_pairs_for_path_exactness() {
    use crate::native_reads_support::NbOracle;

    let env = NbTestEnv::new_nb_wrapper().expect("fixture");
    with_isolated_env(&env, false, || async {
        let native = NbClient::new(&config_for(&env)).expect("native");
        let oracle = NbOracle::new(&env);
        let root = env.nb_dir().join(env.notebook());
        seed(&native, &root).await;

        std::fs::write(root.join("7"), "lucky\n").expect("literal 7");
        assert_eq!(
            oracle.resolve_path("1"),
            Some("hello_title.md".to_string()),
            "oracle resolves the numeric-looking path"
        );

        let index = root.join(".index");
        let mut text = std::fs::read_to_string(&index).expect("index");
        text.push_str("../evil.md\n");
        std::fs::write(&index, &text).expect("craft index");
        let slot = text.lines().count();
        assert!(
            !oracle.show_ok(&format!("{}:{slot}", env.notebook())),
            "nb must not resolve the escaping slot cleanly"
        );
    })
    .await;
}

/// Accepted native divergences with explicit oracle/native pairs:
/// duplicate titles are ambiguous, symlinks are never followed.
#[cfg(unix)]
#[tokio::test]
async fn native_divergence_pairs_are_explicit() {
    use std::os::unix::fs::symlink;

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let native = NbClient::new(&config_for(&env)).expect("native");
        let root = env.nb_dir().join(env.notebook());
        seed(&native, &root).await;

        // Duplicate root titles: native is ambiguous `NotFound`
        // (the `nb` resolution of one of them lives in the
        // ignored `oracle_pairs_for_documented_divergences` twin).
        std::fs::write(root.join("dup1.md"), "# Dup\none\n").expect("dup1");
        std::fs::write(root.join("dup2.md"), "# Dup\ntwo\n").expect("dup2");
        let err = format!(
            "{:?}",
            native.show_note("Dup", None).await.expect_err("ambiguous")
        );
        assert!(err.contains("NotFound"), "{err:?}");

        // Symlinks are never followed by native resolution.
        symlink("hello_title.md", root.join("link.md")).expect("link file");
        std::fs::create_dir(root.join("realdir")).expect("realdir");
        symlink("realdir", root.join("linkdir")).expect("link dir");
        for id in ["link.md", "linkdir"] {
            let err = format!(
                "{:?}",
                native.show_note(id, None).await.expect_err("symlink")
            );
            assert!(err.contains("NotFound"), "{id}: {err:?}");
        }

        // Ancestor symlinks never resolve: `linkdir/note.md`
        // through the symlinked `linkdir` is `NotFound` without
        // following the link, and the folder-qualified numeric form
        // is a dead slot for the same reason.
        std::fs::write(root.join("realdir/note.md"), "# Real\nbody\n")
            .expect("real note");
        for id in ["linkdir/note.md", "linkdir/1"] {
            let err = format!(
                "{:?}",
                native.show_note(id, None).await.expect_err("ancestor link")
            );
            assert!(err.contains("NotFound"), "{id}: {err:?}");
        }

        // A symlinked `.index` blinds numeric resolution only:
        // exact paths still resolve.
        let index = root.join(".index");
        let staged = root.join(".index.real");
        std::fs::rename(&index, &staged).expect("stage index");
        symlink(".index.real", &index).expect("link index");
        let err = format!(
            "{:?}",
            native.show_note("1", None).await.expect_err("linked index")
        );
        assert!(err.contains("NotFound"), "{err:?}");
        native
            .show_note("hello_title.md", None)
            .await
            .expect("exact paths do not need the index");
        std::fs::remove_file(&index).expect("unlink index");
        std::fs::rename(&staged, &index).expect("restore index");

        // Dead numeric slots fall through to the title table:
        // append a missing file as the last slot, then title a
        // note with that slot number.
        let mut text =
            std::fs::read_to_string(root.join(".index")).expect("read index");
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("missing.md\n");
        std::fs::write(root.join(".index"), &text).expect("craft slot");
        let slot = text.lines().count().to_string();
        std::fs::write(root.join("seven.md"), format!("# {slot}\nseven\n"))
            .expect("seven");
        let shown = native
            .show_note(&slot, None)
            .await
            .expect("dead slot falls through to title");
        assert_eq!(shown.path, "seven.md".to_string(), "{shown:?}");

        // A literal backslash is a normal filename character, never
        // a separator: `a\b` resolves as one component on Unix.
        std::fs::write(root.join("a\\b"), "backslash\n")
            .expect("backslash file");
        let shown = native
            .show_note("a\\b", None)
            .await
            .expect("literal backslash resolves");
        assert_eq!(shown.path, "a\\b".to_string(), "{shown:?}");
    })
    .await;
}

/// Oracle set: the paired `nb` behavior for the documented
/// divergences above (`nb` resolves one duplicate, follows file,
/// dir, and ancestor symlinks, reads through a linked index, and
/// misses dead slots). Runs only in the extended oracle profile.
#[cfg(unix)]
#[ignore]
#[tokio::test]
async fn oracle_pairs_for_documented_divergences() {
    use std::os::unix::fs::symlink;

    use crate::native_reads_support::NbOracle;

    let env = NbTestEnv::new_nb_wrapper().expect("fixture");
    with_isolated_env(&env, false, || async {
        let native = NbClient::new(&config_for(&env)).expect("native");
        let oracle = NbOracle::new(&env);
        let root = env.nb_dir().join(env.notebook());
        seed(&native, &root).await;

        std::fs::write(root.join("dup1.md"), "# Dup\none\n").expect("dup1");
        std::fs::write(root.join("dup2.md"), "# Dup\ntwo\n").expect("dup2");
        assert!(
            oracle.resolve_path("Dup").is_some(),
            "nb resolves one of the duplicates"
        );

        symlink("hello_title.md", root.join("link.md")).expect("link file");
        std::fs::create_dir(root.join("realdir")).expect("realdir");
        symlink("realdir", root.join("linkdir")).expect("link dir");
        assert!(
            oracle.resolve_path("link.md").is_some(),
            "nb follows file symlinks"
        );
        assert!(
            oracle.resolve_path("linkdir").is_some(),
            "nb exposes the symlinked dir"
        );
        assert!(oracle.show_ok("linkdir"), "nb renders the symlinked dir");

        std::fs::write(root.join("realdir/note.md"), "# Real\nbody\n")
            .expect("real note");
        assert!(
            oracle.resolve_path("linkdir/note.md").is_some(),
            "nb follows ancestor symlinks"
        );

        let index = root.join(".index");
        let staged = root.join(".index.real");
        std::fs::rename(&index, &staged).expect("stage index");
        symlink(".index.real", &index).expect("link index");
        assert_eq!(
            oracle.resolve_path("1"),
            Some("hello_title.md".to_string()),
            "nb reads through the linked index"
        );
        std::fs::remove_file(&index).expect("unlink index");
        std::fs::rename(&staged, &index).expect("restore index");

        let mut text =
            std::fs::read_to_string(root.join(".index")).expect("read index");
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("missing.md\n");
        std::fs::write(root.join(".index"), &text).expect("craft slot");
        let slot = text.lines().count().to_string();
        std::fs::write(root.join("seven.md"), format!("# {slot}\nseven\n"))
            .expect("seven");
        assert!(
            !oracle.show_ok(&slot),
            "nb must not resolve the dead slot cleanly"
        );
    })
    .await;
}
