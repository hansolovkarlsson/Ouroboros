# The boot log: the plan

*Asked by Hans on 2026-11-20, before Pi net step 10: "I only have one
serial port to read. We probably need to create a boot log and driver log
functionality so it's possible to download the log files without having a
serial port." It closes `ROADMAP.md`'s open item "A kernel log buffer and
`dmesg`" (the framebuffer section) and the logging row of
`gap-analysis.md`'s "Observability & debugging", both open since before
the Pi.*

## Why

Every board is read today over its serial port, by eye, from a capture on
the Mac (`screenlog.0`). Pi net step 10 puts two boards on one switch, and
the Mac has one serial adapter. A cluster of N boards cannot have N serial
cables, and a board run headless with no cable at all says nothing of its
boot to anyone. On a framebuffer console the case is worse: `cond` clears
the kernel's lines within seconds of the boot (`ROADMAP.md`, the
`MADT: 4 cores` lines not seen on Parallels, 2026-10-12).

What is wanted is the console's output kept by the board itself, readable
from the board, from another node and from the Mac, and kept on the card
for a board that hangs once it is up.

**Done when** a Pi 4 with no serial cable boots, and its whole console
output from the firmware's handoff to the present is read from the Mac
through the 9P export, matching a serial capture of the same boot line for
line; the same is read from a second board through `mount -r`; and after a
hang planted once `fsd` is up, the card read on the Mac holds the boot's
lines up to within a few seconds of the hang.

**What it does not do:** show a board that dies before `fsd` and `netd`
serve. That is the serial port's, or the framebuffer's, and stays so. For
step 10 itself, a second USB-serial adapter on the Mac is the cheaper
answer and the only one for an early hang; this arc is for every boot
after that.

## What is known (read 2026-11-20, from the code)

- **Every byte the console shows after the exit passes one function.**
  `console.rs`'s `with_console` takes the console lock, lifts `cond`'s
  cursor, writes and releases: the kernel's `println!`, the fault
  reporters' `println_force!`, `PUTC`, and `CON_WRITE`, which is how `cond`
  writes for every server and the shell when the console is a byte stream
  (serial, as on the Pi). So one hook there catches the kernel's lines and
  everything userland prints, in the order the console shows them.
- **Except on a framebuffer.** There `cond` draws glyphs itself through
  `FB_BLIT` (`fbdev.rs`); userland's text never passes `with_console`, and
  only the kernel's own lines do. Parallels and a Pi with HDMI and no
  serial console are that case.
- **Before the exit the lines go elsewhere.** `main.rs` logs through
  `uefi::helpers::init()`'s logger, which writes to the firmware's console;
  the kernel's own console is installed only after the exit. Those lines
  (the build, the timer, the image, the console found, the MADT, the
  loader, the GENET declared, about forty on a Pi boot) are the ones most
  wanted after a bad boot.
- **A boot is about 10.5 KB to the login prompt** (boot 50 in
  `screenlog.0`, firmware handoff to `login:`), and grows with each
  command run and each driver line.
- **`/proc` is `fsd`'s synthetic arm** (`programs/servers/fsd/src/proc.rs`),
  each file built from a syscall (`CORE_INFO_UP` for `/proc/cpus`,
  `TASK_STACK_FREE` for `/proc/<n>/stackfree`). A file there is reachable
  everywhere a path is: the shell, `mount -r` from another node, the 9P
  export, and `scripts/np9p_client.py` on the Mac, the foreign observer
  the cluster rigs already use.
- **The HTTP server reads as `nobody`** (`netd`, `As::Anonymous`), so a
  root-only file is not served on port 80, by design (it once served
  `/etc/shadow`).
- **The console echoes what is typed.** A command line, with any argument
  in it, would be in the log. Passwords are not echoed (login, `passwd`),
  so they are not.
- **Each boot is numbered** (`bootid.rs`, the persisted counter, `BOOT_ID`),
  so a file per boot can be named for it.
- **The kernel cannot write a file.** `fsd` owns the disk (`BLOCK_*` answers
  it alone, `make test-mount-gate`); anything put on the card goes through
  `fsd`.

## The design

1. **One ring, filled where the console is written.** A byte ring in kernel
   `.bss`, written by `with_console` under the console lock it already
   takes, so another core's write cannot interleave inside it, and before
   the quiet test (`set_quiet` silences the console, not the record). Each
   write is a copy into the ring and a moving index: no allocation, no
   lock of its own, nothing that can fault.
2. **The lines from before the exit go in too.** The kernel installs its
   own `log::Log` in place of `uefi::helpers`' logger, formatting each
   record once and handing it to the firmware's console and to the ring. The
   ring is a static, so it is there from the first line.
