//! Two EL0 tasks, alternated by the timer tick: real preemptive
//! switching, not just resuming whatever the tick happened to interrupt
//! (all `exceptions.rs`'s IRQ path could do before this).
//!
//! **Task 0 is a real userland program, loaded from disk** (`loader.rs`,
//! before `exit_boot_services`) rather than compiled into the kernel image.
//! See `docs/processes.md` for the full design. By the time [`init`]
//! runs, `loader.rs` has already copied the program's bytes into an
//! EL0-accessible region and `mmu.rs` has mapped it; there's nothing left
//! to copy here, just cache maintenance (see [`clean_dcache_range`]) and a
//! [`Context`] pointing at it. The default program is `shell` (a separate
//! crate, `shell/`): the interactive line editor that used to live at EL1
//! in this kernel's own (now-deleted) `shell.rs`, driven by a dedicated
//! `shell_input` syscall. That syscall is gone: a loaded program just
//! calls `try_read_char`/`putc` directly and does its own line editing, in
//! its own separately-compiled code. Which program loads is a config file
//! on the ESP, not a kernel constant. Replacing the shell means replacing
//! a file, not rebuilding the kernel.
//!
//! **Task 1 is a genuine idle task**: a busy-spin loop (`nop; b 1b`),
//! still a small compiled-in `global_asm!` blob like every EL0 task
//! before this milestone, since there's nothing to load for "do nothing
//! forever" and its region is tiny (4KB) enough that the alignment
//! ceiling below never applied to it in the first place (that ceiling
//! was specifically about *large* alignments, see `IDLE_REGION`'s doc
//! comment).
//!
//! **This was `wfe` (wait-for-event, the architecturally "correct",
//! power-efficient choice) until a real, confirmed bug on real Parallels
//! hardware forced it to change - worth knowing before reverting this.** The
//! very first real task switch on real Parallels hardware (the MADT/GICv3
//! milestone, see `docs/CHANGELOG.md`'s "MADT/GICv3" entry, finally made
//! GIC/timer IRQs work there at all) hung the whole system outright: no
//! exception reported, keystrokes stopped being echoed, indistinguishable
//! from a dead machine. A single-variable diagnostic (temporarily skip just
//! the task-switch call, leave GIC/timer otherwise fully active) proved IRQ
//! delivery itself was solid there - `uptime` kept incrementing correctly.
//! That isolated the hang to *this loop specifically*, and swapping `wfe` for
//! a busy-spin (with task switching left fully enabled) fixed it completely,
//! confirmed by a sustained real-hardware test across several interactive
//! commands with no hang. **Root cause not fully confirmed, only worked
//! around** - the leading hypothesis is that real hardware's `wfe` is
//! trapped/emulated by the host hypervisor (Apple's own virtualization layer,
//! one level above this guest kernel entirely) in a way QEMU/TCG's `wfe`
//! never is: this kernel's `nTWE`/`nTWI` bits (see [`init`]) only ever
//! controlled whether EL0's own `wfe` traps *to EL1*, a decision this kernel
//! owns completely; whatever EL2 does to `wfe` above that is outside this
//! kernel's control or visibility. Not yet tested further. The practical
//! consequence of the fix is just power efficiency (this task now spins
//! instead of actually idling) - correctness-wise it's indistinguishable from
//! `wfe`, and this kernel doesn't optimize for idle power anywhere else
//! either (task 0's own I/O polling already busy-waits).
//!
//! There's no cooperative yielding anywhere: the *only* thing that ever
//! moves execution from one task to the other is the timer tick catching
//! one mid-loop and swapping its saved [`Context`] for the other task's.
//! That swap is the entire scheduler: strict round-robin between exactly
//! two tasks, no priorities, no blocking, no queue.
//!
//! A task's FP/SIMD registers are part of its [`Context`] since
//! 2026-10-07 (see `exceptions.rs`'s module doc comment), so a switch
//! carries them like the general registers.

use core::arch::{asm, global_asm};
use crate::synccell::SyncCell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::exceptions::Context;
use crate::loader::{LoadedProgram, SLOT_ALIGN};

/// Slots 0/1 are always the loaded program and the idle task (`init`);
/// slots 2/3/4 are reserved for the boot-loaded servers - the filesystem
/// server (`syscall_abi::FSD_TASK`, `loader::load_fsd`), the console server
/// (`syscall_abi::CON_TASK`, `loader::load_cond`), and the network server
/// (`syscall_abi::NET_TASK`). Each server stays `Unused` if its `*.BIN`
/// doesn't exist, and `spawn` never fills a reserved slot: a spawned program
/// landing in one would inherit its role. Slots [`FIRST_SPAWNABLE`]..NUM_TASKS
/// (7..11) start `Unused` and are only ever filled by `spawn` (dynamic task
/// creation) - the pool a foreground command, a background task, and a
/// pipeline draw from. A small, fixed bound rather than anything growable -
/// "generous but bounded," the same philosophy `mmu.rs`'s
/// `MAX_EXTRA_L1_TABLES` already states for a similar "how many of these might
/// we need" question. Raising it is a one-constant change now (`spawn` just
/// fails with `SpawnError::NoFreeSlot` past this): the per-task arrays and the
/// `mmu.rs` table pool (`MAX_EL0_REGIONS`, which is defined as this
/// constant, not as a second literal) auto-scale.
pub const NUM_TASKS: usize = 12;

mod task_index {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::{FIRST_SPAWNABLE, NUM_TASKS};

    /// A task slot index that is below [`NUM_TASKS`] by construction. This
    /// is the type `mmu.rs` takes for a translation-table view, so a view
    /// lookup with an unchecked `usize` is unspellable rather than
    /// grepped for (docs/postmortems/unspellable-postmortem.md). The field
    /// is private to this module: the only ways to make one are
    /// [`TaskIndex::new`] (checked, `None` past the end), the constants
    /// [`TaskIndex::FIRST`] and [`TaskIndex::IDLE`], [`TaskIndex::all`],
    /// [`TaskIndex::succ`] (a step from one that already exists), and
    /// [`current_index`], which rebuilds the one [`set_current`] stored. No
    /// total `usize -> TaskIndex` constructor: a modulo would be a clamp
    /// wearing a type. Outside this module, `tasks.rs` itself cannot
    /// write `TaskIndex(x)`.
    /// Named `TaskIndex` because `TaskSlot` was already the saved-context
    /// cell in `TASKS`.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) struct TaskIndex(usize);

    const _: () = assert!(NUM_TASKS > 1, "TaskIndex::IDLE is slot 1, which must exist");
    const _: () = assert!(
        FIRST_SPAWNABLE < NUM_TASKS,
        "is_spawnable's bound must leave at least one slot above it, or no slot is spawnable and every task syscall answers protected"
    );

    impl TaskIndex {
        /// Slot 0, the boot program.
        pub(crate) const FIRST: TaskIndex = TaskIndex(0);

        /// Slot 1, the idle task (see the module doc). A literal checked
        /// against the slot count here, where the field is spellable,
        /// rather than reduced modulo it.
        pub(crate) const IDLE: TaskIndex = TaskIndex(1);

        /// The checked constructor: `None` at or past `NUM_TASKS`. This is
        /// where a caller-supplied slot (a syscall argument) is refused.
        pub(crate) fn new(i: usize) -> Option<TaskIndex> {
            (i < NUM_TASKS).then_some(TaskIndex(i))
        }

        /// The next slot round-robin, wrapping to 0 after the last. The
        /// only arithmetic on a slot, and it starts from a slot.
        pub(crate) fn succ(self) -> TaskIndex {
            TaskIndex((self.0 + 1) % NUM_TASKS)
        }

        /// Every slot, in order.
        pub(crate) fn all() -> impl Iterator<Item = TaskIndex> {
            (0..NUM_TASKS).map(TaskIndex)
        }

        /// Whether this slot is one `spawn` may fill, as opposed to a
        /// permanent one (the boot shell, idle and the servers, every
        /// slot below [`FIRST_SPAWNABLE`]). The one home of that bound
        /// for every arm and guard that asks it; which ones is a grep.
        pub(crate) const fn is_spawnable(self) -> bool {
            self.0 >= FIRST_SPAWNABLE
        }

        /// The plain index, for the per-task arrays.
        pub(crate) const fn index(self) -> usize {
            self.0
        }
    }

    /// The running task's slot. Atomic storage (so a read from any context
    /// is a load, not a data race) behind a typed API: [`set_current`] is
    /// the only store and takes a `TaskIndex`, so the value read back by
    /// [`current_index`] can only ever have been a `TaskIndex`'s index,
    /// and rebuilding one from it needs no check and no modulo. Lives in
    /// this module so that nothing outside it can store a bare `usize`.
    /// One per core since multi-core step 4(b) (class B of the plan's
    /// inventory), indexed by `smp::core_index()`: the boot core's entry
    /// is the scheduler's current task; a secondary's is
    /// [`TaskIndex::IDLE`] while it runs only its idle loop.
    /// Every entry but the boot core's starts at the idle slot (step 4(d)),
    /// so a core that was never started never seems to run a task: the
    /// boot core's is entry 0 until `smp::start` moves it to its MADT index
    /// ([`relocate_current`]), and a secondary sets its own to idle before
    /// its first entry into EL0.
    static CURRENT: [AtomicUsize; crate::madt::MAX_CORES] = {
        let mut cur = [const { AtomicUsize::new(TaskIndex::IDLE.0) }; crate::madt::MAX_CORES];
        cur[0] = AtomicUsize::new(TaskIndex::FIRST.0);
        cur
    };

    /// The running task's slot on this core, as a [`TaskIndex`].
    pub(crate) fn current_index() -> TaskIndex {
        TaskIndex(CURRENT[crate::smp::core_index() as usize].load(Ordering::Relaxed))
    }

    /// The one store to this core's `CURRENT`.
    pub(super) fn set_current(slot: TaskIndex) {
        CURRENT[crate::smp::core_index() as usize].store(slot.0, Ordering::Relaxed);
    }

    /// The boot core's index changed from 0 to the MADT's (`smp::start`):
    /// its current slot moves with it.
    pub(crate) fn relocate_current(from: u64, to: u64) {
        if from == to {
            return;
        }
        let slot = CURRENT[from as usize].load(Ordering::Relaxed);
        CURRENT[to as usize].store(slot, Ordering::Relaxed);
        // Entry `from` is now a secondary's, which starts idle: left as it
        // was, it would name the boot core's task as running there too.
        CURRENT[from as usize].store(TaskIndex::IDLE.0, Ordering::Relaxed);
    }

    /// The task core `core` is running (the idle slot for a core that runs
    /// none, or was never started). Read under the kernel lock, so it is
    /// the task that core will resume at its next `eret`.
    pub(crate) fn current_on(core: usize) -> TaskIndex {
        TaskIndex(CURRENT[core].load(Ordering::Relaxed))
    }

    /// The core running `slot`, if one is: never for the idle slot, which
    /// every idle core runs at once and is no one task (step 4(d)). The one
    /// spelling of "running elsewhere", which the scheduler's pick, a kill
    /// and a table rebuild all ask.
    pub(crate) fn running_core(slot: TaskIndex) -> Option<usize> {
        if slot == TaskIndex::IDLE {
            return None;
        }
        CURRENT.iter().position(|c| c.load(Ordering::Relaxed) == slot.0)
    }

    /// A secondary core, about to run its idle loop: its current slot is
    /// the idle slot (the loop's code and nothing else; its registers live
    /// in the frame on that core's own stack, not in the slot's).
    pub(crate) fn set_current_idle_here() {
        set_current(TaskIndex::IDLE);
    }

    /// Where each core's tick last left its round: the slot its last tick
    /// picked (class B of the plan's inventory, one per core). The tick
    /// scans on from here, not from the task running now, because a task
    /// can be running now without the tick having picked it: a block, a
    /// call or a yield switches straight to another task, and a scan from
    /// wherever those leave off can pass the same slot every time. Seen
    /// 2026-10-12 on one core, a program spinning beside a shell taking a
    /// key a tick: the tick went from the program to the shell, the shell
    /// switched to `cond` to echo, `cond` blocked and its scan found the
    /// program again, and `fsd`, runnable two slots behind, never came
    /// round until the supervisor restarted it as wedged. Typed like
    /// [`CURRENT`], so only a `TaskIndex` is ever stored.
    static ROUND: [AtomicUsize; crate::madt::MAX_CORES] = [const { AtomicUsize::new(0) }; crate::madt::MAX_CORES];

    /// Where this core's tick round stands ([`ROUND`]). For the ticks alone,
    /// like [`set_current`]'s store: `pub(super)`, imported privately.
    pub(super) fn round_here() -> TaskIndex {
        TaskIndex(ROUND[crate::smp::core_index() as usize].load(Ordering::Relaxed))
    }

    /// This core's tick picked `slot`: its round goes on from there. Only a
    /// tick may move it; a block, a call or a yield that did would bring
    /// back the starvation the round exists to end.
    pub(super) fn set_round_here(slot: TaskIndex) {
        ROUND[crate::smp::core_index() as usize].store(slot.0, Ordering::Relaxed);
    }
}
pub(crate) use task_index::{current_index, current_on, relocate_current, running_core, set_current_idle_here, TaskIndex};
use task_index::{round_here, set_current, set_round_here};

/// The send-mask ceiling, checked rather than described. [`caps_for_slot`]
/// packs the per-slot send-mask into the low `NUM_TASKS` bits of a `u32` whose
/// bits 16+ are the `CAP_*` resource capabilities, so a slot count past 16
/// would alias `CAP_BLOCK` as "may send to slot 16" - **granting** a
/// capability rather than failing. `NUM_TASKS`' own doc calls raising it "a
/// one-constant change", which is exactly the edit that would do this
/// silently. Two arms now test the same bit index in two widths (the static
/// `u32` and [`DELEGATED_SEND`]'s `u64`), so the agreement is worth pinning
/// where the compiler enforces it.
const _: () = assert!(
    NUM_TASKS <= 16,
    "NUM_TASKS past 16 collides with the CAP_* bits at 16+ in caps_for_slot's u32"
);

/// The first slot `spawn` may use - everything below it is fixed infrastructure
/// (boot shell, idle, filesystem server, console server, network server, account
/// server, SSH server).
///
/// Adding the account server raised this from 5 to 6, and `NUM_TASKS` from 10 to
/// 11 with it: a fourth server would otherwise have eaten one of the five
/// spawnable slots, which is the pool a pipeline's stages come from. The SSH
/// server raised both again, to 7 and 12 (step 5 of
/// `docs/roadmap/roadmap-ssh.md`), for the same reason.
///
/// **`pub` on purpose, and load-bearing.** Every "is this slot protected?" guard
/// in `syscall.rs` derives from this constant rather than spelling out a
/// literal - see the guards in `EXIT`/`KILL`/`WAIT`/`FG`, and `DELEGATE`'s
/// refusal of a protected grantee. `spawn` scans from it, which is what makes
/// it the line below which a slot is never reused by a stranger.
pub const FIRST_SPAWNABLE: usize = 7;

// Per-slot capabilities (the capability model for who-may-do-what).
// Because task-slot roles are static (see `NUM_TASKS`'s doc comment - 0
// shell, 1 idle, 2 fsd, 3 cond, 4 netd, 5 accountd, 6 sshd, 7..11 spawnable), a task's
// capabilities are a pure function of its slot: no stored table, no mutable
// state, and a restarted server or a spawned child automatically gets the
// right caps. The whole policy lives in `caps_for_slot`. Packed in one `u32`:
// the low `NUM_TASKS` bits are the IPC send-mask (added in the who-may-call-
// whom stage), and the resource caps live at bit 16 and up - clear of the
// send-mask for any `NUM_TASKS` up to 16, so raising the slot count can't
// collide with them (it nearly did at NUM_TASKS=10, when the send-mask first
// reached bit 9 - CAP_CON's old home).
//
/// `CAP_BLOCK`: may use the `BLOCK_*` syscalls (raw disk access). Only the
/// filesystem server holds it - the "supervised" in "supervised EL0
/// process".
pub(crate) const CAP_BLOCK: u32 = 1 << 16;
/// `CAP_CON`: may use `CON_WRITE`/`FB_*` (the console device; `CON_INFO`,
/// the screen's size, is open to every task since 2026-10-07).
/// Only the console server holds it - ordinary tasks reach the console
/// only through it (a `DSPOP_WRITE` message).
pub(crate) const CAP_CON: u32 = 1 << 17;
/// `CAP_NET`: may use `NET_SEND`/`NET_RECV` (the virtio-net device). Only
/// the network server holds it - ordinary tasks reach the network only
/// through it (a `NETOP_*` message).
pub(crate) const CAP_NET: u32 = 1 << 18;
/// `CAP_LOG`: may use `LOG_READ` (the kernel's boot log). Only the
/// filesystem server holds it - it serves the log as `/proc/log`, root's
/// to read, and every other task reaches it only through that file.
pub(crate) const CAP_LOG: u32 = 1 << 19;
/// `CAP_TERM`: may open terminals (`TERM_OPEN`) and so feed, read, resize,
/// stage onto and close the ones it opened (SSH step 7d,
/// docs/roadmap/roadmap-terminals.md, decision T5). Only the SSH server
/// holds it.
pub(crate) const CAP_TERM: u32 = 1 << 20;

// Send-mask bits (low `NUM_TASKS` bits of a `Caps` word): bit `t` set means
// "may initiate a send/call to slot `t`". Named per target for readability.
const TO_SHELL: u32 = 1 << 0; // slot 0
const TO_FSD: u32 = 1 << (syscall_abi::FSD_TASK as u32); // slot 2
const TO_CON: u32 = 1 << (syscall_abi::CON_TASK as u32); // slot 3
const TO_NET: u32 = 1 << (syscall_abi::NET_TASK as u32); // slot 4
const TO_ACCT: u32 = 1 << (syscall_abi::ACCT_TASK as u32); // slot 5
const TO_SSHD: u32 = 1 << (syscall_abi::SSHD_TASK as u32); // slot 6
/// Every spawnable slot's bit ([`FIRST_SPAWNABLE`]..NUM_TASKS) - the shell's
/// send-mask so it can relay pipe input to any child it spawns. Computed from
/// the two constants, so raising `NUM_TASKS` widens it automatically.
const TO_SPAWNABLE: u32 = ((1u32 << NUM_TASKS) - 1) & !((1u32 << FIRST_SPAWNABLE) - 1);

/// The capability set for `slot`, a pure function of the slot's static role.
/// This is the single source of truth for the capability policy - the
/// send-mask (who this slot may initiate IPC to) plus resource caps.
/// Validated against every real IPC flow (see docs/CHANGELOG.md's "A
/// capability model for who-may-call-whom"): servers answer calls with
/// `MSG_REPLY`, which needs no right, so only *unsolicited* sends need a mask
/// bit.
fn caps_for_slot(slot: usize) -> u32 {
    match slot as u64 {
        // Shell: calls the filesystem, console, network and account servers,
        // and sends pipe input to its spawned children. TO_ACCT since step 4
        // of docs/roadmap/roadmap-user-keys.md: the boot shell's `login` sends
        // ACCTOP_UPGRADE after a version-1 login, the one request a login makes
        // of the account server. Every spawnable slot (a nested login shell
        // included) already held it.
        0 => TO_FSD | TO_CON | TO_NET | TO_ACCT | TO_SPAWNABLE,
        // Idle: never sends.
        1 => 0,
        // Filesystem server: logs to the console server; owns the disk.
        // (Its replies are MSG_REPLY, which needs no right.) TO_NET since
        // 2026-11-22, for one message: NETOP_ROOT_MOUNTED, the notice that
        // tree 0 has mounted, so a netd that loaded with nothing mounted
        // reads its configuration again. The mask cannot narrow TO_NET to
        // one op, so netd refuses anything else from this slot
        // (drain_mailbox).
        // CAP_LOG since 2026-12-06: it serves the boot log as /proc/log.
        syscall_abi::FSD_TASK => TO_CON | TO_NET | CAP_BLOCK | CAP_LOG,
        // Console server: only ever replies (MSG_REPLY), so no send-mask
        // bits; owns the console device.
        syscall_abi::CON_TASK => CAP_CON,
        // Network server: logs to the console server, and calls the
        // filesystem server (its HTTP server reads files from fsd to serve
        // them - netd is fsd's first non-shell client); owns the NIC.
        // (Its replies are MSG_REPLY, which needs no right.) It used to
        // hold a TO_NET self-send bit *only* so it could DELEGATE the reply
        // capability to the remote-exec child it spawns; since 2026-09-06 a
        // child is granted its spawner at spawn, so the bit and netd's
        // explicit grant were both no-ops and are gone - the evidence that the
        // parent-child rule subsumes the special case.
        syscall_abi::NET_TASK => TO_FSD | TO_CON | CAP_NET,
        // Account server: reads and writes /etc/passwd + /etc/shadow through the
        // filesystem server, and logs to the console. It holds NO device
        // capability at all - its privilege is not a resource but a POLICY one
        // (it will write a password for a caller who cannot write /etc/shadow),
        // and that lives in its own code, gated on the caller identity the kernel
        // reports. (Its replies are MSG_REPLY, which needs no right.)
        syscall_abi::ACCT_TASK => TO_FSD | TO_CON,
        // SSH server: reads the host key, accounts and authorized_keys
        // through the filesystem server, logs to the console, and holds its
        // listener and each session as /net/tcp files at the network
        // server. No device capability: its commands are spawned as the
        // user who logged in, and it delegates TO_NET to each (a child is
        // granted its spawner at spawn, so the command's output reaches it).
        // CAP_TERM since SSH step 7d: a terminal for each session's shell.
        syscall_abi::SSHD_TASK => TO_FSD | TO_CON | TO_NET | CAP_TERM,
        // Spawnable slots: may reach the servers a program legitimately needs
        // (fsd for a nested shell, cond for output) and message the shell
        // (e.g. pong's unsolicited echo). Not the NIC, not each other, not
        // idle, no devices.
        // TO_ACCT is deliberately given to EVERY spawnable slot rather than
        // delegated per-command: `passwd` is a program any user may run, and
        // holding the capability to ASK is not permission to succeed - the server
        // checks the caller's identity itself. Same reasoning that lets every
        // slot reach fsd, which then enforces file permissions.
        // TO_SSHD the same way, for `sshkeygen`'s SSHOP_HOSTKEY, which sshd
        // takes from root alone.
        _ => TO_SHELL | TO_FSD | TO_CON | TO_ACCT | TO_SSHD,
    }
}

/// Whether `slot` holds capability `cap` (a `CAP_*` bit).
pub(crate) fn cap_has(slot: usize, cap: u32) -> bool {
    caps_for_slot(slot) & cap != 0
}

/// Whether task `src` may initiate an IPC send/call to `dest` (the
/// who-may-call-whom enforcement, checked at the `MSG_SEND`/`MSG_CALL`
/// boundary): `src`'s `caps_for_slot` send-mask, or a right delegated to
/// it, must have `dest`'s bit set. A reply to a call is not a send and is
/// not judged here: it goes by `MSG_REPLY` to the call it names
/// ([`reply_target`]), which is what lets a server (e.g. `cond`, whose
/// send-mask is empty) answer any caller. Until 2026-10-09 a send to a task
/// "blocked in a call to me" was let through as the reply, and that let a
/// late answer complete a later call.
///
/// The kernel's own supervisor ping bypasses this entirely - it calls
/// [`send_message`] directly (not through the syscall boundary), and its
/// ack is intercepted before validation.
pub(crate) fn may_send(src: usize, dest: usize) -> bool {
    if dest >= NUM_TASKS {
        return false;
    }
    // The static mask, or a runtime-delegated right (the `DELEGATE` syscall,
    // see [`DELEGATED_SEND`]) - the one definition of "holds a send right",
    // shared with [`may_delegate`] so the two can never disagree.
    holds_send_right(src, dest)
}

