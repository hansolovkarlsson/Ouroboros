#!/usr/bin/env python3
"""A download onto a guest through `/net/tcp`, whole: Pi net step 10b.

    python3 scripts/test-dial-download.py   (or `make test-dial-download`)

On 2026-12-08 a Pi 4 ran `dial /net 192.168.77.1 8000 GET /big.bin
HTTP/1.0 > /big.out` against a 4 MiB file the Mac served, and kept 969
bytes of 4194501: the header and the first 768 bytes of the body, each
right, and `dial` exited 0. A `/net/tcp` connection advertised a window of
64240 bytes over a receive buffer of 768, so the sender sent what it was
told it might, `netd` dropped all that did not fit, and the sender waited
out its retransmit timer while `dial` stopped after 200 empty polls. No rig
had moved more than one small reply through `dial`.

One boot of a copy of build/disk.img (an ext2 root, where the output is
written and read back after) on QEMU's user network, whose 10.0.2.2 is this
host. The guest's TCP peer is SLIRP's, QEMU's own BSD-derived stack, which
relays to the host's servers over ordinary sockets: a real stack's persist
and silly-window behaviour, but not the Mac's, which only the board run
meets (the second review of step 10b). Two host servers, each on a port
the OS gives it:

  exact    `http.server` serving EXACT bytes of random data. The guest runs
           `dial /net 10.0.2.2 <port> GET /<file> HTTP/1.0 > /dl.out`;
           after the boot `debugfs` dumps `/dl.out`, whose body (after the
           header's blank line) must equal the file byte for byte, and
           `dial` must have exited 0. EXACT is under the shell's capture
           (`>` holds a command's output in the shell's heap, 1 MiB less
           its 8 KiB spawn buffer, and writes nothing past it): the
           shell's limit, not the network's, and its own roadmap item.
  large    the same server, LARGE bytes, through `dial ... | wc -c`, a
           pipe, which streams: `wc`'s byte count must be the file's plus
           the header's exact length, which the rig reads first by asking
           the server itself.
  silent   a server that sends a header and STALL_BYTES of data, then
           holds the connection open, sending nothing, until the rig
           has seen `dial` give up (or SILENT_WAIT_S has passed). The
           guest runs `dial` into `/stall.out`; it must give up with its
           line, exit 1, and the STALL_BYTES it got must be in the file,
           right. Before step 10b it exited 0, as if the file were whole.
  reset    a server that sends a header and RESET_BYTES of data, waits
           RESET_AFTER_S, and closes with SO_LINGER 0, a RST, which SLIRP
           relays to the guest as one (its soread drops a connection on
           ECONNRESET). The guest runs `dial` into `/reset.out`; it must
           say the connection was reset, not closed, exit 1, and what it wrote must be
           a start of the data, not empty. Before 2026-12-14 a reset read
           `Closed`, as a clean end does, and `dial` exited 0.

The controls, each run once by hand and failing the rig (recorded in
make-targets.md): `netd` advertising its fixed window again (the whole
case), `dial`'s old loop (both cases), `netd` answering `Closed` for a
reset connection again (the reset case), and `netd` marking the peer's FIN
a cut too (the whole case, a whole file with exit 1).

A firmware stall is INCONCLUSIVE (drive_qemu.boot_stalled). The transcript
is build/test-dial-download.txt. Needs e2fsprogs. Run it whenever netd's
dial engine (`Wire`, `dial_on_segment`, `dial_file_op`, the window), a
`/net/tcp` status (`dialslots::State::status`, `Wire::cut_short` and its
callers), the `dial` program or `build_tcp_generic` changes.
"""
import hashlib
import http.server
import importlib.util
import os
import re
import shutil
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
_spec = importlib.util.spec_from_file_location("drive_qemu", os.path.join(HERE, "drive-qemu.py"))
drive_qemu = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(drive_qemu)
import bootstick  # noqa: E402

RIG = "test-dial-download"
SOURCE = os.path.join(ROOT, "build", "disk.img")
IMAGE = os.path.join(ROOT, "build", "test-dial-download.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-dial-download.txt")
PROMPT = "# "
# The shell's capture is 256 heap pages less SPAWN_READ: 1040384 bytes.
EXACT = 960 << 10
LARGE = 4 << 20
WHOLE_WAIT_S = 600
STALL_BYTES = 65536
# dial's DIAL_SILENT_S is 10 s of the guest's ticks, which run behind the
# wall clock under a loaded host (a 12 s reap has taken over 40 s of wall):
# the server holds the connection until dial's line is seen, so it never
# closes first, and the wait for that line is generous.
SILENT_WAIT_S = 180
GIVE_UP = "dial: nothing from the peer for 10 s"
RESET_BYTES = 65536
# Long enough for the first of the data to reach the guest before the RST,
# so the file has something to check; a RST any sooner is still a reset.
RESET_AFTER_S = 3
WAS_RESET = "dial: the connection was reset, not closed"
FILE = "dl.bin"
BIG = "big.bin"

