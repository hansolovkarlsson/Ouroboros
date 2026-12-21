# Terminals in the kernel: the plan for SSH step 7

*Asked by Hans on 2026-12-20 ("do step 7, with a plan before code"), as
step 7 of [`roadmap-ssh.md`](roadmap-ssh.md), its D6(b): `ssh -t board`
reaches a shell, through a terminal in the kernel, with no program
changed. That plan said this step is the largest and riskiest, and gets
its own sub-plan before code. This is it. The decisions come first, each
with a recommendation, then the reading they rest on, then the steps.*

**Status: planned 2026-12-20.** Hans settled T1 to T5 as recommended the
same day, in the plan reviewed before this document ("you can start").
The reading below then changed T1's recommendation and added T6 and T7,
and Hans settled those three as recommended the same day.

## What step 7 must do

From `roadmap-ssh.md`'s step 7:
- `ssh -t board` reaches a shell prompt.
- A line typed there runs.
- `more` pages.
- Ctrl-C ends a foreground command.
- A `window-change` is what `CON_INFO` answers.
- The console, terminal 0, behaves exactly as it does today.

## Decisions for Hans

**T1. Output: one kernel ring per terminal, and the console stays cond's.**
*Settled, as revised by the reading (R3 and R4).* The plan reviewed on
the 20th had a session's output sent to `sshd` as the `MSG_CALL`s that go
to `cond` today. The reading found two things that argue against it:
- `PUTC` writes the kernel's console directly, and the shell's banner,
  `args`, `hello`, `pong`, libc and ulib's own fallback use it. Over SSH
  those bytes would land on the board's console, or, sent to `sshd` some
  other way, out of order with the `MSG_CALL`s around them.
  `test-ctermios` checks exactly that order on the console (a CR by
  `PUTC` between two writes through `cond`).
- Every program writing to a session would be a sender in `sshd`'s
  mailbox, which `sshd` must answer, with all that #540 to #543 found
  about a full one.

So instead:
- Each terminal from 1 up has an **output ring in the kernel**. A task on
  one writes into it with `TERM_WRITE`, and `PUTC` from such a task goes
  into the same ring, so the order is one order.
- A full ring **blocks the writer** (a new `WaitReason::TermOutput`) until
  `sshd` drains it with `TERM_READ`. That is a pty's flow control: a
  client that stops reading stops the program, not `sshd`.
- Terminal 0 is unchanged: `MSG_CALL` to `cond`, `PUTC` to the kernel's
  console.
- ulib's `con_write`, the shell's own `con_write` and libc's console
  write ask which terminal they are on once (`TERMINAL`, fixed at spawn,
  so it can be cached) and take one path or the other. A check in `make
  test` refuses a new direct `MSG_CALL` to `CON_TASK` outside those
  three.

*The alternative, as first planned:* `MSG_CALL`s to `sshd`, with `PUTC`
from a session left on the board's console.

**T2. Binding: a child inherits its spawner's terminal, and `sshd` names a
session's terminal for the next `SPAWN` with `TERM_STAGE`.** *Settled.*
`TERM_STAGE` uses the spawn staging, as `CWD_STAGE` does, so it is the
stager's alone and released with the spawn. A spawned program runs at once
on a secondary core, so a terminal set after the `SPAWN` returns would
race the child's first read.

**T3. Hangup: closing a terminal kills every task on it.** *Settled.*
Unix's SIGHUP, with no signals: `TERM_CLOSE`, or `sshd`'s own death, kills
the session's shell and everything it started. Their parents' `WAIT`s
wake as for any kill.

**T4. Line endings: `sshd` turns a bare LF into CR LF on terminal output
(ONLCR).** *Settled.* `cond` already does it on the console, and
`test-ctermios` says so. Programs echo their own input on a terminal, as
they do on the console: the shell's line editor does, and the client is
in raw mode for a `pty-req`.

**T5. A new capability, `CAP_TERM`, held by `sshd` alone, gates
`TERM_OPEN`, `TERM_INPUT`, `TERM_READ`, `TERM_RESIZE` and `TERM_CLOSE`.**
*Settled.* `TERMINAL` and `TERM_WRITE` are every task's: they act only on
the caller's own terminal.

**T6. The session's shell: spawned as the user, with one argument that
says it is already logged in.** *Settled, new from the reading (R5).* The shell runs
`login::login` before its first prompt, whatever started it, and logout
loops back to the login prompt. `sshd` has already authenticated the user
by key and spawns the shell as them, which cannot `SET_ID` to anyone
else. So:
- `sh -l` skips the login, takes its home from the working directory
  `sshd` spawns it in (the user's home, staged by `CWD_STAGE` as for a
  command), sets HOME from it as a login does, and on `logout` or `exit`
  ends the shell, which ends the session. *As built in 7f:* the plan said
  HOME from the environment; `sshd` stages none, and the working
  directory is the one value a login sets HOME from too.
