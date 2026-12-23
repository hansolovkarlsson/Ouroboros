#!/usr/bin/env python3
"""`netd` takes its address from a DHCP server when `/etc/net` says `address dhcp`.

DHCP, step 1 (`docs/roadmap/roadmap-dhcp.md`), written before the client.
Three boots of a copy of the ext2 image, `/etc/net` put in by debugfs:

1. **A lease.** `/etc/net` is `address dhcp`, and QEMU's user network runs
   at `10.0.5.0/24` with its DHCP server handing out `10.0.5.40`
   (`net=`, `dhcpstart=`): no value netd's defaults hold (`10.0.2.15`,
   gateway `.2`, DNS `.3` of `10.0.2.0/24`) can pass for the lease's.
   netd must say it asks, then name `10.0.5.40/24`, gateway `10.0.5.2`, DNS
   `10.0.5.3` and the server the lease came from. The host reaches its HTTP
   server at `10.0.5.40` through a forwarded port, `ping 10.0.5.2` from the
   guest answers, and `tcpdump` (the foreign observer) reads the boot's
   pcap as DISCOVER, OFFER, REQUEST and ACK, in that order, for the
   guest's MAC.
2. **No server** (D2). The same file, with the NIC on a socket netdev that
   nothing listens behind, so no DHCP answer ever comes. netd must say it
   asks and never name an address; `ping 10.0.2.2` says there is no address
   yet, and sends nothing from 0.0.0.0; the pcap holds at least two
   DISCOVERs (the retry at 4 s) and no frame with any other source address.
3. **`address dhcp` beside another line** (D1). The file is refused whole,
   the line named, and netd takes the defaults, reached at `10.0.2.15`.

QEMU's DHCP lease is libslirp's fixed 24 h, so no boot reaches T1:
renewal, rebinding and a lease's end are checked by the `dhcp` crate's host
tests alone (step 2), not here.

Usage:  python3 scripts/test-net-dhcp.py      (make test-net-dhcp builds the image)
Exit status: the number of failed checks.
"""
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drive_qemu)

IMAGE = os.path.join(ROOT, "build", "espext2.img")
COPY = os.path.join(ROOT, "build", "netdhcp.img")
PART = os.path.join(ROOT, "build", "netdhcp-part.img")
CONF = os.path.join(ROOT, "build", "netdhcp-etc-net.txt")
PCAP = os.path.join(ROOT, "build", "netdhcp.pcap")
# The ext2 root's place in espext2.img: mkext2.py's layout, as
# test-net-config.py reads it, checked below by finding /etc/passwd there.
OFF, SIZE = 2048 * 512, 49152 * 512
# QEMU's guest MAC when none is given.
MAC = "52:54:00:12:34:56"
NET, LEASED, GATEWAY, DNS = "10.0.5.0/24", "10.0.5.40", "10.0.5.2", "10.0.5.3"
DEFAULT = "10.0.2.15"
PORT = 5663
# A socket netdev's two ends, neither with anyone behind it.
SOCK_TO, SOCK_FROM = 5671, 5672

DHCP = "address dhcp\n"
# Line 2 is the one beside `address dhcp` (D1).
BESIDE = "address dhcp\nmask 255.255.255.0\n"

ASKING = "netd: /etc/net asks for an address by DHCP"
LEASE = f"netd: address {LEASED}/24, gateway {GATEWAY}, dns {DNS} (a lease from {GATEWAY}"


def debugfs():
    prefix = subprocess.run(["brew", "--prefix", "e2fsprogs"], capture_output=True, text=True).stdout.strip()
    tool = os.path.join(prefix, "sbin", "debugfs")
    if not prefix or not os.access(tool, os.X_OK):
        sys.exit("test-net-dhcp: needs e2fsprogs' debugfs (brew install e2fsprogs)")
    return tool


