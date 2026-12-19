## Context

`src/convert.rs` drives the converter today through
`tokio::process::Command` with a library-resolved absolute path
(`resolve_on_path`), fixed argv, piped stdin/stdout, nulled
stderr, `GIT_*`-scrubbed environment, and `kill_on_drop`. The
drive — concurrent stdin write, stdout drain, and exit wait under
one 30-second deadline, 10 MiB output cap, bounded reap grace —
is platform-neutral and pinned by an extensive stub suite
(`src/convert_tests.rs`, `src/convert_import_tests.rs`).

Two platform refusals sit in front of that drive:

- macOS: `convert_html_on_path` returns `spawn_failed` before
  resolution or spawn. Hosted qualification (0.5.2 cycle) observed
  the Darwin spawner dispatching `/bin/sh` on ENOEXEC even for an
  absolute path. Rust's Unix spawn on macOS goes through the
  `posix_spawnp`/`execvp` family; on Darwin that family carries
  the same shell fallback. On Linux the current glibc fast path
  uses `posix_spawnp` only when the path needs no PATH search —
  our resolved absolute paths avoid the search, which is why
  Linux works today despite the same libc family.
- Linux glibc below 2.24: Rust std uses the fork/`execvp` path
  there, and glibc `execvp` shell-dispatches ENOEXEC even for
  paths containing a slash. `convert_html_inner` therefore fails
  closed after resolution (missing still reports
  `pandoc_missing`), gated by a runtime `gnu_get_libc_version`
  probe (`glibc_version_supported`, `parse_glibc_version`).

The `cfg(not(target_os = "macos"))` limbo this produces runs
through the whole file: `ConvertLimits` fields, the category
constants, `CONVERT_ARGS`, and most of the test suite exist in a
reduced form on macOS, and the live-pandoc fixture is gated
`not(macos)` outright.

Operator rulings (2026-12-18, via NbMcp Owner; recorded on
`todos/api/23`): the characterization is confirmed (launch
semantics only, not converter trust), and a direct
fork+dup2+`execve`+CLOEXEC-errpipe primitive is the preferred
remediation over platform refusal. Downstream (NbMcp) holds its
adapt until this lands in a release, with no macOS exception.

## Goals / Non-Goals

**Goals:**

- Converter launch on every **qualified** Unix target (Linux
  generic/MIPS, Android LP64, macOS, FreeBSD, NetBSD, OpenBSD — the
  set with a source-backed signal-coverage bound, D2) goes
  through kernel `execve` with no libc spawner in the path, so
  ENOEXEC can never dispatch a shell — for malformed files,
  wrong-platform files, missing interpreters, and files swapped
  for unlaunchable ones between resolution and launch alike, on
  macOS, Linux (any libc, any version), and the qualified BSDs.
  Unqualified Unix targets refuse typed `spawn_failed` before
  fork instead of launching (availability consequence stated in
  D2).
- No process the host launches via prompt exec retains a live
  converter endpoint past its exec (atomic branches always;
  non-atomic branch outside the creation window, which is
  serialized + H2-covered), and a withheld errpipe EOF cannot
  stall or spuriously time out a healthy conversion (D2/D3).
  Fork-retained copies of live endpoints during a conversion's
  lifetime are excluded by host contract on all Unix (H2 in D4);
  CLOEXEC protects exec, not fork, and this design does not
  claim otherwise.
- Caller-visible conversion behavior is unchanged: fixed sandboxed
  argv, concurrent bounded drive, category taxonomy, sanitization,
  admission/naming pipeline. macOS and old-glibc conversions move
  from typed refusal to working.

**Non-Goals:**

- Replacing other subprocess launches (git invocations elsewhere
  in the crate keep their current spawner). This change is scoped
  to the converter launch, the `todos/api/23` defect; broadening
  the unsafe surface to every spawn site needs its own audit.
- Identity binding of the resolved converter file. A file swapped
  for a different *valid* executable between resolution and launch
  still executes as that program: the resolved PATH entry is
  trusted host software, on the same footing as `PATH` itself.
  (`fexecve`/`execveat` on a pre-opened fd would bind identity on
  Linux, but macOS has no `fexecve`; the guarantee this change
  makes is scoped to unlaunchable replacements, which refuse
  typed with no shell execution.)
- Any public API addition or change; any new dependency; any
  change to resolution policy, limits, or error categories.
- Windows launch changes (see D5: CreateProcess has no ENOEXEC
  shell fallback, and `.EXE`-only resolution already excludes the
  cmd.exe-dispatched forms).

## Decisions

### D1: Direct `fork` + `dup2` + `execve` + CLOEXEC errpipe on Unix

The Unix converter is launched by an in-crate primitive:

1. Parent prepares everything (D2): argv and envp `CString`
   vectors, pointer arrays, the stdin/stdout/errpipe/kill pipes,
   a `/dev/null` write fd for stderr, and the signal protocol
   (D2). Every prepared fd is staged at or above 3 before the
   fork (D2), so no child-side step can clobber a source endpoint.
2. `fork()`. In the child, only async-signal-safe calls on
   precomputed values (D2): close the unneeded ends (including
   every kill-pipe copy), `dup2` the stdin read end to 0, stdout
   write end to 1, `/dev/null` to 2, clear FD_CLOEXEC on fds
   0/1/2, close the remaining prepared fds above 2 except the
   errpipe write end, sanitize signal dispositions, reset SIGPIPE
   to SIG_DFL, restore the original signal mask, then
   `execve(resolved_path, argv, envp)`.
3. On any child-side failure (dup2/close/execve), the child writes
   the errno (`c_int`, one 4-byte write) to the errpipe (best
   effort) and `_exit`s. On successful exec the errpipe write end
   closes via CLOEXEC.
