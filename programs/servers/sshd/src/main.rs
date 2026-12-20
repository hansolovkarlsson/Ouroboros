//! `sshd`: the SSH server (step 4 of `docs/roadmap/roadmap-ssh.md`, D6(a)).
//!
//! `sshproto`'s engine over a `/net/tcp` listener on port 22, one connection
//! at a time. A connection logs in by key and runs one command as that user,
//! its output and exit status sent back; then the next connection is taken.
//!
//! **A supervised server** in slot 6 (`SSHD_TASK`, step 5, D2): loaded from
//! `SSHD.BIN` at boot, and restarted from that image by the supervisor after
//! a fault or a wedge. So it never exits (the kernel refuses `EXIT` to a
//! protected slot), and it binds `/net` in its own namespace, with no shell
//! to do it.
//!
//! **What it waits for, and what it parks without**, each said once on the
//! console:
//! - root's identity (it spawns commands as other users), and `RANDOM`
//!   (every key exchange needs fresh secrets): neither comes later in a
//!   boot, so without them it parks, answering the supervisor and anyone
//!   who asks;
//! - the host key, `/etc/ssh/host_ed25519` (`sshkeygen`), owned by root with
//!   no group or other access, on a filesystem that records both. Without
//!   one it takes no `/net/tcp` slot (netd has three) and waits for
//!   `SSHOP_HOSTKEY`, which `sshkeygen` sends once it has written a key: no
//!   image has one until then, and FAT32 cannot hold one, so on every other
//!   rig `sshd` holds nothing at netd and reads nothing more from the disk;
//! - a listener on port 22, tried again each second: netd may still be
//!   starting, or restarting, or still holding the port for an `sshd` that
//!   died.
//!
//! **Its mailbox.** Every message it takes is answered: the supervisor's
//! ping, and any call, which would otherwise wait for good. A command's
//! output is the one thing it takes and does not answer.
//!
//! **An ack once a tick** ([`beat`]), unprompted, as netd sends from its
//! busy loops. `sshd` never comes back to a blocking receive while it
//! listens or serves, so nothing else tells the supervisor it is making
//! progress, and it was taken for a loop wedge at its listener (seen
//! runnable 128 ticks running) and restarted, in a `test-ssh` and a
//! `test-sshd-restart` of 2026-12-18 without the ack. How a nap is seen
//! runnable: the kernel's `on_tick` wakes sleepers before the supervisor
//! samples (`tasks.rs`), so any tick that comes at or after a nap's
//! deadline finds `sshd` runnable. A nap is one tick long, so a tick taken
//! late (the interrupt waiting while the console is busy) does it, and the
//! runs that failed were typed at as they failed, on one core. That the
//! ticks came late is not shown; three runs without the ack passed. Do not
//! take the ack out for "a nap is asleep at the next tick" (the review of
//! #540).
//!
//! **Who may log in (D5).** A user whose `<home>/.ssh/authorized_keys`, in
//! OpenSSH's format, holds the key. The file, `.ssh` and the home directory
//! must each be owned by the user or by root and be writable by no one else
//! (OpenSSH's `StrictModes`), on a filesystem that records owners and modes:
//! on FAT32 or exFAT anyone may write any file, so none is honoured there. A
//! refusal for a file's modes is said on the console; a missing file is not.
//!
//! **The command** is split on spaces and tabs, its first word looked up in
//! `/bin` unless it holds a `/`, and spawned as the user (uid, gid and the
//! groups `/etc/group` gives), with the home directory as its working
//! directory and this task as its stdout target: what it sends with
//! `write_out` comes here as messages and goes to the client. Output a
//! program writes with `con_write` goes to this machine's console (D6(a)'s
//! limit, closed by D6(b)). A command that cannot be found exits 127, one
//! that cannot be read 126, each with a line on the client's stderr.
//!
//! **Flow control.** The command's messages go into a buffer of
//! `OUT_RING` bytes whenever there is room, and the engine is fed from it
//! as the client's window and the engine's own buffer allow; the engine's
//! output goes to the connection as fast as netd takes it. When the buffer
//! is full one message is held, and the command waits in `pipe_out`. That
//! wait cannot be left to `pipe_out`, which gives up on a message after
//! 150 ticks with the mailbox full and goes on: the client would get its
//! output with a hole in it and status 0 (the review of #539, seen with a
//! 45 s stall). So a message held for `STALL_TICKS` (100) since the last
//! one was taken ends the command, with status 255 and a line on the
//! client's stderr. Any message still waiting started after that last
//! take, on the same clock, so none has been given up on yet: the client
//! gets a whole prefix of the output and is told the rest is missing.
//!
//! **Timeouts.** A connection with no command 60 s after it opened is
//! closed, logged in or not (the engine leaves both to its caller): until
//! the command there is nothing to send, so a client gone would never be
//! noticed (the review of #539). A client that vanishes is
//! noticed when there is something to send it: netd gives up on a segment
//! after its retries (about 2 s) and the connection reads `Reset`. netd's
//! idle reap never closes it, since every read of `data` here counts as
//! activity. So a command that runs on and sends nothing holds the one
//! session until it ends, however long; keepalive is step 6 (D8).

#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU64, Ordering};

use sshproto::{hostkey, Event, Host, Server};
use syscall_abi as abi;
use ulib::{con_write, syscall, syscall4};