/// The pool dynamically `spawn`ed programs' EL0 regions come from (and a
/// restarted server's): every [`SLOT_ALIGN`]-aligned 2 MiB of RAM the
/// firmware's map called free (`mmu::is_free_ram`), counted down from the
/// top of RAM, one bit each. A region is always exactly one slot:
/// `loader::elf_region_size` refuses a program whose image, heap and stack
/// would not fit one, and that is what `mmu.rs`'s per-task view rests on.
///
/// Until 2026-12-16 this was a bump cursor down from the top of RAM. It
/// took a region back only in LIFO order and leaked it otherwise, and it
/// never refused: no floor, and no look at what the memory was. On QEMU's
/// 512 MiB machine its first region already covered the firmware's
/// runtime memory, and the 31st reached the kernel's own code; leaks got
/// it there (`docs/roadmap/roadmap-ssh.md`, step 0, and
/// `make test-spawn-memory`). Now a region given back in any order is
/// reused, a region is only ever free RAM, and an empty pool is a refusal
/// ([`allocate_runtime_region`] answers `None`).
///
/// `REGION_FREE` and `REGION_USABLE` are bit `k` for the slot whose top is
/// `REGION_TOP - k * SLOT_ALIGN`. `REGION_USABLE` is written once, at
/// [`init_runtime_allocator`], and says which slots belong to the pool at
/// all: a region the pool never handed out (a boot program's, loaded
/// before the exit) is not taken into it when its task ends.
const REGION_SLOTS: usize = 4096;
const REGION_WORDS: usize = REGION_SLOTS / 64;
static REGION_TOP: AtomicU64 = AtomicU64::new(0);
static REGION_USABLE: [AtomicU64; REGION_WORDS] = [const { AtomicU64::new(0) }; REGION_WORDS];
static REGION_FREE: [AtomicU64; REGION_WORDS] = [const { AtomicU64::new(0) }; REGION_WORDS];

/// Must be called once, after `mmu::install_identity_map`'s first call
/// (needs the stashed `memory_map`) and before any
/// `allocate_runtime_region` call. Logs the pool's size and the slots
/// skipped as not free, which `make test-spawn-memory` reads. At most [`REGION_SLOTS`] slots are
/// considered, the top 8 GiB; RAM below them is not used for programs.
pub(crate) fn init_runtime_allocator() {
    let (min_addr, max_addr) = crate::mmu::ram_span();
    let top = max_addr & !(SLOT_ALIGN - 1);
    REGION_TOP.store(top, Ordering::Relaxed);
    let mut count = 0u64;
    let mut skipped = 0u64;
    let mut lowest = top;
    for k in 0..REGION_SLOTS {
        let slot_top = top - k as u64 * SLOT_ALIGN;
        if slot_top < min_addr.saturating_add(SLOT_ALIGN) || slot_top < SLOT_ALIGN {
            break;
        }
        let base = slot_top - SLOT_ALIGN;
        if crate::mmu::is_free_ram(base, slot_top) {
            REGION_USABLE[k / 64].fetch_or(1 << (k % 64), Ordering::Relaxed);
            REGION_FREE[k / 64].fetch_or(1 << (k % 64), Ordering::Relaxed);
            count += 1;
            lowest = base;
        } else {
            skipped += 1;
        }
    }
    // The skipped count is what `make test-spawn-memory` holds against the
    // kernel's own image: the slots it spans are never free, so a pool that
    // stopped asking the map would skip none of them.
    crate::console::println!(
        "Ouroboros kernel: runtime regions: {count} of 2 MiB in the firmware's free RAM, {lowest:#x}..{top:#x}, {skipped} skipped as not free"
    );
}

/// The pool's slot for a region based at `base`, if it is one of its
/// usable slots: aligned, inside the span, and free RAM at boot.
fn region_slot(base: u64) -> Option<usize> {
    let top = REGION_TOP.load(Ordering::Relaxed);
    if !base.is_multiple_of(SLOT_ALIGN) || base >= top {
        return None;
    }
    let k = ((top - base) / SLOT_ALIGN - 1) as usize;
    if k >= REGION_SLOTS || REGION_USABLE[k / 64].load(Ordering::Relaxed) & (1 << (k % 64)) == 0 {
        return None;
    }
    Some(k)
}

/// Hands out one region of `size` bytes from the pool: the highest free
/// slot, as the cursor did, already identity-mapped EL1-accessible (all
/// of discovered RAM is, unconditionally - see `mmu.rs`) but not yet
/// EL0-accessible; the caller still has to fold the returned `(base,
/// size)` into a fresh call to `mmu::rebuild_with_el0_regions` before any
/// EL0 task can actually touch it. `None` when no slot is free, or when
/// `size` is past one slot (which `loader::elf_region_size` already
/// refuses): the caller refuses the spawn or the restart. A slot is taken
/// by clearing its bit, so two takers can never get the same one.
pub(crate) fn allocate_runtime_region(size: u64) -> Option<u64> {
    if size == 0 || size > SLOT_ALIGN {
        return None;
    }
    let top = REGION_TOP.load(Ordering::Relaxed);
    for (w, word) in REGION_FREE.iter().enumerate() {
        loop {
            let bits = word.load(Ordering::Relaxed);
            if bits == 0 {
                break;
            }
            let bit = bits.trailing_zeros() as usize;
            let mask = 1u64 << bit;
            if word.fetch_and(!mask, Ordering::Relaxed) & mask != 0 {
                let k = w * 64 + bit;
                return Some(top - (k as u64 + 1) * SLOT_ALIGN);
            }
        }
    }
    None
}

/// Gives a region back to the pool, in any order. A region the pool did
/// not hand out (a boot program's, or none: `(0, 0)`) is left alone, and
/// so is one already free: a second free of a slot cannot hand it to two
/// tasks.
pub(crate) fn free_runtime_region(base: u64, size: u64) {
    if size == 0 {
        return;
    }
    if let Some(k) = region_slot(base) {
        REGION_FREE[k / 64].fetch_or(1 << (k % 64), Ordering::Relaxed);
    }
}

const IDLE_REGION_SIZE: usize = 0x1000;

/// 4KB, well under the ~8KB rustc/PE-COFF alignment ceiling that forced
/// `loader.rs` to load task 0's program at runtime instead of compiling it
/// in (see that module's doc comment). That ceiling only bites at large
/// alignments; a single page was always fine, which is why the idle task
/// alone never needed to move off this compile-time-static approach.
#[repr(align(0x1000))]
struct IdleRegion(SyncCell<[u8; IDLE_REGION_SIZE]>);

impl IdleRegion {
    const fn get(&self) -> *mut [u8; IDLE_REGION_SIZE] {
        self.0.get()
    }
}

static IDLE_REGION: IdleRegion = IdleRegion(SyncCell::new([0; IDLE_REGION_SIZE]));

global_asm!(
    r#"
.text
.global el0_idle_template
el0_idle_template:
1:
nop
b 1b
.global el0_idle_template_end
el0_idle_template_end:
"#
);

unsafe extern "C" {
    /// Opaque - only used for its address, to find and size the template
    /// to copy.
    static el0_idle_template: c_void;
    static el0_idle_template_end: c_void;
}

// `[const { … }; NUM_TASKS]` (not an explicit literal) so these per-slot
// arrays auto-scale when NUM_TASKS changes (Stage 0) - the initializer is the
// same for every slot, and the wrapper types aren't `Copy`, so the repeat
// needs the inline-const form.
static TASKS: [SyncCell<Context>; NUM_TASKS] =
    [const { SyncCell::new(Context::zeroed()) }; NUM_TASKS];

/// Each task's own `(base, size)` EL0 region, recorded at creation time
/// (`init` for the boot slots, `spawn` for any later one) and zeroed by
/// [`end_task`] when the task ends, so a record is only as stable as the
/// slot's occupant: the next `spawn` into that slot writes a different
/// region. Needed so `spawn` and the enders can rebuild the *full*
/// `el0_regions` array `mmu::rebuild_with_el0_regions` expects (every
/// still-live task's region) without walking anything else.
static REGIONS: [SyncCell<(u64, u64)>; NUM_TASKS] =
    [const { SyncCell::new((0, 0)) }; NUM_TASKS];

/// The `el0_regions` array every `mmu::rebuild_with_el0_regions` call
/// needs: every task slot's own region, `(0, 0)` for any `Unused` one
/// (already treated as "no region" by `mmu.rs`'s `overlaps_any`, same
/// convention `main.rs`'s own boot-time call already relies on).
/// Which task is currently executing, as a plain index: the
/// compatibility spelling for the per-task lookups in `syscall.rs` that
/// still take one. New code takes [`current_index`], the typed form
/// every switch path and ender uses, and converts at the call site.
pub(crate) fn current_task() -> usize {
    current_index().index()
}

/// Whether `slot` is the boot program or the idle task, the two slots
/// that have nothing to fall back to if they fault (`exceptions.rs`).
pub(crate) fn is_boot_or_idle(slot: TaskIndex) -> bool {
    slot == TaskIndex::FIRST || slot == TaskIndex::IDLE
}

/// The `(base, size)` region recorded for task `i` at creation time
/// (`(0, 0)` for the unused/never-created case).
pub(crate) fn task_region(i: usize) -> (u64, u64) {
    unsafe { *REGIONS[i].get() }
}

/// Task `i`'s state as its ABI code (`syscall-abi`'s `TASK_STATE_*`) -
/// the `TASK_STATE` syscall's whole implementation, bounds check aside.
pub(crate) fn task_state_code(i: usize) -> u64 {
    match unsafe { *STATES[i].get() } {
        TaskState::Unused => syscall_abi::TASK_STATE_UNUSED,
        TaskState::Runnable => syscall_abi::TASK_STATE_RUNNABLE,
        TaskState::Blocked(_) => syscall_abi::TASK_STATE_BLOCKED,
        TaskState::Zombie(_) => syscall_abi::TASK_STATE_ZOMBIE,
    }
}

/// The `WAIT` syscall's non-blocking half: `Some(status)` if `target`
/// is already a zombie (reaped here - see `WaitReason::TaskExit`),
/// `None` if it's still alive and the caller should block on
/// `WaitReason::TaskExit(target)`. Validation (range, protected,
/// self-wait) is the syscall layer's job.
pub(crate) fn try_reap(target: usize) -> Option<u64> {
    match unsafe { *STATES[target].get() } {
        TaskState::Zombie(status) => {
            unsafe { *STATES[target].get() = TaskState::Unused };
            Some(status)
        }
        _ => None,
    }
}

/// A zombie's exit status **without reaping it** (`Some(status)` only when
/// `target` is a `Zombie`; `None` for any live/unused slot) - the read-only
/// peek behind the `TASK_EXIT_CODE` syscall, so `ps` can show the code while
/// the slot is still held. Unlike [`try_reap`], leaves the state untouched.
pub(crate) fn zombie_status(target: usize) -> Option<u64> {
    match unsafe { *STATES[target].get() } {
        TaskState::Zombie(status) => Some(status),
        _ => None,
    }
}

pub(crate) fn el0_regions() -> [(u64, u64); NUM_TASKS] {
    core::array::from_fn(|i| unsafe { *REGIONS[i].get() })
}

/// The one task on whose behalf `poll_keyboard_byte` will read hardware
/// at all: the wake-check's poll for a blocked task, a task's own read
/// syscall, and the tick's Ctrl+C poll for a running foreground task all
/// pass the reader, and the poll refuses every other one - see
/// `on_tick`'s doc comment for why exactly one owner exists and what
/// happens to every other task blocked the same way. Runtime state now
/// (it was a hardcoded
/// `const 0` until job control existed): the `FG` syscall reassigns it
/// ([`set_input_owner`]), and **any death of the current owner reverts
/// it to the task that held it when `FG` handed it over**
/// ([`revert_input_owner_if`], run by [`end_task`] on every teardown),
/// if that task is still the same occupant and alive; **to the nearest
/// live link above it** if that task itself died as a link in the chain
/// without owning the keyboard (its entries are spliced out at its own
/// death, see [`PREVIOUS_OWNERS`]); **else to task 0**.
/// Task 0 can never die (`EXIT` and `KILL` both refuse it), so the
/// fallback is always valid, the same permanence argument the original
/// hardcoding relied on, now load-bearing for the revert too.
///
/// One owner a terminal ([`NUM_TERMINALS`], indexed by [`terminal_of`] the
/// task), since SSH step 7c (docs/roadmap/roadmap-terminals.md): the rules
/// above hold within each terminal, with its root ([`terminal_root`]) in
/// task 0's place.
static INPUT_OWNERS: [AtomicUsize; NUM_TERMINALS] = [const { AtomicUsize::new(0) }; NUM_TERMINALS];

/// Who owned the keyboard when each task was last handed it by `FG`, as a
/// packed identity ([`task_id_of`]; `0` = never handed over), so that its
/// death returns the keyboard to the shell that ran it and not to the boot
/// shell regardless. That distinction is the nested shell: with the revert
/// hardwired to task 0, a shell spawned from the boot shell lost the
/// keyboard the moment its first command exited, and its next prompt never
/// read a byte (witnessed 2026-09-20: `exec /EFI/ORBS/SH.BIN`, `fg 6`, log
/// in, `cd /EFI`, `echo hi`, then `pwd` printed `/`, the boot shell's cwd,
/// and `ps` showed task 0 runnable and task 6 blocked). An IDENTITY and not
/// a slot, for the same reason as [`PARENTS`]: the slot can be reaped and
/// re-spawned while the child runs, and a bare slot number would then hand
/// the keyboard to a stranger. The previous owner rather than the parent
/// because every previous owner was a valid `FG` target when it was
/// recorded (task 0 or a spawnable slot), so the revert can never route the
/// keyboard to a protected task; a parent can be a server (netd's
/// remote-exec children).
///
/// **The table is a stack, rooted at task 0, and `FG` keeps it one.** An
/// `FG` to a task that is not in the chain below the owner pushes (the
/// target's entry becomes the owner); an `FG` to a task that IS in the
/// chain pops (every entry above the target is cleared, the target's own
/// is left alone), so the table can never hold a cycle. It could before:
/// an unconditional push let shell 7, handed the keyboard by shell 6,
/// `fg 6` and overwrite 6's link to task 0 with a link back to 7, and
/// after a kill inside that loop the revert once stranded the keyboard on
/// an empty slot, and once left a live nested prompt unreachable behind
/// the boot shell's `WAIT` (both witnessed 2026-09-20, the recipes in
/// `scripts/test-keyboard-chain.sh`). The reader ([`revert_input_owner_if`])
/// relies on the shape rather than repairing it.
static PREVIOUS_OWNERS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];

/// How each task was foregrounded: `true` = a foreground COMMAND the caller
/// will `WAIT` on (Ctrl+C terminates it), `false` = a session handed over with
/// a bare `fg` (Ctrl+C detaches it, see [`interrupt_key_check`]). Recorded by
/// [`set_input_owner`] INSIDE the `FG` that makes the task the owner, so it is
/// correct the instant that task runs - unlike inferring it from the caller's
/// `WAIT` state alone, which is briefly wrong in the window between
/// `run_found_command`'s `FG` and its `WAIT` (review of #151). It is OR'd with a
/// live scan for a task blocked in `WAIT` on the owner (`task_waited_on`), which
/// covers a bare `fg` back to a still-waited task that clears this flag. Indexed
/// by owner slot; only the current owner's entry is read, so stale entries for
/// former owners are harmless.
static FOREGROUND_COMMAND: [AtomicBool; NUM_TASKS] = [const { AtomicBool::new(false) }; NUM_TASKS];

/// A foreground task the Ctrl+C escape hatch (`interrupt_key_check`) has marked
/// for death, killed by [`on_tick`] at a safe point (the only place this kernel
/// tears a task down and switches away). Holds the task's packed identity
/// (`generation << TASK_ID_SLOT_BITS | slot`, see [`task_id_of`]), not its
/// slot: the slot can be reaped and re-spawned between the mark and the tick,
/// and a bare slot number would then name the new occupant, who was never
/// interrupted. `0` = nothing pending (generations start at 1, so 0 never
/// names a task). The kill is deferred to `on_tick` rather than done inline
/// in the keyboard poll because the poll runs in contexts (a wake-check pass,
/// a syscall) where switching away from a task isn't safe - `on_tick` already
/// owns that. The key that marked it rides in the same value
/// ([`PENDING_KILL_BY_QUIT`]), so the mark and the key the kill line names
/// are one store and one swap, and cannot disagree.
///
/// One a terminal since SSH step 7c, so a Ctrl+C on one terminal never
/// overwrites another's mark made in the same tick.
static PENDING_KILLS: [AtomicU64; NUM_TERMINALS] = [const { AtomicU64::new(0) }; NUM_TERMINALS];

/// Set in [`PENDING_KILLS`] beside the identity when Ctrl+\ made the mark
/// rather than Ctrl+C, so the kill line names the key the user pressed: in
/// raw mode Ctrl+C never kills, and a line saying it did would point at the
/// wrong way out. The top bit: a packed identity never reaches it (the
/// generation would need 2^55 spawns).
const PENDING_KILL_BY_QUIT: u64 = 1 << 63;

/// Whether task `slot` is marked for the Ctrl+C or Ctrl+\ kill that
/// [`on_tick`] has not carried out yet: such a task reads no more keys, so
/// nothing typed after the interrupt goes to the program it ends (the
/// fourth high review of #238: the tick's wake-check ran before the kill
/// and handed the doomed program the next key). Also a task another core
/// is about to end ([`DOOMED`], multi-core step 4(d)): the Ctrl+C has been
/// carried out as far as this core can, and until that core ends it, the
/// task neither reads keys nor has a second Ctrl+C judged as its own (the
/// high review of #266); the keys wait for the owner after it.
pub(crate) fn kill_pending_for(slot: usize) -> bool {
    let marked = PENDING_KILLS[terminal_of(slot)].load(Ordering::Relaxed) & !PENDING_KILL_BY_QUIT;
    let doomed = DOOMED.get(slot).map_or(0, |d| d.load(Ordering::Relaxed));
    let id = task_id_of(slot);
    (marked != 0 && id == Some(marked)) || (doomed != 0 && id == Some(doomed))
}

/// Ctrl+C (ETX): ends or detaches a cooked keyboard owner, and is an ordinary
/// byte to a raw one (`KBD_MODE`). With [`KEY_QUIT`], the one spelling of
/// the interrupt bytes for the kernel's own decisions:
/// [`interrupt_key_check`] and `syscall.rs`'s read-ahead name these. xhci.rs
/// names [`KEY_QUIT`] for Ctrl+\ but makes Ctrl+C by the general Ctrl+letter
/// rule (`1 + (keycode - 0x04)`), as a serial terminal does, so this value
/// is the byte those devices send for Ctrl+C, not a choice the kernel can
/// change here.
pub(crate) const KEY_INTERRUPT: u8 = 0x03;
/// Ctrl+\ (FS): ends or detaches the keyboard owner in every mode, the way
/// out no program can opt out of.
pub(crate) const KEY_QUIT: u8 = 0x1c;

/// What a keyboard byte means as it is read, decided once, by
/// [`interrupt_key_check`], for both readers in `syscall.rs` (the direct read
/// and the read-ahead), so the boot shell's case has one spelling.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyVerdict {
    /// An ordinary byte for the reader.
    Byte,
    /// An interrupt the kernel acted on (a kill marked or a session
    /// detached): the byte is swallowed and pending input flushed.
    Consumed,
    /// Ctrl+C or Ctrl+\ with the boot shell owning the keyboard: no kill,
    /// but the interrupt for the boot shell's waits
    /// (`syscall::keyboard_interrupts_wait`), which flushes the keys typed
    /// ahead of it like every interrupt. When the boot shell is reading its
    /// line instead, it is an ordinary byte its line editor ignores.
    BootInterrupt,
}

/// Each task's keyboard mode (`KBD_MODE`): `true` = raw, where Ctrl+C is an
/// ordinary byte for [`interrupt_key_check`]; `false` = cooked, the default.
/// Indexed by slot and reset by [`end_task`], so the mode ends with the
/// task and the slot's next occupant starts cooked.
static KBD_RAW: [AtomicBool; NUM_TASKS] = [const { AtomicBool::new(false) }; NUM_TASKS];

/// Sets task `task`'s keyboard mode (`KBD_MODE`): raw when `raw`.
pub(crate) fn set_kbd_raw(task: usize, raw: bool) {
    KBD_RAW[task].store(raw, Ordering::Relaxed);
}

/// Whether task `task` is in raw keyboard mode.
pub(crate) fn kbd_raw(task: usize) -> bool {
    KBD_RAW[task].load(Ordering::Relaxed)
}

/// How many terminals there are. Terminal 0 is the console: the keyboard
/// devices and `cond`. SSH step 7c (docs/roadmap/roadmap-terminals.md) moved
/// the console's keyboard state into tables indexed by terminal
/// ([`INPUT_OWNERS`], [`PENDING_KILLS`]) before any second terminal exists,
/// so that move is judged by the console's rigs alone; step 7d added the
/// SSH server's ([`crate::terminal`]), one a session.
pub(crate) const NUM_TERMINALS: usize = 1 + crate::terminal::SESSIONS;

/// Each task's terminal: its spawner's, set by [`spawn`] (decision T2 of the
/// terminals plan), and 0 for every boot-loaded task. Reset to 0 by
/// [`end_task`] after the keyboard revert, which reads it. A task never
/// changes terminal while it lives.
static TERMINAL_OF: [AtomicUsize; NUM_TASKS] = [const { AtomicUsize::new(0) }; NUM_TASKS];

/// Task `task`'s terminal.
pub(crate) fn terminal_of(task: usize) -> usize {
    TERMINAL_OF[task].load(Ordering::Relaxed)
}

/// The task terminal `term`'s keyboard falls back to, which Ctrl+C never
/// kills or detaches: task 0, the boot shell, for the console. It never
/// dies (`EXIT` and `KILL` refuse it), which is what makes it the fallback.
/// A session's is the task `TERM_STAGE`'s spawn started on it
/// ([`crate::terminal::root`]), whose end hangs the terminal up
/// ([`terminal_task_ended`]) so nothing on it outlives its fallback; before
/// that spawn and after that end the answer is 0, a task on the console,
/// which [`interrupt_key_check`] and the reads both refuse to treat as the
/// session's.
fn terminal_root(term: usize) -> usize {
    debug_assert!(term < NUM_TERMINALS);
    if term == 0 {
        TaskIndex::FIRST.index()
    } else {
        crate::terminal::root(term).unwrap_or(0)
    }
}

/// Starts task `slot`, just spawned, as terminal `term`'s root
/// (`TERM_STAGE`): on that terminal, and its keyboard's owner, with no
/// previous owner below it.
pub(crate) fn attach_root(slot: usize, term: usize) {
    TERMINAL_OF[slot].store(term, Ordering::Relaxed);
    crate::terminal::set_root(term, slot);
    INPUT_OWNERS[term].store(slot, Ordering::Relaxed);
    crate::syscall::keyboard_owner_changed(term);
}

