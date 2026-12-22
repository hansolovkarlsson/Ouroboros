#!/usr/bin/env python3
"""sshd's capacity and keepalive (SSH step 6, docs/roadmap/roadmap-ssh.md).

One boot of a copy of the ext2 image (build/espext2.img), sshd's port 22
forwarded to a free port on 127.0.0.1, the host key made and the user's
authorized_keys written as test-ssh does. A "holder" is a raw TCP
connection that sends a version line and nothing more, which sshd serves
as a session not yet logged in (60 s of grace). Checks:

1. With one holder connected, `ssh id` is served, within 20 s: two
   sessions at once (D7). Before step 6 sshd served one connection at a
   time, and netd dropped one it had not taken after 12 s.
2. With two holders, a third connection, `ssh id`, is turned away at once
   with `Received disconnect ...:12: too many connections` (S2; RFC
   4253's reason 12, which was 4 until the review of #543).
3. With the holders closed, `ssh id` is served again: their slots came
   back.
3b. A holder that reads all sshd sends and then closes with a RST
   (SO_LINGER 0) is said on the console within 10 s: `sshd: connection
   ended: cut off at netd ...`, from netd's `status`, `Reset` (the
   follow-up from the board's cable pull, 2026-12-21: such an ending was
   silent). Its control: one that reads all and closes with a FIN, the
   client's own leaving, adds no such line in 10 s.
4. Two clients run `recv`, which waits quietly for ever: one direct, and
   one through a relay that, once both commands run, stops passing bytes
   either way and keeps both sockets open, a client that is gone without
   a FIN. sshd must end the silent one after three unanswered keepalives,
   60 s apart (D8), saying so on the console, not before 195 s (two
   would close it at 180 s) and not after 270 s from the freeze; its command must be killed; and the
   direct client, idle as long but answering, must still be connected.
5. With the direct client still connected, `ssh id` is served: the silent
   session's place came back.
6. Root's `sshkeygen reload` with that session open is told sshd waits
   for the sessions; an `ssh id` meanwhile is turned away within 10 s
   with `...:7: reading its host key again`; once the direct client is
   killed sshd listens again and `ssh id` is served (the review of #543:
   during a reload sshd read no connection, and netd reset each at 12 s).
7. No fault lines in QEMU's trace.

The transcript is build/test-ssh-capacity.txt. About six minutes. Run it
whenever sshd's sessions, its keepalive, sshproto's keepalive or refusal,
netd's MAX_DIAL or the /net/tcp dial-in path changes.
"""
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import importlib.util  # noqa: E402


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


drive_qemu = load("drive_qemu", "drive-qemu.py")
test_ssh = load("test_ssh", "test-ssh.py")

ROOT = os.path.dirname(HERE)
RIG = "test-ssh-capacity"
SOURCE = os.path.join(ROOT, "build", "espext2.img")
IMAGE = os.path.join(ROOT, "build", "test-ssh-capacity.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-ssh-capacity.txt")
KEEPALIVE_S = 60
GONE_LINE = r"sshd: [^\r\n]*answered none of three keepalives[^\r\n]*"
CUT_LINE = r"sshd: connection ended: cut off at netd"

checks = []


