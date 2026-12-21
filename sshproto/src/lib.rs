//! **SSH's server side as a protocol engine** (step 3 of
//! `docs/roadmap/roadmap-ssh.md`): no heap, no I/O, no clock. The caller
//! gives it the client's bytes ([`Server::receive`]) and asks what they
//! meant ([`Server::poll`]); what is to go back is in [`Server::output`].
//! Randomness and the question of whose key may log in are the caller's,
//! through [`Host`]. The same engine runs in the host harness
//! (`examples/harness.rs`), which the Mac's `ssh` is run against, and in
//! `sshd` (step 4).
//!
//! What it speaks, one of each (D4):
//! - **Key exchange** `curve25519-sha256` (RFC 8731), under either name,
//!   with **strict key exchange** (`kex-strict-s-v00@openssh.com`,
//!   OpenSSH's PROTOCOL section 1.10): sequence numbers start again at
//!   every NEWKEYS, and during the first exchange any message that is not
//!   part of it ends the connection. That is the fix for Terrapin
//!   (CVE-2023-48795). A client's later KEXINIT is answered at any point.
//! - **Host key** `ssh-ed25519` (RFC 8709).
//! - **Cipher** `chacha20-poly1305@openssh.com`, which carries its own
//!   MAC, so no MAC is offered or chosen.
//! - **Authentication** `publickey` with `ssh-ed25519` keys only, the
//!   query form and the signed form (RFC 4252 section 7). No passwords (D5).
//! - **Connection** (RFC 4254): one `session` channel, `exec`, data both
//!   ways with the window, EOF, close and `exit-status`. Every other
//!   request is refused, and a global request is answered with failure.
//!
//! **Padding is zeros.** RFC 4253 section 6 says it SHOULD be random. That
//! is for a block cipher in CBC mode, where known plaintext at a known
//! place helped an attacker. Here every byte after the length is XORed
//! with ChaCha20's keystream, so the padding on the wire is keystream
//! whatever it held, and before the first NEWKEYS nothing is secret. It
//! keeps randomness off every send, so sending needs no [`Host`].
//!
//! **What it does not do, and the caller must:** time out a client that
//! never finishes logging in, and give up on one that stops answering
//! (D8, step 6).

#![cfg_attr(not(test), no_std)]

pub mod authkeys;
pub mod base64;
pub mod hostkey;
pub mod wire;

use accounts::Sha256;
use chachapoly::{wipe, SshCipher};
use ed25519::SigningKey;
use wire::{key_blob, list_has, negotiate, parse_key_blob, Reader, Writer, KEY_BLOB_LEN};

/// What the engine needs from the program around it.
pub trait Host {
    /// Fills `out` from a generator the caller trusts for secrets.
    fn random(&mut self, out: &mut [u8]);
    /// Whether `key`, an Ed25519 public key, may log in as `user`.
    fn authorized(&mut self, user: &[u8], key: &[u8; 32]) -> bool;
}

/// Something the client asked for that the caller acts on. The slices are
/// the engine's own buffer, valid until the next call on it.
#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// The session's command, as the client sent it. Comes once, after
    /// the user is authenticated ([`Server::user`]).
    Exec(&'a [u8]),
    /// Bytes for the command's standard input. The engine counts them as
    /// taken and opens the client's window again by itself.
    Data(&'a [u8]),
    /// The client will send no more input.
    Eof,
    /// The client closed the session's channel. Nothing more can be sent
    /// on it.
    Closed,
    /// The client asked for a terminal (`pty-req`), `cols` by `rows`, before
    /// its shell or command (SSH step 7e). The engine has granted it: the
    /// caller gives the session a terminal of that size.
    Pty { cols: u32, rows: u32 },
    /// The session's shell (`shell`): an interactive session, with no
    /// command. Comes once, like [`Event::Exec`], in its place.
    Shell,
    /// The client's terminal changed size (`window-change`), after a
    /// [`Event::Pty`].
    WindowChange { cols: u32, rows: u32 },
}

/// Why the engine ended the connection. The DISCONNECT it sent, where it
/// could send one, is in [`Server::output`]: send it, then close.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Error(pub &'static str);

/// Our version line, without its CR LF.
pub const VERSION: &[u8] = b"SSH-2.0-Ouroboros_sshproto_0.1";

/// RFC 4253 section 11.1's reason for [`refusal`]: the server has as many
/// connections as it serves. 12, not 4, which is `SSH_DISCONNECT_RESERVED`
/// and which this was until the review of #543: OpenSSH prints whatever
/// number it is sent, so nothing that ran it could tell.
pub const DISCONNECT_TOO_MANY_CONNECTIONS: u32 = 12;

/// The bytes that turn a connection away before anything is exchanged:
/// our version line, then a `SSH_MSG_DISCONNECT` with `reason` and `why`,
/// in the binary packet format with no cipher, as every packet is before
/// the first NEWKEYS. OpenSSH prints it as `Received disconnect from ...:
/// <reason>: <why>`. Written into `out`, its length returned; `None` when
/// `out` is too small or `why` too long. No engine is needed: `sshd` sends
/// it while both of its engines serve (SSH step 6, S2).
pub fn refusal(out: &mut [u8], reason: u32, why: &[u8]) -> Option<usize> {
    if why.len() > 200 {
        return None;
    }
    let line = VERSION.len() + 2;
    // The payload: the message, the reason, `why`, an empty language tag.
    let p = 1 + 4 + 4 + why.len() + 4;
    let mut pad = 8 - (5 + p) % 8;
    if pad < 4 {
        pad += 8;
    }
    let len = 1 + p + pad;
    let total = line + 4 + len;
    if out.len() < total {
        return None;
    }
    out[..VERSION.len()].copy_from_slice(VERSION);
    out[VERSION.len()..line].copy_from_slice(b"\r\n");
    let o = line;
    out[o..o + 4].copy_from_slice(&(len as u32).to_be_bytes());
    out[o + 4] = pad as u8;
    let mut w = Writer::new(&mut out[o + 5..o + 5 + p]);
    w.byte(MSG_DISCONNECT).u32(reason).string(why).string(b"");
    w.ok()?;
    out[o + 5 + p..total].fill(0);
    Some(total)
}

/// The largest packet length field accepted. RFC 4253 section 6.1 says
/// every implementation must handle packets of 35000 bytes in all; this
/// bounds the length field at that, so a whole packet, with the length
/// field itself and the tag, can be 20 bytes more, which is what
/// `IN_MAX` holds.
pub const MAX_PACKET: usize = 35000;
const TAG: usize = 16;
const IN_MAX: usize = 4 + MAX_PACKET + TAG;
/// What [`Server::output`] can hold.
pub const OUT_MAX: usize = 48 * 1024;
/// Room kept free in the output for the replies the engine sends by
/// itself, so channel data cannot starve them.
const RESERVE: usize = 1024;
/// A packet's own bytes beside its payload, at most: length, padding
/// length, padding and tag.
const OVERHEAD: usize = 4 + 1 + 11 + TAG;

/// The window we give the client, and the most data it may put in one
/// packet. 16 KiB of data is well inside [`MAX_PACKET`].
const WINDOW: u32 = 64 * 1024;
const CHANNEL_MAX_PACKET: u32 = 16 * 1024;
/// The most data we put in one packet.
const DATA_MAX: usize = 16 * 1024;
/// Failed attempts at `publickey` before the client is sent away:
/// OpenSSH's `MaxAuthTries`.
const MAX_AUTH_FAILURES: u32 = 6;
/// Authentication requests of any kind before login: `none` and a query
/// for an authorised key are not failures, and still cost a reply and a
/// read of `authorized_keys`.
const MAX_AUTH_REQUESTS: u32 = 32;
const USER_MAX: usize = 64;

const KEX_ALGS: [&[u8]; 2] = [b"curve25519-sha256", b"curve25519-sha256@libssh.org"];
const HOST_KEY_ALG: &[u8] = b"ssh-ed25519";
const CIPHER: &[u8] = b"chacha20-poly1305@openssh.com";
const STRICT_C: &[u8] = b"kex-strict-c-v00@openssh.com";
const STRICT_S: &[u8] = b"kex-strict-s-v00@openssh.com";

// Message numbers (RFC 4250 section 4.1, RFC 8731, OpenSSH's PROTOCOL).
const MSG_DISCONNECT: u8 = 1;
const MSG_IGNORE: u8 = 2;
const MSG_UNIMPLEMENTED: u8 = 3;
const MSG_DEBUG: u8 = 4;
const MSG_SERVICE_REQUEST: u8 = 5;
const MSG_SERVICE_ACCEPT: u8 = 6;
const MSG_KEXINIT: u8 = 20;
const MSG_NEWKEYS: u8 = 21;
const MSG_KEX_ECDH_INIT: u8 = 30;
const MSG_KEX_ECDH_REPLY: u8 = 31;
const MSG_USERAUTH_REQUEST: u8 = 50;
const MSG_USERAUTH_FAILURE: u8 = 51;
const MSG_USERAUTH_SUCCESS: u8 = 52;
const MSG_USERAUTH_PK_OK: u8 = 60;
const MSG_GLOBAL_REQUEST: u8 = 80;
const MSG_REQUEST_SUCCESS: u8 = 81;
const MSG_REQUEST_FAILURE: u8 = 82;
const MSG_CHANNEL_OPEN: u8 = 90;
const MSG_CHANNEL_OPEN_CONFIRMATION: u8 = 91;
const MSG_CHANNEL_OPEN_FAILURE: u8 = 92;
const MSG_CHANNEL_WINDOW_ADJUST: u8 = 93;
const MSG_CHANNEL_DATA: u8 = 94;
const MSG_CHANNEL_EXTENDED_DATA: u8 = 95;
const MSG_CHANNEL_EOF: u8 = 96;
const MSG_CHANNEL_CLOSE: u8 = 97;
const MSG_CHANNEL_REQUEST: u8 = 98;
const MSG_CHANNEL_SUCCESS: u8 = 99;
const MSG_CHANNEL_FAILURE: u8 = 100;

// Disconnect reasons (RFC 4253 section 11.1).
const DISCONNECT_PROTOCOL_ERROR: u32 = 2;
const DISCONNECT_KEY_EXCHANGE_FAILED: u32 = 3;
const DISCONNECT_MAC_ERROR: u32 = 5;
/// RFC 4253 section 11.1: also `sshd`'s reason for a connection it turns
/// away while it reads its host key again.
pub const DISCONNECT_SERVICE_NOT_AVAILABLE: u32 = 7;
const DISCONNECT_NO_MORE_AUTH_METHODS: u32 = 14;

// Channel open failures (RFC 4254 section 5.1).
const OPEN_UNKNOWN_CHANNEL_TYPE: u32 = 3;
const OPEN_RESOURCE_SHORTAGE: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Waiting for the client's version line.
    Version,
    /// The first key exchange.
    FirstKex,
    /// Keys are in; waiting for `ssh-userauth` to be asked for.
    Service,
    /// Waiting for a `publickey` that is signed and authorised.
    Auth,
    /// Logged in.
    Connected,
}

