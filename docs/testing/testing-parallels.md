# Running and testing Ouroboros on real Parallels hardware

> **Status: PARKED ("perhaps do at some point later"), 2026-08-26.** Parallels
> real-hardware testing is **not a current priority**. QEMU, single machine and
> the two-node cluster (see [`testing-qemu.md`](testing-qemu.md)), is good enough
> for now, and Parallels can't prove the cluster anyway (no NIC transport; see the
> caveat below). The intended physical target going forward is **2× Raspberry Pi
> 4** (real ARM hardware, on order). The Plan 9 mechanics fit genuine physical
> machines better than a VM, and the concrete Pi test plan is now written:
> [`testing-pi4.md`](testing-pi4.md). This document is kept as a **reference** (and because the
> single-machine matrix + the `netd` boot-race analysis stay valid if anyone does
> boot Parallels), not as an active plan.

The practical guide to booting Ouroboros on **real Parallels Desktop hardware**
(Apple Silicon). Companion to [`testing-qemu.md`](testing-qemu.md) (the fast QEMU
dev loop, single machine *and* two-node cluster) and [`manual.md`](../manual.md)
(using the OS once booted).

Read the caveat below **first**: it decides what you can and can't validate here.

## The one caveat that shapes everything: no networking on Parallels (yet)

