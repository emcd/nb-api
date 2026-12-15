use super::*;
use std::io::Write as _;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use ureq::unversioned::resolver::DefaultResolver;

#[test]
fn projection_strips_path_query_and_userinfo() {
    assert_eq!(
        projection("https://user:pw@example.com:8443/a/b?token=x#frag"),
        "https://example.com:8443"
    );
    assert_eq!(
        projection("http://127.0.0.1:8080/x"),
        "http://127.0.0.1:8080"
    );
}

#[test]
fn initial_validation_rules() {
    assert!(validate_initial_url("https://example.com/a.md").is_ok());
    assert!(matches!(
        validate_initial_url(""),
        Err(NbError::ValidationError { .. })
    ));
    assert!(matches!(
        validate_initial_url("ftp://example.com/a"),
        Err(NbError::ValidationError { .. })
    ));
    assert!(matches!(
        validate_initial_url("https://user:pw@example.com/a"),
        Err(NbError::ValidationError { .. })
    ));
    assert!(matches!(
        validate_initial_url("example.com/a"),
        Err(NbError::ValidationError { .. })
    ));
}

#[test]
fn location_resolution_forms() {
    let cur = "https://a.example/dir/page?x=1";
    assert_eq!(
        resolve_location(cur, "https://b.example/final").unwrap(),
        "https://b.example/final"
    );
    assert_eq!(
        resolve_location(cur, "//b.example:81/f").unwrap(),
        "https://b.example:81/f"
    );
    assert_eq!(
        resolve_location(cur, "/abs?y=2").unwrap(),
        "https://a.example/abs?y=2"
    );
    assert_eq!(
        resolve_location(cur, "sibling").unwrap(),
        "https://a.example/dir/sibling"
    );
    assert_eq!(
        resolve_location(cur, "../up").unwrap(),
        "https://a.example/up"
    );
    assert_eq!(
        resolve_location(cur, "./dot#frag").unwrap(),
        "https://a.example/dir/dot"
    );
    // Query-only reference inherits the current path.
    assert_eq!(
        resolve_location(cur, "?y=2").unwrap(),
        "https://a.example/dir/page?y=2"
    );
    // Query-only inheritance is verbatim: literal dot segments
    // in the base path are not normalized away.
    assert_eq!(
        resolve_location("https://a.example/a/../b?x=1", "?y=2").unwrap(),
        "https://a.example/a/../b?y=2"
    );
    // Repeated separators are significant and preserved.
    assert_eq!(
        resolve_location(cur, "/a//b").unwrap(),
        "https://a.example/a//b"
    );
    assert_eq!(
        resolve_location(cur, "x//y").unwrap(),
        "https://a.example/dir/x//y"
    );
    // Non-hierarchical absolute references are refused, never
    // merged into a same-host request.
    assert_eq!(
        resolve_location(cur, "file:/etc/passwd"),
        Err(HopReject::RedirectRefused)
    );
    assert_eq!(
        resolve_location(cur, "mailto:someone@a.example"),
        Err(HopReject::RedirectRefused)
    );
    assert_eq!(
        resolve_location(cur, "https:foo"),
        Err(HopReject::MalformedRedirect)
    );
    assert_eq!(
        resolve_location(cur, "ftp://b.example/f"),
        Err(HopReject::RedirectRefused)
    );
    assert_eq!(
        resolve_location(cur, "ht!tp://[bad"),
        Err(HopReject::MalformedRedirect)
    );
    assert_eq!(
        resolve_location(cur, "  "),
        Err(HopReject::MalformedRedirect)
    );
    assert_eq!(
        resolve_location(cur, "#only-fragment"),
        Err(HopReject::MalformedRedirect)
    );
    // A colon in a later path segment stays relative.
    assert_eq!(
        resolve_location(cur, "a/b:c").unwrap(),
        "https://a.example/dir/a/b:c"
    );
}

#[test]
fn hop_validation_rules() {
    assert!(validate_hop("https://a.example/", "https://a.example/x").is_ok());
    assert!(validate_hop("http://a.example/", "https://a.example/x").is_ok());
    assert_eq!(
        validate_hop("https://a.example/", "http://a.example/x"),
        Err(HopReject::DowngradeRefused)
    );
    assert_eq!(
        validate_hop("http://a.example/", "http://u:p@a.example/x"),
        Err(HopReject::RedirectRefused)
    );
    assert_eq!(
        validate_hop("http://a.example/", "file:///etc/passwd"),
        Err(HopReject::RedirectRefused)
    );
}

#[test]
fn filename_derivation_rules() {
    assert_eq!(
        derive_filename("https://a.example/dir/hello%20world.md?x=1")
            .as_deref(),
        Some("hello world.md")
    );
    assert_eq!(derive_filename("https://a.example/"), None);
    assert_eq!(derive_filename("https://a.example"), None);
    assert_eq!(
        derive_filename("https://a.example/dir/").as_deref(),
        Some("dir")
    );
    assert_eq!(derive_filename("https://a.example/%ff"), None);
}

