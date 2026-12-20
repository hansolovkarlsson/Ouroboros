//! **When netd's TCP client slots are freed**, and what a closed slot does with
//! a segment.
//!
//! `netd` runs one small TCP engine (`Wire`) in three tables: the `/net/tcp`
//! connections a client holds by number (`dial`, `serve`, `dialprobe`), the
//! remote-mount slots, and the held client sessions. Each pass of its event
//! loop drives every slot (`pump_dials`) and then asks [`reap`] whether the
//! slot stays, starts closing, or is freed. A segment for a slot `netd` has
//! closed is asked of [`on_closed_segment`]. A client's `close` on its `ctl`
//! is [`on_close`], and its `connect` or `announce` is allowed by
//! [`may_open`]; which port an `announce` may take is [`may_announce`].
//!
//! The rules, each one a line below:
//!
//! - **A slot whose persist timer runs is never freed here** ([`Life::persisting`]):
//!   the timer has bounds of its own, six unanswered probes or five minutes
//!   at 0 (the first review of #530). Released or orphaned too: its client
//!   wrote its answer and closed or exited, and a reader paused on it still
//!   gets the tail; so a peer holding its window at 0 holds the slot up to
//!   the cap, by design (the fourth review of #530 asked).
//! - **A slot with a request parked is never freed here.** It belongs to
//!   `service_remotes`, which must answer the blocked caller before the slot
//!   goes (the review of #149).
//! - **A listener is never idle.** It has no traffic of its own and stays until
//!   its client closes it.
//! - **An idle open connection is closed, not dropped**: [`Verdict::Close`]
//!   sets it `Closing`, and released unless a live task holds it, the next
//!   pass sends its FIN, and the pass after that frees it (the review of
//!   #152, the fifth review of #504).
//! - **Any other idle slot is freed**, unless a live task holds it
//!   ([`Life::held`]) and it is not [`empty`]: the backstop for a client that
//!   died, which a slot with an owner does not need. Freed under a silent
//!   client, a slot's number went to the next `clone` while the first client
//!   still held it (the second review of #504). An empty one goes anyway:
//!   kept, two sleeping programs held the whole table (the second review of
//!   #509), and the owner keeps another task from reaching the number's
//!   next one.
//! - **Past [`HELD_IDLE_TICKS`] of quiet any slot goes**, held or not, empty
//!   or not, by the rules above: a parked slot is kept, a listener is never
//!   idle, and an open connection is closed first and freed on a later
//!   pass. It is the backstop under a held slot with bytes unread, five
//!   minutes (the fourth review of #509). Quiet means no
//!   `data` read or write by the client and no segment from the peer, so a
//!   slot either keeps busy is not bounded by it (`docs/ROADMAP.md`).
//! - **A `Closed` slot is freed when nothing is owed on it**, which depends on
//!   the table ([`Reap`]). Where netd is the only user, once its receive buffer
//!   is read. Where a client holds the number, once that client has written
//!   `close`, or, for an accepted connection `listen` has not handed out yet,
//!   once its buffer is read (the first and third reviews of #504).
//! - **A `Closed` slot takes every segment on its 4-tuple** and changes nothing
//!   for it, except a bare SYN past everything the closed connection received,
//!   which is a new connection and is passed on (the fourth and fifth reviews
//!   of #504).
//! - **`close` on a connection with a FIN still to send lets it finish**; on
//!   anything else it frees the slot at once (the second and fourth reviews of
//!   #504).
//!
//! **A crate of its own since 2026-11-30**, moved out of `netd` with no change
//! in behaviour. Reviews two to five of #504 each found a defect in the round
//! before's repair, all in these lines, and `make test-net-dial` reaches only
//! some of their states. The tests below walk every state with every flag.
//!
//! **Who holds a slot** ([`Owner`], since 2026-12-01). A `/net/tcp` slot a
//! local program clones is that task's, by its packed identity
//! (`SENDER_TASK`): only it may use the slot ([`may_use`]), and once it is
//! gone the slot is closed as its own `close` would have closed it
//! ([`orphaned`]), whatever its state. Before, a `serve` that died while
//! listening held its slot for the boot (the review of #505), and a client
//! killed after its peer closed held its slot until the idle reap (the fifth
//! review of #504). A slot cloned through the export has no task here to
//! hold it ([`Owner::Export`]): the export's callers are told apart by
//! nothing, so those slots keep the idle reap as their only backstop
//! (`docs/ROADMAP.md`).

#![cfg_attr(not(test), no_std)]

/// Where a slot's connection stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Slot is unallocated.
    Free,
    /// Allocated by a `clone` read, not yet connected (no `connect` ctl yet).
    Idle,
    /// `connect` issued; the SYN is being (re)sent and the SYN-ACK awaited
    /// (active open, dial-out).
    Connecting,
    /// `announce <port>` issued (dial-in): this slot is a passive listener,
    /// accepting inbound connections on its port. It has no peer of its own;
    /// each accepted connection is a separate slot.
    Listening,
    /// A passively accepted inbound connection: a SYN arrived on a listener's
    /// port, the SYN-ACK went out, and the peer's final ACK is awaited.
    Accepting,
    /// Handshake complete; data flows.
    Established,
    /// `close` issued (or the peer FIN'd); our FIN is being sent, or we are
    /// draining. Buffered receive data is still readable until drained.
    Closing,
    /// Fully closed (peer refused, reset, or clean teardown done). A final
    /// `status` read reports this; when the slot is freed is [`reap`]'s.
    Closed,
}

impl State {
    /// Every state, in declaration order: what the tests walk.
    pub const ALL: [State; 8] = [
        State::Free,
        State::Idle,
        State::Connecting,
        State::Listening,
        State::Accepting,
        State::Established,
        State::Closing,
        State::Closed,
    ];