/// Kills every task on terminal `term` but `except`, saying so for each: a
/// hangup (decision T3 of the terminals plan). A task running on another
/// core is ended there, as `KILL` ends one. The task running here, which
/// `kill_task` must not free under its own `eret` (a supervisor's restart
/// of the opener can come in a tick that interrupted a session's task), is
/// marked for the tick's kill instead, as a Ctrl+C marks one. The caller
/// rebuilds the translation tables, as after any teardown.
fn hang_up(term: usize, except: usize) {
    for slot in FIRST_SPAWNABLE..NUM_TASKS {
        if slot == except || terminal_of(slot) != term {
            continue;
        }
        // An exited job no one collected: collected here, since whoever
        // would have is on this terminal and ending with it.
        if try_reap(slot).is_some() {
            crate::console::println!("Ouroboros kernel: terminal {term} hung up: task {slot} had exited, collected");
            continue;
        }
        let Some(t) = live_index(slot) else {
            continue;
        };
        if t == current_index() {
            if let Some(id) = task_id_of(slot) {
                PENDING_KILLS[term].store(id, Ordering::Relaxed);
                crate::console::println!("Ouroboros kernel: terminal {term} hung up: task {slot} marked, the tick ends it");
            }
            continue;
        }
        match kill_task(t) {
            Ended::Now => crate::console::println!("Ouroboros kernel: terminal {term} hung up: task {slot} killed"),
            Ended::OnCore(core) => crate::console::println!(
                "Ouroboros kernel: terminal {term} hung up: task {slot} killed (running on core {core}, which ends it)"
            ),
        }
    }
}

/// Closes session terminal `term` (`TERM_CLOSE`, or its opener's end): every
/// task on it but `except` killed, then its keyboard state and the
/// terminal's own forgotten.
pub(crate) fn close_terminal(term: usize, except: usize) {
    PENDING_KILLS[term].store(0, Ordering::Relaxed);
    hang_up(term, except);
    INPUT_OWNERS[term].store(0, Ordering::Relaxed);
    crate::syscall::keyboard_terminal_closed(term);
    crate::terminal::close(term);
}

/// What task `i`'s end does to the terminals, from [`end_task`] after the
/// keyboard revert: the end of a session's root hangs its terminal up (its
/// keyboard has no fallback left), and the end of an opener closes every
/// terminal it opened, so a restarted SSH server finds none held.
fn terminal_task_ended(i: usize) {
    let term = terminal_of(i);
    if term != 0 && crate::terminal::root(term) == Some(i) {
        crate::terminal::clear_root(term);
        INPUT_OWNERS[term].store(0, Ordering::Relaxed);
        hang_up(term, i);
    }
    let opened = crate::terminal::opened_by(i);
    for term in 1..NUM_TERMINALS {
        if opened & (1 << term) != 0 {
            close_terminal(term, i);
        }
    }
}

/// Whether task `slot` waits where the console's boot shell takes a Ctrl+C
/// as an interrupt of the wait (`KeyVerdict::BootInterrupt`): for a child's
/// end, or for a message.
pub(crate) fn in_interruptible_wait(slot: usize) -> bool {
    matches!(
        unsafe { *STATES[slot].get() },
        TaskState::Blocked(WaitReason::TaskExit(_) | WaitReason::Message { .. })
    )
}

/// `FG`'s effect: hand the keyboard to task `owner`, keeping
/// [`PREVIOUS_OWNERS`] a stack: a push if `owner` is not in the chain below
/// the task that held it, a pop of everything above `owner` if it is.
/// Foregrounding the owner again records nothing. Validation (index in
/// range, slot occupied, not idle) is the syscall layer's job.
pub(crate) fn set_input_owner(owner: usize, foreground_command: bool) {
    // Record HOW `owner` was foregrounded before anything else, so a Ctrl+C
    // arriving the instant after `FG` returns already classifies it correctly
    // (see FOREGROUND_COMMAND). Set even when re-foregrounding the same owner,
    // in case the kind changed.
    if owner < NUM_TASKS {
        FOREGROUND_COMMAND[owner].store(foreground_command, Ordering::Relaxed);
    }
    let term = terminal_of(owner);
    let previous = INPUT_OWNERS[term].swap(owner, Ordering::Relaxed);
    if previous == owner {
        return;
    }
    crate::syscall::keyboard_owner_changed(term);
    // Walk down from `previous`, remembering each link. Reaching `owner`
    // makes this a pop: the links walked are the entries above it.
    let mut walked = [0usize; NUM_TASKS];
    let mut n = 0;
    let mut link = previous;
    while n < NUM_TASKS {
        walked[n] = link;
        n += 1;
        let Some(below) = live_occupant(PREVIOUS_OWNERS[link].load(Ordering::Relaxed)) else {
            break; // the chain ends here: the root, or a link that is gone
        };
        if below.index() == owner {
            for &above in &walked[..n] {
                PREVIOUS_OWNERS[above].store(0, Ordering::Relaxed);
            }
            return;
        }
        link = below.index();
    }
    // A push. The terminal's root never dies, so its entry is never read:
    // `fg 0` from outside the chain records nothing, and the table holds
    // only entries the revert can reach. A holder that is not a task cannot happen,
    // since ownership reverts on death; if a future death path forgets
    // that, say so, as `interrupt_key_check` does for the same state, and
    // record no previous owner rather than a stranger.
    if owner != terminal_root(term) {
        let holder = task_id_of(previous).unwrap_or_else(|| {
            crate::console::println_force!(
                "Ouroboros kernel: keyboard owner slot {previous} holds no task - a kernel bug (its two writers are set_input_owner and revert_input_owner_if)"
            );
            0
        });
        PREVIOUS_OWNERS[owner].store(holder, Ordering::Relaxed);
    }
}

/// The task that owns the keyboard: the only one whose reads consume
/// keystrokes (the `TRY_READ_CHAR`/`READ_CHAR` arms gate on this, and the
/// tick's wake-check polls only for it).
pub(crate) fn input_owner(term: usize) -> usize {
    INPUT_OWNERS[term].load(Ordering::Relaxed)
}

/// If `dying` currently owns the keyboard, hand it back to the task that
/// held it when `dying` was foregrounded ([`PREVIOUS_OWNERS`]), provided
/// that task is still the same occupant and live; otherwise to task 0.
/// Called from [`end_task`], so every task-death path returns the
/// terminal to a task that reads it instead of leaving input routed at an
/// empty slot. This is also what clears `dying`'s entry: the one reader
/// takes it, so no separate clear can be ordered ahead of the read. A
/// task can also die as a LINK in the chain without owning the keyboard
/// (a nested shell killed from a shell below it), so every entry that
/// names `dying` is re-pointed at `dying`'s own previous owner first:
/// the later revert then skips the dead link instead of falling to task
/// 0 past a live shell that is about to read. The splice cannot make an
/// entry name its own task, because the table holds no cycle for it to
/// close: [`set_input_owner`] pops instead of pushing when `fg` names a
/// task already in the chain, which is the invariant this reader relies
/// on.
pub(crate) fn revert_input_owner_if(dying: usize) {
    let previous = PREVIOUS_OWNERS[dying].swap(0, Ordering::Relaxed);
    if let Some(id) = task_id_of(dying) {
        for entry in PREVIOUS_OWNERS.iter() {
            let _ = entry.compare_exchange(id, previous, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
    let term = terminal_of(dying);
    if input_owner(term) != dying {
        return;
    }
    // `0` (never handed over) names slot 0 and no generation, so it fails
    // occupant_is and falls back to task 0 like any stale entry.
    let target = live_occupant(previous).map_or(terminal_root(term), TaskIndex::index);
    INPUT_OWNERS[term].store(target, Ordering::Relaxed);
    crate::syscall::keyboard_owner_changed(term);
}

/// Whether any live task is blocked in [`WaitReason::TaskExit`] on slot
/// `target` - i.e. someone ran `target` as a foreground command and is sitting
/// in the `WAIT`. Used by [`interrupt_key_check`] to decide terminate-vs-detach
/// alongside [`FOREGROUND_COMMAND`]; the scan is `NUM_TASKS` wide, which is
/// small, and runs only on a Ctrl+C.
fn task_waited_on(target: usize) -> bool {
    STATES.iter().any(|st| {
        matches!(unsafe { *st.get() }, TaskState::Blocked(WaitReason::TaskExit(t)) if t == target)
    })
}

/// The escape hatch. When `byte` is an interrupt key the owner's mode
/// honours (Ctrl+\, [`KEY_QUIT`], always; Ctrl+C, [`KEY_INTERRUPT`], only
/// for a cooked owner: a raw one gets it as an ordinary byte,
/// [`KeyVerdict::Byte`]) and a task
/// other than the boot shell owns the keyboard, it does one of two things by
/// whether the owner is a foreground command (its [`FOREGROUND_COMMAND`] flag,
/// OR a live task blocked in `WAIT` on it - see the body): a foreground
/// COMMAND (a `/bin` program `run_found_command` will `WAIT` on) is marked for
/// death ([`PENDING_KILLS`], killed by [`on_tick`]); a SESSION handed over with
/// a bare `fg` is DETACHED, the keyboard reverting to whoever handed it over
/// without killing it, so a stray Ctrl+C at a nested shell's prompt does not
/// throw away its login, cwd and env. Either way the byte is swallowed
/// ([`KeyVerdict::Consumed`]). On a terminate, when the task dies the keyboard
/// reverts the same way. When task 0 (the boot shell) already owns the
/// keyboard, neither key kills: it is [`KeyVerdict::BootInterrupt`], which
/// interrupts the boot shell's waits and is otherwise a byte its line editor
/// ignores.
///
/// The opening summary applies here: a foreground COMMAND is marked for death,
/// a `fg`-handed SESSION is detached. Which of the two `owner` is comes from
/// [`FOREGROUND_COMMAND`], set at `FG` time (not inferred from the parent's
/// live `WAIT` state, which has a window where it is wrong - review of #151).
/// This is what makes interactive `/bin` programs viable: run an editor or a
/// REPL, Ctrl+C kills it and drops back to the shell; a `fg`d shell instead
/// detaches, and `fg` resumes it. It is still not a *signal*; nothing is
/// delivered to the program for it to catch (an editor can't offer "save
/// first"). That's a later refinement (signals, or a raw-input mode).
///
/// **A foreground COMMAND is terminated; a handed-over SESSION is detached.**
/// The two look identical from here - both are a non-zero keyboard owner with a
/// previous owner - but they mean different things, and Ctrl+C should too. The
/// previous owner is the task that handed `owner` the keyboard (`FG`, recorded
/// in [`PREVIOUS_OWNERS`]). If that task is blocked in [`WaitReason::TaskExit`]
/// on `owner`, it ran `owner` as a foreground command (the shell's
/// `run_found_command`: `FG` then `WAIT`) and is sitting in that `WAIT`; Ctrl+C
/// terminates `owner` and the `WAIT` wakes with `TASK_KILLED_STATUS`, dropping
/// back to it. If the previous owner is instead at its OWN prompt (not waiting
/// on `owner` - it handed the keyboard over with a bare `fg` and returned to
/// read its own line), `owner` is an interactive session, and terminating it on
/// a stray Ctrl+C would throw away a live login, cwd and env. So Ctrl+C
/// **detaches** it instead: the keyboard reverts to that previous owner, `owner`
/// stays alive, and a later `fg` resumes it. Non-destructive and escapable -
/// the byte is still consumed here either way ([`KeyVerdict::Consumed`]), it
/// is the effect that differs. Task 0 (the boot shell) is never an `owner`
/// here (the guard below answers [`KeyVerdict::BootInterrupt`] first).
///
/// **Ctrl+\ (`0x1c`, FS) does the same in every mode, and Ctrl+C only in
/// cooked mode**: an owner in raw mode ([`KBD_RAW`], `KBD_MODE`) gets Ctrl+C
/// as an ordinary byte, so Ctrl+\ is the way out no program can opt out of
/// (`docs/roadmap/roadmap-ctrl-c.md`, D1 and D2). At the boot shell either
/// is [`KeyVerdict::BootInterrupt`]: it never kills there, it interrupts the
/// boot shell's waits (for a child, or for a message, its calls to the
/// servers included), and its line editor ignores the byte.
pub(crate) fn interrupt_key_check(term: usize, byte: u8) -> KeyVerdict {
    let owner = input_owner(term);
    // A session's keyboard with no owner of its own (no root yet, or its
    // root ended): never judged as task 0's.
    if term != 0 && (owner == 0 || terminal_of(owner) != term) {
        return KeyVerdict::Byte;
    }
    if owner == terminal_root(term) {
        return if byte == KEY_INTERRUPT || byte == KEY_QUIT { KeyVerdict::BootInterrupt } else { KeyVerdict::Byte };
    }
    match byte {
        KEY_QUIT => {}
        KEY_INTERRUPT if !kbd_raw(owner) => {}
        _ => return KeyVerdict::Byte,
    }
    // The occupant, not the slot: see PENDING_KILLS. An owner that is not a
    // task (an Unused slot) cannot happen, since ownership reverts on
    // death; if a future death path forgets that, say so rather than
    // silently eat every Ctrl+C, and let the byte through.
    let Some(id) = task_id_of(owner) else {
        crate::console::println_force!(
            "Ouroboros kernel: keyboard owner slot {owner} holds no task - a kernel bug (its two writers are set_input_owner and revert_input_owner_if)"
        );
        return KeyVerdict::Byte;
    };
    // Terminate a foreground COMMAND; detach a `fg`-handed SESSION. Two signals,
    // OR'd, because each covers a case the other misses (both found by the
    // review of #151):
    //  - The flag recorded at `FG` time. `run_found_command` does `FG` then
    //    `WAIT`, and inferring intent from the caller's live `WAIT` state alone
    //    would misread a foreground command as a session in the window between
    //    those two syscalls, detaching it into an orphan that can no longer read
    //    the keyboard. The flag is set inside the `FG`, so it is right at once.
    //  - Any task actually blocked in `WAIT` on `owner`. A bare `fg` back to a
    //    task its parent is still waiting on (popping the chain) clears that
    //    task's flag, but the parent is still in the `WAIT`; terminating is what
    //    wakes it, and detaching would strand it holding the keyboard. The flag
    //    cannot see this (it was just cleared) but the waiter is right there.
    if FOREGROUND_COMMAND[owner].load(Ordering::Relaxed) || task_waited_on(owner) {
        // Terminate: a task is, or is about to be, blocked in `WAIT` on `owner`,
        // and its `WAIT` wakes with `TASK_KILLED_STATUS`.
        let by_quit = if byte == KEY_QUIT { PENDING_KILL_BY_QUIT } else { 0 };
        PENDING_KILLS[term].store(id | by_quit, Ordering::Relaxed);
        return KeyVerdict::Consumed;
    }
    // Detach: hand the keyboard back to whoever handed it over (or task 0 if
    // none is live) without killing `owner`. This only flips the ownership
    // atomic - no task teardown, no context switch - so it is safe from the
    // poll context that `PENDING_KILLS` is deferred out of. `owner`'s
    // `PREVIOUS_OWNERS` entry is left intact, so a later `fg owner` resumes it
    // (`set_input_owner` re-records the same link).
    let target = live_occupant(PREVIOUS_OWNERS[owner].load(Ordering::Relaxed)).map_or(terminal_root(term), TaskIndex::index);
    INPUT_OWNERS[term].store(target, Ordering::Relaxed);
    // Every change of owner trims a cut key, this one too, though the
    // interrupt's flush that follows empties the queue anyway: the trim is
    // the rule, not a side effect of the flush (fifth high review of #238).
    crate::syscall::keyboard_owner_changed(term);
    KeyVerdict::Consumed
}

/// One queued IPC message: who sent it, how long it is, and the bytes
/// (copied in at send time, copied out at receive time - no shared
/// memory anywhere in this design, deliberately: copying is the
/// isolation-friendly semantics, and at 64 bytes the cost is nothing).
#[derive(Clone, Copy)]
struct Message {
    sender: u8,
    /// u16, not u8: messages grew past 255 bytes when the filesystem
    /// protocol's payloads moved inline (see syscall-abi's
    /// MSG_MAX_LEN doc).
    len: u16,
    /// The sender's credential **as of the moment it sent this**, not as of
    /// the moment the receiver gets around to looking. See [`SENDER_CREDS`] for
    /// why the difference is a privilege escalation and not a nicety.
    cred: Cred,
    data: [u8; MSG_MAX],
}

/// A task's full credential: packed `(gid << 32) | uid` plus the supplementary
/// group list, which travels with it (the `SET_ID` group half exists precisely
/// so identity and membership can never be set out of step - so they must never
/// be *captured* out of step either).
#[derive(Clone, Copy)]
struct Cred {
    id: u64,
    /// The sender's packed task identity (slot and generation) at the same
    /// instant - the answer to `SENDER_TASK`. Captured here rather than read
    /// back later for the reason `id` is: by the time a server looks, the slot
    /// may hold someone else.
    task: u64,
    /// The call this message opens, as the handle `SENDER_CALL` answers and
    /// `MSG_REPLY`/`SAFECOPY` take: `(call number << TASK_ID_SLOT_BITS) |
    /// slot` for a `MSG_CALL`'s request, `KERNEL_SENDER` for the supervisor's
    /// ping (its reply is the ack), 0 for a plain `MSG_SEND`, which nobody
    /// answers. See [`CURRENT_CALLS`].
    call: u64,
    groups: [u32; syscall_abi::MAX_SUPP_GROUPS],
    n_groups: u8,
    /// False for the initial value: "this task has not received a message", as
    /// distinct from "its sender was root with no groups".
    present: bool,
}

impl Cred {
    const fn none() -> Self {
        Cred { id: 0, task: 0, call: 0, groups: [0; syscall_abi::MAX_SUPP_GROUPS], n_groups: 0, present: false }
    }
}

/// Snapshot `task`'s credential, for capture at send time.
///
/// Not every sender is a task: the supervisor's health ping is sent as
/// [`syscall_abi::KERNEL_SENDER`] (0xFE), which indexes nothing. Such a message
/// carries NO credential rather than a synthesized root one - a server that
/// tried to authorize it would then fail closed, which is the right answer for
/// a message the kernel sent on nobody's behalf.
fn cred_of(task: usize) -> Cred {
    if task >= NUM_TASKS {
        return Cred::none();
    }
    let mut groups = [0u32; syscall_abi::MAX_SUPP_GROUPS];
    let n = groups_of(task, &mut groups).min(syscall_abi::MAX_SUPP_GROUPS);
    Cred { id: id_of(task), task: task_id_of(task).unwrap_or(0), call: 0, groups, n_groups: n as u8, present: true }
}

/// The call each task is making: the number of its `MSG_CALL` in progress,
/// from a boot-wide counter that never repeats ([`NEXT_CALL`]), and 0 once
/// the call is over (answered, cut short by an interrupt, failed by its
/// server's death, or its task dead). A reply names the
/// call it answers by this number (the handle in [`Cred::call`]), and is
/// delivered only while its task is still blocked in that call
/// ([`reply_target`]). So the answer to a call the caller left (the boot
/// shell's Ctrl+C) is refused rather than taken by the caller's next call to
/// the same server, and an answer for a dead caller never reaches a task that
/// took its slot and is calling the same server. The rule until 2026-10-09
/// was "the caller is blocked calling me", which both of those passed.
static CURRENT_CALLS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];
/// The packed identity of the task each slot's occupant last spawned, set
/// inside the `SPAWN` that started it and read by `SPAWNED_ID`; `GET_ID_ERR`
/// before a `SPAWN` and after a failed one. A child that ends at once, its
/// slot then refilled, is still named here, which a `TASK_IDENTITY` read
/// after the `SPAWN` was not (S3 of `roadmap-ssh.md`).
static SPAWNED: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(syscall_abi::GET_ID_ERR) }; NUM_TASKS];

/// `parent`'s next `SPAWN` begins: what it last spawned is forgotten, so a
/// failure answers `GET_ID_ERR` and not the child before.
pub(crate) fn forget_spawned(parent: usize) {
    if parent < NUM_TASKS {
        SPAWNED[parent].store(syscall_abi::GET_ID_ERR, Ordering::Relaxed);
    }
}

/// `parent` has just spawned `child`, which is live: its identity kept.
pub(crate) fn record_spawned(parent: usize, child: usize) {
    if parent < NUM_TASKS {
        SPAWNED[parent].store(task_id_of(child).unwrap_or(syscall_abi::GET_ID_ERR), Ordering::Relaxed);
    }
}

/// `SPAWNED_ID`'s answer for `parent`.
pub(crate) fn spawned_id(parent: usize) -> u64 {
    if parent < NUM_TASKS {
        SPAWNED[parent].load(Ordering::Relaxed)
    } else {
        syscall_abi::GET_ID_ERR
    }
}

/// The next call number. Starts at 1 so that 0 never names a call.
static NEXT_CALL: AtomicU64 = AtomicU64::new(1);

/// Start a `MSG_CALL` for `task`: a fresh call number, recorded as the call
/// it is making, returned as the handle its request carries.
pub(crate) fn begin_call(task: usize) -> u64 {
    let n = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
    CURRENT_CALLS[task].store(n, Ordering::Relaxed);
    (n << syscall_abi::TASK_ID_SLOT_BITS) | task as u64
}

/// The call `task` was starting is not happening (its request was refused):
/// [`CURRENT_CALLS`] back to 0, so the number names no call.
pub(crate) fn end_call(task: usize) {
    CURRENT_CALLS[task].store(0, Ordering::Relaxed);
}

/// The slot a reply addressed to call `handle` may go to, if `server` may
/// answer it now: that task is blocked waiting for `server`'s reply, in the
/// call `handle` names. `None` for a call that is over (answered, cut short
/// by an interrupt, or its task dead), so the reply goes nowhere.
pub(crate) fn reply_target(server: usize, handle: u64) -> Option<usize> {
    let slot = (handle & ((1 << syscall_abi::TASK_ID_SLOT_BITS) - 1)) as usize;
    let n = handle >> syscall_abi::TASK_ID_SLOT_BITS;
    if slot >= NUM_TASKS || n == 0 || CURRENT_CALLS[slot].load(Ordering::Relaxed) != n {
        return None;
    }
    let waiting = matches!(
        unsafe { *STATES[slot].get() },
        TaskState::Blocked(WaitReason::Message { from: Some(f), .. }) if f == server
    );
    waiting.then_some(slot)
}

/// Every task's generation: issued by [`issue_generation`] when its slot
/// becomes live, from a boot-wide counter that never repeats. A slot number
/// names a position; a generation names an occupant. Servers that remember a
/// client (netd's remote-exec child and run owner, fsd's fids, the `/net/tcp`
/// connection table) must remember the occupant, because the position is
/// recycled the moment a task is reaped - the same reason [`SENDER_CREDS`]
/// captures a credential at send time instead of reading the slot later.
static GENERATIONS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];
/// The next generation to issue. Starts at 1 so that 0 never names a task.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Give `slot` a fresh generation. Called at the two places a slot becomes
/// live ([`spawn`], [`install_task`]) - a supervised server's restart is a new
/// occupant too, since none of the state its clients held in it survived.
fn issue_generation(slot: usize) {
    let g = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    GENERATIONS[slot].store(g, Ordering::Relaxed);
}

/// `slot`'s packed task identity (`generation << TASK_ID_SLOT_BITS | slot`),
/// or `None` if the slot is unused or out of range. A zombie still answers: it
/// is still that occupant until reaped, which is what lets a server record a
/// child that exited before the server got around to looking.
pub(crate) fn task_id_of(slot: usize) -> Option<u64> {
    if slot >= NUM_TASKS || matches!(unsafe { *STATES[slot].get() }, TaskState::Unused) {
        return None;
    }
    let g = GENERATIONS[slot].load(Ordering::Relaxed);
    Some((g << syscall_abi::TASK_ID_SLOT_BITS) | slot as u64)
}

