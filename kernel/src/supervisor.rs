//! Server supervision - the general version of what used to be fsd-only
//! crash recovery (MINIX's reincarnation server / Helix's self-heal,
//! minimal edition). A registry of supervised userland servers (the
//! filesystem server in slot 2 and the console server in slot 3 today),
//! each with its raw ELF image kept from boot so a dead one can be
//! restarted without a filesystem to reload it from - which matters,
//! since one of the servers *is* the filesystem.
//!
//! Three things restart a supervised server, all reusing the same reload:
//! - **A crash.** `exceptions.rs`'s EL0-fault handler, on a fault in a
//!   supervised slot, tears the task down and calls [`restart`].
//! - **A *runnable* wedge.** A server stuck in an infinite loop never
//!   faults, so the crash path never fires. The passive [`heartbeat`],
//!   driven by `tasks::on_tick` every tick, catches it: a healthy server
//!   (idle in `msg_recv`, or briefly busy) keeps returning to a `Blocked`
//!   state; a wedged one stays `Runnable`. Continuously `Runnable` for
//!   [`WEDGE_TICKS`] ⇒ wedged ⇒ restart.
//! - **A *blocked* wedge (the active ping).** A server stuck `Blocked`
//!   forever (deadlocked mid-request, waiting on a reply that never comes)
//!   is invisible to both paths above: it never faults, and it never goes
//!   `Runnable`, so a healthy idle server and a deadlocked one look
//!   identical from the outside. The only way to tell them apart is to
//!   *poke* it. [`poll_ping`], also driven by `on_tick`, does: it has the
//!   caller inject a `SYSOP_PING` message (sender [`KERNEL_SENDER`]) into a
//!   server that's been sitting `Blocked`. A server idle in its main
//!   `msg_recv` is woken by direct delivery and replies; that reply, a
//!   `MSG_REPLY` to the handle `SENDER_CALL` gives for the ping
//!   (`KERNEL_SENDER`), is taken by the `MSG_REPLY` syscall arm as the ack
//!   ([`note_ack`]; a `MSG_SEND` to it was the ack until 2026-10-09 and is
//!   now refused). A server stuck mid-sub-call
//!   does *not* get woken (the ping just queues, unseen) - so an
//!   outstanding ping older than [`PING_TIMEOUT`] ⇒ wedged ⇒ restart.
//!
//!   **A caller relies on when the ping is not sent:** netd's boot-time
//!   load (`LoadBudget` in its `main.rs`) sleeps 40 ms at a time for up to
//!   2 s and reads no mailbox meanwhile. It is never pinged only because
//!   `tasks::on_tick` wakes a sleeper before this poll in the same tick,
//!   so the poll sees it `Runnable` and starts its count again. Reordering
//!   `on_tick`, or waking sleepers on another core's tick, changes that:
//!   change netd's load with it.
//!
//! Both detectors are driven by the tick, and by ONE tick: multi-core step
//! 3 (decision 2, `docs/roadmap/roadmap-smp.md`) keeps them on the boot
//! core's tick when every core has one, reading a server's state wherever
//! it runs; a secondary's tick switches and ends timed waits, nothing here.
//!
//! Why a ping and not just more state-reading: the runnable-wedge detector
//! is passive (it reads task state, no server cooperation), but a
//! blocked-forever server can't be distinguished from a healthy idle one
//! without a response, so the active ping is the only tool for it. It
//! needs *no server changes* regardless - a server replies to any unknown
//! op, and that reply is the ack, provided it replies the one way a call is
//! answered (`MSG_REPLY` to `SENDER_CALL`'s handle), as every server does
//! since 2026-10-09. `tasks::fail_calls_to` already rescues
//! callers of a server that *dies*; the ping is what catches a server that
//! wedges *without* dying while some caller waits on it. On this
//! single-user, fast-request system a healthy server acks within a tick or
//! two, far inside [`PING_TIMEOUT`], so a genuine deadlock is caught while
//! a healthy idle server never trips.
//!
//! [`KERNEL_SENDER`]: syscall_abi::KERNEL_SENDER

use crate::console;
use crate::synccell::SyncCell;
use crate::loader;
use crate::tasks;

