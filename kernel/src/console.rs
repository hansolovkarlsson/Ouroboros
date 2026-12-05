//! Global console handle, shared between `main`'s boot sequence and the
//! exception handler: a fault needs somewhere to report through too, if a
//! console happens to have been installed before it fired.

use core::fmt;
use crate::synccell::SyncCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::fbconsole::FbConsole;
use crate::uart::Uart;
use crate::uart16550::Uart16550;
use crate::virtio_console;

/// Either driver a discovered console might turn out to need. A plain enum,
/// not `Box<dyn fmt::Write>`: constructing a trait object would allocate,
/// and the console is only ever installed after `exit_boot_services`, where
/// the global allocator is boot-services-backed and no longer usable.
pub enum Console {
    Pl011(Uart),
    Uart16550(Uart16550),
    /// The real lead for Parallels console output - see
    /// `virtio_console.rs`'s module doc comment. Transmit-only: this
    /// variant's `read_byte` always returns `None`, a real, documented
    /// limitation, not a bug (no receive virtqueue exists yet).
    Virtio(virtio_console::Device),
    /// The GOP-framebuffer console - the real lead for Parallels, since
    /// `Virtio` above is a confirmed dead end there. See
    /// `framebuffer.rs`/`fbconsole.rs`'s module doc comments. Write-only,
    /// same limitation as `Virtio`, for a different reason (no keyboard
    /// driver exists at all, not just no receive virtqueue).
    Framebuffer(FbConsole),
}

impl fmt::Write for Console {
    /// The kernel's own lines, through the same translator as
    /// [`write_bytes`] ([`Console::write_out`]).
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.write_out(s.as_bytes());
        Ok(())
    }
}

impl Console {
    /// Every byte the kernel sends to the console goes through here, its
    /// own lines (`write_str`) and `CON_WRITE` and `PUTC` ([`write_bytes`])
    /// alike: the console's one ONLCR. A bare `\n` goes out as `\r\n`, so
    /// a new line starts at column 0 on a serial line as it does on the
    /// screen (cond's `Fb::newline`, and `FbConsole`'s); a `\n` that
    /// follows a `\r` is sent as it is, wherever that `\r` came from
    /// ([`AFTER_CR`]), so `\r\n` output goes out byte for byte. Nothing
    /// else is translated. Until 2026-11-05 each driver's `write_str`
    /// translated the kernel's lines on its own, with no memory of the last
    /// byte, and program output went out untranslated.
    ///
    /// One loop for every driver, translating into a local buffer that goes
    /// to the driver [`CHUNK`] bytes at a time ([`Console::write_chunk`]),
    /// so the rule exists once and the boots the rigs run (the PL011)
    /// exercise the same code as a virtio console.
    fn write_out(&mut self, bytes: &[u8]) {
        let mut buf = [0u8; CHUNK];
        let mut len = 0usize;
        let mut after_cr = AFTER_CR.load(Ordering::Relaxed);
        for &b in bytes {
            if b == b'\n' && !after_cr {
                self.push(&mut buf, &mut len, b'\r');
            }
            self.push(&mut buf, &mut len, b);
            after_cr = b == b'\r';
        }
        if len > 0 {
            self.write_chunk(&buf[..len]);
        }
        AFTER_CR.store(after_cr, Ordering::Relaxed);
    }

    /// `b` into [`Console::write_out`]'s buffer, the full buffer sent first:
    /// the one place a chunk is cut, which `make test-ctermios`'s edge lines
    /// cross.
    fn push(&mut self, buf: &mut [u8; CHUNK], len: &mut usize, b: u8) {
        if *len == CHUNK {
            self.write_chunk(&buf[..]);
            *len = 0;
        }
        buf[*len] = b;
        *len += 1;
    }

    /// Bytes to the driver, untranslated: [`Console::write_out`] is its one
    /// caller.
    fn write_chunk(&mut self, chunk: &[u8]) {
        match self {
            Console::Pl011(uart) => chunk.iter().for_each(|&b| uart.write_byte(b)),
            Console::Uart16550(uart) => chunk.iter().for_each(|&b| uart.write_byte(b)),
            // SAFETY: `dev` was only ever constructed after a successful
            // `init()` - see `main.rs`'s console-discovery sequence.
            Console::Virtio(dev) => {
                let _ = unsafe { dev.write(chunk) };
            }
            Console::Framebuffer(fb) => chunk.iter().for_each(|&b| fb.put_char(b)),
        }
    }

    /// Non-blocking: `None` if no byte is waiting - always, for
    /// `Virtio`, since this driver has no receive path yet (see
    /// `virtio_console.rs`'s module doc comment).
    fn read_byte(&mut self) -> Option<u8> {
        match self {
            Console::Pl011(uart) => uart.read_byte(),
            Console::Uart16550(uart) => uart.read_byte(),
            Console::Virtio(_) => None,
            Console::Framebuffer(_) => None,
        }
    }
}