const PORT: &[u8] = b"22";
/// From the connection to its command: login and the `exec` request.
const COMMAND_GRACE_US: u64 = 60_000_000;
/// The command's output buffered here while the client is slower.
const OUT_RING: usize = 512 * 1024;
/// How long a message may be held, in ticks, before the command is ended:
/// under `pipe_out`'s 150, on the same clock.
const STALL_TICKS: u64 = 100;
/// The most messages taken from the mailbox in one pass of a loop. A local
/// task may send `sshd` messages (`SSHOP_HOSTKEY` is anyone's to ask), and
/// a drain until the mailbox is empty never ends while one sends as fast as
/// `sshd` takes: `MSG_TRY_RECV` is not progress to the supervisor, which
/// took that for a loop wedge (the review of #540). So each loop takes this
/// many, then beats and goes on with its other work.
const MAIL_PASS: usize = 16;
/// After the exit status, how long the client has to close the channel
/// before the connection is closed under it.
const LINGER_US: u64 = 10_000_000;
/// The most a `/net/tcp` data read or write carries.
const IO: usize = 512;
/// `/etc/passwd`, `/etc/group` and an `authorized_keys`, each read whole.
const FILE_MAX: usize = 16 * 1024;
/// A program file is read this much a request, as the shell's spawn does.
const SPAWN_READ: usize = 8 * 1024;
/// The longest command line taken.
const CMD_MAX: usize = 256;
/// The status sent for a command that ended without one of its own (it was
/// killed, or faulted).
const KILLED: u32 = 255;
/// A command's status of its own, as `TASK_EXIT_CODE` answers it.
const STATUS_MAX: u64 = 255;
/// Supplementary groups passed to a command.
const GROUPS_MAX: usize = 16;

/// The engine, about 85 KB: too large for the stack (56 KB), so a static.
/// `sshd` is one task on one thread, and `_start` takes the only reference.
struct Engine(UnsafeCell<Server>);
// SAFETY: one task, one thread; the one `&mut` is taken once, in `_start`.
unsafe impl Sync for Engine {}
static ENGINE: Engine = Engine(UnsafeCell::new(Server::new()));

/// A path built from pieces, never longer than `PATH_MAX`.
struct Path {
    b: [u8; 160],
    n: usize,
}

impl Path {
    fn new() -> Self {
        Path { b: [0; 160], n: 0 }
    }
    fn push(&mut self, s: &[u8]) -> &mut Self {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s[..k]);
        self.n += k;
        self
    }
    fn full(&self) -> bool {
        self.n == self.b.len()
    }
    fn bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
    fn str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
    /// `/net/tcp/<n>/<leaf>`.
    fn conn(n: u64, leaf: &[u8]) -> Self {
        let mut p = Path::new();
        let mut d = [0u8; 20];
        p.push(b"/net/tcp/").push(decimal(n, &mut d)).push(b"/").push(leaf);
        p
    }
}

