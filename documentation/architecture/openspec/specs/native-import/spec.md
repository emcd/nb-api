# native-import Specification

## Purpose
Define native file import into a notebook: ingesting external content as a committed note without spawning the `nb` CLI.
## Requirements
### Requirement: Native file import
The system SHALL import a local file into a notebook folder as a committed note, reading bytes natively and committing through the single-checkpoint transaction pipeline under the process-shared gate.

#### Scenario: Import local file
- **WHEN** a caller imports an existing, readable regular file into a notebook folder
- **THEN** a new committed note SHALL exist with the file's content and a typed outcome SHALL be returned

#### Scenario: Import missing file fails typed
- **WHEN** a caller imports a local path that does not exist or is not readable
- **THEN** the system SHALL return a typed I/O failure and SHALL NOT create any note or commit

#### Scenario: Concurrent import is contained
- **WHEN** an external writer races the import commit
- **THEN** the system SHALL apply the same collision/rollback discipline as `Transaction::commit` and SHALL never silently overwrite

### Requirement: Concrete import signature and outcome
The public entry point SHALL be `import_note(source: &Path, folder: Option<&str>, filename: Option<&str>, notebook: Option<&str>) -> Result<CommitOutcome, NbError>`: path-typed source, optional destination folder, optional filename override, same outcome shape as every other one-shot writer.

#### Scenario: Signature shape
- **WHEN** a caller reviews the public API
- **THEN** import SHALL take a `&Path` source with optional folder/filename and return `CommitOutcome`

### Requirement: Byte and format policy
The system SHALL store valid UTF-8 text files with content byte-identical to the source (same semantics as a `Transaction` add-note create with no title); the pipeline cannot represent anything else. Non-UTF-8 or binary sources SHALL be refused with a typed format failure; no bytes are transformed, transcoded, or silently dropped.

#### Scenario: Text import preserves bytes
- **WHEN** a valid UTF-8 text file is imported
- **THEN** the stored note content SHALL be byte-identical to the source file

#### Scenario: Binary import refused
- **WHEN** a non-UTF-8 or binary file is imported
- **THEN** the system SHALL refuse with a typed format failure and SHALL create nothing

### Requirement: Source admission policy
The system SHALL import only regular files. Directories, symlinks, and special files (sockets, FIFOs, devices) SHALL be refused with a typed failure. Import copies; the source file is never moved, modified, or deleted. Admission is bound to the opened file (no-follow, nonblocking open; the opened handle's type is admitted, not a re-stat path). Source ancestors are not pinned: a swapped source parent opens a different file, admitted on its own opened-handle merits. Destination ancestors are the transaction's concern, not this requirement's: symlink ancestors refuse at materialize and the pinned root is revalidated at commit.

#### Scenario: Directory source refused
- **WHEN** a directory is passed as the import source
- **THEN** the system SHALL refuse with a typed failure without touching the tree

#### Scenario: Symlink and special sources refused
- **WHEN** a symlink, socket, FIFO, or device is passed as the import source
- **THEN** the system SHALL refuse with a typed failure without following anything

### Requirement: Destination naming and confinement
The system SHALL resolve the destination name with the filename override winning when given, else the source basename. Names SHALL pass through the existing mangling rules with the extension preserved. Folder and filename SHALL be confined with the exact-path policy: no escape from the destination notebook.

#### Scenario: Override and default names
- **WHEN** a filename override is supplied versus omitted
- **THEN** the override SHALL be used, else the source basename, mangled per existing rules

#### Scenario: Destination cannot escape
- **WHEN** folder or filename inputs attempt traversal outside the notebook
- **THEN** the system SHALL refuse before any mutation

### Requirement: Explicit destination collision
Import names are explicit, so the system SHALL refuse taken destinations with hard `PathCollision` (explicit-`Transaction`-plan semantics), never an auto-suffix.

#### Scenario: Taken destination refuses
- **WHEN** the destination path already exists at snapshot as an ordinary committable path and no concurrent writer moves `HEAD` during the commit
- **THEN** the system SHALL return the transaction's intentional typed refusal `PathCollision` and change nothing. Ignore-listed and unsupported-structure destinations are not collision cases: they refuse with their own typed errors (`PathIgnored`, `UnsupportedStructure`).

### Requirement: Validate-before-create order and refusal purity
All notebook-independent admission checks (source readability/type/format, destination name validity and confinement) SHALL run before any notebook creation. A refusal decided before the commit starts SHALL produce no note, no index edit, and no commit: import-owned effects are exactly none.
When the notebook is missing and creation is enabled, creation (directory plus initial commit) is an explicit persistent effect: if post-create steps refuse or fail, the newly created notebook persists with its initial state plus all legitimate concurrent-writer changes — a post-create collision may itself be the racing writer creating and committing the target — and is removed only if it is still exactly as created AND no other writer has touched it. Purity beyond the commit boundary is bounded by the movement scenario below: only movement DETECTED by the failure-path `HEAD` comparison turns the failed outcome into `IndeterminateCommit` with caller reconciliation, not guaranteed rollback. Absence of effects means absence of IMPORT-owned effects throughout. The system SHALL never reset, clean, or otherwise disturb another writer's commits or worktree contents to satisfy purity wording.

#### Scenario: Invalid source creates nothing
- **WHEN** source admission fails and the notebook is also missing
- **THEN** the import SHALL be refused and no notebook directory SHALL be created

#### Scenario: Post-create refusal persists the notebook plus legitimate external changes
- **WHEN** the source is valid, the missing notebook is created, and the destination then collides with a target already present at snapshot (including one a racing writer committed before the snapshot)
- **THEN** the import SHALL be refused with `PathCollision`, no IMPORT-owned note/index/commit effects SHALL exist, and the created notebook SHALL persist with its initial state plus all legitimate external changes

#### Scenario: Movement detected on failure
- **WHEN** the commit fails AND the failure-path `HEAD` comparison detects movement (the observed revision differs from the pre-revision, however the movement happened)
- **THEN** the import SHALL fail with `IndeterminateCommit` carrying the observed revision (never a silent overwrite), the external commit SHALL survive, and the caller SHALL reconcile (re-read `HEAD`/status) before retrying: rollback of import-owned effects is not guaranteed and not every `HEAD` change is detected. Collision outcomes without detected movement stay typed: snapshot-present targets refuse `PathCollision`.

#### Scenario: Raced writer is preserved
- **WHEN** an external writer commits during a failing import
- **THEN** their commit SHALL survive; purity assertions apply to import-owned effects only

#### Scenario: Exact unchanged state without creation or racers
- **WHEN** an import is refused before any creation with no concurrent writer
- **THEN** `HEAD`, `.index` lines, and worktree contents SHALL be byte-identical to before the call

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

### Requirement: Import filename index placement
The system SHALL map the source filename through the existing mangling and index-placement rules, so imported notes behave identically to transaction-created notes. (Destination name choice itself is governed by Destination naming and confinement above; collisions by Explicit destination collision.)

#### Scenario: Imported note is indexed
- **WHEN** a file is imported into a folder
- **THEN** the folder `.index` SHALL gain the note's basename under the same rules as `add_note`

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

