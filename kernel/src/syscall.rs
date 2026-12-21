//! The `svc` trap path from EL0 back to EL1: the dispatch table itself.
//! Dropping to EL0 and the tasks that run there now live in `tasks.rs`;
//! this module is just what they call into.
//!
//! Calling convention (chosen to match Linux's, a reasonable default for a
//! "POSIX-ish" OS per this project's stated goals, not because anything
//! here is Linux-ABI-compatible): syscall number in x8, up to 4 arguments
//! in x0-x3, return value in x0. `exceptions.rs`'s slot-8 trampoline is
//! what actually marshals registers into and out of [`dispatch`]'s call
//! signature. See its module doc comment for why that trampoline exists,
//! how it differs from every other vector, and why it grew from 1 argument
//! to 4 for phase 3c's file-I/O syscalls.
//!
//! Syscall numbers and sentinel return values live in the `syscall-abi`
//! crate now, not as local consts here - shared with every userland
//! program (`shell/`) that calls `svc`, so the two sides can't drift
//! silently apart the way hand-duplicated numbers did before. See
//! `syscall-abi/src/lib.rs` for the full list and `docs/processes.md`'s
//! "known rough edges" for why this crate exists.
//!
//! ## Pointer arguments are validated against the caller's own region
//!
//! Several syscalls (`MSG_SEND`/`MSG_RECV`/`MSG_CALL`, `BLOCK_READ`/
//! `BLOCK_WRITE`, `SPAWN_STAGE`) take raw `(pointer, length)` pairs -
//! valid to dereference directly from EL1 because everything is
//! identity-mapped and the kernel's own mappings are identical in
//! every per-task table view. Since the per-task page-tables
//! milestone, every such pair is also checked to fall inside the
//! *calling task's own* region (`in_caller_region` below) - the
//! long-documented "trusted, not validated" gap, closed the moment it
//! stopped being merely theoretical: with the MMU enforcing isolation
//! at EL0, an unvalidated syscall pointer would have been the one
//! remaining way for a task to reach another task's memory (by having
//! the kernel do the touching for it).

use core::sync::atomic::{AtomicU64, Ordering};
use crate::synccell::SyncCell;

use syscall_abi::{FS_ERROR, NO_CHAR, SPAWN_ERROR};

use crate::console;
use crate::exceptions;
use crate::exceptions::Context;
use crate::loader;
use crate::mmu;
use crate::tasks;

/// One independent counter per `tasks.rs` slot, proof (alongside
/// `double`/`print` below) that syscalls arriving from *different*,
/// actually-switching contexts still land in the right dispatch arm with
/// the right per-caller state, not just that the dispatch table has more
/// than one entry. Sized by `NUM_TASKS` like everything else in
/// `tasks.rs` keyed per-slot - grew from 2 to 4 alongside it for dynamic
/// task creation, even though only the original two tasks have ever
/// actually called `report`.
static TASK_REPORTS: [AtomicU64; crate::tasks::NUM_TASKS] =
    [const { AtomicU64::new(0) }; crate::tasks::NUM_TASKS];

/// The raw block device the `BLOCK_*` syscalls operate on - the
/// kernel's entire remaining role in storage since the filesystem
/// moved to userland (the fsd server): hold the device, do raw
/// sectors on request, for exactly one authorized task. `None` is the
/// expected state whenever no disk was discovered this boot.
static BLOCK: SyncCell<Option<crate::block::BlockDevice>> = SyncCell::new(None);

/// Installs the block device the `BLOCK_*` syscalls serve, over any one
/// already there: the boot path installs once, and `MOUNT`'s replace path
/// overwrites on purpose. Nothing about the boot partition is kept with it:
/// `BLOCK_BOOT_START` reads the device's table each time it is asked
/// (since 2026-10-30), so no install, and no write to the table, can leave
/// an answer behind.
pub fn install_block_device(device: crate::block::BlockDevice) {
    unsafe {
        *BLOCK.get() = Some(device);
    }
}

/// Whether a block device is installed - `MOUNT`'s "already" answer on
/// the device level.
pub fn block_device_installed() -> bool {
    unsafe { (*BLOCK.get()).is_some() }
}

/// The network device (`nic.rs`) the `NET_*` syscalls operate on - the kernel's
/// entire remaining role in networking since the protocol stack moved to
/// userland (the netd server): hold the NIC, send/receive raw frames on
/// request, for exactly one authorized task (netd), the `BLOCK_*` -> fsd
/// pattern. `None` whenever no NIC was discovered this boot.
static NET: SyncCell<Option<crate::nic::Nic>> = SyncCell::new(None);

/// Whether a NIC is installed: `main.rs` asks before it brings up a second
/// kind of one.
pub fn net_device_installed() -> bool {
    unsafe { (*NET.get()).is_some() }
}

/// Installs the NIC the `NET_*` syscalls serve: `main.rs`'s `init_net` for
/// virtio-net, or its GENET step after it (`genetnic.rs`).
pub fn install_net_device(device: crate::nic::Nic) {
    unsafe { *NET.get() = Some(device) };
}

/// Whether the calling task may use the `NET_*` syscalls: whoever holds
/// `CAP_NET`, which by the capability policy is the network server alone -
/// the networking analogue of [`block_access_allowed`].
fn net_access_allowed() -> bool {
    tasks::cap_has(tasks::current_task(), tasks::CAP_NET)
}

/// Whether the NIC has a frame waiting (a non-consuming peek) - the tick
/// wake-check calls this to wake a task blocked in `WaitReason::NetInput`.
/// `false` if no NIC is installed. Not gated: it reads no frame data and is
/// only ever reached from the kernel's own wake-check, not a syscall.
pub(crate) fn net_has_frame() -> bool {
    match unsafe { &*NET.get() } {
        // SAFETY: under the kernel lock (lock.rs), as every caller is;
        // has_frame is a read with no side effect on every arm (nic.rs's
        // module doc).
        Some(device) => unsafe { device.has_frame() },
        None => false,
    }
}

/// The GIC INTID the installed NIC's receive interrupt is wired to, or
/// `None` if no NIC was installed this boot - `main.rs` uses it to enable
/// the interrupt at the GIC and register it with the IRQ handler.
pub(crate) fn net_intid() -> Option<u32> {
    unsafe { &*NET.get() }.as_ref().and_then(|device| device.intid())
}

/// Acknowledges the NIC's pending interrupt at the device (from the IRQ
/// handler - see `exceptions::rust_irq_handler`); when the device raises
/// the next one is the arm's (`nic.rs`'s module doc). A no-op if no NIC
/// is installed. Not gated: reached only from the kernel's IRQ handler,
/// never a syscall. What it does under the kernel lock is the arm's:
/// virtio-net reads its interrupt status and writes it back; the GENET
/// masks and clears receive done, reads the mask back, has a `dsb`, counts
/// the interrupt, and prints one line at the first (`genetnic.rs`).
pub(crate) fn net_ack_interrupt() {
    if let Some(device) = unsafe { &mut *NET.get() } {
        // SAFETY: the IRQ path, under the kernel lock (lock.rs); a device
        // in the cell is one `main.rs` initialized before installing it.
        unsafe { device.ack_interrupt() };
    }
}

/// Activates the USB mass-storage device (if any) and installs it as the
/// block device the filesystem server operates on, at boot only
/// (`main.rs::install_boot_disk`). The `MOUNT` syscall's rescan, for a stick
/// passed through after boot on Parallels, has its own replace-capable copy
/// inline, asks no question, and answers only the filesystem server. A no-op if a device is already in the cell.
/// The *filesystem* half of mounting lives in the server (`FSOP_MOUNT`); the
/// kernel only handles the device.
///
/// `accept` is asked once the stick is initialised, before it is installed:
/// whether it is the boot disk (one-disk step 3). `false` refuses it, `true`
/// installs it. The answer says what happened, so the caller can say why
/// nothing was installed.
pub fn try_install_usb_block_device(accept: impl FnOnce(&mut crate::usb_msd::Device) -> bool) -> UsbInstall {
    if block_device_installed() {
        return UsbInstall::Installed;
    }
    if !crate::xhci::storage_present() {
        return UsbInstall::Absent;
    }
    match crate::usb_msd::Device::init() {
        Ok(mut device) => {
            if !accept(&mut device) {
                return UsbInstall::Refused;
            }
            install_block_device(crate::block::BlockDevice::UsbMsd(device));
            console::println!("Ouroboros kernel: usb-msd block device installed");
            UsbInstall::Installed
        }
        Err(e) => {
            console::println!("Ouroboros kernel: usb-msd init failed ({e})");
            UsbInstall::Failed
        }
    }
}

/// What [`try_install_usb_block_device`] did, so its caller can say why a
/// stick was not installed (the review of #287: one "not the boot disk" line
/// had stood for all three).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UsbInstall {
    /// A block device is installed: this stick, or one already there.
    Installed,
    /// The xHCI scan found no storage device.
    Absent,
    /// A stick was there and its initialisation failed.
    Failed,
    /// A stick was initialised and `accept` refused it.
    Refused,
}

/// Whether the calling task may use the `BLOCK_*` syscalls: whoever holds
/// `CAP_BLOCK`, which by the capability policy (`tasks::caps_for_slot`) is
/// the filesystem server alone. This gate is the "supervised" in
/// "supervised EL0 process" - the kernel holds the device, and exactly one
/// task is allowed to ask it to touch the disk. (Was a hardcoded
/// `== FSD_TASK` check; folded into the capability model, equivalent by
/// construction since fsd is the only `CAP_BLOCK` slot.)
fn block_access_allowed() -> bool {
    tasks::cap_has(tasks::current_task(), tasks::CAP_BLOCK)
}

/// Whether the calling task may use [`syscall_abi::CON_WRITE`]/`FB_*`
/// (not `CON_INFO`, open to every task since 2026-10-07):
/// whoever holds `CAP_CON`, which by the capability policy is the console
/// server alone. The console analogue of [`block_access_allowed`] - the
/// kernel owns the console, and exactly one task is allowed to push
/// steady-state output through it (ordinary tasks reach it only via a
/// `DSPOP_WRITE` message to that server; the kernel's own `console::*`
/// stays the emergency/boot path). (Was a hardcoded `== CON_TASK` check.)
fn con_access_allowed() -> bool {
    tasks::cap_has(tasks::current_task(), tasks::CAP_CON)
}

/// The one place a keystroke is consumed, and the one place the keyboard
/// owner rule is enforced: `reader` is the task on whose behalf the poll
/// is made (the caller of a read syscall, the task a wait is polled for,
/// the running foreground task at the tick), and unless it is the
/// current owner (`tasks::input_owner`) the answer is `None` with nothing
/// read. The parameter is required so that a new caller cannot forget
/// the rule (docs/postmortems/unspellable-postmortem.md); before it, of
/// the six callers four re-stated the rule and the two read syscalls did
/// not, so a background poller took the owner's bytes (witnessed
/// 2026-09-19).
///
/// Every byte reaches a reader through [`KBD_QUEUE`] ([`take_one`]), so the
/// queue's key parser sees every byte once, in order, whichever path read it
/// (step 3 of the Ctrl-C plan). When the queue is empty this takes bytes
/// from the devices one at a time until one is there to return, not
/// everything waiting: a byte the queue drops (a cut key's rest) is not
/// mistaken for "nothing typed", and what was typed after the reader's line
/// mostly stays on the line for the next owner. Mostly: the tick and the
/// waits read ahead too, so a Ctrl+C typed ahead of a program, before it
/// sets its mode, is judged under whoever owns the keyboard when it is read.
/// That race is in the nature of type-ahead (Unix has it: the signal goes to
/// the foreground group of the moment the byte arrives), and this narrows
/// it without closing it. A byte's meaning is settled when it is read, under
/// the owner and keyboard mode of that moment, and is not judged again.
pub(crate) fn poll_keyboard_byte(reader: usize) -> Option<u8> {
    if !keyboard_key_waiting(reader) {
        return None;
    }
    queue(tasks::terminal_of(reader)).pop()
}

/// How many bytes one read may take from the devices before it answers
/// nothing: enough to read past the bytes the queue drops (a cut key's rest,
/// which for a long CSI from a host terminal can run past a dozen), a bound
/// because the read runs with interrupts masked.
const READ_DROPPED_MAX: usize = keyseq::QUEUE_LEN;

/// Whether a key is queued for `reader` without taking it, and the one place
/// the keyboard owner rule is enforced for a read: `reader` must own the
/// keyboard and not be marked for the kill. What waits on the devices is read
/// into the queue a byte at a time until one is there, past bytes the queue
/// drops (a cut key's rest), not everything waiting. The boot shell reading
/// its line has nothing to interrupt: its Ctrl+C is a byte the line editor
/// ignores, not a flush that would lose keys typed just before it
/// (test-kbd-mode's `ef` check). [`poll_keyboard_byte`] is this and a pop;
/// `KEY_WAIT_UNTIL` (C's `poll`) is this alone.
pub(crate) fn keyboard_key_waiting(reader: usize) -> bool {
    let term = tasks::terminal_of(reader);
    if reader != tasks::input_owner(term) || tasks::kill_pending_for(reader) {
        return false;
    }
    if term != 0 {
        // A session's keys were judged as TERM_INPUT took them; there is
        // no device to read.
        return !queue(term).is_empty();
    }
    for _ in 0..READ_DROPPED_MAX {
        if !queue(0).is_empty() {
            return true;
        }
        if take_one(false) != Took::Byte {
            return false;
        }
    }
    !queue(0).is_empty()
}

/// `KEY_WAIT_UNTIL`'s answer for `task` with deadline `until_us`, the same at
/// the call and at every wake-check: `Some(1)` when a key is waiting,
/// `Some(0)` once the deadline is reached, `None` to keep waiting.
pub(crate) fn key_wait_answer(task: usize, until_us: u64) -> Option<u64> {
    if keyboard_key_waiting(task) {
        Some(1)
    } else if crate::timer::monotonic_us() >= until_us {
        Some(0)
    } else {
        None
    }
}

/// The next byte from a keyboard device, and where it came from: the
/// byte-stream console first, then the USB keyboard's queue, except inside
/// a USB key, whose rest is taken from the USB keyboard before the console
/// is looked at again. A report's bytes wait whole in `xhci`'s `pending`,
/// so a USB key is read whole and no serial byte lands inside it (the
/// hazard the review of #229 found); its last byte is marked, so a USB key
/// is never left open waiting for more, the Escape key's bare `ESC`
/// included.
fn keyboard_device_byte() -> Option<(u8, keyseq::Source)> {
    // SAFETY: as in poll_keyboard_byte.
    let now = crate::exceptions::ticks();
    let usb_first = queue(0).inside_usb_key(now);
    let serial_only = queue(0).inside_serial_key(now);
    if serial_only {
        // A serial key still arriving (a host terminal's burst): its rest
        // comes from the serial line, and a USB byte read now would land
        // inside it, so the USB keyboard waits, at most the bare-ESC
        // interval (the fifth high review of #238).
        return console::read_byte().map(|byte| (byte, keyseq::Source::Serial));
    }
    if usb_first {
        if let Some((byte, last)) = crate::xhci::poll_key() {
            return Some((byte, keyseq::Source::Usb { last }));
        }
    }
    if let Some(byte) = console::read_byte() {
        return Some((byte, keyseq::Source::Serial));
    }
    if usb_first {
        // Polled just above, and it had nothing.
        return None;
    }
    crate::xhci::poll_key().map(|(byte, last)| (byte, keyseq::Source::Usb { last }))
}