fn tiny_limits() -> FetchLimits {
    FetchLimits {
        max_redirects: 5,
        timeout: Duration::from_millis(200),
        max_body: 8,
    }
}

fn run_fetch(url: &str, limits: &FetchLimits) -> Result<Fetched, NbError> {
    fetch_blocking(
        url,
        limits,
        Instant::now() + limits.timeout,
        DefaultResolver::default,
        None,
        &std::sync::Arc::new(std::sync::Mutex::new(String::new())),
    )
}

/// Serve one canned response on an ephemeral loopback port.
fn serve_once(response: &[u8]) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let response = response.to_vec();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(&response);
            let _ = stream.flush();
        }
    });
    port
}

#[test]
fn exact_cap_admits_and_overflow_fails() {
    let port = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n12345678",
        );
    let fetched =
        run_fetch(&format!("http://127.0.0.1:{port}/ok.md"), &tiny_limits())
            .expect("exact cap admits");
    assert_eq!(fetched.bytes, b"12345678");

    let port = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\n123456789",
        );
    let failed =
        run_fetch(&format!("http://127.0.0.1:{port}/big.md"), &tiny_limits());
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_BODY_EXCEEDS
        ),
        "got {failed:?}"
    );
}

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("gzip write");
    encoder.finish().expect("gzip finish")
}

#[test]
fn decoded_cap_binds_decoded_not_wire_bytes() {
    // 100 decoded 'a' bytes gzip to far fewer wire bytes; with
    // a 50-byte cap the decoded stream must fail even though
    // the wire body fits. A 40-byte decoded body admits.
    let big = gzip_bytes(&[b'a'; 100]);
    assert!(
        big.len() < 50,
        "compressed fixture must fit wire cap: {}",
        big.len()
    );
    let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n",
            big.len()
        )
        .into_bytes();
    resp.extend_from_slice(&big);
    let port = serve_once(&resp);
    let limits = FetchLimits {
        timeout: Duration::from_secs(2),
        max_body: 50,
        ..tiny_limits()
    };
    let failed =
        run_fetch(&format!("http://127.0.0.1:{port}/big.md"), &limits);
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_BODY_EXCEEDS
        ),
        "decoded overflow must fail: {failed:?}"
    );

    let small = gzip_bytes(&[b'b'; 40]);
    let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n",
            small.len()
        )
        .into_bytes();
    resp.extend_from_slice(&small);
    let port = serve_once(&resp);
    let fetched =
        run_fetch(&format!("http://127.0.0.1:{port}/small.md"), &limits)
            .expect("decoded within cap admits");
    assert_eq!(fetched.bytes, vec![b'b'; 40]);
}

#[tokio::test]
async fn blocked_lookup_times_out_at_caller_and_never_connects() {
    let (addr, hits, stop, handle) = counting_listener();
    let entered = Arc::new(AtomicBool::new(false));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let entered_clone = entered.clone();
    let gate_clone = gate.clone();
    let make = move || BlockingResolver {
        entered: entered_clone.clone(),
        gate: gate_clone.clone(),
        addr,
    };
    // Independent cleanup: if any assertion below panics (or the
    // caller timeout regresses and the watchdog fires), the
    // guards still release the blocked lookup and stop the
    // listener so runtime teardown cannot hang on the worker.
    let _gate_guard = GateReleaseOnDrop(gate.clone());
    let _stop_guard = StopOnDrop(stop.clone());
    let limits = FetchLimits {
        timeout: Duration::from_millis(200),
        max_body: 1024,
        ..tiny_limits()
    };
    let started = Instant::now();
    let (failed, worker_done) = tokio::time::timeout(
        Duration::from_secs(2),
        fetch_with_completion("http://blocked.example/item.md", &limits, make),
    )
    .await
    .expect("watchdog: caller deadline regressed (fetch never returned)");
    let elapsed = started.elapsed();
    assert!(entered.load(Ordering::SeqCst), "resolver must be entered");
    assert!(
        elapsed < Duration::from_secs(2),
        "caller must return within budget+grace while lookup blocked: {elapsed:?}"
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_TIMEOUT
        ),
        "got {failed:?}"
    );

    // Release a late SUCCESSFUL resolution underneath the
    // production boundary: it must be discarded — the counting
    // listener sees zero connects, and the caller already
    // holds a typed timeout (no admission can follow).
    let (lock, cvar) = &*gate;
    *lock.lock().expect("gate lock") = true;
    cvar.notify_all();
    // Synchronize on late worker completion (bounded poll): once
    // the flag flips the worker has fully exited, so the
    // zero-connect assertion below cannot race a straggler.
    let wait_deadline = Instant::now() + Duration::from_secs(2);
    while !worker_done.load(Ordering::SeqCst) && Instant::now() < wait_deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        worker_done.load(Ordering::SeqCst),
        "worker must complete after release"
    );
    stop.store(true, Ordering::SeqCst);
    let listener = handle.join().expect("listener thread");
    listener.set_nonblocking(true).expect("nonblocking");
    assert!(
        matches!(listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "listener backlog must be empty after synchronized worker completion"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "late resolution must never be connected"
    );
}

