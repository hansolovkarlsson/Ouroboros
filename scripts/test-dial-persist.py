#!/usr/bin/env python3
"""The `/net/tcp` sender against a reader that shuts its window: the persist
timer's rig (step 1 of docs/roadmap/roadmap-persist-timer.md).

    python3 scripts/test-dial-persist.py   (or `make test-dial-persist`)

`netd`'s `/net/tcp` sender does not read its peer's window: it sends
whenever nothing is in flight, counts a shut window as loss, and after
`DIAL_DATA_TRIES` cuts the connection with nothing sent to the peer
(ROADMAP.md, the persist timer's bullet). No rig reached it: SLIRP never
holds a window shut for long and never loses an update. This one is the
reader itself.

One boot of the FAT32 image, its NIC on a QEMU socket netdev whose far end
is this script, at 10.0.2.2, as in `test-net-dial.py`, whose frame helpers
it takes. The guest runs `dialprobe pour <port> 65536`, a listener that
writes 65536 bytes of a pattern to the one connection it accepts; this
script connects and is the reader, and decides every window the guest
sees. Five runs:

  A  (checks 1 to 3) a reader that pauses and comes back.
     1. **The window is honoured.** Advertised 100, no data segment from
        the guest is longer than 100.
     2. **A zero window is held, not given up.** Shut as a full receiver
        shuts it: the segment in flight refused, its ACK the old one with a
        window of 0, so the guest has bytes in flight it must not send into
        the window again, and probes instead (runs B and C
        shut it with nothing in flight). Held at 0 for ZERO_HOLD_S, every
        probe answered with 0: the guest probes (a
        segment with no data; the first within FIRST_PROBE_S, none more
        than MAX_GAP_S after the last), sends no data into the window, no
        RST, and `pour` is still writing.
     3. **A lost update is recovered by a probe.** The window is opened
        only in the answer to a probe, as if the reader's own update had
        been lost: data must follow within RESUME_S, all 65536 bytes must
        arrive in order, byte for byte, with the guest's FIN (its first copy
        ignored, so it must be sent again with no RST first), no RST while
        the reader, its FIN ACKed, holds its own half open HALF_CLOSE_S, the
        reader's FIN ACKed when it comes, and `pour`
        must say `poured 65536 closed`.
  B  (check 4) a reader that dies. After the window is shut this script
     sends nothing at all. The guest must give up within DEAD_WAIT_S,
     after at least DEAD_PROBES unanswered probes (D3), with a RST (D4) at
     the reader's next sequence number (RFC 5961: a stack takes a RST
     there and only challenges one elsewhere), and `pour` must read
     `Reset`. `pour` naps NAP_MS between full writes here and in run C, so
     the slot sees no client for longer than the idle reap's 12 s while its
     probes are 16 and 30 s apart: the reap must leave a persisting slot to
     the timer (the first review of #530).
  D  (check 7) a reader that never acknowledges. The window open, this
     script ACKs nothing after the handshake: the guest's data tries run out
     and it must send its RST at the reader's next sequence number, not
     past the bytes it had in flight, and `pour` must read `Reset`.
  E  (check 8) a reader that teases: every probe answered with a window of
     1, the byte sent into it refused. No progress, so the guest's tries
     must run out within TEASE_WAIT_S, a RST at the reader's next sequence
     number, and `pour` must read `Reset`.
  C  (check 5) a reader that never reads. Every probe answered with 0: the
     guest must give up at the cap, `dialslots::HELD_IDLE_TICKS` (D2, five
     minutes), no sooner than CAP_S less CAP_EARLY_S and no later than
     CAP_S plus CAP_LATE_S, with a RST at the reader's next sequence
     number, and `pour` must read `Reset`. About seven minutes: it runs
     last.
  6. No server called wedged or restarted, the guest alive, no fault line.

The schedule's numbers (D3: 1 s, doubling to 30 s, six unanswered) are
`netd`'s ticks, which run behind the wall clock on a loaded host, so the
wall-clock bounds here are loose upward and tight only downward.

**On `main` before step 2 this rig must fail checks 1 to 3** for the
stated reasons (256-byte segments, pour's writes, into a window of 100; data sent again
into the zero window and the connection given up in about 2 s; the bytes
short), and checks 4 and 5 fail too, on the missing RST. That run is the
control that comes first, recorded in make-targets.md.

`DIAL_PERSIST_RUNS=AB` (say; the runs are A, B, C, D and E) runs only those runs, for a control that
needs one; a run left out is reported as not run, and the verdict is then
INCONCLUSIVE, never a pass.

A firmware stall is INCONCLUSIVE (drive_qemu.boot_stalled). The transcript
is build/dial-persist.txt. About twelve minutes. Run it whenever `netd`'s
`/net/tcp` sender changes: `pump_dials`, `dial_on_segment`'s ACK arm,
`Wire`'s window, probe or give-ups, `dialslots`'s persist schedule, or
`dialprobe pour`.
"""
import importlib.util
import os
import re
import socket
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# The socket netdev's far end, its ARP answers and the frame helpers, from
# test-net-dial (which takes its own from test-echo-reply), not copied.
net_dial = load("net_dial", "test-net-dial.py")
drive_qemu = net_dial.drive_qemu
Wire, arp = net_dial.Wire, net_dial.arp
segment, tcp_of = net_dial.segment, net_dial.tcp_of
PEER_MAC, PEER_IP = net_dial.PEER_MAC, net_dial.PEER_IP
SYN, ACK, FIN, PSH, RST = net_dial.SYN, net_dial.ACK, net_dial.FIN, net_dial.PSH, net_dial.RST

