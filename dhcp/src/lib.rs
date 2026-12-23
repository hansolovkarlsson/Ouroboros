//! **netd's DHCP client**: the messages of RFC 2131 it sends and reads, and
//! the states it moves through, with the time passed in. Pure: bytes and
//! milliseconds in, what to send and what changed out, so every state runs
//! on the host (`make test`). netd is the one caller
//! (`docs/roadmap/roadmap-dhcp.md`, step 2).
//!
//! **The messages** are the BOOTP payload alone, the UDP datagram's bytes:
//! netd puts them in a frame (from 0.0.0.0 or its address, to the broadcast
//! address or the server). [`build_discover`] and [`build_request`] write
//! one; [`parse_reply`] reads an OFFER, ACK or NAK, and refuses one that is
//! not for this client (its transaction id and hardware address) or is not
//! whole.
//!
//! **The client** ([`Client`]) is asked twice: [`Client::poll`] when the time
//! it gave ([`Client::due`]) has come, and [`Client::on_reply`] with each reply
//! parsed for it. Each answers a [`Step`]: a message to send, if any, and an
//! [`Event`], if the configuration changed. The rules, each one a place
//! below:
//!
//! - **DISCOVER is sent at once, then after 4, 8, 16, 32 and 64 s, then
//!   every 64 s** while no server answers ([`backoff_ms`]; D2): RFC 2131's
//!   backoff, held at its last step rather than stopping.
//! - **The first usable OFFER is taken**, and REQUEST is broadcast for it,
//!   naming the server. Unanswered it is sent again after 4, 8 and 16 s,
//!   and then the client starts again with a DISCOVER.
//! - **An ACK is used only if a file could say the same**
//!   ([`netconf::Config::checked`]): a mask, an address one machine on that
//!   subnet can have, a gateway on it, a DNS server elsewhere. One that
//!   fails, or has no mask or no lease time, is [`Event::Refused`], and the
//!   client waits 10 s and starts again (RFC 2131 section 3.1, item 5's
//!   wait).
//! - **At T1 a REQUEST goes to the server that gave the lease; at T2 one is
//!   broadcast** (D3). T1 is option 58 or half the lease, T2 option 59 or
//!   seven eighths, the options used only when T1 < T2 < the lease. Each
//!   is sent again after half the time left to the next deadline, at least
//!   60 s.
//! - **At the lease's end, or at a NAK, the lease is lost** ([`Event::Lost`])
//!   and a DISCOVER goes at once. A NAK while asking for an offered address
//!   waits 4 s first, so a server that refuses every request is not asked
//!   in a loop.
//! - **A lease of 0xffffffff seconds never ends** (RFC 2132, option 51).

#![no_std]

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

pub use netconf::{Config, Ip};

/// The server's UDP port, which netd sends to.
pub const SERVER_PORT: u16 = 67;
/// The client's UDP port, which netd sends from and takes replies on.
pub const CLIENT_PORT: u16 = 68;
/// The length of every message built here: BOOTP's least (RFC 1542), padded
/// with zeros past the options.
pub const MESSAGE_LEN: usize = 300;
/// The fixed fields before the magic cookie.
const FIXED: usize = 236;
const COOKIE: [u8; 4] = [99, 130, 83, 99];
/// What a client asks every server for (option 55): the mask, router, DNS
/// server, lease time, T1 and T2.
const PARAMETERS: [u8; 6] = [1, 3, 6, 51, 58, 59];
/// A lease that never ends.
pub const INFINITE: u32 = u32::MAX;