    /// The line a `status` read answers, newline included.
    pub fn status_line(self) -> &'static [u8] {
        match self {
            State::Free => b"Free\n",
            State::Idle => b"Idle\n",
            State::Connecting => b"Connecting\n",
            State::Listening => b"Listening\n",
            State::Accepting => b"Accepting\n",
            State::Established => b"Established\n",
            State::Closing => b"Closing\n",
            State::Closed => b"Closed\n",
        }
    }

    /// The line a `status` read answers for a slot, `cut` when what its
    /// client reads did not end with the peer's FIN: `Reset` for a `Closed`
    /// one, so a client tells a connection that ended from one that was cut
    /// off, and its own state's line otherwise. `netd` sets `cut` on every
    /// way into `Closed` but the peer's FIN (its RST, a give-up, the idle
    /// reap). Bytes the client wrote that the peer never acknowledged do not
    /// make a cut: a server that answers and closes without reading its
    /// request sent its whole answer (the second review of #528, after the
    /// first had counted them). A peer that ends with a RST after a whole
    /// answer reads `Reset` all the same: Linux sends one in place of a FIN
    /// when it closes with input unread, and so does a server that sets
    /// SO_LINGER to 0. Without the FIN nothing at this layer tells the two
    /// apart, so `Reset` says the end was not shown whole, not that bytes
    /// were lost (the third review of #528).
    /// Before, both read `Closed`, and `dial` ended a download a peer's RST
    /// cut short with exit 0 and a short file (the review of Pi net step
    /// 10b). A slot is only ever `Reset` once it is `Closed`: until then the
    /// bytes it holds are still to be read.
    pub fn status(self, cut: bool) -> &'static [u8] {
        if cut && self == State::Closed {
            b"Reset\n"
        } else {
            self.status_line()
        }
    }

    /// Whether a segment can belong to a slot in this state: one with a peer.
    /// A `Free` or `Idle` slot has no 4-tuple yet.
    pub fn has_peer(self) -> bool {
        !matches!(self, State::Free | State::Idle)
    }
}

/// When [`reap`] frees a `Closed` slot. A parameter of the pump, not a
/// default, so each table states which it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reap {
    /// Once its receive buffer is drained: the remote and session tables,
    /// whose only user is netd itself.
    WhenClosed,
    /// Once its client has written `close` ([`Life::released`]), or, when no
    /// client holds its number yet (an accepted connection `listen` has not
    /// handed out, [`Life::pending`]), once its buffer is empty: the
    /// `/net/tcp` table, whose slots a client holds by number. Freed on
    /// `Closed` alone, a slot could be cloned by the next client before the
    /// first wrote its `close`, which then shut the new connection (the
    /// review of #504).
    WhenReleased,
}

/// Who holds a `/net/tcp` slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    /// The local task that cloned it, by its packed identity (slot and
    /// generation, `SENDER_TASK`), never by its bare slot, which is reused.
    /// An accepted connection is its listener's owner's.
    Task(u64),
    /// Cloned through the export, by a caller on another machine, or a slot
    /// of the remote and session tables, which netd alone uses. No task here
    /// holds it.
    Export,
}

/// The kernel's word on who is alive, passed in so the rules run on the host,
/// as in `heldkeys`.
pub trait Tasks {
    /// Whether `task`, a packed task identity, is still that task and still
    /// running (not exited, not replaced in its slot).
    fn alive(&self, task: u64) -> bool;
}

/// Whether `caller` may use a slot `owner` holds: the same owner and nobody
/// else. A local task cannot reach a slot cloned through the export, nor the
/// export one a local task cloned. Refused, a client stale across a `netd`
/// restart, or one whose slot was freed under it, no longer reaches the
/// connection the slot's next owner made (`docs/ROADMAP.md`).
pub fn may_use(owner: Owner, caller: Owner) -> bool {
    owner == caller
}

/// How many `/net/tcp` slots one local task may hold at once through `clone`,
/// below the table's size (netd's `MAX_DIAL`, eight since SSH step 6) so
/// no one program can take them all. Since slots
/// a live owner holds are no longer reaped idle, a program that cloned every
/// slot and slept kept every other `dial`, `serve` and export caller out
/// until it exited (the review of #509). A listener's accepted connections
/// are not clones and are not counted here, so a `serve` can still fill the
/// table with them; what bounds those is the reap, [`empty`] slots at the
/// idle period and every other at [`HELD_IDLE_TICKS`] of quiet, which a
/// `serve` that keeps them busy never reaches.
pub const CLONES_PER_TASK: usize = 2;

/// Whether a slot counts against `caller`'s clones: its own, not yet
/// released by a `close` (a released slot is only finishing its FIN), and
/// cloned, not `accepted` on a listener, handed out by `listen` or not. A
/// handed-out accept counted, so a `serve` that took one connection could
/// not clone to dial out (the third review of #509).
pub fn counts_against(owner: Owner, caller: Owner, released: bool, accepted: bool) -> bool {
    owner == caller && !released && !accepted
}

/// Whether a client's `data` write to a slot is taken: not once the slot is
/// released, nor once it is `Closing` or `Closed`. A `Closing` slot's FIN is
/// sent or about to be, and bytes taken after it went out on the wire past
/// the FIN; the idle reap leaves a held slot `Closing` and unreleased for its
/// client to close, so `released` alone let them in (the fifth review of
/// #509). A `Closed` slot sends nothing, so a write there was answered as
/// taken and never sent. Refused, the client is told.
pub fn may_write(state: State, released: bool) -> bool {
    !released && !matches!(state, State::Closing | State::Closed)
}

/// Whether `caller`, holding `holding` slots that count against it, may
/// clone another. The export is not one program and is not limited here; its
/// slots are still reaped idle.
pub fn may_clone(caller: Owner, holding: usize) -> bool {
    match caller {
        Owner::Task(_) => holding < CLONES_PER_TASK,
        Owner::Export => true,
    }
}

/// Whether a live task holds a slot: [`Life::held`]. An accepted connection
/// `listen` has not handed out (`pending`) is held by no one yet: its peer,
/// not its listener's task, decides when it goes quiet, and held, peers
/// that sent a few bytes and went silent kept the table full for as long as
/// a slow `serve` lived (the second review of #509). It keeps the idle reap
/// it had before the owner.
pub fn held(owner: Owner, pending: bool, tasks: &impl Tasks) -> bool {
    match owner {
        Owner::Task(t) => !pending && tasks.alive(t),
        Owner::Export => false,
    }
}

/// Whether netd should close a slot for its owner, as the owner's own `close`
/// would ([`on_close`]): the task that held it is gone and the slot is not
/// already released. A slot the export holds is never orphaned.
pub fn orphaned(owner: Owner, released: bool, tasks: &impl Tasks) -> bool {
    match owner {
        Owner::Task(t) => !released && !tasks.alive(t),
        Owner::Export => false,
    }
}