RIG = "test-dial-persist"
IMAGE = os.path.join(ROOT, "build", "esp.img")
TRANSCRIPT = os.path.join(ROOT, "build", "dial-persist.txt")
PORT = 5673
PEER_ISN = 0x30000000
POUR = 65536
SMALL_WINDOW = 100
OPEN_WINDOW = 4096
ZERO_HOLD_S = 60
FIRST_PROBE_S = 5
MAX_GAP_S = 45
RESUME_S = 10
DEAD_PROBES = 6
DEAD_WAIT_S = 240
TAKE_FIRST = 1024
NAP_MS = 20000
HALF_CLOSE_S = 5
TEASE_WAIT_S = 120
NEVER_ACK_WAIT_S = 30
RUNS = os.environ.get("DIAL_PERSIST_RUNS", "ABCDE").upper()


def source_const(path, name):
    with open(os.path.join(ROOT, path)) as fh:
        m = re.search(rf"pub const {name}: u64 = ([\d_]+);", fh.read())
    return int(m.group(1).replace("_", ""))


# D2's cap, read off the source rather than restated.
CAP_S = source_const("dialslots/src/lib.rs", "HELD_IDLE_TICKS") * source_const("syscall-abi/src/lib.rs", "TICK_MS") / 1000
CAP_EARLY_S = 5
CAP_LATE_S = 420  # the ticks ran 36% behind the wall in the first run (409 s for 300)


def pattern(n):
    return bytes(i % 251 for i in range(n))


class Reader:
    """One connection to the guest's `pour`, this script its reader."""

    def __init__(self, wire, gmac, gip, port, cport):
        self.wire, self.gmac, self.gip, self.port, self.cport = wire, gmac, gip, port, cport
        self.rcv_nxt = None
        self.got = bytearray()
        self.fin = False

    def mine(self, f):
        t = tcp_of(f)
        return t is not None and t[1] == self.port and t[2] == self.cport

    def send(self, flags, window):
        self.wire.send(segment(self.gmac, self.gip, self.cport, self.port, PEER_ISN + 1,
                               self.rcv_nxt, flags, b"", window))

    def ack(self, window):
        self.send(ACK, window)

    def connect(self, window):
        self.wire.send(segment(self.gmac, self.gip, self.cport, self.port, PEER_ISN, 0, SYN, b"", window))
        sa = self.wire.wait(lambda f: self.mine(f) and tcp_of(f)[5] & (SYN | ACK) == SYN | ACK, 10)
        if sa is None:
            return False
        self.rcv_nxt = (tcp_of(sa)[3] + 1) & 0xFFFFFFFF
        self.ack(window)
        return True

    def next(self, timeout):
        """The guest's next segment on this connection, as tcp_of gives it."""
        f = self.wire.wait(self.mine, max(0.01, timeout))
        return tcp_of(f) if f is not None else None

    def take(self, t):
        """Keep an in-order segment's bytes and its FIN; True if it moved."""
        seq, flags, data = t[3], t[5], t[6]
        if seq != self.rcv_nxt:
            return False
        self.got += data
        self.rcv_nxt = (self.rcv_nxt + len(data)) & 0xFFFFFFFF
        if flags & FIN:
            self.rcv_nxt = (self.rcv_nxt + 1) & 0xFFFFFFFF
            self.fin = True
        return bool(data) or bool(flags & FIN)


