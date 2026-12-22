//! Shared syscall ABI constants between the kernel's dispatch table
//! (`kernel/src/syscall.rs`) and every userland program that calls `svc`
//! (currently just `shell/`). Before this crate existed, these numbers
//! and sentinel values were hand-duplicated in both places, kept in sync
//! only by convention - a real, growing risk once syscalls
//! reached double digits and nothing about the calling convention itself
//! would catch the two sides drifting silently apart. See
//! `docs/processes.md`'s "known rough edges" for the history this
//! replaces.
//!
//! `#![no_std]`, no logic, just constants - safe to depend on from either
//! target this project builds for (`aarch64-unknown-uefi` for the
//! kernel, `aarch64-unknown-none` for userland programs), since nothing
//! here is target-specific and every value is a plain integer inlined at
//! the use site, not a pointer/reference needing relocation - so this
//! carries none of the "no comparing a slice/string against a literal"
//! risk documented for userland programs elsewhere in this project (see
//! `docs/processes.md`).
//!
//! Calling convention: syscall number in `x8`, up to 4 arguments in
//! `x0`-`x3`, return value in `x0`. See `docs/architecture.md`'s syscall
//! table for the full picture, including what each syscall actually does
//! and why the gap at 5 exists.

#![no_std]

/// `print` - demo/debug only, logs `arg0` through the kernel console.
pub const PRINT: u64 = 0;

/// `double` - demo only, returns `arg0 * 2`; proves a return value
/// survives the trampoline intact.
pub const DOUBLE: u64 = 1;

/// `report` - demo only, `tasks.rs`'s original two-task milestone's proof
/// of per-task syscall state. `arg0` is a task ID.
pub const REPORT: u64 = 2;

/// Non-blocking: returns a byte, or [`NO_CHAR`] if none is waiting, or
/// if the caller does not own the keyboard (only the owner's reads consume
/// keystrokes; a non-owner's poll takes nothing, see [`FG`]).
pub const TRY_READ_CHAR: u64 = 3;

/// Single-byte console write. `arg0` is the byte to write. A bare `\n`
/// goes out as `\r\n`, as on [`CON_WRITE`]; nothing else is translated.
pub const PUTC: u64 = 4;

// 5 is a deliberate gap, not an oversight - `shell_input` used to live here;
// removed when line editing moved out of the kernel and into userland (see
// row 5 of the syscall table in `docs/architecture.md`). Left unfilled rather
// than renumbering every syscall after it: a stable ABI matters more than a
// dense one.

/// Preemption tick count since boot - the first syscall added
/// specifically so a loaded program could read real kernel state, not
/// just do I/O. One tick is [`TICK_MS`].
pub const GET_TICKS: u64 = 6;

/// A [`GET_TICKS`] tick's length in milliseconds: the kernel's timer period
/// (`kernel/src/timer.rs` takes its `TICK_INTERVAL_MS` from here), so a
/// program converting ticks to time reads it rather than copying 20 (the
/// sixth review of #509).
pub const TICK_MS: u64 = 20;

// 7 through 14 are deliberate gaps now, like 5 - the eight fs_*
// syscalls (list_dir/read_file/mkdir/rmdir/touch/rm/write_file/mv)
// lived here until the filesystem moved out of the kernel entirely
// (driver isolation part 2). Their exact contracts survive unchanged
// as the filesystem server's request protocol - see the `FSOP_*`
// constants further below - and their old numbers stay unfilled, same
// stable-ABI-over-dense-ABI reasoning as the gap at 5.

/// Blocking: waits until a byte is available and returns it, rather than
/// returning [`NO_CHAR`] immediately like [`TRY_READ_CHAR`]. The caller
/// simply doesn't run again until then - the kernel suspends it and
/// schedules another task in its place (see `tasks.rs`'s
/// `block_current_and_switch`), not a spin-wait on either side. Only the
/// keyboard owner receives a byte: a caller that does not own the keyboard
/// stays suspended until ownership reaches it (an [`FG`], or the revert to
/// task 0 on the owner's death).
pub const READ_CHAR: u64 = 15;

/// `(deadline_us)` -> `1` when a key is waiting for the caller, or `0` when
/// the deadline, on [`MONOTONIC_US`]'s clock, is reached first; `u64::MAX`
/// waits for good, and a past deadline answers at once. (`u64::MAX` is the
/// answer of a kernel without this call, so a caller can tell.) The key is
/// NOT taken: it stays in the kernel's queue for the next [`READ_CHAR`] or
/// [`TRY_READ_CHAR`], so a program that waits and exits without reading leaves
/// it for the next owner. For C's `poll`. Blocking, like [`READ_CHAR`]: the
/// caller is suspended, not spinning, and a blocked task is looked at once a
/// tick (the timer's `TICK_INTERVAL_MS`), so the wait ends at the first look
/// at or after the deadline: to a tick's precision, later when a tick is
/// delayed or another task is busy (settled by Hans 2026-10-08, against a
/// userland spin for the last stretch that would have burned the core). The
/// keyboard owner rule is [`READ_CHAR`]'s: a caller that does not own the
/// keyboard is answered `0` at the deadline.
pub const KEY_WAIT_UNTIL: u64 = 71;

/// `(deadline_us)` -> `0` once the deadline, on [`MONOTONIC_US`]'s clock, is
/// reached; `u64::MAX` sleeps for good (a kill, Ctrl+C or Ctrl+\ in the
/// foreground, still ends the task). Blocking, not spinning, and to a tick's
/// precision, as [`KEY_WAIT_UNTIL`]. For C's `poll` with nothing it can wait
/// on: `poll(NULL, 0, ms)` as a sleep, and a `poll(..., -1)` with nothing
/// waitable, which POSIX has block (its first form spun on the clock, or
/// refused -1; the fourth high review of #240).
pub const SLEEP_UNTIL: u64 = 72;

/// `(call, reply ptr, len)` -> `0`, [`REPLY_STALE`], or [`FS_ERROR`] for a
/// bad buffer. **How a server answers a [`MSG_CALL`]** (since 2026-10-09):
/// `call` is the handle [`SENDER_CALL`] gave for the request, and the reply
/// is delivered only while the caller is still blocked in that same call.
/// Otherwise it goes nowhere and [`REPLY_STALE`] is returned: the call was
/// cut short (the boot shell's Ctrl+C or Ctrl+\), or its caller died, perhaps
/// with its slot already refilled by a task calling this server. A
/// [`MSG_SEND`] to a caller is never taken as the reply. For the
/// supervisor's ping, [`SENDER_CALL`] gives [`KERNEL_SENDER`], and the reply
/// is the ack. Needs no send right: a server answers whoever called it.
pub const MSG_REPLY: u64 = 73;

/// `()` -> the call handle of the message this task last received, for
/// [`MSG_REPLY`] and [`SAFECOPY`]; [`KERNEL_SENDER`] for the supervisor's
/// ping; [`GET_ID_ERR`] when that message was a plain [`MSG_SEND`] (nothing
/// to answer) or nothing has been received. Captured at send time, with
/// [`SENDER_ID`]'s credential, and stable while the request is handled (the
/// reply to a call the server makes itself never replaces it: replies are
/// delivered into the call, never received; only another receive does, so
/// read it on receipt), so a server that answers later (a parked request) keeps it
/// and replies with it then. A handle is `(call number <<
/// `[`TASK_ID_SLOT_BITS`]`) | slot`, the call number unique within a boot.
pub const SENDER_CALL: u64 = 74;

/// `(op, slot)` -> what the kernel knows of the cores (multi-core step 4(d)),
/// for a program that must see where it runs (`coreprobe`, `make test-smp`)
/// and for `ps` and `/proc`: [`CORE_INFO_THIS`] the index of the core
/// running the caller (the MADT's), [`CORE_INFO_BUSY`] a bitmask of the
/// cores running a spawned program at this instant, the caller's own
/// included (not the boot shell, a server or the idle loop, so two bits mean
/// two programs ran at once), [`CORE_INFO_UP`] how many cores take tasks
/// (the boot core and every secondary that came up), and
/// [`CORE_INFO_TASK_CORE`] the core that is executing task `slot` (the
/// second argument) at this instant, or [`CORE_INFO_NO_CORE`] when no core
/// is: the slot is runnable but waiting its turn, blocked, empty, out of
/// range, or the idle slot (every idle core runs it, so it has no one core).
/// [`CORE_INFO_BAD_OP`] for any other `op`. A read of the scheduler's own
/// state, under its lock; not gated. Only a task on a core has a core:
/// placement is at dispatch, not a pin, so the answer is this instant's and
/// a program moves between secondaries whenever it blocks.
pub const CORE_INFO: u64 = 75;
/// [`CORE_INFO`]: this core's index.
pub const CORE_INFO_THIS: u64 = 0;
/// [`CORE_INFO`]: the cores running a spawned program, one bit each.
pub const CORE_INFO_BUSY: u64 = 1;
/// [`CORE_INFO`]: how many cores take tasks.
pub const CORE_INFO_UP: u64 = 2;
/// [`CORE_INFO`]: the core executing the task in the second argument, or
/// [`CORE_INFO_NO_CORE`] (since 2026-10-11, for `ps` and `/proc/<n>/core`).
pub const CORE_INFO_TASK_CORE: u64 = 3;
/// [`CORE_INFO_TASK_CORE`]'s answer when no core is executing the task.
/// Below [`CORE_INFO_BAD_OP`]; a core index is small, so neither can be one.
pub const CORE_INFO_NO_CORE: u64 = u64::MAX - 1;

/// A [`CORE_INFO_TASK_CORE`] answer as a core index, or `None` for
/// [`CORE_INFO_NO_CORE`] and for [`CORE_INFO_BAD_OP`] (a kernel without the
/// op). The one spelling of the test, so `ps` and `fsd`'s `/proc/<n>/core`
/// cannot disagree on the same answer (the high review of #271).
pub const fn core_of(answer: u64) -> Option<u64> {
    if answer < CORE_INFO_NO_CORE {
        Some(answer)
    } else {
        None
    }
}
/// [`CORE_INFO`]'s answer to an op it does not know.
pub const CORE_INFO_BAD_OP: u64 = u64::MAX;

/// `(total staged length, stdout target, argv blob length)` -> **the new
/// task's slot index** on success (needed to wait on, send to, or kill what
/// was just started - the shell's pipeline flow does all three), [`SPAWN_ERROR`]
/// (bad argument), or a `SPAWN_ERR_*` code. Parses, relocates, and starts
/// the program previously fed into the kernel's staging buffer via
/// [`SPAWN_STAGE`], as a new task running *alongside* the caller - a
/// real `spawn`, not POSIX exec-replaces-current-process semantics;
/// the calling task is completely untouched. **Contract change with
/// the userland-filesystem milestone:** this used to take a path and
/// read the file itself, but the kernel no longer contains a
/// filesystem to read with - the caller reads the program (via the
/// filesystem server) and stages it chunk by chunk first. See
/// `tasks.rs`'s `spawn` for the mechanism and its real, deliberate
/// limits (a small fixed number of extra task slots). The **stdout
/// target** (arg1) is the task index the spawned program's output
/// should go to - normally [`CON_TASK`] (the console), but a shell
/// orchestrating a program-to-program pipe or an `exec … > file`
/// redirect sets it to itself so it can relay/capture the program's
/// output, or a pipeline's producer to its consumer. The program reads it
/// back via [`STDOUT_TARGET`]; a program that ignores it (outputs straight
/// to the console) is unaffected. **SPAWN grants the child the right to
/// send to its stdout target** (since 2026-10-12), under [`DELEGATE`]'s own
/// rule (the caller holds a send right to the target), in the same step, so
/// a pipeline stage never runs before it may write to its consumer. Checked
/// before anything is allocated: [`CON_TASK`] is always accepted (every task
/// reaches it, and with no console server a program's console writes fall
/// back to `PUTC`); any other target that is not a live task is refused
/// [`TASK_ERR_NO_SUCH_TASK`] (a pipeline's consumer that already exited,
/// which the shell tears down), and one the caller may not grant
/// [`MSG_ERR_DENIED`]. The
/// **argv blob length** (arg2) attaches the argument vector previously
/// staged via [`ARGS_STAGE`] (`0` = no args); the child reads it via
/// [`GET_ARGC`]/[`GET_ARG`]. The **cwd length** (arg3) attaches the working
/// directory staged via [`CWD_STAGE`] (`0` = none); the child reads it via
/// [`GET_CWD`].
///
/// **The staging has one owner at a time (since 2026-10-11).** The first
/// staging call ([`SPAWN_STAGE`], [`ARGS_STAGE`], [`CWD_STAGE`] or
/// [`ENV_STAGE`]) a task makes claims the staging for that task, and every
/// staging call and `SPAWN` from another task is refused with
/// [`SPAWN_ERR_STAGING_BUSY`] until the owner's `SPAWN` (whatever its
/// outcome) or the owner's end releases it. Before this, the buffers
/// belonged to no task, so two tasks spawning at once (a shell and `netd`'s
/// `cpu`, or two cores) interleaved their chunks and one started the other's
/// image. A `SPAWN` by a task that staged nothing is [`SPAWN_ERROR`]. **A
/// `SPAWN` with a total of `0` is how a stager gives a staging up** that it
/// cannot finish (a read that failed mid-file, a file over the bound): it is
/// refused as [`SPAWN_ERR_TOO_LARGE`], as an empty total always was, and
/// the staging is released. A stager that abandons without it holds the
/// staging until its own next `SPAWN` or its end, and every other spawner
/// is refused meanwhile. A child gets no more than its owner staged: the
/// argv and cwd lengths are capped to the `ARGS_STAGE`/`CWD_STAGE` lengths
/// the owner gave, and a total past the end of the program it staged (its
/// chunks in order from 0, see [`SPAWN_STAGE`]) is [`SPAWN_ERROR`], so the
/// previous stager's bytes never reach a new owner's child.
pub const SPAWN: u64 = 16;

/// `(exit code)` -> **does not return** on success: the calling task is
/// destroyed (slot freed for a future [`SPAWN`], EL0 mapping removed,
/// RAM given back to the runtime pool, in any order - see
/// `tasks.rs`'s `free_runtime_region`) and another runnable task is
/// switched to in its place. The one case where this *does* return to
/// the caller: [`EXIT_DENIED`], for the three tasks that are refused -
/// task 0 (the boot shell; nothing would own the keyboard, see
/// `tasks.rs`'s `INPUT_OWNER`), task 1 (idle; it never makes
/// syscalls anyway, refused for completeness), and task 2 (the
/// filesystem server, [`FSD_TASK`] - its death would strand the disk
/// for the rest of the boot). The exit code is masked to a
/// byte (`0..=255`, POSIX-style) and kept until collected by a
/// [`WAIT`]er - see [`WAIT`] for the full reaping model.
pub const EXIT: u64 = 17;

/// [`EXIT`]'s only possible return value (a successful exit never
/// returns): the calling task is one of the three that may not exit.
pub const EXIT_DENIED: u64 = u64::MAX;

/// `(task index)` -> one of the `TASK_STATE_*` values below, or
/// [`TASK_STATE_INVALID`] for an index past the scheduler's slot count -
/// which is also how a caller discovers that count without a separate
/// constant leaking into the ABI: probe indices upward until invalid
/// comes back (see the shell's `ps` builtin). Read-only observability
/// for the spawn/exit lifecycle - the first way userland can see what's
/// actually running.
pub const TASK_STATE: u64 = 18;

/// The slot has no task (never spawned, or exited).
pub const TASK_STATE_UNUSED: u64 = 0;
/// The task is runnable (running or waiting for its round-robin turn -
/// the two are indistinguishable to the caller, who is by definition
/// the one running at the moment it asks).
pub const TASK_STATE_RUNNABLE: u64 = 1;
/// The task is blocked on a wait reason (keyboard input, or another
/// task's exit - see [`WAIT`]).
pub const TASK_STATE_BLOCKED: u64 = 2;
/// The task has exited but its status hasn't been collected yet - the
/// slot is held (not spawnable) until someone [`WAIT`]s on it.
pub const TASK_STATE_ZOMBIE: u64 = 3;
/// [`TASK_STATE`]'s "no such slot" answer.
pub const TASK_STATE_INVALID: u64 = u64::MAX;

/// `(task index)` -> `0` on success, [`TASK_ERR_PROTECTED`] (the
/// permanent slots below the first spawnable one - the boot shell, idle
/// and the servers), [`TASK_ERR_SELF`] (your own slot: a task ends
/// itself with [`EXIT`], never `KILL`), or [`TASK_ERR_NO_SUCH_TASK`].
/// Destroys *another* task -
/// same teardown as a voluntary [`EXIT`] (slot freed, mapping removed,
/// RAM given back to the pool), minus the context switch: the killed
/// task isn't the one running. If the killed task held the keyboard (see
/// [`FG`]), ownership reverts as on any death of the owner. A task running
/// on another core at the time (multi-core) is ended by that core, at its
/// next entry into the kernel, which the kill brings about at once with an
/// interrupt and at the latest with that core's next tick: `0` then says
/// the task is ending, and a [`TASK_STATE`] or [`spawn`](SPAWN) in that
/// moment may still find the slot occupied. [`WAIT`] is how to know it ended.
pub const KILL: u64 = 19;

/// `(packed task identity)` -> as [`KILL`], of the task that identity
/// names and of no other: [`TASK_ERR_NO_SUCH_TASK`] when the identity's
/// slot is empty or holds another task now, whatever that task is. The
/// identity is one [`TASK_IDENTITY`] or [`SENDER_TASK`] gave. For a caller
/// that kept a task's identity and means that task: a slot outlives its
/// occupant, so "read the slot's identity, then `KILL` the slot" is two
/// calls with a reap and a spawn able to land between them, and the kill
/// then takes a stranger. Here the test and the kill are one call, under
/// the kernel lock. A task that has exited and not been waited for (a
/// zombie) still holds its identity, and this reaps it, at once and
/// without blocking, which is how `netd` collects a `cpu` run's command
/// that has ended. Since 2026-11-12, named as a follow-up by the review of
/// #437.
pub const KILL_ID: u64 = 80;

/// `(offset, buf, len, info)` -> the count of bytes of the kernel's boot log
/// copied to `buf`, from `offset` on (`docs/roadmap/roadmap-boot-log.md`,
/// step 2). The boot log is every byte the console was given, from the
/// kernel's first log line, in a ring (`kernel/src/bootlog.rs`): its first
/// 64 KB kept whole, then the latest. An **offset** is a byte's place in
/// everything written since boot, so a reader that keeps its own reads on
/// without missing or repeating a byte. A count of 0 is the end. `len` 0
/// reads nothing and is for `info`: it answers 0, or [`LOG_OVERWRITTEN`]
/// at an offset the ring no longer holds.
///
/// `info`, two `u64`s in the caller's memory, is written on every answer
/// but [`LOG_DENIED`] and [`LOG_BAD`]: the log's end (the offset the next
/// byte will get), then the offset to read on from, which after
/// [`LOG_OVERWRITTEN`] is the first byte past `offset` still held.
/// `len` is at most [`LOG_READ_MAX`].
///
/// Answered to the filesystem server alone (`CAP_LOG`), which serves it as
/// `/proc/log`, root's to read: the log holds every command line typed.
/// Bytes the ring could not record, because another writer was inside it,
/// are marked in it where they were lost (`[boot log: N bytes not
/// recorded]`), so they are not a gap in the offsets.
pub const LOG_READ: u64 = 81;

