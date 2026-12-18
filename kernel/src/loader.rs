//! Loads a userland program from the ESP into an EL0-accessible buffer,
//! entirely during the UEFI boot-services window (before
//! `exit_boot_services`). There is no runtime disk driver yet, and won't
//! be for a while: see `docs/processes.md` for the full design and why
//! this is a deliberate, documented shortcut rather than a placeholder for
//! "fix later" carelessness.
//!
//! Which program to load is read from a tiny one-line config file rather than
//! hardcoded, so the shell (or, eventually, whatever else gets loaded this way)
//! can be swapped by editing a file on the ESP, no kernel rebuild required.
//! That was the actual "configuration" that milestone was about.
//!
//! ## A real ELF loader now, not a flat-binary `memcpy`: the relocating
//! ## loader milestone
//!
//! Every userland program used to be a flat, position-*dependent* binary:
//! linked at a fixed base of `0x0`, copied byte-for-byte to wherever
//! `boot::allocate_pages` happened to place it, with no relocation step to
//! fix the mismatch. That was this project's single most-repeated bug
//! class: `core::fmt`'s argument-dispatch table and slice/literal
//! comparisons both crashed for the identical reason (a data *pointer*
//! baked in for the wrong base address), previously avoided only by
//! hand-discipline ("don't do that"), not actually fixed. This module now
//! parses real ELF64: walks `PT_LOAD` program headers to know what to copy
//! where, and processes `R_AARCH64_RELATIVE` self-relocations in
//! `.rela.dyn` against wherever the program actually landed.
//!
//! Hand-rolled, not a crate, matching this project's established
//! discipline (`acpi.rs`/`madt.rs`/`fat32.rs` all hand-roll their formats
//! rather than pull in a library, since each is simple enough on its own
//! terms to justify it). ELF64's header, program headers, section headers,
//! and `Elf64_Rela` entries are all small, fixed-offset structs, the same
//! category of "simple enough" this project has repeatedly judged in favor
//! of hand-rolling. This module runs entirely before `exit_boot_services`,
//! so `alloc` is fully available here (unlike `fat32.rs`), a real,
//! worth-noting difference in constraints from every other hand-rolled
//! parser in this codebase, though this parser doesn't lean on it much.
//!
//! **Deliberately narrow in scope, matching this project's "narrowest
//! useful case" discipline:** only `R_AARCH64_RELATIVE` self-relocations
//! are supported: this project has no shared libraries and no imported
//! symbols to resolve, so no other relocation type should ever
//! legitimately appear, and one does show up unexpectedly, that's a hard
//! error, not a silently-ignored one. No W^X segment permission
//! separation (still one combined RWX EL0 region, same as before this
//! milestone, a separately-tracked, pre-existing weakness this work
//! doesn't attempt to solve). No dynamic linking, no `PT_INTERP` support
//! (the build passes `--no-dynamic-linker` for exactly this reason).
//!
//! **A real, hard-won toolchain constraint, confirmed by direct
//! experiment, not guessed:** userland programs must be built in
//! `--release`, not debug. A debug build fails to *link* at all under the
//! new position-independent model: `rust-lld` rejects an
//! `R_AARCH64_ABS64` relocation inside
//! `core::fmt::builders::PadAdapter`, pulled in from the prebuilt (not
//! rebuilt-per-project, see `rust-toolchain.toml`) `libcore.rlib` by
//! ordinary debug-build panic/bounds-check formatting machinery, which
//! that prebuilt rlib was never compiled with `-C relocation-model=pic`
//! support for. A release build's optimizer eliminates enough of that
//! code that the poisoned object code never gets pulled into the link at
//! all. See the Makefile's `SHELL_ELF`/`shell-bin` comments for where
//! this is actually enforced. Not something `-Z build-std` would be worth
//! reintroducing a nightly-toolchain dependency to work around (see
//! `rust-toolchain.toml`'s own "no nightly, no `-Z build-std` needed").
//!
//! ## Why the loaded region is over-allocated and trimmed to a 2MB boundary
//!
//! `mmu.rs` gives a task's EL0 region fine-grained (4KB page) access by
//! splitting exactly one 2MB L2 slot into an L3 sub-table. That only works
//! if the whole region fits inside a single 2MB-aligned slot, true by
//! construction for the old compile-time `#[repr(align(N))]` EL0 statics,
//! but `boot::allocate_pages` only guarantees 4KB (page) alignment, so a
//! multi-page region loaded this way could easily straddle a 2MB boundary
//! depending on where the allocator happens to put it. Rather than
//! generalizing `mmu.rs` to handle a region spanning multiple L2 slots,
//! [`load`] asks for `size + 2MB` worth of pages, then frees whatever
//! falls before/after the first 2MB-aligned address inside that range,
//! guaranteeing the final region can't straddle a slot, the same
//! invariant the old static got for free from its alignment. Costs up to
//! just under 2MB of transiently-allocated-then-freed memory at boot; RAM
//! is abundant enough (512MB in the QEMU config) for this to not matter.
//! Unaffected by the switch to real ELF loading - this trick only ever
//! cared about the *total* region size, however that size gets derived.
//!
//! Alignment is only HALF the invariant. A 2MB-aligned region that is
//! itself larger than 2MB straddles the next slot regardless, and that is
//! exactly what a large `.bss` produces (memory size, not file size, so
//! the staging bound never sees it): on 2026-09-13 a 1.9MB `.bss` gave a
//! two-slot region and `mmu.rs` aliased the first slot onto the second,
//! so the program executed zeros at its own base. The other half is
//! therefore [`elf_region_size`]'s bound: code pages plus the fixed tail
//! must not exceed `SLOT_PAGES`, else `LoaderError::RegionTooLarge`. Both
//! halves are needed by every loading path, the runtime one
//! (`tasks::allocate_runtime_region` rounds to `SLOT_ALIGN`) as much as
//! this boot-time one; `mmu.rs`'s `build_view` checks containment itself
//! and refuses a region that fails, so a path that forgets fails loudly.

use alloc::string::String;
use core::mem::size_of;
use core::ptr::NonNull;

use crate::exceptions::Context;

use uefi::boot::{self, AllocateType, MemoryType, PAGE_SIZE};
use uefi::fs::FileSystem;
use uefi::CString16;

/// Fixed for now, not itself configurable - has to live somewhere the
/// kernel knows to look without already having read a config file to find
/// it. Everything downstream of this one path is configuration-driven.
///
/// `ORBS`, not `OUROBOROS` - the full project name is 9 characters, one
/// over FAT's 8.3 short-name limit. Real FAT32 formatters store any
/// longer name in a long-filename (LFN) entry alongside a mangled 8.3
/// alias (`OUROBO~2`) for compatibility, and `fat32.rs`'s runtime reader
/// doesn't parse LFN entries - so a 9-letter directory name here would
/// make this same path unreachable by the shell's own `cd`/`ls`. This
/// project controls the name, so it's the name that gives, not a parser
/// feature added just to accommodate one avoidable 9-letter directory.
/// (The truncation was first `OUROBORO` - exactly 8 characters - then
/// renamed to the tidier `ORBS` abbreviation.)
const CONFIG_PATH: &str = "\\EFI\\ORBS\\INIT.CFG";

