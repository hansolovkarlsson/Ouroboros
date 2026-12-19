#!/usr/bin/env python3
"""A `/net/tcp` `connect` on the wire, and the ones `netd` must refuse.

Until 2026-11-22 no rig sent a `connect` to `/net/tcp/N/ctl`: the dial-out
side of `netd` (`dial_file_op`, `parse_connect`, the dial engine) was read
and never run, so the address and port it parses (`netaddr::parse_ip`,
`accounts::parse_dec`, #490) were graded on the host alone.

One boot of the FAT32 image, its NIC on a QEMU socket netdev whose other
end is this script, at 10.0.2.2: the peer `dial` connects to, which builds
and reads every frame itself (the foreign observer). The guest's shell runs
`dial /net <ip> <port> <words>`, which reads `/net/tcp/clone`, writes
`connect ip!port` to the connection's `ctl`, waits for `Established`,
writes the words to `data` and prints what comes back until the peer
closes.

The checks:

1. The boot reaches `netd` and a login, and `mount -n /net` binds `/net`.
2. **A connect.** `dial /net 10.0.2.2 8000 hello`: the guest's SYN goes to
   10.0.2.2 port 8000 exactly; the script answers it, and the request
   arrives whole (`hello` and the CRLF CRLF `dial` ends it with); the
   script's answer, sent with a FIN, is printed by `dial`, and the prompt
   comes back.
3. **Refused, with nothing on the wire.** Each of these `connect`s is
   answered `dial: connect refused`, and no SYN leaves the guest in
   `QUIET_S`: a port past 65535 (65536, 99999), a port that is not a
   number (`80x`), an address part past 255 (`256.0.2.2`), one of four
   digits (`0010.0.2.2`, refused since #490), three parts and five. A
   20-digit port, which wrapped to 80 before #490, does not fit `dial`'s
   8-byte port argument and is not sent: `accounts`'s host test holds it.
4. **Unreachable.** `dial /net 10.0.2.98 8000`: an ARP request for
   10.0.2.98, which nobody answers, no SYN, and `dial` says it was refused.
   Run before the refusals of 3: its ARP wait is the slowest, and 5's
   control needs the last `MAX_DIAL` failures quick.
5. **The slots come back.** After those eight refusals, more than
   `MAX_DIAL` (3) connections' worth, a second good `dial` (port 8001)
   connects and is answered as in 2.
   Only while the last `MAX_DIAL` failures and that clone fall within
   `LEAK_WINDOW_S` of each other, or a leaking `dial`'s slots would be
   idle-reaped in time: a slower run is INCONCLUSIVE.
6. **A closed slot is its client's until it closes it.** `dialprobe
   10.0.2.98!8000`, in one process: clone slot A, `connect` to its `ctl`
   fails (ARP unanswered, netd sets A `Closed`, `NO_FS`), a second
   `connect` to it is refused (`FS_ERROR`: a slot connects once, from
   `Idle`), and the next clone must not be A; after `close` to A's `ctl`,
   the next clone is A again. Before
   the review of #504 netd freed A on `Closed`, so a client's late `close`
   could shut the slot's next owner.
7. **A client that closes before `listen` is read is still handed out.**
   `dialprobe accept 9200 3000` announces and sleeps before reading
   `listen`; in that time the script connects and sends its request with a
   FIN. The read must hand the connection out, request whole: before the
   third review of #504 netd freed it on `Closed` with the request unread.
   While the probe holds that connection `Closed`, the script resends its
   first SYN: it must get no SYN-ACK (before the fifth review that late
   copy was accepted, a connection with no client). Then the client
   reconnects from
   the same port, and the probe's second `listen` read must hand the new
   one out: before the fourth review a bare SYN on a `Closed` slot's
   4-tuple was used up there. Each client's FIN must reach netd before the
   `listen` read it is about (netd's own FIN, sent on taking it, shows it),
   or the run is INCONCLUSIVE.
8. **`serve` gives its listener back.** `MAX_DIAL` (3) runs of `serve`
   that nobody connects to each time out, and a third good `dial` (port
   8002) after them connects: a `Listening` slot is never idle-reaped, so
   before 2026-11-23, when `serve` closed it only on success, the three held
   every slot for the rest of the boot.
9. **A listener's close takes its unhanded connections.** `serve /net
   9100 hi` is sent two SYNs; the first client completes and is served, and
   the second, accepted and never handed out by `listen`, must be reset when
   `serve` closes its listener. The next `serve /net 9101`, on the same slot,
   must time out, not be handed that connection (the review of #505).
10. **A slot is its owner's** (since 2026-12-01). Four pipelines of
   `dialprobe hold <ms> [port] | dialprobe other <ms>`, two tasks:
   `hold` clones slot N and exits after `<ms>` without closing it, and
   `other` is refused N's `status`, `ctl`, `data` and `listen` as not
   found. (a) `hold 22000 10.0.2.2!8003 | other 19000`, this script the
   peer, which sends bytes `hold` never reads and a FIN: `other`'s clone
   19 s on, past the 12 s idle reap (netd's ticks, which run behind the
   wall clock), does not get N while `hold` lives, and gets it back once
   `hold` is gone. Before, the idle reap handed a silent client's number to
   the next clone. (a') `hold 22000 | other 19000`, N never connected:
   empty, it is freed by the idle reap while `hold` lives, and the clone
   19 s on gets it. Both probes sleep their ms in the kernel's ticks as
   well as wall time: on a loaded host 19 s, and once 40 s, of wall time
   came under netd's 600-tick idle period (the second review of #509: kept, two sleeping programs
   held the table). (b) `hold 1500 | other 0`: N is back within
   `BACK_MS` of `hold`'s end, where the idle reap took 12 s. (c) `hold 1500
   9300 | other 0`, N listening: N is back. A dead listener held its slot
   for the boot.
   Since the owner, a `dial` or `serve` that leaks its slot loses it when
   it exits, so checks 5 and 8 hold by that too, and mutating `dial` or
   `serve` to leak no longer turns them red. This check is the one that
   fails when the owner's death stops freeing a slot. (d) `dialprobe
   share`: one task's third clone is refused `BUSY` and its clone after a
   `close` is not. Held by a live owner, slots are no longer reaped idle,
   and before this one program could clone all three and keep them. Its
   first read of `clone` has no room for the number and is refused
   `FS_ERROR`, taking no slot: allocated, it counted against the share and
   the task cloned one slot, not two (the sixth review of #509). Its
   second, at offset 2 with room for the number, answers 0, end of file,
   and takes no slot: before 2026-12-04 netd ignored a clone read's
   offset, so `cat` cloned on every read. Its third, at 0 into one byte,
   answers 1, the bytes delivered, where it answered the number's length.
11. **A shut window is opened again without a probe** (Pi net step 10b,
   2026-12-09). `dial /net 10.0.2.2 8004 hello`, the script the peer.
   (a) It sends half the buffer and a third (512 of `DIAL_RBUF`'s 768),
   which must be ACKed with a window of 0, not 256: room under half the
   buffer is shut (receiver silly-window avoidance, the second review).
   (b) Once `dial` has read them and the full window is back, it sends
   768 bytes in one segment, which must be ACKed with 0. `dial` reads
   them, 512 and then 256, and netd says so twice, the second time with
   the full 768; the script ignores both, as if lost, and sends nothing,
   no probe: netd's own server has no persist timer. A second update with
   the full 768 must come, which only the resend sends: no read frees the
   whole buffer twice. Then the script sends its last line with a FIN and
   `dial` prints it.
12. No server called wedged or restarted, and no fault line in QEMU's
   trace.

Exit status: 0, 1 for a failed check, drive-qemu's INCONCLUSIVE for a boot
the firmware never started or a run too slow for check 5's control.
"""
import importlib.util
import os
import re
import socket
import struct
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