#[derive(Debug)]
struct NeverEnteredResolver {
    entered: Arc<AtomicBool>,
}

impl Resolver for NeverEnteredResolver {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        self.entered.store(true, Ordering::SeqCst);
        Err(ureq::Error::HostNotFound)
    }
}

#[test]
fn queued_worker_counts_against_the_deadline() {
    // One blocking thread, occupied by a gate task: the fetch
    // submission queues behind it. The caller-visible deadline
    // (fixed before submission) must still fire — with the
    // resolver never entered and no connection attempted.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .expect("runtime");
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    runtime.spawn_blocking(move || {
        let _ = entered_tx.send(());
        let _ = release_rx.recv();
    });
    entered_rx
        .recv()
        .expect("blocker occupying the only thread");

    let resolver_entered = Arc::new(AtomicBool::new(false));
    let resolver_clone = resolver_entered.clone();
    let limits = FetchLimits {
        timeout: Duration::from_millis(200),
        max_body: 1024,
        ..tiny_limits()
    };
    let started = Instant::now();
    let (failed, worker_done) = runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(2),
            fetch_with_completion(
                "http://127.0.0.1:1/queued.md",
                &limits,
                move || NeverEnteredResolver {
                    entered: resolver_clone.clone(),
                },
            ),
        )
        .await
        .expect("watchdog: queued caller deadline regressed")
    });
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "queued fetch must time out at the caller: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_TIMEOUT
        ),
        "got {failed:?}"
    );
    assert!(
        !resolver_entered.load(Ordering::SeqCst),
        "queued worker must not have started the lookup"
    );
    // Release the pool slot and synchronize on worker completion,
    // then re-check: the expired deadline must still have kept
    // the lookup from ever being entered.
    let _ = release_tx.send(());
    let wait_deadline = Instant::now() + Duration::from_secs(2);
    while !worker_done.load(Ordering::SeqCst) && Instant::now() < wait_deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(worker_done.load(Ordering::SeqCst), "worker must complete");
    assert!(
        !resolver_entered.load(Ordering::SeqCst),
        "expired queued worker must never enter the lookup after release"
    );
}

#[test]
fn silent_tls_peer_observes_client_hello_and_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let hello_bytes = Arc::new(AtomicUsize::new(0));
    let hello_clone = hello_bytes.clone();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            if let Ok(n) = stream.read(&mut buf) {
                hello_clone.store(n, Ordering::SeqCst);
            }
            // Stay silent: the handshake stalls here.
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    let started = Instant::now();
    let failed = run_fetch(
        &format!("https://127.0.0.1:{port}/item.md"),
        &tiny_limits(),
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "handshake stall must fail within budget+grace: {:?}",
        started.elapsed()
    );
    assert!(
        hello_bytes.load(Ordering::SeqCst) > 0,
        "peer must have observed the client TLS handshake bytes"
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_TIMEOUT
        ),
        "handshake stall must be the timeout category, got {failed:?}"
    );
}

#[test]
fn stalled_body_fails_within_budget() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let partial: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial";
            let _ = stream.write_all(partial);
            let _ = stream.flush();
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    let started = Instant::now();
    let failed =
        run_fetch(&format!("http://127.0.0.1:{port}/item.md"), &tiny_limits());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stalled body must fail within budget+grace: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_TIMEOUT
        ),
        "got {failed:?}"
    );
}

#[test]
fn slow_redirect_chain_fails_on_overall_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            std::thread::sleep(Duration::from_millis(120));
            let next = format!("http://127.0.0.1:{port}/next");
            let resp = format!(
                "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: {next}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    let limits = FetchLimits {
        timeout: Duration::from_millis(250),
        ..tiny_limits()
    };
    let started = Instant::now();
    let failed = run_fetch(&format!("http://127.0.0.1:{port}/start"), &limits);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "slow chain must fail within budget+grace: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_TIMEOUT
        ),
        "got {failed:?}"
    );
}

