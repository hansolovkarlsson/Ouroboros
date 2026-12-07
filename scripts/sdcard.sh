#!/bin/sh
# Stage the Raspberry Pi 4 / Pi 400 boot card: the pftf UEFI firmware at the
# root of a FAT volume, and Ouroboros's ESP tree (build/esp) on top of it. Or,
# with STICK=1, the USB stick that is the Pi's disk once the kernel runs.
# docs/testing/testing-pi4.md section 4 is the guide; this is its procedure as
# one command.
#
# Usage (normally via `make sdcard`, which stages build/esp first):
#   SDCARD=/Volumes/OUROBOROS ./scripts/sdcard.sh
#   SDCARD=/Volumes/OUROBOROS KEEP_ETC=1 ./scripts/sdcard.sh   # keep the card's /etc
#   SDCARD=/Volumes/OUROBOROS FIRMWARE=1 ./scripts/sdcard.sh   # reinstall the firmware
#   SDCARD=/Volumes/OUROBOROS EJECT=1 ./scripts/sdcard.sh      # eject when done
#   STICK=1 SDCARD=/Volumes/STICK ./scripts/sdcard.sh          # a USB stick (make stick)
#
# STICK=1 stages a USB stick instead, the Pi's root beside a card this
# staged, whose one partition is the firmware's and never written (a card
# `make bootstick PI=1` staged carries its own root and needs no stick;
# testing-pi4.md section 4): fsd mounts it, and /bin, /etc and /man come
# from it. Differences from
# a card:
#   - no firmware, and no EFI tree: the kernel and the boot programs are the
#     card's, nothing at runtime reads EFI from the disk, and a stick with
#     its own EFI/BOOT/BOOTAA64.EFI could be booted by the firmware in the
#     card's place, running a stale kernel;
#   - FAT32 or exFAT (what fsd mounts and macOS writes), on the FIRST
#     partition of an MBR disk, since fsd mounts the first partition it can
#     probe and a GUID-scheme stick from Disk Utility has a hidden EFI
#     partition there;
#   - "already ours" is a .ouroboros-stick file at the root, written before
#     anything is copied, so an interrupted first run is still ours on the
#     next; a volume with RPI_EFI.fd (a card) is refused;
#   - etc is KEPT by default (KEEP_ETC=0 re-stages it), since the stick is
#     where accounts and passwords made on the Pi live.
#
# It NEVER formats. Erasing a disk takes a /dev/diskN, and a wrong N erases
# some other disk; that step stays by hand (testing-pi4.md section 4). What
# this writes to must already be a mounted FAT volume (FAT32 or exFAT for a
# stick) on removable or external media, and must be empty or already ours
# (RPI_EFI.fd at a card's root, .ouroboros-stick at a stick's).
#
# The firmware is installed only when the card has none (or FIRMWARE=1). The
# pftf firmware has no NVRAM: its settings (the 3 GB limit, ACPI/devicetree
# mode, testing-pi4.md section 5) and every UEFI variable are stored INSIDE
# RPI_EFI.fd on the card (edk2-platforms'
# Platform/RaspberryPi/RPi4/Readme.md, "NVRAM"; the pftf zip's own readme does
# not say). Overwriting it on every update would silently reset them. (The
# boot counter is not among them on the Pi: its variable reads absent on every
# boot, so EFI/ORBS/BOOTID.TXT is its only store; see bootcounter.py.) A
# reinstall also keeps an existing config.txt, since that is where Risk 3's
# UART overlay is set by hand.
#
# What Ouroboros owns on the card is computed from build/esp, not listed here:
# every top-level entry except EFI, plus every entry under EFI (not on a
# stick). Those are
# replaced whole, so a program dropped from the tree also leaves the card.
# Two are state, not build output:
#   etc    re-staged by default (the dev passwd, shadow, group and cluster
#          files, like every other image target) on a card; kept by default
#          on a stick, where it holds the accounts made on the Pi. KEEP_ETC=1
#          keeps the files there and only adds the ones a newer tree
#          introduced; KEEP_ETC=0 re-stages.
#   Users  the home directories: only the ones missing are created, never
#          replaced, since they hold what was made on the Pi.
# And one file inside EFI/ORBS: BOOTID.TXT, the boot counter, keeps the larger
# of the card's value and the build's (scripts/bootcounter.py, in place()).
# Anything else on the card (the firmware's files, a user's own) is untouched.
set -eu

