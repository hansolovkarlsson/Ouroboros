#!/usr/bin/env python3
"""A supervised server is restarted by the supervisor, and serves again after.

The kernel keeps every supervised server's image from the boot so it can
restart one that faults or wedges without a filesystem to load it from
(`kernel/src/supervisor.rs`). That is the reason the drivers are servers at
all. Until 2026-11-16 nothing exercised it for fsd, whose image had outgrown
the slot it was kept in, so on every boot of the Pi it ran unsupervised, said
by one warning (and once before, at 137 KB against 128 KB, the
review-and-split postmortem). `scripts/check-supervised-images.py` holds the
built images to the supervisor's arena at every `make esp`; this rig is the
other half, the restart itself, end to end, one server a run:

    python3 scripts/test-server-restart.py fsd|cond|accountd|sshd

(`make test-fsd-restart`, `test-cond-restart`, `test-accountd-restart`,
`test-sshd-restart`, which build the server's rig and name it in RIG_BIN.) netd's restart is
`test-server-children`, which checks the children it ends as well.

No request makes a shipped server fault or spin, so the boot runs the
server's `restart-rig` build, staged on a copy of esp.img, each with a
trigger only it receives:

- fsd: any request whose path ends in `restart-rig-fault` or
  `restart-rig-spin` (`cat /restart-rig-fault`);
- cond: a write that is the word and a line end. Typing it would reach cond
  a key at a time through the shell's echo, so three files are staged on the
  image's root and `cat`ed: RIGFAULT.TXT, RIGSPIN.TXT, and RIGECHO.TXT, whose
  `restart-rig-echo` cond answers with a line of its own (the serving check
  below);
- accountd: a request naming the account (`passwd restart-rig-fault` as
  root, after its two prompts);
- sshd: a login naming the user (`ssh -l restart-rig-fault`, from the Mac,
  left running in the background: its connection dies with sshd). On a
  copy of espext2.img, since sshd uses a host key only where the
  filesystem has modes, with a host port forwarded to the guest's 22.
  Four cores (`-smp 4`), so spawned programs run beside sshd. Before the
  rounds, five more checks: sshd booted with no host key says so and does
  not listen (it holds no netd slot until there is one); `sshkeygen` makes
  one and prints sshd's answer, `sshkeygen: sshd: listening on 22`; the
  user's authorized_keys is written as test-ssh's is; and three `send -s 60 6`
  flood sshd's mailbox for 60 s from the other cores without sshd being
  restarted, which it was, as a loop wedge, before its drains were capped
  (the review of #540); and an `ssh ls /` run during them ends with status
  0 and its listing within 40 s, while they still run (the second review:
  the status waited for an empty mailbox, which came only when they
  stopped; the listing was lost to the full mailbox until every sender had
  a place in it, roadmap-mailbox.md).

One boot, two rounds, a fault and then a spin. In each:

- the kernel must say it restarted the server's slot, and why (`EL0 FAULT
  task=N`, `slot N wedged`);
- a fresh server must say it is ready;
- the server must answer a request only it can answer: fsd a listing of
  `/EFI/ORBS` naming FSD.BIN, cond a line of its own for a third staged
  file (`restart-rig-echo`: any other text is printed by the kernel when
  cond is gone), accountd `passwd`'s `no such user` for an account that does
  not exist, sshd the Mac's `ssh -l user id` answered as uid 1000.

And over the boot: no line saying an image was too large to keep, the
restarts numbered 1 and 2, and the guest alive at the end. For sshd, before
that last check, a login as `restart-rig-park` makes it give up
mid-connection: the client is let go within 15 s, and `dialprobe accept 22`
clones a second slot beside its listener, so sshd gave back its two.

The control, run by hand on 2026-11-16 against fsd (#473 records it): the old
192 KB per-image limit put back in `supervisor::register`, a mutation the
build's check does not see. Eight of the then thirteen checks failed: the
image-too-large line, no restart in either round, no fresh fsd, and no
listing after (the shell could not find `ls`, the filesystem being gone). A
thirteenth check, that the kernel never said it had no kept image, passed in
the control too (an unregistered server never reaches that line), so it
could not fail and was removed. cond's and accountd's controls, the same day,
refused their slot in `register`: 7 of the then 12 checks failed for each. cond's
first control failed only 5: its check then, that an `echo` printed, passed
with cond dead, which is why cond now answers a word of its own.

Exit status: the number of failed checks.
"""
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


drive_qemu = load("drive_qemu", "drive-qemu.py")

IMAGE = os.path.join(ROOT, "build", "esp.img")
EXT2_IMAGE = os.path.join(ROOT, "build", "espext2.img")
TOO_LARGE = "image too large to keep for crash recovery"
PROMPT = r"\r\n# "


def cat(path):
    def go(g):
        g.type_line(f"cat {path}")
    return go