fn decimal(mut v: u64, out: &mut [u8; 20]) -> &[u8] {
    let mut i = out.len();
    loop {
        i -= 1;
        out[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    &out[i..]
}

fn parse_decimal(b: &[u8]) -> Option<u64> {
    let digits = b.split(|&c| c == b'\n').next()?;
    if digits.is_empty() || digits.len() > 6 {
        return None;
    }
    let mut v = 0u64;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + (c - b'0') as u64;
    }
    Some(v)
}

/// A client's byte as it may be shown: printable ASCII as it is, anything
/// else `?`. The console parses escape sequences, and a C1 byte is one.
fn shown(b: u8) -> u8 {
    if (0x20..0x7f).contains(&b) {
        b
    } else {
        b'?'
    }
}

/// `bytes` from a client on the console, each through [`shown`].
fn con_write_shown(bytes: &[u8]) {
    for chunk in bytes.chunks(64) {
        let mut b = [0u8; 64];
        for (d, &c) in b.iter_mut().zip(chunk) {
            *d = shown(c);
        }
        con_write(&b[..chunk.len()]);
    }
}

fn now_us() -> u64 {
    ulib::monotonic_us()
}

/// One tick asleep: the loop's wait when nothing moved.
fn nap() {
    beat();
    syscall(abi::SLEEP_UNTIL, now_us() + abi::TICK_MS * 1000);
}

/// The tick of the last [`beat`].
static LAST_BEAT: AtomicU64 = AtomicU64::new(u64::MAX);

/// "Alive" to the supervisor, at most once a tick (netd's heartbeat). A
/// `MSG_REPLY` to `KERNEL_SENDER` is taken as the ack of a ping whether or
/// not one was sent, and it starts the passive count over
/// (`supervisor::note_ack`), which is what a listening `sshd` needs (the
/// module doc). A wedged `sshd` never gets here, and the passive check
/// still catches it; a blocked one never sends it, and the ping does.
fn beat() {
    let t = ulib::get_ticks();
    if LAST_BEAT.swap(t, Ordering::Relaxed) != t {
        syscall4(abi::MSG_REPLY, abi::KERNEL_SENDER, 0, 0, 0);
    }
}

/// What `sshd` holds at netd and among the tasks, for [`give_up`]: the
/// listener's and the connection's `/net/tcp` numbers and the command's
/// identity, `NONE` when there is none.
static HELD_LISTENER: AtomicU64 = AtomicU64::new(NONE);
static HELD_CONN: AtomicU64 = AtomicU64::new(NONE);
static HELD_CHILD: AtomicU64 = AtomicU64::new(NONE);
const NONE: u64 = u64::MAX;

/// [`park`] from inside a connection: what `sshd` holds let go of first.
/// A parked `sshd` lives on, so netd never frees the slots of a dead owner
/// for it, and the command would run on (the second review of #540: an
/// exit, before `sshd` was supervised, freed them).
fn give_up(msg: &[u8]) -> ! {
    let child = HELD_CHILD.swap(NONE, Ordering::Relaxed);
    if child != NONE {
        syscall(abi::KILL_ID, child);
    }
    for held in [&HELD_CONN, &HELD_LISTENER] {
        let n = held.swap(NONE, Ordering::Relaxed);
        if n != NONE {
            let _ = ulib::fs_write_inline(Path::conn(n, b"ctl").str(), b"close");
        }
    }
    park(msg);
}

/// A line on the console: `sshd: ` and `msg`.
fn say(msg: &[u8]) {
    con_write(b"sshd: ");
    con_write(msg);
    con_write(b"\r\n");
}

/// What cannot come later in this boot: said, and then nothing but the
/// mailbox answered, for good. Not an exit, which a protected slot is
/// refused, and not a spin, which the supervisor would take for a wedge.
fn park(msg: &[u8]) -> ! {
    say(msg);
    let mut buf = [0u8; abi::MSG_MAX_LEN as usize];
    loop {
        let r = syscall4(abi::MSG_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
        if r >= abi::FS_ERR_MIN {
            nap();
            continue;
        }
        if let Some(call) = mail(&buf[..((r & 0xffff_ffff) as usize).min(buf.len())]) {
            answer(call, b"sshd: not serving this boot (see the console)\n");
        }
    }
}

/// A message taken that is not a command's output: answered, unless it is
/// root asking for the host key to be read again, whose call is handed back
/// for the caller to answer when it has.
fn mail(msg: &[u8]) -> Option<u64> {
    let call = syscall(abi::SENDER_CALL, 0);
    if call == abi::KERNEL_SENDER {
        syscall4(abi::MSG_REPLY, abi::KERNEL_SENDER, 0, 0, 0);
        return None;
    }
    if call == abi::GET_ID_ERR {
        return None; // a plain send: nothing waits on it
    }
    let op = if msg.len() >= 40 { u64::from_le_bytes(msg[..8].try_into().unwrap()) } else { 0 };
    if op != abi::SSHOP_HOSTKEY {
        answer(call, b"sshd: no such request\n");
        return None;
    }
    // The credential the kernel bound when it was sent, never the slot's.
    let id = ulib::sender_id();
    if id == abi::GET_ID_ERR || id & 0xffff_ffff != 0 {
        answer(call, b"sshd: only root may ask sshd to read the host key\n");
        return None;
    }
    Some(call)
}

/// The reply to a call [`mail`] took.
fn answer(call: u64, line: &[u8]) {
    syscall4(abi::MSG_REPLY, call, line.as_ptr() as u64, line.len() as u64, 0);
}

/// The reply to a call [`mail`] took: `sshd: `, `why` and a line end.
fn answer_why(call: u64, why: &[u8]) {
    let mut line = [0u8; 160];
    let k = why.len().min(line.len() - 7);
    line[..6].copy_from_slice(b"sshd: ");
    line[6..6 + k].copy_from_slice(&why[..k]);
    line[6 + k] = b'\n';
    answer(call, &line[..7 + k]);
}

/// The test-sshd-restart build alone (`restart-rig`, never the shipped
/// sshd): the two ways the supervisor comes to restart a server, on
/// request, by the user a login names (`ssh -l restart-rig-fault`), before
/// any key is looked at.
fn restart_rig(user: &[u8]) {
    if !cfg!(feature = "restart-rig") {
        return;
    }
    if user == b"restart-rig-fault" {
        // SAFETY: none, by design: a read of an address no task maps, which
        // the kernel answers by ending this task.
        unsafe { core::ptr::read_volatile(8 as *const u8) };
    }
    if user == b"restart-rig-spin" {
        loop {
            core::hint::spin_loop();
        }
    }
    if user == b"restart-rig-park" {
        give_up(b"restart rig: giving up mid-connection, the listener and connection closed");
    }
}

/// A whole small file into `buf`: its length, or the `FS_ERR_*` code. A file
/// that does not fit is refused, not cut short.
fn read_whole(path: &str, buf: &mut [u8]) -> Result<usize, u64> {
    let mut off = 0usize;
    loop {
        if off == buf.len() {
            return Err(abi::FS_ERR_DISK_FULL);
        }
        let r = ulib::fs_read_bulk(path, off as u64, &mut buf[off..]);
        if ulib::is_fs_error(r) {
            return Err(r);
        }
        if r == 0 {
            return Ok(off);
        }
        off += (r as usize).min(buf.len() - off);
    }
}

/// Why a file the login rests on is not honoured, or `None` when it may be:
/// owned by `uid` or root, writable by no one else, on a filesystem that
/// records both.
fn not_safe(path: &str, uid: u32) -> Option<&'static [u8]> {
    let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
    if ulib::is_fs_error(ulib::fs_stat(path, &mut info)) {
        return Some(b"cannot be read");
    }
    let Some((mode, owner, _)) = ulib::stat_mode(&info) else {
        return Some(b"is on a filesystem with no owners or modes");
    };
    if owner as u32 != uid && owner != 0 {
        return Some(b"is owned by another user");
    }
    if mode & 0o022 != 0 {
        return Some(b"is writable by group or others");
    }
    None
}

/// An account's uid, gid and home, copied out of `/etc/passwd`.
struct Who {
    uid: u32,
    gid: u32,
    home: Path,
}

fn lookup(user: &[u8], scratch: &mut [u8]) -> Option<Who> {
    let n = read_whole("/etc/passwd", scratch).ok()?;
    let acct = accounts::find_user_by_name(&scratch[..n], user)?;
    let mut home = Path::new();
    home.push(acct.home);
    if home.full() || !acct.home.starts_with(b"/") {
        return None;
    }
    Some(Who { uid: acct.uid, gid: acct.gid, home })
}

/// What the engine asks of this program.
struct SshHost<'a> {
    scratch: &'a mut [u8],
}

impl Host for SshHost<'_> {
    fn random(&mut self, out: &mut [u8]) {
        let mut off = 0;
        while off < out.len() {
            let n = ulib::random(&mut out[off..]);
            if n == 0 {
                // Checked at start; a generator that stops answering
                // later is not one to make secrets without.
                give_up(b"RANDOM stopped answering, so no more key exchanges");
            }
            off += n;
        }
    }

    fn authorized(&mut self, user: &[u8], key: &[u8; 32]) -> bool {
        restart_rig(user);
        let Some(who) = lookup(user, self.scratch) else {
            return false;
        };
        let mut dir = Path::new();
        dir.push(who.home.bytes());
        if dir.bytes() != b"/" {
            dir.push(b"/");
        }
        dir.push(b".ssh");
        let mut file = Path::new();
        file.push(dir.bytes()).push(b"/authorized_keys");
        if file.full() {
            return false;
        }
        let mut probe = [0u8; ninep_abi::STAT_INFO_LEN];
        if ulib::fs_stat(file.str(), &mut probe) == abi::FS_ERR_NOT_FOUND {
            return false; // no keys: nothing to say
        }
        for path in [&who.home, &dir, &file] {
            if let Some(why) = not_safe(path.str(), who.uid) {
                con_write(b"sshd: ");
                con_write(path.bytes());
                con_write(b" ");
                con_write(why);
                con_write(b", so its keys are not honoured\r\n");
                return false;
            }
        }
        match read_whole(file.str(), self.scratch) {
            Ok(n) => sshproto::authkeys::contains(&self.scratch[..n], key),
            Err(_) => false,
        }
    }
}

