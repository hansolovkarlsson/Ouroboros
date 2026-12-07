#!/usr/bin/env python3
"""make test-log-copy: the boot log's copy on the disk (boot-log step 3,
docs/roadmap/roadmap-boot-log.md; programs/servers/fsd/src/logcopy.rs).

One boot of a copy of build/disk.img, the Pi's layout, whose ext2 root has
/var/log (the Makefile's ROOT_PART, as the Pi's card's; the switch for the copy). Before the boot the
copy's boot counter is raised to 99 in place, so this boot is 100, and
/var/log is given what earlier boots would have left: boot.88 to boot.99,
boot.107 (a number above this boot's), boot.keep and boot.007 (names that
are not a boot's number as fsd spells one), and a stale boot.100 (what a
counter that did not persist would meet). The guest logs in as root, echoes
a mark, and the rig waits 8 s of the guest's time (400 ticks, read with
`uptime`: QEMU's ticks lag the wall clock on a loaded host, so a wall-clock
wait could end before the copy's interval and ping, the review of step 3)
and cuts the power (QEMU stopped, the guest told nothing), as a hang or a
pulled plug would leave the disk. The image's
root is read on the host after with debugfs.

Checks:
- /var/log holds boot.93 to boot.100, boot.107, boot.keep and boot.007:
  every boot.<M> with M + 8 <= 100 removed, nothing else (KEEP is 8);
- boot.100 is root's and 0600;
- boot.100 is the serial capture from the kernel's first byte, byte for
  byte as far as it goes (`\\r` taken out of both, as test-boot-log does),
  so the stale boot.100 was replaced and nothing else written in it;
- it holds the mark's line, echoed 8 s of the guest's time before the
  power went: the copy is at most an interval and a ping behind the
  console, about 3.3 s of the guest's time;
- fsd said no step failed, and QEMU's trace has no fault.

Controls run when it was written (2026-12-06): the tick not called from
fsd's loop, and KEEP's test off by one; each failed the rig.

A firmware stall is INCONCLUSIVE (drive_qemu.boot_stalled). The transcript is
build/test-log-copy.txt.
"""
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
_spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(drive_qemu)
sys.path.insert(0, HERE)
import bootstick  # noqa: E402

RIG = "test-log-copy"
SOURCE = os.path.join(ROOT, "build", "disk.img")
# A copy: the rig rewrites its counter and its /var/log.
IMAGE = os.path.join(ROOT, "build", "test-log-copy.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-log-copy.txt")
PROMPT = "# "
BOOT = 100
KEEP = 8
OLD = range(88, BOOT)
OTHERS = ("boot.107", "boot.keep", "boot.007")
MARK = "log-copy-mark"
WAIT_S = 8
TICKS = re.compile(r"(\d+) ticks since boot")
TICK_MS = 20  # syscall-abi's
WAIT_WALL_S = 120  # the most the rig waits for the guest's 8 s
FAILED = "fsd: the boot log is not kept on the disk"

checks = []


