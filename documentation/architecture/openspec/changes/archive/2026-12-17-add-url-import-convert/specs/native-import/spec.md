## MODIFIED Requirements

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

## ADDED Requirements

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
no caller input SHALL disable sandboxing. Approving a URL for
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
(`kill_on_drop`, result discarded by the runtime): no
synchronous-exit or guaranteed-reap claim is made at drop,
and under supported fixture conditions the direct child's
exit SHALL be observable within a bounded poll. The
cleanup guarantee covers the direct converter child only. `ConvertFailed.reason` SHALL be one of the fixed
categories `pandoc_missing` (executable-resolution absence
only), `spawn_failed` (any other spawn IO error),
`pandoc_failed` (nonzero child exit, including early exit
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