/// What [`take_one`] did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Took {
    /// The devices had nothing.
    Nothing,
    /// A byte was read and given to the queue (which may have dropped it, as
    /// a cut key's rest or for want of room).
    Byte,
    /// An interrupt the kernel acted on (a kill or a detach); the queue was
    /// flushed.
    Interrupted,
    /// The boot shell's interrupt, for its waits; the queue was flushed.
    BootInterrupt,
}

/// The one step every keyboard read is made of: a byte from the devices,
/// judged ([`tasks::interrupt_key_check`]) and given to the queue. An
/// interrupt the kernel acts on FLUSHES the queue (`keyseq::KeyQueue::flush`):
/// what was typed before it is what the user just interrupted, and handing
/// a typed `rm foo` and Enter to the shell after the kill would run it (Unix
/// flushes pending input on an interrupt the same way). The boot shell's
/// Ctrl+C or Ctrl+\ is an interrupt only when `boot_waits` (the reader is
/// one of its waits); otherwise it is queued as a byte. The caller has
/// checked the reader owns the keyboard.
fn take_one(boot_waits: bool) -> Took {
    let Some((byte, from)) = keyboard_device_byte() else {
        return Took::Nothing;
    };
    // The devices are the console's, terminal 0.
    match tasks::interrupt_key_check(0, byte) {
        tasks::KeyVerdict::Byte => {}
        tasks::KeyVerdict::Consumed => {
            queue(0).flush(Some(byte));
            return Took::Interrupted;
        }
        tasks::KeyVerdict::BootInterrupt if boot_waits => {
            queue(0).flush(Some(byte));
            return Took::BootInterrupt;
        }
        tasks::KeyVerdict::BootInterrupt => {}
    }
    queue(0).push(byte, from, crate::exceptions::ticks());
    Took::Byte
}

/// Reads ahead for the keyboard owner, for the paths that look at the
/// keyboard without a reader waiting on it: the tick, for an owner that is
/// not blocked in a read, and the waits for a child's exit and for a message
/// ([`keyboard_interrupts_wait`]). Every byte waiting on the devices is read
/// (up to [`READ_AHEAD_MAX`]), so a Ctrl+C behind type-ahead is still found
/// at once, and each other byte is kept in [`KBD_QUEUE`] for the owner's next
/// read; until 2026-10-07 these paths read one byte and threw it away. It
/// runs with interrupts masked, where a device that never said "empty" would
/// hold the core, hence the bound. Returns `true` when it read the boot
/// shell's interrupt ([`Took::BootInterrupt`]), and stops there, so the keys
/// typed after it stay on the devices.
pub(crate) fn read_keyboard_ahead(reader: usize) -> bool {
    let term = tasks::terminal_of(reader);
    if term != 0 || reader != tasks::input_owner(term) || tasks::kill_pending_for(reader) {
        // A session's keys are judged as TERM_INPUT takes them: nothing to
        // read ahead.
        return false;
    }
    for _ in 0..READ_AHEAD_MAX {
        match take_one(true) {
            Took::Byte => {}
            Took::Nothing | Took::Interrupted => return false,
            Took::BootInterrupt => return true,
        }
    }
    false
}

/// The most bytes one read-ahead or flush takes from the devices; they hold
/// far fewer (one USB report, up to 24 bytes, or one serial byte).
const READ_AHEAD_MAX: usize = keyseq::QUEUE_LEN;

/// How many empty reads in a row end a flush ([`keyboard_flush_input`]).
const FLUSH_EMPTY_MAX: usize = 8;

/// For a task blocked waiting on a child's exit or on a message: whether a
/// key typed now interrupts that wait. It reads ahead for the waiter, so
/// the wait throws no typed byte away; only the boot shell's Ctrl+C or
/// Ctrl+\ interrupts, decided as it is read ([`take_one`]). On a session's
/// terminal the same key was decided as `TERM_INPUT` took it, while its root
/// was in such a wait ([`term_input`]), and marked for the wait to take.
pub(crate) fn keyboard_interrupts_wait(waiter: usize) -> bool {
    let term = tasks::terminal_of(waiter);
    if term == 0 {
        return read_keyboard_ahead(waiter);
    }
    waiter == tasks::input_owner(term) && !tasks::kill_pending_for(waiter) && crate::terminal::take_root_interrupt(term)
}

/// `TERM_INPUT`'s work: offers `bytes`, typed on session terminal `term`,
/// to its key queue, each judged as the console's [`take_one`] judges a
/// device's byte, and answers how many it took. It stops at the first byte
/// the queue has no room for, which the caller keeps. A Ctrl+C or Ctrl+\
/// the kernel acts on flushes the queue, as on the console; one for the
/// terminal's root while it waits where the boot shell's would interrupt
/// the wait ([`tasks::in_interruptible_wait`]) flushes it and marks the
/// interrupt for that wait, and otherwise is a byte for the root's line
/// editor, as the boot shell's is. With no root (none spawned yet, or it
/// ended) nothing reads the queue, so the bytes are taken and dropped.
fn term_input(term: usize, bytes: &[u8]) -> usize {
    let Some(root) = crate::terminal::root(term) else {
        return bytes.len();
    };
    let now = crate::exceptions::ticks();
    // `queue(term)` afresh at each use, never held across
    // `interrupt_key_check`, whose detach trims the same queue (the review
    // of step 7f: two live `&mut`).
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        match tasks::interrupt_key_check(term, byte) {
            tasks::KeyVerdict::Consumed => queue(term).flush(Some(byte)),
            tasks::KeyVerdict::BootInterrupt if tasks::in_interruptible_wait(root) => {
                queue(term).flush(Some(byte));
                crate::terminal::set_root_interrupt(term);
            }
            tasks::KeyVerdict::Byte | tasks::KeyVerdict::BootInterrupt => {
                if queue(term).room() == 0 {
                    // Full: an interrupt key further on is still judged,
                    // as the console's tick judges every byte the devices
                    // give it. What lies before it is dropped, as the
                    // console drops a byte past a full queue; an interrupt
                    // empties the queue anyway. With none, the rest waits
                    // for room, held by the caller (the review of step 7f:
                    // past 64 bytes of type-ahead Ctrl-C did nothing).
                    match bytes[i..].iter().position(|&b| b == tasks::KEY_INTERRUPT || b == tasks::KEY_QUIT) {
                        Some(p) if p > 0 => {
                            i += p;
                            continue;
                        }
                        _ => break,
                    }
                }
                queue(term).push(byte, keyseq::Source::Serial, now);
            }
        }
        i += 1;
    }
    i
}

/// A session terminal closed: its queue emptied, for the next to open it.
pub(crate) fn keyboard_terminal_closed(term: usize) {
    queue(term).flush(None);
}

/// The keyboard passed to another task (a death, or `fg`): if the task that
/// held it had read part of a key, the rest is not handed on, so the next
/// owner never reads `[A` as text (decision E3 of the Ctrl-C plan: complete
/// keys typed ahead stay). A detach needs no call: it is an interrupt, and
/// its flush already emptied the queue.
pub(crate) fn keyboard_owner_changed(term: usize) {
    queue(term).trim_cut_key(crate::exceptions::ticks());
}

/// `KBD_MODE`'s flush (`KBD_FLUSH`, what `tcsetattr`'s `TCSAFLUSH` asks
/// for): what waits on the devices is read, through the parser, and then the
/// queue is emptied, for `reader`, the keyboard owner (anyone else gets
/// nothing, as with every read). It reads past a `None`, every read its bound
/// allows: the USB keyboard answers `None` for an event that is not a key (a
/// release, a port change) with presses still behind it (the second high
/// review of #238). The bound, [`READ_AHEAD_MAX`] reads with interrupts
/// masked, means a burst of more than that many bytes can outlast the
/// flush. An interrupt among the bytes read still acts, with the flush every
/// interrupt gets: a Ctrl+\ typed before the flush is not lost with the
/// type-ahead.
pub(crate) fn keyboard_flush_input(reader: usize) {
    let term = tasks::terminal_of(reader);
    if reader != tasks::input_owner(term) || tasks::kill_pending_for(reader) {
        return;
    }
    if term != 0 {
        queue(term).flush(None);
        return;
    }
    // Stops after FLUSH_EMPTY_MAX reads in a row that found nothing: enough
    // to pass the non-key events the USB keyboard answers `None` for, without
    // making all READ_AHEAD_MAX reads, masked, when nothing was typed.
    let mut empty = 0;
    for _ in 0..READ_AHEAD_MAX {
        match take_one(true) {
            Took::Nothing => {
                empty += 1;
                if empty == FLUSH_EMPTY_MAX {
                    break;
                }
            }
            Took::Byte => empty = 0,
            Took::Interrupted | Took::BootInterrupt => return,
        }
    }
    queue(0).flush(None);
}

/// How long a USB key whose rest has not come is held open before the queue
/// gives up on it: a second, far past any real read of `xhci`'s `pending`,
/// where a USB key's rest always waits whole, so only a keyboard gone
/// mid-report (unplugged, reset) ever reaches it (the fourth high review of
/// #238: with no bound such a key held the queue open for good).
const USB_ALONE_TICKS: u64 = 50;

/// How long a bare `ESC` waits alone before the queue counts it as a
/// complete key (decision E2 of the Ctrl-C plan): more than 2 ticks, so at
/// least 40 ms and under 60 (ticks are whole; `keyseq::KeyQueue`). A
/// sequence's bytes arrive together (a USB report, a host terminal's burst),
/// a person's next key much later; one tick is too short, since a
/// terminal's `ESC [` can be read either side of a tick.
const ESC_ALONE_TICKS: u64 = 2;

/// Keyboard bytes read ahead, oldest first, for whoever owns the keyboard
/// when they are read; every byte a reader gets passes through it. The queue
/// itself is `keyseq::KeyQueue`, host-tested there: one parser that knows
/// where each key starts, whole keys kept, a cut key trimmed on a change of
/// owner, one flush, and a bare `ESC` complete after [`ESC_ALONE_TICKS`].
/// One a terminal since SSH step 7d: the console's, fed from the devices by
/// [`take_one`], and each session's, fed by `TERM_INPUT` ([`term_input`]),
/// so one session's half key never sits in front of another's.
static KBD_QUEUES: crate::synccell::SyncCell<[keyseq::KeyQueue; tasks::NUM_TERMINALS]> = crate::synccell::SyncCell::new(
    [const { keyseq::KeyQueue::new(ESC_ALONE_TICKS, USB_ALONE_TICKS) }; tasks::NUM_TERMINALS],
);

/// Terminal `term`'s key queue.
fn queue(term: usize) -> &'static mut keyseq::KeyQueue {
    // SAFETY: the synccell argument, under the kernel lock; each caller
    // uses the reference within one syscall or tick, and none holds two.
    unsafe { &mut (*KBD_QUEUES.get())[term] }
}


/// Size cap for a userland `(pointer, length)` argument pair.
const MAX_USER_LEN: u64 = 512;

/// Whether `[ptr, ptr+len)` (or the single byte at `ptr`, for a
/// zero-length pair) falls entirely inside the *calling task's own*
/// mapped region - real validation since the per-task page-tables
/// milestone, not just a sanity bound. Without it, a task could
/// launder access to memory its own tables deny it *through* the
/// kernel's copies (a `msg_send` sourced from another task's region,
/// a `block_write` into one, ...) - the MMU would enforce isolation at
/// EL0 while every syscall quietly bypassed it. Every legitimate
/// caller's buffers (stack, locals, `.rodata` literals) live inside
/// its own loaded region, so nothing real is refused.
fn in_caller_region(ptr: u64, len: u64) -> bool {
    let (base, size) = tasks::task_region(tasks::current_task());
    if size == 0 {
        return false;
    }
    ptr >= base && ptr.saturating_add(len.max(1)) <= base + size
}

fn valid_user_range(ptr: u64, len: u64) -> bool {
    ptr != 0 && len != 0 && len <= MAX_USER_LEN && in_caller_region(ptr, len)
}

/// The message syscalls' own bound - messages grew past
/// [`MAX_USER_LEN`] when the filesystem protocol's payloads moved
/// inline (`syscall_abi::MSG_MAX_LEN`, 768), so they can't share the
/// 512-byte check the sector buffers still use. Same caller-region
/// containment as [`valid_user_range`].
fn valid_msg_range(ptr: u64, len: u64) -> bool {
    ptr != 0 && len != 0 && len <= syscall_abi::MSG_MAX_LEN && in_caller_region(ptr, len)
}

/// A **staging** call's own bound, for the same reason as
/// [`valid_msg_range`]: each of `ARGS_STAGE`/`CWD_STAGE`/`NS_SET`/`ENV_STAGE`
/// publishes its own maximum in `syscall-abi` and has a staging buffer sized to
/// it, so the blanket [`MAX_USER_LEN`] is the wrong question to ask them.
///
/// This exists because asking the wrong one was a real, silent bug. All four
/// used to call [`valid_user_range`] first and then check their own size, and
/// for three of them that was merely redundant: `ARGV_MAX` is 512, `CWD_MAX`
/// 128, `NS_MAX` 256, all at or under the blanket cap. `ENV_MAX` is 2048, so
/// its own check was DEAD above 512 and the documented limit was fiction: an
/// environment blob over 512 bytes was refused, and because the environment
/// travels as ONE blob the child inherited nothing rather than a truncated set.
/// The shell discarded the return value, so it was invisible too. Found by a
/// review of the syscall-table documentation, 2026-09-22.
///
/// `max` is the caller's own constant, so the refusal now means what the ABI
/// says it means. Containment in the caller's region is unchanged and is the
/// check that actually matters for safety; `max` only bounds the copy into a
/// buffer already sized for it.
fn valid_stage_range(ptr: u64, len: u64, max: usize) -> bool {
    ptr != 0 && len != 0 && len <= max as u64 && in_caller_region(ptr, len)
}

/// A **read** of one per-task store (`GET_ARG`, `GET_ENV`, `GET_CWD`,
/// `GET_NS`, and `TASK_NAME`, which reads another task's `argv[0]` from its
/// argv store): copies `entry` to the caller's out buffer `(ptr, cap)` and
/// returns the entry's true length, or `None` for a buffer that is not the
/// caller's. The one place those five reads bound and write their copy, so an
/// arm cannot pair a checked range with a different write.
///
/// The copy is `min(entry, cap)` bytes, and containment in the caller's region
/// is checked over exactly those bytes, the check that carries the safety. A
/// capacity larger than the entry is not an error, however large: an input is
/// still refused when too long (the staging calls above), but an output buffer
/// with room to spare only has bytes the kernel never writes.
///
/// Until 2026-10-06 the reads used [`valid_user_range`], so `GET_ENV` refused a
/// buffer the size of the environment it reads, and a refusal came back as
/// `NO_ARG`, which reads as "no such entry": libc's crt0 carried a copy of
/// `MAX_USER_LEN` to stay under it. Found by the reviews of #221 and #222.
fn copy_out(ptr: u64, cap: u64, entry: &[u8]) -> Option<u64> {
    let n = (entry.len() as u64).min(cap);
    // A zero-length copy still needs a pointer that is the caller's (the
    // region check takes one byte for it), so garbage is refused alike.
    if ptr == 0 || cap == 0 || !in_caller_region(ptr, n) {
        return None;
    }
    // SAFETY: [ptr, ptr + n) lies inside the calling task's own region,
    // checked just above; n is at most entry.len().
    let dst = unsafe { core::slice::from_raw_parts_mut(ptr as *mut u8, n as usize) };
    dst.copy_from_slice(&entry[..n as usize]);
    Some(entry.len() as u64)
}