# The pinned firmware release, in scripts/pftf.env; scripts/pftf.sh fetches
# and checks it, for this script and scripts/bootstick.py alike, so a card
# and a one-disk Pi stick get the same one.
. "$(dirname "$0")/pftf.env"

ESP_DIR="${ESP_DIR:-build/esp}"
CACHE_DIR="${CACHE_DIR:-build/cache}"
SDCARD="${SDCARD:-}"
FIRMWARE="${FIRMWARE:-0}"
EJECT="${EJECT:-0}"
STICK="${STICK:-0}"
# The machine the build was named as, set by the Makefile only when given on
# make's command line (Pi net step 10a), as scripts/bootstick.py takes them.
CLUSTER_NODE="${CLUSTER_NODE:-}"
CLUSTER_NET="${CLUSTER_NET:-}"

if [ "$STICK" = 1 ]; then
    ME=stick; MARKER=.ouroboros-stick; WHAT="an Ouroboros stick"
    KEEP_ETC="${KEEP_ETC:-1}"
else
    ME=sdcard; MARKER=RPI_EFI.fd; WHAT="a Pi card"
    KEEP_ETC="${KEEP_ETC:-0}"
fi
die() { echo "$ME: $*" >&2; exit 1; }

# --- The volume: refuse anything that does not look like one. ---------------

[ -n "$SDCARD" ] || die "set SDCARD to the mounted volume, e.g. make sdcard SDCARD=/Volumes/OUROBOROS, make stick STICK=/Volumes/STICK"
[ -d "$SDCARD" ] || die "$SDCARD is not a directory (is it mounted?)"
CARD=$(cd "$SDCARD" && pwd -P)
case "$CARD" in
    /Volumes/*/*|/Volumes/) die "$CARD is not a volume's mount point (expected /Volumes/<name>)" ;;
    /Volumes/*) ;;
    *) die "$CARD is not under /Volumes; refusing" ;;
esac

INFO=$(diskutil info "$CARD" 2>/dev/null) || die "diskutil knows no volume at $CARD"
field() { printf '%s\n' "$INFO" | sed -n "s/^ *$1: *//p" | head -n 1; }
MOUNT=$(field 'Mount Point')
[ "$MOUNT" = "$CARD" ] || die "$CARD is not a mount point (diskutil reports '$MOUNT')"
FS=$(field 'File System Personality')
if [ "$STICK" = 1 ]; then
    case "$FS" in
        "MS-DOS FAT32"|ExFAT) ;;
        *) die "$CARD is '$FS'; fsd mounts FAT32 or exFAT from a stick (in Disk Utility: MS-DOS (FAT) on a stick over 2 GB, or ExFAT, with the Master Boot Record scheme)" ;;
    esac
    DEV=$(field 'Device Identifier')
    WHOLE=$(field 'Part of Whole')
    SCHEME=$(diskutil info "$WHOLE" 2>/dev/null | sed -n 's/^ *Content (IOContent): *//p' | head -n 1)
    [ "$SCHEME" = FDisk_partition_scheme ] && [ "$DEV" = "${WHOLE}s1" ] || \
        die "$CARD is $DEV on a '$SCHEME' disk; fsd mounts the first partition it can, so the stick must be partition 1 of a Master Boot Record disk (Disk Utility's GUID scheme puts a hidden EFI partition first)"
    [ ! -e "$CARD/RPI_EFI.fd" ] || die "$CARD holds RPI_EFI.fd: it is a Pi card, not a stick (make sdcard stages a card)"
else
    case "$FS" in
        MS-DOS*) ;;
        *) die "$CARD is '$FS', not FAT; the Pi's boot ROM reads FAT only" ;;
    esac
fi
REMOVABLE=$(field 'Removable Media')
LOCATION=$(field 'Device Location')
[ "$REMOVABLE" = "Removable" ] || [ "$LOCATION" = "External" ] || \
    die "$CARD is on fixed internal media (Removable Media: $REMOVABLE, Device Location: $LOCATION); refusing"

