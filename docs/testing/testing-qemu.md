# Running and testing Ouroboros on QEMU

The practical guide to booting Ouroboros under QEMU, the fast dev loop the whole
project relies on, from a single machine up to a **two-node cluster** on a shared
virtual network. Companion to [`manual.md`](../manual.md) (which covers *using* the
OS once it's booted) and [`testing-exfat.md`](testing-exfat.md) (the exFAT disk
rig). Every command here is a `make` target defined in the repository `Makefile`.

Prerequisites: `brew install qemu` (which also provides the aarch64 OVMF firmware
the targets point at) and macOS's `hdiutil` (for `make image`). For the ext2 test
disk, also `brew install e2fsprogs`.

Quit any QEMU instance with **`Ctrl+a x`**.

---

## 1. The fast single-machine runs

```sh
make run          # fastest loop - a vvfat-backed disk (FAT16!), no real FS
make run-image    # boots build/esp.img - a real FAT32 disk; disk commands work
```

The everyday gotcha: **`make run`'s disk is FAT16** (an artifact of QEMU's vvfat
driver), which the FAT32-only filesystem server can't mount, so every disk command
prints "no filesystem mounted" there. Use **`make run-image`** whenever you want
`ls`/`cat`/`write`/`exec` and the rest to actually work; it builds and boots
`build/esp.img`, a genuine MBR+FAT32 disk.

`make image` (re)builds `build/esp.img` on its own; the `run-image*` targets depend
on it, so they rebuild it as needed.

```sh
make run-el2      # `run` with the firmware handing off at EL2 (virtualization=on)
```

**`run-el2` is the Raspberry Pi's handoff on QEMU.** With `-machine
virt,virtualization=on` the guest has an EL2 and the firmware runs there, so
the kernel is entered at EL2 as the Pi's pftf firmware enters it, and every
`_EL1` register write after the exit would install nothing for the running
level. The kernel logs `running at EL2 after the exit` and then `dropped from
EL2 to EL1, on our own tables and vectors` (`kernel/src/el2.rs`); on a plain
`make run` the first line says EL1 and there is no second. QEMU's FADT names
`smc` as the PSCI conduit on this machine and `hvc` on the plain one, so
`shutdown` powers off on both. `make test-el1-drop` is the graded version
(the quick reference at the end).

---

## 1b. Driving the shell unattended (`scripts/drive-qemu.py`)

Every run above expects a human at the keyboard. `scripts/drive-qemu.py` removes
that: each argument is a `WAIT@@TYPE` step (wait for a regex to appear in *new*
guest output, then type a line), and it prints the transcript followed by the
abort count from QEMU's own `-d int` trace.

An empty `TYPE` waits without typing. A `TYPE` of **`<ENTER>`** types an *empty
line*, a bare Enter, which is how a prompt that must **refuse** an empty
answer gets tested. Without it every such rule was unreachable from this rig,
including `useradd`'s and `passwd`'s empty-password refusals.

```sh
python3 scripts/drive-qemu.py build/espext2.img \
    'login@@root' 'assword@@root' '# @@id' '# @@cat /etc/shadow'

# A prompt that must refuse an empty answer:
python3 scripts/drive-qemu.py build/espext2.img \
    'login@@root' 'assword@@root' '# @@useradd bob' \
    'New password@@<ENTER>' 'Retype@@<ENTER>'      # -> "password may not be empty"
```

**It refuses to boot an image that was not built from the tree as it is now.**
`make esp` stages `\EFI\ORBS\SRCID.TXT`, the git tree id of the working tree
(uncommitted changes and untracked files included, `docs/` and the rigs
`scripts/test-*` left out; DevTools's cpp and Edit source directories hashed
read only when staged). The tree is hashed before the build and after it, and
an edit in between fails the build rather than being stamped. Every image and
every rig's copy of one carries the stamp, the ext2 and exFAT data partitions
too (as `/etc/srcid`). `Guest` reads it from the image's bytes (or from the ESP
directory a vvfat rig boots), recomputes the tree's once per process, and exits
2 on a difference, on a missing stamp, or on two different stamps;
`scripts/run-guest.sh` makes the same check and exits 95. So every rig, both
drivers and `run-guest.sh` have the guard; the three shell rigs with a boot
retry loop also ask `srcid.py require` before it, so a refusal is not retried
as a failed boot. It replaced the rigs' comparisons of modification times
(removed 2026-10-09), which cannot see the case that matters: a mutation control builds
the mutant's image, `git checkout` restores the source, and every binary and
the image are still newer than anything those guards compare, so the next
direct run grades the mutant (2026-10-09, one hang and six debug runs).
Rebuild with `make image` (or the rig's own target, which does).
`OUROBOROS_STALE_OK=1` boots anyway, for driving an old image on purpose, and
says on stderr that the run is not a result. `python3 scripts/srcid.py check
<image>` asks the same question without booting.

This is what makes login, permission enforcement and `cpu` testable in a loop.

**Why it types one character at a time.** The PL011 the guest reads has **no RX
FIFO**, so a byte arriving while the guest is not polling is not queued. It is
gone. Piping a script straight into QEMU loses most of it. Two consequences,
both load-bearing:

1. Characters go out individually with a delay.
2. Each step matches only output produced **since the previous step**. Searching
   the whole buffer matches an *earlier* prompt and starts typing while the
   guest is still printing, which silently eats the first characters of the
   command: `cat /etc/shadow` arrives as `t /etc/shadow`, and the test fails
   for a reason that has nothing to do with the code under test.

A timeout prints which pattern it was waiting for, which is usually enough to
see whether the guest died or the prompt simply differs from the regex.

**The firmware hangs before its own `BdsDxe: loading Boot0001` and `BdsDxe:
starting Boot0001` lines about one boot in six on this host**, with no kernel output at all: the transcript ends
at the firmware's clear-screen and the first pattern waited for (`login:`)
times out. Measured 2026-09-20 (QEMU 11.1.1, edk2-stable202408): 1 hang in 6
bare boots, pauses between boots making no difference, and the same image
booting on every retry. Not attributed. Nothing of ours has run by then, so a
boot without that line is not evidence about the kernel: rerun it.
`scripts/test-keyboard-chain.sh` retries a boot whose transcript lacks the
`BdsDxe: starting` line, up to three times, and says so; a boot that reaches
it is never retried. This paragraph is the one statement of the hang; the
script and the Makefile point here.

**The nested shell keeps the keyboard.** The keyboard reverts, on its owner's
death, to the task that held it when `fg` handed it over (`PREVIOUS_OWNERS`
in `tasks.rs`), which is what lets a shell spawned from a shell run more than
one command. Misdiagnosed once (2026-09-06, "a builtin, no child") and fixed
on 2026-09-20. **`make test-keyboard-chain`** (`scripts/test-keyboard-chain.sh`)
runs the recipes below plus a fourth (four shells deep, `fg` back one level,
a kill, a Ctrl+C: the live shell two levels up must answer) and grades each
on the lines its negative control lacked; the target rebuilds the image
first (the Makefile is the authority on that). The first, by hand, on
`build/esp.img`:

```sh
python3 scripts/drive-qemu.py build/esp.img 'login:@@root' 'assword@@root' \
  '# @@exec /EFI/ORBS/SH.BIN' 'login:@@fg 6' '@@root' 'assword@@root' \
  '# @@cd /EFI' '# @@echo hi' '# @@pwd' '# @@ps' '# @@'
# expected: pwd prints /EFI (the nested shell's cwd) and ps shows
# "task 6: runnable" with task 0 blocked. The negative control, measured on
# the kernel before the fix: pwd prints / and ps shows task 0 runnable,
# task 6 blocked, because the boot shell answered.
```

The chain, three shells deep, with the middle one killed from below (a link
dying while NOT the owner): after Ctrl+C at the innermost prompt the keyboard
must reach the outer nested shell, not the boot shell. `$'\x03'` is zsh and
bash quoting for the raw Ctrl+C byte; under plain `sh` it is four literal
characters, the driver types those, and the run times out at the same step
as the negative control.

```sh
python3 scripts/drive-qemu.py build/esp.img 'login:@@root' 'assword@@root' \
  '# @@/EFI/ORBS/SH.BIN' 'login:@@root' 'assword@@root' '# @@cd /EFI' \
  '# @@/EFI/ORBS/SH.BIN' 'login:@@root' 'assword@@root' \
  '# @@exec /EFI/ORBS/SH.BIN' 'login:@@fg 8' '@@root' 'assword@@root' \
  '# @@kill 7' '# @@'$'\x03' '# @@pwd' '# @@ps' '# @@'
# expected: pwd prints /EFI (task 6 answered) and ps shows task 6 runnable
# with task 0 blocked. Negative control, measured with the splice loop in
# revert_input_owner_if removed: after "foreground task 8 terminated" no
# prompt ever comes back (the rig times out waiting for `# `), because the
# keyboard fell to the boot shell, blocked in wait on task 6.
```

Handing back down the chain: shell 7 (handed the keyboard by shell 6) hands
it back with `fg 6`, which pops 7 off the chain; 6 kills 7, then Ctrl+C at
6's prompt. The keyboard must reach the boot shell.

```sh
python3 scripts/drive-qemu.py build/esp.img 'login:@@root' 'assword@@root' \
  '# @@exec /EFI/ORBS/SH.BIN' 'login:@@fg 6' '@@root' 'assword@@root' \
  '# @@cd /EFI' '# @@exec /EFI/ORBS/SH.BIN' 'login:@@fg 7' '@@root' \
  'assword@@root' '# @@fg 6' '# @@kill 7' '# @@'$'\x03' '# @@pwd' '# @@'
