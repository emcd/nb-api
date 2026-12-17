## Why

`nb import --convert <url>` downloads a URL and converts the HTML
to Markdown via pandoc before saving. The native line shipped
opt-in URL import in 0.5.1 without conversion, leaving this parity
gap open (`todos/api/19`, scoped to 0.5.2 by operator direction
2026-12-16). `nb-mcp-server` previously exposed conversion via the
wrapped `nb` CLI and now refuses its convert option pending this
work; under the guiding principle (full `nb` compatibility without
invoking `nb`; guarded exec of external programs acceptable where
native support is disproportionate), HTML-to-Markdown conversion
is exec-pandoc territory — `nb` itself shells out to pandoc and
hard-fails when pandoc is absent.

Source truth (nb 7.24.0, `_import` download branch and `_pandoc`
wrapper): `--convert` affects only the download path; local-file
copy/move ignore the flag and copy verbatim. Conversion runs
`pandoc --from html --to markdown --wrap=preserve` on stdin
(behind `iconv -c -t utf-8` / `iconv -f utf-8` when iconv exists),
and the destination keeps the URL-derived name unchanged — a
converted `page.html` holds Markdown.

## What Changes

- **BREAKING** (pre-1.0): `NbClient::import_url` gains a
  `convert: bool` parameter, ordered `(url, folder, filename,
  convert, notebook)` mirroring the pre-0.5.0 nb-backed import
  shape. `convert: false` is byte-identical to 0.5.1 behavior.
- With `convert: true`, fetched text is transformed
  HTML-to-Markdown by guarded, sandboxed pandoc exec (fixed argv
  including `--sandbox`, stdin to stdout) after the existing
  fetch and UTF-8 admission gates and before the identical
  destination/collision/commit pipeline. Sandboxing is a
  deliberate divergence from `nb` (which runs pandoc
  unsandboxed): fetched HTML is untrusted input to the
  converter, and pandoc's HTML reader can otherwise fetch
  `iframe` file/URL content on its own authority. Builds
  without sandbox support fail closed — never an unsandboxed
  retry. Execution is bounded: one 30-second deadline spanning
  stdin write, stdout drain, and exit wait (termination
  requested on expiry with a bounded reap attempt — cleanup
  failure never masks the primary category or blocks
  unboundedly), a 10 MiB converted-output cap, concurrent
  pipe progress with nulled stderr, under `GIT_*`-scrubbed
  environment.
- **BREAKING** (pre-1.0): `NbError` gains
  `ConvertFailed { reason }` with fixed sanitized categories
  (`pandoc_missing`, `spawn_failed`, `pandoc_failed`,
  `pipe_failed`, `timeout`, `invalid_utf8`, `output_too_large`)
  — no raw pandoc stderr or exit text ever surfaces.
  `pandoc_missing` is reserved for executable-resolution
  absence. Exhaustive downstream matches must add an arm.
- `import_note` is unchanged: local files import verbatim,
  matching `nb` (which ignores `--convert` for copy). Conversion
  is a URL-import flag only.
- Destination naming is unchanged under conversion: the derived
  or overridden name (extension preserved) receives the Markdown
  via the override when the caller wants `.md`; no automatic
  extension rewrite, per `nb` parity.
- No new `Config` field and no new crate dependency. Pandoc on
  `PATH` is a host precondition only for callers requesting
  conversion; absence refuses typed with nothing created.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `native-import`: URL import gains an opt-in conversion mode —
  guarded, bounded pandoc HTML-to-Markdown transform of fetched
  text before the shared admission/commit pipeline, with a typed
  sanitized failure taxonomy. File import is untouched.

## Impact

- API: `NbClient::import_url` signature (+`convert: bool`),
  `NbError::ConvertFailed`. Both ship with pre-1.0
  breaking-change audit and migration notes at release.
- Host precondition: production spawns gain `pandoc`, only on
  the convert path; crate rustdoc spawn inventory updates
  accordingly. Supported converter builds are sandbox-capable
  pandoc (2.15 or later); older builds refuse typed through the
  fail-closed path. The `pandoc` executable resolved on `PATH`
  is trusted host software — sandboxing confines what fetched
  content can make the converter do, not the converter itself.
  Zero behavior change when `convert` is `false` (the only mode
  existing callers can request after migrating the signature).
- Downstream (`nb-mcp-server`): wiring its tool-level convert
  option to the new parameter is the consumer's layer; nb-api
  never reads `NB_MCP_*` or pandoc-related environment knobs.
- Target release: 0.5.2 (first cycle after 0.5.1).