drive_qemu = load("drive_qemu", "drive-qemu.py")
# The socket netdev's far end, its ARP answers and the frame helpers are
# test-echo-reply's, taken from it rather than copied.
echo_reply = load("echo_reply", "test-echo-reply.py")
Wire, arp, csum = echo_reply.Wire, echo_reply.arp, echo_reply.csum
PEER_MAC, PEER_IP, NOBODY_IP = echo_reply.PEER_MAC, echo_reply.PEER_IP, echo_reply.NOBODY_IP
QUIET_S = echo_reply.QUIET_S

RIG = "test-net-dial"
IMAGE = os.path.join(os.path.dirname(HERE), "build", "esp.img")
PORT = 5672
# netd idle-reaps a slot DIAL_IDLE_TICKS (600 ticks, 12 s) after its last
# activity. The last MAX_DIAL failed dials must clone within this of the second
# good dial's clone for a leak to hold all MAX_DIAL slots there. The window is
# timed from before the first of the three is typed to the good dial's SYN on
# the wire, so it holds both clones and overstates the time between them by
# the first one's typing; 1 s of margin below the 12.
LEAK_WINDOW_S = 11
# The client the early-close check opens, what it sends with its FIN, and how
# long dialprobe waits before its `listen` read: time for the handshake, the
# request and the pump passes that freed the connection before the fix.
CLIENT_EARLY = 43010
EARLY_REQUEST = b"early-request\r\n"
AGAIN_REQUEST = b"again-request\r\n"
EARLY_WAIT_MS = 3000
# netd's /net/tcp slots, read off netd's source rather than copied: with more
# slots than leaked listeners, the serve check below could not fail (the
# review of #505). And how long a `serve` nobody connects to may take to give
# up (its 6000 listen polls).
with open(os.path.join(HERE, "..", "programs", "servers", "netd", "src", "main.rs")) as fh:
    MAX_DIAL = int(re.search(r"^const MAX_DIAL: usize = (\d+);", fh.read(), re.M).group(1))
SERVE_TIMEOUT_S = 120
# How soon a slot whose owner exited must be clonable again. netd blocks in
# NET_WAIT with nothing in flight, so the probe's own clone, sent every 50 ms,
# is what wakes it, and the orphan close runs at the top of that pass, before
# the clone is answered. The idle reap, which freed it before, took 12 s.
BACK_MS = 2000
# The port this script answers the silent client's connect on.
SILENT_PORT = 8003
# The connects netd must refuse with nothing on the wire: more of them than
# MAX_DIAL, so a leaking dial runs out of slots.
REFUSALS = [
    ("10.0.2.2", "65536", "a port past 65535"),
    ("10.0.2.2", "99999", "a port of five digits past 65535"),
    ("10.0.2.2", "80x", "a port that is not a number"),
    ("256.0.2.2", "8000", "an address part past 255"),
    ("0010.0.2.2", "8000", "an address part of four digits"),
    ("10.0.2", "8000", "an address of three parts"),
    ("10.0.2.2.5", "8000", "an address of five parts"),
]
assert len(REFUSALS) > MAX_DIAL, "test-net-dial: more refusals than netd's MAX_DIAL are needed"
# The far ports of the two clients the listener check opens.
CLIENT_A, CLIENT_B = 43001, 43002
PEER_ISN = 0x20000000
REQUEST = b"hello\r\n\r\n"
ANSWER = b"dial-answer-%d\n"
SYN, ACK, FIN, PSH, RST = 0x02, 0x10, 0x01, 0x08, 0x04
# Check 11: the port, and netd's receive buffer, read off its source. An
# update this long after the first is the resend's: `dial` drains 768 bytes
# in two reads at once. WINDOW_WAIT_S is wall time for netd's 50-tick resend,
# which runs behind under a loaded host.
WINDOW_PORT = 8004
with open(os.path.join(HERE, "..", "programs", "servers", "netd", "src", "main.rs")) as fh:
    DIAL_RBUF = int(re.search(r"^const DIAL_RBUF: usize = (\d+);", fh.read(), re.M).group(1))
