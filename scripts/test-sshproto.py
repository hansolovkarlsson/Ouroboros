#!/usr/bin/env python3
"""SSH's protocol engine against the Mac's own ssh, on the host.

    python3 scripts/test-sshproto.py   (or `make test-sshproto`)

Step 3 of `docs/roadmap/roadmap-ssh.md`. `sshproto/examples/harness.rs`
serves the engine on 127.0.0.1 with a fresh host key; this script runs the
Mac's `ssh -vvv -o BatchMode=yes` against it, with a test key and a
`known_hosts` that holds only the harness's key. OpenSSH is the observer
that does not share my reading of RFC 4253, RFC 8731 or OpenSSH's PROTOCOL
files: every check below is something it said.

The checks:
- `echo hello world`: the words come back and ssh exits 0, and its log
  names curve25519-sha256, ssh-ed25519, chacha20-poly1305@openssh.com and
  strict key exchange;
- `exit 7`: ssh exits 7;
- an unknown command: exit 127 and the harness's line on stderr;
- `count 4194304` with `RekeyLimit=1M`, its output not read for the first
  two seconds: 4 MiB byte for byte, past the client's 2 MiB window, with
  the client rekeying more than once mid-stream. A client read at once
  opens its window as fast as data comes, so a server that ignored the
  window passed this until the slow start was added; OpenSSH drops what
  comes past its window, and says so in its log;
- `bytes` fed 1 MiB on stdin: the count comes back, past our own window;
- the same `echo` through the relay with nothing changed, so the controls
  below fail for their fault and not for the relay.

The controls, each refused:
- a `known_hosts` with another host key: ssh refuses the host;
- a client key not in `authorized_keys`: `Permission denied (publickey)`;
- the relay flips one byte in the client's first encrypted packet: the
  harness refuses it as a MAC failure;
- the relay puts an IGNORE in after the client's KEXINIT, or before it:
  strict key exchange refuses both (Terrapin, CVE-2023-48795).

Run it whenever anything in sshproto, or chachapoly's SshCipher, changes.
"""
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
TIMEOUT = 60


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return re.search(r"^host: (\S+)", out, re.M).group(1)


def build():
    target = host_target()
    subprocess.run(["cargo", "build", "-q", "-p", "sshproto", "--example", "harness",
                    "--target", target], cwd=ROOT, check=True)
    return os.path.join(ROOT, "target", target, "debug", "examples", "harness")


# ---- The relay: a man in the middle that changes one thing. ----

IGNORE_PACKET = bytes([0, 0, 0, 12, 6, 2, 0, 0, 0, 0]) + bytes(6)


class Relay:
    """Listens on a port of its own and passes one connection's bytes to the
    harness and back, with one fault in the client's direction:
    - "none": nothing changed;
    - "flip": the 7th byte of the client's first packet after its NEWKEYS
      flipped (inside the encrypted body, past the length);
    - "ignore-after": an unencrypted IGNORE sent after the client's KEXINIT;
    - "ignore-before": the same, before it.
    The client's direction is read as packets until its NEWKEYS, which is
    where encryption starts."""

    def __init__(self, target_port, mode):
        self.target_port = target_port
        self.mode = mode
        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(1)
        self.port = self.sock.getsockname()[1]
        self.done_fault = False
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        c, _ = self.sock.accept()
        s = socket.create_connection(("127.0.0.1", self.target_port))
        threading.Thread(target=self.pipe, args=(s, c), daemon=True).start()
        self.client_side(c, s)

    @staticmethod
    def pipe(src, dst):
        try:
            while True:
                b = src.recv(65536)
                if not b:
                    break
                dst.sendall(b)
        except OSError:
            pass
        for x in (src, dst):
            try:
                x.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def client_side(self, c, s):
        buf = b""
        stage = "version"
        try:
            while True:
                b = c.recv(65536)
                if not b:
                    break
                buf += b
                while True:
                    if stage == "version":
                        i = buf.find(b"\n")
                        if i < 0:
                            break
                        s.sendall(buf[:i + 1])
                        buf = buf[i + 1:]
                        stage = "plain"
                        if self.mode == "ignore-before":
                            s.sendall(IGNORE_PACKET)
                            self.done_fault = True
                    elif stage == "plain":
                        if len(buf) < 6:
                            break
                        n = int.from_bytes(buf[:4], "big")
                        if len(buf) < 4 + n:
                            break
                        pkt, buf = buf[:4 + n], buf[4 + n:]
                        s.sendall(pkt)
                        if pkt[5] == 20 and self.mode == "ignore-after":
                            s.sendall(IGNORE_PACKET)
                            self.done_fault = True
                        if pkt[5] == 21:
                            stage = "first-encrypted"
                    elif stage == "first-encrypted":
                        if self.mode == "flip":
                            if len(buf) < 8:
                                break
                            buf = buf[:6] + bytes([buf[6] ^ 0x01]) + buf[7:]
                            self.done_fault = True
                        stage = "pass"
                    else:
                        if buf:
                            s.sendall(buf)
                            buf = b""
                        break
        except OSError:
            pass
        self.pipe(c, s)