const MSG_MAX: usize = syscall_abi::MSG_MAX_LEN as usize;
const MSG_QUEUE_DEPTH: usize = syscall_abi::MSG_QUEUE_DEPTH as usize;

/// The mailbox's senders: every task by slot, and the kernel (its
/// supervisor's ping) as one more, [`KERNEL_MAIL_SENDER`].
const MAIL_SENDERS: usize = NUM_TASKS + 1;
const KERNEL_MAIL_SENDER: usize = NUM_TASKS;
const _: () = assert!(
    MSG_QUEUE_DEPTH == MAIL_SENDERS + syscall_abi::MSG_SHARED_PLACES as usize,
    "a place for every sender, and the shared ones"
);

/// One task's mailbox: a FIFO ring with a place kept for every sender, so
/// no one sender can fill it (`mailring`, `docs/roadmap/roadmap-mailbox.md`).
/// Before it a mailbox was four places refused to anyone once full, and a
/// program flooding `fsd` took the filesystem from every other program.
type Mailbox = mailring::Ring<Message, MAIL_SENDERS, MSG_QUEUE_DEPTH>;

const fn empty_mailbox() -> Mailbox {
    mailring::Ring::new(Message { sender: 0, len: 0, cred: Cred::none(), data: [0; MSG_MAX] })
}

/// Who `sender` (a slot, or `KERNEL_SENDER`) is to the mailbox's rule.
fn mail_sender(sender: usize) -> usize {
    if sender == syscall_abi::KERNEL_SENDER as usize {
        KERNEL_MAIL_SENDER
    } else {
        sender
    }
}

static MAILBOXES: [SyncCell<Mailbox>; NUM_TASKS] =
    [const { SyncCell::new(empty_mailbox()) }; NUM_TASKS];

/// `MSG_SEND`'s core: deliver `data` to `dest`. The caller validates
/// `dest` exists; this only enforces the size and depth bounds.
///
/// **Direct delivery first, mailbox second:** if the destination is
/// already blocked in a plain `recv` (not a call: a call's wait takes only
/// the reply naming it, [`deliver_reply`]), the mailbox is skipped
/// entirely - the bytes are copied straight into its waiting buffer,
/// the packed result stashed in its saved `x0` (the same slot
/// `on_tick`'s wake-check writes), and the task marked runnable. This
/// is the eager version of the wake-check's own delivery, not a new
/// mechanism - it exists so a send -> recv handoff completes without
/// waiting for the next tick, which is what makes synchronous
/// request/response round trips (the `MSG_CALL` syscall, and the
/// filesystem server built on it) fast enough to put every disk
/// operation through.
pub(crate) fn send_message(sender: usize, dest: usize, data: &[u8], call: u64) -> u64 {
    if data.len() > MSG_MAX {
        return syscall_abi::MSG_ERR_TOO_BIG;
    }
    if let TaskState::Blocked(WaitReason::Message { buf, len, from }) =
        unsafe { *STATES[dest].get() }
    {
        // Only a plain receive takes a send directly. A task in a call
        // (`from` set) takes nothing but the reply naming that call
        // (`deliver_reply`); a send to it waits in its mailbox.
        if from.is_none() {
            let copy_len = data.len().min(len as usize);
            let dst = buf as *mut u8;
            for (i, &b) in data[..copy_len].iter().enumerate() {
                // SAFETY: the receiver validated (buf, len) at its own
                // syscall boundary; single address space, same trust
                // model as the wake-check's copy-out.
                unsafe { core::ptr::write_volatile(dst.add(i), b) };
            }
            unsafe { (*TASKS[dest].get()).gpr[0] = ((sender as u64) << 32) | copy_len as u64 };
            // No Message exists on this path, so the credential goes straight
            // into the receiver's cell - captured here, at send time, which is
            // the same instant it would have been captured into the queue.
            record_sender_cred(dest, Cred { call, ..cred_of(sender) });
            unsafe { *STATES[dest].get() = TaskState::Runnable };
            return 0;
        }
    }
    let mailbox = unsafe { &mut *MAILBOXES[dest].get() };
    // Written into its place where it lies, and only once the rule admits
    // it, so a refused send copies nothing and no message is built on the
    // stack (the review of #542). The bytes past `len` are a predecessor's
    // and are never read: a receive copies `len`.
    let placed = mailbox.push_with(mail_sender(sender), |msg| {
        msg.sender = sender as u8;
        msg.len = data.len() as u16;
        // Bind the sender's credential to the message NOW. Reading it back
        // at dequeue would read whoever occupies the slot by then - see
        // SENDER_CREDS.
        msg.cred = Cred { call, ..cred_of(sender) };
        msg.data[..data.len()].copy_from_slice(data);
    });
    if placed.is_err() {
        return syscall_abi::MSG_ERR_FULL;
    }
    // A destination parked in NET_WAIT isn't in a Message wait, so the
    // direct-delivery path above didn't fire - but it *does* want to wake on
    // a queued message. Mark it runnable now so a client call reaches it this
    // switch (sub-tick), not only on the next tick's wake-check. It drains
    // the mailbox itself on resume (NET_WAIT returns; the value is ignored).
    if let TaskState::Blocked(WaitReason::NetInput { .. }) = unsafe { *STATES[dest].get() } {
        unsafe { *STATES[dest].get() = TaskState::Runnable };
    }
    0
}

/// Pops `task`'s oldest queued message into `(buf, buf_len)` (raw
/// copy - single address space, the same trust model as every `fs_*`
/// buffer), returning the packed `(sender << 32) | copied_len` the
/// receive syscalls hand to userland - or `None` if the mailbox is
/// empty. The message's captured credential (and call handle) becomes
/// `task`'s, for `SENDER_ID`/`SENDER_TASK`/`SENDER_CALL`: every message
/// taken here is a request or a plain send. A reply is never queued (it is
/// delivered straight into the waiting call, [`deliver_reply`]), so a
/// server that calls another server mid-request (logs to `cond`, reads a
/// file through `fsd`) keeps the credential it is about to authorize
/// against.
pub(crate) fn try_recv_message(task: usize, buf: u64, buf_len: u64) -> Option<u64> {
    let mailbox = unsafe { &mut *MAILBOXES[task].get() };
    let (cred, packed) = mailbox.pop_with(|_, msg| {
        let copy_len = (msg.len as u64).min(buf_len) as usize;
        let dst = buf as *mut u8;
        for (k, &b) in msg.data[..copy_len].iter().enumerate() {
            unsafe { core::ptr::write_volatile(dst.add(k), b) };
        }
        (msg.cred, ((msg.sender as u64) << 32) | copy_len as u64)
    })?;
    record_sender_cred(task, cred);
    Some(packed)
}

/// `MSG_REPLY`'s delivery, once [`reply_target`] has found `dest` blocked in
/// the call the reply names: the bytes go straight into the call's reply
/// buffer, the packed `(server << 32) | copied_len` into its saved `x0`, and
/// the call is over ([`CURRENT_CALLS`] cleared). The only way a call is
/// completed: no `MSG_SEND`, direct or queued, ever is.
pub(crate) fn deliver_reply(server: usize, dest: usize, data: &[u8]) {
    let TaskState::Blocked(WaitReason::Message { buf, len, from: Some(_) }) = (unsafe { *STATES[dest].get() }) else {
        return;
    };
    let copy_len = data.len().min(len as usize);
    let dst = buf as *mut u8;
    for (i, &b) in data[..copy_len].iter().enumerate() {
        // SAFETY: the caller validated (buf, len) at its MSG_CALL; single
        // address space, as in send_message.
        unsafe { core::ptr::write_volatile(dst.add(i), b) };
    }
    unsafe { (*TASKS[dest].get()).gpr[0] = ((server as u64) << 32) | copy_len as u64 };
    CURRENT_CALLS[dest].store(0, Ordering::Relaxed);
    unsafe { *STATES[dest].get() = TaskState::Runnable };
}

/// A dead task's queued mail dies with it - called from both teardown
/// paths (`exit`/`kill`), so a later occupant of the same slot can
/// never receive a predecessor's messages.
pub(crate) fn clear_mailbox(task: usize) {
    unsafe { (*MAILBOXES[task].get()).clear() };
}

/// Per-task argv store: the argument-vector blob a task was spawned with
/// (`ARGS_STAGE` blob format - see syscall-abi), filled at spawn from the
/// kernel's staging buffer and read back by the child via the
/// `GET_ARGC`/`GET_ARG` syscalls. Delivered kernel-side and fetched (not
/// injected into the new task's registers/stack), the same shape as the
/// per-task stdout target - so a spawned program's start-up state is
/// unchanged. Boot-loaded tasks (the shell, the servers) get none (len 0).
const ARGV_CAP: usize = syscall_abi::ARGV_MAX as usize;

struct Argv {
    data: [u8; ARGV_CAP],
    len: usize,
}

impl Argv {
    const fn new() -> Self {
        Argv { data: [0; ARGV_CAP], len: 0 }
    }
}

static ARGVS: [SyncCell<Argv>; NUM_TASKS] =
    [const { SyncCell::new(Argv::new()) }; NUM_TASKS];

/// Store a freshly spawned task's argv blob (from the `SPAWN` handler, which
/// copies it out of the staging buffer). Truncated to `ARGV_CAP`.
pub(crate) fn set_argv(task: usize, blob: &[u8]) {
    let argv = unsafe { &mut *ARGVS[task].get() };
    let n = blob.len().min(ARGV_CAP);
    argv.data[..n].copy_from_slice(&blob[..n]);
    argv.len = n;
}

/// The fixed name of a supervised server slot (`fsd`/`cond`/`netd`), or `None`
/// for any other slot. One source of truth for both the boot naming (`init`)
/// and the re-naming a supervised restart needs (`supervisor::restart`, since a
/// crash teardown clears the argv store this reads).
pub(crate) fn server_name(slot: usize) -> Option<&'static [u8]> {
    match slot {
        s if s == syscall_abi::FSD_TASK as usize => Some(b"fsd"),
        s if s == syscall_abi::CON_TASK as usize => Some(b"cond"),
        s if s == syscall_abi::NET_TASK as usize => Some(b"netd"),
        s if s == syscall_abi::ACCT_TASK as usize => Some(b"accountd"),
        s if s == syscall_abi::SSHD_TASK as usize => Some(b"sshd"),
        _ => None,
    }
}

/// Give a boot-loaded task a name by synthesizing a single-argument argv blob
/// (`[argc=1][len][bytes]`, the `ARGS_STAGE` format) so it shows up in `ps` via
/// the `TASK_NAME` syscall - the loader calls this for the servers and init,
/// which are loaded (not `SPAWN`ed) and would otherwise have an empty argv.
pub(crate) fn set_name(task: usize, name: &[u8]) {
    let argv = unsafe { &mut *ARGVS[task].get() };
    let n = name.len().min(ARGV_CAP - 8); // 4-byte argc + 4-byte len header
    argv.data[0..4].copy_from_slice(&1u32.to_le_bytes());
    argv.data[4..8].copy_from_slice(&(n as u32).to_le_bytes());
    argv.data[8..8 + n].copy_from_slice(&name[..n]);
    argv.len = 8 + n;
}

/// The argv blob for `task` (empty if it was spawned with none) - read by
/// the `GET_ARGC`/`GET_ARG` syscall arms for the calling task.
pub(crate) fn argv_blob(task: usize) -> &'static [u8] {
    // SAFETY: single-core, non-reentrant (see `synccell`); the data lives in a
    // static for the whole boot, and the caller copies from it immediately.
    let argv = unsafe { &*ARGVS[task].get() };
    &argv.data[..argv.len]
}

/// Drop a dead task's argv so a later occupant of the slot can't read it -
/// wired into every teardown path alongside `clear_mailbox`/`clear_grant`.
pub(crate) fn clear_argv(task: usize) {
    let argv = unsafe { &mut *ARGVS[task].get() };
    argv.len = 0;
}

/// Per-task environment store: the env blob a task inherited at spawn (the
/// same `[count][len][NAME=VALUE]...` encoding as argv), latched via
/// `ENV_STAGE` and read back by the child via `GET_ENVC`/`GET_ENV`. Same
/// deliver-kernel-side, fetch-by-child shape as argv; boot-loaded tasks get
/// none (len 0). Cleared on death so a slot's next occupant can't read it.
const ENV_CAP: usize = syscall_abi::ENV_MAX as usize;

struct EnvBlob {
    data: [u8; ENV_CAP],
    len: usize,
}

impl EnvBlob {
    const fn new() -> Self {
        EnvBlob { data: [0; ENV_CAP], len: 0 }
    }
}

static ENVS: [SyncCell<EnvBlob>; NUM_TASKS] =
    [const { SyncCell::new(EnvBlob::new()) }; NUM_TASKS];

/// Store a freshly spawned task's environment blob (from the `SPAWN` handler,
/// which copies it out of the env staging buffer). Truncated to `ENV_CAP`.
pub(crate) fn set_env(task: usize, blob: &[u8]) {
    let env = unsafe { &mut *ENVS[task].get() };
    let n = blob.len().min(ENV_CAP);
    env.data[..n].copy_from_slice(&blob[..n]);
    env.len = n;
}

/// The env blob for `task` (empty if it inherited none) - read by the
/// `GET_ENVC`/`GET_ENV` syscall arms (which reuse the argv blob decoders).
pub(crate) fn env_blob(task: usize) -> &'static [u8] {
    // SAFETY: single-core, non-reentrant (see `synccell`); static for the whole
    // boot, and the caller copies from it immediately.
    let env = unsafe { &*ENVS[task].get() };
    &env.data[..env.len]
}

/// Drop a dead task's env, alongside `clear_argv`/`clear_cwd`.
pub(crate) fn clear_env(task: usize) {
    let env = unsafe { &mut *ENVS[task].get() };
    env.len = 0;
}

/// Per-task working directory: the cwd a task was spawned with (the shell's
/// cwd at spawn time), so a spawned command can resolve relative paths and
/// default to the current directory. Delivered kernel-side and fetched via
/// `GET_CWD`, the same shape as argv. Boot-loaded tasks get none (len 0).
const CWD_CAP: usize = syscall_abi::CWD_MAX as usize;

struct Cwd {
    data: [u8; CWD_CAP],
    len: usize,
}

impl Cwd {
    const fn new() -> Self {
        Cwd { data: [0; CWD_CAP], len: 0 }
    }
}

static CWDS: [SyncCell<Cwd>; NUM_TASKS] =
    [const { SyncCell::new(Cwd::new()) }; NUM_TASKS];

/// Store a freshly spawned task's working directory (from the `SPAWN`
/// handler, out of the staging buffer). Truncated to `CWD_CAP`.
pub(crate) fn set_cwd(task: usize, path: &[u8]) {
    let cwd = unsafe { &mut *CWDS[task].get() };
    let n = path.len().min(CWD_CAP);
    cwd.data[..n].copy_from_slice(&path[..n]);
    cwd.len = n;
}

/// The working directory for `task` (empty if none) - read by the `GET_CWD`
/// syscall arm for the calling task.
pub(crate) fn cwd_path(task: usize) -> &'static [u8] {
    // SAFETY: single-core, non-reentrant (see `synccell`); static-lifetime data,
    // copied from immediately by the caller.
    let cwd = unsafe { &*CWDS[task].get() };
    &cwd.data[..cwd.len]
}

/// Drop a dead task's cwd - wired into every teardown path alongside
/// `clear_argv`.
pub(crate) fn clear_cwd(task: usize) {
    let cwd = unsafe { &mut *CWDS[task].get() };
    cwd.len = 0;
}

/// Per-task namespace: the `bind` table a task was spawned with (its parent's
/// namespace at spawn time), mapping a path prefix to a mount subtree - the
/// Plan 9 per-task namespace (cluster Phase 0). Opaque bytes here, exactly like
/// the cwd: the kernel stores and delivers them, userland (`ulib`/shell)
/// interprets them. Delivered kernel-side and fetched via `GET_NS`. Boot-loaded
/// tasks get none (len 0 = the identity-to-tree-0 default).
const NS_CAP: usize = syscall_abi::NS_MAX as usize;

struct Namespace {
    data: [u8; NS_CAP],
    len: usize,
}

impl Namespace {
    const fn new() -> Self {
        Namespace { data: [0; NS_CAP], len: 0 }
    }
}

static NAMESPACES: [SyncCell<Namespace>; NUM_TASKS] =
    [const { SyncCell::new(Namespace::new()) }; NUM_TASKS];

/// Store a freshly spawned task's namespace (from the `SPAWN` handler, out of
/// the staging buffer). Truncated to `NS_CAP`.
pub(crate) fn set_namespace(task: usize, blob: &[u8]) {
    let ns = unsafe { &mut *NAMESPACES[task].get() };
    let n = blob.len().min(NS_CAP);
    ns.data[..n].copy_from_slice(&blob[..n]);
    ns.len = n;
}

/// The namespace blob for `task` (empty if none) - read by the `GET_NS` syscall
/// arm for the calling task.
pub(crate) fn namespace(task: usize) -> &'static [u8] {
    // SAFETY: single-core, non-reentrant (see `synccell`); static-lifetime data,
    // copied from immediately by the caller.
    let ns = unsafe { &*NAMESPACES[task].get() };
    &ns.data[..ns.len]
}

/// Drop a dead task's namespace - wired into every teardown path alongside
/// `clear_cwd`.
pub(crate) fn clear_namespace(task: usize) {
    let ns = unsafe { &mut *NAMESPACES[task].get() };
    ns.len = 0;
}

/// Per-task stdout target: the task index a program's output should go to,
/// set by whoever `spawn`ed it (see the `SPAWN`/`STDOUT_TARGET` syscalls).
/// `CON_TASK` (the console server) by default, and for every boot-loaded
/// task; a shell orchestrating a program-to-program pipe or an
/// `exec … > file` redirect sets a spawned program's target to itself, so
/// it can relay or capture that program's output. Reset to the console
/// default on task death so a reused slot never inherits a stale target.
static STDOUT_TARGET: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(syscall_abi::CON_TASK) }; NUM_TASKS];

/// Record `task`'s stdout target - called by `spawn` once a slot is chosen.
pub(crate) fn set_stdout_target(task: usize, target: u64) {
    STDOUT_TARGET[task].store(target, Ordering::Relaxed);
}

/// The stdout target of `task`, for the `STDOUT_TARGET` syscall.
pub(crate) fn stdout_target_of(task: usize) -> u64 {
    STDOUT_TARGET[task].load(Ordering::Relaxed)
}

/// Reset `task`'s stdout target to the console default - called on task
/// death alongside `clear_mailbox`/`clear_grant`.
fn reset_stdout_target(task: usize) {
    STDOUT_TARGET[task].store(syscall_abi::CON_TASK, Ordering::Relaxed);
}

/// Per-task **user identity**: each slot's owning `(gid << 32) | uid`, packed in
/// one atomic. Default `0` (root:root) - every boot task starts privileged; the
/// shell's `login` drops itself to a real user via `SET_ID`, and children
/// inherit it at `SPAWN` ([`inherit_id`]). The kernel is the unforgeable root of
/// trust for the task->identity binding (only it knows an IPC message's real
/// sender); names/passwords/policy are entirely userland. Mirrors
/// [`STDOUT_TARGET`]'s atomic-per-slot shape.
static IDS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];

/// Per-task **saved identity** (POSIX saved-set-uid): the identity a task may
/// *restore* to even once it is no longer root. When a task drops identity
/// ([`apply_id`] saves its old current here), this remembers where it came
/// from, so the shell can drop to a user for a login session and restore to
/// root on logout to re-prompt - without the shell ever leaving slot 0. The
/// escalation guard is [`inherit_id`]: a child's saved is set to its *own*
/// (inherited) current, **not** the parent's saved, so a user's spawned
/// programs can never restore to root. Default `0`.
static SAVED_IDS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];

/// Per-task **supplementary groups**: the gids a task belongs to *in addition*
/// to the primary gid packed into [`IDS`]. Written only by the root-gated group
/// half of `SET_ID`, inherited at spawn ([`inherit_id`]), cleared on death.
static GROUPS: [[AtomicU32; syscall_abi::MAX_SUPP_GROUPS]; NUM_TASKS] =
    [const { [const { AtomicU32::new(0) }; syscall_abi::MAX_SUPP_GROUPS] }; NUM_TASKS];

/// How many entries of each task's [`GROUPS`] row are live.
static GROUP_COUNTS: [AtomicU32; NUM_TASKS] = [const { AtomicU32::new(0) }; NUM_TASKS];

/// Replace `task`'s supplementary group list. The root-only permission decision
/// belongs to the caller (the `SET_ID` syscall arm).
pub(crate) fn set_groups(task: usize, gids: &[u32]) {
    let n = gids.len().min(syscall_abi::MAX_SUPP_GROUPS);
    for (i, g) in gids[..n].iter().enumerate() {
        GROUPS[task][i].store(*g, Ordering::Relaxed);
    }
    GROUP_COUNTS[task].store(n as u32, Ordering::Relaxed);
}

/// Copy `task`'s supplementary gids into `out`, returning the task's true count
/// (which may exceed what fitted).
pub(crate) fn groups_of(task: usize, out: &mut [u32]) -> usize {
    let n = GROUP_COUNTS[task].load(Ordering::Relaxed) as usize;
    let copy = n.min(out.len());
    for (i, slot) in out.iter_mut().enumerate().take(copy) {
        *slot = GROUPS[task][i].load(Ordering::Relaxed);
    }
    n
}

/// The credential of the sender of the **last message `task` received**, bound
/// at the instant that message was sent.
///
/// `GET_ID(sender)` answers "who occupies slot N *now*", which is not the
/// question a server authorizing a request is asking. A non-root task can
/// `MSG_SEND` (which does not block), `EXIT` immediately, and have its slot
/// reaped and re-spawned before the server drains its mailbox - at which point
/// `GET_ID` reports the *new* occupant. If that occupant is root, the request
/// is authorized as root. The dead-slot half of this window was already closed
/// (`live_index` makes `GET_ID` refuse a slot with no live task); the *recycled*
/// slot is indistinguishable from the original, because a message carries a
/// bare `u8` slot number and nothing else.
///
/// So the kernel captures the credential at `send_message` instead - into the
/// queued [`Message`] when it queues, or straight into this cell on the
/// direct-delivery fast path where no `Message` ever exists - and hands it to
/// the receiver through `SENDER_ID`/`SENDER_GROUPS`.
///
/// Only a receive ([`try_recv_message`], and `send_message`'s direct delivery
/// to a plain receiver) updates this. The reply to a `MSG_CALL` this task made
/// itself is delivered into the call ([`deliver_reply`]) and never recorded -
/// so a server may call another server mid-request (log to `cond`, read a
/// file through `fsd`) without the reply quietly replacing the credential, or
/// the call handle, it is about to use. That, plus the fact that
/// neither delivery point can fire for a task that is awake and running, is
/// what makes the value safe to read at any point while handling a request
/// rather than only immediately after the receive.
static SENDER_CREDS: [SyncCell<Cred>; NUM_TASKS] =
    [const { SyncCell::new(Cred::none()) }; NUM_TASKS];

/// Record `cred` as the credential behind `dest`'s newly delivered message.
fn record_sender_cred(dest: usize, cred: Cred) {
    unsafe { *SENDER_CREDS[dest].get() = cred };
}