def check(ok, what):
    checks.append((ok, what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}")
    return ok


def debugfs(root_at, request, write=False):
    """debugfs on the copy's root partition, `request` a list of commands
    run from a file, so a name needs no quoting."""
    with tempfile.NamedTemporaryFile("w", suffix=".debugfs", delete=False) as fh:
        fh.write("\n".join(request) + "\n")
        path = fh.name
    try:
        r = subprocess.run([bootstick.tool("debugfs"), *(["-w"] if write else []), "-f", path,
                            f"{IMAGE}?offset={root_at}"], capture_output=True, text=True)
    finally:
        os.unlink(path)
    return r.stdout


def stage():
    """The copy of disk.img, its counter at BOOT - 1 and /var/log as earlier
    boots would leave it. The root's byte offset."""
    shutil.copyfile(SOURCE, IMAGE)
    with open(IMAGE, "rb") as fh:
        parts = bootstick.parse_mbr(fh.read(512))
    esp_at, root_at = parts[0][2] * 512, parts[1][2] * 512
    with open(IMAGE, "r+b") as fh:
        def read(o, n):
            fh.seek(esp_at + o)
            return fh.read(n)
        found = bootstick.fat32_find(read, bootstick.BOOTID_PATH)
        if not found:
            sys.exit(f"{RIG}: {SOURCE} has no {'/'.join(bootstick.BOOTID_PATH)}")
        fh.seek(esp_at + found[0])
        fh.write(b"%020d\n" % (BOOT - 1))
    with tempfile.TemporaryDirectory() as d:
        old = os.path.join(d, "old")
        with open(old, "w") as f:
            f.write("an earlier boot's log\n")
        stale = os.path.join(d, "stale")
        with open(stale, "w") as f:
            f.write("stale: a boot.100 from before\n")
        request = ["cd /var/log"]
        request += [f"write {old} boot.{m}" for m in OLD]
        request += [f"write {old} {name}" for name in OTHERS]
        request += [f"write {stale} boot.{BOOT}"]
        debugfs(root_at, request, write=True)
    return root_at


def listing(root_at):
    return sorted(re.findall(r"^\s*\d+\s+\d+\s+\(\d+\)\s+\d+\s+\d+\s+\d+\s+\S+\s+\S+\s+(\S+)\s*$",
                             debugfs(root_at, ["ls -l /var/log"]), re.M))


def uptime(guest):
    """The guest's tick count, by `uptime`, or None."""
    if not guest.run([("", "uptime"), (TICKS.pattern, ""), (PROMPT, "")]):
        return None
    found = TICKS.findall(guest.transcript())
    return int(found[-1]) if found else None


def wait_guest(guest):
    """Until WAIT_S of the guest's time has passed since now, by its ticks."""
    start = uptime(guest)
    deadline = time.time() + WAIT_WALL_S
    while start is not None and time.time() < deadline:
        time.sleep(1)
        now = uptime(guest)
        if now is None:
            break
        if now - start >= WAIT_S * 1000 // TICK_MS:
            return True
    guest.report(f"!!! the guest's {WAIT_S} s did not pass in {WAIT_WALL_S} s of wall time")
    return False


def main() -> int:
    root_at = stage()
    staged = [n for n in listing(root_at) if n not in (".", "..")]
    want_staged = sorted([f"boot.{m}" for m in OLD] + list(OTHERS) + [f"boot.{BOOT}"])
    if staged != want_staged:
        sys.exit(f"{RIG}: staging /var/log left {staged}, not {want_staged}")
    guest = drive_qemu.Guest(IMAGE, label=f"{RIG}: ")
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"),
                            (PROMPT, f"echo {MARK}"), (rf"\n{MARK}\r?\n", ""), (PROMPT, "")])
        if driven:
            driven = wait_guest(guest)
        out = guest.transcript()
        faults = guest.aborts()
    finally:
        # The power cut: QEMU ends, the guest told nothing.
        guest.stop()
    with open(TRANSCRIPT, "w") as fh:
        fh.write(out)
    if drive_qemu.boot_stalled(RIG, "boot", out, faults):
        return drive_qemu.verdict(RIG, 0, 1)

    check(driven, f"root logs in and `echo {MARK}` runs, then {WAIT_S} s and the power is cut")
    names = [n for n in listing(root_at) if n not in (".", "..")]
    want = sorted([f"boot.{m}" for m in OLD if m + KEEP > BOOT] + list(OTHERS) + [f"boot.{BOOT}"])
    check(names == want, f"/var/log keeps {KEEP} boots' files and the other names"
          + ("" if names == want else f" (has {names}, wants {want})"))
    stat = debugfs(root_at, [f"stat /var/log/boot.{BOOT}"])
    mode = re.search(r"Mode:\s+0?(\d+)", stat)
    user = re.search(r"User:\s+(\d+)", stat)
    check(mode is not None and mode.group(1) == "600" and user is not None and user.group(1) == "0",
          f"boot.{BOOT} is root's and 0600 (mode {mode.group(1) if mode else '?'}, uid {user.group(1) if user else '?'})")
    with tempfile.TemporaryDirectory() as d:
        host = os.path.join(d, "copy")
        debugfs(root_at, [f"dump /var/log/boot.{BOOT} {host}"])
        data = open(host, "rb").read() if os.path.exists(host) else b""
    text = data.decode(errors="replace").replace("\r", "")
    serial = out.replace("\r", "")
    at = serial.find("[ INFO]: ")
    tail = serial[at:] if at >= 0 else ""
    check(bool(text) and tail.startswith(text),
          f"boot.{BOOT} is the serial capture from the kernel's first byte ({len(text)} of {len(tail)} bytes)")
    check(f"\n{MARK}\n" in text, f"boot.{BOOT} holds the mark's line, echoed {WAIT_S} s before the power went")
    check(FAILED not in out, "fsd says no step of the copy failed")
    check(faults == 0, f"no fault lines in QEMU's trace ({faults})")
    print(f"transcript: {os.path.relpath(TRANSCRIPT, ROOT)}, image: {os.path.relpath(IMAGE, ROOT)}")
    return drive_qemu.verdict(RIG, sum(1 for ok, _ in checks if not ok), 0)


if __name__ == "__main__":
    sys.exit(main())
