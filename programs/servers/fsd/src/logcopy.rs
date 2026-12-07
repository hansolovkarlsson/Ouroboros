//! **The boot log's copy on the disk** (`docs/roadmap/roadmap-boot-log.md`,
//! step 3): `/var/log/boot.<N>` on the root, `N` this boot's number, kept up
//! with the kernel's ring so a board that hangs or loses power once it is up
//! leaves its log on the disk, to within an interval and a ping of the end.
//!
//! **Where (D3, D6).** On a root that has a `/var/log` directory, and nowhere
//! else: the directory is the switch. The root `make disk` and `make
//! bootstick` (the Pi's card) write has it (the Makefile's `ROOT_PART`);
//! the test images do not, so no rig that counts the disk's requests sees a
//! copy's (`test-listing-walk`, `test-spawn-reads`). It is looked for once,
//! at the first pass on a root, so a root without it costs one stat. A root
//! that refuses changes (D5's fallback, a read-only volume) and the
//! synthetic `/proc` are not written. A root is told by its arm and its
//! partition's first LBA; another root, or one mounted after none, is a new
//! start.
//!
//! **When.** `fsd` has no timer of its own: [`LogCopy::tick`] runs after
//! every request's reply in `main`'s loop and does a pass only once
//! [`INTERVAL_US`] has passed since the last. An idle `fsd` is woken by the
//! supervisor's ping, which the kernel injects into a blocked server's
//! mailbox every `PING_INTERVAL` ticks, about 1.3 s (`supervisor.rs` says
//! this copy leans on it). So the copy is at most about 3.3 s behind the
//! ring. The pass follows the reply, so a ping is answered before the disk
//! is written (an unanswered ping is a wedge eight ticks on), and it writes
//! at most [`PASS_MAX`], short beside the 2.5 s a running server is allowed.
//! A ring a writer is inside (`LOG_BUSY`) ends the pass at once; the next
//! one asks again. Nothing here waits.
//!
//! **What.** The ring from offset 0, as `LOG_READ` answers it: its bytes,
//! and a stretch overwritten before it was copied as one line, `[boot log:
//! N bytes overwritten]` (`logring::view`'s spelling), the copy going on
//! [`MARGIN`] past the first byte held, and at most one marker a pass. A
//! start makes the file empty first, so a file of the same name from an
//! earlier boot is replaced, and a restarted `fsd` writes again what the
//! ring still holds: past a wrap, bytes the disk had and the ring no longer
//! has are lost from the file, a stretch of them one marker line (a known
//! limit, the review of step 3: resuming the old file would mean finding
//! where in the ring it ended, which its markers leave a guess). A machine
//! with no boot counter (`BOOT_ID_NONE`) keeps `boot.none`, the last boot's.
//! The file is root's (made so, since ext2 keeps a rewritten file's owner),
//! 0600 where the volume keeps modes: it holds every
//! command line typed, as `/proc/log` does (D4).
//!
//! **What is kept.** [`KEEP`] numbered files, this boot's included: a start
//! removes every `boot.<M>` with `M + KEEP <= N`. The counter only grows
//! where a store keeps it (`bootid.rs`), so the oldest are the lowest; a
//! number above this boot's is left, and so is any other name.
//!
//! **When it fails.** A step that fails says so once on the console, and
//! the copy rests until the root changes; an old file that will not be
//! removed is said and the copy goes on. A start that succeeds says
//! nothing, so the line cannot land inside another program's output.

// No disk handle of its own, ever (make check-disk-handle).
#![forbid(unsafe_code)]

use core::ops::ControlFlow;

use crate::fat32::Error;
use crate::vfs;

/// How long between passes: the copy is this and a ping behind the ring.
const INTERVAL_US: u64 = 2_000_000;

/// The most one pass writes, so a pass is short beside the supervisor's
/// 2.5 s (a whole 256 KB ring is copied in eight passes).
const PASS_MAX: usize = 32 * 1024;

/// How far past the first byte the ring still holds a copy goes on after
/// an overwritten stretch, those bytes counted in its marker: room for what
/// the console prints while the marker is written.
const MARGIN: u64 = 4096;

/// How many boots' files are kept, this one's included.
const KEEP: u64 = 8;

/// The directory, and the file name's prefix in it.
const DIR: &str = "/var/log";
const PREFIX: &[u8] = b"boot.";

