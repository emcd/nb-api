## Context

URL import (0.5.1, archived `add-native-url-import`) already
provides the whole fetch-and-commit pipeline this change extends:
`access_network` gating before any DNS, bounded fetch (5
redirects, one 30-second deadline, 10 MiB decoded-body cap,
sanitized `FetchFailed`), UTF-8 admission, destination
derivation/validation, and commit through
`commit_imported_content` with hard `PathCollision`. The
conversion step slots between UTF-8 admission and commit; nothing
upstream of fetch or downstream of commit changes.

`nb` 7.24.0 source facts this design mirrors (read-only audit of
`/usr/local/bin/nb`, the same method as `artifacts/3`):

- `_import` parses `--convert` into `_convert`, consulted only in
  the `download` branch. `copy`/`move` branches `cp`/`mv`
  verbatim — the flag is silently inert for local files.
- Download+convert pipes `_download_from <url>` into
  `_pandoc --standard-input --from html --to markdown -o <target>`.
- `_pandoc` warns and returns 1 when pandoc is absent (import
  then fails `Unable to download and convert`, exit 1; no raw
  fallback). When iconv exists, stdin mode runs
  `iconv -c -t utf-8 | pandoc <args> --wrap=preserve | iconv -f utf-8`;
  `iconv -c` silently drops invalid bytes.
- The target path is computed from the URL basename before
  conversion; no extension rewrite. Converted Markdown lands in
  the `.html`-named file.
- `nb` runs pandoc **unsandboxed**. Upstream pandoc's manual
  (security section) documents that its HTML reader attempts to
  include `iframe` element contents by fetching the local file
  or URL in `src` (file disclosure / SSRF class, CVE-2025-51591),
  and recommends `--sandbox` for untrusted input. `--sandbox`
  (available since pandoc 2.15) limits reader/writer IO to
  command-line-specified files — with stdin input there are
  none — and denies resource-path access. This design adopts
  the sandbox deliberately (D3); the resulting stricter-than-
  `nb` authority boundary is a documented parity departure.

Constraints carried in: guiding principle (operator 2026-12-14 —
full `nb` compatibility without invoking `nb`; guarded exec
acceptable, native preferred where proportionate; a native HTML
parser is disproportionate for 0.5.2); byte-fidelity stance of
the native-import spec (no silent byte dropping); spawn hygiene
established for git/date (captured or nulled stdio, `GIT_*`
scrubbing, Windows host-precondition documentation).

## Goals / Non-Goals

**Goals:**

- `import_url(..., convert: true, ...)` delivers `nb import
  --convert <url>` parity: fetched HTML becomes committed
  Markdown through the identical admission/commit pipeline.
- Conversion is guarded, sandboxed, and bounded: fixed pandoc
  argv (no caller-supplied flags, no shell), `--sandbox` so
  fetched HTML triggers no converter-side file/network
  retrieval, 30-second deadline across all drive phases with
  child kill and reap, 10 MiB output cap, scrubbed environment,
  sanitized typed failures, and refusal purity (a failed
  conversion creates no note, index edit, or commit).

**Non-Goals:**

- No conversion for local-file import: `nb` ignores `--convert`
  on copy, so `import_note` stays verbatim-only.
- No `nb convert`/`export pandoc` verb, no bookmark-content
  conversion (`add_bookmark` fetches nothing), no native HTML
  parser, no `iconv` exec, and no pandoc option surface or
  `NB_PANDOC_*` environment reading.
- No `Transaction` plan op for import (unchanged posture from
  URL import), no `Content-Type` consultation, no proxy surface.
- No unsandboxed invocation under any circumstance: no
  fallback retry when `--sandbox` is unsupported, and no
  caller option (config, environment, or parameter) can
  disable sandboxing. Supporting older pandoc builds by
  weakening the authority boundary is explicitly out of scope.

## Decisions

### D1: Conversion is a URL-import flag only

`convert` rides on `import_url`; `import_note` is untouched.
This is exact `nb` parity (copy ignores the flag), keeps the
0.5.1 file-import contract byte-stable, and matches where the
downstream consumer need sits (asked-for web pages). The
alternative — convert on both entry points — would be a
superset `nb` never had for local files and would force a
second signature break on `import_note` for no parity gain.
Flagged for operator pre-review as the headline scope call.

### D2: `convert: bool` parameter, ordered before `notebook`