# expected: pwd prints / (the boot shell answered). Negative control,
# measured on the kernel that pushed unconditionally (fg 6 from 7 made a
# cycle, and the kill spliced 6 onto itself): after "foreground task 6
# terminated" no prompt ever comes back, the keyboard stranded on the
# empty slot 6.
```

### A boot the firmware never hands over: INCONCLUSIVE

QEMU's own firmware sometimes stops before it starts the kernel: in its USB
boot (the transcript ends in `UsbBootExecCmd`, first seen 2026-10-04) or
just after its `Image type X64 can't be loaded` line (2026-10-21, on NVMe and
virtio boots alike). The cause of neither is known. A rig grading such a boot
would fail every guest check for a kernel that never ran, so since
2026-10-22 `drive-qemu.py` holds one classifier the rigs share:
`firmware_stalled(out, aborts)` answers True only when the kernel printed
nothing, the fault trace was read and is clean, and the last line (the
firmware's screen clears taken out) is one of those two. A kernel that
started and printed nothing ends on `BdsDxe: starting` and is still graded.
`boot_stalled(rig, boot, out, aborts)` logs every boot to
`scratch/firmware-stall-runs.log`, so a stall reads as a rate per boot, and
keeps a stalled transcript in `scratch/firmware-stalls/`; the rig then grades
none of that boot's guest checks (host-side preconditions still count), and
`verdict` exits 100 when a boot stalled and no check failed. Not a pass:
run it again. A boot that stalled on each of its last three runs
(`PERSISTENT`) is taken for a hang every run meets, such as a firmware
stopped by the rig's own disk, and its checks are graded and fail. `make test` runs `drive-qemu.py --self-test`. The rigs using it:
`test-usb-hub` (with its own run log, `scratch/usb-hub-runs.log`),
`test-boot-partition`, `test-volume-bound`, `test-probe-ioerr`, `test-blank-disk` (2026-10-23),
`test-ext2-blocks`, `test-long-set` and `test-valid-length` (built with it,
2026-10-22), and since 2026-10-25 the disk-trace rigs, `test-write-walk`,
`test-spawn-reads`, `test-listing-walk`, `test-dir-scan` and (2026-10-31)
`test-free-chain` and `test-alloc-batch`, through
`disktrace.boot`, which requires a name of its own for every boot
(`boot_stalled` refuses a label used twice in one run, empty, or holding a
space) and folds what the rig's `inspect` (of the guest's disk) and `check`
(of the transcript and reads) find into that boot's answer. A case, the
boots a rig compares, is INCONCLUSIVE only when a boot stalled and none of
its boots ran and failed (`disktrace.Tally.settle`, which counts the stalls
for the verdict), and the stalled boot's
QEMU log is kept gzipped beside its transcript; `make test` runs
`disktrace.py --self-test`. The other rigs still grade a stall as failed
checks, and `Guest.aborts()` prints `QEMU's firmware never started the
kernel` beside them (since 2026-10-25: `firmware_stalled` passes over QEMU's
own `terminating on signal` line, which until then hid the stall).

## 2. Disk-format test images

Ouroboros's filesystem server (`fsd`) mounts FAT32, exFAT, and ext2, and discovers
partitions on MBR or GPT disks. Each format has a purpose-built test disk:

```sh
make run-image         # FAT32 (the default boot disk)
make run-image-gpt     # the FAT32 disk wrapped in a bootable GPT (tests GPT discovery)
make run-image-exfat   # a two-partition MBR: exFAT first (fsd mounts it) + FAT32 ESP (UEFI boots it)
make run-image-ext2    # same two-partition trick with ext2 first  (needs `brew install e2fsprogs`)
```

