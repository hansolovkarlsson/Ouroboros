#!/usr/bin/env python3
"""The boot log's ring against the serial line, and /proc/log
(docs/roadmap/roadmap-boot-log.md, steps 1 and 2).

    python3 scripts/test-boot-log.py      (or `make test-boot-log`, which builds the image)

One QEMU boot of the FAT32 image with a monitor socket. After login and
`echo boot-log-mark`, the kernel's own line says where its ring is
(`boot log ring at 0x..., N bytes, the first H kept, count at +W`), and the
monitor's `pmemsave` dumps it from guest memory: the observer reads the
ring's bytes and its count itself, not through any code of the kernel's
(there is no syscall to read it until step 2). Then:

- the boot fits the kept head, so the ring is the whole boot in order;
- it holds a line from before the exit (`loaded shell program`, the
  kernel's logger), one from after it (`boot services exited`), and the
  shell's own output (`boot-log-mark`, through `CON_WRITE`);
- and, the check the step exists for, the serial capture from the kernel's
  first byte (its logger's `[ INFO]: `, found in the capture, not the
  ring) is the ring, byte for byte, once each side's `\\r`
  is taken out (the console turns a bare `\\n` into `\\r\\n`; the ring keeps
  what it was given). The capture is read before the dump and after it:
  the ring must hold everything shown before, and nothing the capture
  after lacks, so a byte still in flight at the dump fails nothing.

Then step 2, `/proc/log`, in the same boot (the guest's export forwarded
to the host):

- `logprobe` (/bin/LOGPROBE, `LOG_READ` from an ordinary task) is answered
  `denied` though it runs as root: the syscall is fsd's alone (`CAP_LOG`);
- `ls /proc` lists `log`, and root's `cat /proc/log` on this console ENDS,
  though every byte it prints goes back into the ring (each reader's end is
  fixed by its read at offset 0, `logring::view`). Its end is found by
  count, not by a prompt, since the log holds every earlier prompt: the
  kernel's `task N exited` lines before it, n of them, come back in the
  echo, and the cat's own makes 2n+1;
- what it printed is the serial capture from the kernel's first byte, byte
  for byte, and reaches its own command line: the log ends where the read
  began;
- the host's 9P client, a cluster peer trusted as root, reads the file over
  the export 512 bytes a connection to its 0, the foreign observer, and
  gets the capture from the kernel's first byte too, past that command
  line; acting as `guest` it is refused with a permission error;
- the ordinary `user` is refused `cat /proc/log`, and its `logprobe` is
  denied as root's was.

A firmware stall is INCONCLUSIVE (drive_qemu.boot_stalled). The transcript is
kept in build/boot-log.txt and the dump in build/boot-log.ring. About a
minute and a half. Run it whenever bootlog.rs, console.rs's with_console or
Sink, the logger's format, logring, LOG_READ or fsd's /proc/log changes.
"""
import importlib.util
import os
import re
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
_spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(drive_qemu)

RIG = "test-boot-log"
IMAGE = os.path.join(ROOT, "build", "esp.img")
TRANSCRIPT = os.path.join(ROOT, "build", "boot-log.txt")
DUMP = os.path.join(ROOT, "build", "boot-log.ring")
MONITOR = os.path.join(ROOT, "build", "boot-log.monitor")
PROMPT = "# "
PORT = 5655  # the export's forward, its own so the other rigs' boots can coexist
FS_ERR_PERM = "0xffffffffffffffdf"  # syscall-abi's, as np9p_client.py prints a refusal
EXITED = re.compile(r"Ouroboros kernel: task \d+ exited \(code \d+\)")
ANNOUNCE = re.compile(r"boot log ring at (0x[0-9a-f]+), (\d+) bytes, the first (\d+) kept, count at \+(\d+)")

checks = []


