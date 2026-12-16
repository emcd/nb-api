## Context

`list_tasks_typed` (`src/client/write.rs`) scans each `.todo.md`
file with `scope::todo_items`, which returns only the closed/open
flags (`Vec<bool>`) for lines starting with `- [ ]`, `- [x]`, or
`- [X]`; entries identify items by `<file selector>#task-<n>`
(1-based, file order). `list_todos` already surfaces non-UTF-8
containers as typed `NonUtf8` failures because titles/state must
be faithful. The detailed listing needs the same scan plus the
text after the checkbox prefix, without forking the counting
definition into two implementations that can drift.

## Goals / Non-Goals

**Goals:**

- One listing call yields everything needed to render and
  state-check tasks: identity (selector/path/numeric id), text,
  open/closed state, and the scanned file's fingerprint.
- Counting parity with `list_tasks_typed` by construction, not by
  parallel re-implementation.
- Zero change to `list_tasks_typed` signature or behavior.

**Non-Goals:**

- No mutation shortcuts: entries are read-model snapshots; writes
  keep using the existing fingerprint-checked flows.
- No changes to `ListEntry` (additive-only per the 0.5.0 migration
  just completed downstream).
- No new scope/filter/recursion semantics — identical parameters
  and providers to the typed listing.

## Decisions

### D1: New `TaskEntry` + `list_tasks_detailed`, `ListEntry` untouched

Extending `ListEntry` with optional text/state fields was rejected:
consumers just migrated to `ListEntry` in 0.5.0, and optional
fields weaken the type for every non-task listing. A task-specific
entry (operator-approved shape option) keeps both contracts exact.
The method name mirrors `list_tasks_typed`'s parameter list
(`folder, status, recursive, notebook`) so call sites translate
mechanically. Task text extraction is deliberately the smaller
half of this design; its real constraint is D3.

### D2: Fields mirror `ListEntry` identity, plus text/state/fingerprint

`selector` uses the identical `<file>#task-<n>` form (1-based
positions in file order), `path` and `numeric_id` ride along from
the file entry exactly as in the typed listing. `text` is the line
remainder after the `- [ ]` / `- [x]` / `- [X]` prefix and one
optional separating space, with a trailing `\r` stripped and no
other trimming (leading interior spacing is content). `state`
reuses the existing filter enum `TaskStatus` (`Open`/`Closed`) —
the same enum already used as the filter, so filter and value
cannot disagree. `TaskStatus` currently derives only
`Deserialize`; this change adds the matching `Serialize` (the
existing `rename_all = "lowercase"` gives wire values `"open"` /
`"closed"`, pinned by an explicit DTO wire round-trip test). `fingerprint` is the `Fingerprint` of the exact file
bytes scanned. There is no `kind` field: the type itself asserts
todo items (a constant field would be noise, unlike the
heterogeneous `ListEntry`).

### D3: Single byte-based scan; typed counting is a projection

Add `scope::todo_items_detailed(&[u8]) -> Vec<(bool, &[u8])>`
returning `(closed, text-bytes)` per matched line under the
identical byte predicate (including its existing quirks: indented
checklist lines do not count; `- [ ]` with no trailing space
counts with empty text). Text stays as **byte slices** — the scan
never decodes, so the lightweight typed projection (`todo_items`,
mapping to the bool) keeps counting byte-identical for invalid
UTF-8 exactly as today: an item whose payload is non-UTF-8 still
counts in the typed listing. Refactoring `todo_items` as that
projection makes parity hold by construction.

The detailed client first validates the **whole file** as UTF-8
(any invalid byte anywhere — task payload or non-task prose —
fails the whole call, D4), after which the byte slices convert to
`&str` at ASCII line/prefix boundaries (checked conversion mapping
to the same typed error, defensively). Numbering is assigned
before filtering in both listings (1-based in file order), exactly
as `list_tasks_typed` does today, so filtered views keep stable
ordinals with gaps.

### D4: Non-UTF-8 surfaces typed `NonUtf8` (detailed only)

Faithful text cannot be produced from invalid UTF-8, so the
detailed listing follows `list_todos` discipline and fails the
whole call with `NbError::NonUtf8` when the file bytes are not
valid UTF-8 anywhere (checked over the whole file before any
entry is produced, not per item). The typed listing keeps its
current byte-based counting (it never decodes, so malformed
payloads count exactly as today); the divergence is documented
on the new method, not silently inherited.

Parity evidence therefore cannot come from the unfiltered typed
listing (`ListEntry` carries no state): the parity test compares
detailed entries against **separate typed Open-filtered and
Closed-filtered calls** (selector sets per state, including
ordinal gaps), and asserts detailed text/state directly against
the fixture content.

### D5: Fingerprint makes staleness detectable, not writes implicit

The entry's fingerprint identifies the revision the text/state
were read from. The contract (rustdoc) states entries are
snapshots: mutation flows must revalidate against the current
file (existing show/fingerprint and transaction checks). The
entry fingerprint is a raw-bytes BLAKE3 over the exact file bytes
(byte-exact per the normative spec — a document-body fingerprint
could miss a toggle of the todo title item, which lives in
metadata ranges), so staleness is detected by comparing against
a fresh listing (or a recomputed raw hash), not by passing it as
a document-fingerprint expectation; rustdoc states the distinct
hash domains explicitly. The library gains no write path keyed
on listing data. A test pins detectability: after modifying the
file, the listing fingerprint differs from a fresh listing.

## Risks / Trade-offs

- **Two listing methods to maintain** — mitigated by D3: one scan,
  two projections; the typed method's behavior is pinned by
  existing tests plus the new parity test.
- **Snapshot misuse (acting on stale text)** — mitigated by D5's
  carried fingerprint and explicit rustdoc; the library gains no
  write path keyed on listing data.
- **Memory**: detailed entries hold text+fingerprint per item —
  proportional to what the typed listing already materializes in
  selectors; acceptable for notebook-scale scopes.
