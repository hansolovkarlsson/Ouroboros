//! `dial` - open a TCP connection out of a machine's NIC via the Plan 9-style
//! `/net/tcp` connection files, send an optional request, and print what comes
//! back (the export-hardening cluster's dial-out consumer). The point is that
//! `<base>` selects *whose* network dials out: `dial /net …` uses this machine's
//! NIC; `dial /mnt/a/net …` (a remote-mounted export) dials out of **machine
//! A's** NIC - "use another machine's network," the last unshared resource.
//!
//! Usage: `dial <base> <ip> <port> [request words...]`
//!   e.g. `dial /net 10.0.2.2 8000 GET / HTTP/1.0`   (local)
//!        `dial /mnt/a/net 93.184.216.34 80 GET / HTTP/1.0`  (out of A's NIC)
//!
//! It's a thin client over `ulib`'s fs helpers: read `<base>/tcp/clone` for a
//! connection number N, write `connect ip!port` to `<base>/tcp/N/ctl`, poll
//! `<base>/tcp/N/status` until Established, write the request to
//! `<base>/tcp/N/data`, then read `<base>/tcp/N/data` until the peer closes.
//! netd does all the TCP; this just moves bytes through files.

#![no_std]
#![no_main]

use ulib::{arg, argc, con_write, exit, fs_read_file, fs_write_inline, stdout_target, write_out};

/// Append `s` to `out` at `*w` (bounded); returns nothing, advances `*w`.
fn push(out: &mut [u8], w: &mut usize, s: &[u8]) {
    for &b in s {
        if *w < out.len() {
            out[*w] = b;
            *w += 1;
        }
    }
}

/// Build `<base>/tcp/<n>/<leaf>` (or `<base>/tcp/clone` when `leaf` is empty and
/// `n` is None) into `out`, returning it as a `&str`. `n` is a single digit
/// (MAX_DIAL is small), so no decimal formatting is needed.
fn join<'a>(base: &str, n: Option<u8>, leaf: &[u8], out: &'a mut [u8]) -> Option<&'a str> {
    let mut w = 0usize;
    push(out, &mut w, base.as_bytes());
    push(out, &mut w, b"/tcp/");
    match n {
        None => push(out, &mut w, b"clone"),
        Some(d) => {
            if w < out.len() {
                out[w] = b'0' + d;
                w += 1;
            }
            push(out, &mut w, b"/");
            push(out, &mut w, leaf);
        }
    }
    core::str::from_utf8(&out[..w]).ok()
}

/// How long a connection may stay open and silent before `dial` gives up on
/// it: 10 s, in the kernel's ticks (`syscall_abi::TICK_MS`). Long enough for
/// a sender to wait out a retransmit; the message names the 10.
const DIAL_SILENT_S: u64 = 10;
const DIAL_SILENT_TICKS: u64 = DIAL_SILENT_S * 1000 / syscall_abi::TICK_MS;
/// How long a connection is quiet before `dial` naps a tick between reads:
/// 100 ms, five ticks.
const DIAL_NAP_AFTER_TICKS: u64 = 5;
// The giving-up line says "10 s".
const _: () = assert!(DIAL_SILENT_S == 10);

fn fail(msg: &[u8], target: u64) -> ! {
    con_write(msg);
    ulib::end_of_stream(target);
    exit(1);
}

/// [`fail`] once the clone has given this program connection `n`: close it
/// first. Until 2026-11-22 every failure after the clone (a refused
/// `connect`, a refused or closed connection, a timeout) ended here without
/// the `close`, so the slot was held until `netd` reaped it idle, 12 s
/// later, and with `MAX_DIAL` three such failures refused the next `dial`,
/// anyone's, at its clone (found by `make test-net-dial`).
/// A path too long to build is the one failure that cannot close: `close`
/// builds the same `ctl` path, so those call [`fail`] and leave the slot to
/// netd's idle reap. A `close` after netd has closed the slot itself is safe:
/// netd keeps a `/net/tcp` slot until its client closes it (`Reap::WhenReleased`).
fn fail_closed(msg: &[u8], target: u64, base: &str, n: u8) -> ! {
    close(base, n);
    fail(msg, target);
}

/// Write `close` to connection `n`'s `ctl`.
fn close(base: &str, n: u8) {
    let mut pbuf = [0u8; 128];
    if let Some(ctl_path) = join(base, Some(n), b"ctl", &mut pbuf) {
        let _ = fs_write_inline(ctl_path, b"close");
    }
}

