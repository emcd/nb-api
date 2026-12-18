//! Import entry points: shared destination validation and the
//! commit pipeline behind `import_note` (in `write`) and
//! `import_url` below.

use crate::NbClient;
use crate::error::NbError;
use crate::transaction;
use crate::types::CommitOutcome;
use crate::validate::validate_folder_option;

impl NbClient {
    /// Folder-side import validation shared by file and URL
    /// import: required-folder policy, folder shape, and the raw
    /// relative-form refusal (traversal must refuse, not
    /// normalize into a safe-looking sibling).
    pub(super) fn validate_import_folder(
        &self,
        folder: Option<&str>,
    ) -> Result<(), NbError> {
        self.require_folder_for_new_note(folder)?;
        validate_folder_option(folder)?;
        // Raw destination inputs are checked before
        // normalization mangles anything: a traversal attempt
        // must refuse, not normalize into a safe-looking
        // sibling. Mangling stays cosmetic
        // (case/punctuation), never a security boundary. The
        // folder `..` case is still caught post-join by
        // `validate_create_path`; absolute and backslash forms
        // would normalize away, so they refuse here.
        if let Some(f) = folder
            && (f.starts_with('/') || f.contains('\\') || f.contains('\0'))
        {
            return Err(NbError::ValidationError {
                reason: "import folder must be notebook-relative (absolute paths and backslashes refused)"
                    .to_string(),
                location: None,
            });
        }
        Ok(())
    }

    /// Name-side import destination validation shared by file and
    /// URL import: plain-filename refusal (separators would
    /// escape or silently mangle), mangling, structural
    /// confinement, and Windows-portability refusals. Returns the
    /// validated destination path. Notebook-independent: callers
    /// run it before any notebook creation.
    pub(super) fn import_dest(
        &self,
        folder: Option<&str>,
        raw_name: &str,
    ) -> Result<String, NbError> {
        if raw_name.trim().is_empty() {
            return Err(NbError::ValidationError {
                reason: "import destination must include a filename".into(),
                location: None,
            });
        }
        // The override is a filename, not a path: separators
        // would either escape or silently mangle (e.g.
        // `../../evil.md` mangles to `evil.md`), so they refuse
        // up front. Cosmetic normalization stays in
        // `filename_for_import`.
        if raw_name.contains('/')
            || raw_name.contains('\\')
            || raw_name.contains('\0')
            || raw_name == "."
            || raw_name == ".."
        {
            return Err(NbError::ValidationError {
                reason: "import filename must be a plain filename without separators or dot segments"
                    .to_string(),
                location: None,
            });
        }
        let mangled = transaction::filename_for_import(raw_name);
        // A punctuation-only name can mangle to empty, which
        // would silently turn the folder into the basename.
        // Check the mangled standalone name before joining.
        if mangled.is_empty() {
            return Err(NbError::ValidationError {
                reason: "import filename mangled to empty (punctuation-only names refused)"
                    .to_string(),
                location: None,
            });
        }
        let dest = transaction::join_folder_file(folder, &mangled);
        // Destination validity is notebook-independent: check it
        // before creation so an invalid destination creates
        // nothing.
        let dest = transaction::validate_create_path(&dest, true)?;
        // Windows-invalid names refuse pre-create on every
        // platform: a `con.md` or `a:b` folder committed on
        // Linux breaks Windows checkouts. Mangling neutralizes
        // reserved characters in stems, but preserved
        // extensions keep their exact bytes and folders are
        // never mangled — so every final destination segment is
        // checked here, after structural validation.
        for segment in dest.split('/') {
            if let Some(reason) =
                transaction::windows_portability_refusal(segment)
            {
                return Err(NbError::ValidationError {
                    reason: format!(
                        "import destination `{segment}` is Windows-invalid ({reason})"
                    ),
                    location: None,
                });
            }
        }
        Ok(dest)
    }

