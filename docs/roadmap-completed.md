# Ouroboros roadmap — completed

The finished arcs and milestones that used to live in
[`ROADMAP.md`](ROADMAP.md), moved here so the roadmap stays forward-looking.
This is the *plan-shaped* record — how each arc was sequenced and what was
learned; for the condensed milestone log see [`CHANGELOG.md`](CHANGELOG.md),
and for the debugging retrospectives see the postmortems under `docs/postmortems/`.

The order roughly follows the roadmap's old layout (microkernel arc, network
stack, filesystems, disk management, standalone binaries, pipelines), then the
parking-lot entries that are done.

**A note on the text:** these sections are moved *verbatim* from the roadmap, so
a few still carry their original "deferred / still-open" tails (LFN-write, ext4,
`/dev`, exporting the environment, `sort`, GPT CRC validation, …) for context —
those open items now live in [`ROADMAP.md`](ROADMAP.md) under "Remaining
follow-ups" and "Open gaps"; the headers' old scoping labels ("scoped",
"IN PROGRESS") are the historical wording, not current status. Everything with
a **DONE** marker or ~~strikethrough~~ is finished.

---

## SSH, to reach a Pi remotely ✅ DONE (2026-12-21)

`ROADMAP.md`'s Pi item 5, unblocked by the Pi net arc on 2026-12-12 and
planned on 2026-12-16 in [`roadmap/roadmap-ssh.md`](roadmap/roadmap-ssh.md),
which holds every step's results and reviews; step 7, terminals in the
kernel, has its own plan in
[`roadmap/roadmap-terminals.md`](roadmap/roadmap-terminals.md). From the
Mac's own `ssh`, board A ran commands as a user who logged in by key, and
a shell with `ssh -t`: `more`, Ctrl-C, a resized window, `edit` and
`logout` (2026-12-21, boot 64, in
[`testing/testing-pi4.md`](testing/testing-pi4.md)). Released in v0.27.0
on 2026-12-22. The item as it stood in the roadmap, moved verbatim:

