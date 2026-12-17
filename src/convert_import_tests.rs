#[cfg(all(unix, feature = "testing"))]
use super::tests::write_stub;
#[cfg(feature = "testing")]
use super::tests::{SERIAL, reason_of, test_dir};
#[cfg(feature = "testing")]
use super::*;
#[cfg(feature = "testing")]
use std::fs;
#[cfg(feature = "testing")]
use std::io::{Read, Write};
#[cfg(feature = "testing")]
use std::net::TcpListener;
#[cfg(feature = "testing")]
use std::path::Path;
#[cfg(feature = "testing")]
use std::sync::Arc;
#[cfg(feature = "testing")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(feature = "testing")]
use std::time::Duration;

// ---------- import-level pins (testing feature) ----------

#[cfg(feature = "testing")]
fn serve_once(body: &[u8]) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_thread = hits.clone();
    let owned = body.to_vec();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        hits_thread.fetch_add(1, Ordering::SeqCst);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let mut seen: Vec<u8> = Vec::new();
        while seen.len() < 16384 && !seen.windows(4).any(|w| w == b"\r\n\r\n")
        {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            owned.len()
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.write_all(&owned);
        let _ = stream.flush();
    });
    (port, hits)
}

#[cfg(feature = "testing")]
fn git_stdout(root: &Path, args: &[&str]) -> String {
    let mut cmd = std::process::Command::new("git");
    crate::git_env::scrub_git_env_std(&mut cmd);
    let output = cmd.current_dir(root).args(args).output().expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Pins a repo-local git identity on the fixture notebook so
/// committing imports succeed on hosts without a configured
/// global identity (hosted runners). In-crate tests aim the
/// client via the store-root override instead of isolated
/// environment/HOME, so the hermetic fixture identity in its
/// HOME gitconfig is not in effect here.
#[cfg(all(feature = "testing", unix, not(target_os = "macos")))]
fn ensure_git_identity(root: &Path) {
    for (key, value) in [
        ("user.email", "nb-api-test@example.com"),
        ("user.name", "nb-api test"),
    ] {
        let mut cmd = std::process::Command::new("git");
        crate::git_env::scrub_git_env_std(&mut cmd);
        let out = cmd
            .current_dir(root)
            .args(["config", "--local", key, value])
            .output()
            .expect("git config runs");
        assert!(
            out.status.success(),
            "git config {key} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(feature = "testing")]
fn tree_snapshot(root: &Path) -> (String, Vec<u8>) {
    (
        git_stdout(root, &["rev-parse", "HEAD"]),
        fs::read(root.join(".index")).expect("read index"),
    )
}

#[cfg(all(feature = "testing", unix, not(target_os = "macos")))]
#[tokio::test]
async fn converted_import_commits_stub_markdown() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-ok");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf '# converted\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    ensure_git_identity(&env.nb_dir().join(env.notebook()));
    let url = format!("http://127.0.0.1:{port}/page.html");
    let outcome = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits {
                timeout: Duration::from_secs(5),
                max_output: 1024,
                reap_grace: Duration::from_millis(500),
            },
            &program_str,
            None,
        )
        .await
        .0
        .expect("converted import commits");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let dest = outcome.ops[0]
        .path
        .clone()
        .expect("committed destination path");
    assert!(
        dest.ends_with("page.html"),
        "derived name retained incl. extension: {dest:?}"
    );
    let root = env.nb_dir().join(env.notebook());
    let committed = fs::read_to_string(root.join(&dest)).expect("read note");
    assert_eq!(committed, "# converted\n");
    let argv = fs::read_to_string(&argv_file).expect("argv record");
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        vec![
            "--sandbox",
            "--from",
            "html",
            "--to",
            "markdown",
            "--wrap=preserve"
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", not(target_os = "macos")))]
#[tokio::test]
async fn missing_program_conversion_is_pure() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-missing");
    // Bare-name production resolution against an empty PATH
    // value: no candidate exists, the sole pandoc_missing
    // condition, exercised through the public seam shape.
    let path_var = dir.as_os_str().to_os_string();
    let root = env.nb_dir().join(env.notebook());
    let before = tree_snapshot(&root);

    let (port, _hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            "pandoc",
            Some(path_var.clone()),
        )
        .await;
    let err = result.expect_err("missing converter must fail");
    assert_eq!(reason_of(&err), "pandoc_missing");
    assert_eq!(tree_snapshot(&root), before, "HEAD/.index unchanged");

    // Missing notebook is not created by the refused conversion.
    let mut client2 = NbClient::new(&Config {
        notebook: Some("convert-missing-nb".to_string()),
        create_notebook: true,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client2");
    client2.store_root_override = Some(env.nb_dir().to_path_buf());
    let (port2, _hits2) = serve_once(b"<html><body>hi</body></html>");
    let url2 = format!("http://127.0.0.1:{port2}/page.html");
    let (result2, _done2) = client2
        .import_url_seamed(
            &url2,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            "pandoc",
            Some(path_var.clone()),
        )
        .await;
    assert!(result2.is_err(), "missing converter refuses pre-create");
    assert!(
        !env.nb_dir().join("convert-missing-nb").exists(),
        "refused conversion creates no notebook"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn non_utf8_body_refuses_before_spawn() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-nonutf8");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf 'unreachable\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, _hits) = serve_once(&[0xff, 0xfe, 0x00, 0x01]);
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::ValidationError { .. })),
        "non-UTF-8 refuses as unconverted import: {result:?}"
    );
    assert!(
        !argv_file.exists(),
        "converter must not spawn for non-UTF-8 input"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix))]
#[tokio::test]
async fn opted_out_convert_spawns_nothing() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-optout");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf 'unreachable\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();

    let (port, hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: false,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::ValidationError { .. })),
        "opted-out import refuses: {result:?}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "opted-out import performs zero connections"
    );
    assert!(!argv_file.exists(), "opted-out import spawns no converter");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", unix, not(target_os = "macos")))]
