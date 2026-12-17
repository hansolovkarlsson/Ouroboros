#!/usr/bin/env python3
"""sshd on QEMU, a command over SSH from the Mac's own ssh.

    python3 scripts/test-ssh.py   (or `make test-ssh`, which builds the image)

Step 4 of `docs/roadmap/roadmap-ssh.md`. One boot of a copy of
build/espext2.img, whose root is ext2: D5 honours an `authorized_keys`
only where the filesystem says who may write it, and FAT32 says nothing
(`sshd` refuses there). QEMU's user networking forwards a free port on
127.0.0.1 to the guest's port 22.

In the guest, as root: `mount -n /net`, `sshkeygen` (its public line is
read off the console for known_hosts), the user `user`'s
`~/.ssh/authorized_keys` made with a fresh test key, owned by `user`,
mode 600 under a directory of mode 700, then `exec /bin/sshd`.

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
  held message passed with `cat /bin/sshd` rekeyed every 16 KiB, and
  through a relay that stalled the connection for 2 s;
- a second `id` after all that: sshd serves one connection after another.

The controls, each refused:
- a client key not in authorized_keys: `Permission denied (publickey)`;
- `root`, who has no authorized_keys: refused the same way;
- a known_hosts with another host key: ssh refuses the host;
- authorized_keys made writable by others (`chmod 666`): refused, and
  sshd says why on the console (D5, OpenSSH's StrictModes).

No fault lines. The transcript is build/test-ssh.txt. A few minutes. Run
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

    def ssh(self, command, user="user", key="id", hostkey=None, extra=()):
        port = self.port
        kh = os.path.join(self.tmp, "known_hosts")
        with open(kh, "w") as f:
            f.write(f"[127.0.0.1]:{port} {hostkey or self.hostkey}\n")
        log = os.path.join(self.tmp, "ssh.log")
        if os.path.exists(log):
            os.remove(log)
        argv = sshproto_rig.ssh_argv(log, kh, os.path.join(self.tmp, key), port, user, command, extra)
        t = time.time()
        try:
            r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT)
            rc, out, err = r.returncode, r.stdout, r.stderr.decode(errors="replace")
        except subprocess.TimeoutExpired as e:
            rc, out, err = "timeout", e.stdout or b"", (e.stderr or b"").decode(errors="replace")
        slog = open(log, errors="replace").read() if os.path.exists(log) else ""
        print(f"{RIG}: {command!r}: {time.time() - t:.1f} s, {len(out)} bytes", file=sys.stderr)
        return rc, out, err, slog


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
        driven = guest.run([("login:", "root"), ("assword", "root"), ("# ", "mount -n /net"),
                            ("# ", "sshkeygen")])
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
                ("# ", "exec /bin/sshd"),
            ]) and bool(guest.wait_for(r"sshd: listening on 22", timeout=60))
            checks.append(("sshd started and listening", driven))
        if hostkey and driven:
            results["id"] = client.ssh("id")
            results["ls"] = client.ssh("ls /")
            results["uptime"] = client.ssh("uptime")
            results["missing"] = client.ssh("frobnicate now")
            results["big"] = client.ssh("cat /bin/useradd")
            results["flood"] = client.ssh(f"outprobe {FLOOD}", extra=("-o", "RekeyLimit=64K"))
            results["id again"] = client.ssh("id")
            results["stranger"] = client.ssh("id", key="stranger")
            results["root"] = client.ssh("id", user="root")
            results["otherhost"] = client.ssh("id", hostkey=client.pub("otherhost"))
            guest.type_line("chmod 666 /Users/user/.ssh/authorized_keys")
            time.sleep(3)
            results["strict"] = client.ssh("id")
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
    checks.append(("sshd said why it refused the writable file",
                   re.search(r"sshd: .*authorized_keys.*(writ|others)", out) is not None))
    checks.append(("no fault lines", faults == 0 and "EXCEPTION" not in out))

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
