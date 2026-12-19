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

`Config` SHALL carry `access_network: bool`, defaulting to
`false`. `NbClient::import_url(url, folder, filename, convert,
notebook)` SHALL return `CommitOutcome` on success — the same
outcome shape as file import. When `access_network` is `false`,
`import_url` SHALL refuse with `ValidationError` naming
`access_network` as the remediation, before any DNS resolution,
connection, TLS activity, or converter spawn. The `convert`
parameter selects HTML-to-Markdown conversion of the fetched
body (see Converted URL import): `convert: false` SHALL behave
exactly as the pre-conversion entry point.

#### Scenario: Opted-out URL import refuses without egress

- **WHEN** `access_network` is `false` (the default) and a caller
  invokes `import_url` for a loopback URL whose listener would
  accept a connection
- **THEN** the system SHALL return `ValidationError` and the
  listener SHALL accept zero connections

#### Scenario: Opted-in URL import commits like file import

- **WHEN** `access_network` is `true`, `convert` is `false`, and
  the URL serves valid UTF-8 text within all fetch limits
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

### Requirement: Converted URL import via guarded pandoc

With `convert: true`, the system SHALL transform the admitted
fetched text from HTML to Markdown by executing `pandoc` found
on `PATH` with the fixed argument list `--sandbox --from html
--to markdown --wrap=preserve` — no shell, no caller-supplied
arguments — feeding the fetched text on the child's stdin and
admitting the child's stdout as the import content through the
identical destination, collision, and commit pipeline as
unconverted import. Conversion SHALL run in pandoc's sandbox
mode, so fetched HTML cannot cause the converter to retrieve
additional content from the filesystem or the network (the
HTML reader's `iframe`-fetch behavior SHALL be inert); this
sandboxing is a deliberate divergence from `nb`, which
converts unsandboxed. Builds without sandbox support SHALL
fail closed (nonzero exit mapped per Bounded, sanitized
conversion execution) and SHALL NOT be retried unsandboxed;
no caller input SHALL disable sandboxing. On a qualified Unix
target (Linux including MIPS ABIs, Android LP64, macOS, FreeBSD,
NetBSD, OpenBSD), the converter SHALL be launched by directly
executing the resolved executable file: launch SHALL NOT route
through a process spawner whose exec-format-error handling can
dispatch a shell or interpreter, so an unlaunchable malformed,
wrong-platform, or truncated converter file (including one
swapped in unlaunchable between resolution and launch) SHALL
refuse typed (`spawn_failed`) without executing as a shell script
and without side effects — on macOS and on Linux of any libc and
libc version alike. On any other Unix target, conversion SHALL
refuse with `spawn_failed` before fork (after resolution, so a
missing converter still reports `pandoc_missing`) and SHALL
create nothing. A converter file replaced by a valid
executable is trusted host software, as the resolved `PATH`
entry itself is; identity binding of the resolved file is not
claimed. Approving a URL for
fetch SHALL NOT be treated as approving converter-side
retrieval, which never occurs. The `pandoc` executable itself
is trusted host software: the sandbox confines what fetched
content can make it do, not the binary. When `pandoc` is
absent from `PATH`, the system SHALL refuse with
`NbError::ConvertFailed` (category `pandoc_missing`) and
create nothing. The conversion decision SHALL be made solely
by the caller's `convert` flag: `Content-Type` and URL
filename extension SHALL NOT be consulted.

#### Scenario: Converted import commits Markdown

- **WHEN** `access_network` and `convert` are both `true`, the
  URL serves valid UTF-8 HTML, and a stub converter records its
  argv and emits canned Markdown
- **THEN** a new committed note SHALL exist whose content is
  exactly the stub's stdout, a `CommitOutcome` SHALL be
  returned, and the recorded argv SHALL be exactly `--sandbox
  --from html --to markdown --wrap=preserve`

#### Scenario: Real sandboxed conversion positive control

- **WHEN** `convert` is `true`, the exact configured real
  converter binary is a sandbox-capable pandoc (2.15 or later,
  version recorded as qualification evidence), production
  argv is used, and the fetched HTML is a harmless marker
  document
- **THEN** a new committed note SHALL exist containing the
  expected Markdown for the marker — arbitrary refusal SHALL
  NOT qualify as sandbox evidence

#### Scenario: Converter-side retrieval denied

- **WHEN** the positive control has passed with the same real
  binary and argv, and the fetched HTML additionally contains
  `iframe` elements whose `src` values name a local sentinel
  file and a loopback listener URL, each serving secret
  content, alongside the harmless marker
- **THEN** the resource-bearing fixture SHALL either convert
  with the marker present and neither secret in the committed
  output, or refuse typed for a demonstrated sandbox denial
  with no notebook effects; in both branches the loopback
  listener SHALL record zero converter-side connections, and
  retrieved content SHALL never appear in any output.
  Qualification SHALL be claimed only for the tested
  version/build; missing real-converter evidence is pending
  qualification, not success

#### Scenario: Missing pandoc refuses typed and pure

- **WHEN** `convert` is `true` and no `pandoc` executable
  resolves on `PATH`
- **THEN** the system SHALL return `ConvertFailed` with reason
  `pandoc_missing`, and SHALL create no note, no index edit, no
  commit, and — when the target notebook was missing — no
  notebook

#### Scenario: macOS conversion launches and converts

- **WHEN** the platform is macOS, `convert` is `true`, the
  import has passed the access-network, destination, and
  UTF-8 admission gates, and a stub converter records its
  argv and emits canned Markdown
- **THEN** the stub SHALL be launched by direct execution, a
  new committed note SHALL exist whose content is exactly the
  stub's stdout, and SHALL NOT refuse for platform reasons

#### Scenario: Shebang-less candidate never executes as shell

- **WHEN** the resolved converter candidate is an executable
  file without a shebang whose payload would create a marker
  file if interpreted by a shell, on a qualified Unix platform
  including macOS (an unqualified target refuses `spawn_failed`
  before fork with the same observable outcome)
- **THEN** the system SHALL return `ConvertFailed` with reason
  `spawn_failed`, the marker SHALL NOT exist, and nothing
  SHALL be created

#### Scenario: Malformed candidate refuses without shell execution

- **WHEN** the resolved converter candidate is malformed or
  wrong-platform (for example accepted-magic bytes followed by
  shell text whose payload would create a marker file), on a
  qualified Unix platform including macOS (an unqualified target
  refuses `spawn_failed` before fork with the same observable
  outcome)
- **THEN** the system SHALL return `ConvertFailed` with reason
  `spawn_failed`, the marker SHALL NOT exist, and nothing
  SHALL be created

#### Scenario: Unqualified Unix target refuses before fork

- **WHEN** the platform is a Unix target outside the qualified
  set, `convert` is `true`, and the import has passed the
  access-network, destination, and UTF-8 admission gates
- **THEN** the system SHALL return `ConvertFailed` with reason
  `spawn_failed` before any fork or converter execution (a
  missing converter still reports `pandoc_missing`), and SHALL
  create nothing

#### Scenario: Unconverted path is unchanged

- **WHEN** `convert` is `false` and a stub `pandoc` is present on
  `PATH`
- **THEN** the fetched bytes SHALL import verbatim and the stub
  SHALL record zero invocations

### Requirement: Bounded, sanitized conversion execution

Conversion SHALL be bounded by construction. The child SHALL
be driven concurrently — stdin write, stdout drain, and exit
wait progressing together — under one overall 30-second
deadline spanning all three phases. The driver SHALL close
stdin after writing the admitted text (explicit EOF) and
SHALL null stderr (discarded without buffering, never
captured). Stdout SHALL be drained under a 10 MiB cap counted
deterministically during the drain: output of exactly the cap
admits; exceeding it kills the child and refuses typed
`ConvertFailed` category `output_too_large`. Termination
request, observed exit, and reaping SHALL be distinguished.
On self-controlled return paths after spawn (success,
nonzero exit, pipe failure, overflow, expiry) the driver
SHALL request termination when the child is still running,
then SHALL perform a bounded reap wait (kill followed by wait
under a short grace bound, so cleanup never blocks unboundedly
or defeats the caller deadline; total latency is deadline
plus bounded grace). When kill races an already-exited child,
the wait SHALL still observe and reap it. When kill or wait
otherwise fails or grace expires, the call SHALL return its
primary failure category with cleanup reported as unverified
— a failed cleanup SHALL NOT be reported as a verified reap
and SHALL NOT mask the primary category; the unreaped direct
child remains for runtime/OS orphan handling. Caller
cancellation (driving future dropped) SHALL request
termination of the direct child via the drop guard
(a best-effort kill attempt whose result is discarded): no
synchronous-exit or guaranteed-reap claim is made at drop,
and under supported fixture conditions the direct child's
exit SHALL be observable within a bounded poll. The
cleanup guarantee covers the direct converter child only. The
library SHALL own reaping of the direct converter child
exclusively: no code outside this library SHALL reap a
converter child owned by this library through any mechanism (no
wildcard waits insofar as they can take the converter child, no
SIGCHLD-ignore or `SA_NOCLDWAIT` auto-reaping), because a foreign
reaper voiding that ownership can deliver a converter-intended
signal to a recycled pid. This obligation persists from
converter fork until the library reaper retires the child,
including after the conversion future is dropped or its reap
grace expires. While a conversion is in flight, the embedding
process SHALL NOT fork workers that retain inherited
descriptors (fork without prompt exec) on any Unix, since such
copies hold live converter endpoints regardless of close-on-exec
creation; prompt-exec launches need no coordination on atomic
creation branches. On platforms without atomic close-on-exec
descriptor creation (including macOS) the embedding process
SHALL NOT launch subprocesses concurrently with a conversion
spawn outside the library's own serialized conversion spawns.
`pthread_atfork` handlers registered by the embedding process
SHALL preserve the signal mask, dispositions, and descriptors
they do not own, SHALL NOT invoke subprocess conversion, and
prepare and parent handlers SHALL return promptly (see crate
documentation host contracts). A reaper-observed foreign reap (`ECHILD`) with
no other primary category SHALL surface as `pipe_failed`. `ConvertFailed.reason` SHALL be one of the fixed
categories `pandoc_missing` (executable-resolution absence
only), `spawn_failed` (any other launch failure, including
fork, pipe, and exec failure), `pandoc_failed` (nonzero child exit, including early exit
breaking the stdin pipe), `pipe_failed` (stdin/stdout/wait IO
errors not explained by the child's exit), `timeout`
(deadline expiry), `invalid_utf8` (non-UTF-8 stdout), and
`output_too_large`; neither pandoc's stderr, exit text, nor
raw OS error text SHALL appear in any error field. The child
SHALL run with `GIT_*`-scrubbed environment. Every conversion
failure SHALL create nothing.

#### Scenario: Nonzero pandoc exit refuses sanitized

- **WHEN** the stub converter exits nonzero writing a
  secret-bearing line to stderr
- **THEN** the system SHALL return `ConvertFailed` with reason
  `pandoc_failed`, the secret SHALL appear in neither error
  field, and HEAD, `.index`, and worktree SHALL be unchanged

#### Scenario: Hanging pandoc is terminated at the deadline

- **WHEN** conversion uses an injected short deadline (test
  scale) and the stub converter hangs
- **THEN** termination SHALL be requested at expiry and a
  bounded reap attempted, the call SHALL return
  `ConvertFailed` with reason `timeout` within the injected
  budget plus bounded grace (cleanup failure included — it
  SHALL NOT extend the wait unboundedly or mask the category),
  and nothing SHALL be created

#### Scenario: Exact-cap output admits, cap+1 refuses

- **WHEN** conversion uses an injected small output cap (test
  scale) and the stub emits exactly the cap versus cap+1 bytes
- **THEN** the exact-cap output SHALL convert and commit, and
  the cap+1 output SHALL return `ConvertFailed` with reason
  `output_too_large` by deterministic drain counting (never
  scheduler timing), with termination requested, bounded reap
  attempted, and nothing created

#### Scenario: Output before input completes without deadlock

- **WHEN** the admitted input and the stub's output both exceed
  pipe-buffer scale and the stub emits output before consuming
  stdin
- **THEN** the conversion SHALL complete (concurrent write,
  drain, and wait under the one deadline) with the stub's
  stdout admitted as the import content

#### Scenario: Early child exit classifies by exit outcome

- **WHEN** the stub exits nonzero immediately while a large
  input is still being written (broken stdin pipe)
- **THEN** the system SHALL return `ConvertFailed` with reason
  `pandoc_failed` without hanging, and nothing SHALL be created

#### Scenario: Caller cancellation requests termination

- **WHEN** the caller drops the in-flight conversion future
  while the stub converter is running mid-conversion
- **THEN** termination of the direct child SHALL be requested
  at drop (best-effort kill attempt, result discarded; no
  synchronous-exit or guaranteed-reap claim at drop), under
  supported fixture conditions the direct child's observed
  exit SHALL occur within a bounded poll, and no note, index
  edit, or commit SHALL be produced by the cancelled call

#### Scenario: Reaper-observed foreign reap surfaces as pipe failure

- **WHEN** the library reaper observes `ECHILD` (the converter
  child absent without an exit report — host contract violated)
  and no other primary failure category applies
- **THEN** the system SHALL return `ConvertFailed` with reason
  `pipe_failed` rather than reporting a verified reap, and
  nothing SHALL be created

#### Scenario: Opted-out convert spawns nothing

- **WHEN** `access_network` is `false`, `convert` is `true`, and
  a recording stub `pandoc` is on `PATH`
- **THEN** the system SHALL refuse with `ValidationError` before
  any fetch, and the stub SHALL record zero invocations

### Requirement: Conversion admission and naming parity

Converted import SHALL share unconverted admission exactly:
fetched bytes SHALL pass the identical UTF-8 gate before any
converter spawn (non-UTF-8 refuses with the same typed
`ValidationError` as unconverted import, with zero converter
invocations); destination resolution and validation (override
pre-fetch, derived name from the effective URL) SHALL complete
before conversion spawns, so a refused destination converts
nothing; the destination name SHALL be used unchanged —
extension preserved through existing mangling, with no
automatic rewrite (converted Markdown for a derived `page.html`
lands in `page.html`, matching `nb`) — and taken destinations
SHALL refuse with hard `PathCollision` after conversion,
changing nothing from the import.

#### Scenario: Non-UTF-8 body refuses before spawn

- **WHEN** `convert` is `true` and the fetched body is not valid
  UTF-8
- **THEN** the system SHALL return the same `ValidationError`
  as unconverted import, the stub `pandoc` SHALL record zero
  invocations, and nothing SHALL be created

#### Scenario: Converted name retains derived extension

- **WHEN** `convert` is `true`, no filename override is given,
  and the effective URL path ends in `page.html`
- **THEN** the committed note SHALL be at the mangled
  `page.html` destination containing the converted Markdown

#### Scenario: Filename override wins under conversion

- **WHEN** `convert` is `true` and a filename override is given
- **THEN** the converted Markdown SHALL commit at the override
  destination under the identical rules as unconverted import

#### Scenario: Taken destination collides after conversion

- **WHEN** `convert` is `true` and the destination already exists
  at snapshot
- **THEN** the system SHALL return `PathCollision` and change
  nothing (no note, index edit, or commit from this import)

