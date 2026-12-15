//! Bounded URL fetch for opt-in URL import (`import_url`).
//!
//! One absolute deadline is fixed by the async caller *before*
//! submission to the blocking pool. It is enforced at three
//! points, so expiry can never reach admission: the caller races
//! the join against the deadline (queueing counts), the worker
//! rechecks it between hops and applies the remaining budget to
//! every hop's ureq timeouts (global/resolve/connect), and a
//! successful handoff arriving after the deadline is discarded
//! as a timeout instead of being admitted.
//!
//! Lookup deadlines use a shared production boundary:
//! `DeadlineResolver` wraps whichever resolver performs the
//! lookup (production: ureq's default; tests: a blocking fake)
//! and discards any result — success included — that arrives
//! after the deadline, before any connection is attempted.
//! Locked-version behavior (ureq 3.6.0, verified against its
//! source): the default resolver spawns an OS lookup thread and
//! bounds the *wait* with `recv_timeout`, returning
//! `Error::Timeout` on expiry and discarding the late result.
//! The lookup itself is not cancelled; this module guarantees
//! bounded call completion and no connection/admission after
//! the deadline, and claims nothing more.
//!
//! Diagnostics are sanitized projections — `FetchFailed.url` is
//! `scheme://host[:port]` and `reason` a fixed category; raw
//! client errors and URL tokens never reach public errors.

use std::io::Read as _;
use std::time::{Duration, Instant};

use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::error::NbError;

/// Production fetch bounds.
#[derive(Debug, Clone)]
pub(super) struct FetchLimits {
    pub(super) max_redirects: usize,
    pub(super) timeout: Duration,
    pub(super) max_body: usize,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            max_redirects: 5,
            timeout: Duration::from_secs(30),
            max_body: 10 * 1024 * 1024,
        }
    }
}

/// Successful fetch: decoded body bytes and the effective
/// (post-redirect) URL.
#[derive(Debug)]
pub(super) struct Fetched {
    pub(super) bytes: Vec<u8>,
    pub(super) effective_url: String,
}

const CAT_TIMEOUT: &str = "timeout";
const CAT_DNS: &str = "dns failed";
const CAT_CONNECT: &str = "connect failed";
const CAT_TLS: &str = "tls failed";
const CAT_READ: &str = "read failed";
const CAT_TOO_MANY_REDIRECTS: &str = "too many redirects";
const CAT_REDIRECT_REFUSED: &str = "redirect refused";
const CAT_DOWNGRADE: &str = "redirect downgrade refused";
const CAT_MALFORMED_REDIRECT: &str = "malformed redirect";
const CAT_BODY_EXCEEDS: &str = "body exceeds limit";
const CAT_WORKER: &str = "worker failed";

const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];

fn validation(reason: &str) -> NbError {
    NbError::ValidationError {
        reason: reason.to_string(),
        location: None,
    }
}

fn fetch_failed(url: &str, reason: &str) -> NbError {
    NbError::FetchFailed {
        url: projection(url),
        reason: reason.to_string(),
    }
}

/// URL split at `scheme://authority/rest`.
struct UrlParts<'a> {
    scheme: String,
    authority: &'a str,
    rest: &'a str,
}

fn split_url(url: &str) -> Option<UrlParts<'_>> {
    let (scheme, after) = url.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    Some(UrlParts {
        scheme: scheme.to_ascii_lowercase(),
        authority: &after[..end],
        rest: &after[end..],
    })
}

fn authority_has_userinfo(authority: &str) -> bool {
    authority.contains('@')
}

/// Sanitized `scheme://host[:port]` projection: authority with
/// any userinfo defensively stripped, never path/query/fragment.
pub(super) fn projection(url: &str) -> String {
    match split_url(url) {
        Some(parts) => {
            let authority = parts.authority.rsplit('@').next().unwrap_or("");
            format!("{}://{}", parts.scheme, authority)
        },
        None => "invalid-url".to_string(),
    }
}

