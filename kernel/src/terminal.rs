//! The terminals beside the console (SSH step 7d,
//! `docs/roadmap/roadmap-terminals.md`).
//!
//! Terminal 0 is the console: its keys come from the keyboard devices
//! (`syscall.rs`, `take_one`) and its output goes through the console server.
//! Terminals 1 to [`SESSIONS`] are the SSH server's, one a session: opened by
//! `TERM_OPEN`, fed the client's bytes by `TERM_INPUT`, read by `TERM_READ`.
//! This module holds what such a terminal has that the console does not:
//!
//! - its **opener**, the task that may feed, read, resize, stage onto and
//!   close it, and whose end closes it;
//! - its **root**, the task the next `SPAWN` after `TERM_STAGE` started on
//!   it (the session's shell): the task its keyboard falls back to, as task
//!   0 is the console's, whose end hangs the terminal up;
//! - its **size**, what `CON_INFO` answers on it;
//! - its **output ring**, which `TERM_WRITE` and `PUTC` fill in one order
//!   (decision T1: `PUTC` shares the ring, so a program's bytes are never
//!   split between two paths) and `TERM_READ` drains;
//! - a **root interrupt**: a Ctrl+C or Ctrl+\ that came while the root
//!   waited in a wait the console's boot shell may have interrupted (a
//!   `WAIT`, a message), for that wait to see (`syscall.rs`,
//!   `keyboard_interrupts_wait`).
//!
//! Who owns a terminal's keyboard, its pending kill and each task's terminal
//! are scheduler state and live in `tasks.rs` (`INPUT_OWNERS`,
//! `PENDING_KILLS`, `TERMINAL_OF`); its key queue lives beside the console's
//! in `syscall.rs` (`KBD_QUEUES`). Every table here is read and written under
//! the kernel lock, like every per-task table.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::synccell::SyncCell;
use crate::tasks::{self, NUM_TERMINALS};

/// How many terminals beside the console: the SSH server's sessions.
pub(crate) const SESSIONS: usize = syscall_abi::TERM_SESSIONS as usize;

/// A terminal's output ring, in bytes: enough for a screen of text, so a
/// writer blocks ([`TERM_WRITE`](syscall_abi::TERM_WRITE)'s wait) only when
/// the reader has fallen a screen behind.
const OUT_LEN: usize = 4096;

/// Each terminal's opener, as a packed task identity (`tasks::task_id_of`),
/// `0` when it is closed. Index 0, the console, is never opened.
static OPENERS: [AtomicU64; NUM_TERMINALS] = [const { AtomicU64::new(0) }; NUM_TERMINALS];

/// Each terminal's root, as a packed identity, `0` before the first spawn
/// onto it and after the root's end.
static ROOTS: [AtomicU64; NUM_TERMINALS] = [const { AtomicU64::new(0) }; NUM_TERMINALS];

/// Each terminal's size, `rows << 32 | cols`, set by `TERM_OPEN` and
/// `TERM_RESIZE`.
static SIZES: [AtomicU64; NUM_TERMINALS] = [const { AtomicU64::new(0) }; NUM_TERMINALS];

/// Each terminal's root interrupt (the module doc).
static ROOT_INTERRUPTS: [AtomicBool; NUM_TERMINALS] = [const { AtomicBool::new(false) }; NUM_TERMINALS];

/// One terminal's output: `len` bytes from `head`, wrapping.
struct Output {
    buf: [u8; OUT_LEN],
    head: usize,
    len: usize,
}

static OUTPUTS: SyncCell<[Output; NUM_TERMINALS]> =
    SyncCell::new([const { Output { buf: [0; OUT_LEN], head: 0, len: 0 } }; NUM_TERMINALS]);

fn session(term: usize) -> bool {
    (1..NUM_TERMINALS).contains(&term)
}

/// Opens a closed terminal for task `opener`, `rows` by `cols`: its number,
/// or `None` when every one is open.
pub(crate) fn open(opener: usize, rows: u32, cols: u32) -> Option<usize> {
    let id = tasks::task_id_of(opener)?;
    let term = (1..NUM_TERMINALS).find(|&t| tasks::live_occupant(OPENERS[t].load(Ordering::Relaxed)).is_none())?;
    OPENERS[term].store(id, Ordering::Relaxed);
    ROOTS[term].store(0, Ordering::Relaxed);
    SIZES[term].store(((rows as u64) << 32) | cols as u64, Ordering::Relaxed);
    ROOT_INTERRUPTS[term].store(false, Ordering::Relaxed);
    // SAFETY: the synccell argument, under the kernel lock.
    let out = unsafe { &mut (*OUTPUTS.get())[term] };
    out.head = 0;
    out.len = 0;
    Some(term)
}