On real Parallels hardware the kernel sets `virtio_mmio_probe_safe = false` (it
keys off ACPI/SPCR console discovery, which Parallels doesn't provide), so
`main.rs` skips **both** `init_storage()` (virtio-blk) **and** `init_net()`
(virtio-net). Storage still works, through the separate **USB mass-storage /
xHCI** path, but **networking has no working path at all**:

- `netd`'s NIC driver is **virtio-mmio**, which is skipped on Parallels; and
- Parallels' own NIC is **virtio-PCI**, a transport this project deliberately
  does not have yet (see [`ROADMAP.md`](../ROADMAP.md)'s "Platform reality").

So on Parallels `NET_MAC` returns `NET_ERROR`, `netd` reports *"no NIC this
boot,"* and **every network/cluster feature is unreachable**: `ping`, `resolve`,
`fetch`, `mount -r`, `cpu`, `dial`, the 9P export, cluster authentication, and
anything two-node. Those are all validated on **two QEMU VMs** instead (see
[`testing-qemu.md`](testing-qemu.md) §5) until a virtio-PCI transport exists.

**What you *can* validate on real Parallels:** the single-machine surface (boot,
console, USB keyboard, USB storage + the disk/filesystem commands, the shell and
`/bin`) **and** that the networked code *degrades gracefully* with no NIC
(fails cleanly, never faults or wedges). That last part is not busywork: two
releases (v0.10.0 auth, v0.11.0 dial-out) changed `netd`'s **boot path**, and the
change runs on Parallels even with no NIC: see [Risk #1](#risk-1--netd-boot-race)
below.

| Capability | Real Parallels | Two QEMU VMs |
| --- | --- | --- |
| Boot, console, USB keyboard | ✅ | ✅ |
| USB storage + disk/FS commands | ✅ (USB-MSD) | ✅ (virtio-blk) |
| Shell, `/bin`, pipelines, env | ✅ | ✅ |
| Networking (`ping`/`resolve`/`fetch`) | ❌ no NIC transport | ✅ |
| Cluster (`mount -r`/`cpu`/`dial`/export/auth) | ❌ no NIC transport | ✅ |
| Graceful no-NIC degradation | ✅ (this is worth testing) | n/a |

## Prerequisites

- **Parallels Desktop** (Apple Silicon). Its bundled `prl_disk_tool` builds the
  native disk; its `prlctl` CLI drives the VM headlessly.
- A registered Parallels VM (default name `Ouroboros`; see `prlctl list -a`),
  configured to boot from the disk built below.
- For the USB-storage checks: a **FAT32-formatted USB stick** to pass through.

## Building the bootable disk

```sh
make parallels-hdd     # build/esp.img -> build/esp.hdd (Parallels-native)
```

`make parallels-hdd` wraps `build/esp.img` into `build/esp.hdd` via Parallels'
own `prl_disk_tool`. (For a release image, `scripts/release.sh build` also
produces a self-contained `ouroboros-<ver>-esp.dmg`; wrap it into a `.hdd` with
the one-liner in the release notes.)

## The automated path: `make test-parallels`

`scripts/test-parallels.sh` (via `make test-parallels`) rebuilds `esp.hdd`, boots
the registered VM **headlessly**, types a `;`-separated list of shell commands
through `prlctl send-key-event` (real decimal PS/2 Set-1 scancodes), and saves a
`prlctl capture` screenshot **after each command**, with no human watching the VM
live, no physical typing.

```sh
make test-parallels CMDS="help;echo hi;uptime;ls;env"
# overridable: VM_NAME=Ouroboros  BOOT_WAIT=12  (seconds to wait for boot)
```

Review the saved screenshots for correct output. **Caveat:** `send-key-event`
drives Parallels' *synthetic* keyboard, not the physical USB keyboard from the
xHCI postmortem. It is a legitimate scripted-regression stand-in, but **not** a
substitute for a real-physical-keyboard pass (checks A5 below).

## Part A: the single-machine validation matrix

Everything here runs on one Parallels VM. A1–A2 are the **new coverage** these
releases need; A3–A5 re-confirm the boot/USB surface (including the fixed xHCI
keyboard↔storage contention, which has real-hardware-only failure modes).

| # | Check | How | Pass signal |
| --- | --- | --- | --- |
| **A1** | Clean boot; `netd` does **not** wedge | Boot the `.hdd`; read the console during startup | `netd: no NIC this boot`, then either `netd: export open, accepts signed requests` **or** `netd: export CLOSED … (fail-closed)`, and **no** `server slot 4 restarted/wedged/failed` loop |
| **A2** | No-NIC graceful degradation | `ping 10.0.2.2` ; `mount -n /net` then `cat /net/ip` ; `dial /net 1.1.1.1 80` | Each fails with a *clean* "no network" message, **no** `EL0 FAULT`, no hang |
| **A3** | Shell + core commands | `make test-parallels CMDS="help;echo hi;uptime;ls;env;pwd"` | Screenshots show correct output |
| **A4** | USB disk + filesystem | With a FAT32 stick passed through: `ls`, `cat FILE`, `mkdir D`, `write F text`, `writeat F 0 x`, then reboot and re-`cat` | Files read/write/persist across reboot; no mid-transfer stall |
| **A6** | The boot identity (owed by step 3 of [`roadmap-session-auth.md`](../roadmap/roadmap-session-auth.md)) | `bootid`, restart the VM, `bootid` again; read the kernel's `boot identity:` line both times | The counter rises by one; record which store held it from before the boot (UEFI variable or ESP file) and the boot entropy's length, since no entropy means no forward secrecy for that node's sessions |
| **A5** | Physical keyboard | Type A1–A4 **by hand** on the real USB keyboard (not `send-key-event`) | Interactive typing works; no raw-HID-report flood, no keyboard death during disk I/O |
| **A7** | The ISO keyboard's two extra keys (HID 0x32 and 0x64), a check NO rig can run: QEMU's USB keyboard has no key code that sends 0x32 (`sendkey backslash` is 0x31, measured 2026-10-10), and `prlctl send-key-event` speaks PS/2, which gives both backslash positions one scancode | On an ISO keyboard (UK, Swedish, German: a tall Enter with a key to its left, and a key between left Shift and Z), by hand: type the key left of Enter plain and shifted at the shell; then `readkey raw` and press Ctrl with that key; then type the key beside left Shift plain, and `readkey raw` again with Ctrl on it, then Ctrl+\ on the key left of Enter | The key left of Enter types `\` and `\|`; Ctrl on it ends `readkey raw` with the kill line naming Ctrl+\ as the key; the key beside left Shift types nothing, and Ctrl on it does NOT end `readkey raw` (an uncatchable kill on Ctrl+< would be a trap); the last Ctrl+\ ends it. An ANSI (US) keyboard has neither key and cannot run this row |

### <a name="risk-1--netd-boot-race"></a>Risk #1: the `netd` boot race (the reason A1 exists)

`netd`'s `serve()` calls `load_auth()` **before** entering its event loop, and
`load_auth` does *blocking* `read_file_chunk` calls to `fsd` for **three**
files (the `\NOEXEC` flag, `/etc/cluster/id` and `/etc/cluster/authorized`),
each retried on a transient failure (**one shared budget** of 2 s of sleeps
across all three, not per read, since #477: it was 50 tries of `NET_WAIT(40)`,
which a queued message cut short) for the case where the disk isn't mounted
yet.

The `\NOEXEC` probe goes **first**, and it is the one that matters most here:
it is the only one that fails *open* if it never gets an answer, so it now
defaults to setting the lever rather than clearing it. See its comment in
`load_auth`, and `testing-pi4.md`'s Risk 4, which mirrors this section.

On QEMU with a disk this is a non-event: virtio-blk auto-mounts before `netd`
ever asks, so `load_auth` returns on the first call (with nothing mounted, as in
`test-blank-disk.py`'s LOAD case, it runs its whole budget). **On Parallels the
disk is USB-MSD**,
slower to enumerate, and absent entirely if no stick is attached, so `load_auth`
can spend the full ~2 s in its retry loop. If the supervisor's health-ping fired
during that window (netd isn't draining its mailbox yet), `netd` could be
restarted mid-`load_auth`, potentially into the per-boot give-up cap: a boot
loop that **cannot reproduce on QEMU**. (A prediction, never seen: and since
#477 the load's sleeps are not pinged, because each one's wake is seen
`Runnable`; LOAD checks that netd is not restarted over the whole 2 s.) This is precisely the emulator-hides-a-bug
class the project keeps hitting (see the filesystems-arc and USB-storage
postmortems).

**If A1 fails** (netd restart/wedge loop at boot on Parallels): the fix is to stop
`load_auth` from blocking startup, e.g. make it lazy (read the key on first
export use instead of at boot) or bound the retry far tighter and treat "not yet"
as "closed for now, re-check later." That's a small, isolated patch, a `0.11.1`
candidate.

### Staging note: the cluster identity lives on the USB stick here

On Parallels, `fsd`'s mounted disk (tree 0) is the **USB stick**, not the boot
ESP, so `load_auth` reads `/etc/cluster/id` and `/etc/cluster/authorized` from
the stick. Functionally it changes nothing (there's no NIC, so the export is
inert regardless), but to exercise the *found* branch of `load_auth` rather than
the retry-then-closed branch, put an `/etc/cluster/` directory at the root of the
pass-through stick. Its absence is a valid test too: you should see
`export CLOSED - no /etc/cluster/id to sign replies with (fail-closed)`, not a
crash. A stick passed through after the VM started is mounted by `mount -a`,
and since 2026-11-22 `netd` then reads `/etc/cluster` and `/etc/net` from it:
`netd: the root mounted after netd loaded: reading /etc/cluster and /etc/net
again`, then its load's lines once more. Before, it kept what its boot-time
load found, with nothing mounted, for the whole boot.

Note that `clusterkey new` **cannot** generate an identity on Parallels: its
firmware has no RNG and there is no virtio-rng, so the kernel's generator is not
seeded, and generation refuses rather than producing a guessable machine key. Copy one in from a machine that has entropy.

## Part B: the cluster (blocked; the real path forward)

Genuine **two-node real-hardware** cluster testing is gated, in order, on:

1. **A virtio-PCI transport for the NIC**, the named sub-project in
   [`ROADMAP.md`](../ROADMAP.md) ("Platform reality: the storage story again").
   Same shape as storage: virtio-mmio on QEMU, a separate PCI path for Parallels.
   Until it lands, `netd` has no NIC on Parallels, so **no cluster feature can
   run there at all.** This is independently the thing blocking *all* Parallels
   networking for the project, which makes it the highest-leverage networking
   arc regardless of cluster testing.
2. Then: two Parallels VMs (or a Parallels VM ↔ another machine) on a shared
   network, running the two-node matrix: `mount -r`, remote read/write, `cpu`,
   `dial`, authorized-vs-unauthorized peer keys, and the SIGKILL-a-node
   clean-disconnect check.

Every item in that matrix is **already validated on two QEMU VMs**
([`testing-qemu.md`](testing-qemu.md) §5): the local `esp.img`-per-machine
socket-link setup, the auth cross-check via `scripts/np9p_client.py`, and the
dial-out foreign-observer test. That remains the cluster's validation path until
step 1 exists.

## Multi-core (2026-10-12)

The multi-core arc ([`roadmap-smp.md`](../roadmap/roadmap-smp.md)) booted on
Parallels on 2026-10-12, from `main` at `f61138f` (the build said `+dirty`
only for an untracked `screenlog.1`). The VM's vCPU count is a VM setting:
`prlctl set Ouroboros --cpus 4` (it had been 2). `/bin` is on the stick, so
the stick was staged by `make stick STICK=/Volumes/STICK` (the Pi's exFAT
stick, its `/etc` kept) and assigned to the VM with `prlsrvctl usb set
<device id> Ouroboros`, which connects it whenever the VM runs (`prlsrvctl
usb list` gives the id; `prlsrvctl usb del` undoes it). Every check was typed
by `prlctl send-key-event` and read from `prlctl capture` screenshots.

What the shell showed, at four vCPUs:

| Check | Seen |
| --- | --- |
| `coreprobe` | `ran on core 1, up to 1 programs running at once, 4 cores up` |
| `coreprobe \| coreprobe -` | `ran on core 3` and `ran on core 1`, each `up to 2 programs running at once, 4 cores up` |
| `coreprobe calls` | `100 calls to fsd from core 1, 20 us each, 0 failed` |
| `coreprobe hold`, then Ctrl+C | `holding on core 1`; Ctrl+C ended it and the prompt came back |
| `exec /bin/coreprobe hold`, `ps` | `task 6: running on core 1  /bin/coreprobe`, the shell `running on core 0` |
| `cat /proc/cpus` | `4` |
| `cat /proc/6/core` | `1` |
| `kill 6`, `ps` | slot 6 `unused` |

At one vCPU, the same stick: `coreprobe` ran `on core 0`, `1 cores up`. No
fault line in any boot. Four probes in one pipeline was not seen: the line
lost a key every time it was typed (below), so that check stays with
`make test-smp`.

**What could not be seen: the kernel's boot lines.** `MADT: 4 cores`, the
`core N up` lines, the summary, the ticks and the kicks are printed on the
kernel's framebuffer console, and `cond` clears the screen about two seconds
after power-on; a `prlctl capture` takes about a second, and the frames went
from the Parallels logo straight to `cond`'s screen. The serial port's file
(`parallels/com.output.txt`) stayed empty. `4 cores up` stands in for them:
it is `smp::up_cores()`, marked by each secondary after its `up` line is
printed. The kernel's own kill lines (the remote kill's "ends it") are not on
this screen either. `ROADMAP.md` has it under "Remaining follow-ups".

**Keys were lost with the stick attached.** About half the typed lines lost a
key (`coeprobe`, `ove the lazy dog`, an Enter lost so login read `rootroot`),
at four vCPUs and at one, at a key delay of 0.12 s, 0.3 s and 0.6 s alike;
two boots the same morning without the stick lost none at 0.12 s. Retyping
got every check above through. `ROADMAP.md` has it under "Remaining follow-ups"; until it
is fixed, read every typed line back off the screenshot before trusting its
output.

## Parallels 27.1 and the one-disk stick (2026-11-04)

One-disk step 0 (`roadmap-one-disk.md`), with the Lexar stick `make
bootstick PI=1` wrote for the Pi (the whole ESP, `EFI` included, and the
ext2 root; the Pi's firmware files at its root mean nothing here). Parallels
Desktop 27.1.0 (58756), whose `Info.plist` is dated 2026-11-03: it updated
the day before. The VM: four vCPUs, 2 GB, the stick set to connect to it.

**The firmware sees the stick and boots it when chosen, not by itself.**
With the boot order set to `usb` alone (`prlctl set Ouroboros
--device-bootorder usb`), the firmware went to its setup screen on both
boots tried. Its Boot Manager lists `UEFI Shell`, `UEFI esp ...` (the
`.hdd`) and `UEFI Lexar USB Flash Drive 9713517587108382`, device path
`PciRoot(0x0)/Pci(0x3,0x0)/USB(0x2,0x0)`. Choosing the Lexar entry ran the
stick's kernel (build `ae102432`). The UEFI Shell maps the stick's two
partitions at `HD(1,MBR,0x4CEE5866,0x800,0x1FFFF)` and
`HD(2,MBR,0x4CEE5866,0x20800,0xC000)`. Whether a boot entry of the stick's
own (Boot Maintenance Manager) makes it boot unattended is not tried yet.

**The keyboard and the stick come up together.** On the same boot xHCI
found the keyboard on port 2 (`keyboard ready`) and the stick on port 3
(`USB mass storage - activating after the scan`).

**Then the kernel faults, from either disk.** Right after `keyboard ready`:

```
Ouroboros kernel: EXCEPTION core=0 vector=4 esr_el1=0x96000010 far_el1=0xa000000 elr_el1=0xbb9b5ad0
Ouroboros kernel: system halted
```

A synchronous external abort at `0xa000000`, QEMU `virt`'s first
virtio-mmio slot: the fault the virtio-mmio scan took on Parallels in 2026-08
(`virtio_mmio.rs`'s module doc). The `.hdd` built from `main` at `2df96c44`
faults the same way, so it is not the stick. The scan is gated on
`virtio_mmio_probe_safe = discovery.is_some()` (`main.rs`): a byte-stream
console found before the exit was taken to mean QEMU, since no other
platform had one. **Parallels now has one.** The VM's serial port, writing
to `parallels/com.output.txt`, stayed empty on 2026-10-12 (above); on
2026-11-04 it held the kernel's whole post-exit log, `boot services exited,
console live` to the fault. Which mechanism found it is not yet read: the
`console @ ... (via ...)` line is printed before the exit, on the UEFI
console only, and scrolls off the screen before a capture. Seen through the
`\FBCON` flag on the stick, which puts the post-exit lines on the screen
too. Without it the screen stops at `exiting boot services`.

**So a Parallels boot has a serial log now**, `parallels/com.output.txt`,
read as the Pi's `screenlog.0` is.

**The fix, and what Parallels' DSDT declares.** The kernel now probes only
the virtio-mmio transports the firmware declares (`acpi::
virtio_mmio_transports`, the `amlscan` crate). The first build of it still
faulted, at `0x2180000`: Parallels' own DSDT declares virtio-mmio devices.
Read off a boot by a temporary dump of the AML around each `LNRO0005`:

```
Device (GPU1)  _HID "LNRO0005"  Method (_STA) { If (GPU_ & 0x10) Return (0x0F)  Return (0) }  0x02180000, 0x4000, INTID 39
Device (BLN0)  _HID EISA id, _CID "LNRO0005"  Method (_STA) on LOON            0x021A0000, 0x4000, INTID 38
Device (ETH0)  _HID EISA id, _CID "LNRO0005"  Method (_STA) on NET_ & 0x01     0x021C0000, 0x4000, INTID 44
Device (ETH1..ETH3)  the same, NET_ & 0x04, 0x10, 0x40                         0x021D0000 .. 0x021F0000, INTID 45 .. 47
```

Each device is gated by a `_STA` method reading a hardware field: whether
the VM has it. This VM's video is Parallels' own, not the virtio GPU, so
`GPU1`'s `_STA` answers "not present" and its registers fault. The scan now
honours `_STA`: none is ACPI's "present" (QEMU's case), a `Name (_STA,
value)` is read by its present and enabled bits, and a method, which only
an AML interpreter could run, keeps the device out. With that, from the
`.hdd` built at `4837bec7` with the stick attached: `skipping virtio-blk
(no virtio-mmio transport declared present on this platform; 1 passed over
by _STA)`, the stick installed, `3 of 3 started cores up, 4 cores in all`,
`shell ready`, and after `root` logged in, `mount` read `ext2 mounted at
partition LBA 133120` (the stick's root) and `bootid` `boot 14`.

**Then the stick's own kernel, from the stick.** Re-staged by `make
bootstick` at `ea0215a4` and chosen in Boot Manager (the boot order `usb`
alone still goes to the setup screen first): `console live, build
ea0215a49096 debug`, the same `skipping virtio-blk` line, the stick
installed, 4 cores, `fsd: the boot partition is on this disk, at LBA 2048`
(the line a `.hdd` boot cannot give: its boot partition is on the `.hdd`),
and after `root` logged in, `mount` read `ext2 mounted at partition LBA
133120` and `bootid` `boot 16`. So on Parallels one stick carries the boot
partition and the root, as on the Pi; the `.hdd` stayed attached but was
not booted.

**A lead for networking here.** The VM's NIC is `net0 type=shared
card=virtio`, and the DSDT declares four NICs as virtio-mmio (`_CID
"LNRO0005"`) at `0x021C0000` up, each behind `NET_`'s bits. The 2026-08 PCI
inventory found a virtio-net PCI function (`0x1af4:0x1000`) too. Whether
`ETH0` is live, which needs `NET_` read or a guarded probe, is not tried;
if it is, the kernel's existing virtio-mmio virtio-net driver may serve
Parallels without the virtio-PCI transport `ROADMAP.md` names as the
blocker.

**The boot identity, A6's question, answered on the way:** `boot 6; from
before this boot: variable present, file present; boot entropy 0 bytes`.
Both stores serve the counter here, and the firmware offers no
`EFI_RNG_PROTOCOL`.

## The mailbox of 17 places (2026-12-19)

`docs/roadmap/roadmap-mailbox.md` step 2, PR #542: the first kernel with
mailboxes of 17 places, about 131 KB more `.bss`. `make parallels-hdd`
from #542's head, then `make test-parallels BOOT_WAIT=20` with a login,
`bootid`, `ls /` and three `exec /bin/send -s 20 2 x`. The serial log
(`parallels/com.output.txt`): `console live, build ae2aac9c71a7 debug`,
`3 of 3 started cores up, 4 cores in all`, `shell ready`, every core
ticking, no fault; the screen: every server ready. **The flood was not
tested here:** with the `.hdd` alone no filesystem mounts (the kernel has
no driver for Parallels' SATA disk, and the root here has always come
from a USB stick, above), so every command was `unknown command` and
`send` said `no filesystem mounted this boot`, with or without the
change. The Pi ran the flood the same day (`testing-pi4.md` section 6).

## Recommended sequence

1. **Run Part A now.** It's fast (`make test-parallels` for A3, a hand pass for
   A1/A2/A4/A5) and it's the responsible check after two releases that changed
   `netd`'s boot path. A1 is the one that could surface a real,
   QEMU-invisible bug.
2. **Treat virtio-PCI as the gate** for any real-hardware *cluster* validation,
   and, because it also unblocks all Parallels networking, as a strong candidate
   for the next arc in its own right.

## Related

- [`testing-qemu.md`](testing-qemu.md): the QEMU dev loop and the two-node
  cluster testing that covers everything Parallels currently can't.
- [`ROADMAP.md`](../ROADMAP.md): the virtio-PCI transport sub-project (Part B step 1).
- [`xhci-keyboard-postmortem.md`](../postmortems/xhci-keyboard-postmortem.md),
  [`usb-storage-postmortem.md`](../postmortems/usb-storage-postmortem.md),
  [`filesystems-arc-postmortem.md`](../postmortems/filesystems-arc-postmortem.md): the
  real-hardware bug classes A4/A5 guard against.