/// The whole program file, staged before `SPAWN` parses it, sized by the
/// ABI's constant (1 MiB since 2026-10-16). A fixed EL1 static, not a heap
/// allocation: `alloc` is unavailable this deep into boot (see `loader.rs`'s
/// own reasoning for why it's fine on the *boot-services* side but not
/// here), and this matches this project's established "fixed static buffer,
/// no heap" pattern for every other runtime buffer. Zeroed, so it is RAM
/// only: the PE image's `.data` carries no bytes for it.
const SPAWN_STAGING_SIZE: usize = syscall_abi::SPAWN_STAGING_SIZE;

/// The file bound must not refuse what the image bound accepts: a
/// program's file is at most about its loaded image, since its segments sit
/// in the file at their image offsets and the rest is headers (a large
/// `.bss` makes the file smaller, never larger). So a buffer of at least
/// [`loader::image_max`] refuses only a file carrying more than its slack
/// (about 60 KiB at 1 MiB) outside its image. At 128 KiB the file bound
/// was the one that refused first, at about an eighth of the image room
/// (`/bin/CPP` at 107,648 bytes, 2026-10-16).
const _: () = assert!(
    SPAWN_STAGING_SIZE as u64 >= loader::image_max(),
    "the spawn staging buffer is smaller than the image a program may occupy"
);

static SPAWN_STAGING: SyncCell<[u8; SPAWN_STAGING_SIZE]> = SyncCell::new([0; SPAWN_STAGING_SIZE]);

/// Staging buffer for a spawn's argv blob (`ARGS_STAGE` writes it here; the
/// next `SPAWN` copies `arg2` bytes of it into the new task's per-slot argv
/// store). Small - `ARGV_MAX` (512), bounded by the shell's input line.
const ARGS_STAGING_SIZE: usize = syscall_abi::ARGV_MAX as usize;
static ARGS_STAGING: SyncCell<[u8; ARGS_STAGING_SIZE]> = SyncCell::new([0; ARGS_STAGING_SIZE]);

/// Staging buffer for a spawn's working directory (`CWD_STAGE` writes it
/// here; the next `SPAWN` copies `arg3` bytes into the child's per-slot cwd).
const CWD_STAGING_SIZE: usize = syscall_abi::CWD_MAX as usize;
static CWD_STAGING: SyncCell<[u8; CWD_STAGING_SIZE]> = SyncCell::new([0; CWD_STAGING_SIZE]);

