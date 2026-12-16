## Why

Every automated commit suppresses signing (`--no-gpg-sign` at both
production commit sites), silently overriding the user's git
configuration for consumers who want their configured signing mode
to apply. The library should offer an explicit override-vs-defer
choice with today's behavior as the default (tracked in
`todos/api/17`; shape settled with the downstream consumer
2026-12-14).

## What Changes

- Add `Config.disable_commit_signatures: bool`, default `true`.
  `true` (default) is byte-identical to current behavior: every
  automated commit carries `--no-gpg-sign`.
- `false` omits the flag entirely and defers to the untouched user
  git configuration (`commit.gpgsign`, signing key, agent): git may
  sign or not, per the operator's own setup. The library never
  signs anything itself, reads no signing configuration, and adds
  no identity/agent handling.
- **BREAKING** (pre-1.0): `Config` gains a field (exhaustive
  downstream struct literals must add it or use
  `..Default::default()`). Ships with audit/migration notes per
  project policy; no compatibility shim. The frozen 0.5.0 audit's
  reference to the removed `disable_git_signing` field is
  historical and is not modified.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `native-notebook-lifecycle`: commit-signing policy gains an
  explicit control. Suppression remains the default: the existing
  "Pinned notebook layout and immediate usability" requirement is
  MODIFIED so its unconditional no-signing initialization scenario
  holds under the default and defers to configured git success
  when opted out; a new signing-control requirement covers both
  commit paths.

## Impact

- API: `Config.disable_commit_signatures` only. No new methods, no
  new error variants.
- Internals: the flag threads `Config` → `NbClient` → the two
  production commit sites in `src/git.rs` (checkpoint commit and
  notebook initialization commit).
- Docs: field rustdoc must carry the server-context guidance —
  with `false`, git may invoke the configured signer/agent inside
  library spawns; pairing `false` with `commit.gpgsign=true` makes
  the operator's agent/pinentry setup their responsibility.
- Downstream (`nb-mcp-server`): maps its opt-in signing flag to
  this field's `false`; nb-api never reads `NB_MCP_*`.