/// What [`reap`] reads of a slot, after the pump has driven it this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Life {
    pub state: State,
    /// The client wrote `close` to this slot's `ctl`, netd closed it for an
    /// owner that is gone ([`orphaned`]), or the idle reap closed it and no
    /// live task holds it ([`Verdict::Close`], on any table). Only
    /// [`Reap::WhenReleased`] reads it; [`Reap::WhenClosed`] ignores it.
    pub released: bool,
    /// An accepted connection `listen` has not handed out yet: no client
    /// holds its number.
    pub pending: bool,
    /// Its receive buffer is empty.
    pub drained: bool,
    /// A remote slot's request is still parked, its caller still waiting.
    pub parked: bool,
    /// The tick of the slot's last activity.
    pub last_activity: u64,
    /// A live local task holds it ([`held`]). Its client will close it, or
    /// netd will once the task is gone ([`orphaned`]), so the idle reap
    /// frees it only when it is [`empty`]: an open connection it closes and
    /// leaves unreleased for the client, and one closed with bytes unread
    /// it keeps.
    pub held: bool,
    /// Its peer's window is 0 and it has bytes to send: its persist timer
    /// ([`Persist`]) is running, with bounds of its own, so the idle reap
    /// leaves it alone. Its probes are 16 s and then 30 s apart, past the
    /// `/net/tcp` table's 12 s idle period, and a client that has written
    /// `close` and gone touches the slot no more: reaped as idle, a paused
    /// reader's connection was freed with its unsent tail and nothing said
    /// (the first review of #530).
    pub persisting: bool,
    /// Its connection was cut, not closed by the peer's FIN: its `status`
    /// reads `Reset` ([`State::status`]), which its task has yet to learn.
    /// Something left in it, like bytes unread: an empty slot is freed by
    /// the idle reap, and a client asleep past the table's idle period
    /// after a persist give-up found its slot gone and its `status` empty
    /// (the first review of #530, check 4 of `make test-dial-persist`).
    /// Only a cut its task has to learn: a give-up or the peer's RST. A
    /// slot the idle reap closed itself, or one whose connect failed (its
    /// caller was told), is passed as not cut, or every sleeping program's
    /// slot would be held five minutes (the third and fourth reviews of
    /// #530).
    pub cut: bool,
}

/// What [`reap`] decides for a slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// Leave it as it is.
    Keep,
    /// An idle open connection: set it `Closing`, and keep it, so the next
    /// pass sends its FIN. Reaping on the pass that sets `Closing` would free
    /// it before the FIN ever went. `release` says whether to set it released
    /// too: not when a live task holds it ([`Life::held`]), whose number it
    /// stays until that task's `close` or death.
    Close { release: bool },
    /// Free the slot.
    Free,
}

/// Whether a slot is idle: no activity for more than `idle_ticks`, and not a
/// listener, which has no traffic of its own. A clock behind the slot's last
/// activity is not idle.
pub fn idle(life: &Life, now: u64, idle_ticks: u64) -> bool {
    life.state != State::Listening && now.saturating_sub(life.last_activity) > idle_ticks
}

/// How long a slot a live task holds may sit quiet with something still in
/// it, bytes unread or a FIN unanswered, before the idle reap frees it
/// anyway: 15,000 of the kernel's 20 ms ticks, five minutes (netd checks
/// the product against `syscall_abi::TICK_MS`). Without it a
/// program could keep a slot as long as it lived by letting a peer it
/// controls leave a byte unread, and with a `serve`'s accepts, which count
/// against no clone limit, take the whole table alone (the fourth review of
/// #509). It counts quiet only: a client's `data` read, even one that gets
/// nothing, and a peer's segment each reset the clock, so a program that
/// polls its slots, or whose peers send keepalives, still keeps them while
/// it lives (the fifth review, `docs/ROADMAP.md`). The cost: a client stalled longer than this, a `dial ... | more`
/// left on a key, loses the rest of its answer. Longer than any table's own
/// idle period, which netd checks.
pub const HELD_IDLE_TICKS: u64 = 15_000;

/// Whether a slot has nothing in it for its task: never connected or
/// announced (`Idle`), or closed by its peer's FIN with nothing left to read
/// (a cut one still has its `Reset` to tell, [`Life::cut`]). Held or not, the
/// idle reap frees it: two sleeping programs that each cloned their share
/// held the whole table until they exited (the second review of #509). Its
/// task loses nothing, and since the owner its next `ctl`, `data` or
/// `status` on the number is not found when another task clones the number
/// next. When its own task clones again and is given the same number, the
/// old handle reaches the new connection (`docs/ROADMAP.md`, a program's
/// late `close`).
pub fn empty(life: &Life) -> bool {
    life.state == State::Idle || (life.state == State::Closed && life.drained && !life.cut)
}

/// Whether a slot stays, starts closing, or is freed, by the rules in the
/// module doc. `idle_ticks` is the table's idle reap, `when` its rule for a
/// `Closed` slot.
pub fn reap(life: &Life, now: u64, idle_ticks: u64, when: Reap) -> Verdict {
    if life.parked || life.persisting {
        return Verdict::Keep;
    }
    let idle = idle(life, now, idle_ticks);
    if idle && life.state == State::Established {
        return Verdict::Close {
            release: !life.held,
        };
    }
    let done = match when {
        Reap::WhenClosed => life.drained,
        Reap::WhenReleased => life.released || (life.pending && life.drained),
    };
    // The backstop under every held slot: past HELD_IDLE_TICKS of quiet, held
    // or not, empty or not, it goes. A listener is never idle.
    let long_idle = life.state != State::Listening && now.saturating_sub(life.last_activity) > HELD_IDLE_TICKS;
    if (life.state == State::Closed && done) || (idle && (!life.held || empty(life))) || long_idle {
        Verdict::Free
    } else {
        Verdict::Keep
    }
}

/// What a `Closed` slot reads of a segment on its 4-tuple.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Segment {
    pub syn: bool,
    pub ack: bool,
    pub seq: u32,
}

/// What a `Closed` slot does with a segment on its 4-tuple.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OnSegment {
    /// The segment is used up here and changes nothing: the slot only waits,
    /// for its client's `close` or the idle reap, and a peer resending its FIN
    /// must not put the reap off by refreshing its clock.
    Take,
    /// A new connection from the same port: offered to a live slot on the
    /// 4-tuple and then to `dial_accept`.
    PassOn,
}

/// What a `Closed` slot that had received up to `rcv_nxt` does with `seg`.
/// Only a bare SYN at or past `rcv_nxt` is a new connection, as in TCP's own
/// rule for a SYN on a 4-tuple in TIME-WAIT: a late copy of the first
/// connection's SYN, passed on, was accepted as a connection with no client
/// behind it (the fifth review of #504).
pub fn on_closed_segment(rcv_nxt: u32, seg: Segment) -> OnSegment {
    if seg.syn && !seg.ack && !seq_gt(rcv_nxt, seg.seq) {
        OnSegment::PassOn
    } else {
        OnSegment::Take
    }
}

