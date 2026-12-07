//! `/proc` - a synthetic, read-only process-table filesystem (cluster Phase 3;
//! see `docs/roadmap/roadmap-cluster-phase3.md`). It holds no disk: every listing and
//! file is generated on demand from the kernel's scheduler via the ungated
//! `TASK_STATE` syscall, so the machine's live task table *is* a file tree.
//!
//! It is a fourth arm of `vfs::Filesystem`, dispatched by the reserved
//! `PROC_TREE` mount index (auto-mounted at `fsd` boot), so the whole verb/reply
//! path - local *and* exported over 9P/TCP - works above it unchanged. That is
//! how `ls /mnt/a/proc` on one machine lists *another* machine's processes: the
//! export gateway routes `/proc` paths here, and this arm answers from that
//! machine's own kernel.
//!
//! Layout:
//! ```text
//!   /              ->  cpus log 0/ 1/ 2/ ... the two files, then one dir per scheduler slot
//!   /cpus          ->  "4\n"             how many cores take tasks (CORE_INFO_UP; since 2026-10-11)
//!   /log           ->  the boot log       every byte the console was given (LOG_READ; since 2026-12-06)
//!   /<n>           ->  state core stackfree   the slot's files
//!   /<n>/state     ->  "runnable\n" | "blocked\n" | "zombie\n" | "unused\n"
//!   /<n>/core      ->  "1\n" | "none\n"   the core executing the task now (CORE_INFO_TASK_CORE; since 2026-10-11)
//!   /<n>/stackfree ->  "2496\n" | "none\n"  the bytes of its stack the task has never written (TASK_STACK_FREE; since 2026-11-10)
//! ```
//!
//! Every node is root's: a directory `r-xr-xr-x`, a file `r--r--r--`, and
//! `stackfree` and `log` `r--------`, which `fsd`'s permission checks enforce
//! for a local user and a cluster peer alike (`stat`, below).
//!
//! **`/log`** is the kernel's boot log (`docs/roadmap/roadmap-boot-log.md`,
//! step 2), read from the kernel's ring by `LOG_READ`, which answers this
//! server alone. It is no line made at the read: it is up to 256 KB of
//! everything the console was given since the kernel's first line, and it
//! grows while it is read, by what a reader on the console prints. So each
//! reader reads it through its own view (`logring::view`, host-tested):
//! a read at offset 0 fixes where that reader's file ends, and a stretch
//! the ring has overwritten reads as one line, `[boot log: N bytes
//! overwritten]`. A reader is the task, the user and the fid, or no fid
//! for a read by path, so two path readers over the export acting as one
//! user share a view (`logring::view` says why). Root's alone (0400): it holds every command line typed.
//! Its size in a `stat` is 0, as for Linux's `/proc` files: a reader reads
//! to the 0, as `cat` does, and a stat says nothing of what was typed.
//!
//! Every file here is generated at the instant it is read, and its size in a
//! listing or a `stat` is that instant's too: `state` is 8 or 9 bytes and
//! `core` 2 to 5 as the task moves, so a reader that sizes first and then
//! reads a moment later can read short. `stackfree` is the exception: its
//! size is always the longest line it could hold (21), since a stat is
//! answered to callers who may not read it and the true length would give
//! the count's digits away, so every read of it is short (and a C program's
//! `lseek` to its end lands past its last byte). Read to the short read, as
//! `cat` does.
//!
//! Read-only: every write/mutate method returns [`Error::ReadOnly`]. A slot
//! exposes its scheduler state, the core executing it and its stack's
//! low-water headroom; a `name` file could
//! join them, since the kernel's `TASK_NAME` answers for any slot (the shell's
//! `ps` reads it), and nobody has asked for one.
//! `/cpus` is the first top-level entry with a name rather than a slot number:
//! the boot core and every secondary that came up and takes tasks, which until
//! it existed a user could read only off the boot log or `coreprobe`'s report.
//!
//! `no_std`, no heap, and PIE-relocation-safe like the rest of userland: path
//! parsing is byte scanning (no `str` range-indexing / char-pattern splits, which
//! pull in a core lookup table and an `R_AARCH64_ABS64` - see docs/processes.md).

// No unsafe code: a disk handle conjured from nothing (`zeroed`, a
// `transmute`) or an `svc` of its own would reach the disk around the
// `Disk` this module was handed (disk.rs). `make check-disk-handle`.
#![forbid(unsafe_code)]

use core::ops::ControlFlow;

use crate::fat32::Error;
use crate::vfs::Reader;

