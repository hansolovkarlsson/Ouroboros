#!/usr/bin/env python3
"""A spawned program's memory, given back in any order, on a copy of the image.

    python3 scripts/test-spawn-memory.py   (or `make test-spawn-memory`, which builds the image)

Every spawned program takes one 2 MiB region of RAM. Until 2026-12-16 the
kernel handed regions out with a bump cursor down from the top of RAM and
took one back only when it was the most recent (LIFO), leaking it
otherwise, and the cursor had no floor: it never refused. On QEMU's
512 MiB machine the first region already covered the firmware's runtime
memory, and the 31st reached the kernel's own code. Found by reading
(`docs/roadmap/roadmap-ssh.md`, step 0), since an SSH board's sessions end
in any order.

One boot. `stageprobe churn 300` spawns two children and kills the FIRST
one, then the second, 300 times: each round frees a region out of the
order it was taken. Then:

- the probe says `churn done 300` and exits 0;
- `/bin/args after` runs, so spawning still works after it;
- the kernel's boot line names the pool, `runtime regions: N of 2 MiB`,
  with N above the two a round holds and below the churn's 600 spawns,
  so a pool that did not take regions back out of order would have
  refused a spawn before the end;
- no fault lines in QEMU's trace.

Predicted on the old allocator: the churn never finishes (a fault, or a
kernel overwritten by a child's image) within the first forty rounds.
Run it whenever tasks.rs's region pool, spawn, end_task or the
supervisor's restart changes.
"""
import importlib.util
import os
import re
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
_spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(drive_qemu)

IMAGE = os.path.join(ROOT, "build", "esp.img")
COPY = os.path.join(ROOT, "build", "test-spawn-memory.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-spawn-memory.txt")
ROUNDS = 300


def main() -> int:
    shutil.copyfile(IMAGE, COPY)
    churn = f"/bin/stageprobe churn {ROUNDS}"
    guest = drive_qemu.Guest(COPY, label="test-spawn-memory: ")
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"), ("# ", "")])
        if driven:
            guest.type_line(churn)
            driven = guest.wait_for(r"churn done \d+|refused at round|never came back|kill refused|EXCEPTION", timeout=600)
            guest.wait_for(r"\r?\n# ", timeout=30)
        if driven:
            guest.type_line("/bin/args after")
            guest.wait_for(r"argv\[1\] = after", timeout=60)
        out = guest.transcript()
    finally:
        guest.stop()
    faults = guest.aborts()
    with open(TRANSCRIPT, "w") as fh:
        fh.write(out)

    rounds = [int(r) for r in re.findall(r"churn round (\d+)", out)]
    pool = re.search(r"runtime regions: (\d+) of 2 MiB", out)
    slots = int(pool.group(1)) if pool else 0
    checks = [
        ("driven to the churn's end", driven),
        (f"churn done {ROUNDS} (last round reported: {max(rounds) if rounds else 0})", f"churn done {ROUNDS}" in out),
        ("no spawn refused, no child left behind",
         not re.search(r"refused at round|never came back|kill refused", out)),
        ("a spawn after the churn ran", "argv[1] = after" in out),
        (f"the boot named the pool ({slots} regions), fewer than the churn's {2 * ROUNDS} spawns",
         2 < slots < 2 * ROUNDS),
        ("no fault lines", faults == 0 and "EXCEPTION" not in out),
    ]
    failed = 0
    for name, ok in checks:
        print(f"{'ok  ' if ok else 'FAIL'} {name}")
        failed += 0 if ok else 1
    print(f"transcript: {os.path.relpath(TRANSCRIPT, ROOT)}; {drive_qemu.fault_text(faults)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