/// `()` -> the packed task identity (as [`TASK_IDENTITY`] gives it) of the
/// task the caller's last [`SPAWN`] started, or [`GET_ID_ERR`] if that
/// `SPAWN` failed or the caller has made none. Recorded by the kernel inside
/// the `SPAWN`, so it names the child even if the child has already ended
/// and its slot been given to another task. Reading `TASK_IDENTITY(slot)`
/// after the `SPAWN` could do neither: a child that faulted at once was
/// freed between the two calls, and another spawn could refill the slot,
/// so `sshd` and `netd`'s `cpu` followed, and on a client's exit killed, a
/// stranger's task (`docs/roadmap/roadmap-ssh.md`, S3, 2026-12-19).
pub const SPAWNED_ID: u64 = 82;

// The terminals beside the console (SSH step 7, docs/roadmap/roadmap-terminals.md).
// Terminal 0 is the console: the keyboard devices and the console server.
// Terminals 1 to `TERM_SESSIONS` are opened by the SSH server, one a session.
// A task's terminal is its spawner's, or the one `TERM_STAGE` named for the
// `SPAWN` that started it, and it never changes. `READ_CHAR`,
// `TRY_READ_CHAR`, `KEY_WAIT_UNTIL`, `KBD_MODE` and `CON_INFO` act on the
// caller's terminal; output reaches a session's terminal by `TERM_WRITE`
// and `PUTC`, the console's by the console server as before.

/// How many terminals beside the console there can be at once: the SSH
/// server's sessions.
pub const TERM_SESSIONS: u64 = 2;

/// `()` -> the caller's terminal: `0` for the console, `1` to
/// [`TERM_SESSIONS`] for a session's. Fixed for the task's life, so a
/// program may ask once.
pub const TERMINAL: u64 = 83;

/// `(rows, cols)` -> a new terminal's number, or [`TERM_ERR`] (the caller
/// does not hold the terminal capability, the SSH server's alone) or
/// [`TERM_ERR_NONE_FREE`]. The caller is its opener: the only task that may
/// feed it, read it, resize it, close it, or stage a spawn onto it. Its
/// opener's end closes it.
pub const TERM_OPEN: u64 = 84;

/// `(term, buf, len)` -> how many of the `len` bytes at `buf` the terminal
/// took, as typed keys, or [`TERM_ERR`] when the caller is not its opener
/// or `buf` is not in the caller's own memory. Each byte is judged as a
/// console key is, as it is taken: Ctrl+C and Ctrl+\ end or detach the
/// terminal's keyboard owner as they do on the console. Fewer than `len`
/// means the terminal's key queue is full: the rest is the caller's to keep
/// and offer again.
pub const TERM_INPUT: u64 = 85;

/// `(term, buf, len)` -> how many bytes of the terminal's output were
/// copied to `buf` and taken (`0` for none waiting), or [`TERM_ERR`]. Never
/// blocks. The bytes are as the programs wrote them: a bare `\n` is not
/// turned into `\r\n` here.
pub const TERM_READ: u64 = 86;

/// `(term, rows, cols)` -> `0`, or [`TERM_ERR`]: the size `CON_INFO`
/// answers on that terminal from now on.
pub const TERM_RESIZE: u64 = 87;

/// `(term)` -> `0`, or [`TERM_ERR`]. Closes the terminal and kills every
/// task on it, as a hangup does on Unix.
pub const TERM_CLOSE: u64 = 88;

/// `(term)` -> `0`, a [`SPAWN_ERR_STAGING_BUSY`] or [`SPAWN_ERROR`] from
/// the spawn staging, or [`TERM_ERR`] when the caller is not the terminal's
/// opener or a task already runs on it. Part of the spawn staging, as
/// [`CWD_STAGE`] is: the next `SPAWN` starts its program on that terminal,
/// as the terminal's root, the task its keyboard falls back to, whose end
/// hangs the terminal up.
pub const TERM_STAGE: u64 = 89;

/// `(buf, len)` -> how many of the `len` bytes at `buf` went into the
/// caller's terminal's output, or [`TERM_ERR_CONSOLE`] on the console,
/// whose output goes through the console server, or [`TERM_ERR`] when
/// `buf` is not in the caller's own memory. With no room it blocks until
/// there is some and answers `0`, to be called again: a reader that has
/// stopped reading stops the writer, as a pty does.
pub const TERM_WRITE: u64 = 90;

/// The terminal calls' refusal: see each.
pub const TERM_ERR: u64 = u64::MAX;
/// [`TERM_WRITE`] on the console.
pub const TERM_ERR_CONSOLE: u64 = u64::MAX - 1;
/// [`TERM_OPEN`] with every session's terminal open.
pub const TERM_ERR_NONE_FREE: u64 = u64::MAX - 2;

/// The most [`LOG_READ`] copies a call: one `SAFECOPY` piece, what `fsd`
/// hands its client at a time.
pub const LOG_READ_MAX: u64 = SAFECOPY_MAX;

/// [`LOG_READ`]'s answer when the bytes at `offset` have been overwritten:
/// `info[1]` is the first offset past it still held.
pub const LOG_OVERWRITTEN: u64 = u64::MAX;

/// [`LOG_READ`]'s answer to a caller that is not the filesystem server.
pub const LOG_DENIED: u64 = u64::MAX - 1;

/// [`LOG_READ`]'s answer when `buf` or `info` is not in the caller's own
/// memory, or `len` is past [`LOG_READ_MAX`].
pub const LOG_BAD: u64 = u64::MAX - 2;

/// [`LOG_READ`]'s answer when a writer is inside the ring: a console lock
/// taken over, or a fault printing on another core. Read again.
pub const LOG_BUSY: u64 = u64::MAX - 3;

/// `(task index, foreground)` -> `0` on success, [`TASK_ERR_PROTECTED`]
/// (idle or a server can't be foregrounded, OR the caller does not
/// currently own the keyboard - only the owner may hand it off, so the
/// ownership chain always names the caller), or [`TASK_ERR_NO_SUCH_TASK`].
/// `foreground` (arg1) is `1` when the caller will `WAIT` on the task as a
/// foreground COMMAND and `0` for a bare `fg` handing over a SESSION; it
/// selects what Ctrl+C does (see below). Hands keyboard
/// ownership to the given task - the caller's own next blocking read
/// then waits, unwoken, until the foregrounded task exits or is killed:
/// on the owner's death ownership reverts to the task that held the
/// keyboard when `FG` handed it over, if it is still that occupant and
/// alive, else to task 0 (so a nested shell gets the keyboard back from
/// each command it runs). Foregrounding a task that is already in that
/// chain of previous owners hands the keyboard BACK down the chain to it,
/// forgetting the tasks above; foregrounding any other task stacks on.
/// **Ctrl+C (`0x03`) is the escape hatch**: typed while a task other
/// than the boot shell owns the keyboard, the kernel intercepts it and
/// swallows the byte. If the owner was foregrounded as a COMMAND
/// (`foreground` = 1) it is terminated (the [`KILL`] teardown, at the
/// next tick), whose death reverts ownership as above. If it was handed
/// over as a SESSION (`foreground` = 0) it is DETACHED instead: ownership
/// reverts to whoever handed it over and the session survives, to be
/// resumed with another `fg`. It is a terminate or a detach, not a
/// signal: nothing is delivered for the task to catch. A task in
/// [`KBD_RAW`] mode receives Ctrl+C as a byte instead; **Ctrl+\
/// (`0x1c`)** does all of the above in every mode. Index 0 is
/// allowed as an explicit "give it back".
pub const FG: u64 = 20;

/// `(task index)` -> the task's exit status (`0..=255` - [`EXIT`] masks
/// its argument to a byte, POSIX-style, so a status can never collide
/// with this ABI's error band), [`TASK_KILLED_STATUS`] if the waited
/// task was killed out from under the waiter, [`WAIT_INTERRUPTED`] if
/// the user typed Ctrl+C during the wait (the target keeps running),
/// [`TASK_ERR_PROTECTED`] (waiting on a permanent slot is a guaranteed
/// deadlock: it never dies), [`TASK_ERR_SELF`] (so is waiting on
/// yourself), or [`TASK_ERR_NO_SUCH_TASK`]. Blocks until the
/// target dies if it's still alive; returns immediately with the status
/// if it's already a zombie. **Collecting the status is what reaps**:
/// the zombie's slot only becomes spawnable again once waited (or the
/// task is `kill`ed, which reaps immediately - the killer already knows
/// the outcome).
pub const WAIT: u64 = 21;

/// `(replace)` -> `0` (a USB storage device was found and installed
/// as the kernel's block device), [`MOUNT_ALREADY`] (a device is
/// already installed and `replace` was `0`; nothing changed),
/// [`MOUNT_NO_DEVICE`], or [`BLOCK_ERR_DENIED`] for any caller but the
/// filesystem server ([`FSD_TASK`], the `CAP_BLOCK` holder, as for the
/// `BLOCK_*` calls). Rescans the USB (xHCI) ports for storage
/// devices that attached after boot - on Parallels, a passed-through
/// stick appears a few seconds *after* the kernel's boot-time scan
/// (confirmed by the enumeration diagnostics). **The device half
/// only** since the filesystem moved to userland: actually mounting
/// what the device holds is the server's [`FSOP_MOUNT`] request, which
/// calls this itself when its own mount finds nothing. `replace != 0`
/// allows swapping out an installed device, which the server passes
/// only when no disk filesystem is mounted, or a live filesystem's
/// cached geometry would suddenly describe a different disk; it is the
/// one task that knows, which is why it is the only caller (since
/// 2026-10-19: until then any task could swap the disk).
pub const MOUNT: u64 = 22;

/// `(dest task, buf ptr, len)` -> `0`, [`TASK_ERR_NO_SUCH_TASK`],
/// [`MSG_ERR_TOO_BIG`] (over [`MSG_MAX_LEN`]), or [`MSG_ERR_FULL`].
/// Delivers the message to `dest` - straight into a matching blocked
/// receiver's buffer (direct delivery), or into its bounded mailbox.
/// No shared memory, no blocking sends. Send-to-self is allowed (it's
/// just a queue). A task's queued mail dies with it (cleared on
/// exit/kill); senders are never notified. **A zero-length message is
/// legal** (the pointer must still be non-null): it's the
/// end-of-stream marker in the shell's pipeline convention - a
/// pipeline child (`left | program`) receives its input as a stream of
/// 1-to-[`MSG_MAX_LEN`]-byte data messages followed by one empty
/// message meaning "no more input; finish and exit". `dest` is a slot.
/// **A send is never a reply** (since 2026-10-09): the send-mask governs
/// it even when `dest` is blocked calling the sender, a task in a call
/// takes nothing but the [`MSG_REPLY`] naming that call (the send waits
/// in its mailbox for a later [`MSG_RECV`]), and the supervisor's ack is
/// [`MSG_REPLY`] to [`KERNEL_SENDER`]. Until then such a send was let
/// through as the reply, a late one completed the caller's next call, and
/// `dest` could be a packed task identity, the way parked replies were
/// addressed.
pub const MSG_SEND: u64 = 23;

/// `(buf ptr, len)` -> `(sender << 32) | copied_len`, or
/// [`RECV_INTERRUPTED`] on Ctrl+C. **Blocks** until a message arrives,
/// with the same scheduler-level suspension as [`READ_CHAR`]/[`WAIT`];
/// the oldest queued message is copied into the buffer (truncated to
/// the buffer length if needed).
pub const MSG_RECV: u64 = 24;

/// [`MSG_RECV`]'s non-blocking sibling: same contract, but returns
/// [`NO_MSG`] immediately when the mailbox is empty - the same pairing
/// as [`TRY_READ_CHAR`]/[`READ_CHAR`].
pub const MSG_TRY_RECV: u64 = 25;

/// `(dest task, req ptr, req len, reply ptr)` -> the packed
/// `(sender << 32) | copied_len` of the reply (sender is always
/// `dest`), [`RECV_INTERRUPTED`] on Ctrl+C, [`TASK_ERR_NO_SUCH_TASK`],
/// [`TASK_ERR_SELF`] (calling yourself is a guaranteed deadlock), or a
/// `MSG_ERR_*` code if the send half fails. The synchronous
/// request/response primitive (MINIX's `sendrec` shape): sends the
/// request to `dest`, then blocks until `dest`'s [`MSG_REPLY`] to this
/// very call arrives - any sent message, from another task or from
/// `dest` itself, stays queued for a later [`MSG_RECV`] rather than
/// being mistaken for the reply.
/// The reply buffer is a fixed [`MSG_MAX_LEN`] bytes - all 768 of
/// them (implied, not passed - the 4-argument syscall ABI is exactly
/// full), so a caller must always supply a full-size buffer. With direct
/// delivery on both hops (see `tasks.rs::send_message`), a call to a
/// server blocked in [`MSG_RECV`] round-trips without waiting for a
/// tick on either side. The reply is the server's [`MSG_REPLY`] to the
/// call [`SENDER_CALL`] named for it, so only an answer to THIS call
/// completes it: after an interrupted call (the boot shell's Ctrl+C or
/// Ctrl+\, [`RECV_INTERRUPTED`]) the server's late answer goes nowhere
/// rather than to the caller's next call (since 2026-10-09).
pub const MSG_CALL: u64 = 29;

/// `()` -> the block device's capacity in sectors, or
/// [`BLOCK_ERR_NO_DEVICE`]/[`BLOCK_ERR_DENIED`]. Raw block-device
/// introspection for the filesystem server - see the note on
/// [`BLOCK_READ`] for who may call this (only [`FSD_TASK`]).
pub const BLOCK_INFO: u64 = 26;

/// `()` -> the start LBA of the partition the system booted from, on the
/// installed block device, or `0` when that is unknown: the firmware named
/// no partition, or the device installed is not the disk it is on (a
/// fallback, or a stick taken by `MOUNT`'s rescan), or the device's table
/// no longer holds the partition the firmware named: the kernel matches the
/// table as it stands at each call (since 2026-10-30), so a table rewritten
/// since the boot is answered as rewritten. `0` is never a partition start, sector
/// 0 holding the table. [`BLOCK_ERR_IO`] when a read of the table failed,
/// [`BLOCK_ERR_NO_DEVICE`] with no device,
/// [`BLOCK_ERR_DENIED`] for any caller but [`FSD_TASK`], as [`BLOCK_INFO`].
/// For `fsd` to mount as `/` the partition beside the ESP rather than the
/// ESP (one-disk step 4, docs/roadmap/roadmap-one-disk.md).
pub const BLOCK_BOOT_START: u64 = 77;

/// `(lba, buf ptr)` -> `0` on success, or a `BLOCK_ERR_*` code. Reads
/// exactly one [`BLOCK_SECTOR_SIZE`]-byte sector into `buf` (the length
/// is implied, not passed). **Gated to [`FSD_TASK`]**: any other caller
/// gets [`BLOCK_ERR_DENIED`] - the filesystem server is the only task
/// allowed to touch the disk, the actual "supervised" part of moving
/// the filesystem out of the kernel.
pub const BLOCK_READ: u64 = 27;

/// `(lba, buf ptr)` -> `0` on success, or a `BLOCK_ERR_*` code. Writes
/// exactly one [`BLOCK_SECTOR_SIZE`]-byte sector from `buf`. Same
/// [`FSD_TASK`]-only gate as [`BLOCK_READ`]. A sector the device never
/// writes answers [`BLOCK_ERR_PROTECTED`], and nothing is sent to it.
pub const BLOCK_WRITE: u64 = 28;

/// `(first lba, sector count)` -> `0` when the device would take a write
/// to each of those sectors, [`BLOCK_ERR_PROTECTED`] when it would decline
/// one (an SD card's firmware partition and the tables that find it, or
/// any sector of a card whose write-protect switch is set, the only such
/// cases today), [`BLOCK_ERR_NO_DEVICE`] with no
/// device, [`BLOCK_ERR_DENIED`] for any caller but [`FSD_TASK`]. Answered
/// by the rule [`BLOCK_WRITE`] refuses by, and nothing is read or written.
/// For `fsd` to ask of a partition as it mounts it, so the mount is
/// read-only from its first line and no change is begun there (since
/// 2026-11-11; until then the first word of it was a program's "device I/O
/// error"). The switch is answered as it reads at the call; a switch moved
/// after a mount is met by [`BLOCK_WRITE`], which reads it at each write.
pub const BLOCK_PROTECTED: u64 = 79;

/// The fixed sector size the `BLOCK_*` syscalls transfer, in bytes.
/// Matches the kernel's own `block::BlockDevice` (a hardcoded
/// `[u8; 512]` on both backends) and FAT32's `SECTOR_SIZE`.
pub const BLOCK_SECTOR_SIZE: u64 = 512;

/// The fixed task slot the filesystem server (`fsd/`) runs in - loaded
/// at boot alongside the shell, protected from `kill`/`exit` like
/// tasks 0/1. Clients hardcode this as the destination for filesystem
/// requests (see the `FSOP_*` protocol below); the `BLOCK_*` syscalls
/// accept only this task.
pub const FSD_TASK: u64 = 2;

/// The fixed task slot the console server (`cond/`) runs in - loaded at
/// boot alongside the shell and the filesystem server, protected from
/// `kill`/`exit`/`wait` like tasks 0/1/2. The second component moved out
/// of the EL1 kernel: it owns the steady-state console (userland text
/// output flows to it over IPC), while the kernel keeps only a minimal
/// emergency console for boot/fault reporting. Clients hardcode this as
/// the destination for console-output requests.
pub const CON_TASK: u64 = 3;

/// The fixed task slot the network server (`netd/`) runs in - loaded at
/// boot alongside the shell, filesystem, and console servers, protected
/// from `kill`/`exit`/`wait` like tasks 0-3. It owns the network protocol
/// stack (ARP/IPv4/ICMP/...) in userland; the kernel keeps only the
/// DMA-owning virtio-net driver, reached by this task alone through the
/// gated [`NET_SEND`]/[`NET_RECV`] syscalls (the `BLOCK_*` -> [`FSD_TASK`]
/// pattern). Inserting it here shifted the spawnable slots up to 5-6.
pub const NET_TASK: u64 = 4;