WINDOW_WAIT_S = 8
WINDOW_END = b"window-end\n"


def segment(guest_mac, guest_ip, sport, dport, seq, ack, flags, data=b"", window=8192):
    """A TCP segment from PEER_IP:sport to the guest carrying `data` and
    advertising `window`, its checksum over the pseudo-header computed here.
    `test-dial-persist.py` takes it from here with its own windows."""
    tcp = struct.pack(">HHIIBBHHH", sport, dport, seq, ack, 5 << 4, flags, window, 0, 0) + data
    pseudo = PEER_IP + guest_ip + struct.pack(">BBH", 0, 6, len(tcp))
    tcp = tcp[:16] + struct.pack(">H", csum(pseudo + tcp)) + tcp[18:]
    ip = struct.pack(">BBHHHBBH4s4s", 0x45, 0, 20 + len(tcp), 0, 0, 64, 6, 0, PEER_IP, guest_ip)
    ip = ip[:10] + struct.pack(">H", csum(ip)) + ip[12:]
    return guest_mac + PEER_MAC + b"\x08\x00" + ip + tcp


def tcp_of(f):
    """(dst ip, sport, dport, seq, ack, flags, payload) of a TCP frame from
    the guest, or None."""
    if len(f) < 54 or f[12:14] != b"\x08\x00" or f[23] != 6:
        return None
    ihl = (f[14] & 0x0F) * 4
    t = 14 + ihl
    total = struct.unpack(">H", f[16:18])[0]
    doff = (f[t + 12] >> 4) * 4
    sport, dport, seq, ack = struct.unpack(">HHII", f[t:t + 12])
    return f[30:34], sport, dport, seq, ack, f[t + 13], f[t + doff:14 + total]


def said(out):
    """The guest's lines in `out` after the command line itself, the
    escape sequences gone, for a failure's message."""
    lines = [ln.strip() for ln in re.sub(r"\x1b\[[0-9;?=]*[A-Za-z]", "", out).splitlines()]
    return " / ".join(ln for ln in lines[1:] if ln and ln != "#")[:200]


def window_of(f):
    """The window a TCP frame from the guest advertises."""
    t = 14 + (f[14] & 0x0F) * 4
    return struct.unpack(">H", f[t + 14:t + 16])[0]


def is_syn(f):
    t = tcp_of(f)
    return t is not None and t[5] & (SYN | ACK) == SYN


