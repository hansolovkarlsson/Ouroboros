# SSH, to reach a board remotely: the plan

*Asked by Hans on 2026-12-14 ("then SSH"), as Pi item 5 in `ROADMAP.md`.
This is the plan for that item. It opens with the decisions Hans has to
make, since four of them change what gets built, and each has a
recommendation. The steps after them assume the recommendations.*

**Status: planned 2026-12-16. Hans settled D1 to D8 as recommended the
same day ("I like the plan and recommended decisions"). Step 0 was read
the same day. Its finding, that a spawn's memory has no floor, was fixed
the same day, by Hans's choice to fix it first ("fixing it now is
probably the best approach"). Step 1, the `chachapoly` crate, was built
the same day (#535), and step 2, the kernel's generator, after it. Step 3,
the protocol engine, was built on 2026-12-17, and step 4, `sshd` on QEMU,
the same day. Step 5, `sshd` supervised, was built on 2026-12-18. Step 6,
capacity and keepalive, was built on 2026-12-19 after the mailbox plan
([`roadmap-mailbox.md`](roadmap-mailbox.md)) that Hans put first (#543).
Its step 6b, the slow call (S4), was deferred on 2026-12-20, its case not
reachable on the tree. Step 7, terminals in the kernel, was planned and
built on QEMU on 2026-12-20 ([`roadmap-terminals.md`](roadmap-terminals.md),
7a to 7f): `ssh -t` gets a shell on a terminal of the session's own.
Step 8, the board, was run on board A on 2026-12-21, and step 9, the
records, was written the same day. The arc is finished; what it leaves
is under "What it leaves for later", and its two findings from the
board are in `ROADMAP.md`'s follow-ups.**

## Decisions for Hans

**D1. Where SSH lives: a server of its own, `sshd`, beside `netd`.**
*Recommended.* `sshd` is a program that listens through the `/net/tcp`
dial-in files, as `serve` does, and holds all of SSH: the crypto, the
protocol and the sessions. `netd` keeps doing TCP and nothing more. Why:
- `netd` is already the largest program on the system.
- A defect in SSH, the code that faces the open network, then crashes
  only `sshd`, not the network.
- The dial-in path has the window and the persist timer as of #530.
  `netd`'s server engine (`TcpConn`) still resets a reader that pauses
  for 30 s (an open item on `ROADMAP.md`).

*Alternative:* SSH inside `netd`, like the HTTP server and the 9P
export. It would get the boot entropy for free (D3), but it would be on
the older engine, and every SSH defect would also be a `netd` defect.

**D2. How `sshd` starts and comes back: a supervised server in a new
protected slot.** *Recommended.* `SSHD.BIN` is loaded from the ESP like
`ACCOUNTD.BIN`, in slot 6, and the supervisor restarts it from its boot
image. It gets a restart rig like `make test-accountd-restart`.
- A board is reached over the network precisely because nobody is at
  it. An `sshd` that has to be typed in at the console, or that stays
  dead after a fault, defeats the item.
- `project-restartability-is-the-point` already treats a server that
  cannot restart as a priority defect.

The cost is one slot out of `NUM_TASKS` (11 today: shell, idle, four
servers, five spawnable). The recommendation raises `NUM_TASKS` so the
spawnable count does not fall, and step 0 reads what a slot costs first.
*Alternative:* an ordinary program started by hand. That needs no
kernel change, but it is not there after a reboot.

**D3. Randomness: a generator in the kernel, seeded from the boot
entropy, and `sshd` refuses to start without one.** *Recommended.* SSH
needs a fresh secret on every connection: the server's ephemeral X25519
key. If that secret can be guessed, the session can be read. Today:
- The only good source on the Pi is the firmware's 32 bytes of boot
  entropy (`EFI_RNG_PROTOCOL`, logged by `bootid.rs`).
- Only `netd` may read those bytes (`BOOT_ID_ENTROPY` is gated on
  `CAP_NET`), because they feed its session keys.
- `RANDOM` answers only where QEMU has a virtio-rng.

The recommendation is a ChaCha20 generator in the kernel:
- Seeded from the boot entropy, with virtio-rng mixed in where there is
  one.
- Keyed forward on every call, so a later read of its state does not
  reveal an earlier output.
- `RANDOM` answers from it for every task. The seed never leaves the
  kernel, so `netd` and `sshd` are not handed each other's secrets.
- With 0 bytes of entropy (Parallels), `RANDOM` stays
  `RANDOM_UNAVAILABLE` and `sshd` logs why and does not listen. That
  costs nothing on Parallels, which has no networking anyway.

The ChaCha20 is the one D4 needs, so it is built once.

*Alternatives:*
- Give `sshd` `BOOT_ID_ENTROPY` too. That is smaller, but two servers
  then derive from the same 32 bytes, and each must be trusted to keep
  the other's secrets.
- Put D1's server inside `netd`.

**D4. The algorithms: one of each, the ones OpenSSH prefers.**
*Recommended:*
- **Key exchange:** `curve25519-sha256`, with its older name
  `curve25519-sha256@libssh.org`.
- **Host key:** `ssh-ed25519`.
- **Cipher:** `chacha20-poly1305@openssh.com`, which carries its own
  MAC.
- **Compression:** none.
- **Strict key exchange** (`kex-strict-s-v00@openssh.com`) from the first
  version. This is the fix for Terrapin (CVE-2023-48795): sequence numbers
  reset at each NEWKEYS, and an unexpected message during the exchange
  ends the connection.
- **Rekeying:** a KEXINIT from the client is answered at any point in
  the session, so a long session is not dropped when the client rekeys.

Only ChaCha20 and Poly1305 are new; everything else is in the `ed25519`
and `accounts` crates. They go in a new pure crate, `chachapoly`, with
the RFC 8439 test vectors. N9 (TLS) needs the same pair, and the plan
says SSH builds it first.

*Alternative:* add AES-GCM for clients that disable ChaCha20. OpenSSH
does not, and that would mean twice the cipher code.

**D5. Who may log in: by key only, from `~/.ssh/authorized_keys`.**
*Recommended:*
- Only `publickey` authentication, with `ssh-ed25519` keys.
- Keys are read from the user's home, `/Users/<name>/.ssh/authorized_keys`,
  in OpenSSH's line format, so a key pasted from the Mac works as it is.
- The file is honoured only if it and its directory are owned by that
  user, or by root, and nobody else may write to them (OpenSSH's
  `StrictModes`).
- Root may log in by key, as OpenSSH's `prohibit-password` default
  allows. A board's only account is often root.

No password authentication in this arc. `sshd` would have to rate-limit
guesses, and salts made where there is no RNG are clock-derived
(`accounts::make_salt`), so a password is the weaker door.

*Alternatives:*
- Passwords as well, checked like `login` does.
- Cluster keys (`/etc/cluster/authorized`) as user keys. They identify
  machines, not people.

**D6. What a session can do, in order: first a command, then a shell.**
*Recommended:* two milestones.

**(a) `ssh board ls /`, a command with its output and exit status and no
input.** This is the shape `cpu` already has: the child is spawned with
its standard-output target set to `sshd`, as `cpu`'s is with `netd`.
It proves the protocol end to end with no kernel change beyond D2 and
D3. What it cannot carry: output a program sends by `con_write` (47
programs call it directly), which goes to the board's console, as it
does for `cpu`.

**(b) `ssh board`, an interactive shell, through a terminal in the
kernel.** Each task gets a *terminal*, inherited at spawn.
- **Terminal 0** is today's: the keyboard queue and `cond`.
- **`sshd` opens one terminal per session.** It writes the client's
  bytes into that terminal's input queue and receives what is written
  to it.
- **`READ_CHAR`, `TRY_READ_CHAR`, `KEY_WAIT_UNTIL`, `KBD_MODE` and
  `CON_INFO`** act on the caller's terminal, and so does `con_write`,
  through ulib. Ctrl-C keeps its single choke point
  (`poll_keyboard_byte`), now per terminal.
- **No program changes**, because every program already goes through
  these calls. The shell, `more`, `edit` and the C library's termios work
  as they do on the console.

This is the "channel that carries a shell session the way `cond` carries
the console" the roadmap item names. It is also the `gap-analysis.md`
row "no pty layer".

*Alternatives:*
- Stop at (a), with `cpu`'s reach and an encrypted channel.
- For (b), a pty server in userland. Every program that reads the
  keyboard or writes the console would have to learn about it, which is
  every interactive program.

**D7. Capacity: `MAX_DIAL` from 3 to 8, and two sessions at a time.**
*Recommended.* `sshd`'s listener holds one `/net/tcp` slot for the whole
boot, and each session holds one more. With three slots, one SSH session
leaves a single slot for every `dial`, `serve` and remote mount on the
board. Each slot costs about 1.3 KB of `netd`'s heap region (`Tables`),
not its stack, so eight is cheap. Two concurrent sessions bound the task
slots they use: `sshd`, plus each session's shell and its command.
*Alternative:* keep three, and one session.

**D8. Keepalive: `sshd` checks a quiet client every 60 s and gives up
after three unanswered checks.** *Recommended.* The idle reap does not
end a live session: `sshd` polls its slot's `data`, and a read resets
the clock (`dialslots`'s module doc). But that same polling would keep
a dead client's slot for ever. So after 60 s with nothing from the
client, `sshd` sends a `keepalive@openssh.com` global request, which
OpenSSH always answers. After three with no answer, it ends the session
and closes the slot, which sends a RST. That is OpenSSH's own
`ClientAliveInterval` and `ClientAliveCountMax`, with a 3-minute
worst case.

## Why it is buildable now

- **The network:** the board has its GENET since 2026-12-12, and the
  dial-in path has the persist timer since #530.
- **The crypto:** Ed25519 sign and verify, X25519, SHA-512 and
  HMAC-SHA512 are in `ed25519`, and SHA-256 is in `accounts`.
- **Accounts:** users, groups and homes exist.
- **The foreign observer:** the Mac's OpenSSH (10.5p1). It is a real
  client, with `-vvv` to say what it saw, and it is not ours.

## Steps

Each step ends in a check that can fail. The arc's rule, kept from the
persist timer's plan: **the rig first**, run against what exists until
it fails for the reason expected, then the code.

**0. Read, before anything is written.** Record each answer here:
- What one task slot costs (D2), and what `Tables` costs per
  `/net/tcp` slot (D7).
- Whether QEMU's firmware offers `EFI_RNG_PROTOCOL` with virtio-rng and
  without it. That decides whether `make run-*` boots have entropy (D3).
- Which programs write by `con_write` and not `write_out`. That is the
  list (a) leaves on the console.
- `poll_keyboard_byte`'s callers. That is the list (b) changes.

**Read 2026-12-16.** The four answers, then one finding the reading turned up.

- **A task slot (D2).** Each slot is a set of kernel statics sized by
  `NUM_TASKS` (`tasks.rs`):
  - a `Context` (800 bytes);
  - three translation tables (L0, L2 and L3 in `mmu.rs`, 4 KiB each);
  - a few words of bookkeeping;
  - about 13 KiB in all.

  A live task also holds a 2 MiB runtime region (`SLOT_ALIGN`: image,
  1 MiB heap and stack), taken at spawn. The ceiling is 16 slots, where
  `caps_for_slot`'s send-mask would meet the `CAP_*` bits, and a
  `const` assert stops the build past it. Raising `NUM_TASKS` from 11 to
  12 for slot 6 is the one-constant change its doc says it is;
  `FIRST_SPAWNABLE` goes from 6 to 7.
- **A `/net/tcp` slot (D7).** A slot is a
  `Wire<DIAL_SBUF, DIAL_RBUF, ..>`: 512 bytes to send, 768 to receive,
  and about 60 bytes of state, so about 1.4 KB in `netd`'s heap region
  (`Tables`). Going from 3 to 8 costs about 7 KB.
  - Two `const` asserts bound it. `MAX_DIAL <= 10` holds because the
    clone file's number is read in one byte, so 8 fits.
    `dialslots::CLONES_PER_TASK < MAX_DIAL` holds too.
  - `make test-net-dial` counts slots (its "the slots back after them"),
    so step 6 reruns it and reads what it assumes about three.
- **Entropy on QEMU (D3).** Read by two boots of `make run`'s command,
  with its `-device virtio-rng-device` and without it:
  - With it, the firmware gives the boot entropy:
    `boot identity: boot 1; ... boot entropy 32 bytes`.
  - Without it, there is none: `boot 2; ... boot entropy 0 bytes`.
    So QEMU's firmware offers `EFI_RNG_PROTOCOL` only through the
    virtio-rng.
  - Every QEMU target in the Makefile, and `drive-qemu.py`, attaches one.
    Three scripts that build their own QEMU line do not:
    `test-usb-hub.py`, `test-ext2-blocks.py` and `disktrace.py`.

  So the step 2 rig has both cases on QEMU, by the one flag. The Pi has
  32 bytes (`testing-pi4.md`); Parallels has none.
- **Output that bypasses the stdout target (D6(a)).** 46 program
  directories call `ulib::con_write`.
  - **Programs that write nothing through `write_out`.** Their output
    over SSH, as over `cpu`, would go to the board's console:
    - the account and admin tools: `passwd`, `useradd`, `usermod`,
      `groupadd`;
    - `chmod`, `chown`, `cp`, `mv`, `mkdir`, `rm`, `rmdir`, `touch`,
      `write`, `writeat`, `more`;
    - `send`, `recv`, `selftest` and the probes `mountprobe`,
      `openprobe`, `stackprobe` and `logprobe`.
  - **Programs that write through both.** For `ls`, `cat`, `grep`,
    `dial`, `fetch` and the others, the `con_write` calls are mostly
    error lines.
  - **The C library already routes fd 1 and 2 by the stdout target**
    (`libc/src/file.c`, `stdout_target()`). Only fd 0 is the keyboard.

  So for (a), a command's output arrives but its error lines do not.
  The step 4 rig must use commands that write through `write_out`, and
  the gap is closed by (b), not by editing 46 programs.
- **The keyboard path (D6(b)).**
  - **The keyboard owner.** `tasks::input_owner()` is read in seven
    places:
    - three in `syscall.rs`: `poll_keyboard_byte`,
      `read_keyboard_ahead` and `keyboard_flush_input`;
    - `FG`'s handover;
    - three in `tasks.rs`: the owner's death, `interrupt_key_check` and
      `on_tick`.
  - **Who reads through `poll_keyboard_byte`:** `READ_CHAR`,
    `TRY_READ_CHAR`, `KEY_WAIT_UNTIL` and the scheduler's wake check for
    a task blocked on the keyboard (`tasks.rs`, `WaitReason::Keyboard`).
    `KBD_MODE` and `CON_INFO` are separate arms.
  - **The rigs that guard it:**
    - `test-kbd-queue`, `test-kbd-mode`, `test-kbd-cut`;
    - `test-ctermios`, `test-cpoll`, `test-cwinsz`;
    - `test-nav-keys`, `test-keyboard-chain`;
    - `test-call-interrupt`, `test-usb-hub`.

    Step 7's sub-plan names these as the ones that must pass unchanged.

**Found while reading: a spawn's memory has no floor, and SSH makes it
matter.** `tasks::allocate_runtime_region` is a bump cursor that grows
down from the top of RAM.
- It takes a region back only in LIFO order, so a task that ends out of
  order leaks its 2 MiB for the rest of the boot. `gap-analysis.md`
  records that.
- What is not recorded anywhere I found: it **never fails** ("Never
  fails", its doc). It has no lower bound and does not consult the
  memory map. Enough leaks walk the cursor down past the free RAM, into
  whatever lies below: the kernel's image, the firmware's reserved
  ranges, or a hole in the address map, which the Pi 4 has.
- A console session rarely leaks: a command and its exit are LIFO. An
  SSH board is different. Its sessions start and end in any order, and
  each leaks its shell's and its commands' regions. Uptime is the
  point of the board, and that is where the gap is reached.
- This is from the code, not run. How many leaks a Pi 4 takes before it
  is reached has not been counted.

*Proposed, for Hans:* a step before step 4, outside this arc's own code
but required by it:
- **a floor:** `allocate_runtime_region` refuses below the lowest free
  RAM, and `spawn` answers with a new error
  code;
- **a free list:** sized like the slots, so a region given back out of
  order is reused.

Its rig would spawn and end tasks out of order until a fixed count of
spawns has passed, with no fault and no refusal. Recorded on
`ROADMAP.md` as a finding either way.

**Done 2026-12-16.** Regions now come from a pool of the 2 MiB slots
the firmware's map called free (`CONVENTIONAL`), are given back in any
order, and an empty pool refuses the spawn (`SPAWN_ERR_NO_MEMORY`).
`make test-spawn-memory` runs 300 rounds of out-of-order exits. It
halted the old kernel after 27.

The fix's reading also found the problem was older than leaks. A
temporary print of QEMU's memory map showed `RUNTIME_SERVICES_CODE` and
`_DATA` at the top of RAM, so the old cursor's **first** region already
lay over the firmware's runtime memory. The pool skips them: 228
regions, 28 slots skipped.

**1. `chachapoly`: ChaCha20, Poly1305 and OpenSSH's construction.**
- A pure crate with no heap, host-tested in `make test`.
- RFC 8439's vectors for ChaCha20, Poly1305 and the AEAD.
- OpenSSH's construction (`PROTOCOL.chacha20poly1305`): two keys, the
  length encrypted with one, and the tag over the encrypted length and
  body. It has no published vectors, so step 3's harness against real
  OpenSSH is its check.
- Constant-time tag comparison.
- Controls: a flipped bit in each of the length, the body and the tag is
  refused.

*Done 2026-12-16.* The crate holds ChaCha20 in both state layouts,
Poly1305, RFC 8439's AEAD and `SshCipher` (`length`, `seal`, `open`,
the tag checked before anything but the length is decrypted). Its 53
vectors come from `scripts/gen-chachapoly-vectors.py`. Each is OpenSSL's
answer, and OpenSSL must also agree with the 23 Appendix A vectors,
which the script carries as extracted from the RFC's text. Its `--check`
runs in `make test`. The OpenSSH rows are OpenSSL's two primitives
composed as `cipher-chachapoly.c` composes them. That checks the
primitives under the construction, but a misreading of the construction
would be in both the script and the crate, so step 3's run against real
OpenSSH stays its check. Nine mutations each failed a test, among them
K_1 and K_2 swapped, the sequence number little-endian, `open`
decrypting before the tag is checked, and a tag compare that stops at
the first byte.

**2. The kernel's generator (D3).**
- `RANDOM` answers from the ChaCha20 generator once it is seeded, and
  stays `RANDOM_UNAVAILABLE` where it is not.
- Rig: two boots of QEMU with entropy, where two reads differ within a
  boot and the first reads differ across boots, and one boot without
  entropy, which answers unavailable.
- Controls: a fixed seed makes the across-boot check fail, and an
  unseeded answer makes the third check fail.
- Its entry in `architecture.md`'s syscall table is rewritten.

*Done 2026-12-16.* `kernel/src/random.rs`: ChaCha20 with fast key erasure
(each call's first 32 bytes of keystream are the next key). One thing
changed from D3 as written. Seeding from the boot entropy would have let
`netd`, which reads those bytes through `BOOT_ID_ENTROPY`, compute every
answer `RANDOM` gives `sshd`. So the generator asks the firmware's RNG for
32 bytes of its own, a second draw, and XORs in a virtio-rng's 32 where
QEMU has one. It is seeded only when one source gave all 32 bytes. The
virtio-rng is read once at boot and no longer kept. `make test-random`
passed, and its three controls (a fixed seed, an unseeded answer, a key
not moved on) each failed their own check and no other. `clusterkey`'s
refusal now names the generator, since on the Pi it should no longer
refuse. That and the Pi's boot line are to be seen on the board.

**3. The protocol engine, `sshproto`, on the host first.**
- A pure crate, with no heap and no I/O. Bytes go in, and bytes and
  events come out:
  - the version exchange and binary packets;
  - KEXINIT and its negotiation, `curve25519-sha256` and the exchange
    hash;
  - the host signature and NEWKEYS, with strict KEX;
  - `ssh-userauth` with `publickey`, both the query and the signed form;
  - `ssh-connection`: a `session` channel; `exec`, data, EOF, close and
    `exit-status`; the window and `WINDOW_ADJUST`; global requests; and
    disconnect.
- **The rig, written first:** a std harness serves the engine on
  `127.0.0.1`, and the Mac's `ssh -vvv -o BatchMode=yes` runs `echo` on
  it with a test key and a fresh `known_hosts`. It must fail on a stub
  before the engine exists, then print the output and exit with the
  status.
- This finds every protocol mistake in seconds, with no QEMU and no
  board, against a client that is not ours.
- Controls:
  - a host key that does not match `known_hosts` is refused by the
    client;
  - a user key that is not authorised is refused;
  - a Python relay that flips one byte gets a MAC failure and a
    disconnect;
  - a relay that inserts an IGNORE during the exchange is refused by
    strict KEX.

*Done 2026-12-17.* The crate is `sshproto`. Its interface: the caller
passes the client's bytes to `receive` and calls `poll`, which answers by
itself what it can and returns an `Event` (`Exec`, `Data`, `Eof`,
`Closed`) for the rest. The bytes to send are in `output`. Randomness and
whose key may log in come from a `Host` trait the caller implements.
`authkeys` reads OpenSSH's `authorized_keys` lines and honours no line
with options: a key whose line narrows it is refused, never widened.

The rig was written first. `sshproto/examples/harness.rs` serves the
engine on 127.0.0.1 with four built-in commands and runs nothing on the
host. `scripts/test-sshproto.py` (`make test-sshproto`, and in
`make test`) runs `ssh -vvv -o BatchMode=yes` against it. Against a stub
it failed 14 of its 15 checks with `kex_exchange_identification:
Connection closed by remote host`. The fifteenth was the relay reporting
that it had reached its fault, which holds with any server.

Against the engine all 15 passed:
- `echo`, an exit status and an unknown command (127);
- 4 MiB out, read slowly, with the client rekeying under
  `RekeyLimit=1M`;
- 1 MiB in, past our 64 KiB window;
- the four controls above, the IGNORE both before and after the client's
  KEXINIT.

**OpenSSH cannot reach some refusals, because it never sends the bad
request.** It always signs correctly, and it asks whether a key is
authorised before it signs. So a client of my own in the unit tests sends
what OpenSSH never does:
- a signature by another key;
- a signature over another session;
- a signed request for a key that was never authorised;
- six failures;
- a channel before login;
- an all-zero or short X25519 key;
- a data packet over the size we allow.

That client shares my reading of the RFCs, so it checks the engine's
logic and not its interoperation.

Nine mutations, each caught by the check meant for it. The first run of
them found two holes:
- **Strict KEX was decided from the client's marker alone.** With our own
  marker removed, every check failed, where only the strict ones should
  have. The engine now reads our own KEXINIT for the marker.
- **A server that ignored the client's window still passed the 4 MiB
  check**, because a client read at once opens its window as fast as data
  arrives. The rig now leaves the output unread for two seconds, and
  OpenSSH then drops data sent past its window.

The other seven:
- strict KEX's two refusals, each turned off;
- the sequence number not reset at NEWKEYS;
- a MAC failure ignored;
- a user's signature not verified, and a signed key not checked against
  `authorized_keys` (both caught by the unit tests alone);
- a rekey's KEXINIT not answered.

`SshCipher` passed its first foreign check unchanged: OpenSSH accepted
every packet, and the engine accepted every one of OpenSSH's.

Two choices, each written down in the crate:
- **Padding is zeros.** RFC 4253 says it SHOULD be random, which matters
  for CBC, but every byte after the length is XORed with ChaCha20's
  keystream, and sending then needs no randomness.
- **One session channel a connection.** A second one is refused with
  `RESOURCE_SHORTAGE`.

**The review of #538** found one defect that matters for step 4, and six
smaller ones; each fix has a unit test that failed first.
- **The defect:** `start` reset the engine by assigning a fresh
  `Server::new()`, which built the whole 85 KB `Server` on the stack. A
  userland stack is 56 KB, so `sshd` would have overflowed on its first
  connection. `start` now resets each field in place. Its test starts an
  engine kept in a static, on a thread with a 48 KB stack; that test
  overflowed against the old code.
- **The six smaller ones:**
  - requests that are not failures (`none`, a query for an authorised
    key) are now bounded too, at 32;
  - a message number with no meaning, before login, is answered with
    UNIMPLEMENTED instead of ending the connection (RFC 4253 section
    11.4);
  - an `SshCipher` wipes its keys when it is dropped, so a rekey leaves
    no old key behind;
  - input that arrives after our CLOSE is dropped;
  - `MAX_PACKET`'s comment no longer overstates what it bounds;
  - `make test`'s prerequisites now name OpenSSH, and the rig refuses
    with a line saying so when it is missing.

**4. `sshd` on QEMU, a command (D6(a)).**
- `sshd` listens on port 22 through `/net/tcp`, and serves one session
  at a time.
- It spawns the command as the authenticated user (`SET_ID`, as `su`
  does), with its stdout target set to `sshd`, and sends the exit
  status.
- Its host key is `/etc/ssh/host_ed25519`, root-only, made by a new
  admin tool, `sshkeygen`, from `RANDOM`. That tool refuses where
  `RANDOM` cannot answer.
- `make test-ssh` boots QEMU with `hostfwd tcp::2222-:22` and runs the
  Mac's `ssh` against it:
  - `ls /`, `uptime`, a missing command (exit 127);
  - a wrong key, and the wrong host key;
  - a 64 KiB output, compared byte for byte, which checks the window and
    the slot's flow control.

*Done 2026-12-17.* Two programs and a module:
- **`sshd`** (`programs/servers/sshd`, `/bin/sshd` until step 5) serves
  the engine on a `/net/tcp` listener, one connection at a time, one
  command each. It refuses to start without root, without `RANDOM`, or
  with a host key that is not root's alone. The command is spawned as the
  user, with `/etc/group`'s groups, in the home directory; its output
  comes back as messages, matched to it by its task identity, and its
  status from `TASK_EXIT_CODE`. A connection not logged in after 60 s is
  closed, and a client that goes kills its command.
- **`sshkeygen`** (`programs/admin`) makes the host key, mode 600 before
  the key lands, and prints its public line for `known_hosts`.
- **`sshproto::hostkey`** is the key file's format, the one copy both
  programs use.

**The rig was written first.** Before `sshd` existed it failed every
check but "no fault lines", at `unknown command: sshkeygen`. It departs
from the plan above in three ways:
- **It boots the ext2 image, not `esp.img`.** D5's rule cannot hold on
  FAT32: `stat` there gives no owner or mode, and any user may write any
  file. So `sshd` honours no `authorized_keys` there, and `sshkeygen`
  writes no key where `/etc` has no modes.
- **It forwards a free port on 127.0.0.1, not 2222**, so a port in use
  does not fail the run.
- **It checks more:** `id` (the command runs as the user), a second
  connection after the others, root (who has no keys) refused, and an
  `authorized_keys` made writable by others refused, with `sshd`'s line
  saying why.

**The large output took three tries to reach the path it is for.** Six
mutations of `sshd` were run, and the first five runs of the one that
drops a message the engine has turned away went unnoticed:
- With `cat /bin/useradd` (72 KB), and then also `cat /bin/sshd`
  (108 KB) rekeyed every 16 KiB, `sshd` never once held a message the
  engine refused: counted, 160 offers for 108 KB and none short. On QEMU
  the connection is faster than `cat`.
- A relay that stopped reading for 2 s, on a socket with a 4 KiB receive
  buffer, did not change that: the Mac's loopback sockets and QEMU's
  user networking took the whole file.
- `outprobe <n>`, a new probe, writes byte i = i % 251 as fast as
  `write_out` takes it. 256 KiB of it with the client rekeying every
  64 KiB fills the engine, and the mutation fails the byte-for-byte check.

The six, each caught by the check meant for it:
- StrictModes's write check off: the writable `authorized_keys` let in;
- every key accepted: the stranger's key let in;
- no `SET_ID` before the spawn: `id` says root;
- a held message dropped: the flood's bytes differ;
- every status sent as 0: the unknown command exits 0;
- `sshd` ending after one connection: every check after the first fails.

**`Server::new()` is now all zeros.** Its `dead: true` put the 85 KB
engine in `sshd`'s `.data`, and the image was 193 KB. The flag is now
`live`, false in `new()`, so the engine is `.bss` and the image 108 KB.

**What it leaves, as D6(a) said:**
- output a program writes with `con_write` (mostly error lines) goes to
  the board's console;
- no input, and no environment: `HOME` and `USER` are not staged;
- one connection at a time. A client that vanishes is noticed only when
  there is something to send it (netd gives up after its retries), so a
  command that runs on silently holds the session until it ends. That is
  step 6's keepalive.

**The review of #539** found three defects in `sshd` and five smaller
things. Each fix has a check in the rig, which failed before it but the
first:
- **A command that faults at once could hang `sshd`.** Commands run on
  the other cores, so one can be freed between `SPAWN` and
  `TASK_IDENTITY`; its identity was then `GET_ID_ERR` on both sides of
  `ended`'s test, and it never ended. `ended` now takes `GET_ID_ERR` as
  gone. The check runs `stackprobe 200` five times; no run has hit the
  race, so it guards the status, not the race.
- **Output could be lost with status 0.** `sshd` took a message only as
  fast as the client read, and a command's `pipe_out` gives up on one
  after 150 ticks. A relay that stopped reading for 45 s lost 5376 bytes
  and the client was told 0. `sshd` now buffers 512 KiB, and a message
  held 100 ticks since the last one was taken ends the command, status
  255 and a line saying why. `pipe_out`'s wait for any message still
  waiting began after that take, on the same clock, so nothing is lost:
  the client gets a whole prefix and is told. A 6 s stop of `ssh`, and a
  15 s stall, never reached the guest; 45 s did.
- **A login with no command held the session for good.** The 60 s limit
  now runs from the connection to its command, not to login.
- Smaller: a command over 256 bytes was named by zeros; the client's
  bytes went to the console raw, escapes included, and now show as `?`
  there and in the client's error line; the changelog said directories
  "above" the key file are checked, where only the file, `.ssh` and the
  home are; the crate count was one short; the rig's time was given two
  ways.

**Found by that work, for step 6:** a connection waiting behind a busy
`sshd` is dropped by netd after 12 s, since it reaps one `sshd` has not
taken yet as idle. One more: the slot a command is spawned into could be
freed and refilled by another task's spawn before `TASK_IDENTITY` reads
it, and `sshd` would then follow a stranger. `netd`'s `cpu` reads it the
same way; a `SPAWN` that answered with the identity would close both.

**5. A supervised server (D2).**
- Slot 6, `SSHD.BIN` on the ESP, `check-supervised-images` covering it,
  and `NUM_TASKS` raised.
- `make test-sshd-restart`, the pattern of `test-accountd-restart`:
  `sshd` faulted on request, restarted from its image, and serving the
  next `ssh`.

**Done 2026-12-18.** `sshd` is loaded from `EFI/ORBS/SSHD.BIN` into slot
6 (`SSHD_TASK`) at boot and restarted from its kept image:
- **The slots.** `NUM_TASKS` 12 and `FIRST_SPAWNABLE` 7, so five slots
  are still spawnable; `MAX_SUPERVISED` 5. The five kept images take
  550 KB of the 768 KB arena (`sshd` 111 KB).
- **Its capabilities.** Slot 6 holds `TO_FSD`, `TO_CON` and `TO_NET`.
  Every spawnable slot gains `TO_SSHD`, as every one holds `TO_ACCT`,
  for one op: `SSHOP_HOSTKEY`, "read the host key again", which `sshd`
  takes from root alone, by `SENDER_ID`.
- **What a server cannot do that a program could.** It cannot exit (the
  kernel refuses `EXIT` to a protected slot, and `ulib::exit` then
  spins, which the supervisor would take for a wedge). So without root
  or `RANDOM`, neither of which comes later in a boot, it parks: it
  says why and answers its mailbox for good. It has no shell to
  `mount -n /net`, so it binds `/net` itself with `NS_SET`.
- **No host key, no slot.** Without a usable key `sshd` takes no
  `/net/tcp` slot and blocks in `MSG_RECV`. `sshkeygen` sends
  `SSHOP_HOSTKEY` once it has written one and prints `sshd`'s answer:
  `sshd: listening on 22`, or why not. No image has a key until
  `sshkeygen` runs, and FAT32 cannot hold one, so on every rig but the
  SSH ones `sshd` holds nothing at netd (D7's three slots stay three)
  and reads nothing more from the disk. Polling for the key was the
  alternative, and it would put reads under the rigs that count them.
- **Every message answered.** A call `sshd` takes and drops would leave
  its caller waiting for good, so every message but a command's output
  is answered: the supervisor's ping, a root's `SSHOP_HOSTKEY` (during a
  connection, with "it reads the key again when that ends"), anything
  else with a line saying no.
- **The listener** is tried again each second until netd gives it: netd
  may be starting, or restarting, or still holding port 22 for an
  `sshd` that died. netd closes a dead owner's slots at the top of every
  pass, so a restarted `sshd` listens again within a second.
- **An unprompted ack once a tick**, as netd sends from its busy loops.
  It was taken out once: a control with it a no-op passed `test-ssh`
  whole, under 24 busy loops on the Mac's 12 cores as well, and a probe
  logging every ping `sshd` took saw one in a whole run, during the
  key's wait, where `mail()` answers it. The argument was that a one-tick
  nap started after a tick is still asleep at the next one, so the
  supervisor sees `sshd` blocked and starts its runnable count over. The
  argument was wrong, or incomplete: the batch of rigs run after it had
  `sshd` restarted for a loop wedge ("no progress (runnable)") at its
  listener while the console was typed at, in `test-ssh` and in
  `test-sshd-restart`, and the ack went back. The review of #540 found
  how: `on_tick` wakes sleepers before the supervisor samples, so a tick
  at or after a nap's deadline finds `sshd` runnable, and a tick taken
  late does that every time. The failing runs were on one core, typed at
  as they failed; that their ticks came late is not shown. Three runs
  without the ack passed and two failed, so those two rigs fail without
  it some of the time and no more, which is a weak check.
- **The review of #540** found three bugs and six smaller things, all
  fixed in the PR. A call from the session's own command (`sshkeygen -f`
  run over SSH) was taken as output and never answered, a hang; calls are
  now mail. A key `sshd` could not use at boot could only be re-read by
  making a new one: `sshkeygen reload` asks without making one. A local
  flood of plain sends kept the mailbox drains going until the supervisor
  restarted `sshd` as a loop wedge: each drain takes `MAIL_PASS` (16) and
  beats. Mail is read before a command too, a bad clone answer parks
  instead of leaking a slot a second, a refused `NS_SET` parks with a
  line naming it, `sshkeygen` prefixes `sshd`'s answer (the check matched
  `sshd`'s own console line and could not fail), and the stale rig
  descriptions were brought up to date. Controls, each the old code put
  back: a call from the command taken as output hung `sshkeygen -f` over
  SSH with its 40-byte request in the client's output; no mail before a
  command made the reload during a login wait 55.8 s; uncapped drains
  under three flooders on four cores had `sshd` restarted three times in
  10 s and given up. One flooder on two cores had restarted nothing, so
  the flood check's first form could not fail.
- **The second review of #540** found three more and four smaller.
  - The cap made a flood stall commands instead: a command's status
    waited for an empty mailbox, which a flood never shows. The mailbox is
    a FIFO `MSG_QUEUE_DEPTH` (4, now in `syscall-abi`) deep, so once the
    command is seen to have ended, four more messages taken include all
    it sent, and the status goes then.
  - `park` mid-connection (RANDOM stopping, root's identity not taken
    back) held the listener and the connection at netd for the boot and
    left the command running: the exit it replaced had freed them.
    `give_up` ends the command and closes both first.
  - A message held for a slow client stopped all mail: a second buffer
    takes one more, so others' mail is still answered.
  - `sshkeygen` says `sshd` is busy (`MSG_ERR_FULL`) rather than absent,
    `send -s` saturates, and `testing-qemu.md`'s hand recipes moved up a
    slot.
  - The third, a slow sub-call ending in a restart, is not fixed here:
    see "A slow call restarts `sshd`" under step 6.
  - Controls, each fix reverted alone: the status waiting for an empty
    mailbox made `ssh ls /` under 60 s floods take 58.4 s, ending as
    they did (15.4 s with the fix); `give_up` reduced to `park` left the
    client connected and a program's second clone refused; taking no
    mail while output is held left `sshkeygen reload` unanswered 30 s.
    Two checks' first forms could not fail: 20 s floods let the control
    finish as they ended, and port 22 being free to announce passed with
    `sshd` holding it, which is how netd's shared ports were found.
- **Rigs that named slots.** Four assumed 6 was the first spawnable slot
  (`test-keyboard-chain`, `test-held-keys`, `test-async-rmount`,
  `test-cred-client`) and now name 7.

The checks:
- `make test-sshd-restart`, 15 checks: before the rounds, `sshd` booted
  with no host key says so and does not listen, and `sshkeygen`'s answer
  is `listening on 22`; then a login as `restart-rig-fault` faults the
  rig's build and `restart-rig-spin` spins it, each restarted and
  serving the Mac's `ssh -l user id` after.
- `make test-ssh` boots with the supervised `sshd` (no `mount -n /net`,
  no `exec /bin/sshd`), 23 checks, two new: `sshd` waits for its key,
  and the supervisor never restarted it, through the 45 s stall and the
  60 s idle login.

Each control failed as it should:
- `register` refusing slot 6: `test-sshd-restart` failed 7 of 15, the
  seven `accountd`'s control fails. `MAX_SUPERVISED` left at 4 never
  reached the rig: `make esp`'s check refused five images.
- `mail()` leaving the ping unanswered: `test-ssh` failed only the
  restart check, `sshd` restarted for a ping timeout while it waited for
  its key. The first of two such runs also showed two restarts for a
  runnable wedge later, while it listened: the fault the unprompted ack
  answers, seen first here.

**6. Capacity and keepalive (D7, D8).**
- `MAX_DIAL` raised.
- Two sessions at once, and a third refused cleanly.
- A client killed outright (its QEMU-side connection dropped with no
  FIN) is given up on by keepalive, and its slot comes back.
- `make test-net-dial` is rerun, since it counts slots.
- **A slow call restarts `sshd`** (the second review of #540, accepted
  by Hans 2026-12-18 as a known limit, settled here). The supervisor
  pings a server seen blocked 64 ticks running and restarts it if the
  ping is unanswered 8 ticks later, about 1.4 s in all, and on purpose
  also when it is blocked mid-call to another server: that is the
  deadlock the ping is for (`tasks.rs`, `on_tick`). `sshd`'s calls are
  the client's to choose: a command staged from a remote mount whose
  peer is slow, or `/net/tcp` reads while netd is busy, can block it past
  that, and the restart cuts the connection. `netd` and `fsd` live under
  the same rule. Two ways, neither chosen: keep `sshd`'s calls short
  (refuse commands on remote mounts; bound what it reads), or a
  supervisor that tells a call another server is serving from a
  deadlock, which is a kernel change for every server. A rig first: a
  command staged from a 9P peer that answers after 3 s.
- **A flood of `sshd`'s mailbox loses a command's output.** Done
  2026-12-19 by the mailbox plan, kept below as found: under the same
  three flooders `ssh ls /` now ends with status 0 and its listing in
  0.5 s, and `make test-sshd-restart` requires both (on the old kernel it
  failed, the listing lost, 18.0 s). Found 2026-12-18 by the second
  review's rig. A
  command's output comes to `sshd` by plain send, into the same four-slot
  mailbox any local task may send to. Under three flooders, `ssh ls /`
  ended with a status after 15.4 s and none of its output: its sends
  were refused full until its `pipe_out` gave up. `sshd` cannot change
  that; the shell, which takes its pipelines' output the same way, has
  the same exposure. A fix is the kernel's: room in a mailbox kept per
  sender, or output on a channel of its own. Planned in
  [`roadmap-mailbox.md`](roadmap-mailbox.md) (2026-12-19), done before
  this step by Hans's order: the reading found the same flood takes the
  filesystem from every program.
- **netd let a second listener take a port.** Done 2026-12-18, before
  step 6 by Hans's order. Found by the control of the second review's
  rig: `announce` set the slot's port with no check, and an inbound SYN
  went to the first listening slot found, ahead of netd's own HTTP (80)
  and 9P export (564). So a local program could announce 22 beside
  `sshd`, or 564 ahead of the export, and be handed their connections.
  `dialslots::may_announce` now refuses port 0, netd's own 80 and 564
  (to root too), a port another slot listens on, and, by Hans's choice
  that day, any port below 1024 to a caller who is not root (by
  `SENDER_ID`, or the export's proxied uid). `serve` and `sshd` say
  which. Four host tests in `dialslots`, and `make test-net-dial`'s
  announce checks on QEMU.

**Read 2026-12-19, before step 6's code.** What the step touches, and
four questions for Hans (S1 to S4 below):
- **Two sessions need `sshd` restructured.** `session()` holds the whole
  loop for one connection, and the listener is read only between
  connections. Two at once means each connection's state (its engine,
  its command, its output ring, `pend` and `side`) stepped from the one
  loop, and the mailbox's messages sorted to a session by the sender's
  task identity, as one session's already are.
- **Memory.** The engine is about 85 KB of `.bss` (`size`: text 107877,
  bss 85608), so a second costs 85 KB more. Images in the supervisor's
  768 KB arena are files, not `.bss`, and the five come to 565 KB, so the
  arena is untouched. The heap is 1 MiB and holds the two 24 KB file
  buffers and `OUT_RING`, 512 KiB: two rings of 512 KiB do not fit, two
  of 480 KiB do.
- **A connection waiting behind a busy `sshd`** (found under step 4) is
  reaped by `netd` after 12 s, since `sshd` reads `listen` only between
  connections. With every connection taken at once, as two sessions
  need, it no longer waits: a third is taken and refused (S2).
- **The engine has no keepalive.** `sshproto` takes a
  `REQUEST_SUCCESS` or `REQUEST_FAILURE` and drops it; D8 needs it to
  send `keepalive@openssh.com` with want-reply and count the answers.
  OpenSSH answers it with `REQUEST_FAILURE`, which counts.
- **Accepted connections are not clones** (`dialslots::counts_against`),
  so the listener and two sessions are within `CLONES_PER_TASK` (2).
  `MAX_DIAL` is `netd`'s `const` at 3, asserted `<= 10`.
- **The spawn race** (found under step 4): `sshd` reads a command's
  identity by `TASK_IDENTITY` after `SPAWN` answers a slot, so a slot
  freed and refilled between them is followed as the command: `sshd`
  would send its output to the wrong session and `KILL_ID` a stranger's
  task when the client goes. `netd`'s `cpu` reads it the same way. Two
  sessions double `sshd`'s spawns (S3).
- **The slow call** (above): a kernel rule that paused the ping while a
  server's call chain ended in a running supervised server was built
  and set aside on 2026-09-27 (`ROADMAP.md`, "Should the kernel, not each
  server, know a waiting server is alive?"): a callee that blocks briefly
  now and then kept the caller's pause on, so neither detector fired. It
  needs a bound on the pause (S4).

**Settled by Hans the same day, each as recommended:**
- **S1:** two engines (the second a static, 85 KB more `.bss`) and an
  output ring of 480 KiB a session.
- **S2:** a third connection is taken and answered with `sshd`'s
  identification line and an unencrypted `SSH_MSG_DISCONNECT`, reason 4,
  "too many connections", then closed. *Corrected by the review of #543:
  RFC 4253's `SSH_DISCONNECT_TOO_MANY_CONNECTIONS` is 12, and 4 is
  `RESERVED`; the recommendation had the number wrong, and the code sends
  12.*
- **S3:** the spawn race is fixed in this step: a spawn that answers the
  new task's identity, slot and generation together, used by `sshd` and
  `netd`'s `cpu`, with a rig.
- **S4:** the slow call is step 6b, after the rest: the ping paused while
  a server's call chain ends in a live supervised server, for at most a
  bound, with a rig first (a 9P peer answering after 3 s, and a real
  deadlock still caught).

**Built 2026-12-19, on QEMU** (`make test-ssh-capacity`, the rig first,
six of its eleven checks failing on the `sshd` before it):
- **S3:** the `SPAWNED_ID` syscall (82), the kernel's record of the task
  a caller's last `SPAWN` started, kept per caller and cleared at each
  `SPAWN`. `sshd` and `netd`'s `cpu` read it in place of `TASK_IDENTITY`
  of the slot. `make test-spawn-owner`'s first step: a child killed
  before the read is still named, a second child in the same slot is
  named apart, a failed `SPAWN` answers `GET_ID_ERR`. Each half of the
  kernel's change, removed, failed its own checks.
- **The engine:** `Server::keepalive` and `unanswered_keepalives`, and
  `refusal()`, which needs no engine. Two host tests, and two checks in
  `make test-sshproto` against the Mac's `ssh`, each failing under its
  own mutation. The refusing port first failed one run in three: closed
  with the client's KEXINIT unread, the connection was reset and the
  reset overtook the DISCONNECT. So a refusal is read until the client
  closes, in the harness and in `sshd`.
- **`sshd`:** two `Session`s, each with an engine (a second static) and
  a 480 KiB ring, stepped by one loop that reads the listener every pass;
  one mail pass sorts output by sender identity. A session whose client
  stops reading holds up the other's output for at most `STALL_TICKS`,
  since the mailbox is one FIFO. A third connection is refused, and
  lingers for at most 5 s, in one of two places for it. While root's
  `SSHOP_HOSTKEY` waits for the sessions to end, a connection is turned
  away with reason 7, "reading its host key again" (the review of #543:
  left unread, netd reset each after 12 s).
  Keepalive counts intervals with nothing heard from the client, any
  byte counting as an answer; the silent client of the rig was given up
  on 240 s after it froze. The line that closes it says how many
  keepalives were really sent, since the engine sends none during a key
  exchange or with its buffer full.
- **The review of #543** also found that `SPAWNED_ID` kept the last child
  after a `SPAWN` the owner check refused (the record was cleared past
  that check), now cleared first, with a refused case in `stageprobe
  identity`.
- **`MAX_DIAL` 8.** `make test-net-dial` reads it off the source. Its
  check 5 needed more refusals than `MAX_DIAL` inside 11 s, which nine
  typed refusals do not make, and had not been able to fail since
  `close_orphans` (2026-12-01): the window went, the refusals stayed.
- `make test-ssh`, `test-sshd-restart` and `test-net-dial` pass.
- **Not yet done:** Parallels has no networking, so step 6 is not
  booted there; the board is step 8.
- **Raised by the review of #543, and found not to hold (2026-12-20):**
  that `sshd` (and `netd`'s `cpu`), granting netd's capability by slot
  right after the `SPAWN`, could give it to a task that took the slot of
  a command that ended at once. `DELEGATE` grants only to the caller's own
  child (`tasks::may_delegate`), and `is_child_of` compares the identity
  the kernel recorded for the grantee's spawner (`PARENTS`) with the
  caller's current occupant: a task in a refilled slot was spawned by
  another task, so the grant is refused. `sshd` makes no other spawn
  between its `SPAWN` and its `DELEGATE`, so it cannot be the refill's
  spawner. Written here on the 19th as a defect without that reading.

**6b. The slow call (S4): deferred, by Hans's choice of 2026-12-20.** Read
before its rig, the case it was settled on is not one the tree can make:
- `netd` parks a remote mount's request (the async arc, `make
  test-async-rmount`), so it stays live while a 9P peer is slow, and
  `sshd`'s namespace binds only `/net`, so it cannot stage a command
  from a remote mount at all.
- `netd`'s `/net/tcp` operations never block (`net_op` only moves bytes).
- What is reachable is narrow: a supervised server calling `fsd` while
  `fsd` serves one request of between 1.4 s (the caller's ping) and
  2.5 s (past that `fsd` is restarted itself, by the runnable heartbeat),
  as `sshd` reading `authorized_keys` at a login, or `netd`'s export.

So the bounded pause waits for a server that can make a long call to a
live one; `ROADMAP.md`'s question of 2026-09-27 ("Should the kernel, not
each server, know a waiting server is alive?") stays open with this
reading beside it. The rig it would need is a slow live callee and a real
deadlock still caught.

**7. Terminals in the kernel (D6(b)).** This is the largest step and the
riskiest, so it gets its own sub-plan before code:
[`roadmap-terminals.md`](roadmap-terminals.md) (2026-12-20).

The rig is the console's own: `make test-keyboard-chain`, `test-kbd-*`
and `test-ctermios` must pass unchanged on terminal 0.

Then over SSH:
- `ssh -t board` reaches a shell prompt.
- A line typed there runs.
- `more` pages.
- Ctrl-C ends a foreground command.
- A `window-change` is what `CON_INFO` answers.

Before it is built, the plan names which existing rigs guard the
keyboard path (from `make-targets.md`).

*Built on QEMU, 2026-12-20* (7a to 7f, three PRs): each of the five
lines above is a check of `make test-ssh-shell`, which passed 14 of 14
with four mutation controls; the guard rigs are listed, with their
results, in the sub-plan.

**8. The board.** From the Mac: `ssh root@<board A>` runs a command, a
shell, `edit` on a file, and a session left idle for ten minutes, then a
cable pull that keepalive gives up on. The record goes to
`testing-pi4.md`.

*Run on board A, 2026-12-21* (`testing-pi4.md`, its record of that day):
a command, a shell over `ssh -t` (a line, `more`, Ctrl-C, a resize,
`edit`, `logout`) and ten minutes idle all as planned, as `user`, whose
key it was; root has no `authorized_keys` on the card. The cable pull
ended the session, but not by the keepalives: netd gave up on the first
unanswered keepalive's retransmits and closed the connection, and sshd
ended the session with no line. Both findings are in `ROADMAP.md`'s
follow-ups; the first, the missing line, was fixed the same day
(`sshd: connection ended: cut off at netd`, `test-ssh-capacity`'s 3b). The cable back in, a new connection was served.

**9. The records.** `CHANGELOG.md`, the manual's SSH section, a
`shell-commands.md` or `manual.md` entry for `sshkeygen`, and
`gap-analysis.md`'s pty and remote-login rows.

*Written 2026-12-21:* `CHANGELOG.md`'s entries for steps 7 and 8 (the
earlier steps had theirs as they landed); the manual's new section,
"Logging in over SSH", with `sshkeygen`, an account's
`authorized_keys` and `ssh -t`, and a pointer to it beside the account
tools; the man pages `sshd` (two sessions and the shell, where it still
said one connection and no shell) and `sh` (`-l`); and the gap
analysis's rows for the controlling terminal, ptys, cryptography and a
new one for remote login. The site's abridged manual took the section
too (`docs/site/manual.html`, re-stamped), and `docs/README.md`'s index
names it. `shell-commands.md` lists builtins alone, so `sshkeygen` is
not there.

The review of step 9 (`/code-review high`, the same day) found four, each
confirmed and fixed: `architecture.md`'s syscall table had no rows for
the eight terminal syscalls (83 to 90), now added; the gap analysis gave
the keyboard mode to a terminal, where it is each task's; the manual's
example used `#` as a comment, which the shell does not have, so
`sshkeygen #` printed its usage, and did not say that `sshkeygen: ` is
no part of the `known_hosts` line; and the give-up after a cable pull
was put at about 10 s, from `RTO_MAX_RETRIES`, which is netd's own
connections' engine: sshd's are `/net/tcp` slots, about 2 s
(`DIAL_DATA_TRIES` at `DIAL_RETX_WAIT`). The last was in step 8's record
too, which keeps a correction beneath it, and in `ROADMAP.md`'s
follow-up, now rewritten.

## What it leaves for later

- **Port forwarding, `scp` and `sftp`:** `sftp` is a subsystem on the
  same channel and comes after (b).
- **Passwords (D5):** not in this arc.
- **Agent forwarding:** not planned.
- **A client on the board:** not planned.
- **DHCP and a name (N1, N2):** what makes `ssh` useful off the boards'
  own switch. They come next, by Hans's order.