    /// Commit already-admitted UTF-8 content at a validated
    /// destination through the one-shot transaction pipeline.
    /// Creation is allowed from here: an explicit persistent
    /// effect that survives a refused post-create import.
    pub(super) async fn commit_imported_content(
        &self,
        content: String,
        dest: String,
        notebook: Option<&str>,
    ) -> Result<CommitOutcome, NbError> {
        let mut tx = self.transaction(notebook).await?;
        tx.add_note(&dest, None, &content, &[])?;
        tx.commit().await
    }

    /// Imports a URL into a notebook folder as a committed note
    /// (native, one-shot; opt-in network access).
    ///
    /// This API is for trusted URL sources. It requires
    /// `Config::access_network` (default `false`): when opted
    /// out, the call refuses before any DNS, connection, or TLS
    /// activity. An initial URL check does not authorize
    /// server-generated redirects — redirects are followed
    /// internally hop-by-hop with scheme, userinfo, and
    /// HTTPS-downgrade validation, but no destination allow/deny
    /// policy. Consumers SHALL NOT expose this to untrusted URL
    /// selection unless they independently enforce destination
    /// policy for every actual connection (including redirects
    /// and DNS resolution) outside this API.
    ///
    /// The fetch is bounded: at most 5 redirects, one overall
    /// 30-second deadline (lookup is wait-bounded, not cancelled;
    /// late results are discarded and never connected or
    /// admitted), and a 10 MiB decoded-body cap. Ambient proxy
    /// environment is ignored. Only `http`/`https` URLs without
    /// userinfo are fetched. Failures return sanitized
    /// `FetchFailed` projections (scheme/host/port plus a fixed
    /// category) — URLs and raw client errors never leak tokens.
    ///
    /// Fetched bytes then go through the identical admission and
    /// collision pipeline as [`Self::import_note`]: UTF-8
    /// required, hard `PathCollision` on taken destinations,
    /// same `CommitOutcome` shape. The destination name is the
    /// filename override when given (validated before fetching),
    /// else the effective URL's last path segment (validated
    /// after the fetch, before any notebook creation).
    ///
    /// With `convert: true`, the admitted fetched text is
    /// transformed from HTML to Markdown before commit by a
    /// guarded, sandboxed `pandoc` exec (fixed argv `--sandbox
    /// --from html --to markdown --wrap=preserve`, stdin to
    /// stdout; sandbox-capable pandoc 2.15+ required on
    /// `PATH`). Fetched HTML cannot make the converter retrieve
    /// additional file or network content, and builds without
    /// sandbox support fail closed — there is no unsandboxed
    /// retry. The converter executable itself is trusted host
    /// software. Conversion is bounded (one 30-second deadline,
    /// 10 MiB converted-output cap) and fails typed and
    /// sanitized via [`NbError::ConvertFailed`]; a failed
    /// conversion creates nothing. On macOS conversion
    /// refuses `spawn_failed` before any spawn: the platform
    /// spawner cannot guarantee direct no-shell launch there,
    /// so conversion is unsupported on that platform pending
    /// a direct-launch implementation. Destination naming is
    /// unchanged by conversion (a derived `page.html` holds
    /// Markdown, matching `nb`). `convert: false` imports
    /// fetched bytes verbatim, byte-identical to the
    /// pre-conversion entry point.
    ///
    /// # Examples
    ///
    /// A converted import opts the client into network access
    /// and requests HTML-to-Markdown conversion:
    ///
    /// ```no_run
    /// # use nb_api::{Config, NbClient};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// #     tokio::runtime::Runtime::new()?.block_on(async {
    /// let mut config = Config::default();
    /// config.access_network = true;
    /// let client = NbClient::new(&config)?;
    /// let outcome = client
    ///     .import_url("https://example.com/page.html", None, None, true, None)
    ///     .await?;
    /// println!("{:?}", outcome.ops[0].path);
    /// #         Ok::<(), Box<dyn std::error::Error>>(())
    /// #     })
    /// # }
    /// ```
    pub async fn import_url(
        &self,
        url: &str,
        folder: Option<&str>,
        filename: Option<&str>,
        convert: bool,
        notebook: Option<&str>,
    ) -> Result<CommitOutcome, NbError> {
        self.import_url_seamed(
            url,
            folder,
            filename,
            convert,
            notebook,
            &crate::fetch::FetchLimits::default(),
            ureq::unversioned::resolver::DefaultResolver::default,
            &crate::convert::ConvertLimits::default(),
            crate::convert::CONVERT_PROGRAM,
            None,
        )
        .await
        .0
    }