/// The **account server**'s task slot: the fifth boot-loaded, supervised,
/// protected server. It owns `/etc/passwd` and `/etc/shadow` *as a policy
/// matter* - not exclusively (the files still live on `fsd`'s disk), but it is
/// the only component that will write a password on behalf of a caller who
/// could not write `/etc/shadow` themselves.
///
/// It exists because `/etc/shadow` is mode 0600 root: with the secrets out of
/// the world-readable file, a normal user changing their *own* password needs
/// something privileged to do it for them. A kernel setuid bit was the
/// alternative and does not fit here - the kernel does not read files, so "this
/// binary is setuid" would be asserted by the user-controlled shell that loads
/// it, which the capability model exists to distrust. A server can instead ask
/// the kernel *who is calling* ([`GET_ID`] on the message sender), which is
/// unforgeable, and decide for itself.
pub const ACCT_TASK: u64 = 5;

/// The **SSH server**'s task slot: the sixth boot-loaded, supervised,
/// protected server (step 5 of `docs/roadmap/roadmap-ssh.md`, D2). A board
/// is reached over the network because nobody is at it, so `sshd` must be
/// there after every boot and come back after a fault, which an ordinary
/// program started by hand is not. It listens only once it has a usable
/// host key; [`SSHOP_HOSTKEY`] tells it one has been made.
pub const SSHD_TASK: u64 = 6;

/// `(offset, chunk ptr, chunk len)` -> `0` on success or
/// [`SPAWN_ERROR`]. Copies one chunk of a program image into the
/// kernel's fixed spawn staging buffer ([`SPAWN_STAGING_SIZE`]) at `offset` - the feed
/// half of the two-step spawn (see [`SPAWN`]'s contract-change note).
/// Chunks are bounded by the same 512-byte per-syscall buffer cap as
/// everything else; offsets past the staging buffer are refused, and so,
/// since 2026-10-16, is a chunk that starts neither at 0 nor where the
/// caller's last one ended, without claiming the staging: the staged
/// program is a prefix its owner wrote whole, never a previous stager's
/// bytes with a chunk on top. A chunk at 0 starts the spawn over: the argv,
/// cwd and env staged before it are dropped, so stage the program first.
/// The first
/// staging call claims the staging for the caller; another task's call is
/// [`SPAWN_ERR_STAGING_BUSY`] until the owner spawns or ends (see
/// [`SPAWN`]).
pub const SPAWN_STAGE: u64 = 30;

/// `(grantee task, buf ptr, buf len, dir)` -> `0` on success, or
/// [`GRANT_ERR`]. Records, in the caller's own single per-task grant
/// slot, that task `grantee` may bulk-copy the `buf len`-byte buffer at
/// `buf ptr` - which must lie inside the caller's own EL0 region - in
/// direction `dir` (a mask of [`GRANT_READ`]/[`GRANT_WRITE`], from the
/// *granter's* point of view: `GRANT_READ` lets the grantee read *from*
/// this buffer, `GRANT_WRITE` lets it write *into* it). The first half
/// of the enforced capability-based bulk-transfer primitive that lifts
/// the [`FS_DATA_MAX`] per-op cap: the grant names an exact buffer, and
/// the kernel enforces the grantee can touch only those bytes, and only
/// while the granter is blocked in the [`MSG_CALL`] to it that the copy
/// names (see [`SAFECOPY`]). Each task has exactly one grant slot; a new grant
/// overwrites the old, and a task's grant is cleared when it dies.
/// `buf len` is capped at [`GRANT_MAX`]; each [`SAFECOPY`] into or out of
/// it moves at most [`SAFECOPY_MAX`], at an offset within it.
pub const GRANT: u64 = 31;

/// The largest buffer a single [`GRANT`] may name, in bytes. Larger than
/// [`SAFECOPY_MAX`] since 2026-10-17, when it was the same: a server fills
/// a large grant a `SAFECOPY` at a time, each at its own offset, so one
/// request can move more than one copy's worth and the server does its work
/// for it once (fsd resolves an `NP_READ`'s path once, `ninep_abi::NP_READ_MAX`,
/// which equals this). The bound is the caller's own region either way,
/// which [`GRANT`] checks for the whole buffer and every `SAFECOPY` checks
/// again for its piece.
pub const GRANT_MAX: u64 = 64 * 1024;

/// `(call, client offset, local buf ptr, len, dir)` -> `len` on
/// success, or [`SAFECOPY_ERR`]. Issued by a *server* to copy `len`
/// bytes between a client's granted buffer (at `client offset` within
/// it) and the server's own `local buf ptr`, in direction `dir`
/// ([`GRANT_READ`] = server reads client -> local; [`GRANT_WRITE`] =
/// server writes local -> client). Authorized only when **all** hold:
/// the client's grant is set with `grantee == caller` and a `dir` that
/// permits this direction; the client is *currently* blocked in the
/// [`MSG_CALL`] to the caller that `call` names ([`SENDER_CALL`]'s handle,
/// since 2026-10-09; it was the client's slot): a stale grant is inert
/// once the call returns, and a copy for a call the client left cannot
/// reach the grant it set for its next one;
/// `client offset + len` stays within the granted buffer; and
/// `local buf ptr`/`len` lies inside the caller's own region. `len` is
/// capped at [`SAFECOPY_MAX`]. Note: takes five arguments - the arm
/// reads `frame`-saved registers, same as the multi-arg `fs_*` syscalls
/// once did. Unlike the `BLOCK_*` syscalls this is *not* gated to one
/// task: the grant plus the active call is the whole capability, so any
/// task acting as a server can use it.
pub const SAFECOPY: u64 = 32;

/// The most a single [`SAFECOPY`] moves, in bytes (and until 2026-10-17
/// the largest buffer a [`GRANT`] could name too, now [`GRANT_MAX`]). This
/// is the per-operation bulk-transfer chunk size; callers wanting more
/// loop, streaming one chunk at a time (the shell's `cat` does exactly
/// this), or grant a larger buffer that the server fills a chunk at a time. A 4x lift over the old [`FS_DATA_MAX`], chosen
/// when a task's stack was 8KB so that a chunk sat comfortably inside
/// both a client's and the filesystem server's stack alongside their
/// other buffers. The stack has grown several times since (the loader's
/// `STACK_PAGES`, reported by [`HEAP_INFO`]; a guard page below it
/// faults an overflow cleanly) and every program has a raw heap area as
/// well, so the headroom is larger than the value was sized for; a lift
/// is a tuning question, not a safety one. The genuine ceiling on a
/// *single* transfer stays userland-memory-bound regardless; this
/// primitive lifts the per-op cap and lets streaming callers move
/// arbitrarily much in total.
pub const SAFECOPY_MAX: u64 = 2048;

/// [`GRANT`]/[`SAFECOPY`] direction bit: the grantee may **read** from
/// the granted buffer (the granter is providing data - e.g. a bulk
/// file write, where the server reads the client's data out).
pub const GRANT_READ: u64 = 1;
/// [`GRANT`]/[`SAFECOPY`] direction bit: the grantee may **write** into
/// the granted buffer (the granter is receiving data - e.g. a bulk file
/// read, where the server writes the file's bytes into the client's
/// buffer).
pub const GRANT_WRITE: u64 = 2;

/// `(buf ptr, len)` -> `0` on success, or a reserved-band error. The
/// console server's byte-stream backend primitive: writes `len` bytes
/// from `buf` (in the server's own region) straight to the kernel's
/// console. **Gated to [`CON_TASK`]** alone, exactly like the `BLOCK_*`
/// syscalls are gated to [`FSD_TASK`] - ordinary tasks reach the console
/// only through the server (an `ninep_abi::NP_WRITE_FILE` message), while the
/// kernel's own `console::putc`/`println!` stay the emergency/boot path.
/// A bare `\n` goes out as `\r\n` (a terminal's ONLCR, since 2026-11-05),
/// and one that follows a `\r`, in this write or an earlier one, as it is;
/// nothing else is translated (the kernel's `console::write_bytes`, the
/// same path as [`PUTC`]).
/// `len` is bounded by the same per-buffer cap as the sector/staging
/// buffers.
pub const CON_WRITE: u64 = 33;

/// `(field)` -> the requested geometry value, or `0`. Lets the console
/// server discover which backend it has and how big the screen is at
/// startup, and any program read the screen size. **Open to every task**
/// since 2026-10-07 (it was gated to [`CON_TASK`]): three numbers fixed at
/// boot, which grant nothing. Fields: [`CON_INFO_KIND`]
/// ([`CON_KIND_BYTESTREAM`] or [`CON_KIND_FRAMEBUFFER`]),
/// [`CON_INFO_COLS`], [`CON_INFO_ROWS`] (the framebuffer's character-cell
/// grid, `0` on a byte-stream backend, whose terminal's size the kernel
/// cannot know). An unknown field answers `0`.
pub const CON_INFO: u64 = 34;

/// `(glyphs ptr, count, col, row)` -> `0`, or a reserved-band error.
/// Plots `count` consecutive 8-byte glyph bitmaps (from the server's own
/// font, in its own region) at framebuffer character cells
/// `(col..col+count, row)`. **Gated to [`CON_TASK`]**. The dumb blit half
/// of the framebuffer backend - the server owns the font, the cursor,
/// wrap, and scroll *decisions*; this just puts the pixels on screen.
/// Cells past the last column/row are skipped.
pub const FB_BLIT: u64 = 35;

/// `(count)` -> `0`. Scrolls the framebuffer up by `count` character rows
/// (memmove within the framebuffer), blanking the newly-exposed bottom.
/// **Gated to [`CON_TASK`]**. The server decides *when* to scroll (its
/// cursor hit the bottom); this does the pixel move.
pub const FB_SCROLL: u64 = 36;

/// `()` -> `0`. Blanks the entire framebuffer. **Gated to [`CON_TASK`]**.
/// Used by the server's startup and its `clear`/ANSI-`2J` handling.
pub const FB_CLEAR: u64 = 37;

/// `(col, row)` -> `0`, or a reserved-band error. Puts the console's
/// cursor on one framebuffer character cell, drawn as that cell inverted,
/// or nowhere when the cell is past the screen ([`FB_CURSOR_NONE`] is the
/// spelling for that). **Gated to [`CON_TASK`]**. The kernel owns the one
/// inverted cell (since 2026-10-11): a blit over it draws that glyph
/// inverted, and a scroll, a clear and the kernel's own fault report lift
/// it first and put it back after,
/// so the server names the cell when its write ends and keeps no copy of
/// the screen, and nothing is ever left inverted that is not the cursor.
/// Numbered after [`CORE_INFO`], the last syscall before it, rather than
/// beside its siblings.
pub const FB_CURSOR: u64 = 76;
/// [`FB_CURSOR`]'s column for "no cursor": any cell past the screen means
/// the same, and this one is past every screen.
pub const FB_CURSOR_NONE: u64 = u64::MAX;

/// The console put back the way a program should leave it: normal video
/// (`CSI 0 m`) and the cursor shown (`CSI ? 25 h`). Written by the shell
/// after a program it waited on was killed, and by `/bin/clear` before it
/// clears, the way back from a program that exited with either changed.
/// Spelled once here, since the shell does not link `ulib`: the next
/// attribute a program can leave behind goes in this one place.
pub const CON_RESET: &[u8] = b"\x1b[0m\x1b[?25h";

/// `()` -> the calling task's **stdout target** (the task index its
/// output should be sent to, set by whoever [`SPAWN`]ed it; [`CON_TASK`]
/// by default, and for boot-loaded tasks). A program routes its output
/// there: if it's [`CON_TASK`], via the console server (an `ninep_abi::NP_WRITE_FILE`
/// message); otherwise as a raw byte stream (1-to-[`MSG_MAX_LEN`]-byte
/// data messages, then one empty end-of-stream message - the same
/// convention the shell's `builtin | program` pipe already uses) to that
/// task, which relays or captures it. This is what makes a *task's own*
/// output capturable, enabling program-to-program pipes and
/// `exec … > file`. A program that doesn't call this simply always
/// outputs to the console, as before.
pub const STDOUT_TARGET: u64 = 38;

/// `()` -> the calling task's own slot index. A task's identity, which it
/// otherwise has no way to learn (every other task-aware syscall takes an
/// index rather than reporting the caller's). The shell needs it to
/// orchestrate a program-to-program pipe: it spawns the producer with a
/// stdout target of *itself* (this value) so the producer's output routes
/// back to the shell to be relayed on to the consumer - and the boot shell
/// (task 0) and a foreground-spawned shell (some higher slot) must each use
/// their real index, not a hardcoded 0.
pub const SELF: u64 = 39;

/// `(field)` -> the requested heap-area geometry, or `0`. Each program's
/// EL0 region carries a fixed **heap area** (a raw buffer between its code
/// and its stack guard page) that it can read/write via a `&mut [u8]` -
/// space far larger than the stack, for holding data a fixed stack
/// buffer can't (the shell backs its redirect/pipe capture with it, so
/// `cat big > file` captures the whole file). It is *not* a
/// `GlobalAlloc`-backed heap: `alloc`'s collections can't link under this
/// PIE loader (prebuilt `liballoc` has `R_AARCH64_ABS64` relocations a
/// `-pie` link rejects, and rebuilding it needs nightly `-Z build-std`),
/// so it's a raw buffer, not `Vec`/`Box`/`String`. Fields:
/// [`HEAP_INFO_BASE`] (the area's base address, `0` if the region is too
/// small to have one - e.g. the idle task) and [`HEAP_INFO_SIZE`] (its
/// length in bytes), plus the same pair for the region's **stack**,
/// [`HEAP_INFO_STACK_BASE`] and [`HEAP_INFO_STACK_SIZE`] - the loader's
/// own answer for where a program's stack lies, so a program that reasons
/// about its stack (`/bin/edtest` measures its peak use) never restates
/// the loader's page count - and [`HEAP_INFO_IMAGE_MAX`], the most a
/// loaded image may occupy, for the same reason: the shell prints it
/// when `spawn` refuses one, and the running kernel is the only thing
/// that knows it.
pub const HEAP_INFO: u64 = 40;

/// [`HEAP_INFO`] field: the heap area's base address (`0` if none).
pub const HEAP_INFO_BASE: u64 = 0;
/// [`HEAP_INFO`] field: the heap area's size in bytes.
pub const HEAP_INFO_SIZE: u64 = 1;
/// [`HEAP_INFO`] field: the stack's lowest address (`0` if none). The
/// stack grows down from `base + size`; the page below `base` is the guard.
pub const HEAP_INFO_STACK_BASE: u64 = 2;
/// [`HEAP_INFO`] field: the stack's size in bytes.
pub const HEAP_INFO_STACK_SIZE: u64 = 3;
/// [`HEAP_INFO`] field: the most a program's loaded IMAGE (code, data and
/// `.bss` together, memory size) may occupy, in bytes - the 2MB region
/// slot minus the loader's fixed heap, guard page and stack. Not a
/// property of the calling task (every task gets the same answer) but of
/// the running kernel, which is why it is a syscall field and not an ABI
/// literal: a literal would have to be pinned to the loader's tail by an
/// assert and would still be stale in a shell built against an older
/// ABI. The number behind [`SPAWN_ERR_IMAGE_TOO_LARGE`].
pub const HEAP_INFO_IMAGE_MAX: u64 = 4;

/// `(grantee, target)` -> `0` on success, [`TASK_ERR_NO_SUCH_TASK`] if either
/// slot is not a live task (out of range, unused, or exited and not yet
/// reaped), or [`MSG_ERR_DENIED`] for a refusal the caller cannot fix by trying
/// again: a grantee below the spawnable range or not the caller's own child, or
/// a target the caller neither spawned nor holds a send right to. Checked in
/// that order - a protected grantee is refused
/// before either slot's liveness is looked at. The two answers are kept apart
/// because a task that exited before its link is authorized is the ordinary
/// case, and a caller must tell it from a genuine denial without a second
/// syscall. [`SPAWN`] refuses the same denial for its stdout target, under
/// the same rule, and that is where the shell meets it: a pipeline's links
/// are granted by `SPAWN` since 2026-10-12, not by this call.
/// Runtime capability delegation: grant `grantee` (a task slot) the right to
/// initiate IPC sends to `target` (a task slot) - a dynamic addition to
/// `grantee`'s static send-mask. One rule: `grantee` must be the caller's
/// **own direct child** (a task its `SPAWN` created, not a grandchild; the
/// kernel records every task's parent by task identity), and `target` a task
/// the caller itself holds a send right to, statically or by delegation (its
/// own children always are, since a spawner and its child are granted each
/// other at spawn). Rights flow one step down and nowhere else: the boot shell
/// hands each command its network right with this call (a pipeline's
/// producer-to-consumer link, relay-free `programA | programB`, is
/// [`SPAWN`]'s own grant since 2026-10-12, under this rule), and a nested
/// shell does the same for its own commands with the right it was handed. `SPAWN` is ungated, so any task may spawn a child and pass it what
/// it holds; that grants nothing the task could not have relayed itself, and
/// no task can ever reach one it could not reach before. A parent and its
/// child are granted each other at spawn, so capture, redirection and
/// builtin-headed pipelines work under any spawner, not only slot 0.
/// The delegation is cleared automatically when the grantee
/// dies, and when the target's slot is *reused* by a new spawn (the grant must
/// not follow the slot to a stranger). A grant aimed at a protected slot, a
/// supervised server, therefore survives that server's restart: nothing but
/// the same server ever comes back there, and the grants that reach it are
/// only ever made once (the shell's `TO_NET` at spawn, `netd`'s to its own
/// remote-exec child). A child's right to its stdout target needs no call:
/// [`SPAWN`] grants it under this same rule. No explicit revoke is needed for either flow. Enforced at the `MSG_SEND`/`MSG_CALL` boundary (the kernel's
/// `may_send`).
///
/// **Grants ACCUMULATE.** A task's delegations are a set, so a second call
/// adds a target rather than replacing the first - which is what lets a
/// pipeline stage hold both its consumer and `TO_NET` (it was one slot until
/// 2026-09-06, and the silent replacement was a bug). There is deliberately
/// **no revoke** short of task death, so a grant is for the grantee's
/// lifetime: delegate what a task may hold until it exits, not less.
///
/// `grantee` must be a **spawnable** slot (the kernel's `FIRST_SPAWNABLE` and
/// up). Servers never exit, so a grant into one would never be cleared, and
/// accumulating send rights into a server is exactly what the static masks
/// exist to deny.
pub const DELEGATE: u64 = 41;

/// The longest frame [`NET_SEND`] takes and the longest buffer [`NET_RECV`]
/// takes: either call answers [`NET_ERROR`] for a longer one, whatever the
/// device. A fixed number of the ABI and not a property of the NIC, so the
/// network server's buffers need not know which driver is below (the
/// kernel's `nic.rs` holds every driver to it). The value is the one the
/// first driver had, virtio-net's 2048-byte buffer less its 12-byte header.
pub const NET_MAX_FRAME: u64 = 2036;