4. The parent closes its copies of the child ends, spawns the
   reaper (D4), wraps the parent pipe ends, and starts the drive
   immediately. The launch handshake then runs concurrently
   inside the drive (D3) — driving never waits for exec
   confirmation, so no handshake state can block stdin feeding or
   stdout draining.

Alternatives considered: prefix-magic screening was rejected in
the 0.5.2 cycle (malformed files with accepted magic still reach
a spawner fallback). Direct `posix_spawn` (distinct from
`posix_spawnp`) was considered separately: our hosted Darwin
evidence indicts the `posix_spawnp`/`execvp` search family, and
the ENOEXEC behavior of Darwin `posix_spawn` file actions was
not independently established, so it cannot carry the guarantee
by construction without new hosted evidence; `execve` is chosen
because the no-fallback property is a kernel-syscall property,
uniform across macOS, old-glibc Linux, and musl, with the
errpipe protocol giving exact spawn-failure classification.
`vfork` as the exec witness was considered and not chosen: the
concurrent handshake (D3) removes the need for parent suspension,
and vfork's shared-memory child constraints are stricter than
fork's. An external-exec crate dependency was rejected: the
primitive is `libc` calls the crate already depends on, and an
audit-able in-crate implementation keeps the fork-safety
discipline visible at one site.

### D2: Descriptor creation, staging, and the signal protocol

**Atomic-creation strategy (all newly created fds).** The
inheritable-fd hazard is a creation syscall that returns an fd
without CLOEXEC followed by a separate `fcntl` to set it: a
concurrent host fork or launch inside that window inherits a
non-CLOEXEC copy — a converter stdin write end (suppressing EOF
to a healthy converter), a stdout write end, an errpipe writer
(delaying EOF; see D3 for why even that is no longer load-bearing),
or a kill-pipe end (a stolen kill byte). Creation strategy is
selected **at compile time per target** — no runtime probing is
claimed to close an inheritance window (a post-call `F_GETFD`
readback can observe flag state but can never retroactively
undo a leak in the window before it):

- **Atomic pipes** (`cfg(target_os = "linux" | "android")`):
  `pipe2(O_CLOEXEC)` for all four pipes (stdin, stdout, errpipe,
  kill). Atomic by syscall construction; no lock, no H2.
- **Atomic socketpairs** (`cfg` BSDs where the pinned `libc`
  exposes `SOCK_CLOEXEC` — FreeBSD/NetBSD/OpenBSD in libc
  0.2.189): `socketpair(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0, …)`
  for all four pairs. The converter's fds 0/1 are then socket
  ends; read/write/EOF/EPIPE semantics for the drive are
  identical for its purposes, and errpipe framing relies on
  byte accumulation, never on stream atomicity (D3). No lock,
  no H2.
- **Non-atomic** (every other Unix target — **including macOS,
  whose pinned libc Apple module does not define
  `SOCK_CLOEXEC`**): `pipe()` + immediate `fcntl(FD_CLOEXEC)`
  per end. This branch is documented as non-atomic, stated
  directly rather than behind a runtime fallback lottery, and
  is unconditional-under-H2 (D4): the library serializes its
  own conversion spawns with an internal spawn lock held from
  first fd creation through the parent's return from `fork()`
  (covering overlapping library conversions on this branch),
  and host contract H2 covers every launch outside that lock —
  host forks/launches and concurrent non-conversion library
  subprocess launches (e.g. git spawns from concurrent calls).
- `/dev/null`: `open(O_WRONLY|O_CLOEXEC)` — CLOEXEC atomic in
  the open itself on every supported Unix.
- The guard dup of the kill read end (D4) uses
  `fcntl(F_DUPFD_CLOEXEC, …)`, atomic in the dup syscall; the
  >= 3 staging remaps below likewise use `F_DUPFD_CLOEXEC`.

`O_NONBLOCK` is set on the parent data ends after creation via
`fcntl`: file-status flags carry no inheritance hazard (the
ends are closed in the child before exec, and no I/O occurs on
them pre-fork by this code), so atomicity is not required there.

**Staging.** After creation, every prepared fd is remapped to
the range >= 3 (`fcntl(F_DUPFD_CLOEXEC, 3)` plus close of the
original) if it landed on 0, 1, or 2 — which happens when the
host was launched with a closed stdio slot. Staging happens
entirely pre-fork in the parent, so the child sequence never has
to reason about source/target collisions, and the
CLOEXEC-on-stdio-target edge (a `dup2(x, x)` no-op leaving
CLOEXEC set) cannot arise from a prepared source. The child
still clears FD_CLOEXEC on fds 0/1/2 after its dup2s, which is
then unconditionally correct.

**Descriptor lifetime.** Atomic creation governs exec-time
inheritance only. A fork during a conversion's lifetime copies
the parent's *live* endpoints (stdin writer, stdout reader,
errpipe, kill pipe) into the fork child on every branch,
CLOEXEC notwithstanding — CLOEXEC closes copies at exec, not at
fork. A prompt-exec child therefore sheds its copies at its
exec (atomic branches: unconditionally; non-atomic
branch: copies made after the creation-window `fcntl` carry
CLOEXEC and shed at exec too), but a fork-only worker that
retains inherited descriptors suppresses stdin EOF (healthy
converter times out, bounded by the deadline) and can read or
write data ends. Preventing that class is host-contract work,
not creation work: H2 (D4) excludes fork-and-retain workers
during conversion lifetime on all Unix, and excludes
creation-window launches on the non-atomic branch. Ordinary
prompt-exec launches on atomic branches need no serialization.