static CONSOLE: SyncCell<Option<Console>> = SyncCell::new(None);

/// The bytes [`Console::write_out`] gathers before handing them to the
/// driver. For virtio's sake: each `virtio_console::Device::write` is a full
/// round trip (notify, then poll the used ring), so a line in one or two
/// transfers matters there in a way it does not for an MMIO UART. Small,
/// because the buffer is on the writer's stack, and one writer is the early
/// fault reporter on the firmware's exception stack (`earlyfault.rs`).
/// `make test-ctermios` reads this line for the length of its edge lines,
/// so the value can change without the rig going blind to the edge.
const CHUNK: usize = 64;

/// Whether the last byte sent to the console was a `\r`, kept by
/// [`Console::write_out`], which every writer goes through, so a `\n` gets
/// its carriage return only when it lacks one, even when the `\r` came in
/// an earlier write or from another writer. Class E: read and written
/// inside [`with_console`], under the console lock, and by the early fault
/// reporter (`earlyfault.rs`), which writes its own `Console` before the
/// exit, on one core, before any lock exists, and always halts after, so
/// no later console reads what it left. After a takeover (`lock`) two
/// cores can read it at once, the price the lock already pays: at most one
/// `\r` doubled or missing, on the line that was already interleaved.
static AFTER_CR: AtomicBool = AtomicBool::new(false);

/// The console lock (class E of the multi-core plan's inventory): the
/// index plus one of the core that holds it, 0 when free, held across one
/// write (a line, or a `CON_WRITE` batch) so two cores' output does not
/// interleave byte by byte. A core that finds the lock its own proceeds at
/// once: that is a fault handler printing inside a print the fault cut
/// short, and the holder never resumes. Any other holder is waited for up
/// to `LOCK_SPINS` tries, then the writer takes the lock over by owner
/// word, which makes the stale holder's later `unlock` a no-op (it
/// compares the owner), so the lock never has two owners and a holder that
/// died with it costs the bound once. A live holder that was merely slow
/// then finishes its write unlocked, one interleaved line: the price of
/// never deadlocking a fault report.
static CONSOLE_LOCK: AtomicU64 = AtomicU64::new(0);
const LOCK_SPINS: u32 = 50_000_000;

/// Takes the console lock and says whether this call took it: `false` when
/// this core already held it (a fault report inside a print, or a print
/// inside an `FB_*` primitive), and the matching `unlock(false)` then leaves
/// it held for the outer holder. The pair is how a nested use cannot drop
/// the lock from under the code that took it.
#[must_use]
pub(crate) fn lock() -> bool {
    let me = crate::smp::core_index() + 1;
    for _ in 0..LOCK_SPINS {
        match CONSOLE_LOCK.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(owner) if owner == me => return false,
            Err(_) => core::hint::spin_loop(),
        }
    }
    CONSOLE_LOCK.swap(me, Ordering::Acquire);
    true
}

/// Releases the console lock if `acquired` says this core's `lock` took it.
pub(crate) fn unlock(acquired: bool) {
    if !acquired {
        return;
    }
    let me = crate::smp::core_index() + 1;
    let _ = CONSOLE_LOCK.compare_exchange(me, 0, Ordering::Release, Ordering::Relaxed);
}

/// Lifts the console server's cursor (an inverted framebuffer cell) while
/// the kernel's own console draws, when that console is the framebuffer:
/// only then does a kernel line land on the server's screen. On a
/// byte-stream console (QEMU's UART, the Pi's PL011, with `cond` on the
/// framebuffer beside it) the cursor stays where it is and nothing is paid.
/// Console lock held by the caller.
fn lift_cursor_if_drawing() -> Option<(usize, usize)> {
    match unsafe { (*CONSOLE.get()).as_ref() } {
        Some(Console::Framebuffer(_)) => crate::fbdev::lift_cursor(),
        _ => None,
    }
}

/// When set, ordinary [`print`]/[`println`] output is suppressed - the
/// "kernel console goes quiet once `cond` owns the screen" handoff.
/// `main` sets it only on a framebuffer-only platform where the userland
/// console server (`cond`) is loaded and rendering to the same
/// framebuffer the kernel's own `fbconsole` would (Parallels); there,
/// kernel operational logs (`task N exited`, the USB/mount diagnostics,
/// ...) would otherwise render at the kernel `fbconsole`'s stale cursor
/// and corrupt `cond`'s output. On a byte-stream console (QEMU's UART)
/// this stays off - those logs interleave harmlessly and are useful for
/// dev. Fault reports bypass it entirely via [`print_force`] - a fault is
/// worth showing even if it overwrites the server's screen.
static CONSOLE_QUIET: AtomicBool = AtomicBool::new(false);