/// This task as another user for the length of a spawn, and root again
/// when it is dropped, early returns included (netd's `AsUser`). Root is
/// this task's saved identity, which is what lets it come back.
struct AsUser;

impl AsUser {
    fn enter(uid: u32, gid: u32, groups: &[u32]) -> Option<Self> {
        if ulib::set_id(uid, gid, groups) != 0 {
            return None;
        }
        Some(AsUser)
    }
}

impl Drop for AsUser {
    fn drop(&mut self) {
        if ulib::set_id(0, 0, &[]) != 0 {
            // Every later spawn would run as that user, and every later
            // login be read with that user's rights: end, do not go on.
            give_up(b"could not take root's identity back after a spawn");
        }
    }
}

/// A command spawned: its slot and its identity, which its messages carry.
#[derive(Clone, Copy)]
struct Child {
    slot: u64,
    id: u64,
}

/// Why a command did not start: its status and the client's line.
struct NoRun {
    status: u32,
    why: &'static [u8],
}

fn abandon_staging() {
    syscall4(abi::SPAWN, 0, abi::CON_TASK, 0, 0);
}

/// Spawn `cmd` as `user`. `scratch` holds the account files for the
/// length of the lookup, `read` a program file's pieces.
fn run(cmd: &[u8], user: &[u8], scratch: &mut [u8], read: &mut [u8]) -> Result<Child, NoRun> {
    let other = NoRun { status: 126, why: b"cannot be run" };
    let Some(who) = lookup(user, scratch) else {
        return Err(other);
    };
    let mut groups = [0u32; GROUPS_MAX];
    let ngroups = match read_whole("/etc/group", scratch) {
        Ok(n) => accounts::supplementary_gids(&scratch[..n], user, who.gid, &mut groups).min(GROUPS_MAX),
        Err(_) => 0,
    };

    // argv: [argc:u32][(len:u32, bytes)...], split on spaces and tabs.
    let mut blob = [0u8; abi::ARGV_MAX as usize];
    let mut w = 4usize;
    let mut argc = 0u32;
    let mut prog = Path::new();
    for tok in cmd.split(|&c| c == b' ' || c == b'\t').filter(|t| !t.is_empty()) {
        if w + 4 + tok.len() > blob.len() {
            return Err(NoRun { status: 126, why: b"has too many arguments" });
        }
        blob[w..w + 4].copy_from_slice(&(tok.len() as u32).to_le_bytes());
        blob[w + 4..w + 4 + tok.len()].copy_from_slice(tok);
        w += 4 + tok.len();
        if argc == 0 {
            if tok.starts_with(b"/") {
                prog.push(tok);
            } else if tok.contains(&b'/') {
                prog.push(who.home.bytes()).push(b"/").push(tok);
            } else {
                prog.push(b"/bin/").push(tok);
            }
        }
        argc += 1;
    }
    if argc == 0 || prog.full() {
        return Err(other);
    }
    blob[..4].copy_from_slice(&argc.to_le_bytes());

    // As the user from the first read: a user who may not read the
    // program may not run it.
    let Some(_as_user) = AsUser::enter(who.uid, who.gid, &groups[..ngroups]) else {
        return Err(other);
    };
    let mut tries = 0;
    loop {
        match stage(prog.str(), read) {
            Ok(total) => {
                if syscall4(abi::ARGS_STAGE, blob.as_ptr() as u64, w as u64, 0, 0) != 0
                    || syscall4(abi::CWD_STAGE, who.home.b.as_ptr() as u64, who.home.n as u64, 0, 0) != 0
                {
                    abandon_staging();
                    return Err(other);
                }
                let slot = syscall4(abi::SPAWN, total, ulib::self_task(), w as u64, who.home.n as u64);
                if ulib::is_fs_error(slot) {
                    return Err(other);
                }
                // The kernel's record, not TASK_IDENTITY of the slot: a
                // command that ended at once could have its slot refilled
                // before a read, and sshd would follow a stranger (S3).
                let id = ulib::spawned_identity();
                // Every spawn may reach netd, as the shell's do.
                syscall4(abi::DELEGATE, slot, abi::NET_TASK, 0, 0);
                let c = Child { slot, id };
                // Before `_as_user` is dropped, which may give up.
                HELD_CHILD.store(c.id, Ordering::Relaxed);
                return Ok(c);
            }
            Err(abi::SPAWN_ERR_STAGING_BUSY) if tries < 250 => {
                // Another task is mid-spawn; it is a few ticks at most.
                tries += 1;
                nap();
            }
            Err(abi::FS_ERR_NOT_FOUND) | Err(abi::FS_ERR_NOT_A_DIRECTORY) => {
                return Err(NoRun { status: 127, why: b"not found" })
            }
            Err(abi::FS_ERR_PERM) => return Err(NoRun { status: 126, why: b"permission denied" }),
            Err(_) => return Err(other),
        }
    }
}

/// Stage the program at `path` for a `SPAWN`: its length, or why not.
fn stage(path: &str, read: &mut [u8]) -> Result<u64, u64> {
    let mut offset = 0u64;
    loop {
        let n = ulib::fs_read_bulk(path, offset, read);
        if ulib::is_fs_error(n) {
            if offset > 0 {
                abandon_staging();
            }
            return Err(n);
        }
        if n == 0 {
            break;
        }
        for chunk in read[..(n as usize).min(read.len())].chunks(512) {
            let staged = syscall4(abi::SPAWN_STAGE, offset, chunk.as_ptr() as u64, chunk.len() as u64, 0);
            if staged != 0 {
                if offset > 0 {
                    abandon_staging();
                }
                return Err(if staged == abi::SPAWN_ERR_STAGING_BUSY { staged } else { abi::FS_ERROR });
            }
            offset += chunk.len() as u64;
        }
    }
    if offset == 0 {
        return Err(abi::FS_ERROR);
    }
    Ok(offset)
}