/// Staging buffer for a spawn's **environment** blob (`ENV_STAGE` writes it
/// here). Unlike argv/cwd, `SPAWN`'s four args are already full, so the env
/// isn't passed a length by `SPAWN` - instead `ENV_STAGE` latches the length
/// in [`PENDING_ENV_LEN`], and the next `SPAWN` consumes and clears it.
const ENV_STAGING_SIZE: usize = syscall_abi::ENV_MAX as usize;
static ENV_STAGING: SyncCell<[u8; ENV_STAGING_SIZE]> = SyncCell::new([0; ENV_STAGING_SIZE]);
/// Length of the env blob staged for the *next* `SPAWN` (`0` = none). Set by
/// `ENV_STAGE`, consumed and reset to `0` by the next `SPAWN` - a single-slot
/// latch. Part of the staging [`SPAWN_STAGER`] owns: cleared with every
/// release, so a stager that ends leaves no environment for the next one.
static PENDING_ENV_LEN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
/// How much of each buffer the OWNER staged, so a `SPAWN` can hand its
/// child only that: the end of the owner's last `SPAWN_STAGE` chunk (each
/// starting where the one before ended, so every byte below it is the
/// owner's), the
/// `ARGS_STAGE` length and the `CWD_STAGE` length. `SPAWN`'s own lengths
/// are the caller's word and were the only bound until 2026-10-11: a new
/// owner that staged one chunk and asked for a 512-byte argv got the
/// previous stager's argv bytes (the high review of #268). Cleared with
/// every release, like the env latch.
static STAGED_IMAGE_END: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static STAGED_ARGV_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static STAGED_CWD_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
/// The terminal `TERM_STAGE` named for the next `SPAWN` (`0` = none: the
/// child takes its spawner's). Part of the staging, cleared with every
/// release like the latches above.
static STAGED_TERM: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The owner of the spawn staging ([`SPAWN_STAGING`], [`ARGS_STAGING`],
/// [`CWD_STAGING`], [`ENV_STAGING`] and [`PENDING_ENV_LEN`]): the packed
/// task identity (`tasks::task_id_of`) of the task whose staging is in
/// progress, or `0` for none (`0` names slot 0 and no generation, so it is
/// no live identity). The buffers are filled over many syscalls, one chunk
/// each, and until 2026-10-11 belonged to no task, so two tasks spawning
/// at once interleaved their chunks and one started the other's image; a
/// stager blocked in `fsd` between chunks made that possible on one core,
/// and a second core made it likelier (found building multi-core step
/// 4(d)). The first staging call a task makes claims the staging
/// ([`claim_staging`]); every staging call and `SPAWN` from another task is
/// `SPAWN_ERR_STAGING_BUSY` until the owner's `SPAWN`, whatever its outcome,
/// or the owner's end ([`release_staging_of`], from `tasks::end_task`)
/// releases it. An owner that is no longer a live task is no owner, by
/// `tasks::live_occupant`: so a teardown that missed the release heals at
/// the next claim rather than holding every spawn for the rest of the boot.
/// Read and written under the kernel lock, like every per-task table.
static SPAWN_STAGER: AtomicU64 = AtomicU64::new(0);

/// The staging as the calling task finds it: the one reading of
/// [`SPAWN_STAGER`] that [`claim_staging`] and [`spawn_owner_check`] both
/// act on, so the liveness rule (a dead owner is no owner) is written once.
enum Staging {
    /// The caller holds it.
    Mine,
    /// Another live task holds it.
    Held,
    /// Nobody does: never claimed, released, or claimed by a task since
    /// gone. The mark and latches are cleared on the way, so the next owner
    /// starts clean.
    Free,
}

fn staging_state() -> Staging {
    let held = SPAWN_STAGER.load(Ordering::Relaxed);
    if held != 0 && tasks::task_id_of(tasks::current_task()) == Some(held) {
        return Staging::Mine;
    }
    if held != 0 && tasks::live_occupant(held).is_some() {
        return Staging::Held;
    }
    release_staging();
    Staging::Free
}

/// Claim the staging for the calling task: `Ok` when it is free or already
/// the caller's; `Err(SPAWN_ERR_STAGING_BUSY)` while another live task holds
/// it. Every staging arm calls this first, before it copies a byte, so a
/// refused call stages nothing.
fn claim_staging() -> Result<(), u64> {
    claim_from(staging_state())
}

/// [`claim_staging`] from a state the caller already read, so a staging arm
/// that must act on the state before claiming (`SPAWN_STAGE`'s order check)
/// reads it once.
fn claim_from(state: Staging) -> Result<(), u64> {
    match state {
        Staging::Mine => Ok(()),
        Staging::Held => Err(syscall_abi::SPAWN_ERR_STAGING_BUSY),
        Staging::Free => {
            let Some(me) = tasks::task_id_of(tasks::current_task()) else {
                // The running task always has an identity; refuse rather
                // than hand the staging to "nobody" if that ever changes.
                return Err(SPAWN_ERROR);
            };
            SPAWN_STAGER.store(me, Ordering::Relaxed);
            Ok(())
        }
    }
}

/// Whether the calling task may `SPAWN` what is staged: `Ok` when it is the
/// owner; `Err(SPAWN_ERR_STAGING_BUSY)` while another live task holds the
/// staging; `Err(SPAWN_ERROR)` when nobody does (the caller staged nothing,
/// so there is no program of its own to start).
fn spawn_owner_check() -> Result<(), u64> {
    match staging_state() {
        Staging::Mine => Ok(()),
        Staging::Held => Err(syscall_abi::SPAWN_ERR_STAGING_BUSY),
        Staging::Free => Err(SPAWN_ERROR),
    }
}

/// The staging is nobody's: the owner mark and every latch cleared. The
/// buffers' bytes are left as they are, which is safe only because `SPAWN`
/// hands a child no more than the latches say its owner staged
/// ([`STAGED_IMAGE_END`], [`STAGED_ARGV_LEN`], [`STAGED_CWD_LEN`],
/// [`PENDING_ENV_LEN`]); the bytes beyond are the previous stager's.
fn release_staging() {
    SPAWN_STAGER.store(0, Ordering::Relaxed);
    PENDING_ENV_LEN.store(0, Ordering::Relaxed);
    STAGED_IMAGE_END.store(0, Ordering::Relaxed);
    STAGED_ARGV_LEN.store(0, Ordering::Relaxed);
    STAGED_CWD_LEN.store(0, Ordering::Relaxed);
    STAGED_TERM.store(0, Ordering::Relaxed);
}

/// Release the staging if task `slot` holds it: the owner's end, called by
/// `tasks::end_task` for every exit, kill and doom, so a stager that dies
/// mid-spawn does not hold the staging until a claim notices it is gone.
/// Compared by slot, since the teardown may have reset the identity by the
/// time it runs.
pub(crate) fn release_staging_of(slot: usize) {
    let held = SPAWN_STAGER.load(Ordering::Relaxed);
    if held != 0 && syscall_abi::task_id_slot(held) as usize == slot {
        release_staging();
    }
}

/// Upper bound for a namespace blob (matches the per-task store), used to bound
/// the `NS_SET` copy. A task's namespace is set directly by `NS_SET` and a
/// child inherits its parent's at spawn (no staging buffer needed).
const NS_MAX_SIZE: usize = syscall_abi::NS_MAX as usize;

/// Number of arguments in an `ARGS_STAGE` blob (`[argc: u32 LE]` header).
fn argv_count(blob: &[u8]) -> u64 {
    if blob.len() < 4 {
        return 0;
    }
    u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as u64
}

/// The bytes of argument `index` within an `ARGS_STAGE` blob (`[len: u32 LE]
/// [bytes]` per arg after the header), or `None` if out of range / malformed.
fn argv_get(blob: &[u8], index: usize) -> Option<&[u8]> {
    let argc = argv_count(blob) as usize;
    if index >= argc {
        return None;
    }
    let mut off = 4usize;
    for k in 0..=index {
        if off + 4 > blob.len() {
            return None;
        }
        let len = u32::from_le_bytes([blob[off], blob[off + 1], blob[off + 2], blob[off + 3]]) as usize;
        off += 4;
        if off + len > blob.len() {
            return None;
        }
        if k == index {
            return Some(&blob[off..off + len]);
        }
        off += len;
    }
    None
}

/// Read and clear the env-staging latch ([`PENDING_ENV_LEN`]) - the length of
/// the env blob `ENV_STAGE` staged for the next spawn, or `0` if none. Reset to
/// `0` so each spawn consumes it exactly once.
fn pending_env_len() -> usize {
    PENDING_ENV_LEN.swap(0, core::sync::atomic::Ordering::Relaxed)
}

/// `syscall_abi::SPAWN`'s real work: parse+relocate the program image
/// previously fed into [`SPAWN_STAGING`] chunk by chunk (the
/// `SPAWN_STAGE` syscall - the kernel contains no filesystem to read a
/// path with anymore, so the caller reads the file via the filesystem
/// server and stages it here first), into a freshly allocated region
/// (`tasks::allocate_runtime_region`, `loader::elf_region_size`/
/// `populate_region` - the same ELF-loading core `loader.rs`'s
/// boot-time path uses, just with a different memory source), add a
/// new task for it (`tasks::spawn`), and make its region
/// EL0-accessible (`mmu::rebuild_with_el0_regions`). Failures return
/// `SPAWN_ERR_TOO_LARGE`/`SPAWN_ERR_BAD_ELF`/`SPAWN_ERR_NO_MEMORY`/
/// `SPAWN_ERR_NO_FREE_SLOT` - the collapsed [`SPAWN_ERROR`] is only
/// the dispatch arm's argument-validation fallback. Nothing
/// already-running is touched until the very last step, so there's no
/// partial state to unwind - and a failure *after*
/// `allocate_runtime_region` (a bad ELF, no free slot) gives the
/// memory back via `tasks::free_runtime_region`, to the pool, in any
/// order.
fn spawn_staged(total_len: u64, stdout_target: u64, argv_len: u64, cwd_len: u64) -> u64 {
    // Consume the env latch up front so *any* outcome of this spawn (success or
    // an early failure) clears it - a failed spawn must not leak its staged env
    // onto the next one.
    let staged_env_len = pending_env_len();
    let staged_image_end = STAGED_IMAGE_END.load(Ordering::Relaxed);
    let staged_argv_len = STAGED_ARGV_LEN.load(Ordering::Relaxed);
    let staged_cwd_len = STAGED_CWD_LEN.load(Ordering::Relaxed);
    let staged_term = STAGED_TERM.load(Ordering::Relaxed);
    let staging = unsafe { &mut *SPAWN_STAGING.get() };
    let size = total_len as usize;
    // A program bigger than the staging buffer can't have been staged
    // in the first place (SPAWN_STAGE bounds every chunk), and an
    // empty one isn't a program - refused outright, matching the old
    // path-reading implementation's own refusal.
    if size == 0 || size > staging.len() {
        return syscall_abi::SPAWN_ERR_TOO_LARGE;
    }
    // A total past what this owner staged would start the previous
    // stager's bytes: a bad argument, not a program.
    if size > staged_image_end {
        return SPAWN_ERROR;
    }
    // The stdout target, checked before anything is allocated so a refusal
    // unwinds nothing. The console is always accepted: every task reaches it
    // statically, and on a boot with no console server a program's console
    // writes fall back to PUTC (the second review of #279 found it refused).
    // Any other target must be a live task, else TASK_ERR_NO_SUCH_TASK: a
    // pipeline whose consumer already exited (a bad pattern to `grep`, say),
    // which the shell tears down as it did when its DELEGATE found the stage
    // gone, and which keeps a child from being handed its own slot as its
    // stdout (the third review of #279: a dead slot is the lowest free one).
    // And one the child can be granted: the spawner, which `spawn` grants
    // every child, or a task the spawner may grant a right to (`may_grant`,
    // DELEGATE's own rule), else MSG_ERR_DENIED, rather than a stdout whose
    // every write would be dropped with no word (the review of #279).
    let spawner = tasks::current_task();
    let stdout_task = if stdout_target == syscall_abi::CON_TASK {
        None
    } else {
        let Some(t) = usize::try_from(stdout_target).ok().and_then(tasks::live_index) else {
            return syscall_abi::TASK_ERR_NO_SUCH_TASK;
        };
        if t.index() != spawner && !tasks::may_grant(spawner, t.index()) {
            return syscall_abi::MSG_ERR_DENIED;
        }
        Some(t)
    };
    let program = &staging[..size];

    let (header, phdrs, region_size) = match loader::elf_region_size(program) {
        Ok(result) => result,
        // A well-formed program whose image plus heap and stack would not
        // fit one 2MB region slot: its own code, so a spawner can tell
        // "shrink the static data" from the staging bound's "shrink the
        // file" above. The ceiling itself is HEAP_INFO_IMAGE_MAX.
        Err(loader::LoaderError::RegionTooLarge(_)) => return syscall_abi::SPAWN_ERR_IMAGE_TOO_LARGE,
        Err(_) => return syscall_abi::SPAWN_ERR_BAD_ELF,
    };
    // Every region in use: refused, nothing loaded (the pool, `tasks.rs`).
    let Some(region_base) = tasks::allocate_runtime_region(region_size) else {
        return syscall_abi::SPAWN_ERR_NO_MEMORY;
    };
    // SAFETY: `region_base` was just handed out by
    // `allocate_runtime_region`, fresh and at least `region_size` bytes -
    // the same size `elf_region_size` computed for this exact program.
    let loaded = match unsafe { loader::populate_region(program, &header, phdrs.as_slice(), region_base, region_size) } {
        Ok(loaded) => loaded,
        Err(_) => {
            tasks::free_runtime_region(region_base, region_size);
            return syscall_abi::SPAWN_ERR_BAD_ELF;
        }
    };

    let context = loaded.initial_context();
    match tasks::spawn(context, loaded.region()) {
        Ok(slot) => {
            // Record where this program's output should go (the console by
            // default; the shell for a pipe/redirect). See STDOUT_TARGET.
            tasks::set_stdout_target(slot, stdout_target);
            // And the right to send there, in the same step and under the
            // check above, so a program never runs without the right to reach
            // its stdout. It used to be a DELEGATE the shell made after
            // spawning every stage of a pipeline, and a stage that wrote
            // before it was refused, which `ulib::pipe_out` retried for 150
            // ticks and then dropped: one core and four spinning stages made
            // the shell slow enough to lose a line every time (2026-10-12).
            // Granted only where the child does not already reach the target
            // (the console statically, its spawner from `spawn`), so the
            // grant is there for a pipeline's sibling link alone.
            if let Some(t) = stdout_task {
                if !tasks::may_send(slot, t.index()) {
                    tasks::set_delegate(slot, t.index());
                }
            }
            // Attach the argv blob staged via ARGS_STAGE (arg2 = its length;
            // 0 = no args). The child reads it via GET_ARGC/GET_ARG. Bounded
            // by what this owner staged, so a length past it cannot hand
            // the child the previous stager's bytes.
            let argv_len = (argv_len as usize).min(staged_argv_len);
            if argv_len > 0 {
                let staged = unsafe { &*ARGS_STAGING.get() };
                tasks::set_argv(slot, &staged[..argv_len]);
            }
            // Attach the working directory staged via CWD_STAGE (arg3 = its
            // length; 0 = none). The child reads it via GET_CWD.
            let cwd_len = (cwd_len as usize).min(staged_cwd_len);
            if cwd_len > 0 {
                let staged = unsafe { &*CWD_STAGING.get() };
                tasks::set_cwd(slot, &staged[..cwd_len]);
            }
            // Attach the environment latched by ENV_STAGE (its length isn't a
            // SPAWN arg - the four are full - so it rode PENDING_ENV_LEN,
            // captured into `staged_env_len` at the top). The child reads it via
            // GET_ENVC/GET_ENV.
            let env_len = staged_env_len.min(ENV_STAGING_SIZE);
            if env_len > 0 {
                let staged = unsafe { &*ENV_STAGING.get() };
                tasks::set_env(slot, &staged[..env_len]);
            }
            // A child inherits its parent's (the spawning task's) namespace -
            // Plan 9 semantics. Copying it here means `bind` in the shell is
            // seen by every command it spawns, and the child reads it via
            // GET_NS. An empty parent namespace copies as empty (the default).
            tasks::set_namespace(slot, tasks::namespace(tasks::current_task()));
            // A child also inherits its parent's user identity (uid/gid) - a
            // command runs as whoever started it. Unlike the staged attributes
            // above, identity is carried, not chosen per-spawn.
            tasks::inherit_id(slot, tasks::current_task());
            // Its identity, for SPAWNED_ID, before it can run and end.
            tasks::record_spawned(tasks::current_task(), slot);
            // A terminal TERM_STAGE named: the child starts there as its
            // root, owning its keyboard (tasks::attach_root), before it can
            // run. The stager is checked again, since a terminal can close
            // between the TERM_STAGE and the SPAWN; a closed one leaves the
            // child on its spawner's, as with no TERM_STAGE.
            if staged_term != 0
                && crate::terminal::is_opener(staged_term, tasks::current_task())
                && crate::terminal::root(staged_term).is_none()
            {
                tasks::attach_root(slot, staged_term);
            }
            // SAFETY: called from an SVC handler with interrupts masked
            // throughout - single-core, so nothing else can observe the
            // table set mid-rebuild.
            unsafe { mmu::rebuild_with_el0_regions(tasks::el0_regions()) };
            // The new task's slot index, not a bare 0 - the caller
            // needs it to wait on, send to, or kill what it just
            // started (the shell's pipeline flow does all three).
            slot as u64
        }
        Err(_) => {
            tasks::free_runtime_region(region_base, region_size);
            syscall_abi::SPAWN_ERR_NO_FREE_SLOT
        }
    }
}

/// Called from the exception vector's SVC trampoline (`exceptions.rs`)
/// with the syscall number (from x8) and up to 4 arguments (from x0-x3),
/// running at EL1 with the kernel's own stack and every privilege EL0
/// lacks - the entire reason this indirection exists. Its return value
/// becomes EL0's new x0 after `eret`.
///
/// Sixteen syscalls now (`shell_input`, a seventeenth by original
/// numbering, was removed - see below).
/// `double`/`print` were deliberately chained by the original single-task
/// demo (double's return value fed straight into print's argument) to
/// prove a return value survives the trampoline intact; `report` is what
/// `tasks.rs`'s original two demo tasks called, each with its own task ID
/// as `arg0` (task 1 has since become a plain idle loop that calls
/// nothing - see `tasks.rs`). `try_read_char`/`putc` are the real
/// input/output primitives userland programs are built on - task 0 is now
/// a real loaded program (`loader.rs`/`shell/`) that calls these directly
/// and does its own line editing in its own code, which is what made
/// `shell_input` (previously: hand these bytes to the kernel's own
/// EL1-resident line editor in a now-deleted `shell.rs`) unnecessary.
/// Deliberately left a gap at number 5 rather than renumbering `putc`'s
/// neighbors - a stable ABI matters more than a dense one, and this is
/// exactly the kind of churn the `syscall-abi` crate (see this module's
/// doc comment) now exists to prevent from drifting silently between the
/// kernel and userland sides. `get_ticks` (6) is the
/// first syscall added for phase 2 (commands) - the shell's `uptime`
/// builtin needs *some* real kernel state to report, now that it can't
/// just read `exceptions.rs`'s statics directly the way kernel-resident
/// code used to. `fs_list_dir`/`fs_read_file` (7/8) are phase 3c's - the
/// first syscalls needing more than one argument, which is why `dispatch`
/// grew from 1 argument to 4 (see this module's doc comment and
/// `exceptions.rs`'s). `fs_mkdir`/`fs_rmdir` (9/10) are the first write
/// support this kernel has ever exposed to userland - see
/// `fat32.rs`/`virtio_blk.rs` for the on-disk write path underneath them.
/// `fs_touch`/`fs_rm` (11/12) round out phase 5's file create/delete,
/// reusing the same on-disk write primitives `fs_mkdir`/`fs_rmdir` do.
/// `fs_write_file` (13) is the first syscall able to give a file more
/// than zero bytes - without it, `fs_touch` was the only way to create
/// one, and it only ever produces empty files. `fs_mv` (14) renames or
/// moves a file or directory, reusing its existing cluster chain rather
/// than reading and rewriting its content. `read_char` (15) is
/// `try_read_char`'s blocking counterpart - the first syscall able to
/// suspend its own caller and switch to a different task mid-dispatch
/// (`tasks::block_current_and_switch`), which is why `dispatch` grew a
/// 6th parameter, the calling task's own trap frame (see
/// `exceptions.rs`'s "3:" SVC path). `spawn` (16) is the first syscall
/// able to add a *new* task rather than act on an existing one - see
/// `spawn_program`'s own doc comment for the real work involved.
/// Match arms below use the `syscall_abi` constants rather than bare
/// numbers, so this table and the userland caller can never silently
/// disagree about what number means what.
///
/// `frame` (`x5`, per AAPCS64 - `number`/`arg0..arg3` already fill
/// `x0..x4`) is the calling task's full trap frame, the same pointer
/// `rust_irq_handler` already gets via `mov x0, sp`; `exceptions.rs`'s
/// "3:" SVC path passes it the identical way (`mov x5, sp` right before
/// this call). Unused by every syscall today - a plain non-blocking
/// dispatch table doesn't need it - but real blocking syscalls do: a
/// syscall that has nothing to return yet can hand `frame` to
/// `tasks::block_current_and_switch` to suspend the caller and switch to
/// another task mid-syscall, instead of spinning inside the handler with
/// interrupts masked (see that function's own doc comment for why this
/// is the only safe way to block on this kernel).
pub extern "C" fn dispatch(number: u64, arg0: u64, arg1: u64, arg2: u64, arg3: u64, frame: *mut Context) -> u64 {
    // The kernel lock around the whole syscall (lock.rs): released before
    // the trampoline's eret, whichever task that resumes.
    crate::lock::acquire();
    // A task another core asked to end makes no syscall (step 4(d)): it is
    // ended here, and the task that replaced it resumes with its own x0,
    // the contract every switching arm keeps (see exit_current_and_switch).
    // SAFETY: `frame` is this syscall's live trap frame.
    let result = if unsafe { tasks::end_if_doomed(frame) } {
        // SAFETY: as above; the frame now holds the next task.
        unsafe { (*frame).gpr[0] }
    } else {
        dispatch_locked(number, arg0, arg1, arg2, arg3, frame)
    };
    tasks::kick_idle_cores();
    crate::lock::release();
    result
}

fn dispatch_locked(number: u64, arg0: u64, arg1: u64, arg2: u64, arg3: u64, frame: *mut Context) -> u64 {
    match number {
        syscall_abi::PRINT => {
            console::println!("Ouroboros kernel: syscall from EL0: print(arg0={arg0:#x})");
            0
        }
        syscall_abi::DOUBLE => {
            let result = arg0.wrapping_mul(2);
            console::println!("Ouroboros kernel: syscall from EL0: double(arg0={arg0:#x}) = {result:#x}");
            result
        }
        syscall_abi::REPORT => {
            let task_id = arg0 as usize;
            match TASK_REPORTS.get(task_id) {
                Some(counter) => {
                    let count = counter.fetch_add(1, Ordering::Relaxed) + 1;
                    console::println!("Ouroboros kernel: task {task_id} report #{count}");
                    0
                }
                // Not an `fs_*` syscall - u64::MAX here just means "bad
                // task ID", reusing the same bit pattern as FS_ERROR
                // without borrowing its name for an unrelated failure.
                None => u64::MAX,
            }
        }
        // Only the keyboard owner's reads consume keystrokes: the poll
        // answers None for anyone else without touching the input (see
        // poll_keyboard_byte), so a non-owner gets NO_CHAR here, or blocks
        // below until ownership reaches it (an FG, or the revert on the
        // owner's death).
        syscall_abi::TRY_READ_CHAR => match poll_keyboard_byte(tasks::current_task()) {
            Some(byte) => byte as u64,
            None => NO_CHAR,
        },
        // Blocks instead of returning NO_CHAR: if nothing's waiting yet,
        // suspends this task and switches to another runnable one - see
        // tasks::block_current_and_switch's own doc comment for why this
        // is safe on real hardware where a task-side `wfe` isn't. `frame`
        // is what makes that possible; every other arm above ignores it.
        syscall_abi::READ_CHAR => match poll_keyboard_byte(tasks::current_task()) {
            Some(byte) => byte as u64,
            None => unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::Keyboard) },
        },
        syscall_abi::SLEEP_UNTIL => {
            // arg0 = the deadline, on MONOTONIC_US's clock. See the ABI doc.
            if crate::timer::monotonic_us() >= arg0 {
                0
            } else {
                unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::Sleep { until_us: arg0 }) }
            }
        }
        syscall_abi::KEY_WAIT_UNTIL => match key_wait_answer(tasks::current_task(), arg0) {
            // arg0 = the deadline, on MONOTONIC_US's clock. See the ABI doc.
            Some(answer) => answer,
            None => unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::KeyWait { until_us: arg0 }) },
        },
        syscall_abi::PUTC => {
            // On a session's terminal, into its output with TERM_WRITE's
            // bytes, in one order (decision T1); waiting for room keeps
            // the byte.
            let term = tasks::terminal_of(tasks::current_task());
            if term == 0 {
                console::putc(arg0 as u8);
                0
            } else if crate::terminal::out_push(term, &[arg0 as u8]) == 1 {
                0
            } else {
                unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::TermPutc { byte: arg0 as u8 }) }
            }
        }
        syscall_abi::TERMINAL => tasks::terminal_of(tasks::current_task()) as u64,
        syscall_abi::TERM_WRITE => {
            let term = tasks::terminal_of(tasks::current_task());
            if term == 0 {
                return syscall_abi::TERM_ERR_CONSOLE;
            }
            if arg1 == 0 {
                return 0;
            }
            let len = arg1.min(MAX_USER_LEN);
            if !valid_user_range(arg0, len) {
                return syscall_abi::TERM_ERR;
            }
            // SAFETY: range checked in the caller's own region just above.
            let bytes = unsafe { core::slice::from_raw_parts(arg0 as *const u8, len as usize) };
            match crate::terminal::out_push(term, bytes) {
                0 => unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::TermWrite) },
                n => n as u64,
            }
        }
        syscall_abi::TERM_OPEN => {
            if !tasks::cap_has(tasks::current_task(), tasks::CAP_TERM) {
                return syscall_abi::TERM_ERR;
            }
            match crate::terminal::open(tasks::current_task(), arg0 as u32, arg1 as u32) {
                Some(term) => term as u64,
                None => syscall_abi::TERM_ERR_NONE_FREE,
            }
        }
        syscall_abi::TERM_INPUT => {
            let term = arg0 as usize;
            if !crate::terminal::is_opener(term, tasks::current_task()) {
                return syscall_abi::TERM_ERR;
            }
            if arg2 == 0 {
                return 0;
            }
            let len = arg2.min(MAX_USER_LEN);
            if !valid_user_range(arg1, len) {
                return syscall_abi::TERM_ERR;
            }
            // SAFETY: as in TERM_WRITE.
            let bytes = unsafe { core::slice::from_raw_parts(arg1 as *const u8, len as usize) };
            term_input(term, bytes) as u64
        }
        syscall_abi::TERM_READ => {
            let term = arg0 as usize;
            if !crate::terminal::is_opener(term, tasks::current_task()) {
                return syscall_abi::TERM_ERR;
            }
            if arg2 == 0 {
                return 0;
            }
            let len = arg2.min(MAX_USER_LEN);
            if !valid_user_range(arg1, len) {
                return syscall_abi::TERM_ERR;
            }
            // SAFETY: as in TERM_WRITE; the caller's own memory, written.
            let dst = unsafe { core::slice::from_raw_parts_mut(arg1 as *mut u8, len as usize) };
            crate::terminal::out_take(term, dst) as u64
        }
        syscall_abi::TERM_RESIZE => {
            let term = arg0 as usize;
            if !crate::terminal::is_opener(term, tasks::current_task()) {
                return syscall_abi::TERM_ERR;
            }
            crate::terminal::resize(term, arg1 as u32, arg2 as u32);
            0
        }
        syscall_abi::TERM_CLOSE => {
            let term = arg0 as usize;
            if !crate::terminal::is_opener(term, tasks::current_task()) {
                return syscall_abi::TERM_ERR;
            }
            tasks::close_terminal(term, tasks::current_task());
            // SAFETY: as after every teardown, under the kernel lock.
            unsafe { mmu::rebuild_with_el0_regions(tasks::el0_regions()) };
            0
        }
        syscall_abi::TERM_STAGE => {
            let term = arg0 as usize;
            if !crate::terminal::is_opener(term, tasks::current_task()) || crate::terminal::root(term).is_some() {
                return syscall_abi::TERM_ERR;
            }
            if let Err(code) = claim_staging() {
                return code;
            }
            STAGED_TERM.store(term, Ordering::Relaxed);
            0
        }
        syscall_abi::CON_WRITE => {
            // The console server's byte-stream backend: write a batch of
            // bytes to the kernel's console in one syscall (vs one PUTC
            // per byte). Gated to CON_TASK, and the buffer must lie in
            // the server's own region - same trust model as BLOCK_READ's
            // sector buffer.
            if !con_access_allowed() || !valid_user_range(arg0, arg1) {
                return syscall_abi::FS_ERROR;
            }
            // SAFETY: pointer/length sanity-checked in the caller's own
            // region just above.
            let bytes = unsafe { core::slice::from_raw_parts(arg0 as *const u8, arg1 as usize) };
            console::write_bytes(bytes);
            0
        }
        syscall_abi::CON_INFO => {
            // Lets the console server discover its backend (byte-stream vs
            // framebuffer) and the framebuffer's cell grid at startup, and
            // any program read the screen size (DevTools's editor note,
            // item 3). Open to every task since 2026-10-07: it reads three
            // numbers fixed at boot and grants nothing; drawing (FB_*) and
            // CON_WRITE stay gated to the console server.
            // A session's terminal answers its own: a byte stream, the
            // size its client gave (TERM_OPEN, TERM_RESIZE).
            let term = tasks::terminal_of(tasks::current_task());
            if term != 0 {
                let (rows, cols) = crate::terminal::size(term);
                return match arg0 {
                    syscall_abi::CON_INFO_KIND => syscall_abi::CON_KIND_BYTESTREAM,
                    syscall_abi::CON_INFO_COLS => cols,
                    syscall_abi::CON_INFO_ROWS => rows,
                    _ => 0,
                };
            }
            match arg0 {
                syscall_abi::CON_INFO_KIND => {
                    if crate::fbdev::is_present() {
                        syscall_abi::CON_KIND_FRAMEBUFFER
                    } else {
                        syscall_abi::CON_KIND_BYTESTREAM
                    }
                }
                syscall_abi::CON_INFO_COLS => crate::fbdev::cols() as u64,
                syscall_abi::CON_INFO_ROWS => crate::fbdev::rows() as u64,
                _ => 0,
            }
        }
        syscall_abi::FB_BLIT => {
            // Plot arg1 glyph bitmaps (arg0, in the server's region) at
            // cells (arg2.., arg3). Gated + buffer-validated like BLOCK_*.
            let count = arg1 as usize;
            let bytes = count * crate::fbdev::GLYPH_BYTES;
            if !con_access_allowed() || !valid_user_range(arg0, bytes as u64) {
                return syscall_abi::FS_ERROR;
            }
            // SAFETY: pointer/length validated in the caller's own region.
            let glyphs = unsafe { core::slice::from_raw_parts(arg0 as *const u8, bytes) };
            crate::fbdev::blit_glyphs(glyphs, count, arg2 as usize, arg3 as usize);
            0
        }
        syscall_abi::FB_SCROLL => {
            if !con_access_allowed() {
                return syscall_abi::FS_ERROR;
            }
            crate::fbdev::scroll(arg0 as usize);
            0
        }
        syscall_abi::FB_CLEAR => {
            if !con_access_allowed() {
                return syscall_abi::FS_ERROR;
            }
            crate::fbdev::clear();
            0
        }
        syscall_abi::FB_CURSOR => {
            // The console server's cursor: the one cell drawn inverted, or
            // none (a cell past the screen, FB_CURSOR_NONE).
            if !con_access_allowed() {
                return syscall_abi::FS_ERROR;
            }
            crate::fbdev::set_cursor(arg0, arg1);
            0
        }
        syscall_abi::GET_TICKS => exceptions::ticks(),
        // Microseconds since boot: see timer::monotonic_us.
        syscall_abi::MONOTONIC_US => crate::timer::monotonic_us(),
        syscall_abi::SPAWN => {
            // Only the staging's owner may start what is staged, and the
            // staging is released whatever the outcome: a success, a
            // refusal, and the total of 0 a stager gives up with (refused as
            // SPAWN_ERR_TOO_LARGE by spawn_staged, as it always was).
            // The record of the caller's last child goes first: a SPAWN the
            // owner check refuses started nothing either, and SPAWNED_ID
            // must not still name the child before it (the review of #543).
            tasks::forget_spawned(tasks::current_task());
            if let Err(code) = spawn_owner_check() {
                return code;
            }
            let result = spawn_staged(arg0, arg1, arg2, arg3);
            release_staging();
            result
        }
        syscall_abi::SPAWNED_ID => tasks::spawned_id(tasks::current_task()),
        syscall_abi::CWD_STAGE => {
            // arg0 = cwd pointer, arg1 = length. Copies the working-directory
            // string into the staging buffer for the next SPAWN (arg3).
            if !valid_stage_range(arg0, arg1, CWD_STAGING_SIZE) {
                return SPAWN_ERROR;
            }
            if let Err(code) = claim_staging() {
                return code;
            }
            let len = arg1 as usize;
            let staging = unsafe { &mut *CWD_STAGING.get() };
            // SAFETY: range sanity-checked above, same trust model as every
            // other userland pointer argument.
            let path = unsafe { core::slice::from_raw_parts(arg0 as *const u8, len) };
            staging[..len].copy_from_slice(path);
            STAGED_CWD_LEN.store(len, Ordering::Relaxed);
            0
        }
        syscall_abi::GET_CWD => {
            // arg0 = out pointer, arg1 = out capacity. Copies up to capacity
            // bytes of the current task's cwd, returns its true length.
            copy_out(arg0, arg1, tasks::cwd_path(tasks::current_task())).unwrap_or(0)
        }
        syscall_abi::NS_SET => {
            // arg0 = namespace-blob pointer, arg1 = length. Sets the calling
            // task's own namespace directly; children inherit it at SPAWN.
            // A length of 0 empties it, the pointer unread: without this a
            // task could remove bindings but never its last one (the shell's
            // `unmount` dropping its only `mount <n>` binding, 2026-10-05).
            if arg1 == 0 {
                tasks::set_namespace(tasks::current_task(), &[]);
                return 0;
            }
            if !valid_stage_range(arg0, arg1, NS_MAX_SIZE) {
                return SPAWN_ERROR;
            }
            let len = arg1 as usize;
            // SAFETY: range sanity-checked above, same trust model as every
            // other userland pointer argument.
            let blob = unsafe { core::slice::from_raw_parts(arg0 as *const u8, len) };
            tasks::set_namespace(tasks::current_task(), blob);
            0
        }
        syscall_abi::GET_NS => {
            // arg0 = out pointer, arg1 = out capacity. Copies up to capacity
            // bytes of the current task's namespace, returns its true length.
            copy_out(arg0, arg1, tasks::namespace(tasks::current_task())).unwrap_or(0)
        }
        syscall_abi::ARGS_STAGE => {
            // arg0 = blob pointer, arg1 = blob length. Copies the whole argv
            // blob into the staging buffer (a single call - the blob is small,
            // bounded by ARGV_MAX). The next SPAWN copies arg2 bytes of it into
            // the new task's argv store.
            if !valid_stage_range(arg0, arg1, ARGS_STAGING_SIZE) {
                return SPAWN_ERROR;
            }
            if let Err(code) = claim_staging() {
                return code;
            }
            let len = arg1 as usize;
            let staging = unsafe { &mut *ARGS_STAGING.get() };
            // SAFETY: range sanity-checked above, same trust model as every
            // other userland pointer argument.
            let blob = unsafe { core::slice::from_raw_parts(arg0 as *const u8, len) };
            staging[..len].copy_from_slice(blob);
            STAGED_ARGV_LEN.store(len, Ordering::Relaxed);
            0
        }
        syscall_abi::GET_ARGC => argv_count(tasks::argv_blob(tasks::current_task())),
        syscall_abi::GET_ARG => {
            // arg0 = index, arg1 = out pointer, arg2 = out capacity. Copies up
            // to capacity bytes of argument `index`, returns its true length,
            // or NO_ARG if out of range or the buffer is not the caller's.
            let blob = tasks::argv_blob(tasks::current_task());
            argv_get(blob, arg0 as usize)
                .and_then(|bytes| copy_out(arg1, arg2, bytes))
                .unwrap_or(syscall_abi::NO_ARG)
        }
        syscall_abi::ENV_STAGE => {
            // arg0 = blob pointer, arg1 = blob length. Copies the env blob into
            // the env staging buffer and latches its length for the next SPAWN
            // (SPAWN's four args are full, so unlike argv there's no length arg).
            if !valid_stage_range(arg0, arg1, ENV_STAGING_SIZE) {
                return SPAWN_ERROR;
            }
            if let Err(code) = claim_staging() {
                return code;
            }
            let len = arg1 as usize;
            let staging = unsafe { &mut *ENV_STAGING.get() };
            // SAFETY: range sanity-checked above, same trust model as ARGS_STAGE.
            let blob = unsafe { core::slice::from_raw_parts(arg0 as *const u8, len) };
            staging[..len].copy_from_slice(blob);
            PENDING_ENV_LEN.store(len, core::sync::atomic::Ordering::Relaxed);
            0
        }
        syscall_abi::GET_ENVC => argv_count(tasks::env_blob(tasks::current_task())),
        syscall_abi::GET_ENV => {
            // arg0 = index, arg1 = out pointer, arg2 = out capacity. Same shape
            // as GET_ARG (the env blob reuses the argv encoding), returning the
            // index-th NAME=VALUE string or NO_ARG if out of range or the
            // buffer is not the caller's.
            let blob = tasks::env_blob(tasks::current_task());
            argv_get(blob, arg0 as usize)
                .and_then(|bytes| copy_out(arg1, arg2, bytes))
                .unwrap_or(syscall_abi::NO_ARG)
        }
        syscall_abi::STDOUT_TARGET => tasks::stdout_target_of(tasks::current_task()),
        syscall_abi::SELF => tasks::current_task() as u64,
        syscall_abi::SET_ID => {
            // Root (uid 0) may drop to any identity; a non-root task may only
            // RESTORE to its saved identity (POSIX saved-set-uid) - the shell
            // uses this to log a user in (root drops) and out (restore to root
            // to re-prompt). Anything else is refused: no escalation, and a
            // user's spawned children can't restore to root because their saved
            // identity is their own (see tasks::inherit_id).
            //
            // arg2/arg3 carry the supplementary group list, so identity and
            // membership change together. TWO permission rules, and combining
            // the call must not combine the gates: the identity half is the rule
            // above; the group half is ROOT ONLY (membership is a permission
            // grant, so a task that could add its own groups could hand itself
            // any group-readable file). A non-root caller may pass only an EMPTY
            // list - dropping memberships only removes privilege, which is what
            // logout does. Every pre-existing caller passes 0/0 and so clears
            // them, which is the right default: an identity change carrying a
            // stale group list is a privilege leak.
            let cur = tasks::current_task();
            let new = ((arg1 as u32 as u64) << 32) | (arg0 as u32 as u64);
            let is_root = tasks::uid_of(cur) == 0;
            if !is_root && new != tasks::saved_id_of(cur) {
                return syscall_abi::SET_ID_DENIED;
            }
            let n = (arg3 as usize).min(syscall_abi::MAX_SUPP_GROUPS);
            if !is_root && n > 0 {
                return syscall_abi::SET_ID_DENIED;
            }
            let mut gids = [0u32; syscall_abi::MAX_SUPP_GROUPS];
            if n > 0 {
                let bytes = (n * core::mem::size_of::<u32>()) as u64;
                if !valid_user_range(arg2, bytes) {
                    return syscall_abi::SET_ID_DENIED;
                }
                for (i, g) in gids.iter_mut().enumerate().take(n) {
                    // Read bytewise: nothing guarantees userland aligned the array.
                    let mut b = [0u8; 4];
                    for (k, byte) in b.iter_mut().enumerate() {
                        // SAFETY: range validated above.
                        *byte = unsafe { core::ptr::read((arg2 as *const u8).add(i * 4 + k)) };
                    }
                    *g = u32::from_le_bytes(b);
                }
            }
            tasks::set_groups(cur, &gids[..n]);
            tasks::apply_id(cur, new);
            0
        }
        syscall_abi::GET_GROUPS => {
            // arg0 = task index, arg1 = out pointer, arg2 = capacity in gids.
            // Ungated like GET_ID - membership isn't secret, and fsd needs the
            // sender's list on every permission check. A dead slot reports no
            // identity (see GET_ID), so it reports no groups either.
            let Some(t) = tasks::live_index(arg0 as usize) else {
                return syscall_abi::GET_ID_ERR;
            };
            let t = t.index();
            let cap = (arg2 as usize).min(syscall_abi::MAX_SUPP_GROUPS);
            let bytes = (cap * core::mem::size_of::<u32>()) as u64;
            if cap > 0 && !valid_user_range(arg1, bytes) {
                return syscall_abi::GET_ID_ERR;
            }
            let mut gids = [0u32; syscall_abi::MAX_SUPP_GROUPS];
            let total = tasks::groups_of(t, &mut gids[..cap]);
            for (i, g) in gids.iter().enumerate().take(cap.min(total)) {
                let b = g.to_le_bytes();
                for (k, byte) in b.iter().enumerate() {
                    // SAFETY: range validated above.
                    unsafe { core::ptr::write((arg1 as *mut u8).add(i * 4 + k), *byte) };
                }
            }
            total as u64
        }
        syscall_abi::GET_ID => {
            // arg0 = task index -> its packed (gid << 32) | uid. Identity isn't
            // secret (uid/gid aren't credentials), so any task may read any
            // slot's - `ps` shows owners, `fsd` checks the sender's later.
            // A DEAD slot must not report an identity. `reset_id` stores 0
            // (root) into a slot on task death, so a server that authorizes on
            // GET_ID of the message sender would read a caller who sent a
            // request and then exited as ROOT - send it, exit, be authorized.
            // Report unavailable and let the caller fail closed.
            match tasks::live_index(arg0 as usize) {
                Some(t) => tasks::id_of(t.index()),
                None => syscall_abi::GET_ID_ERR,
            }
        }
        syscall_abi::SENDER_ID => {
            // No arguments: the credential of whoever sent the message this
            // task last received, captured by the kernel at SEND time. See the
            // ABI doc and tasks::SENDER_CREDS for why GET_ID(sender) is the
            // wrong question for a server that is authorizing a request.
            tasks::sender_id_of(tasks::current_task()).unwrap_or(syscall_abi::GET_ID_ERR)
        }
        syscall_abi::SENDER_TASK => {
            // No arguments: the packed slot+generation of whoever sent the
            // message this task last received, captured with SENDER_ID's
            // credential at send time. The bare slot MSG_RECV reports is a
            // position; this is the occupant.
            tasks::sender_task_of(tasks::current_task()).unwrap_or(syscall_abi::GET_ID_ERR)
        }
        syscall_abi::TASK_IDENTITY => {
            // arg0 = task index: that slot's current occupant's packed identity
            // (zombies included), or GET_ID_ERR. Read-only, like TASK_STATE.
            tasks::task_id_of(arg0 as usize).unwrap_or(syscall_abi::GET_ID_ERR)
        }
        syscall_abi::SENDER_GROUPS => {
            // arg0 = out pointer, arg1 = capacity in gids - GET_GROUPS' shape,
            // against the captured credential rather than the live slot.
            let cap = (arg1 as usize).min(syscall_abi::MAX_SUPP_GROUPS);
            let bytes = (cap * core::mem::size_of::<u32>()) as u64;
            if cap > 0 && !valid_user_range(arg0, bytes) {
                return syscall_abi::GET_ID_ERR;
            }
            let mut gids = [0u32; syscall_abi::MAX_SUPP_GROUPS];
            let Some(total) = tasks::sender_groups_of(tasks::current_task(), &mut gids[..cap]) else {
                return syscall_abi::GET_ID_ERR;
            };
            for (i, g) in gids.iter().enumerate().take(cap.min(total)) {
                let b = g.to_le_bytes();
                for (k, byte) in b.iter().enumerate() {
                    // SAFETY: range validated above.
                    unsafe { core::ptr::write((arg0 as *mut u8).add(i * 4 + k), *byte) };
                }
            }
            total as u64
        }
        syscall_abi::RANDOM => {
            // arg0 = out pointer, arg1 = out capacity. Fills the caller's
            // buffer from the kernel's generator (random.rs) and answers the
            // count, or RANDOM_UNAVAILABLE where it is not seeded, which is the
            // ordinary case on some machines rather than an error (the ABI doc).
            // Any task may ask: an answer reveals nothing of the next one.
            if !valid_user_range(arg0, arg1) {
                return syscall_abi::RANDOM_UNAVAILABLE;
            }
            // SAFETY: out range validated above (at most MAX_USER_LEN bytes).
            let out = unsafe { core::slice::from_raw_parts_mut(arg0 as *mut u8, arg1 as usize) };
            match crate::random::fill(out) {
                Some(n) => n as u64,
                None => syscall_abi::RANDOM_UNAVAILABLE,
            }
        }
        syscall_abi::KBD_MODE => {
            // arg0 = mode, with KBD_FLUSH optionally OR'd in; the caller's
            // own mode only. See the ABI doc.
            let me = tasks::current_task();
            let raw = match arg0 & !syscall_abi::KBD_FLUSH {
                syscall_abi::KBD_COOKED => Some(false),
                syscall_abi::KBD_RAW => Some(true),
                syscall_abi::KBD_QUERY => None,
                _ => return syscall_abi::KBD_MODE_BAD,
            };
            // The flush first, under the mode the keys were typed in, then
            // the change, as POSIX has TCSAFLUSH: a Ctrl+C typed as a key
            // in raw mode and still on the line must not kill the program
            // that is restoring cooked mode (the review of #238).
            if arg0 & syscall_abi::KBD_FLUSH != 0 {
                keyboard_flush_input(me);
            }
            if let Some(raw) = raw {
                tasks::set_kbd_raw(me, raw);
            }
            if tasks::kbd_raw(me) {
                syscall_abi::KBD_RAW
            } else {
                syscall_abi::KBD_COOKED
            }
        }
        syscall_abi::BOOT_ID => {
            // arg0 = selector; for BOOT_ID_ENTROPY, arg1 = out pointer and
            // arg2 = capacity. See the ABI doc for what each selector answers.
            let id = crate::bootid::get();
            match arg0 {
                syscall_abi::BOOT_ID_COUNTER => id.counter.unwrap_or(syscall_abi::BOOT_ID_NONE),
                syscall_abi::BOOT_ID_STORES => id.stores,
                syscall_abi::BOOT_ID_ENTROPY_LEN => id.entropy_len as u64,
                syscall_abi::BOOT_ID_ENTROPY => {
                    // The network server alone: these bytes feed every session
                    // key it derives this boot, so a reader anywhere else would
                    // hold part of the secret behind them.
                    if !tasks::cap_has(tasks::current_task(), tasks::CAP_NET) {
                        return syscall_abi::BOOT_ID_NONE;
                    }
                    if id.entropy_len == 0 {
                        return 0;
                    }
                    // Only the bytes written are validated, not the whole
                    // capacity: a large buffer is not a mistake (review of #163).
                    if arg2 < id.entropy_len as u64 || !valid_user_range(arg1, id.entropy_len as u64) {
                        return syscall_abi::BOOT_ID_BAD_BUFFER;
                    }
                    // SAFETY: out range validated above.
                    let out = unsafe { core::slice::from_raw_parts_mut(arg1 as *mut u8, id.entropy_len) };
                    out.copy_from_slice(&id.entropy[..id.entropy_len]);
                    id.entropy_len as u64
                }
                _ => syscall_abi::BOOT_ID_NONE,
            }
        }
        syscall_abi::HEAP_INFO => {
            let (base, size) = tasks::task_region(tasks::current_task());
            let (heap_base, heap_size) = loader::heap_area(base, size);
            let (stack_base, stack_size) = loader::stack_area(base, size);
            match arg0 {
                syscall_abi::HEAP_INFO_BASE => heap_base,
                syscall_abi::HEAP_INFO_SIZE => heap_size,
                syscall_abi::HEAP_INFO_STACK_BASE => stack_base,
                syscall_abi::HEAP_INFO_STACK_SIZE => stack_size,
                syscall_abi::HEAP_INFO_IMAGE_MAX => loader::image_max(),
                _ => 0,
            }
        }
        syscall_abi::SPAWN_STAGE => {
            // arg0 = offset into the staging buffer, arg1 = chunk
            // pointer, arg2 = chunk length. Bounded by both the
            // ordinary per-syscall cap and the staging buffer itself.
            if !valid_user_range(arg1, arg2) {
                return SPAWN_ERROR;
            }
            let staging = unsafe { &mut *SPAWN_STAGING.get() };
            let offset = arg0 as usize;
            let len = arg2 as usize;
            let Some(end) = offset.checked_add(len) else { return SPAWN_ERROR };
            if end > staging.len() {
                return SPAWN_ERROR;
            }
            // In order: a chunk starts at 0 or where this owner's last one
            // ended, so STAGED_IMAGE_END is a prefix the owner wrote whole.
            // It was a high-water mark until 2026-10-16, and one chunk near
            // the end made every byte below it count as staged: the previous
            // stager's program, a binary the new owner may not read, could
            // be spawned, or its bytes taken as data by an ELF header the
            // new owner wrote over them (the high review of #303). Checked
            // before the claim, so a refused chunk claims nothing (the
            // second review); a non-owner's expected offset is 0, since a
            // free staging's latches are cleared on its claim.
            let state = staging_state();
            let expected = match state {
                Staging::Mine => STAGED_IMAGE_END.load(Ordering::Relaxed),
                Staging::Held => return syscall_abi::SPAWN_ERR_STAGING_BUSY,
                Staging::Free => 0,
            };
            if offset != 0 && offset != expected {
                return SPAWN_ERROR;
            }
            // The first chunk claims the staging for this task; another
            // task's chunk is refused until the owner spawns or ends.
            if let Err(code) = claim_from(state) {
                return code;
            }
            // A chunk at 0 starts the spawn over (an owner's retry, or one
            // whose claim leaked): every latch is cleared, so nothing the
            // abandoned attempt staged (its argv, cwd or env) reaches the
            // child of this one (the third review). The shell and netd stage
            // the program before the rest, so a spawn in progress loses
            // nothing.
            if offset == 0 {
                PENDING_ENV_LEN.store(0, Ordering::Relaxed);
                STAGED_ARGV_LEN.store(0, Ordering::Relaxed);
                STAGED_CWD_LEN.store(0, Ordering::Relaxed);
            }
            // SAFETY: bounds sanity-checked above, same trust model as
            // every other userland pointer argument.
            let chunk = unsafe { core::slice::from_raw_parts(arg1 as *const u8, len) };
            staging[offset..end].copy_from_slice(chunk);
            STAGED_IMAGE_END.store(end, Ordering::Relaxed);
            0
        }
        syscall_abi::EXIT => {
            let current = tasks::current_index();
            if !current.is_spawnable() {
                // No slot below FIRST_SPAWNABLE may exit. Stated as the
                // bound rather than as a list, because the list is what
                // goes stale: every one of these comments enumerated
                // "0-4" until a fourth server arrived, and a fifth will
                // do it again. Today that set is the boot shell (0 -
                // nothing would own the keyboard, see
                // tasks::INPUT_OWNERS' fallback), idle (1 - never makes
                // syscalls, refused for completeness), the filesystem
                // server (2 - its death would strand the disk for the
                // rest of the boot, and its slot is
                // block-syscall-privileged), the console server (3 - its
                // death would strand steady-state output; the kernel's
                // emergency console still works, but the shell wouldn't
                // render), the network server (4 -
                // block-syscall-privileged for the NIC), and the account
                // server (5 - the only task that may write /etc/shadow),
                // and the SSH server (6 - a board reached by nobody at it
                // must find it there).
                // The only case where EXIT returns to its caller.
                return syscall_abi::EXIT_DENIED;
            }
            console::println!("Ouroboros kernel: task {} exited (code {arg0})", current.index());
            // Teardown order: reclaim the RAM (back to the pool, see
            // free_runtime_region), discard the task and clear its
            // region record, then rebuild the identity map so the
            // cleared record actually drops the EL0 mapping - the same
            // masked-IRQ rebuild spawn_program already proved safe.
            // The return value must be passed through unmodified - see
            // exit_current_and_switch's doc comment.
            // SAFETY: `frame` is the live trap frame of this very
            // syscall (dispatch's contract with the SVC trampoline).
            let resumed_x0 = unsafe { tasks::exit_current_and_switch(frame, arg0) };
            // SAFETY: same contract as spawn_program's rebuild - IRQs
            // are masked for the whole SVC dispatch, no EL0 code runs
            // mid-rebuild.
            unsafe { mmu::rebuild_with_el0_regions(tasks::el0_regions()) };
            resumed_x0
        }
        syscall_abi::TASK_STATE => match tasks::TaskIndex::new(arg0 as usize) {
            Some(t) => tasks::task_state_code(t.index()),
            None => syscall_abi::TASK_STATE_INVALID,
        },
        syscall_abi::TASK_NAME => {
            // arg0 = task index, arg1 = out pointer, arg2 = out capacity.
            // Copies up to capacity bytes of task `index`'s name (argv[0]),
            // returns its true length, or 0 if the slot has no name. The
            // read-only companion to TASK_STATE (see the shell's `ps`).
            let Some(t) = tasks::TaskIndex::new(arg0 as usize) else {
                return 0;
            };
            argv_get(tasks::argv_blob(t.index()), 0)
                .and_then(|name| copy_out(arg1, arg2, name))
                .unwrap_or(0)
        }
        syscall_abi::TASK_STACK_FREE => {
            // arg0 = task index. The bytes of that task's stack it has never
            // written since it was loaded, or TASK_STACK_NONE for a slot
            // with no stack: out of range, unused, a zombie (its region is
            // already given back) or the idle task. Read-only. Answered to
            // the slot's own task and to root; TASK_STACK_DENIED to anyone
            // else, decided on the number asked for, before the slot is
            // looked at. fsd, which serves it as a file only root may read,
            // is answered as root: a clause naming its slot changed nothing
            // any check could see, so there is none.
            let cur = tasks::current_task();
            let allowed = arg0 == cur as u64 || tasks::uid_of(cur) == 0;
            if !allowed {
                return syscall_abi::TASK_STACK_DENIED;
            }
            let Some(t) = tasks::TaskIndex::new(arg0 as usize) else {
                return syscall_abi::TASK_STACK_NONE;
            };
            let (base, size) = tasks::task_region(t.index());
            // SAFETY: a region recorded for a slot is loaded and held until
            // `end_task` clears the record, under the kernel lock this
            // syscall runs in.
            unsafe { loader::stack_untouched(base, size) }.unwrap_or(syscall_abi::TASK_STACK_NONE)
        }
        syscall_abi::LOG_READ => {
            // arg0 = offset, arg1/arg2 = the caller's buffer and its length
            // (0 reads nothing and is for info: 0, or LOG_OVERWRITTEN at an
            // offset no longer held), arg3 = info, two u64s:
            // the log's end, then the offset to read on from. The boot log
            // is fsd's alone to read (CAP_LOG); it serves it as /proc/log,
            // root's file. Every pointer is checked against the caller's own
            // region first, as for every buffer here.
            if !tasks::cap_has(tasks::current_task(), tasks::CAP_LOG) {
                return syscall_abi::LOG_DENIED;
            }
            let (offset, buf, len, info) = (arg0, arg1, arg2, arg3);
            let buf_ok = len == 0 || (buf != 0 && in_caller_region(buf, len));
            if len > syscall_abi::LOG_READ_MAX || !buf_ok || info == 0 || !in_caller_region(info, 16) {
                return syscall_abi::LOG_BAD;
            }
            let out: &mut [u8] = if len == 0 {
                &mut []
            } else {
                // SAFETY: inside the caller's own mapped region, checked
                // above, and the caller is blocked in this call.
                unsafe { core::slice::from_raw_parts_mut(buf as *mut u8, len as usize) }
            };
            let Some(read) = crate::bootlog::read(offset, out) else {
                return syscall_abi::LOG_BUSY;
            };
            let (answer, end, next) = match read {
                logring::Read::Bytes { n, end } => (n as u64, end, offset + n as u64),
                logring::Read::Overwritten { next, end } => (syscall_abi::LOG_OVERWRITTEN, end, next),
            };
            // SAFETY: 16 bytes inside the caller's region, checked above;
            // unaligned writes, since nothing asked the caller to align it.
            unsafe {
                let p = info as *mut u64;
                p.write_unaligned(end);
                p.add(1).write_unaligned(next);
            }
            answer
        }
        syscall_abi::TASK_EXIT_CODE => {
            // arg0 = task index. The exit status of a zombie (peeked, NOT
            // reaped - unlike WAIT), or TASK_NO_EXIT_CODE for any other slot.
            // Lets `ps` show why a zombie is holding its slot.
            let Some(t) = tasks::TaskIndex::new(arg0 as usize) else {
                return syscall_abi::TASK_NO_EXIT_CODE;
            };
            tasks::zombie_status(t.index()).unwrap_or(syscall_abi::TASK_NO_EXIT_CODE)
        }
        syscall_abi::POWER => {
            // arg0 = mode. Powers off or halts the machine - neither returns.
            // An unrecognized mode is a no-op error (POWER_BAD_MODE).
            match arg0 {
                syscall_abi::POWER_OFF => crate::power::power_off(),
                syscall_abi::POWER_HALT => crate::power::halt(),
                _ => syscall_abi::POWER_BAD_MODE,
            }
        }
        syscall_abi::YIELD => {
            // Cooperative yield: switch to another runnable task and resume
            // this one later. The return value is the switched-in task's own
            // (see block_current_and_switch's contract), passed through
            // unmodified by the SVC trampoline.
            unsafe { tasks::yield_current_and_switch(frame) }
        }
        syscall_abi::KILL | syscall_abi::KILL_ID => {
            // KILL_ID names a task, not a slot: the slot is the identity's,
            // and the kill goes on only while that slot still holds that
            // very task (a zombie included, which the kill reaps). One call
            // under the kernel lock, so nothing can reap the task and spawn
            // into its slot between the test and the kill, which a caller's
            // TASK_IDENTITY followed by KILL allowed (netd's kill_run_child
            // until 2026-11-12).
            let slot = if number == syscall_abi::KILL_ID {
                let slot = syscall_abi::task_id_slot(arg0);
                if tasks::task_id_of(slot as usize) != Some(arg0) {
                    return syscall_abi::TASK_ERR_NO_SUCH_TASK;
                }
                // Already exited: collected like a WAIT's zombie, with no
                // "killed" line, since nothing was killed. What is left of
                // it is its state alone (end_task ran at its exit).
                if tasks::try_reap(slot as usize).is_some() {
                    return 0;
                }
                slot
            } else {
                arg0
            };
            // Range first (the checked constructor), then every other
            // question on the typed value; nothing below names the raw
            // argument.
            let Some(target) = tasks::TaskIndex::new(slot as usize) else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            if !target.is_spawnable() {
                // Every slot below FIRST_SPAWNABLE is protected - the
                // boot shell (the permanent keyboard owner), idle, and
                // the supervised servers - same reasoning as EXIT's own
                // refusal of them, and see EXIT for why this is phrased
                // as the bound and not as a list.
                return syscall_abi::TASK_ERR_PROTECTED;
            }
            if !tasks::is_occupied(target) {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            }
            if target == tasks::current_index() {
                // A task may not KILL itself: the teardown below would
                // free the region the `eret` returns into, and the task
                // would die a second time in the EL0 fault handler
                // (witnessed 2026-09-19: a child shell running `kill`
                // on its own slot). EXIT is how a task ends itself. Same
                // self-target refusal as WAIT and MSG_CALL, with its own
                // code so every client can say why; kill_task checks it
                // once more, as the mechanism.
                return syscall_abi::TASK_ERR_SELF;
            }
            let i = target.index();
            // Same teardown as EXIT's arm, minus the context switch (the
            // killed task isn't the one running - refused above - see
            // tasks::kill_task's doc comment), or, for a task running on
            // another core, that core's to do at its next entry (step 4(d)).
            match tasks::kill_task(target) {
                tasks::Ended::Now => console::println!("Ouroboros kernel: task {i} killed"),
                tasks::Ended::OnCore(core) => console::println!("Ouroboros kernel: task {i} killed (running on core {core}, which ends it)"),
            }
            // SAFETY: under the kernel lock with IRQs masked, as
            // spawn_program's and EXIT's rebuilds. A kill left to another
            // core changes no region here, so this rebuild changes no view
            // (the check at the top of the rebuild would halt otherwise).
            unsafe { mmu::rebuild_with_el0_regions(tasks::el0_regions()) };
            0
        }
        syscall_abi::WAIT => {
            // The range check alone, not live_index: a Zombie is not
            // "live" but is exactly what a WAIT collects (try_reap below).
            let Some(target) = tasks::TaskIndex::new(arg0 as usize) else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            if !target.is_spawnable() {
                // Waiting on any slot below FIRST_SPAWNABLE (they never
                // die - the boot shell, idle, and the supervised servers
                // are all exit/kill-protected) is a guaranteed deadlock -
                // refused up front.
                return syscall_abi::TASK_ERR_PROTECTED;
            }
            if target == tasks::current_index() {
                // So is waiting on yourself; its own code, like KILL's
                // and MSG_CALL's self-target refusals, compared the same
                // way (typed, after construction).
                return syscall_abi::TASK_ERR_SELF;
            }
            let i = target.index();
            // Already a zombie: collect-and-reap immediately, no block.
            if let Some(status) = tasks::try_reap(i) {
                return status;
            }
            if !tasks::is_occupied(target) {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            }
            // Still alive: block until it dies (or Ctrl+C - see
            // WaitReason::TaskExit's poll). Same pass-through-unmodified
            // return contract as READ_CHAR's blocking path.
            unsafe { tasks::block_current_and_switch(frame, tasks::WaitReason::TaskExit(i)) }
        }
        syscall_abi::MOUNT => {
            // The device half only - the filesystem half is the
            // server's FSOP_MOUNT request, and since 2026-10-19 the
            // server is also the only caller: CAP_BLOCK, the BLOCK_*
            // gate. arg0 != 0 means "replace": an installed-but-
            // unmountable device (e.g. `make run`'s FAT16 vvfat virtio
            // disk) may be swapped for a found USB stick - without the
            // flag, an occupied cell answers MOUNT_ALREADY untouched.
            // Swapping under a *mounted* filesystem would hand the
            // server's cached geometry a different disk, and the server
            // is the one task that knows whether anything is mounted:
            // fsd asks only when its own mount found nothing and no
            // disk filesystem is mounted. Until the gate any task could
            // swap the disk under a mounted fsd, an ordinary user
            // included (FSOP_MOUNT itself is root-only). Rescan first
            // (devices that attached after the boot scan - the
            // Parallels case), then install. Runs with IRQs masked like
            // every SVC - ticks pause for the sub-second setup, an
            // accepted cost.
            if !block_access_allowed() {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            let replace = arg0 != 0;
            if !replace && block_device_installed() {
                return syscall_abi::MOUNT_ALREADY;
            }
            crate::xhci::rescan_ports();
            if !crate::xhci::storage_present() {
                return syscall_abi::MOUNT_NO_DEVICE;
            }
            match crate::usb_msd::Device::init() {
                Ok(device) => {
                    // Installed whatever it is. A boot stick taken here
                    // (after its boot-time init failed) still has `fsd` mount
                    // the root beside its ESP, since `BLOCK_BOOT_START` reads
                    // its table when asked; a stick passed through late on
                    // Parallels is not the boot disk and answers 0.
                    install_block_device(crate::block::BlockDevice::UsbMsd(device));
                    console::println!("Ouroboros kernel: usb-msd block device installed");
                    0
                }
                Err(e) => {
                    console::println!("Ouroboros kernel: usb-msd init failed ({e})");
                    syscall_abi::MOUNT_NO_DEVICE
                }
            }
        }
        syscall_abi::MSG_SEND => {
            let dest = arg0 as usize;
            // A zero-length message is legal - it's the end-of-stream
            // marker in the shell's pipeline convention (see the
            // MSG_SEND doc in syscall-abi). The pointer must still be
            // non-null and inside the caller's own region; only the
            // length may be 0.
            if arg1 == 0 || arg2 > syscall_abi::MSG_MAX_LEN || !in_caller_region(arg1, arg2) {
                return FS_ERROR;
            }
            // A slot, nothing else: a reply to a call is MSG_REPLY's, and
            // the supervisor's ack is MSG_REPLY to KERNEL_SENDER (until
            // 2026-10-09 this arm also took both, the reply as a send to a
            // packed task identity).
            let dest_index = tasks::live_index(dest);
            let Some(dest_index) = dest_index else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            // Shadowed on purpose, as in MSG_CALL: nothing below can name
            // the unchecked value.
            let dest = dest_index.index();
            // Capability check: may this task send to `dest`? The send-mask
            // bit, always; a reply to a call is MSG_REPLY's, not this.
            if !tasks::may_send(tasks::current_task(), dest) {
                return syscall_abi::MSG_ERR_DENIED;
            }
            // SAFETY: bounds sanity-checked above, same trust model as
            // every fs_* buffer (see the module doc comment).
            let data = unsafe { core::slice::from_raw_parts(arg1 as *const u8, arg2 as usize) };
            tasks::send_message(tasks::current_task(), dest, data, 0)
        }
        syscall_abi::MSG_RECV => {
            if !valid_msg_range(arg0, arg1) {
                return FS_ERROR;
            }
            // A server back at its receive has finished its last request:
            // progress, for the wedge heartbeat, which may never see it
            // blocked (`supervisor::note_progress`).
            crate::supervisor::note_progress(tasks::current_task());
            // Fast path: a message is already queued.
            if let Some(packed) = tasks::try_recv_message(tasks::current_task(), arg0, arg1) {
                return packed;
            }
            // Block until one arrives (or Ctrl+C) - same pass-through
            // return contract as READ_CHAR/WAIT. No sender filter: a
            // plain recv takes the oldest message from anyone.
            unsafe {
                tasks::block_current_and_switch(
                    frame,
                    tasks::WaitReason::Message { buf: arg0, len: arg1, from: None },
                )
            }
        }
        syscall_abi::MSG_TRY_RECV => {
            if !valid_msg_range(arg0, arg1) {
                return FS_ERROR;
            }
            // Not progress for the wedge heartbeat, even with a message:
            // `netd` drains its mailbox with this from inside its own long
            // loops, so a message taken here says nothing about whether the
            // loop is still advancing (the review of #211). It marks the
            // pass, which is progress only when the pass gets back to
            // `NET_WAIT` (`supervisor::note_input`, `note_pass`).
            match tasks::try_recv_message(tasks::current_task(), arg0, arg1) {
                Some(packed) => {
                    crate::supervisor::note_input(tasks::current_task());
                    packed
                }
                None => syscall_abi::NO_MSG,
            }
        }
        syscall_abi::MSG_CALL => {
            let dest = arg0 as usize;
            // Request pointer/length are caller-supplied; the reply
            // buffer's length is the fixed MSG_MAX_LEN (the 4-argument
            // ABI is exactly full - see the syscall-abi doc).
            if !valid_msg_range(arg1, arg2) || !valid_msg_range(arg3, syscall_abi::MSG_MAX_LEN) {
                return FS_ERROR;
            }
            // One of the places a caller-supplied slot becomes a
            // TaskIndex (KILL, WAIT and FG do the same with their
            // targets, and on_tick with the Ctrl+C victim): an
            // out-of-range or empty slot is refused here, so
            // the handoff below is never handed an unchecked number.
            let Some(dest_index) = tasks::live_index(dest) else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            if dest_index == tasks::current_index() {
                // Calling yourself would block waiting for a reply
                // only you could send - a guaranteed deadlock, same
                // up-front refusal as WAIT's self-wait, same code.
                return syscall_abi::TASK_ERR_SELF;
            }
            // Shadowed on purpose: nothing below can name the unchecked value.
            let dest = dest_index.index();
            // Capability check: may this task call `dest`? (The request half
            // of a call is an unsolicited send, so it's mask-governed; the
            // reply is MSG_REPLY to the call it names.)
            if !tasks::may_send(tasks::current_task(), dest) {
                return syscall_abi::MSG_ERR_DENIED;
            }
            // SAFETY: bounds sanity-checked above, same trust model as
            // MSG_SEND.
            let data = unsafe { core::slice::from_raw_parts(arg1 as *const u8, arg2 as usize) };
            // A fresh call number: the request carries it, and only a reply
            // naming it completes this call (tasks::CURRENT_CALLS).
            let call = tasks::begin_call(tasks::current_task());
            let sent = tasks::send_message(tasks::current_task(), dest, data, call);
            if sent != 0 {
                // The call never started: no number stays recorded for it.
                tasks::end_call(tasks::current_task());
                return sent;
            }
            // The send above direct-delivers if dest is blocked in a
            // recv (waking it); blocking here then switches straight
            // to it (block_current_and_switch_to's `prefer`) - the
            // synchronous handoff that makes the round trip sub-tick
            // rather than waiting for the round-robin to come back
            // around past the idle task. The reply can't exist yet
            // (dest hasn't run since the request was queued), so there's
            // no fast path to check first.
            unsafe {
                tasks::block_current_and_switch_to(
                    frame,
                    tasks::WaitReason::Message {
                        buf: arg3,
                        len: syscall_abi::MSG_MAX_LEN,
                        from: Some(dest),
                    },
                    Some(dest_index),
                )
            }
        }
        syscall_abi::MSG_REPLY => {
            // arg0 = the call (SENDER_CALL's handle), arg1/arg2 = the reply.
            // The supervisor's ping is answered here too: SENDER_CALL gives
            // KERNEL_SENDER for it, and the reply is the ack (its payload is
            // ignored: the server got round its loop, which is the point).
            // netd also sends one unprompted from its long loops. A
            // non-server, or a server with no ping outstanding, is a no-op
            // inside note_ack.
            if arg0 == syscall_abi::KERNEL_SENDER {
                crate::supervisor::note_ack(tasks::current_task());
                return 0;
            }
            if arg1 == 0 || arg2 > syscall_abi::MSG_MAX_LEN || !in_caller_region(arg1, arg2) {
                return FS_ERROR;
            }
            // Only to a task still blocked in the call the handle names: an
            // answer to a call that is over (cut short by an interrupt, or
            // its task dead and the slot refilled) goes nowhere, rather than
            // completing whatever call that task makes next.
            let Some(dest) = tasks::reply_target(tasks::current_task(), arg0) else {
                return syscall_abi::REPLY_STALE;
            };
            // SAFETY: bounds sanity-checked above, as MSG_SEND's.
            let data = unsafe { core::slice::from_raw_parts(arg1 as *const u8, arg2 as usize) };
            tasks::deliver_reply(tasks::current_task(), dest, data);
            0
        }
        syscall_abi::CORE_INFO => tasks::core_info(arg0, arg1),
        syscall_abi::SENDER_CALL => {
            // No arguments: the call the message this task last received
            // opened, captured with SENDER_ID's credential, for MSG_REPLY and
            // SAFECOPY. GET_ID_ERR for a plain MSG_SEND, which nobody answers.
            tasks::sender_call_of(tasks::current_task()).unwrap_or(syscall_abi::GET_ID_ERR)
        }
        syscall_abi::BLOCK_BOOT_START => {
            if !block_access_allowed() {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            let Some(device) = (unsafe { &mut *BLOCK.get() }) else {
                return syscall_abi::BLOCK_ERR_NO_DEVICE;
            };
            // Matched against the table as it is now, never a start kept
            // from the install: fsd's `erase` and `partition` rewrite the
            // table, and steps 7 and 8 will write one that keeps the ESP, so
            // the boot partition is the one the firmware named only while
            // the table still holds it (the medium review of #377 found a
            // start forgotten at every table write turning a kept ESP into
            // a root candidate). A disk held at boot as unreadable (D6)
            // answers by what it reads now. A read failing here is
            // BLOCK_ERR_IO, which fsd's mount and format refuse on.
            let capacity = device.capacity_sectors();
            // SAFETY: as BLOCK_READ; one sector into a kernel buffer.
            let mut read = |lba: u64, buf: &mut [u8; 512]| unsafe { device.read_sector(lba, buf) }.is_ok();
            crate::bootdisk::boot_start(&mut read, capacity).unwrap_or(syscall_abi::BLOCK_ERR_IO)
        }
        syscall_abi::BLOCK_INFO => {
            if !block_access_allowed() {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            match unsafe { &*BLOCK.get() } {
                Some(device) => device.capacity_sectors(),
                None => syscall_abi::BLOCK_ERR_NO_DEVICE,
            }
        }
        syscall_abi::BLOCK_READ => {
            // arg0 = LBA, arg1 = buffer pointer; length is implied
            // (exactly one 512-byte sector), so the validation passes
            // the fixed size rather than a caller-supplied one.
            if !block_access_allowed() || !valid_user_range(arg1, syscall_abi::BLOCK_SECTOR_SIZE) {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            let Some(device) = (unsafe { &mut *BLOCK.get() }) else {
                return syscall_abi::BLOCK_ERR_NO_DEVICE;
            };
            // SAFETY: pointer sanity-checked above (same trust model as
            // every fs_* buffer); the device was initialized before
            // install_block_device, its regions mapped.
            let buf = unsafe { &mut *(arg1 as *mut [u8; 512]) };
            match unsafe { device.read_sector(arg0, buf) } {
                Ok(()) => 0,
                Err(_) => syscall_abi::BLOCK_ERR_IO,
            }
        }
        syscall_abi::BLOCK_WRITE => {
            if !block_access_allowed() || !valid_user_range(arg1, syscall_abi::BLOCK_SECTOR_SIZE) {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            let Some(device) = (unsafe { &mut *BLOCK.get() }) else {
                return syscall_abi::BLOCK_ERR_NO_DEVICE;
            };
            // SAFETY: same as BLOCK_READ.
            let buf = unsafe { &*(arg1 as *const [u8; 512]) };
            match unsafe { device.write_sector(arg0, buf) } {
                Ok(()) => 0,
                // Declined, not failed: fsd answers "read-only" for it,
                // where an I/O error sent the user after a failing disk.
                Err(e) if e.is_refusal() => syscall_abi::BLOCK_ERR_PROTECTED,
                Err(_) => syscall_abi::BLOCK_ERR_IO,
            }
        }
        syscall_abi::BLOCK_PROTECTED => {
            // arg0 = first LBA, arg1 = sector count. Asked by fsd of a
            // partition as it mounts it, so a mount no write can land in is
            // read-only from its first line; the driver's own refusal
            // stays under it, by the same rule (`sdhci::Device::declines`:
            // the kept ranges, and the write-protect switch as it reads now).
            if !block_access_allowed() {
                return syscall_abi::BLOCK_ERR_DENIED;
            }
            match unsafe { &*BLOCK.get() } {
                Some(device) if device.protects(arg0, arg1) => syscall_abi::BLOCK_ERR_PROTECTED,
                Some(_) => 0,
                None => syscall_abi::BLOCK_ERR_NO_DEVICE,
            }
        }
        syscall_abi::NET_SEND => {
            // arg0 = frame ptr, arg1 = frame len (a raw Ethernet frame; the
            // driver adds whatever header its device wants). Validated with
            // in_caller_region, not valid_user_range - a frame exceeds the
            // 512-byte MAX_USER_LEN cap.
            if !net_access_allowed()
                || arg0 == 0
                || arg1 == 0
                || arg1 > syscall_abi::NET_MAX_FRAME
                || !in_caller_region(arg0, arg1)
            {
                return syscall_abi::NET_ERROR;
            }
            let Some(device) = (unsafe { &mut *NET.get() }) else {
                return syscall_abi::NET_ERROR;
            };
            // SAFETY: bounds sanity-checked above, same trust model as BLOCK_*;
            // the length is within NET_MAX_FRAME, as Nic::send_frame asks.
            let frame = unsafe { core::slice::from_raw_parts(arg0 as *const u8, arg1 as usize) };
            let timeout = crate::timer::frequency_hz() / 1000 * 100; // ~100ms
            match unsafe { device.send_frame(frame, timeout) } {
                Ok(()) => 0,
                Err(_) => syscall_abi::NET_ERROR,
            }
        }
        syscall_abi::NET_MAC => {
            if !net_access_allowed() {
                return syscall_abi::NET_ERROR;
            }
            match unsafe { &*NET.get() } {
                Some(device) => {
                    let m = device.mac();
                    // Pack the 6 MAC bytes little-endian into the low 48 bits.
                    (m[0] as u64)
                        | (m[1] as u64) << 8
                        | (m[2] as u64) << 16
                        | (m[3] as u64) << 24
                        | (m[4] as u64) << 32
                        | (m[5] as u64) << 40
                }
                None => syscall_abi::NET_ERROR,
            }
        }
        syscall_abi::NET_RECV => {
            // arg0 = buffer ptr, arg1 = buffer len; a waiting frame that fits
            // is copied in and its length returned, one longer than len is
            // dropped (NET_FRAME_CUT), and NET_NO_FRAME if the ring is empty.
            // No answer but a sentinel is past len (`Nic::poll_frame`).
            if !net_access_allowed()
                || arg0 == 0
                || arg1 == 0
                || arg1 > syscall_abi::NET_MAX_FRAME
                || !in_caller_region(arg0, arg1)
            {
                return syscall_abi::NET_ERROR;
            }
            let Some(device) = (unsafe { &mut *NET.get() }) else {
                return syscall_abi::NET_ERROR;
            };
            // SAFETY: same as NET_SEND; the buffer is within NET_MAX_FRAME,
            // which Nic::poll_frame's arms rely on.
            let buf = unsafe { core::slice::from_raw_parts_mut(arg0 as *mut u8, arg1 as usize) };
            match unsafe { device.poll_frame(buf) } {
                Some(got) => {
                    // A frame taken, cut or whole: the pass it is in ends in
                    // progress (`supervisor::note_pass`, at `NET_WAIT`).
                    crate::supervisor::note_input(tasks::current_task());
                    match got {
                        crate::nic::Received::Whole(len) => len as u64,
                        crate::nic::Received::Cut => syscall_abi::NET_FRAME_CUT,
                    }
                }
                None => syscall_abi::NET_NO_FRAME,
            }
        }
        syscall_abi::NET_WAIT => {
            if !net_access_allowed() {
                return syscall_abi::NET_ERROR;
            }
            // The network server back at its loop's wait: progress for the
            // wedge heartbeat when the pass that ended here took a frame
            // (`supervisor::note_pass` says why, and why only then). A
            // no-op for a task the supervisor does not manage.
            crate::supervisor::note_pass(tasks::current_task());
            // arg0 = timeout in milliseconds (0 = block indefinitely). A
            // nonzero timeout also wakes the caller once it elapses with no
            // input - the timer the network server's TCP retransmit timeout
            // needs when a peer goes silent. Block until a frame arrives, a
            // message is queued, or the deadline passes; when one is already
            // true it returns at once (asked below, before blocking). Same
            // frame-overwrite blocking contract as READ_CHAR.
            // A NIC with a link is asked it here, once a second
            // (`Nic::link_at_wait`), and limits the wait so the reader
            // comes back to ask: a cable put in later, or pulled and put
            // back, is then heard whether or not anything is sent.
            // SAFETY: under the kernel lock; a device in the cell is one
            // `main.rs` initialized before installing it.
            let cap = match unsafe { &mut *NET.get() } {
                Some(device) => unsafe { device.link_at_wait() },
                None => None,
            };
            let timeout_ms = match (arg0, cap) {
                (t, None) => t,
                (0, Some(c)) => c,
                (t, Some(c)) => t.min(c),
            };
            let deadline = if timeout_ms == 0 {
                0
            } else {
                let ticks = timeout_ms.div_ceil(crate::timer::TICK_INTERVAL_MS);
                crate::exceptions::ticks() + ticks.max(1)
            };
            // The receive interrupt armed before the wait, whatever the
            // reader did since the last one (nic.rs's module doc). `false`
            // is a frame waiting, which the reader takes instead.
            let armed = match unsafe { &mut *NET.get() } {
                // SAFETY: under the kernel lock; a device in the cell is
                // one `main.rs` initialized before installing it.
                Some(device) => unsafe { device.rearm_interrupt() },
                None => true,
            };
            let reason = tasks::WaitReason::NetInput { deadline };
            // The wait's condition asked before blocking, not only on the
            // tick: `block_current_and_switch` blocks without looking, so a
            // frame or message already there would wait a tick, and on the
            // GENET with its interrupt still masked (the third review of
            // #475).
            // The answer is the poll's (`WaitReason::NetInput`'s, which
            // says 0 for every cause today). Not armed is a frame waiting,
            // for which it says 0 too.
            if !armed {
                return 0;
            }
            if let Some(answer) = tasks::ready_now(reason) {
                return answer;
            }
            unsafe {
                tasks::block_current_and_switch(frame, reason)
            }
        }
        syscall_abi::FG => {
            let Some(target) = tasks::TaskIndex::new(arg0 as usize) else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            if target != tasks::TaskIndex::FIRST && !target.is_spawnable() {
                // Foregrounding idle (1) or any supervised server (every
                // slot from 2 up to FIRST_SPAWNABLE) is refused, same
                // protected set as KILL/EXIT:
                // idle would strand the keyboard on a task that never reads it,
                // and a server has no reason to own the terminal - worse,
                // foregrounding one then hitting Ctrl+C would route the
                // terminate at a protected task (the kernel would kill it).
                // Index 0 is allowed - an explicit "give it back".
                return syscall_abi::TASK_ERR_PROTECTED;
            }
            if !tasks::is_occupied(target) {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            }
            // Only the keyboard's current owner may hand it off. In practice
            // this is already so - only the owner can read the command line
            // that types `fg`, and nothing else calls `FG` - but enforcing it
            // makes the ownership chain (`PREVIOUS_OWNERS`) trustworthy by
            // construction rather than by that argument: a non-owner `FG` would
            // otherwise record the current holder, not the caller, as the
            // target's previous owner, and the revert/detach could then route
            // the keyboard to a task that never asked for it. Refused with
            // `TASK_ERR_PROTECTED` (the nearest existing "this fg is not
            // allowed" code; a dedicated code would move the packed error floor,
            // a cross-node change out of proportion to a value no legitimate
            // caller ever sees).
            if tasks::current_task() != tasks::input_owner(tasks::terminal_of(tasks::current_task())) {
                return syscall_abi::TASK_ERR_PROTECTED;
            }
            // And only to a task on the caller's own terminal (decision T7
            // of the terminals plan): a session must not take the console's
            // keyboard, nor hand its own to a task on another terminal.
            if tasks::terminal_of(target.index()) != tasks::terminal_of(tasks::current_task()) {
                return syscall_abi::TASK_ERR_PROTECTED;
            }
            tasks::set_input_owner(target.index(), arg1 != 0);
            0
        }
        syscall_abi::GRANT => {
            // arg0 = grantee, arg1 = buf ptr, arg2 = buf len, arg3 = dir.
            let dir = arg3;
            let valid_dir =
                dir != 0 && dir & !(syscall_abi::GRANT_READ | syscall_abi::GRANT_WRITE) == 0;
            // The grant may name up to GRANT_MAX; each SAFECOPY within it
            // is still SAFECOPY_MAX at most, bounded by the grant and the
            // client's live region again at copy time (tasks::safecopy).
            if !valid_dir || arg2 == 0 || arg2 > syscall_abi::GRANT_MAX || !in_caller_region(arg1, arg2) {
                return syscall_abi::GRANT_ERR;
            }
            let Some(grantee) = tasks::live_index(arg0 as usize) else {
                return syscall_abi::GRANT_ERR;
            };
            tasks::set_grant(tasks::current_task(), grantee.index(), arg1, arg2, dir);
            0
        }
        syscall_abi::SAFECOPY => {
            // arg0 = the call (SENDER_CALL's handle; the client is the task
            // making it), arg1 = client offset, arg2 = local buf ptr,
            // arg3 = len; the 5th argument (direction) doesn't fit the
            // 4-arg dispatch signature - it's read from the saved frame
            // (x4), exactly as the trampoline's doc comment describes.
            let local = arg2;
            let len = arg3;
            let dir = unsafe { (*frame).gpr[4] };
            if len == 0 || len > syscall_abi::SAFECOPY_MAX || !in_caller_region(local, len) {
                return syscall_abi::SAFECOPY_ERR;
            }
            match tasks::safecopy(tasks::current_task(), arg0, arg1, local, len, dir) {
                Some(n) => n,
                None => syscall_abi::SAFECOPY_ERR,
            }
        }
        syscall_abi::DELEGATE => {
            // arg0 = grantee slot, arg1 = target slot: grant `grantee` the
            // runtime capability to send to `target`. The grantee must be the
            // caller's OWN CHILD, and the target another child or a task the
            // caller holds a send right to - see the DELEGATE doc in
            // syscall-abi and tasks::may_delegate.
            //
            // The GRANTEE must be a spawnable slot. Only `target` used to be
            // constrained, which let any /bin program widen a *server's*
            // send-mask: a spawnable slot statically holds TO_SHELL|TO_FSD|
            // TO_CON|TO_ACCT, so `DELEGATE(grantee=CON_TASK, target=0)` passed
            // every check and handed `cond` - whose mask is deliberately empty
            // because it "only ever replies" - an unsolicited send right.
            // Servers never exit, so no teardown ever cleared it and it stuck
            // for the boot. It was self-limiting only by accident, back when a
            // second grant overwrote the first; once DELEGATED_SEND became a
            // set that accident stopped limiting anything, and there is no
            // UNDELEGATE to undo it. Both real delegators (the shell wiring a
            // pipeline, netd wiring its `cpu` child) only ever grant to a slot
            // they just spawned, so this costs nothing legitimate.
            //
            // A slot that is not live answers TASK_ERR_NO_SUCH_TASK, as KILL,
            // FG, WAIT, MSG_SEND and MSG_CALL already do - NOT the policy
            // refusal. The distinction is the caller's: a task that already
            // exited (a pipeline stage's own error, already printed) is the
            // ordinary reason a link cannot be authorized, and a real denial
            // is not. SPAWN refuses the same denial for its stdout target,
            // which is where the shell meets it since 2026-10-12.
            // It used to fold both into MSG_ERR_DENIED, and the shell then
            // re-derived the reason from TASK_STATE after the fact - two more
            // syscalls, and a guess: a policy refusal on a stage that died in
            // between read as "already exited". The reason is atomic with the
            // answer only if the kernel gives it.
            //
            // Checked in this order, and the ABI doc states it: a grantee
            // below the spawnable range is the security refusal above and is
            // answered first. As POLICY it is derivable now (a protected slot is
            // never anyone's child); as ERROR ORDER it is load-bearing: a dead
            // protected grantee must answer DENIED, not NO_SUCH_TASK, which the
            // shell treats as the benign "a stage already exited". Then either
            // slot not live (out of range counts as not live, for both
            // arguments alike: `live_index` is range and liveness in one
            // answer); then the subtree rule.
            // A protected grantee is DENIED before any liveness question,
            // so the answer does not depend on whether the slot is
            // occupied (range: a slot past the end is not protected, and
            // falls to NO_SUCH_TASK below like any empty one).
            if tasks::TaskIndex::new(arg0 as usize).is_some_and(|g| !g.is_spawnable()) {
                return syscall_abi::MSG_ERR_DENIED;
            }
            let (Some(grantee), Some(target)) = (tasks::live_index(arg0 as usize), tasks::live_index(arg1 as usize)) else {
                return syscall_abi::TASK_ERR_NO_SUCH_TASK;
            };
            if !tasks::may_delegate(tasks::current_task(), grantee.index(), target.index()) {
                return syscall_abi::MSG_ERR_DENIED;
            }
            tasks::set_delegate(grantee.index(), target.index());
            0
        }
        _ => {
            console::println!("Ouroboros kernel: syscall from EL0: unknown number={number}");
            u64::MAX
        }
    }
}