/// Validate the caller-supplied initial URL before any I/O.
pub(super) fn validate_initial_url(url: &str) -> Result<(), NbError> {
    if url.trim().is_empty() {
        return Err(validation("import URL must not be empty"));
    }
    if url.chars().any(|c| c.is_control() || c == ' ') {
        return Err(validation("import URL is malformed"));
    }
    let Some(parts) = split_url(url) else {
        return Err(validation("import URL must be an absolute http(s) URL"));
    };
    if parts.scheme != "http" && parts.scheme != "https" {
        return Err(validation(
            "import URL must use http or https (other schemes refused)",
        ));
    }
    if authority_has_userinfo(parts.authority) {
        return Err(validation(
            "import URL must not contain userinfo (credentials refused)",
        ));
    }
    if parts.authority.is_empty() {
        return Err(validation("import URL is malformed"));
    }
    if ureq::http::Uri::try_from(url).is_err() {
        return Err(validation("import URL is malformed"));
    }
    Ok(())
}

/// Why a redirect hop was refused, as a sanitized category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HopReject {
    MalformedRedirect,
    RedirectRefused,
    DowngradeRefused,
}

impl HopReject {
    fn category(self) -> &'static str {
        match self {
            HopReject::MalformedRedirect => CAT_MALFORMED_REDIRECT,
            HopReject::RedirectRefused => CAT_REDIRECT_REFUSED,
            HopReject::DowngradeRefused => CAT_DOWNGRADE,
        }
    }
}

fn scheme_is_valid(scheme: &str) -> bool {
    scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// RFC 3986 §5.2.4 dot-segment removal. Empty segments (repeated
/// separators) are significant and preserved.
fn remove_dot_segments(path: &str) -> String {
    fn pop_last_segment(output: &mut String) {
        match output.rfind('/') {
            Some(idx) => output.truncate(idx),
            None => output.clear(),
        }
    }
    let mut input = path.to_string();
    let mut output = String::new();
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../") {
            input = rest.to_string();
        } else if let Some(rest) = input.strip_prefix("./") {
            input = rest.to_string();
        } else if let Some(rest) = input.strip_prefix("/./") {
            input = format!("/{rest}");
        } else if input == "/." {
            input = "/".to_string();
        } else if let Some(rest) = input.strip_prefix("/../") {
            input = format!("/{rest}");
            pop_last_segment(&mut output);
        } else if input == "/.." {
            input = "/".to_string();
            pop_last_segment(&mut output);
        } else if input == "." || input == ".." {
            input.clear();
        } else {
            // Move the first segment (including any leading '/')
            // to the output.
            let start = usize::from(input.starts_with('/'));
            let end = input[start..]
                .find('/')
                .map(|idx| start + idx)
                .unwrap_or(input.len());
            output.push_str(&input[..end]);
            input = input[end..].to_string();
        }
    }
    output
}

/// Resolve a `Location` value against the current URL.
/// RFC 3986 §5.3 reference resolution (subset): absolute URI,
/// scheme-relative, absolute-path, relative-path, and
/// query-only references. A reference carrying a non-http(s)
/// scheme — with or without hierarchical `//` authority — is
/// refused here, before any request.
fn resolve_location(
    current: &str,
    location: &str,
) -> Result<String, HopReject> {
    let location = location.trim();
    if location.is_empty()
        || location.chars().any(|c| c.is_control() || c == ' ')
    {
        return Err(HopReject::MalformedRedirect);
    }
    let location = location.split('#').next().unwrap_or("");
    if location.is_empty() {
        return Err(HopReject::MalformedRedirect);
    }
    let current_parts = split_url(current)
        .filter(|p| p.scheme == "http" || p.scheme == "https")
        .ok_or(HopReject::MalformedRedirect)?;
    // Scheme detection: a ':' before any '/', '?', or '#' marks
    // an absolute reference whose scheme must be validated.
    let first_special = location.find([':', '/', '?']);
    if let Some(idx) = first_special
        && location.as_bytes()[idx] == b':'
    {
        let scheme = &location[..idx];
        if !scheme_is_valid(scheme) {
            return Err(HopReject::MalformedRedirect);
        }
        let scheme_lower = scheme.to_ascii_lowercase();
        if scheme_lower != "http" && scheme_lower != "https" {
            return Err(HopReject::RedirectRefused);
        }
        if !location[idx + 1..].starts_with("//") {
            return Err(HopReject::MalformedRedirect);
        }
        return Ok(location.to_string());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("{}://{}", current_parts.scheme, rest));
    }
    let (loc_path, query) = match location.split_once('?') {
        Some((path, q)) => (path, format!("?{q}")),
        None => (location, String::new()),
    };
    let current_path = current_parts
        .rest
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .to_string();
    if loc_path.is_empty() {
        // Query-only reference: inherit the current path
        // verbatim — dot segments in the base are literal here,
        // not normalized away.
        let base_path =
            current_parts.rest.split(['?', '#']).next().unwrap_or("/");
        return Ok(format!(
            "{}://{}{}{}",
            current_parts.scheme, current_parts.authority, base_path, query
        ));
    }
    let merged = if loc_path.starts_with('/') {
        loc_path.to_string()
    } else {
        let dir = match current_path.rfind('/') {
            Some(idx) => current_path[..=idx].to_string(),
            None => "/".to_string(),
        };
        format!("{dir}{loc_path}")
    };
    Ok(format!(
        "{}://{}{}{}",
        current_parts.scheme,
        current_parts.authority,
        remove_dot_segments(&merged),
        query
    ))
}

