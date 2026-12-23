# Ouroboros changelog

Historical record of completed milestones, newest first. For
forward-looking plans, see [`ROADMAP.md`](ROADMAP.md); for the
debugging history and lessons behind each decision (what was tried,
what broke, how it was diagnosed), see the debugging postmortems under `docs/postmortems/`; for *how* something
here actually works today, see [`architecture.md`](architecture.md) and
[`processes.md`](processes.md).

## Unreleased

**An address by DHCP (2026-12-22, N1's steps 1 to 4, #554).** A line
`address dhcp` alone in `/etc/net` makes `netd` ask the network for its
address, mask, gateway and DNS server (RFC 2131), renew the lease at T1,
rebind at T2, and start again when it is lost or refused; a file with
any other line beside it is refused whole. Until it holds a lease the
machine has no address and sends nothing from one: `ping`, `resolve`
and `fetch` say "no address yet" (three new result codes beside the old
ones), and a `/net/tcp` connect is refused. A lost lease resets every
connection. Cluster nodes keep fixed addresses, so a node with a cluster
identity that takes a lease is warned of at boot; `clusterkeys` is
unchanged. The message logic is a new pure crate, `dhcp`, host-tested;
`make test-net-dhcp` checks the exchange on QEMU's own DHCP server, the
frames read off the wire by the Mac's `tcpdump`. On QEMU only: the board
on a home router, and the cable followed, are the plan's next steps
([`roadmap/roadmap-dhcp.md`](roadmap/roadmap-dhcp.md)).

## v0.27.0: SSH to the board (2026-12-22)

Forty-four pull requests over three weeks, 2026-12-03 to 2026-12-22, #508
to #551. Mostly the SSH arc
([`roadmap/roadmap-ssh.md`](roadmap/roadmap-ssh.md)), steps 0 to 9:
ChaCha20-Poly1305, the kernel's random generator, the protocol engine
checked against the Mac's own `ssh`, `sshd` as a supervised server, two
sessions with keepalives, and a shell on a terminal in the kernel
([`roadmap/roadmap-terminals.md`](roadmap/roadmap-terminals.md)), run on
board A from the Mac. Before it, in order: the Pi net arc finished (two
boards on one switch, a file fetched whole), the boot log
([`roadmap/roadmap-boot-log.md`](roadmap/roadmap-boot-log.md)) read off
the board and kept on its card, the `/net/tcp` sender's persist timer
([`roadmap/roadmap-persist-timer.md`](roadmap/roadmap-persist-timer.md)),
a slot its owner's, a program's memory given back in any order, and a
mailbox no one task can fill
([`roadmap/roadmap-mailbox.md`](roadmap/roadmap-mailbox.md)). **No wire
flag day**: the cluster's request format is unchanged, and a v0.26.0 node
and a v0.27.0 node mount each other's disks as before. The days' records
are in `docs/work-journal/`, one file a day.

**SSH on the Pi, from the Mac (2026-12-21, SSH's step 8).** Board A,
from the Mac's own `ssh`: `sshkeygen` made the host key on the board's
console, and a user whose key was in `~/.ssh/authorized_keys` ran
commands, then a shell with `ssh -t`: a line, `more`, Ctrl-C, a resized
window, `edit` saving a file, and `logout`. A session left idle ten
minutes still answered. With the cable pulled the session ended, and a
new one was served once it was back. OpenSSH warns that the key exchange
is not post-quantum: `curve25519-sha256`, as chosen. The record is
`testing-pi4.md`'s of that day. Two findings: a session that `netd`
closed ended with no line saying why, now fixed (`sshd: connection
ended: cut off at netd`, when a connection's status reads `Reset`), and
`netd`
gives a `/net/tcp` connection up after about 2 s of retransmits, so a
cable out that long with data in flight ends it before the keepalives
would.

**A shell over SSH, on a terminal of the session's own (2026-12-20,
SSH's step 7).** `ssh -t` now gets a shell. The kernel has terminals
beside the console: two, one for each SSH session, each with its own
keyboard queue, its own size, its own output and its own Ctrl-C. `sshd`
opens one when the client asks for a terminal, runs `sh -l` on it,
logged in already as the user, and carries the client's keys in and the
terminal's output out. A program needs no change to run there: the
keyboard, the console and Ctrl-C it reaches are its terminal's, and so
is the size that `more` and `edit` read, which follows the client's
window. `fg` refuses a task on another terminal. When a session ends,
whatever still runs on its terminal is ended too, and the console says
so (`terminal N hung up: task M killed`). The console, terminal 0, is
unchanged. Eight new syscalls: `TERMINAL` and `TERM_WRITE`, which every
program reaches through `ulib`, and `TERM_OPEN` to `TERM_STAGE`, which
are `sshd`'s alone. `sshproto` takes
`pty-req`, `shell` and `window-change`. `make test-ssh-shell` runs the
Mac's `ssh -tt` under a pty against QEMU, 16 checks, two sessions at
once among them.

**`sshd` serves two sessions, and gives up on a client that is gone
(2026-12-19).** It served one connection at a time, so a second `ssh`
waited behind the first and was dropped by `netd` after 12 s. Now two
sessions run at once, and a third connection is told "too many
connections" (OpenSSH prints `Received disconnect ...: 12: too many
connections`) and closed; while `sshd` waits to read a new host key, a
connection is told that instead. A client quiet for 60 s is asked whether it is
there with OpenSSH's own keepalive request, and one that answers none of
three is closed and its command ended: a laptop that sleeps or a cable
pulled no longer holds a session for good. `netd` has eight `/net/tcp`
slots, up from three, so `sshd`'s listener and sessions leave room for
`dial`, `serve` and mounts. A new syscall, `SPAWNED_ID`, answers the
identity of the task a `spawn` started, which `sshd` and `netd`'s remote
execution use, so a command that ends at once can never be confused with
the next task to take its slot. `make test-ssh-capacity` is the rig.

**No one program can fill a server's mailbox (2026-12-19).** A mailbox
held four messages and refused anyone once full, and every program may
send to the servers, so one program sending as fast as it could took the
filesystem from every other: `ls`, `cat` and every program's start
failed while it ran, `passwd` found no account server, and an `ssh`
command lost its output. A mailbox now keeps a place for every task and
for the kernel's ping, with four more shared: a task's first message
is refused only in the rare case that its slot's place still holds an
earlier occupant's message or an interrupted call's request and the
shared places are taken, and one task can queue five. Order is
unchanged, first in first out across senders. The rule is the new
`mailring` crate, tested on the host; the kernel's mailboxes take about
131 KB more. `make test-mailbox-flood` floods `fsd` and `accountd` while
files, programs and `passwd` must work.

**A port is one listener's, and below 1024 root's (2026-12-18).** `netd`
took an `announce` of any port: a second listener on a port in use, or
one on 80 or 564, where `netd` itself serves, and an inbound connection
went to the first listener found, ahead of `netd`'s own. A local program
could take `sshd`'s connections, or the cluster export's. Now an
`announce` of a port in use, of 80 or 564, or of 0 is refused, and one
below 1024 is root's alone, as on Unix. `serve` says why it was refused.
The rule is `dialslots::may_announce`, tested on the host.

**`sshd` is a server, there after every boot (2026-12-18, SSH's step
5).** It loads from the ESP into its own protected slot, 6, and the kernel
restarts it after a fault or a hang, as it does the other servers. Five
slots are still free for programs. It listens once there is a host key:
on a machine with none it says so and waits, and `sshkeygen` tells it when
one is made, printing its answer (`sshd: listening on 22`). Without a key
it holds none of `netd`'s three connection slots. With no random generator
(Parallels) it says there is no SSH this boot. `make test-sshd-restart`
faults it and hangs it on request, and checks it serves the Mac's `ssh`
after each.

**A command over SSH, on QEMU (2026-12-17, SSH's step 4).** Two new
programs. `sshkeygen` makes the machine's host key,
`/etc/ssh/host_ed25519`, from `RANDOM`, root's alone, and prints its
public line for `known_hosts`. It refuses where `RANDOM` cannot answer or
`/etc` has no modes. `sshd`, run by root with `/net` mounted, serves SSH
on port 22, one connection at a time: a user logs in with a key from
`~/.ssh/authorized_keys` and runs one command, whose output and exit
status come back. The file, `.ssh` and the home directory must each be
the user's or root's and writable by no one else, so no key is honoured
on FAT32. A client that stops reading for 2 s or more with output
waiting has its command ended, status 255 and a line saying why, rather
than output lost silently. `make test-ssh` boots the ext2 image and runs the Mac's `ssh`
against it: commands run as the user, 72 KB and 256 KiB byte for byte,
a stalled client, a command that faults at once, and four logins
refused. Not yet: an interactive shell, a program's
console output at the client, more than one connection, and `sshd` as a
supervised server.

**SSH's protocol, on the Mac first (2026-12-17, SSH's step 3).** A new
pure crate, `sshproto`, with no heap and no I/O: the server side of SSH.
It speaks one of each: `curve25519-sha256` key exchange with strict key
exchange (the Terrapin fix), an `ssh-ed25519` host key,
chacha20-poly1305@openssh.com, login by Ed25519 key only, and one
session running one command, with its output, input, exit status and
the window both ways. A host harness serves it on `127.0.0.1`, and
`make test-sshproto` (also run by `make test`) runs the Mac's own `ssh`
against it: a command, its exit status, 4 MiB out with the client
rekeying mid-stream, and 1 MiB in. It also checks that a changed host
key, a key not authorised, a byte flipped in transit and a packet
slipped into the key exchange are each refused. That run is also the
first check of `chachapoly`'s SSH cipher against a client that is not
ours. Nothing on the board runs it yet: `sshd` is step 4.

**Random numbers from the kernel, on the Pi too (2026-12-16, SSH's step
2).** The `RANDOM` syscall used to answer only on QEMU with a virtio-rng.
It now answers from a ChaCha20 generator in the kernel, seeded at boot from
the firmware's RNG, which the Pi has, and from a virtio-rng where there is
one. The boot log says `random: seeded from ...`, or `random: NOT SEEDED`
on Parallels, where `RANDOM` still answers unavailable. Password salts and
`clusterkey new` use it. New probe `/bin/randprobe` and rig
`make test-random`.

**ChaCha20 and Poly1305 (2026-12-16, SSH's step 1).** A new pure crate,
`chachapoly`, with no heap: ChaCha20, Poly1305, RFC 8439's AEAD, and
chacha20-poly1305@openssh.com, the cipher SSH will speak. Its test
vectors are RFC 8439's own and OpenSSL's answers, and `make test`
recomputes them all with OpenSSL. Nothing calls the crate yet: the
kernel's random generator (step 2) and SSH will.

**A program's memory comes from free RAM and is given back in any order
(2026-12-16, found in SSH's step 0).** Each spawned program takes one
2 MiB region. The kernel used to hand them out with a cursor moving down
from the top of RAM: it took a region back only if it was the most recent
one, leaked it otherwise, and never refused. On QEMU its first region
already lay over the firmware's runtime memory, and enough programs
ending out of order walked it into the kernel's own image; the new rig
halted the old kernel after 27 rounds. Now the kernel counts, at boot,
every 2 MiB the firmware's memory map called free (`runtime regions: N`
in the boot log), a program takes the highest free one, any program's
end gives its region back, and when none is free the spawn is refused
with a new error, `SPAWN_ERR_NO_MEMORY` (the shell: "no memory free to
load a program into"). New rig: `make test-spawn-memory`.

**A paused reader keeps its connection (2026-12-14 and 15, the persist
timer, #530).** A `/net/tcp` connection now sends no more than its peer's
window, and when the window is 0 it waits and asks: a probe after 1 s,
then 2, 4, 8, 16 and every 30 s, until the peer has room again. Before,
it sent regardless, counted a shut window as loss, and cut the connection
about 2 s into a reader's pause, telling it nothing. A reader that answers
no probe for six in a row, or keeps its window shut five minutes, is
given up on. That give-up, and the two older ones (data unacknowledged
after eight tries, our FIN unanswered), now send a RST at the sequence
number the reader expects, so the far end reads `Reset` at once instead
of waiting out 10 s of silence; the idle reap's close still sends none.
A connection waiting on its reader's window is no longer reaped as idle.
Closing, a connection resends its FIN before any RST, and once its FIN
is acknowledged waits 10 s for the peer's and acknowledges it, where it
used to cut the slot at once. A connection reset under a sleeping client
keeps its slot until the client has read `Reset`, closed it or exited.
New rig: `make test-dial-persist`, whose reader is the script itself,
holding the window shut, dying, never acknowledging, teasing the window
open by a byte and losing a FIN, on purpose; thirteen controls.
`dialprobe` gained `pour`. On a Pi 4 against the Mac, a reader paused a
minute received every byte of 1 MiB, and a reader cut off by pulling the
Mac's cable was given up on in 3 min 14 s.

**A reset connection says so, and the Mac's client knows which board it
dialled (2026-12-14, #528).** A `/net/tcp` connection whose bytes did not end
with the peer's FIN (the peer's RST, `netd` giving up on it, the idle reap
under a live client) now reads `Reset` on its `status`, not `Closed`;
`dial` answers it with a line and exit 1, where it used to exit 0
with a short file. `make test-dial-download` gained a reset case.
`np9p_client.py` now expects the key of the node at the address it
dials, so reading board B no longer needs `--peer=node-b`. The roadmap
gained "Networking, after the Pi net arc": DHCP, names, the clock, the
second NICs, WiFi and the rest, in a recommended order.

**A file onto the board, whole, and the Pi net arc done (2026-12-08 to
2026-12-12, Pi net steps 10b and 11, #525).** The board fetches a file from
a Mac on the switch whole: 4 MiB through `dial ... | wc`, counted exactly,
and 960 KiB through `dial ... > file`, byte for byte against the Mac's
copy. Before, the same 4 MiB download kept 969 bytes and `dial` exited 0:
a `/net/tcp` connection advertised a window of 64240 bytes over a
768-byte buffer, `netd` dropped what did not fit, and `dial` gave up
after 200 empty polls. Now a `/net/tcp` connection advertises the room
it has, room under half the buffer as 0, sends a window update when a
read frees room, and resends it while its peer may have missed it,
since `netd`'s own server has no persist timer; `dial` gives up only on
10 s of silence, with a line and exit 1. New rig: `make
test-dial-download`, and `make test-net-dial`'s check 11. With step 11's
records, the Pi net arc is done: the board's GENET carries the cluster,
and SSH (Pi item 5) is unblocked.

**Two Pi boards on one switch (2026-12-07 and 2026-12-08, Pi net step
10, #523).** A board now reads, mounts and runs commands on another. Board
A, on boot 56 then 57, mounted board B with `mount -r`, read a file whole and
B's boot log (byte for byte what the Mac reads from B), and ran `ls` on B
with `cpu`; with A's key taken out of B's `authorized`, B refused A, and
served it again once the line was back. The Mac's `np9p_client.py` was
served by both, and refused by both with a key neither holds. It needed
the cards, not the wire: a client finds the key it accepts on a reply by
the address it dials, and the dev `authorized` named the nodes at QEMU's
`10.0.2.x`. `make bootstick ... CARRY=0 CLUSTER_NODE=node-b
CLUSTER_NET=board` now builds a board's root with the peers at
`192.168.77.x` and its `/etc/net`; `make` refuses the two names from the
environment, and `bootstick`, `make stick` and `make sdcard` refuse them
with the old `/etc` kept. This also met the boot log's last clause, a
second board reading the log through `mount -r`.

**The boot log's records, and a whole-file read for the Mac (2026-12-07,
boot-log step 5).** `testing-pi4.md` says how to read a board with no
serial cable: `cat /proc/log` on the board, `np9p_client.py ... cat
/proc/log` from the Mac, `/var/log/boot.<N>` off the card after a hang.
The client's `cat` is new, written so the guide names one command and not
a loop; `make test-boot-log` reads the export with it. `gap-analysis.md`'s
logging row is partial, and `ROADMAP.md`'s `dmesg` item is closed. The arc
is done but for a second board reading the log with `mount -r`, which waits
on Pi net step 10.

**The boot log read off the Pi, and kept on its card (2026-12-07, boot-log
step 4).** On the board, boot 53, `/proc/log` read from the Mac over the
export is the serial capture byte for byte from the exit on; before it the
two differ only in line breaks, since the Pi's firmware console wraps at 80
columns and the ring keeps the kernel's lines whole. With the power pulled
10 s after a mark, the next boot served `/var/log/boot.53` holding all
boot 53 printed. Staging the card found that `make bootstick` wrote a root
with no `/var/log`, so the copy could not have run on a card: it now writes
the same root as `make disk`, and `make test-bootstick` checks for it.

**The boot log is kept on the disk (2026-12-06, boot-log step 3).** On a
root that has `/var/log`, `fsd` copies the kernel's ring to
`/var/log/boot.<N>`, `N` the boot's number, every 2 s while there is new
output, so a board that hangs or loses power leaves its log on the card,
about 3.3 s short at most. The directory is the switch: `make disk`, the
Pi's layout, makes it (and, since step 4, `make bootstick`'s card: until
then the card's root had no `/var/log`), and the test images do not, since a copy's writes
would land in the rigs that count the disk's requests. Eight boots' files
are kept. `make test-log-copy` raises a copy's counter, stages what eight
earlier boots and three other names would leave, cuts the power 8 s after
a mark and reads the root on the host; three controls each failed it.
Writing it found that the busy wait step 2's review added to `/proc/log`
slept, and a sleeping `fsd` is taken for wedged once the supervisor's ping
goes unread: the wait now yields.

**The boot log is a file: `/proc/log` (2026-12-06, boot-log step 2).**
Root reads everything the console showed since the kernel's first line
with `cat /proc/log`, on the board, through `mount -r` on another node, or
from the Mac with `np9p_client.py`; an ordinary user is refused (0400). A
new syscall, `LOG_READ`, copies the ring from an absolute offset, and only
`fsd` may call it (`CAP_LOG`). Two things made the file more than a copy.
The log grows by what a reader on the console prints, so read to its end
`cat` never ended: each reader's end is now fixed by its read at offset 0
(`logring::view`, keyed by task and user, since `cat` reads by path and
holds no descriptor). And a stretch the ring overwrote reads as one line,
`[boot log: N bytes overwritten]`; bytes the ring itself turned away are
marked in it as `[boot log: N bytes not recorded]`. `make test-boot-log`
checks the file on the console, over the export and as a user, and the
gate with a new probe, `logprobe`; three controls each failed it, one only
after the end check was made to need the console silent at the prompt.

**The kernel keeps its console output in a ring (2026-12-05, boot-log step
1).** Every byte the console is given, from the kernel's first log line to
the present, is kept in a 256 KB ring in `.bss` (`kernel/src/bootlog.rs`),
its first 64 KB, the boot, never overwritten. After the exit it is written
where the console is, in `with_console`, whether the console shows the
line or not; before it, by the kernel's own logger, which replaces the
uefi crate's in the same line format and writes each line to the
firmware's console and the ring. Nothing reads it yet but the rig: `make
test-boot-log` dumps it with QEMU's monitor at the address the kernel
prints and compares it, byte for byte, with the serial capture from the
kernel's first line (5544 bytes on one core, 6552 on four). Controlled with
each hook removed; the first run of one control passed the comparison,
which was anchored on the ring's own first line, so it is anchored on the
capture's. Reading it from the board, `LOG_READ` and `/proc/log`, is step 2.

**The boot log's ring, as a crate tested on the host (2026-12-05, boot-log
step 0).** Hans settled the boot log's six decisions as recommended
(`docs/roadmap/roadmap-boot-log.md`), and its first step is the `logring`
crate: the first 64 KB the console shows kept whole, the rest a ring of
the latest, read by an absolute offset that says when the bytes asked for
were overwritten and where the held ones start again. `make test` runs its
11 tests, one against a model over every write length and read chunk; nine
mutations, one for each rule, each turned tests red. Two mutations first
hung the tests instead: a follower sent round forever, and a read whose
step copied nothing. The helper now fails when it does not reach the end,
and a read stops at a step that copies nothing, which under the console
lock would otherwise have been a spin. Nothing calls it yet; the kernel's
ring is step 1.

**A clone read's status is the bytes it delivered (2026-12-04).** A read
of `/net/tcp/clone` with `NP_READ` or `NP_READ_AT` answered the number's
whole length as its status, where ninep-abi gives those verbs the bytes
delivered, so a read into one byte was told it got two. They now answer
the bytes delivered; `NP_READ_FILE`, whose status is the real size, is
unchanged. Raised by the review of #511. `dialprobe share` reads `clone`
at 0 into one byte, and `make test-net-dial` requires 1 (controlled:
netd answering the length for every verb answered 2 and failed it).

**`cat /net/tcp/clone` takes one slot, not one a read (2026-12-04).**
`cat` reads with a rising offset until a read answers 0. netd ignored a
clone read's offset, so the second read cloned a second slot and the third
was refused as the task's share. A clone read with `NP_READ` or
`NP_READ_AT` past offset 0 now answers 0, end of file, and allocates
nothing; `NP_READ_FILE` has no offset and clones as before. `dialprobe
share` reads at offset 2 first, and `make test-net-dial` requires 0
(controlled: netd without the check answered 2 and failed it, and the share
check with it, the stray slot counting against the share).

**netd's TCP client slot rules are a crate of their own, tested on the host
(2026-11-30, #508).** When a slot of the `/net/tcp` table, the remote-mount table
or the held sessions is freed, what a closed slot does with a segment, what
a client's `close` does, and when `connect` or `announce` may be written,
are now the `dialslots` crate, moved out of `netd` with no change in
behaviour. Reviews two to five of #504 each found a defect in the previous
round's repair to exactly these lines, and `make test-net-dial` reaches
only some of their states. `make test` runs the crate's 18 tests, which
walk every state with every flag; eleven mutations, one for each rule,
each turned a named test red.

**A `/net/tcp` slot is its owner's (2026-12-01, #509).** A slot a local program
clones belongs to that task, by its packed identity (`SENDER_TASK`). netd
answers any other task's `ctl`, `data`, `status` or `listen` on it as not
found, and closes it, as the owner's own `close` would, whatever its
state, once the owner is gone: at the top of netd's next pass, so before
the next message netd answers (with nothing in flight netd sleeps until a
message, a frame or the supervisor's health ping wakes it). Three defects close with it:
a `serve` that died while listening held its slot for the boot; a client
killed after its peer closed held its slot 12 s; and the idle reap handed a
silent client's number (`dial ... | more` waiting on a key) to the next
clone, whose connection the first client's late `data` and `close` then
reached. The idle reap no longer frees a slot a live task holds. A client
stale across a `netd` restart no longer reaches the new owner of its old
number either. Slots cloned through the export stay unowned and keep the
idle reap: the export's callers are told apart by nothing yet. The rules
are `dialslots`' (26 host tests; ten mutations, each caught), and `make
test-net-dial` checks the owner cases on a boot with `dialprobe hold |
dialprobe other`.
Then, from the review of #509: a dead `serve`'s listener is closed before
its other slots, so an accepted connection `listen` never handed out is
reset with it whatever its slot number (before, one below the listener's
was sent a FIN or freed silently); and **one task clones at most two
slots** (`dialslots::CLONES_PER_TASK`), its third clone answered
`FS_ERR_BUSY`, since a live owner's slots are no longer reaped idle and a
program that cloned all three and slept kept every `dial`, `serve` and
export caller out until it exited. A listener's accepted connections do
not count against it, and the export is not limited. `make test-net-dial`
checks it with `dialprobe share` (netd without the limit failed it). And
an accepted connection `listen` has not handed out is held by no task: its
peer decides when it goes quiet, so it keeps the idle reap it had before
the owner, where held it let peers that sent a few bytes fill the table
for as long as a slow `serve` lived (the second review of #509). Last, a
held slot with nothing in it, never connected or closed and read dry, is
freed by the idle reap after all: kept, two sleeping programs held the
table. The owner keeps its old task from reaching the number's next one,
and a slot with bytes unread stays its owner's. The rig's silent client is
now a real connection with bytes unread, and a new case checks an empty
one freed while its owner lives (each case failed by its own mutation).
The third review: an accept is not a clone, handed out or not (counted, a
`serve` that took one connection was refused a clone to dial out; checked
by `dialprobe accept`, which a netd counting it failed), and a `listen`
read whose reply went stale puts the connection it handed out back as
pending (traced, not run). Not closed: a sleeping program can still hold
a slot whose peer left bytes unread, and a program's own late `close` can
reach its next clone of a number the idle reap freed (`docs/ROADMAP.md`).
The fourth review: a `data` write to a slot its client has closed is
refused (written to, it never sent its FIN and held a slot past the clone
limit), and every held slot has a backstop, `dialslots::HELD_IDLE_TICKS`,
five minutes: past it the idle reap frees it whatever it holds, so a slot
with a byte unread, a `serve`'s accepts included, no longer stays for its
program's life. A client stalled longer loses the rest of its answer, the
cost Hans chose. The rig's probes sleep in the kernel's ticks as well as
wall time: on a loaded host even 40 s of wall time came under netd's
600-tick idle period. The fifth review: a `data` write to a slot the idle
reap closed under a live client is refused too (`dialslots::may_write`:
its bytes went out after the FIN), and the backstop is documented as
counting quiet only, so a `serve` that keeps its accepts busy still holds
the table (`docs/ROADMAP.md`). The sixth review: a `clone` or `listen` read
with no room for the number is refused before anything is allocated or
handed out (answered, it held a slot its task could not name; checked by
`dialprobe share`, which a netd without the refusal failed), `dial` and
`serve` tell a clone refused for the task's share or a full table from a
missing mount, and the tick's length is one constant,
`syscall_abi::TICK_MS`, which the kernel's timer and `dialprobe` read.

## v0.26.0: the Pi 4 on the network (2026-11-30)

Seventy-five pull requests over two weeks, 2026-11-09 to 2026-11-23, #432
to #506. Mostly the Pi network arc
([`roadmap/roadmap-pi-net.md`](roadmap/roadmap-pi-net.md)), steps 1 to 9:
the on-board GENET found from ACPI, a driver host-tested against a model,
transmit, receive, the address from `/etc/net`, and the receive interrupt,
with the board as the only foreign observer. Step 10, two boards on one
switch, is open. Beside it, a `cpu` run that ends with its connection, its
caller, its command and its user; every task's stack measured by the
kernel; `fsd` restartable again; and `netd` answering while it waits and
under a flood. **No wire flag day**: the request format is unchanged. A
`cpu` run's caller is now probed by TCP keepalive, which a v0.25.0 `netd`
does not answer, so a run from a v0.25.0 node to a v0.26.0 node is
expected to end after thirty quiet seconds (by reading; no rig runs it).
The days' records are in `docs/work-journal/`, one file a day.

**A failed `dial` or `serve` no longer blocks the next one (2026-11-23,
#504, #505).** `dial` and `serve` gave their `/net/tcp` connection back
only when they succeeded. Three failed `dial`s refused every `dial` for
12 s, and three `serve`s that timed out refused every `dial` and `serve`
until reboot. Both now give it back on every failure. `netd` also keeps a
connection's number until its client closes it, so a client closing late
can no longer close someone else's new connection. A connection that sent
its request and closed before `serve` asked for it is handed out, request
and all. A client reconnecting from the same port is accepted, and a stale
copy of its first SYN is not. `make test-net-dial` plays the far host on
the wire.

**A node answers new connections that arrive while it waits (2026-11-22,
#503).** While `netd` waited for an answer of its own (a `ping`, an
address lookup, a DNS query, a `fetch`), it dropped every TCP frame that
was not that answer, so a connection opened in that time went unanswered.
It keeps them now and handles them once the wait is over.

**A disk mounted after boot gives `netd` its address and identity
(2026-11-22).** With a USB stick passed through to Parallels after the VM
started, or plugged into a Pi after boot, `mount -a` mounts it, but
`netd` had already looked for `/etc/net` and `/etc/cluster` with nothing
mounted, and kept the default address and no cluster identity until the
next boot. `fsd` now tells `netd` when the root mounts, and `netd` reads
both files again and says so.

**A node answers ping (2026-11-19).** `netd` replies to an ICMP echo
request for its own address, so `ping` from the Mac reaches the Pi and
one node of the cluster can ping another. Before, it could send pings
and answered none. A request that is damaged, a fragment, for another
address or a broadcast, or from a source no reply should go to is
dropped. `make test-echo-reply` plays the other host on the wire.

**A node stays reachable while it waits (2026-11-20).** While `netd`
waited for an answer of its own (a `ping`, an address lookup, a DNS
query, a `fetch`), it threw away every other frame, so for up to a
second or so it answered neither ARP nor ping. It answers both now,
whatever it is waiting for.

**An address is four numbers of at most three digits, everywhere
(2026-11-19, #490).** `mount -r`, `cpu` and `ping` refuse a part such
as `0001` that they used to take, as `/etc/net` and
`/etc/cluster/authorized` always did; one parser, the new `netaddr`
crate, now reads every dotted address. `netd`'s own copy took any
number of digits and wrapped, so `18446744073709551617.0.0.1` was
`1.0.0.1`, and a `/net/tcp` `connect` port of `18446744073709551696`
was port 80; both are refused now.

**A boot whose timer frequency is unusable stops and says so
(2026-11-19, #488).** The kernel reads the generic timer's counter
frequency once, logs it (the Pi 4's is 54 MHz, QEMU's 62.5 MHz), and
uses that value on every core. Below 1 MHz the boot stops before
leaving the firmware, with a line that stays on the screen, where
before the first division by it ended the boot with no explanation.

**The Pi's network survives a cable pulled and put back (2026-11-19,
#487).** The link is asked once a second for as long as the board is
up. A link that goes down refuses sends until it is back, and one that
returns, at any speed, sets the MAC again at it; before, a cable
pulled after the boot left the board with the old speed and nothing
passing, or never noticed. If the PHY stops answering, the asking
slows to once a minute until it reads again. Checked on the board with
two pulls and `curl` after each.

**The Pi logs what its link agreed about pause (2026-11-18, #485).**
The link line now says what each end advertises of flow control, what
that agrees, and what the MAC does. On the board: this end offers none,
the switch both kinds, so none is agreed, which is what the MAC does
since #480.

**`NET_RECV` never answers a length past the caller's buffer
(2026-11-18, #482). An ABI change.** A frame longer than the buffer is
taken off the receive ring, dropped, and answered with a new sentinel,
`NET_FRAME_CUT`; every other answer is at most the buffer's length, so a
caller may index its buffer by it. Before, the frame's own length came
back and only `netd`'s clamp stood between it and a read past the
buffer. It holds for virtio-net and the Pi's GENET alike, and
`make test-net-flood` checks it.

**`netd` lives through a flood of frames (2026-11-18, #481).** On the
Pi a 15 s UDP flood from another machine had `netd` called wedged,
restarted three times and given up on for the boot, leaving the board
with no network server: its receive loop took frames for as long as any
waited and never came back to wait. A pass now takes at most 64 frames,
and the supervisor counts a return to `NET_WAIT` as progress when the
pass took a frame or a message, so a `netd` spinning on nothing is still
restarted. The same flood on the board after the fix: HTTP answered
before and after, no restart, over 720,000 frames taken. New:
`make test-net-flood`.

**The Pi's Ethernet sends no PAUSE frames from a ring nobody drains
(2026-11-17, #480).** With the receive ring full, before `netd` runs or
after it is given up on, the MAC asked the other end to stop sending,
about 30 times a second, for as long as the board was up (10,365 in six
minutes on the board). The driver now has the MAC ignore pause in both
directions, as Linux does for a direction not negotiated; a full ring
drops what arrives and asks nothing of the network. Whether the PHY's
default advertisement offers pause has not been read.

**A cable plugged in after boot is found (2026-11-17, #479).** The Pi's
link was asked again only when it sent a frame, and nothing sends
unprompted, so a cable plugged in after the boot's 5 s wait left the
board unreachable until someone typed a network command on it. Its
wait now asks the link once a second while the MAC is off.

**`netd`'s load waits by the clock (2026-11-17, #477).** The retries
for `/etc/cluster` and `/etc/net` while the disk mounts used
`NET_WAIT(40)` as a sleep, and since #475 that returns at once with a
message or frame waiting, so a command typed during the boot could
spend the 2 s budget in a moment and leave the machine without its
cluster identity or address. The budget is now 2 s of time slept, and
a boot whose load retried says so.

**The Pi's Ethernet takes its receive interrupt (2026-11-16, #475).**
Step 9 of `docs/roadmap/roadmap-pi-net.md`. `netd` is woken by the
GENET's interrupt (INTID 189, from the firmware's `_CRS`), in place of
the 20 ms poll, which stays behind it. The interrupt's ack masks and
clears receive done, and `NET_WAIT` unmasks it just before `netd`
blocks, as Linux's driver does; cleared alone the device raised it
again for frames already in the ring, 302 interrupts for 257 frames on
the board. At 256 frames a boot now says how many interrupts it took
(133 to 194 over the last three boots, none dropped), and the GIC's line
for the NIC says the SPI is level-triggered and what the firmware had
left. **`NET_WAIT` now returns at once when a frame or message is
already waiting.** It had blocked without asking, so a frame that beat
`netd` to the wait cost a tick; on QEMU, 100 HTTP fetches took 0.25 s
where they took 2.78 s, and this holds for virtio-net too. A consequence:
`load_auth`'s retry loops, which call `NET_WAIT(40)` as a sleep, now
spend their budget in a moment on a busy wire (open, in the plan).

**fsd is restartable again, and every supervised server's restart is
tested (2026-11-16, #473, #474).** On every boot of the Pi in the log
the loader had said `FSD.BIN - image too large to keep for crash
recovery`: fsd, 197 KB, did not fit its 192 KB slot, so a fault in the
filesystem server would have left it dead for the boot. The supervisor
keeps the images in one arena now, each at its own size, and the end
of every `make esp` checks the built images against it. New:
`make test-fsd-restart`, `test-cond-restart` and `test-accountd-restart`
(one script, `scripts/test-server-restart.py`), each a QEMU boot that
faults and then spins its server and checks that the kernel restarts it
and a fresh one answers; with `test-server-children` for netd, all four
supervised servers are covered.

**The transmit ring counts its descriptors from 0 (2026-11-16, #472).**
The Pi's transmit path took its descriptor from the consumer index's low
byte, as U-Boot does, which the board had shown wrong for receive; it
worked only because the firmware left the index at 0. Read on the board:
the index can be written (U-Boot's comment says it cannot), and with it
at 10 the device took descriptor 0, so the driver now counts from 0. A
control with the old rule put back timed out on the first send. The
kernel's boot warning for an index off a multiple of 256 is gone, having
rested on a claim that control refuted.

**A machine's network address comes from `/etc/net` (2026-11-15, #470).**
Step 8 of `docs/roadmap/roadmap-pi-net.md`. `netd` reads its address,
mask, gateway and DNS server from `/etc/net`, lines of `key value`
(`address` and `mask` required, `gateway` and `dns` optional), and says
at every boot what it uses and where it came from. With no file it uses
QEMU user networking's values, as it always did, so nothing changes on
QEMU. A file with a line it does not understand is refused whole, with
the line named, and the defaults are used. `ping` of an address off the
machine's subnet now goes by way of the gateway, where before it asked
the wire for the far address and could not be answered. On the Pi 4 the
file was written at the shell and the board came up and answered at the
address it named. New: the `netconf` crate, and `make test-net-config`.

**The Pi's Ethernet receives (2026-11-15, #469).**
Step 7 of `docs/roadmap/roadmap-pi-net.md`. The MAC's receiver is on
once there is a link, and `NET_RECV` returns frames, polled on the tick.
On the board, over one cable to a Mac: `ping` of the Mac answers, the
board's HTTP server served 241 files that came back equal to their
staged copies, and 1500 transfers of one file equal to each other, with
more than 131072 frames received and none dropped. The first boot
received nothing: the driver looked for each frame in the descriptor
named by the device's producer index, and the device fills the ring
from descriptor 0, the two ten apart as the firmware had left the
index. `netd` still answers no ping from another machine, and the
receive interrupt is step 9. At boot the driver now says the two
indexes the firmware left, and its counts of frames received and
dropped at 256 and at each 65536.

**#465 ran on the board (2026-11-15, #468).** The stop's line printed
(`made quiet in 13 us`, both DMAs stopped), four pings put four equal
frames on the wire, and a boot of about 14 minutes ended in a `shutdown`
with no fault.

**The Pi's first frame was seen on the wire, whole (2026-11-14, #466).**
The check step 6 of `docs/roadmap/roadmap-pi-net.md` still owed, run on
the code #463 merged: over one cable from the Pi to a USB Ethernet
adapter on the Mac, `tcpdump` showed one ARP request from the board's
MAC address, 60 bytes, the 42 `netd` built and the device's padding, and
the adapter counted no input error. Nothing in the tree changed for it
but the records. The receiver is still off, so `ping` on the Pi still
gets no answer; receiving is step 7.

**Every register write of the Pi's Ethernet driver has its barrier, and a stop that works says so (2026-11-14, #465).**
The `dsb sy` that orders a frame's bytes before the write that hands
them to the device was one inline instruction in `send_frame`. It is now
in `genet_write32`, a function of fixed instructions that every register
write of the driver's bus goes through, and `make check-xhci-barriers`
(part of `make test`) finds it in the built kernel beside the xHCI's
two. At boot, `genet: made quiet in N us: ...` says how long stopping
the device took and what its two DMA status registers read afterwards;
before, a stop that worked printed nothing. Built and checked on the
host and on QEMU, where no such device exists; not yet run on a board.
On QEMU and Parallels nothing changes.

**The Pi's Ethernet sends a frame; it does not yet receive (2026-11-13, #463).**
Step 6 of `docs/roadmap/roadmap-pi-net.md`. With a link, the kernel turns
the MAC's transmitter on and `NET_SEND` sends through it, from one
transmit buffer mapped non-cacheable like the receive area. The receiver
stays off until step 7, so `ping` on the Pi still gets no answer. The
board ran steps 2 and 5 the same day and both passed: one GENET v5, the
board's own MAC address, one PHY whose link follows the cable, and the
SD card mounting on the shared discovery rule. On the board the device
took its first frame (`genet: first frame sent`); whether the frame
reached the wire whole has not been seen yet, and the plan's step 6 says
how it will be. The PHY's log line is now two, the first saying what the
firmware left in it. On QEMU and Parallels nothing changes but one more
line at boot, how the transmit buffer walks.

**The kernel brings the Pi's Ethernet up and reads its link; nothing is sent yet (2026-11-13, #457).**
Step 5 of `docs/roadmap/roadmap-pi-net.md`, built and not yet run on a
board. `kernel/src/genetnic.rs` takes the one GENET the ACPI tables
declare, makes it quiet, resets and sets it up through the `genet` crate,
sets up its PHY and logs the link, and installs it as the second arm of
`nic::Nic`, polled, so `NET_MAC` answers. The MAC's transmitter and
receiver stay off: sending is step 6 and receiving step 7. Its receive
buffers are a half-megabyte static mapped non-cacheable where the firmware
says DMA is not coherent, and a line on every boot says how they really
walk. `acpi::declared` and `amlscan::Transports::one` are now the one way a
device is found by its `_HID`, for the SD card's EMMC2 as well, and the
kernel's list of mapped devices grew from five to seven so the SD
controller and the Ethernet each have a slot of their own. On QEMU and
Parallels no GENET is declared and no register is touched, which
`make test-netdump` holds.

**The Pi's PHY is set up as U-Boot sets it up, and its real speed is read (2026-11-13, #456).**
Step 4b of `docs/roadmap/roadmap-pi-net.md`, Hans's answer to decision D7.
For the board's Broadcom BCM54210E and no other PHY, `genet::phy::setup`
writes the RGMII clock delays U-Boot's driver writes and resets the PHY,
and `link_resolved` reads the speed the PHY settled on, where the
advertisements name only the best both ends could do. On the host, like
the rest of the crate; the kernel calls none of it yet.

**The Pi's Ethernet driver exists on the host: reset, the rings, a frame each way, the link (2026-11-13, #455).**
Step 4 of `docs/roadmap/roadmap-pi-net.md`. The `genet` crate gains
`mac.rs` and `phy.rs`: the device made quiet, reset and set up as U-Boot's
driver does it, one frame sent, one received, and the link's speed read
from the PHY. None of it touches memory or hardware; it runs over the `Bus`
the scan uses, against a model of the device. Nothing in the kernel calls
it yet (step 5). It departs from U-Boot where U-Boot trusts what a
firmware may have left or the device may say, and each departure has a
test. A DMA turned off is polled until it says it stopped, as Linux does,
and no ring is set up under one that has not. Every constant is cited to its line in U-Boot `v2024.10` or Linux
`v6.6`. Reading those sources again found that U-Boot also configures the
PHY's clock delays, which the plan had not known: decision D7.

**The network device is an enum, `nic.rs`, with virtio-net its one arm (2026-11-13, #454).**
Step 3 of `docs/roadmap/roadmap-pi-net.md`, and no change in behaviour. The
`NET_*` syscalls, the tick's wake check and the receive interrupt reach the
device through `nic::Nic`, as the disks are reached through
`block::BlockDevice`, so the Pi's GENET driver can arrive as a second arm
with `netd` and the syscalls unchanged. The frame bound the syscalls check
has a name in the ABI, `NET_MAX_FRAME`, and is the same for every device.
The file's module doc states what an arm owes its callers.

**A read-only scan of the Pi 4's Ethernet, under `\NETDUMP` (2026-11-12, #452).**
Step 2 of `docs/roadmap/roadmap-pi-net.md`, built and not yet run on a
board. With the flag file at the boot partition's root the kernel logs,
before the exit, the GENET the ACPI tables declare and, with exactly one,
nine of its registers (the version, the MAC address the firmware left,
whether it is running at that point, before the exit) and every PHY that answers on its MDIO bus.
The scan is the first piece of a new pure crate, `genet`, written over a
`Bus` trait so it runs on the host against a model of the device: no QEMU
machine has one. `make test-netdump` holds the other half on QEMU: where no
GENET is declared the scan touches no register.

**The Pi 4's Ethernet is read from its ACPI tables, and networking on the Pi has a plan (2026-11-12, #451).**
Hans chose the on-board NIC, Broadcom GENET v5, over a USB adapter, which
becomes a later item. The plan is `docs/roadmap/roadmap-pi-net.md`. No QEMU
machine models GENET (`raspi4b` leaves its range unimplemented and does not
boot this kernel), so the driver's logic will be a pure crate tested on the
host against a model, with the board as the only foreign observer. Step 1
is in: `amlscan` reads a third `_CRS` method shape, a buffer named inside
the method and returned, which is how the Pi's DSDT declares `ETH0`
(`_HID "BCM6E4E"`), and gives its registers at `0xFD580000`, 64 KB, and
INTID 189 from the board's dumped table. No kernel code calls it yet.

**A `cpu` run from another node can take more than five seconds, and ends when its caller is gone (2026-11-12, #449).**
Two defects, one found while repairing the other. The one on the ledger (the
review of #437): a caller that vanished with no FIN and no RST, a machine
switched off, left its command running on the executing machine for good,
because a run's connection was exempt from the idle reap. `netd` now probes
a quiet run's caller every five seconds with a TCP keepalive; a live
caller's answers keep the connection, and one silent for thirty seconds is
reaped, which ends the command. `netd`'s own dial side answers a probe,
which it did not. The one found: the export did not acknowledge a run's
request until its reply, which is held until the command ends. A
dispatching `netd` retransmits an unacknowledged request eight times and
then closes its side without a word, so any run from another node that took
longer than about four and a half seconds had its caller told "cpu: remote
run failed" while the command ran on with nobody to answer to (5.9 s,
measured on main). No rig ran one that long between two guests, and a host
client's TCP retransmits for minutes. The export acknowledges a run's
request at once now. `make test-run-silent` (new) holds a run open from the
host for 45 s, and on the two-node pair checks node B keeps its run, reads
the probes and their answers from a capture, kills node B's QEMU outright,
and requires the command gone from node A. The review of #449 added three
things: data sent again is acknowledged again on both sides, so one lost ACK
does not bring the failure back; the time `netd` spends deaf in a
synchronous client request is not counted as a caller's silence, since a
probe's answer swallowed there would end a live caller's run (by reading;
no rig shows it); and a run
keeps `netd`'s loop on its own timer. Left as it is: a dispatching `netd`
gives a run up after thirty seconds without output, and a run's output
comes only at its end; it then closes with a FIN, and the command is ended
at once.

**A restarted server's children end with it (2026-11-12, #448).**
`netd` kills a `cpu` run's command when the run's connection goes, from a
table a crash or a wedge takes whole. The supervisor then restarted `netd`
and left every running command behind, holding a task slot with nothing to
answer to (the review of #437). The fresh `netd` cannot find them: it has no
record and cannot name its predecessor. The kernel can: it keeps every
task's parent by identity, and a slot's generation stands until the slot is
filled again. `supervisor::restart`, which all three teardown paths call,
now ends the last occupant's direct children first, whether or not a fresh
server comes up. A child on another core is ended by that core, and one the
kernel is about to return into is ended at this core's next entry.
`make test-server-children` (new) boots a `netd` built to fault or spin on
request and grades three rounds of it, on one core and on four. A task such
a child spawned is not ended: the kernel ends no tree.

**A `cpu` run ends when its command has, and `netd` never waits for it (2026-11-12, #447).**
On the executing machine a run ended on the command's own empty
end-of-stream message, at which `netd` called a blocking `WAIT`. Two
defects sat in that (the review of #437). A command that sent an empty
message mid-run stopped `netd`'s whole event loop until it exited. And a
command that never sent one, killed there or faulted, was never collected:
its caller waited for good, on a connection the idle reap exempts. The end
of a run is now the command's state, asked once a pass after the mailbox is
drained: its slot empty, another task's, or a zombie. It is collected by a
call that cannot block, and the empty message ends nothing. That call is
new: `KILL_ID` (syscall 80) kills the task a packed identity names and no
other, test and kill in one call under the kernel lock, and collects one
that has already exited. `netd`'s kill of a run's command at its
connection's close uses it too, where it read the slot's identity and then
killed the slot, two calls a reap and a spawn could land between.
`make test-run-orphan` gains a round: the command killed by hand on the
executing machine, the caller's connection open, and the caller sent the
run's end.

**A write the SD driver refuses is "read-only", said at the mount (2026-11-11, #445).**
On the Pi, `mount 0 /mnt/boot` gives the card's firmware partition, which
the SD driver never writes, and `write test hello` there said `device I/O
error`: the driver's refusal became `BLOCK_ERR_IO` in the kernel's
`BLOCK_WRITE`, an I/O error again in `fsd`'s disk shim, and only the
kernel's log said why. Both lines Hans chose are in. First, `fsd` asks the
kernel of each partition as it mounts it (`BLOCK_PROTECTED`, syscall 79,
answered by the rule the driver refuses by) and holds one the device never
writes read-only: the mount says `fsd: mounted read-only: the disk's driver
does not write here (an SD card's firmware partition or write-protect
switch)`, and a change
is refused at fsd's gate as "read-only filesystem" before any filesystem
code begins it. Second, `BLOCK_WRITE` answers a declined write
`BLOCK_ERR_PROTECTED`, and `erase`, `partition` and `format`, which write
where no mount stands, say `read-only:` and why. The card's write-protect
switch counts on both lines, in code that no rig reaches: QEMU refuses a
read-only drive as a card. The error band's floor steps to `MAX-47` for the new
code, with `sys.h`'s mirror. `make test-sd` grades it on QEMU's card, with a
tenth boot in which `format` targets the firmware partition; the rig's old
"format over the firmware partition refused" check had passed on a root too
small for FAT32, never reaching the guard, and is renamed. The review of
#445 added the switch to the mount's question, asked it of the extent the
volume mounted with and not the table's length, made the question part of
the one constructor a disk mount has, and had a repeated `mount N` say its
reasons again. Not yet run on the board.

**`tree` says what it did not descend, and its depth cap is held by the build (2026-11-11, #444).**
The stack check listed `tree` as recursing by its input, "about forty
levels deep is the guard page", and the roadmap carried that as a defect to
repair with an explicit stack. It was not one: `tree` has capped its walk
at 16 levels since the day it was written, in a variable the check cannot
see. What was wrong
was smaller. The two figures the cap is computed from were a comment's
measurements, 1,024 bytes a level and 8 KiB for the rest, and the binary's
are 1,312 and 8,240: enough on today's 14 stack pages, not on about seven.
Both are raised, and `make check-stack-chains` now reads all three
constants from `tree`'s source, counts `walk` 16 times against the stack
(28,112 bytes left) and fails when either figure falls under the binary's.
And the cut was silent. A path holds at most 16 names, which from any root
but `/` stops the walk before the depth cap does, and a directory past
either limit was listed and read as empty. Each now gets a line: `(not
descended: path too long)` or `(not descended: deeper than tree goes)`.
Shown on an ext2 image with a chain of twenty directories made on the host,
since no command here can name one that deep.

**A `cpu` run ends with its user (2026-11-09, #433).** A run sent with the user's
credential counted as in flight until it finished, so if the user's login
was killed while it ran, the dispatching node went on serving the
executing machine's `/host` reads as that user (Decision 7's window). Hans
decided it closes with the user, as their sessions do: the run counts as in
flight only while a live login holds the user's key, and ends when the last
one goes, its caller given the output so far and a line saying why. The
command on the far machine is not stopped, since a peer's close reaps no
child there; its `/host` reads are refused. A run whose user logs out
after typing `cpu` but before it is sent is not sent, with the same line. A
run sent without a credential (no realm, or root's `su`) lasts until it
ends, as before. `make test-run-callback` gains the killed login. The other open question, the 684-byte limit on a
credentialed fid verb, was answered too: it stands, since `fsd` refuses
any fid path over 96 bytes, so no request it refuses would be served.

**A `cpu` run's command dies with the run's connection (2026-11-10, #437).** On
the executing machine, a peer that closed mid-run left the command running
with nothing to reap it, holding a task slot until someone typed `wait N`;
known since 2026-09-12, and reached by every logout since the entry above.
`netd` now kills the run's child when its connection is freed, in
`TcpConn`'s `Drop`, so the six sites that free one all do, and only if the
slot still holds the identity captured at the spawn. A run that ends in the
ordinary way is reaped by its `WAIT`, as before. `make test-run-orphan`
(new) has the host dispatch `cpu recv` and close by a FIN and by a RST; it
fails with the kill left out.

**`netd`'s held-key rules run on the host (2026-11-10, #438).** Three rules of the
per-user keys arc had no check that could fail, because each turns on a
moment inside one pass of `netd`'s event loop that no driven boot can reach:
a dead login's key signing before the idle pass reaps it, a run whose key
goes between its park and its send, and a credential signed for whoever
sent last. The table and those decisions are now the `heldkeys` crate, pure,
with task liveness passed in, and `make test` runs its twenty-one tests. A
parked request's uid, its anchor and its attested flag became one
`Standing`, made at the park, and every way to a seed takes one; that a
`Standing` is made nowhere else is review's to hold. No behaviour changed.

**`netd`'s tables leave its stack: 37,296 bytes left where there were 1,168 (2026-11-11, #442).**
Everything `serve` keeps for the whole boot (the two receive buffers, the
auth config, the connection, dial, session and remote tables, the pending
run, the held keys) was `serve`'s locals, 43,360 bytes under every call
chain, because userland has no mutable statics. They are now one `Tables` in
`netd`'s heap region, past `cpu`'s read buffer, built once before the loop;
`serve` holds the reference and its frame is 7,232 bytes. Hans chose this
over a larger `STACK_PAGES`. The deepest chain leaves 37,296 bytes by `make
check-stack-chains`, and `/proc/4/stackfree` reads 37,296 after `resolve
example.com` on a boot. The check's entry letting `netd` stand below the
floor failed the first run that kept it, as built, and is gone. The comments
that sized each table against the stack now say the tables are heap; the
sizes themselves were left as they were.

**`netd` is 1,168 bytes from its guard page, and a build check that says so (2026-11-11, #441).**
The rigs read 2,528 bytes of `netd`'s stack never written, and the question
left open was which call chain that was. Read off the built binary (each
function's frame summed down every direct call chain from `_start`), it is
`serve` > `handle_client` > `handle_rmount` naming its caller from
`/etc/passwd`, and it is not the deepest: `handle_client` > `resolve_ip` >
`arp_resolve` leaves 1,168, which one `resolve example.com` then measured to
the byte. No rig resolved a name. `serve`'s own frame is 43,360 of the
stack's 57,344 bytes. Nothing in `netd` is changed yet. The reading is now
`make check-stack-chains`, over all 103 userland binaries: a program whose
deepest chain leaves under 4,096 bytes fails the check, `netd` let stand by
name until its frame is cut down. A recursive program has no deepest chain
and must be named with its bound; twelve are bounded only by their input,
`tree` among them at 1,312 bytes a directory level.

**The stack mark is root's to read (2026-11-10, #440).** As merged in #439 any
task could ask `TASK_STACK_FREE` about any slot, and `/proc` is exported, so
a cluster peer could read how deep `netd` or `accountd` had gone and see a
login take one deeper (the medium review of #439). Two halves of one rule.
`/proc` now has owners and modes, where it had none and every caller read
every file: every node is root's, a directory `r-xr-xr-x`, a file
`r--r--r--`, and `stackfree` alone `r--------`, so `fsd`'s ordinary
permission checks refuse a local user and a peer alike. And the syscall
answers only root and the slot's own task; anyone else gets
`TASK_STACK_DENIED`, a sentinel of its own so a refusal is never read as "no
stack". The file alone would not have done: a user's own program can make
the call. The file's size in a `stat` is a constant, since a stat is
answered to callers a read is refused and the line's length gave the
count's digits away (the review of the gate). One change beside it: an
ordinary user's write under `/proc` is now refused as "permission denied"
where it was "read-only", the permission check coming first; root still
hears "read-only". `make test-stack-free` grew to 32 checks: it asks as a
peer acting as `guest`, then logs in as `user` and asks by `cat` and by
`stackprobe of <slot>`. A clause naming `fsd`'s slot in the kernel's rule was removed when
its control changed no check: `fsd` runs as root.

**Every task's stack low-water mark, counted by the kernel (2026-11-10, #439).**
The one measurement of `netd`'s stack was a probe patched into `netd` on a
branch (`8429d38f`), cherry-picked for each use, whose own log lines landed
on the shell's prompt and failed two checks of the rig it was read from.
Hans chose the kernel over a probe in `netd`: the loader paints every
program's stack with `0xA5` at load, a new syscall, `TASK_STACK_FREE` (78),
counts the paint still standing at the stack's low end, and `fsd` serves it
as `/proc/<n>/stackfree`. So any task is measured with no code of its own, a
restarted server from its restart, and a rig reads the mark with `cat` at a
moment it chooses. It counts writes: a buffer reserved and not written at its
low end is seen only as deep as it was written, as with the old probe. `make
test-stack-free` (new, `/bin/stackprobe`) grades the count against a known
depth, 19 checks and five controls. `make test-async-rmount` reads `netd`'s
mark at the end of each boot, after any parked request's deadline: 2,528 of
57,344 bytes never written, an upper bound on the room left, where the old
probe applied to the same tree read 2,496. `/bin/edtest`, which paints its
own stack to measure a signing, changed its byte from the kernel's. At the shell's prompt after
boot `fsd` has 21,376 unwritten, the shell 38,672 and `cond` 55,600.

## v0.25.0: per-user keys for the cluster (2026-11-09)

Fifteen pull requests over three days, 2026-11-07 to 2026-11-09, #416 to
#430. Mostly the per-user keys arc
([`roadmap/roadmap-user-keys.md`](roadmap/roadmap-user-keys.md)), whose
steps 0 to 4 were already on `main` and below the wire: the credential on
the wire, both Python peers, the export and the client in `netd`, and the
registry line and the docs. A user registered at an export is now served
there only with a signature by their own password-derived key, which a
machine holds only while they are logged in on it. Beside it, a mount seen
from its parent and named by bare `mount`, and `make sdcard` keeping a
card's boot counter. **No wire flag day**: `AUTHNP03` is still accepted,
and an export turns the check on per user by registering them, so a
v0.24.0 node and a v0.25.0 node work together for every user neither
registers. A user registered at a v0.25.0 export is refused there from a
v0.24.0 node, which sends no credential. The days' records are in
`docs/work-journal/`, one file a day.

**Per-user keys for the cluster (2026-11-08 to 2026-11-09, #426 to #429, and
step 9).** A remote request's user was asserted by the calling machine and
attested by nothing, so any machine the cluster authorized could claim any
user with an account on the export. Now a user can be vouched for by their
own password. `login` derives the user's cluster key (PBKDF2-HMAC-SHA-512
over the name and the cluster's realm, steps 0 to 4, on `main` since
2026-09-27) and hands it to `netd`, which holds it until logout. `netd`
signs every request of that user's uid with it in a new format, `AUTHNP05`:
the machine's signature over a typed credential block whose kind 1 is the
user's signature, bound to the nonce, both machines' keys and the message.
An export that lists the user in `/etc/cluster/users` serves them only with
that credential; an unregistered user is served on the machine's word as
before, root only from a peer flagged `root` or with root's own credential,
and a `cpu` run's `/host` reads on the run's own standing until it ends. A
held session opened with a credential is closed when the user's last key
goes, and nothing more is sent on it. `clusterkey user <name>` prints a
user's registry line from their password, and `useradd` and `passwd` print
it for the password they set. **Not a flag day**: `AUTHNP03`
is still accepted, and registering a user at an export is what turns the
check on for them there. But a node from before this change sends no
credential, so a user registered at an export is refused there from it.
And a credential is a signature over cleartext, so one captured credential
lets its holder guess the password offline: strong passwords are part of
the model, and `manual.md` says so. The export costs 0.7 to 3.3 ms more per
credentialed one-shot read on QEMU. Graded by `make test-cred-client`
(new), `make test-run-callback` (new), `make test-no-identity` (new),
`impersonate-gate 7` and a sixth `test-held-keys` scenario; the plan,
results and reviews of every step are in `roadmap/roadmap-user-keys.md`.

**A mount can be seen from its parent, and bare `mount` names every mount
(2026-11-08, #422, #423).** `mount <n> <path>` has mounted a second
partition beside `/` since 2026-08-25, but on the Pi the mount looked like
a failure: a mount is a binding in the shell's namespace, not a directory
entry, so `ls /mnt` said "no such file or directory" and bare `mount` named
only `/`. Now bare `mount` lists every mount and binding with the path it
is bound at, the root's own partition by its format. A directory lists the
mount points below it, the way Plan 9's union does it, in `ls`, globs,
completion and `cd`, even where the disk has no such directory and with `/`
unmounted. `FSOP_MOUNT_INFO` takes the tree to report in its first
parameter. Making something in a directory that exists only because of
mounts now says `its directory holds only mount points, so nothing can be
made in it` (`FS_ERR_MOUNTS_ONLY`, a client-side code that moved the error
floor to `MAX-46`, mirrored in `sys.h`), not "no such file or directory".
Seen on the Pi's card on 2026-11-08, both parts. `make test-mount-points`
grades them on `disk.img`. The same change fixed a glob of the root from
below it (`echo /b*` from `/etc`), which had searched the current
directory.

**`make sdcard` keeps a card's boot counter (2026-11-07, #417).** D5 of
the SD-card arc was taken the same day: `make bootstick PI=1` is how a Pi
card is staged, and `make sdcard` stays as the way to re-stage the boot
partition alone. It never writes the ext2 root, so the root's files
survive a new kernel. Its first board run as that showed the counter
rolled back from boot 6 to boot 1, because on the Pi
`EFI/ORBS/BOOTID.TXT` is the counter's only store and the script replaced
it with the build's 0. The script now keeps the larger of the card's value
and the build's. It finishes a swap an earlier run left cut off before
re-staging, and it stops on a build record that is no record. The rule is
`scripts/bootcounter.py`, the one host-side copy of the kernel's, which
`bootstick.py` shares, and `make test-sdcard` grades it on an image file.
On the board, the re-stage from `56946121` went from boot 1 to boot 2
(#418).

## v0.24.0: one disk, and the Pi 4 on its SD card alone (2026-11-07)

A hundred and thirty-one pull requests over twenty-six days, 2026-10-13 to
2026-11-07, #284 to #414. First the one-disk arc
([`roadmap/roadmap-one-disk.md`](roadmap/roadmap-one-disk.md)): the kernel
names the partition it booted from and takes that disk as its block
device, fsd mounts the root beside the ESP, and `make bootstick` writes
that layout to a whole stick, which booted the Pi 4 and Parallels 27.1
on 2026-11-04. Then Edit's and cpp's own sources built by DevTools's
`cc`, `as` and `ld` as an option beside clang (`CCOMP=devtools`), and
picolibc built with the flags it asks for. Then the longest
stretch of the release, three weeks of the storage server made sound:
FAT32, exFAT and ext2 each kept inside their volume, names outside ASCII
made names of their own, a write that resumes where the last ended,
read-only as a property of the mount, `O_CREAT|O_EXCL` and a directory's
EISDIR at the open, and `NP_READDIR` answering in pages so a long listing
comes back whole. Then the Parallels 27.1 fault, fixed by probing
virtio-mmio only where ACPI declares it (the `amlscan` crate), a program's
newline on the serial console, and the SD-card arc
([`roadmap/roadmap-sd-card.md`](roadmap/roadmap-sd-card.md)): an SDHCI
driver on QEMU and the Pi's EMMC2, on which the Pi 4 boots and runs with no
stick. **No wire flag day**: the cluster's auth is unchanged, a paging
listing reads an older peer's single page as before, and the new
`OPEN_EXCL` bit is ignored by an older export, as every unknown bit was.
The days' records are in `docs/work-journal/`, one file a day.

**The kernel names the partition it booted from (2026-10-13).** Step 1 of
`docs/roadmap/roadmap-one-disk.md`. Before the exit, `bootdisk.rs` reads the
`HardDrive` node of the image's own device path and logs `boot partition: N
of MBR|GPT at LBA s, b blocks`, with the MBR disk signature or the GPT
partition GUID. Nothing acts on it yet. Step 3 will take that disk as the
block device. `make test-boot-partition` boots five layouts, a USB stick
among them, and compares each line with the image's own table.

**Every image carries a disk signature of its own (2026-10-13).** Step 2 of
the same plan. hdiutil and `mkext2.py`/`mkexfat.py` left the MBR signature
zero, so the firmware named every image's disk alike; `scripts/disksig.py`
now writes one from the image's own bytes as each recipe's last step, and
`mkgpt.py`'s GUIDs come from `esp.img`'s bytes instead of being random. The
kernel's `boot partition:` line reports each one, and `make
test-boot-partition` refuses, before booting, an unsigned image or two
images sharing a signature.

**The block device is the disk the system booted from (2026-10-13).** Step 3.
The kernel used to take the first disk it found, virtio before USB, so a
machine booted from a USB stick with a virtio disk attached ran on the
virtio disk. Now each candidate's own partition table is matched against
the boot partition the firmware named (`bootdisk::is_boot_disk`), and a
disk that is not it is installed only as the fallback, with a line saying
so. `make test-boot-partition` boots from a stick beside an unrelated
virtio disk and reads the ESP's tree with `ls /`.

**One disk carries the ESP and the root (2026-10-13).** Step 4. `make
disk` builds `build/disk.img`, the FAT32 ESP as partition 1 and an ext2
root as partition 2 (D1, settled by Hans: ext2, where `fsd` enforces
permissions). `fsd` mounts the root and not the ESP because the kernel now
tells it which partition it booted from: `BLOCK_BOOT_START` (77), the start
LBA when the installed disk is the boot disk, else 0, and `fsd` tries that
partition last. Booted on virtio and as a USB stick by `make
test-boot-partition`, which now checks the filesystem every boot mounts.

**A root that does not mount leaves the ESP read-only (2026-10-13).** Step
4b of the one-disk plan, Hans's decisions D5 and D6. When the root beside
the ESP does not mount, `fsd` still mounts the ESP as `/` so the system
can be looked at and repaired, but read-only: every change is refused as
a read-only filesystem, root's included, until `unmount`. And a boot
disk's partition table that fails to read is asked again once, then taken
as not the boot disk with a line saying the read failed, where it had been
taken for another disk without a word.

**One copy of the partition-table parsing, tested on the host
(2026-10-14).** The kernel's boot-disk matcher and `fsd`'s partition reader
each parsed MBR and GPT (both CRCs, the backup header, the bounds) with
code only QEMU boots reached. Both now call the pure `parttable` crate,
whose host tests in `make test` reach what no boot sets up: a hybrid MBR,
a corrupt primary GPT, headers built to overflow, a read failing on one
copy and not the other. Behaviour is unchanged but for one bound `fsd`
lacked: a GPT entry array reaching past the disk is not trusted. `format`
now takes a partition's size from the same parse that chose it, rather
than reading the table a second time.

**The root is named by its partition type (2026-10-14).** On a disk with
more than one partition beside the ESP, `fsd` took the first that mounted
as `/`, so an exFAT data partition before the root became the root. It now
takes a partition typed as a root first (MBR 0x83, or GPT's AArch64 root
GUID), and when the disk has one, no other partition is ever a writable
`/`: a typed root that does not mount leaves the ESP, or another partition
when the boot partition is not known, read-only. A disk with no typed root
mounts as before. `format` follows the same rule, and formats only the
root's candidates.

**The Pi's one disk (2026-10-14).** Step 5b. `make bootstick PI=1` puts
the Pi 4's UEFI firmware at the root of the stick's first partition, where
the Pi's boot ROM reads it, so one stick can stand in for card and stick.
A re-stage carries the stick's firmware files whole, its settings with
them; `FIRMWARE=1` reinstalls the pinned release and keeps `config.txt`.
The pinned release now lives in `scripts/pftf.env`, shared with `make
sdcard`. Checked on image files; the Pi itself is step 8.

**`make bootstick` writes the one disk to a stick (2026-10-14).** Step 5a
of the one-disk plan. It writes `disk.img`'s layout to a whole disk and
carries the old disk's `/etc` and `/Users` over, with modes and owners, so
accounts and homes made on the stick survive a re-stage; the disk keeps
its signature and its boot counter. It refuses anything not empty and not
ours, and a Pi card. A disk image file can stand in for the stick, which
is how `make test-bootstick` checks it: a user added on one boot logs in
after a re-stage, and is refused after `CARRY=0`.

**`make bootstick` keeps a failed write's only copy (2026-10-14).** When a
write fails, the disk as it should have been is left in
`build/bootstick-written.img`, the one copy of the old disk's `/etc` and
`/Users`; the next run now refuses until that file is moved away, where it
used to rebuild it from the half-written disk. An option set in the shell's
environment (`PI=1 make bootstick ...`) is refused by name rather than
silently dropped, a disk only a few sectors larger than the image has its
last sector cleared too, and a boot counter record with a byte after it is
no longer written into the ESP. A Pi stick now carries a manifest of its
firmware's files (`\EFI\ORBS\PFTF.TXT`), and a re-stage carries by it: no
download, and a file only an older release shipped is kept.

**C11's comparison macros reach a compiler with the builtins (2026-10-13).**
DevTools asked (its note, now in `docs/handoffs/closed/`): picolibc's
`<math.h>` wrote `isgreater` and the other five as builtins only for a
compiler that says it is GNU, and otherwise as GNU statement expressions,
which DevTools's `cc` does not have. The condition now also takes the
builtins when `__has_builtin` says so; clang's output is unchanged. The
change is a patch, `libc/picolibc-patches/`, which `build-picolibc.sh`
applies to every regenerated prebuilt tree.

**`/bin/edit` and `/bin/cpp` can be linked by DevTools's `ld` (2026-10-14).**
DevTools asked (its note, now in `docs/handoffs/closed/`). `make
CLINK=devtools` links the two programs with `ld --target=ouroboros
--gc-sections`, which holds `programs/linker.ld`'s layout in its own code,
built from the sibling checkout; `ld.lld` stays the default. The same
objects give the same 75 and 119 RELATIVE entries in a different layout
(2 program headers to `ld.lld`'s 7), and `make test-edit` and `make
test-cpp` pass on that image. A change to the linker script or the C link
flags now owes DevTools a notice, and `make test` fails until it is sent:
`scripts/check-link-layout.py` pins the layout `ld` copies.

**A C program no longer hangs in `realloc` (2026-10-15).** 30 of picolibc's 31
probes for its optional flags have failed since the port began: the cross
file's `--ld-path` rides every compile, clang warns it unused, and meson
probes with `-Werror=unused-command-line-argument`. So `libc.a` was built
without the `-fno-builtin-malloc` and `-fno-builtin-free` picolibc gives
its malloc, and clang deleted as dead the size nano-malloc writes on a
chunk just before freeing it: a `realloc` that left a remainder freed it
with whatever size was in its bytes, and a later call could loop for good
(`memalign` likewise). The cross file passes both flags by hand and
`libc.a` is rebuilt with them; every header is unchanged. `make
test-malloc` runs `/bin/CMALLOC`, 20,000 random malloc, calloc, memalign,
realloc and free at 500 to 4,000 slots, every block read back whole before
it is freed, and hangs in a realloc on a library missing either flag. It
also reports what DevTools's nano-malloc note is about, not graded: an
operation costs about 360 ns at 500 slots and 1,740 at 4,000.
newlib's binned malloc was built for that note and deferred after a
review: on the fixed 1 MiB heap it left `errno` 0 when out of memory and
refused requests with half the heap free (`ROADMAP.md`). `make test` now
also runs `scripts/check-picolibc.py`: `libc.a`, which rebuilds byte for
byte, and the two header trees DevTools's `cc` reads from this tree, each
against a pin.

**picolibc is built with the flags it asks for (2026-10-16).** The cross
file's `--ld-path` moved to `c_link_args`, so meson's probes for picolibc's
optional flags work: 27 of 31 answer YES, where one did. `libc.a` gains
`-frounding-math`, `-ffunction-sections`, `-fno-common`,
`-fno-stack-protector`, and the `-fno-builtin` flags picolibc gives the
files that need them, so the cross file no longer passes the two malloc
flags by hand. Without `-frounding-math` clang computed both arms of a
choice and selected one, so `round(1e308)` and `fdim(-1e308, 1e308)`
raised overflow and inexact; `make test-cfenv` runs `/bin/CPICO fenv` and
fails on the old library. The probes also define eleven `_HAVE_` macros,
`long double` among them, which DevTools's `cc` refuses, so a second
header patch undefines them: every header is unchanged byte for byte.
Every C rig passed with `ld.lld` and `CLINK=devtools` before `LIB_PIN`
moved.

**A program file may be 1 MiB (2026-10-16).** Spawn stages the whole file
in the kernel before it parses it, and the buffer was 128 KiB, an eighth of
the 964 KiB a loaded image may occupy: `/bin/CPP` was 107,648 bytes and
growing, and DevTools's `cc` and `as` make it about 238 KB.
`SPAWN_STAGING_SIZE` is 1 MiB, and the kernel's build asserts it holds at
least the image bound, so a program is refused for its image first. The
buffer is RAM only; the kernel file is unchanged. `make test-spawn-size`
spawns `/bin/ARGS` padded to 200 KiB and to the bound, and checks the
refusal one byte over. And `SPAWN_STAGE` takes chunks in order: the
kernel bounded a spawn by the end of the highest chunk its owner staged,
so one chunk near the end made the previous stager's bytes below it count
as the new owner's, and a program could be started, or read as data, by a
task that may not read its file (the review of this change; the hole was
as old as the staging's owner, 2026-10-11). `make test-spawn-owner`
stages one such chunk over the shell's copy of `/bin/STAGEPROBE`.

**Edit's and cpp's sources through DevTools's cc, as and ld (2026-10-16).** `make
CCOMP=devtools` compiles `/bin/edit` and `/bin/cpp` with DevTools's `cc` and
assembles them with its `as`, both built here from the sibling checkout,
each source in two commands, `cc` to assembly and `as` to an object; with
`CLINK=devtools` too, its `ld` links them: the two programs' own sources
pass through DevTools's tools alone, while what they link with (the C port's
objects, `libc.a`, `libnsresolve.a`) is still clang's and rustc's. clang and
`ld.lld` stay the default. `make test-cpp` and `make test-edit` now read
`/bin/CPP` and `/bin/EDIT` back off the image and check them against the
binary built for the toolchain asked, and check the program's objects were
made by the compiler asked, by clang's version string in each object or its
absence; both pass on all four combinations. DevTools's `cc` has no optimizer:
`/bin/CPP` is 237,792 bytes made that way, against clang's 107,360, which
the 1 MiB spawn buffer above now admits.

**`picolibc.h` leaves undefined only the four macros DevTools's `cc` cannot
take (2026-10-16).** The fixed probes define eleven `_HAVE_` macros,
and one patch undefined all of them until `cc` took `long double`. DevTools
found that three of the four that hurt `cc` have nothing to do with `long
double` and seven cost it nothing. The patch is now three, one per
condition (`long double`, `alloc_size`, the inline pair), each going on
DevTools's notice, and the seven are defined. `cc` refuses the same 26 of
136 headers, Edit's and cpp's sources assemble the same, and every C binary
here is the same bytes; DevTools was sent a notice before the header pin
moved.

**A directory listing longer than one reply comes back whole (2026-10-16).**
`NP_READDIR` had no way to ask for the rest: fsd filled one 512-byte reply,
skipped any name that did not fit and walked on, so `ls /include` showed
about 60 of its 72 names, with gaps anywhere and no sign of them, and
`/bin` was 506 bytes from losing names to `ls` and tab completion. The verb
now takes the index of the first entry in `a2` and answers a page: whole
entries until the next would not fit, an empty page at the end. fsd,
netd's export and its `/net` listings, the host 9P server, `ulib` and the
shell page; `ls` and `tree` say so when a directory is longer than they can
hold, rather than drop names. Before a second page the pager asks for an
index past any directory's end: a paging server answers an empty page, an
older peer that ignores the index answers page one, and the listing is then
page one, so a mixed cluster lists as before rather than looping. One
helper fills a page for fsd and netd, and one loop reads them for `ulib` and
the shell.

**`picolibc.h` defines `_HAVE_ALLOC_SIZE` (2026-10-17).** DevTools's `cc`
reads `__alloc_size__` since its `c06cc3b`, which was the condition for
patch 0003, so the patch is gone and `malloc` and the rest are declared with
the attribute. `libc.a` is the same bytes, and so is every program built
on picolibc, whether clang or DevTools's `cc`, `as` and `ld` build it. Two
patches still keep a macro from `cc`, `long double` and the inline pair;
the pair makes `cc` refuse four headers, not two as recorded. DevTools was
sent a notice before the header pin moved.

**A listing page stops reading at its end (2026-10-17).** fsd walked the
whole directory for every `NP_READDIR` page and kept only the page, so a
listing of many pages read the directory once a page. The walk now stops
where the page ends. `make test-listing-walk` sees it through QEMU's
virtio-blk trace, the one observer that can, since a walker that went on
gives the same pages; on the two-page `/include` the stop saves 3 to 36
sectors a listing, and the trace showed where the rest goes: three whole
walks a listing still needs, ext2 reading an inode for every entry it walks
past, and spawn resolving a program's path again for every 512 bytes it
stages (`ROADMAP.md`).

**An ext2 listing reads no inodes (2026-10-17).** ext2's walk read every
entry's inode, entries walked past included, for a kind and a size: one
sector an entry, every walk. It takes the kind from the entry's
`file_type` byte now (the `filetype` feature, mke2fs's default and fsd's
own mkfs), reading the inode only on a volume without it or for an entry
of unknown type, and `list_dir` passes no size, which nothing used. One
listing of a 300-file directory reads 74 sectors, from 3,698. `make
test-listing-walk` lists that directory on ext2 (since without the inode
reads `/include` is too short to show a walk stopping) and fails a listing
that reads a sector an entry.

**Spawning a program resolves its path once a read, not once a 512 bytes
(2026-10-17).** The shell and `netd`'s `cpu` read a program 512 bytes a
request, and fsd resolved the path from the root for each, walking `/bin`
again: one run of `ls` read 1,201 sectors on FAT32 (1,032 on ext2, 1,942
on exFAT). They read 8 KiB a request now, and fsd answers an `NP_READ` with
the path resolved once and the file copied to the client's grant a
`SAFECOPY_MAX` piece at a time, up to `NP_READ_MAX` (64 KiB). A grant may
name `GRANT_MAX`, 64 KiB, where it was capped at one copy's 2048 bytes;
each copy within it is still 2048 at most. One run of `ls` reads 199
sectors (187, 290). netd's read buffer is in its heap region: on its stack
it faulted netd at boot, and the shell's is the heap's last 8 KiB, kept
apart from its pipeline captures. `make test-spawn-reads` counts the
resolutions exactly: a program padded to 200 KiB must resolve its path as
many more times than the plain one as it makes more requests, 23, where
resolving once a 2 KiB piece makes 93 and once a 512 bytes 374.

**exFAT walks a file's cluster chain once, through a FAT cache
(2026-10-17).** exFAT read a FAT sector for every step along a chain, and
walked a file's chain from its first cluster for every 2 KiB piece read
and every 2 KiB written, where FAT32 has kept a read cursor and a
one-sector FAT cache for both. A file fsd writes is always FAT-chained, so
a spawn of a 200 KiB program `cp`'d onto exFAT made 2,441 FAT reads where
one walk of its 50 clusters is 49, and the `cp` itself 3,838. exFAT keeps
both now: the cursor keyed by the file's first cluster and its `NoFatChain`
flag, dropped by every FAT write, and the cache kept in step by those
writes. The `cp` reads 116. `make test-spawn-reads` copies a 640 KiB
program with the guest's `cp` and requires a spawn of it to read exactly
the FAT sectors one walk of its chain reads through the cache, as the host
reads the chain off the disk: 6, where ignoring the cursor reads 1,436 and
bypassing the cache 159. A file macOS wrote contiguous reads no FAT at all;
the image's `/bin` is written that way today, but macOS may write a file
either way.

**A write resumes where the last one ended (2026-10-17).** FAT32's and
exFAT's `write_at` walked a file's chain from its first cluster for every
2 KiB a client wrote, so a copy cost a walk of the file's chain so far per
request. Each keeps a write cursor now, apart from the read cursor since
`cp` reads one file and writes another in turn: dropped by every FAT write
and set again at the end of a write from the chain it walked and built. A
`cp` of 640 KiB reads 19 FAT sectors on exFAT, from 1,412, and 2,689 on the
ESP's FAT32, from 9,389. `make test-write-walk` copies between the exFAT
root and the ESP, so each destination's FAT sees only its own writes, and
requires those counts exactly, simulated from the chain `cp` built, and the
copy to hold the source's bytes.

**A rig sees a chain cursor go stale (2026-10-18).** FAT32's and exFAT's read
and write cursors are keyed by a file's first cluster and dropped at every
FAT write, and nothing checked the drop: `make test-write-walk` and `make
test-spawn-reads` pass without it, since each read or write sets its cursor
again. `/bin/CURSORPROBE` makes the sequences the drop guards against: a file
removed, its first cluster given to a new file on another chain, then the new
file read or written where the old cursor was, every byte a pattern of its
file and offset. `make test-stale-cursor` runs it on the exFAT root, the ESP
and a third partition, an exFAT of 512-byte clusters. With either drop
removed from either filesystem the probe fails where it should: a read
returns another file's bytes, an overwrite lands in another file, an append
extends the other file's chain. The probe cannot see clusters, so each
sequence keeps its files, with one-cluster witnesses written before and after
the removed file, and the rig reads their chains off the disk to confirm the
stale case was built: with FAT32's free path not lowering its hint the probe
passes everything with nothing tested, and the disk check refuses all three.
The write sequences need a whole-file write of two clusters, so they run only
where clusters are at most 1 KiB; on the root's 4 KiB clusters no guest
operation can build them.

**A tail extension keeps the cursors (2026-10-18).** FAT32's and exFAT's
`write_fat_entry` dropped both cursors at every FAT write, so a `cp` within
one volume lost the source's read cursor each time the destination grew a
cluster, and the source's next read walked from its first cluster. Now a
write drops them only when the entry it replaces was a link: an entry where
every walk stopped (free, or end of chain) has no cursor past it, so an
allocation or a tail extension moves no cluster of any walk. The predicate is
`next_cluster`'s own, asked of it before the write (`ends_walk`, once per
filesystem). A 640 KiB copy within the exFAT root reads 323 FAT sectors, from
867, and within the ESP 3,333, from 5,048. `make test-write-walk` grades both
exactly from the chains on the disk, the source walked on from its cursor
before each write, and fails with the old rule. On exFAT that holds where a
free cluster's FAT entry is 0, as fsd's own frees leave it; a driver that
leaves a link there (Linux's does) makes an allocation drop the cursors, a
cost, never a stale one. The max review found the one way the narrowed rule
could keep a stale cursor: exFAT's `ensure_chained` skipped a NoFatChain
entry of size 0 that names a cluster, which the spec forbids and a tool may
leave, so a write followed that cluster's undefined FAT entry, and could set
a cursor on a chain it had itself cut. It now ends that cluster first, and
`make test-stale-cursor` plants such an entry, pointing at another file, and
requires that file's bytes untouched by a write past it. `make test-stale-cursor` gained `write-one`, where only ends of
chain are written between the remove and the stale append: it is the
sequence that fails a rule deciding on the value written rather than the
entry it replaces, which passes the other three.

**An exFAT directory grows past its first cluster (2026-10-18).** When a
directory's clusters were full, fsd's `grow_dir` linked another and wrote the
new entry there, but left the directory's DataLength where it was, and every
reader stops there (fsd's own `walk_dir`, and macOS's `fsck_exfat`, which
called the chain "too many clusters for its size"). On 4 KiB clusters the
43rd file made in a directory could not be found. The free-slot scan did not
stop at the size either, and for a directory macOS or Windows made, one
NoFatChain run, it went on into the clusters after the directory and wrote
entry sets there: on the test image into `/man`'s directory and over the new
files' own data. The image's `/etc`, `/Users` and `/SUB` are such
directories. Now the scan ends at the size, and `grow_dir` gives a NoFatChain
directory a FAT chain first (`ensure_chained`, as `write_at` does for a
file), links a cluster, and writes the chain's whole length into the
directory's set in its parent. `create_entry` takes the directory with that
set's location, so no create path can grow one without it. Every reader
and writer of a directory takes its clusters from one rule, `dir_extent`
(the root's whole chain; none for any other directory of size 0, whatever
its FirstCluster names; a NoFatChain run; a FAT chain to its size, a link
outside the heap or a loop refused), walked a cluster at a time so a lookup
reads the FAT only where it leaves one, and stopped at a subdirectory's size
to the byte. A directory an older fsd grew holds sets past its size: fsd
reads it to its size, as every driver does, and refuses a create in it, or
its `rmdir`, with an I/O error, as Linux does, until a fsck repairs it
(macOS's drops the hidden files); so does a directory whose size is not
whole clusters. A change to a set inside the size (an overwrite, an append,
a removal, a `touch` of a file there) creates nothing and goes ahead. Two reviews found what the
other ways cost: adopting the chain at the next growth wrote a second set
under a hidden name; adopting it on writes alone made `echo x >>` truncate
a file a read could not see; adopting it everywhere, bounded by the bitmap,
took a stale link to a cluster fsd's own allocator had since given to
another directory (Hans chose the refusal, 2026-10-18). A create's refusal is
taken before it allocates (`create_entry` takes the `Room`), so a refused
`mkdir` or new file leaks nothing, and `rmdir` of a damaged directory with
files in it answers "not empty". An entry of size 0 holds no cluster
wherever its set is read, whatever it names: the cluster may be another's,
and a write to such a file wrote into it, an overwrite or removal freed its
chain, an `mv` carried it, and an `rmdir` freed it. A create that fails after
its data was allocated (a directory that cannot grow on a full volume) gives
the data back unless part of its set was written, and so do a chain write
failing part way, a cluster whose zeroing fails, and a growth whose size
write fails (its link undone, where the chain past the size had every later
create in the directory refused). A file is freed to its size in clusters at
most and written past them by extending, where a link past it freed, or an
append wrote into, another file's cluster, and a free on a loop never ended.
A link outside the heap ends every chain, a file's or a directory's, where
one in the root's made every lookup fail and the root's slot scan wrote out
of the heap; a NoFatChain run past the heap is read as far as it goes. A directory with no
cluster is given its first, where fsd wrote FAT entry 0 and the set before
the cluster heap; and a NoFatChain directory's set is written FAT-chained
before anything is linked, so a failed size write cannot lose the linked
cluster. `make test-grow-dir` (`/bin/DIRPROBE`) makes the probe's files in
an empty directory macOS made, a size-0 one with no cluster, a size-0
NoFatChain one still naming a freed cluster, a new one on the exFAT root and
one on the ESP as the FAT32 control, then finds, lists and touches each
again; on one planted as an older fsd left it, a hidden file must not be
found and an append and a create must be refused while a `touch` of a file
inside the size goes ahead, with nothing of it changed and nothing leaked
by a refused `mkdir` or `write`; and a directory and two files of size 0
that name `/man`'s cluster are removed, overwritten and appended to, and a
file whose chain links on past its size into `/man`'s cluster is removed and
another appended to, `/man`'s cluster allocated and as it was after. After the boot the host checks each directory's chain and size,
that every other cluster and everything before the heap holds what it held,
and runs `fsck_exfat -n` (only the planted chain may be named) and
`fsck_msdos -n`. It fails with the scan unbounded, with the size not
recorded (the directory then grows at every create until the volume is
full), with the NoFatChain directory not converted first, with the refusal
removed or made at `dir_at` (the `touch`), with a size-0 directory taken to
own the cluster it names, with `rmdir` and an overwrite freeing a size-0
entry's named chain, with a size-0 entry's cluster kept at the parse (the
append), with `mkdir`'s refusal taken after its allocation (fsck: the
bitmap), with `rmdir` refusing before its emptiness check, with a file freed along its
whole chain, with an append following a link past the file's size, and with a directory with no cluster given none (fsd
lost its volume). The failed size
write is not built by the rig, nor is the root's growth, an `mv`, any of the
give-backs on a failure, a link outside the heap, or a NoFatChain run past
the heap.

**A case-only `mv` of a directory no longer moves it into itself
(2026-10-19).** On FAT32 and exFAT a stat of `/docs` finds `/Docs`, so `mv
/Docs /docs` reached fsd as `/Docs` to `/docs/Docs`. fsd's guard against a
move into the mover's own subtree compared bytes and let it through: the
directory was linked under itself, its subtree lost, and `mv` exited 0. The
guard (`ninep_abi::is_within`) now compares the two paths as the filesystem
resolves them: empty components skipped, `.` and `..` resolved, and names by
the filesystem's own rule, `Filesystem::names_match`, the one function every
lookup of that format also calls (FAT32 and exFAT fold ASCII case, ext2
matches bytes). So `//docs/Docs`, `/docs/./Docs` and `/x/../Docs/y`, which
a 9P peer can send unnormalised, are refused too, for every client of
`NP_MV`. `/bin/mv` says `cannot move /Docs to a subdirectory of itself,
/docs/Docs` where the refusal said "invalid name". A case-only rename of a
directory is still refused, not done (the roadmap's entry for it stands).
`ninep-abi`'s host tests cover the spellings in `make test`; `make
test-mv-into` boots FAT32, exFAT and ext2, and fails with the guard comparing
bytes (both `/Docs` and `/docs` gone) and with it folding case on ext2 too
(`mv /A /a` refused).

**FAT32 never reaches past its volume (2026-10-19).** FAT32 took any cluster
number it was given to the disk: a link below end of chain was followed (the
bad-cluster mark and the reserved `1` among them), and a directory entry's
first cluster was used as it stood. A damaged one sent an append to the
sectors after the volume, which on a disk with another partition there are
that partition's; a read returned them as the file's; and `rm` zeroed its FAT
entry far past the FAT, in every copy, or FAT entry 1. Now the three places a
cluster reaches the disk, `cluster_to_lba`, `fat_entry` and
`write_fat_entry`, refuse one outside `2..cluster_end` with an I/O error; a
link to one ends the chain, as on exFAT since #320; and `free_chain` frees
nothing for a first cluster outside it, so `rm` removes such a file. A
read or an append of one answers "device I/O error". `cluster_end` is
computed in u64 and capped below the bad-cluster mark, so a malformed BPB
cannot widen the bound by overflow. It still comes from the BPB alone, not the
partition's size (the roadmap). `make test-fat-link` builds a disk with a
witness partition of 0xFF bytes after the ESP and plants eight kinds of
damage; with `main`'s `fat32.rs` the witness is written by two appends and two
frees, in both FAT copies, two reads count its bytes, `rm` of a link to the
bad-cluster mark fails, and FAT entry 1 is zeroed. `scripts/fat32img.py` is
the FAT32 reader that rig and `test-write-walk` share.

**`MOUNT` answers the filesystem server alone (2026-10-19).** The kernel's
`MOUNT` with replace set rescans the USB ports and installs a found stick in
place of the block device. Any task could call it, an ordinary user
included, though fsd's `FSOP_MOUNT` is root-only; the shell called it on
fsd's word that nothing was mounted, and a swap under a mounted filesystem
hands fsd's cached geometry another disk. It is gated now as the `BLOCK_*`
calls are (`CAP_BLOCK`, fsd's alone, else `BLOCK_ERR_DENIED`), and fsd's
`FSOP_MOUNT` makes the rescan itself, only when its own mount found nothing
and no disk filesystem is mounted, where that is known; not when the disk's
partition table would not read (`FS_ERR_IO`), so a failing disk is not
swapped for whatever stick is attached. A device the rescan installs resets
fsd's "table rewritten" state, so a boot-matched stick answers its boot
partition. `mount -a` is one request, answering `MOUNT_NO_DEVICE` when the
rescan found no stick; a kernel refusal of the rescan reaches the shell by
name. No rig reached the I/O refusal until 2026-10-22 (below), and none
reaches the reset, which needs a boot stick whose boot-time init failed. `make
test-mount-gate` boots esp.img on virtio with a USB stick beside it:
`/bin/MOUNTPROBE` (MOUNT from an ordinary task) must be denied and `/` still
the ESP, then with the virtio disk erased `mount -a` must mount the stick.
Without the gate the probe installs the stick under the mounted ESP, `ls /`
reads it and `erase disk` erases it; without fsd's rescan `mount -a` finds
nothing.

**An exFAT set is patched whole, and only in the spec's shape
(2026-10-19).** When a write changes a file's Stream entry, `patch_stream_ext`
recomputes the set's SetChecksum, and it summed at most 19 entries, the
longest set fsd itself builds. The spec allows longer ones (vendor
secondaries after the name, which cameras write), and such a set was left
with a checksum over part of it: fsck_exfat calls it an incorrect checksum and
offers to delete the set. The sum now runs over every entry, read a sector at
a time, and File and Stream go out in one sector write when they share a
sector. And `walk_dir` closed a set that was not contiguous (a deleted slot
inside it), or that held a primary, so the patch wrote Stream fields into
whatever slot followed the File; a set is now taken only contiguous, its
Stream first. `make test-long-set` boots twice: a planted 20-entry set
starting in the root's first cluster's last slot, appended to, must keep its
whole checksum and fsck_exfat clean; and two misshapen sets must keep every
planted slot when written to. With the old sum the checksum is wrong and fsck
offers the delete; with the old walker the misshapen sets' slots are written.
`scripts/exfatimg.py` is the set walker and fsck runner this rig and
`test-grow-dir` share. The one-write half has no check that can fail: QEMU
does not crash between two writes.

**An exFAT directory's slots walked once, a sector read once (2026-10-19).**
Every slot exFAT addressed in a directory (the free-slot scan before a
create, a set's write and delete, a Stream patch) was found by walking the
directory's chain from its first cluster, and the free-slot scan read the
slot's whole sector for each slot it tested, sixteen reads of a sector where
one serves. A `SlotCursor` now steps forward through each walk, the scan
holds the sector it read, and a set's write and delete go out once a sector.
Making 100 files in one directory (`dirprobe /D 100`) reads 4,686 more sectors
than one file, from 19,026; the directory's own sectors are read 4.3 passes a
create, from 19.0, and written 1.36 times a file, from 3.24. `make
test-dir-scan` counts QEMU's reads and writes of those sectors and fails
above eight passes or two and a half writes a file; the cursor's saving,
FAT lookups that hit fsd's FAT cache, no disk counter sees. A growth keeps
the scan's cursor (`grow_dir` takes it), so no cursor outlives one stale. A
cost, not a correctness fix: `test-grow-dir`, `test-long-set`,
`test-stale-cursor` and `test-mv-into` pass on it.

**One exFAT lookup picks a name's set (2026-10-19).** Three functions each
walked a directory and matched names (`find_at`, `find_in_parent`,
`parent_for_create`), and the writers built a set's location from loose
fields. `entry_in` is now the one place a name in a directory picks a set, and
the set's place travels as a `SetAt` into `delete_set`, `patch_stream_ext`
and the sector-run helper. exFAT matched names by FAT32's rule while its
NameHash up-cased by `upcase`, two statements of one folding; it now has its
own `names_match` built on `upcase`, so reading the volume's up-case table
would be a change to `upcase` alone, and matching and NameHash would move
together. A refactor: `test-mv-into`, `test-grow-dir`, `test-long-set`,
`test-stale-cursor`, `test-dir-scan`, `test-write-walk` and `test-spawn-reads`
pass, the last three with the same exact counts.

**A read error inside a partition's probe is an I/O error (2026-10-20).**
`vfs::Filesystem::probe` answered `None` for any failure of FAT32's, exFAT's
and ext2's `mount_at`, a failed read among them, so a disk that was there and
failing read the same as one with nothing on it. `mount -a` then had the
kernel swap in whatever USB stick was attached (#324 told apart only a read
error in the partition table), and `format` took the partition it could not
read as empty: it laid ext2 over it and then failed on the sector that would
not read. The probe now answers the read's `Error::Io`, and
`first_mounting`, the one rule `mount` and `format` both pick a partition by,
passes over a partition whose read failed, as before, so a root that will not
read still leaves the ESP beside it to come up read-only, but answers the I/O
error when nothing mounts, and the boot line says when a partition before the
one that mounted would not read. The probe tries every arm before answering a
read's error, since ext2's superblock is not the sector FAT32 and exFAT read.
`format` refuses with `FS_ERR_IO` whenever a candidate's read failed, so
neither the partition it could not read nor a later one (the ESP, with the
boot partition unknown) is formatted in its place, and on a partition table
that would not read too (it said "no partition" until now); `mount N`
answers the I/O error. `make test-probe-ioerr` boots four times from NVMe
with a disk on virtio one of whose sectors fails every read (QEMU's blkdebug)
and a USB stick beside it: on a one-partition exFAT disk `mount -a` must
answer the I/O error with no stick installed and `format ext2` must leave the
partition as it was; on the exFAT disk with its ESP the ESP mounts with the
line, `mount 0` answers the I/O error and `format` leaves both partitions;
and an ext2 disk whose first sector fails must still mount. Each check fails
with its part of the change taken out: with the probe's old rule the stick is
installed and mounted at `/` and the partition overwritten, with the probe
stopping at its first arm's error the ext2 does not mount, and with `format`
going on past the failed read it formats the ESP. fsd's "mount failed" line
is one write now, as its "mounted" line was made in the third review of #288:
it was three, and accountd's ready line landed inside it.

**A volume claiming more than its partition is not mounted (2026-10-20).**
fsd took a volume's size from its own boot sector alone: `mount_at` was given
where the partition starts and not how long it is. Since 2026-10-19 FAT32's
`cluster_end` and exFAT's cluster count are the bounds every cluster meets on
its way to the disk, and both came from the boot sector, so one claiming more
than its partition put the next partition's sectors inside the volume, and a
stale one left by a larger image named a root past the end of the disk, whose
failed read made `format` refuse the disk since #329. Each `mount_at` now
takes the most its volume may span (`vfs::volume_bound`: the table's length,
none when it gives 0, as an entry of size 0 mounted before, cut to the start
of the next partition, the disk's capacity and sector 2^32, past which every
arm's 32-bit sectors wrap) and refuses, as not its filesystem, a
FAT32 whose total sectors, an exFAT whose VolumeLength, or an ext2 whose
block count exceed it. The layout must also fit what it claims: exFAT's heap
inside the volume, its FAT from sector 24 (past the boot regions) to the heap
and long enough for every cluster, its root inside the heap and its cluster
shift the spec's, checked before it is used; FAT32's root inside the heap, at
least one FAT and at least one reserved sector (so no FAT write lands on the
BPB); ext2's block-size shift checked before it is made, its first data block
the superblock's own (1 with 1 KiB blocks, else 0, so the descriptor table
after it is never the superblock), at least the root's inodes, no more blocks
or inodes a group than one bitmap block holds, no more groups than its blocks
make, and its descriptor table inside the volume. exFAT's allocation
bitmap, named by its root directory and never checked, is bounded where its
sectors are made (`bitmap_sector_lba`): a sector outside its own length, or
outside the heap, is refused as an I/O error, which also ends the free path's
write below the heap on a volume with no bitmap. FAT32's metadata size is summed in u64: two FATs
of 0x80000000 sectors wrapped to 0 and passed the old check. `format` sizes
the volume it lays by the same bound. `make test-volume-bound` boots thirteen
disks from NVMe, built by `scripts/mbrdisk.py` from the images' own volumes:
a FAT32, an exFAT and an ext2 each in a partition shorter than its volume,
the next partition inside it (none mounts); a FAT32 in an entry of size 0 and
a whole exFAT (both mount) beside a FAT32 at sector 2^32 - 65,536 on a 2 TiB
sparse disk (refused); a 16 MiB disk with a stale exFAT boot sector claiming
24 MiB, its root past the end, with its table entry the disk's size and then
the volume's (each boots to "no mountable partition" and takes `format ext2`);
the wrapping FAT32; seventeen volumes each with one field changed to break
exactly one layout rule, which a model of the rules confirms on the host
before the boot (each refused); and a size-0 FAT32 with the next partition
inside it (refused) beside an exFAT whose bitmap starts at the next
partition's first sector (it mounts, a write answers an I/O error and the
partition after it is unchanged). Each rule was taken out in turn, and the
boot that holds its case then fails, but for ext2's first-block rule (a
first data block not below the block count). It cannot break alone: the
descriptor table starts after the first data block, so the table rule breaks
with it, and the rule stays to guard the subtraction in the groups rule.
ext2's inode size is bounded too, 128 bytes to a block and a power of two (a
64-byte inode panicked fsd on its first write; the fourth review). The MBR entry layout is
`scripts/mbrdisk.py`'s alone (`entry`, `set_entry`). ext2's block numbers
were still unbounded; see the next entry.

**ext2 never reaches past its volume by a block number (2026-10-20).** ext2
took any block number it read off the disk to the disk: an inode's direct or
indirect pointer, an indirect block's, a descriptor's bitmap or inode table.
A damaged one read and wrote past the volume, into the next partition or
past the disk. Now the mounted arm reaches the disk only through `Volume`,
which refuses a sector past `s_blocks_count` blocks as an I/O error, the
choke point FAT32's `cluster_to_lba` is for its clusters. An inode number
past `s_inodes_count` (a damaged directory entry, which named a group past
the descriptor table) is refused the same way; the allocators take no bit of
the last group's bitmaps past the volume's last block or inode, which a
damaged or shrunk volume leaves clear; and `free_block` frees nothing past
the volume, as FAT32's `free_chain` frees only the volume's clusters. Since
the inode size is a power of two from 128 (the previous entry), an inode's
slot never crosses a sector, so an inode is read and written in one sector
where it was two. `make test-ext2-blocks` boots the ext2 root beside three
small damaged ext2 volumes and an unpartitioned witness after them: every
damaged pointer's read or write is refused, the inode past the count is
refused rather than read as another file, the full volume answers disk full,
and the witness is unchanged. A file whose indirect pointer or bitmap lies
past the volume is still removed or overwritten whole: the free path reads
no pointer block (`free_pointed`) or bitmap (`bitmap_free`) past the volume
(it failed partway, after the directory entry was gone, leaving the inode
allocated), and the free counts rise only for a bit `bitmap_free` actually
cleared (a pointer naming a free block raised them past the bitmap). On a
volume without the filetype feature, a listing lists an entry naming an
inode past the count as a file instead of failing whole, and `rm` of such
an entry drops it (it could be listed, then never removed). A fast symlink,
told by its type and a length under 60 as Linux makes one, frees no blocks:
`rm` of one, whose target's text sits in its block pointers, freed the blocks
that text named. The free path walks pointer blocks a sector at a time, one
walk for every depth, (it had held three 4 KiB buffers at once on
fsd's 56 KiB stack), and a freed inode's deletion time is written with the
rest of it. A block number inside the volume but in its metadata is not checked yet (since 2026-10-21 it is, at mount, free and allocation: the entry below; the
roadmap). Each of the thirteen rules taken out fails the rig. And mount now requires as many groups, counted from the inodes,
as the blocks make, as Linux does, not merely no more: with fewer, a block
of the volume belonged to a group past the descriptor table. `make
test-volume-bound` gains that case, eighteen volumes in all.

**FAT32 mirrors its first FAT (2026-10-21).** `write_fat_entry` read each
FAT copy's sector, patched the entry and wrote it back, so every FAT write
read the second copy from the disk: 2,559 of the 2,689 FAT reads of a 640
KiB `cp` onto the ESP. Every read in fsd takes copy 0, so now copy 0's
sector, patched, is written to every copy and no other is read, as Linux's
and FreeBSD's drivers mirror the FAT; a sector where a backup copy had come
to differ becomes copy 0's whole (Hans's decision). The copy onto the ESP
reads 134 FAT sectors and the copy within it 774, from 2,690 and 3,333.
`make test-write-walk` plants the bad-cluster mark at every free entry of
the ESP's second copy, and each FAT sector the copy wrote must then be copy
0's in both, and a sector it did not write must still differ; it fails on
the code before. A volume whose `BPB_ExtFlags` turns mirroring off with a
FAT other than the first live, on which the mirror would overwrite the live
FAT with a stale one, is refused at mount with a line saying so until
ExtFlags is honoured (the roadmap); `make test-volume-bound` plants one.

**An exFAT name outside ASCII is a name of its own (2026-10-21).** fsd
rendered each exFAT name to ASCII, `?` for any other UTF-16 unit, and looked
names up by that rendering, so `café` and `cafè` were both `caf?` and the
first set answered for both: a read, a write, an `rm` or an `mv` of one acted
on the other. A `DirEntry` now keeps the set's UTF-16 units, the one lookup
(`entry_in`) compares them up-cased by the arm's one rule (`units_match`),
and a listing renders them UTF-8 (`utf8_name`, encoded by hand to keep
`core::fmt` out of the PIE link), which a lookup takes back. A name a
listing cannot show exactly, one whose UTF-8 is past 255 bytes (it would not
fit a 512-byte `NP_READDIR` page, and the listing failed there) or one
holding an unpaired surrogate, is listed as before, ASCII with `?` for each
other unit, and a lookup's `?` stands for such a unit, so it is still
reached; a create cannot make that spelling, `?` being forbidden in a name.
A create now takes a character past U+FFFF as a surrogate pair, which a
lookup already reached. The name is no longer carried in `DirEntry` (510
bytes in a struct `mv` holds four of): a walk hands it to its callback. `make
test-exfat-names` plants `café`, `cafè`, a name with a surrogate pair, 100
of U+4E2D and a name with an unpaired surrogate, types UTF-8 on the serial
line, and reads, creates, removes and renames each by its own name or its
listed one. It fails with main's exfat.rs (no UTF-8 name found), with the
lookup folding every unit outside ASCII to one (`cat /cafè` reads `café`,
and `echo > /cafë` overwrites it), with no fallback (the root's listing
fails, `/bin` with it), with no `?` arm in the lookup and with a pair
refused on create. The NameHash fsd writes for such a
name is still ASCII-folded, which fsck_exfat rejects, and FAT32's long names
collide the same way (both in the roadmap).

**An exFAT rename keeps the set it renames (2026-10-21).** A rename built
the new set afresh, File, Stream and name, so it dropped the File entry's
attributes and times and every secondary past the name: vendor extension
entries (0xE0) and vendor allocation entries (0xE1) a camera writes, the
second leaking the clusters it names, and its Stream's ValidDataLength,
raised to a preallocated DataLength. `renamed_set` now reads the old set
whole and keeps its File entry, its Stream but for NameLength and NameHash
(a size-0 entry's is built as for a create, so it still names no cluster)
and every secondary but the name entries, moved to follow the new name;
the name entries are new, and every old one goes wherever it sat, with
SecondaryCount and SetChecksum new. A name that would take the set past 255
secondaries is refused. `make test-long-set` gains RENAME: a stamped
20-entry set holding a contiguous cluster, ValidDataLength 7 of it, renamed
to a name of two entries and back, its attributes, times, Stream fields and
17 vendor entries kept; and STRAY, a set whose name entry follows a vendor
entry (fsck_exfat's one complaint before the boot), renamed into the spec's
shape, fsck clean after. Fails with main's rename, with the vendor entries
left where the old name ended, with the Stream built afresh and with only
the name entries after the Stream dropped. `rm` still leaks a vendor allocation's clusters
(the roadmap; freed since 2026-10-23, below).

**ext2 frees and allocates none of its own metadata (2026-10-21).** Since
#331 no ext2 block number reached past the volume, but one inside it naming
the volume's metadata was taken as it stood: a damaged `bg_inode_table` of 1
put new inodes over the superblock, and `rm` of a file whose pointer named
an inode-table block cleared that block's bit, so a later allocation zeroed
live inodes. Mount now refuses a group whose bitmaps or whole inode table
lie outside the group, as Linux's `ext2_check_descriptors` does, and, past
Linux, below `meta_end` (the superblock, the descriptor table and
`resize_inode`'s reserved blocks) or overlapping one another, as an I/O
error: damage a fsck repairs, so that `format` does not take a repairable
root for an empty partition. `free_block`
frees no block of that zone or of a group's bitmaps and table, as Linux's
`ext2_free_blocks`; `alloc_block` leaves such a block's bit set, the free
counts untouched, and takes the next, as `ext2_new_blocks` retries; and the free path
reads no pointer block there as pointers, which freed whatever the inode
table's bytes named. `make test-volume-bound` gains SHAPES-H, three
descriptors refused, and `make test-ext2-blocks` six cases on A: an
inode-table block and a reserved descriptor block its bitmap holds free
(passed over, their bits set, nothing counted, the first's bytes kept),
pointers naming the inode table and the descriptor table (left allocated),
and indirect pointers naming an inode-table block and a reserved descriptor
block that name another file's block (none freed). C's bitmaps, planted in the witness
until now, are refused at mount. Reads and writes through a pointer naming
metadata are not checked yet, as in Linux's ext2 (the roadmap).

**ext2 loses no block to a write that cannot finish (2026-10-21).**
`ensure_block` took the data block first and the pointer blocks after it,
so with one block free an append crossing into the indirect or the
double-indirect range took the last block, failed to take the pointer block
and answered disk full with the block still set in the bitmap and named by
no inode; a write past the double-indirect range did the same before its
range was checked. Now `ensure_block` walks the path once, checks the range
first, takes every block the path lacks before it links any, and gives back
what it took when one cannot be had. A write of several blocks lost the
earlier ones the same way, since `write_at` returned before writing the
inode: it now keeps what it wrote, as Linux's short write does (Hans's
choice), its size covering the blocks it filled. `write_file`, whose new
inode no entry names until its last step, gives back its blocks and inode
when it cannot finish. `make test-ext2-blocks` leaves C one block free:
appends to DIND (three blocks needed) and TWELVE (two) must answer disk
full and leave both files as planted, ONEB must then get the block, and
after `rm G` a `cp` of TWELVE must answer disk full with CP holding G's old
block as its first KiB. Fails with main's `ensure_block`, with the
give-back removed, with the indirect branch not asking for its pointer
block, and with `write_at` returning before its inode. No rig reaches
`write_file`'s give-back (the shell creates a file empty and writes it
with `write_at`), the write past the double-indirect range (a file over
64 MiB on 1 KiB blocks), or a bitmap marking one of the path's own pointer
blocks free. A disk error while linking is not undone.

**`/bin/ls` lists a long name whole (2026-10-22).** The column printer built
each line in 84 bytes, so a name past 82 was cut and the line's end lost,
running it into the next name: an exFAT name listed as 100 `?`s, an ext2 name
of 255 bytes. Both line buffers now hold a name of 255
bytes whole, the longest a listing gives, so each line is still one write; the
long layout's 200 bytes cut one too. A name wider than the screen already had
a row of its own. `make test-exfat-names` requires
`ls /` to list the 100-`?` name whole, before and after its other steps, and
fails with the old `ls`.

**ext2 clears a bitmap bit with one sector (2026-10-22).** `bitmap_free` read
and wrote the whole bitmap block to clear one bit, eight sector writes on a
4 KiB volume; it now reads and writes the bit's sector alone, as the counts
are written. `make test-ext2-blocks` makes C with 5,000 inodes and moves the
empty HIGH to the last of them, whose bit lies in the inode bitmap's second
sector: `rm HIGH` must clear that bit. Fails with the sector's offset dropped
(every bit written in the first sector); no plant on the 4 MiB volumes could,
since all their block bits lie there.

**A partition table that will not read is refused a rescan, and a rig shows
it (2026-10-22).** #324's refusal, that fsd's `mount -a` does not swap in a
stick for a disk whose partition table would not read, had no check. `make
test-probe-ioerr` adds TABLE: a copy of `espgpt.img` with its GPT header,
sector 1, failing every read; fsd's boot mount must fail with a disk I/O
error and `mount -a` answer that the disk was not replaced, no stick
installed. Fails with an unreadable table read as one holding no partitions
(the stick at `/`). The first version failed sector 0 and found the kernel
making the swap itself: `init_storage` drops a virtio disk whose sector 0 will
not read, so the stick is installed at boot (the roadmap, a question for
Hans).

**A boot QEMU's firmware never starts is INCONCLUSIVE in six rigs, by one
classifier (2026-10-22).** On 2026-10-21 four NVMe boots and one virtio boot
stopped in QEMU's firmware after its `Image type X64` line, and each failed
every guest check for a kernel that never ran. `test-usb-hub` already called
its own firmware stall (in `UsbBootExecCmd`) INCONCLUSIVE. Its classifier
moves to `drive-qemu.py` and learns the second ending: the kernel printed
nothing, the fault trace is clean, and the last line, screen clears aside, is
either one. Every boot is logged to `scratch/firmware-stall-runs.log` and a
stalled transcript kept in `scratch/firmware-stalls/`; the rig grades none
of that boot's guest checks and exits 100 when nothing failed. `test-usb-hub`,
`test-boot-partition`, `test-volume-bound`, `test-probe-ioerr`,
`test-ext2-blocks` and `test-long-set` use it; `make test` runs its
self-test (`drive-qemu.py --self-test`), which each of five mutations of the
rule fails. A boot that stalls on each of its last three runs is graded,
since a hang every run meets would otherwise stay INCONCLUSIVE for good. The
other rigs are a roadmap item; meanwhile every rig's output names a stall.
(It did not until 2026-10-25: `Guest.aborts()` read the transcript after
stopping QEMU, whose own last line hid the stall. See the entry of that
day.)

**A virtio disk whose sector 0 will not read is held, not dropped
(2026-10-22).** `init_storage` read sector 0 twice and, when both failed,
returned no device, so `install_boot_disk` installed whatever USB stick was
attached, the swap fsd's `mount -a` refuses since #324, or no disk at all.
Now it is answered as a disk whose partition table will not read is under
D6: with the boot partition known, held as not the boot disk and installed
only if no other disk is the boot disk; with it unknown, installed first, as
any virtio disk then is. fsd then answers its I/O error. Hans chose this of
three (hold it, leave it, or install it outright, which would reopen D6).
The answer is the boot-disk check's own, asked as of any disk: its high
review found a first version answering "not the boot disk" itself, which
held a GPT boot disk whose protective MBR alone failed. `make
test-probe-ioerr` adds SECTOR0: sector 0 failing, a stick that is not the
boot disk beside it, the disk must go in as the fallback, the stick stay out
and fsd answer the I/O error; fails with the disk dropped (the stick at
`/`). And GPT0: booted from espgpt.img with a copy of it on virtio, its
protective MBR failing, the copy must go in first as the boot disk; fails
with the kernel's own answer. A stick attached later stays out too, as beside a disk whose
table will not read, since `mount -a` keeps a disk answering an I/O error.
A disk whose sector 0 reads but carries no MBR signature is still dropped
(the roadmap; held since 2026-10-23, below).

**A blank virtio disk is held, below any USB stick (2026-10-23).**
`init_storage` dropped a virtio disk whose sector 0 read without `0x55 0xAA`,
a check from Phase 3c that proved bytes had come off the disk and became a
drop later, so a blank disk never reached fsd, and a disk `erase disk` had
zeroed was gone after a reboot, before `partition` could reach it. Now a
blank disk, one holding no partition table and no volume
(`parttable::is_blank`: no "EFI PART" at LBA 1, and a sector 0 with no
signature, no entry fsd lists and no protective entry, which EDK2 reads
unsigned), is held as not the boot disk and ranked below any stick, the boot
disk or not: `install_boot_disk` asks the stick as if nothing were held. With
no stick, or one whose init fails, it goes in as the fallback, the line
saying why, and fsd's boot line names `partition` and `format`, which
prepare it. A disk that is not blank goes to the boot-disk check as before,
whatever its signature: the first version held a disk for its signature
alone, which the max review found taking a GPT boot disk with an unsigned
protective MBR, and an MBR whose signature alone is damaged, for blank.
`is_blank` is asked again once when a read fails, as D6 asks the table.
Hans's choice: holding a blank disk as any disk not the boot disk would
refuse a stick that is not the boot disk and bring the boot up with nothing
mounted, since fsd's boot mount does not rescan. `make test-blank-disk`,
seven boots: a blank disk of 0xFF prepared; a copy of esp.img erased by
`erase disk` and prepared on the next boot; a blank disk beside a stick that
is not the boot disk, with the boot partition known and with it unknown (a
superfloppy ESP on NVMe, whose path names no partition); a GPT boot disk with
an unsigned protective MBR installed first; and an MBR with a damaged
signature held as an ordinary disk. It fails with the drop (10 checks), with
a blank disk holding the stick back (STICK), with blank by the signature
alone (GPT-UNSIGNED, SIG-DAMAGED) and with no blank test (12 checks, UNKNOWN
among them). Not reached by a boot: a blank disk whose first read fails, and
one beside a stick whose init fails.

**exFAT frees a vendor allocation with its set (2026-10-23).** A vendor
allocation entry (0xE1), which a camera writes among a file's secondaries,
names clusters of its own, laid out as a Stream's (FirstCluster, DataLength,
NoFatChain). `rm`, `rmdir` and a replacing `mv` (for the set it replaces)
deleted the set and left those clusters set in the bitmap with no set naming
them, a leak fsck_exfat reports. `delete_set` now takes what becomes of the
set's clusters as a required argument (carried by a rename, or removed for
good), so no path can delete a set and forget them. A removal deletes the
set first and frees after, as the spec orders it, so an error or a crash
between leaks rather than leaving a live set over free clusters: the Stream's
clusters and those of every benign secondary with AllocationPossible set
(0xE1, and any later type, as Linux frees them), read back from the deleted
slots, skipping any the surviving set of a replacing `mv` also names. Every
free now refuses a first cluster outside the heap and stops at the volume's
own clusters (the allocation bitmap, the up-case table, located at mount,
and the root's first), and a contiguous run clears its bits a bitmap sector
at a time, not a cluster at a time. A first version freed before deleting,
0xE1 alone and unbounded; the max review found the window and the bounds.
`make test-long-set` gains two boots. VALLOC, on a volume fsck_exfat passes:
a file and a directory removed, a file replaced by `mv -f` whose source
carries its own vendor cluster, an undefined benign type 0xE2 removed, a
0xE0 whose bytes name a cluster left alone, and renames (one by case alone,
through `mv -f`) carrying theirs, with a used witness after every run.
VCROSS, damaged sets: two sets sharing data and a vendor cluster, a vendor
run from a file's own data into a witness, one outside the heap, and ones on
the bitmap and up-case table; no command may answer an error. A further
review the same day moved the rest of the rule into place: a whole-file
write (`>`, an O_TRUNC open) now points the set at its new chain before it
frees the old one; the bitmap's and up-case table's extents are held to the
volume at mount (a damaged DataLength is taken as no table, and a bitmap so
damaged leaves the volume read-only, a removal refused before its set goes);
the allocator sets and passes over a clear bit of the volume's own clusters
rather than handing out the bitmap; a secondary whose run overlaps the
Stream's is left allocated; and a FAT entry outside the heap is never
written. VCROSS gains a vendor run straddling a file's data, the bitmap's
own bit cleared before an allocation, and a contiguous file sized past the
heap written by `writeat`; VUPCASE and VBITMAP damage the two extents. A
third review found the read-only volume half built: the refusal sat where a
removal frees, so a replacing `mv` on a volume with no bitmap wrote its new
set and then refused, leaving two sets over one file, and a truncation to
nothing emptied the file and then refused, losing it. Now every exFAT
operation that writes asks first whether the volume has a bitmap, and one
with none is read-only before anything is written, creates and renames
too. The same review kept a bitmap longer than a bit a cluster (the spec,
Linux and exfat-fuse take one, where fsd had made such a volume read-only),
dropped the bitmap where it and the up-case table overlap (it had kept the
bitmap), bounded the mount's scan for the two at the heap's cluster count
(a root whose chain looped hung the mount), freed none of a contiguous run
that does not fit in the heap (a DataLength of a terabyte cleared every
bit to the heap's end), and tested a replacing `mv`'s surviving set by
overlapping runs, read once before the `mv` writes, not by first clusters
read again for every allocation; the `mv` now deletes its source's set
before the destination's, so two sets name the source's clusters no longer
than one write. VCROSS gains a vendor run sharing the survivor's at a later
cluster and a plant on the root's first cluster; VBITMAP refuses a
truncation, a replacing and a plain `mv` and a `touch`, VUPCASE carries a
longer bitmap, and VOVERLAP puts the up-case table on the bitmap. Each of
twenty-four mutants of the free and of the read-only volume fails a check
(the rig's docstring names them), and fsck_exfat is clean after every boot.
Not graded by a boot: the order of a removal, a whole-file write or a
replacing `mv`, which shows only on an error or a crash between the set's
write and the free, and the bound on the mount's scan. A high review the
next day found more. The overlap test still took a FAT-chained
survivor by its first cluster, so a destination's run over a later cluster
of the source's chain was freed under it; chains are walked now. Linking a
contiguous file for a write wrote every link inside the heap before the
heap's edge refused the rest, over the links of the files its damaged size
reached; the run is refused first now. The replacing `mv` that deleted its
source's set first left two sets of one name when that delete failed; the
destination's set goes first again, and its clusters are freed only after
both sets are gone. And the mount's scan for the bitmap stops where the
root's chain loops and at the format's 256 MiB, where the heap's cluster
count still allowed a quarter of a billion reads on a large stick. A first
bitmap entry naming cluster 0 no longer hands the bitmap to a second entry
after it (a volume of two FATs has one), a removal collects the
allocations as it deletes the set, and an empty file's Stream no longer
fills one of the eight places a surviving set's runs are held in. VCROSS
gains a chained source under a destination's vendor run and an empty
source with eight vendor runs, and checks VHEAP's own FAT entry; a ninth
boot, VFIRST, damages the first bitmap entry with a good one after it. A
second high review the same day found the overlap test walking each of two
chains twice, and now walks each once, walking one again only when the
other stops short of its end of chain; a replacing `mv` whose source's
delete failed returned before freeing the destination's clusters, which no
set then named, and frees them now; and a volume of two FATs (TexFAT),
whose live bitmap fsd cannot tell, mounts read-only. Two more boots grade
them: VMEET, a destination's chained vendor run meeting the source's chain
inside its size, and VTWOFAT, NumberOfFats 2. A third high review found a
whole-file write (`write /F`) freeing its old data where the set's own
vendor run still names it, so a later `rm` freed the cluster under the file
given it in between; it keeps that cluster now. And a damaged contiguous
file over the bitmap's cluster took a `writeat` into the bitmap itself;
`ensure_chained` refuses a run over the volume's own clusters before it
links any. VMEET's boot grades both. A fourth found the same write open to
a FAT-chained file on the bitmap's cluster, or one whose link leads there;
`write_at` refuses both before writing, and a removal refuses slots that are
not a File entry and its Stream before it clears any, where it deleted them
anyway and freed the set it was asked for under whatever set they were.

**exFAT keeps a file's ValidDataLength (2026-10-22).** A file another
driver preallocated has ValidDataLength below DataLength, and the spec has
the bytes between them read as zeros. fsd read them off the disk as the
file's, filled a write's gap from DataLength, which left them in place, and
wrote both lengths as one on every write, so a single append made the stale
bytes the file's for every driver after. Now `read_entry` returns zeros past
ValidDataLength and reads no cluster for them (`read_file` goes through it,
one copy of the rule), `write_at` fills its gap from ValidDataLength and sets
it to the larger of itself and the write's end, and `patch_stream_ext` takes
both lengths as required parameters. A write more than `MAX_GAP_FILL` (1 MiB)
past ValidDataLength is refused, inside a preallocation too. `make
test-valid-length` plants four preallocated files and checks a copy, a write
inside the preallocation, an append and a write inside the valid bytes; it
fails with the read, the gap or the Stream's two lengths each as on main.

**The four disk-trace rigs take a firmware stall for INCONCLUSIVE
(2026-10-25).** On 2026-10-24 `test-write-walk` and `test-spawn-reads` each
reported a boot QEMU's firmware never started as a FAIL, and each passed on a
rerun. All four rigs that count disk reads (those two, `test-listing-walk`
and `test-dir-scan`) boot through `scripts/disktrace.py`, whose `boot` now
requires the rig and a name of its own for every boot. It sends each boot
through `drive-qemu.py`'s `boot_stalled` under `rig:name`, so every boot keeps
its own stall history, and answers None for a stall, keeping the boot's QEMU
log beside its transcript. `Tally.settle` turns a case's answers into its
problems: a boot that ran and failed fails the case whatever its other boots
did, and the case, the boots a rig compares, is INCONCLUSIVE only when a boot
stalled and none failed.
The first version, the same day, caught the stall around a whole pair, so a
failed first boot was dropped when the second stalled (exit 100, "no check
failed") and a hang every run meets took five runs to fail, not three; the
max review of #350 found it. The second max review found the same defect in
three of the four rigs: problems a rig found after the boots (test-write-walk's
inspect of the copy, test-spawn-reads' chain checks, test-dir-scan's read and
write bounds) sat outside the boots' answers, so a stall beside them still
made the case INCONCLUSIVE. Now `boot` takes the rig's `inspect(copy,
problems)`, which appends to the boot's problems, and `check(lines, count)`,
whose return it adds, so
nothing a rig grades in one boot can sit outside it; a `Tally` counts failed
cases and stalled boots for the verdict and refuses a case settled and never
closed; a kept stall's QEMU log is gzipped. `make test` runs `disktrace.py
--self-test`, which drives `boot`, `Tally` and `per_run` with a fake guest that
ends its transcript with QEMU's signal line once stopped, as QEMU does; each
of its checks was failed by a mutant, and each rig's own case code was driven
with a failed boot beside a stall, in either order, to exit 1. The third max
review found no wrong verdict, and a self-test that could not see the order
that brings the bug back: the fake's `aborts()` did not stop the guest, as
the real one does. Its root was in the classifier: `firmware_stalled` took
QEMU's own `terminating on signal 15` line for the transcript's last, so a
transcript read after the stop never showed a stall, and `Guest.aborts()`
had never named one. It passes over that line now, and `aborts()` names a
stall in every rig's output. `boot_stalled` refuses a label used twice in a
run or holding a space; `Tally.settle` hands back a case only `close` takes,
once; an inspect's findings are kept when it raises. Of 37 mutants, the self-
tests and a harness of each rig's case code fail 36; the last changes no
verdict. The fourth max review found one regression: `test-volume-bound`'s
`NAME...` command line crashed on a name given twice, after both boots, on
the refusal of a reused label; the rig now runs each named boot once.
`per_run` refuses a sector the graded boot read fewer times, which Counter
subtraction had dropped as 0, and answers only the sectors the rig grades
(the whole disk at first, which failed test-write-walk's FAT32 pair on an
exFAT sector read 14 times in its base boot and 12 in the graded one; a
high review then bounded its whole-number test too); an inspect's error is
a finding when it is SystemExit or of a kind a damaged disk makes a parser
raise (ArithmeticError, LookupError, ValueError, OSError, struct.error,
RecursionError), and a bug in a rig propagates with its traceback; the free `settle` is private,
`Tally.settle` the way in; an empty label is refused. The self-tests now see
a copy that shares the source's file, an iterator or an equal case given to
the Tally, and the USB stall with QEMU's line after it; 24 mutants of that
round, all failed. `aborts()` no longer says QEMU buffers its `-d` log:
QEMU 11.1.2 writes it a line at a time (checked by reading it mid-boot and
after a SIGKILL).

**exFAT checks a cluster where it becomes a sector, and knows the root's
whole chain (2026-10-26).** Every read and write of a cluster's sectors now
goes through one function, `sector_of`, which says what the sectors are for:
the root's slots, the bitmap, or anything else (a file's bytes, a
subdirectory's slots). A file or subdirectory may not reach the volume's own
clusters, the root may reach only its own chain, and the bitmap only itself.
Each review of the 23rd and 24th had found one more path reaching the bitmap
through a damaged set or link and added the check there. A create in a
subdirectory whose chain was linked into the bitmap still wrote its set into
the bitmap, and a read of such a file still returned the bitmap's bytes. Both
are refused now. `cluster_to_lba` is gone, so no unchecked conversion is left
to call. The checks on a link stay where they were (`file_step`,
`ensure_chained`, `write_at`'s first cluster): a write that starts at a
file's end writes none of its sectors and extends the chain from its last
cluster's FAT entry, so with either check removed the bitmap's FAT entry was
linked to a new cluster.
The mount now records the root's chain as runs of consecutive clusters
(`record_root`, at most 64 runs), and the record grows with the root. Until
now only the root's first cluster counted among the volume's own, so a
damaged file over a later one was written into it, and its `rm` freed it for
the allocator. The scan for the bitmap and up-case entries reads the recorded
clusters, and a table on any of them is dropped. A root that loops, runs past
256 MiB or needs more runs than the record holds makes the volume read-only.
`make test-long-set` gains a twelfth boot, VROOT: a file on the root's second
cluster, a subdirectory and two files linked into the bitmap, and a root
grown by two creates. It fails with the root's record ignored, with
`sector_of` passing every file cluster, with the growth unrecorded, and with
either link check removed. The high review the same day found three more
defects. First, the table scan recorded each extent as it found it, so an
up-case entry claiming the heap made `sector_of` refuse the root's next
cluster and the mount failed where it had mounted. The scan now records
both extents after it ends, and a thirteenth boot, VLATER, puts the bitmap's
entry in the root's second cluster and fails with the old order. Second, a
full record refused the root's growth before allocating, even when the new
cluster would extend the last run; it now refuses only when the record
cannot take the cluster. Third, a failed link of the root's new cluster
leaked it; the cluster is now given back.

**FAT32 long names outside ASCII are names of their own (2026-10-26).** fsd
read each long name (LFN) as ASCII, with `?` for every UTF-16 unit outside
it, and looked names up by that, so `café` and `cafè` were both `caf?` and
the first answered for both. exFAT had the same collision until 2026-10-21.
The write side was broken too: `put_lfn_chars` wrote a name's UTF-8 bytes as
one unit each, so a name fsd made outside ASCII went to disk as other
characters and no lookup of it found it. Now the walk keeps the units and
renders them as exFAT does: UTF-8, or ASCII with `?`s for a name holding an
unpaired surrogate or longer than 255 bytes of UTF-8. A lookup compares that
rendering ignoring ASCII case, and a create writes the name's UTF-16 units.
exFAT's rendering moved to `utf16.rs`, which both arms use. `make
test-fat32-names` plants five such names on a copy of `esp.img` and boots it
once. It fails with main's `fat32.rs`, with the read side alone reverted and
with the write side alone reverted. Case outside ASCII is still not folded
on either arm (`CAFÉ` does not find `café`). The high review the same day
found two more defects, both now fixed and graded by the rig. A name holding
U+FFFF was written with that unit, which is LFN padding, so it read back cut
short. And a run of LFN entries was not restarted at its first entry, so an
orphaned entry's units could run on after the next name. The rig now reports
a firmware stall as INCONCLUSIVE rather than as a pass. The two names now
share one conversion to UTF-16 (`utf16::units_of`).
**FAT32 honours `BPB_ExtFlags` (2026-10-26).** A FAT32 volume's boot sector
says whether its FATs are mirrored. When they are not, only the copy it
names is live. fsd read copy 0 and wrote every copy whatever the flags said,
so since 2026-10-21 it refused a volume whose live copy was another. Now the
mount reads the live copy (copy 0 when mirrored) and refuses one the volume
does not have. Every FAT read takes the live copy, and a write goes to it
and, only when mirrored, to the other copies. `make test-fat-extflags` boots
`esp.img` from NVMe with a built disk on virtio: an ext2 root, then a FAT32
with FAT 1 live and a file whose chain is cut short in FAT 0 alone. The file
must read whole and a write must leave FAT 0 untouched. The rig fails with
the flags ignored, with copy 0 read and with every copy written.
`test-volume-bound`'s SHAPES-D now refuses a live copy past the FAT count.
The flag can't be tested on the ESP the firmware boots, since OVMF then
finds no boot loader there.
The high review the same day made the state one enum (`FatCopies`:
`Mirrored` or `Single(n)`), so a mirrored volume reading a copy other than 0
can't be written; the mirror loop places each copy from its own number. It
also caught two host copies of the rule that had gone stale.
`test-volume-bound`'s model of the mount still refused any live copy but 0.
The shared reader `scripts/fat32img.py` read and wrote FAT 0 whatever the
flags said; it now takes the live copy, and `set_entry` writes as fsd does.
The rig now uses the shared helpers, and checks that the page's last line
lies past its first cluster rather than assuming exactly three clusters.
A medium review added a volume with mirroring off and FAT 0 live (`0x0080`)
to the same boot. That is the one existing behaviour the fix changes: such
a volume used to have every copy written, and now only FAT 0 is. A write to
it must leave FAT 1 untouched; the check fails with `0x0080` taken as
mirrored. The planted flags now go into the backup boot sector too.

**A FAT32 short name with bytes past ASCII is listed, as `?`s (2026-10-26).** A short
entry with no long name may hold OEM code-page bytes (DOS and Windows write
`CAFÉ.TXT` that way), or 0x05 standing for a first byte 0xE5. Such a name is
not UTF-8, so fsd listed it as an empty name that no lookup reached. Each
such byte now renders as `?`, as `utf8_name` renders a UTF-16 unit it cannot
show, so `ls` lists `CAF?.TXT` and `cat /CAF?.TXT` reaches it. The code page
is not known, so the byte cannot be read as a character, and two names that
differ only in such a byte answer as the first, as exFAT's `?` renderings
do. `test-fat32-names` plants both shapes; the checks fail with the bytes
copied as they are. The review of the change found that a control byte or
`/` in a short name was still copied as it was: an ESC reached the console
as the start of an escape sequence, and a `/` split the name as a path, so
no lookup reached it. Both are now `?` too. The rule is one function,
`utf16::shown_char` (printable ASCII but `/` as itself, anything else `?`),
which `utf8_name`'s fallback for long names shares. The rig plants an
entry with each, after its first fsck (no fsck passes them), and `rm`
must reach both by their `?` spellings. That check fails with every ASCII
byte let through. An ext2 name that is not UTF-8 is still listed empty
(roadmap).

**exFAT says why it mounted a volume read-only (2026-10-26).** A volume with no bitmap,
a damaged one, more than one FAT, or a root whose chain the mount could
not record (more than 64 runs of clusters, a loop, past 256 MiB) mounts
read-only, and until now said nothing about it: the first word was a
write's refusal. A healthy stick whose root had grown in more than 64
interleaved steps was the case that mattered. `mount_at` now keeps the
first reason, the cause before what it explains (a second FAT's bitmap
entry reads as a damaged first one), and fsd prints it on the boot mount
line and on `mount N`: `fsd: mounted read-only: its root directory is in
more than 64 runs of clusters`. Dropping the bitmap stays the one thing
that makes the volume read-only, so the write gate is unchanged. In
`test-long-set`, the four read-only boots must each give their reason,
the two writable ones none, and a new boot, VRUNS, plants a root of 65
runs on the host. The checks fail with the line not printed and with
`ROOT_RUNS` raised to 65 (its const assert with it). A high review of the
change found that `test-volume-bound`'s BESIDE boot required `mount 2` on
its read-only exFAT to print nothing, so it now requires the reason. The
reason is now read off the dropped bitmap, so a bitmap dropped with no
reason recorded still gives one ("names no allocation bitmap"). The
review also found that the reason reaches the console alone, so a `cpu`
session or another shell that runs `mount N` never sees it (roadmap).

**A failed exFAT `mv` is rolled back (2026-10-26).** A `mv` writes the source's set
again under the new name, then deletes the old one; a replacing `mv`
deletes the destination's set too. When a delete failed, the new set stayed
beside the source's, both naming the source's clusters, so a later `rm` of
either freed them under the other. A delete only clears each slot's in-use
bit, and a replacing `mv` frees the destination's clusters only once both
sets are gone. So a failure can be rolled back exactly: `put_back` sets the
bits of a partly deleted set again, and the new set is cleared. A failed
`mv` or `mv -f` now leaves both files as they were, as POSIX `rename`
does. Every arm of `mv` goes through one `move_set`, and a replacing `mv`
now deletes the source's set before the destination's. The first version
of this fix only gave the new set back, and kept the old order with the
destination deleted first. Its high review found that a failed `mv -f` then
destroyed its destination. Option 3 of the three weighed that day (Hans's
choice) made it a full rollback. relink's own half-written set is cleared
too, the slots having been free. Since a second high review a create
whose half-written set clears also frees what it allocated (it leaked),
and the rollback is one `roll_back` with one console line. A destination
that cannot be put back keeps its clusters allocated: the entries after
its File entry may still name them, so freeing them was the hazard the fix
removes. Only a rollback whose own writes fail is left. It then keeps the
move, or leaves both sets, and prints `fsd: a failed mv could not be
rolled back - a fsck repairs it`. A new rig, `make test-mv-undo`, fails every write of two root
sectors through QEMU's blkdebug. Six `mv`s must each fail and leave all six
files as they were, with fsck clean. The rig fails with the undo removed,
with a source or a destination not put back, with the destination's failure
not rolled back, and with the destination deleted first.

**The exFAT rigs' host helpers live in `exfatimg.py` alone (2026-10-26).** `Volume`,
`set_checksum` and `entry_set` lived in `test-stale-cursor` and
`test-grow-dir`, and four other rigs ran those two as modules to take them,
so a change to one rig's internals could break another's import. The image
copy, `root_end` and the fsck pass rule were repeated in four rigs. All of
them now live in `exfatimg.py` (`copy_exfat`, `root_end` and `fsck_clean`
are new names, beside `exfat_start`), and the rigs import that. `Volume`
reads FAT32 too, and used to read FAT 0 alone whatever `BPB_ExtFlags`
said. On FAT32 its entries, its chain rule and `fat` (the offset a rig
writes an entry at) are now `fat32img`'s, the live copy. A high review
found the first version took only the entries from `fat32img`, leaving
`fat` on FAT 0 and the chain on a rule of its own. The moved `Volume`
reads both of `espexfat.img`'s partitions the same as the old one
(listings, chains, allocation and `fat`), and the six rigs that use it
pass. Three hand-rolled exFAT set walkers and `Volume`'s own FAT32
listing remain (roadmap).

**No exFAT rig walks entry sets by hand (2026-10-27).** Five rigs had set
loops of their own: `test-grow-dir`'s `plant` and `exfat_dir`,
`test-stale-cursor`'s `plant_empty`, `test-spawn-reads`'s lookup and
`test-write-walk`'s `exfat_entries`. They had no bound on a set cut off at
the end of the bytes, and cut a name at `NameLength` characters rather than
UTF-16 units. They now use `exfatimg.sets` and `find`. Two new helpers read
and write a set's Stream entry: `extent`, which also replaces the hand
decoding in `test-valid-length` and `test-long-set`, and `restream`, which
rewrites the Stream, reseals the set and answers the set as rewritten.
`Volume.listing` is `sets` on exFAT and `fat32img`'s listing on FAT32,
`Volume.data` on FAT32 is `fat32img`'s read, and `test-grow-dir`'s FAT32
names come from `fat32img` too (`dotted`, the one BASE.EXT rule). A high
review of the first version found the shared walker weaker than the loops
it replaced: `sets` stopped at a File entry with no secondaries, where they
stepped over it, so a damaged entry hid every set after it. It steps over
one now. `extent` refuses a set with no Stream, `find` folds A to Z alone
as fsd does (it folded all of Unicode), and `Volume` refuses a FAT32 volume
of sectors other than 512 bytes, which `fat32img` cannot read. A second
review, of that fix, found the same fold missing in `Volume.file_chain`,
`test-write-walk` and `test-grow-dir` (all three now use `exfatimg.fold`),
`entry_set` counting a name in characters and hashing it with every case
folded (NameLength is in UTF-16 units now, and the hash folds a to z alone,
byte for byte the same sets for the ASCII names the rigs plant), and
`test-stale-cursor` reading the listing outside the guard that turns a
damaged disk into a failed check. On the host the new `Volume` gives the
same listings as the old for 748 entries of `espexfat.img` and `esp.img`,
and the same bytes for 2,141 FAT32 chains, rerun after each review.

**exFAT's disk refuses a write to a read-only volume (2026-10-27).** A
volume with no usable bitmap, two FATs or a root fsd cannot record whole is
read-only, and until now that rested on each of the seven public writers
asking `writable()` first. A writer that forgot would have written to a
volume whose live bitmap fsd cannot tell. `Fs` now holds its disk through
`gate::Gated`, in a module of its own, whose `write_sector` refuses until
the end of `mount_at` has settled the volume writable. It is settled once,
and a later call changes nothing. `writable()`, `read_only()` and the
allocator all ask the gate, so the allocator answers read-only where it
answered "disk full". No writer changes fsd's state before its first write
except to drop a cursor, so a forgotten check is refused at the first write
through `Fs`'s disk with nothing changed. A `Disk` of fsd's own is still
nameable anywhere and passes the gate (roadmap). With every early check
removed, the read-only boots of `make test-long-set` and `make
test-volume-bound` still pass; with the gate's two checks removed as well
(its write check and the allocator's), 14 checks fail, a `touch` and a `mv -f` written to read-only volumes. A high
review found the first version's claims went past `Fs`'s own disk, the
allocator answering "disk full" for a read-only volume, writability kept
in three places, and a gate any function could open.

**No filesystem arm can make a disk handle of its own (2026-10-27).**
`disk::Disk` was a unit struct, so any code in fsd could write the disk
through one, around exFAT's gate among other things. A `Disk` now has a
private field and is not `Clone`, and it is made only by
`disk::Device::disk`. fsd's `main` claims the one `Device` at its start
(a later `Device::claim` answers `None`, and `main` then says so and parks)
and lends a `Disk` from it to each mount and to `erase`, `partition` and
`format`. The table-rewritten flag is a field of `Device`, no longer a
static. `vfs`'s `mount`, `first_mounting`, `probe` and `mount_partition` take
`&Device`. Every `BLOCK_*` call, and the `MOUNT` rescan that swaps the
device under every `Disk` (now `Device::replace`), goes through `disk.rs`'s
own private `svc`. The crate's `syscall4` and `syscall5` take their number
as a constant and assert in a `const` block that it is none of those, so an
arm cannot reach the disk through fsd's syscall wrappers either: such a call
does not compile. `Device::replace` refuses the rescan itself while a disk
filesystem is mounted, where its caller used to be the only check. The seven
filesystem modules forbid `unsafe` code, which none of them used, so none can
write an `svc` of its own or make a `Disk` from nothing (`zeroed`). `make
check-disk-handle`, run by `make test`, builds a copy of fsd with each
spelling an arm might write (a `Disk` or a `Device` made by hand or cloned,
a `Disk` from `new`, `Default`, or `zeroed` in each module, the modules read
from `src/`, the private `svc`, an `svc` of its own, and `MOUNT` and every
`BLOCK_*` call syscall-abi defines, read from it, through the wrappers) and
requires each to fail; two text checks add what no build sees, that only
`Device::disk` returns a `Disk` and that no arm names `Device`.
`Device::replace` takes the whole mount table by its type, and
`device_replaced` is private to `disk.rs`. It
fails itself with `Disk` given a constructor and `Default` and `Device`
`Clone`, with the asserts removed, with `MOUNT` dropped from the list, with
a `BLOCK_*` call added to syscall-abi alone, and with one module's `forbid`
lifted, a new module lacking it, a second function returning a `Disk`, or
an arm naming `Device`. It builds rather than checks: the assert is evaluated only when the
wrapper is instantiated. A `Device::claim` answering a second caller is seen
by no check. A high review found the first version left the `BLOCK_*`
calls open through `syscall4`, its compile controls run once by hand, and
fsd's docs saying it keeps no static state; a medium review of the fixes
found the refusal a run-time one no check saw, `MOUNT` left open, and the
constructors and `Device`'s clone untested; a second medium review found the
list of calls kept by hand, `unsafe` open to every module, and the
rescan's precondition left to its caller; a third, aimed at `main.rs` and
the check, found the module list and the `Device` literal kept by hand, a
new way to return a `Disk` unseen, the assert matched by rustc's layout, and
`device_replaced` public. It also found that the
table-rewritten flag resets on a restart of fsd while the kernel keeps its
answer, older than this change (roadmap). Behaviour is unchanged: `make
test-blank-disk`, `test-mount-gate`, `test-probe-ioerr`, `test-unmount`,
`test-boot-partition`, `test-volume-bound` and `test-long-set` pass.

**fsd's read-only gate asks every tree (2026-10-28).** `refused_read_only`,
which refuses every verb that may change the disk (`mutates`, default-deny),
refused only on tree 0 mounted read-only as D5's fallback. A volume an arm
mounted read-only, exFAT's, was refused only inside the arm, at its disk
gate. The gate now takes the mounted filesystem as a required parameter and
refuses on any tree whose `read_only()` answers, before `check_access` and
before the arm; on the fid path the mount is looked up first so the gate can
ask it. exFAT's disk gate stays as the second line. `partition`, `format`
and `erase` are FSOP_* verbs and are not touched. `make test-long-set` and
`test-volume-bound BESIDE` pass, and pass again with exFAT's disk gate and
every early `writable()` check removed; with the verb gate's new arm removed
as well, 11 checks fail, each refused write answered as a disk I/O error
and written. Since then no boot reaches exFAT's disk gate, the second line:
it is graded by no check (roadmap). From the high review of #361. Its own
high review found the gate refusing an existing file opened with
`O_RDONLY|O_CREAT`, which POSIX answers EROFS only when the file would be
made (on tree 0's fallback since the gate was written): `OPEN_CREATE` alone
now passes the gate, and `NP_OPEN` asks `tree_read_only` before it creates.
`/proc` now answers `read_only()`, so the gate covers it too, and the verb
is asked before the tree's state. `/bin/CCREAT` (`libc/ccreat.c`) opens a
path that way; `make test-long-set`'s read-only boots and
`test-boot-partition`'s disk-badroot run it on an existing file and a
missing one. The medium review of #364 found the rule spelled two ways: the
create refused by a second check inside `NP_OPEN`, after the fid table's
checks, an I/O error answered as EROFS, and `check_access`, the fid's write
check and the host peer still taking `O_CREAT` as a write. The rule is one
function now, `ninep_abi::open_changes(flags, exists)` (writing or
truncating always, creating only a missing file; `exists` required), in
place of `open_writes`. The gate (`mutates` folded into it) stats the path
when the open would only create, answers EROFS for a missing file and the
stat's own error otherwise; `check_access` asks for `w` only by that rule,
so an ordinary user opens a file it may read with `O_RDONLY|O_CREAT`; a fid
writes only if it was opened with `OPEN_WRITE`, which that open makes
load-bearing; and `np9p_server.py` answers the same, with a row in its
`--self-test`. `ccreat` names the call that failed and gained `-w`, VRUNS
runs it too, and `test-cerrno`'s `user` boot checks that `/etc/passwd`
reads, that a write through the fd is EBADF and that a missing `/etc/newf`
is EACCES. A second medium review found the existence asked by a stat in
each of the three places, a failed one counted as missing, and the gate
answering a missing name before `check_access`, so a caller who could not
search a directory heard which names were in it. An `NP_OPEN` now makes one
stat (`Found`), read by `check_access`, the gate and the handler, and a
failure other than not-found answers its own status after the ancestor
search; the gate runs after `check_access`, root still refused; a create in
a missing directory answers ENOENT, as on a writable tree; a malformed path
FS_ERROR; and an open that asks neither to read nor to write is refused
for every caller before anything acts. `O_EXCL`, which libc drops, and a
directory opened as a fid are on the roadmap. A third medium review found
that last refusal, made in the handler, answering FS_ERROR for an existing
name and `check_access`'s FS_ERR_PERM for a missing one, the same leak by
another door: it is made first in `handle_ninep` now, with the malformed
path, the same answer for every caller and tree. `Found` carries the path,
parsed once; the gate answers ENOTDIR when the parent is a file; the host
peer takes the root as the parent of a path with no `/`, as `parent_of`
does; and `test-cerrno` waits for each `ccreat` line and reads
`/etc/passwd`'s size off the image.

**`O_CREAT|O_EXCL` answers EEXIST (2026-10-28).** libc dropped `O_EXCL` and
the wire had no flag for it, so an exclusive create of an existing file
opened it on every tree, and the lockfile idiom believed it had made the
lock. `OPEN_EXCL` (16) is in ninep-abi, `libc/include/sys.h` and
`np9p_server.py`, pinned by `check-wire-constants.py`; libc sends it beside
`O_CREAT` only, and fsd refuses it alone as malformed, first, with the open
that asks neither to read nor to write. For a name that exists, a file or a
directory, fsd answers in one place, `exists_answer`, before `check_access`:
EEXIST to a caller who may search the ancestors, FS_ERR_PERM to one who may
not. It asks neither the file's own mode nor the read-only gate, as POSIX
and Linux give EEXIST for a file the caller may not read and EROFS only for
a file the open would make. The first build skipped the file's mode inside
`check_access` and answered EEXIST after it. The control removing that
answer left the skip standing, and `user` opened `/etc/shadow` for writing
and wrote it. Removing `exists_answer` now leaves `check_access` as it was.
The host peer answers the same, with six self-test rows, and now refuses
an open with no access mode first, as fsd does (it answered OPEN_CREATE
alone of a missing file read-only). `ccreat -x` opens
`O_WRONLY|O_CREAT|O_EXCL`. In `test-cerrno` a lock is made and then
refused, on FAT32 as root and ext2 as `user`, and `/Users` and
`/etc/shadow` answer EEXIST. In `test-long-set`'s read-only boots VG
answers EEXIST and a missing VX EROFS. Controls: libc dropping the flag (4
checks fail), fsd's answer removed (4, `/etc/shadow` EACCES and not
written), the answer after `check_access` (2), and the answer after the
read-only gate (5 in `test-long-set`). The search check itself is graded
by no boot (roadmap). The high review of #367 found unknown flags ignored,
so a new one could not fail closed: fsd and the host peer now refuse any
bit outside ninep-abi's `OPEN_FLAGS`. It also found `exists_answer` copying
`check_access`'s preamble and its stat rule: it now asks `check_access` for
`NP_STAT` on the same path. Those two refusals in fsd are graded by no
boot either.

**exFAT's disk gate is graded again (2026-10-29).** Since 2026-10-28 fsd's
verb gate refuses every change to a read-only tree before the arm, so no
boot reached exFAT's own refusal, the second line (`gate::Gated`, its write
check and the allocator's). fsd's `disk-gate-rig` feature leaves the arm out
of `tree_read_only`; `make fsd-disk-gate-bin` builds it into
`target/disk-gate`, apart from the shipped `fsd.bin`, and it prints a line of
its own at startup. `make test-disk-gate` (`test-long-set.py --disk-gate`)
puts it on a copy of `esp.img` and runs the five read-only boots on it with
their checks unchanged, and each boot must print that line; every boot of
the ordinary `test-long-set` must not. Controls: with every early
`writable()` check removed it passes (the gate holds alone, 44 checks); with
the gate's write check and the allocator's removed as well, 22 fail, each
write answered as a disk I/O error and written, VF lost and fsck_exfat
dirty; with the shipped fsd staged, each boot's line fails (5). A boot flag
was the other way past the verb gate, and was not taken: a file on the disk
would switch a gate off in the fsd that ships. From the high review of
#364. The medium review of #371: the build line was checked by six of the
fourteen ordinary boots, and every boot records its transcript now, checked
in one place; the gate mode had shared test-long-set's scratch image and
transcripts, and keeps its own (`build/test-disk-gate*`), reporting as
`test-disk-gate`; its ESP copy is removed on a failure too, the assembled
disk after the run, and macOS's sidecars before the detach, so the ESP
holds `esp.img`'s files and no others. The five boots are the whole of
what it grades: `test-volume-bound`'s BESIDE is not booted on the rig's
build, a roadmap item. The second medium review of #371: each boot must also print
fsd's ready line, so a boot that died before fsd spoke is not taken for the
shipped build; `make test` checks fsd with the feature, which nothing else
built (fsd reads it through `cfg!()`, so what that check alone sees is the
feature renamed or dropped); the mode is run through `make` alone, which rebuilds the rig's fsd
and names it to the script, so a stale build is never staged and the path is
spelled once; and its prerequisites are `esp.img` and the exFAT partition,
not the `espexfat.img` it never read.

**A directory opens for reading alone, on fsd and the host peer
(2026-10-29).** fsd gave a fid for any `NP_OPEN` of a directory, so
`open("/etc", O_WRONLY)` returned a descriptor whose first write failed,
where POSIX answers a write, read-write or create open of a directory EISDIR
at the open. fsd now does, beside `O_CREAT|O_EXCL`'s EEXIST and through the
same `exists_answer`: EISDIR to a caller who may stat the name and EACCES to
one who may not, before `check_access`'s mode check, the read-only gate and
the fid table, as Linux's `may_open` orders them (the review of #370 found
the first build's refusal after them, so `user` got EACCES for `/etc`). The host peer
(`np9p_server.py`) refused every open of a directory, the disagreement the
second medium review of #364 found: it now gives a fid for reading, whose
`NP_PREAD` is EISDIR and whose `NP_FSTAT` says a directory, and a write,
truncate or create of one is EISDIR before its read-only refusal.
`test-cerrno` checks four such opens of `/etc` as root on FAT32 and ext2 (45
checks each), and as `user` through `/bin/OPENPROBE` `/etc` opened to write,
truncate and create (EISDIR) and to read (opened), and `hid/d` opened to
write before and after `hid` is 0600 (EISDIR, then EACCES); `test-long-set`'s
VRUNS boot opens `/etc` for writing on a read-only exFAT (EISDIR, not
EROFS); the peer's self-test makes a directory's fid round trip. Controls:
fsd's refusal removed (3 root checks a boot and 4 of `user`'s fail; the
truncate open is still refused by `write_file`), the refusal after the gates
as first built (`user`'s `/etc` write and truncate, and VRUNS), the refusal
without the stat rule (`hid/d` after the chmod), and the peer's mask cut to
create alone or put after its read-only refusal (its write and truncate
rows). The second medium review made the mask one constant,
`ninep_abi::OPEN_DIR_REFUSED`, host-tested to equal `open_changes` of a missing
name over every flag combination, with `check-wire-constants.py` now reading
`A | B` masks on both sides and comparing it and `OPEN_FLAGS` with the peer's
(fails with the peer's cut to create alone, or to write and create, and
ninep-abi's widened by `OPEN_EXCL`, which fails the host test too). fsd's
`Found` holds one `Result<Kind, u64>` (missing, file or directory), so a
directory cannot be written beside a missing name, and `NP_OPEN`'s doc says
`OPEN_EXCL`'s EEXIST comes first, as on Linux. Of the four root opens only
three grade the refusal: the truncate one guards `write_file`'s own refusal
of a directory, and the truncate open only the refusal catches is `user`'s
through `openprobe`. The roadmap also records Hans's
decision to keep the size-0 exFAT entry's cluster as a leak.

**fsd's three `NP_OPEN` refusals are graded (2026-10-29).** `/bin/OPENPROBE`
sends one raw `NP_OPEN` with any flag word and prints fsd's answer by name.
`test-cerrno`'s ext2 boot drives it as `user`. `O_CREAT|O_EXCL` of
`/Users/user/hid/f` answers EEXIST while `hid` is searchable and EACCES once
it is mode 0600, as does a missing name beside it. `OPEN_EXCL` without
`OPEN_CREATE` answers FS_ERROR for an existing and a missing file, and so
do flags 32 and bit 63, where a plain read open of the same file opens.
The probe makes its own `MSG_CALL`, so a call fsd never answers prints `no
answer`, not the `FS_ERROR` ulib's `np_call` gives for one, and `ls -l` must
show `hid` at `drw-------` before the refusal is read. Controls:
`exists_answer` answering EEXIST to everyone (1 check fails), `OPEN_EXCL`
alone accepted (2: EEXIST and ENOENT), unknown flags accepted (2: both
opened), fsd panicking on `OPEN_EXCL` alone (2: `no answer`, the supervisor
restarting it), and the rig's chmod made 700 (3, the listing among them).
From the high review of #369.

**Read-only is a property of the mount (2026-10-30).** fsd kept D5's
fallback in a static, `ROOT_READ_ONLY`, stored by `try_mount` and cleared
by hand in `FSOP_UNMOUNT`, and the verb gate asked it beside the arm's
`read_only()`. `vfs::Mount` now holds the filesystem and fsd's own reason,
both private, and only vfs's mount paths make one, so a fallback cannot come
up without its reason, no volume can be put under another's, and the reason
goes with the mount. The gate asks `Mount::refuses_changes`, written in
terms of the mount's one `read_only`, and the arm's `read_only()` is private
to vfs, so nothing outside it can ask the arm alone. The mount lines get
both reasons (`Mount::reasons`): D5's before the mount line, now in the
`fsd: mounted read-only: ` form, and the volume's after it, so a fallback
that is a read-only exFAT says both. `make test-boot-partition` reads the
new text, and its new disk-untyped boot (disk-badroot with the root typed
0x07) prints the untyped rule's reason, which no boot did; with D5's half
taken out of `refuses_changes` four checks fail (root's `touch` and the
EROFS create on disk-badroot, disk-data-badroot and disk-data-unknown), and
with D5's reason printed after the mount line two (the order, on
disk-badroot and disk-untyped). From the high reviews of #364 and #373.

**BESIDE's write is graded on exFAT's own gate (2026-10-30).** BESIDE, in
`make test-volume-bound`, is an exFAT mounted read-only because its bitmap
entry claims the next partition's first sector: the volume where a write
past the gate would land on another partition. Its refusal was graded on
fsd's verb gate alone. `test-volume-bound.py --disk-gate` now boots it from
a copy of esp.img carrying fsd's `disk-gate-rig` build, whose verb gate does
not ask an arm, so the refusal is exFAT's own, and `make test-disk-gate` runs
it after test-long-set's mode, exiting with the worse of the two. What both
modes share, the build's line, the staged ESP and the check of which fsd a
boot ran, and the flag's handling, is `scripts/diskgate.py`, moved out of
test-long-set. Every boot of `make test-volume-bound`, all fourteen, now
checks that the shipped fsd ran and said it was ready, and BESIDE in this
mode that the rig's build did. `make test-disk-gate` needs e2fsprogs since,
for BESIDE's ext2. Controls: with
exFAT's gate removed (`writable()`, the allocator's check and
`Gated::write_sector`'s), BESIDE in this mode fails one check, its write
answered as an I/O error, the next partition kept only by
`bitmap_sector_lba`'s bound, while BESIDE on the shipped fsd still passes;
with the shipped fsd staged, the build check fails. From the medium review
of #371.

**No rig loads another as a module (2026-10-30).** `test-write-walk` and
`test-fat-link` ran `test-spawn-reads.py` through `importlib` to take four
host helpers, `partition`, `exfat_layout`, `exfat_chain` and
`place_mounted`, so a change to that rig's internals could break their
imports, the trap #358 closed for the exFAT rigs. The four are
`exfatimg.py`'s now, unchanged but for the mount point's prefix, and all
three rigs call them there. All three pass; two counts differ from the
recorded ones (the exFAT chain's 7 FAT sectors in test-spawn-reads, 6
before, and test-write-walk's 775 on fat32-same, 774 before), and `main`'s
scripts on the same images read 7 and 775, so the images moved them.

**The kernel answers the boot partition from the table as it stands
(2026-10-30).** fsd stopped trusting `BLOCK_BOOT_START` after its own
`erase` or `partition` by a flag of its own, which the supervisor's restart
of fsd cleared, so a restarted fsd took the start read from the old table at
boot again. Now the kernel keeps no start: each `BLOCK_BOOT_START` matches
the partition the firmware named against the device's table, so a rewritten
table is answered as rewritten, and fsd's flag is gone. The first version
cleared the start at any write to sector 0 or 1; its review found that this
would make a kept ESP a root candidate once steps 7 and 8 write a table of
two partitions, missed a GPT read from its backup, and forgot on a rewrite
that changed nothing. The match reads only the table fsd reads the disk
by, GPT or MBR (so a backup header `erase` left at the disk's end names
nothing), a read failing twice is an I/O error that fsd's mount and format
refuse on rather than 0, and `partition` refuses a disk whose sector 0 will
not read and signs the table it writes with a new disk signature, never 0,
so no firmware node of signature 0 matches the new partition. fsd now says
after its mount line where the boot partition is, the start the root was
chosen by, `fsd: the boot partition is on this disk, at LBA 2048`, and
`make test-boot-partition`'s new disk-rewrite boot (`erase`, `partition`,
`format`, `mount -a` and a write on the boot disk) requires that line at
boot and not after the rewrite, and the new table's signature read on the
host. From the medium review of #362.

**exFAT sets a request's FAT entries and bits a sector at a time
(2026-10-31).** Every FAT entry exFAT set was a FAT sector write of its own,
and every cluster allocated a bitmap read and write, the scan starting at the
bitmap's first byte, so a request that set hundreds of entries was hundreds
of USB round trips on the Pi's stick: a gap fill of up to `MAX_GAP_FILL` (1
MiB), a whole-file write, or `ensure_chained` linking a contiguous file at its
first append (thousands of clusters on a camera's file), any of which could
pass the supervisor's wedge limit with its chain half linked. Such a request
is now a FAT batch (`in_fat_batch`): `write_fat_entry` leaves the entry in the
FAT cache, written when the cache moves to another sector or the batch ends;
the allocator holds its bitmap sector, written before any FAT sector
(`flush_fat`), so a link never reaches the disk before its cluster's bit; and
its scan goes on from its last find, since nothing is freed inside a batch
(`clear_bit` refuses there). The set naming the chain is written after the
batch, so the disk gets bits, then links, then the set, as before. The new
`make test-alloc-batch` fills the bitmap's first sector to 128 free clusters,
then grades a 1 MiB gap fill across it and the first append to a 2 MiB
contiguous file: 14 FAT writes, 5 bitmap writes and 4 bitmap reads in exactly
the batch's order, where `main` made 1,025, 257 and 386; it fails too with the
scan starting at byte 0, with the FAT written before the bits, with the set
written inside the batch and with nothing written at the batch's end. A
link reaches the disk only after the entry it names (`extend_chain` sets the
new cluster's end of chain first, and the cache's move writes it), so a flush
the disk refuses leaves a chain ending at an end of chain; the rig's model
asserts it. A refused flush drops the chain cursors with the cache, and
outside a batch a FAT sector holding unwritten entries is refused at a move
rather than written ahead of the free's cleared bits (with the free's own
flush removed, `rm` answers an I/O error instead). A gap fill still writes
every data sector, 2,048 for 1 MiB, measured inside the wedge limit on QEMU,
not on the Pi; `ensure_chained` writes none. A chain's head is no link: its
end of chain waits in the cache too, so a refused first flush left its old
entry on the disk and `write_chain`'s give-back walked a stale link there into
a live file (four clusters of 2 KiB on a volume of 512-byte clusters, the
third medium review of #380). The batch now answers `BatchFailed`, saying
whether a refused flush lost entries (also when the work failed first), and
the give-back leaks the chain when it did. The new `make test-batch-refused`
is the first rig to refuse a FAT write: on QEMU's blkdebug, the first write of
two FAT sectors of a 512-byte-cluster exFAT failing once, a whole-file write
of 2 KiB from a cluster whose entry the host linked into a live file must
leave that file whole, and a retried append after a refused one must chain
both clusters; it fails with the give-back ungated and with the cursors kept.
`cursorprobe whole` is its whole-file writer. From the high review of #380:
a FAT sector refused at a move outside a batch is dropped with the cursors
(kept, it refused every later FAT read until fsd restarted), and
`ensure_chained` leaves the write cursor on the run's last cluster, so the
first append to a contiguous file no longer reads every FAT sector it just
linked again (about a thousand on a 4 GiB camera file; `test-alloc-batch`
fails on the order without it). From the medium reviews of #379 and #380 and
the high review of #380.

**exFAT frees a chained file a sector at a time (2026-10-31).** A removal,
a replacing `mv` or a truncation of a FAT-chained file (every file fsd
writes) read and wrote a bitmap sector and wrote a FAT sector for every
cluster it freed, three round trips a cluster on the Pi's USB stick, so an
`rm` of a large file could pass the supervisor's wedge limit and have fsd
restarted in the middle of the free. The walk now keeps the FAT sector it is
zeroing (the FAT cache itself) and the bitmap sector it is clearing, and
writes the FAT sector when it moves to another or stops, the bitmap sector
written first each time, so a free cut short leaves a stale link in a free
cluster, which exFAT ignores, never a zeroed entry with its bit still set.
A chain fsd's first-fit allocator laid down in order costs a write or two a
sector, and two files grown in turn share theirs. Every FAT entry is still
set in one place (`patch_fat_entry`, under `write_fat_entry` and the free
alike), and a contiguous run's bits are cleared the same way, each sector
found once. The new `make test-free-chain` removes a 1 MiB file and an
interleaved pair, 280 clusters: 10 FAT writes, 10 bitmap writes and 3
bitmap reads, where `main` made 280 of each, and the writes in the order
that puts every bit on the disk before its FAT entry's zero
(`disktrace.py` keeps the write order now). Deferred by Hans on 2026-10-23,
from the altitude review of `fix/exfat-vendor-alloc`; the order and the one
FAT writer are the medium review of #379.

**A failed exFAT FAT batch gives back its clusters by their bits
(2026-11-01).** A batch that failed gave back its clusters by a walk of
the FAT on the disk, or not at all. `write_chain` walked its chain from the
head, and since #380 skipped the walk whenever a refused flush had lost
entries (`BatchFailed`), so the whole chain leaked. `write_at` gave back
none of the clusters it linked past the file's size when a data write
failed part way, a leak older than the batch. The batch now records the
clusters its allocator hands out as runs (`Taken`, 32 runs in about 270 bytes:
inside a batch the scan only goes forward, so neighbouring finds extend a
run). A batch that fails clears their bits and walks nothing, after its FAT
sectors are written or dropped. It writes one FAT entry first: the end of
chain of the file's last cluster that `write_at` linked on from, without
which fsck_exfat follows the link past the size and finds the clusters free.
If that write is refused nothing is given back. A find past 32 runs is not
recorded and leaks, as every failed batch did before. `BatchFailed` and
`fat_lost` had no other reader and are gone. `make test-batch-refused`
checks the HEAD and CURSOR clusters taken again by later commands. Its new
GAP case refuses a gap fill's data write: the file is as it was, its chain
cut back, the fill's clusters free, and fsck_exfat clean after the boot,
which the rig did not ask before. It fails with the give-back removed (8
checks), with the end of chain not written back (2) and with both cursor
drops removed (7). From the high review of #380. The high review of #382
found three more things, now fixed. When the set write after a successful
batch is refused, `write_at` gives back the same way: the record stays until
the next batch. `write_file`'s replace frees its new chain by a walk, as its
create does. Both had leaked. The cut cluster is named by `write_at_chain`
rather than inferred from the record, which a find past 32 runs is not in.
Each run is cleared on its own, so a failing bitmap sector loses only its
runs. The rig gains SET and REPLACE, each a set write refused after its
batch; with every give-back, the next command takes the same clusters
again. The rig then fails with the give-back removed (10 checks), the end of
chain not written back (3), no cut cluster named (3), `write_at`'s
give-back after a refused set removed (4), the replace's free removed (2)
and both cursor drops removed (9).

**exFAT's FAT batch is a type, not a mode flag (2026-11-01).** A FAT batch
was a `fat_batch` flag on `Fs`, which changed what four methods did, and its
two rules (nothing frees inside a batch; nothing leaves a FAT sector with
entries not yet written outside one) were held by refusals answering an I/O
error. A later change breaking either would have shown the user a failing
disk. Now `batch::FatBatch` lives in a module of its own, as the disk gate
does, and holds the only `&mut Fs` while the batch runs. Every FAT entry
a batch sets is set inside that module (`write_chain`,
`file_step`, `extend_chain`, `link_run`); `write_at`'s walk, outside it,
reads the volume through `&Fs` and can only take a cluster, step the file's
chain, chain a contiguous run, write data sectors and leave the write
cursor. A free inside a batch, a batch inside a batch, `Fs`'s own FAT
writer, allocator or disk inside one, an entry set or the cut cluster named
by hand, and a `FatBatch` made by hand no longer compile, and
`check-disk-handle.py` builds each of those nine spellings on every `make
test` (with the field or the entry writer made `pub(super)` it fails on the
three they open). The cursor a body leaves is still its own to get right.
The two refusals stay as tripwires that no path reaches, and each prints a
line of fsd's own (`FAT_LEFT_UNWRITTEN`, `FREE_IN_BATCH`), as does
`batch::run` entered with a FAT or bitmap sector still held: with
`batch::run`'s end flush removed, the next read refused the sector left
behind and printed it. The high review of #383 narrowed the methods (an
entry writer taking any value, 0 among them, and a setter for the cut
cluster were open), split the line in two, made the spellings a check and
gave `write_chain` its first sector once a cluster again.
`make test` and the eleven exFAT rigs pass; `test-alloc-batch` fails with
that flush removed and `test-batch-refused` with the give-back removed (10
checks, as before the move). Asked by the second and third medium reviews
of #380.

**exFAT's allocator keeps its hint across requests (2026-11-01).** Only a
FAT batch went on from its last find; every other allocation (`mkdir`, a
directory's growth, a one-cluster write) scanned from the bitmap's first
byte, on a nearly full stick a USB round trip for every bitmap sector before
the first clear bit. `alloc_from` is now kept until a free lowers it:
`clear_bit`, the one place a bit is cleared (a free, a give-back), sets it
no higher than the freed cluster's byte, so every byte below it is full and
placement is first fit as before. A bitmap sector the disk refuses
lowers it too, to the sector's first byte (`end_alloc_hold`), since the
bits the allocator set there stay clear on the disk; the high review of
#384 found the hint left past them, those clusters unused until a wrap.
No boot refuses an allocator's bitmap write, so that is reasoned, not
graded. The scan wraps to byte 0 before it answers `DiskFull`, as FAT32's
does; while those rules hold the wrap finds nothing, and no boot reaches
it. A request that finds the volume full reads every bitmap sector once,
the hint's sector to the end and then the sectors before it, as one scan
from byte 0 did (from the hint's byte the wrap read the hint's sector
twice: the medium review of #384). `test-alloc-batch`'s model starts the
hint at the setup's last find, read off the base boot's disk, and refuses
a wrapped find. Neither the refused write's lowering nor the wrap can be
failed by any rig; the roadmap held a case for the lowering, found on
2026-11-02 not to separate it (see the entry below), and holds the wrap's
own item. `test-alloc-batch`'s second request now reads 3 bitmap sectors
where it read 4, and reads 4 again with
the hint set back to 0 when the allocator lets go of its sector;
`test-stale-cursor` fails 4 checks with the lowering removed (a removed
file's cluster not reused, so its stale cases are not built).
`test-batch-refused` passes with it removed: its given-back clusters lie in
the bitmap byte the hint is already on. `make test` and the eleven exFAT
rigs pass. From the third medium review of #380.

**`partition` refuses a GPT disk (2026-11-02).** `partition` writes
sector 0 alone, so on a GPT disk not erased first the primary header at
LBA 1 still said "EFI PART": fsd's `discover`, `format`'s refusal and the
kernel's `BLOCK_BOOT_START` went on reading the old GPT, and the MBR just
written was invisible, with `partition` answering success. fsd now asks the
same `is_gpt` test `format` and `mount` use, and answers
`FS_ERR_NOT_SUPPORTED` (an I/O error when the test would not read) with
nothing written; the shell says the disk holds a GPT and to run `erase disk`
first, which zeros both sectors the test reads. `make
test-boot-partition`'s gpt-format boot runs `partition ext2` before its
`format` and reads sectors 0 and 1 back as built; with the refusal removed
exactly those two checks fail. From the third medium review of #377.

**exFAT's allocator keeps its lowering for a refused bitmap write
(2026-11-02).** No rig can fail `end_alloc_hold`'s lowering of the hint to
a refused bitmap sector's first byte. It was removed on that ground and put
back the same day after a medium review, as the local guard of the
invariant that every byte below the hint is full. Its doc is the one
statement of why; the roadmap item is settled as unriggable, and the wrap
before `DiskFull` has its own item. No behaviour changes.

**Pointers to a document's section are checked (2026-11-03).** Thirty-four
comments in the code named sections of `CLAUDE.md` that had moved to this
file or to `boot-history.md`, or were gone; #390 repointed them, and its
high review found five whose named entry did not hold the claim, one of
them a comment saying the spawn allocator never frees. The documents had
about thirty more. `scripts/check-doc-pointers.py`, run by `make test` and
`make check-doc-pointers`, finds every pointer of that shape in the
tracked source and documents (the dated records skipped) and fails when the
file holds no heading or bold lead-in with the quoted name; a name that
several of them contain must equal one whole, since its high review found a
renamed "Phase 4" passing on the cluster's 4a and 4b. It was seen failing
with a heading renamed, with bold markers paired across a whole file, and
with its extractor broken. It checks the name, not what the
section says. The documents' dead pointers are repointed, and so are the
unquoted references that sent a reader to `CLAUDE.md` for history.

**The documents and the site drop the em dash (2026-11-03).** The living
documents, the code's comments, `CLAUDE.md`, `README.md` and the site's
guide, reference and research pages follow the no-em-dash rule, each dash
rewritten by hand as a comma, colon or period (#394 to #403). The dated
records keep their punctuation as written, as do the site's postmortem
pages, which abridge them; `CLAUDE.md`'s "Prose style" section names both
(#394, #404). Page titles on the site now separate with a middle dot
("Glossary · Ouroboros"). No behaviour changes.

**`make bootstick` writes a real stick (2026-11-04).** The first stick
written, the Pi's Lexar, failed its read-back: macOS mounts partition 1 as
soon as `dd` gives the disk a table, and its mount wrote six sectors there
(`.fseventsd`, the FAT's dirty bit, FSInfo) before the comparison.
`bootstick.py` now blanks sector 0 by a write of its own, zeroes the disk's
last MiB, writes the image with sector 0 still blank, reads it all back,
and only then writes the MBR and reads that sector back alone; macOS's own
writes come after the check, and `EJECT=1` asks again while it mounts.
`make test-bootstick` attaches one image the way a real stick is, mounting
allowed, and checks the mount happened (50 checks). The same stick, re-staged
over its own table, wrote and ejected cleanly (#406).

**One stick boots the Pi 4 and Parallels (2026-11-04).** The stick `make
bootstick PI=1` writes booted the Pi 4 with no card in the slot (`USB boot
mode 2`) to a login on its own ext2 root, and with the card in, the firmware
booted the card and the kernel mounted the stick's root. On Parallels 27.1
the stick, chosen in the firmware's Boot Manager, booted its own kernel to
its ext2 root, `fsd` reporting the boot partition on the same disk. The
records are `testing-pi4.md` and `testing-parallels.md`.

**The kernel probes virtio-mmio only where the firmware declares it present
(2026-11-04).** Since Parallels Desktop 27.1, every Parallels boot halted
with a synchronous external abort at `0xa000000`: the kernel scanned QEMU's
hardcoded virtio-mmio slots whenever it found a serial console before the
exit, and Parallels' VM now has one. A new pure crate, `amlscan`, walks the
DSDT and every SSDT together from their top level, as a parser loads them,
and finds each `_HID "LNRO0005"` device with its registers and interrupt;
a device counts only when nothing in the tables was unseeable and its
`_STA` is absent or a constant saying present that no method names, since
Parallels declares a virtio GPU behind a `_STA` method that faults in a VM
without one. `virtio_mmio::find_device` reads only that list, the NIC's
interrupt is the declared one and is enabled only as an SPI the GIC
implements, and config space is reachable only through the length the
declared block was checked against. QEMU's 32 transports are found as
before; Parallels and the Pi probe none (#407, #408).

**A program's newline starts a new line on the serial console (2026-11-06).**
The kernel's UART drivers turned their own `\n` into `\r\n`, but a
program's output, which reaches the console as bytes through `cond`'s
`CON_WRITE`, went out bare, so on the Pi's serial line `cat` printed each
line where the last had ended. The translation now happens once, in the
kernel's `console::write_out`, for every writer and every console driver,
with a `\r` at the end of one write and a `\n` at the start of the next
going out as one `\r\n`. Only the console's two syscalls reach it, never a
file, a pipe or the network, so binary data is untouched. `tcgetattr` now
reports `OPOST | ONLCR`. A Pi boot printed 13 bare `\n` before the fix and
none after (#410).

**The Pi 4 runs from its SD card alone (2026-11-06).** Until now the Pi's
card only carried the firmware and the kernel, and the system lived on a
USB stick. The kernel now drives an SD card on a standard SDHCI controller:
QEMU's `sdhci-pci`, and the Pi 4's EMMC2, found by its ACPI declaration
(`BRCME88C`). It reads and writes one sector at a time by PIO, and never
writes the card's firmware partition or the partition table that finds it,
so the Pi's `RPI_EFI.fd` and its settings stay intact. `make bootstick
PI=1` now writes a Pi card as the one disk, firmware partition and ext2
root, carrying the card's own firmware files whole. A card staged that way
booted the Pi to a login with no stick, kept a file written on it across a
power cycle, and stayed the root with a stick in a port. A card that is the
boot disk goes in ahead of a stick only when it holds a root with a
filesystem on it, so a card as `make sdcard` stages it, firmware only,
still gives way to the stick that carries its root. `make run-sd` boots
QEMU with the root on an SD card, and `make test-sd` grades nine layouts
(#412).

## v0.23.0: multi-core, and DevTools's preprocessor and editor run here (2026-10-13)

Seventy-three pull requests over eight days, 2026-10-05 to 2026-10-12, #209
to #281: the storage server made safe under large writes and double mounts;
the C library made able to host Proem (now cpp) and Edit, the whole C-hosting
plan among it, ending in DevTools's preprocessor running here, with the C
headers on the disk and FAT32 names that keep their case; and the console and
keyboard made fit for a full-screen editor (all of Edit's request: cursor
addressing, the navigation keys, the screen size, Ctrl-C as a key and
`poll`), with a task's FP/SIMD registers saved across the kernel and keys
typed while a program is busy kept, ending in DevTools's editor running here
as `/bin/edit`. Then, on 2026-10-10, the multi-core arc on QEMU, from the
plan to programs running on every core (#258 to #266), and on 2026-10-11
the owner the spawn staging had owed since the arc's last step, then the
cores made readable from a shell, `/proc/cpus` and `ps` naming the core a
running task is on, and a cursor on the framebuffer console; the Pi 4 booted
the whole arc the same day, every line it owed (`testing/testing-pi4.md`
section 6), and Parallels on 2026-10-12 from its shell
(`testing/testing-parallels.md`, "Multi-core"), the day the arc closed with a
fair round for every core's tick and a pipeline's links granted by `SPAWN`
itself. **No wire flag day**: nothing in `ninep-abi` changed. The days'
records are in `docs/work-journal/`, one file a day.

**A large file no longer gets `fsd` restarted part way through (#211, #212).**
`cp` of a 758 KB file used to stop near 170 KB with `server slot 2 wedged`
and leave the file short. No request was slow: the supervisor saw a busy
`fsd` runnable at every tick, because a tick fired during a disk read lands
as it returns to EL0. A server that comes back to `msg_recv` now counts as
making progress. A FAT-sector cache and a free-cluster hint then keep each
write's cost flat (32 disk reads at 640 KB, where it was 353 at 160 KB), the
scan bounded by the volume's real cluster count, which the first version was
not.

**A partition is mounted once, and `unmount` clears every disk mount (#213,
#214).** `mount <n> <path>` on a partition that is already mounted binds the
same tree rather than a second filesystem over it; a partition mount needs
`/` first and never takes its slot. `unmount` drops `/` and every partition
mount, and the shell's own bindings to them; a file left open answers "no
filesystem" until closed, and its number is not handed to the next opener.
`erase`, `partition` and `format`, which had refused since `/proc` landed,
run after `unmount` again.

**Every program gets a 1 MiB heap, zeroed (#210).** Up from 256 KiB, so the
shell's redirect capture is 1 MiB too, and a program's region is zeroed
before it loads: a spawned program could read what the last one left in its
heap and stack. `make test-heap` checks both.

**`unlink`, `rmdir`, `rename`, `remove` and a sound `fstat` in the C port
(#215, #216).** Over operations `fsd` already had, with `errno` in picolibc
programs. `rename` replaces an existing file, answers `EXDEV` across mounts,
and `fsd` now refuses a directory moved into itself, which on ext2 had cut
the subtree off (the shell's `mv` included). `fstat` had written a picolibc
program's file size into `st_dev`/`st_ino`, the port having been built
against the wrong `struct stat`; it now zeroes what it does not fill, and
reports the file type everywhere. `make test-crename` checks all of it on
FAT32 and ext2.

**A C program's `main` receives its arguments (#219).** `crt0` builds `argc` and
`argv` from the kernel's store, the one Rust programs read, and calls
`main(argc, argv)`; until now it called `main(void)`. `/bin/CARGS` prints the
vector as `/bin/ARGS` does and `make test-cargs` compares them. Step 1 of the
C-hosting plan, and item 5 of Edit's console note.

**Every failure in the C file layer sets `errno` (#220).** `open`, `read`,
`write`, `close`, `fstat` and `lseek` now set it in a picolibc program, as
the path verbs already did: `ENOENT` and `ENOTDIR` from the server, which
Proem's include search reads, and the library's own refusals as POSIX names
them (`EBADF`, `EMFILE`, `EINVAL`, `EOVERFLOW`, `ESPIPE`, `EFAULT`). An
unknown `lseek` whence is refused rather than taken as `SEEK_SET`, `close`
reports a server's refusal, and `fstat` of a console fd says a character
device. `make test-cerrno` checks every
case on FAT32 and ext2. Step 2 of the C-hosting plan.

**A C program has its environment (#221).** `crt0` builds `environ` from the
kernel's store, so picolibc's `getenv` answers what the shell's `set` made;
until then it linked against picolibc's own empty `environ` and answered
every name as unset. Proem reads `SOURCE_DATE_EPOCH` through it. `make
test-cenv` compares a C `printenv` with `/bin/PRINTENV`. Step 3 of the
C-hosting plan.

**Reading a per-task store back accepts any buffer (#222).** `GET_ARG`,
`GET_ENV`, `GET_CWD`, `GET_NS` and `TASK_NAME` copy at most one entry, through
one kernel helper that checks containment over the bytes it copies. Until now
a capacity over the blanket 512 bytes was refused, which for `GET_ENV` meant a
buffer the size of the environment, and the refusal answered "no such entry".
`ulib::env_at` and `ulib::getenv` take a buffer the size of the store and
return the entry or value itself, so neither can pass off a cut one as whole,
and a spawner's count header claiming more entries than the store holds no
longer stalls them. `/bin/RDPROBE` reads all five with a 4 KiB buffer, and
`make test-cenv` checks its answers.

**`stat(path)` in the C library (#223).** One `NP_STAT`, the request `ls -l` makes,
so `stat` needs no read permission on the file and no free fd, as POSIX
says, and works on directories and the console binding; a path ending in
`/` must name a directory. `/net` answers `ENOSYS` until `netd` serves the
request under `/net/tcp`. `lstat` is the same, with no symbolic links here. picolibc references both. `make
test-cerrno` checks it as root and as an ordinary user. Step 4 of the
C-hosting plan.

**A C program can read the clock (#224).** `gettimeofday` and `clock_gettime` come
from the kernel's time since boot, so `time()` links and says 1970 plus
uptime: there is no wall clock yet. `make test-cclock` checks `/bin/CCLOCK`'s
clock against the host's over a timed gap. Step 5 of the C-hosting plan.

**The C headers are on the disk (#225).** `/include` holds picolibc's headers and a
generated `target.h`, `/include/clang` clang's freestanding ones, on the ESP
and the ext2 and exFAT images; `make test-include` checks every file on all
three. On FAT32, a name keeps its case: `fsd` reads the case flags macOS
writes for a lowercase 8.3 name, and writes them for one it creates, a
mixed-case name going to a long name, so `touch foo.txt` no longer lists as
`FOO.TXT`. Step 6 of the C-hosting plan.

**The C preprocessor runs on Ouroboros (#226).** `/bin/cpp` is DevTools's cpp,
built here by `make cpp-bin` with `/include` and `/include/clang` built in,
so `cpp hello.c` needs no options. Its output is byte for byte what the same
cpp writes on the Mac, and clang compiles it (`make test-cpp`). Steps 7 and 8
of the C-hosting plan: the arc's finish line.

**A task's vector registers survive the kernel (#227).** The
kernel saved only `x0`-`x30` on a syscall, a tick or an EL0 fault, on the
old reasoning that nothing used FP/SIMD. Everything did: the kernel's own
memcpy and struct copies run through `q0`, and every userland program keeps
values in vector registers, so one live across a syscall or a task switch
came back changed. Every resumable path now saves `q0`-`q31`, `FPCR` and
`FPSR`, and a task's `Context` carries them (800 bytes, was 272). Found
while building `cond`'s reverse video, whose second reversed glyph had two
rows wrong; `make test-fpsimd` (`/bin/FPPROBE`) checks it across a `YIELD`
and across preemption between two probes, and fails on a kernel without the
save (`q0` changed every round) and on one that drops only the FPCR or
only the FPSR restore.

**The framebuffer console takes cursor addressing (#228).** Item 1 of
DevTools's editor note: `cond` acts on `CSI row;col H`, `CSI K` and `CSI J`
in all three forms, and reverse video (`CSI 7 m`, off with `0`, `27` or a
bare `CSI m`), and parses `CSI ? 25 l/h`, `ESC ( B`, OSC strings and
`CSI 3 J` to nothing. Before, it acted on `H`
and `J` only and ignored their parameters. A glyph in the last column now
wraps late, at the next glyph, so a full-screen program can write the bottom
right cell without the screen scrolling. `make test-cond-vt` boots QEMU with
`-device ramfb`, where the shell's output reaches only the framebuffer, and
reads the screen back over QMP's `screendump`. It decodes each 8x8 cell with
`cond`'s own font and compares what `/bin/VTPROBE` drew with a model. It
fails with `main`'s `cond` and with the old immediate wrap.

**The arrow and function keys reach programs (#229).** Item 2 of
DevTools's editor note: the USB keyboard sends the VT100/xterm sequences for
Up, Down, Right, Left, Home, End, Page Up, Page Down, Delete, F2 and F3, which
`xhci.rs` dropped before. Every keyboard reader now goes through one filter,
the new pure `keyseq` crate: the shell's line editor and login's prompts and
`ulib::read_line` (`passwd`, `useradd`) drop each sequence whole, so a
password typed with an arrow in it means the same at both, and `more` takes
a sequence as one key. Until now an arrow typed on QEMU's serial line put
`[A` into the command. `make test-nav-keys` presses the keys through QEMU's
USB keyboard and checks the bytes `/bin/READKEY` reads, the shell, login,
`more`, and a password set at `useradd` with an arrow in it.

**A program can read the screen size (#230).** Item 3 of DevTools's
editor note. `CON_INFO`'s size fields, gated to `cond` until now, are open to
every task: three numbers fixed at boot, which grant nothing. A C program
asks the POSIX way, `ioctl(fd, TIOCGWINSZ, &ws)` from a new `<sys/ioctl.h>`,
which answers 0 by 0 on a serial console (its size is unknown, as on Linux)
and `ENOTTY` for a pipe or a file. Rust programs have `ulib::screen_size`,
and `more` now pages by the real height instead of assuming 24 rows. `make
test-cwinsz` checks both backends, the framebuffer read back by pixel.

**Keys typed while a program is busy are kept (#232).** Step 0 of the
Ctrl-C plan (`docs/roadmap/roadmap-ctrl-c.md`). The tick reads the keyboard
for a foreground program that is running rather than reading, so that
Ctrl+C ends a runaway loop, and until now it threw away every other byte it
read, and the waits for a child's exit and for a message did the same: a
key typed while an editor redrew was lost, and since #229 an arrow could
arrive as `[A`. Those bytes now wait in a 64-byte kernel queue for the
program's next read. Ctrl+C is still found behind a full queue, and it
flushes the queue, so what was typed before it never runs in the shell
after the kill. `make test-kbd-queue` types during `/bin/READKEY spin`, also
while the keyboard owner is blocked waiting for a message and while it exits
without reading, on QEMU's USB keyboard and serial line.

**The keyboard queue keeps keys whole (#233).** Half of step 3 of the
Ctrl-C plan. A key that does not fit in the full keyboard queue is dropped
whole rather than kept cut, and a Ctrl+C flush that cuts a key drops its
rest instead of queueing it as text. The kernel now uses the `keyseq` crate,
the filter userland's readers share. The other half, dropping a key's rest
when the keyboard changes owner mid-key, was built, found fragile in review
and taken out; its design is in the plan.

**A program can take Ctrl-C as a key, and Ctrl+\ is the way out (#235).**
Step 1 of the Ctrl-C plan, item 4 of DevTools's editor note. A new system
call, `KBD_MODE` (70), puts a program in raw keyboard mode, where Ctrl-C
reaches it as the byte 3 (an editor's page down) instead of ending it.
Ctrl+\ ends a foreground program in every mode, so no program can take the
way out away; the USB keyboard now sends it, from the US backslash key and
from the ISO key in the same place. The mode ends with the program. The kill
line names the key pressed. `make test-kbd-mode` reads Ctrl-C as 3 from the
serial line and the USB keyboard and ends programs with Ctrl+\ from both.

**`tcgetattr` and `tcsetattr` (#236).** Step 2 of the Ctrl-C plan, what
Edit's raw-mode code calls. `<termios.h>` with Linux's values; clearing
`ISIG` is the raw mode above, and every other flag is accepted and changes
nothing, since the console already reads a byte at a time with no echo.
`tcgetattr` reports the console as it is, with `ISIG` from the kernel, as
POSIX has a program confirm what took effect. Speeds, `tcflush` and
`tcdrain` are not provided and fail to link. `make test-ctermios` runs Edit's
own recipe flag for flag.

**A killed program no longer leaves the screen inverted (#237).** Step 4 of
the Ctrl-C plan. The shell writes `ESC [ 0 m` when a program it waited on was
killed, so one ended between `ESC [ 7 m` and `ESC [ 0 m` (an editor drawing
its status line) no longer turns the prompt and everything after it into
reverse video. `make test-cond-vt` kills a probe in reverse video and reads
the prompt off the screen.

**A key cut in two is never handed on, and `TCSAFLUSH` discards type-ahead
(#238).** The rest of step 3 of the Ctrl-C plan, its four decisions settled by
Hans. Every byte a program reads now passes through one queue whose parser
knows where each key starts: an arrow read in part by a program that exits
leaves nothing of `[A` for the shell, nothing typed after a Ctrl-C or Ctrl+\
is eaten, a USB key is read whole so no serial byte lands inside it, and a
bare Escape from a serial terminal counts as a key after 40 ms. `TCSAFLUSH`
now discards the keys typed ahead, through a flag on `KBD_MODE`. A program
marked for the kill reads nothing more. The queue moved into the `keyseq`
crate, where `make test` checks it on the host (23 tests), because the timing
cases cannot be set up from QEMU; `make test-kbd-cut` checks the rest end to
end.

**`poll`, and DevTools's editor on the image (#240).** What DevTools asked so
Edit could run here. `poll` and `<poll.h>` (and `<sys/poll.h>`): fd 0 waits
for a key with a timeout, blocked in the kernel without spinning, to a tick's
precision (about 20 ms, rather than the 10 ms asked, a trade settled by Hans
against spinning a core), and the key stays in the kernel for the next
`read`, so a program that polls and exits leaves it for the shell. The
console is always ready for writing, a file on a filesystem always ready,
and with nothing to wait on `poll` sleeps (a `/net` file would be `POLLERR`,
but none can be opened, since `open` refuses `/net`: found 2026-10-10, the
follow-up in `ROADMAP.md` and `cpoll`'s tripwire line). Two new
system calls carry it, `KEY_WAIT_UNTIL` (71) and `SLEEP_UNTIL` (72). `make
edit-bin` builds DevTools's Edit from `EDIT_DIR`, staged as `/bin/edit` and
required by a release; `make test-edit` opens a file, repeats a command with
`^Q Q`, moves with an arrow and saves with `^K D`.

**A call cut short by Ctrl+C no longer answers the next one (#244).** The
boot shell's Ctrl+C or Ctrl+\ interrupts its call to a server, but the
server goes on with the request, and its answer, sent once the shell was
waiting in its next call to that server, was taken as that call's answer,
whose own reply was then refused: a `cd` into a remote directory,
interrupted and followed by a `cd` to one that does not exist, left the
shell in the missing one. The same window let a server still copying for the
old request reach the buffer the shell had granted for the next. A reply now
names the call it answers: a server reads the call's handle with a new
system call, `SENDER_CALL` (74), and answers with another, `MSG_REPLY` (73),
which the kernel delivers only while the caller is still in that call;
`SAFECOPY` takes the same handle, and a plain `MSG_SEND`, from the server or
anyone else, never completes a call (it waits in the mailbox). A server told
the caller has left frees what it made for it: `fsd` the fid of an open, and
`netd` does not count it in its session. Every server answers this way, and the same rule closes an older case:
a caller killed mid-call whose slot was already refilled by a task calling
the same server no longer receives the dead caller's answer. Two forms came
first and were reviewed out: a call's wait that ignored Ctrl+C (a `cpu`
that never stopped printing then held the console for good), and a kernel
record that made the next call wait for the old answer (a stuck `cpu` then
held logout's key drop). `make test-call-interrupt` holds calls open on slow
9P peers.

**Tab works on the USB keyboard, and a command with too many words is
refused (#248).** Tab (HID 0x2b) was unmapped, so the shell's filename
completion could not be typed on Parallels or the Pi, where the USB keyboard
is the only one; it now sends 9. And the shell cut a command at its
sixteenth word without a message, so a program given twenty arguments ran
with fifteen; a command, a pipeline stage or an `exec` with more than 16
words is now refused with a `too many words` line and nothing runs, a
pipeline before any stage is spawned. `make test-nav-keys` and `make
test-cargs` check both, and each check fails with its fix removed.

**A glob past the argument store's 512 bytes is refused as such (#250).** A
command whose glob expanded past the kernel's argument store (`ARGV_MAX`)
was refused, but as "not found" or "path too long", for a program that
existed. The shell now says `arguments too long`, for a command, a pipeline
stage and `exec`, from the same check that counts the words; `make
test-cargs` runs a glob landing on exactly 512 bytes and one a byte past it.

**Escape works on the USB keyboard (#253).** The Escape key sent nothing, so
on Parallels, where the USB keyboard is the only one, a program could not be
given an Escape at all (Edit cancels a prefix with it). It now sends a bare
ESC, what a terminal sends, and the driver marks the last byte of every key,
so the kernel's keyboard queue counts the Escape as a whole key at once:
without that, it held a USB Escape open for a second as the start of a
sequence, and a letter typed in that second was dropped as its rest when the
program exited. And every keyboard reader (the shell, login, `passwd`,
`more`) now keeps the key typed after a bare Escape, from the USB keyboard
or a host terminal, unless it is `[` or `O`, which start a sequence: before,
Esc then `root` at login gave `oot`, and Esc then `q` paged `more` instead
of quitting. A host terminal's Alt+x now types `x`. `make test-nav-keys`
and `make test-kbd-cut` check it, and each check fails with its part
removed.

**Every core starts, and each runs its own idle loop and tick (#258 to
#264).** The kernel used to run on the one core the firmware handed it and
never start the others. It now finds every core in the ACPI MADT, starts
each through PSCI `CPU_ON`, brings it to EL1 on the kernel's own tables (the
Raspberry Pi hands each core over at EL2, and each drops itself as the boot
core does), and gives it its own stack, GIC interface, timer and idle loop.
The boot log says `MADT: N cores`, then `smp: core N up at EL1` and `core N
ticking` for each. One kernel lock keeps one core at a time inside the
kernel, taken at every entry and released before the return, so the
single-core reasoning every kernel static relied on became "the holder of
the lock"; `make check-statics`, in `make test`, holds every static to a
class in the plan's inventory (`docs/roadmap/roadmap-smp.md`). A fault on a
core says which (`EXCEPTION core=N`), and a core that faults in its own
setup halts alone while the rest go on. `make test-smp` boots `-smp 4` on
EL1 and EL2 handoffs and both GIC versions, and `-smp 1`.

**Programs run on every core (#265, #266).** Any core can now interrupt
another into the kernel with an SGI, on GICv2 and GICv3. Placement is split:
the shell, the idle loop and the servers stay on the boot core, and every
program a shell starts runs on another core, so two programs run at once.
An idle core is woken as soon as there is work for it, which keeps a call
to `fsd` from another core at well under a millisecond. Ctrl+C or `kill`
on a program running on another core is carried out by that core, at once.
`CORE_INFO` (syscall 75) says which core a program is on and how many run
programs; `/bin/COREPROBE` reports it. `SMP=4` boots any QEMU rig on four
cores, and ten keyboard, kill, call and FP rigs pass on one core and on
four. Booted since on the Pi 4 (2026-10-11) and on Parallels (2026-10-12).

**A rig no longer boots an image built from other sources (#247).** The
rigs refused a stale image by comparing modification times, and a reverted
mutation defeats that: the mutant's binaries and image are newer than the
restored source, so a rig run straight after `git checkout` graded the
mutant as the tree. `make esp` now stages `\EFI\ORBS\SRCID.TXT`, the git
tree id of the working tree, so every image and every copy of one carries
it, and `drive-qemu.py`'s `Guest`, which every rig boots through, refuses an
image whose stamp is not the tree's (`scripts/srcid.py`).

**PORTSC is a register type of its own (#209).** Its write keeps only the bits
meant to persist, as Linux does, so it cannot clear a pending change or
restart a reset by writing a bit back as read.

**The framebuffer console has a cursor (2026-10-11).** It never had one: the
console server kept a cell position and drew nothing there, on Parallels,
on QEMU's `ramfb` and on the Pi 4's monitor, where Hans saw the serial
terminal's cursor blink and the screen's absent. A steady block now, one
cell inverted, which the kernel owns: one new primitive gated to the
console server, `FB_CURSOR` (76), names the cell; a blit over it draws
that glyph inverted, and every scroll, clear and the kernel's own fault
report lift it and put it back, so
`cond` keeps no copy of the screen and nothing is left inverted that is not
the cursor. It dies with the server, so one the supervisor restarts
starts with none. `CSI ? 25 l` and `h` hide and show it (an editor hides it
while redrawing), and the shell's reset after a kill shows it again with
the normal video, so a program killed mid-redraw leaves a cursor. A program
that exits with the cursor hidden leaves it hidden, as on Unix, and `clear`
is the way back: it shows the cursor and restores normal video before it
clears. It does
not blink: that would need the server to wake on a timer, and it waits on
its clients alone. `make test-cond-vt` gains five checks, each failing with
its part removed: the cursor on the prompt (a blank cell inverted, the
row's only one), gone while `vtprobe hide` holds it hidden, back after
Ctrl+C kills that probe; and `clear` bringing the cursor and normal video
back after `vtprobe leave` exits with both changed.

**`ps` names the core a running task is on (#271, 2026-10-11).** With programs
placed on the secondaries since multi-core step 4(d), `ps`'s `runnable` hid
a real third state: the task is executing on core N right now. The kernel
knew (the per-core `CURRENT`, `tasks::running_core`) and nothing exposed it.
A fourth `CORE_INFO` operation, `CORE_INFO_TASK_CORE` with the slot as its
second argument, answers the core or `CORE_INFO_NO_CORE`; `ps` prints
`running on core N` for such a task (the shell itself, running `ps`, is
one) and keeps `runnable` for one waiting its turn; `/proc/<n>/core` answers
the same by file, `none` when no core is. Only a task on a core has a core:
placement is at dispatch, not a pin. Checked in `make test-smp` on its five
probe boots (the fault boot runs no programs): a `coreprobe hold` in the background shows in `ps` as running on a
secondary (runnable on one core, where the shell has it), `/proc/<n>/core`
reads the same, and `kill` ends it. The second follow-up from #269.

**`/proc/cpus`: how many cores take tasks, as a file (#270, 2026-10-11).** The
count was in the boot log and in `coreprobe`'s two-second report and nowhere
a user could read it plainly. `fsd`'s synthetic `/proc` gains its first named
top-level entry: `cat /proc/cpus` after `mount -p /proc` prints one line, the
boot core and every secondary that came up, from the kernel's `CORE_INFO_UP`,
asked on every read. Nothing lives under it. Checked by `make test-proc-cpus`,
two boots, `-smp 1` and `-smp 4`, reading 1 and 4. Asked by Hans after #268;
its companion, `ps` naming a running task's core, went in the same day
(#271, the entry above).

**The kernel's spawn staging has one owner at a time (#268, 2026-10-11).** A
spawn is fed through four staging buffers over many syscalls (one 512-byte
chunk each, with a round trip to `fsd` between them), and the buffers
belonged to no task: two tasks spawning at once interleaved their chunks
and one started the other's image. One core could do it, since a stager is
blocked between chunks; the multi-core arc's last step found it and left it
owed. Now the first staging call a task makes claims the staging
(`syscall::SPAWN_STAGER`, the stager's task identity), every other task's
staging call and `SPAWN` answer `SPAWN_ERR_STAGING_BUSY` meanwhile (the
error band's floor `FS_ERR_MIN` stepped down to `MAX-45`, with `sys.h`'s
mirror), and the owner's `SPAWN`, whatever its outcome, or its end
releases it: an exit, a kill, a doom on another core, all through
`end_task`. An owner that is no longer a live task is no owner, so a missed
release heals at the next claim instead of holding every spawn for the
rest of the boot. A stager that cannot finish (a read that failed mid-file,
a file over the bound) gives the staging up with a `SPAWN` of total 0,
refused as empty as it always was; the shell and `netd`'s `cpu` do so on
every failure after the first chunk. The shell names the refusal
(`another task is mid-spawn and holds the kernel's spawn staging`). Checked
by `make test-spawn-owner` with `/bin/STAGEPROBE`, a probe that claims the
staging as a spawner does and holds it: the shell's command refused and
printing nothing while a program holds it, a second stager's code, and the
release by exit, by `kill` and by abandon with the holder still alive, and a
`SPAWN` of a total past what the owner staged refused; the refusal checks fail with the claim answering Ok to everyone, and with `SPAWN`
not releasing the boot shell keeps the staging and no holder can claim.

**A spinning program no longer starves `fsd` (#280, 2026-10-12).** With one
core, a program spinning in the background and a shell taking keys, the
supervisor restarted `fsd` as wedged, twice a boot: every pick scanned on
from the task just running, and the shell's echo to `cond` left each scan
past `fsd`'s slot. Each core's tick now keeps a round of its own
(`tasks::ROUND`), which only the tick advances, so every task a core may
run is picked once a pass; and every scan takes real work before the idle
slot, on the boot core as on the others. `make test-smp` now fails a boot
in which any server is restarted or lost, or any program faults.

**A pipeline stage never runs before it may write (#279, 2026-10-12).**
`SPAWN` grants a child the right to send to its stdout target in the same
step, where the shell used to `DELEGATE` each link after spawning every
stage: a stage that wrote first was refused, and its line dropped after 150
ticks, which on one core with four busy stages happened every time. A
target the spawner may not grant is refused (`pipe: could not authorize the
stream`), and a consumer already gone is refused and torn down as before; a
refused send to stdout is no longer retried. A program that ends without
sending end-of-stream, nineteen of them (`touch`, `mkdir`, ...), now sends
it from `ulib::exit`, as the C library's `_exit` already did, so `touch f |
wc` no longer leaves `wc` waiting. A boot with no console server can spawn
programs again.

**A secondary core's halt is decided in one place (#278, #281,
2026-10-12).** A core halts alone only when it is a secondary running no
program (`smp::halt_alone_here`), so no task can read as running on a dead
core; the boot core is recognised as itself through `smp::start`, before
the first `CPU_ON`, without depending on any register an EL2 handoff sets
up. Nothing visible changes; it is the rule made one function.

## v0.22.0: the Raspberry Pi 4 runs a full session, and per-user keys below the wire (2026-10-04)

The Raspberry Pi bring-up, desk work for the Pi 400 and then the Pi 4 on the
bench: thirty-two pull requests (#176 to #207). Beside it, steps 0 to 4 of the
per-user keys plan (#169 to #174) and the `netd` wedge it uncovered (#175).
**No wire flag day**, but two changes an installation sees: **root squash**
(an export refuses a remote uid 0 or gid 0 unless the peer's `authorized` line
ends with `root`) and **version-2 shadow lines** (written at first login, and
unreadable by a v0.21.0 kernel). The day-by-day record is
`docs/work-journal/2026-09-26.md` to `2026-10-04.md`; the board's own record
is `docs/testing/testing-pi4.md` section 6.

**Every xHCI register write through a typed handle (#207).** A write that
skips a register's RsvdP bits or the store barrier does not compile, and the
doorbells are a type of their own, so a doorbell cannot land on USBCMD. Each
barrier store keeps one caller, which is what lets `check-xhci-barriers` fail
a rerouted write; its first review found the split had blinded it.

**The login says why it refused (#206).** The shadow read's error code, no
entry, or an entry that does not parse, each named. Made for the Pi's early
`root` refusals, which have not recurred since.

**A controller found running is halted before HCRST (#203, #205).** #203 only
read and logged the state, and on the Pi it was halted; #205 adds the halt,
spec form. Its log field was renamed `found running` after a mutation showed
`halted here first` claiming a halt that had not run.

**`test-usb-hub`'s firmware stall is INCONCLUSIVE (#204).** A boot where QEMU's
own firmware stalls in its USB boot and never loads the kernel is neither a
pass nor a failed check; every run's verdict goes to
`scratch/usb-hub-runs.log`, so the stall reads as a rate, and `make test`
runs the classifier on fixed transcripts.

**RsvdP bits kept, and ERDP before ERSTBA (#200 to #202).** ERSTSZ, ERSTBA,
CRCR, CONFIG and USBCMD keep their RsvdP bits through one helper, and the board
logged every kept bit as 0. ERDP is written before ERSTBA, edk2's order, read
from edk2, U-Boot and Linux. Neither changed anything visible on the Pi; both
are spec form.

**The boot names its build (#199).** `kernel/build.rs` stamps the commit,
`+dirty` and the profile into the first log line, and reruns every build, so a
card staged from the wrong tree says so.

**Ordering on the bus (#196 to #198).** A barrier before each register write
that hands the controller a ring (#196); a TD published whole, its first TRB's
cycle bit flipped last, with a mutation that fails the rig (#197); the barrier
moved into the register write itself, and `scripts/check-xhci-barriers.py`
finding it in the built image (#198), the one check no QEMU rig could stand in
for, run by `make test` since 2026-10-03.

**`make stick` (#195).** Stages the USB stick, the Pi's only disk once the
kernel runs: FAT32 or exFAT on MBR partition 1, a marker first, no `EFI` tree,
its `/etc` kept by default. Never formats.

**The first full session, 2026-10-03 (#192 to #194).** The VL805 asks for 31
scratchpad pages and the driver had room for 8 (#192). The first command timed
out until 64-bit registers were written as two 32-bit stores, low first, with
a dump on the first command timeout (#193). A USB 3 stick on a root port read
`speed=0`: the port was already up, the reset sent the link back to Polling,
and the speed was read before it retrained; the driver logs the port's state
and waits for it to enable (#194). Then the keyboard behind the VIA hub, the
stick mounted by `fsd`, `ls`, `man`, `uptime` and `halt`, all on the board.

**A stack of the kernel's own (#191).** The Pi firmware's stack is 16 KB with
its page tables directly below it, and the kernel overflowed it into them:
every firmware fault since 2026-10-01 was this. `main` switches to a 256 KB
stack in `.bss` before any call; the banner names the stack, and the frame
walk crosses into the firmware's frames.

**The early fault reporter (#187, #189, #190).** A fault before
`exceptions::install()` goes to the firmware's vectors, and the Pi's RELEASE
firmware prints one line for it. `earlyfault.rs` registers the kernel's own
handler through the firmware's CPU protocol and prints the registers first,
then a backtrace, the loaded image holding each address, a nested-fault line
with FAR, and the firmware's page tables walked at the faulting address. The
walk is what showed stack frames in a root table. `make test-early-fault`
plants faults behind `\EARLYFAULT` and `\WALKFAULT`.

**The drop from EL2 to EL1 (#188).** The Pi's firmware hands off at EL2, where
every `_EL1` write after the exit went nowhere. The kernel logs its exception
level on every boot, `mmu.rs`'s install is split into a memory-only build and a
switch, and at EL2 the switch is `el2.rs`: EL1's regime and vectors prepared
from EL2 and an `eret` into a running MMU. `make run-el2`, `make
test-el1-drop`, and a mutation that fails it. Five review rounds.

**USB storage recovery (#184 to #186).** Storage endpoint recovery dequeues at
the enqueue position, not the ring's start (#184); a committed Stall test,
whose first checks could not fail (#185); and a Bulk-IN Stall in the data or
status phase recovered with CLEAR_FEATURE to the device (#186).
`scripts/test-usb-hub.py --stall` and the `\MSDSTALL` flag make QEMU's stick
stall about thirty times a boot.

**The bench (#180 to #183).** `make sdcard` stages the Pi boot card: the pinned
pftf firmware (v1.53, installed once, since the Pi has no NVRAM and its
settings live in `RPI_EFI.fd`) and the ESP on top; it never formats (#180).
Boot flag files `\NOXHCI`, `\XHCINOWR` and `\FBCON` switch one step off to
bisect a hang; the devicetree console is translated through every ancestor's
`ranges`, since the Pi gives the PL011 at its bus address (#181); a devicetree
with no `/chosen` no longer panics (#182); the flags are read with one volume
open (#183). `scripts/efi-symbol.py` turns a firmware-reported address into a
kernel function.

**The Pi 400 at a desk (#176 to #179).** The xHCI is taken through its own
`PciIo`, at the firmware's CPU address (the BAR is a bus address on the
BCM2711), last before `ExitBootServices`; the old exclusive root-bridge open
had been refused for a month on QEMU, so `make run-usb-kbd` found no keyboard
(#176). USB 2.0 hubs, since every USB 2 device on the board is behind a VIA
hub, with `make test-usb-hub` written first and failing (#177). EP0 recovery,
and completions matched to their own TRBs (#178). The BCM2711's PCIe DMA is
not cache-coherent: every xHCI buffer lives in one pool mapped Normal
Non-cacheable where ACPI declares `_CCA 0`, checked at boot through `AT S1E1R`
on every page, and the framebuffer stays cacheable with writes cleaned to
memory (#179).

**The `netd` wedge (#175).** A `cpu` spawn's 98 path reads kept `netd` from
its main loop long enough for the supervisor to call it wedged. A kernel rule
was built, controlled, and sunk by review (a livelocked callee escaped both
detectors); `netd` beats once per chunk instead.

**Per-user keys, steps 0 to 4 (#169 to #174).** The plan
(`roadmap-user-keys.md`), four review rounds. Step 0: the impersonation gate
served on `main`, and PBKDF2's cost measured on the guest. Step 1: root
squash, the `authorized` line's `root` flag, true only if every line for the
key says so. Step 2: PBKDF2-HMAC-SHA-512 in `ed25519`, 210,000 iterations, a
TCG band of 3.9 to 6.2 µs an iteration. Step 3: the user key, the realm, the
registry and version-2 shadow lines, each the width of version 1. Step 4:
derivations moved out of every supervised server; `login` derives and `netd`
holds the key from login to logout (`NETOP_KEY_HOLD`, `_DROP`, `_DROP_MINE`,
`_LIST`; `ACCTOP_SALT`, `ACCTOP_UPGRADE`); `passwd` sends hashes; `make
test-held-keys`. Step 5, the credential on the wire, is next.

## v0.21.0: held sessions are keyed, a boot identity, and a park that never signs (2026-09-26)

The session-scoped authentication arc, `roadmap-session-auth.md`, all eight
steps: eleven pull requests (#157 to #167). **No wire flag day:** a keyed
session is offered, never required, so a v0.20.0 node and a v0.21.0 node
authenticate and serve each other, signed, exactly as before.

**The client keys a session, session-auth step 7.** `netd`'s held client
sessions now offer an ephemeral key in their `NP_SESSION`, derive the session
keys from the export's signed answer, and send every later verb as
`AUTHNP04`, checking each reply's tag and `seq`. An export that does not key
(an older node, or one with no boot counter) answers with an empty result and
the session stays signed. A reply that does not verify fails the verb with
`FS_ERR_AUTH`, which libc now names ("authentication failed") instead of
printing "failed". Measured on the two-node rig: **the four crypto operations
per verb fall from 2,926 µs to 169 µs**, and the median verb cycle from 7.50 ms
to 4.53 ms. `np9p_server.py --unkeyed` plays an older export, and
`drive-2vm.py` counts `AUTHNP04` frames.

**The export keys a session, session-auth step 6.** An `NP_SESSION` whose
payload is an ephemeral X25519 key, sent as a fresh connection's first frame,
now gets a keyed session from `netd`: the export answers with its own
ephemeral in the signed reply, both sides derive the two session keys, and the
connection then takes `AUTHNP04` only. The frames carry a strict `seq`, a
constant-time tag compare, every verb running as the user who signed the
`NP_SESSION`, and tagged replies. Any auth failure closes the connection with
an RST and no reply. A node whose boot counter is unusable keys nothing.
`np9p_client.py keyed-gate` checks it with thirteen checks, the plan's
controls among them. Measuring the stack found two costs a keyed dispatch had
added, one of them to every signed verb as well (1,760 bytes against `main`).
`handle_9p` now has one dispatch for both formats, and the keyed handshake is
the new peak at 10,736 bytes of headroom (`main`: 11,392).

**Keyed sessions between the host peers, session-auth step 5.**
`np9p_server.py` keys a session when a client offers an ephemeral key and
serves `AUTHNP04` frames on it; `np9p_client.py` gains `keyed <path>`. Each
derives its keys itself, from a new pure-Python RFC 7748 reference
(`scripts/x25519_ref.py`). `--misbehave` makes the server send keyed replies
a correct client must refuse. `make test`'s peer self-test now runs a keyed
session between the two over loopback, which is most of the suite's ~20 s.

**The keyed-session wire, session-auth step 4.** `ninep-abi`'s normative block
specifies keyed sessions: the ephemeral keys in `NP_SESSION`, the key
schedule, the `AUTHNP04` request and its reply tag, and the sequence rule, with
the constants for each. Nothing on the wire changes yet; the export and the
client learn it in steps 6 and 7. `check-wire-constants.py` now reads a magic
spelled as its ASCII and a length spelled as a sum, so both magics and both
header lengths are compared across Rust and the Python peers (136 constants,
up from 115).

**The boot identity, session-auth step 3: a new syscall, `BOOT_ID` (69).**
Before `ExitBootServices` the kernel raises a per-boot counter, persisted in a
UEFI non-volatile variable and in `\EFI\ORBS\BOOTID.TXT` on the ESP (staged
at 0 by `make esp`), and trusts a value only if a store held it from before
this boot; it also asks `EFI_RNG_PROTOCOL` for 32 bytes of boot entropy.
`BOOT_ID` hands the counter, the stores and the entropy length to anyone, and
the entropy itself to `netd` alone. `/bin/bootid` prints them. On QEMU the
variable store forgets at every reboot (edk2 keeps it in RAM), so the ESP
file is what serves, and the firmware does offer entropy. **Rebuilding an
image restages the counter at 0**, which the plan accepts for a dev image and
names as a rollback.

**HMAC-SHA-512 in `ed25519`, session-auth step 2.** RFC 2104 over the crate's
SHA-512, streaming, with a constant-time tag compare (`ct_eq`), checked against
all seven RFC 4231 SHA-512 rows. On the guest one MAC over a full
`NP_NET_MAX` message is 120 to 160 µs against 536 µs for a sign, which is the
step's gate: session keys replace signatures only if a MAC is much cheaper.
`/bin/edtest` gives each measured operation its own frame, which it needed:
the first cut let one reading's buffer inflate the others by up to 5 KB.

**A C program's first remote op no longer loses the delegation race.** The
shell `SPAWN`s a program and only then `DELEGATE`s it `TO_NET`, so a program
reaching `netd` in between is refused `MSG_ERR_DENIED`. `ulib` has ridden that
out since 2026-09-03; libc's NP call did not, so the first `cbig` after a mount
failed `not allowed to reach that server (capability)` about one boot in three.
`np_request` now retries it for the same bounded window, for `netd` only.
Measured: twenty clean boots with the fix, three failures in sixteen without.

**X25519 in `ed25519`, session-auth step 1.** RFC 7748's Montgomery ladder on
the crate's existing field arithmetic, refusing an all-zero shared secret,
checked against every RFC 7748 vector and three exchanges generated by OpenSSL.
On the guest one scalar multiplication is 236 µs and under 3 KB of stack.
Measuring where it would run is what found the park depth below.

**A park never signs; the service pass does.** Every remote request `netd`
parks (a path verb, a fid verb on a live or an opening session, a `cpu` run)
used to be framed and signed inside the park. Every park is reached from
`drain_client_messages`, which the export's connection pump calls from inside
its own loop, and measured on the two-node ext2 rig the sign there ran within
**80 bytes** of the guard page for a session verb (2 KB for a path verb); a
512-byte pad at that depth faulted `netd`. The rigs passed only because nothing
had yet added those bytes. Now a park writes the raw request where its signed
frame will carry it and records its length (`Parked::raw`), and
`service_remotes`, at the top of `serve`, signs it in place (`sign_parked`, its
own frame) before the pump will send it: about 10 KB of headroom there,
measured. `frame_signed` is a copy plus the same in-place signer, so the format
is written once; a machine with no identity is still refused at the park,
before anything is sent. Found by step 1's stack gate of
`docs/roadmap/roadmap-session-auth.md`, which the plan's session-key sites
failed at `park_session` before this change and pass after it.

## v0.20.0: the fid verbs reach the export, the keyboard follows a chain, the remote mount goes async (2026-09-22)

Thirty-two pull requests since v0.19.0 (#121 to #155): the fid-verb-to-export
arc and its held client sessions, the keyboard-ownership chain, a run of
kernel-hardening primitives, and an asynchronous remote mount carried through
all three of its steps, so no remote mount, fid verb or `cpu` run blocks
`netd`'s event loop any more.

**Cross-node and ABI changes, read before upgrading one node without the other:**

- **The error floor moved, `FS_ERR_MIN` `MAX-39` to `MAX-43`.** New status
  codes were reserved below the old floor: `FS_ERR_BUSY` (`MAX-40`, a server
  out of room, retry later) and the C-facing task codes (#145). As in every
  floor move, a node from before this reading one of the new codes from a newer
  peer sees a success with an absurd length, so **upgrade both cluster nodes
  together**.
- **`libc/include/sys.h` now names the task error codes**, plus `NO_FS` and
  `FS_ERR_BUSY`, with one shared `ouro_fs_strerror` (#145). A C `read()` of a
  downed remote peer meets `NO_FS` rather than a bare `-1`.
- **`MSG_SEND` accepts a packed task identity** in place of a slot (#149): any
  destination at or above `1 << TASK_ID_SLOT_BITS` is the word `SENDER_TASK`
  answers, resolved through the occupant check and refused once the slot is
  recycled. A server that replies later than the handler that received a call
  (a parked request) must reply this way.
- **An IRQ taken at EL1 halts with `vector=5`** rather than resuming: the
  kernel never runs at EL1 with interrupts unmasked, so that vector is a broken
  invariant now, not a resumable path (see `synccell.rs`, 2026-09-20).
- **The default per-task stack is 56 KB** (`STACK_PAGES` 10 to 14): the held
  client session, then the async remote mount's parked-request table, then step
  2's resident session slots each needed room on `netd`'s deep `serve` frame.
  Step 3 was expected to hand the last two pages back and, measured, cannot:
  the stack is now dominated by resident tables rather than by call depth.
- **`fg` (syscall 20) gains a `foreground` argument** and refuses a non-owner
  caller: only the task that currently owns the keyboard may hand it off, and
  the argument selects whether Ctrl+C terminates the task (a command) or
  detaches it (a `fg`-handed session).

**The fid verbs reach the export** (#129 to #133). A C program can now
`open`/`pread`/`pwrite`/`fstat`/`clunk` a file on a *remote* mount, not just a
local one. `netd` owns the remote fids and holds one TCP **session** per
`(endpoint, user)` open across the separate verbs of a fid's life, because the
far export's fid is a number on that connection and dies with it (#132). `fsd`
binds each fid to its owning user and keeps it on a co-tenant's refused access
rather than dropping it (#130). The export serves the fid verbs on a session
and refuses them `FS_ERR_NO_SUCH_VERB` on a one-shot connection (#131, #133).
The full arc, its decisions and its measured negative controls are in
`docs/roadmap/roadmap-fid-verbs.md`; the `fid-gate` and `path-gate` rigs drive
it end to end.

**The keyboard follows a chain** (#136 to #144). A nested shell handed the
keyboard with `fg` keeps it across the commands it runs, and ownership reverts
to whoever held it when a foreground task was handed over, not always to the
boot shell (#140). Ctrl+C is marked by task **generation**, so a slot recycled
mid-keystroke is not terminated by a stale mark (#138); a task only reads the
keyboard when it owns it (#139); `fg` onto a task already in the chain no longer
builds a cycle (#143). Driven by `make test-keyboard-chain`.

**Kernel-hardening primitives**, one per gap a review of the keyboard work
uncovered: `SyncCell`, the single mutable-static wrapper with the single-core
argument stated once (#142); a `TaskIndex` newtype that proves range-and-liveness
once (#137); compile-time asserts pinning the MMU view count and the slot-fit
bound (#135, #136); and the shared stack-pages constant (#134).

**Smaller fixes.** The stack top is derived once and eighteen prose copies of
the stack size became the relationship (#146). A re-entrant remote request
(one arriving while `netd` is inside a `cpu` run) is refused `FS_ERR_BUSY` by
sender rather than overflowing the guard page, with a two-node rig that had
never existed (#147). A zero-count `NP_PREAD` answers `0`, the POSIX shape,
instead of `FS_ERROR` (#148).

**The remote mount goes asynchronous, steps 0 and 1** (#149). A path verb's
`NETOP_RMOUNT` no longer blocks `netd`'s whole event loop: it is parked on a
remote connection (the `/net/tcp` engine made generic over its buffer sizes),
the loop drives it, and the reply is delivered later to the caller's task
identity via the new `MSG_SEND` arm. The re-entrant drain still refuses (that
is step 3's to remove); the held fid session is still synchronous (step 2). The
plan, its four decisions and the three overflows the arc hit are in
`docs/roadmap/roadmap-async-rmount.md`; `make test-async-rmount` drives it.

**The held fid session goes asynchronous too, step 2.** A remote fid verb no
longer runs a blocking round trip on the serve frame: it is parked on a held
`SessionConn`, the same parked engine as the path table with a third buffer that
carries the first verb while its `NP_SESSION` opens (a two-phase park, the
export serving one framed request per session). `service_remotes` signs the
held verb once the far side accepts, delivers replies to the caller's identity,
keeps the fid refcount, and closes a session at zero fids. The whole blocking
client-session path is deleted (`ClientSession`, `client_connect`,
`client_exchange`, `session_exchange`, `find_or_open_session`, `session_rmount`,
`reap_client_sessions`, `TcpScratch`), 462 lines out for 339 in. Two fid verbs
from one user to one endpoint can now overlap, which the blocking path made
impossible; the second is refused `FS_ERR_BUSY`, a stated limit libc's `read()`
does not retry. Each held session is now a resident `SessionConn` (2896 bytes)
on the serve frame where `ClientSession` held no buffers, so `STACK_PAGES` grew
12 to 14 (measured: `tcp_run`'s prologue over the guard page at 48 KB). Step 3
was expected to hand them back and, measured, cannot. The plan's ledger has the
detail; `make
test-async-rmount` gained a session check and a latency-boundary check, each
with a measured control.

**A staging call is bounded by its own limit, and the shell says when the
environment is lost.** `ENV_STAGE` published a 2048-byte maximum and enforced
512: every staging call ran the blanket `valid_user_range` first, which is at
or above the argv, cwd and namespace limits but left the environment's own
check dead above 512. Because the environment travels as ONE blob, a larger one
was refused outright and the child inherited **nothing**, not a truncated set,
and the shell discarded the result so nothing said so. Measured: with five
variables set, `printenv` in a spawned child printed no variables at all, not
even `PATH`. `valid_stage_range` now checks each staging call against its own
maximum, with containment in the caller's region unchanged, so all four
constants mean what they say; and the shell reports both a refusal and a
`serialize` truncation instead of swallowing them. Found by a review of the
syscall-table documentation, which is to say by writing down what the code was
supposed to do.

**The `cpu` run goes asynchronous too, step 3, and the arc's concurrency half
is done.** `netd` no longer blocks its event loop for a remote **mount, fid
verb or run** - the three paths this arc set out to move. ARP, DNS, ICMP and
the HTTP fetch still block, deliberately and by the plan's Decision 4: they are
bounded, they carry no fid, and none is on the path this arc removed.
The run parks on the same engine as the mounts, its output is drained into the
pending buffer as it arrives and delivered on the peer's FIN, and with nothing
blocking there is no re-entrant drain left: `tcp_run`, `pump_conns`, the
by-sender `FS_ERR_BUSY` refusal of #147 and the chained-cpu refusal are all
deleted, 266 lines out for 144 in. **This fixes a real break, not just a
fragility**: on the previous tree a cpu child's Phase 4b `/host` read faulted
`netd` at its guard page and the supervisor restarted the server, every time,
measured with a control on the two-node rig; it returns the right bytes now.
The run's timeout is restated as 30 s of silence on the run connection, since a
parked run cannot see the export callbacks the old timer also reset on.
`STACK_PAGES` stays at 14: step 3 was planned to hand back step 2's two pages
and, measured, cannot, because the stack is now dominated by resident tables
rather than call depth. The re-entrant rig inverts, every recipe served.

**Ctrl+C detaches a handed-over shell; `fg` refused from a non-owner** (#151).
Ctrl+C now tells a foreground COMMAND from a handed-over SESSION: a `/bin`
program the shell `WAIT`s on is terminated as before, but a nested shell handed
the keyboard with `fg` is DETACHED instead - the keyboard reverts to its
parent, the session survives with its login and cwd, and `fg` resumes it - so a
stray Ctrl+C at a nested prompt no longer throws the session away. The kernel
classifies on intent recorded at `FG` time OR a live task waiting on the owner.
`FG` gains a `foreground` flag (arg1) and refuses a caller that does not own
the keyboard. Driven by `make test-keyboard-chain` (two new recipes).

## v0.19.0: rights flow one step down, tasks have identities, C reaches a remote mount (2026-09-07)

Released as **v0.19.0**. Thirty PRs since v0.18.1, half of them kernel and shell
work on capability delegation, the rest the C arc reaching remote mounts, an
honest "not implemented" on the 9P wire, an MIT licence and the `docs/`
reorganization. No wire flag day (`AUTHNP03` unchanged), but the error floor
moved (`FS_ERR_MIN` `MAX-38` to `MAX-39`, for `FS_ERR_NO_SUCH_VERB`), and that
is a cross-node agreement: a v0.18.1 client reading that one code from a
v0.19.0 export sees a success with an absurd length. Upgrade both nodes together.

**Network programs failed inside pipelines and under `exec`** (#107). `cat
/mnt/a/X | wc` and `ping | wc` printed `cat: failed` / `ping: request failed`
while the unpiped forms worked, and the record had blamed the supervisor's
`WEDGE_TICKS`; the host peer's request log showed the request never left the
guest. The shell delegated `TO_NET` in `run_found_command` only, not
`run_head_pipeline` or `cmd_exec`, and `tasks.rs` held **one** delegated target
per task, so a pipeline stage's consumer link silently revoked its network
right. `delegate_net` now lives in `spawn_path`, the one function all spawn
sites pass through, and `DELEGATED_SEND` is a bitmask. The `max` review found a
security regression the widening opened in a file the diff never touched:
`DELEGATE` never validated the *grantee*, so any program could grant a server a
send right; the grantee must be a spawnable slot now.

**Four kernel primitives followed**, one per gap that review uncovered, each
chosen against the standing three criteria (stable, safe, not blocking what
comes next):

- **A failed pipeline leaked a task slot** (#108): a stage already exited was a
  `Zombie` the kernel refused to `KILL`, so every abandon path leaked one of
  five slots and five mistyped `grep`s left the shell unable to run any `/bin`
  program. Eight paths go through one `kill_and_reap`.
- **`DELEGATE` says which end died** (#110): `TASK_ERR_NO_SUCH_TASK` for a dead
  slot, `MSG_ERR_DENIED` only for a refusal a retry cannot fix, one rule with a
  stated precedence. The shell reads the reason from the answer instead of a
  `TASK_STATE` read after the fact, so `pipe: could not authorize the stream`
  no longer prints over a producer's own message, and a silent producer's
  non-zero exit is reported. Verified under a built window (the shell parked
  until stage 0 was a zombie) because the racy path is unreachable otherwise.
- **A grant aimed at a supervised server survives its restart** (#111): the
  teardown stripped every task's bit for the restarted slot, so a program alive
  across a `netd` restart was netless for life. The strip now lives in `spawn`,
  the only path that installs a stranger. Checked by a temporary
  `resolve wedgeme` under an eight-request `ping`: 6/6 failures before, replies
  resuming after; recipe in `testing/testing-qemu.md`.
- **Every task has an identity** (#112): syscalls `SENDER_TASK` (67) and
  `TASK_IDENTITY` (68) return `(generation << 8) | slot`, the generation
  issued where a slot becomes live and captured with the credential at send
  time. `netd` matched its remote-exec child and each run's owner by bare slot,
  so a `ping` landing in a reaped child's slot was routed into a stranger's
  connection and never answered. The review found the first version's
  regression: identity-less messages (the supervisor's health ping, boot tasks)
  matched the "no child" sentinel, and an idle client got `netd` restarted every
  ping interval. Boot slots get generations at the end of `init`, the sentinel
  is zero, and the demux skips a message with no identity.
- **A nested shell can pipe** (#113): `may_delegate` read only the static mask,
  so a spawned `SH.BIN` could authorize no link and delegate no network right.
  The kernel records every task's parent by identity; the rule is one clause,
  *the grantee is my own direct child and the target is something I may
  reach*, and a spawner and its child are granted each other at spawn (which
  made netd's self-send bit and its explicit grant to its child dead code,
  both removed). `SPAWN` stays ungated; the consequence (a stage may spawn and
  pass on what it holds) is stated in the ABI doc and gating it is a ledgered
  decision. The refusal side has no check that can fail yet, and says so.

**The C library reaches a remote mount** (#100, #102, #119). `file.c` sent
every request to `FSD_TASK` and resolved nothing, so a C `open("/mnt/a/F")`
never left the machine. `nsresolve` is a Rust `staticlib` wrapping
`ninep_abi::resolve_ns` so C uses the same resolver as `ulib` and `netd`; the
link needs `--gc-sections` (prebuilt `core` carries `R_AARCH64_ABS64` in
unreferenced `.rodata`). `open`/`read`/`fstat`/`close` work on a remote file
through `netd`'s relay; a remote `write()` is refused until the export learns
`NP_PWRITE`. `ouro_last_fs_status()` is the way to ask why `open()` failed;
its client-side code sat one below `FS_ERR_MIN` (so `cremote`'s `why()` said
"no error recorded") and it was never cleared on success as its comment
claimed, both closed in #119 with checks in `cremote` that fail against the old
code. `fsd`'s `NP_OPEN` returned a valid fid for a read-only open of an absent
file and created one for `O_TRUNC` without `O_CREAT`; both refuse.

**A refused 9P verb says so** (#98, #99, #105, #89). Both peers answered an
unimplemented verb with `FS_ERROR`, rendered as "no such file or directory".
`FS_ERR_NO_SUCH_VERB` is reserved (the band was full, so the floor moved and
`sys.h`'s mirror with it; `check-wire-constants` reads the C header now, #101),
each server logs the verb number, and `np9p_server.py` serves the read-capable
fid verbs with a self-test in `make test`. Both 9P clients read the framed
length instead of waiting for the peer's FIN (`tcp_get` has an HTTP caller
whose terminator *is* the FIN, so it is a parameter). `fsd`'s `check_access`
catch-all was `_ => true`; it refuses now, with a `const` assert on the verb
count so a new verb is a compile error rather than a silent hole.

**Housekeeping** (#91 to #97, #114 to #118, #120): an MIT `LICENSE`;
`docs/roadmap.md` to `ROADMAP.md` (renamed through a temporary name, since
macOS would have recorded nothing); `make all`; `scripts/check-site-freshness.py`
compares each published page against the blob hash of the source it abridges
and runs in `make test`, after four abridged pages were deleted in favour of
links and three markdown sources were found behind the code; the postmortems,
plans, testing guides and research notes moved into folders and the journal
became one file per day; and the 09-07 audit's false claims (crate count,
`make test`'s contents, three files missing from the source map) corrected.

## v0.18.1 — the remote-read flake, closed (2026-09-03)

Released as **v0.18.1**, a patch on v0.18.0. No new capability; the substance is
one long-standing intermittent traced and closed. No wire flag day.

**The flake was two faults filed as one, and neither was TCP.** Roadmap frontier
item 3 had stood for weeks as "roughly one remote op in six fails", with three
ranked TCP suspects. A packet capture disproved all three: every connection in a
failing run was healthy, and 42 ops produced 58 of the ~112 connections they
should have, because the guest **stopped issuing requests** rather than losing
them.

**Fault A — the supervisor restarted `netd` mid-read.** `supervisor.rs`'s
passive detector treats a server continuously `Runnable` for `WEDGE_TICKS`
(128 ticks = 2.56 s) as wedged. Its stated premise — "servers return to
`Blocked(recv)` in far less than one tick" — was true when a request meant a
local disk read, and expired when remote mounts landed: `netd` busy-polls a
non-blocking `recv` for the whole of a TCP round trip. Five sequential round
trips against a peer that signs in Python is 3.0 s, so `cat` of a 1960-byte file
failed **7 of 7** while `ls -l` at 2.41 s failed 0 of 7. `netd` then exhausted
`MAX_RESTARTS`, after which every remote op failed — so "one in six" was never a
rate. Fixed by letting a supervised server report progress unprompted, over the
existing `KERNEL_SENDER` ack path (`note_ack` now also clears the passive
counter); a genuinely wedged server never reaches the line that sends it, so the
original protection is unchanged.

**Fault B — a capability-delegation race.** The shell `SPAWN`s a program and only
then `DELEGATE`s it `TO_NET`, so a child reaching `netd` in that window gets
`MSG_ERR_DENIED`. `ulib::net_call` had absorbed this for years; `np_remote` and
`np_netlocal` had not, and `MSG_ERR_DENIED` sits above `FS_ERR_MIN`, so it fell
into the generic arm and surfaced as `FS_ERROR` — `cat: failed`, with no hint
that a capability was simply not granted yet. On a failing boot the capture held
**zero ARP and zero TCP**. The retry now lives in one `net_msg_call` all three
callers share. Proved by forcing the race (a temporary spawn→delegate delay):
3 of 3 failed without the fix with the peer receiving nothing, 3 of 3 passed
with it.

**`ls` exits non-zero on failure.** It had exactly one `exit` call — `exit(0)` —
so a missing file, a permission denial and an unreachable peer all reported
success, and no script could detect an `ls` failure. It now accumulates a
failure flag and exits 1, while still listing the operands that worked.

**Also**: `scripts/trace-remote-flake.py`, the harness that found both faults
(three observers — guest transcript, peer request log, pcap — and a refusal to
report results unless the peer actually received something); and the
twenty-ninth postmortem,
[`true-when-written-postmortem.md`](postmortems/true-when-written-postmortem.md), on the
class three of these bugs share — a statement correct when written and falsified
later by a change in a different file, where no compiler, test or review can see
it.

## v0.18.0 — things that were saying the wrong thing (2026-09-03)

Released as **v0.18.0**. Not an arc: six PRs, no new capability, and the
load-bearing fixes correct what the system had been *saying* rather than what it
had been *doing*. No wire flag day — the auth frame is untouched, so v0.17.0 and
v0.18.0 nodes interoperate.

**A cross-mount `mv` silently renamed the file locally and reported success.**
`ulib::fs_mv` resolved both paths through the namespace and then dispatched to
the **source's** server, handing it the destination's *string*, which that
server read as a path of its own. `mv /F.TXT /mnt/a/NEW.TXT` produced a local
`/NEW.TXT`, the remote mount never saw a request, exit code 0. Any `mv` across
two different mounts did this — a remote mount, a second partition, `/proc`. Now
refused with a reserved `FS_ERR_CROSS_DEVICE` (POSIX's `EXDEV`), comparing all
three fields of the resolution, since a local `/net` and a remote mount both
resolve to `NET_TASK`/tree 0 and differ only in the endpoint. `-f` does not
override it: the guard sits below `mv`'s overwrite check, and `-f` was the arm
that reached the silent rename. Same-mount `mv` unchanged; `cp` across a mount
has always been correct.

**`ls` reported every failure as "no such file or directory".** It was the only
command under `programs/fileutils/` never calling `ulib::fs_error`, which
renders fifteen conditions distinctly. On ext2 — the filesystem that enforces
permissions — a file the caller was not allowed to read reported as a file that
did not exist, and the same string covered `FS_ERR_AUTH` (a cluster peer
refusing a signature) and a transient `NO_FS` during an `fsd` restart.
`fs_error_msg` now exposes the message table so `ls` keeps its
`ls: <operand>: <msg>` prefix without a second copy of it. The shell's own copy
of that table — separate because the shell has its own fs layer — had drifted
too: missing `NO_FS` and `FS_ERR_READ_ONLY`, and an `FS_ERR_INVALID_NAME`
message still naming an 8.3 restriction that FAT32 long-filename write removed
on 2026-08-27.

**`ls` of a host-served 9P mount had been failing since 2026-08-27.**
`scripts/np9p_server.py` implemented no `NP_STAT`, and `ls` began stating a
named operand when it gained `-l` and file operands; the peer returned a generic
error and `ls` rendered it as a path problem. Recorded in the roadmap for three
days as a guest-side path-resolution bug, which it was not. The peer now serves
`NP_STAT`, answers a definitively-absent path with `FS_ERR_NOT_FOUND` (which
`ulib::fs_presence` branches on to tell *absent* from *could not tell*, so
`cp`/`mv`'s overwrite guard works against it), refuses a known-but-unsupported
verb with `FS_ERR_READ_ONLY`, and prints the number of any verb it does not
serve. Host-side tooling only; nothing in the shipped image changed.

**The cross-language wire check grew from 12 to 27 constants.** It now reads
`syscall-abi` as well as `ninep-abi`, parses the `u64::MAX - N` status-code idiom
both Python peers hand-transcribe as `(1 << 64) - 1 - N`, and covers the
`StatInfo` field offsets and the directory flag bit — which had been invisible
to the parser on *both* sides, so the bit deciding whether a remote entry lists
as a directory was pinned by nothing. Forged: with that bit drifted, `ls -l` of
a remote mount classifies the mount **root** as a file and prints one zero-byte
line, never enumerating the directory, exit code 0.

**Documentation.** `CLAUDE.md` shrank 198KB → 50KB, its two long indexes moved
verbatim to `docs/README.md` (every document, annotated) and
`docs/source-map.md` (every source file, annotated) — nothing deleted, and both
now live beside what they describe. The twenty-ninth postmortem,
[`true-when-written-postmortem.md`](postmortems/true-when-written-postmortem.md), covers the
class three of the above share: a statement that was correct when written and
was falsified later by a change in a different file, where no compiler, test or
review can see it. One had a shelf life of four and a half hours.

## v0.17.0 — the small-gaps parking lot, and the observers that could not see it (2026-09-02)

Released as **v0.17.0**. Not an arc: seven roadmap ledger entries struck with
dates, one feature finished, two new gaps recorded, and a recurring finding that
turned out to be the day's real subject — **five of the tools this project
verifies with could not have failed.**

**A behaviour change worth reading before upgrading**: `mv` and `cp` now refuse
an existing destination unless `-f` is given. `cp` used to clobber silently, so
a script relying on that needs the flag. There is **no wire flag day** — a
v0.16.0 node and a v0.17.0 node talk normally, unlike the previous two
releases.

**`fsd` asks "does this filesystem model modes?" once, for every verb** (#71).
`path_allows` short-circuited on a filesystem that records no owner/mode;
`NP_STAT`, `NP_CHMOD` and `NP_CHOWN` never got that short-circuit because they
call `ancestors_searchable` directly. The question moved to the top of
`check_access`, which is a net removal. The roadmap's description of the symptom
was **wrong and is corrected**: it said `cat ../f` succeeds while `ls -l ../f`
is refused *from the shell*, and it cannot — `ulib::normalize_path` collapses
`..` client-side, so no `/bin` program can send `fsd` such a path. The
divergence was reachable only from the 9P export, which sends raw paths. The
cost half was reachable all along: `ls -l` sends one `NP_STAT` per entry, each
paying an ancestor walk that could only return true.

**`useradd` refuses an empty password** (#71), the rule `passwd` already had.
On `main`, `useradd bob` + Enter + Enter created the account and `login: bob` +
Enter reached a shell as uid 1001.

**The mount-permissions warning stopped failing open** (#72).
`mounted_fs_unprotected` read *any* non-zero `FSOP_MOUNT_INFO` status as
"permissions enforced", including the `NO_FS` that means `fsd` has not finished
mounting — with no retry, three lines from a function carrying a bounded one for
exactly that race. Fixed structurally rather than with a second budget:
`login` now reads the account file **first** and warns second, so the race is
unreachable rather than unlikely. `FSOP_MOUNT_INFO` also gained a flags word
(`MOUNT_FLAG_ENFORCES_MODES`) derived from the root's `stat`, so the shell no
longer decides a security question by string-matching `"ext2"`. Both callers of
that question now go through one tri-state helper and resolve "cannot tell" in
opposite directions — deny more, warn more — rather than one silently imposing
its default on the other.

**POSIX character classes in `regex`** (#73): `[[:alpha:]]` and the other
eleven, inside a bracket expression. **Computed** from `core`'s `is_ascii_*`
predicates rather than transcribed as twelve 32-byte bit tables, which surfaced
two places `core` and POSIX disagree — `is_ascii_whitespace` excludes the
vertical tab that `[:space:]` includes, and `core` has no `print`. An unknown
name is an error, never a fall back to the literal letters. The tests assert
**cardinalities**, because `m("[[:alpha:]]", "a")` passes for five of the twelve
classes and distinguishes almost nothing.

**`mv` replaces an existing file** (#74): all three arms,
when both sides are ordinary files. On ext2 the whole change is **one write** of
the destination's directory entry, re-pointed at the source's inode, so the name
never resolves to nothing. FAT32 and exFAT cost *atomicity, not the name* — two
writes, new entry first, so a reader in between finds two entries and gets one
of the two files. `/bin/mv` and `/bin/cp` then **refuse an existing destination
unless `-f`** — a departure from POSIX, deliberate on a system with no undo,
trash or snapshots, and a refusal rather than a prompt because neither command
has a keyboard as a pipeline stage, under `cpu`, or from a 9P peer. `fsd` keeps
POSIX `rename`: a protocol verb has nobody to consult.

### The observers

Five things that reported success while proving nothing, all found this day —
written up as [`blind-instruments-postmortem.md`](postmortems/blind-instruments-postmortem.md),
the twenty-eighth:

- **`np9p_client.py`'s `stat` sent `NP_READ_FILE`** and printed the byte count
  as a "size" — a plausible answer from a different verb. `NP_STAT` is the only
  verb reaching `ancestors_searchable` without `path_allows`, so the one arm
  most needing a foreign observer was the one the tool could not address. Three
  probes ran green against a knowingly-buggy guest before this was noticed.
- **`drive-qemu.py` could not type an empty line**, so every "refuse an empty
  answer" rule was untestable from the harness — including `useradd`'s, added
  the same day. A TYPE of `<ENTER>` now sends a bare Enter.
- **`cargo doc` is noisy for the userland crates** — 39 unresolved links against
  the kernel's **0** — so a doc comment absorbed by a function inserted above it
  shipped and was caught by review instead. Recorded as its own roadmap item:
  the value of a zero baseline is entirely in what it makes visible.
- **`cat` was the wrong instrument** for a cross-linked-cluster test. Freeing a
  chain marks the FAT and does not touch the data, so the file still read
  correctly with the guard removed; only `fsck_msdos` saw `/B.TXT starts with
  free cluster`.
- **`release.sh publish` printed "published" without pushing the branch** — the
  fifth, found while cutting this very release. The tag and the GitHub Release
  went to the remote while the commit they name stayed local, so v0.17.0 briefly
  pointed at something not on `origin/main` and the repository still advertised
  `VERSION 0.16.0`. Wrong for **fourteen releases**, and invisible because the
  next merged PR carried the release commit up afterwards: the state repaired
  itself, just never before anyone looked. `RELEASING.md` had listed "push
  `main`" as the first publish step the whole time, and the prose being right is
  what made the gap hard to see. Now trap 4, and the script pushes first.

### Two review rounds on #74

Round 1 found ten, two of which could destroy a file: both FAT arms freed the
*destination* before writing the new entry (fine against a crash, wrong against
an ordinary error — a failing insert loses `dst` while `src` is untouched), and
ext2's replace path freed an inode that two names shared. Both proven by forging
the condition, since neither this OS nor its tools produce it: a `debugfs` hard
link for ext2, a hand-patched first-cluster field for FAT.

Round 2, scoped to the repairs, found eight — **four of them prose the reorder
itself had invalidated**, in the commit whose message was partly about fixing
stale doc comments — plus the same-inode guard having been applied to one arm of
three after an argument that covered all three.

Also: a pre-existing gap recorded rather than folded in — `fsd` writes the FAT32
`FSInfo` free-cluster count at format time and never maintains it, so
`fsck_msdos` warns after any write. Confirmed pre-existing by a single `echo` on
`main` with no `mv` involved.

## v0.16.0 released, and eight follow-ups from reviewing it (2026-09-01)

The per-machine-keypair arc below shipped as **v0.16.0** — the second deliberate
**wire flag day** (`AUTHNP02` → `AUTHNP03`, the retired format refused outright
rather than misparsed), so a pre-0.16 machine cannot mount from or `cpu` to a
0.16 machine in either direction. Upgrade both ends together.

**Four review rounds against the flag-day PR, then eight small follow-ups.** The
first round found the arc's defects; the next three mostly found the previous
round's *repairs*, which is the subject of
[`repairing-the-repairs-postmortem.md`](postmortems/repairing-the-repairs-postmortem.md).

Fixed in the PR itself:

- **The `\NOEXEC` lever failed open.** Deleting the retried `CLUSTER.KEY` read
  promoted the flag probe to `netd`'s first `fsd` call with no retry, so a
  machine configured to share its disk while refusing `cpu` enabled remote
  execution for the whole boot — silently, since that boot line prints only when
  the lever is set. Took four corrections to classify correctly; the surviving
  rule names what a *definitive* answer is and retries everything else.
- **An unsealed reply** on `seal_reply_signed`'s no-room path, and a `rm -rf` in
  `make esp` whose comment asserted — wrongly — that `ESP_DIR` could not be
  overridden from the command line.
- **A stale `\CLUSTER.KEY` survived in built images**, because `esp` only ever
  added files; `ninep-abi` was never in `make test`; and `accounts`' SHA-256 had
  no known-answer test anywhere in the tree, its cited validation naming
  functions that had never existed.

Then, one subject per PR:

- **#61 — pre-authentication fingerprinting.** `deny_no_identity` told an
  unauthenticated caller whether *this* machine held a keypair, so eight bytes to
  port 564 distinguished a configured node from an unconfigured one. One refusal
  now, naming no machine's state. `np9p_client.py` gained a `run` op, since it
  could not exercise the `cpu` path at all — the one surface where a refusal is
  prose.
- **#62 — transient vs permanent `fsd` failures.** `LineScan::Unreadable` was
  documented "Transient" and returned for every failure, so a node with no
  `/etc/passwd` (a supported state) told callers "try again" forever.
- **#63 — transcribed constants.** A bulk-chunk bound compared against a local
  *copy* of `syscall_abi::SAFECOPY_MAX`; `NP_MSG_HDR` was a second spelling of
  `NP_REQ_PAYLOAD`; `clusterkey peers` read 2048 bytes where `netd` authorizes
  1024, so it listed peers the export refuses.
- **#64 — the cross-language check covered one peer of two.** Renaming a dev
  identity passed the check and broke `np9p_server.py` silently.
- **#65 — duplicate addresses.** `find_by_key` scans every line while
  `find_by_ip` took the first, so one file authorized a re-keyed peer inbound and
  rejected its replies outbound. Ambiguity is refused and reported now.
- **#66 — the post-authentication refusal is signed**, so its status word is
  readable; every client length-checks an unsealed reply before the status, which
  made a transient failure arrive as "authentication failed".
- **#67 — the wire spec says what the wire carries.** Every description of the
  signed bytes omitted the domain tag; `syscall-abi`'s `FS_ERR_AUTH` still
  defined the error as a MAC rejection; a Parallels checkpoint grepped for a
  string the code never prints.
- **#68 — `NET_WAIT` queued against Pi hardware.** It is not a sleep (a queued
  message wakes it without being consumed), and QEMU cannot test the fix — the
  retry loop runs zero times there. Recorded as `testing-pi4.md` Risk 4b.

## Per-machine keypairs: the shared cluster key is retired (2026-08-31)

Every machine now holds its own **Ed25519 keypair** and authorizes peers **by
public key** — the `known_hosts`/`authorized_keys` model. The shared
`\CLUSTER.KEY` (v0.10.0–v0.15.0) is deleted, along with `netd`'s MAC paths,
`hmac.rs`, five `ninep-abi` constants, the Makefile staging, and both Python
peers' MAC code.

**Why.** With one symmetric secret, verification capability *equals* signing
capability: a peer that can check A's requests can forge them. Sound at two
nodes; false at three, with no revocation short of re-keying everyone.
Asymmetric keys separate those, so revoking a member is deleting a line.

**The crypto**, hand-rolled in a new pure `ed25519` crate (no crate available
under this project's PIE relocation contract): SHA-512, field arithmetic mod
2²⁵⁵−19 in five radix-2⁵¹ limbs, extended-coordinate curve points with a
unified addition formula and a branchless scalar multiply, scalar arithmetic mod
L, sign and verify. Deterministic signing was the reason for choosing Ed25519 —
hardware entropy is absent on Parallels and the Pi, and a repeated ECDSA nonce
leaks the key. **The gate**: it reproduces RFC 8032's *published signatures*
byte-for-byte, which only a deterministic scheme allows you to ask. Measured on
the target (`/bin/edtest`): peak stack **3,392 of 32,768 bytes**, ~504 µs to
sign with a cached key under QEMU-TCG — which settled two deferred decisions in
favour of the simpler code (the bit-by-bit scalar reduction stays; no fixed-base
table).

**The wire.** The auth header is
`[magic "AUTHNP03"][nonce:16][name:32][pubkey:32][sig:64]`, signed over
`domain-tag ‖ nonce ‖ name ‖ message`. Replies are signed too, against the
request's nonce. The two directions ask **different questions**, which is why an
`authorized` line carries an address as well as a key: an exporter is *offered*
a key and need only decide whether it is allowed (look up by key), while a
client is offered nothing and must know in advance whose signature will do (look
up by address) — accepting any authorized signature there would authenticate
"some cluster member" rather than "the machine I asked".

**Domain separation.** Request and reply signatures carry distinct NUL-terminated
tags. Without them a captured reply signature is structurally a valid request
signature from the same key.

**Small-order public keys are refused** in `verify`, computed as
`[8]A == identity` rather than compared against a table. Against such a key the
cofactorless equation is satisfiable with no secret at all, so an `authorized`
line carrying one is a universal forgery rather than a weak credential.

**Fail-closed, both directions, and it says which half is missing.** No
`/etc/cluster/id` ⇒ the export is closed *and* no remote request can be made;
no parseable peer in `/etc/cluster/authorized` ⇒ the export serves nobody.

**Tools.** `clusterkey` shows this machine's public key, generates a keypair
(**refusing without real entropy** — a guessable machine key is worse than none
because it looks like security), lists authorized peers, and prints the line
another machine should hold. `peers` flags a line that is well-formed but
unusable, by line number.

**Verified**: a two-node cluster with no shared key anywhere doing remote mount,
`cat`, `cpu` and per-user permission enforcement (6 signed frames each way, 0
MAC'd, 0 fault lines); a retired-format frame refused; an unauthorized key
refused; a reply signed by the wrong machine refused *by the client*; and
revocation — comment a peer's line out and the same key stops being served.

See [`cluster-keys-postmortem.md`](postmortems/cluster-keys-postmortem.md) and
[`roadmap-cluster-keys.md`](roadmap/roadmap-cluster-keys.md). **Still per-machine, not
per-user**: an authorized machine can claim any of its own users' names.

## Per-user cluster identity: a remote request now carries *who* (2026-08-31)

The 9P export authenticated a **machine** — a shared cluster key — and then
relayed every request to `fsd` under `netd`'s own root identity, so
`check_access` hit its root bypass before any mode was read. An unprivileged
user on node B could `mount -r <A> /mnt/a; cat /mnt/a/etc/shadow` and read every
password hash on node A, or reach A's account server with `cpu A passwd root`.

**The wire.** The auth header carries the requesting user's **name**, NUL-padded
to 32 bytes, and the MAC now covers `nonce || name || message` — so the claimed
user cannot be edited in flight by anything without the key, at no cost, because
the MAC was already there. A *name*, not a uid: two nodes have independent
`/etc/passwd` files, so uid 1000 need not be the same person on both, and NFS's
`AUTH_SYS` silently maps one user onto another whenever the numbering differs.
The far side resolves the name through **its own** `/etc/passwd` and **refuses a
name it does not know** — no "map the stranger to nobody" fallback, which would
just be a quieter way of guessing. The magic is bumped to `AUTHNP02`: a deliberate
flag day, since an `01` peer's first 32 message bytes would otherwise be read as
a username.

**The mechanism, which is the part a review rejected the first time.** Identity
is a **required parameter** of every `netd` helper that calls `fsd`
(`fsd_call`/`fsd_call3`/`read_file_chunk`/`fsd_write_at`/`list_dir`/`stat_size`),
with an explicit `As::FirstParty` for `netd`'s own reads — the cluster key, the
`/etc/passwd` lookups, the HTTP server's files. It travels **in the request**
(`a3`, offset 40 — the one param no verb uses), not in a latch between two
messages. `fsd` honours that field on a request from `NET_TASK` and nowhere
else, and **refuses a `NET_TASK` request that states nothing** rather than
falling back to `netd`'s credential, which is root.

The first attempt did the same job with opt-in `_as` wrapper functions and a
latch, and both properties were the bug: a forgotten call site (`fsd_write_at`)
silently ran remote `cp`/`>>`/`writeat` as root, and any other task's request
interleaving between the two messages dropped the latch. Now an unproxied export
path does not compile, and nothing can come between a request and the identity
that is a field of it. See [`unspellable-postmortem.md`](postmortems/unspellable-postmortem.md).

**`cpu` too, and by a different mechanism.** A spawned program is not `netd`'s
request — it makes its own, with its own task identity, and a child inherits the
spawner's. So `netd` `SET_ID`s to the mapped user for the length of the spawn and
the child inherits that, restored by a `Drop` guard rather than a line at the end
(the spawn path has several early returns). The kernel's saved-uid rule makes this
safe in both directions: `netd` may return to root because root is its saved id,
while the child's saved id is the *user's*, so a remote command can never restore
root.

**Verified on the two-node ext2 rig** — the only one that can show this, since
FAT32 records no mode and every remote request looks permitted there whatever
identity it carries. As `user` on B: `cat /mnt/a/etc/shadow` → *permission
denied*, `cat /mnt/a/HELLO.TXT` → served, `cpu A id` → `uid=1000(user)
gid=1000(user)`, `cpu A cat /etc/shadow` → refused. As `root` on B, all four
succeed. **Negative control:** the same script against `main` prints the hashes
and reports `uid=0(root)`. Zero fault lines on both nodes, no supervisor
restarts; the host Python peer (`np9p_client.py --user <name>`) confirms the
header cross-implementation, including an unknown name refused.

**The HTTP server was the other door, and review found it open.** `netd`'s
static-file server has no user model, so it read files with `netd`'s own root
credential — and `fsd`'s root bypass served them. An unauthenticated
`GET /etc/shadow` on port 80 returned the hashes: no cluster key, no username, no
`mount -r`. Pre-existing, but it made this change's headline claim false, so it
is fixed here: HTTP is served as **anonymous** (`nobody`, uid/gid 65534), which
gets the `other` triad and nothing more. A file it may not read is now **403**
rather than 404 — saying "not found" about a file that is there costs an operator
an hour. Verified: `/etc/shadow` → 403, `/etc/passwd` (0644) → 200, `/bin/ls`
(0755) → 200 and byte-complete, the browsable index unchanged, and FAT32/exFAT
(which model no mode) unaffected.

**What this does not do**, stated where it is decided: a peer holding the cluster
key can claim any name. This defends against the *users* of a trusted node —
the real exposure, since a node's own users are not all trusted even when the
node is — not against a compromised node, which needs per-user keys. Supplementary
groups do not cross the cluster (one word has no room, and a group list arriving
out of step with its identity is the shape of bug this design removes); a remote
caller is authorized on uid and primary gid alone, which can only under-privilege.
The console and `/net/tcp` arms consult no identity, because neither is
permission-modelled for local users either. A refusal now distinguishes its two
causes — an account this machine has never heard of (`FS_ERR_AUTH`, and an
accurate line for a `cpu` caller instead of one blaming the cluster key) from an
account database it could not read at all (`NO_FS`, which is transient and worth
retrying) — because folding a mount race into "authentication failed" sends the
operator after the wrong thing. And both ends now need an
`/etc/passwd`: a machine that cannot name its caller refuses to send, and one
that cannot resolve the name refuses to serve.

## `netd`: one malformed export frame could kill the network for the boot (2026-08-30)

The `NP_WRITE_AT` export arm sliced `&payload[p0..p0 + dlen]` with `p0` taken
straight off the wire. `saturating_sub` clamped the **length** and did nothing
for the range **start**, so a frame with `a0 = 0xFFFF` panicked — and a panic in
`netd` parks it, taking every live TCP connection, dial slot and export session
with it, then burning a supervisor restart. Three of those and the network stack
is gone for the boot.

Two more of the same class turned up in the sweep, and they are a *different*
mistake: `(p0 + p1 as usize)` **wraps** in release rather than saturating, so a
large `p0` puts `end` below a correctly-clamped `start` and the slice panics
anyway. Both `/dev/cons` write arms and the `/net/tcp` write arm had it.

Fixed as a class, not as instances: one `wire_slice(payload, off, len)` computes
the start first and the length from what remains, making
`start + n <= payload.len()` true by construction with no arithmetic that can
overflow.

Proven both directions with `np9p_client.py`'s new `badwrite` op — a correctly
signed but malformed frame. Against the old code the guest prints *"server slot
4 wedged … restarted (attempt 1/3)"*; against the fix it answers and stays up.

**What did not catch it:** the `-d int` health bar reads `0` either way, because
a userland panic *parks* a task rather than raising a CPU exception. The signal
is the supervisor's restart line. A guest that "still boots and prints 0 aborts"
can have had its network server killed and restarted underneath it.

## A two-node rig that can fail, and a health bar that means something (2026-08-30)

Test infrastructure, split out ahead of the feature it was built for — because
the feature's review showed the rig has to be trustworthy first.

**The FAT32 two-node rig cannot test permissions.** It records no mode, so `fsd`
has nothing to enforce and every remote request looks permitted there *whatever
identity it carries*: a permission test on it passes before a fix and after it.
Added `run-image-2vm-ext2-a`/`-b` on their own link port, and
`scripts/drive-2vm.py` to drive both guests unattended.

**`CLUSTER.KEY` now ships 0600** on the ext2 disk — the one image where modes are
enforced, and the key is what the whole cluster mechanism rests on.

**The health bar had lost `SError`.** Extracting the console machinery into a
reusable `Guest` class dropped it from the fault predicate, counted substring
occurrences rather than lines, and turned a *missing* trace into `0`. `SError`
is the asynchronous class a guard-page overrun produces — which this project has
hit five times — so dropping it turned exactly the runs worth catching into
clean ones. Restored, with a missing trace now reported as
*"NO TRACE (health bar unavailable — this is not a pass)"*.

## `ls -a` shows `.` and `..`, which it never did (2026-08-30)

`manpages/ls` promised *"Include dotfiles, and the . and .. entries"* from the
commit that introduced it, and no filesystem arm ever returned them. The promise
was worth keeping rather than deleting: with enforcement live, `ls -la` is the
only way to see a directory's **own** mode — the parent's listing shows it, but
you cannot always read the parent.

Synthesized in `ls`, deliberately not in `fsd`: every arm filters `.`/`..` out of
a listing and that filter is load-bearing for `tree` (which would recurse
forever), glob expansion, and any future recursive `cp`/`rm`.

## The users/permissions arc, closed (2026-08-30)

The arc that began on 2026-08-28 with "the OS has no idea who you are" is
finished, bar one item. Today's two code entries are below; what they complete
is the whole chain — identity, login, enforcement, secrets, groups, on-device
account tools, and finally a user who can change their own password without
being able to read the file it lives in.

**One item remains, and it is the next arc**: per-user *cluster* identity. The
9P export authenticates the machine, not the user, and `netd` relays remote
requests under its own root identity — so `check_access` short-circuits on the
root bypass before any mode is read. Not a regression, but `accountd` put a
privileged writer on the far end of it. Promoted from a north-star note to the
top of `ROADMAP.md`'s frontier.

**One ABI fix worth recording here rather than only in the PR:**
`libc/include/sys.h` hand-mirrors the reserved-error floor `FS_ERR_MIN`, and
`accountd`'s new codes moved it from `u64::MAX - 33` to `u64::MAX - 38`. A C
program compiled against the stale header would read `ACCT_ERR_IO` as a
*successful* return value. No C program calls `accountd` today, which is
precisely why nothing caught it; the Rust definition now carries a note back to
the mirror.

Retrospective:
[`asking-the-right-question-postmortem.md`](postmortems/asking-the-right-question-postmortem.md)
(the 24th).

## `accountd`: a fourth server, and self-service passwords (2026-08-30)

A normal user can change their own password. `/etc/shadow` is mode 0600 root,
which is the point of it — and which is exactly what made this impossible: the
change means writing a file the user cannot write.

Unix answers that with a setuid `passwd` binary. **That answer cannot work
here.** The kernel does not read files, `fsd` does — so a `/bin` binary is read
by the *shell* and handed to `SPAWN`, and "this binary is setuid" would be an
assertion made by a user-controlled task the kernel has no way to verify. It is
an escalation path straight through the component the capability model exists
to distrust.

A server inverts it. `accountd` never asks who a program *claims* to be: it
asks the kernel who **sent the message**, a binding only the kernel can make,
and decides for itself. root may set any account's password without supplying
the old one; anyone else may change only their own, and must prove they know
the current one. Every spawnable slot statically holds `TO_ACCT`, safe for the
same reason every slot may call `fsd` — holding the right to *ask* is not
permission to succeed, and the check is in the server. The server holds no
device capability at all: its privilege is policy, not a resource.

- **The slot guards were generalized before the slot existed.** `NUM_TASKS`
  10 → 11 and `FIRST_SPAWNABLE` 5 → 6, so the new server does not eat one of
  the five spawnable slots. The four protected-slot guards in `syscall.rs`
  spelled the bound as the literal `<= 4`, which would have left slot 5
  unguarded — `fg 5` hands the keyboard to a task that never reads it,
  `kill 5` exhausts the supervisor's restart cap. Exactly the failure the
  interactive-shell postmortem named, recurring as predicted.
- **`/etc/shadow` is rewritten without ever being truncated.** A whole-file
  write is truncate-then-write — `ext2` frees the old blocks first — so an
  `fsd` restart or a power loss in that window leaves the file *empty*, which
  locks every account out, root included. The obvious fix (temp file +
  `NP_MV`) is unavailable: `mv` refuses an existing destination on all three
  filesystems. It is not needed either. A shadow line's salt and hash are
  fixed-width, so a password change leaves the file exactly as long with every
  other byte identical, and only the differing range is written. A smaller
  guarantee than atomic rename, and the right one: what matters is not that
  the change is all-or-nothing, but that a failed change never locks anyone
  out.
- **Authorization goes through `SENDER_ID`**, never `GET_ID` of the sender
  slot — see the entry below.

## Message credentials: bound at send, not read at dequeue (2026-08-30)

The kernel now captures the *sender's* credential when a message is **sent**,
and hands it to the receiver through two new syscalls, `SENDER_ID` (65) and
`SENDER_GROUPS` (66). `fsd` authorizes on that instead of `GET_ID(sender)`.

The hole this closes was found by a code review of the (unmerged) account
server, but it lived in `fsd`, in shipped code, on **every** permission check
and every fid op. `GET_ID(sender)` answers "who occupies slot N *now*"; a
server authorizing a request is asking who occupied it *then*. A non-root task
can `MSG_SEND` — which does not block — `EXIT`, and have its slot reaped and
re-spawned before the server drains its mailbox, at which point the request is
authorized as whatever landed in the slot. Slots 5+ are exactly the pool the
shell recycles for every command, so this was the ordinary path. The earlier
`is_live` guard closed only the *dead*-slot half: a **recycled** slot is
perfectly alive, and a message carries a bare `u8` slot number with no
generation to tell the two apart.

Three details that fell out of getting it right:

- **Identity and groups are captured together.** The `SET_ID` group half exists
  precisely so the two cannot be *set* out of step; capturing them out of step
  would have reintroduced the hole one field at a time.
- **Only an unfiltered receive updates the cell.** A filtered one is a
  `MSG_CALL` collecting the reply to a request the server made itself — and
  `fsd` logs to `cond` through exactly that, so a single print mid-request
  would have had it authorize against `cond`'s identity. A request only ever
  arrives on an unfiltered receive, which turns a rule every future server
  would have to remember into a property of the mechanism.
- **Not every sender is a task.** The supervisor's health ping sends as
  `KERNEL_SENDER` (0xFE), which indexes no slot; it now carries no credential
  rather than a synthesized root one. Missing that guard panicked the tick
  handler and hung the machine a second into boot — found because the same
  test script had been run against `main` first and passed.

## Users, part two: `/etc/shadow`, supplementary groups, ancestor-`x` (2026-08-29)

Three of the users arc's named follow-ups, merged as #27/#28/#31. Each was
built as its own branch after the original combined change proved too large to
review as one thing — a split that paid for itself immediately, since reviewing
the modules separately found bugs in each that three passes over the combined
diff had missed.

- **Ancestor-directory `x`-traversal (#27)** — permission enforcement walks
  every ancestor's search bit, not just the object and its parent. The
  deliberate first cut from the users arc, closed.
- **`/etc/shadow` (#28)** — salts and hashes moved out of the world-readable
  `/etc/passwd` (now four fields: `name:uid:gid:home`) into `/etc/shadow`, mode
  0600 root-owned, which `fsd`'s enforcement makes genuinely unreadable to a
  non-root user on ext2 rather than merely marked so. Legacy 6-field lines still
  verify, and `usermod` migrates them on write.
- **Supplementary groups (#31)** — `SET_ID`'s `arg2`/`arg3` carry a gid list
  (`MAX_SUPP_GROUPS` 8) alongside the packed identity word, so identity and
  membership change together; `GET_GROUPS` reads it back, children inherit it at
  spawn, and `fsd` grants the group triad on a primary **or** supplementary
  match. `usermod -G` sets it, `id` prints it. Setting a non-empty list is
  root-only, gated separately from the identity change it rides with, because
  membership is a privilege grant.

**The bug worth remembering is the one the split found in `/etc/shadow`.** The
shell reads an account file into a fixed buffer and reports `0` on overflow.
For `/etc/passwd` that is safe — `0` means "no accounts", and `login` starts a
root session. For `/etc/shadow` the identical `0` means "this user has no
secret", so every password is refused, root's included, with no fallback and no
way to repair it from the machine itself. The two halves of one database had
**opposite failure modes for the same overflow**, and the shadow half crosses
first: its lines are ~90 bytes against a four-field passwd line's ~30, so it
passes 2 KB at ~23 accounts while `/etc/passwd` is still under 700. The secret
lookup now streams one line at a time, which makes the size of the credential
database irrelevant to whether anyone can log in. Verified in both directions —
with the fix a 3814-byte shadow logs in fine; reverting only that change locks
root out with a correct password.

Two smaller ones from the same reviews: `su <uid>:<gid>` **cleared** the group
list while `su <user>` granted it (the numeric branch passed `0, 0`, which at
this ABI means "clear", not "leave alone" — and `manpages/su` documented the two
spellings as equivalent), and `usermod alice -G -g staff` consumed the **next
flag** as its operand, wiping every real membership and exiting 0 reporting
success.

And one that had been true for a while without anyone noticing: **`fsd` was
unsupervised.** Its image had outgrown `supervisor::IMG_CAP` (137 KB against a
128 KB cap), which is not an error — it silently costs the server its
restartability, announced by a single boot warning easy to read past. `register`
now also distinguishes "image too large" from "registry full", because they call
for different fixes and the shared message could name the wrong one.

**#32** then caught the documentation up with all of it — `CLAUDE.md` had still
been describing `/etc/passwd` as `name:uid:gid:home:salt:hash`, the format #28
replaced — and carried the supervisor change, which the branch split had
dropped along with nine doc files.

The day's process lessons, which outlived its code, are in
[`review-and-split-postmortem.md`](postmortems/review-and-split-postmortem.md): six primary
signals that reported success while something was wrong, and the one habit that
caught them (construct the failure before trusting the fix).

## A virtio-entropy RNG: the `RANDOM` syscall, and real password salts (2026-08-29)

Password salts were derived from the monotonic clock and documented as weak from
the day they shipped — an attacker who can bound when an account was created can
bound its salt, which is most of what a salt is meant to prevent. This closes
that, the users arc's named upgrade.

- **`kernel/src/virtio_rng.rs`** — the simplest virtio device in the spec and the
  simplest driver here: one virtqueue, no config space, no device-specific
  feature bits. Modeled on `virtio_console.rs` (discover / init / one queue /
  polled completion). The one structural difference: the descriptor is
  device-**writable** (`VIRTQ_DESC_F_WRITE`), so the **used ring's `len` says how
  many bytes the device actually wrote** — which the spec permits to be fewer
  than asked for, and the driver returns that count rather than assuming a full
  buffer. The device DMAs into a kernel static, never a caller's memory (the
  same "DMA owner stays in the kernel" rule the block and NIC drivers follow).
- **`RANDOM` (syscall 63)** — `(out ptr, out capacity)` → bytes written, or
  `RANDOM_UNAVAILABLE`. Deliberately **not** gated to one task the way `BLOCK_*`
  and `NET_*` are: entropy has no state to corrupt, nothing is leaked by reading
  it, and every account tool needs it.
- **Absence is the ordinary case, not an error.** Only a QEMU run with `-device
  virtio-rng-device` has one; Parallels and the Pi expose no virtio-mmio at all.
  So discovery is silent when there is nothing there, and callers **degrade
  loudly**: `accounts::salt_from(random, clock)` returns `(salt, strong)`, and
  `passwd`/`useradd` print `no hardware RNG - using a weaker clock-derived salt`
  rather than quietly storing a guessable one. Hardware bytes are used *verbatim*
  — they are already uniform, so hashing them would only lose what the device was
  consulted for.
- **The kernel proves the device answers before advertising it**: `init_entropy`
  draws one `u64` and only then installs it, because a device that initializes
  but returns nothing would hand userland a silent zero salt — worse than having
  no device at all.
- **Verified by running the same account creation on three boots** (fresh disk
  image each time, identical script): without the device, the warning appears and
  the account is still created; with it, no warning and the two runs produced
  **different** salts (`c260a909…` vs `f6850713…`) — which is the actual evidence
  the bytes are entropy rather than a deterministic function of the boot.
  `run-image` and `run-image-ext2` now attach the device; the other targets
  deliberately don't, so the degradation path stays exercised.

## picolibc stdout: buffered at the write boundary, and a pipeline hang fixed (2026-08-29)

The libc arc's one stated open follow-up, closed - plus a real bug it uncovered
next door.

- **One IPC round trip per line, not per character.** Every `write(1, ...)` is an
  IPC round trip (an `MSG_CALL` to `cond`, or an `MSG_SEND` to a pipe consumer),
  and picolibc's `posix-console` stdio is *unbuffered*, so `printf` cost one
  round trip **per character**. Our own `stdio.c` buffers, which is why the
  hand-rolled libc never felt this. The buffer now lives in `file.c` at the
  **`write` boundary** rather than in one stdio, so it works for whichever C
  library is linked - and for a program calling `write(1, ...)` directly.
- **Line buffered, not fully buffered** - a flush per line keeps output
  interactive and matches the line-oriented filters on the other end of a pipe,
  while still collapsing a per-character `printf` into one message per line.
- **Three things stay unbuffered on purpose**, because buffering them would
  change observable behaviour rather than just batch it: `fd 2` (stderr) writes
  straight through *after* flushing fd 1, so a message printed just before a
  crash is out and in order; a `read` from fd 0 flushes first, so a prompt with
  no trailing newline appears before the program waits for the answer (the
  stdin/stdout tie); and exit flushes.
- **The bug next door: a picolibc program in a pipeline hung.** Exit flushing has
  to happen in `_exit` - the one path *every* C library's `exit` reaches -
  because a picolibc program does **not** link our `stdlib.c`; picolibc supplies
  `exit()`. Which meant `__libc_end_stdout()` (the end-of-stream marker a pipe
  consumer waits for) was never called on that path at all. Demonstrated rather
  than assumed, by rebuilding without the new hook: `cpico | wc` printed
  **nothing**, `wc` stayed blocked forever, and the shell never returned to a
  prompt. With the hook: `9 41 243`. `__libc_end_stdout` is now idempotent
  (our `exit()` still calls it) and flushes before sending the marker, so the
  marker can never overtake the data.
- **Verified** on `run-image-ext2`: `cpico` renders identically on the console;
  `cpico | grep ^s` and `cpico | wc` both work (a picolibc program as a pipeline
  stage, which had never actually been tested); `cdemo | grep sum` and
  `cfile | grep hello` confirm the hand-rolled libc still works through the new
  buffer. Zero `R_AARCH64_ABS64` across all four C binaries.

## `grep` gets real regular expressions - a shared `regex` crate (2026-08-29)

The last of the roadmap's "Open gaps" small items, and the one it called *"a
separate, larger arc"*: `/bin/grep`'s pattern is a **POSIX extended regular
expression** now, not a plain substring.

- **A new pure `regex` crate** at the repo root, the `accounts` shape: `no_std`,
  no I/O, no syscalls, **no heap**, and **host-unit-tested** (`cargo test -p
  regex --target aarch64-apple-darwin`, 13 test groups / ~90 assertions). A
  regex engine is the strongest case this codebase has for a foreign observer,
  and a pure crate is the cheapest one available. It is also reusable: an
  editor's search and a future `find` want exactly this.
- **Syntax** (ERE / the `egrep` dialect): `.` `*` `+` `?` `[a-z]` `[^0-9]` `^`
  `$` `|` `(...)` and `\` escapes, all unescaped-by-default. Not supported,
  deliberately: back-references, `{n,m}`, `[:alpha:]`, submatch capture.
- **`-F` keeps the old behaviour** (literal substring). ERE is the default,
  chosen over POSIX's BRE-by-default-plus-`-E` to avoid carrying two escaping
  dialects; it does mean `grep 1.2` now matches `132`.
- **Shape: AST → program → explicit stack.** Parse to a fixed node array, emit a
  fixed instruction program with absolute jump targets (emitting *from an AST*
  is what keeps those valid - nothing is ever shifted), then run it with an
  **explicit backtracking stack** rather than host recursion. That last one is
  load-bearing for this OS: a recursive matcher's depth grows with the *input*
  (`a*` over a 256-byte line is 256 frames), and a userland program here has a
  32 KB guarded stack. An explicit stack makes the worst case a fixed 2 KB array
  - the sixth time this arc's stack ceiling has shaped a design.
- **Non-termination is designed out, not budgeted around.** A `*`/`+` whose body
  can match empty (`(a*)*`, `(a|)*`) is the one construct that lets a
  backtracking matcher spin without progress, so it is **rejected at compile
  time** with a named error. POSIX allows such patterns; refusing them buys the
  guarantee that every *accepted* pattern terminates, since each repeat
  iteration now consumes at least one byte. The step budget is left as a
  backstop against merely *exponential* patterns (`(a|aa)+b`), and when it runs
  out the answer is `Match::Limit` - **not** a silent "no match". `grep` skips
  that line and says so once.
- **The line terminator is stripped before matching**, so `$` anchors to the end
  of the visible text rather than to a `\n` the user never typed.
- **A bad pattern is an error, not a fallback**: `grep (` prints
  `bad pattern: unbalanced parenthesis` and exits. Quietly searching for
  something other than what was asked is worse than failing.
- **Shell fix found by the new failure path.** A stage that rejects its own
  arguments now exits *before* the shell delegates the pipe capability, so every
  bad pattern printed a second, misleading `pipe: could not authorize the
  stream` on top of the real message. The shell now checks whether the consumer
  had already exited - in which case it has explained itself - and stays quiet;
  a genuine delegation failure still reports.
- **Verified** on `run-image-ext2` across three sessions: `^root`, `root|user`,
  `-v ^root`, `-n ^[a-z]+:`, `/Users/[a-z]+:`, `.`, `-i`, `:$` and `^r.*:$`
  anchoring, `-F [a-z]` staying literal, and all three compile errors
  (unbalanced parenthesis, unterminated class, empty repeat) reported cleanly.

## Symbolic-mode `chmod`, `chown` by name (2026-08-29)

The two write halves of the mode/owner surface, finishing the "small polish"
the users/permissions arc left behind.

**`/bin/chmod` takes POSIX symbolic modes** as well as octal.

- **`[ugoa...][+-=][rwxXst...][,...]`**: `chmod u+x script`, `go-w`, `a=rx`,
  `u+rw,go+r` (comma clauses applied left to right, each seeing the last one's
  result), multi-op clauses (`u+x-w`), and the copy form `g=u` ("give group what
  the owner has"). `X` is the conditional execute — set only if the target is a
  directory or already carries some execute bit. `s`/`t` set setuid/setgid/sticky;
  those bits are **stored** (ext2 keeps the full low 12) but nothing acts on them
  yet — this system has no setuid execution, and the man page says so.
- **Naming no "who" means `a`.** There is no umask here, so a bare `+x` really is
  all three fields, where POSIX would mask it. Documented rather than silently
  divergent.
- **Symbolic is relative, so it stats first.** An octal mode is absolute and goes
  straight to `NP_CHMOD`; a symbolic one needs the current bits (and the
  directory flag for `X`), so `chmod` reads them with `fs_stat` and applies the
  expression to what it finds. A filesystem with no mode to build on (FAT32/
  exFAT/`/proc`, `mode_valid == 0`) gets the same "not supported by this
  filesystem" refusal the write itself would have given.
- **Tested twice over.** The parser is pure (bytes + current mode → new bits), so
  it was developed against a **host harness** — 27 cases including every operator,
  the copy form, `X` on a file vs a directory, clause chaining, and six malformed
  expressions that must be rejected — before being wired in (the same
  "host-harness the pure part" move the GPT-CRC work used). Then end to end on
  `run-image-ext2`: `644` → `u+x` → `744`, `a=rx` → `555`, `u+rw,go+r` + `g=u` →
  `775`, `a+X` leaves a plain file alone but takes a directory `644` → `755`, and
  `chmod q+z` / `chmod u` are rejected while `chmod 755` still works.

**`/bin/chown` takes names** as well as numeric ids — the twin gap the `chmod`
work surfaced (its module doc still claimed "there is no `/etc/passwd` yet",
written before the users arc shipped).

- **`chown alice:staff f`**, `chown alice f`, `chown :staff f` — each field
  resolved through `/etc/passwd`/`/etc/group` with the shared `accounts` lookups,
  the same parser `login`/`su`/`id` use. Numeric ids still work unchanged.
- **An all-digits field is always an id**, never a name lookup — the rule `su`
  and `useradd -g` already follow, so `chown 1000 f` can't be hijacked by an
  account literally named `1000`.
- **Both fields resolve before anything is written.** An unknown name exits with
  `no such user: bob` / `no such group: nogroup` *before* the single `NP_CHOWN`,
  so a half-applied `chown user:nogroup` (uid changed, group not) is impossible —
  the same prepare-then-commit shape as the `useradd` fix below.
- **One deliberate POSIX divergence, documented:** GNU's trailing colon
  (`chown alice: f`) also sets the group to alice's login group; here it leaves
  the group alone, matching what the numeric form has always done. The man page
  says so rather than diverging silently.
- **Verified** on `run-image-ext2`: `user` → `1000:0`, `user:staff` → `1000:1500`,
  `:0` → group only, `501:20` numeric, and `nobody` / `user:nogroup` / `:`
  rejected with the file left untouched.

## Small-gaps cleanup: `useradd` is atomic + `/etc/skel`, one account-file reader (2026-08-29)

Two of the roadmap's small open items, both code-review notes left by PR #22.

- **`useradd` no longer half-creates an account.** It writes three things —
  `/etc/group`, the home directory, `/etc/passwd` — with no multi-file
  transaction to lean on, and it used to write the *account line first*, then
  best-effort the group and home, reporting success either way. A failure after
  the passwd write left an account whose primary group or home never got made.
  The order is now chosen so the **`/etc/passwd` write is the single commit
  point**: group and home are prepared first, and if either fails nothing is
  committed and the tool exits non-zero; if the commit itself fails, the prep is
  **rolled back** (the group line removed via a new `accounts::remove_line`, a
  home directory we created removed). Two latent siblings of the same bug went
  with it: a user-private group whose name already existed left the account's gid
  naming *nothing* (now the existing group's gid is adopted), and an existing
  *file* where the home should go was silently `chmod`ed as if it were the home
  (now refused, `FS_ERR_NOT_A_DIRECTORY`).
- **`/etc/skel`.** If it exists, its **top-level files** are copied into a home
  `useradd` just created — each chowned to the new user and carrying the template
  file's mode (a `600` template lands as `600`). There is no `/etc/skel` by
  default and its absence is silent; subdirectories are reported and skipped (a
  first cut — recursion wants a path stack this fixed frame doesn't have); and a
  home that `useradd` merely *adopts* is left alone, since dropping files into a
  directory someone else made is not this tool's call. The copy runs **after** the
  commit and its failures are **warnings**: skel content is a convenience, the
  account/group/home are already complete without it, and keeping it post-commit
  leaves the rollback above a plain `rmdir` (which would fail on a directory we
  had already filled). The copy loop is `/bin/cp`'s shape — truncate, then
  `fs_read_bulk`/`fs_write_at` by chunk — repeated rather than shared, since a
  `/bin` program can't spawn another.
- **One account-file reader in the shell.** `login::read_passwd` and
  `read_account_file` were the same chunked `FS_DATA_MAX` loop, differing only in
  login's bounded `NO_FS` retry (fsd may still be mounting at boot). Merged into
  one `read_account_file` carrying the retry; `login`, `su`, and `id`'s name
  lookups all come through it. (`ulib::read_file_all` stays separate — it's in
  the `/bin` programs, and the shell has its own fs layer.)
- **Verified** on `run-image-ext2` over two unattended QEMU sessions (the
  paced-stdin recipe): `useradd -g nosuchgroup` refuses before writing anything;
  `useradd dave` with `/Users/dave` a file fails at the home step and leaves
  **neither** `/etc/passwd` nor `/etc/group` touched (the rollback); `useradd
  alice` still creates account + group + home owned `1001:1001`; `useradd -g devs
  bob` uses `devs` and invents no second group; `useradd carol` with an existing
  `carol` group adopts its gid (2000); `useradd erin` adopts an existing home and
  chowns it; and `login` + `su bob` + `id` confirm the merged reader. For
  `/etc/skel`: no skel dir → empty home, silently; with `README` (644) and
  `NOTES` (600) → both copied to `alice`, owned `1002:1002`, modes preserved,
  contents intact; a `sub/` directory reported and skipped; and `bob`, whose home
  already existed, left empty. Plus the
  `accounts` host tests (now 9 — `remove_line` round-trips with `append_line`).

## Account management: passwd/useradd/groupadd/usermod, names, groups, homes (users arc, step 4 — "closing the security arc")

The users/permissions arc's account layer above the kernel identity: tools to
**create and manage users and groups**, name resolution, and per-user home
directories. This is the "close the security update" pass — the model was
**option 1** (root-only admin tools) built on a **shared helper** so a later
self-service `passwd` (an `accountd` server or a setuid bit) slots in without a
rewrite.

- **New `accounts` crate** (repo-root, pure `no_std`, **host-unit-tested** —
  `cargo test -p accounts --target aarch64-apple-darwin`, 8 tests): the single
  home for `/etc/passwd` + `/etc/group` parsing/formatting, SHA-256 password
  hashing, salt derivation, name↔id lookups, and the `replace_line`/`append_line`
  file-rewrite helpers. `login` and every `/bin` account tool call it, so the
  logic exists once; it also absorbed the shell's duplicated `sha256.rs`.
- **`/bin/passwd [user]`** — set a password (root only): prompts twice (echo
  off), fresh clock-derived salt, rewrites the one account line.
- **`/bin/useradd <name> [-u uid] [-g group|gid]`** — create a user (root only):
  appends the account, prompts the initial password, creates a **user-private
  group** (`gid == uid`, the Linux default) when `-g` is absent, and makes +
  chowns the home directory `/Users/<name>`.
- **`/bin/groupadd <name> [-g gid]`** and **`/bin/usermod <user> -g <group|gid>`**
  — create a group / set a user's **primary group** (root only). The group model
  is **primary-gid** (a task carries one kernel gid); full supplementary-group
  membership stays a kernel-identity tier.
- **`su <username>`** — root drops to a named account (numeric `su 1000:1000`
  still works). A non-root `su` stays denied (the kernel escalation guard).
- **`id` shows names** — `uid=1000(user) gid=1000(user)`, resolved via
  `/etc/passwd` + `/etc/group`, numeric fallback if unlisted.
- **Per-user homes under `/Users`** — the login home for `user` is `/Users/user`;
  login exports `HOME`, and the shell expands a leading **`~`** to `$HOME`
  (`cd ~`, `cat ~/f`). The ext2 image chowns `/Users/user` to the user, so the
  permission-enforcement demo is real (a user writes in `~`, `/` is denied).
- **`/etc/group`** (`name:gid:members`) staged by `scripts/mkgroup.py`; the
  account files are read chunked into a 2 KB buffer (~20 accounts), matching the
  tools' write cap.
- **Salts are clock-derived** (`MONOTONIC_US` + hash) — documented as weak; a
  virtio-entropy `RANDOM` syscall is the noted upgrade. All tools are PIE-safe
  (byte-only parsing; `llvm-readobj -r` shows zero `R_AARCH64_ABS64`).
- **New files/dirs are owned by their creator** — a bug the arc *surfaced*: ext2
  `touch`/`write_file`/`mkdir` hardcoded `uid/gid = 0`, so a logged-in user's new
  file was root-owned and the follow-up data write was denied (a user couldn't
  use its own home). fsd now stamps the caller's identity onto the fs
  (`set_creator`, from `GET_ID(sender)`) before each op; ext2 creates with it
  (root → `(0,0)`, unchanged for boot/format). Verified: a `user` session writes
  `~/note.txt` and reads it back, while `touch /` stays `permission denied`.
- **Verified end to end** on `run-image-ext2` (login `user`: `id` names, home,
  `~`, home-write allowed, `/`-write denied; login `root`: `useradd`/`groupadd`/
  `usermod`/`su carol` → `uid=1001(carol) gid=1002(staff)`), plus 8 `accounts`
  host unit tests (`cargo test -p accounts --target aarch64-apple-darwin`).
- **Two code-review fixes before merge** (PR #22): ext2 `write_file`'s overwrite
  branch preserved the old inode's `mode`/`links` but not its owner, so with
  creator ownership live, *overwriting* an existing file re-owned it to the
  writer (POSIX overwrite never chowns) — now preserves `uid`/`gid` too; and
  `/bin/id` read `/etc/passwd` with the 512-byte inline read while
  `login`/`su`/`useradd` read the full ~2 KB, so it couldn't resolve names past
  ~5 accounts — switched to the bulk read. See
  `docs/postmortems/account-management-postmortem.md`.

## picolibc: the real C library (libc arc, step 6)

Unmodified standard-C stdlib code now runs on Ouroboros through a **picolibc
port** — `%f`/`%e`/`%g` float formatting, `snprintf`, `qsort`, `malloc`,
`strtol`, the things the hand-rolled libc (steps 3–4) couldn't do. picolibc is
the C library; our `libc/src` stubs are its *porting layer*.

- **picolibc 1.8.9, built `-fPIC`** → it self-relocates under our existing PIE
  loader with **`R_AARCH64_RELATIVE` only, zero `ABS64`** (the recurring
  unloadable-relocation trap — checked with `llvm-objdump -R`). No loader or
  kernel change was needed; the whole port is a build-and-link exercise.
- **Its stdio bottoms out at our stubs.** Built with `-Dposix-console=true`,
  picolibc wires `stdin`/`stdout`/`stderr` to fd 0/1/2 — i.e. to the
  `write`/`read`/`open`/`close`/`lseek`/`fstat`/`sbrk`/`_exit` in `libc/src/`
  (`os.c`, `file.c`), the same stubs the hand-rolled libc used. The porting
  layer is compiled against picolibc's *own* headers so struct/ABI shapes
  (`struct stat`, flags) match.
- **Two compiler-rt builtins carried ourselves** (`libc/pico/builtins.c`):
  `__lshrti3`/`__ashlti3`, the 128-bit shifts picolibc's exact-float (ryu) path
  references. macOS ships compiler-rt only as Mach-O (unusable for our ELF
  link), so these two are hand-written (split-into-64-bit-halves, since clang
  lowers a variable 128-bit shift to these very calls).
- **`-Dnewlib-global-errno=true`, no TLS, no picocrt** (we use our own `crt0`),
  no semihosting/multilib/tests. See `libc/picolibc-cross.txt` (the meson
  cross-file: clang `-target aarch64-none-elf` + `--ld-path=…/ld.lld`, LLVM
  binutils from the Rust toolchain).
- **`make cpico-bin` → `/bin/CPICO`** (`libc/picodemo.c`): booted, logged in,
  ran it — `pi=3.14159  e=2.718e+00  g=1.23457e+06`, `qsort: 1 2 3 5 8 9`,
  `snprintf`/`malloc`/`strtol` all correct, exit code 0.
- **The prebuilt lib is committed** (`third_party/picolibc-prebuilt`, ~2.1 MB:
  a debug-stripped `libc.a` + headers), so a fresh checkout needs no meson/ninja
  to build. `scripts/build-picolibc.sh` regenerates it; the 39 MB source clone
  and build trees are gitignored.

Remaining in the arc: port a real application (SQLite, a small C compiler) — now
"port one more program," not "invent the mechanism."

## Fids: server-side open-file handles (libc arc, step 5)

`fsd` now has real **open-file handles** — a `fid`, which is exactly what a
POSIX fd is (and a 9P fid). The deferred-since-cluster-Phase-0 feature: *a POSIX
fd ≈ a 9P fid*, one mechanism serving both C portability and the proper 9P
model. The C libc's file I/O now uses them.

- **Five new fsd verbs** (`ninep-abi`): `NP_OPEN` (path + flags → a fid ≥ 3,
  usable directly as a C fd), `NP_PREAD`/`NP_PWRITE` (fid + offset), `NP_FSTAT`,
  `NP_CLUNK`. A small per-client fid table lives on `fsd`'s stack (`MAX_FIDS`,
  owner-checked); when full, `NP_OPEN` first reaps fids whose owner task has died
  (`TASK_STATE`) — the pragmatic answer to fsd not being told when a client dies.
- **Permission is checked once, at open** (POSIX semantics): `NP_OPEN` runs the
  `check_access` gate (R for a read-open, W for a write/create-open); the
  subsequent `NP_PREAD`/`NP_PWRITE` skip it — verified on ext2, where a
  non-root user's `open` of the root-owned `/` for create is denied.
- **They coexist** with the path-per-op verbs — no client migration. The C libc
  (`file.c`) switched to fids; the shell/`ulib`/cluster export stay path-based
  (`cat` reads the same file `cfile` wrote via a fid). The cursor stays
  client-side and rides each read/write offset (authentic 9P).
- **`NP_STAT`'s reply builder** was factored into a shared `write_stat_reply`
  used by both the path `NP_STAT` and the fid `NP_FSTAT`.

Verified: `cfile` writes/reads a file entirely through fids, `cat` confirms it's
on disk, `cfile | grep hello` pipes cleanly, and the ext2 permission-at-open
denial holds.

## C file I/O + pipe-aware output (libc arc, step 4)

C programs can now **read and write files**, and their output **flows through
pipes** — so a C program is a real participant in the shell, not just a
compute-and-print toy. `# cfile` writes `/CTEST.TXT`, stats it, and reads it
back (the shell's own `cat` confirms it's on disk); `cfile | grep hello` filters
its output.

- **`libc/src/file.c`**: `open`/`read`/`write`/`close`/`lseek`/`fstat` over
  `fsd`'s `NP_*` verbs (`MSG_CALL` to `FSD_TASK`), through a small fd table
  (fds ≥ 3 hold a path + cursor, since `fsd` is path-per-op). Reads use the
  inline `NP_READ_AT`; writes grant the buffer + `NP_WRITE_AT`; `fstat` reads
  `NP_STAT`. Relative paths resolve against the cwd (`GET_CWD`); tree 0 (the
  default disk mount) only, for now. New `<fcntl.h>`/`<sys/stat.h>` + `make
  cfile-bin` → `/bin/CFILE`.
- **`write(1|2)` is stdout-target-aware:** to the console (batched via `cond`),
  or — when the program is a pipe producer — to the consumer via `MSG_SEND`,
  with an end-of-stream marker on `exit`. C programs now work in pipelines.
- **Two bugs the pipe test caught and fixed:** `printf` was emitting *one
  `write` per character* (a flood of 1-byte pipe messages), and `pipe_write`
  gave up on a full consumer mailbox instead of yielding — together they dropped
  bytes and merged lines downstream. Fixed by **buffering** stdout (flush on
  newline / full / exit) and making the pipe send **yield + retry** on
  `MSG_ERR_FULL` (the same shape as `ulib::pipe_out`).

Next: file descriptors as real server handles (fids), then port picolibc/newlib.

## A minimal libc: C programs with printf/malloc/strings

The libc arc's third step — a real (if small) C standard library, so a C program
is written *normally* (`#include <stdio.h>`, call `printf`/`malloc`) instead of
hand-rolling syscalls. `# cdemo` prints formatted output, allocates memory, and
sums 1..100 = 5050.

- **`libc/`** now has standard-ish headers (`libc/include/{stdio,stdlib,string,
  unistd}.h`) and sources (`libc/src/`): `crt0` (`_start`), `os.c` (the syscall
  stubs — `write`→console via `PUTC`, `read`→keyboard via `READ_CHAR`,
  `sbrk`→the `HEAP_INFO` region, `_exit`→`EXIT`), a minimal `printf`
  (`%d`/`%i`/`%u`/`%x`/`%X`/`%c`/`%s`/`%%`), `malloc`/`free` (a bump allocator
  over `sbrk`; `free` a no-op), and the `string.h` essentials. `make cdemo-bin`,
  staged as `/bin/CDEMO`.
- **This is where the last two steps pay off:** `sbrk` keeps its break pointer in
  a `.bss` `static` (unlocked by the `.data`/`.bss` milestone), and the whole
  thing rides the C-runs-on-Ouroboros toolchain path.
- **`-fno-builtin` on the libc sources** so the optimizer doesn't rewrite
  `string.c`'s `memcpy`/`memset` loops into calls to themselves (a classic
  freestanding-libc self-recursion); user programs still get builtins, which
  resolve to the libc's own `memcpy`. Zero `ABS64`, no undefined symbols.
- Verified fresh-per-spawn (ran twice, identical output — the bump heap
  re-initializes each spawn). `libc/hello.c` stays the self-contained no-libc
  proof + `.data`/`.bss` regression test.

Still to grow: file I/O (`open`/`read`/`close` via `fsd`, an fd table), a
stdout-target-aware `write` (pipes/redirection), then picolibc/newlib.

## Userland `.data`/`.bss` support: programs can have globals/statics

The libc arc's second step, and the real unblock for non-trivial C: **userland
programs may now have mutable statics/globals.** A C global or file-scope array,
or a simple Rust `static mut`, lands in `.data` (initialized) or `.bss` (zeroed)
— previously the linker script `ASSERT`ed both empty.

- **The loader already had the mechanics.** `loader.rs`'s `copy_segments` copies
  each `PT_LOAD` segment's `p_filesz` file bytes *and* zeroes the `p_memsz -
  p_filesz` tail (a real `.bss`), and `elf_region_size` sizes the region to
  `p_memsz` — in *both* the boot-load and runtime-spawn paths. So the change was
  removing the two `ASSERT(SIZEOF(.data/.bss)==0)` guards in
  `programs/linker.ld` (a deliberate scope-gate, not a technical gap) and
  **verifying** it actually works. No kernel change.
- **Verified fresh-per-spawn.** `libc/hello.c` now exercises an initialized
  `.data` global (`g_data = 7`) and a `.bss` global (`g_bss`): it reads `data=7
  bss=0`, mutates both to `data=8 bss=5`, and — run twice — starts at `data=7`
  *both* times, proving each spawn loads a fresh copy of `.data` rather than
  sharing a mutated region. A global holding a pointer emits an
  `R_AARCH64_RELATIVE` the loader applies (confirmed: two RELATIVE, zero ABS64).
- **Caveat for Rust:** this does *not* lift the separate liballoc ceiling —
  `alloc`'s collections still fail to link on an `R_AARCH64_ABS64` in prebuilt
  liballoc. Plain scalar/array `static`s are now fine, though.

Next in the arc: a real libc (crt0 + POSIX syscall stubs), now that C programs
can hold state. See `docs/processes.md`'s "Writing a program in C".

## The first C program runs on Ouroboros (userland-libc arc begins)

The foundational milestone of the POSIX/C-portability arc: a **C program,
cross-compiled, runs on Ouroboros** through the same loader and syscall boundary
the Rust programs use. `# chello` → `hello from C on Ouroboros`, spawned and
reaped by the shell like any `/bin` program.

The point was to prove the **toolchain path**, which was the one real
uncertainty — the rest of the arc is growing a libc, not inventing a mechanism:

- **clang → our PIE format.** Apple's system `clang` targets
  `aarch64-unknown-none` (ELF), and Rust's bundled **LLD** (`ld.lld`) links the
  object against the *same* `programs/linker.ld` and PIE flags
  (`-fPIC`/`-pie`/`--no-dynamic-linker`) the Rust programs use, then
  `llvm-objcopy` strips it to the identical `.bin` shape. No extra cross-toolchain
  to install. `make chello-bin`.
- **The loader needed no changes.** The C ELF is `ET_DYN`, entry at offset 0
  (`_start` in `.text.start`), zero problematic relocations (no `R_AARCH64_ABS64`,
  no `.data`/`.bss` — the linker script's ASSERTs held), so the existing
  loader/spawn path loads and relocates it exactly like a Rust program.
- **`libc/hello.c`** is deliberately self-contained for now — its own `_start`
  plus inline `svc` syscall stubs (`putc`/`exit`) — because the milestone is the
  *path*, not the library. The real libc (crt0 + POSIX syscall stubs
  `_write`/`_read`/`_open`/`_sbrk`/`_exit`/…, then picolibc/newlib on top) grows
  from here. Constraints inherited from the loader (no static mutable state yet,
  so no globals/`.data`/`.bss`) are documented in `docs/processes.md`.

## Permission enforcement: the file mode/owner finally means something (arc step 3)

The last piece of the users/permissions arc. The three inputs existed — file
**mode/owner** (stat/chmod/chown), a per-task **identity** (login), and the IPC
layer telling `fsd` **who sent** each request — but nothing joined them. Now
`fsd` **checks** the caller against the target's owner + mode and refuses with
**`FS_ERR_PERM`** ("permission denied") when the classic Unix rule says no.

- **The check** (`fsd`'s `check_access`, gating every `NP_*` file verb): look up
  the caller's uid/gid (`GET_ID(sender)`), then — **root (uid 0) bypasses** —
  compare against the file's owner/mode via the owner→group→other triad. Reads
  need `r` on the target; writes need `w` (on the file, or the parent dir when
  creating); create/delete/rename need `w` on the parent dir; `chmod` is
  owner-or-root; `chown` is root-only.
- **ext2 only.** FAT32/exFAT/`/proc` return `mode: None` from `stat`, which the
  check treats as unrestricted — the same honest per-FS degradation as
  `chmod`/`chown`. So the FAT *boot* disk is unchanged; enforcement bites on an
  ext2 disk (`run-image-ext2`).
- **Deliberate first-cut scope:** the check covers the *object* of the operation
  (and the parent dir for namespace changes), but **not** the search (`x`) bit on
  every ancestor directory — that POSIX path-traversal check is a clean
  follow-up, kept out so the whole thing lives centrally in `fsd`'s dispatch
  rather than woven into each filesystem's path walk. Remote (cluster) requests
  come through `netd` (a root server) and stay machine-authenticated by the
  cluster key; per-user cluster identity remains a named future tier.
- **Root bypass is the safety valve** — a bug in the check can only ever
  *over*-restrict a non-root user, never lock root out.

Verified on QEMU (ext2): as root, set up `/secret` (mode 600) and a user-owned
`/u`, then drop to the user (`su 1000`) — `cat /secret` → "permission denied",
`touch /nope` (writing root-owned `/`) → "permission denied", but `touch /u/mine`
(a dir the user owns) succeeds and `ls /u` shows it; the user still runs `/bin`
programs (755, world-executable). The FAT boot image is unaffected (a user
`touch`es freely there). **This completes the users/permissions arc** — the
roadmap's #1 gap.

## Login: authenticated sessions (the login arc, step 2)

The shell now **gates every session on a login prompt** — username + password,
checked against `/etc/passwd` — and runs the session as that user. Step 2 of the
users/permissions arc, built on the identity primitive from step 1.

- **Saved-uid, not a separate login process.** The shell stays task 0 and uses a
  POSIX-style **saved identity**: root drops to the logged-in user, and on logout
  restores root (`SET_ID` back to the saved identity) to re-prompt. Chosen over a
  `login`-as-init process because that would have required rewiring the
  capability model's "slot 0 = the shell" assumption (a security-sensitive
  refactor); the saved-uid path delivers the same login → session → logout →
  re-login UX with no capability changes. The kernel gained `SAVED_IDS` +
  `apply_id`; a child's saved identity is its *own* uid (not the parent's), so a
  user's programs can never restore root.
- **Escalation is closed at the shell.** Because the shell's saved identity is
  root (for logout), a naive `SET_ID(0)` from a logged-in user would escalate —
  so `su` is now **root-only** (enforced in the shell, the login TCB). A user's
  only route to root is `logout` + logging in as root; child programs can't
  restore root at all. Verified: as `user`, `su 0` is denied and `id` stays 1000.
- **Auth.** `/etc/passwd` is `name:uid:gid:home:salt:hash` with
  `hash = SHA-256(salt‖password)` — salts/hashes precomputed at build time
  (`scripts/mkpasswd.py`), so login only *verifies* (no runtime RNG). SHA-256 is
  copied into the shell (`sha256.rs`, from netd's validated impl; a shared crate
  is a noted follow-up). Passwords are read with echo off; the check is
  constant-time. DEV accounts: `root`/`root`, `user`/`user`. No `/etc/passwd` →
  login falls back to a root session (the "no accounts configured" bootstrap).
- **`logout`** (and `exit`) end a session; the shell never exits (it's task 0).
  Each session starts clean (fresh env + cwd). New `man login`.

Verified on QEMU (FAT32 + ext2): boot shows `login:`; `user`/`user` → `$` prompt,
`id` → `uid=1000`; a wrong password → "Login incorrect"; `logout` → back to the
login prompt; `root`/`root` → `#` prompt, `id` → `uid=0`; and `su 0` as the user
is refused. (Per-user `/home` and `passwd`/`useradd` are the next small steps;
home is `/` for now.)

## User identity: a uid/gid per task (the login arc, step 1)

The first step of the users/permissions arc: **every task carries a user
identity**, the unforgeable foundation a permission check (a later step) will
build on. Login, passwords, `/etc/passwd`, and `/home` come next; this is just
the primitive plus the ability to see and change it.

- **Where it lives — the kernel, deliberately.** This *reverses* the roadmap's
  tentative "identity is probably a userland construct" note, on security
  grounds: the kernel is the only component that unforgeably knows an IPC
  message's real sender, so it is the right root of trust for the
  task→identity binding. One packed `(gid << 32) | uid` per task slot
  (`tasks.rs`'s `IDS`, mirroring `STDOUT_TARGET`), default `0` (root:root) at
  boot. Names/passwords/policy stay 100% userland — the kernel only knows
  uid/gid are numbers.
- **Two syscalls**: `SET_ID` (61, set the caller's uid+gid) and `GET_ID`
  (62, read any task's packed identity). The privilege rule is the whole model
  for now: **only root (uid 0) may change identity** — root can *drop* to any
  user (a login's mechanism), a non-root task can't change its uid at all
  (`SET_ID_DENIED`), so there's no escalation and `su`-back-to-root will need
  authentication (the login step).
- **Children inherit** their parent's identity at `SPAWN` (like the namespace),
  so a command runs as whoever started it; identity resets to root on task
  death alongside the other per-slot clears.
- **`/bin/id`** prints `uid=N gid=M` (numeric — no names yet). **`su`** is a new
  shell *builtin* (`su <uid>[:<gid>]`, chown-style, numeric) — a builtin because
  `SET_ID` acts on the caller, so it must change the shell's *own* identity, not
  a short-lived child's. The prompt now shows **`#` for root, `$` for a normal
  user** — the most visible sign of the primitive.

Verified on QEMU: boot prompt is `#`; `id` → `uid=0 gid=0`; `su 1000:1000` flips
the prompt to `$` and `id` (a spawned child) then reports `uid=1000 gid=1000` —
proving inheritance across spawn; `su 0` is refused ("only root may change
identity") and `id` still shows `1000` — proving no escalation.

## `chmod` / `chown`: the write side of the mode/owner surface

The `stat` surface made mode/owner *readable*; now they're *writable* too.
`chmod` and `chown` change an ext2 file's permission bits and owner — the write
twin of `ls -l`'s new columns. Read-only on every other filesystem (they can't
model it): **ext2 only**.

- Two new verbs — **`NP_CHMOD`** (`a1` = mode) and **`NP_CHOWN`** (`a1` = uid,
  `a2` = gid, `u64::MAX` = "leave unchanged", so uid-only/gid-only need no
  separate verb). `fsd`'s `Filesystem::chmod`/`chown` dispatch to the ext2 arm;
  the others return the new **`FS_ERR_NOT_SUPPORTED`** code (`ls -l`-style honest
  per-filesystem degradation, not a silent no-op).
- ext2 patches the inode field **in place** — a surgical read-modify-write of
  just the mode (offset 0) or uid/gid (offsets 2/24), *not* the existing
  `write_inode` (which zeroes the whole slot for a fresh inode and would wipe a
  pre-existing file's timestamps/flags). `chmod` preserves the `S_IFMT` type
  nibble, so it can't turn a directory into a file.
- **`/bin/chmod`** (`chmod <octal> <file>`) and **`/bin/chown`**
  (`chown <uid|uid:gid|:gid> <file>`) — numeric only (no symbolic `u+x`, no name
  lookup: there's no `/etc/passwd` yet). All arg parsing works in bytes, never
  slicing a `&str` by a runtime index (the PIE relocation trap).
- The 9P **export relays both verbs** (a new `fsd_call3` forwards `chown`'s third
  param), so a remote `chmod /mnt/a/f` works the same as local — mirroring the
  already-proven touch/mkdir/stat relays.

Verified on QEMU: `chmod 640` + `chown 7:8` on an ext2 file → `ls -l` shows
`-rw-r----- 7 8`; `chmod 700` then shows `-rwx------ 7 8` (owner preserved);
`chmod 2755` renders the setgid bit as `-rwxr-sr-x` (mode/owner each preserving
the other). The foreign observer confirms it: **e2fsck -fn is clean** after the
in-place edits, and macOS `debugfs` reads back `Mode: 0700 User: 7 Group: 8`
exactly. On FAT32, `chmod`/`chown` report "not supported by this filesystem
(mode/owner need ext2)". (Remote-over-cluster relays compile and mirror working
code but weren't two-node-booted this session — the 2vm images are FAT32.)

## `stat` mode/owner surface: `ls -l` shows permissions and owners

The per-file `stat` op (`NP_STAT`) reported size, a directory flag, and an
mtime. It now also carries **POSIX mode + owner** — the keystone the whole
users/permissions arc was waiting on (see `docs/gap-analysis.md`). Read-only:
*stored + surfaced, not enforced*, and no `chmod`/`chown` write path yet.

- The `NP_STAT` result record grew from **20 → 27 bytes**: a `u16` mode (ext2's
  `i_mode` — the `S_IFMT` type nibble + 12 permission bits), a `u16` uid, a
  `u16` gid, and a `mode_valid` byte. The triple sits *after* the original 20,
  so the record's size/flags/time fields are byte-for-byte unchanged.
- `fsd`'s `vfs::Stat` gains an `Option<FileMode>`. **ext2** fills it from the
  inode (`read_inode` now parses `i_uid`/`i_gid` alongside the mode it already
  read; created files stay root-owned, uid/gid `0`). **FAT32/exFAT/`/proc`**
  return `None` — they can't model an owner or mode.
- `ulib::stat_mode` decodes the triple (mirroring `stat_time`); `mode_valid`
  `0` → `None`.
- **`ls -l`** renders a full permission string (`drwxr-xr-x`, incl.
  setuid/setgid/sticky) plus numeric uid/gid columns. When the filesystem
  models mode/owner (ext2) they're real; otherwise `ls` synthesizes a
  conventional mode from the type and shows `-` for the owner (the way Linux
  presents a mode-less mount like vfat).
- `netd`'s export relays the record verbatim (buffers sized by `STAT_INFO_LEN`,
  so remote `ls -l` picked up the new columns for free).

Verified on QEMU: `run-image-ext2` shows `drwx------ 0 0 … lost+found/` (ext2's
`lost+found` is mode `0700`, root-owned) and real owners for host-created files;
`run-image` (FAT32) shows the synthesized `drwxr-xr-x`/`-rw-r--r--` with `-`
owners and the real mtime intact — no regression to the existing time field.

## Environment export: spawned commands inherit the shell's env

The shell's environment was **shell-local** — `set FOO=bar` and `$VAR`
expansion worked, but a spawned program couldn't read the variables. Now the
shell **exports its environment to every command it spawns**, an argv-shaped
second ABI:

- Three syscalls — **`ENV_STAGE` (58)**, **`GET_ENVC` (59)**, **`GET_ENV`
  (60)** — mirroring `ARGS_STAGE`/`GET_ARGC`/`GET_ARG`. The env blob uses the
  *same* `[count][len][…]` encoding as argv, where each entry is a
  `NAME=VALUE` string, so the kernel and child share the decoders.
- Because `SPAWN`'s four args are already full (offset/stdout/argv-len/cwd-len),
  the env has no length arg: `ENV_STAGE` **latches** the blob (`PENDING_ENV_LEN`)
  and the next `SPAWN` consumes it, attaching it to the new task's per-task env
  store (`tasks::set_env`/`env_blob`/`clear_env`, cleared on death like argv).
- The shell serializes its `Env` (`Env::serialize`) and stages it in
  `spawn_path`, threaded through `run_found_command`/`spawn_stage`/`cmd_exec`.
- `ulib` gains `env_count`/`env_at`/`getenv`; a new **`/bin/printenv`** prints
  the inherited environment (the consumer that proves the ABI). It's a normal
  pipeline stage, so `printenv | grep PATH` works.

One gotcha worth recording: `GET_ENV`'s out-buffer is validated like every user
pointer, so its capacity must be `<=` the syscall boundary's `MAX_USER_LEN`
(512) — read **one entry at a time** into a small buffer; the whole-blob
`ENV_MAX` (2048) is the store size, not a read cap. (A first attempt passed a
2048-byte buffer and `GET_ENV` silently returned "no such entry" — caught by a
`valid_user_range` debug print.)

Verified on `make run-image`: `printenv` shows `PATH=/bin`; after
`set FOO=bar; set GREETING=hello`, `printenv` shows all three; `printenv | grep
FOO` filters to `FOO=bar`. No faults.

## `/bin/sort` — the filter that can't stream

The one standard filter that had been deferred, because it breaks the shape
all the others share: it must read *every* line before it can emit one, so
it can't work from a fixed line buffer. `sort` reads all of stdin into this
program's 256KB heap (input bytes in the front), builds an in-place line
index (start+len per line) reinterpreted from the heap's 4-aligned tail, and
**heapsorts the index** (O(n log n), iterative, no scratch array — so its
*working* memory stays O(1) beyond the input it necessarily holds).

Flags (combinable, e.g. `-rn`): `-r` reverse, `-n` numeric (leading integer,
ties broken lexicographically), `-u` unique (drop lines equal to the previous
emitted one), `-f` fold case. Default is byte-lexicographic ascending. There's
**no per-line length limit** (unlike the streaming filters), and the "buffer
everything" constraint is handled with a **documented size cap**: an input
larger than the heap is truncated, sorted, and emitted, with a one-line
warning to the console (never into the sorted output).

Verified on `make run-image`: `cat f | sort` / `-r` / `-u` and `sort` vs
`sort -n` on numbers (`100 30 9` lexical → `9 30 100` numeric) all correct;
no faults. A new `/bin/SORT` crate + `man sort`.

## Shell: a builtin may appear anywhere in a pipeline

Only a pipeline's *first* stage could be a builtin (a later stage had to be a
`/bin` program that reads stdin), so `cat f | ps`, `ls | ps | grep x`, and the
like were refused. Now a **single** builtin may sit at **any** position.

The enabling observation: a builtin runs *in the shell*, not as a task, and no
builtin reads stdin — so a builtin can only ever be a pipeline's **source**,
never a stream transformer. A non-first builtin therefore means "run everything
upstream for its side effects, discard its output, and let the builtin be the
source of whatever follows." `cmd_pipeline` now classifies the stages, and when
the (single) builtin is at position `k > 0` it runs `stages[..k]` as a program
pipeline whose output is **drained** (a new no-size-limit discard path,
`drain_program_output`), then runs `stages[k..]` — the builtin as head, feeding
the program stages after it — through the same `run_head_pipeline` core the
first-stage-builtin case already used. A lone terminating builtin (`cat f | ps`)
is just run to the console (or the redirect capture, so `cat f | ps > out`
works). Two or more builtins are refused with a clear message — only one thing
in a pipeline can be the source.

The pipeline core was refactored to a `run_head_pipeline(stages, …, sink)` with
a `PipeSink` of `Console | Redirect(path,append) | Drain`, unifying the console,
`> file`, and drain destinations (the redirect path from the previous entry is
now one of the three sinks).

Verified on `make run-image`: `cat tf.txt | ps` (builtin last) prints the task
table; `ls | ps | grep runnable` (builtin middle) filters it; `ps | grep x`
(builtin first) still works; `cat tf.txt | ps > psout.txt` captures the table to
a file; `env | ps` reports "only one builtin per pipeline"; plain pipelines are
unchanged. No faults.

## Filters: `grep` flags, and a cooperative `YIELD` for prompt early-exit

Two small filter follow-ups from the open-gaps list.

**`grep` gained `-i`/`-v`/`-n`.** It was substring-only *and* case-sensitive;
now `-i` folds case (ASCII), `-v` inverts (print non-matching lines), and `-n`
prefixes each printed line with its 1-based input line number. Flags may be
separate (`-i -v`) or combined (`-in`), before the pattern. Matching is still a
plain substring — real regex is a separate, larger arc. (Verified on
`make run-image`: `grep -i cat` matched `CAT`, `grep -v P` printed exactly the
`P`-free rows, `grep -in pw` numbered the case-folded `PWD` match.)

**`head` no longer leans on the producer's send-timeout when it exits early.**
When `head N` has its N lines it exits; the upstream producer discovers this on
its next send. Two things make that prompt now:

- A send to the exited (zombie) consumer already fails *non-transiently*
  (`TASK_ERR_NO_SUCH_TASK`), so `pipe_out` returns at once — it never waits out
  its retry deadline. (This was already true; the old comment overstated it.)
- The remaining stall was the *busy-spin* while the consumer is still draining:
  a producer that fills the consumer's mailbox got `MSG_ERR_FULL` and re-sent in
  a tight loop until the next tick let the consumer run — up to a full second at
  a 1-second hardware tick, burning a CPU that could have been running the
  consumer. Fixed with a new **`YIELD` syscall** (57): on `MSG_ERR_FULL`,
  `pipe_out` yields instead of spinning, and the kernel switches to another
  runnable task — *preferring real work over the idle task* — so the consumer
  runs, drains (or exits, at which point the next send fails fast). `YIELD`
  saves the caller as still-runnable and switches like a block that doesn't
  block; `end_of_stream` yields the same way. Benefits every producer/consumer
  pair, not just `head`.

Verified on `make run-image`: `tree / | head 3` (a high-volume producer feeding
an early-exiting consumer) completes promptly with no hang and no fault; plain
pipelines are unchanged.

## Shell: `a | b > file` — pipelines compose with redirection

A pipeline and an output redirect can now be used together:
`ls /bin | grep C > matches.txt`, `ps | grep runnable >> log.txt`. Before,
this was refused (`can't combine | with output redirection`) because the
last pipeline stage wrote straight to the console, with nothing capturing
its output.

The fix reorders `run_line`: it **parses the trailing `> file`/`>> file`
redirect first**, leaving any `|` in the command part, then runs the
pipeline. When a redirect is present, the last stage's stdout is pointed at
the **shell itself** (`self_task()`) instead of `CON_TASK`, so the shell
captures its output with the same `capture_program_output` →
`finish_redirect` path a single `cmd > file` already uses (into the 256KB
heap capture, then written to the file — create/replace for `>`, append for
`>>`). Everything else about the pipeline is unchanged: stages still stream
directly to one another, a builtin first stage is still captured-and-streamed,
and the last stage just gets a different destination. No `FG` in the
redirected case (the output goes to a file, so the last stage doesn't own the
keyboard); on a capture error the producers are killed and reaped so nothing
hangs.

Verified on `make run-image`: `ls /bin | grep PW > pwout.txt` then
`>> pwout.txt` produced a two-line file (read back both by the guest and by
macOS mounting the image); `env | grep PATH > envout.txt` (a builtin-head
pipeline) captured `PATH=/bin`; plain pipelines still print to the console.
No faults.

## GPT: validate the CRC32s, fall back to the backup

`fsd`'s `partition::discover` used to *trust* a GPT: it keyed off the "EFI
PART" signature and read the partition-entry array without checking either
CRC32 the format carries. Now it **validates**, following the UEFI spec's
GPT rules, and recovers from a damaged primary:

- **Header CRC32** — over `HeaderSize` bytes with the 4-byte CRC field
  taken as zero — and **partition-entry-array CRC32** — over
  `NumberOfPartitionEntries * SizeOfPartitionEntry` bytes — are both
  recomputed and checked against the header's stored values. A table-free
  bitwise CRC-32 (reflected `0xEDB88320`, the same one `zlib.crc32`/GPT
  use) does it, folded incrementally so the array is CRC'd sector-by-sector
  with no large buffer. Bounded reads (array capped at 64 KiB) keep a
  corrupt header from running the scan away.
- **Backup fallback** — if the *primary* header or array fails validation,
  discovery reads the **backup** GPT at the last LBA (its own header +
  array) and uses that. Only if both copies fail does it report no
  partitions, rather than trusting a corrupt table.
- **Protective-MBR detection** — a GPT disk is now recognized by the
  "EFI PART" signature *or* a `0xEE` protective-MBR entry, so a disk whose
  primary header signature is itself corrupted is still recognized and
  recovered from the backup.

The clean path is unchanged: a valid primary validates and mounts, never
touching the backup (verified booting `make run-image-gpt` under QEMU — the
image `scripts/mkgpt.py` builds still mounts).

**Testing note worth keeping:** this *can't* be tested through a normal UEFI
boot — EDK2/OVMF validates the same CRCs and **auto-repairs a corrupt
primary from the backup on boot**, so by the time `fsd` reads the disk the
primary is healed (confirmed: a bit flipped in the primary header was back
to its original value on disk after one boot); and a disk with *both* copies
corrupt is rejected by the firmware (`CheckCrc32: Crc check failed` → EFI
shell), so the kernel never runs. So `fsd`'s own logic was validated with a
**host harness that runs the real `partition.rs` against a mock disk**: clean
→ mounts on primary; corrupt-primary-header and corrupt-primary-array → both
fall back to the backup; corrupt-both → zero partitions; plain-MBR → still
one partition (no regression). The CRC implementation was separately
cross-checked to produce byte-identical values to `zlib.crc32` and to the
CRCs `mkgpt.py` stored, for both the primary and backup headers.

## FAT32: long-filename (LFN) *write*

The guest can now **create** files and directories with long names, not
just read them. Before, `fsd`'s FAT32 arm only wrote 8.3 short entries
(`make_short_name`), so any name too long, with extra dots, spaces, or a
non-8.3 character was rejected with "invalid name"; the LFN *read* path
(reconstructing a long name from the entries a real formatter wrote) had
no write counterpart.

**What was added, all in `fat32.rs`:**

- **`insert_named_entry`** is the single funnel for a *named* create
  (`mkdir`/`touch`/`write_file`/`mv` all route through it). A name that
  fits 8.3 still becomes one plain short entry — **byte-for-byte the old
  behavior, uppercased, no LFN** — so nothing about existing short-name
  files changed. A name that doesn't fit gets the LFN treatment.
- **`generate_short_alias`** builds the `NAME~N` basis name every long
  name needs: a sanitized ≤8-char uppercase base + extension, with a `~1`,
  `~2`, … numeric tail incremented until the 11-byte short name is unique
  in that directory (`short_alias_exists` compares the raw 8.3 field, since
  two different long names can share an alias base). The base is trimmed so
  even `~999999` fits in 8 characters.
- **`build_name_entries`/`put_lfn_chars`** lay out the on-disk run — the
  LFN entries (highest sequence first, `0x40` on the last), each stamped
  with the alias's `lfn_checksum` and 13 UTF-16LE characters at the same
  field offsets the read path uses, then the short entry last.
- **`write_entry_run`/`place_entries`** find a *physically contiguous* run
  of that many free slots (spanning sectors/clusters via the chain,
  reusing `0xE5` slots and the `0x00` tail), extending the directory by a
  zeroed cluster if none exists, and write each affected sector once.
- **`free_entry_with_lfn`** frees a deleted entry's LFN run alongside its
  short entry, so `rm`/`rmdir`/`mv` no longer strand orphaned LFN entries
  (an LFN entry's first byte is a sequence number, not `0xE5`, so the old
  free-slot scan would never reclaim it — and `fsck` flags them). It
  matches the target by exact on-disk location, so a freshly inserted `mv`
  destination in the same directory is never mistaken for it, and frees the
  preceding run only if its checksum matches (the same orphan guard the
  read path uses).

**Validation** (the project's foreign-observer discipline): driven from
the guest shell over `make run-image` — created `longfilename1.txt` /
`longfilename2.txt` (whose aliases collide → `LONGFI~1.TXT` /
`LONGFI~2.TXT`), a long-named directory with a nested long-named file,
then exercised `rm` and `mv` of long-named entries. The **guest** read
every long name back correctly; **macOS's own FAT driver** then mounted the
guest-written image and listed all long names and file contents; and
**`fsck_msdos`** passed its directory-checking phase with no orphaned-LFN,
checksum, or duplicate-short-name errors. (Its lone FSInfo free-count
warning is pre-existing — `fsd` doesn't maintain the FSInfo hint on any
write — and advisory.) No kernel faults or guard-page overflows.

**Still open:** case-preservation for lowercase-but-8.3 names (e.g.
`File.txt` still stores/reads as `FILE.TXT`) — deliberately left as the
old behavior, since the gap this closes was specifically `>8.3` names.

## Shell: filename wildcards and tab completion

Two interactive shell improvements.

**Wildcards (globbing).** `*` and `?` in a command line now expand against the
filesystem before the command runs: `echo *.txt`, `cat /bin/L*`, `ls sub/*.log`.
`*` matches any run, `?` any single character, case-insensitively (FAT is);
dotfiles are matched only when the pattern starts with `.` (so `*` skips
`.`/`..`). A token that matches nothing is kept literal (bash-style), and
pipeline/redirect tokens have no wildcards so they pass through. Expansion
happens in `run_line` after `$VAR` expansion (skipped entirely when the line has
no wildcard). Each matching token can expand to several filenames, so it needs
commands that take several arguments — **`ls` was taught to** (below), and `echo`
already did.

**`ls` now takes any number of operands, and file operands too.** It used to
`readdir` its single argument, so a glob-expanded `ls *.txt` (which passes
*files*, not a directory) failed with "not a directory". Now each operand is
`stat`ed: file operands are listed together as a group, directory operands have
their contents listed with a `name:` header when there's more than one operand.
So `ls *.txt`, `ls -l *.log`, `ls file`, and `ls dir1 dir2` all work.

**Tab completion.** Pressing Tab completes the last word of the input as a
filename. A single match replaces the typed prefix with the full name (in the
filesystem's case) plus `/` for a directory or a space for a file; several
matches extend to their longest common prefix, and if that adds nothing, list
them and redraw the line. It handles a directory prefix (`cat sub/pre<Tab>`).

**A PIE trap worth recording:** both features were rewritten to work in **bytes**
after a link failure — slicing a `&str` by a runtime index emits `core`'s
*formatted* char-boundary panic path, which pulls in the `core::fmt` code the
`-pie` link can't resolve (`R_AARCH64_ABS64`). Byte slices use a lighter,
already-linked panic path; `from_utf8` converts back only where a `&str` is
needed. (See `manpages`/`selftest` lore on the same relocation limit.)

**Verified** in QEMU: `echo *` / `*.txt` / `/bin/L*` / `?anana.txt` expanded
correctly and `*.md` stayed literal; `cat ba<Tab>` completed to `BANANA.TXT` and
`echo ap<Tab>` listed `APPLE.TXT APRICOT.TXT` and extended to `AP`.

This shell-and-binaries branch as a whole — the keyboard-ownership arc, the
externalization scoping, and the two old traps that resurfaced (this PIE wall
and the pager's piped-read `MSG_MAX` bug) — is retrospected in
[`interactive-shell-postmortem.md`](postmortems/interactive-shell-postmortem.md).

## `man` - manual pages

A `man <command>` that prints a full manual page, complementing the one-line
`-?` usage. Pages are **plain-text files** under `/man/` on disk (e.g.
`/man/ls`), read and printed by `/bin/man` (`\n`→`\r\n` for the console; pipe a
long page to `more`). The source pages live in `manpages/` and the build stages
them to `/man` on the ESP. Nearly 60 pages cover the `/bin` commands, the
filters, the net commands, and the builtins, each with the traditional
`NAME`/`SYNOPSIS`/`DESCRIPTION`/`OPTIONS`/`EXAMPLES`/`SEE ALSO` sections.

**No styling:** the framebuffer console (`cond`) understands only a couple of
ANSI sequences (clear/home) and silently drops the rest, so bold and colour
would render as nothing — the pages are plain text with UPPERCASE section
headers instead. **Verified** in QEMU: `man ls` (full page), `man partition`
(a >8-char name, read via FAT long-filename support), `man nope` (a clean "no
manual entry"), and `man` (usage).

## `-?` usage help on every command that takes arguments

A uniform convention: append `-?` to any command that takes arguments — builtin
or `/bin` — and it prints a one-line usage instead of running. `ls -?`, `grep -?`,
`mount -?`, `kill -?`, and so on.

For `/bin` programs it's `ulib::usage_if_requested(b"usage: ...")` as the first
line of `_start` (a new ulib helper that scans argv for `-?` and, if found,
prints the usage and exits) — added to every arg-taking program (`ls`, `cat`,
`mkdir`/`rmdir`/`touch`/`rm`, `cp`/`mv`, `writeat`, `tree`, `write`, `more`,
`grep`/`head`/`tail`, `ping`/`resolve`/`fetch`/`dial`/`serve`, `send`/`recv`).
For builtins it's a `builtin_usage(cmd)` table consulted in the shell's dispatch
before the command runs, covering the ones with arguments (`cd`, `bind`, `mount`,
`erase`/`partition`/`format`, `exec`, `cpu`, `kill`/`fg`/`wait`, `set`/`unset`);
option-less builtins (`help`/`exit`/`ps`/`unmount`/`shutdown`/`halt`) just run.
The argument-less filters (`wc`/`nl`/`rev`/`uniq`/`upper`) and `echo`/`args`
(which print their arguments) are deliberately left alone. **Verified** in QEMU
across both kinds, including `-?` mixed with other flags (`ls -l -?`).

## A minimal shell: `more`/`less`, `send`, `recv`, `selftest` move to `/bin`

Following the keyboard arc, the shell shed the commands that didn't need to be
built in, leaving a deliberately minimal builtin set: shell state (`cd`/`bind`/
`env`/`set`/`unset`), job control (`exec`/`ps`/`kill`/`fg`/`wait`), the
disk-management and power commands that must run with nothing mounted
(`erase`/`partition`/`format`/`shutdown`/`halt`), the mount commands, `cpu`, and
`help`/`exit`. Everything else is a `/bin` program.

- **`more`/`less` → `/bin`** — the flagship, and the payoff of the keyboard arc.
  A pager reads the keyboard while it runs, which a spawned program couldn't do
  before; now it can. `/bin/more` pages a file argument or stdin (a pipe), so
  both `more <file>` and `<cmd> | more` work. Making the pipe case work needed
  one more generalization: the shell now hands a **pipeline's last stage** the
  keyboard (`cmd_pipeline`), so an interactive consumer gets keystrokes — the
  same rule a single foreground command already gets. `less` is the same binary
  under a second name.
- **`send`/`recv` → `/bin`** — the IPC test pair; they only call a syscall.
- **`selftest` → `/bin`** — the relocating-loader regression check. Moving it out
  makes it test a *spawned* PIE binary (what actually matters), and it confirmed
  `core::fmt`/`write!` links and runs in a `/bin` program (zero relocations).

Two bugs found and fixed while moving `more`: a piped `more` read its stdin with
the full 256 KB heap slice as the buffer, but `MSG_RECV` rejects a length over
`MSG_MAX_LEN` (768) — fixed by reading one bounded chunk at a time into the heap;
and the pipeline-last-stage `FG` was needed or the piped pager never got the
keyboard. Added `ulib::heap()` (the program's heap area) and `ulib::read_char()`
for interactive `/bin` programs. **Verified** in QEMU: `more /L.TXT`, `ls -l /bin
| more` (paged, space-advanced), `send`, and `selftest` (all three checks pass).
Workspace is now 44 crates.

## Foreground programs own the keyboard — interactive `/bin` programs

The single thing that forced every interactive command (a pager, and later an
editor or a REPL) to be a shell **builtin** is gone. Keyboard input is routed to
one owner (`INPUT_OWNER`, the boot shell by default), and a spawned `/bin`
program was never made that owner — so it could never read a key. Now **the shell
hands a foreground command the keyboard at spawn** (a `FG` before the `WAIT` in
`run_found_command`), and the kernel already reverts ownership to the shell when
that command dies. So an interactive command is just an ordinary `/bin` program
that calls `read_char` — no kernel-of-the-shell required.

**Ctrl+C now terminates the foreground program** (it used to just yank the
keyboard back and leave the program running, stranded). The escape hatch
(`interrupt_key_check`) marks the foreground owner for death; `on_tick` performs
the kill at a safe point (the same teardown the `KILL` syscall uses, split on
whether the victim is the interrupted task) and the shell's `WAIT` wakes with
`TASK_KILLED_STATUS`. It catches Ctrl+C both from a program *blocked reading* (via
the wake-check keyboard poll) and from a *running compute loop* (a once-per-tick
poll of the foreground owner) — so a runaway program is still interruptible. It's
**terminate, not a signal**: nothing is delivered to the program to catch (an
editor can't yet offer "save first"); real signals, or a raw-input mode that
delivers Ctrl+C as a byte, are a later refinement.

Also new: **`ulib::read_char`** (the blocking key read) and **`/bin/READKEY`**, a
small keyboard-echo diagnostic that's the living proof of the arc — it reads keys
and prints each one, `q` quits, Ctrl+C aborts. The known caveat: a *running*
(not blocked-reading) foreground program can lose type-ahead to the once-per-tick
Ctrl+C poll — rare, since a program waiting for input is blocked, not running.

**Verified** in QEMU: `readkey` received `a`/`Z`/`5` (a `/bin` program reading the
keyboard — the whole point), `q` returned to the shell, and Ctrl+C terminated it
(`task 5 terminated`) and dropped back to the prompt. Normal commands, pipelines,
and the `more` builtin all still work. This unblocks the editor/BASIC direction:
those are now just `/bin` programs.

The design behind this — *interactivity is keyboard ownership, not a shell
property* — and the protected-server guard bug an ultrareview later caught in
`FG` are written up in
[`interactive-shell-postmortem.md`](postmortems/interactive-shell-postmortem.md).

## `pwd` and `write` move out to `/bin`

Two more former builtins became real `/bin` programs, continuing the
externalization arc. `pwd` reads the cwd the shell delivers at spawn (`GET_CWD`)
and prints it; `write <file> [words...]` joins the words and writes them via
`ulib`'s bulk path. Both are **behaviour-identical** to the builtins they
replace — notably `write`, whose old builtin already word-split and rejoined with
single spaces (the "raw command line" rationale in the docs wasn't what the code
did), so nothing changed but where it lives.

These moved because they need *nothing* from the shell that a spawned program
lacks: the cwd is delivered at spawn, and file writes go through the same server
every other `/bin` file command uses. The ones that **stayed** builtin each fail
that test — `cd`/`bind` mutate the shell's *own* per-task cwd/namespace (a spawned
program would change only its own), `more`/`less` need the keyboard only the shell
owns, and `erase`/`partition`/`format` must run when nothing is mounted (exactly
when `/bin` can't be read). The workspace is now 39 crates.

**Verified** in QEMU: `pwd` at `/` printed `/`, `cd /d` then `pwd` printed `/d`
(the program correctly sees the shell's cwd), and `write hi.txt hello …` then
`cat hi.txt` round-tripped the content.

## `help` lists builtins only

`help` had drifted into listing a mix of shell builtins and `/bin` programs
(`echo`/`ls`/`cat`/`grep`/… were all shown as if builtin, a leftover from before
they were externalized). It now lists only the actual builtins — the commands
that run *inside* the shell — and points at `ls /bin` for the externalized
programs (a live list that changes as programs are added, so `help` shouldn't
try to enumerate it). No behavior change, just an honest command list.

## `more` - a pager (`less` is an alias)

A pager to read output a screen at a time: `more <file>` or `<command> | more`,
with **space** for the next screen, **Enter** for one more line, and **q** to
quit. `less` is an alias for the same forward-only pager.

It's a **builtin**, and that's forced by the design rather than chosen: a pager
must read the keyboard *while it runs*, but this kernel routes keyboard input to
exactly one owner (`INPUT_OWNER`, the boot shell at task 0), and a spawned `/bin`
program never becomes that owner. So a pager can only run inside the shell, which
already owns the keyboard. Content is captured into the shell's 256 KB heap
buffer — from a file (read in `FS_DATA_MAX` windows) or from a piped command
(`<command> | more` intercepts the trailing `| more`, dispatches the producer
with a capturing sink, then pages the buffer) — so output larger than the buffer
is refused rather than paged, and `| more` currently takes a single command, not
a multi-stage pipeline. The `--More--` prompt is erased with a `\r`-and-spaces
trick the console (`cond`) already handles.

**Verified** in QEMU (piped stdin driving the pager): `ls -l /bin | more` showed
23 lines then `--More--`, **space** revealed the rest, control returned to the
shell; `q` quit early mid-listing; `more /LIST.TXT` paged a file; and a short
`ls | more` printed one screen with no prompt.

## `ls`: columns, sort by name, and `ls -l` (size + date/time)

`ls` used to dump entries one-per-line in raw on-disk order. Now it's a real
listing: **sorted by name** (case-insensitive), **multi-column** by default (like
a terminal `ls`, directories suffixed `/`), with dotfiles (and `.`/`..`) hidden
unless **`-a`**. And **`ls -l`** is the long form — one entry per line with its
type, size, and modified `YYYY-MM-DD HH:MM`. Flags combine (`-la`).

The long form needed metadata the filesystem protocol didn't expose, so this adds
a **`stat`** verb (`NP_STAT`) — the reusable per-file primitive the gap-analysis
flagged as the keystone. Given a path, `fsd` returns a fixed 20-byte record:
size, a directory flag, and a **broken-down calendar** modified time (not an
epoch — so no filesystem's differing epoch leaks into the ABI, and the client
formats it with no date math). A `time_valid` byte says whether the time is
meaningful: **FAT32** now decodes its "write" date/time from the directory entry
(the primary/dev target), while exFAT/ext2/`/proc` return size and type with the
time unset (a follow-up). `ls -l` reads the directory (unchanged `readdir`) then
stats each entry (`ulib::fs_stat` + `stat_*` accessors), so no existing readdir
client was touched.

**Verified** in QEMU on the FAT32 disk: `ls /bin` printed sorted columns
(`ARGS  CAT  CLEAR …` down the columns, `/`-suffixed dirs), `ls -l /bin` showed
real sizes and `2026-08-27 08:54` timestamps, `-a` revealed `./`/`../`, and bare
`ls` at `/` listed `BIN/  CLUSTER.KEY  EFI/`.

## `shutdown` and `halt` - machine power control

Two new shell builtins to stop the machine: `shutdown` (alias `poweroff`) powers
it off; `halt` stops the CPU without cutting power.

Powering off is a privileged platform operation, so it goes through a new
**`POWER` syscall** (56) that runs at EL1: `POWER_OFF` issues **PSCI `SYSTEM_OFF`**
(the ARM firmware power-off call), and `POWER_HALT` masks interrupts and parks the
core in `wfi` forever. The one real subtlety is the PSCI **conduit** — whether the
firmware call is `hvc` or `smc` — which the new `power.rs` reads from **ACPI's
FADT** (`ARM_BOOT_ARCH` flags) at boot, in the same before-`exit_boot_services`
window as the MADT parse. If PSCI is absent or refuses, power-off falls back to a
halt so the machine at least stops.

They're **builtins, not `/bin` programs**, deliberately: you must be able to power
off even with no disk mounted (exactly when `/bin` can't be read), the same
reasoning as `erase`/`partition`/`format`. Not capability-gated — a single-user
machine lets its shell turn itself off.

**Verified** in QEMU: `shutdown` printed `powering off` and the VM **exited on its
own** (PSCI `SYSTEM_OFF` via the `hvc` conduit QEMU's ACPI advertises — no
fallback); `halt` printed `system halted` and a following `echo` produced nothing
(the machine really stopped — not even the timer tick resumes it).

## `tree` - a recursive directory listing in `/bin`

A new `/bin/TREE`: lists a directory recursively as an indented tree, then a
`N directories, M files` summary — the classic Unix `tree`. A standalone
`programs/fileutils/` crate over `ulib`, resolving its path against the
shell-delivered cwd like `ls`, and talking to fsd via `fs_list_dir`.

Two constraints shaped it. The framebuffer console renders **ASCII 0x20–0x7E
only**, so the branches are the ASCII forms (`|-- `, `` `-- ``, `|   `) rather
than the Unicode box-drawing glyphs. And a spawned `/bin` program gets a
**~32 KB stack**, so the recursion is **depth-capped at 16** (each frame holds a
512-byte listing plus the child's path and prefix, which the recursion borrows —
a deeper subtree just isn't descended). It skips the `.`/`..` entries FAT returns
(descending `..` would loop forever), and links with **zero relocations** (the
PIE requirement). The workspace is now 37 crates.

**Verified** in QEMU against a built nested tree:

```
/t
|-- SUB
|   `-- DEEP.TXT
|-- A.TXT
`-- B.TXT

1 directory, 3 files
```

plus `tree /efi` (the boot layout, correct `|   ` continuations and `2
directories, 10 files`) and `tree /nonexistent` (a clean `no such file or
directory`).

Entries are **sorted alphabetically** (case-insensitive, directories and files
interleaved) rather than shown in raw on-disk order: each directory's entries
are collected as offset+length records into the listing buffer (no name bytes
moved, no heap) and insertion-sorted before emitting — up to 64 entries per
directory (the sort array is live across the recursion, so it's a stack bound).
Verified with a deliberately out-of-order directory (`zebra`/`apple`/`mango`/…)
coming out `APPLE BERRY MANGO ZEBRA`, and `tree /` rendering the whole disk
sorted (`/bin` as `ARGS … WRITEAT`) with `6 directories, 44 files`.

## Fix: running a program by a relative path from `/`

A command containing a `/` was being fed through the `$PATH` search like a bare
name — each PATH directory prepended — so `bin/echo` from `/` became
`/bin/bin/echo` and failed with `unknown command: bin/echo`. It only *seemed*
to work from a subdirectory: `../bin/echo` became `/bin/../bin/echo`, which
normalizes back to `/bin/echo` by accident, regardless of the cwd.

The fix applies the standard shell rule at the top-level command dispatch (the
pipeline-stage resolver `resolve_command` already did this): a word containing a
`/` is a **pathname**, resolved against the cwd (or used as-is if absolute) and
**not** searched on `$PATH`; only a bare name searches `$PATH`. So `/bin/echo`,
`bin/echo` (from `/`), and `../bin/echo` (from a subdir) all run `/bin/echo`; a
missing pathname (`bin/nope`) still falls through to `unknown command`.
**Verified** in QEMU across all five cases.

## `ps` shows process names

`ps` printed only a slot number and state (`task 5: runnable`); now each line
carries the task's **name**. The data mostly already existed — the kernel stores
every spawned task's argv, and `argv[0]` *is* the command name — it just had no
way out: `GET_ARG` (49) only reads the *calling* task's own argv.

A new **`TASK_NAME`** syscall (54) closes that: `(task index, out ptr, out cap)`
copies task *i*'s `argv[0]` into the caller's buffer and returns its length (or 0
for a nameless slot), the exact bounds-checked copy-to-caller shape of
`GET_ARG`/`GET_CWD`, and the read-only companion to `TASK_STATE` (18) that `ps`
already probes. The one genuine gap was the **boot-loaded** tasks — the idle
task, `fsd`/`cond`/`netd`, and the init program are loaded, not `SPAWN`ed, so
their argv was empty. `tasks::set_name` synthesizes a single-argument argv blob
for them (`init` names slot 0 `shell`, 1 `idle`, and the three servers via a new
`server_name` helper); `supervisor::restart` re-applies the server name after a
crash (the teardown clears argv), so a restarted server doesn't go nameless.

Result:

```
task 0: runnable  shell
task 2: blocked (waiting)  fsd
task 3: blocked (waiting)  cond
task 4: blocked (waiting)  netd
task 5: blocked (waiting)  /bin/PONG
```

A spawned task shows the `argv[0]` it was launched with (a `/bin`-relative path
for `exec`); unused slots and reaped-pending zombies (whose argv was cleared on
exit) show no name — a zombie isn't running. **Verified** end to end in QEMU: the
boot tasks named as above, and `exec /bin/PONG` (a long-lived server) then `ps`
showed `task 5: blocked (waiting)  /bin/PONG`.

A follow-on: **`ps` now also shows a zombie's exit code.** A zombie already
carried its status (that's what `wait` collects), but `ps` only said `exited -
`wait` to collect its status`. A new **`TASK_EXIT_CODE`** syscall (55) *peeks*
that status without reaping it (unlike `wait`, which collects and frees the
slot), returning `TASK_NO_EXIT_CODE` for any non-zombie slot, so `ps` prints
`task 5: exited (code 1) - `wait` to collect`. Now you can see *why* a task is
holding its slot before deciding to `wait` on it. **Verified**: `exec /bin/CAT`
(no arg, exits 1) showed `code 1`, `exec /bin/ARGS` (exits 0) showed `code 0`,
each matching the kernel's own exit log.

## Four more `/bin` pipeline filters — `tail`, `nl`, `rev`, `uniq`

The `/bin` filter set (`upper`/`grep`/`wc`/`head`) grew four classic Unix
line filters, each a standalone `programs/textutils/` crate over `ulib` in
the exact `head`/`grep` shape (stdin = `pipe_recv`, stdout = `write_out`,
EOF out = `end_of_stream`):

- **`tail [N]`** — the last N lines (default 10), the complement of `head`.
  Unlike `head` it can't stop early (it must read to EOF to know which lines
  are last), so it keeps the newest lines in a fixed ring (`MAX_KEEP` = 64,
  a larger N capped to that) and flushes at EOF.
- **`nl`** — numbers every line, a right-aligned 6-column count + tab before
  each (the `cat -n` behavior). Streamed with a line-piece flush, so the
  number is emitted exactly once per logical line even when a long line is
  flushed in pieces.
- **`rev`** — reverses the byte order of each line, keeping the trailing
  newline at the end (in-place two-pointer swap).
- **`uniq`** — collapses runs of *adjacent* identical lines, comparing each
  completed line against the previously emitted one (Unix `uniq` semantics:
  only neighbours, so it pairs with a future `sort`; for now it de-dups
  already-adjacent repeats).

All four are bounded to a 256-byte line buffer with no heap — a longer line
is handled in pieces (`tail` truncates it), the shared fixed-buffer caveat.
Every binary links with **zero relocations** (fully position-independent, no
`R_AARCH64_ABS64` — the recurring PIE trap avoided by construction).

**Verified** end to end in QEMU (real FAT32 via `make run-image`, driven
through `-nographic` stdin against a multi-line `/TEST.TXT` fixture):
`nl` produced the numbered listing, `rev` turned `hi mom` into `mom ih`,
`uniq` collapsed 6 fruit lines to 4, `tail 2`/`head 3` gave the right ends,
and `cat TEST | uniq | wc` = `4 4 25` — confirming the whole chain. The
workspace is now 36 crates.

## `cpu` output past one message — chunked delivery to the shell

`cpu <host:port> <cmd>`'s output was capped at one IPC message (768 bytes) — the
`MSG_CALL` reply the shell got back. `cat` a file, `ls` a big dir, anything
chatty was silently truncated. Now the shell **pulls the output in chunks**, so a
command's full output (up to ~2 KB) comes back.

**The design, forced by the capability model.** netd does *not* hold `TO_SHELL`,
so it can't push a stream of messages to the shell — it can only reply via the
one-shot reply exemption. So the fix is a **pull loop**: `handle_run` collects the
run's output into a `PendingRun` buffer on `netd`'s frame (bounded by
`RUN_OUT_MAX`, which the remote's own send buffer also caps), returns the first
768-byte chunk, and the shell pulls the rest with a new `NETOP_RUN_MORE` op — an
empty reply signals end of stream. An owner check means only the task that issued
the run may pull its output; a single pending run at a time (the shell is blocked
in the run until it gets the first chunk, so there's never a nested one).

**Scope, honest:** this lifts the cap from 768 bytes to ~2 KB (the remote's
buffer), which covers realistic command output — but it's still **bounded**,
because netd collects the whole run before the shell pulls it. Truly unbounded
streaming (the remote sending as the child produces, the caller forwarding
incrementally) is a real arc, documented in `docs/roadmap/roadmap-cluster.md` as a later
refinement to build if the need arises.

**Verified** end to end: a guest ran `cpu` against a host "export" that streamed
1500 bytes back; the guest printed all 33 lines (the full 1500) — past the old
768-byte cut — via the chunked pull. Zero EL0 faults, and the ~2 KB `PendingRun`
on netd's stack did *not* trip the guard page (the recurring trap). See
[`cpu-streaming-postmortem.md`](postmortems/cpu-streaming-postmortem.md).

## Reply authentication — mutual auth on the export (auth tier 2, part 1)

v0.10.0 authenticated the export *request* (proving the client holds the cluster
key). This adds the other direction: the *reply* is now MAC'd too, so the server
proves *it* holds the key — **mutual authentication**. An active attacker who can
inject into the TCP stream can no longer feed a client forged data (wrong file
contents, a fake success); the client rejects any reply whose MAC doesn't verify.

**The mechanism** (free-riding on the symmetric key): the framed reply gains a
32-byte MAC prepended to its body —

```
reply:  [u32 len][mac:32][status:u64][result]
mac = HMAC-SHA256(cluster_key, request_nonce ‖ [status][result])
```

Binding to the **request nonce** (not a fresh reply nonce) does double duty for
free: both sides already hold that nonce, so no new field is needed, and it ties
the reply to its specific request (a captured reply can't be replayed against a
different one). `netd`'s `seal_reply` wraps every framed export reply
(`authenticate` now returns the nonce); the client (`handle_rmount`, and the
`/host` callback that rides it) verifies before trusting a byte, failing
`FS_ERR_AUTH` on a mismatch. No round trip, no state — the existing `hmac.rs`
applied to the other direction.

**Scope, honest:** this is **integrity/authenticity, not confidentiality** —
bytes still cross the wire in cleartext (a sniffer reads your files even with
perfect MACs). And it's **defense-in-depth under trusted-LAN**, not solving a
current threat: it's banked cheaply now, while the rest of the hardening (replay
protection, per-peer identity, transport encryption, and reply-auth for the
`cpu`-run output *stream*, which is not a framed reply) stays deferred behind an
explicit **"leaving a trusted network" trigger** on the roadmap.

**Verified** cross-implementation: the guest sealed each reply and the Python
foreign observer verified it (a correct-key `readdir`/`dial`/`serve` all pass, so
the guest's Rust `seal_reply` and the Python HMAC agree byte-for-byte); a tampered
reply — any flipped byte of data or MAC — is rejected. Zero EL0 faults. See the
tier-2 addendum in [`cluster-auth-postmortem.md`](postmortems/cluster-auth-postmortem.md).

## Dial-in: /net/tcp accept — serve on another machine's network

The mirror of dial-out: a machine now **accepts inbound** TCP connections on
another machine's network presence. `serve /mnt/a/net 9000 …` announces port 9000
on **machine A's** NIC; a client that connects to A:9000 is answered by a program
running on the announcing machine. A is pure **ingress** (accept + relay bytes);
the server logic and its state live where `serve` runs. This completes the
`/net/tcp` model symmetrically (dial-out = active open, dial-in = passive open).

**The file model** (extends `/net/tcp`):
- write `announce <port>` to `/net/tcp/N/ctl` — make slot N a passive listener;
- read `/net/tcp/N/listen` → the number M of a newly accepted connection (empty
  if none pending yet — non-blocking, the client polls);
- `/net/tcp/M/data` / `/net/tcp/M/status` — the accepted connection, the same
  `DialConn` machinery as any other.

**Almost all reuse.** An accepted connection *is* a `DialConn` — its buffers,
retransmit (`pump_dials`), and inbound handling (`dial_on_segment`) are unchanged;
the relay needs no new relay code. The new bits: a `Listening` state + an
`Accepting` (passive-open) state; `dial_accept` (a fresh inbound SYN to an
announced port → allocate an accepted `DialConn`, send the SYN-ACK, mark it
`pending` for the listener); and a `listen` read that scans for a `pending`
accepted conn parented to that listener. The connection handle is still
path-encoded (`/net/tcp/M/…`), so still no fids. A `/bin/serve` program is the
consumer (accept one, respond, close).

**A real bug fixed en route:** the `Closing` state only sent the FIN, never
flushed queued send-buffer data — so a response written just before `close` would
have been stranded. `pump_dials` now flushes data in *both* `Established` and
`Closing`, sending the FIN only once the send buffer is drained.

**Scope, honest:** small fan-out (a listener + up to two concurrent accepted
connections — `MAX_DIAL=3`), TCP only, stop-and-wait. And dial-in is more
speculative on consumers than dial-out (no cluster feature demands inbound-through
-another-machine yet) — it completes the model and is a real capability, not a
waiting consumer.

**Verified** cross-implementation: the guest announced port 9000 on its NIC; a
host socket connected to it (via a hostfwd) as the external client; the guest
accepted the inbound connection (passive open), and the request/response relayed
through the export were byte-exact end to end (external client received the served
reply). Zero EL0 faults. The guard-page **stack overflow returned** (`MAX_DIAL=4`
overflowed `serve`'s 32 KB stack — the network arc's recurring trap, now the
fifth time) and was fixed by capping the fan-out. See
[`dial-in-postmortem.md`](postmortems/dial-in-postmortem.md).

## Dial-out: /net/tcp connection files — use another machine's network

The last unshared cluster resource: a machine now dials TCP **out of another
machine's NIC**, exposed as Plan 9-style `/net/tcp` connection files. `dial
/mnt/a/net 93.184.216.34 80 GET / HTTP/1.0` opens the connection from **machine
A's** network — the "use another's network" half of the north star, alongside
the disk/`/proc`/`/dev/cons`/remote-exec already shared.

**The file model** (served by `netd` under `/net/tcp`, read-write):
- read `/net/tcp/clone` → a connection number `N`;
- write `connect <ip>!<port>` (or `close`) to `/net/tcp/N/ctl`;
- write/read `/net/tcp/N/data` to send/receive bytes;
- read `/net/tcp/N/status` → `Connecting`/`Established`/`Closed`.

**The design that avoids fids.** The connection handle lives in the *path* (`N`),
so each op is an ordinary path-based NP verb addressing a slot in `netd`'s
bounded `[Option<DialConn>; MAX_DIAL]` table — no protocol fids (the Phase-0
path-based-verbs design, extended). `net_op` only mutates dial state; **all the
TCP work happens in the event loop** — `pump_dials` (send the SYN while
Connecting, stream queued data, retransmit, send the FIN) and `dial_on_segment`
(complete the handshake, ACK + buffer inbound, handle the peer FIN), the same
model the server-side connections use. `connect` is asynchronous (the client
polls `status`), so `net_op` never blocks the loop. Reliability is honestly
scoped to **stop-and-wait** (one segment outstanding, no cwnd/SACK) — enough for
the small request/response transactions this targets.

**Routing is almost all reuse.** Locally (`mount -n /net`) a `/net/tcp` op
resolves to `NsTarget::NetLocal` → a direct NP verb to `NET_TASK`; through a
remote mount it resolves to `NsTarget::Remote` → the export → A's `net_op`, so
dialing out of A's NIC is just `/mnt/a/net/tcp/...`. `ulib` gained
`fs_write_inline` (an `NP_WRITE_FILE` routed through the namespace) and taught
`np_netlocal` to carry write data, since `/net` was read-only before. A
`/bin/dial` program is the consumer; `netd` grew nothing structural — a new arm
of its existing `/net` server.

**Scope, honest:** `cpu A fetch` already dials out for the run-a-program case;
`/net/tcp`'s distinct value is a *raw* connection the caller drives (no matching
program needed on A) composed as files. Deferred: inbound `listen`/`accept`
through A, UDP, and flow-control beyond a simple window.

**Verified** cross-implementation: the host drove the guest's `/net/tcp` over
the export to dial back out to a host TCP server (the foreign observer), which
saw the connection arrive from the guest's NIC and received its forwarded
request; the reply streamed back through the guest. Zero EL0 faults. A stack
overflow (the big per-conn buffers on `serve`'s guard-paged stack — the network
arc's recurring trap) was found and fixed by shrinking `MAX_DIAL`/buffers. See
[`dial-out-postmortem.md`](postmortems/dial-out-postmortem.md).

## Cluster authentication: the export-hardening phase (v0.10.0)

The distributed cluster stops trusting the whole LAN. Phases 1–4 all shipped
**trusted-LAN, no auth**: any host that could reach a machine's 9P export (TCP
564) could read/write its disk (`mount -r`) and run arbitrary `/bin` programs on
it (`cpu`). Now every export request is authenticated with a **shared cluster
secret**, and an unauthenticated peer gets nothing — fail-closed.

**The scheme — a client-nonce MAC.** A framed export request now carries an auth
header in front of the NP message: `[u32 len][magic:8][nonce:16][mac:32][NP
message]`, where `mac = HMAC-SHA256(cluster_key, nonce ‖ NP-message)`. The secret
never crosses the wire, and it folds into the existing one-request-per-connection
model with **no extra round trip** (chosen over a server-nonce challenge-response
precisely to avoid taxing every `ls`/`cat` with an added RTT). The *reply* stays
unauthenticated in this first cut (the request is the capability); replay of an
observed request is out of scope (a sniffer can replay a captured frame but can't
forge a new one) — both documented, next-tier work.

**One gate, three call sites, one symmetric key.** The inbound gate is `netd`'s
`handle_9p` (`authenticate()` — verify or reply `FS_ERR_AUTH` + FIN, covering fs
verbs *and* `NP_RUN`). The outbound signer is `handle_rmount`/`handle_run`
(`frame_signed()` — a fresh `MONOTONIC_US`+IP nonce), covering `mount -r`, `cpu`,
**and** the `/host` reverse callback. Because the key is *symmetric* (cluster
membership, not per-peer identity), the bidirectional `cpu` case — where the
remote becomes a client of the caller's export — authenticates in both directions
with zero extra code.

**Config, fail-closed.** `netd` reads the secret from `\CLUSTER.KEY` on the boot
disk at startup, via its existing `fsd` client (no new config channel). No key =
export refuses all remote clients (safe for a single-machine run). A `\NOEXEC`
flag file is the one cheap safety lever: a machine may authenticate remote
*mounts* while refusing `NP_RUN` entirely (RCE ≫ disk-sharing in blast radius).

**Crypto, hand-rolled.** `programs/servers/netd/src/hmac.rs`: SHA-256 +
HMAC-SHA256, `no_std`, no heap, no crate (the FAT32/ACPI/virtio precedent),
validated against NIST SHA-256 and RFC 4231 HMAC known-answer vectors.

**Verified.** Cross-implementation against a real guest (`make run-image-9p` +
the auth-aware `scripts/np9p_client.py`, the foreign observer): a Python-signed
request with the correct key made the guest's Rust `authenticate()` serve its
real disk; a wrong key was refused; zero EL0 faults. The `.bss` no-mutable-statics
ceiling bit again (the key threads as `&Auth` through the whole event loop); a
sentinel collision (`FS_ERR_AUTH` first placed on a used `MAX-n` slot) was caught
by `rustc`'s `unreachable_patterns`; and a magic-byte transposition shared by both
Python peers was caught only by the independent Rust guest — see
[`cluster-auth-postmortem.md`](postmortems/cluster-auth-postmortem.md).

## Cluster Phase 4b: namespace import — the full Plan 9 `cpu` model

The compute cluster completes: a remote command now runs on the remote's CPU but
reads **your** files, through your namespace imported at `/host`. `cpu
10.0.2.10:564 cat /host/BONLY.TXT` runs `cat` on machine A yet prints
`hello-from-B-imported` — a file that exists only on **B**, the caller — because
`/host` is B's namespace, mounted into the command's namespace on A. `ls /` on the
same command shows A's disk; `ls /host` shows B's. Data on B, computation on A, no
shared memory. **This is the Plan 9 `cpu` model, whole.**

**The import.** The `cpu` frame carries the caller's endpoint; before `SPAWN`,
the remote netd binds `/host → remote(caller)` on its own namespace (`NS_SET`),
which the child inherits at spawn. The child's `/host/…` accesses resolve to a 9P
round trip back to the caller (through the remote's own netd), reading the
*caller's* disk.

**Two problems the design predicted, both solved.** First, the cpu child now talks
to netd for *two* things — its stdout (`MSG_SEND`) and its `/host` fs access
(`NETOP_RMOUNT` `MSG_CALL`) — so netd **demuxes by the op field**: a fs request
always carries `NETOP_RMOUNT`, so it's never mistaken for output (which would
deadlock the child), while raw text output never collides with that small value.
Second — the real blocker — the caller's netd was servicing the run with a
*blocking* `tcp_get`, so it couldn't serve the child's `/host` callbacks arriving
at its own export (it dropped their frames): a mutual deadlock. Fixed by
**`tcp_run`**, a client connection that **pumps the event loop while it waits** —
each pass it accumulates the run's output, feeds every non-run frame to `on_frame`
(so the child's `/host` reads are served *during* the run), pumps the server
connections (so those replies go out), and acks the health-ping. The same "netd
must never block" rule that shaped 4a's capture, now on the caller.

**How it was proven.** Two VMs: a file written on B only, then from B `cpu
10.0.2.10:564 ls /` (A's root), `ls /host` (B's root, showing the B-only file),
and `cat /host/BONLY.TXT` (its contents) — the command on A reading B's disk
through the import. Zero `-d int` aborts on both nodes; the non-cpu paths (remote
mount/read) unregressed. Phase 4 (4a + 4b) is complete — the honest distributed
processing, done. See [`roadmap-cluster-phase4.md`](roadmap/roadmap-cluster-phase4.md).

## Cluster Phase 4a: remote execution — run a program on another machine

The cluster becomes a *compute* cluster, not only a storage one. `cpu <host:port>
<command>` runs `<command>` on another machine and streams its output back —
**the program executes on the remote's CPU, using the remote's resources.** The
proof it's genuinely remote: on machine B, `cpu 10.0.2.10:564 ls /` shows
`RANHERE/`, a directory that exists only on **machine A's** disk — so the `ls` ran
on A. This is the transport half of the Plan 9 `cpu` model (step 4a; importing
the caller's namespace is 4b — see
[`roadmap-cluster-phase4.md`](roadmap/roadmap-cluster-phase4.md)).

**netd is the spawner, non-blocking.** A `RUN` frame (a new `ninep_abi::NP_RUN`
verb) arrives on the export connection; netd reads the named `/bin` program off
its own disk (`read_file_chunk` + `SPAWN_STAGE`, in 512-byte chunks — the kernel's
`MAX_USER_LEN` per-syscall cap), stages argv, and `SPAWN`s it with `stdout_target
= NET_TASK`. The child runs on the remote's scheduler; **netd only relays.** Its
output arrives as ordinary messages to `NET_TASK`, which netd's event loop already
drains every wake — so the capture never blocks the supervised, health-pinged
server (unlike the shell's blocking `capture_program_output`). A message *from the
child's slot* is routed to its connection's output buffer; the child's empty
end-of-stream message `WAIT`-reaps it and releases the connection to stream the
output then FIN.

**A capability the model didn't have: a child talking back to its spawner.** The
child's output pipe (`stdout_target = NET_TASK`) needs it to *send to netd*, but
`DELEGATE` only hands out a send-cap the caller statically holds, and a `/bin`
slot holds `TO_FSD`/`TO_CON`, not `TO_NET`. Resolved minimally: `NET_TASK` now
holds `TO_NET` (a self-send bit) *solely* so it may `DELEGATE` the reply capability
to a child it spawns — which netd does right after `SPAWN`. So the remote-run
child can pipe its output back, and nothing else gains authority.

**The A side** is a `NETOP_RUN` client op + a `cpu` shell builtin: the shell hands
its netd `(endpoint, command line)`; netd frames the `NP_RUN`, does the TCP round
trip (reusing `tcp_get`), and returns the streamed output, which the shell prints.

**Scope (4a).** The command runs with the *remote's* namespace — `cpu B ls /`
lists **B's** disk — so it uses B's `/bin`, B's files. Importing the *caller's*
namespace (so the remote command reads *your* files) is **4b**. Output is bounded
to one message for now (small commands); trusted-LAN, no auth; the child is
reaped, and killable if the run is torn down.

**How it was proven.** Two VMs: `cpu 10.0.2.10:564 ls /` returns A's root
(including the A-only `RANHERE/` marker), `cpu … uptime` returns A's uptime, and a
bad command a clean error. The netd serve-loop restructure this needed (iterate
connections by index so the per-segment mailbox drain can take `&mut conns` and
route cpu output) was regression-tested against the full export matrix — remote
disk read/write, `/proc`, `/net`, `/dev/cons` all still work — with zero `-d int`
aborts on both nodes.

## Cluster: the namespace-aware export — retiring the per-server prefix hacks

A structural cleanup, not a new feature: the export gateway now serves **its own
composed namespace** through the *same* resolver a local client uses, replacing
the three per-server path-prefix special-cases (`/proc`, `/dev/cons`, `/net`) that
Phase 3 accumulated. This is the Plan 9 model stated properly — *a server exports
a namespace* — and it was the deferred step the third consumer finally justified.

**One resolver, three call sites.** The namespace-resolution logic (longest
component-aligned prefix wins; sentinels route to remote / console / net; the rest
to an fsd tree) moved into **`ninep-abi` as the single `resolve_ns`**, returning a
task-neutral `NsTarget` (so the crate needs no `syscall-abi` dependency). `ulib`
and the shell deleted their copies and now delegate to it (mapping `NsTarget` to
their concrete server/tree/endpoint), and — the point — **`netd`'s export uses it
too**, resolving each incoming request path against a small `EXPORT_NS` binding
blob (`/proc`→proc tree, `/dev/cons`→console, `/net`→netd's net-fs; everything
else the boot disk). `route_export` and its three hand-written prefix checks are
gone. A fourth exported resource is now a fourth *binding*, not a code branch.

**No behavior change — that's the point.** Every path resolves exactly as before;
the win is that client and export share one implementation instead of three that
had to be kept in agreement. Verified against the full matrix on QEMU and two VMs:
local disk / `/proc` / `/dev/cons` / `/net` all read/write as before, and remotely
`ls /mnt/a`, `cat` a file, `mkdir`+`write`+read-back (disk r/w), `cat
/mnt/a/proc/2/state`, `cat /mnt/a/net/ip`/`mac`, and `write /mnt/a/dev/cons` all
work through the shared resolver. Zero `-d int` aborts. (One incidental
observation, unrelated to the refactor: a remote read can still flake under heavy
back-to-back connection churn — the one-connection-per-op design's known
chattiness, which client-side caching is the eventual answer to; it reproduces on
neither light load nor the pre-refactor code.)

## Cluster Phase 3 (step 3): `/net` — a machine's network identity as files (Phase 3 done)

The third and last Phase 3 file server, and the first served by **`netd` itself**:
`/net`, a synthetic read-only view of the machine's network identity —
`/net/ip` (dotted-quad IPv4), `/net/mac` (colon-hex MAC). Locally `mount -n /net;
cat /net/ip`; remotely, **`cat /mnt/a/net/ip` reads machine A's address**. With it,
**Phase 3 is complete** — three resources (`/proc`, `/dev/cons`, `/net`), each a
file server, each remotely readable.

**Served by netd, both directions.** `/proc` lives in fsd and `/dev/cons` routes
to cond; `/net` is netd's *own* synthetic filesystem (netd owns the NIC, so it
knows the IP/MAC — `our_ip()` and `NET_MAC`). A shared `net_op` serves the read
verbs (readdir → `ip`/`mac`; read `/ip`/`/mac` with offset/want windowing) and is
driven from two places: the **export gateway** (`route_export` recognizes `/net`,
so a remote read is served straight from netd), and — new — netd's **local client
handler**, which now answers NP read verbs addressed to `NET_TASK` (a local
client's `/net` read is a direct NP call, not the `NETOP_RMOUNT` remote wrap).

**The local-vs-remote discriminator.** A `/net` binding and a remote mount both
resolve to `server = NET_TASK`, so they're told apart by the **endpoint**: `/net`
(local netd-fs) carries a zero endpoint, a remote mount a real one. `resolve_ns`
sets it, `is_local_net` checks it, and the fs helpers route a local `/net` read to
a new `np_netlocal` (a direct NP call to `NET_TASK`) instead of `np_remote`;
writes to `/net` are refused (read-only). Threaded through both `ulib` and the
shell. The shell's `mount -n /net` binds it (`NS_NET_TREE` sentinel).

**How it was proven.** Locally: `mount -n /net; ls /net` → `ip`/`mac`, `cat
/net/ip` → `10.0.2.15`, `cat /net/mac` → the MAC, `write /net/ip x` refused. Two
VMs: from B, `ls /mnt/a/net` → `ip`/`mac`, `cat /mnt/a/net/ip` → `10.0.2.10` (A's
MAC-derived address), `cat /mnt/a/net/mac` → `52:54:00:12:34:0a` — B reading A's
network identity over 9P/TCP. Zero `-d int` aborts on both nodes.

**Phase 3 complete → cut v0.8.0.** Scope, honestly: `/net` is the network-identity
slice (Plan 9's full `/net/tcp` connection files — using another machine's NIC to
*dial* — is a later, larger surface). And there are now **three** non-disk prefix
special-cases in the export, which is the real signal that the deferred
namespace-aware export (resolve incoming paths through a composed per-export
namespace, retiring the prefix hacks) has earned its place next. See
[`roadmap-cluster-phase3.md`](roadmap/roadmap-cluster-phase3.md).

## Cluster Phase 3 (step 2): `/dev/cons` — write another machine's screen

The second Phase 3 file server, and the first that routes to a **non-fsd**
server: `/dev/cons`, the console as a writable file. Locally `echo hi >
/dev/cons` renders on the screen; across the network, **`write /mnt/a/dev/cons
…` prints on machine A's console** — remote console, the Plan 9 way.

**The routing insight.** `/proc` (step 1) lived *inside* fsd, so it reused the
disk path whole. The console is a different server (`cond`, `CON_TASK`), so
`/dev/cons` needed the namespace and the export to target it — the first time
either routed anywhere but fsd. It's done with a **console sentinel**
(`NS_CON_TREE`), mirroring the remote sentinel: locally the shell's `mount -c
/dev/cons` binds the path to it and `resolve_ns` returns `server = CON_TASK`, so
the fs write helpers (shell + `ulib`) emit the bytes with `con_write` (an
`NP_WRITE_FILE` to the console) instead of an fsd call; reads are refused (the
console is write-only). Remotely, `netd`'s export `route_export` recognizes
`/dev/cons` and `handle_9p` emits the write's inline bytes to `CON_TASK` (`netd`
already messages the console for its own logging) — so a wire write from another
machine lands on this one's screen with no client-side setup.

**Scope, honestly.** `/dev/cons` is the writable console file; `ls /dev` (a `/dev`
directory listing) isn't served, and the console isn't readable. Like `/proc`'s
prefix routing, the console sentinel is an explicit special-case, not yet a
fully namespace-aware export — but it's the *second* consumer, which is what a
future generalization would be built for.

**How it was proven.** Locally: `mount -c /dev/cons`, then `write /dev/cons
CONSOLE-WRITE-OK` and `echo redirect-to-cons > /dev/cons` both render on the
console, and `cat /dev/cons` returns an error (write-only). Between two VMs: from
B, `mount -r 10.0.2.10:564 /mnt/a` then `write /mnt/a/dev/cons
>>>HELLO-ON-A-FROM-B<<<` — and **machine A's console prints
`>>>HELLO-ON-A-FROM-B<<<`**, B writing A's screen over 9P/TCP. Zero `-d int`
aborts on both nodes. See [`roadmap-cluster-phase3.md`](roadmap/roadmap-cluster-phase3.md).

## Cluster Phase 3 (step 1): `/proc` — a machine's process table as (remote) files

"Everything is a file" reaches across the network. `/proc` — a synthetic,
read-only view of the kernel's task table — is now a file tree, both locally and,
over the Phase-2 transport, **from another machine**: `ls /mnt/a/proc` on machine
B lists **machine A's** live tasks, and `cat /mnt/a/proc/2/state` reads A's
filesystem-server state. The Plan 9 idea — a resource is a file, a *remote*
resource is a *remote* file — made concrete.

**A synthetic `Filesystem` arm.** `fsd`'s `Filesystem` enum gains a fourth arm,
`Proc` (a new `proc.rs`) — the first **non-disk** arm, which proves the enum is a
real VFS and not just a format multiplexer. It holds no storage: every listing
and file is generated on demand from the ungated `TASK_STATE` syscall. Layout:
`/` → one dir per scheduler slot (`0/`…`9/`), `/<n>/state` →
`runnable`/`blocked`/`zombie`/`unused`. Read-only (every mutate method returns
`ReadOnly`). It is auto-mounted at boot into a **reserved mount-table index**
(`NS_PROC_TREE`; `MAX_MOUNTS` grew by one), so the proc tree always exists
alongside the boot disk at tree 0.

**Local access is a namespace bind.** A new shell `mount -p /proc` binds `/proc →
(NS_PROC_TREE, "/")` in the caller's namespace — exactly like `mount <n> <path>`
binds a disk partition's tree — so `ls /proc; cat /proc/0/state` work on one
machine, inherited by spawned commands like every namespace change.

**Remote access needs no bind — the export routes `/proc`.** `netd`'s export
gateway sent every incoming path to `fsd` tree 0 (the disk); it now **prefix-routes**:
a wire path under `/proc` goes to `NS_PROC_TREE` (with the `/proc` prefix stripped,
since the proc tree's root *is* the process table), everything else to the disk.
So a remote `ls /mnt/a/proc` — arriving at A as `/proc/…` — is served from A's proc
tree with zero client-side setup. (The `tree` selector is now threaded through the
export's `fsd_call`/`read_file_chunk`/`stat_size`/`list_dir` calls; the HTTP file
server passes tree 0, unchanged.) This is a deliberate, scoped prefix hack — the
export exposes exactly two things, A's disk and A's `/proc` — not yet a fully
namespace-aware export (deferred until a second synthetic tree needs it).

**How it was proven.** Locally: `mount -p /proc; ls /proc` → `0/`…`9/`, and the
states read true (`/proc/2` = fsd `runnable`, `/proc/4` = netd `blocked`, `/proc/9`
= `unused`, `/proc/0` = the shell `blocked` waiting on the foreground `cat`).
Between two VMs: from B, `mount -r 10.0.2.10:564 /mnt/a` then `ls /mnt/a/proc` lists
A's ten slots and `cat /mnt/a/proc/2/state`/`…/4/state` return A's fsd/netd states
— B reading A's live kernel table as files. Disk access (`ls /mnt/a`) still works
alongside. Zero `-d int` aborts on both nodes. Only per-slot *state* is exposed
(there is no cross-task argv/name accessor yet). Folds into the Phase 3 arc; more
resources-as-files (`/dev/cons`, `/net`) later. See
[`roadmap-cluster-phase3.md`](roadmap/roadmap-cluster-phase3.md).

## Cluster Phase 2: two-node read+write — machine B writes machine A's disk

The cluster becomes a *shared disk*, not just a shared reader. Phase 1 let B read
A's filesystem over 9P/TCP; Phase 2 lets B **create and edit files on A's disk** —
`mkdir`/`write`/`cp`/`touch`/`rm`/`mv` against a remote mount all work, and A sees
the changes on its own disk. **The milestone that answers "is a shared-disk
cluster doable?" with a yes you can act on.**

**Write-side export verbs.** The export gateway (`handle_9p`) was read-only; it
now relays the mutate verbs to the local `fsd`, reusing netd's fsd-client calls.
Path-only ops (`touch`/`mkdir`/`rmdir`/`rm`) and `mv` (two inline paths) go
straight through `fsd_call`. A full write (`NP_WRITE`, ≤512 inline) is relayed as
fsd's inline `NP_WRITE_FILE` — same create/overwrite, no grant. An offset write
(`NP_WRITE_AT`) bridges the wire's inline data to fsd's **grant-based**
`NP_WRITE_AT`: netd copies the bytes into a local buffer, `GRANT_READ`s it to
fsd, and issues the call — the exact mirror of `read_file_chunk`'s `GRANT_WRITE`
read bridge, the other direction.

**Client chunks a large write.** A remote write's data rides inline (no grant
across a machine), bounded by `NP_REMOTE_CHUNK` (512), so the fs helpers loop:
`fs_write_at` splits a larger buffer into ≤512-byte `NP_WRITE_AT` round trips at
rising offsets, and `fs_write_bulk` truncates-then-streams. Every `/bin` writer
(`cp`, `writeat`, the shell `write`, `>>`) is unchanged — the chunking is
invisible above the helper, like Phase 1's inline-read fallback.

**Semantics: single-writer, clean-disconnect** (documented, not coordinated). One
writer per remote tree by convention, no distributed lock (fsd serializes all
disk access through one task, so a single writer never tears). A peer that drops
makes the next remote op **fail cleanly** — a distinct error, the mount goes
stale, nothing half-applied at the client, no hang, no corruption on the far
disk. Concurrent multi-writer coherence is explicitly out of scope.

**A robustness fix the two-VM link forced:** the client TCP `tcp_get` sent a
**single SYN with no retransmit**, so a dropped first packet on a
freshly-connected QEMU socket hub failed the whole op (seen as an intermittent
first-`ls`). Now the SYN is retransmitted up to a few times within the op, so a
dropped SYN/SYN-ACK is recovered — it helps HTTP fetch and remote reads too.

**How it was proven.** Two Ouroboros VMs on the shared L2 link
(`make run-image-2vm-a`/`-b`): from B, `mkdir /mnt/a/CL`, `write
/mnt/a/CL/NOTE.TXT …`, `cat` it back (through A), and `cp /BIN/LS /mnt/a/LSCOPY` (a
17 KB file → 34 chunked `NP_WRITE_AT` round trips). Then **A**, reading its *own*
disk, sees `CL/`, `LSCOPY`, and the note's exact text — B genuinely wrote A's
disk. Byte-exactness confirmed by a foreign observer: mounting A's disk image on
macOS, `LSCOPY` is `cmp`-identical to `/BIN/LS`. Clean-disconnect verified by
`SIGKILL`ing A mid-session — B's next op returns a clean error and B stays
responsive locally. Zero Data/Prefetch aborts on both VMs. **Phase 2 done → cut
v0.7.0.** See [`roadmap-cluster-phase2.md`](roadmap/roadmap-cluster-phase2.md).

## Cluster Phase 1, step 1d: two-node integration — machine B reads machine A's disk (Phase 1 done)

**The aha, on real cross-machine wire.** Where 1a/1c were verified with one VM
and a host python peer, 1d puts **two Ouroboros VMs on a shared L2 link** (QEMU
socket networking — a virtual hub, no SLIRP, no gateway) and has one mount the
other: machine A exports its disk (netd's port-564 listener is always on), machine
B runs `mount -r 10.0.2.10:564 /mnt/a` and then `ls`/`cat`s A's real filesystem.

**Per-guest IP, derived from the MAC.** netd's `OUR_IP` was the hardcoded SLIRP
lease `10.0.2.15`; it's now `our_ip()`, deriving the last octet from the NIC's MAC
(read via `NET_MAC`). Two guests on the link get distinct MACs (`…:0a`/`…:0b`) →
distinct IPs (`.10`/`.11`) with **no new config channel**. The QEMU-default MAC
(`…:56`) maps back to `.15`, so every existing SLIRP run (ping/resolve/fetch, and
the export gateway's `hostfwd`, all of which target `.15`) is byte-for-byte
unchanged — the whole per-guest-IP change is invisible to the single-VM paths. No
mutable global was needed (userland has no `.bss`): `our_ip()` reads the MAC each
call. `next_hop` was already subnet-based (`10.0.2.0/24` on-link → direct), so two
on-link guests need no gateway; netd's existing ARP responder (Stage 4b) answers
for the derived IP.

**Testing infra** (`make run-image-2vm-a` / `run-image-2vm-b`): a QEMU
`-netdev socket,listen=`/`connect=` pair joins the two guests at L2, each with its
own disk copy (two QEMU write-locks can't share a file) and its own pcap. Run A
first (it listens). Verified end to end: from B, `mount -r 10.0.2.10:564 /mnt/a`
then `ls /mnt/a` → `BIN/ EFI/`, `cat /mnt/a/EFI/ORBS/INIT.CFG` → `\EFI\ORBS\SH.BIN`,
`ls /mnt/a/BIN` → A's whole `/bin` — **B reading A's disk, block for block, over a
protocol written from scratch.** Confirmed against the shared-link pcap (B ARPs A,
TCP to `:564`, the framed NP exchange, rotating source ports, clean FIN — no SLIRP
anywhere), and **zero Data/Prefetch aborts on both VMs** under `-d int`.

**This is the milestone that answers the years-long question with a yes.** Phase 1
is complete (1a export + 1c remote-mount client + 1d two-node); write-side
sharing is Phase 2. Ready to cut **v0.6.0**. See
[`roadmap-cluster.md`](roadmap/roadmap-cluster.md) / [`roadmap-cluster-phase1.md`](roadmap/roadmap-cluster-phase1.md).

## Cluster Phase 1, step 1c: the remote-mount client — a machine reads another's disk

The other half of the pivot: a machine now **remote-mounts** another's 9P export
and reads it. Where 1a made netd *serve* the filesystem over TCP, 1c makes it a
*client* — `mount -r <host:port> <path>` binds a remote endpoint into the shell's
namespace, and `ls <path>` / `cat <path>/file` then read the remote machine's
disk. **The aha: `ls`/`cat` are unchanged** — the same `/bin` programs, over the
same `ninep-abi` verbs; only the namespace resolution decides local-vs-remote.

**netd's outbound primitive.** A new `NETOP_RMOUNT(endpoint, NP-request)` client
op frames the NP message onto a TCP round trip to the endpoint's export gateway
(reusing `tcp_get`, generalized off its HTTP specifics) and returns the reply
body verbatim. A transport failure (no route, timeout, refused) replies a bare
`NO_FS` — a remote mount that can't be reached fails *cleanly* (the roadmap's
stated Phase 1 posture), never hangs or corrupts.

**A remote namespace binding.** The binding's `tree` sentinel
`NS_REMOTE_TREE` (`0xFF`) marks a remote entry whose `target` is
`[ip:4][port:2][remote-root]`. Resolution now returns a small `Resolved
{ server, tree, endpoint, len }` — a local match routes to `FSD_TASK` as before,
a remote match to `NET_TASK` via `NETOP_RMOUNT`. Threaded through **both** the
`ulib` fs layer and the shell's duplicate, plus the new `mount -r` builtin
(dotted-quad IPv4, port defaults to 564). No capability change: a `/bin` command
already holds `TO_FSD` statically *and* is delegated `TO_NET` at spawn. Bulk
reads (grant/safecopy locally) fall back to **inline** chunks over the wire
(`NP_REMOTE_CHUNK` 512, one message per round trip), so `cat` streams a remote
file exactly as it streams a local one.

**Two real bugs, both found by the packet trace, not the logs:**

- **`parse_tcp` hardwired the peer's source port to 80.** The client-side parser
  (shared with HTTP fetch) rejected the SYN-ACK from port 564/5641 outright, so
  the handshake stalled. Fixed by threading the connected port through.
- **A reused (source-port, ISN) 4-tuple collided with the peer's TIME_WAIT.**
  The remote-mount client opens many connections *back to back* (one per verb),
  and the fixed ephemeral port `0xc000` meant the second SYN landed on the peer's
  lingering socket and was silently dropped — observed as *intermittent* stalls
  (readdir would work, the next read wouldn't). Fixed with `next_src_port`, a
  per-connection rotating source port (and a derived ISN); derived from the
  microsecond clock, not a counter, since a zero-init `static` would need `.bss`
  the userland loader doesn't support.

One more relocation-class trap for the pile: `mount -r`'s host:port split first
used `&hostport[..c]` — str range-indexing inserts a UTF-8 char-boundary check
whose panic path pulls in core's formatting tables and breaks the PIE link
(`R_AARCH64_ABS64`). Byte slices + `from_utf8` instead (docs/processes.md).

**The staging reorder, recorded honestly:** the design (1a–1d) had 1a as the
outbound remote-client and 1b as the export gateway; the build did the *export*
first (labeled 1a, easier to verify with a host client), so this — the outbound
client + remote binding + `mount -r` — is the design's 1a+1c together, and the
outbound half is no longer ahead of us.

Verified with a foreign observer — a host-side python 9P *server*
(`scripts/np9p_server.py`) over `make run-image-9p-client` (the guest reaches the
host at `10.0.2.2` over SLIRP, no hostfwd needed): a guest `mount -r
10.0.2.2:5641 /mnt/a` then `ls /mnt/a` → `HELLO.TXT SUB/`, `cat
/mnt/a/SUB/NOTE.TXT` → the nested file's bytes, and `cat /mnt/a/HELLO.TXT` → a
~1960-byte file streamed correctly over four 512-byte round trips. Local `ls /` /
`cat /EFI/ORBS/INIT.CFG` unchanged (regression pass), the export gateway still
serves the host client (regression pass), and zero Data/Prefetch aborts across
the run (only the expected HVC/IRQ/SVC). One VM, host as server — no second VM
yet. Next: 1d (two-VM integration) → **v0.6.0**. See
[`roadmap-cluster-phase1.md`](roadmap/roadmap-cluster-phase1.md).

## Cluster Phase 1, step 1a: the 9P export gateway — a machine serves its fs over TCP

The first step toward distributed: **netd exports the local `fsd` over TCP**, so
a client on the network can read the machine's filesystem with the same verb
set, reframed for the wire. This is the pivot the whole Phase 0 groundwork was
for — *remote is just this protocol over TCP instead of local IPC*.

**The reframing** (in `ninep-abi`): locally, bulk data moves by grant/safecopy;
over TCP there is no grant, so a verb travels as a **length-delimited frame with
data inline** — `[u32 len][verb][tree][a0..a3][payload]` request,
`[u32 len][status][result]` reply. `NP_NET_PORT` (564) and `NP_NET_MAX` are added;
no new verbs.

**netd gains a second listener.** Its inbound TCP was hardwired to the HTTP
server on port 80; now `parse_tcp_in` accepts port 564 too, `TcpConn` remembers
its `local_port` (so replies leave from the right source port — `build_tcp_srv`
threads it), and the first-data handler dispatches by port: 80 → the HTTP
`start_response`, 564 → the new **`handle_9p`**, which decodes the NP frame, runs
the verb against local `fsd` (reusing netd's existing `list_dir`/`stat_size`/
`read_file_chunk` fsd-client calls), and frames the reply back — one
request/reply per connection, like HTTP's `Connection: close`. **Read-side verbs
for now** (`readdir`/`read`/`read_file`/`read_at`); writes come later.

Verified with a foreign observer — a host-side python 9P client
(`scripts/np9p_client.py`) over a new `make run-image-9p` (SLIRP
`hostfwd tcp::5640-:564`): `readdir /` returns `BIN/ EFI/` (status 10), and
`read /EFI/ORBS/INIT.CFG` returns `\EFI\ORBS\SH.BIN` (status 16, the real size) —
the guest's disk, read over TCP from the host. The existing HTTP server still
serves (`curl :5555` → the HTML index), netd is not restarted, and zero `-d int`
aborts across repeated requests. One VM, host as client — no second VM needed
yet. Next: 1b (netd's outbound remote-client) + 1c (the remote-mount client:
`mount -r host:port /path`), then 1d (two-VM). See
[`roadmap-cluster-phase1.md`](roadmap/roadmap-cluster-phase1.md).

## Cluster Phase 0, step 0e: cond on the verb set — the last bespoke protocol retired

The console server joins the uniform protocol, and `DSPOP_*` — the third and
last of the bespoke server protocols — is **deleted**. Writing the console is
now a write to the console "file": an `ninep_abi::NP_WRITE_FILE` message whose
inline data is the text. cond serves only the console, so it ignores the
`tree`/`path` fields and renders the data; every `con_write` client (the shared
`ulib` one plus the shell's, `fsd`'s, `netd`'s, and the `hello`/`pong`/`args`
demos' own copies — seven in all) now emits the verb instead of `DSPOP_WRITE`.
Console writes still address `CON_TASK` directly (no namespace resolution on the
per-character echo hot path — the concern the console-server postmortem raised);
making `/dev/cons` a namespace-mounted file is a Phase 3 concern, noted not built.

Verified on QEMU by an A/B (committed `main` on `DSPOP_WRITE` vs. this change on
`NP_WRITE_FILE`): the whole shell + `/bin` session — every character of which
flows through `con_write` → cond — is **byte-identical**, zero `-d int` aborts.
The framebuffer backend decodes the same `handle()`, so it's covered by
construction (real-hardware Parallels confirms the pixels, as ever).

**Phase 0 is complete.** The three hand-rolled protocols (`FSOP_*`, `DSPOP_*`,
`NETOP_*`) are unified onto one `ninep-abi` verb set for the servers that own
*files and the console*: `FSOP_*` is reduced to `fsd`'s disk-management control
ops, `DSPOP_*` is gone, and `NETOP_*` (the `ping`/`resolve`/`fetch` *client*
protocol) stays until `/net`-as-files lands in Phase 3. Combined with the
per-task namespace + `bind` (0c) and multi-mount (0d), the Plan 9 foundation of
the distributed vision is in place — a natural **v0.5.0**. Next: cut the release,
then Phase 1 (9P-over-TCP).

## Cluster Phase 0, step 0d: fsd multi-mount — two filesystems at once (the payoff)

**Two different filesystems mounted simultaneously at different paths** — the
concrete payoff the whole Phase 0 design pointed at, and something the old
single-`Option<Filesystem>` model physically could not express.

`fsd` grew from one mount to a **mount table** `[Option<vfs::Filesystem>;
MAX_MOUNTS]` (4), indexed by the `ninep-abi` `tree` selector: tree 0 is the boot
auto-mount, and `handle_ninep` now routes each request to `mounts[tree]` (an
unmounted tree replies `NO_FS`). A new admin op **`FSOP_MOUNT_AT`** (19) mounts a
*specific* partition (by discovery index) into the first free tree slot and
returns the tree id; `vfs::Filesystem::mount_partition(disk, index)` is the
partition-selecting sibling of `mount` (which takes the first that validates).
The shell's **`mount <partition> <path>`** calls it, then `bind`s `<path>` onto
the returned tree's root (a shared `ns_add(prefix, target, tree)` now backs both
`bind` — tree 0 — and `mount` — a fresh tree). No kernel change (0c's namespace
already carries the tree in each binding).

Verified on QEMU against the existing two-partition **`run-image-ext2`** disk
(ext2 at partition 0, the FAT32 ESP at partition 1 — so `fsd` auto-mounts ext2 at
tree 0 and the disk still UEFI-boots the FAT32 ESP): `ls /` lists the **ext2**
root (`README.TXT`/`HELLO.TXT`/`bin/`/`sub/`/`lost+found/`), then
`mount 1 /mnt/f` mounts the **FAT32 ESP** at tree 1 and `ls /mnt/f` lists *its*
root (`BIN/`/`EFI/`) — two different on-disk filesystems live at once, each read
over NP by its tree (`cat /README.TXT` from ext2 tree 0 and
`cat /mnt/f/EFI/ORBS/INIT.CFG` from FAT32 tree 1 both return their real
contents), zero `-d int` aborts. Single-mount regression (the plain image) is
byte-identical to before but for binary-size boot-log lines. **Phase 0's headline
feature is done.** Remaining: 0e (`cond` on the verbs, retiring `DSPOP_*`); then
Phase 0 complete = v0.5.0.

## Cluster Phase 0, step 0c: per-task namespaces + `bind` (the first kernel change)

The Plan 9 foundation of the distributed vision: each task composes its own
**namespace** — a table of `bind`ings mapping a path prefix to a mount subtree —
and a mount affects only the task that made it. This is the arc's **first kernel
change**, deliberately isolated from the multi-mount consumer (0d) to keep it
bisectable.

Modeled bolt-for-bolt on the existing per-task **CWD** store (`CWDS`/`GET_CWD`):
the kernel keeps a per-task `NAMESPACES: [_; NUM_TASKS]` blob of opaque bytes
(`kernel/src/tasks.rs`) and interprets nothing — userland resolves. Two
syscalls: **`NS_SET`** (52, set the caller's own namespace) and **`GET_NS`** (53,
read it). Inheritance is automatic and Plan-9-shaped: `spawn_staged` copies the
**spawning task's** namespace into the child, so every command the shell spawns
sees the shell's `bind`s. An **empty** namespace means identity-to-tree-0 (the
default), so a task that never binds behaves exactly as before — zero regression
risk.

Resolution (`resolve_ns`: longest **component-aligned** prefix wins, its target
replacing the matched prefix; `(tree, fs_path)` out) lives in userland, added to
**both** `ulib`'s fs client (for `/bin`) and the shell's own fs helpers (so
`cd`/`write` into a bound path resolve the same way `ls`/`cat` do — `cd`
validates via `fs_list_dir`, which now resolves). A `bind <new> <old>` shell
builtin appends one entry via `GET_NS`/`NS_SET`. Every binding is tree 0 in this
step (single mount), so **`fsd` is untouched** — `bind` remaps *within* the one
filesystem; multi-mount (0d) will point a prefix at a different disk.

Verified on QEMU two ways: (1) **regression** — the fs batch (`ls`/`cat`/64 KiB
read/`mkdir`/`write`/`writeat`/`cp`/`mv`/`rm`/`rmdir`) is **byte-identical** to a
pre-change baseline but for two boot artifacts (the kernel binary grew ~2.5 KB;
a print race), zero `-d int` aborts — an empty namespace really is identity; and
(2) the **`bind` feature** — `bind /mnt /EFI` then `ls /mnt` == `ls /EFI`,
`cat /mnt/ORBS/INIT.CFG` == `cat /EFI/ORBS/INIT.CFG`, and `cd /mnt; pwd` → `/mnt`
with `ls` there listing `/EFI` — proving a *spawned* `/bin` command resolves the
*inherited* namespace. Design note: the plan's spawn-time staging was replaced
with **direct `NS_SET` + automatic parent→child inheritance** once building it
showed the shell's own `cd` needs to resolve too — simpler, and no staging
buffer/pending-length. Next: **0d** — `fsd` multi-mount + a 3-partition disk =
two filesystems at once, the payoff.

## Cluster Phase 0: netd migrated, and the FSOP_* file-op arms retired

The last FSOP file-op client migrates, and the payoff: **`fsd`'s `FSOP_*`
file-op handlers are deleted** — the uniform verb set is now the *sole* file
protocol.

`netd` (the static-file HTTP server) was the one remaining client still reading
files from `fsd` over `FSOP_*` (`READ_FILE` to stat, `LIST_DIR`, `READ_BULK` to
stream). Its own `fsd` client (`fsd_call` + the manual bulk-read build) now
speaks the verbs (`NP_READ_FILE`/`NP_READDIR`/`NP_READ`, `tree = 0`).

With every client (`ulib`/`/bin`, the shell, `netd`) migrated, `fsd`'s twelve
`FSOP_*` file-op match arms (`LIST_DIR`/`READ_FILE`/`READ_AT`/`READ_BULK`/
`WRITE_FILE`/`WRITE_BULK`/`WRITE_AT`/`MKDIR`/`RMDIR`/`TOUCH`/`RM`/`MV`) were
**deleted** — ~210 lines. `handle()` now dispatches the NP range to
`handle_ninep` and keeps only the `FSOP_*` **disk-management control ops**
(mount/mount-info/unmount/erase/partition/format — `fsd`-specific, not uniform
file verbs); any stray op (or the supervisor's `SYSOP_PING`) gets a bare status
reply, which for the ping is the ack.

Verified two ways on QEMU: (1) the fs batch (shell + `/bin`, incl. a 64 KiB read)
— all outputs correct, **exactly one** "filesystem server ready" (the ping still
acks, so `fsd` is *not* supervisor-restarted after the deletion), zero `-d int`
aborts; (2) `netd` over the network (`run-image-server` + `curl`) — `GET
/BIG.TXT` returns **HTTP 200, 65536 bytes, byte-identical** to the on-disk file,
exercising `netd`'s stat + streaming reads end-to-end over NP.

The three bespoke protocols are now down to two: `FSOP_*` is **admin-only**, and
`DSPOP_*` (the console) remains until step 0e. Small cosmetic follow-up left: a
few `FSOP_*` file-op *constants* linger as `ulib`'s mkdir/rmdir/touch/rm
translation keys (`/bin` still passes them; `ulib` maps them to `NP_*`) — pointing
`/bin` at the verbs directly would let those constants be deleted too. The
load-bearing retirement (no FSOP file traffic; the handlers gone) is done.

## Cluster Phase 0: the shell migrates to the uniform verb set

Follow-on to step 0a+0b: the **shell's own filesystem helpers** now speak
`ninep-abi` too. 0a+0b moved `ulib` (every `/bin` command); the shell keeps a
*separate* set of fs helpers (it predates `ulib`), so it was still emitting
`FSOP_*` for file ops. Re-pointed all six — `fs_list_dir`/`fs_read_file`/
`fs_read_at`/`fs_write_bulk`/`fs_write_at`/`fs_write_file` — through a new shell
`np_call`, exactly as `ulib` was. The shell's **admin** ops (mount/mount-info/
unmount/erase/partition/format) keep using `fs_call`/`FSOP_*` — they are
`fsd`-specific control, not uniform file verbs.

Two verbs were added to complete the file-op cover the shell needs: `NP_READ_AT`
(windowed inline read — the exec loader's chunked `spawn_path` loop) and
`NP_WRITE_FILE` (small inline create/overwrite — the `write` builtin), each
mirroring its `FSOP_*` original into the same `vfs` call in `fsd`'s
`handle_ninep`. The verb set now fully covers `fsd`'s file ops.

Verified on QEMU with the same piped-stdin batch harness (an A/B: committed
`main` with the shell on `FSOP_*` vs. this change with it on `NP`): **byte-
identical** but for one boot-print interleaving line, zero `-d int` aborts. The
run exercises both new verbs directly — every `/bin` command's program is loaded
by the shell via `NP_READ_AT`, and `write` then `cat` round-trips through
`NP_WRITE_FILE`.

`FSOP_*` file-op arms **stay in `fsd`** for now: **`netd`** (the static-file HTTP
server) still reads files from `fsd` via `FSOP_READ_FILE`/`LIST_DIR`/`READ_BULK`.
Migrating `netd`'s `fsd` client is the next sub-step, after which the `FSOP_*`
file-op arms are deleted and only the admin ops remain.

## Cluster Phase 0, step 0a+0b: the `ninep-abi` uniform verb set, in use end-to-end

The first *build* step of the distributed-cluster arc (design:
[`roadmap-cluster-phase0.md`](roadmap/roadmap-cluster-phase0.md)). The whole direction
rests on "remote is just this same protocol over TCP instead of local IPC," so
step one is to stop having three bespoke server protocols and define **one
uniform, server-agnostic verb set** — and make it the real, in-use path, not a
paper spec.

New crate **`ninep-abi`** (repo root, `#![no_std]`, consts only — the
`syscall-abi` shape): the verbs `NP_READDIR`/`NP_READ_FILE`/`NP_READ`/`NP_WRITE`/
`NP_WRITE_AT`/`NP_TOUCH`/`NP_MKDIR`/`NP_RMDIR`/`NP_RM`/`NP_MV` over a wire that
mirrors `FSOP_*` with one added field — the **`tree` selector at offset 8** (the
multi-mount key, and the Phase 1 remote-tree handle) — so the request header is
`verb`/`tree`/4 params, payload at `NP_REQ_PAYLOAD` (48). Bulk data still moves
by `grant`/`safecopy` untouched; status codes reuse `syscall-abi`'s existing set,
so a verb is byte-identical to the `FSOP_*` op it replaces. Verb numbers start at
`NP_BASE` (0x100), clear of `FSOP_*` (1..18) and `SYSOP_PING` (0xFFFF), so `fsd`
speaks both during the migration.

`fsd` gained `handle_ninep` (each arm calls the **same** `vfs` method + the same
grant/safecopy path as the `FSOP_*` arm it mirrors; `vfs` engine unchanged), and
`handle()` routes the `[NP_BASE, NP_LIMIT)` range to it. `ulib`'s fs client
(`fs_list_dir`/`fs_read_file`/`fs_read_bulk`/`fs_write_bulk`/`fs_write_at`/
`fs_op_path`/`fs_mv`, via a new `np_call`) now emits the verbs with `tree = 0` (a
single implicit mount; the per-task namespace resolves it later) — so **every
`/bin` filesystem command (`ls`/`cat`/`mkdir`/`touch`/`writeat`/`cp`/`mv`/`rm`/
`rmdir`) reaches `fsd` over the new protocol**, with **outer signatures
unchanged so no `/bin` source changed**. The shell keeps its own `FSOP_*`
helpers for now (its migration + retiring the `FSOP_*` file-op arms is the next
sub-step); `fsd` dual-speaks meanwhile. No kernel change.

Verified on QEMU with a piped-stdin batch harness driving the real shell + `/bin`
(`ls`/`cat` incl. a 64 KiB file/`mkdir`/`touch`/`write`/`writeat`/`cp`/`mv`/`rm`/
`rmdir`): the capture is **byte-identical** to a pre-change baseline except two
non-functional boot artifacts (the `fsd` binary is 8 KiB larger; its async
"mounted" line interleaves differently with the first prompt), **zero `-d int`
aborts**. Cross-protocol interop confirmed in passing — `write` (shell→`FSOP_*`)
then `cat` (`/bin`→`NP`) reads the same bytes back. Next: 0c (per-task namespace
+ `mount`/`bind` syscalls), 0d (`fsd` multi-mount — the payoff), 0e (`cond` on
the verbs, retiring `DSPOP_*`). Phase 0 complete = v0.5.0.

## Large-read fsd restart fixed: a sequential-read cursor in FAT32 (v0.4.1)

The one frontier item the real-hardware pass left open: a *large* multi-MB
`cat` (or any big sequential read — `netd` streaming a file over HTTP is the
other) got `fsd` **supervisor-restarted mid-read**, dropping the mount. Root
cause, found by reading the code rather than the (QEMU-invisible) symptom:
`fat32::read_at`'s seek walked the file's cluster chain **from its start**
every call, and `next_cluster` reads a FAT sector per step with no cache — so
a client reading a file in `SAFECOPY_MAX` (2 KiB) chunks re-walked an
ever-longer prefix each time. That's **O(n²) disk reads** over the whole file,
and a single late-offset request issuing hundreds-to-thousands of FAT reads in
*one uninterrupted `handle()` call*. On slow real hardware that lone request
runs past the supervisor's runnable-wedge threshold (`WEDGE_TICKS`, ~2.56 s)
and `fsd` is torn down and restarted mid-transfer.

This is deeper than the fix originally sketched in the roadmap ("ack the
health-ping during long reads"): that addresses only the *blocked*-wedge /
`PING_TIMEOUT` path, but the detector that actually fires here is the
*runnable*-wedge, which no ping touches. The real fix is to **bound the work
per request**: `fat32::Fs` gained a `read_cursor` that remembers where the
last `read_at` walk landed, so a forward/sequential read *resumes* from there
instead of re-walking. Each bulk request becomes O(chunk); `fsd` returns to
`msg_recv` between chunks (resetting the wedge counter and servicing the ping
promptly — the `netd` "small bursts, drain between each" pattern, reached
structurally rather than by threading a mailbox drain into the FS engine); and
the whole read is O(n). Only the chain *position* is cached — never data,
which is still read fresh every call — and it is invalidated at the single
choke point for all chain mutation (`write_fat_entry`), so a read can never
follow a stale chain (an in-place data overwrite, which leaves the chain
untouched, correctly keeps the cursor).

Verified on QEMU with a piped-stdin harness: a 64 KiB file (128 clusters, 512 B
each; 32 chunks, so the cursor resumes across a cluster boundary ~31 times)
`cat`s back with all 8192 monotonic per-line counters present, strictly
increasing, no gaps/dups/reorder; a 1 MiB `cat … | wc` reports the exact
`131072 131072 1048576`; zero `-d int` aborts. The A/B is decisive: the 1 MiB
read is **0.99 s with the cursor vs. did-not-finish-in-120 s without it** — the
runaway single-request runtime that trips the wedge on real hardware, made
visible even on QEMU's fast virtio-blk.

Deliberately **not** touched: the Mode A BOT retry (a real-hardware-only tuning
knob that can't be validated on QEMU and risks regressing the confirmed
contention fix — and cutting per-request FAT reads by orders of magnitude
already shrinks its retry exposure). Scope note: the cursor helps *sequential
read-only* workloads (`cat`, `netd` file serving — the reported bug); a large
`cp` still re-walks on the read side because its interleaved destination writes
invalidate the cursor each iteration (and `write_at` has its own start-walk),
and `exfat`/`ext2` share the analogous re-walk — all tracked as follow-ups, not
in this fix. Packaged as **v0.4.1** (an isolated fix on a released minor — no
new arc).

## xHCI keyboard ↔ USB-storage contention fixed (two bugs, one symptom) — real hardware

The real-Parallels bug where the xHCI stack couldn't serve the USB keyboard and
a USB stick at once turned out to be **two independent bugs**, each confirmed
fixed on real hardware:

- **Mode A — keyboard works, storage reads degrade to I/O errors shortly after
  mount** (boot from `.hdd`, stick attached late). `usb_msd.rs` had *no* BOT
  error recovery, so a single contention-induced bulk-endpoint stall stayed
  halted and every later command failed permanently. Added
  `xhci::reset_storage_endpoint` (Reset Endpoint + Set TR Dequeue Pointer on the
  storage bulk DCI — the same two-command shape as EP0's `recover_from_stall`,
  and *controller commands* rather than USB class requests, which Parallels'
  passthrough doesn't forward) and a bounded retry-with-recovery wrapper in
  `usb_msd::bot_command` (old body → `bot_command_once`). Software ring state is
  reset only after both commands succeed, so resetting a healthy endpoint
  no-ops without desyncing. Holds under realistic sustained reads + typing.

- **Mode B — storage works, the keyboard is never addressed** (stick present at
  boot, or booting from the stick). A boot-log capture (via a temporary
  `CNTPCT_EL0` screen-freeze, since removed) showed *only* the stick's port
  enumerated — "no boot-protocol keyboard among them". Root cause: the boot port
  scan broke its wait loop on the **first** connected port and enumerated
  immediately, so the fast SuperSpeed stick won the race and the scan finished
  before Parallels' slower synthetic keyboard settled — missed for the whole
  boot (no hot-plug). Replaced "break on first connected" with a
  **minimum-settle + debounce** scan (`SCAN_MIN_SETTLE_MS` 1500 /
  `SCAN_DEBOUNCE_MS` 400 / `SCAN_SETTLE_CAP_MS` 5000): wait at least 1.5s, then
  proceed once the connected-port set holds steady for 400ms (cap 5s). The
  keyboard, which settles within ~1s even alone, is reliably present by
  enumerate time. Confirmed: keyboard works with the stick present at boot
  **and** booting entirely from the stick (the harder case, firmware hammering
  the stick right up to handoff, then the kernel resets xHCI and re-enumerates
  both).

Lessons: an "inverse correlation across two configs" was two bugs wearing one
symptom, each needing its own fix; and QEMU hid both (its keyboard is synthetic,
its storage is virtio-blk, so they never share the xHCI bus — the contention and
the enumeration race are structurally impossible there). Verified on QEMU for
non-regression (keyboard + storage still co-enumerate, `keyboard ready`, zero
aborts) and end-to-end on real Parallels hardware. One frontier item stayed
open after this pass: a *large* multi-MB `cat` got fsd supervisor-restarted
mid-read (the long-read-vs-wedge-detector interaction) — separate from the
contention itself, which realistic reads no longer trip. **Now fixed** — see
the "Large-read fsd restart fixed" entry above (v0.4.1).

## Disk management tools, milestone 3 (step 3): `format` ext2 (mkfs) — the arc's finale

`format ext2` completes milestone 3 (and the whole disk-management arc):
`fsd` now mkfs's all three of its filesystems through the one `FSOP_FORMAT`
op. `ext2::Fs::format` is the inverse of `mount_at`, deliberately minimal but
`e2fsck`-clean:

- **Single block group, fixed 4 KiB blocks.** 4 KiB blocks put
  `s_first_data_block` at 0 (no 1 KiB boot-block special case), and one group
  keeps the layout flat — no backup superblock, and `sparse_super`/`resize`/
  `large_file` all off (the plain old-style ext2 e2fsck still fully validates).
  128-byte inodes; the `filetype` incompat feature (matching what `mount_at`
  reads). The cost is a 128 MiB cap (one group = `8 × 4096` blocks); a bigger
  partition is formatted to 128 MiB, remainder unused — multi-group mkfs is
  future work.
- **What it writes.** The superblock (all the free/count/geometry fields
  `mount_at` re-derives, a nonzero UUID, volume label `OUROBOROS`), the single
  block-group descriptor, the block + inode bitmaps (used bits *and* the
  padding bits for blocks/inodes that don't exist, which e2fsck checks), a
  zeroed inode table carrying the root (inode 2) and `lost+found` (inode 11)
  directories, and those two directories' data blocks (`.`/`..`/`lost+found`).
- **A real gotcha, caught on the first boot.** The formatter first used eight
  separate `[0u8; 4096]` structure buffers on the stack (~32 KiB), which
  overran `fsd`'s guard page — `EL0 FAULT … esr=0x9200004f` (data abort, DFSC
  permission fault level 3), the task cleanly killed and supervisor-restarted
  rather than corrupting anything. Refactored to one reused 4 KiB buffer
  (each step clears, fills, writes it), exactly the discipline the rest of the
  file already follows. The guard page earning its keep again.

Verified on QEMU end-to-end (`unmount`→`erase disk`→`partition ext2`→`format
ext2`→`mount -a`, then a `write` — `fsd` mounted and wrote a file into *its
own* mkfs output, exercising the superblock parse, root-inode read, root-dir
walk, inode + block allocation from the new bitmaps, and dirent insertion),
then on the host with the foreign checker: `e2fsck -fn` passes all five passes
clean (exit 0, "12/4032 files, 133/16128 blocks"), and `debugfs` reads back
the root (`.`/`..`/`lost+found`) plus the guest-written `GREETING.TXT` (inode
12, regular 0644, 42 bytes) byte-for-byte. No faults in the passing run. With
this, `fsd` can erase, partition, **and** format FAT32/exFAT/ext2 entirely
from within the guest — the disk-management arc is complete.

## Disk management tools, milestone 3 (step 2): `format` exFAT (mkfs)

`format exfat` now works alongside `format fat32`, through the same
`FSOP_FORMAT` op and `find_partition` targeting. `exfat::Fs::format` is the
mkfs — the inverse of `mount_at`, and a good deal more involved than FAT32's:

- **Boot regions.** The main 12-sector boot region (VBR + 8 extended boot
  sectors carrying the `0x0000AA55` ExtendedBootSignature + OEM/reserved +
  the boot checksum) plus an identical backup region. The boot checksum is the
  exFAT 32-bit rotate-add over sectors 0–10, excluding the VBR's VolumeFlags
  (bytes 106–107) and PercentInUse (byte 112).
- **Layout.** Microsoft's cluster-size table picks sectors-per-cluster; the FAT
  is sized from the cluster-count upper bound, the cluster heap is aligned to a
  cluster boundary, and the real cluster count is finalized.
- **System files** (contiguous, FAT-chained, from cluster 2): the allocation
  bitmap (with exactly the system clusters' bits set), a minimal compressed
  up-case table (ASCII `a–z` → `A–Z`, everything else identity, with its own
  32-bit checksum), and the root directory carrying the volume-label (`0x83`),
  allocation-bitmap (`0x81`, which the reader locates at mount), and up-case
  (`0x82`) entries.

Verified on QEMU end-to-end, then two ways on the host: macOS `fsck_exfat`
passes every phase — boot region, system files, up-case table, hierarchy, and
the active bitmap ("the volume OUROBOROS appears to be OK") — and macOS mounted
the volume and read back a file the guest wrote (`hi.txt` →
"exfat-from-ouroboros"). One debugging note worth recording: `fsck_exfat`
requires a real attached device (`hdiutil attach -nomount`), not a plain file —
on a plain file it bails on a block-size ioctl and *misreports the boot region
as invalid*, which briefly looked like a format bug but wasn't (the checksum
was self-consistent all along; a real device node validated clean). Zero `-d
int` aborts. Next: milestone 3's ext2 mkfs step.

## Disk management tools, milestone 3 (step 1): `format` FAT32 (mkfs)

The disk can now be *made* into a filesystem from inside the guest, closing the
loop: `erase disk` → `partition fat32` → `format fat32` → `mount -a` → `ls`. A
new `FSOP_FORMAT(fstype)` op and a shell `format [fat32]` builtin (a builtin for
the same load-from-unmounted-disk reason as `erase`/`partition`).

`format` targets the disk's first MBR partition (`find_partition`, reading LBA
0). `fat32::Fs::format` is the mkfs — the inverse of `mount_at`:

- Computes the layout with Microsoft's fatgen103 formulas: sectors-per-cluster
  from the volume-size table, then `FATSz32`. Refuses a partition too small for
  a valid FAT32 (< 65 525 clusters).
- Writes the boot sector (BPB with the `"FAT32   "` type string `mount_at`
  checks, label `OUROBOROS`) and FSInfo, plus their backup copies at reserved
  sectors 6 and 7.
- Zeroes both FATs and initializes the three reserved entries (FAT[0] media,
  FAT[1] EOC, FAT[2] EOC for the one-cluster root), then zeroes the root
  directory cluster.

Refused while a filesystem is mounted. **exFAT and ext2 formats are later
steps** (`format exfat`/`format ext2` return an "unsupported yet" error for
now).

Verified on QEMU end-to-end, then **two ways on the host**: macOS `fsck_msdos`
passes all three phases on the Ouroboros-formatted partition (and `file(1)`
decodes the BPB exactly as written — FAT32, 1000 sectors/FAT, 126 991 free
clusters, label "OUROBOROS"); and macOS *mounted* the volume and read back a
file the guest wrote onto its own fresh filesystem (`HELLO.TXT` →
"made-by-ouroboros"). One cosmetic `fsck` note — FSInfo's free-count hint goes
stale after writes — is a **pre-existing FAT32 write-engine trait** (the engine
never maintained FSInfo; the spec allows it to be stale, and `fsck` only warns),
not a format bug; a write-engine follow-up. Next: milestone 3's exFAT and ext2
mkfs steps — see `ROADMAP.md`.

## Disk management tools, milestone 2: `erase` + `partition` (MBR)

The guest can now prepare a blank disk itself, not just use one some other tool
partitioned. Two new raw-disk `FSOP_*` ops in `fsd` (the "filesystem server"
becoming a "storage server"), driven by two new shell builtins:

- **`erase disk`** (`FSOP_ERASE`) zeroes the disk's first 2048 sectors (1 MiB) —
  the partition table and any filesystem metadata near the start — via a
  `BLOCK_WRITE` loop. The literal `disk` argument is a guard against an
  accidental bare `erase`.
- **`partition [fat32|exfat|ext2]`** (`FSOP_PARTITION`) writes a fresh MBR with
  one primary partition spanning LBA 2048→end, tagged with the matching type
  byte (0x0C / 0x07 / 0x83; default fat32). Only LBA 0 is written; the partition
  is left unformatted for a later `format`.

Both **refuse while a filesystem is mounted** (`MOUNT_ALREADY` → "unmount
first") — which is why milestone 1's `unmount` came first.

**A real architectural constraint the plan hadn't foreseen: these must be shell
builtins, not `/bin` programs.** A `/bin` program is *read from the mounted
disk* to be loaded — but `erase`/`partition` run precisely when nothing is
mounted (you `unmount` first). The load-from-disk dependency and the
unmount-first requirement are mutually exclusive, so the tools live in the
shell, which is already resident. (The rest of the command surface stays in
`/bin`; only the disk-preparation tools that operate on an unmounted disk are
builtins.)

Verified on QEMU against a scratch copy of the boot disk: the full
`mount`→`unmount`→`erase disk`→`partition exfat` sequence, plus the
refuse-while-mounted and usage guards. The resulting MBR was read cleanly by
macOS's own `fdisk` (partition 1: type 0x07, start LBA 2048, 129024 sectors =
131072 − 2048), and a hexdump confirmed the wipe (the old FAT32 boot sector at
LBA 1 zeroed). Zero `-d int` aborts across the run. Next: milestone 3, `format`
(mkfs) per filesystem — see `ROADMAP.md`.

## Disk management tools, milestone 1: `mount`-info and `unmount`

The first step of the disk-management arc (managing disks from the running
system, not just using a disk some other tool prepared). `fsd` grows two new
`FSOP_*` ops, and the shell's `mount` command is repurposed Unix-style:

- **`mount` with no argument now *lists* what's mounted** (`FSOP_MOUNT_INFO`):
  the format, its partition's first sector (LBA), and the disk capacity — e.g.
  `exFAT mounted at partition LBA 2048 (disk 182272 sectors, 89 MiB)`, or
  `nothing mounted`. Each `Fs` (FAT32/exFAT/ext2) now records its
  `partition_lba`; `Filesystem` gained `name()`/`partition_lba()` accessors, and
  the whole-disk capacity comes from `BLOCK_INFO`.
- **`mount -a`** performs the old mounting action (the two-half server-then-USB
  rescan for the Parallels late-attach workflow).
- **`unmount`** (`FSOP_UNMOUNT`) drops the mounted filesystem (`fs = None`) so
  the disk can be reformatted or a different volume mounted; the kernel's block
  device is untouched, so `mount -a` re-probes and remounts it.

Foundational for the rest of the arc — you unmount before formatting, and
mount-info is how you confirm a format worked. Verified on QEMU across FAT32
(partition LBA 1) and exFAT (partition LBA 2048): the full mount-info → unmount →
"nothing mounted" → `mount -a` → remount cycle, `ls` after remount, and the
`mount xyz` usage guard, with zero `-d int` aborts. See `roadmap-completed.md`'s "Disk
management tools" arc for milestones 2 (partition/erase) and 3 (format).

## More filesystems, step 5: ext2 read-write (the arc's finale)

The ext2 arm is now read-write, built in four staged commits mirroring the FAT
write arcs (narrowest-useful-first, one tested commit per stage). This completes
the whole "more filesystems" arc: `fsd` now reads *and writes* FAT32, exFAT, and
ext2, all through the unchanged `FSOP_*` protocol.

ext2 writing is the fiddliest of the three, because its consistency is spread
across more structures than FAT's single table:

- **Stage A - allocation + `touch`.** ext2 allocation is bitmap-based: each
  block group has a block bitmap and an inode bitmap, and every allocation keeps
  the free counts consistent in *both* the group descriptor and the superblock
  (plus `bg_used_dirs_count` for directories) - e2fsck checks all of them agree.
  `bitmap_alloc`/`alloc_block`/`alloc_inode`/`write_inode`/`insert_dirent` (the
  classic slack-split directory insert) are the machinery; `touch` exercises it
  with no data blocks.
- **Stage B - `write_file`/`write_at`.** Data-block allocation with direct +
  single/double indirect pointers (`ensure_block`); `write_file` writes new
  blocks then frees the old (write-new-before-free); `write_at` is the
  streaming/append primitive (`cp`/`>>`/`writeat`).
- **Stage C - `mkdir`/`rm`/`rmdir`.** The link-count bookkeeping ext2 needs:
  `mkdir` bumps the parent's link count (the new dir's `..`), `rmdir` decrements
  it; a freed inode gets links 0 + a deletion time.
- **Stage D - `mv`.** Re-point a dirent at the same inode then unlink the old;
  a cross-directory *directory* move also fixes the moved dir's `..` and moves
  the parent link-count contribution.

A real e2fsck finding, fixed: a freed inode's `i_dtime` must be a plausible
*timestamp*, not a small sentinel - e2fsck treats a links-0 inode whose
`i_dtime` is `< s_inodes_count` as sitting on the orphan list (with `i_dtime`
as the next-orphan pointer), so a sentinel of `1` produced a bogus "corrupted
orphan linked list". Fixed with a fixed large constant (no RTC).

Verified on QEMU at every stage (`make run-image-ext2`), zero `-d int` aborts:
create/overwrite/append, streaming `cp` of a 16 KiB binary (single-indirect
blocks), `mkdir` + writing inside it, `rm`/`rmdir` (non-empty refused), rename +
cross-directory file and directory moves - all persisted across reboots. And
validated against the reference tools throughout: **`e2fsck -fn` passes all five
passes completely clean** after every stage's churn (bitmaps, free counts, link
counts, directory connectivity all consistent), and `debugfs` reads a copied
binary back **byte-identical**. FAT32/exFAT unregressed.

**The "more filesystems" arc is complete** (steps 0-5): GPT/MBR discovery, the
VFS refactor, and FAT32 + exFAT + ext2, each read-write (FAT32/exFAT) or with
ext2 now read-write too. Deferred, as noted in `ROADMAP.md`: ext4 (a separate
large arc), and FAT long-filename *write*.

## More filesystems, step 4: ext2 read-only

The third filesystem arm - and the one that actually *tests* the `Filesystem`
abstraction. FAT32 and exFAT are the same shape (a partition, a FAT, a heap of
clusters, a flat list of directory entries), so a thin enum sufficed. ext2 is a
genuinely different model, and driving it through the **unchanged** `FSOP_*`
protocol - nothing above `fsd` touched - is the proof the abstraction is real,
not FAT-shaped in disguise.

New `fsd/src/ext2.rs`. What's structurally new versus FAT:

- **Inodes own the metadata; a directory entry is just `name -> inode number`.**
  Resolving a path reads the directory's inode, walks its data blocks for the
  name, gets an inode number, reads *that* inode, and repeats
  (`read_inode`/`find`). Mode, size, and block pointers live in the inode, not
  the directory entry.
- **Block groups.** A block group descriptor table (right after the superblock)
  records each group's inode table location; inode *N* is in group
  `(N-1)/inodes_per_group` at index `(N-1) % inodes_per_group`.
- **Direct + indirect block pointers.** An inode has 12 direct block pointers
  then single / double / triple indirect (pointer blocks of pointer blocks).
  `block_for` maps a file's logical block to a physical one, following one or
  two indirection levels (triple is beyond the sizes here, treated as EOF); a
  `0` pointer is a sparse hole, read as zeros.
- **Case-sensitive names** (Unix), unlike FAT/exFAT's case-fold - `find` matches
  exactly. Entries are variable-length `rec_len` records within the directory's
  data blocks.

Read-only (writes return `Error::ReadOnly`). The `FSOP_*` protocol is FAT-shaped
(no permissions, owners, or symlinks), so this presents files and directories
and ignores the Unix metadata it can't model; symlinks are reported but not
followed. Root is always inode 2.

Testing needed an ext2 disk that still boots. Same two-partition trick as exFAT
(new `scripts/mkext2.py` + `make run-image-ext2`): the **ext2 partition first**
(so `fsd` mounts it - the FAT32 *and* exFAT probes both fail, ext2 succeeds, the
enum reaching its third arm) and the **FAT32 ESP second** (UEFI boots
`BOOTAA64`). The ext2 image is built with Homebrew `e2fsprogs`' `mke2fs -d`
(block size forced to 1024 so the >12 KiB `/bin` binaries spill into
single-indirect blocks, exercising the indirection), with a **lowercase `/bin`**
- ext2 is case-sensitive and the shell probes `/bin/<command>` as typed, unlike
the FAT/exFAT images whose 8.3-heritage uppercase names only work because those
filesystems match case-insensitively.

Verified on QEMU, zero `-d int` aborts: `ls`/`cat`, subdirectories, `/bin`
running off ext2, a `cat /README.TXT | grep line | wc` pipeline (`3 11 57`),
**case-sensitivity** (`cat /CaseSensitive.txt` reads it, `/casesensitive.txt` is
"no such file or directory" - the behaviour that would differ on FAT/exFAT), and
`touch` refused "read-only filesystem". FAT32/exFAT unregressed.

Next in the arc (see `ROADMAP.md`): ext2 read-write - inode + block-bitmap
allocation and directory-record insertion, the highest corruption risk of the
set.

## Housekeeping: `programs/` + `build/` reorganization

Two structural cleanups once the flat top-level layout got unwieldy (done
between the exFAT and ext2 work). Purely moves — no behaviour change, all crate
*package* names unchanged.

- **All userland crates moved under `programs/`, grouped by role**:
  `programs/shell`, `programs/servers/{fsd,cond,netd}`,
  `programs/demos/{hello,pong}`, `programs/fileutils/*`, `programs/textutils/*`,
  `programs/netutils/*`, `programs/shellutils/*`. The kernel and the two shared
  libs (`ulib`, `syscall-abi`) stay at the repo root; the shared PIE linker
  script moved to `programs/linker.ld`. Done with `git mv` (history preserved).
  Because crates build by `-p <name>` and stage from `target/.../<name>`, the
  **Makefile needed no edits** — only each moved crate's `path = "../..."` deps
  deepened, the workspace `members` list, and `.cargo/config.toml`'s
  `-Tprograms/linker.ld`.
- **All generated artifacts moved under `build/`**: the `esp/` staging tree, the
  disk images (`esp.img`/`esp.hdd`/`espgpt.img`/`espexfat.img`/`espext2.img`/…),
  `net.pcap`, logs, and transient dirs — driven by one `BUILD_DIR` Makefile
  variable, so the repo root holds only source/docs/config. `.gitignore`
  collapsed to `/build/`; `make clean` is now `rm -rf build`.

Verified on QEMU (boot, `/bin` commands, filesystem ops, zero `-d int` aborts)
and later confirmed on real Parallels hardware (see the roadmap's real-hardware
pass). One carryover: a registered Parallels VM's Hard Disk must be re-pointed to
`build/esp.hdd`.

## More filesystems, step 3: exFAT read-write

The exFAT arm is now read-write, built in four staged commits mirroring FAT32's
own write arc (narrowest-useful-first, one tested commit per stage - the
scoping lever the arc calls out, since all the corruption risk lives in writes).

- **Stage A - allocation + `touch`.** The machinery, exercised by the
  lowest-risk op (touch allocates no clusters). Free clusters are tracked by an
  allocation *bitmap* (located at mount from root's `0x81` entry);
  `alloc_cluster`/`bitmap_set`/`free_data` manage it and keep it in sync with
  the FAT. Newly-created files/dirs are always FAT-*chained* (`NoFatChain = 0`),
  so allocation is the direct parallel of FAT32's `write_chain` (bitmap-set +
  FAT-link). `build_entry_set` assembles a File (`0x85`) + Stream-Extension
  (`0xC0`) + File-Name (`0xC1`) set with the two required checksums - the
  whole-set `SetChecksum` and the up-cased `NameHash` - and `create_entry`
  inserts it, growing the directory when full.
- **Stage B - `write_file`/`write_at`.** Data writing, allocation through the
  bitmap. `write_file` writes the new chain before touching the old (FAT32's
  ordering); `write_at` is the streaming/append primitive (`cp`/`>>`/`writeat`),
  a contiguous file first converted to a FAT chain so it can be extended.
  `patch_stream_ext` updates an existing set's stream extension and recomputes
  its `SetChecksum`.
- **Stage C - `mkdir`/`rm`/`rmdir`.** exFAT directories have *no* `.`/`..`
  entries (unlike FAT32), so an empty one is just a zeroed cluster. `delete_set`
  clears the in-use bit on every entry of a set (no `0xE5` tombstone).
- **Stage D - `mv`.** Re-points a new set at the same clusters (no data copy),
  preserving the `NoFatChain` layout; no `..` fixup needed. The write surface is
  complete, so the arm reports "exFAT" (not "read-only") and never returns
  `Error::ReadOnly`.

Verified on QEMU (`make run-image-exfat`) at every stage, zero `-d int` aborts:
create/overwrite/append, streaming `cp` of a 16 KB (four-cluster) binary,
`mkdir` + writing a file inside it, `rm`/`rmdir` (non-empty refused), rename +
cross-directory move + moving a whole directory - all read back correctly and
persisted across reboots. **Validated against a real driver throughout**: macOS
mounts the volume, the copied binary reads back *byte-identical* to the
original, and `fsck_exfat` reports the volume OK (active bitmap + file-system
hierarchy clean) after all the allocate/free/rename churn - proof the
`SetChecksum`, `NameHash`, bitmap, and FAT stay spec-correct. FAT32 via
`run-image` unregressed.

Next in the arc (see `ROADMAP.md`): ext2 read-only - the genuinely different
(inode-based) model that makes the `Filesystem` abstraction prove itself.

## More filesystems, step 2: exFAT read-only

The first real exercise of step 1's `Filesystem` enum — a *second* on-disk
format, driven through the same `FSOP_*` protocol clients already speak, so
nothing above `fsd` changed. Read-only first, the big scoping lever the arc
calls out: FAT32's own write support was phases 4–8, where every corruption
risk lived, so a new format lands read-only as one milestone and read-write as
a separate one.

New `fsd/src/exfat.rs`. exFAT is structurally a cluster filesystem like FAT (a
partition, a FAT, a heap of fixed-size clusters), so the read *machinery*
(cluster-to-LBA, chain walking, windowed `read_at`) mirrors `fat32.rs`. The
genuinely different parts, and how a read-only driver handles each:

- **Boot sector by `log2` shifts.** `BytesPerSectorShift`/`SectorsPerCluster
  Shift` instead of raw counts, and explicit `FatOffset`/`ClusterHeapOffset`
  sector counts (partition-relative — `mount_at` adds `partition_lba`, exactly
  as `partition.rs` hands it in).
- **Contiguous files skip the FAT entirely.** Each entry carries a `NoFatChain`
  flag; when set, its clusters are simply consecutive and the FAT is never
  consulted (`advance()` branches on it). This is why exFAT allocates large
  files without a long chain.
- **Directory *entry sets*, not one record.** A File entry (`0x85`, attributes
  + secondary count) then a Stream-Extension entry (`0xC0`, first cluster + data
  length + `NoFatChain`) then File-Name entries (`0xC1`, 15 UTF-16 chars each).
  `walk_dir` reassembles a set into one `DirEntry` — the exFAT analogue of
  FAT32's LFN reconstruction.
- **UTF-16 names up to 255 chars**, rendered ASCII (non-ASCII → `?`), exactly as
  `fat32.rs` renders its own long names — the whole userland here is ASCII.
- **The allocation bitmap (`0x81`) and up-case table (`0x82`) are ignored.** The
  bitmap is a *write* concern (finding free clusters); a read-only driver never
  allocates. The up-case table drives case-insensitive comparison per spec — we
  approximate with ASCII case-fold (`eq_ignore_ascii_case`, what `fat32.rs`
  already uses), correct for ASCII names.

Every write op (`write_file`/`write_at`/`mkdir`/`rmdir`/`touch`/`rm`/`mv`)
returns the new shared `Error::ReadOnly`, which `main.rs` maps to the new
`FS_ERR_READ_ONLY` ABI code, rendered by `ulib::fs_error` as "read-only
filesystem". `vfs::mount` now probes each partition **FAT32-then-exFAT** and
takes the first that validates; a new `Filesystem::name()` reports the mounted
format in `fsd`'s log.

Testing needed an exFAT disk that's still UEFI-bootable. UEFI can only boot
FAT, and `fsd` mounts the *first* partition it can, so a new two-partition disk
(new `scripts/mkexfat.py` + `make image-exfat`/`run-image-exfat`) puts the
**exFAT partition first** (so `fsd` mounts it — FAT32 probe fails, exFAT probe
succeeds, the real enum fallthrough) and the **FAT32 ESP second** (UEFI ignores
the exFAT partition it can't read and boots `BOOTAA64` from the FAT32 one). The
exFAT filesystem itself is built with macOS's `newfs_exfat` (`hdiutil` can't
make exFAT) and carries `/bin` (so the shell runs commands off exFAT) plus test
files. One block device, no slot-ordering ambiguity.

Verified on QEMU, zero `-d int` aborts: `fsd: exFAT (read-only) mounted`; `ls /`
listing subdirs and a long name; `cat` of files and of a long-named file; `cat
/README.TXT | grep line | wc` → `3 11 60` (a multi-stage pipeline reading from
exFAT); `ls /bin` (the commands themselves loaded from exFAT); `touch`/`mkdir`
refused with "read-only filesystem"; `cat /nope.txt` → "no such file or
directory". FAT32 via `run-image` unregressed (mounts as "FAT32", `touch`/`rm`
still work).

Next in the arc (see `ROADMAP.md`): exFAT read-write (bitmap allocation,
directory-entry-set writes), then ext2 read-only — the real VFS test, a
genuinely different (inode-based) model.

## More filesystems, step 0: GPT + multi-partition discovery

The prerequisite the rest of the arc needs: real disks (anything macOS/Linux
formats, especially large ones) use GPT, not MBR, and `fsd` read only the first
FAT32 *MBR* partition. Partition discovery is now its own concern, above any
one filesystem.

- New `fsd/src/partition.rs`: `discover(disk, out)` enumerates a disk's
  partition start LBAs — **GPT or MBR**. It detects GPT by the "EFI PART"
  signature at LBA 1 (a GPT disk also carries a protective MBR), parses the
  header (entry-array LBA, count, size) and the entry array (skipping zero-GUID
  entries); otherwise it reads the classic MBR table (skipping empty and the
  protective 0xEE entry). Bounded, fixed-buffer, no `alloc`.
- `fat32::Fs::mount` became `mount_at(disk, partition_lba)` — the BPB-reading
  half, no partition scan; it returns `NotFat32` if the sector isn't a FAT32
  BPB, so a caller can try the next partition. The MBR-scan and the
  FAT32-type-byte filter are gone.
- `vfs::Filesystem::mount` now discovers partitions and tries `mount_at` at each
  (first FAT32 wins), so it mounts a FAT32 partition wherever it sits — first or
  not, MBR or GPT — and a partition that isn't FAT32 is simply skipped (the hook
  a future exFAT/ext2 probe slots into).

Testing needed a GPT disk, which macOS has no tooling for (no `sgdisk`/`gdisk`;
`hdiutil` builds MBR). New `scripts/mkgpt.py` (+ `make image-gpt`/
`run-image-gpt`) wraps `esp.img`'s FAT32 partition in a **bootable** GPT
container — a protective MBR, primary + backup GPT headers with correct CRC32s
(UEFI validates them to boot), and an EFI-System-Partition entry at LBA 2048.

Verified on QEMU, zero `-d int` aborts, two ways: (1) `run-image` (the MBR
path) still mounts and the whole FS surface works — no regression; (2)
`run-image-gpt` boots from the GPT disk (capacity 133152 sectors, the GPT
container) and `fsd` mounts the FAT32 partition **via the GPT parser** — the
disk has no real MBR table, only the protective entry, so the GPT path is the
only way it was found. `ls /`, `cat /EFI/ORBS/INIT.CFG`, `ls /bin | wc`
(`22 22 110`), `mkdir`/`write`/`cat` all worked on the GPT-mounted partition.

## More filesystems, step 1: the VFS refactor (a `Filesystem` enum inside `fsd`)

First step of the "more filesystems" arc, and a pure refactor — no behaviour
change, proven byte-identical before any second filesystem exists (the
"refactor first, prove no change" pattern `block.rs`'s `BlockDevice` enum
already followed).

`fsd` *was* FAT32: the type was hardcoded (`fsd/src/fat32.rs`'s `Fs`), and
`main.rs` called it directly. The client-facing VFS already existed — clients
speak `FSOP_*` over IPC and never know the format — so what was missing was
*internal* multiplexing. New `fsd/src/vfs.rs` adds a `Filesystem` **enum**
(`Fat32` the only arm today) whose per-op methods (`list_dir`/`read_file`/
`read_at`/`write_file`/`write_at`/`mkdir`/`rmdir`/`touch`/`rm`/`mv`) forward to
the arm, plus a `mount` that detects the format (just FAT32 for now). An enum,
not `dyn Trait`, because `fsd` is `no_std` with no heap — the same reason
`block::BlockDevice` and `console::Console` are enums. `main.rs` now holds an
`Option<vfs::Filesystem>` and calls it exactly as it called `fat32::Fs`; a
second filesystem (exFAT, ext2) is a new arm plus a branch in `mount`.

Verified on QEMU (run-image), zero `-d int` aborts, the whole FS surface
byte-identical through the new dispatch: `ls`, `mkdir`/`cd`/`write`/`cat`,
`cp`, `mv`, `rm`, `rmdir` (correctly refusing a non-empty dir), and a
pipeline reading a file (`cat h.txt | grep works | wc` → `0 3 18`).

Next in the arc (see `ROADMAP.md`): GPT + multi-partition (so a second
filesystem on a real disk is reachable), then exFAT read-only, then ext2
read-only (the real test of the abstraction).

## Multi-stage pipelines, step 6: real `/bin` filters (`grep`/`wc`/`head`) — arc complete

The payoff, and the last step of the pipeline arc: three real filter programs so
pipelines are genuinely useful, not just a mechanism demo. Each is a small
`ulib` filter following the `upper` shape (stdin via a new `ulib::pipe_recv`,
output to the stdout target so it chains, end-of-stream + exit on EOF).

- `wc` — counts lines/words/bytes of its stdin (byte-streaming, no line buffer)
  and prints `<lines> <words> <bytes>`.
- `grep <pattern>` — prints the stdin lines containing `pattern` (a plain
  substring, hand-rolled `contains`, no regex); line-buffered, since stdin
  arrives in arbitrary chunks.
- `head [N]` — prints the first `N` lines (default 10), then signals
  end-of-stream and exits early (the upstream producer's next send fails
  harmlessly via `pipe_out`'s bounded retry).
- `ulib::pipe_recv` factors out the filter's stdin read (the read half of the
  shape whose write half is `write_out`).

Verified on QEMU (run-image), zero `-d int` aborts: `echo one two three | wc` →
`1 3 15`; `ls /bin | wc` → `22 22 110`; `ls /bin | head 3` → the first three
entries; `ls /bin | grep CAT` → `CAT`; **`ls /bin | grep C | wc` → `7 7 33`**
(three stages: list → filter → count); **`cat /g.txt | grep find | upper` →
`FINDME IN HERE`** (list → filter → transform); `grep nomatch` → nothing.

**The multi-stage-pipeline arc is complete:** a chainable filter shape, N-stage
parsing, argv and PATH on every stage, per-link delegation plumbing, and a real
set of filters. The classic `cat FILE | grep x | wc` works.

## Multi-stage pipelines: N-stage `a | b | c` with argv and PATH

Steps 2–5 of the pipeline arc, together — the two-stage pipe becomes a real
N-stage pipeline of standalone programs. `echo hello | upper | upper` and
`cat FILE | upper` now work: bare names, arguments on any stage, and a chain as
long as the spawnable slots allow (five).

- **N-stage parsing** (`split_pipeline`): the line splits on every standalone
  `|` token into up to `MAX_STAGES` (8) trimmed stages, not just the first.
- **argv on stages** (`spawn_stage`): each stage is tokenized into its own argv
  and spawned with it — the old "programs take no arguments in a pipe"
  restriction is gone, so a producer like `cat FILE | …` carries its file.
- **PATH resolution in pipes** (`resolve_command`): a stage's command resolves
  the same way a bare command does — `$PATH` for a bare name (the
  `run_path_command` probe, factored out), used as-is for a `/`-path. So
  `echo … | upper` works with bare names, not just explicit `/EFI/ORBS/…`.
- **N-stage plumbing** (`cmd_pipeline`, rewritten): program stages are spawned
  right-to-left (each producer gets a live consumer to aim stdout at), each
  adjacent producer→consumer link is authorized with one `DELEGATE`, and the
  last stage writes to the console. A linear chain needs only the existing
  one-target-per-task delegation — each stage delegates to exactly one
  successor — so no general/transitive delegation was required. The first stage
  may still be a **builtin** (captured and streamed to stage 2, the shell the
  byte path for that one hop, via `is_builtin`); a later stage must be a program
  (it reads stdin), and a non-program there reports "not found (a pipeline stage
  must be a program)".
- `upper` is now staged to `/bin/UPPER` too (it's a real command now), so it
  resolves as a bare `upper`.

The old two-path patchwork (`parse_pipe`/`PipeParse`/`cmd_pipeline_prog`, the
`/`-prefix program-vs-builtin heuristic, single-`|`-only) is gone. Combining a
pipe with `>`/`>>` is still refused (the last stage writes straight to the
console — there's no capture of its output to redirect).

Verified on QEMU (run-image), zero `-d int` aborts: `echo hello world | upper`
→ "HELLO WORLD"; `echo chained pipe | upper | upper` → "CHAINED PIPE" (three
tasks, the middle `upper` a genuine middle stage, EOF propagating down the
chain); `cat /pt.txt | upper` → the file's contents uppercased (argv producer);
`cat /pt.txt | upper | upper` likewise over three stages; `echo x | nosuchprog`
and `echo x | pwd` → the not-a-program error; `pwd | upper` → "/" (builtin
head). Only more `/bin` filters (`grep`/`wc`/`head`/`sort`) remain to make
pipelines broadly useful — see `ROADMAP.md`.

## Multi-stage pipelines, step 1: a chainable filter shape (`upper` over `ulib`)

First step of the multi-stage-pipeline arc (`a | b | c`), chosen after the
standalone-binaries arc completed. The foundational piece every future pipeline
stage depends on: a filter that can sit in the *middle* of a pipe, not only at
the end.

`upper` (the reference filter) was rewritten over `ulib`: it still reads stdin
via `MSG_RECV` and uppercases each byte, but it now writes to its **stdout
target** (`ulib::write_out`) instead of a hardcoded console, and propagates
end-of-stream downstream (`ulib::end_of_stream`) before exiting. When it's the
last stage its target is the console (unchanged behaviour); when it's a middle
stage its target is the next program, so `… | upper | …` will chain. This is
the shape every future filter (`grep`/`wc`/`head`/`sort`) copies. Dropping its
hand-rolled `con_write`/`syscall4`/panic handler for `ulib`'s shrank it by half.

Verified on QEMU (run-image), zero `-d int` aborts, no regression to the
existing two-stage pipes: `echo hello world | /EFI/ORBS/UPPER.BIN` → "HELLO
WORLD" (builtin-captured left), and `cat /pt.txt | /EFI/ORBS/UPPER.BIN` →
"PIPED THROUGH A FILTER" (program left, live relay).

The rest of the arc is staged in `ROADMAP.md`: N-stage parsing, argv on
pipeline stages (so `cat FILE | …` works), PATH resolution in pipes, the
N-stage spawn/delegate/wait plumbing (a linear chain needs only the existing
one-target-per-task delegation), then real `/bin` filters as the payoff.

## More spawnable task slots: `NUM_TASKS` 7 → 10 (five concurrent spawned tasks)

Standalone-binaries Stage 0, done after the rest of the arc rather than before
it (the fs/net command externalization got by on two spawnable slots because
each foreground command is waited-and-reaped before the next). Raising the
ceiling gives real headroom for concurrency: a foreground command + a
background task + a multi-stage pipeline.

- `NUM_TASKS` 7 → 10; `FIRST_SPAWNABLE` stays 5, so slots 5–9 are spawnable —
  five, up from two. Slots 0–4 remain the fixed roles (shell, idle, fsd, cond,
  netd).
- The per-task fixed arrays in `tasks.rs` (`TASKS`/`REGIONS`/`MAILBOXES`/
  `ARGVS`/`CWDS`/`GRANTS`) and the L0/L1/L2/L3 table pools in `mmu.rs` were
  converted from explicit N-element literals to `[const { … }; N]`, so they now
  auto-scale from the one constant (the wrapper types aren't `Copy`, hence the
  inline-const form). `mmu.rs`'s `MAX_EL0_REGIONS` must stay equal to
  `NUM_TASKS` (one table view per task); the boot EL0-regions array in `main.rs`
  is now built programmatically instead of a fixed literal. `STATES` stays a
  literal (its boot values aren't uniform), extended by the three new slots.
  *Update 2026-09-19 (#136): `MAX_EL0_REGIONS` is now defined as
  `NUM_TASKS`, so the "must stay equal" above is the definition, not a rule.*
- The shell's send-mask to its spawnable children became a computed
  `TO_SPAWNABLE` (bits `FIRST_SPAWNABLE..NUM_TASKS`) instead of the hardcoded
  `TO_SPAWN_5 | TO_SPAWN_6`, so it widens automatically.

**One real gotcha, caught before it shipped:** the capabilities `u32` packs the
IPC send-mask in the low `NUM_TASKS` bits and the resource caps (`CAP_BLOCK`/
`CAP_CON`/`CAP_NET`) at bits 8/9/10. At `NUM_TASKS=7` the send-mask stopped at
bit 6 — no overlap — but at `NUM_TASKS=10` it reaches bit 9, which would have
aliased `CAP_CON` (and bit 8 `CAP_BLOCK`): a spawnable slot's send-mask bit
would have read as a device capability. The resource caps moved to bits 16/17/18,
clear of the send-mask for any `NUM_TASKS` up to 16.

Verified on QEMU (run-image), zero `-d int` aborts: `ps` shows ten slots; five
`pong` instances `exec`'d concurrently into slots 5–9 (all succeed — was two
max before); the sixth refused with "no free task slot"; a `builtin | /prog`
pipeline still works; `kill`/reap frees slots correctly. The boot log's EL0
region list now carries ten entries.

## Standalone binaries, Stage 4 (netd increment): `ping`/`resolve`/`fetch` externalized via capability delegation

Eighth step of the arc, and the first commands to reach a server a spawnable
slot can't statically talk to. A spawned task gets `TO_SHELL | TO_FSD | TO_CON`
(`tasks.rs::caps_for_slot`) — **not `TO_NET`** — so a spawned network client is
`MSG_ERR_DENIED`. The fix is runtime capability delegation, not a policy
widening: the shell holds `TO_NET` statically, so when it spawns a `/bin`
command it `DELEGATE`s `TO_NET` to the child (`delegate_net` in
`run_path_command`), exactly the mechanism the program-to-program pipe already
uses to authorize a producer→consumer send. The static policy stays tight; the
grant is per-task and cleared on death.

- `ulib::net_call(req, reply)` — one `MSG_CALL` to the network server, returning
  the packed result. It retries briefly on `MSG_ERR_DENIED` (a tick can let the
  child run in the window before the shell's delegation lands — the same bounded
  wait `pipe_out` uses), so the delegation race never surfaces as a failure.
- `ping <a.b.c.d>` (its own `parse_ipv4`), `resolve <hostname>` (DNS-over-UDP,
  IP formatted with `emit_dec`), and `fetch <hostname>` (HTTP GET, the response
  streamed to stdout with a truncation note) are new `/bin` programs over
  `ulib`. Each routes its success output to the stdout target (so `ping x >
  file` / `resolve x > file` capture) and errors to the console — the stderr
  split, with an end-of-stream on every exit so a capturing shell is never
  stranded.
- The three shell builtins (`cmd_ping`/`cmd_resolve`/`cmd_fetch`) and the
  now-unused `parse_ipv4` were removed; a pre-existing orphaned `fs_call` doc
  comment (stranded above `cmd_ping`) was reattached to `fs_call`.

Verified on QEMU (a real-FAT32 image + virtio-net + SLIRP), zero `-d int`
aborts: `ping 10.0.2.2` → "reply from 10.0.2.2" (a spawned-slot program reached
netd only because the shell delegated `TO_NET`); `resolve example.com` →
a real address; `resolve nonexistent.invalid` → "could not resolve" (exit 1);
`fetch example.com` → the full HTTP response with headers and body plus the
"… bytes total" truncation note; `resolve example.com > /res.txt` then `cat`
showed the captured line.

The three deliberately-builtin groups remain (see `ROADMAP.md`): `ps`/`kill`/
`wait`/`fg` (job control), and `mount`/`selftest`/`help` (shell-coupled). With
the network commands out, the externalization arc is effectively complete.

## Standalone binaries, Stage 4 (bulk-data increment): `cp`/`mv`/`writeat` externalized

Seventh step of the arc, and the last filesystem commands to leave the shell.
These are the involved ones — two operands and, for `cp`/`writeat`, bulk data
over grant/safecopy — but with `ulib`'s fs client layer already carrying the
read/write primitives, each is a faithful port of its old builtin.

- `ulib` gained the remaining fs helpers: `fs_read_file` (inline read / the
  cheapest existence-and-kind probe), `fs_write_bulk` (create/truncate),
  `fs_write_at` (the offset-write primitive), `fs_mv`, and `parse_u64`
  (relocation-safe, shared by `writeat`).
- `cp` resolves both operands against the cwd, guards against a self-copy
  (streaming truncates the destination first), probes the source exists, then
  streams it one `SAFECOPY_MAX` chunk at a time (`fs_read_bulk` → `fs_write_at`)
  so a file of any size copies.
- `mv` keeps the `mv file dir` convenience (an `fs_list_dir` probe decides
  whether the destination is a directory to move *into*, keeping the basename)
  and the self-move guard, then a single `FSOP_MV`.
- `writeat` joins `argv[3..]` with spaces and writes at the parsed offset via
  `fs_write_at` — interior overwrite in place, past-EOF writes zero-filling the
  gap. It does not create the file.
- The three shell builtins (`cmd_cp`/`cmd_mv`/`cmd_writeat`) and the now-unused
  `fs_mv`/`fs_read_bulk` helpers were removed. Only `write` stays builtin (its
  content is the raw command line, bounded by the input buffer, so it never
  needs argv or the bulk path).

Verified on QEMU (run-image), zero `-d int` aborts: `cp /src.txt /dst.txt`
then `cat /dst.txt` → the copied text; `cp a a` → "source and destination are
the same"; `mv /dst.txt /d` lands `DST.TXT` inside the directory; `mv` rename
then `cat` → the content; `writeat /src.txt 6 AAAAA` → "hello AAAAA" (interior);
`writeat /src.txt 20 END` past EOF → the gap zero-filled then "END"; a missing
source to any of the three → the specific error and exit code 1.

**The whole filesystem command surface now lives in `/bin`** (`ls`/`cat` +
`mkdir`/`rmdir`/`touch`/`rm` + `cp`/`mv`/`writeat`), with only `write`, `cd`,
and `pwd` left in the shell. The arc continues with the non-fs commands
(`ps`/`kill`/`wait`/`ping`/`resolve`/`fetch`/`mount`/`selftest`/`help`). See
`ROADMAP.md`.

## Standalone binaries, Stage 4 (write-command increment): `mkdir`/`rmdir`/`touch`/`rm` externalized

Sixth step of the arc. With the cwd-delivery ABI in place, the four
path-only write commands were the cheapest batch to externalize: each is just
"resolve `argv[1]` against the delivered cwd, send one `FSOP_*`, report the
status." They share a new `ulib::fs_op_path(op, path)` helper (the shape the
shell's old `fs_mkdir`/`fs_rmdir`/`fs_touch`/`fs_rm` had), so each program is
~40 lines of `_start` — argument check, cwd fetch, path resolve, one call.

- `mkdir` → `FSOP_MKDIR`, `rmdir` → `FSOP_RMDIR`, `touch` → `FSOP_TOUCH`,
  `rm` → `FSOP_RM`, staged as `/bin/MKDIR`/`RMDIR`/`TOUCH`/`RM`.
- The four shell builtins (`cmd_mkdir`/`cmd_rmdir`/`cmd_touch`/`cmd_rm`) and
  their now-unused `fs_*` helpers were removed; `fs_write_file`/`fs_mv` (still
  used by `write`/`cp`/`mv`) inherited the shared status-contract doc comment.
- On failure a command prints the specific reason (via `ulib::fs_error`) and
  exits non-zero — the stderr-to-console split holds.

Verified on QEMU (run-image), zero `-d int` aborts: `mkdir /d1` then `ls /`
shows it; `touch /d1/f1` (absolute) and, after `cd /d1`, `touch f2` / `rm f1`
(relative to the delivered cwd) all resolve; every error path is correct with
exit code 1 — `rmdir` on a non-empty dir → "directory not empty", `mkdir` on
an existing one → "already exists", `rm` on a directory → "is a directory",
`rmdir /nope` → "no such file or directory".

Still builtin (they need the shell's own state or move bulk data): `write`,
`writeat`, `cp`, `mv`. The arc continues with those, then the non-fs commands.
See `ROADMAP.md`.

## Standalone binaries, Stage 4 (filesystem increment): a cwd-delivery ABI, and `ls`/`cat` externalized

Fifth step of the arc, and the first filesystem commands to leave the shell.
Externalizing `ls`/`cat` needed the one thing the first increment
(`echo`/`uptime`/`clear`) deliberately dodged: a spawned program has no cwd, so
it can't resolve a relative path or default a bare `ls` to "the current
directory." This adds a **cwd-delivery mechanism**, mirroring the argv ABI, then
moves `ls` and `cat` out.

- **The cwd ABI** (`syscall-abi`): `CWD_STAGE` (50) stages the shell's cwd
  bytes into a kernel buffer before `SPAWN`, exactly as `ARGS_STAGE` does for
  argv; `SPAWN`'s `arg3` now carries the staged cwd length; the kernel copies
  it into a per-slot `CWDS` store (the `MAILBOXES`/`ARGVS` pattern, cleared in
  all three teardown paths); `GET_CWD` (51) lets the child copy it back out
  (`CWD_MAX` = 128). A spawn with no cwd staged yields `/`.
- **`ulib` grew the filesystem client layer** it didn't need before:
  `cwd()`/`GET_CWD`, `resolve`/`concat_path`/`normalize_path` (the shell's own
  path logic, relocation-safe), `fs_call`/`fs_list_dir`/`fs_read_bulk`, and
  `is_fs_error`/`fs_error` — so a command talks to the filesystem server over
  the same IPC the shell uses.
- **`ls` and `cat` became `/bin` programs.** `ls` lists `argv[1]` (or, absent,
  the cwd) via `fs_list_dir`; `cat` streams `argv[1]` in `SAFECOPY_MAX` chunks
  via the grant/safecopy bulk-read path — both resolving against the delivered
  cwd. Their shell builtins (and the now-dead `cmd_ls`/`cmd_cat`/`get_ticks`/
  `LIST_BUFFER_SIZE`) were removed; `cd`/`cp`/`mv` keep `resolve_path` and the
  fs wrappers they still use.

Verified on QEMU (run-image), zero `-d int` aborts: bare `ls` → the root
listing; `cd EFI` then bare `ls` → **EFI's** contents (proving the spawned
program received cwd `/EFI`, not the default); relative `ls ORBS` and
`cat ORBS/INIT.CFG` after `cd EFI` → resolved correctly; absolute
`cat /EFI/ORBS/INIT.CFG` → the file; `ls /bin` → the command binaries;
`cat /nope/missing` → a clean "no such file or directory" and exit code 1; the
remaining builtins unregressed.

The arc continues: the rest of the filesystem commands
(`mkdir`/`rmdir`/`touch`/`rm`/`cp`/`mv`/`writeat`) can now follow the same
cwd+argv pattern, then the non-fs ones (`ps`/`kill`/`wait`/`ping`/…). See
`ROADMAP.md`.

## Standalone binaries, Stage 4 (first increment): `ulib` + echo/uptime/clear externalized

Fourth step of the arc, and the first commands to actually leave the shell. A
new shared userland crate, `ulib`, factors out the boilerplate every command
program repeats — the `svc` wrappers, argv reading (`GET_ARGC`/`GET_ARG`),
output routing (`write_out`/`con_write`/`pipe_out` + end-of-stream), a decimal
formatter, `exit`, and the one `#[panic_handler]`. Then `echo`, `uptime`, and
`clear` became real `/bin` programs (dropping their shell builtins), each just
an `_start` over `ulib`.

Why these three first: they need **neither the filesystem nor the shell's
cwd**, so they externalize cleanly. The filesystem commands
(`ls`/`cat`/`mkdir`/…) resolve paths against the shell's cwd, which a spawned
program doesn't have — externalizing them needs a **cwd-delivery mechanism**
(a per-task cwd, mirroring argv), the next increment.

Because a bare command already resolves via PATH (Stage 2) and runs
foreground/reaped (Stage 3's PATH still holds), dropping the builtins means
`echo`/`uptime`/`clear` now run as `/bin/ECHO`/`/bin/UPTIME`/`/bin/CLEAR` — in
the console, in a `| program` pipe (the builtin-left path spawns the program
and captures it), and in a `> file` redirect, all unchanged from a user's
view.

The tradeoff, documented: an externalized command is unavailable on a boot
without `/bin` (e.g. `make run`'s unmountable FAT16, or real hardware with no
stick) — a bare `echo` there is "unknown command" rather than the builtin it
used to be. A minimal built-in fallback set is a deferred option (see
`ROADMAP.md`).

Verified on QEMU (run-image): `echo hello world` → `hello world` (via
`/bin/ECHO`, task 5, reaped); `uptime` → a real tick count; three invocations
back to back each reaped (no slot exhaustion); `echo … | /EFI/ORBS/UPPER.BIN`
→ uppercased through the pipe; `echo … > /echoout.txt` then `cat` showed the
captured text; `help`/`selftest`/`ls /bin` and the remaining builtins
unregressed; zero `-d int` aborts.

The arc continues: a cwd-delivery mechanism, then the filesystem commands
(`ls`/`cat`/…). See `ROADMAP.md`.

## Standalone binaries, Stage 3: a shell environment

Third step of the arc: the shell gains environment variables and `$VAR`
expansion, and `PATH` becomes a real variable driving command lookup
(replacing Stage 2's `/bin` constant).

- A stack-local env store (`Env` — a fixed 16-entry NAME=VALUE table),
  threaded by `&mut` through `on_byte`/`run_line`/`dispatch_line` like `cwd`,
  since userland has no static mutable state. Initialized with `PATH=/bin`.
- Commands: `env` (list all), `set NAME=VALUE` / `export NAME=VALUE` (set or
  replace), `unset NAME` (remove). Values are a single token (no quoting,
  same limitation as `echo`).
- `$VAR` expansion (`expand_vars`) rewrites the line before dispatch: `$NAME`
  (`[A-Za-z0-9_]+`) becomes the variable's value (nothing if unset), a bare
  `$` is literal. Hand-rolled scalar scan, relocation-safe.
- `run_path_command` reads `PATH` from the env now, so `set PATH=…` changes
  where bare commands are found.
- Shell-local only: env is not exported into child programs yet (that's a
  later, argv-like ABI — deferred).

Verified on QEMU (run-image): `env` shows `PATH=/bin`; `set GREETING=hello` +
`echo $GREETING` → `hello`; `echo pre-$GREETING-post` → `pre-hello-post`;
`echo $MISSING done` → `done` (unset expands empty); `env` lists both vars;
`unset GREETING` then `echo …$GREETING…` → empty; `set PATH=/nowhere` makes
`args` "unknown command", `set PATH=/bin` makes it work again; zero `-d int`
aborts.

Next (last of the arc): externalize the actual commands into `/bin`
(Stage 4). See `ROADMAP.md`.

## Standalone binaries, Stage 2: /bin + PATH lookup

Second step of the arc (Stage 1 gave spawned programs argv): an unknown
command is now looked up as a **program on a PATH** and run by bare name.
Type `args foo bar` and the shell finds `/bin/args`, spawns it with argv
`[args, foo, bar]`, and runs it in the foreground — the first commands that
aren't shell builtins.

- **Makefile**: a new top-level `/bin` directory on the ESP, holding command
  programs named uppercase and extension-less (8.3-legal: `ARGS`), staged
  alongside the existing `\EFI\ORBS\` binaries. (Just `args` for now — the
  standalone commands themselves are Stage 4.)
- **shell**: the unknown-command arm (`dispatch_line`) now calls
  `run_path_command`, which walks `DEFAULT_PATH` (`/bin`, a constant until
  Stage 3's env var), probes `<dir>/<command>` with a one-byte `fs_read_file`,
  and on the first hit spawns it with the whole line as argv. Case is handled
  by fsd's case-insensitive `find`, so a lowercase-typed `args` matches
  `\BIN\ARGS`. Only if no PATH directory has the command is it "unknown
  command".
- **Foreground, not fire-and-forget**: unlike `exec`, a PATH-run command is
  waited for (which also *reaps its slot*) — so running commands back to back
  reuses the slot instead of exhausting the two spawnable slots with zombies
  (the Stage 1 caveat). A `>`/`>>` redirect captures the program's output,
  exactly as `exec … > file` does; Ctrl+C interrupts the wait (the program
  keeps running — see `ps`).

Verified on QEMU (run-image, real FAT32): `args foo bar` → argc=3 with the
args; `args` alone → argc=1; four `args` invocations back to back each ran in
slot 5 and reaped (no slot exhaustion); a lowercase-typed command matched the
uppercase on-disk `/bin/ARGS`; `bogus nonsense` → "unknown command: bogus";
`echo …` and the other builtins unregressed; `args one two > /binout.txt`
then `cat` showed the captured argv; zero `-d int` aborts.

Next in the arc: a shell environment (Stage 3, makes PATH a real env var),
then externalizing the actual commands into `/bin` (Stage 4). See
`ROADMAP.md`.

## Standalone binaries, Stage 1: an argv ABI

First step of the roadmap's "standalone command binaries" arc: give spawned
programs an argument vector. Nothing passed arguments to a spawned program
before — `SPAWN`/`SPAWN_STAGE` carried only the program bytes plus a stdout
target, a new task's GPRs were all zeroed, and `_start()` took nothing — so
`exec /path a b c` ignored `a b c` entirely. This is the foundation the rest
of the arc (a `/bin` directory, PATH lookup, standalone `ls`/`cat`/`echo`)
stands on.

Delivered kernel-side and fetched, the same shape as the per-task stdout
target — so a program's start-up register/stack state is unchanged (`_start`
still takes nothing). The shell stages an argv blob; the kernel keeps it
per-task; the child reads it via new syscalls:

- `ARGS_STAGE` (47): stage the argv blob into a kernel buffer, attached to
  the next `SPAWN` (its new arg2 = the blob length; 0 = no args). Blob
  format: `[argc: u32 LE]` then `[len: u32 LE][bytes]` per arg.
- `GET_ARGC` (48) / `GET_ARG` (49): the child reads its argument count and
  copies each argument out (`NO_ARG` for an out-of-range index).
- A per-slot argv store in `tasks.rs` (the `MAILBOXES` pattern), filled at
  spawn from the staging buffer, cleared on task death alongside the
  mailbox/grant/delegate.

Shell: `spawn_path` gained the argv vector and stages it before `SPAWN`;
`cmd_exec` builds argv from the whole line (`exec prog a b c` → argv
`[prog, a, b, c]`); the pipeline callers pass a single-element argv (just the
program path). A new `args/` program (the ninth userland crate) prints its
argv — the proof.

Verified on QEMU (`run-image`, real FAT32): `exec /EFI/ORBS/ARGS.BIN alpha
beta gamma` printed `argc=4` and `argv[0]=/EFI/ORBS/ARGS.BIN` …
`argv[3]=gamma`; `exec …/ARGS.BIN` alone printed `argc=1`; `exec HELLO.BIN`,
a `echo hi there | UPPER.BIN` pipe (→ `HI THERE`), `selftest`, and the disk
surface all unregressed; zero `-d int` aborts. (Repeated fire-and-forget
`exec` still exhausts the two spawnable slots — a spawned program that exits
is a zombie holding its slot until waited; that's the existing 2-slot/reaping
limit the arc's Stage 0 addresses, not an argv issue.)

Still to come in the arc: `/bin` + PATH lookup (Stage 2), a shell environment
(Stage 3), and externalizing the commands (Stage 4). See `ROADMAP.md`.

## Network stack, Stage 4o: TCP SACK (sender-side selective retransmit)

The last open TCP item. Loss recovery was go-back-N (4h fast retransmit, 4i
RTO both `rewind_to(snd_una)` then resend everything forward). This adds
RFC 2018 SACK on the sender side: negotiate SACK-permitted, parse the peer's
SACK blocks, and on a fast retransmit resend only the missing hole instead
of the whole window.

Scope, decided deliberately: **sender-side only** (the server). The receiver
side (generating SACK blocks) is out of scope here — the server receives
only a tiny request, and the client `fetch` reassembles its response
in-order without buffering out-of-order data, so there's nothing to SACK.

Three pieces: the server's SYN-ACK now advertises SACK-permitted (option
kind 4, NOP-padded); `parse_tcp_in` walks the TCP options for SACK blocks
(kind 5) into `TcpIn`; and on a fast retransmit with SACK blocks present,
`sack_retransmit` resends only `[snd_una, lowest SACK left-edge)` via a new
explicit-sequence send (`send_seg_at`/`retransmit_one`) that leaves the
forward cursor untouched — the peer already holds the SACKed data. No SACK
blocks → the existing go-back-N `rewind_to` fallback.

A real environment limitation, confirmed and documented, not a bug: **QEMU
user-net (SLIRP) doesn't support SACK.** SLIRP terminates the hostfwd TCP
connection with its own minimal stack, whose SYN carries no SACK-permitted,
so the guest's peer never enables SACK and never sends SACK blocks — every
dup-ACK is a plain cumulative ACK. So the end-to-end selective-retransmit
path can't be exercised through user-net (the same class of environment
limit as "SLIRP can't lose packets" and "Parallels' virtio-net is PCI").

Verified on QEMU, given that: SACK-permitted is really advertised (`tcpdump`
shows `mss 1460,sackOK,nop,nop` on the SYN-ACK); the go-back-N fallback
recovers a real injected drop byte-complete (the actual SLIRP path, since
the peer sends no SACK); and — with temporary instrumentation (reverted) —
the parser extracted a hand-built SACK block correctly (`sack_n=1
block=1000:2000`), and a fabricated SACK block drove `sack_retransmit` to
resend **only** the dropped segment (seq 21004:22404) rather than the
go-back-N burst (21004 onward), the pcap confirming the hole-only resend
directly. A clean run streamed byte-complete with sackOK advertised, client
`ping`/`fetch` unregressed; zero `-d int` aborts.

This closes the TCP feature set (handshake, flow control, fast retransmit,
RTO, congestion control, concurrent connections, and now SACK on the
sender). Still coarse: sender-side only (no SACK-block generation on
receive); the selective retransmit handles the first hole per event, bounded
to a few segments (a larger hole finishes via the next dup-ACK round or the
RTO); and end-to-end verification needs a SACK-speaking peer (not available
through SLIRP).

## Network stack, Stage 4n: TCP congestion control (Reno)

The send window was bounded only by the peer's advertised flow-control
window. This adds a congestion window (`cwnd`) — TCP Reno — so the send rate
is `min(cwnd, peer window)`: it ramps up gently on a fresh connection and
backs off on loss.

Per-connection `cwnd`/`ssthresh` (bytes): `cwnd` starts at `INIT_CWND`
(4·MSS) and grows on each new ACK — by up to a segment per ACK in slow start
(cwnd < ssthresh, ~doubling per RTT), by ~MSS²/cwnd per ACK in congestion
avoidance (~one segment per RTT) — capped at the 16-bit window ceiling (no
window scaling negotiated). Loss cuts it: a fast retransmit (3 dup-ACKs)
halves cwnd to ssthresh (multiplicative decrease); an RTO drops cwnd to one
segment (back to slow start), the stronger response to the stronger loss
signal. All wired into the existing send-window computation and the
already-proven fast-retransmit / RTO branches — no new state machine.

Verified on QEMU with temporary instrumentation (reverted): a 60 KB download
showed textbook Reno in the cwnd log — slow-start growth 5601 → 26604 (+MSS
per ACK), then an injected drop (fast retransmit enabled) halved it to
ssthresh = 13302, after which congestion avoidance grew it ~+146/ACK
(MSS²/cwnd, the additive-increase phase, distinct from slow-start's +1400) —
the file downloading byte-complete throughout. The pcap showed the initial
burst metered by cwnd (≈4 segments) rather than the whole peer window. A
clean run streamed byte-complete with client `ping`/`fetch` unregressed;
zero `-d int` aborts.

On lossless SLIRP the reduction paths need injected loss to exercise (cwnd
otherwise just ramps to the peer window and stays); the visible everyday
effect is the slow-start ramp at the start of a transfer. Still QEMU-only;
this is Reno (no fast-recovery inflation, and go-back-N retransmit is
unchanged — SACK stays the one open TCP item).

## Network stack, Stage 4m: HTTP 405 for unsupported methods

The server treated every request like a GET (it only distinguished HEAD). A
request with any other method (POST, DELETE, …) now gets a proper `405
Method Not Allowed` with the `Allow: GET, HEAD` header RFC 7231 requires.
Pure `netd`, one check: `start_response` rejects anything but GET/HEAD up
front — before touching the path, so an unsupported method never reaches
`fsd` — reusing the same fixed-response prefix mechanism as 404/503.

Verified on QEMU: `curl -X POST /` and `curl -X DELETE /file` → `405 Method
Not Allowed` + `Allow: GET, HEAD` + a plain-text body; `GET` (200, correct
Content-Type/Content-Length) and `HEAD` (200 headers, no body) unregressed;
zero `-d int` aborts.

## Network stack, Stage 4l: RTT-estimated RTO

The retransmit timeout (Stage 4i) used a fixed 1 s base. This makes it
adaptive: an RFC 6298 estimator (`TcpConn`/`rtt_update`) measures each
connection's round-trip time and derives the RTO from a smoothed SRTT and
its variation (RTTVAR), replacing the fixed base — a fast peer gets a fast
RTO, a slow one a patient one.

Meaningful RTT estimation needs a finer clock than netd's `now()` (the 20 ms
preemption tick — a fetch RTT of tens of ms is 1–2 of those). A new kernel
syscall, `MONOTONIC_US` (46), exposes the ARM generic timer's free-running
counter as microseconds since boot (overflow-safe: whole seconds plus the
sub-second remainder, not a naive `ticks * 1_000_000` that overflows a u64
in days). Pure system-register reads, not gated — a monotonic clock is a
harmless read for any task.

The estimator, per RFC 6298: the first sample R sets SRTT = R, RTTVAR = R/2;
later samples fold in RTTVAR = ¾·RTTVAR + ¼·|SRTT−R|, SRTT = ⅞·SRTT + ⅛·R;
then RTO = SRTT + max(G, 4·RTTVAR), converted to `now()` ticks and clamped
to [200 ms, 2 s] (the floor matches the `NET_WAIT` poll so a minimum-RTO
timer fires at the next poll; the ceiling stays under the supervisor's
~2.5 s wedge threshold). `RTO_INIT_TICKS` (~1 s, the RFC's initial value) is
used until the first sample. `service_rto` arms the timer with this
per-connection estimate instead of a fixed base.

One RTT sample is timed at a time (Karn's algorithm): a sample starts when
genuinely new data is sent (tracked via a send high-water mark `snd_max`, so
a retransmit is never timed), completes when its end sequence is acked, and
is invalidated by any retransmit (`rewind_to` clears it — the ACK would be
ambiguous). The exponential backoff on repeated firings is unchanged.

Verified on QEMU with temporary instrumentation (reverted): the server's RTT
samples logged real values with correct RFC-6298 first-sample maths (srtt =
rtt, rttvar = rtt/2) and an adaptive RTO (10 and 47–49 ticks, not the fixed
50); loss recovery via the adaptive RTO was confirmed by injecting one
dropped segment with fast retransmit disabled — the file still downloaded
complete (59968 bytes), so the RTO fired, resent from `snd_una`, and
recovered. A clean run (no injection) streamed the file byte-complete with
no spurious retransmits, and client `ping`/`fetch` worked; zero `-d int`
aborts throughout.

A documented characteristic, not a bug: netd is single-threaded and
processes a segment's ACK only after pumping a window, so a busy transfer's
measured RTT includes netd's own send latency (~300 ms for a 60 KB file over
SLIRP, vs ~9 ms for a tiny one). This *over*-estimates the RTO, which is the
safe direction (a too-short RTO would retransmit spuriously) — it is not
pure wire RTT. Still QEMU-only (the whole stack is); the client `fetch` path
uses its own fixed deadlines, not the estimator (only the server has a
persistent per-connection RTO).

## Network stack, Stage 4k: IRQ-driven NIC receive

The NIC was the last driver still polled — `netd` woke on the timer tick's
wake-check (`net_has_frame()`), so a delivered frame waited up to one tick
(20 ms) to be noticed. This wires the virtio-net receive queue's interrupt
through the GIC so a frame wakes `netd` immediately. The tick-poll stays as
a fallback, so the interrupt is a latency optimization, not a correctness
dependency: a missed IRQ degrades to ≤1 tick of delay, never a lost frame.

The NIC's interrupt is a GIC **SPI**, and neither GIC backend routed SPIs
before — both only ever enabled the timer PPI. `gicv2::enable_interrupt`
now also sets `GICD_ITARGETSR` for an SPI (route it to CPU 0; an untargeted
SPI is delivered nowhere); `gicv3::enable_interrupt` gains a distributor
path for SPIs (`GICD_ISENABLER` + `GICD_IROUTER` affinity routing + Group 1
in `GICD_IGROUPR`, versus the redistributor path a PPI uses). The
slot→INTID mapping (QEMU `virt`: virtio-mmio slot *i* → SPI 16+*i* → GIC
INTID 48+*i*) was confirmed via a devicetree dump, like the transport
addresses themselves.

`virtio_net::init` suppresses *transmit* interrupts
(`VIRTQ_AVAIL_F_NO_INTERRUPT` on the TX ring — `send_frame` polls), so the
device's single interrupt line only ever means "a receive frame arrived"
and the handler needn't disambiguate queues. `rust_irq_handler` acks the
device (`InterruptStatus` → `InterruptACK`, required or the device won't
raise the next one) and calls a new `tasks::on_net_irq`, which wakes the
`NetInput`-blocked server and switches to it immediately — the same
frame-overwrite contract as `on_tick`. `netd` drains all frames and
re-posts buffers itself, as before. Enabled only when a NIC was actually
installed (QEMU only, behind `virtio_mmio_probe_safe`); the no-NIC path is
untouched.

Verified on QEMU, both GIC versions, with temporary IRQ instrumentation
(reverted): under default **GICv2**, the receive IRQ fired for every
inbound frame — 2 per `ping` (ARP + ICMP reply), 2 per `resolve`, 7 for a
`fetch` — with `ping`/`resolve`/`fetch` all working, `uptime` advancing
(the timer PPI coexists with the NIC SPI), and zero `-d int` aborts; under
forced **GICv3** (`-machine virt,gic-version=3`), the same, via the
distributor SPI path. A no-NIC boot (`selftest`/`ls`/`uptime`) was
byte-unchanged with no interrupt enabled. Still QEMU-only (Parallels'
virtio-net is PCI, an unsupported transport); receive is now
interrupt-driven, transmit still polls.

## Network stack, Stage 4j: concurrent TCP connections

The server handled one connection at a time — a second peer's SYN *replaced*
the first, so a browser (several connections per page) or multiple clients
couldn't be served together. This multiplexes up to `MAX_CONNS` (4)
connections, keyed by peer IP+port.

The single `Option<TcpConn>` became `[Option<TcpConn>; MAX_CONNS]`;
`handle_tcp` is now a router (a SYN opens a connection in a free slot —
dropped if all busy, the peer retransmits — every other segment dispatched by
`find_conn` to its connection's state machine, extracted into
`handle_conn_segment`). `serve()` services the RTO and pumps *each* active
connection per wake. Each connection's flow control / fast retransmit / RTO
were already per-`TcpConn`, so this was purely routing + a per-connection
loop.

A guard-page overflow surfaced — and which half overflowed is the point: the
concurrent *streaming* path was fine (4 concurrent 60 KB streams, zero
faults), but a *client* op (`fetch`'s ~5 KB of TCP/DNS buffers) nesting on
top of 4 `TcpConn`s (~2.3 KB each) on `serve()`'s frame overflowed 24 KB.
`STACK_PAGES` grew 6→8 (24→32 KB/region); netd is by far the most
stack-hungry program (4 connections + a full TCP client).

Verified on QEMU: 4 concurrent small fetches all correct; 4 concurrent 60 KB
`SH.BIN` streams all byte-identical (~1 s); a single connection still works;
client net ops, disk, a pipe, `exec`, selftest unregressed; zero aborts, zero
restarts, zero EL0 faults. Still coarse: 4 connections max, a SYN with no
free slot is dropped, round-robin servicing, QEMU-only.

## FAT32 long filename (LFN) read support

The oldest FAT32 limitation, closed on the read side — surfaced by real use:
serving `index.html`. A 4-char extension can't be an 8.3 short name, so a
formatter writes a long filename (LFN) entry plus a mangled alias
(`INDEX~1.HTM`), and `fat32.rs` (in `fsd`) only saw the alias. Now long names
are **read, listed, and matched** by their true names: the web server serves
`/index.html` (correct `text/html` type) and directory listings show real
names.

`walk_dir_with_location` accumulates the run of LFN entries preceding each
short entry — 13 UTF-16 chars each, in reverse order, placed by sequence
number (order-independent), reconstructed to ASCII. The correctness piece:
the long name is used only if its checksum (byte 13, over the short 8.3 name)
matches the short entry, so an orphaned LFN run (deleted file, reused slot)
can't attach the wrong name. `DirEntry.name` grew 12→255 bytes; `name()`
returns the effective name, so `find`/`list_dir` get long names for free.

Read-only: the guest still can't *create* a long-named file (`make_short_name`
is 8.3-only), and deleting one leaves its LFN entries orphaned (harmless —
the checksum guard prevents mis-association). Both are documented follow-ups.

Verified on QEMU against `index.html`, a 21-char name (2 LFN entries), and a
long name in a subdirectory (all written by macOS): served by the web server
and read via the shell (`ls`/`cat`/`cd`, nested). 8.3 files unaffected; the
full write path unregressed; selftest, zero `-d int` aborts.

## Network stack, Stage 4i: TCP retransmit timeout (RTO)

Fast retransmit (4h) recovers a loss only while data keeps flowing (the
peer's dup-ACKs drive it). When the peer goes **silent** — the last segments
of a burst lost, or all its ACKs lost — no frames arrive and it never fires.
RTO is the timer-based fallback.

**Kernel:** `NET_WAIT` now takes a timeout. It used to wake only on a frame
or a message — useless for a timer that must fire when nothing arrives.
`WaitReason::NetInput` gained a `deadline`; the tick wake-check wakes the task
once it passes even with no input. The syscall reads `arg0` as a ms timeout.

**netd:** a per-connection RTO timer (`service_rto`, once per wake) — armed
while data is unacked, restarted (backoff reset) on ACK progress, and on
expiry (only reached when the peer is silent, since dup-ACKs would fire fast
retransmit first) resends from `snd_una` (go-back-N via `rewind_to`) with
exponential backoff (1 s base, capped) and a give-up (RST + close) after 5
tries. `serve()` uses a 200 ms `NET_WAIT` timeout while data is unacked so
netd wakes to check the timer during silence.

Verified on QEMU by temporarily disabling fast retransmit and injecting one
drop (reverted), so only the RTO could recover: a 256 KB transfer took ~6.7 s
(vs ~5 s — the RTO wait) and completed byte-identical, the timer firing once —
exercising the `NET_WAIT` timeout (netd woke during silence), `service_rto`,
and the resend. The normal lossless path is unaffected (the timer never fires
spuriously — `snd_una` advances every check): 256 KB byte-identical at normal
speed. Client net ops, disk, a pipe, selftest unregressed; zero aborts, zero
restarts. Still coarse: fixed 1 s RTO (no RTT estimation), go-back-N (not
SACK), give-up path unexercised, one connection.

## Network stack, Stage 4h: TCP fast retransmit

The server's first loss recovery. A lost segment used to stall the transfer
forever (`snd_una` never advanced past the gap) — fine on SLIRP's lossless
loopback, broken on a real network. This adds **fast retransmit**: three
duplicate ACKs at `snd_una` (the peer re-acking the last in-order byte for
each out-of-order segment past a gap) trigger a **go-back-N** resend from
`snd_una`. Driven by incoming frames — no timer, no kernel change.

`TcpConn` tracks `dup_acks` and `last_rexmit_una` (so leftover dup-ACKs don't
double-retransmit the same gap); `rewind_to(seq)` repositions the send cursor
(the response is a fixed `[prefix][file body][FIN]` stream from `SERVER_ISN+1`,
so a seq maps back to a prefix/file offset), and `pump_send` resends.

A real bug found by testing (an injected drop, since SLIRP can't lose
packets): the first cut recovered the gap but stalled at ~86 KB — a buffering
receiver acks *past* the rewound `snd_nxt` once the gap is filled, leaving
`snd_una > snd_nxt` so the window wraps to look permanently full. Fixed by
keeping `snd_nxt >= snd_una` (fast-forward the cursor when an ACK moves past
it).

Confirmed on QEMU with the drop injection: a 256 KB file that would stall now
streams byte-identical at normal speed; the pcap shows textbook go-back-N
(segments climb to the window edge, jump back to the gap sequence, re-climb).
The normal lossless path is unaffected (retransmit code dormant without
dup-ACKs); shell + client net ops + selftest unregressed; zero aborts, zero
restarts. Still coarse: fast retransmit only (no timer-based RTO for a silent
peer — needs a `NET_WAIT` timeout), go-back-N (not selective/SACK), one
connection.

## Network stack, Stage 4g: HTTP HEAD

A `HEAD` request now returns exactly the headers a `GET` would (including
`Content-Type`/`Content-Length` for a file) with no body. Small, self-
contained, and correct for every response kind: `start_response` builds the
response as usual, then for a HEAD trims the prefix to the header block
(through the first `\r\n\r\n` — present in the file 200, the directory
listing, and the 404/503) and streams no file body. `is_head()` matches
`"HEAD "` (a non-GET/HEAD method is still served like a GET — no 405 yet).

Confirmed on QEMU with a raw client: `HEAD /EFI/ORBS/INIT.CFG` → 200,
Content-Length 16, 0-byte body (headers byte-identical to the GET, which
still returns its 16-byte body); `HEAD /EFI/ORBS` → text/html, 0-byte body;
`HEAD /nope` → 404, 0-byte body. Shell + client net ops + selftest
unregressed; zero aborts, zero restarts.

## Network stack, Stage 4f: a browsable directory listing

A `GET` whose path resolves to a directory (including `/`) now returns a
generated HTML index of its entries, each a link — so the guest's filesystem
is browsable in a browser: `/` → `EFI/` → `ORBS/` → `INIT.CFG`, click through
and open files. Pure `netd`, no kernel/capability change.

`start_response` distinguishes file / directory / neither: stat the path
(`FSOP_READ_FILE`) → a file is served with headers as before; else (not a
no-fs/no-server case) try `list_dir` (`FSOP_LIST_DIR`) → a directory is
rendered as an index; else 404 (no-fs/no-server → 503). `/` lists the root
now (the old fixed landing page is gone). The two fsd calls were unified into
one `fsd_call` helper; `build_listing` turns fsd's newline-separated entries
(dirs suffixed `/`) into `<li><a href=…>` links resolved against the request
path (`.` filtered, `..` kept for parent nav). `PREFIX_MAX` 512→2048 to hold
a listing.

Confirmed on QEMU: `GET /` → `EFI/`; `GET /EFI` → `../ ORBS/ BOOT/`;
`GET /EFI/ORBS` → all the `.BIN` files + `INIT.CFG`, each linked;
`GET /EFI/BOOT` → `BOOTAA64.EFI`; files still serve with Content-Type/Length;
404 for a missing path; hrefs correct at every level. Shell + client net ops
+ selftest unregressed; zero aborts, zero restarts. Still coarse: capped by
fsd's ~512-byte inline listing (big dirs truncate), names+links only (no
sizes/timestamps/sorting), no Content-Length on the listing.

## Network stack, Stage 4e: proper HTTP response headers (Content-Type + Content-Length)

A small polish over the file server, which sent every file as
`application/octet-stream` with no length (so browsers downloaded instead of
rendering, and clients relied on connection-close to find the end). Pure
`netd` — no kernel/capability change.

`start_response` now *stats* the file (one `FSOP_READ_FILE`, whose status is
the real size — `want=1`, the smallest fsd accepts) instead of a probe read:
that both checks existence and gives the size for `Content-Length`.
`content_type()` maps the path extension (case-insensitive) to a MIME type
(html/htm, txt/cfg/md/log, css, js, json, png, jpg/jpeg, gif; else
octet-stream). `build_200_header()` formats the 200 with both headers
(hand-rolled `u64_decimal`); `TcpConn.prefix` became an owned buffer so the
header can be built per-request.

Confirmed on QEMU (`curl -i`): `.cfg`→text/plain len 16, `.htm`→text/html
len 63 (renders), `.bin`→octet-stream len 59968, a 256KB file→Content-Length
262144 with a byte-identical streamed body, 404 for a missing path. (A
`.html` name — 4-char extension — 404s because it isn't a valid FAT 8.3 name
and fsd has no LFN support; not a bug, the documented limitation. `.htm`
works.) Shell + client net ops unregressed; zero aborts, zero restarts.

## Network stack, Stage 4d: TCP send-side flow control (stream files of any size)

Stage 4c capped a served file at ~16 KB because it blasted the whole body at
once — fine only if it fits the peer's window. This adds real **send-side
flow control**: the server never lets unacknowledged data (`snd_nxt -
snd_una`) exceed the peer's advertised window, and streams the body *paced by
the peer's ACKs*, so a file of any size flows. The cap is gone.

The TCP server is stateful across event-loop wakes now: `TcpConn` tracks
`snd_una` (advanced by ACKs), the peer's `window`, and the in-progress
response (a fixed prefix, then a file body streamed from `fsd` by rising
offset). `handle_tcp` updates `snd_una`/`window` per segment but no longer
sends inline; `pump_send` sends one window-bounded segment and `serve()`
loops pump + a mailbox drain, flushing a full window per wake then blocking
in `NET_WAIT` for the next ACK.

**The per-segment mailbox drain is the subtle, load-bearing part.** A large
transfer is many slow `fsd` reads (each chunk = an IPC round trip + a
virtio-blk read, tens of ms under TCG), so netd is busy for seconds — and
the supervisor's ~160 ms health-ping would judge it wedged and **restart it
mid-transfer** (losing the connection state; observed directly as a
truncated download). Draining the mailbox — acking the ping — after *every
segment* keeps the worst ack latency to one segment. Bursts of 16 and 48
each occasionally overran the timeout under TCG; per-segment draining removes
the race at negligible cost.

A real stack overflow surfaced too: the extra frame tipped netd's client-op
path (already nesting 1600/2048-byte buffers near the 16 KB edge) into its
**guard page** — a clean contained fault, exactly what the guard is for.
`STACK_PAGES` grew 4→6 (16→24 KB/region); netd is the most stack-hungry
program.

Confirmed on QEMU: a 256 KB file streams byte-identical three times in a
row, zero restarts/faults, plus 60 KB `SH.BIN`, the small responses, and a
full shell+disk+client-net regression — zero `-d int` aborts. Throughput is
disk-bound (~55 KB/s under TCG), not a TCP-layer limit. Still coarse: no
retransmission, no congestion control, one connection, QEMU-only.

## Network stack, Stage 4c: a static-file HTTP server (netd serves files from fsd)

Stage 4b's server answered every request with one fixed page. This makes it
real: it parses the request-target path and streams that file from the
filesystem server over TCP — `curl localhost:5555/EFI/ORBS/INIT.CFG` returns
the file's actual bytes. The guest serves its own filesystem.

**The interesting part is the cross-server flow, not the parsing:** `netd`
becomes `fsd`'s **first non-shell client**. A request arrives at `netd` over
TCP → `netd` `MSG_CALL`s `fsd` to read the file → `netd` streams it back —
two userland servers cooperating on one external request, the driver-isolation
design paying off. One visible capability change makes it legal: `netd`'s
send-mask (`caps_for_slot`) gains `TO_FSD`. The read reuses the shell's exact
grant/safecopy `FSOP_READ_BULK` path (`cat`'s), ported into `netd`.

`serve_http` serves a landing page for `/`, else probes the file (so a 404
replaces the 200 header rather than following it) and streams a 200 header
plus the body in `SERVE_CHUNK` (1400)-byte segments (one `FSOP_READ_BULK`
each), advancing `snd_nxt`; 404 for a missing file, 503 for no filesystem.
Bounded at `MAX_SERVE` (~16 KB) — no flow control yet, so the body must fit
the peer's window; larger files truncate.

Confirmed on QEMU (`make run-image-server`, zero `-d int` aborts): `curl /`
→ the page; `curl /EFI/ORBS/INIT.CFG` → HTTP 200 + the real file content;
`curl /nope` → 404; `curl /EFI/ORBS/SH.BIN` (72 KB) → the first 16800 bytes,
**byte-identical** to the real file, over 12 body segments + a header (the
multi-segment path). Shell disk commands, `selftest`, and client net ops
unregressed. Still coarse: the ~16 KB cap, no `Content-Length`, one
connection, no directory listing, QEMU-only.

## Network stack, Stage 4b: an async-receive event loop, and a TCP HTTP server

The guest **answers** the network now, not just initiates. Stage 4a's gap
was that `netd` was client-only — it blocked on `MSG_RECV`, so nothing
watched the wire between requests, and a task can't block on IPC *and* poll
for frames at once. This adds the missing async-receive primitive (the
poll/select gap flagged since Stage 2) and a TCP HTTP server you can `curl`
from the host.

**Kernel (a minimal poll/select):** `virtio_net::has_frame()` peeks the RX
used-ring without consuming; `NET_WAIT` (syscall 45, gated to `CAP_NET`)
blocks the caller until either a frame or a message is pending, then returns
(the caller drains both itself). `tasks.rs` gained `WaitReason::NetInput`
(wakes on frame-or-message, consuming neither) and a `send_message` wake so
client calls to `netd` still land sub-tick.

**`netd`:** `serve()` is an event loop now — block in `NET_WAIT`, drain
client requests (`ping`/`resolve`/`fetch`, unchanged) *and* incoming frames.
Frames feed an ARP responder (answers requests for our IP) and a minimal
TCP server on port 80 (SYN → SYN-ACK, request → a fixed HTML page + FIN,
then acks the peer's FIN and closes). One connection at a time, state on
`serve()`'s stack (no static mutable state in userland). `build_tcp` split
into `build_tcp_generic` + client/server port wrappers.

Confirmed on QEMU (`make run-image-server`, SLIRP hostfwd tcp::5555→:80):
host `curl http://localhost:5555/` → `HTTP/1.0 200 OK` + the page, three
connections in a row; the pcap showed a textbook SYN/SYN-ACK/GET/200/
FIN/FIN-ACK exchange. Client ops (`ping`→reply, `resolve`→real DNS,
`fetch`→Example Domain) and the full disk/selftest/pipe surface unregressed;
zero `-d int` aborts. Still coarse: one fixed page, one connection at a
time, no retransmission/congestion control, QEMU-only.

## Network stack, Stage 4a: a client TCP, and a `fetch` command (real HTTP)

The stack's first **TCP**: `fetch <hostname>` opens a client TCP connection
on port 80, sends a minimal HTTP GET, and prints the response — a from-scratch
microkernel fetching a real web page over hand-rolled TCP. Two calls confirmed
with the user first (TCP was the roadmap's "separately scoped" milestone):
**hand-roll** (not `smoltcp`) and **minimal client scope** (active-open only).
**No kernel changes** — `netd` uses the Stage 2 `NET_*` syscalls.

`fetch` chains the whole stack: `netd`'s `NETOP_FETCH` resolves the hostname
(reusing `resolve_ip`), picks the next hop (a minimal default route —
on-subnet → target, else the gateway; the first time off-subnet routing
mattered), ARP-resolves it, and runs a hand-rolled client TCP: `build_tcp`/
`parse_tcp` (with the **TCP checksum over the IPv4 pseudo-header**), and
`tcp_get` — the SYN(+MSS)/SYN-ACK/ACK handshake, the HTTP request, in-order
response reassembly (ACKing each segment), and a clean four-way FIN teardown.
The request carries a Host header (name-based vhosts) and `Connection: close`.
Tight timeouts keep the busy-polling fetch under the supervisor wedge
threshold. The shell's `fetch <hostname>` prints the response (truncated to
one IPC reply, with the full length reported).

Confirmed on QEMU (`make run-image-net`), zero `-d int` aborts, cross-checked
with `tcpdump`: `fetch example.com` → `HTTP/1.1 200 OK` + the real Example
Domain HTML. The pcap showed a complete, correct TCP conversation (SYN /
SYN-ACK `ack=ISN+1` / ACK / GET / 200 / FINs — a clean four-way close), all
checksums accepted. `ping`/`resolve` still work, no supervisor restart. Still
coarse: client active-open only (no `listen`), one connection, no
retransmission, response capped at one reply.

## Network stack, Stage 3: UDP, and a `resolve` command (real DNS)

The stack's first UDP application: `resolve <hostname>` does a **DNS A-record
query over UDP** and prints the resolved IPv4. Builds entirely on Stage 2's
`netd`/`NETOP` plumbing — **no kernel changes** (the `NET_*` syscalls already
move opaque frames; UDP is just a different payload), the payoff of the
driver/protocol split.

`netd` gained a `NETOP_RESOLVE` handler (request = op + hostname; reply =
status + packed IPv4): ARP-resolve the user-net DNS server (`10.0.2.3`),
encode a DNS query (header + hand-rolled QNAME labels), wrap it in
UDP → IPv4 → Ethernet (IP checksum computed, UDP checksum 0 — optional on
IPv4), send, and poll for the response; a hand-rolled DNS parser walks the
answer records (**handling name-compression pointers**) and returns the first
A record, mapping no-answer to `NXDOMAIN` and no-response to `TIMEOUT`. The
shell's `resolve <hostname>` command packs the name into a `MSG_CALL` and
prints `<host> is a.b.c.d`.

Confirmed on QEMU (`make run-image-net`), zero `-d int` aborts, cross-checked
with `tcpdump` — and it resolves **real hostnames** via SLIRP's DNS proxy:
`resolve example.com` → `172.66.147.243`, `resolve one.one.one.one` →
`1.0.0.1`, `resolve nope.invalidtld` → `could not resolve` (`NXDomain`). The
pcap decoded our query as `10.0.2.15.32768 > 10.0.2.3.53: … A? example.com.`;
multi-A responses parsed correctly. `ping` still works, no supervisor
restart. Still coarse: A records only, fixed DNS server, guest-initiated
only. TCP is Stage 4.

## Network stack, Stage 2: the protocol stack moves to userland (`netd`), and a `ping` command

Networking moves out of the EL1 kernel the same way `fsd` and `cond` did: the
kernel keeps only the DMA-owning virtio-net driver (no IOMMU), reached by one
task through gated syscalls, and the whole protocol stack (ARP/IPv4/ICMP)
lives in a new userland server, `netd`. It ends with a real `ping <ip>` at
the shell. Two staged commits.

**2a - a fourth protected task slot + gated `NET_*` syscalls.** `netd` is
`NET_TASK` (slot 4), the fourth boot-loaded, supervised, protected server -
inserting it shifted the spawnable slots to {5,6} (`NUM_TASKS` 6→7, the
`exit`/`kill`/`wait` protections to `<= 4`, a `CAP_NET` arm in
`caps_for_slot`, seven static arrays each +1), the same shape as when `cond`
was inserted at slot 3, regression-tested hard afterward. `NET_SEND` (42) /
`NET_RECV` (43) / `NET_MAC` (44) operate on a kernel-held `NetCell` gated to
`CAP_NET` (`netd` alone), the `BLOCK_*` → fsd pattern; `init_net` installs the
NIC instead of probing it. `netd` proved the userland NIC path with an ARP
round-trip from EL0. A subtlety: a supervised server must *reply* to every
message or the health-ping restarts it, so `netd`'s loop replies with a
status u64 - which acks the ping.

**2b - real ARP + IPv4 + ICMP + `ping`.** `netd` gained a `NETOP_PING` handler
(the `FSOP_*` shape): ARP-resolve the target, build an ICMP echo request in an
IPv4 packet in an Ethernet frame with correct IP/ICMP checksums, send it, poll
for the matching reply. Hand-rolled fixed-buffer (the checksum, the frame
builders, the reply matcher), no crates. Short timeouts (ARP ~500ms, ICMP
~1s) keep an unreachable ping under the supervisor's wedge threshold. The
shell's `ping <a.b.c.d>` parses the quad byte-by-byte (no `str::split`, PIE
relocation safety), `MSG_CALL`s `netd`, maps the status to a message.
**Scope: guest-initiated ping only** - answering a host's ping needs an async
receive loop (the poll/select gap), deliberately deferred.

Confirmed on QEMU (`make run-image-net`), zero `-d int` aborts, cross-checked
with `tcpdump` of the pcap: `ping 10.0.2.2`/`10.0.2.3` → `reply from ...`,
`ping 10.0.2.99` → `unreachable (no ARP reply)`; the pcap showed valid ARP
and ICMP echo request/reply (`id 0x4f42`, checksums validated) for the
reachable hosts. The renumber left everything working (`selftest`, disk
surface, `exec` → slot 5, pipe → slot 6, `ps` shows netd in slot 4), no
supervisor restart. See `docs/ROADMAP.md`. UDP is Stage 3, TCP Stage 4.

## Network stack, Stage 1: a virtio-net driver, and the first frames this kernel has sent

The first networking this project has ever had. Stage 1 of the network-stack
arc (`docs/ROADMAP.md`): the **kernel-side virtio-net driver only** - the
DMA-owning half that, per the no-IOMMU DMA constraint, must stay in the
trusted EL1 kernel (a device can DMA anywhere without an IOMMU, so the
ring/buffer owner can't be an untrusted EL0 task - the same rule that keeps
virtio-blk in the kernel). The protocol stack (ARP/IP/ICMP/UDP/TCP) is a
later stage's userland `netd` server; this driver just moves opaque frames.

`kernel/src/virtio_net.rs` reuses `virtio_mmio.rs`'s transport and the block
driver's static-virtqueue + poll-the-used-ring shape (no IRQ). Two real
differences from virtio-blk, both handled: **two virtqueues** (a receiveq
with pre-posted buffers drained incrementally by `poll_frame`, a transmitq
used one-at-a-time by `send_frame`), and a **12-byte `virtio_net_hdr`** on
every frame (`VIRTIO_F_VERSION_1`; `MRG_RXBUF` deliberately not negotiated,
so one buffer per frame). Negotiation spans both feature words
(`VIRTIO_NET_F_MAC` low, `VIRTIO_F_VERSION_1` high); the MAC is read from
config space; TX completion polls a **real wall-clock deadline** off the
generic timer (the xHCI iteration-count lesson).

`main.rs::init_net` is the end-to-end proof (modeled on `init_storage`):
discover + init, log the MAC, then send a **broadcast ARP request** for the
QEMU user-net gateway and decode the reply - proving transmit *and* receive.
Gated behind `virtio_mmio_probe_safe` like storage, so **Stage 1 is QEMU-only
by design** (the scan crashes real Parallels, which exposes virtio-net over
PCI anyway - a transport this project doesn't have). Silent when no NIC is
attached, so plain `make run`/`run-image` are unperturbed.

Confirmed on QEMU **two ways** (a new `make run-net` target attaches the NIC
over virtio-mmio with QEMU user-net + an `-object filter-dump` pcap): the
kernel logs `virtio-net ARP reply - 10.0.2.2 is at 52:55:0a:00:02:02`, and
`net.pcap` decoded independently with `tcpdump` shows the ARP request out and
the reply in - TX and RX confirmed by a source outside the kernel's own
output. Regression: plain `make run` boots normally, `init_net` silent, zero
`-d int` aborts. Still just the driver: no protocol stack, no `NET_*`
syscalls yet (those land with `netd`, Stage 2), polled not interrupt-driven,
QEMU-only. See `docs/ROADMAP.md`.

## FAT32 interior / random-access writes (`write_at` past EOF) - and a `writeat` builtin

`fat32::write_at` refused any offset past the current end of file
(`Error::InvalidOffset`) - a sparse gap FAT32 can't represent - so it only
did append and sequential-overwrite, which is all `cp` streaming and `>>`
append ever needed. This lifts that: a true **random-access write** at any
offset, zero-filling the gap when the offset is past EOF. The frontier item
the roadmap named next (concrete, unblocked, self-contained - entirely in the
fsd server's `fat32.rs` plus its `FSOP_*` layer, no kernel/scheduler/MMU
risk).

**A finding that shaped the scope: most of "interior writes" already
existed.** `write_at`'s per-sector loop already RMW'd a partial sector
overlapping existing content, so an *interior* overwrite (offset ≤ old_size)
was already coded - it just had **no caller** (`cp`/`>>` are sequential/append
only). And `FSOP_WRITE_AT` (op 13) + the shell's `fs_write_at` wrapper already
existed. The real gaps were exactly two: the `offset > old_size` refusal, and
no user-facing way to invoke an arbitrary-offset write. No new syscall or FSOP
op needed.

**The zero-fill, by generalizing the existing loop.** When `offset > old_size`
the gap `[old_size, offset)` must become **real zero bytes on disk** (FAT32
has no sparse representation, and `extend_chain`'s fresh clusters aren't
zeroed - so without this the gap is garbage, the correctness crux). The
per-sector loop now runs one unified pass over
`[min(old_size, offset), offset + len)`, building each sector from zeros
(positions before `offset`) and data (from `offset`). The boundary sector
straddling `old_size` and the same-sector-gap case both fall out of the
existing RMW branch with no special-casing, and it's byte-identical for the
offset-within-file paths (so `cp`/`>>` don't regress). A `MAX_GAP_FILL`
(1 MiB) cap keeps a fat-fingered offset from zero-filling the volume
(`Error::InvalidOffset`, mapped to `FS_ERR_IO`).

**The consumer:** a `writeat <file> <offset> <text...>` shell builtin - a
random-access write, in place, exercising both the previously-unreachable
interior-overwrite path and the new past-EOF zero-fill. Unlike `write` (full
replace) it leaves the bytes outside the window intact and does not create
the file (it must already exist).

**Confirmed on QEMU (real FAT32), zero `-d int` aborts, with the gap bytes
verified as real `0x00` by hex-inspecting the raw serial log on the host:**
interior overwrite (`AAAXYAAAAA`), append, past-EOF single-sector gap (5
bytes all zero) and **multi-sector gap** (a 1195-byte gap read back all
`0x00` - exercising freshly `extend_chain`'d clusters), the error cases
(nonexistent file, 1 MiB cap), **reboot persistence** (gap zeros + interior
content survive a fresh boot), and FAT16 degradation (shared no-filesystem
message; `help` lists `writeat`). Real-Parallels confirmation pending (the
fat32 path is only reachable there via a mounted USB stick, reads-only by
policy). See `docs/shell-commands.md`.

## Runtime capability delegation - relay-free program-to-program pipes

The IPC send-mask (who-may-call-whom) was a **pure function of task slot**:
a spawned program could reach `{shell, fsd, cond}` and nothing else. So a
program-to-program pipe (`/prog_a | /prog_b`) couldn't stream directly - the
shell relayed every chunk (`producer → shell → consumer`), sitting in the
byte hot path. This adds **runtime delegation**: the shell hands the
producer a capability to send straight to the consumer, taking itself out of
the loop.

**The primitive** (`DELEGATE`, syscall 41): grant one task the runtime right
to send to another - a dynamic addition to the grantee's static send-mask,
consulted by `may_send` after the static check, stored in one per-task slot
(`tasks::DELEGATED_SEND`, the single-slot `grant`/`stdout_target`
precedent), and cleared on task death (both a dying task's delegated-out
capability and any delegation aimed *at* it, so a reused slot can't inherit
a stale one). The rule that makes it safe: **a task may only delegate a
send-capability it *statically* holds** (`may_delegate` checks
`caps_for_slot`, never the delegated slot - no transitive re-delegation).
This self-secures the feature: only the shell statically holds the spawnable
slots' send-caps, so **only the shell can authorize one spawned program to
reach another** - a spawned program cannot, because it doesn't hold that
reach.

**The consumer** (`cmd_pipeline_prog`): the shell spawns the consumer
(stdout → console) and the producer with its stdout aimed straight at the
consumer's slot, `DELEGATE(producer, consumer)`, then only waits for both to
exit - no relay loop. The producer program needs no change: it already
routes output to its stdout target (a raw `msg_send` stream + empty
end-of-stream message when the target isn't the console). The spawn/delegate
race (a tick could let the producer run before the shell delegates) is
closed in the producer, not by pre-arranging slots: `hello`'s send retry now
tolerates `MSG_ERR_DENIED` as well as `MSG_ERR_FULL`, a denied-then-allowed
send being exactly the transient the existing bounded (~3s) retry is for.
The lost auto-kill of a non-reading consumer is the documented tradeoff -
the producer's bounded retry gives up and exits, then the shell's
`WAIT(consumer)` blocks until Ctrl+C, leaving the consumer alive in the
background (`kill` it via `ps`).

Landed in two staged commits (the standing discipline). Stage 1 the inert
kernel primitive - verified byte-identical existing behavior plus a
temporary race-free kernel self-test (reverted) confirming `may_send(4,5)`
went false → true → false across delegate/clear and `may_delegate` was true
for the shell, false for a child. Stage 2 the shell/`hello` wiring.
**Confirmed on QEMU, zero `-d int` aborts:** `HELLO.BIN | UPPER.BIN` streams
both lines uppercased with both tasks reaped (both lines intact proves the
race is closed); the builtin-left pipe (`echo | UPPER.BIN`) and `exec >
file` are unregressed; and the non-reading case (`HELLO.BIN | SH.BIN`)
recovers cleanly on Ctrl+C with the shell responsive afterward. See `docs/architecture.md`. Real-Parallels confirmation of the success path is
pending (it needs the userland binaries on a USB stick + `mount`, per the
standing reads-only policy); the delegation primitive is inert until a pipe
uses it, and a clean boot with it present is already confirmed.

## Userland heap (raw buffer) - and a useful negative result about `alloc`

Programs were fixed-buffer only (16KB stack, no heap, no static state), so
the shell's redirect/pipe capture was a 1024-byte stack array and `cat big
> file` *refused* anything larger. This gives each program a **256KB raw
heap area** in its region (`[code][heap][guard][stack]`), reported by a new
`heap_info` syscall (40), and backs the shell's capture with it - so a large
capture is held whole and written to disk in chunks.

**A go/no-go gate produced a useful negative result first:** a real
`alloc`-backed heap (`Vec`/`String`/`Box`) **can't be built under this
loader on stable.** Prebuilt lib`alloc` carries `R_AARCH64_ABS64`
relocations in its `.rodata` that a `-pie` link rejects (the same
`recompile with -fPIC` wall documented for `slice_error_fail`/`memrchr`),
and the fix - `-Z build-std` to rebuild lib`alloc` with PIE flags - is
nightly-only, off-limits on this stable-only project. One build proved it,
before any real investment. So this is a **raw buffer** a program uses via a
`&mut [u8]`, not a `GlobalAlloc` heap.

`loader.rs` sizes the heap into the region (the guard page is unchanged -
still just below the stack, the heap sits below the guard). The shell's
`Output::Capture` holds a heap-backed slice now, and `finish_redirect`
writes a large capture in `SAFECOPY_MAX` chunks (`write_all`), since one
`fs_write_*` is capped there.

Verified on QEMU, zero `-d int` aborts: **`cat /EFI/ORBS/SH.BIN > /big.bin`
(the full 72KB) captures completely and writes it**, where it used to refuse
at 1024 bytes - proven by round-tripping (`cat /big.bin | UPPER.BIN` shows
the uppercased ELF section names, so the whole file came back). Small `>`,
`>>` append, and the builtin-left pipe all still work; the region grows
~256KB per program (fits the 2MB slot), the idle region gets no heap. Still coarse: a raw buffer, not
dynamic collections; one fixed-size area per program; the shell is the only
consumer so far.

## Stack guard page - and the silent overflow it immediately found

Every userland task ran on a fixed 8KB stack with **no guard**: the layout
was tight (`[code][2 stack pages]`, no gap), so a stack overflow descended
straight into the program's own code - still EL0-accessible - as silent
corruption, no fault. This adds one inaccessible **guard page** immediately
below each stack, so an overflow takes a clean EL0 permission fault that
the existing fault-isolation handler already contains (kills just that
task; halts only for task 0/1).

`loader.rs` grows each region by a page (`[code][1 guard page][stack]`);
`mmu.rs::build_view` derives the guard's address from the region's
`(base, size)` and maps that one L3 page EL1-only - a hole inside the EL0
region, size-gated so the single-page idle region gets none. No ABI
change, no userland change.

**The guard immediately earned its keep by catching a real, pre-existing
bug:** the shell's own `exec` path (`cmd_exec` -> `spawn_path` ->
`fs_call`'s 768+768-byte request/reply buffers + staging + the call chain)
was overflowing its 8KB stack by ~32 bytes into the top of its code region,
every time - silently, because nothing was mapped to fault on it. Fixed by
growing the stack 8KB -> **16KB** (`STACK_PAGES` 2 -> 4, kept in sync
between `loader.rs` and `mmu.rs`).

Verified on QEMU, both directions, zero unexpected aborts: **no false
faults** with the 16KB stack (`selftest`, the previously-faulting `exec`,
streaming `cp` of the 72KB binary, cat-stream+redirect, and the
`hello | upper` program-pipe all run with zero EL0 faults); and a
temp-injected recursion overflow in `hello` (reverted) took a clean EL0
fault in its guard page -> the task killed alone -> the shell survived.
Known limitation (documented): a single >4KB stack frame could skip the
one-page guard - the standard single-guard limitation, still strictly
better than today's silent corruption.

## Program-to-program pipes and `exec … > file`: stdout-over-IPC

Pipes were **builtin-left only** (`builtin | /path/program`, the shell
capturing the builtin's output and streaming it) because a *task's own*
output wasn't capturable - a spawned program's output went straight to the
console. This milestone makes it capturable, delivering both
`programA | programB` (both spawned programs) and `exec prog > file`.

**A scoping finding shaped the design:** the clean pipe has the shell
**relay** (`producer → shell → consumer`), and `producer → shell` is
already permitted by the capability send-mask - so this needed **no
capability delegation** (which the item had been expected to require). The
same "route a program's stdout to the shell" mechanism delivers `exec >
file` too (the shell captures and writes the file).

The mechanism is a per-task **stdout target** (a task index, `CON_TASK` by
default), set at spawn (`SPAWN` gained an arg; new `STDOUT_TARGET` and
`SELF` syscalls, 38/39). A producer program routes output there:
`CON_TASK` → the console server (`DSPOP_WRITE`, unchanged); otherwise a raw
byte stream (chunked data messages + an empty end-of-stream marker) to the
shell. For a pipe the shell relays each chunk on to the consumer (reusing
the existing `pipe_send` + timeout-kill) and forwards EOF; for a redirect
it captures into the buffer `finish_redirect` writes to the file. The
consumer side of a pipe is an ordinary stdin→console filter (`upper`,
unchanged).

Four staged commits (stdout_target plumbing, `hello`'s producer routing,
the `program | program` orchestration, then `exec > file`). Verified on
QEMU, zero `-d int` aborts: `HELLO.BIN | UPPER.BIN` renders both of hello's
lines uppercased through the relay; `exec HELLO.BIN > /h.txt` then `cat`
shows the captured output; the existing `builtin | program` pipe, builtin
`>`/`>>` redirects, and plain `exec` are all unchanged. Still 2-stage (`a | b | c` needs
chaining), producer-`hello`-only for now (any future generator follows the
same pattern), and capture-bounded for the `> file` case (512 bytes, same
cap as existing redirects; pipes stream unbounded).

## A capability model for who-may-call-whom: IPC isolation goes topological

Isolation was MMU-enforced at the *memory* level (per-task page tables,
grant/safecopy) but the IPC *topology* was still flat: any task could
`MSG_SEND`/`MSG_CALL` any task, and the privileged kernel gates were ad-hoc
hardcoded slot checks. This milestone - the roadmap's last big structural
gap vs MINIX - makes isolation topological: a per-slot capability set
enforced at the IPC boundary, so a task can only reach the endpoints its
capabilities allow.

The change is small because **capabilities are a pure function of task
slot** (roles are static: 0 shell, 1 idle, 2 fsd, 3 cond, 4-5 spawnable) -
no stored table, no mutable state, the whole policy in one
`caps_for_slot(slot)`. It packs a **send-mask** (which slots this one may
*initiate* IPC to) plus resource bits (`CAP_BLOCK` for `BLOCK_*`, `CAP_CON`
for the console device). The policy: the shell reaches the two servers and
its children; each program reaches the servers and the shell; `fsd` reaches
`cond` (its logs); `idle`/`cond` initiate nothing. A **reply exemption**
makes request/response work - a server's reply to a caller blocked in a
`MSG_CALL` to it is always allowed (the same "client blocked in a call to
me" condition `SAFECOPY` uses), so only *unsolicited* sends are
mask-checked. The one flow that shaped the policy: `pong`'s echo to a
`send`/`recv` client is an unsolicited server->client send (not a reply),
which is why the child mask includes the shell.

Two staged commits: stage 1 folded the two hardcoded resource gates
(`== FSD_TASK`/`== CON_TASK`) into `cap_has` - a pure refactor, verified
byte-identical; stage 2 added the send-mask and the `may_send` check in the
`MSG_SEND`/`MSG_CALL` arms (returning a new `MSG_ERR_DENIED`). Verified on
QEMU, zero `-d int` aborts: **every existing flow intact** (selftest, the
disk surface over IPC, console output, the pipeline, the pong echo,
exec/ps - no false denials), and **denials fire** (A/B, temp probe
reverted: the shell denied a send to idle, and a spawned `hello` denied a
send outside its `{shell,fsd,cond}` mask - enforcement against untrusted
spawned code - while permitted sends succeed alongside). The supervisor
ping is unaffected (kernel-origin, bypasses the boundary). Static policy only (no
runtime delegation yet - the natural follow-up).

## Active health-ping: catching a server wedged while blocked

The refinement the supervision milestone (below) named as its one gap: the
passive heartbeat catches a server stuck *`Runnable`* (an infinite loop),
but a server stuck *`Blocked`* forever - deadlocked mid-request, waiting on
a reply that never comes - is invisible to it, since a healthy idle server
and a deadlocked one look identical from the outside. The active ping tells
them apart by *poking* the server.

The mechanism needs **no new syscall and no change to any server**, because
it rides the machinery already there. When a supervised server has sat
`Blocked` for a poke interval (~1.3s), `supervisor::poll_ping` (driven by
`on_tick` alongside the passive `heartbeat`) has the caller inject a
`SYSOP_PING` message under a reserved sender sentinel (`KERNEL_SENDER`). A
server idle in its main `msg_recv` is woken by direct delivery and replies
to whatever "sender" the message carried; that reply, addressed back to
`KERNEL_SENDER`, is intercepted by the `MSG_SEND` syscall arm as the ack
(`supervisor::note_ack`). A server stuck mid-sub-call does *not* get woken -
the ping just queues, unseen - so an outstanding ping older than the timeout
(~160ms, far above a healthy ack's tick-or-two) means wedged, and it
restarts on the *same* teardown path the crash and runnable-wedge paths
already use. One ping outstanding at a time, so a server's 4-deep mailbox
can never fill with pings; a `Runnable` server is never pinged (that's the
passive heartbeat's job).

Landed in two staged commits (the project's standing discipline for any
scheduler/SVC-path change): stage 1 the inert plumbing (the `KERNEL_SENDER`/
`SYSOP_PING` ABI constants, the `MSG_SEND` ack interception, the per-`Entry`
ping state + `poll_ping`/`note_ack`), regression-verified byte-identical to
prove the ABI change and the new `MSG_SEND` branch don't perturb the
heavily-exercised `fsd`/`cond` IPC; stage 2 the `on_tick` wiring. Verified
on QEMU, zero `-d int` aborts throughout: the **false-positive gate** (15s
and 10s idle + render-heavy bursts + the full disk surface -> zero spurious
restarts - a healthy server always acks in time); the **ack path live**
(temp instrumentation, reverted: clean inject/ack pairs for both servers);
and a **caught wedge** (temp `fsd` deadlock via an `MSG_CALL` to idle that
never replies, reverted: the ping to `fsd` went unacked -> "wedged -
unresponsive (ping timeout) - restarting" -> "restarted (attempt 1/3)" ->
`fsd` remounted -> disk commands worked again, with `cond` acking normally
throughout and the blocked shell call rescued by `fail_calls_to`). Not
re-run on real Parallels hardware this round - the ping machinery is inert
on a healthy system (a server always acks), the same no-regression posture
the supervision milestone's non-crash paths already have.

## Server supervision + heartbeat: uniform crash recovery, and the first wedge detection

Generalized fault tolerance from a bespoke fsd-only mechanism to a real
supervision registry (MINIX's reincarnation server / Helix's self-heal,
in miniature). New module `kernel/src/supervisor.rs` keeps each
supervised server's boot ELF image and restarts it on either failure
mode: a **crash** (the EL0-fault handler now restarts *any* supervised
slot generically, not just fsd - so the console server `cond` recovers
from a fault too, which it previously couldn't) or a **wedge** (a server
stuck in an infinite loop, which never faults). Wedge detection is a
passive **heartbeat** in `tasks::on_tick`: a healthy server keeps
returning to a `Blocked` state (idle in `msg_recv`, or briefly busy), so
staying continuously `Runnable` for ~2.5s (`WEDGE_TICKS = 128`) is the
wedge signal - no server changes, no new ABI. Both failure modes restart
on the same teardown path (`free_runtime_region` + `revert_input_owner_if`
+ `fail_calls_to` + reload from the kept image + mmu rebuild), with a
shared per-boot restart cap (3) that degrades gracefully past it (a dead
`cond` falls back to the kernel's `PUTC` console; a dead `fsd` degrades
like a missing FSD.BIN).

The fsd-only singletons in `syscall.rs` (`FSD_IMAGE`/`stash_fsd_image`/
`restart_fsd`/`MAX_FSD_RESTARTS`/`FSD_RESTARTS`) were deleted and
replaced by the registry; `loader.rs` registers both servers at boot.
Verified on QEMU by temp fault/wedge injection (reverted after): the
critical false-positive check (idle + bursts never trip a restart), cond
crash+restart, cond wedge+restart, cond restart-cap "giving up" with
graceful `PUTC` fallback, and fsd crash+wedge both recovering - then a
clean full regression (selftest + disk surface, zero aborts, no
supervisor events). The passive heartbeat can't catch a server
*deadlocked while blocked* - an active health ping does, added as the
follow-up milestone above.
**Confirmed on real Parallels hardware too:** with temporary
instrumentation (reverted, never committed), a live `cond` crash recovered
on the framebuffer - the screen cleared to a fresh `cond` banner and the
next `uptime` rendered a real tick count through the restarted server, the
console server recovering on the platform where it's the only console.


## Console server: the console moves out of the kernel (rendering in userland)

The second component moved out of the EL1 kernel (after the filesystem
server): the *steady-state* console. `cond/` (the seventh userland
program) is boot-loaded into a new protected task slot 3
(`syscall_abi::CON_TASK`), exactly like `fsd` in slot 2. Userland text
output no longer goes straight to the kernel - the shell, `hello`,
`pong`, and `upper` now send it to `cond` as batched `DSPOP_WRITE`
messages (`MSG_CALL`), and `cond` forwards it through a new **gated
`CON_WRITE` syscall (33)**, the console analogue of `BLOCK_*` gated to
`FSD_TASK`. A `PUTC` fallback in every client keeps output working if
there's no console server this boot.

Done in two stages. **Stage 1** was the byte-stream backend (the second
protected server, the `DSPOP_*` protocol, userland output as an IPC
stream - the stdout-over-IPC substrate the pipe/redirect items wanted),
zero framebuffer/MMU changes. **Stage 2 moved the framebuffer text-
rendering logic out of the kernel** - the real "rendering driver in
userland." `cond` gained a `Framebuffer` backend (chosen from a new
`CON_INFO` syscall) that owns the cursor, line wrap, scroll decisions,
ANSI parsing, and its **own** copy of the 8x8 font; the kernel keeps only
dumb gated pixel primitives in `fbdev.rs` - `FB_BLIT` (plot glyph
bitmaps), `FB_SCROLL` (`ptr::copy` the screen up), `FB_CLEAR`. Gated
primitives were chosen over mapping the framebuffer into the server's
EL0 view (which would need the per-view device-mapping MMU work that
faulted real Parallels once). A payoff beyond parity: the kernel's old
`fbconsole` never parsed ANSI, so `clear` did nothing on a framebuffer;
`cond`'s parser handles `\x1b[2J`/`\x1b[H`, so `clear` clears. The kernel
keeps a minimal emergency console (fbconsole/UART) for boot and faults.

**A scheduler fix landed alongside it, needed but not originally scoped:
`MSG_CALL` now switches directly to the destination server.** Per-
character echo through IPC exposed that a plain `MSG_CALL` reply waited
up to a full tick - the round-robin picked the always-runnable idle task
before the just-woken server - which dropped burst input outright. The
ABI's `MSG_CALL` doc already promised sub-tick round trips, so
`tasks::block_current_and_switch_to` now takes a `prefer` task and
`MSG_CALL` passes the destination; the server runs, replies (direct-
delivered back), and blocks again before the next tick. Every `fsd` call
got faster too.

**Confirmed on QEMU (`make run` and `make run-image`), zero `-d int`
aborts:** shell banner/`help`/`uptime`/`echo` render through `cond`;
`selftest`'s relocation checks pass (the shell binary changed); `ls`/
`cat` via `fsd` (two servers coexisting); a pipe (`echo ... |
UPPER.BIN`) and `exec HELLO.BIN` route spawned output through `cond`;
`ps` shows all six slots. Stage 2's framebuffer rendering was confirmed
on QEMU `ramfb` by QMP screendump (the pixel-level check): the wrapped
`help` output, `clear` actually clearing, and 32 `help`s scrolling
cleanly. Not yet on real Parallels hardware - the framebuffer backend is
exactly what matters there (Parallels has no UART console), and that
confirmation is on the user, same as every framebuffer milestone.

## FAT32 offset-write (`write_at`): streaming `cp`, unbounded `>>`

The follow-on the grant/safecopy milestone recorded. Every write at the
FAT32 layer was a **full replace** - `write_file` allocated a fresh
cluster chain, freed the old, repointed the entry, and never touched
existing clusters or wrote a partial sector - so `cp`/`>>` were each
bounded by one in-memory buffer and `cp` of a file over `SAFECOPY_MAX`
(2048) refused outright.

`fat32::write_at(path, offset, data)` writes at a byte offset and
**extends** the file without rewriting the bytes before it. The one
genuinely new primitive is a partial-sector **read-modify-write for file
data** (RMW previously existed only for metadata - directory and FAT
entries); a sector overlapping existing content is read, spliced, and
written back, a sector past the old end of file is zero-padded, a full
sector skips the read. It reuses the chain walk, cluster allocation, and
size-field patching that were already there, adds a grow-only size
update, and refuses a write past EOF (no sparse gaps). A new
`FSOP_WRITE_AT` carries the data via grant/safecopy exactly like
`FSOP_WRITE_BULK`.

`cp` streams now - probe the source, truncate the destination, then loop
read-a-chunk/`write_at`-at-the-offset - so it copies a file of **any
size** (bounded by disk space, not a shell buffer). `cp x x` (self-copy)
is refused, because streaming truncates the destination first, which
would destroy the source (the old read-whole-then-write cp was safe by
construction; this isn't). `>>` appends at the file's end via `write_at`
(no read-back), so it works on a target of any existing size - the old
"file too large to append to" refusal is gone.

Verified on QEMU against the real FAT32 image: streaming `cp` of a
5564-byte (non-sector-aligned, multi-chunk) text file is byte-exact
(chunk-boundary markers and all 120 lines correct); `cp` of the 72KB
shell binary persists complete across a reboot (the `.shstrtab` section
name, at the very end of the ELF ~72KB in, reads back - all 36 streamed
chunks landed); `>>` appends correctly and preserves existing content on
both a tiny file (RMW of sector 0) and a 5564-byte file (RMW of the last
partial sector, previously refused); `cp x x` refused; a missing source
leaves the destination untouched; inline `write` unaffected; FAT16
degrades to the shared no-filesystem message. Zero aborts throughout.
**Confirmed on real Parallels hardware** (with the user's go-ahead to
write a scratch file): a streaming `cp` of the 5.7KB `hello.bin` on the
real Lexar stick read back complete, and after a VM reboot a persisted
file was appended to with `>>` - `cat` showing both the original and
appended lines, the partial-sector RMW preserving content on real
silicon; the scratch files were removed afterward.

## Grant/safecopy IPC: enforced capability-based bulk transfer

The second half of MINIX's IPC design, and the fix for the last
user-visible limitation per-task page tables left behind. FSOP v2 made
filesystem requests self-contained (payloads inline, kernel-copied)
because a server can no longer dereference a client pointer - which
capped every operation at what fits one 768-byte message, ~512 bytes.
This milestone moves bulk data directly between two isolated regions
instead, without the message.

Two new syscalls, **enforced, not trust-based** (the user's explicit
call, consistent with the per-task-tables milestone): `grant` (31) - a
client records, in its own single per-task grant slot, that one server
task may bulk-copy an *exact* buffer in the client's own region, in a
given direction; `safecopy` (32) - the server, while handling the
client's `msg_call`, copies within that grant. The kernel authorizes a
copy only when the grant names this server and permits the direction,
the client is *currently* blocked in a call to it (a stale grant is
inert), and both ranges are in bounds. The copy runs at EL1, where all
RAM is identity-mapped read/write in every per-task view - so it reaches
both regions regardless of the active `TTBR0`, while the server can
touch only the designated bytes, only during a call the client
initiated, and never a third task. `safecopy` takes five arguments; the
fifth (direction) is read from the saved trap frame's `x4`, the
4-argument dispatch signature being full.

The FSOP protocol gained `FSOP_READ_BULK`/`FSOP_WRITE_BULK`. `cat` now
**streams a file of any size** (loops the bulk read, one `SAFECOPY_MAX`
= 2048-byte chunk at a time, never holding the whole file - the old
512-byte truncation and its notice are gone); `cp` copies files up to
2048 (was refused past 512); `>`/`>>` redirection captures and appends
past 512 too. Buffer sizes were chosen against the guard-page-less 8KB
userland stack: cp uses a full 2048; the redirect capture/append stay
at 1024 because `cat ... > file` nests the capture, cat's 2048 chunk,
and `fs_call`'s request/reply on one frame. `write`'s content is
bounded by the 128-byte input line, so it stays on the cheap inline
path. Larger transfers still refuse-not-truncate; the ultimate ceiling
is userland memory (no heap), with a FAT32 offset-write primitive and a
userland heap/guard page recorded as the follow-ons.

A real correctness detail, caught by design: a client with a buffer
smaller than `SAFECOPY_MAX` would have the server overrun its grant, so
`FSOP_READ_BULK` carries a `want` parameter bounding the read. Verified
on QEMU against the real FAT32 image: a 5564-byte file streams complete
(chunk-boundary markers all present, all 120 lines); cp of a 1500-byte
file round-trips where it used to refuse, cp of 5564 refuses; a
>512-byte redirect capture and a correctly-ordered `>>` append (not the
historical overwrite bug); reboot persistence; FAT16 graceful
degradation; zero aborts throughout. **Confirmed on real Parallels
hardware end to end**: `selftest` passes (the heavily-modified shell
binary relocates correctly), then `mount` finds the passthrough Lexar
stick, `ls` lists it, and `cat /hello.bin` streams the whole 5784-byte
binary via grant/safecopy - the `ELF` magic, the `.rodata` string, and
the section-name tail (~5KB in) all rendered with no truncation, where
the old `cat` would have stopped at 512 bytes. (A stick present *at
boot* consistently displaced the keyboard in the one-shot xHCI scan -
the known multi-device limitation - so the run used the designed
workflow: boot, then `mount` to rescan for the late-attaching stick.)

## Per-task page tables: MMU-enforced isolation, not trust

The last of the three post-part-2 candidates, and the one that makes
"microkernel" mean something enforceable. Before this, every EL0
region was accessible to every task - isolation was a convention. Now
each scheduler slot runs under its own translation-table view
(`mmu.rs`: per-view L0/L1/L2/L3) with identical kernel/device mappings
but EL0 access to its own region alone; `mmu::activate_task` switches
`TTBR0` and flushes the TLB at every context switch. Touching another
task's memory faults, and the fault-isolation work kills only the
toucher - proven by an A/B probe (a byte-read of the shell's region
from a spawned program succeeded under the old shared map, faulted
under views). The syscall boundary closed its matching gap the same
day: `in_caller_region` validates every `(pointer, length)` against the
calling task's own region, so access can't be laundered through a
kernel copy.

The one thing per-task views broke - the filesystem server
dereferencing pointers into client memory - drove a protocol rework
(chosen with the user over mapping-based grants, which leak neighboring
client memory at page granularity): **FSOP v2**, fully self-contained,
payloads inline in the message (kernel-copied task-to-task), over
768-byte messages (`MSG_MAX_LEN` 64 -> 768). This is the first half of
MINIX's real design; a grant/safecopy primitive can lift the 512-byte
per-op cap later without touching the framing. Per-task ASIDs (a
per-switch-TLBI optimization) were implemented and passed on QEMU but
faulted the idle task on real Parallels hardware - reverted in favor of
the flush-on-switch design, confirmed correct on both platforms;
recorded as a future optimization with the fault evidence. Confirmed on
QEMU (full regression, the isolation A/B proof, fsd crash/restart under
views) and real Parallels (selftest, disk, echo, ps, advancing uptime -
no fault).

## Pipelines: `builtin | program`, data flowing between processes over IPC

The composition layer on top of part-1 IPC and the two-step spawn:
`left | /path/to/program` captures a builtin's output (the redirection
machinery's 512-byte capture, refuse-not-truncate), spawns the program
(`spawn` now returns the new task's slot index - the shell needs it to
stream to, wait on, and kill), streams the capture to it as IPC
messages, and marks end-of-stream with one *empty* message - a
zero-length `msg_send` is legal now, the one ABI-behavior change. The
filter putc's its output as it runs and exits; the shell waits
(Ctrl+C-interruptible), and a program that stops reading its input is
killed after a ~3-second real-tick timeout rather than hanging the
shell on a full mailbox. `upper/` (the sixth userland program, ~80
lines) is the reference filter: uppercases its stream, exits on the
empty message. A real keymap gap found by the scripted real-hardware
smoke: HID keycode 0x31 (backslash/pipe) was missing from
`xhci.rs::keycode_to_ascii` entirely - no physical keyboard could type
`|` on Parallels; fixed, and `test-parallels.sh` gained the
held-Shift `|` chord. Verified on QEMU (echo/ls/cat piped through
UPPER.BIN, every parse error, early-exiting and never-reading right
sides including the timeout kill, FAT16 degradation, full regression,
zero aborts) and on real Parallels hardware (the pipeline typed
through the real keymap, correctly degrading to the no-filesystem
message). v1 limits, documented: one pipe per line, builtin left /
program right, no combining with `>`.

## EL0 fault isolation, and the filesystem server survives its own crashes

The containment payoff of process isolation, plus MINIX-style
supervision in minimal form. Before this, any userland fault - a wild
pointer in any program - took the diverging report-and-halt exception
path and stopped the whole system. Now: a fourth, resumable trampoline
in `exceptions.rs` handles every non-SVC synchronous EL0 exception by
killing just the faulting task (same teardown as `kill`, slot reaped
immediately) and resuming the next runnable one; tasks blocked
mid-`msg_call` to any dying task are woken with a cleanly failed call
on all three death paths (`tasks::fail_calls_to` - previously they
waited forever); and a faulted filesystem server is restarted from its
raw image, kept in a kernel static at boot precisely because the
crashed server *was* the filesystem that would otherwise be needed to
reload it. The fresh server remounts from disk (its state was always
disk-derivable); a 3-restart per-boot cap guards against crash loops,
degrading to the same no-filesystem behavior as a missing FSD.BIN. A
latent gap fixed along the way: runtime-spawned code never got the
dcache-clean/icache-invalidate sequence boot-loaded programs always
had (`tasks::flush_new_code`, now shared by spawn and the restart
path). Verified by direct fault injection on QEMU: a crashing spawned
program killed alone (shell running on, region reclaimed and reused);
fsd crashed mid-call four times - three restarts each followed by a
working remount, with the blocked caller failing cleanly each time,
then the capped give-up; a task-0 fault still halting cleanly; abort
counts in the -d int traces exactly matching the injections. Boot and
typing regression confirmed on real Parallels hardware. Not covered,
deliberately: wedged (non-faulting) servers - no watchdog - and disk
state corrupted mid-write - no journaling.

## Driver isolation part 2: the filesystem moves to userland

The first real component out of the EL1 kernel: `fsd/`, the fifth
userland program, owns the FAT32 engine (the kernel's old `fat32.rs`,
moved essentially verbatim onto a `BLOCK_*`-syscall disk shim) in
protected, boot-loaded task slot 2. The kernel keeps only raw sector
access - `BLOCK_INFO`/`BLOCK_READ`/`BLOCK_WRITE` (26-28), accepted
from the server's slot alone - and syscalls 7-14 (the old `fs_*`
family) are numbering gaps now; their contracts survive unchanged as
the `FSOP_*` request protocol clients speak to the server over IPC.
Enabling work in the same milestone: `MSG_CALL` (29), a synchronous
MINIX-sendrec-shaped call primitive built from direct delivery in
`send_message` (a matching blocked receiver gets the bytes, its saved
`x0`, and a wake immediately - no tick wait) plus a reply-sender
filter on the message wait (an unrelated task's message can no longer
be mistaken for a reply); a two-step staged `spawn` (`SPAWN_STAGE`,
30 - `exec` reads the program via the server in 512-byte chunks, since
the kernel can't read a path anymore); and a server-first two-phase
`mount` with device replacement (preserving first-MOUNTED-wins: an
unmountable boot disk never blocks a later USB stick). Scheduler/MMU
grew to 5 slots/EL0 regions. Two new prebuilt-libcore PIE constraints
found and documented (`str` range slicing, and `rfind`'s `memrchr`).
Confirmed end to end on QEMU (full disk surface over IPC, chunked
exec, reboot persistence, FAT16/missing-FSD.BIN degradation, USB
replace flow, zero aborts throughout) and real Parallels hardware
(mount -> INQUIRY -> server-side FAT32 mount -> ls of the real stick;
reads only by policy).

## Driver isolation part 1: real IPC

The prerequisite the roadmap's driver-isolation item named: fixed-size
(≤64-byte) messages copied through the kernel into bounded per-task
mailboxes (4 pending), `msg_send`/`msg_recv`/`msg_try_recv` (syscalls
23-25), with blocking receive as the third user of the
`WaitReason`/wake-check machinery (Ctrl+C-interruptible, same as
`wait`) and mailboxes cleared on task death so a slot's next occupant
can never receive a predecessor's mail. Proven by `pong/` - the fourth
userland program and first long-lived *server* (the process shape the
part-2 FAT32 filesystem server will have): recv -> echo to sender ->
repeat, `quit` to exit. Confirmed on QEMU (echo round trips,
queue-full at exactly the fifth pending message, the
cleared-mailbox-on-kill proof, blocked-recv Ctrl+C, quit/wait
lifecycle) and real Parallels - where, with the binaries copied onto
the USB stick, the full success path landed a stack of firsts in one
screen: the first runtime program load ever on real Parallels
hardware (`exec /pong.bin` off the mounted stick), a complete IPC
round trip through it, and `exec /hello.bin` + a blocking `wait`
collecting its status.

## USB mass storage - a real disk on real Parallels hardware

The milestone the whole diagnostic arc pointed at: `usb_msd.rs`
(Bulk-Only Transport + SCSI INQUIRY/READ CAPACITY/READ(10)/WRITE(10))
over new bulk endpoints in `xhci.rs`, a `BlockDevice` enum decoupling
`fat32.rs` from virtio-blk, boot-time auto-mount (QEMU) and a `mount`
command with a runtime port rescan (Parallels passthrough attaches
seconds after boot). Two real findings along the way: keyboard events
arriving mid-bulk-transfer must be routed, not dropped (dropping also
kills the keyboard permanently - the interrupt buffer never reposts),
and a freshly attached SCSI device reports Unit Attention (INQUIRY is
exempt; the first READ CAPACITY failed until the standard TEST UNIT
READY/REQUEST SENSE bring-up loop was added - found by the hot-plug
test, not spec-reading). Confirmed on QEMU (auto-mount, reads, writes
with reboot persistence, hot-plug + mount, typing during disk I/O
losing zero keystrokes) and on real Parallels hardware: `mount` on a
real Lexar USB 3.x stick produced its real INQUIRY strings, real
capacity (243,404,800 sectors), a mounted FAT32, and an `ls` of the
stick's actual contents - the first working disk this kernel has ever
had on its primary hardware target.

## `wait()` and reaping - exit statuses become real

The last job-control gap: exit codes went nowhere but a log line.
`exit` now leaves a `Zombie(status)` (code masked to `0..=255`,
POSIX-style) holding its slot until a `wait <n>` collects it - the
collection is the reap; `kill` still reaps immediately (the killer
knows the outcome). `wait` on a live task blocks on the same
machinery as `read_char` (`WaitReason::TaskExit`, the wake-check
generalizing exactly as designed), waking with the status - or
`TASK_KILLED_STATUS` if the target was killed out from under it, or
`WAIT_INTERRUPTED` on Ctrl+C (drained by the wake-check for a waiting
keyboard owner, so one bad `wait` can't brick the session; other
typing during a wait is discarded). `hello/` gained a deliberate
~2-second tick-delay so the blocking path is organically testable.
Honest behavior change: un-waited exited tasks hold their slots -
`ps` shows them, `wait` clears them. Confirmed on QEMU (block → child
exits → status collected, with ticks provably advancing during the
block; zombie-then-collect; slots-exhausted-by-zombies; interrupted
wait; fg/exit revert still firing at death not reap; all error paths)
and real Parallels (error paths, typing unregressed).

## Ctrl+C: the `fg` escape hatch

Job control's documented strand (fg a task that never reads input and
the keyboard was unreachable until it exited) is closed: Ctrl+C typed
while a non-boot-shell task owns the keyboard is intercepted at the
single keyboard-poll choke point, reverting ownership to task 0 and
swallowing the byte - reclamation, not a signal; the foregrounded task
keeps running in the background. Supporting pieces: the xHCI keymap
gained the Ctrl modifier (Ctrl+A..Z -> C0 control bytes; it only
handled Shift before), the shell's line editor now ignores all
unhandled control bytes, and test-parallels.sh gained a CTRL-C chord
pseudo-command. Confirmed on QEMU (fg -> strand -> Ctrl+C -> keyboard
back, nested task still alive) and real Parallels (the chord produced
a genuine 0x03 through the real xHCI path - no stray 'c' - and the
shell ignored it cleanly).

## Job control: `kill <n>` and `fg <n>`

The task-lifecycle arc completes: `kill` (syscall 19) destroys another
task (exit's teardown minus the context switch - a non-current task
isn't executing, its saved context is simply discarded), and `fg` (20)
hands the keyboard to a spawned task - the input owner, hardcoded to
task 0 since the keyboard-routing fix, is runtime state now, with an
automatic revert to task 0 whenever the owner dies (task 0 itself can
never die, so the revert target is always valid). `exec
/EFI/ORBS/SH.BIN` + `fg 2` is a real nested interactive shell session;
its `exit` hands the terminal back. Confirmed on QEMU (separate cwd
state proving input genuinely moved, roles visibly flipped in `ps`,
revert on exit, kill of a background task, all error paths) and real
Parallels (the reachable error-path subset). Documented deliberate
limitation: no interrupt key exists, so `fg` to a non-interactive task
strands the keyboard until it exits - `fg` is for interactive
programs; `kill` is the escape hatch for everything else.

## `ps`, and shell buffers at the syscall cap

Two more small same-day items: a `ps` builtin backed by a new
read-only `task_state` syscall (18) - one line per scheduler slot
(`unused`/`runnable`/`blocked`), the first way userland can see the
spawn/exit lifecycle it now controls (a spawned shell visibly sits
"blocked (waiting for input)"; an exited task's slot visibly returns
to "unused"), with the slot count discovered by probing rather than
leaking into the ABI as a constant. And the shell's `cat`/`ls`/`cp`
buffers doubled from 256 bytes to 512 - the kernel's per-syscall cap
(`MAX_USER_LEN`) and therefore the ceiling, not a choice - confirmed
by cat'ing and cp'ing a 408-byte file untruncated that the old
buffers would have cut off or refused.

## `mv` into directories, and `SPAWN_ERROR` split

Two small follow-ups the same day: `mv <src> <dir>` now moves *into* an
existing directory keeping the basename (shell-side, probing the
destination with the same `fs_list_dir` trick `cd` uses; the trivial
self-move `mv x x` is refused, guarding the degenerate
move-into-itself case). And `spawn`'s collapsed sentinel is split like
`FS_ERROR` was: read failures return the ordinary `FS_ERR_*` code,
plus `SPAWN_ERR_BAD_ELF`/`SPAWN_ERR_TOO_LARGE`/`SPAWN_ERR_NO_FREE_SLOT`
- and a failed spawn now returns its allocated region to the runtime
allocator (always the LIFO case). Confirmed on QEMU with organic
triggers for every new path, zero aborts.

## The collapsed `FS_ERROR` sentinel split into specific error codes

The gap flagged since phase 4: every `fs_*` failure collapsed to one
sentinel, so the shell printed guess-lists. `syscall-abi` now reserves
a top band of named codes (`FS_ERR_NOT_FOUND` through `FS_ERR_IO`,
with `FS_ERR_MIN` as the is-any-error floor since read/list return
arbitrary byte counts on success); the kernel maps `fat32::Error`
variants via one `fs_error_code` function; the shell prints one
accurate reason per failure via a shared `print_fs_error`. Backward
compatible - `FS_ERROR`/`NO_FS` keep their values. The specific
messages immediately surfaced a real mis-mapping the collapse had
hidden (`rmdir /` reported "invalid name" - `split_parent` failed
before the root check ran; fixed at the source), and the `>>` append
path now only treats "not found" as create-the-file instead of every
read failure. Confirmed on QEMU with one organic trigger per message,
full happy-path regression, FAT16 degradation unchanged, and a real
Parallels smoke. `SPAWN_ERROR` stays collapsed, deliberately.

## Task destruction (`exit`) - and `hello/`, the second real userland program

The `EXIT` syscall (17) destroys the calling task: slot freed for a
future `spawn`, EL0 mapping dropped (the same masked-IRQ
`mmu::rebuild_with_el0_regions` spawn proved safe), RAM returned to the
runtime bump allocator when LIFO order allows (most-recent allocation
only - anything else leaks, deliberately). Tasks 0 (boot shell, sole
keyboard owner) and 1 (idle) are refused with `EXIT_DENIED`.
`tasks::exit_current_and_switch` mirrors `block_current_and_switch`'s
proven frame-overwrite shape, discarding the context instead of saving
it. The test vehicle is a real deliverable: `hello/`, a ~70-line
second userland program (banner + exit) proving both the exit path and
"the shell is just a program" - zero new toolchain work, the
`aarch64-unknown-none` PIE flags and shared linker script are
workspace-wide. Confirmed on QEMU with the reclaim directly observable
(three exec/exit cycles landing at the same region base, a long-lived
spawned shell interleaved with slot-3 cycles) and on real Parallels
hardware (the typed `exit` refusal - the one reachable path there).


## Directory extension - full directories grow by a cluster instead of failing

`fat32.rs::insert_dir_entry` (the single choke point every
entry-creating operation goes through - `mkdir`/`touch`/`write`/`cp`/
`mv`) now extends a directory's cluster chain when every existing slot
is taken, claim-then-zero-then-link ordering so a partial failure never
corrupts the chain; `Error::DirectoryFull` is deleted (unconstructable).
The real correctness piece: `rmdir` freed exactly one cluster - correct
only while directories were single-cluster by construction - and would
have silently leaked extension clusters; fixed with a shared
`free_chain` helper that also deduplicated `rm`'s and `write_file`'s
identical existing loops. Confirmed organically on QEMU (the test
image's 512-byte clusters fill after 14 entries): 20 files in one
subdirectory, root-directory extension, content round-trip on an
extended-cluster entry, reboot persistence, `rmdir` of the two-cluster
directory, and freed-cluster reuse - zero aborts.

## ESP directory renamed to `\EFI\ORBS\`, and a project logo

The ESP directory became `\EFI\ORBS\` (was `\EFI\OUROBORO\` - both
exist because the full 9-character project name exceeds FAT's 8.3
short-name limit and `fat32.rs` doesn't parse LFN entries; `ORBS` is
the tidier abbreviation). `loader.rs`'s `CONFIG_PATH`, the Makefile's
`esp` target, and current-state docs updated together; confirmed
booting on QEMU (including a real `exec /EFI/ORBS/SH.BIN`) and real
Parallels hardware. The project also gained a logo (`logo1.png`
source at the repo root; resized copies on the website and README,
plus a real favicon replacing the per-page emoji ones).

## xHCI multi-device support - every connected device enumerated, classified, and kept addressed

The keyboard driver's one-port/one-device/one-slot scope is lifted -
the named prerequisite for the USB mass-storage milestone. The
all-in-one `Device` struct split into controller-global state
(`Xhci`), per-device slots with their own EP0 rings and Output Device
Contexts from 4-entry pools (the two statics that were only safe
while the old scan abandoned every non-keyboard), and `KeyboardState`.
The scan enumerates every connected port, logs each device's
interface class/subclass/protocol (with a mass-storage class-`0x08`
callout), keeps non-keyboards addressed, activates the keyboard only
after the scan completes, and routes transfer events by slot ID +
endpoint DCI. Confirmed on a new QEMU three-device rig
(`make run-usb-multi`: keyboard + tablet + storage - the storage
stick classified exactly `0x08`/`0x06`/`0x50`, Bulk-Only Transport)
and on real Parallels hardware (virtual mouse + keyboard concurrently
addressed, typing clean).

## Parallels disk diagnostic - no documented storage controller exists on this platform

A diagnostic round (no driver written - that was the point) settled
the Parallels disk question: with the VM's `sata:0` boot disk attached
and bootable, the PCI bus shows no storage controller of any kind, and
scratch disks deliberately attached as `scsi`/`lsi-sas` then
`lsi-spi` are equally invisible (`buslogic` is rejected by Parallels
itself as EFI-incompatible; `ide`/`scsi` are the only interfaces
prlctl offers ARM64 EFI VMs). All storage flows through a proprietary
non-PCI path - "implement a documented spec" is not available for any
attached-image disk there. The one documented lead left: USB mass
storage over the existing xHCI driver (a first check with a USB 2.0
stick found Parallels routes USB 2.0 passthrough to the EHCI
controller instead; a USB 3.x stick is the pending retry). A permanent
diagnostic improvement fell out: `pci::log_all_devices` returns its
inventory and `main.rs` re-prints it through the post-exit console,
since boot reaches the shell ~2 seconds after power-on - far too fast
to read the UEFI-console rendering. See the roadmap's "Disk on real Parallels hardware" entry.

## Output redirection (`>`/`>>`) - pure shell-side, zero kernel changes

`cmd > file` (create/overwrite) and `cmd >> file` (append) work for
every builtin, composed entirely from the existing `fs_read_file`/
`fs_write_file` syscalls the same way `cp` was - no new syscall, no
kernel changes. `run_line` (`shell/src/main.rs`) peels a trailing
redirect off the line before dispatch; command output flows through an
explicit `Output` sink passed down to handlers (error messages
deliberately stay on the console - the POSIX stdout/stderr split);
`>>` is shell-side read-concatenate-rewrite, bounded by the kernel's
512-byte per-syscall buffer cap. That cap found a real bug in testing:
a 1024-byte append buffer failed `valid_user_range` in a way
indistinguishable from "no such file", silently turning append into
overwrite - fixed by sizing the buffer at the cap. Confirmed on QEMU
(overwrite/append/create-empty, reboot persistence, both overflow
refusals - one organically, via six consecutive appends - and every
error case, zero aborts) and on real Parallels hardware (the `NO_FS`
path; typing `>` there needed a real `test-parallels.sh` extension - a
held-Shift scancode chord via `prlctl`'s `--event press/release`).
See `shell-commands.md`'s user-facing reference.

## Keyboard input routing: one designated owner task, not first-blocked-wins

Found live by the user immediately after `exec` shipped: with two
concurrent shells, keystrokes split unpredictably between them
(`uptime` arriving as `ptime` + a stray `u`), because `on_tick`'s
wake-check polled every `Blocked(Keyboard)` task in index order and
the underlying poll destructively consumes a byte for whoever asks
first. Fixed with `INPUT_OWNER_TASK` (hardcoded to task 0, the
boot-loaded shell - always valid since no task destruction exists):
the wake-check now skips keyboard polling for every other task, which
simply stays blocked, a genuine background task rather than a second
terminal racing the first. Confirmed by re-running the exact live QEMU
scenario that exposed it, plus a real-Parallels regression pass (this
wake-check is the only keyboard path there).

## Dynamic task creation and `exec` - a real `spawn` syscall

A new `spawn` syscall (16) loads a program from disk at runtime and
starts it as an independent task alongside the caller (deliberately
spawn semantics, not POSIX exec-replaces-current-process, though the
shell command is named `exec`). Needed: a runtime physical-page bump
allocator (nothing could hand out RAM after boot services exited), a
re-callable `mmu::install_identity_map` (stashed memory map +
extra-device list, `rebuild_with_el0_regions`), the scheduler grown
from 2 fixed slots to 4 (`TaskState::Unused`), and `loader.rs`'s ELF
core split (`elf_region_size`/`populate_region`) so the same parsing
serves boot-time and runtime loads. A real bug found by testing:
`Vec`-based program-header parsing *hangs silently* when first reached
from the runtime path - the global allocator is boot-services-backed
and invalid after exit, and misuse doesn't fault, it just hangs -
fixed with a fixed-capacity array. Confirmed on QEMU end to end (a
second shell instance genuinely running concurrently); on real
Parallels hardware only the error path is reachable (no disk driver
exists there at all - pre-existing gap), confirmed clean. See `architecture.md`'s process-model section.

## Blocking primitives - tasks can really wait, and a second SVC-frame bug

`READ_CHAR` (15) is the first genuinely blocking syscall: instead of
the shell busy-polling `try_read_char` every scheduler slice, the task
is suspended (`TaskState::Blocked(WaitReason::Keyboard)`) and
`on_tick`'s wake-check resumes it with the byte already in `x0` once
one arrives. Deliberately never executes `wfe` anywhere (real
Parallels hardware has a confirmed unresolved hang for EL0 `wfe`).
Testing this immediately exposed a second real, pre-existing
`exceptions.rs` bug (after the relocating-loader milestone's `x9`
clobber): the SVC trampoline's saved frame didn't match `Context`'s
real field layout and never saved `SP_EL0` at all - harmless while
every syscall resumed its own caller, fatal the moment a blocking
syscall loaded a *different* task's context through it. Fixed to match
the IRQ trampoline's proven layout. Confirmed on QEMU (a real
4-second block with zero wake events, then instant wake on input) and
on real Parallels hardware.
section.

## A real relocating loader - and a pre-existing SVC-trampoline bug it surfaced along the way

**The goal:** replace the flat, position-*dependent* userland-program
loader with a real ELF64 loader that parses `PT_LOAD` segments and
processes `R_AARCH64_RELATIVE` self-relocations against wherever a
program actually loads - the documented fix (`ROADMAP.md`) for this
project's single most-repeated bug class: `core::fmt`'s argument-
dispatch table and slice/literal comparisons both crashing for the
identical reason (an absolute data pointer baked in for a link-time
base of `0x0` that never matches the real runtime load address).

**Delivered:** `kernel/src/loader.rs` now hand-rolls a real ELF64
parser (header, program headers, section headers, `Elf64_Rela`
entries) and applies every `R_AARCH64_RELATIVE` relocation it finds in
`.rela.dyn` against the real load address; `LoadedProgram` gained a
real `entry` field, used by `tasks.rs` instead of assuming it equals
`base`. `shell`'s toolchain switched to `relocation-model=pic` + `-pie`
+ `--no-dynamic-linker` (`.cargo/config.toml`), `shell/linker.ld` gained
`.rela.dyn`/`.dynsym`/`.dynamic`/`.data.rel.ro` output sections, and the
Makefile's `shell-bin` target now hardcodes `--release` for userland
program builds - a real, confirmed toolchain constraint, not a style
choice (a debug build fails to *link* at all, due to an
`R_AARCH64_ABS64` relocation inside prebuilt `libcore`'s own object
code). The shell gained a permanent `selftest` builtin proving both
previously-crashing patterns - `write!`/`core::fmt` and a slice-vs-
literal comparison - now work correctly.

**A second, genuinely important finding along the way:** a real,
pre-existing bug in `exceptions.rs`'s SVC trampoline, latent since the
syscall boundary was first built and never triggered before this
milestone's different register allocation happened to expose it - the
EC check at the top of the SVC vector slot clobbers `x9` *before* the
trampoline's own save sequence gets a chance to preserve it, silently
discarding whatever value userland had live in `x9` at the moment of
`svc`. Root-caused via a direct register-survival probe (raw inline
`asm!`, not guessed) and fixed by saving `x9` to a scratch stack slot
before the EC check runs.

**Confirmed working end to end** via the same piped-stdin QEMU
technique as every prior milestone, against both `make run`'s FAT16
vvfat and the real FAT32 `esp.img`: `selftest`'s three checks all pass;
`help`/`echo`/`uptime` (a genuinely multi-digit tick count, the exact
previously-crashing shape) all produce correct output; the full disk-
command surface round-trips correctly. Zero aborts in `-d int`
cross-checks. **Confirmed on real Parallels hardware too**, via `make
test-parallels`: `selftest`'s three checks all passed identically, and
`uptime` printed a genuine 4-digit tick count with no crash - direct
real-hardware confirmation of the `x9` fix specifically.

## xHCI busy-waits switched from iteration-bounded to time-bounded - a real bug the user found, not this project's own testing

**The goal:** none going in - this was a live bug report. Booting the
real `esp.hdd` normally in Parallels (a manually-launched, live VM
window - not `make test-parallels`, which drives Parallels' own
synthetic keyboard headlessly) produced `xhci: keyboard not available
(Command ring: timed out waiting for a completion event)`, something
none of this project's own real-hardware testing had ever hit.

**Delivered:** every busy-wait in `kernel/src/xhci.rs`
(`wait_command_completion`, `wait_transfer_event`, the port-scan loop,
`poll_until`) switched from a fixed iteration count (`POLL_ITERS`) to a
genuine wall-clock deadline, using the ARM generic timer's free-running
counter (`CNTPCT_EL0`/`CNTFRQ_EL0` - pure system-register reads,
needing no GIC or interrupts, the same property `timer.rs` already
relied on for its own timer setup). `timer.rs` gained a new
`pub(crate) fn now_ticks()` for this reuse.

**Root cause:** a fixed iteration count is only a valid stand-in for
real elapsed time if the host never stalls the guest's vCPU for any
real duration while it spins - untrue under a real hypervisor. The
strongest evidence: reproducing the bug a second time showed a
*different* xHCI command timing out than the first attempt (very early
port setup, then much later at what's almost certainly the interrupt
endpoint's `Configure Endpoint` command) - a pattern that indicts the
wait mechanism itself, not any one command's logic. The most likely
trigger: a live-rendered VM window competing for real host CPU/GPU
time, something none of this project's own headless scripted testing
ever does.

**Confirmed fixed by the user directly**, on the exact real-world
scenario that originally failed - not a scripted reproduction. Also
regression-tested on QEMU and via this project's own `make
test-parallels`, neither of which had ever reproduced the original bug
but both confirm no regression to the already-working path.

## MADT/GICv3: real interrupt-controller discovery for Parallels - full preemptive multitasking confirmed working end to end

**The goal:** replace `gic.rs`'s old QEMU-devicetree-derived GICv2
addresses (already confirmed unsafe on real Parallels hardware) with real ACPI MADT discovery, and add a
GICv3 driver so Parallels - which almost certainly runs GICv3, not
GICv2 - can actually reach it.

**Delivered:** new `kernel/src/madt.rs` (MADT parsing: GICD/GICC/GICR
structures, cross-checked against Linux's `actbl2.h`), `kernel/src/gicv3.rs`
(a real GICv3 backend - system-register CPU interface, per-CPU
redistributor discovery and wake-up), and `kernel/src/gic.rs` turned
into a version-dispatch facade over `gicv2.rs`/`gicv3.rs` so `main.rs`/
`exceptions.rs`'s call sites barely changed. Confirmed on QEMU two
independent ways (a devicetree dump and the real MADT parse agreeing
exactly, both for default GICv2 and a newly forced `-machine
virt,gic-version=3`, `make run-gicv3`) before ever risking real
hardware. Two real GICv3 bugs found and fixed on QEMU first - a PPI
defaulting to Group 0 (FIQ) instead of Group 1 (IRQ) without an
explicit `GICR_IGROUPR0` write, and `GICD_CTLR` needing more than
GICv2's single enable bit - both cross-checked against Linux's own
`gic_cpu_init`/`gic_dist_init`.

**On real Parallels hardware:** MADT discovery confirmed clean and safe
(`GIC V3, GICD @ 0x2410000, GICC/GICR @ 0x2500000`, genuinely different
addresses from QEMU's - resolving whether Parallels' MADT describes an
interrupt controller at all, previously an open question given its
absent SPCR). GIC/timer IRQ delivery itself is conclusively confirmed
working there too - a real, correctly-incrementing `uptime`
(`533` -> `752` ticks in one observed run), isolated via a
single-variable diagnostic (temporarily skipping just the task-switch
call while leaving GIC/timer otherwise fully active).

**A second, separate, real bug found in the process - root-caused and
fixed the same session.** The actual task switch (`tasks::on_tick`)
hung the system outright the first time it ran on real hardware - this
exact interrupt-delivery-plus-context-swap combination had never
executed on real hardware before (Parallels had no working GIC/timer at
all until this milestone). A single-variable diagnostic isolated it to
the task switch specifically, not GIC/timer delivery (confirmed solid
on its own). Leading suspect: task 1's idle loop, `wfe` - real
hardware's `wfe` may be trapped/emulated by the host hypervisor in a
way QEMU/TCG's never is. Swapping the idle loop for a plain busy-spin
and re-testing confirmed it: the hang was completely gone, verified by
a sustained interactive test with a correctly, continuously
incrementing tick count throughout. Task switching is now
unconditionally enabled on every platform - preemptive multitasking
works on real Parallels hardware for the first time ever, with zero
change to QEMU's behavior (retested end to end there too, both GIC
versions, no regressions). A real, secondary, minor finding along the
way - also root-caused and fixed the same day: an occasional dropped
keystroke under active task switching, traced to a genuine logic bug in
`xhci.rs::Device::poll_key` (not a hypervisor timing quirk) - a single
polled report can legitimately carry more than one newly-pressed
keycode at once, and the original code only ever translated and
returned the first one, silently discarding any second forever. Fixed
with a small `pending` buffer draining every qualifying keycode from a
report. Confirmed fixed on real Parallels hardware: ten consecutive
`uptime` invocations back to back, zero drops.

**Made practical by a new discovery the same day:** Parallels Desktop's
own CLI, `prlctl`, can script an entire real-hardware test round trip
(boot, type via `send-key-event`, screenshot via `capture`) with no
human watching the VM live - now `make test-parallels`
(`scripts/test-parallels.sh`). Every real-hardware round trip in this
milestone went through it. See `ROADMAP.md`'s "Testing infrastructure"
section.

## USB HID keyboard driver: confirmed - real, physical keyboard input on real Parallels hardware, first time ever

**The goal:** a real input path for Parallels, closing the gap the GOP
framebuffer console milestone left open (write-only, no keyboard driver
at all). A from-scratch xHCI driver (`kernel/src/xhci.rs`): capability/
operational register bring-up, command ring, event ring, device slot
enable/address over control transfers, and - the mechanism that turned
out to actually be required - a real interrupt IN transfer ring.

**Five independently-confirmed real-hardware bugs, none visible on
QEMU**, each found by direct evidence rather than guessing:

1. A PCI Command register bit-position error - `CMD_MEMORY_SPACE` was
   `1 << 0` (I/O Space Enable) instead of `1 << 1` (Memory Space Enable),
   found by decoding an observed before/after register dump
   (`0x0010 -> 0x0015`) that showed I/O Space + Bus Master set, never
   Memory Space. Explained every earlier "nothing responds" symptom on
   both QEMU and real hardware at once.
2. A genuine firmware panic on real hardware -
   `PANIC@11.28 UEFI-exception-ArmPciCpuIo2Dxe.dll`, decoded from
   Parallels' own hypervisor crash log - from a PCI config-space
   BAR-reassignment write (a standard technique, needed to work around
   QEMU's own OVMF build leaving this device's BAR completely
   unassigned) that real PCIe firmware doesn't tolerate the way QEMU's
   software model does. Fixed by never writing to PCI config space
   beyond the one narrow Command-register enable.
3. The discovered BAR (`0x8000004000` on QEMU) landed outside the
   identity map's original single-L0-table-entry span (a real
   simplifying assumption from early in this project, never revisited
   until a real PCI BAR needed an address outside the first 512GB).
   Fixed by generalizing `mmu.rs` to allocate further top-level table
   entries on demand.
4. The deepest finding: Parallels' USB passthrough doesn't forward HID
   *class* requests (`SET_PROTOCOL`, `GET_REPORT`) to the real device at
   all - confirmed by a live, correct `GET_DESCRIPTOR` *standard*
   request returning Parallels' own real registered USB vendor ID
   (`0x203a`) right next to a `GET_REPORT` that kept echoing this
   driver's own Setup packet back (byte-for-byte, tracked exactly across
   a changed request length - not a coincidence). Fixed by switching to
   a real interrupt endpoint, armed via the standard `Configure Endpoint`
   xHCI *command* (not a class request), the same mechanism every
   production USB HID driver actually uses at runtime.
5. Once the interrupt endpoint was delivering real live data, it turned
   out to be reading Parallels' virtual *mouse*, not the keyboard - this
   driver's port scan had just grabbed the first connected device.
   Fixed by scanning every connected port and checking each device's
   actual HID interface protocol (`bInterfaceProtocol=1`, Keyboard)
   before configuring it.

**Confirmed working end to end on real Parallels hardware, not just
QEMU:** typed a full command line (`abc`), used backspace, pressed
Enter, got the shell's real `unknown command` response - the complete
keyboard-to-shell round trip, on a real physical USB keyboard.

Full technical write-up - including the debugging techniques that found
each bug (poisoned DMA buffers, widening a request to break a suspicious
size coincidence, using a known-good standard request as a control,
decoding raw exception registers by hand) - in
[`xhci-keyboard-postmortem.md`](postmortems/xhci-keyboard-postmortem.md), written to
be useful to other bare-metal-OS developers hitting the same class of
problem, not just as this project's own history.

**Still coarse, worth knowing before building on this:** one port, one
device, one slot, no hot-plug, no hubs, no real HID report-descriptor
parsing (boot-protocol's fixed 8-byte layout assumed directly, and
`SET_PROTOCOL` almost certainly still isn't reaching the device either -
this only works because the real keyboard happens to use the same
simple layout regardless), no stall recovery on the interrupt endpoint
specifically (EP0's setup-time control transfers do recover from a
Stall), only the first matching interrupt IN endpoint is ever
configured. Preemptive multitasking is still unavailable on Parallels
(a separate, already-tracked gap - see `ROADMAP.md`).

## GOP framebuffer console: confirmed - a real, working shell prompt on real Parallels hardware, first time ever

**The goal:** with the broadened `qemu_device_region_safe` gate in
place, the user tested a fifth time. Success - the complete predicted
sequence reached on real hardware with no further issues:
`framebuffer console live` → `skipping virtio-blk` → `skipping
GIC/timer init` → `shell ready` → the userland shell's own banner and a
live `$` prompt.

This is the first time this project has ever reached a running,
prompt-displaying shell on real Parallels hardware - the actual goal
the whole console-discovery effort (devicetree/ACPI/PCI, then
virtio-console, then five rounds of GOP-framebuffer-console hardware
testing) was for. Confirmed working on real hardware, not just QEMU:
GOP discovery/mapping, direct-write display visibility with no flush
needed, `fbconsole.rs`'s actual text rendering, the exception handler
reporting through it, the MMU identity map, and EL0 task entry.

**What's not working: keyboard input, a separate, already-known gap.**
The framebuffer console is write-only by design - this kernel has no
keyboard driver at all. The shell is genuinely running, but nothing
typed reaches it yet. A real input path needs a keyboard driver (USB
HID over UEFI, most likely - Parallels' own PCI inventory already shows
real USB controllers present). Preemptive multitasking also isn't
available on Parallels yet (the safety gate disables GIC/timer setup
there), needing real interrupt-controller discovery (ACPI MADT, likely
GICv3) to fix - a separate, substantial follow-up.

## GOP framebuffer console, round four: the GIC crashes too - broadened the safety gate beyond virtio-mmio

**The goal:** with the `virtio_mmio_probe_safe` gate in place, the user
tested a fourth time. `skipping virtio-blk` printed cleanly - that fix
worked - but the boot halted again with a second exception.

- Decoded the same way as the previous crash: `esr_el1=0x96000050`
  gives EC `0x25` (Data Abort, same EL) and DFSC `0x10` (Synchronous
  External Abort - a real bus fault), same signature as before, but
  `far_el1=0x8000000` this time - exactly `gic.rs`'s `GICD_BASE`,
  specifically `gic::init()`'s very first write.
- **A structural finding, not a second instance of the same bug:**
  `gic.rs`'s addresses are the identical kind of QEMU-shaped convention
  as `virtio_mmio.rs`'s - confirmed only via a QEMU devicetree dump,
  never discovered on Parallels. Nothing in this project's fixed
  low-1GB device-region convention has ever been confirmed safe on
  Parallels, only on QEMU.
- One real exception: `timer.rs` is pure system-register access
  (`cntfrq_el0` etc.), architecturally safe on any ARMv8 CPU regardless
  of platform device layout - only the GIC, needed to forward the
  timer's interrupt, depends on the unconfirmed address.
- **Fix:** renamed the gate `qemu_device_region_safe` (from
  `virtio_mmio_probe_safe`) and broadened it to also cover
  `gic::init()`/`gic::enable_interrupt()`, skipped together with
  `timer::arm()` as one block when unsafe. Verified `tasks::start()`
  has no dependency on GIC/timer having run (a straight `eret` into
  task 0's saved context) before shipping this, not assumed - skipping
  this block still reaches a working interactive shell, just without
  preemption (`uptime` would report a static count in this mode, a
  real, minor, documented limitation).
- Re-verified on QEMU, now checking ticks genuinely increase (88 → 214
  a few seconds later) to confirm the normal path still works, not just
  "didn't crash." A forced `discovery=None` + `ramfb` test (the actual
  Parallels shape) showed the complete intended sequence end to end:
  framebuffer console live → clean virtio-blk skip → clean GIC/timer
  skip → shell ready → a real working userland shell prompt. Zero
  aborts. Not yet re-confirmed on real Parallels hardware.

## GOP framebuffer console, round three: it renders real text on Parallels, and directly confirmed the virtio_mmio crash

**The goal:** with the console-fallback reorder in place, the user
tested a third time. Real progress - genuinely readable kernel text
rendered live on real Parallels hardware after `exit_boot_services`, a
first for this project - but the boot still halted, this time with an
exception report as the last thing printed.

- The rendered exception (`EXCEPTION vector=4 esr_el1=0x96000010
  far_el1=0xa000000 elr_el1=0xbba94c68`) decodes to EC `0x25` (Data
  Abort, same EL) with DFSC `0x10` (Synchronous External abort - a real
  bus fault) at `FAR_EL1 = virtio_mmio::SLOT_BASE` exactly - direct,
  decoded proof (not just a strong suspicion) that the virtio-mmio
  magic-value scan crashes real Parallels hardware on its very first
  read.
- The freeze this time was total, not just a lost console: `init_storage()`
  runs unconditionally after the console fallback chain, and
  `virtio_blk::Device::discover()` goes through the identical
  `virtio_mmio::find_device` scan - so the console reorder alone wasn't
  enough, the disk driver's own use of the same unsafe scan was always
  going to hit the same wall moments later.
- **Fix:** a new `virtio_mmio_probe_safe` flag (`true` only when a
  byte-stream console was found via devicetree/ACPI/PCI - the one
  platform this scan has ever been confirmed safe on) now gates *every*
  caller of `virtio_mmio::find_device`, both `try_virtio_console` and
  virtio-blk discovery. `virtio_mmio.rs`'s doc comments were corrected -
  the old claim that unbacked reads "read as 0" on real hardware was
  never confirmed, and is now confirmed wrong.
- Re-verified on QEMU across three scenarios: the normal ACPI-console
  regression pass (virtio-blk still initializes normally, confirmed
  against both FAT16 vvfat and a real FAT32 image with working `ls`/
  `cat`), and a forced `discovery=None` + `ramfb` test simulating the
  actual Parallels shape end to end - framebuffer console live, a clean
  "skipping virtio-blk" message, and a fully working interactive shell
  prompt. Zero aborts across all three. Not yet re-confirmed on real
  Parallels hardware.

## GOP framebuffer console, round two: display-write visibility confirmed, virtio-console MMIO scan reordered out of the way

**The goal:** with the `open_protocol_exclusive` fix in place, the user
tested again on real Parallels hardware. Progress - GOP discovery now
succeeds (`GOP framebuffer @ 0x20000000, 1024x768, stride=1024,
format=Bgr`) and boot reaches further than before - but the screen
still froze, with no framebuffer console output ever appearing.

- **A temporary raw full-framebuffer fill diagnostic** (`0xff` to every
  byte, placed right after the MMU switch, bypassing `fbconsole.rs`/
  `font.rs` entirely) isolated the question that mattered most: does a
  direct write to this physical address actually reach the display at
  all, given that a real GPU might need an explicit flush/present step
  unlike QEMU's `ramfb`. Verified visible on `ramfb` first (solid white
  via QMP screendump), then handed to the user for real hardware.
- **Result: solid white screen on real Parallels hardware** - confirming
  the MMU mapping and direct-write display visibility both work, no
  flush needed. But the screen stayed solid white, frozen - meaning
  execution never reached the actual framebuffer-console rendering.
- **Root cause: `try_virtio_console()` ran immediately afterward, and
  its MMIO scan carries an unconfirmed assumption** -
  `virtio_mmio.rs`'s `find_device` reads a magic-value register at 32
  fixed QEMU-specific addresses, with a comment asserting (never
  actually confirmed) that an unpopulated slot "reads as 0" on real
  hardware. A real bus fabric commonly raises an external abort for a
  read to genuinely unbacked device-memory space instead. With no
  console installed yet at that point on Parallels, a fault there is
  completely silent.
- **Fix: reordered the fallback chain** so the now-hardware-validated
  framebuffer console is tried before `try_virtio_console`, not after -
  justified by independent evidence (`pci.rs`'s device inventory) that
  virtio-console doesn't exist on Parallels at all, so demoting it costs
  nothing there. Re-verified on QEMU: the forced-fallback `ramfb` test
  and the normal ACPI-console regression pass are both unchanged. Zero
  aborts. Not yet re-confirmed on real Parallels hardware.

## GOP framebuffer console fix: `open_protocol_exclusive` was disconnecting Parallels' own boot console

**The goal:** the user tested the framebuffer console (below) on real
Parallels hardware and it still didn't work - a screenshot showed
devicetree/ACPI/PCI discovery and the PCI device dump rendering
normally, then nothing further, not even `framebuffer::discover()`'s own
unconditional success/failure log line.

- Root cause, found by reading the `uefi` crate's own doc comment rather
  than guessing: `framebuffer.rs` opened `GraphicsOutput` with
  `open_protocol_exclusive`, which is specified to forcibly disconnect
  any driver holding the protocol `ByDriver` (the crate's own example:
  "opening the SERIAL_IO_PROTOCOL exclusively will disconnect the
  console driver from it"). On real Parallels hardware, firmware's own
  text console holds GOP `ByDriver` to render the boot screen - so the
  very first call into `discover()` silently killed the visible console
  before anything else could print. QEMU's `ramfb` test never caught
  this because it always ran with `-display none`, so there was no
  console driver attached to GOP to disconnect.
- **Fix:** switched to `OpenProtocolAttributes::GetProtocol` via the
  `unsafe` generic `uefi::boot::open_protocol` - a read-only, non-owning
  open, safe here since `discover()` only reads `ModeInfo`/`FrameBuffer`
  once and never touches the `GraphicsOutput` object again.
- Re-verified end to end on QEMU after the fix: GOP discovery still
  succeeds identically, the forced-fallback screendump still renders
  boot messages and the shell's banner/prompt correctly, and a full
  regression pass on the normal ACPI-console dev loop is unchanged. Zero
  aborts. **Not yet re-confirmed on real Parallels hardware** - that
  remains the next step.

## GOP framebuffer console: a fifth, better-grounded lead for Parallels output

**The goal:** find a real answer for Parallels console output after
virtio-console (below) was confirmed a dead end there. Prompted by the
user asking for research into how other OSes (Linux/FreeBSD) handle a
console on Parallels ARM64, given that Linux is known to run there.

- Deep research (a forked subagent, independently re-verified rather
  than trusted wholesale) turned up two claims. One - a specific PCI
  device ID mapping for Parallels' proprietary "ToolGate" mechanism -
  turned out to be unsourced by its own citation and was discarded. The
  other held up under direct verification: a FreeBSD forum thread
  (https://forums.freebsd.org/threads/parallels-on-macos-apple-silicon-freebsd-14-stuck-on-virtio_gpu.96762/)
  shows a real FreeBSD boot log on Parallels ARM64 with `VT: Replacing
  driver 'efifb' with new 'virtio_gpu'` - direct confirmation that a
  generic UEFI GOP framebuffer (`efifb`) drives early console output on
  that exact platform, and that Parallels' own VM config only offers two
  "video type" options (a proprietary GPU or VirtIO GPU) with no serial
  option at all. This matches this project's own Parallels boot
  screenshots, which already show UEFI graphics output working.
- **New module: `kernel/src/framebuffer.rs`** - discovers
  `EFI_GRAPHICS_OUTPUT_PROTOCOL` (a standard, fully-specified UEFI
  protocol, unlike every previous console mechanism this project has had
  to guess an address or convention for) during boot services, returning
  the framebuffer's physical base/size, resolution, stride, and pixel
  format. Only `Rgb`/`Bgr` (4 bytes/pixel, fixed known layout) are
  supported - `Bitmask`/`BltOnly` are rejected outright, since `BltOnly`
  specifically has no direct-memory-access path usable after
  `exit_boot_services` at all.
- **New module: `kernel/src/font.rs`** - a public-domain 8x8 bitmap font
  (`dhepper/font8x8` on GitHub, itself based on Marcel Sondaar/IBM's
  public-domain VGA fonts), downloaded verbatim via `curl` rather than a
  summarizing fetch specifically to avoid silent transcription errors in
  hex glyph data, then mechanically sliced down to the 95 printable-ASCII
  glyphs (0x20-0x7E) and embedded as a `const` array.
- **New module: `kernel/src/fbconsole.rs`** - a `Write`-implementing text
  console over the raw framebuffer: draws glyphs on a fixed character-cell
  grid, tracks a cursor, and scrolls via a raw `ptr::copy` pixel-row
  memmove directly in the framebuffer (deliberately no text buffer -
  matches this kernel's zero-heap discipline). Write-only: no keyboard
  driver exists in this kernel at all yet, a real gap independent of this
  console.
- **`console.rs` gained a `Framebuffer` variant** and an `is_installed()`
  accessor, so `main.rs` can gate the framebuffer console as a genuine
  last resort - tried only once devicetree/ACPI/PCI *and* virtio-console
  have all failed, since a real byte-stream console (which also gets
  input) is strictly more capable whenever one exists.
- **`mmu.rs::install_identity_map` gained an optional `framebuffer`
  argument.** Most of the time this needs no new mapping at all - on
  QEMU's `ramfb` device, the framebuffer address already falls inside the
  discovered RAM span, so the existing RAM loop covers it for free. Only
  if a framebuffer's containing 1GB block is *still* unmapped after that
  loop does this add one more Device-nGnRnE block for it (same
  convention as the existing fixed low-1GB device block, just at
  whatever address the framebuffer actually reports) - a real
  possibility on hardware this has never been tested against, not yet
  confirmed either way.
- **QEMU testing needed a real display device, and `-nographic` doesn't
  provide one at all** (confirmed by direct testing: `NoGop`). Verified
  instead with `-device ramfb -display none -serial file:...` (a
  RAM-backed, direct-access framebuffer QEMU builds specifically for
  headless use) plus a QMP `screendump` HMP command to capture the
  rendered output as a `.ppm` image for visual inspection - a new
  verification technique for this project, since every prior console
  driver could be checked through its own text output alone.
  `virtio-gpu-pci` was also tried and confirmed to report `BltOnly` under
  this QEMU/OVMF combination - a real, confirmed case of `discover()`'s
  pixel-format rejection actually triggering, not just a theoretical
  branch.
- **Confirmed working, not just "renders something":** a boot-time
  screendump (with a temporary `if true` override, matching this
  project's established technique for testing a fallback that QEMU's own
  ACPI console would otherwise always win over first) showed correctly
  rendered kernel boot messages and the loaded shell program's own
  banner/prompt - proving both `console::println!` and the shell's
  userland `putc` syscall reach the framebuffer, not just kernel-side
  text. A second run added a temporary 90-line print loop to force the
  scroll path: the screendump showed a clean, correctly-ordered scrolled
  view with no corruption or ghosting. Both temporary overrides were
  reverted before committing. Zero aborts in `-d int` cross-checks across
  both runs. A full regression pass on the normal QEMU dev-loop config
  (`-nographic`, real ACPI/PL011 console, piped-stdin `help`/`uptime`)
  confirmed no change in behavior when a byte-stream console exists -
  GOP is still discovered and logged, but the framebuffer console never
  installs, exactly as designed.
- **Still coarse, worth knowing before building on this:** no colour, no
  ANSI escape parsing (the shell's `clear` command's escape sequence just
  draws junk glyphs here instead of clearing the screen); no keyboard
  input at all (this console is write-only, and this kernel has no
  keyboard driver of any kind yet - a gap independent of this milestone);
  the MMU's device-block fallback path for a framebuffer outside the
  discovered RAM span has never been exercised against real hardware,
  only reasoned about; and confirmation against actual Parallels hardware
  is still pending - this was built and verified against QEMU's `ramfb`
  only, the same "confirmed on QEMU, awaiting real-hardware confirmation"
  posture every other console mechanism in this project has gone through
  first.

## Parallels console: virtio-console confirmed not applicable, with real hardware evidence

**The goal:** resolve the one open question the virtio-console milestone
(below) left for the user - does `try_virtio_console` actually find and
drive a device on real Parallels hardware. The user booted the real
`esp.hdd` on real Parallels-on-Apple-Silicon hardware and reported back;
this entry covers what that testing found and the diagnostic built to
make sense of it.

- Real Parallels boot confirmed devicetree/ACPI/PCI 16550 all fail
  exactly as already documented, and showed no visible output at all
  afterward - inherently ambiguous on its own, since the UEFI graphics
  console only renders during boot services, so "the driver ran and
  found nothing" and "the driver ran and hung" look identical on that
  screen.
- The user's separately configured Parallels "Serial Port" device
  (output to a file) received nothing at all, not even boot-firmware
  noise - unlike QEMU, where EDK2 opportunistically mirrors its own
  debug output onto any attached virtio-serial chardev. Inconclusive on
  its own (this firmware build might just not do that), so it ruled
  nothing in or out.
- **New permanent diagnostic: `pci::log_all_devices`
  (`kernel/src/pci.rs`)**, reusing the same boot-services
  `PciRootBridgeIo` walk `discover_uart16550` already proved safe on
  this hardware (reaching `NoSerialDevice` there, not `NoRootBridge`,
  was already proof the walk itself works). Logs every PCI device's
  vendor:device and class:subclass through the still-working pre-exit
  UEFI console, whenever all three normal console-discovery mechanisms
  fail - cheap, read-only, and adds no noise to the normal QEMU boot
  path.
- **The real Parallels PCI inventory this produced**: an Intel HD Audio
  controller, an Intel USB2 controller, an NEC USB3 controller, a
  virtio device (vendor `0x1af4`) with device ID `0x1000` -
  **virtio-net, not virtio-console** (which would be device ID `0x1003`
  or `0x1043`, neither present) - and one unclassified device under
  Parallels' own PCI vendor ID (`0x1ab8`, device `0x4000`, class
  `0xff`).
- **Conclusion: Parallels' serial port is very likely a proprietary
  Parallels device, not virtio-console at all** - no public
  specification exists for it. Reverse-engineering it (blind
  register/BAR probing against an undocumented protocol) was considered
  and explicitly declined - an open-ended task with no guaranteed
  payoff, categorically different from implementing a documented spec.
  A deliberate stopping point, not an assumption.
- A second, smaller finding from the same round of testing: the
  `esp.hdd` "opens as a folder" attachment concern that prompted this
  investigation was never a real problem - the user's Parallels version
  just labels the file-open dialog's button "Open" instead of "Choose."
  Confirmed by the same boot log successfully reading `INIT.CFG`/the
  shell binary off the real disk.

## virtio-console — a real transmit-only driver, confirmed on QEMU

**The goal:** the real lead flagged (and deliberately deferred) for
Parallels console output — `kernel/src/virtio_console.rs`, a fourth
console-discovery mechanism reusing `virtio_mmio.rs`'s existing
transport, modeled directly on `virtio_blk.rs`'s discover/init/one-
virtqueue/poll-based-completion shape.

- Discovery, feature negotiation (`VIRTIO_F_VERSION_1` only), and
  transmitq0 (queue 1) setup, mirroring `virtio_blk.rs` closely.
  Receiveq0 (queue 0) deliberately left unconfigured - transmit-only,
  matching the plan this milestone started from.
- New `Console::Virtio` variant: `write_str` batches through a local
  buffer with `\n`->`\r\n` translation and sends chunked virtqueue
  transfers (a full virtqueue round trip per `Device::write` call makes
  per-byte sends too expensive for whole log lines); `write_byte` sends
  one byte per call (used for the userland shell's character-at-a-time
  output); `read_byte` always returns `None` - no receive path exists.
- **A real placement constraint found while building this, not assumed
  going in:** unlike devicetree/ACPI/PCI (which install their console
  immediately after `exit_boot_services`), virtio-mmio discovery needs
  the device region mapped under this kernel's *own* translation tables,
  which only happens after `mmu::install_identity_map`. `try_virtio_console`
  in `main.rs` therefore runs later than the other three - a real,
  accepted consequence: boot messages between `exit_boot_services` and
  there are lost on a virtio-console-only platform.
- **Verified end to end on QEMU**, using the same kind of temporary,
  documented source-level force this project used to originally verify
  `exceptions.rs` (QEMU's default ACPI-first boot never organically
  reaches this fallback): discovery, feature negotiation, virtqueue
  setup, and real bytes reaching the host chardev all confirmed, `\r\n`
  bytes verified in the raw output via `xxd`, and the normal (unforced)
  boot path re-confirmed unaffected afterward. New `make
  run-virtio-console` Makefile target for future testing. Zero aborts in
  `-d int` cross-checks.
- **A genuine surprise along the way:** `-machine virt,acpi=off`, tried
  first as a way to organically force all three existing mechanisms to
  fail, instead made *devicetree* discovery succeed (this OVMF build
  apparently advertises a DTB when ACPI is disabled) - a real, useful
  finding about this specific firmware configuration, not the forcing
  mechanism actually needed here.
- **Parallels itself remains unconfirmed** - this environment has no way
  to boot real Parallels hardware. Whether Parallels exposes its
  console via virtio-mmio at all (vs. virtio-pci), and at the same
  address range this QEMU-confirmed driver assumes, is a real open
  question only a real Parallels boot can answer.
- **Still transmit-only, no RX**, deliberately - a receive virtqueue
  (symmetrically simpler than transmit) is the natural next step once
  Parallels itself is confirmed reachable this way.

## Phase 8 — `mv`, and the last real correctness risk in the write-support arc

**The goal:** `mv <src> <dst>`, the last cheap command-level win left in
the "close up the easy write-support commands" arc (phases 4-7) before
moving on to bigger work.

- `Fs::mv` reuses the file/directory's *existing* cluster chain rather
  than reading and rewriting content: locate `src`'s entry, insert a new
  entry for `dst` with the same cluster/size/kind, then free `src`'s old
  entry - same "write the new thing before touching the old one"
  ordering as `write_file`'s overwrite path, so a failure partway
  through (most likely `Error::DirectoryFull` on `dst`'s parent) never
  leaves `src` half-deleted. `dst` must not already exist - `mv` refuses
  rather than overwriting it or moving `src` inside it if `dst` happens
  to be an existing directory, narrower than a real `mv`'s full
  semantics.
- **The one real correctness risk, caught by design rather than by a
  crash:** when a *directory* moves to a *different* parent, its own
  `..` entry has to be patched to point at the new parent (or cluster
  `0`, root's convention, if the new parent is root) - otherwise a
  moved directory's `cd ..` would keep resolving to its *old* parent
  forever, silently. This is the identical cluster-`0`-means-root
  convention from phase 3c's `Fs::find`, reapplied on a write path
  rather than reintroduced as a new bug. Reused `patch_entry_cluster_size`
  (phase 6) to make the fix, rather than writing a new low-level sector
  patcher for it.
- One new syscall, `fs_mv` (14, `(src ptr, src len, dst ptr, dst len)`),
  and a new `mv <src> <dst>` shell builtin - the cheapest of the write
  commands to add on the shell side, since it's a single syscall call
  with no buffer/content handling at all, unlike `cp`.
- **Confirmed working end to end, with the `..`-fixup specifically
  exercised, not just reasoned about:** a same-directory rename; a
  cross-directory move of a plain file; a cross-directory move of a
  *directory* containing its own subdirectory, followed immediately by
  `cd`-ing into the moved directory and back out with `cd ..` - which
  correctly landed at the *new* parent, not the old one; renaming a
  directory in place (same parent) and confirming a doubly-moved nested
  directory's own `..` still resolved correctly afterward; destination-
  already-exists, missing-source, and missing-destination-parent all
  correctly rejected with the source left untouched. Persistence
  confirmed by an actual reboot - all of the above state, including the
  moved/renamed directory tree, was still correct on a fresh mount.
  `make run` (FAT16, no mount) still degrades gracefully. Zero aborts in
  `-d int` cross-checks across every session.
- **Still coarse:** no move-into-an-existing-directory-keeping-basename
  semantics (real `mv`'s most common shortcut); no cycle detection (`mv`
  a directory into its own descendant isn't guarded against); same
  8.3-short-name constraints as `mkdir`/`touch` apply to `dst`'s name.

## Phase 7 — `cp`, pure shell-side plumbing over existing syscalls

**The goal:** `cp <src> <dst>`, the next item phase 6's own changelog
entry and the roadmap parking lot both flagged as newly buildable now
that files can hold real content.

- **No new syscall, no kernel changes at all.** `cmd_cp` reads `src`'s
  entire content into a local stack buffer via the existing
  `fs_read_file` (the same syscall `cat` already uses), then writes
  that buffer to `dst` via the existing `fs_write_file` (phase 6) -
  creating `dst` if it doesn't exist, replacing it if it does, same
  semantics as `write`. Pure shell-side composition of two primitives
  that were already there.
- **Copying a file onto itself is safe by construction, not a special
  case.** The read completes in full, into the shell's own buffer,
  before the write ever starts - there's no window where a partial
  write could clobber a read still in progress.
- **Refuses rather than silently truncates when a source file is too
  large for the shell's read buffer** — a genuinely different judgment
  call than `cat`'s, which prints a truncated prefix with a notice.
  `cat` displaying an incomplete file is merely incomplete; `cp`
  producing an incomplete copy would be a *wrong* copy, so it errors
  outright instead.
- Confirmed working end to end against the real `esp.img`: copy to a
  new destination and to an existing one (overwrite), copy a file onto
  itself (content unchanged), copy a real pre-existing file
  (`INIT.CFG`) to a new name, copy into a subdirectory, and the usual
  error set (missing source, destination is a directory, missing
  destination parent) all correctly handled. `make run` (FAT16, no
  mount) still degrades gracefully. Zero aborts in `-d int`
  cross-checks. No new persistence check needed beyond what phase 6
  already established for `fs_read_file`/`fs_write_file` themselves -
  `cp` adds no new on-disk code path, only a new caller of two already
  reboot-tested ones.
- **Still coarse:** copy size is bounded by the shell's read buffer
  (256 bytes, same as `cat`'s); no recursive directory copy, no `-r`
  flag or any flags at all; no `mv`.

## Phase 6 — `write`, the first way to put real content into a file

**The goal:** close the gap phase 5 left open — every file this kernel
could create was permanently zero bytes, since `touch` only ever
produces empty files. `write_file` is the "actual blocker for `cp`,
output redirection, and anything else that needs a file to hold more
than zero bytes" that phase 5's changelog entry and the roadmap parking
lot both flagged.

- `Fs::write_file` creates a file with exactly the given content, or
  fully replaces (not appends to) an existing file's content. Ordering
  matters: the new cluster chain is allocated and written *before*
  anything about an existing file is touched (freeing its old chain,
  patching its directory entry), so a failure partway through never
  frees or unlinks a file that was already there.
- Two new private helpers: `write_chain` (allocates and writes a fresh
  cluster chain for arbitrary-length data, linking each cluster to the
  next via `write_fat_entry` as it goes) and
  `patch_entry_cluster_size` (rewrites just an existing entry's cluster
  and size fields in place, leaving name/attribute/timestamps alone —
  what makes overwriting different from creating).
- One new syscall, `fs_write_file` (13, `(path ptr, path len, data ptr,
  data len)`), and a new `write <file> <words...>` shell builtin that
  joins the remaining words with spaces (same style as `echo`) and
  writes the result as the file's entire content.
- **A real bug found immediately by testing, not by inspection:**
  `write <file>` with no content words (a legitimate "truncate to
  empty" case, exactly matching `touch`'s own empty-file semantics)
  failed with a generic disk error instead of succeeding. Root cause:
  the syscall's argument-sanity check (`valid_user_range`) rejected any
  zero-length buffer, correct for `fs_list_dir`/`fs_read_file`'s output
  buffers (a zero-length destination is pointless there) but wrong for
  `fs_write_file`'s *input* data, where empty is a real, meaningful
  value. Fixed with a second check, `valid_user_range_allow_empty`,
  used only for the data argument (the path argument still can't be
  empty).
- Confirmed working end to end against the real `esp.img`: create a
  file with content, `cat` shows it exactly; overwrite with shorter
  content, `cat` shows only the new content (no stale trailing bytes
  from the longer original); the empty-write fix specifically
  re-tested and confirmed fixed; writing to an existing directory or a
  missing parent both correctly rejected; a genuine reboot-and-remount
  persistence check (write, reboot, `cat` still shows the content); no
  corruption of pre-existing files; `make run` (FAT16, no mount) still
  degrades gracefully. Zero aborts in `-d int` cross-checks across
  every session.
- **Still coarse:** every write is a full replace, no append and no
  partial/offset writes; content is bounded by whatever the caller can
  fit in one buffer (the shell's `write` command specifically is capped
  by its 128-byte input line, so it can only ever produce a single
  FAT32 cluster's worth of content on this test image — `rm`'s
  multi-cluster cluster-chain-freeing loop, added in phase 5, remains
  logically implemented and reasoned-through but still not exercised by
  an end-to-end test, since nothing in this kernel can yet create a
  file spanning more than one cluster). No `cp`, no output redirection
  yet — those need shell-side plumbing this syscall alone doesn't
  provide (see `ROADMAP.md`'s parking lot).

## Phase 5 — file lifecycle: `touch`/`rm`

**The goal:** round out phase 4's directory-only write support with the
file equivalent — create and remove files, not just directories.

- `Fs::touch` turned out simpler than `Fs::mkdir`: a real FAT32 empty
  file needs no allocated cluster at all (a directory entry with
  starting cluster `0` and size `0` is a valid empty file per spec), so
  it's just one `insert_dir_entry` call, no `find_free_cluster`/
  `zero_cluster`/`.`/`..` writes. Succeeds as a no-op if the file already
  exists (no RTC to update a modification time with, so "no-op" is the
  honest approximation of real `touch`'s behavior there).
- `Fs::rm` mirrors `Fs::rmdir`'s shape, plus one thing `rmdir` never
  needed: freeing the target's entire cluster chain (a loop over
  `next_cluster`/`write_fat_entry`) before freeing its directory entry -
  a no-op for an empty file, but real for anything with content once a
  future "write file contents" syscall exists.
- Two new syscalls, `fs_touch`/`fs_rm` (11/12, path pointer/length only),
  and matching `touch`/`rm` shell builtins.
- **A latent bug caught by reasoning, not by testing:** `Fs::find`'s
  cluster-`0`-means-root substitution (from phase 3c) applied to *every*
  resolved entry, not just directories - harmless before this milestone
  (nothing but a `..` entry ever had cluster `0`), but `touch` was about
  to make "cluster `0`, and it's a file" common. Fixed by gating the
  substitution on `is_dir` before writing any test that could have hit
  it.
- **Still no way to write content into a file** - `touch` only ever
  produces zero-byte files. `cp`/output redirection need a real
  "write file contents" syscall this project doesn't have yet.
- Confirmed working end to end against the real `esp.img`, including the
  same reboot-and-remount persistence check as phase 4, `rm`/`rmdir`
  correctly refusing each other's target (a directory vs. a file), and
  no corruption of pre-existing files.

## A shared syscall-ABI crate

Every "known rough edges"/"next milestone" note since phase 3c had
flagged the same thing: syscall numbers and sentinel values were
hand-duplicated between `kernel/src/syscall.rs`'s dispatch table and
`shell/src/main.rs`'s caller, kept in sync only by convention. Fixed
with a third workspace member, `syscall-abi/` — a plain `#![no_std]`
library crate holding nothing but `pub const` syscall numbers and
sentinel values, no logic. Both `kernel` and `shell` now depend on it
via a path dependency and reference constants directly
(`syscall_abi::FS_MKDIR`, etc.) instead of local, independently-numbered
consts — a future syscall added on one side with the wrong number
literally fails to compile on the other rather than silently
misbehaving at runtime. Confirmed safe against this project's specific
relocation risk (every value is a scalar `u64` const, inlined as an
immediate at the use site under both targets — fundamentally different
from the `core::fmt`/slice-literal-comparison bug, which is specifically
about pointers to literal `.rodata` data).

Also folded in during the same stretch of work: a real UX bug where
every `fs_*` syscall collapsed "no filesystem is mounted this boot" and
"the filesystem is mounted but this operation failed" into the same
`u64::MAX` sentinel, making every disk command on `make run`'s FAT16
disk look identical to a genuinely broken path. Fixed by splitting the
sentinel (`NO_FS`, `u64::MAX - 1`, distinct from `FS_ERROR`) so the
shell can print an explicit "no filesystem mounted" message instead.

## Phase 4 — first filesystem write support: `mkdir`/`rmdir`

**The goal:** cross the write-support line phase 3 deliberately drew, for
the narrowest useful case — creating and removing empty directories — not
the full write surface (`rm`/`touch`/`cp`/`mv`/redirection) at once.

- `virtio_blk::Device` gained `write_sector`, sharing a `submit_request`
  helper with `read_sector` (the only real difference between the two
  requests is the data descriptor's write-flag direction and the
  request-type field).
- `fat32.rs` gained `write_fat_entry` (keeps every FAT copy in sync, not
  just the first — reads only ever needed the first), `find_free_cluster`,
  `zero_cluster`, and `write_raw_entry`, plus `Fs::mkdir`/`Fs::rmdir`
  themselves.
- Two new syscalls, `fs_mkdir`/`fs_rmdir` (9/10, path pointer/length
  only), and matching `mkdir`/`rmdir` shell builtins.
- **Deliberately narrow, not a full write implementation:** no
  directory-extension (a full parent directory makes `mkdir` fail rather
  than growing it), no file creation/deletion, no `cp`/`mv`, and a
  conservative 8.3 short-name character set (ASCII alphanumerics plus
  `_`/`-` only) for names this kernel creates.
- Confirmed working end to end against the real `esp.img`, including a
  genuine reboot-and-remount persistence check (not just a live
  in-memory one), root-removal and already-exists rejection, and
  no corruption of pre-existing files. The on-disk write ordering each operation follows is deliberate
  (claim-before-use for `mkdir`'s cluster allocation,
  check-everything-before-writing-anything for `rmdir`).

## Phase 3 — a fully functional shell with disk commands

**The goal:** `ls`, `cat`, `cd`, `pwd` — a shell that can actually browse
and read the filesystem it's running from, not just talk to the console.

**Why this is bigger than phase 2, and can't be shortcut:** every disk
read so far happens during the UEFI boot-services window, before
`exit_boot_services` — a one-shot, one-way door. There is no way to reach
back into UEFI's filesystem protocol once the shell is actually running;
"disk commands" by definition means reading files *after* boot, which
means finally building the runtime storage stack that's been deliberately
deferred twice already (once in the phase-1 shell milestone, again in the
disk-loading milestone) rather than a shortcut on top of what exists. This
phase is really three dependent stages:

### 3a. A real block device driver

- **Transport: virtio-mmio, confirmed and deliberately chosen over
  QEMU's own default.** Addresses confirmed via the same devicetree-dump
  technique as GICv2/the timer (32 slots, `0xa000000`, `0x200` apart).
  Worth recording since it wasn't the obvious path: a plain
  `-drive ...,media=disk` with no `if=`/`-device` actually auto-attaches
  as **virtio-blk-pci**, not virtio-mmio — reaching that at runtime would
  need this kernel's own PCI/ECAM config-space walk (a real subsystem on
  its own, comparable to writing PCI enumeration a second time, since the
  existing `pci.rs` is boot-services-only). The Makefile now attaches the
  drive as virtio-mmio explicitly instead, sidestepping that entirely.
  Modern (non-legacy) register interface, also deliberately chosen and
  verified via direct QEMU-monitor memory peeks before any driver code
  was written — including a real bug in the diagnostic process itself (a truncated
  monitor read that briefly looked like "no block device exists at all").
  Parallels' own virtio-mmio behavior is still unconfirmed — same open
  question already on record for virtio-console.
- **Driver scope, as built:** device discovery, feature negotiation (just
  `VIRTIO_F_VERSION_1`), one virtqueue, synchronous polling block reads.
  Write support stayed out of scope, as planned at the time (see phase
  4, above).
- Confirmed working end to end: reads sector 0 back and checks the real
  MBR boot signature, not just "no error returned." See
  `kernel/src/virtio_mmio.rs`/`kernel/src/virtio_blk.rs`.
- **Kernel-resident, not a user-space driver process — a deliberate,
  explicit choice, not an oversight.** `docs/research/research-minix-boot.md`
  raised a real fork here: writing virtio-blk (and eventually
  virtio-console) as an isolated EL0 driver process would be a concrete
  step toward this project's stated microkernel goal, using the driver as
  the forcing function for dynamic task creation and real IPC. Decided
  against, for now — that would pull the process-model/IPC work (see
  `ROADMAP.md`'s parking lot) into phase 3's critical path, and phase 3's
  actual goal is disk commands working at all. Revisit once there's more
  than one reason to want driver isolation; virtio itself doesn't
  require it.

### 3b. A filesystem reader

- **Target format: FAT32, as planned** — matches `make image`'s
  `hdiutil -fs FAT32` output, what Parallels ultimately boots from too.
  Real surprise along the way: `make run`'s fast dev-loop disk
  (`fat:rw:esp`, QEMU's `vvfat`) turned out to be **FAT16**, confirmed by
  decoding its BPB by hand before writing any parser code (`BS_FilSysType`
  literally reads `"FAT16   "`) — `make run-image` (Makefile target)
  boots the real `esp.img` instead, since `run`'s disk can never satisfy
  a FAT32 mount.
- **Decided: hand-rolled, not a crate** — turned out to be more than a
  style preference: this reader runs after `exit_boot_services`, where
  the global allocator is no longer valid, and every `no_std` FAT crate
  surveyed assumes an allocator is reachable somewhere in its stack. A
  hard constraint, not just precedent.
- **A second real surprise, since resolved:** this project's own
  `\EFI\OUROBOROS\` directory name didn't fit FAT's 8.3 short-name limit
  (9 characters) — real FAT32 formatters handle that with a long-filename
  (LFN) entry this reader doesn't parse. Resolved at the start of 3c by
  renaming the directory to `\EFI\OUROBORO\` (8 characters) rather than
  implementing LFN parsing — this project controls the name, so once 3c's
  actual need (the shell navigating there) was concrete, renaming was the
  cheaper, more honest fix. `fat32.rs` still has no LFN support in
  general; any *other* 9+ character name is still unreachable.
- Confirmed working end to end: lists `\EFI\BOOT`, reads `BOOTAA64.EFI`
  back (a real multi-cluster file, not a single-block special case) and
  checks its exact size and PE header magic against the real built
  binary. See `kernel/src/fat32.rs`.

### 3c. New syscalls + the commands themselves

- **Syscall shape, as built:** `fs_list_dir`/`fs_read_file` (7/8), each
  taking `(path ptr, path len, buf ptr, buf len)` and writing into the
  caller's buffer directly, rather than the originally-sketched
  `open_dir`/`read_dir`/`open_file`/`read_file`/`close` handle-based
  shape — simpler, and sufficient since nothing here needs a persistent
  open handle across multiple calls. This is also what pushed the
  syscall ABI itself from 1 argument to 4 (`x0`-`x3`).
- **All four commands built, all read-only, matching the original
  target:** `ls [path]` (`fs_list_dir`), `cat <file>` (`fs_read_file`),
  `pwd` (shell-local `cwd` state, no syscall), `cd <path>` (shell-local
  state + `fs_list_dir` for validation, no dedicated "exists" syscall).
- **Two real bugs found by testing the actual commands, not by
  inspection** - a slice/string-vs-literal comparison (`cwd_bytes != b"/"`)
  crashed for the same underlying reason `core::fmt` does (a data
  reference computed for link-time base `0x0`), and a FAT32 `..`-entry
  convention (cluster `0` means "root," not root's real cluster number)
  that wasn't handled hung the *entire system* - masked-IRQ syscall
  context, nothing left to preempt a runaway computation. Both fixed;
  `shell/src/main.rs` also gained path normalization (`normalize_path`)
  as a direct result, collapsing `.`/`..` instead of letting `cwd`
  accumulate them literally.

**Deliberately out of scope at the time** (later picked up as phases
4/5, or still open — see `ROADMAP.md`): any write support (`mkdir`,
`rm`, `touch`, `cp`, `mv`, output redirection — writing to a real
filesystem is a meaningfully bigger risk than reading, and doesn't block
anything read-only commands need); `stat`/`file`/`find`/`tree`; wiring
`loader.rs` itself to use the new runtime driver instead of
boot-services file I/O (boot-time loading already works and has no
reason to change).

## Phase 2 — real commands

`help`, `echo`, `uptime`, `clear`, with `uptime` backed by a real new
syscall (`get_ticks`) rather than being another echo demo.

## Phase 1.5 — the shell becomes a real process

Moved from a kernel-compiled EL0 blob to a genuine separate program,
loaded from disk at boot and selected by a config file — see
[`processes.md`](processes.md). Unplanned at the start of phase 1, but a
prerequisite for phase 2 meaning anything more than kernel demos.

## Phase 1 — interactive echo shell

Real UART input, a line editor, live character echo with backspace/DEL
handling.

## Phase 0 — boot infrastructure

UEFI entry, console discovery (devicetree/ACPI/PCI), exception vectors,
a real MMU identity map, GICv2 + timer-driven preemption, the syscall
boundary, and two-task preemptive round-robin scheduling. See
[`architecture.md`](architecture.md).
