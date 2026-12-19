## 1. Resolver read-error parity

- [x] 1.1 Swap the two error arms of the rc `read_to_string` match in `src/nbrc/mod.rs` `resolve_with`: `NotFound` (custom or default rc path) becomes absent (`None`, existing fallthrough applies) with the missing-custom `ValidationError` arm deleted; every other read error returns `Err(NbError::Io { path: rc_path, source })` mirroring the v0.4.6 baseline shape; relative-custom-path refusal, precedence, parse/evaluate behavior, and the absolute gate unchanged

## 2. Tests

- [x] 2.1 Flip pinned expectations: missing custom `NBRC_PATH` now falls through (default store with no seeding; explicit `NB_DIR` seeding wins when set) in `resolve_explicit_rc_path` and any matrix/integration pins encoding the old `ValidationError` (grep-driven sweep)
- [x] 2.2 Add hard-error pins: directory-as-rc returns typed `Io` in both modes; invalid-UTF-8 regular rc in `ParseNbrc` returns typed `Io`; downstream FIFO repro (writer thread supplies invalid UTF-8 once and closes → typed `Io`, never the default store) synchronized on pipe rendezvous with no sleeps; missing-default-rc fallthrough remains covered by existing matrix pins

## 3. Docs

- [x] 3.1 Sweep wording: `src/nbrc/mod.rs` module/`ResolutionMode` rustdoc where it describes rc read-error treatment; CHANGELOG `[Unreleased]` breaking-audit entries for both behavior changes (missing-custom fallthrough; unreadable rc hard-errors) recorded with the 0.5.3 release audit