/// `task`'s captured sender identity, or `None` if it has received nothing.
pub(crate) fn sender_id_of(task: usize) -> Option<u64> {
    let cred = unsafe { *SENDER_CREDS[task].get() };
    cred.present.then_some(cred.id)
}

/// `task`'s captured sender task identity, or `None` if it has received nothing
/// (or the sender was the kernel, which has no identity to give).
pub(crate) fn sender_task_of(task: usize) -> Option<u64> {
    let cred = unsafe { *SENDER_CREDS[task].get() };
    (cred.present && cred.task != 0).then_some(cred.task)
}

/// The call `task`'s last received message opened (see [`Cred::call`]), or
/// `None` if it was not a call.
pub(crate) fn sender_call_of(task: usize) -> Option<u64> {
    let cred = unsafe { *SENDER_CREDS[task].get() };
    (cred.call != 0).then_some(cred.call)
}

/// Copy `task`'s captured sender groups into `out`, returning the true count -
/// or `None` if it has received nothing.
pub(crate) fn sender_groups_of(task: usize, out: &mut [u32]) -> Option<usize> {
    let cred = unsafe { *SENDER_CREDS[task].get() };
    if !cred.present {
        return None;
    }
    let n = cred.n_groups as usize;
    let copy = n.min(out.len());
    for (i, slot) in out.iter_mut().enumerate().take(copy) {
        *slot = cred.groups[i];
    }
    Some(n)
}

/// Forget a dead task's captured sender credential, so a later occupant of the
/// slot can never read its predecessor's - wired into every teardown path
/// alongside `clear_mailbox`.
pub(crate) fn clear_sender_cred(task: usize) {
    unsafe { *SENDER_CREDS[task].get() = Cred::none() };
}

/// `task`'s owning uid (the low half of its packed identity).
pub(crate) fn uid_of(task: usize) -> u32 {
    IDS[task].load(Ordering::Relaxed) as u32
}

/// The packed `(gid << 32) | uid` of `task` - the `GET_ID` syscall's value.
pub(crate) fn id_of(task: usize) -> u64 {
    IDS[task].load(Ordering::Relaxed)
}

/// `task`'s packed *saved* identity - the value a non-root task is allowed to
/// `SET_ID` back to (see [`apply_id`] and the `SET_ID` syscall arm).
pub(crate) fn saved_id_of(task: usize) -> u64 {
    SAVED_IDS[task].load(Ordering::Relaxed)
}

/// Change `task`'s identity to `new` (packed `(gid << 32) | uid`), stashing the
/// *old* current as the new saved identity. The permission decision (root may
/// drop to anyone; a non-root task may only restore to its saved identity)
/// lives in the `SET_ID` syscall arm; this performs the transition it approved.
pub(crate) fn apply_id(task: usize, new: u64) {
    SAVED_IDS[task].store(IDS[task].load(Ordering::Relaxed), Ordering::Relaxed);
    IDS[task].store(new, Ordering::Relaxed);
}

/// A child inherits its parent's *current* identity at `SPAWN` - a task always
/// runs as the user that started it. Its **saved** identity is set to that same
/// inherited value (NOT the parent's saved), so a child can never restore to a
/// privilege the parent held but had dropped - the escalation guard that makes
/// the shell's drop-to-user safe. Unlike argv/cwd/env, identity isn't *staged*
/// per-spawn; it's carried, so this copies rather than reads a staging buffer.
pub(crate) fn inherit_id(child: usize, parent: usize) {
    let cur = IDS[parent].load(Ordering::Relaxed);
    IDS[child].store(cur, Ordering::Relaxed);
    SAVED_IDS[child].store(cur, Ordering::Relaxed);
    // Supplementary groups travel with the identity: a command run by a user in
    // `staff` must reach the group's files exactly as the user can.
    let n = GROUP_COUNTS[parent].load(Ordering::Relaxed);
    let live = (n as usize).min(syscall_abi::MAX_SUPP_GROUPS);
    for (dst, src) in GROUPS[child].iter().zip(GROUPS[parent].iter()).take(live) {
        dst.store(src.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    GROUP_COUNTS[child].store(n, Ordering::Relaxed);
}

/// Reset `task`'s identity (current *and* saved) to root on death, alongside the
/// other per-slot clears. A fresh spawn overwrites it via [`inherit_id`], but an
/// `Unused` slot must not read back as some dead task's non-root user.
fn reset_id(task: usize) {
    IDS[task].store(0, Ordering::Relaxed);
    SAVED_IDS[task].store(0, Ordering::Relaxed);
    // An Unused slot must not read back as some dead task's memberships any more
    // than as its uid.
    GROUP_COUNTS[task].store(0, Ordering::Relaxed);
}

/// Runtime capability delegation (the `DELEGATE` syscall). The static
/// send-mask in [`caps_for_slot`] is fixed per slot; delegation lets a task
/// hand a send-capability it holds to a task it spawned, at runtime - the
/// mechanism a shell uses to authorize a pipeline's producer to stream
/// directly to its consumer (relay-free `programA | programB`), taking the
/// shell out of the byte hot path.
///
/// A **set** of delegated send-targets per task, as a bitmask over slot
/// indices in exactly the shape [`caps_for_slot`] already uses (`1 << slot`),
/// so [`may_send`]'s static and delegated arms test the same way. Empty
/// ([`NO_DELEGATION`]) = nothing delegated. A delegated capability cannot be
/// laundered to a stranger: [`may_delegate`] lets a task pass a right it holds
/// only to its OWN DIRECT CHILDREN (tasks its `SPAWN` created, per
/// [`PARENTS`]). Slot 0 wires its pipelines the same way, since every task
/// it wires is one it spawned.
///
/// **This was ONE slot until 2026-09-06, and that was a bug with a
/// user-visible symptom**, not just a scope cut. It matched the single-slot
/// `GRANTS`/`STDOUT_TARGET` precedent on the reasoning that a task
/// "orchestrates one delegated stream at a time" - true of the pipe alone, and
/// false as soon as a pipeline stage needed a *second, unrelated* capability.
/// A remote mount is exactly that case: `cat /mnt/a/F | wc` needs `cat` to hold
/// both the pipe delegation (to `wc`) and `TO_NET` (to reach `netd`, which no
/// spawnable slot holds statically). With one slot the shell could grant only
/// one of them, so a piped read of a remote file could not be made to work at
/// all from the shell's side - `netd` was never reached, and `cat` printed
/// "cat: failed" having sent zero packets. Traced 2026-09-06; see the 09-06
/// entry under docs/ROADMAP.md frontier item **2** (item 3 is the *earlier*
/// remote-read arc this was long mistaken for).
///
/// A mask is not a widening of the model: every bit still has to be granted by
/// a delegator that holds that same capability and may reach the grantee, one
/// `DELEGATE` call at a time. What it removes is the accidental rule that a
/// second grant silently *revoked* the first.
const NO_DELEGATION: u64 = 0;
static DELEGATED_SEND: [AtomicU64; NUM_TASKS] =
    [const { AtomicU64::new(NO_DELEGATION) }; NUM_TASKS];

/// Every task's parent: the packed task identity ([`task_id_of`]) of the task
/// whose `SPAWN` created it, or 0 for a boot task, a supervised restart, or a
/// slot whose occupant has gone. An IDENTITY and not a slot, so a task whose
/// parent exited and whose slot was reused does not acquire a stranger as its
/// parent - the same reason `SENDER_TASK` exists.
///
/// Two consumers. [`end_children_of_last_occupant`] ends a torn-down
/// server's children by it (since 2026-11-12). [`may_delegate`]: authority
/// over a task's own direct children is what lets a nested shell wire its children's pipelines
/// and hand them the network right it was handed, without any task ever being
/// able to give a right to a stranger. It is also the primitive the owner-less
/// `WAIT` and `KILL` and the pipeline teardown are waiting on
/// (docs/ROADMAP.md), which is why it is cleared when the slot is REUSED
/// ([`spawn`] overwrites it, [`install_task`] clears it), not at exit: a
/// reaper by definition arrives after the exit, and must still be able to
/// ask whose child a zombie is. [`task_id_of`] answers for zombies for the
/// same reason.
static PARENTS: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];

/// Record `spawner` as `child`'s parent, by identity, at the moment of spawn.
fn set_parent(child: usize, spawner: usize) {
    PARENTS[child].store(task_id_of(spawner).unwrap_or(0), Ordering::Relaxed);
}

/// Forget a slot's parent. Called where a slot is REUSED ([`install_task`];
/// [`spawn`] overwrites instead), never at exit - see [`PARENTS`].
fn clear_parent(slot: usize) {
    PARENTS[slot].store(0, Ordering::Relaxed);
}

/// Forget who handed a slot's last occupant the keyboard. Every death
/// already takes the entry ([`revert_input_owner_if`]); this is the same
/// line at the two places a slot is REUSED, so a new occupant's entry is
/// empty by construction and not by the argument that every death passed
/// through `end_task`.
fn clear_previous_owner(slot: usize) {
    PREVIOUS_OWNERS[slot].store(0, Ordering::Relaxed);
}

/// Whether `child` was spawned by the CURRENT occupant of `parent`. False for
/// any slot with no live occupant on either side, and false once the parent's
/// slot has been reused, since the recorded identity no longer matches.
pub(crate) fn is_child_of(child: usize, parent: usize) -> bool {
    // The 0 that PARENTS holds for "no parent" matches nothing: see
    // occupant_is for why.
    child < NUM_TASKS && occupant_is(parent, PARENTS[child].load(Ordering::Relaxed))
}

/// End every task the LAST occupant of `slot` spawned: for a supervised
/// server that has just been torn down, called by `supervisor::restart`
/// before the fresh one goes in. Returns how many it ended.
///
/// A server's children are its own business: `netd` spawns a `cpu` run's
/// command, holds the connection it answers to in a table, and kills the
/// command when that connection goes (`TcpConn`'s `Drop`). A crash or a
/// wedge takes the table without any `Drop`, and until 2026-11-12 the
/// commands ran on with nothing to answer to and nothing to collect them,
/// each holding a task slot (the review of #437). The fresh server cannot
/// find them: it has no record, and its predecessor's identity is not one
/// it can name. The kernel can, since every task's parent is kept by
/// identity ([`PARENTS`]) and a slot's generation stands until the slot is
/// filled again ([`issue_generation`]), so the identity of the occupant just
/// torn down is still spellable here though [`task_id_of`] no longer
/// answers for it.
///
/// Direct children only, as the parent link is: a task a child spawned is
/// its child's, and the kernel ends no tree. A child that has exited and
/// not been collected is collected, since the server that would have is
/// gone. One running on another core is ended by that core
/// ([`kill_task`]). One that is THIS core's current task cannot be torn
/// down from under the `eret` that returns into it, so it is marked as a
/// task another core asked to end, which [`end_if_doomed`] honours at this
/// core's next entry, a tick away at most. Its line there still says "as
/// another core asked", which `test-smp` reads to the letter; the line
/// printed here, first, says what did ask.
///
/// The caller holds the kernel lock and rebuilds the tables after, as it
/// already does for the server's own region.
pub(crate) fn end_children_of_last_occupant(slot: usize) -> usize {
    if slot >= NUM_TASKS {
        return 0;
    }
    let parent = (GENERATIONS[slot].load(Ordering::Relaxed) << syscall_abi::TASK_ID_SLOT_BITS) | slot as u64;
    let mut ended = 0;
    for child in TaskIndex::all().filter(|c| c.is_spawnable()) {
        let c = child.index();
        if PARENTS[c].load(Ordering::Relaxed) != parent {
            continue;
        }
        let Some(id) = task_id_of(c) else {
            continue; // the slot is empty: a child long gone
        };
        if try_reap(c).is_some() {
            crate::console::println!("Ouroboros kernel: task {c} had exited, collected: server slot {slot}, which spawned it, is gone");
        } else if child == current_index() {
            DOOMED[c].store(id, Ordering::Relaxed);
            crate::console::println!("Ouroboros kernel: task {c} ends at this core's next entry: server slot {slot}, which spawned it, is gone");
        } else {
            match kill_task(child) {
                Ended::Now => crate::console::println!("Ouroboros kernel: task {c} ended: server slot {slot}, which spawned it, is gone"),
                Ended::OnCore(core) => crate::console::println!(
                    "Ouroboros kernel: task {c} ended (running on core {core}, which ends it): server slot {slot}, which spawned it, is gone"
                ),
            }
        }
        ended += 1;
    }
    ended
}

/// Whether `id` (a packed identity, see [`task_id_of`]) still names the
/// occupant of `slot`: the one spelling of that question, for every
/// place that remembered an occupant and now needs to know whether it is
/// still there (the parent link, the Ctrl+C mark). `0` names no task:
/// generations start at 1, so [`task_id_of`] never answers `Some(0)` and a
/// "none" sentinel compares false here by construction. This is the one
/// place that argument is made; callers that store `0` for "none" rely on
/// it and say so by pointing here.
pub(crate) fn occupant_is(slot: usize, id: u64) -> bool {
    task_id_of(slot) == Some(id)
}

/// Whether `src` holds a send right to `dest`, statically or by delegation -
/// what [`may_send`] checks.
fn holds_send_right(src: usize, dest: usize) -> bool {
    dest < NUM_TASKS
        && (caps_for_slot(src) & (1 << dest) != 0
            || DELEGATED_SEND[src].load(Ordering::Relaxed) & (1 << dest) != 0)
}

/// Whether `delegator` may grant `grantee` the right to send to `target`:
/// `grantee` must be `delegator`'s OWN DIRECT CHILD (a task its `SPAWN`
/// created, see [`PARENTS`]; not a grandchild), and `target` a task
/// `delegator` holds a send right to itself, statically or by delegation.
/// That is the whole rule, and every other description of it points here.
/// A task's own children are always among what it may reach, because
/// [`spawn`] grants a spawner and its child each other, so "another of my
/// children" needs no arm of its own. Rights flow one step down and nowhere
/// else; no task can ever name a stranger as grantee.
///
/// There is deliberately no separate "statically held" rule for slot 0: every
/// task the boot shell wires is one it spawned, so its grants pass here like
/// anyone's, and the rule is true rather than true by coincidence. The syscall
/// arm still refuses a protected grantee first, and that refusal is
/// load-bearing for the ERROR ORDER the ABI promises (a dead protected
/// grantee answers DENIED, not NO_SUCH_TASK), not for policy.
///
/// **What this permits, stated so nobody has to discover it:** `SPAWN` is
/// ungated, so any task, a pipeline stage included, may spawn a child and
/// hand it a right it holds - its consumer link, its `TO_NET`. That is not
/// laundering. The parent already holds the right and could relay every byte
/// itself, so the child gains nothing the parent could not have done on its
/// behalf; what the rule forbids is reaching a task you could not reach.
/// Gating `SPAWN` is a separate decision (docs/ROADMAP.md).
///
/// This is what lets a spawned `SH.BIN` run a pipeline or reach the network
/// at all - until 2026-09-06 every `DELEGATE` it issued was refused, because
/// the rule then was "statically hold the target", which only slot 0 can. It
/// is the one-step form of ROADMAP.md's "General / transitive capability
/// delegation" item, built now because the nested shell is the consumer that
/// item was waiting for. A right already in hand outlives the parent that
/// gave it, like every other grant; only the authority to grant anything NEW
/// dies with the parent.
pub(crate) fn may_delegate(delegator: usize, grantee: usize, target: usize) -> bool {
    is_child_of(grantee, delegator) && may_grant(delegator, target)
}

/// The target half of [`may_delegate`]: whether `delegator` may hand any
/// child of its own a send right to `target`, which is whether it holds one
/// itself. `SPAWN` asks this alone before it creates the child its stdout
/// grant is for (the child half is true by construction), so the two
/// grants are one rule (the review of #279).
pub(crate) fn may_grant(delegator: usize, target: usize) -> bool {
    holds_send_right(delegator, target)
}

/// `DELEGATE`'s core: grant `grantee` the runtime capability to send to
/// `target`. The syscall arm has already checked [`may_delegate`] and that
/// `grantee`/`target` are valid live slots - this only records it.
///
/// ADDS to the set rather than replacing it, which is the whole point of
/// [`DELEGATED_SEND`] being a mask: a pipeline stage is granted its downstream
/// consumer *and* `TO_NET`, and neither grant may quietly undo the other.
pub(crate) fn set_delegate(grantee: usize, target: usize) {
    DELEGATED_SEND[grantee].fetch_or(1 << target, Ordering::Relaxed);
}

/// Drop everything `task` has been *granted*. Called from every teardown
/// path alongside [`clear_grant`]/[`reset_stdout_target`], and again where a
/// slot becomes live ([`spawn`], [`install_task`]) so a fresh occupant starts
/// with an empty set no matter what the previous one accumulated: the belt
/// that does not depend on a future teardown path remembering. A missed clear
/// used to leak one capability (the single index); with a set it leaks the
/// whole accumulated mask. docs/postmortems/unspellable-postmortem.md: make the wrong
/// thing unspellable rather than un-grepped.
///
/// Grants *aimed at* `task` are deliberately NOT touched here. Teardown used
/// to strip them, so a reused slot could not inherit a grant meant for its
/// previous occupant. That was right for a spawnable slot and wrong for a
/// protected one: `SPAWN` can never fill a slot below [`FIRST_SPAWNABLE`], and
/// the only thing that ever comes back there is the same supervised server,
/// reinstalled by `supervisor::restart`, which is exactly what the grant
/// named. Stripping made every program alive across a `netd` restart netless
/// for the rest of its life, because the shell's `TO_NET` grant is made once,
/// at spawn. So the strip moved to where reuse actually happens:
/// [`clear_delegations_at`], in [`spawn`]. A grant aimed at a dead slot is
/// inert in between: `MSG_SEND`/`MSG_CALL` test `live_index` before
/// `may_send`, and `DELEGATE` refuses a dead target. Measured 2026-09-06 with
/// a ping loop across a forced restart: six failures out of six after the
/// restart line before, the one in-flight failure and replies resuming after.
fn clear_delegations_of(task: usize) {
    DELEGATED_SEND[task].store(NO_DELEGATION, Ordering::Relaxed);
}

/// Strip every grant *aimed at* `slot`. A delegation stops meaning what it
/// meant when the slot is taken by a stranger, and [`spawn`] is the only path
/// that does that; [`install_task`] does not call this on purpose, since its
/// callers (the boot loader, `supervisor::restart`) put back the occupant the
/// grant was made for. Only this bit is cleared, not the whole set: when this
/// was one slot, "the delegation pointing at `slot`" and "that task's only
/// delegation" were the same thing, and with a mask storing `NO_DELEGATION`
/// here would revoke a live sibling grant (a pipeline's surviving stages
/// losing `TO_NET` the moment any one stage exits).
fn clear_delegations_at(slot: usize) {
    for set in DELEGATED_SEND.iter() {
        set.fetch_and(!(1 << slot), Ordering::Relaxed);
    }
}

/// One task's single outstanding grant - the enforced bulk-transfer
/// capability behind the `GRANT`/`SAFECOPY` syscalls. `grantee` (a slot
/// index, the same identity IPC uses everywhere) may bulk-copy the
/// `len`-byte buffer at `ptr` - which lives in *this granter's* own EL0
/// region - in the directions `dir` permits (a mask of
/// `GRANT_READ`/`GRANT_WRITE`). `active` distinguishes "no grant" from a
/// real one. Deliberately a single slot per task, not a table: a task
/// makes one blocking call at a time, so it can have at most one grant
/// in flight; a new grant overwrites the old.
#[derive(Clone, Copy)]
struct Grant {
    grantee: usize,
    ptr: u64,
    len: u64,
    dir: u64,
    active: bool,
}

static GRANTS: [SyncCell<Grant>; NUM_TASKS] = [const {
    SyncCell::new(Grant { grantee: 0, ptr: 0, len: 0, dir: 0, active: false })
}; NUM_TASKS];

/// `GRANT`'s core: record `granter`'s outstanding grant. The caller
/// (the syscall arm) has already validated that `grantee` exists, `dir`
/// is a valid non-zero direction mask, `len` is within `SAFECOPY_MAX`,
/// and `[ptr, ptr+len)` lies inside `granter`'s own region - this only
/// stores it.
pub(crate) fn set_grant(granter: usize, grantee: usize, ptr: u64, len: u64, dir: u64) {
    let g = unsafe { &mut *GRANTS[granter].get() };
    *g = Grant { grantee, ptr, len, dir, active: true };
}

/// A dead task's grant dies with it - called from every teardown path
/// alongside [`clear_mailbox`], so a later occupant of the same slot
/// can't inherit a predecessor's grant.
pub(crate) fn clear_grant(task: usize) {
    let g = unsafe { &mut *GRANTS[task].get() };
    g.active = false;
}

/// `SAFECOPY`'s core: `server` copies `len` bytes between the granted
/// buffer of the task making call `call` (a handle, as `MSG_REPLY` takes) (at `client_off` within it) and the already-validated
/// server-local address `local` (the syscall arm checked `local`/`len`
/// against `server`'s own region before calling). `dir` is a *single*
/// direction bit (`GRANT_READ` = read client -> local, `GRANT_WRITE` =
/// write local -> client). Returns `Some(len)` on success, `None` if
/// the copy is unauthorized - the enforcement is here:
///
/// 1. `client`'s grant is active, names `server` as grantee, and its
///    `dir` mask permits this direction;
/// 2. `client` is *currently* blocked in the `MSG_CALL` to `server` that
///    `call` names ([`reply_target`]): a stale grant is inert once the call
///    returns, and since 2026-10-09 a copy for a call the client left (an
///    interrupt) cannot reach the grant it set for its next call;
/// 3. `[client_off, client_off+len)` stays within the granted buffer;
/// 4. the resulting client range stays within `client`'s live region
///    (defence in depth - the grant was region-checked when set, and a
///    blocked task's region doesn't move, but the kernel is about to
///    dereference the address, so it re-checks).
pub(crate) fn safecopy(
    server: usize,
    call: u64,
    client_off: u64,
    local: u64,
    len: u64,
    dir: u64,
) -> Option<u64> {
    let client = reply_target(server, call)?;
    // Exactly one direction bit, and the grant must permit it.
    if dir != syscall_abi::GRANT_READ && dir != syscall_abi::GRANT_WRITE {
        return None;
    }
    let grant = unsafe { *GRANTS[client].get() };
    if !grant.active || grant.grantee != server || grant.dir & dir == 0 {
        return None;
    }
    // Bounds within the granted buffer.
    let end = client_off.checked_add(len)?;
    if end > grant.len {
        return None;
    }
    let client_addr = grant.ptr.checked_add(client_off)?;
    // Re-validate against the client's live region.
    let (base, size) = task_region(client);
    if size == 0 || client_addr < base || client_addr.checked_add(len)? > base + size {
        return None;
    }
    // Both addresses are in identity-mapped, EL1-RW RAM in every view
    // (only the EL0-access overlay is per-task - see mmu.rs), so this
    // copy works regardless of which task's TTBR0 is currently active.
    unsafe {
        if dir == syscall_abi::GRANT_READ {
            core::ptr::copy_nonoverlapping(client_addr as *const u8, local as *mut u8, len as usize);
        } else {
            core::ptr::copy_nonoverlapping(local as *const u8, client_addr as *mut u8, len as usize);
        }
    }
    Some(len)
}

/// What a blocked task is waiting for. One variant today - a byte from
/// the keyboard/console (`syscall_abi::READ_CHAR`, `syscall.rs`) - but
/// deliberately a real enum, not a bool, since the mechanism below
/// (`on_tick`'s wake-check, `block_current_and_switch`) doesn't care how
/// many reasons exist, only that each one can be evaluated to
/// `Option<u64>` (the value to hand back to the task once it's ready).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum WaitReason {
    /// Waiting for a key (`READ_CHAR`), which the wake consumes.
    Keyboard,
    /// Waiting until a key is queued for the task, without taking it
    /// (`KEY_WAIT_UNTIL`, for C's `poll`): the next read takes it from the
    /// kernel's queue as any read does, so a program that exits without
    /// reading leaves the key for the next owner (the review of #240: an
    /// earlier form took the key into the program, where it died with it).
    /// `until_us` is a deadline on `MONOTONIC_US`'s clock, ended at the first
    /// look at or after it, so to a tick's precision; `u64::MAX` waits for
    /// good.
    KeyWait { until_us: u64 },
    /// Waiting for a time and nothing else (`SLEEP_UNTIL`, for C's `poll`
    /// with nothing it can wait on): ends at the first look at or after
    /// `until_us` (`MONOTONIC_US`'s clock; `u64::MAX` for good, ended only by
    /// a kill), blocked rather than spinning.
    Sleep { until_us: u64 },
    /// Waiting for the task at this slot index to die (`WAIT` syscall).
    /// Satisfied by the target reaching `Zombie` (the poll *reaps* it -
    /// collecting the status is what frees the slot) or `Unused` (it
    /// was killed out from under the waiter - `TASK_KILLED_STATUS`).
    TaskExit(usize),
    /// Waiting for a message (`MSG_RECV`, and `MSG_CALL`'s reply half):
    /// the receiver's buffer, into which delivery copies the oldest
    /// matching queued message. `from` is the sender filter - `None`
    /// for a plain receive-from-any (`MSG_RECV`), `Some(task)` for a
    /// call waiting on that specific task's reply (`MSG_CALL`), so an
    /// unrelated task's message can never be mistaken for the reply.
    Message { buf: u64, len: u64, from: Option<usize> },
    /// Waiting for network input *or* a message (`NET_WAIT`): satisfied
    /// when the NIC has a frame waiting or the task's mailbox is non-empty.
    /// Unlike `Message` it consumes neither - the waiter drains both
    /// sources itself after waking (`NET_RECV` / `MSG_TRY_RECV`). This is
    /// the async-receive primitive the network server uses to multiplex
    /// incoming frames and client IPC without busy-polling either.
    /// `deadline` (a tick count from `exceptions::ticks()`; 0 = none) also
    /// wakes it once that tick is reached even with no input - the timer the
    /// network server's TCP retransmit timeout (RTO) needs to fire when a
    /// peer goes silent and no frames arrive.
    NetInput { deadline: u64 },
    /// `TERM_WRITE` found its terminal's output full: woken with `0`, to be
    /// called again, once there is room.
    TermWrite,
    /// `PUTC` found its terminal's output full: woken once `byte` has gone
    /// in, so the byte is never lost.
    TermPutc { byte: u8 },
}

