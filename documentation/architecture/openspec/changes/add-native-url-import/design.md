## Context

File import (`NbClient::import_note`, `src/client/write.rs`) refuses
URL-shaped sources before any I/O. The admission pipeline after the
source read is source-agnostic: bytes are UTF-8 checked, the
destination name is resolved/mangled/confined, and the note commits
through the transaction pipeline with hard `PathCollision`.
Constraints carried in from the operator ruling (2026-12-14) and
`todos/api/16`: default-deny preserves the hermetic default; bounded
fetch (redirects, size, timeout) is a requirement, not an option;
post-fetch bytes go through the same pipeline; the HTTP client choice
is Tier-1 reviewed; default runs must prove zero egress, not merely
zero `nb` spawns.

## Goals / Non-Goals

**Goals:**

- `import_url` behind `Config.access_network` (default `false`)
  delivers `nb import <url>` parity for asked-for URLs.
- Fetch is bounded by construction and deterministic: no ambient
  proxy environment, no unbounded waits, no unbounded bodies.
- Fetched bytes are admitted exactly like file bytes; one pipeline,
  one outcome shape.

**Non-Goals:**

- No proxy-configuration surface, cookie persistence, or connection
  pooling across calls.
- No `ImportSource` enum generalization of `import_note` (see
  Decisions); no URL support in `Transaction` plans.
- No content-type negotiation or transcoding: `Content-Type` is
  ignored and the UTF-8 rule decides, exactly as for files.
- No convert support (deferred per `todos/api/19`).

## Decisions

### D1: Additive `import_url` method; `import_note` unchanged

A new `import_url(&str, folder, filename, notebook)` entry point
shares an internal bytes-admission helper with `import_note`.
Generalizing `import_note` to an `ImportSource` enum would churn the
just-migrated 0.5.0 signature for no behavioral gain; additive is
smaller and keeps the file path's refusal (existing downstream
diagnostics) byte-stable.

### D2: `access_network: bool = false` gates before any network activity

The opt-out refusal happens before DNS, connect, or TLS, and its
message names `access_network` as the remediation. `import_note`'s
existing URL refusal message is unchanged.

Destination authority is a trusted-source contract, stated
truthfully: **this API is for trusted URL sources.** The caller
supplies one initial URL and the library follows server-generated
redirects internally with no caller hook, so checking the initial
URL cannot authorize subsequent redirects. An initial URL check
does not authorize subsequent redirects. Consumers SHALL NOT
expose `import_url` to untrusted URL selection unless they
independently enforce destination policy for every actual
connection (including redirects and DNS resolution) — the library
offers no per-hop callback or allowlist. Within that contract,
any `http`/`https` destination is fetchable after opt-in —
including loopback, private, and link-local addresses (loopback
is how the test suite and legitimate local tools use this) — and
the library imposes no allow/deny destination policy beyond the
rules it can enforce itself: scheme restriction, userinfo refusal
(D4), and **refusal of HTTPS-to-HTTP downgrade redirects**.

### D3: ureq (blocking) driven via `tokio::task::spawn_blocking`, manual redirect loop

`ureq` 3.x is a blocking HTTP client with a small dependency tree
and rustls TLS (version pinned to the `3` series in `Cargo.toml`
and locked; builder names below verified against ureq 3.x docs at
proposal time and re-verified at implementation). The public API
is async, so the fetch runs on the blocking pool; a join failure
maps to `FetchFailed`, never a panic. The `Agent` is built per
call via `Agent::config_builder()` (no cross-call
pooling/cookies), configured:

- `max_redirects(0)` — redirects are followed manually (below),
  never blindly by the client, so every hop passes destination
  policy (scheme, userinfo, downgrade) before it is requested.
- `timeout_global(remaining)` — set per hop to the remaining
  overall budget (see deadline accounting below); ureq's global
  timeout spans lookup through body read for that request. The
  phase budgets `timeout_resolve(remaining)` and
  `timeout_connect(remaining)` are set to the same remaining
  budget per hop so the lookup and connection/TLS phases are
  individually bounded by it (semantics re-verified against the
  locked ureq version at implementation).
- `proxy(None)` — ambient `*_PROXY` environment is ignored so
  library behavior is deterministic under hook/CI environments;
  proxy support can be revisited as its own proposal.