/// `(frame ptr, frame len)` -> `0` on success, or an error sentinel.
/// Transmits one raw Ethernet frame through the kernel's network driver
/// (`nic.rs`). A frame longer than [`NET_MAX_FRAME`] is refused.
/// **Gated to [`NET_TASK`]** (the network server) alone - the DMA-owning
/// NIC driver stays in the kernel (no IOMMU), reached only by the one task
/// that owns the protocol stack, exactly like `BLOCK_*` -> [`FSD_TASK`].
pub const NET_SEND: u64 = 42;

/// `(buf ptr, buf len)` -> the received frame's length, its bytes copied
/// into `buf`; [`NET_FRAME_CUT`] for a frame longer than `buf len`, taken
/// and dropped; [`NET_NO_FRAME`] if none is waiting; or [`NET_ERROR`].
/// Non-blocking poll of the network driver's receive side. **Every answer
/// that is not one of the three sentinels is at most `buf len`**, so a
/// caller may index its buffer by it: until 2026-11-18 a frame longer than
/// the buffer was answered with its own length, and only `netd`'s clamp
/// stood between that and a read past its buffer. A frame is never handed
/// over cut. A `buf len` over [`NET_MAX_FRAME`] is refused.
/// Gated to [`NET_TASK`] like [`NET_SEND`].
pub const NET_RECV: u64 = 43;

/// `()` -> the NIC's 6-byte MAC address packed little-endian into a `u64`
/// (`mac[0]` in bits 0-7 ... `mac[5]` in bits 40-47), or [`NET_ERROR`].
/// The network server needs it to build the Ethernet source of every frame.
/// Gated to [`NET_TASK`] like [`NET_SEND`].
pub const NET_MAC: u64 = 44;

/// `()` -> blocks the caller until either a frame arrives on the NIC *or* a
/// message lands in its mailbox, then returns (the value is not meaningful -
/// the caller drains both sources itself via [`NET_RECV`] and
/// [`MSG_TRY_RECV`]). The async-receive primitive: it lets the network
/// server wait on network input and client IPC at once, rather than
/// busy-polling one and starving the other. A minimal poll/select, scoped to
/// exactly the two sources the network server multiplexes. Gated to
/// [`NET_TASK`] like [`NET_SEND`].
///
/// It may also return with neither: at its timeout (in ms; `0` blocks
/// with no timeout), and, while a NIC's link was not found at boot, at
/// most a second after it was called, because the wait is where the
/// kernel asks that link again (the GENET's `link_at_wait`). The caller
/// drains what there is and waits again.
pub const NET_WAIT: u64 = 45;

/// `()` -> microseconds since boot, from the ARM generic timer's
/// free-running counter (`CNTPCT_EL0` scaled by `CNTFRQ_EL0`). A
/// high-resolution monotonic clock, unlike [`GET_TICKS`]'s 20 ms preemption
/// tick - needed anywhere a real elapsed duration matters (the network
/// server's TCP round-trip-time estimation is the first user; a fetch RTT
/// of tens of ms is 1-2 of `GET_TICKS`'s ticks, far too coarse to estimate
/// from). Not gated - a monotonic clock is a harmless read for any task.
/// Only meaningful as a *difference* of two readings; the absolute value is
/// "since boot," and it wraps after ~584,000 years, so callers need not
/// worry about it.
pub const MONOTONIC_US: u64 = 46;

/// `(blob pointer, blob length)` -> `0` on success, [`SPAWN_ERROR`] on a bad
/// range or an over-long blob. Stages an **argv blob** into a kernel buffer,
/// to be attached to the next [`SPAWN`] (its arg2 is the blob length; `0` =
/// no args). The blob encodes the argument vector as
/// `[argc: u32 LE]` then, for each arg, `[len: u32 LE][bytes]` - all
/// little-endian, read with unaligned loads. Bounded by [`ARGV_MAX`]. The
/// child reads it back via [`GET_ARGC`]/[`GET_ARG`]. Delivered kernel-side
/// (stored per-task, fetched by the child) exactly like [`STDOUT_TARGET`],
/// so a spawned program's start-up register/stack state is unchanged. A
/// staging call: it claims the staging for the caller, or is
/// [`SPAWN_ERR_STAGING_BUSY`] while another task holds it (see [`SPAWN`]).
pub const ARGS_STAGE: u64 = 47;

/// `()` -> the number of arguments (argv entries) the current task was
/// spawned with. `0` for a task spawned with no argv (every boot-loaded task
/// - the shell, the servers - and any [`SPAWN`] with arg2 = 0).
pub const GET_ARGC: u64 = 48;

/// `(index, out pointer, out capacity)` -> the true length of argument
/// `index` (copying up to `out capacity` of its bytes into the buffer), or
/// [`NO_ARG`] if `index >= argc`. A zero-length real argument returns `0`
/// (distinct from [`NO_ARG`]). Since 2026-10-06 no capacity is too large: the
/// copy is at most the argument, and only the bytes copied must lie in the
/// caller's region (the same for [`GET_ENV`], [`GET_CWD`], [`GET_NS`] and
/// [`TASK_NAME`]).
pub const GET_ARG: u64 = 49;

/// [`GET_ARG`]'s return for an out-of-range index. `u64::MAX` is safely
/// distinct from any real argument length ([`ARGV_MAX`]-bounded).
pub const NO_ARG: u64 = u64::MAX;

/// Maximum size of a staged argv blob (and of the per-task argv store),
/// matching [`MAX_USER_LEN`](self)'s spirit - bounded today by the shell's
/// 128-byte input line, so 512 bytes of blob is ample.
pub const ARGV_MAX: u64 = 512;

/// `(cwd pointer, cwd length)` -> `0` on success, [`SPAWN_ERROR`] on a bad
/// range or an over-long path. Stages the **working directory** for the next
/// [`SPAWN`] (its arg3 is the cwd length; `0` = none), so a spawned command
/// inherits the shell's cwd and can resolve relative paths / default to the
/// current directory. Delivered kernel-side and fetched via [`GET_CWD`],
/// exactly like argv and the stdout target. Bounded by [`CWD_MAX`]. A
/// staging call: it claims the staging for the caller, or is
/// [`SPAWN_ERR_STAGING_BUSY`] while another task holds it (see [`SPAWN`]).
pub const CWD_STAGE: u64 = 50;

/// `(out pointer, out capacity)` -> the length of the current task's working
/// directory (copying up to `out capacity` of its bytes into the buffer), or
/// `0` if it was spawned without one (a boot-loaded task, or a [`SPAWN`] with
/// arg3 = 0).
pub const GET_CWD: u64 = 51;

/// Maximum length of a staged working-directory path (and the per-task cwd
/// store) - the shell's own `PATH_SIZE`.
pub const CWD_MAX: u64 = 128;

/// `(namespace-blob pointer, blob length)` -> `0` on success, [`SPAWN_ERROR`]
/// on a bad range or an over-long blob. Sets the **calling task's own
/// namespace** - the per-task table of `bind`ings that maps a path prefix to a
/// mount subtree (the Plan 9 namespace, cluster Phase 0). A child **inherits its
/// parent's namespace automatically at [`SPAWN`]** (the kernel copies it), so
/// `bind` needs only to update the caller's own view; and every task reads its
/// own via [`GET_NS`] to resolve paths the same way its parent did. An empty
/// namespace means identity-to-tree-0 (the default), so a task that never calls
/// this behaves exactly as before namespaces existed. A length of `0` sets an
/// empty one (the pointer is not read; since 2026-10-05). Bounded by [`NS_MAX`].
pub const NS_SET: u64 = 52;

/// `(out pointer, out capacity)` -> the length of the current task's namespace
/// blob (copying up to `out capacity` of its bytes into the buffer), or `0` if
/// it has none (never called [`NS_SET`], and inherited an empty one). The blob
/// is a sequence of bindings, each
/// `[tree:u8][prefix_len:u8][target_len:u8][prefix bytes][target bytes]`.
pub const GET_NS: u64 = 53;

/// Maximum size of a namespace blob (and the per-task namespace store). A
/// handful of bindings of `CWD_MAX`-ish paths - 256 bytes is ample for now.
pub const NS_MAX: u64 = 256;

/// `(task index, out pointer, out capacity)` -> the length of task `index`'s
/// name (`argv[0]`, copying up to `out capacity` of its bytes into the buffer),
/// or `0` if the slot has no name (empty/unused). Read-only, like [`TASK_STATE`]:
/// the companion that turns `ps`'s slot list into named processes. Boot-loaded
/// tasks (idle/`fsd`/`cond`/`netd`/init) are named by the loader; spawned tasks
/// carry their `argv[0]`, which can be up to [`ARGV_MAX`] bytes. No capacity is
/// too large, as for [`GET_ARG`].
pub const TASK_NAME: u64 = 54;

/// The size of the shell's `ps` name buffer: a process name is short, so `ps`
/// shows at most this many bytes of one. NOT a bound [`TASK_NAME`] enforces; it
/// reports `argv[0]`'s true length, up to [`ARGV_MAX`].
pub const TASK_NAME_MAX: u64 = 32;

/// `(task index)` -> the exit status (`0..=255`) of a zombie task, **without
/// reaping it** (unlike [`WAIT`], which collects the status and frees the slot),
/// or [`TASK_NO_EXIT_CODE`] if the slot isn't a zombie. Lets `ps` show *why* a
/// zombie is holding its slot before anyone waits on it. A killed task is not a
/// zombie (it goes straight to unused, no status), so this never reports one.
pub const TASK_EXIT_CODE: u64 = 55;

/// [`TASK_EXIT_CODE`]'s answer for a slot that isn't a zombie (running, blocked,
/// unused, or out of range). `u64::MAX` is safely distinct from any real status,
/// which is masked to a byte (`0..=255`) at exit.
pub const TASK_NO_EXIT_CODE: u64 = u64::MAX;

/// `(task index)` -> how many bytes of that task's stack it has never written
/// since it was loaded: its low-water headroom, the room its deepest moment
/// so far left above the guard page. The loader paints every stack before the
/// program's first instruction and the kernel counts the paint still standing
/// at the stack's low end, so no program carries a probe of its own, and a
/// server the supervisor restarted is measured from its restart. The stack's
/// size is [`HEAP_INFO_STACK_SIZE`], the same for every task.
///
/// A count of writes, not of where the stack pointer went: a frame that
/// reserved a buffer and wrote none of its low end is counted as deep as it
/// wrote, and a byte of the paint's own value (`0xA5`) written at the deepest
/// point is not seen. The mark only falls; nothing resets it but a new load.
/// [`TASK_STACK_NONE`] for a slot with no stack to measure.
///
/// Read-only, and answered to two callers: a task asking about itself, and
/// a task running as root, which `fsd` is; it serves the count as
/// `/proc/<n>/stackfree`, a file only root may read. Any other caller gets
/// [`TASK_STACK_DENIED`],
/// whatever the slot holds. How deep `netd` or `accountd` has gone, and
/// whether a request just took it deeper, says which of their code ran, so
/// it is not every task's to read (the medium review of #439; open to all,
/// as [`TASK_STATE`] is, for the one day before).
pub const TASK_STACK_FREE: u64 = 78;

/// [`TASK_STACK_FREE`]'s answer for a slot with no stack: out of range,
/// unused, a zombie (its memory is already given back) or the idle task.
/// Safely distinct from any count, which is at most the stack's size.
pub const TASK_STACK_NONE: u64 = u64::MAX;

/// [`TASK_STACK_FREE`]'s answer to a caller that may not ask about that
/// slot: neither the slot's own task nor root. Given before the
/// slot is looked at, so it says nothing of what the slot holds. Distinct
/// from [`TASK_STACK_NONE`], so a refusal is never read as "no stack".
pub const TASK_STACK_DENIED: u64 = u64::MAX - 1;

/// `(mode)` -> does not return on success. Machine power control: `mode`
/// [`POWER_OFF`] powers the machine off (via PSCI `SYSTEM_OFF`, falling back to
/// a halt if PSCI is unavailable), [`POWER_HALT`] halts the CPU (masks
/// interrupts and parks forever). The kernel prints a final line and stops; an
/// unrecognized mode returns [`POWER_BAD_MODE`] instead. Not gated - a
/// single-user machine lets its shell turn itself off.
pub const POWER: u64 = 56;

/// `()` -> `0`. Voluntarily give up the rest of this task's time slice: the
/// kernel saves the (still-runnable) caller and switches to another runnable
/// task, preferring real work over the idle task, then resumes the caller on a
/// later switch. A cooperative yield - not a block, so nothing has to wake it.
/// Its purpose is to let a *consumer* run when a producer can't make progress:
/// `pipe_out`, on a momentarily-full consumer mailbox (`MSG_ERR_FULL`), yields
/// instead of busy-spinning until the next tick, so the consumer drains (or
/// exits early, like `head`) and the producer's retry then succeeds or fails
/// fast. Harmless if nothing else is runnable (it just carries on).
pub const YIELD: u64 = 57;

/// `(blob pointer, blob length)` -> `0` on success, [`SPAWN_ERROR`] on a bad
/// range or an over-long blob. Stages an **environment blob** to be attached
/// to the **next** [`SPAWN`] (a pending latch consumed by that spawn - unlike
/// argv/cwd, `SPAWN`'s four args are full, so the env has no length arg and is
/// latched instead; staging again before the next spawn replaces it). The blob
/// uses the *same* encoding as an argv blob - `[count: u32 LE]` then, for each
/// variable, `[len: u32 LE][bytes]` - where each entry's bytes are a
/// `NAME=VALUE` string. The child reads it via [`GET_ENVC`]/[`GET_ENV`] (and
/// `ulib::getenv`). Bounded by [`ENV_MAX`]; delivered kernel-side (stored
/// per-task) exactly like argv, so start-up register/stack state is unchanged.
/// A staging call: it claims the staging for the caller, or is
/// [`SPAWN_ERR_STAGING_BUSY`] while another task holds it (see [`SPAWN`]);
/// the latch is cleared with the owner's release, so a stager that ends
/// leaves no environment for the next one.
pub const ENV_STAGE: u64 = 58;

/// `()` -> the number of environment variables the current task inherited (`0`
/// for a task spawned with none - every boot-loaded task, or a [`SPAWN`] with
/// no preceding [`ENV_STAGE`]).
pub const GET_ENVC: u64 = 59;

/// `(index, out pointer, out capacity)` -> the true length of environment
/// entry `index` as a `NAME=VALUE` string (copying up to `out capacity` bytes
/// into the buffer), or [`NO_ARG`] if `index >= envc`. Mirrors [`GET_ARG`];
/// `ulib::getenv` splits the `NAME=VALUE` on the first `=`. No capacity is too
/// large: the copy is at most the entry, and only the bytes copied must lie in
/// the caller's region, so a buffer that holds the whole environment
/// ([`ENV_MAX`]) holds any one entry (since 2026-10-06; until then a capacity
/// over the blanket 512-byte user-range cap was refused, as `NO_ARG`).
pub const GET_ENV: u64 = 60;

/// Maximum size of a staged environment **blob** (and the per-task env store),
/// so a [`GET_ENV`] buffer of this size holds any entry. The shell's env holds up to
/// 16 vars of a name + a 128-byte value each; 2048 bytes covers a realistic
/// environment (a maximally-full one truncates, dropping trailing vars,
/// documented in `ulib`/the shell).
pub const ENV_MAX: u64 = 2048;

/// **Set the calling task's user identity** (uid + gid): `arg0` = uid,
/// `arg1` = gid (each a `u32` in the low bits). Returns `0` on success, or
/// [`SET_ID_DENIED`] if the caller isn't root.
///
/// The privilege model is deliberately minimal, but it is not "root only".
/// Root may become any user (the mechanism `login` uses). A non-root task may
/// make exactly ONE move: **back to its own saved identity**, the one it held
/// before the last change. The kernel's whole refusal is
/// `!is_root && new != saved_id_of(cur)`, so a non-root task can never reach a
/// THIRD identity, and there is no escalation to a stranger.
///
/// The saved-identity restore is load-bearing, not an oversight: the shell
/// never dies, so `logout` uses it to return to root for the next login
/// prompt. It also means the kernel alone does not stop a logged-in user's
/// shell from calling this with uid 0 once root is its saved identity. What
/// stops that is the shell's own `su` gate, which is where the authentication
/// lives - stated here because a reader who took this doc as the whole rule
/// would look for a kernel check that is deliberately not there.
///
/// Children inherit their parent's identity at [`SPAWN`], so a command runs as
/// whoever started it.
///
/// **Supplementary groups travel with the identity**, in the same call: `arg2` =
/// pointer to an array of `u32` gids, `arg3` = how many (capped at
/// [`MAX_SUPP_GROUPS`]). Passing `0, 0` - which every pre-existing caller does -
/// clears them, and that is the right default: an identity change with a stale
/// group list attached is a privilege leak, and making the caller remember a
/// second call is how that leak happens.
///
/// The two halves have **different permission rules**, and combining the call
/// does not combine the gates. The identity half is the rule above. The group
/// half is **root only**, like POSIX `setgroups`: membership is a permission
/// grant, so a task that could add its own groups could hand itself any
/// group-readable file. A non-root caller may therefore pass only an *empty*
/// list (dropping memberships only ever removes privilege - that is logout).
///
/// The kernel owns this binding because it is the *only* component that
/// unforgeably knows an IPC message's real sender - so it is the root of trust
/// a permission check (a later step) builds on. Names, passwords, `/etc/passwd`,
/// and `/home` are entirely userland; the kernel only knows uid/gid are numbers.
pub const SET_ID: u64 = 61;

/// Most supplementary groups a task may carry, on top of its primary gid.
/// Bounds the per-task kernel array; a user in more groups than this keeps the
/// first [`MAX_SUPP_GROUPS`] (`login` fills them in `/etc/group` order).
pub const MAX_SUPP_GROUPS: usize = 8;

/// **Read a task's supplementary groups**: `arg0` = task index, `arg1` = out
/// pointer, `arg2` = out capacity in **gids** (not bytes). Copies up to that
/// many `u32` gids and returns the task's true count, or [`GET_ID_ERR`] for an
/// out-of-range or dead task.
///
/// Ungated like [`GET_ID`] - group membership is not a secret, and `fsd` needs
/// the *sender's* list to decide the group triad on every op.
pub const GET_GROUPS: u64 = 64;

/// **Read a task's user identity**: `arg0` = task index. Returns the packed
/// `(gid << 32) | uid`, or [`GET_ID_ERR`] for an out-of-range task. A task reads
/// its own by passing its [`SELF`] index (ulib's `getuid`/`getgid` wrap that).
/// Backs `/bin/id` and, later, the permission check in `fsd` (which is handed
/// the sender's task index by the IPC layer).
pub const GET_ID: u64 = 62;

