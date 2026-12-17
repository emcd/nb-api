//! Opt-in URL import (`import_url`): loopback-server integration
//! tests. All servers are hermetic `127.0.0.1` listeners with
//! canned responses; no external network is touched. Deadline
//! and injected-resolver pins live in `src/fetch.rs` unit tests
//! (tiny injected budgets); size-cap pins here run at the real
//! 10 MiB production cap.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NbError};

use crate::common::with_isolated_env;

fn config_for(env: &NbTestEnv, access: bool) -> Config {
    Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: access,
        ..Config::default()
    }
}

fn notebook_root(env: &NbTestEnv) -> std::path::PathBuf {
    env.nb_dir().join(env.notebook())
}

fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out =
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("Connection: close\r\n\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Serve queued responses on sequential connections; returns
/// (port, hit count). Thread ends when the queue is exhausted.
fn serve_queue(
    responses: Vec<Vec<u8>>,
) -> (u16, Arc<AtomicUsize>, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let targets = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hits_thread = hits.clone();
    let targets_thread = targets.clone();
    std::thread::spawn(move || {
        for resp in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let mut seen: Vec<u8> = Vec::new();
            while seen.len() < 16384
                && !seen.windows(4).any(|w| w == b"\r\n\r\n")
            {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            hits_thread.fetch_add(1, Ordering::SeqCst);
            if let Ok(text) = std::str::from_utf8(&seen)
                && let Some(target) = text
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
            {
                targets_thread
                    .lock()
                    .expect("targets lock")
                    .push(target.to_string());
            }
            let _ = stream.write_all(&resp);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    (port, hits, targets)
}

/// Assert a bound listener accepts nothing within a short window.
fn assert_no_connection(listener: &TcpListener) {
    listener.set_nonblocking(true).expect("nonblocking");
    let deadline = std::time::Instant::now() + Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
        match listener.accept() {
            Ok(_) => panic!("unexpected connection accepted"),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            },
            Err(e) => panic!("accept error: {e}"),
        }
    }
}

#[tokio::test]
async fn optout_refuses_without_connection() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    with_isolated_env(&env, false, || async {
        // Default config: access_network inherits false.
        let mut config = config_for(&env, false);
        config.access_network = Config::default().access_network;
        let client = NbClient::new(&config).expect("client");
        let result = client
            .import_url(
                &format!("http://127.0.0.1:{port}/note.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        match result {
            Err(NbError::ValidationError { reason, .. }) => {
                assert!(reason.contains("access_network"), "{reason}");
            },
            other => panic!("expected opt-out ValidationError, got {other:?}"),
        }
        assert!(!notebook_root(&env).join("note.md").exists());
    })
    .await;
    assert_no_connection(&listener);
}

#[tokio::test]
async fn happy_path_derives_filename_and_outcome() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, hits, _targets) =
        serve_queue(vec![response("200 OK", &[], b"# Hello\nfetched body\n")]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let outcome = client
            .import_url(
                &format!("http://127.0.0.1:{port}/dir/note.md"),
                None,
                None,
                false,
                None,
            )
            .await
            .expect("url import succeeds");
        assert!(outcome.commit_created);
        assert_eq!(outcome.ops.len(), 1);
        assert_eq!(outcome.ops[0].path.as_deref(), Some("note.md"));
        assert_eq!(outcome.ops[0].numeric_id, Some(1));
        let content = fs::read_to_string(notebook_root(&env).join("note.md"))
            .expect("read note");
        assert_eq!(content, "# Hello\nfetched body\n");
    })
    .await;
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn override_wins_over_derived_name() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, _hits, _targets) =
        serve_queue(vec![response("200 OK", &[], b"body\n")]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let outcome = client
            .import_url(
                &format!("http://127.0.0.1:{port}/other.md"),
                None,
                Some("custom.md"),
                false,
                None,
            )
            .await
            .expect("override import succeeds");
        assert_eq!(outcome.ops[0].path.as_deref(), Some("custom.md"));
        assert!(notebook_root(&env).join("custom.md").is_file());
    })
    .await;
}

