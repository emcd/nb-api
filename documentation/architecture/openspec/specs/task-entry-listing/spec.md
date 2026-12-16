# task-entry-listing Specification

## Purpose
TBD - created by archiving change add-task-entry-type. Update Purpose after archive.
## Requirements
### Requirement: Detailed task entries

The system SHALL provide `list_tasks_detailed(folder, status,
recursive, notebook)` returning one `TaskEntry` per checklist item
in `.todo.md` files under the scope (recursive iff set), in file
order. Each entry SHALL carry: `selector` in the identical
`<file selector>#task-<n>` form (1-based) as the typed listing,
`path`, `numeric_id` (from the file, as in the typed listing),
`text`, `state` (`TaskStatus` open/closed), and `fingerprint` of
the exact file bytes scanned. `TaskStatus` SHALL serialize as
lowercase `"open"` / `"closed"` (its existing serde renaming)
matching its deserialization. The `status` filter, scope
confinement, missing-scope `NotFound`, and notebook gating SHALL
match `list_tasks_typed` exactly. `list_tasks_typed` SHALL remain
unchanged in signature and behavior.

#### Scenario: Detailed listing carries text and state

- **WHEN** a todo file contains `- [ ] Buy milk` and `- [x] Done`
  items and the detailed listing runs unfiltered
- **THEN** entries SHALL carry texts `Buy milk` and `Done` with
  states `Open` and `Closed`, selectors `#task-1` and `#task-2` on
  the file selector, and the todo file's fingerprint

#### Scenario: Status filter matches typed listing

- **WHEN** the detailed listing is filtered to open (or closed)
  items
- **THEN** exactly the matching items SHALL be returned, agreeing
  item-for-item with the typed listing under the same filter

#### Scenario: State wire serialization is explicit

- **WHEN** a `TaskEntry` is serialized to JSON
- **THEN** its `state` field SHALL be `"open"` or `"closed"`
  (lowercase) and SHALL round-trip through deserialization

### Requirement: Counting parity by construction

Item detection for the detailed listing SHALL use the identical
byte predicate as the typed listing (lines beginning `- [ ]`,
`- [x]`, or `- [X]`; indented checklist lines do not count),
sharing one byte-based scan so the two listings cannot drift: the
scan returns state plus text byte slices and never decodes; the
typed listing is its boolean projection and SHALL keep counting
items whose payloads are not valid UTF-8, exactly as today.
Numbering SHALL be assigned before filtering (1-based, file
order) in both listings, so filtered views show ordinal gaps.
`text` SHALL be the line remainder after the checkbox prefix and
one optional separating space, trailing carriage return stripped,
otherwise untrimmed.

#### Scenario: Parity over edge-shaped lines

- **WHEN** a corpus mixes bare `- [ ]`, `- [ ]text`-adjacent,
  indented `- [ ]` lines, and CRLF line endings
- **THEN** detailed and typed listings SHALL agree on count,
  order, selectors, and states, and detailed texts SHALL reflect
  the extraction rule above

#### Scenario: Parity is proven per-state via typed filters

- **WHEN** detailed entries are partitioned by state and compared
  to separate typed Open-filtered and Closed-filtered listings
  (the unfiltered typed entry carries no state)
- **THEN** selector sets SHALL match per state, including ordinal
  gaps (e.g. open, closed, open yields open-filter selectors
  `#task-1` and `#task-3`)

#### Scenario: Malformed item payload still counts typed

- **WHEN** a counted item's payload bytes are not valid UTF-8
- **THEN** the typed listing SHALL retain its selector and count
  exactly as before, while the detailed listing SHALL fail typed
  `NonUtf8`

### Requirement: Snapshot fingerprint contract

A `TaskEntry` SHALL be a read-model snapshot of its file at
listing time: the carried `fingerprint` SHALL equal the fingerprint
of the file bytes scanned, so a consumer can detect staleness by
comparing against a fresh fingerprint before acting. Listing data
SHALL NOT by itself authorize mutation; writes remain subject to
the existing fingerprint-checked flows.

#### Scenario: Stale entry is detectable

- **WHEN** a todo file is modified after a detailed listing
- **THEN** the entry's fingerprint SHALL differ from the file's
  fresh fingerprint

### Requirement: Non-UTF-8 containers surface typed failure

The system SHALL fail the detailed listing with the existing typed
`NonUtf8` error (selector, path, kind) when a `.todo.md` container
in scope is not valid UTF-8 anywhere in the file — task payloads
and non-task prose alike (the whole file is validated before any
entry is produced) — rather than producing lossy text. The typed
listing's byte-based behavior for such containers SHALL NOT change.

#### Scenario: Invalid UTF-8 todo fails detailed listing

- **WHEN** an in-scope `.todo.md` file contains invalid UTF-8
- **THEN** `list_tasks_detailed` SHALL return `NonUtf8` typed
  failure and produce no partial entries

#### Scenario: Malformed non-task prose also fails detailed only

- **WHEN** invalid UTF-8 appears only in a non-task line while
  every item payload is valid
- **THEN** `list_tasks_detailed` SHALL return `NonUtf8`, while the
  typed listing SHALL retain its original counts and selectors