// 40KB (10 pages) today; the paragraphs below are the history of how it
// got there. Started at 8KB (2 pages) - but the stack guard page (below)
// immediately caught the shell's own `exec` path overflowing 8KB by ~32 bytes
// (`cmd_exec` -> `spawn_path` -> `fs_call`'s 768+768-byte request/reply
// buffers + staging + the call chain), a real, silent, pre-existing
// overflow into the top of the code region that had gone unnoticed because
// nothing was mapped to fault on it. Grown to 16KB to give that path
// comfortable headroom.
//
// Grown again to 24KB (6 pages) once the network server (`netd`) appeared:
// its client ops (ping/resolve/fetch) and TCP server nest several 1600/2048
// -byte frame buffers down one call chain (serve -> handle_* -> arp/tcp/dns),
// sitting right at the 16KB edge - a later change (the flow-control drain
// loop) tipped `ping` over it into the guard page (a clean fault, caught, not
// silent - exactly what the guard is for). netd is the most stack-hungry
// program; 24KB gave it margin.
//
// Grown again to 32KB (8 pages) when netd gained concurrent connections: its
// serve() frame now permanently holds MAX_CONNS TcpConns (each ~2.3KB, a 2KB
// response-prefix buffer dominating), and a client op (ping/resolve/fetch)
// nests its own ~5KB TCP/DNS buffers on top of that - which overflowed 24KB
// (caught, again, by the guard). All regions grow 8KB; RAM is ample.
//
// Grown again to 40KB (10 pages) for the client-side export SESSION (Decision
// 4 of docs/roadmap/roadmap-fid-verbs.md): a remote fid verb from a C program
// nests one call level DEEPER than the path-based client ops (serve -> drain
// -> handle_client -> handle_rmount -> session_rmount -> find_or_open ->
// client_connect, each its own frame), so its ~1600-byte packet buffers ran
// ~1-3KB past the 32KB edge where the one-shot path just fit. Caught by the
// guard, same as every prior growth; +8KB again, RAM still ample. This
// growth once left a second copy of this number behind in `mmu.rs`, which
// misplaced the guard (docs/postmortems/true-when-written-postmortem.md);
// there is one copy now, and `guard_page_addr` below is what `mmu.rs` asks.
// 14 pages (56 KB). Was 12 (48 KB), grown from 10 (40 KB) for the async
// remote mount's parked path-verb table (docs/roadmap/roadmap-async-rmount.md,
// steps 0-1), itself grown from 8 (32 KB) for the held client session
// (docs/roadmap/roadmap-fid-verbs.md). Step 2 of the async plan moves the held
// session onto that same parked engine: each of the three session slots is now
// a whole `SessionConn` (2896 bytes measured - its send/recv buffers plus the
// held-verb buffer) RESIDENT on `serve`'s frame, where the old `ClientSession`
// held no buffers at all (a round trip borrowed the caller's). ~8.5 KB more
// resident under the deep `cpu`-run chain (`handle_run` -> `tcp_run`) that is
// already at the guard page - the exact chain #147's re-entrant refusal exists
// for. Measured on the two-node ext2 rig (scripts/test-reentrant-session.sh),
// not reasoned (the plan's finding 5 said so): at 48 KB `tcp_run`'s own
// prologue overflowed 704 bytes into the guard page (far_el1 in the guard, a
// clean EL0 fault). +2 pages restores the ~7 KB headroom step 1 had. Step 3 of
// the plan removes the re-entrant run path and can hand these back. Global
// (every task's stack), which is fine: more headroom everywhere, and a 2 MB
// slot swallows 56 KB.
//
// STEP 3 WAS EXPECTED TO HAND THESE TWO PAGES BACK AND DOES NOT. The plan said
// removing the re-entrant run path would let the stack come down again, and
// `tcp_run`'s ~4 KB frame did leave the tree. Measured on the two-node rig at
// 48 KB anyway: netd still faults, now 1936 bytes into the guard page, in
// `caller_name` beneath `park_run`. Deleting the deepest function did not make
// the deepest CHAIN shallower, because what dominates is no longer a transient
// frame at all - it is step 2's RESIDENT tables on `serve`'s frame, which
// every chain stands on. Two further attempts to buy the page back were
// measured and both refused: `#[inline(never)]` on `park_run` made it WORSE
// (3072 bytes over, since inlining had been overlapping its buffers with
// handle_client's fetch/resolve ones), and sharing one reply buffer in
// `service_remotes` changed this chain not at all. 14 stays; the pages come
// back when the resident tables shrink, not when a function is deleted.
// What 14 leaves is not written here, where it went stale once (the "~6.3 KB"
// this comment gave was 2.5 KB by 2026-11-10): it is a reading,
// `/proc/4/stackfree`, which `make test-async-rmount` reports at the end of
// each boot. Since 2026-11-11 netd's resident tables are in its heap region
// and its deepest chain leaves 37,296 bytes; the shallowest program is fsd
// (13,904 left), by `make check-stack-chains`, which fails a build that
// leaves under 4,096. 14 was not lowered: what fsd needs is the question.
const STACK_PAGES: u64 = 14;
/// One inaccessible guard page between the heap and the stack. The stack
/// grows down from the top of the region; an overflow past the
/// `STACK_PAGES` stack lands in this page, which `mmu.rs` maps EL1-only,
/// taking a clean EL0 fault instead of silently corrupting the heap and
/// code below. `pub(crate)` only so `mmu.rs`'s `build_view`, which maps
/// exactly one page, can pin that assumption with a compile-time assert.
/// See `guard_page_addr` below and the stack-guard milestone writeup.
pub(crate) const GUARD_PAGES: u64 = 1;
/// A fixed heap allowance per program, between the code and the guard page
/// (`[code][heap][guard][stack]`). Programs can't use `alloc`'s
/// collections - prebuilt `liballoc` has `R_AARCH64_ABS64` relocations a
/// PIE link rejects, and rebuilding it (`-Z build-std`) is nightly-only,
/// off-limits on this stable-only project - so this is a raw buffer a
/// program reads/writes via a `&mut [u8]` (reported by the `heap_info`
/// syscall), not a `GlobalAlloc`-backed heap. It lets a program hold data
/// far larger than its stack (`STACK_PAGES`): the shell backs its redirect/pipe
/// capture with it, so `cat big > file` captures the whole file instead of
/// refusing. 1 MiB since 2026-10-05 (256 KiB before): Proem's preprocessor
/// holds 342 KB live for `libc/picodemo.c` and 667 KB for its C11-header
/// test, on top of picolibc's own (`docs/handoffs/` from Proem,
/// heap-growth). A spawned program's region is rounded to a whole slot
/// already, so there it costs no RAM; a boot-loaded one (`fsd`, `cond`,
/// `netd`, `accountd`, the shell) frees the rest of its slot to the
/// firmware, so each keeps 768 KiB more than with 256 KiB. In code room,
/// 512 pages less this tail leaves 241 for a program's image
/// (`HEAP_INFO_IMAGE_MAX`), against about 140 KiB for the largest, `netd`.
const HEAP_PAGES: u64 = 256;
/// 2MB: the L2 slot `mmu.rs` splits into pages for a task's EL0 view, so
/// the bound every region must fit (see the module doc comment). One
/// definition, read by `tasks.rs`'s runtime region allocator (whose
/// rounding is what makes "size fits a slot" mean "fits ONE slot") and
/// pinned to `mmu.rs`'s own slot size by a compile-time assert there.
pub(crate) const SLOT_ALIGN: u64 = 0x20_0000;
/// The slot in pages: the one bound `elf_region_size` checks against, the
/// figure its refusal prints, and what the tail is pinned below. Also the
/// capacity of the L3 table `mmu.rs` fills for a view, which pins it to
/// its own `ENTRIES_PER_TABLE`.
pub(crate) const SLOT_PAGES: u64 = SLOT_ALIGN / PAGE_SIZE as u64;