def check(ok, what):
    checks.append((bool(ok), what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)
    return ok


def holder(port):
    """A connection that sends a version line and nothing more."""
    s = socket.create_connection(("127.0.0.1", port), timeout=10)
    s.sendall(b"SSH-2.0-holder\r\n")
    return s


def said_after(guest, mark, pattern, timeout):
    """Whether `pattern` appears in the transcript past `mark` within
    `timeout` s. Not `wait_for`, whose own mark may lie before a line an
    earlier check's closes printed."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        if re.search(pattern, guest.transcript()[mark:]):
            return True
        time.sleep(0.25)
    return bool(re.search(pattern, guest.transcript()[mark:]))


def drain(s):
    """Read what sshd sent until it has been quiet for a second, so a close
    leaves nothing unread (a close with input unread is a RST, not a FIN)."""
    s.settimeout(1)
    got = 0
    while True:
        try:
            data = s.recv(65536)
        except socket.timeout:
            return got
        if not data:
            return got
        got += len(data)


class SilentRelay:
    """Passes one client's bytes to the guest and back until `freeze`, then
    passes none either way and keeps both sockets open: a client gone with
    no FIN and no RST, as far as sshd can tell."""

    def __init__(self, target_port):
        self.target_port = target_port
        self.frozen = threading.Event()
        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(1)
        self.port = self.sock.getsockname()[1]
        self.held = []
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        c, _ = self.sock.accept()
        s = socket.create_connection(("127.0.0.1", self.target_port))
        self.held = [c, s]
        for a, b in ((c, s), (s, c)):
            threading.Thread(target=self.pipe, args=(a, b), daemon=True).start()

    def pipe(self, src, dst):
        src.settimeout(0.5)
        while not self.frozen.is_set():
            try:
                data = src.recv(65536)
            except socket.timeout:
                continue
            except OSError:
                return
            if not data or self.frozen.is_set():
                return
            try:
                dst.sendall(data)
            except OSError:
                return

    def freeze(self):
        self.frozen.set()


def background(client, command, port=None, log_name="bg.log"):
    log, argv = client.argv(command, log_name=log_name, port=port)
    return subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def timed_ssh(client, command):
    t = time.time()
    rc, out, err, slog = client.ssh(command)
    return rc, out, slog, time.time() - t


def main() -> int:
    if not os.path.exists(SOURCE):
        sys.exit(f"{RIG}: {SOURCE} is missing - run it as `make {RIG}`")
    port = test_ssh.free_port()
    shutil.copyfile(SOURCE, IMAGE)
    tmp = tempfile.mkdtemp(prefix=f"{RIG}.")
    guest = drive_qemu.Guest(IMAGE, label=f"{RIG}: ", extra_args=[
        "-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{port}-:22",
        "-device", "virtio-net-device,netdev=net0",
    ])
    procs = []
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"), ("# ", ""), ("", "sshkeygen")])
        m = driven and guest.wait_for(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", timeout=60)
        found = re.findall(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", guest.transcript()) if m else []
        hostkey = found[-1] if found else None
        if not check(hostkey, "sshkeygen made a host key"):
            return 1
        client = test_ssh.Client(tmp, port, hostkey)
        driven = guest.run([
            ("# ", "mkdir /Users/user/.ssh"),
            ("# ", f"write /Users/user/.ssh/authorized_keys {client.pub('id')} test"),
            ("# ", "chown user /Users/user/.ssh/authorized_keys"),
            ("# ", "chown user /Users/user/.ssh"),
            ("# ", "chmod 600 /Users/user/.ssh/authorized_keys"),
            ("# ", "chmod 700 /Users/user/.ssh"),
            ("# ", ""),
        ])
        guest.wait_for("listening on 22", timeout=30)
        rc, out, slog, took = timed_ssh(client, "id")
        if not check(rc == 0 and b"uid=1000" in out, f"the first `ssh id` is served: exit {rc}"):
            return 1

        # 1: two at once.
        h1 = holder(port)
        time.sleep(2)
        rc, out, slog, took = timed_ssh(client, "id")
        check(rc == 0 and b"uid=1000" in out and took < 20,
              f"with a session not logged in, `ssh id` is served within 20 s: exit {rc}, {took:.1f} s")

        # 2: a third turned away.
        h2 = holder(port)
        time.sleep(2)
        rc, out, slog, took = timed_ssh(client, "id")
        refused = re.search(r"Received disconnect from 127\.0\.0\.1 port \d+:12: too many connections", slog)
        check(rc == 255 and refused and took < 10,
              f"with two sessions, a third is turned away: too many connections: exit {rc}, {took:.1f} s, "
              f"{'the line' if refused else 'no line'}")

        # 3: their places back.
        h1.close()
        h2.close()
        time.sleep(3)
        rc, out, slog, took = timed_ssh(client, "id")
        check(rc == 0 and b"uid=1000" in out, f"with the two closed, `ssh id` is served again: exit {rc}")

        # 3b: a connection netd cut is said; the client's own FIN is not.
        mark = len(guest.transcript())
        h3 = holder(port)
        time.sleep(1)
        drain(h3)
        h3.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        h3.close()
        cut = said_after(guest, mark, CUT_LINE, 10)
        check(cut, "a connection closed with a RST is said: connection ended: cut off at netd")
        time.sleep(2)
        mark = len(guest.transcript())
        h4 = holder(port)
        time.sleep(1)
        drain(h4)
        h4.shutdown(socket.SHUT_WR)
        drain(h4)
        h4.close()
        time.sleep(10)
        said = re.findall(r"sshd: connection ended", guest.transcript()[mark:])
        check(not said, f"one closed with a FIN, all read, adds no line in 10 s ({len(said)})")

        # 4: keepalive.
        mark = len(guest.transcript())
        live = background(client, "recv", log_name="live.log")
        procs.append(live)
        relay = SilentRelay(port)
        silent = background(client, "recv", port=relay.port, log_name="silent.log")
        procs.append(silent)
        both = guest.wait_for(r"(?:sshd: user runs: recv[\s\S]*){2}", timeout=60)
        check(both and len(re.findall(r"sshd: user runs: recv", guest.transcript()[mark:])) >= 2,
              "two sessions run `recv` at once")
        relay.freeze()
        frozen_at = time.time()
        gone = guest.wait_for(GONE_LINE, timeout=KEEPALIVE_S * 4 + 30)
        after = time.time() - frozen_at
        line = re.findall(GONE_LINE, guest.transcript()[mark:])
        # Three keepalives close it near 240 s; two would at 180 s, so the
        # floor is past that with room for the loop's polling (the review
        # of #543: a floor of 120 s passed with one or two).
        check(gone and line and 3 * KEEPALIVE_S + 15 <= after <= 4 * KEEPALIVE_S + 30,
              f"the silent client is given up on after three keepalives: {after:.0f} s after the freeze, "
              f"{line[-1:] or 'no line'}")
        killed = re.search(r"task \d+ killed", guest.transcript()[mark:])
        check(killed, "its command was killed")
        check(live.poll() is None, "the client that answers is still connected after as long idle")

        # 5: the place came back.
        rc, out, slog, took = timed_ssh(client, "id")
        check(rc == 0 and b"uid=1000" in out,
              f"with the answering client still connected, `ssh id` is served: exit {rc}, {took:.1f} s")

        # 6: a reload while that session is open waits for it to end, and
        # a connection meanwhile is turned away saying why, not left to
        # netd's 12 s reset (the review of #543).
        mark = len(guest.transcript())
        guest.type_line("sshkeygen reload")
        answered = guest.wait_for(r"sshkeygen: sshd: serving connections", timeout=30)
        check(answered, "`sshkeygen reload` with a session open is told it waits for the sessions")
        rc, out, slog, took = timed_ssh(client, "id")
        why = re.search(r"Received disconnect from 127\.0\.0\.1 port \d+:7: reading its host key again", slog)
        check(rc == 255 and why and took < 10,
              f"meanwhile a connection is turned away: reading its host key again: exit {rc}, {took:.1f} s, "
              f"{'the line' if why else 'no line'}")
        live.kill()
        live.wait()
        mark = len(guest.transcript())
        relisten = guest.wait_for(r"sshd: listening on 22", timeout=30)
        rc, out, slog, took = timed_ssh(client, "id")
        check(relisten and rc == 0 and b"uid=1000" in out,
              f"once that session ends, sshd listens again and `ssh id` is served: exit {rc}")
        faults = guest.aborts()
        check(faults == 0, f"no fault lines ({faults})")
    finally:
        for p in procs:
            if p.poll() is None:
                p.kill()
        out = guest.transcript()
        guest.stop()
        with open(TRANSCRIPT, "w") as fh:
            fh.write(out)
    failed = sum(1 for ok, _ in checks if not ok)
    print(f"{RIG}: {failed} of {len(checks)} check(s) failed", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
