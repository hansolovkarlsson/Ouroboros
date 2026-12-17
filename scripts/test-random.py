#!/usr/bin/env python3
"""The RANDOM syscall answered by the kernel's generator, on a copy of the image.

    python3 scripts/test-random.py   (or `make test-random`, which builds the image)

SSH's step 2 (`docs/roadmap/roadmap-ssh.md`, D3): `RANDOM` answers from a
ChaCha20 generator in the kernel (`kernel/src/random.rs`), seeded at boot
from the firmware's RNG and a virtio-rng, keyed forward on every call, and
`RANDOM_UNAVAILABLE` on a boot where neither gave a seed.

Three boots, `/bin/randprobe` run in each:
- boots 1 and 2 with a virtio-rng (and so a firmware RNG, which QEMU's
  firmware backs with it): the boot says `random: seeded from the
  firmware's RNG and a virtio-rng`; the probe's two reads differ; neither is
  all zeros; a read of 512 bytes, the most a call may ask, gives 512;
- across boots 1 and 2, the first reads differ: the seed is not fixed;
- boot 3 with no virtio-rng: the boot says `random: NOT SEEDED`, and the
  probe says `unavailable`.
No fault lines in any boot.

Controls (2026-12-16, each failed its own check and no other): the seed
fixed at a constant makes the across-boot check fail; `fill` answering
when unseeded makes boot 3's fail; the key not moved on makes the
within-boot check fail.

What it cannot see, recorded so it is not taken for checked:
- That the generator is keyed from its own firmware draw and not from the
  boot entropy `netd` reads (`BOOT_ID_ENTROPY`). A generator keyed from
  `bootid`'s bytes would pass every check here, since the probe cannot read
  what `netd` reads. The guard is `random::draw_firmware_seed`'s call of
  `bootid::firmware_entropy`, and its module doc; a review that sees the
  generator take `bootid::get().entropy` should refuse it.
- The firmware-only seed, the Pi's case: QEMU's firmware RNG exists only
  with the virtio-rng, so every QEMU boot is both sources or neither. The
  Pi's boot line (`random: seeded from the firmware's RNG`) is its check.
- That key material is wiped: no observer here reads the kernel's memory.

Run it whenever random.rs, the RANDOM syscall, bootid.rs's entropy or the
virtio-rng changes.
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
COPY = os.path.join(ROOT, "build", "test-random.img")
PROBE_END = r"randprobe: (512 gave \S+|unavailable|short read)"


def boot(n, rng):
    """One boot: (transcript, fault count, whether it was driven to the end)."""
    shutil.copyfile(IMAGE, COPY)
    guest = drive_qemu.Guest(COPY, label=f"test-random boot {n}: ", rng=rng)
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"), ("# ", "")])
        if driven:
            guest.type_line("/bin/randprobe")
            driven = guest.wait_for(PROBE_END, timeout=60)
            guest.wait_for(r"\r?\n# ", timeout=30)
        out = guest.transcript()
    finally:
        guest.stop()
    with open(os.path.join(ROOT, "build", f"test-random-{n}.txt"), "w") as fh:
        fh.write(out)
    return out, guest.aborts(), bool(driven)


def reads(out):
    a = re.search(r"randprobe: a ([0-9a-f]{64})", out)
    b = re.search(r"randprobe: b ([0-9a-f]{64})", out)
    return (a.group(1) if a else None), (b.group(1) if b else None)


def main() -> int:
    checks = []
    firsts = []
    for n in (1, 2):
        out, faults, driven = boot(n, rng=True)
        a, b = reads(out)
        firsts.append(a)
        checks += [
            (f"boot {n}: driven to the probe's end", driven),
            (f"boot {n}: seeded from both sources",
             "random: seeded from the firmware's RNG and a virtio-rng" in out),
            (f"boot {n}: two reads, differing", a is not None and b is not None and a != b),
            (f"boot {n}: neither all zeros", bool(a and b) and a != "0" * 64 and b != "0" * 64),
            (f"boot {n}: 512 bytes asked, 512 given", "randprobe: 512 gave 512" in out),
            (f"boot {n}: no fault lines", faults == 0 and "EXCEPTION" not in out),
        ]
    checks.append(("across boots, the first reads differ",
                   None not in firsts and firsts[0] != firsts[1]))
    out, faults, driven = boot(3, rng=False)
    checks += [
        ("boot 3 (no virtio-rng): driven to the probe's end", driven),
        ("boot 3: the boot says it is not seeded", "random: NOT SEEDED" in out),
        ("boot 3: RANDOM answers unavailable", "randprobe: unavailable" in out),
        ("boot 3: no fault lines", faults == 0 and "EXCEPTION" not in out),
    ]
    failed = 0
    for name, ok in checks:
        print(f"{'ok  ' if ok else 'FAIL'} {name}")
        failed += 0 if ok else 1
    print("transcripts: build/test-random-{1,2,3}.txt")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