/// The bytes kept for every supervised server's image together: one arena,
/// each image taking its own size of it, so the supervised servers can be
/// restarted as long as their images **sum** to this.
///
/// Until 2026-11-16 each server had a fixed slot of `IMG_CAP` (192 KB). fsd
/// passed it twice: 128 KB to 137 KB (fixed by raising the cap, the
/// review-and-split postmortem), then 192 KB to 197 KB, unnoticed on every
/// boot of the Pi since at least `7512000f`, while cond's slot held 14 KB.
/// An image that does not fit is not a boot failure, only a warning that
/// scrolls past, so `scripts/check-supervised-images.py` holds the built
/// images against this at the end of every `make esp`: a server that could
/// not be restarted cannot be staged. It reads this line, so keep its shape.
///
/// The same 768 KB of kernel `.bss` the four fixed slots took, against
/// 550 KB of images on 2026-12-18 (fsd 208, netd 180, sshd 111, accountd
/// 35, cond 14), read by `make esp`'s check.
const IMAGE_ARENA: usize = 768 * 1024;

/// How many servers can be supervised at once. **Exactly saturated today** by
/// fsd/cond/netd/accountd/sshd, so a SIXTH server needs this raised. An entry
/// costs only its bookkeeping now; its image's bytes come from
/// [`IMAGE_ARENA`], so this is a count, not a memory trade.
///
/// [`register`] reports a full registry distinctly from an image that does
/// not fit, because with no slack left the next server to move out of the
/// kernel is the one that hits this, and a warning blaming the arena would
/// send its reader to measure images that were never the problem.
const MAX_SUPERVISED: usize = 5;

/// Per-boot restart cap per server (covers crashes *and* wedges together):
/// a server that fails on its own startup would otherwise restart forever.
/// Past this the kernel gives up on that slot - it stays `Unused` (a dead
/// FS server degrades exactly like a missing FSD.BIN), or, for a wedge
/// past the cap, is simply left looping (its CPU share wasted, honestly).
const MAX_RESTARTS: u32 = 3;

/// Consecutive ticks a supervised server may be observed `Runnable` before
/// the heartbeat declares it wedged. At `timer::TICK_INTERVAL_MS` (20ms)
/// this is ~2.5s - safely above any real request (servers return to
/// `Blocked(recv)` in far less than one tick), while still recovering a
/// genuine wedge promptly. Tunable. A busy server may never be SEEN
/// blocked, though (the tick lands when it returns to EL0), so reaching
/// `msg_recv` also resets the count ([`note_progress`]), and so does
/// `netd` reaching `NET_WAIT`, its loop's one wait, after a pass that
/// took a frame or a message ([`note_pass`]).
const WEDGE_TICKS: u32 = 128;

/// How often (in ticks) the active ping pokes a server that's been sitting
/// `Blocked` - about once a second at the 20ms tick. A healthy idle server
/// is woken, acks, and goes back to `Blocked`; this is just the poke
/// cadence, not the failure threshold. `fsd`'s copy of the boot log
/// (`programs/servers/fsd/src/logcopy.rs`) leans on it: an idle `fsd` is
/// woken by nothing else, so a longer interval leaves the disk's copy that
/// much further behind the ring.
const PING_INTERVAL: u32 = 64;

/// How long (in ticks) an injected ping may go unacked before the server is
/// declared wedged. Far above a healthy ack's round trip (a woken server
/// acks within a tick or two), so a genuine `Blocked`-deadlock is caught
/// while a healthy idle server never trips.
const PING_TIMEOUT: u32 = 8;

/// [`poll_ping`]'s verdict for one supervised server this tick.
pub enum PingAction {
    /// Nothing to do - the server is making progress, or a ping is
    /// outstanding but not yet timed out, or it isn't yet time to ping.
    None,
    /// Inject a fresh ping into this server's mailbox (the caller does the
    /// actual `tasks::send_message`, since the send machinery lives there).
    Inject,
    /// An outstanding ping went unacked past [`PING_TIMEOUT`] - the server
    /// is wedged while `Blocked`. Restart it on the same teardown path the
    /// Runnable-wedge and fault handler use.
    Wedged,
}