/// The type bits of a mode (`S_IFMT`'s directory and regular file), as ext2
/// stores them and `ls -l` reads them.
const S_IFDIR: u16 = 0x4000;
const S_IFREG: u16 = 0x8000;

/// `/<n>/stackfree`'s permission bits: root's to read and nobody else's.
/// How deep a server's stack has gone, and whether a request just took it
/// deeper, says which of its code ran. The kernel refuses the same question
/// asked of it directly (`TASK_STACK_DENIED`), so this is the file's half of
/// one rule, not the rule.
const STACKFREE_MODE: u16 = 0o400;

/// The boot log's mode: root's to read and nobody else's, since it holds
/// every command line typed (the plan's D4).
const LOG_MODE: u16 = 0o400;

/// How many readers of `/log` keep their own end at once: the console's
/// `cat`, a remote reader or two, and a spare. A reader past these gives up
/// the least recent's, which then reads on with an end of its own
/// (`logring::view`).
const LOG_READERS: usize = 4;

/// How long a read of the log goes on asking while the kernel answers that
/// a writer is inside the ring (`LOG_BUSY`: a console lock taken over, a
/// fault printing on another core) before it is an I/O error. It yields
/// between asks rather than sleeping: a server blocked in a sleep is pinged
/// by the supervisor and, not reading its mailbox, taken for wedged eight
/// ticks later, so the tick-apart sleep the review of step 2 put here could
/// have restarted `fsd` (found writing step 3). Running, it is within the
/// passive heartbeat's 2.5 s. A core that halted inside a write leaves the
/// ring busy for good, and every read then waits this out and fails.
const LOG_BUSY_WAIT_US: u64 = 1_000_000;

/// The synthetic process filesystem. All state lives in the kernel but the
/// boot log's readers' views.
pub struct Fs {
    log: logring::view::View<LOG_READERS>,
}

/// What a `/proc` path names.
enum Node {
    /// `/` - the set of task slots.
    Root,
    /// `/<n>` - one task slot's directory. `parse` has checked the slot
    /// exists, and every slot's directory lists the same three files, so the
    /// number is not kept.
    Task,
    /// `/<n>/state` - the slot's state file.
    State(u64),
    /// `/<n>/core` - the core executing the slot's task now, or `none`.
    Core(u64),
    /// `/<n>/stackfree` - the bytes of the slot's stack never written, or `none`.
    StackFree(u64),
    /// `/cpus` - how many cores take tasks.
    Cpus,
    /// `/log` - the kernel's boot log.
    Log,
    /// A path beneath one of the files (`/cpus/x`, `/<n>/state/x`,
    /// `/<n>/core/x`, `/<n>/stackfree/x`): not a directory, as a path under a file answers on the
    /// disk arms (the high reviews of #270 and #271).
    UnderFile,
    /// A path that resolves to nothing here.
    NotFound,
}

impl Fs {
    pub fn new() -> Self {
        Fs { log: logring::view::View::new() }
    }

    /// No backing partition (synthetic) - reported as LBA 0 in the mount info.
    pub fn partition_lba(&self) -> u32 {
        0
    }

    pub fn list_dir(
        &mut self,
        path: &str,
        mut f: impl FnMut(&str, bool) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        match parse(path) {
            Node::Root => {
                // The cores file first, then one directory per valid scheduler
                // slot (0.. until the kernel reports no such slot). Includes
                // unused slots - their `state` file just reads "unused", the
                // same as `ps` shows.
                if f("cpus", false).is_break() || f("log", false).is_break() {
                    return Ok(());
                }
                let mut i = 0u64;
                loop {
                    if crate::syscall4::<{ syscall_abi::TASK_STATE }>(i, 0, 0, 0)
                        == syscall_abi::TASK_STATE_INVALID
                    {
                        break;
                    }
                    let mut buf = [0u8; 20];
                    let n = u64_decimal(i, &mut buf);
                    if let Ok(name) = core::str::from_utf8(&buf[..n]) {
                        if f(name, true).is_break() {
                            return Ok(());
                        }
                    }
                    i += 1;
                }
                Ok(())
            }
            Node::Task => {
                // A slot's directory holds `state`, `core` and `stackfree`.
                if f("state", false).is_continue() && f("core", false).is_continue() {
                    let _ = f("stackfree", false);
                }
                Ok(())
            }
            Node::State(_) | Node::Core(_) | Node::StackFree(_) | Node::Cpus | Node::Log | Node::UnderFile => Err(Error::NotADirectory),
            Node::NotFound => Err(Error::NotFound),
        }
    }