checks = []


def check(ok, what):
    checks.append((ok, what))
    print(f"{'ok  ' if ok else 'FAIL'} {RIG}: {what}", flush=True)


def debugfs(root_at, request):
    r = subprocess.run([bootstick.tool("debugfs"), "-R", request, f"{IMAGE}?offset={root_at}"],
                       capture_output=True, text=True)
    return r.stdout


def dump(root_at, path, into):
    """The bytes of `path` on the copy's root, or b"" if it is not there."""
    host = os.path.join(into, os.path.basename(path))
    debugfs(root_at, f"dump {path} {host}")
    return open(host, "rb").read() if os.path.exists(host) else b""


def body(data):
    at = data.find(b"\r\n\r\n")
    return data[at + 4:] if at >= 0 else b""


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def serve_whole(directory):
    """An http.server on a port the OS picks, kept bound: two picks of a
    free port made and closed could be the same one."""
    handler = lambda *a, **k: Quiet(*a, directory=directory, **k)  # noqa: E731
    srv = socketserver.TCPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def serve_silent(data, release):
    """Answer one request with a header and `data`, then hold the
    connection open, sending nothing, until `release` is set."""
    lst = socket.socket()
    lst.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lst.bind(("127.0.0.1", 0))
    lst.listen(1)

    def run():
        conn, _ = lst.accept()
        conn.recv(4096)
        conn.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 1000000\r\n\r\n" + data)
        release.wait()
        conn.close()
        lst.close()
    threading.Thread(target=run, daemon=True).start()
    return lst.getsockname()[1]


def serve_reset(data):
    """Answer one request with a header and `data`, then reset the
    connection: SO_LINGER on with a zero timeout makes the close a RST."""
    lst = socket.socket()
    lst.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lst.bind(("127.0.0.1", 0))
    lst.listen(1)

    def run():
        conn, _ = lst.accept()
        conn.recv(4096)
        conn.sendall(b"HTTP/1.0 200 OK\r\nContent-Length: 1000000\r\n\r\n" + data)
        time.sleep(RESET_AFTER_S)
        conn.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        conn.close()
        lst.close()
    threading.Thread(target=run, daemon=True).start()
    return lst.getsockname()[1]


