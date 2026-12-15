## 1. Configuration and errors

- [ ] 1.1 Add `access_network: bool` (default `false`) to `Config` and its `Default` impl, with rustdoc stating the zero-egress default
- [ ] 1.2 Add `NbError::FetchFailed { url, reason }` to `src/error.rs` with serde round-trip coverage matching sibling variants
- [ ] 1.3 Audit downstream-facing exhaustive matches in-crate (`Config` literals, `NbError` matches) and update them for the new field/variant

## 2. Fetch layer

- [ ] 2.1 Add the `ureq` dependency (3.x series, rustls TLS, no native-tls) to `Cargo.toml`; re-verify builder names against the locked version
- [ ] 2.2 Implement the internal fetch helper: per-call `Agent` via `config_builder()` with `max_redirects(0)`, `proxy(None)`, per-hop `timeout_global(remaining)` plus `timeout_resolve(remaining)`/`timeout_connect(remaining)`; manual redirect loop (301/302/303/307/308, relative `Location` resolution, per-hop scheme/userinfo/downgrade validation, 5-hop cap); only final 2xx admitted; decoded body read under an explicit 10 MiB limit; one overall 30s deadline re-checked between hops; runs under `tokio::task::spawn_blocking` with admission only after successful join; limits/deadline and test resolver injection parameterized for tests. Verify against the locked ureq version's source that resolution bounds the wait (no lookup-cancellation claim) and record the finding in implementation notes
- [ ] 2.3 Validate before connect: non-empty, absolute `http`/`https`, no userinfo; map every failure to the fixed sanitized `FetchFailed` categories (`scheme://host[:port]` projection, never raw ureq error text); derive the filename from the effective URL's last non-empty percent-decoded path segment

## 3. Import integration

- [ ] 3.1 Add `NbClient::import_url` gated on `Config::access_network`: refusal (naming the flag) strictly before fetch when opted out; explicit filename override validated before fetch; on opt-in, fetch → derive/validate derived name → delegate to the shared bytes-admission/commit pipeline used by `import_note` (no notebook creation before derived-name validation)
- [ ] 3.2 Factor the shared pipeline so file and URL admission produce identical typed refusals and `CommitOutcome` shapes; URL `Content-Type` ignored
- [ ] 3.3 Update crate docs / `Config` docs for the opt-in, the trusted-URL-source contract (initial check does not authorize redirects; no exposure to untrusted selection without per-connection enforcement outside this API), bounded-wait-vs-lookup-cancellation semantics, and the pre-1.0 breaking-change audit entry points

## 4. Tests

- [ ] 4.1 Loopback-server integration tests (hermetic `127.0.0.1` listener, all platforms): 200 text import commits with outcome parity; filename derivation incl. redirect-to-final-path; override wins
- [ ] 4.2 Opt-out zero-egress test: loopback listener accepts no connection while `import_url` refuses with `ValidationError`
- [ ] 4.3 Failure tests with injected tiny limits: redirect overflow, exact-cap admits vs cap+1 fails, HTTP error status, non-redirect 3xx, malformed/non-http `Location`, stalled body and slow hop chain each return typed `FetchFailed` within the injected overall budget with nothing created (HEAD/index/worktree unchanged)
- [ ] 4.4 Lookup/connect deadline tests (deterministic, no unroutable addresses): injected blocking resolver proves lookup entry + typed timeout return while still blocked (bounded wait ≠ lookup cancellation; release and join in cleanup; late result never connected/admitted); HTTPS to silent loopback listener stalls handshake and fails typed within budget
- [ ] 4.5 Authority/diagnostic tests: HTTPS→HTTP downgrade refused with hop never requested (server hit count); userinfo URL refuses pre-connect; secret-bearing query token appears in neither `FetchFailed.url` (projection only) nor `reason` (fixed category); relative `Location` forms (scheme-relative, absolute-path, relative-path) import correctly
- [ ] 4.6 Admission parity tests: binary body refuses as file binary does; taken destination is hard `PathCollision`; non-`http(s)` scheme refuses before connect; invalid explicit override refuses pre-fetch (zero connections); underivable derived name refuses post-fetch with missing notebook still missing
- [ ] 4.7 Regression: `import_note` URL refusal byte-stable; hermetic gate green with `NB_API_TEST_NB=/nonexistent/nb`; full default suite green on Linux and Windows CI