- TLS: rustls-backed, no native-tls/OpenSSL dependency.
  `http_status_as_error` stays at its default behavior for
  terminal responses; redirect statuses are handled by the loop.

Redirect loop (per hop, in the worker):

1. Request the current URL. Statuses 301, 302, 303, 307, 308 are
   redirects (the method is always GET, so no method rewriting
   applies). Any 2xx is the only admissible final response. Every
   other status — other 3xx (including a redirect status without
   a usable `Location`), 4xx, 5xx — fails `FetchFailed`.
2. For a redirect, resolve `Location` against the current URL
   (absolute URI, scheme-relative `//host/path`, absolute-path
   `/path`, or relative path merged against the current path).
   Unparseable resolutions fail as `malformed redirect`.
3. Validate the resolved hop before requesting it: `http`/`https`
   scheme only, no userinfo, and no HTTPS→HTTP downgrade. Any
   violation fails `FetchFailed` with the corresponding sanitized
   category; the hop is never requested.
4. More than 5 redirects fails `too many redirects`.

Body: read the final 2xx body through a limit reader so the
**decoded** byte count admitted never exceeds the 10 MiB cap
(exceeding it fails mid-read as `body exceeds limit`; a body of
exactly the cap admits). `Content-Encoding` decoding, if any, is
ureq's; the cap binds the decoded bytes the admission pipeline
sees, so compression cannot smuggle an over-cap body in memory.

Deadline accounting: the async caller fixes one absolute
deadline before submitting to the blocking pool, so queueing
counts against the budget. It is enforced at the caller (the
join is raced against the deadline and a post-deadline handoff
is discarded as a timeout, never admitted), in the worker
(per-hop remaining budgets, rechecked between hops so slow
chains cannot stack allowances), and at the resolver boundary
(`DeadlineResolver` wraps the lookup operation and discards any
result — success included — that arrives after the deadline,
before any connection is attempted).

Bounded wait is not lookup cancellation: most platforms have no
async hostname lookup, so ureq performs the OS lookup on a side
thread and bounds the *wait* by receiving with the timeout
(upstream `resolver` source, consulted in review; the locked
version will be re-verified at implementation). What this design
guarantees is observer behavior — the API call completes typed
within budget and nothing connects or is admitted after the
deadline. What it does not claim: the OS lookup thread is
cancelled. A late lookup result is discarded by ureq; no
credential of ours promotes it into a connection after the caller
has been failed.

Alternatives considered: `reqwest` (async-native but a materially
larger dependency and feature surface for one bounded GET whose
redirects we must intercept anyway); a hand-rolled HTTP/1.1
client (TLS and redirect correctness burden not justified);
letting ureq follow redirects itself (rejected: per-hop policy —
userinfo, downgrade — could not be enforced before the hop
request). Tier-1 confirmed ureq/rustls as a reasonable candidate
in review; this design takes that confirmation as settled unless
reopened with cause.

### D4: URL validation phased around the fetch

Before any connection attempt: input must be non-empty, parse as
an absolute `http`/`https` URL, and carry **no userinfo**
(`scheme://user[:password]@host` refuses — credentials in URLs
must never reach logs or errors). An explicit filename override
is validated up front with the same notebook-independent checks
as file import, so an invalid override refuses before fetching.

Filename derivation when no override is given needs the effective
URL, which exists only after redirects complete. Phasing is
therefore explicit: fetch → derive the last non-empty path
segment of the effective URL (percent-decoded UTF-8) → validate
the derived name → only then create/mutate the notebook. An
underivable derived name fails `ValidationError` after the fetch
but before any notebook creation or mutation (test: missing
notebook stays missing). The derived name then goes through the
identical mangling/confinement rules as a file basename.

### D5: Error taxonomy with sanitized diagnostics

Diagnostics are projections, never echoes. A URL can contain
path/query tokens even with userinfo rejected, and underlying
client errors can embed redirect values; neither may leak into
public errors, logs, or downstream structured errors.

