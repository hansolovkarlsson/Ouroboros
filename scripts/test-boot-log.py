#!/usr/bin/env python3
"""The boot log's ring against the serial line (docs/roadmap/roadmap-boot-log.md,
step 1).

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

A firmware stall is INCONCLUSIVE (drive_qemu.boot_stalled). The transcript is
kept in build/boot-log.txt and the dump in build/boot-log.ring. About a
minute. Run it whenever bootlog.rs, console.rs's with_console or Sink, the
logger's format, or logring changes.
"""
import importlib.util
import os
import re
import socket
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
ANNOUNCE = re.compile(r"boot log ring at (0x[0-9a-f]+), (\d+) bytes, the first (\d+) kept, count at \+(\d+)")

checks = []


def check(ok, what):
    checks.append((bool(ok), what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)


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


def main() -> int:
    if os.path.exists(MONITOR):
        os.unlink(MONITOR)
    if os.path.exists(DUMP):
        os.unlink(DUMP)
    guest = drive_qemu.Guest(IMAGE, extra_args=("-monitor", f"unix:{MONITOR},server,nowait"), label=f"{RIG}: ")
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
