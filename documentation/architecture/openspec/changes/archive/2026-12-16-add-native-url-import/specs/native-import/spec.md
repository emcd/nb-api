## MODIFIED Requirements

### Requirement: File-only sources, URL refusal in spec

The system SHALL accept only local filesystem paths through file
import (`import_note`). URL-shaped sources (containing `://`)
passed to file import SHALL be refused with `ValidationError`
before any network or subprocess activity; no bytes are fetched and
`nb` is never consulted. URL import is a separate entry point
(`import_url`) governed by the URL import requirements below; its
existence SHALL NOT change file-import refusal behavior.

#### Scenario: URL source refused without network

- **WHEN** a URL-shaped source is passed to file import
- **THEN** the system SHALL refuse with `ValidationError` and perform zero network I/O and zero subprocess spawns

## ADDED Requirements

### Requirement: URL import behind access-network opt-in

`Config` SHALL carry `access_network: bool`, defaulting to `false`.
`NbClient::import_url(url, folder, filename, notebook)` SHALL
return `CommitOutcome` on success — the same outcome shape as file
import. When `access_network` is `false`, `import_url` SHALL refuse
with `ValidationError` naming `access_network` as the remediation,
before any DNS resolution, connection, or TLS activity.

#### Scenario: Opted-out URL import refuses without egress

- **WHEN** `access_network` is `false` (the default) and a caller
  invokes `import_url` for a loopback URL whose listener would
  accept a connection
- **THEN** the system SHALL return `ValidationError` and the
  listener SHALL accept zero connections

#### Scenario: Opted-in URL import commits like file import

- **WHEN** `access_network` is `true` and the URL serves valid
  UTF-8 text within all fetch limits
- **THEN** a new committed note SHALL exist with the fetched bytes
  and a `CommitOutcome` SHALL be returned (path, selector,
  numeric id, fingerprint), identical in shape to file import

### Requirement: Caller-authorized destination authority

The system SHALL provide URL import for trusted URL sources
only. After opt-in, any `http`/`https` destination the caller
chose is fetchable, including loopback, private, and link-local
addresses and redirect destinations on other origins within the
redirect cap, and the library SHALL NOT impose an allow/deny
destination policy. An initial URL check does not authorize
subsequent redirects: the API follows server-generated redirects
internally with no caller hook. Consumers SHALL NOT expose URL
import to untrusted URL selection unless they independently
enforce destination policy for every actual connection
(including redirects and DNS resolution) outside this API.
Documentation SHALL state this trusted-source contract. The
library SHALL refuse userinfo in URLs and HTTPS-to-HTTP downgrade
redirects (see bounded fetch).

#### Scenario: Loopback destination imports when opted in

- **WHEN** `access_network` is `true` and the URL targets a
  loopback server serving valid UTF-8 text
- **THEN** the import SHALL succeed like any other destination
  (destination policy is the caller's, not the library's)

#### Scenario: Userinfo URLs refuse before connect

- **WHEN** the initial URL contains userinfo (a user or
  user:password component before the host)
- **THEN** the system SHALL return `ValidationError` with zero
  connection attempts

### Requirement: Bounded fetch

The fetch SHALL be bounded by construction across all hops: at
most 5 redirects, one overall 30-second deadline spanning lookup,
connection, TLS, redirects, and body read, and a 10 MiB cap on
decoded body bytes admitted (a body of exactly the cap admits;
exceeding it fails during the read). Ambient proxy environment
variables SHALL NOT affect the fetch. Only `http` and `https`
URLs SHALL be fetched, at the initial URL and at every redirect
hop; other schemes, malformed URLs, empty input, and userinfo
SHALL refuse before the corresponding request. Redirects SHALL
be followed hop-by-hop under library control (301/302/303/307/308
with a resolvable `Location`); HTTPS-to-HTTP downgrade hops SHALL
be refused without being requested. Only a final 2xx response is
admissible. Failures SHALL return `NbError::FetchFailed` whose
`url` is the sanitized projection `scheme://host[:port]` of the
failing hop and whose `reason` is a fixed sanitized category —
neither field SHALL contain userinfo, path/query/fragment tokens,
header values, or raw underlying client error text. Fetch
failures SHALL create nothing.

#### Scenario: Redirect chain within cap imports