struct Entry {
    /// The task slot this server runs in once registered; `None` = free.
    slot: Option<usize>,
    /// Where this server's image starts in [`Registry::arena`], and its
    /// length.
    image_at: usize,
    image_len: usize,
    /// Crash + wedge restarts so far this boot, vs [`MAX_RESTARTS`].
    restarts: u32,
    /// Heartbeat: consecutive ticks observed `Runnable`, reset on any
    /// `Blocked` state, on a restart, and when the server reaches its
    /// receive or acks ([`note_progress`], [`note_ack`]).
    runnable_ticks: u32,
    /// Active ping: whether a ping is currently awaiting an ack.
    ping_outstanding: bool,
    /// Ticks the outstanding ping has waited (only meaningful while
    /// `ping_outstanding`); vs [`PING_TIMEOUT`].
    ping_wait: u32,
    /// Ticks the server has sat `Blocked` with no ping outstanding; vs
    /// [`PING_INTERVAL`], the poke cadence.
    idle_ticks: u32,
    /// Input taken since the server's last `NET_WAIT`, a frame off the
    /// NIC or a message out of its mailbox ([`note_input`]): what makes
    /// that wait the end of a pass that did something, for [`note_pass`].
    took_input: bool,
}

impl Entry {
    const fn empty() -> Self {
        Entry {
            slot: None,
            image_at: 0,
            image_len: 0,
            restarts: 0,
            runnable_ticks: 0,
            ping_outstanding: false,
            ping_wait: 0,
            idle_ticks: 0,
            took_input: false,
        }
    }

    /// Clears all liveness state (heartbeat + ping) - a fresh server owes
    /// nothing yet. Called on register and on every restart.
    fn reset_liveness(&mut self) {
        self.runnable_ticks = 0;
        self.ping_outstanding = false;
        self.ping_wait = 0;
        self.idle_ticks = 0;
        self.took_input = false;
    }
}

/// The supervised servers and the one arena their images are kept in.
struct Registry {
    entries: [Entry; MAX_SUPERVISED],
    arena: Arena,
    /// Bytes of `arena` handed out, from its start; never given back, since
    /// a slot is registered once a boot ([`Registered::SlotTaken`]).
    used: usize,
}

/// The arena's bytes, aligned so that an offset that is a multiple of 16 is
/// an address that is one: a `[u8; N]` alone has alignment 1, and a field of
/// it may land anywhere in [`Registry`].
#[repr(C, align(16))]
struct Arena([u8; IMAGE_ARENA]);

static REGISTRY: SyncCell<Registry> = SyncCell::new(Registry {
    entries: [const { Entry::empty() }; MAX_SUPERVISED],
    arena: Arena([0; IMAGE_ARENA]),
    used: 0,
});

/// Stash `slot`'s ELF image and mark it supervised. Called once per server
/// by `loader.rs` during boot services (`load_fsd`, `load_cond`, `load_netd`,
/// `load_accountd`). Returns whether the image was kept; one that was not
/// just means that server won't be restartable this boot, not a boot
/// failure.
pub fn register(slot: usize, image: &[u8]) -> Registered {
    if image.is_empty() {
        return Registered::Empty;
    }
    let reg = unsafe { &mut *REGISTRY.get() };
    if reg.entries.iter().any(|e| e.slot == Some(slot)) {
        return Registered::SlotTaken;
    }
    let Some(idx) = reg.entries.iter().position(|e| e.slot.is_none()) else {
        return Registered::RegistryFull;
    };
    // Each image at the next 16-byte boundary ([`Arena`] makes that an
    // address), and nothing taken or written unless it fits.
    let at = reg.used.next_multiple_of(16);
    if at > IMAGE_ARENA || image.len() > IMAGE_ARENA - at {
        return Registered::ImageTooLarge;
    }
    reg.used = at + image.len();
    let e = &mut reg.entries[idx];
    e.slot = Some(slot);
    e.image_at = at;
    reg.arena.0[at..at + image.len()].copy_from_slice(image);
    e.image_len = image.len();
    e.restarts = 0;
    e.reset_liveness();
    Registered::Ok
}

/// The outcome of [`register`]. Two failures that used to be one `false`: the
/// image not fitting what is left of [`IMAGE_ARENA`], and the registry being
/// full. They call for different fixes - raise the arena, or raise a slot
/// count - and
/// collapsing them meant the boot warning could name the wrong one, sending
/// whoever reads it to measure a binary that was never too big.
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Registered {
    Ok,
    /// The image is larger than what is left of [`IMAGE_ARENA`].
    ImageTooLarge,
    /// The image is empty (the loader refuses an empty file before this).
    Empty,
    /// The slot was registered already this boot; its first image stands.
    SlotTaken,
    /// All [`MAX_SUPERVISED`] entries are taken - raise it.
    RegistryFull,
}