- Policy/shape refusals (opt-out, scheme, malformed URL,
  userinfo present, filename derivation): `ValidationError`,
  same variant as today's URL refusal. Redirect-hop policy
  violations surface as `FetchFailed` categories instead (the
  initial URL was valid; the server's hop was not).
- Fetch failures: `NbError::FetchFailed { url, reason }` where
  `url` is the sanitized projection `scheme://host[:port]` of the
  failing hop's URL (no userinfo, path, query, or fragment) and
  `reason` is one of a fixed set of category strings: `dns
  failed`, `connect failed`, `tls failed`, `timeout`, `too many
  redirects`, `redirect refused`, `redirect downgrade refused`,
  `malformed redirect`, `body exceeds limit`, `http status NNN`,
  `unexpected status NNN`, `worker failed`. The implementation
  maps ureq errors to categories; it must never format the raw
  ureq error or any URL/header value into `reason`. Numeric
  status codes are safe and retained.
- Post-fetch admission failures reuse the file path's exact typed
  refusals so downstream diagnostics stay 1:1.

### D6: Testable limits

The internal fetch helper takes its limits (redirects, timeout,
body cap) as parameters; production passes the D3 constants, tests
inject tiny values so timeout/size cases run in milliseconds. Tests
use a loopback `TcpListener` server on `127.0.0.1` with canned
responses — hermetic, no external network — on all platforms. The
opt-out case binds a listener and asserts zero accepted connections
plus the refusal, proving no egress attempt. The hermetic gate
(`NB_API_TEST_NB=/nonexistent/nb`) must stay green. Redirect and
diagnostic rules are pinned with isolated fixtures: downgrade
refusal (hop never requested — server records hit count), malformed
and relative `Location` handling, redirect status without usable
`Location`, userinfo rejection, and sanitized diagnostics (a URL
carrying a query token fails with projection+category only, the
token appearing nowhere in the error). Limit pins use injected
small values: exact-cap body admits, cap+1 fails; a body stalled
mid-read and a slow multi-hop chain each return `FetchFailed`
within the injected overall budget. Lookup/connect phases are
pinned deterministically, never via unroutable addresses (ambient
routing makes those non-hermetic and possibly immediate): a
test-only injected `Resolver` with no timeout logic of its own
blocks until released and then returns a successful loopback
resolution underneath the shared production `DeadlineResolver`
boundary — with a small injected budget the caller must return
typed timeout while the lookup is still blocked (bounded wait
proven), and after release the late success must be discarded
with zero connections observed. Queueing is pinned with a
single-threaded blocking pool occupied by a gate task: the
queued fetch must time out at the caller with the resolver
never entered. The connect/TLS
phase is pinned with an HTTPS URL to a silent loopback listener
(observes the client handshake bytes, never speaks): the
handshake stalls and must fail typed `timeout` within the
injected budget. No test waits on real DNS or
ambient routes.

## Risks / Trade-offs

- **New network dependency in a hermetic-by-default library** —
  mitigated by default-deny, per-call bounded config, and the
  zero-connection test; the dependency enters the lockfile for all
  consumers even when unused (feature-gating `ureq` behind an
  optional Cargo feature is a Tier-1 decision point; the proposal's
  default is unconditional-but-small, matching tokio's precedent in
  this crate).
- **Blocking client in async API** — `spawn_blocking` isolates it;
  per-call `Agent` construction cost is negligible at import scale.
- **Redirect to a different origin** — allowed within the redirect
  cap and per-hop policy (matches `nb`/curl behavior), except
  HTTPS→HTTP downgrade which is refused. The API is for trusted
  URL sources: an initial-URL check cannot authorize
  server-generated redirects, and there is no per-hop callback —
  consumers who need per-connection destination enforcement must
  enforce it outside this API (e.g. egress proxy/firewall) or not
  expose untrusted URL selection at all (D2).
- **Manual redirect resolution** — relative-`Location` merging is
  implemented in the fetch loop (subset of RFC 3986 reference
  resolution); covered by isolated loopback fixtures for absolute,
  scheme-relative, absolute-path, and relative-path hops plus
  dot-segment cases. Residual risk is bounded by the hop cap and
  per-hop validation.
- **Timeout granularity** — one 30s overall deadline (remaining
  budget applied per hop) is crude but bounded; per-phase
  timeouts are a revisit only with evidence.