- [x] **5. SSH, to reach a Pi remotely. DONE 2026-12-21.** **Unblocked 2026-12-12**: it
      needed networking on the Pi first, and item 7 gave the board its
      on-board GENET. What is left is an SSH server in userland beside
      `netd`. Pieces that exist: Ed25519 for the
      host key, X25519 for `curve25519-sha256` key exchange and HMAC (the
      `ed25519` crate, from session auth), SHA-256 (`accounts`), users and
      passwords (`/etc/passwd`, `login`). Missing: a cipher
      (`chacha20-poly1305@openssh.com` needs ChaCha20 and Poly1305), the SSH
      transport, user-auth and connection protocols, and a channel that
      carries a shell session the way `cond` carries the console. The nearer
      step is already there: the cluster's own remote execution (`cpu`,
      over 9P with signed requests) from the Mac with the host peer
      `scripts/np9p_client.py`, which ran `ls /` on both boards on
      2026-12-08 (`testing-pi4.md`).
      **Planned 2026-12-16:**
      [`roadmap-ssh.md`](roadmap/roadmap-ssh.md), which opens with eight
      decisions, settled by Hans as recommended the same day (an `sshd` of its own in a supervised slot, a
      kernel generator seeded from the boot entropy, OpenSSH's preferred
      algorithms with strict key exchange, keys only, a command first and
      then a shell through terminals in the kernel). Its reading found
      more crypto than this item lists (SHA-512 and HMAC are there too),
      and two things it did not: the boot entropy is `netd`'s alone, and
      there is no pty, so `READ_CHAR` reads the one keyboard.
      **Steps 1 and 2 done 2026-12-16:** the `chachapoly` crate (#535), and
      `RANDOM` answered by a ChaCha20 generator in the kernel, seeded from a
      firmware RNG draw of its own (`make test-random`). The Pi's firmware
      has an RNG, so `RANDOM` (and `clusterkey new`) should now answer on the
      Pi; that is to be seen on the board.
      **Step 3 done 2026-12-17:** `sshproto`, the protocol engine, on the
      host, with the Mac's `ssh` run against it (`make test-sshproto`, in
      `make test`). **Step 4 done 2026-12-17:** `sshd` and `sshkeygen` on
      QEMU, a command over SSH from the Mac's `ssh` (`make test-ssh`).
      **Step 5 done 2026-12-18:** `sshd` is the supervised server in slot
      6, listening once `sshkeygen` has made a host key and restarted after
      a fault or a wedge (`make test-sshd-restart`). **Step 6 done
      2026-12-19 on QEMU:** two sessions at once, a third turned away with
      "too many connections", a silent client given up on after three
      keepalives, `MAX_DIAL` 8, and `SPAWNED_ID` for the spawn race (`make
      test-ssh-capacity`, #543). Step 6b, the known limit from the second
      review of #540 (a call of `sshd`'s blocked past about 1.4 s gets it
      restarted), was deferred on 2026-12-20: read before its rig, no
      supervised server can make such a call to a live one today but in a
      narrow window of `fsd` (`roadmap-ssh.md` step 6b). **Step 7 done
      2026-12-20 on QEMU:** terminals in the kernel, `ssh -t` a shell
      ([`roadmap-terminals.md`](roadmap/roadmap-terminals.md), #546 to
      #548, `make test-ssh-shell`). **Step 8 done 2026-12-21:** board A from
      the Mac, a command and a shell (`testing-pi4.md`, #549), with two
      findings under "Remaining follow-ups". **Step 9 done 2026-12-21:**
      the records. **The arc is finished**; what it leaves is in
      `roadmap-ssh.md`'s last section.

## Networking on the Pi 4 ✅ DONE (2026-12-12)

`ROADMAP.md`'s Pi item 7, set by Hans on 2026-11-10 and planned on
2026-11-12 in [`roadmap/roadmap-pi-net.md`](roadmap/roadmap-pi-net.md),
which holds every step's results and reviews. The board's on-board GENET
now carries `netd`: a ping to and from a Mac through a switch, the two-node
cluster between two Pi 4s (`mount -r`, `cpu`, the export and its refusal
of a peer not authorized, 2026-12-08), and a file from the Mac fetched
whole, 4 MiB counted exactly and 960 KiB byte for byte (2026-12-11 and
12, step 10b, after the honest receive window of #525). The runs are in
[`testing/testing-pi4.md`](testing/testing-pi4.md). The item as it stood
in the roadmap, moved verbatim:

- [x] **7. Networking on the Pi 4: a driver for its NIC. Set by Hans on
      2026-11-10 as the first new work after the outstanding fixes**, ahead
      of item 3 and the frontier's items 4 and 5. The Pi has no network
      today (`testing-pi4.md` section 2): `netd` reports no NIC, so `ping`,
      `resolve`, `fetch`, `mount -r`, `cpu` and the whole cluster are
      QEMU-only, and a second board is a spare and not a peer. Item 5 (SSH)
      waits on this, and so does the two-node cluster on real hardware, the
      north star's first proof off an emulator. **The plan, written
      2026-11-12, is [`roadmap-pi-net.md`](roadmap/roadmap-pi-net.md)**; its
      step 1 (the NIC read from the board's saved ACPI tables on the host)
      is built, and step 2's read-only scan under `\NETDUMP` is built and
      was run on the board on 2026-11-13: it passed. Steps 3, 4 and 4b
      are built too (2026-11-13): the NIC enum in the kernel, and on the
      host the driver's logic and the PHY's set-up, in the `genet` crate.
      Step 5, the kernel's half (`genetnic.rs`: the device brought up and
      its link read, the MAC left off), is built and was run on the board
      in the same three boots: the device comes up, its link follows the
      cable, and the SD card still mounts. The runs left one question
      before step 6, worked out the same day: the PHY's transmit clock
      delay reads on after the reset, where the set-up wrote it off,
      which is the state U-Boot's pairing with the MAC needs (the plan's
      step 4b). Step 6, the transmitter alone (the receiver waits for
      step 7), is built and ran on the board the same day: the device
      took its first frame. **The frame reached the wire whole, seen on
      2026-11-14** by `tcpdump` on the Mac over a direct cable to a USB
      Ethernet adapter: one ARP request from the board's MAC address,
      60 bytes, no input error counted. **#465 (the barrier before
      every register write, the stop's line) ran on the board on
      2026-11-15:** the same frame four times from four pings, and a
      boot of about 14 minutes with no fault. Step 7, the receive path,
      was built and ran on the board on 2026-11-15: after one fault
      found there (the received frame was looked for in the wrong
      descriptor), `ping` of the Mac answers and 1500 transfers from
      the board's HTTP server came back whole. Step 8, `netd`'s
      address from `/etc/net`, was built the same day, passes on
      QEMU (`make test-net-config`) and ran on the board: with the file
      written at its shell the board came up at `192.168.77.2` and
      answered there. Step 9, the receive interrupt (INTID 189), was built and ran on the board on 2026-11-16 and merged as #475: after one change the board asked for (the ack masks receive done, as Linux does; cleared alone it gave 302 interrupts for 257 frames), 158 interrupts for 260 frames, 0 in the control without the unmask, and a soak of 400 fetches clean. Three reviews then moved the rearm to `NET_WAIT`, just before `netd` blocks, made `NET_WAIT` return at once when its condition already holds (100 fetches on QEMU in 0.25 s, 2.78 s without), and set the SPI level-triggered at the GIC; the last of eight boots read 194 interrupts at 256 frames and the firmware's trigger as level. Five of the items steps 6 to 9 had left open were fixed on 2026-11-17 and 2026-11-18, four of them run on the board with a control: `netd`'s load waits by the clock (#477), a cable plugged in after boot is found by `NET_WAIT` (#479), the MAC ignores pause so an undrained ring sends no PAUSE frames (#480), `netd` lives through a 15 s flood (#481), and `NET_RECV` answers `NET_FRAME_CUT` for a frame past the buffer (#482). On 2026-11-18 and 2026-11-19 four more closed: the pause advertisements read at the link line, the link agreeing to none as the MAC does (#485, boot 45); the link read again after a drop, sends refused while it is down (#487, boots 46 and 47); step 6's item in two halves, the counter frequency checked once for every core (#488, boot 48 read 54 MHz) and the TRB flip reachable only through a ring handle (#489, boot 49); and `netd`'s five address parsers made one crate, `netaddr` (#490). On 2026-11-19 and 2026-11-20 `netd` came to answer an echo request (#492), and to answer ARP and echo requests while an op of its own waits (#493); boot 50 answered the Mac's pings, 100 of 100 at 0.2 s apart across seven of its own one-second waits. So the board answers a ping from the Mac and pings it back, the first half of the arc's **Done when**. Step 10, two boards, waited on the boot log (`docs/roadmap/roadmap-boot-log.md`), since one serial port cannot read two boards, and was done on the boards on 2026-12-08: a board mounts, reads and runs commands on the other, and is refused when its key is taken out of the other's `authorized` (#523 made the cards; `testing-pi4.md` has the run). Step 11, the records, is what is left; this item closes with it. What it had to settle first, and what was read:
      - **Which NIC: decided by Hans on 2026-11-12, the on-board GENET
        first.** It is Broadcom GENET v5 with a BCM54213PE PHY over MDIO
        (the PHY (predicted)), plain MMIO, discovered from the firmware's
        tables as EMMC2 was, never hardcoded. The Pi's DSDT declares it as
        `ETH0` with `_HID "BCM6E4E"` at CPU address `0xfd580000` (read in
        `amlscan/testdata/pi4-dsdt.aml`, 2026-11-12), and
        `amlscan::declared` reads it since the plan's step 1. A
        USB Ethernet adapter on the xHCI stack (CDC-ECM, CDC-NCM or an
        ASIX chip), which would also give Parallels a NIC, is wanted too,
        later and not as part of this item: item 8 below.
      - **What tests it off the board: no emulator does.** Read on
        2026-11-12 against QEMU 11.1.3: `raspi4b` is the only machine near
        it, its device tree holds no GENET (the Ethernet range is among
        its eleven `unimplemented-device` regions), no GENET device can be
        added to `virt`, and `raspi4b` does not boot this kernel's UEFI
        path in any case. So every step that touches the device is a card
        round trip, and the plan says, step by step, what check can
        fail without the board: the pure parts (frame and descriptor
        layout, the MDIO sequences, the `_CRS` read on the Pi's saved
        tables) host-tested as `parttable` and `amlscan` are, and the
        first board step a read-only scan under a boot flag, as `sdscan.rs`
        was for EMMC2.
      - **Where the driver sits.** `virtio_net.rs` is the DMA-owning half
        in the kernel behind the `NET_*` syscalls, and `netd` holds the
        stack. A second NIC wants the shape `block.rs` gave disks: one
        enum, `netd` unchanged.
      - **What the firmware leaves behind.** The Pi's UEFI drives the NIC
        itself for network boot, so the MAC address may be readable from
        it, and the device may arrive mid-use at the exit, as the xHCI did.

---

## Per-user keys for the cluster ✅ DONE (2026-11-09)

`ROADMAP.md`'s frontier item 1, planned on 2026-09-26 in
[`roadmap/roadmap-user-keys.md`](roadmap/roadmap-user-keys.md), which holds
every step's results and reviews. Until it, the user a remote request named
was asserted by the calling machine and attested by nothing, so any
authorized machine could claim any user with an account on the export, root
included. Now:

- **Root squash** (step 1, #171): a claim resolving to uid or gid 0 is
  refused unless the export's `authorized` line for the peer ends with
  `root`, or root is registered there and root's credential verifies.
- **A key per user, from the password** (steps 2 and 3): PBKDF2-HMAC-SHA-512
  at 210,000 iterations over the name and the cluster's realm, so a user has
  one key on every node of a realm. `/etc/shadow` moved to the same slow
  function (version 2), upgraded in place at a login.
- **Held only while logged in** (step 4): `login` derives the key and hands
  it to `netd`, which holds it until logout and never uses a key whose
  login is gone.
- **On the wire** (steps 5 and 6, #426, #427): `AUTHNP05`, a typed credential
  block under the machine signature, kind 1 a signature by the user's key
  bound to the nonce, both machines' keys and the message. Both Python peers
  speak it, the foreign implementation the wire check holds equal.
- **The export** (step 7, #428): a user registered in `/etc/cluster/users` is
  served only with a credential that verifies; an unregistered one on the
  machine's word; a `cpu` run's `/host` reads on the run's own standing.
- **The client** (step 8, #429): `netd` signs a credential for every request
  of a uid whose key it holds, and closes a session opened with one when the
  user's last key goes.
- **Step 9**: `useradd` and `passwd` print the registry line for the
  password they set (Decision 9, found unbuilt at this step), and
  `clusterkey user` prints it from a password typed twice, so an existing
  account is registered without a reset; and the
  manual, the man pages, `architecture.md`, the normative block and the
  cluster roadmap say what the arc closes and what it does not: an
  unregistered user is still claimable, and a captured credential can be
  guessed at offline until the encryption tier.

Graded by `make test-held-keys`, `make test-run-callback`, `make
test-cred-client`, `impersonate-gate 7` and the wire and peer checks in
`make test`, each with the mutation controls the plan records. Open from it,
in `ROADMAP.md`'s item 1: the auth server it was shaped for. Hans's two
questions from step 8 were settled the same day (#433): a `cpu` run sent
with the user's credential ends with their last key, and the 684-byte limit
on a credentialed fid verb stands.

## More than one partition in use, and mounts seen ✅ DONE (2026-11-08)

Pi item 1 of the directions Hans listed on 2026-10-03. On 2026-11-07 it
turned out to be false since it was written: `mount <n> <path>` had mounted
a second partition beside `/` since 2026-08-25, and on the card it worked
(#420). What the board showed was that a mount could not be seen except at
its own path, so a working mount looked like a failed one. Built that
evening and merged as #422: bare `mount` names every mount at its path, and
a parent lists the mounts below it, the union in the client as in Plan 9
(`ninep_abi::MountPoints`), chosen by Hans over Unix's rule that a mount
point must already exist. Seen on the card on 2026-11-08. The same run
showed a refusal in `/mnt` that read as a missing directory, and #423 made
it say what it is, `FS_ERR_MOUNTS_ONLY`, after the high review found the
first version asking the namespace alone where only the server can answer;
seen on the card the same day. Both are graded by `make
test-mount-points`. The days are in `work-journal/2026-11-07.md` and
`2026-11-08.md`. The open tail (C programs' `stat`, and the export's view)
stays in `ROADMAP.md` under item 1. The item below is moved verbatim from
`ROADMAP.md`.

- [x] **1. More than one partition in use, on the card or a stick.
      DONE on QEMU 2026-11-07 (#422), seen on the board 2026-11-08.** Until 2026-11-07 this item said `fsd` "mounts only the
      first one that probes", which was false when it was written on
      2026-10-03: `mount <n> <path>` has mounted a disk's `n`-th partition
      beside `/` since 2026-08-25 (`b2159609`, cluster Phase 0 multi-mount,
      up to three more at once; `shell-commands.md`). Seen on the Pi's card
      2026-11-07, on `56946121`: `mount 0 /mnt/boot` beside the ext2 root,
      and `ls /mnt/boot` listed the boot partition whole. What was left was
      that a mount could not be seen except at its own path, which made a
      working mount on the board look like a failed one. Both halves are
      built, and `make test-mount-points` checks them on `disk.img` (a
      control first: `ls /mnt` refused before anything is bound; eight
      wiring mutants caught):
      - bare `mount` lists every mount and the path it is bound at, `/`
        first as before (its line gains ` on /`), then each binding in the
        shell's namespace. `FSOP_MOUNT_INFO` takes the tree in `params[0]`,
        0 the root as every client sent before.
      - a parent shows the mount points below it, the union in the client
        as in Plan 9: `ninep_abi::MountPoints` names each binding's first
        component below a directory, and `ulib::fs_list_dir`/`fs_stat`
        and the shell's own walk and `cd` use it. `ls /` gains `mnt/`,
        `dev/`, `net/`, `proc/` when they are bound, as what is bound
        there (`/dev/cons` a file; only a `bind` of a subtree is statted,
        so a dead remote peer is never asked), in place of any disk entry
        of the same name, and with `/` unmounted too. Names compare by
        bytes, as `resolve_ns` does, so on FAT32 a disk's `MNT/` and a
        binding's `mnt/` both list (two paths in the namespace). The high
        review of the branch found five of these; the rig also found the
        shell's glob of `/b*` from below the root searching the cwd, fixed.
        Chosen by
        Hans on 2026-11-07 over refusing a mount point that is not an
        existing directory (Unix's rule), which would have needed every
        image and rig to grow the directories and could not mount on a
        read-only root.
      Still open from it:
      - [x] **The board**, 2026-11-08, on `af89de6b` (the branch tip,
            clean): after `mount 0 /mnt/boot`, bare `mount` printed the
            ext2 root `on /` and `FAT32 mounted at partition LBA 2048 on
            /mnt/boot`, `ls mnt` printed `boot/`, and `cd mnt` worked.
            `write test something` in `/mnt` was refused, as it should be,
            since `/mnt` is a name in the namespace and not a directory on
            the root; from `/` the same command made `test`.
      - [x] **The refusal's message**: built 2026-11-08 on QEMU (#423),
            seen on the board the same day on `68c9a04c` (the merge,
            clean): `write test hello` in `/mnt` printed `write: its
            directory holds only mount points, so nothing can be made in
            it`. The same run in `/mnt/boot` was refused by the SD driver,
            as designed (the firmware partition is never written), but
            said only `write: device I/O error`, the kernel's log line the
            one place that says why: the same kind of message, noted
            under item 2's open tail. That `write` in `/mnt` said `write: no such file or
            directory`, which is true of the disk but reads as if `/mnt`
            were missing, right after `ls` listed it. Hans, on the board:
            the message could be more informative. It now says `write: its
            directory holds only mount points, so nothing can be made in
            it`: a new client-side code, `FS_ERR_MOUNTS_ONLY` (`MAX-45`,
            the floor to `MAX-46` with `sys.h`), given for a "not found" or
            "not a directory" when a binding lies below the path's directory
            (`ninep_abi::mounts_parent`) and that directory's own server,
            asked for its stat, has none. The high review of the branch
            found the first version asking the namespace alone, so
            `writeat /nofile` said it too (`/` has bindings below it on
            every boot); the server's stat is the fix, with that as a
            control. `ulib`'s `fs_write_bulk`, `fs_write_at` and
            `fs_op_path` (mkdir, touch) and the shell's redirect give it;
            `make test-mount-points` checks each, `cp` too, and two
            controls. Left as they were: `NO_FS` (`/` answers it while
            `fsd` restarts), `mv` into such a directory (its "not found"
            may be the source's, so it would need a stat to tell) and C
            programs (`ENOENT`, as the C `stat` item below).
      - [ ] **C programs**: `libc/src/file.c`'s `stat` of a mounts' parent
            is still `ENOENT`. `nsresolve` would export the same walk;
            wanted when a C program first walks a tree across a mount.
      - [ ] **The export**: another machine listing this one through
            `netd`'s export sees `netd`'s own namespace, not a shell's, so
            not the mounts a shell made. Per-task namespaces make that
            correct as it stands; noted so it is not taken for a bug.
      This is still where the `/dev` namespace item under "Remaining
      follow-ups" stops being speculative.

## The SD card as the Pi's only disk ✅ DONE (2026-11-06)

Asked by Hans on 2026-11-05 and planned the same day in
[`roadmap/roadmap-sd-card.md`](roadmap/roadmap-sd-card.md), with five
decisions he settled as recommended. Steps 0 and 0b read the board that
evening: the Pi publishes no devicetree, and its SSDT `RPI4EMMC` declares
EMMC2 (`BRCME88C`, 256 bytes at `0xFE340000`, INTID 158), which `amlscan`
learned to read. Steps 1 to 5 followed on 2026-11-06: the driver on QEMU,
writes, the Pi reading its card, the card alone and then ahead of the
stick, and the records. All of it merged as #412. The days are in
`work-journal/2026-11-05.md` and `2026-11-06.md`, and the change is
summarized in [`CHANGELOG.md`](CHANGELOG.md).

**What it came to.** `sdhci.rs` is the third `block.rs` arm. It brings a
card up by the SD spec on any standard SDHCI, reads with CMD17 and writes
with CMD24 by PIO, and refuses every write into the firmware partition and
the table that finds it, fixed at bring-up (`parttable::firmware_sectors`).
The Pi read its card on the first boot, 4-bit at 25 MHz, then booted from
the card alone, kept a file across a power cycle, and stayed on the card
with a stick in a port. What the arc found was mostly about its own
instruments. Three of the mutations it planned could not fail on QEMU,
which models no data lines and finishes a write at once. The ranking rule's
rig tested only the layout the rule was written for, and the kernel's first
root test was a copy of fsd's rule that already disagreed with it; both are
in `blind-instruments-postmortem.md`, and `parttable::root_candidates` is
now the one rule. The item below is moved verbatim from `ROADMAP.md`.

- [x] **2. The SD card as a runtime disk, so no stick is needed. DONE
      2026-11-06, the SD-card arc,
      [`roadmap-sd-card.md`](roadmap/roadmap-sd-card.md)** (asked by Hans
      2026-11-05, to free the stick's USB port and need one medium per
      board). `sdhci.rs` is the third `block.rs` arm: QEMU's `sdhci-pci`
      first, then the Pi's EMMC2, found by its ACPI declaration
      (`BRCME88C`, `amlscan::declared`), PIO one sector at a time, the
      firmware's partition and its table never written (`RPI_EFI.fd` lives
      there). On the board a card staged by `make bootstick PI=1` booted to
      a login alone, kept a file across a power cycle, and stayed the root
      with a stick in a port; a card `make sdcard` staged, the firmware's
      partition alone, still gives way to a stick. Graded on QEMU by `make
      test-sd` (nine boots). The firmware must route the card to EMMC2
      (`testing-pi4.md` §5). Not tested on QEMU's `virt` machine for the
      EMMC2 path itself (no such controller there). No DMA and one sector
      a command; its speed is not measured yet.

## Multi-core ✅ DONE (2026-10-12)

Planned on 2026-10-10 in [`roadmap/roadmap-smp.md`](roadmap/roadmap-smp.md)
and built on QEMU the same day, steps 0 to 4(d) (#258 to #266); the spawn
staging's owner (#268), `/proc/cpus` and `ps` naming a task's core (#270,
#271) on 2026-10-11, when the Pi 4 booted every step
([`testing/testing-pi4.md`](testing/testing-pi4.md) section 6); and on
2026-10-12 the Parallels boot
([`testing/testing-parallels.md`](testing/testing-parallels.md),
"Multi-core") and the arc's last three defects (#278 to #281). Each change
is summarized in [`CHANGELOG.md`](CHANGELOG.md), and the days are in
`work-journal/2026-10-10.md` to `2026-10-12.md`.

**What it came to.** The single-core argument the kernel had rested on
(`synccell.rs`, one statement for every mutable static) became an
inventory, every static in one of five classes and `make check-statics`
holding it there, and one kernel lock taken at every resumable entry. It
has not needed splitting: a syscall cost 24.9 µs before it and 27.8 µs with
it under TCG, and the split waits for a measurement on hardware. What the
hardware boots found was not in the cores' bring-up but in the scheduler
and the pipeline beside it: on one core a spinning program and a typing
shell made every pick skip `fsd` until the supervisor restarted it (a
round per core's tick, `tasks::ROUND`, #280), and a pipeline stage that
wrote before the shell's `DELEGATE` lost its line, now impossible because
`SPAWN` grants the link (#279). The item below is moved verbatim from
`ROADMAP.md`.

- [x] **4. Multi-core, on QEMU first. Planned 2026-10-10,
      [`roadmap-smp.md`](roadmap/roadmap-smp.md), the arc for the week of
      2026-10-12. Built on QEMU the same day, steps 0 to 4(d) (#258 to
      #266); the hardware boots are in (the Pi 4 2026-10-11, Parallels
      2026-10-12), and its sub-items below are closed (the `fsd` wedge by
      #280); what is left is closing the arc itself, its move to
      `roadmap-completed.md` and the release.** Today one core runs everything and
      the others are never started; the single-core argument is load-bearing
      (`synccell.rs` states it once for every mutable static, and the kernel
      never runs at EL1 with IRQs unmasked). What it needs: the secondary
      cores started through PSCI `CPU_ON` (the conduit is already found,
      `power.rs`), a stack and an exception level setup per core (the EL2
      drop too, on the Pi), the GIC's per-core interface and the timer per
      core, the cores found from the MADT's GICC entries, and then the real
      work: locking or per-core ownership wherever `SyncCell` stands today,
      and a scheduler that places tasks on cores. A plan document before any
      code, the way `roadmap-el1-drop.md` was. QEMU `-smp 4` is the loop; the
      Pi 4 (four A72s) and Parallels follow. **The hardware boots are in:**
      the Pi 4's on 2026-10-11 (`testing/testing-pi4.md` section 6), and
      Parallels' on 2026-10-12, read from the shell because its boot lines
      cannot be (`testing/testing-parallels.md`, "Multi-core"). The other debt from
      4(d), an owner for the spawn staging buffers that two spawners
      interleaved (one core could already, two made it likelier), was
      built on 2026-10-11 (#268): `syscall::SPAWN_STAGER`, `SPAWN_ERR_STAGING_BUSY`
      and `make test-spawn-owner` (`roadmap-smp.md`, step 4(d)).
      - [x] **A task stranded on a core that halted. Closed 2026-10-12:
            the state could not be reached when this item was written, and
            since #278 it cannot be spelled.** The item said a secondary that
            takes a kernel fault halts alone with its `CURRENT` entry still
            naming the task it ran, so `ps`, `/proc/<n>/core`, the placement
            and `kill` would all take the task for running on a dead core.
            But `power::halt` already halted the whole kernel when the core
            ran a program (`runs_a_program`, added by the review of #266,
            c9cbf6a, 2026-10-10, a day before this item was written by the
            third review of #271), and a core is marked down only on
            `power::halt`'s halt-alone path. A secondary that parks without
            it (no GIC interface in `secondary_main`, or the entry stub's
            `3:` loop) has never run a task, so its `CURRENT` is the idle
            slot it started with, and it was never marked up. The rule was
            a test in `power.rs` and a comment in `tasks.rs`; #278 moved the
            decision, the mark and the `halted alone` line into one function,
            `smp::halt_alone_here`, which refuses the boot core
            (`smp::is_boot_core`, which answers yes until the first secondary
            is started, so also in `smp::start`'s window, when the boot
            core's two indexes differ; #281) and a core running a program, so `power::halt`
            has no way left to halt a core alone without it and halts the
            kernel otherwise. No rig can show it (nothing faults a secondary at EL1
            while it runs a program); the evidence is the reading above.
      - [x] **`fsd` restarted as wedged while a program spins on one core.
            Cause found 2026-10-12; fixed by #280, on #279, both merged the
            same day.** Seen in
            `make test-smp`'s `-smp 1` boot: with `exec /bin/coreprobe hold`
            spinning in the background, the supervisor printed `server slot
            2 wedged - no progress (runnable) - restarting` twice, and two
            checks failed in two runs on #278's branch (131 ok). Not a
            regression: a run at `0d38602`, before #274, scored 133 with the
            same two restarts in its transcript, so the rig had passed or
            failed on timing. A ring of the last 32 switches showed the
            cause: every pick scanned on from the task running, and with the
            rig typing a key a tick the boot core went round 6 -> 0 -> 3 -> 6
            (the tick from the program to the shell, the shell's echo a
            direct switch to `cond`, `cond`'s block scanning on to the
            program), so `fsd` at slot 2 never came round. #280 gives each
            core's tick a round of its own (`tasks::ROUND`) and makes
            `make test-smp` fail on any server restart; it needs #279 below
            it (`SPAWN` granting a child its stdout target), since the fairer
            tick otherwise exposes a pipeline stage writing before the
            shell's `DELEGATE` and losing its line. `make test-smp` has run
            149 of 149 since, with no server restarted in any boot.
      **Two small follow-ups asked by Hans on 2026-10-11, after #268:**
      - [x] **`/proc/cpus`: how many cores are active.** Built 2026-10-11,
            `make test-proc-cpus`: one line from `CORE_INFO_UP`, `fsd`'s first
            named `/proc` entry. As planned: today the count is
            in the boot log (`MADT: N cores`, one `smp: core i up` line per
            secondary, a summary) and in `coreprobe`'s report (`N cores
            up`, a two-second probe built for the rig). Nothing a user types
            answers it plainly. `cat /proc/cpus` is the Unix-shaped spelling:
            one line, the cores up, from `CORE_INFO_UP` (the boot core and
            every secondary that takes tasks), and the bitmask of the cores
            running a program at that instant from `CORE_INFO_BUSY` if it
            earns a second line. `fsd`'s `/proc` serves only `/<n>` and
            `/<n>/state` today, so this is its first top-level entry with a
            name rather than a slot number; `fsd` runs on the boot core and
            asks the kernel, so no new syscall. Done when `cat /proc/cpus`
            prints `4` under `SMP=4` and `1` on one core, in a rig. (Done:
            the rig boots `-smp 1` and `-smp 4` and reads 1 and 4.)
      - [x] **`ps` names the core a running task is on.** Built 2026-10-11:
            `CORE_INFO_TASK_CORE`, `ps`'s `running on core N`, and
            `/proc/<n>/core`, checked in `test-smp.py` on its five probe
            boots (the `\SMPFAULT` boot runs no programs). One
            adjustment to the "done when" below: the rig requires the core
            `ps` names to be a secondary, not the one the probe's own line
            named, because a program moves between secondaries whenever it
            blocks and its "holding" line is itself a call to the console
            server (`test-smp.py` already notes this for the kill). The high
            review of #271 asked for the core, or a `running` state, to come
            from `TASK_STATE` itself, so `ps` and a remote `/proc` reader get
            one atomic answer instead of two files at two instants; that is a
            change to `TASK_STATE`'s answers, which every rig reading
            `runnable` depends on, so it is left as a follow-up if the two
            instants ever mislead someone. As planned: with programs
            placed on the secondaries (step 4(d)), `ps`'s `runnable` hides
            a real third state: the task is executing on core N right now.
            The kernel knows it (`tasks::running_core`, the per-core
            `CURRENT`), and nothing exposes it. A fourth `CORE_INFO` op,
            `CORE_INFO_TASK_CORE` with the slot as the second argument,
            answering the core index or a "not on a core" sentinel; `ps`
            prints `running on core N` for such a task and `runnable` for
            one waiting its turn, so the two stop sharing a word; and
            `/proc/<n>/core` beside `/proc/<n>/state` for the same answer
            by file. Only a task on a core has a core: placement is at
            dispatch, not a pin, so a runnable task has none to report, and
            a blocked one is on no core. Done when `coreprobe hold | ps`
            is not the check (a pipeline's `ps` runs after the probe
            starts, but on which core is the probe's to say): `exec
            /bin/coreprobe hold` then `ps` must show that slot `running on
            core N` with N the core the probe's own `holding on core N`
            line named, under `SMP=4`, in `test-smp.py`.

## The Raspberry Pi 4 bring-up ✅ DONE (2026-10-04, v0.22.0)

From desk work on 2026-09-27, with no board, to a full session on a Pi 4 on
2026-10-03: the kernel booted from the SD card through the pftf firmware, a USB
keyboard behind the on-board hub, a USB stick mounted by `fsd` and `/bin` run
from it, and a PSCI power-off. Thirty-two pull requests (#176 to #207), each
summarized in [`CHANGELOG.md`](CHANGELOG.md); the board's own record, boot by
boot, is [`testing/testing-pi4.md`](testing/testing-pi4.md) section 6.

**What it came to.** The predictions in `testing-pi4.md` that failed were the
ones that mattered: the xHCI BAR is a bus address, every USB 2 device sits
behind a hub, the PCIe DMA is not cache-coherent, the PL011 is given at its
bus address, the firmware hands off at EL2, and its 16 KB stack sits over its
own page tables. The last two were found by an early fault reporter built for
the purpose, after HDMI photographs and one-variable round trips had run out
of evidence. The register-order work that followed (#193 to #207) is spec form
more than repair: most of it changed nothing visible on the board, and the
instruments that watch it (`check-xhci-barriers`, the typed register handles)
are what it leaves behind. **Not done, and on the roadmap:** networking on the
Pi, the SD card as a runtime disk, booting from a stick with no card,
multi-core, and the Pi 400 re-booted since the stack fix.

---

## Session-scoped authentication ✅ DONE (2026-09-26)

The plan, its eight steps and every measurement are in
[`roadmap-session-auth.md`](roadmap/roadmap-session-auth.md). The frontier
entry, moved verbatim:

> **In progress 2026-09-22: session-scoped authentication**, planned in
> [`roadmap-session-auth.md`](roadmap/roadmap-session-auth.md). On a held
> session the four Ed25519 operations are 2,926 µs of every fid verb, so the
> plan replaces them with a session key (X25519 inside `NP_SESSION`, then an
> HMAC and a sequence number per message). It sits beside item 1 below, not in
> it: it changes how a session proves each message, not whose keys exist.
> **Step 1 done 2026-09-23** (X25519, 236 µs and 2,944 bytes on the guest);
> its stack gate failed at `park_session`, 80 bytes from the guard page on
> `main`, which #159 fixed by moving every park's signing into the service
> pass. **Step 2 done 2026-09-23** (HMAC-SHA-512: 120 to 160 µs over a full
> `NP_NET_MAX` message against 536 µs for a sign). **Step 3 done 2026-09-23**
> on QEMU (a persisted boot counter, the ESP file serving since edk2 keeps
> variables in RAM, and 32 bytes of `EFI_RNG_PROTOCOL` entropy); the Pi 4 and
> Parallels measurements are owed. **Step 4 done 2026-09-23** (the keyed wire in
> `ninep-abi`'s normative block, pinned across Rust and both Python peers).
> **Step 5 done 2026-09-23** (a keyed session host to host between the two
> Python peers, checked by `make test`). Step 6, the export in `netd`, is next.
> **Step 6 done 2026-09-26** (the export in `netd`, #166) and **step 7 done
> 2026-09-26** (the client, #167); step 8 (docs and the release) closed it.

**What it came to.** On a held session the four Ed25519 operations per fid
verb (2,926 µs, 44% of a median verb on the step 0 probe) became four
HMAC-SHA-512 operations (169 µs), and the median verb cycle on the wire fell
from 7.50 ms to 4.53 ms. A captured keyed message cannot be replayed, since
its `seq` is spent; one-shot requests still can, so the cluster roadmap's
replay item is closed only for sessions. Nothing on the wire forces an
upgrade: an export that predates keying answers without a key and the session
stays signed. Three things measuring found along the way are the arc's
lasting lessons: a park that signed within 80 bytes of the guard page on
`main` (#159), a `log` call inlined into the keyed dispatch that cost every
export verb 1,760 bytes (found in the disassembly after two wrong guesses),
and a timing probe whose own console dump inflated the round trip it was
measuring (the packet capture, which shares no code with `netd`, is what
caught it).

---

## The published website, and the nine pages behind it ✅ DONE (2026-09-05)

`docs/` is served live by GitHub Pages
(https://hansolovkarlsson.github.io/Ouroboros/, branch `main`, path `/docs`),
and `docs/site/*.html` is **hand-written** — 23 pages plus `index.html`. Nothing
generated them and nothing checked them, so the site froze on **2026-08-23**
while its sources kept moving: v0.18.0, v0.18.1, twelve merged PRs, a closed
frontier item and the 29th postmortem were all absent from the public site.

**Not a generator.** That was the first framing and the measurements refused
it: these pages are curated *abridgements*, not renderings (`changelog.html`
was half its source's words, `architecture-overview.html` a sixth and a
different document with a different job), the site is a curated subset (10 of
the 29 postmortems), `glossary.html` has no markdown source at all, and the
slugs are not derivable (`capability-and-hardening-postmortem.md` →
`postmortem-capability-hardening.html`). Rendering every `.md` would have
doubled the changelog page, replaced the overview with a 10,000-word
reference, and deleted the glossary.

So the fix was in three parts, over two days:

1. **A detector, 2026-09-04** — `scripts/check-site-freshness.py`
   (`make check-site`), which records the exact source **blob** each page was
   abridged from. See [`true-when-written-postmortem.md`](postmortems/true-when-written-postmortem.md)
   for why the obvious date-based version would have been *born green*.
2. **Clear the nine, 2026-09-05 — by fixing fewer pages than were broken.**
   Four of them — `changelog`, `roadmap`, `shell-commands`, `processes` — were
   reference material that wants to be *current* rather than abridged, and
   `roadmap.html` was 11,050 words against a 14,286-word source, which is
   barely an abridgement and so drifted every time the roadmap was touched.
   **Deleted as pages**; `docs.html` links the markdown on GitHub instead, so
   there is no copy left to fall behind. The remaining five (`manual`,
   `architecture-overview`, and the three `research-*`) were re-abridged by
   hand.
3. **`check-site` moved into `make test`** — the whole point of building it. A
   check outside the default suite decays; it sat outside only while nine
   failures would have made `test` permanently red.

**Re-abridging found drift in the markdown, not just in the HTML.** Three
sources were themselves behind the code: `architecture.md` said six task slots
and stopped its capability table at netd (the real map is eleven slots, with
`accountd` at 5 and 6–10 spawnable); `manual.md` said the workspace had four
crates (61) and that the filesystem server was FAT32-only (it reads FAT32,
exFAT and ext2). Those were corrected at the source before the pages were
written from them — a page cannot be honestly abridged from a document that is
wrong, and the alternative was publishing the error. That is the
[`asking-the-right-question-postmortem.md`](postmortems/asking-the-right-question-postmortem.md)
shape again: `tasks.rs` is the authority on the slot map, and every restatement
of it elsewhere drifts.

**The residual cost, stated:** the four deleted pages are a permanent removal
of drift surface, not a deferral — but they are also four fewer curated
entry points, and a reader who wanted an abridged changelog now gets a
6,000-line one. That was judged the right trade for reference material that
is only useful when current.

## Per-machine cluster keypairs ✅ DONE (2026-08-31)

The design doc and its step log stay in
[`roadmap-cluster-keys.md`](roadmap/roadmap-cluster-keys.md), which is where the
per-step verification criteria and the two 10a/10b halves are recorded. This is
the plan-shaped summary of how it was sequenced and what the sequencing bought.

**Shape: eleven steps, each with a stated check AND a negative control, written
down before any code.** The instruction that produced it was explicit — no time
pressure, only quality, and no repeat of the day one branch grew too big to
review ([`review-and-split-postmortem.md`](postmortems/review-and-split-postmortem.md)).

**Steps 1–5 build `ed25519` as a pure crate with no callers**, so the hardest
part of the arc cost a test failure rather than a boot loop when wrong:

1. SHA-512 · 2. field arithmetic mod 2²⁵⁵−19 · 3. curve points + scalar
multiplication · **4. sign/verify — the GO/NO-GO GATE** (reproduce RFC 8032's
*published signatures* byte-for-byte, which only a deterministic scheme lets you
ask) · 5. on-target proof via `/bin/edtest`, which produced the two numbers the
design had been deferring to it: **peak stack 3,392 of 32,768 bytes** (closing
the arc's named headline risk) and ~504 µs to sign under QEMU-TCG.

Step 5 is also where two deferred decisions were settled **on measurement, in
favour of the simpler code**: the bit-by-bit scalar reduction stayed rather than
ref10's hand-derived constant chain, and no fixed-base table was added.

**Steps 6–9 wire it up, one direction at a time**, each proven against a Python
peer holding the other half — because a format both ends of which are mine
proves only that I am consistent:

6. the on-disk format (`clusterkeys`), the staged dev identities, and
   `clusterkey` (which **refuses to generate without real entropy**) ·
7. the exporter VERIFIES signatures · 8. the guest SIGNS its own requests ·
9. replies are signed too, domain-separated.

Note the ordering: **verify before sign.** An exporter that can check a
signature nobody yet makes is harmless; the reverse would put unverifiable
frames on the wire.

**Step 10 was one line in the plan and split into two on contact**, which is
the sequencing lesson worth keeping:

- **10a — decouple the gate, delete nothing.** `Auth::enabled()` was
  `key_len > 0` and gated the export, inbound auth *and* outbound signing, so
  deleting the key file without moving it takes the cluster dark (confirmed on
  two guests first). Its acceptance test — a two-node cluster running with **no
  shared key anywhere** — is only possible *while the deletion has not
  happened*, and it is what proves the key is not load-bearing before anything
  is removed. 10a also caught the hole the obvious refactor would have shipped:
  **HMAC with a zero-length key is a valid HMAC**, so removing the gate makes an
  unconfigured export *accept* empty-key frames rather than refuse them.
- **10b — the flag day.** −412 lines; `hmac.rs` deleted. The only thing it had
  to *add* was a way to SEND a retired frame, so the refusal is demonstrable
  rather than assumed.

**11. Docs, postmortem, release.**

**What it bought:** revocation. One shared secret made every member
interchangeable and removing one meant re-keying all of them; now you delete a
line from `/etc/cluster/authorized`.

**What it deliberately did not buy**, stated so the next tier is honest: keys
are per-*machine*, not per-*user* (an authorized machine can still claim any of
its own users' names — roadmap item 1); `AUTHORIZED_MAX` caps a cluster at about
a dozen peers, where a shared secret scaled without limit; and replay protection
and encryption remain behind the "leaving a trusted network" trigger.

Retrospective: [`cluster-keys-postmortem.md`](postmortems/cluster-keys-postmortem.md).

**Released as v0.16.0 on 2026-09-01, after four review rounds and eight
follow-up PRs.** Worth recording as part of the arc's shape rather than as an
afterthought, because the reviewing cost about as much as the building and
taught more.

The first round found the flag day's own defects — the `\NOEXEC` lever failing
*open* (deleting the retried `CLUSTER.KEY` read had promoted the flag probe to
`netd`'s first `fsd` call and left it bare), an unsealed reply path, a stale
`\CLUSTER.KEY` surviving in every built image, and `ninep-abi` never running in
`make test`. **The next three rounds mostly found the previous round's
repairs**, which is the subject of
[`repairing-the-repairs-postmortem.md`](postmortems/repairing-the-repairs-postmortem.md) and
the thing to read before starting the next arc.

Two process changes came out of it, and both are cheap:

- **A review's findings go in a NEW PR against the same base**, not as commits
  on the branch under review. Every fixing round made the reviewed diff larger,
  which made the next round's target larger — the loop
  [`review-and-split-postmortem.md`](postmortems/review-and-split-postmortem.md) already
  described and this arc re-ran anyway.
- **Scope a later round to the repairs.** Round four targeted only the fix
  commits — a few hundred lines against a diff swept three times — and found the
  worst item of the sequence, a `rm -rf` that could have expanded to
  `rm -rf $HOME`.

The eight follow-ups were then one subject each, and none needed a second round.

---

## Microkernel arc — "recently completed" running notes (from What's next)

**Recently completed (2026-08-19/20): general supervision + heartbeat,
now with an active health ping** (`kernel/src/supervisor.rs`). Crash
recovery is no longer bespoke to `fsd` — a registry supervises both `fsd`
and `cond` (and up to 4 servers), restarting either on a fault; a passive
**heartbeat** in `on_tick` catches a *runnable* wedge (a looping,
non-faulting server) by observing that a healthy server keeps returning to
a `Blocked` state while a wedged one stays `Runnable`; and an **active
health ping** (2026-08-20) now also catches a server *deadlocked while
blocked* — the one gap the passive heartbeat couldn't see — by poking a
long-`Blocked` server with a `SYSOP_PING` message (sender `KERNEL_SENDER`)
and restarting it if the reply/ack doesn't come back inside a timeout. It
needs no new syscall and no server changes (a server's ordinary reply,
addressed to the sentinel, is the ack). A shared per-boot restart cap
degrades gracefully past it. See `CHANGELOG.md`. The prioritized next
steps:

**Recently completed (2026-08-20): a capability model for
who-may-call-whom.** The IPC topology is no longer flat — a per-slot
capability set (a **send-mask** of which slots each task may initiate IPC
to, plus resource caps for the disk/console gates) is enforced at the
`MSG_SEND`/`MSG_CALL` boundary, so a task can only reach the endpoints its
capabilities allow. Isolation is now *topological*, not just memory-level —
the last big structural gap against MINIX. Because task-slot roles are
static, capabilities are a pure function of slot (no stored state); a
reply exemption keeps request/response working (a server replies to a
caller blocked in a call to it regardless of the mask). Static policy only
for now — runtime delegation (granting a spawned program a capability it
doesn't get by default) is the natural follow-up. See `CHANGELOG.md`.

**Recently completed (2026-08-20): the stdout-over-IPC payoff — program-to
-program pipes and `exec … > file`.** A task's own output is capturable now
via a per-slot **stdout target** (a task index, `CON_TASK` by default, set
at spawn): a producer routes its output to the shell instead of the
console, and the shell relays it on to a consumer program (`a | b` where
both are programs) or captures it to a file (`exec prog > file`). The clean
relay design (`producer → shell → consumer`) needed **no capability
delegation** — `producer → shell` is already permitted by the send-mask.
Still 2-stage, producer-`hello`-only for now. See `CHANGELOG.md`.
**(Update, 2026-08-21: program-to-program pipes are relay-free now — see the
delegation note immediately below; `exec … > file` still routes through the
shell for capture.)**

**Recently completed (2026-08-21): runtime capability delegation — its first
consumer, relay-free program-to-program pipes.** The static per-slot
send-mask is now a *baseline* extensible at runtime: `DELEGATE` (syscall 41)
hands one task the right to send to another, confined by a "may only
delegate a send-cap you *statically* hold" rule (no transitive
re-delegation). This self-secures it — only the shell holds the spawnable
slots' send-caps, so only it can authorize one spawned program to reach
another. Its first consumer: `/prog_a | /prog_b` now streams the producer's
output **directly** to the consumer (the shell delegates producer→consumer
and steps out of the byte path, instead of relaying every chunk). Confirmed
on QEMU (both lines of `HELLO.BIN | UPPER.BIN` uppercased and reaped, the
builtin-left pipe and `exec > file` unregressed, the non-reading consumer
recovering on Ctrl+C), zero aborts. Still coarse (one delegated target per
task, non-transitive, in practice shell-only); a general, transitive
capability-passing mechanism is the remaining gap. See `CHANGELOG.md`.

**Recently completed (2026-08-21): FAT32 interior / random-access writes.**
`fat32::write_at` used to refuse any offset past the current end of file (no
sparse gap), so it only did append and sequential-overwrite. It now supports
a true random-access write at any offset, **zero-filling the gap** on disk
when the offset is past EOF (FAT32 has no sparse representation, so real zero
bytes). A finding that shaped the scope: the *interior*-overwrite path
(offset ≤ old_size) was already coded — it just had no caller, since `cp`/`>>`
are sequential/append only; and `FSOP_WRITE_AT` already existed, so no new
syscall/FSOP was needed. A `writeat <file> <offset> <text...>` shell builtin
is the reachable consumer (in place, file must exist). Verified on QEMU with
the gap bytes confirmed real `0x00` by hex-inspecting the raw serial log
(a 1195-byte multi-sector gap all zero — the `extend_chain` fresh-cluster
case), reboot persistence, and FAT16 degradation; zero aborts. Still coarse:
1 MiB gap cap, no create-on-`writeat`, no truncate-to-length. See
`CHANGELOG.md`.

---

## A network stack (scoped)

The one large subsystem Ouroboros has never had. It's a good fit for the
current architecture rather than a stretch: the "DMA driver in the kernel,
protocol logic in a userland server" split maps onto the `fsd`/`cond`
precedent exactly, and it would be the first genuinely *stateful* server —
which is what would finally motivate Helix-style hot-reload-with-state-
migration and, eventually, the distributed half of the Plan 9 `/net`
direction (see [`research-directions.md`](research/research-directions.md)).

**The architecture, dictated by the no-IOMMU DMA constraint.** Same rule
that keeps the block transport in the kernel: a NIC does DMA (RX/TX
descriptor rings plus packet buffers the device reads and writes), and with
no IOMMU a device can DMA anywhere, so the *driver* must stay in the trusted
EL1 kernel. So the stack splits:

- **Kernel (EL1): a virtio-net driver** — RX/TX virtqueues over the existing
  `virtio_mmio.rs` transport (the same one `virtio_blk.rs` uses), exposed as
  a gated device through a small syscall pair (send a frame / poll-receive a
  frame), accepted from one network-server task alone — exactly the
  `BLOCK_*` → `fsd` gating pattern.
- **Userland (EL0): `netd`, the protocol stack** — Ethernet / ARP / IPv4 /
  ICMP / UDP (/ TCP), a boot-loaded, supervised, MMU-isolated EL0 server (the
  `fsd`/`cond` precedent), reached over IPC by clients. The MINIX `inet`-
  server / Plan 9 `/net` model.

**Platform reality (the storage story again).** QEMU exposes virtio-net over
virtio-mmio (`-device virtio-net-device`), reachable with the existing
transport — the dev loop. **Parallels exposes virtio-net over PCI** (the
device inventory already found it: vendor `0x1af4`, device `0x1000`, class
`0x02:0x00`), which needs a **virtio-pci transport this project doesn't
have** (it deliberately uses virtio-mmio only). So real-hardware networking
is gated behind a virtio-pci transport sub-project — the same shape as
storage (virtio-blk-mmio on QEMU, a separate USB-MSD path for Parallels).
QEMU-first throughout; Parallels networking is a later, separately-scoped
step, not a Stage 1 concern.

**Staging (each independently verifiable, the standing discipline):**

1. ~~**virtio-net driver (kernel), raw frames.**~~ **DONE (2026-08-21).**
   `kernel/src/virtio_net.rs`: discovery + feature negotiation
   (`VIRTIO_F_VERSION_1`/`VIRTIO_NET_F_MAC`), receiveq (pre-posted buffers) +
   transmitq, the 12-byte virtio-net header, `send_frame`/`poll_frame`.
   Polled, matching every other driver. Proven on QEMU by `main.rs::init_net`
   sending a broadcast ARP request and decoding the reply, cross-checked
   against a `tcpdump` of the `make run-net` pcap (request out, reply in) -
   not "no error returned." Gated behind `virtio_mmio_probe_safe` (QEMU-only;
   Parallels' virtio-net is PCI). The gated `NET_SEND`/`NET_RECV` syscalls
   deferred to Stage 2 with `netd`, their first consumer, rather than dead
   code now. See `CHANGELOG.md`'s "Network stack, Stage 1".
2. ~~**ARP + IPv4 + ICMP echo (`netd`).**~~ **DONE (2026-08-21).** The
   protocol stack moved to a userland server (`netd/`, the eighth userland
   program, a fourth protected task slot — `NET_TASK`, 4 — reached via the
   gated `NET_SEND`/`NET_RECV`/`NET_MAC` syscalls). ARP resolution + IPv4 +
   ICMP echo, all hand-rolled fixed-buffer with correct Internet checksums,
   exposed as a `NETOP_PING` request; a `ping <a.b.c.d>` shell command is the
   first client. Verified on QEMU (`ping 10.0.2.2`/`.3` → reply, `.99` →
   unreachable), cross-checked against a `tcpdump` of the `run-image-net`
   pcap. **Guest-initiated ping only** at the time — answering unsolicited
   input needed an async receive loop (the poll/select gap), since closed by
   Stage 4b's `NET_WAIT`/`WaitReason::NetInput` (`netd` now answers ARP
   requests and serves TCP; a host-ping responder would be a trivial add on
   the same event loop, though SLIRP can't route an inbound host→guest ping
   to test it). See `CHANGELOG.md`'s "Network stack, Stage
   2" and "Network stack, Stage 4b".
3. ~~**UDP.**~~ **DONE (2026-08-21).** UDP send/receive, proven by real
   **DNS resolution**: a `NETOP_RESOLVE` op in `netd` (the `NETOP_*`/`FSOP_*`
   shape) does a DNS A-query over UDP to the user-net DNS server, parses the
   response (name-compression-aware), and returns the first A record; the
   shell's `resolve <hostname>` command is the first client. Verified on QEMU
   resolving real hostnames via SLIRP's DNS proxy (`resolve example.com` →
   `172.66.147.243`), cross-checked against a `tcpdump` of the pcap. No kernel
   changes — a whole new transport landed purely in userland, the payoff of
   the driver/protocol split. See `CHANGELOG.md`'s "Network
   stack, Stage 3".
4. **TCP — client active-open DONE (2026-08-21, Stage 4a); server side
   DONE (2026-08-21, Stage 4b).** Decided hand-roll (not `smoltcp`) and
   minimal scope with the user. Stage 4a: `netd` gained a hand-rolled client
   TCP (`build_tcp`/`parse_tcp` with the IPv4 pseudo-header checksum,
   `tcp_get`: SYN handshake, in-order reassembly, clean FIN teardown) plus a
   minimal default route (on-subnet → target, else the gateway), and a
   `fetch <hostname>` shell command chains resolve → route → TCP → HTTP GET.
   Stage 4b closed the async-receive gap `ping`/`resolve`/`listen` all named:
   a new `NET_WAIT` syscall + `WaitReason::NetInput` (a minimal poll/select
   over frames-or-messages) makes `netd` event-driven, and it now runs a TCP
   HTTP server on port 80 (SYN → SYN-ACK → request → a fixed page + FIN →
   ack the peer's FIN) plus an ARP responder — the guest *answers* the
   network. Verified both directions on QEMU: `fetch example.com` →
   `HTTP/1.1 200 OK` + Example Domain HTML (client), and host
   `curl localhost:5555` → `HTTP/1.0 200 OK` + the guest's page via SLIRP
   hostfwd (server), each cross-checked against a `tcpdump` of the pcap (clean
   four-way conversations, checksums accepted). Stage 4c made the server a
   real **static-file server**: it parses the request path and streams the
   file from `fsd` over TCP (`netd` becomes `fsd`'s first non-shell client,
   via a new `netd`→`fsd` capability), verified serving a real file
   byte-identically over multiple segments. Stage 4d added real **send-side
   flow control** (track the peer's window, keep `snd_nxt - snd_una` under it,
   stream ACK-paced) so a file of *any* size streams — verified with a 256 KB
   file, byte-identical, three times over. Stage 4e added proper HTTP
   response headers (`Content-Type` by file extension + `Content-Length` via
   an `fsd` stat), so a browser renders served files. **The TCP feature set
   is complete** (handshake, flow control, fast retransmit, RTO, congestion
   control, concurrent connections, and SACK on the sender). (Stage 4f added a browsable HTML
   directory listing; Stage 4g added `HEAD`; Stage 4h added fast retransmit;
   Stage 4i added a timer-based RTO — via a new `NET_WAIT` timeout — for a
   silent peer, so loss recovery is complete; Stage 4j added concurrent
   connections (up to 4), so a browser loading a page and multiple clients
   are served at once; Stage 4k made receive interrupt-driven — the NIC's
   GIC SPI wakes `netd` directly instead of waiting for the tick poll, which
   stays as a fallback; Stage 4l made the RTO adaptive — RFC 6298 SRTT/RTTVAR
   estimated from measured round-trip time via a new `MONOTONIC_US` clock
   syscall, replacing the fixed 1 s base; Stage 4m returns a proper 405 for
   an unsupported HTTP method; Stage 4n adds TCP congestion control — a Reno
   `cwnd` (slow-start / congestion avoidance, halve on fast retransmit, reset
   on RTO), so the send rate is `min(cwnd, peer window)`; Stage 4o adds
   sender-side SACK — negotiate SACK-permitted, parse the peer's SACK blocks,
   selectively retransmit only the hole instead of go-back-N (SLIRP doesn't
   speak SACK, so the go-back-N fallback is the exercised path there).) See
   `CHANGELOG.md`'s "Network stack, Stage 4a" through "Stage 4o" entries.

**Decisions to settle before starting (not now):**

- **Hand-roll vs. a `no_std` stack for the protocol logic**, TCP especially.
  The project has hand-rolled every parser so far and avoided
  allocator-assuming crates; `smoltcp` *can* run `no_std`/no-alloc with
  fixed buffers, so it's a genuine option for TCP specifically — the same
  hand-roll-vs-crate call FAT32 faced. Note it, don't pre-decide.
- **Client API shape**: a bespoke socket-op IPC protocol now, or wait for the
  Plan 9 `/net` file interface. The two connect — a network server is a
  strong first consumer for the namespace direction.
- **Polled vs. interrupt-driven RX**: *settled — receive is interrupt-driven
  now (Stage 4k).* Polled was the first cut (every driver is), but a NIC is
  the strongest case for real IRQ-driven RX, since packets arrive
  unsolicited — the first driver where polling is a real latency cost, not
  just a simplicity choice. The NIC's GIC SPI now wakes `netd` directly (the
  tick poll stays as a fallback). Transmit still polls (`send_frame`).

**Scale, honestly:** Stages 1–3 are each roughly a milestone the size of the
storage or console work; Stage 4 (TCP) is larger than any single milestone
this project has done. This is a multi-milestone arc, not one task — but
Stages 1–2 alone (frames + `ping`) are a satisfying, self-contained first
target that proves the whole architecture end to end.


---

## More filesystems: a VFS layer, then exFAT / ext2 (scoped)

**Smaller FAT32 follow-up first: LFN *write*.** Long filenames are *read*
now (`fsd` reconstructs them from a real formatter's LFN entries — see
`CHANGELOG.md`'s "FAT32 long filename (LFN) read support"), but the guest
still can't *create* one: `make_short_name` only makes 8.3 names. Writing LFN
needs generating a unique `~N` short alias (scan the directory for
collisions), the alias checksum, and laying down N+1 contiguous directory
entries (growing the directory if needed) — a self-contained addition to
`fat32.rs`, much smaller than a whole new filesystem. It would also let a
clean delete free the orphaned LFN entries `rm` currently leaves behind.

Today the filesystem server `fsd` *is* FAT32 — the type is hardcoded
(`fsd/src/fat32.rs`), and it mounts only the first FAT32-typed MBR
partition. Supporting more filesystems is really two things: an internal
abstraction so `fsd` can drive several, and the filesystem drivers
themselves.

**The key insight: the client-facing VFS already exists.** Clients call
`FSOP_LIST_DIR`/`READ_FILE`/`WRITE_AT`/… over IPC — they never know it's
FAT32. So the *interface* is already filesystem-agnostic; what's missing is
**internal multiplexing inside `fsd`**: detect the filesystem type at mount
time and dispatch each `FSOP_*` op to the right driver. That's a much
smaller change than "write a VFS from scratch."

**Architecture, matching the project's idioms.** A `Filesystem` **enum**
(`Fat32 | ExFat | Ext2 | …`) with a shared method surface — the same
enum-over-`dyn` pattern `console::Console` and `block::BlockDevice` already
use, chosen because `fsd` is `no_std` with no heap (fixed buffers, no
`alloc` — the real `alloc` heap stays blocked on stable, see above), so
`dyn Trait` isn't available. FAT32 becomes the first arm; `FSOP_*` is
unchanged. Every driver is **hand-rolled, fixed-buffer**, no crates — the
same reasoning FAT32 was hand-rolled (no-alloc post-`exit_boot_services`,
and filesystem crates assume an allocator and would hit the PIE/libcore
wall anyway).

**Read-only first, read-write later — the big scoping lever.** For each new
filesystem, read-only support is dramatically simpler and safer (no
allocation, no bitmap/inode/FAT updates, no directory insertion, no
corruption risk). FAT32's own history is the evidence — write support was
phases 4–8, where all the corruption risk lived. So each new FS lands
read-only as one milestone, read-write as a separate one.

**Staging:**

0. **GPT + multi-partition (prerequisite) — DONE.** New `fsd/src/partition.rs`
   `discover`s a disk's partition start LBAs — GPT (via the "EFI PART" header +
   entry array) or MBR — and `vfs::mount` tries mounting a filesystem at each
   (first FAT32 wins), so `fsd` mounts a FAT32 partition wherever it sits, MBR
   *or* GPT. `fat32::Fs::mount` became `mount_at(disk, lba)` (no partition
   scan). Tested both paths on QEMU (a new `scripts/mkgpt.py` / `make
   run-image-gpt` builds a bootable GPT disk, since macOS has no GPT tooling);
   the GPT disk has no real MBR table, so `fsd` mounting it proves the GPT
   parser. See `CHANGELOG.md`'s "More filesystems, step 0."
1. **The VFS refactor (a pure refactor first) — DONE.** `fsd/src/vfs.rs`'s
   `Filesystem` enum (FAT32 the only arm) now wraps the hardcoded `Fs`; its
   per-op methods forward to the arm, and `mount` is the type-detection point.
   `main.rs` holds an `Option<vfs::Filesystem>` and calls it exactly as before.
   Proven byte-identical on QEMU (the whole FS surface + a file-reading
   pipeline), zero aborts. A second filesystem is a new arm plus a `mount`
   branch.
2. **exFAT, read-only — DONE.** The second filesystem arm (`fsd/src/exfat.rs`),
   and the first real exercise of step 1's `Filesystem` enum. Structurally the
   *same shape* as FAT (clusters, a partition, directory entries), so the read
   machinery mirrors `fat32.rs`; the genuinely new parts a read-only driver
   handles: the `log2`-shift boot sector; **contiguous files that skip the FAT**
   (the `NoFatChain` flag → `advance()`); directory **entry sets** (`0x85` File
   + `0xC0` Stream-Ext + `0xC1` File-Name, reassembled by `walk_dir` — the
   analogue of FAT32 LFN); **UTF-16 names** rendered ASCII. The allocation
   *bitmap* (`0x81`) is ignored (a write concern — read-only never allocates)
   and the up-case table (`0x82`) approximated by ASCII case-fold (correct for
   our names). Writes return the new `Error::ReadOnly` → `FS_ERR_READ_ONLY`.
   `vfs::mount` probes each partition FAT32-then-exFAT. Tested on QEMU via a new
   two-partition disk (`scripts/mkexfat.py` + `make run-image-exfat`: exFAT
   partition first so `fsd` mounts it, FAT32 ESP second so UEFI boots it),
   exFAT built with `newfs_exfat`; `ls`/`cat`/a `grep | wc` pipeline all read
   from exFAT, `/bin` runs off it, writes refused read-only, zero aborts. It
   lifts the **real limitation** the USB-mass-storage milestone noted ("exFAT
   sticks won't mount — reformat FAT32"), at least for reads. See
   `CHANGELOG.md`'s "More filesystems, step 2."
3. **exFAT, read-write — DONE.** Built in four staged commits mirroring FAT32's
   write arc (allocation + `touch`; `write_file`/`write_at`; `mkdir`/`rm`/
   `rmdir`; `mv`). Free clusters tracked by the allocation *bitmap*
   (`alloc_cluster`/`bitmap_set`, located at mount); created files/dirs are
   FAT-chained (`NoFatChain = 0`), so allocation parallels FAT32's `write_chain`.
   Creating an entry (`create_entry`/`build_entry_set`) computes both required
   checksums (whole-set `SetChecksum` + up-cased `NameHash`); deleting one
   (`delete_set`) clears each entry's in-use bit. Same claim-before-use /
   write-new-before-free discipline as the FAT32 arc. exFAT dirs have no `.`/`..`
   (so an empty dir is a zeroed cluster, and `mv` of a directory needs no
   fixup). Verified on QEMU per stage (zero aborts) and **against a real driver**:
   macOS mounts the volume, a copied binary reads back byte-identical, and
   `fsck_exfat` passes (bitmap + hierarchy clean) after create/write/rm/rmdir/mv
   churn. See `CHANGELOG.md`'s "More filesystems, step 3."
4. **ext2, read-only — DONE.** The third filesystem arm (`fsd/src/ext2.rs`),
   and the real test of the abstraction: a genuinely *different* (inode-based)
   model driven through the unchanged `FSOP_*` protocol. Inodes own metadata (a
   directory entry is just `name -> inode number`); block group descriptors
   locate each group's inode table; `block_for` follows 12 direct + single/
   double indirect block pointers (triple = EOF; a `0` pointer is a sparse
   hole); names are **case-sensitive** (Unix), unlike FAT/exFAT. Read-only
   (writes return `Error::ReadOnly`); the FAT-shaped `FSOP_*` presents
   files/dirs and ignores Unix metadata it can't model (symlinks reported, not
   followed). Tested on QEMU (`make run-image-ext2`, a two-partition disk from
   `scripts/mkext2.py`: ext2 first so `fsd` mounts it, FAT32 ESP second so UEFI
   boots; ext2 built with `e2fsprogs`' `mke2fs -d`, block size 1024 to exercise
   single-indirect blocks, lowercase `/bin` since the shell probes as typed).
   Confirmed: `ls`/`cat`, subdirs, `/bin` off ext2, a `grep | wc` pipeline,
   case-sensitivity, and writes refused; zero aborts. See `CHANGELOG.md`'s
   "More filesystems, step 4."
5. **ext2, read-write — DONE.** Built in four staged commits (allocation +
   `touch`; `write_file`/`write_at`; `mkdir`/`rm`/`rmdir`; `mv`). Bitmap-based
   block + inode allocation, keeping the free counts consistent across the group
   descriptor *and* the superblock (plus `bg_used_dirs_count`); files use direct
   + single/double indirect pointers (`ensure_block`); directories track link
   counts (`mkdir`/`rmdir`) and a cross-dir `mv` fixes the moved dir's `..`. A
   real e2fsck finding fixed along the way: a freed inode's `i_dtime` must be a
   plausible timestamp, not a small sentinel (e2fsck reads a links-0 inode's
   small `i_dtime` as a next-orphan pointer). Verified per stage on QEMU (zero
   aborts) and **against the reference tools**: `e2fsck -fn` passes completely
   clean after each stage's churn, and `debugfs` reads a copied binary back
   byte-identical. See `CHANGELOG.md`'s "More filesystems, step 5."

**The "more filesystems" arc is complete** (steps 0–5): GPT/MBR discovery, the
VFS refactor, and FAT32 + exFAT + ext2 — `fsd` reads and writes all three
through the unchanged `FSOP_*` protocol, the abstraction validated by a
genuinely different (inode-based, case-sensitive) filesystem needing zero
changes above `fsd`.

**Deferred, noted:** **ext4** is much larger (extents, journaling, htree
directories, checksums, 64-bit features) and the no-alloc fixed-buffer
constraint makes a big filesystem genuinely harder — a separate, large arc,
not a near-term follow-on to ext2. FAT12/16 read support would be a cheap
add to the exFAT/FAT32 family if ever wanted, but has little real use here.

**Relationship to the Plan 9 direction** (see
[`research-directions.md`](research/research-directions.md)): the `Filesystem`-enum-
in-`fsd` is the pragmatic near-term shape. The Plan 9 end state is instead
*one server per filesystem* mounted into per-task namespaces — the enum is a
stepping stone to that, not a dead end, and the `FSOP_*` protocol growth
ext2 wants (permissions, symlinks) is the same richer file interface the
namespace direction points at. Sequence the enum now; generalize to
per-FS servers if and when namespaces land.


---

## Disk management tools: mount/unmount, partition, format (scoped)

With `fsd` now reading and writing FAT32/exFAT/ext2, the natural next capability
is *managing* disks from the running system: listing what's mounted, unmounting,
partitioning a raw disk, and formatting (mkfs) a partition. Today the guest can
only use a disk that some *other* tool already partitioned and formatted (the
`scripts/mk*.py` builders); these tools would let Ouroboros prepare a blank disk
itself — e.g. erase, partition, and format a USB stick from within the VM.

**Architecture — `fsd` grows from "filesystem server" into "storage server."**
It's already the only task with `BLOCK_*` access and already contains the code
that lays out FAT/exFAT/ext2 on-disk structures (that *is* the write arcs), so
these become new `FSOP_*` ops with thin `/bin` clients — the same pattern as
every other command. No new privileged task. Partitioning lives here too even
though it's *below* any one filesystem, because `fsd` owns the raw-disk write
path.

**`/dev`? Deferred, deliberately.** There is exactly one block device (the
kernel's single `BlockDevice` cell) and `fsd` mounts one filesystem, so a
`/dev` namespace (devices/partitions addressed by name) has nothing to name yet.
Tools target "the disk" implicitly and a partition by index. A real `/dev` is
the Plan 9 direction (a device namespace served by a devfs) — do it *if/when*
multiple disks/partitions need addressing, not before. YAGNI now.

**Testing.** Fully developable and verifiable on **QEMU with a blank virtio-blk
disk**: point the block device at an empty image, boot (`fsd` finds no FS →
`NO_FS`, device present), then `partition` → `format` → `mount` → `ls`/`cat`,
cross-checked with host tools (`fdisk`/`fsck_msdos`/`fsck_exfat`/`e2fsck`) — the
standing discipline. The appealing real-hardware workflow ("boot from the
`.hdd`, then erase/partition/format the passed-through USB stick from the VM")
is **blocked by the xHCI keyboard↔storage contention bug** (see the parking
lot): in `.hdd`-boot the keyboard works but USB storage reads/writes degrade. So
that bug is a prerequisite for the real-hardware *demo* of this arc, though not
for building it.

**Staging (each independently shippable + testable, risk increasing):**

1. **`mount` (no arg) lists what's mounted, and `unmount`. — DONE
   (2026-08-23).** `FSOP_MOUNT_INFO` returns the mounted format + the
   partition's first sector (LBA) + the disk's capacity (each `Fs` now carries
   its `partition_lba`; `Filesystem` gained `name()`/`partition_lba()`
   accessors), so bare `mount` prints e.g. `exFAT mounted at partition LBA 2048
   (disk 182272 sectors, 89 MiB)`; `FSOP_UNMOUNT` drops the mounted FS
   (`fs = None`) so the disk can be reformatted. Bare `mount` was repurposed to
   *list* (Unix-style); the old mounting action moved to `mount -a`. Verified on
   QEMU across FAT32 (LBA 1) and exFAT (LBA 2048): mount-info → unmount → "nothing
   mounted" → `mount -a` → remount, zero `-d int` aborts. Foundational — you
   unmount before formatting, and mount-info is how you confirm a format worked.
2. **`partition` + `erase`. — DONE (2026-08-23), MBR (GPT still later).**
   `erase disk` zeroes the disk's first 2048 sectors (`FSOP_ERASE`, a
   `BLOCK_WRITE` loop in `fsd`); `partition [fat32|exfat|ext2]` writes an
   **MBR** with one primary partition spanning LBA 2048→end of the given type
   byte (`FSOP_PARTITION`). Both refuse while mounted (`MOUNT_ALREADY` →
   "unmount first"). Both are **shell builtins, not `/bin` programs** — a real
   constraint the plan didn't foresee: they run when nothing is mounted, which
   is exactly when `/bin` can't be read to load a program (the load-from-disk
   paradox). Verified on QEMU against a scratch disk: `mount`→`unmount`→`erase
   disk`→`partition exfat`, then the resulting MBR read cleanly by macOS
   `fdisk` (type 0x07, start 2048, size 129024) and hexdump confirmed the wipe
   (the old FAT32 boot sector at LBA 1 zeroed); zero `-d int` aborts. **GPT
   still later** (the `scripts/mkgpt.py` logic — protective MBR + primary/backup
   headers with CRC32s + entry array — in Rust).
3. **`format` (mkfs).** The big one: create a filesystem from scratch on a
   partition. It's essentially the *inverse* of the read/write arcs, so each
   format is its own step the size of a slice of the write work.
   `FSOP_FORMAT(fstype)` targets the disk's first MBR partition (via
   `find_partition`, reading the MBR); the shell's `format [fat32]` builtin
   drives it, refused while mounted.
   - **FAT32 — DONE (2026-08-23).** `fat32::Fs::format` writes the boot sector +
     FSInfo (+ their backups at reserved sectors 6/7), zeroes both FATs and
     initializes the three reserved entries, and zeroes the root directory; the
     layout is exactly what `mount_at` re-derives, with the Microsoft fatgen103
     FATSz32 / sectors-per-cluster computation. Verified on QEMU end-to-end
     (`unmount`→`erase disk`→`partition fat32`→`format fat32`→`mount -a`→`ls`),
     then two ways on the host: macOS `fsck_msdos` passes all phases, and macOS
     *mounted* the volume and read back a file Ouroboros wrote onto it
     (`HELLO.TXT` → "made-by-ouroboros"). Known cosmetic: the FAT32 write engine
     doesn't maintain FSInfo's free-count hint after writes (a spec-sanctioned
     stale advisory field; `fsck` warns, doesn't error) — a write-engine
     follow-up, not a format bug.
   - **exFAT — DONE (2026-08-23).** `exfat::Fs::format` writes the main + backup
     boot regions (VBR, the 8 extended boot sectors with their `0x0000AA55`
     signatures, and the boot checksum over sectors 0–10 excluding
     VolumeFlags/PercentInUse), a single FAT, and a cluster heap of three
     contiguous system files — the allocation bitmap, a minimal compressed
     up-case table (ASCII `a–z`, with its own checksum), and the root directory
     (carrying the `0x83` label + `0x81` bitmap + `0x82` up-case entries).
     Verified on QEMU (`format exfat`→`mount -a`→write), then on the host:
     macOS `fsck_exfat` passes **every** phase (boot region, system files,
     up-case table, hierarchy, bitmap — "the volume OUROBOROS appears to be
     OK"), and macOS mounted it and read back a file the guest wrote
     (`hi.txt` → "exfat-from-ouroboros"). (Note: `fsck_exfat` needs a real
     attached device — `hdiutil attach -nomount` — not a plain file, or it
     bails on an ioctl and misreports the boot region.)
   - **ext2 — DONE (2026-08-24).** `ext2::Fs::format` lays a deliberately
     minimal but `e2fsck`-clean **single block group**, 4 KiB blocks (so
     `s_first_data_block` is 0 — no 1 KiB boot-block special case), a 128-byte
     inode, and the `filetype` incompat feature: superblock + the one block-group
     descriptor + block & inode bitmaps (with the correct used-and-nonexistent
     padding bits) + a zeroed inode table carrying the root (inode 2) and
     `lost+found` (inode 11) directories + those two directory data blocks. No
     backup superblock (single group); `sparse_super`/`resize`/`large_file` all
     off — the plain old-style ext2 layout. Being single-group caps the volume
     at 128 MiB (a bigger partition is formatted to 128 MiB, remainder unused —
     fine for the QEMU volumes this targets; multi-group mkfs is future work).
     A real gotcha found and fixed on the first boot: eight separate `[0u8;
     4096]` structure buffers on the stack (~32 KiB) overflowed `fsd`'s guard
     page (`EL0 FAULT … DFSC permission fault L3`, cleanly killed + supervisor-
     restarted) — refactored to one reused 4 KiB buffer. Verified on QEMU
     (`unmount`→`erase disk`→`partition ext2`→`format ext2`→`mount -a`, then a
     `write` — the driver mounted and wrote a file into *its own* mkfs output),
     then on the host with the foreign checker: `e2fsck -fn` passes all 5 passes
     clean (exit 0), and `debugfs` reads back the root (`.`/`..`/`lost+found`)
     plus the guest-written `GREETING.TXT` (inode 12, 0644, 42 bytes) byte-for-
     byte.
   High-risk (writes fresh filesystem metadata), but onto a fresh partition, so
   no existing-data risk. Validate each against the matching host `fsck`.
   **All three formats now land — the disk-management arc is complete.**
4. **Deferred: a `/dev` namespace** — only if multi-disk addressing arrives; the
   Plan 9 devfs direction.

**Scale, honestly:** milestones 1–2 are small-to-moderate and land quickly;
milestone 3 is a multi-step arc (one mkfs per filesystem), the mirror image of
the read/write work already done. Start with mount-info/unmount for a fast,
useful, foundational win.


---

## Standalone command binaries: `/bin`, PATH, and a shell environment (scoped)

Today every command is a **shell builtin** compiled into `shell/src/main.rs`
(`dispatch_line`): the shell parses the line and calls a `cmd_*` handler
directly. The only way to run a real program is `exec /path` — and even that
passes **no arguments** (`SPAWN`/`SPAWN_STAGE` carry only the program bytes
plus a stdout target; a spawned task's GPRs are all zeroed; `_start()` takes
nothing). The goal: commands become **standalone programs** found via a
**PATH** in a **`/bin` directory**, with a real **environment** in the shell.

**The key insight: the exec substrate already exists — what's missing is
argv.** The shell already resolves a path, reads a program from `fsd` in
chunks, stages it, spawns it, and can route its output to the console, a
capture buffer, or a pipe consumer (`spawn_path`/`cmd_exec`). The one
foundational gap is that **nothing passes arguments to a spawned program**,
so `ls /foo`, `cat x`, `echo hi` can't work as external programs until an
argv mechanism exists. Everything else is plumbing on top of that.

**Decisions (recommended; alternatives noted):**

- **argv delivery: kernel-stored + getter syscalls.** The shell stages the
  argv bytes; the kernel keeps them per-task; the child reads argc/args via
  new syscalls — exactly how it already reads `stdout_target`/`heap_info`.
  `_start` stays argument-less and the spawn `Context` is untouched. *Alt:
  Unix-style argv on the child's stack — more conventional, but needs an asm
  `_start` in every program.*
- **Packaging: a shared userland support crate + thin per-command crates.**
  Factor the `fs_*`/`con_write`/argv/formatting helpers (currently inside the
  shell) into one `ulib`-style crate; each command is a small crate depending
  on it. *Alt: one self-contained crate per command (heavy duplication); or a
  busybox-style multi-call binary (FAT has no symlinks, so `/bin` needs copies
  per name).*
- **Environment: full, but shell-local.** A PATH plus a general env-var table
  with `env`/`set`/`unset` and `$VAR` expansion — modeled on how `cwd` is
  already threaded (stack-local, no statics; `linker.ld` asserts `.data`/
  `.bss` empty). **Not** exported into child programs yet (that's a second,
  argv-like ABI — deferred). *Alt: PATH-only.*
- **`/bin` + naming:** a top-level `\bin` on the FAT root, programs staged
  **uppercase, no extension** (`LS`, `CAT`, `ECHO`) — 8.3-legal, since FAT
  writes are 8.3-only and lowercase-on-disk is impossible; the shell
  uppercases the typed command for lookup.

**Necessarily still builtin:** `cd`/`pwd`/`exit`/`exec` (they mutate or read
the shell's own cwd/lifecycle) and the redirection/pipe **syntax**
(`>`/`>>`/`|`). So it's *most* commands (~20 of 29), not all.

**Staging:**

0. **More spawnable task slots (prerequisite) — DONE.** Was `NUM_TASKS=7`
   (slots 5–6, two concurrent spawned tasks); now `NUM_TASKS=10`
   (`FIRST_SPAWNABLE=5`, so slots 5–9 — **five** spawnable), the headroom a
   foreground command + a background task + a pipeline need. The per-task arrays
   in `tasks.rs` and the EL0 table pool in `mmu.rs` (`MAX_EL0_REGIONS`, which
   must stay equal) were converted to `[const { … }; N]` so they now auto-scale
   from the one constant; the boot EL0-regions array in `main.rs` is built
   programmatically for the same reason. *Update 2026-09-19 (#136):
   `MAX_EL0_REGIONS` is now defined as `NUM_TASKS`, so "must stay equal"
   is no longer a rule to keep, it is the definition.* One real gotcha caught: the caps `u32`
   packs the send-mask in the low `NUM_TASKS` bits and the resource caps at bits
   8/9/10 — at `NUM_TASKS=10` the send-mask reached bit 9 and would have
   collided with `CAP_CON`, so the resource caps moved to bits 16+. Verified on
   QEMU: five `pong` instances spawned concurrently (slots 5–9), the sixth
   refused with "no free task slot", the pipeline and `ps` (now ten slots) still
   correct, zero `-d int` aborts.
1. **argv ABI (foundational) — DONE.** New syscalls stage an argv blob and let
   the child read `argc`/args (`ARGS_STAGE`/`GET_ARGC`/`GET_ARG`, mirroring
   `SPAWN_STAGE` + the `stdout_target`/`heap_info` getters); a per-slot kernel
   argv store, cleared on task death; `spawn_path` stages the token list before
   `SPAWN`. Proven by the new `args/` program (`exec …/ARGS.BIN a b c` prints
   `argc=4` + each arg). See `CHANGELOG.md`'s "Standalone binaries, Stage 1."
2. **`/bin` + PATH lookup — DONE.** Makefile stages command binaries into
   `esp/bin/` (uppercase, extension-less); the shell's unknown-command arm
   (`run_path_command`) searches `DEFAULT_PATH` (`/bin`), probes existence
   (the one-byte `fs_read_file` trick, case-insensitive via fsd's `find`), and
   spawns the first hit with the whole line as argv — foreground (waited +
   reaped, so no slot exhaustion), branching on console vs. capture like
   `cmd_exec`. See `CHANGELOG.md`'s "Standalone binaries, Stage 2."
3. **Shell environment — DONE.** A stack-local env store (`Env`: PATH + user
   vars) threaded like `cwd`; `env`/`set`/`unset`; `$VAR` expansion
   (`expand_vars`) — all relocation-safe (scalar comparisons, hand-rolled
   formatting). `run_path_command` reads `PATH` from it, so `set PATH=…`
   changes command lookup. Shell-local (not exported to children yet). See
   `CHANGELOG.md`'s "Standalone binaries, Stage 3."
4. **Externalize the commands — IN PROGRESS.** A shared `ulib` crate, then a
   thin `/bin` program per externalizable command, each reading argv and using
   `ulib`, dropping the shell builtin once its `/bin` version works. *First
   increment done:* `ulib` (syscalls, argv, output routing, decimal, `exit`,
   the panic handler) plus `echo`/`uptime`/`clear` — the commands needing
   neither the filesystem nor the cwd. *Filesystem increment done:* a
   **cwd-delivery ABI** (`CWD_STAGE`/`GET_CWD`, a per-task cwd mirroring argv,
   staged at `SPAWN`) plus `ls`/`cat` externalized — `ulib` grew the fs client
   layer (`cwd`, `resolve`, `fs_list_dir`/`fs_read_bulk`) so a spawned command
   resolves relative paths and defaults a bare `ls` to the current directory.
   See `CHANGELOG.md`'s "Standalone binaries, Stage 4 (first increment)" and
   "(filesystem increment)." *Write-command increment done:*
   `mkdir`/`rmdir`/`touch`/`rm` externalized — the path-only write ops, each a
   single `FSOP_*` via a shared `ulib::fs_op_path` helper. *Bulk-data increment
   done:* `cp`/`mv`/`writeat` externalized (`ulib` gained `fs_read_file`/
   `fs_write_bulk`/`fs_write_at`/`fs_mv`/`parse_u64`) — **the whole filesystem
   command surface now lives in `/bin`**.

   *Netd increment done:* `ping`/`resolve`/`fetch` externalized via capability
   delegation. A spawnable slot gets `TO_SHELL | TO_FSD | TO_CON` — not
   `TO_NET` — so the shell (which holds `TO_NET` statically) `DELEGATE`s it to
   the child at spawn (`delegate_net`), the same mechanism the program-to-
   program pipe uses; `ulib::net_call` retries briefly on `MSG_ERR_DENIED` to
   ride out the delegation race. Verified on QEMU with a NIC. **With the network
   commands out, the externalization arc is effectively complete.**

   *The commands that stay builtin, by design (established by trying `ps`/`kill`/
   `wait` and reverting):*
   - **`ps`/`kill`/`wait`/`fg` — job control.** They act on the kernel's task
     table, which the shell (task 0) sees directly. An externalized version runs
     in a *spawnable slot*, so it (a) lists itself and (b) makes a task number
     racy: the slot a `ps` reports is reused by the very next command, so
     `wait <n>` typed after `ps` waited on itself (observed: "that task is
     protected"). This is exactly why `kill`/`wait`/`jobs`/`fg`/`bg` are shell
     builtins in bash. `ps` is external in Unix only because Unix PIDs are
     stable; Ouroboros reuses slots immediately.
   - **`mount`/`selftest`/`help` — shell-coupled / low-value externalized.**
     `mount` drives the kernel USB rescan; `selftest` is the shell's own
     relocation proof; `help` is worth keeping as an always-available builtin
     (it's the fallback when `/bin` isn't mounted).

   (`cd`/`pwd`/`exit`/`exec`, plus `write` and the redirect/pipe syntax, always
   stay builtin.)

**Scale, honestly:** a multi-milestone arc (breadth comparable to a slice of
the network stack), but Stages 1–3 alone already deliver "type a bare program
name from `/bin`, with args and an environment" before most commands are
externalized — a satisfying, self-contained first target.

**Deferred, noted:** exporting the environment into child programs (a second,
argv-like ABI); and a minimal built-in fallback set for booting without `/bin`.
`/bin` needs real FAT32, so this is a `make run-image` / QEMU-verified feature
primarily (like the rest of the disk surface); on Parallels it needs a disk
(USB stick, reads-only posture).


---

## Multi-stage program pipelines (`a | b | c`) (scoped, IN PROGRESS)

The next arc, chosen after the standalone-binaries arc completed: turn the
two-stage pipe into a real N-stage pipeline of standalone programs. Stage 0
(five spawnable slots) and the netd-command increment (which proved runtime
`TO_NET` delegation) already landed the prerequisites; each pipeline link is
one producer→consumer `DELEGATE`, and a linear chain only needs the existing
*one-target-per-task* delegation (task *a* delegates to *b*, *b* to *c* — each
task has exactly one downstream target, so the general/transitive delegation in
"What's next" item 1 is **not** required for a linear pipe).

**Where it stands today (the patchwork to replace):** `parse_pipe` splits on
the *first* `|` only; the right side must be a single token with **no
arguments** and an explicit path (`cmd_pipeline`/`cmd_pipeline_prog` use
`spawn_path`, cwd-relative, **not** PATH); and a filter that isn't the last
stage couldn't route its output onward. The last limitation is the one already
fixed:

1. **Chainable filter shape — DONE.** `upper` was rewritten over `ulib` to read
   stdin (`MSG_RECV`) and write to its **stdout target** (`write_out`) instead
   of a hardcoded console, propagating end-of-stream (`end_of_stream`) so the
   next stage finishes. No regression to `X | upper` (target is the console
   there); it can now be a *middle* stage. The reference shape every future
   filter copies.
2. **N-stage parsing — DONE.** `split_pipeline` splits on every standalone `|`
   token into up to `MAX_STAGES` (8) trimmed stages (a fixed array, no `Vec`).
3. **argv on pipeline stages — DONE.** `spawn_stage` tokenizes each stage into
   its own argv; the "programs take no arguments" pipe restriction is gone, so
   `cat FILE | …` carries its file.
4. **PATH resolution in pipes — DONE.** `resolve_command` resolves a stage's
   command via `$PATH` for a bare name (the `run_path_command` probe, factored
   out) or as-is for a `/`-path, so `echo … | upper` works with bare names.
5. **N-stage plumbing — DONE.** `cmd_pipeline` (rewritten) spawns program stages
   right-to-left, `DELEGATE`s each adjacent link (a linear chain needs only the
   existing one-target-per-task delegation), and waits/reaps all; the first
   stage may be a builtin (captured and streamed to stage 2). The old
   `parse_pipe`/`PipeParse`/`cmd_pipeline_prog` patchwork was removed.
6. **More filters (payoff) — DONE.** `wc` (line/word/byte counts), `grep
   <pattern>` (substring line filter), and `head [N]` (first N lines) shipped as
   `/bin` programs over `ulib` (a new `ulib::pipe_recv` factors out the filter
   stdin read). `cat FILE | grep x | wc` and `ls /bin | grep C | wc` work.
   Later extended with four more of the same shape: `tail [N]` (last N lines, a
   fixed 64-line ring flushed at EOF), `nl` (`cat -n`-style line numbering),
   `rev` (per-line byte reversal), and `uniq` (adjacent-duplicate collapse).
   (`sort` deferred - it needs to buffer all input before emitting, unlike the
   streaming/line-buffered filters.)

**The multi-stage-pipeline arc is complete.** Only `sort` (full-input
buffering) is left as an optional future filter.

**Verification (steps 2–5, on `make run-image`, zero `-d int` aborts):**
`echo hello world | upper` → "HELLO WORLD"; `echo chained pipe | upper | upper`
→ "CHAINED PIPE" (three tasks, a real middle stage); `cat /pt.txt | upper` →
the file uppercased (argv producer); `echo x | nosuchprog`/`echo x | pwd` → the
not-a-program error; `pwd | upper` → "/" (builtin head). Combining `|` with
`>`/`>>` stays refused.


---

## A userland libc personality: C-program portability, ending at picolibc (2026-08-28)

The arc that made Ouroboros run C — the mechanism half of the "POSIX / C-program
portability" plan (that plan still lives in `ROADMAP.md` for its *remaining*,
still-forward parts: `posix_spawn`/`fork`-in-userspace, `select`/`poll`/signals/
`mmap`, and porting a real application). The full design retrospective is
`docs/postmortems/libc-arc-postmortem.md` (the twenty-first); the milestone facts are in
`CHANGELOG.md` (libc arc steps 1–6).

**The thesis, proven:** C portability is a *userland personality*, not a kernel
property. Across all six steps the kernel and loader were touched exactly once —
and that once was a deletion (two linker-script `ASSERT`s). A C program spawns
like any `/bin` program, talks to `fsd` over the same ninep verbs, and exits
through the same `EXIT`.

**How it was sequenced (each step a small addition on the last):**

1. **A first C program** (`libc/hello.c`, `make chello-bin`): clang →
   `aarch64-unknown-none` ELF → Rust's LLD against `programs/linker.ld` → the
   existing loader. Self-contained (its own `svc` stubs); no kernel/loader
   change. This closed the one real uncertainty — the toolchain path — so the
   rest was *growing a libc*, not inventing the mechanism.
2. **`.data`/`.bss` loader support:** userland programs may now have mutable
   globals/statics. The loader already loaded `p_filesz` and zeroed `p_memsz −
   p_filesz` per PT_LOAD (it did so for the Rust programs); the only blocker was
   `programs/linker.ld`'s `ASSERT(SIZEOF(.data/.bss)==0)` guards. The milestone
   was removing them + a fresh-per-spawn regression test.
3. **A minimal hand-rolled libc** (`libc/src`, `make cdemo-bin`): standard-ish
   headers + `crt0`, syscall stubs (`write`→`cond`, `read`→keyboard, `sbrk`→the
   heap, `_exit`→`EXIT`), `printf`, `malloc`/`free` over `sbrk`, `string.h`.
4. **File I/O + pipe-aware output** (`libc/src/file.c`, `make cfile-bin`):
   `open`/`read`/`write`/`close`/`lseek`/`fstat` over `fsd`, and a
   stdout-target-aware `write` so a C program works in a pipeline — which forced
   **buffered stdout** (flush on newline/full/exit) and **yield-retry on a full
   consumer mailbox** (the impedance match between a byte-at-a-time C API and a
   message-passing OS).
5. **Fids** (server-side open-file handles in `fsd`): `NP_OPEN`/`NP_PREAD`/
   `NP_PWRITE`/`NP_FSTAT`/`NP_CLUNK`, a per-client fid table, permission checked
   once at open. A fid *is* a POSIX fd *and* a 9P fid — the cluster-Phase-0 fid
   deferral cashed, one feature paying off twice.
6. **picolibc — the real C library** (`make cpico-bin`, `/bin/CPICO`): picolibc
   1.8.9 built `-fPIC` (self-relocates, zero `ABS64`) links against the *same*
   porting stubs (its `posix-console` stdio bottoms out at `read`/`write`), plus
   two carried compiler-rt 128-bit-shift builtins. Full `%f`/`%e`/`%g` float
   formatting, `snprintf`, `qsort`, `strtol` — what the hand-rolled libc
   couldn't do. Prebuilt lib committed under `third_party/picolibc-prebuilt`
   (regenerate with `scripts/build-picolibc.sh`), so `make` needs no meson.

**The load-bearing decision** was step 3–4's narrow waist of syscall stubs:
because it existed, the picolibc port (step 6) needed *no new porting code* — it
plugged into the same holes. **The one gate throughout** was the PIE relocation
contract (`ABS64` unloadable, `RELATIVE` fine); `-fPIC` satisfies it for C
exactly as `relocation-model=pic` does for Rust, and the whole picolibc port's
viability reduced to "does `-fPIC` picolibc emit zero `ABS64`" (it does).

**What is NOT done** (stays forward in `ROADMAP.md`): porting a real application
(SQLite, a small C compiler) — "port one more program"; and the architectural
mismatches (`fork`/`posix_spawn`, `select`/`poll`, signals, `mmap`). One open
follow-up noted: picolibc's `posix-console` stdout is unbuffered (chatty console
IPC) — line-buffer it.


---

## Parking lot (known future work, not yet sequenced)

Pulled from `docs/processes.md`'s "known rough edges" and `CLAUDE.md`'s
running "next milestone" notes — real gaps, not yet a committed next
phase:

**New gaps from the /bin + pipelines + filesystem work (2026-08-22):**

- **Real-hardware regression pass — DONE (2026-08-23), and it found a real
  USB bug.** Ran on real Parallels hardware via `prlctl`. **Part 1 (boot /
  kernel / shell): green** — boots to a working shell, `cond`/`netd`/`fsd` all
  supervised, `ps` shows the correct task table incl. the raised slot count,
  and `selftest` (the PIE/relocation self-test) passes; so the housekeeping
  (moving `fsd`'s source, the `build/` reorg), the +1700 lines of exFAT/ext2 in
  the `fsd` binary, and the slot bump did **not** regress the hardware boot
  path. **Part 2 (filesystem on a real USB stick):** the exFAT read-write
  driver is confirmed good on hardware — booting from a USB stick (an
  `espexfat.img` written to it) auto-mounts the exFAT partition and reads/writes
  work. **But the pass surfaced a genuine USB-subsystem bug** (see next item),
  invisible on QEMU, where the keyboard is synthetic and storage is virtio-blk.
- ~~**USB keyboard ↔ mass-storage contention on xHCI (real-hardware bug, found
  by the pass).**~~ — **DONE (2026-08-24), both halves confirmed on real
  Parallels hardware.** The "inverse correlation across two boot configs" turned
  out to be *two separate bugs*, each with its own fix:
  - **Mode A — keyboard works, storage degrades to I/O errors shortly after
    mount** (booting from the `.hdd`, stick attached late). Root cause:
    `usb_msd.rs` had **no BOT error recovery**, so a single contention-induced
    bulk-endpoint stall stayed halted forever and every later command failed.
    Fix: `xhci::reset_storage_endpoint` (Reset Endpoint + Set TR Dequeue on the
    bulk DCI — controller *commands*, which Parallels forwards, not the
    class-request BOMS Reset it doesn't) + a bounded retry-with-recovery in
    `usb_msd::bot_command`. Holds under realistic sustained reads + typing.
    (A *separate* issue surfaced here: a giant multi-MB `cat` got fsd
    supervisor-restarted mid-read — the long-read-vs-wedge-detector problem.
    **Fixed in v0.4.1** — the FAT32 read cursor, tracked below.)
  - **Mode B — storage works, the keyboard is never addressed** (stick present
    at boot, or booting from the stick). Root cause, pinned by a boot-log
    capture: `xhci.rs`'s port scan broke the wait loop on the **first** connected
    port and enumerated immediately, so the fast SuperSpeed stick won the race
    and the scan finished before Parallels' slower synthetic keyboard settled —
    and with no hot-plug it was missed for the whole boot (the log showed *only*
    the stick's port, "no boot-protocol keyboard among them"). Fix: a
    **minimum-settle + debounce** port scan (`SCAN_MIN_SETTLE_MS` 1500 /
    `SCAN_DEBOUNCE_MS` 400 / `SCAN_SETTLE_CAP_MS` 5000) so a slow device present
    alongside a fast one is caught. Confirmed: keyboard works both with the stick
    present at boot *and* booting entirely from the stick.

  Neither the "4-device pool limit" nor SCSI Unit Attention was the culprit.
  Postmortem-worthy (the two-bugs-wearing-one-symptom shape, and that QEMU hid
  both — its keyboard is synthetic and its storage is virtio-blk, never sharing
  the xHCI bus). **large-read fsd restart — FIXED (2026-08-25, v0.4.1).** The
  root cause wasn't the ping path the note below first guessed: `fat32::read_at`
  re-walked the cluster chain from the file's start every call (O(n²) over a
  chunked read), so a single late-offset request issued enough FAT reads to run
  past the *runnable*-wedge threshold (`WEDGE_TICKS`, 2.56s) — which no ping
  touches — and fsd was restarted mid-read. Fix: a `read_cursor` on
  `fat32::Fs` that resumes the walk on a forward read instead of re-walking, so
  each bulk request is O(chunk), fsd returns to `msg_recv` between chunks (the
  netd "drain between small bursts" pattern, reached structurally), and the
  read is O(n). Verified on QEMU: byte-exact reads, zero aborts, and a 1 MiB
  read 0.99s-with vs. did-not-finish-in-120s-without. The Mode A retry was
  deliberately left alone (hardware-only, unverifiable on QEMU, and the FAT-read
  reduction already shrinks its exposure). Remaining, tracked below: the
  read-side re-walk in a large `cp` (interleaved writes invalidate the cursor)
  and the same pattern in `exfat`/`ext2`. See the
  [userland & pipelines postmortem](postmortems/userland-and-pipelines-postmortem.md) and
  `CHANGELOG.md`'s "Large-read fsd restart fixed" entry.
- **GPT is parsed but not validated on read** — **FIXED (2026-08-27,** the
  small-gaps arc: header + entry-array CRC32 with backup-GPT fallback, tested by
  a host harness because the firmware auto-repairs a corrupt primary).** As
  recorded at the time: `fsd`'s `partition::discover`
  trusts the "EFI PART" signature; it doesn't check the GPT header/entry-array
  CRC32s or fall back to the backup GPT on a corrupt primary. Fine for the
  clean images we make, a robustness gap for a real damaged disk. (The
  *builder*, `scripts/mkgpt.py`, does write correct CRCs — UEFI requires them.)
- **Pipelines can't combine with `>`/`>>`** — **FIXED (2026-08-27,** the
  small-gaps arc: the last stage's stdout points at the shell, reusing the same
  redirect capture a single `cmd > file` uses).** As recorded at the time:
  `a | b > file` is refused (the last
  stage writes straight to the console; there's no capture of its output). A
  real feature would route the last stage's stdout into a file capture.
- **All three of these are FIXED**: `grep` gained `-i`/`-v`/`-n` and POSIX
  **extended regular expressions** (2026-08-29, the `regex` crate) and the
  twelve POSIX **character classes** (2026-09-02, v0.17.0); `head` got a
  cooperative `YIELD` rather than relying on a timeout, and `sort` shipped, both
  2026-08-27. As recorded at the time:
  **`grep` is substring-only and case-sensitive** (no regex, no `-i`); **`head`
  relies on the producer's send-timeout** when it exits early rather than
  actively signalling upstream; **`sort` isn't written** (it needs to buffer all
  input before emitting, unlike the streaming/line-buffered filters). All small,
  optional filter follow-ups.
- **A pipeline stage other than the first can't be a builtin** — **FIXED
  (2026-08-27,** a builtin may now sit at any position; it can only be a
  *source*, so a non-first one drains its upstream first).** As recorded at the
  time: (a later stage
  must be a program that reads stdin). Reasonable, but means e.g. `cat x | ps` is
  not meaningful; documented, not likely worth changing.

- ~~xHCI keyboard failing outright on a real, manually-launched
  Parallels VM~~ — **done, found and fixed the same day, by the user
  directly** (not by any of this project's own scripted testing, which
  never reproduced it — see `docs/ROADMAP.md`'s "Testing infrastructure"
  section for why: `make test-parallels` drives Parallels' own synthetic
  keyboard headlessly, with no live-rendered VM window competing for
  host CPU/GPU time). Root cause: every busy-wait in `xhci.rs` was
  bounded by a fixed iteration count, not real elapsed time — a real
  hypervisor can stall the guest's vCPU for a genuine, unpredictable
  duration (e.g. while actually rendering a live VM window on screen)
  without an iteration count reflecting that at all. Fixed by switching
  every wait to a genuine wall-clock deadline using the ARM generic
  timer's free-running counter (`CNTPCT_EL0`/`CNTFRQ_EL0`, pure
  system-register reads, no GIC or interrupts needed — the same
  property `timer.rs` already relies on). Confirmed fixed by the user
  on the exact real-world scenario that originally failed. See
  `CHANGELOG.md`'s "xHCI busy-waits switched from iteration-bounded to time-bounded" entry for
  the full writeup.
- ~~Diagnose the real-Parallels task-switch hang~~ — **done, same day it
  was found.** Root cause traced (well enough to fix) to task 1's idle
  loop using `wfe` — real hardware's `wfe` semantics under Apple's
  virtualization layer are the leading (still not fully proven)
  explanation. Confirmed fixed by swapping the idle loop for a plain
  busy-spin (`nop; b 1b`, see `tasks.rs`'s `el0_idle_template` doc
  comment) and re-testing: a sustained real-hardware interactive session
  showed a correctly, continuously incrementing tick count (`644` ->
  `1210` in one observed run) with no hang. Task switching is now
  unconditionally enabled again (the temporary `TASK_SWITCH_ENABLED`
  gate was removed entirely) — preemptive multitasking works on real
  Parallels hardware for the first time ever. A real, secondary, minor
  finding along the way, also root-caused and fixed the same day: an
  occasional dropped keystroke under active task switching, traced to a
  genuine logic bug in `xhci.rs::Device::poll_key` (not a hypervisor
  timing quirk) - a single polled report can legitimately carry more
  than one newly-pressed keycode at once, and the original code only
  ever translated and returned the first one, silently discarding any
  second one forever. Fixed with a small `pending` buffer draining every
  qualifying keycode from a report instead of just the first. Confirmed
  fixed on real Parallels hardware: ten consecutive `uptime` invocations
  back to back, zero drops.
- ~~Confirm virtio-console on real Parallels hardware~~ — done, and the
  answer is no. Tested on real hardware: a full PCI device inventory
  (`pci::log_all_devices`, kept as a permanent diagnostic) shows no
  virtio-console device over PCI, and no direct evidence of one over
  MMIO either. Parallels' actual serial port is very likely a
  proprietary device (PCI vendor `0x1ab8`, no public spec) - see
  `CHANGELOG.md`'s "Parallels console: virtio-console confirmed not applicable". Reverse-engineering that
  device was considered and explicitly declined (open-ended, no
  guaranteed payoff); revisit only if real documentation or driver
  source for it ever surfaces. The virtio-console *driver* itself stays
  in the tree, confirmed working on QEMU - just not the answer for
  Parallels.
- ~~Build a GOP framebuffer console (the real lead after virtio-console)~~
  — done, **and confirmed reaching a real, working shell prompt live on
  real Parallels hardware** ("take six" - `framebuffer.rs`/`font.rs`/
  `fbconsole.rs`, see `CHANGELOG.md`). Five real-Parallels
  test rounds, each finding and fixing one real bug: `open_protocol_exclusive`
  disconnecting firmware's own boot console from GOP; `try_virtio_console`'s
  MMIO scan freezing the boot with no console yet installed to report
  through (a reorder got a console installed, and that console then
  rendered the exception that led to the real fix); a genuine bus fault
  in `virtio_mmio::find_device`'s scan, decoded directly from that
  rendered exception, fixed with a safety gate covering every caller of
  that scan; and a *second*, differently-addressed instance of the
  identical fault at `gic.rs`'s `GICD_BASE` - proof the entire fixed
  low-1GB QEMU-shaped device-region convention (not just virtio-mmio) is
  unsafe on Parallels, fixed by broadening the same gate
  (`qemu_device_region_safe`) to cover GIC/timer setup too. **This is
  now done** - and the console's write-only limitation is also now done
  (see the USB HID keyboard driver item below). What was left from this
  era - no preemption on Parallels - is also now done, see the
  "Preemption on Parallels" item below.
- ~~A USB HID keyboard driver~~ — **done, and confirmed with a real,
  physical keyboard typing a full command line (with backspace) into the
  shell on real Parallels-on-Apple-Silicon hardware.** A genuinely large
  addition, as flagged when this was scoped: a from-scratch xHCI driver
  (`kernel/src/xhci.rs`) covering capability/operational register
  programming, the command ring, the event ring, device slot enable/
  address, control transfers, and - the mechanism that turned out to
  actually be required, see below - a real interrupt IN transfer ring.
  Five independently-confirmed real-hardware bugs along the way, none
  visible on QEMU: a PCI Command register bit-position error (Memory
  Space Enable is bit 1, not bit 0 - explained both the QEMU dev-loop
  quirk below and the real-hardware failure); a firmware panic
  (`PANIC@11.28 UEFI-exception-ArmPciCpuIo2Dxe.dll`, decoded from
  Parallels' own hypervisor crash log) from a PCI config-space
  BAR-reassignment write that real firmware doesn't tolerate the way
  QEMU's does; the discovered BAR landing outside the identity map's
  original single-L0-table-entry span, fixed by generalizing
  `mmu.rs` to allocate further top-level table entries on demand; the
  deepest finding, that Parallels' USB passthrough doesn't forward HID
  *class* requests (`SET_PROTOCOL`, `GET_REPORT`) to the real device at
  all (confirmed via a live, correct `GET_DESCRIPTOR` *standard* request
  returning Parallels' own real registered USB vendor ID, `0x203a`,
  right next to a `GET_REPORT` that kept echoing this driver's own Setup
  packet back) - fixed by using a real interrupt endpoint (armed via the
  standard `Configure Endpoint` xHCI *command*, not a class request) the
  way every production USB HID driver actually works at runtime, instead
  of polling `GET_REPORT`; and, once that interrupt endpoint was
  delivering real live data, discovering it was reading Parallels'
  virtual *mouse*, not the keyboard - fixed by scanning every connected
  port and checking each device's actual HID interface protocol
  (`bInterfaceProtocol=1`, Keyboard) before configuring it. Full
  technical write-up, including the debugging techniques that found each
  bug, in [`xhci-keyboard-postmortem.md`](postmortems/xhci-keyboard-postmortem.md) -
  written to be useful to other bare-metal-OS developers hitting the
  same class of problem, not just this project's own history.
  **Still coarse, worth knowing before building on this:** one port, one
  device, one slot (**update: lifted** - see the multi-device entry
  further below; every connected device is now enumerated, classified,
  and kept concurrently addressed), no hot-plug, no hubs, no real HID
  report-descriptor parsing (boot-protocol's fixed 8-byte layout assumed
  directly), no stall recovery on the interrupt endpoint specifically,
  only the first interrupt IN endpoint on a matching interface is ever
  configured.
- ~~Preemption on Parallels~~ — **fully done.** Real ACPI MADT discovery
  (`kernel/src/madt.rs`) replaced the old heuristic for GIC/timer setup,
  a GICv3 driver (`kernel/src/gicv3.rs`) is confirmed working on real
  Parallels hardware, and the task-switch hang found in the process
  (see the parking-lot item above) is fixed too - real, preemptive,
  two-task round-robin multitasking now works end to end on real
  Parallels hardware, confirmed by a sustained interactive test with a
  genuinely, correctly incrementing `uptime` throughout. See
  `CHANGELOG.md`'s "MADT/GICv3" entry for the full writeup, including the
  two real GICv3 bugs found and fixed on QEMU first (`GICR_IGROUPR0`
  Group-1 assignment, `GICD_CTLR`'s multi-bit enable) before ever
  risking a Parallels round trip on them, and the task-switch fix
  itself (idle task `wfe` -> busy-spin) - root-caused well enough to
  fix, not fully proven why real hardware's `wfe` didn't work as
  expected.
- ~~**Output redirection (`>`/`>>`)** — needs shell-level parsing this
  project doesn't have yet (splitting `cmd > file` into a command and a
  target). `cp` is done (see below); redirection is the one piece of
  the original "output redirection (`>`/`>>`), and anything else that
  needs a file to hold more than zero bytes" item still open.~~
  **Done** — `> file` (create/overwrite) and `>> file` (append) work
  for every builtin, entirely shell-side over the existing
  `fs_read_file`/`fs_write_file` syscalls (zero kernel changes, same
  compose-what-exists approach as `cp`): `run_line` peels a trailing
  redirect off the line before dispatch, command output goes through an
  explicit `Output` sink passed down to the handlers (a capture buffer
  when redirecting; error messages deliberately stay on the console -
  the POSIX stdout/stderr split), and `>>` is read-concatenate-rewrite
  bounded by the kernel's 512-byte per-syscall cap. That cap found a
  real bug during testing: a 1024-byte append buffer failed the
  kernel's `valid_user_range` check in a way indistinguishable from
  "no such file", silently turning append into overwrite. Confirmed on
  QEMU (overwrite/append/create-empty/persistence-across-reboot/both
  overflow refusals/error cases, zero aborts) and on real Parallels
  hardware (the `NO_FS` path - no disk driver exists there - plus a
  `test-parallels.sh` extension typing `>` as a real held-Shift
  scancode chord). See `CHANGELOG.md`'s "Output redirection" entry and
  `docs/shell-commands.md`.
- ~~**Lifting `mkdir`'s no-directory-extension limitation** - a full
  parent directory currently makes `mkdir` fail rather than growing it.~~
  **Done** — `insert_dir_entry` (the single choke point every
  entry-creating operation goes through: `mkdir`/`touch`/`write`/`cp`/
  `mv`) now grows a full directory by one cluster, claim-then-zero-then-
  link ordering so a partial failure never corrupts the chain; the
  `DirectoryFull` error is gone (unconstructable). The real correctness
  piece this exposed: `rmdir` freed exactly one cluster — correct only
  while directories were single-cluster by construction — and would have
  leaked extension clusters; fixed with a shared `free_chain` helper
  that also deduplicated `rm`'s and `write_file`'s identical existing
  loops. Confirmed organically on QEMU (fill a subdirectory past its
  512-byte cluster with 20 entries, write/cat on an extended-cluster
  file, root-directory extension too, reboot persistence, rmdir on the
  two-cluster directory, freed-cluster reuse, sibling integrity, zero
  aborts), see `CHANGELOG.md`'s "Directory extension" entry.
- ~~A real relocating loader (ELF + relocation processing) — would also
  lift the current `core::fmt`/`write!` restriction in userland
  programs.~~ **Done** — real ELF64 parsing and `R_AARCH64_RELATIVE`
  relocation processing, confirmed on both QEMU and real Parallels
  hardware (`core::fmt`/`write!` and slice/literal comparisons both work
  correctly now, via the shell's `selftest` command, on both platforms),
  plus a real pre-existing kernel bug this work surfaced and fixed (the
  SVC trampoline losing `x9` across every syscall — also confirmed fixed
  on real hardware via a genuinely multi-digit `uptime` value). See
  `CHANGELOG.md`'s "A real relocating loader" entry for the full writeup.
- ~~Blocking/waiting primitives, so tasks aren't limited to unconditional
  round-robin `wfe` polling.~~ **Done** — `tasks.rs` gained real
  `Runnable`/`Blocked(reason)` task state, a `block_current_and_switch`
  that suspends the calling task and switches to another runnable one
  mid-syscall (not via `wfe` - real Parallels hardware has a confirmed,
  unresolved hang when an EL0 task executes it, so this mechanism
  deliberately never does), and a per-tick wake-check. The shell's main
  loop now blocks on a real `read_char` syscall instead of busy-polling.
  Confirmed on QEMU and real Parallels hardware. A real, if incidental,
  bug surfaced and fixed along the way: the SVC trampoline's saved-frame
  layout never matched `Context`'s real field order (no `SP_EL0` slot at
  all, `ELR`/`SPSR` at the wrong offset) - harmless for every syscall
  before this one, since none needed the frame to be a fully
  interchangeable `Context`, but it directly corrupted the resumed
  task's `ELR_EL1` the first time one did. See `CHANGELOG.md`'s "Blocking
  primitives" entry for the full writeup.
- ~~Dynamic task creation and `exec()` — running more than one loaded
  program, or reloading one without a reboot.~~ **Done** — a new `spawn`
  syscall (16) loads a program from disk at runtime and starts it as a
  genuinely new, independent task alongside whatever's already running
  (`tasks::spawn`, not exec-replaces-current-process — the shell command
  is named `exec` to match this item's original wording, but nothing
  about the calling task is replaced). Needed a runtime physical-page
  bump allocator (nothing before this handed out RAM after boot
  services exited), `mmu::install_identity_map` made callable a second
  time (reusing the exact "swap the whole table set while code keeps
  running" mechanism already proven at boot, not a new incremental-remap
  primitive), and the scheduler grown from a fixed 2 slots to 4 with an
  `Unused` state for the two new ones. A real bug surfaced and fixed
  along the way: the ELF parser's `Vec`-based program-header parsing
  hung completely (no exception, no output) when called from this new
  runtime path, since the global allocator is boot-services-backed and
  invalid post-`exit_boot_services` — fixed with a fixed-capacity
  `[ProgramHeader; 16]` instead. Confirmed on QEMU (two shell instances
  alive concurrently, ticks still advancing, zero aborts) and on real
  Parallels hardware for every piece except the actual disk-load success
  path, which real hardware can't reach yet — a pre-existing,
  already-tracked gap (no working virtio-blk on Parallels at all, see
  below), not something this feature introduces. See `CHANGELOG.md`'s
  "Dynamic task creation and `exec`" entry and
  `docs/architecture.md`'s "Dynamic task creation" section for the full
  writeup.
- **Disk on real Parallels hardware — diagnosed (2026-08-17), and the
  answer rules out every documented PCI storage controller.** A
  dedicated diagnostic round (see `CHANGELOG.md`'s "Parallels disk
  diagnostic" entry) confirmed with fresh evidence, not the old
  inventory alone: the VM's own boot disk is attached as `sata:0`, yet
  the PCI bus shows **no storage controller of any kind** — the same
  five devices as ever (audio, EHCI, xHCI, virtio-net, and Parallels'
  proprietary vendor-`0x1ab8` device). Deliberately attaching a scratch
  disk as `scsi` with subtype `lsi-sas`, then `lsi-spi` (`prlctl set
  --device-add hdd --iface scsi --subtype ...` — the only interfaces
  prlctl offers an ARM64 EFI VM are `ide` and `scsi`; `buslogic` is
  rejected by Parallels itself as EFI-incompatible) changed nothing:
  the inventory is byte-identical, the emulated controllers simply
  don't exist on Apple Silicon. Conclusion: *all* storage on this
  platform flows through a non-PCI/proprietary path (the `0x1ab8`
  device is the only candidate), so "implement a documented spec"
  is not available for any *attached-image* disk. **The one real
  documented-spec lead left: USB mass storage.** The xHCI controller is
  on the bus and this kernel already drives it end to end (the
  keyboard); a USB storage device passed through to the VM would be
  reachable via USB Mass Storage Bulk-Only Transport + SCSI commands
  over that same driver — a genuinely documented protocol stack,
  building on the project's own working xHCI code, at the cost of disk
  content living on a real USB stick rather than `esp.hdd`. Untested;
  needs a real passed-through USB storage device to even scope
  properly.
- ~~**USB mass storage over xHCI**~~ — **DONE (2026-08-17, the same
  day it was scoped): real Parallels hardware has a working disk for
  the first time.** `usb_msd.rs` (Bulk-Only Transport + SCSI
  INQUIRY/READ CAPACITY/READ(10)/WRITE(10)) over new bulk endpoints in
  `xhci.rs`, a `BlockDevice` abstraction decoupling `fat32.rs` from
  virtio, boot-time auto-mount (QEMU) plus a `mount` command with a
  runtime port rescan (Parallels, where passthrough attaches seconds
  after boot). Confirmed end to end on real hardware: `mount` on the
  real Lexar USB 3.x stick → INQUIRY with its real vendor strings,
  capacity 243,404,800 sectors, FAT32 mounted, `ls` of the stick's
  actual contents. Reads and writes confirmed on QEMU (including
  reboot persistence and typing-during-disk-I/O keyboard survival);
  real-stick testing kept read-only by policy. **Historical scoping
  notes below kept as written.**
  **GO - confirmed with a real USB 3.x stick (2026-08-17, second
  enumeration check):** a SuperSpeed flash drive (`idVendor=0x21c4`,
  `bcdUSB` 3.2) passed through to the VM landed on the xHCI
  controller's port 3 at `speed=4`, enumerated through this kernel's
  own multi-device scan, and presented **exactly the target
  interface - `class=0x08 subclass=0x06 protocol=0x50`
  (SCSI-transparent, Bulk-Only Transport)** - with the mass-storage
  callout printed and the device left addressed, keyboard working
  alongside it. The driver plan below applies as written. **One real
  design input found by the same diagnostic:** Parallels attaches
  passthrough USB devices *a few seconds after* VM start - the
  temporary port dump showed only the mouse/keyboard 6 seconds in,
  and the stick appeared moments later mid-scan (the first, bare run
  missed it entirely) - so the storage driver needs a delayed or
  repeated port scan (or minimal hot-plug via Port Status Change
  events) rather than trusting the current boot-time one-shot.
  **The first enumeration check (a USB 2.0 stick) had already found
  the complementary negative:** A
  SanDisk Cruzer Glide (high-speed/USB 2.0, per Parallels' own device
  listing) was passed through via `prlsrvctl usb set` and confirmed
  `Connected-To-Vm: YES` while the VM ran — yet a temporary in-kernel
  diagnostic (dump every connected xHCI port at scan time, wait 6
  wall-clock seconds, dump again; removed after the answer) showed
  only the same two ports as always (virtual mouse, keyboard), before
  *and* after the wait. Conclusion: Parallels routes USB 2.0
  passthrough devices to the **EHCI (USB2) controller** — also on the
  PCI bus, but a whole separate host-controller driver this kernel
  doesn't have — not to xHCI. **Next concrete step: repeat the same
  zero-code check with a USB 3.x stick**, which should land on the
  xHCI root ports; only if that works does the driver plan below
  apply as written (the alternative — an EHCI driver just to reach
  USB 2.0 devices — is a second full HC bring-up, much worse value).
  If a 3.x stick enumerates,
  the driver work is: recognize a Mass Storage interface
  (`bInterfaceClass=0x08`, subclass `0x06` SCSI-transparent, protocol
  `0x50` Bulk-Only Transport) during the port scan the same way the
  keyboard's HID interface is recognized today, configure its bulk
  IN/OUT endpoint pair (the first non-interrupt endpoint type this
  driver would ever drive), and implement BOT's CBW/CSW framing around
  a minimal SCSI command set (`INQUIRY`, `READ CAPACITY(10)`,
  `READ(10)`, `WRITE(10)`) — then adapt `fat32.rs` to sit on a second
  block-device backend besides `virtio_blk::Device`.
  **Update (2026-08-17): the multi-device groundwork is done** — the
  known constraint this item named (one-port/one-device, keyboard and
  stick must coexist) is lifted: `xhci.rs`'s scan now enumerates every
  connected device into its own slot with per-device EP0 rings/output
  contexts, logs every interface's class/subclass/protocol (a
  passed-through stick's boot log now directly shows the mass-storage
  classification this item's scoping check needs, with an explicit
  class-`0x08` callout - already proven against QEMU's `usb-storage`
  via the new `make run-usb-multi` three-device rig, which showed
  exactly `0x08`/`0x06`/`0x50`), and keeps non-keyboard devices
  addressed, ready for a driver. Confirmed on real Parallels hardware
  (mouse + keyboard concurrently addressed, typing unregressed). See
  `CHANGELOG.md`'s "xHCI multi-device support" entry. Remaining
  constraints going in: everything stays polled, matching the rest of
  the kernel; no hot-plug (the stick must be attached before boot);
  no hubs.
- ~~Task destruction~~ — **done (2026-08-17).** The `EXIT` syscall (17)
  lets a task end itself: slot freed for a future `spawn`, EL0 mapping
  dropped, RAM reclaimed by the runtime allocator in the common LIFO
  case (leak otherwise — a bump cursor, not a free list, deliberately).
  Tasks 0 (boot shell/keyboard owner) and 1 (idle) are refused. Came
  with `hello/`, the second real userland program (banner + exit), the
  natural test vehicle since a spawned shell can never exit on its own.
  Confirmed on QEMU (exec/exit cycles visibly reusing the same slot
  *and* region base) and real Parallels (the typed-`exit` refusal
  path). What was deliberately left for a job-control milestone is
  now done too - `kill <n>` and `fg <n>` (keyboard handoff with
  automatic revert on the owner's death; a spawned shell is a real
  nested interactive session now) - and `wait()`/reaping landed the
  same day too: exit statuses are kept (`Zombie(status)` holds the
  slot until a `wait <n>` collects it - `kill` reaps immediately),
  `wait` blocks on the same machinery as `read_char`
  (`WaitReason::TaskExit`), and Ctrl+C interrupts a wait so the
  session can't be bricked. The task-lifecycle arc
  (spawn/ps/exit/kill/fg/Ctrl+C/wait) is complete; nothing is left in
  this area short of real signals/parent-child process trees. See `CHANGELOG.md`'s "Task destruction" entry.
- **Actual microkernel-style driver isolation** — moving components
  out of the EL1 kernel and into supervised EL0 processes, per
  `docs/research/research-minix-boot.md`'s comparison (process-boundary
  isolation, MINIX's answer) and `docs/research/research-helix-os.md`'s.
  **Part 1 — real IPC — is done (2026-08-17):** fixed-size (≤64-byte)
  copied messages, bounded per-task mailboxes, blocking `msg_recv` on
  the proven `WaitReason` machinery (Ctrl+C-interruptible), mailboxes
  cleared on task death, proven end to end by `pong/` (the fourth
  userland program, a real long-lived echo server) round-tripping
  messages with the shell on QEMU, and the error/interrupt paths on
  real Parallels hardware. **Part 2 — the first component actually
  moved — is done too (2026-08-18): the FAT32 filesystem lives in
  userland** (MINIX-style: pure logic, no MMIO/DMA — hardware drivers
  can't be meaningfully isolated without an IOMMU anyway). `fsd/` (the
  fifth userland program) owns the kernel's old `fat32.rs` essentially
  verbatim, boot-loaded into protected task slot 2; clients reach it
  via a synchronous `MSG_CALL` round trip (new syscall 29: direct
  delivery plus a reply-sender filter, MINIX-sendrec-shaped) carrying
  `FSOP_*` requests whose contracts are the old `fs_*` syscalls'
  verbatim; the kernel keeps only raw sector access
  (`BLOCK_INFO`/`BLOCK_READ`/`BLOCK_WRITE`, syscalls 26-28, accepted
  from task 2 alone — the "supervised" part), and syscalls 7-14 are
  numbering gaps now. `spawn` became a two-step staged flow (the
  kernel can't read a path anymore; `exec` reads via the server and
  feeds `SPAWN_STAGE`), and `mount` a server-first two-phase flow with
  device replacement. Confirmed end to end on QEMU (full disk surface
  over IPC, chunked exec, reboot persistence, FAT16 and
  missing-FSD.BIN degradation, the USB replace flow) and on real
  Parallels hardware (the whole mount → INQUIRY → server-side FAT32
  mount → `ls` of the real stick chain; reads only by policy). See
  `CHANGELOG.md`'s "Driver isolation part 2" entry. **The follow-up - EL0
  fault isolation + server supervision - is done too (2026-08-18):**
  an EL0 fault now kills just the faulting task and the system keeps
  running (a new resumable fault trampoline in `exceptions.rs`; a
  userland wild pointer used to halt the whole kernel), tasks blocked
  mid-`msg_call` to a dying task get a cleanly failed call on every
  death path (`tasks::fail_calls_to`), and a crashed filesystem server
  is restarted from an image kept at boot (remounting from disk,
  3-restart crash-loop cap, then graceful give-up). Confirmed on QEMU
  by direct fault injection: a crashing spawned program killed alone
  with the shell running on; fsd crashed mid-call four times - three
  restarts each followed by a working remount, then the capped
  give-up; a task-0 fault still halting cleanly. Not covered,
  deliberately: a wedged (looping, non-faulting) server - no watchdog
  **(update: a wedged server IS caught now, by the 2026-08-19 heartbeat
  in `supervisor.rs`; the crash-recovery here was also generalized past
  fsd to cover `cond` - see the "Recently completed" note near the top)**;
  and no journaling for disk state corrupted mid-write. Pipelines
  (`builtin | program`, data streaming between processes over IPC with
  an empty-message EOF convention and a real-tick timeout kill for
  non-reading programs - see docs/shell-commands.md) landed the same
  day, closing the last small item queued behind IPC. **Per-task memory protection is
  done too (2026-08-18): isolation is MMU-enforced now, not
  trust-based.** Each scheduler slot runs under its own
  translation-table view where only its own region is EL0-accessible;
  touching another task's memory faults and (via the fault-isolation
  work) kills only the toucher, proven by A/B fault injection on QEMU
  and confirmed on real Parallels hardware. The filesystem protocol
  became fully self-contained to survive this (payloads inline, no
  cross-task pointers - FSOP v2 over 768-byte messages), and the
  syscall boundary now validates every pointer against the caller's
  own region. Per-task ASIDs (a per-switch-TLBI optimization) were
  implemented, passed on QEMU, but faulted the idle task on real
  Parallels - reverted in favor of flush-on-switch, correct on both;
  ASIDs stay a recorded future optimization.
  **Part 3 - a second driver out of the kernel - is in progress
  (2026-08-19): the console server, `cond/`.** Per the
  microkernel-comparison assessment, moving a *second* component out is
  the highest-value proof the `fsd` pattern generalizes (the block
  transport can't move without an IOMMU, so the console's text-rendering
  logic is the candidate). **Stage 1 (byte-stream) is done and verified
  on QEMU:** `cond` is boot-loaded into a new protected slot 3
  (`CON_TASK`); userland output routes to it as batched `DSPOP_WRITE`
  `MSG_CALL`s and it forwards via the gated `CON_WRITE` syscall (33),
  with a `PUTC` fallback - the stdout-over-IPC substrate the pipe/redirect
  items wanted. A needed scheduler fix landed with it
  (`block_current_and_switch_to`: `MSG_CALL` switches straight to the
  destination server, making round trips sub-tick as the ABI doc already
  promised - without it, per-character echo dropped burst input).
  **Stage 2 (framebuffer) is done and verified on QEMU too:** the
  text-rendering logic (cursor, wrap, scroll, ANSI, the font) moved into
  `cond`, driving new *dumb* gated pixel primitives in `fbdev.rs` -
  `FB_BLIT`/`FB_SCROLL`/`FB_CLEAR` (chosen over mapping the framebuffer
  into EL0, which would need the MMU surgery that faulted real Parallels
  once). Confirmed on QEMU `ramfb` by QMP screendump (wrapped `help`,
  `clear` actually clearing - which never worked on the kernel's old
  fbconsole - and 32 `help`s scrolling cleanly); the kernel keeps a
  minimal emergency console (fbconsole/UART) for boot/faults.
  **Real-Parallels confirmation is pending** - the framebuffer backend is
  what matters most there (no UART console), on the user to test like
  every framebuffer milestone. See `CHANGELOG.md`'s "Console server"
  entry. **(Update: the general supervision/heartbeat mechanism named here
  as the next step is now done - 2026-08-19, `supervisor.rs`; and the
  capability model for who-may-call-whom that followed it is done too -
  2026-08-20, IPC send-mask enforced at the `MSG_SEND`/`MSG_CALL`
  boundary. See the "Recently completed" notes near the top.)**
- **Grant/safecopy IPC - the enforced bulk-transfer primitive - is
  done** (confirmed end-to-end on both QEMU and real Parallels hardware:
  `cat /hello.bin` streamed a full 5784-byte binary off the USB stick,
  no truncation, where the old `cat` stopped at 512 bytes). Two syscalls
  (`grant`/`safecopy`) move bulk file data directly between two isolated
  regions under a kernel-enforced capability (an explicit grant + an
  active call), lifting the 512-byte per-op cap for file reads/writes to
  `SAFECOPY_MAX` (2048): `cat` streams any size, `cp`/redirect handle
  larger files. This is the second half of MINIX's IPC design (small
  messages + kernel-mediated copies).
- **The FAT32 offset-write primitive (`fat32::write_at`) is done** -
  write at a byte offset, extending the file, without rewriting the
  bytes before it (a partial-sector read-modify-write, the one piece no
  prior write path had). `cp` streams through it and copies a file of
  **any size** now (proven on QEMU with the 72KB shell binary,
  reboot-persisted, and confirmed on real Parallels hardware - a
  streaming `cp` and a `>>` append both verified on the real USB stick);
  `>>` appends at the end of a file of any existing size (the old "too
  large to append" refusal is gone). ~~**Still next**:
  *interior/random-access* writes (`write_at` refuses
  an offset past EOF - no sparse files) for a future editor/log~~ **done
  (2026-08-21): `write_at` now supports a random-access write at any offset,
  zero-filling a past-EOF gap; the `writeat` builtin is the consumer - see
  `CHANGELOG.md`**; the
  **userland heap and guard page from this note are both done** (see
  `CHANGELOG.md`) - the stack is a 16KB *guarded* stack now, and each
  program has a 256KB raw heap area (`heap_info`) the shell uses to lift
  its capture cap; a real `alloc`-backed heap (`Vec`/`String`) stays
  blocked on stable (prebuilt lib`alloc` isn't PIE, `-Z build-std` is
  nightly); moving
  further components out of the kernel; and ~~program-to-program pipes (a
  task's own output still isn't capturable, so pipelines are builtin-left
  only - a stdout-over-IPC model is the real fix)~~ **done — a per-task
  stdout target made a program's output capturable (`exec > file`, pipes
  relayed through the shell), and runtime capability delegation (2026-08-21)
  then made `programA | programB` stream directly, shell out of the byte
  path. See the "Recently completed" notes above.**

---

## Users, permissions & account management arc — DONE (2026-08-28 → 2026-08-30)

Moved here from `ROADMAP.md` item 4 once complete. The step from "one implicit
user, whoever's at the keyboard" to a real identity + permission model with
on-device account management. Sequenced in four steps over the day, each a small
surface joined to machinery that already existed:

1. **Identity** — a kernel-owned uid/gid per task (`SET_ID`/`GET_ID`,
   `IDS`/`SAVED_IDS`), default root, inherited across spawn, root-gated. Kept the
   binding *in the kernel* (the only unforgeable task→sender source), a
   deliberate reversal of this item's earlier "probably userland" lean. Surfaced
   by `/bin/id`, the `su` builtin, and the `#`/`$` prompt.
2. **Login** — the shell gates each session on a `login:` prompt, authenticating
   username+password against `/etc/passwd` (`SHA-256(salt‖password)`) and
   dropping to that user via a POSIX **saved-uid** (logout restores root and
   re-prompts — chosen over a `login`-as-init process to avoid rewiring the
   capability model's "slot 0 = shell").
3. **Enforcement** — `fsd`'s `check_access` gates every file verb: caller uid/gid
   vs. inode owner/mode, owner→group→other, root bypass, `FS_ERR_PERM`. ext2-only
   (FAT/exFAT can't model owners); object + parent checked (ancestor-`x`
   deferred).
4. **Account management** ("close the security arc") — a shared, pure,
   **host-unit-tested** `accounts` crate (all `/etc/passwd`+`/etc/group` logic,
   hashing, salt, lookups, file rewrites) under `/bin/passwd`/`useradd`/
   `groupadd`/`usermod` (root-only), `su`/`id` by name, `/etc/group` **primary-gid**
   groups, and per-user **`/Users`** homes with `~`→`$HOME`. The arc also *fixed*
   a latent bug it surfaced: ext2 created new inodes root-owned, so a non-root
   user couldn't write its own home — `fsd` now stamps the creator's identity
   (`set_creator`) onto new inodes.

**How it was sequenced / what was learned.** The whole arc changed the kernel's
identity primitive once (step 1) and otherwise reused what existed — ext2's
on-disk mode/owner, the IPC sender, the cluster-auth SHA-256. The load-bearing
call in step 4 was **option 1 on a shared helper** (root-only tools now, the
`accounts` crate factored so a later `accountd`/setuid self-service tier is a
repoint, not a rewrite — option 1 is a strict subset of the server). Groups are
**primary-gid** because the kernel identity is one packed word; salts are
**clock-derived** and documented as weak. Retrospectives:
[`users-and-permissions-postmortem.md`](postmortems/users-and-permissions-postmortem.md)
(steps 1–3, the 20th) and
[`account-management-postmortem.md`](postmortems/account-management-postmortem.md) (step 4,
the 22nd).

### Steps 5–6: the deferred tier, closed (2026-08-29 → 2026-08-30)

Every refinement this arc deferred was closed within two days, **except one**.
The write-up above listed them as staying in `ROADMAP.md`; they did not stay
long, so here is where each went:

5. **The security follow-ups (2026-08-29)** — `/etc/shadow` (#28), supplementary
   groups (#31), ancestor-`x` traversal (#27), plus a virtio-entropy RNG,
   symbolic `chmod`, `chown` by name and `/etc/skel` (#26), and the docs and a
   supervisor fix the split had dropped (#32). Notable less for the code than
   for the *process*: the work began as one branch too large to review, and
   splitting it into one module per PR immediately found bugs in each that
   three passes over the combined diff had missed — including
   `read_account_file`'s deliberate overflow-returns-`0`, correct for
   `/etc/passwd` ("no accounts, root session") and a **total lockout** for
   `/etc/shadow` ("no secret", root included). See
   [`review-and-split-postmortem.md`](postmortems/review-and-split-postmortem.md) (the
   23rd).

6. **Self-service passwords, and a hole underneath them (2026-08-30)** —
   `accountd` (#30), the **fourth** server — `fsd`/`cond`/`netd`/`accountd` —
   in protected slot 5 (`NUM_TASKS` 10→11 and
   `FIRST_SPAWNABLE` 5→6, so it does not eat a spawnable slot). **A server, not
   a setuid bit**: the kernel does not read files, `fsd` does, so a `/bin`
   binary is read by the *shell* and handed to `SPAWN` — "this binary is
   setuid" would be an unverifiable claim by a user-controlled task, an
   escalation path straight through the component the capability model exists
   to distrust. The server asks the kernel who *sent* the message instead.

   Which turned out to be the harder half. `GET_ID(sender)` answers "who
   occupies slot N **now**"; a server authorizing a request is asking who
   occupied it **then**, and a caller can `MSG_SEND` (non-blocking), `EXIT`,
   and have its slot re-spawned first. `fsd` had that hole in **shipped** code
   on every permission check and every fid op, so it was fixed and merged
   separately (#36): the kernel binds the credential at *send*
   (`SENDER_ID`/`SENDER_GROUPS`). See
   [`asking-the-right-question-postmortem.md`](postmortems/asking-the-right-question-postmortem.md)
   (the 24th).

**What is left, and it is the whole of what is left:** per-user **cluster**
identity, promoted from a north-star note to the frontier in
[`ROADMAP.md`](ROADMAP.md) on 2026-08-30 — the 9P export authenticates a
machine, not a user, and `netd` relays remote requests as root, which
`accountd` turned from a theoretical gap into one with a privileged writer on
the far end.

## What Proem (now cpp) asked of Ouroboros, and the C-hosting plan: DONE (2026-10-01 to 2026-10-06)

Moved verbatim from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-06, the
day the C-hosting plan ([`roadmap/roadmap-c-hosting.md`](roadmap/roadmap-c-hosting.md))
reached its finish line: DevTools's preprocessor, `/bin/cpp`, running on a
booted image (#226). The intro below is the roadmap's as it stood that
morning; the items keep their own dated notes. Two follow-ups split from
them, a heap sized per program and a real file identity in `fstat`, stay on
the roadmap.

> **What Proem asks of Ouroboros, accepted 2026-10-01 and 2026-10-02, for
> later.** Five handoff notes, triaged and accepted. The heap one (#210),
> `unlink` (#215) and `fstat`'s fallback (#216) are done, 2026-10-05, and their
> notes closed; the system directories are not started. A
> sixth, a notice with Proem's smaller heap numbers, was taken on 2026-10-02
> and is in `handoffs/closed/`. Each note carries its evidence, its **Done when**
> and the reply below in full.
>
> - [x] **new** **A user heap of at least 1 MiB, ideally sized per program.**
>       `HEAP_PAGES` is 64 (256 KiB, `kernel/src/loader.rs`) for every
>       program; an empty file with Proem's `target.h` already takes 152 KB
>       of live `malloc`. Proem's figures, remeasured on 2026-10-01 after it
>       freed each file's text and shrank its tables: 342 KB for
>       `libc/picodemo.c`, 667 KB for its C11-header test, 2,031 KB for its
>       112-header picolibc test (down from 697, 1,459 and 3,560). The bound
>       is the one 2 MB region slot that holds code, heap, guard and stack:
>       1 MiB now holds everything but the picolibc test, which needs regions
>       larger than one slot, `mmu.rs` and `tasks.rs` work. Within one slot a
>       larger `HEAP_PAGES` costs no RAM (`allocate_runtime_region` rounds
>       every region to a whole slot already), only code room in every
>       program, the largest of which loads at 135 KiB today (`netd`, static
>       data included): 256 pages is the cheap first step and meets the
>       request. A size carried per program in the ELF is what goes further,
>       with multi-slot regions past 2 MB, wanted for that one test and for
>       the compiler later. Blocks step 8 of
>       [`roadmap-c-hosting.md`](roadmap/roadmap-c-hosting.md) (on `main`
>       since #217). Notes:
>       [`handoffs/closed/2026-10-01-from-proem-heap-growth.md`](handoffs/closed/2026-10-01-from-proem-heap-growth.md)
>       and, for the numbers,
>       [`handoffs/closed/2026-10-01-from-proem-heap-numbers.md`](handoffs/closed/2026-10-01-from-proem-heap-numbers.md).
>       *Built 2026-10-05 on `loader/heap-1mib`: `HEAP_PAGES` 256, so every
>       program's heap is 1 MiB and its image may be 241 pages (964 KiB,
>       `HEAP_INFO_IMAGE_MAX`); every user of the heap reads its size from
>       `HEAP_INFO`, so nothing else changed but the documents that stated
>       256KB. `/bin/CMEM` (`libc/cmem.c`, picolibc) mallocs 16 KiB blocks
>       until refused, writes and reads back every byte, and prints the
>       heap beside what malloc held: `heap 1048576 bytes, malloc held
>       1032192 bytes live in 63 blocks of 16384, 0 bad` on QEMU, and with
>       64 pages, the control, `heap 262144`. `cpico`, pipes, `sort` and a
>       143 KB redirect unchanged. The per-program size and regions past
>       one slot are the item below. Its review (`/code-review high`,
>       eight findings) added: `populate_region` zeroes the whole region
>       before loading, since a spawned program gets the slot the last one
>       gave back and read its heap and stack (a mutation without it: the
>       first `cmem` found 568,878 nonzero bytes, the second 1,043,155);
>       `cmem` exits 1 unless the heap is at least 1 MiB, malloc held it
>       within 64 KiB, and it read 0 before the first malloc, run twice in
>       one boot by `make test-heap` (both mutations, no zeroing and 64
>       pages, fail it); `sort`'s line index a quarter of the heap rather
>       than a fixed 8,192 lines; "costs no RAM" corrected, since a
>       boot-loaded program frees the rest of its slot, so the five boot
>       programs keep 768 KiB more each; the stale 256KB mentions. Its
>       first finding holds the merge: a redirect between 256 KiB and 1 MiB
>       now reaches the `fsd` stall below and leaves a short file where it
>       was refused, so the stall is fixed first. It was, by #211 (the
>       supervisor no longer restarts a busy `fsd`) and #212 (a FAT-sector
>       cache, so a write's cost no longer grows with the offset); with both
>       merged, the 758 KB redirect writes whole (below). Merged as #210
>       (`b38cee0`); the handoff note is done and in `handoffs/closed/`.*
> - [x] **fix** **A FAT32 write past about 170 KB stalls `fsd` long enough
>       to be restarted.** *Fixed by #211 and #212, 2026-10-05: no request
>       was slow; the supervisor saw a busy `fsd` runnable at every tick
>       (see "A server busy with a stream of requests is restarted as
>       wedged" above), and the per-request cost grew with the offset. The
>       guess below about one long request was wrong, and is kept as
>       written.* `cp /EFI/BOOT/BOOTAA64.EFI /k.bin` (758 KB) on
>       `make image` under QEMU: `server slot 2 wedged - no progress
>       (runnable) - restarting`, and `/k.bin` is left at 169,984 bytes
>       (176,128 in a second boot with the 256 KiB heap, so it predates the
>       1 MiB heap). A redirect of the same file stops at 243,712. So one
>       request runs longer than the supervisor's `WEDGE_TICKS` (2.5 s),
>       and the cost grows with the offset: a chain walk or a free-cluster
>       scan per request, to be measured before it is guessed. Newly
>       reachable by a redirect, which a 256 KiB capture refused; and it is
>       how Proem's `-o FILE` will write a large output. Found 2026-10-05.
> - [x] **new** **Stage the headers in two directories, and build `cpp`
>       with them built in** (`proem` until 2026-10-06). Steps 6 and 8 of the C-hosting plan, decided:
>       `/include` holds picolibc's 136 headers and a `target.h` generated at
>       build time with exactly `$(CFLAGS_OS)`; `/include/clang` holds
>       clang's eleven freestanding headers plus their `__float_*.h`,
>       `__stddef_*.h` and `__stdarg_*.h` helpers, copied from `$(clang
>       -print-resource-dir)/include` by glob, not by a kept list. Two
>       directories because `inttypes.h`, `limits.h`, `stdint.h` and
>       `stdnoreturn.h` exist on both sides and picolibc's `limits.h` reaches
>       clang's by `#include_next` (its line 143). `driver/cpp.c` is then
>       compiled with `-DCPP_SYSTEM_DIRS='"/include:/include/clang"'`, so
>       `cpp hello.c` needs no options. To check on the way: the FAT32 ESP
>       takes the lowercase, nested and `__`-prefixed names through `fsd`'s
>       long-name path, and the ext2 and exFAT images stage the tree too.
>       The stage has its own check (`cat /include/stdio.h`, `ls
>       /include/sys`, `ls /include/clang` on a booted image); the build
>       waits on steps 1 to 5 and the heap above, and its **Done when** is
>       the arc's finish line. *The stage is done, 2026-10-06 (step 6, #225;
>       `make test-include` on FAT32, ext2 and exFAT); steps 7 and 8 are
>       left, the build and whether the 1 MiB heap is room enough, which
>       only the build's first run can tell. `target.h` is generated with `$(CFLAGS_OS)
>       $(PICO_INC)`, the flags a picolibc program here is compiled with.*
>       *The build is done too, 2026-10-06 (steps 7 and 8, #226): `make cpp-bin`
>       from `CPP_DIR`, `/bin/CPP` staged, and `cpp hello.c` on a booted
>       image prints the program (`make test-cpp`).*
>       Note:
>       [`handoffs/closed/2026-10-01-from-proem-system-dirs.md`](handoffs/closed/2026-10-01-from-proem-system-dirs.md).
> - [x] **fix** **`fstat` leaves every field but two as it found them.**
>       `libc/src/file.c`'s `fstat` sets `st_size` and `st_mode` only, so a
>       caller's `struct stat` keeps stack garbage in `st_dev` and `st_ino`,
>       and Proem's `#pragma once` and include-guard skipping can take two
>       headers for one. First, and small: zero every field `fstat` does not
>       fill, which Proem reads as "no identity". Then a real identity: the
>       `NP_FSTAT` record (27 bytes, `ninep-abi`) has no inode or qid, so it
>       is a wire change across `ninep-abi`, both C headers and the Python
>       peers, plus an identity per filesystem (ext2's inode; FAT32 and
>       exFAT have none, so the directory entry's location; `/proc`'s own)
>       and an `st_dev` per server and per remote mount. Note:
>       [`handoffs/closed/2026-10-01-from-proem-fstat-identity.md`](handoffs/closed/2026-10-01-from-proem-fstat-identity.md).
>       *The first half built 2026-10-05 on `libc/fstat-fields`, and it
>       found worse than garbage: picolibc programs' `file.o` was compiled
>       with `-Ilibc/include` first, so against the hand-rolled `struct
>       stat` (`st_size` at 0, `st_mode` at 8) while the caller's is
>       picolibc's (`st_mode` at 4, `st_size` at 16). `fstat` wrote the
>       file SIZE into `st_dev`/`st_ino` and left `st_size` unset, so
>       Proem's identity was the size: two headers of one size were one
>       file. Now every picolibc port object is built with `libc/include`
>       on the quote path only (`-iquote`), so an angle-bracket include
>       cannot reach a hand-rolled header, and `fstat` zeroes the whole
>       struct, then fills size, and mode, uid and gid where the disk
>       records them (ext2); where it does not (FAT32, exFAT), the type
>       with 0666 or 0777, since `fsd` enforces nothing there (`S_ISREG`
>       was false there). `st_dev`
>       and `st_ino` read 0, "no identity". The hand-rolled `struct stat`
>       grew the same fields and the `S_IF*`/`S_IS*` macros, and the libc
>       objects now depend on the headers, so a header change rebuilds
>       them. `make test-crename` runs `/bin/CFSTAT` (`libc/cfstat.c`) on
>       both formats: a struct filled with 0xA5 must come back equal to
>       zero plus the four filled fields, mode 100644 on ext2 and 100000
>       on FAT32. It failed on both before the header order was fixed, and
>       fails without the zeroing. Its review (`/code-review high`, ten
>       findings) made the uid/gid check one that can fail (compared with
>       `ls -l /etc/passwd`, read through the shell's own path, not with
>       themselves), added a directory (`S_ISDIR` on `/etc`), zeroed the
>       reply buffer (a shorter record left the mode-valid byte to the
>       stack), read the flags as the full u32, put the remaining `STAT_*`
>       offsets on `check-wire-constants.py`'s list, made `-iquote` the
>       rule for all three port objects (`crt0.o` and `os.o` still had the
>       hand-rolled headers first; the port's internal hooks moved to
>       `sys.h`), and chose the 0666/0777 above over 0000. Mutations: uid
>       read from the gid offset, and the directory test inverted, each
>       fail it. Merged as #216 (`8e132c3`); the note is done and closed,
>       its reply warning Proem that `st_dev`/`st_ino` carried the file
>       size until then.*
> - [x] **Rename CPP to Proem in the C-hosting plan** on the branch that
>       carries it (`docs/c-hosting`, not on `main`): `/bin/proem`,
>       `proem-bin`, `PROEM_DIR` defaulting to `../Proem`, `driver/proem.c`,
>       the finish line's command, and the plan's index line. **Done
>       2026-10-04, `69653a8`**, before the plan merges, so `main` never
>       carries the old names. Note:
>       [`handoffs/closed/2026-10-01-from-workspace-proem-rename.md`](handoffs/closed/2026-10-01-from-workspace-proem-rename.md).
> - [x] **new** **`unlink` in the C port.** picolibc's `remove` calls
>       `unlink`, which nothing in `libc/src` defines, so linking Proem (which
>       removes its `-o` output after a failed run, as Clang does) fails on
>       the undefined symbol. One more `np_request` in `libc/src/file.c`,
>       `NP_RM` on the resolved path beside `open`'s `NP_OPEN`; 0 on success,
>       -1 with `errno` (`ENOENT` for a missing file) from step 2 of the
>       C-hosting plan, so it lands with or after that step. Done when a C
>       program on a booted image removes a file it made, `ls` no longer
>       shows it, and a second `remove` gives -1 and `ENOENT`. Note:
>       [`handoffs/closed/2026-10-01-from-proem-unlink.md`](handoffs/closed/2026-10-01-from-proem-unlink.md).

## What Edit asked of Ouroboros: DONE (2026-10-05 to 2026-10-08)

Moved verbatim from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-09,
after DevTools's editor ran here as `/bin/edit` (#240) and the last item,
one typing helper for the QEMU rigs, merged (#242). The intro below is the
roadmap's as it stood that morning; the items keep their own dated notes.
One follow-up split from them, a stale reply after an interrupted call,
stays on the roadmap.

> **What Edit asks of Ouroboros, accepted 2026-10-05.** Edit moved into
> DevTools (`~/Projects/DevTools/edit/`) on 2026-10-06, so these are DevTools's
> requests now, and replies about the editor go to DevTools's
> `docs/handoffs/` (handoff
> [`handoffs/closed/2026-10-06-from-devtools-edit-moved.md`](handoffs/closed/2026-10-06-from-devtools-edit-moved.md)).
> Two handoff notes:
> a full-screen editor's needs, which is item c below (a text editor and
> full-screen terminal control) made concrete, not started; and `rename` in
> the C port, done in #215 and its note closed.
>
> - [x] **new** **One paced-typing helper for the QEMU rigs.** `type_raw`
>       (bytes on the serial line at `drive_qemu.TYPE_DELAY`, no Enter) is
>       copied into six rigs (`test-kbd-mode`, `test-kbd-cut`, `test-ctermios`,
>       `test-nav-keys`, `test-cpoll`, `test-edit`), and `sendkeys` into four.
>       A fix to the pacing has to reach all of them. Move both into
>       `drive-qemu.py`'s `Guest` (found by the fourth high review of #240,
>       left out of that PR as a change to six rigs). Done when no rig
>       defines either, and every rig that used them still passes.
>       *Done 2026-10-08: `Guest.type_raw` (which `type_line` now uses) and
>       `drive_qemu.sendkeys(monitor, names, delay, hold=None)`; the eight
>       rigs that had copies use them (`test-usb-hub`'s text typer is now
>       `type_usb`, built on the shared one), and all eight pass.*
> - [x] **new** **`poll` and `/bin/edit`.** DevTools asks for `poll` on
>       fd 0 (`<poll.h>`, one `pollfd`, `POLLIN`, a timeout of -1, 0 or
>       milliseconds to within about 10 ms, fd 1 flushed first) and for Edit
>       built into the image as cpp is, from `EDIT_DIR`. `poll` is the one
>       symbol Edit's Ouroboros platform file still lacks. Done when
>       DevTools's `make -C edit ouroboros-build` finds every symbol, and on an
>       image from `main` `edit hello.txt` opens full screen, an arrow moves
>       the cursor, `^Q Q` repeats until a key stops it, and `^K D` saves.
>       Note:
>       [`handoffs/closed/2026-10-08-from-devtools-edit-poll.md`](handoffs/closed/2026-10-08-from-devtools-edit-poll.md).
>       *Built 2026-10-08 (#240): `poll` in `libc/src/file.c` over a new
>       system call, `KEY_WAIT_UNTIL` (71), which blocks until a key is
>       waiting or the deadline passes, to a tick's precision (about 20 ms,
>       not the note's 10: settled by Hans against a spin), and leaves the
>       key in the kernel for `read`. Its first form spun on `YIELD`, a core's worth
>       whenever nothing else ran, and took the key into the program, where
>       it died if the program exited unread (the two high reviews of #240).
>       Also `make edit-bin`, and the rigs `make test-cpoll` and `make
>       test-edit`.*
> - [x] **new** **A console and keyboard a full-screen editor can use.**
>       Five parts, in Edit's order: (1) `cond`'s framebuffer backend
>       interprets `ESC [ r ; c H` (it ignores the parameters today and
>       goes home), `ESC [ K`, `ESC [ 2 J`, `ESC [ 7 m`/`ESC [ 0 m`/`ESC [
>       m`, and swallows `ESC [ ? 25 l/h` without drawing; (2) the USB
>       keyboard sends the VT100/xterm sequences for the arrows, Home, End,
>       Page Up, Page Down, Delete, F2 and F3, which `xhci.rs`'s
>       `keycode_to_ascii` drops; (3) the screen size readable by an
>       ordinary program on both backends (`CON_INFO` is gated to `cond`,
>       and `more` assumes 24 rows); (4) a per-program opt-out of the
>       Ctrl-C kill, so 0x03 reaches it as a key (WordStar's page down);
>       (5) `main(argc, argv)` in `crt0.c`, which called `main(void)`
>       (*(5) done 2026-10-05 by #219, step 1 of the C-hosting plan; `make
>       test-cargs`*) (*(1) done 2026-10-07 by #228, `/bin/VTPROBE` drawing
>       each sequence and `make test-cond-vt` reading the screen back by
>       pixel; on top of #227, the FP/SIMD save it turned up*) (*(2) done
>       2026-10-07 by #229, `/bin/READKEY` printing each key's bytes and
>       `make test-nav-keys` pressing them on QEMU's USB keyboard; the
>       shell and login now drop the sequences instead of inserting their
>       tails*) (*(3) done 2026-10-07 by #230: `CON_INFO`'s size fields
>       open to every task, `ioctl(TIOCGWINSZ)` in the C library (0 by 0 on
>       a serial console, whose size is unknown), `ulib::screen_size`, and
>       `more` paging by the real height; `make test-cwinsz`*). Done
>       when a program in this tree, on the framebuffer console, writes
>       each sequence of (1) and prints the bytes each key of (2) sends,
>       and a C program's `main` receives its arguments. (4) touches the
>       one choke point every keyboard path funnels through
>       (`syscall.rs`'s Ctrl-C interception), so it needs its own design
>       note first. *Design note written 2026-10-07:
>       [`roadmap/roadmap-ctrl-c.md`](roadmap/roadmap-ctrl-c.md), a per-task
>       `KBD_MODE` with Ctrl+\ as the way out, `termios` in the C library,
>       and a kernel input queue for the two hazards below; its four
>       decisions settled by Hans the same day, as recommended. DevTools
>       answered 2026-10-08 that Edit does not bind ^\, and step 1
>       (`KBD_MODE`, Ctrl+\ as the way out, `make test-kbd-mode`) was
>       built the same day (#235), step 2, `tcgetattr` and `tcsetattr` in
>       the C library (#236), and step 4, the shell's reset after a kill
>       (#237); and step 3's second half the same day, designed in the
>       plan with its four decisions (E1 to E4) settled by Hans and built
>       (the queue now `keyseq::KeyQueue`, host-tested). Every step is
>       built, and DevTools told by notice (2026-10-08,
>       `~/Projects/DevTools/docs/handoffs/closed/2026-10-08-from-ouroboros-editor-ctrl-c-item-4.md`);
>       the note is closed:
>       `~/Projects/DevTools/docs/handoffs/closed/2026-10-07-from-ouroboros-ctrl-backslash.md`.* Two hazards for that design, from the high review of
>       #229: a key's sequence is queued whole but delivered a byte at a
>       time, so a change of keyboard owner (a program killed between the
>       ESC and the rest) hands the tail to the next owner, and a serial
>       byte can land inside a USB sequence; and `on_tick`, which consumes
>       one byte from a running foreground program's keyboard to watch for
>       Ctrl-C, now drops a byte from the middle of a sequence rather than a
>       whole key, so an editor busy redrawing can read `[A` as text. A peek
>       at that choke point, consuming only a Ctrl-C, fixes the second.
>       Note:
>       [`handoffs/closed/2026-10-05-from-edit-editor-console.md`](handoffs/closed/2026-10-05-from-edit-editor-console.md).
> - [x] **new** **`rename` in the C port.** picolibc declares it and
>       nothing defines it, so a C program calling it fails to link. One
>       `np_request` in `libc/src/file.c`, `NP_MV` on the two resolved
>       paths, which already replaces an existing ordinary file (fixed
>       2026-09-02); 0, or -1 with `errno` once step 2 of the C-hosting
>       plan gives one. Same shape as Proem's `unlink` above; land them
>       together. While there, `FSOP_MV`'s doc comment in `syscall-abi`
>       still says the destination must not exist. Done when, on FAT32, a
>       C program's `rename("a.tmp", "a.txt")` with both present returns 0,
>       `a.txt` holds what `a.tmp` held, and `a.tmp` is gone. Note:
>       [`handoffs/closed/2026-10-05-from-edit-rename.md`](handoffs/closed/2026-10-05-from-edit-rename.md).
>       *Built 2026-10-05 with `unlink` above, on `libc/unlink-rename`:
>       both in `libc/src/file.c`, over `NP_RM` and `NP_MV`, resolving
>       their paths through the helper `open` now shares
>       (`resolve_target`), so a path on a partition or remote mount goes
>       where `open` would send it. `rename` across two mounts answers
>       `EXDEV` without a request. Both set `errno` where the C library has
>       one (picolibc; the hand-rolled libc has none and reports through
>       `ouro_last_fs_status`), ENOENT for a missing file; step 2 of the
>       C-hosting plan extends that mapping to the rest of the file.
>       `sys.h` gained `NP_RM`, `NP_MV` and three `FS_ERR_*` codes, all on
>       `check-wire-constants.py`'s list (a mis-numbered `NP_RM` fails it).
>       `make test-crename` (`scripts/test-crename.py`, `/bin/CRENAME`,
>       `libc/crename.c`) runs both notes' checks on FAT32 and on ext2,
>       the ext2 boot with a partition at `/mnt/f` for `EXDEV`, then `ls /`
>       for leftovers. Mutations: an `unlink` that sends nothing, and a
>       `rename` without the cross-mount check, each fail it. `FSOP_MV`'s
>       doc comment no longer says the destination must not exist. Its
>       review (`/code-review high`, ten findings) found the worst one
>       below this layer: no part of `fsd` refused moving a directory into
>       its own subtree, which on ext2 orphans the subtree; `NP_MV` now
>       answers `FS_ERR_INVALID_NAME` for it, for every client (the shell's
>       `mv` included), by the names as sent, so a `..` that hides the
>       overlap from a raw 9P peer is not caught. Also from it: an empty
>       path is ENOENT (it named the cwd); `.` and `..` collapse before the
>       namespace picks a mount (`/mnt/f/../../x` went to the wrong tree);
>       the errno map covers every code (EEXIST, ENOTEMPTY, ENOSPC, EINVAL,
>       EBUSY, ENODEV...), and a cross-mount refusal records
>       `FS_ERR_CROSS_DEVICE`; `errno` is switched on by the build
>       (`-DOURO_HAVE_ERRNO`), not by what is on the include path; `remove`
>       is the port's own, taking an empty directory through a new
>       `rmdir`; and the rig waits for and grades the summary line, which a
>       substring match passed on a run cut short. Mutations for each new
>       check: no subtree refusal, no normalization, no empty-path refusal,
>       each fail `test-crename`. Merged as #215 (`e0c8e09`); both handoff
>       notes are done and in `handoffs/closed/`.*

The last item, the stale reply after an interrupted call, was done on
2026-10-09 (#244) and moved here the same day with the roadmap's closing
note on the block, verbatim:

> **What Edit asked of Ouroboros, accepted 2026-10-05: done 2026-10-08.**
> Edit is DevTools's editor (`~/Projects/DevTools/edit/`), on the image as
> `/bin/edit` since #240. Its notes are all in `handoffs/closed/`, and the
> finished items moved to [`roadmap-completed.md`](roadmap-completed.md) on
> 2026-10-09. What was left was one follow-up found while building them, now
> built:
>
> - [x] **new** **A stale reply after an interrupted call.** Ctrl+C (and
>       since #235 Ctrl+\) interrupts the boot shell's message waits, its
>       `MSG_CALL`s to the servers included (`RECV_INTERRUPTED`); the
>       server's reply, still on its way, then lands in the shell's mailbox
>       and `try_recv_message_from` takes it as the answer to the NEXT call
>       to that server, which gets the wrong reply. Older than #235 (since
>       #232 the waits read the keyboard); found by its fourth high review.
>       #235 narrowed it (a reply already waiting is delivered before an
>       interrupt is looked for) but did not close it. The third high
>       review of #238 found the same root costs keys at the prompt: the
>       shell's echo is a call to `cond`, so a Ctrl+C typed right after a
>       letter can interrupt that call and flush the letter, a loss that
>       depends on timing. Never interrupting a call's reply wait would end
>       both. Two shapes to
>       weigh: a call's reply wait is never interrupted (the stuck `recv`
>       and the wedged server are what interruption is for, and a call to a
>       wedged server is the second), or calls carry a sequence number the
>       reply echoes, so a late reply is recognised and dropped. Done when a
>       rig interrupts the boot shell during a call held open by a slow
>       server and the shell's next call to that server gets its own reply.
>       *Built 2026-10-09 (#244), the second shape, after two others were
>       built and reviewed out. A server reads the request's call handle
>       with `SENDER_CALL` (74), `(call number << 8) | slot`, the number
>       unique within a boot, and answers with `MSG_REPLY` (73), which the
>       kernel delivers only while the caller is still blocked in that call
>       (`tasks::reply_target`); `SAFECOPY` takes the same handle, and a
>       `MSG_SEND` is never taken as a reply (the reply exemption is gone).
>       fsd, cond, accountd, netd and pong reply this way; netd's parked
>       requests keep the handle beside the caller's identity. The first
>       form made a call's wait ignore Ctrl+C: its review found a `cpu`
>       whose remote command never stops printing held the console for good
>       (netd answers only at the end or after 30 s of silence), and a
>       Ctrl+C typed while a program loaded reached the program as a key.
>       The second recorded the abandoned call and made the next call to
>       that server wait for the old answer before sending: its review found
>       a stuck `cpu` then held every netd call, logout's key drop among
>       them, so a Ctrl+C there left the user's key held. Reading the code
>       also corrected the account above: no server holds a send right to
>       slot 0, so a late answer never reached the mailbox; it got in by the
>       reply exemption while the shell was blocked in its next call, and
>       that call's own reply was refused. The same window let a `SAFECOPY`
>       for the old request reach the next call's grant, and a killed
>       caller's refilled slot calling the same server take its answer
>       (fsd and cond replied by slot); both are closed with it.
>       Its own high review found the call number checked only at
>       `MSG_REPLY`'s gate, while any `MSG_SEND` from the server, direct or
>       queued, still completed a waiting call: now a call's wait takes only
>       `deliver_reply`, never the mailbox, and the call number is cleared
>       when the call ends. Also from it: `REPLY_STALE` moved into the error
>       band (`MAX-43`, the floor to `MAX-44`, `sys.h` following), each
>       server reads the handle once on receipt and passes it down, `fsd`
>       frees an open's fid and `netd` does not count it when the reply is
>       stale, the supervisor's ack is `MSG_REPLY` only, and `MSG_SEND`'s
>       packed-identity arm, used only by parked replies, is gone.
>       `make test-call-interrupt`: two host 9P peers hold every reply
>       4.5 s; Ctrl+C cuts `cd /mnt/s/SUB` short, `cd /mnt/b/NOPE` then
>       fails on its own answer while SUB's arrives and is refused, Ctrl+\
>       cuts a call short too, and `pwd` stays `/`. Controls: the call number
>       not compared (`cd` took SUB's "exists"), a call's wait not
>       interruptible; both fail it.*

## What DevTools asked of Ouroboros first: the linker, DONE (2026-10-14)

Moved verbatim from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-15,
the first item of the block "What DevTools asks of Ouroboros next", which
stays there with the allocator and the items split from it.

> - [x] **DONE 2026-10-14** **Link `/bin/edit` and `/bin/cpp` with DevTools's `ld`,
>       and boot them.** Built the same day: `make CLINK=devtools`;
>       `test-edit` and `test-cpp` pass on that image (`CHANGELOG.md`). A choice of linker for those two links only
>       (`ld --target=ouroboros --gc-sections` on the same inputs, `ld.lld`
>       staying the default), `ld` built from the sibling checkout as Edit
>       and cpp are, then `make test-edit` and `make test-cpp` on an image
>       linked that way. The reply names the commit. From then on, a change
>       to `programs/linker.ld` or the C programs' link flags owes DevTools
>       a `notice`, since `ld` holds that layout in its code. Note:
>       [`handoffs/closed/2026-10-14-from-devtools-link-with-ld.md`](handoffs/closed/2026-10-14-from-devtools-link-with-ld.md).

## picolibc's optional flags, DONE (2026-10-16)

Moved from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-16, from
the block "What DevTools asks of Ouroboros next", which stays there with
the allocator and DevTools's cc-and-as item. Marked done with what was
built; the item's own text follows as it stood when it was open.

> - [x] **DONE 2026-10-16** **picolibc's optional flags, 30 of 31 probed NO.**
>       Built as the last paragraph says: `--ld-path` in `c_link_args`, 27 of
>       31 compiler probes YES (the four NO are flags clang lacks; five link
>       probes say NO, none used by this build), `libc/picolibc-patches/0002`
>       undefining the eleven macros and `build-picolibc.sh` removing
>       `complex.h` (`rm`, not a deletion hunk), the include tree the
>       pinned one byte for byte, the two hand-passed malloc flags and the
>       implicit-declaration demotion dropped (picolibc passes the first to
>       its 13 malloc files; the second has nothing left to demote).
>       `-fno-builtin` goes to the 33 files picolibc marks, not every file.
>       `make test-cfenv` (`/bin/CPICO fenv`) checks the exceptions and
>       fails on the old library; every C rig passed with both linkers
>       before `LIB_PIN` moved (`CHANGELOG.md`).
>
>       *As written while open (2026-10-15):* Found
>       2026-10-15: `libc/picolibc-cross.txt` puts `--ld-path` on the
>       compiler line, clang warns it unused on every compile, and meson
>       probes with `-Werror=unused-command-line-argument`, so picolibc has
>       been built since 2026-08-28 without `-fno-builtin`,
>       `-ffunction-sections`, `-frounding-math`, `-fno-common`,
>       `-fno-stack-protector` and the rest. `-fno-builtin-malloc` and
>       `-free` are passed by hand now: without them nano-malloc's `realloc`
>       and `memalign` dropped size stores and `main`'s library could hang.
>       Without `-frounding-math`, `round()` and `fdim()` raise spurious
>       overflow and inexact exceptions (`round(1e308)` sets both; the review
>       of #301). Moving `--ld-path` to `c_link_args` fixes every probe
>       (tried: four NO remain, each GCC-only or a link probe `-nostdlib`
>       cannot pass) but also defines `_HAVE_LONG_DOUBLE`, `_HAVE_COMPLEX`
>       and nine others in `picolibc.h`, installs `complex.h`, ends the
>       implicit declarations the cross file now demotes (four long double
>       functions whose prototypes those macros hide), and needs the
>       quad-float helpers (`__addtf3` and the rest) once a program uses
>       `long double`. DevTools's `cc` refuses `long double` here, binary128
>       in software, which is on DevTools's roadmap. **Waits on** that:
>       [`handoffs/closed/2026-10-15-from-devtools-picolibc-long-double.md`](handoffs/closed/2026-10-15-from-devtools-picolibc-long-double.md).
>       **It need not wait** (the max review of #301 showed): move
>       `--ld-path` to `c_link_args`, and add a second header patch in
>       `libc/picolibc-patches/` that undefines the eleven macros, and drop
>       `complex.h` (Apple `patch` leaves it empty: `rm`, or `patch -E`); the
>       include tree then hashes to `check-picolibc`'s pin unchanged, and
>       `libc.a` gains `-frounding-math`, `-fno-builtin` and the rest. Its
>       cost: the archive grows about 600 KB (programs shrink), every object
>       changes, so the C rigs and `test-malloc` run on it and `LIB_PIN`
>       moves. Its own PR. When DevTools's `long double` lands, the macros
>       patch goes, with a notice.

## The spawn staging buffer, DONE (2026-10-16)

Moved from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-16, from
the block "What DevTools asks of Ouroboros next", where the cc-and-as item
it blocked stays. Marked done with what was built; the item's own text
follows as it stood when it was open, its 131,072 the bound of then.

> - [x] **DONE 2026-10-16** **A program file larger than the 128 KB spawn buffer.**
>       The larger buffer, not streaming: `SPAWN_STAGING_SIZE` is 1 MiB, and
>       the kernel asserts at build time that it covers `loader::image_max()`
>       (964 KiB), so a program is refused for its image before its file.
>       Streaming would have changed `SPAWN`'s ABI and the region
>       allocator's order for 896 KiB of RAM; the static is zeroed, so the
>       PE file is unchanged. `make test-spawn-size` runs `/bin/ARGS` padded
>       past the old bound and to the new one, refuses it one byte over, and
>       spawns after the refusal; with the old constant it fails. A 1 MiB
>       file stages in about 0.7 s on QEMU (`CHANGELOG.md`). The high review
>       of #303 found the latch it rests on was a high-water mark: one
>       chunk near the end made the previous stager's bytes below it count
>       as staged, so a new owner could spawn a binary it may not read.
>       `SPAWN_STAGE` takes chunks in order since, checked by
>       `test-spawn-owner`'s `stageprobe sparse`.
>
>       *As written while open (2026-10-15):*
>       `SPAWN_STAGING_SIZE` (131,072, `syscall-abi`) bounds every program
>       file: spawn refuses a larger one. clang's `/bin/CPP` is 107,648
>       bytes, about 23 KB under it, and cpp is built unpinned from
>       `../DevTools/cpp`, so its own growth closes that. A larger buffer, or
>       a program streamed into its region rather than staged whole, is the
>       choice; the staging owner (`claim_staging`) and `make
>       test-spawn-owner` are what it touches.

## Edit's and cpp's sources through DevTools's cc, as and ld, DONE (2026-10-16)

Moved from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-16, from
the block "What DevTools asks of Ouroboros next", which keeps the
allocator and the staging hold. Marked done with what was built; the
item's own text follows as it stood when it was open.

> - [x] **DONE 2026-10-16** **Compile `/bin/edit` and `/bin/cpp` with DevTools's `cc` and
>       `as`, as well as linking them with `ld`.** Built as planned:
>       `CCOMP=devtools` beside `CLINK`, clang the default; `cc` (with
>       cpp's library compiled in, picolibc's prebuilt headers its
>       Ouroboros system directory) and `as` built here from `CC_DIR` and
>       `AS_DIR`; objects per compiler and binaries per toolchain
>       (`cpp-ld-cc.bin`). With both settings `/bin/CPP` is 237,792 bytes
>       and `/bin/EDIT` 144,288, and `test-cpp` and `test-edit` pass with
>       each read back off the image and found to be that binary; the
>       other three combinations pass too, and each rig checks its
>       program's objects were made by the compiler asked (clang's version
>       string in each, or in none). The port's objects, `libc.a` and
>       `libnsresolve.a` are still clang's and rustc's. `srcid.py`'s scan
>       took a stamp of eight lines and this one has eleven, so its bound is 32 and
>       `write` refuses a stamp past it (`CHANGELOG.md`).
>
>       *As written while open (2026-10-15):* A setting beside `CLINK`,
>       clang and `ld.lld` staying the default; `cc` and `as` built here from
>       DevTools's sources as `ld` is, never by DevTools's build; each source
>       in two commands (`cc --target=ouroboros -I -D` to `.s`, `as` to
>       `.o`), every object depending on all its program's sources, since
>       `cc` writes no dependency files; outputs named per toolchain and the
>       tools in the image stamp; `test-edit` and `test-cpp` on that image
>       with `/bin/EDIT` and `/bin/CPP` read back and compared. Built that
>       way `/bin/CPP` is about 238 KB and `/bin/EDIT` about 144 KB (the
>       review of #301's measurement); the spawn buffer that blocked it is
>       1 MiB since 2026-10-16 (`roadmap-completed.md`). Note:
>       [`handoffs/closed/2026-10-15-from-devtools-build-with-cc-and-as.md`](handoffs/closed/2026-10-15-from-devtools-build-with-cc-and-as.md).

## The probed macros, each on its own condition, DONE (2026-10-16)

Moved from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-16, from the
block "What DevTools asks of Ouroboros next", where a held item for the
three remaining patches stays. Marked done with what was built; the item's
own text follows as it stood when it was open.

> - [x] **DONE 2026-10-16** **The eleven probed macros, each on its own condition.**
>       Built as planned: `0002` became three patches, one per condition,
>       the seven others defined, `<complex.h>` still removed. `cc` refuses
>       the same 26 of 136 headers either way, assembles all 19 of Edit's
>       and cpp's sources identically, and the 32 C binaries here are the
>       same bytes. DevTools's notice was sent before the header pin moved.
>
>       *As written while open (2026-10-16):*
>       DevTools's finding of 2026-10-16: `libc/picolibc-patches/0002`
>       undefines all eleven `_HAVE_` macros the fixed probes define, and its
>       README brings them back together when DevTools's `cc` takes `long
>       double`. Three that hurt `cc` have nothing to do with `long double`
>       (`_HAVE_ALLOC_SIZE` refuses `stdlib.h` and `malloc.h`; the two
>       inline macros together, `ctype.h` and `fenv.h`), and seven cost it
>       nothing. Split the patch by condition (long double; `alloc_size`;
>       the inline pair), each going on DevTools's `notice`, define the
>       seven, keep `<complex.h>` removed, and send DevTools a notice
>       before `check-picolibc`'s header pin moves. Its own PR. Note:
>       [`handoffs/closed/2026-10-16-from-devtools-probed-macros.md`](handoffs/closed/2026-10-16-from-devtools-probed-macros.md).

## A directory listing longer than one reply, DONE (2026-10-16)

Moved from [`ROADMAP.md`](ROADMAP.md)'s open gaps on 2026-10-16. Built: `NP_READDIR` takes a start index in `a2` and answers a page, whole entries in walk order until the next would not fit, an empty page at the end (`ninep-abi`'s doc is the rule, `readdir_next` the next start). fsd, netd's export and its `/net` listings, the host 9P server, `ulib`'s `fs_list_dir` (`ls`, `tree`, `useradd`) and the shell's glob and tab completion all page; before a second page the pager asks for an index past any directory's end (`READDIR_PAST_END`), which a paging server answers with an empty page and a server from before paging with page one, and the listing from such a server is page one, as it was. A first version compared a later page with page one, and the second review found it could not end on an old server whose directory changed between pages. `ReaddirFill` fills a page for fsd and netd, `readdir_pages` reads them for `ulib` and the shell. `make test-include` requires every `/include` listing whole and a glob past the first page; `np9p_server.py --self-test` pages `/` through a 10-byte window. The gap as it was recorded:

- **A directory listing is cut at one reply, with no sign of it.**
  `NP_READDIR` has no offset: fsd writes `name\n` per entry into the reply
  window, skips any name that no longer fits and goes on walking, so a
  shorter name further on can still get in; `ls` asks for 512 bytes. So `ls
  /include` shows about 60 of its 72 names and `ls /include/clang` 30 of 31,
  and what is left out can be anywhere in the walk: the listing has holes,
  it is not a prefix, which a paged design must not assume. Tab completion,
  globs and `tree` read the same way. A paged verb (an offset in the request,
  "more" in the reply) is a wire change: fsd, `netd`'s export, both host
  peers and `ulib`. cpp is not affected: it opens headers by path. Found
  2026-10-06 staging the C headers (step 6 of the C-hosting plan).
  `/bin` is close too: since `/bin/CMALLOC` its 80 names take 499 bytes as
  `name\n` (the review of #301 measured 506 of the reply on FAT32), so a
  program or two more staged there drops a name from `ls /bin` and tab
  completion.

## Patch 0003 removed: `picolibc.h` defines `_HAVE_ALLOC_SIZE`, DONE (2026-10-17)

Moved from [`ROADMAP.md`](ROADMAP.md)'s libc section on 2026-10-17, beside
the held item for patches 0002 and 0004, which stays. Marked done with what
was built; the item's own text follows as it stood when it was open.

> - [x] **DONE 2026-10-17** **Remove patch 0003: `cc` reads `__alloc_size__`.**
>       Built as planned: the patch deleted, the tree regenerated, `libc.a`
>       the same bytes and `picolibc.h` changed in that one line, so `malloc`
>       and the rest are declared with `__alloc_size__`. No program changed:
>       the 12 picolibc programs and the port's objects built by clang, and
>       Edit's and cpp's objects and binaries under all four `CCOMP`/`CLINK`
>       combinations, are the same bytes. The rigs that read the staged
>       headers pass (`test-include`, `test-cpp` with clang and with
>       DevTools's tools, `test-edit` with DevTools's tools). The README's
>       0004 entry says four headers. DevTools's notice was sent before the
>       header pin moved.
>
>       *As written while open (2026-10-17):*
>       DevTools's notice of 2026-10-16 (DevTools `c06cc3b`), checked: its
>       `cc` refuses the same 26 of the 136 headers with
>       `_HAVE_ALLOC_SIZE` defined as without, where the `cc` before
>       `c06cc3b` also refuses `stdlib.h` and `malloc.h`. Delete
>       `0003-undefine-alloc-size.patch`, regenerate the prebuilt headers,
>       move `check-picolibc`'s header pin, run the C rigs for every
>       program whose objects change (clang now sees `alloc_size` on
>       `malloc` and the rest), and send DevTools a notice before the pin
>       moves. In the same change, correct the README's 0004 entry: the
>       inline pair makes `cc` refuse four headers, `ctype.h`, `fenv.h`,
>       `math.h` and `fastmath.h`, not two. Then the note's reply names the
>       commit and it moves to `closed/`. Note (the link updated to
>       `closed/`, where the note now is):
>       [`handoffs/closed/2026-10-16-from-devtools-alloc-size-read.md`](handoffs/closed/2026-10-16-from-devtools-alloc-size-read.md).

## The stale-cursor probe and a drop at a link only, DONE (2026-10-18)

Deleted from [`ROADMAP.md`](ROADMAP.md)'s filesystem follow-ups by #318 and
#319 on 2026-10-18, rather than moved, and restored here by that day's
closeout. Built: `/bin/CURSORPROBE` and `make test-stale-cursor` (#318), the
stale sequences on the exFAT root, the ESP and an exFAT of 512-byte clusters,
each confirmed built by its witnesses' chains read off the disk; then (#319)
`write_fat_entry` dropping the cursors only when the entry it replaces was a
link (`ends_walk`, next_cluster's own predicate), a copy within the exFAT root
867 FAT reads to 323 and within the ESP 5,048 to 3,333, and `ensure_chained`
ending a size-0 NoFatChain entry's cluster, planted by the rig. That last case
is the parse's since 2026-10-19 (an entry of size 0 holds no cluster). The
items as they were recorded:

- **No rig sees a cursor go stale, and a stale write cursor corrupts
  another file.** FAT32 and exFAT each keep a read cursor and a write
  cursor, positions in a file's cluster chain, and drop both in
  `write_fat_entry`, every chain change passing through there. Nothing
  checks that the drops are there. A stale read cursor reads wrong bytes;
  a stale write cursor writes a file's bytes into a cluster that is free or
  another file's (the review of #316: `cp` a file, `rm` it, a whole-file
  write of a new file reusing its first cluster on a different chain, then
  an append past the old position). `make test-write-walk` passes with the
  drop removed, since each write sets its cursor again at its end, and a
  stale read cursor shows only inside one program, since every spawn
  replaces it. The check is a probe program like `CFIDHOLD` that does each
  sequence in one run and reads the bytes back. NEXT, before the finer
  invalidation below. Found while giving exFAT its cursor (2026-10-17). A
  FAT cache not kept in step by `write_fat_entry` is seen: `/CHAIN` does
  not run (`make test-spawn-reads`).
- **Every FAT write drops every cursor, a tail extension too.** A cluster
  added at a chain's end makes no cursor stale, but `write_fat_entry`
  drops both cursors for it, so a `cp` within one filesystem drops the
  source's read cursor each time the destination grows a cluster, and the
  source's next read walks from its first cluster (through the FAT cache,
  so the cost is the sectors its chain crosses). `make test-write-walk`
  copies between two filesystems and does not see it. Dropping only when an
  entry that was a link is rewritten, or a cluster freed, would keep both
  cursors across an extension; it changes the rule the cursors' safety
  rests on, so it waits for the stale-cursor probe above. From the review
  of #316.
- **exFAT does not chain an empty contiguous file that owns a cluster.**
  `ensure_chained` does nothing for a `NoFatChain` entry of size 0, and a
  tool may leave one with a first cluster; `write_at` then follows that
  cluster's FAT entry, whose value is undefined for a contiguous file.
  Older than the write cursor, which now also records the walk. Setting
  the entry to end of chain when converting would close it. From the
  review of #316.

## exFAT directories past their first cluster, DONE (2026-10-19)

Added to [`ROADMAP.md`](ROADMAP.md) by #319's max review on 2026-10-18 and
deleted from it by #320, merged on 2026-10-19, restored here by the closeout.
Built: `make test-grow-dir` (`/bin/DIRPROBE`), which reproduced the item and
a worse defect beside it, a free-slot scan unbounded by the size writing into
the clusters after a NoFatChain directory; one extent rule, `dir_extent`, for
every reader and writer of a directory; growth that records the size. A
directory an older fsd grew is refused a create until a fsck repairs it, as
Linux refuses it, Hans's choice after three ways of adopting its hidden
clusters each cost more than they saved (the CHANGELOG entry of 2026-10-18 has
them). The item as it was recorded:

- **exFAT's `grow_dir` does not raise a directory's DataLength.** It links a
  new cluster to a full directory's chain, but `walk_dir` stops at a
  subdirectory's DataLength, so entries written into the new cluster would
  not be listed or found (the root has none, so it is not affected). Read in
  the code, not reproduced; a subdirectory with more entry sets than its
  first cluster holds is the test. Found by the max review of the finer
  cursor rule (2026-10-18), outside its diff.

## The fsd hardening of 2026-10-19, DONE (2026-10-19)

Six items from the roadmap's open follow-ups, all found outside their diffs
by the max reviews of 2026-10-18 (two by the finer cursor rule's, four by the
exFAT grow_dir fix's), closed in order by #322 to #327 on 2026-10-19. Each pull request struck its item through in place with a *Done*
note; the closeout moved them here. Every defect was reproduced by its rig's
control before it was fixed: `make test-mv-into` (both names gone, `mv`
exiting 0), `make test-fat-link` (a witness partition written past the ESP),
`make test-mount-gate` (an ordinary task's swap under the mounted ESP), `make
test-long-set` (fsck_exfat offering to delete a set), and `make test-dir-scan`
measuring 19,026 reads where the item had estimated 15,000. The items as they
stood, done notes included:

- ~~**A case-only `mv` of a directory moves it into itself, on FAT32 and
  exFAT.**~~ *Done 2026-10-19:* fsd's guard compares in the filesystem's case
  rule (`Filesystem::names_match`, which the lookups call) and on resolved
  paths (`ninep_abi::is_within`), so the move is refused and `/bin/mv` says
  `cannot move /Docs to a subdirectory of itself, /docs/Docs`; reproduced first by `make test-mv-into`'s control (both names gone,
  `mv` exiting 0), which checks it on all three formats. The record as found:
  `mkdir /Docs; mv /Docs /docs`: `/bin/mv` stats `/docs`, finds
  `Docs`, and sends `NP_MV("/Docs", "/docs/Docs")`. fsd's `is_within`
  (`programs/servers/fsd/src/main.rs`) compares bytes, so it lets the pair
  through, while the filesystem resolves `/docs` to `Docs` itself. The new
  set is written inside `Docs`, the old one deleted, and the subtree becomes
  a cycle nothing reaches, its clusters still allocated. The entry above
  (`mv -f /Lowdir /lowdir` answering "exists") holds only for the raw pair,
  which `/bin/mv` never sends. Fold case in `is_within` on a
  case-insensitive tree, or refuse a destination that resolves to the source
  or under it. Read in the code, not reproduced. Found by the max review of
  the exFAT grow_dir fix (2026-10-18), outside its diff.
- ~~**FAT32's `next_cluster` follows any link below end of chain, unbounded.**~~
  *Done 2026-10-19:* `cluster_to_lba`, `fat_entry` and `write_fat_entry`
  refuse a cluster outside `2..cluster_end`, so a damaged first cluster is
  refused as well as a link, and a link outside it ends the chain (exFAT's
  `next_cluster` checks the link too since #320). Reproduced first by `make
  test-fat-link`'s control on a disk with a witness partition after the ESP:
  appends wrote past the volume into it, `rm` zeroed FAT entries there in both
  copies and FAT entry 1, and reads returned its bytes as the file's. The
  record as found:
  exFAT's directory walk refuses a link outside the heap (since 2026-10-18;
  its `next_cluster` checks only the cluster it is given, so a file's walk
  may still use one bad link before it ends); FAT32's follows any value
  under `0x0FFFFFF8`, the bad-cluster mark `0x0FFFFFF7` and links past
  `cluster_end` among them. On a damaged FAT, `rm`'s `free_chain` then reads
  and zeroes an entry far past the FAT (for `0x0FFFFFF7`, a sector about
  1 GiB on), in every FAT copy: a data sector on a large stick. Bounding the
  link to `2..cluster_end` in `next_cluster` closes it, on both.
  Older than the cursors; read in the code, not reproduced. From the max
  review of the finer cursor rule (2026-10-18).
- ~~**`MOUNT` with `replace` set has no caller check.**~~ *Done 2026-10-19:*
  the kernel answers `MOUNT` to the `CAP_BLOCK` holder alone (fsd), as the
  `BLOCK_*` calls, and fsd's `FSOP_MOUNT` makes the rescan itself when its
  mount found nothing and no disk filesystem is mounted; the shell's `mount
  -a` is one request. Reproduced first by `make test-mount-gate`'s control: an
  ordinary task swapped a USB stick in under the mounted ESP, `ls /` then read
  the stick, and `erase disk` erased the stick. The record as found: The kernel's `MOUNT`
  arm (`kernel/src/syscall.rs`) swaps the block device for a USB stick when
  arg0 is nonzero, trusting that "the caller has already confirmed with the
  server that nothing is mounted"; nothing checks who the caller is, so any
  task can swap the disk under a mounted fsd and its cached geometry. Read
  in the code, not exercised. Found by the max review of the finer cursor
  rule (2026-10-18), outside its diff.
- ~~**exFAT's `patch_stream_ext` checksums at most 19 entries of a set.**~~
  *Done 2026-10-19:* the sum runs over every entry of the set, a sector at a
  time, and File and Stream go out in one sector write when they share a
  sector (two when the set starts in a sector's last slot, which only a
  journal would make safe), and `walk_dir` takes a set only in the spec's
  shape (contiguous, its Stream first), so the patch can no longer write
  Stream fields into another slot. Reproduced first by `make test-long-set`'s
  control: a planted 20-entry set appended to on the guest, after which
  fsck_exfat said "Incorrect checksum for directory entry set. Delete?", and
  sets with a deleted slot or a primary inside had their slots written. The
  record as found: It
  reads `min(set_len, MAX_SET_ENTRIES)` entries, so a set of more (a name of
  241 to 255 characters with a vendor secondary, which the spec allows and
  cameras write) gets a SetChecksum over part of it, and fsck.exfat may
  delete the set on repair. Since 2026-10-18 it also patches directories'
  sets. Checksum all `set_len` entries a step at a time. The same function
  writes the File and Stream entries as two sector writes even when they
  share a sector, so a crash between them leaves a set whose checksum does
  not match. Read in the code. Found by the same review.
- ~~**exFAT's free-slot scan reads a sector for every slot.**~~ *Done
  2026-10-19:* a `SlotCursor` steps forward through every walk over a
  directory's slots (`slot_at`, the scan, `write_set_at`, `delete_set`,
  `patch_stream_ext`), the scan holds the sector it read, and a set's write
  and delete go out once a sector. Measured by QEMU's reads: 100 files in one
  directory read 4,686 more sectors than one file, from 19,026, and the
  directory's own sectors 4.3 passes a create, from 19.0, and written 1.36
  times a file, from 3.24 (`make test-dir-scan`). The record as found: `find_free_run`
  reads the whole sector for each 32-byte slot it tests and calls
  `slot_addr`, which walks the chain from the first cluster each time: about
  15,000 reads to make 100 files in one directory, where keeping the last
  sector and cluster would need about 1,000. A cost only. Found by the same
  review. `patch_stream_ext` pays the same per entry: since 2026-10-19 it sums
  every entry of a set, so a set of 256 entries costs 256 chain walks on every
  write that patches it (a set of fsd's own, three entries, costs what it did).
  Resolving the primary's place once and stepping it forward would serve both.
- ~~**exFAT says which set a name means in three places.**~~ *Done
  2026-10-19:* `entry_in` is the one place a name in a directory picks a set,
  returning the entry and its `SetAt`, which `delete_set` and
  `patch_stream_ext` take; `find_at`, `parent_for_create`, `write_file`,
  `write_at`, `rm` and `mv` all go through it. Its rule is exFAT's own
  `names_match`, built on the `upcase` its NameHash uses (it was FAT32's), so
  the up-case table would be a change to `upcase` alone. No change in
  behaviour: the exFAT rigs pass with the same exact counts. The record as
  found: `find_at`,
  `find_in_parent` and `parent_for_create` each carry the name-match rule,
  and `write_at`, `rm`, `rmdir` and `mv` assemble a set's location by hand
  rather than as a `SetAt`. A change to matching (the up-case table, which
  ASCII folding approximates) made in one copy would make two paths resolve
  different sets. Found by the same review.

## Bounding every volume and every ext2 block, DONE (2026-10-20)

Three items closed in order by #329, #330 and #331 on 2026-10-20: a read error
in a partition's probe read as "no filesystem", a volume trusted to be as long
as its own boot sector said, and ext2 taking any block number it read to the
disk. The first was the standup's NEXT item; the second was found by the
review of #329 and widened by its own reviews to every arm's layout; the third
was found while bounding the volume. Each pull request struck its item through
in place with a *Done* note; the closeout moved them here. Every defect was
reproduced by its rig's control before it was fixed: `make test-probe-ioerr`
(the stick installed at `/` past a disk that would not read, the partition
overwritten by `format`), `make test-volume-bound` (a volume reaching into the
next partition mounted), and `make test-ext2-blocks` (a witness written past
the volume by an append, an indirect pointer and a bitmap). The items as they
stood, done notes included:

- ~~**A read error inside a partition's probe reads as "no filesystem".**~~ *Done
  2026-10-20:* the probe answers the read's I/O error, and
  `vfs::Filesystem::first_mounting`, the one rule `mount` and `format` pick a
  partition by, passes over a partition whose read failed but answers the
  error when nothing mounts: `mount -a` no longer swaps the disk for a stick,
  and `format` no longer lays a filesystem over a partition it could not read
  (it did, then failed), nor over a later candidate that did read (the
  review of #329: with the boot partition unknown, the ESP after a failing
  exFAT). Every arm is tried before a read's error is answered, since
  ext2's superblock is not where FAT32 and exFAT read; `mount N` answers
  the I/O error too, and the boot line says when a partition before the one
  that mounted would not read. `make test-probe-ioerr`, through QEMU's blkdebug,
  a persistent read error QEMU does give, which the MOUNT gate's CHANGELOG
  entry took to be unreachable. The record as found: `vfs::Filesystem::probe` returns `None` for any failure of FAT32's, exFAT's
  and ext2's `mount_at`, an I/O error among them, so `mount` cannot tell a
  disk that failed a read from one with nothing on it, except when the
  partition table itself would not read (`FS_ERR_IO` since 2026-10-19). Since
  then `mount -a`'s USB rescan, which fsd makes on "no filesystem", is skipped
  on that one error; a read error inside a probe still lets a failing boot
  disk be swapped for an attached stick. Probing to a three-way answer (this
  format, not this format, the disk failed) would close it. Read in the code;
  from the review of the MOUNT gate (2026-10-19).
- ~~**FAT32's `cluster_end` is the BPB's word, not the partition's.**~~ *Done
  2026-10-20:* each `mount_at` is given the most its volume may span
  (`vfs::volume_bound`: the table's length, or none when it gives 0, cut to
  the next partition, the disk and sector 2^32) and refuses, as "not this
  filesystem", a volume claiming more, or one whose layout does not fit what
  it claims (exFAT's heap, FAT and root, FAT32's root, FATs and reserved
  sectors, ext2's block size, first block, inodes, groups and descriptor
  table); exFAT's bitmap sectors are bounded where they are made. FAT32's metadata sum is made in u64, where two
  BPB fields multiplied wrapped under the check. The stale exFAT boot sector
  below now reads as no filesystem, so `format` takes the disk, also when
  the table claims past the disk; `format` sizes its volume by the same
  bound. `make test-volume-bound`. The record as found: Since
  2026-10-19 every cluster FAT32 takes to the disk is checked against
  `cluster_end`, so that bound is the one guard left, and it comes from the
  BPB's total sectors alone. A BPB claiming more sectors than its partition
  has puts clusters of the next partition inside it, and a link to one is
  followed into that partition, the same harm `make test-fat-link` checks
  for a link past `cluster_end`. fsd's `mount_at` is given the partition's
  start but not its length; passing the length and taking the smaller would
  close it, for exFAT's cluster count too. Read in the code, not reproduced.
  From the review of the FAT32 bound (2026-10-19). **Since 2026-10-20 it also
  decides a probe's answer:** a read error in a probe is an I/O error now,
  not "no filesystem", and the exFAT probe reads the root directory at the
  cluster its boot sector names, unbounded. A stale exFAT boot sector whose
  root lies past the end of the device (a larger image written to a smaller
  stick, then `erase disk`, which zeroes only the first 2,048 sectors, and
  `partition`, which starts there) makes that read fail, so `format` on the
  disk refuses with an I/O error where it went ahead, and `mount -a` does
  not swap a stick in. Bounding the boot sector's geometry by the
  partition's length, and answering "not this filesystem" for one that
  passes it, would close both. Read in the code, from the review of #329.
- ~~**ext2 takes a block number from an inode unbounded.**~~ *Done
  2026-10-20:* the mounted arm reaches the disk only through `Volume`, which
  refuses a sector past `s_blocks_count` blocks as an I/O error; an inode
  number past `s_inodes_count` is refused the same way, the allocators stop
  at the last group's last block and inode, and `free_block` frees nothing
  past the volume. `make test-ext2-blocks`. A block number inside the volume
  but in its metadata (an inode pointing at the inode table) is not checked;
  that is damage inside the volume, e2fsck's territory. (Checked since
  2026-10-21 at mount, free and allocation, though not on reads and writes:
  the CHANGELOG's "ext2 frees and allocates none of its own metadata".) The record as
  found: `block_lba`
  computes a sector from any block number, and nothing checks it against
  `s_blocks_count`, so a damaged inode's pointer (direct, indirect, or a
  block group descriptor's table) reads or writes past the volume, into the
  next partition or past the disk. Since 2026-10-20 the volume itself is
  bounded by its partition at mount, so `s_blocks_count` is a bound worth
  having; checking every block number where it meets the disk (`block_lba`,
  made fallible, its callers few), as FAT32's `cluster_to_lba` does since
  2026-10-19, would close it. Read in the code while bounding the volume
  (2026-10-20). **The allocator too:** `alloc_block` takes any clear bit of a
  group's bitmap up to `blocks_per_group`, so a last group shorter than the
  others, whose bitmap's padding bits are clear (damage, or a block count
  shrunk), hands out a block past `s_blocks_count` and past the partition.
  A rig for it needs an ext2 whose earlier groups are full; the bound in
  `block_lba`, once it is made, would refuse such a block as an I/O error,
  and the allocator should skip such bits as not free. Nothing refuses it
  today. From the third review of #330.

## ext2's writes and metadata, FAT32's mirror, exFAT's sets and names, DONE (2026-10-21)

Five items closed on 2026-10-21 by #334, #335, #337, #338 and #339: FAT32
read every FAT copy for every FAT write, ext2 took a block number inside the
volume that named its own metadata, ext2 leaked a block to a write that
could not finish, an exFAT rename dropped everything in a set but the name,
and exFAT names outside ASCII were one name. The first was Hans's decision
from the standup (mirroring, as Linux and FreeBSD do); the rest were the
standup's items in order, the case-only directory rename held as decided.
Each pull request struck its item through in place with a *Done* note; the
closeout moved them here. Each rig's control failed before the fix was
trusted: `make test-write-walk` (the second copy's planted marks), `make
test-ext2-blocks` and `make test-volume-bound`'s SHAPES-H (metadata freed,
allocated or refused), `make test-ext2-blocks`'s C with one block free (the
leak), `make test-long-set`'s RENAME and STRAY, and `make
test-exfat-names`. The items as they stood, done notes included:

- ~~**ext2 leaks a block on a write past the double-indirect range.**~~
  *Done 2026-10-21, both paths:* the range is checked first, every block
  the path lacks is taken before any is linked, and a failure gives back
  what it took; `write_at` keeps the blocks a short write filled, and
  `write_file` gives back its blocks and inode; `make test-ext2-blocks`'s
  C, one block free, covers the second path and the short write (the
  first has no rig, which needs over 64 MiB).
  `ensure_block` allocates the data block before it checks the logical
  block's range, so a write past 12 + k + k^2 blocks (k pointers a block:
  about 64 MiB of file on 1 KiB blocks) takes a block, then answers disk
  full without recording it: one block lost each attempt, a bitmap bit set
  that no inode names. Checking the range first closes it. A rig needs a
  1 KiB-block volume over 65 MiB and a `cp` of a file past 64.3 MiB onto it,
  minutes under TCG, which is why it waits. Older than #331; from its review.
  **A second path, the same order:** `ensure_block` allocates the data block
  before the indirect or double-indirect pointer block it needs, so with one
  block free an append crossing from logical block 11 to 12 takes the last
  block, fails to take the pointer block, and loses the first. Allocating
  the pointer blocks first, and giving back what a later step could not
  use, closes both; a rig for this one needs only a volume with one block
  free. From the second review of #331.
- ~~**ext2 trusts a block number inside the volume.**~~ *Done 2026-10-21:*
  mount refuses a group whose block bitmap, inode bitmap or whole inode
  table lies outside the group (Linux's `ext2_check_descriptors`), and, past
  Linux, one lying below `meta_end` (the superblock, the descriptor table and
  `resize_inode`'s reserved blocks after it, where Linux's range let a table
  of 1 sit on the superblock of a 1 KiB volume) or overlapping another,
  refused as an I/O error so `format` does not take it for empty; no
  block of that zone or of a group's bitmaps and table is freed (Linux's
  `ext2_free_blocks`) or allocated (an allocation over one leaves its bit
  set, the counts untouched, and goes on, as `ext2_new_blocks` retries), and the
  free path reads no pointer block there. `make test-volume-bound`'s
  SHAPES-H and six new cases of `make test-ext2-blocks`. The item's claim
  that Linux checks every pointer with `ext2_data_block_valid` was wrong:
  read in Linux's source on 2026-10-21, that function checks only the range
  and the superblock, and is called from `ext2_free_blocks` and for the
  attribute block in `ext2_iget`, not from the mapping path.
- ~~**`mv` on exFAT drops a set's vendor entries.**~~ *Done 2026-10-21:*
  a rename builds its set from the old one (`renamed_set`), the File entry
  and every secondary past the name kept, only the Stream and name entries
  new (`make test-long-set`'s RENAME). The File entry's attributes and times
  were lost the same way and are kept too, and so is the Stream's
  ValidDataLength (the high review). `rm` still frees no vendor
  allocation's clusters, nor does a replacing rename for the set it
  replaces: an item of its own, below (freed since 2026-10-23, with
  `rmdir`'s). A rename deletes the set
  and builds a new one of File, Stream and name, so vendor extension (0xE0)
  and vendor allocation (0xE1) entries a camera wrote are lost, and a vendor
  allocation's clusters leaked. Since 2026-10-19 a write keeps them (`make
  test-long-set`); a rename should copy the secondaries past the name into
  the new set. Read in the code; from the review of the set checksum.
- ~~**exFAT names outside ASCII collide.**~~ *Done 2026-10-21:* a
  `DirEntry` keeps its name as the set's UTF-16 units, `entry_in` compares
  them (`units_match`, up-cased by `upcase`) against the name asked for,
  encoded to UTF-16, and a listing renders them UTF-8 (`utf8_name`), which a
  lookup takes back unchanged. Until then `walk_dir` rendered each name to
  ASCII with `?` for anything else, so `café` and `cafè` were both `caf?` and
  the first set answered for both. A name a listing cannot show exactly (its
  UTF-8 past 255 bytes, or an unpaired surrogate in it) is still listed that
  way and reached by it, a lookup's `?` standing for each unit outside ASCII,
  so two such names differing only there still answer to one spelling, the
  first: Linux lists them whole, which a 512-byte page cannot. `make
  test-exfat-names`.
- ~~**FAT32 reads the second FAT copy for every FAT write.**~~ *Done
  2026-10-21:* `write_fat_entry` patches copy 0's sector and writes it to
  every copy, reading no other, as Linux's and FreeBSD's drivers mirror the
  FAT. Every read in fsd takes copy 0, so copy 0 is the truth; a sector where
  a backup copy had come to differ becomes copy 0's whole. Hans's decision,
  2026-10-21. The 640 KiB `cp` onto the ESP reads 134 FAT sectors, from
  2,690, and the copy within the ESP 774, from 3,333. `make test-write-walk`
  plants the bad-cluster mark at every free entry of the ESP's second copy
  and requires each FAT sector the copy wrote to be copy 0's in both; it
  fails with each copy's own sector patched.

## `ls`'s long names, sector 0 held, exFAT's ValidDataLength, DONE (2026-10-22)

Four items closed on 2026-10-22: `/bin/ls`'s line buffers by #341; a
virtio disk whose sector 0 will not read, held as D6 holds an unreadable
table, by #343 (Hans's choice of three); exFAT's freed-cluster link, closed
by Hans as an accepted cost, recorded in #343; and exFAT's ValidDataLength
by #344. Each branch struck its item through in place with a *Done* or
*Closed* note; the closeout moved them here. Each rig's control failed
before the fix was trusted: `make test-exfat-names` with main's `ls`,
`make test-probe-ioerr`'s SECTOR0 and GPT0 with the disk dropped and with
the kernel answering sector 0 itself, and `make test-valid-length` with the
read, the gap, the Stream's two lengths and the gap bound each as on main.
The items as they stood, done notes included:

- ~~**`/bin/ls` cuts a name past 82 bytes and runs it into the next.**~~
  *Done 2026-10-22:* both line buffers hold a name of 255 bytes (`NAME_MAX`,
  the longest a listing gives) whole, each line one write; the long
  layout's 200 bytes cut one too.
  `make test-exfat-names` requires `ls /` to list the 100-`?` name whole,
  and fails with main's `ls`.
- ~~**fsd reads an exFAT file to its DataLength, not its ValidDataLength.**~~
  *Done 2026-10-22:* reads return zeros past ValidDataLength, a write fills
  its gap from it and sets it to the write's end, and the Stream's two
  lengths are written apart (every write had raised ValidDataLength to
  DataLength, making the stale bytes the file's for every driver). `make
  test-valid-length` checks a copy, a write inside the preallocation, an
  append and a write inside the valid bytes, and fails with each as on main.
  A write more than 1 MiB past ValidDataLength is refused, inside a
  preallocation too, the bound a write past the size has.
- ~~**The kernel drops a virtio disk whose sector 0 will not read, and
  installs whatever USB stick is attached.**~~ `init_storage` reads sector 0
  twice and, when both fail, returns no device rather than holding it as
  not the boot disk, so `install_boot_disk` has nothing held and installs
  the stick, whatever it is: the swap #324 refuses in fsd's `mount -a`, made
  at boot a layer below, with the failing disk out of reach until a reboot.
  A disk unreadable at sector 1 is held (D6, "taken as not the boot disk"),
  and so goes in as the fallback when the stick is not the boot disk. Seen
  2026-10-22 when `test-probe-ioerr`'s first TABLE case failed sector 0 (the
  stick came up at `/`); TABLE fails the GPT header instead. Holding the
  disk, as D6 holds one whose table will not read, would end it, but the
  rule for an unreadable disk is D6's, so it is a question for Hans.
  *Done 2026-10-22, Hans's choice of three (hold it, leave it, or install it
  outright, which would reopen D6): the disk is held as one whose table will
  not read is: with the boot partition known, held and installed only if no
  other disk is the boot disk; unknown, installed first. The answer is
  `is_boot_disk_retrying`'s, asked as of any disk: the first version wrote
  its own, which held the disk with the boot partition unknown too, and a
  GPT boot disk whose protective MBR alone failed (two high reviews).
  GPT0 boots espgpt.img with such a copy: it must go in first.
  `make test-probe-ioerr`'s SECTOR0 fails sector 0 with a stick beside it
  that is not the boot disk: the disk goes in as the fallback, the stick
  stays out and fsd answers its I/O error; it fails with the disk dropped
  (the stick at `/`). The unknown case has no rig: QEMU's firmware always
  names the partition. A stick hot-attached later stays out, as beside a
  disk whose table will not read: `mount -a` keeps a disk answering an I/O
  error (#324), and before the change it would have found no disk and taken
  the stick.*
- ~~**On exFAT a freed cluster's FAT entry may still hold a link.**~~ The spec
  leaves it undefined, fsd's own frees write 0, and Linux's driver leaves
  the link. An allocation over such an entry drops both cursors under the
  rule of 2026-10-18, so a copy within a stick last written on Linux costs
  what it did before the rule (867 FAT sectors for the rig's copy, not 323).
  A cost, never a stale cursor. Skipping the drop for an allocation (the
  bitmap says the cluster is free) was declined: on a damaged volume a
  bitmap-free cluster can be on a live chain, the max review's finding 1,
  and the gain is speed on Linux-written sticks only. *Closed 2026-10-22 by
  Hans as an accepted cost, a deliberate hold: correctness on a damaged
  volume over speed on a Linux-written stick. A narrower drop would need a
  cursor to know every cluster of its chain, and a cursor holds only its
  position. Not to be proposed again without that.*

## exFAT's vendor allocations freed, DONE (2026-10-24)

One item closed across 2026-10-23 and 2026-10-24: `rm`, `rmdir` and a
replacing `mv` on exFAT now free the clusters a set's vendor allocation
entries (0xE1) name, and a rename carries them, by #348. The first commit
was small; seven review rounds (max, altitude, resumed max and four high)
then hardened every path that frees or writes clusters on a damaged volume,
and `make test-long-set` grew from five boots to eleven, each of
thirty-nine mutants failing a check. The branch struck its item through in
place with a *Done* note; the closeout moved it here. What the reviews
deferred stays on the roadmap: the chained free a cluster at a time (found
by four of them), the active FAT of a two-FAT volume, the opt-in read-only
gate, one check where a cluster is written (the root's later clusters among
what it would cover), and the undo of a failed `mv`.

- ~~**exFAT's `rm` leaks a vendor allocation's clusters.**~~ A vendor allocation
  entry (0xE1) names clusters of its own (its FirstCluster and DataLength),
  which `rm` and a replacing `mv` (for the set it replaces) never free, so
  they stay set in the bitmap with no set naming them. Freeing them the way
  the Stream's are, bounded by the volume, would end it. Read in the code,
  found with the rename's fix, 2026-10-21.
  *Done 2026-10-23: `delete_set` takes what becomes of a set's clusters as
  a required argument, and a removal (`rm`, `rmdir`, which leaked them too,
  and the set a replacing `mv` deletes) deletes the set and then frees the
  Stream's and every allocating benign secondary's, read back from the
  deleted slots, but for any the surviving set names; a rename carries
  them. Frees refuse a first cluster outside the heap and stop at the
  bitmap, the up-case table and the root's first cluster. A first version
  freed 0xE1 alone, before the delete and unbounded; the max review found
  it. `make test-long-set`'s VALLOC and VCROSS, failing with each of twelve
  mutants of the free. The order itself, delete then free, is graded by no
  boot: it shows only on an error or a crash between them. The altitude
  review the same day moved `write_file`'s replace to the same order
  (repoint, then free), held the bitmap's and up-case table's extents to the
  volume at mount, made the allocator pass over the volume's own clusters,
  left a secondary overlapping the Stream's run, and bounded
  `write_fat_entry` by the heap; three of its findings are items below. The
  resumed max review made a volume with no bitmap read-only before any
  write (a replacing `mv` there had left two sets, and a truncation lost
  its file), kept a longer bitmap and dropped one on the up-case table,
  bounded the mount's scan of the root, freed none of a contiguous run
  past the heap, and tested the surviving set by overlapping runs. The high
  review of 2026-10-24 found the overlap test still took a FAT-chained
  survivor by its first cluster (it walks chains now), `ensure_chained`
  writing a run's links before the heap's edge refused it (refused first
  now), a replacing `mv` that failed at the source's delete leaving two sets
  of one name (the destination's set goes first now, its clusters freed
  after both), the scan of the root bounded only by the heap (it stops at a
  loop and at 256 MiB), a first bitmap entry naming cluster 0 passed over
  for a second, the allocations read back after the delete, and an empty
  Stream filling a place in `Runs`. A volume with no bitmap answers
  read-only to a `touch` of an existing file and a `mkdir` of an existing
  name, a choice the same review raised and kept: it says the true thing
  about the volume. A second high review that day made the
  overlap test walk each chain once, freed a replacing `mv`'s destination
  clusters when its source's delete fails, and made a volume of two FATs
  read-only (VMEET and VTWOFAT); its finding on `bitmap_clear_run`'s cost
  joins the chained-free item below. A third made a whole-file write keep
  an old cluster its set's vendor run still names and `ensure_chained`
  refuse a run over the volume's own clusters (VW and VSYSW, in VMEET's
  boot), and put the opt-in read-only gate on the roadmap. A fourth made
  `write_at` refuse a chained file on those clusters or linked into them
  (VSYSC and VLINK) and a removal refuse slots not shaped as a set before
  it clears any; it kept the write order of a whole-file write (an error
  after the set names the new data is still reported, as `rm`'s and `mv`'s
  are) and, as before, the read-only answers. The root's later
  clusters are not among the volume's own the free refuses: a damaged run
  can reach them, as it can any live file's.*

## The blank virtio disk, DONE (2026-10-23)

One item closed on 2026-10-23: a virtio disk with no MBR signature, dropped
by `init_storage` since Phase 3c, held as blank and ranked below any USB
stick, by #346 (Hans's choice of two). The branch struck its item through in
place with a *Done* note; the closeout moved it here. `make test-blank-disk`'s
four controls each failed before the fix was trusted: the drop restored, a
blank disk holding a stick back, blank by the signature alone (the first
version, which the max review found taking a GPT boot disk for blank), and no
blank test at all. The review's finding 12, a disk that is signed but holds
nothing fsd mounts, stays on the roadmap.

- ~~**A virtio disk whose sector 0 has no MBR signature is dropped.**~~
  `init_storage` returns no device for it, so a blank disk never reaches fsd
  and `format` cannot reach it. Whether it should is a question of its own,
  kept apart from the unreadable disk above (2026-10-22). Read in the code,
  not run.
  *Done 2026-10-23, Hans's choice of two: a blank disk (`parttable::is_blank`:
  no "EFI PART" at LBA 1, and a sector 0 with no signature, no entry fsd
  lists and no protective entry) is held as not the boot disk and ranked
  below any USB stick, the boot disk or not, so it goes in only when no
  stick does (none attached, or its init failed); the other was to hold it
  as any disk not the boot disk, which refuses a stick that is not the boot
  disk and brings the boot up with nothing mounted. A disk that is not blank
  goes to the boot-disk check whatever its signature: the max review found
  the first version, blank by the signature alone, taking a GPT boot disk
  with an unsigned protective MBR for blank. fsd's boot line names
  `partition` and `format` on a disk with no partition. `make
  test-blank-disk`, seven boots, fails with the drop, with a blank disk
  holding a stick back, with blank by the signature alone and with no blank
  test. The boot partition unknown is reached by a superfloppy ESP on NVMe
  (UNKNOWN). Not reached by a boot: a blank disk whose first read fails
  (blkdebug's one failure goes to the firmware's read), and one beside a
  stick whose init fails.*

## The disk-trace rigs on `boot_stalled`, and `aborts()` naming a stall, DONE (2026-10-25)

One item closed on 2026-10-25, by #350. The standup's fix that opened the
branch, `test-write-walk` and `test-spawn-reads` taking a firmware stall for
INCONCLUSIVE, was never a roadmap item; it grew into all four disk-trace rigs
on `disktrace.boot` with one rule for a case of boots, recorded in
`CHANGELOG.md` and the journal. The third max review found the item below
and the branch closed it in place with a *Done* note; the closeout moved it
here. What the reviews deferred stays on the roadmap: the generic half of
`disktrace.py` moved into `drive-qemu.py`, a stub QEMU, rerunning a case by
name, and whether the stall follows the exFAT image or the disk trace.

- ~~**`Guest.aborts()` cannot name a firmware stall.**~~ It
  stops QEMU and then asks `firmware_stalled` about the transcript,
  whose last line is by then QEMU's own `terminating on signal 15 from
  pid ...` (`build/test-call-interrupt.txt`, line 90 of 90, on
  2026-10-25), so the last-line test never matches and the note it
  prints for the rigs not on `boot_stalled` cannot appear. The rigs on
  it classify a transcript read before the stop, and are not affected.
  Either read the transcript before the stop, or have
  `firmware_stalled` pass over QEMU's signal line, with a self-test
  case for it. Found by the max review of #350.
  *Done 2026-10-25 on #350: `firmware_stalled` strips QEMU's signal
  line wherever it lands (after a prompt, in the capture above), with
  self-test cases of each stall read after the stop; taking the strip
  out fails them (the X64 case alone until the fourth max review added
  the USB one). Read before or after the stop, a stall now classifies
  the same.*

## exFAT's cluster check, FAT32's names and live FAT, exFAT's read-only reason and `mv` rollback, DONE (2026-10-26)

Seven items closed on 2026-10-26, by #352 to #358, each struck on its
branch with a *Done* note and moved here by the closeout. What the reviews
deferred stays on the roadmap: two FAT32 short names one `?` spelling
answers, ext2's names that are not UTF-8, the read-only reason on the
console alone, the three rig helpers that walk sets by hand, and a failed
`mv` whose rollback fails too.

- ~~**exFAT bounds a cluster number where it frees, not where it reads it.**~~
  `free_data` refuses a first cluster outside the heap and stops at the
  volume's own clusters, `write_fat_entry` refuses one outside the heap, and
  the allocator passes over the volume's own (all 2026-10-23), and since the
  third high review of 2026-10-24 `ensure_chained` refuses a contiguous run
  over them, so a contiguous Stream on the bitmap is no longer written
  through (VSYSW in `make test-long-set`), and since the fourth that day
  `write_at` refuses a chained file on one or a link to one (VSYSC,
  VLINK); but a directory's set written through a damaged chain
  (`write_set_at`) and a read still reach them, and the root's clusters
  past its first are not among them at all, so a damaged run over them is
  freed and handed out again. `locate_tables` walks the root's chain at
  mount and keeps none of it; recording it there (bounded as the scan is)
  would let `is_system` count it. Each review has added the check to one
  more path: one check where a cluster is turned into a sector to write
  (`cluster_to_lba`'s callers) would close them together. Refusing a first cluster
  outside the heap or among the volume's own where `walk_dir` decodes a set
  (beside its rule that DataLength 0 is no allocation), and ending a walk in
  `next_cluster` and `advance` at a system cluster as they end it at the
  heap's edge, would cover reads, writes and frees at once, and the free's
  own checks would fall away. ext2's item "reads and writes through a
  pointer naming metadata unchecked" is the same rule there, and so is
  "a subdirectory naming the exFAT root's cluster is read as the root". The
  same review, deferred.
  *Done 2026-10-26: every read and write of a cluster's sectors goes
  through `sector_of`, which holds the cluster to what it is read or
  written for (the root's slots, the bitmap, anything else), and
  `cluster_to_lba` is gone; the mount records the root's chain as runs
  (`record_root`, 64 at most, read-only past that, a loop or 256 MiB) and
  the root's growth extends it, so `is_system` counts every root cluster.
  The link checks stay (`file_step`, `ensure_chained`, `write_at`'s first
  cluster): a write from a file's end passes clusters whose sectors it
  never asks for, and links from the last one's FAT entry. VROOT in `make
  test-long-set`, failed by five mutants, and VLATER for the scan's order
  (the high review). Not taken: refusing in
  `walk_dir`'s decode and ending a walk at a system cluster in
  `next_cluster` and `advance`, so the free keeps its own checks. Still
  open: the subdirectory read as the root (`extent_rule`'s test by first
  cluster, its own item below) and ext2's pointer naming metadata.*
- ~~**FAT32's long names outside ASCII collide.**~~ `lfn_chars` renders each
  UTF-16 unit outside ASCII as `?`, as exFAT did until 2026-10-21, so two
  long names differing there are one name to every lookup, and the first
  entry answers for both. The exFAT fix's shape (the units kept, a listing in
  UTF-8) would end it. Read in the code, 2026-10-21.
  *Done 2026-10-26: the walk keeps a long name's UTF-16 units and renders
  them through `utf16::utf8_name`, exFAT's rendering moved to a module both
  arms share, and a lookup compares that rendering ignoring ASCII case,
  which answers as exFAT's comparison of units does for a name shown
  exactly (one shown with `?`s, below, answers to that spelling alone). The write side was
  broken too: `put_lfn_chars` wrote a name's UTF-8 bytes a unit each, so a
  name fsd made outside ASCII was found by no lookup of it; it writes the
  name's UTF-16 units now. `make test-fat32-names`, one boot, fails with
  main's fat32.rs, with the read side alone reverted and with the write
  side alone. Not done, as on exFAT: FAT32 folds case by ASCII alone, so
  `CAFÉ` does not find `café` (Windows and Linux fold it). The high review
  the same day added the refusal of U+FFFF in a name fsd makes and a run
  of LFN entries started afresh at its last-flagged one, both graded by
  the rig.*
- ~~**FAT32 does not honour `BPB_ExtFlags`.**~~ Bytes 40 to 41 of a FAT32 boot
  sector say whether the FATs are mirrored: with bit 7 clear (what fsd's own
  `format` writes, and what every image here has) every copy is kept in
  step; with it set, mirroring is off and only the copy numbered in bits 0
  to 3 is live. Every read in fsd takes copy 0 and every write puts copy
  0's sector in all copies, so on a volume made elsewhere with mirroring
  off and another copy live, fsd would read a stale FAT and overwrite the
  live one's sectors with it, 128 entries a write. Since 2026-10-21
  `mount_at` refuses such a volume with a line saying so (the high review
  of the FAT mirror, Hans's choice; `make test-volume-bound`'s SHAPES-D,
  ExtFlags 0x0081); with mirroring off and copy 0 live it mounts, writing
  the other copies too, which nothing reads. Honouring it would read the
  live copy's number at mount (refusing one at or past `BPB_NumFATs`) and,
  with bit 7 set, read and write that copy alone, so such a volume mounts.
  Found with the FAT mirror decision, 2026-10-21.
  *Done 2026-10-26: `mount_at` reads the live copy from ExtFlags (copy 0
  when mirrored) and refuses one at or past `BPB_NumFATs`; every FAT read
  takes the live copy (`fat_place`), and a write goes to it and, when
  mirrored, to the others. `make test-fat-extflags`, one boot of a FAT32
  with FAT 1 live and a file cut short in FAT 0 alone, fails with the flags
  ignored, with copy 0 read and with every copy written; `make
  test-volume-bound`'s SHAPES-D refuses a live copy the volume does not
  have (0x0082) where it refused 0x0081. The flag cannot be tried on the
  ESP the firmware boots: OVMF then finds no boot loader there.*
- ~~**exFAT says nothing when it mounts a volume read-only.**~~ No bitmap, a
  damaged one, two FATs, and since 2026-10-26 a root whose chain the record
  cannot hold (more than 64 runs, a loop, past 256 MiB) each leave the
  volume read-only with no line saying why, so a healthy stick whose root
  grew in more than 64 interleaved steps refuses every write unexplained.
  A reason kept in `Fs` and printed by fsd's mount line would say it.
  Found by the high review of 2026-10-26. *Done 2026-10-26*
  (`fix/exfat-read-only-reason`): `mount_at` keeps the first reason and
  fsd prints `fsd: mounted read-only: ` and it on the boot mount line and
  on `mount N`; `make test-long-set` checks it in every read-only boot, and
  VRUNS plants a root of 65 runs. A looped root is still graded by no
  boot.
- ~~**A FAT32 short name with bytes past ASCII is listed as nothing.**~~ A
  short-only entry holding OEM code-page bytes (0x80 and up, as DOS and
  Windows write `CAFÉ.TXT` without a long name), or 0x05 standing for a
  first byte 0xE5, is not UTF-8, so `DirEntry::name` answers an empty name
  no lookup reaches. Rendering each such byte as `?`, as `utf8_name` renders
  a unit outside ASCII, would list it and reach it by that spelling. Found
  by the high review of 2026-10-26. *Done 2026-10-26*
  (`fix/fat32-oem-short-names`): `DirEntry::parse` renders each such byte
  as `?` (`short_byte`); `make test-fat32-names` plants both shapes. Since
  its review a control byte and `/` are `?` too, by one rule in
  `utf16::shown_char` that `utf8_name`'s fallback shares.
- ~~**A failed exFAT `mv` leaves two sets over one file's clusters.**~~ When a
  `mv` fails after `relink` wrote the new set (an I/O error deleting the old
  one, or in a replacing `mv` deleting or freeing the destination's), the
  source and the new set both name the source's clusters. A later `rm` of
  either frees them under the other. A replacing `mv` reads its source's
  runs before it writes and keeps them from the destination's free
  (`free_runs`' `kept`), which covers a retry of that `mv`, and nothing
  else. Since the high review of 2026-10-24 it deletes the destination's set
  first, then the source's, and frees the destination's clusters after
  both, so a failure leaves the source beside its new set, as a plain `mv`
  that fails at its delete, never two sets of one name. Since the second
  high review the same day the destination's clusters are freed even when
  the source's delete fails, as nothing else would free them. Deleting the set `relink` wrote (as a rename, freeing
  nothing) before returning the error, as `write_chain`, `mkdir` and
  `grow_extent` give back what they took, would end it, `insert_set`
  returning the slot it used; the undo can fail too, which leaves today's
  state. The same review, deferred. *Done 2026-10-26*
  (`fix/exfat-mv-undo`): a failure at either delete is rolled back, the
  deleted sets put back (their in-use bits set again) and the new set
  cleared, so both files are as they were (option 3 of three, Hans's
  choice after the high review of #357); `make test-mv-undo` fails two root
  sectors' writes by blkdebug. What is left is the next item.
- ~~**The exFAT rigs take their host helpers from each other.**~~ `Volume`,
  `set_checksum` and `entry_set` come from executing `test-stale-cursor.py`
  and `test-grow-dir.py` as modules, and `copy`, `root_end` and the fsck
  pass rule are repeated in `test-long-set`, `test-grow-dir`,
  `test-exfat-names` and `test-valid-length`, while `scripts/exfatimg.py`
  says it is the one shared copy. A change to one rig's internals can break
  another's import, and the fsck rule can drift between four copies. Move
  them into `exfatimg.py` and have the rigs import it. From the high review
  of `fix/exfat-valid-length`, 2026-10-22. Its `Volume` reads FAT32 too, from
  FAT 0 alone, where `scripts/fat32img.py` follows BPB_ExtFlags to the live
  copy since 2026-10-26: harmless while no image it reads has mirroring
  off, and the FAT32 half belongs on `fat32img` (the medium review that
  day). *Done 2026-10-26* (`chore/exfat-rig-helpers`): `Volume`,
  `set_checksum`, `entry_set`, `copy_exfat`, `root_end` and `fsck_clean`
  are in `exfatimg.py`, which every exFAT rig imports, and none runs
  another as a module; `Volume`'s FAT32 entries come from `fat32img` (the
  live copy). `test-grow-dir`'s fsck rule stays its own, as it expects one
  planted complaint. `test-mv-undo` joined when its PR landed.

## The exFAT rigs' set walker, exFAT's disk gate, a `Disk` no arm can make, DONE (2026-10-27)

Three items closed on 2026-10-27, by #360 to #362, each struck on its
branch with a *Done* note and moved here by the closeout. What the reviews
deferred stays on the roadmap: two rigs that still load
`test-spawn-reads.py` as a module, the read-only verb gate on tree 0's
fallback alone, and the kernel's boot partition outliving fsd's own table
rewrite across an fsd restart.

- ~~**Three exFAT rig helpers still walk sets by hand.**~~ **Done
  2026-10-27:** all three walk with `exfatimg.sets`/`find`, and so do two
  more the review found (`test-spawn-reads`'s lookup, `test-write-walk`'s
  `exfat_entries`). A set's Stream entry is read and rewritten through two
  new helpers, `exfatimg.extent` and `exfatimg.restream`, which also replace
  the hand decoding in `test-valid-length` and `test-long-set`.
  `exfatimg.Volume`'s `listing` is `sets` on exFAT and `fat32img`'s
  `listing` on FAT32, its `data` on FAT32 is `fat32img`'s `read`, and
  `test-grow-dir`'s `fat32_names` reads through `fat32img` too. `sets` now
  steps over a File entry with no secondaries instead of stopping there.
  Checked on the host against the old `Volume`: the same listing for 748
  entries across `espexfat.img` and `esp.img`, and the same bytes for 2,141
  FAT32 chains. Originally: `test-grow-dir`'s
  `exfat_dir` and `plant`, and `test-stale-cursor`'s `plant_empty`, read
  entry sets with their own loops rather than `exfatimg.sets`/`find`.
  They have no bound on a set cut off at the end of the bytes (an
  IndexError) and cut a name by `NameLength` characters rather than its
  UTF-16 units, so a surrogate pair is mis-cut. And `exfatimg.Volume`'s
  FAT32 `listing` and `data` repeat `fat32img`'s (its entries, chain and
  `fat` are `fat32img`'s since 2026-10-26). Move each onto the shared
  copy. From the high review of `chore/exfat-rig-helpers`, 2026-10-26.
- ~~**exFAT's read-only gate is opt-in.**~~ **Done 2026-10-27, by a gate at
  the disk rather than a token:** `Fs` holds its disk through
  `gate::Gated`, in a module of its own, whose `write_sector` refuses until
  `mount_at` has settled the volume writable, once, so no exFAT writer
  reaches the disk through `self.disk` around it. A token threaded through
  the 35 functions that write would still have let a new one call
  `self.disk.write_sector` directly. `writable()` stays as the early check;
  it, `read_only()` and the allocator all ask the gate. With all seven
  early checks removed, `test-long-set`'s and `test-volume-bound`'s
  read-only boots pass, the gate refusing each write; with the gate's two
  checks removed too (its write check and the allocator's), 14 checks fail. A `Disk` of its own was still spellable
  anywhere in fsd until later the same day (next item). Originally: A volume with no bitmap, or with
  two FATs, is read-only because each of the seven public writers (`touch`,
  `write_file`, `write_at`, `mkdir`, `rm`, `rmdir`, `mv`) asks
  `writable()` first. A new writer that forgets it writes to a volume whose
  live bitmap fsd cannot tell, the hand-out of clusters another set holds
  that the check exists to prevent: the opt-in shape
  [`unspellable-postmortem.md`](postmortems/unspellable-postmortem.md)
  warns of. A token that `writable()` returns and that `alloc_cluster`,
  `write_fat_entry`, `rewrite_slots` and `patch_stream_ext` require would
  make the omission impossible to write. Nothing is broken today. From the
  third high review of 2026-10-24, deferred.
- ~~**Any code in fsd can write the disk through a `Disk` of its own.**~~
  **Done 2026-10-27:** `Disk` has a private field and is not `Clone`, and
  the one way to make one is `disk::Device::disk`. fsd's `main` claims the
  one `Device` at its start (`Device::claim`, which answers `None` to any
  later caller) and passes it by reference to the mounts and to `erase`,
  `partition` and `format`; the filesystem arms are handed a `Disk` and never
  see the `Device`. Every `BLOCK_*` call and the `MOUNT` rescan go through
  `disk.rs`'s private `svc`; the crate's `syscall4` and `syscall5` take their
  number as a constant and do not compile with one of those. The filesystem
  modules forbid `unsafe` code, so none can write an `svc` of its own or make
  a `Disk` from nothing. `make check-disk-handle`, in `make test`, builds a
  copy of fsd with each spelling an arm might write (a `Disk` or a `Device`
  made by hand or cloned, a `Disk` from `new`, `Default` or `zeroed` in each
  module, the private `svc`, an `svc` of its own, and every `BLOCK_*` call
  syscall-abi defines and `MOUNT` through the wrappers) and requires each to
  fail. A `Device::claim` answering a second caller is seen by no check.
  Originally: `disk::Disk` is a unit struct, and `main.rs` names one in twenty
  places (`disk::Disk.write_sector`, `erase`'s zeroing among them). So
  exFAT's disk gate holds for every write through `Fs`'s own disk, but a
  writer in `exfat.rs` that wrote `Disk.write_sector(..)` would pass it, as
  would one in any arm. Making `Disk` unnameable outside `disk.rs` (one
  value made at fsd's start and passed down, a private field) would close
  it. From the high review of #361, 2026-10-27.

## The read-only gate on every tree, and one rule for `O_CREAT`, DONE (2026-10-28)

One item closed on 2026-10-28, by #364, struck on its branch with a *Done*
note and moved here by the closeout. Its five review rounds (one high, three
medium, one low) turned it into one rule for `O_CREAT` across fsd and the host
peer, recorded in the CHANGELOG entry of the day. What they deferred stays on
the roadmap: exFAT's disk gate, graded by no boot since; read-only's two
sources in fsd; libc dropping `O_EXCL`; and fsd opening a directory as a fid
where the host peer refuses it.

- ~~**The read-only verb gate covers tree 0's fallback alone.**~~ **Done
  2026-10-28:** `refused_read_only` takes the mounted filesystem and refuses
  on any tree whose `read_only()` answers (CHANGELOG), and an
  `NP_OPEN` with `O_CREAT` is a change only where the file is missing
  (`ninep_abi::open_changes`, one stat an open, the gate after
  `check_access`). Originally: `main.rs`'s
  `refused_read_only` refuses every verb that changes the disk, by a
  default-deny list (`mutates`), but only on tree 0 mounted read-only by
  decision D5. A volume an arm mounts read-only (exFAT's, for now) is
  refused inside the arm, at its disk gate. Asking `fs.read_only()` there
  for every tree would refuse every mutating verb on any read-only volume
  of any arm before it reaches the arm, with the arm's gate as the second
  line. `partition`, `format` and `erase` are FSOP_* verbs, not NP_*, so
  the deliberate hold that they stay available is not touched. From the
  high review of #361, 2026-10-27.

## `O_CREAT|O_EXCL` answers EEXIST, DONE (2026-10-28)

One item closed later the same day, by #367, struck on its branch and moved
here by the day's second closeout. What its high review left ungraded stays
on the roadmap: three of fsd's `NP_OPEN` refusals that no boot reaches.

- ~~**`O_EXCL` is dropped by libc.** `open()` in `libc/src/file.c` maps
  `O_CREAT` and `O_TRUNC` but not `O_EXCL`, and the wire has no flag for
  it, so `O_CREAT|O_EXCL` of an existing file opens it on every tree where
  POSIX answers EEXIST: the lockfile idiom believes it made the lock. Since
  #364 the same holds on a read-only tree, where it answered EROFS before.
  Needs an `OPEN_EXCL` in ninep-abi, `libc/include/sys.h` and both Python
  peers (`check-wire-constants.py` holds them together), fsd refusing an
  existing file with it before anything acts, and a `ccreat`-style check.
  From the second medium review of #364.~~ **Fixed 2026-10-28**
  (`fix/o-excl`): `OPEN_EXCL` (16) on the wire, sent by libc beside
  `O_CREAT`; fsd answers EEXIST (`exists_answer`, before `check_access`)
  to a caller who may search the ancestors, without asking the file's own
  mode or the read-only gate; `ccreat -x` in `test-cerrno` and
  `test-long-set`. Graded by no boot: the search check itself (no rig has
  a user who may not search a directory holding a name it asks for with
  `O_EXCL`), so `exists_answer` answering EEXIST to everyone passes every
  check; and fsd's refusal of `OPEN_EXCL` without `OPEN_CREATE` and of a
  flag outside `OPEN_FLAGS`, which libc never sends (the host peer's
  self-test rows check the peer's copy only). A probe sending a raw
  `NP_OPEN` would grade all three. From the high review of #367, which
  also noted that a peer running an fsd from before the fix ignores
  `OPEN_EXCL`: nothing here can reach that build. Of the two Python peers
  only `np9p_server.py` spells it: `np9p_client.py` sends no create, so it
  has nothing to name.

## Three `NP_OPEN` refusals graded, a directory opened for reading alone, and exFAT's disk gate graded again, DONE (2026-10-29)

Three items closed on 2026-10-29, by #369, #370 and #371, each struck on its
branch with a *Done* note and moved here by the closeout. Their reviews are
recorded in the CHANGELOG entries of the day. What they left stays on the
roadmap: `test-volume-bound`'s BESIDE, whose write the disk gate's rig does
not boot (from the medium review of #371), and read-only's two sources in
fsd.

- ~~**Three of fsd's `NP_OPEN` refusals are graded by no boot.** Since #367
  (2026-10-28) fsd answers `O_CREAT|O_EXCL` of an existing name in
  `exists_answer`, EEXIST only to a caller who may stat it (`check_access`'s
  `NP_STAT` rule), and refuses `OPEN_EXCL` without `OPEN_CREATE` and any
  flag outside `OPEN_FLAGS`. No rig has a user who may not search a
  directory holding a name it opens with `O_EXCL`, so `exists_answer`
  answering EEXIST to everyone passes every check, and libc never sends
  the other two (the host peer's self-test rows check the peer's copy).
  A probe sending a raw `NP_OPEN`, on ext2 as `user`, would grade all
  three. From the high review of #367.~~ **Done 2026-10-29:**
  `/bin/OPENPROBE` in `test-cerrno`'s ext2 boot as `user`; each of the three
  refusals removed in turn fails its own checks.
- ~~**fsd opens a directory as a fid; the host peer refuses it.** An
  `NP_OPEN` of a directory, with or without `OPEN_CREATE`, gets a fid from
  fsd, where `np9p_server.py` answers FS_ERR_NOT_A_FILE (its
  `NP_OPEN(dir)` self-test row pins the peer's side). Older than #364;
  one of the two should change, and the other follow. From the second
  medium review of #364.~~ **Done 2026-10-29:** fsd's read open stands
  (POSIX); a write, truncate or create open of a directory is EISDIR at
  the open on fsd, and the peer gives a directory a fid for reading.
- ~~**exFAT's disk gate is graded by no boot.** Since 2026-10-28 fsd's verb
  gate refuses every change to a read-only tree before the arm, so the
  read-only boots of `make test-long-set` and `test-volume-bound` pass with
  `gate::Gated`'s write check and the allocator's removed (measured that
  day): the second line still stands, and nothing would see it fall. To
  grade it again, a path past the verb gate is needed: a boot flag or a
  build of fsd that skips `refused_read_only` for the rig, or a host test of
  `exfat.rs` against an image file, which fsd's `no_std` arms do not have
  yet. The counts that graded it alone, before the verb gate, are in the
  CHANGELOG entry of 2026-10-27 (14 checks). From the high review of #364.~~
  **Done 2026-10-29:** fsd's `disk-gate-rig` build (the verb gate does not
  ask an arm), staged by `make test-disk-gate` on the read-only boots of
  `test-long-set`; fails with the gate's two checks removed beside every
  early `writable()` check (22 checks), and with the shipped fsd staged.

## Read-only as a property of the mount, BESIDE on exFAT's own gate, and no rig loading another, DONE (2026-10-30)

Three items closed on 2026-10-30, by #373, #374 and #375, each struck on its
branch with a *Done* note and moved here by the closeout. Their reviews are
recorded in the CHANGELOG entries of the day. They put nothing new on the
roadmap.

- ~~**Read-only has two sources in fsd.** `tree_read_only` asks
  `ROOT_READ_ONLY`, a static for tree 0 as D5's fallback, stored and cleared
  by hand on each path that changes tree 0 (`try_mount`, `FSOP_UNMOUNT`),
  and the arm's `read_only()`. Making D5's read-only a property of the
  mount (kept with the mount slot, or in a `vfs` wrapper with its reason)
  would leave the gate one thing to ask and let the boot line read the
  reason the same way `read_only_line` does. A refactor of the mount
  paths, so not done in #364. From its high review.~~ Done 2026-10-30:
  `vfs::Mount` holds the filesystem and fsd's own reason, made only by
  vfs's mount paths; the gate asks `Mount::refuses_changes` and the mount
  lines `Mount::reasons`, which the gate's private `read_only` is read
  from, and the arm's `read_only()` is private to vfs.
- ~~**BESIDE's write is graded on the verb gate alone.** `test-volume-bound`'s
  BESIDE (an exFAT read-only from its damaged bitmap entry, the partition
  after it inside the bitmap's claim) is the case where a write past the
  disk gate would land on another partition, and `make test-disk-gate` does
  not boot it on the rig's build of fsd: it grades only test-long-set's five
  read-only boots. To close: a `--disk-gate` mode for BESIDE, the same
  staging on its disk. From the medium review of #371.~~ Done 2026-10-30:
  `test-volume-bound.py --disk-gate` boots BESIDE on the rig's fsd, run by
  `make test-disk-gate` after test-long-set's mode; the staging is
  `scripts/diskgate.py`, which both modes share.
- ~~**Two rigs still load `test-spawn-reads.py` as a module.**
  `test-write-walk` and `test-fat-link` run it through `importlib` to take
  `partition`, `exfat_layout`, `exfat_chain` and `place_mounted` (the
  latter alone for `test-fat-link`), so a change to that rig's internals
  can break their imports, the trap #358 closed for the exFAT rigs. Move
  what they take into `exfatimg.py` or a shared host module. Found while
  closing the item above, 2026-10-27.~~ Done 2026-10-30: the four are
  `exfatimg`'s, and all three rigs call them there.

## The boot start from the table as it stands, DONE (2026-10-30)

One item closed later on 2026-10-30, by #377, struck on its branch with a
*Done* note and moved here by the day's second closeout. Its three medium
reviews are recorded in the CHANGELOG entry of the day. It put one item on
the roadmap: `partition` on a GPT disk writes an MBR nobody reads.

- ~~**The kernel's boot partition outlives fsd's own table rewrite.** After
  `erase` or `partition`, `Device::table_rewritten` makes fsd stop trusting
  `BLOCK_BOOT_START`, whose answer was read from the old table at boot. That
  flag is fsd's memory: when the supervisor restarts fsd from its image, the
  new `Device` starts with it clear, and `mount` and `format` again pass over
  or order by a partition start that may no longer exist. The static it was
  until 2026-10-27 reset the same way. The kernel holds the answer, so the
  fix is there: forget the boot start at fsd's first table write (fsd telling
  it, or the kernel seeing a write to sector 0 or the GPT), or answer
  `BLOCK_BOOT_START` from the table as it is now. From the medium review of
  #362, 2026-10-27.~~ *Done 2026-10-30:* the kernel keeps no start; each
  `BLOCK_BOOT_START` matches the firmware's partition against the device's
  table as it stands, and fsd's flag is gone, so fsd keeps nothing a
  restart could lose. (A first version cleared the start at a write to
  sector 0 or 1; the medium review of #377 found that would make a kept ESP
  a root candidate at steps 7 and 8.) The match reads only the table fsd
  reads the disk by, a read failing twice is an error fsd refuses on, and
  `partition` signs its table anew. A stale start changes no mount today,
  since `partition` makes one partition, which mounts writable whatever the
  start says, so fsd prints the answer after its mount line and
  `make test-boot-partition`'s disk-rewrite boot requires it at boot and not
  after the rewrite.

## exFAT's FAT and bitmap a sector at a time, DONE (2026-10-31)

Two items closed on 2026-10-31, by #379 (the free) and #380 (the
allocation), each struck on its branch with a *Done* note and moved here by
the day's closeout. Their reviews (two medium of #379; three medium and one
high of #380) are recorded in the CHANGELOG entries of the day. #379's
reviews put the second item on the roadmap (with `ensure_chained`'s cost
added to it), which #380 closed the same day; #380's reviews put three: a
failed batch given back by a FAT walk or not at all, the FAT batch as a
mode flag whose misuse is a disk error, and the allocator's rescan from the
bitmap's first byte outside a batch.

- ~~**exFAT frees a FAT-chained file a cluster at a time.** `free_data`'s
  chained walk reads and writes a bitmap sector and writes a FAT sector for
  every cluster, three round trips a cluster on the Pi's USB stick, and every
  file fsd writes is chained (a camera's file too, after its first append).
  An `rm`, a replacing `mv` or a `>` truncation of a large file can then
  pass the supervisor's wedge limit (WEDGE_TICKS, about 2.5 s) and fsd is
  restarted mid-free; since 2026-10-23 the set is deleted first, so that
  leaks rather than cross-links. A contiguous run clears its bits a bitmap
  sector at a time since the same day. Grouping a chain's consecutive
  clusters (fsd's first-fit allocator keeps them mostly so) into runs for
  `bitmap_clear_run`, and zeroing FAT entries a FAT sector at a time, would
  end it. The altitude review of
  `fix/exfat-vendor-alloc`, 2026-10-23, deferred by Hans; found again by the
  high review of 2026-10-24, and again by the second high review that day,
  which adds that `bitmap_clear_run` itself bounds and divides for every
  cluster (`bitmap_sector_lba`) where a sector's end, known after the
  first, would do; deferred with this item, to be fixed with it. The third
  high review that day found it once more, and adds that a replacing `mv`
  now walks both chains in full before its free (the overlap test against
  the source's runs, since 2026-10-24); those walks read the FAT through its
  cache, about one sector a 128 clusters, so the free's three round trips a
  cluster are the cost, and the walk could be shared with the free when
  this item is done.~~ *Done 2026-10-31:* the chained walk keeps one FAT
  sector (the FAT cache) and one bitmap sector, writing the bitmap sector
  before each FAT sector so no bit lags its FAT zero, and a run's bits find
  their sector once, not a cluster at a time; `make test-free-chain` counts
  the writes of an `rm` of 280 clusters, 10 FAT and 10 bitmap where main
  made 280 of each, and requires their order. The replacing `mv`'s two full
  walks before its free are not shared with it: they read through the FAT
  cache, about one sector a 128 clusters, and are left.
- ~~**exFAT's allocation writes a FAT sector for every entry it sets.**~~
  *Done 2026-10-31:* a request that sets many entries is a FAT batch
  (`in_fat_batch`): `ensure_chained`, `write_chain` and `write_at`'s walk
  and data writes set entries in the FAT cache, written a sector at a time,
  and the allocator's bits in one held bitmap sector, written before any FAT
  sector, the scan going on from its last find. The set naming the chain is
  written after the batch. `make test-alloc-batch` grades a 1 MiB gap fill
  across a bitmap sector and the first append to a 2 MiB contiguous file:
  14 FAT writes, 5 bitmap writes and 4 bitmap reads, where `main` made
  1,025, 257 and 386. A request of 2 KiB still costs a bitmap write and a FAT
  write when it takes a cluster, which its order needs (bits, links, set);
  `cp` of a large file is that a cluster. A gap fill still writes each data
  sector on its own, 2,048 for 1 MiB, measured inside the wedge limit on
  QEMU and not on the Pi's stick (the medium review of #380). A refused
  batch, the head's stale entry and the cursors dropped with a refused
  sector, is `make test-batch-refused`'s. From the medium reviews of #379
  and #380.

## exFAT's failed batch given back by its bits, the batch a type, the allocator's hint, DONE (2026-11-01)

The three items #380's reviews left on the roadmap, closed on 2026-11-01 by
#382 (the give-back), #383 (the batch type) and #384 (the hint), each struck
on its branch with a *Done* note and moved here by the day's closeout. Their
reviews (one high of #382, one high of #383, one high and one medium of
#384) are recorded in the CHANGELOG entries of the day. #384's medium review
put one item back: no rig can fail the hint's lowering on a refused bitmap
write, or its wrap, which stays in the roadmap with the case that would.

- ~~**exFAT gives back a failed batch by a FAT walk, or not at all.**
  `write_chain`'s give-back walks the chain on the disk, so since the third
  medium review of #380 it is skipped whenever a refused flush lost entries
  (`BatchFailed`), and the whole chain leaks, even where its head's end of
  chain reached the disk and the walk was safe; and `write_at`, whose batch
  links clusters past the file's size before a data write fails, gives none
  of them back (a leak older than the batch: the next write cuts the link
  off them). The bitmap alone says what is free, so a batch that recorded
  the clusters it took could give them back by their bits, with no walk for
  a stale entry to steer and nothing to leak. The record is the design: the
  clusters are not always consecutive (the scan passes used ones), and fsd
  has no heap for a list. From the high review of #380, 2026-10-31.~~
  *Done 2026-11-01:* the batch records its allocator's finds as runs
  (`Taken`, 32 runs, about 270 bytes; the scan only goes forward inside a
  batch), and a batch that fails writes back the end of chain of the file's
  last cluster `write_at` linked on from, then clears the recorded bits,
  walking nothing; so does `write_at` when its set write is refused after
  the batch, and `write_file`'s replace then frees its new chain by a walk
  (the high review of #382). A find past 32 runs still leaks, and so does everything when the
  end of chain is refused; neither is reached by a boot. `make
  test-batch-refused`'s GAP refuses a gap fill's data write, SET and REPLACE
  a set write after the batch, and fsck_exfat passes after the boot.
- ~~**exFAT's FAT batch is a mode flag, and its misuse a disk error.**
  `in_fat_batch` sets `fat_batch` on `Fs`, which changes what
  `write_fat_entry`, `fat_sector`, `alloc_cluster` and `clear_bit` do, and
  the two rules the batch rests on (nothing frees inside one; nothing leaves
  a dirty FAT sector outside one) are held by refusals answering
  `Error::Io`: a later change breaking either shows the user a failing disk,
  not fsd's fault, and the rigs blame the disk too. A scoped batch type
  holding `&mut Fs`, the only way to set entries in a batch and with no free
  among its methods, would make the misuse unspellable
  (`unspellable-postmortem.md`), and an error of fsd's own would name what
  is left. Asked by the second and third medium reviews of #380.~~
  *Done 2026-11-01:* `batch::FatBatch`, in a module of its own, holds the
  only `&mut Fs` while a batch runs, is made only by `batch::run`, and sets
  every FAT entry a batch sets; `write_at`'s walk, outside it, reads through
  `&Fs` and can take a cluster, step the file's chain, chain a contiguous
  run, write data sectors and leave the write cursor. Nine spellings of the
  misuse (a free, a nested batch, `Fs`'s FAT writer, allocator or disk, an
  entry or the cut cluster set by hand, a `FatBatch` by hand) fail to build,
  checked by `check-disk-handle.py` on every `make test`. The write cursor
  a body leaves is not held by the type. The refusals stay as tripwires no
  path reaches, each printing a line of fsd's own; the client still sees
  `FS_ERR_IO`, since a wire code of fsd's own would be a protocol change
  for a path nothing reaches.
- ~~**exFAT's allocator rescans from the bitmap's first byte outside a batch.**
  Inside a FAT batch the scan goes on from its last find; every other
  allocation (`alloc_zeroed` for `mkdir` and a directory's growth, the
  root's growth, a 2 KiB write taking a cluster) starts at byte 0, so on a
  nearly full stick each reads every bitmap sector before the first clear
  bit. A hint kept across requests and lowered by every free, as FAT32's
  allocator keeps one, would serve them all. From the third medium review
  of #380.~~
  *Done 2026-11-01:* `alloc_from` is kept across requests and lowered by
  `clear_bit`, the one place a bit is cleared, and by a refused allocator
  bitmap write (`end_alloc_hold`, reached by no boot), and the scan wraps
  to byte 0 before `DiskFull`. Graded by `test-alloc-batch` (the hint kept: 3 bitmap
  reads, 4 without) and `test-stale-cursor` (the lowering); the wrap is
  reached by no boot.

## `partition` refuses a GPT disk; the allocator hint's lowering settled as unriggable, DONE (2026-11-02)

Two items closed on 2026-11-02, each struck on its branch with a note and
moved here by the day's closeout: the `partition` refusal by #387, and the
rig asked for the allocator hint's lowering by #388, settled as unriggable
with the lowering kept. The wrap before `DiskFull`, which shared that item,
stays in the roadmap as an item of its own. The reviews (one medium of
#387, three medium of #388) are recorded in the CHANGELOG entries of the
day.

- ~~**`partition` on a GPT disk writes an MBR nobody reads.** `partition`
  writes sector 0 alone, so on a GPT disk not erased first the primary
  header at sector 1 still says "EFI PART": fsd's `discover`, `format`'s
  GPT refusal and the kernel's `BLOCK_BOOT_START` all go on reading the old
  GPT, and the MBR just written is invisible, with `partition` answering
  success. It should refuse a disk `parttable::is_gpt` reads as GPT, as
  `format` does, and say to `erase` first. From the third medium review of
  #377, 2026-10-30.~~
  *Done 2026-11-02:* `partition_disk` asks `partition::is_gpt` first and
  answers `FS_ERR_NOT_SUPPORTED` for a GPT disk (`FS_ERR_IO` when the test
  would not read), writing nothing; the shell says the disk holds a GPT and
  to run `erase disk` first, which zeros both sectors the test reads.
  `make test-boot-partition`'s gpt-format boot runs `partition ext2` and
  reads sectors 0 and 1 back as built; with the refusal removed those two
  checks fail and the rest pass, which is the bug as reported.
- ~~**No rig can fail exFAT's allocator hint on a refused bitmap write.**
  `end_alloc_hold` lowers the hint to a refused sector's first byte, and
  `alloc_scan` wraps to byte 0 before `DiskFull`; deleting either passes
  every rig (the medium review of #384). The lowering matters only when a
  batch's bitmap sector and then its give-back's end of chain are both
  refused, so `give_back` clears nothing. A case in
  `test-batch-refused`'s shape would build it: on X, a FAT-chained file
  whose last cluster's FAT sector, and the bitmap sector a gap fill takes
  the last free clusters of, refuse every write (blkdebug without
  `once`); the fill must fail, and the next allocation must fail too,
  finding the dropped clusters in that sector, where without the lowering
  it goes on to the next sector and succeeds (a file there, read off the
  disk).~~
  *Settled 2026-11-02 as unriggable, the lowering kept:* the case above
  does not separate it. Why, and why it is kept anyway, is in
  `end_alloc_hold`'s doc in `programs/servers/fsd/src/exfat.rs`, the one
  statement of it. Removing it was tried the same day and put back after
  a medium review.
