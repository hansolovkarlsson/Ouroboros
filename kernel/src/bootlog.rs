//! The boot log's ring in the kernel (`docs/roadmap/roadmap-boot-log.md`,
//! step 1): every byte the console is given, kept in a `logring::LogRing` in
//! `.bss`, from the kernel's first log line on.
//!
//! Two writers fill it, both under the console lock, so another core's
//! write cannot land inside one:
//!
//! - **After the exit**, `console.rs`'s `with_console`: the kernel's own
//!   lines, the fault reporters', `PUTC` and `CON_WRITE` (on a byte-stream
//!   console, everything `cond` writes for the shell and the servers). It is
//!   written whether or not the console shows it: `set_quiet` silences the
//!   console, not the record, and a line printed before any console is
//!   installed is kept too.
//! - **Before the exit**, [`Logger`], the kernel's `log::Log`, which replaces
//!   the uefi crate's logger (its `logger` feature is off). It formats each
//!   record once, in the uefi logger's own shape (`[ INFO]:  src/main.rs@203:
//!   ...`, so a serial capture reads as it did), and hands it to the
//!   firmware's console and to the ring. [`firmware_console_off`] cuts the
//!   firmware's half just before the exit, as the uefi logger's own `disable`
//!   did, so a `log::*` after it reaches the ring alone; the rule that the
//!   kernel makes no such call stands (CLAUDE.md).
//!
//! The ring holds bytes as they were given, before `Console::write_out`
//! turns a bare `\n` into `\r\n`. [`read`] is how it is read (step 2):
//! the `LOG_READ` syscall, answered to `fsd` alone, which serves it as
//! `/proc/log`. QEMU's monitor also dumps it from memory at the address the
//! kernel prints ([`announce`]), the observer `make test-boot-log` lays
//! beside the serial capture.
//!
//! A write [`record`] turns away is counted in [`DROPPED`], and the next
//! write that gets in puts a line in the ring first, `[boot log: N bytes
//! not recorded]`: the bytes have no offsets, so a reader learns of them
//! where they were lost, in the text, and not from a count it would have to
//! place.
//!
//! Not in the ring: the firmware's own output, a `uefi::println!` (the uefi
//! crate's panic handler before the exit; `sdscan.rs`'s `\SDDUMP` hex), and
//! the early fault reporter, which writes a `Console` of its own before the
//! exit and halts.

use core::fmt::{self, Write};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};

use logring::LogRing;
use uefi::proto::console::text::Output;

use crate::console;
use crate::synccell::SyncCell;

/// The ring's size, D1: 256 KB, of which the first [`HEAD`] are kept whole.
pub const SIZE: usize = 256 * 1024;
/// The boot's bytes, never overwritten: a boot to the login prompt is about
/// 10.5 KB on the Pi (roadmap-boot-log.md, "What is known").
pub const HEAD: usize = 64 * 1024;

type Ring = LogRing<SIZE, HEAD>;

/// The ring. Class E (console): written by [`record`] alone, under the
/// console lock and [`WRITING`].
static LOG: SyncCell<Ring> = SyncCell::new(Ring::new());

/// Whether a [`record`] is inside the ring. Class E. The console lock is not
/// enough on its own: a writer that waits out `LOCK_SPINS` takes the lock
/// over from a holder still writing (`console::lock`), and a fault taken
/// inside a record on one core finds the lock its own and prints. Either
/// would put two writers in the ring at once, corrupting it and its count.
/// This flag lets one in; the other's bytes are dropped from the ring (the
/// console still shows them) and counted in [`DROPPED`] (the review of
/// step 1).
static WRITING: AtomicBool = AtomicBool::new(false);

/// Bytes [`record`] dropped because another writer, or a reader, was inside
/// the ring. Class E.
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// How much of [`DROPPED`] the ring has a marker line for. Class E: read and
/// written by [`record`] alone, under [`WRITING`].
static MARKED: AtomicU64 = AtomicU64::new(0);

/// `bytes` into the ring. The caller holds the console lock (`console::lock`),
/// which orders the writes of different cores; [`WRITING`] makes each one
/// whole, dropping a write that would overlap another (or a [`read`])
/// rather than mixing the two.
pub(crate) fn record(bytes: &[u8]) {
    if WRITING.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        DROPPED.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        return;
    }
    // SAFETY: WRITING is held, so this is the ring's one writer (see `LOG`).
    let ring = unsafe { &mut *LOG.get() };
    // Bytes turned away since the last marker: said in the ring, before
    // these, where they were lost.
    let dropped = DROPPED.load(Ordering::Relaxed);
    let marked = MARKED.load(Ordering::Relaxed);
    if dropped > marked {
        let mut line = [0u8; logring::view::MARKER_MAX];
        let n = logring::view::dropped_marker(dropped - marked, &mut line);
        ring.write(&line[..n]);
        MARKED.store(dropped, Ordering::Relaxed);
    }
    ring.write(bytes);
    WRITING.store(false, Ordering::Release);
}