/// The command's status once it has ended, reaping it; `None` while it runs.
fn ended(c: Child) -> Option<u32> {
    // No identity: the kernel answers SPAWNED_ID with one for every spawn
    // that started a task, so this is a guard, kept from when the identity
    // was read after the SPAWN and a command that faulted at once read
    // GET_ID_ERR, which then never ended (the review of #539).
    if c.id == abi::GET_ID_ERR {
        return Some(KILLED);
    }
    if ulib::task_identity(c.slot) != c.id {
        return Some(KILLED); // killed: a killed task leaves no status
    }
    if syscall(abi::TASK_STATE, c.slot) != abi::TASK_STATE_ZOMBIE {
        return None;
    }
    let code = syscall(abi::TASK_EXIT_CODE, c.slot);
    // The code is this task's only if the slot still holds it; KILL_ID
    // reaps the zombie it names and no other.
    if syscall(abi::KILL_ID, c.id) != 0 || code > STATUS_MAX {
        return Some(KILLED);
    }
    Some(code as u32)
}

/// One connection's state beside the engine.
struct Session<'a> {
    /// The command, while it runs.
    child: Option<Child>,
    /// Its identity, kept after it ends: its last messages may still be
    /// queued, and a stranger's are not its.
    child_id: u64,
    /// Its status, once it has ended or could not start.
    status: Option<u32>,
    /// The command's output not yet in the engine, `OUT_RING` bytes.
    ring: &'a mut [u8],
    ring_head: usize,
    ring_len: usize,
    /// A message taken from the mailbox that the ring had no room for.
    pend: [u8; abi::MSG_MAX_LEN as usize],
    pend_len: usize,
    /// A second, taken while `pend` was held so that others' mail is still
    /// answered (the second review of #540); output, it waits behind
    /// `pend`, and with both held nothing more is taken.
    side: [u8; abi::MSG_MAX_LEN as usize],
    side_len: usize,
    /// The command was ended for a client that stopped reading: its
    /// messages still queued are dropped, so others' mail gets through
    /// (the client gets a whole prefix, as it would have anyway).
    dropping: bool,
    /// Messages taken since the command was seen to have ended. The
    /// mailbox is a FIFO `MSG_QUEUE_DEPTH` deep, so once that many are
    /// taken all the command sent is out, however many others send: an
    /// empty mailbox, which a flood never shows, is not needed (the second
    /// review of #540: no exit status was ever sent under one).
    since_end: Option<u64>,
    /// When the last message was taken (ticks).
    last_take: u64,
    /// A line for the client's stderr, and how much of it is sent.
    err: [u8; 96],
    err_len: usize,
    err_sent: usize,
    /// When the exit status went into the engine.
    finished_at: Option<u64>,
    /// The client closed the channel.
    closed: bool,
    /// Root asked for the host key to be read again, which waits for the
    /// connection to end.
    reload: bool,
}

/// The reply to a root's [`abi::SSHOP_HOSTKEY`] that comes during a
/// connection.
const AFTER: &[u8] = b"sshd: serving a connection; it reads the host key again when that ends\n";

