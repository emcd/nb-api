## Why

`list_tasks_typed` returns one `ListEntry` per checklist item —
selector, path, kind, numeric id — but deliberately omits the item
text and state, so every consumer rendering or checking tasks must
re-read each `.todo.md` file and re-implement the scan (an N+1
pattern `nb` does not impose: `nb` shows text and state together).
Parity requires a task-carrying entry shape (operator ruling
2026-12-14; tracked in `todos/api/18`).

## What Changes

- Add `TaskEntry { selector, path, numeric_id, text, state,
  fingerprint }`: the `ListEntry` identity fields for one checklist
  item, plus the item text, its `TaskStatus` open/closed state, and
  the fingerprint of the exact file bytes the listing was taken
  from.
- Add `NbClient::list_tasks_detailed(folder, status, recursive,
  notebook) -> Result<Vec<TaskEntry>, NbError>` with parameters
  identical to `list_tasks_typed` (same scope, filter, recursion,
  and gating semantics).
- `list_tasks_typed` is unchanged in signature and behavior; the
  existing entry remains the lightweight projection.
- No breaking changes: purely additive types and method, plus a
  `Serialize` derive on the existing `TaskStatus` filter enum
  (wire values `"open"`/`"closed"` via its existing lowercase
  renaming). Non-UTF-8 todo containers surface the existing typed
  `NonUtf8` failure in the detailed listing (the whole file is
  validated before any text is produced) — a documented divergence
  from the typed listing's byte-based counting, which never
  decodes and is untouched.

## Capabilities

### New Capabilities

- `task-entry-listing`: detailed per-item task listing entries
  carrying text, state, and the source-file fingerprint, with
  counting parity against the existing typed listing.

### Modified Capabilities

None.

## Impact

- API: additive `TaskEntry` type (serde + schemars derives matching
  `ListEntry`) and `list_tasks_detailed` method.
- Internals: the checklist scan gains a detailed variant; the
  existing counting projection is derived from it so the two
  listings cannot drift on what counts as a task.
- Downstream (`nb-mcp-server`): can render/check tasks from one
  listing call; stale-write safety stays with the existing
  fingerprint-checked mutation flows, now fed directly by the
  entry's fingerprint.