/// Validate a resolved hop before it is requested.
fn validate_hop(previous: &str, next: &str) -> Result<(), HopReject> {
    let prev = split_url(previous).ok_or(HopReject::MalformedRedirect)?;
    let next_parts = split_url(next).ok_or(HopReject::MalformedRedirect)?;
    if next_parts.scheme != "http" && next_parts.scheme != "https" {
        return Err(HopReject::RedirectRefused);
    }
    if authority_has_userinfo(next_parts.authority) {
        return Err(HopReject::RedirectRefused);
    }
    if next_parts.authority.is_empty() {
        return Err(HopReject::MalformedRedirect);
    }
    if ureq::http::Uri::try_from(next).is_err() {
        return Err(HopReject::MalformedRedirect);
    }
    if prev.scheme == "https" && next_parts.scheme == "http" {
        return Err(HopReject::DowngradeRefused);
    }
    Ok(())
}

fn percent_decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment.get(i + 1..i + 3)?;
            let value = u8::from_str_radix(hex, 16).ok()?;
            out.push(value);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Derive the default filename from the effective URL: last
/// non-empty path segment, percent-decoded. `None` when the
/// effective URL has no usable segment.
pub(super) fn derive_filename(effective_url: &str) -> Option<String> {
    let parts = split_url(effective_url)?;
    let path = parts.rest.split(['?', '#']).next().unwrap_or("");
    let segment = path.split('/').rfind(|s| !s.is_empty())?;
    if segment == "." || segment == ".." {
        return None;
    }
    percent_decode(segment)
}

/// Whether a body-read `io` error is a timeout in substance.
/// ureq surfaces its own timeouts through `Error::into_io`,
/// which wraps non-io errors as `io::Error::other(ureq::Error)`
/// (kind `Other`, typed inner retained) — classify that cause
/// directly instead of relabeling by deadline proximity. Plain
/// socket timeouts keep their kind. No raw-OS-code fallback:
/// code meanings collide across platforms (e.g. 110 is
/// `ERROR_OPEN_FAILED` on Windows, not a timeout), and no second
/// timeout shape has been observed in locked-ureq behavior.
fn is_timeout_error(error: &std::io::Error) -> bool {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        return true;
    }
    if let Some(inner) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
    {
        return matches!(inner, ureq::Error::Timeout(_));
    }
    false
}

fn categorize_call_error(error: &ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => CAT_TIMEOUT.to_string(),
        ureq::Error::HostNotFound => CAT_DNS.to_string(),
        ureq::Error::StatusCode(code) => format!("http status {code}"),
        ureq::Error::Tls(_) => CAT_TLS.to_string(),
        ureq::Error::Rustls(_) => CAT_TLS.to_string(),
        ureq::Error::ConnectionFailed => CAT_CONNECT.to_string(),
        ureq::Error::Io(io) => {
            if matches!(
                io.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                CAT_TIMEOUT.to_string()
            } else {
                CAT_CONNECT.to_string()
            }
        },
        ureq::Error::BadUri(_) => CAT_MALFORMED_REDIRECT.to_string(),
        ureq::Error::TooManyRedirects => CAT_TOO_MANY_REDIRECTS.to_string(),
        ureq::Error::BodyExceedsLimit(_) => CAT_BODY_EXCEEDS.to_string(),
        ureq::Error::Protocol(_) | ureq::Error::Http(_) => {
            CAT_READ.to_string()
        },
        // RedirectFailed / InvalidProxyUrl / Pem / NativeTls and
        // closed-world variants: never embed the raw error.
        _ => CAT_CONNECT.to_string(),
    }
}

