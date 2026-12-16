## 1. Type and scan

- [x] 1.1 Add `TaskEntry { selector, path, numeric_id, text, state, fingerprint }` to `src/types.rs` with `Serialize`/`Deserialize` and `schemars` derives matching `ListEntry`; add `Serialize` to `TaskStatus` (existing lowercase renaming); serde round-trip tests pinning `"state":"open"/"closed"` wire values
- [x] 1.2 Add byte-based `scope::todo_items_detailed(&[u8]) -> Vec<(bool, &[u8])>` (state + text byte slices, never decodes; strip `- [ ]`/`- [x]`/`- [X]` prefix bytes, one optional space, trailing `\r`); refactor `todo_items` as its boolean projection so invalid-UTF-8 counting is preserved exactly

## 2. Client method

- [x] 2.1 Implement `NbClient::list_tasks_detailed` sharing scope/filter/recursion/gating with `list_tasks_typed`, numbering before filtering; validate whole-file UTF-8 before producing entries (invalid anywhere ⇒ typed `NonUtf8`, same construction as `list_todos`), then convert slices; per-file fingerprint computed over the scanned bytes; rustdoc states the snapshot contract, byte-based typed parity, and the non-UTF-8 divergence

## 3. Tests

- [x] 3.1 Parity corpus test: detailed vs typed agree on count/order/selectors; state parity proven against separate typed Open/Closed filter calls (incl. ordinal gaps), detailed text/state asserted against fixture; covers bare `- [ ]`, adjacent text, indented non-items, CRLF, empty text, folder scope, recursion on/off, missing scope `NotFound` parity
- [x] 3.2 Snapshot test: entry fingerprint equals fresh fingerprint immediately after listing, and differs after the file is modified
- [x] 3.3 Malformed pins: non-UTF-8 item payload — typed retains selector/count, detailed fails `NonUtf8`; non-UTF-8 non-task prose with valid items — typed unchanged, detailed fails `NonUtf8` with no partial entries
- [x] 3.4 Wire test: `TaskEntry` JSON round-trips with lowercase `state` values
- [x] 3.5 Regression: existing `list_tasks_typed`/`list_todos` suites unchanged; hermetic gate green with `NB_API_TEST_NB=/nonexistent/nb`; full default suite green