Signature becomes
`import_url(url, folder, filename, convert, notebook)`,
mirroring the pre-0.5.0 nb-backed shape
(`import_note(source, folder, filename, convert, notebook)` —
convert second-to-last, notebook last, as in every other
one-shot entry point). Rejected: a separate
`import_url_converted` method (doubles surface for one boolean;
unidiomatic next to the existing positional style) and an
options struct (churn across all entry points for one flag).
The positional break is accepted under pre-1.0 policy with
audit/migration notes at release.

### D3: Guarded, sandboxed pandoc exec, fixed argv, stdin to stdout

Conversion spawns `pandoc` found on `PATH` (the same lookup
`nb`'s `_command_exists` performs) with argv exactly
`--sandbox --from html --to markdown --wrap=preserve` — the
`_pandoc` wrapper's effective invocation for the download path,
minus the iconv stages (D4), plus pandoc's sandbox mode. The
sandbox is the authority boundary for fetched content: with
stdin as the only input, the reader/writer IO domain is empty,
so HTML such as an `iframe` with a file or URL `src` cannot
make the converter read local files or reach the network —
IO the already-approved fetch path never authorized (approving
one URL is not approval for converter-side retrieval). This is
a deliberate divergence from `nb`, documented here and in the
spec: `nb` runs the same conversion unsandboxed.

Supported builds are sandbox-capable pandoc (2.15 or later,
where `--sandbox` was added). A build without sandbox support
rejects the unknown option and exits nonzero, which maps to
`pandoc_failed` — fail closed, with no unsandboxed retry under
any circumstance. The sandbox does not limit filters, but the
fixed argv passes none and no PDF engine, so no such surface is
opened. Authority split, stated plainly: fetched HTML is
untrusted input confined by the sandbox; the `pandoc`
executable resolved on `PATH` is trusted host software (the
same trust the library already places in the `git` executable)
— sandboxing constrains what the content can make it do, not
the binary itself.

Input bytes go to the child's stdin; stdout is the converted
text; stderr is nulled (`Stdio::null()`), never buffered — a
stderr-flooding child cannot grow memory, and nothing from
stderr can reach the error value. No shell is involved, so no
argument quoting surface exists; the caller cannot inject
pandoc options. The child is a tokio child driven concurrently
(D5) with `kill_on_drop` set.

### D4: UTF-8 admission precedes conversion; no iconv stage

Fetched bytes must already pass the existing UTF-8 gate
(identical typed `ValidationError` refusal as the non-convert
path) before pandoc is spawned. This deliberately diverges
from `nb`'s `iconv -c` prefilter, which silently drops invalid
bytes: nb-api's standing byte-fidelity policy refuses rather
than drops, and exec'ing a second external tool (`iconv`,
absent by default on many Windows installs) to approximate
dropping would be worse. Pandoc therefore always receives
valid UTF-8 on stdin and emits UTF-8 on stdout. A non-UTF-8
*output* (only reachable via a misbehaving/fake pandoc) maps to
`ConvertFailed { "invalid_utf8" }`.

### D5: One spawn site, after fetch; concurrent bounded drive, kill + reap

Pandoc availability is discovered by the conversion spawn
itself, after the bounded fetch — `nb`'s pipeline order, and a
single spawn site keeps one mapping from spawn failure to
failure category. (A pre-fetch `pandoc --version` probe was
considered and rejected: it adds a spawn to every convert call,
still races removal before the real spawn, and would need the
same error mapping anyway. The cost of post-fetch discovery is
one bounded, read-only fetch on pandoc-less hosts.)

The child is driven concurrently — stdin write, stdout drain,
and exit wait progress together under one overall 30-second
deadline spanning all three phases — so a child that emits
output before consuming input (or a large input with a slow
reader) cannot deadlock on full pipe buffers. The driver
writes the admitted text, then closes stdin (explicit EOF);
stdout is drained under the 10 MiB cap (the same constant as
the fetch decoded-body cap; input is already ≤10 MiB, so the
cap guards expansion, not intake) with an exact-at-cap success
boundary counted deterministically during the drain, never by
scheduler timing. Stderr is nulled (D3).