/// The ring from `offset` into `out` (`LOG_READ`), or `None` when a writer
/// is inside it: a console lock taken over, or a fault printing on another
/// core. Takes the console lock as a writer does, so an ordinary write
/// waits for the copy rather than being turned away, and [`WRITING`], so
/// one that does not wait is turned away (and marked) rather than mixed
/// with the copy.
pub(crate) fn read(offset: u64, out: &mut [u8]) -> Option<logring::Read> {
    let held = console::lock();
    let got = if WRITING.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
        // SAFETY: WRITING is held, so no writer is in the ring (see `LOG`).
        let read = unsafe { (*LOG.get()).read(offset, out) };
        WRITING.store(false, Ordering::Release);
        Some(read)
    } else {
        None
    };
    console::unlock(held);
    got
}

/// Prints where the ring is, for the rig that reads it from memory: its
/// address (the identity map makes it the physical one too), its size, the
/// kept head, and where in it the count written lies (`LogRing::WRITTEN_AT`).
pub fn announce() {
    console::println!(
        "Ouroboros kernel: boot log ring at {:#x}, {} bytes, the first {} kept, count at +{}",
        LOG.get() as u64,
        SIZE,
        HEAD,
        Ring::WRITTEN_AT
    );
}

/// The kernel's `log::Log`, in place of the uefi crate's: see the module doc.
struct Logger {
    /// The firmware's console, until [`firmware_console_off`].
    firmware: AtomicPtr<Output>,
}

/// Class E (console): its one field is set once at [`init`] and cleared once
/// at [`firmware_console_off`], both before the exit on the boot core.
static LOGGER: Logger = Logger { firmware: AtomicPtr::new(ptr::null_mut()) };

/// Installs [`Logger`]. Called once, first thing in `kernel_main`, where
/// `uefi::helpers::init` was. Panics, as that did, if the firmware has no
/// console or a logger is already set.
pub fn init() {
    uefi::system::with_stdout(|out| LOGGER.firmware.store(out as *mut Output, Ordering::Release));
    log::set_logger(&LOGGER).expect("bootlog::init: a logger was already set");
    log::set_max_level(log::STATIC_MAX_LEVEL);
}

/// Stops the logger writing to the firmware's console. Called just before
/// `exit_boot_services`, after which the firmware's console is gone.
pub fn firmware_console_off() {
    LOGGER.firmware.store(ptr::null_mut(), Ordering::Release);
}

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let held = console::lock();
        // SAFETY: the pointer is the firmware's console, set at `init` and
        // cleared before the exit, so it is live whenever it is non-null.
        let firmware = unsafe { self.firmware.load(Ordering::Acquire).as_mut() };
        let mut tee = Tee { firmware };
        let _ = Decorated::write(
            &mut tee,
            record.level(),
            record.args(),
            record.file().unwrap_or("<unknown file>"),
            record.line().unwrap_or(0),
        );
        console::unlock(held);
    }

    fn flush(&self) {}
}

/// The ring, and the firmware's console while there is one.
struct Tee<'a> {
    firmware: Option<&'a mut Output>,
}

impl Write for Tee<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        record(s.as_bytes());
        if let Some(out) = self.firmware.as_mut() {
            let _ = out.write_str(s);
        }
        Ok(())
    }
}

/// A record in the uefi crate's logger's shape, so a capture reads as it did
/// before this logger replaced it: `[LEVEL]: FILE@LINE: message`, the level
/// right-aligned in 5, the file in 12, the line in at least 3 digits, and a
/// message's later lines each opened by its level alone. Copied from
/// `uefi::helpers::logger::DecoratedLog` (uefi 0.39), which is private.
struct Decorated<'w, 'a, W: Write> {
    writer: &'w mut W,
    level: log::Level,
    at_line_start: bool,
    file: &'a str,
    line: u32,
}

impl<'w, 'a, W: Write> Decorated<'w, 'a, W> {
    fn write(writer: &'w mut W, level: log::Level, args: &fmt::Arguments, file: &'a str, line: u32) -> fmt::Result {
        let mut decorated = Self { writer, level, at_line_start: true, file, line };
        writeln!(decorated, "{}", *args)
    }
}

impl<W: Write> Write for Decorated<'_, '_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut lines = s.lines();
        let first = lines.next().unwrap_or("");
        if self.at_line_start {
            write!(self.writer, "[{:>5}]: {:>12}@{:03}: ", self.level, self.file, self.line)?;
            self.at_line_start = false;
        }
        write!(self.writer, "{first}")?;
        for line in lines {
            write!(self.writer, "\n{}: {line}", self.level)?;
        }
        if s.ends_with('\n') {
            writeln!(self.writer)?;
            self.at_line_start = true;
        }
        Ok(())
    }
}
