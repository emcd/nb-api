## Why

`nb` can import a URL (`nb import <url>` fetches it), but the native
line ships file-only import: `import_note` refuses every `://` source.
Under the recorded guiding principle (full compatibility and
interoperability with `nb` without invoking `nb`, `.auxiliary/agents/project.md`),
a library replacement must be able to import an asked-for URL — while
keeping the hermetic default: no network activity unless the caller
explicitly opts in (tracked in `todos/api/16`, converging with
`todos/4`).

## What Changes

- Add `Config.access_network: bool` (default `false`). When `false`,
  URL import refuses with the current refusal behavior and performs
  zero network I/O.
- Add `NbClient::import_url(url, folder, filename, notebook) ->
  Result<CommitOutcome, NbError>`: fetches `http`/`https` URLs behind
  the opt-in and imports the fetched bytes through the identical
  admission/commit pipeline as file import (same `CommitOutcome`
  shape, same UTF-8/hard-collision semantics).
- Bounded fetch by construction, followed hop-by-hop under library
  control: max 5 redirects, one overall 30-second deadline, 10 MiB
  decoded-body cap, ambient proxy environment ignored, HTTPS→HTTP
  downgrade refused, userinfo URLs rejected. Trusted-source
  contract stated in spec and rustdoc: an initial-URL check does
  not authorize server-generated redirects, and consumers must not
  expose import to untrusted URL selection unless they enforce
  destination policy per actual connection outside this API.
- Add `NbError::FetchFailed { url, reason }` for transport, HTTP
  status, redirect, timeout, and size-cap failures, with sanitized
  diagnostics only: `url` is a `scheme://host[:port]` projection
  and `reason` a fixed category — no URL tokens or raw client
  error text.
- **BREAKING** (pre-1.0): `NbError` gains the `FetchFailed` variant
  (exhaustive downstream matches must add an arm) and `Config` gains
  a field (exhaustive struct literals must add it or use
  `..Default::default()`). Both ship with audit/migration notes per
  project policy; no compatibility shim.
- `import_note` is unchanged: URL-shaped file sources still refuse
  before any I/O.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `native-import`: URL sources are no longer refused absolutely in
  spec. File import still refuses URLs; a separate opt-in URL import
  path (`access_network`, bounded fetch, shared admission pipeline)
  is added.

## Impact

- API: `Config.access_network`, `NbClient::import_url`, `NbError::FetchFailed`.
- Dependency: adds `ureq` (rustls TLS; no native-TLS dependency) —
  the first HTTP client in the dependency graph. Tier-1 reviews the
  choice as part of this change.
- Downstream (`nb-mcp-server`): CLI/env plumbing for the opt-in flag
  is the consumer's layer; nb-api never reads `NB_MCP_*`.
- No behavior change when `access_network` is `false` (the default).
