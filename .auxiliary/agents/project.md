# Project Guidance

Project-owned knowledge the generated `AGENTS.md` entrypoint must not own.
Structured tracking stays in `nb`.

## Purpose

Typed Rust client for nb notebooks: reads and writes run directly
against the notebook store, with no `nb` subprocess in production
paths. Consumers: `nb-mcp-server`, `nbspec`, and any Rust
application driving `nb`.

## Tech Stack

Rust (2024 edition), tokio, git subprocesses (plus one date
probe). Text-first wire surface; BLAKE3 fingerprints; `.index`
numeric identity.

## Notes

- Guiding principle: full compatibility and interoperability with
  `nb` without invoking `nb`. Match `nb` functionality (formats,
  conversions, behaviors) natively where proportionate; exec of
  external programs when available — guarded on availability, as
  `nb` itself does — is an acceptable mechanism where native
  support is disproportionate. Never shell out to `nb` itself.
  (Operator direction 2026-12-14.)
- Pre-1.0 breaking changes ship without compatibility surface:
  no phased cutovers, no opt-in/opt-out flags, no legacy
  implementation retained alongside its replacement. Consumers of a
  new release explicitly opt in to its behavior; holding back means
  staying on the older release. Do not add flag-gated dual paths or
  backwards-compatibility shims to soften an interface break.
  (Operator directive 2026-11-12; recorded so the stance is not
  re-litigated per change. A reviewer who disagrees escalates to
  the operator in person instead of blocking on compat grounds.)
- Probing `nb` CLI semantics MUST go through the integration test
  harness (`NbTestEnv` plus `with_isolated_env`), never shell
  one-liners. One-liners inevitably miss Git environment isolation
  or fixture setup (`GIT_*` scrubbing, init checkpoints, author
  identity) and burn effort on false signals; the harness exists
  precisely because of those holes. (Operator directive
  2026-11-12.)
- Release rule: CI must be green before tagging. (Bundle-wide,
  operator-endorsed 2026-11-10; closes `todos/api/11`.)
- Consistency holds: future consistency holds must name artifact +
  notebook + single next-edit owner, or they don't gate.
  Cross-project consistency holds route through Coordinator.
  (Bundle-wide convention, operator-adopted 2026-12-01, after the
  nbrc-hold deadlock.)
- Release branches are built from `hotfix-*`, never worked on directly:
  do release-targeted work (including `fixup!` chains) on a `hotfix-*`
  branch, then create `release-*` fresh from the base tag by cherry-pick
  after finalization. The release branch is protected (no force-push),
  Tier-1 holds it hash-stable from approval to tag, and the whitespace
  gate diffs `event.before..HEAD`, so a rewrite also orphans the base
  SHA and reds the next QA run. Verify tree identity between the
  reviewed tip and the release tip. (Operator directive 2026-11-19;
  learned from 0.4.6.)
- Commit subjects are descriptive of the change, never of the
  review process: no tier or reviewer names (Tier-1/Tier-2,
  model or seat names), no proposal nicknames, no "address
  feedback" phrasing pointing at vanished conversations. Rationale
  belongs in the body in technical terms. (Operator directive
  2026-11-17.)
- Rolling handoff and team organization:
  `nb-api:coordination/general/5`.
- This project uses Nbspec (notebook-resident change orchestration),
  not vanilla filesystem OpenSpec. Always open
  `documentation/agents/nbspec.md` when a request mentions planning
  or proposals (words like proposal, spec, change, plan), introduces
  new capabilities, breaking changes, or architecture shifts, or
  sounds ambiguous enough to need the authoritative spec before
  coding. The template `procedures/` docs use generic OpenSpec
  wording; the Nbspec guide is authoritative here.
- Deviations
  - **Whitespace gate** is `scripts/check-whitespace.sh`, not
    `.gitattributes`. The `whitespace` attribute silences `git apply`
    and `git diff` for working-tree/index/staged comparisons, but
    does NOT silence `git diff --check` between two commits.
    Empirical commit-to-commit testing invalidated the `.gitattributes`
    exemption; the two-pass path-scoped script is the narrow
    replacement. See `scripts/README.md` and the embedded rationale
    in the script.
