# A mailbox no one task can fill: the plan

*Asked by Hans on 2026-12-19, after #541, before SSH's step 6: the
finding of #540's second review that a local flood loses an SSH command's
output. The reading showed it is not `sshd`'s: any task can fill any
server's mailbox. Five decisions for Hans are at the end, each with a
recommendation. No code until they are settled.*

**Status: built 2026-12-19, on QEMU, Parallels and the Pi.** D1 to D5
settled as recommended the same day ("Agree with all five, go ahead").
Steps 0 to 4 are done, the boots on Parallels and the Pi included. Each
step below says what it found.

## Why

Every task's mailbox is one FIFO ring of `MSG_QUEUE_DEPTH` (4) messages
(`tasks.rs`, `Mailbox`). A send to a full one is refused `MSG_ERR_FULL`,
whoever sends it and whatever it is. Every spawned program may send to
the shell, `fsd`, `cond`, `accountd` and `sshd` (`caps_for_slot`), and
`send` needs no privilege. So one program sending as fast as it can keeps
a server's mailbox full, and everyone else's messages to it are refused.

Run on 2026-12-19, `make image` booted with `SMP=4` through
`drive-qemu.py`: `exec /bin/send -s 20 2 x` (a flood of `fsd`, slot 2),
then within its 20 s:

```
# exec /bin/send -s 20 2 x
exec: failed
# ls /
unknown command: ls
# cat /INIT.CFG
unknown command: cat
```

One flooder took the filesystem away from every program: `ulib::fs_call`
returns `FS_ERROR` on a refused call and does not retry (`ulib/src/lib.rs`,
`fs_call`), so a spawn could not read its binary and the shell could not
find `/bin`. The same holds for `sshd`: under three flooders, `ssh ls /`
ended with a status and none of its output (`make test-sshd-restart`,
2026-12-18), its sends refused until `pipe_out` gave up after 150 ticks.

## What the reading found

1. **Calls and plain sends share the ring.** `MSG_CALL` queues its request
   in the same four places as a plain `MSG_SEND` (`send_message`), and is
   refused the same way. A task has at most one call outstanding
   (`CURRENT_CALLS`).