def passwd(name):
    """`passwd NAME` as root: two prompts, then the request to accountd. A
    prompt that does not come is its own failed check, so a trigger that
    never reached accountd is not reported as a restart that did not
    happen; nothing more is typed into a shell that is not asking."""
    def go(g):
        g.type_line(f"passwd {name}")
        for prompt in ("New password", "Retype"):
            if not check(g.wait_for(prompt, timeout=20), f"`passwd {name}` prompts {prompt!r}"):
                return False
            g.type_line("rigpass")
        return True
    return go


def lists_fsd(g):
    mark = len(g.transcript())
    g.type_line("ls /EFI/ORBS")
    g.wait_for(PROMPT, timeout=30)
    out = g.transcript()[mark:]
    return "FSD.BIN" in out, f"`ls /EFI/ORBS` names FSD.BIN: {out.strip()[-80:]!r}"


def answers(g):
    # Any text comes out whether cond is alive or not: `ulib::con_write`
    # prints a failed call's bytes through the kernel's PUTC (an `echo` did,
    # in the control, with cond gone). So the rig's cond answers a file
    # holding `restart-rig-echo` with a line only it writes.
    mark = len(g.transcript())
    g.type_line("cat /RIGECHO.TXT")
    g.wait_for(PROMPT, timeout=30)
    out = g.transcript()[mark:]
    return "cond: restart-rig-echo seen" in out, f"cond answers restart-rig-echo: {out.strip()[-80:]!r}"


def no_such_user(g):
    mark = len(g.transcript())
    if not passwd("nosuchaccount")(g):
        return False, "`passwd nosuchaccount` did not prompt"
    g.wait_for(PROMPT, timeout=30)
    out = g.transcript()[mark:]
    return "passwd: no such user" in out, f"`passwd nosuchaccount` says no such user: {out.strip()[-80:]!r}"