def is_probe(t):
    return not t[6] and not t[5] & (SYN | FIN | RST)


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
    ), label="[dial-persist] ")
    booted = False
    out, faults = "", 0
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
            gip = bytes(int(x) for x in m.groups())
            mark = len(g.transcript())
            wire.drain()
            wire.send(arp(1, PEER_MAC, PEER_IP, b"\0" * 6, gip, b"\xff" * 6))
            a = wire.wait(lambda f: f[12:14] == b"\x08\x06" and f[20:22] == b"\x00\x02" and f[28:32] == gip, 3.0)
            gmac = a[22:28] if a else b"\xff" * 6
            up = a is not None and g.run([("login:", "root"), ("assword", "root"), ("# ", "mount -n /net"),
                                          ("net mounted at /net", "")])
            up = up and g.wait_for("# ", timeout=20)
            check(up, "netd answers ARP, root logs in and `mount -n /net` binds /net")

            def start(port, cport, window, nap=""):
                """`dialprobe pour` on `port`, and this script connected to it."""
                g.type_line(f"dialprobe pour {port} {POUR} {nap}".rstrip())
                if not g.wait_for(r"dialprobe: listening \d", timeout=20):
                    return None
                wire.drain()
                r = Reader(wire, gmac, gip, port, cport)
                return r if r.connect(window) else None

            def poured(since, timeout):
                """`pour`'s last line after transcript offset `since`, waited for."""
                end = time.monotonic() + timeout
                while time.monotonic() < end:
                    hit = re.search(r"dialprobe: poured (\d+) (closed|stopped [^\r\n]*)", g.transcript()[since:])
                    if hit:
                        return hit.group(0)
                    time.sleep(0.2)
                return None

            def fill_first(r, window):
                """Read TAKE_FIRST bytes at `window`, ACKing each segment but
                the last, which the shut's ACK answers: nothing in flight at
                the shut (runs B and C)."""
                end = time.monotonic() + 30
                while time.monotonic() < end:
                    t = r.next(end - time.monotonic())
                    if t is None:
                        break
                    r.take(t)
                    if len(r.got) >= TAKE_FIRST:
                        return True
                    r.ack(window)
                return False

            def shut_and_watch(r, answer, wait_s, since):
                """Shut the window, then watch for `wait_s`: each probe
                answered with 0 when `answer`, else nothing sent. Returns
                (probe times, data segments into the window, RST time, RST
                sequence number), times from the shut. Stops at a RST, or once `pour` has
                stopped and five quiet seconds passed with no RST."""
                r.ack(0)
                t0 = time.monotonic()
                probes, into, rst, rst_seq, stopped_at = [], 0, None, None, None
                while time.monotonic() - t0 < wait_s:
                    if stopped_at is None and re.search(r"dialprobe: poured \d+ stopped", g.transcript()[since:]):
                        stopped_at = time.monotonic()
                    if stopped_at is not None and time.monotonic() - stopped_at > 5:
                        break
                    t = r.next(1.0)
                    if t is None:
                        continue
                    now = time.monotonic() - t0
                    if t[5] & RST:
                        rst, rst_seq = now, t[3]
                        break
                    if t[6]:
                        into += 1
                    elif is_probe(t):
                        probes.append(now)
                    if answer:
                        r.ack(0)
                return probes, into, rst, rst_seq

            def stopped(since):
                return re.search(r"dialprobe: poured \d+ (closed|stopped)", g.transcript()[since:]) is not None

            # Run A: a reader that pauses and comes back (checks 1 to 3).
            since = len(g.transcript())
            r = start(9400, 44100, SMALL_WINDOW) if "A" in RUNS else None
            if "A" not in RUNS:
                pass
            elif r is None:
                check(False, "run A: `dialprobe pour 9400` listens and this script connects")
            else:
                over, end = [], time.monotonic() + 30
                while len(r.got) < TAKE_FIRST and time.monotonic() < end:
                    t = r.next(end - time.monotonic())
                    if t is None:
                        break
                    if len(t[6]) > SMALL_WINDOW:
                        over.append(len(t[6]))
                    r.take(t)
                    r.ack(SMALL_WINDOW)
                check(not over and len(r.got) >= TAKE_FIRST,
                      f"1. advertised a window of {SMALL_WINDOW}, the guest sends no segment longer"
                      + (f" (segments of {sorted(set(over))} bytes)" if over else "")
                      + ("" if len(r.got) >= TAKE_FIRST else f" ({len(r.got)} bytes in 30 s)"))
                # The shut as a full receiver makes it: the next segment
                # refused, its ACK the old one with a window of 0, so the
                # guest has data in flight when it learns the window shut.
                # Run B and C shut it with nothing in flight.
                refused = r.next(10)
                in_flight = refused is not None and len(refused[6]) > 0 and refused[3] == r.rcv_nxt
                r.ack(0)
                probes, into, rst, _ = shut_and_watch(r, True, ZERO_HOLD_S, since)
                gaps = [b - a for a, b in zip(probes, probes[1:])]
                still = not stopped(since)
                held = (in_flight and rst is None and into == 0 and still and len(probes) >= 3
                        and probes[0] <= FIRST_PROBE_S and max(gaps, default=0) <= MAX_GAP_S)
                check(held, f"2. a zero window, shut on a segment in flight, held {ZERO_HOLD_S} s: the guest probes, "
                      f"sends no data into it, no RST, and `pour` still writes ("
                      + ("" if in_flight else "no segment in flight at the shut, ")
                      + f"{len(probes)} probes at "
                      f"{', '.join(f'{p:.1f}' for p in probes[:8])} s, {into} data segments into the window"
                      + (f", RST at {rst:.1f} s" if rst is not None else "")
                      + ("" if still else ", `pour` has stopped") + ")")
                # Opened only in the answer to a probe: the reader's own
                # update lost.
                opened = None
                end = time.monotonic() + MAX_GAP_S + 15
                while opened is None and time.monotonic() < end:
                    t = r.next(end - time.monotonic())
                    if t is None or t[5] & RST:
                        break
                    if is_probe(t):
                        r.ack(OPEN_WINDOW)
                        opened = time.monotonic()
                    else:
                        r.ack(0)
                resumed, half_rst, fin_dropped, fin_acked = None, False, False, False
                if opened is not None:
                    end = time.monotonic() + 180
                    while not r.fin and time.monotonic() < end:
                        t = r.next(end - time.monotonic())
                        if t is None or t[5] & RST:
                            break
                        if t[5] & FIN and not fin_dropped:
                            # Its first FIN lost: it must come again, with no
                            # RST first (the third review of #530).
                            fin_dropped = True
                            continue
                        if r.take(t) and resumed is None and t[6]:
                            resumed = time.monotonic() - opened
                        r.ack(OPEN_WINDOW)
                    if r.fin:
                        # Its FIN ACKed above, the reader keeps its own half
                        # open a while, as an application slow to close does:
                        # the guest must wait, not reset a peer that has
                        # everything (the second review of #530).
                        end = time.monotonic() + HALF_CLOSE_S
                        while time.monotonic() < end:
                            t = r.next(end - time.monotonic())
                            if t is not None and t[5] & RST:
                                half_rst = True
                                break
                        r.send(FIN | ACK, OPEN_WINDOW)
                        # The guest waits for it, and ACKs it (FIN-WAIT-2;
                        # the fourth review of #530).
                        if not half_rst:
                            end = time.monotonic() + 5
                            while not fin_acked and time.monotonic() < end:
                                t = r.next(end - time.monotonic())
                                if t is None or t[5] & RST:
                                    break
                                fin_acked = bool(t[5] & ACK) and t[4] == (PEER_ISN + 2) & 0xFFFFFFFF
                last = poured(since, 20)
                whole = bytes(r.got) == pattern(POUR)
                check(opened is not None and resumed is not None and resumed <= RESUME_S and whole and r.fin
                      and not half_rst and fin_acked and last == f"dialprobe: poured {POUR} closed",
                      f"3. opened only in a probe's answer, the guest resumes and all {POUR} bytes arrive in order with its FIN, "
                      f"sent again when the first is lost, "
                      f"no RST while the reader holds its half open {HALF_CLOSE_S} s, and the reader's FIN then ACKed "
                      f"({'no probe to answer' if opened is None else 'no data after it' if resumed is None else f'data {resumed:.1f} s after'}, "
                      f"{len(r.got)} bytes, {'right' if whole else 'a right start, short' if bytes(r.got) == pattern(len(r.got)) else 'not the pattern'}, "
                      f"{'FIN' if r.fin else 'no FIN'}{', a RST after it' if half_rst else ''}{'' if fin_acked else ', the reader\'s FIN not ACKed'}, pour said {last!r})")
            g.wait_for("# ", timeout=30)

            # Run B: a reader that dies once the window is shut (check 4).
            since = len(g.transcript())
            r = start(9401, 44101, 2048, NAP_MS) if "B" in RUNS else None
            if "B" not in RUNS:
                pass
            elif r is None or not fill_first(r, 2048):
                check(False, "run B: `dialprobe pour 9401` listens, this script connects and reads its first bytes")
            else:
                probes, into, rst, rst_seq = shut_and_watch(r, False, DEAD_WAIT_S, since)
                last = poured(since, 30)
                check(rst is not None and rst_seq == r.rcv_nxt and len(probes) >= DEAD_PROBES and into == 0
                      and last is not None and last.endswith("stopped Reset"),
                      f"4. a reader that answers nothing, its client quiet past the idle reap, is given up on after "
                      f"{DEAD_PROBES} probes, with a RST at its next sequence number, and `pour` reads Reset "
                      f"({len(probes)} probes, {into} data segments into the window, "
                      + (f"RST at {rst:.1f} s, {'at' if rst_seq == r.rcv_nxt else 'not at'} the reader's next sequence number"
                         if rst is not None else "no RST") + f", pour said {last!r})")
            g.wait_for("# ", timeout=30)

            # Run D: a reader that never acknowledges (check 7).
            since = len(g.transcript())
            r = start(9403, 44103, 2048) if "D" in RUNS else None
            if "D" not in RUNS:
                pass
            elif r is None:
                check(False, "run D: `dialprobe pour 9403` listens and this script connects")
            else:
                tries, rst_seq, end = 0, None, time.monotonic() + NEVER_ACK_WAIT_S
                while time.monotonic() < end:
                    t = r.next(end - time.monotonic())
                    if t is None:
                        break
                    if t[5] & RST:
                        rst_seq = t[3]
                        break
                    if t[6]:
                        tries += 1
                last = poured(since, 30)
                check(rst_seq is not None and rst_seq == r.rcv_nxt and last is not None and last.endswith("stopped Reset"),
                      f"7. a reader that never acknowledges is given up on with a RST at its next sequence number, "
                      f"not past the bytes in flight, and `pour` reads Reset ({tries} sends of its data, "
                      + ("no RST" if rst_seq is None else f"RST at {rst_seq - r.rcv_nxt:+d} from the reader's next")
                      + f", pour said {last!r})")
            g.wait_for("# ", timeout=30)

            # Run E: a reader that teases (check 8). Every probe answered
            # with a window of 1, every byte sent into it refused (its ACK
            # the old one, the window 0): no progress, so the tries must run
            # out and the guest give up with a RST, where resetting them at
            # each reopen held the slot for ever (the third review of #530).
            since = len(g.transcript())
            r = start(9404, 44104, 2048) if "E" in RUNS else None
            if "E" not in RUNS:
                pass
            elif r is None or not fill_first(r, 2048):
                check(False, "run E: `dialprobe pour 9404` listens, this script connects, and data comes")
            else:
                r.ack(0)
                teases, rst_seq, end = 0, None, time.monotonic() + TEASE_WAIT_S
                while time.monotonic() < end:
                    t = r.next(end - time.monotonic())
                    if t is None:
                        break
                    if t[5] & RST:
                        rst_seq = t[3]
                        break
                    if is_probe(t):
                        r.ack(1)
                        teases += 1
                    elif t[6]:
                        r.ack(0)
                last = poured(since, 30)
                check(rst_seq is not None and rst_seq == r.rcv_nxt and last is not None and last.endswith("stopped Reset"),
                      f"8. a reader that reopens by a byte and refuses it is given up on within {TEASE_WAIT_S} s, with a RST at its "
                      f"next sequence number, and `pour` reads Reset ({teases} reopenings, "
                      + ("no RST" if rst_seq is None else f"RST at {rst_seq - r.rcv_nxt:+d} from the reader's next")
                      + f", pour said {last!r})")
            g.wait_for("# ", timeout=30)

            # Run C: a reader that answers every probe with 0 (check 5).
            since = len(g.transcript())
            r = start(9402, 44102, 2048, NAP_MS) if "C" in RUNS else None
            if "C" not in RUNS:
                pass
            elif r is None or not fill_first(r, 2048):
                check(False, "run C: `dialprobe pour 9402` listens, this script connects and reads its first bytes")
            else:
                probes, into, rst, rst_seq = shut_and_watch(r, True, CAP_S + CAP_LATE_S, since)
                last = poured(since, 30)
                check(rst is not None and CAP_S - CAP_EARLY_S <= rst <= CAP_S + CAP_LATE_S and into == 0
                      and rst_seq == r.rcv_nxt
                      and last is not None and last.endswith("stopped Reset"),
                      f"5. a window held at 0, its client quiet past the idle reap, is given up on at the cap, {CAP_S:.0f} s, "
                      f"with a RST at the reader's next sequence number, and `pour` reads Reset "
                      f"({len(probes)} probes, {into} data segments into the window, "
                      + (f"RST at {rst:.1f} s, {'at' if rst_seq == r.rcv_nxt else 'not at'} the reader's next sequence number"
                         if rst is not None else "no RST") + f", pour said {last!r})")
            g.wait_for("# ", timeout=30)

            during = g.transcript()[mark:]
            wedged, restarted = during.count("wedged"), during.count("restarted")
            check(wedged == 0 and restarted == 0 and g.proc.poll() is None,
                  f"6. no server called wedged or restarted, the guest alive ({wedged} wedged, {restarted} restarted)")
        out = g.transcript()
        faults = g.aborts()
        with open(TRANSCRIPT, "w") as fh:
            fh.write(out)
    except socket.timeout:
        out, faults = g.transcript(), g.aborts()
        print("[dial-persist] QEMU never connected to the socket netdev", flush=True)
    finally:
        g.stop()
        lst.close()
    if drive_qemu.boot_stalled(RIG, "boot", out, faults):
        return drive_qemu.verdict(RIG, 0, 1)
    if not booted:
        check(False, "the boot reaches netd and a login")
    check(faults == 0, f"no fault lines in QEMU's trace ({faults})")
    failed = sum(1 for ok, _ in checks if not ok)
    left = "".join(x for x in "ABCDE" if x not in RUNS)
    if left and not failed:
        print(f"{RIG}: INCONCLUSIVE, run(s) {left} not run (DIAL_PERSIST_RUNS={RUNS})")
        return drive_qemu.INCONCLUSIVE
    return drive_qemu.verdict(RIG, failed, 0)


if __name__ == "__main__":
    sys.exit(main())