/// Production deadline boundary around any resolver: a result
/// (success included) that arrives after the deadline is
/// discarded as a timeout before ureq attempts a connection.
/// This is the shared boundary the blocked-lookup test injects
/// underneath — the fake lookup itself has no timeout logic.
#[derive(Debug)]
struct DeadlineResolver<R: Resolver> {
    inner: R,
    deadline: Instant,
}

impl<R: Resolver> Resolver for DeadlineResolver<R> {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let result = self.inner.resolve(uri, config, timeout);
        if Instant::now() > self.deadline {
            return Err(ureq::Error::Timeout(timeout.reason));
        }
        result
    }
}

/// Blocking fetch loop shared by production and tests.
/// `deadline` is the caller-fixed absolute instant; every hop's
/// ureq budgets are the remaining time to it, rechecked between
/// hops. `make_resolver` supplies a fresh lookup operation per
/// hop (production: ureq's default resolver; tests: a blocking
/// fake underneath the same `DeadlineResolver` boundary).
/// `tls_config` is a test-only seam (production passes `None`).
pub(super) fn fetch_blocking<R: Resolver>(
    initial_url: &str,
    limits: &FetchLimits,
    deadline: Instant,
    mut make_resolver: impl FnMut() -> R,
    tls_config: Option<ureq::tls::TlsConfig>,
    active_hop: &std::sync::Arc<std::sync::Mutex<String>>,
) -> Result<Fetched, NbError> {
    let mut current = initial_url.to_string();
    let mut followed = 0usize;
    loop {
        *active_hop
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = current.clone();
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| fetch_failed(&current, CAT_TIMEOUT))?;
        let mut builder = ureq::Agent::config_builder()
            .max_redirects(0)
            .proxy(None)
            .timeout_global(Some(remaining))
            .timeout_resolve(Some(remaining))
            .timeout_connect(Some(remaining));
        if let Some(tls) = &tls_config {
            builder = builder.tls_config(tls.clone());
        }
        let agent = ureq::Agent::with_parts(
            builder.build(),
            DefaultConnector::default(),
            DeadlineResolver {
                inner: make_resolver(),
                deadline,
            },
        );
        let mut response = match agent.get(&current).call() {
            Ok(response) => response,
            Err(error) => {
                return Err(fetch_failed(
                    &current,
                    &categorize_call_error(&error),
                ));
            },
        };
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            let mut reader = response.body_mut().as_reader();
            let mut bytes: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if bytes.len() + n > limits.max_body {
                            return Err(fetch_failed(
                                &current,
                                CAT_BODY_EXCEEDS,
                            ));
                        }
                        bytes.extend_from_slice(&chunk[..n]);
                    },
                    Err(error) => {
                        let timed_out = is_timeout_error(&error)
                            || Instant::now() >= deadline;
                        return Err(fetch_failed(
                            &current,
                            if timed_out { CAT_TIMEOUT } else { CAT_READ },
                        ));
                    },
                }
            }
            return Ok(Fetched {
                bytes,
                effective_url: current,
            });
        }
        if REDIRECT_STATUSES.contains(&status) {
            if followed >= limits.max_redirects {
                return Err(fetch_failed(&current, CAT_TOO_MANY_REDIRECTS));
            }
            let location = response
                .headers()
                .get(ureq::http::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| {
                    fetch_failed(&current, CAT_MALFORMED_REDIRECT)
                })?;
            let next = resolve_location(&current, location)
                .map_err(|reject| fetch_failed(&current, reject.category()))?;
            validate_hop(&current, &next)
                .map_err(|reject| fetch_failed(&current, reject.category()))?;
            followed += 1;
            current = next;
            continue;
        }
        let reason = if status >= 400 {
            format!("http status {status}")
        } else {
            format!("unexpected status {status}")
        };
        return Err(fetch_failed(&current, &reason));
    }
}

/// Async entry with a resolver factory (production passes the
/// default resolver factory; tests inject underneath the same
/// deadline boundary). The deadline is fixed here, before
/// submission to the blocking pool, and enforced at the caller
/// (queueing counts), in the worker (per-hop remaining budgets
/// and the `DeadlineResolver` discard), and at handoff (a result
/// arriving after the deadline is a timeout, never admitted).
/// Caller-side timeouts report the *active hop's* sanitized
/// projection, tracked by the worker per hop.
#[cfg(test)]
pub(super) async fn fetch_url_with<R: Resolver + Send + 'static>(
    url: &str,
    limits: &FetchLimits,
    make_resolver: impl FnMut() -> R + Send + 'static,
) -> Result<Fetched, NbError> {
    fetch_with_completion(url, limits, make_resolver).await.0
}