impl WaitReason {
    /// `Some(value)` if this reason is satisfied right now, consuming
    /// whatever made it so (e.g. the keyboard byte itself) - `None` means
    /// keep waiting. Keyboard delegates to `syscall.rs` since that's
    /// already where the console/xhci polling logic lives; `TaskExit`'s
    /// logic is native to this module. `waiter` is which task this poll
    /// is being evaluated for - `TaskExit` needs it for the Ctrl+C
    /// interrupt check (see below).
    fn poll(self, waiter: usize) -> Option<u64> {
        match self {
            WaitReason::Keyboard => crate::syscall::poll_keyboard_byte(waiter).map(u64::from),
            WaitReason::KeyWait { until_us } => crate::syscall::key_wait_answer(waiter, until_us),
            WaitReason::Sleep { until_us } => (crate::timer::monotonic_us() >= until_us).then_some(0),
            WaitReason::TaskExit(target) => {
                // A wait must stay interruptible or one `wait` on a
                // never-exiting task bricks the whole session (the
                // Ctrl+C hatch lives in the keyboard poll, which
                // nothing would otherwise be running while the sole
                // typist is blocked here). Scoped to exactly the
                // dangerous case, the waiter that owns the keyboard, by the
                // poll itself (it answers None for anyone else): drain one
                // byte if available. Ctrl+C reaches this
                // branch only when the waiter is task 0 (the one owner
                // interrupt_key_check leaves alone - any other owner it
                // terminates or detaches in the poll, KeyVerdict::Consumed, so
                // the byte never reaches here for them). For task 0 it
                // interrupts the wait (the
                // target keeps running); any other typed byte is
                // deliberately discarded, same spirit as typing at a
                // busy foreground job in `sh`. Since 2026-10-07 nothing is
                // discarded: `keyboard_interrupts_wait` reads ahead into the
                // keyboard queue, so a byte typed while the child ran (or
                // after it ended) reaches whoever reads next, here the shell.
                //
                // An ended target first: a Ctrl+C or Ctrl+\ typed just after
                // it died (a second press at a hung program, say) must not
                // turn a finished wait into an interrupted one, which would
                // leave the zombie unreaped (the fourth high review of #235).
                match unsafe { *STATES[target].get() } {
                    TaskState::Zombie(status) => {
                        // Collecting the status is the reap - the slot
                        // becomes spawnable again here and only here.
                        unsafe { *STATES[target].get() = TaskState::Unused };
                        return Some(status);
                    }
                    TaskState::Unused => return Some(syscall_abi::TASK_KILLED_STATUS),
                    _ => {}
                }
                if crate::syscall::keyboard_interrupts_wait(waiter) {
                    return Some(syscall_abi::WAIT_INTERRUPTED);
                }
                None
            }
            WaitReason::Message { buf, len, from } => {
                // Same Ctrl+C escape hatch as TaskExit's, with the same
                // reach (task 0 only; any other owner is marked instead) - a `recv`
                // (or a call to a wedged server) with no reply coming
                // must not brick the session. Reads ahead rather than
                // discarding: an editor blocked in `con_write`'s call to the
                // console server keeps the keys typed meanwhile. A plain
                // receive takes a queued message first. A call's wait takes
                // nothing here: its reply is delivered straight into it by
                // `deliver_reply`, never queued, and a queued message from
                // the server is a send, not the answer. A call cut short is
                // over (CURRENT_CALLS cleared): its server's late answer
                // names a call nobody is making.
                if from.is_none() {
                    if let Some(got) = try_recv_message(waiter, buf, len) {
                        return Some(got);
                    }
                }
                if crate::syscall::keyboard_interrupts_wait(waiter) {
                    CURRENT_CALLS[waiter].store(0, Ordering::Relaxed);
                    return Some(syscall_abi::RECV_INTERRUPTED);
                }
                None
            }
            WaitReason::NetInput { deadline } => {
                // Woken by a frame, a message, or the deadline (a bare timer
                // wake with no input - what the RTO needs); consume nothing
                // (the waiter drains sources itself). The value isn't
                // meaningful to NET_WAIT's caller.
                let timed_out = deadline != 0 && crate::exceptions::ticks() >= deadline;
                if crate::syscall::net_has_frame() || has_queued_message(waiter) || timed_out {
                    Some(0)
                } else {
                    None
                }
            }
            WaitReason::TermWrite => crate::terminal::out_has_room(terminal_of(waiter)).then_some(0),
            WaitReason::TermPutc { byte } => (crate::terminal::out_push(terminal_of(waiter), &[byte]) == 1).then_some(0),
        }
    }
}

/// What `reason`'s wait would answer now for the calling task, asked
/// before blocking on it, so a syscall whose condition already holds
/// returns at once instead of waiting for the tick's wake check. For a
/// reason whose poll consumes nothing (`NetInput`'s), asking costs
/// nothing.
pub(crate) fn ready_now(reason: WaitReason) -> Option<u64> {
    reason.poll(current_index().index())
}

/// Whether `task`'s mailbox holds at least one queued message - the
/// message half of `WaitReason::NetInput`'s wake condition.
fn has_queued_message(task: usize) -> bool {
    unsafe { !(*MAILBOXES[task].get()).is_empty() }
}

#[derive(Clone, Copy, PartialEq)]
enum TaskState {
    /// No real task in this slot - `spawn`'s only candidate for a new
    /// one. Slots 0/1 (the loaded program, the idle task) never reach
    /// this state; they're always Runnable or Blocked once `init` runs.
    Unused,
    Runnable,
    Blocked(WaitReason),
    /// Exited, status not yet collected - the slot is held (not
    /// spawnable) until a `WAIT` reaps it. Holds *only* the status:
    /// the task's memory was already freed and unmapped at death
    /// (see `exit_current_and_switch`'s caller), so an un-waited
    /// zombie costs a slot, not RAM.
    Zombie(u64),
}

// Not uniform (slots 0/1 boot Runnable - the loaded program and idle - the
// rest Unused until a server is installed or `spawn` fills them), so this one
// stays an explicit literal rather than a `[const { … }; NUM_TASKS]` repeat:
// two Runnable, then NUM_TASKS-2 Unused.
static STATES: [SyncCell<TaskState>; NUM_TASKS] = [
    SyncCell::new(TaskState::Runnable),
    SyncCell::new(TaskState::Runnable),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
    SyncCell::new(TaskState::Unused),
];

/// Scans forward from `from` (exclusive), wrapping, for the next
/// `Runnable` task this core may run, real work first: the idle slot is the
/// fallback, not a turn in the round, on every core (a secondary since step
/// 4(d); the boot core's tick since the review of #280, and every other
/// boot-core switch, a block, an exit, a kill, a yield, since its second
/// review, where idle at slot 1 took the turn of every block from slot 0).
/// The scan's last candidate is `from` itself, so a still-runnable
/// `from` is returned when no other real work is. `None` means
/// nothing at all is runnable, which is unreachable today (task 1, the
/// idle task, never blocks - see this module's doc comment for why it
/// can't safely use `wfe` either, so it has to stay a real,
/// always-runnable busy-spin); every caller goes through [`next_or_halt`]
/// or the tick's [`next_at_tick`], which report and halt on it through
/// [`nothing_runnable`] rather than resume a task whose state says it must
/// not run.
fn next_runnable(from: TaskIndex) -> Option<TaskIndex> {
    scan_from(from, |c| c != TaskIndex::IDLE && may_run_here(c))
        .or_else(|| may_run_here(TaskIndex::IDLE).then_some(TaskIndex::IDLE))
}

/// Whether `t` is `Runnable` right now.
fn is_runnable(t: TaskIndex) -> bool {
    matches!(unsafe { *STATES[t.index()].get() }, TaskState::Runnable)
}

/// Whether THIS core may switch to `t` (multi-core step 4(d)): the one
/// predicate every pick asks, so no scan can disagree about it. `t` must
/// be runnable and not running on another core ([`running_core`]; the idle
/// slot is every idle core's at once). Placement is partitioned: the boot
/// core runs the slots below [`FIRST_SPAWNABLE`] (the boot shell, idle and
/// the servers, pinned there, which the plan's decision 2 and the devices'
/// interrupts assume), and a spawned program runs on a secondary, falling
/// back to the boot core only when no secondary is up
/// (`smp::secondaries_up`). Deterministic on purpose: with secondaries up,
/// every program runs on one, so `make test-smp` can require it.
fn may_run_here(t: TaskIndex) -> bool {
    may_run_on(crate::smp::core_index() as usize, t)
}

/// [`may_run_here`] asked for any core `core`: the one statement of the
/// placement rule, which the pick on a core and the kick that wakes an idle
/// one ([`kick_idle_cores`]) both ask, so they cannot disagree (the high
/// review of #266 found a copy of it in the kick).
fn may_run_on(core: usize, t: TaskIndex) -> bool {
    if !is_runnable(t) {
        return false;
    }
    if t == TaskIndex::IDLE {
        return true;
    }
    if running_core(t).is_some_and(|c| c != core) {
        return false;
    }
    if crate::smp::is_boot(core) {
        !t.is_spawnable() || !crate::smp::secondaries_up()
    } else {
        t.is_spawnable()
    }
}

/// Saves the interrupted task's registers into its slot before a switch
/// away from it. Not the idle slot's: every idle core runs the same loop
/// from its first instruction, so the idle loop's registers are never
/// worth keeping, and with several cores idle at once one slot could not
/// keep them anyway ([`switch_to`] loads a fresh [`idle_context`]).
fn save_frame(current: TaskIndex, frame: &Context) {
    if current != TaskIndex::IDLE {
        unsafe { *TASKS[current.index()].get() = *frame };
    }
}

/// The one scan behind [`next_runnable`]:
/// forward from `from` (exclusive), wrapping, `from` itself the last
/// candidate, for the first slot `wanted` accepts.
fn scan_from(from: TaskIndex, wanted: impl Fn(TaskIndex) -> bool) -> Option<TaskIndex> {
    let mut candidate = from;
    for _ in 0..NUM_TASKS {
        candidate = candidate.succ();
        if wanted(candidate) {
            return Some(candidate);
        }
    }
    None
}

/// The tick's pick, on any core: [`next_runnable`] from this core's round
/// position ([`round_here`]), not from the task running now (`current`),
/// which a direct switch may have chosen; the round then moves to the pick.
/// So every task this core may run is PICKED once per pass of ticks, however
/// the switches between ticks fall. Picked is not run: a direct switch
/// between ticks (a block, a call, a network interrupt's switch to `netd`)
/// can still take a picked task's turn, and the round reaches it again only
/// a pass later; what the round ends is a scan that could never reach a
/// slot at all. Only the ticks call this: a block, a call, a yield and a
/// kick still choose from where they stand, and move nothing. Nothing
/// runnable at all halts, named after the task that was running.
fn next_at_tick(current: TaskIndex) -> TaskIndex {
    let next = next_runnable(round_here()).unwrap_or_else(|| nothing_runnable(current));
    set_round_here(next);
    next
}

/// [`next_runnable`], for a caller that has no safe "stay put": the
/// scan includes `from` itself as its last candidate, so `None` means
/// nothing at all is runnable, which cannot happen while the idle task
/// never blocks. If it ever does, every switch path but the tick's halts
/// here, and the tick's ([`next_at_tick`]) through the same
/// [`nothing_runnable`], with a report rather than resuming a task whose
/// state says it must not run (Blocked, or torn down). One halt, so no two
/// callers can disagree about what the fallback means.
fn next_or_halt(from: TaskIndex) -> TaskIndex {
    next_runnable(from).unwrap_or_else(|| nothing_runnable(from))
}

/// The halt when nothing at all is runnable, named after the task that was
/// running ([`next_or_halt`], [`next_at_tick`]).
fn nothing_runnable(after: TaskIndex) -> ! {
    crate::console::println_force!(
        "Ouroboros kernel: nothing runnable after task {} (the idle task should never block) - halting",
        after.index()
    );
    crate::power::halt();
}

/// Voluntarily give up the CPU (the `YIELD` syscall): save the current task -
/// which stays `Runnable`, this is a yield, not a block - and switch to another
/// runnable task, preferring real work over idle ([`next_or_halt`], whose
/// scan takes idle only when no real work is, and the yielder itself is the
/// scan's last candidate, so with nothing else runnable it stays put).
/// Returns `0` to the yielding task when it resumes.
///
/// The reason this exists: a pipe producer whose consumer's mailbox is full
/// (`MSG_ERR_FULL`) otherwise busy-spins re-sending until the next tick lets
/// the consumer run - up to a 20 ms tick, a real stall on hardware, and a waste
/// of a CPU that could be running the consumer. Yielding hands the CPU straight
/// to the consumer, which drains (or exits early, like `head`, at which point
/// the producer's next send fails fast and it stops). Same trap-frame /
/// return-value contract as [`block_current_and_switch`] (see its doc comment
/// for why the return is `frame.gpr[0]`).
///
/// # Safety
/// `frame` must be the live trap frame of the syscall currently being
/// dispatched (true when called from `syscall::dispatch`, its only caller).
pub(crate) unsafe fn yield_current_and_switch(frame: *mut Context) -> u64 {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    let next = next_or_halt(current);
    if next == current {
        return frame.gpr[0]; // nothing else to run - just carry on
    }
    // YIELD's own return value, seen by `current` when it is resumed later.
    frame.gpr[0] = 0;
    save_frame(current, frame);
    // STATES[current.index()] stays Runnable - a yield doesn't block.
    switch_to(frame, next);
    frame.gpr[0]
}

/// The context switch itself, the tail every switch path ends in: load
/// `next`'s saved context into the live trap frame, make it the current
/// task, and activate its table view, so the `eret` this frame returns
/// into lands in `next`'s code under `next`'s own view. Whether the
/// outgoing task's frame is saved first is the caller's decision (a
/// yield, a block and the tick save it; a teardown discards it), which is
/// why the save is not in here. One place, so the three steps cannot be
/// reordered or one of them forgotten at a new site.
fn switch_to(frame: &mut Context, next: TaskIndex) {
    *frame = if next == TaskIndex::IDLE { idle_context() } else { unsafe { *TASKS[next.index()].get() } };
    set_current(next);
    crate::mmu::activate_task(next);
}

/// Suspends the calling task (whichever one is live in `frame` right now)
/// until `reason` is satisfied, and switches to another runnable task
/// immediately - called from `syscall.rs`'s dispatch table when a
/// blocking syscall has nothing to return yet.
///
/// **Why this, and not just returning a "would block" sentinel and
/// letting the caller `wfe`:** real Parallels hardware has a confirmed,
/// unresolved hang when an EL0 task executes `wfe` (see this module's
/// doc comment - task 1's idle loop had to become a busy-spin because of
/// it). A task that blocked by calling `wfe` itself would almost
/// certainly hit the same hang. This function never executes `wfe`
/// anywhere: the calling task's context is saved exactly like a normal
/// preemption, and a different task's already-saved context is loaded in
/// its place - the blocked task simply doesn't run again until `on_tick`
/// wakes it, the same mechanism that already safely idles task 1 today.
///
/// **The return value is not a normal function result - the caller
/// (`syscall::dispatch`) must return it unmodified as its own return
/// value.** `exceptions.rs`'s SVC trampoline unconditionally writes
/// `dispatch`'s return value into `frame`'s `x0` slot after the call
/// (`str x0, [sp, #0]`) - fine for a syscall that resumes its own
/// caller, but this function just overwrote `*frame` with a *different*
/// task's entire saved context. Returning `frame.gpr[0]` (that task's
/// own `x0`, already sitting there after the overwrite) turns the
/// trampoline's blind write into a harmless no-op instead of clobbering
/// the resumed task's real return value - the whole mechanism works
/// without changing the trampoline's control flow at all.
///
/// # Safety
/// `frame` must be the live trap frame of the syscall currently being
/// dispatched (true when called from `syscall::dispatch`, its only
/// caller).
pub(crate) unsafe fn block_current_and_switch(frame: *mut Context, reason: WaitReason) -> u64 {
    unsafe { block_current_and_switch_to(frame, reason, None) }
}

/// Like [`block_current_and_switch`], but switches straight to `prefer`
/// when it's given and currently runnable, instead of round-robining to
/// the next runnable task (which need not be the server just called: any
/// real work further round comes first, so a plain `MSG_CALL` reply could
/// wait behind it; until the second review of #280 the next task from the
/// boot shell was always idle, which made that a full tick). `MSG_CALL` uses
/// this to switch directly to the server it just delivered a request to: that
/// server runs, replies (direct-delivered back, waking this caller), and
/// blocks again, all before the next tick, the sub-tick synchronous round
/// trip the ABI's `MSG_CALL` doc describes. Safe regardless of what `prefer`
/// actually does: if it never replies, this caller stays blocked exactly as
/// it would have, woken by the eventual reply or Ctrl+C.
///
/// # Safety
/// Same contract as [`block_current_and_switch`].
pub(crate) unsafe fn block_current_and_switch_to(
    frame: *mut Context,
    reason: WaitReason,
    prefer: Option<TaskIndex>,
) -> u64 {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    save_frame(current, frame);
    // A wait a session's Ctrl+C may interrupt begins with no interrupt
    // marked (crate::terminal's root interrupt).
    let term = terminal_of(current.index());
    if matches!(reason, WaitReason::TaskExit(_) | WaitReason::Message { .. })
        && crate::terminal::root(term) == Some(current.index())
    {
        crate::terminal::clear_root_interrupt(term);
    }
    unsafe { *STATES[current.index()].get() = TaskState::Blocked(reason) };
    let next = match prefer {
        Some(p) if p != current && may_run_here(p) =>
        {
            p
        }
        _ => next_or_halt(current),
    };
    switch_to(frame, next);
    frame.gpr[0]
}

/// Destroys the calling task (whichever one is live in `frame`) and
/// switches to another runnable one - the `EXIT` syscall's mechanism,
/// mirroring [`block_current_and_switch`]'s proven shape exactly, with
/// one difference: the current task's context is *discarded* rather
/// than saved (its slot goes `Unused`, its region record is cleared so
/// the caller's `mmu::rebuild_with_el0_regions` drops the mapping - the
/// `(0, 0)` entry the mmu region loop already tolerates). The same
/// return-value contract applies: the caller must return this value
/// unmodified, so the SVC trampoline's blind `x0` write is a no-op for
/// the *resumed* task (see `block_current_and_switch`'s doc comment).
///
/// The now-`Zombie` current task cannot be resumed by mistake:
/// [`switch_away_from_dead`] halts rather than take `next_runnable`'s
/// "stay put" fallback, which only fires if *nothing* is runnable (task
/// 1, idle, always is).
///
/// The caller refuses the protected slots (below `FIRST_SPAWNABLE`)
/// *before* calling this and does the mmu rebuild after; the teardown
/// itself ([`end_task`]: RAM, keyboard and pending calls, then state and
/// tables) runs in here - see `syscall.rs`'s `EXIT` arm.
///
/// # Safety
/// Same contract as [`block_current_and_switch`]: `frame` must be the
/// live trap frame of the syscall currently being dispatched.
pub(crate) unsafe fn exit_current_and_switch(frame: *mut Context, status: u64) -> u64 {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    // Zombie, not Unused: the status (masked to a byte, POSIX-style, so
    // it can never collide with the ABI's error band) is kept until a
    // WAIT collects it - which is also what makes the slot spawnable
    // again. The memory is still freed at death (end_task, just below),
    // not at reap.
    end_task(current, TaskState::Zombie(status & 0xff));
    switch_away_from_dead(frame, current);
    frame.gpr[0]
}