/// The command's output, as much as the engine takes: whether any moved.
fn pump(server: &mut Server, s: &mut Session) -> bool {
    let mut moved = false;
    if s.err_sent < s.err_len {
        let k = server.send_stderr(&s.err[s.err_sent..s.err_len]);
        s.err_sent += k;
        moved |= k > 0;
    }
    // The ring into the engine, oldest first.
    let cap = s.ring.len();
    while s.ring_len > 0 {
        let run = s.ring_len.min(cap - s.ring_head);
        let k = server.send_data(&s.ring[s.ring_head..s.ring_head + run]);
        s.ring_head = (s.ring_head + k) % cap;
        s.ring_len -= k;
        moved |= k > 0;
        if k < run {
            break; // the window or the engine's buffer is full
        }
    }
    // The mailbox into the ring, held messages first.
    // Before a command (login, `ssh -N`) only others' messages come, and
    // they are answered too: root's SSHOP_HOSTKEY, the supervisor's ping
    // (the review of #540: both waited for the connection's end).
    let mut drained = false;
    let mut taken = 0;
    let mut scratch = [0u8; abi::MSG_MAX_LEN as usize];
    loop {
        if s.pend_len > 0 && cap - s.ring_len >= s.pend_len {
            let tail = (s.ring_head + s.ring_len) % cap;
            for (i, &b) in s.pend[..s.pend_len].iter().enumerate() {
                s.ring[(tail + i) % cap] = b;
            }
            s.ring_len += s.pend_len;
            s.pend_len = 0;
            moved = true;
        }
        if s.pend_len == 0 && s.side_len > 0 {
            s.pend[..s.side_len].copy_from_slice(&s.side[..s.side_len]);
            s.pend_len = s.side_len;
            s.side_len = 0;
            continue;
        }
        if taken == MAIL_PASS || (s.side_len > 0 && !s.dropping) {
            // A pass's worth, the rest after a beat (see MAIL_PASS); or two
            // of the command's held, until the client reads.
            break;
        }
        let into_side = s.pend_len > 0;
        let into_scratch = s.side_len > 0;
        let buf = if into_scratch {
            &mut scratch[..]
        } else if into_side {
            &mut s.side[..]
        } else {
            &mut s.pend[..]
        };
        let r = syscall4(abi::MSG_TRY_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
        if r == abi::NO_MSG || ulib::is_fs_error(r) {
            drained = true;
            break;
        }
        taken += 1;
        if let Some(n) = s.since_end.as_mut() {
            *n += 1;
        }
        let len = ((r & 0xffff_ffff) as usize).min(buf.len());
        // A call is never output, the command's own included: `sshkeygen`
        // run over SSH is the command, and its SSHOP_HOSTKEY is a call
        // (the review of #540: it went to the client as output and was
        // never answered). Output comes by plain send.
        if s.child_id == 0 || ulib::sender_task() != s.child_id || syscall(abi::SENDER_CALL, 0) != abi::GET_ID_ERR {
            // Not output: answered, since a caller waits on it.
            if let Some(call) = mail(&buf[..len]) {
                answer(call, AFTER);
                s.reload = true;
            }
            continue;
        }
        if into_scratch {
            continue; // the ended command's, dropped (see `dropping`)
        }
        // A zero-length message is its end of stream; its exit says the same.
        if into_side {
            s.side_len = len;
        } else {
            s.pend_len = len;
        }
        s.last_take = ulib::get_ticks();
        moved = true;
    }
    let held = s.pend_len > 0 || s.side_len > 0;
    if let Some(c) = s.child {
        if held && ulib::get_ticks().saturating_sub(s.last_take) > STALL_TICKS {
            // The client stopped reading: end the command before its
            // pipe_out gives up on a message (see the module doc).
            syscall(abi::KILL_ID, c.id);
            HELD_CHILD.store(NONE, Ordering::Relaxed);
            s.child = None;
            s.status = Some(KILLED);
            s.since_end = Some(0);
            s.dropping = true;
            const WHY: &[u8] = b"sshd: the client stopped reading, so the command was ended\n";
            s.err[..WHY.len()].copy_from_slice(WHY);
            s.err_len = WHY.len();
            s.err_sent = 0;
            return true;
        }
        if let Some(status) = ended(c) {
            HELD_CHILD.store(NONE, Ordering::Relaxed);
            s.child = None;
            s.status = Some(status);
            s.since_end = Some(0);
            // What it sent before it ended is still to be taken.
            return true;
        }
        return moved;
    }
    // Its output all in, the status goes after it.
    let all_taken = drained || s.since_end.is_some_and(|n| n >= abi::MSG_QUEUE_DEPTH);
    if all_taken && !held && s.ring_len == 0 && s.err_sent == s.err_len && s.finished_at.is_none() {
        if let Some(status) = s.status {
            if server.finish(status) {
                s.finished_at = Some(now_us());
                moved = true;
            }
        }
    }
    moved
}

/// The engine's output to the connection, as much as netd takes. `Err` when
/// the connection is gone.
fn flush(server: &mut Server, data: &str) -> Result<bool, ()> {
    let mut moved = false;
    while !server.output().is_empty() {
        let out = server.output();
        let k = out.len().min(IO);
        let r = ulib::fs_write_inline(data, &out[..k]);
        if ulib::is_fs_error(r) {
            return Err(());
        }
        if r == 0 {
            break; // netd's send buffer is full
        }
        server.consume_output((r as usize).min(k));
        moved = true;
    }
    Ok(moved)
}

/// Whether the connection can still carry bytes.
fn open(status: &str) -> bool {
    let mut b = [0u8; 32];
    let r = ulib::fs_read_file(status, &mut b);
    if ulib::is_fs_error(r) {
        return false;
    }
    let s = &b[..(r as usize).min(b.len())];
    s.starts_with(b"Established") || s.starts_with(b"Accepting")
}

/// One connection, to its end. Whether root asked, during it, for the host
/// key to be read again.
fn session(conn: u64, server: &mut Server, host: &mut SshHost, secret: &[u8; 32], read: &mut [u8], ring: &mut [u8]) -> bool {
    HELD_CONN.store(conn, Ordering::Relaxed);
    let data = Path::conn(conn, b"data");
    let status = Path::conn(conn, b"status");
    server.start(secret, host);
    let start = now_us();
    let mut s = Session {
        child: None,
        child_id: 0,
        status: None,
        ring,
        ring_head: 0,
        ring_len: 0,
        pend: [0; abi::MSG_MAX_LEN as usize],
        pend_len: 0,
        side: [0; abi::MSG_MAX_LEN as usize],
        side_len: 0,
        dropping: false,
        since_end: None,
        last_take: 0,
        err: [0; 96],
        err_len: 0,
        err_sent: 0,
        finished_at: None,
        closed: false,
        reload: false,
    };
    let mut buf = [0u8; IO];
    let mut cmd = [0u8; CMD_MAX];
    // A flush that fails is a connection gone.
    while let Ok(moved) = flush(server, data.str()) {
        beat();
        let mut busy = moved;
        if let Some(t) = s.finished_at {
            if server.output().is_empty() && (s.closed || now_us() - t > LINGER_US) {
                break;
            }
        } else if s.closed && s.child.is_none() && s.status.is_none() {
            break; // closed before a command
        }
        if s.closed && s.child.is_some() {
            break; // the client is gone: so is the command, below
        }

        let r = ulib::fs_read_file(data.str(), &mut buf);
        if ulib::is_fs_error(r) {
            break;
        }
        let n = (r as usize).min(buf.len());
        if n == 0 && !open(status.str()) {
            break;
        }
        let mut off = 0;
        let mut refused = false;
        let mut cmd_len = None;
        while off < n && !refused {
            let took = server.receive(&buf[off..n]);
            off += took;
            busy = true;
            loop {
                match server.poll(host) {
                    Ok(None) => break,
                    Ok(Some(Event::Exec(line))) => {
                        // Too long, its start is kept for the lines that
                        // name it (the review of #539: they were zeros).
                        let k = line.len().min(cmd.len());
                        cmd[..k].copy_from_slice(&line[..k]);
                        cmd_len = Some(if line.len() > cmd.len() { usize::MAX } else { k });
                    }
                    // No input in D6(a): the engine counts it and opens
                    // the window again by itself.
                    Ok(Some(Event::Data(_))) | Ok(Some(Event::Eof)) => {}
                    Ok(Some(Event::Closed)) => s.closed = true,
                    Err(e) => {
                        // A DISCONNECT is the usual end, and a broken rule the other.
                        con_write(b"sshd: connection ended: ");
                        con_write(e.0.as_bytes());
                        con_write(b"\r\n");
                        refused = true;
                        break;
                    }
                }
            }
            if took == 0 && !refused {
                // The engine took nothing and had nothing to say: it
                // cannot be fed, and looping would never end.
                refused = true;
            }
        }
        if refused {
            let _ = flush(server, data.str());
            break;
        }
        if let Some(len) = cmd_len {
            let mut user = [0u8; 64];
            let ulen = server.user().map_or(0, |u| {
                let k = u.len().min(user.len());
                user[..k].copy_from_slice(&u[..k]);
                k
            });
            let started = if len == usize::MAX {
                Err(NoRun { status: 126, why: b"is too long" })
            } else {
                run(&cmd[..len], &user[..ulen], host.scratch, read)
            };
            // The client's bytes, never raw: the console parses escapes.
            con_write(b"sshd: ");
            con_write_shown(&user[..ulen]);
            con_write(b" runs: ");
            con_write_shown(&cmd[..len.min(cmd.len())]);
            con_write(b"\r\n");
            match started {
                Ok(c) => {
                    s.child = Some(c);
                    s.child_id = c.id;
                }
                Err(no) => {
                    let name = cmd[..len.min(cmd.len())]
                        .split(|&c| c == b' ' || c == b'\t')
                        .find(|t| !t.is_empty())
                        .unwrap_or(b"");
                    let mut w = 0;
                    for piece in [&b"sshd: "[..], &name[..name.len().min(48)], b": ", no.why, b"\n"] {
                        s.err[w..w + piece.len()].copy_from_slice(piece);
                        w += piece.len();
                    }
                    // The name is the client's: shown, not sent raw.
                    for b in &mut s.err[6..6 + name.len().min(48)] {
                        *b = shown(*b);
                    }
                    s.err_len = w;
                    s.status = Some(no.status);
                    // No command, so no output of its to wait for.
                    s.since_end = Some(abi::MSG_QUEUE_DEPTH);
                }
            }
        }

        busy |= pump(server, &mut s);
        if s.child.is_none() && s.status.is_none() && now_us() - start > COMMAND_GRACE_US {
            con_write(if server.user().is_none() {
                b"sshd: no login within 60 s, so the connection is closed\r\n"
            } else {
                b"sshd: no command within 60 s, so the connection is closed\r\n"
            });
            break;
        }
        if !busy {
            nap();
        }
    }
    if let Some(c) = s.child {
        // The client is gone, or it broke the protocol: so is its command.
        syscall(abi::KILL_ID, c.id);
    }
    HELD_CHILD.store(NONE, Ordering::Relaxed);
    HELD_CONN.store(NONE, Ordering::Relaxed);
    // Messages the command sent that will never be read: not the next
    // connection's. Anything else is answered.
    let _ = ulib::fs_write_inline(Path::conn(conn, b"ctl").str(), b"close");
    // At most a pass of them (MAIL_PASS): what is left is the listener
    // loop's, which answers it as anything else.
    let mut m = [0u8; abi::MSG_MAX_LEN as usize];
    for _ in 0..MAIL_PASS {
        let r = syscall4(abi::MSG_TRY_RECV, m.as_mut_ptr() as u64, m.len() as u64, 0, 0);
        if r == abi::NO_MSG || ulib::is_fs_error(r) {
            break;
        }
        if s.child_id != 0 && ulib::sender_task() == s.child_id && syscall(abi::SENDER_CALL, 0) == abi::GET_ID_ERR {
            continue;
        }
        if let Some(call) = mail(&m[..((r & 0xffff_ffff) as usize).min(m.len())]) {
            answer(call, AFTER);
            s.reload = true;
        }
    }
    s.reload
}

/// The host key, if there is a usable one; why not, if not.
fn host_key() -> Result<[u8; 32], &'static [u8]> {
    // Root's alone, on a filesystem that says so.
    let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
    if ulib::is_fs_error(ulib::fs_stat(hostkey::PATH, &mut info)) {
        return Err(b"no host key in /etc/ssh/host_ed25519 (sshkeygen makes one, and tells sshd)");
    }
    match ulib::stat_mode(&info) {
        None => return Err(b"/etc/ssh/host_ed25519 is on a filesystem with no owners or modes, where any user could read it"),
        Some((_, owner, _)) if owner != 0 => return Err(b"/etc/ssh/host_ed25519 is not owned by root"),
        Some((mode, _, _)) if mode & 0o077 != 0 => {
            return Err(b"/etc/ssh/host_ed25519 may be read by others than root: chmod 600 it")
        }
        Some(_) => {}
    }
    let mut file = [0u8; hostkey::FILE_LEN + 1];
    let n = read_whole(hostkey::PATH, &mut file).map_err(|_| &b"/etc/ssh/host_ed25519 cannot be read"[..])?;
    let key = hostkey::decode(&file[..n]).ok_or(&b"/etc/ssh/host_ed25519 is not a host key"[..]);
    file.fill(0);
    key
}