impl Registered {
    /// Why registration failed, for the loader's boot warning - or `None` on
    /// success.
    pub fn why(self) -> Option<&'static str> {
        match self {
            Registered::Ok => None,
            Registered::ImageTooLarge => {
                Some("image too large to keep for crash recovery (not enough room left in the supervisor's IMAGE_ARENA)")
            }
            Registered::Empty => Some("image empty, nothing to keep for crash recovery"),
            Registered::SlotTaken => Some("already registered this boot, its first image kept"),
            Registered::RegistryFull => {
                Some("the supervision registry is full (raise MAX_SUPERVISED)")
            }
        }
    }
}

/// Whether `slot` is a supervised server - the generic replacement for the
/// fault handler's old `if current == FSD_TASK` check.
pub fn is_supervised(slot: usize) -> bool {
    let reg = unsafe { &*REGISTRY.get() };
    reg.entries.iter().any(|e| e.slot == Some(slot))
}

/// Restart the server in `slot` from its kept image (the generalized
/// `restart_fsd`). Reparses and reloads the image into a fresh region and
/// installs a fresh task into the same slot; the **caller** has already
/// torn the dead task down (freed its region, failed its callers) and does
/// the mmu rebuild that makes the fresh region EL0-accessible. A per-slot
/// cap guards crash/wedge loops. Safe to call whether the dead task was
/// the current one or not - it only touches this slot.
pub fn restart(slot: usize) {
    let Registry { entries, arena, .. } = unsafe { &mut *REGISTRY.get() };
    let Some(e) = entries.iter_mut().find(|e| e.slot == Some(slot)) else {
        return;
    };
    // The dead server's children go with it, whether or not a fresh one
    // comes up below (no kept image, past the cap): they answered to a
    // table that is gone. Before `install_task`, which gives the slot the
    // new generation this is found by the old one of.
    tasks::end_children_of_last_occupant(slot);
    if e.image_len == 0 {
        console::println!("Ouroboros kernel: no kept image for server slot {slot} - not restarting");
        return;
    }
    e.restarts += 1;
    let attempts = e.restarts;
    if attempts > MAX_RESTARTS {
        console::println!(
            "Ouroboros kernel: server slot {slot} failed more than {MAX_RESTARTS} times this boot - giving up"
        );
        return;
    }
    // Fresh server, fresh liveness (heartbeat + ping), and no cursor left
    // from the old one. Every caller has ended the old server first, a
    // crash or a wedge alike (`on_tick`'s wedge branch kills it, through
    // `end_task`), so its region is already back in the pool.
    e.reset_liveness();
    crate::fbdev::server_ended(slot as u64);
    let image = &arena.0[e.image_at..e.image_at + e.image_len];
    let (header, phdrs, region_size) = match loader::elf_region_size(image) {
        Ok(result) => result,
        Err(err) => {
            console::println!("Ouroboros kernel: kept image for slot {slot} refused by the loader ({err}) - not restarting");
            return;
        }
    };
    let Some(region_base) = tasks::allocate_runtime_region(region_size) else {
        console::println!("Ouroboros kernel: no free region for server slot {slot} - not restarting");
        return;
    };
    // SAFETY: `region_base` was just handed out by `allocate_runtime_region`,
    // fresh and at least `region_size` bytes - the same contract the fault
    // path's restart already relied on.
    let loaded = match unsafe {
        loader::populate_region(image, &header, phdrs.as_slice(), region_base, region_size)
    } {
        Ok(loaded) => loaded,
        Err(_) => {
            tasks::free_runtime_region(region_base, region_size);
            console::println!("Ouroboros kernel: kept image for slot {slot} failed to load - not restarting");
            return;
        }
    };
    let context = loaded.initial_context();
    tasks::install_task(slot, context, loaded.region());
    // The crash teardown cleared this slot's argv (the store `TASK_NAME`
    // reads), so re-apply the server's name - otherwise a restarted server
    // would go nameless in `ps`.
    if let Some(name) = tasks::server_name(slot) {
        tasks::set_name(slot, name);
    }
    console::println!("Ouroboros kernel: server slot {slot} restarted (attempt {attempts}/{MAX_RESTARTS})");
}