/// Everything that ends a task, in the one order that works, called by
/// the three enders ([`kill_task`], [`kill_current_and_switch`],
/// [`exit_current_and_switch`]) and by nothing else. First the resources
/// the task held: reclaim its RAM (back to the pool, see
/// [`free_runtime_region`]), hand the keyboard back if it held it (which
/// also takes the task's [`PREVIOUS_OWNERS`] entry, the one table whose
/// clear is its reader, and re-points the entries naming the task, which
/// asks [`task_id_of`] and so must run while the state is still live),
/// fail anyone blocked mid-call to it, and give up the spawn staging if it
/// was mid-spawn (`syscall::release_staging_of`). Then the slot: its state
/// becomes `final_state` (`Unused` for a kill, `Zombie` for an exit whose
/// status a `WAIT` still has to collect), its region record is forgotten,
/// and every other per-task table is reset. The order matters because the
/// second part zeroes the region record and the state the first part
/// reads, and freeing a zero range is a no-op: when these were two
/// functions, the leak was one skipped call away and silent. One
/// function, so the order is the only thing spellable; a new per-task
/// table needs one `clear_*` call here, not three. The helpers inside
/// still take a `usize` (the ledger's stated scope for the newtype).
fn end_task(i: TaskIndex, final_state: TaskState) {
    let i = i.index();
    DOOMED[i].store(0, Ordering::Relaxed);
    let (base, size) = task_region(i);
    free_runtime_region(base, size);
    revert_input_owner_if(i);
    terminal_task_ended(i);
    fail_calls_to(i);
    crate::syscall::release_staging_of(i);
    crate::fbdev::server_ended(i as u64);
    CURRENT_CALLS[i].store(0, Ordering::Relaxed);
    SPAWNED[i].store(syscall_abi::GET_ID_ERR, Ordering::Relaxed);

    unsafe { *STATES[i].get() = final_state };
    unsafe { *REGIONS[i].get() = (0, 0) };
    clear_mailbox(i);
    clear_sender_cred(i);
    clear_grant(i);
    clear_delegations_of(i);
    clear_argv(i);
    clear_cwd(i);
    clear_env(i);
    set_kbd_raw(i, false);
    // After revert_input_owner_if above, which reads it. A zombie keeps its
    // terminal until its slot is reused, as it keeps its parent (PARENTS):
    // a hangup must find a session's exited, uncollected jobs, since the
    // task that would have collected them is the one gone (the review of
    // step 7f: each held a slot for the rest of the boot). An Unused slot's
    // terminal, however it was collected, is read by nothing: spawn and
    // install_task set it again.
    if !matches!(final_state, TaskState::Zombie(_)) {
        TERMINAL_OF[i].store(0, Ordering::Relaxed);
    }
    clear_namespace(i);
    reset_stdout_target(i);
    reset_id(i);
}

/// `KILL`'s teardown: destroys task `i`, which must not be the
/// currently-running task. That used to be described here as guaranteed
/// by "only tasks >= 2 can be killed, and the caller is always whichever
/// task is running", which stopped being true the day spawned programs
/// could issue syscalls: a spawned task could `KILL` its own slot, and
/// did (witnessed 2026-09-19, a child shell running `kill` on itself:
/// the `eret` landed in a freed region and the task died again in the
/// fault handler). The `KILL` arm refuses a self-target outright, and
/// this function checks it again itself: the running task is the one
/// value it can name without the caller, so the class is caught here
/// whatever a future caller forgets. Same bookkeeping as
/// [`exit_current_and_switch`] minus the context switch - a non-current
/// task isn't executing (single core, IRQs masked throughout SVC
/// dispatch; it's parked at an `eret` boundary), so its saved context is
/// simply discarded. The whole teardown ([`end_task`]) runs here; the caller
/// does the mmu rebuild after, same as the `EXIT` arm does - see
/// `syscall.rs`.
pub(crate) fn kill_task(i: TaskIndex) -> Ended {
    if i == current_index() {
        crate::console::println_force!(
            "Ouroboros kernel: kill_task on the running task {} - a kernel bug; halting rather than freeing the region the eret returns into",
            i.index()
        );
        crate::power::halt();
    }
    // Running on another core (multi-core step 4(d)): its registers are
    // live there and its region is what that core executes, so it is not
    // torn down from here. It is marked, and its core kicked; that core
    // ends it at its next entry, under the lock ([`end_if_doomed`]). Its
    // core cannot switch away from it first, since a switch needs the
    // lock this core holds.
    if let Some(core) = running_core(i) {
        // A task some core runs is never Unused (its core switches away
        // under the lock before the slot is freed), so it has an identity.
        // If that ever breaks, the kill would be lost while its line says
        // otherwise: say so and halt instead (the low review of #266).
        let Some(id) = task_id_of(i.index()) else {
            crate::console::println_force!(
                "Ouroboros kernel: task {} runs on core {core} with no identity (an Unused slot); halting rather than lose its kill",
                i.index()
            );
            crate::lock::halt_kernel();
            crate::power::halt();
        };
        DOOMED[i.index()].store(id, Ordering::Relaxed);
        crate::smp::kick_kill(core);
        return Ended::OnCore(core);
    }
    end_task(i, TaskState::Unused);
    Ended::Now
}

/// What [`kill_task`] did.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Torn down here, now.
    Now,
    /// Running on this core, which was kicked to end it at its next entry.
    OnCore(usize),
}

/// Tasks another core has asked to end while they ran on this one, by
/// packed identity ([`task_id_of`]), 0 for none (class C, under the kernel
/// lock: set by [`kill_task`], taken by [`end_if_doomed`], cleared by
/// [`end_task`]). An identity rather than a flag, so a mark can never end
/// a later occupant of the slot.
static DOOMED: [AtomicU64; NUM_TASKS] = [const { AtomicU64::new(0) }; NUM_TASKS];

/// At every resumable entry on every core, under the kernel lock and before
/// anything else (multi-core step 4(d)): if another core asked to end this
/// core's current task ([`kill_task`]), end it here, where its registers
/// are, and switch away, rebuilding the tables after. `true` when it did,
/// and `frame` then holds the next task: a syscall must not be dispatched
/// for the ended one.
///
/// # Safety
/// `frame` is the live trap frame of the entry being handled.
pub(crate) unsafe fn end_if_doomed(frame: *mut Context) -> bool {
    let current = current_index();
    let marked = DOOMED[current.index()].load(Ordering::Relaxed);
    if marked == 0 {
        return false;
    }
    if current == TaskIndex::IDLE || task_id_of(current.index()) != Some(marked) {
        // A mark for an occupant this slot no longer holds.
        DOOMED[current.index()].store(0, Ordering::Relaxed);
        return false;
    }
    crate::console::println!(
        "Ouroboros kernel: task {} ended on core {}, as another core asked",
        current.index(),
        crate::smp::core_index()
    );
    unsafe { kill_current_and_switch(frame) };
    // SAFETY: under the kernel lock, IRQs masked; the ended task is not
    // current on any core now (rebuild_with_el0_regions checks it).
    unsafe { crate::mmu::rebuild_with_el0_regions(el0_regions()) };
    true
}

/// `CORE_INFO`'s answers (multi-core step 4(d)): this core's index, the
/// cores running a spawned program, how many cores take tasks, or the core
/// executing task `arg` (2026-10-11, for `ps` and `/proc/<n>/core`: the
/// per-core `CURRENT`, through [`running_core`], which answers `None` for
/// the idle slot since every idle core runs it). Under the kernel lock, so
/// the busy mask and a task's core are one instant's.
pub(crate) fn core_info(op: u64, arg: u64) -> u64 {
    match op {
        syscall_abi::CORE_INFO_THIS => crate::smp::core_index(),
        syscall_abi::CORE_INFO_BUSY => crate::smp::up_cores()
            .filter(|&c| current_on(c).is_spawnable())
            .fold(0u64, |mask, c| mask | (1 << c)),
        syscall_abi::CORE_INFO_UP => crate::smp::up_cores().count() as u64,
        // The one predicate every reader of "is this task on a core" uses,
        // `running_core`: the kill, the placement and this op agree. A core
        // that halted alone keeps its CURRENT entry, and that entry is
        // always the idle slot, which `running_core` answers `None` for:
        // `smp::halt_alone_here`, the one place a core that came up is
        // marked down (a core whose GIC would not come up is marked failed
        // in `secondary_main`, before it ever ran a task), refuses a core
        // running a program (`power::halt` then halts the
        // whole kernel), so no task is ever left reading as running on a
        // dead core.
        syscall_abi::CORE_INFO_TASK_CORE => TaskIndex::new(arg as usize)
            .and_then(running_core)
            .map_or(syscall_abi::CORE_INFO_NO_CORE, |c| c as u64),
        _ => syscall_abi::CORE_INFO_BAD_OP,
    }
}

/// A secondary core's tick (multi-core step 4(d)): round-robin among the
/// tasks this core may run ([`may_run_here`]), and nothing else. The boot
/// core's tick ([`on_tick`]) keeps every other job: the wake-check for
/// every blocked task wherever it last ran, the keyboard, the kill mark
/// and the supervisor (step 3, decision 2), since a blocked task runs on
/// no core and its wake is one decision in one place.
///
/// # Safety
/// `frame` is the live IRQ trap frame, as [`on_tick`]'s.
pub unsafe fn on_secondary_tick(frame: *mut Context) {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    let next = next_at_tick(current);
    if next != current {
        save_frame(current, frame);
        switch_to(frame, next);
    }
}

/// A kick asking this core to look for work (`smp::KICK_RESCHED`): an idle
/// core switches to a task it may run, if there is one; a busy core goes
/// on, and takes up waiting work at its tick.
///
/// # Safety
/// `frame` is the live IRQ trap frame.
pub unsafe fn reschedule_if_idle(frame: *mut Context) {
    let frame = unsafe { &mut *frame };
    if current_index() != TaskIndex::IDLE {
        return;
    }
    let next = next_or_halt(TaskIndex::IDLE);
    if next != TaskIndex::IDLE {
        switch_to(frame, next);
    }
}

/// At the end of every resumable entry, under the kernel lock (multi-core
/// step 4(d)): kicks an idle core for each runnable task no core runs that
/// it may take, so work made runnable on one core (a reply, a message, a
/// spawn, a wake at the boot core's tick) starts within a kick, not at the
/// other core's next tick, 20 ms on. The boot core for a pinned task, a
/// secondary per spawned program; this core is never kicked, since its own
/// entry is choosing its next task already.
pub(crate) fn kick_idle_cores() {
    // One pass over the cores first: which tasks run, and whether any other
    // core is idle at all. It runs at the end of every entry on every core,
    // so the common case, no idle core to wake, costs one load per core
    // and nothing more (the high review of #266 measured the first form,
    // a running_core scan per task, at about 3 us a syscall under TCG on
    // four cores).
    let me = crate::smp::core_index() as usize;
    let mut running = [false; NUM_TASKS];
    let mut another_idle = false;
    for core in crate::smp::up_cores() {
        let t = current_on(core);
        if t == TaskIndex::IDLE {
            another_idle |= core != me;
        } else {
            running[t.index()] = true;
        }
    }
    if !another_idle {
        return;
    }
    // The runnable tasks no core runs: the work an idle core could take.
    let mut waiting = [false; NUM_TASKS];
    let mut any = false;
    for t in TaskIndex::all() {
        if t != TaskIndex::IDLE && !running[t.index()] && is_runnable(t) {
            waiting[t.index()] = true;
            any = true;
        }
    }
    if !any {
        return;
    }
    for core in crate::smp::up_cores() {
        if core == me || current_on(core) != TaskIndex::IDLE {
            continue;
        }
        // One task for each idle core kicked, so two cores are not sent
        // after the same one.
        if let Some(t) = TaskIndex::all().find(|t| waiting[t.index()] && may_run_on(core, *t)) {
            waiting[t.index()] = false;
            crate::smp::kick_resched(core);
        }
    }
}

/// The EL0-fault teardown's context switch: destroys the *currently
/// running* task (whichever one is live in `frame` - it just faulted)
/// and switches to the next runnable one. [`exit_current_and_switch`]'s
/// exact shape with kill semantics instead of exit's: the slot goes
/// straight to `Unused` (reap-immediately, like [`kill_task`] - a
/// `WAIT`er on this task wakes with `TASK_KILLED_STATUS` via the
/// existing `Unused` poll arm; there's no meaningful exit status to
/// keep from a crash). No return value: the fault trampoline ("4:" in
/// `exceptions.rs`) restores the frame blindly with no post-call `x0`
/// write, unlike the SVC trampoline, so there's nothing to pass
/// through.
///
/// # Safety
/// Same contract as [`block_current_and_switch`]: `frame` must be the
/// live trap frame of the exception currently being handled.
pub(crate) unsafe fn kill_current_and_switch(frame: *mut Context) {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    end_task(current, TaskState::Unused);
    switch_away_from_dead(frame, current);
}

/// The context switch that follows a teardown of `dead`, the task that
/// was running: load the next runnable task into `frame` and activate
/// its view. There is no "stay put" here: `dead`'s region is freed and
/// its state is `Zombie`/`Unused`, so resuming it would `eret` into
/// freed memory under a stale view, the same fault a self-`KILL` used to
/// produce; [`next_or_halt`] reports and halts instead if nothing else
/// is runnable.
fn switch_away_from_dead(frame: &mut Context, dead: TaskIndex) {
    // `dead` is torn down, so it is never Runnable and the scan cannot
    // return it; None means nothing runnable, and next_or_halt reports.
    switch_to(frame, next_or_halt(dead));
}

/// Fails every task blocked in a call to `dead` (a
/// `Blocked(Message { from: Some(dead) })` reply wait): stashes
/// `TASK_ERR_NO_SUCH_TASK` in the waiter's saved `x0` and wakes it -
/// the same stash-and-mark delivery the wake-check and direct delivery
/// already use. Without this, a client mid-`MSG_CALL` to a task that
/// dies waits forever (Ctrl+C being the only rescue, and only for the
/// keyboard owner); with it, the caller's call simply fails - which
/// the shell's `fs_call` maps to `NO_FS`, exactly right for "the
/// filesystem server died under your request". Wired into all three
/// death paths (`EXIT`, `KILL`, the EL0-fault teardown). Plain
/// `MSG_RECV` waits (`from: None`) are deliberately untouched -
/// they're not waiting on any particular task.
pub(crate) fn fail_calls_to(dead: usize) {
    for i in 0..NUM_TASKS {
        if let TaskState::Blocked(WaitReason::Message { from: Some(target), .. }) =
            unsafe { *STATES[i].get() }
        {
            if target == dead {
                CURRENT_CALLS[i].store(0, Ordering::Relaxed);
                unsafe { (*TASKS[i].get()).gpr[0] = syscall_abi::TASK_ERR_NO_SUCH_TASK };
                unsafe { *STATES[i].get() = TaskState::Runnable };
            }
        }
    }
}

/// Installs a task directly into a specific slot - a supervised
/// server's *restart* path (`supervisor::restart`), which must land in
/// that server's own slot exactly ([`spawn`] deliberately scans from
/// [`FIRST_SPAWNABLE`] and can never fill the reserved slot). The
/// caller guarantees the slot is `Unused` (the fault teardown just
/// made it so) and handles the mmu rebuild that actually makes the
/// region EL0-accessible. Does the same freshly-written-code cache
/// maintenance as [`init`]/[`spawn`].
pub(crate) fn install_task(slot: usize, context: Context, region: (u64, u64)) {
    unsafe { *TASKS[slot].get() = context };
    unsafe { *REGIONS[slot].get() = region };
    clear_delegations_of(slot);
    clear_parent(slot);
    clear_previous_owner(slot);
    TERMINAL_OF[slot].store(0, Ordering::Relaxed);
    issue_generation(slot);
    unsafe { *STATES[slot].get() = TaskState::Runnable };
    flush_new_code(region.0, region.1);
}

/// A caller-supplied slot number as a [`TaskIndex`] that names a LIVE
/// task, or `None`: the one spelling of "range-checked and occupied".
/// Which arms use it is a grep, not a list here. An arm that must
/// answer "protected" whether or not the slot is occupied takes the two
/// questions apart instead, range ([`TaskIndex::new`]) and the bound
/// ([`TaskIndex::is_spawnable`]) before liveness; and a `WAIT`'s target
/// may be a Zombie, which is not live but is exactly what a `WAIT`
/// collects, so it uses the range check alone.
pub(crate) fn live_index(i: usize) -> Option<TaskIndex> {
    TaskIndex::new(i).filter(|t| is_occupied(*t))
}

/// Whether `t` currently holds a *live* task (`Runnable` or `Blocked`):
/// the one liveness predicate, asking the state table directly so the
/// range the type already proves is not re-tested. Zombies are
/// deliberately not "live": `fg`/`kill` on one would target a task that
/// no longer runs (`wait` is how a zombie is dealt with - `ps` says so),
/// and a `Zombie` or `Unused` slot has had its identity reset to root by
/// [`reset_id`], which is precisely why `GET_ID` must not answer for
/// either: a server that authorizes on the sender's identity would read
/// a caller that exited as ROOT.
pub(crate) fn is_occupied(t: TaskIndex) -> bool {
    matches!(
        unsafe { *STATES[t.index()].get() },
        TaskState::Runnable | TaskState::Blocked(_)
    )
}

/// The live task a packed identity ([`task_id_of`]) still names, or
/// `None` if its slot is out of range, not live, or held by a different
/// occupant now: the one spelling of "is the task I remembered still
/// there", for every place that stored an identity and must act on the
/// task only if it is (the Ctrl+C mark, the keyboard chain). `0` names
/// slot 0 and no generation, so it fails [`occupant_is`] by construction.
pub(crate) fn live_occupant(id: u64) -> Option<TaskIndex> {
    live_index(syscall_abi::task_id_slot(id) as usize).filter(|t| occupant_is(t.index(), id))
}

pub(crate) enum SpawnError {
    /// Every task slot already holds a real task - see `NUM_TASKS`'s own
    /// doc comment for why this kernel doesn't grow past a small fixed
    /// bound rather than trying to handle an unbounded number of tasks.
    NoFreeSlot,
}

/// Adds a new task, running `context` (already pointed at the loaded
/// program's real entry point and its own stack, same shape `init` gives
/// task 0) in the first `Unused` slot found - `syscall.rs`'s `spawn`
/// syscall's only caller, after it's already allocated the program's
/// region (`allocate_runtime_region`), loaded it (`loader::populate_region`),
/// and made that region EL0-accessible (`mmu::rebuild_with_el0_regions`,
/// which needs `region` recorded here *before* it's called - see
/// `el0_regions`). This kernel calls it *spawn*, not POSIX
/// *exec*-replaces-current-process semantics: the calling task keeps
/// running unchanged, a new one joins it. Never touches slots 0-2 (the
/// loaded program, the idle task, and the filesystem server's reserved
/// slot - see `NUM_TASKS`'s doc comment) - only scans from
/// [`FIRST_SPAWNABLE`] onward.
pub(crate) fn spawn(context: Context, region: (u64, u64)) -> Result<usize, SpawnError> {
    for i in FIRST_SPAWNABLE..NUM_TASKS {
        if unsafe { *STATES[i].get() } == TaskState::Unused {
            unsafe { *TASKS[i].get() = context };
            unsafe { *REGIONS[i].get() = region };
            clear_delegations_of(i);
            clear_delegations_at(i);
            issue_generation(i);
            let spawner = current_task();
            set_parent(i, spawner); // overwrites the previous occupant's parent
            TERMINAL_OF[i].store(terminal_of(spawner), Ordering::Relaxed);
            clear_previous_owner(i);
            // A parent and its child may always exchange messages: the child
            // pipes its output to the parent for capture and redirection, the
            // parent relays a builtin's output into the child. Slot 0 has both
            // directions statically (TO_SPAWNABLE / TO_SHELL); every other
            // spawner gets them here, as a grant like any other, so a nested
            // shell's `echo hi | wc` and `ls > f` work the way the boot
            // shell's do. Cleared with the child's set at its teardown, and
            // the parent's bit aimed at the child when the slot is reused.
            set_delegate(i, spawner);
            set_delegate(spawner, i);
            unsafe { *STATES[i].get() = TaskState::Runnable };
            // Freshly-written code needs the same clean/invalidate
            // sequence `init` gives the boot-loaded programs - a
            // latent gap until the fault-isolation milestone added
            // flush_new_code: never visible on QEMU (TCG doesn't model
            // cache incoherency) and never *observed* on real
            // Parallels hardware, but never correct to omit either.
            flush_new_code(region.0, region.1);
            return Ok(i);
        }
    }
    Err(SpawnError::NoFreeSlot)
}

/// Task 1's (the idle task's) small dedicated EL0 region. `mmu.rs` maps
/// this alongside whatever `loader.rs` loaded for task 0. Two independent
/// regions, not one shared region split in half like before this
/// milestone: task 0's is sized to whatever program got loaded, not a
/// fixed slot.
pub fn idle_region() -> (u64, u64) {
    (IDLE_REGION.get() as u64, IDLE_REGION_SIZE as u64)
}

/// Builds task 0's [`Context`] from an already-loaded program. `loader.rs`
/// copied its bytes into an EL0-accessible region during boot services, so
/// there's nothing left to copy here, just cache maintenance. It copies task
/// 1's idle loop into its own small region, sets up the filesystem
/// server as task 2 the same way as task 0 when one was loaded (`fsd`,
/// `loader::load_fsd` - `None` leaves the slot `Unused`, and the boot
/// proceeds without a filesystem), and disables the EL0 `wfe`/`wfi`
/// trap both tasks' idle loops rely on. Does not itself start
/// anything: see [`start`].
///
/// # Safety
/// Must run after `mmu.rs` has mapped `program`'s region, `fsd`'s
/// region (when present), and [`idle_region`] EL0-accessible, and
/// before any task could possibly run.
pub unsafe fn init(
    program: &LoadedProgram,
    fsd: Option<&LoadedProgram>,
    cond: Option<&LoadedProgram>,
    netd: Option<&LoadedProgram>,
    accountd: Option<&LoadedProgram>,
    sshd: Option<&LoadedProgram>,
) {
    // Task 0: the shape every loaded program starts in (entry point, stack
    // at the top of the region, everything unmasked) is `Context::for_program`,
    // stated once there rather than per task here.
    *unsafe { &mut *TASKS[TaskIndex::FIRST.index()].get() } = program.initial_context();
    unsafe { *REGIONS[0].get() = program.region() };
    // Name the boot task so `ps` shows it (spawned tasks carry their own
    // argv[0]; these loaded ones would otherwise be nameless). Task 0 is the
    // init program named in INIT.CFG - the shell, in every configuration so
    // far, so name it that.
    set_name(0, b"shell");
    clean_dcache_range(program.base, program.size);

    // Task 1: idle loop, copied into its own small static region exactly
    // like every EL0 task before this milestone.
    let idle_start = IDLE_REGION.get() as *mut u8;
    let start = &raw const el0_idle_template as *const u8;
    let end = &raw const el0_idle_template_end as *const u8;
    let len = unsafe { end.offset_from(start) } as usize;
    unsafe { core::ptr::copy_nonoverlapping(start, idle_start, len) };

    let idle_addr = idle_start as u64;
    *unsafe { &mut *TASKS[1].get() } = idle_context();
    unsafe { *REGIONS[1].get() = (idle_addr, IDLE_REGION_SIZE as u64) };
    set_name(1, b"idle");
    clean_dcache_range(idle_addr, IDLE_REGION_SIZE as u64);

    // Task 2: the filesystem server, exactly task 0's setup shape -
    // entry point, stack at the top of its region, everything unmasked.
    if let Some(fsd) = fsd {
        *unsafe { &mut *TASKS[2].get() } = fsd.initial_context();
        unsafe { *REGIONS[2].get() = fsd.region() };
        unsafe { *STATES[2].get() = TaskState::Runnable };
        if let Some(n) = server_name(2) {
            set_name(2, n);
        }
        clean_dcache_range(fsd.base, fsd.size);
    }

    // Task 3: the console server, same setup shape as the filesystem
    // server - entry point, stack at the top of its region, everything
    // unmasked. Absent (no COND.BIN) leaves the slot `Unused`, and the
    // boot proceeds with the kernel's own console handling all output.
    if let Some(cond) = cond {
        *unsafe { &mut *TASKS[3].get() } = cond.initial_context();
        unsafe { *REGIONS[3].get() = cond.region() };
        unsafe { *STATES[3].get() = TaskState::Runnable };
        if let Some(n) = server_name(3) {
            set_name(3, n);
        }
        clean_dcache_range(cond.base, cond.size);
    }

    // Task 4: the network server, same setup shape as the filesystem and
    // console servers. Absent (no NETD.BIN) leaves the slot `Unused`, and
    // the boot proceeds with no network - `ping` reports no server.
    if let Some(netd) = netd {
        *unsafe { &mut *TASKS[4].get() } = netd.initial_context();
        unsafe { *REGIONS[4].get() = netd.region() };
        unsafe { *STATES[4].get() = TaskState::Runnable };
        if let Some(n) = server_name(4) {
            set_name(4, n);
        }
        clean_dcache_range(netd.base, netd.size);
    }

    // Task 5: the account server, same shape again. Absent (no ACCOUNTD.BIN)
    // leaves the slot `Unused` and the system boots without self-service password
    // changes - exactly as it did before there was one.
    if let Some(accountd) = accountd {
        *unsafe { &mut *TASKS[5].get() } = accountd.initial_context();
        unsafe { *REGIONS[5].get() = accountd.region() };
        unsafe { *STATES[5].get() = TaskState::Runnable };
        if let Some(n) = server_name(5) {
            set_name(5, n);
        }
        clean_dcache_range(accountd.base, accountd.size);
    }

    // Task 6: the SSH server, the same shape. Absent (no SSHD.BIN) leaves the
    // slot `Unused` and the board is reached only at its console.
    if let Some(sshd) = sshd {
        *unsafe { &mut *TASKS[6].get() } = sshd.initial_context();
        unsafe { *REGIONS[6].get() = sshd.region() };
        unsafe { *STATES[6].get() = TaskState::Runnable };
        if let Some(n) = server_name(6) {
            set_name(6, n);
        }
        clean_dcache_range(sshd.base, sshd.size);
    }

    unsafe {
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack));
    }

    // nTWE/nTWI (SCTLR_EL1 bits 18/16 - the "n" means *disable* trapping,
    // confirmed against Linux's arch/arm64/tools/sysreg): without this,
    // EL0's own `wfe`/`wfi` traps to EL1 as a synchronous exception
    // instead of executing. Set once here, globally, for both tasks -
    // not per-task state.
    allow_el0_wfe();
    // Every slot live at boot gets its generation here: init is the one place
    // a slot becomes live outside `spawn`/`install_task`, and a boot task with
    // no generation has packed identity 0, which `SENDER_TASK` reports as "no
    // identity" - so the shell's own `cpu` request would have carried the
    // same all-ones answer as the kernel's health ping. Slots 0 and 1 are
    // Runnable statically; the servers above set themselves Runnable only
    // when their image was present, which is why this is a loop over state
    // rather than a list.
    for slot in TaskIndex::all() {
        if !matches!(unsafe { *STATES[slot.index()].get() }, TaskState::Unused) {
            issue_generation(slot.index());
        }
    }
}