/// The fixed tail every loaded program's region ends in, in pages:
/// `[heap][guard][stack]`, stack at the top (`sp_el0 = base + size`). The
/// code sits below it. Every function that derives an address from this
/// layout (`heap_area`, `stack_area`, `guard_page_addr`, `elf_region_size`)
/// reads these same three constants, so the layout is stated once; nothing
/// outside this module restates it.
const TAIL_PAGES: u64 = HEAP_PAGES + GUARD_PAGES + STACK_PAGES;

/// The tail alone must leave room for at least one page of code inside a
/// slot, or `elf_region_size`'s slot check below refuses every program.
/// Pinned where a heap or stack growth would trip it at `make build`.
const _: () = assert!(
    TAIL_PAGES < SLOT_PAGES,
    "the fixed [heap][guard][stack] tail leaves no room for code in a 2MB region slot"
);

/// The most a program's loaded image may occupy, in bytes: the slot minus
/// the tail. Reported to userland as `HEAP_INFO_IMAGE_MAX`, so the number
/// the shell prints when `spawn` refuses an image is the one
/// `elf_region_size` enforces, with no literal anywhere to keep in step.
pub(crate) const fn image_max() -> u64 {
    (SLOT_PAGES - TAIL_PAGES) * PAGE_SIZE as u64
}

/// The tail of one region, resolved to addresses: `[heap][guard][stack]`
/// up to the region's end. The ONE place the tail's geometry is turned
/// into addresses; `heap_area`, `stack_area` and `guard_page_addr` are
/// projections of it, so a layout change (a wider guard, a red zone) is
/// made here once rather than kept in step across three helpers.
struct Tail {
    heap: (u64, u64),
    guard: u64,
    stack: (u64, u64),
}

/// `None` for a region too small to hold the tail at all (the idle task's
/// single page); every loaded program's region holds it by construction
/// (`elf_region_size` adds it).
fn tail(base: u64, size: u64) -> Option<Tail> {
    let page = PAGE_SIZE as u64;
    if size < TAIL_PAGES * page {
        return None;
    }
    let end = region_end(base, size);
    let stack_base = end - STACK_PAGES * page;
    let guard = stack_base - GUARD_PAGES * page;
    let heap_base = guard - HEAP_PAGES * page;
    Some(Tail { heap: (heap_base, HEAP_PAGES * page), guard, stack: (stack_base, STACK_PAGES * page) })
}

/// The heap area `(base, size)` inside a loaded program's region, or
/// `(0, 0)` for a region with no tail. Used by the `heap_info` syscall.
pub(crate) fn heap_area(base: u64, size: u64) -> (u64, u64) {
    tail(base, size).map_or((0, 0), |t| t.heap)
}

/// The stack `(base, size)` inside a loaded program's region: the stack
/// pointer starts at `base + size` and grows down towards the guard page.
/// `(0, 0)` for a region with no tail. Reported by `heap_info`'s
/// `HEAP_INFO_STACK_*` fields so a program that measures its own stack
/// (`/bin/edtest`) asks the loader for the extent instead of restating
/// `STACK_PAGES` - a restated copy went stale once and silently disabled
/// that measurement.
pub(crate) fn stack_area(base: u64, size: u64) -> (u64, u64) {
    tail(base, size).map_or((0, 0), |t| t.stack)
}

/// The byte a loaded program's whole stack holds before its first
/// instruction ([`populate_region`] paints it), so the lowest address the
/// program ever wrote can be found afterwards: [`stack_untouched`]. Zero
/// would not do, though the region is zeroed anyway: a frame's zeroed buffer
/// would read as never reached, and `netd`'s deepest frames hold several.
/// A byte of this value written at the deepest point of a run is the one
/// write the count cannot see, so a program that paints its own stack to
/// measure a part of a run (`/bin/edtest`) uses another byte.
const STACK_PAINT: u8 = 0xA5;

/// How many bytes at the low end of the stack in region `(base, size)` still
/// hold [`STACK_PAINT`]: the stack the program has never written since it was
/// loaded, its low-water headroom (`TASK_STACK_FREE`). `None` for a region
/// with no stack (the idle task's page, an ended task's `(0, 0)`).
///
/// A count of writes, not of where the stack pointer went: a frame that
/// reserved a buffer and never wrote its low end is counted only as deep as
/// it wrote. Read with no lock on the task: on another core it may be
/// writing its stack as this reads, and the answer is then the mark of a
/// moment ago.
///
/// # Safety
/// `(base, size)` must be a region [`populate_region`] loaded and nothing
/// has freed, as a live task's `tasks::task_region` is.
pub(crate) unsafe fn stack_untouched(base: u64, size: u64) -> Option<u64> {
    let (stack_base, stack_size) = tail(base, size)?.stack;
    const WORD: u64 = u64::from_ne_bytes([STACK_PAINT; 8]);
    let mut n = 0u64;
    // Eight bytes a read while whole words of paint stand (the stack is
    // whole pages, so word reads are aligned and end at its end), then the
    // bytes of the first word that is not: the call runs under the kernel
    // lock, any task may make it, and a stack hardly used is nearly all
    // paint.
    // SAFETY: the stack lies inside the region, which the caller holds
    // loaded; volatile reads, since the task may be writing it.
    while n + 8 <= stack_size && unsafe { core::ptr::read_volatile((stack_base + n) as *const u64) } == WORD {
        n += 8;
    }
    while n < stack_size && unsafe { core::ptr::read_volatile((stack_base + n) as *const u8) } == STACK_PAINT {
        n += 1;
    }
    Some(n)
}

/// The stack guard page's address for an EL0 region, or `None` for a
/// region with no tail. `mmu.rs`'s `build_view` maps that one page
/// EL1-only so a stack overflow into it faults cleanly. Lives here rather
/// than in `mmu.rs` so the layout has one owner: `mmu.rs` used to derive
/// this address itself from its own copy of `STACK_PAGES`, kept equal by a
/// `must match loader.rs` comment, and the one time the loader's copy grew
/// alone the guard landed mid-stack
/// (docs/postmortems/true-when-written-postmortem.md).
pub(crate) fn guard_page_addr(region: (u64, u64)) -> Option<u64> {
    tail(region.0, region.1).map(|t| t.guard)
}