const SEC: u64 = 1000;
/// How long a refused ACK waits before the client starts again.
const REFUSED_WAIT_MS: u64 = 10 * SEC;
/// The shortest lease used, in seconds. A shorter one would be renewed
/// sooner than [`RENEW_RETRY_MIN_MS`] lets a renewal be asked, and one of 0
/// would be bound and lost in the same pass, again as fast as the server
/// answers, every connection reset each time: refused, as an answer no
/// file could give is.
pub const MIN_LEASE_S: u32 = 60;
/// How long a NAK of an offered address waits before the next DISCOVER.
const NAK_WAIT_MS: u64 = 4 * SEC;
/// The least wait between the REQUESTs of a renewal or a rebinding.
const RENEW_RETRY_MIN_MS: u64 = 60 * SEC;
/// How many times a REQUEST for an offer is sent again before the client
/// starts over.
const REQUEST_RETRIES: u32 = 3;

/// The wait after try `tries` (0 the first): 4, 8, 16, 32, 64, then 64 s.
pub fn backoff_ms(tries: u32) -> u64 {
    (4 * SEC) << tries.min(4)
}

/// A DHCP message type (option 53).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Offer,
    Ack,
    Nak,
}

/// A server's reply, read by [`parse_reply`]: the fields a client uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub kind: Kind,
    /// The address offered or given (`yiaddr`).
    pub address: Ip,
    /// The server identifier (option 54).
    pub server: Option<Ip>,
    pub mask: Option<Ip>,
    /// The first router (option 3).
    pub router: Option<Ip>,
    /// The first DNS server (option 6).
    pub dns: Option<Ip>,
    /// The lease, T1 and T2, in seconds (options 51, 58, 59).
    pub lease: Option<u32>,
    pub t1: Option<u32>,
    pub t2: Option<u32>,
}

fn ip_at(b: &[u8], at: usize) -> Ip {
    [b[at], b[at + 1], b[at + 2], b[at + 3]]
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Reads a server's reply to this client: `None` unless it is a BOOTP reply
/// (op 2, Ethernet, a six-byte address) carrying `xid` and `mac`, with the
/// magic cookie and a message type of OFFER, ACK or NAK, every option whole
/// within the message. Options read: 1, 3, 6, 51, 53, 54, 58, 59; the rest
/// are skipped by their length. An option given twice is read the first
/// time.
pub fn parse_reply(msg: &[u8], xid: u32, mac: &[u8; 6]) -> Option<Reply> {
    if msg.len() < FIXED + COOKIE.len() || msg[0] != 2 || msg[1] != 1 || msg[2] != 6 {
        return None;
    }
    if u32_at(msg, 4) != xid || msg[28..34] != mac[..] || msg[FIXED..FIXED + 4] != COOKIE {
        return None;
    }
    let mut r = Reply { kind: Kind::Nak, address: ip_at(msg, 16), server: None, mask: None, router: None, dns: None, lease: None, t1: None, t2: None };
    let mut kind = None;
    let mut at = FIXED + 4;
    while at < msg.len() {
        let code = msg[at];
        if code == 0 {
            at += 1;
            continue;
        }
        if code == 255 {
            break;
        }
        let len = *msg.get(at + 1)? as usize;
        let body = msg.get(at + 2..at + 2 + len)?;
        let ip = || if len >= 4 { Some(ip_at(body, 0)) } else { None };
        let secs = || if len == 4 { Some(u32_at(body, 0)) } else { None };
        match code {
            53 if len == 1 && kind.is_none() => kind = Some(body[0]),
            54 => r.server = r.server.or(if len == 4 { ip() } else { None }),
            1 => r.mask = r.mask.or(if len == 4 { ip() } else { None }),
            3 => r.router = r.router.or(ip()),
            6 => r.dns = r.dns.or(ip()),
            51 => r.lease = r.lease.or(secs()),
            58 => r.t1 = r.t1.or(secs()),
            59 => r.t2 = r.t2.or(secs()),
            _ => {}
        }
        at += 2 + len;
    }
    r.kind = match kind? {
        2 => Kind::Offer,
        5 => Kind::Ack,
        6 => Kind::Nak,
        _ => return None,
    };
    Some(r)
}

/// Where a message goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    /// 255.255.255.255, from 0.0.0.0 unless `ciaddr` is set.
    Broadcast,
    /// The server that gave the lease, from the lease's address.
    Server(Ip),
}

