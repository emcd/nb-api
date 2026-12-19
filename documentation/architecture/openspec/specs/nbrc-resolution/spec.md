# nbrc-resolution Specification

## Purpose
Define the store-resolution contract: after mode-specific resolution, a still-unselected store resolves to the default store when home is computable; no refusal mode exists.
## Requirements
### Requirement: No refusal for an unselected store
Store resolution SHALL NOT offer a refusal mode. The absence of a configured store is never itself a failure: after successful mode-specific resolution, a still-unselected store resolves to the default store. Mode semantics are otherwise unchanged — an rc assignment in `ParseNbrc`/`EvaluateNbrc` wins, a failing rc still errors, an uncomputable fallback still errors, and the selected path is still validated before use. Rc readability is part of resolution: a `NotFound` rc (custom `NBRC_PATH` or default rc path alike) is treated as an absent rc and falls through per mode precedence (explicit seeding, else default store); every other rc read failure (permission denied, is-a-directory, invalid UTF-8, or any other read error) SHALL fail resolution with a typed I/O error naming the rc path and SHALL NOT fall back.

#### Scenario: Rc supplies the store under Parse or Evaluate
- **WHEN** the mode is `ParseNbrc` or `EvaluateNbrc`, `NB_DIR` is unset, and the rc assigns a store
- **THEN** resolution returns the rc-supplied store

#### Scenario: Final unset or empty with computable HOME falls back
- **WHEN** the final value after mode-specific resolution is unset or empty and the home directory is computable
- **THEN** resolution returns the default store instead of failing

#### Scenario: Failing rc still errors
- **WHEN** evaluation is opted in and the rc exits unsuccessfully
- **THEN** resolution fails instead of falling back

#### Scenario: Undeterminable Parse content warns and falls back
- **WHEN** the mode is `ParseNbrc`, the rc carries content undeterminable without execution, and the home directory is computable
- **THEN** resolution warns and returns the default store instead of guessing

#### Scenario: Readable rc leaves preset unchanged without ambiguity
- **WHEN** the mode is `ParseNbrc`, the rc is readable and leaves the preset unchanged without ambiguity (absent, empty, or assigning nothing determinable — as distinct from an explicit unset or empty assignment, which clears), and a non-empty preset is set
- **THEN** resolution returns the preset with no warning

#### Scenario: Uncomputable fallback still errors
- **WHEN** no store is selected and the home directory is undiscoverable
- **THEN** resolution fails instead of inventing a default

#### Scenario: Selected path is still validated
- **WHEN** the selected store path points at a non-directory
- **THEN** resolution fails with a typed configuration failure

#### Scenario: Missing custom rc falls through like a missing default rc
- **WHEN** `NBRC_PATH` names an absolute path that does not exist, in `ParseNbrc` or `EvaluateNbrc` mode
- **THEN** resolution treats the rc as absent: an explicit `NB_DIR` seeding wins when set, otherwise the default store is returned when home is computable, and no missing-file configuration error is produced

#### Scenario: Unreadable rc hard-errors typed
- **WHEN** the rc path (custom or default) exists but cannot be read to a string — permission denied, a directory, or invalid UTF-8 — in `ParseNbrc` or `EvaluateNbrc` mode
- **THEN** resolution fails with a typed I/O error naming the rc path, and no seed or default-store fallback is taken

#### Scenario: Invalid-UTF-8 one-shot stream rc hard-errors
- **WHEN** `NBRC_PATH` names a FIFO whose single writer supplies invalid UTF-8 bytes and closes
- **THEN** first resolution fails with the typed I/O error for the unreadable rc instead of silently returning the default store