/// Generous headroom, not a real limit this project has ever come close
/// to: the default shell has 6 program headers (3 `PT_LOAD` plus
/// `PT_DYNAMIC`/`PT_GNU_RELRO`/`PT_GNU_STACK`, confirmed directly via
/// `llvm-readobj -l` during the relocating-loader milestone).
///
/// A fixed array, not `Vec` - `parse_program_headers` runs from both the
/// boot-services-only path (`load()`, where `alloc` is fine) and the
/// runtime `spawn` syscall path (`syscall.rs`, long after
/// `exit_boot_services` has made the global allocator permanently
/// invalid). This distinction is a real bug this project found by
/// testing, not by review: the first real test of runtime `spawn` hung
/// silently, no exception and no abort, isolated via temporary debug
/// prints to a `Vec` allocation inside what's now this function - the
/// boot-services-backed global allocator doesn't fail cleanly once boot
/// services are gone, it just hangs.
const MAX_PROGRAM_HEADERS: usize = 16;

// ELF64 constants - cross-checked against the AArch64 ELF psABI and
// generic ELF64 spec, not transcribed from memory alone: `e_machine`
// EM_AARCH64 = 183 and `R_AARCH64_RELATIVE` = 1027 are the two most
// easily-mistyped values here, both independently confirmed against this
// project's own build output during scoping (`llvm-readobj -r`/`-h`
// showed exactly these, by name, for a real linked binary).
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_DYN: u16 = 3;
const EM_AARCH64: u16 = 183;
const PT_LOAD: u32 = 1;
const R_AARCH64_RELATIVE: u32 = 1027;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ElfHeader {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ProgramHeader {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SectionHeader {
    sh_name: u32,
    sh_type: u32,
    sh_flags: u64,
    sh_addr: u64,
    sh_offset: u64,
    sh_size: u64,
    sh_link: u32,
    sh_info: u32,
    sh_addralign: u64,
    sh_entsize: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rela {
    r_offset: u64,
    r_info: u64,
    r_addend: i64,
}

#[derive(Debug)]
pub enum LoaderError {
    Protocol(uefi::Error),
    Config(uefi::fs::Error),
    ConfigNotUtf8,
    ConfigEmpty,
    PathEncoding,
    Program(uefi::fs::Error),
    ProgramEmpty,
    /// [`FSD_PATH`] couldn't be read - kept distinct from [`LoaderError::Program`]
    /// so the boot log doesn't misleadingly blame `INIT.CFG` for a
    /// missing filesystem server.
    Fsd(uefi::fs::Error),
    /// [`CON_PATH`] couldn't be read - kept distinct from
    /// [`LoaderError::Program`]/[`LoaderError::Fsd`] so a missing console
    /// server is named for what it is.
    Cond(uefi::fs::Error),
    /// [`NET_PATH`] couldn't be read - kept distinct so a missing network
    /// server is named for what it is.
    Netd(uefi::fs::Error),
    /// [`ACCT_PATH`] couldn't be read - kept distinct so a missing account
    /// server is named for what it is.
    Accountd(uefi::fs::Error),
    /// [`SSHD_PATH`] couldn't be read - kept distinct so a missing SSH
    /// server is named for what it is.
    Sshd(uefi::fs::Error),
    Alloc(uefi::Error),
    /// File is smaller than a bare ELF header, or a header/table field
    /// points past the end of the file - either a corrupt/truncated file
    /// on the ESP, or (more likely, given this project builds every
    /// program itself) a real bug in this parser's own offset math.
    Truncated,
    BadMagic,
    UnsupportedClass(u8),
    UnsupportedEndian(u8),
    /// Expected `ET_DYN` (a real PIE, per this project's own build flags in
    /// `.cargo/config.toml`) and got something else - almost certainly
    /// means a program on the ESP wasn't built with this project's own
    /// toolchain settings.
    UnexpectedElfType(u16),
    WrongMachine(u16),
    /// More program headers than [`MAX_PROGRAM_HEADERS`] - see its own
    /// doc comment for why this is a fixed bound, not a `Vec`.
    TooManyProgramHeaders,
    NoLoadSegments,
    /// The program's loaded image plus the fixed `[heap][guard][stack]`
    /// tail would not fit one 2MB region slot (`SLOT_ALIGN`). `mmu.rs`'s
    /// `build_view` splits exactly one 2MB L2 slot per task into 4KB pages
    /// and fills one L3 table per view; a region past that would have its
    /// two sub-slots share the one table, and the first slot's addresses
    /// would resolve to the second's memory - witnessed 2026-09-13 as an
    /// EL0 unknown-instruction fault at the region base, the program's code
    /// fetched through the alias as zeros. Refused here instead. Carries
    /// the region size in pages so the boot log can say by how much.
    RegionTooLarge(u64),
    /// A `PT_LOAD` segment's `p_vaddr + p_memsz` overflows, or lies
    /// outside the region the caller sized for it. `elf_region_size`
    /// refuses the overflow first (so a wrapped end is never mistaken for
    /// a small one); `copy_segments` checks the bound again against the
    /// region it is handed, because its alternative is a write past the
    /// region on the strength of a claim made in another function.
    SegmentOutsideRegion,
    /// A `PT_LOAD` segment's `p_filesz` exceeds its `p_memsz`. The copy
    /// moves `p_filesz` bytes and then zeroes `p_memsz - p_filesz`: an
    /// inverted pair would copy past the segment's own extent and
    /// underflow the zero length. Refused by `copy_segments`, at the
    /// write, by the `checked_sub` that computes that length.
    SegmentFileSizeOverMemSize,
    /// A relocation type other than `R_AARCH64_RELATIVE` showed up - this
    /// project has no imported symbols to resolve, so nothing else should
    /// ever legitimately appear here. Deliberately a hard error, not a
    /// silently-skipped one.
    UnsupportedRelocation(u32),
}

impl core::fmt::Display for LoaderError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            LoaderError::Protocol(e) => write!(f, "couldn't open the boot volume: {e}"),
            LoaderError::Config(e) => write!(f, "couldn't read {CONFIG_PATH}: {e}"),
            LoaderError::ConfigNotUtf8 => write!(f, "{CONFIG_PATH} is not valid UTF-8"),
            LoaderError::ConfigEmpty => write!(f, "{CONFIG_PATH} is empty"),
            LoaderError::PathEncoding => write!(f, "program path isn't valid for a UEFI file path"),
            LoaderError::Program(e) => write!(f, "couldn't read the program named in {CONFIG_PATH}: {e}"),
            LoaderError::Fsd(e) => write!(f, "couldn't read {FSD_PATH}: {e}"),
            LoaderError::Cond(e) => write!(f, "couldn't read {CON_PATH}: {e}"),
            LoaderError::Netd(e) => write!(f, "couldn't read {NET_PATH}: {e}"),
            LoaderError::Accountd(e) => write!(f, "couldn't read {ACCT_PATH}: {e}"),
            LoaderError::Sshd(e) => write!(f, "couldn't read {SSHD_PATH}: {e}"),
            LoaderError::ProgramEmpty => write!(f, "program named in {CONFIG_PATH} is empty"),
            LoaderError::Alloc(e) => write!(f, "couldn't allocate memory for the program: {e}"),
            LoaderError::Truncated => write!(f, "program file is truncated or has an invalid ELF header/table offset"),
            LoaderError::BadMagic => write!(f, "program file isn't an ELF file (bad magic)"),
            LoaderError::UnsupportedClass(c) => write!(f, "unsupported ELF class {c} (expected ELFCLASS64)"),
            LoaderError::UnsupportedEndian(e) => write!(f, "unsupported ELF byte order {e} (expected little-endian)"),
            LoaderError::UnexpectedElfType(t) => write!(f, "unexpected ELF type {t} (expected ET_DYN - built with this project's own toolchain settings?)"),
            LoaderError::WrongMachine(m) => write!(f, "unexpected ELF machine {m} (expected EM_AARCH64)"),
            LoaderError::TooManyProgramHeaders => write!(f, "program has more than {MAX_PROGRAM_HEADERS} program headers"),
            LoaderError::NoLoadSegments => write!(f, "program has no PT_LOAD segments"),
            LoaderError::SegmentFileSizeOverMemSize => write!(f, "a PT_LOAD segment's file size exceeds its memory size"),
            LoaderError::SegmentOutsideRegion => write!(f, "a PT_LOAD segment lies outside the region sized for the program"),
            LoaderError::RegionTooLarge(pages) => write!(
                f,
                "program's image plus heap and stack needs {pages} pages, over the {SLOT_PAGES} the 2MB region slot holds"
            ),
            LoaderError::UnsupportedRelocation(t) => write!(f, "unsupported relocation type {t} (only R_AARCH64_RELATIVE is supported - no dynamic linking)"),
        }
    }
}