def main() -> int:
    shutil.copyfile(SOURCE, IMAGE)
    root_at = bootstick.parse_mbr(open(IMAGE, "rb").read(512))[1][2] * 512
    work = tempfile.mkdtemp(prefix=RIG + "-")
    data = os.urandom(EXACT)
    with open(os.path.join(work, FILE), "wb") as fh:
        fh.write(data)
    with open(os.path.join(work, BIG), "wb") as fh:
        fh.write(os.urandom(LARGE))
    stall = os.urandom(STALL_BYTES)
    srv = serve_whole(work)
    whole_port = srv.server_address[1]
    release = threading.Event()
    silent_port = serve_silent(stall, release)
    cutoff = os.urandom(RESET_BYTES)
    reset_port = serve_reset(cutoff)
    # The header the large case's count includes: its length, from the same
    # server (every field's width is fixed for a given file).
    with socket.create_connection(("127.0.0.1", whole_port)) as c:
        c.sendall(f"GET /{BIG} HTTP/1.0\r\n\r\n".encode())
        head = b""
        while b"\r\n\r\n" not in head:
            more = c.recv(4096)
            if not more:
                sys.exit(f"{RIG}: the host server closed before its header ended ({head!r})")
            head += more
    header_len = head.index(b"\r\n\r\n") + 4

    net = ("-netdev", "user,id=net0", "-device", "virtio-net-device,netdev=net0")
    guest = drive_qemu.Guest(IMAGE, extra_args=net, label=f"{RIG}: ")
    try:
        up = guest.run([("login:", "root"), ("assword", "root"), (PROMPT, "mount -n /net"),
                        ("net mounted at /net", "")])
        whole_ok = silent_ok = large_ok = reset_ok = False
        took = None
        if up and guest.wait_for(PROMPT):
            start = time.time()
            guest.type_line(f"dial /net 10.0.2.2 {whole_port} GET /{FILE} HTTP/1.0 > /dl.out")
            whole_ok = guest.wait_for(r"exited \(code \d+\)[\s\S]*?# ", timeout=WHOLE_WAIT_S)
            took = time.time() - start
            guest.type_line(f"dial /net 10.0.2.2 {whole_port} GET /{BIG} HTTP/1.0 | wc")
            large_ok = guest.wait_for(r"\n *\d+ +\d+ +\d+\s", timeout=WHOLE_WAIT_S) and guest.wait_for(PROMPT)
            guest.type_line(f"dial /net 10.0.2.2 {silent_port} GET /x HTTP/1.0 > /stall.out")
            silent_ok = guest.wait_for(r"exited \(code \d+\)[\s\S]*?# ", timeout=SILENT_WAIT_S)
            release.set()
            guest.type_line(f"dial /net 10.0.2.2 {reset_port} GET /x HTTP/1.0 > /reset.out")
            reset_ok = guest.wait_for(r"exited \(code \d+\)[\s\S]*?# ", timeout=SILENT_WAIT_S)
            guest.type_line("shutdown")
            guest.wait_for("System halted|power|Power", timeout=30)
        out = guest.transcript()
        faults = guest.aborts()
    finally:
        release.set()
        guest.stop()
        srv.shutdown()
    with open(TRANSCRIPT, "w") as fh:
        fh.write(out)
    if drive_qemu.boot_stalled(RIG, "boot", out, faults):
        return drive_qemu.verdict(RIG, 0, 1)

    check(up, "root logs in and `mount -n /net` binds /net")
    whole_part = out.split(f"GET /{FILE}", 1)[-1].split(f"GET /{BIG}", 1)[0]
    large_part = out.split(f"GET /{BIG}", 1)[-1].split(f"{silent_port} GET", 1)[0]
    silent_part = out.split(f"{silent_port} GET", 1)[-1].split(f"{reset_port} GET", 1)[0]
    reset_part = out.split(f"{reset_port} GET", 1)[-1]
    check(whole_ok and "exited (code 0)" in whole_part and GIVE_UP not in whole_part
          and "too large to capture" not in whole_part,
          f"exact: `dial` ends, exit 0, and the shell writes its output"
          + (f" ({took:.0f} s)" if took is not None else ""))
    counts = re.findall(r"^ *(\d+) +(\d+) +(\d+)\s*$", large_part, re.M)
    got_count = int(counts[-1][2]) if counts else None
    check(large_ok and got_count == LARGE + header_len and GIVE_UP not in large_part,
          f"large: `dial ... | wc` counts the {LARGE}-byte file and its {header_len}-byte header "
          f"(counted {got_count})")
    with tempfile.TemporaryDirectory() as d:
        got = body(dump(root_at, "/dl.out", d))
        check(got == data, f"exact: /dl.out's body is the {EXACT}-byte file, byte for byte "
              f"({len(got)} bytes, sha256 {hashlib.sha256(got).hexdigest()[:12]} "
              f"against {hashlib.sha256(data).hexdigest()[:12]})")
        check(silent_ok and GIVE_UP in silent_part and "exited (code 1)" in silent_part,
              "silent: `dial` gives up with its line and exit 1 while the server holds the connection open")
        sgot = body(dump(root_at, "/stall.out", d))
        check(sgot == stall, f"silent: the {STALL_BYTES} bytes sent before the silence are in /stall.out, right "
              f"({len(sgot)} bytes)")
        check(reset_ok and WAS_RESET in reset_part and "exited (code 1)" in reset_part
              and GIVE_UP not in reset_part,
              "reset: `dial` says the connection was reset and exits 1")
        rgot = body(dump(root_at, "/reset.out", d))
        check(0 < len(rgot) <= RESET_BYTES and rgot == cutoff[:len(rgot)],
              f"reset: /reset.out holds a start of the {RESET_BYTES} bytes sent, right ({len(rgot)} bytes)")
    check(faults == 0, f"no fault lines in QEMU's trace ({faults})")
    shutil.rmtree(work, ignore_errors=True)
    print(f"transcript: {os.path.relpath(TRANSCRIPT, ROOT)}")
    return drive_qemu.verdict(RIG, sum(1 for ok, _ in checks if not ok), 0)


if __name__ == "__main__":
    sys.exit(main())