/// A REQUEST's fields: which address is asked for, of which server, and
/// whose address it is sent from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    /// Option 50: the offered address, while asking for an offer.
    pub requested: Option<Ip>,
    /// Option 54: the offering server, while asking for an offer.
    pub server_id: Option<Ip>,
    /// `ciaddr`: the lease's address, while renewing or rebinding.
    pub ciaddr: Option<Ip>,
    pub to: To,
}

/// What a [`Step`] asks netd to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Send {
    /// A DISCOVER, broadcast from 0.0.0.0.
    Discover,
    Request(Request),
}

/// A lease the client holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    pub config: Config,
    /// The server that gave it (option 54).
    pub server: Ip,
    /// Its length in seconds, [`INFINITE`] for one that never ends.
    pub seconds: u32,
}

/// Why a lease was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    Nak,
    Expired,
}

/// Why an ACK was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoMask,
    NoLeaseTime,
    /// Its lease is shorter than [`MIN_LEASE_S`].
    TooShort,
    /// Its values are none a file could give ([`netconf::Config::checked`]).
    Values(netconf::Error),
}

/// What changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A lease got from INIT: the machine has an address.
    Bound(Lease),
    /// A lease renewed or rebound. `changed` when its configuration or
    /// server differ from the one held, which netd then takes.
    Renewed { lease: Lease, changed: bool },
    /// The lease is gone: the machine has no address.
    Lost(Lost),
    /// An ACK not used; the lease held, if any, is kept.
    Refused(Refusal),
}

/// What one call answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub send: Option<Send>,
    pub event: Option<Event>,
}

/// The client's state, RFC 2131's figure 5 less INIT-REBOOT and REBOOTING
/// (the client keeps no lease across a boot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Init,
    Selecting,
    Requesting,
    Bound,
    Renewing,
    Rebinding,
}

/// A lease with its deadlines, in the caller's milliseconds. T1 is not
/// kept: it is [`Client::due`] while the state is BOUND, and past it the
/// state is RENEWING.
#[derive(Debug, Clone, Copy)]
struct Held {
    lease: Lease,
    t2: u64,
    end: u64,
}

/// The client. One per NIC; netd's MAC and a transaction id it chose.
#[derive(Debug, Clone)]
pub struct Client {
    mac: [u8; 6],
    xid: u32,
    state: State,
    /// When [`Client::poll`] is next to be called.
    due: u64,
    /// Tries of the message now being sent, for the backoff.
    tries: u32,
    /// The address and server of the offer being asked for.
    offer: Option<(Ip, Ip)>,
    held: Option<Held>,
}