# ---- The client. ----

def ssh_argv(log, known_hosts, key, port, user, command, extra=()):
    """The Mac's ssh as every SSH rig runs it (this one and test-ssh.py):
    no config file, no agent, the one key given, a known_hosts of its own
    and strict checking, -vvv into `log`."""
    return ["ssh", "-F", "/dev/null", "-vvv", "-E", log,
            "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none",
            "-o", f"UserKnownHostsFile={known_hosts}", "-o", "GlobalKnownHostsFile=/dev/null",
            "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=10",
            "-o", "PasswordAuthentication=no", "-o", "KbdInteractiveAuthentication=no",
            "-i", key, "-p", str(port), "-l", user,
            *extra, "127.0.0.1", command]


# ---- The checks. ----

class Rig:
    def __init__(self, tmp):
        self.tmp = tmp
        self.failures = 0
        for name in ("id", "stranger", "otherhost"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", name,
                            "-f", os.path.join(tmp, name)], check=True)
        auth = os.path.join(tmp, "authorized_keys")
        with open(os.path.join(tmp, "id.pub")) as f, open(auth, "w") as out:
            out.write(f.read())
        self.log = os.path.join(tmp, "harness.log")
        self.logf = open(self.log, "w")
        hostkey = os.path.join(tmp, "hostkey.pub")
        self.proc = subprocess.Popen([build(), auth, hostkey], stdout=subprocess.PIPE,
                                     stderr=self.logf, text=True)
        line = self.proc.stdout.readline()
        m = re.match(r"port (\d+)", line)
        if not m:
            raise SystemExit(f"FAIL: the harness did not start: {line!r}")
        self.port = int(m.group(1))
        line = self.proc.stdout.readline()
        m = re.match(r"refuse-port (\d+)", line)
        if not m:
            raise SystemExit(f"FAIL: the harness printed no refusing port: {line!r}")
        self.refuse_port = int(m.group(1))
        with open(hostkey) as f:
            self.hostkey = f.read().strip()
        with open(os.path.join(tmp, "otherhost.pub")) as f:
            self.otherkey = " ".join(f.read().split()[:2])

    def known_hosts(self, port, key):
        path = os.path.join(self.tmp, f"known_hosts.{port}")
        with open(path, "w") as f:
            f.write(f"[127.0.0.1]:{port} {key}\n")
        return path

    def ssh(self, command, port=None, key="id", hostkey=None, extra=(), stdin=b"", slow=0):
        """Runs ssh and answers (exit, stdout, stderr, ssh's log, the
        harness's log for this run). `slow`: seconds before stdout is
        read at all, so the client's buffers fill and only the window
        stops the server; OpenSSH drops data sent past its window
        ("rcvd too much data"), which the byte-for-byte check then sees."""
        port = port or self.port
        kh = self.known_hosts(port, hostkey or self.hostkey)
        log = os.path.join(self.tmp, "ssh.log")
        if os.path.exists(log):
            os.remove(log)
        argv = ssh_argv(log, kh, os.path.join(self.tmp, key), port, "test", command, extra)
        start = os.path.getsize(self.log)
        p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE)
        try:
            if slow:
                p.stdin.write(stdin)
                p.stdin.close()
                stdin = None
                time.sleep(slow)
            out, err = p.communicate(input=stdin, timeout=TIMEOUT)
            rc = p.returncode
        except subprocess.TimeoutExpired:
            p.kill()
            out, err = p.communicate()
            rc = "timeout"
        self.logf.flush()
        with open(self.log, "rb") as f:
            f.seek(start)
            hlog = f.read().decode(errors="replace")
        with open(log, "rb") as f:
            slog = f.read().decode(errors="replace")
        return rc, out, err.decode(errors="replace"), slog, hlog

    def check(self, name, ok, detail):
        print(f"{'PASS' if ok else 'FAIL'}: {name}")
        if not ok:
            self.failures += 1
            for line in detail.strip().splitlines()[-25:]:
                print(f"    {line}")

    def expect(self, name, result, rc, out=None, err=None, slog=(), hlog=(), slog_absent=()):
        got_rc, got_out, got_err, got_slog, got_hlog = result
        problems = []
        if got_rc != rc:
            problems.append(f"exit {got_rc}, wanted {rc}")
        if out is not None and got_out != out:
            problems.append(f"stdout {len(got_out)} bytes {got_out[:60]!r}, wanted {len(out)} bytes {out[:60]!r}")
        # ssh's own error lines go to its log under -E, a command's stderr
        # to stderr: `err` is looked for in both.
        if err is not None and err not in got_err and err not in got_slog:
            problems.append(f"neither stderr nor ssh's log has {err!r}")
        for pat in slog:
            if not re.search(pat, got_slog):
                problems.append(f"ssh's log lacks /{pat}/")
        for pat in slog_absent:
            if re.search(pat, got_slog):
                problems.append(f"ssh's log has /{pat}/")
        for pat in hlog:
            if not re.search(pat, got_hlog):
                problems.append(f"the harness's log lacks /{pat}/")
        detail = "\n".join(problems) + "\n--- stderr\n" + got_err + "\n--- harness\n" + got_hlog \
            + "\n--- ssh -vvv (tail)\n" + "\n".join(got_slog.splitlines()[-15:])
        self.check(name, not problems, detail)

    def relay(self, mode):
        return Relay(self.port, mode)