def check(ok, what):
    checks.append((bool(ok), what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)
    return ok


def monitor(command, timeout=30):
    """One HMP command on the monitor socket; returns what it answered."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as mon:
        mon.settimeout(timeout)
        mon.connect(MONITOR)

        def more(got):
            chunk = mon.recv(4096)
            if not chunk:
                raise OSError("the monitor closed its socket")
            return got + chunk

        got = b""
        while b"(qemu)" not in got:
            got = more(got)
        mon.sendall(command.encode() + b"\n")
        got = b""
        # The monitor echoes the command as it is typed, redrawing the line
        # (and its prompt) at each key: the answer ends at the prompt after
        # the command's own newline, not at the first one seen.
        while not (b"\n" in got and b"(qemu)" in got.split(b"\n", 1)[1]):
            got = more(got)
        return got.decode(errors="replace")


def first_difference(a, b):
    """The line number and the two lines where text `a` and `b` first differ."""
    la, lb = a.split("\n"), b.split("\n")
    for i, (x, y) in enumerate(zip(la, lb)):
        if x != y:
            return i + 1, x, y
    return min(len(la), len(lb)) + 1, "\n".join(la[len(lb):])[:120], "\n".join(lb[len(la):])[:120]


def peer_read(path, offset, user=None):
    """One NP_READ of `path` at `offset` over the guest's export, from the
    host's 9P client (a cluster peer trusted as root, or acting as `user`):
    (status line, the bytes read)."""
    # Unbuffered: the client prints its status line and writes the bytes
    # raw, and buffered the bytes came out first.
    args = [sys.executable, "-u", os.path.join(HERE, "np9p_client.py"), "localhost", str(PORT), "read", path, str(offset), "512"]
    if user:
        args += ["--user", user]
    out = subprocess.run(args, capture_output=True, timeout=60).stdout
    status, _, data = out.partition(b"\n")
    return status.decode("latin-1"), data


def peer_read_all(path):
    """`path` read over the export from offset 0 to the 0 by the client's
    `cat`, the command testing-pi4.md gives for reading a board with no
    serial cable, so this rig runs it: the text, or None at a failed read."""
    r = subprocess.run([sys.executable, "-u", os.path.join(HERE, "np9p_client.py"), "localhost", str(PORT),
                        "cat", path], capture_output=True, timeout=600)
    if r.returncode != 0:
        print(f"     the client's cat failed: {r.stderr.decode(errors='replace').strip()!r}")
        return None
    return r.stdout.decode(errors="replace")


def proc_log(guest):
    """Step 2's half of the boot, after the ring's dump: /proc/log on the
    console as root, over the export, and as the ordinary user. Its checks
    are made here, on the transcript the guest printed."""
    global PROMPT

    def sh(line, wait=None, timeout=30):
        mark = len(guest.transcript())
        guest.type_line(line)
        if not guest.wait_for(wait or PROMPT, timeout=timeout):
            return None
        return guest.transcript()[mark:]

    said = sh("logprobe") or ""
    check("logprobe: denied" in said, f"LOG_READ from an ordinary task running as root is denied: {said.strip()[-40:]!r}")
    check("proc mounted" in (sh("mount -p /proc") or ""), "/proc mounts")
    listing = sh("ls /proc") or ""
    check(re.search(r"\blog\b", listing) is not None, "`ls /proc` lists log")

    # The log's end is found by count: see the module doc.
    shown = guest.transcript()
    n = len(EXITED.findall(shown))
    mark = len(shown)
    guest.type_line("cat /proc/log")
    # The count alone is not the end: a cat that never ends echoes its own
    # echo, and the n lines come back again and again (the control with the
    # end not fixed passed a count-only check, 2026-12-06). So the console
    # must also fall silent, at the shell's prompt, with no more than 2n+1.
    ended = False
    for _ in range(120):
        now = guest.transcript()
        if len(EXITED.findall(now)) >= 2 * n + 1:
            time.sleep(3)
            later = guest.transcript()
            ended = (later == now and later.rstrip(" ").endswith("#")
                     and len(EXITED.findall(later)) == 2 * n + 1)
            break
        time.sleep(0.5)
    check(ended, f"root's `cat /proc/log` on the console ends, though what it prints goes back into the log "
                 f"({n} exits before it, {len(EXITED.findall(guest.transcript()))} after, want {2 * n + 1})")
    guest.wait_for(PROMPT, timeout=10)
    printed = guest.transcript()[mark:].replace("\r", "")
    # From the line after the command's echo to the start of cat's own exit
    # line, the last of the 2n+1.
    starts = [m.start() for m in EXITED.finditer(printed)]
    body = printed.split("\n", 1)[1] if "\n" in printed else ""
    if ended and starts:
        body = printed[printed.index("\n") + 1:starts[-1]]
    # The capture as it stands after the cat: the log holds the command
    # line that started it, which the capture before the typing did not.
    capture = guest.transcript().replace("\r", "")
    at = capture.find("[ INFO]: ")
    capture = capture[at:] if at >= 0 else ""
    # cat ends a console line that did not end in one with a newline of its own.
    same = bool(body) and (capture.startswith(body) or capture.startswith(body[:-1]))
    if body and not same:
        line, ours, theirs = first_difference(body, capture)
        print(f"     first difference at line {line}:\n       cat:    {ours!r}\n       serial: {theirs!r}")
    check(same, f"what it printed is the serial capture from the kernel's first byte ({len(body)} bytes)")
    check(body.rstrip("\n").endswith("cat /proc/log"), "and it reaches its own command line: the log ends where the read began")

    remote = peer_read_all("/proc/log")
    # Each side's `\r` taken out, as step 1's comparison does: the ring keeps
    # what it was given, cond's own `\r\n`s among it.
    remote = remote.replace("\r", "") if remote is not None else None
    # Against the capture after the peer's read, which the log it read ends inside.
    after = guest.transcript().replace("\r", "")
    after = after[after.find("[ INFO]: "):] if "[ INFO]: " in after else ""
    alike = bool(remote) and after.startswith(remote)
    if remote and not alike:
        line, ours, theirs = first_difference(remote, after)
        print(f"     first difference at line {line}:\n       peer:   {ours!r}\n       serial: {theirs!r}")
    check(alike, f"a peer trusted as root reads it over the export, the capture from the kernel's first byte "
                 f"({len(remote) if remote else 0} bytes)")
    check(remote is not None and "cat /proc/log" in remote and len(remote) > len(body),
          "the peer's read ends later than the console's, past its command line")
    refused, _ = peer_read("/proc/log", 0, user="guest")
    check(refused.strip() == f"status: ERROR {FS_ERR_PERM}", f"a peer acting as `guest` is refused, a permission error: {refused.strip()!r}")

    guest.type_line("logout")
    PROMPT = r"\$ "
    if not check(guest.run([("login:", "user"), ("assword", "user"), (PROMPT, "")]), "the ordinary `user` logs in"):
        return
    sh("mount -p /proc")
    out = sh("cat /proc/log") or ""
    check("permission denied" in out, f"user's `cat /proc/log` is refused: {out.strip()[-60:]!r}")
    said = sh("logprobe") or ""
    check("logprobe: denied" in said, f"user's LOG_READ is denied: {said.strip()[-40:]!r}")


def main() -> int:
    if os.path.exists(MONITOR):
        os.unlink(MONITOR)
    if os.path.exists(DUMP):
        os.unlink(DUMP)
    guest = drive_qemu.Guest(IMAGE, extra_args=(
        "-monitor", f"unix:{MONITOR},server,nowait",
        "-netdev", f"user,id=net0,hostfwd=tcp::{PORT}-:564",
        "-device", "virtio-net-device,netdev=net0",
    ), label=f"{RIG}: ")
    ring = None
    before = ""
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"),
                            (PROMPT, "echo boot-log-mark"), (PROMPT, "")])
        out = guest.transcript()
        m = ANNOUNCE.search(out)
        if driven and m:
            addr, size, head, count_at = int(m.group(1), 16), int(m.group(2)), int(m.group(3)), int(m.group(4))
            # Quoted: unquoted, HMP's expression parser reads the path's
            # leading `/` as a division of the size.
            # What the serial line had shown before the dump: the ring must
            # hold all of it. Bytes that arrive after may be in the ring or
            # not, so the capture read after the dump bounds it from above.
            before = guest.transcript()
            try:
                answer = monitor(f'pmemsave {addr:#x} {count_at + 8} "{DUMP}"')
            except OSError as e:
                answer = f"no answer: {e}"
            for _ in range(50):
                if os.path.exists(DUMP) and os.path.getsize(DUMP) == count_at + 8:
                    break
                time.sleep(0.1)
            if os.path.exists(DUMP) and os.path.getsize(DUMP) == count_at + 8:
                with open(DUMP, "rb") as fh:
                    raw = fh.read()
                ring = (raw, size, head, int.from_bytes(raw[count_at:count_at + 8], "little"))
            else:
                said = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", answer).split("\n", 1)[-1].strip()
                guest.report(f"pmemsave left no dump of {count_at + 8} bytes (monitor said: {said[-300:]!r})")
        # Step 2's checks, after the dump: what they type is past the ring
        # the dump compared.
        if driven:
            proc_log(guest)
        out = guest.transcript()
        faults = guest.aborts()
    finally:
        guest.stop()
    with open(TRANSCRIPT, "w") as fh:
        fh.write(out)
    if drive_qemu.boot_stalled(RIG, "boot", out, faults):
        return drive_qemu.verdict(RIG, 0, 1)

    check(driven, "the boot reaches a login and the shell runs `echo boot-log-mark`")
    check(m is not None, "the kernel says where its boot log ring is")
    check(ring is not None, "QEMU's monitor dumps the ring from guest memory")
    text = ""
    if ring:
        raw, size, head, written = ring
        check(0 < written <= head, f"the boot fits the ring's kept head ({written} bytes written, {head} kept)")
        text = raw[:min(written, head)].decode(errors="replace")
    check("Ouroboros kernel: loaded shell program" in text, "the ring holds a line from before the exit (the kernel's logger)")
    check("Ouroboros kernel: boot services exited" in text, "the ring holds a line from after the exit (with_console)")
    check("\nboot-log-mark\n" in text.replace("\r", ""), "the ring holds the shell's output (CON_WRITE)")
    # The serial capture from the kernel's first line on, found in the
    # capture and not in the ring: anchored on the ring's own first line, a
    # ring missing its start matched the capture from a later point (the
    # control with the logger not recording, 2026-12-05).
    ring_text = text.replace("\r", "")
    serial = out.replace("\r", "")
    # The kernel's first byte is its logger's `[ INFO]: `, which the firmware
    # never prints; anchored at the line's start, a firmware fragment left on
    # that line would be taken for the kernel's (the review of step 1).
    at = serial.find("[ INFO]: ")
    # QEMU's own line on the stop is the capture's, not the guest's.
    serial_tail = re.sub(r"qemu-system-\S+: terminating on signal \d+.*\n?$", "", serial[at:]) if at >= 0 else ""
    shown = before.replace("\r", "")
    shown_tail = shown[shown.find("[ INFO]: "):] if "[ INFO]: " in shown else ""
    # The ring is the capture's bytes from the kernel's first, holding at
    # least what was shown before the dump and no byte the capture lacks.
    same = at >= 0 and serial_tail.startswith(ring_text) and len(ring_text) >= len(shown_tail)
    if ring_text and not same:
        line, ours, theirs = first_difference(ring_text, serial_tail)
        print(f"     first difference at line {line}:\n       ring:   {ours!r}\n       serial: {theirs!r}")
        print(f"     ring {len(ring_text)} bytes, the capture {len(shown_tail)} before the dump and {len(serial_tail)} after")
    check(same, f"the serial capture from the kernel's first byte is the ring, byte for byte ({len(ring_text)} bytes)")
    check(faults == 0, f"no fault lines in QEMU's trace ({faults})")
    print(f"transcript: {os.path.relpath(TRANSCRIPT, ROOT)}, dump: {os.path.relpath(DUMP, ROOT)}")
    return drive_qemu.verdict(RIG, sum(1 for ok, _ in checks if not ok), 0)


if __name__ == "__main__":
    sys.exit(main())