impl Client {
    /// A client that sends its first DISCOVER at the first poll.
    pub fn new(mac: [u8; 6], xid: u32) -> Client {
        Client { mac, xid, state: State::Init, due: 0, tries: 0, offer: None, held: None }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// The transaction id the next reply must carry.
    pub fn xid(&self) -> u32 {
        self.xid
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    /// When to call [`Client::poll`] next, in the caller's milliseconds.
    pub fn due(&self) -> u64 {
        self.due
    }

    /// The lease held, while the machine has an address.
    pub fn lease(&self) -> Option<Lease> {
        self.held.map(|h| h.lease)
    }

    /// Starts again from INIT: a new transaction id, and a DISCOVER at
    /// `at`.
    fn restart(&mut self, at: u64) {
        self.state = State::Init;
        self.due = at;
        self.tries = 0;
        self.offer = None;
        self.next_xid();
    }

    /// A new exchange, a new id: a late reply to the old one is not taken
    /// for this one, and an id seen on the wire at boot does not name a
    /// renewal hours later. Odd, so every id comes round once in 2^32.
    fn next_xid(&mut self) {
        self.xid = self.xid.wrapping_add(0x9e37_79b9);
    }

    fn discover(&mut self, now: u64) -> Step {
        self.state = State::Selecting;
        self.due = now.saturating_add(backoff_ms(self.tries));
        self.tries = self.tries.saturating_add(1);
        Step { send: Some(Send::Discover), event: None }
    }

    /// Called when [`Client::due`] has come: sends what the state sends at
    /// its deadline.
    pub fn poll(&mut self, now: u64) -> Step {
        if now < self.due {
            return Step::default();
        }
        match self.state {
            State::Init | State::Selecting => self.discover(now),
            State::Requesting => {
                if self.tries > REQUEST_RETRIES {
                    self.restart(now);
                    return self.discover(now);
                }
                let (address, server) = self.offer.expect("an offer while requesting");
                self.due = now.saturating_add(backoff_ms(self.tries));
                self.tries += 1;
                Step { send: Some(Send::Request(Request { requested: Some(address), server_id: Some(server), ciaddr: None, to: To::Broadcast })), event: None }
            }
            State::Bound | State::Renewing | State::Rebinding => self.renew(now),
        }
    }

    /// At or past T1, T2 or the lease's end.
    fn renew(&mut self, now: u64) -> Step {
        let h = self.held.expect("a lease while bound");
        if now >= h.end {
            self.held = None;
            self.restart(now);
            let mut step = self.discover(now);
            step.event = Some(Event::Lost(Lost::Expired));
            return step;
        }
        let (state, to, next) = if now >= h.t2 { (State::Rebinding, To::Broadcast, h.end) } else { (State::Renewing, To::Server(h.lease.server), h.t2) };
        // Renewing and rebinding are an exchange each, with an id of its
        // own (RFC 2131 section 4.4.5); a retry within one keeps it.
        if state != self.state {
            self.state = state;
            self.next_xid();
        }
        self.due = now.saturating_add(((next - now) / 2).max(RENEW_RETRY_MIN_MS)).min(next);
        let request = Request { requested: None, server_id: None, ciaddr: Some(h.lease.config.address), to };
        Step { send: Some(Send::Request(request)), event: None }
    }

    /// Called with each reply [`parse_reply`] read for this client.
    pub fn on_reply(&mut self, now: u64, r: &Reply) -> Step {
        match (self.state, r.kind) {
            (State::Selecting, Kind::Offer) => {
                let Some(server) = r.server else {
                    return Step::default();
                };
                self.state = State::Requesting;
                self.offer = Some((r.address, server));
                self.tries = 0;
                self.due = now;
                self.poll(now)
            }
            (State::Requesting, Kind::Ack) => {
                let (address, server) = self.offer.expect("an offer while requesting");
                if r.address != address || r.server.is_some_and(|s| s != server) {
                    return Step::default();
                }
                match self.take(now, r, server) {
                    Ok(lease) => Step { send: None, event: Some(Event::Bound(lease)) },
                    Err(why) => {
                        self.restart(now.saturating_add(REFUSED_WAIT_MS));
                        Step { send: None, event: Some(Event::Refused(why)) }
                    }
                }
            }
            (State::Requesting, Kind::Nak) => {
                if r.server.is_some_and(|s| Some(s) != self.offer.map(|o| o.1)) {
                    return Step::default();
                }
                self.restart(now.saturating_add(NAK_WAIT_MS));
                Step::default()
            }
            (State::Renewing | State::Rebinding, Kind::Ack) => {
                let old = self.held.expect("a lease while renewing");
                if r.address != old.lease.config.address {
                    return Step::default();
                }
                let server = r.server.unwrap_or(old.lease.server);
                match self.take(now, r, server) {
                    Ok(lease) => Step { send: None, event: Some(Event::Renewed { lease, changed: lease.config != old.lease.config || lease.server != old.lease.server }) },
                    Err(why) => Step { send: None, event: Some(Event::Refused(why)) },
                }
            }
            (State::Renewing | State::Rebinding, Kind::Nak) => {
                // A renewal asks the lease's server alone, so only its NAK
                // ends the lease; a rebinding asks any server, and any may
                // answer.
                let server = self.held.expect("a lease while renewing").lease.server;
                if self.state == State::Renewing && r.server != Some(server) {
                    return Step::default();
                }
                self.held = None;
                self.restart(now);
                let mut step = self.discover(now);
                step.event = Some(Event::Lost(Lost::Nak));
                step
            }
            _ => Step::default(),
        }
    }

    /// Binds the lease an ACK gives, if it is usable: the state BOUND and
    /// the next poll at T1.
    fn take(&mut self, now: u64, r: &Reply, server: Ip) -> Result<Lease, Refusal> {
        let mask = r.mask.ok_or(Refusal::NoMask)?;
        let seconds = r.lease.ok_or(Refusal::NoLeaseTime)?;
        if seconds < MIN_LEASE_S {
            return Err(Refusal::TooShort);
        }
        let config = Config::checked(r.address, mask, r.router, r.dns).map_err(Refusal::Values)?;
        let lease = Lease { config, server, seconds };
        let (t1, t2, end) = if seconds == INFINITE {
            (u64::MAX, u64::MAX, u64::MAX)
        } else {
            let secs = u64::from(seconds);
            let (t1, t2) = match (r.t1, r.t2) {
                (Some(a), Some(b)) if a < b && b < seconds => (u64::from(a), u64::from(b)),
                _ => (secs / 2, secs * 7 / 8),
            };
            let at = |s: u64| now.saturating_add(s * SEC);
            (at(t1), at(t2), at(secs))
        };
        self.held = Some(Held { lease, t2, end });
        self.state = State::Bound;
        self.offer = None;
        self.tries = 0;
        self.due = t1;
        Ok(lease)
    }
}

/// Writes the fixed fields and the cookie, and returns where the options
/// start.
fn header(out: &mut [u8; MESSAGE_LEN], xid: u32, mac: &[u8; 6], ciaddr: Option<Ip>) -> usize {
    out.fill(0);
    out[0] = 1; // BOOTREQUEST
    out[1] = 1; // Ethernet
    out[2] = 6;
    out[4..8].copy_from_slice(&xid.to_be_bytes());
    if let Some(ip) = ciaddr {
        out[12..16].copy_from_slice(&ip);
    }
    out[28..34].copy_from_slice(mac);
    out[FIXED..FIXED + 4].copy_from_slice(&COOKIE);
    FIXED + 4
}

fn option(out: &mut [u8], at: usize, code: u8, body: &[u8]) -> usize {
    out[at] = code;
    out[at + 1] = body.len() as u8;
    out[at + 2..at + 2 + body.len()].copy_from_slice(body);
    at + 2 + body.len()
}

/// A DISCOVER: message type 1 and the parameters asked for.
pub fn build_discover(out: &mut [u8; MESSAGE_LEN], xid: u32, mac: &[u8; 6]) {
    let at = header(out, xid, mac, None);
    let at = option(out, at, 53, &[1]);
    let at = option(out, at, 55, &PARAMETERS);
    out[at] = 255;
}

/// A REQUEST: message type 3, `ciaddr` and options 50 and 54 as `req` says,
/// and the parameters asked for.
pub fn build_request(out: &mut [u8; MESSAGE_LEN], xid: u32, mac: &[u8; 6], req: &Request) {
    let mut at = header(out, xid, mac, req.ciaddr);
    at = option(out, at, 53, &[3]);
    if let Some(ip) = req.requested {
        at = option(out, at, 50, &ip);
    }
    if let Some(ip) = req.server_id {
        at = option(out, at, 54, &ip);
    }
    at = option(out, at, 55, &PARAMETERS);
    out[at] = 255;
}
