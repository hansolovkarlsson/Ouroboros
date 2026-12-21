#!/usr/bin/env python3
"""A shell over SSH, through a terminal in the kernel (SSH step 7,
docs/roadmap/roadmap-terminals.md, step 7b: the rig first).

One boot of a copy of the ext2 image (build/espext2.img), sshd's port 22
forwarded to a free port on 127.0.0.1, the host key made and the user's
authorized_keys written as test-ssh does. Each session is the Mac's own
`ssh -tt` run under a pty of the rig's (pty.fork), so the rig types and
reads as a person at a terminal would, and resizes the window as one does.
Checks:

1. The session reaches the user's `$ ` prompt.
2. `echo hi` prints `hi`: a typed line runs.
3. `more /include/stdio.h` stops at `--More--`, and a space shows more.
4. `readkey spin 3000` (a minute) and then Ctrl-C give the prompt back
   within 10 s, and the console says `Ctrl+C - foreground task N
   terminated`.
4b. The same after 100 typed bytes ahead of the Ctrl-C: `readkey spin`
   reads none, so the terminal's 64-byte queue fills and sshd holds the
   rest, the Ctrl-C among them, which the kernel must still judge.
5. After the pty is resized to 33 rows by 101 columns, `cwinsz` prints
   `fd 0 rows=33 cols=101`: a window-change is what CON_INFO answers.
6. `mkdir /bin` prints its error over SSH: `mkdir` writes by `con_write`
   alone (roadmap-terminals.md, R3).
7. `ctermios nl 0` prints `nl-a` to `nl-e`, each ending in one CR LF and
   none doubled: two of them are written by PUTC (R4, T1), and a bare LF
   becomes CR LF (T4).
8. `fg 0` in a session is refused as protected, and the session's next
   line still runs: `FG` stays inside a terminal (T7). Without the rule it
   answers nothing, the console's keyboard being task 0's already.
9. Two sessions at once: a line typed in each prints only in that one.
10. None of a session's output reaches the board's console.
11. `logout` in a session ends it: the client exits (T6).
    A job it left behind, exited and never collected (`exec /bin/echo`),
    is collected at the hangup, not left holding a task slot.
12. A client killed outright, with `exec /bin/readkey spin 6000` left in
    the background on its terminal: the kernel hangs the terminal up and
    says so for that task (`terminal N hung up: task M killed`, T3). sshd's
    own kill of the shell prints `task N killed` too, so that line alone
    would not show the hangup.
13. No fault lines in QEMU's trace.

Before step 7 sshd refuses the `pty-req` and the `shell` request, so the
first check fails and the rest are not reached. The transcript is
build/test-ssh-shell.txt. Run it whenever the kernel's terminals, the
keyboard path, KBD_MODE, CON_INFO, PUTC, ulib's or libc's console write,
the shell's login, sshd's sessions or sshproto's channel requests change.
"""
import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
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
RIG = "test-ssh-shell"
SOURCE = os.path.join(ROOT, "build", "espext2.img")
IMAGE = os.path.join(ROOT, "build", "test-ssh-shell.img")
TRANSCRIPT = os.path.join(ROOT, "build", "test-ssh-shell.txt")
PROMPT = "$ "

checks = []


def check(ok, what):
    checks.append((bool(ok), what))
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)
    return ok