3. **A syscall reads it, from an offset.** `LOG_READ(offset, buf, len)`
   answers bytes from the ring at an absolute offset (bytes written since
   boot) and the current end, or says the offset has been overwritten, so a
   reader can follow it without missing or repeating a byte. Gated to `fsd`,
   which serves it as a file.
4. **`/proc/log`, root-only.** `fsd`'s `/proc` arm serves the ring as a
   file of mode 0400, so it reads like any other: `cat /proc/log` on the
   board, `cat /mnt/b/proc/log` from another node, and
   `np9p_client.py` from the Mac, each as root. Not over HTTP.
5. **A copy on the card that outlives a hang.** `/var/log/boot.<N>` on the
   root, `N` the boot number, appended every few seconds with what the ring
   gained, by `fsd` (which owns the disk and already runs for the whole
   boot) or by a small task of its own (decision D3). A board that hangs
   once it is up leaves its log on the card up to the last flush. The
   oldest files are removed past a count, so the card does not fill.

## Decisions

**Settled by Hans on 2026-12-05: all six as recommended.** The ring is 256
KB with its first 64 KB kept whole; it holds exactly what the console
shows; `fsd` writes the card's copy on a timer; `/proc/log` is root-only;
the framebuffer's userland text is a later step; and the card's copy is in
this arc. What each was weighed against is kept below.

- **D1. The ring's size and shape.** *Recommended:* 256 KB, the first 64 KB
  kept whole (the boot, which a long session would otherwise overwrite)
  and the rest a ring. *Instead:* one plain ring, simpler, where a long
  session loses the boot's lines in memory (the card's copy keeps them).
- **D2. What goes in.** *Recommended:* exactly what the console shows, no
  more, so the log and a serial capture agree line for line, which is the
  check. *Instead:* also a driver level that never reaches the console (a
  verbose GENET or xHCI), which needs levels and a filter, and is a
  separate step if wanted.
- **D3. Who writes the card's copy.** *Recommended:* `fsd`, on a timer in
  its loop: no new server, no new restart rig, and it owns the disk. Its
  cost is that a wedged `fsd` stops the flush, which is also when a disk
  write would fail anyway. *Instead:* a small `logd`, which keeps `fsd`
  unchanged but is a fifth supervised server.
- **D4. Who may read it.** *Recommended:* root only (0400), since it holds
  every command line typed. *Instead:* world-readable, as Linux's
  `dmesg_restrict=0`, and served on port 80.
- **D5. The framebuffer case.** *Recommended:* out of this arc; the ring
  holds the kernel's lines there, and userland's text on a framebuffer is a
  later step (`cond` would copy what it draws through a `CON_LOG` call).
  *Instead:* in this arc, at the cost of a change to `cond`.
- **D6. The card copy in this arc, or after.** *Recommended:* in it: a hung
  board is the case the log exists for. *Instead:* steps 1 to 4 first, the
  card's copy its own arc.

## Steps, each with its check

0. **The ring, on the host.** *Done 2026-12-05.* A pure crate (`logring`)
   holding the ring's logic (it owns its buffer rather than borrowing one,
   so the buffer and the sizes cannot disagree): the write, the kept head
   (D1), the read from an absolute offset, the overwritten answer.
   **Check:** host tests in `make test`, each mutated: a write that wraps,
   a read across the wrap, an offset just overwritten, the head kept past
   a wrap.
1. **The kernel fills it.** *Done 2026-12-05* (`kernel/src/bootlog.rs`).
   The ring in `.bss`, written in `with_console` and by the kernel's own
   logger before the exit (design 1 and 2).
   **Check:** on QEMU, a rig boots and compares the ring with the serial
   transcript from the kernel's first line; controlled with each hook
   removed (the pre-exit lines missing, then the post-exit ones). *As
   built:* no probe program reads the ring, since nothing can until step
   2's syscall; QEMU's monitor dumps it from guest memory (`pmemsave`) at
   the address the kernel prints, `logring` being `repr(C)` for it, so the
   observer is not the kernel's code (`make test-boot-log`). Both controls
   failed it. The first run of the pre-exit control passed the
   byte-for-byte check, anchored on the ring's own first line; it is
   anchored on the capture's now. *On the board* 2026-12-06 (boot 52,
   `main` at `1a1ee78b`): the Pi booted to a login and powered off with no
   fault, the pre-exit lines in the uefi crate's shape on serial
   (`testing-pi4.md` section 6). What the ring holds there waits on step 4.