    pub fn read_file(&mut self, path: &str, buf: &mut [u8], reader: Reader) -> Result<u32, Error> {
        self.read_at(path, 0, buf, reader)
    }

    /// [`read_at`](Self::read_at) a piece at a time, as the disk arms do. A
    /// /proc file is made anew for every read and is one line, so it is read
    /// by path each piece: there is nothing on a disk to resolve once.
    pub fn read_each(
        &mut self,
        path: &str,
        offset: u64,
        want: u64,
        buf: &mut [u8],
        reader: Reader,
        sink: impl FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<(u64, bool), Error> {
        crate::vfs::read_pieces(offset, want, buf, |o, b| self.read_at(path, o, b, reader), sink)
    }

    /// `reader` is who reads, which only `/log` asks: see the module doc.
    pub fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8], reader: Reader) -> Result<u32, Error> {
        match parse(path) {
            Node::Root | Node::Task => Err(Error::NotAFile),
            Node::UnderFile => Err(Error::NotADirectory),
            Node::NotFound => Err(Error::NotFound),
            Node::Log => {
                let len = buf.len().min(syscall_abi::LOG_READ_MAX as usize);
                self.log.read(reader, offset, &mut buf[..len], log_read).map(|n| n as u32)
            }
            file => {
                let mut line = [0u8; LINE_MAX];
                let len = file_bytes(&file, &mut line);
                Ok(copy_out(&line[..len], offset, buf))
            }
        }
    }

    /// Metadata for one path: type, size, owner and mode. Synthetic, so
    /// there's no timestamp (`time: None`). Backs `ls -l`, and since
    /// 2026-11-10 `fsd`'s permission checks: every node is root's, a
    /// directory `r-xr-xr-x`, a file `r--r--r--`, and `stackfree` alone
    /// `r--------` ([`STACKFREE_MODE`]), its size a constant. Having a mode at all is what makes
    /// `check_access` ask (`models_modes`); until then `/proc` had none and
    /// every caller read every file.
    pub fn stat(&mut self, path: &str) -> Result<crate::vfs::Stat, Error> {
        let (size, mode) = match parse(path) {
            Node::Root | Node::Task => (0u64, S_IFDIR | 0o555),
            Node::UnderFile => return Err(Error::NotADirectory),
            Node::NotFound => return Err(Error::NotFound),
            // A stat is answered to callers the mode refuses a read (it is
            // what `ls -l` prints), and a size that was the line's length
            // said how many digits the count has: the moment a server's
            // mark fell under 10,000 bytes, to anyone. So this file's size
            // is the longest line it could hold, whatever it holds; a
            // reader reads to the short read, as for every file here.
            Node::StackFree(_) => (LINE_MAX as u64, S_IFREG | STACKFREE_MODE),
            // Read to the 0, not to a size: see the module doc.
            Node::Log => (0, S_IFREG | LOG_MODE),
            file => {
                let mut line = [0u8; LINE_MAX];
                (file_bytes(&file, &mut line) as u64, S_IFREG | 0o444)
            }
        };
        Ok(crate::vfs::Stat {
            size,
            is_dir: mode & S_IFDIR != 0,
            time: None,
            mode: Some(crate::vfs::FileMode { mode, uid: 0, gid: 0 }),
        })
    }

    // /proc is read-only: every mutate op is refused.
    pub fn write_file(&mut self, _path: &str, _data: &[u8]) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn write_at(&mut self, _path: &str, _offset: u64, _data: &[u8]) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn mkdir(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn rmdir(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn touch(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn rm(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
    pub fn mv(&mut self, _src: &str, _dst: &str) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }
}

/// The bytes of one of the files, formatted into `buf` at the instant of
/// the read: the one place a file's content is made, so a `stat`'s size
/// and a read cannot disagree on how it is spelled (but for `stackfree`,
/// whose size `stat` states and does not measure), and the next
/// file (`name` is a candidate) is one arm here and nowhere else.
fn file_bytes(node: &Node, buf: &mut [u8; LINE_MAX]) -> usize {
    match node {
        Node::State(n) => {
            let bytes = state_bytes(*n);
            buf[..bytes.len()].copy_from_slice(bytes);
            bytes.len()
        }
        Node::Core(n) => core_bytes(*n, buf),
        Node::StackFree(n) => stackfree_bytes(*n, buf),
        Node::Cpus => cpus_bytes(buf),
        // Not files, or not a line; the callers' matches keep them out.
        Node::Root | Node::Task | Node::Log | Node::UnderFile | Node::NotFound => 0,
    }
}

/// The state string for slot `n`, from the `TASK_STATE` syscall. `parse`
/// refuses a slot past the scheduler's count, so this never sees one.
fn state_bytes(n: u64) -> &'static [u8] {
    match crate::syscall4::<{ syscall_abi::TASK_STATE }>(n, 0, 0, 0) {
        syscall_abi::TASK_STATE_RUNNABLE => b"runnable\n",
        syscall_abi::TASK_STATE_BLOCKED => b"blocked\n",
        syscall_abi::TASK_STATE_ZOMBIE => b"zombie\n",
        _ => b"unused\n",
    }
}

/// The most any file here holds: twenty digits and a newline for the
/// decimal lines (`/cpus`, `/<n>/core`, `/<n>/stackfree`), more than `state`'s longest word.
/// The one buffer size every file is formatted into.
const LINE_MAX: usize = 21;

/// The bytes of `/cpus`: the cores that take tasks, from the kernel's
/// `CORE_INFO_UP` (the boot core and every secondary that came up), as one
/// decimal line. Asked on every read, so it is what the kernel says now.
fn cpus_bytes(buf: &mut [u8; LINE_MAX]) -> usize {
    decimal_line(crate::syscall4::<{ syscall_abi::CORE_INFO }>(syscall_abi::CORE_INFO_UP, 0, 0, 0), buf)
}

/// `v` as a decimal line, `"4\n"`, into `buf`; the length written. The one
/// spelling of a synthetic file's number (`/cpus`, `/<n>/core`,
/// `/<n>/stackfree`).
fn decimal_line(v: u64, buf: &mut [u8; LINE_MAX]) -> usize {
    let n = u64_decimal(v, &mut buf[..LINE_MAX - 1]);
    buf[n] = b'\n';
    n + 1
}

/// The bytes of `/<n>/core`: the index of the core executing slot `n` at
/// this instant, from the kernel's `CORE_INFO_TASK_CORE`, or `none` when no
/// core is (runnable but waiting its turn, blocked, empty, or the idle slot).
/// `fsd` itself is on a core while it answers, so its own slot reads a core.
fn core_bytes(n: u64, buf: &mut [u8; LINE_MAX]) -> usize {
    // `core_of` is the one spelling of the test, shared with the shell's `ps`.
    match syscall_abi::core_of(crate::syscall4::<{ syscall_abi::CORE_INFO }>(syscall_abi::CORE_INFO_TASK_CORE, n, 0, 0)) {
        Some(core) => decimal_line(core, buf),
        None => {
            buf[..5].copy_from_slice(b"none\n");
            5
        }
    }
}

/// The bytes of `/<n>/stackfree`: how many bytes of slot `n`'s stack its task
/// has never written since it was loaded, from the kernel's
/// `TASK_STACK_FREE`, or `none` for a slot with no stack (unused, a zombie,
/// the idle task). The low-water mark of the whole run so far: it only
/// falls, and what it counts and misses is said at the syscall.
fn stackfree_bytes(n: u64, buf: &mut [u8; LINE_MAX]) -> usize {
    match crate::syscall4::<{ syscall_abi::TASK_STACK_FREE }>(n, 0, 0, 0) {
        syscall_abi::TASK_STACK_NONE => {
            buf[..5].copy_from_slice(b"none\n");
            5
        }
        // The kernel answers root for every slot and `fsd` runs as root, so
        // this is an `fsd` that no longer does: say it, and never print the
        // sentinel as a count.
        syscall_abi::TASK_STACK_DENIED => {
            buf[..7].copy_from_slice(b"denied\n");
            7
        }
        free => decimal_line(free, buf),
    }
}

/// The kernel's boot log from ring offset `at` into `out`, by `LOG_READ`,
/// as `logring::view` asks for it. A busy ring is asked again, yielding
/// between, for up to [`LOG_BUSY_WAIT_US`]; a refusal is an `fsd` the
/// kernel no longer takes for the filesystem server, and a bad range a bug
/// here, both an I/O error to the reader.
fn log_read(at: u64, out: &mut [u8]) -> Result<logring::Read, Error> {
    let until = crate::syscall4::<{ syscall_abi::MONOTONIC_US }>(0, 0, 0, 0) + LOG_BUSY_WAIT_US;
    loop {
        if let Some(r) = log_read_once(at, out) {
            return r;
        }
        if crate::syscall4::<{ syscall_abi::MONOTONIC_US }>(0, 0, 0, 0) >= until {
            return Err(Error::Io(crate::disk::DiskError::Io));
        }
        crate::syscall4::<{ syscall_abi::YIELD }>(0, 0, 0, 0);
    }
}

/// One `LOG_READ`: `None` when a writer is inside the ring (`LOG_BUSY`), for
/// the caller to ask again or not; the disk's copy (`logcopy.rs`) does not.
pub(crate) fn log_read_once(at: u64, out: &mut [u8]) -> Option<Result<logring::Read, Error>> {
    let mut info = [0u64; 2];
    let r = crate::syscall4::<{ syscall_abi::LOG_READ }>(
        at,
        out.as_mut_ptr() as u64,
        out.len() as u64,
        info.as_mut_ptr() as u64,
    );
    let [end, next] = info;
    Some(match r {
        syscall_abi::LOG_BUSY => return None,
        syscall_abi::LOG_DENIED | syscall_abi::LOG_BAD => Err(Error::Io(crate::disk::DiskError::Io)),
        syscall_abi::LOG_OVERWRITTEN => Ok(logring::Read::Overwritten { next, end }),
        n => Ok(logring::Read::Bytes { n: (n as usize).min(out.len()), end }),
    })
}

/// Copy `src[offset..]` into `buf`, returning the byte count (0 at/past the end).
fn copy_out(src: &[u8], offset: u64, buf: &mut [u8]) -> u32 {
    let off = offset as usize;
    if off >= src.len() {
        return 0;
    }
    let n = (src.len() - off).min(buf.len());
    buf[..n].copy_from_slice(&src[off..off + n]);
    n as u32
}

/// Parse a `/proc`-relative path (byte scanning; relocation-safe). Accepts `/`,
/// `/cpus`, `/<digits>`, `/<digits>/state`, `/<digits>/core` and
/// `/<digits>/stackfree` for a slot the
/// scheduler has; a path below any of the files is [`Node::UnderFile`] and
/// anything else [`Node::NotFound`].
fn parse(path: &str) -> Node {
    let b = path.as_bytes();
    let mut i = 0;
    // Skip a leading '/'.
    if i < b.len() && b[i] == b'/' {
        i += 1;
    }
    if i >= b.len() {
        return Node::Root;
    }
    // The one named entry, a file: nothing lives under it, and a path that
    // goes on below it is "not a directory", as under a file on a disk.
    if &b[i..] == b"cpus" {
        return Node::Cpus;
    }
    if &b[i..] == b"log" {
        return Node::Log;
    }
    if b[i..].starts_with(b"cpus/") || b[i..].starts_with(b"log/") {
        return Node::UnderFile;
    }
    // First component: the slot number (all digits).
    let start = i;
    let mut n = 0u64;
    while i < b.len() && b[i] != b'/' {
        let c = b[i];
        if !c.is_ascii_digit() {
            return Node::NotFound;
        }
        n = n.wrapping_mul(10).wrapping_add((c - b'0') as u64);
        i += 1;
    }
    if i == start {
        return Node::NotFound; // empty component (e.g. "//")
    }
    // A slot the scheduler does not have is not here either: the root
    // listing never offers it, and before 2026-10-11 `/99/state` read
    // "unused" and `/99/core` would have read "none", a plausible file for
    // a slot that does not exist (the third high review of #271).
    if crate::syscall4::<{ syscall_abi::TASK_STATE }>(n, 0, 0, 0) == syscall_abi::TASK_STATE_INVALID {
        return Node::NotFound;
    }
    if i >= b.len() {
        return Node::Task; // "/<n>"
    }
    // There is a second component after the '/'.
    i += 1; // skip '/'
    let rest = &b[i..];
    if rest == b"state" {
        Node::State(n)
    } else if rest == b"core" {
        Node::Core(n)
    } else if rest == b"stackfree" {
        Node::StackFree(n)
    } else if rest.starts_with(b"state/") || rest.starts_with(b"core/") || rest.starts_with(b"stackfree/") {
        Node::UnderFile
    } else {
        Node::NotFound
    }
}

/// Format `v` as decimal into `buf`, returning the byte length. Manual digit loop
/// (no `core::fmt`), relocation-safe. Also the boot partition's LBA on
/// fsd's mount line.
pub(crate) fn u64_decimal(v: u64, buf: &mut [u8]) -> usize {
    if v == 0 {
        buf[0] = b'0';
        return 1;
    }
    let mut tmp = [0u8; 20];
    let mut n = v;
    let mut i = 0;
    while n > 0 {
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    // Reverse into buf.
    for j in 0..i {
        buf[j] = tmp[i - 1 - j];
    }
    i
}