/// A listener on port 22: its connection number, or why not.
fn listen() -> Result<u64, &'static [u8]> {
    let mut nbuf = [0u8; 16];
    let r = ulib::fs_read_file("/net/tcp/clone", &mut nbuf);
    if ulib::is_fs_error(r) {
        return Err(b"no /net/tcp connection from netd yet; trying again each second");
    }
    let Some(listener) = parse_decimal(&nbuf[..(r as usize).min(nbuf.len())]) else {
        // The slot it cloned cannot be named, so it cannot be closed, and a
        // retry a second would leak one each time until sshd's share of
        // clones is gone (the review of #540): say so and stop.
        park(b"netd's /net/tcp/clone answer is not a connection number, so no SSH this boot");
    };
    let mut announce = Path::new();
    announce.push(b"announce ").push(PORT);
    let r = ulib::fs_write_inline(Path::conn(listener, b"ctl").str(), announce.bytes());
    if ulib::is_fs_error(r) {
        let _ = ulib::fs_write_inline(Path::conn(listener, b"ctl").str(), b"close");
        // Only a taken port is said to be one (the review of #541).
        return Err(if r == abi::FS_ERR_ALREADY_EXISTS {
            b"port 22 refused: another listener holds it (a program, or an sshd before a restart); trying again each second"
        } else {
            b"netd refused port 22's announce; trying again each second"
        });
    }
    Ok(listener)
}

