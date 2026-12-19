#!/usr/bin/env python3
"""A server's mailbox under a flood: what the others sent still gets in.

Until the plan in docs/roadmap/roadmap-mailbox.md, every task's mailbox
was one ring of four, refused to anyone once full, and every program may
send to the servers. One `send -s 20 2 x` (a flood of fsd) made `exec`,
`ls` and `cat` fail for its 20 s on QEMU (2026-12-19): `ulib::fs_call`
does not retry a refused call.

One boot of the FAT32 image (build/esp.img) on four cores (`-smp 4`), so
the flooders run beside the servers. Checks:

1. As `user`, three `exec /bin/send -s 30 2 flood`: an unprivileged
   program flooding fsd from the other cores. During them:
   - `ls /` lists the root (`EFI`);
   - `echo spawned` runs, a spawn reading its binary through fsd;
   - `write /FLOOD.TXT kept` and `cat /FLOOD.TXT` give the word back.
2. As root, two `exec /bin/send -s 30 5 flood` at accountd; during them
   `passwd nosuchaccount` gets accountd's answer, `no such user`. Two, not
   three, and each round's flooders reaped with `wait` after it: an
   `exec`'d task stays a zombie holding its slot until waited for, and
   three, `passwd` and the first round's left none (`no free task slot`,
   the first runs). Two still fail on main.
3. No server restarted, and the guest alive at the end.

Not checked: cond. A console write cond refuses falls back to the
kernel's PUTC, so the text is the same either way and a check of it could
not fail.

Run it whenever tasks.rs's mailbox, send_message or the mailbox crate
changes. Its transcript is build/test-mailbox-flood.txt.
"""
import importlib.util
import os
import re
import shutil
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
_spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(drive_qemu)

IMAGE = os.path.join(ROOT, "build", "esp.img")
# Booted on a copy: the rig writes /FLOOD.TXT, which must not land in the
# esp.img other rigs and images are made from (the review of #542).
COPY = os.path.join(ROOT, "build", "test-mailbox-flood.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-mailbox-flood.txt")
FLOOD_S = 30
FLOODERS = 3

checks = []


def check(ok, what):
    checks.append((bool(ok), what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)
    return ok


def run(g, command, prompt):
    """`command` typed at `prompt`'s shell; what came back before the next."""
    mark = len(g.transcript())
    g.type_line(command)
    done = g.wait_for(prompt, timeout=30)
    return done, g.transcript()[mark:]


def flood(g, slot, prompt, flooders=FLOODERS):
    """`flooders` senders at `slot`, in the background, each for FLOOD_S.
    Returns when the checks must end by: a margin before the FIRST flooder
    stops, so a check graded inside the flood ran while all of them did
    (the review of #542: counted from the last, it could pass with one
    already stopped), and where the transcript stood before them."""
    mark = len(g.transcript())
    first = time.time()
    for _ in range(flooders):
        g.type_line(f"exec /bin/send -s {FLOOD_S} {slot} flood")
        g.wait_for(prompt, timeout=30)
    time.sleep(2)  # well under way before anything is asked
    return first + FLOOD_S - 2, mark


def floods_end(g, prompt, mark, flooders=FLOODERS):
    """Every flooder's summary and exit, then each reaped: an `exec`'d
    task is a zombie holding its slot until waited for. The flooders' exit
    lines are the ones after the first summary (nothing else runs then),
    in any order: two cores may print their lines interleaved (the review
    of #542: matched as summary-then-exit pairs, one was missed). True
    when all were seen and reaped."""
    deadline = time.time() + FLOOD_S + 60
    slots = []
    while time.time() < deadline:
        text = g.transcript()[mark:]
        first = text.find("send: ")
        sums = re.findall(r"send: \d+ sent, \d+ refused full", text)
        slots = re.findall(r"task (\d+) exited", text[first:]) if first >= 0 else []
        if len(sums) >= flooders and len(slots) >= flooders:
            break
        time.sleep(0.5)
    g.type_line("")
    g.wait_for(prompt, timeout=30)
    reaped = 0
    for slot in slots[:flooders]:
        done, out = run(g, f"wait {slot}", prompt)
        reaped += done and f"task {slot} exited with code" in out
    return reaped == flooders


def main() -> int:
    shutil.copyfile(IMAGE, COPY)
    g = drive_qemu.Guest(COPY, label="test-mailbox-flood: ", extra_args=["-smp", "4"])
    try:
        user = g.run([("login:", "user"), ("assword", "user"), (r"\$ ", "")])
        if check(user, "the guest boots and `user` logs in"):
            by, mark = flood(g, 2, r"\$ ")
            done, out = run(g, "ls /", r"\$ ")
            check(done and "EFI" in out, f"during a flood of fsd, `ls /` lists the root: {out.strip()[-120:]!r}")
            done, out = run(g, "echo spawned", r"\$ ")
            check(done and re.search(r"^spawned\r?$", out, re.M) is not None,
                  f"during it, `echo` is spawned and runs: {out.strip()[-120:]!r}")
            run(g, "write /FLOOD.TXT kept", r"\$ ")
            done, out = run(g, "cat /FLOOD.TXT", r"\$ ")
            check(done and re.search(r"^kept\r?$", out, re.M) is not None,
                  f"during it, a file written is read back: {out.strip()[-120:]!r}")
            check(time.time() < by, "those checks ran inside the flood")
            check(floods_end(g, r"\$ ", mark), "fsd's flooders ended and were reaped")
            g.type_line("exit")
        root = g.run([("login:", "root"), ("assword", "root"), ("# ", "")])
        if check(root, "root logs in after"):
            by, mark = flood(g, 5, "# ", flooders=2)
            mark = len(g.transcript())
            g.type_line("passwd nosuchaccount")
            asked = True
            for prompt in ("New password", "Retype"):
                asked = asked and g.wait_for(prompt, timeout=20)
                if asked:
                    g.type_line("rigpass")
            g.wait_for("# ", timeout=30)
            out = g.transcript()[mark:]
            check(asked and "passwd: no such user" in out,
                  f"during a flood of accountd, `passwd nosuchaccount` gets its answer: {out.strip()[-120:]!r}")
            check(time.time() < by, "that check ran inside the flood")
            check(floods_end(g, "# ", mark, flooders=2), "accountd's flooders ended and were reaped")
        text = g.transcript()
        restarts = re.findall(r"server slot \d+ (?:restarted|wedged)[^\r\n]*", text)
        check(not restarts, f"no server restarted or called wedged: {restarts}")
        check(g.proc.poll() is None, "the guest is alive at the end")
    finally:
        out = g.transcript()
        g.stop()
        with open(TRANSCRIPT, "w") as fh:
            fh.write(out)
    failed = sum(1 for ok, _ in checks if not ok)
    print(f"test-mailbox-flood: {failed} of {len(checks)} check(s) failed", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