def make_copy(conf):
    """A copy of the image with `conf` as /etc/net."""
    tool = debugfs()
    shutil.copyfile(IMAGE, COPY)
    with open(COPY, "rb") as f:
        f.seek(OFF)
        open(PART, "wb").write(f.read(SIZE))

    def stat(path):
        return subprocess.run([tool, "-R", f"stat {path}", PART], capture_output=True, text=True).stdout.find("Inode:") >= 0
    if not stat("/etc/passwd"):
        sys.exit("test-net-dhcp: /etc/passwd not found where the ext2 root should be; the layout moved")
    if stat("/etc/net"):
        sys.exit("test-net-dhcp: the image already holds /etc/net")
    open(CONF, "w").write(conf)
    subprocess.run([tool, "-w", "-R", f"write {CONF} /etc/net", PART], capture_output=True, check=True)
    os.unlink(CONF)
    if not stat("/etc/net"):
        sys.exit("test-net-dhcp: debugfs did not write /etc/net")
    with open(COPY, "r+b") as f:
        f.seek(OFF)
        f.write(open(PART, "rb").read())
    os.unlink(PART)


def http(port):
    """Whether the guest's HTTP server serves /etc/passwd through the port."""
    try:
        with urllib.request.urlopen(f"http://localhost:{port}/etc/passwd", timeout=8) as r:
            return b"root" in r.read()
    except Exception:
        return False


def dhcp_messages(pcap):
    """The DHCP message types in the pcap, in order, each with the client
    MAC it names, as tcpdump reads them: the foreign observer."""
    out = subprocess.run(["tcpdump", "-n", "-v", "-r", pcap, "udp port 67 or udp port 68"],
                         capture_output=True, text=True).stdout
    msgs = []
    client = None
    for line in out.splitlines():
        m = re.search(r"Client-Ethernet-Address ([0-9a-f:]+)", line)
        if m:
            client = m.group(1)
        m = re.search(r"DHCP-Message \(53\), length 1: (\w+)", line)
        if m:
            msgs.append((m.group(1), client))
            client = None
    return msgs


def sources(pcap):
    """Every address the pcap's frames say they are from, as tcpdump reads
    them: an IPv4 packet's source, and an ARP request's sender (`tell`), so
    an ARP asked from an address counts as sending from it."""
    out = subprocess.run(["tcpdump", "-n", "-r", pcap, "ip or arp"], capture_output=True, text=True).stdout
    found = set()
    for line in out.splitlines():
        m = re.search(r" IP (\d+\.\d+\.\d+\.\d+)(?:\.\d+)? > ", line) or re.search(r" tell (\d+\.\d+\.\d+\.\d+)", line)
        if m:
            found.add(m.group(1))
    return found


def boot(label, conf, net):
    """A booted guest on a copy of the image with `conf` as /etc/net, its
    NIC's frames dumped to PCAP."""
    for leftover in (COPY, PCAP):
        if os.path.exists(leftover):
            os.unlink(leftover)
    make_copy(conf)
    return drive_qemu.Guest(COPY, label=f"[{label}] ", extra_args=(
        "-netdev", net,
        "-device", "virtio-net-device,netdev=net0",
        "-object", f"filter-dump,id=dump0,netdev=net0,file={PCAP}",
    ))