**Atfork callbacks.** Ordinary `fork()` runs the host's
registered `pthread_atfork` handlers — prepare handlers in the
parent before the fork, child handlers in the child before any
library child code, parent handlers in the parent after — all
outside the library's control. An incompatible handler can
unblock signals or alter dispositions in the child (admitting a
caught handler before sanitization), close or dup descriptors,
stall the parent before the drive starts, or reenter conversion
spawn (deadlocking on the non-atomic spawn lock). The library
does not attempt to suppress host callbacks (no qualified
primitive removes them portably); instead host contract H3
(D4) requires compatible callbacks as a public precondition.
The signal proof below is scoped accordingly: it covers
application-catchable signals under H1–H3.

**Signal protocol.** The pre-exec interval must contain no
execution of host signal handlers, by construction rather than
by enumeration (dispositions are process-shared; another thread
can install a handler at any time, so a caught-set snapshot is
stale the moment it is taken):

1. Pre-fork, the parent blocks **all** blockable signals in the
   calling thread (`sigfillset` minus SIGKILL/SIGSTOP via
   `pthread_sigmask`), recording the prior mask. From this
   instant until exec, caught-handler execution in the child is
   impossible: the child inherits the blocked mask, and no
   handler can run while its signal is blocked. The parent
   restores its recorded mask immediately after the fork.