def shell_with_terminal(rig):
    import fcntl
    import pty
    import select
    import struct
    import termios
    kh = rig.known_hosts(rig.port, rig.hostkey)
    log = os.path.join(rig.tmp, "ssh-tt.log")
    argv = ssh_argv(log, kh, os.path.join(rig.tmp, "id"), rig.port, "test", "", ("-tt",))[:-1]
    start = os.path.getsize(rig.log)
    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(argv[0], argv)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    out = b""

    def wait_for(pat, timeout=10):
        nonlocal out
        end = time.time() + timeout
        while not re.search(pat, out) and time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.2)
            if r:
                try:
                    out += os.read(fd, 4096)
                except OSError:
                    break
        return re.search(pat, out)

    prompt = wait_for(rb"harness\$ ")
    os.write(fd, b"hello\r")
    echoed = wait_for(rb"hello\r\nhello\r\nharness\$ ")
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 33, 101, 0, 0))
    time.sleep(1)
    os.write(fd, b"size\r")
    resized = wait_for(rb"size\r\n101x33\r\n")
    os.write(fd, b"exit\r")
    status = None
    end = time.time() + 10
    while status is None and time.time() < end:
        wait_for(rb"$^", timeout=0.3)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = os.waitstatus_to_exitcode(st)
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    os.close(fd)
    rig.logf.flush()
    with open(rig.log, "rb") as f:
        f.seek(start)
        hlog = f.read().decode(errors="replace")
    pty_line = re.search(r"harness: pty 80x24", hlog)
    resize_line = re.search(r"harness: window-change 101x33", hlog)
    rig.check("a shell with a terminal: prompt, a line echoed and run, a resize, exit 0",
              prompt and echoed and resized and pty_line and resize_line and status == 0,
              f"prompt {bool(prompt)}, echoed {bool(echoed)}, resized {bool(resized)}, "
              f"pty line {bool(pty_line)}, resize line {bool(resize_line)}, exit {status}\n"
              f"--- terminal\n{out[-300:]!r}\n--- harness\n{hlog}")


