//! `dialprobe <ip!port>`: a probe, not a tool. Whether `netd` hands out a
//! `/net/tcp` slot it has closed itself before that slot's client writes
//! `close`, for `make test-net-dial`.
//!
//! In one process, so no other client's timing enters it: clone slot A,
//! write `connect <ip!port>` to A's `ctl` (the rig gives an address nobody
//! answers ARP for, so netd refuses it and sets A `Closed`), write the same
//! `connect` again, clone B, write `close` to A's `ctl`, clone C, then close
//! B and C. It prints one line, `dialprobe: A connect <s1> again <s2> B C`,
//! each slot a number or `-` for a clone that failed, and each status the
//! write's answer: `0`, `NO_FS`, `FS_ERROR` or a decimal.
//! Before the review of #504, netd freed a slot on `Closed` alone, so B was
//! A, and a client's late `close` reached the slot's next owner. Now B is
//! not A and C is, and the second `connect` is `FS_ERROR`: a slot is
//! connected once, from `Idle` (the second review of #504).
//!
//! `dialprobe accept <port> <ms>`: clone a slot, `announce <port>`, print
//! `dialprobe: listening <N>`, sleep `<ms>`, and only then read `listen`, so
//! a client can connect, send its request and close before the read. It
//! prints `dialprobe: accepted <M> <request>`, or `dialprobe: accepted -`
//! when `listen` hands out nothing, then clones once more and prints
//! `dialprobe: clone beside it <K>` (a slot, or the answer by name: an
//! accept is not a clone, so this one is within its share). Before the third review of #504, netd
//! freed such a connection on `Closed` with its request unread, and the read
//! found nothing. Then it sleeps `<ms>` again holding M, which its client has
//! closed, so a client can reconnect from M's port in that time, and reads
//! `listen` once more: `dialprobe: again <M2> <request>`, or `again -`. Before
//! the fourth review of #504, a bare SYN on a Closed slot's 4-tuple was used
//! up by that slot and never accepted. Last it closes every slot it holds.
//!
//! `dialprobe share`: how many slots one task may clone (since 2026-12-02).
//! It first reads `clone` with no room for the number, then clones until a
//! clone fails, closes one of its slots and clones once more, and prints
//! `dialprobe: share empty <e> past <p> small <n> closed <c> <A> <B> <C> <s> then <D>`: the empty
//! read's answer (`FS_ERROR`: a slot it allocated would count against the
//! share, the sixth review of #509), a read at offset 2's answer (`0`, end of
//! file: before 2026-12-04 it cloned, so `cat` took a slot a read), a read
//! at 0 into one byte's answer (`1`, the bytes delivered: before 2026-12-04
//! the number's length) and its slot's `close` (`0`), the slots
//! it got, the failed clone's answer
//! (`BUSY` by name), and the clone after the close. Before, one task could clone every slot and, held by a
//! live owner, keep them all.
//!
//! `dialprobe hold <ms> [port|ip!port] | dialprobe other <ms>`: whose a slot is
//! (since 2026-12-01). `hold` clones slot N, announces `port` on it if one
//! is given, or connects to it if it is an `ip!port`, prints `dialprobe: holding N`, sends N down the pipe, sleeps
//! `<ms>` and exits without closing it. `other`, a second task, takes N from
//! the pipe and names N's `status`, `ctl` (a `close`), `data` and `listen`,
//! each of which must be refused as not found; sleeps its `<ms>`, past the
//! idle reap when it is longer than 12 s, wakes netd with one more refused
//! read and lets its pass run, and clones, which must not get N while `hold`
//! lives. Once the pipe ends (`hold` exiting) it clones every
//! 50 ms for up to 5 s until it gets N back, keeping each other slot it got
//! until then and closing them all after.
//! It prints `dialprobe: other N status <s> ctl <s> data <s> listen <s> held
//! <M> back <K> <ms>`, `<s>` each answer (`NOT_FOUND` by name), M the
//! clones made while `hold` lived (up to its share, stopping at N: N when
//! met, `low` when all were below N, else the last), K the last clone (`busy` when its own share ran
//! out first), and `<ms>` from the pipe's end
//! to K. Before, any task could use and close any slot; a silent client's
//! slot went to the next clone after 12 s; and a dead client's slot stayed
//! until the idle reap, a dead listener's for the boot.

