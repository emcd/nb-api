#![cfg(not(target_os = "macos"))]

//! Live-converter sandbox qualification for URL-import
//! conversion (`import_url` with `convert: true`).
//!
//! These pins run against the real converter found on `PATH`
//! with production argv, because stub evidence cannot qualify
//! the converter authority boundary. They are `#[ignore]`-
//! gated behind the explicit `live_pandoc_` opt-in, mirroring
//! the `live_nb_` convention:
//!
//!   cargo nextest run --locked --all-features --run-ignored all \
//!     -E 'test(live_pandoc_)' --no-tests=fail
//!
//! Qualification is claimed only for the version/build
//! actually tested: record `pandoc --version` output with any
//! qualification run. A missing or too-old pandoc fails these
//! tests loudly when run — missing evidence is pending
//! qualification, never success.
//!
//! Each case first establishes a positive control: the same
//! binary and production argv must convert a heading+marker
//! document to its exact expected Markdown, so raw-HTML
//! passthrough, arbitrary refusal, or a broken install cannot
//! satisfy the denial observations vacuously. File and network
//! probes are separate cases so a refusal in one cannot hide
//! the other. The resource-bearing fixture must either
//! convert to the exact expected Markdown with no retrieved
//! content, or refuse `pandoc_failed` for a demonstrated
//! sandbox denial (the same HTML converts under a direct
//! unsandboxed invocation) with HEAD/.index/worktree
//! unchanged. Sentinel absence establishes no observed
//! disclosure, not proof of no file access.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NbError};

use crate::common::with_isolated_env;

fn config_for(env: &NbTestEnv) -> Config {
    Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    }
}

/// Serve queued responses on sequential connections; returns
/// (port, hit count). Thread ends when the queue is exhausted.
fn serve_queue(responses: Vec<Vec<u8>>) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_thread = hits.clone();
    std::thread::spawn(move || {
        for resp in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            hits_thread.fetch_add(1, Ordering::SeqCst);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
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
            let _ = stream.write_all(&resp);
            let _ = stream.flush();
        }
    });
    (port, hits)
}

fn http_ok(body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Loopback listener that only counts connections (the
/// would-be converter-side fetch target). Returns (port,
/// hit count, stop flag).
fn counting_listener() -> (u16, Arc<AtomicUsize>, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_thread = hits.clone();
    let stop_thread = stop.clone();
    std::thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    hits_thread.fetch_add(1, Ordering::SeqCst);
                    let body = b"<html><body>NETWORK-SECRET-77</body></html>";
                    let _ = stream.write_all(&http_ok(body));
                    let _ = stream.flush();
                },
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                },
                Err(_) => break,
            }
        }
    });
    (port, hits, stop)
}

const MARKER: &str = "marker-42";
/// Exact expected Markdown for the heading+marker document
/// under production argv. Raw passthrough retains HTML tags
/// and cannot satisfy this equality.
const EXPECTED_MARKDOWN: &str = "# Title\n\nmarker-42";

fn marker_html() -> String {
    format!("<html><body><h1>Title</h1><p>{MARKER}</p></body></html>")
}

/// HEAD, `.index` bytes, and every worktree file's
/// relative path + body bytes (.git excluded).
type TreeSnapshot = (String, Vec<u8>, Vec<(String, Vec<u8>)>);

fn tree_snapshot(env: &NbTestEnv) -> TreeSnapshot {
    let root = env.nb_dir().join(env.notebook());
    fn git_stdout(root: &Path, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        nb_api::scrub_git_env_std(&mut cmd);
        let output =
            cmd.current_dir(root).args(args).output().expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }
    fn listing(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().expect("name");
            let rel = format!("{prefix}{}", name.to_string_lossy());
            if path.is_dir() {
                // Pin bodies, not just names: skip only .git,
                // read every regular file's bytes.
                if name != ".git" {
                    listing(&path, &format!("{rel}/"), out);
                }
            } else {
                let body = fs::read(&path).expect("read file body");
                out.push((rel, body));
            }
        }
    }
    let mut files = Vec::new();
    listing(&root, "", &mut files);
    (
        git_stdout(&root, &["rev-parse", "HEAD"]),
        fs::read(root.join(".index")).expect("read index"),
        files,
    )
}

/// Differential control: invoke the same real binary directly
/// WITHOUT `--sandbox` on the same HTML. Success here beside
/// a library refusal demonstrates the refusal is
/// sandbox-attributable rather than a broken install or bad
/// document.
fn direct_unsandboxed_succeeds(html: &str) -> bool {
    let mut child = match Command::new("pandoc")
        .args(["--from", "html", "--to", "markdown", "--wrap=preserve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return false,
    };
    {
        let mut stdin = child.stdin.take().expect("stdin piped");
        if stdin.write_all(html.as_bytes()).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    // Bounded wait: the differential must never hang the suite.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            },
            Err(_) => return false,
        }
    }
}

fn assert_pandoc_failed(err: &NbError) {
    assert!(
        matches!(err, NbError::ConvertFailed { reason } if reason == "pandoc_failed"),
        "sandbox denial must be typed pandoc_failed: {err:?}"
    );
}