#[test]
fn https_downgrade_redirect_refused_without_request() {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use std::io::{Read as _, Write as _};

    // Self-signed loopback certificate (test fixture only).
    let cert =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()])
            .expect("generate cert");
    let cert_der: CertificateDer<'static> = cert.cert.der().clone();
    let key_der: PrivateKeyDer<'static> = cert.signing_key.into();
    let provider =
        std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .expect("server config");

    // Plain-HTTP counting listener for the downgrade target:
    // any hit proves the downgrade hop was requested.
    let (plain_addr, plain_hits, plain_stop, plain_handle) =
        counting_listener();
    let plain_port = plain_addr.port();

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls");
    let tls_port = listener.local_addr().expect("addr").port();
    let config = Arc::new(server_config);
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut conn = rustls::ServerConnection::new(config)
                .expect("server connection");
            let mut tls = rustls::Stream::new(&mut conn, &mut stream);
            let mut buf = [0u8; 4096];
            let _ = tls.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: http://127.0.0.1:{plain_port}/downgraded\r\nConnection: close\r\n\r\n"
            );
            let _ = tls.write_all(resp.as_bytes());
            let _ = tls.flush();
        }
    });

    let tls_config = ureq::tls::TlsConfig::builder()
        .disable_verification(true)
        .build();
    let limits = FetchLimits {
        timeout: Duration::from_secs(5),
        max_body: 1024,
        ..tiny_limits()
    };
    let failed = fetch_blocking(
        &format!("https://127.0.0.1:{tls_port}/secure"),
        &limits,
        Instant::now() + limits.timeout,
        DefaultResolver::default,
        Some(tls_config),
        &std::sync::Arc::new(std::sync::Mutex::new(String::new())),
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_DOWNGRADE
        ),
        "downgrade must be refused typed, got {failed:?}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        plain_hits.load(Ordering::SeqCst),
        0,
        "downgraded hop must never be requested"
    );
    let _stop_guard = StopOnDrop(plain_stop.clone());
    plain_stop.store(true, Ordering::SeqCst);
    let plain_listener = plain_handle.join().expect("plain listener thread");
    plain_listener.set_nonblocking(true).expect("nonblocking");
    assert!(
        matches!(plain_listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "plain listener backlog must be empty after synchronized stop"
    );
}

#[tokio::test]
async fn caller_timeout_reports_active_hop_after_cross_authority_redirect() {
    // Second authority: accepts, reads the request, then stalls.
    let slow = TcpListener::bind("127.0.0.1:0").expect("bind slow");
    let slow_port = slow.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = slow.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    // First authority: immediately redirects cross-authority.
    let first = TcpListener::bind("127.0.0.1:0").expect("bind first");
    let first_port = first.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = first.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: http://127.0.0.1:{slow_port}/slow\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    let limits = FetchLimits {
        timeout: Duration::from_millis(300),
        max_body: 1024,
        ..tiny_limits()
    };
    let failed = fetch_url_with(
        &format!("http://127.0.0.1:{first_port}/start"),
        &limits,
        DefaultResolver::default,
    )
    .await;
    match failed {
        Err(NbError::FetchFailed { url, reason }) => {
            assert_eq!(reason, CAT_TIMEOUT);
            assert_eq!(
                url,
                format!("http://127.0.0.1:{slow_port}"),
                "caller timeout must report the active hop, not the initial URL"
            );
        },
        other => panic!("expected active-hop timeout, got {other:?}"),
    }
}

#[test]
fn timeout_classifier_reads_wrapped_ureq_cause() {
    // ureq Error::into_io shape: io::Error::other(ureq::Error)
    // with kind Other and the typed inner retained.
    let wrapped_timeout =
        std::io::Error::other(ureq::Error::Timeout(ureq::Timeout::Global));
    assert!(is_timeout_error(&wrapped_timeout));
    let wrapped_dns = std::io::Error::other(ureq::Error::HostNotFound);
    assert!(!is_timeout_error(&wrapped_dns));
    // Plain retained socket-timeout kind.
    let plain =
        std::io::Error::new(std::io::ErrorKind::TimedOut, "socket timeout");
    assert!(is_timeout_error(&plain));
    // Genuine EOF is not a timeout.
    let eof = std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "peer disconnected",
    );
    assert!(!is_timeout_error(&eof));
}

#[test]
fn genuine_early_read_failure_is_not_a_timeout() {
    // Server sends a partial body then closes well before the
    // deadline: the failure must keep the read-failed
    // category (no deadline-proximity relabeling).
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let partial: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial";
            let _ = stream.write_all(partial);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    let limits = FetchLimits {
        timeout: Duration::from_secs(5),
        max_body: 1024,
        ..tiny_limits()
    };
    let started = Instant::now();
    let failed =
        run_fetch(&format!("http://127.0.0.1:{port}/item.md"), &limits);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "genuine failure must surface pre-deadline: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            failed,
            Err(NbError::FetchFailed { ref reason, .. }) if reason == CAT_READ
        ),
        "got {failed:?}"
    );
}