2. **Who is hurt by a refusal.**
   - File operations: `fs_call` fails at once (above). `netd`'s file loads
     retry a full mailbox within a budget (`transient_fs_failure`).
   - Console output: `con_write` calls `cond` and, refused, falls back to
     `PUTC` straight to the kernel's console, so it survives, unrendered.
   - Streams: `pipe_out` and `end_of_stream` retry a full mailbox for 150
     ticks, yielding, then drop the chunk. A pipeline stage's consumer is
     a spawned task, which only its delegated senders can reach; the
     exposed streams are those into a server: a command's output to `sshd`,
     and output relayed through the shell.
   - Calls to `sshd` (`sshkeygen` says it is busy since #540) and
     `accountd` (`passwd`).
3. **The supervisor's ping is dropped on a full mailbox.** `on_tick`
   injects it with `let _ = send_message(...)`. A server blocked mid-call
   for 64 ticks whose mailbox a flood holds full then misses its ping and
   is restarted as wedged after 8 more: a flood can spend a server's three
   restarts.
4. **A dead sender's messages stay queued.** `clear_mailbox` empties the
   dead task's own mailbox only. `sshd` relies on this: a command's last
   output is taken after it exits (`since_end`, #540). So a rule must not
   purge them, and a count kept per sender slot can outlive the sender.
5. **What one queued message costs.** A `Message` is the 768-byte payload,
   the sender, a length and the captured `Cred` (three `u64`, eight
   group ids, two flags): about 840 bytes with padding. Four a mailbox,
   twelve mailboxes: about 40 KB of `.bss` today.
6. **Direct delivery is untouched by any of this.** A send to a task
   blocked in a plain receive is copied straight in and never queued.
   Only a busy receiver's mailbox fills.

## The options

**A. A place kept for every sender.** The ring grows to `NUM_TASKS + 1 +
S` places (every task, the kernel's ping, and `S` shared), and a send is
refused only when taking it would leave fewer free places than there are
other senders with nothing queued. So any sender's first message always
goes in, a call included, the ping included, and beyond its first a
sender uses the shared `S`. FIFO order is kept: it is one ring with an
admission rule, not separate queues. Cost: per-sender counts (13 bytes a
mailbox) and the places: with `S` = 4, 17 places, about 14.3 KB a
mailbox, 171 KB in all, about 131 KB more than today. Throughput for one
producer is 1 + `S` = 5 queued, one more than today's 4.

**B. A place kept for calls only.** Each task's one outstanding call and
the ping get a reserved place; plain sends keep a shared ring of 4. Calls
to `fsd`, `accountd`, `cond` and `sshd` and the ping are never refused,
at about the same memory as A. Streams into a server (`sshd`'s command
output, the shell's relays) are still starved by a flood.

**C. A channel of its own for a stream.** A kernel pipe between a
producer and its reader, so output never touches a mailbox. It is the
largest change (a new object, its lifetime, `pipe_out` and every reader
rewritten) and still leaves calls exposed unless B comes with it.

A covers what B covers and the streams too, at B's cost. C is not needed
once every sender has a place: a stream then always moves, slowly under a
flood but whole.

**What none of them fixes:** a flood still costs CPU, the flooder's and
its victim's, which takes and drops each message (`sshd` drains at most
`MAIL_PASS` a pass for this). Scheduling fairness is out of scope here.

## Decisions for Hans

- **D1. The rule: A** (a place kept for every sender), recommended, over
  B (calls only), or C (kernel pipes).
- **D2. The shared places `S`: 4**, recommended, so one producer can queue
  5, a little more than today, and the ring is 17. Each place fewer saves
  about 840 bytes a mailbox and slows pipelines; more costs the same and is
  unmeasured.
- **D3. Every mailbox the same size**, recommended. Only the seven
  protected slots are reachable by every task, so their mailboxes alone
  could grow (about 77 KB more instead of 131 KB), at the price of two
  mailbox types. The difference is about 54 KB; one type is simpler to
  reason about and to test.
- **D4. Senders counted by slot**, with the kernel's ping as a sender of
  its own, recommended. A dead sender's queued messages keep counting
  until they are taken (finding 4), so a new occupant of its slot may
  find its first place used for a moment: it still has the shared
  places, and gets its own back as the old messages are taken. Purging
  them instead would cost `sshd` a command's last output.

  *The review of #542* pointed out what this costs under a flood, which
  holds the shared places: such a task's first send is refused, and
  `ulib::fs_call` does not retry. The same holds for a task whose call
  was interrupted, its request still queued. Both need a flood and a
  slot reused, or a call interrupted, within the moment the old messages
  wait; the docs now say "slot", not "sender", and the rule is kept.
- **D5. The rule in a pure crate**, recommended: the ring and its
  admission rule host-tested, as `logring` is for the boot log, the kernel
  its one caller. `MSG_QUEUE_DEPTH` becomes the new depth, which `sshd`'s
  `since_end` already reads.

## Steps

Each ends in a check that can fail; the rig first.

0. **The rig, failing on main.** `make test-mailbox-flood`: a FAT32 boot
   with `-smp 4`, logged in as `user`, three `exec /bin/send -s 30 <slot> x`
   at `fsd`, and during them `ls /`, a spawn (`echo hi`), a file written
   and read back, all of which must work. Then the same at `cond`, and
   `passwd`'s call to `accountd`. On main the file checks fail, as above.
   `test-sshd-restart`'s floods check then requires `ls /`'s listing too,
   which fails on main as recorded under SSH step 6.

   *Done.* On main, 4 of 10 failed: `ls`, `echo` and `cat` were `unknown
   command`, and `passwd` found `no account server`. Two flooders at
   `accountd`, not three, and each round's flooders reaped with `wait`:
   an `exec`'d task is a zombie holding its slot until waited for, and
   three more left `passwd` `no free task slot`. Two still fail on main.
   cond is not checked: a console write cond refuses falls back to the
   kernel's `PUTC`, so the text is the same either way and the check
   could not fail.
1. **The crate**: the ring, the per-sender counts and the admission rule,
   with tests that every sender's first message goes in however full the
   ring is with others', that FIFO order holds across senders, that the
   shared places are shared, and that a dead sender's messages are kept.

   *Done:* `mailring`, nine tests, one a 200,000-step walk against a
   model with two flooders. The old rule put back (take a message when
   any place is free) failed five of them.
2. **The kernel**: `Mailbox` becomes the crate's ring, `send_message`
   asks its rule, the ping goes in as the kernel's own sender.
   `check-statics` and the boot on QEMU, Parallels and the Pi, since
   `.bss` grows by about 131 KB; the exact figure is read off the built
   image there.

   *Done on QEMU:* `Mailbox` is `mailring::Ring<Message, 13, 17>`, the
   ping counted as sender 12; `MSG_QUEUE_DEPTH` is 17 and
   `MSG_SHARED_PLACES` 4, their sum checked at compile time; a refused
   send is asked before the message is built, so it copies nothing.
   About 131 KB by the layout (a `Message` is 840 bytes, a ring of 17
   about 14.3 KB). `check-statics` passes (`MAILBOXES` is class C, as
   before).

   *Booted on hardware the same day* (build `ae2aac9c`). Parallels: to
   `shell ready` on four cores with no fault, but with the `.hdd` alone
   no filesystem mounts there, so the flood could not run
   (`testing-parallels.md`). The Pi, board A from its card: to a login
   with no fault, and with three `send -s 20 2 x` flooding `fsd`, all
   three `exec`s started, `ls /` listed the root and `echo` ran
   (`testing-pi4.md` section 6). The SSH command under a flood was not
   run there: the card has no host key.
3. **The rigs**: step 0's passes; `test-sshd-restart`, `test-ssh`,
   `test-keyboard-chain`, the pipeline and restart rigs, which all go
   through mailboxes, rerun.

   *Done.* `test-mailbox-flood` 10 of 10, and 4 of 10 failed on main's
   kernel (the control); `test-sshd-restart` 19 of 19 with the listing
   required, which on main's kernel failed alone (`listing False`,
   18.0 s; 0.5 s with the fix). Rerun and passing: `test-ssh`,
   `test-fsd-restart`, `test-cond-restart`, `test-accountd-restart`,
   `test-call-interrupt`, `test-keyboard-chain`, `test-net-dial`,
   `test-smp`, and `make test`.

   *The review of #542* found six minor things, all fixed the same day:
   two claims of a 4-deep mailbox left in `supervisor.rs` and
   `ROADMAP.md`; "a sender with nothing queued is never refused", which
   holds for a slot and not a task (D4 above); the rig writing
   `/FLOOD.TXT` into the shared `esp.img`, reaping only flooders whose
   lines came out in pairs, and timing its deadline from the last
   flooder; and each queued send building its 840-byte message on the
   kernel stack (`mailring`'s `push_with` and `pop_with` now fill and
   read a place where it lies). After them the rig passes 12 of 12; on
   main's kernel 5 of 12 fail, the fifth because the first flooder makes
   the next two `exec`s fail. `test-sshd-restart` 19 of 19 and `test-ssh`
   30 of 30 rerun on the changed send path.
4. **The records**: `architecture.md`'s IPC section, the syscall ABI doc
   of `MSG_ERR_FULL` (when it can now happen), the CHANGELOG, and
   `roadmap-ssh.md`'s step 6 entry closed. *Done.*

## Out of scope

- CPU fairness under a flood (above).
- Rate-limiting a sender or charging it for refused sends.
- The export's shared owner (`ROADMAP.md`, "A slot cloned through the
  export has no owner"): it is `netd`'s, and separate.