//!
//! `dialprobe pour <port> <bytes> [nap_ms]`: a `/net/tcp` sender for `make
//! test-dial-persist` (the persist timer's plan, step 1,
//! `docs/roadmap/roadmap-persist-timer.md`). Clone, `announce <port>`, print
//! `dialprobe: listening N`, wait up to two minutes for one connection from
//! `listen`, and write `<bytes>` of a known pattern to its `data` (byte `i`
//! is `i % 251`, so an offset is told by its value), 256 at a time: a write
//! takes what fits in `netd`'s send buffer and says how much, so a full one
//! is written again a tick later, or `nap_ms` later when given: a client
//! that leaves its slot alone past the idle reap while it waits (the first
//! review of #530). All written, it `close`s (`netd` sends what
//! is left and then its FIN) and prints `dialprobe: poured <n> closed`, exit
//! 0; a write refused, it prints `dialprobe: poured <n> stopped <status>`,
//! the connection's `status` line then, closes and exits 1.

#![no_std]
#![no_main]

use ulib::{arg, argc, con_write, exit, fs_read_file, fs_write_inline};

/// Clone a slot: its number, or `None` when the clone failed.
fn clone() -> Option<u8> {
    let mut nbuf = [0u8; 16];
    let r = fs_read_file("/net/tcp/clone", &mut nbuf);
    if r >= syscall_abi::FS_ERR_MIN || r == 0 || !nbuf[0].is_ascii_digit() {
        return None;
    }
    Some(nbuf[0] - b'0')
}

/// Write `words` to slot `n`'s `ctl`; the write's answer.
fn ctl(n: u8, words: &[u8]) -> u64 {
    let mut path = *b"/net/tcp/0/ctl";
    path[9] = b'0' + n;
    fs_write_inline(core::str::from_utf8(&path).unwrap_or(""), words)
}