/// Deadline-enforced fetch returning the worker-completion flag
/// alongside the result. The flag flips when the blocking worker
/// has fully finished (including after a caller-side timeout
/// already returned), synchronizing late-worker cleanup for
/// tests and diagnostics: after the flag is set, no late
/// connection or admission can still be in flight.
pub(super) async fn fetch_with_completion<R: Resolver + Send + 'static>(
    url: &str,
    limits: &FetchLimits,
    make_resolver: impl FnMut() -> R + Send + 'static,
) -> (
    Result<Fetched, NbError>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct DoneOnDrop(std::sync::Arc<AtomicBool>);
    impl Drop for DoneOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let deadline = Instant::now() + limits.timeout;
    let tokio_deadline = tokio::time::Instant::from_std(deadline);
    let initial = url.to_string();
    let worker_url = url.to_string();
    let worker_limits = limits.clone();
    let active_hop =
        std::sync::Arc::new(std::sync::Mutex::new(initial.clone()));
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let active_worker = active_hop.clone();
    let done_worker = done.clone();
    let handle = tokio::task::spawn_blocking(move || {
        let _done = DoneOnDrop(done_worker);
        fetch_blocking(
            &worker_url,
            &worker_limits,
            deadline,
            make_resolver,
            None,
            &active_worker,
        )
    });
    let active_snapshot = |fallback: &str| -> String {
        let locked = active_hop
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if locked.is_empty() {
            fallback.to_string()
        } else {
            locked
        }
    };
    let result = match tokio::time::timeout_at(tokio_deadline, handle).await {
        Ok(Ok(result)) => {
            if Instant::now() > deadline {
                Err(fetch_failed(&active_snapshot(&initial), CAT_TIMEOUT))
            } else {
                result
            }
        },
        Ok(Err(_join)) => Err(fetch_failed(&initial, CAT_WORKER)),
        Err(_elapsed) => {
            Err(fetch_failed(&active_snapshot(&initial), CAT_TIMEOUT))
        },
    };
    (result, done)
}

#[cfg(test)]
#[cfg(test)]
use std::net::TcpListener;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::{Arc, Condvar, Mutex};

/// Fake lookup with NO timeout logic of its own: blocks until
/// released, then succeeds with a loopback address. All
/// deadline enforcement lives in the shared production
/// boundary around it (caller race + DeadlineResolver).
#[cfg(test)]
#[derive(Debug)]
pub(super) struct BlockingResolver {
    pub(super) entered: Arc<AtomicBool>,
    pub(super) gate: Arc<(Mutex<bool>, Condvar)>,
    pub(super) addr: std::net::SocketAddr,
}

#[cfg(test)]
impl Resolver for BlockingResolver {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        self.entered.store(true, Ordering::SeqCst);
        let (lock, cvar) = &*self.gate;
        let mut released = lock.lock().expect("gate lock");
        while !*released {
            released = cvar.wait(released).expect("gate lock");
        }
        let mut addrs = ResolvedSocketAddrs::from_fn(|_| self.addr);
        addrs.truncate(1);
        Ok(addrs)
    }
}

/// Counting loopback listener: records every accepted
/// connection until `stop` is set.
/// Release-on-drop guard for blocking-resolver gates: dropping
/// (including panic unwinding) opens the gate so a blocked
/// worker can always finish during teardown.
#[cfg(test)]
pub(super) struct GateReleaseOnDrop(pub(super) Arc<(Mutex<bool>, Condvar)>);

#[cfg(test)]
impl Drop for GateReleaseOnDrop {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        *lock.lock().unwrap_or_else(|poison| poison.into_inner()) = true;
        cvar.notify_all();
    }
}

/// Stop-on-drop guard for counting-listener threads.
#[cfg(test)]
pub(super) struct StopOnDrop(pub(super) Arc<AtomicBool>);

#[cfg(test)]
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
pub(super) fn counting_listener() -> (
    std::net::SocketAddr,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
    std::thread::JoinHandle<TcpListener>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_thread = hits.clone();
    let stop_thread = stop.clone();
    let handle = std::thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((_stream, _)) => {
                    hits_thread.fetch_add(1, Ordering::SeqCst);
                },
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                },
                Err(_) => break,
            }
        }
        listener
    });
    (addr, hits, stop, handle)
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
