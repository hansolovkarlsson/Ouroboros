//! `netd` - the network server, the eighth userland program and the fourth
//! protected server (task slot [`syscall_abi::NET_TASK`], 4). It drives the
//! kernel's virtio-net NIC entirely from EL0 through the gated
//! `NET_SEND`/`NET_RECV`/`NET_MAC` syscalls - the DMA-owning driver stays in
//! the kernel (no IOMMU), the protocol stack lives here, the `fsd`/`BLOCK_*`
//! pattern.
//!
//! Stage 2b: real ARP + IPv4 + ICMP, exposed as a `NETOP_PING` request over
//! IPC (the `FSOP_*` shape). A client (the shell's `ping` command) sends a
//! target IPv4; `netd` ARP-resolves it, sends an ICMP echo request, waits
//! for the reply, and answers with a `NET_PING_*` status. Everything is
//! hand-rolled fixed-buffer (the ACPI/FAT32/virtio precedent) - no crates,
//! no allocator. Its heap region holds two things at fixed places: `cpu`'s
//! program read buffer (`cpu_spawn`, since 2026-10-17) and, past it, the
//! tables the event loop keeps for the whole boot (`Tables`, since
//! 2026-11-11, off `serve`'s frame).
//!
//! Scope, deliberate: **guest-initiated ping only**. Replying to a host's
//! ping needs an asynchronous receive loop (the poll/select gap), out of
//! scope here. The address, mask, gateway and DNS server come from
//! `/etc/net` (`netconf`, since 2026-11-15); with no such file they are
//! QEMU user networking's, `10.0.2.15` on a /24, as they always were.
//! DHCP is future work.
//!
//! Built like every userland program: `aarch64-unknown-none`, release-only,
//! the shared `programs/linker.ld`, staged as `\EFI\ORBS\NETD.BIN`.

#![no_std]
#![no_main]

mod held;

use core::arch::asm;
use core::cell::Cell;
use core::panic::PanicInfo;

// A slot's state and the rules for when it is freed live in `dialslots`,
// host-tested; `DialState` is the name this file has always used for it.
use dialslots::{seq_gt, OnClose, OnSegment, Owner, Reap, State as DialState};

/// The configuration with no `/etc/net`: QEMU user networking's, with our
/// IPv4 derived from the NIC's MAC (cluster Phase 1d) so two guests on a
/// shared L2 link get distinct addresses with no config channel: the last octet
/// is the MAC's last octet. The QEMU-default MAC (`…:56`) maps to `.15` -
/// SLIRP's DHCP lease - so every existing SLIRP-based run (ping/resolve/fetch,
/// and the export gateway's `hostfwd`, all of which target `.15`) is unchanged;
/// a two-VM socket-net target assigns distinct MACs (`…:0a`/`…:0b` -> `.10`/`.11`).
/// No NIC -> `.15` (the value is never used without a NIC anyway).
fn default_netconf() -> netconf::Config {
    let packed = syscall(syscall_abi::NET_MAC, 0);
    let last = if packed == syscall_abi::NET_ERROR {
        15
    } else {
        let b = (packed >> 40) as u8; // mac[5]
        if b == 0x56 {
            15
        } else {
            b
        }
    };
    netconf::Config::slirp(last)
}

/// This machine's network configuration, set at start ([`load_netconf`])
/// and read from everywhere a frame is built or judged. Four words and two
/// flags, atomics so that no `unsafe` and no parameter through sixty
/// functions is needed. They change at a reload after `mount -a`
/// ([`reload_after_mount`]), and on a machine whose `/etc/net` asks for
/// DHCP, whenever a lease is bound, renewed with a change, or lost
/// ([`dhcp_pass`]). An address is stored big-endian; 0 in the gateway or the DNS
/// server is "none", which no file can name (`netconf::parse` refuses it).
///
/// **`NET_BOUND` false with `NET_SET` true is a machine with no address**:
/// `/etc/net` asks for DHCP and no lease is held
/// (`docs/roadmap/roadmap-dhcp.md`, D2). [`netconf_now`] and [`our_ip`]
/// answer `None` then, and every caller says what it does with none, so no
/// frame is built from an address the machine was not given.
static NET_SET: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static NET_BOUND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// `/etc/net` asks for DHCP: the serve loop runs a client ([`dhcp_pass`]).
static NET_DHCP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static NET_ADDRESS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NET_MASK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NET_GATEWAY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NET_DNS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

fn set_netconf(c: &netconf::Config) {
    use core::sync::atomic::Ordering::Relaxed;
    NET_ADDRESS.store(u32::from_be_bytes(c.address), Relaxed);
    NET_MASK.store(u32::from_be_bytes(c.mask), Relaxed);
    NET_GATEWAY.store(c.gateway.map_or(0, u32::from_be_bytes), Relaxed);
    NET_DNS.store(c.dns.map_or(0, u32::from_be_bytes), Relaxed);
    NET_SET.store(true, Relaxed);
    NET_BOUND.store(true, Relaxed);
}

/// No address: a file asking for DHCP before its lease, or after one is
/// lost.
fn set_unbound() {
    use core::sync::atomic::Ordering::Relaxed;
    NET_SET.store(true, Relaxed);
    NET_BOUND.store(false, Relaxed);
}

/// The configuration in force, `None` while the machine has no address.
/// Before [`load_netconf`] has run it is the one for no file, so nothing
/// reads zeros.
fn netconf_now() -> Option<netconf::Config> {
    use core::sync::atomic::Ordering::Relaxed;
    if !NET_SET.load(Relaxed) {
        return Some(default_netconf());
    }
    if !NET_BOUND.load(Relaxed) {
        return None;
    }
    let some = |v: u32| if v == 0 { None } else { Some(v.to_be_bytes()) };
    Some(netconf::Config {
        address: NET_ADDRESS.load(Relaxed).to_be_bytes(),
        mask: NET_MASK.load(Relaxed).to_be_bytes(),
        gateway: some(NET_GATEWAY.load(Relaxed)),
        dns: some(NET_DNS.load(Relaxed)),
    })
}

/// Our IPv4 address, `None` while there is none.
fn our_ip() -> Option<[u8; 4]> {
    netconf_now().map(|c| c.address)
}

/// The DNS server names are asked of, if the configuration has one.
fn dns_server() -> Option<[u8; 4]> {
    netconf_now().and_then(|c| c.dns)
}

/// Where this machine's network configuration is read from.
const NETCONF_PATH: &[u8] = b"/etc/net";

fn log_ip(ip: &[u8; 4]) {
    for (i, b) in ip.iter().enumerate() {
        if i != 0 {
            log(b".");
        }
        log_dec(u64::from(*b));
    }
}

/// Reads `/etc/net` and sets the configuration, saying in one line what it
/// is and where it came from. Called from [`load_auth`] after its reads,
/// which have by then waited out the disk's mount or found there is no
/// disk: at start, and again by [`reload_after_mount`].
///
/// **It does not wait for a mount itself.** `load_auth` holds the one
/// retry budget for that (its comment says why there is one and not one a
/// read), so `NO_FS` here is taken as "nothing is mounted" at once. The
/// other transient answers (a full mailbox, a server mid-restart) are asked
/// again for up to five retries' time, by a [`LoadBudget`] as `load_auth`'s
/// are. A disk that mounts later, by `mount -a`, is read when `fsd` says so
/// ([`reload_after_mount`]); until 2026-11-22 nothing read either file
/// again, and the machine kept the defaults and no cluster identity.
///
/// **Every way of not having a usable file ends in the configuration for
/// no file**, each with its own words: the file absent or nothing mounted
/// (ordinary, and no warning), the file not read, and the file refused. A
/// refused file is refused whole (`netconf::parse`): the line says why,
/// and which line of the file where one is to blame.
///
/// The file is read until a read returns nothing, as `read_registry` reads:
/// a read may return fewer bytes than asked without being the end, and a
/// file cut short could still parse, to an address nobody wrote.
///
/// Answers whether the read went unanswered ([`transient_fs_failure`]:
/// nothing mounted, `fsd` mid-restart, a full mailbox), for
/// [`Auth::unanswered`].
fn load_netconf() -> bool {
    let mut buf = [0u8; netconf::MAX_FILE + 1];
    let mut budget = LoadBudget::new(NETCONF_WAIT_US);
    let mut len = 0usize;
    let n = loop {
        let r = read_file_chunk(As::FirstParty, NETCONF_PATH, 0, len as u64, &mut buf[len..]);
        if r != syscall_abi::NO_FS && transient_fs_failure(r) && budget.pause() {
            continue;
        }
        if r >= syscall_abi::FS_ERR_MIN {
            break r;
        }
        len += (r as usize).min(buf.len() - len);
        // The end of the file, or a buffer full: one byte more than the
        // longest file taken, so a longer file is refused as too long.
        if r == 0 || len == buf.len() {
            break len as u64;
        }
    };
    let mut config = default_netconf();
    let source: &[u8] = if n == syscall_abi::FS_ERR_NOT_FOUND {
        b" (no /etc/net: the defaults)"
    } else if n == syscall_abi::NO_FS {
        b" (nothing mounted to read /etc/net from: the defaults)"
    } else if n >= syscall_abi::FS_ERR_MIN {
        b" (WARNING: /etc/net could not be read: the defaults)"
    } else {
        match netconf::parse(&buf[..len]) {
            Ok(netconf::File::Static(c)) => {
                config = c;
                b" (from /etc/net)"
            }
            // No address until a lease is bound (D2): the serve loop's
            // client asks, and `dhcp_pass` says the address when it has one.
            Ok(netconf::File::Dhcp) => {
                // Read again by a reload while the client runs: the client,
                // and any lease it holds, go on as they were. Unbinding here
                // would leave a bound client whose renewal changes nothing
                // to set the address again (the review of DHCP step 4).
                if !NET_DHCP.load(core::sync::atomic::Ordering::Relaxed) {
                    set_unbound();
                    NET_DHCP.store(true, core::sync::atomic::Ordering::Relaxed);
                    log(b"netd: /etc/net asks for an address by DHCP\r\n");
                }
                return transient_fs_failure(n);
            }
            Err(e) => {
                log(b"netd: WARNING /etc/net is refused: ");
                let (why, line) = netconf_why(e);
                log(why);
                if let Some(line) = line {
                    log(b", at line ");
                    log_dec(u64::from(line));
                }
                log(b"\r\n");
                b" (the defaults)"
            }
        }
    };
    set_netconf(&config);
    NET_DHCP.store(false, core::sync::atomic::Ordering::Relaxed);
    log_config(&config);
    log(source);
    log(b"\r\n");
    transient_fs_failure(n)
}

/// Why a configuration was refused, in words, and the file's line if one
/// is to blame: for a refused `/etc/net` and a refused DHCP answer alike.
fn netconf_why(e: netconf::Error) -> (&'static [u8], Option<u32>) {
    match e {
        netconf::Error::TooLong => (b"it is longer than 512 bytes", None),
        netconf::Error::NotKeyValue { line } => (b"not a key and one value", Some(line)),
        netconf::Error::UnknownKey { line } => (b"a key that is not address, mask, gateway or dns", Some(line)),
        netconf::Error::Repeated { line } => (b"a key given twice", Some(line)),
        netconf::Error::NotAnAddress { line } => (b"a value that is not an address", Some(line)),
        netconf::Error::NoAddress => (b"it has no address line", None),
        netconf::Error::NoMask => (b"it has no mask line", None),
        netconf::Error::BadMask => (b"its mask is not ones then zeros", None),
        netconf::Error::BadAddress => (b"its address is none a machine on that subnet can have", None),
        netconf::Error::BadGateway => (b"its gateway is not another machine on the address's subnet", None),
        netconf::Error::BadDns => (b"its dns is not another machine's address", None),
        netconf::Error::DhcpNotAlone { line } => (b"a line beside address dhcp", Some(line)),
    }
}

/// The DHCP client's turn, once a pass of the serve loop with a NIC
/// (`docs/roadmap/roadmap-dhcp.md`): the replies [`Backlog::keep_dhcp`] set
/// aside handed to it, then its clock asked. What it answers is done by
/// [`dhcp_step`]. Its timers need no wake of their own: the shortest is
/// 4 s, and the supervisor's health ping wakes this loop every 64 ticks.
///
/// The client is made by the first pass after a file asking for DHCP is
/// read, and dropped by the first after a reload reads one that does not
/// ask (the reload has set the address that file names).
fn dhcp_pass(mac: &[u8; 6], t: &mut Tables) {
    if !NET_DHCP.load(core::sync::atomic::Ordering::Relaxed) {
        t.dhcp = None;
        return;
    }
    // Out of the tables while it runs, so a step may use them.
    let mut client = t.dhcp.take().unwrap_or_else(|| dhcp::Client::new(*mac, dhcp_xid(mac)));
    let mut msg = [0u8; DHCP_MSG_MAX];
    while let Some(n) = t.backlog.take_dhcp(&mut msg) {
        if let Some(r) = dhcp::parse_reply(&msg[..n], client.xid(), mac) {
            let step = client.on_reply(now_ms(), &r);
            dhcp_step(mac, &client, step, t);
        }
    }
    let step = client.poll(now_ms());
    dhcp_step(mac, &client, step, t);
    t.dhcp = Some(client);
}

/// The time in the client's unit, milliseconds, from the tick count.
fn now_ms() -> u64 {
    now().saturating_mul(syscall_abi::TICK_MS)
}

/// The first transaction id: from the kernel's generator, or where it has
/// none (Parallels) from the MAC and the clock, which only has to differ
/// from a neighbour's.
fn dhcp_xid(mac: &[u8; 6]) -> u32 {
    let mut b = [0u8; 4];
    if syscall4(syscall_abi::RANDOM, b.as_mut_ptr() as u64, 4, 0, 0) == 4 {
        return u32::from_be_bytes(b);
    }
    u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]) ^ (syscall(syscall_abi::MONOTONIC_US, 0) as u32)
}

/// Does what one client step says: the configuration changed first (so a
/// lost lease's connections are reset from the address they were made at),
/// then the message sent.
fn dhcp_step(mac: &[u8; 6], client: &dhcp::Client, step: dhcp::Step, t: &mut Tables) {
    match step.event {
        Some(dhcp::Event::Bound(lease)) => {
            set_netconf(&lease.config);
            log_config(&lease.config);
            log_lease(&lease);
        }
        Some(dhcp::Event::Renewed { lease, changed: true }) => {
            // A connection is made at an address: one the machine no longer
            // has is reset from it now, as a lost lease's are, rather than
            // left to wait out its peer's timers.
            if our_ip() != Some(lease.config.address) {
                reset_all(mac, t);
            }
            set_netconf(&lease.config);
            log(b"netd: the lease changed: ");
            log_config(&lease.config);
            log_lease(&lease);
        }
        Some(dhcp::Event::Renewed { changed: false, .. }) | None => {}
        Some(dhcp::Event::Lost(why)) => {
            reset_all(mac, t);
            set_unbound();
            log(match why {
                dhcp::Lost::Nak => b"netd: the DHCP server took the lease back: no address, every connection reset; asking again\r\n",
                dhcp::Lost::Expired => b"netd: the lease ended unrenewed: no address, every connection reset; asking again\r\n",
            });
        }
        Some(dhcp::Event::Refused(why)) => {
            log(b"netd: WARNING a DHCP answer is not used: ");
            match why {
                dhcp::Refusal::NoMask => log(b"it has no mask"),
                dhcp::Refusal::NoLeaseTime => log(b"it has no lease time"),
                dhcp::Refusal::TooShort => log(b"its lease is under a minute"),
                dhcp::Refusal::Values(e) => log(netconf_why(e).0),
            }
            log(b"\r\n");
        }
    }
    let Some(what) = step.send else {
        return;
    };
    let mut msg = [0u8; dhcp::MESSAGE_LEN];
    let (src, dst) = match what {
        dhcp::Send::Discover => {
            dhcp::build_discover(&mut msg, client.xid(), mac);
            ([0u8; 4], None)
        }
        dhcp::Send::Request(req) => {
            dhcp::build_request(&mut msg, client.xid(), mac, &req);
            let dst = match req.to {
                dhcp::To::Broadcast => None,
                dhcp::To::Server(ip) => Some(ip),
            };
            (req.ciaddr.unwrap_or([0u8; 4]), dst)
        }
    };
    // A renewal goes to the server by its own MAC; one that does not answer
    // ARP is not reached, and the client's next deadline asks again.
    let (dst_ip, dst_mac) = match dst {
        None => ([255u8; 4], [0xffu8; 6]),
        Some(ip) => match next_hop(&ip).and_then(|hop| arp_resolve(mac, &hop, &mut t.backlog)) {
            Some(m) => (ip, m),
            None => return,
        },
    };
    let _ = send(&dhcp_frame(mac, &dst_mac, &src, &dst_ip, &msg));
}

/// ` (a lease from S for N s)` and the line's end.
fn log_lease(lease: &dhcp::Lease) {
    log(b" (a lease from ");
    log_ip(&lease.server);
    if lease.seconds == dhcp::INFINITE {
        log(b" that does not end)\r\n");
    } else {
        log(b" for ");
        log_dec(u64::from(lease.seconds));
        log(b" s)\r\n");
    }
}

/// A DHCP message in its frame: UDP from the client's port to the server's,
/// the UDP checksum 0 (optional on IPv4, as the DNS frame sends it).
fn dhcp_frame(mac: &[u8; 6], dst_mac: &[u8; 6], src: &[u8; 4], dst: &[u8; 4], msg: &[u8; dhcp::MESSAGE_LEN]) -> [u8; 14 + 20 + 8 + dhcp::MESSAGE_LEN] {
    const IP_LEN: usize = 20;
    const UDP_LEN: usize = 8;
    let mut out = [0u8; 14 + IP_LEN + UDP_LEN + dhcp::MESSAGE_LEN];
    out[0..6].copy_from_slice(dst_mac);
    out[6..12].copy_from_slice(mac);
    out[12..14].copy_from_slice(&[0x08, 0x00]);
    let ip = 14;
    out[ip] = 0x45;
    out[ip + 2..ip + 4].copy_from_slice(&((IP_LEN + UDP_LEN + dhcp::MESSAGE_LEN) as u16).to_be_bytes());
    out[ip + 8] = 64; // TTL
    out[ip + 9] = 17; // UDP
    out[ip + 12..ip + 16].copy_from_slice(src);
    out[ip + 16..ip + 20].copy_from_slice(dst);
    let ipc = ip_checksum(&out[ip..ip + IP_LEN]);
    out[ip + 10..ip + 12].copy_from_slice(&ipc.to_be_bytes());
    let udp = ip + IP_LEN;
    out[udp..udp + 2].copy_from_slice(&dhcp::CLIENT_PORT.to_be_bytes());
    out[udp + 2..udp + 4].copy_from_slice(&dhcp::SERVER_PORT.to_be_bytes());
    out[udp + 4..udp + 6].copy_from_slice(&((UDP_LEN + dhcp::MESSAGE_LEN) as u16).to_be_bytes());
    out[udp + 8..].copy_from_slice(msg);
    out
}

/// A lost lease's connections (D3), reset while the address they were made
/// at can still be written: the server's own connections and every
/// `/net/tcp` connection get a RST, and the remote mounts and held
/// sessions are closed as a give-up closes them, their callers answered as
/// for a peer gone. A listener is kept: it takes connections again at the
/// next lease's address.
fn reset_all(mac: &[u8; 6], t: &mut Tables) {
    for slot in t.conns.iter_mut() {
        if let Some(c) = slot.as_ref() {
            send_seg(mac, c, TCP_RST | TCP_ACK, false, &[]);
            *slot = None;
        }
    }
    let open = |s: DialState| matches!(s, DialState::Connecting | DialState::Accepting | DialState::Established | DialState::Closing);
    for d in t.dials.iter_mut().flatten() {
        if open(d.state) {
            d.give_up(mac, &mut t.frame);
        }
    }
    for r in t.remotes.iter_mut().flatten() {
        if open(r.state) {
            r.give_up(mac, &mut t.frame);
        }
    }
    for r in t.sessions.iter_mut().flatten() {
        if open(r.state) {
            r.give_up(mac, &mut t.frame);
        }
    }
}

/// `netd: address A/P, gateway G, dns D`, the start of the line every
/// configuration is said by; the caller ends it with where it came from.
fn log_config(config: &netconf::Config) {
    log(b"netd: address ");
    log_ip(&config.address);
    log(b"/");
    log_dec(u64::from(config.prefix()));
    log(b", gateway ");
    match config.gateway {
        Some(g) => log_ip(&g),
        None => log(b"none"),
    }
    log(b", dns ");
    match config.dns {
        Some(d) => log_ip(&d),
        None => log(b"none"),
    }
}
/// A fixed ephemeral UDP source port for DNS queries (one query at a time).
const DNS_SRC_PORT: u16 = 0x8000;
/// The DNS transaction id we send and match on the reply.
const DNS_ID: u16 = 0x4f42; // "OB"
/// Base of our ephemeral TCP source-port range and the base initial sequence
/// number. A single client connection is live at a time, but the remote-mount
/// client (cluster Phase 1c) opens many *back to back* - one per verb - and a
/// reused (port, ISN) 4-tuple collides with the peer's lingering TIME_WAIT
/// socket (the SYN is dropped until it expires; observed as intermittent stalls).
/// So `next_src_port` rotates the source port per connection, giving each a
/// fresh 4-tuple. `TCP_SRC_PORT` remains the base of that range.
const TCP_SRC_PORT: u16 = 0xc000;
const TCP_ISN: u32 = 0x0000_1000;

/// Pick an ephemeral source port that varies per connection, so back-to-back
/// client connections use distinct 4-tuples and never land on the peer's
/// lingering TIME_WAIT socket. Derived from the microsecond clock rather than a
/// counter (a zero-init `static` would need `.bss`, which the userland loader
/// doesn't support); successive `tcp_get`s are a full round trip apart, so the
/// clock has always advanced between them. The window is
/// [`REMOTE_PORT_WINDOW`], stated once: `remote_src_port` slices the SAME
/// range per parking slot, and a second definition of it would let a narrowed
/// window here hand out ports the slices no longer cover.
fn next_src_port() -> u16 {
    TCP_SRC_PORT.wrapping_add((now_us() % REMOTE_PORT_WINDOW as u64) as u16)
}
/// TCP flag bits.
const TCP_FIN: u8 = 0x01;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const TCP_PSH: u8 = 0x08;
const TCP_ACK: u8 = 0x10;
/// A fixed ICMP echo identifier - `netd` has no static state to count from,
/// and one outstanding ping at a time makes a fixed id/seq sufficient.
const ICMP_ID: u16 = 0x4f42; // "OB"
const ICMP_SEQ: u16 = 1;
/// ICMP echo payload length (bytes appended after the 8-byte ICMP header).
const PAYLOAD: usize = 32;

/// The TCP port `netd`'s HTTP server listens on, and a fixed server-side
/// initial sequence number (one server connection at a time, so fixed
/// suffices - the same reasoning as the client's `TCP_ISN`).
const SERVER_PORT: u16 = 80;
const SERVER_ISN: u32 = 0x0002_0000;
/// How many concurrent server connections `netd` can hold at once (a browser
/// opens several for one page). Bounded because each `TcpConn` carries a
/// ~2KB response-prefix buffer and they all live in `Tables`; a SYN
/// arriving with no free slot is REFUSED with a RST (since sessions, 2026-09-07:
/// a drop meant a hang for as long as a session held the table).
const MAX_CONNS: usize = 4;
/// How many of those may be SESSIONS (`NP_SESSION`, docs/roadmap/roadmap-fid-verbs.md
/// Decision 3) at once. One below `MAX_CONNS` on purpose: a session holds its
/// slot until the peer closes it or the idle reap takes it, so if every slot
/// could be a session, one-shot traffic (a plain request, a `cpu` run, the HTTP
/// server) would be shut out for as long as the peers cared to idle. The
/// (SESSION_MAX + 1)th session request - the FOURTH, as the gate asserts - is
/// refused with `FS_ERR_BUSY`, never by evicting a live session. A per-PEER share is not enforced: with two nodes there is one
/// peer each way, and starving is a three-node problem (ledgered).
const SESSION_MAX: usize = MAX_CONNS - 1;
/// A server connection with nothing in flight and no segment from its peer for
/// this long is reaped with a RST: 30 s at 20 ms per tick. This is what bounds
/// a session whose peer died without a FIN (and, since 2026-09-07, an HTTP or
/// one-shot 9P connection whose peer never sent a request or never finished
/// closing - the same leak, which nothing bounded before). A `cpu` run's
/// connection is under it too since 2026-11-12: neither side speaks while
/// the command runs, so `netd` probes the caller ([`RUN_PROBE_TICKS`]) and a
/// live one's answers are the segments this timer counts. Until then a run
/// was exempt, and a caller that vanished with no FIN and no RST left its
/// command running for good (the review of #437).
const CONN_IDLE_TICKS: u64 = 1500;
/// How long a run's connection stays quiet before `netd` probes its caller,
/// and the least between two probes: 5 s at 20 ms per tick, so a caller that
/// is there has five probes to answer one of before [`CONN_IDLE_TICKS`]
/// takes the connection, and a run costs one small segment each way every
/// five seconds.
const RUN_PROBE_TICKS: u64 = 250;
/// Max SACK blocks parsed from one segment's TCP options (RFC 2018 allows up
/// to 4 in the 40-byte option area, 3 alongside timestamps).
const MAX_SACK: usize = 4;

/// Full responses for the two failure cases.
const RESP_404: &[u8] =
    b"HTTP/1.0 404 Not Found\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nNot Found\r\n";
// An anonymous reader may not have this file (it is served as `nobody`, never
// as root - see `As::Anonymous`). 403 rather than 404: the file is there.
const RESP_403: &[u8] =
    b"HTTP/1.0 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nForbidden\r\n";
const RESP_503: &[u8] = b"HTTP/1.0 503 Service Unavailable\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nNo filesystem mounted\r\n";
// Only GET and HEAD are implemented; any other method gets a 405 with an
// Allow header naming the two that work (RFC 7231 requires Allow on a 405).
const RESP_405: &[u8] = b"HTTP/1.0 405 Method Not Allowed\r\nAllow: GET, HEAD\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nMethod Not Allowed\r\n";

/// One file chunk / one TCP body segment - kept under the 1460 MSS so each
/// `NP_READ` (bulk) maps to at most one segment (a segment may be smaller when
/// the peer's remaining window is tighter - see `pump_send`).
const SERVE_CHUNK: usize = 1400;

/// TCP congestion control (Reno), all in bytes. The segment size used for
/// cwnd accounting is `SERVE_CHUNK`; the send window is `min(cwnd, peer
/// window)`. `cwnd` starts at `INIT_CWND` and grows per ACK - by ~`MSS` per
/// ACK in slow start (cwnd < ssthresh), by ~`MSS` per RTT in congestion
/// avoidance - and is cut on loss: halved to `ssthresh` on a fast
/// retransmit, dropped to one segment (back to slow start) on an RTO.
/// Capped at `MAX_CWND` (the 16-bit TCP window ceiling - no window scaling
/// is negotiated). On lossless SLIRP cwnd just ramps to the peer window and
/// stays, so the visible effect is the slow-start ramp at the start of a
/// transfer (the initial burst is `INIT_CWND`, not the whole peer window);
/// the reduction paths need injected loss to exercise.
const MSS: u32 = SERVE_CHUNK as u32;
const INIT_CWND: u32 = 4 * MSS;
const INIT_SSTHRESH: u32 = 0xFFFF;
const MIN_CWND: u32 = 2 * MSS;
const MAX_CWND: u32 = 0xFFFF;

/// TCP retransmit-timeout tuning, in `now()` ticks (a tick is 20ms). The RTO
/// is now *estimated per connection* from the measured round-trip time (RFC
/// 6298 - see `TcpConn::update_rtt`), not fixed: `RTO_INIT_TICKS` (~1s, the
/// RFC's initial value) is used until the first RTT sample, then the estimate
/// clamped to `[RTO_MIN_TICKS, RTO_MAX_TICKS]`. It still doubles per
/// consecutive firing up to a cap and gives up (RST + close) after
/// `RTO_MAX_RETRIES`. `RTO_POLL_MS` is how long `NET_WAIT` sleeps while data
/// is unacked, so netd wakes to check the timer even if the peer is silent.
/// `RTO_MIN_TICKS` matches `RTO_POLL_MS` so a minimum-RTO timer fires at the
/// next poll rather than sitting idle; `RTO_MAX_TICKS` (2s) stays under the
/// supervisor's ~2.5s wedge threshold.
const RTO_INIT_TICKS: u64 = 50; // ~1s, RFC 6298 initial RTO (pre-sample)
const RTO_MIN_TICKS: u64 = 10; // 200ms, == RTO_POLL_MS
const RTO_MAX_TICKS: u64 = 100; // 2s
const RTO_MAX_RETRIES: u8 = 5;
const RTO_POLL_MS: u64 = 200;

/// The most frames one pass of `serve`'s loop takes off the NIC (each
/// `NET_RECV` that hands one over, a frame too long for the buffer
/// included) before it serves its mailbox and timers and goes back to
/// `NET_WAIT`. Linux's NAPI budget (`NAPI_POLL_WEIGHT`, 64). Unbounded, the
/// drain never ended while frames kept coming: on the Pi, a 15 s UDP flood
/// from the Mac had the supervisor call `netd` wedged four times and give
/// up on it for the boot (boot 42, 2026-11-17, `main`), since a pass that
/// never ends never reaches the wait that tells the supervisor `netd` is
/// alive (`supervisor::note_pass`).
const DRAIN_BUDGET: usize = 64;

/// The most frames too long for its buffer [`recv`] drops before it says
/// `None`, so a wait loop asking for one frame is not held in it by a run
/// of them. Its own bound, not [`DRAIN_BUDGET`]: `serve`'s drain counts
/// every frame against its budget itself ([`recv_one`]).
const RECV_SKIP_MAX: usize = 64;

/// The bytes a frame buffer here holds: [`Tables`]'s, and each kept frame's
/// in [`Backlog`]. A frame longer than this is none this stack sends or
/// expects (see [`recv`]).
const FRAME_BUF: usize = 1600;

/// The frames [`Backlog`] holds. A synchronous op waits about a second at
/// most a try; sixteen frames is a dial's, a session's and the servers'
/// traffic for that long on a quiet segment, and 25,600 bytes of the heap
/// region. A busier second loses the rest, counted.
const BACKLOG_FRAMES: usize = 16;

/// The frames a synchronous op's wait took off the NIC and was not waiting
/// for, kept for the serve loop, which hands each to [`on_frame`] once the
/// op returns ([`replay`]), oldest first.
///
/// Until 2026-11-22 those waits (an ARP resolve, a `ping`, a DNS lookup, a
/// `fetch`, and a `/net/tcp` `connect`'s ARP resolve, on the export path too)
/// threw every such frame away: a dial's data, a held session's ACK or FIN,
/// a SYN to the HTTP server or the export, a `cpu` run's keepalive answer.
/// Each cost its peer a retransmission. A frame is late now by as long as
/// the op took, and lost only when the backlog is full: [`recv`] takes the backlog as a required parameter, so no wait can
/// poll without keeping what it does not take.
///
/// In [`Tables`], in the heap region, never on a stack.
struct Backlog {
    frames: [[u8; FRAME_BUF]; BACKLOG_FRAMES],
    lens: [u16; BACKLOG_FRAMES],
    /// The oldest kept frame's index, and how many are kept.
    head: usize,
    count: usize,
    /// Frames refused for want of room since boot: [`after_wait`] reads it
    /// before and after each wait, and logs a wait that lost any.
    lost: u64,
    /// DHCP replies set aside for the serve loop's [`dhcp_pass`], their UDP
    /// payloads, oldest first: [`on_frame`] and a synchronous op's wait both
    /// keep one here ([`Backlog::keep_dhcp`]) rather than act on it, since
    /// the client lives in the serve loop's tables. A reply that finds no
    /// room is dropped; the server sends again.
    dhcp: [[u8; DHCP_MSG_MAX]; DHCP_INBOX],
    dhcp_lens: [u16; DHCP_INBOX],
    dhcp_count: usize,
}

/// The longest DHCP reply kept: RFC 2131's least a client must take (576
/// bytes of IP datagram) less the IP and UDP headers, with room to spare.
const DHCP_MSG_MAX: usize = 1024;
/// How many DHCP replies are kept between passes.
const DHCP_INBOX: usize = 2;

/// The UDP payload of `frame` if it is a DHCP reply, from the server's port
/// to the client's: IPv4 with a sound header length, UDP, not a fragment,
/// its UDP length within the frame. Whose it is (the transaction id and the
/// hardware address) is `dhcp::parse_reply`'s to judge.
fn dhcp_reply_payload(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() < 14 + 20 + 8 || frame[12..14] != [0x08, 0x00] || frame[14] >> 4 != 4 || frame[23] != 17 {
        return None;
    }
    if u16::from_be_bytes([frame[20], frame[21]]) & 0x3fff != 0 {
        return None; // a fragment
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let udp = 14 + ihl;
    if ihl < 20 || frame.len() < udp + 8 {
        return None;
    }
    if u16::from_be_bytes([frame[udp], frame[udp + 1]]) != dhcp::SERVER_PORT || u16::from_be_bytes([frame[udp + 2], frame[udp + 3]]) != dhcp::CLIENT_PORT {
        return None;
    }
    let len = u16::from_be_bytes([frame[udp + 4], frame[udp + 5]]) as usize;
    if len < 8 || frame.len() < udp + len {
        return None;
    }
    Some(&frame[udp + 8..udp + len])
}

impl Backlog {
    fn new() -> Self {
        Backlog { frames: [[0u8; FRAME_BUF]; BACKLOG_FRAMES], lens: [0; BACKLOG_FRAMES], head: 0, count: 0, lost: 0, dhcp: [[0u8; DHCP_MSG_MAX]; DHCP_INBOX], dhcp_lens: [0; DHCP_INBOX], dhcp_count: 0 }
    }

    /// Sets a DHCP reply aside for [`dhcp_pass`]: `true` when `frame` was one,
    /// kept or (no room, or longer than [`DHCP_MSG_MAX`]) dropped, so the
    /// caller is done with it. Only while the client runs: on a machine
    /// whose address is in a file a DHCP reply is no one's, as before.
    fn keep_dhcp(&mut self, frame: &[u8]) -> bool {
        if !NET_DHCP.load(core::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        let Some(msg) = dhcp_reply_payload(frame) else {
            return false;
        };
        if self.dhcp_count < DHCP_INBOX && msg.len() <= DHCP_MSG_MAX {
            self.dhcp[self.dhcp_count][..msg.len()].copy_from_slice(msg);
            self.dhcp_lens[self.dhcp_count] = msg.len() as u16;
            self.dhcp_count += 1;
        }
        true
    }

    /// The oldest DHCP reply set aside, copied into `out` and given up; its
    /// length.
    fn take_dhcp(&mut self, out: &mut [u8; DHCP_MSG_MAX]) -> Option<usize> {
        if self.dhcp_count == 0 {
            return None;
        }
        let n = self.dhcp_lens[0] as usize;
        out[..n].copy_from_slice(&self.dhcp[0][..n]);
        self.dhcp.copy_within(1..self.dhcp_count, 0);
        self.dhcp_lens.copy_within(1..self.dhcp_count, 0);
        self.dhcp_count -= 1;
        Some(n)
    }

    /// Keep `frame` behind the others, or count it lost when there is no
    /// room. The oldest are kept and the newest refused: a refused frame is
    /// one its sender retransmits, as before the backlog, and the frames
    /// already kept are the ones longest unanswered.
    ///
    /// Only an IPv4 TCP segment is kept: after the ARP and echo requests
    /// [`recv`] answers itself, it is the one frame [`on_frame`] acts on.
    /// Anything else (IPv6 neighbour discovery, mDNS, a broadcast) is
    /// dropped as it always was, and does not take a TCP segment's room or
    /// count as lost (the review of #503).
    fn keep(&mut self, frame: &[u8]) {
        if self.keep_dhcp(frame) {
            return;
        }
        if frame.len() < 34 || frame[12..14] != [0x08, 0x00] || frame[23] != 6 {
            return;
        }
        if self.count == BACKLOG_FRAMES || frame.len() > FRAME_BUF {
            self.lost += 1;
            return;
        }
        let i = (self.head + self.count) % BACKLOG_FRAMES;
        self.frames[i][..frame.len()].copy_from_slice(frame);
        self.lens[i] = frame.len() as u16;
        self.count += 1;
    }

    /// The oldest kept frame, copied into `out` and given up; its length.
    /// `None` when none is kept, or (never here: every caller passes a
    /// `FRAME_BUF` buffer) when `out` is too short for it, which keeps it.
    fn take(&mut self, out: &mut [u8]) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let i = self.head;
        let n = self.lens[i] as usize;
        // Checked before the frame is given up, so a short `out` leaves it
        // kept, not lost uncounted.
        out.get_mut(..n)?.copy_from_slice(&self.frames[i][..n]);
        self.head = (self.head + 1) % BACKLOG_FRAMES;
        self.count -= 1;
        Some(n)
    }
}

/// A tick in microseconds (`MONOTONIC_US`'s unit), for converting an
/// estimated RTO in µs to `now()` ticks.
const TICK_US: u64 = 20_000;
/// The RTO's clock-granularity floor `G` (RFC 6298's `max(G, 4*RTTVAR)`):
/// the 20ms tick the RTO deadline is measured in, so the variance term never
/// implies finer resolution than the timer actually has.
const RTT_G_US: u64 = TICK_US;

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    main()
}

fn main() -> ! {
    if cfg!(feature = "restart-rig") {
        log(b"netd: the restart rig's build: a ping of 192.0.2.250 faults it, of 192.0.2.251 spins it, of 192.0.2.252 spins it at NET_WAIT, of 192.0.2.249 reads a frame into 16 bytes\r\n");
    }
    log(b"netd: network server ready\r\n");
    let packed_mac = syscall(syscall_abi::NET_MAC, 0);
    if packed_mac == syscall_abi::NET_ERROR {
        log(b"netd: no NIC this boot - ping will report no network\r\n");
    }
    serve(packed_mac);
}


/// Bytes of `/etc/cluster/authorized` netd keeps.
///
/// About fourteen peers at 72 bytes a line. It lives in `Auth`, in `Tables`
/// (on `serve`'s frame until 2026-11-11), because that is where the rest of the auth config already lives and
/// this server has no allocator - and 1 KB against a fixed stack (the loader's
/// `STACK_PAGES`) that has hit its guard page five times is a deliberate,
/// measured choice rather than a comfortable one. A file
/// longer than this is REPORTED at boot rather than silently half-read: the
/// peers past the cut would simply not be authorized, which is safe and
/// invisible, and invisible is the half worth fixing.
const AUTHORIZED_MAX: usize = clusterkeys::AUTHORIZED_MAX;

/// Bytes of `/etc/cluster/users` netd reads: clusterkeys' `USERS_MAX`, the
/// bound its `lookup_user` judges wholeness by.
///
/// READ PER CLAIM, NOT HELD. It sat in `Auth` beside `authorized` first, and
/// the whole-run low-water mark (user-keys step 7) showed that resident KB on
/// `serve`'s frame cost every path, the client's park path during
/// `test-async-rmount` included: 3,088 bytes of headroom on `main`, 1,936
/// with it. Read in [`registry_lookup`]'s own frame, it is transient and on
/// the export path alone, and an edit takes effect at the next claim, as an
/// edit of `/etc/passwd` already does.
const USERS_MAX: usize = clusterkeys::USERS_MAX;

/// The cluster authentication config, loaded once from disk at boot (see
/// `docs/roadmap/roadmap-cluster-keys.md`). A *per-machine keypair*: this machine holds
/// its own private key and a list of the peer PUBLIC keys it accepts, so a
/// member is revoked by deleting a line rather than by re-keying everyone. A
/// machine with neither can neither serve nor dial. Read-only after startup. It was put in `Tables`
/// when userland had no `.bss` (the linker script asserted it empty, until
/// the loader's `.data`/`.bss` milestone), so it lives in the heap region and is
/// threaded (`&Auth`) through the event loop to the two leaves that need it -
/// the inbound gate (`handle_9p`) and the outbound signer (`handle_rmount`/
/// `handle_run`).
struct Auth {
    /// The no-exec lever: a machine may share its disk (mounts allowed) while
    /// refusing remote code execution (`NP_RUN`). Set by a `\NOEXEC` flag file.
    noexec: bool,
    /// This machine's own identity, its signing key expanded once at boot.
    /// `None` means this machine has no identity, and since the flag day there
    /// is no second format to fall back to: it can neither sign an outbound
    /// request nor sign a reply, so it neither dials nor serves.
    signing: Option<Identity>,
    /// `/etc/cluster/authorized`: the peers this machine accepts, by public key.
    /// Empty means no peer can be verified at all, which closes the export -
    /// fail-closed, and with the MAC'd format gone there is nothing it leaves
    /// unaffected.
    authorized: [u8; AUTHORIZED_MAX],
    authorized_len: usize,
    /// Whether any of the load's retried reads (`\NOEXEC`, the identity,
    /// the peers, `/etc/net`) ended unanswered: nothing mounted, `fsd`
    /// mid-restart, a full mailbox ([`transient_fs_failure`]). Such a load
    /// is read again when `fsd` says the root mounted
    /// ([`reload_after_mount`]). Any read and not one: until the review of
    /// this change only `/etc/net`'s `NO_FS` counted, so a load whose
    /// identity went unread, `/etc/net` then read, kept no identity for
    /// the boot.
    unanswered: bool,
}

/// A machine identity: the expanded signing key, and the seed it came from.
///
/// `SigningKey` for signing: expanding derives the public key with a scalar
/// multiplication, and doing that per frame would double the cost of every
/// signature for a value that never changes. The SEED is kept beside it for one
/// purpose: it is the secret input of every ephemeral X25519 key this machine
/// derives for a keyed session (Decision 6 of
/// docs/roadmap/roadmap-session-auth.md, the "machine private key" in
/// `SIG_DOMAIN_EPHEMERAL_*`'s hash). The two live in ONE `Option` so that "a key
/// but no seed", or the reverse, cannot be written: a separate seed field was
/// all zero on a machine with no key, and a caller that forgot to check would
/// have derived ephemerals from a public value (review of step 6).
struct Identity {
    key: ed25519::SigningKey,
    seed: [u8; ed25519::SECRET_LEN],
}

impl Auth {
    /// Whether this machine can serve an export request.
    ///
    /// Two conditions, and the second is the one that is easy to forget: it
    /// needs peers to verify against, AND an identity of its own, because a
    /// request gets a SIGNED reply - a machine that cannot sign refuses rather
    /// than answering unauthenticated (see `seal_reply`).
    ///
    /// Until the flag day this sat beside `accepts_mac`, and both were reached
    /// through a `can_verify` that meant "either". There is only one format
    /// now, so the three collapsed into this.
    fn accepts_signed(&self) -> bool {
        // PARSEABLE PEERS, not merely bytes. `clusterkeys` documents commenting
        // a line out as a supported revocation, so a file with its last peer
        // commented out is non-empty and authorizes nobody.
        self.signing.is_some() && count_peers(self.authorized()) > 0
    }

    /// Whether this machine can authenticate an **outbound** request, i.e. sign
    /// it. Separate from [`Auth::accepts_signed`] because a machine that lists
    /// no peers can still make requests of machines that list IT.
    fn can_send(&self) -> bool {
        self.signing.is_some()
    }

    /// The peers this machine accepts, as `clusterkeys` expects them.
    fn authorized(&self) -> &[u8] {
        &self.authorized[..self.authorized_len]
    }

}

/// Log this boot's identity as netd sees it (step 3 of
/// docs/roadmap/roadmap-session-auth.md): the counter, and whether the kernel
/// hands netd the boot entropy, which it hands to nobody else (`/bin/bootid`
/// checks the refusal; this line is the other half of that gate). The bytes are
/// read and dropped here: each keyed-session handshake reads them afresh
/// (`export_ephemeral`), so no copy of them stays resident between handshakes.
fn report_boot_identity() {
    // The same reader the handshake keys on, so this line and that decision
    // cannot disagree about whether this boot has a counter.
    match boot_counter() {
        None => log(b"netd: boot identity: no counter this boot; sessions will not be keyed\r\n"),
        Some(c) => {
            log(b"netd: boot identity: boot ");
            log_dec(c);
            log(b"\r\n");
        }
    }
    let mut e = [0u8; syscall_abi::BOOT_ID_ENTROPY_MAX];
    let n = syscall4(syscall_abi::BOOT_ID, syscall_abi::BOOT_ID_ENTROPY, e.as_mut_ptr() as u64, e.len() as u64, 0);
    wipe(&mut e);
    if n == syscall_abi::BOOT_ID_NONE {
        log(b"netd: boot entropy: REFUSED by the kernel\r\n");
    } else if n == syscall_abi::BOOT_ID_BAD_BUFFER {
        log(b"netd: boot entropy: the kernel rejected netd's buffer\r\n");
    } else {
        log(b"netd: boot entropy: ");
        log_dec(n);
        log(b" bytes\r\n");
    }
}

/// The disk path (FAT 8.3-legal) of the no-exec flag.
const NOEXEC_PATH: &[u8] = b"/NOEXEC";
/// The peers this machine accepts, by public key (see
/// docs/roadmap/roadmap-cluster-keys.md). Absent means it verifies no signatures, which
/// closes the export.
const AUTHORIZED_PATH: &[u8] = b"/etc/cluster/authorized";
/// This machine's own private key. Its presence is what lets netd sign its
/// outbound requests at all; without it, it can neither serve nor dial.
const ID_PATH: &[u8] = b"/etc/cluster/id";
/// The users registry (Decision 9): `<name> <pubkey-hex>` per line.
const USERS_PATH: &[u8] = b"/etc/cluster/users";

/// Whether an `fsd` reply is a TRANSIENT failure that a boot-time read should
/// retry, rather than a real answer.
///
/// The list is of codes that mean **the server could not answer**, which is a
/// different question from "was this an error":
///
/// - `NO_FS`: the disk is not mounted yet. `netd` and `fsd` start together, so
///   the first reads race the mount.
/// - `TASK_ERR_NO_SUCH_TASK`: `fsd` is being restarted underneath us
///   (`tasks::fail_calls_to` fails every in-flight `MSG_CALL` to a slot being
///   torn down); the supervisor reinstalls it in the same handler.
/// - `FS_ERROR`: how `read_file_chunk` reports a refused `GRANT`. It grants
///   BEFORE it calls, and the kernel refuses a grant to a non-existent task, so
///   this, not `TASK_ERR_NO_SUCH_TASK`, is what the restart window actually
///   produces. Two earlier versions of this function missed it by enumerating
///   the codes they expected rather than the ones the path emits.
/// - `MSG_ERR_FULL`: `fsd`'s mailbox was momentarily full.
///
/// WHY NOT "EVERYTHING EXCEPT A DEFINITIVE ANSWER", which this briefly was:
/// because a PERMANENT error is then retried forever. `mkdir /NOEXEC`, a
/// plausible way to reach for the flag, makes `read_at` return
/// `FS_ERR_NOT_A_FILE`, and this read is netd's first, so the whole shared
/// budget is spent sleeping with the mailbox undrained, for a condition
/// waiting cannot change, and that starves the two reads that configure the
/// cluster. (`testing-parallels.md` Risk #1 also predicted the supervisor's
/// ping restarting netd during such a wait; no boot has shown one, and the
/// sleeps of a [`LoadBudget`] are not pinged.) Fail-safe applies to
/// the DECISION (see `noexec` below), not to how long to wait for one.
fn transient_fs_failure(r: u64) -> bool {
    matches!(
        r,
        syscall_abi::NO_FS
            | syscall_abi::TASK_ERR_NO_SUCH_TASK
            | syscall_abi::FS_ERROR
            | syscall_abi::MSG_ERR_FULL
    )
}

/// How long `load_auth`'s three reads, together, sleep between retries
/// while the disk is not yet mounted: the 2 s they were documented to have
/// when the budget was 50 waits of 40 ms.
const LOAD_WAIT_US: u64 = 2_000_000;

/// One retry's pause while the files load. The sleep ends on a 20 ms tick,
/// so a pause is about 53 ms as measured (38 retries in 2006 ms on QEMU).
const LOAD_RETRY_US: u64 = 40_000;

/// How long `load_netconf` sleeps between retries of `/etc/net` on a
/// transient answer other than `NO_FS` (a full mailbox, `fsd` mid-restart):
/// five retries' time. Its own, not a share of [`LOAD_WAIT_US`], which has
/// been spent or not by then; it waits for no mount (`load_netconf` says why).
const NETCONF_WAIT_US: u64 = 5 * LOAD_RETRY_US;

/// The retry budget of the reads `netd` makes before it serves: TIME SLEPT
/// between them, never time spent in them, and the retries taken.
///
/// **Slept time, not a deadline.** A read can block in `fsd` for seconds:
/// `fsd` wedged in the middle of it is restarted by the supervisor 1.4 to
/// 2.5 s later, and the read answers `FS_ERROR` or `TASK_ERR_NO_SUCH_TASK`,
/// the restart window [`transient_fs_failure`] retries. A deadline would be
/// spent by then, and the reads after it would get one try each against a
/// `fsd` still mounting: no identity for the boot (the second review of
/// #477). The count of 50 this replaced was spent by pauses alone, and so is
/// this.
///
/// **A SLEEP, NOT `NET_WAIT`.** `NET_WAIT` returns with a frame or a
/// message waiting, at once since #475, and nothing here takes either, so
/// the retries were spent in a moment by the first one to arrive. Shown on
/// QEMU with nothing mounted (`test-blank-disk.py`'s LOAD case) and `cpu`
/// typed while netd loaded: the load took 1.3 s where it took 2.4 s with
/// nothing typed, and 2.0 s with this sleep. On the Pi a busy wire does
/// the same (`testing-pi4.md`, risk 4b).
///
/// **The mailbox is left as it is**, and that is safe on both counts. A
/// client's request waits for `serve`, at most this budget and the reads,
/// and gets `serve`'s own answer; answering it here would mean a refusal
/// shaped for each op (`NETOP_RUN` replies text, not a status). And the
/// supervisor's ping is never sent: it goes to a server seen `Blocked` by
/// 64 ticks in a row, and the tick that ends each sleep sees netd
/// `Runnable`. LOAD checks it: 2 s of sleeps, and netd not restarted.
///
/// **That last rests on the kernel, in two places, and holds only while
/// both do:** `tasks::on_tick` wakes a sleeper before it asks the
/// supervisor about each server, in the same tick; and that tick is the
/// boot core's, where the servers run (`tasks::may_run_here`). A sleep
/// woken anywhere else could leave netd never seen `Runnable`, pinged, and
/// restarted as wedged `PING_TIMEOUT` later. `supervisor.rs`'s module doc
/// names this caller at the ping.
struct LoadBudget {
    left_us: u64,
    retries: u32,
}

impl LoadBudget {
    fn new(us: u64) -> Self {
        LoadBudget { left_us: us, retries: 0 }
    }

    /// The pause before one retry: a retry's length, or what is left if
    /// that is less, taken off what is left as slept. `false`, with no
    /// pause, once nothing is left: the caller stops retrying.
    fn pause(&mut self) -> bool {
        if self.left_us == 0 {
            return false;
        }
        self.retries += 1;
        let before = now_us();
        syscall(syscall_abi::SLEEP_UNTIL, before + LOAD_RETRY_US.min(self.left_us));
        self.left_us = self.left_us.saturating_sub(now_us() - before);
        true
    }
}

/// Load the cluster auth config from disk via `fsd` at boot.
///
/// Retries while `fsd` reports `NO_FS` (its disk isn't mounted yet - a
/// boot-order race, since netd and fsd start together), but stops immediately
/// on `FS_ERR_NOT_FOUND` (the file is definitively absent = run unconfigured).
fn load_auth() -> Auth {
    let mut auth = Auth {
        noexec: false,
        signing: None,
        authorized: [0u8; AUTHORIZED_MAX],
        authorized_len: 0,
        unanswered: false,
    };
    // ONE retry budget across all three reads, not one each.
    //
    // Each waits for the same event - the disk mounting - so three separate 2s
    // budgets do not make the race three times as winnable, they make a
    // DISKLESS boot spend three times as long not draining netd's mailbox.
    // Parallels with no USB stick, and a Pi with no card, are both supported
    // configurations where nothing ever mounts, and for all of the budget
    // netd answers no client and takes no frame. (`testing-parallels.md`
    // Risk #1 also predicted the supervisor's ping restarting netd here; no
    // boot has shown one, and `LoadBudget` says why its sleeps are not
    // pinged.) Up to 2 s of sleeps (`LOAD_WAIT_US`), about 53 ms each.
    //
    // A TIME, NOT A COUNT OF WAITS: it was 50 tries of `NET_WAIT(40)`, and
    // `NET_WAIT` returns early with a frame or a message waiting (at once
    // since #475), so one message queued for netd while it loaded spent the
    // rest of the budget in a moment (`LoadBudget` says how it was shown).
    //
    // THE BUDGET GATES THE RETRY, NEVER THE FIRST ATTEMPT: written first as
    // `while budget > 0`, which meant that exhausting it on the first read left
    // the others never attempted ONCE, so a disk that mounted late gave a node
    // with no identity and no peers for the whole boot.
    let start = now_us();
    let mut budget = LoadBudget::new(LOAD_WAIT_US);
    // The no-exec flag is presence-only: any successful read (even 0 bytes)
    // means the file exists; FS_ERR_* means it doesn't.
    //
    // RETRIED ON A TRANSIENT FAILURE LIKE THE TWO READS BELOW, AND THIS ONE
    // MATTERS MOST,
    // BECAUSE IT IS THE ONLY ONE THAT FAILS *OPEN*. An unread id or peer list
    // closes the export; an unread `\NOEXEC` leaves `noexec` false, which is
    // indistinguishable from "the operator did not ask for it" - and
    // `handle_cpu_run`'s `if auth.noexec` is the only gate on remote execution
    // past authentication, so a node configured to share its disk while
    // refusing `cpu` would spawn remote commands for the whole boot, silently
    // (the boot line prints only inside the true branch).
    //
    // Until step 10b this read was third, behind the retried `CLUSTER.KEY`
    // read, whose loop absorbed the mount race on its behalf; deleting that
    // read promoted this one to netd's FIRST `fsd` call and left it bare. The
    // race is real wherever the disk is slower than QEMU's virtio-blk - USB-MSD
    // on Parallels and the Pi, which is to say the platforms least likely to be
    // the ones you test on.
    let mut one = [0u8; 1];
    let m;
    loop {
        let r = read_file_chunk(As::FirstParty, NOEXEC_PATH, 0, 0, &mut one);
        if transient_fs_failure(r) && budget.pause() {
            continue;
        }
        m = r;
        break;
    }
    // FAIL CLOSED ON "I DON'T KNOW". `m < FS_ERR_MIN` asked "did the read
    // succeed", which folds "the disk never mounted" in with "the operator did
    // not ask for no-exec" - so a node that ran out of retry budget on a slow
    // disk came up with remote execution ENABLED, which is the one outcome this
    // probe must never produce by accident. Only a definitive `FS_ERR_NOT_FOUND`
    // clears the lever now; every other outcome, success or unanswered, sets it.
    auth.noexec = m != syscall_abi::FS_ERR_NOT_FOUND;

    // This machine's own key. Absent is not an error either - it means netd
    // signs nothing, which since the flag day means it can neither serve nor dial.
    let mut idbuf = [0u8; 128];
    // Retried on NO_FS like the two reads around it, sharing their budget - but
    // ALWAYS ATTEMPTED, even with the budget spent. This file is now the whole
    // of this machine's cluster identity - unread means it neither serves nor
    // dials - so "never read at all" is the one outcome this must not have.
    let mut idn;
    loop {
        idn = read_file_chunk(As::FirstParty, ID_PATH, 0, 0, &mut idbuf);
        if transient_fs_failure(idn) && budget.pause() {
            continue;
        }
        break;
    }
    if idn >= syscall_abi::FS_ERR_MIN && idn != syscall_abi::FS_ERR_NOT_FOUND {
        log(b"netd: WARNING could not read /etc/cluster/id; not signing\r\n");
    } else if idn == 0 {
        log(b"netd: WARNING /etc/cluster/id is empty; not signing\r\n");
    }
    if idn < syscall_abi::FS_ERR_MIN && idn > 0 {
        let len = (idn as usize).min(idbuf.len());
        match clusterkeys::parse_key_file(&idbuf[..len]) {
            Some(mut seed) => {
                let key = ed25519::SigningKey::from_secret(&seed);
                log(b"netd: cluster identity: signing as ");
                log_hex(&key.public());
                log(b"\r\n");
                auth.signing = Some(Identity { key, seed });
                wipe(&mut seed);
            }
            // A key file that exists and is not a key is a mistake worth
            // naming: the machine ends up with no identity at all, and so
            // neither serves nor dials, which looks identical to having no file.
            None => log(b"netd: WARNING /etc/cluster/id is not a key; not signing\r\n"),
        }
    }
    // The key file's text is the seed in hex: a copy of the long-term secret.
    wipe(&mut idbuf);

    report_boot_identity();

    // The authorized-peer list. Absent is not an error: a machine with no peers
    // simply verifies no signatures, which is what a single-machine run wants.
    //
    // Retried on NO_FS like the two reads above, because this read can happen
    // before the disk is mounted - and unlike the identity, a silently-empty peer
    // list produces "authentication failed" for every signed frame, which is
    // indistinguishable from a wrong key.
    let mut n;
    loop {
        n = read_file_chunk(As::FirstParty, AUTHORIZED_PATH, 0, 0, &mut auth.authorized);
        if transient_fs_failure(n) && budget.pause() {
            continue;
        }
        break;
    }
    // The last of the retried reads: how long they waited, when they did.
    // Worded for every transient answer, not the mount alone: the retries
    // also wait out `fsd` mid-restart and a full mailbox, and a line naming
    // the disk would send a reader to the card for a restart. The lines
    // before it say which file was not read; `fsd`'s own lines, whether it
    // mounted or restarted. On QEMU `test-blank-disk.py`'s LOAD case reads
    // it. Silent when nothing was retried, as on most boots, and silent for
    // `load_netconf`'s retries, whose own line names the outcome.
    if budget.retries > 0 {
        log(b"netd: fsd could not answer yet (no disk mounted, or busy): ");
        log_dec(u64::from(budget.retries));
        log(b" retries over ");
        log_dec((now_us() - start) / 1000);
        log(b" ms\r\n");
    }
    if n < syscall_abi::FS_ERR_MIN {
        auth.authorized_len = (n as usize).min(AUTHORIZED_MAX);
        // EXACT truncation detection: a file that is exactly AUTHORIZED_MAX
        // bytes is fully read, and warning about it would be a false alarm. One
        // byte past the end answers the question the fill level cannot.
        let mut probe = [0u8; 1];
        // (tree, offset) - the offset is the SECOND of the pair. Passing it as
        // the tree made fsd reject every probe as an out-of-range mount, so this
        // warning could never fire: a check that could not fail, inside the fix
        // for a check that could not fail.
        let more = read_file_chunk(As::FirstParty, AUTHORIZED_PATH, 0, AUTHORIZED_MAX as u64, &mut probe);
        if more < syscall_abi::FS_ERR_MIN && more > 0 {
            log(b"netd: WARNING /etc/cluster/authorized is larger than netd can read (");
            log_dec(AUTHORIZED_MAX as u64);
            log(b" bytes);\r\n      peers past that point will NOT be authorized\r\n");
        }
        // ALWAYS reported, including zero. A machine that authorizes nobody
        // refuses every signed frame with the same error a wrong key gives, so
        // "0 peers" at boot is the difference between a five-minute diagnosis
        // and an afternoon.
        log(b"netd: cluster identity: ");
        log_dec(count_peers(auth.authorized()) as u64);
        log(b" authorized peer(s)\r\n");
    } else if n != syscall_abi::FS_ERR_NOT_FOUND {
        // Not "absent" - actually broken. Say which.
        log(b"netd: WARNING could not read /etc/cluster/authorized (error ");
        log_dec(u64::MAX - n);
        log(b" below the error ceiling); no peer can be verified by signature\r\n");
    }
    // The users registry: read per claim (`registry_lookup`), and once here
    // only to SAY its state at boot, as the two reads above do. Not retried:
    // a claim reads it again, so a disk mounting late costs nothing here.
    {
        let mut buf = [0u8; USERS_MAX + 1];
        match read_registry(&mut buf) {
            Registry::Absent => {}
            Registry::Read(n, true) => {
                log(b"netd: cluster identity: users registry, ");
                log_dec(n as u64);
                log(b" bytes\r\n");
            }
            Registry::Read(_, false) => {
                log(b"netd: WARNING /etc/cluster/users is larger than netd can read (");
                log_dec(USERS_MAX as u64);
                log(b" bytes);\r\n      it is read as broken, so a claim needing it is REFUSED\r\n");
            }
            Registry::Transient => log(b"netd: /etc/cluster/users not readable yet; it is read again at each claim\r\n"),
            Registry::Unreadable => log(b"netd: WARNING could not read /etc/cluster/users; it is read as broken, so a claim needing it is REFUSED\r\n"),
        }
    }
    // The network configuration, here: after the reads above have waited out
    // the disk's mount (`load_netconf` leans on that and waits for no mount
    // of its own), and BEFORE the lines below, which stay netd's last boot
    // lines. Two rigs type once they see the last of them
    // (`test-blank-disk.py`'s NETD_SETTLED, `test-sd.py`), and a line
    // printed after it could land in what they type.
    // `/etc/net` read first and on its own line: in the `||` it would be
    // skipped whenever a read before it went unanswered.
    let net_unanswered = load_netconf();
    auth.unanswered = net_unanswered || transient_fs_failure(m) || transient_fs_failure(idn) || transient_fs_failure(n);
    // D4 of `docs/roadmap/roadmap-dhcp.md`: warned, not refused, since a
    // reservation in the router makes a DHCP node a fine peer and netd
    // cannot see one.
    if NET_DHCP.load(core::sync::atomic::Ordering::Relaxed) && auth.signing.is_some() {
        log(b"netd: WARNING this node has a cluster identity and takes its address by DHCP: its peers know it by an address, which a new lease can change (keep it fixed: an address in /etc/net, or a reservation in the router)\r\n");
    }
    // REPORTED PER DIRECTION: they have different preconditions, and a machine
    // can be able to do one and not the other. Naming WHICH half is missing
    // matters more now that there is no fallback format to fall back to - the
    // two causes send you to different files.
    if auth.accepts_signed() {
        log(b"netd: export open, accepts signed requests\r\n");
        if auth.noexec {
            log(b"netd: no-exec set (remote-run refused; disk-share allowed)\r\n");
        }
    } else if auth.signing.is_none() {
        log(b"netd: export CLOSED - no /etc/cluster/id to sign replies with (fail-closed)\r\n");
    } else {
        log(b"netd: export CLOSED - no authorized peers in /etc/cluster/authorized (fail-closed)\r\n");
    }
    if !auth.can_send() {
        // Says nothing about the export: this machine can still SERVE. It just
        // cannot ask anyone else for anything, which is a different outage and
        // would otherwise be discovered one failed `mount -r` at a time.
        log(b"netd: no /etc/cluster/id - cannot make remote requests\r\n");
    }
    auth
}

/// Reads the configuration again when `fsd` has said the root mounted
/// (`NETOP_ROOT_MOUNTED`, which the drains answer as `true`) and a read of
/// the last load went unanswered ([`Auth::unanswered`]): the boot
/// whose disk came by `mount -a`, a stick passed through to Parallels after
/// the VM started or plugged into the Pi after boot. `load_auth` runs whole,
/// `/etc/net` last, and its lines say what it found, as at start; the `Auth`
/// it returns replaces the one held. A notice after a load that found the
/// disk (every boot's own, and a remount after `unmount`) changes nothing.
///
/// **What it replaces had nothing to lose.** A load that found nothing
/// mounted holds no identity, so the export was closed and no session or
/// remote mount could have been made under it; what a reload gives is the
/// first identity of the boot. The address may change too. A connection
/// made at the old one (an HTTP client of the boot's first seconds) is
/// answered from the new one, which its peer does not know, and ends by
/// its own timeouts; a node whose address is in a file is reached at that
/// address, and the old one was never in anyone's configuration.
///
/// **Called after every drain that can take the notice**, the serve loop's
/// and the one inside a connection's send loop, so a notice taken during a
/// transfer is acted on at once and not at the next wake (the review of
/// this change).
fn reload_after_mount(mac: &[u8; 6], t: &mut Tables) {
    if !t.auth.unanswered {
        return;
    }
    log(b"netd: the root mounted after netd loaded: reading /etc/cluster and /etc/net again\r\n");
    let before = netconf_now();
    t.auth = load_auth();
    // A connection made at an address the machine no longer has is reset,
    // as a lost lease's are (D3): the defaults' address given up for a
    // file's, or for none while a lease is asked for. The RSTs go from the
    // old address, so it is in force for them and the new one set after.
    let now = netconf_now();
    if let Some(old) = before.filter(|b| now.map(|c| c.address) != Some(b.address)) {
        set_netconf(&old);
        reset_all(mac, t);
        match now {
            Some(c) => set_netconf(&c),
            None => set_unbound(),
        }
    }
}

/// The event loop: block in `NET_WAIT` until either a client message or an
/// incoming frame, then take both: every message waiting, and at most
/// [`DRAIN_BUDGET`] frames, the rest left for the next pass, which
/// `NET_WAIT` then starts at once. Client requests (`ping`/`resolve`/
/// `fetch`) are handled synchronously; incoming frames feed the ARP responder
/// and the TCP HTTP server. This is the async-receive model - `netd` no
/// longer busy-polls one source while starving the other, and it can now
/// *answer* the network (serve a page, reply to ARP), not just initiate.
///
/// Replying to every client message is also what acks the supervisor's
/// health-ping (its reply, addressed to the kernel's sentinel, is intercepted
/// as the ack). The passive heartbeat sees a healthy server `Blocked` in
/// `NET_WAIT` between bursts; under a flood it is never blocked, and what
/// says it is alive then is coming back to `NET_WAIT` from a pass that took
/// a frame or a message (`supervisor::note_pass` in the kernel). A pass
/// that never ends
/// never comes back, which is why the drain is bounded.
fn serve(packed_mac: u64) -> ! {
    let mac = if packed_mac == syscall_abi::NET_ERROR {
        [0u8; 6]
    } else {
        unpack_mac(packed_mac)
    };
    // Everything this loop keeps for the whole boot lives in the heap region
    // (`Tables`), and this frame holds the one reference to it. Until
    // 2026-11-11 it all rode this frame, 43,360 bytes of the stack's 57,344
    // under every call chain, and the deepest chain left 1,168.
    let t = tables();
    loop {
        // Block until a client message or an incoming frame is pending (or
        // return immediately if either already is). While *any* connection has
        // data unacked (server or dial), use a timeout so we still wake to
        // service the retransmit timer even if a peer has gone silent (no
        // frames); otherwise block indefinitely (the health-ping still wakes us).
        // A connection carrying a run needs the timer too: its keepalive
        // probes and its idle reap fire from this loop, and neither side of
        // a run sends a frame to wake it. Without this they rode the
        // supervisor's health ping, whose interval is the kernel's to change
        // (the review of #449).
        let unacked = t.conns
            .iter()
            .any(|c| matches!(c, Some(c) if c.snd_nxt != c.snd_una || c.cpu_child != CPU_NONE))
            || t.dials.iter().any(|c| matches!(c, Some(d) if d.state == DialState::Connecting || d.inflight > 0 || d.state == DialState::Closing || d.owes_window() || d.persisting()))
            // A closing connection's FIN, its resends and the wait for the
            // peer's all fire from the pump: a silent peer sends nothing to
            // wake us (the third and fourth reviews of #530).
            // A remote slot with a request parked needs the timer whatever its
            // state: its SYN and data retransmits, and its deadline, all fire
            // from the pump, and a silent peer sends no frame to wake us.
            || t.remotes.iter().any(|c| matches!(c, Some(r) if r.parked.is_some() || r.state == DialState::Closing || r.state == DialState::Closed))
            || t.sessions.iter().any(|c| matches!(c, Some(r) if r.parked.is_some() || r.state == DialState::Closing || r.state == DialState::Closed))
            // Frames kept and not yet replayed (past `replay`'s budget) are
            // no frame the NIC still holds, so nothing would wake us for them.
            || t.backlog.count > 0;
        let timeout = if unacked { RTO_POLL_MS } else { 0 };
        syscall(syscall_abi::NET_WAIT, timeout);

        // 0. The `/net/tcp` slots of owners that are gone, closed before the
        // pass takes its messages, so a clone in it is given a dead owner's
        // slot. With nothing in flight `NET_WAIT` blocks without a timeout,
        // so this runs when something wakes the loop: a message (a clone
        // among them), a frame, or the supervisor's health ping.
        close_orphans(&mut t.dials, &mac, &held::KernelTasks);

        // 1. Client requests (ping/resolve/fetch, and the /net/tcp file ops),
        // handled synchronously; the supervisor health-ping is acked here too
        // (any reply acks it). Also where a cpu child's output is captured
        // (cluster Phase 4a) - routed to its connection by drain_client_messages.
        if drain_client_messages(packed_mac, &mut t.buf, &mut t.frame, &mut t.conns, &mut t.dials, &mut t.remotes, &mut t.sessions, &t.auth, &mut t.pending, &mut t.held, &mut t.backlog) {
            reload_after_mount(&mac, t);
        }
        replay_tables(&mac, t);

        // A held key whose login is gone goes now: a killed nested shell loses
        // its key within one wake of this loop, the health ping bounding how
        // long that can be. Outside the NIC block below, since a node with no
        // NIC still has logins.
        t.held.reap_dead();
        // And the sessions that spoke for a user whose last key just went.
        close_unheld(&mut t.sessions, &t.held);

        // 2. Incoming frames (`on_frame`): ARP and ICMP echo requests
        // answered, then parked remote mounts, dial-out connections, and the
        // TCP server.
        // At most `DRAIN_BUDGET` frames a pass, one too long for the buffer
        // counted like any other: what is left waits for the next pass,
        // which `NET_WAIT` starts at once.
        if packed_mac != syscall_abi::NET_ERROR {
            for _ in 0..DRAIN_BUDGET {
                match recv_one(&mut t.frame) {
                    Got::Frame(n) => {
                        heard(&mac, &mut t.frame[..n], &mut t.conns, &mut t.dials, &mut t.remotes, &mut t.sessions, &t.auth, &t.held, &mut t.backlog);
                        // What that frame's `connect` kept goes before the
                        // next frame off the NIC, which is newer.
                        replay_tables(&mac, t);
                    }
                    Got::TooLong => {}
                    Got::Nothing => break,
                }
            }
            // Answer every parked remote mount and session verb whose reply is
            // complete (or whose peer is gone), then drive the client
            // connections (SYN/data/FIN retransmits, idle GC). Service BEFORE
            // pump: the pump reaps a Closed slot whose buffer is empty, and a
            // reply must be delivered out of that buffer first. A path slot
            // that dies unanswered says NO_FS (an unreachable peer); a session
            // that dies under its fids says FS_ERROR (fail-dead, the word
            // `client_exchange` used for the same event before step 2).
            service_remotes(&mut t.remotes, &t.auth, &t.held, syscall_abi::NO_FS, Some(&mut t.pending));
            service_remotes(&mut t.sessions, &t.auth, &t.held, syscall_abi::FS_ERROR, None);
            pump_dials(&mac, &mut t.remotes, DIAL_IDLE_TICKS, Reap::WhenClosed, &held::KernelTasks);
            // A held session idles for the far side's reap plus a margin (the
            // backstop for a client that crashed without clunking, Decision 4)
            // where a parked path verb or a dial idles for seconds.
            pump_dials(&mac, &mut t.sessions, CLIENT_SESSION_IDLE_TICKS, Reap::WhenClosed, &held::KernelTasks);
            pump_dials(&mac, &mut t.dials, DIAL_IDLE_TICKS, Reap::WhenReleased, &held::KernelTasks);
            // The DHCP client, after the frames of this pass are heard, so a
            // reply among them is answered now (`dhcp_pass`).
            dhcp_pass(&mac, t);
            // 3. Per connection (by index, so the mailbox drain below can take
            // `&mut conns` without a borrow clash): service the retransmit timer,
            // then stream its response up to the window in bounded bursts,
            // draining the mailbox between them (acking the health-ping, and
            // capturing any cpu-child output) so no single stretch looks wedged.
            for i in 0..t.conns.len() {
                if t.conns[i].is_none() {
                    continue;
                }
                if service_rto(&mac, t.conns[i].as_mut().unwrap(), now()) {
                    t.conns[i] = None;
                    continue;
                }
                probe_run(&mac, t.conns[i].as_mut().unwrap(), now());
                if reap_idle(&mac, t.conns[i].as_ref().unwrap(), now()) {
                    t.conns[i] = None;
                    continue;
                }
                if run_ended(&mac, t.conns[i].as_ref().unwrap(), &t.remotes, &t.held) {
                    t.conns[i] = None;
                    continue;
                }
                loop {
                    let c = t.conns[i].as_mut().unwrap();
                    if !c.responded {
                        break;
                    }
                    let before = c.snd_nxt;
                    pump_send(&mac, c); // `c` borrow ends here
                    if drain_client_messages(packed_mac, &mut t.buf, &mut t.frame, &mut t.conns, &mut t.dials, &mut t.remotes, &mut t.sessions, &t.auth, &mut t.pending, &mut t.held, &mut t.backlog) {
                        reload_after_mount(&mac, t);
                    }
                    replay_tables(&mac, t);
                    match t.conns[i].as_ref() {
                        Some(c) if c.snd_nxt != before => {} // progress - continue
                        _ => break,
                    }
                }
            }
        }
    }
}

/// Everything `serve` keeps for the whole boot, in the heap region and not on
/// its frame. Userland has no mutable statics (`.data` and `.bss` are asserted
/// empty by the linker script), so until 2026-11-11 these were `serve`'s
/// locals: 43,360 bytes of a 57,344-byte stack, under every call chain, whose
/// deepest (`handle_client` > `resolve_ip` > `arp_resolve`) left 1,168 bytes
/// before the guard page. `make check-stack-chains` holds the figure now.
struct Tables {
    /// The mailbox buffer every client message is received into.
    buf: [u8; syscall_abi::MSG_MAX_LEN as usize],
    /// The buffer every incoming frame is received into, and every kept
    /// one replayed from.
    frame: [u8; FRAME_BUF],
    /// The frames a synchronous op's wait kept for the serve loop.
    backlog: Backlog,
    /// The cluster auth config, read once from disk (retries past the fsd
    /// boot-order race), threaded through the event loop to the inbound gate
    /// and the outbound signer.
    auth: Auth,
    /// Up to MAX_CONNS concurrent server connections.
    conns: [Option<TcpConn>; MAX_CONNS],
    /// Dial-out (/net/tcp) client connections: they persist across the
    /// separate NP round trips of a clone/connect/data/close sequence, driven
    /// by pump_dials.
    dials: [Option<DialConn>; MAX_DIAL],
    /// Held client sessions (Decision 4): one open TCP connection per
    /// (endpoint, uid) whose remote fids are live, so the far export's
    /// per-connection fid survives from a C program's open() to its close().
    /// The same parked engine as `remotes` since step 2 of the async plan,
    /// kept Established between verbs.
    sessions: [Option<SessionConn>; MAX_CLIENT_SESSIONS],
    /// Parked remote mounts (docs/roadmap/roadmap-async-rmount.md): a path
    /// verb's `NETOP_RMOUNT` rides one of these while the event loop drives
    /// its connection, and its caller stays blocked in the `MSG_CALL` until
    /// `service_remotes` answers it.
    remotes: [Option<RemoteConn>; MAX_REMOTE],
    /// The most recent cpu run's collected output, delivered to the shell in
    /// chunks via NETOP_RUN_MORE (one pending run at a time).
    pending: PendingRun,
    /// Held user keys (step 4 of docs/roadmap/roadmap-user-keys.md): the
    /// seeds `login` hands over. See the `heldkeys` crate.
    held: held::Held,
    /// The DHCP client, while `/etc/net` asks for DHCP ([`NET_DHCP`]): made
    /// by the first [`dhcp_pass`] after the file is read, dropped by one
    /// after a reload reads a file that does not ask.
    dhcp: Option<dhcp::Client>,
}

/// The bytes a `cpu` spawn reads a request, and the size of its read buffer:
/// the first `CPU_READ` bytes of the heap region (`cpu_read_buffer`).
/// [`Tables`] starts where it ends, so the two never overlap.
const CPU_READ: usize = 8 * 1024;

/// Build [`Tables`] in the heap region, past `cpu`'s read buffer, and give
/// the one reference to it there will ever be. Called once, by `serve`,
/// which never returns. With no heap region that large `netd` ends with a
/// line: it has nowhere to keep a connection.
///
/// Never inlined: whatever of the value is made in this frame before it
/// reaches the heap would, inlined into `serve`, sit under every call chain
/// for the whole boot. On this build that is 1,632 bytes (the compiler
/// builds most of it in place), measured by forcing the inline and reading
/// `make check-stack-chains`; nothing promises it stays that small. Here the
/// frame is given back before the loop starts.
#[inline(never)]
fn tables() -> &'static mut Tables {
    let base = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_BASE) as usize;
    let size = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_SIZE) as usize;
    let align = core::mem::align_of::<Tables>();
    let at = (base + CPU_READ + align - 1) & !(align - 1);
    if base == 0 || at + core::mem::size_of::<Tables>() > base + size {
        log(b"netd: no heap region for its tables - ending\r\n");
        loop {
            // EXIT, and should a server be refused it, wait without spinning.
            syscall(syscall_abi::EXIT, 1);
            syscall(syscall_abi::NET_WAIT, 0);
        }
    }
    let p = at as *mut Tables;
    // SAFETY: HEAP_INFO reports this task's own heap region, EL0-writable and
    // mapped for the task's life; `at` is aligned for `Tables` and the whole
    // of it lies inside the region, checked above. The one other use of the
    // region is `cpu_read_buffer`'s first `CPU_READ` bytes, which end at or
    // before `at`. This is called once, so no second reference exists.
    unsafe {
        p.write(Tables {
            buf: [0u8; syscall_abi::MSG_MAX_LEN as usize],
            frame: [0u8; FRAME_BUF],
            backlog: Backlog::new(),
            auth: load_auth(),
            conns: core::array::from_fn(|_| None),
            dials: core::array::from_fn(|_| None),
            sessions: core::array::from_fn(|_| None),
            remotes: core::array::from_fn(|_| None),
            pending: PendingRun::new(),
            held: held::new(),
            dhcp: None,
        });
        &mut *p
    }
}

/// Drain and handle every queued message (and the supervisor health-ping, whose
/// reply is the ack). Non-blocking; returns when the mailbox is empty. A message
/// from a **cpu child** (cluster Phase 4a - a spawned remote-run command whose
/// stdout we capture) is routed to *its* connection's output buffer instead of
/// the normal client dispatch; everything else is a client request.
/// Answers whether `fsd`'s mount notice (`NETOP_ROOT_MOUNTED`) was among
/// them: the caller holds the `Auth` a reload replaces, which the drain
/// only borrows, and calls [`reload_after_mount`] on `true`.
#[allow(clippy::too_many_arguments)]
fn drain_client_messages(packed_mac: u64, buf: &mut [u8], frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, pending: &mut PendingRun, held: &mut held::Held, backlog: &mut Backlog) -> bool {
    let mut mounted = drain_mailbox(packed_mac, buf, frame, conns, dials, remotes, sessions, auth, pending, held, backlog);
    // A run's command that has ended is collected here, where nothing
    // blocks: see `run_child_ended`. Which ones have ended is asked BEFORE
    // the second drain, so everything such a command sent is already
    // queued (a task that has exited sends no more) and that drain takes
    // the last of its output; one that ends during it is found next pass.
    let mut ended = [false; MAX_CONNS];
    for (flag, c) in ended.iter_mut().zip(conns.iter()) {
        *flag = matches!(c, Some(c) if run_child_ended(c.cpu_child));
    }
    if !ended.contains(&true) {
        return mounted;
    }
    mounted |= drain_mailbox(packed_mac, buf, frame, conns, dials, remotes, sessions, auth, pending, held, backlog);
    for (flag, c) in ended.iter().zip(conns.iter_mut()) {
        if let (true, Some(c)) = (*flag, c.as_mut()) {
            // Reaps a zombie; refused for a slot already empty or another
            // task's, which leaves nothing of ours to collect either.
            let _ = syscall(syscall_abi::KILL_ID, c.cpu_child);
            c.cpu_child = CPU_NONE;
        }
    }
    mounted
}

/// Serve one client message ([`handle_client`]), then account for its wait
/// ([`after_wait`]) and hand on what the wait kept ([`replay`]): the frames
/// a synchronous op took off the NIC and was not waiting for go to
/// [`on_frame`] now, before the next message is served, so the next op's
/// wait finds the backlog empty and a run's keepalive answer among them
/// reaches its connection before the serve loop next reads `last_rx`.
#[allow(clippy::too_many_arguments)]
fn served(packed_mac: u64, buf: &[u8], len: usize, frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, pending: &mut PendingRun, held: &mut held::Held, backlog: &mut Backlog) {
    let (before, lost) = (now(), backlog.lost);
    handle_client(packed_mac, buf, len, dials, remotes, sessions, auth, pending, held, backlog);
    after_wait(conns, before, lost, backlog, b"netd: a client op's wait lost ");
    let mac = if packed_mac == syscall_abi::NET_ERROR { [0u8; 6] } else { unpack_mac(packed_mac) };
    replay(&mac, frame, conns, dials, remotes, sessions, auth, held, backlog);
}

/// Hand one frame to [`on_frame`] and account for the time it took
/// ([`after_wait`]): a frame for the export's `/net/tcp` `connect` runs an
/// ARP resolve inside `on_frame`, a wait like any op's. Every frame the
/// serve loop takes, off the NIC or out of the backlog, goes through here.
#[allow(clippy::too_many_arguments)]
fn heard(mac: &[u8; 6], frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, held: &held::Held, backlog: &mut Backlog) {
    let (before, lost) = (now(), backlog.lost);
    on_frame(mac, frame, conns, dials, remotes, sessions, auth, held, backlog);
    after_wait(conns, before, lost, backlog, b"netd: a frame's /net/tcp connect lost ");
}

/// What a wait that began at `before`, with `lost` frames counted lost, owes
/// once it is over: its time credited to the runs ([`credit_deaf`]), and a
/// line, opening `what`, when it lost frames to a full backlog.
fn after_wait(conns: &mut [Option<TcpConn>; MAX_CONNS], before: u64, lost: u64, backlog: &Backlog, what: &[u8]) {
    let at = now();
    credit_deaf(conns, at.wrapping_sub(before), at);
    if backlog.lost != lost {
        let mut line = [0u8; 96];
        let mut n = put(&mut line, 0, what);
        n = put_dec(&mut line, n, backlog.lost - lost);
        n = put(&mut line, n, b" frames, the backlog full\r\n");
        log(&line[..n]);
    }
}

/// Hand the frames [`Backlog`] kept to [`on_frame`] ([`heard`]), oldest
/// first, each copied into `frame` first, so `on_frame` may keep more (the
/// export's `/net/tcp` `connect` resolves an address) while one is handled.
/// At most [`DRAIN_BUDGET`] a call, as for the NIC's: the rest wait for the
/// next call, and the serve loop does not block while any are kept.
#[allow(clippy::too_many_arguments)]
fn replay(mac: &[u8; 6], frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, held: &held::Held, backlog: &mut Backlog) {
    for _ in 0..DRAIN_BUDGET {
        let Some(n) = backlog.take(frame) else {
            return;
        };
        heard(mac, &mut frame[..n], conns, dials, remotes, sessions, auth, held, backlog);
    }
}

/// [`replay`] on the serve loop's own tables.
fn replay_tables(mac: &[u8; 6], t: &mut Tables) {
    replay(mac, &mut t.frame, &mut t.conns, &mut t.dials, &mut t.remotes, &mut t.sessions, &t.auth, &t.held, &mut t.backlog);
}

/// Time `netd` could not hear or speak is not a run's caller's silence.
/// During a synchronous wait (a ping, a name lookup, a fetch, a frame's
/// `/net/tcp` `connect`) `probe_run` sends no keepalive probe, so a caller
/// that speaks only when probed says nothing, and a user keeping `netd` in
/// such waits for thirty seconds would have a live caller's run reaped and
/// its command killed (the review of #449, by reading). Keeping the frames
/// a wait does not take ([`Backlog`]) does not change that: the probe was
/// never sent (the review of #503). So the ticks every wait took are given
/// back to every run's `last_rx`, the clock `probe_run` and `reap_idle`
/// both read: a run is ended for the silence of its caller while `netd`
/// was listening, and for no other.
///
/// Never past `now`: a frame the wait kept, replayed, sets its run's
/// `last_rx` to the moment it is handled, and a credit on top of that
/// would put the clock in the future, which both readers' `wrapping_sub`
/// reads as an age of nearly 2^64 ticks, and the run is reaped at once.
fn credit_deaf(conns: &mut [Option<TcpConn>; MAX_CONNS], deaf: u64, now: u64) {
    if deaf == 0 {
        return;
    }
    for c in conns.iter_mut().flatten() {
        if c.cpu_child != CPU_NONE {
            c.last_rx = c.last_rx.saturating_add(deaf).min(now);
        }
    }
}

/// Whether a `cpu` run's command has ended: its slot no longer holds it
/// (killed and reaped, by `kill N` here or a fault), or holds it as a
/// zombie, exited and waiting to be collected. `false` for no child.
///
/// This is how a run ends, since 2026-11-12. Until then the end was the
/// command's empty end-of-stream message, on which `netd` called a
/// blocking `WAIT`: a command that sent an empty message mid-run (any
/// zero-length write) stopped the whole event loop until it exited, and
/// one that died without sending it, killed or faulted, was never
/// collected, its connection held for good (the review of #437). The
/// command's state is the fact; its message was a claim about it.
///
/// The two reads are not atomic and need not be: a slot refilled between
/// them reads as "not ours" or as the newcomer's state, and either way the
/// collection is `KILL_ID`, which acts on the child's identity or not at all.
fn run_child_ended(child: u64) -> bool {
    if child == CPU_NONE {
        return false;
    }
    let slot = syscall_abi::task_id_slot(child);
    syscall(syscall_abi::TASK_IDENTITY, slot) != child
        || syscall(syscall_abi::TASK_STATE, slot) == syscall_abi::TASK_STATE_ZOMBIE
}

/// One pass over the mailbox, until it is empty: [`drain_client_messages`]'s
/// worker. Answers whether `fsd`'s mount notice was among the messages, as
/// `drain_client_messages` does, for [`reload_after_mount`].
#[allow(clippy::too_many_arguments)]
fn drain_mailbox(packed_mac: u64, buf: &mut [u8], frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, pending: &mut PendingRun, held: &mut held::Held, backlog: &mut Backlog) -> bool {
    let mut mounted = false;
    loop {
        let packed =
            syscall4(syscall_abi::MSG_TRY_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
        if packed >= syscall_abi::FS_ERR_MIN {
            return mounted; // NO_MSG or an error: mailbox drained
        }
        let len = ((packed & 0xffff_ffff) as usize).min(buf.len());
        // The OCCUPANT, not the position: a cpu child's slot is recycled the
        // moment it is reaped, and the next task in it (someone's `ping`)
        // would otherwise have its request captured as the child's output and
        // never answered. Measured 2026-09-06; see the ledger.
        // A message with NO identity (the supervisor's health ping, sent as
        // KERNEL_SENDER) answers GET_ID_ERR here and must never be demuxed as a
        // child: it was, once, because GET_ID_ERR is all-ones and so was the
        // old CPU_NONE, and a silent open connection then captured every ping
        // and the supervisor restarted netd for not acking. Measured
        // 2026-09-06 by holding a bare TCP connection open for a minute.
        let sender_id = syscall(syscall_abi::SENDER_TASK, 0);
        // `fsd`'s notice that the root mounted: from its slot alone, which
        // no other task can hold (a protected server's, restarted in place),
        // and never answered, since it is a send and not a call.
        //
        // **And nothing else from that slot is served.** `fsd`'s send mask
        // holds `TO_NET` for this notice only, but the mask cannot say so,
        // and every other op would reach `handle_client` as any client's
        // does (the review of this change). Refused here instead, with a
        // line: answered `FS_ERROR`, so an `fsd` that called is not left
        // waiting (a send's answer goes nowhere, `REPLY_STALE`).
        if sender_id != syscall_abi::GET_ID_ERR && syscall_abi::task_id_slot(sender_id) == syscall_abi::FSD_TASK {
            if len == 8 && read_u64(buf, 0) == syscall_abi::NETOP_ROOT_MOUNTED {
                mounted = true;
            } else {
                log(b"netd: WARNING fsd sent netd something other than its mount notice; refused\r\n");
                let _ = reply(syscall(syscall_abi::SENDER_CALL, 0), &syscall_abi::FS_ERROR.to_le_bytes());
            }
            continue;
        }
        let child_conn = if sender_id == syscall_abi::GET_ID_ERR {
            None
        } else {
            conns.iter().position(|c| matches!(c, Some(c) if c.cpu_child == sender_id))
        };
        if let Some(ci) = child_conn {
            // A cpu child talks to us for TWO things (cluster Phase 4a/4b): its
            // stdout (a raw MSG_SEND we capture) and - once its namespace imports
            // the caller's (4b) - its remote-fs access (a NETOP_RMOUNT MSG_CALL we
            // must service and reply to). Demux by the op field: a fs request
            // always carries NETOP_RMOUNT (op 4), so it's never mistaken for
            // output (which would deadlock the child); raw text output never
            // starts with that small value. A request goes to the normal client
            // dispatch (which replies); everything else is captured output.
            //
            // Until step 3 of the async plan this arm also had to refuse a
            // CHAINED cpu (a node both running a run and hosting a child),
            // because the child's mount would have parked on a slot the
            // blocking `tcp_run` did not drive. Nothing blocks now, so the
            // serve loop drives every parked slot and there is no chained case
            // left to name.
            // The held-key ops too (step 4 of docs/roadmap/roadmap-user-keys.md):
            // `clusterkey held` run through `cpu` is how a test sees the table
            // while the keyboard is at a login prompt, and captured as output
            // its MSG_CALL would wait for a reply forever. Each op checks the
            // child's own identity, as for any caller.
            let op = if len >= 8 { read_u64(buf, 0) } else { 0 };
            let is_request = op == syscall_abi::NETOP_RMOUNT
                || (syscall_abi::NETOP_KEY_HOLD..=syscall_abi::NETOP_KEY_LIST).contains(&op);
            if is_request {
                served(packed_mac, buf, len, frame, conns, dials, remotes, sessions, auth, pending, held, backlog);
            } else {
                cpu_child_msg(conns[ci].as_mut().unwrap(), &buf[..len]);
            }
        } else {
            served(packed_mac, buf, len, frame, conns, dials, remotes, sessions, auth, pending, held, backlog);
        }
        // A HOLD carried a user's seed, and `buf` is never cleared between
        // messages: a shorter one leaves bytes 16..48 as they were. key_op
        // wipes its own copy; this wipes the one the kernel delivered into
        // (review of step 4). Volatile, so it is not dropped as a dead store.
        if len >= 8 && read_u64(buf, 0) == syscall_abi::NETOP_KEY_HOLD {
            let n = len.min(buf.len());
            for b in buf[..n].iter_mut() {
                // SAFETY: a byte of netd's own receive buffer.
                unsafe { core::ptr::write_volatile(b, 0) };
            }
        }
    }
}

/// Route one message from a captured cpu child (cluster Phase 4a) to its
/// connection: append output bytes to the connection's `prefix` (bounded).
/// Output beyond `PREFIX_MAX` is dropped (bounded for now; streaming the
/// child's output straight through is a later refinement). An empty message,
/// the end-of-stream marker every program sends last, appends nothing and
/// ends nothing: the run ends when the command has ([`run_child_ended`]),
/// which then releases `pump_send` to stream the accumulated output and FIN.
fn cpu_child_msg(c: &mut TcpConn, data: &[u8]) {
    let space = c.prefix.len().saturating_sub(c.prefix_len);
    let n = data.len().min(space);
    c.prefix[c.prefix_len..c.prefix_len + n].copy_from_slice(&data[..n]);
    c.prefix_len += n;
}

/// The held-key ops (step 4 of docs/roadmap/roadmap-user-keys.md; the rules
/// are in the `heldkeys` crate). Writes `[status][result]` into `r`, returning its length.
///
/// WHO IS ASKING comes from the kernel, read here, in the handler of the
/// message it describes: `SENDER_ID` for the uid (root fills and lists the
/// table) and `SENDER_TASK` for the packed identity a key is held under. A
/// message with no identity (`GET_ID_ERR`) is treated as neither root nor any
/// holder, so it can fill, drop and list nothing.
fn key_op(req: &[u8], held: &mut held::Held, r: &mut [u8]) -> usize {
    let put = |r: &mut [u8], off: usize, v: u64| r[off..off + 8].copy_from_slice(&v.to_le_bytes());
    let id = syscall4(syscall_abi::SENDER_ID, 0, 0, 0, 0);
    let is_root = id != syscall_abi::GET_ID_ERR && (id & 0xffff_ffff) == 0;
    let task = syscall(syscall_abi::SENDER_TASK, 0);
    let has_task = task != syscall_abi::GET_ID_ERR;
    let uid = if id == syscall_abi::GET_ID_ERR { u32::MAX } else { (id & 0xffff_ffff) as u32 };
    let op = read_u64(req, 0);
    // A list answered in the same wake as a kill does not show the dead
    // login's key, and a table full of dead owners' keys does not refuse a
    // live login: `heldkeys` asks liveness in `uids` and reaps in `hold`,
    // where its tests hold both.
    match op {
        syscall_abi::NETOP_KEY_HOLD => {
            if !is_root || !has_task {
                put(r, 0, syscall_abi::NET_KEY_DENIED);
                return 8;
            }
            if req.len() < 16 + 32 {
                put(r, 0, syscall_abi::NET_KEY_BAD_REQUEST);
                return 8;
            }
            let who = read_u64(req, 8);
            let Ok(who) = u32::try_from(who) else {
                put(r, 0, syscall_abi::NET_KEY_BAD_REQUEST);
                return 8;
            };
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&req[16..48]);
            let got = held.hold(who, &seed, task);
            // The request buffer is reused for the next message, but this copy
            // is ours: wipe it as `heldkeys` wipes an entry.
            for b in seed.iter_mut() {
                // SAFETY: a byte of a local array.
                unsafe { core::ptr::write_volatile(b, 0) };
            }
            match got {
                Some(h) => {
                    put(r, 0, syscall_abi::NET_KEY_OK);
                    put(r, 8, h as u64);
                    16
                }
                None => {
                    put(r, 0, syscall_abi::NET_KEY_FULL);
                    8
                }
            }
        }
        syscall_abi::NETOP_KEY_DROP => {
            if req.len() < 16 {
                put(r, 0, syscall_abi::NET_KEY_BAD_REQUEST);
                return 8;
            }
            let owner = if has_task { task } else { 0 };
            put(r, 0, held.drop_handle(read_u64(req, 8), owner, uid));
            8
        }
        syscall_abi::NETOP_KEY_DROP_MINE => {
            let n = if has_task { held.drop_mine(task) } else { 0 };
            put(r, 0, syscall_abi::NET_KEY_OK);
            put(r, 8, n as u64);
            16
        }
        _ => {
            // NETOP_KEY_LIST: root only, and names uids, never keys.
            if !is_root {
                put(r, 0, syscall_abi::NET_KEY_DENIED);
                return 8;
            }
            let mut uids = [0u32; syscall_abi::NET_KEY_MAX];
            let n = held.uids(&mut uids);
            put(r, 0, syscall_abi::NET_KEY_OK);
            put(r, 8, n as u64);
            for (i, u) in uids[..n].iter().enumerate() {
                put(r, 16 + i * 8, *u as u64);
            }
            16 + n * 8
        }
    }
}

/// Dispatch one client request (a `MSG_CALL` from the shell) by op, replying
/// with the op's status. The unknown-op arm also acks the supervisor ping.
#[allow(clippy::too_many_arguments)]
fn handle_client(packed_mac: u64, buf: &[u8], len: usize, dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, pending: &mut PendingRun, held: &mut held::Held, backlog: &mut Backlog) {
    // The call this request opened, for every reply below. Read first: a
    // handler that receives (an ARP drain) would replace it.
    let call = syscall(syscall_abi::SENDER_CALL, 0);
    // Too short to carry an op: `buf` is never cleared between messages, so
    // decoding a short one would dispatch the PREVIOUS request's bytes as this
    // sender's. Reachable since 2026-09-06: a remote-exec child orphaned by a
    // netd restart keeps its send right (grants aimed at a supervised slot
    // survive its restart), so its zero-length end-of-stream marker lands here
    // with no `cpu_child` record to route it. Answered exactly as an unknown
    // op is, not dropped: a caller that got here through a blocking MSG_CALL
    // must never be left waiting for a reply that does not come. For the
    // orphan's fire-and-forget send the reply is refused or ignored, which is
    // fine. The supervisor ping is eight bytes and never takes this path.
    if len < 8 {
        reply(call, &0u64.to_le_bytes());
        return;
    }
    match read_u64(buf, 0) {
        syscall_abi::NETOP_PING => {
            let status = handle_ping(packed_mac, read_u64(buf, 8), backlog);
            reply(call, &status.to_le_bytes());
        }
        syscall_abi::NETOP_RESOLVE => {
            let end = len.min(buf.len()).max(8);
            let (status, ip) = handle_resolve(packed_mac, &buf[8..end], backlog);
            let mut r = [0u8; 16];
            r[0..8].copy_from_slice(&status.to_le_bytes());
            r[8..16].copy_from_slice(&ip.to_le_bytes());
            reply(call, &r);
        }
        syscall_abi::NETOP_FETCH => {
            let end = len.min(buf.len()).max(8);
            let mut host = [0u8; 256];
            let hlen = (end - 8).min(host.len());
            host[..hlen].copy_from_slice(&buf[8..8 + hlen]);
            let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
            let rlen = handle_fetch(packed_mac, &host[..hlen], &mut r, backlog);
            reply(call, &r[..rlen]);
        }
        syscall_abi::NETOP_RMOUNT => {
            // The remote-mount client (cluster Phase 1c): carry the embedded NP
            // request over TCP to the endpoint's 9P export gateway and reply with
            // the NP reply body (`[status:u64][data]`) verbatim. EVERY verb
            // is PARKED (`None` here: the reply goes out from
            // `service_remotes` when its frame completes) - a path verb on a
            // remote slot of its own, a fid verb on the held session for its
            // (endpoint, uid); `Some` is a refusal decided before any network
            // work. A fid verb answered from this arm until step 2 of the
            // async plan moved the held session onto the same parked engine.
            // A re-entrant path-verb mount (arriving while
            // we are inside a `cpu` run) never reaches this arm:
            // `drain_client_messages` refuses it with `FS_ERR_BUSY` (a bystander,
            // or a chained-cpu child) before this frame. So a mount reaching
            // here is top-level, and its park is driven by the serve loop.
            let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
            if let Some(rlen) = handle_rmount(packed_mac, call, buf, len, sessions, remotes, &mut r, auth, held, backlog) {
                reply(call, &r[..rlen]);
            }
        }
        syscall_abi::NETOP_RUN => {
            // The remote-execution client (cluster Phase 4a): frame an NP_RUN to
            // the endpoint's export, which spawns the command there and streams
            // its output back. PARKED since step 3 of the async plan (`None`
            // here: `service_remotes` answers the caller when the peer FINs),
            // so the serve loop keeps serving the spawned command's
            // imported-namespace callbacks - its `/host` reads come back to our
            // own export - without any of the re-entrant pumping `tcp_run` did.
            let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
            if let Some(rlen) = park_run(packed_mac, call, buf, len, &mut r, remotes, auth, held, pending, backlog) {
                reply(call, &r[..rlen]);
            }
        }
        syscall_abi::NETOP_KEY_HOLD
        | syscall_abi::NETOP_KEY_DROP
        | syscall_abi::NETOP_KEY_DROP_MINE
        | syscall_abi::NETOP_KEY_LIST => {
            let mut r = [0u8; 8 + 8 + 8 * syscall_abi::NET_KEY_MAX];
            let rlen = key_op(&buf[..len.min(buf.len())], held, &mut r);
            reply(call, &r[..rlen]);
            close_unheld(sessions, held);
        }
        syscall_abi::NETOP_RUN_MORE => {
            // The shell pulls the next chunk of its last cpu run's output; an
            // empty reply = end of stream. Owner-checked inside next_chunk.
            let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
            let who = syscall(syscall_abi::SENDER_TASK, 0);
            let rlen = pending.next_chunk(who, &mut r);
            reply(call, &r[..rlen]);
        }
        // An NP read verb from a *local* client: the /net synthetic filesystem
        // (cluster Phase 3), served by netd itself. The client resolved /net to a
        // stripped fspath (e.g. "/ip") and sent a direct NP request here (not
        // wrapped in NETOP_RMOUNT). Reply in the fsd shape: [status:u64][data].
        op if (ninep_abi::NP_BASE..ninep_abi::NP_LIMIT).contains(&op) => {
            const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
            let a0 = read_u64(buf, 16) as usize;
            let a1 = read_u64(buf, 24);
            let a2 = read_u64(buf, 32);
            let end = len.min(buf.len());
            let path = if HDR < end { &buf[HDR..(HDR + a0).min(end)] } else { &[][..] };
            let want = if op == ninep_abi::NP_READ || op == ninep_abi::NP_READ_AT {
                a2 as usize
            } else {
                a1 as usize
            };
            // A write's payload follows the path (a1 = data length for NP_WRITE/
            // NP_WRITE_FILE); reads carry none. Needed for /net/tcp ctl/data writes.
            let data_in: &[u8] = if op == ninep_abi::NP_WRITE || op == ninep_abi::NP_WRITE_FILE {
                let ds = HDR + a0;
                &buf[ds.min(end)..(ds + a1 as usize).min(end)]
            } else {
                &[]
            };
            let mac = if packed_mac == syscall_abi::NET_ERROR { [0u8; 6] } else { unpack_mac(packed_mac) };
            let mut r = [0u8; 8 + 544];
            let cap = (r.len() - 8).min(512);
            // A clone read takes the first free connection slot; which one is
            // known before it does, so a reply nobody hears can free it.
            let clone_slot = if path == b"/tcp/clone" { alloc_dial_slot(dials) } else { None };
            // `offset` is a read's a1, or a listing's start index, its a2.
            let offset = if op == ninep_abi::NP_READDIR { a2 } else { a1 };
            // The `/net/tcp` slots this task clones are its own, by its packed
            // identity. A message with none reaches no slot.
            let who = syscall(syscall_abi::SENDER_TASK, 0);
            let (status, dlen) = if who == syscall_abi::GET_ID_ERR && path.starts_with(b"/tcp") {
                (syscall_abi::FS_ERR_PERM, 0)
            } else {
                let root = syscall4(syscall_abi::SENDER_ID, 0, 0, 0, 0) as u32 == 0;
                net_op(op, path, offset, want.min(cap), data_in, &mut r[8..], dials, &mac, backlog, Owner::Task(who), root)
            };
            r[0..8].copy_from_slice(&status.to_le_bytes());
            // A caller that left the call (REPLY_STALE: cut short by Ctrl+C,
            // or dead) never learned the connection a clone made, so nobody
            // will close it: freed here, as fsd frees an unheard open's fid.
            if reply(call, &r[..8 + dlen]) == syscall_abi::REPLY_STALE && status < syscall_abi::FS_ERR_MIN {
                // Only a read that got its number allocated one: a read
                // past the number's start answers end of file and took none.
                if let Some(i) = clone_slot.filter(|_| dlen > 0) {
                    dials[i] = None;
                }
                // Nor the connection a `listen` read handed out: pending
                // again, the next `listen` hands it out, or the idle reap
                // takes it. Left handed out, its live owner held it unread
                // and nobody would read or close it (the third review of
                // #509).
                // Only a child of the listener the read named, and the
                // reader's own, is put back.
                if path.len() > 5 && path.starts_with(b"/tcp/") && path.ends_with(b"/listen") && path[5].is_ascii_digit() && dlen > 0 && r[8].is_ascii_digit() {
                    let listener = path[5] - b'0';
                    let m = (r[8] - b'0') as usize;
                    if let Some(c) = dials.get_mut(m).and_then(|c| c.as_mut()).filter(|c| c.parent == listener && c.owner == Owner::Task(who)) {
                        c.pending = true;
                    }
                }
            }
        }
        // Unknown op (including the supervisor's health-ping): any reply acks
        // it. The value is irrelevant to the ping sentinel.
        _ => {
            reply(call, &0u64.to_le_bytes());
        }
    }
}

/// Resolve the target via ARP, send an ICMP echo request, wait for the echo
/// reply. Returns a `NET_PING_*` code.
fn handle_ping(packed_mac: u64, target_packed: u64, backlog: &mut Backlog) -> u64 {
    if packed_mac == syscall_abi::NET_ERROR {
        return syscall_abi::NET_PING_NO_NIC;
    }
    let mac = unpack_mac(packed_mac);
    let Some(us) = our_ip() else {
        return syscall_abi::NET_PING_NO_ADDRESS;
    };
    let target = [
        target_packed as u8,
        (target_packed >> 8) as u8,
        (target_packed >> 16) as u8,
        (target_packed >> 24) as u8,
    ];
    // The restart rig's build alone (`restart-rig`, never the shipped netd):
    // the two ways the supervisor comes to restart a server, on request. The
    // addresses are TEST-NET-1's, which no host answers at.
    if cfg!(feature = "restart-rig") {
        if target == [192, 0, 2, 250] {
            // SAFETY: none, by design: a read of an address no task maps,
            // which the kernel answers by ending this task.
            unsafe { core::ptr::read_volatile(8 as *const u8) };
        }
        if target == [192, 0, 2, 251] {
            loop {
                core::hint::spin_loop();
            }
        }
        // Passes that take nothing: `NET_WAIT` and back, the mailbox never
        // read. Once the supervisor's ping is queued every wait returns at
        // once, and no frame is taken, so none of them is progress
        // (`supervisor::note_pass`): the supervisor must call this wedged
        // (`make test-net-flood`).
        if target == [192, 0, 2, 252] {
            loop {
                syscall(syscall_abi::NET_WAIT, 0);
            }
        }
        if target == [192, 0, 2, 249] {
            return cut_probe(&mac);
        }
    }

    // Through the next hop, as every other sender here goes: until
    // 2026-11-15 a ping asked the wire for the target's own address, so one
    // off the subnet could never be answered (seen on the board,
    // 2026-11-14: a ping of 192.168.0.1 from 10.0.2.34 asked who has
    // 192.168.0.1). A target with no route says what a silent one says.
    let Some(target_mac) = next_hop(&target).and_then(|hop| arp_resolve(&mac, &hop, backlog)) else {
        return syscall_abi::NET_PING_NO_ARP;
    };
    if icmp_echo(&mac, &us, &target_mac, &target, backlog) {
        syscall_abi::NET_PING_OK
    } else {
        syscall_abi::NET_PING_TIMEOUT
    }
}

/// The restart rig's build alone: `NET_RECV` asked with a buffer shorter
/// than any frame, which must answer `NET_FRAME_CUT` and never the frame's
/// own length, and [`got`], `netd`'s reading of an answer, must take that
/// for a frame too long (`make test-net-flood`). An ARP request for the
/// gateway brings a frame of 42 bytes or more; the first frame of any kind
/// within ~500 ms is judged, and logged on one line, as it came and as
/// [`got`] read it. The ping says whether both were right.
fn cut_probe(mac: &[u8; 6]) -> u64 {
    let Some(hop) = next_hop(&[10, 0, 2, 2]) else {
        return syscall_abi::NET_PING_NO_ARP;
    };
    if arp_request(mac, &hop).is_none_or(|a| send(&a).is_err()) {
        return syscall_abi::NET_PING_NO_ARP;
    }
    let mut small = [0u8; 16];
    let mut beat = now();
    let deadline = beat + 25; // ~500ms
    while now() <= deadline {
        beat = beat_if_new_tick(now(), beat);
        let r = syscall4(syscall_abi::NET_RECV, small.as_mut_ptr() as u64, small.len() as u64, 0, 0);
        if r == syscall_abi::NET_NO_FRAME {
            continue;
        }
        // One log call, so no other console line can split it.
        let mut line = [0u8; 128];
        let mut n = put(&mut line, 0, b"netd: rig: NET_RECV into 16 bytes answered ");
        if r == syscall_abi::NET_FRAME_CUT {
            n = put(&mut line, n, b"NET_FRAME_CUT");
        } else {
            n = put_dec(&mut line, n, r);
        }
        let read = got(r, small.len());
        n = put(
            &mut line,
            n,
            match read {
                Got::TooLong => b", read as a frame too long\r\n",
                Got::Frame(_) => b", read as a frame\r\n",
                Got::Nothing => b", read as nothing\r\n",
            },
        );
        log(&line[..n]);
        return if r == syscall_abi::NET_FRAME_CUT && matches!(read, Got::TooLong) {
            syscall_abi::NET_PING_OK
        } else {
            syscall_abi::NET_PING_TIMEOUT
        };
    }
    log(b"netd: rig: NET_RECV into 16 bytes: no frame came\r\n");
    syscall_abi::NET_PING_TIMEOUT
}

/// `bytes` written into `line` at `at`, as many as fit; the end.
fn put(line: &mut [u8], at: usize, bytes: &[u8]) -> usize {
    let n = bytes.len().min(line.len().saturating_sub(at));
    line[at..at + n].copy_from_slice(&bytes[..n]);
    at + n
}

/// `v` in decimal written into `line` at `at`, as [`put`].
fn put_dec(line: &mut [u8], at: usize, mut v: u64) -> usize {
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    loop {
        i -= 1;
        digits[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    put(line, at, &digits[i..])
}

/// An ARP request for `target`, broadcast, from `mac` at our address;
/// `None` with no address, when nothing may be asked.
fn arp_request(mac: &[u8; 6], target: &[u8; 4]) -> Option<[u8; 42]> {
    let us = our_ip()?;
    let mut arp = [0u8; 42];
    arp[0..6].copy_from_slice(&[0xff; 6]); // eth dst: broadcast
    arp[6..12].copy_from_slice(mac); // eth src
    arp[12..14].copy_from_slice(&[0x08, 0x06]); // ethertype: ARP
    arp[14..16].copy_from_slice(&[0x00, 0x01]); // htype: Ethernet
    arp[16..18].copy_from_slice(&[0x08, 0x00]); // ptype: IPv4
    arp[18] = 6; // hlen
    arp[19] = 4; // plen
    arp[20..22].copy_from_slice(&[0x00, 0x01]); // oper: request
    arp[22..28].copy_from_slice(mac); // sha
    arp[28..32].copy_from_slice(&us); // spa
    arp[38..42].copy_from_slice(target); // tpa
    Some(arp)
}

/// Broadcast an ARP request for `target` and poll for the reply (~500ms),
/// returning the target's MAC.
fn arp_resolve(mac: &[u8; 6], target: &[u8; 4], backlog: &mut Backlog) -> Option<[u8; 6]> {
    if arp_request(mac, target).is_none_or(|a| send(&a).is_err()) {
        return None;
    }

    let mut beat = now();
    let deadline = now() + 25; // ~500ms
    let mut frame = [0u8; 1600];
    // An ARP reply from `target` (its sender protocol address).
    let mine = |f: &[u8]| f.len() >= 42 && f[12..14] == [0x08, 0x06] && f[20..22] == [0x00, 0x02] && &f[28..32] == target;
    loop {
        if recv(mac, &mut frame, backlog, mine).is_some() {
            let mut sha = [0u8; 6];
            sha.copy_from_slice(&frame[22..28]);
            return Some(sha);
        }
        beat = beat_if_new_tick(now(), beat);
        if now() > deadline {
            return None;
        }
    }
}

/// Send an ICMP echo request to `target` (already ARP-resolved to
/// `target_mac`) and poll for the matching echo reply (~1s). Returns whether
/// a reply came back.
fn icmp_echo(mac: &[u8; 6], us: &[u8; 4], target_mac: &[u8; 6], target: &[u8; 4], backlog: &mut Backlog) -> bool {
    const IP_LEN: usize = 20;
    const ICMP_LEN: usize = 8 + PAYLOAD;
    const FRAME_LEN: usize = 14 + IP_LEN + ICMP_LEN;
    let mut f = [0u8; FRAME_LEN];

    // Ethernet.
    f[0..6].copy_from_slice(target_mac);
    f[6..12].copy_from_slice(mac);
    f[12..14].copy_from_slice(&[0x08, 0x00]); // IPv4

    // IPv4 header (offset 14).
    let ip = &mut f[14..14 + IP_LEN];
    ip[0] = 0x45; // version 4, IHL 5
    ip[1] = 0; // DSCP/ECN
    let total = (IP_LEN + ICMP_LEN) as u16;
    ip[2..4].copy_from_slice(&total.to_be_bytes());
    ip[4..6].copy_from_slice(&0u16.to_be_bytes()); // id
    ip[6..8].copy_from_slice(&0u16.to_be_bytes()); // flags/frag
    ip[8] = 64; // TTL
    ip[9] = 1; // protocol: ICMP
    // checksum (ip[10..12]) left 0 for the computation
    ip[12..16].copy_from_slice(us);
    ip[16..20].copy_from_slice(target);
    let csum = ip_checksum(&f[14..14 + IP_LEN]);
    f[24..26].copy_from_slice(&csum.to_be_bytes()); // 14 + 10

    // ICMP echo request (offset 14 + IP_LEN = 34).
    let icmp_off = 14 + IP_LEN;
    f[icmp_off] = 8; // type: echo request
    f[icmp_off + 1] = 0; // code
                         // checksum (icmp_off+2..+4) left 0 for the computation
    f[icmp_off + 4..icmp_off + 6].copy_from_slice(&ICMP_ID.to_be_bytes());
    f[icmp_off + 6..icmp_off + 8].copy_from_slice(&ICMP_SEQ.to_be_bytes());
    for (i, b) in f[icmp_off + 8..icmp_off + 8 + PAYLOAD].iter_mut().enumerate() {
        *b = i as u8;
    }
    let icmp_csum = ip_checksum(&f[icmp_off..icmp_off + ICMP_LEN]);
    f[icmp_off + 2..icmp_off + 4].copy_from_slice(&icmp_csum.to_be_bytes());

    if send(&f).is_err() {
        return false;
    }

    let mut beat = now();
    let deadline = now() + 50; // ~1s
    let mut frame = [0u8; 1600];
    loop {
        if recv(mac, &mut frame, backlog, |f| is_echo_reply(f, target)).is_some() {
            return true;
        }
        beat = beat_if_new_tick(now(), beat);
        if now() > deadline {
            return false;
        }
    }
}

/// Whether `frame` is an ICMP echo reply from `target` matching our id.
fn is_echo_reply(frame: &[u8], target: &[u8; 4]) -> bool {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return false; // not IPv4
    }
    if frame[23] != 1 {
        return false; // not ICMP (IP protocol byte = 14 + 9)
    }
    if &frame[26..30] != target {
        return false; // IP source (14 + 12) != target
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let icmp = 14 + ihl;
    if frame.len() < icmp + 6 {
        return false;
    }
    // type 0 (echo reply) and our id.
    frame[icmp] == 0 && frame[icmp + 4..icmp + 6] == ICMP_ID.to_be_bytes()
}

/// Resolve `host` to an IPv4 by sending a DNS A-record query over UDP to the
/// configured DNS server (`/etc/net`'s `dns`; QEMU user networking's with
/// no file) and parsing the response. Returns
/// `(status, packed_ip)` - the `NET_RESOLVE_*` status, and the four resolved
/// octets packed little-endian when it's `NET_RESOLVE_OK`. The first UDP
/// application in the stack (Stage 3).
fn handle_resolve(packed_mac: u64, host: &[u8], backlog: &mut Backlog) -> (u64, u64) {
    if packed_mac == syscall_abi::NET_ERROR {
        return (syscall_abi::NET_RESOLVE_NO_NIC, 0);
    }
    if our_ip().is_none() {
        return (syscall_abi::NET_RESOLVE_NO_ADDRESS, 0);
    }
    if host.is_empty() {
        return (syscall_abi::NET_RESOLVE_NXDOMAIN, 0);
    }
    match resolve_ip(&unpack_mac(packed_mac), host, backlog) {
        Ok(ip) => (syscall_abi::NET_RESOLVE_OK, pack_ip(&ip)),
        Err(code) => (code, 0),
    }
}

/// Resolve `host` to an IPv4 via a DNS A-query over UDP. `Err` is a
/// `NET_RESOLVE_*` status (`TIMEOUT` / `NXDOMAIN`). Shared by `resolve` and
/// `fetch` (which resolves the hostname before connecting).
fn resolve_ip(mac: &[u8; 6], host: &[u8], backlog: &mut Backlog) -> Result<[u8; 4], u64> {
    // No server configured is a name that cannot be asked: the timeout a
    // silent server gives. The server need not be on our subnet.
    let Some(server_mac) = dns_server().and_then(|dns| next_hop(&dns)).and_then(|hop| arp_resolve(mac, &hop, backlog)) else {
        return Err(syscall_abi::NET_RESOLVE_TIMEOUT);
    };
    let mut dns = [0u8; 300];
    let Some(dlen) = build_dns_query(host, &mut dns) else {
        return Err(syscall_abi::NET_RESOLVE_NXDOMAIN);
    };
    let mut frame = [0u8; 400];
    let Some(flen) = build_dns_frame(mac, &server_mac, &dns[..dlen], &mut frame) else {
        return Err(syscall_abi::NET_RESOLVE_NXDOMAIN);
    };
    if send(&frame[..flen]).is_err() {
        return Err(syscall_abi::NET_RESOLVE_TIMEOUT);
    }
    let mut beat = now();
    let deadline = now() + 40; // ~800ms (kept tight so a fetch's resolve+TCP
                               // total stays under the supervisor wedge threshold)
    let mut rx = [0u8; 1600];
    loop {
        if let Some(payload) = recv(mac, &mut rx, backlog, |f| dns_payload(f).is_some()).and_then(|len| dns_payload(&rx[..len])) {
            return parse_dns_a(payload).ok_or(syscall_abi::NET_RESOLVE_NXDOMAIN);
        }
        beat = beat_if_new_tick(now(), beat);
        if now() > deadline {
            return Err(syscall_abi::NET_RESOLVE_TIMEOUT);
        }
    }
}

fn pack_ip(ip: &[u8; 4]) -> u64 {
    ip[0] as u64 | (ip[1] as u64) << 8 | (ip[2] as u64) << 16 | (ip[3] as u64) << 24
}

/// The next hop for `target`: itself on our subnet, otherwise the gateway,
/// a minimal default route (`netconf::Config::next_hop`). `None` when the
/// target is off the subnet and the configuration has no gateway: there is
/// nowhere to send it.
fn next_hop(target: &[u8; 4]) -> Option<[u8; 4]> {
    netconf_now()?.next_hop(*target)
}

/// A parsed TCP segment (the fields the minimal client needs).
struct TcpSeg {
    seq: u32,
    ack: u32,
    flags: u8,
    /// The window the peer advertises: the room it has past `ack`. Read by
    /// the `/net/tcp` sender alone (the persist timer's step 2); the others
    /// send stop-and-wait into a peer that advertises a fixed window.
    window: u16,
    data_off: usize, // byte offset of the payload within the frame
    data_len: usize,
}

/// `resolve` + route + connect: a client HTTP GET over TCP. Fills `out` with
/// `[status: u64][total: u64][response bytes...]` and returns its length.
fn handle_fetch(packed_mac: u64, host: &[u8], out: &mut [u8], backlog: &mut Backlog) -> usize {
    let finish = |out: &mut [u8], status: u64, resp: &[u8]| -> usize {
        out[0..8].copy_from_slice(&status.to_le_bytes());
        out[8..16].copy_from_slice(&(resp.len() as u64).to_le_bytes());
        let n = resp.len().min(out.len() - 16);
        out[16..16 + n].copy_from_slice(&resp[..n]);
        16 + n
    };
    if packed_mac == syscall_abi::NET_ERROR {
        return finish(out, syscall_abi::NET_FETCH_NO_NIC, &[]);
    }
    if our_ip().is_none() {
        return finish(out, syscall_abi::NET_FETCH_NO_ADDRESS, &[]);
    }
    if host.is_empty() {
        return finish(out, syscall_abi::NET_FETCH_NO_ROUTE, &[]);
    }
    let mac = unpack_mac(packed_mac);
    let Ok(ip) = resolve_ip(&mac, host, backlog) else {
        return finish(out, syscall_abi::NET_FETCH_NO_ROUTE, &[]);
    };
    let Some(dst_mac) = next_hop(&ip).and_then(|hop| arp_resolve(&mac, &hop, backlog)) else {
        return finish(out, syscall_abi::NET_FETCH_NO_ROUTE, &[]);
    };

    // Minimal HTTP/1.0 request with a Host header (so name-based virtual
    // hosts like Cloudflare's serve the right site). Connection: close makes
    // the server FIN after the response, ending our receive loop.
    let mut req = [0u8; 400];
    let Some(rlen) = build_http_get(host, &mut req) else {
        return finish(out, syscall_abi::NET_FETCH_NO_ROUTE, &[]);
    };

    let mut resp = [0u8; 2048];
    let (status, got) = tcp_get(&mac, &dst_mac, &ip, 80, &req[..rlen], &mut resp, false, backlog);
    finish(out, status, &resp[..got])
}

/// Build `GET / HTTP/1.0\r\nHost: <host>\r\nConnection: close\r\n\r\n`.
fn build_http_get(host: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut w = 0;
    let mut put = |bytes: &[u8]| -> Option<()> {
        if w + bytes.len() > out.len() {
            return None;
        }
        out[w..w + bytes.len()].copy_from_slice(bytes);
        w += bytes.len();
        Some(())
    };
    put(b"GET / HTTP/1.0\r\nHost: ")?;
    put(host)?;
    put(b"\r\nConnection: close\r\n\r\n")?;
    Some(w)
}

/// A minimal client-side TCP connection: SYN handshake, send `request`, read
/// the response (in-order reassembly), clean FIN teardown. One connection,
/// bounded by short timeouts (kept under the supervisor wedge threshold).
/// Returns `(NET_FETCH_* status, bytes copied into resp)`.
#[allow(clippy::too_many_arguments)]
fn tcp_get(mac: &[u8; 6], dst_mac: &[u8; 6], target: &[u8; 4], dst_port: u16, request: &[u8], resp: &mut [u8], framed: bool, backlog: &mut Backlog) -> (u64, usize) {
    let mut frame = [0u8; 1600];
    let mut rx = [0u8; 1600];
    // A fresh source port (and a derived ISN) per connection, so back-to-back
    // remote-mount round trips never reuse a 4-tuple the peer still holds in
    // TIME_WAIT (which silently drops the SYN - see next_src_port).
    let src_port = next_src_port();
    let isn = TCP_ISN ^ ((src_port as u32) << 8);

    // SYN, retransmitted up to SYN_TRIES times. A single SYN with no retransmit
    // (the original) failed the whole op if that one packet was dropped - which a
    // freshly-connected QEMU socket link (the two-VM cluster) can do to the very
    // first frame. Each try resends the SYN and waits a short window for the
    // SYN-ACK; a dropped SYN or SYN-ACK is recovered within the same op.
    const SYN_TRIES: u32 = 4;
    const SYN_WAIT_TICKS: u64 = 12; // per try (~a few hundred ms under TCG)
    let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, isn, 0, TCP_SYN, true, &[], &mut frame) else {
        return (syscall_abi::NET_FETCH_TIMEOUT, 0);
    };
    let mut beat = now();
    let their_isn = 'handshake: {
        let mut tries = 0u32;
        loop {
            if send(&frame[..n]).is_err() {
                return (syscall_abi::NET_FETCH_TIMEOUT, 0);
            }
            tries += 1;
            let deadline = now() + SYN_WAIT_TICKS;
            loop {
                if let Some(len) = recv(mac, &mut rx, backlog, |f| parse_tcp(f, target, dst_port, src_port).is_some()) {
                    if let Some(s) = parse_tcp(&rx[..len], target, dst_port, src_port) {
                        if s.flags & TCP_RST != 0 {
                            return (syscall_abi::NET_FETCH_REFUSED, 0);
                        }
                        if s.flags & (TCP_SYN | TCP_ACK) == (TCP_SYN | TCP_ACK) && s.ack == isn + 1 {
                            break 'handshake s.seq;
                        }
                    }
                }
                beat = beat_if_new_tick(now(), beat);
                if now() > deadline {
                    break; // this try timed out - resend the SYN (if tries left)
                }
            }
            if tries >= SYN_TRIES {
                return (syscall_abi::NET_FETCH_TIMEOUT, 0);
            }
        }
    };

    let snd_nxt = isn + 1;
    let mut rcv_nxt = their_isn.wrapping_add(1);
    // ACK the SYN-ACK, then send the request (PSH|ACK).
    if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_ACK, false, &[], &mut frame) {
        let _ = send(&frame[..n]);
    }
    let mut snd_nxt = snd_nxt;
    if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_PSH | TCP_ACK, false, request, &mut frame) {
        let _ = send(&frame[..n]);
        snd_nxt = snd_nxt.wrapping_add(request.len() as u32);
    }

    // Receive the response until it is COMPLETE, then the peer's FIN, then a
    // deadline (~1s), in that order of preference.
    //
    // `framed` says the reply carries its own length (`[u32 len][body]`) - the
    // 9P export's shape. Then EOF is not needed to know the reply ended, and
    // waiting for one is merely a habit: this returns as soon as the framed
    // body is complete.
    //
    // NOT unconditional, because the other caller is the HTTP fetch on port 80,
    // whose response has no length prefix this code parses - `Connection: close`
    // IS its terminator. Making both length-aware would have ended every fetch
    // at four bytes of "HTTP".
    //
    // Why this matters beyond a small latency win: it is the prerequisite for
    // the export becoming a SESSION (decision 3, docs/roadmap/roadmap-fid-verbs.md).
    // A session never FINs between requests, so a client that waits for one
    // stalls into the deadline on every single request. Landing it FIRST, and
    // separately, is deliberate - it is verifiable against today's
    // FIN-closing export, and it is needed under every option for the wire
    // signal that is still undecided.
    let mut got = 0usize;
    let mut fin = false;
    let mut deadline = now() + 50;
    loop {
        if let Some(len) = recv(mac, &mut rx, backlog, |f| parse_tcp(f, target, dst_port, src_port).is_some()) {
            if let Some(s) = parse_tcp(&rx[..len], target, dst_port, src_port) {
                if s.flags & TCP_RST != 0 {
                    break;
                }
                if s.data_len > 0 && s.seq == rcv_nxt {
                    let take = s.data_len.min(resp.len() - got);
                    resp[got..got + take].copy_from_slice(&rx[s.data_off..s.data_off + take]);
                    got += take;
                    rcv_nxt = rcv_nxt.wrapping_add(s.data_len as u32);
                    if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_ACK, false, &[], &mut frame) {
                        let _ = send(&frame[..n]);
                    }
                    // Complete framed reply in hand? CLOSE, then stop.
                    //
                    // Not a bare `break`. `pump_send` has MAX_BURST = 1, so the
                    // export's FIN is always a SEPARATE segment after the last
                    // data segment - which means breaking here leaves that FIN
                    // in flight, unacked, and this side never sends one either.
                    // The exporting node's slot then sits in `Closing` until
                    // `service_rto` gives up (five doublings, ~6-9s), and its
                    // pool is only MAX_CONNS deep. Ending a connection is this
                    // side's job the moment it stops listening to it.
                    if framed && got >= ninep_abi::NP_NET_LEN_PREFIX {
                        let flen = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]) as usize;
                        if got >= ninep_abi::NP_NET_LEN_PREFIX + flen {
                            // CONSUME A COALESCED FIN FIRST. This breaks past
                            // the FIN arm below, so a peer that piggybacks its
                            // FIN on the last data segment would otherwise get
                            // a FIN|ACK acking only the data - leaving its FIN
                            // unacked and its slot retransmitting into an
                            // ephemeral port we no longer track, which is the
                            // exact failure this early close exists to prevent.
                            //
                            // The in-tree exporter never coalesces (MAX_BURST
                            // = 1, so its FIN is always its own segment). A host
                            // TCP stack MAY - np9p_server.py does `sendall` then
                            // `shutdown(SHUT_WR)` with nothing between - but on
                            // an idle connection `sendall` hands the data to the
                            // kernel, which transmits it immediately, so the FIN
                            // almost always lands in its own segment there too.
                            //
                            // SO THIS ARM IS UNEXERCISED BY ANY RIG IN THE TREE,
                            // and that is stated rather than left for someone to
                            // discover: if the `+ 1` here were wrong, neither
                            // `make test` nor `run-image-9p-client` would
                            // notice. Covering it needs a peer that can be MADE
                            // to coalesce, which a Python peer cannot do
                            // reliably (it is the host kernel's choice, not the
                            // script's). Kept because the cost of being wrong -
                            // a stranded slot out of a pool of four - is worse
                            // than the cost of a branch that rarely runs.
                            if s.flags & TCP_FIN != 0 {
                                rcv_nxt = rcv_nxt.wrapping_add(1);
                            }
                            if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_FIN | TCP_ACK, false, &[], &mut frame) {
                                let _ = send(&frame[..n]);
                            }
                            // `fin` deliberately NOT set: it means "the peer
                            // FIN'd" everywhere else here, and the only thing
                            // it feeds is `got > 0 || fin`, which `got > 0`
                            // already satisfies on this path. A flag that stops
                            // meaning its name is how the next reader is misled.
                            break;
                        }
                    }
                    deadline = now() + 50; // extend while making progress
                }
                if s.flags & TCP_FIN != 0 {
                    rcv_nxt = rcv_nxt.wrapping_add(1); // FIN consumes one sequence number
                    // ACK the FIN, then send our own FIN to close cleanly.
                    if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_ACK, false, &[], &mut frame) {
                        let _ = send(&frame[..n]);
                    }
                    if let Some(n) = build_tcp(mac, dst_mac, target, src_port, dst_port, snd_nxt, rcv_nxt, TCP_FIN | TCP_ACK, false, &[], &mut frame) {
                        let _ = send(&frame[..n]);
                    }
                    fin = true;
                    break;
                }
            }
        }
        beat = beat_if_new_tick(now(), beat);
        if got >= resp.len() || now() > deadline {
            break;
        }
    }

    if got > 0 || fin {
        (syscall_abi::NET_FETCH_OK, got)
    } else {
        (syscall_abi::NET_FETCH_TIMEOUT, 0)
    }
}



/// The collected output of the most recent `cpu` run, delivered to the shell one
/// `MSG_MAX_LEN` chunk at a time (the shell pulls with `NETOP_RUN_MORE`). netd
/// holds it here between pull calls - a single pending run at a time, in
/// `Tables` (no mutable statics). Bounded by `RUN_OUT_MAX` (the remote's own send
/// buffer caps it too); truly unbounded streaming as the child produces is a
/// later refinement (see `docs/roadmap/roadmap-cluster.md`). The `owner` check means only
/// the task that issued the run may pull its output - by packed task identity
/// (`SENDER_TASK`), so a task that later lands in the issuer's reaped slot
/// cannot pull it.
const RUN_OUT_MAX: usize = 2048;

/// What the caller of a run sent with its user's credential is told when the
/// user's last key goes before the run ends, or before it is sent.
const RUN_UNHELD_NOTE: &[u8] = b"\r\ncpu: the run was ended here: its user is no longer logged in\r\n";
const _: () = assert!(RUN_UNHELD_NOTE.len() <= RUN_OUT_MAX);
struct PendingRun {
    active: bool,
    owner: u64,
    len: usize,
    cursor: usize,
    buf: [u8; RUN_OUT_MAX],
}
impl PendingRun {
    fn new() -> Self {
        PendingRun { active: false, owner: 0, len: 0, cursor: 0, buf: [0; RUN_OUT_MAX] }
    }
    /// Copy the next chunk (up to `out.len()`, capped at `MSG_MAX_LEN`) for task
    /// `who` into `out`; returns its length, or 0 when exhausted / not the owner
    /// (0 = end of stream, which the shell's pull loop stops on).
    fn next_chunk(&mut self, who: u64, out: &mut [u8]) -> usize {
        if !self.active || self.owner != who || self.cursor >= self.len {
            return 0;
        }
        let cap = out.len().min(syscall_abi::MSG_MAX_LEN as usize);
        let chunk = (self.len - self.cursor).min(cap);
        out[..chunk].copy_from_slice(&self.buf[self.cursor..self.cursor + chunk]);
        self.cursor += chunk;
        if self.cursor >= self.len {
            self.active = false; // fully delivered
        }
        chunk
    }
}

/// DELIBERATELY NOT `#[inline(never)]`, unlike `park_rmount` and
/// `park_session`, and the difference was measured rather than reasoned. Those
/// two have a sibling branch with its own big buffers, so keeping each in its
/// own frame stops `handle_rmount` carrying both at once. This one's only
/// caller is `handle_client`, whose frame ALREADY holds the ping/resolve/fetch
/// buffers, and those lifetimes are disjoint from this one's: inlined, the
/// compiler overlaps them in the same slots. Adding the attribute here pushed
/// the deepest chain from 1936 to 3072 bytes past netd's guard page at 48 KB.
/// The step-1 lesson ("each branch holds its own buffers in its OWN frame")
/// is about SIBLINGS, not about depth in general.
#[allow(clippy::too_many_arguments)]
fn park_run(packed_mac: u64, call: u64, buf: &[u8], len: usize, out: &mut [u8], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], auth: &Auth, held: &held::Held, pending: &mut PendingRun, backlog: &mut Backlog) -> Option<usize> {
    // Captured before any receive: an unfiltered receive replaces the captured
    // sender, so reading this later could name whoever's message was drained
    // last. Nothing here receives any more, but the ordering rule stands and
    // is cheaper to keep than to re-derive.
    let owner = syscall(syscall_abi::SENDER_TASK, 0);
    // And its uid, whose held key (if any) signs the run's credential (step 8),
    // read in the same handler for the same reason.
    let uid = syscall4(syscall_abi::SENDER_ID, 0, 0, 0, 0) as u32;
    let fail = |out: &mut [u8], msg: &[u8]| -> Option<usize> {
        let n = msg.len().min(out.len());
        out[..n].copy_from_slice(&msg[..n]);
        Some(n)
    };
    // A caller with no identity cannot own a run: GET_ID_ERR would be the
    // owner AND what any later identity-less message answers, so the two would
    // match. Every real task has an identity since the boot slots got their
    // generations; this is the fail-closed answer if that ever stops being so.
    if owner == syscall_abi::GET_ID_ERR {
        return fail(out, b"cpu: caller has no task identity\r\n");
    }
    if packed_mac == syscall_abi::NET_ERROR || len < syscall_abi::NETOP_RMOUNT_MSG {
        return fail(out, b"cpu: no network\r\n");
    }
    let ep = syscall_abi::NETOP_RMOUNT_ENDPOINT;
    let ip = [buf[ep], buf[ep + 1], buf[ep + 2], buf[ep + 3]];
    let port = u16::from_le_bytes([buf[ep + 4], buf[ep + 5]]);
    let cmdline = &buf[syscall_abi::NETOP_RMOUNT_MSG..len];
    let hdr = ninep_abi::NP_REQ_PAYLOAD as usize; // 48
    let clen = cmdline.len().min(ninep_abi::NP_NET_MAX - hdr);

    // Build the NP_RUN message: [NP_RUN][tree=0][a0=cmdlen][a1=our ip][a2=our
    // port][cmdline]. a1/a2 carry OUR endpoint (cluster Phase 4b): the remote
    // spawns the command with a /host mount back to us, so it reads *our* files
    // at /host/... while running there. This bare message is then framed + signed
    // by the service pass (`Parked::raw`).
    let mut np = [0u8; ninep_abi::NP_NET_MAX];
    np[0..8].copy_from_slice(&ninep_abi::NP_RUN.to_le_bytes()); // verb
    np[16..24].copy_from_slice(&(clen as u64).to_le_bytes()); // a0 = cmdlen
    let Some(our) = our_ip() else {
        return fail(out, b"cpu: this machine has no address yet (asked for by DHCP, no lease held)\r\n");
    };
    let our_ip_packed = (our[0] as u64) | ((our[1] as u64) << 8) | ((our[2] as u64) << 16) | ((our[3] as u64) << 24);
    np[24..32].copy_from_slice(&our_ip_packed.to_le_bytes()); // a1 = our ip
    np[32..40].copy_from_slice(&(ninep_abi::NP_NET_PORT as u64).to_le_bytes()); // a2 = our port
    np[hdr..hdr + clen].copy_from_slice(&cmdline[..clen]);

    // WHO is asking, resolved to a name FIRST - see the ordering note in
    // `handle_rmount`. A machine that cannot name its own caller does not get to
    // send an unnamed request; the far side would refuse it anyway, and failing
    // here reports the real reason rather than the peer's.
    let mut who = [0u8; ninep_abi::NP_NAME_LEN];
    match caller_name(&mut who) {
        LineScan::Found => {}
        // Transient (no disk mounted yet, or fsd restarting) vs settled (this
        // machine genuinely has no account for the calling uid). Same refusal,
        // different thing to go and fix.
        LineScan::Unreadable => {
            return fail(out, b"cpu: cannot read /etc/passwd yet to name the calling user (try again)\r\n")
        }
        LineScan::NoDatabase => {
            return fail(out, b"cpu: this machine has no readable /etc/passwd, so it cannot name the calling user\r\n")
        }
        LineScan::NotFound => {
            return fail(out, b"cpu: this machine has no account for the calling user\r\n")
        }
    }

    // A no-key client can't sign, so it is refused now, before anything is
    // sent. The framing and signing (the export-hardening phase) are the
    // service pass's, like every park's (`Parked::raw`).
    if !auth.can_send() {
        return fail(out, b"cpu: cannot authenticate (no /etc/cluster/id to sign with, or the request does not fit)\r\n");
    }

    let mac = unpack_mac(packed_mac);
    let Some(dst_mac) = next_hop(&ip).and_then(|hop| arp_resolve(&mac, &hop, backlog)) else {
        return fail(out, b"cpu: remote unreachable\r\n");
    };
    // PARK it (step 3 of docs/roadmap/roadmap-async-rmount.md). This used to
    // call `tcp_run`, which drove the run's connection while re-entrantly
    // pumping the export and the mailbox, because a cpu child's Phase 4b
    // `/host` reads come back to *our* export as frames that must be served
    // DURING the run - a plain blocking read would have deadlocked. Parking
    // makes that machinery unnecessary rather than cheaper: the serve loop is
    // never blocked, so it serves the export, acks the health ping and drives
    // every other client while the run is in flight, and the re-entrant drain
    // (with its by-sender refusal, #147) is gone with it.
    //
    // The output is collected by `service_remotes`, which drains the slot's
    // receive buffer into `pending` as it arrives and answers the caller on the
    // peer's FIN. `pending` is cleared here so a previous run's output can
    // never be handed to this caller if this one fails.
    // ONE run at a time, refused before `pending` is touched. `PendingRun` is a
    // single buffer with a single owner, and until step 3 two runs could not
    // coexist: `tcp_run` blocked the loop for the whole first one, and #147's
    // by-sender refusal turned away the second client's request. Step 3 removed
    // both, and with `MAX_REMOTE` 2 both runs fit in the table - so without this
    // the second park would take `pending.owner` from the first, and the first
    // caller would be answered empty while the second received the first's
    // bytes prepended to its own (review of #154). Refusing is honest and the
    // shell retries; sharing the buffer is not.
    if remotes.iter().any(|r| matches!(r, Some(r) if matches!(&r.parked, Some(pk) if pk.verb == ninep_abi::NP_RUN))) {
        return fail(out, b"cpu: a run is already in flight (try again)\r\n");
    }
    pending.active = false;
    pending.len = 0;
    pending.cursor = 0;
    pending.owner = owner;
    // DECISION 7'S ANCHOR. A run's reply is an unsigned stream, so
    // `expect_key` verifies nothing on it; it holds instead the key of the
    // `authorized` line for the address dialled, the machine whose `/host`
    // callbacks claiming `who` this export accepts while the run is in flight
    // (`run_in_flight`). No line, no anchor: zeros, which `run_in_flight`
    // reads as none.
    let anchor = clusterkeys::find_by_ip(auth.authorized(), &ip).map_or([0u8; clusterkeys::KEY_LEN], |peer| peer.key);
    // Attested from the park on if a key is held for the user now (review of
    // the run decision): the run is theirs from the moment they typed `cpu`,
    // so a key lost before the send ends it, rather than letting it go out
    // unattested and outlive them (`sign_parked`).
    let standing = held.park_run(uid, anchored(&anchor));
    match park_remote(&dst_mac, ip, port, ninep_abi::NP_RUN, owner, call, &who, standing, &np[..hdr + clen], anchor, remotes) {
        Ok(()) => None,
        Err(msg) => fail(out, msg),
    }
}

/// Park a run's raw NP request on a free remote slot, for the service pass to
/// frame and sign as `who` (`Parked::raw`), as every park does. `park_run` has
/// already refused a machine that cannot sign. `Err` is the text to answer the
/// caller with.
#[allow(clippy::too_many_arguments)]
fn park_remote(dst_mac: &[u8; 6], ip: [u8; 4], port: u16, verb: u64, caller: u64, call: u64, who: &[u8; ninep_abi::NP_NAME_LEN], standing: heldkeys::Standing, np: &[u8], anchor: [u8; clusterkeys::KEY_LEN], remotes: &mut [Option<RemoteConn>; MAX_REMOTE]) -> Result<(), &'static [u8]> {
    let Some(slot) = remotes.iter().position(|r| r.is_none()) else {
        return Err(b"cpu: no free connection for the run (try again)\r\n");
    };
    if NP_SIGNED_NP_OFF + np.len() > REMOTE_SBUF {
        return Err(b"cpu: the command line does not fit one request\r\n");
    }
    remotes[slot] = Some(new_wire(remote_src_port(slot)));
    let wire = remotes[slot].as_mut().unwrap();
    let raw = park_raw(&mut wire.sbuf, np).unwrap(); // fits: checked above
    wire.peer_ip = ip;
    wire.peer_mac = *dst_mac;
    wire.peer_port = port;
    wire.state = DialState::Connecting; // the pump sends the SYN
    // The run's reply is a STREAM ended by the peer's FIN, not a framed NP
    // reply, and it carries no signature (cpu output is reply-unauthenticated,
    // stated in the auth design). `verb == NP_RUN` is what tells
    // `service_remotes` both of those things; no extra field is needed.
    // `since: 0` for the reason `park_rmount` gives: the clock starts at the
    // first send, never at the park.
    wire.parked = Some(Parked { caller, call, nonce: [0; ninep_abi::NP_NONCE_LEN], expect_key: anchor, since: 0, who: *who, standing, verb, opening: false, raw });
    Ok(())
}

/// How many held client sessions (Decision 4) `netd` keeps at once: a session
/// per (endpoint, uid) whose fids are live. Bounded and small, like `MAX_DIAL`:
/// a node talks to a handful of peers. Each slot is a whole `SessionConn`
/// (its send and receive buffers plus the held first verb, ~2.7 KB) resident
/// in `Tables`. Until 2026-11-11 that was `serve`'s frame and this traded
/// directly against netd's stack headroom, like `MAX_DIAL` and `MAX_REMOTE`;
/// it is heap now, and the size was not raised when that changed. A new session with the table full is
/// refused `FS_ERR_BUSY`, the same answer the far side's session budget gives,
/// never by evicting a live one.
const MAX_CLIENT_SESSIONS: usize = 3;

/// Ticks (`now()`) of inactivity before a held client session is reaped as a
/// BACKSTOP, the `idle_ticks` `pump_dials` runs the session table with.
/// Deliberately ABOVE `CONN_IDLE_TICKS` (the far side's 30 s reap): the normal
/// path closes a session on its last clunk, and this only cleans up after a
/// client that crashed without clunking - by which time the far side has
/// certainly reaped its half, so this never drops a live-but-slow session under
/// its holder (Decision 3's rule, applied to the client side). It has to be
/// per table: the engine's own `DIAL_IDLE_TICKS` (12 s) would reap a held
/// session between one C program's `open()` and its next `read()`.
const CLIENT_SESSION_IDLE_TICKS: u64 = 2000;
// Inside the held slot's backstop, which would otherwise cut this period short.
const _: () = assert!(CLIENT_SESSION_IDLE_TICKS < dialslots::HELD_IDLE_TICKS);

/// Strip a framed, sealed export reply (`[u32 len][sig:64][status:u64][data]`)
/// and return the `(start, len)` of the NP reply body within `resp`, or `None`
/// if the length or the reply signature fails against `expect_key` and the
/// nonce WE sent. The one place a client trusts a byte off the wire: every
/// parked reply, path verb or session verb, is verified through it from
/// `service_remotes`, so the check is spelled once (Decision 3's client-side
/// asymmetry - the key is the one for the address we dialled, not merely one
/// we authorize).
fn verify_sealed(resp: &[u8], got: usize, nonce: &[u8; ninep_abi::NP_NONCE_LEN], expect_key: &[u8; clusterkeys::KEY_LEN]) -> Option<(usize, usize)> {
    if got < ninep_abi::NP_NET_LEN_PREFIX + 8 {
        return None;
    }
    let body_len = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]) as usize;
    let body_start = ninep_abi::NP_NET_LEN_PREFIX;
    let body_end = (body_start + body_len).min(got);
    let body = &resp[body_start..body_end];
    let sl = ninep_abi::NP_SIG_LEN;
    if body.len() < sl + 8 {
        return None;
    }
    let mut sig = [0u8; ninep_abi::NP_SIG_LEN];
    sig.copy_from_slice(&body[..sl]);
    let mut pfx = [0u8; ninep_abi::SIG_DOMAIN_MAX + ninep_abi::NP_NONCE_LEN];
    let tag = ninep_abi::SIG_DOMAIN_REPLY;
    pfx[..tag.len()].copy_from_slice(tag);
    pfx[tag.len()..tag.len() + nonce.len()].copy_from_slice(nonce);
    if !ed25519::verify_prefixed(expect_key, &pfx[..tag.len() + nonce.len()], &body[sl..], &sig) {
        return None;
    }
    Some((body_start + sl, body.len() - sl))
}

/// Park a FID verb on a held session slot (Decision 4 of
/// docs/roadmap/roadmap-fid-verbs.md, made asynchronous by step 2 of
/// docs/roadmap/roadmap-async-rmount.md): the far export's fid is a number on
/// ONE connection and dies with it, so every verb of a remote fid's life must
/// ride the same slot, found by `(ip, port, uid)`. On a live session the verb
/// is written raw into the slot's send buffer for the service pass to sign
/// (`Parked::raw`) and the caller is recorded, as `park_rmount` does. With no
/// session the park is TWO-PHASE: the slot is opened with an `NP_SESSION`
/// (itself left raw for the service pass) and the verb waits in
/// `Wire::held`, signed and sent by `service_remotes` only once the far side
/// has answered 0 - the export serves one framed request per session reset,
/// so the two cannot be pipelined, and signing the verb first would spend a
/// nonce on a request that may never be sent. `Err` is the status to fail the
/// caller with now: `FS_ERR_AUTH` (no key for the peer, or nothing to sign
/// with), or `FS_ERR_BUSY` for a second verb on a session whose first is still
/// in flight, and for the slot budget. The overlap refusal is a STATED LIMIT
/// the blocking path made unspellable: two fid verbs from one uid to one
/// endpoint could never overlap while the first held the event loop. libc's
/// `read()` loop does not retry on `FS_ERR_BUSY`, so two C programs sharing
/// one remote mount under one user can see a read fail busy; that is the
/// limit, not a bug to chase, until a queue is worth its stack.
/// Not inlined: its own frame, for the reason `park_rmount` gives.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn park_session(dst_mac: &[u8; 6], ip: [u8; 4], port: u16, uid: u32, verb: u64, caller: u64, call: u64, who: &[u8; ninep_abi::NP_NAME_LEN], expect_key: Option<[u8; clusterkeys::KEY_LEN]>, auth: &Auth, held: &held::Held, msg: &[u8], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS]) -> Result<(), u64> {
    let Some(expect_key) = expect_key else {
        return Err(syscall_abi::FS_ERR_AUTH);
    };
    // Refused now if this machine cannot sign at all; the signing itself is
    // the service pass's (`Parked::raw`).
    if !auth.can_send() {
        return Err(syscall_abi::FS_ERR_AUTH);
    }
    let np = &msg[..msg.len().min(REMOTE_NP_MAX)];
    // A live session for this (endpoint, uid): one still opening (it is parked,
    // so the verb is refused busy below) or established. A closing or closed
    // one is spent - its fids died with the connection - and is not found, so
    // the verb opens a fresh session beside it until the pump reaps it.
    //
    // And a session opened under a user's credential is live only while that
    // user still has a key held by a login that is alive (user-keys step 8):
    // a keyed frame carries no credential, so riding such a session after the
    // logout, or after the login was killed and before the idle pass reaps its
    // key, would be served as the attested user. Asked HERE, in the one lookup
    // every verb goes through, rather than relying on each path that loses a
    // key to have called `close_unheld` first (high review of step 8). Such a
    // session for this endpoint and uid is CLOSED here, not passed over: one
    // passed over stayed Established beside the fresh session this verb
    // opens, and a later login of the same user made it usable again, the
    // first in slot order, so the fresh session's fids were sent down it
    // (medium review of step 8). Liveness is asked once, for the one uid.
    let key_live = held.holds_live(uid);
    if !key_live {
        for c in sessions.iter_mut().flatten() {
            if c.peer_ip == ip && c.peer_port == port && c.uid == uid && c.keys[0].attested {
                close_one_unheld(c);
            }
        }
    }
    let live = sessions.iter().position(|s| {
        matches!(s, Some(s) if s.peer_ip == ip && s.peer_port == port && s.uid == uid
            && matches!(s.state, DialState::Connecting | DialState::Established)
            && !(s.keys[0].attested && !key_live))
    });
    if let Some(i) = live {
        let s = sessions[i].as_mut().unwrap();
        // Pick up a re-resolved next hop. `handle_rmount` runs ARP fresh on
        // every verb, so if the peer's (or gateway's) MAC changed since this
        // session opened, adopt the new one rather than sending every round
        // trip to the stale MAC until the idle reap (review of the
        // client-session PR).
        s.peer_mac = *dst_mac;
        // One verb in flight per session. `slen != 0` with nothing parked would
        // mean the previous request was never fully acked before its reply
        // completed, which TCP does not do; refused rather than overwritten.
        if s.parked.is_some() || s.slen != 0 {
            return Err(syscall_abi::FS_ERR_BUSY);
        }
        // The caller's uid now resolves to another name than the one this
        // session was opened as (its /etc/passwd line changed meanwhile).
        // Refused, not run as the opener: on a keyed session the frame carries
        // no name, so the far side would serve it as whoever signed the
        // NP_SESSION (review of step 7). The session and its fids are left to
        // their holder; the refused caller can open a fresh one under the new
        // name once they are closed.
        if s.keys[0].opener != *who {
            return Err(syscall_abi::FS_ERR_AUTH);
        }
        let Some(raw) = park_raw(&mut s.sbuf, np) else {
            return Err(syscall_abi::FS_ERR_AUTH);
        };
        s.rlen = 0;
        // since = 0: the clock starts when the request is SENT, in
        // `pump_dials`, never here. The connection is open, so no SYN will
        // stamp it - the Established send branch does. Stamping it here would
        // age a verb whose bytes have not left: `drain_client_messages` can
        // still reach `handle_run` in the same pass, and `tcp_run` holds the
        // loop for up to 300 ticks while pumping neither table, so a verb
        // parked at `now()` would answer FS_ERROR and destroy a live session's
        // fids over a peer that was never asked (review of #152). This is the
        // same rule, and the same reason, as `park_rmount`'s.
        s.parked = Some(Parked { caller, call, nonce: [0; ninep_abi::NP_NONCE_LEN], expect_key, since: 0, who: *who, standing: heldkeys::Standing::parked(uid, anchored(&expect_key)), verb, opening: false, raw });
        return Ok(());
    }
    let Some(slot) = sessions.iter().position(|s| s.is_none()) else {
        return Err(syscall_abi::FS_ERR_BUSY); // our own session budget
    };
    // Built IN the slot, as `park_rmount` builds its `RemoteConn`: a
    // `SessionConn` is ~2.7 KB and this frame is not where it belongs.
    sessions[slot] = Some(new_wire(remote_src_port(MAX_REMOTE + slot)));
    let s = sessions[slot].as_mut().unwrap();
    // Phase one: the NP_SESSION, a bare verb in a full request header, written
    // raw straight into the slot (no array on this frame) for the service pass
    // to sign. `new_wire` zeroed `sbuf`, so the rest of the header is zero.
    const SESSION_LEN: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    s.sbuf[NP_SIGNED_NP_OFF..NP_SIGNED_NP_OFF + 8].copy_from_slice(&ninep_abi::NP_SESSION.to_le_bytes());
    // The verb waits for phase two.
    s.held[..np.len()].copy_from_slice(np);
    s.held_len = np.len();
    s.uid = uid;
    s.keys[0].opener = *who;
    s.fids = 0;
    s.peer_ip = ip;
    s.peer_mac = *dst_mac;
    s.peer_port = port;
    s.state = DialState::Connecting; // the pump sends the SYN
    // since = 0: the deadline clock starts at the first SYN send, in
    // `pump_dials`, for the reason `park_rmount` gives.
    s.parked = Some(Parked { caller, call, nonce: [0; ninep_abi::NP_NONCE_LEN], expect_key, since: 0, who: *who, standing: heldkeys::Standing::parked(uid, anchored(&expect_key)), verb, opening: true, raw: SESSION_LEN as u16 });
    Ok(())
}

/// The remote-mount relay. `Some(n)` is a reply of `n` bytes in `out` to send
/// now: a refusal decided here, before any network work. `None` means the
/// request was PARKED and its reply will go out from `service_remotes` when
/// its frame completes (Decision 1 of docs/roadmap/roadmap-async-rmount.md):
/// a path verb on a remote slot of its own, a fid verb on the held session
/// for its (endpoint, uid). Nothing here waits on the network any more. Not
/// inlined: it is kept its own frame so `handle_client`'s callers do not
/// carry it. (This doc used to say the re-entrant drain calls this; it does
/// not - since #147 that drain refuses every identified sender with
/// `FS_ERR_BUSY` before `handle_client`'s frame is built.)
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn handle_rmount(packed_mac: u64, call: u64, buf: &[u8], len: usize, sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], out: &mut [u8], auth: &Auth, held: &held::Held, backlog: &mut Backlog) -> Option<usize> {
    // A bare-status failure reply the shell surfaces cleanly. `st` distinguishes
    // an unreachable peer (NO_FS) from an auth failure (FS_ERR_AUTH).
    let fail = |out: &mut [u8], st: u64| -> Option<usize> {
        out[0..8].copy_from_slice(&st.to_le_bytes());
        Some(8)
    };
    if packed_mac == syscall_abi::NET_ERROR || len < syscall_abi::NETOP_RMOUNT_MSG {
        return fail(out, syscall_abi::NO_FS);
    }
    let ep = syscall_abi::NETOP_RMOUNT_ENDPOINT;
    let ip = [buf[ep], buf[ep + 1], buf[ep + 2], buf[ep + 3]];
    let port = u16::from_le_bytes([buf[ep + 4], buf[ep + 5]]);
    let msg = &buf[syscall_abi::NETOP_RMOUNT_MSG..len];

    // WHO is asking, resolved to a name BEFORE any TCP work (the TCP path
    // re-enters the event loop, whose unfiltered receives would replace the
    // captured `SENDER_ID` credential). A no-name caller cannot be spoken for,
    // so it refuses to send rather than send an unnamed request.
    let mut who = [0u8; ninep_abi::NP_NAME_LEN];
    match caller_name(&mut who) {
        LineScan::Found => {}
        LineScan::Unreadable => return fail(out, syscall_abi::NO_FS),
        LineScan::NoDatabase => return fail(out, syscall_abi::FS_ERR_NOT_FOUND),
        LineScan::NotFound => return fail(out, syscall_abi::FS_ERR_AUTH),
    }
    // The LOCAL sender's uid, the session key's user half. Idempotent and equal
    // to the value `caller_name` just read (no receive happens between), so the
    // name and the uid name the same caller.
    let uid = syscall4(syscall_abi::SENDER_ID, 0, 0, 0, 0) as u32;
    // And the caller's full identity, for a parked reply. Read HERE, before
    // the ARP below receives frames: an unfiltered receive replaces it.
    let caller = syscall(syscall_abi::SENDER_TASK, 0);

    // WHOSE SIGNATURE WILL WE ACCEPT ON THE REPLY? Resolved BEFORE sending, so a
    // stale or missing line for the dialled address refuses the request rather
    // than letting a mutating verb land and then reporting FS_ERR_AUTH (the
    // write happened, the shell said it did not - a hoist that costs nothing).
    let expect_key = if auth.signing.is_some() {
        match clusterkeys::find_by_ip(auth.authorized(), &ip) {
            Some(peer) => Some(peer.key),
            None => return fail(out, syscall_abi::FS_ERR_AUTH),
        }
    } else {
        None
    };

    let mac = unpack_mac(packed_mac);
    let Some(dst_mac) = next_hop(&ip).and_then(|hop| arp_resolve(&mac, &hop, backlog)) else {
        return fail(out, syscall_abi::NO_FS);
    };

    // Route by verb. A fid verb (open/pread/pwrite/fstat/clunk - every non-Path
    // `shape`, the ABI set in one place) needs the far export's per-connection
    // fid alive from open() to close(), so it rides a HELD session (Decision 4).
    // Every other verb carries its own path and needs no handle, so it gets a
    // connection of its own, opened and closed per call. Either way the request
    // is parked on its slot's own buffers; each branch is its own frame.
    let verb = if msg.len() >= 8 { read_u64(msg, 0) } else { 0 };
    let parked = if shape(verb) != Shape::Path {
        park_session(&dst_mac, ip, port, uid, verb, caller, call, &who, expect_key, auth, held, msg, sessions)
    } else {
        park_rmount(&dst_mac, ip, port, verb, caller, call, &who, uid, expect_key, auth, msg, remotes)
    };
    match parked {
        Ok(()) => None,
        Err(st) => fail(out, st),
    }
}

/// Park a path-verb remote request on a free remote slot: write the NP message
/// raw into the slot's send buffer for the service pass to frame and sign
/// (`Parked::raw`: a park never signs), remember what the reply
/// must be checked against and who is waiting for it, and hand the connection
/// to the event loop (`pump_dials` opens it and sends; `dial_on_segment`
/// collects the reply; `service_remotes` answers). `Err` is the status to fail
/// the caller with now: our own slot budget (`FS_ERR_BUSY`, the answer every
/// other budget here gives), or a request this machine cannot sign
/// (`FS_ERR_AUTH`, refused before the send for the reason `frame_signed`
/// gives). The slot budget is a stated limit, not an oversight: two parked
/// requests is what the plan starts with, and a third caller retries.
///
/// Not inlined, and neither is `park_session`: with one caller each the
/// compiler folds a branch into `handle_rmount`, whose frame then carries that
/// branch's locals on EVERY remote mount. That is what overflowed the guard
/// page on the async rig's first parked request (measured 2026-09-21: the
/// then-synchronous session path, ~5 KB of buffers, inlined into
/// `handle_rmount`'s prologue once its second caller was deleted). The
/// attribute names the property the old "each branch holds its own buffers"
/// comment relied on without saying: two callers. The branches are small now
/// (their buffers live in the slots), and the attribute keeps them so.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn park_rmount(dst_mac: &[u8; 6], ip: [u8; 4], port: u16, verb: u64, caller: u64, call: u64, who: &[u8; ninep_abi::NP_NAME_LEN], uid: u32, expect_key: Option<[u8; clusterkeys::KEY_LEN]>, auth: &Auth, msg: &[u8], remotes: &mut [Option<RemoteConn>; MAX_REMOTE]) -> Result<(), u64> {
    // Refused before the send, as the one-shot path did: the reply's signer
    // must be known in advance (Decision 3's client-side asymmetry).
    let Some(expect_key) = expect_key else {
        return Err(syscall_abi::FS_ERR_AUTH);
    };
    let Some(slot) = remotes.iter().position(|r| r.is_none()) else {
        return Err(syscall_abi::FS_ERR_BUSY);
    };
    // Built IN the slot, not on this frame and moved: a `RemoteConn` is
    // ~2 KB, this path is reached from the re-entrant drain, and the first
    // version (a local then a move) overflowed the guard page at the top
    // level, measured by the rig's first check on 2026-09-21.
    // A per-slot source port, NOT bare next_src_port(): two mounts can park
    // back-to-back (the identity test parks two to the same peer), and
    // next_src_port() is only unique across calls a round trip apart - a
    // property the async park breaks (review of #149). See `remote_src_port`.
    // Refused now, before anything is sent, if this machine cannot sign at all
    // (`frame_signed`'s gate, asked early): the signing itself is the service
    // pass's (`Parked::raw`).
    if !auth.can_send() {
        return Err(syscall_abi::FS_ERR_AUTH);
    }
    remotes[slot] = Some(new_wire(remote_src_port(slot)));
    let wire = remotes[slot].as_mut().unwrap();
    let np = &msg[..msg.len().min(REMOTE_NP_MAX)];
    let Some(raw) = park_raw(&mut wire.sbuf, np) else {
        remotes[slot] = None;
        return Err(syscall_abi::FS_ERR_AUTH);
    };
    wire.peer_ip = ip;
    wire.peer_mac = *dst_mac;
    wire.peer_port = port;
    wire.state = DialState::Connecting; // the pump sends the SYN
    // since = 0: the deadline clock starts when the SYN is first SENT (in
    // pump_dials), not when the request is parked. A park starved by a
    // re-entrant cpu run - whose tcp_run neither pumps nor services remotes -
    // has not sent its SYN, so it must not age toward NO_FS while it waits for
    // the run to return (review of #149). Once the SYN goes out, it ages
    // normally. (A park whose SYN is sent and is THEN starved by a long run can
    // still age; that residual closes at step 3, which removes the run drain.)
    wire.parked = Some(Parked { caller, call, nonce: [0; ninep_abi::NP_NONCE_LEN], expect_key, since: 0, who: *who, standing: heldkeys::Standing::parked(uid, anchored(&expect_key)), verb, opening: false, raw });
    Ok(())
}

/// Answer the parked requests of one table: a slot whose framed reply is
/// complete has it verified (`verify_sealed`, the one place a client trusts a
/// byte off the wire) and delivered to its caller's IDENTITY; a slot whose peer
/// is gone (reset, retransmits exhausted) or whose deadline has passed answers
/// `dead` - `NO_FS` for the path table (the one-shot path's word for an
/// unreachable peer), `FS_ERROR` for the session table (fail-dead: the session
/// closes, its fids go with it, and the client re-opens on its next call,
/// exactly what `client_exchange` did after one second of silence before step
/// 2; a session still OPENING answers `NO_FS`, as its connect failure did).
/// Either way the parked record is cleared, so a caller is answered exactly
/// once. A caller that died while parked is refused by the kernel (its slot's
/// occupant changed) and the reply is dropped, which is the right thing to do
/// with it.
///
/// What happens to the connection afterwards is the fid refcount's call, and
/// it is the same rule for both tables: `NP_OPEN` success adds a fid,
/// `NP_CLUNK` success removes one, and a slot holding none closes (left for
/// `pump_dials` to FIN and reap). A path slot never carries a fid verb, so it
/// closes after its one reply; a session stays `Established` for the next verb
/// of its fid's life. A session closing at zero is also the freshly-opened-
/// but-the-open-failed close: a session opened for an `NP_OPEN` that returned
/// an error never reached one fid and would otherwise hold a slot and a
/// far-side connection for `CLIENT_SESSION_IDLE_TICKS` (review of the
/// client-session PR).
///
/// A session slot's reply may be the far side's answer to the `NP_SESSION`
/// that opens it (`Parked::opening`). Status 0 there starts PHASE TWO: the
/// verb held raw in `Wire::held` is signed now, on the session the far side
/// just accepted, and parked in its turn with a fresh nonce and a fresh
/// deadline; any other answer (an old export's `FS_ERR_NO_SUCH_VERB`, a full
/// one's `FS_ERR_BUSY`) is the caller's reply, and no session is kept. Signing
/// here is affordable because this runs at the top level of `serve`, never
/// from the re-entrant drain (the depth that made parking there over-reach,
/// see the plan's ledger).
fn service_remotes<const S: usize, const H: usize, const K: usize, const F: bool>(remotes: &mut [Option<Wire<S, REMOTE_RBUF, H, K, F>>], auth: &Auth, held: &held::Held, dead: u64, mut pending: Option<&mut PendingRun>) {
    let t = now();
    // ONE reply buffer for the whole pass, shared by the run arm and the
    // framed-reply arm below. Two arrays here cost ~768 bytes on `serve`'s own
    // frame, because this is inlined into it and so sits beneath every chain
    // netd has; measured when step 3's run arm first declared its own.
    let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    for slot in remotes.iter_mut() {
        let Some(c) = slot else { continue };
        if c.parked.is_none() {
            continue;
        }
        // Sign what the park left raw (`Parked::raw`), before anything else:
        // the pump sends nothing while `slen` is 0, so an unsigned request
        // never reaches the wire. A slot already Closed is left to the arms
        // below, which answer its caller as a dead peer.
        if c.parked.as_ref().unwrap().raw != 0 && c.state != DialState::Closed {
            if !sign_parked(c, auth, held) {
                // A request too large to frame, or on a keyed session one
                // `frame_keyed_in_place` refused (too large, or `seq` would
                // overflow); `can_send` was asked at the park. Answered as the
                // park would have answered it: FS_ERR_AUTH.
                let parked = c.parked.take().unwrap();
                let n = if parked.verb == ninep_abi::NP_RUN && parked.standing.attested() {
                    let msg = RUN_UNHELD_NOTE;
                    r[..msg.len()].copy_from_slice(msg);
                    msg.len()
                } else if parked.verb == ninep_abi::NP_RUN {
                    let msg = b"cpu: cannot authenticate (no /etc/cluster/id to sign with, or the request does not fit)\r\n";
                    r[..msg.len()].copy_from_slice(msg);
                    msg.len()
                } else {
                    status_only(&mut r, syscall_abi::FS_ERR_AUTH)
                };
                reply(parked.call, &r[..n]);
                c.held_len = 0;
                close_politely(c);
            }
            continue;
        }
        // A cpu RUN (step 3). Its reply is a stream ended by the peer's FIN,
        // not a framed NP reply, and it is reply-unauthenticated, so none of
        // the framing, length or signature logic below applies to it. Its
        // output is drained into `pending` as it arrives, which is what keeps
        // the slot's receive buffer small: `RUN_OUT_MAX` of output does not
        // have to fit `REMOTE_RBUF`.
        if c.parked.as_ref().unwrap().verb == ninep_abi::NP_RUN {
            let Some(p) = pending.as_deref_mut() else { continue };
            if c.rlen > 0 {
                let room = RUN_OUT_MAX.saturating_sub(p.len);
                let take = c.rlen.min(room);
                p.buf[p.len..p.len + take].copy_from_slice(&c.rbuf[..take]);
                p.len += take;
                // Consumed: the buffer is free for the next segment, and the
                // peer's window re-opens. Output past RUN_OUT_MAX is dropped,
                // the same bound `tcp_run` applied with `got.min(RUN_OUT_MAX)`.
                c.rlen = 0;
                // Progress: a run is bounded by SILENCE, not by total time.
                c.parked.as_mut().unwrap().since = t.max(1);
            }
            let finished = c.peer_fin || c.state == DialState::Closed;
            let since = c.parked.as_ref().unwrap().since;
            let silent = since != 0 && t.wrapping_sub(since) > RUN_DEADLINE_TICKS;
            // A run sent with its user's credential ends when that user is no
            // longer held here, as their sessions do: Decision 7's `/host`
            // window was opened by the user typing `cpu`, and closes with the
            // user. The caller gets the output so far and a line saying why.
            // The far machine ends the child when it sees this connection
            // close (`TcpConn`'s `Drop` there, since 2026-11-10).
            // A run that finished in this same pass is complete, and says
            // nothing more. The note always fits: where the output has filled
            // `RUN_OUT_MAX` it replaces the output's tail, since a run cut off
            // with no reason given reads as one that ended on its own.
            let unheld = heldkeys::cut_short(finished, || run_counts(c.parked.as_ref().unwrap(), held));
            if unheld {
                p.len = heldkeys::end_with_note(&mut p.buf, p.len, RUN_UNHELD_NOTE);
            }
            if !(finished || silent || unheld) {
                continue;
            }
            let parked = c.parked.take().unwrap();
            // `tcp_run`'s rule exactly: output if anything arrived OR the peer
            // closed CLEANLY, an error otherwise. The test is `peer_fin`, not
            // `finished`: `finished` also covers a slot the pump set Closed
            // after its SYN or data retransmits ran out, and treating that as a
            // clean end answered a caller whose peer was never reached with an
            // EMPTY reply - the shell then printed nothing and stopped, where
            // the blocking path had said "remote run failed" (review of #154).
            // A clean FIN with no output stays an empty reply, which is correct:
            // that is a command that printed nothing.
            let n = if p.len > 0 || c.peer_fin {
                p.cursor = 0;
                p.active = true;
                p.next_chunk(parked.caller, &mut r)
            } else {
                // Never reached, or reached and silent past the deadline: the
                // answer `tcp_run` gave for NET_FETCH_TIMEOUT.
                let msg = b"cpu: remote run failed\r\n";
                r[..msg.len()].copy_from_slice(msg);
                msg.len()
            };
            reply(parked.call, &r[..n]);
            close_politely(c);
            continue;
        }
        // Complete: the frame's own length says so. A frame the buffer cannot
        // hold never will be, so it counts as the peer being wrong.
        let flen = if c.rlen >= ninep_abi::NP_NET_LEN_PREFIX {
            Some(u32::from_le_bytes([c.rbuf[0], c.rbuf[1], c.rbuf[2], c.rbuf[3]]) as usize)
        } else {
            None
        };
        let too_big = matches!(flen, Some(f) if ninep_abi::NP_NET_LEN_PREFIX + f > REMOTE_RBUF);
        let complete = matches!(flen, Some(f) if c.rlen >= ninep_abi::NP_NET_LEN_PREFIX + f);
        let gone = c.state == DialState::Closed;
        let since = c.parked.as_ref().unwrap().since;
        let late = since != 0 && t.wrapping_sub(since) > REMOTE_DEADLINE_TICKS;
        if !(complete || too_big || gone || late) {
            continue;
        }
        let parked = c.parked.take().unwrap();
        // `verified` is the one outcome that leaves a session open: a reply
        // that failed its signature is fail-dead like a dead connection.
        let mut verified = false;
        // A keyed session's reply carries a tag under k_s2c over the seq in
        // flight; everything else, the keyed session's own opening reply
        // included, is signed. The session is keyed only once phase two has
        // derived its keys, which is after that reply was verified.
        let n = if complete && !too_big {
            let checked = match c.keys.first().map(|a| &a.state) {
                Some(KeyState::Keyed { k_s2c, seq, .. }) => verify_keyed_reply(&c.rbuf, c.rlen, k_s2c, *seq),
                _ => verify_sealed(&c.rbuf, c.rlen, &parked.nonce, &parked.expect_key),
            };
            match checked {
                Some((start, len)) => {
                    verified = true;
                    let n = len.min(r.len());
                    r[..n].copy_from_slice(&c.rbuf[start..start + n]);
                    n
                }
                None => status_only(&mut r, syscall_abi::FS_ERR_AUTH),
            }
        } else if too_big {
            status_only(&mut r, syscall_abi::FS_ERROR)
        } else if parked.opening {
            status_only(&mut r, syscall_abi::NO_FS)
        } else {
            status_only(&mut r, dead)
        };
        // The reply is consumed either way: the buffer is free for the next
        // frame, and a Closed slot with an empty buffer reaps.
        c.rlen = 0;
        let np_status = if n >= 8 { read_u64(&r, 0) } else { u64::MAX };
        if parked.opening && verified && np_status == 0 && c.slen == 0 {
            // Phase two. The `slen == 0` guard: the reply's ACK has cleared
            // our NP_SESSION from the send buffer (TCP acks what it answers),
            // so framing over it cannot corrupt a request still in flight; a
            // peer that answered without acking is refused below, not trusted.
            // The keys, if the export keyed the session, come from this
            // reply's result (`r[8..n]`, after the status).
            match phase_two(c, auth, user_cred(held, &parked.standing, &parked.expect_key), &parked.who, &parked.nonce, &r[8..n]) {
                Ok((total, nonce)) => {
                    c.slen = total;
                    c.last_activity = t;
                    c.parked = Some(Parked { nonce, since: 0, opening: false, ..parked });
                    continue;
                }
                Err(st) => {
                    // The caller hears so, and the session closes below.
                    let n = status_only(&mut r, st);
                    reply(parked.call, &r[..n]);
                }
            }
        } else if parked.opening {
            // The far side refused the session, or could not be reached, or
            // accepted it on a segment that did not ack our request (the
            // `slen == 0` guard above). In the last case `r` still holds the
            // NP_SESSION's OWN reply, a status of 0, and sending it on would
            // report the caller's verb as having succeeded with an empty body,
            // leaving a C program to use a fid that was never issued. The
            // guard's comment said such a peer is refused; this is where it is
            // refused (review of #152). No slot is kept either way, and a
            // still-open connection is closed politely. The ephemeral secret
            // goes NOW, not at the reap: this is a refusal path, exactly where
            // a resident secret would go unwatched (review of step 7).
            c.held_len = 0;
            if let Some(ka) = c.keys.first_mut() {
                ka.forget();
            }
            let n = if verified && np_status == 0 { status_only(&mut r, syscall_abi::FS_ERROR) } else { n };
            reply(parked.call, &r[..n]);
        } else {
            let heard = reply(parked.call, &r[..n]) != syscall_abi::REPLY_STALE;
            // Refcount the fid this verb made or freed. The NP status is the
            // reply body's first word. An open whose caller left the call
            // (REPLY_STALE) is not counted: nobody will clunk it, and the far
            // side drops it with the session once nothing else holds that.
            if verified && np_status < syscall_abi::FS_ERR_MIN {
                if parked.verb == ninep_abi::NP_OPEN && heard {
                    c.fids = c.fids.saturating_add(1);
                } else if parked.verb == ninep_abi::NP_CLUNK {
                    c.fids = c.fids.saturating_sub(1);
                }
            }
            if verified && c.fids > 0 {
                // A live session with fids: kept for the next verb.
                c.last_activity = t;
                continue;
            }
        }
        // Done with the connection: a live one is closed politely. A slot
        // still connecting has nothing to FIN; it is Closed outright.
        close_politely(c);
    }
}

/// Close every client session opened under a user's credential whose uid has
/// no key held any more (user-keys step 8; Decision 4's "a uid's attested
/// sessions close when its last key goes"). A keyed session's frames carry no
/// name and no credential, so without this a session opened while `user` was
/// logged in would go on serving anything running as `user`'s uid here after
/// the logout, as `user`: a `su user` by root, or a program the user left
/// running. Closed politely (a FIN once anything already sent is acked), and
/// its fids are gone with it; the next verb from that uid opens a fresh
/// session, uncredentialed, which the far side judges afresh.
///
/// A verb parked on it is refused now, `FS_ERR_AUTH`, sent or not. One not
/// yet sent would otherwise be signed, or sent keyed, on a session whose user
/// has gone. One already on the wire cannot be left to finish: the FIN goes
/// once the request is acked, and the far export drops a connection on its
/// peer's FIN with the reply unsent, so its caller would wait out the
/// deadline for an `FS_ERROR` (medium review of step 8); and an open among
/// them would hand back a fid that died with the session.
///
/// Called wherever the table can lose a key: after each key op
/// (`handle_client`) and after the idle pass's `reap_dead` (`serve`). It is
/// the prompt close, not the guard: `park_session` closes such a session for
/// the uid it parks (`Held::holds_live`), and `sign_parked` refuses to send
/// a keyed verb on one, so a path that drops a key without calling this
/// leaves a session open a little longer, never usable.
fn close_unheld(sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], held: &held::Held) {
    for c in sessions.iter_mut().flatten() {
        let attested = c.keys.first().is_some_and(|a| a.attested);
        if attested && !held.holds_live(c.uid) {
            close_one_unheld(c);
        }
    }
}

/// Close one attested session whose user is no longer held: the body of
/// `close_unheld`, and of `park_session`'s close of a session it will not
/// use. A session already Closed is left as it is.
fn close_one_unheld(c: &mut SessionConn) {
    if c.state == DialState::Closed {
        return;
    }
    if let Some(pk) = c.parked.take() {
        let mut r = [0u8; 8];
        let n = status_only(&mut r, syscall_abi::FS_ERR_AUTH);
        reply(pk.call, &r[..n]);
        c.held_len = 0;
    }
    if let Some(ka) = c.keys.first_mut() {
        ka.forget();
    }
    c.fids = 0;
    close_politely(c);
}

/// Done with a client connection: a live one is closed politely (a FIN once
/// what is queued is sent and acked), and one still connecting, which has
/// nothing to FIN, is Closed outright. The one copy of that rule for the
/// parked tables (`service_remotes`, `close_unheld`).
fn close_politely<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(c: &mut Wire<S, R, H, K, F>) {
    match c.state {
        DialState::Established => c.state = DialState::Closing,
        DialState::Closing | DialState::Closed => {}
        _ => {
            // Not the peer's FIN, so a cut, as on every such way into
            // `Closed` (`Wire::cut`; the third review of #528).
            c.cut_short();
            c.state = DialState::Closed;
        }
    }
}

/// A status-only reply body: the eight bytes every failure is.
fn status_only(out: &mut [u8], st: u64) -> usize {
    out[0..8].copy_from_slice(&st.to_le_bytes());
    8
}

/// The state of the one in-flight server connection.
/// Longest request path the server will resolve.
const PATH_MAX: usize = 128;
/// Capacity of a connection's response prefix: a whole fixed response, a
/// file's 200 header, *or* a generated directory-listing page. Sized for the
/// last of these - fsd's inline listing is capped at ~512 bytes of names,
/// which expands into HTML with links; 2 KB holds a typical listing (a larger
/// one is truncated).
const PREFIX_MAX: usize = 2048;

enum ConnState {
    /// Sent SYN-ACK, waiting for the peer's ACK (or its request data).
    SynRcvd,
    /// Handshake complete; the response is being streamed (paced by the
    /// peer's window - see `pump_send`).
    Established,
    /// Our FIN sent, waiting for the peer to finish closing.
    Closing,
}

/// One server-side TCP connection: one of `MAX_CONNS` the event loop
/// multiplexes, keyed by the peer's ip:port (`find_conn`), which is NOT keyed
/// on the local port, so one peer's connections to 80 and 564 are one slot. A
/// SYN matching a slot rebuilds it whatever its state. This doc said "netd
/// serves one at a time - a second peer's SYN just replaces it" until the
/// review of #124: the first half was false from `MAX_CONNS` onward, the
/// second is still true and is on the ledger as a gap.
struct TcpConn {
    peer_ip: [u8; 4],
    peer_mac: [u8; 6],
    peer_port: u16,
    /// The local port this connection is served on - 80 (HTTP) or `NP_NET_PORT`
    /// 564 (9P export). Replies go out from this source port, and it selects
    /// which handler an incoming request goes to (`start_response` vs `handle_9p`).
    local_port: u16,
    /// Our next send sequence number (the seq of the next byte we'll send).
    snd_nxt: u32,
    /// The oldest unacknowledged sequence number - advanced by the peer's
    /// ACKs. `snd_nxt - snd_una` is what's currently in flight.
    snd_una: u32,
    /// The next sequence number we expect from the peer.
    rcv_nxt: u32,
    /// The peer's advertised receive window (bytes it will accept beyond
    /// `snd_una`) - the flow-control limit on how much we may have in flight.
    window: u32,
    state: ConnState,
    /// Whether we've begun responding (guards a retransmitted request from
    /// restarting the response).
    responded: bool,
    // --- the response being streamed ---
    /// A prefix sent first: the whole response for `/`/404/503, or the 200
    /// header (with Content-Type/Content-Length) ahead of a file's body. An
    /// owned buffer, not a `'static` slice, so the 200 header can be built
    /// per-request.
    prefix: [u8; PREFIX_MAX],
    /// How many bytes of `prefix` are valid.
    prefix_len: usize,
    /// How much of `prefix` has been sent.
    prefix_off: usize,
    /// Whether a file body follows the prefix (streamed from `fsd`).
    file: bool,
    path: [u8; PATH_MAX],
    path_len: usize,
    /// Next file byte offset to read/send.
    read_off: u64,
    /// Whether the body is fully sent (EOF or a read error).
    eof: bool,
    /// Whether our FIN has been sent.
    fin_sent: bool,
    /// Consecutive duplicate ACKs seen at `snd_una` (with data outstanding).
    /// Three triggers a fast retransmit: the peer is telling us a segment was
    /// lost by re-acking the last in-order byte for each out-of-order segment
    /// it receives past the gap.
    dup_acks: u8,
    /// The `snd_una` we last fast-retransmitted at - guards against a second
    /// (wasteful) retransmit for the *same* gap when the leftover dup-ACKs from
    /// the original out-of-order burst keep arriving. Reset on real progress.
    last_rexmit_una: u32,
    /// Retransmit-timeout (RTO) timer: the tick (from `now()`) at which
    /// unacked data is presumed lost and resent; 0 = timer off (nothing
    /// outstanding). The fallback to fast retransmit for when the peer goes
    /// silent and no dup-ACKs arrive.
    rto_deadline: u64,
    /// The `snd_una` the RTO timer was last (re)armed at, to detect forward
    /// progress (an advancing ACK) between checks.
    rto_snd_una: u32,
    /// Consecutive RTO firings without progress - drives exponential backoff
    /// and the eventual give-up (a dead peer).
    rto_retries: u8,
    /// Smoothed round-trip time and its variation, in microseconds (RFC 6298;
    /// see `update_rtt`). `srtt_us == 0` means no sample taken yet.
    srtt_us: u64,
    rttvar_us: u64,
    /// The current estimated RTO, in `now()` ticks - `RTO_INIT_TICKS` until the
    /// first RTT sample, then derived from `srtt_us`/`rttvar_us`. `service_rto`
    /// arms the timer with this instead of a fixed base.
    rto_ticks: u64,
    /// Highest sequence number ever *newly* sent (the send high-water mark) -
    /// used to distinguish new data from a retransmit when starting an RTT
    /// sample (Karn's algorithm: only new data is timed).
    snd_max: u32,
    /// Whether an RTT sample is currently outstanding. Started when new data is
    /// sent (see `rtt_on_send`); completed when `rtt_seq` is acked; invalidated
    /// by any retransmit (`rewind_to`), per Karn.
    rtt_active: bool,
    /// The sequence number that, once acked, completes the outstanding RTT
    /// sample (the end seq of the timed segment).
    rtt_seq: u32,
    /// `MONOTONIC_US` reading when the timed segment was sent.
    rtt_start_us: u64,
    /// Congestion window and slow-start threshold, in bytes (TCP Reno; see the
    /// `INIT_CWND` etc. constants). The send window is `min(cwnd, peer
    /// window)`.
    cwnd: u32,
    ssthresh: u32,
    /// The PACKED TASK IDENTITY (slot and generation, `TASK_IDENTITY` at spawn)
    /// of the spawned cpu child whose output this connection is capturing, or
    /// [`CPU_NONE`] when this isn't a run connection. While set, `pump_send`
    /// holds off (the response isn't ready); the child's output messages
    /// accumulate into `prefix`, and its end-of-stream reaps it, clears this,
    /// and lets the accumulated output stream out then FIN. Matched against
    /// `SENDER_TASK` on every message, never the bare slot, which is recycled
    /// the moment the child is reaped.
    cpu_child: u64,
    /// This connection is a SESSION: `NP_SESSION` was accepted on it. After each
    /// reply is fully acked the request state resets (see
    /// `session_reset_if_done`) instead of a FIN going out, so the next request
    /// is served on the same connection - the lifetime a fid needs. Never
    /// cleared: a session ends when the peer closes it, or the idle reap takes
    /// it, and either frees the slot, and with it every fid in `fids`.
    session: bool,
    /// The fids this connection holds (step 5): client-facing fid
    /// `FID_BASE + i` is `fids[i]`. Keyed on the connection, which is what a
    /// session is FOR: a number from one session means nothing on another, and
    /// the whole table is clunked when the connection goes (`Drop`). Only a
    /// session ever fills it; `build_9p_reply` refuses a one-shot.
    fids: [SessionFid; SESSION_FIDS],
    /// The session's keys, once its `NP_SESSION` was keyed (step 6 of
    /// docs/roadmap/roadmap-session-auth.md). While `Some`, every frame on this
    /// connection must be `AUTHNP04`, verified by [`verify_keyed`]; `None`
    /// is today's session or a one-shot, signed per request. Set once, never
    /// cleared while the connection lives, and wiped by `Drop`.
    keyed: Option<KeyedSession>,
    /// Whether a frame has already been dispatched on this connection. A key is
    /// accepted only on the FIRST (ninep-abi, "Keyed sessions"): an offer on a
    /// connection that has carried anything, signed or keyed, is refused and
    /// the connection closed, since keying mid-stream would leave the two ends
    /// disagreeing about the format of the next frame. A field rather than
    /// `!session`, which happens to coincide today only because a one-shot
    /// connection never dispatches a second frame.
    carried: bool,
    /// The tick (`now()`) of the last segment from the peer; `reap_idle` reads
    /// it.
    last_rx: u64,
    /// The tick of the last keepalive probe sent on a run's connection
    /// ([`probe_run`]).
    probed: u64,
    /// The sequence number of `prefix[0]` for the reply being streamed: what
    /// `rewind_to` and `retransmit_one` map a sequence number back to a buffer
    /// offset against. Recorded at the staging site (the `responded = true`
    /// line in `handle_conn_segment`) for every reply, because on a session
    /// the second reply is staged at `prefix[0]` again while the sequence
    /// space keeps counting. Both mappers used the constant until the review of #123: a
    /// retransmit on a session resent bytes from the wrong offset, or gave the
    /// reply up as already sent - invisible on QEMU, where SLIRP loses nothing.
    data_base: u32,
}

/// `TcpConn::cpu_child` sentinel: this connection is not a remote-run capture.
/// ZERO, because no task identity is ever zero (generations start at 1, so
/// every packed identity is at least `1 << TASK_ID_SLOT_BITS`), and because
/// all-ones is exactly what BOTH lookups answer when there is no identity to
/// give: `TASK_IDENTITY` of an unused slot, and `SENDER_TASK` of a message the
/// kernel sent on nobody's behalf. The first version used all-ones here, and
/// the supervisor's health ping matched every idle connection.
const CPU_NONE: u64 = 0;

/// How many fids one SESSION may hold at once (docs/roadmap/roadmap-fid-verbs.md,
/// step 5). Small and fixed: the table rides in `TcpConn`, which lives on
/// `serve`'s guard-paged stack `MAX_CONNS` times over. Four covers a C
/// program's working set of open files; the fifth open on a session is refused
/// `FS_ERR_BUSY`, the answer the session budget gives, never by evicting one.
/// fsd's own table (`ninep_abi::MAX_FIDS`) is shared by every local C program and every
/// session, so three full sessions can starve a local open: that arrives as
/// fsd's `FS_ERROR`, relayed as-is, and it is on the ledger.
const SESSION_FIDS: usize = 4;
/// The smallest fid a session hands out. ninep-abi's `NP_OPEN` promises "a
/// small integer >= 3" (0-2 are a C program's stdio), and fsd numbers its own
/// from 3 for the same reason. Two private constants rather than one shared,
/// on purpose: a client-facing fid is netd's number and never fsd's (Decision
/// 2), and the two spaces starting at the same value is a coincidence a shared
/// name would read as an identity.
const FID_BASE: u64 = 3;

/// One fid a session holds: the fsd fid behind it, and WHO opened it.
#[derive(Clone, Copy)]
struct SessionFid {
    /// fsd's fid, or 0 for a free slot (fsd's are >= 3, so 0 is never one).
    fsd_fid: u64,
    /// The remote user the fid was opened as: the identity every op on it is
    /// forwarded under, and the one another user on the same session is
    /// refused against. Checked HERE as well as by fsd. fsd's own check is the
    /// wall (`Fid::owner_uid` there: every remote fid has the one `NET_TASK`
    /// owner, so the uid is all that separates two remote users), and until
    /// 2026-09-12 it also DROPPED the fid on a mismatch, so a co-tenant could
    /// destroy a handle by naming it; this check is what kept that probe from
    /// reaching fsd, and it stays because the layer that knows which client is
    /// asking should refuse before forwarding anything.
    opener: Proxy,
    /// fsd's packed task identity (`TASK_IDENTITY(FSD_TASK)`) when this fid was
    /// opened. fsd's fids are just `[Fid; MAX_FIDS]` on its stack, wiped to
    /// empty when the supervisor restarts it, and it re-issues numbers from 3 -
    /// so a fid this session cached before that restart now names a DIFFERENT
    /// file, one a later session opened. Forwarding the stale number would stat
    /// or clunk that other session's live fid (fsd's owner is always
    /// `NET_TASK`, so its own ownership check cannot tell them apart). Every op
    /// and `Drop`'s clunk compare this against fsd's current generation first
    /// and treat a mismatch as a dead handle: fsd forgot it either way.
    fsd_gen: u64,
}

impl SessionFid {
    const NONE: SessionFid = SessionFid { fsd_fid: 0, opener: Proxy { uid: 0, gid: 0 }, fsd_gen: 0 };
}

/// fsd's current packed task identity (slot + generation). A restart by the
/// supervisor is a new occupant of the protected slot and so a new generation,
/// which is what a cached [`SessionFid::fsd_gen`] is compared against. A fid
/// opened against one generation is dead the moment this differs.
fn fsd_generation() -> u64 {
    syscall(syscall_abi::TASK_IDENTITY, syscall_abi::FSD_TASK)
}

/// End the child of a `cpu` run whose connection is going away
/// (`TcpConn`'s `Drop`). `child` is the packed identity captured at the spawn.
///
/// `KILL_ID` names the task, not its slot: a slot outlives its occupant, and
/// a child that exited and was reaped by someone's `wait N` may have been
/// replaced by another task, which a kill of the slot would take. Until
/// 2026-11-12 this read the slot's identity and then killed the slot, two
/// calls a reap and a spawn could land between; it is one now, tested and
/// done under the kernel lock.
///
/// A child that has exited and not been reaped still holds its identity (a
/// zombie), and the call reaps it. The kernel's answer is not read: every
/// refusal means there is nothing of ours left to end.
fn kill_run_child(child: u64) {
    if child != CPU_NONE {
        let _ = syscall(syscall_abi::KILL_ID, child);
    }
}

/// A connection's fids die with it. `Drop`, and not a clunk at each site that
/// frees a slot: there are six of those (the peer's FIN, its RST, the idle
/// reap, the RTO give-up, a SYN rebuilding the slot, and the serve loop's own
/// copies of two of them), and the next one added would be the one that
/// forgot. This way the wrong thing is unspellable, not merely un-grepped
/// (docs/postmortems/unspellable-postmortem.md). Each clunk is one `MSG_CALL`
/// to fsd as the user who opened the fid, from the same event loop that made
/// the open; a connection that never opened anything costs nothing here. A fid
/// fsd no longer knows (fsd restarted) answers an error that is ignored: the
/// handle is gone either way.
///
/// A run's child dies with its connection too (2026-11-10). Until then a
/// peer that closed mid-run, by a RST or a FIN, left the command running into
/// a connection that no longer existed, and nothing reaped it: it held a task
/// slot until someone typed `wait N`. Since per-user keys a logout on the
/// dispatching machine closes its user's runs, so that was a routine event.
/// It is a `KILL` and not a `WAIT`: a `WAIT` on a live child would block the
/// event loop, and a kill reaps at once. A run that ended in the ordinary way
/// has `cpu_child` back at `CPU_NONE` (`drain_client_messages`, which
/// collects it), so nothing is killed for it.
///
/// What this does not reach: a task the child itself spawned (the kernel has
/// no kill of a tree), and whatever of the child's is still queued in the
/// mailbox, which finds no connection and is answered as an unknown request.
/// A connection that was never freed used to be out of its reach, in two
/// ways, both closed on 2026-11-12. A caller that vanished with no FIN and no
/// RST was not noticed while its child ran; the run's connection is probed
/// now and reaped when nothing answers (`probe_run`, `reap_idle`), which
/// comes through here. And a `netd` the supervisor restarts loses its table
/// without a `Drop`; the kernel ends its children with it
/// (`tasks::end_children_of_last_occupant`).
///
/// What it costs: every way this table frees a connection now ends a
/// command, the receive path's unauthenticated ones included. A RST is
/// honoured on the 4-tuple alone and a SYN rebuilds a live slot
/// (`handle_tcp`), so a stale or forged segment that used to lose a run's
/// output now stops the run midway. A FIN frees the connection too, so a
/// caller that half-closes and reads on has its command ended; neither
/// `cpu` client does that. `docs/ROADMAP.md`'s receive-path ledger carries
/// both.
impl Drop for TcpConn {
    fn drop(&mut self) {
        kill_run_child(self.cpu_child);
        self.cpu_child = CPU_NONE;
        let gen = fsd_generation();
        for f in self.fids.iter_mut() {
            // Only a fid still on the generation it was opened against is
            // clunked; one fsd has forgotten (it restarted) is not, because the
            // number now belongs to another session's file, and clunking it
            // would close that (review of #128).
            if f.fsd_fid != 0 && f.fsd_gen == gen {
                let _ = fsd_call(As::Remote(f.opener), ninep_abi::NP_CLUNK, 0, f.fsd_fid, 0, &[], &mut []);
            }
            *f = SessionFid::NONE;
        }
        // The session keys die with the connection too, and are OVERWRITTEN,
        // not merely dropped: the slot's bytes stay in `Tables` until a
        // SYN rebuilds it, and a key left there authenticates the session's
        // traffic to anyone who later reads that memory.
        if let Some(k) = self.keyed.as_mut() {
            wipe(&mut k.k_c2s);
            wipe(&mut k.k_s2c);
        }
    }
}

/// A keyed session's state on the export: the two directions' keys, the last
/// request `seq` accepted, and WHO every verb on it runs as. The user is the
/// one who signed the `NP_SESSION`, resolved there once; a keyed frame carries
/// no name (Decision 4 of docs/roadmap/roadmap-session-auth.md). That is a
/// change and not a preservation: on an unkeyed session a path verb runs as
/// whatever name its own request signs.
struct KeyedSession {
    /// Verifies requests: `HMAC-SHA-512(k_c2s, seq ‖ NP message)`.
    k_c2s: [u8; ninep_abi::NP_SESSION_KEY_LEN],
    /// Tags replies: `HMAC-SHA-512(k_s2c, seq ‖ status ‖ result)`.
    k_s2c: [u8; ninep_abi::NP_SESSION_KEY_LEN],
    /// The last `seq` accepted; the next must be exactly one more. Starts at
    /// 0, so the first keyed request is 1.
    seq: u64,
    /// The session's user, mapped onto this machine's accounts.
    user: Proxy,
    /// The run its opener was served under by rule 2 (Decision 7), if it was:
    /// the session closes when that run ends.
    run: Option<RunTag>,
}

/// Overwrite a secret with zeros in a way the optimiser may not elide: the
/// buffer is about to be dropped or reused, which is exactly when a plain
/// store is dead and removed.
fn wipe(b: &mut [u8]) {
    for x in b.iter_mut() {
        // SAFETY: `x` is a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(x, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// Dial-out: /net/tcp connection files (the Plan 9 `/net/tcp` model, scoped).
// A client (local, or a remote machine through the export) opens a TCP
// connection *out of this machine's NIC* by reading /net/tcp/clone (-> a
// connection number N), writing "connect ip!port" to /net/tcp/N/ctl, then
// writing/reading /net/tcp/N/data. The connection handle lives in the PATH
// (N), so no protocol fids are needed - each op is an ordinary path-based NP
// verb addressing slot N (the Phase-0 path-based-verbs design, extended).
//
// Architecture: net_op NEVER blocks or drives recv - it only mutates DialConn
// state and moves bytes to/from the per-conn buffers. ALL the TCP work (send
// the SYN when Connecting, complete the handshake, ACK + buffer inbound data,
// retransmit, send the FIN) happens in the event loop: `pump_dials` each pass
// and `dial_on_segment` for inbound frames - exactly the model the server-side
// `conns` already use. Reliability is honestly scoped to **stop-and-wait**
// (one segment outstanding at a time, no cwnd/SACK) - adequate for the small
// request/response transactions this primitive targets, documented as such.
// ---------------------------------------------------------------------------

/// Concurrent dial-out connections. Bounded (no heap), like `MAX_CONNS`. Kept
/// small because each `DialConn` carries its own send+recv buffers and the whole
/// `[Option<DialConn>; MAX_DIAL]` array lives in `Tables`, in the heap region
/// since 2026-11-11. Until then it rode `serve`'s stack and these three sizes
/// traded directly against netd's stack headroom; they now cost heap, of
/// which there is far more, and were not raised when that changed.
// Eight since SSH step 6 (D7, docs/roadmap/roadmap-ssh.md): sshd holds its
// listener for the boot and one slot for each of its two sessions, and a
// third connection it turns away holds one while it lingers, which left
// nothing of three for a `dial`, a `serve` or a mount. Each DialConn carries
// its send+recv buffers, about 1.3 KB of the heap region (`Tables`); the cap
// was 3 from when the array lived on serve()'s guard-paged stack, where 4
// overflowed.
const MAX_DIAL: usize = 8;
// A clone read past offset 0 is at end of file, so the number is read in
// one: a one-byte window gets it whole only while it is one digit.
const _: () = assert!(MAX_DIAL <= 10);
// One task's clones leave a slot for everyone else.
const _: () = assert!(dialslots::CLONES_PER_TASK < MAX_DIAL);
/// Per-connection send buffer: bytes the client has queued (via a /data write)
/// that are not yet sent-and-acked. One small request's worth (stop-and-wait).
const DIAL_SBUF: usize = 512;
/// The window every segment advertised until Pi net step 10b, and still does
/// but on a `/net/tcp` connection: the server's connections, `fetch`'s, and
/// the remote and session slots. Their buffers are not drained by a client
/// that may stop reading, so they keep what they had; the honest window, and
/// the resend that makes it safe against a peer with no persist timer
/// (`Wire::owes_window`), were built and checked for `/net/tcp` alone.
const FIXED_WINDOW: u16 = 64240;
/// Per-connection receive buffer: bytes received from the peer awaiting a
/// /data read. The peer is flow-controlled to it: a `/net/tcp` connection
/// advertises the room left in it, and a read that frees room says so
/// (`Wire::window`, Pi net step 10b). Modest to bound stack use.
const DIAL_RBUF: usize = 768;
/// Ticks (`now()`) before an idle dial connection is reaped (bounded table, so
/// an abandoned connection can't leak a slot forever).
const DIAL_IDLE_TICKS: u64 = 600;
// The held slot's backstop is the longer period.
const _: () = assert!(DIAL_IDLE_TICKS < dialslots::HELD_IDLE_TICKS);
// HELD_IDLE_TICKS's doc says five minutes, at the kernel's tick.
const _: () = assert!(dialslots::HELD_IDLE_TICKS * syscall_abi::TICK_MS == 5 * 60 * 1000);

/// The remote-mount client's own table of the same engine (Decision 2 of
/// docs/roadmap/roadmap-async-rmount.md): one slot per parked `NETOP_RMOUNT`,
/// separate from `dials` so a remote mount never competes with a `/net/tcp`
/// dial-out for a slot. Two was the smallest number that let a bystander's read
/// proceed while a cpu child's was parked. THREE since step 3 (2026-09-22),
/// because a parked `cpu` run now HOLDS one of these for the whole run, up to
/// `RUN_DEADLINE_TICKS`, where the run used to block the loop and take no slot
/// at all. At two, a run plus one in-flight path verb filled the table, and the
/// next verb - a `cat` over a remote mount issues them back to back, and a slot
/// is not reaped until its FIN exchange finishes - would be refused
/// `FS_ERR_BUSY`. That refusal is indistinguishable, in the client's output,
/// from the by-sender refusal step 3 deleted, so the re-entrant rig could not
/// tell a genuine regression from ordinary contention (review of #154). Three
/// keeps two slots free during a run and costs one `RemoteConn` (~2.1 KB), of
/// the stack headroom measured for `STACK_PAGES` when it was set, of the heap
/// region since 2026-11-11.
const MAX_REMOTE: usize = 3;
/// The NP part of a remote request: a client message is at most `MSG_MAX_LEN`
/// (768) of which `NETOP_RMOUNT_MSG` (16) is the envelope. It sizes the signed
/// frame a remote slot sends AND the raw verb a session slot holds while its
/// `NP_SESSION` is in flight (`Wire::held`).
const REMOTE_NP_MAX: usize = syscall_abi::MSG_MAX_LEN as usize - syscall_abi::NETOP_RMOUNT_MSG;
/// A remote slot's buffers. Out: a credentialed frame over `REMOTE_NP_MAX`
/// (752) bytes of NP is `NP_FRAME_MAX`-shaped: 976, of which the credential
/// block is 68 (user-keys step 8; 908 before it). In: a sealed reply to a
/// `NP_REMOTE_CHUNK` (512) read is under 600, and to a readdir filling the
/// client's whole 768-byte reply under 840. A framed reply that cannot fit is
/// a protocol error, failed at once rather than waited for. Sized to the byte
/// because every slot sat on `serve`'s fixed stack when it was sized (in the
/// heap region since 2026-11-11, the size unchanged).
const REMOTE_SBUF: usize = ninep_abi::NP_NET_LEN_PREFIX + ninep_abi::NP_AUTH_HDR_SIGNED + CRED_BLOCK_LEN + REMOTE_NP_MAX;
/// A session slot's send buffer: step 7's size, WITHOUT room for the
/// credential block beside a full `REMOTE_NP_MAX` message. A session slot
/// carries fid verbs only, and the largest any client sends is a remote
/// `NP_PWRITE`, 48 bytes of header and `NP_REMOTE_CHUNK` (512) of data, well
/// inside the 684 that fit with the block (the assert below). Giving it the
/// block's 68 bytes as well cost 912 bytes of headroom on the async rig's
/// deepest checks, not 68 a slot: `park_session` assembles a new
/// `SessionConn` on its own frame and copies it into the slot, and past step
/// 7's size the send buffer was assembled there too, its frame 1,824 bytes
/// then 2,800 (measured, user-keys step 8; building it in place by
/// `ptr::write`, or through a constructor never inlined, did not stop the
/// copy). A fid verb too large to frame with its credential is refused
/// `FS_ERR_AUTH`, the answer every request too large to frame gets.
const SESSION_SBUF: usize = ninep_abi::NP_NET_LEN_PREFIX + ninep_abi::NP_AUTH_HDR_SIGNED + REMOTE_NP_MAX;
const _: () = assert!(SESSION_SBUF >= NP_SIGNED_NP_OFF + CRED_BLOCK_LEN + ninep_abi::NP_REQ_PAYLOAD as usize + ninep_abi::NP_REMOTE_CHUNK);
const REMOTE_RBUF: usize = 1024;
/// Every parking slot across BOTH tables (`remotes`, then `sessions`), indexed
/// as `remote_src_port` numbers them. Each draws its source port from its own
/// disjoint `REMOTE_PORT_SPAN`-wide slice of the ephemeral window, so two live
/// parking slots never share a 4-tuple and their replies never cross: the
/// property `next_src_port` (unique only across calls a round trip apart) lost
/// when the park stopped waiting (review of #149). The window used to be split
/// in two by a `MAX_REMOTE == 2` assert; it is derived now, and the assert
/// below is what a table too large to split would trip.
const REMOTE_SLOTS: usize = MAX_REMOTE + MAX_CLIENT_SESSIONS;
/// The ephemeral source-port window (0xc000..0xf000). The ONE definition:
/// `next_src_port` draws from it whole, `remote_src_port` slices it per
/// parking slot.
const REMOTE_PORT_WINDOW: u16 = 0x3000;
const REMOTE_PORT_SPAN: u16 = REMOTE_PORT_WINDOW / REMOTE_SLOTS as u16;
// A slice narrower than this reuses a port within a few hundred connections,
// which is the peer's TIME_WAIT collision `next_src_port` exists to avoid.
const _: () = assert!(REMOTE_PORT_SPAN >= 0x400, "too many parking slots for the ephemeral window: each slot's slice is under 1024 ports");
/// Ticks a parked request may take end to end before it fails `NO_FS`: above
/// the engine's own SYN and data retransmit budgets (`DIAL_SYN_TRIES` and
/// `DIAL_DATA_TRIES` at `DIAL_RETX_WAIT` each), and BELOW `DIAL_IDLE_TICKS`,
/// because the idle reap frees a slot without answering anyone and a parked
/// caller is blocked in a `MSG_CALL` until it is answered. Five seconds: a
/// peer that is slow rather than dead is still answered, which the identity
/// check of the async rig relies on (its peer holds a reply for 3.5 s so it
/// lands while a second caller is parked), and a dead one costs a `cat` five
/// seconds, not a minute.
const REMOTE_DEADLINE_TICKS: u64 = 250;

/// Ticks of SILENCE a parked `cpu` run may take before it is given up on.
/// A run is bounded by silence rather than by total time: a remote command may
/// legitimately take a while, and every byte it sends resets this. Far above
/// `REMOTE_DEADLINE_TICKS`, which bounds a single request/reply round trip.
///
/// `tcp_run` used 300 ticks (6 s) of silence, but reset it on ANY frame it
/// served while waiting, including a Phase 4b child's `/host` callbacks to our
/// own export. A parked run never sees those (the serve loop serves them, on
/// other connections), so reproducing that coupling would mean threading
/// export activity into this slot. Thirty seconds instead: strictly MORE
/// permissive than the old rule for the case that changed (a child working
/// silently on `/host` reads), and a dead peer still costs one of `MAX_REMOTE`
/// slots for a bounded time rather than forever.
const RUN_DEADLINE_TICKS: u64 = 1500;

/// What a remote slot remembers about the request it carries, so the reply can
/// be verified and delivered from the event loop long after the handler that
/// parked it returned.
struct Parked {
    /// The caller's full task identity (`SENDER_TASK`), never its slot: what
    /// a run's later `NETOP_RUN_MORE` is matched against (`next_chunk`).
    caller: u64,
    /// The call the request opened (`SENDER_CALL`): the reply is sent to
    /// THIS, and the kernel delivers it only while the caller is still in
    /// that call, so an answer for a caller that left (Ctrl+C) or died, its
    /// slot perhaps refilled, goes nowhere.
    call: u64,
    /// The nonce our request carried; the sealed reply is verified over it.
    nonce: [u8; ninep_abi::NP_NONCE_LEN],
    /// The key whose signature the reply must carry: the one for the address
    /// dialled, resolved before the send (see `handle_rmount`).
    expect_key: [u8; clusterkeys::KEY_LEN],
    /// The tick the request's deadline clock started, for
    /// `REMOTE_DEADLINE_TICKS`: the first SYN send on a fresh connection, or
    /// the park itself on a session already open. 0 = not started.
    since: u64,
    /// The caller's name, kept for a session slot's second phase: the held verb
    /// is signed only once the far side has accepted the `NP_SESSION`.
    who: [u8; ninep_abi::NP_NAME_LEN],
    /// Whose request this is and whether their key vouches for it
    /// (`heldkeys::Standing`): the caller's uid (`SENDER_ID`), captured at
    /// the park beside `who`, the name it resolved to, and the flag below.
    /// The credential is signed with the key held for THIS uid (user-keys
    /// step 8), and the send is given nothing else to ask with: every way
    /// to a seed takes this, made here at the park, and none takes a uid.
    ///
    /// Attested: the request went out with the user's credential
    /// (`sign_parked`). Read for a `cpu` run alone: an attested run is in
    /// flight, for Decision 7's `/host` callback, only while its user is
    /// still held here, and ends when their last key goes, as an attested
    /// session does (Hans, 2026-11-09, the question step 8's high review
    /// left open). A run is attested at the park already (`park_run`), so a
    /// key lost before the send stops the run there rather than sending it
    /// unattested.
    standing: heldkeys::Standing,
    /// The NP verb in flight, for a session slot's fid refcount (`NP_OPEN`
    /// adds one, `NP_CLUNK` removes one). Read on a path slot too, where it is
    /// never a fid verb, so the count there stays 0 and the slot closes.
    verb: u64,
    /// Phase one of a session slot's two-phase park: the frame in flight is
    /// the `NP_SESSION`, and the verb the caller sent waits in `Wire::held`.
    /// Never set on a path slot.
    opening: bool,
    /// Bytes of a raw NP request waiting in `Wire::sbuf` at `NP_SIGNED_NP_OFF`,
    /// the place its framed form will put it, to be framed and signed by
    /// `service_remotes` (`sign_parked`); 0 once it has been. A park never signs:
    /// every park is reached from `drain_client_messages`, which the export's
    /// connection pump calls from inside its own loop, and a sign there ran
    /// within 80 bytes of the guard page (measured on the two-node rig,
    /// 2026-09-23). The service pass runs at the top of `serve`, ~10 KB higher.
    raw: u16,
}

/// Where the NP message sits in a signed frame, `[len][auth header][np]`: a
/// parked raw request is written here so it is signed in place.
const NP_SIGNED_NP_OFF: usize = ninep_abi::NP_NET_LEN_PREFIX + ninep_abi::NP_AUTH_HDR_SIGNED;

/// Write a raw NP request where its signed frame will carry it, for
/// `sign_parked`. `None` if it does not fit `sbuf` once framed.
fn park_raw(sbuf: &mut [u8], np: &[u8]) -> Option<u16> {
    if NP_SIGNED_NP_OFF + np.len() > sbuf.len() || np.len() > u16::MAX as usize {
        return None;
    }
    sbuf[NP_SIGNED_NP_OFF..NP_SIGNED_NP_OFF + np.len()].copy_from_slice(np);
    Some(np.len() as u16)
}

/// Frame and sign a parked slot's raw request in place, the job every park
/// leaves to the service pass (see `Parked::raw`). Its own frame, never
/// `serve`'s: `service_remotes` is inlined into `serve`, beneath every chain.
/// `false` if the request could not be signed.
///
/// On a KEYED session the request is framed `AUTHNP04` instead, MACed rather
/// than signed. On a session slot's opening `NP_SESSION`, a key is OFFERED
/// first (step 7 of docs/roadmap/roadmap-session-auth.md): the client's
/// ephemeral public key is written as the payload before the frame is signed,
/// so the signature covers it, and the secret is kept in the slot for phase
/// two. No offer where this boot's counter is unusable: that node keys
/// nothing, and its sessions stay signed (Decision 6).
///
/// A signed frame carries a user credential (`AUTHNP05`, user-keys step 8)
/// when a key is held for the uid captured at the park (`Parked::standing`):
/// every one-shot, a run, a session's opening `NP_SESSION`, and each verb of
/// an unkeyed session. A keyed session's frames carry none; the session's
/// user was attested once, at its opening, which marks the session
/// `attested` so that it closes when that user's last key goes
/// (`close_unheld`).
#[inline(never)]
fn sign_parked<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(c: &mut Wire<S, R, H, K, F>, auth: &Auth, held: &held::Held) -> bool {
    let pk = c.parked.as_mut().unwrap();
    if let Some(ka) = c.keys.first_mut() {
        if let KeyState::Keyed { k_c2s, seq, .. } = &mut ka.state {
            // A session opened under a user's credential sends nothing keyed
            // once that user is not held: the frame carries no credential,
            // so it would be served as them. Asked here, at the send, and not
            // only at the park, so that no path which loses a key between the
            // two has to have closed the session first (medium review of
            // step 8). Refused as a frame that does not fit is.
            if ka.attested && !held.holds_live(pk.standing.uid()) {
                pk.raw = 0;
                return false;
            }
            let total = frame_keyed_in_place(k_c2s, seq, NP_SIGNED_NP_OFF, pk.raw as usize, &mut c.sbuf);
            pk.raw = 0;
            if total == 0 {
                return false;
            }
            c.slen = total;
            return true;
        }
        if pk.opening {
            if let (Some(id), Some(boot)) = (auth.signing.as_ref(), boot_counter()) {
                let at = NP_SIGNED_NP_OFF + pk.raw as usize;
                if at + ninep_abi::NP_EPHEMERAL_LEN <= c.sbuf.len() {
                    offer_key(ka, id, boot, &mut c.sbuf[at..at + ninep_abi::NP_EPHEMERAL_LEN]);
                    pk.raw += ninep_abi::NP_EPHEMERAL_LEN as u16;
                }
            }
        }
    }
    // The credential is for the uid the park recorded, and a run attested at
    // the park whose user's key went before the send is not sent: unattested,
    // it would outlive them (`run_counts`). Both rules are `heldkeys`'.
    let cred = match held.at_send(&mut pk.standing) {
        heldkeys::AtSend::Credential(seed) => Some(UserCred { seed, export: &pk.expect_key }),
        heldkeys::AtSend::Bare => None,
        heldkeys::AtSend::Refused => {
            pk.raw = 0;
            return false;
        }
    };
    if pk.opening && cred.is_some() {
        if let Some(ka) = c.keys.first_mut() {
            ka.attested = true;
        }
    }
    let (total, nonce) = frame_signed_in_place(auth, &pk.who, cred, pk.raw as usize, &mut c.sbuf);
    pk.raw = 0;
    if total == 0 {
        return false;
    }
    pk.nonce = nonce;
    c.slen = total;
    true
}

/// Derive this session's client ephemeral and write its public half into
/// `payload`, the raw `NP_SESSION`'s payload (step 7): `SIG_DOMAIN_EPHEMERAL_C
/// ‖ machine private key ‖ boot ID ‖ MONOTONIC_US ‖ boot entropy ‖ RANDOM
/// bytes`. The secret stays in `ks` until phase two, and `Drop` wipes it
/// wherever the slot goes first. Its own frame, so the ladder is not stacked
/// on the signature `sign_parked` runs next.
#[inline(never)]
fn offer_key(ka: &mut SessionAuth, id: &Identity, boot: u64, payload: &mut [u8]) {
    ka.forget();
    let eph = ephemeral_secret(ninep_abi::SIG_DOMAIN_EPHEMERAL_C, &id.seed, boot, &[]);
    let eph_pub = ed25519::x25519_public(&eph);
    payload.copy_from_slice(&eph_pub);
    ka.state = KeyState::Offered { eph, eph_pub };
}

/// Where the NP message sits in a keyed frame, `[len][magic][seq][tag][np]`.
const NP_KEYED_NP_OFF: usize = ninep_abi::NP_NET_LEN_PREFIX + ninep_abi::NP_AUTH_HDR_KEYED;

/// Frame a raw NP request `AUTHNP04` in place: the request sits at `src` (a
/// parked one at `NP_SIGNED_NP_OFF`, the layout `park_raw` writes; phase two's
/// held verb already at `NP_KEYED_NP_OFF`), and moves to `NP_KEYED_NP_OFF` if
/// it is not there, with the header written in front of it. Spends the next `seq`, which is
/// exactly one more than the last (ninep-abi's sequence rule), and returns the
/// framed length, or 0 when it does not fit. Its own frame, for the MAC.
#[inline(never)]
fn frame_keyed_in_place(k_c2s: &[u8; ninep_abi::NP_SESSION_KEY_LEN], last_seq: &mut u64, src: usize, np_len: usize, out: &mut [u8]) -> usize {
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    if src.max(NP_KEYED_NP_OFF) + np_len > out.len() || np_len > ninep_abi::NP_NET_MAX {
        return 0;
    }
    let Some(seq) = last_seq.checked_add(1) else {
        return 0;
    };
    if src != NP_KEYED_NP_OFF {
        out.copy_within(src..src + np_len, NP_KEYED_NP_OFF);
    }
    let tag = keyed_tag(k_c2s, seq, &out[NP_KEYED_NP_OFF..NP_KEYED_NP_OFF + np_len]);
    let body = ninep_abi::NP_AUTH_HDR_KEYED + np_len;
    out[0..4].copy_from_slice(&(body as u32).to_le_bytes());
    out[p..p + 8].copy_from_slice(&ninep_abi::NP_AUTH_MAGIC_KEYED.to_le_bytes());
    let so = p + ninep_abi::NP_KEYED_SEQ_OFF;
    out[so..so + ninep_abi::NP_SEQ_LEN].copy_from_slice(&seq.to_le_bytes());
    let to = p + ninep_abi::NP_KEYED_TAG_OFF;
    out[to..to + ninep_abi::NP_KEYED_TAG_LEN].copy_from_slice(&tag);
    *last_seq = seq;
    p + body
}

/// Verify a keyed reply, `[u32 len][tag:32][status][result]`, against the
/// session's `k_s2c` and the `seq` of the request it answers (the one in
/// flight), and return the `(start, len)` of `[status][result]` within
/// `resp`, or `None`. A reply tagged for any other `seq` (a replay, or one
/// from the future) or with the other direction's key fails here, which is
/// the whole of what the sequence rule asks of a client: the seq is implicit
/// in the tag. Constant-time compare, as on the export. Its own frame, for the
/// MAC: `service_remotes` is inlined into `serve`.
#[inline(never)]
fn verify_keyed_reply(resp: &[u8], got: usize, k_s2c: &[u8; ninep_abi::NP_SESSION_KEY_LEN], seq: u64) -> Option<(usize, usize)> {
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    if got < p {
        return None;
    }
    let body_len = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]) as usize;
    let tl = ninep_abi::NP_KEYED_TAG_LEN;
    if body_len < tl + 8 || p + body_len > got {
        return None;
    }
    let body = &resp[p..p + body_len];
    let expect = keyed_tag(k_s2c, seq, &body[tl..]);
    if !ed25519::ct_eq(&body[..tl], &expect) {
        return None;
    }
    Some((p + tl, body_len - tl))
}

/// Phase two of a keyed client session (step 7): the export has accepted the
/// `NP_SESSION` in a reply whose signature `verify_sealed` checked, and
/// `result` is that reply's result. Derive the session keys from it, or learn
/// that the session is unkeyed, then frame the verb held in `c.held` in the
/// session's format. Returns `(framed length, nonce)` (the nonce is zero on a
/// keyed frame, whose reply is checked by `seq`), or the status to fail the
/// caller with:
///
/// - `eph_export` (`NP_EPHEMERAL_LEN` bytes) after our offer: keyed. An
///   all-zero shared secret (a small-order key) is `FS_ERR_AUTH`, and the
///   session closes: never a fallback to unkeyed (ninep-abi, "Keyed sessions").
/// - An empty result: an export that does not key (v0.20.0, a spent budget
///   there, or a node with no boot counter). Today's signed session, and the
///   ephemeral secret is dropped now rather than kept for nothing.
/// - Anything else, including a key we never offered: `FS_ERR_AUTH`.
///
/// The ephemeral secret is gone on every path out of here. Never inlined: the
/// ladder, the key schedule and a signature or a MAC run in this frame, not in
/// `serve`'s (the plan's step 7 note (c): phase two's sign was the one signing
/// site left in `serve`'s own frame, until this).
#[inline(never)]
fn phase_two<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(
    c: &mut Wire<S, R, H, K, F>,
    auth: &Auth,
    cred: Option<UserCred>,
    who: &[u8; ninep_abi::NP_NAME_LEN],
    nonce: &[u8; ninep_abi::NP_NONCE_LEN],
    result: &[u8],
) -> Result<(usize, [u8; ninep_abi::NP_NONCE_LEN]), u64> {
    let held_len = c.held_len;
    c.held_len = 0;
    // The four outcomes in ONE match, on what we offered and what came back
    // (review of step 7: spread over three conditions, relaxing one silently
    // changed which answers key; the export was reshaped the same way).
    let offered = c.keys.first().is_some_and(|a| matches!(a.state, KeyState::Offered { .. }));
    match (offered, result.len()) {
        // Nothing offered, nothing answered: a signed session, as before.
        (false, 0) => {}
        // A key we never offered, or an answer the wrong size for one.
        (false, _) => return Err(syscall_abi::FS_ERR_AUTH),
        (true, n) if n != 0 && n != ninep_abi::NP_EPHEMERAL_LEN => {
            if let Some(ka) = c.keys.first_mut() {
                ka.forget();
            }
            return Err(syscall_abi::FS_ERR_AUTH);
        }
        // Offered, and the export does not key: signed, and the secret goes now.
        (true, 0) => {
            if let Some(ka) = c.keys.first_mut() {
                ka.forget();
            }
        }
        // Offered, and answered with `eph_export`: keyed.
        (true, _) => {
            let Some(ka) = c.keys.first_mut() else {
                return Err(syscall_abi::FS_ERR_AUTH);
            };
            let KeyState::Offered { eph, eph_pub } = &ka.state else {
                return Err(syscall_abi::FS_ERR_AUTH);
            };
            let eph_pub = *eph_pub;
            let mut eph_export = [0u8; ninep_abi::NP_EPHEMERAL_LEN];
            eph_export.copy_from_slice(result);
            let shared = ed25519::x25519_shared(eph, &eph_export);
            ka.forget();
            let Some(mut shared) = shared else {
                return Err(syscall_abi::FS_ERR_AUTH);
            };
            // K = SHA-512(SIG_DOMAIN_SESSION ‖ shared ‖ request_nonce ‖
            // eph_client ‖ eph_export), the export's schedule exactly;
            // `request_nonce` is our NP_SESSION's.
            let mut h = ed25519::Sha512::new();
            h.update(ninep_abi::SIG_DOMAIN_SESSION);
            h.update(&shared);
            h.update(nonce);
            h.update(&eph_pub);
            h.update(&eph_export);
            let mut k = h.finalize();
            wipe(&mut shared);
            let kl = ninep_abi::NP_SESSION_KEY_LEN;
            ka.state = KeyState::Keyed { k_c2s: [0; ninep_abi::NP_SESSION_KEY_LEN], k_s2c: [0; ninep_abi::NP_SESSION_KEY_LEN], seq: 0 };
            let KeyState::Keyed { k_c2s, k_s2c, seq } = &mut ka.state else {
                unreachable!()
            };
            k_c2s.copy_from_slice(&k[..kl]);
            k_s2c.copy_from_slice(&k[kl..2 * kl]);
            wipe(&mut k);
            // The held verb, keyed: copied once, straight to where the keyed
            // frame carries it, and framed in place.
            if NP_KEYED_NP_OFF + held_len > c.sbuf.len() {
                return Err(syscall_abi::FS_ERR_AUTH);
            }
            c.sbuf[NP_KEYED_NP_OFF..NP_KEYED_NP_OFF + held_len].copy_from_slice(&c.held[..held_len]);
            let total = frame_keyed_in_place(k_c2s, seq, NP_KEYED_NP_OFF, held_len, &mut c.sbuf);
            return if total == 0 { Err(syscall_abi::FS_ERR_AUTH) } else { Ok((total, [0; ninep_abi::NP_NONCE_LEN])) };
        }
    }
    let (total, nonce) = frame_signed(auth, who, cred, &c.held[..held_len], &mut c.sbuf);
    if total == 0 {
        return Err(syscall_abi::FS_ERR_AUTH);
    }
    Ok((total, nonce))
}

/// A `/net/tcp` dial connection: the engine at its original sizes, advertising
/// its buffer's room (`F`, Pi net step 10b). Its peer may be any TCP, `netd`'s
/// own server included, which honours the window and has no persist timer:
/// so the connection does not count on a probe, and resends a window update
/// until its peer sends again (`Wire::owes_window`).
type DialConn = Wire<DIAL_SBUF, DIAL_RBUF, 0, 0, true>;
/// A remote-mount client connection: the same engine, sized for NP frames.
type RemoteConn = Wire<REMOTE_SBUF, REMOTE_RBUF, 0, 0, false>;
/// A held client session (Decision 4 of docs/roadmap/roadmap-fid-verbs.md):
/// the same engine again, kept `Established` between the fid verbs of one
/// remote fid's life, plus the room to hold a verb while its `NP_SESSION`
/// opens (step 2 of docs/roadmap/roadmap-async-rmount.md), and the one slot of
/// session keys (step 7 of docs/roadmap/roadmap-session-auth.md) that no other
/// table carries.
type SessionConn = Wire<SESSION_SBUF, REMOTE_RBUF, REMOTE_NP_MAX, 1, false>;

/// One client TCP connection: a dial-out addressed by its slot index N in the
/// path `/net/tcp/N/...` (a [`DialConn`]), a remote-mount request parked on
/// its own connection (a [`RemoteConn`]), or a held session a remote fid's
/// verbs ride one after another (a [`SessionConn`]). Leaner than [`TcpConn`]
/// (no file serving, no congestion control) - stop-and-wait reliability with a
/// send and a receive buffer, whose sizes `S` and `R`, and the size `H` of the
/// buffer a session holds its first verb in, are the only thing the three uses
/// differ in; `K` is 1 on a session, 0 elsewhere (see `Wire::keys`).
struct Wire<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool> {
    state: DialState,
    peer_ip: [u8; 4],
    peer_mac: [u8; 6],
    peer_port: u16,
    /// Our ephemeral source port (the local half of the 4-tuple; inbound
    /// segments addressed here belong to this connection).
    src_port: u16,
    /// Our initial sequence number (for validating the SYN-ACK's ack).
    isn: u32,
    /// Next sequence number we'll send.
    snd_nxt: u32,
    /// Oldest unacked sequence number (peer ACKs advance it).
    snd_una: u32,
    /// Next sequence number expected from the peer.
    rcv_nxt: u32,
    /// Whether our FIN has been sent (in Closing).
    fin_sent: bool,
    /// Send buffer: `sbuf[..slen]` is queued client data; `[..inflight]` has
    /// been sent (awaiting ACK), `[inflight..slen]` is unsent. An ACK removes
    /// acked bytes from the front (compacting); an RTO resends `[..inflight]`.
    sbuf: [u8; S],
    slen: usize,
    inflight: usize,
    /// Receive buffer: `rbuf[..rlen]` is data received, awaiting a /data read
    /// (a dial), or accumulating a framed reply (a remote slot).
    rbuf: [u8; R],
    rlen: usize,
    /// Retransmit timer (a `now()` tick; 0 = off) and try counter, for the SYN
    /// and for outstanding data (stop-and-wait, so one thing at a time).
    retx_deadline: u64,
    retries: u8,
    /// Last activity tick, for idle GC.
    last_activity: u64,
    /// The peer was told this connection's window is 0 and has not shown
    /// since that it saw the window open (new data taken from it). Set by
    /// [`Wire::segment`], the one send path, so no send of a 0 can miss it;
    /// a `Cell` because that method only reads the connection. Only an `F`
    /// connection ever advertises 0.
    shut: Cell<bool>,
    /// How many more times a `shut` connection's update may be resent; set
    /// to [`WINDOW_RESENDS`] by each 0 advertised.
    resends_left: Cell<u8>,
    /// When [`pump_dials`] next resends the window update of a `shut`
    /// connection whose window has opened (a `now()` tick).
    wupd_deadline: u64,
    /// Set once the peer's FIN has been received (so a drained read reports EOF
    /// / the connection can finish closing).
    peer_fin: bool,
    /// Set on every way into `Closed` but the peer's FIN ([`Wire::cut_short`]):
    /// what the client reads did not end with the peer's FIN, so a `Closed`
    /// slot with it set reads `Reset` on `status` (`dialslots::State::status`)
    /// and `dial` tells a cut-off transfer from a whole one. Read on the
    /// `/net/tcp` table alone. A new way into `Closed` calls `cut_short` first
    /// unless it is the peer's FIN.
    cut: bool,
    /// The peer's window, from its last segment whose ACK was neither older
    /// than `snd_una` nor past `snd_nxt` (the persist timer's step 2,
    /// `docs/roadmap/roadmap-persist-timer.md`). On the `/net/tcp` table (`F`)
    /// the sender sends no more than it, and nothing while it is 0; the other
    /// tables do not read it (D1).
    snd_wnd: u16,
    /// The sequence and acknowledgment numbers of the segment that last set
    /// `snd_wnd` (RFC 793's SND.WL1 and SND.WL2): an older segment, reordered
    /// or sent again, does not set it back, so a stale window of 0 cannot
    /// shut an open window (the second review of #530).
    snd_wl: (u32, u32),
    /// Cut by a give-up (`Wire::give_up`) or the peer's RST: a cut its task
    /// has yet to learn, so the idle reap keeps the slot for it
    /// (`dialslots::Life::cut`). Not the idle reap's own close, nor a
    /// connect that failed, which its caller was told: those slots come
    /// back in the table's idle period, or every sleeping program's slot
    /// would be held five minutes (the third and fourth reviews of #530,
    /// the second of #509).
    owes_reset: bool,
    /// Our FIN acknowledged, the wait for the peer's has begun: until
    /// `retx_deadline`, DIAL_FIN_WAIT after the ACK, a peer slow to close
    /// its half still has its FIN ACKed (the fourth review of #530).
    fin_wait: bool,
    /// The persist timer while [`Wire::persisting`] (step 3 of the same
    /// plan): made when the window shuts with bytes to send, dropped when it
    /// opens. Its schedule and bounds are `dialslots::Persist`'s.
    persist: Option<dialslots::Persist>,
    /// For a `Listening` slot (dial-in): the port it accepts inbound connections
    /// on (0 otherwise). `src_port` doubles as this too for an accepted conn -
    /// see `dial_accept`.
    announce_port: u16,
    /// For a passively-accepted connection: the slot index of the `Listening`
    /// conn that accepted it (`DIAL_NO_PARENT` for a dial-out / listener slot).
    /// `listen` on the parent hands out accepted conns whose `pending` is set.
    parent: u8,
    /// A freshly-accepted connection not yet handed to the client via a `listen`
    /// read. Cleared once `listen` returns its number.
    pending: bool,
    /// The client wrote `close` to this slot's `ctl`, or netd closed it for
    /// an owner that is gone (`close_orphans`). Under [`Reap::WhenReleased`]
    /// (the `/net/tcp` table) a `Closed` slot is freed only once this is set,
    /// so a client's late `close` does not reach the slot's next owner. The
    /// idle reap sets it too, on any slot `Life::held` is false for: one
    /// cloned through the export, whose callers are told apart by nothing
    /// (docs/ROADMAP.md), an accept `listen` has not handed out, and one
    /// whose owner died before `close_orphans` came to it. On the remote and session tables it is set only by
    /// that idle reap, and read by nothing: they reap under
    /// [`Reap::WhenClosed`], which ignores it.
    released: bool,
    /// Who holds the slot (`dialslots::Owner`): on a `/net/tcp` slot the
    /// local task that cloned it (`SENDER_TASK`), the one task `dial_file_op`
    /// lets use it, and the one whose death closes it (`close_orphans`); an
    /// accepted connection is its listener's owner's. `Export` on a slot
    /// cloned through the export, and on every remote and session slot.
    owner: Owner,
    /// A remote slot's parked request (`None` on every dial, and on a remote
    /// slot once its reply has gone out or its caller has been given up on).
    parked: Option<Parked>,
    /// A session slot's key, with `peer_ip`/`peer_port`: the LOCAL sender's uid
    /// (`SENDER_ID`), which selects the signing name and so the far-side
    /// identity every fid on this session is bound to. One user's fids to one
    /// endpoint share a session and its `SESSION_FIDS` budget; two users get
    /// two sessions. 0 on a dial and on a path slot.
    uid: u32,
    /// Open fids `netd` has relayed on this session. `NP_OPEN` success adds one,
    /// a successful `NP_CLUNK` removes one, and the session is closed when it
    /// reaches zero - the far export's own close-clunks-everything, seen from
    /// this side. A refcount, not a timer, so a live handle never vanishes
    /// under its holder (the reason Decision 3 rejected a policy lifetime).
    /// Always 0 on a dial and on a path slot, which is why those close after
    /// one reply.
    fids: u32,
    /// A session slot's first verb, held raw while the `NP_SESSION` that must
    /// precede it is in flight (`Parked::opening`), and signed from
    /// `service_remotes` once the far side has said yes: the far export serves
    /// one framed request per session reset, so the two cannot be pipelined.
    /// `held[..held_len]`; `H` is 0 on every slot that is not a session.
    held: [u8; H],
    held_len: usize,
    /// A session slot's keyed-session state (step 7 of
    /// docs/roadmap/roadmap-session-auth.md): `keys[0]` on a session, and no
    /// bytes at all on a dial or a path slot. An array of `K` rather than a
    /// field because this engine is shared by all three tables, and a plain
    /// field would sit in every `MAX_DIAL` and `MAX_REMOTE` slot as well, on
    /// `serve`'s frame as it was, where resident bytes were what the stack was
    /// short of (the plan's Risk 2; the slots are in the heap region since
    /// 2026-11-11). Read through `keys.first_mut()`, which is `None`
    /// wherever the table carries none.
    keys: [SessionAuth; K],
}

/// One client session's authentication: the name it was opened as, and where
/// its keying stands. Wiped by `Drop`, which runs wherever the slot is released
/// (a refused or empty answer, an unreachable peer, a low-order close, a
/// reap), because zeroing on the success path alone would leave a secret
/// resident on exactly the paths nobody watches (Decision 6).
struct SessionAuth {
    /// The name the session's `NP_SESSION` was signed as, and so the far-side
    /// identity EVERY verb on it runs as once it is keyed (a keyed frame carries
    /// no name). A verb whose caller now resolves to another name (the uid's
    /// `/etc/passwd` line changed while the session was held) is refused rather
    /// than run as the opener: sessions are looked up by uid, the far side
    /// authorizes by name, and the two must not drift apart (review of step 7).
    opener: [u8; ninep_abi::NP_NAME_LEN],
    /// The opening `NP_SESSION` carried the opener's credential (user-keys
    /// step 8). Such a session speaks for a user who was logged in here when
    /// it opened, and is closed when no key is held for its uid any more
    /// (`close_unheld`), so nothing running as that uid afterwards can ride
    /// it as the attested user.
    attested: bool,
    state: KeyState,
}

/// Where a client session's keying stands. One enum rather than a struct of
/// every field, because the handshake's state and the session's keys are
/// never live together: an enum holds the larger of the two, where fields
/// held both for the session's whole life, on `serve`'s frame as it was, at the
/// client's deepest point (review of step 7: 144 bytes a slot, now ~80).
enum KeyState {
    /// No key offered, or the session is unkeyed: signed per request.
    None,
    /// The `NP_SESSION` in flight offered `eph_pub`; `eph` is its secret, kept
    /// until phase two derives the keys or the session is refused.
    Offered {
        eph: [u8; ed25519::X25519_LEN],
        eph_pub: [u8; ninep_abi::NP_EPHEMERAL_LEN],
    },
    /// Keyed: every request is `AUTHNP04` under `k_c2s`, every reply must carry
    /// a tag under `k_s2c`. `seq` is the last request's, which is the one in
    /// flight: a session has one verb in flight at a time, so a reply is
    /// checked against exactly this.
    Keyed {
        k_c2s: [u8; ninep_abi::NP_SESSION_KEY_LEN],
        k_s2c: [u8; ninep_abi::NP_SESSION_KEY_LEN],
        seq: u64,
    },
}

impl SessionAuth {
    const NONE: SessionAuth = SessionAuth { opener: [0; ninep_abi::NP_NAME_LEN], attested: false, state: KeyState::None };

    /// Wipe whatever secret the state holds and return to `None`: at phase two
    /// once the ephemeral is spent, on every refusal of the opening, and in
    /// `Drop`.
    fn forget(&mut self) {
        match &mut self.state {
            KeyState::None => {}
            KeyState::Offered { eph, .. } => wipe(eph),
            KeyState::Keyed { k_c2s, k_s2c, .. } => {
                wipe(k_c2s);
                wipe(k_s2c);
            }
        }
        self.state = KeyState::None;
    }
}

impl Drop for SessionAuth {
    fn drop(&mut self) {
        self.forget();
    }
}

/// `DialConn::parent` sentinel: this conn is not a passively-accepted one.
const DIAL_NO_PARENT: u8 = 0xFF;

/// A fresh `Idle` connection with the given local (source) port. Shared by the
/// `clone` allocation and the passive `dial_accept` path (which then fill in
/// the peer + sequence state) and by the remote-mount and session parks.
impl<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool> Wire<S, R, H, K, F> {
    /// The receive window this connection advertises. With `F` (a `/net/tcp`
    /// connection) the room left in `rbuf`, so its peer never sends what
    /// cannot be kept: until Pi net step 10b every connection advertised
    /// [`FIXED_WINDOW`] over a 768-byte buffer, the peer sent a window's worth,
    /// and all but the first 768 bytes were dropped and waited out on the
    /// peer's retransmit timer. Without `F`, `FIXED_WINDOW`, as before.
    ///
    /// Room under half the buffer is advertised as 0 (receiver silly-window
    /// avoidance, RFC 1122 4.2.3.3): a BSD-derived sender, SLIRP's and
    /// likely the Mac's, will not send into a window under half the largest
    /// it saw, so a small one is shut to it all the same, and only a 0 is
    /// what `shut` and the resend cover (the second review of step 10b).
    fn window(&self) -> u16 {
        if F {
            let room = R - self.rlen;
            if room < R / 2 {
                0
            } else {
                room.min(u16::MAX as usize) as u16
            }
        } else {
            FIXED_WINDOW
        }
    }

    /// A segment from this connection to its peer, carrying [`Self::window`]:
    /// the one way the engine sends, so no send site can leave the window out.
    #[allow(clippy::too_many_arguments)]
    fn segment(&self, mac: &[u8; 6], seq: u32, ack: u32, flags: u8, with_mss: bool, payload: &[u8], out: &mut [u8]) -> Option<usize> {
        let window = self.window();
        if window == 0 {
            self.shut.set(true);
            self.resends_left.set(WINDOW_RESENDS);
        }
        build_tcp_win(mac, &self.peer_mac, &self.peer_ip, self.src_port, self.peer_port, seq, ack, flags, with_mss, payload, window, out)
    }

    /// Whether the connection is waiting on its peer's window with bytes to
    /// send or in flight: a `/net/tcp` connection (`F`, D1), open, the window
    /// 0. Its persist timer then probes, the idle reap leaves it to the
    /// timer's bounds (`dialslots::Life::persisting`), and netd's loop keeps
    /// its timer running for it, since a silent peer sends nothing to wake it.
    fn persisting(&self) -> bool {
        F && matches!(self.state, DialState::Established | DialState::Closing) && self.slen > 0 && self.snd_wnd == 0
    }

    /// Give the connection up: a RST to the peer on a `/net/tcp` connection
    /// (D4: before, every give-up was silent and the far reader waited out
    /// its own silence bound), then cut and `Closed`. For the give-ups of a
    /// connection both ends have opened; the others send nothing. At
    /// `snd_una`, the next byte the peer expects as far as it has said: a
    /// stack that follows RFC 5961 takes a RST at exactly that and only
    /// challenges one elsewhere, and at `snd_nxt`, past bytes in flight or a
    /// FIN, the peer would have kept the connection (the first review of
    /// #530).
    fn give_up(&mut self, mac: &[u8; 6], frame: &mut [u8]) {
        if F {
            if let Some(nn) = self.segment(mac, self.snd_una, self.rcv_nxt, TCP_RST | TCP_ACK, false, &[], frame) {
                let _ = send(&frame[..nn]);
            }
        }
        // Owed to its task only if this is the cut: a slot the idle reap
        // already closed (and cut) whose FIN then went unanswered owes
        // nothing, or the reap's own close would keep it five minutes after
        // all (the fifth review of #530).
        self.owes_reset = !self.cut;
        self.cut_short();
        self.state = DialState::Closed;
    }

    /// Mark the connection cut short: called on every way into `Closed` (or,
    /// for the idle reap, into `Closing`) but the peer's FIN, before the
    /// state is set. The peer's FIN is the one end that says its bytes are
    /// whole, and it is the only place `peer_fin` is set, so it is the one
    /// way in that does not call this.
    fn cut_short(&mut self) {
        self.cut = true;
    }

    /// Whether this connection owes its peer a window update: the peer was
    /// told 0, has not sent since, may still send, and there is room now.
    /// One update, the read's in `dial_file_op`, is not enough: a peer that
    /// is another `netd` has no persist timer and would wait on a lost one
    /// until its idle reap, and a host's probes back off past `dial`'s 10 s
    /// (the review of step 10b). So [`pump_dials`] resends it every
    /// [`WINDOW_RESEND`] until the peer sends, [`WINDOW_RESENDS`] times at
    /// most: a peer with nothing to send would otherwise be sent one for as
    /// long as its client polls, every read being activity to the idle reap.
    fn owes_window(&self) -> bool {
        self.shut.get() && self.resends_left.get() > 0 && !self.peer_fin && self.state == DialState::Established && self.window() > 0
    }
}

fn new_wire<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(src_port: u16) -> Wire<S, R, H, K, F> {
    Wire {
        state: DialState::Idle,
        peer_ip: [0; 4],
        peer_mac: [0; 6],
        peer_port: 0,
        src_port,
        isn: TCP_ISN ^ ((src_port as u32) << 8),
        snd_nxt: 0,
        snd_una: 0,
        rcv_nxt: 0,
        fin_sent: false,
        sbuf: [0; S],
        slen: 0,
        inflight: 0,
        rbuf: [0; R],
        rlen: 0,
        retx_deadline: 0,
        retries: 0,
        last_activity: now(),
        shut: Cell::new(false),
        resends_left: Cell::new(0),
        wupd_deadline: 0,
        peer_fin: false,
        cut: false,
        snd_wnd: 0,
        snd_wl: (0, 0),
        owes_reset: false,
        fin_wait: false,
        persist: None,
        announce_port: 0,
        parent: DIAL_NO_PARENT,
        pending: false,
        released: false,
        owner: Owner::Export,
        parked: None,
        uid: 0,
        fids: 0,
        held: [0; H],
        held_len: 0,
        keys: [SessionAuth::NONE; K],
    }
}

/// The source port for parking slot `index`, numbered across both tables
/// (`remotes` first, then `sessions` from `MAX_REMOTE`): its own slice of the
/// ephemeral window, varied within the slice by the clock so a slot's
/// back-to-back connections to one peer never land on the peer's lingering
/// TIME_WAIT socket. (A dial, or `tcp_get`/`tcp_run`, could still collide with
/// a parking slot - the pre-existing broad case `next_src_port` never fully
/// closed - which self-heals via the reply's nonce check and TCP retransmit.)
fn remote_src_port(index: usize) -> u16 {
    TCP_SRC_PORT + (index as u16) * REMOTE_PORT_SPAN + (now_us() % REMOTE_PORT_SPAN as u64) as u16
}

fn new_dial(src_port: u16) -> DialConn {
    new_wire(src_port)
}

/// Find a free dial slot (unused or `Free`), or `None` if the table is full.
fn alloc_dial_slot(dials: &[Option<DialConn>; MAX_DIAL]) -> Option<usize> {
    dials
        .iter()
        .position(|c| c.is_none() || matches!(c, Some(d) if d.state == DialState::Free))
}

/// A parsed inbound TCP segment addressed to our listen port.
struct TcpIn {
    src_ip: [u8; 4],
    src_mac: [u8; 6],
    src_port: u16,
    /// The local port the segment is addressed to - 80 (HTTP) or
    /// `NP_NET_PORT` 564 (9P export); the connection remembers it so replies
    /// go out from the right source port.
    dst_port: u16,
    seq: u32,
    ack: u32,
    window: u16,
    flags: u8,
    /// Byte offset of the TCP payload within the frame, and its length.
    data_off: usize,
    data_len: u32,
    /// SACK blocks `(left, right)` parsed from the segment's TCP options (RFC
    /// 2018), for sender-side selective retransmit. `sack_n` is how many are
    /// valid; empty on a segment carrying no SACK option.
    sack: [(u32, u32); MAX_SACK],
    sack_n: usize,
}

/// Dispatch one received frame: answer ARP requests and ICMP echo requests
/// for our IP ([`answer_unasked`], which [`recv`] calls too, and which may
/// build its reply over the frame), and feed TCP
/// segments to the HTTP server. Everything else (including our own client
/// ops' replies, which the synchronous handlers already consumed) is ignored.
#[allow(clippy::too_many_arguments)]
fn on_frame(mac: &[u8; 6], frame: &mut [u8], conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], remotes: &mut [Option<RemoteConn>; MAX_REMOTE], sessions: &mut [Option<SessionConn>; MAX_CLIENT_SESSIONS], auth: &Auth, held: &held::Held, backlog: &mut Backlog) {
    if frame.len() < 14 {
        return;
    }
    if answer_unasked(mac, frame) {
        return;
    }
    // A DHCP reply is the serve loop's DHCP pass's (`dhcp_pass`).
    if backlog.keep_dhcp(frame) {
        return;
    }
    // Anything not IPv4 is no one's here; every TCP path below rejects
    // what is not TCP. With no address no segment is ours either (D2): a
    // lost lease reset every connection, none can be made, and a SYN
    // taken now would hold a slot for a handshake that cannot be answered.
    if frame[12..14] != [0x08, 0x00] || our_ip().is_none() {
        return;
    }
    // A client connection's segment (a parked remote mount's, a held
    // session's, or a dial-out's) is addressed to our ephemeral source
    // port, not a listen port - try those first (and a retransmitted
    // SYN for an already-accepted dial-in conn matches here too, so it
    // never double-accepts below).
    if dial_on_segment(mac, frame, remotes) {
        return;
    }
    if dial_on_segment(mac, frame, sessions) {
        return;
    }
    if dial_on_segment(mac, frame, dials) {
        return;
    }
    // A fresh inbound SYN to an `announce`d port (dial-in) - accept it.
    if dial_accept(mac, frame, dials) {
        return;
    }
    if let Some(seg) = parse_tcp_in(frame) {
        handle_tcp(mac, frame, &seg, conns, dials, auth, remotes, held, backlog);
    }
}

/// Answer a frame that asks something of this host and keeps no state: an
/// ARP request ([`handle_arp`]) or an ICMP echo request ([`answer_echo`]).
/// `true` when the frame was one, whether or not it was ours to answer: it
/// is used up, since no loop here ever waits for a request, and an echo
/// request's bytes are its reply's after it ([`answer_echo`]).
///
/// The serve loop's [`on_frame`] calls it, and so does [`recv`], which every
/// synchronous op's polling loop takes its frames through: until 2026-11-20
/// those loops (an ARP resolve, a `ping`, a DNS lookup, a `fetch`) dropped
/// every frame they were not waiting for, so a request that came while one
/// was in flight, for up to a second or so, was never answered.
fn answer_unasked(mac: &[u8; 6], frame: &mut [u8]) -> bool {
    if frame.len() < 14 {
        return false;
    }
    match (frame[12], frame[13]) {
        (0x08, 0x06) if frame.len() >= 22 && frame[20..22] == [0x00, 0x01] => {
            handle_arp(mac, frame);
            true
        }
        // A 20-byte IPv4 header, ICMP, type 8: the one shape `answer_echo`
        // answers, read at the one offset it reads.
        (0x08, 0x00) if frame.len() > 34 && frame[14] == 0x45 && frame[23] == 1 && frame[34] == 8 => {
            answer_echo(mac, frame);
            true
        }
        _ => false,
    }
}

/// Answer an ARP request for our IP (so the gateway/host can resolve us before
/// forwarding a connection to the server). Ignores requests for anyone else.
fn handle_arp(mac: &[u8; 6], frame: &[u8]) {
    if frame.len() < 42 {
        return;
    }
    // With no address there is nothing to answer for.
    let Some(us) = our_ip() else {
        return;
    };
    if frame[20] != 0x00 || frame[21] != 0x01 || frame[38..42] != us {
        return; // not an ARP request, or not for us
    }
    let mut req_mac = [0u8; 6];
    req_mac.copy_from_slice(&frame[22..28]);
    let mut req_ip = [0u8; 4];
    req_ip.copy_from_slice(&frame[28..32]);
    let mut arp = [0u8; 42];
    arp[0..6].copy_from_slice(&req_mac); // eth dst: the requester
    arp[6..12].copy_from_slice(mac); // eth src: us
    arp[12..14].copy_from_slice(&[0x08, 0x06]); // ethertype: ARP
    arp[14..16].copy_from_slice(&[0x00, 0x01]); // htype: Ethernet
    arp[16..18].copy_from_slice(&[0x08, 0x00]); // ptype: IPv4
    arp[18] = 6; // hlen
    arp[19] = 4; // plen
    arp[20..22].copy_from_slice(&[0x00, 0x02]); // oper: reply
    arp[22..28].copy_from_slice(mac); // sha: us
    arp[28..32].copy_from_slice(&us); // spa: us
    arp[32..38].copy_from_slice(&req_mac); // tha: the requester
    arp[38..42].copy_from_slice(&req_ip); // tpa: the requester
    let _ = send(&arp);
}

/// Answer an ICMP echo request addressed to our IP with its echo reply
/// (RFC 792): the request's identifier, sequence number and data sent back
/// whole, from us to its sender, type 0. Until 2026-11-19 `netd` sent echo
/// requests (`ping`) and answered none, so nothing could ping a node.
///
/// Answered only when every part checks: an IPv4 header of 20 bytes (one
/// with options is dropped, not answered without them) whose checksum
/// holds, not a fragment, sent to our address exactly (never a broadcast)
/// and to our MAC exactly, from a unicast Ethernet address and an IP source a reply
/// can go to (not 0.x, 127.x, multicast or above, the subnet's network or
/// broadcast address, or our own), and
/// an ICMP message, type 8 code 0, whose checksum holds over the length
/// the IP header gives. That length, not the frame's, bounds the reply, so
/// Ethernet padding is never echoed. The reply goes to the request's
/// Ethernet source, as `handle_arp`'s does: no ARP lookup on the way out.
///
/// The reply is built over the request, in the caller's receive buffer: an
/// echo reply is its request with the addresses swapped, the type changed
/// and the checksums made again, the same length, so it needs no buffer of
/// its own (until 2026-11-20 it had one, 1600 bytes on the stack, and a
/// bound on the frame no caller could exceed). The request is gone after,
/// answered or refused: [`answer_unasked`] says it is used up.
///
/// Reached through [`answer_unasked`], from the serve loop and from every
/// synchronous op's polling loop alike ([`recv`]).
fn answer_echo(mac: &[u8; 6], frame: &mut [u8]) {
    const ETH: usize = 14;
    const IP: usize = ETH + 20;
    if frame.len() < IP + 8 || frame[ETH] != 0x45 {
        return; // too short, not IPv4, or a header with options
    }
    if ip_checksum(&frame[ETH..IP]) != 0 {
        return;
    }
    let total = u16::from_be_bytes([frame[ETH + 2], frame[ETH + 3]]) as usize;
    let len = ETH + total;
    if total < 20 + 8 || len > frame.len() {
        return;
    }
    if u16::from_be_bytes([frame[ETH + 6], frame[ETH + 7]]) & 0x3fff != 0 {
        return; // a fragment: more to come, or not the first
    }
    // With no address no echo request is ours.
    let Some(config) = netconf_now() else {
        return;
    };
    let mut src = [0u8; 4];
    src.copy_from_slice(&frame[ETH + 12..ETH + 16]);
    // Our address, and sent to our MAC: a unicast IP under a link-layer
    // broadcast is one a host should drop (RFC 1122 3.3.6), and one under
    // another host's MAC was never ours (a NIC that passes every frame up,
    // as QEMU's virtio-net does, would otherwise answer for it).
    if frame[ETH + 16..ETH + 20] != config.address || frame[0..6] != mac[..] {
        return; // not ours: another host's, or a broadcast
    }
    // The subnet's own network and broadcast addresses, which a /31 and a
    // /32 have none of.
    let host = !u32::from_be_bytes(config.mask);
    let net = u32::from_be_bytes(config.address) & !host;
    let s = u32::from_be_bytes(src);
    if frame[6] & 1 != 0
        || src[0] == 0
        || src[0] == 127
        || src[0] >= 224
        || (host > 1 && (s == net || s == net | host))
        || src == config.address
    {
        return; // a source no reply should go to
    }
    if frame[IP] != 8 || frame[IP + 1] != 0 || ip_checksum(&frame[IP..len]) != 0 {
        return; // not an echo request, or damaged
    }

    let r = &mut frame[..len];
    r.copy_within(6..12, 0); // eth dst: the requester
    r[6..12].copy_from_slice(mac); // eth src: us
    r[ETH + 1] = 0; // DSCP/ECN
    r[ETH + 4..ETH + 8].fill(0); // id, flags and fragment offset
    r[ETH + 8] = 64; // TTL
    r[ETH + 10..ETH + 12].fill(0); // checksum, computed below
    r[ETH + 12..ETH + 16].copy_from_slice(&config.address);
    r[ETH + 16..ETH + 20].copy_from_slice(&src);
    let csum = ip_checksum(&r[ETH..IP]);
    r[ETH + 10..ETH + 12].copy_from_slice(&csum.to_be_bytes());
    r[IP] = 0; // type: echo reply
    r[IP + 2..IP + 4].fill(0);
    let csum = ip_checksum(&r[IP..len]);
    r[IP + 2..IP + 4].copy_from_slice(&csum.to_be_bytes());
    let _ = send(r);
}

/// Parse an inbound frame as a TCP segment addressed to our listen port,
/// returning the peer's address and the segment's fields (using the IP
/// total-length field to find the true payload end, ignoring Ethernet
/// padding). `None` if it isn't IPv4/TCP to port 80.
fn parse_tcp_in(frame: &[u8]) -> Option<TcpIn> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return None; // not IPv4
    }
    if frame[23] != 6 {
        return None; // not TCP
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let t = 14 + ihl;
    if frame.len() < t + 20 {
        return None;
    }
    let dst_port = u16be(frame, t + 2);
    if dst_port != SERVER_PORT && dst_port != ninep_abi::NP_NET_PORT {
        return None; // not to a listen port (HTTP 80 or 9P-export 564)
    }
    let data_off = t + ((frame[t + 12] >> 4) as usize) * 4;
    let ip_total = u16be(frame, 16) as usize;
    let seg_end = (14 + ip_total).min(frame.len());
    let data_len = seg_end.saturating_sub(data_off) as u32;

    // Walk the TCP options (between the fixed 20-byte header and the data) for
    // SACK blocks (kind 5). kind 0 ends the list, kind 1 is a one-byte NOP,
    // everything else is [kind, len, ...len-2 bytes]. A SACK option's body is
    // 8-byte (left, right) big-endian pairs.
    let mut sack = [(0u32, 0u32); MAX_SACK];
    let mut sack_n = 0usize;
    let opt_end = data_off.min(frame.len());
    let mut i = t + 20;
    while i < opt_end {
        match frame[i] {
            0 => break,
            1 => i += 1,
            _ => {
                if i + 1 >= opt_end {
                    break;
                }
                let len = frame[i + 1] as usize;
                if len < 2 || i + len > opt_end {
                    break;
                }
                if frame[i] == 5 {
                    let mut j = i + 2;
                    while j + 8 <= i + len && sack_n < MAX_SACK {
                        sack[sack_n] = (u32be(frame, j), u32be(frame, j + 4));
                        sack_n += 1;
                        j += 8;
                    }
                }
                i += len;
            }
        }
    }
    let mut src_ip = [0u8; 4];
    src_ip.copy_from_slice(&frame[26..30]);
    let mut src_mac = [0u8; 6];
    src_mac.copy_from_slice(&frame[6..12]);
    Some(TcpIn {
        src_ip,
        src_mac,
        src_port: u16be(frame, t),
        dst_port,
        seq: u32be(frame, t + 4),
        ack: u32be(frame, t + 8),
        window: u16be(frame, t + 14),
        flags: frame[t + 13],
        data_off,
        data_len,
        sack,
        sack_n,
    })
}

/// Route one inbound TCP segment to its connection, multiplexing up to
/// `MAX_CONNS` at once (keyed by the peer's IP+port). A SYN opens - or, for any
/// slot already matching that ip:port, REBUILDS - a connection, or is refused
/// with a RST if all slots are busy; every other segment is dispatched to its
/// matching connection via [`handle_conn_segment`], and a returned "close" (the
/// peer's FIN, or an RST) frees the slot. None of those paths validates a
/// sequence number; see `docs/ROADMAP.md` on the receive path.
#[allow(clippy::too_many_arguments)]
fn handle_tcp(mac: &[u8; 6], frame: &[u8], seg: &TcpIn, conns: &mut [Option<TcpConn>; MAX_CONNS], dials: &mut [Option<DialConn>; MAX_DIAL], auth: &Auth, runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held, backlog: &mut Backlog) {
    // RST tears down a matching connection on the 4-TUPLE ALONE: no sequence
    // check, no RFC 5961 challenge, and `find_conn` does not even key on the
    // local port. So a stale RST from a previous incarnation (SERVER_ISN is a
    // constant, so incarnations share a sequence space) or a blind one from
    // anyone who can guess the 4-tuple kills a live session. A branch that
    // fixed this was abandoned for introducing worse (docs/ROADMAP.md, PR
    // #126); the gap is on the ledger, and this comment says what the code
    // does rather than what that branch did.
    if seg.flags & TCP_RST != 0 {
        if let Some(i) = find_conn(conns, seg) {
            conns[i] = None;
        }
        return;
    }

    // SYN (without ACK): open the connection in this peer's existing slot (a
    // retransmitted/duplicate SYN) or a free one, and answer with SYN-ACK.
    if seg.flags & TCP_SYN != 0 && seg.flags & TCP_ACK == 0 {
        // A SYN matching an existing slot REBUILDS it, whatever state it was
        // in - so a stale or spoofed SYN, or SLIRP reusing a source port,
        // silently destroys a live session and the real peer meets an
        // unexpected SYN-ACK. Sessions made that worse (a slot is now held for
        // as long as a peer likes) without making it new. On the ledger with
        // the rest of the receive path's missing validation.
        let Some(i) = find_conn(conns, seg).or_else(|| free_slot(conns)) else {
            // All slots busy: REFUSE (RST), do not drop. A dropped SYN was fine
            // while every connection was one request long - the peer
            // retransmitted into a slot that freed within a second. A session
            // holds its slot for as long as its peer likes, so a drop would now
            // hang the caller until its own connect timeout, and the plan's
            // check is that the refusal is an error the client REPORTS. (Not
            // logged: reachable by anyone who can send a SYN.)
            send_rst_to(mac, seg);
            return;
        };
        let mut c = TcpConn {
            peer_ip: seg.src_ip,
            peer_mac: seg.src_mac,
            peer_port: seg.src_port,
            local_port: seg.dst_port,
            snd_nxt: SERVER_ISN,
            snd_una: SERVER_ISN,
            rcv_nxt: seg.seq.wrapping_add(1), // SYN consumes a sequence number
            window: seg.window as u32,
            state: ConnState::SynRcvd,
            responded: false,
            prefix: [0; PREFIX_MAX],
            prefix_len: 0,
            prefix_off: 0,
            file: false,
            path: [0; PATH_MAX],
            path_len: 0,
            read_off: 0,
            eof: false,
            fin_sent: false,
            dup_acks: 0,
            last_rexmit_una: 0,
            rto_deadline: 0,
            rto_snd_una: SERVER_ISN,
            rto_retries: 0,
            srtt_us: 0,
            rttvar_us: 0,
            rto_ticks: RTO_INIT_TICKS,
            snd_max: SERVER_ISN,
            rtt_active: false,
            rtt_seq: 0,
            rtt_start_us: 0,
            cwnd: INIT_CWND,
            ssthresh: INIT_SSTHRESH,
            cpu_child: CPU_NONE,
            session: false,
            fids: [SessionFid::NONE; SESSION_FIDS],
            keyed: None,
            carried: false,
            last_rx: now(),
            probed: 0,
            data_base: SERVER_ISN.wrapping_add(1),
        };
        send_seg(mac, &c, TCP_SYN | TCP_ACK, true, &[]);
        c.snd_nxt = c.snd_nxt.wrapping_add(1); // our SYN consumes one too
        c.snd_max = c.snd_nxt; // data starts here; the SYN itself isn't timed
        conns[i] = Some(c);
        return;
    }

    // Everything else is dispatched to its matching connection (if any). The
    // session count is taken here, before the slot is borrowed, so `NP_SESSION`
    // can be budgeted against the whole table.
    let sessions = conns.iter().filter(|c| matches!(c, Some(c) if c.session)).count();
    if let Some(i) = find_conn(conns, seg) {
        if handle_conn_segment(mac, frame, seg, conns[i].as_mut().unwrap(), dials, auth, sessions, runs, held, backlog) {
            conns[i] = None;
        }
    }
}

/// Refuse a SYN outright: `[RST|ACK]` with `ack = seq + 1`, the answer a closed
/// port gives, so the peer's connect fails now instead of retransmitting into
/// a table that may not free for as long as a session lasts. No `TcpConn` is
/// built for it (the struct is 2 KB of stack on a task that has hit its guard
/// page before).
fn send_rst_to(mac: &[u8; 6], seg: &TcpIn) {
    let mut out = [0u8; 1600];
    if let Some(n) = build_tcp_srv(
        mac, &seg.src_mac, &seg.src_ip, seg.src_port, seg.dst_port, 0, seg.seq.wrapping_add(1),
        TCP_RST | TCP_ACK, false, &[], &mut out,
    ) {
        let _ = send(&out[..n]);
    }
}

/// A session whose reply is fully sent AND fully acked goes back to waiting for
/// a request: the same connection, a fresh `prefix`. Acked, not merely sent,
/// because `prefix` is also what a retransmit is read from - clearing it with
/// bytes still in flight would resend garbage. Called from the segment handler
/// (so a request arriving with the ACK that completes the previous reply is
/// taken, not dropped and retransmitted a second later) and from the pump.
fn session_reset_if_done(c: &mut TcpConn) {
    if c.session
        && c.responded
        && !c.fin_sent
        && c.cpu_child == CPU_NONE
        && !reply_pending(c)
        && c.snd_nxt == c.snd_una
    {
        c.responded = false;
        c.prefix_len = 0;
        c.prefix_off = 0;
        c.eof = false;
        // `file` too, though no session path sets it today: the predicate this
        // reset used to carry (`!c.file`) made a half-staged body structurally
        // impossible, and `reply_pending` accepts `file && eof`, so clearing it
        // here is what keeps `pump_send` - which never consults `responded` -
        // from streaming a phantom body into the session (review of #124).
        c.file = false;
    }
}

/// Whether bytes of the staged reply are still to be SENT (as opposed to
/// acked): prefix bytes not yet pumped, or a file body not at EOF. Named
/// because the session reset asks it and a reader should not have to re-derive
/// the predicate from `prefix_off`/`eof` at the call site.
fn reply_pending(c: &TcpConn) -> bool {
    c.prefix_off < c.prefix_len || (c.file && !c.eof)
}

/// A keepalive probe on a `cpu` run's connection: while its command runs and
/// nothing is in flight, a peer silent for [`RUN_PROBE_TICKS`] is sent a bare
/// ACK one sequence number back, a segment no receiver can accept and every
/// TCP answers with an ACK of its own (RFC 9293 3.8.4, and 3.10.7.4's "send
/// an acknowledgment in reply" for a segment outside the window). That answer
/// is a segment from the peer, so it is what `reap_idle` then counts; a
/// caller that is gone answers nothing and is reaped at `CONN_IDLE_TICKS`,
/// its command ended by the slot's `Drop`.
///
/// Sent only while a child runs: every other connection either has a reply
/// in flight (the retransmit timer's) or is waiting on the peer to speak,
/// where silence is the thing the idle reap is for.
fn probe_run(mac: &[u8; 6], c: &mut TcpConn, now: u64) {
    if c.cpu_child == CPU_NONE || c.snd_nxt != c.snd_una {
        return;
    }
    if now.wrapping_sub(c.last_rx) <= RUN_PROBE_TICKS || now.wrapping_sub(c.probed) <= RUN_PROBE_TICKS {
        return;
    }
    c.probed = now;
    send_seg_at(mac, c, c.snd_nxt.wrapping_sub(1), TCP_ACK, &[]);
}

/// The idle reap: `true` when `c` has had nothing in flight and no segment from
/// its peer for `CONN_IDLE_TICKS`, in which case a RST has been sent and the
/// caller frees the slot. Unacked data is the retransmit timer's business, not
/// this one's. A running `cpu` child is no exemption (see `CONN_IDLE_TICKS`):
/// its caller is probed, and freeing the slot ends the child (`Drop`).
fn reap_idle(mac: &[u8; 6], c: &TcpConn, now: u64) -> bool {
    if c.snd_nxt != c.snd_una {
        return false;
    }
    // NOTHING PROBES A SHUT WINDOW, so a reply stalled on one is reaped here
    // after 30 s of silence even though its peer is alive and merely paused:
    // netd has no persist timer (RFC 1122 4.2.2.17), and there is no probe to
    // elicit the window update that would keep the connection. Exempting such a
    // connection instead is NOT the fix - it was tried, and left a peer that
    // vanished mid-reply holding its slot forever, which with a full table
    // refused by RST is an unauthenticated wedge of both ports. A branch that
    // added the probe was abandoned for introducing worse (docs/ROADMAP.md,
    // PR #126); the gap is on the ledger.
    if now.wrapping_sub(c.last_rx) <= CONN_IDLE_TICKS {
        return false;
    }
    send_seg(mac, c, TCP_RST | TCP_ACK, false, &[]);
    true
}

/// A keyed session bound to a run (rule 2) whose run has ended: RST it, and
/// `true` so the caller drops the slot, which releases its fids (`Drop for
/// TcpConn`). Swept once per loop, right after `service_remotes` frees a
/// finished run's park, so the session ends WITH its run and not at its next
/// frame or the idle reap: until then its fids would stay open as the run's
/// user with no rule left to justify them (the medium review of step 7).
/// `handle_9p`'s per-frame check stays, for a frame that arrives first.
fn run_ended(mac: &[u8; 6], c: &TcpConn, runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held) -> bool {
    if !matches!(c.keyed.as_ref().and_then(|k| k.run), Some(run) if !run_live(runs, held, run)) {
        return false;
    }
    log(b"netd: 9p: keyed session: the run it was opened under has ended; closing\r\n");
    send_seg(mac, c, TCP_RST | TCP_ACK, false, &[]);
    true
}

/// The per-connection TCP state machine for one non-SYN segment: process its
/// ACK (flow-control window, duplicate-ACK fast retransmit), complete the
/// handshake, set up the response from the request, and handle the peer's FIN.
/// Returns `true` when the connection should be closed (the peer FIN'd). The
/// actual sending (`pump_send`) is *not* done here - it runs once per
/// event-loop wake so the health-ping stays promptly acked (see `serve`).
#[allow(clippy::too_many_arguments)]
fn handle_conn_segment(mac: &[u8; 6], frame: &[u8], seg: &TcpIn, c: &mut TcpConn, dials: &mut [Option<DialConn>; MAX_DIAL], auth: &Auth, sessions: usize, runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held, backlog: &mut Backlog) -> bool {
    c.last_rx = now();
    // Track the peer's ACK (frees send window), count duplicate ACKs, and
    // update the advertised window.
    if seg.flags & TCP_ACK != 0 {
        if seq_gt(seg.ack, c.snd_una) {
            let acked = seg.ack.wrapping_sub(c.snd_una); // new bytes acknowledged
            c.snd_una = seg.ack; // forward progress
            c.dup_acks = 0;
            // Congestion control (Reno) grows the window on each new ACK: in
            // slow start (cwnd < ssthresh) by up to a segment per ACK
            // (exponential, ~doubles per RTT); in congestion avoidance by
            // ~MSS*MSS/cwnd per ACK (~one segment per RTT). Capped at MAX_CWND.
            if c.cwnd < c.ssthresh {
                c.cwnd = c.cwnd.saturating_add(acked.min(MSS));
            } else {
                c.cwnd = c.cwnd.saturating_add((MSS * MSS / c.cwnd).max(1));
            }
            c.cwnd = c.cwnd.min(MAX_CWND);
            // Complete an outstanding RTT sample if this ACK covers the timed
            // segment's end seq (and it wasn't invalidated by a retransmit -
            // Karn; see rewind_to). !seq_gt(rtt_seq, ack) == ack >= rtt_seq.
            if c.rtt_active && !seq_gt(c.rtt_seq, seg.ack) {
                let rtt = now_us().wrapping_sub(c.rtt_start_us);
                rtt_update(c, rtt);
                c.rtt_active = false;
            }
            // After a go-back-N rewind, the peer (which buffers out-of-order
            // segments) can ack *past* the rewound snd_nxt in one jump once the
            // retransmit fills the gap. Keep the invariant snd_nxt >= snd_una -
            // otherwise snd_nxt - snd_una wraps huge and the window looks full
            // forever. Fast-forward the send cursor to snd_una (nothing below
            // it is unsent-and-unacked, so there's nothing to resend there).
            if seq_gt(c.snd_una, c.snd_nxt) {
                rewind_to(c, c.snd_una);
            }
        } else if seg.ack == c.snd_una && c.snd_nxt != c.snd_una && seg.data_len == 0 {
            // A duplicate ACK with data still outstanding: the peer received an
            // out-of-order segment (a gap before it). Three of
            // these => fast retransmit - rewind the send cursor to snd_una and resend from
            // there (go-back-N); the next pump does the actual sending.
            c.dup_acks = c.dup_acks.saturating_add(1);
            if c.dup_acks >= 3 && c.last_rexmit_una != c.snd_una {
                // Congestion control: a fast retransmit is a moderate loss
                // signal - halve the window (multiplicative decrease) rather
                // than collapsing to slow start the way an RTO does.
                c.ssthresh = (c.cwnd / 2).max(MIN_CWND);
                c.cwnd = c.ssthresh;
                // With SACK blocks, resend only the hole (selective retransmit)
                // and leave the forward cursor alone; otherwise go-back-N.
                if seg.sack_n > 0 {
                    sack_retransmit(mac, c, seg);
                } else {
                    rewind_to(c, c.snd_una);
                }
                c.last_rexmit_una = c.snd_una;
                c.dup_acks = 0;
            }
        }
    }
    c.window = seg.window as u32;

    // A bare ACK completes the handshake.
    if matches!(c.state, ConnState::SynRcvd) && seg.flags & TCP_ACK != 0 {
        c.state = ConnState::Established;
    }

    // A session whose previous reply this ACK just completed is ready for the
    // next request - which may be in this very segment.
    session_reset_if_done(c);

    // Data this side already took, sent again: the peer has not seen it
    // acknowledged. Asked before the arm below moves `rcv_nxt`, answered
    // after it. A run's request is the case that matters: its one ACK may be
    // lost, no reply follows to carry another until the command ends, and the
    // caller's `netd` closes its side after eight unanswered copies (the
    // review of #449).
    let again = seg.data_len > 0 && seq_gt(c.rcv_nxt, seg.seq);

    // The request (may arrive with the handshake ACK, or just after) -> set up
    // the response. Only once per request; the streaming itself is driven by
    // pump_send. Still ONE SEGMENT per request, session or not: a request split
    // across segments is not reassembled (unchanged by sessions, stated here).
    if !c.responded && seg.data_len > 0 && seg.seq == c.rcv_nxt {
        c.rcv_nxt = c.rcv_nxt.wrapping_add(seg.data_len);
        c.responded = true;
        // The reply about to be staged goes out at snd_nxt: that is prefix[0]'s
        // sequence number for every retransmit mapping until the next request.
        // Recorded HERE, the one gate every staging site is reached through
        // (handle_9p, both deny_*, handle_cpu_run, start_response), rather than
        // at a session reset - so a later restage through this gate can never
        // inherit a stale base (review of #124).
        c.data_base = c.snd_nxt;
        let end = (seg.data_off + seg.data_len as usize).min(frame.len());
        let request = &frame[seg.data_off..end];
        // Dispatch by the local listen port: 80 is the HTTP server, 564 the 9P
        // export gateway (cluster Phase 1). Both stage a response in `c.prefix`
        // for pump_send to stream.
        if c.local_port == ninep_abi::NP_NET_PORT {
            if handle_9p(c, request, dials, mac, auth, sessions, runs, held, backlog) {
                // An authentication failure on a keyed session, or a key
                // offered where none may be: close with NO reply (ninep-abi,
                // "Keyed sessions"). An RST rather than a FIN, so the client's
                // parked verb ends now instead of waiting on a reply that will
                // never come; the slot, and with it every fid and the session
                // keys, is freed by the caller.
                send_seg(mac, c, TCP_RST | TCP_ACK, false, &[]);
                return true;
            }
            // A run's request is acknowledged now. Every other request is
            // acknowledged by its reply's first segment, which the next pump
            // sends; a run's reply is held until its command ends, and until
            // 2026-11-12 so was the ACK. The caller's `netd` retransmits an
            // unacknowledged request eight times, half a second apart, and
            // then closes its side without a word (`DIAL_DATA_TRIES`), so a
            // command that took over about four and a half seconds had its
            // caller told "cpu: remote run failed" while it ran on here with
            // nobody to answer to (measured on main the day this went in:
            // 5.9 s, and the command still in `ps` after). The host clients
            // never showed it: a real TCP retransmits for minutes.
            if c.cpu_child != CPU_NONE {
                send_seg(mac, c, TCP_ACK, false, &[]);
            }
        } else {
            start_response(c, request);
        }
    }

    if again {
        send_seg(mac, c, TCP_ACK, false, &[]);
    }

    // Note: the actual sending (pump_send) is NOT done here. It runs once per
    // event-loop wake, *after* the whole frame batch is drained and the client
    // mailbox is serviced - so a supervisor health-ping is always acked
    // promptly and a burst can never block netd long enough to look wedged.
    // This ACK just updated snd_una/window above; the next pump uses it.

    // The peer's FIN: ack it (past any data it carried plus the FIN) and close.
    if seg.flags & TCP_FIN != 0 {
        c.rcv_nxt = seg.seq.wrapping_add(seg.data_len).wrapping_add(1);
        send_seg(mac, c, TCP_ACK, false, &[]);
        return true;
    }
    false
}

/// Index of the connection matching `seg`'s peer (IP + source port), if any.
fn find_conn(conns: &[Option<TcpConn>; MAX_CONNS], seg: &TcpIn) -> Option<usize> {
    conns.iter().position(|c| {
        matches!(c, Some(c) if c.peer_ip == seg.src_ip && c.peer_port == seg.src_port)
    })
}

/// Index of a free connection slot, if any.
fn free_slot(conns: &[Option<TcpConn>; MAX_CONNS]) -> Option<usize> {
    conns.iter().position(|c| c.is_none())
}

/// Rewind the send cursor to sequence `seq` (for a fast retransmit), so the
/// next `pump_send` resends everything from there (go-back-N). The response is
/// a fixed byte stream - `[prefix][file body from offset 0][FIN]` starting at
/// `c.data_base` (`SERVER_ISN + 1` for a connection's first reply; on a
/// session, wherever the next reply was staged) - so a sequence number maps
/// straight back to a byte offset: prefix bytes, then file bytes re-read from
/// fsd, then the FIN. Resetting `eof`/`fin_sent` lets pump re-derive the tail.
fn rewind_to(c: &mut TcpConn, seq: u32) {
    let off = seq.wrapping_sub(c.data_base) as usize;
    c.snd_nxt = seq;
    c.prefix_off = off.min(c.prefix_len);
    c.read_off = off.saturating_sub(c.prefix_len) as u64;
    c.eof = false;
    c.fin_sent = false;
    // Karn's algorithm: a retransmit makes any outstanding RTT sample
    // ambiguous (was the ACK for the original or the resend?), so drop it.
    // The next genuinely-new send starts a fresh sample.
    c.rtt_active = false;
}

/// Service the retransmit timer, called once per event-loop wake. Manages the
/// RTO for the one connection: arm it while data is outstanding, restart it on
/// forward progress (an advancing ACK, resetting backoff), and on expiry -
/// which only happens when the peer has gone silent, since a live peer's
/// dup-ACKs would have triggered fast retransmit first - resend from `snd_una`
/// (go-back-N via `rewind_to`; the next pump does the sending) with
/// exponential backoff. Returns `true` when the peer is unresponsive past
/// `RTO_MAX_RETRIES` (a RST is sent and the caller drops the connection).
fn service_rto(mac: &[u8; 6], c: &mut TcpConn, now: u64) -> bool {
    let in_flight = c.snd_nxt.wrapping_sub(c.snd_una);
    if in_flight == 0 {
        c.rto_deadline = 0; // nothing outstanding - timer off
        c.rto_retries = 0;
        c.rto_snd_una = c.snd_una;
        return false;
    }
    if c.snd_una != c.rto_snd_una {
        // Forward progress since the last check: restart the timer, reset backoff.
        c.rto_snd_una = c.snd_una;
        c.rto_retries = 0;
        c.rto_deadline = now + c.rto_ticks;
        return false;
    }
    if c.rto_deadline == 0 {
        c.rto_deadline = now + c.rto_ticks; // just became outstanding - arm it (estimated RTO)
        return false;
    }
    if now >= c.rto_deadline {
        if c.rto_retries >= RTO_MAX_RETRIES {
            // A peer whose window is SHUT does not reach this arm: with
            // nothing sendable, the first expiry's `rewind_to` drives
            // `in_flight` to 0 and the early return at the top of this function
            // resets `rto_retries`. It is `reap_idle` that takes such a
            // connection, at 30 s, whether the peer is dead or merely paused -
            // see its comment, and the ledger.
            send_seg(mac, c, TCP_RST, false, &[]); // peer is dead - abort
            return true;
        }
        // Congestion control: a timeout is the strongest loss signal - halve
        // ssthresh and collapse cwnd to one segment, restarting slow start.
        c.ssthresh = (c.cwnd / 2).max(MIN_CWND);
        c.cwnd = MSS;
        rewind_to(c, c.snd_una); // presume loss, resend from snd_una
        c.rto_retries += 1;
        c.rto_deadline = now + (c.rto_ticks << c.rto_retries.min(4)); // exp. backoff, capped
    }
    false
}

/// Build and send one server-direction segment for connection `c`.
fn send_seg(mac: &[u8; 6], c: &TcpConn, flags: u8, with_mss: bool, payload: &[u8]) {
    let mut out = [0u8; 1600];
    if let Some(n) = build_tcp_srv(
        mac,
        &c.peer_mac,
        &c.peer_ip,
        c.peer_port,
        c.local_port,
        c.snd_nxt,
        c.rcv_nxt,
        flags,
        with_mss,
        payload,
        &mut out,
    ) {
        let _ = send(&out[..n]);
    }
}

/// Send a server segment at an explicit sequence number (not `c.snd_nxt`) -
/// used by selective retransmit to resend a specific gap without disturbing
/// the forward send cursor.
fn send_seg_at(mac: &[u8; 6], c: &TcpConn, seq: u32, flags: u8, payload: &[u8]) {
    let mut out = [0u8; 1600];
    if let Some(n) = build_tcp_srv(
        mac, &c.peer_mac, &c.peer_ip, c.peer_port, c.local_port, seq, c.rcv_nxt, flags, false, payload, &mut out,
    ) {
        let _ = send(&out[..n]);
    }
}

/// Retransmit one segment of the response stream at sequence `seq` (up to `n`
/// bytes), reading the bytes from the prefix or the file at the matching
/// offset - the same seq->offset mapping `rewind_to` uses, but as a one-off
/// resend that leaves `snd_nxt`/`prefix_off`/`read_off` untouched.
fn retransmit_one(mac: &[u8; 6], c: &mut TcpConn, seq: u32, n: usize) {
    let off = seq.wrapping_sub(c.data_base) as usize;
    let n = n.min(SERVE_CHUNK);
    let mut buf = [0u8; SERVE_CHUNK];
    if off < c.prefix_len {
        // Within the prefix (the 200 header / fixed response). A retransmit
        // never straddles the prefix->body boundary here, since a lost segment
        // lies entirely in one or the other.
        let take = n.min(c.prefix_len - off);
        buf[..take].copy_from_slice(&c.prefix[off..off + take]);
        send_seg_at(mac, c, seq, TCP_PSH | TCP_ACK, &buf[..take]);
    } else if c.file {
        let foff = (off - c.prefix_len) as u64;
        let r = read_file_chunk(As::Anonymous, &c.path[..c.path_len], 0, foff, &mut buf[..n]);
        if r < syscall_abi::FS_ERR_MIN {
            let got = r as usize;
            send_seg_at(mac, c, seq, TCP_PSH | TCP_ACK, &buf[..got]);
        }
    }
}

/// Selective retransmit (RFC 2018 sender side): resend only the first hole -
/// `[snd_una, the lowest SACK left-edge above snd_una)` - the peer's SACK
/// blocks say it already holds everything above that, so unlike go-back-N this
/// doesn't rewind the forward cursor or resend the SACKed data. Bounded to a
/// few segments per event; a larger hole is finished by the next dup-ACK round
/// or the RTO. Falls back to go-back-N if no block sits above snd_una.
fn sack_retransmit(mac: &[u8; 6], c: &mut TcpConn, seg: &TcpIn) {
    let mut hole_end = 0u32;
    let mut found = false;
    for k in 0..seg.sack_n {
        let l = seg.sack[k].0;
        if seq_gt(l, c.snd_una) && (!found || seq_gt(hole_end, l)) {
            hole_end = l;
            found = true;
        }
    }
    if !found {
        rewind_to(c, c.snd_una); // no usable SACK block - go-back-N
        return;
    }
    let mut seq = c.snd_una;
    let mut guard = 0;
    while seq_gt(hole_end, seq) && guard < 8 {
        let n = (hole_end.wrapping_sub(seq) as usize).min(SERVE_CHUNK);
        retransmit_one(mac, c, seq, n);
        seq = seq.wrapping_add(n as u32);
        guard += 1;
    }
}

/// Decide the response for `request` and record it on the connection (the
/// bytes are then streamed by `pump_send`, paced by the window). A path that
/// resolves to a **file** is streamed from the filesystem server (`fsd`) with
/// a 200 header; a path that resolves to a **directory** (including `/`)
/// returns a generated HTML **index** of its entries, with links, so the
/// filesystem is browsable; anything else is a 404, and a missing/unmounted
/// filesystem a 503. netd is `fsd`'s first non-shell client. The file is
/// *stat*'d (one `NP_READ_FILE`, whose status is the real size) - which
/// checks existence and gives the size for `Content-Length`; its body then
/// streams from offset 0 (fsd reads are idempotent, offset-based).
/// Largest inline data chunk an exported bulk read returns per request - fits
/// the prefix buffer with the 12-byte frame header, and about one TCP segment.
const EXPORT_CHUNK: usize = 1400;

/// A framed NP message must hold a request header plus a full bulk chunk.
///
/// HERE RATHER THAN IN `ninep-abi` because this is the only place both real
/// constants are in scope. `ninep-abi` asserted it against a hand-copied
/// `SAFECOPY_MAX = 2048`, so raising `syscall_abi::SAFECOPY_MAX`, which its own
/// doc invites, left the assertion comparing against the stale copy and
/// passing, while export reads silently stopped fitting. There is zero slack
/// today (2096 == 48 + 2048), so this is not a theoretical margin.
const _: () = assert!(
    ninep_abi::NP_NET_MAX >= ninep_abi::NP_REQ_PAYLOAD as usize + syscall_abi::SAFECOPY_MAX as usize,
    "NP_NET_MAX cannot hold an NP request header plus a full SAFECOPY_MAX chunk"
);

/// The reply prefix must have room for the largest reply AND its signature.
///
/// A COMPILE-TIME ASSERTION, not a test, because it is a relationship between
/// three constants in two crates and the thing that breaks it is editing one of
/// them. `seal_reply_signed`'s no-room arm is correct but degrades the export to
/// refusing every large read with `FS_ERR_AUTH` - a failure that looks like a key
/// problem between two correctly-keyed machines - so it must stay unreachable,
/// and "unreachable by 572 bytes of slack nobody re-derives" is not a guarantee.
///
/// The largest `build_9p_reply` is `frame_reply`'s header (`NP_NET_LEN_PREFIX` +
/// an 8-byte status) plus a full `EXPORT_CHUNK` of file data.
const _: () = assert!(
    ninep_abi::NP_NET_LEN_PREFIX + 8 + EXPORT_CHUNK + ninep_abi::NP_SIG_LEN <= PREFIX_MAX,
    "PREFIX_MAX cannot hold a full EXPORT_CHUNK reply plus its signature"
);
/// The same margin for a KEYED reply's tag, pinned on its own rather than
/// inherited from the signature's: were the signed format ever to shrink, the
/// assertion above would stop covering the tag, and `seal_keyed` would turn a
/// reply to a verb that already ran into a tagged `FS_ERR_AUTH` (review of
/// step 6).
const _: () = assert!(
    ninep_abi::NP_NET_LEN_PREFIX + 8 + EXPORT_CHUNK + ninep_abi::NP_KEYED_TAG_LEN <= PREFIX_MAX,
    "PREFIX_MAX cannot hold a full EXPORT_CHUNK reply plus its keyed tag"
);

/// The inline-reply cap fsd enforces on `readdir`/`read_file` (`FS_DATA_MAX`);
/// a larger `want` is rejected, so the export clamps to it for those verbs.
const DATA_INLINE: usize = syscall_abi::FS_DATA_MAX as usize;

/// Serve one framed NP request on a 9P-export (port 564) connection (cluster
/// Phase 1): decode the frame, run the verb against local `fsd`, and stage the
/// framed reply in `c.prefix` for `pump_send` to stream (then FIN - one
/// request/reply per connection, like the HTTP server's `Connection: close`).
/// **Read and write** (cluster Phase 2): reads (readdir/read/read_file/read_at)
/// plus the mutate verbs (touch/mkdir/rmdir/rm/mv/write/write_file/write_at),
/// each relayed to the local `fsd`. The request's `tree` field is ignored - the
/// export serves the local boot mount (tree 0). Single-writer, trusted-LAN (see
/// docs/roadmap/roadmap-cluster-phase2.md).
///
/// Returns `true` when the connection must be CLOSED WITHOUT A REPLY: an
/// authentication failure on a keyed session, or a key offered anywhere but a
/// fresh connection's first frame (docs/roadmap/roadmap-session-auth.md,
/// Decision 4). Nothing is staged then; the caller sends the RST.
///
/// TWO FORMATS, ONE DISPATCH. A frame is authenticated by its connection's
/// format (a tag on a keyed session, a signature everywhere else), then every
/// verb goes through the ONE `build_9p_reply` call below, then the reply is
/// sealed in the same format. The single call site is measured, not style:
/// with a second caller for the keyed format, `build_9p_reply` stopped being
/// inlined here and every export verb, signed ones included, peaked 1,760
/// bytes deeper than on `main` (step 6's probe, per verb).
#[allow(clippy::too_many_arguments)]
fn handle_9p(c: &mut TcpConn, request: &[u8], dials: &mut [Option<DialConn>; MAX_DIAL], mac: &[u8; 6], auth: &Auth, sessions: usize, runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held, backlog: &mut Backlog) -> bool {
    let first = !c.carried;
    c.carried = true;
    let (msg, proxy, seal, run) = if let Some(k) = c.keyed.as_mut() {
        // A KEYED session takes AUTHNP04 and nothing else: an AUTHNP03 frame
        // here is not a request to authenticate, it is a refusal. Every
        // failure closes with no reply (see `verify_keyed`), and every verb
        // runs as the session's user, since the frame carries no name.
        //
        // A session opened under rule 2 (Decision 7) lives no longer than its
        // run: its frames carry no credential to re-check, so once the run
        // ends nothing would still justify the claim. Checked on every frame,
        // before the frame is verified, so no frame is served after the run
        // ends; the close is the refusal.
        if matches!(k.run, Some(run) if !run_live(runs, held, run)) {
            return close_keyed(b"netd: 9p: keyed session: the run it was opened under has ended; closing\r\n");
        }
        let (seq, end) = match verify_keyed(k, request) {
            Ok(v) => v,
            Err(why) => return close_keyed(why),
        };
        (&request[ninep_abi::NP_NET_LEN_PREFIX + ninep_abi::NP_AUTH_HDR_KEYED..end], k.user, Seal::Keyed(seq), k.run)
    } else {
    // Authenticate first: verify the client's Ed25519 signature over the request
    // and recover the bare NP message. A failure (an unauthorized key, a bad
    // signature, or an unconfigured export) is refused before any verb runs -
    // fail-closed. `authenticate` returns the NP message slice on success.
    // EVERY signed format, by the one function that names them: this gate
    // tested AUTHNP03's magic alone, so an AUTHNP05 frame on a node with peers
    // and no identity was authenticated, admitted and DISPATCHED (a `cpu` run
    // spawned, a write landed) before the unsignable reply was refused (review
    // of user-keys step 7).
    let signed_request = request.len() >= ninep_abi::NP_NET_LEN_PREFIX + 8
        && ninep_abi::request_sig_domain(read_u64(request, ninep_abi::NP_NET_LEN_PREFIX)).is_some();
    // A machine with no identity cannot sign a reply, and a signed request must
    // not be answered unauthenticated. Refusing is the honest outcome: an export
    // that cannot prove who it is has nothing to serve with.
    if signed_request && !auth.accepts_signed() {
        // Refused WITHOUT LOGGING, like every other pre-authentication refusal.
        //
        // A log line here is reachable by anyone who can send eight bytes to
        // port 564: `log` is a blocking MSG_CALL to `cond`, which on the
        // framebuffer backend blits glyphs, so a host looping connect/send/close
        // would drive unbounded console output and blocking IPC inside netd's
        // frame-drain loop - an unusable screen, and plausibly a supervisor
        // wedge. The diagnostic is worth having and is worth having ONCE, so it
        // is emitted at boot instead (see load_auth), where the machine says its
        // own state without anyone else being able to ask.
        deny_9p(c, request);
        return false;
    }
    let Some(a) = authenticate(auth, request) else {
        deny_9p(c, request);
        return false;
    };
    // WHO is asking, mapped onto THIS machine's accounts - resolved BEFORE the
    // routing decision below, so that `cpu` (NP_RUN) cannot slip past it the way
    // it did when the check lived on the fs path only.
    //
    // REFUSE an unknown name. The alternative - serving it as netd, which is
    // root - is exactly the hole this closes, and a "map the stranger onto
    // nobody" fallback would just be a quieter way of guessing.
    //
    // The honest limit, stated where it is decided: an authorized peer can
    // claim ANY name that exists here, except one resolving to uid 0 or gid 0,
    // which needs the `root` flag on its line (root squash). This defends
    // against the *users* of a trusted node, which is the real exposure - a
    // node's own users are not all trusted even when the node is. Defending
    // against a compromised node needs per-user keys, the tier
    // docs/roadmap/roadmap-user-keys.md builds.
    //
    // A KEYED SESSION IS COVERED HERE TOO: its user is fixed by the signed
    // NP_SESSION that keyed it, which came through this call, and no later frame
    // on it carries a name.
    //
    // Since user-keys step 7 that limit is narrowed: `admit` applies the
    // normative block's four rules, so a claim of a REGISTERED user needs the
    // user's own credential, and a compromised node can no longer act as a
    // user it does not hold the key of.
    let nonce = a.nonce;
    let (proxy, run) = match admit(auth, &a, runs, held) {
        Ok(v) => v,
        Err(cause) => {
            // NOT deny_9p: that reports a key failure, and the signature
            // verified fine - sending an operator after /etc/cluster/authorized
            // when the real cause is a missing account costs them the
            // afternoon. Naming the cause is safe HERE and only here, because
            // this peer has already proved it holds an authorized private key;
            // the pre-auth path stays deliberately ambiguous so an
            // unauthenticated stranger cannot enumerate accounts.
            deny_claim(c, request, cause, auth, &nonce);
            return false;
        }
    };
    (a.msg, proxy, Seal::Signed(nonce), run)
    };
    // Route: a remote-run request (cluster Phase 4a) vs a normal fs verb. `msg`
    // is the NP message (verb at offset 0), framing + auth already stripped.
    let verb = if msg.len() >= 8 { read_u64(msg, 0) } else { 0 };
    // A run needs a connection of its own: its reply is a raw stream whose only
    // terminator is the FIN, which a session by definition does not send. On a
    // session it falls through to the fs dispatch, which has no arm for it and
    // answers FS_ERR_NO_SUCH_VERB (logging the verb) - "not on this
    // connection", which is exactly true.
    if verb == ninep_abi::NP_RUN && !c.session {
        handle_cpu_run(c, msg, auth, proxy);
        return false;
    }
    // Open a session (Decision 3): budgeted against the whole table, and never
    // by evicting a live one. Idempotent on a connection that already is one.
    //
    // KEYED when the request offers an ephemeral key (step 6 of
    // docs/roadmap/roadmap-session-auth.md): exactly `NP_EPHEMERAL_LEN` bytes
    // of payload on a signed frame. What a payload means is decided in ONE
    // match, by the connection's format and whether this is its first frame
    // (review of step 6: spread over three statements, relaxing one condition
    // silently changed which offers keyed).
    let hdr = ninep_abi::NP_REQ_PAYLOAD as usize;
    let payload = verb == ninep_abi::NP_SESSION && msg.len() > hdr;
    let offer = payload && msg.len() == hdr + ninep_abi::NP_EPHEMERAL_LEN;
    let n = match seal {
        // Any payload on a session already keyed: a key offered again, or
        // anything shaped like one. No re-keying, and no guessing which.
        Seal::Keyed(_) if payload => {
            return close_keyed(b"netd: 9p: keyed session: a second key offered; closing\r\n");
        }
        // Mid-stream: on an unkeyed session that has carried signed frames.
        // Refused by closing, never by answering: a signed "no" would leave the
        // client unsure which format we now expect, and there is no re-keying
        // to offer instead.
        Seal::Signed(_) if offer && !first => {
            return close_keyed(b"netd: 9p: a key offered mid-stream; closing the connection\r\n");
        }
        // A fresh connection's offer, within the budget: keyed, if this boot's
        // counter is usable. `None` is a node that keys NOTHING this boot and
        // answers today's session, which is fail-safe (Decision 6).
        // (The identity is matched here too, though `accepts_signed` already
        // required one to reach this far: the seed then cannot be read on a
        // path that did not check.)
        Seal::Signed(nonce) if offer && sessions < SESSION_MAX => match (boot_counter(), auth.signing.as_ref()) {
            (Some(boot), Some(id)) => {
                let mut eph_client = [0u8; ninep_abi::NP_EPHEMERAL_LEN];
                eph_client.copy_from_slice(&msg[hdr..]);
                let Some(eph_export) = key_session(id, boot, &nonce, &eph_client, proxy, run, &mut c.keyed) else {
                    // An all-zero shared secret: the offered key was of small
                    // order, so the session keys would be a function of public
                    // values alone. No fallback to an unkeyed session.
                    return close_keyed(b"netd: 9p: a small-order session key offered; closing the connection\r\n");
                };
                c.session = true;
                // The export's ephemeral public key as the result, in an
                // ordinary SIGNED reply (sealed below): the signature over it
                // is what stops a man in the middle substituting his own or
                // stripping it to force an unkeyed session.
                frame_reply(&mut c.prefix, 0, &eph_export)
            }
            _ => open_session(c, sessions),
        },
        // Today's session, with or without a payload: an offer over budget
        // lands here and is answered FS_ERR_BUSY (the client stays
        // per-request), and on a keyed session a payload-less NP_SESSION is
        // the idempotent 0, under a valid tag.
        _ if verb == ninep_abi::NP_SESSION => open_session(c, sessions),
        // One dispatch for the path verbs and the fid verbs: the connection's
        // own fid table and whether it is a session go in with the request.
        _ => build_9p_reply(msg, &mut c.prefix, &mut c.fids, c.session, dials, mac, proxy, backlog),
    };
    // Reply-auth (mutual authentication), in the request's format: sign the
    // reply against the request nonce, or tag it under k_s2c over the
    // request's seq, so the client can prove it came from the machine it
    // dialled and answers the request it sent.
    let n = match seal {
        Seal::Signed(nonce) => seal_reply(c, auth, &nonce, n),
        Seal::Keyed(seq) => seal_keyed(c, seq, n),
    };
    c.prefix_len = n;
    c.prefix_off = 0;
    c.file = false;
    false
}

/// Answer an `NP_SESSION` with today's (unkeyed) session: `0`, idempotent on a
/// connection that already is one, or `FS_ERR_BUSY` when the budget is spent.
/// Returns the framed reply's length in `c.prefix`, unsealed.
fn open_session(c: &mut TcpConn, sessions: usize) -> usize {
    let status = if c.session {
        0
    } else if sessions >= SESSION_MAX {
        syscall_abi::FS_ERR_BUSY
    } else {
        c.session = true;
        0
    };
    frame_reply(&mut c.prefix, status, &[])
}

/// This boot's counter, or `None` when the kernel could not vouch for one (no
/// store held a counter from before this boot). A node with none keys no
/// sessions (Decision 6 of docs/roadmap/roadmap-session-auth.md).
fn boot_counter() -> Option<u64> {
    let c = syscall(syscall_abi::BOOT_ID, syscall_abi::BOOT_ID_COUNTER);
    if c == syscall_abi::BOOT_ID_NONE {
        None
    } else {
        Some(c)
    }
}

/// The export's side of a keyed `NP_SESSION`: derive this handshake's ephemeral
/// secret, answer the client's public key with our own, and run the key
/// schedule, writing the session's keys straight into `out` (the connection's
/// `keyed` slot) rather than returning them, which would leave one more copy in
/// the caller's frame. Returns `eph_export`, or `None` for an all-zero shared
/// secret (a small-order `eph_client`), which the caller answers by closing;
/// `out` is untouched then.
///
/// Its own frame, never inlined, for the stack: two X25519 ladders and three
/// SHA-512s run here, under `handle_9p`, which sits under the export's
/// connection pump. Step 1's gate measured this arm at 10,560 bytes of headroom
/// with one ladder; step 6 re-measures it with both.
///
/// WHAT IS WIPED, AND WHAT CANNOT BE PROMISED. The ephemeral secret is used
/// here and never stored (Decision 6); the named buffers holding it, the shared
/// secret and `K` are wiped before returning, and the session keys are wiped
/// with the connection (`Drop`). That is the whole of the claim. Copies the
/// code does not name are not reachable from Rust and are not wiped: the hash
/// and HMAC states inside `ed25519` (this one, and each keyed request's in
/// `keyed_tag`), a moved `Option`'s old slot, and whatever the compiler spills.
/// They lie in frames below `serve`'s, which the next deep call overwrites. A
/// stronger promise needs the crate to wipe its own state, which is its own
/// change; an earlier version of this comment claimed more than this (review
/// of step 6).
#[inline(never)]
fn key_session(
    id: &Identity,
    boot: u64,
    nonce: &[u8; ninep_abi::NP_NONCE_LEN],
    eph_client: &[u8; ninep_abi::NP_EPHEMERAL_LEN],
    user: Proxy,
    run: Option<RunTag>,
    out: &mut Option<KeyedSession>,
) -> Option<[u8; ninep_abi::NP_EPHEMERAL_LEN]> {
    let mut secret = ephemeral_secret(ninep_abi::SIG_DOMAIN_EPHEMERAL_E, &id.seed, boot, nonce);
    let eph_export = ed25519::x25519_public(&secret);
    let shared = ed25519::x25519_shared(&secret, eph_client);
    wipe(&mut secret);
    let mut shared = shared?;
    // K = SHA-512(SIG_DOMAIN_SESSION ‖ shared ‖ request_nonce ‖ eph_client ‖
    // eph_export): the nonce and both public keys bind the keys to THIS
    // handshake. k_c2s is the first half, k_s2c the second.
    let mut h = ed25519::Sha512::new();
    h.update(ninep_abi::SIG_DOMAIN_SESSION);
    h.update(&shared);
    h.update(nonce);
    h.update(eph_client);
    h.update(&eph_export);
    let mut k = h.finalize();
    wipe(&mut shared);
    let kl = ninep_abi::NP_SESSION_KEY_LEN;
    let ks = out.insert(KeyedSession {
        k_c2s: [0u8; ninep_abi::NP_SESSION_KEY_LEN],
        k_s2c: [0u8; ninep_abi::NP_SESSION_KEY_LEN],
        seq: 0,
        user,
        run,
    });
    ks.k_c2s.copy_from_slice(&k[..kl]);
    ks.k_s2c.copy_from_slice(&k[kl..2 * kl]);
    wipe(&mut k);
    Some(eph_export)
}

/// An ephemeral X25519 secret for one handshake, either side's:
/// `SHA-512(domain ‖ machine private key ‖ boot ID ‖ nonce ‖ MONOTONIC_US ‖
/// boot entropy ‖ RANDOM bytes)`, its first 32 bytes (X25519 clamps them). The
/// export passes `SIG_DOMAIN_EPHEMERAL_E` and the request's nonce; the client
/// passes `SIG_DOMAIN_EPHEMERAL_C` and no nonce, since it derives its key
/// before the nonce of the request carrying it exists (ninep-abi, "Keyed
/// sessions"). EVERY input is load-bearing and none is on the
/// wire, so leaving one out passes every check the peer can make: the key makes
/// it secret, the boot ID and the clock keep it from repeating across reboots
/// and across a restarted `netd` (which reads the same boot entropy as its
/// previous life, step 3's review), and the two entropy sources are what give
/// forward secrecy where the platform has them. Either is empty where it has
/// none. Both are read here, per handshake, and wiped, so no copy stays
/// resident between one session and the next.
fn ephemeral_secret(domain: &[u8], seed: &[u8; ed25519::SECRET_LEN], boot: u64, nonce: &[u8]) -> [u8; ed25519::X25519_LEN] {
    let mut h = ed25519::Sha512::new();
    h.update(domain);
    h.update(seed);
    h.update(&boot.to_le_bytes());
    h.update(nonce);
    h.update(&now_us().to_le_bytes());
    // Boot entropy: `CAP_NET` alone may read it. Sized by the ABI's bound, so
    // the kernel never answers BAD_BUFFER; a refusal contributes nothing, and
    // says so once, at boot (`report_boot_identity`), not per handshake.
    let mut e = [0u8; syscall_abi::BOOT_ID_ENTROPY_MAX];
    let n = syscall4(syscall_abi::BOOT_ID, syscall_abi::BOOT_ID_ENTROPY, e.as_mut_ptr() as u64, e.len() as u64, 0);
    if n != syscall_abi::BOOT_ID_NONE && n != syscall_abi::BOOT_ID_BAD_BUFFER {
        h.update(&e[..(n as usize).min(e.len())]);
    }
    wipe(&mut e);
    // The kernel's generator (seeded from its own firmware draw, so not a
    // copy of the boot entropy above), unseeded on Parallels: a short read is
    // used for what it is.
    let mut r = [0u8; 32];
    let n = syscall4(syscall_abi::RANDOM, r.as_mut_ptr() as u64, r.len() as u64, 0, 0);
    if n != syscall_abi::RANDOM_UNAVAILABLE {
        h.update(&r[..(n as usize).min(r.len())]);
    }
    wipe(&mut r);
    let mut d = h.finalize();
    let mut secret = [0u8; ed25519::X25519_LEN];
    secret.copy_from_slice(&d[..ed25519::X25519_LEN]);
    wipe(&mut d);
    secret
}

/// The truncated keyed tag: `HMAC-SHA-512(key, seq ‖ data)`, its first
/// `NP_KEYED_TAG_LEN` bytes (RFC 4868).
fn keyed_tag(key: &[u8; ninep_abi::NP_SESSION_KEY_LEN], seq: u64, data: &[u8]) -> [u8; ninep_abi::NP_KEYED_TAG_LEN] {
    let mut m = ed25519::HmacSha512::new(key);
    m.update(&seq.to_le_bytes());
    m.update(data);
    let full = m.finalize();
    let mut t = [0u8; ninep_abi::NP_KEYED_TAG_LEN];
    t.copy_from_slice(&full[..ninep_abi::NP_KEYED_TAG_LEN]);
    t
}

/// How a reply is sealed: in the format its request was authenticated in.
#[derive(Clone, Copy)]
enum Seal {
    /// Signed with this machine's key over the request's nonce.
    Signed([u8; ninep_abi::NP_NONCE_LEN]),
    /// Tagged under the session's `k_s2c` over the request's `seq`.
    Keyed(u64),
}

/// Log why a connection is being closed without a reply, and say to close it.
/// Its own cold frame, so that `log`'s console buffers (552 bytes out, 768
/// back) are never inlined into `handle_9p`'s host frame, which the whole
/// dispatch runs under: inlined into the first keyed dispatch, they made
/// every keyed verb 1.5 KB deeper, found in the disassembly after two wrong
/// guesses (step 6).
#[cold]
#[inline(never)]
fn close_keyed(why: &[u8]) -> bool {
    log(why);
    true
}

/// Verify one keyed request against the session and spend its `seq`: the
/// header's shape, then `seq`, then the tag, and only then is `seq` recorded.
/// Returns the `seq` and where the NP message ends, or the log line naming why
/// the connection closes.
///
/// The message is bounded by the frame's DECLARED length, not the segment's:
/// trailing bytes are not part of the request, and a declared length the
/// segment does not hold is a request split across segments. This export takes
/// ONE SEGMENT PER REQUEST and does not reassemble (`handle_conn_segment`), so
/// that closes the session here, where on a signed connection it drew an
/// `FS_ERR_AUTH` reply. Every request the in-tree client sends fits one
/// segment; a larger one is the pre-existing reassembly gap, not a new one
/// (review of step 6).
///
/// Every failure closes the connection with NO reply: a frame that is not
/// `AUTHNP04` (an `AUTHNP03` included: one connection, one format), a `seq`
/// that is not exactly one more than the last, a tag that does not verify. An
/// unauthenticated "auth failed" is what an attacker would forge to kill
/// sessions, and an authenticated one is impossible once we no longer know
/// who we are talking to, so the reason goes to the log and the peer sees the
/// connection end. The tag is compared with `ct_eq`, every byte and no early
/// exit; no test vector can tell an early exit apart, so that property is
/// checked by reading, here and in `ct_eq`. Its own frame, so the MAC's state
/// is gone before the dispatch runs.
#[inline(never)]
fn verify_keyed(k: &mut KeyedSession, request: &[u8]) -> Result<(u64, usize), &'static [u8]> {
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    let need = p + ninep_abi::NP_AUTH_HDR_KEYED;
    if request.len() < need || read_u64(request, p) != ninep_abi::NP_AUTH_MAGIC_KEYED {
        return Err(b"netd: 9p: keyed session: a frame that is not AUTHNP04; closing\r\n");
    }
    let end = p + u32::from_le_bytes([request[0], request[1], request[2], request[3]]) as usize;
    if end < need || end > request.len() {
        return Err(b"netd: 9p: keyed session: a frame whose length its segment does not hold; closing\r\n");
    }
    let request = &request[..end];
    let seq = read_u64(request, p + ninep_abi::NP_KEYED_SEQ_OFF);
    if Some(seq) != k.seq.checked_add(1) {
        return Err(b"netd: 9p: keyed session: seq out of order (a replay or an injection); closing\r\n");
    }
    let toff = p + ninep_abi::NP_KEYED_TAG_OFF;
    let expect = keyed_tag(&k.k_c2s, seq, &request[need..]);
    if !ed25519::ct_eq(&request[toff..toff + ninep_abi::NP_KEYED_TAG_LEN], &expect) {
        return Err(b"netd: 9p: keyed session: a request tag did not verify; closing\r\n");
    }
    k.seq = seq;
    Ok((seq, end))
}

/// Tag a framed keyed reply in place: `c.prefix[..n]` holds `[len][status]
/// [result]`, rewritten to `[len'][tag:32][status][result]` with
/// `tag = HMAC-SHA-512(k_s2c, seq ‖ status ‖ result)`, where `seq` is the
/// request's and is not sent again. Returns the new framed length.
///
/// NO ROOM is answered with a TAGGED `FS_ERR_AUTH`, not an untagged body and
/// not a bare status: every reply on a keyed session carries a tag, and an
/// untagged one would read to the client as an injection. Unreachable today by
/// the keyed margin pinned beside `EXPORT_CHUNK`. Its own frame, like
/// [`verify_keyed`].
#[inline(never)]
fn seal_keyed(c: &mut TcpConn, seq: u64, n: usize) -> usize {
    let tl = ninep_abi::NP_KEYED_TAG_LEN;
    let body_start = ninep_abi::NP_NET_LEN_PREFIX;
    let n = if n < body_start || n + tl > c.prefix.len() {
        frame_reply(&mut c.prefix, syscall_abi::FS_ERR_AUTH, &[])
    } else {
        n
    };
    let Some(k) = c.keyed.as_ref() else {
        return frame_reply(&mut c.prefix, syscall_abi::FS_ERR_AUTH, &[]); // unreachable
    };
    let tag = keyed_tag(&k.k_s2c, seq, &c.prefix[body_start..n]);
    c.prefix.copy_within(body_start..n, body_start + tl);
    c.prefix[body_start..body_start + tl].copy_from_slice(&tag);
    let new_body = n - body_start + tl;
    c.prefix[0..4].copy_from_slice(&(new_body as u32).to_le_bytes());
    body_start + new_body
}

/// Whether a refusal of `request` goes out as RAW TEXT (the `cpu` client reads
/// its reply as an output stream) rather than a framed status: it names
/// `NP_RUN`, and this is not a session. On a session NP_RUN is never served raw
/// (handle_9p routes it to the framed "no arm" answer), so its refusal must be
/// framed too - a raw line with no FIN behind it leaves the session out of
/// phase for every request after (review of #123). One function for both
/// refusal paths, which drifted from each other once already (review of #124).
///
/// Placed HERE rather than above `deny_9p`, where it first landed: inserting it
/// there left `deny_9p`'s own long doc block sitting on this function, which
/// sends no message at all, and `deny_9p` undocumented (review of #124).
fn raw_run(c: &TcpConn, request: &[u8]) -> bool {
    !c.session && matches!(np_offset(request),
        Some(voff) if request.len() >= voff + 8 && read_u64(request, voff) == ninep_abi::NP_RUN)
}

/// Log a 32-byte key as hex.
fn log_hex(key: &[u8; 32]) {
    let mut hex = [0u8; 64];
    clusterkeys::encode_key(key, &mut hex);
    log(&hex);
}

/// How many well-formed peers an authorized file lists.
fn count_peers(authorized: &[u8]) -> usize {
    let mut n = 0;
    for line in authorized.split(|&c| c == b'\n') {
        if clusterkeys::parse_line(line).is_some() {
            n += 1;
        }
    }
    n
}

/// Verify a framed export request and return the bare NP message on success
/// (see `ninep_abi`'s auth-frame constants).
///
/// The framed request is `[len:4][magic:8][nonce:16][name:32][pubkey:32]
/// [sig:64][NP message]`, signed over `domain-tag ‖ nonce ‖ name ‖ message`.
/// Returns `None` (refuse) when the frame is too short, the magic is not this
/// format, the offered public key is not one this machine authorizes, or the
/// signature does not verify. On success also returns a copy of the request
/// nonce, which the reply is signed against (reply-auth, mutual authentication
/// - see `seal_reply`), and the requesting user's name.
fn authenticate<'a>(
    auth: &Auth,
    request: &'a [u8],
) -> Option<Authenticated<'a>> {
    let p = ninep_abi::NP_NET_LEN_PREFIX; // 4
    if request.len() < p + 8 {
        return None;
    }
    // ONE FORMAT. The magic is still checked as a discriminator rather than
    // assumed, because a frame that is not this format must be REFUSED and not
    // misparsed - the header sizes differ, so reading a MAC'd frame as a signed
    // one would take the signature's first bytes for a public key.
    //
    // The MAC'd format (AUTHNP02) was accepted here until the flag day, guarded
    // by an explicit "do we hold the shared key" check. That check existed
    // because HMAC WITH A ZERO-LENGTH KEY IS A VALID HMAC: without it an
    // unconfigured export would have accepted requests computed under the empty
    // key, which every attacker also has. Deleting the format deletes the trap
    // with it - there is no longer a verification that succeeds by default.
    //
    // TWO SIGNED FORMATS since user-keys step 7: `AUTHNP03`, and `AUTHNP05`,
    // which carries a credential block. Each is verified under its OWN tag
    // (`request_sig_domain`), so neither can be relabelled as the other.
    let tag = ninep_abi::request_sig_domain(read_u64(request, p))?;
    authenticate_signed(auth, request, tag)
}

/// What an authenticated request carries: the bare NP message, the request
/// nonce the reply is signed against, the claimed user's name (NUL-padded),
/// whether the signing peer is trusted with root (its `authorized` line's
/// `root` flag), the signing machine's key, and the credential. All of it is
/// [`admit`]'s input, and nothing else decides who the request runs as.
struct Authenticated<'a> {
    msg: &'a [u8],
    nonce: [u8; ninep_abi::NP_NONCE_LEN],
    name: [u8; ninep_abi::NP_NAME_LEN],
    peer_root: bool,
    caller_key: [u8; ninep_abi::NP_PUBKEY_LEN],
    cred: Cred<'a>,
}

/// An authenticated request's credential, read by the block's rules
/// (ninep-abi, "User credentials") only once the machine signature over it has
/// verified.
enum Cred<'a> {
    /// An `AUTHNP03` request: none.
    None,
    /// A kind-1 user signature, its length already checked.
    UserSig(&'a [u8; ninep_abi::NP_CRED_USER_SIG_LEN]),
    /// A block that is truncated, of a kind this tree does not know, or of a
    /// known kind with the wrong length: the request is REFUSED, and an
    /// unknown kind is never skipped.
    Bad,
}

/// Where the NP message starts in a framed request, by format.
///
/// The two denial paths peek at the verb to choose a reply shape, and both used
/// the MAC'd header size unconditionally - so for a signed frame they read the
/// first eight bytes of the Ed25519 SIGNATURE as the verb. `is_run` was
/// therefore never true for a signed `cpu` request, and the caller got a binary
/// framed reply where the code exists to give it a readable line. One function
/// now, so the denial paths cannot drift from `authenticate` again.
fn np_offset(request: &[u8]) -> Option<usize> {
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    if request.len() >= p + 8 && read_u64(request, p) == ninep_abi::NP_AUTH_MAGIC_SIGNED {
        Some(p + ninep_abi::NP_AUTH_HDR_SIGNED)
    } else if request.len() >= p + 8 && read_u64(request, p) == ninep_abi::NP_AUTH_MAGIC_USER {
        // Past the credential block by its OWN `clen`, not by `credentialed`:
        // that reader refuses an unknown kind or a wrong length, which are
        // exactly the requests refused `Refused::Credential`, and a `cpu`
        // caller must get that refusal as text. Only a peek for the reply's
        // shape; nothing is dispatched on it. A block whose header or bytes
        // run past the request has no verb.
        let at = p + ninep_abi::NP_AUTH_CRED_OFF;
        let hdr = request.get(at..at + ninep_abi::NP_CRED_HDR_LEN)?;
        let clen = u16::from_le_bytes([hdr[2], hdr[3]]) as usize;
        let off = at + ninep_abi::NP_CRED_HDR_LEN + clen;
        // Within the DECLARED frame, as `authenticate_signed` cuts it, so the
        // peek never reads a verb from bytes past the request.
        let declared = u32::from_le_bytes([request[0], request[1], request[2], request[3]]) as usize;
        (off + 8 <= request.len().min(p.saturating_add(declared))).then_some(off)
    } else {
        // NOT a guess. With the MAC'd format gone there is one header layout,
        // and a frame that is not it has no verb at any offset we know - so this
        // says so rather than returning the old MAC header size and reading
        // whatever bytes live there as a verb. The callers use it only to decide
        // whether a denial should read as text (a `cpu` run) or as a framed
        // reply, and "unknown" correctly means the framed one.
        None
    }
}

/// Verify a **signed** framed request: the per-machine-keypair format.
///
/// Three things must hold, in this order, and the order is the design:
///
/// 1. The frame is long enough to hold the header it claims.
/// 2. The offered public key is one this machine **authorizes**. Checked BEFORE
///    any signature verification - an unknown key is refused without spending a
///    scalar multiplication on it, and more importantly the question "is this
///    key allowed here" is separate from "does this signature check out". A
///    valid signature by a key nobody authorized is exactly as unwelcome as an
///    invalid one.
/// 3. The signature verifies over `SIG_DOMAIN_REQUEST ‖ nonce ‖ name ‖ message`.
///
/// Returns the bare NP message, the nonce (which the reply is signed against, so
/// the two are bound to one transaction), the claimed user name, and whether
/// the signing peer's `authorized` line carries the `root` flag.
fn authenticate_signed<'a>(
    auth: &Auth,
    request: &'a [u8],
    tag: &[u8],
) -> Option<Authenticated<'a>> {
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    let need = p + ninep_abi::NP_AUTH_HDR_SIGNED;
    if request.len() < need {
        return None;
    }
    let credentialed = read_u64(request, p) == ninep_abi::NP_AUTH_MAGIC_USER;
    // An AUTHNP05 frame is cut to its DECLARED length before anything is
    // signed or hashed over (the step 5 review): bytes past it are not part of
    // the request, and the credential's message hash must cover exactly what
    // the machine signature does. A declared length past the bytes received
    // is refused.
    let end = if credentialed {
        let declared = u32::from_le_bytes([request[0], request[1], request[2], request[3]]) as usize;
        let end = p.checked_add(declared)?;
        if end > request.len() || end < need {
            return None;
        }
        end
    } else {
        request.len()
    };
    let noff = p + ninep_abi::NP_AUTH_NONCE_OFF;
    let woff = p + ninep_abi::NP_AUTH_NAME_OFF;
    let koff = p + ninep_abi::NP_AUTH_PUBKEY_OFF;
    let soff = p + ninep_abi::NP_AUTH_SIG_OFF;

    let mut offered = [0u8; ninep_abi::NP_PUBKEY_LEN];
    offered.copy_from_slice(&request[koff..koff + ninep_abi::NP_PUBKEY_LEN]);

    // Is this key allowed here at all? An unknown key never reaches the verifier.
    //
    // ONE FIELD OF THE MATCHED PEER IS KEPT: its `root` flag, which decides
    // whether this peer may claim a user resolving to uid 0 or gid 0 (root
    // squash, Decision 6 of docs/roadmap/roadmap-user-keys.md; `map_user`
    // applies it). The rest is DELIBERATELY DISCARDED, and that is worth stating
    // because a lookup whose result is thrown away reads like a mistake. Two
    // reasons, both design:
    //
    //  - The peer's `name` is the MACHINE's name; the `name` in this frame is
    //    the requesting USER's. They are different namespaces, and the machine
    //    name is not consulted by anything downstream - `map_user` resolves the
    //    user through this machine's own /etc/passwd.
    //  - The peer's `ip` is not checked against this connection's source
    //    address either. Inbound authorizes BY KEY, outbound BY ADDRESS (see
    //    docs/roadmap/roadmap-cluster-keys.md, decision 3): an exporter is offered a key
    //    and need only decide whether it is allowed, so pinning the address as
    //    well would refuse an authorized machine that dialled from a second
    //    interface without making any forgery harder - the key is the claim.
    let peer_root = clusterkeys::find_by_key(auth.authorized(), &offered)?.root;

    // Everything after `sig`: the NP message for AUTHNP03; the credential
    // block and then the message for AUTHNP05, the block inside the signature.
    let np = &request[need..end];
    // The signed bytes, after the domain tag: nonce ‖ name ‖ message. Built
    // into one buffer because
    // the signature is over a concatenation the frame does not store adjacently
    // - the prefix and the message are separated by the key and signature.
    // Domain-separated: the signed input is TAG ‖ nonce ‖ name, so a signature
    // made as a REPLY cannot be replayed as a request.
    let mut prefix = [0u8; ninep_abi::SIG_DOMAIN_MAX + ninep_abi::NP_SIG_PREFIX_LEN];
    prefix[..tag.len()].copy_from_slice(tag);
    prefix[tag.len()..tag.len() + ninep_abi::NP_SIG_PREFIX_LEN]
        .copy_from_slice(&request[noff..noff + ninep_abi::NP_SIG_PREFIX_LEN]);
    let prefix = &prefix[..tag.len() + ninep_abi::NP_SIG_PREFIX_LEN];

    let mut sig = [0u8; ninep_abi::NP_SIG_LEN];
    sig.copy_from_slice(&request[soff..soff + ninep_abi::NP_SIG_LEN]);

    // The crate verifies over `prefix ‖ message` without joining them, so netd
    // does not carry a second buffer the size of the largest message on the
    // frame of its most stack-constrained server.
    if !ed25519::verify_prefixed(&offered, prefix, np, &sig) {
        return None;
    }

    let mut nonce = [0u8; ninep_abi::NP_NONCE_LEN];
    nonce.copy_from_slice(&request[noff..noff + ninep_abi::NP_NONCE_LEN]);
    let mut name = [0u8; ninep_abi::NP_NAME_LEN];
    name.copy_from_slice(&request[woff..woff + ninep_abi::NP_NAME_LEN]);
    // The block is read only now, under a signature that verified: ninep-abi's
    // `credentialed`, the one reader, on the frame cut to its declared length.
    let (msg, cred) = if !credentialed {
        (np, Cred::None)
    } else {
        match ninep_abi::credentialed(&request[..end]) {
            Ok(c) => match <&[u8; ninep_abi::NP_CRED_USER_SIG_LEN]>::try_from(c.credential) {
                Ok(sig) if c.kind == ninep_abi::NP_CRED_KIND_USER_SIG => (c.message, Cred::UserSig(sig)),
                _ => (c.message, Cred::Bad),
            },
            // The message is unknown when the block is unreadable; nothing is
            // dispatched for a Bad credential, so an empty one stands in.
            Err(_) => (&request[end..end], Cred::Bad),
        }
    };
    Some(Authenticated { msg, nonce, name, peer_root, caller_key: offered, cred })
}

/// Seal a framed export reply: reply-auth, i.e. mutual authentication.
///
/// `c.prefix[..n]` holds the finished framed reply `[len:4][status:8][result…]`;
/// rewrite it to `[len':4][sig:64][status:8][result…]`, signed over
/// `request_nonce ‖ body`. Binding to the request's nonce proves the exporter
/// holds the private key AND ties this reply to THAT request, so a captured
/// reply cannot be replayed against another. Returns the new framed length.
///
/// (The `cpu`-run output *stream* is not framed and stays reply-unauthenticated:
/// the harder streaming case, still deferred.)
///
/// Took a `signed: bool` until the flag day, because the reply format followed
/// whichever format the request used. With one format there is nothing to
/// follow.
fn seal_reply(c: &mut TcpConn, auth: &Auth, nonce: &[u8], n: usize) -> usize {
    match auth.signing.as_ref() {
        Some(id) => seal_reply_signed(c, &id.key, nonce, n),
        // Unreachable in practice: `accepts_signed` requires a signing key, so
        // a request that authenticated implies one exists. Left as a refusal
        // rather than an `expect` because an unsealed reply must never go out -
        // returning `n` here would send the BODY unauthenticated.
        None => refuse_reply(c),
    }
}

/// Stage a bare `FS_ERR_AUTH` in place of a reply this machine cannot sign.
///
/// A STATUS-ONLY FRAME, DELIBERATELY, and it is not the same thing as sending
/// nothing. Both arms of [`seal_reply`] used to return `0`, which leaves
/// `prefix_len` at zero, and `pump_send` then closes the connection with a bare
/// FIN carrying no payload. The client's `handle_rmount` rejects that on LENGTH
/// (`got < NP_NET_LEN_PREFIX + 8`) and reports `NO_FS`, so the shell prints "no
/// filesystem" - the message an unreachable peer gives - about a machine that is
/// up, listening, and simply unable to sign. `np9p_client.py` raises an
/// unhandled `RuntimeError` on the same reply.
///
/// Twelve bytes (`[len][status]`) instead: too short to carry a signature, which
/// is exactly what the client's next check tests, so it maps to `FS_ERR_AUTH`
/// and the operator is sent to the keys rather than to the network. This is the
/// same unsealed shape [`deny_9p`] already stages - a refusal carries no data
/// to authenticate, and an attacker who could forge it could equally drop the
/// connection.
fn refuse_reply(c: &mut TcpConn) -> usize {
    frame_reply(&mut c.prefix, syscall_abi::FS_ERR_AUTH, &[])
}

/// Sign a framed export reply with this machine's private key - the reply half
/// of the mutual authentication [`seal_reply`] dispatches to.
///
/// `[len][sig:64][status][result]`, signed over `request_nonce ‖ body`. Binding
/// to the request's nonce is what ties this reply to *that* request, so a
/// captured reply cannot be replayed against a different one - the same property
/// the MAC had, carried over unchanged.
fn seal_reply_signed(
    c: &mut TcpConn,
    key: &ed25519::SigningKey,
    nonce: &[u8],
    n: usize,
) -> usize {
    let sl = ninep_abi::NP_SIG_LEN; // 64
    let body_start = ninep_abi::NP_NET_LEN_PREFIX;
    if n < body_start || n + sl > c.prefix.len() {
        // NO ROOM: refuse, exactly as [`seal_reply`]'s keyless arm does.
        //
        // Returning `n` here - which it did until this was caught - stages the
        // body with no signature over it, and `handle_9p` then transmits it: an
        // authenticated request answered by an unauthenticated reply, which is
        // the one thing reply-signing exists to prevent. The caller sees
        // `FS_ERR_AUTH`, so the symptom is "authentication failed on large
        // reads" between two machines that are correctly keyed.
        //
        // Unreachable today, but only by a margin nothing asserts: `PREFIX_MAX`
        // is 2048 and the largest `build_9p_reply` is 12 + `EXPORT_CHUNK`
        // (1400) = 1412, leaving 572 bytes spare after the signature. Raising
        // `EXPORT_CHUNK` past 1972, shrinking `PREFIX_MAX`, or adding a verb
        // with a bigger reply would each reach it - so the margin is pinned by
        // a compile-time assertion beside `EXPORT_CHUNK` rather than left to
        // arithmetic nobody re-does.
        return refuse_reply(c);
    }
    let body_len = n - body_start;
    // Signed over nonce ‖ body via the two-part entry point, so the
    // concatenation is never built on this server's stack.
    let mut pfx = [0u8; ninep_abi::SIG_DOMAIN_MAX + ninep_abi::NP_NONCE_LEN];
    let tag = ninep_abi::SIG_DOMAIN_REPLY;
    pfx[..tag.len()].copy_from_slice(tag);
    pfx[tag.len()..tag.len() + nonce.len()].copy_from_slice(nonce);
    let sig = ed25519::sign_prefixed(key, &pfx[..tag.len() + nonce.len()], &c.prefix[body_start..n]);
    c.prefix.copy_within(body_start..n, body_start + sl);
    c.prefix[body_start..body_start + sl].copy_from_slice(&sig);
    let new_body = sl + body_len;
    c.prefix[0..4].copy_from_slice(&(new_body as u32).to_le_bytes());
    body_start + new_body
}

/// Stage an auth-denied response on the export connection.
///
/// For a remote-run (`cpu`) client - which reads the reply as a raw output
/// stream - a human-readable denial line prints on the caller's screen; for an
/// fs client (a remote mount) a framed `FS_ERR_AUTH` reply is staged, which the
/// shell surfaces as "authentication failed". The verb peek is only used to pick
/// the reply *format* (untrusted, but harmless either way).
///
/// ONE REFUSAL FOR EVERY PRE-AUTHENTICATION REASON, and the wording is the
/// security property, not a nicety. There used to be a second function,
/// `deny_no_identity`, for the case where THIS machine has no keypair or no
/// authorized peers; it staged the same `FS_ERR_AUTH` on the wire and differed
/// only in the text it printed to a `cpu` caller - "the remote machine cannot
/// serve signed requests (no identity of its own, or no authorized peers)".
///
/// That text answered a question the asker had not authenticated to ask. The
/// gate reaching it runs BEFORE `authenticate`, on nothing more than a magic
/// number, so anyone who could reach port 564 could send eight bytes and learn
/// whether a machine was configured - fingerprinting every node in a cluster
/// while holding no key at all. The caller's own gate says the rule it broke:
/// the diagnostic "is emitted at boot instead, where the machine says its own
/// state without anyone else being able to ask".
///
/// So the message names no machine's state. It points at the configuration both
/// ends share, which is where the answer is either way, and the node that is
/// actually misconfigured has already said so on its own console at boot.
fn deny_9p(c: &mut TcpConn, request: &[u8]) {
    let is_run = raw_run(c, request);
    c.file = false;
    c.prefix_off = 0;
    c.cpu_child = CPU_NONE;
    if is_run {
        let m: &[u8] =
            b"cpu: authentication failed (check /etc/cluster/id and authorized on both machines)\r\n";
        let n = m.len().min(c.prefix.len());
        c.prefix[..n].copy_from_slice(&m[..n]);
        c.prefix_len = n;
    } else {
        c.prefix_len = frame_reply(&mut c.prefix, syscall_abi::FS_ERR_AUTH, &[]);
    }
}

/// Refuse a request whose signature verified but whose claimed *user* this
/// machine will not act as: one it has never heard of, or one resolving to
/// uid 0 or gid 0 from a peer not trusted with root. Distinct from [`deny_9p`]
/// only in what it says: `FS_ERR_AUTH` on the wire for both (one refusal code,
/// so a client needs no new case), an accurate line for the `cpu` caller, who
/// reads the reply as raw output.
fn deny_claim(c: &mut TcpConn, request: &[u8], cause: Refused, auth: &Auth, nonce: &[u8]) {
    let is_run = raw_run(c, request);
    c.file = false;
    c.prefix_off = 0;
    c.cpu_child = CPU_NONE;
    // MATCHED, NOT COMPARED. This was `cause == LineScan::Unreadable`, so when
    // the scan gained a third answer the new one silently took the "no such
    // account" branch - telling a correctly-named caller it is a stranger
    // because THIS machine has no account database. A match makes a future
    // fourth state a compile error instead.
    if is_run {
        let m: &[u8] = match cause {
            Refused::Scan(LineScan::Unreadable) => b"cpu: this host cannot read its account database right now\r\n",
            Refused::Scan(LineScan::NoDatabase) => b"cpu: this host has no readable account database\r\n",
            Refused::Scan(LineScan::NotFound | LineScan::Found) => {
                b"cpu: no account of that name on this host (the signature was accepted)\r\n"
            }
            Refused::RootSquash => {
                b"cpu: this host does not trust yours with root (no `root` flag on its authorized line)\r\n"
            }
            Refused::Credential => b"cpu: the request's credential cannot be read (truncated, or a kind this host does not know)\r\n",
            Refused::NoCredential => {
                b"cpu: that user is registered on this host and the request carries no credential\r\n"
            }
            Refused::BadCredential => b"cpu: that user's credential does not verify on this host\r\n",
            Refused::Registry => {
                b"cpu: this host's /etc/cluster/users cannot be read for that user (a broken line, or not read whole)\r\n"
            }
            Refused::RegistryUnreadable => b"cpu: this host cannot read its /etc/cluster/users right now (try again)\r\n",
        };
        let n = m.len().min(c.prefix.len());
        c.prefix[..n].copy_from_slice(&m[..n]);
        c.prefix_len = n;
    } else {
        // NO_FS only for the transient case: the shell surfaces it as "no
        // filesystem", which is true AND worth retrying. A missing database is
        // not worth retrying, and a real stranger is neither.
        let status = match cause {
            Refused::Scan(LineScan::Unreadable) | Refused::RegistryUnreadable => syscall_abi::NO_FS,
            Refused::Scan(LineScan::NoDatabase) => syscall_abi::FS_ERR_NOT_FOUND,
            Refused::Scan(LineScan::NotFound | LineScan::Found)
            | Refused::RootSquash
            | Refused::Credential
            | Refused::NoCredential
            | Refused::BadCredential
            | Refused::Registry => syscall_abi::FS_ERR_AUTH,
        };
        // SEALED, or the three statuses above are a distinction no client can
        // observe. An unsealed refusal is 12 bytes - `[len][status]` - and every
        // client checks the length before the status, precisely because an
        // unsigned reply must not be trusted; the Rust one returns a hard-coded
        // FS_ERR_AUTH and `np9p_client.py` documents doing the same. So a
        // transient failure on the exporter arrived as "authentication failed"
        // and sent the operator to the keys.
        //
        // Signing it is possible HERE and not on the pre-auth paths: this peer
        // has already proved it holds an authorized private key, which means
        // `accepts_signed()` was true, which means we hold one too. An
        // authenticated request gets an authenticated answer, refusal included.
        let n = frame_reply(&mut c.prefix, status, &[]);
        c.prefix_len = seal_reply(c, auth, nonce, n);
    }
}

/// Frame **and sign** an NP message for an outbound export request - the
/// client-side counterpart of [`authenticate`].
///
/// Writes the one format, `[len][magic][nonce][name][pubkey][sig][np]`, and
/// returns the total framed length (or `0` if this machine has no signing
/// identity, or `out` is too small) **and the nonce it used** - the client
/// verifies the reply's SIGNATURE against that same nonce (reply-auth). The
/// nonce is a fresh, non-repeating value: the `MONOTONIC_US` clock plus our
/// packed IP. It took an `auth` rather than a key because it once had two
/// formats to choose between; it keeps it for [`Auth::can_send`].
fn frame_signed(
    auth: &Auth,
    who: &[u8; ninep_abi::NP_NAME_LEN],
    cred: Option<UserCred>,
    np: &[u8],
    out: &mut [u8],
) -> (usize, [u8; ninep_abi::NP_NONCE_LEN]) {
    if NP_SIGNED_NP_OFF + np.len() > out.len() {
        return (0, [0u8; ninep_abi::NP_NONCE_LEN]);
    }
    out[NP_SIGNED_NP_OFF..NP_SIGNED_NP_OFF + np.len()].copy_from_slice(np);
    frame_signed_in_place(auth, who, cred, np.len(), out)
}

/// A user credential for an outbound request (user-keys step 8): the seed
/// `login` handed over for the caller's uid, and the key of the export the
/// request is for, which is the key its reply is checked against
/// (`Parked::expect_key`, resolved from the address dialled). Built only by
/// [`user_cred`], so no request carries a credential for a uid but its own.
#[derive(Clone, Copy)]
struct UserCred<'a> {
    seed: &'a [u8; 32],
    export: &'a [u8; clusterkeys::KEY_LEN],
}

/// The credential a parked request carries: the key held for the uid
/// captured at its park, if one is held, bound to its export. None for a
/// caller with no key held (it sends `AUTHNP03`, as before step 8), and for a
/// run to an address no `authorized` line names, whose export key is unknown
/// (all zeros: `park_run`'s "no anchor").
fn user_cred<'a>(held: &'a held::Held, standing: &heldkeys::Standing, export: &'a [u8; clusterkeys::KEY_LEN]) -> Option<UserCred<'a>> {
    held.seed_of(standing).map(|seed| UserCred { seed, export })
}

/// Whether an export's key is known: all zeros is `park_run`'s "no anchor",
/// an address no `authorized` line names, and nothing binds a credential to it.
fn anchored(export: &[u8; clusterkeys::KEY_LEN]) -> bool {
    *export != [0u8; clusterkeys::KEY_LEN]
}

/// Bytes a kind-1 credential block adds to a signed frame: its header and
/// the user's signature.
const CRED_BLOCK_LEN: usize = ninep_abi::NP_CRED_HDR_LEN + ninep_abi::NP_CRED_USER_SIG_LEN;

/// [`frame_signed`] for an NP message already in place at `NP_SIGNED_NP_OFF`
/// of `out`, `np_len` bytes long: what a parked request is (`Parked::raw`).
/// With a credential the message moves `CRED_BLOCK_LEN` further on, and the
/// frame is `AUTHNP05`.
fn frame_signed_in_place(
    auth: &Auth,
    who: &[u8; ninep_abi::NP_NAME_LEN],
    cred: Option<UserCred>,
    np_len: usize,
    out: &mut [u8],
) -> (usize, [u8; ninep_abi::NP_NONCE_LEN]) {
    let zero_nonce = [0u8; ninep_abi::NP_NONCE_LEN];
    // Refuse only when this machine can authenticate an outbound request by
    // NEITHER route. It used to refuse whenever the shared key was absent, which
    // by step 8 meant a machine that could sign perfectly well was refused
    // because of a secret its signature does not use.
    //
    // The gate itself stays, and for the original reason: a request cannot be
    // taken back. A node that sends something the exporter ACCEPTS AND EXECUTES
    // - NP_WRITE, NP_MKDIR, NP_RM all land - and only then discovers it cannot
    // authenticate the exchange tells the user "authentication failed" about a
    // write that happened. Refusing before the send is the only honest answer.
    if !auth.can_send() {
        return (0, zero_nonce);
    }
    // ONE FORMAT: sign, or refuse. Until the flag day this fell back to a
    // shared-key MAC when the machine had no identity of its own, which is what
    // kept a keyless node working through the migration. There is nothing to
    // fall back to now, and a request this machine cannot authenticate must not
    // be sent at all - see the gate above.
    match auth.signing.as_ref() {
        Some(id) => frame_signed_ed25519(&id.key, who, cred, np_len, out),
        None => (0, zero_nonce),
    }
}

/// Frame and **sign** an outbound export request with this machine's private
/// key - the mirror of [`authenticate_signed`].
///
/// Writes `[len][magic][nonce][name][pubkey][sig]` around the `np_len` bytes
/// of NP message already at `NP_SIGNED_NP_OFF`, and returns the framed length
/// and the nonce. The nonce is what binds the two halves of the exchange:
/// the exporter signs its reply over that same value, so a captured reply cannot
/// be replayed against a different request.
///
/// With `cred` the frame is `AUTHNP05` (user-keys step 8): the message moves
/// up by `CRED_BLOCK_LEN`, the credential block goes where it was, and the
/// machine signature covers the block and the message under `AUTHNP05`'s own
/// tag. The tag is ninep-abi's `request_sig_domain` of the magic written, for
/// both formats, so this site cannot sign a credentialed frame under the old
/// tag.
fn frame_signed_ed25519(
    key: &ed25519::SigningKey,
    who: &[u8; ninep_abi::NP_NAME_LEN],
    cred: Option<UserCred>,
    np_len: usize,
    out: &mut [u8],
) -> (usize, [u8; ninep_abi::NP_NONCE_LEN]) {
    let zero_nonce = [0u8; ninep_abi::NP_NONCE_LEN];
    let p = ninep_abi::NP_NET_LEN_PREFIX;
    let block = if cred.is_some() { CRED_BLOCK_LEN } else { 0 };
    let body = ninep_abi::NP_AUTH_HDR_SIGNED + block + np_len;
    let total = p + body;
    if total > out.len() || np_len > ninep_abi::NP_NET_MAX {
        return (0, zero_nonce);
    }
    let magic = if cred.is_some() { ninep_abi::NP_AUTH_MAGIC_USER } else { ninep_abi::NP_AUTH_MAGIC_SIGNED };
    let Some(tag) = ninep_abi::request_sig_domain(magic) else {
        return (0, zero_nonce);
    };
    if block != 0 {
        out.copy_within(NP_SIGNED_NP_OFF..NP_SIGNED_NP_OFF + np_len, NP_SIGNED_NP_OFF + block);
    }
    // Fresh nonce: [monotonic_us:8][our_ip_packed:8], as the MAC'd path uses.
    // Only freshness is required of it, not secrecy - and with a signature the
    // nonce is no longer what stops a forgery, only what ties a reply to its
    // request.
    let us = syscall(syscall_abi::MONOTONIC_US, 0);
    // With no address nothing is sent: a request needs a way back.
    let Some(ip) = our_ip() else {
        return (0, zero_nonce);
    };
    let ipp = (ip[0] as u64) | ((ip[1] as u64) << 8) | ((ip[2] as u64) << 16) | ((ip[3] as u64) << 24);
    let mut nonce = [0u8; ninep_abi::NP_NONCE_LEN];
    nonce[0..8].copy_from_slice(&us.to_le_bytes());
    nonce[8..16].copy_from_slice(&ipp.to_le_bytes());

    out[0..4].copy_from_slice(&(body as u32).to_le_bytes());
    out[p..p + 8].copy_from_slice(&magic.to_le_bytes());
    let noff = p + ninep_abi::NP_AUTH_NONCE_OFF;
    out[noff..noff + ninep_abi::NP_NONCE_LEN].copy_from_slice(&nonce);
    let woff = p + ninep_abi::NP_AUTH_NAME_OFF;
    out[woff..woff + ninep_abi::NP_NAME_LEN].copy_from_slice(who);
    let public = key.public();
    let koff = p + ninep_abi::NP_AUTH_PUBKEY_OFF;
    out[koff..koff + ninep_abi::NP_PUBKEY_LEN].copy_from_slice(&public);
    if let Some(cred) = cred {
        // The user's signature first: the machine's covers the block.
        let at = NP_SIGNED_NP_OFF + block;
        let sig = user_sign(cred, &nonce, who, &public, &out[at..at + np_len]);
        let b = NP_SIGNED_NP_OFF;
        out[b..b + 2].copy_from_slice(&ninep_abi::NP_CRED_KIND_USER_SIG.to_le_bytes());
        out[b + 2..b + 4].copy_from_slice(&(ninep_abi::NP_CRED_USER_SIG_LEN as u16).to_le_bytes());
        out[b + ninep_abi::NP_CRED_HDR_LEN..b + block].copy_from_slice(&sig);
    }
    // The NP message (and any credential block before it) is in place; the
    // header is written around it.
    let (head, rest) = out.split_at_mut(NP_SIGNED_NP_OFF);
    let np = &rest[..block + np_len];

    // Signed over the tag ‖ nonce ‖ name ‖ every byte after `sig` (for
    // AUTHNP03 the message, for AUTHNP05 the block and the message) - the
    // same bytes the retired MAC covered, after the tag - and via the two-part
    // entry point, so the concatenation is never built in memory.
    let mut prefix = [0u8; ninep_abi::SIG_DOMAIN_MAX + ninep_abi::NP_SIG_PREFIX_LEN];
    prefix[..tag.len()].copy_from_slice(tag);
    prefix[tag.len()..tag.len() + ninep_abi::NP_NONCE_LEN].copy_from_slice(&nonce);
    prefix[tag.len() + ninep_abi::NP_NONCE_LEN..tag.len() + ninep_abi::NP_SIG_PREFIX_LEN]
        .copy_from_slice(who);
    let sig = ed25519::sign_prefixed(key, &prefix[..tag.len() + ninep_abi::NP_SIG_PREFIX_LEN], np);
    let soff = p + ninep_abi::NP_AUTH_SIG_OFF;
    head[soff..soff + ninep_abi::NP_SIG_LEN].copy_from_slice(&sig);
    (total, nonce)
}

/// A kind-1 credential: the user's signature, with the seed held for the
/// caller's uid, over ninep-abi's `user_sig_input` (the nonce, the name and
/// this machine's key from the header, the export's key, and the SHA-512 of
/// the NP message). Its own frame, so the second signature and the hash are
/// not stacked on the machine signature's in `frame_signed_ed25519`.
///
/// THE STACK IS SCRUBBED after the signature. `ed25519::sign` expands the seed
/// into the secret scalar and the nonce prefix, each as good as the user's key,
/// and they pass through its SHA-512 state, the nonce and the field arithmetic
/// on frames below this one, none of which wipes. `heldkeys` wipes the seed when
/// its entry goes; without this the expansion of it would stay in `netd`'s
/// memory after the logout, until something happened to overwrite it (high
/// review of step 8). The two calls below start at the same stack pointer, so
/// `scrub_stack`'s array lies over the frames `user_sign_inner` used.
#[inline(never)]
fn user_sign(
    cred: UserCred,
    nonce: &[u8; ninep_abi::NP_NONCE_LEN],
    who: &[u8; ninep_abi::NP_NAME_LEN],
    public: &[u8; ninep_abi::NP_PUBKEY_LEN],
    np: &[u8],
) -> [u8; ninep_abi::NP_CRED_USER_SIG_LEN] {
    let sig = user_sign_inner(cred, nonce, who, public, np);
    scrub_stack();
    sig
}

#[inline(never)]
fn user_sign_inner(
    cred: UserCred,
    nonce: &[u8; ninep_abi::NP_NONCE_LEN],
    who: &[u8; ninep_abi::NP_NAME_LEN],
    public: &[u8; ninep_abi::NP_PUBKEY_LEN],
    np: &[u8],
) -> [u8; ninep_abi::NP_CRED_USER_SIG_LEN] {
    let hash = ed25519::sha512(np);
    let input = ninep_abi::user_sig_input(nonce, who, public, cred.export, &hash);
    ed25519::sign(cred.seed, &input)
}

/// Bytes `scrub_stack` zeroes below its caller: past the deepest chain under
/// `ed25519::sign`, about 3.5 KB measured by frame size on this build
/// (`sign`, `sign_two_part`, SHA-512's `compress`, the curve's `mul`, `add`
/// and `double`). Affordable because it runs where every signature runs, at
/// the top of `serve` (`service_remotes`), far above the deepest chain: by
/// `make check-stack-chains` the chains through here leave over 40 KB since
/// 2026-11-11, where the deepest chain's headroom was once 2.7 KB.
const SCRUB_BYTES: usize = 6144;

/// Zero the `SCRUB_BYTES` of stack below the caller's frame. VOLATILE, so the
/// stores to an array nothing reads afterwards are not removed as dead.
#[inline(never)]
fn scrub_stack() {
    let mut area = [0u64; SCRUB_BYTES / 8];
    for w in area.iter_mut() {
        // SAFETY: a word of a local array.
        unsafe { core::ptr::write_volatile(w, 0) };
    }
    core::hint::black_box(&area);
}

/// Serve a remote-run request (cluster Phase 4a - the Plan 9 `cpu` model): spawn
/// the named `/bin` command on *this* machine with its stdout piped back to us,
/// and set the connection to capture it. The command's output accumulates into
/// `c.prefix` as it runs (see the cpu-child routing in `drain_client_messages`);
/// its end-of-stream reaps it and releases the connection to stream the output
/// then FIN. On a spawn failure the connection streams an error line immediately.
fn handle_cpu_run(c: &mut TcpConn, msg: &[u8], auth: &Auth, who: Proxy) {
    c.file = false;
    c.prefix_off = 0;
    c.prefix_len = 0;
    c.cpu_child = CPU_NONE;
    // The no-exec lever (the export-hardening phase): a machine may authenticate
    // remote *mounts* while refusing remote code execution. Reject NP_RUN here -
    // after auth, so an unauthenticated peer can't even probe it - streaming a
    // denial line (the cpu client reads the reply as raw output).
    if auth.noexec {
        let m: &[u8] = b"cpu: remote execution disabled on this host (no-exec)\r\n";
        let n = m.len().min(c.prefix.len());
        c.prefix[..n].copy_from_slice(&m[..n]);
        c.prefix_len = n;
        return;
    }
    let msg_hdr = ninep_abi::NP_REQ_PAYLOAD as usize; // 48
    // a0 (command-line length) at msg offset 16; a1/a2 = the caller's endpoint
    // (ip, port) for the namespace import (cluster Phase 4b).
    let cmdlen = if msg.len() >= 24 { read_u64(msg, 16) as usize } else { 0 };
    let caller_ip_packed = if msg.len() >= 32 { read_u64(msg, 24) } else { 0 };
    let caller_port = if msg.len() >= 40 { read_u64(msg, 32) as u16 } else { 0 };
    let pstart = msg_hdr;
    let cmdline: &[u8] = if msg.len() > pstart {
        &msg[pstart..(pstart + cmdlen).min(msg.len())]
    } else {
        &[]
    };
    // Import the caller's namespace (cluster Phase 4b): bind /host -> a remote
    // mount back to the caller before SPAWN, so the spawned command reads the
    // caller's files at /host/... while running here. Set on *our* namespace; the
    // child inherits a copy at spawn (a later run overwrites it - netd never
    // resolves through its own namespace). A zero endpoint = a 4a-only client.
    if caller_ip_packed != 0 {
        let ip = [
            caller_ip_packed as u8,
            (caller_ip_packed >> 8) as u8,
            (caller_ip_packed >> 16) as u8,
            (caller_ip_packed >> 24) as u8,
        ];
        set_host_ns(ip, caller_port);
    }
    // Run the command AS the remote user, not as netd.
    //
    // The identity word carries the caller into `fsd` for a file verb, but a
    // spawned program is not our request - it makes its own, with its own task
    // identity, and a child inherits the SPAWNER's. Without this, `cpu A passwd
    // root` would reach A's account server with netd's root authority.
    //
    // So netd becomes the user for the length of the spawn, and the child
    // inherits that. Restoring is a `Drop`, not a line at the end: the spawn
    // path has several early returns, and "remember to change back" is the class
    // of invariant this whole rebuild exists to stop relying on. Safe against the
    // POSIX saved-uid rule (`SET_ID` back to root is allowed because root is
    // netd's saved id), while the CHILD's saved id is the user - so it can never
    // restore root. Nothing else is served inside the window: `cpu_spawn` is
    // synchronous and never re-enters the event loop.
    let Some(_as_user) = AsUser::enter(who) else {
        let m: &[u8] = b"cpu: cannot assume the calling user's identity\r\n";
        let n = m.len().min(c.prefix.len());
        c.prefix[..n].copy_from_slice(&m[..n]);
        c.prefix_len = n;
        return;
    };
    let spawned = cpu_spawn(cmdline);
    let busy = spawned == Err(CpuSpawnError::StagingBusy);
    // The kernel's record of the child, not TASK_IDENTITY of its slot,
    // which a child that ended at once and a refill would make a
    // stranger's (SPAWNED_ID, SSH step 6's S3).
    match spawned.ok().map(|slot| (slot, syscall(syscall_abi::SPAWNED_ID, 0))) {
        Some((_, id)) if id != syscall_abi::GET_ID_ERR => {
            // Capture: hold the response until the child's output completes.
            c.cpu_child = id;
        }
        _ => {
            // Nothing to capture - no /bin program (SPAWNED_ID answers
            // GET_ID_ERR for a failed spawn). Stream an error line and FIN (cpu_child stays NONE, so
            // pump_send sends c.prefix immediately).
            let msg: &[u8] = if busy {
                b"cpu: this machine is mid-spawn (its spawn staging is held by another task); try again\r\n"
            } else {
                b"cpu: cannot run command (no such /bin program?)\r\n"
            };
            let n = msg.len().min(c.prefix.len());
            c.prefix[..n].copy_from_slice(&msg[..n]);
            c.prefix_len = n;
            c.cpu_child = CPU_NONE;
        }
    }
}

/// Spawn a `/bin` command for a remote-run request (cluster Phase 4a): parse the
/// command line into argv, read the program from `/bin` on the local disk, and
/// `SPAWN` it with stdout piped to netd (`NET_TASK`) plus the delegated reply
/// capability so its output reaches us. Returns the child's scheduler slot, or
/// `None` on any failure (empty command, no such program, spawn error). Mirrors
/// the shell's `spawn_path`, in netd.
/// Set netd's namespace to a single binding `/host -> remote(ip:port)` (cluster
/// Phase 4b): a `NS_REMOTE_TREE` binding whose target is `[ip:4][port:2][/]`. A
/// child spawned right after inherits it, so its `/host/...` accesses become 9P
/// round trips back to the caller (through this netd), reading the *caller's*
/// files. netd only ever uses this namespace for that inheritance.
fn set_host_ns(ip: [u8; 4], port: u16) {
    // Binding: [tree][prefix_len=5][target_len=7]["/host"][ip:4][port:2]["/"].
    let mut ns = [0u8; 3 + 5 + 7];
    ns[0] = ninep_abi::NS_REMOTE_TREE;
    ns[1] = 5;
    ns[2] = (ninep_abi::NS_ENDPOINT_LEN + 1) as u8; // endpoint (6) + "/"
    ns[3..8].copy_from_slice(b"/host");
    ns[8..12].copy_from_slice(&ip);
    ns[12..14].copy_from_slice(&port.to_le_bytes());
    ns[14] = b'/';
    let _ = syscall4(syscall_abi::NS_SET, ns.as_ptr() as u64, ns.len() as u64, 0, 0);
}

/// netd running as a remote user for the length of one `cpu` spawn, so the
/// spawned child inherits that identity instead of netd's root.
///
/// A guard rather than a pair of calls: `Drop` restores root on every path out
/// of the spawn, including the early returns. If the restore itself ever failed
/// netd would be left as that user - which denies netd its own later reads
/// (fail-closed) rather than granting anything, so the failure direction is the
/// safe one; it is reported because a server quietly losing its authority is
/// worth seeing in the log.
struct AsUser;

impl AsUser {
    /// Become `who`. `None` if the kernel refuses, in which case the caller must
    /// NOT spawn - running the command as root is the thing being prevented.
    fn enter(who: Proxy) -> Option<Self> {
        // uid and gid are SEPARATE arguments (arg0/arg1), not the packed word
        // GET_ID/SENDER_ID return - the same shape `login` and `su` use. Passing
        // the packed word here set the uid correctly and silently left the gid
        // at 0, which a `cpu <host> id` reported as `uid=1000(user) gid=0(root)`.
        // Groups are cleared with the identity (the 0/0 group argument): none
        // travel over the cluster, and leaving netd's own behind would attach
        // them to a user they do not belong to.
        if syscall4(syscall_abi::SET_ID, who.uid as u64, who.gid as u64, 0, 0) != 0 {
            return None;
        }
        Some(AsUser)
    }
}

impl Drop for AsUser {
    fn drop(&mut self) {
        // Back to root. Permitted because root is netd's SAVED identity, which
        // is the POSIX saved-set-uid rule the kernel implements - and which the
        // child deliberately does not get (its saved id is the user's).
        if syscall4(syscall_abi::SET_ID, 0, 0, 0, 0) != 0 {
            log(b"netd: WARNING could not restore root identity after a cpu run\r\n");
        }
    }
}


/// Give up a staging netd claimed and will not spawn: a `SPAWN` with a total
/// of `0`, refused as empty, which releases the kernel's staging (one owner
/// at a time since 2026-10-11, the shell's `abandon_staging` is the other
/// copy). Without it a failed `cpu` run would hold the staging until netd's
/// next spawn, and the shell's every command would be refused meanwhile.
fn abandon_staging() {
    syscall4(syscall_abi::SPAWN, 0, syscall_abi::CON_TASK, 0, 0);
}
/// `cpu_spawn`'s refusal, for the line the remote user reads: the staging
/// held by another task mid-spawn (try again) is told from everything else.
#[derive(PartialEq)]
enum CpuSpawnError {
    StagingBusy,
    Other,
}

fn cpu_spawn(cmdline: &[u8]) -> Result<u8, CpuSpawnError> {
    const ARGV_CAP: usize = syscall_abi::ARGV_MAX as usize;
    let mut blob = [0u8; ARGV_CAP]; // [argc:u32][ (len:u32, bytes) ... ]
    let mut w = 4usize;
    let mut argc = 0u32;
    let mut path = [0u8; 5 + 96]; // "/bin/" + program name
    let mut plen = 0usize;

    // Tokenize on spaces (byte scanning, relocation-safe). argv[0] is the program.
    let mut i = 0usize;
    while i < cmdline.len() {
        while i < cmdline.len() && cmdline[i] == b' ' {
            i += 1;
        }
        if i >= cmdline.len() {
            break;
        }
        let start = i;
        while i < cmdline.len() && cmdline[i] != b' ' {
            i += 1;
        }
        let tok = &cmdline[start..i];
        if w + 4 + tok.len() > blob.len() {
            return Err(CpuSpawnError::Other);
        }
        blob[w..w + 4].copy_from_slice(&(tok.len() as u32).to_le_bytes());
        w += 4;
        blob[w..w + tok.len()].copy_from_slice(tok);
        w += tok.len();
        if argc == 0 {
            const P: &[u8] = b"/bin/";
            if P.len() + tok.len() > path.len() {
                return Err(CpuSpawnError::Other);
            }
            path[..P.len()].copy_from_slice(P);
            path[P.len()..P.len() + tok.len()].copy_from_slice(tok);
            plen = P.len() + tok.len();
        }
        argc += 1;
    }
    if argc == 0 {
        return Err(CpuSpawnError::Other);
    }
    blob[0..4].copy_from_slice(&argc.to_le_bytes());

    // Read the ELF from /bin (disk, tree 0) up to CPU_READ bytes a request
    // (one NP_READ, fsd resolving the path once for it) and feed it to the
    // kernel's spawn staging buffer 512 bytes a SPAWN_STAGE - the kernel's
    // per-syscall pointer cap (`MAX_USER_LEN`) - as the shell's spawn_path
    // does. Until 2026-10-17 each 512 bytes was its own read, resolving the
    // path from the root again. A read of 0 is the end.
    /// The read buffer: the first `CPU_READ` bytes of netd's heap region
    /// (`HEAP_INFO`), or `None` with no heap that large. Not the stack:
    /// netd's was 14 pages with most of it resident tables under every chain
    /// (they are in the heap too since 2026-11-11), and an 8 KiB buffer there
    /// faulted netd into its guard page at boot (2026-10-17), the frame being
    /// the caller's once inlined. Declared in
    /// here so nothing else in netd can name it: the heap's one other use is
    /// `Tables`, which starts past these bytes, and `cpu_spawn` is synchronous
    /// and never re-entered (it never returns to the event loop), so the slice
    /// it makes is the only one alive.
    fn cpu_read_buffer() -> Option<&'static mut [u8]> {
        let base = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_BASE);
        let size = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_SIZE) as usize;
        if base == 0 || size < CPU_READ {
            return None;
        }
        // SAFETY: HEAP_INFO reports this task's own heap region, EL0-writable
        // and mapped for the task's life; see above for why no other slice
        // of it exists.
        Some(unsafe { core::slice::from_raw_parts_mut(base as *mut u8, CPU_READ) })
    }
    let mut small = [0u8; 512];
    let read = cpu_read_buffer().unwrap_or(&mut small);
    let mut offset = 0u64;
    loop {
        // FirstParty = netd's own credential - which, for the length of a
        // `cpu` spawn, IS the remote user (see `AsUser`), so a user who may
        // not read the binary cannot run it.
        let n = read_file_chunk(As::FirstParty, &path[..plen], 0, offset, read);
        if n >= syscall_abi::FS_ERR_MIN {
            if offset > 0 {
                abandon_staging();
            }
            return Err(CpuSpawnError::Other); // no such program, or a read error
        }
        if n == 0 {
            break;
        }
        // Alive between reads: the supervisor pings a server it sees Blocked,
        // and this loop is Blocked in fsd calls for its whole length (98 for a
        // 49 KB binary until 2026-10-17, each re-walking the FAT chain from
        // the start; about seven now) without returning to the loop that acks. A
        // ping landing with more than PING_TIMEOUT of it left restarted netd
        // about one `cpu` run in ten (2026-09-27). A call that never returns
        // still sends no beat, so a real wedge in fsd is still caught.
        heartbeat();
        for chunk in read[..(n as usize).min(read.len())].chunks(512) {
            let staged = syscall4(syscall_abi::SPAWN_STAGE, offset, chunk.as_ptr() as u64, chunk.len() as u64, 0);
            if staged == syscall_abi::SPAWN_ERR_STAGING_BUSY {
                // Another task's staging is mid-spawn; nothing of ours went
                // in (only the first chunk, which claims, can meet this).
                return Err(CpuSpawnError::StagingBusy);
            }
            if staged != 0 {
                // Staged past the kernel's buffer: the chunks before are
                // ours to give up.
                if offset > 0 {
                    abandon_staging();
                }
                return Err(CpuSpawnError::Other);
            }
            offset += chunk.len() as u64;
        }
    }
    if offset == 0 {
        return Err(CpuSpawnError::Other); // empty file
    }
    // Stage argv, then spawn with stdout -> NET_TASK (us) and no cwd.
    if syscall4(syscall_abi::ARGS_STAGE, blob.as_ptr() as u64, w as u64, 0, 0) != 0 {
        abandon_staging();
        return Err(CpuSpawnError::Other);
    }
    // SPAWN releases the staging whatever it answers.
    let slot = syscall4(syscall_abi::SPAWN, offset, syscall_abi::NET_TASK, w as u64, 0);
    if slot >= syscall_abi::FS_ERR_MIN {
        return Err(CpuSpawnError::Other);
    }
    // No DELEGATE here: since 2026-09-06 the kernel grants a child its spawner
    // at spawn, so the child may pipe its output back to us by construction.
    // The explicit grant (and the TO_NET self-bit that existed only to permit
    // it) were no-ops after that and are gone.
    Ok(slot as u8)
}

/// `netd`'s **export namespace** (cluster Phase 3, the namespace-aware export):
/// the composed tree the export serves to remote clients. An exported request
/// path resolves through this with the *same* [`ninep_abi::resolve_ns`] a local
/// client uses on its own namespace: the Plan 9 model ("a server exports a
/// namespace"), replacing the per-server prefix special-cases the earlier steps
/// used. Unbound paths default to the boot disk (`fsd` tree 0); these three
/// bindings add the synthetic servers. A binding is
/// `[tree][prefix_len][target_len][prefix][target]`; every target here is `"/"`
/// (each server's own root). A fourth resource is now a fourth *binding*, not a
/// new code branch. A `const` blob lives in `.rodata` (no mutable statics).
const EXPORT_NS: &[u8] = &[
    ninep_abi::NS_PROC_TREE, 5, 1, b'/', b'p', b'r', b'o', b'c', b'/',
    ninep_abi::NS_CON_TREE, 9, 1, b'/', b'd', b'e', b'v', b'/', b'c', b'o', b'n', b's', b'/',
    ninep_abi::NS_NET_TREE, 4, 1, b'/', b'n', b'e', b't', b'/',
];

// --- dial-out (/net/tcp) plumbing ---

/// Max data bytes per dial segment (stop-and-wait), and the max a /data read
/// returns per NP round trip (fits the inline reply cap; the client loops).
const DIAL_MSS: usize = 1200;
const DIAL_READ_MAX: usize = 512;
const DIAL_SYN_TRIES: u8 = 6;
const DIAL_DATA_TRIES: u8 = 8;
const DIAL_RETX_WAIT: u64 = 12; // ticks per (re)try
/// How long a `/net/tcp` connection whose FIN the peer has ACKed waits for
/// the peer's own FIN (FIN-WAIT-2): 500 ticks, 10 s. Before, the slot was
/// cut on the next pass and the peer's FIN, coming later, was never ACKed
/// (the fourth review of #530).
const DIAL_FIN_WAIT: u64 = 500;
/// How often a `/net/tcp` connection resends a window update its peer may
/// have lost (`Wire::owes_window`): 50 ticks, 1 s, well inside `dial`'s 10 s
/// of silence.
const WINDOW_RESEND: u64 = 50;
/// How many times it does, at most, after each 0 it advertised: ten, about
/// as long as `dial` waits on a silent peer. Not until the idle reap: a
/// client polling a peer with nothing to send is activity, and the resends
/// would never end.
const WINDOW_RESENDS: u8 = 10;

/// Parse a `connect <a.b.c.d>!<port>` ctl command into an endpoint.
fn parse_connect(data: &[u8]) -> Option<([u8; 4], u16)> {
    const PFX: &[u8] = b"connect ";
    if data.len() < PFX.len() || &data[..PFX.len()] != PFX {
        return None;
    }
    let mut rest = &data[PFX.len()..];
    // Trim trailing whitespace/newline.
    while !rest.is_empty() && matches!(rest[rest.len() - 1], b'\n' | b'\r' | b' ' | b'\t') {
        rest = &rest[..rest.len() - 1];
    }
    let bang = rest.iter().position(|&b| b == b'!')?;
    let ip = netaddr::parse_ip(&rest[..bang])?;
    let port = accounts::parse_dec(&rest[bang + 1..])?;
    if port > u16::MAX as u64 {
        return None;
    }
    Some((ip, port as u16))
}

/// Split a `/tcp/<N>/<leaf>` path into `(N, leaf)`. `sub` is the path *after*
/// `/tcp` (e.g. `/3/data`); returns `None` for `/clone` or a malformed path.
fn dial_path(sub: &[u8]) -> Option<(usize, &[u8])> {
    if sub.is_empty() || sub[0] != b'/' {
        return None;
    }
    let rest = &sub[1..]; // "<N>/<leaf>"
    let slash = rest.iter().position(|&b| b == b'/')?;
    let n = accounts::parse_dec(&rest[..slash])? as usize;
    Some((n, &rest[slash + 1..]))
}

/// The `/net/tcp` file model (Plan 9 connection files, handle-in-path). `sub` is
/// the path after `/tcp`. Pure state mutation - the event loop (`pump_dials` /
/// `dial_on_segment`) does the actual TCP. `data_in` is a write's payload;
/// `start` a listing's first entry (`NP_READDIR`'s a2) or a read's offset (a
/// clone read past 0 is at end of file and allocates nothing). `caller` is who asks:
/// a clone's slot is its, and a slot anyone else names is not found
/// (`dialslots::may_use`).
// One over clippy's argument limit since `start` (2026-10-16): the state it
// works on is the caller's, passed in rather than bundled, as net_op's is.
#[allow(clippy::too_many_arguments)]
fn dial_file_op(
    verb: u64,
    sub: &[u8],
    start: u64,
    want: usize,
    data_in: &[u8],
    out: &mut [u8],
    dials: &mut [Option<DialConn>; MAX_DIAL],
    mac: &[u8; 6],
    backlog: &mut Backlog,
    caller: Owner,
    root: bool,
) -> (u64, usize) {
    let is_read = verb == ninep_abi::NP_READ
        || verb == ninep_abi::NP_READ_AT
        || verb == ninep_abi::NP_READ_FILE;
    let is_write = verb == ninep_abi::NP_WRITE || verb == ninep_abi::NP_WRITE_FILE;

    // /tcp (dir): readdir lists clone (per-conn dirs omitted - minimal).
    if sub.is_empty() || sub == b"/" {
        if verb == ninep_abi::NP_READDIR {
            return listing_page(b"clone\n", start, want, out);
        }
        return (syscall_abi::FS_ERR_NOT_A_FILE, 0);
    }

    // /tcp/clone: allocate a connection, return its number.
    if sub == b"/clone" {
        // A read with no room for the number is refused before anything is
        // allocated: answered, it held a slot its task could not name,
        // counted against its share (the sixth review of #509).
        if !is_read || want.min(out.len()) == 0 {
            return (syscall_abi::FS_ERROR, 0);
        }
        // The number is the whole file: a read past its start is at end of
        // file and allocates nothing. Without it `cat` took a slot a read,
        // its loop's second read cloning again. NP_READ_FILE has no offset
        // (its a1 is the window), so it always clones.
        if verb != ninep_abi::NP_READ_FILE && start > 0 {
            return (0, 0);
        }
        // A task holding its share is refused before the table is looked
        // at, as out of room for now: so no one program takes every slot.
        let holding = dials.iter().flatten().filter(|c| dialslots::counts_against(c.owner, caller, c.released, c.parent != DIAL_NO_PARENT)).count();
        if !dialslots::may_clone(caller, holding) {
            return (syscall_abi::FS_ERR_BUSY, 0);
        }
        let Some(i) = alloc_dial_slot(dials) else {
            return (syscall_abi::FS_ERR_DISK_FULL, 0); // no free connection slot
        };
        dials[i] = Some(DialConn { owner: caller, ..new_dial(next_src_port()) });
        let mut num = [0u8; 8];
        let nlen = u64_decimal(i as u64, &mut num);
        num[nlen] = b'\n';
        let total = nlen + 1;
        let m = total.min(want).min(out.len());
        out[..m].copy_from_slice(&num[..m]);
        // NP_READ_FILE's status is the file's real size; the offset reads'
        // is the bytes delivered (ninep-abi), so a short window is not
        // told it got the whole number.
        let status = if verb == ninep_abi::NP_READ_FILE { total } else { m };
        return (status as u64, m);
    }

    // /tcp/<N>/<leaf>
    let Some((n, leaf)) = dial_path(sub) else {
        return (syscall_abi::FS_ERR_NOT_FOUND, 0);
    };
    // Another owner's slot is not found, as a free one is: a client stale
    // across a netd restart, or one whose slot was freed under it, does not
    // reach the connection its next owner made.
    if n >= dials.len() || !dials[n].as_ref().is_some_and(|c| dialslots::may_use(c.owner, caller)) {
        return (syscall_abi::FS_ERR_NOT_FOUND, 0);
    }

    if leaf == b"ctl" && is_write {
        // "connect a.b.c.d!port" or "close".
        // A slot is connected or announced once, from `Idle`. A slot netd has
        // closed stays allocated until its client writes `close`
        // (`Reap::WhenReleased`), and a second `connect` on it would reuse the
        // failed attempt's ISN, buffers and flags (the second review of #504).
        let idle = dials[n].as_ref().is_some_and(|c| dialslots::may_open(c.state));
        if (data_in.starts_with(b"connect ") || data_in.starts_with(b"announce ")) && !idle {
            return (syscall_abi::FS_ERROR, 0);
        }
        if data_in.starts_with(b"connect ") {
            let Some((ip, port)) = parse_connect(data_in) else {
                return (syscall_abi::FS_ERR_INVALID_NAME, 0);
            };
            let Some(dst_mac) = next_hop(&ip).and_then(|hop| arp_resolve(mac, &hop, backlog)) else {
                if let Some(c) = dials[n].as_mut() {
                    c.cut_short();
                    c.state = DialState::Closed;
                }
                return (syscall_abi::NO_FS, 0); // unreachable
            };
            let c = dials[n].as_mut().unwrap();
            c.peer_ip = ip;
            c.peer_port = port;
            c.peer_mac = dst_mac;
            c.snd_nxt = c.isn;
            c.snd_una = c.isn;
            c.state = DialState::Connecting;
            c.retx_deadline = 0;
            c.retries = 0;
            c.last_activity = now();
            return (0, 0);
        }
        if data_in.starts_with(b"announce ") {
            // "announce <port>" (dial-in): make this slot a passive listener.
            let mut rest = &data_in[b"announce ".len()..];
            while !rest.is_empty() && matches!(rest[rest.len() - 1], b'\n' | b'\r' | b' ' | b'\t') {
                rest = &rest[..rest.len() - 1];
            }
            let Some(port) = accounts::parse_dec(rest).filter(|p| *p <= u16::MAX as u64) else {
                return (syscall_abi::FS_ERR_INVALID_NAME, 0);
            };
            let port = port as u16;
            // Not 0, not netd's own, root's below 1024, and not one another
            // slot listens on: an inbound SYN goes to the first listener
            // found, ahead of netd's own servers (`dialslots::may_announce`).
            let listening = dials.iter().flatten().filter(|d| d.state == DialState::Listening).map(|d| d.announce_port);
            if let Err(why) = dialslots::may_announce(port, root, &[SERVER_PORT, ninep_abi::NP_NET_PORT], listening) {
                return (
                    match why {
                        dialslots::Refusal::Zero => syscall_abi::FS_ERR_INVALID_NAME,
                        // netd's own ports are in use, by netd: said as a
                        // taken port, so PERM is the below-1024 rule's alone
                        // (the review of #541).
                        dialslots::Refusal::Reserved | dialslots::Refusal::InUse => syscall_abi::FS_ERR_ALREADY_EXISTS,
                        dialslots::Refusal::Privileged => syscall_abi::FS_ERR_PERM,
                    },
                    0,
                );
            }
            let c = dials[n].as_mut().unwrap();
            c.announce_port = port;
            c.state = DialState::Listening;
            c.last_activity = now();
            return (0, 0);
        }
        if data_in.starts_with(b"close") {
            close_dial(dials, n, mac);
            return (0, 0);
        }
        return (syscall_abi::FS_ERR_INVALID_NAME, 0);
    }

    // /tcp/<N>/listen (dial-in): hand out the next connection accepted on this
    // listener (its number), or nothing if none is pending yet. Non-blocking -
    // the client polls, like /data.
    if leaf == b"listen" && is_read {
        // No room for the number, nothing is handed out: the connection
        // stays pending for a read that can take it (the sixth review of
        // #509; as `clone`).
        if want.min(out.len()) == 0 {
            return (syscall_abi::FS_ERROR, 0);
        }
        let found = dials
            .iter()
            .position(|c| matches!(c, Some(d) if d.parent == n as u8 && d.pending));
        let Some(m) = found else {
            return (0, 0); // nothing accepted yet
        };
        dials[m].as_mut().unwrap().pending = false;
        let mut num = [0u8; 8];
        let nlen = u64_decimal(m as u64, &mut num);
        num[nlen] = b'\n';
        let total = nlen + 1;
        let k = total.min(want).min(out.len());
        out[..k].copy_from_slice(&num[..k]);
        return (total as u64, k);
    }

    if leaf == b"status" && is_read {
        let c = dials[n].as_ref().unwrap();
        let s = c.state.status(c.cut);
        let m = s.len().min(want).min(out.len());
        out[..m].copy_from_slice(&s[..m]);
        return (s.len() as u64, m);
    }

    if leaf == b"data" {
        // A slot its client has closed takes no more to send: written to, it
        // was never idle and never sent its FIN, and uncounted against its
        // task's clones it kept a fourth connection open (the fourth review
        // of #509). Nor does one the idle reap closed under a live client,
        // whose bytes went out after the FIN (the fifth review).
        if is_write && dials[n].as_ref().is_some_and(|c| !dialslots::may_write(c.state, c.released)) {
            return (syscall_abi::FS_ERROR, 0);
        }
        let c = dials[n].as_mut().unwrap();
        c.last_activity = now();
        if is_write {
            // Append to the send buffer (bounded); return bytes accepted.
            let room = c.sbuf.len() - c.slen;
            let take = data_in.len().min(room);
            c.sbuf[c.slen..c.slen + take].copy_from_slice(&data_in[..take]);
            c.slen += take;
            return (take as u64, 0);
        }
        if is_read {
            // Drain the receive buffer (bounded to DIAL_READ_MAX). 0 = nothing
            // buffered right now (the client should poll /status to tell "not
            // yet" from EOF).
            let take = c.rlen.min(want).min(DIAL_READ_MAX).min(out.len());
            out[..take].copy_from_slice(&c.rbuf[..take]);
            // Compact the receive buffer.
            c.rbuf.copy_within(take..c.rlen, 0);
            c.rlen -= take;
            // The room this read freed, said at once (a window update), so a
            // peer held to a small or shut window goes on now and not at its
            // next probe (Pi net step 10b). Only while it may still send.
            if take > 0 && c.state == DialState::Established {
                let mut seg = [0u8; 64];
                if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut seg) {
                    let _ = send(&seg[..nn]);
                }
                // If this one is lost, `pump_dials` sends it again.
                c.wupd_deadline = now() + WINDOW_RESEND;
            }
            return (take as u64, take);
        }
    }

    (syscall_abi::FS_ERR_NOT_FOUND, 0)
}

/// Close `/net/tcp` slot `n`, which holds a connection: its client's `close`,
/// and netd's for a client that is gone (`close_orphans`).
fn close_dial(dials: &mut [Option<DialConn>; MAX_DIAL], n: usize, mac: &[u8; 6]) {
    // A listener takes its accepted connections `listen` has not handed out
    // with it, each reset, for no client holds their numbers. Left behind,
    // each still named slot `n` its parent, and once `n` was cloned again its
    // new owner's first `listen` was handed a connection to the old port (the
    // review of #505).
    if dials[n].as_ref().is_some_and(|c| c.state == DialState::Listening) {
        for slot in dials.iter_mut() {
            let Some(d) = slot.as_ref().filter(|d| d.parent == n as u8 && d.pending) else {
                continue;
            };
            let mut frame = [0u8; 1600];
            if let Some(nn) = d.segment(mac, d.snd_nxt, d.rcv_nxt, TCP_RST | TCP_ACK, false, &[], &mut frame) {
                let _ = send(&frame[..nn]);
            }
            *slot = None;
        }
    }
    let Some(c) = dials[n].as_mut() else {
        return;
    };
    match dialslots::on_close(c.state) {
        OnClose::Finish => {
            c.released = true;
            c.state = DialState::Closing;
            c.last_activity = now();
        }
        OnClose::FreeNow => dials[n] = None,
    }
}

/// Close every `/net/tcp` slot whose owner is gone (`dialslots::orphaned`),
/// as its own `close` would have: a `serve` that died listening held its slot
/// for the boot (the review of #505), and a client killed after its peer
/// closed held its slot until the idle reap (the fifth review of #504). At
/// the top of each pass, before its messages; `pump_dials` then sends the
/// FIN of one left to finish. Listeners go first: an accepted connection
/// `listen` never handed out has its listener's dead owner too, and closed
/// on its own it was sent a FIN or freed silently where its listener's close
/// resets it, whenever its index was below the listener's (the review of
/// #509).
fn close_orphans(dials: &mut [Option<DialConn>; MAX_DIAL], mac: &[u8; 6], tasks: &impl dialslots::Tasks) {
    for listeners in [true, false] {
        for n in 0..dials.len() {
            if dials[n].as_ref().is_some_and(|c| (c.state == DialState::Listening) == listeners && dialslots::orphaned(c.owner, c.released, tasks)) {
                close_dial(dials, n, mac);
            }
        }
    }
}

/// Event-loop step: drive every active dial connection - (re)send its SYN while
/// Connecting, stream queued send data (stop-and-wait) and retransmit it, send
/// the FIN while Closing, and reap idle slots. Called each `serve` pass, once
/// per table. `idle_ticks` is that table's idle reap: `DIAL_IDLE_TICKS` for a
/// dial or a parked path verb, `CLIENT_SESSION_IDLE_TICKS` for a held session,
/// which must outlive the far side's own reap (see there).
#[allow(clippy::needless_range_loop)] // index needed for the reap re-borrow
fn pump_dials<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(mac: &[u8; 6], dials: &mut [Option<Wire<S, R, H, K, F>>], idle_ticks: u64, when: Reap, tasks: &impl dialslots::Tasks) {
    let mut frame = [0u8; 1600];
    let t = now();
    for i in 0..dials.len() {
        if dials[i].is_none() {
            continue;
        }
        let reap = {
            let c = dials[i].as_mut().unwrap();
            match c.state {
                DialState::Connecting => {
                    if c.retx_deadline == 0 || t >= c.retx_deadline {
                        if c.retries >= DIAL_SYN_TRIES {
                            c.cut_short();
                            c.state = DialState::Closed;
                        } else if let Some(nn) = c.segment(mac, c.isn, 0, TCP_SYN, true, &[], &mut frame) {
                            let _ = send(&frame[..nn]);
                            c.retries += 1;
                            c.retx_deadline = t + DIAL_RETX_WAIT;
                            // Start a parked request's deadline the moment its
                            // SYN first goes out, not when it was parked (a
                            // dial has no `parked`, so this is a no-op there).
                            if let Some(pk) = c.parked.as_mut() {
                                if pk.since == 0 {
                                    // Clamp to >= 1: `since == 0` is the "SYN
                                    // not sent yet" sentinel, and GET_TICKS can
                                    // return 0, so a send at tick 0 must not
                                    // leave the deadline disabled. One tick of
                                    // skew against a 250-tick deadline is nil.
                                    pk.since = t.max(1);
                                }
                            }
                        }
                    }
                }
                // Data flows the same whether we're staying open (Established) or
                // draining (Closing) - queued send data must FLUSH before the FIN,
                // or a response written just before `close` would be stranded.
                DialState::Established | DialState::Closing => {
                    // On `/net/tcp` no more than the peer's window, and nothing
                    // while it is 0 (the persist timer's step 2; D6: however
                    // little it is, with no sender-side silly-window rule).
                    let room = if F { c.snd_wnd as usize } else { usize::MAX };
                    // A timer outlives no wait: one left from a wait that
                    // ended with everything ACKed and the window still 0
                    // would start the next wait with its old clock and count
                    // (the second review of #530).
                    if !c.persisting() {
                        c.persist = None;
                    }
                    if c.inflight == 0 && c.slen > 0 && room > 0 {
                        let chunk = c.slen.min(DIAL_MSS).min(room);
                        if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_PSH | TCP_ACK, false, &c.sbuf[..chunk], &mut frame) {
                            let _ = send(&frame[..nn]);
                        }
                        c.inflight = chunk;
                        c.snd_nxt = c.snd_nxt.wrapping_add(chunk as u32);
                        c.retx_deadline = t + DIAL_RETX_WAIT;
                        c.retries = 0;
                        // A parked request's deadline starts at its first SEND,
                        // as the SYN branch starts a fresh connection's. This is
                        // the arm a session slot takes: it is already open, so
                        // no SYN of its own ever stamps the clock. Clamped past
                        // the 0 sentinel for the reason given there.
                        if let Some(pk) = c.parked.as_mut() {
                            if pk.since == 0 {
                                pk.since = t.max(1);
                            }
                        }
                    } else if c.inflight > 0 && t >= c.retx_deadline && room > 0 {
                        if c.retries >= DIAL_DATA_TRIES {
                            c.give_up(mac, &mut frame);
                        } else if let Some(nn) = c.segment(mac, c.snd_una, c.rcv_nxt, TCP_PSH | TCP_ACK, false, &c.sbuf[..c.inflight.min(room)], &mut frame) {
                            // No more than the window again: bytes past it
                            // stay in flight for the next try (the second
                            // review of #530: a window reopened smaller than
                            // what was in flight took it all at once).
                            let _ = send(&frame[..nn]);
                            c.retries += 1;
                            c.retx_deadline = t + DIAL_RETX_WAIT;
                        }
                    } else if c.state == DialState::Closing && !c.fin_sent && c.inflight == 0 && c.slen == 0 {
                        // All queued data sent + acked - now the FIN.
                        if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_FIN | TCP_ACK, false, &[], &mut frame) {
                            let _ = send(&frame[..nn]);
                        }
                        c.fin_sent = true;
                        c.snd_nxt = c.snd_nxt.wrapping_add(1);
                        c.retx_deadline = t + DIAL_RETX_WAIT;
                        c.retries = 0;
                    } else if c.state == DialState::Closing && c.fin_sent && t >= c.retx_deadline {
                        // Give up waiting for the FIN-ACK: the peer never sent
                        // its FIN, so a cut, like every give-up. A RST only
                        // while our FIN is unacknowledged: a peer that has
                        // ACKed it has everything, and is only slow to close
                        // its own half; a RST would turn its clean end of file
                        // into a reset (the second review of #530).
                        // Unacknowledged, the FIN is sent again, as data is,
                        // before any RST: an ACK lost or slow on the LAN must
                        // not reset a peer that has everything (the third
                        // review of #530).
                        if c.snd_una == c.snd_nxt && F && !c.fin_wait {
                            // Our FIN ACKed: wait for the peer's, which the
                            // segment path ACKs and closes on.
                            c.fin_wait = true;
                            c.retx_deadline = t + DIAL_FIN_WAIT;
                        } else if c.snd_una == c.snd_nxt {
                            // The wait over and the peer's FIN not come. With
                            // bytes of the peer's unread on a released slot,
                            // a RST, as TCP closes a connection with data
                            // unread: the peer learns now, not by its own
                            // timeout (the fifth review of #530).
                            if F && c.released && c.rlen > 0 {
                                c.give_up(mac, &mut frame);
                            } else {
                                c.cut_short();
                                c.state = DialState::Closed;
                            }
                        } else if F && c.retries < DIAL_DATA_TRIES {
                            // `/net/tcp` alone (D1): the remote and session
                            // tables give up on the first timeout, as before.
                            if let Some(nn) = c.segment(mac, c.snd_nxt.wrapping_sub(1), c.rcv_nxt, TCP_FIN | TCP_ACK, false, &[], &mut frame) {
                                let _ = send(&frame[..nn]);
                            }
                            c.retries += 1;
                            c.retx_deadline = t + DIAL_RETX_WAIT;
                        } else {
                            c.give_up(mac, &mut frame);
                        }
                    } else if c.persisting() {
                        // The peer's window is 0 and there is more to send:
                        // probe it on the persist timer's schedule, and give
                        // up only on its bounds (step 3; D2, D3, D5).
                        let what = c.persist.get_or_insert_with(|| dialslots::Persist::start(t)).poll(t);
                        match what {
                            dialslots::Probe::Wait => {}
                            dialslots::Probe::Send => {
                                // No data, one before what the peer has: it
                                // must answer with an ACK carrying its window.
                                if let Some(nn) = c.segment(mac, c.snd_una.wrapping_sub(1), c.rcv_nxt, TCP_ACK, false, &[], &mut frame) {
                                    let _ = send(&frame[..nn]);
                                }
                            }
                            dialslots::Probe::GiveUp => c.give_up(mac, &mut frame),
                        }
                    }
                    if F && c.owes_window() && t >= c.wupd_deadline {
                        if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut frame) {
                            let _ = send(&frame[..nn]);
                        }
                        c.resends_left.set(c.resends_left.get() - 1);
                        c.wupd_deadline = t + WINDOW_RESEND;
                    }
                }
                // Passive open (dial-in): retransmit the SYN-ACK until the peer's
                // final ACK arrives (or give up).
                DialState::Accepting if t >= c.retx_deadline => {
                    if c.retries >= DIAL_SYN_TRIES {
                        c.cut_short();
                        c.state = DialState::Closed;
                    } else if let Some(nn) = c.segment(mac, c.isn, c.rcv_nxt, TCP_SYN | TCP_ACK, true, &[], &mut frame) {
                        let _ = send(&frame[..nn]);
                        c.retries += 1;
                        c.retx_deadline = t + DIAL_RETX_WAIT;
                    }
                }
                _ => {}
            }
            // When the slot goes is `dialslots::reap`'s, host-tested; its module
            // doc has the rules and the reviews that made them.
            let life = dialslots::Life {
                state: c.state,
                released: c.released,
                pending: c.pending,
                drained: c.rlen == 0,
                parked: c.parked.is_some(),
                last_activity: c.last_activity,
                held: dialslots::held(c.owner, c.pending, tasks),
                persisting: c.persisting(),
                cut: F && c.owes_reset,
            };
            match dialslots::reap(&life, t, idle_ticks, when) {
                dialslots::Verdict::Keep => false,
                dialslots::Verdict::Close { release } => {
                    c.cut_short();
                    c.state = DialState::Closing;
                    c.released |= release;
                    false
                }
                dialslots::Verdict::Free => true,
            }
        };
        if reap {
            dials[i] = None;
        }
    }
}

/// Route an inbound TCP segment to a dial connection (matched by 4-tuple).
/// Returns true if it belonged to one (handshake completion, ACK, buffered
/// data + our ACK, or the peer's FIN). Called from `on_frame` before the
/// server-connection path.
#[allow(clippy::needless_range_loop)] // index needed for as_ref/as_mut re-borrow
fn dial_on_segment<const S: usize, const R: usize, const H: usize, const K: usize, const F: bool>(mac: &[u8; 6], frame: &[u8], dials: &mut [Option<Wire<S, R, H, K, F>>]) -> bool {
    let mut out = [0u8; 1600];
    let t = now();
    let mut closed_match = false;
    for i in 0..dials.len() {
        let (peer, pport, sport) = match dials[i].as_ref() {
            Some(c) if c.state.has_peer() => (c.peer_ip, c.peer_port, c.src_port),
            _ => continue,
        };
        let Some(s) = parse_tcp(frame, &peer, pport, sport) else {
            continue;
        };
        let c = dials[i].as_mut().unwrap();
        // A Closed slot only waits, for its client's `close` or the idle
        // reap: nothing a segment says changes it, and a peer resending its
        // FIN must not put the reap off by refreshing its clock (the third
        // review of #504). Its segments are used up here, unless a live slot
        // on the same 4-tuple wants them, and a bare SYN goes on to
        // `dial_accept`: a client reconnecting from the port of a connection
        // still held Closed was ignored for up to the idle reap (the fourth
        // review of #504). Only a SYN past everything the closed connection
        // received is a new one, as in TCP's own rule for a SYN on a 4-tuple
        // in TIME-WAIT: a late copy of the first connection's SYN, passed on,
        // was accepted as a connection with no client behind it (the fifth
        // review of #504).
        if c.state == DialState::Closed {
            let seg = dialslots::Segment { syn: s.flags & TCP_SYN != 0, ack: s.flags & TCP_ACK != 0, seq: s.seq };
            closed_match |= dialslots::on_closed_segment(c.rcv_nxt, seg) == OnSegment::Take;
            continue;
        }
        c.last_activity = t;
        if s.flags & TCP_RST != 0 {
            c.cut_short();
            c.owes_reset = true;
            c.state = DialState::Closed;
            return true;
        }
        // Passive open (dial-in): the peer's final ACK completes the handshake.
        // Do this before the data match so an ACK piggybacking the first request
        // bytes both establishes the conn and buffers the data in one pass.
        if c.state == DialState::Accepting && s.flags & TCP_ACK != 0 && s.ack == c.isn.wrapping_add(1) {
            c.snd_una = c.isn.wrapping_add(1);
            c.snd_wnd = s.window;
            c.snd_wl = (s.seq, s.ack);
            c.state = DialState::Established;
            c.retx_deadline = 0;
            c.retries = 0;
        }
        match c.state {
            DialState::Connecting => {
                if s.flags & (TCP_SYN | TCP_ACK) == (TCP_SYN | TCP_ACK) && s.ack == c.isn.wrapping_add(1) {
                    c.snd_nxt = c.isn.wrapping_add(1);
                    c.snd_una = c.snd_nxt;
                    c.rcv_nxt = s.seq.wrapping_add(1);
                    c.snd_wnd = s.window;
                    c.snd_wl = (s.seq, s.ack);
                    c.state = DialState::Established;
                    c.retx_deadline = 0;
                    c.retries = 0;
                    if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut out) {
                        let _ = send(&out[..nn]);
                    }
                }
            }
            DialState::Established | DialState::Closing => {
                // A segment that starts before what is expected next: a
                // keepalive probe in either of its shapes (no data, or one
                // byte, one sequence number back: RFC 1122 4.2.3.6), or data
                // already taken and sent again. Answered with an ACK, which
                // is all its sender wants: the far export probes the caller
                // of a `cpu` run while its command runs (`probe_run`) and
                // ends the run when nothing answers, and a real TCP with
                // keepalive on gives a silent peer up. Until 2026-11-12 this
                // side answered nothing to any of them. Segments AHEAD of
                // what is expected are still not answered: that rule belongs
                // to the receive-path hardening on the ledger
                // (docs/ROADMAP.md). The answer is itself in sequence, so two
                // ends cannot answer each other for ever.
                if seq_gt(c.rcv_nxt, s.seq) && s.flags & TCP_SYN == 0 {
                    if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut out) {
                        let _ = send(&out[..nn]);
                    }
                }
                // ACK processing: advance snd_una, drop acked send data.
                if seq_gt(s.ack, c.snd_una) {
                    let acked = s.ack.wrapping_sub(c.snd_una) as usize;
                    let data_acked = acked.min(c.inflight);
                    if data_acked > 0 {
                        c.sbuf.copy_within(data_acked..c.slen, 0);
                        c.slen -= data_acked;
                        c.inflight -= data_acked;
                    }
                    c.snd_una = s.ack;
                    c.retries = 0;
                    // On `/net/tcp` a part ACKed with bytes still in flight is
                    // a retransmit the window cut short: the rest goes at
                    // once, not a timeout later (the third review of #530).
                    if c.inflight == 0 || F {
                        c.retx_deadline = 0;
                    }
                }
                // The peer's window, from any ACK neither old nor past what
                // was sent: a window update acknowledges nothing new, so it is
                // not only the ACK above that carries one. Shut with bytes in
                // flight (a full receiver ACKs the old sequence number with 0
                // and keeps none of them), they stay in flight and are not
                // retransmitted into the shut window, where each was a try
                // against DIAL_DATA_TRIES and eight cut the connection about
                // 2 s into a reader's pause: the persist timer probes instead
                // (`Wire::persisting`), and the retransmit timer starts again
                // from nothing when the window opens. Not taken back into the
                // send buffer: moving `snd_nxt` back let a later ACK of those
                // bytes pass it (the first review of #530).
                let newer = seq_gt(s.seq, c.snd_wl.0) || (s.seq == c.snd_wl.0 && !seq_gt(c.snd_wl.1, s.ack));
                if F && s.flags & TCP_ACK != 0 && !seq_gt(c.snd_una, s.ack) && !seq_gt(s.ack, c.snd_nxt) && newer {
                    c.snd_wnd = s.window;
                    c.snd_wl = (s.seq, s.ack);
                    // An answer to the persist timer's probes, and the end of
                    // the timer once the window is open.
                    // The tries are not reset here: only an ACK that moves
                    // `snd_una` resets them, so a peer that reopens its window
                    // and then refuses what is sent into it, again and again,
                    // runs them out (the third review of #530).
                    if c.snd_wnd > 0 {
                        if c.persist.take().is_some() {
                            c.retx_deadline = 0;
                        }
                    } else if let Some(p) = c.persist.as_mut() {
                        p.answered();
                    }
                }
                // In-order data: buffer what fits (flow-controlled to rbuf)
                // and ACK, the ACK carrying the room left. One that finds no
                // room is ACKed too: on a `/net/tcp` connection that is the
                // answer to its peer's probe of a shut window, which says the
                // window is still 0, or open again (Pi net step 10b).
                if s.data_len > 0 && s.seq == c.rcv_nxt {
                    let room = c.rbuf.len() - c.rlen;
                    let take = s.data_len.min(room).min(frame.len().saturating_sub(s.data_off));
                    if take > 0 {
                        c.rbuf[c.rlen..c.rlen + take].copy_from_slice(&frame[s.data_off..s.data_off + take]);
                        c.rlen += take;
                        c.rcv_nxt = c.rcv_nxt.wrapping_add(take as u32);
                        // New data: the peer saw the window open.
                        c.shut.set(false);
                    }
                    if take > 0 || F {
                        if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut out) {
                            let _ = send(&out[..nn]);
                        }
                    }
                }
                // Peer FIN, in order (after any data in this segment): ACK it,
                // send our FIN if we haven't, and close (rbuf stays drainable).
                if s.flags & TCP_FIN != 0 && s.seq.wrapping_add(s.data_len as u32) == c.rcv_nxt {
                    c.rcv_nxt = c.rcv_nxt.wrapping_add(1);
                    c.peer_fin = true;
                    if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_ACK, false, &[], &mut out) {
                        let _ = send(&out[..nn]);
                    }
                    if !c.fin_sent {
                        c.fin_sent = true;
                        if let Some(nn) = c.segment(mac, c.snd_nxt, c.rcv_nxt, TCP_FIN | TCP_ACK, false, &[], &mut out) {
                            let _ = send(&out[..nn]);
                        }
                        c.snd_nxt = c.snd_nxt.wrapping_add(1);
                    }
                    // The peer's FIN: its bytes are whole, so not a cut, even
                    // with the client's own bytes unacknowledged (a server
                    // that answers without reading its request; the second
                    // review of #528).
                    c.state = DialState::Closed;
                }
            }
            _ => {}
        }
        return true;
    }
    closed_match
}

/// Passive open (dial-in): if `frame` is a fresh inbound SYN to a port some slot
/// has `announce`d, accept it: allocate a new `DialConn` for the connection,
/// send the SYN-ACK, and mark it `pending` for the listener's `listen` read.
/// Returns true if the SYN was for an announced port (accepted, or dropped
/// because the table is full: either way it isn't a server-conn segment).
/// Called from `on_frame` after `dial_on_segment` (so a *retransmitted* SYN for
/// an already-accepted conn matches there first and never double-accepts).
fn dial_accept(mac: &[u8; 6], frame: &[u8], dials: &mut [Option<DialConn>; MAX_DIAL]) -> bool {
    // Minimal parse: IPv4 + TCP, a pure SYN (no ACK).
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 || frame[23] != 6 {
        return false;
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let t = 14 + ihl;
    if frame.len() < t + 20 {
        return false;
    }
    let flags = frame[t + 13];
    if flags & TCP_SYN == 0 || flags & TCP_ACK != 0 {
        return false; // only a bare SYN opens a new accepted connection
    }
    let dst_port = u16be(frame, t + 2);
    // Is dst_port a port some slot announced?
    let Some(li) = dials
        .iter()
        .position(|c| matches!(c, Some(d) if d.state == DialState::Listening && d.announce_port == dst_port))
    else {
        return false;
    };
    let Some(m) = alloc_dial_slot(dials) else {
        return true; // table full - drop the SYN; the client will retransmit
    };
    let src_ip = [frame[26], frame[27], frame[28], frame[29]];
    let src_mac = [frame[6], frame[7], frame[8], frame[9], frame[10], frame[11]];
    let src_port = u16be(frame, t);
    let their_seq = u32be(frame, t + 4);

    // Build the accepted conn. Its local (source) port is the announced port -
    // replies go out FROM there, TO the client - and a fresh, rotating ISN keeps
    // back-to-back accepts on the same port distinct.
    let mut c = new_dial(dst_port);
    let isn = TCP_ISN ^ ((next_src_port() as u32) << 8);
    c.isn = isn;
    c.snd_una = isn;
    c.snd_nxt = isn;
    c.peer_ip = src_ip;
    c.peer_mac = src_mac;
    c.peer_port = src_port;
    c.rcv_nxt = their_seq.wrapping_add(1);
    c.state = DialState::Accepting;
    c.parent = li as u8;
    // Its listener's owner's, the one task its `listen` hands it to.
    c.owner = dials[li].as_ref().map_or(Owner::Export, |l| l.owner);
    c.pending = true;
    c.last_activity = now();

    // Send the SYN-ACK (seq = our ISN, ack = their SYN + 1); it consumes one seq.
    let mut out = [0u8; 1600];
    if let Some(nn) = c.segment(mac, c.isn, c.rcv_nxt, TCP_SYN | TCP_ACK, true, &[], &mut out) {
        let _ = send(&out[..nn]);
    }
    c.snd_nxt = isn.wrapping_add(1);
    c.retx_deadline = now() + DIAL_RETX_WAIT;
    dials[m] = Some(c);
    true
}

/// One page of a fixed listing (`name\n` lines), as fsd pages one
/// (`ninep_abi::NP_READDIR`): the lines from the `start`-th, whole, until the
/// next would not fit `want`; empty past the end. A line too long for an empty
/// window is `FS_ERROR`, as fsd answers. Until 2026-10-16 these listings came
/// back whole for every start, and a pager asking for the next page got the
/// same names forever.
fn listing_page(listing: &[u8], start: u64, want: usize, out: &mut [u8]) -> (u64, usize) {
    let cap = want.min(out.len());
    let mut fill = ninep_abi::ReaddirFill::new(&mut out[..cap], start);
    for line in listing.split_inclusive(|&b| b == b'\n') {
        if fill.push(line, b"").is_break() {
            break;
        }
    }
    match fill.finish() {
        Some(written) => (written as u64, written),
        None => (syscall_abi::FS_ERROR, 0),
    }
}

/// The `/net` server, served by `netd` itself: the read-only identity files
/// (`/ip` dotted-quad, `/mac` colon-hex) AND the read-write `/net/tcp` dial-out
/// connection files (see `dial_file_op`). `data_in` is a write's payload; the
/// dial table + our MAC let the tcp subtree drive real connections. Shared by
/// the export gateway (remote) and the local client path (`handle_client`).
///
/// `offset` is a read's byte offset, or for `NP_READDIR` the index of the
/// first entry of the page (the request's `a2`). `root` is whether the
/// caller is uid 0 (by `SENDER_ID`, or the export's proxy): an `announce`
/// below 1024 is root's (`dialslots::may_announce`).
#[allow(clippy::too_many_arguments)]
fn net_op(verb: u64, fspath: &[u8], offset: u64, want: usize, data_in: &[u8], out: &mut [u8], dials: &mut [Option<DialConn>; MAX_DIAL], mac: &[u8; 6], backlog: &mut Backlog, caller: Owner, root: bool) -> (u64, usize) {
    // The dial-out connection files (Plan 9 /net/tcp), a read-WRITE subtree.
    if fspath.starts_with(b"/tcp") {
        return dial_file_op(verb, &fspath[4..], offset, want, data_in, out, dials, mac, backlog, caller, root);
    }
    // The file contents (tiny), rebuilt each call from the live NIC state.
    let mut content = [0u8; 24];
    let clen = net_content(fspath, &mut content);

    if verb == ninep_abi::NP_READDIR {
        if fspath == b"/" {
            return listing_page(b"ip\nmac\n", offset, want, out);
        }
        return (syscall_abi::FS_ERR_NOT_A_DIRECTORY, 0);
    }
    // Stat: `/` is the directory, `/ip`/`/mac` are files sized by their content.
    // No timestamp (time_valid stays 0). Lets `ls -l /net` show real sizes.
    if verb == ninep_abi::NP_STAT {
        let (size, is_dir) = if fspath == b"/" {
            (0u64, true)
        } else {
            match clen {
                Some(c) => (c as u64, false),
                None => return (syscall_abi::FS_ERR_NOT_FOUND, 0),
            }
        };
        let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
        info[..8].copy_from_slice(&size.to_le_bytes());
        let flags: u32 = if is_dir { ninep_abi::STAT_FLAG_DIR } else { 0 };
        info[ninep_abi::STAT_FLAGS_OFF..ninep_abi::STAT_FLAGS_OFF + 4]
            .copy_from_slice(&flags.to_le_bytes());
        let n = info.len().min(out.len());
        out[..n].copy_from_slice(&info[..n]);
        return (ninep_abi::STAT_INFO_LEN as u64, n);
    }
    let Some(clen) = clen else {
        return (syscall_abi::FS_ERR_NOT_FOUND, 0);
    };
    match verb {
        v if v == ninep_abi::NP_READ_FILE => {
            // Status = the file's real size; data = its first min(size, want) bytes.
            let n = clen.min(want).min(out.len());
            out[..n].copy_from_slice(&content[..n]);
            (clen as u64, n)
        }
        v if v == ninep_abi::NP_READ || v == ninep_abi::NP_READ_AT => {
            let off = offset as usize;
            if off >= clen {
                return (0, 0); // at/past EOF
            }
            let n = (clen - off).min(want).min(out.len());
            out[..n].copy_from_slice(&content[off..off + n]);
            (n as u64, n)
        }
        // /net serves only the read verbs above. Anything else - a write, or
        // one of the fid verbs - has no arm here, and saying so beats the
        // generic error a client renders as "no such file or directory".
        other => {
            log_no_arm(b"/net", other);
            (syscall_abi::FS_ERR_NO_SUCH_VERB, 0)
        }
    }
}

/// The content of a `/net` file into `buf`: `/ip` -> dotted IPv4, `/mac` ->
/// colon-hex MAC. `None` if `fspath` isn't a `/net` file.
fn net_content(fspath: &[u8], buf: &mut [u8]) -> Option<usize> {
    if fspath == b"/ip" {
        let mut text = [0u8; netaddr::IP_TEXT_MAX];
        let n = match our_ip() {
            Some(ip) => netaddr::format_ip(&ip, &mut text),
            None => {
                text[..4].copy_from_slice(b"none");
                4
            }
        };
        buf[..n].copy_from_slice(&text[..n]);
        buf[n] = b'\n';
        Some(n + 1)
    } else if fspath == b"/mac" {
        let mac = unpack_mac(syscall(syscall_abi::NET_MAC, 0));
        let mut n = 0;
        for (i, b) in mac.iter().enumerate() {
            if i > 0 {
                buf[n] = b':';
                n += 1;
            }
            buf[n] = hex_digit(b >> 4);
            buf[n + 1] = hex_digit(b & 0xf);
            n += 2;
        }
        buf[n] = b'\n';
        Some(n + 1)
    } else {
        None
    }
}

fn hex_digit(v: u8) -> u8 {
    if v < 10 {
        b'0' + v
    } else {
        b'a' + (v - 10)
    }
}

/// The `len` bytes of `payload` starting at `off`, clamped to what is actually
/// there, the one way this server slices a wire-supplied range.
///
/// Both numbers come straight off the network. `off` is a `usize` and `len` a
/// `u64`, so the obvious spellings are both wrong in release builds, in
/// different ways:
///
/// - `&payload[off..off + n]` does not clamp the range **START**. A frame with
///   `a0 = 0xFFFF` against a 100-byte payload panics on "range start index out
///   of range", and a panic here kills `netd`, tearing down every live TCP
///   connection, dial slot and export session; repeat it and the per-boot
///   restart cap is gone, taking the network stack down for the boot.
/// - `(off + len as usize).min(payload.len())` **wraps** rather than
///   saturating, so a large `off` can produce an `end` *below* `start`, which
///   panics on a slice whose start clamp looked sufficient.
///
/// Computing the start first and the length from what remains makes
/// `start + n <= payload.len()` true by construction, with no arithmetic that
/// can overflow. Reaching this at all needs a valid MAC, so it is a
/// trusted-peer fault, but a truncated or mis-built frame gets here by
/// accident, which is the likelier way to meet it.
fn wire_slice(payload: &[u8], off: usize, len: u64) -> &[u8] {
    let start = off.min(payload.len());
    let n = (len as usize).min(payload.len() - start);
    &payload[start..start + n]
}

/// What a request's words mean, per verb: the ONE place the export says which
/// verbs carry a path and where, which name a fid, and which it does not serve.
/// Both facts the dispatch needs (does this verb need a session; does it have a
/// path to resolve) derive from this, so they cannot disagree (review of the
/// step-6 PR: the first fold spelled the fid-verb set four ways in this file).
/// All five fid verbs are served since step 7 (`NP_PWRITE`, 2026-09-12); a
/// future ninep-abi fid verb would be added here as `Fid` with its own arm.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A path verb: `a0` = the path length, payload = the path (then data).
    Path,
    /// `NP_OPEN`: `a0` = the `OPEN_*` flags, `a1` = the path length - the
    /// reverse of every other path verb (step 2's trap, found by the host
    /// peer's self-test). Needs a session, since it makes a fid.
    Open,
    /// An op on a fid this session holds: `a0` = the fid, no path at all. The
    /// namespace is not consulted: the fid's tree and path are fsd's, recorded
    /// at open, and resolving a payload the request does not have would land
    /// in the console or `/net` arm by accident.
    Fid,
}

fn shape(verb: u64) -> Shape {
    match verb {
        ninep_abi::NP_OPEN => Shape::Open,
        ninep_abi::NP_PREAD | ninep_abi::NP_PWRITE | ninep_abi::NP_FSTAT | ninep_abi::NP_CLUNK => Shape::Fid,
        _ => Shape::Path,
    }
}

/// The session slot behind client-facing fid `fid`, or the status to refuse
/// with: the shared front half of every op on a fid (`NP_PREAD`, `NP_FSTAT`,
/// `NP_CLUNK`). Three refusals, in this order:
///
/// - a number that is not this session's (out of range, or a free slot) is
///   the bare `FS_ERROR` that fsd and the host peer both answer for the same
///   case - mirrored, not improved, so the three stay comparable
///   (roadmap-fid-verbs.md, step 2's follow-up);
/// - fsd restarted since the fid was opened, so the number is stale, and
///   forwarding it would land on whatever fsd re-issued that number to: the
///   slot is freed and the op refused `FS_ERROR`, BEFORE the uid check (which
///   is about netd's own opener record and would otherwise mask this) and
///   before any forward;
/// - a different user on the same session is refused `FS_ERR_PERM` here,
///   without asking fsd, so the layer that knows which client is asking
///   refuses before forwarding anything. fsd's own wall (`Fid::owner_uid`)
///   answers the same if this is removed, and keeps the fid.
fn session_slot(fids: &mut [SessionFid; SESSION_FIDS], fid: u64, proxy: Proxy) -> Result<usize, u64> {
    let slot = match fid.checked_sub(FID_BASE) {
        Some(i) if (i as usize) < SESSION_FIDS && fids[i as usize].fsd_fid != 0 => i as usize,
        _ => return Err(syscall_abi::FS_ERROR),
    };
    if fids[slot].fsd_gen != fsd_generation() {
        fids[slot] = SessionFid::NONE;
        return Err(syscall_abi::FS_ERROR);
    }
    if fids[slot].opener.uid != proxy.uid {
        return Err(syscall_abi::FS_ERR_PERM);
    }
    Ok(slot)
}

/// Decode a framed NP request and build its framed reply into `out`. See
/// `ninep_abi`'s frame doc: request = `[u32 len][verb][tree][a0..a3][payload]`.
///
/// One dispatch for the path verbs AND the fid verbs (step 6 of
/// docs/roadmap/roadmap-fid-verbs.md folded the latter's own function in,
/// which had re-spelled this preamble a second way): `fids` is the
/// connection's fid table and `session` whether it is one, and the fid verbs
/// are arms of the one match below. `NP_OPEN` opens on fsd and answers with a
/// number of THIS connection's (`FID_BASE` + slot); `NP_PREAD`, `NP_FSTAT` and
/// `NP_CLUNK` forward through that slot. A remote client never names an fsd
/// fid (Decision 2): the table is keyed on the connection, so a number from
/// one session means nothing on another, and closing the session clunks
/// everything in it (`TcpConn`'s `Drop`).
///
/// `proxy` is the remote user, already mapped onto this machine's accounts:
/// it is what every forwarded op carries (`As::Remote`), and what a fid is
/// bound to at open.
#[allow(clippy::too_many_arguments)]
fn build_9p_reply(
    msg: &[u8],
    out: &mut [u8; PREFIX_MAX],
    fids: &mut [SessionFid; SESSION_FIDS],
    session: bool,
    dials: &mut [Option<DialConn>; MAX_DIAL],
    mac: &[u8; 6],
    proxy: Proxy,
    backlog: &mut Backlog,
) -> usize {
    let hdr = ninep_abi::NP_REQ_PAYLOAD as usize; // 48
    // `msg` is the bare NP message (verb at offset 0); framing + auth were
    // stripped by handle_9p/authenticate. Reject a runt.
    if msg.len() < hdr {
        return frame_reply(out, syscall_abi::FS_ERROR, &[]);
    }
    let verb = read_u64(msg, 0);
    let p0 = read_u64(msg, 16) as usize;
    let p1 = read_u64(msg, 24);
    let p2 = read_u64(msg, 32);
    let payload = &msg[hdr..];
    let who = As::Remote(proxy);
    let shape = shape(verb);
    // The fid verbs live on a SESSION only: on a one-shot connection the fid
    // would die with the reply, and "not on this connection" is the rule that
    // refuses NP_RUN on a session, seen from the other side. A per-request
    // client (netd itself, today) therefore sees exactly what it saw before
    // the export had a fid table.
    if matches!(shape, Shape::Open | Shape::Fid) && !session {
        log_no_arm(b"one-shot", verb);
        return frame_reply(out, syscall_abi::FS_ERR_NO_SUCH_VERB, &[]);
    }
    let mut buf = [0u8; EXPORT_CHUNK];
    match shape {
        // --- the ops on a fid (roadmap-fid-verbs.md steps 5, 6 and 7) ---
        // Dispatched HERE, before any path is resolved, so no tree or path is
        // in scope for these arms: an arm that reached for one would not
        // compile (the first fold gave them a placeholder pair, which a
        // copied path arm could have used by accident - review of the step-6
        // PR). `session_slot` is the shared front half: the slot behind the
        // client's number, or the refusal.
        Shape::Fid => {
            let slot = match session_slot(fids, p0 as u64, proxy) {
                Ok(s) => s,
                Err(status) => return frame_reply(out, status, &[]),
            };
            let fsd_fid = fids[slot].fsd_fid;
            return match verb {
                // Read through a fid: a1 = offset, a2 = count. fsd's NP_PREAD
                // answers INLINE (the bytes ride in its reply, as NP_READDIR's
                // do), not through a grant like the path-based NP_READ that
                // read_file_chunk bridges, so the relay is one fsd_call3 and
                // the cap is fsd's inline reply size, the same DATA_INLINE the
                // readdir arm uses. Status = the bytes read (0 at EOF), relayed
                // as fsd answers it: a short read is the client's to continue
                // from, exactly as libc's read() loop does locally. No per-op
                // permission check: the fid was authorized at open, and fsd
                // refuses a read on a fid not opened for it.
                v if v == ninep_abi::NP_PREAD => {
                    let want = (p2 as usize).min(DATA_INLINE);
                    let status = fsd_call3(who, v, 0, fsd_fid, p1, want as u64, &[], &mut buf[..want]);
                    frame_reply(out, status, ok_data(status, &buf))
                }
                // Write through a fid: a1 = offset, a2 = count, payload = the
                // data (count bytes, no path). fsd's NP_PWRITE reads its data
                // from the SENDER's granted buffer (as fsd_write_at does for
                // the path-based NP_WRITE_AT), so this bridges the wire-inline
                // bytes to a local GRANT_READ - the mirror of NP_PREAD's inline
                // read, the other way. Status = bytes written. The fid's open
                // flags are the authorization: fsd refuses NP_PWRITE on a fid
                // not opened for writing (FS_ERR_PERM), which is where a
                // read-only remote fd's write is refused (step 7).
                v if v == ninep_abi::NP_PWRITE => {
                    let data = wire_slice(payload, 0, p2);
                    let status = fsd_pwrite(who, fsd_fid, p1, data);
                    frame_reply(out, status, &[])
                }
                // Stat through a fid. Status = STAT_INFO_LEN, data = the
                // record, as NP_STAT answers for the same path.
                v if v == ninep_abi::NP_FSTAT => {
                    let status = fsd_call(who, v, 0, fsd_fid, 0, &[], &mut buf[..ninep_abi::STAT_INFO_LEN]);
                    frame_reply(out, status, ok_data(status, &buf))
                }
                // Close a fid. Freed whatever fsd answers, with one exception.
                // A fid fsd no longer knows (it restarted) is gone either way,
                // and a slot kept for it would never free. But fsd REFUSES a
                // clunk from a user other than the opener and keeps the fid
                // (its `Fid::owner_uid`), so on that answer the slot is kept
                // too: clearing it would orphan a live fid on fsd under netd's
                // own identity, which nothing could ever reap, and kill the
                // owner's handle on this side. Unreachable past session_slot's
                // uid check; that check is what the export's mutation control
                // removes, and this is what makes that run honest (review of
                // #130).
                v if v == ninep_abi::NP_CLUNK => {
                    let status = fsd_call(who, v, 0, fsd_fid, 0, &[], &mut []);
                    if status != syscall_abi::FS_ERR_PERM {
                        fids[slot] = SessionFid::NONE;
                    }
                    frame_reply(out, status, &[])
                }
                // `shape` answers Fid for exactly the four above. A verb
                // reaching this arm would be a shape/match drift; refuse and
                // log it rather than panic, which would kill netd and every
                // connection it holds.
                v => {
                    log_no_arm(b"export", v);
                    frame_reply(out, syscall_abi::FS_ERR_NO_SUCH_VERB, &[])
                }
            };
        }
        Shape::Open | Shape::Path => {}
    }
    // Resolve the incoming path through netd's export namespace with the shared
    // resolver (cluster Phase 3 - the namespace-aware export): one code path, no
    // per-server prefix special-cases. Unbound -> the boot disk (fsd tree 0); the
    // EXPORT_NS bindings add /proc, /dev/cons, and /net. This is exactly how a
    // local client resolves through *its* namespace.
    let plen = if shape == Shape::Open { p1 as usize } else { p0 };
    let mut pbuf = [0u8; 256];
    let (tree, fspath): (u64, &[u8]) = {
        let path = &payload[..plen.min(payload.len())];
        let resolved = ninep_abi::resolve_ns(EXPORT_NS, path, &mut pbuf);
        // An open of anything but an fsd tree is refused HERE, before the
        // target's own arm sees it: the console and /net have no fid model
        // (here or locally - libc refuses them the same way), and a remote
        // binding would be transitive mounting, which the export does not
        // do. It has to be here and not in those arms, because the /net arm
        // hands its whole /tcp subtree to the dial code before looking at
        // the verb, and an NP_OPEN that reached it was answered by the
        // clone/ctl/data logic with a bare status and no log line (the
        // first fold did exactly that; found by review, pinned by the
        // path gate's non-fsd opens).
        if shape == Shape::Open && !matches!(resolved.target, ninep_abi::NsTarget::Fsd(_)) {
            log_no_arm(b"export", verb);
            return frame_reply(out, syscall_abi::FS_ERR_NO_SUCH_VERB, &[]);
        }
        match resolved.target {
            // The console (/dev/cons) is a different server (CON_TASK): a write verb
            // emits the inline bytes to the console, reads are refused (write-only).
            //
            // `who` is deliberately not consulted here, and the boundary is worth
            // stating rather than leaving as an omission: the console has no
            // permission model on this machine either, so a remote user gets exactly
            // what a local one has - the ability to print. Nothing here reaches the
            // filesystem, which is where identity decides anything.
            ninep_abi::NsTarget::Console => {
                let status = match verb {
                    v if v == ninep_abi::NP_WRITE || v == ninep_abi::NP_WRITE_FILE => {
                        log(wire_slice(payload, p0, p1));
                        0
                    }
                    v if v == ninep_abi::NP_WRITE_AT => {
                        log(wire_slice(payload, p0, p2));
                        0
                    }
                    // Read verbs land here too, and "the console has no arm for
                    // reading" is exactly what this code says - so it is the right
                    // answer for both, not a stretch to cover the write-only case.
                    other => {
                        log_no_arm(b"/dev/cons", other);
                        syscall_abi::FS_ERR_NO_SUCH_VERB
                    }
                };
                return frame_reply(out, status, &[]);
            }
            // /net: this machine's network identity (read-only) AND /net/tcp dial-out
            // (the connection files - read-write). Served by netd itself.
            //
            // Same boundary as the console arm above: `who` is not consulted because
            // dialling is not permission-modelled for local users either. A remote
            // user can therefore open a connection out of this machine's NIC exactly
            // as a local one can. If /net ever grows a per-user policy, it belongs
            // here - and the identity is already in hand for it.
            ninep_abi::NsTarget::NetLocal => {
                let mut ndata = [0u8; 544];
                // readdir/read_file take the result window in a1; read/read_at in a2.
                let want = if verb == ninep_abi::NP_READ || verb == ninep_abi::NP_READ_AT {
                    p2 as usize
                } else {
                    p1 as usize
                };
                // A write's payload follows the path (p1 = data length for the inline
                // write verbs) - the /net/tcp ctl/data writes.
                let data_in: &[u8] = if verb == ninep_abi::NP_WRITE || verb == ninep_abi::NP_WRITE_FILE {
                    wire_slice(payload, p0, p1)
                } else {
                    &[]
                };
                // `offset` is a read's p1, or a listing's start index, its p2.
                let offset = if verb == ninep_abi::NP_READDIR { p2 } else { p1 };
                // No task here holds a slot cloned through the export: its
                // callers are told apart by nothing (docs/ROADMAP.md).
                let (status, dlen) = net_op(verb, &pbuf[..resolved.len], offset, want.min(ndata.len()), data_in, &mut ndata, dials, mac, backlog, Owner::Export, proxy.uid == 0);
                return frame_reply(out, status, &ndata[..dlen]);
            }
            // A remote binding in the export namespace would be transitive mounting -
            // not bound today, so this can't occur; refuse defensively.
            ninep_abi::NsTarget::Remote(_) => {
                return frame_reply(out, syscall_abi::FS_ERR_NO_SUCH_VERB, &[]);
            }
            // A local fsd tree (the boot disk, /proc, or a mounted partition).
            ninep_abi::NsTarget::Fsd(t) => (t as u64, &pbuf[..resolved.len]),
        }
    };

    match verb {
        v if v == ninep_abi::NP_READDIR => {
            // The inline verbs (readdir / read_file) are capped at fsd's inline
            // reply size (FS_DATA_MAX 512); fsd rejects a larger `want`.
            let want = (p1 as usize).min(DATA_INLINE);
            // p2 is the page's start index, forwarded to fsd.
            let status = list_dir(who, fspath, tree, p2, &mut buf[..want]);
            frame_reply(out, status, ok_data(status, &buf))
        }
        v if v == ninep_abi::NP_READ || v == ninep_abi::NP_READ_AT => {
            let want = (p2 as usize).min(buf.len());
            let status = read_file_chunk(who, fspath, tree, p1, &mut buf[..want]);
            frame_reply(out, status, ok_data(status, &buf))
        }
        v if v == ninep_abi::NP_READ_FILE => {
            // Status = the file's real size; data = its first min(size, want) bytes.
            let want = (p1 as usize).min(DATA_INLINE);
            let size = stat_size(who, fspath, tree);
            if size >= syscall_abi::FS_ERR_MIN {
                return frame_reply(out, size, &[]);
            }
            let n = read_file_chunk(who, fspath, tree, 0, &mut buf[..want]);
            frame_reply(out, size, ok_data(n, &buf))
        }
        // Stat: relay to fsd; status = STAT_INFO_LEN, data = the fixed record
        // (size/dir-flag/mtime, plus mode/owner when the remote fs models it).
        // Lets `ls -l` work across a remote mount, not just on the local disk.
        v if v == ninep_abi::NP_STAT => {
            let status = fsd_call(
                who,
                ninep_abi::NP_STAT,
                tree,
                fspath.len() as u64,
                0,
                fspath,
                &mut buf[..ninep_abi::STAT_INFO_LEN],
            );
            frame_reply(out, status, ok_data(status, &buf))
        }
        // --- write / mutate verbs (cluster Phase 2: read+write) ---
        // Path-only ops: the path is the whole payload, no data. (A write under
        // /proc routes to the read-only proc tree and is refused there.)
        v if v == ninep_abi::NP_TOUCH
            || v == ninep_abi::NP_MKDIR
            || v == ninep_abi::NP_RMDIR
            || v == ninep_abi::NP_RM =>
        {
            let status = fsd_call(who, v, tree, fspath.len() as u64, 0, fspath, &mut []);
            frame_reply(out, status, &[])
        }
        // chmod: a1 = mode. chown: a1 = uid, a2 = gid (u64::MAX = unchanged).
        // Path-only scalars, so relay straight through (fsd degrades to
        // FS_ERR_NOT_SUPPORTED on a non-ext2 tree, same as locally).
        v if v == ninep_abi::NP_CHMOD => {
            let status = fsd_call(who, v, tree, fspath.len() as u64, p1, fspath, &mut []);
            frame_reply(out, status, &[])
        }
        v if v == ninep_abi::NP_CHOWN => {
            let status = fsd_call3(who, v, tree, fspath.len() as u64, p1, p2, fspath, &mut []);
            frame_reply(out, status, &[])
        }
        // Rename: payload is src (p0 bytes) then dst (p1 bytes), inline; fsd's
        // NP_MV takes exactly that. Only the disk (tree 0) mounts are writable, so
        // the payload (with its original, unstripped paths) is passed as-is.
        v if v == ninep_abi::NP_MV => {
            let both = p0.saturating_add(p1 as usize).min(payload.len());
            let status = fsd_call(who, ninep_abi::NP_MV, tree, p0 as u64, p1, &payload[..both], &mut []);
            frame_reply(out, status, &[])
        }
        // Full create/overwrite: wire payload is path (p0) then data (p1),
        // inline. Relay as fsd's inline NP_WRITE_FILE - same create/overwrite
        // semantics for a <=512 chunk, no grant needed (0 data = truncate).
        v if v == ninep_abi::NP_WRITE || v == ninep_abi::NP_WRITE_FILE => {
            let both = p0.saturating_add(p1 as usize).min(payload.len());
            let status = fsd_call(who, ninep_abi::NP_WRITE_FILE, tree, p0 as u64, p1, &payload[..both], &mut []);
            frame_reply(out, status, &[])
        }
        // Offset write: wire payload is path (p0) then data (p2 bytes) at offset
        // p1. fsd's NP_WRITE_AT is grant-only, so bridge wire-inline -> a local
        // GRANT_READ buffer (the mirror of read_file_chunk's GRANT_WRITE).
        v if v == ninep_abi::NP_WRITE_AT => {
            let data = wire_slice(payload, p0, p2);
            let status = fsd_write_at(who, fspath, tree, p1, data);
            frame_reply(out, status, &[])
        }
        // --- NP_OPEN (roadmap-fid-verbs.md step 5): the one fid verb with a
        // path, resolved above like any other path verb's (a1 bytes; a0 = the
        // OPEN_* flags), and refused above for any target but an fsd tree.
        // The ops on the fid it makes are dispatched before resolution. ---
        v if v == ninep_abi::NP_OPEN => {
            // A free slot BEFORE asking fsd, so a refusal here never leaves a
            // fid open on fsd that nothing would clunk.
            let Some(slot) = fids.iter().position(|f| f.fsd_fid == 0) else {
                return frame_reply(out, syscall_abi::FS_ERR_BUSY, &[]);
            };
            // Read fsd's generation BEFORE the open, not after, and the
            // ordering is deliberate against the race it looks like a bug for
            // (review of #129): there is no atomic "open and report the
            // generation", so whichever side the read lands, an fsd restart in
            // the window is recorded wrong - and the two directions are not
            // equally bad. Reading before means a restart between here and the
            // open landing records the OLD gen against a fid on the new one, so
            // a later op sees a mismatch and refuses a LIVE fid: the client
            // re-opens, harmless. Reading after would record the NEW gen
            // against a fid opened on the old, now-wiped fsd, so a later op
            // sees a match and forwards a stale number fsd may have REISSUED -
            // the exact aliasing this guard exists to stop. The guard must fail
            // toward false-dead, never false-live. No restart (the real case):
            // the gen is stable across both calls, so the recorded value is the
            // open's.
            //
            // The false-dead direction has a cost worth naming: a restart in
            // the window leaves the fid open on the NEW fsd under netd's own,
            // still live identity, and nothing clunks it (every later op and
            // Drop treat the mismatch as "fsd forgot it"), so fsd's reaper
            // cannot free it until netd itself restarts. One fid per such
            // window, and the window is one round trip during an fsd restart;
            // clunking on mismatch would reintroduce the aliasing, so the leak
            // is accepted (review of #130).
            let gen = fsd_generation();
            let status = fsd_call(who, v, tree, p0 as u64, fspath.len() as u64, fspath, &mut []);
            if status >= syscall_abi::FS_ERR_MIN {
                return frame_reply(out, status, &[]);
            }
            fids[slot] = SessionFid { fsd_fid: status, opener: proxy, fsd_gen: gen };
            frame_reply(out, FID_BASE + slot as u64, &[])
        }
        // A path verb this export has no arm for: whatever ninep-abi defines
        // next. (A served fid verb on a one-shot connection is refused above,
        // logged `one-shot: no arm` so the two refusals read apart.)
        //
        // NOT `FS_ERROR`, which is what this answered until 2026-09-05. Clients
        // render `FS_ERROR` as "no such file or directory" - a message about a
        // path, for a request whose path was fine - and that has already cost
        // one debugging session (a missing NP_STAT was recorded in the roadmap
        // for days as a guest-side path-resolution bug). The code says THAT a
        // verb is missing; only this log says WHICH, so it is not optional.
        v => {
            log_no_arm(b"export", v);
            frame_reply(out, syscall_abi::FS_ERR_NO_SUCH_VERB, &[])
        }
    }
}

/// Data slice for a status that is a byte count (0..FS_ERR_MIN); empty on an
/// error status.
fn ok_data(status: u64, buf: &[u8]) -> &[u8] {
    if status < syscall_abi::FS_ERR_MIN {
        &buf[..(status as usize).min(buf.len())]
    } else {
        &[]
    }
}

/// Relay an offset-write to fsd, bridging the wire's inline data to fsd's
/// grant-based `NP_WRITE_AT` (cluster Phase 2): copy `data` into a local buffer,
/// `GRANT_READ` it to fsd, then issue `NP_WRITE_AT(pathlen, offset, datalen)` -
/// the exact mirror of `read_file_chunk`'s `GRANT_WRITE` read bridge, the other
/// way. `data.len()` is bounded by `NP_REMOTE_CHUNK` (the client's inline cap).
/// Returns fsd's status (0, or an `FS_ERR_*`/`TASK_ERR_*` code).
fn fsd_write_at(who: As, path: &[u8], tree: u64, offset: u64, data: &[u8]) -> u64 {
    if data.is_empty() {
        return 0;
    }
    let mut dbuf = [0u8; ninep_abi::NP_REMOTE_CHUNK];
    let dlen = data.len().min(dbuf.len());
    dbuf[..dlen].copy_from_slice(&data[..dlen]);
    let granted = syscall4(
        syscall_abi::GRANT,
        syscall_abi::FSD_TASK,
        dbuf.as_ptr() as u64,
        dlen as u64,
        syscall_abi::GRANT_READ,
    );
    if granted != 0 {
        return syscall_abi::FS_ERROR;
    }
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&ninep_abi::NP_WRITE_AT.to_le_bytes());
    req[8..16].copy_from_slice(&tree.to_le_bytes()); // 0 = disk; NS_PROC_TREE = /proc
    req[16..24].copy_from_slice(&(path.len() as u64).to_le_bytes()); // p0: path len
    req[24..32].copy_from_slice(&offset.to_le_bytes()); // p1: offset
    req[32..40].copy_from_slice(&(dlen as u64).to_le_bytes()); // p2: data len
    req[40..48].copy_from_slice(&who.word().to_le_bytes()); // a3: WHO this is for
    let end = HDR + path.len();
    if end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..end].copy_from_slice(path);
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed >= syscall_abi::FS_ERR_MIN {
        return packed;
    }
    if (packed & 0xffff_ffff) < 8 {
        return syscall_abi::FS_ERROR;
    }
    read_u64(&reply, 0)
}

/// Relay a write through a fid to fsd (step 7): the mirror of `fsd_write_at`
/// for a fid rather than a path. Copy `data` into a local buffer, `GRANT_READ`
/// it to fsd, then issue `NP_PWRITE(a0 = fid, a1 = offset, a2 = datalen)` with
/// no path payload - fsd's fid table already knows the file, and its
/// `handle_fid_op` `SAFECOPY`s the data from this granted buffer. `data.len()`
/// is bounded by `NP_REMOTE_CHUNK` (the client's inline cap). Returns fsd's
/// status (bytes written, or an `FS_ERR_*`/`TASK_ERR_*` code) - `FS_ERR_PERM`
/// when the fid was not opened for writing, which is where a read-only remote
/// fd's write is refused.
fn fsd_pwrite(who: As, fsd_fid: u64, offset: u64, data: &[u8]) -> u64 {
    // Reject an over-cap write rather than silently truncating it: the client
    // caps a chunk at NP_REMOTE_CHUNK, so a larger `data` is a wire fault or a
    // cap drift (FS_DATA_MAX and NP_REMOTE_CHUNK are independent constants), and
    // a short write reported as success is the well-formed-wrong-answer this
    // project keeps a postmortem about (review of the step-7 PR).
    if data.len() > ninep_abi::NP_REMOTE_CHUNK {
        return syscall_abi::FS_ERROR;
    }
    let mut dbuf = [0u8; ninep_abi::NP_REMOTE_CHUNK];
    let dlen = data.len();
    dbuf[..dlen].copy_from_slice(&data[..dlen]);
    let granted = syscall4(
        syscall_abi::GRANT,
        syscall_abi::FSD_TASK,
        dbuf.as_ptr() as u64,
        dlen as u64,
        syscall_abi::GRANT_READ,
    );
    if granted != 0 {
        return syscall_abi::FS_ERROR;
    }
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&ninep_abi::NP_PWRITE.to_le_bytes());
    // tree (a8) is ignored for a fid op - the fid carries its own tree.
    req[16..24].copy_from_slice(&fsd_fid.to_le_bytes()); // a0: fid
    req[24..32].copy_from_slice(&offset.to_le_bytes()); // a1: offset
    req[32..40].copy_from_slice(&(dlen as u64).to_le_bytes()); // a2: data len
    req[40..48].copy_from_slice(&who.word().to_le_bytes()); // a3: WHO this is for
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        HDR as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed >= syscall_abi::FS_ERR_MIN {
        return packed;
    }
    if (packed & 0xffff_ffff) < 8 {
        return syscall_abi::FS_ERROR;
    }
    read_u64(&reply, 0)
}

/// Frame a reply into `out`: `[u32 len (LE)][status:u64][data]`, `len` = the
/// bytes after the prefix (8 + data). Returns the total byte count written.
fn frame_reply(out: &mut [u8], status: u64, data: &[u8]) -> usize {
    let cap = out.len().saturating_sub(ninep_abi::NP_NET_LEN_PREFIX + 8);
    let dlen = data.len().min(cap);
    let body = 8 + dlen;
    out[0..4].copy_from_slice(&(body as u32).to_le_bytes());
    out[4..12].copy_from_slice(&status.to_le_bytes());
    out[12..12 + dlen].copy_from_slice(&data[..dlen]);
    12 + dlen
}

fn start_response(c: &mut TcpConn, request: &[u8]) {
    let head = is_head(request);

    c.prefix_off = 0;
    c.file = false;
    c.read_off = 0;
    c.eof = false;
    c.fin_sent = false;

    // Only GET and HEAD are supported; any other method -> 405 (with the
    // Allow header those two require). Checked before touching the path, so an
    // unsupported method never reaches fsd. 405 has a body, so - unlike the
    // other early responses - the HEAD-trim below doesn't apply (an
    // unsupported method is by definition not HEAD).
    if !head && !request.starts_with(b"GET ") {
        set_prefix(c, RESP_405);
        return;
    }

    let mut pathbuf = [0u8; PATH_MAX];
    let path = parse_path(request, &mut pathbuf);
    let path: &[u8] = if path.is_empty() { b"/" } else { path };

    // A file? (stat succeeds and returns a size.)
    // ANONYMOUS, not netd. An HTTP request carries no identity, and the
    // authority it gets must reflect that: `nobody` sees the `other` triad, so a
    // root-owned 0600 file is refused here rather than served by fsd's root
    // bypass. (Unchanged on FAT32/exFAT, which model no mode at all.)
    let size = stat_size(As::Anonymous, path, 0);
    if size < syscall_abi::FS_ERR_MIN {
        // 200 header (Content-Type by extension, Content-Length = size), then
        // the body streamed from offset 0.
        c.prefix_len = build_200_header(&mut c.prefix, content_type(path), size);
        c.file = true;
        c.path_len = path.len().min(PATH_MAX);
        c.path[..c.path_len].copy_from_slice(&path[..c.path_len]);
    } else if size == syscall_abi::TASK_ERR_NO_SUCH_TASK || size == syscall_abi::NO_FS {
        // No filesystem / no server -> 503 (don't bother trying a listing).
        set_prefix(c, RESP_503);
    } else {
        // A directory? (list succeeds.) Build a browsable HTML index.
        let mut names = [0u8; syscall_abi::FS_DATA_MAX as usize];
        // The first page only: the index lives in one response buffer, so a
        // directory longer than a page is shown as far as its first page
        // goes, a run with no gaps since listings page (2026-10-16), and says
        // so: a one-byte window at the next start answers FS_ERROR while an
        // entry remains (no entry fits one byte) and 0 at the end.
        let listed = list_dir(As::Anonymous, path, 0, 0, &mut names);
        if listed < syscall_abi::FS_ERR_MIN {
            let page = &names[..listed as usize];
            let more = ninep_abi::readdir_next(0, page)
                .is_some_and(|next| list_dir(As::Anonymous, path, 0, next, &mut [0u8; 1]) == syscall_abi::FS_ERROR);
            c.prefix_len = build_listing(path, page, more, &mut c.prefix);
        } else if size == syscall_abi::FS_ERR_PERM || listed == syscall_abi::FS_ERR_PERM {
            // It exists; anonymous just may not have it. 403, not 404 - saying
            // "not found" about a file that is there is the kind of small lie
            // that costs an operator an hour.
            set_prefix(c, RESP_403);
        } else {
            // Neither a file nor a directory.
            set_prefix(c, RESP_404);
        }
    }

    // HEAD: identical headers to the GET, no body. Trim the prefix to just the
    // header block (through the first CRLFCRLF - true for every response here,
    // file 200 / listing / 404 / 503) and stream no file body. Correct for all
    // response kinds, since a listing/error keeps its body in the prefix.
    if head {
        c.prefix_len = header_end(&c.prefix[..c.prefix_len]);
        c.file = false;
    }
}

/// Whether the request is an HTTP `HEAD` (headers only, no body). Methods are
/// uppercase; a non-GET/HEAD method gets a 405 (see `start_response`).
fn is_head(request: &[u8]) -> bool {
    request.starts_with(b"HEAD ")
}

/// Byte offset just past the end of the HTTP header block (the first
/// `\r\n\r\n`), or the whole length if none is found (shouldn't happen - every
/// response this server builds ends its headers that way).
fn header_end(buf: &[u8]) -> usize {
    let mut i = 0;
    while i + 4 <= buf.len() {
        if buf[i] == b'\r' && buf[i + 1] == b'\n' && buf[i + 2] == b'\r' && buf[i + 3] == b'\n' {
            return i + 4;
        }
        i += 1;
    }
    buf.len()
}

/// Copy a complete fixed response (404/503) into the connection's prefix
/// buffer.
fn set_prefix(c: &mut TcpConn, bytes: &[u8]) {
    let n = bytes.len().min(PREFIX_MAX);
    c.prefix[..n].copy_from_slice(&bytes[..n]);
    c.prefix_len = n;
}

// --- naming the caller ------------------------------------------------------
//
// Both directions of the cluster's per-user identity bottom out in the account
// database, and both go through the shared `accounts` crate so a cluster caller
// is resolved by exactly the rules `login`, `su` and `id` use:
//
// - **Outbound** (this machine is asking): `caller_name` turns the local
//   sender's uid into the name that goes in the auth header.
// - **Inbound** (this machine is serving): `map_user` turns a name from the
//   header into ids in *our* `/etc/passwd`, or refuses.

/// Feed every line of `path` to `f`, stopping early when it returns `true`
/// (which this then returns).
///
/// STREAMED, not read whole. A whole-file read reports `0` on overflow, so a
/// database larger than the buffer would silently read as empty - which for
/// `/etc/shadow` once meant every account, root included, locked out. The same
/// trap is one buffer away here. Streaming also keeps netd's stack small: this
/// is the task whose 40 KB has hit the guard page five times, so a 512-byte
/// chunk plus a 128-byte line beats a 2 KB whole-file buffer - in a frame that
/// finishes before the request and response buffers go live.
///
/// A line too long for the buffer is skipped rather than truncated: a prefix of
/// an account line could match the wrong account.
#[inline(never)]
fn for_each_line(path: &[u8], mut f: impl FnMut(&[u8]) -> bool) -> LineScan {
    const CHUNK: usize = 512;
    let mut chunk = [0u8; CHUNK];
    let mut line = [0u8; 128];
    let mut ll = 0usize;
    let mut overlong = false;
    let mut off = 0u64;
    loop {
        // FirstParty: reading the account database is netd's own business, not
        // the caller's - the caller is precisely what it is being read to learn.
        let r = read_file_chunk(As::FirstParty, path, 0, off, &mut chunk);
        if r >= syscall_abi::FS_ERR_MIN {
            // A read failure is NOT "no such user", and the two KINDS of failure
            // are not the same either. `NO_FS` and a `TASK_ERR_*` from an `fsd`
            // restart clear on their own, so reporting them as a refusal sends
            // the operator after the cluster identity for something that would
            // have succeeded a moment later. An absent `/etc/passwd` never
            // clears, so inviting a retry for THAT is the mirror mistake.
            // `transient_fs_failure` is the same classifier `load_auth` retries
            // on, so the two cannot drift apart.
            return if transient_fs_failure(r) {
                LineScan::Unreadable
            } else {
                LineScan::NoDatabase
            };
        }
        let n = (r as usize).min(CHUNK);
        off += n as u64;
        for &b in &chunk[..n] {
            match b {
                b'\n' => {
                    if !overlong && ll > 0 && f(&line[..ll]) {
                        return LineScan::Found;
                    }
                    ll = 0;
                    overlong = false;
                }
                b'\r' => {}
                _ if ll < line.len() => {
                    line[ll] = b;
                    ll += 1;
                }
                _ => overlong = true,
            }
        }
        if n < CHUNK {
            break;
        }
    }
    if !overlong && ll > 0 && f(&line[..ll]) {
        LineScan::Found
    } else {
        LineScan::NotFound
    }
}

/// What a scan of an account file actually concluded. Three outcomes, because
/// two of them are refusals for opposite reasons: `NotFound` is an answer (this
/// machine has no such account, refuse and mean it), `Unreadable` is the absence
/// of one (ask again).
#[derive(Clone, Copy, PartialEq)]
enum LineScan {
    /// The callback accepted a line.
    Found,
    /// Every line was read; none matched.
    NotFound,
    /// The file could not be read at all, and RETRYING MAY HELP - no filesystem
    /// mounted yet, or `fsd` restarted mid-scan.
    Unreadable,
    /// The file could not be read at all, and retrying will NOT help - it is
    /// absent, or is a directory, or the read was refused.
    ///
    /// Split out because folding it into [`LineScan::Unreadable`] made every
    /// caller invite a retry that could never succeed. A machine with no
    /// `/etc/passwd` is a SUPPORTED state (`login` documents its root-session
    /// fallback for exactly that), so this is reachable by configuration, not
    /// only by breakage: the far side was told "no filesystem, try again" about
    /// a disk that is mounted and a file that will never appear.
    NoDatabase,
}

/// Strip a fixed-width header name's NUL padding.
fn trim_nul(b: &[u8]) -> &[u8] {
    let mut n = b.len();
    while n > 0 && b[n - 1] == 0 {
        n -= 1;
    }
    &b[..n]
}

/// The name of the user whose request we are forwarding, from **this** machine's
/// `/etc/passwd`. `false` if there is no name to be had.
///
/// The uid comes from `SENDER_ID` - the credential the kernel bound when the
/// client sent its request, not whoever occupies that slot by now. Reading it is
/// safe anywhere before the TCP exchange, because only an *unfiltered* receive
/// replaces the captured credential and every call this makes to `fsd` is a
/// `MSG_CALL` (a filtered one). It is NOT safe after the exchange begins, which
/// is why both callers resolve the name first.
#[inline(never)]
fn caller_name(out: &mut [u8; ninep_abi::NP_NAME_LEN]) -> LineScan {
    let packed = syscall4(syscall_abi::SENDER_ID, 0, 0, 0, 0);
    if packed == syscall_abi::GET_ID_ERR {
        return LineScan::NotFound;
    }
    let uid = packed as u32;
    for_each_line(b"/etc/passwd", |line| match accounts::find_user_by_uid(line, uid) {
        // A name too long for the header cannot cross the cluster, and must not
        // cross TRUNCATED - a prefix could name a different account over there.
        Some(a) if !a.name.is_empty() && a.name.len() <= out.len() => {
            out[..a.name.len()].copy_from_slice(a.name);
            true
        }
        _ => false,
    })
}

/// Resolve a remote caller's **name** through this machine's `/etc/passwd`.
/// `None` when there is no such account here, which the caller must treat as a
/// refusal.
///
/// This is where "name, not number" earns itself: the two nodes have independent
/// databases, so uid 1000 need not be the same person on both. Resolving the
/// name locally means our permission model applies to *our* idea of who that
/// is, and an account we have never heard of gets nothing rather than silently
/// landing on whoever holds that number here.
///
/// No cache: this costs a few local IPC round trips per remote operation,
/// against a network round trip that dominates them. A cache would also have to
/// answer when it goes stale relative to `useradd`/`usermod`, and a wrong answer
/// there is a misauthorization. If the cost ever matters, that is the question
/// to answer first.
///
/// CALLED BY [`admit`] ALONE. Until user-keys step 7 the root squash was this
/// function's required parameter, so that no inbound path could resolve a
/// name without deciding it; the decision now has four rules (ninep-abi,
/// "User credentials"), and the property is kept by there being ONE inbound
/// resolver, `admit`, which calls this and then decides.
#[inline(never)]
fn find_account(who: &[u8; ninep_abi::NP_NAME_LEN]) -> Result<Proxy, Refused> {
    let name = trim_nul(who);
    if name.is_empty() {
        return Err(Refused::Scan(LineScan::NotFound));
    }
    let mut found: Option<Proxy> = None;
    let scan = for_each_line(b"/etc/passwd", |line| match accounts::find_user_by_name(line, name) {
        Some(a) => {
            found = Some(Proxy { uid: a.uid, gid: a.gid });
            true
        }
        None => false,
    });
    // An id too large for the identity word cannot be carried, and truncating it
    // would authorize a different account. Refuse instead.
    match found.filter(|p| ninep_abi::proxy_id(p.uid, p.gid).is_some()) {
        Some(p) => Ok(p),
        // A scan that could not read the file has not established that the
        // account is absent - only that we cannot tell, and there are two ways
        // of not telling. PROPAGATED, not flattened: this arm was
        // `scan == LineScan::Unreadable`, so a third answer collapsed into
        // "no such account" one level ABOVE the code that distinguishes them,
        // and a correctly-named caller was called a stranger because THIS
        // machine has no account database. Found by running it against a node
        // with no `/etc/passwd`, not by reading it.
        None if scan != LineScan::Found => Err(Refused::Scan(scan)),
        None => Err(Refused::Scan(LineScan::NotFound)),
    }
}

/// Why [`admit`] would not act as a remote caller's claimed user.
#[derive(Clone, Copy)]
enum Refused {
    /// The account scan's own answer: no such account, or no database to ask.
    Scan(LineScan),
    /// The account resolves to uid 0 or gid 0, the peer is not trusted with
    /// root, and the request carries no credential of root's that verifies
    /// (root squash, rule 1).
    RootSquash,
    /// The credential block is truncated, of an unknown kind, or of a known
    /// kind with the wrong length.
    Credential,
    /// The user is registered here and the request carries no credential.
    NoCredential,
    /// The user is registered here and the credential does not verify.
    BadCredential,
    /// The registry's line for the user is broken, two lines disagree, or the
    /// registry was not read whole: never read as "unregistered".
    Registry,
    /// The registry could not be read just now (no disk mounted yet, `fsd`
    /// restarting): refused, and answered `NO_FS`, as an unreadable
    /// `/etc/passwd` is, because a retry may succeed and "authentication
    /// failed" would send the operator to the keys.
    RegistryUnreadable,
}

/// The run a claim was served under by rule 2 (Decision 7): the parked
/// `NP_RUN`'s caller and call, which no other park shares. A keyed session
/// opened under the rule carries it, and dies with the run.
#[derive(Clone, Copy, PartialEq)]
struct RunTag {
    caller: u64,
    call: u64,
}

/// The export's policy (ninep-abi's normative block, "User credentials"),
/// for every inbound claim, `AUTHNP03` and `AUTHNP05` alike, single requests
/// and keyed sessions' openers alike: who the request runs as, and the run it
/// was served under if rule 2 served it; or why not. The rules in the
/// block's order, the first that applies deciding:
///
/// 0. A credential block that cannot be read refuses the request.
/// 1. Root-equivalent (uid 0 or gid 0): served if the peer's `authorized`
///    line has the `root` flag, whether or not root is registered, the
///    credential unread; otherwise only with root's credential, root
///    registered. A run in flight never lifts this.
/// 2. Decision 7: this node has an `NP_RUN` in flight to the calling machine
///    as this user: served on the machine's word, the credential unread, and
///    bound to the run (asked after 3 and 4 so that only a claim nothing but
///    the run would let in is bound; see below).
/// 3. Registered: served only with a kind-1 credential that verifies.
/// 4. Unregistered: served on the machine's word, the credential unread. A
///    broken registry line is not "unregistered": refused.
#[inline(never)]
fn admit(auth: &Auth, a: &Authenticated, runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held) -> Result<(Proxy, Option<RunTag>), Refused> {
    if matches!(a.cred, Cred::Bad) {
        return Err(Refused::Credential);
    }
    let p = find_account(&a.name)?;
    let name = trim_nul(&a.name);
    let attested = |look: clusterkeys::UserLookup| match (look, &a.cred) {
        (clusterkeys::UserLookup::Registered(key), Cred::UserSig(sig)) => user_sig_verifies(auth, &key, a, sig),
        _ => false,
    };
    if p.uid == 0 || p.gid == 0 {
        // The flag first, then the registry only when there is a credential
        // to check against it: an uncredentialed claim from an unflagged peer
        // is refused without a read. A registry that cannot be read leaves
        // root unattested, which is the squash.
        if a.peer_root {
            return Ok((p, None));
        }
        let by_credential = matches!(a.cred, Cred::UserSig(_))
            && matches!(registry_lookup(name), Some(look) if attested(look));
        return if by_credential { Ok((p, None)) } else { Err(Refused::RootSquash) };
    }
    // Rules 3 and 4 are asked BEFORE rule 2 is consulted, though rule 2 comes
    // first in the block: the set of claims served is the same either way,
    // since rule 2 serves whatever the registry says, but a session is BOUND
    // to a run only when the run is the one reason it was let in. Asked the
    // other way round, an unregistered user's session, or one opened with a
    // credential that verifies, was bound to an unrelated run in flight and
    // torn down when that run ended (the medium review of step 7).
    let refused = match registry_lookup(name) {
        None => Refused::RegistryUnreadable,
        Some(clusterkeys::UserLookup::Broken) => Refused::Registry,
        Some(clusterkeys::UserLookup::Unregistered) => return Ok((p, None)),
        Some(look @ clusterkeys::UserLookup::Registered(_)) => match a.cred {
            Cred::None => Refused::NoCredential,
            _ if attested(look) => return Ok((p, None)),
            _ => Refused::BadCredential,
        },
    };
    match run_in_flight(runs, held, &a.caller_key, &a.name) {
        Some(run) => Ok((p, Some(run))),
        None => Err(refused),
    }
}

/// What `/etc/cluster/users` says of `name`, read NOW (see `USERS_MAX` for
/// why it is not held), by clusterkeys' `lookup_user`: an absent file
/// registers nobody; a file that cannot be read, or is past `USERS_MAX`, is
/// broken for every name, never "unregistered". Its own frame, so the read
/// buffer is transient and below `admit` alone.
/// `None` when it cannot be read just now (a transient failure), for the
/// caller to answer `NO_FS`; any other failure is broken for every name.
#[inline(never)]
fn registry_lookup(name: &[u8]) -> Option<clusterkeys::UserLookup> {
    let mut buf = [0u8; USERS_MAX + 1];
    match read_registry(&mut buf) {
        Registry::Absent => Some(clusterkeys::UserLookup::Unregistered),
        Registry::Read(n, whole) => Some(clusterkeys::lookup_user(&buf[..n], name, whole)),
        Registry::Transient => None,
        Registry::Unreadable => Some(clusterkeys::UserLookup::Broken),
    }
}

/// One read of the registry, as clusterkeys needs it judged.
enum Registry {
    /// `FS_ERR_NOT_FOUND`: no file, so nobody is registered.
    Absent,
    /// `n` bytes read, and whether that is the whole file.
    Read(usize, bool),
    /// A failure a retry may clear (`transient_fs_failure`, the classifier
    /// `load_auth` retries on).
    Transient,
    /// Any other failure. Not knowing is not "nobody registered".
    Unreadable,
}

/// Read `/etc/cluster/users` into `buf` (`USERS_MAX + 1` bytes), read on
/// until a read answers 0 or the buffer is full, since fsd may deliver fewer
/// bytes than asked without being at the end (`read_file_chunk`). WHOLE only
/// when a read answered 0 within `USERS_MAX`: a full buffer means a byte past
/// the cut. A failure part way is a failure, never a short file.
fn read_registry(buf: &mut [u8; USERS_MAX + 1]) -> Registry {
    let mut n = 0usize;
    loop {
        let r = read_file_chunk(As::FirstParty, USERS_PATH, 0, n as u64, &mut buf[n..]);
        if r == syscall_abi::FS_ERR_NOT_FOUND && n == 0 {
            return Registry::Absent;
        }
        if r >= syscall_abi::FS_ERR_MIN {
            return if transient_fs_failure(r) { Registry::Transient } else { Registry::Unreadable };
        }
        if r == 0 {
            return Registry::Read(n, true);
        }
        n = (n + r as usize).min(buf.len());
        if n == buf.len() {
            return Registry::Read(USERS_MAX, false);
        }
    }
}

/// Whether `sig` is `key`'s kind-1 signature over this request:
/// `user_sig_input` of the header's nonce, name and calling key, THIS
/// export's own public key, and the SHA-512 of the message as received.
/// Its own frame, so the input and the hash state are not resident in
/// `handle_9p`'s.
#[inline(never)]
fn user_sig_verifies(auth: &Auth, key: &[u8; clusterkeys::KEY_LEN], a: &Authenticated, sig: &[u8; ninep_abi::NP_CRED_USER_SIG_LEN]) -> bool {
    // `accepts_signed` required an identity to reach here; no identity is
    // no export key to bind to, so nothing verifies.
    let Some(id) = auth.signing.as_ref() else { return false };
    let hash = ed25519::sha512(a.msg);
    let input = ninep_abi::user_sig_input(&a.nonce, &a.name, &a.caller_key, &id.key.public(), &hash);
    ed25519::verify(key, &input, sig)
}

/// Decision 7's anchor: the `NP_RUN` this node has in flight to the machine
/// holding `caller_key` as `name`, if any. The run's peer is the
/// `authorized` line for the address it dialled, resolved at the park
/// (`park_run`, into `Parked::expect_key`); a run to an address no line names
/// has no anchor (all zeros) and lets nothing in. "In flight" is the parked
/// slot: it is freed when the run ends, and with it the rule. At most one
/// matches: `park_run` refuses a second run while one is in flight.
fn run_in_flight(runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held, caller_key: &[u8; ninep_abi::NP_PUBKEY_LEN], name: &[u8; ninep_abi::NP_NAME_LEN]) -> Option<RunTag> {
    runs.iter().flatten().filter_map(|r| r.parked.as_ref()).find_map(|pk| {
        (run_counts(pk, held) && anchored(&pk.expect_key) && &pk.expect_key == caller_key && &pk.who == name)
            .then_some(RunTag { caller: pk.caller, call: pk.call })
    })
}

/// Whether the run `tag` names is still in flight.
fn run_live(runs: &[Option<RemoteConn>; MAX_REMOTE], held: &held::Held, tag: RunTag) -> bool {
    runs.iter().flatten().filter_map(|r| r.parked.as_ref())
        .any(|pk| run_counts(pk, held) && pk.caller == tag.caller && pk.call == tag.call)
}

/// Whether a parked request is a `cpu` run that still counts as in flight:
/// one sent with its user's credential counts only while a live login holds
/// that user's key (`Held::holds_live`, asked here, not after the idle pass),
/// so Decision 7's window closes the moment the user goes, in the same pass
/// (Hans, 2026-11-09). A run sent without one is unaffected: its user was
/// never attested, and the far side served it on the machine's word.
fn run_counts(pk: &Parked, held: &held::Held) -> bool {
    pk.verb == ninep_abi::NP_RUN && held.stands(&pk.standing)
}

/// WHO a call to `fsd` is made on behalf of - a **required parameter** of every
/// one of the helpers below, and the reason a remote request can no longer
/// reach `fsd` with `netd`'s own root authority.
///
/// It is a parameter rather than a wrapper function, and that is the whole
/// design. An earlier attempt attached identity with opt-in `_as` twins and
/// wrote down the invariant *"is every export-path call proxied? - one grep."*
/// One path (`fsd_write_at`) was simply forgotten, so remote `cp`, `>>` and
/// `writeat` ran as root, and the grep never saw it because it searched for the
/// helper names that were known rather than for the property. A required
/// parameter cannot be forgotten: a new export verb that calls `fsd` does not
/// compile until it says who it is for. See docs/postmortems/unspellable-postmortem.md.
#[derive(Clone, Copy)]
enum As {
    /// `netd`'s own business: its cluster identity and authorized-peer files, the
    /// `/etc/passwd` lookups behind name resolution, the HTTP server's file reads. Authorized against
    /// `netd`'s own kernel-bound credential, exactly as before this existed.
    FirstParty,
    /// A remote caller, already resolved through THIS machine's `/etc/passwd`.
    Remote(Proxy),
    /// An **anonymous** request - one that arrived over the network with no
    /// identity at all, which today means the HTTP static-file server. Served
    /// as `nobody` ([`NP_ID_ANON`](ninep_abi::NP_ID_ANON)), NOT as netd.
    ///
    /// This is the other listener, and it needs saying: HTTP has no user model,
    /// so before this it read files with netd's own root credential and `fsd`'s
    /// root bypass served them - an unauthenticated `GET /etc/shadow` on port 80
    /// returned the hashes, no signature and no username involved. That is the
    /// same exposure the cluster identity work closes, reachable through the
    /// door next to it. Anonymous means `other`-triad access and nothing more.
    Anonymous,
}

impl As {
    /// The `a3` identity word this puts in the request. A [`Proxy`] whose ids
    /// cannot be packed yields [`NP_ID_NONE`](ninep_abi::NP_ID_NONE), which
    /// `fsd` refuses - the safe direction, since the alternative would be
    /// truncating onto some other account.
    fn word(self) -> u64 {
        match self {
            As::FirstParty => ninep_abi::NP_ID_FIRST_PARTY,
            As::Remote(p) => ninep_abi::proxy_id(p.uid, p.gid).unwrap_or(ninep_abi::NP_ID_NONE),
            As::Anonymous => ninep_abi::NP_ID_ANON,
        }
    }
}

/// A remote caller mapped onto **this** machine's account model.
#[derive(Clone, Copy)]
struct Proxy {
    uid: u32,
    gid: u32,
}

/// One request/response round trip to the filesystem server over the uniform
/// verb set ([`ninep-abi`], the Phase 0 cluster protocol): build a request
/// (verb + `tree` selector + two u64 params + the path payload), `MSG_CALL`
/// `fsd`, and return its status - copying any inline reply payload into
/// `result`. Returns the status (a byte count / size on success, or an
/// `FS_ERR_*`/`TASK_ERR_*` code `>= FS_ERR_MIN`). The shell's `np_call`, pared
/// to netd's two callers. `tree` is `0` for now (a single implicit mount).
fn fsd_call(who: As, verb: u64, tree: u64, p0: u64, p1: u64, path: &[u8], result: &mut [u8]) -> u64 {
    fsd_call3(who, verb, tree, p0, p1, 0, path, result)
}

/// Like [`fsd_call`] but also forwards the third param (`a2`) - the one verb
/// that needs it across the export is `NP_CHOWN` (`a1` = uid, `a2` = gid).
// One over clippy's argument limit, and the one over is `who` - the parameter
// whose whole purpose is that it cannot be omitted. Bundling params into a
// struct to satisfy the lint would make the call sites shorter and the omission
// spellable again.
#[allow(clippy::too_many_arguments)]
fn fsd_call3(who: As, verb: u64, tree: u64, p0: u64, p1: u64, p2: u64, path: &[u8], result: &mut [u8]) -> u64 {
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&verb.to_le_bytes());
    req[8..16].copy_from_slice(&tree.to_le_bytes()); // 0 = disk; NS_PROC_TREE = /proc
    req[16..24].copy_from_slice(&p0.to_le_bytes());
    req[24..32].copy_from_slice(&p1.to_le_bytes());
    req[32..40].copy_from_slice(&p2.to_le_bytes());
    req[40..48].copy_from_slice(&who.word().to_le_bytes()); // a3: WHO this is for
    let end = HDR + path.len();
    if end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..end].copy_from_slice(path);
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed >= syscall_abi::FS_ERR_MIN {
        return packed; // MSG_CALL failed (no fsd task, denied, interrupted)
    }
    let reply_len = (packed & 0xffff_ffff) as usize;
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    let n = (reply_len - 8).min(result.len());
    result[..n].copy_from_slice(&reply[8..8 + n]);
    read_u64(&reply, 0) // fsd's status
}

/// Stat a file: `NP_READ_FILE`'s status is the file's *real* size regardless
/// of how much was copied, so a `want` of 1 (the smallest fsd accepts - it
/// rejects 0) gets the size in one call; the returned byte is ignored.
fn stat_size(who: As, path: &[u8], tree: u64) -> u64 {
    fsd_call(who, ninep_abi::NP_READ_FILE, tree, path.len() as u64, 1, path, &mut [])
}

/// List a directory's entries into `out` as newline-separated names (dirs
/// suffixed `/`, the same format the shell's `ls` uses); status is the byte
/// count, or an error code. One page from entry `start`
/// (`ninep_abi::NP_READDIR`), bounded by fsd's inline reply cap.
fn list_dir(who: As, path: &[u8], tree: u64, start: u64, out: &mut [u8]) -> u64 {
    fsd_call3(
        who,
        ninep_abi::NP_READDIR,
        tree,
        path.len() as u64,
        out.len() as u64,
        start,
        path,
        out,
    )
}

/// Build a browsable HTML directory index for `dir_path` from fsd's
/// newline-separated `entries` (dirs suffixed `/`) into `out`, returning its
/// length. Each entry is a link resolved against `dir_path` so a browser can
/// navigate into subdirectories and open files. No `Content-Length` (the body
/// is generated; `Connection: close` delimits it).
/// `more`: the directory goes on past `entries` (the first page). An entry is
/// written only whole and with room left for the note and the closing tags,
/// so a directory longer than `out` holds ends in a note too, and the page is
/// never cut mid-tag: until 2026-10-16 it was cut at `out`'s end, `</html>`
/// and all, with no word (the review of #306, read off a booted index).
fn build_listing(dir_path: &[u8], entries: &[u8], mut more: bool, out: &mut [u8]) -> usize {
    const NOTE: &[u8] = b"<li>(more entries than this index shows)</li>";
    const END: &[u8] = b"</ul></body></html>";
    // The directory path without a trailing slash (except root itself), for
    // joining hrefs cleanly.
    let base: &[u8] = if dir_path.len() > 1 && *dir_path.last().unwrap() == b'/' {
        &dir_path[..dir_path.len() - 1]
    } else {
        dir_path
    };

    let cap = out.len();
    let mut w = 0usize;
    let mut put = |bytes: &[u8], w: &mut usize| {
        let n = bytes.len().min(out.len().saturating_sub(*w));
        out[*w..*w + n].copy_from_slice(&bytes[..n]);
        *w += n;
    };

    put(b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n", &mut w);
    put(b"<!DOCTYPE html><html><head><title>Index of ", &mut w);
    put(base, &mut w);
    put(b"</title></head><body><h1>Index of ", &mut w);
    put(base, &mut w);
    put(b"</h1><ul>", &mut w);

    for line in entries.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let is_dir = *line.last().unwrap() == b'/';
        let name = if is_dir { &line[..line.len() - 1] } else { line };
        if name == b"." {
            continue; // skip the self-link; keep ".." for parent navigation
        }
        let base_len = if base != b"/" { base.len() } else { 0 };
        let item = b"<li><a href=\"".len() + base_len + 1 + name.len() + usize::from(is_dir)
            + b"\">".len() + line.len() + b"</a></li>".len();
        if w + item + NOTE.len() + END.len() > cap {
            more = true;
            break;
        }
        put(b"<li><a href=\"", &mut w);
        // href = base + "/" + name  (base is "/" for root -> avoid "//")
        if base != b"/" {
            put(base, &mut w);
        }
        put(b"/", &mut w);
        put(name, &mut w);
        if is_dir {
            put(b"/", &mut w);
        }
        put(b"\">", &mut w);
        put(line, &mut w); // display name (keeps the trailing / for dirs)
        put(b"</a></li>", &mut w);
    }

    if more {
        put(NOTE, &mut w);
    }
    put(END, &mut w);
    w
}

/// Pick a Content-Type from the request path's extension (case-insensitive).
/// A small, common set; everything else is served as a generic binary stream.
fn content_type(path: &[u8]) -> &'static [u8] {
    // Find the extension (bytes after the last '.').
    let mut dot = None;
    for (i, &b) in path.iter().enumerate() {
        if b == b'.' {
            dot = Some(i);
        }
    }
    let Some(d) = dot else {
        return b"application/octet-stream";
    };
    let ext = &path[d + 1..];
    // Lowercase into a small fixed buffer for comparison.
    let mut lc = [0u8; 8];
    if ext.is_empty() || ext.len() > lc.len() {
        return b"application/octet-stream";
    }
    for (i, &b) in ext.iter().enumerate() {
        lc[i] = b.to_ascii_lowercase();
    }
    let e = &lc[..ext.len()];
    match e {
        b"html" | b"htm" => b"text/html",
        b"txt" | b"cfg" | b"md" | b"log" => b"text/plain",
        b"css" => b"text/css",
        b"js" => b"text/javascript",
        b"json" => b"application/json",
        b"png" => b"image/png",
        b"jpg" | b"jpeg" => b"image/jpeg",
        b"gif" => b"image/gif",
        _ => b"application/octet-stream",
    }
}

/// Build a `200 OK` header with `Content-Type` and `Content-Length` into
/// `buf`, returning its length.
fn build_200_header(buf: &mut [u8], ct: &[u8], size: u64) -> usize {
    let mut w = 0;
    let mut put = |bytes: &[u8], w: &mut usize| {
        let n = bytes.len().min(buf.len() - *w);
        buf[*w..*w + n].copy_from_slice(&bytes[..n]);
        *w += n;
    };
    put(b"HTTP/1.0 200 OK\r\nContent-Type: ", &mut w);
    put(ct, &mut w);
    put(b"\r\nContent-Length: ", &mut w);
    let mut digits = [0u8; 20];
    let dn = u64_decimal(size, &mut digits);
    put(&digits[..dn], &mut w);
    put(b"\r\nConnection: close\r\n\r\n", &mut w);
    w
}

/// Format `v` as decimal into `buf`, returning the digit count. Hand-rolled
/// (netd builds all its bytes manually; no `core::fmt`).
fn u64_decimal(v: u64, buf: &mut [u8]) -> usize {
    if v == 0 {
        buf[0] = b'0';
        return 1;
    }
    let mut tmp = [0u8; 20];
    let mut n = 0;
    let mut x = v;
    while x > 0 {
        tmp[n] = b'0' + (x % 10) as u8;
        x /= 10;
        n += 1;
    }
    for i in 0..n {
        buf[i] = tmp[n - 1 - i];
    }
    n
}

/// Send up to `MAX_BURST` segments of the response - as much as the peer's
/// window currently allows - advancing `snd_nxt`, then stop. Runs once per
/// event-loop wake; the peer's ACKs (which free window) drive the next call.
/// Two bounds work together: the **window** (`snd_nxt - snd_una` never exceeds
/// it) is flow control - it's what lets a file of any size stream paced by the
/// client's consumption rather than overrunning its receive buffer; the
/// **burst cap** keeps any single pump short so netd returns to service its
/// mailbox (and ack the supervisor health-ping) promptly - a whole-window
/// blast per call once looked wedged and got netd restarted mid-transfer.
fn pump_send(mac: &[u8; 6], c: &mut TcpConn) {
    // Remote-run capture (cluster Phase 4a): while a cpu child is still running,
    // its output isn't complete - hold off streaming until end-of-stream clears
    // this (see the cpu-child routing in `drain_client_messages`).
    if c.cpu_child != CPU_NONE {
        return;
    }
    /// Segments per pump call. One: the caller (`serve`) loops pump + a
    /// mailbox drain, so it still flushes a *full window* per wake, but the
    /// supervisor health-ping is acked after **every** segment (~1 fsd read +
    /// send, a few ms) - never letting one uninterrupted stretch approach the
    /// ~160 ms ping timeout. Larger bursts (16, 48) were both measured to
    /// occasionally overrun it under QEMU's variable-latency TCG and get netd
    /// restarted mid-transfer; draining per segment removes that entirely at
    /// negligible cost (one extra non-blocking syscall per segment, dwarfed by
    /// the disk read itself).
    const MAX_BURST: usize = 1;
    let mut sent = 0usize;
    loop {
        if sent >= MAX_BURST {
            return; // yield - the next wake (driven by an ACK) continues
        }
        let in_flight = c.snd_nxt.wrapping_sub(c.snd_una);
        // Send window: the smaller of the congestion window and the peer's
        // advertised flow-control window, minus what's already in flight.
        let avail = c.cwnd.min(c.window).saturating_sub(in_flight);
        if avail == 0 {
            return; // window full - wait for an ACK
        }

        // 1. The prefix (a whole fixed response, or the file's 200 header).
        if c.prefix_off < c.prefix_len {
            let n = (c.prefix_len - c.prefix_off)
                .min(SERVE_CHUNK)
                .min(avail as usize);
            // Copy out of the conn's own buffer so send_seg can borrow c.
            let mut seg = [0u8; SERVE_CHUNK];
            seg[..n].copy_from_slice(&c.prefix[c.prefix_off..c.prefix_off + n]);
            let seg_start = c.snd_nxt;
            send_seg(mac, c, TCP_PSH | TCP_ACK, false, &seg[..n]);
            c.snd_nxt = c.snd_nxt.wrapping_add(n as u32);
            rtt_on_send(c, seg_start);
            c.prefix_off += n;
            sent += 1;
            continue;
        }

        // 2. The file body, one window-and-MSS-bounded chunk at a time.
        if c.file && !c.eof {
            let want = SERVE_CHUNK.min(avail as usize);
            let mut chunk = [0u8; SERVE_CHUNK];
            let r = read_file_chunk(As::Anonymous, &c.path[..c.path_len], 0, c.read_off, &mut chunk[..want]);
            if r >= syscall_abi::FS_ERR_MIN {
                c.eof = true; // a mid-stream read error just ends the body
                continue;
            }
            let got = r as usize;
            if got == 0 {
                c.eof = true; // real end of file
                continue;
            }
            let seg_start = c.snd_nxt;
            send_seg(mac, c, TCP_PSH | TCP_ACK, false, &chunk[..got]);
            c.snd_nxt = c.snd_nxt.wrapping_add(got as u32);
            rtt_on_send(c, seg_start);
            c.read_off += got as u64;
            sent += 1;
            continue;
        }

        // 3. Body fully sent. A SESSION goes back to waiting for the next
        // request once the reply is acked (never a FIN from this side); anything
        // else -> FIN (once). avail >= 1 here, so it fits.
        if c.session {
            session_reset_if_done(c);
            return;
        }
        if !c.fin_sent {
            send_seg(mac, c, TCP_FIN | TCP_ACK, false, &[]);
            c.snd_nxt = c.snd_nxt.wrapping_add(1); // FIN consumes a sequence number
            c.fin_sent = true;
            c.state = ConnState::Closing;
        }
        return;
    }
}

/// Extract the request-target path from an HTTP request line
/// (`GET /path HTTP/1.1`) into `buf`, stripping any query string. No
/// %-decoding (paths here are simple). Returns the path slice (empty if the
/// line is malformed - treated as `/`).
fn parse_path<'a>(request: &[u8], buf: &'a mut [u8]) -> &'a [u8] {
    // Skip the method to the first space.
    let mut i = 0;
    while i < request.len() && request[i] != b' ' {
        i += 1;
    }
    i += 1; // past the space
    let start = i;
    while i < request.len()
        && request[i] != b' '
        && request[i] != b'?'
        && request[i] != b'\r'
        && request[i] != b'\n'
    {
        i += 1;
    }
    let end = i.min(request.len());
    if start >= end {
        return &buf[..0];
    }
    let n = (end - start).min(buf.len());
    buf[..n].copy_from_slice(&request[start..start + n]);
    &buf[..n]
}

/// Read up to `buf.len()` bytes of the file at `path` (starting at `offset`)
/// from the filesystem server via the grant/safecopy bulk path - the same
/// mechanism the shell's `cat` uses, ported here so netd can serve files.
/// Returns the byte count copied into `buf` (`0` at/past EOF), or an
/// `FS_ERR_*`/`TASK_ERR_*` code (`>= FS_ERR_MIN`). `buf.len()` must be
/// `<= GRANT_MAX` (the kernel refuses a larger grant), and fsd delivers up to
/// `ninep_abi::NP_READ_MAX` a call, the same; fewer than asked is not the
/// end, only 0 is. Most callers pass `SAFECOPY_MAX` or less; `cpu_spawn`
/// passes 8 KiB (since 2026-10-17).
fn read_file_chunk(who: As, path: &[u8], tree: u64, offset: u64, buf: &mut [u8]) -> u64 {
    let want = buf.len() as u64;
    // Grant the buffer to fsd (GRANT_WRITE - the server writes file bytes into
    // it via SAFECOPY during the call).
    let granted = syscall4(
        syscall_abi::GRANT,
        syscall_abi::FSD_TASK,
        buf.as_mut_ptr() as u64,
        want,
        syscall_abi::GRANT_WRITE,
    );
    if granted != 0 {
        return syscall_abi::FS_ERROR;
    }
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&ninep_abi::NP_READ.to_le_bytes());
    req[8..16].copy_from_slice(&tree.to_le_bytes()); // 0 = disk; NS_PROC_TREE = /proc
    req[16..24].copy_from_slice(&(path.len() as u64).to_le_bytes()); // param0: path len
    req[24..32].copy_from_slice(&offset.to_le_bytes()); // param1: offset
    req[32..40].copy_from_slice(&want.to_le_bytes()); // param2: want
    req[40..48].copy_from_slice(&who.word().to_le_bytes()); // a3: WHO this is for
    let end = HDR + path.len();
    if end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..end].copy_from_slice(path);
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        end as u64,
        reply.as_mut_ptr() as u64,
    );
    // A missing fsd (or a denied/interrupted call) is an error; pass the code
    // through so the caller can map TASK_ERR_NO_SUCH_TASK -> 503.
    if packed >= syscall_abi::FS_ERR_MIN {
        return packed;
    }
    let reply_len = (packed & 0xffff_ffff) as usize;
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    // Reply status = bytes delivered (already SAFECOPY'd into `buf`), or an
    // FS_ERR_* code.
    read_u64(&reply, 0)
}

/// Build an Ethernet+IPv4+TCP segment into `out`, returning its length.
/// `with_mss` adds a 4-byte MSS option (for the SYN). The TCP checksum
/// covers the IPv4 pseudo-header.
#[allow(clippy::too_many_arguments)]
fn build_tcp(
    mac: &[u8; 6],
    dst_mac: &[u8; 6],
    dst_ip: &[u8; 4],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    with_mss: bool,
    payload: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    // Client direction: our (rotating) ephemeral source port to the peer's port
    // (80 for an HTTP fetch, NP_NET_PORT 564 for a 9P remote-mount round trip).
    // We don't advertise SACK-permitted as a client (our receiver is
    // in-order-only; SACK is the server's sender-side win - see build_tcp_srv).
    build_tcp_generic(
        mac, dst_mac, dst_ip, src_port, dst_port, seq, ack, flags, with_mss, false, payload,
        FIXED_WINDOW, out,
    )
}

/// [`build_tcp`] with the window given: what a [`Wire`] sends, always through
/// [`Wire::segment`], which gives the connection's own (Pi net step 10b).
#[allow(clippy::too_many_arguments)]
fn build_tcp_win(
    mac: &[u8; 6],
    dst_mac: &[u8; 6],
    dst_ip: &[u8; 4],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    with_mss: bool,
    payload: &[u8],
    window: u16,
    out: &mut [u8],
) -> Option<usize> {
    build_tcp_generic(mac, dst_mac, dst_ip, src_port, dst_port, seq, ack, flags, with_mss, false, payload, window, out)
}

/// Server direction: our port 80 to the peer's ephemeral port. Same framing
/// as [`build_tcp`], just the ports reversed - both delegate to
/// [`build_tcp_generic`].
#[allow(clippy::too_many_arguments)]
fn build_tcp_srv(
    mac: &[u8; 6],
    peer_mac: &[u8; 6],
    peer_ip: &[u8; 4],
    peer_port: u16,
    src_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    with_mss: bool,
    payload: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    // Server direction: source port is the connection's local listen port (80
    // HTTP or 564 9P export). Advertise SACK-permitted on our SYN-ACK (the only
    // with_mss server segment), so the peer sends SACK blocks we can use for
    // selective retransmit (see sack_retransmit).
    build_tcp_generic(
        mac, peer_mac, peer_ip, src_port, peer_port, seq, ack, flags, with_mss, with_mss, payload,
        FIXED_WINDOW, out,
    )
}

/// Build an Ethernet+IPv4+TCP segment (source IP always ours). The TCP
/// checksum covers the IPv4 pseudo-header; `with_mss` adds the SYN's MSS
/// option. Shared by the client ([`build_tcp`]) and server ([`build_tcp_srv`])
/// directions, which differ only in the source/destination ports.
#[allow(clippy::too_many_arguments)]
fn build_tcp_generic(
    mac: &[u8; 6],
    dst_mac: &[u8; 6],
    dst_ip: &[u8; 4],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    with_mss: bool,
    sack_perm: bool,
    payload: &[u8],
    window: u16,
    out: &mut [u8],
) -> Option<usize> {
    // SYN options: MSS (4 bytes) plus, on the server's SYN-ACK, SACK-permitted
    // (kind 4, len 2) padded with two NOPs to a 4-byte boundary - 8 bytes.
    let opt_len = if with_mss {
        if sack_perm { 8 } else { 4 }
    } else {
        0
    };
    let tcp_hdr = 20 + opt_len;
    const IP_LEN: usize = 20;
    let total = 14 + IP_LEN + tcp_hdr + payload.len();
    // With no address no segment is built: nothing is sent from one the
    // machine was not given.
    let src = our_ip()?;
    if out.len() < total {
        return None;
    }
    // Ethernet.
    out[0..6].copy_from_slice(dst_mac);
    out[6..12].copy_from_slice(mac);
    out[12..14].copy_from_slice(&[0x08, 0x00]);
    // IPv4.
    let ip = 14;
    out[ip] = 0x45;
    out[ip + 1] = 0;
    out[ip + 2..ip + 4].copy_from_slice(&((IP_LEN + tcp_hdr + payload.len()) as u16).to_be_bytes());
    out[ip + 4..ip + 8].copy_from_slice(&[0u8; 4]);
    out[ip + 8] = 64;
    out[ip + 9] = 6; // protocol: TCP
    out[ip + 10..ip + 12].copy_from_slice(&[0, 0]);
    out[ip + 12..ip + 16].copy_from_slice(&src);
    out[ip + 16..ip + 20].copy_from_slice(dst_ip);
    let ipc = ip_checksum(&out[ip..ip + IP_LEN]);
    out[ip + 10..ip + 12].copy_from_slice(&ipc.to_be_bytes());
    // TCP.
    let t = ip + IP_LEN;
    out[t..t + 2].copy_from_slice(&src_port.to_be_bytes());
    out[t + 2..t + 4].copy_from_slice(&dst_port.to_be_bytes());
    out[t + 4..t + 8].copy_from_slice(&seq.to_be_bytes());
    out[t + 8..t + 12].copy_from_slice(&ack.to_be_bytes());
    out[t + 12] = ((tcp_hdr / 4) as u8) << 4; // data offset in 32-bit words
    out[t + 13] = flags;
    out[t + 14..t + 16].copy_from_slice(&window.to_be_bytes());
    out[t + 16..t + 18].copy_from_slice(&[0, 0]); // checksum placeholder
    out[t + 18..t + 20].copy_from_slice(&[0, 0]); // urgent pointer
    if with_mss {
        out[t + 20..t + 24].copy_from_slice(&[2, 4, 0x05, 0xb4]); // MSS 1460
        if sack_perm {
            // SACK-permitted (kind 4, len 2) + two NOPs (kind 1) to pad to 4.
            out[t + 24..t + 28].copy_from_slice(&[4, 2, 1, 1]);
        }
    }
    out[t + tcp_hdr..t + tcp_hdr + payload.len()].copy_from_slice(payload);
    let seg_len = tcp_hdr + payload.len();
    let csum = tcp_checksum(&src, dst_ip, &out[t..t + seg_len]);
    out[t + 16..t + 18].copy_from_slice(&csum.to_be_bytes());
    Some(total)
}

/// Parse a received frame as a TCP segment from `peer`:`peer_port` to us. Uses
/// the IP total-length field to find the true end of the TCP data (ignoring any
/// Ethernet padding). `peer_port` is the remote port this client connected to -
/// 80 for an HTTP fetch, `NP_NET_PORT` 564 (or whatever `mount -r` named) for a
/// 9P remote-mount round trip - so a reply is only accepted from that port.
fn parse_tcp(frame: &[u8], peer: &[u8; 4], peer_port: u16, our_port: u16) -> Option<TcpSeg> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return None; // not IPv4
    }
    if frame[23] != 6 || frame[26..30] != *peer {
        return None; // not TCP, or not from the peer
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let t = 14 + ihl;
    if frame.len() < t + 20 {
        return None;
    }
    if u16be(frame, t) != peer_port || u16be(frame, t + 2) != our_port {
        return None; // wrong ports (peer's source, and our rotating ephemeral)
    }
    let data_off = t + ((frame[t + 12] >> 4) as usize) * 4;
    let ip_total = u16be(frame, 16) as usize;
    let seg_end = (14 + ip_total).min(frame.len());
    let data_len = seg_end.saturating_sub(data_off);
    Some(TcpSeg {
        seq: u32be(frame, t + 4),
        ack: u32be(frame, t + 8),
        flags: frame[t + 13],
        window: u16be(frame, t + 14),
        data_off,
        data_len,
    })
}

/// One's-complement Internet checksum over the IPv4 pseudo-header plus a TCP
/// segment (TCP requires the pseudo-header; UDP/ICMP/IP don't).
fn tcp_checksum(src: &[u8; 4], dst: &[u8; 4], seg: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for w in [
        ((src[0] as u32) << 8) | src[1] as u32,
        ((src[2] as u32) << 8) | src[3] as u32,
        ((dst[0] as u32) << 8) | dst[1] as u32,
        ((dst[2] as u32) << 8) | dst[3] as u32,
        6u32,             // protocol
        seg.len() as u32, // TCP length
    ] {
        sum += w;
    }
    let mut i = 0;
    while i + 1 < seg.len() {
        sum += ((seg[i] as u32) << 8) | seg[i + 1] as u32;
        i += 2;
    }
    if i < seg.len() {
        sum += (seg[i] as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn u16be(b: &[u8], o: usize) -> u16 {
    ((b[o] as u16) << 8) | b[o + 1] as u16
}
fn u32be(b: &[u8], o: usize) -> u32 {
    ((b[o] as u32) << 24) | ((b[o + 1] as u32) << 16) | ((b[o + 2] as u32) << 8) | b[o + 3] as u32
}

/// Build a DNS standard query (A record, recursion desired) for `host` into
/// `out`, returning its length. Encodes the hostname as length-prefixed
/// labels (hand-rolled, no `str::split`).
fn build_dns_query(host: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.len() < 12 {
        return None;
    }
    out[0..2].copy_from_slice(&DNS_ID.to_be_bytes());
    out[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // flags: recursion desired
    out[4..6].copy_from_slice(&1u16.to_be_bytes()); // qdcount
    out[6..12].copy_from_slice(&[0u8; 6]); // an/ns/ar count

    let mut w = 12;
    let mut label_start = 0;
    let mut i = 0;
    while i <= host.len() {
        if i == host.len() || host[i] == b'.' {
            let ll = i - label_start;
            if ll == 0 || ll > 63 || w + 1 + ll >= out.len() {
                return None;
            }
            out[w] = ll as u8;
            w += 1;
            out[w..w + ll].copy_from_slice(&host[label_start..i]);
            w += ll;
            label_start = i + 1;
        }
        i += 1;
    }
    if w + 5 > out.len() {
        return None;
    }
    out[w] = 0; // root label
    w += 1;
    out[w..w + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE A
    out[w + 2..w + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS IN
    Some(w + 4)
}

/// Wrap a DNS message in a UDP datagram, IPv4 packet, and Ethernet frame to
/// the DNS server. UDP checksum 0 (optional for IPv4, and SLIRP accepts it).
fn build_dns_frame(mac: &[u8; 6], server_mac: &[u8; 6], dns: &[u8], out: &mut [u8]) -> Option<usize> {
    const IP_LEN: usize = 20;
    const UDP_LEN: usize = 8;
    let total = 14 + IP_LEN + UDP_LEN + dns.len();
    if out.len() < total {
        return None;
    }
    // Ethernet.
    out[0..6].copy_from_slice(server_mac);
    out[6..12].copy_from_slice(mac);
    out[12..14].copy_from_slice(&[0x08, 0x00]);
    // IPv4.
    let ip = 14;
    out[ip] = 0x45;
    out[ip + 1] = 0;
    out[ip + 2..ip + 4].copy_from_slice(&((IP_LEN + UDP_LEN + dns.len()) as u16).to_be_bytes());
    out[ip + 4..ip + 8].copy_from_slice(&[0u8; 4]); // id, flags/frag
    out[ip + 8] = 64; // TTL
    out[ip + 9] = 17; // protocol: UDP
    out[ip + 10..ip + 12].copy_from_slice(&[0, 0]); // checksum placeholder
    out[ip + 12..ip + 16].copy_from_slice(&our_ip()?);
    // The server `resolve_ip` found a way to; with none this is not
    // reached, and no frame is built for nowhere.
    out[ip + 16..ip + 20].copy_from_slice(&dns_server()?);
    let ipc = ip_checksum(&out[ip..ip + IP_LEN]);
    out[ip + 10..ip + 12].copy_from_slice(&ipc.to_be_bytes());
    // UDP.
    let udp = ip + IP_LEN;
    out[udp..udp + 2].copy_from_slice(&DNS_SRC_PORT.to_be_bytes());
    out[udp + 2..udp + 4].copy_from_slice(&53u16.to_be_bytes());
    out[udp + 4..udp + 6].copy_from_slice(&((UDP_LEN + dns.len()) as u16).to_be_bytes());
    out[udp + 6..udp + 8].copy_from_slice(&[0, 0]); // checksum 0 (optional on IPv4)
    out[udp + 8..udp + 8 + dns.len()].copy_from_slice(dns);
    Some(total)
}

/// If `frame` is a UDP datagram from the DNS server (port 53) carrying our
/// transaction id, return the DNS message payload.
fn dns_payload(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return None; // not IPv4
    }
    if frame[23] != 17 {
        return None; // not UDP (IP protocol = 14 + 9)
    }
    if dns_server().is_none_or(|dns| frame[26..30] != dns) {
        return None; // source IP != DNS server
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let udp = 14 + ihl;
    if frame.len() < udp + 8 {
        return None;
    }
    if frame[udp..udp + 2] != 53u16.to_be_bytes() {
        return None; // UDP source port != 53
    }
    let dns = udp + 8;
    if frame.len() < dns + 12 || frame[dns..dns + 2] != DNS_ID.to_be_bytes() {
        return None; // truncated, or not our query id
    }
    Some(&frame[dns..])
}

/// Find the first A record's IPv4 in a DNS response, handling name
/// compression pointers. `None` if there's no usable A record.
fn parse_dns_a(resp: &[u8]) -> Option<[u8; 4]> {
    if resp.len() < 12 {
        return None;
    }
    let qdcount = ((resp[4] as usize) << 8) | resp[5] as usize;
    let ancount = ((resp[6] as usize) << 8) | resp[7] as usize;
    if ancount == 0 {
        return None;
    }
    let mut pos = 12;
    for _ in 0..qdcount {
        pos = skip_name(resp, pos)?;
        pos += 4; // qtype + qclass
    }
    for _ in 0..ancount {
        pos = skip_name(resp, pos)?;
        if pos + 10 > resp.len() {
            return None;
        }
        let rtype = ((resp[pos] as usize) << 8) | resp[pos + 1] as usize;
        let rdlength = ((resp[pos + 8] as usize) << 8) | resp[pos + 9] as usize;
        let rdata = pos + 10;
        if rtype == 1 && rdlength == 4 && rdata + 4 <= resp.len() {
            return Some([resp[rdata], resp[rdata + 1], resp[rdata + 2], resp[rdata + 3]]);
        }
        pos = rdata + rdlength;
    }
    None
}

/// Skip a DNS name at `pos`, returning the position just after it. A
/// compression pointer (top two bits set) is a 2-byte terminal.
fn skip_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        if pos >= buf.len() {
            return None;
        }
        let len = buf[pos] as usize;
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xc0 == 0xc0 {
            return Some(pos + 2); // compression pointer ends the name
        }
        pos += 1 + len;
    }
}

/// One's-complement Internet checksum over 16-bit big-endian words (the IPv4
/// header and ICMP message both use it).
fn ip_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += ((data[i] as u32) << 8) | data[i + 1] as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn unpack_mac(packed: u64) -> [u8; 6] {
    [
        packed as u8,
        (packed >> 8) as u8,
        (packed >> 16) as u8,
        (packed >> 24) as u8,
        (packed >> 32) as u8,
        (packed >> 40) as u8,
    ]
}

fn read_u64(buf: &[u8], off: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    u64::from_le_bytes(b)
}

fn now() -> u64 {
    syscall(syscall_abi::GET_TICKS, 0)
}

/// Tell the supervisor we are alive, without being asked.
///
/// Every wait below BUSY-POLLS a non-blocking `recv`, so this task stays
/// `Runnable` for the whole of a network round trip. `supervisor.rs`'s passive
/// detector restarts a server observed continuously `Runnable` for
/// `WEDGE_TICKS` (2.56s), and its active ping only pokes a *Blocked* server -
/// so a busy one is never asked whether it is alive, and was simply killed for
/// taking too long. A remote `cat` of a 1960-byte file is five sequential round
/// trips; against a peer that signs in Python (~0.6s each) that is 3.0s, and it
/// failed 100% of the time with the supervisor restarting `netd` underneath it.
/// Traced 2026-09-03 - see docs/ROADMAP.md frontier item 3, where the packet
/// capture showed every TCP connection healthy and the fault here instead.
///
/// The kernel takes a `MSG_REPLY` to `KERNEL_SENDER` as an ack before any
/// argument validation (syscall.rs), so this needs no buffer and cannot fail;
/// `note_ack` is a no-op for a task the supervisor does not manage.
fn heartbeat() {
    syscall4(syscall_abi::MSG_REPLY, syscall_abi::KERNEL_SENDER, 0, 0, 0);
}

/// A wait loop's per-tick heartbeat: beats at most once per tick (20ms) rather
/// than once per spin, which would be a syscall per iteration of a tight loop.
/// Returns the new tick stamp to carry into the next iteration.
fn beat_if_new_tick(t: u64, last: u64) -> u64 {
    if t != last {
        heartbeat();
        return t;
    }
    last
}

/// Microseconds since boot - a high-resolution monotonic clock (unlike
/// `now()`'s 20ms tick), used for RTT estimation where a real elapsed
/// duration matters. Only meaningful as a difference of two readings.
fn now_us() -> u64 {
    syscall(syscall_abi::MONOTONIC_US, 0)
}

/// Fold a fresh round-trip-time measurement `r_us` into a connection's
/// smoothed RTT and variance and recompute its RTO (RFC 6298). First sample:
/// `SRTT = R`, `RTTVAR = R/2`. Later: `RTTVAR = 3/4 RTTVAR + 1/4 |SRTT - R|`,
/// `SRTT = 7/8 SRTT + 1/8 R`. Then `RTO = SRTT + max(G, 4 RTTVAR)`, converted
/// to `now()` ticks and clamped to `[RTO_MIN_TICKS, RTO_MAX_TICKS]`.
fn rtt_update(c: &mut TcpConn, r_us: u64) {
    if c.srtt_us == 0 {
        c.srtt_us = r_us;
        c.rttvar_us = r_us / 2;
    } else {
        let delta = c.srtt_us.abs_diff(r_us);
        c.rttvar_us = (3 * c.rttvar_us + delta) / 4;
        c.srtt_us = (7 * c.srtt_us + r_us) / 8;
    }
    let rto_us = c.srtt_us + (4 * c.rttvar_us).max(RTT_G_US);
    c.rto_ticks = (rto_us / TICK_US).clamp(RTO_MIN_TICKS, RTO_MAX_TICKS);
}

/// Called after a data segment starting at `seg_start` is sent. If it's new
/// data (at or past the send high-water mark, not a retransmit) and no RTT
/// sample is already outstanding, start timing it: the sample completes when
/// `snd_nxt` (its end seq) is acked. Karn's algorithm - retransmits are never
/// timed, and an outstanding sample is invalidated if the segment is later
/// retransmitted (see `rewind_to`).
fn rtt_on_send(c: &mut TcpConn, seg_start: u32) {
    if seq_gt(c.snd_max, seg_start) {
        return; // seg_start < snd_max: a retransmit, not new data - don't time
    }
    c.snd_max = c.snd_nxt;
    if !c.rtt_active {
        c.rtt_active = true;
        c.rtt_seq = c.snd_nxt;
        c.rtt_start_us = now_us();
    }
}

/// Transmit one frame. `Ok(())` on success.
fn send(frame: &[u8]) -> Result<(), ()> {
    if syscall4(syscall_abi::NET_SEND, frame.as_ptr() as u64, frame.len() as u64, 0, 0) == 0 {
        Ok(())
    } else {
        Err(())
    }
}

/// Non-blocking receive of one frame into `buf`; `Some(len)` if one was
/// waiting, and `len` is never more than `buf`'s length, so every caller
/// may index `buf` by it.
///
/// For the synchronous ops' polling loops, which take nothing else. An ARP
/// or ICMP echo request is answered here, as [`on_frame`] would answer it
/// ([`answer_unasked`], the reply built over it in `buf`), and this says
/// `None`, as for no frame, so the
/// caller looks at its deadline before asking again. `mac` is required so
/// that no loop can poll without answering.
///
/// A frame `mine` does not accept is someone else's: it is kept in
/// `backlog` for the serve loop ([`replay`]) and this says `None` for it
/// too. Both are required for the same reason as `mac`: until 2026-11-22
/// each loop tested the frame itself and dropped what failed. `mine` is
/// the test that the frame belongs to the op, not that it is the answer
/// the op wants next: a segment of the op's own connection is the op's to
/// take, whatever its flags.
///
/// A frame longer than the buffer (up to `NET_MAX_FRAME`, 2036, against
/// the 1600 bytes every caller here passes) is none this stack sends or
/// expects: the kernel drops it and answers `NET_FRAME_CUT`, and the next
/// one is asked for, [`RECV_SKIP_MAX`] of them at most: past that this says
/// `None`, and the frames still waiting are the caller's next ask.
fn recv(mac: &[u8; 6], buf: &mut [u8], backlog: &mut Backlog, mine: impl Fn(&[u8]) -> bool) -> Option<usize> {
    for _ in 0..RECV_SKIP_MAX {
        match recv_one(buf) {
            Got::Frame(n) if answer_unasked(mac, &mut buf[..n]) => return None,
            Got::Frame(n) if mine(&buf[..n]) => return Some(n),
            Got::Frame(n) => {
                backlog.keep(&buf[..n]);
                return None;
            }
            Got::TooLong => {}
            Got::Nothing => return None,
        }
    }
    None
}

/// What one `NET_RECV` handed over.
enum Got {
    /// A frame of this length, whole in the buffer.
    Frame(usize),
    /// A frame longer than the buffer, taken and dropped.
    TooLong,
    /// No frame waiting (or no NIC).
    Nothing,
}

/// One `NET_RECV` into `buf`, for a caller that counts each frame taken,
/// as `serve`'s drain does against [`DRAIN_BUDGET`]; [`recv`] is the one
/// for a caller that wants the next frame that fits.
fn recv_one(buf: &mut [u8]) -> Got {
    let r = syscall4(syscall_abi::NET_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
    got(r, buf.len())
}

/// What `NET_RECV`'s answer `r`, into a buffer of `len` bytes, hands over:
/// [`recv_one`]'s reading, apart so the restart rig's probe reads its own
/// answer the same way ([`cut_probe`]).
fn got(r: u64, len: usize) -> Got {
    if r == syscall_abi::NET_NO_FRAME || r == syscall_abi::NET_ERROR {
        Got::Nothing
    } else if r == syscall_abi::NET_FRAME_CUT {
        Got::TooLong
    } else if r <= len as u64 {
        Got::Frame(r as usize)
    } else {
        // Past the buffer, which the kernel never answers since
        // 2026-11-18 (`NET_FRAME_CUT`): still never an index.
        Got::TooLong
    }
}

/// Reply to a client `MSG_CALL` (or ack the supervisor ping) with `data`;
/// answers `MSG_REPLY`'s result, [`syscall_abi::REPLY_STALE`] when the caller
/// had left the call.
/// `call` is the handle `SENDER_CALL` gave for the request, read when it was
/// received; the kernel delivers the reply only while the caller is still in
/// that call, so a parked answer for a caller that left (Ctrl+C) or died goes
/// nowhere (`REPLY_STALE`).
fn reply(call: u64, data: &[u8]) -> u64 {
    syscall4(syscall_abi::MSG_REPLY, call, data.as_ptr() as u64, data.len() as u64, 0)
}

/// Log a decimal number.
/// Report a verb this server has no arm for, as ONE console round trip.
///
/// In hex, because every other artifact in this arc names verbs in hex -
/// `ninep-abi` defines them as `NP_BASE + n` off `0x100`, and both Python peers
/// print `0x10f`. A decimal `271` makes the reader convert before they can
/// cross-reference, in the one output whose entire purpose is legibility.
///
/// One `log()` call, not three: `log` is a synchronous `MSG_CALL` to the console
/// server, and this is reachable from a remote peer, so each extra call is
/// another IPC round trip an authorized peer can drive. It is NOT rate-limited,
/// and that is a deliberate, bounded choice rather than an oversight: netd holds
/// no static mutable state (the PIE linker script asserts `.data`/`.bss` empty),
/// so a per-boot cap has to be threaded from the main loop through five
/// signatures - too wide a change for a diagnostic line. The exposure is also
/// smaller than it looks: reaching this needs a *signature-verified, authorized*
/// peer, and the platform where a console flood actually hurts (Parallels, whose
/// framebuffer is the only console) HAS NO NETWORKING, so no remote peer can
/// reach netd there at all. Step 5 of `docs/roadmap/roadmap-fid-verbs.md` gave
/// `TcpConn` netd-owned per-connection state (the fid table), so a
/// per-connection cap now has somewhere to live; it is still not built, and
/// the exposure above is unchanged.
fn log_no_arm(what: &[u8], verb: u64) {
    let mut line = [0u8; 64];
    let mut n = 0usize;
    for &b in b"netd: " {
        line[n] = b;
        n += 1;
    }
    for &b in what.iter().take(16) {
        line[n] = b;
        n += 1;
    }
    for &b in b": no arm for verb 0x" {
        line[n] = b;
        n += 1;
    }
    let mut started = false;
    for shift in (0..16).rev() {
        let nib = ((verb >> (shift * 4)) & 0xf) as u8;
        if nib != 0 || started || shift == 0 {
            started = true;
            line[n] = if nib < 10 { b'0' + nib } else { b'a' + nib - 10 };
            n += 1;
        }
    }
    line[n] = b'\r';
    line[n + 1] = b'\n';
    log(&line[..n + 2]);
}

fn log_dec(v: u64) {
    let mut buf = [0u8; 20];
    let mut n = 0usize;
    if v == 0 {
        log(b"0");
        return;
    }
    let mut x = v;
    while x > 0 {
        buf[n] = b'0' + (x % 10) as u8;
        n += 1;
        x /= 10;
    }
    let mut out = [0u8; 20];
    for i in 0..n {
        out[i] = buf[n - 1 - i];
    }
    log(&out[..n]);
}

/// Route a log line through the console server as a batched `DSPOP_WRITE`,
/// falling back to `PUTC` if there's no server this boot.
fn log(bytes: &[u8]) {
    let payload_off = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut off = 0;
    while off < bytes.len() {
        let n = (bytes.len() - off).min(syscall_abi::FS_DATA_MAX as usize);
        let mut req = [0u8; ninep_abi::NP_REQ_PAYLOAD as usize + syscall_abi::FS_DATA_MAX as usize];
        req[0..8].copy_from_slice(&ninep_abi::NP_WRITE_FILE.to_le_bytes());
        // tree (a8) and path_len (a16) stay 0; data_len at a1 (offset 24).
        req[24..32].copy_from_slice(&(n as u64).to_le_bytes());
        req[payload_off..payload_off + n].copy_from_slice(&bytes[off..off + n]);
        let mut r = [0u8; syscall_abi::MSG_MAX_LEN as usize];
        let ret = syscall4(
            syscall_abi::MSG_CALL,
            syscall_abi::CON_TASK,
            req.as_ptr() as u64,
            (payload_off + n) as u64,
            r.as_mut_ptr() as u64,
        );
        if ret >= syscall_abi::FS_ERR_MIN {
            for &b in &bytes[off..off + n] {
                syscall(syscall_abi::PUTC, b as u64);
            }
        }
        off += n;
    }
}

#[inline(always)]
fn syscall4(number: u64, arg0: u64, arg1: u64, arg2: u64, arg3: u64) -> u64 {
    let ret: u64;
    unsafe {
        asm!(
            "svc #0",
            inout("x0") arg0 => ret,
            in("x1") arg1,
            in("x2") arg2,
            in("x3") arg3,
            in("x8") number,
            options(nostack),
        );
    }
    ret
}

#[inline(always)]
fn syscall(number: u64, arg0: u64) -> u64 {
    let ret: u64;
    unsafe {
        asm!(
            "svc #0",
            inout("x0") arg0 => ret,
            in("x1") 0u64,
            in("x2") 0u64,
            in("x3") 0u64,
            in("x8") number,
            options(nostack),
        );
    }
    ret
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