    /// `import_url` with injectable fetch limits and resolver
    /// factory, returning the fetch worker-completion flag
    /// alongside the result. Production callers use
    /// [`Self::import_url`]; tests inject a blocking resolver
    /// underneath the shared deadline boundary and synchronize
    /// on the flag to prove a timed-out import leaves no
    /// notebook effects after late worker completion.
    #[cfg(all(test, feature = "testing"))]
    pub(super) async fn import_url_with_fetch<
        R: ureq::unversioned::resolver::Resolver + Send + 'static,
    >(
        &self,
        url: &str,
        folder: Option<&str>,
        filename: Option<&str>,
        notebook: Option<&str>,
        limits: &crate::fetch::FetchLimits,
        make_resolver: impl FnMut() -> R + Send + 'static,
    ) -> (
        Result<CommitOutcome, NbError>,
        Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.import_url_seamed(
            url,
            folder,
            filename,
            false,
            notebook,
            limits,
            make_resolver,
            &crate::convert::ConvertLimits::default(),
            crate::convert::CONVERT_PROGRAM,
            None,
        )
        .await
    }

    /// `import_url` with injectable fetch limits, resolver
    /// factory, conversion limits, converter program, and
    /// converter PATH value,
    /// returning the fetch worker-completion flag alongside the
    /// result. Production callers use [`Self::import_url`];
    /// crate-internal tests inject stub converters and tiny
    /// bounds underneath the same admission/commit pipeline.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn import_url_seamed<
        R: ureq::unversioned::resolver::Resolver + Send + 'static,
    >(
        &self,
        url: &str,
        folder: Option<&str>,
        filename: Option<&str>,
        convert: bool,
        notebook: Option<&str>,
        limits: &crate::fetch::FetchLimits,
        make_resolver: impl FnMut() -> R + Send + 'static,
        convert_limits: &crate::convert::ConvertLimits,
        convert_program: &str,
        convert_path_var: Option<std::ffi::OsString>,
    ) -> (
        Result<CommitOutcome, NbError>,
        Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        if !self.access_network {
            return (
                Err(NbError::ValidationError {
                    reason: "URL import is disabled (set access_network to allow network fetches)"
                        .to_string(),
                    location: None,
                }),
                None,
            );
        }
        if let Err(error) = crate::fetch::validate_initial_url(url) {
            return (Err(error), None);
        }
        if let Err(error) = self.validate_import_folder(folder) {
            return (Err(error), None);
        }
        let dest_override = match filename {
            Some(name) => match self.import_dest(folder, name) {
                Ok(dest) => Some(dest),
                Err(error) => {
                    return (Err(error), None);
                },
            },
            None => None,
        };
        let (fetched, done) =
            crate::fetch::fetch_with_completion(url, limits, make_resolver)
                .await;
        let result = async {
            let fetched = fetched?;
            let dest = match dest_override {
                Some(dest) => dest,
                None => {
                    let raw_name =
                        crate::fetch::derive_filename(&fetched.effective_url)
                            .ok_or_else(|| NbError::ValidationError {
                                reason: "import URL has no usable filename segment (supply a filename override)"
                                    .to_string(),
                                location: None,
                            })?;
                    self.import_dest(folder, &raw_name)?
                }
            };
            let content =
                String::from_utf8(fetched.bytes).map_err(|_| {
                    NbError::ValidationError {
                        reason:
                            "fetched body is not valid UTF-8 text (binary refused)"
                                .to_string(),
                        location: None,
                    }
                })?;
            let content = if convert {
                crate::convert::convert_html_on_path(
                    &content,
                    convert_program,
                    convert_path_var.as_deref(),
                    convert_limits,
                )
                .await?
            } else {
                content
            };
            self.commit_imported_content(content, dest, notebook).await
        }
        .await;
        (result, Some(done))
    }
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use crate::Config;
    use crate::fetch::{
        BlockingResolver, FetchLimits, GateReleaseOnDrop, StopOnDrop,
        counting_listener,
    };
    use crate::testing::NbTestEnv;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    fn git_stdout(root: &Path, args: &[&str]) -> String {
        let mut cmd = std::process::Command::new("git");
        crate::git_env::scrub_git_env_std(&mut cmd);
        let output =
            cmd.current_dir(root).args(args).output().expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn listing(root: &Path) -> Vec<String> {
        fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .expect("read dir")
                .map(|e| e.expect("entry").path())
                .collect();
            entries.sort();
            for path in entries {
                let rel = format!(
                    "{prefix}{}",
                    path.file_name().expect("name").to_string_lossy()
                );
                if path.is_dir()
                    && path.file_name().is_some_and(|n| n != ".git")
                {
                    walk(&path, &format!("{rel}/"), out);
                } else {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        walk(root, "", &mut out);
        out
    }

    #[tokio::test]
    async fn injected_lookup_timeout_leaves_no_notebook_effects() {
        let env = NbTestEnv::new_hermetic().expect("native fixture");
        // No process-env mutation: the client is aimed at the
        // fixture store through the test-only store-root override,
        // safe under threaded `cargo test` runs.
        let root = env.nb_dir().join(env.notebook());
        let head_before = git_stdout(&root, &["rev-parse", "HEAD"]);
        let index_before =
            std::fs::read(root.join(".index")).expect("read index");
        let listing_before = listing(&root);

        let (addr, hits, stop, handle) = counting_listener();
        let entered = Arc::new(AtomicBool::new(false));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let _gate_guard = GateReleaseOnDrop(gate.clone());
        let _stop_guard = StopOnDrop(stop.clone());
        let entered_clone = entered.clone();
        let gate_clone = gate.clone();
        let make_resolver = move || BlockingResolver {
            entered: entered_clone.clone(),
            gate: gate_clone.clone(),
            addr,
        };
        let mut client = NbClient::new(&Config {
            notebook: Some(env.notebook().to_string()),
            create_notebook: false,
            allow_top_level_notes: true,
            access_network: true,
            ..Config::default()
        })
        .expect("client");
        client.store_root_override = Some(env.nb_dir().to_path_buf());
        let limits = FetchLimits {
            max_redirects: 5,
            timeout: Duration::from_millis(200),
            max_body: 1024,
        };
        let started = Instant::now();
        let (result, worker_done) = tokio::time::timeout(
            Duration::from_secs(2),
            client.import_url_with_fetch(
                "http://blocked.example/item.md",
                None,
                None,
                None,
                &limits,
                make_resolver,
            ),
        )
        .await
        .expect("watchdog: caller deadline regressed (import never returned)");
        let worker_done =
            worker_done.expect("fetch started: completion flag present");
        assert!(entered.load(Ordering::SeqCst), "resolver must be entered");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "import must fail within budget+grace: {:?}",
            started.elapsed()
        );
        assert!(
            matches!(
                result,
                Err(NbError::FetchFailed { ref reason, .. }) if reason == "timeout"
            ),
            "got {result:?}"
        );
        assert!(
            !worker_done.load(Ordering::SeqCst),
            "worker is still blocked at caller return (late completion pending)"
        );

        // Release a late successful resolution underneath the
        // production deadline boundary and synchronize on worker
        // completion: no connect, no admission, no notebook effect.
        let (lock, cvar) = &*gate;
        *lock.lock().expect("gate lock") = true;
        cvar.notify_all();
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while !worker_done.load(Ordering::SeqCst)
            && Instant::now() < wait_deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(worker_done.load(Ordering::SeqCst), "worker must complete");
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
            "late resolution never connects"
        );
        assert_eq!(head_before, git_stdout(&root, &["rev-parse", "HEAD"]));
        assert_eq!(
            index_before,
            std::fs::read(root.join(".index")).expect("read index")
        );
        assert_eq!(
            listing_before,
            listing(&root),
            "worktree listing unchanged"
        );
        assert!(!root.join("item.md").exists());
    }
}