/// Whether task `slot` is the opener of `term`, an open session terminal.
pub(crate) fn is_opener(term: usize, slot: usize) -> bool {
    session(term) && tasks::live_occupant(OPENERS[term].load(Ordering::Relaxed)).is_some_and(|t| t.index() == slot)
}

/// The session terminals task `slot` opened, as a bit set (bit `t` for
/// terminal `t`), for its end to close.
pub(crate) fn opened_by(slot: usize) -> u32 {
    let Some(id) = tasks::task_id_of(slot) else {
        return 0;
    };
    (1..NUM_TERMINALS).filter(|&t| OPENERS[t].load(Ordering::Relaxed) == id).fold(0, |set, t| set | 1 << t)
}

/// Closes `term`: no opener, no root, nothing in its output.
pub(crate) fn close(term: usize) {
    OPENERS[term].store(0, Ordering::Relaxed);
    ROOTS[term].store(0, Ordering::Relaxed);
    ROOT_INTERRUPTS[term].store(false, Ordering::Relaxed);
    // SAFETY: as in open.
    let out = unsafe { &mut (*OUTPUTS.get())[term] };
    out.head = 0;
    out.len = 0;
}

/// The live root of `term`, or `None`.
pub(crate) fn root(term: usize) -> Option<usize> {
    if !session(term) {
        return None;
    }
    tasks::live_occupant(ROOTS[term].load(Ordering::Relaxed)).map(|t| t.index())
}

/// Records task `slot` as `term`'s root.
pub(crate) fn set_root(term: usize, slot: usize) {
    ROOTS[term].store(tasks::task_id_of(slot).unwrap_or(0), Ordering::Relaxed);
}

/// Forgets `term`'s root, at its end.
pub(crate) fn clear_root(term: usize) {
    ROOTS[term].store(0, Ordering::Relaxed);
}

/// `term`'s size, `(rows, cols)`.
pub(crate) fn size(term: usize) -> (u64, u64) {
    let v = SIZES[term].load(Ordering::Relaxed);
    (v >> 32, v & 0xffff_ffff)
}

/// Sets `term`'s size.
pub(crate) fn resize(term: usize, rows: u32, cols: u32) {
    SIZES[term].store(((rows as u64) << 32) | cols as u64, Ordering::Relaxed);
}

/// Marks a root interrupt on `term`.
pub(crate) fn set_root_interrupt(term: usize) {
    ROOT_INTERRUPTS[term].store(true, Ordering::Relaxed);
}

/// Takes `term`'s root interrupt: whether one was marked, unmarked now.
pub(crate) fn take_root_interrupt(term: usize) -> bool {
    session(term) && ROOT_INTERRUPTS[term].swap(false, Ordering::Relaxed)
}

/// Forgets a root interrupt on `term` that no wait took: a wait that begins
/// starts with none, as the console's boot shell's does (it reads the
/// devices only from the moment it waits).
pub(crate) fn clear_root_interrupt(term: usize) {
    if session(term) {
        ROOT_INTERRUPTS[term].store(false, Ordering::Relaxed);
    }
}

/// Puts as many of `bytes` as fit into `term`'s output: how many.
pub(crate) fn out_push(term: usize, bytes: &[u8]) -> usize {
    if !session(term) {
        return 0;
    }
    // SAFETY: as in open.
    let out = unsafe { &mut (*OUTPUTS.get())[term] };
    let n = bytes.len().min(OUT_LEN - out.len);
    for &b in &bytes[..n] {
        out.buf[(out.head + out.len) % OUT_LEN] = b;
        out.len += 1;
    }
    n
}

/// Whether `term`'s output has room for a byte.
pub(crate) fn out_has_room(term: usize) -> bool {
    // SAFETY: as in open.
    session(term) && unsafe { (*OUTPUTS.get())[term].len } < OUT_LEN
}

/// Takes up to `dst.len()` bytes of `term`'s output into `dst`: how many.
pub(crate) fn out_take(term: usize, dst: &mut [u8]) -> usize {
    if !session(term) {
        return 0;
    }
    // SAFETY: as in open.
    let out = unsafe { &mut (*OUTPUTS.get())[term] };
    let n = dst.len().min(out.len);
    for d in &mut dst[..n] {
        *d = out.buf[out.head];
        out.head = (out.head + 1) % OUT_LEN;
        out.len -= 1;
    }
    n
}
