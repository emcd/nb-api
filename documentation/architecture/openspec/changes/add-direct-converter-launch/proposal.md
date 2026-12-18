## Why

0.5.2 shipped URL-import conversion behind `convert: true`, but on
macOS conversion refuses before spawn and on Linux with glibc
below 2.24 it refuses after resolution (`todos/api/23`). Both
refusals exist for one reason: the platform process spawner
(`posix_spawnp`/`execvp` family, which `tokio::process::Command`
uses on Unix) dispatches `/bin/sh` on ENOEXEC — including for
absolute paths — so an unlaunchable converter file (malformed,
wrong-platform, truncated, or swapped in unlaunchable between
resolution and launch) would execute as a shell script with
library privileges instead of refusing typed. A file swapped for
a different valid executable still runs that executable: the
resolved PATH entry is trusted host software, and identity
binding is not claimed.
Absolute-path resolution closed that hole for bare names but
cannot close it for the file itself on those platforms; prefix
magic screening was considered in the 0.5.2 cycle and rejected
(it does not remove the fallback, and the replacement window
remains).

The operator ruled on 2026-12-18 that the remediation is a direct
launch primitive — fork, dup2 stdio, `execve`, CLOEXEC error
pipe — rather than a standing platform refusal, and prioritized
the primitive over documenting the limitation. Kernel `execve`
has no shell fallback; the fallback is purely libc spawner
behavior, so bypassing `execvp`/`posix_spawnp` removes the defect
class on every qualified Unix target at once (macOS, old-glibc
Linux, the qualified BSDs, and the future fallbacks nobody has
met yet; unqualified Unix targets without a source-backed
signal-coverage bound refuse typed before fork rather than
launching) and restores conversion parity with `nb`, which
converts on those platforms today.

## What Changes

- The converter launch on Unix is replaced by a direct-launch
  primitive: the resolved absolute converter path is executed via
  `fork` + `dup2` (stdin/stdout pipes, stderr to `/dev/null`) +
  `execve` with the unchanged fixed sandboxed argv and
  `GIT_*`-scrubbed environment, reporting exec failure back to the
  parent over a CLOEXEC error pipe. No platform spawner, no shell,
  on qualified Unix targets (named set in the design: Linux
  generic/MIPS, Android LP64, macOS, FreeBSD, NetBSD, OpenBSD);
  unqualified Unix targets refuse `spawn_failed` before fork.
- macOS conversion is supported: the pre-spawn `spawn_failed`
  refusal and its `cfg(not(target_os = "macos"))` limbo through
  `src/convert.rs` are removed. Conversion runs on macOS under
  the same contract as Linux.
- The Linux glibc-below-2.24 refusal is removed along with the
  glibc version probe: `execve` has no libc-version-dependent
  fallback, so the 2.24 boundary stops existing.
- Everything caller-visible about conversion drive is unchanged:
  fixed argv (`--sandbox --from html --to markdown
  --wrap=preserve`), concurrent stdin/stdout/exit drive under the
  30-second deadline, 10 MiB output cap, bounded reap grace,
  nulled stderr, pinned writer ownership, and the `ConvertFailed`
  category taxonomy (`pandoc_missing` remains resolution absence
  only; every other launch failure — fork, pipe, dup2, execve,
  handshake protocol failure — is `spawn_failed`; wait failure
  with no other primary category is `pipe_failed`, while cleanup
  failure after a primary launch, timeout, or overflow category
  preserves that category). No raw
  OS error, errno, or stderr text surfaces in any error field.
- Bare-name resolution is unchanged and retained: `execve` does
  no PATH search, so library resolution to an absolute executable
  path is still what makes `pandoc_missing` exact and keeps
  relative/empty PATH components from reintroducing ambiguity.
- Windows launch is unchanged: `.EXE`-only resolution and the
  platform spawner (CreateProcess has no ENOEXEC shell fallback;
  `.BAT`/`.CMD` remain excluded). The drive loop is refactored
  behind a small internal child/pipe abstraction so both launch
  paths share one bounded-drive implementation.
- No public API change, no new `Config` field, no new crate
  dependency (`libc` is already a Unix dependency). This is
  support restoration, not a breaking change: conversions that
  refused `spawn_failed` on macOS and old-glibc Linux now run.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `native-import`: the Converted URL import requirement loses the
  macOS and old-glibc refusal dispositions and gains the
  direct-launch no-shell guarantee with its refusal scenarios;
  the Bounded, sanitized conversion execution requirement trades
  its `kill_on_drop` naming for a platform-neutral drop guard
  (direct kill on Unix, `kill_on_drop` on Windows) and otherwise
  stands.

## Impact

- `src/convert.rs`: direct-launch primitive (pre-fork CString/argv/
  envp preparation, pipe/CLOEXEC setup, async-signal-safe child
  sequence, errpipe handshake, single-owner reaper, AsyncFd pipe
  adapters), removal of the macOS gate and glibc probe, shared
  drive loop over a child abstraction. The child-side sequence is
  the only new `unsafe` surface and is confined to one function
  with its safety invariant documented at the site.
- `src/git_env.rs`: the scrubbed parent environment snapshot is
  exposed (crate-internal) as owned pairs for `execve` envp
  construction; scrub semantics unchanged.
- `src/lib.rs` rustdoc publishes three host contracts the
  primitive relies on: exclusive reaping (no code outside nb-api
  may reap a converter child, persisting until the library
  reaper retires it beyond future drop/grace, with violation
  consequence and support policy stated); launch coordination —
  no fork-retained descriptor copies during conversion lifetime
  on any Unix, plus, on platforms without atomic close-on-exec
  descriptor creation (including macOS, whose pinned libc Apple
  module lacks `SOCK_CLOEXEC`, making its branch documented
  non-atomic), no subprocess launch overlapping a conversion
  spawn outside the library's internal serialization (host
  launches and concurrent library git spawns included — the
  real macOS embedding constraint downstream adopters must plan
  around); and `pthread_atfork` handler compatibility (preserve
  mask/dispositions/descriptors, no conversion reentry, prompt
  prepare and parent handlers). The bounded-execution spec requirement
  carries these obligations.
- Tests: macOS refusal pins become launch pins (the stub suite
  runs on macOS); the glibc posture pin is deleted with the probe;
  shebang-less and malformed-magic pins must now pass by genuine
  `execve` ENOEXEC refusal on every qualified Unix platform, strengthened
  with a side-effect-marker assertion (script content that would
  create a file if shell-dispatched must create nothing); the
  live-pandoc fixture's `not(macos)` gates are lifted.
- Docs/specs: `native-import` delta spec; `src/convert.rs` and
  lib.rs support-limit wording; README limitation note; CHANGELOG
  entry under the 0.5.3 release audit (support restoration — no
  breaking surface).
- Deferred (separate changes in the 0.5.3 arc): regex search
  parity (`todos/api/22`) and binary import + LFS policy
  (`todos/api/21` + `/24`). This change does not alter search,
  admission, or naming behavior.