/// **Fill a buffer with random bytes**: `arg0` = out pointer, `arg1` = out
/// capacity (bounded like every user pointer, at most 512 bytes). Returns the
/// number of bytes written, or [`RANDOM_UNAVAILABLE`] when this boot's
/// generator is not seeded. Any task may ask.
///
/// Backed by the kernel's ChaCha20 generator (`kernel/src/random.rs`, SSH's
/// step 2), seeded at boot from the firmware's RNG (a draw of its own, not the
/// boot entropy `netd` reads) and a virtio-rng's bytes where QEMU has one, and
/// keyed forward on every call. The Pi's firmware has an RNG; Parallels' has
/// none, and QEMU's has one only with `-device virtio-rng-device`. **Unseeded
/// is therefore an ordinary case, not an error**: callers are expected to
/// degrade *loudly* (say the value is weak) rather than fail, which is what
/// `accounts::make_salt`'s clock-derived fallback does.
///
/// A seeded generator fills the whole buffer. A caller needing exactly N still
/// checks the count, so that the answer's meaning never rests on that.
pub const RANDOM: u64 = 63;

/// **Sender identity, bound at send time** - the packed `(gid << 32) | uid` of
/// the task that sent the message this one most recently received, or
/// [`GET_ID_ERR`] if it has received none. No arguments: it answers about the
/// last delivery, which is the only message a server is ever authorizing.
///
/// This exists because [`GET_ID`] cannot answer the question a server actually
/// has. `GET_ID(sender)` reports who occupies that slot **now**; a request was
/// made by whoever occupied it **then**. A non-root task can `MSG_SEND` (which
/// does not block), `EXIT`, and have its slot reaped and re-spawned before the
/// server drains its mailbox - and if the new occupant is root, the request is
/// authorized as root. Refusing a *dead* slot does not close this: a recycled
/// slot is perfectly alive, and a message carries a bare slot number with no
/// generation, so nothing in it distinguishes the two.
///
/// The kernel therefore captures the sender's credential when the message is
/// sent and hands that to the receiver here. Use this - not `GET_ID(sender)` -
/// wherever an identity is being used to authorize a request.
///
/// Only a receive ([`MSG_RECV`]/[`MSG_TRY_RECV`]) updates it. The reply to your
/// own [`MSG_CALL`] does not (since 2026-10-09 a reply is delivered into the
/// call, never received; before, the call's receive was filtered and skipped
/// it), so a server may log to `cond` or read a file through `fsd` in the
/// middle of handling a request without the reply replacing the credential it
/// is authorizing against.
pub const SENDER_ID: u64 = 65;

/// `()` -> the packed task identity of the sender of the message this task
/// last received ([`MSG_RECV`]/[`MSG_TRY_RECV`]), captured by the kernel at send time
/// exactly as [`SENDER_ID`] is; [`GET_ID_ERR`] if nothing has been received.
///
/// **A slot number is not an identity.** A slot is recycled the moment its
/// task is reaped, and the next occupant is indistinguishable from the last by
/// number alone, so a server that remembers "slot 6 is my remote-exec child"
/// or "slot 6 owns this run" can be answered by a stranger a few ticks later.
/// The kernel issues every task a **generation** when its slot becomes live (a
/// counter that never repeats within a boot), and this returns
/// `(generation << TASK_ID_SLOT_BITS) | slot` - see [`task_id_slot`]. Compare
/// the whole word; the slot half alone is the bug this exists to close. The
/// value is stable for the whole handling of a request (a reply to a call this
/// task made is delivered into the call and never replaces it).
///
/// Exposed to servers only for now: `ps`/`wait` still speak in slots.
pub const SENDER_TASK: u64 = 67;

/// `(task index)` -> the packed task identity (`(generation <<
/// TASK_ID_SLOT_BITS) | slot`) of the occupant of that slot, or [`GET_ID_ERR`]
/// if the slot is unused or out of range. A zombie still answers: it is still
/// that occupant until reaped. The companion of [`SENDER_TASK`] for the other
/// direction - a server that just `SPAWN`ed a task records this, and later
/// matches messages from it by [`SENDER_TASK`], never by the bare slot the
/// spawn returned. Read-only, like [`TASK_STATE`].
pub const TASK_IDENTITY: u64 = 68;

/// **The boot identity** (step 3 of `docs/roadmap/roadmap-session-auth.md`):
/// a counter the kernel raises once per boot and persists before
/// `ExitBootServices`, and the firmware's boot entropy if it offered any. The
/// selector is `arg0`:
///
/// - [`BOOT_ID_COUNTER`]: this boot's counter, or [`BOOT_ID_NONE`] when no store
///   held a value from before this boot, or the raised value could not be
///   written and read back in a store that had. A node with no counter keys no
///   sessions (fail-safe).
/// - [`BOOT_ID_STORES`]: which stores held a value from before this boot, as
///   [`BOOT_ID_STORE_VARIABLE`] | [`BOOT_ID_STORE_FILE`] bits: which of them
///   survives a reboot on this machine. Not secret.
/// - [`BOOT_ID_ENTROPY_LEN`]: bytes of boot entropy (`EFI_RNG_PROTOCOL`), 0 where
///   the firmware offers none. Not secret.
/// - [`BOOT_ID_ENTROPY`]: `arg1` = out pointer, `arg2` = capacity; copies the
///   boot entropy and returns its length. **The network server only** (the
///   `CAP_NET` holder): the bytes feed every session key it derives this boot,
///   so any other caller gets [`BOOT_ID_NONE`]. A capacity below the entropy's
///   length, or a pointer that is not the caller's for that many bytes, gets
///   [`BOOT_ID_BAD_BUFFER`], so a buffer mistake never reads as the refusal.
///
/// An unknown selector answers [`BOOT_ID_NONE`].
pub const BOOT_ID: u64 = 69;
/// [`BOOT_ID`] selector: this boot's counter.
pub const BOOT_ID_COUNTER: u64 = 0;
/// [`BOOT_ID`] selector: the stores that held a value from before this boot.
pub const BOOT_ID_STORES: u64 = 1;
/// [`BOOT_ID`] selector: the length of the boot entropy.
pub const BOOT_ID_ENTROPY_LEN: u64 = 2;
/// [`BOOT_ID`] selector: copy the boot entropy (network server only).
pub const BOOT_ID_ENTROPY: u64 = 3;
/// The most boot entropy the kernel ever holds, so a caller can size the buffer
/// [`BOOT_ID_ENTROPY`] copies into. One constant for both sides: a reader sized
/// by its own copy would, once the kernel's grew, be answered
/// [`BOOT_ID_BAD_BUFFER`] and quietly hash no entropy at all.
pub const BOOT_ID_ENTROPY_MAX: usize = 32;
/// [`BOOT_ID_STORES`] bit: the UEFI non-volatile variable.
pub const BOOT_ID_STORE_VARIABLE: u64 = 1;
/// [`BOOT_ID_STORES`] bit: the counter file on the ESP.
pub const BOOT_ID_STORE_FILE: u64 = 2;
/// [`BOOT_ID`]'s "no": no usable counter, a refused or bad entropy request, or
/// an unknown selector. No counter reaches it (it is never raised past it).
pub const BOOT_ID_NONE: u64 = u64::MAX;
/// [`BOOT_ID_ENTROPY`] from the network server with a buffer that cannot take
/// the entropy. Distinct from [`BOOT_ID_NONE`], the refusal.
pub const BOOT_ID_BAD_BUFFER: u64 = u64::MAX - 1;

/// `(mode)` -> the calling task's keyboard mode after the call:
/// [`KBD_COOKED`] or [`KBD_RAW`], or [`KBD_MODE_BAD`] for any other `mode`
/// (nothing changed). `mode` is [`KBD_COOKED`], [`KBD_RAW`], or
/// [`KBD_QUERY`] to read the mode without changing it.
///
/// **Raw mode lets Ctrl+C (`0x03`) through as an ordinary byte**, for a
/// program that binds it as a key (an editor's page down; step 1 of
/// `docs/roadmap/roadmap-ctrl-c.md`). **Ctrl+\ (`0x1c`) is the way out in
/// every mode**: typed while a task other than the boot shell owns the
/// keyboard, it does what Ctrl+C does in cooked mode (see [`FG`]), so no
/// program can take the way out away, and `0x1c` never reaches any program
/// but the boot shell. There neither key kills: either interrupts the boot
/// shell's waits (for a child, `WAIT_INTERRUPTED`; for a message, its calls
/// to the servers included, `RECV_INTERRUPTED`), and its line editor
/// ignores the byte.
///
/// A task sets only its own mode, whether or not it owns the keyboard (the
/// mode has no effect until it does). The boot shell's mode has no effect at
/// all: with it owning the keyboard neither key ever kills, either
/// interrupts its waits whatever its mode, so it never sets one. Every task starts cooked, and the mode
/// ends with the task: its death resets it, so the next occupant of the
/// slot, a spawned child included, is cooked.
///
/// **A key's meaning is settled when the kernel reads it**, as on Unix,
/// where `ISIG` acts on receipt: a Ctrl+C read ahead (by the tick, while the
/// owner was busy) for a raw owner is queued as a byte, and stays one if the
/// owner then turns cooked or ends before reading it. Changing the mode
/// affects only keys read after the change.
pub const KBD_MODE: u64 = 70;
/// [`KBD_MODE`]'s default: Ctrl+C and Ctrl+\ both end or detach the owner.
pub const KBD_COOKED: u64 = 0;
/// [`KBD_MODE`]: Ctrl+C is an ordinary byte; Ctrl+\ still ends or detaches.
pub const KBD_RAW: u64 = 1;
/// [`KBD_MODE`] argument: answer the mode, change nothing.
pub const KBD_QUERY: u64 = 2;
/// [`KBD_MODE`] flag, OR'd into any mode: before the mode is set, discard the
/// keys typed ahead (queued, and waiting on the devices), as `tcsetattr`'s
/// `TCSAFLUSH` asks. For the keyboard owner only; anyone else's flush does
/// nothing. An interrupt among the discarded keys still acts. `KBD_COOKED` is
/// 0, so `KBD_FLUSH` alone also sets cooked mode: to flush without a change,
/// pass `KBD_QUERY | KBD_FLUSH`. A bounded number of reads of the devices
/// (`keyseq::QUEUE_LEN`), with interrupts masked, so a burst longer than
/// that can outlast it.
pub const KBD_FLUSH: u64 = 0x100;
/// [`KBD_MODE`]'s answer to an unknown mode. Not `u64::MAX`, which a kernel
/// without `KBD_MODE` answers for the unknown syscall, so a caller (step 2's
/// `tcsetattr`) can tell "bad mode" from "not supported".
pub const KBD_MODE_BAD: u64 = u64::MAX - 1;

/// Width of the slot field in a packed task identity: the slot is the low
/// [`TASK_ID_SLOT_BITS`] bits, the generation everything above.
pub const TASK_ID_SLOT_BITS: u32 = 8;

/// The slot half of a packed task identity (what `KILL`/`WAIT`/`MSG_SEND`
/// still take).
pub const fn task_id_slot(id: u64) -> u64 {
    id & ((1 << TASK_ID_SLOT_BITS) - 1)
}

/// The supplementary group list captured alongside [`SENDER_ID`], with the same
/// `(out pointer, capacity)` arguments and return value as [`GET_GROUPS`]:
/// the sender's true count (which may exceed the capacity), or [`GET_ID_ERR`]
/// if no message has been received.
///
/// Separate from `SENDER_ID` only because one syscall returns one word. The
/// two are captured together and never drift: membership is part of a
/// credential, so reading a fresh identity against a stale group list would
/// reintroduce the same hole one field at a time.
pub const SENDER_GROUPS: u64 = 66;

// --- The account server's request protocol (`ACCTOP_*`) -------------------
//
// Three ops since step 4 of docs/roadmap/roadmap-user-keys.md. The shape follows `NETOP_*` (a small numbered op set with inline
// payloads) rather than the `NP_*` file verbs, because this is not a filesystem:
// there is no path, and the interesting argument is *who is asking*, which the
// kernel supplies rather than the message.

/// **Change a password.** params: `(name len, old-hash len, 0)`; payload:
/// `name || old_hash || new_salt || new_hash`, where `old_hash` is empty or
/// [`ACCT_HASH_LEN`] bytes, `new_salt` is [`ACCT_V2_SALT_LEN`] bytes and
/// `new_hash` [`ACCT_HASH_LEN`]: the new secret, already a VERSION-2 one.
///
/// **No password crosses.** `passwd` derives both hashes itself (the old the
/// way the stored secret's version needs, from [`ACCTOP_SALT`]'s answer; the
/// new with PBKDF2 over a fresh salt), because a version-2 hash is a derivation,
/// about a second on the guest, and this server is supervised: it only
/// compares, in constant time, and writes (docs/roadmap/roadmap-user-keys.md,
/// Decision 10). Presenting the stored hash proves as much as the password
/// would to anyone who cannot read `/etc/shadow`, and whoever can is root.
///
/// An empty `name` means "my own account", resolved from the caller's uid.
///
/// Policy, enforced by the server against the sender's kernel-bound identity
/// (`SENDER_ID`), so it cannot be spoofed:
/// - **root** may set anyone's password and need not supply the old hash.
/// - **anyone else** may change only their own, and must supply the old hash.
///
/// Replies `0`, or one of the `ACCT_ERR_*` codes.
pub const ACCTOP_PASSWD: u64 = 1;

/// **An account's secret version and salt** (neither is secret, so the salt
/// may be handed out; the hash is not). params: `(name len, 0, 0)`; payload
/// `name`, empty for "my own". A non-root caller may ask only about their own
/// account, the same rule as [`ACCTOP_PASSWD`].
///
/// Replies `[status u64][version u8][salt len u8][salt: salt len bytes]`, the
/// version `1` or `2` as in `accounts::SecretVersion` (a legacy secret inline
/// in `/etc/passwd` is version 1). An account with no secret at all answers
/// [`ACCT_ERR_WRONG_PASSWORD`]: no old hash can match it, so the caller learns
/// it now rather than after deriving one.
pub const ACCTOP_SALT: u64 = 2;

/// **Upgrade a version-1 secret to version 2 in place**, after a login.
/// params: `(name len, password len, 0)`; payload `name || password ||
/// new_salt || new_hash`. ROOT ONLY: `login` sends it while the shell is still
/// root, after the password verified against the version-1 line.
///
/// The server checks the password against the stored version-1 secret (one
/// SHA-256), checks that secret has the standard 8-byte salt, so the version-2
/// line is exactly as long, and writes it IN PLACE. Anything that would change
/// `/etc/shadow`'s length is refused rather than taken through the whole-file
/// rewrite, whose interrupted form leaves the file empty and every account
/// locked out. It cannot check that the new hash matches the password without
/// deriving, and need not: root may set any password already.
///
/// Replies `0`, or `ACCT_ERR_*` ([`ACCT_ERR_BAD_REQUEST`] for a secret that is
/// not an upgradable version-1 one).
pub const ACCTOP_UPGRADE: u64 = 3;

/// **Read the host key again** ([`SSHD_TASK`]): `sshkeygen` sends it after
/// writing `/etc/ssh/host_ed25519`, so an `sshd` that found no usable key
/// at boot starts listening, and one already listening takes the new key.
/// The 40-byte `NP_*`-shaped header alone, no payload. ROOT ONLY, by
/// [`SENDER_ID`]: anyone may ask, as anyone may ask `accountd`, and
/// `sshd` answers anyone else with a line saying no.
///
/// Replies with a line of text for the caller to print: what `sshd` did
/// (listening on 22, or why not), or, while it serves a connection, that it
/// reads the key again when that ends.
pub const SSHOP_HOSTKEY: u64 = 1;

/// Bytes of a password hash in an `ACCTOP_*` payload: SHA-256's for version 1,
/// PBKDF2's first 32 for version 2.
pub const ACCT_HASH_LEN: usize = 32;

/// Bytes of a version-2 salt (`accounts::SALT_V2`).
pub const ACCT_V2_SALT_LEN: usize = 7;

// The account server's error codes sit at the BOTTOM of the reserved error
// band. Their obvious home (`MAX - 1` downwards) is already occupied by
// [`NO_FS`], [`FS_ERR_NOT_FOUND`] and their neighbours - an account error and a
// filesystem error would be literally the same value, and a client seeing one
// could not tell which it had.

/// [`ACCTOP_PASSWD`]: the caller may not change that account's password (a
/// non-root caller naming someone else).
pub const ACCT_ERR_DENIED: u64 = u64::MAX - 34;
/// [`ACCTOP_PASSWD`]: no such account in `/etc/passwd`.
pub const ACCT_ERR_NO_USER: u64 = u64::MAX - 35;
/// [`ACCTOP_PASSWD`]: the supplied current password is wrong.
pub const ACCT_ERR_WRONG_PASSWORD: u64 = u64::MAX - 36;
/// [`ACCTOP_PASSWD`]: the account database could not be read or written.
pub const ACCT_ERR_IO: u64 = u64::MAX - 37;
/// [`ACCTOP_PASSWD`]: the request was malformed (lengths past the payload).
pub const ACCT_ERR_BAD_REQUEST: u64 = u64::MAX - 38;

/// [`RANDOM`] on a boot whose generator is not seeded (or with an invalid
/// output buffer). Distinct from `0`, an empty answer: the caller should treat
/// this one as "there is no RNG here".
pub const RANDOM_UNAVAILABLE: u64 = u64::MAX;

/// [`SET_ID`] refused: the calling task isn't root (uid 0). Distinct from the
/// `0` success return.
pub const SET_ID_DENIED: u64 = u64::MAX;

/// [`GET_ID`] with an out-of-range task index. No real packed identity reaches
/// `u64::MAX` (that would be uid = gid = `0xFFFF_FFFF`), so it's an unambiguous
/// sentinel.
pub const GET_ID_ERR: u64 = u64::MAX;

/// [`POWER`] mode: power the machine off.
pub const POWER_OFF: u64 = 0;
/// [`POWER`] mode: halt the CPU (stop, without cutting power).
pub const POWER_HALT: u64 = 1;

/// [`POWER`]'s return for an unrecognized `mode` (the only case it returns at
/// all). Distinct from `0` so a caller can tell "bad mode" from a value.
pub const POWER_BAD_MODE: u64 = u64::MAX;

/// [`NET_RECV`] returned when no frame is currently available (a poll that
/// found the receive ring empty) - distinct from a real length (`u64::MAX`
/// is out of any frame's range) and from the error sentinel.
pub const NET_NO_FRAME: u64 = u64::MAX;

/// [`NET_RECV`] returned for a frame longer than the caller's buffer: the
/// frame is taken off the receive ring and dropped, and what `buf` holds
/// after is unspecified. Distinct from a length (none reaches it), from
/// [`NET_NO_FRAME`] (a frame was taken, so the caller may ask for the next)
/// and from [`NET_ERROR`].
pub const NET_FRAME_CUT: u64 = u64::MAX - 2;