/// Installs `console` as the global console. Must only be called after
/// `exit_boot_services`, and only once.
pub fn install(console: Console) {
    unsafe {
        *CONSOLE.get() = Some(console);
    }
}

/// Whether the installed console renders to a framebuffer (as opposed to
/// a byte stream) - the case where the kernel and the userland console
/// server share a screen and the kernel needs to go quiet. Used by `main`
/// to decide whether to arm [`set_quiet`].
pub fn is_framebuffer() -> bool {
    matches!(unsafe { (*CONSOLE.get()).as_ref() }, Some(Console::Framebuffer(_)))
}

/// Silence ([`true`]) or restore ([`false`]) ordinary kernel console
/// output - see [`CONSOLE_QUIET`].
pub fn set_quiet(quiet: bool) {
    CONSOLE_QUIET.store(quiet, Ordering::Relaxed);
}

/// Writes to the global console if one has been installed, unless the
/// console has been quieted ([`set_quiet`]); silently does nothing when
/// there's no console yet (e.g. a fault before discovery/`install` ran).
/// The boot log's ring gets the line either way.
pub fn print(args: fmt::Arguments) {
    emit(!CONSOLE_QUIET.load(Ordering::Relaxed), args);
}

/// Like [`print`], but ignores [`set_quiet`] - for fault reports, which
/// must reach a console even after the kernel has otherwise gone quiet.
pub fn print_force(args: fmt::Arguments) {
    emit(true, args);
}

fn emit(show: bool, args: fmt::Arguments) {
    with_console(show, |sink| {
        let _ = fmt::Write::write_fmt(sink, args);
    });
}

/// Every write to the console goes through here: the lock taken (or found
/// held by this core), the console server's cursor lifted when this console
/// draws on its screen, the write, the cursor back, the lock released if it
/// was taken here. The one place the sequence is spelled, so a writer cannot
/// drop a step of it. The write goes to the boot log's ring always
/// (`bootlog.rs`) and to the console when `show` and one is installed, so
/// the record holds what a quiet console or a missing one did not show.
fn with_console(show: bool, write: impl FnOnce(&mut Sink)) {
    let held = lock();
    let lifted = if show { lift_cursor_if_drawing() } else { None };
    let console = if show { unsafe { (*CONSOLE.get()).as_mut() } } else { None };
    write(&mut Sink { console });
    crate::fbdev::restore_cursor(lifted);
    unlock(held);
}

/// Where [`with_console`]'s write goes: the ring, then the console if any.
/// The one writer of either, so a byte cannot reach one and not the other.
struct Sink<'a> {
    console: Option<&'a mut Console>,
}

impl Sink<'_> {
    fn write_out(&mut self, bytes: &[u8]) {
        crate::bootlog::record(bytes);
        if let Some(console) = self.console.as_mut() {
            console.write_out(bytes);
        }
    }
}

impl fmt::Write for Sink<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.write_out(s.as_bytes());
        Ok(())
    }
}

macro_rules! println {
    ($($arg:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}

pub(crate) use println;

/// [`println`] that bypasses [`set_quiet`] (via [`print_force`]) - the
/// fault handlers' reporting macro.
macro_rules! println_force {
    ($($arg:tt)*) => {
        $crate::console::print_force(format_args!("{}\n", format_args!($($arg)*)))
    };
}

pub(crate) use println_force;

/// Writes one byte to the global console if one has been installed (a
/// bare `\n` as `\r\n`, [`Console::write_out`]); silently does nothing
/// otherwise, same as [`print`].
pub fn putc(byte: u8) {
    write_bytes(core::slice::from_ref(&byte));
}

/// Writes a batch of bytes under the lock once: `CON_WRITE`'s path and
/// `PUTC`'s, so another core's line cannot land inside `cond`'s escape
/// sequence and a batch costs two atomic operations rather than two per
/// byte. Translated by [`Console::write_out`], the console's one ONLCR: a
/// file's lines end in a bare LF, and `cat` and every filter pass them
/// through untouched, so before 2026-11-05 they stepped down a serial
/// terminal one column further each line. Only the console is translated:
/// files, pipes and the network never pass here. `sys/termios.h` reports it
/// as OPOST and ONLCR set.
pub fn write_bytes(bytes: &[u8]) {
    with_console(true, |sink| sink.write_out(bytes));
}

/// Non-blocking read of one byte from the global console. `None` if there
/// is no console installed yet, or there is one but nothing is waiting.
pub fn read_byte() -> Option<u8> {
    unsafe { (*CONSOLE.get()).as_mut() }.and_then(Console::read_byte)
}

/// Whether a console has been installed yet - used by `main.rs` to decide
/// whether a later fallback mechanism (virtio-console, then the
/// framebuffer console) still needs to try.
pub fn is_installed() -> bool {
    unsafe { (*CONSOLE.get()).is_some() }
}