/// What a client's `close` on a slot's `ctl` does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OnClose {
    /// Its FIN is still to send: set it `Closing` and released, and the pump
    /// frees it once `Closed`. A `Closing` slot (the idle reap's, or a second
    /// `close`) is left to finish, not freed with its FIN unsent (the fourth
    /// review of #504).
    Finish,
    /// Nothing left to send: free it now, so the client's next `clone` can
    /// have it whatever order the loop's steps run in (the second review of
    /// #504). A listener's accepted connections that `listen` has not handed
    /// out go with it, reset.
    FreeNow,
}

/// What `close` does to a slot in `state`.
pub fn on_close(state: State) -> OnClose {
    match state {
        State::Established | State::Closing => OnClose::Finish,
        _ => OnClose::FreeNow,
    }
}

/// Whether `connect` or `announce` may be written to a slot in `state`. A
/// slot is connected or announced once, from `Idle`: a slot netd has closed
/// stays allocated until its client writes `close`, and a second `connect` on
/// it would reuse the failed attempt's ISN, buffers and flags (the second
/// review of #504).
pub fn may_open(state: State) -> bool {
    state == State::Idle
}

/// Why an `announce` is refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// Port 0, which names no port.
    Zero,
    /// One `netd` serves itself (HTTP's 80, the 9P export's 564). An
    /// announced port is matched before them, so a listener on one would be
    /// handed the connections meant for `netd`.
    Reserved,
    /// Below [`PRIVILEGED_BELOW`], and the caller is not root.
    Privileged,
    /// Another slot already listens on it. An inbound connection goes to
    /// the first listener found, so a second would take the first's.
    InUse,
}

/// Ports below this are root's to announce, as on Unix: a user's program
/// cannot stand in for a system service on its port, `sshd`'s 22 among
/// them, even before that service listens (Hans, 2026-12-18).
pub const PRIVILEGED_BELOW: u16 = 1024;

/// Whether a caller may `announce` `port`: not 0, not one of `reserved`
/// (the ports `netd` serves itself), not below [`PRIVILEGED_BELOW`] unless
/// `root`, and not one another slot already listens on (`listening`, every
/// listener's port). Until 2026-12-18 `announce` took any port: a local
/// program could listen on 22 beside `sshd`, or on 564 ahead of the export,
/// and be handed their connections (found by a control of the second review
/// of #540).
pub fn may_announce(port: u16, root: bool, reserved: &[u16], mut listening: impl Iterator<Item = u16>) -> Result<(), Refusal> {
    if port == 0 {
        return Err(Refusal::Zero);
    }
    if reserved.contains(&port) {
        return Err(Refusal::Reserved);
    }
    if port < PRIVILEGED_BELOW && !root {
        return Err(Refusal::Privileged);
    }
    if listening.any(|p| p == port) {
        return Err(Refusal::InUse);
    }
    Ok(())
}

/// The first probe of a shut window, a second after it shut: 50 of the
/// kernel's 20 ms ticks (D3 of `docs/roadmap/roadmap-persist-timer.md`).
pub const PROBE_FIRST_TICKS: u64 = 50;
/// The longest wait between two probes, 30 s; each wait doubles up to it.
pub const PROBE_MAX_TICKS: u64 = 1_500;
/// How many probes in a row may go unanswered: past the sixth's wait the
/// peer is taken for gone (D3).
pub const PROBE_UNANSWERED: u8 = 6;

/// What the persist timer asks of the sender ([`Persist::poll`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    /// Nothing yet.
    Wait,
    /// Send a probe now (a segment with no data at `snd_una - 1`, D5, which
    /// the peer must answer with its window).
    Send,
    /// Give the connection up: cut it and tell the peer (D4).
    GiveUp,
}

/// **The persist timer** of a `/net/tcp` connection whose peer's window is 0
/// and that has bytes to send (RFC 1122 4.2.2.17; the persist timer's plan,
/// `docs/roadmap/roadmap-persist-timer.md`). Before it, `netd` counted a shut
/// window as loss and cut the connection about 2 s into a reader's pause.
///
/// - **Probes back off** (D3): the first [`PROBE_FIRST_TICKS`] after the
///   window shut, each wait after it twice the last, up to
///   [`PROBE_MAX_TICKS`]: 1, 2, 4, 8, 16, then 30 s apart.
/// - **A peer that answers none is gone** (D3): once [`PROBE_UNANSWERED`]
///   probes in a row have had no answer and the last one's wait is over, the
///   connection is given up on, about a minute and a half after the window
///   shut. netd counts as an answer ([`Persist::answered`]) the peer's ACK
///   of what was sent, no older than the segment that last set the window
///   and still showing 0 (one that shows room ends the timer);
///   the waits keep their length, so a peer that answers each with 0 is
///   asked every 30 s.
/// - **A window held at 0 has a cap** (D2): [`HELD_IDLE_TICKS`] after it
///   shut, five minutes, the connection is given up on, answered or not. A
///   peer that answers and never reads would otherwise hold one of the
///   table's slots for the boot, which is the bound the abandoned
///   persist timer removed (`docs/ROADMAP.md`).
///
/// It is made when the window shuts with bytes to send, and dropped when the
/// window opens; `netd` holds it in the connection, and the clock is passed
/// in, so every answer is walked on the host.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Persist {
    /// When the window shut (a tick).
    since: u64,
    /// When the next probe is due, or the give-up after the last one.
    next: u64,
    /// The wait after the next probe.
    wait: u64,
    /// Probes in a row with no answer.
    unanswered: u8,
}

impl Persist {
    /// The timer of a window that shut at `now`.
    pub fn start(now: u64) -> Persist {
        Persist { since: now, next: now + PROBE_FIRST_TICKS, wait: PROBE_FIRST_TICKS * 2, unanswered: 0 }
    }

    /// What to do at `now`. A [`Probe::Send`] counts the probe as
    /// unanswered until [`Persist::answered`] says otherwise.
    pub fn poll(&mut self, now: u64) -> Probe {
        if now.saturating_sub(self.since) >= HELD_IDLE_TICKS {
            return Probe::GiveUp;
        }
        if now < self.next {
            return Probe::Wait;
        }
        if self.unanswered >= PROBE_UNANSWERED {
            return Probe::GiveUp;
        }
        self.unanswered += 1;
        self.next = now + self.wait;
        self.wait = (self.wait * 2).min(PROBE_MAX_TICKS);
        Probe::Send
    }

    /// The peer sent a segment: the probes so far are answered.
    pub fn answered(&mut self) {
        self.unanswered = 0;
    }
}