Process-lifetime boundary — three distinct states, never
conflated: termination *requested* (kill signal sent), exit
*observed* (wait reports the child finished), and *reaped*
(wait completed, OS entry released). On self-controlled
return paths after spawn (success, nonzero exit, pipe
failure, cap overflow, deadline expiry) the driver requests
termination when the child is still running, then performs a
*bounded* reap wait: kill followed by wait under a short
grace bound, so cleanup can never defeat the caller deadline
by blocking unboundedly (total latency is deadline plus that
bounded grace). Cleanup failure is defined, not assumed away:
if the kill races an already-exited child, the wait still
observes and reaps it; if kill or wait otherwise fails or the
grace expires, the call returns its primary failure category
(timeout, overflow, pipe) — a failed cleanup is never
reported as a verified reap, and the unreaped direct child
remains for runtime/OS orphan handling. Caller cancellation
(the driving future is dropped) is weaker by construction:
tokio's drop guard *attempts* kill and discards the result,
with Unix orphan reaping best-effort — drop therefore
*requests* termination of the direct child without claiming
synchronous exit or guaranteed reap at drop. The cancellation
pin proves observed exit of the direct child under supported
fixture conditions (bounded poll of non-running state);
no-admission (nothing from a cancelled call commits) holds on
every path regardless of cleanup outcome. The guarantee
covers the direct converter child only; fixed argv spawns no
descendants it could govern (no filters, no PDF engine).

Failure mapping (fixed categories only, mirroring `FetchFailed`
sanitization; raw OS errors, exit text, and stderr never
surface):

- Bare converter names are resolved by the library's own
  `PATH` search to a concrete executable path before launch
  (platform spawner lookup of a bare name can shell-fallback
  a shebang-less executable file; direct-path launch cannot).
  No executable candidate on the search path →
  `pandoc_missing`, reserved for resolution absence only.
- Any spawn failure after resolution — including an
  installed executable whose interpreter is missing and
  exec-format errors — → `spawn_failed`.
- Nonzero child exit → `pandoc_failed`, including early exit
  that breaks the stdin pipe while input is in flight: the
  child's exit outcome takes precedence over the resulting
  write failure. (A child that exits zero with complete stdout
  despite unread input likewise: the exit outcome and drained
  stdout are authoritative.)
- Stdin write errors, stdout read errors, or wait errors not
  explained by the child's exit → `pipe_failed` (termination
  requested, bounded reap attempted first; cleanup failure
  does not change the category).
- Deadline expiry → `timeout`; drain past the cap →
  `output_too_large`; either way termination is requested and
  a bounded reap attempted before returning (lifetime rules
  above).
- Non-UTF-8 drained stdout → `invalid_utf8`.

Environment is `GIT_*`-scrubbed via the existing helpers,
consistent with the crate's Windows host-precondition
documentation, which the implementation updates to name the
conditional pandoc spawn.

Ordering within the convert path: access-network gate, URL and
folder validation, explicit-override validation (all pre-fetch,
unchanged) → bounded fetch → destination resolve/validate from
the effective URL (pre-conversion, so a doomed import spawns
nothing) → UTF-8 gate → pandoc conversion → commit. Every
refusal before commit creates nothing, including no notebook
creation.

### D6: Naming and admission parity; failure taxonomy

Destination naming is untouched by conversion: derived basename
(extension preserved) or override, same mangling/confinement/
collision rules. Converted `page.html` therefore holds
Markdown, exactly as `nb` behaves; callers wanting `.md` pass
the filename override. `Content-Type` and URL extension are
never consulted for the conversion decision — the caller's
flag decides, as in `nb`.

New variant `NbError::ConvertFailed { reason }` (`reason` a
fixed category string: `pandoc_missing`, `spawn_failed`,
`pandoc_failed`, `pipe_failed`, `timeout`, `invalid_utf8`,
`output_too_large` — mapping rules in D5), serialized via
the existing internally-tagged representation and documented
with remediation text (install pandoc) in rustdoc — the
`FetchFailed` precedent. Rejected: reusing `ValidationError`
(loses the machine-readable category downstream MCP envelopes
rely on) and `Io` (path/source shape does not fit a missing
external program).

### D7: Test strategy — injected program seam, stub modes, real-pandoc sandbox fixture