// NET_RECV's three sentinels differ, and none is a length it may answer.
const _: () = assert!(
    NET_NO_FRAME != NET_ERROR && NET_NO_FRAME != NET_FRAME_CUT && NET_ERROR != NET_FRAME_CUT
);
const _: () = assert!(
    NET_NO_FRAME > NET_MAX_FRAME && NET_ERROR > NET_MAX_FRAME && NET_FRAME_CUT > NET_MAX_FRAME
);

/// [`NET_SEND`]/[`NET_RECV`] error sentinel: no NIC installed this boot, the
/// caller isn't [`NET_TASK`], or a bad buffer. Distinct from [`NET_NO_FRAME`].
pub const NET_ERROR: u64 = u64::MAX - 1;

// The `NETOP_*` request protocol clients speak to the network server
// (`netd`, [`NET_TASK`]) over `MSG_CALL`, mirroring the `FSOP_*` shape. A
// request is an op (LE u64) plus op-specific args; the reply is a single
// LE u64 status. The whole protocol stack (ARP/IPv4/ICMP) lives in `netd`;
// clients just name what they want.
//
/// [`NETOP_PING`] request: `[op: u64][target IPv4: u64]` where the target is
/// its 4 octets packed little-endian (`a | b<<8 | c<<16 | d<<24`). `netd`
/// ARP-resolves the target, sends an ICMP echo request, waits for the reply,
/// and replies with one of the `NET_PING_*` status codes below.
pub const NETOP_PING: u64 = 1;

/// [`NETOP_PING`] reply: an ICMP echo reply came back - the host is up.
pub const NET_PING_OK: u64 = 0;
/// [`NETOP_PING`] reply: the target was resolved but no echo reply arrived
/// before the deadline (host down, or dropping ICMP).
pub const NET_PING_TIMEOUT: u64 = 1;
/// [`NETOP_PING`] reply: ARP resolution failed - no host answered for that
/// IP (nothing at that address on the local network).
pub const NET_PING_NO_ARP: u64 = 2;
/// [`NETOP_PING`] reply: no NIC is installed this boot, so nothing can be
/// sent at all.
pub const NET_PING_NO_NIC: u64 = 3;
/// [`NETOP_PING`] reply: this machine has no address yet: `/etc/net` asks
/// for one by DHCP and no lease is held (`docs/roadmap/roadmap-dhcp.md`,
/// D2). Nothing was sent.
pub const NET_PING_NO_ADDRESS: u64 = 4;

/// [`NETOP_RESOLVE`] request: `[op: u64][hostname bytes...]` (the hostname
/// fills the rest of the message, no length prefix - `netd` takes it from
/// the message length). `netd` sends a **DNS A-record query over UDP** to
/// the configured DNS server (`/etc/net`'s `dns`; `10.0.2.3`, QEMU user
/// networking's, with no file), waits for the response, and
/// replies `[status: u64][ipv4: u64]` where a `NET_RESOLVE_OK` status means
/// the four resolved octets are packed little-endian in the second word.
/// The first end-to-end UDP application in the stack.
pub const NETOP_RESOLVE: u64 = 2;

/// [`NETOP_RESOLVE`] reply: resolved - the IPv4 is in the reply's second u64.
pub const NET_RESOLVE_OK: u64 = 0;
/// [`NETOP_RESOLVE`] reply: no DNS response before the deadline.
pub const NET_RESOLVE_TIMEOUT: u64 = 1;
/// [`NETOP_RESOLVE`] reply: the server answered but with no A record (the
/// name doesn't resolve, or an encoding this minimal parser can't read).
pub const NET_RESOLVE_NXDOMAIN: u64 = 2;
/// [`NETOP_RESOLVE`] reply: no NIC this boot.
pub const NET_RESOLVE_NO_NIC: u64 = 3;
/// [`NETOP_RESOLVE`] reply: no address yet ([`NET_PING_NO_ADDRESS`]).
pub const NET_RESOLVE_NO_ADDRESS: u64 = 4;

/// [`NETOP_FETCH`] request: `[op: u64][hostname bytes...]` (same shape as
/// [`NETOP_RESOLVE`]). `netd` resolves the hostname, opens a **client TCP
/// connection** to it on port 80, sends a minimal `GET / HTTP/1.0` request,
/// reads the response, and closes. The reply is `[status: u64][total: u64]
/// [response bytes...]` where `total` is the full response length and the
/// bytes are the response truncated to what fits one message. The first TCP
/// application in the stack.
pub const NETOP_FETCH: u64 = 3;

/// [`NETOP_FETCH`] reply: connected, sent, and read a response.
pub const NET_FETCH_OK: u64 = 0;
/// [`NETOP_FETCH`] reply: no reply progressed before the deadline (SYN or a
/// data segment was never answered).
pub const NET_FETCH_TIMEOUT: u64 = 1;
/// [`NETOP_FETCH`] reply: the peer refused the connection (a TCP RST).
pub const NET_FETCH_REFUSED: u64 = 2;
/// [`NETOP_FETCH`] reply: the hostname didn't resolve, or the next hop
/// (host or gateway) didn't answer ARP.
pub const NET_FETCH_NO_ROUTE: u64 = 3;
/// [`NETOP_FETCH`] reply: no NIC this boot.
pub const NET_FETCH_NO_NIC: u64 = 4;
/// [`NETOP_FETCH`] reply: no address yet ([`NET_PING_NO_ADDRESS`]).
pub const NET_FETCH_NO_ADDRESS: u64 = 5;

/// [`NETOP_RMOUNT`] request (cluster Phase 1c - the remote-mount client):
/// `[op: u64][ip:4][port:2 (LE)][pad:2][NP message...]`. The endpoint is at
/// bytes 8..16 (an IPv4 and a big-... no, a *little*-endian TCP port, padded to
/// a `u64`), and the rest of the message is a verbatim `ninep-abi` NP request
/// (its 48-byte header + payload) that `netd` frames onto a TCP connection to
/// `ip:port` (a machine's 9P export listener, [`ninep_abi::NP_NET_PORT`]), does
/// one request/reply round trip against, and returns the reply body from. The
/// reply to the client is the NP reply body verbatim - `[status: u64][data...]`,
/// exactly the shape a local `MSG_CALL` to `fsd` returns - so the fs-helper
/// layer routes a remote resolution here and is otherwise unchanged. Bounded by
/// [`MSG_MAX_LEN`] both ways, so a remote read/write chunk is inline and small
/// (the client loops, as `cat` already does). Gated by no capability beyond the
/// [`NET_TASK`] send the shell already delegates at spawn.
pub const NETOP_RMOUNT: u64 = 4;

/// [`NETOP_RMOUNT`] byte offset of the endpoint (IPv4 + port) in the request.
pub const NETOP_RMOUNT_ENDPOINT: usize = 8;
/// [`NETOP_RMOUNT`] byte offset where the embedded NP message begins.
pub const NETOP_RMOUNT_MSG: usize = 16;

/// [`NETOP_RUN`] request (cluster Phase 4a - remote execution, the Plan 9 `cpu`
/// model): `[op: u64][ip:4][port:2 LE][pad:2][command line...]` - the same
/// endpoint layout as [`NETOP_RMOUNT`] (reuse [`NETOP_RMOUNT_ENDPOINT`] /
/// [`NETOP_RMOUNT_MSG`]), with the command line (program name + space-separated
/// args) where the NP message would be. `netd` opens a connection to the remote
/// export, sends an `ninep_abi::NP_RUN` frame, and collects the spawned command's
/// output; the reply to the client is the **first** [`MSG_MAX_LEN`]-byte chunk of
/// that output, and the shell pulls the rest with [`NETOP_RUN_MORE`]. `netd`
/// holds the collected output (bounded ~2 KB by the remote's buffer) between the
/// pull calls. The shell's `cpu <host:port> <command>` builtin.
pub const NETOP_RUN: u64 = 5;

/// [`NETOP_RUN`] follow-up: pull the next [`MSG_MAX_LEN`]-byte chunk of the last
/// run's output (request is just `[op: u64]`; only the task that issued the
/// `NETOP_RUN` may pull its output). The reply is the next chunk, or **empty**
/// once the output is exhausted (end of stream). This is the shell-side chunked
/// delivery that lifts `cpu` output past one message; truly unbounded streaming
/// (the remote sending as it produces) is a later refinement - see
/// `docs/roadmap/roadmap-cluster.md`.
pub const NETOP_RUN_MORE: u64 = 6;

// --- Held user keys (step 4 of docs/roadmap/roadmap-user-keys.md, Decision 4) --
//
// `login` derives a user's cluster key from the password and hands it to `netd`,
// which holds it while the user is logged in and (from step 7) signs that
// user's credentials with it. The key never leaves `netd` again. Replies are a
// status word, one of the small `NET_KEY_*` values below (never a code from the
// reserved error band: these answers stay on this machine), then any result.

/// **Hold a key.** Request `[op][uid: u64][seed: 32 bytes]`; reply
/// `[status][handle: u64]`. Accepted ONLY from a sender whose kernel-bound
/// uid (`SENDER_ID`) is 0, so only a root task (`login`, before it drops
/// privileges) can fill the table. A hold REPLACES any key the same task
/// already holds (the boot shell logs in and out in one task, so its owner
/// identity is the same every session), and a full table ([`NET_KEY_MAX`])
/// refuses, never evicts.
pub const NETOP_KEY_HOLD: u64 = 7;
/// **Drop a key by handle.** Request `[op][handle: u64]`; reply `[status]`.
/// Accepted from the task that held it (its packed identity) or from root;
/// anyone else is [`NET_KEY_DENIED`]. The shell sends it at logout.
pub const NETOP_KEY_DROP: u64 = 8;
/// **Drop every key the sender holds.** Request `[op]`; reply
/// `[status][count: u64]`. The login loop sends it before every login prompt,
/// so a logout whose drop was lost cannot carry a key into the next session.
pub const NETOP_KEY_DROP_MINE: u64 = 9;
/// **What is held (diagnostic).** Request `[op]`; reply `[status][n: u64]`
/// then `n` uids as `u64`s. ROOT ONLY. Names uids, never keys; it exists so a
/// test can see the table (`clusterkey held`).
pub const NETOP_KEY_LIST: u64 = 10;

/// **The root has mounted (a notice, `fsd` to `netd`).** Message `[op]`,
/// sent with [`MSG_SEND`], never a call, and never answered. `fsd` sends it
/// each time tree 0 mounts; `netd` takes it from [`FSD_TASK`]'s slot alone,
/// and reads `/etc/net` and `/etc/cluster` again when its own load found
/// nothing mounted. That is the boot whose disk came later, by `mount -a`:
/// a stick passed through to Parallels after the VM started, or plugged into
/// the Pi after boot. Before 2026-11-22 nothing read either file again, and
/// the machine kept the default address and no cluster identity.
pub const NETOP_ROOT_MOUNTED: u64 = 11;

/// Most keys `netd` holds at once. Four logged-in users (or logins) per node.
pub const NET_KEY_MAX: usize = 4;
/// A key-op reply: done.
pub const NET_KEY_OK: u64 = 0;
/// A key-op reply: the sender may not do that (not root, or not the holder).
pub const NET_KEY_DENIED: u64 = 1;
/// [`NETOP_KEY_HOLD`] reply: every slot is taken by a live login.
pub const NET_KEY_FULL: u64 = 2;
/// [`NETOP_KEY_DROP`] reply: no key under that handle.
pub const NET_KEY_NOT_HELD: u64 = 3;
/// A key-op reply: the request was malformed.
pub const NET_KEY_BAD_REQUEST: u64 = 4;

/// [`CON_INFO`] field: the backend kind ([`CON_KIND_*`]).
pub const CON_INFO_KIND: u64 = 0;
/// [`CON_INFO`] field: framebuffer columns (character cells wide).
pub const CON_INFO_COLS: u64 = 1;
/// [`CON_INFO`] field: framebuffer rows (character cells tall).
pub const CON_INFO_ROWS: u64 = 2;

/// [`CON_INFO_KIND`]: no framebuffer - the server forwards text to the
/// kernel's byte-stream console via [`CON_WRITE`] (QEMU's UART path).
pub const CON_KIND_BYTESTREAM: u64 = 0;
/// [`CON_INFO_KIND`]: a framebuffer is present - the server renders
/// glyphs itself via [`FB_BLIT`]/[`FB_SCROLL`]/[`FB_CLEAR`] (Parallels,
/// QEMU `ramfb`).
pub const CON_KIND_FRAMEBUFFER: u64 = 1;

// ---------------------------------------------------------------------
// The filesystem server's request protocol (not syscalls) - messages
// sent to FSD_TASK, normally via MSG_CALL. **v2, fully self-contained**
// (v1 passed raw pointers into the caller's memory, which per-task
// page tables made impossible for the server to dereference): a
// request is a header - the op as a little-endian u64 at offset 0,
// then four little-endian u64 parameters at offsets 8/16/24/32 - 
// followed by the inline payload (path bytes, then data bytes for the
// ops that carry data) starting at FS_REQ_PAYLOAD offset. The reply is
// a status u64 at offset 0 (carrying exactly the old fs_* syscalls'
// return-value semantics: byte counts / real sizes / 0, or NO_FS / an
// FS_ERR_* code / FS_ERROR from the reserved band) followed by the
// inline result payload (directory listings, file data) at offset 8.
// Everything is copied task-to-task by the kernel's message machinery;
// no pointer ever crosses a task boundary. Per-operation payloads are
// capped at FS_DATA_MAX. A call to an empty FSD_TASK slot fails at the
// MSG_CALL layer itself with TASK_ERR_NO_SUCH_TASK - the "no
// filesystem server this boot" case.
// ---------------------------------------------------------------------

/// A request's header size: op + four parameter u64s. The inline
/// payload starts here.
pub const FS_REQ_PAYLOAD: u64 = 40;

/// A reply's header size: the status u64. The inline result payload
/// starts here.
pub const FS_REPLY_PAYLOAD: u64 = 8;

/// The per-operation payload cap, in bytes - one path, one data
/// buffer, or one result may each be at most this long (the historical
/// per-syscall buffer cap, kept as the protocol's own).
pub const FS_DATA_MAX: u64 = 512;

/// params: `(path len, want len)`; payload: path -> status = bytes of
/// listing written to the reply payload (capped at `want len`).
/// Formats each entry as `name\n`/`name/\n`, truncating rather than
/// erroring if the cap is too small.
pub const FSOP_LIST_DIR: u64 = 1;
/// params: `(path len, want len)`; payload: path -> status = the
/// file's *real* size (compare against `want len` to detect
/// truncation); reply payload = the first `min(size, want)` bytes.
pub const FSOP_READ_FILE: u64 = 2;
/// params: `(path len, offset, want len)`; payload: path -> status =
/// bytes copied from the file starting at byte `offset` (`0` once the
/// offset is at/past the end); reply payload = those bytes. The
/// chunked-read primitive the two-step [`SPAWN`] flow is built on.
pub const FSOP_READ_AT: u64 = 3;
/// params: `(path len, data len)`; payload: path ++ data -> status =
/// `0`. Creates a file with exactly the data's contents, or fully
/// overwrites an existing file. Zero-length data is valid
/// (truncate-to-empty).
pub const FSOP_WRITE_FILE: u64 = 4;
/// params: `(path len)`; payload: path -> `0`. Creates an empty
/// directory.
pub const FSOP_MKDIR: u64 = 5;
/// params: `(path len)`; payload: path -> `0`. Removes an empty
/// directory.
pub const FSOP_RMDIR: u64 = 6;
/// params: `(path len)`; payload: path -> `0`. Creates an empty file,
/// or succeeds as a no-op if a file already exists there.
pub const FSOP_TOUCH: u64 = 7;
/// params: `(path len)`; payload: path -> `0`. Removes a file (not a
/// directory - use [`FSOP_RMDIR`] for those).
pub const FSOP_RM: u64 = 8;
/// params: `(src len, dst len)`; payload: src ++ dst -> `0`. Renames
/// or moves `src` to `dst`. An existing `dst` is replaced when both are
/// ordinary files (POSIX `rename`, since 2026-09-02; libc's `rename` relies
/// on it); a directory on either side of an existing name is refused.
pub const FSOP_MV: u64 = 9;
/// no params -> `0` (mounted now), [`MOUNT_ALREADY`] (tree 0 is mounted,
/// or the partition found is already another tree), [`NO_FS`] (a device
/// is present but carries no mountable filesystem), or
/// [`MOUNT_NO_DEVICE`]. Root only. The `mount -a` command whole: when the
/// device the kernel holds (if any) gives no filesystem and no disk
/// filesystem is mounted, the server rescans the USB ports for a stick
/// itself (the [`MOUNT`] syscall, replace set, which only it may call)
/// and tries again; [`MOUNT_NO_DEVICE`] means the rescan found none.
pub const FSOP_MOUNT: u64 = 10;

/// params: `(path len, offset, want)`; payload: path. The bulk sibling
/// of [`FSOP_READ_AT`]: instead of returning the bytes inline (capped
/// at [`FS_DATA_MAX`]), the server reads up to `min(want, `[`SAFECOPY_MAX`]`)`
/// bytes from byte `offset` and [`SAFECOPY`]s them straight into the
/// client's granted buffer (the client must [`GRANT`] a [`GRANT_WRITE`]
/// buffer of at least that size to [`FSD_TASK`] first; `want` is
/// normally the granted buffer's length, so a client can use a buffer
/// smaller than [`SAFECOPY_MAX`] without the server overrunning the
/// grant). status = bytes delivered this chunk (`0` once `offset` is
/// at/past the end). Loop with a rising `offset` to stream a file of
/// any size - the shell's `cat` does exactly this.
pub const FSOP_READ_BULK: u64 = 11;
/// params: `(path len, data len)`; payload: path. The bulk sibling of
/// [`FSOP_WRITE_FILE`]: the data does *not* travel inline. The client
/// [`GRANT`]s a [`GRANT_READ`] buffer holding `data len` (up to
/// [`SAFECOPY_MAX`]) bytes to [`FSD_TASK`]; the server [`SAFECOPY`]s it
/// in, then creates/overwrites the file with exactly those bytes.
/// status = `0` on success, or an `FS_ERR_*` code. Raises the write cap
/// from [`FS_DATA_MAX`] to [`SAFECOPY_MAX`].
pub const FSOP_WRITE_BULK: u64 = 12;
/// params: `(path len, offset, data len)`; payload: path. Writes `data`
/// (granted via [`GRANT_READ`], up to [`SAFECOPY_MAX`]) at byte `offset`
/// within the file, **extending it without rewriting the bytes before
/// `offset`** - the FAT32 offset-write primitive behind streaming `cp`
/// and unbounded `>>`. The client [`GRANT`]s a [`GRANT_READ`] buffer to
/// [`FSD_TASK`] first, exactly like [`FSOP_WRITE_BULK`]. status = `0` on
/// success, or an `FS_ERR_*` code (a write past the current end of file
/// is refused - no sparse gaps). Loop with a rising `offset` to write a
/// file of any size, one chunk at a time.
pub const FSOP_WRITE_AT: u64 = 13;