2. **`LOG_READ` and `/proc/log`.** *Done 2026-12-06.* The syscall, gated to `fsd`, and the
   file, 0400. **Check:** the rig reads `/proc/log` as root and is refused
   as a user, and reads it over the 9P export with `np9p_client.py`, the
   foreign observer, against the transcript; `make test-mount-gate`'s shape
   for the gate (another task's call refused).
   *As built:* `LOG_READ(offset, buf, len, info)` behind `CAP_LOG`, which
   `fsd` alone holds, copies under the console lock and the ring's writer
   flag and writes the end and where to read on from into `info`. Two
   things the plan did not say were found on the way:
   - **The file grows by what is read.** The ring holds what the console
     shows, so `cat /proc/log` on a serial console writes each byte it reads
     back into the ring, and read to its end it never ends. And `cat` reads
     by path, opening nothing, so there is no descriptor to hold an end.
     `fsd` keeps a small view per reader (`logring::view`, keyed by the
     task's packed identity and the uid it reads as): a read at offset 0
     fixes that reader's end. An overwritten stretch reads as one line,
     `[boot log: N bytes overwritten]`, and the reader goes on a marker's
     length past the first byte held: put at that byte exactly, its own
     echoed marker lapped it, and it printed marker after marker (the host
     model found it). Size 0 in a stat, as for Linux's `/proc`.
   - **`DROPPED` is marked in the ring**, `[boot log: N bytes not
     recorded]`, by the next write that gets in: the bytes have no offsets,
     so a count beside them could not say where they were lost.
   `make test-boot-log` now also has `logprobe` (`LOG_READ` from an
   ordinary task, even as root) denied; root's `cat /proc/log` end, by
   count and by the console falling silent at the prompt, printing the
   capture from the kernel's first byte up to its own command line; the
   host's 9P client read it 512 bytes a connection to its 0 and get the
   capture too, and as `guest` be refused; and the ordinary `user` be
   refused both ways. All passed on one core and under `SMP=4`. Three
   controls each failed it: the end not fixed by a read, the gate removed,
   the file 0444. The first was blind at first: a `cat` that never ended
   echoed its echoes, and the count of exit lines it waited for came back
   that way, so the end check now also asks for silence at the prompt.
   *Not run by any rig:* the ring's dropping path and its marker (no rig
   takes the console lock over or faults inside a write), and a gap in the
   file (no boot overflows the ring); the view's half of the gap is
   host-tested.
   *Left open by the review of step 2:* a reader is keyed by task, user
   and fid, so two cluster peers reading by path as the same user share a
   view, and one's read at 0 moves the other's end (`netd` proxies them all
   under its own identity, and the host's client reads each piece on a
   connection of its own, so the connection could not key them). Telling
   them apart needs `netd` to name the session in the request. And a core
   that halts inside a ring write leaves the ring busy for good: fsd asks
   again for a second, yielding between, and every read of `/proc/log`
   then fails. (The review's fix slept a tick between tries; writing step
   3 found that a sleeping `fsd` is pinged by the supervisor and taken for
   wedged eight ticks on, so it yields, running, since 2026-12-06.)
3. **The card's copy.** *Done 2026-12-06*
   (`programs/servers/fsd/src/logcopy.rs`). `/var/log/boot.<N>` appended on
   a timer, the oldest removed past a count (D3, D6). **Check:** on QEMU, a
   boot with a hang planted after `fsd` is up (the restart rigs' way: a
   ping to a TEST-NET address), the image read on the host after: the file
   holds the lines up to the hang, less at most one interval; and a run of
   more boots than the count leaves the count.
   *As built.* `fsd` copies the ring to `/var/log/boot.<N>` on a root that
   has `/var/log`, and only there: the directory is the switch. Written
   into every root, the copy would have put a disk write every two seconds
   into the windows that `test-listing-walk` and `test-spawn-reads` count
   requests in, on `espext2.img`. So `make disk` makes `/var/log` with
   `debugfs` and the other images do not (and so, since step 4 found
   `bootstick` writing a root without it, does the Pi's card), and `fsd` looks
   for it once a root. A pass runs after a reply once 2 s have passed,
   copies at most 32 KB and stops at a busy ring; an idle `fsd` is woken by
   the supervisor's ping, about every 1.3 s, so the copy is at most about
   3.3 s behind. A start replaces the file (root's, 0600), so a restarted
   `fsd` writes again what the ring still holds, and removes every
   `boot.<M>` with `M + 8 <= N`: eight boots are kept. No counter
   (`BOOT_ID_NONE`) keeps `boot.none`. A failed step says so once and the
   copy is off until the root changes; a start says nothing, so its line
   cannot land in another program's output.
   *The review of step 3* (2026-12-07) found two defects and six smaller
   points, all fixed but one. A ring full and printing made a pass write
   markers alone: each marker's disk write let the console overwrite the
   byte the copy went on from. It now goes on 4 KB past it and writes one
   marker a pass. And the root was looked at only at a pass, so an
   `unmount`, `format` and `mount` inside one interval left the copy
   appending to a removed file; it is looked at after every request. Also:
   an old file that will not go no longer stops the copy, the file is made
   root's (ext2 keeps a rewritten file's owner), and the rig waits 400 of
   the guest's ticks rather than 8 s of the wall. Left as a known limit: a
   restarted `fsd` rewrites the file from the ring, so past a wrap the
   bytes the disk had and the ring no longer has are lost from it.
   *The check as run* (`make test-log-copy`) differs from the plan's in two
   places. The power is cut (QEMU stopped, the guest told nothing) rather
   than a server hung: on the disk the two are the same, nothing more is
   written, and the cut is the harsher, since a hung server leaves `fsd`
   copying. And the boots before are staged: the copy's counter is raised
   to 99 in place and `/var/log` given `boot.88` to `boot.99`, a number
   above this boot's, two other names and a stale `boot.100`, so one boot
   (100) checks what nine would. It checks the listing left (eight boots'
   files and the other names), the file root's and 0600, the file the
   serial capture from the kernel's first byte, and a mark echoed 8 s
   before the cut in it. Controls, each failing the rig: the tick not
   called (four checks), the count off by one, a 60 s interval (the mark
   missing). Passed on one core and four.
   *Not run by any rig:* the copy on FAT32 and exFAT roots (the Pi's root
   is ext2), a failing disk, a restarted `fsd` rewriting the file, a ring
   overwritten before its copy (so neither of the review's first two fixes
   is run: no rig wraps the ring, and none reformats a root inside an
   interval with the copy on), and a file left by another owner. `bootstick.py` carries `/etc` and
   `/Users` from the old root, not `/var`, so a re-staged card starts its
   logs afresh.
4. **The board.** *Done 2026-12-07* (boots 53 and 54, `testing-pi4.md`
   section 6). A Pi 4 with no serial cable: `/proc/log` read from the
   Mac through the export, then the same boot with the cable, compared line
   for line. The planted hang, the card read on the Mac.
   *As run.* One boot with both cables in, so the read and the capture are
   the same boot's: the export needs no cable, and the cable is the
   observer. `/proc/log` read from the Mac is the capture from the
   kernel's first byte, byte for byte from the exit on; before the exit the
   two differ only in line breaks, because **the Pi's firmware console
   wraps at 80 columns** and the ring keeps the kernel's lines whole (QEMU's
   does not wrap, so no rig met it). The hang was the power pulled about
   10 s after a mark typed as root, and the card was read through the next
   boot's export rather than in the Mac, whose macOS cannot mount ext2:
   `boot.53` held everything boot 53 printed, the mark and the prompt after
   it, nothing lost; root's and 0600; refused to `guest`, as `/proc/log` is.
   *Found staging the card:* `make bootstick` wrote `ext2part.img` as the
   card's root, which has no `/var/log`, so step 3's copy could not run on
   the board, though its records said `make disk` gave the Pi one. Both now
   write `rootpart.img` (the Makefile's `ROOT_PART`, `ext2part.img` with
   `/var/log`), and `make test-bootstick` checks a written card has it,
   failing with `bootstick` put back on `ext2part.img`.
5. **The records.** *Done 2026-12-07.* `testing-pi4.md` on reading a
   board with no cable, `make-targets.md` for the rigs, `gap-analysis.md`'s
   logging row, `ROADMAP.md`'s `dmesg` item closed with a pointer here,
   `docs/manual.md` for `/proc/log`.
   *As done.* `testing-pi4.md` section 3 has "With no serial cable", and
   Risk 5 a pointer to it. Reading a whole file from the Mac took a loop
   around the client's `read`, written ad hoc on the board; the client has
   a `cat` since (`np9p_client.py <host> <port> cat <path>`), which the
   guide gives and `make test-boot-log`'s export read now runs, so the
   command the guide names has a rig. `make-targets.md` and the manual
   were written with steps 2 to 4.

**Where the arc stands (2026-12-08).** Done. The last part of **Done
when**, the log read from a second board through `mount -r`, was met in Pi
net step 10 on 2026-12-07: board A's `cat /mnt/b/proc/log` printed board
B's log, byte for byte what the Mac read from B over the export
(`testing-pi4.md`, the two-board entry). The rest was already met on the
board: the whole console read from the Mac through the
export, the same as a serial capture of the boot (byte for byte from the
exit; before it with the firmware's 80-column wraps taken out), and after
a power cut once `fsd` was up, the boot's lines on the card, nothing
lost.

## Out of scope

- Log levels, a syslog protocol, sending the log over the network as it is
  written (the reading is pulled, never pushed).
- A board that hangs before `fsd` serves: serial or the framebuffer.
- Userland's text on a framebuffer console (D5, if deferred).
- Rotation by size or age beyond a count of boot files.
