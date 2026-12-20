#!/usr/bin/env python3
"""sshd on QEMU, a command over SSH from the Mac's own ssh.

    python3 scripts/test-ssh.py   (or `make test-ssh`, which builds the image)

Step 4 of `docs/roadmap/roadmap-ssh.md`. One boot of a copy of
build/espext2.img, whose root is ext2: D5 honours an `authorized_keys`
only where the filesystem says who may write it, and FAT32 says nothing
(`sshd` refuses there). QEMU's user networking forwards a free port on
127.0.0.1 to the guest's port 22.

`sshd` is the supervised server in slot 6 (step 5): it boots with no host
key, says so and holds no listener. In the guest, as root: `sshkeygen`,
whose public line is read off the console for known_hosts and which tells
`sshd`, printing its answer, `sshd: listening on 22`; then the user `user`'s
`~/.ssh/authorized_keys`, made with a fresh test key, owned by `user`, mode
600 under a directory of mode 700.

From the Mac, `ssh -l user`:
- `id` runs as the user: `uid=1000(user)`;
- `ls /` lists the root, `uptime` answers, both exit 0;
- an unknown command exits 127 with sshd's line on stderr;
- `cat /bin/useradd`, larger than 64 KiB, comes back byte for byte;
- `outprobe 262144`, 256 KiB of byte i = i % 251, written faster than the
  connection carries it, with the client rekeying every 64 KiB: sshd's
  engine fills, and takes part of a message or none of it (a key
  exchange), so sshd must hold the rest. Byte for byte, so a message
  dropped or sent twice shows. No file on the image did this: QEMU's
  user networking and the Mac's sockets buffer more than the largest,
  and `cat` is slower than the connection, so a mutation that dropped a
  held message passed with `cat` of sshd's 108 KB binary rekeyed every
  16 KiB, and
  through a relay that stalled the connection for 2 s;
- a second `id` after all that: sshd serves one connection after another.

The review of #540's, each failing on the sshd before it:
- `sshkeygen reload` typed at the console during the `ssh -N` login is
  answered within 10 s (sshd read no mail before a command);
- with the host key chmod 644, `sshkeygen reload` gets sshd's reason and a
  connection is refused; after chmod 600 and another `reload`, the same
  key is served again, with no new key made;
- root, logged in over SSH, runs `sshkeygen -f`: it ends (its call to sshd
  was taken as its output and never answered), and the next connection
  presents the new key, the old one refused by ssh.

The review of #539's findings, each check failing before its fix but the
second, whose race no run here has hit:
- `outprobe 4194304` through a relay that stops reading from the guest
  for 45 s (a 4 KiB receive buffer on its socket to QEMU): all of it, or
  a whole prefix, a status that is not 0 and sshd's line saying the
  client stopped reading. Before the fix a message was lost and the
  status was 0. A 6 s stop of ssh itself, and a 15 s stall, did not
  reach the guest;
- `stackprobe 200`, which faults at once, five times: status 255 each
  time (a command gone before sshd reads its identity used to hang it);
- a 300-byte command: 126 and a line naming its start, not zeros;
- `id` + ESC + `[2J`: 127, the escape shown as `?` to the client and on
  the console;
- `ssh -N`, a login that asks for no command: closed at 60 s, and the
  next connection served. Not queued behind it: netd drops a connection
  sshd has not taken after 12 s, a matter for step 6.

The controls, each refused:
- a client key not in authorized_keys: `Permission denied (publickey)`;
- `root`, who has no authorized_keys: refused the same way;
- a known_hosts with another host key: ssh refuses the host;
- authorized_keys made writable by others (`chmod 666`): refused, and
  sshd says why on the console (D5, OpenSSH's StrictModes).

No fault lines but stackprobe's five. The transcript is
build/test-ssh.txt. About three minutes (191 s on 2026-12-17). Run
it whenever sshd, sshkeygen, sshproto or the `/net/tcp` dial-in path
changes.
"""
import importlib.util
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


drive_qemu = load("drive_qemu", "drive-qemu.py")
sshproto_rig = load("sshproto_rig", "test-sshproto.py")