def main():
    checks = []

    def check(ok, what):
        checks.append((ok, what))
        print(f"[{'PASS' if ok else 'FAIL'}] {what}", flush=True)

    lst = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    lst.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        lst.bind(("127.0.0.1", PORT))
    except OSError as err:
        print(f"[FAIL] the rig's port 127.0.0.1:{PORT} is free ({err})", flush=True)
        return drive_qemu.verdict(RIG, 1, 0)
    lst.listen(1)
    lst.settimeout(30)
    g = drive_qemu.Guest(IMAGE, extra_args=(
        "-netdev", f"socket,id=net0,connect=127.0.0.1:{PORT}",
        "-device", "virtio-net-device,netdev=net0",
    ), label="[net-dial] ")
    booted = False
    slow = None
    unforced = []
    try:
        conn, _ = lst.accept()
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        wire = Wire(conn)
        deadline = time.time() + 120
        while time.time() < deadline and not all(x in g.transcript() for x in ["netd: network server ready", "login:"]):
            time.sleep(0.2)
        text = g.transcript()
        m = re.search(r"netd: address (\d+)\.(\d+)\.(\d+)\.(\d+)/", text)
        booted = "netd: network server ready" in text and "login:" in text and m is not None
        if booted:
            check(True, "the boot reaches netd and a login")
            guest_ip = bytes(int(x) for x in m.groups())
            mark = len(g.transcript())
            wire.drain()
            wire.send(arp(1, PEER_MAC, PEER_IP, b"\0" * 6, guest_ip, b"\xff" * 6))
            a = wire.wait(lambda f: f[12:14] == b"\x08\x06" and f[20:22] == b"\x00\x02" and f[28:32] == guest_ip, 3.0)
            guest_mac = a[22:28] if a else b"\xff" * 6
            logged_in = a is not None and g.run([("login:", "root"), ("assword", "root"), ("# ", "")])
            check(logged_in, "netd answers ARP and the guest's shell logs in")
            if logged_in:
                # `/net` is bound by hand, as the manual has it (`mount -n /net`).
                g.type_line("mount -n /net")
                logged_in = g.wait_for("# ", timeout=20)
                check(logged_in, "`mount -n /net` binds this machine's /net")

            def prompt(command):
                check(g.wait_for("# ", timeout=20), f"`{command}` ends and the shell prompts again")

            def good_dial(port, n, window=None):
                """`dial` to the peer's `port`, served by this script: SYN-ACK,
                the request read, the answer sent with a FIN. With `window`,
                its "end" is the moment the SYN is seen: the clone is done by
                then."""
                command = f"dial /net 10.0.2.2 {port} hello"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                syn = wire.wait(is_syn, 15)
                if window is not None:
                    window["end"] = time.monotonic()
                t = tcp_of(syn) if syn else None
                check(t is not None and t[0] == PEER_IP and t[2] == port,
                      f"`{command}`: the guest's SYN goes to 10.0.2.2 port {port}"
                      + (f" (went to {'.'.join(map(str, t[0]))} port {t[2]})" if t and (t[0] != PEER_IP or t[2] != port)
                         else "" if t else " (no SYN)"))
                if t is None or t[2] != port:
                    prompt(command)
                    print(f"      it said: {said(g.transcript()[before:])}", flush=True)
                    return
                gport, their = t[1], t[3]
                wire.send(segment(guest_mac, guest_ip, port, gport, PEER_ISN, their + 1, SYN | ACK))
                got, end = b"", time.monotonic() + 15
                while len(got) < len(REQUEST) and time.monotonic() < end:
                    f = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == gport and len(x[6]) > 0,
                                  max(0.01, end - time.monotonic()))
                    if f is None:
                        break
                    got += tcp_of(f)[6]
                check(got == REQUEST, f"`{command}`: the request arrives whole ({got!r})")
                answer = ANSWER % n
                wire.send(segment(guest_mac, guest_ip, port, gport, PEER_ISN + 1, their + 1 + len(got),
                                  PSH | ACK | FIN, answer))
                prompt(command)
                out = g.transcript()[before:]
                check(answer.decode().strip() in out, f"`{command}`: dial prints the peer's answer")
                # The guest's FIN, answered, so the slot closes cleanly.
                fin = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == gport and x[5] & FIN, 3.0)
                if fin:
                    x = tcp_of(fin)
                    wire.send(segment(guest_mac, guest_ip, port, gport, PEER_ISN + 2 + len(answer), x[3] + 1, ACK))

            def refused(ip, port, what):
                """`dial` whose `connect` netd must refuse before anything goes
                on the wire."""
                command = f"dial /net {ip} {port}"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                prompt(command)
                out = g.transcript()[before:]
                syn = wire.wait(is_syn, QUIET_S)
                check("dial: connect refused" in out and syn is None,
                      f"`{command}` ({what}): refused, and no SYN on the wire"
                      + ("" if "dial: connect refused" in out else f" (not refused; it said: {said(out)})")
                      + (f" (a SYN to port {tcp_of(syn)[2]})" if syn else ""))

            def run(command):
                """Type `command` and return what the guest said before the prompt."""
                before = len(g.transcript())
                g.type_line(command)
                prompt(command)
                return g.transcript()[before:]

            if logged_in:
                good_dial(8000, 1)
                # The leak control below needs the last MAX_DIAL failed dials to
                # hold their slots together when good_dial(8001) clones: under
                # netd's DIAL_IDLE_TICKS (12 s) of each other, or a leaking
                # dial's slots are reaped in time and the control cannot fail.
                window = {}
                # Unreachable: the ARP request goes out, nobody answers it.
                command = "dial /net 10.0.2.98 8000"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                asked = wire.wait(lambda f: f[12:14] == b"\x08\x06" and f[20:22] == b"\x00\x01" and f[38:42] == NOBODY_IP, 10)
                prompt(command)
                out = g.transcript()[before:]
                syn = wire.wait(is_syn, QUIET_S)
                check(asked is not None and syn is None and "dial: connect refused" in out,
                      f"`{command}` (nobody answers ARP): an ARP request, no SYN, and refused"
                      + ("" if asked else " (no ARP request)") + (" (a SYN)" if syn else "")
                      + ("" if "dial: connect refused" in out else f" (not refused; it said: {said(out)})"))
                # The window opens before the last MAX_DIAL refusals: a leak
                # needs that many held at once to refuse the good dial.
                for i, case in enumerate(REFUSALS):
                    if i == len(REFUSALS) - MAX_DIAL:
                        window["start"] = time.monotonic()
                    refused(*case)
                good_dial(8001, 2, window)
                slow = window.get("end", time.monotonic()) - window["start"]
                print(f"[net-dial] the last {MAX_DIAL} failed dials took {slow:.1f} s (the window is {LEAK_WINDOW_S} s)", flush=True)
                # A slot netd has closed is held until its client writes
                # `close`: the review of #504 found that freeing it on `Closed`
                # alone let the next clone reuse it, and the first client's
                # late `close` then shut the new connection.
                out = run("dialprobe 10.0.2.98!8000")
                m = re.search(r"dialprobe: (\S) connect (\S+) again (\S+) (\S) (\S)", out)
                a, status, again, b, c = m.groups() if m else ("?",) * 5
                check(m is not None and a.isdigit() and status == "NO_FS" and b.isdigit() and b != a,
                      f"a slot netd closed (connect to 10.0.2.98, unanswered ARP) is not cloned again before its client closes it"
                      + (f" (slot {a}, connect answered {status}, then slot {b})" if m else f" (it said: {said(out)})"))
                check(m is not None and again == "FS_ERROR",
                      f"a second `connect` on that closed slot is refused at once (FS_ERROR, answered {again})")
                check(m is not None and c == a, f"its client's `close` frees it for the next clone (slot {a}, then {c})")
                # A client that connects, sends its request and closes before
                # `listen` is read is still handed out, request and all: the
                # third review of #504 found netd freeing such a connection on
                # `Closed` with the request unread. Then, while dialprobe holds
                # that connection Closed, the client reconnects from the same
                # port: the fourth review found its SYN used up by the Closed
                # slot and never accepted.
                command = f"dialprobe accept 9200 {EARLY_WAIT_MS}"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                listening = g.wait_for("dialprobe: listening", timeout=20)

                def connect_early(isn, request):
                    """SYN, then the request with a FIN once the SYN-ACK is in:
                    the SYN-ACK, and the guest's FIN when it came before
                    dialprobe's next `listen` read printed."""
                    wire.send(segment(guest_mac, guest_ip, CLIENT_EARLY, 9200, isn, 0, SYN))
                    sa = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == 9200 and x[2] == CLIENT_EARLY
                                   and x[5] & (SYN | ACK) == SYN | ACK, 1.5)
                    if not sa:
                        return None, None
                    sa = tcp_of(sa)
                    wire.send(segment(guest_mac, guest_ip, CLIENT_EARLY, 9200, isn + 1, sa[3] + 1, PSH | ACK | FIN, request))
                    shown = len(g.transcript())
                    fin = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == 9200 and x[2] == CLIENT_EARLY
                                    and x[5] & FIN, 1.5)
                    if fin:
                        x = tcp_of(fin)
                        wire.send(segment(guest_mac, guest_ip, CLIENT_EARLY, 9200, isn + 2 + len(request), x[3] + 1, ACK))
                    # netd sends its FIN on taking the client's, so a FIN seen
                    # before the probe printed its next line was taken before
                    # the `listen` read: what each check is about.
                    in_time = fin is not None and "dialprobe: " not in g.transcript()[shown:]
                    return sa, in_time

                early, early_in_time = connect_early(PEER_ISN, EARLY_REQUEST) if listening else (None, None)
                first = g.wait_for("dialprobe: accepted", timeout=10)
                # A late copy of the first connection's SYN, while that
                # connection is held Closed, is not a new one: the fifth
                # review of #504 found it accepted, a connection with no
                # client behind it holding a slot.
                if first:
                    wire.send(segment(guest_mac, guest_ip, CLIENT_EARLY, 9200, PEER_ISN, 0, SYN))
                    stale = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == 9200 and x[2] == CLIENT_EARLY
                                      and x[5] & (SYN | ACK) == SYN | ACK, 1.0)
                again, again_in_time = connect_early(PEER_ISN + 0x1000, AGAIN_REQUEST) if first else (None, None)
                prompt(command)
                out = g.transcript()[before:]
                handed = re.search(r"dialprobe: accepted (\d) (\S*)", out)
                check(listening and early is not None and handed is not None
                      and handed.group(2) == EARLY_REQUEST.decode().strip(),
                      f"a client that sends its request and FIN before `listen` is read is handed out, request whole"
                      + ("" if listening and early else " (no SYN-ACK)" if listening else " (never listening)")
                      + ("" if handed else f" (it said: {said(out)})"))
                beside = re.search(r"dialprobe: clone beside it (\S+)", out)
                check(beside is not None and beside.group(1).isdigit(),
                      "a task holding a listener and a connection `listen` handed out still clones: an accept is not a clone"
                      + (f" (got {beside.group(1)})" if beside else f" (it said: {said(out)})"))
                rehanded = re.search(r"dialprobe: again (\d) (\S*)", out)
                check(again is not None and rehanded is not None and rehanded.group(2) == AGAIN_REQUEST.decode().strip(),
                      f"the client reconnecting from that port while its first connection is held Closed is accepted and handed out"
                      + ("" if again else " (no SYN-ACK)") + ("" if rehanded else f" (it said: {said(out)})"))
                check(first and not stale,
                      "a late copy of the first connection's SYN, while that connection is held Closed, gets no SYN-ACK"
                      + ("" if first else " (the first connection was never handed out)"))
                for ok, what in ((early_in_time, "the first client's FIN"), (again_in_time, "the reconnected client's FIN")):
                    if ok is False:
                        unforced.append(f"netd took {what} after dialprobe's `listen` read, so its check did not test the close before the read")
                # `serve` timing out with no connection closes its listener: a
                # `Listening` slot is never idle-reaped, so before 2026-11-23
                # each such run held its slot for the rest of the boot.
                for k in range(MAX_DIAL):
                    command = f"serve /net {9000 + k}"
                    before = len(g.transcript())
                    started = time.monotonic()
                    g.type_line(command)
                    ended = g.wait_for("# ", timeout=SERVE_TIMEOUT_S)
                    out = g.transcript()[before:]
                    check(ended and "serve: no connection accepted (timed out)" in out,
                          f"`{command}`, nobody connecting, times out ({time.monotonic() - started:.1f} s)"
                          + ("" if ended and "timed out" in out else f" (it said: {said(out)})"))
                good_dial(8002, 3)
                # A listener's close takes the connections it accepted and
                # `listen` never handed out: before the review of #505 they
                # outlived it, still naming its slot their parent, and the
                # slot's next owner's first `listen` was handed one.
                command = "serve /net 9100 hi"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                listening = g.wait_for("listening on 9100", timeout=20)
                synacks = {}
                if listening:
                    for cport in (CLIENT_A, CLIENT_B):
                        wire.send(segment(guest_mac, guest_ip, cport, 9100, PEER_ISN, 0, SYN))
                        sa = wire.wait(lambda f, cport=cport: (x := tcp_of(f)) is not None and x[1] == 9100
                                       and x[2] == cport and x[5] & (SYN | ACK) == SYN | ACK, 5)
                        if sa:
                            synacks[cport] = tcp_of(sa)
                # Both complete their handshakes, A with a request. B, never
                # handed out, stays open and pending: an unfinished one would
                # run out of SYN-ACK retries and be freed on its own, and the
                # check of the next serve could not fail.
                b_sa = synacks.get(CLIENT_B)
                if b_sa:
                    wire.send(segment(guest_mac, guest_ip, CLIENT_B, 9100, PEER_ISN + 1, b_sa[3] + 1, ACK))
                a_sa = synacks.get(CLIENT_A)
                if a_sa:
                    wire.send(segment(guest_mac, guest_ip, CLIENT_A, 9100, PEER_ISN + 1, a_sa[3] + 1, PSH | ACK, b"req\r\n"))
                prompt(command)
                out = g.transcript()[before:]
                # serve closes A and then its listener: B's RST goes out in
                # the close, A's FIN on the pump's next pass, so either may
                # come first and one wait watches for both.
                seen = {}

                def closing(f):
                    x = tcp_of(f)
                    if x is not None and x[1] == 9100:
                        if x[2] == CLIENT_B and x[5] & RST:
                            seen["reset"] = x
                        if x[2] == CLIENT_A and x[5] & FIN:
                            seen["fin"] = x
                    return "reset" in seen and "fin" in seen

                wire.wait(closing, 3.0)
                if "fin" in seen:
                    x = seen["fin"]
                    wire.send(segment(guest_mac, guest_ip, CLIENT_A, 9100, x[4], x[3] + 1 + len(x[6]), ACK))
                reset = seen.get("reset") if len(synacks) == 2 else None
                check(listening and len(synacks) == 2 and "served + closed" in out,
                      f"`{command}` answers two SYNs and serves the first client"
                      + ("" if listening else " (never listening)") + f" ({len(synacks)} SYN-ACKs)"
                      + ("" if "served + closed" in out else f" (it said: {said(out)})"))
                check(reset is not None, "its listener's close resets the second client, accepted and never handed out")
                command = "serve /net 9101"
                before = len(g.transcript())
                g.type_line(command)
                ended = g.wait_for("# ", timeout=SERVE_TIMEOUT_S)
                out = g.transcript()[before:]
                check(ended and "timed out" in out and "accepted;" not in out,
                      f"`{command}`, on the slot again, is handed no connection to the old port and times out"
                      + ("" if ended and "timed out" in out and "accepted;" not in out else f" (it said: {said(out)})"))
                # Whose a slot is: only the task that cloned it uses it, a
                # live one keeps it past the idle reap while it has bytes to
                # read, an empty one does not, and a dead one's is freed at
                # once, a listener's too. The third element is the port this
                # script answers `hold`'s connect on, sending bytes and a FIN.
                owner_cases = (
                    (f"dialprobe hold 22000 10.0.2.2!{SILENT_PORT} | dialprobe other 19000", "a silent client's", SILENT_PORT),
                    ("dialprobe hold 22000 | dialprobe other 19000", "an empty held", None),
                    ("dialprobe hold 1500 | dialprobe other 0", "an exited client's", None),
                    ("dialprobe hold 1500 9300 | dialprobe other 0", "an exited listener's", None),
                )
                for command, whose, peer in owner_cases:
                    wire.drain()
                    before = len(g.transcript())
                    g.type_line(command)
                    if peer is not None:
                        # The peer answers, sends bytes `hold` never reads and
                        # its FIN, and acknowledges netd's: the slot is Closed
                        # with bytes unread, which its live owner keeps.
                        syn = wire.wait(is_syn, 15)
                        t = tcp_of(syn) if syn else None
                        if t is not None and t[2] == peer:
                            gport, their = t[1], t[3]
                            wire.send(segment(guest_mac, guest_ip, peer, gport, PEER_ISN, their + 1, SYN | ACK))
                            unread = b"unread-by-hold\n"
                            wire.send(segment(guest_mac, guest_ip, peer, gport, PEER_ISN + 1, their + 1, PSH | ACK | FIN, unread))
                            fin = wire.wait(lambda f: (x := tcp_of(f)) is not None and x[1] == gport and x[5] & FIN, 5.0)
                            if fin:
                                wire.send(segment(guest_mac, guest_ip, peer, gport, PEER_ISN + 2 + len(unread), tcp_of(fin)[3] + 1, ACK))
                        check(t is not None and t[2] == peer, f"{whose} connect reaches the peer's port {peer}")
                    ended = g.wait_for("# ", timeout=180)
                    out = g.transcript()[before:]
                    h = re.search(r"dialprobe: holding (\d)", out)
                    m = re.search(r"dialprobe: other (\S) status (\S+) ctl (\S+) data (\S+) listen (\S+) held (\S+) back (\S+) (\d+)", out)
                    if not (ended and h and m):
                        check(False, f"`{command}` runs and both probes report (it said: {said(out)})")
                        continue
                    n, status, close, data, listen, held, back, took = m.groups()
                    refusals = (status, close, data, listen)
                    check(n == h.group(1) and all(r == "NOT_FOUND" for r in refusals),
                          f"{whose} slot {n}: another task's `status`, `close`, `data` and `listen` on it are not found"
                          f" (answered {' '.join(refusals)})")
                    if "19000" in command and held == "low":
                        # Every clone `other` could make took a slot below N,
                        # freed in the wait: N's own state was not seen.
                        unforced.append(f"{whose} slot {n}: the probe's clones 19 s on all took slots below it, so whether it was free was not seen")
                    elif "19000" in command and peer is not None:
                        check(held.isdigit() and held != n, f"{whose} slot {n}, bytes unread, is not cloned again 19 s on, past the idle reap, while it lives, and a clone then gets another slot (got {held})")
                    elif "19000" in command:
                        check(held == n, f"{whose} slot {n}, never connected, is freed by the idle reap while its owner lives, and cloned again 19 s on (got {held})")
                    if back == "busy":
                        # `other` used its own share on slots below N that
                        # freed in the wait, and could not reach N.
                        unforced.append(f"{whose} slot {n}: the probe's own clones ran out on slots below it, so its return was not seen")
                    else:
                        check(back == n and int(took) < BACK_MS,
                              f"{whose} slot {n} is cloned again within {BACK_MS} ms of its owner's end (slot {back}, {took} ms)")
                # One task's share: two clones, then out of room (not a full
                # table, which is DISK_FULL), and one more once it closes one.
                command = "dialprobe share"
                before = len(g.transcript())
                g.type_line(command)
                ended = g.wait_for("# ", timeout=30)
                out = g.transcript()[before:]
                m = re.search(r"dialprobe: share empty (\S+) past (\S+) small (\S+) closed (\S+) (\S) (\S) (\S) (\S+) then (\S)", out)
                empty, past, small, closed, a, b, c, refused, then = m.groups() if m else ("?",) * 9
                check(ended and m is not None and a.isdigit() and b.isdigit() and c == "-" and refused == "BUSY" and then.isdigit(),
                      f"one task clones two slots, its third clone is refused as out of room, and it clones again after a close"
                      + ("" if m else f" (it said: {said(out)})") + (f" (got {a} {b} {c} {refused} then {then})" if m else ""))
                # A clone read with no room for the number allocates nothing:
                # allocated, it counted against the share above, which got
                # one slot, not two (the sixth review of #509).
                check(m is not None and empty == "FS_ERROR",
                      f"a clone read with no room for the number is refused and takes no slot (answered {empty})")
                # A clone read past the number's start is at end of file:
                # cloning, it answered the number's size, and `cat` took a
                # slot a read (2026-12-04).
                check(m is not None and past == "0",
                      f"a clone read at offset 2 is at end of file and takes no slot (answered {past})")
                # An offset read's status is the bytes delivered: one, into
                # a one-byte window, not the number's length (2026-12-04).
                check(m is not None and small == "1" and closed == "0",
                      f"a clone read into one byte answers the one byte delivered, and its slot closes (answered {small}, close {closed})")
            if logged_in:
                # 11. A shut window opened again with no probe from the peer.
                command = f"dial /net 10.0.2.2 {WINDOW_PORT} hello"
                wire.drain()
                before = len(g.transcript())
                g.type_line(command)
                syn = wire.wait(is_syn, 15)
                t = tcp_of(syn) if syn else None
                if t is None or t[2] != WINDOW_PORT:
                    check(False, f"`{command}`: the guest's SYN reaches port {WINDOW_PORT}")
                else:
                    gport, their = t[1], t[3]
                    mine = lambda f: (x := tcp_of(f)) is not None and x[1] == gport  # noqa: E731
                    wire.send(segment(guest_mac, guest_ip, WINDOW_PORT, gport, PEER_ISN, their + 1, SYN | ACK))
                    got, end = b"", time.monotonic() + 15
                    while len(got) < len(REQUEST) and time.monotonic() < end:
                        f = wire.wait(lambda f: mine(f) and len(tcp_of(f)[6]) > 0, max(0.01, end - time.monotonic()))
                        if f is None:
                            break
                        got += tcp_of(f)[6]
                    sent = PEER_ISN + 1
                    ours = their + 1 + len(got)
                    # (a) Room under half the buffer is shut.
                    part = b"p" * (DIAL_RBUF * 2 // 3 - 1) + b"\n"
                    wire.send(segment(guest_mac, guest_ip, WINDOW_PORT, gport, sent, ours, PSH | ACK, part))
                    sent += len(part)
                    acked = wire.wait(lambda f: mine(f) and tcp_of(f)[4] == sent, 5.0)
                    check(acked is not None and window_of(acked) == 0,
                          f"{len(part)} bytes, leaving {DIAL_RBUF - len(part)} of {DIAL_RBUF} free, under half, are ACKed with a window of 0"
                          + (f" (window {window_of(acked)})" if acked else " (no ACK)"))
                    back = wire.wait(lambda f: mine(f) and tcp_of(f)[4] == sent and window_of(f) == DIAL_RBUF, WINDOW_WAIT_S)
                    # (b) A full buffer, and the updates its reads send, lost.
                    fill = b"w" * (DIAL_RBUF - 1) + b"\n"
                    wire.send(segment(guest_mac, guest_ip, WINDOW_PORT, gport, sent, ours, PSH | ACK, fill))
                    sent += len(fill)
                    full = wire.wait(lambda f: mine(f) and tcp_of(f)[4] == sent, 5.0)
                    check(back is not None and full is not None and window_of(full) == 0,
                          f"once read, the full window is back, and {DIAL_RBUF} bytes in one segment are ACKed with a window of 0"
                          + ("" if back else " (the full window never came back)")
                          + (f" (window {window_of(full)})" if full else " (no ACK)"))
                    opened = lambda f: mine(f) and tcp_of(f)[4] == sent and window_of(f) == DIAL_RBUF  # noqa: E731
                    first = wire.wait(opened, WINDOW_WAIT_S)
                    t1 = time.monotonic()
                    late = wire.wait(opened, WINDOW_WAIT_S) if first is not None else None
                    gap = time.monotonic() - t1
                    check(first is not None and late is not None,
                          f"with the reads' updates ignored and no probe sent, netd sends the full window of {DIAL_RBUF} again"
                          + (f" ({gap:.1f} s after the first)" if late else
                             " (no full window at all)" if first is None else f" (none in {WINDOW_WAIT_S} s)"))
                    wire.send(segment(guest_mac, guest_ip, WINDOW_PORT, gport, sent, ours, PSH | ACK | FIN, WINDOW_END))
                    prompt(command)
                    out = g.transcript()[before:]
                    check(WINDOW_END.decode().strip() in out and "exited (code 0)" in out,
                          f"`{command}` prints the peer's last line after the window opened, and exits 0")
                    fin = wire.wait(lambda f: mine(f) and tcp_of(f)[5] & FIN, 3.0)
                    if fin:
                        wire.send(segment(guest_mac, guest_ip, WINDOW_PORT, gport, sent + len(WINDOW_END) + 1,
                                          tcp_of(fin)[3] + 1, ACK))
            if logged_in:
                # Which ports `announce` takes (`dialslots::may_announce`):
                # until 2026-12-18 any, so a program could listen beside
                # sshd on 22, or on 564 ahead of netd's export, and be handed
                # their connections (the second review of #540).
                # "took", "refused", or None: anything else (a clone that
                # failed, `listening -`, or no answer) is neither, so a check
                # never passes for an announce netd was not asked (the review
                # of #541).
                def announce(command, prompt_rx="# "):
                    before = len(g.transcript())
                    g.type_line(command)
                    g.wait_for(r"dialprobe: (?:listening [\d-]|announce refused)", timeout=20)
                    g.wait_for(prompt_rx, timeout=30)
                    out = g.transcript()[before:]
                    if re.search(r"dialprobe: listening \d", out):
                        return "took", said(out)
                    if "dialprobe: announce refused" in out:
                        return "refused", said(out)
                    return None, said(out)

                for port in (564, 80):
                    got, what = announce(f"dialprobe accept {port} 100")
                    check(got == "refused", f"root's announce of netd's own port {port} is refused ({what})")
                got, what = announce("dialprobe accept 22 100")
                check(got == "took", f"root may announce 22 while it is free ({what})")
                # A listener held in the background, and a second on its port.
                g.type_line("exec /bin/dialprobe accept 9500 3000")
                # Its prompt comes before its `listening` line, so none is
                # waited for: a wait for it timed out past the listener's 6 s.
                held = g.wait_for(r"dialprobe: listening \d", timeout=20)
                got, what = announce("dialprobe accept 9500 100")
                check(held and got == "refused", f"a second announce of a port a slot listens on is refused ({what})")
                g.wait_for(r"dialprobe: again", timeout=30)
                g.type_line("")
                g.wait_for("# ", timeout=20)
                # As a user, in a nested shell: below 1024 refused, 1024 not.
                user = g.run([("", "/EFI/ORBS/SH.BIN"), ("login:", "user"), ("assword", "user"), (r"\$ ", "mount -n /net"),
                              (r"\$ ", "")])
                low, what_low = announce("dialprobe accept 1023 100", r"\$ ")
                high, what_high = announce("dialprobe accept 1024 100", r"\$ ")
                g.type_line("exit")
                g.wait_for("# ", timeout=20)
                check(user and low == "refused" and high == "took",
                      f"a user's announce below 1024 is refused, and of 1024 taken ({what_low}; {what_high})")
            during = g.transcript()[mark:]
            wedged, restarted = during.count("wedged"), during.count("restarted")
            check(wedged == 0 and restarted == 0, f"no server called wedged or restarted ({wedged} wedged, {restarted} restarted)")
            check(g.proc.poll() is None, "the guest is alive at the end")
        out = g.transcript()
        faults = g.aborts()
        with open(os.path.join(os.path.dirname(HERE), "build", "net-dial.txt"), "w") as fh:
            fh.write(out)
    except socket.timeout:
        out, faults = g.transcript(), g.aborts()
        print("[net-dial] QEMU never connected to the socket netdev", flush=True)
    finally:
        g.stop()
        lst.close()
    if drive_qemu.boot_stalled(RIG, "boot", out, faults):
        return drive_qemu.verdict(RIG, 0, 1)
    if not booted:
        check(False, "the boot reaches netd and a login")
    check(faults == 0, f"no fault lines in QEMU's trace ({faults})")
    failed = sum(1 for ok, _ in checks if not ok)
    if slow is not None and slow > LEAK_WINDOW_S:
        unforced.append(f"the last {MAX_DIAL} failed dials took {slow:.1f} s, past {LEAK_WINDOW_S} s: "
                        "a leaking dial's slots could be reaped in time, so the leak control could not fail")
    if not failed and unforced:
        for why in unforced:
            print(f"{RIG}: INCONCLUSIVE, {why}")
        print(f"{RIG}: run it again")
        return drive_qemu.INCONCLUSIVE
    return drive_qemu.verdict(RIG, failed, 0)


if __name__ == "__main__":
    sys.exit(main())