- **WHEN** the URL redirects (within the cap, including relative
  `Location` values) to a final 2xx response with valid UTF-8 text
- **THEN** the final body SHALL be imported

#### Scenario: Redirect overflow fails typed

- **WHEN** the URL redirects more than 5 times
- **THEN** the system SHALL return `FetchFailed` and create nothing

#### Scenario: Downgrade redirect refused without request

- **WHEN** an HTTPS URL redirects to an HTTP URL
- **THEN** the system SHALL return `FetchFailed` (downgrade
  refused) and the HTTP hop SHALL never be requested

#### Scenario: Malformed or destinationless redirect fails typed

- **WHEN** a redirect response carries an unparseable `Location`,
  a non-`http(s)` resolved scheme, or no usable destination
- **THEN** the system SHALL return `FetchFailed` and create nothing

#### Scenario: Exact-cap body admits, over-cap fails

- **WHEN** the decoded body is exactly 10 MiB versus larger than
  10 MiB (tested at injected scale)
- **THEN** the exact-cap body SHALL import and the over-cap body
  SHALL return `FetchFailed` during the read, creating nothing

#### Scenario: HTTP error status fails typed

- **WHEN** the final response is 4xx/5xx or a non-redirect 3xx
- **THEN** the system SHALL return `FetchFailed` and SHALL NOT
  import the body

#### Scenario: Deadline bounds the whole fetch

- **WHEN** lookup/connect/redirects/body reading collectively
  stall (tested at injected scale: stalled body, slow hop chain,
  silent TLS peer)
- **THEN** the fetch SHALL return typed `FetchFailed` (timeout)
  within the overall budget, and a cancelled caller SHALL NOT
  proceed to admission from the discarded worker result

#### Scenario: Blocked lookup waits bounded, then is discarded

- **WHEN** hostname resolution blocks beyond the injected budget
  (test-only injected resolver records entry, then blocks until
  released)
- **THEN** the call SHALL return typed `FetchFailed` (timeout)
  while the lookup is still blocked, with no mutation; this
  bounds the API wait — the OS lookup itself is not cancelled
  and its late result SHALL NOT be connected to or admitted

#### Scenario: Non-HTTP scheme refuses before connect

- **WHEN** the URL uses a scheme other than `http`/`https`
- **THEN** the system SHALL return `ValidationError` and perform
  zero connection attempts

#### Scenario: Diagnostics are sanitized projections

- **WHEN** a fetch fails for a URL carrying a secret-bearing
  query token
- **THEN** `FetchFailed.url` SHALL be only
  `scheme://host[:port]` and `reason` a fixed category, with the
  token appearing in neither field

### Requirement: URL import shares file admission

Fetched bytes SHALL pass the identical admission and destination
rules as file import: UTF-8 required (binary refuses with the same
typed format failure), filename override wins else the derived
final-path-segment name (percent-decoded; underivable names refuse
with `ValidationError`), identical mangling/confinement, and hard
`PathCollision` on a taken destination, never auto-suffixed.
`Content-Type` SHALL NOT be trusted for admission or naming.
Name validation is phased: an explicit override SHALL be
validated before fetching (invalid overrides refuse with zero
connection attempts); a derived name SHALL be resolved from the
effective URL after the fetch completes and validated before any
notebook creation or mutation.

#### Scenario: Binary body refusal matches file refusal

- **WHEN** the fetched body is not valid UTF-8
- **THEN** the system SHALL refuse with the same typed format
  failure as binary file import and create nothing

#### Scenario: Taken destination collides hard

- **WHEN** the derived or overridden destination already exists
- **THEN** the system SHALL return `PathCollision` and change
  nothing (no note, index edit, or commit from this import)

#### Scenario: Effective-URL filename derivation

- **WHEN** no filename override is given and the effective
  (post-redirect) URL path ends in a non-empty segment
- **THEN** that segment, percent-decoded, SHALL be the destination
  basename before mangling

#### Scenario: Invalid override refused before fetch

- **WHEN** an explicit filename override is invalid under the
  notebook-independent name checks
- **THEN** the system SHALL return `ValidationError` with zero
  connection attempts

#### Scenario: Underivable derived name creates nothing

- **WHEN** no override is given and the effective URL has no
  usable final path segment, with the target notebook missing
- **THEN** the system SHALL return `ValidationError` after the
  fetch and SHALL NOT create the notebook or any note