def main():
    missing = [p for p in ("ssh", "ssh-keygen") if shutil.which(p) is None]
    if missing:
        raise SystemExit(f"FAIL: test-sshproto needs OpenSSH's {' and '.join(missing)} on PATH")
    with tempfile.TemporaryDirectory(prefix="test-sshproto.") as tmp:
        rig = Rig(tmp)
        try:
            run(rig)
        finally:
            rig.proc.kill()
            rig.proc.wait()
        print(f"{rig.failures} failed" if rig.failures else "all passed")
        sys.exit(1 if rig.failures else 0)


def run(rig):
    rig.expect("echo", rig.ssh("echo hello world"), 0, out=b"hello world\n",
               slog=[r"kex: algorithm: curve25519-sha256",
                     r"kex: host key algorithm: ssh-ed25519",
                     r"kex: server->client cipher: chacha20-poly1305@openssh.com",
                     r"kex: client->server cipher: chacha20-poly1305@openssh.com",
                     r"will use strict KEX ordering",
                     r"Authenticated to 127\.0\.0\.1 .* using \"publickey\""],
               hlog=[r"exec \"echo hello world\" as \"test\""])
    rig.expect("exit status", rig.ssh("exit 7"), 7)
    rig.expect("unknown command", rig.ssh("frobnicate"), 127, out=b"",
               err="harness: frobnicate: not found")
    size = 4 * 1024 * 1024
    want = bytes(i % 251 for i in range(size))
    r = rig.ssh(f"count {size}", extra=("-o", "RekeyLimit=1M"), slow=2)
    rig.expect("4 MiB out, rekeyed, read slowly", r, 0, out=want,
               slog_absent=[r"rcvd too much data"])
    # The first exchange and at least one rekey finished mid-stream. Not
    # more: read slowly, the client's last rekey can still be under way
    # when the session ends, and it gives that one up.
    rekeys = len(re.findall(r"SSH2_MSG_NEWKEYS received", r[3]))
    rig.check("the client rekeyed mid-stream", rekeys >= 2,
              f"{rekeys} NEWKEYS received, wanted 2 or more (the first and a rekey)")
    rig.expect("1 MiB in", rig.ssh("bytes", stdin=bytes(1024 * 1024)), 0, out=b"1048576\n")
    # SSH step 6: the engine's keepalive, answered by OpenSSH (D8), and the
    # refusal a third connection gets (S2), as OpenSSH reads it.
    rig.expect("a keepalive, answered by the client", rig.ssh("keepalive"), 0,
               out=b"keepalive answered\n", hlog=[r"keepalive sent: true", r"keepalive answered"])
    rig.expect("a refused connection: OpenSSH reports too many connections",
               rig.ssh("echo no", port=rig.refuse_port), 255, out=b"",
               slog=[r"Received disconnect from 127\.0\.0\.1 port \d+:12: too many connections"])
    # SSH step 7e: a shell with a terminal, the Mac's ssh -tt under a pty of
    # the rig's, as a person runs it: the prompt, a line echoed and run, a
    # resize seen, and exit.
    shell_with_terminal(rig)
    rl = rig.relay("none")
    rig.expect("echo through the relay", rig.ssh("echo relayed", port=rl.port), 0, out=b"relayed\n")

    # Controls.
    rig.expect("control: another host key", rig.ssh("echo no", hostkey=rig.otherkey), 255,
               out=b"", err="Host key verification failed")
    rig.expect("control: a key not authorised", rig.ssh("echo no", key="stranger"), 255,
               out=b"", err="Permission denied (publickey)",
               hlog=[r"refused: no more authentication attempts|the client closed"])
    rl = rig.relay("flip")
    r = rig.ssh("echo no", port=rl.port)
    rig.check("control: the relay flipped a byte", rl.done_fault, "the relay never reached its fault")
    rig.expect("control: a flipped byte is a MAC failure", r, 255, out=b"",
               hlog=[r"refused: .*MAC"])
    for where in ("after", "before"):
        rl = rig.relay(f"ignore-{where}")
        r = rig.ssh("echo no", port=rl.port)
        rig.check(f"control: the relay put an IGNORE {where} KEXINIT", rl.done_fault,
                  "the relay never reached its fault")
        rig.expect(f"control: strict KEX refuses an IGNORE {where} KEXINIT", r, 255, out=b"",
                   hlog=[r"refused: strict KEX"])


if __name__ == "__main__":
    main()
