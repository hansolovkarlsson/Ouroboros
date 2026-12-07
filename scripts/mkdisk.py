#!/usr/bin/env python3
"""Assemble build/disk.img: one disk carrying the boot partition and the root,
the ESP FIRST (one-disk step 4, docs/roadmap/roadmap-one-disk.md).

    partition 1  FAT32 ESP, type 0x0c, bootable: what the firmware boots, and
                 on the Raspberry Pi what its boot ROM reads, which takes
                 only partition 1
    partition 2  ext2 root, type 0x83: what fsd mounts as `/`, the one
                 filesystem where it enforces permissions (decision D1, Hans,
                 2026-10-13)

The opposite order from scripts/mkext2.py's espext2.img, which put the root
first because fsd mounted the first partition it could. Since step 4 the
kernel tells fsd which partition it booted from (BLOCK_BOOT_START) and fsd
passes it over while another mounts, so the conventional order works.

Inputs: build/esp.img (`make image`) for the FAT32 payload and
build/rootpart.img (the Makefile's ROOT_PART: ext2part.img, made by mke2fs,
with /var/log) for the root. The disk is
signed (scripts/disksig.py) before this script returns, so it cannot write
an unsigned one. Run from the repo root; `make disk` runs it.
"""
import os
import sys

import mbrdisk

# The root is ext2part.img with /var/log made in it (the Makefile's
# ROOT_PART, the boot log's copy, roadmap-boot-log.md step 3), as the Pi's
# card's is (bootstick.py).
ESP, ROOT, DST = "build/esp.img", "build/rootpart.img", "build/disk.img"

for f in (ESP, ROOT):
    if not os.path.exists(f):
        sys.exit(f"{f} not found - run `make disk`")

layout = mbrdisk.assemble(DST, mbrdisk.one_disk(mbrdisk.esp_payload(ESP), mbrdisk.ext2_payload(ROOT)))
(esp_start, esp_sectors), (root_start, root_sectors) = layout
print(f"wrote {DST}: FAT32 ESP @ LBA {esp_start}, {esp_sectors} sectors; "
      f"ext2 root @ LBA {root_start}, {root_sectors} sectors")