# A machine named on the command line with the volume's etc kept: the kept
# etc would keep its old /etc/cluster beside the build's new /etc/net, a
# board at one machine's address signing as another, saying nothing. As
# bootstick refuses the same with its carry on. Before anything is written.
if [ -n "$CLUSTER_NODE$CLUSTER_NET" ] && [ "$KEEP_ETC" = 1 ] && [ -e "$CARD/etc" ]; then
    die "${CLUSTER_NODE:+CLUSTER_NODE=$CLUSTER_NODE }${CLUSTER_NET:+CLUSTER_NET=$CLUSTER_NET }names the identity this volume is to get, and KEEP_ETC=1 would keep its old /etc/cluster: give KEEP_ETC=0 as well (its etc is then the build's)"
fi

# Empty, or already ours ($MARKER at its root). The names macOS itself
# leaves on a fresh FAT volume do not count as contents.
if [ ! -e "$CARD/$MARKER" ]; then
    OTHER=$(ls -A "$CARD" | grep -v -x -E '\._.*|\.DS_Store|\.Spotlight-V100|\.fseventsd|\.Trashes|\.TemporaryItems|\.VolumeIcon\.icns|\.metadata_never_index|\.apdisk|System Volume Information' || true)
    [ -z "$OTHER" ] || die "$CARD is neither empty nor $WHAT (no $MARKER), and holds: $(echo $OTHER); refusing"
fi

[ -f "$ESP_DIR/EFI/ORBS/INIT.CFG" ] || die "$ESP_DIR is not a staged Ouroboros ESP tree (run make esp)"

# A stick is marked as ours before anything is copied, so a run that stops
# partway (a full stick, a pulled cable) leaves one the next run accepts.
if [ "$STICK" = 1 ] && [ ! -e "$CARD/$MARKER" ]; then
    printf 'An Ouroboros stick, staged by make stick (scripts/sdcard.sh).\n' > "$CARD/$MARKER"
fi

# --- Firmware: pinned, checksummed, cached, installed once. -----------------

if [ "$STICK" = 1 ]; then
    FW_NOTE="none (a stick)"
elif [ ! -e "$CARD/RPI_EFI.fd" ] || [ "$FIRMWARE" = 1 ]; then
    if [ -e "$CARD/RPI_EFI.fd" ]; then
        echo "sdcard: FIRMWARE=1: reinstalling; this resets the firmware's settings and UEFI variables"
    fi
    FW_ZIP_PATH=$(CACHE_DIR="$CACHE_DIR" "$(dirname "$0")/pftf.sh") || die "the firmware could not be fetched or checked (above)"
    # Names exactly as shipped: the pftf readme says renaming them breaks boot.
    if [ -e "$CARD/config.txt" ]; then
        unzip -o -q "$FW_ZIP_PATH" -x config.txt -d "$CARD"
        echo "sdcard: config.txt kept (edit or delete it by hand to take the shipped one)"
    else
        unzip -o -q "$FW_ZIP_PATH" -d "$CARD"
    fi
    rm -f "$CARD/Readme.md"
    FW_NOTE="installed pftf $FW_VERSION"
else
    FW_NOTE="kept (RPI_EFI.fd present; FIRMWARE=1 reinstalls pftf $FW_VERSION)"
fi

# --- Ouroboros on top. ------------------------------------------------------