class Session:
    """The Mac's `ssh -tt` on a pty of the rig's. Everything sshd sends
    arrives on the pty's master as sent: ssh puts its own terminal in raw
    mode, so the host adds and takes nothing."""

    def __init__(self, client, name, rows=24, cols=80):
        log, argv = client.argv("", log_name=f"{name}.log", extra=("-tt",))
        # ssh_argv puts the command last; a shell session has none.
        argv = argv[:-1]
        self.name, self.log, self.out = name, log, b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execvp(argv[0], argv)
        self.resize(rows, cols)

    def resize(self, rows, cols):
        # TIOCSWINSZ on the master signals SIGWINCH to ssh, the pty's
        # foreground process, which sends a window-change.
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def pump(self, seconds):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                return
            r, _, _ = select.select([self.fd], [], [], left)
            if not r:
                return
            try:
                data = os.read(self.fd, 4096)
            except OSError:
                return
            if not data:
                return
            self.out += data

    def wait_for(self, pattern, timeout=20, since=0):
        """Wait for `pattern` (bytes regex) in the output after `since`."""
        end = time.time() + timeout
        while True:
            m = re.search(pattern, self.out[since:])
            if m:
                return m
            left = end - time.time()
            if left <= 0 or self.exited():
                self.pump(0.2)
                return re.search(pattern, self.out[since:])
            self.pump(min(left, 0.5))

    def mark(self):
        return len(self.out)

    def send(self, data):
        os.write(self.fd, data)

    def line(self, text):
        # A terminal's Enter is a CR; the shell's line editor takes CR or LF.
        self.send(text.encode() + b"\r")

    def exited(self):
        if self.pid is None:
            return True
        pid, _ = os.waitpid(self.pid, os.WNOHANG)
        if pid:
            self.pid = None
            return True
        return False

    def wait_exit(self, timeout):
        end = time.time() + timeout
        while time.time() < end:
            self.pump(0.2)
            if self.exited():
                return True
        return False

    def kill(self):
        if self.pid is not None:
            try:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
            except OSError:
                pass
            self.pid = None

    def close(self):
        self.kill()
        try:
            os.close(self.fd)
        except OSError:
            pass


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
    sessions = []
    try:
        guest.run([("login:", "root"), ("assword", "root"), ("# ", ""), ("", "sshkeygen")])
        guest.wait_for(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", timeout=60)
        found = re.findall(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", guest.transcript())
        hostkey = found[-1] if found else None
        if not check(hostkey, "sshkeygen made a host key"):
            return 1
        client = test_ssh.Client(tmp, port, hostkey)
        guest.run([
            ("# ", "mkdir /Users/user/.ssh"),
            ("# ", f"write /Users/user/.ssh/authorized_keys {client.pub('id')} test"),
            ("# ", "chown user /Users/user/.ssh/authorized_keys"),
            ("# ", "chown user /Users/user/.ssh"),
            ("# ", "chmod 600 /Users/user/.ssh/authorized_keys"),
            ("# ", "chmod 700 /Users/user/.ssh"),
            ("# ", ""),
        ])
        guest.wait_for("listening on 22", timeout=30)
        console_mark = len(guest.transcript())

        # 1: a prompt.
        a = Session(client, "a")
        sessions.append(a)
        if not check(a.wait_for(re.escape(PROMPT.encode()), timeout=30),
                     f"`ssh -tt` reaches the user's prompt: {a.out[-120:]!r}"):
            log = open(a.log, errors="replace").read() if os.path.exists(a.log) else ""
            refused = re.findall(r"(?:PTY allocation request failed|shell request failed|channel \d+: open failed)[^\n]*", log)
            print(f"{RIG}: the client's log says: {refused[:3] or log[-400:]!r}", flush=True)
            return 1

        # 2: a line runs.
        m = a.mark()
        a.line("echo hi")
        check(a.wait_for(rb"\r\nhi\r\n" + re.escape(PROMPT.encode()), since=m),
              "`echo hi` prints `hi` and the prompt again")

        # 3: more pages.
        m = a.mark()
        a.line("more /include/stdio.h")
        paused = a.wait_for(rb"--More--", since=m)
        first = len(a.out)
        a.send(b" ")
        a.pump(2)
        check(paused and len(a.out) > first + 80,
              f"`more` stops at --More-- and a space shows more ({len(a.out) - first} bytes after it)")
        a.send(b"q")
        a.wait_for(re.escape(PROMPT.encode()), since=first)

        # 4: Ctrl-C ends a foreground command.
        m = a.mark()
        gm = len(guest.transcript())
        a.line("readkey spin 3000")
        spinning = a.wait_for(rb"readkey: spinning", since=m)
        t = time.time()
        a.send(b"\x03")
        back = a.wait_for(re.escape(PROMPT.encode()), since=a.mark(), timeout=10)
        killed = re.search(r"Ctrl\+C - foreground task \d+ terminated", guest.transcript()[gm:])
        check(spinning and back and killed,
              f"Ctrl-C ends `readkey spin`: the prompt back in {time.time() - t:.1f} s, "
              f"{'a kill line' if killed else 'no kill line'} on the console")

        # 4b: Ctrl-C past a full key queue. `readkey spin` reads no keys, so
        # 100 typed bytes fill the terminal's 64-byte queue and sshd holds
        # the rest, the Ctrl-C among them; the kernel must still judge it.
        m = a.mark()
        gm = len(guest.transcript())
        a.line("readkey spin 6000")
        spinning = a.wait_for(rb"readkey: spinning", since=m)
        a.send(b"x" * 100 + b"\x03")
        back = a.wait_for(re.escape(PROMPT.encode()), since=a.mark(), timeout=15)
        killed = re.search(r"Ctrl\+C - foreground task \d+ terminated", guest.transcript()[gm:])
        check(spinning and back and killed,
              f"Ctrl-C after 100 bytes of type-ahead still ends `readkey spin` "
              f"({'prompt back' if back else 'no prompt'}, {'a kill line' if killed else 'no kill line'})")

        # 5: a window-change is what CON_INFO answers.
        a.resize(33, 101)
        time.sleep(1)
        m = a.mark()
        a.line("cwinsz")
        size = a.wait_for(rb"cwinsz: fd 0 rows=(\d+) cols=(\d+)", since=m)
        check(size and size.group(1) == b"33" and size.group(2) == b"101",
              f"after a resize to 33x101, cwinsz says {size.group(0).decode() if size else 'nothing'}")
        a.wait_for(re.escape(PROMPT.encode()), since=m)

        # 6: a program that writes by con_write alone.
        m = a.mark()
        a.line("mkdir /bin")
        err = a.wait_for(rb"mkdir[^\r\n]*\r\n" + re.escape(PROMPT.encode()), since=m)
        check(err, f"`mkdir /bin`'s error comes over SSH: {a.out[m:][-100:]!r}")

        # 7: PUTC and ONLCR, in order.
        m = a.mark()
        a.line("ctermios nl 0")
        a.wait_for(rb"nl done", since=m)
        got = a.out[m:]
        ends = all(f"nl-{x}\r\n".encode() in got for x in "abcde")
        check(ends and b"\r\r" not in got,
              f"`ctermios nl`: nl-a to nl-e each end in one CR LF, none doubled ({got[:160]!r})")
        a.wait_for(re.escape(PROMPT.encode()), since=m)

        # 8: FG stays inside a terminal.
        m = a.mark()
        a.line("fg 0")
        refused = a.wait_for(rb"fg: that task is protected[^\r\n]*\r\n" + re.escape(PROMPT.encode()), since=m)
        m2 = a.mark()
        a.line("echo still-here")
        still = a.wait_for(rb"\r\nstill-here\r\n", since=m2)
        check(refused and still, f"`fg 0` is refused as protected and the next line runs ({a.out[m:][-120:]!r})")

        # 9: two sessions apart.
        b = Session(client, "b")
        sessions.append(b)
        b_up = b.wait_for(re.escape(PROMPT.encode()), timeout=30)
        ma, mb = a.mark(), b.mark()
        a.line("echo only-in-a")
        b.line("echo only-in-b")
        a.wait_for(rb"only-in-a\r\n", since=ma)
        b.wait_for(rb"only-in-b\r\n", since=mb)
        a.pump(1)
        b.pump(1)
        ga, gb = a.out[ma:], b.out[mb:]
        check(b_up and b"only-in-a\r\n" in ga and b"only-in-b" not in ga
              and b"only-in-b\r\n" in gb and b"only-in-a" not in gb,
              "two sessions at once: each line prints only in its own")

        # 10: the console shows none of it.
        console = guest.transcript()[console_mark:]
        leaked = [w for w in ("only-in-a", "only-in-b", "nl-a", "--More--", "cwinsz: fd") if w in console]
        check(not leaked, f"none of a session's output reached the console ({leaked or 'none'})")

        # 11: logout ends a session, and collects its exited background
        # job: no task is left holding a slot (the review of step 7f).
        m = b.mark()
        b.line("exec /bin/echo left-behind")
        b.wait_for(rb"left-behind", since=m)
        time.sleep(1)
        gm = len(guest.transcript())
        b.line("logout")
        check(b.wait_exit(15), "`logout` ends the session: the client exits")
        collected = r"terminal \d+ hung up: task \d+ had exited, collected"
        guest.wait_for(collected, timeout=15)
        got = re.search(collected, guest.transcript()[gm:])
        check(got, f"the session's exited background job is collected at logout "
                   f"({got.group(0) if got else 'no line'})")

        # 12: a client killed outright: its terminal hung up.
        m = a.mark()
        a.line("exec /bin/readkey spin 6000")
        a.wait_for(rb"readkey: spinning", since=m)
        gm = len(guest.transcript())
        a.kill()
        hung = r"terminal \d+ hung up: task \d+ killed"
        guest.wait_for(hung, timeout=30)
        gone = re.search(hung, guest.transcript()[gm:])
        check(gone, f"a client killed outright: its terminal hung up, its background task killed "
                    f"({gone.group(0) if gone else 'no hangup line'})")

        faults = guest.aborts()
        check(faults == 0, f"no fault lines ({faults})")
    finally:
        for s in sessions:
            s.close()
        out = guest.transcript()
        guest.stop()
        with open(TRANSCRIPT, "w") as fh:
            fh.write(out)
    failed = sum(1 for ok, _ in checks if not ok)
    print(f"{RIG}: {failed} of {len(checks)} check(s) failed", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