/// Where a loaded program ended up, how big its whole EL0-accessible
/// region is (segments, at the base, followed by whatever padding then a
/// stack growing down from the top - see `tasks.rs`'s use of this), and
/// its real entry point.
pub struct LoadedProgram {
    pub base: u64,
    pub size: u64,
    /// The address to set `ELR_EL1` to - `base + e_entry`. Happens to
    /// always equal `base` today (`programs/linker.ld` deliberately keeps
    /// `_start` at output offset 0, via `KEEP(*(.text.start))`), but
    /// callers (`tasks.rs`) should use this field, not assume that
    /// equality themselves - a real ELF's entry point doesn't have to be
    /// its first loaded byte in general.
    pub entry: u64,
}

/// The first address past a region. The one derivation of it: `tail`
/// (so the stack area's top), [`LoadedProgram::end`] (so the boot log
/// and every task's first stack pointer) all read this, and no caller
/// spells `base + size` itself.
fn region_end(base: u64, size: u64) -> u64 {
    base + size
}

impl LoadedProgram {
    /// The region as the `(base, size)` pair `tasks.rs` keys its tables by.
    pub fn region(&self) -> (u64, u64) {
        (self.base, self.size)
    }

    /// The first address past the region ([`region_end`]).
    pub fn end(&self) -> u64 {
        region_end(self.base, self.size)
    }

    /// The initial stack pointer: the top of the region, the stack growing
    /// down from there towards the guard page (`[code][heap][guard][stack]`,
    /// see `TAIL_PAGES`). It used to be spelled `base + size` inside an
    /// identical `Context` literal at seven sites across three files, so
    /// anything ever placed above the stack had to be found at all seven
    /// with the compiler flagging none. `stack_area` agrees by construction:
    /// `tail` computes the stack's top from the same [`region_end`].
    pub fn stack_top(&self) -> u64 {
        self.end()
    }

    /// The context a loaded program starts in: registers clear, the stack
    /// pointer at [`Self::stack_top`], `ELR_EL1` at its real ELF entry
    /// point (not its load base, which happens to be equal today only
    /// because `programs/linker.ld` keeps `_start` at offset 0), and
    /// `SPSR_EL1` zero: `M[3:0]=0000` selects EL0t (the only mode EL0
    /// has), DAIF all clear (every exception class unmasked, so the timer
    /// tick can preempt from the first instruction), NZCV cleared. Every
    /// EL0 task the kernel loads (the boot programs, a supervised restart,
    /// a `SPAWN`) starts from this; the idle task is the one context built
    /// by hand, since it is not a loaded program. Lives here, with the
    /// layout it derives from, so a change to how a program starts is
    /// found in the file that owns the layout.
    pub fn initial_context(&self) -> Context {
        Context { gpr: [0; 31], sp_el0: self.stack_top(), elr_el1: self.entry, spsr_el1: 0, ..Context::zeroed() }
    }
}

/// Reads [`CONFIG_PATH`] for a program path, then reads and loads that
/// program. Must run before `exit_boot_services` - both the filesystem
/// read and the page allocation are boot services.
pub fn load() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);

    let config_path = CString16::try_from(CONFIG_PATH).unwrap();
    let config_bytes = fs.read(config_path.as_ref()).map_err(LoaderError::Config)?;
    let program_path = parse_config(&config_bytes)?;

    let program_path = CString16::try_from(program_path.as_str()).map_err(|_| LoaderError::PathEncoding)?;
    let program_bytes = fs.read(program_path.as_ref()).map_err(LoaderError::Program)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }

    load_elf_into_el0_region(&program_bytes)
}

/// The filesystem server's fixed path - not configurable via
/// [`CONFIG_PATH`], deliberately: `INIT.CFG` names the *interactive*
/// program (task 0), while the FS server is infrastructure with a
/// fixed task slot (`syscall_abi::FSD_TASK`) that clients hardcode.
const FSD_PATH: &str = "\\EFI\\ORBS\\FSD.BIN";

/// Loads the filesystem server ([`FSD_PATH`]) the same way [`load`]
/// loads task 0's program. A missing/broken FSD.BIN is not fatal (the
/// caller logs and boots on without a filesystem - every FS request
/// then fails with "no such task", which the shell maps to its
/// no-filesystem message), unlike task 0's program, which the boot
/// genuinely can't proceed without.
pub fn load_fsd() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);
    let path = CString16::try_from(FSD_PATH).unwrap();
    let program_bytes = fs.read(path.as_ref()).map_err(LoaderError::Fsd)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }
    // Register the raw image with the supervisor for crash/wedge
    // recovery - the kernel can restart a faulted or wedged filesystem
    // server from this copy without needing a filesystem to load it from
    // (see supervisor::restart). A too-big image just means no restart
    // capability, logged, not a failure.
    // Report WHY: a full registry and an oversized image are different
    // problems with different fixes, and naming the wrong one sends the
    // reader to measure a binary that was never too big.
    if let Some(why) = crate::supervisor::register(syscall_abi::FSD_TASK as usize, &program_bytes).why()
    {
        log::warn!(
            "Ouroboros kernel: FSD.BIN - {} - the server won't be restartable this boot",
            why
        );
    }
    load_elf_into_el0_region(&program_bytes)
}