/// Standard ARM self-modifying-code sequence (clean D-cache, invalidate
/// I-cache, before anything executes what was just written) - the
/// invalidate half is one call for the whole address space
/// (`ic ialluis`, done once by the caller after every region is cleaned),
/// but `dc cvau` only cleans a single cache line (64 bytes on cortex-a72 -
/// not queried from `CTR_EL0`, just assumed, same as the rest of this
/// project's QEMU-shaped conventions) at a time, so a range bigger than
/// that needs one call per line to actually be correct. The version this
/// replaced called `dc cvau` exactly once regardless of region size - not
/// wrong on QEMU (TCG doesn't model real cache incoherency, so this has
/// never actually been exercised against hardware that would notice), but
/// an unverified simplification that stopped being safe to carry forward
/// once task 0's code could be bigger than one cache line.
/// The full freshly-written-code sequence for one region: clean the
/// D-cache over the range, then invalidate the I-cache, barriered -
/// what `init` does inline for the boot-loaded programs, packaged for
/// the runtime paths (`spawn`, `install_task`) that write code after
/// boot.
pub(crate) fn flush_new_code(base: u64, size: u64) {
    if size == 0 {
        return;
    }
    clean_dcache_range(base, size);
    unsafe {
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack));
    }
}

fn clean_dcache_range(addr: u64, len: u64) {
    const CACHE_LINE: u64 = 64;
    let mut offset = 0;
    while offset < len {
        unsafe {
            asm!("dc cvau, {addr}", addr = in(reg) addr + offset, options(nostack));
        }
        offset += CACHE_LINE;
    }
}

/// The idle loop's initial registers: `el0_idle_template` copied into
/// `IDLE_REGION` by [`init`], a stack the loop never uses at the region's
/// top, EL0t with interrupts unmasked. Slot 1's first context, and since
/// multi-core step 4(b) what each secondary core enters its idle loop
/// from (`smp.rs`, through [`enter_frame`]): every core runs the same two
/// instructions from the same page.
pub(crate) fn idle_context() -> Context {
    let idle_addr = IDLE_REGION.get() as u64;
    Context {
        gpr: [0; 31],
        sp_el0: idle_addr + IDLE_REGION_SIZE as u64,
        elr_el1: idle_addr,
        spsr_el1: 0,
        ..Context::zeroed()
    }
}

/// `SCTLR_EL1.nTWE` and `nTWI` (bits 18 and 16: the "n" means trapping is
/// DISABLED), so EL0's `wfe` and `wfi` do not trap to EL1: the idle loop
/// is a `wfe`, and before this was set it faulted on the first real
/// hardware boot (the module doc). `SCTLR_EL1` is per core, so a secondary
/// sets it for itself before its first `eret` into EL0.
pub(crate) fn allow_el0_wfe() {
    unsafe {
        asm!(
            "mrs {tmp}, sctlr_el1",
            "orr {tmp}, {tmp}, {bits}",
            "msr sctlr_el1, {tmp}",
            "isb",
            tmp = out(reg) _,
            bits = in(reg) (1u64 << 18) | (1u64 << 16),
            options(nostack),
        );
    }
}

/// Drops from EL1 into task 0. Never returns to its caller: the only way
/// back to EL1 is a trap (syscall, fault, or the timer tick), handled
/// entirely through `exceptions.rs`'s vector table from here on; every
/// subsequent switch happens inside the tick's IRQ trampoline, not here.
///
/// # Safety
/// Must be called after [`init`].
pub unsafe fn start() -> ! {
    // The boot-time install already left task 0's view active
    // (mmu::install_identity_map's switch half switches to the current
    // task's view, and CURRENT starts at 0) - activated again here for
    // explicitness, so this function's contract doesn't silently depend on
    // that ordering.
    crate::mmu::activate_task(TaskIndex::FIRST);
    // Through the one entry into any task (`enter_frame`), so task 0
    // starts with every register its Context holds (x0-x30 included,
    // which the eret this replaced never loaded, leaving the kernel's
    // leftovers in them). Multi-core step 3, decision 3.
    unsafe { enter_frame(*TASKS[TaskIndex::FIRST.index()].get()) }
}

/// The one entry into a task from this core: `ctx` laid out as a frame on
/// this stack, `sp` moved to it, and `exceptions.rs`'s `resume_frame`,
/// the trampolines' own restore-and-eret tail, so a task entered here and
/// a task resumed after a tick are restored by the same instructions.
/// Task 0 at boot and each secondary core's idle loop (`smp.rs`) enter
/// through it; nothing else spells an eret into a task.
///
/// # Safety
/// `ctx` must be a task's valid initial or saved registers for the view
/// this core's `TTBR0` points at. Never returns.
pub(crate) unsafe fn enter_frame(ctx: Context) -> ! {
    #[repr(C, align(16))]
    struct Frame(Context);
    let frame = Frame(ctx);
    unsafe {
        asm!(
            "mov sp, {frame}",
            "b {resume}",
            frame = in(reg) &raw const frame as u64,
            resume = sym resume_frame,
            options(noreturn),
        );
    }
}

unsafe extern "C" {
    /// `exceptions.rs`'s restore-and-eret tail: a full `Context` at `sp`.
    fn resume_frame();
}

/// **The tick's jobs, decided for multi-core (step 3, decision 2 of
/// `docs/roadmap/roadmap-smp.md`, 2026-10-10):** besides switching, this
/// tick counts (`exceptions::TICKS`), reads the keyboard ahead for its
/// owner, drives the supervisor's progress and ping checks, and ends
/// timed waits. When step 4 arms a timer on every core, the BOOT core's
/// tick keeps all four jobs, and a secondary core's tick only switches the
/// tasks on that core and ends the timed waits of those tasks; the
/// supervisor watches a server by its state wherever it runs, not by whose
/// tick saw it. One owner per job, so none is done twice and none is
/// missed when a core idles.
///
/// The entire scheduler: first, give every `Blocked` task a chance to
/// wake (see the wake-check below); then save whatever the tick just
/// interrupted into its task's slot, and load the next *runnable* task's
/// saved state into `frame` in its place. `exceptions.rs`'s trampoline
/// does the rest: it doesn't know or need to know a switch happened, it
/// just restores from `frame` and `eret`s, same as if nothing here had
/// touched it.
///
/// **Wake-check:** for every task currently `Blocked(reason)`, evaluate
/// `reason` (`WaitReason::poll`) - if it's satisfied, stash the resulting
/// value into that task's *saved* `Context.gpr[0]` (its `x0`) and mark it
/// `Runnable`. When that task is later switched to (here or on a future
/// tick), it resumes exactly where its blocking syscall left off, with
/// `x0` already holding the value - indistinguishable, from the task's
/// own point of view, from the syscall having simply returned it. This
/// is the only place a blocked task's wait condition is ever checked -
/// worst-case wake latency is one tick period (`timer::TICK_INTERVAL_MS`),
/// the same bound this kernel's keyboard input has always had, blocking
/// or not.
///
/// **Keyboard input is routed to exactly one task a terminal, [`INPUT_OWNERS`],
/// not to "whichever blocked task this loop reaches first" - a real bug,
/// not a hypothetical.** `poll_keyboard_byte` (what `WaitReason::Keyboard`
/// polls) destructively consumes a byte the instant *any* caller asks for
/// one - it has no notion of which task "should" get it. Polling it once
/// per blocked task, in index order, meant a single keystroke went to
/// whichever task happened to still be `Blocked(Keyboard)` at that exact
/// tick, which flips from tick to tick as tasks trade being blocked and
/// running - confirmed by testing (`exec`ing a second interactive shell
/// and watching keystrokes arrive split, letter by letter, between the
/// two). Refusing every non-owner at the poll itself fixes this without
/// needing any buffering of its own (`poll_keyboard_byte` takes the
/// reader it polls for and answers `None` for anyone but the owner,
/// reading nothing): an unconsumed byte simply stays queued in the
/// console/xHCI driver's own hardware buffer until the owner task's own
/// wait, or its own read syscall, is what asks. This loop used to skip
/// non-owners on its own; that gate moved into the poll so the two read
/// syscalls could not miss it. A task other than the owner that blocks on
/// `Keyboard` just stays blocked until ownership reaches it (an `FG`
/// naming it, or the revert on the owner's death; see
/// `INPUT_OWNERS`) - honest, not silently
/// wrong, and it's what makes `exec`ing a second program that reads
/// input behave like a real background task rather than a second
/// terminal racing the first for every keystroke.
///
/// # Safety
/// `frame` must be the live trap frame of the exception currently being
/// handled (true when called from `exceptions.rs`'s `rust_irq_handler`,
/// its only caller).
pub unsafe fn on_tick(frame: *mut Context) {
    let frame = unsafe { &mut *frame };
    let current = current_index();

    for task in TaskIndex::all() {
        let i = task.index();
        let TaskState::Blocked(reason) = (unsafe { *STATES[i].get() }) else { continue };
        if let Some(value) = reason.poll(i) {
            unsafe { (*TASKS[i].get()).gpr[0] = value };
            unsafe { *STATES[i].get() = TaskState::Runnable };
        }
    }

    // Ctrl+C from a foreground child that is not blocked in a read (a compute
    // loop - the wake-check loop above polls the keyboard only for a child
    // blocked *on* it, or in a wait that reads ahead). Read ahead for the
    // keyboard owner, whoever the tick interrupted; `interrupt_key_check` inside the read
    // marks a Ctrl+C for the kill below. Every other byte is type-ahead the
    // owner wasn't reading, and is kept for its next read (`read_keyboard_ahead`'s
    // queue, 2026-10-07; until then it was dropped, cutting a key's escape
    // sequence in two). For the owner, not only when it is `current`: an owner
    // preempted at this tick reads at the same rate as a running one (the
    // review of #232). The boot shell is exempt, as before: its type-ahead
    // waits on the devices for its own read.
    // The console alone: its keys come from the devices, read here. A
    // second terminal's keys are judged as they are written into it.
    let owner = input_owner(0);
    if owner != terminal_root(0) {
        crate::syscall::read_keyboard_ahead(owner);
    }

    // Honor a Ctrl+C kill (marked by `interrupt_key_check` from either poll
    // site): tear the foreground child down - the `KILL` syscall's teardown,
    // split on whether the victim is the interrupted (current) task, exactly
    // like the supervised-server restart below but without a restart. Its death
    // reverts the keyboard to the shell that ran it, whose `WAIT` wakes with
    // `TASK_KILLED_STATUS`.
    // One mark a terminal. A kill of the current task switches away and
    // returns: a later terminal's mark stays set for the next tick.
    for pending_kill in &PENDING_KILLS {
        let marked = pending_kill.swap(0, Ordering::Relaxed);
        let pending = marked & !PENDING_KILL_BY_QUIT;
        // Only a spawnable slot (>= FIRST_SPAWNABLE) may be terminated - the same
        // protected set KILL/EXIT/FG enforce (never the shell, idle, or a
        // supervised server). FG refuses to foreground any slot from 1 up to
        // FIRST_SPAWNABLE, so a real keyboard owner other than the boot shell
        // is always in range; this guard is the belt-and-braces backstop.
        // Range, the protected bound, liveness, AND the same occupant: a
        // foreground program that exited between the mark and this tick is a
        // Zombie whose status the parent may already have collected (not live,
        // so skipped), and a slot reaped and re-spawned in that window holds a
        // different generation than the mark (not the same occupant, so
        // skipped). Tearing either down would kill a task that was never
        // interrupted.
        // 0 ("nothing pending") names slot 0 and no generation, so it fails
        // is_spawnable and occupant_is alike; no separate guard is needed.
        let victim = live_occupant(pending).filter(|v| v.is_spawnable());
        if let Some(victim_slot) = victim {
            let key = if marked & PENDING_KILL_BY_QUIT != 0 { "Ctrl+\\" } else { "Ctrl+C" };
            crate::console::println!("Ouroboros kernel: {key} - foreground task {} terminated", victim_slot.index());
            if victim_slot == current {
                unsafe { kill_current_and_switch(frame) };
                unsafe { crate::mmu::rebuild_with_el0_regions(el0_regions()) };
                return;
            }
            // A victim running on a secondary is ended there (kill_task), at
            // that core's next entry: the kick's, or at the latest its tick's.
            if let Ended::OnCore(core) = kill_task(victim_slot) {
                crate::console::println!("Ouroboros kernel: task {} is running on core {core}, which ends it", victim_slot.index());
            }
            unsafe { crate::mmu::rebuild_with_el0_regions(el0_regions()) };
        }
    }

    // Heartbeat: catch a supervised server (fsd/cond) wedged in a loop -
    // it never returns to a Blocked state and never faults, so the crash
    // path can't see it. A healthy server is observed Blocked (idle in
    // recv, or in a sub-call) or comes back to its `MSG_RECV`, which clears
    // the count (`supervisor::note_progress`), or, for netd, to `NET_WAIT`
    // after a pass that took a frame or a message
    // (`supervisor::note_pass`): a busy one may never be SEEN blocked,
    // since a tick fired during its syscall lands as it returns to EL0. A
    // wedged one stays Runnable and never reaches its receive. On a wedge,
    // restart it on the exact teardown path the fault handler uses.
    for server in TaskIndex::all() {
        let slot = server.index();
        if !crate::supervisor::is_supervised(slot) {
            continue;
        }
        let blocked = matches!(unsafe { *STATES[slot].get() }, TaskState::Blocked(_));

        // Passive heartbeat: a server observed `Runnable` at every tick with
        // no receive or ack between is a non-faulting loop wedge.
        let runnable_wedge = crate::supervisor::heartbeat(slot, blocked);

        // Active ping: catches the failure the passive heartbeat can't - a
        // server stuck `Blocked` forever (deadlocked mid-request), which
        // looks identical to a healthy idle server from the outside. Poke a
        // blocked server, and declare it wedged if a prior poke went
        // unacked past the timeout. The ping rides the ordinary message
        // machinery (sender KERNEL_SENDER); the server's reply, addressed
        // back to that sentinel, is the ack (see supervisor.rs / the
        // MSG_SEND syscall arm). Injecting into a server idle in its main
        // recv wakes it (direct delivery); into one stuck mid-sub-call it
        // just queues, unseen - which is the deadlock we want to catch.
        let blocked_wedge = match crate::supervisor::poll_ping(slot, blocked) {
            crate::supervisor::PingAction::Inject => {
                let mut ping = [0u8; syscall_abi::FS_REQ_PAYLOAD as usize];
                ping[..8].copy_from_slice(&syscall_abi::SYSOP_PING.to_le_bytes());
                let _ = send_message(syscall_abi::KERNEL_SENDER as usize, slot, &ping, syscall_abi::KERNEL_SENDER);
                false
            }
            crate::supervisor::PingAction::Wedged => true,
            crate::supervisor::PingAction::None => false,
        };

        if runnable_wedge || blocked_wedge {
            let why = if blocked_wedge { "unresponsive (ping timeout)" } else { "no progress (runnable)" };
            crate::console::println!("Ouroboros kernel: server slot {slot} wedged - {why} - restarting");
            // WHAT IT WAS BLOCKED ON, which "unresponsive" alone does not say:
            // the difference between a server waiting on a reply from another
            // server, on a task's exit, and on input decides where to look.
            // Added for an intermittent netd wedge (docs/roadmap/roadmap-user-keys.md,
            // step 4's results), whose report named no cause.
            // SAFETY: IRQs masked for the whole tick, single core.
            match unsafe { *STATES[slot].get() } {
                TaskState::Blocked(WaitReason::Message { from, .. }) => {
                    crate::console::println!("Ouroboros kernel:   it was blocked receiving (from {from:?})");
                    // And the task it waits on: a partner that is itself
                    // waiting, and on whom, is the other half of a deadlock.
                    if let Some(f) = from {
                        if f < STATES.len() {
                            // SAFETY: as above.
                            let (state, queued) = unsafe { (*STATES[f].get(), (*MAILBOXES[f].get()).len()) };
                            match state {
                                TaskState::Blocked(WaitReason::Message { from: ff, .. }) => crate::console::println!(
                                    "Ouroboros kernel:   task {f} is blocked receiving (from {ff:?}), {queued} queued"
                                ),
                                TaskState::Blocked(_) => crate::console::println!("Ouroboros kernel:   task {f} is blocked (not on a message), {queued} queued"),
                                TaskState::Runnable => crate::console::println!("Ouroboros kernel:   task {f} is runnable, {queued} queued"),
                                _ => crate::console::println!("Ouroboros kernel:   task {f} is neither runnable nor blocked"),
                            }
                        }
                    }
                }
                TaskState::Blocked(WaitReason::TaskExit(t)) => {
                    crate::console::println!("Ouroboros kernel:   it was blocked waiting for task {t} to exit")
                }
                TaskState::Blocked(WaitReason::NetInput { deadline }) => {
                    crate::console::println!("Ouroboros kernel:   it was blocked on network input (deadline {deadline})")
                }
                TaskState::Blocked(WaitReason::Keyboard | WaitReason::KeyWait { .. }) => {
                    crate::console::println!("Ouroboros kernel:   it was blocked on the keyboard")
                }
                _ => {}
            }
            if server == current {
                // The wedged server is the interrupted task: discard its
                // frame and switch away, exactly like the fault handler.
                unsafe { kill_current_and_switch(frame) };
                crate::supervisor::restart(slot);
                // SAFETY: IRQs masked for the whole tick, single core -
                // same contract the fault handler's rebuild relies on.
                unsafe { crate::mmu::rebuild_with_el0_regions(el0_regions()) };
                return;
            }
            // Not the current task: tear it down in place, leave `current`
            // running, and fall through to the ordinary round-robin.
            // A server is pinned to the boot core (may_run_here), so one that
            // is not this tick's current runs nowhere and ends here; a server
            // found running elsewhere is the pin broken, and restarting it
            // into a slot that is still occupied would run two copies.
            if kill_task(server) != Ended::Now {
                crate::console::println_force!(
                    "Ouroboros kernel: server slot {slot} found running on another core; servers are pinned to the boot core"
                );
                crate::lock::halt_kernel();
                crate::power::halt();
            }
            crate::supervisor::restart(slot);
            unsafe { crate::mmu::rebuild_with_el0_regions(el0_regions()) };
        }
    }

    let next = next_at_tick(current);
    if next == current {
        // The round's pick is the task already running (the only one
        // runnable, or its turn again): stay put rather than pointlessly
        // saving and reloading the same context.
        return;
    }
    save_frame(current, frame);
    switch_to(frame, next);
}

/// Called from `rust_irq_handler` on a NIC receive interrupt: wakes the
/// task blocked in [`WaitReason::NetInput`] (the network server) and
/// switches to it immediately, so a delivered frame is handled without
/// waiting for the next tick. This is the latency win of IRQ-driven receive
/// over the tick-poll - which stays in place as a fallback, so a missed IRQ
/// degrades to at worst one tick of delay, never a lost frame (`on_tick`'s
/// wake-check still evaluates `NetInput`'s `net_has_frame()` condition).
///
/// A NIC interrupt means a frame was received, and nothing else: that is
/// what an arm of `nic::Nic` promises by reporting an INTID (`nic.rs`'s
/// module doc), and an arm that cannot promise it reports none. So this
/// wakes the `NetInput` waiter unconditionally rather than re-polling.
/// (virtio-net keeps the promise by suppressing transmit completions at the
/// device: `virtio_net::init` sets the TX ring's NO_INTERRUPT flag, so the
/// one line only ever fires for receive.) If no task is blocked on `NetInput` (the server is
/// already running, or none exists), it does nothing and resumes the
/// interrupted task; the frame stays queued for the server's own next poll.
///
/// The frame-overwrite contract is identical to [`on_tick`]'s: `frame` is
/// the interrupted task's live context, saved here and replaced with the
/// woken task's, so the trampoline's blind restore resumes the server.
///
/// # Safety
/// `frame` must be the live IRQ trap frame (the slots-5/9 trampoline's
/// contract), same as [`on_tick`].
pub unsafe fn on_net_irq(frame: *mut Context) {
    let frame = unsafe { &mut *frame };
    let current = current_index();
    for slot in TaskIndex::all() {
        let i = slot.index();
        if let TaskState::Blocked(WaitReason::NetInput { .. }) = unsafe { *STATES[i].get() } {
            // NET_WAIT's return value is ignored (the server drains its
            // sources itself), matching `NetInput`'s `poll` Some(0).
            unsafe { (*TASKS[i].get()).gpr[0] = 0 };
            unsafe { *STATES[i].get() = TaskState::Runnable };
            if slot != current {
                save_frame(current, frame);
                switch_to(frame, slot);
            }
            // Only one task ever blocks on NetInput (the network server).
            return;
        }
    }
}
