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
  with N above the two a round holds and below the churn's 300 rounds.
  A round that did not take its out-of-order region back would lose one
  region, so with N under the round count such a pool runs dry before
  the end (with N above it, a leak could pass; the review of #534);
- the same line counts the slots skipped as not free RAM, at least as many
  as the kernel's own image spans (its `image @` line): a pool that took
  every slot of RAM, as the old cursor did, skips none;
- no fault lines in QEMU's trace.

On the old allocator (2026-12-16, the rig's commit): predicted to fail
inside forty rounds, it halted after 27, at `mmu.rs`'s guard "a rebuild
changes task 6's view while core 0 runs it", the cursor by then below
the firmware's runtime memory and at the kernel's image.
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
SLOT = 2 * 1024 * 1024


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
    pool = re.search(r"runtime regions: (\d+) of 2 MiB.*?, (\d+) skipped as not free", out)
    slots = int(pool.group(1)) if pool else 0
    skipped = int(pool.group(2)) if pool else 0
    # The 2 MiB slots the kernel's own image touches: never free RAM, so
    # the pool must have skipped at least that many.
    image = re.search(r"image @ (0x[0-9a-f]+)\.\.(0x[0-9a-f]+)", out)
    image_slots = 0
    if image:
        lo, hi = int(image.group(1), 16), int(image.group(2), 16)
        image_slots = (hi - 1) // SLOT - lo // SLOT + 1
    checks = [
        ("driven to the churn's end", driven),
        (f"churn done {ROUNDS} (last round reported: {max(rounds) if rounds else 0})", f"churn done {ROUNDS}" in out),
        ("no spawn refused, no child left behind",
         not re.search(r"refused at round|never came back|kill refused", out)),
        ("a spawn after the churn ran", "argv[1] = after" in out),
        (f"the boot named the pool ({slots} regions), fewer than the churn's {ROUNDS} rounds",
         2 < slots < ROUNDS),
        (f"the pool skipped {skipped} slots as not free, at least the {image_slots} the kernel's image spans",
         image_slots > 0 and skipped >= image_slots),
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