# One owned entry: $1 is its path relative to the ESP root.
place() {
    [ -n "$1" ] || die "internal: empty entry name"
    case "$1" in
        include)
            # The C headers (step 6 of the C-hosting plan) are read through
            # fsd from the root, and beside a stick the root is the stick
            # (a card this stages is the firmware's partition alone, which
            # gives way to a stick), so only the stick holds them; the card
            # would carry 168 files nothing reads (the review of #225).
            [ "$STICK" = 1 ] || return 0 ;;
        etc)
            if [ "$KEEP_ETC" = 1 ] && [ -e "$CARD/etc" ]; then
                # Only files the card lacks are added. Not `cp -n`: macOS's
                # exits 1 when it skips one, which `set -e` turns into a
                # silent abort halfway through the card.
                (cd "$ESP_DIR" && find etc -type f) | while IFS= read -r f; do
                    if [ ! -e "$CARD/$f" ]; then
                        mkdir -p "$CARD/${f%/*}"
                        cp -X "$ESP_DIR/$f" "$CARD/$f"
                    fi
                done
                echo "$ME: etc kept (KEEP_ETC=1), missing files added"
                return
            fi
            if [ -e "$CARD/etc" ]; then
                if [ "$STICK" = 1 ]; then
                    echo "$ME: etc re-staged (KEEP_ETC=0): accounts and passwords made on the Pi are reset"
                else
                    echo "$ME: etc re-staged (KEEP_ETC=1 keeps the card's)"
                fi
            fi ;;
        Users)
            for home in "$ESP_DIR/Users"/*; do
                [ -e "$home" ] || continue
                if [ ! -e "$CARD/Users/${home##*/}" ]; then
                    mkdir -p "$CARD/Users"
                    cp -R -X "$home" "$CARD/Users/"
                fi
            done
            return ;;
    esac
    # Copy first, then swap, so a failed copy (a full card, a pulled reader)
    # leaves the old entry, EFI/BOOT's loader included, in place.
    #
    # A run cut off between the swap's rm and mv leaves the entry only as
    # $1.sdnew, and whole, since the rm comes after the copy finished. That
    # swap is finished first, so the old entry is back where it belongs
    # before anything is removed: the leftover is never deleted while it is
    # the card's only copy (the second review of #417: it once was, and a
    # failure after that lost the boot counter it held).
    if [ ! -e "$CARD/$1" ] && [ -e "$CARD/$1.sdnew" ]; then
        mv "$CARD/$1.sdnew" "$CARD/$1"
        echo "$ME: $1 restored from $1.sdnew, an earlier run cut off mid-swap"
    fi
    rm -rf "${CARD:?}/$1.sdnew"
    cp -R -X "$ESP_DIR/$1" "$CARD/$1.sdnew"
    # EFI/ORBS holds the boot counter, BOOTID.TXT, which on the Pi is the
    # counter's only store, and the build's record is always 0: copied as it
    # is, it would start the count again and let a boot hand out a number an
    # earlier one had. So the new copy takes the larger of its own value and
    # the card's before the swap (scripts/bootcounter.py, the one host-side
    # copy of the kernel's record rule, which bootstick.py shares).
    if [ "$1" = EFI/ORBS ]; then
        python3 "$(dirname "$0")/bootcounter.py" carry "$CARD/$1.sdnew/BOOTID.TXT" \
            "$CARD/$1/BOOTID.TXT"
    fi
    rm -rf "${CARD:?}/$1"
    mv "$CARD/$1.sdnew" "$CARD/$1"
}

for entry in "$ESP_DIR"/*; do
    rel=${entry#"$ESP_DIR"/}
    [ "$rel" = EFI ] && continue
    place "$rel"
done
if [ "$STICK" != 1 ]; then
    mkdir -p "$CARD/EFI"
    for entry in "$ESP_DIR"/EFI/*; do
        place "${entry#"$ESP_DIR"/}"
    done
fi

# FAT holds no xattrs, so macOS spills them into ._* sidecars; -X above avoids
# most, this catches the rest. The directories are macOS's own bookkeeping,
# which fsd would list at the root. The same set `make image` strips, but
# best-effort here: `make image` works on an image attached -nobrowse, and
# this is a live card that Spotlight may be indexing, which makes macOS refuse
# to remove .Spotlight-V100 ("Operation not permitted"). Leftovers are only
# clutter in `ls /` on the Pi, never a reason to stop before sync and eject.
find "$CARD" \( -name '._*' -o -name '.DS_Store' \) -delete 2>/dev/null || true
for d in .fseventsd .Trashes .Spotlight-V100; do
    rm -rf "${CARD:?}/$d" 2>/dev/null || echo "$ME: $d left on $CARD (macOS holds it while mounted; harmless)"
done
sync

echo "$ME: $CARD staged from $ESP_DIR"
echo "$ME: firmware $FW_NOTE"
if [ "$EJECT" = 1 ]; then
    diskutil eject "$CARD"
else
    echo "$ME: not ejected; run diskutil eject $CARD (or pass EJECT=1)"
fi