/// params: `(tree,)` -> status `0` with an inline info block when a
/// filesystem is mounted in that tree, or [`NO_FS`] when nothing is (a bare
/// status reply then; also for a tree past the table). Tree `0` is the root
/// mount, which a client sending no params asks about; the others are the
/// trees a namespace binds (`mount <n> <path>`, `/proc`). The query behind
/// `mount` with no argument (disk-tools arc, milestone 1; every tree since
/// 2026-11-07, tree 0 only before).
/// On success the reply payload (from [`FS_REPLY_PAYLOAD`]) is:
/// `partition_lba: u64` (the volume's first sector), then
/// `capacity_sectors: u64` (the whole disk's 512-byte-sector count), then
/// `flags: u64` (see [`MOUNT_FLAG_ENFORCES_MODES`]), then
/// the format name as ASCII bytes running to the end of the reply
/// (`"FAT32"`/`"exFAT"`/`"ext2"`). The client formats these itself.
///
/// `flags` was added 2026-09-02 so a client can ask whether the mounted
/// filesystem enforces permissions instead of inferring it from the name.
/// The name is a label for a human; a client that branches on it is making
/// a security decision by string comparison, and gets it wrong for the next
/// filesystem that models modes.
pub const FSOP_MOUNT_INFO: u64 = 14;

/// [`FSOP_MOUNT_INFO`] `flags` bit 0: the mounted filesystem records owner
/// and mode, so `fsd` can enforce permissions on it. Derived by the server
/// from the root's `stat`, not from the format name.
///
/// A server that cannot tell (the root would not `stat`) leaves this CLEAR.
/// That is deliberate and is the opposite of what `fsd`'s own internal
/// permission check does with the same uncertainty: an unknown makes the
/// check run (deny more), and makes this flag absent (warn more). Both
/// resolve "I don't know" toward saying so.
pub const MOUNT_FLAG_ENFORCES_MODES: u64 = 1 << 0;
/// no params -> status `0` (was mounted, now dropped) or [`NO_FS`]
/// (nothing was mounted). Drops **every** disk mount, the root (tree 0)
/// and any partition mounts ([`FSOP_MOUNT_AT`]) alike; a fid open on one
/// stays allocated but answers [`NO_FS`] until its owner clunks it, so the disk can be reformatted or a different volume mounted
/// (disk-tools arc, milestone 1; every tree since 2026-10-05, tree 0 only
/// before). The synthetic `/proc` tree stays. A namespace binding to a
/// cleared tree resolves to nothing until a later mount fills that slot,
/// possibly with another partition. The device the kernel holds is untouched - a subsequent
/// [`FSOP_MOUNT`] re-probes and re-mounts it.
pub const FSOP_UNMOUNT: u64 = 15;

/// params: `(sectors,)` -> status `0` (wiped) / [`MOUNT_ALREADY`] (refused:
/// a filesystem is mounted - `unmount` first) / [`MOUNT_NO_DEVICE`] (no block
/// device) / [`FS_ERR_IO`]. Zeroes the disk's first `sectors` 512-byte sectors
/// (clamped to the disk's capacity; `0` means the milestone-2 default,
/// [`ERASE_DEFAULT_SECTORS`]) - enough to destroy the MBR/GPT partition tables
/// and any filesystem metadata living near the start of the disk, so a
/// subsequent [`FSOP_PARTITION`] starts from a clean slate. Refused while a
/// filesystem is mounted (the mount would be reading stale structures). Disk
/// management arc, milestone 2.
pub const FSOP_ERASE: u64 = 16;
/// params: `(type byte,)` -> status `0` / [`MOUNT_ALREADY`] (refused: mounted)
/// / [`MOUNT_NO_DEVICE`] / [`FS_ERR_DISK_FULL`] (disk too small) / [`FS_ERR_IO`].
/// Writes a fresh **MBR** with a single primary partition spanning the disk
/// from LBA [`PARTITION_START_LBA`] to the end, of the given MBR partition
/// **type byte** (e.g. `0x0C` FAT32-LBA, `0x07` exFAT/NTFS, `0x83` Linux) - a
/// type byte of `0` defaults to `0x0C`. Only LBA 0 (the partition table) is
/// written; the partition's contents are left as-is for [`FSOP_FORMAT`] (a
/// later milestone) to lay a filesystem into. GPT is a later step. Refused
/// while mounted. Disk management arc, milestone 2.
pub const FSOP_PARTITION: u64 = 17;

/// params: `(fstype,)` -> status `0` / [`MOUNT_ALREADY`] (refused: mounted)
/// / [`MOUNT_NO_DEVICE`] / [`FS_ERR_NOT_FOUND`] (no partition table - run
/// [`FSOP_PARTITION`] first) / [`FS_ERR_DISK_FULL`] (partition too small for
/// the format) / [`FS_ERROR`] (unsupported `fstype`) / [`FS_ERR_IO`]. Lays a
/// fresh filesystem of type `fstype` ([`FMT_FAT32`]/[`FMT_EXFAT`]/[`FMT_EXT2`])
/// into the disk's first MBR partition - the inverse of the read/write engines
/// (mkfs). Writes the on-disk metadata (for FAT32: the boot sector + FSInfo +
/// their backups, both FATs with their reserved entries, and a zeroed root
/// directory); the partition must already exist ([`FSOP_PARTITION`]). Refused
/// while mounted. Disk management arc, milestone 3. FAT32 first; exFAT/ext2
/// later steps (an unsupported `fstype` returns [`FS_ERROR`]).
pub const FSOP_FORMAT: u64 = 18;

/// `(partition index)` -> the **tree id** (0..) the partition is mounted as, or
/// an error `>= FS_ERR_MIN`: [`NO_FS`] (no such partition, it mounts as no
/// known format, or the root mount, tree 0, is not there yet), [`MOUNT_ALREADY`]
/// (no free mount slot). Mounts the disk's `index`-th partition (from the same
/// MBR/GPT discovery the boot auto-mount uses), so several filesystems can be
/// mounted at once (cluster Phase 0 multi-mount). **A partition is mounted
/// once** (since 2026-10-05): one already mounted returns its existing tree,
/// which may be tree 0, the root mount every task sees as `/`, so the tree is
/// shared, not the caller's own. A new mount never takes tree 0. The caller `bind`s a namespace prefix to the
/// returned tree so paths under it resolve to this mount. Unlike [`FSOP_MOUNT`]
/// (which mounts the first validating partition at tree 0), this selects a
/// specific partition and returns where it landed. A small tree id (0..3) is
/// always well below [`FS_ERR_MIN`], so it can't be mistaken for an error.
pub const FSOP_MOUNT_AT: u64 = 19;

/// [`FSOP_FORMAT`] `fstype` selectors.
pub const FMT_FAT32: u64 = 0;
/// exFAT format (a later milestone-3 step; currently returns [`FS_ERROR`]).
pub const FMT_EXFAT: u64 = 1;
/// ext2 format (a later milestone-3 step; currently returns [`FS_ERROR`]).
pub const FMT_EXT2: u64 = 2;

/// [`FSOP_ERASE`]'s default wipe length when the request passes `0`: 2048
/// sectors (1 MiB at 512 B/sector), the conventional wipe span - it covers
/// the MBR (LBA 0), a GPT primary header + entry array (LBA 1..33), and any
/// filesystem superblock/boot sector at a 1 MiB-aligned partition start.
pub const ERASE_DEFAULT_SECTORS: u64 = 2048;
/// The first sector [`FSOP_PARTITION`] gives its single partition: LBA 2048
/// (1 MiB alignment, the near-universal modern convention that keeps the
/// filesystem aligned to erase blocks / RAID stripes).
pub const PARTITION_START_LBA: u64 = 2048;

// ---------------------------------------------------------------------
// The console server (CON_TASK) no longer has a bespoke protocol. Writing
// the console is a write to the console "file": an `ninep_abi::NP_WRITE_FILE`
// message (inline text as the data), sent to CON_TASK via MSG_CALL - the same
// uniform verb set fsd speaks (cluster Phase 0). cond serves only the console,
// so it ignores the tree/path and renders the data (see the shell's/ulib's
// `con_write`). A call to an empty CON_TASK slot fails at the MSG_CALL layer
// with TASK_ERR_NO_SUCH_TASK - the "no console server this boot" case, which
// clients handle by falling back to the kernel console via PUTC. The old
// `DSPOP_WRITE` op was retired here when cond adopted the verb set.
// ---------------------------------------------------------------------

/// A reserved *sender* sentinel the kernel's supervisor uses to inject a
/// liveness **ping** into a supervised server's mailbox, and the *dest*
/// a server's reply to that ping carries (which the kernel intercepts as
/// the ack - see [`SYSOP_PING`]). Fits `Message.sender`'s `u8` and sits
/// clear of every real task index (`0..NUM_TASKS`), so it can never be
/// mistaken for one. Not a task: [`SENDER_CALL`] gives it for the ping,
/// and a [`MSG_REPLY`] to it is "this task is acking a supervisor ping",
/// returning `0` (a [`MSG_SEND`] to it, the ack until 2026-10-09, now
/// answers [`TASK_ERR_NO_SUCH_TASK`]). A non-server, or a server with no
/// ping outstanding, replying to it is a harmless no-op.
pub const KERNEL_SENDER: u64 = 0xFE;

/// The op the supervisor's liveness ping carries in its message header
/// (offset 0, the same slot `FSOP_*`/`NP_*` verbs occupy). Deliberately well
/// clear of every real server op (which start at 1), so a server that
/// *does* inspect it can fast-path it - though none needs to: a server
/// replies harmlessly to any unknown op, and that reply, addressed to
/// [`KERNEL_SENDER`], is itself the ack. The active half of server
/// supervision (`kernel/src/supervisor.rs`), catching a server stuck
/// `Blocked` forever - which the passive heartbeat (a server observed
/// continuously `Runnable`) structurally can't see.
pub const SYSOP_PING: u64 = 0xFFFF;

/// The largest message [`MSG_SEND`] accepts, in bytes. Raised from the
/// original 64 when per-task page tables landed: the filesystem
/// protocol's requests/replies became fully self-contained (payloads
/// travel *inside* the message, kernel-copied task-to-task) once the
/// server could no longer dereference pointers into a client's
/// now-isolated memory - see the `FSOP_*` protocol section. Sized so
/// one request holds a full path (up to [`FS_DATA_MAX`]... in practice
/// paths are far shorter) plus a full data payload, and one reply
/// holds the status plus a full result.
pub const MSG_MAX_LEN: u64 = 768;

/// How many messages a task's mailbox holds: a place kept for every task
/// and one for the kernel's ping (13), and [`MSG_SHARED_PLACES`] more
/// (`docs/roadmap/roadmap-mailbox.md`). A send is refused with
/// [`MSG_ERR_FULL`] only when taking it would leave fewer free places than
/// the other senders with nothing queued, so a slot with nothing queued is
/// never refused, and one slot can queue at most `1 + MSG_SHARED_PLACES`.
/// The count is the slot's, not the task's: a task can find its slot's
/// place taken by messages it did not send, its slot's earlier occupant's
/// or the request of its own call that was interrupted, still queued until
/// the receiver takes them, and with the shared places taken too it is
/// refused (the review of #542; purging them would cost `sshd` a command's
/// last output, D4 of the plan). A FIFO: messages are taken in the order they
/// were queued, whoever sent them, so once a task is seen to have ended,
/// this many more taken include every one it sent (`sshd` waits on that
/// for a command's last output). The kernel checks the sum at compile time.
pub const MSG_QUEUE_DEPTH: u64 = 17;

/// The places in a mailbox beyond the one kept for each sender, taken by
/// whoever comes first: one producer can queue this many and its own.
pub const MSG_SHARED_PLACES: u64 = 4;

/// [`WAIT`]'s answer when the waited task was killed rather than
/// exiting: `0x100`, one past the largest real exit status.
pub const TASK_KILLED_STATUS: u64 = 0x100;

/// Sentinel `try_read_char` returns when no byte is waiting, or when the
/// caller does not own the keyboard - out of range for any real byte
/// (0-255), so callers can tell the two apart with a single comparison.
pub const NO_CHAR: u64 = u64::MAX;

/// Generic/unknown failure for the `fs_*` syscalls - the fallback when
/// no more specific `FS_ERR_*` code below applies (today that's exactly
/// the argument-validation rejections: a bad `(pointer, length)` pair
/// never reaches the filesystem at all). Every *filesystem* failure now
/// returns one of the specific codes instead - the old
/// "every distinct `fat32::Error` collapses to this one value" gap is
/// closed.
pub const FS_ERROR: u64 = u64::MAX;

/// A second, distinguishable sentinel the `fs_*` syscalls return
/// specifically when there's no mounted filesystem at all this boot
/// (e.g. `make run`'s vvfat disk is FAT16, not FAT32), rather than
/// collapsing into the same generic [`FS_ERROR`] every other failure
/// uses. Added after real user confusion: without this distinction,
/// every disk command failing on `make run` looked identical to a
/// genuinely broken path, and the real cause was only ever visible in
/// the kernel's own boot log. Safe to keep numerically distinct from any
/// real return value: `fs_list_dir`/`fs_read_file` only ever return
/// small byte counts/file sizes, nowhere near `u64::MAX - 1`.
pub const NO_FS: u64 = u64::MAX - 1;

// Specific `fs_*` failure codes - the split of the old single collapsed
// [`FS_ERROR`], one code per cause a caller can meaningfully act on,
// mapped from `fat32::Error` by `kernel/src/syscall.rs::fs_error_code`.
// All live in the same reserved top band as the sentinels above
// (see [`FS_ERR_MIN`]), so every real success value (byte counts, file
// sizes) stays valid - the same safety argument [`NO_FS`] already made.

/// The path (or its parent) doesn't resolve.
pub const FS_ERR_NOT_FOUND: u64 = u64::MAX - 2;
/// The path resolves to a directory where a file was required
/// (`cat`/`rm`/`write` on a directory).
pub const FS_ERR_NOT_A_FILE: u64 = u64::MAX - 3;
/// The path resolves to a file where a directory was required
/// (`ls`/`cd`/`rmdir` on a file).
pub const FS_ERR_NOT_A_DIRECTORY: u64 = u64::MAX - 4;
/// The name doesn't fit this kernel's conservative 8.3 short-name
/// subset (see `fat32.rs::make_short_name`).
pub const FS_ERR_INVALID_NAME: u64 = u64::MAX - 5;
/// An entry with this name already exists.
pub const FS_ERR_ALREADY_EXISTS: u64 = u64::MAX - 6;
/// `rmdir` on a directory that still has entries.
pub const FS_ERR_NOT_EMPTY: u64 = u64::MAX - 7;
/// `rmdir` on the root directory.
pub const FS_ERR_IS_ROOT: u64 = u64::MAX - 8;
/// No free cluster left on the volume.
pub const FS_ERR_DISK_FULL: u64 = u64::MAX - 9;
/// A device-level (virtio-blk) read/write failure - or one of the
/// mount-shape errors that can't actually occur through an
/// already-mounted filesystem, mapped here rather than omitted.
pub const FS_ERR_IO: u64 = u64::MAX - 10;
/// Cluster authentication failed on a remote (9P-over-TCP) operation: the
/// export refused the request's Ed25519 signature (an unauthorized public key,
/// a signature that does not verify, or a user name this machine has no account
/// for), or refused a remote-run because the exporter has `NP_RUN` disabled (the
/// no-exec lever). Surfaces as a remote-mount / `cpu` failure so the shell can
/// say "authentication failed" distinctly from [`NO_FS`] (an unreachable peer).
/// In the `FS_ERR_*` band, so `>= FS_ERR_MIN` treats it as an error like every
/// other. See `docs/roadmap/roadmap-cluster-keys.md`.
///
/// Shipped in v0.10.0 for a shared-key client-nonce MAC, which v0.16.0's flag
/// day deleted; the code and its meaning to a caller are unchanged.
/// (`MAX - 30`: the one free slot left in the `FS_ERR_*` band between
/// [`FS_ERR_READ_ONLY`] at `MAX - 29` and [`FS_ERR_MIN`] at `MAX - 31` - the
/// low offsets are already taken by the `SPAWN_ERR_*`/`MSG_ERR_*` codes.)
pub const FS_ERR_AUTH: u64 = u64::MAX - 30;

// [`SPAWN`]-specific failure codes, in the same reserved band - the
// split of the old collapsed [`SPAWN_ERROR`], mirroring the `FS_ERR_*`
// split. A spawn that fails *reading* the program file returns the
// ordinary `FS_ERR_*` code for what went wrong (e.g.
// [`FS_ERR_NOT_FOUND`]); these three cover the causes the filesystem
// codes can't express.

/// The kernel's spawn staging buffer, in bytes: a program FILE longer
/// than this cannot be staged, and [`SPAWN_STAGE`] refuses the chunk that
/// would cross it. Part of the caller's contract, hence here; the kernel
/// sizes its buffer from this constant. (The other spawn bound, the most
/// a loaded IMAGE may occupy, is the running kernel's to report, not a
/// literal: [`HEAP_INFO_IMAGE_MAX`].)
///
/// 1 MiB since 2026-10-16, 128 KiB before: `/bin/CPP` was 107,648 bytes
/// and grows with DevTools's tree, and built by DevTools's `cc` and `as`
/// it is about 238 KB. The kernel asserts at build time that this is at
/// least the image bound, so a program is refused for its image, not its
/// file, unless its file carries more than about 60 KiB past its image.
pub const SPAWN_STAGING_SIZE: usize = 1024 * 1024;

/// The file was read, but isn't a loadable program (bad ELF header,
/// unsupported relocation, malformed program headers, ...).
pub const SPAWN_ERR_BAD_ELF: u64 = u64::MAX - 11;
/// The program FILE is larger than the kernel's staging buffer
/// ([`SPAWN_STAGING_SIZE`]), or empty - refused outright rather than
/// loaded truncated. (An image too large to MAP is the separate
/// [`SPAWN_ERR_IMAGE_TOO_LARGE`], since 2026-09-13.)
pub const SPAWN_ERR_TOO_LARGE: u64 = u64::MAX - 12;
/// Every task slot already holds a live task.
pub const SPAWN_ERR_NO_FREE_SLOT: u64 = u64::MAX - 13;
/// [`SPAWN`]: every 2 MiB region of the kernel's pool is in use, so there is
/// no memory to load the program into; nothing was loaded and no slot was
/// taken. The pool is the RAM the firmware's map called free, counted at
/// boot (the kernel logs `runtime regions: N`); a region comes back when its
/// task ends, in any order. Since 2026-12-16: until then the kernel never
/// refused, and handed out memory below the free RAM instead.
pub const SPAWN_ERR_NO_MEMORY: u64 = u64::MAX - 47;