The default suite must stay hermetic on hosts without pandoc
(this development host has none), and fixtures must not mutate
process-global environment. The conversion helper therefore
takes the converter program path as a crate-internal parameter
(the production entry point passes `pandoc` resolved on
`PATH`, the same injection shape as the fetch resolver seam);
in-crate boundary tests inject an absolute stub path directly
— no `PATH` mutation anywhere. The stub records argv/stdin
and supports modes: success, output-before-input, early exit
(zero and nonzero) with unread input, nonzero exit with
secret-bearing stderr, hang, and oversized output. Boundary
pins cover: argv exactness (including `--sandbox`), concurrent
progress without deadlock at pipe-buffer scale, early-close
mapping, exact-cap admission vs cap+1 refusal by deterministic
drain counting, timeout kill, caller-cancellation child kill
(observed non-running state, synchronized, not assumed), and
missing-program `pandoc_missing` (injected path absent —
deterministic regardless of host installs). Timeout/cap
magnitudes ride the same crate-internal injection as
`FetchLimits`, so tests never wait 30 seconds or allocate
10 MiB. No stub test asserts real pandoc's prose fidelity.

Stub evidence alone cannot qualify the converter authority
boundary (D3), so a separate benign fixture runs against the
exact configured real converter binary with production argv,
following the existing `live_nb_` opt-in pattern, in two
ordered phases. Phase one is a positive control: harmless HTML
converts successfully to its expected Markdown (committed) —
without it, broken installs or wrong invocation would satisfy
denial observations vacuously. Phase two, only meaningful
after the control passes: fetched HTML containing an
`iframe` whose `src` names (a) a local sentinel file with
secret content and (b) a loopback listener URL serving secret
content, alongside a harmless marker. The resource-bearing
fixture must either convert with the marker present and
neither secret in the output, or refuse for a demonstrated
sandbox denial — with zero converter-side listener hits in
both branches and no notebook effects on refusal. Qualification
is claimed only for the version/build actually tested (its
`pandoc --version` recorded as qualification evidence);
2.15's introduction of `--sandbox` is a support floor, not a
receipt for untested builds, and missing real-converter
evidence is recorded as pending qualification, never success.
On Windows, where script stubs may not prove successful
execution, the implementation either builds a real test
executable for the stub role or records the qualification
gap explicitly with the affected pins gated; hosts without a
supported pandoc record the same gap for the live fixture
rather than silently skipping.

## Risks / Trade-offs

- [Pandoc version variance changes Markdown output between
  hosts] → Accepted: `nb` has the same variance (it execs the
  host pandoc). Tests stub pandoc and pin plumbing only; the
  spec promises transformation by the host's pandoc under fixed
  argv, never byte-identical output across hosts.
- [Converter-side file/network retrieval by fetched HTML
  (`iframe` fetch class covered upstream)] → Mitigated by
  fixed `--sandbox` argv (D3) with fail-closed mapping and no
  unsandboxed retry; qualified by the real-pandoc denial
  fixture (D7), not by stub argv records alone. Residual: the
  sandbox confines only pandoc's readers/writers — pandoc
  itself is trusted host software per D3.
- [Pre-2.15 pandoc builds lack `--sandbox`] → Fail closed via
  `pandoc_failed` (unknown-option nonzero exit); supported
  posture is documented as sandbox-capable builds (2.15+).
  No version probe spawn: the conversion spawn itself is the
  evidence, one spawn site as in D5.
- [Pipe deadlock or unbounded buffering (stderr/stdout)] →
  Concurrent drive phases (D5), nulled stderr, capped stdout
  drain, single deadline across phases; pinned by
  output-before-input and exact-cap/cap+1 tests (D7).
- [Orphaned converter child on cancellation] → `kill_on_drop`
  plus the D5 lifetime boundary; cancellation pin observes
  the child's non-running state instead of assuming cleanup.
- [Windows converter resolution (`pandoc.exe`) and stub
  viability] → Decided at implementation with evidence per
  D7: real test executable, or an explicitly recorded
  qualification gap with affected pins gated — never a silent
  skip. Refusal-path pins (missing program) remain
  cross-platform via injected seam.
- [Pandoc filter drivers on PATH execute host programs] → Same
  trust posture as the existing git spawns: the caller's `PATH`
  is the caller's environment. Fixed argv passes no filter
  options, so the library adds no new invocation surface.
- [Terminal (non-2xx) and redirect behavior under convert] →
  Unchanged: conversion sees only admitted final bodies, after
  every fetch failure mode has already refused typed.

## Migration Plan

Pre-1.0 breaking change, no shim: downstream callers add the
`convert` argument (pass `false` for 0.5.1 behavior) and a
`ConvertFailed` match arm. Release-time CHANGELOG audit carries
per-call-site migration notes. Rollback for a consumer is
staying on 0.5.1; rollback for the crate is not applicable
post-release (published commits are never rewritten).
