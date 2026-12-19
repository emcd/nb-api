## MODIFIED Requirements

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
