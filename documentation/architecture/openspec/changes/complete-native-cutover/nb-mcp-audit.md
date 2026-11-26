# nb-mcp-server audit for the nb-api 0.5.0 native cutover (S3)

Audited against `nb-mcp-server` master @
`1267d4d4db73b54ac7580ed13d68aadda4c033ad` (tree clean at audit
time), read against `nb-api` master @ S3 (String methods removed,
native import shipped).

Scope: every `nb-mcp-server` call site that touches a retired String
surface, the changed import signature, the removed `convert` flag, or
lifecycle/creation paths. Notebook enumeration is names only
(`Vec<String>`); every other retired surface maps to
`Vec<ListEntry>` — see the cross-cutting notes for the per-method
recursion/identity deltas this implies.

Disposition legend: **migrate** (downstream code change required),
**no-op** (already native, no change), **remove** (downstream arg/field
goes away).

## Cross-cutting mapping notes (apply to every site below)

- **Direct vs recursive.** The typed list surfaces do not recurse
  unless the method says so: `list_notes_typed` and
  `list_folders_typed` read one scope level (`scope_files` /
  `scope_dirs`); `search_notes_typed` always walks recursively
  (`scope_files_recursive`); `list_tasks_typed` recurses only when
  its `recursive` flag is set. Downstream code that relied on `nb`'s
  own recursion/display expansion must pass the flag or walk scopes
  itself.
- **Unindexed content and `numeric_id`.** `ListEntry.numeric_id` is
  populated only when the path re-resolves through the `.index`
  scan; unindexed files (and folders) carry `numeric_id: None`.
  `nb`'s display numbering (which counts folder lines and dead
  numeric slots differently) has no typed equivalent — do not
  translate old numeric ids; re-resolve through the returned
  selectors.
- **`names` vs `ListEntry`.** Notebook enumeration is names only
  (`Vec<String>`, sorted): no selectors, no ids, no kinds. All
  other retired surfaces map to `Vec<ListEntry>` (`selector`,
  `path`, `kind`, `numeric_id?`).
- **Task text and state are not carried.** `list_tasks_typed`
  entries identify the item (`path` + `#task-<n>` selector) but
  carry neither the item text nor its open/closed state; `status`
  only filters. `nb`'s display lines showed both. Downstream must
  read the note (`show`/`show_note_lines`) for text and state.

## Retired String surfaces → typed replacements

All five retired methods keep identical parameter shapes; only the
output shape and the scope/query/filter semantics change. Every site
below currently wraps the result in `text_result(...)` and must switch
to a `ListEntry` rendering (or structured result) of its own.

### `list_notebooks()` → `list_notebook_names()`

- `src/mcp/dispatch.rs:52` (`"notebooks"` multiplexed arm) — **migrate**.
- `src/mcp/dispatch.rs:358` (`dispatch_notebooks` first-class) — **migrate**.
- Deltas: verbatim `nb notebooks` text (current-notebook marker,
  display formatting) → sorted `Vec<String>` names only. There is no
  text-rendering equivalent by design. No scope/query/filter params on
  either side.

### `list_notes(folder, tags, limit, notebook)` → `list_notes_typed` (same params)