/// A write's answer by name where it has one, else in decimal.
fn put_status(out: &mut [u8], w: &mut usize, v: u64) {
    let name: &[u8] = match v {
        syscall_abi::FS_ERROR => b"FS_ERROR",
        syscall_abi::NO_FS => b"NO_FS",
        syscall_abi::FS_ERR_NOT_FOUND => b"NOT_FOUND",
        syscall_abi::FS_ERR_BUSY => b"BUSY",
        syscall_abi::FS_ERR_DISK_FULL => b"DISK_FULL",
        _ => b"",
    };
    if !name.is_empty() {
        out[*w..*w + name.len()].copy_from_slice(name);
        *w += name.len();
        return;
    }
    let mut digits = [0u8; 20];
    let mut k = 0usize;
    let mut v = v;
    loop {
        digits[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while k > 0 {
        k -= 1;
        out[*w] = digits[k];
        *w += 1;
    }
}

fn put_slot(out: &mut [u8], w: &mut usize, n: Option<u8>) {
    out[*w] = n.map_or(b'-', |n| b'0' + n);
    *w += 1;
}

/// Read slot `n`'s `leaf` into `buf`: the byte count, 0 on an error.
fn read_leaf(n: u8, leaf: &[u8], buf: &mut [u8]) -> usize {
    let mut path = [0u8; 32];
    let head = b"/net/tcp/0/";
    path[..head.len()].copy_from_slice(head);
    path[9] = b'0' + n;
    path[head.len()..head.len() + leaf.len()].copy_from_slice(leaf);
    let p = core::str::from_utf8(&path[..head.len() + leaf.len()]).unwrap_or("");
    let r = fs_read_file(p, buf);
    if r >= syscall_abi::FS_ERR_MIN {
        0
    } else {
        (r as usize).min(buf.len())
    }
}

/// Read listener `n`'s `listen` and print `<label><M> <request>`, or
/// `<label>-`: the connection handed out, if any.
fn handed(n: u8, label: &[u8]) -> Option<u8> {
    let mut lbuf = [0u8; 16];
    let ln = read_leaf(n, b"listen", &mut lbuf);
    let m = (ln > 0 && lbuf[0].is_ascii_digit()).then(|| lbuf[0] - b'0');
    con_write(label);
    let mut req = [0u8; 64];
    let mut rl = 0usize;
    if let Some(m) = m {
        con_write(&[b'0' + m, b' ']);
        rl = read_leaf(m, b"data", &mut req);
    } else {
        con_write(b"-");
    }
    // The request, its line ends left out so the line stays one line.
    for &b in &req[..rl] {
        if b != b'\r' && b != b'\n' {
            con_write(&[b]);
        }
    }
    con_write(b"\r\n");
    m
}

/// `dialprobe accept <port> <ms>`; see the module doc.
fn accept() -> ! {
    let mut port = [0u8; 8];
    let mut ms = [0u8; 8];
    let (Some(pl), Some(ml)) = (arg(2, &mut port), arg(3, &mut ms)) else {
        con_write(b"dialprobe: usage: dialprobe accept <port> <ms>\r\n");
        exit(1);
    };
    let wait_ms = ms[..ml].iter().fold(0u64, |v, d| v * 10 + d.wrapping_sub(b'0') as u64);
    let Some(n) = clone() else {
        con_write(b"dialprobe: listening -\r\n");
        exit(1);
    };
    let mut announce = [0u8; 24];
    let head = b"announce ";
    announce[..head.len()].copy_from_slice(head);
    announce[head.len()..head.len() + pl].copy_from_slice(&port[..pl]);
    if ctl(n, &announce[..head.len() + pl]) != 0 {
        ctl(n, b"close");
        con_write(b"dialprobe: announce refused\r\n");
        exit(1);
    }
    con_write(b"dialprobe: listening ");
    con_write(&[b'0' + n]);
    con_write(b"\r\n");
    ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + wait_ms * 1000);
    let m = handed(n, b"dialprobe: accepted ");
    // Holding a listener and a connection `listen` handed out, it has cloned
    // once: an accept is not a clone, so a second clone is its own (the
    // third review of #509: counted, it was refused BUSY).
    let mut nbuf = [0u8; 16];
    let r = fs_read_file("/net/tcp/clone", &mut nbuf);
    // Room for the prefix, an unnamed status's 20 digits and the line end
    // (48 was one short, the sixth review of #509).
    let mut line = [0u8; 64];
    let mut w = 0usize;
    for &b in b"dialprobe: clone beside it " {
        line[w] = b;
        w += 1;
    }
    if r < syscall_abi::FS_ERR_MIN && r > 0 && nbuf[0].is_ascii_digit() {
        ctl(nbuf[0] - b'0', b"close");
        line[w] = nbuf[0];
        w += 1;
    } else {
        put_status(&mut line, &mut w, r);
    }
    line[w] = b'\r';
    line[w + 1] = b'\n';
    con_write(&line[..w + 2]);
    ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + wait_ms * 1000);
    let m2 = handed(n, b"dialprobe: again ");
    for k in [m, m2].into_iter().flatten() {
        ctl(k, b"close");
    }
    ctl(n, b"close");
    exit(0);
}

/// The pattern byte at offset `i`: `i % 251`, a prime period, so a byte out
/// of place shows where it came from.
fn pattern(i: u64) -> u8 {
    (i % 251) as u8
}