#[tokio::test]
async fn redirect_chain_relative_and_scheme_relative() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    // Port unknown until bind; build responses after serving port
    // by using a placeholder then patching? Instead serve with a
    // closure-free approach: bind is inside serve_queue, so use
    // absolute-path + relative forms that need no port knowledge,
    // plus scheme-relative built from a first probe bind.
    let probe = TcpListener::bind("127.0.0.1:0").expect("probe bind");
    let port = probe.local_addr().expect("addr").port();
    drop(probe);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("rebind");
    let hits = Arc::new(AtomicUsize::new(0));
    let targets = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let hits_thread = hits.clone();
    let targets_thread = targets.clone();
    let responses = vec![
        response("302 Found", &[("Location", "step2")], b""),
        response(
            "302 Found",
            &[("Location", &format!("//127.0.0.1:{port}/final.md"))],
            b"",
        ),
        response("200 OK", &[], b"redirected body\n"),
    ];
    std::thread::spawn(move || {
        for resp in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if let Ok(text) = std::str::from_utf8(&buf[..n])
                && let Some(target) = text
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
            {
                targets_thread
                    .lock()
                    .expect("targets lock")
                    .push(target.to_string());
            }
            hits_thread.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(&resp);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let outcome = client
            .import_url(
                &format!("http://127.0.0.1:{port}/start"),
                None,
                None,
                false,
                None,
            )
            .await
            .expect("redirect chain imports");
        assert_eq!(outcome.ops[0].path.as_deref(), Some("final.md"));
        let content = fs::read_to_string(notebook_root(&env).join("final.md"))
            .expect("read");
        assert_eq!(content, "redirected body\n");
    })
    .await;
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    assert_eq!(
        targets.lock().expect("targets lock").as_slice(),
        ["/start", "/step2", "/final.md"],
        "request paths must follow resolved redirect targets exactly"
    );
}

#[tokio::test]
async fn redirect_overflow_fails_typed() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let mut queue: Vec<Vec<u8>> = Vec::new();
    for _ in 0..7 {
        queue.push(response("302 Found", &[("Location", "/loop")], b""));
    }
    let (port, _hits, _targets) = serve_queue(queue);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let result = client
            .import_url(
                &format!("http://127.0.0.1:{port}/loop"),
                None,
                None,
                false,
                None,
            )
            .await;
        match result {
            Err(NbError::FetchFailed { reason, .. }) => {
                assert_eq!(reason, "too many redirects");
            },
            other => panic!("expected FetchFailed overflow, got {other:?}"),
        }
        assert!(!notebook_root(&env).join("loop").exists());
    })
    .await;
}

#[tokio::test]
async fn http_error_diagnostics_are_sanitized() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, _hits, _targets) =
        serve_queue(vec![response("404 Not Found", &[], b"nope")]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let result = client
            .import_url(
                &format!("http://127.0.0.1:{port}/secret-path.md?token=SECRETTOKEN123"),
                None,
                None,
                false,
                None,
            )
            .await;
        match result {
            Err(NbError::FetchFailed { url, reason }) => {
                assert_eq!(url, format!("http://127.0.0.1:{port}"));
                assert_eq!(reason, "http status 404");
                assert!(!format!("{url} {reason}").contains("SECRETTOKEN123"));
            }
            other => panic!("expected FetchFailed, got {other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn binary_body_and_collision_parity() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, _hits, _targets) = serve_queue(vec![
        response("200 OK", &[], &[0xff, 0xfe, 0x00]),
        response("200 OK", &[], b"good body\n"),
        response("200 OK", &[], b"good body\n"),
    ]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let binary = client
            .import_url(
                &format!("http://127.0.0.1:{port}/bin.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        match binary {
            Err(NbError::ValidationError { ref reason, .. })
                if reason.contains("binary refused") => {},
            other => panic!("expected binary ValidationError, got {other:?}"),
        }
        assert!(!notebook_root(&env).join("bin.md").exists());

        client
            .import_url(
                &format!("http://127.0.0.1:{port}/note.md"),
                None,
                None,
                false,
                None,
            )
            .await
            .expect("first import succeeds");
        let colliding = client
            .import_url(
                &format!("http://127.0.0.1:{port}/note.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        assert!(
            matches!(colliding, Err(NbError::PathCollision { .. })),
            "taken destination must collide hard, got {colliding:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn invalid_override_refuses_before_fetch() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let result = client
            .import_url(
                &format!("http://127.0.0.1:{port}/note.md"),
                None,
                Some("../evil.md"),
                false,
                None,
            )
            .await;
        assert!(
            matches!(result, Err(NbError::ValidationError { .. })),
            "invalid override must refuse, got {result:?}"
        );
    })
    .await;
    assert_no_connection(&listener);
}

#[tokio::test]
async fn underivable_name_refuses_after_fetch_without_creating() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, hits, _targets) =
        serve_queue(vec![response("200 OK", &[], b"body\n")]);
    with_isolated_env(&env, false, || async {
        let config = Config {
            notebook: Some("urlnope".to_string()),
            create_notebook: true,
            allow_top_level_notes: true,
            access_network: true,
            ..Config::default()
        };
        let client = NbClient::new(&config).expect("client");
        let result = client
            .import_url(
                &format!("http://127.0.0.1:{port}/"),
                None,
                None,
                false,
                None,
            )
            .await;
        assert!(
            matches!(result, Err(NbError::ValidationError { .. })),
            "root path must be underivable, got {result:?}"
        );
        assert!(
            !env.nb_dir().join("urlnope").exists(),
            "missing notebook must not be created"
        );
    })
    .await;
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "fetch happened before derivation"
    );
}