- Only a task that is not task 0 may take that path; the boot shell
  always logs in.

*The alternative:* a second login over SSH, by password, which D5 put
out of the arc.

**T7. `FG` stays inside a terminal.** *Settled, new from the reading (R2).* `FG`
already refuses a caller that is not the keyboard's owner. With
terminals, it also refuses a target on another terminal. Without that, a
session's shell could `fg` a task on the console and take the board's
keyboard from the person at it, or hand its own keyboard to a console
task. The refusal reuses `TASK_ERR_PROTECTED`, as the owner check does.

## The reading, 2026-12-20

From the code at `9bd917ce`. Each answer names where it was read.

**R1. Input has one owner and one queue.**
- `INPUT_OWNER` (`tasks.rs`) is one atomic, and `input_owner()` is read
  in seven places: `poll_keyboard_byte`, `read_keyboard_ahead`,
  `keyboard_key_waiting` and `keyboard_flush_input` in `syscall.rs`;
  `FG`; `interrupt_key_check` and `on_tick` in `tasks.rs`.
- `KBD_QUEUE` (`syscall.rs`) is one `keyseq::KeyQueue` fed from the
  devices by `take_one`, a byte at a time, each judged by
  `interrupt_key_check` under the one owner.
- `PREVIOUS_OWNERS` (the `FG` stack) and `FOREGROUND_COMMAND` are per
  task already, and the stack is rooted at task 0, which never dies.
- `PENDING_KILL` is one value: one Ctrl-C kill pending at a time, carried
  out by `on_tick`. Two terminals' Ctrl-Cs in one tick would lose one, so
  it becomes one per terminal.
- `KBD_RAW` is per task already.

**R2. Task 0 is the terminal's root in four places.** Each becomes "the
terminal's root", which for terminal 0 is still task 0 and for a session
is the shell `sshd` spawned:
- `interrupt_key_check`: with task 0 the owner, Ctrl-C is
  `BootInterrupt`, a byte for the line editor, never a kill.
- the detach and `revert_input_owner_if`: the fallback owner is task 0.
- `on_tick`: task 0's type-ahead is not read ahead.
- `FG`: the owner check is against the one owner. See T7.

**R3. Output from a program never passes through the kernel.**
- `ulib::con_write` is a `MSG_CALL` of `NP_WRITE_FILE` to `CON_TASK`,
  with `PUTC` per byte as its fallback. `write_out(CON_TASK, ..)` ends
  there.
- The shell has its own `con_write` (`programs/shell/src/main.rs`, its
  `putc`), libc has its own (`libc/src/file.c`, the `SYS_MSG_CALL` to
  `CON_TASK`), and ulib resolves the namespace's console to `CON_TASK` in
  five places.
- `CON_TASK` appears outside `cond` in ulib, libc, the shell, `cat`,
  `man`, `args`, `stageprobe`, `hello`, `pong`, `fsd`, `netd` and `sshd`.
  7d reads each: most pass `CON_TASK` as a stdout target, which means
  "the console" and keeps meaning it.

**R4. `PUTC` is used outside the servers by** ulib (the fallback), the
shell (its banner), `args`, `hello`, `pong`, and libc (`file.c`,
`hello.c`, `ctermios.c`).

**R5. The shell always logs in.** `main` runs `login::login` before the
first prompt, and logout restores root and loops (`main.rs`, the outer
loop). See T6.

**R6. A blocked reader is woken by polling.** `WaitReason::Keyboard` and
`KeyWait` are checked in the wake pass (`tasks.rs`, by
`poll_keyboard_byte` and `key_wait_answer`). A terminal's ring is polled
the same way, so a session's key waits at most a tick, as a console key
does. A session's shell is a spawned program and runs on a secondary
(`may_run_on`).

**R7. keyseq's queue takes a source.** `Source::Serial` judges a bare ESC
by the quiet after it, which is right for bytes off the network: a key
split across two TCP segments waits for its rest as a host terminal's
does over serial. Each terminal gets a `KeyQueue` of its own, so one
session's half key never sits in front of another's. The queue holds
`keyseq::QUEUE_LEN` bytes, so `TERM_INPUT` answers how many it took and
`sshd` keeps the rest, and stops granting the client window, until there
is room.

**R8. `CON_INFO` answers fbdev's grid**, fixed at boot. A session's answer
is the size from its `pty-req` and each `window-change`, set by
`TERM_RESIZE`. `CON_INFO_KIND` is byte-stream for a session.

**R9. sshproto refuses `pty-req` and `shell`** (`sshproto/src/lib.rs`,
the channel request arm), and has no `window-change`.

## Steps

The arc's rule: **the rig first**, run against what exists until it fails
for the reason expected, then the code. Each step is its own PR.