def wait_text(g, wanted, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline and not all(w in g.transcript() for w in wanted):
        time.sleep(0.2)
    return g.transcript()


def main():
    failed = 0

    def check(label, ok, what):
        nonlocal failed
        print(f"[{'PASS' if ok else 'FAIL'}] {label}: {what}", flush=True)
        failed += 0 if ok else 1

    def lines_of(g):
        return [l for l in g.transcript().splitlines() if l.startswith("netd:") or "ping" in l or "reply" in l or l.startswith("#")][-25:]

    # 1. A lease from QEMU's DHCP server.
    label = "lease"
    g = boot(label, DHCP, f"user,id=net0,net={NET},dhcpstart={LEASED},hostfwd=tcp::{PORT}-{LEASED}:80")
    try:
        text = wait_text(g, ["login:", LEASE], 90)
        check(label, ASKING in text, f"netd says {ASKING!r}")
        check(label, LEASE in text, f"netd says {LEASE!r}...")
        check(label, "netd: WARNING /etc/net" not in text, "no warning about /etc/net")
        check(label, http(PORT), f"the host reaches its HTTP server at {LEASED}")
        g.type_line("root")
        g.run([("assword", "root"), ("# ", f"ping {GATEWAY}"), ("# ", "")])
        check(label, f"reply from {GATEWAY}" in g.transcript(), f"ping {GATEWAY} from the guest answers")
        check(label, g.proc.poll() is None, "the guest is alive at the end")
        if failed:
            print(f"[{label}] the guest's lines:\n  " + "\n  ".join(lines_of(g)), flush=True)
    finally:
        g.stop()
    msgs = dhcp_messages(PCAP) if os.path.exists(PCAP) else []
    kinds = [k for k, _ in msgs]
    check(label, kinds[:4] == ["Discover", "Offer", "Request", "ACK"],
          f"tcpdump reads DISCOVER, OFFER, REQUEST, ACK in order (read: {kinds})")
    check(label, msgs and all(c == MAC for _, c in msgs[:4]), f"each names the guest's MAC {MAC}")

    # 2. No server: nothing ever answers.
    label = "no server"
    g = boot(label, DHCP, f"socket,id=net0,udp=127.0.0.1:{SOCK_TO},localaddr=127.0.0.1:{SOCK_FROM}")
    try:
        text = wait_text(g, ["login:", ASKING], 90)
        check(label, ASKING in text, f"netd says {ASKING!r}")
        g.type_line("root")
        g.run([("assword", "root"), ("# ", "ping 10.0.2.2"), ("# ", "")])
        # Past the retry at 4 s, with a margin for a loaded host.
        time.sleep(12)
        text = g.transcript()
        check(label, "no address yet" in text, "ping says there is no address yet")
        check(label, "netd: address" not in text, "netd never names an address")
        check(label, g.proc.poll() is None, "the guest is alive at the end")
        if failed:
            print(f"[{label}] the guest's lines:\n  " + "\n  ".join(lines_of(g)), flush=True)
    finally:
        g.stop()
    msgs = dhcp_messages(PCAP) if os.path.exists(PCAP) else []
    discovers = sum(1 for k, _ in msgs if k == "Discover")
    check(label, discovers >= 2, f"at least two DISCOVERs on the wire, the first retried ({discovers})")
    src = sources(PCAP) if os.path.exists(PCAP) else set()
    check(label, src == {"0.0.0.0"}, f"every frame netd sent, ARP included, is from 0.0.0.0 (read: {sorted(src)})")

    # 3. `address dhcp` beside another line: refused whole.
    label = "beside"
    g = boot(label, BESIDE, f"user,id=net0,hostfwd=tcp::{PORT}-{DEFAULT}:80")
    refused = "netd: WARNING /etc/net is refused: a line beside address dhcp, at line 2"
    defaults = f"netd: address {DEFAULT}/24, gateway 10.0.2.2, dns 10.0.2.3 (the defaults)"
    try:
        text = wait_text(g, ["login:", refused, defaults], 90)
        check(label, refused in text, f"netd says {refused!r}")
        check(label, defaults in text, f"netd says {defaults!r}")
        check(label, ASKING not in text, "netd does not ask for a lease")
        check(label, http(PORT), f"the host reaches its HTTP server at {DEFAULT}")
        if failed:
            print(f"[{label}] the guest's lines:\n  " + "\n  ".join(lines_of(g)), flush=True)
    finally:
        g.stop()

    for leftover in (COPY, PART, CONF, PCAP):
        if os.path.exists(leftover):
            os.unlink(leftover)
    print(f"test-net-dhcp: {failed} check(s) failed", flush=True)
    return failed


if __name__ == "__main__":
    sys.exit(main())