2. In the child, after the dup2s, dispositions are sanitized
   over the target's full application-catchable range
   `1..SCAN_BOUND`, where `SCAN_BOUND` is a compile-time
   per-target **numeric** bound — one past the highest signal
   in the target's actual application `sigaction` range,
   documented per target from its signal headers. It is never
   derived from `NSIG` alone (FreeBSD `NSIG` counts only the
   old standard signals) nor from the real-time subrange (a
   `> SIGRTMAX` assertion passes while omitting valid higher
   slots), and never from runtime APIs (the locked Linux libc
   exposes `SIGRTMAX()` as a function, unusable in const
   arithmetic; the Linux bound below is the documented kernel
   ABI value). Per-target bounds: Linux generic **65** (signals
   1..=64: standard 1..31, real-time 34..64; glibc-internal
   32/33 skipped via EINVAL); Android LP64 **65** (Bionic
   `sigset_t` is 64-bit there; ILP32 Android `sigset_t` covers
   only 32 bits, so upper handlers cannot be blocked pre-fork —
   ILP32 Android is unqualified and fails closed; a full-width
   `pthread_sigmask64` path, API 28+, is future work and not
   claimed); Linux MIPS **129**
   (MIPS UAPI `_NSIG` = 128 with `SIGRTMAX` = `_NSIG` — the
   generic Linux bound of 65 is not Linux-wide); FreeBSD/NetBSD
   **129** (FreeBSD `_SIG_MAXSIG` = 128 and kernel/libthr
   `sigaction` validity is `_SIG_VALID` over that full range —
   real-time 65..126 plus reserved slots above — so the
   exclusive bound is at least 129, asserted compile-time
   against that range, not the RT subrange); OpenBSD **33**
   (`NSIG` = 33 and the kernel admits slots < 33, including
   SIGTHR = 32 — macOS's bound must not be shared here); macOS
   **32** (`NSIG` = 32, signals 1..=31, no real-time signals).
   Every other Unix target is **unqualified**: the locked
   binding exposes no source-backed bound for it (e.g. solarish
   offers a runtime RT API but no `NSIG` constant), so the
   table yields no bound there and spawn fails closed before
   fork (placement below). The qualified set is exactly Linux
   (generic and MIPS ABIs), Android LP64, macOS, FreeBSD,
   NetBSD, and OpenBSD; the compile-time assertion encodes this
   coverage per branch (bound value plus documented
   reserved-slot exclusions), so qualifying a new target
   requires adding its source-backed bound deliberately.
   Qualification requires **mask coverage as well as scan
   coverage**: step 1's `sigfillset`/`pthread_sigmask` must be
   able to block the target's full catchable range before fork
   (the Android ILP32 exclusion above is a mask-coverage
   failure, not a scan failure), and step 2's bound must cover
   that same range; a target failing either is unqualified.
   Query `sigaction` per signal; a query
   failing with EINVAL denotes a reserved or nonexistent slot
   (glibc-internal signals 32/33, gaps) and is skipped — no
   application handler can exist on such slots
   (SIGKILL/SIGSTOP are uncatchable by construction and likewise
   admit no handler) — while any other query failure is a
   sanitization error. A caught handler is replaced with
   SIG_DFL; SIG_IGN is preserved; SIG_DFL is left alone.
   **Fail closed:** a failed SIG_DFL installation (or
   non-EINVAL query failure) writes the errno frame and
   `_exit`s — the child never execs with user handlers
   potentially live. Disposition changes in the forked child are
   private to the child (fork copies the table), so the
   parent's handlers are untouched. Caught→SIG_DFL is also
   exactly what `execve` would do, so post-exec disposition
   semantics are unchanged.
3. SIGPIPE is then set to SIG_DFL unconditionally — parity with
   Rust std's Unix spawn, which resets SIGPIPE in the child
   (the converter gets ordinary SIGPIPE death on a closed output
   pipe, not the runtime's ignored disposition). This is a
   disposition change only: SIGPIPE stays blocked until the
   step-4 mask restore, like every other signal.
4. The child restores the recorded original mask penultimately,
   immediately before `execve`. The forked child starts with an
   **empty pending set** (pending signals are not inherited
   across fork); only signals that arrive at the child in the
   interim can be pending at the restore, and by step 2 their
   dispositions are SIG_DFL/SIG_IGN — delivery at unmask takes
   the default/ignore action, never a user handler. The residual
   window (restore → `execve` entry) can therefore produce a
   default action from a signal arriving in that span, never
   host code execution; arriving signals include process-group
   directed ones (the child stays in the host's process group —
   no `setsid`, parity with the prior spawner — so no new pid
   knowledge is needed to reach it). Post-exec mask and
   dispositions equal the host's originals (with SIGPIPE at
   SIG_DFL per std parity).

**Unqualified targets fail closed before fork.** On a Unix
target with no table bound, spawn returns `spawn_failed` after
resolution (so `pandoc_missing` precedence is preserved) and
before any pipe creation or fork — the same placement the
retired glibc gate used. Availability consequence, stated
plainly: conversion is unsupported on unqualified Unix targets
(typed refusal, nothing created), pending a deliberate
source-backed bound addition; it never launches unsanitized.

**Fork-safety discipline.** The host is a multithreaded tokio
runtime, so between `fork()` and `execve()` the child calls only
async-signal-safe functions (`close`, `dup2`, `fcntl`, `write`,
`sigaction`, `signal`, `pthread_sigmask`, `execve`, `_exit`) on
precomputed pointers/integers. No allocation, no locking, no
Rust stdio, no env lookup, no panicking path (the sanitization
loop uses a stack `sigaction` struct and integer signal numbers
computed pre-fork). This is the same discipline as std's own
fork fallback and `posix_spawn` implementations.

Setup failure before a successful fork (creation/staging/mask)
is `spawn_failed`, and a small RAII guard closes every prepared
fd on those paths (prior mask restored) and disarms at the fork
point, where ownership splits by branch.

### D3: Concurrent launch handshake inside the drive

Spawn returns as soon as the child exists and its pipes are
wrapped; exec confirmation is folded into the drive instead of
preceding it. The errpipe read end is nonblocking and registered
(`AsyncFd`) at spawn; the drive loop gains an errpipe branch
(active until EOF or a complete frame) alongside the existing
writer/stdout/wait/deadline branches, all under the one overall
deadline computed at spawn:

- **Frame complete (4 bytes accumulated, EINTR/short reads
  handled purely by accumulated byte count — no transport
  atomicity is assumed for pipes or stream sockets alike).**
  Exec failed — the only writer
  ever writes this frame, and only on pre-exec/exec failure.
  Classification latches to `spawn_failed`: kill via the reaper
  channel, bounded reap, return. The errno value is consumed
  only as presence, never surfaced.
- **EOF.** All write ends are closed (successful exec via
  CLOEXEC, or death): the branch deactivates; if the child is
  still running, exec is confirmed. EOF is a sufficient
  confirmation under the D2 atomic-creation strategy (no copy
  can persist past the holder's exec), but the drive never
  *depends* on it (next bullet).
- **Withheld EOF.** If an errpipe writer copy is retained
  despite D2 (non-atomic-branch coordination violation, or the
  test seam), EOF is delayed potentially past child exit — but
  the drive is already feeding stdin and draining stdout
  concurrently, so a healthy converter completes normally and
  the terminal drain (below) classifies by exit. The handshake
  can no longer stall the data plane: there is no pre-drive
  wait left to stall.
- **Terminal drain.** Before any terminal classification
  (exit observed, deadline, overflow, pipe failure), the
  errpipe is drained nonblocking: a complete **or partial**
  frame means exec never succeeded → `spawn_failed` (overriding
  the exit classification; a failed exec cannot produce
  converter output, so no success is ever overridden). Clean
  drain (EOF or EAGAIN with zero bytes) → classification by the
  terminal condition itself. Precedence: errno frame >
  terminal condition, with the existing rule intact one level
  down — cleanup failure (kill/reap) after any primary category
  preserves that category (D5/D7).
- **Registration/arming failure.** If the errpipe `AsyncFd`
  cannot be registered at spawn, or a mid-drive errpipe read
  errors (other than WouldBlock), that is a protocol failure:
  kill via the channel, bounded reap, `spawn_failed` (subject
  to the same terminal-drain precedence if a frame also
  arrived).
- **Cancellation.** The child handle is owned by the spawn
  future's scope from the moment the reaper exists; dropping
  the future at any point (handshake included) drops the
  handle, whose Drop issues the kill request (D4). The child is
  never left running by an abandoned spawn.

The frame/EOF/terminal classification is factored into a small
pure helper (`LaunchWatch` state transitions) so its table is
unit-pinned without process orchestration (D9), including the
withheld-EOF-then-clean-exit case. A crate-internal test seam
retains a dup of the errpipe write end across the drive
(production: never) so the withheld-EOF integration pin is
deterministic (D9).

### D4: Single-owner child reaping under a published host contract

PID-reuse safety is the load-bearing correctness property of
the Unix child plumbing. The design removes the library-internal
race by construction, and publishes the one host precondition
that remains as a contract (H1) rather than pretending runtime
detection can substitute for it.

- **Ownership.** A named `std::thread` (the reaper) owns the pid
  from its creation. Nothing else retains the pid after the
  spawn step hands it to the reaper closure: the drive-side
  handle holds no pid field, only the kill channel and the exit
  receiver. Under H1, the reaper is the only component that
  ever calls `waitpid` or `kill` for this child.
- **Kill channel.** The kill pipe is created in the pre-fork
  preparation (D2 branch strategy; under the spawn lock on the
  non-atomic branch) alongside the data pipes; the child
  closes its copies pre-exec. The reaper owns the read end; the
  handle holds the write end plus a *guard* read-end dup
  (`F_DUPFD_CLOEXEC`) it never reads: with a reader always
  present while the handle lives, a kill write can never raise
  SIGPIPE in the host even after the reaper has exited. Handle
  and reaper share a completion flag (`Arc<AtomicBool>`) that
  means **terminal reap/gone only**: the reaper sets it
  immediately when `waitpid` reports a terminal outcome
  (exited, signaled, or ECHILD-gone), before reporting over the
  oneshot. `WNOHANG` returning zero (child still running) and
  EINTR iterations never set it — a running child with a
  pending wait must remain killable. `kill()` is a no-op — no
  byte written, counter unchanged — once an exit is cached
  **or** the completion flag is set; otherwise it writes one
  byte (nonblocking, result discarded) and increments the
  crate-visible request counter (the seam the synchronized
  reaped-unobserved-exit pin asserts on). The flag narrows the
  reaped-but-uncached window in which a kill request would be
  pointless; the check-then-write race against a concurrent
  reap can still produce one unread byte in the pipe, but never
  a post-reap signal — only the reaper signals, and it has
  exited its loop by then (the no-post-reap-signal guarantee
  rests on sole ownership, with the flag as the suppression
  mechanism for requests, not as a lock).
- **Reaper loop.** `waitpid(WNOHANG)` alternating with a 5 ms
  `poll` on the kill pipe, EINTR retried (zero/EINTR → loop,
  completion unset):
  - exit observed → set completion, decode, send over the
    oneshot, exit thread;
  - kill byte read → `kill(pid, SIGKILL)` while the pid is
    still owned and unreaped (a pid cannot be recycled before
    reap, so this signal cannot reach a recycled pid **under
    H1**), then blocking EINTR-retried `waitpid`, set completion,
    send, exit;
  - `ECHILD` → set completion; the child was reaped outside
    this protocol: send a distinct gone-without-exit result
    and exit. The
    drive classifies it `pipe_failed` when no primary category
    applies. ECHILD is an observation, not a repair: under an
    H1-violating host the race described in H1 may already have
    occurred before ECHILD was seen.
- **Wait.** `wait()` awaits the oneshot by reference and caches
  the outcome in the handle, so a wait future dropped mid-poll
  by the drive loop's `select!` loses nothing. Alternatives
  rejected: `tokio::task::spawn_blocking` (pool thread held per
  conversion, runtime-shutdown coupling); a blocking-`waitpid`
  waiter plus drive-side signaling (the PID-reuse race);
  pidfd-based signaling (Linux-only — macOS has no pidfd, and
  `pidfd_open` itself races a violating reaper, so H1 would be
  required on macOS regardless; a uniform contract is simpler
  and honest on both).
- **Drop.** Drop calls `kill()` (result discarded): with no
  cached exit and completion unset it writes the kill byte and
  drops the fds — the reaper kills and reaps, its send failing
  against the dropped receiver. With completion already set
  (reaped, observed or not), Drop writes nothing and issues no
  signal request. No synchronous-exit or guaranteed-reap claim
  is made at drop.
- **Pre-reaper failure protocol.** If reaper-thread spawn fails
  after a successful fork, no reaper exists and nothing has
  reaped the child **under H1**: the spawn step itself SIGKILLs
  the raw pid and poll-reaps under the reap-grace bound;
  expiry abandons the child to OS orphan handling (the same
  unverified-cleanup class the drive documents) and returns
  `spawn_failed`. Raw-pid signaling exists only inside this
  protocol and inside the reaper, never concurrently.
- **Host contract H1 (exclusive reaping; to be published in
  crate rustdoc and the bounded-execution spec requirement).**
  No code outside nb-api — host process, its other libraries,
  or its runtimes — may reap a converter child owned by nb-api,
  by any mechanism: no wildcard `waitpid(-1, …)`/`wait(-1)`
  harvesting insofar as it can take the converter child, no
  SIGCHLD disposition of ignore/`SA_NOCLDWAIT`, and no other
  configuration with auto-reaping effect. The obligation runs
  from converter fork until the library reaper retires the
  child — signaling authority that can persist **beyond the
  conversion future (drop) and beyond the reap grace** while a
  detached reaper still owns the pid — not merely while a
  conversion future is active; in practice: no foreign-child
  auto-reaping in any process that runs conversions. Scope
  note: reaping the host's *own* `Command`
  children (tokio's orphan handling is scoped to tokio-spawned
  pids) does not violate H1; H1 binds only converter children.
  Consequence of violation: the kill/cleanup guarantees are
  void — a violating reaper can reap the converter between the
  reaper thread's `WNOHANG` check and its SIGKILL (or before
  the pre-reaper cleanup signal), after which the pid may be
  recycled and a converter-intended signal can reach an
  unrelated process; eventual ECHILD detection does not undo
  that race. Support policy: an H1-violating host is an
  unsupported embedding configuration for conversion; the
  library detects the common case (ECHILD → `pipe_failed` with
  no primary category) but cannot make it safe.
- **Host contract H2 (launch coordination).** Two clauses:
  (a) *Lifetime fork-retention exclusion (all Unix, all
  branches):* while a conversion is in flight, the embedding
  process must not fork a worker that retains inherited
  descriptors (fork without prompt exec, or any fork whose
  child keeps inherited fds open) — such a worker copies live
  converter endpoints regardless of CLOEXEC branch and can
  suppress stdin EOF (healthy converter → bounded timeout),
  consume or inject data, or steal kill bytes. Prompt-exec
  launches (fork+immediate exec / `posix_spawn` family) are
  safe on atomic branches without any serialization, and on
  the non-atomic branch outside the creation window below.
  (b) *Creation-window exclusion (non-atomic branch only,
  including macOS unconditionally there):* no launch outside
  the library's internal conversion-spawn serialization may
  run concurrently with a conversion spawn's
  descriptor-creation window — the embedding process must not
  fork or launch subprocesses from other threads during a
  conversion spawn, and concurrent nb-api calls that launch
  subprocesses (git spawns) must not overlap a conversion
  spawn either (conversions against each other are serialized
  by the library's spawn lock; everything else is the
  embedder's coordination obligation). Consequence of
  violation: endpoints leak into launched processes
  (stdin/stdout EOF suppression, kill-byte theft), potentially
  turning a healthy conversion into a timeout or refusal. This
  is the real macOS embedding constraint downstream adopters
  must plan around (noted in the proposal Impact).
- **Host contract H3 (`pthread_atfork` compatibility).**
  Handlers registered by the embedding process must be
  compatible with conversion spawns: in every phase (prepare,
  child, parent) they must preserve the process signal mask,
  signal dispositions, and descriptors they do not own; child
  handlers must be fork-safe (async-signal-safe, no allocation
  or locking) and must not raise signals or alter signal state;
  no handler may invoke nb-api subprocess conversion directly
  or indirectly (spawn-lock reentry would deadlock on the
  non-atomic branch); prepare and parent handlers must return
  promptly (prepare runs synchronously pre-fork in the calling
  thread and parent runs before the drive starts — an unbounded
  handler in either phase stalls the spawn/drive for the same
  reason). The library cannot suppress host callbacks portably;
  incompatible callbacks void the pre-exec no-handler guarantee
  (D2) and the spawn-window guarantees above.
- **Pipes.** Parent data ends become
  `tokio::io::unix::AsyncFd<std::fs::File>` behind small
  `AsyncRead`/`AsyncWrite` newtypes (poll-ready + try-io,
  `WouldBlock` → `Pending`). `tokio::fs::File` was rejected
  (blocking-pool I/O breaks pinned-writer cancellation
  semantics); `UnixStream::from_raw_fd` was rejected as a
  socket-typed API misapplied to pipes. Each raw fd is owned by
  exactly one `File`; setup-error paths close via the D2 guard.

### D5: One drive loop over a child abstraction; Windows unchanged

The concurrent drive moves behind a crate-internal abstraction
so it is written once:

- `ConvertChild` enum: Unix handle (D4; no pid, kill channel +
  cached-exit wait) on `cfg(unix)`, `tokio::process::Child`
  otherwise (Windows). Methods: `wait()` → classified exit,
  `kill()`, and extraction of stdin (as a boxed
  `dyn AsyncWrite + Send + Unpin`) and stdout (boxed
  `dyn AsyncRead + Send + Unpin`) at spawn — which returns
  immediately after fork/reaper/wrap (D1 step 4), with the
  errpipe watch (D3) carried inside the drive handle.
- `terminate_bounded` becomes abstraction-generic: kill, then
  `timeout(grace, wait())`, result discarded — same
  unverified-cleanup contract as today: cleanup failure never
  masks a primary launch/timeout/output category, and
  `pipe_failed` for wait failure applies only when no primary
  category exists (the spec's bounded-execution requirement is
  authoritative on this distinction).
- The Windows branch keeps today's construction verbatim
  (`Command::new(resolved)`, `.EXE`-only resolution,
  `kill_on_drop(true)`, tokio `scrub_git_env`): CreateProcess
  has no ENOEXEC-to-shell fallback, and `.BAT`/`.CMD` exclusion
  already keeps cmd.exe dispatch unreachable.

### D6: Environment — scrubbed snapshot as owned `KEY=VALUE` pairs

`execve` takes an explicit envp, so the Unix path builds it from
the same snapshot the tokio path applies via `scrub_git_env`:
`filter_routing_vars(std::env::vars_os())` in `src/git_env.rs`,
exposed crate-internally as owned pairs and re-exported to the
converter as `KEY=VALUE` byte strings (Unix `OsStr` bytes;
interior-NUL failure — impossible from a kernel env snapshot —
maps to `spawn_failed` defensively). Scrub semantics (every
`GIT_*` dropped on Unix, snapshot-then-filter race posture) are
unchanged and remain pinned by the existing git_env tests; the
converter's GIT_*-scrubbed-environment requirement now holds by
construction on both launch paths. The stub suite's env pin gains
a Unix assertion that a poisoned `GIT_DIR` never reaches the
converter.

### D7: Failure taxonomy mapping (unchanged categories)

| Condition | Category |
|---|---|
| No executable candidate on PATH (resolution) | `pandoc_missing` (unchanged, pre-fork) |
| Creation/staging/mask setup failure (incl. atomic-creation fallback failure) | `spawn_failed` |
| `fork` failure | `spawn_failed` |
| Child dup2/close failure or `execve` failure (incl. ENOEXEC, ENOENT interpreter, EACCES), via errpipe errno frame | `spawn_failed` |
| Errpipe protocol failure (partial frame at terminal drain, read/registration failure, reaper-thread start failure) | `spawn_failed` (single-owner cleanup first) |
| Deadline expiry (incl. while launch still unconfirmed) | `timeout` |
| Child exits nonzero or by signal, no errno frame | `pandoc_failed` (as today: `!success()`) |
| stdin write error other than BrokenPipe arbitration | `pipe_failed` |
| stdout read error | `pipe_failed` |
| Wait failure with no exit observed and no primary category | `pipe_failed` (parity with wait `Err` today; includes reaper ECHILD under H1 violation) |

Cleanup failure (kill or bounded reap) after any primary
category — launch, timeout, overflow, pipe — preserves that
primary category; `pipe_failed` never overrides it. The errno
frame overrides exit classification (exec never succeeded), but
a frame cannot coexist with converter output, so no successful
conversion is ever reclassified. No errno, OS error text, or
exit text enters any error field — the errpipe carries an
integer to the parent and is consumed only as present/absent.

### D8: Retired platform machinery

Deleted with the gates that needed them: the macOS fail-closed
arm in `convert_html_on_path`, every
`cfg(not(target_os = "macos"))` limbo field/guard in
`ConvertLimits` and the category constants (all become
unconditional), `glibc_version_supported` / `parse_glibc_version`
/ `glibc_supports_direct_spawn` and the `gnu_get_libc_version`
probe (the 2.24 boundary was a spawner property; kernel
`execve` has no libc-version-dependent behavior), and the
`resolve_on_path` doc paragraph recording the macOS limitation
(replaced by the direct-launch guarantee). `ConvertLimits`
returns to a plain derived-`Default`-able struct — the manual
impl existed only for the empty-macOS field set.

### D9: Test strategy — the suite stops skipping macOS and the pins get stronger

- All `#[cfg(not(target_os = "macos"))]` exclusions in
  `convert_tests.rs` and `convert_import_tests.rs` that existed
  because conversion refused on macOS are lifted: the stub suite
  (success, argv recording, bounds, cancellation, hang, oversize,
  early-exit) now executes on the macOS CI job. The two
  `macos_*_fails_closed` pins are deleted — their scenarios are
  replaced by positive launch pins. macOS execution evidence is
  required at implementation qualification: a green run that
  skipped the macOS convert tests is not evidence.
- The shebang-less and malformed-magic pins (today `cfg(unix)`,
  passing on macOS only because the refusal gate fired first)
  must now pass by genuine `execve` ENOEXEC refusal everywhere.
  Both are strengthened with a side-effect marker: the candidate
  script's payload attempts to create a marker file; the pin
  asserts `spawn_failed` and marker absence, proving the file
  never executed as shell regardless of stdout/exit theater.
- **Withheld-EOF pin (deterministic).** Via the D3 test seam
  (parent retains a dup of the errpipe write end across the
  drive), the output-before-input stub at >64 KiB scale in both
  directions still completes and commits: the concurrent
  handshake must not gate the data plane on EOF. The terminal
  drain with no frame classifies by the stub's clean exit.
- **Retained-data-writer pin (out-of-contract consequence).**
  Via a test seam retaining a dup of the converter stdin write
  end across the drive (simulating an H2-violating fork-retained
  copy), the drive's own close cannot deliver stdin EOF: the
  conversion must return bounded `timeout` at the injected
  deadline with termination requested and nothing created —
  pinning the documented lifetime-exclusion consequence rather
  than discovering it in production.
- Handshake classifier table pin over (`LaunchWatch`
  transitions): frame-complete → launch-failed latch; EOF →
  confirmed; exit-with-frame-drained → launch-failed;
  exit-with-clean-drain (withheld EOF) → proceed-by-exit;
  partial frame at terminal → launch-failed.
- Ownership pins: launch-failure cleanup asserts the child pid
  is observed gone (`kill(pid, 0)` → ESRCH) within a bounded
  poll on the errpipe-frame paths; **reaped-unobserved-exit pin**
  — through the spawn/drive seam split, an immediate-exit stub
  is reaped by the reaper thread while its exit sits unobserved
  in the handle; the test synchronizes on the shared completion
  flag (reaper evidence), then drops/cancels the handle and
  asserts the kill-request counter is unchanged (zero further
  signal requests, deterministically, because completion is
  observed before the drop); registration-failure cleanup
  shares the launch-failure path and is covered by the same
  pid-gone assertion shape where the seam permits forcing it.
- Creation-strategy pins: the compile-time strategy selection
  is asserted per target branch (atomic-pipe / atomic-socketpair
  / non-atomic+serialized), every created fd's FD_CLOEXEC bit
  is asserted set post-creation on every branch (the observable
  post-condition; on the non-atomic branch the bit is set by
  the immediate `fcntl` under the spawn lock), and the
  sanitizer scan bound is asserted per target against the
  documented application-`sigaction` range (FreeBSD: exclusive
  bound ≥ 129 against `_SIG_MAXSIG` = 128, not merely
  `> SIGRTMAX` = 126; Linux generic: numeric ABI bound 65, not
  the runtime `SIGRTMAX()` API; Linux MIPS: 129 against
  `_NSIG` = 128; OpenBSD: 33 covering SIGTHR) and the
  unqualified branch asserts `None` (fail-closed arm present) —
  compile-time assertions on targets whose CI does not run,
  behavioral pins where it does.
- Child-signal pin (actually signals the child pre-exec): a
  test seam stops the child pre-exec (`raise(SIGSTOP)` as the
  first child step, seam-gated) and reports its pid to the
  test; with a caught SIGUSR1 handler installed in the test
  process that appends its own pid to a marker file, the test
  delivers SIGUSR1 to the stopped child (pending under its
  blocked mask) and resumes it with SIGCONT. The child must
  never run the handler (no marker entry for the child pid;
  the handler count for the test pid is unchanged by the child
  delivery): sanitized to SIG_DFL, the pending SIGUSR1 takes
  the default terminate action at unmask, the child dies by
  signal before exec, and the conversion classifies
  `pandoc_failed` with the pid observed reaped. On targets
  defining real-time signals the same delivery repeats at
  SIGRTMIN, pinning upper-range mask+sanitize coverage — the
  tier distinction the Android ILP32 exclusion turns on (LP64
  mask coverage asserted there, ILP32 excluded). A
  parent-pending signal never reaches the child (empty pending
  set at fork), so only this delivered-to-child pin exercises
  sanitization.
- Staging pin: a forked test child with fds 0/1/2 closed runs
  the preparation/staging helper and reports every prepared fd
  >= 3 (closed-stdio hosts must not resurrect collision cases).
- Overlapping-launch smoke: concurrent conversions against
  distinct stubs complete without cross-handshake interference.
  On the non-atomic branch this pin exercises the internal
  spawn serialization (the configuration that actually supports
  overlapping library conversions there); atomic branches
  exercise genuinely concurrent creation windows.
- `glibc_version_posture` is deleted with the probe. The
  missing-interpreter, non-executable, explicit-path, and
  resolution pins carry over unchanged (errpipe ENOENT/EACCES
  land in the same categories).
- `live_pandoc_convert.rs`: file-level and per-test
  `not(macos)` gates lifted; the suite stays `#[ignore]`-opt-in.
  macOS live evidence is recorded at release qualification where
  a real pandoc is available — never claimed beyond the tested
  build.
- Windows pins unchanged (drive and launch untouched); the
  Windows CI job continues to exercise the stub suite through
  the platform branch.
- New Unix pins: poisoned `GIT_*` variables never reach the
  converter's environment (D6); caller cancellation requests
  termination at drop with the direct child's exit observable
  within a bounded poll and zero effects (existing pin, now
  through the D4 drop guard on Unix); converted import on macOS
  commits stub stdout at the derived destination (import-level
  inversion of the deleted fail-closed pin).

## Risks / Trade-offs

- [Risk] Fork from a multithreaded tokio runtime corrupts child-side state (malloc/runtime locks held by sibling threads) → Mitigation: D2 discipline — child touches only precomputed pointers/fds with async-signal-safe calls; no allocation or locking between fork and exec. This is the standard fork+exec pattern (std fallback, posix_spawn implementations); residual risk is confined to `fork`'s own glibc atfork handling, which runs before our code in both parent and child.
- [Risk] PID reuse: a signal issued after reap reaches a recycled pid → Mitigation: D4 single-owner construction removes the library-internal race; the remaining exposure is an H1-violating host reaper, which is published as an unsupported embedding configuration with its consequence stated (D4/H1) — detection via ECHILD is reported honestly as post-hoc, not as a guarantee.
- [Risk] Non-atomic fd creation leaks an endpoint into a concurrently launched host process → Mitigation: D2 compile-time per-target branches — atomic `pipe2` (Linux/Android) or atomic `socketpair(SOCK_CLOEXEC)` (BSDs whose pinned libc exposes it); macOS and remaining Unix take the documented non-atomic branch (`pipe` + immediate `fcntl`) under an internal spawn lock serializing library conversions plus the unconditional published H2 contract covering all launches outside that lock, with its consequence stated. Atomic `open(O_CLOEXEC)` for `/dev/null` and `F_DUPFD_CLOEXEC` for dups/staging apply on every branch.
- [Risk] Withheld errpipe EOF stalls a healthy conversion → Mitigation: D3 concurrent handshake — the drive never waits on EOF; terminal-drain classification handles delayed EOF by exit status, and the withheld-EOF pin proves completion. A retained writer can no longer suppress stdin EOF *to the converter* either, because that endpoint class is covered by D2 atomicity/H2 rather than by the handshake.
- [Risk] Inherited caught-signal handler executes in the child before exec → Mitigation: D2 signal protocol — all signals blocked from pre-fork through the child sequence, dispositions sanitized (caught→SIG_DFL, ignored preserved, fail-closed on error) before the mask restore, pending set empty at fork by POSIX semantics. No application handler can run pre-exec by construction under H1–H3; the only residual is a default action from a signal arriving at the child (directly or via its inherited process group) in the final restore→execve span.
- [Risk] Host `pthread_atfork` handlers run before library child code and can alter mask/dispositions/descriptors, stall the parent, or reenter spawn → Mitigation: published compatibility contract H3 (D4) — handlers preserve mask/dispositions/descriptors, child handlers are fork-safe and signal-neutral, no conversion reentry, parent handlers return promptly. Incompatible callbacks void the pre-exec guarantees and are an unsupported embedding configuration, stated publicly rather than detected at runtime.
- [Risk] fd leaks on setup-error paths → Mitigation: single RAII guard owns all prepared fds until the fork point, then each branch closes its copies exactly once (D2/D4); ownership is one-to-one after wrapping in `File`.
- [Risk] Reaper thread outlives its child in unkillable (D-state) cases → Mitigation: same orphan class as today's unverified-cleanup path — the thread holds only a pid integer, reaps on death whenever it occurs, and the primary category is never masked by it.
- [Risk] Valid-executable replacement of the resolved path executes the replacement → Mitigation: accepted and documented (Non-Goals): the resolved PATH entry is trusted host software; the guarantee covers unlaunchable replacements. No supported-platform primitive (macOS lacks `fexecve`) binds identity further.
- [Risk] macOS hosted evidence depends on the chronic macOS runner starvation noted in prior cycles → Mitigation: first-red preservation and the sanctioned acquisition-death rerun posture carry over unchanged; a green run that never executed the macOS convert tests is not qualification evidence.
- [Risk] Exotic or unqualified Unix targets (`libc` surface differences: `waitpid` macros, `AsyncFd` support, `pipe2` absence, signal-number spaces) → Mitigation: only POSIX-baseline calls are used (`pipe`/`pipe2`/`socketpair`, `fcntl`, `fork`, `dup2`, `execve`, `waitpid`, `kill`, `poll`, `sigaction`, `pthread_sigmask`); launch support is the named qualified set in D2 (which includes the CI matrix Linux/macOS/Windows plus Android-LP64/FreeBSD/NetBSD/OpenBSD/MIPS-Linux by construction), and every other Unix target fails closed `spawn_failed` before fork rather than launching without a source-backed sanitizer bound — qualified support is claimed only where the bound table exists.

## Migration Plan

No API, config, or dependency migration: consumers pick up
support restoration by upgrading. Behavior delta is confined to
previously-refusing platforms (macOS, glibc < 2.24 Linux), where
`convert: true` now converts instead of returning `spawn_failed`;
the release audit records this under 0.5.3 alongside the arc's
other parity restorations. Two public host contracts (H1
exclusive reaping, H2 launch coordination on fallback platforms)
are documented in crate rustdoc with this change; they restate
assumptions normal tokio hosts already satisfy. Rollback before
release is a plain revert of the change (the refusal machinery
returns with it); after release, corrections land as new commits
per project policy, never history rewrites.

## Open Questions

None blocking. The atomic-creation strategy with its verified
fallback and the two published host contracts (D4) replace the
earlier non-atomic pipe plan per Tier-1 proposal review;
converter-only scope (Non-Goals) remains the one
operator-vetoable choice recorded for pre-review.
