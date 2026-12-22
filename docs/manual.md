# Ouroboros manual

The one-stop reference for using Ouroboros: building it, running it,
using the shell and the `/bin` commands, logging in over SSH, **sharing
resources across a cluster of machines**, and the syscall ABI. Each section links to the
deeper reference where one exists: [`testing-qemu.md`](testing/testing-qemu.md)
for the full QEMU run/test guide (single machine *and* the two-node
cluster), [`architecture.md`](architecture.md) for how the kernel works,
[`processes.md`](processes.md) for the userland program model,
[`shell-commands.md`](shell-commands.md) for the builtin command
reference, [`ROADMAP.md`](ROADMAP.md) / [`roadmap-cluster.md`](roadmap/roadmap-cluster.md)
for what's next, and [`CHANGELOG.md`](CHANGELOG.md) with the postmortems under
`postmortems/` for the debugging history behind every design decision. To build an OS like this yourself,
[`tutorial.md`](tutorial.md) is the staged from-scratch guide.

**What Ouroboros is, in one line:** an ARM64 microkernel OS whose
filesystem, console, and network are userland servers reached over a
uniform file protocol, which is exactly what lets several machines share
their disks, processes, consoles, and even *run programs on each other*
over the network (the [cluster](#cluster-sharing-resources-across-machines)
section below).

## Prerequisites

- **Rust**: pinned by `rust-toolchain.toml` (stable channel; the
  `aarch64-unknown-uefi` and `aarch64-unknown-none` targets and the
  `llvm-tools` component install automatically on first build). No
  nightly, no `-Z build-std`.
- **QEMU**: `brew install qemu`, which also provides the aarch64 OVMF
  firmware the run targets point at.
- **macOS's `hdiutil`**: used by `make image` to build the FAT32 disk
  image.
- **Parallels Desktop** (optional, for real-hardware runs): provides
  `prl_disk_tool` (used by `make parallels-hdd`) and `prlctl` (used by
  `make test-parallels`).

## Building

```sh
make build                  # kernel only (debug profile)
make build PROFILE=release  # kernel, release profile
make shell-bin              # the default shell (userland)
make hello-bin              # the demo second program (userland)
make esp                    # stage the full ESP directory layout
```

The workspace has 62 crates: `kernel` (a UEFI application,
`aarch64-unknown-uefi`); every userland program under `programs/` (the
shell, the five servers, and the `/bin` commands, `aarch64-unknown-none`);
and the shared libraries both sides import, of which `syscall-abi` is the
one that matters most, since it is why syscall numbers can never silently
drift. Userland
programs **always build `--release`** regardless of `PROFILE`, a hard
toolchain constraint of the position-independent build, not a
preference (a debug build fails to link; see `processes.md`'s "Binary
format").

The staged ESP layout:

```
\EFI\BOOT\BOOTAA64.EFI   the kernel (UEFI auto-boots this path)
\EFI\ORBS\SH.BIN         the default shell
\EFI\ORBS\FSD.BIN        the filesystem server (task slot 2)
\EFI\ORBS\COND.BIN       the console server (slot 3)
\EFI\ORBS\NETD.BIN       the network server (slot 4)
\EFI\ORBS\ACCOUNTD.BIN   the account server (slot 5)
\EFI\ORBS\HELLO.BIN      the demo second program
\EFI\ORBS\INIT.CFG       one line: the path of the program to boot into
\bin\                    the standalone commands
\man\                    their manual pages
\etc\                    passwd, group, and the cluster identity
```

Swap the boot program by editing `INIT.CFG`: no kernel rebuild needed.
(`ORBS`, not the full project name: FAT's 8.3 short-name limit, which
the runtime FAT32 reader doesn't parse long-filename entries around.)

## Running on QEMU

The everyday commands:

```sh
make run             # fastest loop - vvfat FAT16 disk (no real filesystem)
make run-image       # boots build/esp.img - real FAT32; disk commands work
make run-image-net   # real FAT32 + a NIC - the fullest single-machine run
```

The one everyday gotcha: **`make run`'s disk is FAT16** (a QEMU vvfat
artifact), and FAT16 is the one format the filesystem server does *not*
implement (it reads FAT32, exFAT and ext2), so every disk command prints
"no filesystem mounted" there. Use **`make run-image`**
whenever you want `ls`/`cat`/`write`/`exec` to actually work. Exit QEMU
with **`Ctrl+a x`**.

That's enough to get a working shell. The **full run/test guide** (every
`make run-*` target, the exFAT/ext2/GPT test disks, the network runs, the
9P host peers, and the **two-node cluster** setup) is
[`testing-qemu.md`](testing/testing-qemu.md). You'll want it for the
[cluster](#cluster-sharing-resources-across-machines) section below.

## Running on Parallels (real hardware)

```sh
make image           # build/esp.img - raw MBR+FAT32 disk image
make parallels-hdd   # wraps it into build/esp.hdd via prl_disk_tool
```

Attach `build/esp.hdd` as the VM's **Hard Disk** device. Two confirmed traps:
Parallels rejects raw `.img` files on the Hard Disk device, and attaching the
image to the CD/DVD device *looks* like it works but doesn't (the optical driver
wants ISO9660). Also: `build/esp.hdd` stores a *pointer* to `build/esp.dmg`'s
absolute path, so the two files must stay together.

What works on real Parallels hardware today: the GOP framebuffer
console, a real USB keyboard (including Shift and Ctrl chords),
preemptive multitasking, the whole shell, **and real disk access via
a passed-through USB stick** (Parallels exposes no storage controller
this kernel can drive, but USB mass storage over the xHCI driver
works: pass a USB 3.x stick through to the VM, boot, wait a few
seconds for it to attach, and type `mount`: a FAT32-formatted stick
then serves the full disk-command surface, `exec` included; USB 2.0
sticks land on the EHCI controller instead and can't be used).

### Scripted real-hardware testing

```sh
make test-parallels CMDS="help;ls;uptime" [BOOT_WAIT=12] [VM_NAME=Ouroboros]
```

Rebuilds `build/esp.hdd`, boots the registered VM headlessly, types each
`;`-separated command via `prlctl send-key-event`, and saves a
screenshot after each into a `parallels-test-<timestamp>/` directory
(gitignored: delete it when done). Supports `>` (a held-Shift chord)
and a `CTRL-C` pseudo-command (a held-Ctrl chord, no Enter). Requires
the VM registered in Parallels with its Hard Disk pointed at this
repo's `build/esp.hdd`.

## Using the shell

Full builtin reference: [`shell-commands.md`](shell-commands.md). The
short tour (boot `make run-image` so the disk is mountable):

```
$ help                          # list the builtins
$ ls /                          # BIN/  EFI/
$ ls /bin                       # the standalone commands (see below)
$ write notes.txt hello world   # create/replace a file's contents
$ cat notes.txt
$ echo backup >> log.txt        # output redirection: > replace, >> append
$ cat log.txt | grep back | wc  # multi-stage pipelines
$ mkdir docs ; mv notes.txt docs
$ cd docs ; pwd
$ ps                            # one line per task slot: state + name
$ set PATH=/bin ; env           # a real environment; $VAR expansion
```

### Commands come from two places

- **Builtins** run inside the shell itself, a deliberately minimal set:
  `help  cd  bind  mount  unmount  erase  partition  format
  exec  exit/logout  shutdown  halt  ps  kill  fg  wait  env  set  unset  su  cpu`.
  The shell **gates each session on a login** (username + password against
  `/etc/passwd`; DEV accounts `root`/`root` and `user`/`user`), and the prompt
  shows `#` for root, `$` for a normal user. `logout` (or `exit`) ends the
  session and returns to the login prompt; `su <user>` (or `su <uid>`) lets
  **root** drop to a named user (a logged-in user can't escalate). A logged-in
  user lands in their home under **`/Users`**, and `~` expands to it
  (`cd ~`, `cat ~/notes`). See `man login`.
- **Account management** (`/bin`): `useradd <name> [-u uid] [-g group|gid]`
  (creates the account, prompts a password, makes `/Users/<name>`),
  `groupadd <name>`, and `usermod <user> [-g <group>] [-G <list>]` (primary and
  supplementary groups), all **root only**. `passwd [user]` is the exception:
  **any user may change their own password**, and must supply the current one;
  only root may set someone else's, and need not. That works because the check
  lives in a *server* (`accountd`) which asks the kernel who sent the request,
  rather than in a setuid bit on a file. See `man passwd`. `sshkeygen`
  makes the machine's SSH host key, root only: see
  [Logging in over SSH](#logging-in-over-ssh). `id` shows your
  uid/gid and groups **with names**. On ext2, file permissions are enforced
  (owner→group→other, matching a **primary or any supplementary** group; root
  bypasses; every ancestor directory's search bit is checked), so a normal user
  can write in `~` but not in `/`, and cannot read `/etc/shadow` at all. On
  FAT32/exFAT there are no modes to enforce and `login` says so at the prompt.
  Job control (`ps`/`kill`/`fg`/`wait`/`exec`), the disk-management trio
  (`erase`/`partition`/`format`: they must run when *nothing* is mounted,
  exactly when `/bin` can't be read), power control (`shutdown`/`halt`, same
  no-disk reasoning), the environment (`env`/`set`/`unset`) and
  cwd/namespace (`cd`/`bind`) that *are* the shell's state, the mount commands,
  and `cpu` (remote execution) are builtins for reasons the cluster section and
  [`shell-commands.md`](shell-commands.md) explain. Everything else lives in
  `/bin`.

- **`/bin` programs** are real standalone binaries loaded from disk, found
  on `$PATH` (default `/bin`), spawned with arguments, and reaped:
  `ls  tree  cat  cp  mv  mkdir  rmdir  touch  rm  write  writeat  chmod  chown  more` (files;
  `more`/`less` is the pager; `chmod`/`chown` change mode/owner on ext2 -
  `chmod` takes octal or symbolic modes, `chmod u+x prog`; `chown` takes
  names or ids, `chown alice:staff f`),
  `echo  pwd  uptime  clear  args  send  recv  selftest  bootid  man  printenv  id` (basics/diagnostics;
  `id` prints this session's uid/gid),
  `grep  wc  head  tail  nl  rev  uniq  sort  upper` (pipeline filters),
  `ping  resolve  fetch` (network). You type them the same way (`ls`,
  `cat x`); the shell finds `/bin/LS` on PATH (FAT is case-insensitive).
  A `/bin` command resolves relative paths against the shell's working
  directory, delivered to it at spawn.

**Usage help:** append `-?` to any command that takes arguments, builtin or
`/bin`, for a one-line usage reminder (`ls -?`, `mount -?`, `dial -?`). For a
full manual page, `man <command>` (e.g. `man ls`, `man cpu`); pipe a long one to
the pager, `man grep | more`. Pages are plain-text files under `/man` on disk.

**Wildcards & completion:** `*` and `?` in a command line expand against the
filesystem (`echo *.txt`, `cat /bin/L*`); a pattern matching nothing is left
literal. Press **Tab** to complete the last word as a filename: one match fills
it in, several extend to the common prefix and then list.

**Output redirection & pipelines** work across both:
`echo hi > f.txt` (replace), `>> f.txt` (append), and `a | b | c`
(each stage a separate program; the filters
`grep`/`wc`/`head`/`tail`/`nl`/`rev`/`uniq`/`sort`/`upper` are built to chain).
A single **builtin** may sit at any pipeline position, `a | b > file`
redirects the pipeline's output, and `grep` takes `-i`/`-v`/`-n`.
See [`shell-commands.md`](shell-commands.md).

### Spawning, job control, and IPC demos

```
$ exec /bin/LS /             # exec spawns a program explicitly (like typing it)
$ exec /EFI/ORBS/SH.BIN      # spawn a second shell...
$ fg 5                       # ...and hand it the keyboard (a nested session)
$ exit                       # (in the nested shell) hand it back
$ kill 5                     # destroy a task
$ exec /EFI/ORBS/PONG.BIN    # the IPC echo-server demo...
$ send 5 hello ; recv        # ...send it a message and read its echo
```

Job-control notes: one task owns the keyboard at a time (`fg` moves it;
when the owner dies it returns to the task that held it when `fg` handed it
over, so a nested shell gets it back from its own commands, and to the boot
shell if that task is gone; **Ctrl+C** terminates a foreground *command* the
owner is blocked waiting on, but merely **detaches** a nested shell handed the
keyboard with `fg` (the keyboard reverts to its parent, the shell survives with
its login and cwd, and `fg` resumes it), and the boot shell ignores it).
**Ctrl+\** does the same in every case, and is the way out of a program that
reads Ctrl+C as a key (raw keyboard mode, `kbd_mode`, syscall 70: an editor
that binds ^C). An
exited task holds its slot as a zombie until `wait`ed (`ps` shows it); `kill`
reaps immediately. Ctrl+C (or Ctrl+\) also interrupts a stuck `wait` in the boot shell; in
a nested shell it detaches that shell to its parent (the wait keeps running;
`kill` it from the parent, or `fg` back).

### Disks and mounts

```
$ mount                      # show what's mounted (format, partition, capacity)
$ mount -a                   # mount the kernel's block device (or rescan USB)
$ mount 1 /mnt/f             # mount the disk's 2nd partition at /mnt/f (multi-mount)
$ mount -p /proc             # the process table as files (see the cluster section)
$ mount -n /net              # this machine's network identity (ip, mac)
$ mount -c /dev/cons         # the console as a writable file
$ bind /work /EFI/ORBS       # /work now resolves to /EFI/ORBS, for this shell
$ unmount                    # drop the mounted filesystem
```

Every mount/`bind` changes **only this shell's** namespace (and the
commands it spawns inherit it), a per-task view, never a global one.
Preparing a blank disk from inside the guest: `erase disk`, then
`partition fat32` (or `exfat`/`ext2`), then `format fat32`, then
`mount -a`. `mount -r`, and remote `/proc`/`/net`/`/dev/cons`, are the
[cluster](#cluster-sharing-resources-across-machines) section.

## Logging in over SSH

`sshd`, the SSH server, serves port 22 from every boot, so a machine with
a network can be reached from the Mac's own `ssh` with no serial cable:
a command, or a shell with `ssh -t`. It needs two things, both made on
the machine as root, and a root filesystem with owners and modes (ext2),
since a key on FAT32 or exFAT is readable and writable by anyone:

First the host key, once a machine, then the user's key, the line from
the Mac's `~/.ssh/id_ed25519.pub` (the shell has no comments, so type
each line as it stands):

```
# sshkeygen
sshkeygen: ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA...
sshkeygen: sshd: listening on 22
# mkdir /Users/user/.ssh
# write /Users/user/.ssh/authorized_keys ssh-ed25519 AAAA... me@mac
# chown user:user /Users/user/.ssh ; chmod 700 /Users/user/.ssh
# chown user:user /Users/user/.ssh/authorized_keys
# chmod 600 /Users/user/.ssh/authorized_keys
```

`sshkeygen` writes `/etc/ssh/host_ed25519`, root's alone, and prints its
public line after `sshkeygen: `, which is not part of it: on the Mac, put
the line from `ssh-ed25519` on in `~/.ssh/known_hosts` after the
machine's address (`192.168.77.2 ssh-ed25519 AAAA...`). The same line is
in `/etc/ssh/host_ed25519.pub`, and `sshkeygen show` prints it again. It refuses where the boot has no random generator
(Parallels), where `/etc` has no modes, and over an existing key unless
given `-f`, since a new key makes every client that knows the machine
refuse it. A user's `authorized_keys` takes OpenSSH's lines as they are,
`ssh-ed25519` keys only, and is honoured only if it, `.ssh` and the home
are each the user's or root's and writable by no one else; `sshd` says
on the console why it refused one. Then, from the Mac:

```
$ ssh user@192.168.77.2 ls /             # one command, its output and exit status
$ ssh -t user@192.168.77.2               # a shell, already logged in
```

With `-t` the session gets a terminal of its own in the kernel, beside the
console, and `sh -l` on it: a line, a pipeline, `more`, `edit` and Ctrl-C
work as at the console, and the window's size follows the Mac's (`cwinsz`
shows it). `logout` ends the shell and the session; a session that ends
with programs still running on its terminal ends them, and the console
says so. Two sessions run at once, and a third is told "too many
connections". A client quiet for 60 s is sent a keepalive, and one that
answers none of three is closed. OpenSSH warns that the key exchange is
not post-quantum: it is `curve25519-sha256`, with `ssh-ed25519` host and
user keys and `chacha20-poly1305@openssh.com`, one of each. Not there:
passwords, `scp`, `sftp` and port forwarding. `man sshd` and
`man sshkeygen` have the detail, [`testing-pi4.md`](testing/testing-pi4.md)
the board's run, and on QEMU `make test-ssh` and `make test-ssh-shell`
run the Mac's `ssh` against a guest with its port forwarded.

## Cluster: sharing resources across machines

This is what Ouroboros is ultimately about: **several machines sharing
their resources as one system**: one machine reads another's disk,
inspects its processes, writes its screen, or *runs a program on it*, over
a from-scratch 9P-style protocol carried on the network. It's the Plan 9
model: *"remote" is just the same file protocol over TCP instead of local
IPC*, so the commands you already know (`ls`, `cat`, `mkdir`, `cpu`) work
across machines with no new syntax. Only *where a path points* changes.

**Trust, stated plainly:** every machine has its **own Ed25519 keypair**, and
authorizes its peers **by public key**, the `known_hosts`/`authorized_keys`
model, not a shared password. The private half lives in `/etc/cluster/id`
(mode 0600); the peers this machine will talk to are listed one per line in
`/etc/cluster/authorized`, each line naming a peer, its address and its public
key. Every request is signed, and so is every reply, so the exchange is
**mutually authenticated**: a client checks the reply against the key it
expects *for the address it dialled*, not against any key it happens to
authorize.

**A held session is keyed** (since v0.21.0). A C program's open file on a
remote mount rides one held connection, a *session*, for its whole life, and
signing every message on it was the largest single cost of each read. So the
first request on a session also carries a fresh X25519 key, the far side answers
with its own inside its signed reply, and both derive a pair of session keys.
Every later message on that connection carries an HMAC tag and a sequence number
instead of a signature: the same integrity, about a seventeenth of the crypto
cost, and a captured message cannot be replayed on it, since its sequence number
is spent. An older node that does not key answers the first request with no key,
and the session simply stays signed; a mixed cluster works. A node whose boot
counter could not be persisted (`/bin/bootid` says so) keys nothing. One-shot
requests (a shell `cat` over a mount, `cpu`) are still signed one by one.

This replaced a **shared** secret (`\CLUSTER.KEY`, v0.10.0–v0.15.0). The
difference that matters is **revocation**: with one secret every member was
interchangeable and removing one meant re-keying all of them, whereas now you
delete a line. It is still **integrity, not secrecy**: bytes cross the wire in
cleartext.

Fail-closed in both directions: a machine with no `/etc/cluster/id` cannot sign,
so its export is **closed** and it can make no remote requests; a machine with
no authorized peers serves nobody. A `\NOEXEC` flag file is the one other knob:
the machine shares its disk but refuses remote `cpu` execution.

**Who is asking, not just which machine** (since 2026-08-31). Each request also
carries the **name** of the user making it, inside the signature so it cannot
be altered by anyone without the machine's private key. The far side resolves that name through **its own**
`/etc/passwd` and applies its own permissions to it, refusing a name it does not
know, so an unprivileged user reading a remote mount gets exactly what that
account may read there, and `cpu` runs the command as that user rather than as
root. Two consequences worth knowing:

- **Both machines need an `/etc/passwd`**, and an account is matched by *name*:
  the same person should have the same username on both, though the uid numbers
  need not match (that is why the name travels rather than the number).
- **Supplementary groups do not cross.** A remote caller is judged on its uid and
  primary group only, so a file reachable *only* through a supplementary group is
  refused remotely and allowed locally.

**Per-user keys: a user is vouched for by their own password.** On its own,
the machine's signature lets a machine the cluster authorizes claim any user
who has an account on the exporting machine. Two rules narrow that:

- **Root squash.** A claim that resolves to uid 0 or gid 0 on the exporting
  machine is refused unless that machine's `authorized` line for the peer ends
  with `root`, or root is registered there (below) and the request carries
  root's own credential.
- **Registered users need their own credential.** Every user has a cluster
  key, derived from their password and the cluster's **realm**. When they log
  in, `login` derives it and hands it to `netd`, which holds it until they log
  out. While it is held, their requests carry a second signature, made with
  that key. An export that lists the user in `/etc/cluster/users` serves them
  only with that signature. So a compromised machine can act as a registered
  user only while that user is logged in on it, and at rest it has nothing to
  steal but public keys and slow password hashes. A held connection opened
  with the credential closes when the user logs out, and their programs
  still running there are refused from then on.

A user with **no** line in `/etc/cluster/users` is served on the machine's
word, as before: registering a user at an export is what turns the check on
for them there, so a mixed cluster works and nothing has to change at once.
A `cpu` run is the one delegation: while machine B runs a command for you
from A, A serves B's `/host` reads as you until the run ends (never as root
without the `root` flag). A run sent with your credential, which is every
run you start while logged in on a machine with a realm, is also ended on A
when your last login there goes, as your held connections are: you get the
output so far and a line saying why, and B ends the command when it sees
the connection close. (A caller that vanishes without closing, a machine
powered off mid-run, is not noticed: its command runs to its own end.) A run sent without one (no
realm on A, or root's `su` to you) lasts until it ends.

**Strong passwords are part of the cluster's model now.** A credential is a
signature by a password-derived key, sent in cleartext. Anyone who captures
one, anywhere it crosses, can test password guesses offline. The derivation
is deliberately slow (about a second a guess on the QEMU guest) and the
realm, unique to your cluster, stops a dictionary precomputed for one
cluster serving another, but a weak password still falls. What a guessed
password gives an outsider is your console login on machines where you use
it, and to a compromised machine it gives your cluster identity. So choose a
password nobody will guess, and use a realm of your own (`clusterkey realm
new`), never the dev images' public `ouroboros-dev`.

A user who logs in **on** a compromised machine is exposed: it sees the
password as it is typed. No design without a trusted terminal can prevent
that. The cluster also assumes a **trusted LAN** for the parts still
deferred: a passive sniffer reads your files and can replay an observed
one-shot request, and encryption and replay protection for one-shot
requests are gated behind a "leaving a trusted network" trigger on the
roadmap. Don't expose an Ouroboros export to a genuinely hostile network
yet.

**The built-in HTTP server is anonymous, and unprivileged.** `netd` also serves
the disk over plain HTTP on port 80 (`make run-image-server`), which has no user
model at all, so it reads files as **`nobody`**, never as root: world-readable
files are served, anything else gets **403 Forbidden**. On FAT32/exFAT, which
record no mode, everything remains readable. Do not treat that server as a
private one: it requires no key and no account.

**Config files (both optional, on the boot disk root), read by `netd` at boot:**

| File | Effect |
| --- | --- |
| `/etc/cluster/id` | This machine's **private** key (0600, 64 hex chars). Absent ⇒ it can neither serve nor make remote requests. Generate with `clusterkey new`. |
| `/etc/cluster/id.pub` | The public half, for pasting into a peer's `authorized`. `clusterkey` with no arguments prints it. |
| `/etc/cluster/authorized` | The peers this machine accepts, one per line: `<name> <ipv4> <pubkey-hex> [root]`. A trailing `root` trusts that peer to act as root (uid or gid 0) here; without it the peer is refused as root and served as anyone else. Absent or empty ⇒ the export serves nobody. Comment a line out (or delete it) to **revoke** that peer. |
| `/etc/cluster/realm` | The cluster's **realm**, one word of at most 32 bytes, the same on every node and unique to the cluster: half the salt every user key is derived with. `clusterkey realm new` generates one (refusing without entropy); copy it to the other nodes. Absent ⇒ this node derives no user keys, and local login is unaffected. The dev images stage the public `ouroboros-dev`. |
| (held keys) | On a node with a realm, **`login` derives the user's cluster key** from the password (about a second on the QEMU guest, on top of the password check's second) and hands it to `netd`, which holds it until **logout** and signs that user's requests with it; a killed login's key is not used from the moment its shell is gone, and leaves the table within one pass of `netd`'s loop. `clusterkey held` (root) lists whose keys are held, never the keys. No realm, no key, and login is otherwise unchanged. |
| `/etc/cluster/users` | The **user-key registry** (0600): `<name> <pubkey-hex>` per user whose remote claims need their own credential here. Absent or without a user's line ⇒ that user is served on the machine's word. `clusterkey user <name>` prints the line from the user's password, and `useradd` and `passwd` for the password they set; put it on every export that should require it. A password change changes the key, so the line must be replaced everywhere it is listed, and the user is refused there until it is. A line that cannot be read refuses that user rather than serving them unchecked. The dev images register `user`. |
| `\NOEXEC` | Presence-only flag: authenticated peers may still `mount -r` the disk, but every `cpu` (remote-exec) is refused. |

In the QEMU images a dev identity is staged automatically
(`scripts/mkclusterkeys.py`, selected by the Makefile's `CLUSTER_NODE`), so the
two-VM targets authenticate out of the box. The dev `authorized` also lists
`intruder`, a test identity no machine holds, which the impersonation gate
signs as (`docs/testing/testing-qemu.md`). On a real machine: run
`clusterkey new` on each, `clusterkey line <name> <ip>` on one to print the line
the other should hold, and paste it into that machine's
`/etc/cluster/authorized`. `clusterkey peers` lists what a machine currently
accepts and flags a line that cannot work. Key generation **refuses without real
entropy** rather than producing a guessable identity. See
[`testing-qemu.md`](testing/testing-qemu.md) for which platforms have it.

For per-user keys, run `clusterkey realm new` on one machine and copy its
`/etc/cluster/realm` to every other. A user's line then comes from
`clusterkey user <name>`, which asks for the password twice and prints the
line alone (so `clusterkey user ann >> /etc/cluster/users` writes it); the
user runs it and hands the line over, so nobody's password has to be reset.
`useradd` and `passwd` print the line for the password they set, such as

```
useradd: to require this user's own key at an export, add this line to
  /etc/cluster/users there:
ann 3f5c...e21a
```

Either way the line goes into `/etc/cluster/users` on every export that
should require it. A new realm changes every user's key, so every line is
made again. Without a realm, a machine derives no keys and its users are
served on the machine's word everywhere.

### Setting up two machines

Any two Ouroboros machines on the same network can do this. The dev setup
is two QEMU guests on a shared virtual link: **see
[`testing-qemu.md`](testing/testing-qemu.md) §5** for the exact commands
(`make run-image-2vm-a` in one terminal, `make run-image-2vm-b` in
another). In that setup machine **A is 10.0.2.10** and **B is 10.0.2.11**;
each `netd` runs a 9P **export** on TCP port **564** automatically, so every
machine is ready to share the moment it boots. A machine reads its own
address with `mount -n /net ; cat /net/ip`.

Everything below is typed at one machine's shell and reaches the other over
the network. The examples run on **machine B**, reaching **machine A**
(`10.0.2.10`).

### Sharing a disk: `mount -r`

Mount another machine's exported filesystem into your namespace, then read
(and write) it like any local path:

```
$ mount -r 10.0.2.10:564 /mnt/a     # bind A's export at /mnt/a (both machines need keys)
$ ls /mnt/a                         # A's disk root
$ cat /mnt/a/EFI/ORBS/INIT.CFG      # read a file on A
$ mkdir /mnt/a/reports              # create on A's disk
$ write /mnt/a/reports/note.txt hi  # write to A's disk
$ cp /BIN/LS /mnt/a/ls.copy         # stream a local file onto A (chunked)
```

The mount is **per-shell** and inherited by spawned commands. Read/write
both work (single-writer: one machine writes a given tree at a time, by
convention, no distributed lock yet). If A disconnects, the next operation
on `/mnt/a` fails cleanly rather than hanging.

### Another machine's processes: remote `/proc`

`/proc` is a synthetic view of a machine's task table as files. Mount your
own with `mount -p /proc`; read *another* machine's straight off its remote
mount (no bind needed: `netd`'s export serves `/proc` too):

```
$ mount -p /proc                    # your own process table
$ ls /proc                          # cpus log 0/ 1/ 2/ ... the two files, one dir per task slot
$ cat /proc/cpus                    # how many cores take tasks (4 on a four-core machine)
$ cat /proc/log                     # root only: the boot log, everything the console showed since the kernel's first line
$ cat /proc/2/state                 # runnable | blocked | zombie | unused
$ cat /proc/6/core                  # the core executing task 6 right now, or none
$ cat /proc/4/stackfree             # root only: the bytes of its stack task 4 has never written, or none
$ ls /mnt/a/proc                    # MACHINE A's task slots
$ cat /mnt/a/proc/2/state           # A's filesystem-server state
```

The boot log is also kept on the disk, where the root has a `/var/log`
directory (a disk staged by `make bootstick` or built by `make disk` has one): `fsd` copies it to
`/var/log/boot.<N>`, `N` the boot's number (`bootid`), about every two
seconds while there is new output, and keeps the last eight boots' files.
A board that hangs or loses power leaves its log there, a few seconds short
at most, for the next boot to read. The root is ext2, which macOS does not
mount: on a Mac the card's file is read with e2fsprogs' `debugfs`
(`debugfs -R "dump /var/log/boot.52 boot.52" /dev/diskNs2`, the card's
second partition). The files are root's and 0600.

### Writing another machine's screen: remote `/dev/cons`

`/dev/cons` is the console as a **writable** file. Write to your own with
`mount -c /dev/cons`; write *another* machine's screen over its remote
mount:

```
$ mount -c /dev/cons                # your console as a file
$ echo hello > /dev/cons            # ...prints on this screen
$ write /mnt/a/dev/cons "ping from B"   # prints on MACHINE A's screen
```

### Another machine's network identity: remote `/net`

`/net` exposes a machine's IPv4 and MAC as read-only files:

```
$ mount -n /net ; cat /net/ip       # your own address (e.g. 10.0.2.11)
$ cat /mnt/a/net/ip                 # MACHINE A's address -> 10.0.2.10
$ cat /mnt/a/net/mac                # MACHINE A's MAC
```

### Running a program on another machine: `cpu`

`cpu <host:port> <command>` runs `<command>` on the remote machine's CPU and
streams its output back to you, and, crucially, the command reads **your**
files, through your namespace **imported at `/host`**. That's the Plan 9
`cpu` model: ship the computation to another machine while its data stays
yours.

```
$ cpu 10.0.2.10:564 ls /            # run `ls` ON machine A; see A's disk root
$ cpu 10.0.2.10:564 uptime          # run `uptime` on A; A's uptime
$ cpu 10.0.2.10:564 ls /host        # /host is THIS machine (the caller) — YOUR root
$ write local.txt hi
$ cpu 10.0.2.10:564 cat /host/local.txt   # cat runs on A, but reads YOUR local.txt
```

So within one remote command, **`/`** is the machine it runs on and
**`/host`** is the machine you launched it from. `cpu B ls /` shows B's
disk; `cpu B ls /host` shows yours. The command's `/bin` program is loaded
from the remote's disk, so both machines should have the same `/bin`.
(Output up to ~2 KB comes back whole: the shell pulls it in chunks; larger
output is still bounded, with truly unbounded streaming a documented later
refinement. The imported namespace covers filesystem access, not the remote's
`/proc`/`/net` unless you reach them under `/host`.)

### Dialing out of another machine's network: `/net/tcp`

A machine can open a TCP connection **out of another machine's NIC**: use A's
network to reach the outside. It's exposed as Plan 9's `/net/tcp` connection
files: read `clone` for a connection number, write `connect <ip>!<port>` to its
`ctl`, then read/write its `data`. The `dial` command drives the whole sequence:

```
$ mount -n /net                              # bind THIS machine's /net
$ dial /net 93.184.216.34 80 GET / HTTP/1.0  # dial out of OUR nic
$ mount -r 10.0.2.10:564 /mnt/a              # mount machine A's export
$ dial /mnt/a/net 93.184.216.34 80 GET / HTTP/1.0   # dial out of A's nic
```

The only thing that changes is the base path: `/net` is your network,
`/mnt/a/net` is A's, so the last line reaches the web *through A's connection*,
authenticated by the same machine keypair as any export access. Unlike `cpu A fetch`
(which runs a program on A), `dial` gives you a raw connection you drive
yourself, with no matching program needed on A. Scoped to a TCP client
(stop-and-wait, small transactions); UDP is later work.

### Accepting connections on another machine's network: `/net/tcp` dial-in

The mirror of `dial`: **accept inbound** connections on another machine's network
presence. `announce` a port, then `listen` hands out each accepted connection; a
client that connects to that machine's address is answered by the program that
announced. A port is one listener's: `netd` refuses a port another program
already listens on, its own 80 (HTTP) and 564 (the 9P export), and any port
below 1024 unless the caller is root, as on Unix. The `serve` command drives it
(announce, accept one, respond, close):

```
$ mount -n /net                 # bind THIS machine's /net
$ serve /net 9000 hi there      # answer clients that connect to US on :9000
$ mount -r 10.0.2.10:564 /mnt/a # mount machine A's export
$ serve /mnt/a/net 9000 hi there   # answer clients that connect to A on :9000
```

The last line makes a program *here* answer clients that connect to **machine A's
address**. A lends its ingress, this machine owns the service. It's the inverse
of `cpu A <server>` (which runs the server on A): here the server's state lives
where `serve` runs. Scoped to a small fan-out (a listener plus a couple of
concurrent connections), TCP only; a persistent multi-client server loop is a
straightforward extension of `serve`.

### Under the hood (pointers)

Every machine's `netd` is both a client and a 9P **export gateway**; paths
resolve through a per-task **namespace** whose bindings can point at a local
`fsd` mount, the console, `/net`, or a **remote** endpoint. The full design
and its build history: [`roadmap-cluster.md`](roadmap/roadmap-cluster.md) and the
per-phase design docs (`roadmap-cluster-phase{1,2,3,4}.md`), with the bug
retrospectives in `cluster-distributed-postmortem.md` and
`cluster-phase0-postmortem.md`.

## Syscall ABI

Full, current per-syscall detail: [`architecture.md`](architecture.md)'s
syscall table; the authoritative constants live in
`syscall-abi/src/lib.rs` and `ninep-abi/src/lib.rs`, imported by both the
kernel and every userland program. (The table below covers the core
syscalls; the filesystem protocol has since moved to the uniform
`ninep-abi` verb set (`NP_READDIR`/`NP_READ`/`NP_WRITE`/…) and the
network/cluster ops to the `NETOP_*` protocol, both documented in those
crates.)

**Calling convention** (Linux-shaped, not Linux-compatible): syscall
number in `x8`, up to four arguments in `x0`–`x3`, return value in
`x0`, via `svc #0`. Pointer/length arguments are bounded per buffer and
longer buffers are rejected, not truncated. **512** (`MAX_USER_LEN`) is
the default bound, not a universal one: the message syscalls take 768
(`MSG_MAX_LEN`), and each staging call is bounded by its own published
maximum instead (argv 512, cwd 128, namespace 256, environment 2048). An
out buffer for reading one of those stores back is the exception: no
capacity is too large, since the copy is at most one entry. Every buffer
must also lie inside the caller's own loaded region (for such a read, the
bytes it copies), which is the check that carries the safety. Reading 512 as
universal is what once left `ENV_STAGE`'s own 2048 limit unenforced.

**Error convention:** all failure codes live in a reserved top band of
`u64`: **any return value `>= FS_ERR_MIN` (`u64::MAX - 48`, and it moves
down each time a code is reserved - check `syscall-abi`, never this
sentence) is an error**; everything below is a real result (byte counts, sizes, exit
statuses). `NO_FS` (`MAX-1`) means no filesystem is mounted this boot.

| # | Name | Arguments | Purpose |
|---|---|---|---|
| 0 | `print` | value | Demo: log a value through the kernel console |
| 1 | `double` | value | Demo: returns `value * 2` |
| 2 | `report` | task id | Demo: per-task counter |
| 3 | `try_read_char` | none | Non-blocking read; `NO_CHAR` if nothing waiting or the caller does not own the keyboard |
| 4 | `putc` | byte | Console byte write (a bare `\n` goes out as `\r\n`) |
| 5 | *(gap)* | | *Deliberate gap (removed `shell_input`; ABI stability over density)* |
| 6 | `get_ticks` | none | Preemption tick count since boot |
| 7–14 | *(gap)* | | *Deliberate gaps: the old `fs_*` syscalls: the filesystem lives in userland now (the fsd server); their contracts survive as the `FSOP_*` request protocol below* |
| 15 | `read_char` | none | Blocking read: the task is suspended until a byte arrives and it owns the keyboard |
| 16 | `spawn` | staged total len | Start a program image previously fed in via `spawn_stage` as a new task alongside the caller; returns the new task's slot index. Only the task that staged may spawn, and the staging is released whatever the answer (a total of 0 is how a stager gives up: refused as empty, released) |
| 17 | `exit` | code | Destroy the calling task; status kept (masked to 0–255) until `wait`ed. Slots 0–6 (the shell, idle, and the five servers) refused (`EXIT_DENIED`) |
| 18 | `task_state` | index | `UNUSED`/`RUNNABLE`/`BLOCKED`/`ZOMBIE`, or `TASK_STATE_INVALID` past the last slot |
| 19 | `kill` | index | Destroy another task (reaps immediately). The permanent slots (below the first spawnable one) refused with `TASK_ERR_PROTECTED`, the caller's own slot with `TASK_ERR_SELF` |
| 80 | `kill_id` | packed task identity | `kill` of the task that identity names and of no other (a slot outlives its occupant); collects one that has already exited, without blocking |
| 20 | `fg` | index, foreground | Hand keyboard ownership to a task, **caller must currently own the keyboard** (`foreground` = 1 for a command the caller waits on, 0 for a `fg`-handed session) (on the owner's death it reverts to the task that held it when `fg` handed it over, if still alive, else to task 0; Ctrl+C terminates a foreground command its parent is waiting on, but detaches a `fg`-handed session back to that parent without killing it) |
| 21 | `wait` | index | Block until the task dies; returns its status (0–255), `TASK_KILLED_STATUS` (0x100), or `WAIT_INTERRUPTED` (Ctrl+C, for the boot shell only: it is the one keyboard owner Ctrl+C never terminates); refused with `TASK_ERR_PROTECTED` (a permanent slot) or `TASK_ERR_SELF`. Collecting the status reaps the slot |
| 22 | `mount` | replace flag | Rescan the USB ports and install a storage device as the kernel's block device (`0`, `MOUNT_ALREADY`, `MOUNT_NO_DEVICE`, or `BLOCK_ERR_DENIED` for any caller but the filesystem server): the device half, which the server's `FSOP_MOUNT` asks for itself when the disk it holds has no filesystem |
| 23 | `msg_send` | dest, buf ptr/len | IPC: deliver a message (up to `MSG_MAX_LEN`, 768 bytes), straight into a matching blocked receiver's buffer (direct delivery), or into the task's bounded mailbox. Zero length is legal: the pipeline end-of-stream marker |
| 24 | `msg_recv` | buf ptr/len | Block until a message arrives; returns `(sender << 32) \| len`, or `RECV_INTERRUPTED` on Ctrl+C |
| 25 | `msg_try_recv` | buf ptr/len | Non-blocking receive; `NO_MSG` when empty |
| 26 | `block_info` | none | Block-device capacity in sectors, **task 2 (the fsd server) only**, like all three `block_*` syscalls |
| 27 | `block_read` | LBA, buf ptr | Read one 512-byte sector (fsd only) |
| 28 | `block_write` | LBA, buf ptr | Write one 512-byte sector (fsd only); `BLOCK_ERR_PROTECTED` for a sector the device never writes |
| 79 | `block_protected` | first LBA, sector count | Whether the device would decline a write to one of those sectors (an SD card's firmware partition, or a card switched to read-only), **task 2 (the fsd server) only**: so `fsd` mounts such a partition read-only and says why |
| 77 | `block_boot_start` | none | The start LBA of the partition the system booted from, when the installed disk is that disk (else 0), **task 2 (the fsd server) only**: so `fsd` mounts the root beside the ESP rather than the ESP |
| 81 | `log_read` | offset, buf ptr/len, info ptr | Read the boot log, everything the console was given since the kernel's first line, from an absolute offset (fsd only, which serves it as `/proc/log`); `LOG_OVERWRITTEN` for bytes the ring no longer holds, with where to read on from in `info` |
| 29 | `msg_call` | dest, req ptr/len, reply ptr | Synchronous request/response: send + block for a reply *from `dest` specifically*; sub-tick round trips via direct delivery. Reply buffer is a fixed `MSG_MAX_LEN` (768) bytes. The server answers with `msg_reply` (73) to the call `sender_call` (74) names, so a late answer to a call cut short by Ctrl+C goes nowhere |
| 30 | `spawn_stage` | offset, chunk ptr/len | Feed one chunk of a program image into the kernel's staging buffer (`SPAWN_STAGING_SIZE`) for `spawn`. The first staging call claims the staging for the caller; another task's staging call answers `SPAWN_ERR_STAGING_BUSY` until the owner spawns or ends (since 2026-10-11). Chunks go in order: one that starts neither at 0 nor where the caller's last ended is `SPAWN_ERROR` and claims nothing, and one at 0 starts the spawn over, dropping any argv, cwd or env staged before it (since 2026-10-16) |

**File operations** are `FSOP_*` requests to the filesystem server
(task 2), sent via `msg_call`: a 56-byte message (op + six LE u64
args, pointers into your own buffers), one u64 reply with the old
syscalls' exact return semantics. Ops: `LIST_DIR`, `READ_FILE`,
`READ_AT` (windowed read at an offset), `WRITE_FILE`, `MKDIR`,
`RMDIR`, `TOUCH`, `RM`, `MV`, `MOUNT`. The shell's `fs_call` wrapper
(`shell/src/main.rs`) is the reference client.

Filesystem failures return a specific `FS_ERR_*` code (`NOT_FOUND`,
`NOT_A_FILE`, `NOT_A_DIRECTORY`, `INVALID_NAME`, `ALREADY_EXISTS`,
`NOT_EMPTY`, `IS_ROOT`, `DISK_FULL`, `IO`); `spawn` adds
`SPAWN_ERR_BAD_ELF`/`SPAWN_ERR_TOO_LARGE`/`SPAWN_ERR_IMAGE_TOO_LARGE`/
`SPAWN_ERR_NO_FREE_SLOT`/`SPAWN_ERR_NO_MEMORY`; the task syscalls add `TASK_ERR_NO_SUCH_TASK`/`TASK_ERR_PROTECTED`/`TASK_ERR_SELF`;
the block syscalls add `BLOCK_ERR_NO_DEVICE`/`BLOCK_ERR_IO`/
`BLOCK_ERR_DENIED`/`BLOCK_ERR_PROTECTED`.

## Writing your own program

The full guide is [`processes.md`](processes.md); `hello/` is the
working ~70-line template. The essentials: `#![no_std]`/`#![no_main]`,
`_start` placed first in `.text` via `.text.start`, syscalls via inline
`svc #0`, **release builds only**, and **no static mutable state**
(the linker script asserts `.data`/`.bss` empty: keep state in
`main`'s stack frame). Stage the stripped ELF on the ESP and either
point `INIT.CFG` at it (boot into it) or `exec` it from the shell.