/// `dialprobe pour <port> <bytes>`; see the module doc.
fn pour() -> ! {
    let mut port = [0u8; 8];
    let Some(pl) = arg(2, &mut port) else {
        con_write(b"dialprobe: usage: dialprobe pour <port> <bytes> [nap_ms]\r\n");
        exit(1);
    };
    let total = arg_num(3);
    let nap_ms = if argc() > 4 { arg_num(4) } else { 0 };
    let Some(n) = clone() else {
        con_write(b"dialprobe: listening -\r\n");
        exit(1);
    };
    let mut announce = [0u8; 24];
    let head = b"announce ";
    announce[..head.len()].copy_from_slice(head);
    announce[head.len()..head.len() + pl].copy_from_slice(&port[..pl]);
    if ctl(n, &announce[..head.len() + pl]) != 0 {
        ctl(n, b"close");
        con_write(b"dialprobe: announce refused\r\n");
        exit(1);
    }
    con_write(b"dialprobe: listening ");
    con_write(&[b'0' + n]);
    con_write(b"\r\n");
    let mut m = None;
    for _ in 0..1200 {
        let mut lbuf = [0u8; 16];
        let ln = read_leaf(n, b"listen", &mut lbuf);
        if ln > 0 && lbuf[0].is_ascii_digit() {
            m = Some(lbuf[0] - b'0');
            break;
        }
        sleep_ms(100);
    }
    let Some(m) = m else {
        ctl(n, b"close");
        con_write(b"dialprobe: poured 0 stopped no connection\r\n");
        exit(1);
    };
    let mut path = *b"/net/tcp/0/data";
    path[9] = b'0' + m;
    let data = core::str::from_utf8(&path).unwrap_or("");
    let mut sent = 0u64;
    let mut refused = false;
    let mut chunk = [0u8; 256];
    while sent < total {
        let k = (total - sent).min(chunk.len() as u64) as usize;
        for (j, b) in chunk[..k].iter_mut().enumerate() {
            *b = pattern(sent + j as u64);
        }
        let r = fs_write_inline(data, &chunk[..k]);
        if r >= syscall_abi::FS_ERR_MIN {
            refused = true;
            break;
        }
        sent += r.min(k as u64);
        if r == 0 {
            // The send buffer is full: wait a tick for netd to send some, or
            // the nap asked for.
            let nap_us = if nap_ms > 0 { nap_ms * 1000 } else { syscall_abi::TICK_MS * 1000 };
            ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + nap_us);
        }
    }
    let mut out = [0u8; 80];
    let mut w = 0usize;
    for &b in b"dialprobe: poured " {
        out[w] = b;
        w += 1;
    }
    put_status(&mut out, &mut w, sent);
    if refused {
        for &b in b" stopped " {
            out[w] = b;
            w += 1;
        }
        let mut sbuf = [0u8; 16];
        let sn = read_leaf(m, b"status", &mut sbuf);
        for &b in &sbuf[..sn] {
            if b != b'\n' && b != b'\r' && w < out.len() - 2 {
                out[w] = b;
                w += 1;
            }
        }
    } else {
        for &b in b" closed" {
            out[w] = b;
            w += 1;
        }
    }
    ctl(m, b"close");
    ctl(n, b"close");
    out[w] = b'\r';
    out[w + 1] = b'\n';
    con_write(&out[..w + 2]);
    exit(if refused { 1 } else { 0 });
}

/// A decimal argument, or 0.
fn arg_num(i: u64) -> u64 {
    let mut b = [0u8; 12];
    let Some(l) = arg(i, &mut b) else {
        return 0;
    };
    b[..l].iter().fold(0u64, |v, d| v * 10 + d.wrapping_sub(b'0') as u64)
}

fn sleep_ms(ms: u64) {
    ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + ms * 1000);
}

/// Sleep `ms` of wall time and as many of the kernel's ticks (`TICK_MS`), netd's
/// clock for its idle reap. On a loaded host the ticks fall far behind the
/// wall clock: 19 s, and once 40 s, of wall time came under netd's 600-tick
/// idle period (the fourth review's rig runs of #509). Counted in ticks too,
/// `hold`'s sleep and `other`'s keep their order on netd's clock.
fn sleep_in_ticks(ms: u64) {
    let t0 = ulib::syscall(syscall_abi::GET_TICKS, 0);
    sleep_ms(ms);
    while ulib::syscall(syscall_abi::GET_TICKS, 0).saturating_sub(t0) < ms / syscall_abi::TICK_MS {
        sleep_ms(100);
    }
}