#[tokio::test]
async fn converted_override_wins_and_collision_is_hard() {
    let _serial = SERIAL.lock().await;
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-override");
    let body = "#!/bin/sh\ncat > /dev/null\nprintf '# converted\\n'\n";
    let program = write_stub(&dir, body);
    let program_str = program.to_str().expect("utf8 path").to_string();
    let root = env.nb_dir().join(env.notebook());
    ensure_git_identity(&root);

    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());

    // Override wins under conversion: converted Markdown lands
    // at the override destination, not the derived name.
    let (port, _hits) = serve_once(b"<html><body>hi</body></html>");
    let url = format!("http://127.0.0.1:{port}/page.html");
    let outcome = client
        .import_url_seamed(
            &url,
            None,
            Some("custom.md"),
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await
        .0
        .expect("converted override import commits");
    let dest = outcome.ops[0]
        .path
        .clone()
        .expect("committed destination path");
    assert!(
        dest.ends_with("custom.md"),
        "override destination wins: {dest:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join(&dest)).expect("read note"),
        "# converted\n"
    );

    // Taken destination collides hard after conversion,
    // changing nothing from the second import.
    let before = tree_snapshot(&root);
    let (port2, _hits2) = serve_once(b"<html><body>again</body></html>");
    let url2 = format!("http://127.0.0.1:{port2}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url2,
            None,
            Some("custom.md"),
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    assert!(
        matches!(result, Err(NbError::PathCollision { .. })),
        "taken destination collides hard: {result:?}"
    );
    assert_eq!(tree_snapshot(&root), before, "HEAD/.index unchanged");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "testing", target_os = "macos"))]
#[tokio::test]
async fn macos_import_conversion_fails_closed() {
    use crate::testing::NbTestEnv;
    use crate::{Config, NbClient};

    let _serial = SERIAL.lock().await;
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    let dir = test_dir("import-macos-closed");
    let argv_file = dir.join("argv.txt");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf 'must not run\\n'\n",
        argv_file.display()
    );
    let program = write_stub(&dir, &body);
    let program_str = program.to_str().expect("utf8 path").to_string();
    let root = env.nb_dir().join(env.notebook());
    let before = tree_snapshot(&root);

    let (port, _hits) = serve_once(b"<html><body>hi</body></html>");
    let mut client = NbClient::new(&Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        access_network: true,
        ..Config::default()
    })
    .expect("client");
    client.store_root_override = Some(env.nb_dir().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/page.html");
    let (result, _done) = client
        .import_url_seamed(
            &url,
            None,
            None,
            true,
            None,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &ConvertLimits::default(),
            &program_str,
            None,
        )
        .await;
    let err = result.expect_err("macOS conversion fails closed");
    assert_eq!(reason_of(&err), "spawn_failed");
    assert!(
        !argv_file.exists(),
        "platform refusal happens before any spawn"
    );
    assert_eq!(tree_snapshot(&root), before, "HEAD/.index unchanged");
    let _ = fs::remove_dir_all(&dir);
}