/// Print what connection `n`'s `data` still holds, until a read is empty.
fn drain(base: &str, n: u8, target: u64, pbuf: &mut [u8; 128]) {
    for _ in 0..64 {
        let Some(data_path) = join(base, Some(n), b"data", pbuf) else {
            return;
        };
        let mut dbuf = [0u8; 512];
        let dn = read_file(data_path, &mut dbuf).unwrap_or(0);
        if dn == 0 {
            return;
        }
        write_out(target, &dbuf[..dn]);
    }
}

/// Read a `/net/tcp` file into `buf`; returns the byte count, or `None` on error.
fn read_file(path: &str, buf: &mut [u8]) -> Option<usize> {
    let r = fs_read_file(path, buf);
    if r >= syscall_abi::FS_ERR_MIN {
        None
    } else {
        Some((r as usize).min(buf.len()))
    }
}

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: dial <base> <ip> <port> [request...]  (TCP-connect out of another machine's NIC)\r\n");
    let target = stdout_target();
    if argc() < 4 {
        fail(b"dial: usage: dial <base> <ip> <port> [request...]\r\n", target);
    }
    let mut a_base = [0u8; 96];
    let mut a_ip = [0u8; 24];
    let mut a_port = [0u8; 8];
    let base = match arg(1, &mut a_base) {
        Some(n) if n > 0 => core::str::from_utf8(&a_base[..n]).unwrap_or(""),
        _ => fail(b"dial: bad base\r\n", target),
    };
    let ip = match arg(2, &mut a_ip) {
        Some(n) if n > 0 => &a_ip[..n],
        _ => fail(b"dial: bad ip\r\n", target),
    };
    let port = match arg(3, &mut a_port) {
        Some(n) if n > 0 => &a_port[..n],
        _ => fail(b"dial: bad port\r\n", target),
    };

    let mut pbuf = [0u8; 128];

    // 1. clone -> connection number N.
    let clone_path = match join(base, None, b"", &mut pbuf) {
        Some(p) => p,
        None => fail(b"dial: path too long\r\n", target),
    };
    let mut nbuf = [0u8; 16];
    // netd's two refusals of a clone are told apart from a missing mount:
    // BUSY is this program's own share of slots, DISK_FULL the table (the
    // sixth review of #509).
    let nlen = match fs_read_file(clone_path, &mut nbuf) {
        syscall_abi::FS_ERR_BUSY => fail(b"dial: clone refused: this program holds its share of connections\r\n", target),
        syscall_abi::FS_ERR_DISK_FULL => fail(b"dial: clone refused: every connection is in use\r\n", target),
        r if r >= syscall_abi::FS_ERR_MIN => fail(b"dial: clone failed (is <base>/tcp mounted? mount -n /net)\r\n", target),
        r => (r as usize).min(nbuf.len()),
    };
    if nlen == 0 || !nbuf[0].is_ascii_digit() {
        fail(b"dial: clone gave no connection\r\n", target);
    }
    let n = nbuf[0] - b'0';

    // 2. connect: write "connect ip!port" to N/ctl.
    let mut ctlbuf = [0u8; 64];
    let mut cw = 0usize;
    push(&mut ctlbuf, &mut cw, b"connect ");
    push(&mut ctlbuf, &mut cw, ip);
    push(&mut ctlbuf, &mut cw, b"!");
    push(&mut ctlbuf, &mut cw, port);
    let ctl_path = match join(base, Some(n), b"ctl", &mut pbuf) {
        Some(p) => p,
        None => fail(b"dial: path too long\r\n", target),
    };
    if fs_write_inline(ctl_path, &ctlbuf[..cw]) >= syscall_abi::FS_ERR_MIN {
        fail_closed(b"dial: connect refused\r\n", target, base, n);
    }

    // 3. poll status until Established (or Closed, Reset, or an error). Each read is a blocking
    // IPC round trip, which gives netd's event loop passes to complete the
    // handshake - so this converges in a few polls, no explicit sleep needed.
    let mut established = false;
    for _ in 0..80 {
        let status_path = match join(base, Some(n), b"status", &mut pbuf) {
            Some(p) => p,
            None => fail(b"dial: path too long\r\n", target),
        };
        let mut sbuf = [0u8; 16];
        let sn = read_file(status_path, &mut sbuf).unwrap_or(0);
        if sbuf[..sn].starts_with(b"Established") {
            established = true;
            break;
        }
        if sbuf[..sn].starts_with(b"Closed") || sbuf[..sn].starts_with(b"Reset") {
            fail_closed(b"dial: connection refused / closed\r\n", target, base, n);
        }
    }
    if !established {
        fail_closed(b"dial: connect timed out\r\n", target, base, n);
    }

    // 4. optional request: the remaining args joined by spaces, then CRLF.
    if argc() > 4 {
        let mut reqbuf = [0u8; 256];
        let mut rw = 0usize;
        let mut i = 4u64;
        while i < argc() {
            if rw > 0 {
                push(&mut reqbuf, &mut rw, b" ");
            }
            let mut ab = [0u8; 200];
            if let Some(an) = arg(i, &mut ab) {
                push(&mut reqbuf, &mut rw, &ab[..an]);
            }
            i += 1;
        }
        push(&mut reqbuf, &mut rw, b"\r\n\r\n");
        let data_path = match join(base, Some(n), b"data", &mut pbuf) {
            Some(p) => p,
            None => fail(b"dial: path too long\r\n", target),
        };
        let _ = fs_write_inline(data_path, &reqbuf[..rw]);
    }

    // 5. read the response: drain N/data, print it, until the peer closes (a
    // Closed status with nothing more buffered). Bounded by silence, not by a
    // count: a transfer that keeps arriving is read to its end, however long
    // (the 2000-read cap stopped one at about 1 MB), and one that goes quiet
    // for DIAL_SILENT_S is given up on, on the console and with exit 1, so a
    // silence is not taken for the end (Pi net step 10b: 200 empty polls,
    // well under a second, ended a 4 MiB download after 969 bytes, with exit
    // 0). A connection cut short, by the peer's reset or by netd giving up on
    // it, reads `Reset` and not `Closed` (`dialslots::State::status`), and is
    // given up on the same way: before, it read as a clean end, with exit 0
    // and a short file (the review of Pi net step 10b). A slot that stops
    // answering is lost, said at once, with exit 1.
    let mut last_data = ulib::get_ticks();
    let mut silent = false;
    let mut lost = false;
    let mut reset = false;
    while let Some(data_path) = join(base, Some(n), b"data", &mut pbuf) {
        let mut dbuf = [0u8; 512];
        let Some(dn) = read_file(data_path, &mut dbuf) else {
            lost = true;
            break;
        };
        if dn > 0 {
            write_out(target, &dbuf[..dn]);
            last_data = ulib::get_ticks();
            continue;
        }
        // Nothing buffered right now - check whether the peer has closed.
        let status_path = match join(base, Some(n), b"status", &mut pbuf) {
            Some(p) => p,
            None => break,
        };
        let mut sbuf = [0u8; 16];
        let Some(sn) = read_file(status_path, &mut sbuf) else {
            lost = true;
            break;
        };
        if sbuf[..sn].starts_with(b"Closed") || sbuf[..sn].starts_with(b"Reset") {
            // The peer's last bytes may have come with its FIN between the
            // empty `data` read above and this one: read `data` dry before
            // stopping. netd keeps the slot, and its buffer, until our
            // `close` (the third review of #504). A reset connection's
            // bytes are read out too: what came is right, only short.
            reset = sbuf[..sn].starts_with(b"Reset");
            drain(base, n, target, &mut pbuf);
            break;
        }
        let quiet = ulib::get_ticks().wrapping_sub(last_data);
        if quiet > DIAL_SILENT_TICKS {
            silent = true;
            break;
        }
        // Quiet for a while: wait a tick before asking again, so a silent
        // connection is not two round trips to netd after another for 10 s
        // on the core it shares. Not sooner: a nap per empty read would hold
        // a transfer to one 768-byte buffer a tick.
        if quiet > DIAL_NAP_AFTER_TICKS {
            ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + syscall_abi::TICK_MS * 1000);
        }
    }

    // 6. close.
    if lost {
        // Closed all the same: if the error was passing and netd still holds
        // the slot, it is given back now, not when this task's end is seen;
        // a close on a slot already gone is refused and harmless.
        close(base, n);
        con_write(b"dial: the connection's files stopped answering (netd restarted, or the slot is gone); giving up (what came is above, and is not the whole of it)\r\n");
        ulib::end_of_stream(target);
        exit(1);
    }
    close(base, n);
    if reset {
        con_write(b"dial: the connection was reset before its end; giving up (what came is above, and is not the whole of it)\r\n");
        ulib::end_of_stream(target);
        exit(1);
    }
    if silent {
        con_write(b"dial: nothing from the peer for 10 s and the connection still open; giving up (what came is above, and is not the whole of it)\r\n");
        ulib::end_of_stream(target);
        exit(1);
    }
    ulib::end_of_stream(target);
    exit(0);
}