/// The console server's fixed path - not configurable via [`CONFIG_PATH`]
/// for the same reason as [`FSD_PATH`]: the console server is
/// infrastructure with a fixed task slot (`syscall_abi::CON_TASK`) that
/// clients hardcode, not the interactive program `INIT.CFG` names.
const CON_PATH: &str = "\\EFI\\ORBS\\COND.BIN";

/// Loads the console server ([`CON_PATH`]) the same way [`load_fsd`]
/// loads the filesystem server, and registers it with the supervisor for
/// crash/wedge recovery too. A missing/broken COND.BIN is not fatal (the
/// caller logs and boots on with the kernel's own console handling all
/// output), unlike task 0's program.
pub fn load_cond() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);
    let path = CString16::try_from(CON_PATH).unwrap();
    let program_bytes = fs.read(path.as_ref()).map_err(LoaderError::Cond)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }
    // Report WHY: a full registry and an oversized image are different
    // problems with different fixes, and naming the wrong one sends the
    // reader to measure a binary that was never too big.
    if let Some(why) = crate::supervisor::register(syscall_abi::CON_TASK as usize, &program_bytes).why()
    {
        log::warn!(
            "Ouroboros kernel: COND.BIN - {} - the console server won't be restartable this boot",
            why
        );
    }
    load_elf_into_el0_region(&program_bytes)
}

const NET_PATH: &str = "\\EFI\\ORBS\\NETD.BIN";

/// Loads the network server ([`NET_PATH`]) the same way [`load_cond`] loads
/// the console server, and registers it with the supervisor for crash/wedge
/// recovery too. A missing/broken NETD.BIN is not fatal (the caller logs and
/// boots on with no network - `ping` reports no server).
/// The account server's image. Missing ACCOUNTD.BIN is not fatal: the system
/// boots without self-service password changes, exactly as it did before there
/// was an account server.
const ACCT_PATH: &str = "\\EFI\\ORBS\\ACCOUNTD.BIN";

/// Loads the account server ([`ACCT_PATH`]) - the [`load_netd`] shape exactly.
pub fn load_accountd() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);
    let path = CString16::try_from(ACCT_PATH).unwrap();
    let program_bytes = fs.read(path.as_ref()).map_err(LoaderError::Accountd)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }
    // Report WHY: a full registry and an oversized image are different
    // problems with different fixes, and naming the wrong one sends the
    // reader to measure a binary that was never too big.
    if let Some(why) = crate::supervisor::register(syscall_abi::ACCT_TASK as usize, &program_bytes).why()
    {
        log::warn!(
            "Ouroboros kernel: ACCOUNTD.BIN - {} - the account server won't be restartable this boot",
            why
        );
    }
    load_elf_into_el0_region(&program_bytes)
}

/// The SSH server's image. Missing SSHD.BIN is not fatal: the board is
/// reached at its console alone, as it was before there was one.
const SSHD_PATH: &str = "\\EFI\\ORBS\\SSHD.BIN";

/// Loads the SSH server ([`SSHD_PATH`]) - the [`load_accountd`] shape.
pub fn load_sshd() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);
    let path = CString16::try_from(SSHD_PATH).unwrap();
    let program_bytes = fs.read(path.as_ref()).map_err(LoaderError::Sshd)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }
    // Report WHY, as the others do. sshd takes the LAST free
    // MAX_SUPERVISED slot, so this is the call site where a full registry
    // stops being theoretical.
    if let Some(why) = crate::supervisor::register(syscall_abi::SSHD_TASK as usize, &program_bytes).why() {
        log::warn!(
            "Ouroboros kernel: SSHD.BIN - {} - the SSH server won't be restartable this boot",
            why
        );
    }
    load_elf_into_el0_region(&program_bytes)
}

pub fn load_netd() -> Result<LoadedProgram, LoaderError> {
    let fs_proto = boot::get_image_file_system(boot::image_handle()).map_err(LoaderError::Protocol)?;
    let mut fs = FileSystem::new(fs_proto);
    let path = CString16::try_from(NET_PATH).unwrap();
    let program_bytes = fs.read(path.as_ref()).map_err(LoaderError::Netd)?;
    if program_bytes.is_empty() {
        return Err(LoaderError::ProgramEmpty);
    }
    // Report WHY: a full registry and an oversized image are different
    // problems with different fixes, and naming the wrong one sends the
    // reader to measure a binary that was never too big.
    if let Some(why) = crate::supervisor::register(syscall_abi::NET_TASK as usize, &program_bytes).why()
    {
        log::warn!(
            "Ouroboros kernel: NETD.BIN - {} - the network server won't be restartable this boot",
            why
        );
    }
    load_elf_into_el0_region(&program_bytes)
}

/// The config file is deliberately just one line naming the program path -
/// no key/value syntax, no comments, nothing to parse beyond "trim
/// whitespace". Grows a real format only if something actually needs a
/// second setting.
fn parse_config(bytes: &[u8]) -> Result<String, LoaderError> {
    let text = core::str::from_utf8(bytes).map_err(|_| LoaderError::ConfigNotUtf8)?;
    let path = text.trim();
    if path.is_empty() {
        return Err(LoaderError::ConfigEmpty);
    }
    Ok(String::from(path))
}

/// Reads a `T` out of `file` at byte offset `offset`, bounds-checked
/// against the file's length first - every fixed-size ELF struct in this
/// module goes through this, so a truncated/corrupt file is always a
/// clean [`LoaderError::Truncated`], never an out-of-bounds read.
fn read_at<T: Copy>(file: &[u8], offset: usize) -> Result<T, LoaderError> {
    let end = offset.checked_add(size_of::<T>()).ok_or(LoaderError::Truncated)?;
    if end > file.len() {
        return Err(LoaderError::Truncated);
    }
    Ok(unsafe { core::ptr::read_unaligned(file[offset..].as_ptr().cast::<T>()) })
}

fn parse_elf_header(file: &[u8]) -> Result<ElfHeader, LoaderError> {
    let header: ElfHeader = read_at(file, 0)?;
    if header.e_ident[0..4] != ELF_MAGIC {
        return Err(LoaderError::BadMagic);
    }
    if header.e_ident[4] != ELFCLASS64 {
        return Err(LoaderError::UnsupportedClass(header.e_ident[4]));
    }
    if header.e_ident[5] != ELFDATA2LSB {
        return Err(LoaderError::UnsupportedEndian(header.e_ident[5]));
    }
    if header.e_type != ET_DYN {
        return Err(LoaderError::UnexpectedElfType(header.e_type));
    }
    if header.e_machine != EM_AARCH64 {
        return Err(LoaderError::WrongMachine(header.e_machine));
    }
    Ok(header)
}