RIG = "test-ssh"
SOURCE = os.path.join(ROOT, "build", "espext2.img")
IMAGE = os.path.join(ROOT, "build", "test-ssh.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-ssh.txt")
# The image's /bin/useradd is the ESP's USERADD, copied by the ext2 build.
BIG = os.path.join(ROOT, "build", "esp", "bin", "USERADD")
FLOOD = 256 * 1024
# Output for a client that stops reading: more than the Mac's sockets,
# QEMU's user networking and sshd's own buffer hold together.
STALL_FLOOD = 4 * 1024 * 1024
STALL_AFTER = 64 * 1024
STALL_S = 45
# sshd's limit from connection to command, and a margin over it.
COMMAND_GRACE_S = 60
TIMEOUT = 120


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class Client:
    def __init__(self, tmp, port, hostkey):
        self.tmp, self.port, self.hostkey = tmp, port, hostkey
        for name in ("id", "stranger", "otherhost"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", name,
                            "-f", os.path.join(tmp, name)], check=True)

    def pub(self, name):
        with open(os.path.join(self.tmp, f"{name}.pub")) as f:
            return " ".join(f.read().split()[:2])

    def argv(self, command, user="user", key="id", hostkey=None, extra=(), log_name="ssh.log", port=None):
        port = port or self.port
        kh = os.path.join(self.tmp, f"known_hosts.{log_name}")
        with open(kh, "w") as f:
            f.write(f"[127.0.0.1]:{port} {hostkey or self.hostkey}\n")
        log = os.path.join(self.tmp, log_name)
        if os.path.exists(log):
            os.remove(log)
        return log, sshproto_rig.ssh_argv(log, kh, os.path.join(self.tmp, key), port, user, command, extra)

    def ssh(self, command, user="user", key="id", hostkey=None, extra=()):
        log, argv = self.argv(command, user, key, hostkey, extra)
        t = time.time()
        try:
            r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT)
            rc, out, err = r.returncode, r.stdout, r.stderr.decode(errors="replace")
        except subprocess.TimeoutExpired as e:
            rc, out, err = "timeout", e.stdout or b"", (e.stderr or b"").decode(errors="replace")
        slog = open(log, errors="replace").read() if os.path.exists(log) else ""
        print(f"{RIG}: {command[:40]!r}: {time.time() - t:.1f} s, {len(out)} bytes", file=sys.stderr)
        return rc, out, err, slog

    def stalled(self, command, on_stall=None):
        """`command` through a relay that stops reading from the guest for
        STALL_S once STALL_AFTER bytes have come from it. Its socket to
        QEMU has a 4 KiB receive buffer: stopping ssh itself (SIGSTOP) for
        6 s reached nothing, the Mac's sockets took 330 KB meanwhile.
        `on_stall`, if given, runs on a thread of its own as the stall
        begins."""
        relay = socket.socket()
        relay.bind(("127.0.0.1", 0))
        relay.listen(1)
        stopped = []

        def run():
            c, _ = relay.accept()
            g = socket.socket()
            g.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
            g.connect(("127.0.0.1", self.port))

            def pipe(src, dst, stall):
                seen = 0
                try:
                    while True:
                        b = src.recv(4096)
                        if not b:
                            break
                        dst.sendall(b)
                        seen += len(b)
                        if stall and not stopped and seen >= STALL_AFTER:
                            stopped.append(True)
                            if on_stall:
                                threading.Thread(target=on_stall, daemon=True).start()
                            time.sleep(STALL_S)
                except OSError:
                    pass
                for x in (src, dst):
                    try:
                        x.shutdown(socket.SHUT_RDWR)
                    except OSError:
                        pass
            threading.Thread(target=pipe, args=(c, g, False), daemon=True).start()
            pipe(g, c, True)
        threading.Thread(target=run, daemon=True).start()
        log, argv = self.argv(command, log_name="stall.log", port=relay.getsockname()[1])
        t = time.time()
        try:
            r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT + STALL_S)
            rc, o, e = r.returncode, r.stdout, r.stderr
        except subprocess.TimeoutExpired as x:
            rc, o, e = "timeout", x.stdout or b"", x.stderr or b""
        relay.close()
        e = e.decode(errors="replace")
        print(f"{RIG}: {command!r} through a {STALL_S} s stall: {time.time() - t:.1f} s, {len(o)} bytes, exit {rc}", file=sys.stderr)
        return rc, o, e, bool(stopped)

    def idle(self):
        """A client that logs in and asks for no command (`ssh -N`),
        left running: its Popen and when it started."""
        log, argv = self.argv("", extra=("-N",), log_name="idle.log")
        return subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                stderr=subprocess.PIPE), time.time()