/// The longest path: `/var/log/boot.` and twenty digits.
const PATH_MAX: usize = 40;

/// The copy's state. See the module doc.
pub struct LogCopy {
    /// When the next pass may run, on `MONOTONIC_US`'s clock.
    next_us: u64,
    /// The root the copy was started on, by its arm's name and its
    /// partition's first LBA, or `None` before one.
    root: Option<(&'static str, u32)>,
    state: State,
}

#[derive(Clone, Copy)]
enum State {
    /// To start at the next pass.
    Start,
    /// Copying: `at` is the next ring offset to copy, `size` the file's.
    Copying { at: u64, size: u64 },
    /// No copy on this root: it has no `/var/log`, or a step failed and was
    /// said. Nothing until the root changes.
    Off,
}

impl LogCopy {
    pub const fn new() -> Self {
        LogCopy { next_us: 0, root: None, state: State::Start }
    }

    /// One pass if the interval has passed, on `mounts[0]`, the root. The
    /// root is looked at after every request, before the interval: an
    /// `unmount`, a `format` and a `mount` of the same partition inside one
    /// interval are each a request, so the unmount's own tick sees no root
    /// and the next one a new start (the review of step 3: looked at only at
    /// a pass, the copy went on appending to a file the format had removed).
    pub fn tick(&mut self, mounts: &mut [Option<vfs::Mount>]) {
        let Some(mount) = mounts.first_mut().and_then(|m| m.as_mut()) else {
            self.root = None;
            return;
        };
        if !mount.fs().is_disk() || mount.refuses_changes() {
            self.root = None;
            return;
        }
        let root = (mount.fs().name(), mount.fs().partition_lba());
        if self.root != Some(root) {
            self.root = Some(root);
            self.state = State::Start;
        }
        let now = crate::syscall4::<{ syscall_abi::MONOTONIC_US }>(0, 0, 0, 0);
        if now < self.next_us {
            return;
        }
        self.next_us = now + INTERVAL_US;
        let fs = mount.fs_mut();
        let boot = crate::syscall4::<{ syscall_abi::BOOT_ID }>(syscall_abi::BOOT_ID_COUNTER, 0, 0, 0);
        let mut buf = [0u8; PATH_MAX];
        let path = boot_path(boot, &mut buf);
        if let State::Start = self.state {
            self.state = match start(fs, boot, path) {
                Ok(true) => State::Copying { at: 0, size: 0 },
                Ok(false) => State::Off,
                Err(step) => {
                    failed(step);
                    State::Off
                }
            };
        }
        if let State::Copying { at, size } = self.state {
            self.state = match copy(fs, path, at, size) {
                Ok((at, size)) => State::Copying { at, size },
                Err(()) => {
                    failed("appending to it");
                    State::Off
                }
            };
        }
    }
}

/// The one line a failed step says.
fn failed(step: &str) {
    crate::con_write_parts(&["fsd: the boot log is not kept on the disk: ", step, " failed\r\n"]);
}

/// `/var/log/boot.<boot>` in `buf`, `boot.none` for [`syscall_abi::BOOT_ID_NONE`].
fn boot_path(boot: u64, buf: &mut [u8; PATH_MAX]) -> &str {
    let mut n = 0;
    for part in [DIR.as_bytes(), b"/", PREFIX] {
        buf[n..n + part.len()].copy_from_slice(part);
        n += part.len();
    }
    if boot == syscall_abi::BOOT_ID_NONE {
        buf[n..n + 4].copy_from_slice(b"none");
        n += 4;
    } else {
        n += crate::proc::u64_decimal(boot, &mut buf[n..]);
    }
    // ASCII by construction.
    core::str::from_utf8(&buf[..n]).unwrap_or(DIR)
}

/// `Ok(false)` when the root has no [`DIR`]; else removes the files past
/// [`KEEP`] and makes `path` empty and root's, `Ok(true)`. `Err` names the
/// step that failed, for the console.
fn start(fs: &mut vfs::Filesystem, boot: u64, path: &str) -> Result<bool, &'static str> {
    match fs.stat(DIR) {
        Ok(st) if st.is_dir => {}
        Ok(_) | Err(Error::NotFound) => return Ok(false),
        Err(_) => return Err("looking for /var/log"),
    }
    // Best effort: an old file that will not go is said, and this boot's
    // log is kept all the same (the review of step 3).
    if boot != syscall_abi::BOOT_ID_NONE && remove_old(fs, boot).is_err() {
        failed("removing the oldest boot files");
    }
    // Root's, whoever the last request was for: each request sets its own.
    fs.set_creator(0, 0);
    fs.write_file(path, &[]).map_err(|_| "making the file")?;
    // A file rewritten keeps its inode's owner on ext2, so a boot.<N> some
    // user made before is made root's here, then 0600.
    match fs.chown(path, Some(0), Some(0)) {
        Ok(()) | Err(Error::Unsupported) => {}
        Err(_) => return Err("making the file root's"),
    }
    match fs.chmod(path, 0o600) {
        Ok(()) | Err(Error::Unsupported) => Ok(true),
        Err(_) => Err("making the file root's alone"),
    }
}