/// One heartbeat observation for a supervised server, called from
/// `on_tick`. `blocked` = the server is currently in *any* `Blocked` state
/// (idle in `msg_recv`, or waiting on a sub-call - both mean it's making
/// progress, not wedged). Returns `true` exactly once, when the server has
/// been observed `Runnable` at [`WEDGE_TICKS`] ticks in a row with no
/// receive or ack between them ([`note_progress`], [`note_ack`]) - the
/// wedge signal, on which the caller restarts it. A no-op for an
/// unregistered slot.
pub fn heartbeat(slot: usize, blocked: bool) -> bool {
    let reg = unsafe { &mut *REGISTRY.get() };
    let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) else {
        return false;
    };
    if blocked {
        e.runnable_ticks = 0;
        return false;
    }
    e.runnable_ticks = e.runnable_ticks.saturating_add(1);
    // Exactly `==` (not `>=`) so it fires once; a restart resets the
    // counter, and a give-up (past the cap) leaves it climbing past the
    // threshold so it never re-fires.
    e.runnable_ticks == WEDGE_TICKS
}

/// Record that `slot` acked a liveness ping - a supervised server replied
/// to a ping (its `MSG_REPLY` to [`KERNEL_SENDER`] is taken by the
/// `MSG_REPLY` syscall arm, which calls this). Clears the outstanding
/// ping so the poke cadence starts over. A no-op for an unregistered slot
/// or one with no ping outstanding - so a stray message to `KERNEL_SENDER`
/// from anyone, at any time, does nothing.
///
/// [`KERNEL_SENDER`]: syscall_abi::KERNEL_SENDER
pub fn note_ack(slot: usize) {
    let reg = unsafe { &mut *REGISTRY.get() };
    if let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) {
        // ALSO clears the PASSIVE counter, which makes this more than "the
        // ping was answered": it is "this server is alive", from the only
        // party that knows. A server may send it UNPROMPTED, and `netd` does
        // - see the wedge story below.
        //
        // Why that is needed: `poll_ping` only pings a *Blocked* server, so a
        // server that is legitimately busy for a long time is never asked, and
        // the passive `WEDGE_TICKS` arm judges it alone. That arm's premise -
        // "servers return to Blocked(recv) in far less than one tick" - was
        // true when a request meant a local disk read, and stopped being true
        // when remote mounts landed: `netd` busy-polls a non-blocking `recv`
        // for the whole of a TCP round trip, so a multi-chunk remote read
        // against a slow peer kept it `Runnable` past 2.56s and the supervisor
        // restarted it MID-READ. Traced 2026-09-03; see docs/ROADMAP.md
        // frontier item 3.
        //
        // A genuinely wedged server never reaches the line that sends this, so
        // the passive arm still catches the case it was written for. What it
        // stops doing is punishing a server for being busy.
        e.ping_outstanding = false;
        e.ping_wait = 0;
        e.idle_ticks = 0;
    }
    note_progress(slot);
}

/// Record that `slot` is back at its receive: the `MSG_RECV` arm calls
/// this on entry, before it takes or waits for a message. (`NET_WAIT`,
/// the receive at the top of `netd`'s loop, has its own rule:
/// [`note_pass`].) Clears the passive counter only: a server that calls its blocking
/// receive has finished its last request, and a server wedged in a loop
/// never gets there. `MSG_TRY_RECV` does not call it, since `netd` polls that from
/// inside its own long loops, where taking a message says nothing about
/// the loop.
///
/// Why: [`heartbeat`] samples task state at the tick, and the tick reaches
/// the CPU only at EL0 (the kernel runs with IRQs masked), so a tick that
/// fires while a server is inside a syscall, such as a disk read, is taken
/// when that server returns to EL0, `Runnable`. A server busy with a stream
/// of requests that each spend most of their time in the kernel is
/// therefore seen `Runnable` at every tick, and past [`WEDGE_TICKS`] was
/// restarted mid-stream: `cp` of a 758 KB file did that to `fsd` at about
/// 170 KB on 2026-10-05, each 2 KiB write within two ticks, the file left
/// short. What it does not cover: ONE request longer than `WEDGE_TICKS`
/// is still judged a wedge, as before. `netd`'s long loops send their own
/// acks for that ([`note_ack`]). A no-op for an unregistered slot.
pub fn note_progress(slot: usize) {
    let reg = unsafe { &mut *REGISTRY.get() };
    if let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) {
        e.runnable_ticks = 0;
    }
}