/// `dialprobe hold <ms> [port]`; see the module doc.
fn hold() -> ! {
    let ms = arg_num(2);
    let Some(n) = clone() else {
        con_write(b"dialprobe: holding -\r\n");
        exit(1);
    };
    if argc() == 4 {
        // A port is announced; an `ip!port` is connected to.
        let mut port = [0u8; 24];
        let pl = arg(3, &mut port).unwrap_or(0);
        let head: &[u8] = if port[..pl].contains(&b'!') { b"connect " } else { b"announce " };
        let mut words = [0u8; 40];
        words[..head.len()].copy_from_slice(head);
        words[head.len()..head.len() + pl].copy_from_slice(&port[..pl]);
        if ctl(n, &words[..head.len() + pl]) != 0 {
            con_write(b"dialprobe: announce or connect refused\r\n");
        }
    }
    con_write(b"dialprobe: holding ");
    con_write(&[b'0' + n, b'\r', b'\n']);
    ulib::write_out(ulib::stdout_target(), &[b'0' + n]);
    sleep_in_ticks(ms);
    // Gone without a `close`: the slot is netd's to close now.
    exit(0);
}

/// One message off the pipe: its length, 0 at its end.
fn recv(buf: &mut [u8]) -> usize {
    let packed = ulib::syscall4(syscall_abi::MSG_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
    if packed >= syscall_abi::FS_ERR_MIN {
        return 0;
    }
    ((packed & 0xffff_ffff) as usize).min(buf.len())
}

/// Slot `n`'s `leaf` read raw: the read's answer.
fn read_raw(n: u8, leaf: &[u8]) -> u64 {
    let mut path = [0u8; 32];
    let head = b"/net/tcp/0/";
    path[..head.len()].copy_from_slice(head);
    path[9] = b'0' + n;
    path[head.len()..head.len() + leaf.len()].copy_from_slice(leaf);
    let p = core::str::from_utf8(&path[..head.len() + leaf.len()]).unwrap_or("");
    let mut buf = [0u8; 32];
    fs_read_file(p, &mut buf)
}

/// `dialprobe share`; see the module doc.
fn share() -> ! {
    let empty = fs_read_file("/net/tcp/clone", &mut []);
    // A read past the number's start, with room for one: end of file, and
    // no slot. Allocated, it answered a size and counted against the share.
    let past = ulib::fs_read_bulk("/net/tcp/clone", 2, &mut [0u8; 16]);
    // A read at 0 with room for one byte: its status is the one byte
    // delivered, not the number's length. The slot it got is closed.
    let mut one = [0u8; 1];
    let small = ulib::fs_read_bulk("/net/tcp/clone", 0, &mut one);
    // Its close's answer is printed, so a slot it leaks is named here and
    // not first seen as the share below running out.
    let closed = if small < syscall_abi::FS_ERR_MIN && one[0].is_ascii_digit() {
        ctl(one[0] - b'0', b"close")
    } else {
        syscall_abi::FS_ERROR
    };
    let mut got = [None::<u8>; 3];
    let mut refused = 0u64;
    for g in got.iter_mut() {
        let mut nbuf = [0u8; 16];
        let r = fs_read_file("/net/tcp/clone", &mut nbuf);
        if r >= syscall_abi::FS_ERR_MIN || r == 0 || !nbuf[0].is_ascii_digit() {
            refused = r;
            break;
        }
        *g = Some(nbuf[0] - b'0');
    }
    if let Some(a) = got[0] {
        ctl(a, b"close");
    }
    let then = clone();
    for n in got[1..].iter().chain([&then]).flatten() {
        ctl(*n, b"close");
    }
    // Room for every field at its widest: five statuses of 20 digits
    // (empty, past, small, closed, the refusal) and the text, 160 bytes.
    let mut out = [0u8; 192];
    let mut w = 0usize;
    let put = |out: &mut [u8], w: &mut usize, bytes: &[u8]| {
        out[*w..*w + bytes.len()].copy_from_slice(bytes);
        *w += bytes.len();
    };
    put(&mut out, &mut w, b"dialprobe: share empty ");
    put_status(&mut out, &mut w, empty);
    put(&mut out, &mut w, b" past ");
    put_status(&mut out, &mut w, past);
    put(&mut out, &mut w, b" small ");
    put_status(&mut out, &mut w, small);
    put(&mut out, &mut w, b" closed ");
    put_status(&mut out, &mut w, closed);
    for g in got {
        put(&mut out, &mut w, b" ");
        put_slot(&mut out, &mut w, g);
    }
    put(&mut out, &mut w, b" ");
    put_status(&mut out, &mut w, refused);
    put(&mut out, &mut w, b" then ");
    put_slot(&mut out, &mut w, then);
    put(&mut out, &mut w, b"\r\n");
    con_write(&out[..w]);
    exit(0);
}

/// One look at whether slot `n` is free: wake netd with a refused read, let
/// its pass run, then clone. A clone takes the lowest free slot, so one below
/// N freed in the wait would hide N's own state: up to its share it clones on
/// until it meets N, and says `low` when every slot it got was below N (the
/// third review of #509). netd reaps in a pass something wakes, after that
/// pass's messages, so a clone that woke it would be answered before the
/// reap it is about. Every slot it got is closed.
fn look(n: u8) -> (Option<u8>, bool) {
    let _ = read_raw(n, b"status");
    sleep_ms(200);
    let mut held = None;
    let mut low = true;
    let mut got = [None::<u8>; 4];
    for g in got.iter_mut().take(dialslots::CLONES_PER_TASK) {
        *g = clone();
        let Some(k) = *g else {
            break;
        };
        held = Some(k);
        low &= k < n;
        if k == n {
            break;
        }
    }
    let low = low && held.is_some() && held != Some(n);
    for k in got.iter().flatten() {
        ctl(*k, b"close");
    }
    (held, low)
}

/// `dialprobe other <ms>`; see the module doc.
fn other() -> ! {
    let ms = arg_num(2);
    let mut buf = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let got = recv(&mut buf);
    if got == 0 || !buf[0].is_ascii_digit() {
        con_write(b"dialprobe: other -\r\n");
        exit(1);
    }
    let n = buf[0] - b'0';
    let status = read_raw(n, b"status");
    let close = ctl(n, b"close");
    let data = read_raw(n, b"data");
    let listen = read_raw(n, b"listen");
    sleep_in_ticks(ms);
    let (held, low) = look(n);

    // The pipe's end: `hold` is exiting.
    while recv(&mut buf) != 0 {}
    let start = ulib::monotonic_us();
    // Every other slot it gets is kept until N comes back: closed at once,
    // a slot below N that freed during the wait was handed out again on
    // every clone and N was never reached (the review of #509). Held to its
    // own share of slots, it can be refused before N is reached, with every
    // slot below N free: then it says `back busy` and the rig cannot tell
    // (the second review of #509).
    let mut back = None;
    let mut busy = false;
    let mut kept = [false; 10];
    while ulib::monotonic_us() - start < 5_000_000 {
        let mut nbuf = [0u8; 16];
        let r = fs_read_file("/net/tcp/clone", &mut nbuf);
        if r == syscall_abi::FS_ERR_BUSY {
            busy = true;
            break;
        }
        back = if r >= syscall_abi::FS_ERR_MIN || r == 0 || !nbuf[0].is_ascii_digit() { None } else { Some(nbuf[0] - b'0') };
        match back {
            Some(k) if k == n => break,
            Some(k) => kept[k as usize % 10] = true,
            None => {}
        }
        sleep_ms(50);
    }
    let took = (ulib::monotonic_us() - start) / 1000;
    if let Some(k) = back {
        kept[k as usize % 10] = true;
    }
    for (k, &mine) in kept.iter().enumerate() {
        if mine {
            ctl(k as u8, b"close");
        }
    }

    let mut out = [0u8; 160];
    let mut w = 0usize;
    let put = |out: &mut [u8], w: &mut usize, bytes: &[u8]| {
        out[*w..*w + bytes.len()].copy_from_slice(bytes);
        *w += bytes.len();
    };
    put(&mut out, &mut w, b"dialprobe: other ");
    put_slot(&mut out, &mut w, Some(n));
    put(&mut out, &mut w, b" status ");
    put_status(&mut out, &mut w, status);
    put(&mut out, &mut w, b" ctl ");
    put_status(&mut out, &mut w, close);
    put(&mut out, &mut w, b" data ");
    put_status(&mut out, &mut w, data);
    put(&mut out, &mut w, b" listen ");
    put_status(&mut out, &mut w, listen);
    put(&mut out, &mut w, b" held ");
    if low {
        put(&mut out, &mut w, b"low");
    } else {
        put_slot(&mut out, &mut w, held);
    }
    put(&mut out, &mut w, b" back ");
    if busy {
        put(&mut out, &mut w, b"busy");
    } else {
        put_slot(&mut out, &mut w, back);
    }
    put(&mut out, &mut w, b" ");
    put_status(&mut out, &mut w, took);
    put(&mut out, &mut w, b"\r\n");
    con_write(&out[..w]);
    exit(0);
}

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: dialprobe <ip!port> | dialprobe accept <port> <ms> | dialprobe hold <ms> [port|ip!port] | dialprobe other <ms> | dialprobe share | dialprobe pour <port> <bytes> [nap_ms]  (a probe for make test-net-dial and test-dial-persist)\r\n");
    let mut mode = [0u8; 8];
    let ml = arg(1, &mut mode).unwrap_or(0);
    if argc() == 4 && &mode[..ml] == b"accept" {
        accept();
    }
    if (argc() == 3 || argc() == 4) && &mode[..ml] == b"hold" {
        hold();
    }
    if argc() == 3 && &mode[..ml] == b"other" {
        other();
    }
    if argc() == 2 && &mode[..ml] == b"share" {
        share();
    }
    if (argc() == 4 || argc() == 5) && &mode[..ml] == b"pour" {
        pour();
    }
    let mut target = [0u8; 32];
    let Some(tlen) = arg(1, &mut target) else {
        con_write(b"dialprobe: usage: dialprobe <ip!port>\r\n");
        exit(1);
    };
    let mut connect = [0u8; 48];
    let head = b"connect ";
    connect[..head.len()].copy_from_slice(head);
    connect[head.len()..head.len() + tlen].copy_from_slice(&target[..tlen]);
    let connect = &connect[..head.len() + tlen];

    let a = clone();
    let status = a.map_or(0, |a| ctl(a, connect));
    let again = a.map_or(0, |a| ctl(a, connect));
    let b = clone();
    if let Some(a) = a {
        ctl(a, b"close");
    }
    let c = clone();
    for n in [b, c].into_iter().flatten() {
        ctl(n, b"close");
    }

    let mut out = [0u8; 96];
    let mut w = 0usize;
    for &x in b"dialprobe: " {
        out[w] = x;
        w += 1;
    }
    put_slot(&mut out, &mut w, a);
    for &x in b" connect " {
        out[w] = x;
        w += 1;
    }
    put_status(&mut out, &mut w, status);
    for &x in b" again " {
        out[w] = x;
        w += 1;
    }
    put_status(&mut out, &mut w, again);
    out[w] = b' ';
    w += 1;
    put_slot(&mut out, &mut w, b);
    out[w] = b' ';
    w += 1;
    put_slot(&mut out, &mut w, c);
    out[w..w + 2].copy_from_slice(b"\r\n");
    w += 2;
    con_write(&out[..w]);
    exit(0);
}