class Ssh:
    """sshd's half: the Mac's ssh through a forwarded port, the host key
    made after boot, and the triggers' clients, which never end on their own
    (their connection dies with sshd), so they run in the background and are
    killed after."""

    def __init__(self):
        self.test_ssh = load("test_ssh", "test-ssh.py")
        self.port = self.test_ssh.free_port()
        self.tmp = tempfile.mkdtemp(prefix="test-sshd-restart.")
        self.client = None
        self.background = []

    def qemu(self):
        return ["-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{self.port}-:22",
                "-device", "virtio-net-device,netdev=net0", "-smp", "4"]

    def setup(self, g):
        text = g.transcript()
        check("no host key" in text and "sshd: listening on 22" not in text,
              "sshd booted with no host key says so, and does not listen")
        g.type_line("sshkeygen")
        g.wait_for(r"sshkeygen: ssh-ed25519 [A-Za-z0-9+/=]+", timeout=60)
        g.wait_for(PROMPT, timeout=60)
        text = g.transcript()
        found = re.findall(r"sshkeygen: (ssh-ed25519 [A-Za-z0-9+/=]+)", text)
        # sshkeygen prints sshd's answer after its own name: sshd's console
        # line alone passed the first form of this check (the review of #540).
        check(bool(found) and "sshkeygen: sshd: listening on 22" in text,
              "sshkeygen makes a host key, and sshd answers that it is listening")
        self.client = self.test_ssh.Client(self.tmp, self.port, found[-1] if found else "ssh-ed25519 AAAA")
        ok = g.run([
            ("", "mkdir /Users/user/.ssh"),
            ("# ", f"write /Users/user/.ssh/authorized_keys {self.client.pub('id')} test"),
            ("# ", "chown user /Users/user/.ssh/authorized_keys"),
            ("# ", "chown user /Users/user/.ssh"),
            ("# ", "chmod 600 /Users/user/.ssh/authorized_keys"),
            ("# ", "chmod 700 /Users/user/.ssh"),
            ("# ", ""),
        ])
        check(ok, "the user's authorized_keys written")
        # Three local tasks flood sshd's mailbox, one on each other core,
        # started with `exec` so they run at once. One sender on one core
        # left the mailbox empty often enough that sshd's uncapped drains
        # ended and it was never restarted: that check could not fail.
        # A command run during the flood ends with a status: it once
        # waited for an empty mailbox, which a flood never shows (the second
        # review of #540). And with its output: the command's sends shared
        # sshd's four-place mailbox with the flood and were refused until
        # its pipe_out gave up, until the mailbox kept a place for every
        # sender (roadmap-mailbox.md; the check failed on the old kernel).
        mark = len(g.transcript())
        for _ in range(3):
            g.type_line("exec /bin/send -s 60 6 flood")
            g.wait_for(PROMPT, timeout=30)
        time.sleep(1)
        t = time.time()
        rc, out, err, _ = self.client.ssh("ls /")
        during = (rc, b"bin" in out, time.time() - t)
        g.wait_for(r"(?:send: \d+ sent, \d+ refused full[^\n]*\n(?:.|\n)*){3}", timeout=90)
        time.sleep(2)
        text = g.transcript()[mark:]
        sent = re.findall(r"send: [^\r\n]*", text)
        restarted_now = re.findall(restarted(6), text)
        ok, what = self.serves(g)
        check(len(sent) == 3 and not restarted_now and ok,
              f"three local floods of sshd's mailbox for 60 s restart nothing, and sshd serves after: "
              f"{sent} restarts {restarted_now}; {what}")
        # Within 40 s, while the 60 s floods still run: a status that waits
        # for an empty mailbox comes only when they stop (18.3 s against
        # 20 s floods, the control of 2026-12-18; 15.5 s with the fix).
        check(during[0] == 0 and during[1] and during[2] < 40,
              f"`ssh -l user ls /` during the floods ends with status 0 and its listing within 40 s, while they run: "
              f"exit {during[0]}, listing {during[1]}, {during[2]:.1f} s {err.strip()[-80:]!r}")

    def give_up(self, g):
        """Last, since sshd stays parked: the restart rig's
        `restart-rig-park` login gives up mid-connection. The client is let
        go, and a program can clone two /net/tcp slots, so sshd gave back its
        listener's and its connection's (the second review of #540: a park held both, and the
        client hung)."""
        _, argv = self.client.argv("id", user="restart-rig-park", log_name="restart-rig-park.log")
        t = time.time()
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            p.wait(timeout=15)
            let_go = time.time() - t
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
            let_go = None
        said = g.wait_for(r"sshd: restart rig: giving up mid-connection", timeout=10)
        check(said and let_go is not None,
              f"sshd giving up mid-connection says so, and the client is let go within 15 s: "
              f"{'still connected' if let_go is None else f'{let_go:.1f} s'}")
        mark = len(g.transcript())
        g.run([("", "mount -n /net"), ("# ", "dialprobe accept 22 200")])
        g.wait_for(r"dialprobe: (?:listening \d|announce refused)", timeout=30)
        g.wait_for(PROMPT, timeout=30)
        text = g.transcript()[mark:]
        # A second clone beside its listener: sshd gave its two slots back.
        # Port 22 being free was the first form of this check, and passed
        # with sshd holding both, since netd then let a second listener
        # announce a port. Since #541 it refuses one, so a refused announce
        # here would fail this check too.
        check(re.search(r"dialprobe: clone beside it \d", text) is not None,
              f"after it gives up, sshd's /net/tcp slots are free again: {re.findall(r'dialprobe: [^\r\n]*', text)[:3]}")

    def login(self, user):
        def go(g):
            _, argv = self.client.argv("id", user=user, log_name=f"{user}.log")
            self.background.append(subprocess.Popen(argv, stdin=subprocess.DEVNULL,
                                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        return go

    def serves(self, g):
        rc, out, err, _ = self.client.ssh("id")
        text = out.decode(errors="replace")
        return rc == 0 and "uid=1000(user)" in text, f"`ssh -l user id`: exit {rc}, {text.strip()[:60]!r} {err.strip()[-80:]!r}"

    def stop(self):
        for p in self.background:
            if p.poll() is None:
                p.kill()
            p.wait()
        shutil.rmtree(self.tmp, ignore_errors=True)


SERVERS = {
    "fsd": dict(
        slot=2, file="FSD.BIN", ready="fsd: filesystem server ready",
        fault=cat("/restart-rig-fault"), spin=cat("/restart-rig-spin"), serves=lists_fsd, files={},
    ),
    "cond": dict(
        slot=3, file="COND.BIN", ready="cond: console server ready",
        fault=cat("/RIGFAULT.TXT"), spin=cat("/RIGSPIN.TXT"), serves=answers,
        files={
            "RIGFAULT.TXT": b"restart-rig-fault\r\n",
            "RIGSPIN.TXT": b"restart-rig-spin\r\n",
            "RIGECHO.TXT": b"restart-rig-echo\r\n",
        },
    ),
    "accountd": dict(
        slot=5, file="ACCOUNTD.BIN", ready="accountd: account server ready",
        fault=passwd("restart-rig-fault"), spin=passwd("restart-rig-spin"), serves=no_such_user, files={},
    ),
    # Its triggers and its serving check need the forwarded port, made in
    # main: `ssh` there.
    "sshd": dict(slot=6, file="SSHD.BIN", ready="sshd: listening on 22", files={}, image=EXT2_IMAGE),
}

failed = 0
checks = 0


def restarted(slot):
    """The kernel's line for a supervised restart of `slot`, its attempt
    number captured."""
    return rf"server slot {slot} restarted \(attempt (\d+)"


def check(ok, what):
    global failed, checks
    checks += 1
    failed += 0 if ok else 1
    print(f"[{'PASS' if ok else 'FAIL'}] {what}", flush=True)
    return ok


def stage(server, s, copy, rig_bin):
    """`copy`: esp.img with the server's image the rig's build, and the
    files its trigger needs (what macOS leaves on a volume it mounts is
    removed, as the Makefile's image recipes do)."""
    if not os.path.exists(rig_bin):
        sys.exit(f"test-{server}-restart: RIG_BIN {rig_bin} does not exist - `make test-{server}-restart` builds it")
    shutil.copyfile(s.get("image", IMAGE), copy)
    mp = drive_qemu.attach(copy, readonly=False)
    try:
        shutil.copyfile(rig_bin, os.path.join(mp, "EFI", "ORBS", s["file"]))
        for name, data in s["files"].items():
            with open(os.path.join(mp, name), "wb") as f:
                f.write(data)
        subprocess.run(["find", mp, "-name", "._*", "-delete"], check=True)
        for d in (".fseventsd", ".Trashes", ".Spotlight-V100"):
            shutil.rmtree(os.path.join(mp, d), ignore_errors=True)
    finally:
        drive_qemu.detach(mp)


def round_(g, server, s, label, trigger, reason):
    """Pull `trigger`, have the server restarted, and check a fresh one
    serves."""
    before = len(g.transcript())
    trigger(g)
    ok = g.wait_for(restarted(s["slot"]), timeout=40)
    text = g.transcript()[before:]
    check(ok and reason in text, f"{label}: the kernel restarted server slot {s['slot']} ({reason!r} in its lines)")
    # The fresh server's line may have come with the restart's: read the
    # whole transcript since the round began, not only what arrives next.
    if s["ready"] not in g.transcript()[before:]:
        g.wait_for(s["ready"], timeout=30)
    check(s["ready"] in g.transcript()[before:], f"{label}: a fresh {server} says it is ready")
    g.type_line("")
    g.wait_for(PROMPT, timeout=20)
    ok, what = s["serves"](g)
    check(ok, f"{label}: {what}")


def main(server):
    s = SERVERS[server]
    ssh = None
    if server == "sshd":
        ssh = Ssh()
        s = dict(s, fault=ssh.login("restart-rig-fault"), spin=ssh.login("restart-rig-spin"), serves=ssh.serves)
    copy = os.path.join(ROOT, "build", f"{server}-restart.img")
    g = None
    try:
        # Inside the try, so a staging that fails part way still removes
        # its copy of the image.
        stage(server, s, copy, drive_qemu.required_env("RIG_BIN", f"test-{server}-restart"))
        g = drive_qemu.Guest(copy, label=f"[{server}-restart] ", extra_args=ssh.qemu() if ssh else ())
        if not check(g.run([("login:", "root"), ("assword", "root"), ("# ", "")]), "the guest boots to root's shell"):
            return failed
        text = g.transcript()
        # The words alone: on four cores another core's output can split
        # the line from its `sshd: `.
        check("the restart rig's build" in text, f"{server} is the restart rig's build")
        check(TOO_LARGE not in text, "no supervised image was too large to keep")
        if ssh:
            ssh.setup(g)
        ok, what = s["serves"](g)
        check(ok, f"before: {what}")
        round_(g, server, s, "fault", s["fault"], f"EL0 FAULT task={s['slot']}")
        round_(g, server, s, "spin", s["spin"], f"slot {s['slot']} wedged")
        text = g.transcript()
        restarts = [int(n) for n in re.findall(restarted(s["slot"]), text)]
        check(restarts == [1, 2], f"{server} was restarted twice, once a round: attempts {restarts}")
        if ssh:
            ssh.give_up(g)
        check(g.proc.poll() is None, "the guest is alive at the end")
    finally:
        if g is not None:
            transcript = g.transcript()
            g.stop()
            with open(os.path.join(ROOT, "build", f"{server}-restart.txt"), "w") as f:
                f.write(transcript)
        if ssh:
            ssh.stop()
        if os.path.exists(copy):
            os.unlink(copy)
    # passwd's two prompt checks, each time it runs: before, and twice a round.
    # sshd's five before the rounds (Ssh.setup) and two after (Ssh.give_up).
    want = 4 + 2 * 3 + 2 + (2 * 5 if server == "accountd" else 0) + (7 if server == "sshd" else 0)
    if checks != want and not failed:
        print(f"[FAIL] {checks} checks ran, want {want}", flush=True)
        return 1
    print(f"test-{server}-restart: {failed} of {checks} check(s) failed", flush=True)
    return failed


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in SERVERS:
        sys.exit(f"usage: test-server-restart.py {'|'.join(SERVERS)}")
    sys.exit(main(sys.argv[1]))