/// `/net` bound in this task's own namespace, as `mount -n /net` binds it
/// in a shell's: a server has no shell to do it. Its commands inherit it.
fn bind_net() {
    const PREFIX: &[u8] = b"/net";
    let mut ns = [0u8; 3 + PREFIX.len() + 1];
    ns[0] = ninep_abi::NS_NET_TREE;
    ns[1] = PREFIX.len() as u8;
    ns[2] = 1;
    ns[3..3 + PREFIX.len()].copy_from_slice(PREFIX);
    ns[3 + PREFIX.len()] = b'/';
    if syscall4(abi::NS_SET, ns.as_ptr() as u64, ns.len() as u64, 0, 0) != 0 {
        // Otherwise every listen fails as if netd were not there yet, and
        // the line would blame netd (the review of #540).
        park(b"could not bind /net in its namespace (NS_SET refused), so no SSH this boot");
    }
}

/// About a second's naps, the mailbox answered between them: a root's
/// [`abi::SSHOP_HOSTKEY`] call, if one came, handed back unanswered.
fn wait_a_second() -> Option<u64> {
    let mut m = [0u8; abi::MSG_MAX_LEN as usize];
    for _ in 0..1000 / abi::TICK_MS {
        for _ in 0..MAIL_PASS {
            let r = syscall4(abi::MSG_TRY_RECV, m.as_mut_ptr() as u64, m.len() as u64, 0, 0);
            if r == abi::NO_MSG || ulib::is_fs_error(r) {
                break;
            }
            if let Some(call) = mail(&m[..((r & 0xffff_ffff) as usize).min(m.len())]) {
                return Some(call);
            }
        }
        nap();
    }
    None
}

/// Blocked until root asks for the host key to be read again, the mailbox
/// answered meanwhile: what `sshd` does with no usable key, so it reads
/// nothing from the disk and holds nothing at netd until there is one.
fn wait_for_ask() -> u64 {
    let mut m = [0u8; abi::MSG_MAX_LEN as usize];
    loop {
        beat();
        let r = syscall4(abi::MSG_RECV, m.as_mut_ptr() as u64, m.len() as u64, 0, 0);
        if r >= abi::FS_ERR_MIN {
            nap();
            continue;
        }
        if let Some(call) = mail(&m[..((r & 0xffff_ffff) as usize).min(m.len())]) {
            return call;
        }
    }
}

/// Why serving stopped.
enum Stop {
    /// The listener is gone (netd restarted, say): listen again.
    Gone,
    /// Root asked for the host key to be read again, with the call to
    /// answer when it has been, if it is still waiting.
    Reload(Option<u64>),
}

/// Connections on `listener`, one after another, until it goes or root asks
/// for the host key again.
fn serve(listener: u64, server: &mut Server, host: &mut SshHost, secret: &[u8; 32], read: &mut [u8], ring: &mut [u8]) -> Stop {
    let listen = Path::conn(listener, b"listen");
    let mut m = [0u8; abi::MSG_MAX_LEN as usize];
    loop {
        beat();
        for _ in 0..MAIL_PASS {
            let r = syscall4(abi::MSG_TRY_RECV, m.as_mut_ptr() as u64, m.len() as u64, 0, 0);
            if r == abi::NO_MSG || ulib::is_fs_error(r) {
                break;
            }
            if let Some(call) = mail(&m[..((r & 0xffff_ffff) as usize).min(m.len())]) {
                return Stop::Reload(Some(call));
            }
        }
        let mut lbuf = [0u8; 16];
        let r = ulib::fs_read_file(listen.str(), &mut lbuf);
        if ulib::is_fs_error(r) {
            return Stop::Gone;
        }
        match parse_decimal(&lbuf[..(r as usize).min(lbuf.len())]) {
            Some(conn) => {
                if session(conn, server, host, secret, read, ring) {
                    return Stop::Reload(None);
                }
            }
            None => nap(),
        }
    }
}

#[link_section = ".text.start"]
#[no_mangle]
pub extern "C" fn _start() -> ! {
    if cfg!(feature = "restart-rig") {
        say(b"the restart rig's build: a login as restart-rig-fault faults it, restart-rig-spin spins it");
    }
    if ulib::getuid() != 0 {
        park(b"not root, so not serving: it runs commands as the users who log in");
    }
    let mut probe = [0u8; 32];
    if ulib::random(&mut probe) != probe.len() {
        park(b"no random generator this boot, and every key exchange needs one, so no SSH this boot");
    }
    let heap = ulib::heap();
    if heap.len() < FILE_MAX + SPAWN_READ + OUT_RING {
        park(b"no heap for its buffers");
    }
    bind_net();
    let (scratch, rest) = heap.split_at_mut(FILE_MAX);
    let (read, rest) = rest.split_at_mut(SPAWN_READ);
    let ring = &mut rest[..OUT_RING];
    let mut host = SshHost { scratch };
    // SAFETY: the one reference to the engine, taken once (see `Engine`).
    let server = unsafe { &mut *ENGINE.0.get() };

    // A root's SSHOP_HOSTKEY, answered once the key has been read again.
    let mut asked: Option<u64> = None;
    'key: loop {
        let mut secret = match host_key() {
            Ok(k) => k,
            Err(why) => {
                say(why);
                if let Some(call) = asked.take() {
                    answer_why(call, why);
                }
                asked = Some(wait_for_ask());
                continue 'key;
            }
        };
        // The same reason is said once, not each second.
        let mut said: &[u8] = b"";
        let listener = loop {
            match listen() {
                Ok(l) => break l,
                Err(why) => {
                    if why != said {
                        say(why);
                        said = why;
                    }
                    if let Some(call) = asked.take() {
                        answer_why(call, why);
                    }
                    if let Some(call) = wait_a_second() {
                        asked = Some(call);
                        secret.fill(0);
                        continue 'key;
                    }
                }
            }
        };
        HELD_LISTENER.store(listener, Ordering::Relaxed);
        say(b"listening on 22");
        if let Some(call) = asked.take() {
            answer(call, b"sshd: listening on 22\n");
        }
        let stop = serve(listener, server, &mut host, &secret, read, ring);
        secret.fill(0);
        HELD_LISTENER.store(NONE, Ordering::Relaxed);
        let _ = ulib::fs_write_inline(Path::conn(listener, b"ctl").str(), b"close");
        match stop {
            Stop::Gone => say(b"the listener is gone (did netd restart?); listening again"),
            Stop::Reload(call) => asked = call,
        }
    }
}