def main() -> int:
    if not os.path.exists(SOURCE):
        sys.exit(f"{RIG}: {SOURCE} is missing - run it as `make {RIG}`")
    port = free_port()
    shutil.copyfile(SOURCE, IMAGE)
    checks = []
    tmp = tempfile.mkdtemp(prefix="test-ssh.")
    guest = drive_qemu.Guest(IMAGE, label=f"{RIG}: ", extra_args=[
        "-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{port}-:22",
        "-device", "virtio-net-device,netdev=net0",
    ])
    results = {}
    try:
        driven = guest.run([("login:", "root"), ("assword", "root"), ("# ", "")])
        boot = guest.transcript()
        checks.append(("sshd booted with no host key says so, and does not listen",
                       "sshd: no host key" in boot and "listening on 22" not in boot))
        driven = driven and guest.run([("", "sshkeygen")])
        m = driven and guest.wait_for(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", timeout=60)
        hostkey = None
        if m:
            found = re.findall(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", guest.transcript())
            hostkey = found[-1] if found else None
        checks.append(("sshkeygen made a host key and printed it", hostkey is not None))
        client = Client(tmp, port, hostkey or "ssh-ed25519 AAAA")
        if hostkey:
            driven = guest.run([
                ("# ", "mkdir /Users/user/.ssh"),
                ("# ", f"write /Users/user/.ssh/authorized_keys {client.pub('id')} test"),
                ("# ", "chown user /Users/user/.ssh/authorized_keys"),
                ("# ", "chown user /Users/user/.ssh"),
                ("# ", "chmod 600 /Users/user/.ssh/authorized_keys"),
                ("# ", "chmod 700 /Users/user/.ssh"),
                ("# ", ""),
            ])
            # sshkeygen prints sshd's answer to its SSHOP_HOSTKEY after its
            # own name, told from sshd's console line (the review of #540:
            # matched on that line, the check could not fail).
            text = guest.transcript()
            listening = text.find("sshkeygen: sshd: listening on 22", text.find("sshkeygen: ssh-ed25519"))
            checks.append(("sshkeygen told sshd, and sshd answered that it is listening", driven and listening >= 0))
        if hostkey and driven:
            results["id"] = client.ssh("id")
            results["ls"] = client.ssh("ls /")
            results["uptime"] = client.ssh("uptime")
            results["missing"] = client.ssh("frobnicate now")
            results["big"] = client.ssh("cat /bin/useradd")
            results["flood"] = client.ssh(f"outprobe {FLOOD}", extra=("-o", "RekeyLimit=64K"))
            # Root's SSHOP_HOSTKEY while the command's output is held:
            # answered at once (the second review of #540: no mail was read
            # while a message was held, which here is the stall's rest).
            # After the stall kill, keyed on the kernel's line for it: before
            # it, the live command's retried sends filled the four-place
            # mailbox and sshkeygen was told sshd is busy. Since every sender
            # has a place (roadmap-mailbox.md) that cannot happen, but the
            # check is kept where it was proven. The kill came 5 to 25 s in,
            # as the buffers between drained, so no fixed delay times it.
            def reload_in_stall():
                begun = len(guest.transcript())
                until = time.time() + STALL_S - 10
                while time.time() < until and not re.search(r"task \d+ killed\r\n", guest.transcript()[begun:]):
                    time.sleep(0.2)
                mark = len(guest.transcript())
                asked = time.time()
                guest.type_line("sshkeygen reload")
                deadline = asked + 30
                while time.time() < deadline and "sshkeygen: sshd: " not in guest.transcript()[mark:]:
                    time.sleep(0.2)
                results["reload in stall"] = (time.time() - asked, guest.transcript()[mark:])
            results["stall"] = client.stalled(f"outprobe {STALL_FLOOD}", on_stall=reload_in_stall)
            results["faults"] = [client.ssh("stackprobe 200") for _ in range(5)]
            results["long"] = client.ssh("a" * 300)
            results["escape"] = client.ssh("id\x1b[2J")
            # Not queued behind it: netd reaps a connection sshd has not
            # taken after 12 s, a capacity matter for step 6.
            idle, idle_start = client.idle()
            # Root's SSHOP_HOSTKEY during that login: answered at once, not
            # when the connection ends (the review of #540: sshd read no
            # mail before a command).
            time.sleep(5)
            mark = len(guest.transcript())
            asked = time.time()
            guest.type_line("sshkeygen reload")
            got = guest.wait_for(r"sshkeygen: sshd: [^\r\n]*\r\n", timeout=TIMEOUT)
            results["reload during login"] = (bool(got), time.time() - asked, guest.transcript()[mark:])
            try:
                idle.wait(timeout=TIMEOUT)
            except subprocess.TimeoutExpired:
                idle.kill()
                idle.wait()
            results["idle"] = (idle.returncode, time.time() - idle_start)
            results["after idle"] = client.ssh("id")
            results["id again"] = client.ssh("id")
            results["stranger"] = client.ssh("id", key="stranger")
            results["root"] = client.ssh("id", user="root")
            results["otherhost"] = client.ssh("id", hostkey=client.pub("otherhost"))
            guest.type_line("chmod 666 /Users/user/.ssh/authorized_keys")
            time.sleep(3)
            results["strict"] = client.ssh("id")
            # A key sshd cannot use, made usable, read again with no new key
            # made (the review of #540: only `sshkeygen -f` could tell sshd).
            # Each mark is taken before `reload` is typed: its answer can
            # come before run() returns.
            guest.run([("", "chmod 600 /Users/user/.ssh/authorized_keys"), ("# ", "chmod 644 /etc/ssh/host_ed25519"),
                       ("# ", "")])
            mark = len(guest.transcript())
            guest.type_line("sshkeygen reload")
            guest.wait_for(r"sshkeygen: sshd: [^\r\n]*\r\n", timeout=60)
            results["reload 644"] = guest.transcript()[mark - 40:]
            results["key 644"] = client.ssh("id")
            guest.run([("# ", "chmod 600 /etc/ssh/host_ed25519"), ("# ", "")])
            mark = len(guest.transcript())
            guest.type_line("sshkeygen reload")
            guest.wait_for(r"sshkeygen: sshd: [^\r\n]*\r\n", timeout=60)
            results["reload 600"] = guest.transcript()[mark - 40:]
            results["key 600"] = client.ssh("id")
            # Root replaces the key from over SSH: sshkeygen is then the
            # session's command, and its SSHOP_HOSTKEY a call from it (the
            # review of #540: taken as output, never answered, a hang).
            guest.run([("# ", "mkdir /.ssh"),
                       ("# ", f"write /.ssh/authorized_keys {client.pub('id')} test"),
                       ("# ", "chmod 600 /.ssh/authorized_keys"),
                       ("# ", "chmod 700 /.ssh"), ("# ", "")])
            results["rekey"] = client.ssh("sshkeygen -f", user="root")
            fresh = re.findall(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", results["rekey"][1].decode(errors="replace"))
            results["old key"] = client.ssh("id")
            results["new key"] = client.ssh("id", hostkey=fresh[-1]) if fresh else None
            time.sleep(2)
        out = guest.transcript()
        faults = guest.aborts()
    finally:
        guest.stop()
        os.remove(IMAGE)
    with open(TRANSCRIPT, "w") as fh:
        fh.write(out)

    def ok(name, want_rc, out_re=None, err_re=None):
        r = results.get(name)
        if r is None:
            return False, "not run"
        rc, o, e, slog = r
        good = rc == want_rc
        if out_re is not None:
            good = good and re.search(out_re, o.decode(errors="replace")) is not None
        if err_re is not None:
            good = good and (re.search(err_re, e) is not None or re.search(err_re, slog) is not None)
        detail = f"exit {rc}, stdout {o[:120]!r}, stderr {e[-300:]!r}"
        return good, detail

    with open(BIG, "rb") as f:
        big = f.read()
    flood = bytes(i % 251 for i in range(FLOOD))
    for name, (good, detail) in [
        ("`id` runs as the user", ok("id", 0, r"uid=1000\(user\)")),
        ("`ls /` lists the root", ok("ls", 0, r"bin")),
        ("`uptime` answers", ok("uptime", 0, r"\d")),
        ("an unknown command exits 127", ok("missing", 127, None, r"sshd: frobnicate: not found")),
        ("a second connection after the others", ok("id again", 0, r"uid=1000\(user\)")),
        ("control: a key not authorised", ok("stranger", 255, None, r"Permission denied \(publickey\)")),
        ("control: root, with no authorized_keys", ok("root", 255, None, r"Permission denied \(publickey\)")),
        ("control: another host key", ok("otherhost", 255, None, r"Host key verification failed")),
        ("control: authorized_keys writable by others", ok("strict", 255, None, r"Permission denied \(publickey\)")),
    ]:
        checks.append((name, good, detail))
    r = results.get("big")
    checks.append((f"`cat /bin/useradd`: {len(big)} bytes, byte for byte",
                   r is not None and r[0] == 0 and r[1] == big,
                   "not run" if r is None else f"exit {r[0]}, {len(r[1])} bytes, stderr {r[2][-300:]!r}"))
    r = results.get("flood")
    # The first NEWKEYS is the connection's own; every one after is a rekey.
    newkeys = r[3].count("SSH2_MSG_NEWKEYS received") if r else 0
    checks.append((f"`outprobe {FLOOD}`, rekeyed every 64 KiB: byte for byte",
                   r is not None and r[0] == 0 and r[1] == flood and newkeys >= 3,
                   "not run" if r is None else f"exit {r[0]}, {len(r[1])} bytes, {newkeys} NEWKEYS, stderr {r[2][-300:]!r}"))
    r = results.get("stall")
    stall_ok, stall_detail = False, "not run"
    if r is not None:
        rc, o, e, stopped = r
        flood4 = bytes(i % 251 for i in range(STALL_FLOOD))
        whole = rc == 0 and o == flood4
        # Ended visibly: a status that is not 0, a line saying why, and
        # what did come is the output's start, with no hole in it.
        ended = rc not in (0, "timeout") and o == flood4[:len(o)] and "stopped reading" in e
        stall_ok = stopped and (whole or ended)
        stall_detail = (f"exit {rc}, {len(o)} of {STALL_FLOOD} bytes, a prefix {o == flood4[:len(o)]}, "
                        f"stopped {stopped}, stderr {e[-200:]!r}")
    checks.append((f"a client stopped {STALL_S} s mid-output: all of it, or ended with a status and a line, never a gap",
                   stall_ok, stall_detail))
    fr = results.get("faults") or []
    checks.append(("a command that faults at once: status 255, five times out of five",
                   len(fr) == 5 and all(x[0] == 255 and "sshd:" not in x[2] for x in fr),
                   "; ".join(f"exit {x[0]}" for x in fr) or "not run"))
    r = results.get("long")
    want = "sshd: " + "a" * 48 + ": is too long"
    checks.append(("a 300-byte command: 126, its line readable",
                   r is not None and r[0] == 126 and want in r[2] and "\0" not in r[2],
                   "not run" if r is None else f"exit {r[0]}, stderr {r[2][-120:]!r}"))
    r = results.get("escape")
    checks.append(("a command with an escape: 127, the escape shown as ? to the client",
                   r is not None and r[0] == 127 and "sshd: id?[2J: not found" in r[2],
                   "not run" if r is None else f"exit {r[0]}, stderr {r[2][-120:]!r}"))
    checks.append(("the console's log lines carry no client bytes raw (no NUL, no ESC)",
                   "runs: id?[2J" in out and "runs: id\x1b" not in out and "runs: \0" not in out
                   and "runs: a" in out))
    r = results.get("after idle")
    checks.append((f"a login with no command is closed within {COMMAND_GRACE_S} s and a bit, and the next one served",
                   r is not None and r[0] == 0 and "uid=1000(user)" in r[1].decode(errors="replace")
                   and results.get("idle", (None, 0))[0] == 255
                   and results["idle"][1] < COMMAND_GRACE_S + 30,
                   "not run" if r is None else f"next: exit {r[0]}; idle client: {results.get('idle')}"))
    checks.append(("sshd said why it refused the writable file",
                   re.search(r"sshd: .*authorized_keys.*(writ|others)", out) is not None))
    # The five faults are stackprobe's, on purpose: each is one line of the
    # kernel's and one abort in QEMU's trace, and there is nothing else.
    killed = out.count("killed after fault")
    checks.append(("no fault lines but stackprobe's five", killed == 5 and faults == 5 and "EXCEPTION" not in out,
                   f"{killed} killed after fault, {faults} aborts"))
    # sshd is supervised (step 5): a stall, an idle login or a long flood
    # taken for a wedge would restart it under the session, and sshd would
    # say it listens again.
    restarts = re.findall(r"server slot 6 restarted[^\r\n]*", out)
    checks.append(("the supervisor never restarted sshd", not restarts, f"{restarts}"))
    r = results.get("reload in stall")
    checks.append(("`sshkeygen reload` while a command's output is held is answered within 10 s",
                   r is not None and r[0] < 10 and "serving a connection" in r[1],
                   "not run" if r is None else f"{r[0]:.1f} s, {r[1].strip()[-160:]!r}"))
    r = results.get("reload during login")
    checks.append(("`sshkeygen reload` during a login with no command is answered within 10 s",
                   r is not None and r[0] and r[1] < 10 and "serving a connection" in r[2],
                   "not run" if r is None else f"{r[1]:.1f} s, {r[2].strip()[-160:]!r}"))
    r = results.get("reload 644")
    checks.append(("`sshkeygen reload` with the key mode 644: sshd says why, and refuses connections",
                   r is not None and "sshkeygen: sshd: /etc/ssh/host_ed25519 may be read by others" in r
                   and results["key 644"][0] == 255,
                   "not run" if r is None else f"{r.strip()[-160:]!r}, ssh exit {results['key 644'][0]}"))
    r = results.get("reload 600")
    checks.append(("`sshkeygen reload` after chmod 600: listening again, the same key served",
                   r is not None and "sshkeygen: sshd: listening on 22" in r and results["key 600"][0] == 0,
                   "not run" if r is None else f"{r.strip()[-160:]!r}, ssh exit {results['key 600'][0]}"))
    r = results.get("rekey")
    checks.append(("root runs `sshkeygen -f` over SSH: it ends, and sshd says it takes the key after",
                   r is not None and r[0] == 0 and b"sshkeygen: ssh-ed25519" in r[1]
                   and b"sshkeygen: sshd: serving a connection" in r[1],
                   "not run" if r is None else f"exit {r[0]}, stdout {r[1][-200:]!r}, stderr {r[2][-200:]!r}"))
    for name, (good, detail) in [
        ("the next connection presents the new key: the old one is refused", ok("old key", 255, None, r"Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED")),
        ("the next connection presents the new key: it is served", ok("new key", 0, r"uid=1000\(user\)")),
    ]:
        checks.append((name, good, detail))

    failed = 0
    for c in checks:
        name, good = c[0], c[1]
        print(f"{'ok  ' if good else 'FAIL'} {name}")
        if not good:
            failed += 1
            if len(c) > 2:
                print(f"     {c[2]}")
    print(f"transcript: {TRANSCRIPT}")
    shutil.rmtree(tmp, ignore_errors=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