/// A fixed-capacity stand-in for `Vec<ProgramHeader>` - see
/// [`MAX_PROGRAM_HEADERS`]'s doc comment for why this can't be a real
/// `Vec`. `Clone`/`Copy` since it's small (16 * 56 bytes) and both
/// callers of [`parse_program_headers`] just want to pass the populated
/// prefix around as a slice.
#[derive(Clone, Copy)]
pub(crate) struct ProgramHeaders {
    headers: [ProgramHeader; MAX_PROGRAM_HEADERS],
    count: usize,
}

impl ProgramHeaders {
    pub(crate) fn as_slice(&self) -> &[ProgramHeader] {
        &self.headers[..self.count]
    }
}

fn parse_program_headers(file: &[u8], header: &ElfHeader) -> Result<ProgramHeaders, LoaderError> {
    let count = header.e_phnum as usize;
    if count > MAX_PROGRAM_HEADERS {
        return Err(LoaderError::TooManyProgramHeaders);
    }
    let zero = ProgramHeader { p_type: 0, p_flags: 0, p_offset: 0, p_vaddr: 0, p_paddr: 0, p_filesz: 0, p_memsz: 0, p_align: 0 };
    let mut headers = [zero; MAX_PROGRAM_HEADERS];
    for (i, slot) in headers.iter_mut().enumerate().take(count) {
        let offset = header.e_phoff as usize + i * header.e_phentsize as usize;
        *slot = read_at::<ProgramHeader>(file, offset)?;
    }
    Ok(ProgramHeaders { headers, count })
}

fn read_section_header(file: &[u8], header: &ElfHeader, index: u16) -> Result<SectionHeader, LoaderError> {
    let offset = header.e_shoff as usize + index as usize * header.e_shentsize as usize;
    read_at(file, offset)
}

/// Locates a section by name via the section header string table
/// (`e_shstrndx`) - the section headers survive this project's own
/// `objcopy --strip-all` (confirmed by direct experiment: `--strip-all`
/// removes the symbol table and debug info, not section headers or their
/// names), so this doesn't need `.dynamic`'s `DT_RELA`/`DT_RELASZ`
/// entries at all, even though the linker script keeps `.dynamic` around
/// (LLD requires it to produce a well-formed `ET_DYN`).
fn find_section_by_name(file: &[u8], header: &ElfHeader, name: &[u8]) -> Result<Option<SectionHeader>, LoaderError> {
    if header.e_shoff == 0 || header.e_shnum == 0 {
        return Ok(None);
    }
    let shstrtab_hdr = read_section_header(file, header, header.e_shstrndx)?;
    let strtab_start = shstrtab_hdr.sh_offset as usize;
    let strtab_end = strtab_start.checked_add(shstrtab_hdr.sh_size as usize).ok_or(LoaderError::Truncated)?;
    if strtab_end > file.len() {
        return Err(LoaderError::Truncated);
    }
    let strtab = &file[strtab_start..strtab_end];

    for i in 0..header.e_shnum {
        let sh = read_section_header(file, header, i)?;
        let name_off = sh.sh_name as usize;
        if name_off >= strtab.len() {
            continue;
        }
        let name_end = strtab[name_off..].iter().position(|&b| b == 0).map_or(strtab.len(), |p| name_off + p);
        if &strtab[name_off..name_end] == name {
            return Ok(Some(sh));
        }
    }
    Ok(None)
}

/// Copies every `PT_LOAD` segment's file bytes to `region_base +
/// p_vaddr`, then zeroes `p_memsz - p_filesz` bytes past that: the
/// program's `.bss`. Every C program has one (`programs/linker.ld`'s old
/// no-`.bss` `ASSERT` went with the `.data`/`.bss` milestone), and a
/// large one is exactly what `elf_region_size`'s slot bound is for.
///
/// # Safety
/// `region_base` must point to a freshly allocated, writable region of at
/// least `region_size` bytes. Everything else this function relies on it
/// checks itself, from the headers in hand: that each `PT_LOAD` ends
/// inside `region_size` (also established upstream, where
/// `elf_region_size` sizes the region from these fields, but a claim
/// about another function's check is the kind of claim that stops being
/// true in an edit to that other function) and that its file size does
/// not exceed its memory size (checked HERE ONLY, by the `checked_sub`
/// that computes the `.bss` length; nothing upstream looks at
/// `p_filesz`).
unsafe fn copy_segments(
    file: &[u8],
    phdrs: &[ProgramHeader],
    region_base: u64,
    region_size: u64,
) -> Result<(), LoaderError> {
    for ph in phdrs {
        if ph.p_type != PT_LOAD {
            continue;
        }
        let src_start = ph.p_offset as usize;
        let src_end = src_start.checked_add(ph.p_filesz as usize).ok_or(LoaderError::Truncated)?;
        if src_end > file.len() {
            return Err(LoaderError::Truncated);
        }
        let seg_end = ph.p_vaddr.checked_add(ph.p_memsz).ok_or(LoaderError::SegmentOutsideRegion)?;
        if seg_end > region_size {
            return Err(LoaderError::SegmentOutsideRegion);
        }
        let bss_len = ph.p_memsz.checked_sub(ph.p_filesz).ok_or(LoaderError::SegmentFileSizeOverMemSize)?;
        let dst = (region_base + ph.p_vaddr) as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(file[src_start..src_end].as_ptr(), dst, ph.p_filesz as usize);
            if bss_len > 0 {
                core::ptr::write_bytes(dst.add(ph.p_filesz as usize), 0, bss_len as usize);
            }
        }
    }
    Ok(())
}

/// Applies every `R_AARCH64_RELATIVE` entry in `.rela.dyn` (if the
/// program has one at all - a sufficiently trivial program legitimately
/// might not, that's not an error) against `region_base`. Per the
/// AArch64 ELF psABI, `R_AARCH64_RELATIVE`'s value is `base + addend`,
/// written at `base + offset` - both computed against wherever this
/// program actually landed, not its link-time base of `0x0`. This is the
/// actual mechanism this whole milestone is for: the exact fix for the
/// `core::fmt`/literal-comparison crash class.
///
/// # Safety
/// Same as [`copy_segments`] - `region_base` must point to the same
/// freshly-loaded, writable region `.rela.dyn`'s offsets were computed
/// against (true after `copy_segments` has already run for this program).
unsafe fn apply_relocations(file: &[u8], rela_shdr: &SectionHeader, region_base: u64) -> Result<(), LoaderError> {
    let entry_size = size_of::<Rela>();
    let table_start = rela_shdr.sh_offset as usize;
    let table_end = table_start.checked_add(rela_shdr.sh_size as usize).ok_or(LoaderError::Truncated)?;
    if table_end > file.len() {
        return Err(LoaderError::Truncated);
    }
    let count = rela_shdr.sh_size as usize / entry_size;

    for i in 0..count {
        let rela: Rela = read_at(file, table_start + i * entry_size)?;
        let r_type = (rela.r_info & 0xffff_ffff) as u32;
        if r_type != R_AARCH64_RELATIVE {
            return Err(LoaderError::UnsupportedRelocation(r_type));
        }
        let target = region_base.wrapping_add(rela.r_offset);
        let value = region_base.wrapping_add(rela.r_addend as u64);
        unsafe {
            core::ptr::write_unaligned(target as *mut u64, value);
        }
    }
    Ok(())
}