/// Whether sequence number `a` is after `b`, modulo 2^32 (RFC 793's
/// comparison): `netd`'s one copy.
pub fn seq_gt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: [u16; 2] = [80, 564];

    #[test]
    fn a_free_high_port_is_anyones() {
        assert_eq!(may_announce(5555, false, &OWN, [].into_iter()), Ok(()));
        assert_eq!(may_announce(1024, false, &OWN, [22, 5556].into_iter()), Ok(()));
        assert_eq!(may_announce(u16::MAX, false, &OWN, [].into_iter()), Ok(()));
    }

    #[test]
    fn a_port_below_1024_is_roots_alone() {
        assert_eq!(may_announce(22, false, &OWN, [].into_iter()), Err(Refusal::Privileged));
        assert_eq!(may_announce(1023, false, &OWN, [].into_iter()), Err(Refusal::Privileged));
        assert_eq!(may_announce(1, false, &OWN, [].into_iter()), Err(Refusal::Privileged));
        assert_eq!(may_announce(22, true, &OWN, [].into_iter()), Ok(()));
    }

    #[test]
    fn a_port_a_slot_listens_on_is_refused_to_everyone() {
        assert_eq!(may_announce(22, true, &OWN, [22].into_iter()), Err(Refusal::InUse));
        assert_eq!(may_announce(5555, false, &OWN, [7, 5555, 9].into_iter()), Err(Refusal::InUse));
        assert_eq!(may_announce(5555, true, &OWN, [5554, 5556].into_iter()), Ok(()));
    }

    #[test]
    fn netds_own_ports_and_zero_are_refused_even_to_root() {
        for port in OWN {
            assert_eq!(may_announce(port, true, &OWN, [].into_iter()), Err(Refusal::Reserved));
            assert_eq!(may_announce(port, false, &OWN, [].into_iter()), Err(Refusal::Reserved));
        }
        assert_eq!(may_announce(0, true, &OWN, [].into_iter()), Err(Refusal::Zero));
    }

    const IDLE: u64 = 600;
    /// A clock well past every slot's last activity.
    const LATE: u64 = 10_000;
    /// A clock inside the idle period.
    const SOON: u64 = 100;

    fn life(state: State) -> Life {
        Life {
            state,
            released: false,
            pending: false,
            drained: true,
            parked: false,
            last_activity: 0,
            held: false,
            persisting: false,
            cut: false,
        }
    }

    /// Every combination of state and flag, at activity 0.
    fn every_life() -> impl Iterator<Item = Life> {
        State::ALL.into_iter().flat_map(|state| {
            (0..128u8).map(move |bits| Life {
                state,
                released: bits & 1 != 0,
                pending: bits & 2 != 0,
                drained: bits & 4 != 0,
                parked: bits & 8 != 0,
                last_activity: 0,
                held: bits & 16 != 0,
                persisting: bits & 32 != 0,
                cut: bits & 64 != 0,
            })
        })
    }

    const BOTH: [Reap; 2] = [Reap::WhenClosed, Reap::WhenReleased];

    #[test]
    fn a_parked_slot_is_never_freed_or_closed() {
        for l in every_life().filter(|l| l.parked) {
            for when in BOTH {
                assert_eq!(reap(&l, SOON, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
                assert_eq!(reap(&l, LATE, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
            }
        }
    }

    #[test]
    fn a_persisting_slot_is_never_freed_or_closed() {
        for l in every_life().filter(|l| l.persisting) {
            for when in BOTH {
                assert_eq!(reap(&l, SOON, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
                assert_eq!(reap(&l, LATE, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
            }
        }
    }

    #[test]
    fn a_cut_slot_its_task_holds_waits_for_its_task() {
        // Idle past the table's period, closed and read: kept while held,
        // so its `status` can still say Reset; freed once no task holds it,
        // and by the long backstop in any case.
        let l = Life {
            state: State::Closed,
            released: false,
            pending: false,
            drained: true,
            parked: false,
            last_activity: 0,
            held: true,
            persisting: false,
            cut: true,
        };
        // Its `Reap::WhenReleased` table: a slot not released (a `Closed`
        // slot is freed by `WhenClosed` once read, whatever it holds).
        let when = Reap::WhenReleased;
        assert_eq!(reap(&l, LATE, IDLE, when), Verdict::Keep);
        assert_eq!(reap(&Life { held: false, ..l }, LATE, IDLE, when), Verdict::Free);
        assert_eq!(reap(&l, HELD_IDLE_TICKS + 1, IDLE, when), Verdict::Free);
        assert_eq!(reap(&Life { cut: false, ..l }, LATE, IDLE, when), Verdict::Free);
    }

    #[test]
    fn a_listener_is_never_idle() {
        for l in every_life().filter(|l| l.state == State::Listening && !l.parked && !l.persisting) {
            assert!(!idle(&l, LATE, IDLE));
            for when in BOTH {
                assert_eq!(reap(&l, LATE, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
            }
        }
    }

    #[test]
    fn an_idle_open_connection_is_closed_before_it_is_freed() {
        for l in every_life().filter(|l| l.state == State::Established && !l.parked && !l.persisting) {
            for when in BOTH {
                let release = !l.held;
                assert_eq!(
                    reap(&l, LATE, IDLE, when),
                    Verdict::Close { release },
                    "{l:?} {when:?}"
                );
                // What netd does with `Close`: the next pass's slot. Freed,
                // unless a live task holds it, which keeps it for its `close`.
                let next = Life {
                    state: State::Closing,
                    released: l.released || release,
                    ..l
                };
                let want = if l.held { Verdict::Keep } else { Verdict::Free };
                assert_eq!(reap(&next, LATE, IDLE, when), want, "{next:?} {when:?}");
            }
        }
    }

    #[test]
    fn any_other_idle_slot_no_task_holds_is_freed() {
        for l in every_life().filter(|l| {
            !l.parked && !l.persisting && !l.held && !matches!(l.state, State::Listening | State::Established)
        }) {
            for when in BOTH {
                assert_eq!(reap(&l, LATE, IDLE, when), Verdict::Free, "{l:?} {when:?}");
            }
        }
    }

    #[test]
    fn idle_is_strictly_past_the_period() {
        let l = Life {
            last_activity: 50,
            ..life(State::Connecting)
        };
        assert!(!idle(&l, 50 + IDLE, IDLE));
        assert!(idle(&l, 50 + IDLE + 1, IDLE));
        // A clock behind the slot's activity is not idle, and does not wrap.
        let ahead = Life {
            last_activity: LATE,
            ..l
        };
        assert!(!idle(&ahead, 0, IDLE));
    }

    /// Inside the idle period only a `Closed` slot is ever freed, and nothing
    /// is closed.
    #[test]
    fn inside_the_period_only_closed_slots_go() {
        for l in every_life().filter(|l| !l.parked && !l.persisting && l.state != State::Closed) {
            for when in BOTH {
                assert_eq!(reap(&l, SOON, IDLE, when), Verdict::Keep, "{l:?} {when:?}");
            }
        }
    }

    #[test]
    fn when_closed_frees_a_closed_slot_once_its_buffer_is_read() {
        for l in every_life().filter(|l| l.state == State::Closed && !l.parked && !l.persisting) {
            let want = if l.drained {
                Verdict::Free
            } else {
                Verdict::Keep
            };
            assert_eq!(reap(&l, SOON, IDLE, Reap::WhenClosed), want, "{l:?}");
        }
    }

    /// The first review of #504: freed on `Closed` alone, the slot was cloned
    /// by the next client before the first one's `close`, which then shut the
    /// new connection.
    #[test]
    fn when_released_keeps_a_closed_slot_its_client_still_holds() {
        let l = Life {
            drained: true,
            ..life(State::Closed)
        };
        assert_eq!(reap(&l, SOON, IDLE, Reap::WhenReleased), Verdict::Keep);
        // Until the idle reap, the backstop for a client that died.
        assert_eq!(reap(&l, LATE, IDLE, Reap::WhenReleased), Verdict::Free);
    }

    /// The client's `close` frees it, read or not: it has said it wants
    /// nothing more.
    #[test]
    fn when_released_frees_a_released_slot_read_or_not() {
        for drained in [false, true] {
            for pending in [false, true] {
                let l = Life {
                    released: true,
                    drained,
                    pending,
                    ..life(State::Closed)
                };
                assert_eq!(
                    reap(&l, SOON, IDLE, Reap::WhenReleased),
                    Verdict::Free,
                    "{l:?}"
                );
            }
        }
    }

    /// The third review of #504: a connection `listen` has not handed out has
    /// no client to close it, and freed on `Closed` alone, a client that sent
    /// its request and FIN before the `listen` read was lost with the request.
    #[test]
    fn when_released_keeps_an_unhanded_connection_until_its_request_is_read() {
        let full = Life {
            pending: true,
            drained: false,
            ..life(State::Closed)
        };
        assert_eq!(reap(&full, SOON, IDLE, Reap::WhenReleased), Verdict::Keep);
        let read = Life {
            drained: true,
            ..full
        };
        assert_eq!(reap(&read, SOON, IDLE, Reap::WhenReleased), Verdict::Free);
    }

    /// The whole decision for a slot inside the period, written out: freed
    /// only when `Closed` and nothing is owed on it.
    #[test]
    fn the_table_inside_the_period() {
        for l in every_life().filter(|l| !l.parked && !l.persisting) {
            for when in BOTH {
                let owed_nothing = match when {
                    Reap::WhenClosed => l.drained,
                    Reap::WhenReleased => l.released || (l.pending && l.drained),
                };
                let want = if l.state == State::Closed && owed_nothing {
                    Verdict::Free
                } else {
                    Verdict::Keep
                };
                assert_eq!(reap(&l, SOON, IDLE, when), want, "{l:?} {when:?}");
            }
        }
    }

    /// The second review of #504: the idle reap freed a slot whose client was
    /// only silent (`dial ... | more` waiting on a key), and its number went to
    /// the next `clone` while the first client still held it. A slot a live
    /// task holds is freed inside the period only as any slot is (`Closed`
    /// with nothing owed), and past it only when [`empty`]: nothing in it its
    /// task could still read. The second review of #509: kept whatever it
    /// held, two sleeping programs held the whole table. The owner check
    /// keeps a freed number's old task from reaching its next owner.
    #[test]
    fn the_idle_reap_frees_a_held_slot_only_when_it_is_empty() {
        for l in every_life().filter(|l| l.held && !l.parked && !l.persisting) {
            for when in BOTH {
                let owed_nothing = match when {
                    Reap::WhenClosed => l.drained,
                    Reap::WhenReleased => l.released || (l.pending && l.drained),
                };
                let want = match l.state {
                    State::Established => Verdict::Close { release: false },
                    State::Closed if owed_nothing || (l.drained && !l.cut) => Verdict::Free,
                    State::Idle => Verdict::Free,
                    _ => Verdict::Keep,
                };
                assert_eq!(reap(&l, LATE, IDLE, when), want, "{l:?} {when:?}");
                // Inside the period, the old rule: only `Closed` with nothing owed.
                let soon = match l.state {
                    State::Closed if owed_nothing => Verdict::Free,
                    _ => Verdict::Keep,
                };
                assert_eq!(reap(&l, SOON, IDLE, when), soon, "{l:?} {when:?} soon");
            }
        }
        // The silent client's slots, by name: one with bytes it has not read
        // stays; a clone never connected, or a closed one read dry, goes.
        let unread = Life {
            held: true,
            drained: false,
            ..life(State::Closed)
        };
        assert_eq!(reap(&unread, LATE, IDLE, Reap::WhenReleased), Verdict::Keep);
        let read = Life { drained: true, ..unread };
        assert_eq!(reap(&read, LATE, IDLE, Reap::WhenReleased), Verdict::Free);
        let idle = Life {
            held: true,
            ..life(State::Idle)
        };
        assert_eq!(reap(&idle, LATE, IDLE, Reap::WhenReleased), Verdict::Free);
        let open = Life {
            held: true,
            ..life(State::Established)
        };
        assert_eq!(reap(&open, LATE, IDLE, Reap::WhenReleased), Verdict::Close { release: false });
    }

    /// The fourth review of #509: a held slot with bytes unread was kept for
    /// as long as its task lived. Past HELD_IDLE_TICKS, whatever it holds,
    /// it goes; a listener alone stays, and a parked slot is never touched.
    #[test]
    fn past_the_long_period_even_a_held_slot_goes() {
        let past = HELD_IDLE_TICKS + 1;
        const { assert!(LATE <= HELD_IDLE_TICKS, "the tests above run inside the long period") };
        for l in every_life().filter(|l| l.held && !l.parked && !l.persisting) {
            for when in BOTH {
                let want = match l.state {
                    State::Listening => Verdict::Keep,
                    State::Established => Verdict::Close { release: false },
                    _ => Verdict::Free,
                };
                assert_eq!(reap(&l, past, IDLE, when), want, "{l:?} {when:?}");
                // Exactly at the period it is still inside it.
                let owed_nothing = match when {
                    Reap::WhenClosed => l.drained,
                    Reap::WhenReleased => l.released || (l.pending && l.drained),
                };
                if !empty(&l) && l.state == State::Closed && !owed_nothing {
                    assert_eq!(reap(&l, HELD_IDLE_TICKS, IDLE, when), Verdict::Keep, "{l:?} {when:?} at");
                }
            }
        }
        // The case by name: a serve's handed-out accept, Closed, a byte unread.
        let unread = Life {
            held: true,
            drained: false,
            ..life(State::Closed)
        };
        assert_eq!(reap(&unread, HELD_IDLE_TICKS, IDLE, Reap::WhenReleased), Verdict::Keep);
        assert_eq!(reap(&unread, past, IDLE, Reap::WhenReleased), Verdict::Free);
    }

    /// The tasks a test says are alive.
    struct Live(&'static [u64]);
    impl Tasks for Live {
        fn alive(&self, task: u64) -> bool {
            self.0.contains(&task)
        }
    }

    /// Two packed identities in one task slot, the second a later
    /// generation: the slot reused by a new task.
    const OLD: u64 = 0x0001_0005;
    const NEW: u64 = 0x0002_0005;
    const OTHER: u64 = 0x0001_0006;

    #[test]
    fn only_the_owner_may_use_a_slot() {
        assert!(may_use(Owner::Task(OLD), Owner::Task(OLD)));
        assert!(may_use(Owner::Export, Owner::Export));
        // Another task, and the same task slot's next occupant.
        assert!(!may_use(Owner::Task(OLD), Owner::Task(OTHER)));
        assert!(!may_use(Owner::Task(OLD), Owner::Task(NEW)));
        // Neither side reaches the other's slots.
        assert!(!may_use(Owner::Task(OLD), Owner::Export));
        assert!(!may_use(Owner::Export, Owner::Task(OLD)));
    }

    #[test]
    fn held_is_a_live_owning_task() {
        let tasks = Live(&[OLD]);
        assert!(held(Owner::Task(OLD), false, &tasks));
        assert!(!held(Owner::Task(NEW), false, &tasks));
        assert!(!held(Owner::Task(OTHER), false, &tasks));
        assert!(!held(Owner::Export, false, &tasks));
        assert!(!held(Owner::Export, false, &Live(&[])));
        // An accept not yet handed out is nobody's to hold, its listener's
        // task alive or not: the idle reap may free it.
        assert!(!held(Owner::Task(OLD), true, &tasks));
    }

    #[test]
    fn a_slot_is_orphaned_once_its_owner_is_gone_and_until_it_is_released() {
        let tasks = Live(&[NEW]);
        // OLD is gone, its task slot taken by NEW: the slot is OLD's still.
        assert!(orphaned(Owner::Task(OLD), false, &tasks));
        // Closed for it once already: not again, so the FIN goes once and
        // the clock is not put off on every pass.
        assert!(!orphaned(Owner::Task(OLD), true, &tasks));
        assert!(!orphaned(Owner::Task(NEW), false, &tasks));
        // The export's slots have no task to die.
        assert!(!orphaned(Owner::Export, false, &tasks));
        assert!(!orphaned(Owner::Export, false, &Live(&[])));
    }

    /// The review of #505: a `serve` that died while listening held its slot
    /// for the boot, a listener never being idle. The fifth review of #504: a
    /// client killed after its peer closed held its `Closed` slot until the
    /// idle reap. Closed for the dead owner as its own `close` would, both
    /// are freed at once, and an open connection is let finish its FIN and
    /// then freed, the idle clock no longer needed for any of them.
    #[test]
    fn a_dead_owners_slot_goes_whatever_its_state() {
        let tasks = Live(&[]);
        // What netd's close does to each state: a slot with its FIN still to
        // send finishes, every other one is freed at once. Named per state,
        // so a change to any one arm is red here.
        let expected = [
            (State::Idle, OnClose::FreeNow),
            (State::Connecting, OnClose::FreeNow),
            (State::Established, OnClose::Finish),
            (State::Closing, OnClose::Finish),
            (State::Closed, OnClose::FreeNow),
            (State::Listening, OnClose::FreeNow),
            (State::Accepting, OnClose::FreeNow),
        ];
        for state in State::ALL {
            if state == State::Free {
                continue;
            }
            let want = expected.iter().find(|(s, _)| *s == state).map(|(_, c)| *c);
            assert_eq!(Some(on_close(state)), want, "{state:?}");
            assert!(orphaned(Owner::Task(OLD), false, &tasks), "{state:?}");
            if on_close(state) == OnClose::Finish {
                // Released by the close, it is not closed a second time, and
                // once its FIN is done it is freed inside the period, with
                // nothing read.
                assert!(!orphaned(Owner::Task(OLD), true, &tasks), "{state:?}");
                let closed = Life {
                    released: true,
                    drained: false,
                    held: held(Owner::Task(OLD), false, &tasks),
                    ..life(State::Closed)
                };
                assert_eq!(reap(&closed, SOON, IDLE, Reap::WhenReleased), Verdict::Free, "{state:?}");
            }
        }
    }

    #[test]
    fn a_write_is_taken_only_before_the_close() {
        for state in State::ALL {
            let open = !matches!(state, State::Closing | State::Closed);
            assert_eq!(may_write(state, false), open, "{state:?}");
            assert!(!may_write(state, true), "{state:?} released");
        }
    }

    #[test]
    fn a_task_clones_at_most_its_share() {
        let me = Owner::Task(OLD);
        assert!(may_clone(me, 0));
        assert!(may_clone(me, CLONES_PER_TASK - 1));
        assert!(!may_clone(me, CLONES_PER_TASK));
        assert!(!may_clone(me, CLONES_PER_TASK + 1));
        // The export is not limited by the count.
        assert!(may_clone(Owner::Export, CLONES_PER_TASK));
        // Only its own unreleased clones count; an accept, handed out by
        // `listen` or not, does not.
        assert!(counts_against(me, me, false, false));
        assert!(!counts_against(Owner::Task(OLD + 1), me, false, false));
        assert!(!counts_against(Owner::Export, me, false, false));
        assert!(!counts_against(me, me, true, false));
        assert!(!counts_against(me, me, false, true));
    }

    const SYN: Segment = Segment {
        syn: true,
        ack: false,
        seq: 0,
    };

    #[test]
    fn a_closed_slot_passes_on_only_a_fresh_syn() {
        let rcv_nxt = 1000;
        // At or past what the closed connection received: a new connection.
        assert_eq!(
            on_closed_segment(rcv_nxt, Segment { seq: 1000, ..SYN }),
            OnSegment::PassOn
        );
        assert_eq!(
            on_closed_segment(rcv_nxt, Segment { seq: 5000, ..SYN }),
            OnSegment::PassOn
        );
        // Before it: a late copy of the first connection's SYN.
        assert_eq!(
            on_closed_segment(rcv_nxt, Segment { seq: 999, ..SYN }),
            OnSegment::Take
        );
        assert_eq!(
            on_closed_segment(rcv_nxt, Segment { seq: 0, ..SYN }),
            OnSegment::Take
        );
        // Anything but a bare SYN is taken, wherever it is.
        for seq in [0, 999, 1000, 5000] {
            for (syn, ack) in [(true, true), (false, true), (false, false)] {
                assert_eq!(
                    on_closed_segment(rcv_nxt, Segment { syn, ack, seq }),
                    OnSegment::Take,
                    "{syn} {ack} {seq}"
                );
            }
        }
    }

    #[test]
    fn a_fresh_syn_is_read_across_the_wrap() {
        let rcv_nxt = u32::MAX - 10;
        assert_eq!(
            on_closed_segment(rcv_nxt, Segment { seq: 5, ..SYN }),
            OnSegment::PassOn
        );
        assert_eq!(
            on_closed_segment(
                rcv_nxt,
                Segment {
                    seq: u32::MAX - 20,
                    ..SYN
                }
            ),
            OnSegment::Take
        );
        let low = 5;
        assert_eq!(
            on_closed_segment(
                low,
                Segment {
                    seq: u32::MAX - 5,
                    ..SYN
                }
            ),
            OnSegment::Take
        );
    }

    #[test]
    fn close_lets_a_fin_go_and_frees_anything_else() {
        for s in State::ALL {
            let want = if matches!(s, State::Established | State::Closing) {
                OnClose::Finish
            } else {
                OnClose::FreeNow
            };
            assert_eq!(on_close(s), want, "{s:?}");
        }
    }

    #[test]
    fn a_slot_is_opened_once_from_idle() {
        for s in State::ALL {
            assert_eq!(may_open(s), s == State::Idle, "{s:?}");
        }
    }

    #[test]
    fn only_a_slot_with_a_peer_takes_segments() {
        for s in State::ALL {
            assert_eq!(
                s.has_peer(),
                !matches!(s, State::Free | State::Idle),
                "{s:?}"
            );
        }
    }

    #[test]
    fn every_status_line_names_its_state_and_ends_the_line() {
        for s in State::ALL {
            let line = s.status_line();
            assert_eq!(line.last(), Some(&b'\n'));
            assert_eq!(&line[..line.len() - 1], format!("{s:?}").as_bytes());
        }
    }

    #[test]
    fn a_cut_slot_reads_reset_once_closed_and_its_state_before() {
        for s in State::ALL {
            assert_eq!(s.status(false), s.status_line());
            let want: &[u8] = if s == State::Closed { b"Reset\n" } else { s.status_line() };
            assert_eq!(s.status(true), want, "{s:?}");
        }
    }

    /// Drive a timer from `start` to `end`, a tick at a time; the ticks a
    /// probe was sent at, and the tick it gave up at, if it did. `answer`
    /// says whether each probe is answered.
    fn drive(start: u64, end: u64, answer: bool) -> (Vec<u64>, Option<u64>) {
        let mut p = Persist::start(start);
        let mut sent = Vec::new();
        for t in start..end {
            match p.poll(t) {
                Probe::Wait => {}
                Probe::Send => {
                    sent.push(t - start);
                    if answer {
                        p.answered();
                    }
                }
                Probe::GiveUp => return (sent, Some(t - start)),
            }
        }
        (sent, None)
    }

    #[test]
    fn probes_back_off_from_a_second_to_thirty() {
        let (sent, gave_up) = drive(1_000, 1_000 + 6_000, true);
        assert_eq!(&sent[..7], &[50, 150, 350, 750, 1_550, 3_050, 4_550]);
        assert!(sent.windows(2).all(|w| w[1] - w[0] <= PROBE_MAX_TICKS));
        assert_eq!(gave_up, None, "answered, it holds until the cap");
    }

    #[test]
    fn six_unanswered_probes_give_up_after_the_last_ones_wait() {
        let (sent, gave_up) = drive(0, HELD_IDLE_TICKS, false);
        assert_eq!(sent.len(), PROBE_UNANSWERED as usize);
        assert_eq!(gave_up, Some(3_050 + PROBE_MAX_TICKS));
        assert!(gave_up.unwrap() < HELD_IDLE_TICKS);
    }

    #[test]
    fn an_answer_resets_the_count_and_not_the_wait() {
        let mut p = Persist::start(0);
        let mut t = 0;
        for _ in 0..5 {
            while p.poll(t) != Probe::Send {
                t += 1;
            }
        }
        p.answered();
        // Six more unanswered are allowed again, each 30 s apart.
        let at = t;
        let mut sends = 0;
        loop {
            t += 1;
            match p.poll(t) {
                Probe::Send => sends += 1,
                Probe::GiveUp => break,
                Probe::Wait => {}
            }
        }
        assert_eq!(sends, PROBE_UNANSWERED as usize);
        // The wait the answer came in, then one after each of the six.
        assert_eq!(t - at, (PROBE_UNANSWERED as u64 + 1) * PROBE_MAX_TICKS);
    }

    #[test]
    fn a_window_held_at_zero_is_given_up_at_the_cap() {
        let (sent, gave_up) = drive(7, 7 + HELD_IDLE_TICKS + 10, true);
        assert_eq!(gave_up, Some(HELD_IDLE_TICKS));
        assert!(sent.len() > 8);
        // A cap is a cap even past a probe that was due.
        let mut p = Persist::start(0);
        assert_eq!(p.poll(HELD_IDLE_TICKS), Probe::GiveUp);
        assert_eq!(p.poll(HELD_IDLE_TICKS - 1), Probe::Send);
    }

    #[test]
    fn nothing_before_the_first_probe() {
        let mut p = Persist::start(100);
        for t in 100..100 + PROBE_FIRST_TICKS {
            assert_eq!(p.poll(t), Probe::Wait);
        }
        assert_eq!(p.poll(100 + PROBE_FIRST_TICKS), Probe::Send);
    }

    #[test]
    fn seq_gt_is_modular() {
        assert!(seq_gt(1, 0));
        assert!(!seq_gt(0, 0));
        assert!(!seq_gt(0, 1));
        assert!(seq_gt(0, u32::MAX));
        assert!(!seq_gt(u32::MAX, 0));
    }
}