The two-partition images (exFAT/ext2) are the trick that lets `fsd` mount a
non-FAT filesystem while UEFI still boots from a FAT32 ESP: partition 1 is the
filesystem under test, partition 2 is the bootable ESP. Inside the guest, `fsd`
probes FAT32-then-exFAT-then-ext2 and mounts the first that validates, so it lands
on partition 1. See [`testing-exfat.md`](testing-exfat.md) for the full exFAT
round-trip (including verifying against macOS's own `fsck_exfat`).

**Disk-management from inside the guest** (works on any of these, or a blank disk):
`erase disk`, `partition [fat32|exfat|ext2]`, then `format [fat32|exfat|ext2]`
lay down a fresh filesystem; `mount -a` mounts it. These are shell *builtins*
(they must run when nothing is mounted, see [`manual.md`](../manual.md)).

**The root on an SD card** (the SD-card arc, `kernel/src/sdhci.rs`):
`make run-sd` puts a copy of `build/disk.img` on an SD card behind QEMU's
`sdhci-pci` and boots the ESP from `virtio-blk-pci`. The firmware reads that
disk and the kernel cannot (it drives virtio-mmio only), so the card is the
only disk the kernel has, and `fsd` mounts the ext2 root from it. QEMU's
firmware does not boot from an SD card itself. The copy is padded to a power
of two, which QEMU wants, at least 128 MiB and never smaller than the image;
a card of 2 GiB or less is standard-capacity. Its partition 1, the ESP, is
the firmware's and never written (D3); the root beside it is. `make test-sd`
is the graded form, a standard- and a high-capacity card.

---

## 3. Networking (single machine)

```sh
make run-net          # a virtio-net NIC + QEMU user-net (SLIRP) + a net.pcap dump
make run-image-net    # real FAT32 *and* the NIC in one boot - the fullest single run
make run-image-server # + SLIRP hostfwd tcp::5555->:80 so the host can reach netd's HTTP server
```

- **Client ops:** boot `make run-image-net`, then at the shell `ping 10.0.2.2`,
  `resolve example.com`, or `fetch example.com`. SLIRP reaches the outside world.
- **Server:** boot `make run-image-server`, then on the host `curl
  http://localhost:5555/`: the guest's from-scratch TCP stack serves a page. Any
  path streams a file from `fsd` (`curl http://localhost:5555/EFI/ORBS/INIT.CFG`);
  a directory returns a browsable HTML index. Every frame is dumped to
  `build/net.pcap` for `tcpdump`/Wireshark inspection.

QEMU's user-mode networking assigns the guest **10.0.2.15**, gateway **10.0.2.2**,
DNS **10.0.2.3**. (Parallels' virtio-net is PCI, which this project's virtio-mmio
path doesn't drive. Networking is QEMU-only.)

---

## 4. The 9P export, tested from the host

`netd` exports the guest's filesystem over 9P-over-TCP (port 564). Two host-side
python peers (no dependencies beyond python 3) act as the "foreign observer":

```sh
# The host reads the GUEST's disk over TCP:
make run-image-9p                                   # adds a hostfwd tcp::5640-:564
python3 scripts/np9p_client.py localhost 5640 readdir /
python3 scripts/np9p_client.py localhost 5640 read /EFI/ORBS/INIT.CFG
python3 scripts/np9p_client.py localhost 5640 stat /EFI/ORBS/INIT.CFG
python3 scripts/np9p_client.py localhost 5640 mv /A.TXT /B.TXT       # NP_MV, raw paths
python3 scripts/np9p_client.py localhost 5640 session /EFI/ORBS      # readdir+stat+read on ONE connection (NP_SESSION)
python3 scripts/np9p_client.py localhost 5640 keyed /EFI/ORBS        # the same, offering a KEY (AUTHNP04 once keyed)
```

`keyed` offers an ephemeral X25519 key in its `NP_SESSION` (session-auth step
5). Against an export that keys (the host peer, and `netd` since step 6) every
later request is `AUTHNP04`, MACed rather than signed; against one that does
not, the answer is an empty result and the session stays signed, which the
command prints. Host to host it runs today:
`python3 scripts/np9p_server.py 5791 &` then
`python3 scripts/np9p_client.py 127.0.0.1 5791 keyed /HELLO.TXT --peer=host`.

**The keyed gate** (session-auth step 6, 2026-09-26): `keyed-gate [data_path]
[user]` runs thirteen checks against a live export, PASS/FAIL each: a keyed
`cbig`-shaped run (open, `NP_PREAD` to EOF, clunk, byte-compared against a
path-based read), a fresh export key per handshake, the old-style session
unchanged, seven refusals that must each close the connection with no reply
(flipped tag, replayed and skipped `seq`, `AUTHNP03` on a keyed session, a
second key, a low-order key, a key offered mid-stream), the declared frame
length both ways (trailing bytes ignored, a length the segment does not hold
closes), and a path verb
running as the session's user. That last one needs the **ext2 image**, where
modes are enforced; on FAT32 it fails and says why:

```sh
make image-ext2
IMAGE=build/espext2.img NO_BUILD=1 scripts/run-guest.sh -- \
    python3 scripts/np9p_client.py localhost 5640 keyed-gate /man/grep guest
# expected: 13 PASS, "keyed-gate: 0 check(s) failed", guest alive, 0 restarts
```

Each refusal also leaves one `netd: 9p: ...; closing` line on the guest
console naming the reason, which is where an operator finds it: the client
only sees the connection end.

**The held keys** (user-keys step 4, 2026-09-26): `make test-held-keys` boots
the FAT32 image once per scenario, drives the console, and reads `netd`'s
table of held user keys FROM THE HOST between steps, with
`np9p_client.py run "clusterkey held"` (the diagnostic runs on the guest as
root through the export, so it needs no keyboard and can look while the boot
shell sits at a login prompt). Six scenarios: a login holds the user's key and
a logout drops it; two logins of one user, one logs out and the other's key is
still held, then that shell is killed and its key goes; `keyprobe` (an ordinary
user's hold, list and drops, each refused) and a nested login started by a
non-root shell, whose hold is refused; a fifth hold with four live keys is
refused and that login still succeeds; a node with no realm holds nothing; and
`registry-lines` (step 9): the `/etc/cluster/users` line `useradd` prints for a
new user, `clusterkey user` for the same password, and `passwd` for root
changing `user`'s password and for `user` changing their own, each equal to
the line `mkclusterkeys.py`'s independent Python derives; `clusterkey user`
refusing a mismatched retype and an empty password with no line; and none
printed once the realm is removed.
Transcripts land in `build/held-<scenario>.txt`.

**The impersonation gate** (user-keys step 0, 2026-09-26): `impersonate-gate
<stage>` signs as `intruder`, a dev identity every image authorizes and no
machine holds, and claims users: row 1 claims root and reads `/etc/shadow`,
row 2 claims `user` and reads `/Users/user/PRIVATE.TXT` (0600, `user`'s), both
with no credential. Four controls run first (modes are enforced, the intruder
key is authorized, an unauthorized key is refused, the private file's mode and
owner); the two that need a served non-root claim claim `guest`, whom the dev
registry does not list. Stage `0` expects both rows **served**, the gap as it
was before root squash; stage `1` expects row 1 refused and row 2 served.
Stage `7` (user-keys step 7, the current code) adds rows 3 to 5: `user` with a
credential from a wrong password, `user` with `user`'s own, and `guest` with
none. Rows 1 to 3 must be refused `FS_ERR_AUTH` exactly (an `FS_ERR_PERM` would
mean the claim was served and a mode stopped it), rows 4 and 5 served. It then
aims each of `np9p_client.py`'s ten misbehaving credentials at `netd`, each
refused, and checks rule 1 both ways (a flagged peer served root with a wrong
credential; an unflagged one refused with root's own, root unregistered), and
that a `cpu` run refused for an unreadable credential block is told so as text. It
needs the **ext2 image**; against FAT32 the mode control fails and says why:

```sh
make image-ext2
IMAGE=build/espext2.img NO_BUILD=1 scripts/run-guest.sh -- \
    python3 scripts/np9p_client.py localhost 5640 impersonate-gate 7
# expected: 23 PASS, "impersonate-gate: 0 check(s) failed"
```

**A registered user crosses a guest export with a credential.** The dev
registry lists `user`, so since user-keys step 7 a claim of `user` at a
guest's export is served only with `user`'s credential, and since step 8 the
other guest's `netd` sends one for every request of a uid whose key it holds:
a `user` logged in on B is served at A, and once logged out (or with root's
`su user`) is refused `FS_ERR_AUTH`. `make test-cred-client` drives exactly
that on the ext2 pair.

**The session gate** (step 4 of `docs/roadmap/roadmap-fid-verbs.md`, 2026-09-07):
`session-gate` runs the plan's checks and negative controls against the live
export and prints one PASS/FAIL line each (idle hold, the budget of three, a
one-shot served beside them, no eviction, a fifth connection refused not hung,
a peer's RST returning its slot, silent sessions reaped after 30 s, the slots
back). It takes about a minute, most of it the reap wait, and the guest
transcript is the other half of the first check: no `wedged`/`restarted`
line. The `cpu` run at the end is what the last guest step keys on:

```sh
scripts/run-guest.sh -- python3 scripts/np9p_client.py localhost 5640 session-gate 5
# expected: 11 PASS, "0 check(s) failed", then
#   run-guest: guest alive at the end - the run means what it says
#   run-guest: 0 restart line(s), 0 abort line(s)
```

**The fid gate** (step 5, 2026-09-12): `fid-gate` runs the plan's check and
controls for the three fid verbs the export serves on a session, one PASS/FAIL
line each: open→fstat→clunk with the `fstat` record byte-equal to `NP_STAT`'s;
the clunked fid refused; a never-opened fid refused; a fid from session A
refused on B and still served on A; an old number dead on a fresh session;
12 opens over three closed sessions against `fsd`'s table (`ninep_abi::MAX_FIDS`,
which the gate's product must exceed; the wire checker asserts it), the check
that fails when closing a session does not clunk; the fifth open on a session
`FS_ERR_BUSY`; a fid verb on a one-shot connection `FS_ERR_NO_SUCH_VERB`;
another user refused `FS_ERR_PERM` while the owner keeps the fid; another
user's `NP_CLUNK` refused `FS_ERR_PERM` while the owner still holds the fid and
then closes it (added by the review of #130: the freeing verb's ownership test
had no observer at all); and, since step 6 (2026-09-12), the data path: a
`pread` of a never-opened fid refused; another user's `pread` refused
`FS_ERR_PERM` with the owner's next read served; since 2026-09-21 a
zero-count `pread` at offset 0 of that file answering 0 with no bytes (the
POSIX shape; `fsd` refused it `FS_ERROR` before, and this check failed on
that tree); `/man/grep` (longer than one
`NP_REMOTE_CHUNK`) read to EOF through a fid in chunks and byte-compared
against the same file read path-based over `NP_READ_AT`, two independent
paths to the same bytes, the check FAILING on a file that fits one chunk (a
same-length compare that passes on a short read is the failure mode, and a
one-chunk file cannot show it); then EOF answering 0 and the session still in
phase. The one-shot refusal check sends `NP_PREAD` beside `NP_OPEN`. About
twenty seconds after boot. Against `main` before step 5 it fails at the first
open; against step 5's export every step-6 check fails with
`FS_ERR_NO_SUCH_VERB` (each is an `NP_PREAD` on a session, which that export
refuses) and the rest pass: 10 of 14, measured on 2026-09-12 when there were
four such checks. The zero-count check is a fifth, so expect one more failure
there; that tree has not been re-measured with it.

```sh
scripts/run-guest.sh -- python3 scripts/np9p_client.py localhost 5640 fid-gate
# expected: 15 PASS, "0 check(s) failed", then the two run-guest lines above
```

**Its two step-6 controls, both measured 2026-09-12**, each failing the byte
compare and nothing else. On the client, make the expected buffer one byte
short: in `do_fid_gate`, `via_path = via_path[:-1]` just before the `ok =`
line of the compare (4661 through the fid, 4660 path-based, DIFFER). On the
export, shift the read: in `build_9p_reply`'s `NP_PREAD` arm, forward `p1 + 1`
as the offset (4660 through the fid, 4661 path-based). A short-read mutation
(`DATA_INLINE - 1` as the cap) is NOT a control: a short read is legal and the
client continues from it, so the file still arrives whole and the gate
rightly passes. Revert each with `git checkout`, having committed first.

**The path gate** (step 6, 2026-09-12): the fold that put the fid verbs into
`build_9p_reply` rewrote the preamble every path verb runs through (the header
decode, which request word carries the path length, the namespace resolution,
the console / `/net` / remote refusals), and the fid gate exercises none of
`write`/`read_at`/`write_at`/`mv`/`chmod`/`touch`/`rm`/`mkdir`. `path-gate`
runs each end to end on a scratch file (`/PGATE.TXT`, `/PGATE2.TXT`,
`/PGATE3.TXT`, `/PGATED`, removed at the end), plus the console arm (an
`NP_WRITE` to `/dev/cons`, which prints on the guest console, and a read
refused as no arm), the `/net` arm (`/net/ip` reads as an address), and on a
session `NP_OPEN` of `/net/ip`, `/net/tcp/clone`, `/net/tcp` and `/dev/cons`
refused `FS_ERR_NO_SUCH_VERB` with a path verb still served after. The two
`/net/tcp` paths are there because the first fold answered them with a bare
`FS_ERROR` and `FS_ERR_NOT_A_FILE` (the `/net` arm hands that subtree to the
dial code before looking at the verb) while `/net/ip` was refused correctly,
so the check passed and saw nothing; measured on that build before the fix
(review of the step-6 PR). `NP_CHMOD` answers `FS_ERR_NOT_SUPPORTED`
on FAT32 and 0 on ext2; either means the arm reached `fsd`, and the check says
which it saw.

```sh
scripts/run-guest.sh -- python3 scripts/np9p_client.py localhost 5640 path-gate
# expected: 12 PASS, "0 check(s) failed", then the two run-guest lines above
```

Its control is the selector: in `path_len_word`, make the `_` arm answer
`Some(p1 as usize)` so every path verb reads its length from the wrong word.
Measured: 10 of 12 fail. The two that survive, `read_at` with `a1` = 100 and
`chmod` with `a1` = 0o600, survive because a too-long length is clamped to the
whole payload, which for a path-only request is the path; so a wrong word is
invisible whenever the wrong number is larger than the right one, and the
other ten are the checks that see it.

**The fid reaper check** (2026-09-12, the `fsd`-side follow-up to step 5):
`fsd` reaps a leaked fid, when its table is full, by comparing the owning
slot's current `TASK_IDENTITY` against the identity recorded at open. The
condition that distinguishes that from "is the slot dead" cannot be made from
the shell, so `/bin/CLEAK` (`libc/cleak.c`) exists: it opens a file and exits
through the raw `EXIT` syscall, past `_exit`'s close-all. The shell runs every
foreground command in the same slot, so `MAX_FIDS + 1` runs in a row leave
`MAX_FIDS` leaked fids under earlier generations of one slot, and the last
run's open succeeds only if the reaper frees by identity. `cfile` after it
shows the table is usable again.

```sh
python3 scripts/drive-qemu.py build/esp.img 'login:@@root' 'assword@@root' \
  '# @@cleak' '# @@cleak' '# @@cleak' '# @@cleak' '# @@cleak' \
  '# @@cleak' '# @@cleak' '# @@cleak' '# @@cleak' '# @@cfile' '# @@'
# expected: nine "cleak: opened fd 3 and leaked it", then cfile's
# "wrote and re-opened /CTEST.TXT". Nine because MAX_FIDS is 8; if that
# constant moves, the run count moves with it.
```

Against `fsd` as of `main` before the change (its reaper asked `TASK_STATE`,
and the ninth run is alive in the very slot the eight leaks name) the ninth
prints `cleak: open failed` and `cfile` prints `open (write) failed`: the table
is stuck for the boot. That is the negative control, measured. The same
mechanism is what reclaims a restarted `netd`'s fids (a supervisor restart is a
new generation in the same protected slot); that case is not exercised by a
rig, and rides on the identity comparison this run does exercise.

**The second control for the same change** is the fid gate's three co-tenant
checks (fstat, clunk, and since step 6 pread) with `netd`'s own per-user test
removed (`session_slot`, the `opener.uid != proxy.uid` refusal; it was in
`fid_verb_reply` until step 6 folded that function away). Before the change
that mutation made `fsd` drop the owner's fid, and the fstat check failed; now
`fsd` refuses the co-tenant `FS_ERR_PERM` and keeps the fid, and the gate stays
15 of 15 on `fsd`'s wall alone (re-measured 2026-09-21 with the zero-count
check; 14 of 14 after step 6, 11 of 11 at step 5). The clunk check is the one that observes the freeing verb:
with the same `netd` mutation AND `fsd`'s `handle_fid_op` made to skip the uid
test for `NP_CLUNK`, it fails (the clunk as `user` answers 0 and the owner's
next fstat `FS_ERROR`) while the fstat check still passes, so it can fail, and
only for the reason it exists. Revert both mutations with `git checkout`
afterwards, and COMMIT FIRST: a checkout restores the committed file, and on
2026-09-12 it took uncommitted fixes with it.

**Use `run-guest.sh`, not `drive-qemu.py`, for any host-side client that runs
longer than a shell step.** `drive-qemu.py` types its steps, lingers four
seconds and kills QEMU; a client still running then sees connection refusals
that read exactly like the export refusing it. The session gate was measured
that way on 2026-09-07 and its reap check reported `3/3 reaped` against a guest
that had already been killed. `run-guest.sh` boots the guest for as long as the
client needs, waits for `export open` rather than sleeping, and **asserts the
guest is still alive at the end**, exiting 99 if not. See
[`blind-instruments-postmortem.md`](../postmortems/blind-instruments-postmortem.md).

**Forcing a retransmit.** SLIRP never drops a segment, so every loss-recovery
path in `netd` is otherwise argued rather than run. In `pump_send`'s file-body
arm, swallow exactly one new segment once (a `bool` on `TcpConn` and
`if !c.dropped_one && c.read_off == (SERVE_CHUNK as u64) * 2`, still advancing
`snd_nxt`/`read_off`), then fetch a file big enough to have several segments in
flight:

```sh
scripts/run-guest.sh --hostfwd=tcp::5555-:80 -- \
  curl -s --max-time 120 http://localhost:5555/EFI/ORBS/FSD.BIN -o /tmp/got.bin
shasum -a 256 /tmp/got.bin build/esp/EFI/ORBS/FSD.BIN   # must match
```

The peer dup-ACKs, netd fast-retransmits, and the hashes match. This is the
only rig in the tree that reaches a retransmit path, and the one measured
finding of the 2026-09-07 TCP arc came from it: with the incoming-ACK bound
placed on `snd_nxt` (a cursor `rewind_to` moves backwards) rather than the send
high-water mark, the same fetch truncated at 11,303 of 140,088 bytes. That fix
is NOT in the tree - the branch carrying it was abandoned, see `ROADMAP.md` -
so the rig is recorded here for whoever builds the next attempt. Remove the
mutation afterwards; nothing reaches this path without it.

Every line can fail: against an export without the verb the gate stops at the
first open with `FS_ERR_NO_SUCH_VERB`; with `SESSION_MAX` raised to `MAX_CONNS`
and `CONN_IDLE_TICKS` made huge it fails on the budget, on the one-shot beside a
full table, and on the reap (measured, 2026-09-07).

`stat` really does send `NP_STAT` (it sent `NP_READ_FILE` until 2026-09-02 and
printed the byte count as a "size", so it could not exercise the one verb that
reaches `fsd`'s ancestor walk without going through `path_allows`). `mv` exists
because the guest's own `/bin/mv` guards `mv f f` before `fsd` ever sees it, so
the server-side guard (the one protecting the path where paths arrive raw) had
no client that could reach it.

```sh
# The GUEST reads a file served by the HOST:
make run-image-9p-client                            # a NIC, no hostfwd needed
python3 scripts/np9p_server.py 5641                 # on the host; serves a small tree
python3 scripts/np9p_server.py 5641 --misbehave bad-tag   # keyed replies a correct client must refuse
#   (modes: bad-tag, wrong-key, replay-seq, skip-seq; for step 7's guest-client controls)
python3 scripts/np9p_server.py 5641 --unkeyed       # a v0.20.0-shaped export: ignores a key offer
python3 scripts/np9p_server.py 5641 --users=PATH    # require credentials by that registry, not the dev one
#   (the dev registry lists `user`: an uncredentialed claim of `user` here is
#   refused. A guest logged in as `user` sends `user`'s credential, since step 8
#   of docs/roadmap/roadmap-user-keys.md, and is served; after the logout,
#   root's `su user` is refused, the server logging "user is registered and the
#   request carries no credential". Every rig here logs in as root)
#   ...then in the guest shell:
#   mount -r 10.0.2.2:5641 /mnt/a ; ls /mnt/a ; cat /mnt/a/HELLO.TXT
```

**The keyed client** (session-auth step 7, 2026-09-26). Only a C program
opens a fid, so only a C program holds a session, and `cremote` is the one
that reads a file this peer serves (`/mnt/a/HELLO.TXT`, through a fid):

```sh
python3 scripts/np9p_server.py 5641 [--unkeyed | --misbehave <mode>] &
python3 scripts/drive-qemu.py --slirp build/esp.img 'login:@@root' 'assword@@root' \
  '# @@mount -r 10.0.2.2:5641 /mnt/a' '# @@cremote' '# @@'
# honest: "cremote: all checks passed", and the peer logs "[keyed session
#   opened on this connection]"
# --unkeyed: the same pass, with no keyed session (the fallback)
# --misbehave <each mode>: "/mnt/a/HELLO.TXT: open failed: authentication
#   failed (...)", 0 fault lines
```

The two-node ext2 rig's `cbig` and `cwrite` recipes (below) run keyed with no
change, and `drive-2vm.py`'s last lines count the formats: a keyed run reads
`3 signed, 21 keyed frame(s)` for one `cbig` and one `cwrite`.

**Run at least one of these PIPED, and one under `exec`.** Unattended:

```sh
python3 scripts/drive-qemu.py --slirp build/esp.img \
  'login:@@root' 'assword@@root' \
  '# @@mount -r 10.0.2.2:5641 /mnt/a' \
  '# @@cat /mnt/a/HELLO.TXT | wc' \
  '# @@cat /mnt/a/BIG.TXT | wc' \
  '# @@ping 10.0.2.2 | wc' \
  '# @@exec /bin/cat /mnt/a/SUB/NOTE.TXT' \
  '# @@'
```

Expected `40 400 1960`, `200 2600 13600`, `1 3 21`, and the note's one line.

**The async remote-mount checks** (`docs/roadmap/roadmap-async-rmount.md`
steps 0 and 1, 2026-09-21): a path verb's `NETOP_RMOUNT` no longer blocks
`netd`'s event loop. It is PARKED on a remote slot (the `/net/tcp` engine at
NP-frame sizes), the loop drives the connection, and the reply is delivered
later to the caller's task IDENTITY, which the kernel's `MSG_SEND` now accepts
in place of a slot. Three driven boots against host-run peers, each a check
that can fail and each with a measured control:

```sh
make test-async-rmount        # rebuilds the image, then the three boots (scripts/test-async-rmount.sh)
```

1. **served**: `cat /mnt/h/SUB/NOTE.TXT` prints the note and the prompt comes
   back. Control: a park that never delivers leaves the caller blocked in its
   `MSG_CALL` and no prompt ever returns.
2. **identity**: the peer holds every reply (`np9p_server.py --delay 3.5`,
   inside the guest's 5 s deadline and past the driver's ~2.5 s between the
   two `cat`s; at 1.5 s the reply landed before the second caller existed and
   the check could not fail, measured);
   `exec /bin/cat /mnt/h/HELLO.TXT` parks as task 6, `kill 6`, then `cat
   /mnt/h/SUB/NOTE.TXT` takes slot 6 and parks too. The first reply lands
   while the second caller is parked and must reach nobody: the second `cat`
   prints the note. Control: a kernel sending the parked reply by SLOT
   (revert the identity arm in `syscall.rs`'s `MSG_SEND`) hands the second
   `cat` the first file's bytes, `line 000: hello from the host`.
3. **concurrent**: a second peer never answers (`--delay 30`, past the guest's
   `REMOTE_DEADLINE_TICKS`); `exec /bin/cat /mnt/s/HELLO.TXT` parks on it, and
   `cat /mnt/h/SUB/NOTE.TXT` against the live peer is served BEFORE the first
   fails `NO_FS` ("no filesystem mounted this boot"). Control: on the
   synchronous tree the loop is blocked for the whole wait, so the live read
   cannot come first.

Not decoration: a spawned command reaches `netd` only through a capability the
shell delegates, and until 2026-09-06 **two of the shell's five spawn paths did
not delegate it**, so every network program was broken in a pipeline and under
`exec`, for months, while every recipe on this page ran unpiped commands and
passed. The bug was invisible to the tests that were supposed to cover it
because they all exercised the one spawn path that worked. `BIG.TXT` is also
the control that the failure is not a timeout: it is ~28 round trips over ~17 s,
far past the supervisor's 2.56 s wedge threshold, and it must **succeed**:
that is what distinguishes a capability denial (fails instantly, no packets)
from a server restart (`server slot 4 wedged` on the console).

**A busy server is not a wedged one.** Until 2026-10-05 `cp` of a large
file had `fsd` restarted part way through: the heartbeat saw it `Runnable` at
128 ticks in a row while it served a stream of 2 KiB writes, because a tick
taken during a disk read lands as `fsd` returns to EL0. Since then reaching
`msg_recv` clears the count (`supervisor::note_progress`). The check copies the
758 KB kernel and compares the copy from the host:

```sh
make image
python3 scripts/drive-qemu.py build/esp.img 'login:@@root' 'assword@@root' \
  '# @@cp /EFI/BOOT/BOOTAA64.EFI /k.bin' '# @@ls -l /k.bin' '# @@'
hdiutil attach -readonly -nobrowse -mountpoint /tmp/esp build/esp.img
cmp /tmp/esp/k.bin /tmp/esp/EFI/BOOT/BOOTAA64.EFI; hdiutil detach /tmp/esp
```

Expected: no `wedged` line, `/k.bin` 758272 bytes, `cmp` silent. Before the
fix the copy stopped near 170 KB. The other half, that a real wedge is still
caught, needs a **temporary mutation**: at the top of `fat32.rs`'s `find`,
`if path.as_bytes().windows(7).any(|w| w == b"WEDGEME") { loop {
core::hint::spin_loop() } }`, then `ls -l /WEDGEME` after the copy must print
`server slot 2 wedged` and `restarted (attempt 1/3)`. Revert it after.

**A client alive across a `netd` restart.** A spawned program reaches `netd`
only through the `TO_NET` grant the shell makes once, at spawn; until
2026-09-06 the server's crash teardown stripped that grant from every live
task and nothing made it again, so any program alive across a supervised
restart was netless for the rest of its life. The kernel now keeps grants
aimed at a protected slot across its teardown. Nothing in the tree can force
a restart on demand, so the check uses **two temporary mutations, applied for
the run and reverted after** (`git checkout` the two files):

- in `programs/servers/netd/src/main.rs`, at the top of the `NETOP_RESOLVE`
  arm: `if buf[8..end].starts_with(b"wedgeme") { loop { core::hint::spin_loop() } }`:
  a resolve of that name parks the server, and the supervisor's passive
  heartbeat restarts it after `WEDGE_TICKS` (about 2.6 s);
- in `programs/netutils/ping/src/main.rs`, replace the single request with
  eight, each followed by a 75-tick wait (`get_ticks` + `yield_now`), printing
  `reply from` or `ping: request failed` each time via `con_write`.

```sh
python3 scripts/drive-qemu.py --slirp build/esp.img \
  'login:@@root' 'assword@@root' \
  '# @@exec /bin/ping 10.0.2.2' \
  'reply from@@resolve wedgeme' \
  'wedged@@' \
  'reply from|request failed@@' 'reply from|request failed@@' \
  'reply from|request failed@@' 'reply from|request failed@@' \
  'exited@@ps' '# @@'
```

The trigger is keyed on ping's first reply, not the prompt: `exec` returns the
prompt before ping prints, and a step waiting for `# ` there matches nothing
new and times out. Expected: *"server slot 4 wedged … restarting"*, one
`ping: request failed` (the request in flight when the server died), then
**`reply from 10.0.2.2` resuming** for the remaining requests. Against the
pre-fix kernel the same run gives `ping: request failed` for every request
after *"restarted (attempt 1/3)"*, six of six, each after the client's
150-tick spin. `resolve` itself reports *"no network server this boot"*, which
is the mid-call death answer, not a boot condition; recorded, not fixed.

**A recycled slot must not inherit a server's memory of its predecessor.**
`netd` used to remember its remote-exec child by bare slot number; since
2026-09-06 it records the kernel-issued task identity (`TASK_IDENTITY` at
spawn, `SENDER_TASK` on every message). The check needs a host-side peer and
the guest shell at once, which is what `drive-qemu.py`'s `--hostfwd` is for
(it implies `--slirp`; macOS has no `timeout`, hence the perl alarm):

```sh
(sleep 40; perl -e 'alarm 100; exec @ARGV' \
   python3 scripts/np9p_client.py localhost 5640 run 'touch /X1' > /tmp/run.log 2>&1) &
python3 scripts/drive-qemu.py --hostfwd=tcp::5640-:564 build/esp.img \
  'login:@@root' 'assword@@root' \
  'exited \(code 0\)@@ps' \
  '# @@wait 6' \
  '# @@ping 10.0.2.2' \
  '# @@ps' '# @@'
```

`touch` never ends its stream, so the child exits into a zombie while the
connection still names its slot; the third step keys on the kernel's exit
line, `ps` shows slot 6 as *exited*, `wait 6` reaps it, and the `ping` lands
in slot 6. Expected: `reply from 10.0.2.2`. Against the pre-fix `netd` the
ping's request is captured as the child's output and the prompt never
returns (the harness times out on the last steps). The same `--hostfwd` rig
with `run 'ls /'` is the control: the host prints the guest's root listing,
and `ping 10.0.2.2 | wc` in the guest answers `1 3 21` beside it.

**A nested shell can wire its own pipelines and reach the network.** Until
2026-09-06 a spawned `SH.BIN` could authorize nothing (every `DELEGATE` it
issued was refused, since spawnable slots hold no spawnable slot statically);
the kernel now records each task's parent and lets a task pass a right it
holds to its own children. Both shells print the same `# ` prompt, so each
step is keyed on the previous command's output, not on the prompt. Until
2026-09-20 the keyboard went back to the boot shell after every nested command
and every step here had to be preceded by `fg 6` (see section 1b); the recipe
below is the one run after that fix, with no `fg` between commands. `ps` from
inside shows task 6 runnable and task 0 blocked, which is how to know which
shell answered.

```sh
python3 scripts/drive-qemu.py --slirp build/esp.img \
  'login:@@root' 'assword@@root' \
  '# @@exec /EFI/ORBS/SH.BIN' \
  'login:@@fg 6' 'fg 6@@root' 'assword@@root' \
  '# @@ls / | wc' \
  '1 5 40|authorize@@ping 10.0.2.2' \
  'reply from|failed@@ping 10.0.2.2 | wc' \
  '1 3 21|authorize|failed@@ps' \
  'task 10@@exit' 'logout@@'
```

Expected: `1 5 40`, `reply from 10.0.2.2`, `1 3 21`, and a `ps` with task 6
runnable. Against the pre-fix kernel the first answers `pipe: could not
authorize the stream: permission denied (...)` and the ping `ping: request
failed`; the later commands may then *look* fixed, because they ran in the
boot shell after the keyboard reverted, which is what the `ps` step is for.

**Authentication.** Every request is **signed** with a per-machine Ed25519 key,
and the exporter serves only a public key listed in its
`/etc/cluster/authorized`. Both python peers hold the dev "host" identity, which
`scripts/mkclusterkeys.py` puts in every image's `authorized`, so the commands
above work unchanged. Three ways to prove the gate:

```sh
# a key the guest does not authorize
python3 scripts/np9p_client.py localhost 5640 readdir / --sign=nobody     # -> AUTH FAILED
# the RETIRED shared-key MAC format, which nothing accepts any more
python3 scripts/np9p_client.py localhost 5640 readdir / --legacy-mac      # -> AUTH FAILED
# a reply signed by the wrong machine (we check the key for the address we dialled).
# node-b IS in the guest's `authorized`, which is what makes this control mean
# something: it is refused for being the wrong PEER, not for being an unknown key.
python3 scripts/np9p_client.py localhost 5640 readdir / --peer=node-b     # -> REPLY NOT VERIFIED
```

`run` drives the `cpu` path from the host, which is the only surface where the
export's refusals are *prose* rather than a status code. A remote-run reply is
an output stream, not a framed reply:

```sh
python3 scripts/np9p_client.py localhost 5640 run "uptime"                # the guest's output
python3 scripts/np9p_client.py localhost 5640 run "uptime" --sign=nobody  # cpu: authentication failed ...
```

**A REFUSAL MUST NOT REVEAL THIS MACHINE'S OWN STATE.** The gate that answers an
unusable frame runs *before* authentication, on nothing but the magic number, so
whatever it says is said to a stranger. To check that, run the same refused
command against a configured node and one with no `/etc/cluster/id`, and compare
the two lines. They must be byte-identical:

```sh
# a second image with no identity (nothing stages this; do it by hand)
make esp && rm build/esp/etc/cluster/id
hdiutil create -size 64m -fs FAT32 -volname OUROBOROS -srcfolder build/esp \
    -format UDTO -ov build/noid.cdr && mv build/noid.cdr build/noid.img
make image        # restores the identity and rebuilds the normal image

# boot both with their own hostfwd, then:
python3 scripts/np9p_client.py localhost 5640 run "uptime" --sign=nobody   # configured
python3 scripts/np9p_client.py localhost 5642 run "uptime" --sign=nobody   # no identity
```

Until 2026-09-01 these differed. The second said "the remote machine cannot
serve signed requests (no identity of its own, or no authorized peers)", so
anyone who could reach port 564 could fingerprint every node's configuration
while holding no key at all. The distinction now lives only in each machine's own
boot log, where it is useful and where nobody else can ask for it.

`--legacy-mac` is refused on the `run` path: the export does not parse the
retired format, so it cannot tell a `cpu` request from an fs one and answers with
a framed status either way, which this path would print as binary. Use it with
`readdir`/`read`/`stat`, where the reply is decoded.

The shared `\CLUSTER.KEY` (v0.10.0–v0.15.0) authenticates nothing now and is no
longer staged onto any image; `--legacy-mac` exists only so its refusal is
demonstrable rather than assumed.

This host↔guest round trip is the real cross-implementation check: the python
peer's Ed25519 and the guest's hand-rolled `ed25519` crate must agree
byte-for-byte over the same signed bytes, or a correctly-keyed peer is rejected
too (that is how a magic-byte transposition in the python peers was caught under
the older MAC format, see `docs/postmortems/cluster-auth-postmortem.md`). A machine with a
`\NOEXEC` flag file authenticates mounts but refuses `cpu` remote-exec.

The guest reaches the host at **10.0.2.2** over SLIRP with no hostfwd (SLIRP routes
guest→host automatically), which is why `run-image-9p-client` needs only a NIC.

**Dial-out and dial-in (`/net/tcp`).** `run-image-9p` also forwards `tcp::5900-:9000`,
so the same host client can drive the guest's `/net/tcp` over the export:

```sh
# Dial-OUT: make the guest dial a host TCP server out of ITS nic (run a host
# server on :8000 first; the guest reaches it at 10.0.2.2:8000):
python3 scripts/np9p_client.py localhost 5640 dial 10.0.2.2 8000 GET / HTTP/1.0

# Dial-IN: make the guest ANNOUNCE :9000 and accept an inbound connection; a
# host socket connects to it via the :5900->:9000 hostfwd as the external client:
python3 scripts/np9p_client.py localhost 5640 serve 9000 5900 HELLO-SERVED-VIA-GUEST
```

Both are foreign-observer round trips: `dial` proves the guest opened a real
outbound connection (a host server sees it arrive from the guest's NIC); `serve`
proves the guest accepted a real inbound one (the external host socket gets the
served reply). See `docs/postmortems/dial-out-postmortem.md` / `docs/postmortems/dial-in-postmortem.md`.

---

## 5. The two-node cluster (the real thing)

Two Ouroboros guests on a **shared L2 link** (a QEMU socket "hub", no host in the
middle) let you exercise the whole distributed stack (Phases 1–4): remote disk
mount, remote `/proc`/`/dev/cons`/`/net`, and remote execution (`cpu`).

```sh
# Terminal 1 - machine A (start it FIRST; it listens):
make run-image-2vm-a

# Terminal 2 - machine B:
make run-image-2vm-b
```

**How the link works.** `run-image-2vm-a` runs a QEMU `-netdev
socket,listen=127.0.0.1:12340`; `-2vm-b` runs `connect=127.0.0.1:12340`. That pair
is a virtual Ethernet hub joining the two guests at layer 2: no SLIRP, no
gateway, no DNS. Each guest gets its own disk copy (`build/esp-a.img` /
`esp-b.img`, since two QEMU write-locks can't share one file) and its own pcap
(`build/net-a.pcap` / `net-b.pcap`).

**FAT32 or ext2? This one matters.** The `run-image-2vm-a`/`-b` pair boots the
**FAT32** image, which is right for everything except permissions. FAT32
records no mode, so `fsd` has nothing to enforce and **every remote request
looks permitted there regardless of who sent it**. That is not a bug in the rig,
but it means a permission test on it passes *before* a fix and *after* it,
proving nothing either time. For anything about who may read what across the
cluster, use the ext2 pair:

```sh
make images-2vm-ext2           # build BOTH node images first - see below
make run-image-2vm-ext2-a      # terminal 1, listens (port 12341)
make run-image-2vm-ext2-b      # terminal 2
```

**The two ext2 node images are no longer one disk copied twice.** They were, for
as long as the cluster shared a single symmetric key. Since per-machine keypairs
(2026-08-31) each node carries its own `/etc/cluster/id`, so `-a` and `-b` are
separate builds (`CLUSTER_NODE=node-a` / `node-b`) and `make images-2vm-ext2`
produces the pair. Their `authorized` files are identical (every node accepts
the same peers), so the only difference is which private key each holds. The dev
identities come from fixed seeds, so rebuilding one of them reproduces the same
keys rather than desynchronising the pair.

It has its **own link port**, so it can run alongside the FAT32 pair rather than
colliding with it (a collision shows up as an unrelated guest-side timeout,
which is a miserable thing to debug). `make image-ext2` stages
`/etc/cluster/id` onto that disk (without it `netd`'s export is fail-closed and
the rig cannot come up) at **mode 0600**, because ext2 is the one image where
`fsd` enforces modes and a machine's private key is what its whole identity
rests on: anyone who can read it can impersonate the machine.

**Driving both nodes unattended.** `scripts/drive-2vm.py` starts A, runs its
steps, then starts B and runs its steps while A stays alive, printing both
transcripts and both health bars:

```sh
make images-2vm-ext2      # the two nodes hold different keys: build them together
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login@@root' 'assword@@root' '# @@' \
  --b 'login@@user' 'assword@@user' \
     '\$ @@mount -r 10.0.2.10:564 /mnt/a' \
     '\$ @@cat /mnt/a/etc/shadow' \
     '\$ @@'
```

**Note the trailing `'\$ @@'`**: a wait with nothing typed. Without it only the
4-second linger separates the last keystroke from the transcript print, and a
remote mount plus read under TCG routinely takes longer; the empty tail then
looks exactly like the refusal you were trying to observe. Both `--a` and `--b`
are required and each needs at least one step, because a run that types nothing
and exits 0 is worse than no run at all.

It shares `drive-qemu.py`'s `Guest` class rather than copying the console rules.
The paced typing and the match-only-new-output high-water mark are the
load-bearing parts, and a second copy would drift from the first.

**What the permission test should show, and why one line is not enough.** Since
2026-08-31 a remote request carries the requesting user's name, so the run above
prints `cat: permission denied` where it once printed A's password hashes. A
refusal on its own is weak evidence, though (a broken export refuses too), so
run the matrix, which needs the *served* cases as well as the denied one:

```sh
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login:@@root' 'assword:@@root' '# @@ls /' \
  --b 'login:@@user' 'assword:@@user' \
     '\$ @@mount -r 10.0.2.10:564 /mnt/a' \
     '\$ @@cat /mnt/a/HELLO.TXT' \
     '\$ @@cat /mnt/a/etc/shadow' \
     '\$ @@cpu 10.0.2.10:564 id' \
     '\$ @@'
```

Expected: `HELLO.TXT` served, `/etc/shadow` refused, and `cpu … id` reporting
`uid=1000(user) gid=1000(user)`. The last of these is what proves identity
reaches a *spawned* command and not just a file verb. Repeat the same steps after
`logout` and a `root` login and all three should succeed, which is what
distinguishes "the far side enforces permissions" from "the far side is broken".

**Run the negative control too.** `git stash` the change (or check out `main`),
rebuild the image, and run the identical script: it should print the hashes and
report `uid=0(root)`. A permission test that has never been seen to fail is a
test whose passing means nothing, and on the FAT32 rig it *cannot* fail, which
is the whole reason this section says to use ext2.

**The client-session witness** (Decision 4 of `roadmap-fid-verbs.md`, the
client half of step 5, 2026-09-12). A shell `cat` over a remote mount is
path-based (one `NETOP_RMOUNT` per chunk); only a **C program** exercises the
held client session, because only `libc`'s fd path uses fids. `/bin/CBIG`
(`libc/cbig.c`) reads `/man/grep` (4661 bytes, nine `NP_REMOTE_CHUNK`s) off A
over the mount and byte-compares it against B's own identical copy of the same
file, so it self-checks with no host oracle. The read succeeds only if `netd`
holds ONE connection to A's export across the C `open`→`read`(nine preads)
→`close` (the far fid dies with the connection otherwise).

```sh
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login:@@root' 'assword:@@root' '# @@ls /man' \
  --b 'login:@@user' 'assword:@@user' \
     '\$ @@mount -r 10.0.2.10:564 /mnt/a' \
     '\$ @@cbig' \
     '\$ @@'
# expected: "cbig: 4661 bytes over the remote mount match the local copy
# (4661 > one chunk)", 0 fault lines both nodes.
```

Its control is the session's whole point: in `service_remotes`, close the
session after every reply (force `c.fids = 0` just before the keep-open test)
so it is not held; cbig then FAILS (the second verb reaches a clunked fid),
measured. (Before async step 2 this control lived in `session_rmount`, closing
the session after each verb; that whole synchronous path is gone.) **A
`capability` failure here is a regression now, not a flake.** Until 2026-09-23
the first cbig after a mount failed `not allowed to reach that server
(capability)` about one boot in three: libc's NP call did not ride out the
window between the shell's `SPAWN` and its `DELEGATE` of `TO_NET`, which `ulib`
already did. Measured after the fix: twenty clean boots, against three failures
in sixteen without it.

**The remote-write witness** (step 7 of `roadmap-fid-verbs.md`, `NP_PWRITE`,
2026-09-12). `/bin/CWRITE` (`libc/cwrite.c`) writes an 800-byte pattern (two
`NP_REMOTE_CHUNK`s, so `write()` loops over one held session) through a remote
fid onto A's disk, reopens it, and reads it back, comparing against the
pattern. Run node B as **root**, which may write A's root-owned directory:

```sh
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login:@@root' 'assword:@@root' '# @@ls /man' \
  --b 'login:@@root' 'assword:@@root' \
     '# @@mount -r 10.0.2.10:564 /mnt/a' \
     '# @@cwrite' \
     '# @@'
# expected: "cwrite: 800 bytes written through a remote fid and read back
# identical (800 > one chunk)", 0 fault lines.
```

**The permission control, and it dictates the rig.** Run node B as **user**
instead (`login:@@user` / `\$ @@` prompt): the `O_CREAT` open in A's
root-owned directory is refused, `cwrite: open (write) refused: permission
denied`, measured 2/2 where root's succeeds. This is the `w`-permission control
the plan names, and it is real ONLY on the ext2 pair. FAT32 records no mode, so
`fsd` has nothing to enforce and the write would go through for anyone. **Shown
failing:** feed the export's write bridge no data (in `build_9p_reply`'s
`NP_PWRITE` arm, pass `&[]` to `fsd_pwrite`); `cwrite` then fails every attempt
rather than reporting success. Against the pre-step-7 tree a remote `write()`
returned `-1`. A first-op `capability` denial here was the libc delegation race
fixed 2026-09-23 (see the cbig note above); seen again, it is a regression.

**A remote op fails spuriously now and then: know which message is which.**
Measured 2026-08-31 on this rig: roughly one remote read in six fails on the
shared socket link, on `main` as much as on any branch (3 scripted runs each:
2/6 failed ops on `main`, 1/6 on the branch under test). It is the same
intermittent the Phase 2 notes recorded as "intermittent first-ls on two-VM",
which the 4-try SYN retransmit reduced but did not eliminate. It is *not* a
permission result, and the two are told apart by the message:

| message | meaning |
|---|---|
| `cat: failed` | transport flake: **retry the step** |
| `cat: permission denied` | the far side enforced a mode; this is a real result |

Read the specific message, never just "the command failed". A permission test
whose refusal you cannot distinguish from a dropped packet proves nothing. When
in doubt, repeat the step: the flake does not repeat, a refusal does.

**A `cpu` command's errors print on the machine that ran it.** Only the child's
*stdout* streams back over the cluster, so a denied `cpu A cat /etc/shadow` looks
empty on B and prints `cat: permission denied` on **A's** console. Read both
transcripts before concluding a step did nothing.

**How the IPs work.** `netd` derives each guest's IPv4 from its NIC's MAC (last
octet): the two-VM targets set MAC `…:0a` → **10.0.2.10** (machine A) and `…:0b` →
**10.0.2.11** (machine B). (The default QEMU MAC `…:56` maps back to `.15`, so the
single-VM SLIRP runs are unchanged.) Read a machine's own address any time with
`mount -n /net ; cat /net/ip`.

**What to do once both are up**: see [`manual.md`](../manual.md)'s cluster section
for the full command set. The essentials, typed in **machine B's** shell:

```
mount -r 10.0.2.10:564 /mnt/a       # mount machine A's disk
ls /mnt/a                           #   ...and read it
cat /mnt/a/proc/2/state             # A's filesystem-server state (its /proc)
cat /mnt/a/net/ip                   # A's address (its /net)
write /mnt/a/dev/cons hello         # prints "hello" on A's screen
cpu 10.0.2.10:564 ls /              # run `ls` ON A, output back here
cpu 10.0.2.10:564 cat /host/x       # run cat on A, reading THIS machine's /x
```

Watch the wire with `tcpdump -nr build/net-a.pcap` (or `-b`) to confirm it's real
cross-machine traffic. Zero exception-trace aborts is the health bar, see §7.

---

**The concurrent client witness** (the stack-depth limitation on
`roadmap-fid-verbs.md`'s ledger, refused 2026-09-20, **served since async step
3 on 2026-09-22**). A request from a *local* client can reach `netd` while
`netd` is carrying a `cpu` run: the shell spawns a pipeline's program stages
before it runs a builtin source, so `cpu <A> ping <unreachable> | <client>` has
the client's request arrive during the run. The unreachable ping's ARP wait
keeps the run open long enough.

Until step 3 a run BLOCKED netd's whole event loop, so the request landed in
`tcp_run`'s re-entrant drain on `handle_run`'s and `tcp_run`'s frames, and
every handler a client could reach from there overflowed the guard page.
`netd` therefore REFUSED an identified client from that drain with
`FS_ERR_BUSY`, by sender rather than by op, so a remote mount (`cat`) and a
name lookup (`resolve`, a different and deeper handler needing no prior mount)
were both turned away. Step 3 parks the run on the event-loop engine instead:
nothing blocks, there is no re-entrant drain, and **every recipe is now
served**.

```sh
make test-reentrant-session   # builds both ext2 node images, then the two-node boots
# or, by hand (one of the three graded recipes):
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login:@@root' 'assword:@@root' '# @@ls /man' \
  --b 'login:@@root' 'assword:@@root' \
     '# @@mount -r 10.0.2.10:564 /mnt/a' \
     '# @@cpu 10.0.2.10:564 ping 10.0.2.99 | cat /mnt/a/man/grep' \
     '# @@'
# expected: the file's text ("grep - keep lines ..."), no "out of room", no
# "server slot 4 restarted", 0 fault lines on both nodes. The `| resolve
# example.com` variant expects "no response for example.com" - THAT IS the
# served outcome here, since this rig's bare socket link has no SLIRP and so no
# DNS server; what is being checked is that netd ran the resolver at all rather
# than answering "network server busy". The third recipe is `| cbig`, the
# session path, which the by-sender refusal had made too flaky to grade.
```

**What the rig can and cannot tell apart, since the inversion cost it
something.** While the answer was a refusal, "refused" and "succeeded" were
different strings, so the harness could see whether the condition had been
created and retry when the run had returned first. Now a client served DURING
the run and one served AFTER it returned look identical. The rig is a
regression check against the refusal and against the overflow, not a proof of
overlap; section 4's async ordering checks are where overlap is proven.

**Its negative controls, both measured.** For the REFUSAL: on the pre-step-3
tree all three recipes report the refusal line, which the rig now treats as a
failure. For the OVERFLOW, measured 2026-09-20 before the refusal existed: on
node B, `Ouroboros kernel: EL0 FAULT task=4 esr_el1=0x9200004f` (a data abort
at the guard page), `task 4 killed after fault`, `server slot 4 restarted
(attempt 1/3)`, and the client reporting "that server is not running".

**The cpu child's own Phase 4b remote-fs was the half nothing graded, and it
was broken.** It takes the deep path from inside the run and was never refused,
because it *is* the run rather than a bystander. Measured on `main` the day
step 3 landed: `cpu 10.0.2.10:564 ls /host` and `cpu 10.0.2.10:564 cat
/host/HELLO.TXT` BOTH faulted netd at the guard page (`elr` in `handle_tcp`'s
prologue, reached from `tcp_run`'s `on_frame`) and restarted the server, every
time. Both return the right bytes since step 3, with 0 fault lines. Worth
running by hand after any change to the run path:

```sh
python3 scripts/drive-2vm.py build/espext2-a.img build/espext2-b.img \
  --a 'login:@@root' 'assword:@@root' '# @@ls /man' \
  --b 'login:@@root' 'assword:@@root' \
     '# @@cat /HELLO.TXT' \
     '# @@cpu 10.0.2.10:564 cat /host/HELLO.TXT' \
     '# @@'
# expected: the SAME line twice ("hello from an ext2 volume") - once read
# locally on B, once by a child running on A reading back through /host.
```

## 6. USB and GIC variants

```sh
make run-usb-kbd     # + an xHCI controller & a USB keyboard (HMP monitor sendkey)
make run-usb-multi   # + a USB tablet and a storage stick (the 3-device xHCI rig)
make run-usb-hub     # the keyboard and the stick BEHIND a usb-hub (the Raspberry Pi's layout)
make test-usb-hub    # the same layout, driven and graded, plus a boot FROM a stick behind the hub, and that boot again with injected Stalls (scripts/test-usb-hub.py)
make run-gicv3       # force GICv3 instead of QEMU's default GICv2
make test-smp        # multi-core steps 1 and 2: the MADT's cores, the other cores started by PSCI into their own idle loops and ticks, each answering a kick SGI once the kernel lock is free (step 4(c)), /bin/COREPROBE placed on the secondaries and a program there ended by Ctrl+C on its own core (step 4(d)), on -smp 4 (EL1 and EL2 handoffs), -smp 1, and with \SMPFAULT (scripts/test-smp.py)
make test-proc-cpus   # /proc/cpus prints the cores that take tasks, on -smp 1 and -smp 4 (scripts/test-proc-cpus.py)
make test-stack-free  # a stack's never-written bytes, counted by the kernel: /bin/STACKPROBE at known depths, the count read back as /proc/<n>/stackfree, and refused to the ordinary user and to a peer acting as one (scripts/test-stack-free.py)
make test-spawn-size  # the size of a program file spawn accepts: /bin/ARGS padded past the old 128 KiB, to the 1 MiB bound and one byte over (scripts/test-spawn-size.py)
make test-spawn-owner # the owner of the kernel's spawn staging: a program holding it mid-spawn, the shell refused meanwhile, a second stager's code, the release by exit, kill and abandon (scripts/test-spawn-owner.py, /bin/STAGEPROBE)
SMP=4 make test-kbd-mode   # any rig that boots through drive-qemu.py's Guest, on 4 cores (or N) unless the rig names its own -smp: multi-core step 4(d)'s way to run the keyboard, kill and call rigs where a race between cores could show
```

On the USB targets you can inject keystrokes through the monitor socket:
`printf 'sendkey u\n' | nc -U qemu-monitor.sock`. (USB on *real* hardware is a
Parallels story, see [`manual.md`](../manual.md).)

---

## 7. Scripted / headless testing, and the health bar

QEMU's `-nographic` routes the guest console to stdio, so you can drive the shell
by feeding it commands and reading its output. For anything beyond a quick manual
check, and for the two-VM cluster, where you're juggling two consoles, drive it
from a small script over a pty (Python's `pty.fork` + `select`), sending a line and
reading until the `$ ` prompt. The `scripts/np9p_*.py` peers and the two-VM targets
are meant to be driven this way.

**The health bar this project holds every change to:** boot with `-d int -D
<logfile>` (the `run-image-2vm-*` and several other targets already add it, writing
`build/int-*.log`) and confirm **zero `Data Abort` / `Prefetch Abort` / `SError`**
across the run:

```sh
grep -cE "Data Abort|Prefetch Abort|SError" build/int-*.log   # must be 0
```

`Taking exception … [SVC]` (syscalls), `[IRQ]` (the timer tick), and `[Hypervisor
Call]` (firmware PSCI at boot) are all expected and benign; an *abort* is a real
fault. A clean run is zero aborts.

**Real-hardware testing** (Parallels) is a separate path, `make test-parallels`;
see [`manual.md`](../manual.md)'s Parallels section.

---

## Quick reference: every run target

| Target | What it adds |
|---|---|
| `run` | fastest loop; vvfat FAT16 disk (no real FS) |
| `run-image` | real FAT32 disk (`build/esp.img`): disk commands work; **+ virtio-rng** |
| `run-image-gpt` | FAT32 inside a bootable GPT (GPT discovery) |
| `run-image-exfat` | exFAT partition + FAT32 ESP (`fsd` mounts exFAT) |
| `run-image-ext2` | ext2 partition + FAT32 ESP (needs `e2fsprogs`); **+ virtio-rng** |
| `run-sd` | `disk.img` on an SD card (`sdhci-pci`), the ESP on `virtio-blk-pci`: the root from the card (section 2) |
| `run-net` | virtio-net + SLIRP + `net.pcap` |
| `test-async-rmount` | six driven boots against host 9P peers: the parked remote mount (section 4) |
| `run-image-net` | real FAT32 **and** the NIC |
| `run-image-server` | + `hostfwd tcp::5555->:80` (host `curl` reaches netd) |
| `run-image-9p` | + `hostfwd tcp::5640->:564` (host reads guest's disk over 9P) |
| `run-image-9p-client` | NIC only; guest mounts a host-run 9P server |
| `run-image-2vm-a` | machine A of the two-node cluster on FAT32 (listen, IP `.10`, port 12340) |
| `run-image-2vm-b` | machine B of the FAT32 pair (connect, IP `.11`) |
| `images-2vm-ext2` | build both ext2 node images (they differ: per-machine keypairs) |
| `run-image-2vm-ext2-a` | machine A on **ext2**, the only rig that can test cluster *permissions* (port 12341) |
| `run-image-2vm-ext2-b` | machine B of the ext2 pair (connect, IP `.11`) |
| `run-usb-kbd` | xHCI + USB keyboard |
| `run-usb-multi` | xHCI + tablet + storage stick |
| `run-usb-hub` | xHCI + a usb-hub with the keyboard and stick behind it, tablet on a root port |
| `test-usb-hub` | the hub layout driven: keyboard ready, stick configured, a line typed through USB runs; then `--usb-boot`, booted from a stick behind the hub and mounted through it; then `--stall`, that boot from `build/usb-hub-stall.img` (`make image-stall`, the image with the `MSDSTALL` flag file), so QEMU's stick stalls on every seventh CBW (about 30 by QEMU's own count, each recovered by its first retry) and on a short CSW read for another (about 30, each recovered in place by clearing the halt and reading the CSW again). `--direct` is the control. A boot where QEMU's own firmware never starts the kernel (the transcript ends in `UsbBootExecCmd` or, since 2026-10-22, after the firmware's `Image type X64` line, the kernel printed nothing, the fault trace is clean) is reported INCONCLUSIVE (exit 100), not as failed checks; the target still fails, and says to run it again only when no layout really failed. Every run's verdict is appended to `scratch/usb-hub-runs.log` (outside `build/`, so `make clean` keeps it) and an INCONCLUSIVE run prints its layout's stalls out of all its runs, since a retry until green would hide a change that makes the stall likelier; each stalled transcript is kept in `scratch/usb-hub-inconclusive/`, because the rerun overwrites `build/usb-hub-<layout>.txt`. `make test` checks the classifier (`drive-qemu.py --self-test`; the classifier is every rig's since 2026-10-22, see below) |
| `test-early-fault` | the early fault reporter (`kernel/src/earlyfault.rs`): a boot with the `EARLYFAULT` flag file, where the kernel asks the firmware's CopyMem to write at an unmapped address before the xHCI takeover, must end in the kernel's dump of that fault (taken in the DXE core, with the firmware's vectors installed): ESR decoded, the register rows before the first frame, the firmware's tables walked for the address down to an invalid entry at the ESR's level, the PC placed in `DxeCore.dll`, a frame placed in the kernel; a boot with `EARLYFAULT` and `WALKFAULT`, where the report faults inside its own image walk and must have printed the rows and then the nested-fault line with `far` and the image under read; then a boot without the flag, which must reach the shell with the reporter armed, say it was handed off at EL1, and answer `help` typed after a five-second dwell. The case is the Raspberry Pi 4's first serial boot, where the RELEASE firmware printed one line and no registers |
| `run-el2` | `run` on `-machine virt,virtualization=on`: the firmware hands the kernel off at EL2, as the Raspberry Pi's does. The log must say `running at EL2 after the exit` and then `dropped from EL2 to EL1, on our own tables and vectors` (`kernel/src/el2.rs`). Section 1 |
| `test-el1-drop` | `test-early-fault.py --el2`: the same two boots handed off at EL2. The control must show the handoff level, the drop, the identity map line, and the shell answering `help` after the dwell, with no kernel `EXCEPTION` line; before the drop this boot reached `shell ready` and then faulted at address 0 through the firmware's vectors, because the first `eret` into task 0, made at EL2, restored the firmware's stale `ELR_EL2` and landed there (see `el2.rs`). Both boots also grade QEMU's own trace: the control requires zero fault lines and a missing trace fails. With the drop disabled (a mutation) the control fails on three checks. Run it whenever `el2.rs`, `mmu.rs`'s switch or `exceptions::install` changes |
| `run-gicv3` | force GICv3 |
| `test-parallels` | scripted real-hardware smoke test (Parallels, not QEMU) |

**A note on `virtio-rng`.** **Every** target that attaches a disk also attaches
`-device virtio-rng-device`, so the `RANDOM` syscall works and `passwd`/`useradd`
produce real random password salts. QEMU's firmware has an RNG only with that
device, and the kernel's generator is seeded from both (SSH step 2): the boot log
says `random: seeded from the firmware's RNG and a virtio-rng: RANDOM answers`.
Without it the line is `random: NOT SEEDED`, which `make test-random` checks.

It was briefly only two targets, on the theory that leaving it off elsewhere kept
the degradation path exercised. That was the wrong trade and a code review said
so: the default dev loop (`make run`) was then producing exactly the guessable
clock-derived salt this device exists to replace, which is a poor default to
ship and a poor one to develop against. The degradation path does not need a
QEMU target to stay honest: Parallels' firmware has no RNG, so it is the
permanent state there (the Pi's firmware has one, so since SSH step 2 the Pi
answers `RANDOM`), and `accounts::salt_from` reports it out loud (`no hardware RNG - using a weaker clock-derived salt`).