/// Parses just enough of an ELF file to know how big an EL0 region it
/// needs - no allocation, no copying. Split out from what used to be one
/// monolithic `load_elf_into_el0_region` specifically so a *runtime*
/// caller (the `spawn` syscall, `syscall.rs` - running long after
/// `exit_boot_services` has made `boot::allocate_pages` permanently
/// unavailable) can reuse this half without the boot-services-only
/// allocation the other half needs: call this first to learn the size,
/// allocate accordingly (`tasks::allocate_runtime_region`, not
/// `boot::allocate_pages`), then call [`populate_region`] with the
/// result, exactly the same two-step shape [`load_elf_into_el0_region`]
/// uses internally, just with a different allocation source in between.
pub(crate) fn elf_region_size(program: &[u8]) -> Result<(ElfHeader, ProgramHeaders, u64), LoaderError> {
    let header = parse_elf_header(program)?;
    let phdrs = parse_program_headers(program, &header)?;

    let mut max_end = 0u64;
    for ph in phdrs.as_slice() {
        if ph.p_type == PT_LOAD {
            let end = ph.p_vaddr.checked_add(ph.p_memsz).ok_or(LoaderError::SegmentOutsideRegion)?;
            max_end = max_end.max(end);
        }
    }
    if max_end == 0 {
        return Err(LoaderError::NoLoadSegments);
    }

    let page_size = PAGE_SIZE as u64;
    let code_pages = max_end.div_ceil(page_size);
    // Layout: [code_pages][HEAP_PAGES heap][GUARD_PAGES guard][STACK_PAGES
    // stack] - the `TAIL_PAGES` tail above the code. The stack sits at the
    // top (sp_el0 = base + size); the guard page, immediately below it, is
    // mapped EL1-only by mmu.rs so a stack overflow faults cleanly; the heap
    // (a raw buffer the program reaches via `heap_info`) is below the
    // guard, above the code.
    //
    // The whole region must fit one 2MB slot: that is the invariant
    // `mmu.rs`'s per-task view rests on (one L2 slot split into one L3
    // table), and nothing else checks it. A program's memory size is not
    // its file size, so a large `.bss` passes the staging-buffer check and
    // arrives here at a couple of megabytes. Bounded in PAGES, before any
    // multiply: `max_end` is a `p_vaddr + p_memsz` the file chose, up to
    // u64::MAX, and `code_pages * page_size` for one near the top wraps to
    // a small number that would pass a check on the product (a debug
    // build panics in the multiply instead; either way the check must
    // come first).
    // (`code_pages` is at most 2^52 after the `div_ceil`, so the sum
    // cannot overflow; only the multiply could.)
    let region_pages = code_pages + TAIL_PAGES;
    if region_pages > SLOT_PAGES {
        return Err(LoaderError::RegionTooLarge(region_pages));
    }
    let region_size = region_pages * page_size;

    Ok((header, phdrs, region_size))
}

/// Copies `program`'s `PT_LOAD` segments into an *already-allocated*
/// `region_base`/`region_size` region and applies its relocations -
/// everything [`load_elf_into_el0_region`] used to do after obtaining
/// memory, factored out so a runtime caller with its own way of getting a
/// region (`tasks::allocate_runtime_region`, not `boot::allocate_pages`)
/// can reuse it unchanged.
///
/// The whole region is zeroed first, so a program starts with nothing in
/// it but its own image: a runtime region is the slot the last task to
/// exit gave back (`free_runtime_region`), never cleared, and its
/// heap and stack would otherwise hold what that task left there, readable
/// by whoever runs next (the review of #210, which grew the heap to 1 MiB).
/// `/bin/CMEM` counts the nonzero bytes of its heap before its first
/// `malloc`.
///
/// # Safety
/// `region_base` must point to a freshly allocated, writable region of at
/// least `region_size` bytes - the same requirement [`copy_segments`] and
/// [`apply_relocations`] already documented individually.
pub(crate) unsafe fn populate_region(
    program: &[u8],
    header: &ElfHeader,
    phdrs: &[ProgramHeader],
    region_base: u64,
    region_size: u64,
) -> Result<LoadedProgram, LoaderError> {
    // SAFETY: the region is `region_size` writable bytes, this function's
    // own contract.
    unsafe { core::ptr::write_bytes(region_base as *mut u8, 0, region_size as usize) };
    // The stack painted over the zeros, for `stack_untouched`. Nothing is
    // on it yet: the arguments reach a program by syscall, not on its stack.
    if let Some(t) = tail(region_base, region_size) {
        // SAFETY: the stack lies inside the region just zeroed.
        unsafe { core::ptr::write_bytes(t.stack.0 as *mut u8, STACK_PAINT, t.stack.1 as usize) };
    }
    // SAFETY: forwarded from this function's own contract.
    unsafe { copy_segments(program, phdrs, region_base, region_size)? };

    if let Some(rela_shdr) = find_section_by_name(program, header, b".rela.dyn")? {
        // SAFETY: segments were just copied into this same region above.
        unsafe { apply_relocations(program, &rela_shdr, region_base)? };
    }

    Ok(LoadedProgram { base: region_base, size: region_size, entry: region_base + header.e_entry })
}

fn load_elf_into_el0_region(program: &[u8]) -> Result<LoadedProgram, LoaderError> {
    let (header, phdrs, region_size) = elf_region_size(program)?;
    let page_size = PAGE_SIZE as u64;

    // Over-allocate by one slot's worth of pages so there's guaranteed to
    // be a 2MB-aligned address somewhere inside the range, then trim the
    // slack off both ends - see module doc comment.
    let region_pages = region_size / page_size;
    let padded_pages = region_pages + (SLOT_ALIGN / page_size);
    let raw = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, padded_pages as usize)
        .map_err(LoaderError::Alloc)?;
    let raw_addr = raw.as_ptr() as u64;

    let aligned_addr = raw_addr.next_multiple_of(SLOT_ALIGN);
    let leading_pages = (aligned_addr - raw_addr) / page_size;
    let trailing_pages = padded_pages - leading_pages - region_pages;

    if leading_pages > 0 {
        // SAFETY: `raw` was allocated by the call above; freeing its
        // leading sub-range is valid per the UEFI spec (FreePages accepts
        // any page-aligned range within a prior allocation).
        unsafe { boot::free_pages(raw, leading_pages as usize).map_err(LoaderError::Alloc)? };
    }
    if trailing_pages > 0 {
        let trailing_addr = aligned_addr + region_size;
        // SAFETY: same as above, for the trailing sub-range.
        unsafe {
            let trailing_ptr = NonNull::new(trailing_addr as *mut u8).unwrap();
            boot::free_pages(trailing_ptr, trailing_pages as usize).map_err(LoaderError::Alloc)?;
        }
    }

    // SAFETY: `aligned_addr` is freshly allocated, page-aligned, and
    // `region_size` was derived from the same PT_LOAD segments this
    // populates.
    unsafe { populate_region(program, &header, phdrs.as_slice(), aligned_addr, region_size) }
}