/// One key exchange, from a KEXINIT to the client's NEWKEYS.
struct Kex {
    /// Our KEXINIT has been sent.
    active: bool,
    /// The client's KEXINIT has come.
    got_kexinit: bool,
    /// The client guessed wrong with `first_kex_packet_follows`: its next
    /// key exchange packet is skipped (RFC 4253 section 7).
    skip_next: bool,
    /// The exchange hash so far, from the version lines to our KEXINIT.
    hash: Option<Sha256>,
    /// Our NEWKEYS is sent, and this is the client's next key.
    next_recv: Option<SshCipher>,
    /// Our KEXINIT's payload, until it is hashed.
    ours: [u8; 512],
    ours_len: usize,
}

impl Kex {
    const NONE: Kex = Kex {
        active: false,
        got_kexinit: false,
        skip_next: false,
        hash: None,
        next_recv: None,
        ours: [0; 512],
        ours_len: 0,
    };
}

/// The one session channel.
struct Channel {
    open: bool,
    /// A channel has been opened on this connection: there is no second.
    used: bool,
    remote_id: u32,
    /// What the client will still take from us.
    remote_window: u32,
    remote_max: u32,
    /// What the client may still send us.
    local_window: u32,
    /// Taken since the window was last opened again.
    consumed: u32,
    /// The session has started: its command (`exec`) or its shell.
    exec: bool,
    /// A terminal was granted (`pty-req`).
    pty: bool,
    eof_received: bool,
    eof_sent: bool,
    close_sent: bool,
}

impl Channel {
    const NONE: Channel = Channel {
        open: false,
        used: false,
        remote_id: 0,
        remote_window: 0,
        remote_max: 0,
        local_window: 0,
        consumed: 0,
        exec: false,
        pty: false,
        eof_received: false,
        eof_sent: false,
        close_sent: false,
    };
}

/// What a packet asked of the caller: an [`Event`] by its place in the
/// input buffer, so the borrow is taken only once the packet is done with.
enum Got {
    Nothing,
    Pty(u32, u32),
    Shell,
    Resize(u32, u32),
    Exec(usize, usize),
    Data(usize, usize),
    Eof,
    Closed,
}

/// One connection's server side. See the module doc.
pub struct Server {
    inbuf: [u8; IN_MAX],
    in_start: usize,
    in_end: usize,
    /// The last packet handed out as an event, dropped at the next call.
    in_drop: usize,
    outbuf: [u8; OUT_MAX],
    out_start: usize,
    out_end: usize,

    stage: Stage,
    /// A connection is under way: [`Server::start`] began it and nothing
    /// has ended it. False in [`Server::new`], so a new engine is all zeros.
    live: bool,
    host_key: Option<SigningKey>,
    host_public: [u8; 32],
    v_c: [u8; 255],
    v_c_len: usize,

    recv_seq: u32,
    send_seq: u32,
    /// Packets sent under the current key; a nonce is never used twice.
    sent_under_key: u32,
    recv_cipher: Option<SshCipher>,
    send_cipher: Option<SshCipher>,
    strict: bool,
    session_id: Option<[u8; 32]>,
    kex: Kex,

    auth_failures: u32,
    /// Every request, failure or not ([`MAX_AUTH_REQUESTS`]).
    auth_requests: u32,
    user: [u8; USER_MAX],
    user_len: usize,
    channel: Channel,
    /// `keepalive@openssh.com` requests sent since the client last answered
    /// one (D8).
    keepalives: u32,
}

impl Server {
    /// An engine with nothing started: [`Server::start`] begins a
    /// connection. `const`, so a program can keep one in a static, and
    /// every field zero, so that static is `.bss` and not 85 KB of the
    /// program's file: one `true` here put `sshd`'s engine in `.data` and
    /// its image went from 108 KB to 193 KB (step 4). A field added here
    /// is zero, `false` or `None`.
    pub const fn new() -> Self {
        Server {
            inbuf: [0; IN_MAX],
            in_start: 0,
            in_end: 0,
            in_drop: 0,
            outbuf: [0; OUT_MAX],
            out_start: 0,
            out_end: 0,
            stage: Stage::Version,
            live: false,
            host_key: None,
            host_public: [0; 32],
            v_c: [0; 255],
            v_c_len: 0,
            recv_seq: 0,
            send_seq: 0,
            sent_under_key: 0,
            recv_cipher: None,
            send_cipher: None,
            strict: false,
            session_id: None,
            kex: Kex::NONE,
            auth_failures: 0,
            user: [0; USER_MAX],
            user_len: 0,
            channel: Channel::NONE,
            auth_requests: 0,
            keepalives: 0,
        }
    }

    /// Begins a connection with `host_secret` as the host key: everything
    /// from an earlier one is forgotten, and our version line and KEXINIT
    /// are put in the output.
    ///
    /// Every field but the two buffers is set here, in place: building a
    /// `Server::new()` to assign would put a whole `Server`, buffers and
    /// all, on the stack, larger than a userland program's (the review of
    /// #538). The buffers' contents are dead once their indices are zero.
    /// A field added to `Server` is added here too, or it outlives its
    /// connection.
    pub fn start(&mut self, host_secret: &[u8; 32], host: &mut impl Host) {
        self.in_start = 0;
        self.in_end = 0;
        self.in_drop = 0;
        self.out_start = 0;
        self.out_end = 0;
        self.stage = Stage::Version;
        self.v_c_len = 0;
        self.recv_seq = 0;
        self.send_seq = 0;
        self.sent_under_key = 0;
        // Dropping a cipher wipes its keys.
        self.recv_cipher = None;
        self.send_cipher = None;
        self.strict = false;
        self.session_id = None;
        self.kex = Kex::NONE;
        self.auth_failures = 0;
        self.auth_requests = 0;
        self.user_len = 0;
        self.channel = Channel::NONE;
        self.keepalives = 0;
        let key = SigningKey::from_secret(host_secret);
        self.host_public = key.public();
        self.host_key = Some(key);
        self.live = true;
        let n = VERSION.len();
        self.outbuf[..n].copy_from_slice(VERSION);
        self.outbuf[n..n + 2].copy_from_slice(b"\r\n");
        self.out_end = n + 2;
        // Our KEXINIT goes with the version: the client sends its own
        // without waiting for ours, and a strict client wants ours to be
        // our first packet.
        let _ = self.send_kexinit(host);
    }

    /// Takes as many of the client's bytes as fit and returns how many.
    /// Fewer than given only while a whole packet is buffered and not yet
    /// read by [`Server::poll`].
    pub fn receive(&mut self, data: &[u8]) -> usize {
        self.in_start += core::mem::take(&mut self.in_drop);
        if self.in_start > 0 {
            self.inbuf.copy_within(self.in_start..self.in_end, 0);
            self.in_end -= self.in_start;
            self.in_start = 0;
        }
        let n = data.len().min(IN_MAX - self.in_end);
        self.inbuf[self.in_end..self.in_end + n].copy_from_slice(&data[..n]);
        self.in_end += n;
        n
    }