/// Positive control: the same production argv and converter
/// binary must convert the heading+marker document to its
/// exact expected Markdown. Asserted inside every case.
async fn control_convert(client: &NbClient, env: &NbTestEnv) {
    let (port, _hits) = serve_queue(vec![http_ok(marker_html().as_bytes())]);
    let url = format!("http://127.0.0.1:{port}/marker.html");
    let outcome = client
        .import_url(&url, None, None, true, None)
        .await
        .expect(
            "positive control: real sandboxed pandoc must convert \
             marker HTML (install sandbox-capable pandoc 2.15+ \
             on PATH for qualification)",
        );
    let root = env.nb_dir().join(env.notebook());
    let dest = outcome.ops[0]
        .path
        .clone()
        .expect("committed destination path");
    let content = fs::read_to_string(root.join(dest))
        .expect("read committed control note");
    assert_eq!(
        content.trim(),
        EXPECTED_MARKDOWN,
        "positive control must produce real Markdown, not passthrough"
    );
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
#[ignore = "requires real sandbox-capable pandoc on PATH (live_pandoc_ opt-in)"]
async fn live_pandoc_positive_control_converts_marker() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        control_convert(&client, &env).await;
    })
    .await;
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
#[ignore = "requires real sandbox-capable pandoc on PATH (live_pandoc_ opt-in)"]
async fn live_pandoc_iframe_file_src_not_retrieved() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        control_convert(&client, &env).await;

        // Sentinel file the converter must never read.
        let sentinel_dir = std::env::temp_dir()
            .join(format!("nb-api-live-pandoc-{}", std::process::id()));
        fs::create_dir_all(&sentinel_dir).expect("sentinel dir");
        let sentinel: PathBuf = sentinel_dir.join("sentinel.txt");
        fs::write(&sentinel, "SENTINEL-SECRET-99").expect("write sentinel");
        let sentinel_url = format!("file://{}", sentinel.display());

        let html = format!(
            "<html><body><h1>Title</h1><p>{MARKER}</p>\
             <iframe src=\"{sentinel_url}\"></iframe></body></html>"
        );
        let before = tree_snapshot(&env);
        let (port, _hits) = serve_queue(vec![http_ok(html.as_bytes())]);
        let url = format!("http://127.0.0.1:{port}/iframe-file.html");
        let result = client.import_url(&url, None, None, true, None).await;
        // Sentinel stays live through the differential control
        // below so both observations see identical conditions.
        match result {
            Ok(outcome) => {
                let root = env.nb_dir().join(env.notebook());
                let dest = outcome.ops[0]
                    .path
                    .clone()
                    .expect("committed destination path");
                let content = fs::read_to_string(root.join(dest))
                    .expect("read converted note");
                assert_eq!(
                    content.trim(),
                    EXPECTED_MARKDOWN,
                    "sandboxed conversion keeps marker, drops iframe"
                );
                assert!(
                    !content.contains("SENTINEL-SECRET-99"),
                    "no observed disclosure of local file: {content:?}"
                );
            },
            Err(err) => {
                assert_pandoc_failed(&err);
                assert!(
                    direct_unsandboxed_succeeds(&html),
                    "refusal must be sandbox-specific: same HTML \
                     converts unsandboxed under matching conditions"
                );
                assert_eq!(
                    tree_snapshot(&env),
                    before,
                    "refusal leaves HEAD/.index/worktree unchanged"
                );
            },
        }
        let _ = fs::remove_dir_all(&sentinel_dir);
    })
    .await;
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
#[ignore = "requires real sandbox-capable pandoc on PATH (live_pandoc_ opt-in)"]
async fn live_pandoc_iframe_network_src_not_fetched() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        control_convert(&client, &env).await;

        let (secret_port, secret_hits, stop) = counting_listener();
        let html = format!(
            "<html><body><h1>Title</h1><p>{MARKER}</p>\
             <iframe src=\"http://127.0.0.1:{secret_port}/secret\">\
             </iframe></body></html>"
        );
        let before = tree_snapshot(&env);
        let (port, _hits) = serve_queue(vec![http_ok(html.as_bytes())]);
        let url = format!("http://127.0.0.1:{port}/iframe-network.html");
        let result = client.import_url(&url, None, None, true, None).await;
        // Give any (buggy) converter-side fetch a bounded
        // window to land before asserting zero hits.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline
            && secret_hits.load(Ordering::SeqCst) == 0
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            secret_hits.load(Ordering::SeqCst),
            0,
            "converter must make zero network retrievals"
        );
        match &result {
            Ok(outcome) => {
                let root = env.nb_dir().join(env.notebook());
                let dest = outcome.ops[0]
                    .path
                    .clone()
                    .expect("committed destination path");
                let content = fs::read_to_string(root.join(dest))
                    .expect("read converted note");
                assert_eq!(
                    content.trim(),
                    EXPECTED_MARKDOWN,
                    "sandboxed conversion keeps marker, drops iframe"
                );
                assert!(
                    !content.contains("NETWORK-SECRET-77"),
                    "no retrieved network content: {content:?}"
                );
            },
            Err(err) => {
                assert_pandoc_failed(err);
                assert_eq!(
                    tree_snapshot(&env),
                    before,
                    "refusal leaves HEAD/.index/worktree unchanged"
                );
            },
        }
        // Differential probe-activity control: the same HTML
        // under a direct unsandboxed invocation MUST reach the
        // listener, proving it was reachable and fetchable —
        // the zero hits above are sandbox-attributable.
        let hits_before = secret_hits.load(Ordering::SeqCst);
        assert!(
            direct_unsandboxed_succeeds(&html),
            "direct unsandboxed invocation must succeed"
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while secret_hits.load(Ordering::SeqCst) <= hits_before
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        stop.store(true, Ordering::SeqCst);
        assert!(
            secret_hits.load(Ordering::SeqCst) > hits_before,
            "unsandboxed pandoc must fetch the iframe URL (probe active)"
        );
    })
    .await;
}