#[tokio::test]
async fn userinfo_and_scheme_refuse_before_connect() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let userinfo = client
            .import_url(
                &format!("http://user:pass@127.0.0.1:{port}/note.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        assert!(
            matches!(userinfo, Err(NbError::ValidationError { ref reason, .. }) if reason.contains("userinfo")),
            "userinfo must refuse, got {userinfo:?}"
        );
        let scheme = client
            .import_url("ftp://127.0.0.1/note.md", None, None, false, None)
            .await;
        assert!(
            matches!(scheme, Err(NbError::ValidationError { .. })),
            "non-http scheme must refuse, got {scheme:?}"
        );
    })
    .await;
    assert_no_connection(&listener);
}

#[tokio::test]
async fn malformed_and_destinationless_redirects_fail_typed() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let (port, _hits, _targets) = serve_queue(vec![
        response("302 Found", &[("Location", "ht!tp://[bad")], b""),
        response("302 Found", &[], b""),
    ]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let malformed = client
            .import_url(
                &format!("http://127.0.0.1:{port}/a.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        match malformed {
            Err(NbError::FetchFailed { reason, .. }) => {
                assert_eq!(reason, "malformed redirect");
            },
            other => {
                panic!("expected malformed redirect failure, got {other:?}")
            },
        }
        let destinationless = client
            .import_url(
                &format!("http://127.0.0.1:{port}/b.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        match destinationless {
            Err(NbError::FetchFailed { reason, .. }) => {
                assert_eq!(reason, "malformed redirect");
            },
            other => {
                panic!("expected malformed-redirect failure, got {other:?}")
            },
        }
    })
    .await;
}

#[tokio::test]
async fn exact_cap_admits_and_overflow_fails_at_production_cap() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let cap = 10 * 1024 * 1024;
    let exact = vec![b'a'; cap];
    let over = vec![b'a'; cap + 1];
    let (port, _hits, _targets) = serve_queue(vec![
        response("200 OK", &[], &exact),
        response("200 OK", &[], &over),
    ]);
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env, true)).expect("client");
        let outcome = client
            .import_url(
                &format!("http://127.0.0.1:{port}/exact.md"),
                None,
                None,
                false,
                None,
            )
            .await
            .expect("exact-cap body imports");
        assert!(outcome.commit_created);
        let stored = fs::read(notebook_root(&env).join("exact.md"))
            .expect("read stored");
        assert_eq!(stored.len(), cap);

        let overflow = client
            .import_url(
                &format!("http://127.0.0.1:{port}/over.md"),
                None,
                None,
                false,
                None,
            )
            .await;
        match overflow {
            Err(NbError::FetchFailed { reason, .. }) => {
                assert_eq!(reason, "body exceeds limit");
            },
            other => panic!("expected body-exceeds failure, got {other:?}"),
        }
        assert!(!notebook_root(&env).join("over.md").exists());
    })
    .await;
}