/// Record that `slot` took input: the `NET_RECV` arm calls this for every
/// frame it hands over, and the `MSG_TRY_RECV` arm for every message.
/// Changes no count; it marks the pass, so the server's next `NET_WAIT` is
/// progress ([`note_pass`]). A message counts as a frame does: a stream of
/// them with no frame (a `cpu` command's output, say) keeps `NET_WAIT`
/// returning at once just as a flood does (the branch's second review).
/// Marking is not progress, so a long loop that takes messages from inside
/// a pass (`netd`'s waits) gains nothing until the pass ends. A no-op for
/// an unregistered slot.
pub fn note_input(slot: usize) {
    let reg = unsafe { &mut *REGISTRY.get() };
    if let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) {
        e.took_input = true;
    }
}

/// Record that `slot` is back at `NET_WAIT`, the wait at the top of
/// `netd`'s loop: progress ([`note_progress`]) when the pass that ended
/// here took a frame or a message ([`note_input`]), and nothing
/// otherwise. Under a
/// flood `NET_WAIT` returns at once and `netd` is never seen `Blocked`,
/// so without this a server keeping up, pass after bounded pass, was
/// called wedged at [`WEDGE_TICKS`]: QEMU's `make test-net-flood` with
/// the note taken out, as `main`'s unbounded drain was on the Pi (boot
/// 42, 2026-11-17). Only a pass that took input counts, so a server
/// spinning through passes that take nothing (a wake that never clears)
/// is still restarted, as it was before (the branch's review). A no-op
/// for an unregistered slot.
pub fn note_pass(slot: usize) {
    let reg = unsafe { &mut *REGISTRY.get() };
    let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) else {
        return;
    };
    if core::mem::take(&mut e.took_input) {
        e.runnable_ticks = 0;
    }
}

/// One active-ping observation for a supervised server, called from
/// `on_tick` alongside [`heartbeat`]. `blocked` = the server is currently
/// in any `Blocked` state. The active ping catches the failure the passive
/// heartbeat can't: a server stuck `Blocked` forever (deadlocked
/// mid-request). Returns what the caller should do this tick - see
/// [`PingAction`]. A no-op ([`PingAction::None`]) for an unregistered slot.
///
/// The state machine, per supervised server:
/// - **Runnable** (making progress, or a Runnable-wedge the passive
///   heartbeat owns): reset all ping state; never ping a running server.
/// - **Blocked, ping outstanding**: count ticks; past [`PING_TIMEOUT`] with
///   no ack, it's wedged ([`PingAction::Wedged`], and reset since a restart
///   follows).
/// - **Blocked, no ping outstanding**: count idle ticks; every
///   [`PING_INTERVAL`], ask the caller to inject one
///   ([`PingAction::Inject`]) and mark it outstanding. One ping outstanding
///   at a time. Pings that pile up anyway (ROADMAP.md, "A long loop's
///   acks let pings pile up") take the kernel's own place in the mailbox
///   and then its shared ones, never a place kept for a client.
pub fn poll_ping(slot: usize, blocked: bool) -> PingAction {
    let reg = unsafe { &mut *REGISTRY.get() };
    let Some(e) = reg.entries.iter_mut().find(|e| e.slot == Some(slot)) else {
        return PingAction::None;
    };
    if !blocked {
        // A running server needs no ping; a Runnable *wedge* is the passive
        // heartbeat's job. Drop any half-finished ping cycle.
        e.ping_outstanding = false;
        e.ping_wait = 0;
        e.idle_ticks = 0;
        return PingAction::None;
    }
    if e.ping_outstanding {
        e.ping_wait = e.ping_wait.saturating_add(1);
        if e.ping_wait >= PING_TIMEOUT {
            e.reset_liveness();
            return PingAction::Wedged;
        }
        return PingAction::None;
    }
    e.idle_ticks = e.idle_ticks.saturating_add(1);
    if e.idle_ticks >= PING_INTERVAL {
        e.ping_outstanding = true;
        e.ping_wait = 0;
        e.idle_ticks = 0;
        return PingAction::Inject;
    }
    PingAction::None
}