// Task-management failure codes, same reserved band. Returned by
// [`KILL`], [`FG`], [`WAIT`], [`MSG_SEND`], [`MSG_CALL`] and [`DELEGATE`],
// and by no other syscall: [`GRANT`] answers [`GRANT_ERR`] for an empty
// slot, and the `TASK_*` queries answer their own sentinels. (The set
// `kernel/src/syscall.rs` returns them from; `libc/include/sys.h` mirrors
// the values and points here for this list rather than restating it.)

/// The index is out of range or the slot holds no task. The one of the
/// three a client of a server can meet, two ways: a `MSG_SEND`/`MSG_CALL`
/// to a slot that held no server this boot, or a `MSG_CALL` that was in
/// flight when the server died. In the second case the caller is woken
/// with this code by the teardown (`tasks::fail_calls_to`) and the
/// supervisor reinstalls the server in that same teardown, before the
/// caller runs again, so there is no "mid-restart" window to wait out.
/// Whether the dead server had already acted on the request is not
/// knowable from this code; a retry repeats any side effect it had.
pub const TASK_ERR_NO_SUCH_TASK: u64 = u64::MAX - 14;
/// The target is one of the permanent slots below the first spawnable
/// one: the boot shell, idle, and the servers (`FSD_TASK`, `CON_TASK`,
/// `NET_TASK`, `ACCOUNT_TASK`). They can't be killed or waited on, and
/// every one but the boot shell can't be foregrounded. Stated as the
/// bound, not a list: the list is what went stale here twice.
pub const TASK_ERR_PROTECTED: u64 = u64::MAX - 15;

/// A [`WAIT`] cut short by Ctrl+C - the waited task keeps running,
/// nothing was collected. In the reserved band like every other
/// non-value result, though it's an outcome more than an error.
pub const WAIT_INTERRUPTED: u64 = u64::MAX - 16;

/// [`MOUNT`]: a filesystem was already mounted - the rescan still ran,
/// but nothing about the mounted filesystem changed.
pub const MOUNT_ALREADY: u64 = u64::MAX - 17;
/// [`MOUNT`]: no mountable USB storage device was found (none
/// attached, activation failed, or its filesystem isn't FAT32 - the
/// kernel log has the specific reason).
pub const MOUNT_NO_DEVICE: u64 = u64::MAX - 18;

/// A [`MSG_RECV`] cut short by Ctrl+C - nothing was received; same
/// escape-hatch semantics as [`WAIT_INTERRUPTED`].
pub const RECV_INTERRUPTED: u64 = u64::MAX - 19;
/// [`MSG_SEND`]: the destination's mailbox is full.
pub const MSG_ERR_FULL: u64 = u64::MAX - 20;
/// [`MSG_SEND`]: the message exceeds [`MSG_MAX_LEN`].
pub const MSG_ERR_TOO_BIG: u64 = u64::MAX - 21;
/// [`MSG_TRY_RECV`]: the mailbox is empty right now.
pub const NO_MSG: u64 = u64::MAX - 22;

/// `BLOCK_*`: no block device has been discovered/installed this boot
/// (nothing attached, or activation failed).
pub const BLOCK_ERR_NO_DEVICE: u64 = u64::MAX - 23;
/// `BLOCK_*`: the device-level read/write itself failed.
pub const BLOCK_ERR_IO: u64 = u64::MAX - 24;
/// `BLOCK_*`: the caller isn't [`FSD_TASK`] (or passed a bad buffer).
/// Only the filesystem server may touch the disk.
pub const BLOCK_ERR_DENIED: u64 = u64::MAX - 25;
/// [`BLOCK_WRITE`], [`BLOCK_PROTECTED`]: the device does not write there,
/// by the driver's own rule (an SD card's firmware partition) or the
/// card's write-protect switch. Nothing was tried and nothing failed,
/// which is what tells it from [`BLOCK_ERR_IO`]; `fsd` answers
/// [`FS_ERR_READ_ONLY`] for it. The kernel's answer to `fsd` alone, never
/// a reply to a client. Reserved 2026-11-11, after `write test hello` in
/// the Pi card's firmware partition said "device I/O error".
pub const BLOCK_ERR_PROTECTED: u64 = u64::MAX - 46;

/// [`GRANT`]: a bad argument - grantee out of range/nonexistent, an
/// invalid direction, a zero/oversized (`> `[`SAFECOPY_MAX`]) length,
/// or a buffer that isn't inside the caller's own region.
pub const GRANT_ERR: u64 = u64::MAX - 26;
/// [`SAFECOPY`]: the copy was refused - no matching grant, the client
/// isn't blocked in a call to the caller, a direction the grant doesn't
/// permit, an out-of-bounds `client offset`/`len`, or a bad local
/// buffer.
pub const SAFECOPY_ERR: u64 = u64::MAX - 27;

/// [`MSG_SEND`]/[`MSG_CALL`]: the send was refused by the IPC capability
/// policy - the calling task's per-slot send-mask doesn't permit reaching
/// the destination (and it isn't an authorized reply to a pending call).
/// The topological half of isolation: a task can only initiate IPC to the
/// endpoints its capabilities allow. In normal operation no legitimate
/// flow hits this (the policy is derived from the real call graph); it's
/// the enforcement backstop against an unauthorized send.
pub const MSG_ERR_DENIED: u64 = u64::MAX - 28;

/// A write op (`FSOP_MKDIR`/`RMDIR`/`TOUCH`/`RM`/`MV`/`WRITE_*`) was
/// refused because the mounted filesystem is read-only. Today only the
/// exFAT arm returns it (read-only support - writes are a later
/// milestone, the same read-first/write-later split FAT32 followed);
/// FAT32 is fully read-write and never does.
pub const FS_ERR_READ_ONLY: u64 = u64::MAX - 29;

/// A metadata write (`FSOP_CHMOD`/`FSOP_CHOWN`) was refused because the
/// mounted filesystem can't model the attribute. Ownership + permission
/// bits are an ext2 concept; FAT32/exFAT/`/proc` return this rather than
/// silently pretending to succeed - the same honest per-filesystem
/// degradation the read side (`stat`'s `mode_valid` byte) already uses.
/// Also `FSOP_PARTITION`'s answer for a GPT disk, which it writes only an
/// MBR over and so refuses until `erase` has cleared the GPT.
pub const FS_ERR_NOT_SUPPORTED: u64 = u64::MAX - 31;

/// **Permission denied**: the caller's uid/gid isn't allowed the requested
/// access to a file by its owner + mode bits. Returned by `fsd`'s permission
/// enforcement (the users/permissions arc, step 3) - on ext2 and, since
/// 2026-11-10, the synthetic `/proc`, the arms that give an owner and mode
/// (FAT32 and exFAT stay unrestricted). Root
/// (uid 0) bypasses the check, so this is only ever a *non-root* refusal.
pub const FS_ERR_PERM: u64 = u64::MAX - 32;

/// **The server has no arm for this verb** - not "the filesystem cannot model
/// it" ([`FS_ERR_NOT_SUPPORTED`]), and emphatically not "no such file". The
/// request was well-formed and the path was fine; the server it reached simply
/// does not implement that request.
///
/// Reserved 2026-09-05, because the absence of it was actively misleading. Both
/// 9P peers - `netd`'s export gateway and `scripts/np9p_server.py` - answered a
/// verb they did not implement with the generic [`FS_ERROR`], which
/// [`crate::FS_ERROR`]'s clients render as *"no such file or directory"*: a
/// message about a path, for a request whose path was correct. That cost a real
/// debugging session once already (a missing `NP_STAT` made `ls /mnt/a` fail
/// while `cat` under the same mount worked, and the symptom sat in the roadmap
/// for days as a guest-side path-resolution bug), and the five fid verbs
/// (`NP_OPEN`/`NP_PREAD`/`NP_PWRITE`/`NP_FSTAT`/`NP_CLUNK`) were then
/// implemented by no export at all, so it was about to cost another. Since
/// 2026-09-12 `netd`'s export serves `NP_OPEN`/`NP_FSTAT`/`NP_CLUNK` on a
/// session, and the code carries a second meaning there: **the verb exists,
/// but not on this kind of connection**. A fid verb on a one-shot connection
/// and `NP_RUN` on a session both answer it. A client cannot tell the two
/// meanings apart from the code, which is why the server's log line, not the
/// status, is what says which; the client messages say both.
///
/// **A server returning this should also log the verb number**, because the
/// code says *that* a verb is missing and cannot say *which*.
pub const FS_ERR_NO_SUCH_VERB: u64 = u64::MAX - 39;

/// **The server is out of room for this**: a budgeted resource on the far side
/// (today: the 9P export's session slots, `ninep_abi::NP_SESSION`) is fully
/// used, and the request was otherwise fine. Not a refusal the caller cannot
/// fix (that is [`MSG_ERR_DENIED`] / [`FS_ERR_PERM`]) and not "no arm for that
/// verb" ([`FS_ERR_NO_SUCH_VERB`]): retry later, or do without.
///
/// Since 2026-09-20 also `netd`'s answer to an identified local client's
/// request of any kind that reaches it while it is inside a `cpu` run: every
/// handler a client would reach (the remote-mount relay, an ICMP ping, a
/// DNS/TCP lookup) is too deep for that re-entrant drain's stack, so it is
/// refused there, before the request's frame is built, rather than faulting
/// the guard page. Only the supervisor's identity-less health ping is
/// serviced from there. Measured across `cat`, `resolve` and `cbig`, see
/// `drain_client_messages`.
///
/// Since 2026-12-02 also `netd`'s answer to a `/net/tcp/clone` by a local
/// task already holding `dialslots::CLONES_PER_TASK` slots: closing one lets
/// it clone again.
///
/// Reserved 2026-09-07 for the session gate. Reserving it moved
/// [`FS_ERR_MIN`] again (the band is contiguous), which is a cross-node
/// agreement: a v0.19.0 node reads `MAX-40` as a success value. It never
/// receives one, because only a session request is ever answered with this and
/// a v0.19.0 node sends none, but the next release note says so anyway.
pub const FS_ERR_BUSY: u64 = u64::MAX - 40;

/// Floor of the reserved error band (with headroom for future codes):
/// **any error-capable syscall's return value `>= FS_ERR_MIN` is an
/// error**, everything below is a real result. The predicate callers
/// actually need, since `fs_read_file`/`fs_list_dir` return arbitrary
/// byte counts on success and can't enumerate every non-error value in
/// a `match`. (Moved down from `MAX-15` when the `TASK_ERR_*` codes
/// consumed the original headroom, then to `MAX-32` for
/// [`FS_ERR_NOT_SUPPORTED`], then `MAX-33` for [`FS_ERR_PERM`], and now `MAX-38`
/// so the `ACCT_ERR_*` codes fit below the filesystem ones instead of colliding
/// with them - safe each time, since
/// both sides of the ABI import this from the same crate and no real success
/// value approaches it either way. `MAX-39` for [`FS_ERR_NO_SUCH_VERB`] - the
/// band was FULL from `MAX-1` to `MAX-38`, with no free slot anywhere in it, so
/// a new code necessarily moves the floor - and `MAX-40` for [`FS_ERR_BUSY`]
/// on 2026-09-07, the latest move.)
///
/// **`libc/include/sys.h` hand-mirrors this value.** It moves down every time a
/// new error code is reserved, and a C program compiled against a stale floor
/// reads the newly reserved codes as ordinary success values - so change both,
/// in the same commit.
///
/// **And both node images, for a code that crosses the wire.**
/// [`FS_ERR_NO_SUCH_VERB`] is the first reserved code a *peer* can receive over
/// 9P/TCP, which makes the floor a CROSS-NODE agreement and not only a
/// cross-language one: a node still built with `FS_ERR_MIN = MAX-38` reads
/// `MAX-39` as a **success** value - a byte count of about 1.8e19 - so "verb
/// not implemented" arrives as a garbage-length read reply rather than an
/// error. Nothing detects that; it is a well-formed wrong answer. What keeps it
/// off the floor today is that `make images-2vm` builds both node images from
/// one tree in one target, which exists for a different reason (per-machine
/// keys) and is load-bearing here too.
///
/// `MAX-41` is [`SPAWN_ERR_IMAGE_TOO_LARGE`] (2026-09-13), a code that
/// never crosses the wire (`cpu` turns any spawn failure into a text
/// line), so that move was the one-line kind: this constant, `sys.h`'s
/// mirror, and `sys.h`'s `FS_ERR_CLIENT` stepping down out of its way.
/// `MAX-42` is [`TASK_ERR_SELF`] (2026-09-19), the same kind: a task
/// syscall's answer to its own caller, never a 9P reply. The pattern
/// each time: the new code takes the floor's old value, and the floor
/// steps down by one, so the band has no holes. `MAX-43` is
/// [`REPLY_STALE`] (2026-10-09), the same kind again: [`MSG_REPLY`]'s
/// answer to the server, with `sys.h`'s mirror and `FS_ERR_CLIENT`
/// stepping down with it. `MAX-44` is [`SPAWN_ERR_STAGING_BUSY`]
/// (2026-10-11), the same kind once more: a staging call's answer to its
/// own caller, never a 9P reply (`cpu` turns it into a text line), with
/// the same two steps in `sys.h`. `MAX-45` is [`FS_ERR_MOUNTS_ONLY`]
/// (2026-11-08), the same kind again: a client's own reading of a
/// server's "not found", never sent by any server. `MAX-46` is
/// [`BLOCK_ERR_PROTECTED`] (2026-11-11), the same kind: the kernel's
/// answer to `fsd`, which turns it into [`FS_ERR_READ_ONLY`] before any
/// client sees it, with the same two steps in `sys.h`. `MAX-47` is
/// [`SPAWN_ERR_NO_MEMORY`] (2026-12-16), the same kind: `SPAWN`'s answer
/// to its own caller, never a 9P reply (`cpu` answers every spawn failure
/// with one generic line), with the same two steps in `sys.h`.
pub const FS_ERR_MIN: u64 = u64::MAX - 48;
/// **Nothing can be made here: the directory is made of mount points
/// only.** A server answered [`FS_ERR_NOT_FOUND`] or
/// [`FS_ERR_NOT_A_DIRECTORY`] for making (or writing into) a path whose
/// directory has a binding below it in the caller's namespace
/// (`ninep_abi::mounts_parent`), and that directory's own server, asked for
/// its stat, has no directory there. So it lists (as `/mnt` lists `boot/`)
/// but is no directory on any server. Synthesized by the client (`ulib`'s
/// `mounts_only`, behind its create and write paths, and the shell's copy
/// behind its redirect), never on the wire. Reserved 2026-11-08, after `write test something` in `/mnt`
/// on the Pi said "no such file or directory" right after `ls` listed it.
pub const FS_ERR_MOUNTS_ONLY: u64 = u64::MAX - 45;
/// The kernel's spawn staging is held by another task, mid-spawn: its first
/// staging call claimed it and its [`SPAWN`] or end has not released it
/// yet. Try again later; nothing of the caller's was staged. A staging call
/// by the owner itself is never refused with this.
pub const SPAWN_ERR_STAGING_BUSY: u64 = u64::MAX - 44;
/// [`MSG_REPLY`]: the call is over (cut short, or its caller dead), so the
/// reply went nowhere. A server that made something for the caller (a fid)
/// should undo it: nobody will learn of it.
pub const REPLY_STALE: u64 = u64::MAX - 43;

/// The program parsed, but its loaded image (code, data and `.bss`
/// together: memory size, not file size) plus the loader's fixed heap,
/// guard page and stack would not fit the one 2MB region slot a task's
/// page tables split - refused rather than mapped aliased (before the
/// bound existed, such a program executed zeros at its own base). The
/// ceiling a caller can act on is [`HEAP_INFO_IMAGE_MAX`]. Distinct from
/// [`SPAWN_ERR_TOO_LARGE`] (the FILE over the staging buffer) so that
/// every spawner, not only a shell that watched its own staging, can
/// tell "shrink the file" from "shrink the static data". Reserved
/// 2026-09-13, moving the floor to `MAX-42`.
pub const SPAWN_ERR_IMAGE_TOO_LARGE: u64 = u64::MAX - 41;

/// The target is the calling task itself. `KILL`ing yourself would free
/// the region the `eret` returns into (witnessed 2026-09-19 as a fault
/// and a second teardown, before the refusal existed); `WAIT`ing on or
/// `MSG_CALL`ing yourself would block for an answer only you could give.
/// Its own code, rather than [`TASK_ERR_PROTECTED`], because that code's
/// one explanation ("the permanent slots") is the wrong one for the slot
/// the caller just named. The shell's error printer is the consumer that
/// tells them apart today; `libc`'s `sys.h` has named all three since
/// 2026-09-20 (pinned by `scripts/check-wire-constants.py`), though its
/// programs only meet [`TASK_ERR_NO_SUCH_TASK`]: the only request path
/// that records a status for them is a `MSG_CALL` to a server slot other
/// than their own. A task ends itself with [`EXIT`]; a shell's `exit`
/// only logs out, so a child shell is ended from outside (Ctrl+C while it
/// holds the keyboard, or `KILL` from its parent). Reserved 2026-09-19,
/// moving the floor to `MAX-43`.
pub const TASK_ERR_SELF: u64 = u64::MAX - 42;

/// **Cross-device move**: `mv`'s source and destination resolved to different
/// namespace targets (two different mounts, or a local path and a remote one),
/// which `NP_MV` cannot express - a rename is one request to one server, and
/// that server can only see one of the two trees.
///
/// Reserved 2026-09-03, after a cross-mount `mv` was found to SILENTLY rename
/// the file in the SOURCE's tree and report success: `ulib::fs_mv` resolved
/// both paths but dispatched on the source's target, handing the server the
/// destination's *string*, which it then interpreted as its own. So
/// `mv /F.TXT /mnt/a/NEW.TXT` produced a local `/NEW.TXT` and exit 0. The
/// comment above that code said a cross-tree move "can't arise yet (a later
/// phase concern)" - true when every binding was tree 0, and false since
/// remote mounts, `/proc` and multi-mount arrived.
///
/// This is POSIX's `EXDEV`. A future `mv` may do the copy-then-delete that
/// Unix `mv` does across filesystems; refusing is the honest floor, and `cp`
/// already works across a mount.
pub const FS_ERR_CROSS_DEVICE: u64 = u64::MAX - 33;

/// Generic failure sentinel for [`SPAWN`] - same bit pattern as
/// [`FS_ERROR`] (a bad ELF, no free task slot, and a disk read failure
/// all collapse to this one value, matching the `fs_*` syscalls' own
/// "one generic failure sentinel" precedent), given its own name since
/// it's a semantically distinct concept even though the value coincides.
/// [`SPAWN`] returns [`NO_FS`] separately when there's no mounted
/// filesystem at all, same as every `fs_*` syscall.
pub const SPAWN_ERROR: u64 = u64::MAX;