**7a. This document.** Done 2026-12-20: Hans settled T1, T6 and T7 on
reading it.

**7b. The rig, `make test-ssh-shell` (`scripts/test-ssh-shell.py`).** One
boot of a copy of the ext2 image, set up as `test-ssh`'s. The Mac's
`ssh -tt` is run under a host pty, so the rig types and reads as a person
would. Checks:
- the prompt appears;
- `echo hi` prints `hi` (a line runs);
- `more` on a long file stops at a page and goes on at a space;
- `readkey spin 600`, then Ctrl-C, gives the prompt back within 5 s and a
  `task N killed` line;
- after the pty is resized, `cwinsz` prints the new size;
- `mkdir` of a path that exists prints its error over SSH (a program that
  writes by `con_write` alone, R3);
- `hello` (a `PUTC` writer, R4) prints in order with the prompt;
- two sessions at once, each reading only its own keys;
- the board's console shows none of a session's output;
- closing the client kills the session's shell (T3);
- `logout` ends the session (T6).

Against today's tree it must fail at the first check, the channel request
refused. Its controls come with the code that passes it.

*Built 2026-12-20, 12 checks.* Run on this branch before any terminal
code, it failed at the first, as expected: the client logged `PTY
allocation request failed on channel 0`. Check 4 first matched `task N
killed`, which is the `KILL` syscall's line; a Ctrl-C prints `Ctrl+C -
foreground task N terminated` (`tasks.rs`, `on_tick`), and the check was
corrected before the run.

**7c. Terminal 0 as a table, with nothing else changed.** The owner, the
root, the pending kill and the queue indexed by terminal, with only
terminal 0 existing, and each task's terminal recorded (always 0). A
small diff judged by the guard rigs alone, so a defect in the move is not
mixed with the new code.

*Done 2026-12-20.* `INPUT_OWNERS` and `PENDING_KILLS`, one a terminal;
`TERMINAL_OF`, its spawner's at `spawn` and 0 at teardown, after the
revert that reads it; `terminal_root` in task 0's four places (R2); the
tick's kill a loop over the marks. `make check-statics` refused the
renames until the multi-core inventory's row E named them. All sixteen
rigs below passed, and `make test`, but not at the first run: under a
host load of 17 (macOS's `mobileassetd` at 98%), `test-ssh`,
`test-ssh-capacity` and `test-sshd-restart` failed on sshd's timeouts and
took up to three times as long. Run on main at a load of 2 to 5 all three
passed (330 s, 196 s, 124 s), and on this branch at the same load again
(333 s, 200 s, 126 s). A failing SSH rig is compared with main at the same
load before it is read as the change's.

**7d. Terminals 1 to `SESSIONS`.** The `TERM_*` syscalls under
`CAP_TERM` (T5), the input rings judged at `TERM_INPUT` (Ctrl-C's one
choke point, per terminal), the output rings and their wait (T1),
`CON_INFO` per terminal (R8), `TERM_STAGE` and inheritance (T2), hangup
(T3), `FG`'s refusal (T7), and `TERMINAL` in ulib, the shell and libc
(T1), with the `make test` check on `CON_TASK`. Each kernel rule gets a
control in the rig, or in a probe where SSH cannot reach it.

**7e. sshproto: `pty-req`, `shell` and `window-change`.** Host-tested,
and the harness run against the Mac's `ssh -tt`.

**7f. `sshd`: a session with a terminal.** `TERM_OPEN` at `pty-req`, the
shell spawned with `sh -l` (T6), the channel's data fed to `TERM_INPUT`,
`TERM_READ` to the channel with ONLCR (T4), `window-change` to
`TERM_RESIZE`, `TERM_CLOSE` at the channel's close. 7b's rig passes, and
each fix gets a mutation control.

**7d to 7f Built (2026-12-20)**, as three commits on one branch, since
7d's runtime cannot be seen before 7f opens a terminal:
- **7d** (`ea60692f`): `kernel/src/terminal.rs` (the openers, roots,
  sizes, root interrupts and one 4 KiB output ring a terminal), the
  `TERM_*` syscalls 83 to 90 under `CAP_TERM`, one key queue a terminal
  (`KBD_QUEUES`, `keyseq`'s `room()` so `TERM_INPUT` takes only what
  fits), hangup, and `TERMINAL` in ulib, the shell, hello, args, pong and
  libc. `scripts/check-console-writes.py`, in `make test`, fails a file
  that calls `CON_TASK` with no mention of `TERMINAL`; controlled by
  hello's `TERMINAL` changed to `SELF`.
- **7e** (`39345076`): sshproto's `Event::Pty`, `Shell` and
  `WindowChange`, four host tests, and the harness's echoing shell, which
  `test-sshproto` now drives with the Mac's `ssh -tt` under a pty:
  prompt, a line, a resize, exit 0. Controlled: `window-change` dropped
  by the engine failed that check alone (`80x24` after the resize).
- **7f**: `sshd` opens a terminal at `pty-req` and spawns `/bin/sh -l`
  on it at `shell` (`TERM_STAGE`, output to `CON_TASK`, which on a
  session's terminal is that terminal); the client's bytes go in by
  `TERM_INPUT`, up to 2 KiB held while the queue is full; the output
  comes out by `TERM_READ` with ONLCR, read at half the ring's room so a
  client that stops reading stops the programs' writes; a session's end
  and `give_up` close its terminal; a shell with no terminal (`ssh -T`)
  is refused with a line and status 1. The shell's `-l` is T6.

**The rig:** `test-ssh-shell` passed 14 of 14 at its first full run. Two
checks were tightened first, since each could pass without the rule it
names: a `fg 0` check for T7 (refused as protected, the next line still
run), and the hangup check now leaves `readkey spin` in the background
and needs the kernel's `terminal N hung up: task M killed`, which sshd's
own kill of the shell does not print. Controls, each failing the check
meant for it and no other: FG's terminal rule removed (the `fg 0` check);
`hang_up` killing nothing (the hangup check); sshd's ONLCR removed (the
`ctermios nl` check: `nl-b\n`, the two PUTC lines, since the shell and
`con_write` send CR LF themselves); a CR added before every LF (five
checks, `\r\r\n`).

**The guard rigs on 7f's tree (2026-12-20)**, in one run at a load of 2
to 5, every one passing: `make test` and `check-picolibc`; `test-kbd-queue`,
`test-kbd-mode`, `test-kbd-cut`, `test-nav-keys`, `test-usb-hub`;
`test-ctermios`, `test-cpoll`, `test-cwinsz`; `test-keyboard-chain`,
`test-call-interrupt`; `test-edit`; `test-smp`; `test-ssh` (197 s),
`test-ssh-capacity` (329 s), `test-sshd-restart` (124 s); and
`test-ssh-shell` (108 s).

**The review of 7d to 7f (`/code-review high`, 2026-12-20)** found three,
each confirmed in the code and fixed in one commit:
- `term_input` stopped at the first byte the key queue had no room for,
  so past 64 bytes of type-ahead a Ctrl-C or Ctrl+\\ sat in sshd's held
  bytes, never judged, while the console's tick judges every byte. With
  the queue full it now judges an interrupt key further on, dropping the
  bytes before it, as the console drops a byte past a full queue.
- A session's background job that had exited, uncollected, held its slot
  for the rest of the boot: `end_task` reset a zombie's terminal, so the
  hangup could not find it, and its user cannot `kill` it. A zombie now
  keeps its terminal until its slot is reused, as it keeps its parent,
  and `hang_up` collects it (`terminal N hung up: task M had exited,
  collected`).
- `term_input` held the queue's `&mut` across `interrupt_key_check`,
  whose detach takes a second one to trim the queue. It now takes the
  queue afresh at each use. Not observable in a rig.

`test-ssh-shell` gained a check for each of the first two (16 checks),
and passed 16 of 16. Controls: with the look past a full queue removed,
the type-ahead check failed (and the session's later checks with it, the
spinner never stopped); with a zombie's terminal reset again, the
collection check failed.

The guard rigs ran again on the fixed tree, every one passing at a load
of 1 to 7; `test-smp` took 903 s against 307 s, the same 149 checks and no
retry, the kernel rebuilt under it by an edit made during its run.
`make test` passed on the final tree.

## The rigs that must pass unchanged

From `docs/testing/make-targets.md`, the rigs that guard the keyboard
path (`roadmap-ssh.md`'s step 0 named the first ten), and the ones that
guard what 7c to 7f touch:
- the keyboard: `test-kbd-queue`, `test-kbd-mode`, `test-kbd-cut`,
  `test-nav-keys`, `test-usb-hub`;
- terminal settings and size: `test-ctermios`, `test-cpoll`,
  `test-cwinsz`;
- ownership and Ctrl-C: `test-keyboard-chain`, `test-call-interrupt`;
- programs that read keys: `test-edit`;
- cores: `test-smp`;
- SSH: `test-ssh`, `test-ssh-capacity`, `test-sshd-restart`;
- and `make test`.

7c runs all of them. 7d to 7f run the ones their change names, and all of
them before the arc's last merge.

## What it leaves for later

- **The board:** step 8 of `roadmap-ssh.md`, run on board A on
  2026-12-21.
- **The records:** step 9, written 2026-12-21, which made the gap
  analysis's "no pty layer" row a partial one.
- **Signals other than Ctrl-C and Ctrl-\\:** there are none on the
  console either.
- **`sftp`:** a subsystem on the same channel, after this.