    /// Reads what has been received, packet by packet, and answers what
    /// the engine answers by itself, until a packet asks something of the
    /// caller (`Some`) or more input is needed (`None`). An `Err` ends the
    /// connection: send the output, then close it.
    pub fn poll(&mut self, host: &mut impl Host) -> Result<Option<Event<'_>>, Error> {
        if !self.live {
            return Err(Error("the connection is over"));
        }
        self.in_start += core::mem::take(&mut self.in_drop);
        let got = match self.step(host) {
            Ok(g) => g,
            Err(e) => {
                self.live = false;
                return Err(e);
            }
        };
        Ok(match got {
            None => None,
            Some(Got::Nothing) => unreachable!(),
            Some(Got::Exec(s, l)) => Some(Event::Exec(&self.inbuf[s..s + l])),
            Some(Got::Data(s, l)) => Some(Event::Data(&self.inbuf[s..s + l])),
            Some(Got::Eof) => Some(Event::Eof),
            Some(Got::Closed) => Some(Event::Closed),
            Some(Got::Pty(cols, rows)) => Some(Event::Pty { cols, rows }),
            Some(Got::Shell) => Some(Event::Shell),
            Some(Got::Resize(cols, rows)) => Some(Event::WindowChange { cols, rows }),
        })
    }

    /// The bytes to send to the client.
    pub fn output(&self) -> &[u8] {
        &self.outbuf[self.out_start..self.out_end]
    }

    /// Marks the first `n` bytes of [`Server::output`] as sent.
    pub fn consume_output(&mut self, n: usize) {
        self.out_start += n.min(self.out_end - self.out_start);
        if self.out_start == self.out_end {
            self.out_start = 0;
            self.out_end = 0;
        }
    }

    /// The authenticated user's name, once there is one.
    pub fn user(&self) -> Option<&[u8]> {
        (self.stage == Stage::Connected).then_some(&self.user[..self.user_len])
    }

    /// Sends what it can of `data` as the command's output, and returns
    /// how much: as much as the client's window, its packet size and the
    /// room in the output allow, and nothing during a key exchange or
    /// before the command was asked for.
    pub fn send_data(&mut self, data: &[u8]) -> usize {
        self.send_channel_data(data, None)
    }

    /// The same for the command's standard error.
    pub fn send_stderr(&mut self, data: &[u8]) -> usize {
        self.send_channel_data(data, Some(1))
    }

    /// Asks the client to show it is there: a `keepalive@openssh.com`
    /// global request with want-reply, which OpenSSH always answers
    /// (`REQUEST_FAILURE`, as it knows no such request), the way OpenSSH's
    /// own `ClientAliveInterval` asks (D8). `false`, with nothing sent,
    /// before login, during a key exchange, with no room, or once the
    /// connection is over; the caller asks again at its next interval.
    pub fn keepalive(&mut self) -> bool {
        if !self.live || self.stage != Stage::Connected || self.kex.active || self.room() < OVERHEAD + 64 {
            return false;
        }
        if self
            .send(|w| {
                w.byte(MSG_GLOBAL_REQUEST).string(b"keepalive@openssh.com").boolean(true);
            })
            .is_err()
        {
            return false;
        }
        self.keepalives += 1;
        true
    }

    /// How many [`Server::keepalive`] requests have gone unanswered: since
    /// the client last sent a `REQUEST_SUCCESS` or `REQUEST_FAILURE`.
    pub fn unanswered_keepalives(&self) -> u32 {
        self.keepalives
    }

    /// Ends the command: EOF, its exit status and the channel's close.
    /// `false`, with nothing sent, when that cannot be sent yet (a key
    /// exchange, or no room); call it again later. `true` once it is sent,
    /// or when the client closed the channel first and nothing can be.
    pub fn finish(&mut self, status: u32) -> bool {
        let c = &self.channel;
        if !c.open || c.close_sent || !self.live {
            return true;
        }
        if self.kex.active || self.room() < 3 * (OVERHEAD + 32) {
            return false;
        }
        let id = c.remote_id;
        let eof_sent = c.eof_sent;
        // The room was checked, so none of these can fail.
        if !eof_sent {
            let _ = self.send(|w| {
                w.byte(MSG_CHANNEL_EOF).u32(id);
            });
        }
        let _ = self.send(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(id).string(b"exit-status").boolean(false).u32(status);
        });
        let _ = self.send(|w| {
            w.byte(MSG_CHANNEL_CLOSE).u32(id);
        });
        self.channel.eof_sent = true;
        self.channel.close_sent = true;
        true
    }

    // ---- Receiving. ----

    /// Packets until one has an event for the caller or input runs out.
    fn step(&mut self, host: &mut impl Host) -> Result<Option<Got>, Error> {
        loop {
            if self.stage == Stage::Version {
                if !self.version_line()? {
                    return Ok(None);
                }
                continue;
            }
            let Some((start, len, total, seq)) = self.next_packet()? else {
                return Ok(None);
            };
            let got = self.handle(start, len, seq, host);
            match got {
                Ok(Got::Nothing) => self.in_start += total,
                Ok(g) => {
                    self.in_drop = total;
                    return Ok(Some(g));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The client's version line, if a whole one has come.
    fn version_line(&mut self) -> Result<bool, Error> {
        let buf = &self.inbuf[self.in_start..self.in_end];
        let Some(nl) = buf.iter().position(|&b| b == b'\n') else {
            if buf.len() >= 255 {
                return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "no version line in 255 bytes"));
            }
            return Ok(false);
        };
        let mut line = &buf[..nl];
        if let [rest @ .., b'\r'] = line {
            line = rest;
        }
        // RFC 4253 section 4.2: only the server may send lines before its
        // version, and 2.0 is the version (1.99 is a 2.0 client too).
        if !(line.starts_with(b"SSH-2.0-") || line.starts_with(b"SSH-1.99-")) || nl > 254 {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "not an SSH 2.0 version line"));
        }
        let n = line.len();
        let mut v = [0u8; 255];
        v[..n].copy_from_slice(line);
        self.v_c = v;
        self.v_c_len = n;
        self.in_start += nl + 1;
        self.stage = Stage::FirstKex;
        Ok(true)
    }

    /// The next whole packet, decrypted and its MAC checked: the payload's
    /// place and length, the packet's whole length in the buffer, and its
    /// sequence number.
    fn next_packet(&mut self) -> Result<Option<(usize, usize, usize, u32)>, Error> {
        let s = self.in_start;
        let have = self.in_end - s;
        if have < 4 {
            return Ok(None);
        }
        let first = [self.inbuf[s], self.inbuf[s + 1], self.inbuf[s + 2], self.inbuf[s + 3]];
        let seq = self.recv_seq;
        let (len, tag) = match &self.recv_cipher {
            Some(c) => (c.length(seq, &first) as usize, TAG),
            None => (u32::from_be_bytes(first) as usize, 0),
        };
        // The padding rounds the packet to 8 bytes: the whole packet before
        // keys, the part after the length under chacha20-poly1305, whose
        // length is sealed apart (OpenSSH's PROTOCOL.chacha20poly1305).
        let aligned = if tag == 0 { (4 + len).is_multiple_of(8) } else { len.is_multiple_of(8) };
        if !(8..=MAX_PACKET).contains(&len) || !aligned {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a packet length out of bounds"));
        }
        let total = 4 + len + tag;
        if have < total {
            return Ok(None);
        }
        if let Some(c) = &self.recv_cipher {
            let mut t = [0u8; TAG];
            t.copy_from_slice(&self.inbuf[s + 4 + len..s + total]);
            if !c.open(seq, &mut self.inbuf[s..s + 4 + len], &t) {
                return Err(self.fail(DISCONNECT_MAC_ERROR, "a packet's MAC is wrong"));
            }
        }
        let pad = self.inbuf[s + 4] as usize;
        if pad < 4 || pad + 1 >= len {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a packet's padding is out of bounds"));
        }
        self.recv_seq = seq.wrapping_add(1);
        Ok(Some((s + 5, len - pad - 1, total, seq)))
    }

    /// One packet's message.
    fn handle(&mut self, start: usize, len: usize, seq: u32, host: &mut impl Host) -> Result<Got, Error> {
        let msg = self.inbuf[start];

        if msg == MSG_DISCONNECT {
            self.live = false;
            return Err(Error("the client sent DISCONNECT"));
        }

        if self.stage == Stage::FirstKex {
            // Strict key exchange: once the client has said it is strict,
            // nothing but the exchange may come until its NEWKEYS. Before
            // its KEXINIT nothing should have come at all; that is checked
            // when the KEXINIT says strict.
            let kex_msg = matches!(msg, MSG_KEXINIT | MSG_NEWKEYS | MSG_KEX_ECDH_INIT);
            if self.strict && !kex_msg {
                return Err(self.fail(
                    DISCONNECT_PROTOCOL_ERROR,
                    "strict KEX: a message that is not part of the first key exchange",
                ));
            }
            if !kex_msg && !matches!(msg, MSG_IGNORE | MSG_DEBUG | MSG_UNIMPLEMENTED) {
                return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a message before the keys are in"));
            }
        } else if self.kex.active && msg >= MSG_SERVICE_REQUEST && !(MSG_KEXINIT..=49).contains(&msg) {
            // RFC 4253 section 7.1: between its KEXINIT and its NEWKEYS a
            // party sends only transport messages.
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a message during a key exchange"));
        }

        match msg {
            MSG_IGNORE | MSG_DEBUG | MSG_UNIMPLEMENTED => Ok(Got::Nothing),
            MSG_KEXINIT => self.on_kexinit(start, len, seq, host),
            MSG_KEX_ECDH_INIT => self.on_ecdh_init(start, len, host),
            MSG_NEWKEYS => self.on_newkeys(len),
            MSG_SERVICE_REQUEST if self.stage == Stage::Service => self.on_service(start, len),
            MSG_USERAUTH_REQUEST if self.stage == Stage::Auth => self.on_userauth(start, len, host),
            // RFC 4252 section 5.1: after success, further requests are
            // ignored.
            MSG_USERAUTH_REQUEST if self.stage == Stage::Connected => Ok(Got::Nothing),
            _ if self.stage != Stage::Connected && defined(msg) => {
                Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a message out of order before login"))
            }
            MSG_GLOBAL_REQUEST => {
                let mut r = Reader::new(&self.inbuf[start + 1..start + len]);
                let want_reply = r.string().and_then(|_| r.boolean()).ok_or_else(|| self.malformed())?;
                if want_reply {
                    self.send(|w| {
                        w.byte(MSG_REQUEST_FAILURE);
                    })?;
                }
                Ok(Got::Nothing)
            }
            // The answers to our keepalives: the client is there.
            MSG_REQUEST_SUCCESS | MSG_REQUEST_FAILURE => {
                self.keepalives = 0;
                Ok(Got::Nothing)
            }
            MSG_CHANNEL_OPEN => self.on_channel_open(start, len),
            MSG_CHANNEL_WINDOW_ADJUST..=MSG_CHANNEL_FAILURE => self.on_channel(msg, start, len),
            _ => {
                self.send(|w| {
                    w.byte(MSG_UNIMPLEMENTED).u32(seq);
                })?;
                Ok(Got::Nothing)
            }
        }
    }

    fn malformed(&mut self) -> Error {
        self.fail(DISCONNECT_PROTOCOL_ERROR, "a malformed message")
    }

    // ---- The key exchange. ----

    fn on_kexinit(&mut self, start: usize, len: usize, seq: u32, host: &mut impl Host) -> Result<Got, Error> {
        if self.kex.got_kexinit {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a second KEXINIT in one key exchange"));
        }
        let first = self.stage == Stage::FirstKex;
        if !self.kex.active {
            // The client begins a new exchange: ours answers it.
            self.send_kexinit(host)?;
        }

        let payload = &self.inbuf[start..start + len];
        let mut r = Reader::new(payload);
        let parsed = (|| {
            r.bytes(17)?; // the message number and the cookie
            let kex = r.string()?;
            let hostkey = r.string()?;
            let enc_cs = r.string()?;
            let enc_sc = r.string()?;
            for _ in 0..2 {
                r.string()?; // MACs: none with an AEAD cipher
            }
            let comp_cs = r.string()?;
            let comp_sc = r.string()?;
            for _ in 0..2 {
                r.string()?; // languages
            }
            let follows = r.boolean()?;
            r.u32()?;
            Some((kex, hostkey, enc_cs, enc_sc, comp_cs, comp_sc, follows))
        })();
        let Some((kex, hostkey, enc_cs, enc_sc, comp_cs, comp_sc, follows)) = parsed else {
            return Err(self.malformed());
        };
        let Some(kex_alg) = negotiate(kex, &KEX_ALGS) else {
            return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "no key exchange in common"));
        };
        if negotiate(hostkey, &[HOST_KEY_ALG]).is_none() {
            return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "no host key type in common"));
        }
        if !list_has(enc_cs, CIPHER) || !list_has(enc_sc, CIPHER) {
            return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "no cipher in common"));
        }
        if !list_has(comp_cs, b"none") || !list_has(comp_sc, b"none") {
            return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "no compression in common"));
        }
        // A guess is right only when both first entries are what was
        // chosen.
        let first_of = |l: &[u8]| -> usize { l.iter().position(|&b| b == b',').unwrap_or(l.len()) };
        let guessed_right = kex[..first_of(kex)] == *kex_alg && hostkey[..first_of(hostkey)] == *HOST_KEY_ALG;
        let skip_next = follows && !guessed_right;
        // Strict key exchange is decided by the first KEXINITs alone, and
        // only when both sides offered it: ours is read from what we sent,
        // not assumed from what send_kexinit writes.
        let mut ours = Reader::new(&self.kex.ours[..self.kex.ours_len]);
        let we_offered = ours.bytes(17).and_then(|_| ours.string()).is_some_and(|l| list_has(l, STRICT_S));
        let strict = first && we_offered && list_has(kex, STRICT_C);

        let mut h = Sha256::new();
        hash_string(&mut h, &self.v_c[..self.v_c_len]);
        hash_string(&mut h, VERSION);
        hash_string(&mut h, payload);
        hash_string(&mut h, &self.kex.ours[..self.kex.ours_len]);

        if strict {
            self.strict = true;
            if seq != 0 {
                return Err(self.fail(
                    DISCONNECT_PROTOCOL_ERROR,
                    "strict KEX: the client's KEXINIT was not its first packet",
                ));
            }
        }
        self.kex.got_kexinit = true;
        self.kex.skip_next = skip_next;
        self.kex.hash = Some(h);
        Ok(Got::Nothing)
    }

    fn on_ecdh_init(&mut self, start: usize, len: usize, host: &mut impl Host) -> Result<Got, Error> {
        if !self.kex.got_kexinit || self.kex.next_recv.is_some() {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "KEX_ECDH_INIT out of order"));
        }
        if core::mem::take(&mut self.kex.skip_next) {
            return Ok(Got::Nothing);
        }
        let mut r = Reader::new(&self.inbuf[start + 1..start + len]);
        // RFC 8731 section 3: a public key that is not 32 bytes is an error.
        let q_c: [u8; 32] = match r.string() {
            Some(q) if q.len() == 32 && r.done() => q.try_into().unwrap(),
            _ => return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "the client's key is not 32 bytes")),
        };
        let mut secret = [0u8; 32];
        host.random(&mut secret);
        let q_s = ed25519::x25519_public(&secret);
        let shared = ed25519::x25519_shared(&secret, &q_c);
        wipe(&mut secret);
        let Some(mut shared) = shared else {
            return Err(self.fail(DISCONNECT_KEY_EXCHANGE_FAILED, "an all-zero shared secret"));
        };
        // RFC 8731 section 3.1: the shared secret's bytes, read as a
        // big-endian number, are K, hashed as an mpint.
        let mut k = [0u8; 4 + 1 + 32];
        let k_len = wire::mpint(&shared, &mut k);
        wipe(&mut shared);

        let blob = key_blob(&self.host_public);
        let mut h = self.kex.hash.take().unwrap();
        hash_string(&mut h, &blob);
        hash_string(&mut h, &q_c);
        hash_string(&mut h, &q_s);
        h.update(&k[..k_len]);
        let hash = h.finalize();
        let session_id = *self.session_id.get_or_insert(hash);

        let sig = self.host_key.as_ref().unwrap().sign(&hash);
        let mut sig_blob = [0u8; 4 + 11 + 4 + 64];
        let mut w = Writer::new(&mut sig_blob);
        w.string(HOST_KEY_ALG).string(&sig);
        debug_assert_eq!(w.ok(), Some(sig_blob.len()));

        self.send(|w| {
            w.byte(MSG_KEX_ECDH_REPLY).string(&blob).string(&q_s).string(&sig_blob);
        })?;
        self.send(|w| {
            w.byte(MSG_NEWKEYS);
        })?;
        // Our NEWKEYS is out: everything after it is under the new key.
        let mut key_s = derive(&k[..k_len], &hash, b'D', &session_id);
        let mut key_c = derive(&k[..k_len], &hash, b'C', &session_id);
        wipe(&mut k);
        self.send_cipher = Some(SshCipher::new(&key_s));
        self.kex.next_recv = Some(SshCipher::new(&key_c));
        wipe(&mut key_s);
        wipe(&mut key_c);
        self.sent_under_key = 0;
        if self.strict {
            self.send_seq = 0;
        }
        Ok(Got::Nothing)
    }

    fn on_newkeys(&mut self, len: usize) -> Result<Got, Error> {
        if len != 1 {
            return Err(self.malformed());
        }
        let Some(c) = self.kex.next_recv.take() else {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "NEWKEYS before the key exchange"));
        };
        self.recv_cipher = Some(c);
        if self.strict {
            self.recv_seq = 0;
        }
        self.kex.active = false;
        self.kex.got_kexinit = false;
        if self.stage == Stage::FirstKex {
            self.stage = Stage::Service;
        }
        Ok(Got::Nothing)
    }

    /// Our KEXINIT, its payload kept for the exchange hash.
    fn send_kexinit(&mut self, host: &mut impl Host) -> Result<(), Error> {
        let mut cookie = [0u8; 16];
        host.random(&mut cookie);
        let first = self.stage == Stage::Version || self.stage == Stage::FirstKex;
        let mut ours = [0u8; 512];
        let mut w = Writer::new(&mut ours);
        w.byte(MSG_KEXINIT).bytes(&cookie);
        // The strict marker goes in the first KEXINIT only (PROTOCOL 1.10).
        let mut kex_list = [0u8; 128];
        let mut k = Writer::new(&mut kex_list);
        k.bytes(KEX_ALGS[0]).byte(b',').bytes(KEX_ALGS[1]);
        if first {
            k.byte(b',').bytes(STRICT_S);
        }
        let k_len = k.ok().expect("the list fits");
        w.string(&kex_list[..k_len]);
        w.string(HOST_KEY_ALG).string(CIPHER).string(CIPHER);
        // No MAC: chacha20-poly1305 has its own, and OpenSSH chooses none
        // for a cipher that does.
        w.string(b"").string(b"").string(b"none").string(b"none").string(b"").string(b"");
        w.boolean(false).u32(0);
        let n = w.ok().expect("our KEXINIT fits");
        self.kex.ours = ours;
        self.kex.ours_len = n;
        self.kex.active = true;
        self.send(|w| {
            w.bytes(&ours[..n]);
        })
    }

    // ---- Authentication. ----

    fn on_service(&mut self, start: usize, len: usize) -> Result<Got, Error> {
        let mut r = Reader::new(&self.inbuf[start + 1..start + len]);
        match r.string() {
            Some(b"ssh-userauth") if r.done() => {
                self.send(|w| {
                    w.byte(MSG_SERVICE_ACCEPT).string(b"ssh-userauth");
                })?;
                self.stage = Stage::Auth;
                Ok(Got::Nothing)
            }
            _ => Err(self.fail(DISCONNECT_SERVICE_NOT_AVAILABLE, "a service other than ssh-userauth")),
        }
    }

    fn on_userauth(&mut self, start: usize, len: usize, host: &mut impl Host) -> Result<Got, Error> {
        self.auth_requests += 1;
        if self.auth_requests > MAX_AUTH_REQUESTS {
            return Err(self.fail(DISCONNECT_NO_MORE_AUTH_METHODS, "too many authentication requests"));
        }
        let payload = &self.inbuf[start..start + len];
        let mut r = Reader::new(payload);
        r.byte();
        let (Some(user), Some(service), Some(method)) = (r.string(), r.string(), r.string()) else {
            return Err(self.malformed());
        };
        if method != b"publickey" || service != b"ssh-connection" || user.len() > USER_MAX {
            // "none" is how a client asks which methods there are: it is
            // not counted as a failure.
            return self.auth_failure(method != b"none");
        }
        let (Some(signed), Some(alg), Some(blob)) = (r.boolean(), r.string(), r.string()) else {
            return Err(self.malformed());
        };
        let key = match parse_key_blob(blob) {
            Some(k) if alg == HOST_KEY_ALG => k,
            _ => return self.auth_failure(true),
        };
        if !signed {
            // The query: may this key log in?
            if !r.done() || !host.authorized(user, &key) {
                return self.auth_failure(true);
            }
            let blob = key_blob(&key);
            self.send(|w| {
                w.byte(MSG_USERAUTH_PK_OK).string(HOST_KEY_ALG).string(&blob);
            })?;
            return Ok(Got::Nothing);
        }
        // RFC 4252 section 7: the signature is over the session identifier
        // as a string, then this request up to the signature.
        let signed_len = r.pos();
        let sig = (|| {
            let mut s = Reader::new(r.string()?);
            if !r.done() || s.string()? != HOST_KEY_ALG {
                return None;
            }
            let sig: [u8; 64] = s.string()?.try_into().ok()?;
            s.done().then_some(sig)
        })();
        let Some(sig) = sig else {
            return self.auth_failure(true);
        };
        let session_id = self.session_id.expect("keys are in");
        let mut prefix = [0u8; 36];
        prefix[..4].copy_from_slice(&32u32.to_be_bytes());
        prefix[4..].copy_from_slice(&session_id);
        let ok = ed25519::verify_prefixed(&key, &prefix, &payload[..signed_len], &sig)
            && host.authorized(user, &key);
        if !ok {
            return self.auth_failure(true);
        }
        let n = user.len();
        let mut name = [0u8; USER_MAX];
        name[..n].copy_from_slice(user);
        self.user = name;
        self.user_len = n;
        self.stage = Stage::Connected;
        self.send(|w| {
            w.byte(MSG_USERAUTH_SUCCESS);
        })?;
        Ok(Got::Nothing)
    }

    fn auth_failure(&mut self, counted: bool) -> Result<Got, Error> {
        if counted {
            self.auth_failures += 1;
            if self.auth_failures >= MAX_AUTH_FAILURES {
                return Err(self.fail(DISCONNECT_NO_MORE_AUTH_METHODS, "no more authentication attempts"));
            }
        }
        self.send(|w| {
            w.byte(MSG_USERAUTH_FAILURE).string(b"publickey").boolean(false);
        })?;
        Ok(Got::Nothing)
    }

    // ---- The channel. ----

    fn on_channel_open(&mut self, start: usize, len: usize) -> Result<Got, Error> {
        let mut r = Reader::new(&self.inbuf[start + 1..start + len]);
        let (Some(kind), Some(sender), Some(window), Some(max)) = (r.string(), r.u32(), r.u32(), r.u32()) else {
            return Err(self.malformed());
        };
        let refusal = if kind != b"session" {
            Some((OPEN_UNKNOWN_CHANNEL_TYPE, &b"only session channels"[..]))
        } else if self.channel.used {
            Some((OPEN_RESOURCE_SHORTAGE, &b"one session a connection"[..]))
        } else {
            None
        };
        if let Some((reason, why)) = refusal {
            self.send(|w| {
                w.byte(MSG_CHANNEL_OPEN_FAILURE).u32(sender).u32(reason).string(why).string(b"");
            })?;
            return Ok(Got::Nothing);
        }
        self.send(|w| {
            w.byte(MSG_CHANNEL_OPEN_CONFIRMATION).u32(sender).u32(0).u32(WINDOW).u32(CHANNEL_MAX_PACKET);
        })?;
        self.channel = Channel {
            open: true,
            used: true,
            remote_id: sender,
            remote_window: window,
            remote_max: max,
            local_window: WINDOW,
            consumed: 0,
            exec: false,
            pty: false,
            eof_received: false,
            eof_sent: false,
            close_sent: false,
        };
        Ok(Got::Nothing)
    }

    fn on_channel(&mut self, msg: u8, start: usize, len: usize) -> Result<Got, Error> {
        let body = start + 1;
        let mut r = Reader::new(&self.inbuf[body..start + len]);
        if r.u32() != Some(0) || !self.channel.open {
            return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "a message for a channel that is not open"));
        }
        match msg {
            MSG_CHANNEL_WINDOW_ADJUST => {
                let add = r.u32().ok_or_else(|| self.malformed())?;
                // RFC 4254 section 5.2: a window is at most 2^32 - 1.
                self.channel.remote_window = self.channel.remote_window.saturating_add(add);
                Ok(Got::Nothing)
            }
            MSG_CHANNEL_DATA | MSG_CHANNEL_EXTENDED_DATA => {
                if msg == MSG_CHANNEL_EXTENDED_DATA && r.u32().is_none() {
                    return Err(self.malformed());
                }
                let at = body + r.pos() + 4;
                let Some(data) = r.string() else {
                    return Err(self.malformed());
                };
                let n = data.len() as u32;
                if n > self.channel.local_window || n > CHANNEL_MAX_PACKET {
                    return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "more data than the window"));
                }
                if self.channel.eof_received {
                    return Err(self.fail(DISCONNECT_PROTOCOL_ERROR, "data after EOF"));
                }
                self.channel.local_window -= n;
                self.channel.consumed += n;
                if self.channel.consumed >= WINDOW / 2 && !self.channel.close_sent {
                    let (id, add) = (self.channel.remote_id, self.channel.consumed);
                    self.send(|w| {
                        w.byte(MSG_CHANNEL_WINDOW_ADJUST).u32(id).u32(add);
                    })?;
                    self.channel.local_window += add;
                    self.channel.consumed = 0;
                }
                // Standard error from a client means nothing to a command,
                // and once our CLOSE is out there is no command to give
                // input to.
                let wanted = msg == MSG_CHANNEL_DATA && n > 0 && !self.channel.close_sent;
                Ok(if wanted { Got::Data(at, n as usize) } else { Got::Nothing })
            }
            MSG_CHANNEL_EOF => {
                if core::mem::replace(&mut self.channel.eof_received, true) || self.channel.close_sent {
                    return Ok(Got::Nothing);
                }
                Ok(Got::Eof)
            }
            MSG_CHANNEL_CLOSE => {
                if !self.channel.close_sent {
                    let id = self.channel.remote_id;
                    self.send(|w| {
                        w.byte(MSG_CHANNEL_CLOSE).u32(id);
                    })?;
                    self.channel.close_sent = true;
                }
                self.channel.open = false;
                Ok(Got::Closed)
            }
            MSG_CHANNEL_REQUEST => {
                let (Some(kind), Some(want_reply)) = (r.string(), r.boolean()) else {
                    return Err(self.malformed());
                };
                let id = self.channel.remote_id;
                if kind == b"exec" && !self.channel.exec && !self.channel.close_sent {
                    let at = body + r.pos() + 4;
                    let Some(command) = r.string() else {
                        return Err(self.malformed());
                    };
                    let n = command.len();
                    self.channel.exec = true;
                    if want_reply {
                        self.send(|w| {
                            w.byte(MSG_CHANNEL_SUCCESS).u32(id);
                        })?;
                    }
                    return Ok(Got::Exec(at, n));
                }
                // A terminal, before the session starts, once (SSH step
                // 7e): RFC 4254 section 6.2, its TERM, its size in
                // characters and pixels, and its modes, which the board's
                // one terminal discipline does not read.
                if kind == b"pty-req" && !self.channel.exec && !self.channel.pty && !self.channel.close_sent {
                    let (Some(_term), Some(cols), Some(rows), Some(_w), Some(_h), Some(_modes)) =
                        (r.string(), r.u32(), r.u32(), r.u32(), r.u32(), r.string())
                    else {
                        return Err(self.malformed());
                    };
                    self.channel.pty = true;
                    if want_reply {
                        self.send(|w| {
                            w.byte(MSG_CHANNEL_SUCCESS).u32(id);
                        })?;
                    }
                    return Ok(Got::Pty(cols, rows));
                }
                // The session's shell, in place of a command (section 6.5).
                if kind == b"shell" && !self.channel.exec && !self.channel.close_sent {
                    self.channel.exec = true;
                    if want_reply {
                        self.send(|w| {
                            w.byte(MSG_CHANNEL_SUCCESS).u32(id);
                        })?;
                    }
                    return Ok(Got::Shell);
                }
                // A new size for the terminal (section 6.7), which wants no
                // reply.
                if kind == b"window-change" && self.channel.pty && !self.channel.close_sent {
                    let (Some(cols), Some(rows), Some(_w), Some(_h)) = (r.u32(), r.u32(), r.u32(), r.u32()) else {
                        return Err(self.malformed());
                    };
                    return Ok(Got::Resize(cols, rows));
                }
                // env, subsystem, x11-req and the rest: not served.
                if want_reply && !self.channel.close_sent {
                    self.send(|w| {
                        w.byte(MSG_CHANNEL_FAILURE).u32(id);
                    })?;
                }
                Ok(Got::Nothing)
            }
            // MSG_CHANNEL_SUCCESS, MSG_CHANNEL_FAILURE: answers to requests
            // we have not made.
            _ => Ok(Got::Nothing),
        }
    }

    fn send_channel_data(&mut self, data: &[u8], ext: Option<u32>) -> usize {
        let c = &self.channel;
        if !self.live || self.kex.active || !c.open || !c.exec || c.eof_sent {
            return 0;
        }
        let room = self.room().saturating_sub(RESERVE + OVERHEAD + 12);
        let n = data
            .len()
            .min(c.remote_window as usize)
            .min(c.remote_max as usize)
            .min(DATA_MAX)
            .min(room);
        if n == 0 {
            return 0;
        }
        let id = c.remote_id;
        let sent = self.send(|w| {
            match ext {
                None => w.byte(MSG_CHANNEL_DATA).u32(id),
                Some(code) => w.byte(MSG_CHANNEL_EXTENDED_DATA).u32(id).u32(code),
            };
            w.string(&data[..n]);
        });
        if sent.is_err() {
            return 0;
        }
        self.channel.remote_window -= n as u32;
        n
    }

    // ---- Sending. ----

    /// Free bytes at the end of the output once it is compacted.
    fn room(&self) -> usize {
        OUT_MAX - (self.out_end - self.out_start)
    }

    /// Ends the connection with a DISCONNECT, when there is room for one.
    fn fail(&mut self, reason: u32, why: &'static str) -> Error {
        if self.live {
            let _ = self.send(|w| {
                w.byte(MSG_DISCONNECT).u32(reason).string(why.as_bytes()).string(b"");
            });
        }
        self.live = false;
        Error(why)
    }

    /// One packet, its payload written by `f`, framed, padded and sealed
    /// into the output.
    fn send(&mut self, f: impl FnOnce(&mut Writer)) -> Result<(), Error> {
        if self.out_start > 0 {
            self.outbuf.copy_within(self.out_start..self.out_end, 0);
            self.out_end -= self.out_start;
            self.out_start = 0;
        }
        let o = self.out_end;
        let limit = OUT_MAX.saturating_sub(16 + TAG);
        if limit < o + 5 {
            return Err(Error("the output is full"));
        }
        let mut w = Writer::new(&mut self.outbuf[o + 5..limit]);
        f(&mut w);
        let Some(p) = w.ok() else {
            self.live = false;
            return Err(Error("the output is full"));
        };
        if self.sent_under_key == u32::MAX {
            self.live = false;
            return Err(Error("2^32 packets under one key: the client never rekeyed"));
        }
        let encrypted = self.send_cipher.is_some();
        // See next_packet for which bytes the padding aligns.
        let unpadded = if encrypted { 1 + p } else { 5 + p };
        let mut pad = 8 - unpadded % 8;
        if pad < 4 {
            pad += 8;
        }
        let len = 1 + p + pad;
        self.outbuf[o..o + 4].copy_from_slice(&(len as u32).to_be_bytes());
        self.outbuf[o + 4] = pad as u8;
        self.outbuf[o + 5 + p..o + 5 + p + pad].fill(0);
        let mut end = o + 4 + len;
        if let Some(c) = &self.send_cipher {
            let tag = c.seal(self.send_seq, &mut self.outbuf[o..end]).expect("a packet is longer than 4");
            self.outbuf[end..end + TAG].copy_from_slice(&tag);
            end += TAG;
        }
        self.out_end = end;
        self.send_seq = self.send_seq.wrapping_add(1);
        self.sent_under_key += 1;
        Ok(())
    }
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `msg` has a meaning in the protocols this engine speaks (RFC
/// 4250 section 4.1, RFC 8731, and EXT_INFO and NEWCOMPRESS from RFC
/// 8308). One that does, out of order, ends the connection; one that does
/// not is answered with UNIMPLEMENTED, as RFC 4253 section 11.4 requires.
fn defined(msg: u8) -> bool {
    matches!(msg, 1..=8 | 20 | 21 | 30 | 31 | 50..=53 | 60 | 80..=82 | 90..=100)
}

fn hash_string(h: &mut Sha256, s: &[u8]) {
    h.update(&(s.len() as u32).to_be_bytes());
    h.update(s);
}

/// RFC 4253 section 7.2: `HASH(K || H || letter || session_id)`, extended
/// by `HASH(K || H || K1)` to the 64 bytes chacha20-poly1305 takes. `k` is
/// K as an mpint, its length field included.
fn derive(k: &[u8], h: &[u8; 32], letter: u8, session_id: &[u8; 32]) -> [u8; 64] {
    let mut s = Sha256::new();
    s.update(k);
    s.update(h);
    s.update(&[letter]);
    s.update(session_id);
    let k1 = s.finalize();
    let mut s = Sha256::new();
    s.update(k);
    s.update(h);
    s.update(&k1);
    let k2 = s.finalize();
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(&k1);
    out[32..].copy_from_slice(&k2);
    out
}

const _: () = assert!(KEY_BLOB_LEN == 51);

/// A client of our own, enough to reach the engine's refusals that the
/// Mac's `ssh` never sends: it signs correctly, and asks before it signs.
/// It shares my reading of the RFCs, so it checks the engine's logic, not
/// its interoperation; `make test-sshproto` is that check.
#[cfg(test)]
mod tests {
    use super::*;

    struct TestHost {
        next: u8,
        allowed: [u8; 32],
    }

    impl Host for TestHost {
        fn random(&mut self, out: &mut [u8]) {
            for b in out.iter_mut() {
                self.next = self.next.wrapping_mul(13).wrapping_add(7);
                *b = self.next;
            }
        }
        fn authorized(&mut self, user: &[u8], key: &[u8; 32]) -> bool {
            user == b"test" && *key == self.allowed
        }
    }

    const HOST_SECRET: [u8; 32] = [1; 32];
    const USER_SECRET: [u8; 32] = [2; 32];
    const OTHER_SECRET: [u8; 32] = [3; 32];
    const CLIENT_KEX: &[u8] = b"curve25519-sha256,kex-strict-c-v00@openssh.com";

    struct Client {
        server: Server,
        host: TestHost,
        /// Bytes the server sent that the client has not read.
        from_server: Vec<u8>,
        send_seq: u32,
        recv_seq: u32,
        send: Option<SshCipher>,
        recv: Option<SshCipher>,
        session_id: [u8; 32],
        events: Vec<String>,
        error: Option<Error>,
    }

    fn payload(f: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut buf = vec![0u8; MAX_PACKET];
        let mut w = Writer::new(&mut buf);
        f(&mut w);
        let n = w.ok().unwrap();
        buf.truncate(n);
        buf
    }

    impl Client {
        fn new() -> Client {
            let mut host = TestHost { next: 0, allowed: ed25519::public_key(&USER_SECRET) };
            let mut server = Server::new();
            server.start(&HOST_SECRET, &mut host);
            Client {
                server,
                host,
                from_server: Vec::new(),
                send_seq: 0,
                recv_seq: 0,
                send: None,
                recv: None,
                session_id: [0; 32],
                events: Vec::new(),
                error: None,
            }
        }

        /// Hands the server `bytes` and runs it until it wants more. After
        /// an error nothing more is fed, so the first error is the one kept.
        fn feed(&mut self, bytes: &[u8]) {
            if self.error.is_some() {
                return;
            }
            let mut off = 0;
            while off < bytes.len() || off == 0 {
                off += self.server.receive(&bytes[off..]);
                loop {
                    match self.server.poll(&mut self.host) {
                        Ok(None) => break,
                        Ok(Some(e)) => self.events.push(format!("{e:?}")),
                        Err(e) => {
                            self.error = Some(e);
                            break;
                        }
                    }
                }
                if self.error.is_some() || bytes.is_empty() {
                    break;
                }
            }
            let out = self.server.output().to_vec();
            self.server.consume_output(out.len());
            self.from_server.extend_from_slice(&out);
        }

        fn send_packet(&mut self, p: &[u8]) {
            let enc = self.send.is_some();
            let unpadded = if enc { 1 + p.len() } else { 5 + p.len() };
            let mut pad = 8 - unpadded % 8;
            if pad < 4 {
                pad += 8;
            }
            let len = 1 + p.len() + pad;
            let mut pkt = (len as u32).to_be_bytes().to_vec();
            pkt.push(pad as u8);
            pkt.extend_from_slice(p);
            pkt.extend(std::iter::repeat_n(0, pad));
            if let Some(c) = &self.send {
                let tag = c.seal(self.send_seq, &mut pkt).unwrap();
                pkt.extend_from_slice(&tag);
            }
            self.send_seq = self.send_seq.wrapping_add(1);
            self.feed(&pkt);
        }

        fn version(&mut self) -> Vec<u8> {
            let nl = self.from_server.iter().position(|&b| b == b'\n').unwrap();
            let line: Vec<u8> = self.from_server.drain(..=nl).collect();
            line[..line.len() - 2].to_vec()
        }

        /// The server's next packet's payload, if a whole one has come.
        fn recv_packet(&mut self) -> Option<Vec<u8>> {
            let buf = &mut self.from_server;
            if buf.len() < 4 {
                return None;
            }
            let first: [u8; 4] = buf[..4].try_into().unwrap();
            let (len, tag) = match &self.recv {
                Some(c) => (c.length(self.recv_seq, &first) as usize, 16),
                None => (u32::from_be_bytes(first) as usize, 0),
            };
            if buf.len() < 4 + len + tag {
                return None;
            }
            let mut pkt: Vec<u8> = buf.drain(..4 + len + tag).collect();
            if let Some(c) = &self.recv {
                let t: [u8; 16] = pkt[4 + len..].try_into().unwrap();
                assert!(c.open(self.recv_seq, &mut pkt[..4 + len], &t), "the server's MAC");
            }
            self.recv_seq = self.recv_seq.wrapping_add(1);
            let pad = pkt[4] as usize;
            Some(pkt[5..4 + len - pad].to_vec())
        }

        fn expect(&mut self, msg: u8) -> Vec<u8> {
            let p = self.recv_packet().unwrap_or_else(|| panic!("no packet; wanted {msg}"));
            assert_eq!(p[0], msg, "wanted message {msg}");
            p
        }

        /// The version lines and the key exchange, to keys in both
        /// directions: what the engine must get right for anything else.
        fn kex(&mut self, q_c_secret: &[u8; 32], q_c: Option<&[u8]>) -> bool {
            let v_c = b"SSH-2.0-test";
            let mut line = v_c.to_vec();
            line.extend_from_slice(b"\r\n");
            self.feed(&line);
            let v_s = self.version();
            assert_eq!(v_s, VERSION);
            let i_s = self.expect(MSG_KEXINIT);
            let i_c = payload(|w| {
                w.byte(MSG_KEXINIT).bytes(&[9; 16]).string(CLIENT_KEX).string(b"ssh-ed25519");
                w.string(CIPHER).string(CIPHER).string(b"").string(b"").string(b"none").string(b"none");
                w.string(b"").string(b"").boolean(false).u32(0);
            });
            self.send_packet(&i_c);
            let ours = ed25519::x25519_public(q_c_secret);
            let q_c = q_c.unwrap_or(&ours).to_vec();
            self.send_packet(&payload(|w| {
                w.byte(MSG_KEX_ECDH_INIT).string(&q_c);
            }));
            if self.error.is_some() {
                return false;
            }
            let reply = self.expect(MSG_KEX_ECDH_REPLY);
            self.expect(MSG_NEWKEYS);
            let mut r = Reader::new(&reply[1..]);
            let k_s = r.string().unwrap().to_vec();
            let q_s: [u8; 32] = r.string().unwrap().try_into().unwrap();
            let sig = r.string().unwrap().to_vec();
            let shared = ed25519::x25519_shared(q_c_secret, &q_s).unwrap();
            let mut k = [0u8; 37];
            let k_len = wire::mpint(&shared, &mut k);
            let mut h = Sha256::new();
            for s in [&v_c[..], &v_s, &i_c, &i_s, &k_s, &q_c, &q_s] {
                hash_string(&mut h, s);
            }
            h.update(&k[..k_len]);
            let hash = h.finalize();
            self.session_id = hash;
            // The host's signature over H, by the key in K_S.
            let host_pub = parse_key_blob(&k_s).unwrap();
            let mut sr = Reader::new(&sig);
            assert_eq!(sr.string().unwrap(), b"ssh-ed25519");
            let s: [u8; 64] = sr.string().unwrap().try_into().unwrap();
            assert!(ed25519::verify(&host_pub, &hash, &s), "the host's signature");
            self.recv = Some(SshCipher::new(&derive(&k[..k_len], &hash, b'D', &hash)));
            self.recv_seq = 0;
            self.send_packet(&[MSG_NEWKEYS]);
            self.send = Some(SshCipher::new(&derive(&k[..k_len], &hash, b'C', &hash)));
            self.send_seq = 0;
            true
        }

        fn service(&mut self) {
            self.send_packet(&payload(|w| {
                w.byte(MSG_SERVICE_REQUEST).string(b"ssh-userauth");
            }));
            self.expect(MSG_SERVICE_ACCEPT);
        }

        /// A signed `publickey` request for `blob_key`'s blob, signed by
        /// `signer` over `session_id`.
        fn signed_auth(&mut self, user: &[u8], blob_key: &[u8; 32], signer: &[u8; 32], session_id: &[u8; 32]) {
            let blob = key_blob(blob_key);
            let body = payload(|w| {
                w.byte(MSG_USERAUTH_REQUEST).string(user).string(b"ssh-connection").string(b"publickey");
                w.boolean(true).string(b"ssh-ed25519").string(&blob);
            });
            let mut signed = payload(|w| {
                w.string(session_id);
            });
            signed.extend_from_slice(&body);
            let sig = ed25519::sign(signer, &signed);
            let sig_blob = payload(|w| {
                w.string(b"ssh-ed25519").string(&sig);
            });
            let mut p = body;
            p.extend_from_slice(&payload(|w| {
                w.string(&sig_blob);
            }));
            self.send_packet(&p);
        }

        fn logged_in() -> Client {
            let mut c = Client::new();
            assert!(c.kex(&[5; 32], None));
            c.service();
            let user_pub = ed25519::public_key(&USER_SECRET);
            let sid = c.session_id;
            c.signed_auth(b"test", &user_pub, &USER_SECRET, &sid);
            c.expect(MSG_USERAUTH_SUCCESS);
            c
        }
    }

    #[test]
    fn a_session_runs_a_command() {
        let mut c = Client::logged_in();
        assert_eq!(c.server.user(), Some(&b"test"[..]));
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_OPEN).string(b"session").u32(7).u32(1 << 20).u32(32768);
        }));
        let conf = c.expect(MSG_CHANNEL_OPEN_CONFIRMATION);
        assert_eq!(&conf[1..5], &7u32.to_be_bytes());
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"exec").boolean(true).string(b"ls /");
        }));
        c.expect(MSG_CHANNEL_SUCCESS);
        assert_eq!(c.events, ["Exec([108, 115, 32, 47])"]);
        assert_eq!(c.server.send_data(b"hi\n"), 3);
        assert!(c.server.finish(3));
        c.feed(&[]);
        let data = c.expect(MSG_CHANNEL_DATA);
        assert_eq!(&data[9..], b"hi\n");
        c.expect(MSG_CHANNEL_EOF);
        let st = c.expect(MSG_CHANNEL_REQUEST);
        assert!(st.ends_with(&[0, 0, 0, 3]));
        c.expect(MSG_CHANNEL_CLOSE);
        assert_eq!(c.error, None);
    }

    /// A logged-in client with one session channel open, as id 0 to it.
    fn with_channel() -> Client {
        let mut c = Client::logged_in();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_OPEN).string(b"session").u32(7).u32(1 << 20).u32(32768);
        }));
        c.expect(MSG_CHANNEL_OPEN_CONFIRMATION);
        c
    }

    fn pty_req(c: &mut Client, cols: u32, rows: u32) {
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"pty-req").boolean(true);
            w.string(b"xterm-256color").u32(cols).u32(rows).u32(0).u32(0).string(&[0]);
        }));
    }

    fn window_change(c: &mut Client, cols: u32, rows: u32) {
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"window-change").boolean(false);
            w.u32(cols).u32(rows).u32(0).u32(0);
        }));
    }

    #[test]
    fn a_session_with_a_terminal_runs_a_shell_and_follows_its_size() {
        let mut c = with_channel();
        pty_req(&mut c, 80, 24);
        c.expect(MSG_CHANNEL_SUCCESS);
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"shell").boolean(true);
        }));
        c.expect(MSG_CHANNEL_SUCCESS);
        window_change(&mut c, 101, 33);
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_DATA).u32(0).string(b"ls\r");
        }));
        assert_eq!(
            c.events,
            ["Pty { cols: 80, rows: 24 }", "Shell", "WindowChange { cols: 101, rows: 33 }", "Data([108, 115, 13])"]
        );
        // The shell's output goes out as a command's does.
        assert_eq!(c.server.send_data(b"$ "), 2);
        c.feed(&[]);
        let data = c.expect(MSG_CHANNEL_DATA);
        assert_eq!(&data[9..], b"$ ");
        assert_eq!(c.error, None);
    }

    #[test]
    fn a_terminal_is_granted_once_and_only_before_the_session_starts() {
        // A second pty-req is refused.
        let mut c = with_channel();
        pty_req(&mut c, 80, 24);
        c.expect(MSG_CHANNEL_SUCCESS);
        pty_req(&mut c, 90, 30);
        c.expect(MSG_CHANNEL_FAILURE);
        assert_eq!(c.events, ["Pty { cols: 80, rows: 24 }"]);
        // And one after the shell has started.
        let mut c = with_channel();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"shell").boolean(true);
        }));
        c.expect(MSG_CHANNEL_SUCCESS);
        pty_req(&mut c, 80, 24);
        c.expect(MSG_CHANNEL_FAILURE);
        // A shell after a command is refused too: one session, one start.
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"exec").boolean(true).string(b"id");
        }));
        c.expect(MSG_CHANNEL_FAILURE);
        assert_eq!(c.events, ["Shell"]);
        assert_eq!(c.error, None);
    }

    #[test]
    fn a_window_change_with_no_terminal_is_ignored() {
        let mut c = with_channel();
        window_change(&mut c, 101, 33);
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"shell").boolean(true);
        }));
        c.expect(MSG_CHANNEL_SUCCESS);
        assert_eq!(c.events, ["Shell"]);
        assert_eq!(c.error, None);
    }

    #[test]
    fn a_pty_req_cut_short_is_malformed() {
        let mut c = with_channel();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"pty-req").boolean(true);
            w.string(b"xterm").u32(80);
        }));
        assert!(c.error.is_some(), "a pty-req with no rows was taken");
    }

    #[test]
    fn a_keepalive_is_asked_after_login_and_counted_until_answered() {
        let mut c = Client::new();
        assert!(!c.server.keepalive(), "a keepalive before login");
        let mut c2 = Client::logged_in();
        assert!(c2.server.keepalive());
        assert!(c2.server.keepalive());
        assert_eq!(c2.server.unanswered_keepalives(), 2);
        c2.feed(&[]);
        for _ in 0..2 {
            let req = c2.expect(MSG_GLOBAL_REQUEST);
            let mut r = Reader::new(&req[1..]);
            assert_eq!(r.string(), Some(&b"keepalive@openssh.com"[..]));
            assert_eq!(r.boolean(), Some(true));
        }
        c2.send_packet(&payload(|w| {
            w.byte(MSG_REQUEST_FAILURE);
        }));
        assert_eq!(c2.server.unanswered_keepalives(), 0);
        assert_eq!(c2.error, None);
        // A new connection starts at none.
        assert!(c2.server.keepalive());
        c2.server.start(&HOST_SECRET, &mut c.host);
        assert_eq!(c2.server.unanswered_keepalives(), 0);
    }

    #[test]
    fn a_refusal_is_a_version_line_and_a_plain_disconnect() {
        let mut out = [0u8; 256];
        let n = refusal(&mut out, DISCONNECT_TOO_MANY_CONNECTIONS, b"too many connections").unwrap();
        let line = VERSION.len() + 2;
        assert_eq!(&out[..line - 2], VERSION);
        assert_eq!(&out[line - 2..line], b"\r\n");
        let len = u32::from_be_bytes(out[line..line + 4].try_into().unwrap()) as usize;
        assert_eq!(line + 4 + len, n);
        assert_eq!((4 + len) % 8, 0, "a whole number of blocks");
        let pad = out[line + 4] as usize;
        assert!(pad >= 4);
        let payload = &out[line + 5..line + 4 + len - pad];
        let mut r = Reader::new(payload);
        assert_eq!(r.byte(), Some(MSG_DISCONNECT));
        // RFC 4253 section 11.1: SSH_DISCONNECT_TOO_MANY_CONNECTIONS.
        assert_eq!(r.u32(), Some(12));
        assert_eq!(r.string(), Some(&b"too many connections"[..]));
        assert_eq!(r.string(), Some(&b""[..]));
        assert!(refusal(&mut out[..40], 4, b"too many connections").is_none());
        assert!(refusal(&mut out, 4, &[b'x'; 201]).is_none());
    }

    #[test]
    fn a_signature_by_another_key_is_refused() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let user_pub = ed25519::public_key(&USER_SECRET);
        let sid = c.session_id;
        c.signed_auth(b"test", &user_pub, &OTHER_SECRET, &sid);
        c.expect(MSG_USERAUTH_FAILURE);
        assert_eq!(c.server.user(), None);
    }

    #[test]
    fn a_signature_over_another_session_is_refused() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let user_pub = ed25519::public_key(&USER_SECRET);
        let mut sid = c.session_id;
        sid[0] ^= 1;
        c.signed_auth(b"test", &user_pub, &USER_SECRET, &sid);
        c.expect(MSG_USERAUTH_FAILURE);
        assert_eq!(c.server.user(), None);
    }

    /// OpenSSH asks before it signs, so only a client of our own sends a
    /// signed request for a key that was never authorised.
    #[test]
    fn a_signed_request_for_a_key_not_authorised_is_refused() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let other_pub = ed25519::public_key(&OTHER_SECRET);
        let sid = c.session_id;
        c.signed_auth(b"test", &other_pub, &OTHER_SECRET, &sid);
        c.expect(MSG_USERAUTH_FAILURE);
        // The right key, as another user.
        let user_pub = ed25519::public_key(&USER_SECRET);
        c.signed_auth(b"root", &user_pub, &USER_SECRET, &sid);
        c.expect(MSG_USERAUTH_FAILURE);
        assert_eq!(c.server.user(), None);
    }

    #[test]
    fn the_query_answers_only_for_an_authorised_key() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        for (key, want) in [(USER_SECRET, MSG_USERAUTH_PK_OK), (OTHER_SECRET, MSG_USERAUTH_FAILURE)] {
            let blob = key_blob(&ed25519::public_key(&key));
            c.send_packet(&payload(|w| {
                w.byte(MSG_USERAUTH_REQUEST).string(b"test").string(b"ssh-connection").string(b"publickey");
                w.boolean(false).string(b"ssh-ed25519").string(&blob);
            }));
            c.expect(want);
        }
        assert_eq!(c.server.user(), None);
    }

    #[test]
    fn six_failures_end_the_connection() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let other_pub = ed25519::public_key(&OTHER_SECRET);
        let sid = c.session_id;
        for _ in 0..MAX_AUTH_FAILURES - 1 {
            c.signed_auth(b"test", &other_pub, &OTHER_SECRET, &sid);
            c.expect(MSG_USERAUTH_FAILURE);
        }
        c.signed_auth(b"test", &other_pub, &OTHER_SECRET, &sid);
        c.expect(MSG_DISCONNECT);
        assert_eq!(c.error, Some(Error("no more authentication attempts")));
    }

    #[test]
    fn a_channel_before_login_is_refused() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_OPEN).string(b"session").u32(0).u32(1024).u32(1024);
        }));
        c.expect(MSG_DISCONNECT);
        assert_eq!(c.error, Some(Error("a message out of order before login")));
    }

    #[test]
    fn a_small_order_or_short_client_key_is_refused() {
        let mut c = Client::new();
        assert!(!c.kex(&[5; 32], Some(&[0; 32])));
        assert_eq!(c.error, Some(Error("an all-zero shared secret")));
        let mut c = Client::new();
        assert!(!c.kex(&[5; 32], Some(&[9; 31])));
        assert_eq!(c.error, Some(Error("the client's key is not 32 bytes")));
    }


    /// The review of #538: `start` must not build a whole `Server` on the
    /// stack. One kept in a static is started on a thread whose stack is
    /// smaller than a `Server` and close to sshd's 56 KiB.
    #[test]
    fn start_does_not_put_a_server_on_the_stack() {
        static S: std::sync::Mutex<Server> = std::sync::Mutex::new(Server::new());
        assert!(core::mem::size_of::<Server>() > 64 * 1024);
        let t = std::thread::Builder::new().stack_size(48 * 1024).spawn(|| {
            let mut host = TestHost { next: 0, allowed: [0; 32] };
            let mut s = S.lock().unwrap();
            s.start(&HOST_SECRET, &mut host);
            s.start(&HOST_SECRET, &mut host);
            assert!(s.output().starts_with(VERSION));
        });
        t.unwrap().join().unwrap();
    }

    /// Requests that are not failures are counted too: `none` and a query
    /// for an authorised key, repeated, end the connection.
    #[test]
    fn requests_that_are_not_failures_are_bounded() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let blob = key_blob(&ed25519::public_key(&USER_SECRET));
        let mut answered = 0;
        while c.error.is_none() && answered < 1000 {
            c.send_packet(&payload(|w| {
                w.byte(MSG_USERAUTH_REQUEST).string(b"test").string(b"ssh-connection").string(b"publickey");
                w.boolean(false).string(b"ssh-ed25519").string(&blob);
            }));
            c.send_packet(&payload(|w| {
                w.byte(MSG_USERAUTH_REQUEST).string(b"test").string(b"ssh-connection").string(b"none");
            }));
            answered += 1;
        }
        assert_eq!(c.error, Some(Error("too many authentication requests")));
        // Two requests a round: the one past the limit is the next round's
        // first.
        assert_eq!(answered, MAX_AUTH_REQUESTS as usize / 2 + 1);
    }

    /// RFC 4253 section 11.4: a message number with no meaning is answered
    /// with UNIMPLEMENTED, before login too, and the login goes on.
    #[test]
    fn an_unknown_message_before_login_is_unimplemented() {
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        let seq = c.send_seq;
        c.send_packet(&[192, 1, 2, 3]);
        let u = c.expect(MSG_UNIMPLEMENTED);
        assert_eq!(&u[1..5], &seq.to_be_bytes());
        assert_eq!(c.error, None);
        let user_pub = ed25519::public_key(&USER_SECRET);
        let sid = c.session_id;
        c.signed_auth(b"test", &user_pub, &USER_SECRET, &sid);
        c.expect(MSG_USERAUTH_SUCCESS);
        // A message that has a meaning, out of order, still ends it.
        let mut c = Client::new();
        assert!(c.kex(&[5; 32], None));
        c.service();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_DATA).u32(0).string(b"x");
        }));
        assert_eq!(c.error, Some(Error("a message out of order before login")));
    }

    /// Once our CLOSE is sent, the command is over: input still on its way
    /// is dropped, not handed to the caller.
    #[test]
    fn no_input_after_the_command_has_ended() {
        let mut c = Client::logged_in();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_OPEN).string(b"session").u32(0).u32(1 << 20).u32(32768);
        }));
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"exec").boolean(false).string(b"x");
        }));
        assert!(c.server.finish(0));
        c.events.clear();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_DATA).u32(0).string(b"late");
        }));
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_EOF).u32(0);
        }));
        assert!(c.events.is_empty(), "{:?}", c.events);
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_CLOSE).u32(0);
        }));
        assert_eq!(c.events, ["Closed"]);
        assert_eq!(c.error, None);
    }


    /// The window is opened again once half of it is taken, and a packet
    /// of more data than we said we take is refused.
    #[test]
    fn the_window() {
        let mut c = Client::logged_in();
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_OPEN).string(b"session").u32(0).u32(1 << 20).u32(32768);
        }));
        c.expect(MSG_CHANNEL_OPEN_CONFIRMATION);
        c.send_packet(&payload(|w| {
            w.byte(MSG_CHANNEL_REQUEST).u32(0).string(b"exec").boolean(false).string(b"bytes");
        }));
        let chunk = vec![7u8; CHANNEL_MAX_PACKET as usize];
        let data = |c: &mut Client, d: &[u8]| {
            c.send_packet(&payload(|w| {
                w.byte(MSG_CHANNEL_DATA).u32(0).string(d);
            }))
        };
        data(&mut c, &chunk);
        assert!(c.recv_packet().is_none(), "no adjust after a quarter");
        data(&mut c, &chunk);
        let adj = c.expect(MSG_CHANNEL_WINDOW_ADJUST);
        assert_eq!(&adj[5..9], &(WINDOW / 2).to_be_bytes());
        assert_eq!(c.events.len(), 3, "the exec and two data events");
        let mut big = chunk.clone();
        big.push(0);
        data(&mut c, &big);
        assert_eq!(c.error, Some(Error("more data than the window")));
    }
}