- `src/mcp/dispatch.rs:110` (`"list"` arm) — **migrate**.
- `src/mcp/dispatch.rs:336` (`dispatch_list`) — **migrate**.
- Deltas: scope was the `notebook:folder/` qualified selector
  resolved by `nb` (including `nb`'s own leading-slash/edge handling);
  typed fails closed as `NotFound` on absolute forms and confines to
  the notebook. Tag filter: `nb --tags` matching vs native tag match
  (`#`-prefix normalized on both). Limit: `nb -n` display limit vs
  first-`n` in lexical scope order. Empty scope: hint-stripped text
  (`0 items.`) vs empty list. Ordering/display: `nb` display text vs
  lexical relative paths with canonical selectors plus `numeric_id`.

### `search_notes(queries, mode, tags, folder, notebook)` → `search_notes_typed` (same params)

- `src/mcp/dispatch.rs:130` (`"search"` arm) — **migrate**.
- `src/mcp/dispatch.rs:301` (`dispatch_search`) — **migrate**.
- Deltas: `nb` search matching/ranking vs typed case-insensitive
  substring over title plus body text (`Any`/`All` across queries),
  tag-filtered like the typed list. Empty queries are
  `ValidationError` on both sides (the server also pre-checks).
  Same output-shape change as `list`.

### `list_tasks(folder, status, recursive, notebook)` → `list_tasks_typed` (same params)

- `src/mcp/dispatch.rs:183` (`"tasks"` arm) — **migrate**.
- `src/mcp/dispatch.rs:567` (`dispatch_tasks`) — **migrate**.
- Deltas: `nb todos tasks` enumeration with notebook-path scope
  expansion vs native `.todo.md` parse with `scope_files_recursive`;
  `status` (`TaskStatus::Open/Closed`) maps to item state on both
  sides but the item grammar is now the native one. Empty scope:
  `0 open tasks.` text vs empty list. Items were `nb` display lines;
  they are now `ListEntry` values with `#task-<n>` selectors.

### `list_folders(parent, notebook)` → `list_folders_typed` (same params)

- `src/mcp/dispatch.rs:213` (`"folders"` arm) — **migrate**.
- `src/mcp/dispatch.rs:601` (`dispatch_folders`) — **migrate**.
- Deltas: `nb --type folder` display vs typed direct-child dirs in
  lexical order, dot-directories skipped, missing scope terminal
  `NotFound` (vs `nb` error). Empty scope: `0 folders.` text vs
  empty list.

## Changed import signature

Old: `import_note(source: &str, folder, filename, convert: bool,
notebook) -> String`.
New: `import_note(source: &Path, folder, filename,
notebook) -> CommitOutcome`. No `convert` (removed outright, never
silently ignored); file-only v1 (URL-shaped sources refused with
`ValidationError`, zero network); destinations mangled natively with
hard `PathCollision`; refusal purity per the native-import spec.

- `src/mcp/dispatch.rs:232` (`"import"` arm, passes `args.convert`) — **migrate**.
- `src/mcp/dispatch.rs:623` (`dispatch_import`, passes `args.convert`) — **migrate**.
- `src/mcp/schemas.rs:355` (`ImportArgs.convert: bool`) — **remove**
  (with the two pass-throughs above).
- `src/mcp/schemas.rs:343` (`ImportArgs.source` documented as
  "File path or URL") — **migrate** (docs + validation: URLs now
  refuse; a `convert: true` caller must convert beforehand and import
  the result).
- Output envelope: `text_result(String)` (was `nb` import text plus
  the notebook warning) → `CommitOutcome`; the server decides its own
  import result shape.

## Removed `Config::disable_git_signing`

- `nb-api` `Config.disable_git_signing` is removed (it only fed the
  deleted `nb` spawn env; library git ops always pass `--no-gpg-sign`
  unconditionally).
- `src/lib.rs:49` (`disable_git_signing: self.commit_signing_disabled`)
  — **migrate**: delete the field (downstream compile break, one
  line). Downstream `Config.commit_signing_disabled`
  (`src/lib.rs:12`, default `src/lib.rs:25`, CLI `src/main.rs:22`,
  `src/mcp/git_signing.rs`, `src/mcp/server.rs:309`) becomes dead
  policy once the mapping is deleted — downstream decides whether to
  retire the flag or keep it as a no-op; that is their change, not
  this one.

## Lifecycle — no changes required

`show_notebook_status`, `show_notebook_path`, `create_notebook`,
ensure/exists/path resolution, and all one-shot writers
(`add_note`, `add_todo`, `add_bookmark`, `add_folder`,
`delete_*`, `move_note`, `edit_*`, `import_note` post-S2) are already
native and keep their signatures. The downstream lifecycle call sites
(`dispatch.rs` add/show/delete/move/mkdir arms, `main.rs:83`,
`git_signing.rs:15`) need no migration for S3.