/// Removes every `boot.<M>` in [`DIR`] with `M + KEEP <= boot`, a listing's
/// worth at a time (the listing cannot remove while it walks).
fn remove_old(fs: &mut vfs::Filesystem, boot: u64) -> Result<(), Error> {
    // Each pass removes up to OLD and lists again; a directory with more
    // than that many old files takes more passes, and every pass removes at
    // least one, so this ends.
    const OLD: usize = 16;
    loop {
        let mut old = [0u64; OLD];
        let mut n = 0;
        fs.list_dir(DIR, |name, is_dir| {
            if let (false, Some(m)) = (is_dir, boot_number(name.as_bytes())) {
                if m.saturating_add(KEEP) <= boot {
                    old[n] = m;
                    n += 1;
                    if n == OLD {
                        return ControlFlow::Break(());
                    }
                }
            }
            ControlFlow::Continue(())
        })?;
        if n == 0 {
            return Ok(());
        }
        for &m in &old[..n] {
            let mut buf = [0u8; PATH_MAX];
            fs.rm(boot_path(m, &mut buf))?;
        }
    }
}

/// The `M` of a file named `boot.<M>`, `M` in decimal as [`boot_path`]
/// spells it (digits only, no leading zero), or `None`: `boot.007` is
/// another name, not 7, so a removal never names a file that is not there.
fn boot_number(name: &[u8]) -> Option<u64> {
    let digits = name.strip_prefix(PREFIX)?;
    if digits.is_empty() || digits.len() > 20 || (digits.len() > 1 && digits[0] == b'0') {
        return None;
    }
    let mut m = 0u64;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        m = m.checked_mul(10)?.checked_add((c - b'0') as u64)?;
    }
    Some(m)
}

/// Appends what the ring holds from `at`, up to [`PASS_MAX`], to `path`,
/// whose size is `size`: the next `(at, size)`, or `Err` when a write failed.
fn copy(fs: &mut vfs::Filesystem, path: &str, mut at: u64, mut size: u64) -> Result<(u64, u64), ()> {
    let mut buf = [0u8; syscall_abi::LOG_READ_MAX as usize];
    let mut written = 0;
    let mut marked = false;
    while written < PASS_MAX {
        let piece: &[u8] = match crate::proc::log_read_once(at, &mut buf) {
            Some(Ok(logring::Read::Bytes { n: 0, .. })) => break,
            Some(Ok(logring::Read::Bytes { n, .. })) => {
                at += n as u64;
                &buf[..n]
            }
            // Once per pass: a second is a console outrunning the copy, and
            // the next pass goes on.
            Some(Ok(logring::Read::Overwritten { .. })) if marked => break,
            Some(Ok(logring::Read::Overwritten { next, end })) => {
                // On from MARGIN past the first byte held, not at it: once
                // the ring is full every byte printed overwrites its oldest,
                // so one printed during this marker's write made the next
                // read Overwritten again, and a pass wrote markers alone
                // (the review of step 3; logring::view's SLACK, for an echo).
                let to = next.saturating_add(MARGIN).min(end);
                let mut line = [0u8; logring::view::MARKER_MAX];
                let len = logring::view::overwritten_marker(to - at, &mut line);
                at = to;
                marked = true;
                buf[..len].copy_from_slice(&line[..len]);
                &buf[..len]
            }
            // Busy, or refused: the next pass asks again.
            None | Some(Err(_)) => break,
        };
        fs.write_at(path, size, piece).map_err(|_| ())?;
        size += piece.len() as u64;
        written += piece.len();
    }
    Ok((at, size))
}
