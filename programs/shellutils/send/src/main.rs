//! `send [-s <seconds>] <task> <words...>` - send an IPC message (`MSG_SEND`)
//! to a task, joining the words with single spaces. With `-s`, send it over
//! and over for that long, a full mailbox's refusals counted and ignored:
//! a flood, for `test-sshd-restart`'s check that a local task cannot get
//! `sshd` restarted by keeping its mailbox full (the review of #540). Externalized from a shell builtin: it
//! only calls a syscall, needs no shell state, so it's an ordinary `/bin`
//! program. The IPC test companion to `recv`.

#![no_std]
#![no_main]

const USAGE: &[u8] = b"usage: send [-s <seconds>] <task number> <words...>  (send an IPC message to a task)\r\n";

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    let mut a1 = [0u8; 32];
    let Some(l1) = ulib::arg(1, &mut a1) else {
        ulib::con_write(USAGE);
        ulib::exit(1);
    };
    if &a1[..l1] == b"-?" {
        ulib::con_write(USAGE);
        ulib::exit(0);
    }
    // `-s <seconds>`: the task and words come two later.
    let mut first_arg = 1u64;
    let mut seconds = 0u64;
    if &a1[..l1] == b"-s" {
        let mut a2 = [0u8; 16];
        let Some(n) = ulib::arg(2, &mut a2).and_then(|l| ulib::parse_u64(core::str::from_utf8(&a2[..l]).unwrap_or(""))) else {
            ulib::con_write(USAGE);
            ulib::exit(1);
        };
        seconds = n;
        first_arg = 3;
    }
    let l1 = match ulib::arg(first_arg, &mut a1) {
        Some(l) => l,
        None => {
            ulib::con_write(USAGE);
            ulib::exit(1);
        }
    };
    let task_str = core::str::from_utf8(&a1[..l1]).unwrap_or("");
    let Some(dest) = ulib::parse_u64(task_str) else {
        ulib::con_write(USAGE);
        ulib::exit(1);
    };

    // Join argv[2..] with single spaces.
    let mut msg = [0u8; 64];
    let mut len = 0usize;
    let argc = ulib::argc();
    let mut i = first_arg + 1;
    let mut first = true;
    let mut word = [0u8; 64];
    while i < argc {
        if let Some(wl) = ulib::arg(i, &mut word) {
            if !first && len < msg.len() {
                msg[len] = b' ';
                len += 1;
            }
            for &b in &word[..wl] {
                if len < msg.len() {
                    msg[len] = b;
                    len += 1;
                }
            }
            first = false;
        }
        i += 1;
    }
    if len == 0 {
        ulib::con_write(USAGE);
        ulib::exit(1);
    }

    if seconds > 0 {
        let end = ulib::monotonic_us().saturating_add(seconds.saturating_mul(1_000_000));
        let (mut sent, mut full) = (0u64, 0u64);
        while ulib::monotonic_us() < end {
            let r = ulib::syscall4(syscall_abi::MSG_SEND, dest, msg.as_ptr() as u64, len as u64, 0);
            if r == syscall_abi::MSG_ERR_FULL {
                full += 1;
            } else if ulib::is_fs_error(r) {
                ulib::fs_error("send", r);
                ulib::exit(1);
            } else {
                sent += 1;
            }
        }
        let mut d = [0u8; 20];
        ulib::con_write(b"send: ");
        ulib::con_write(decimal(sent, &mut d));
        ulib::con_write(b" sent, ");
        ulib::con_write(decimal(full, &mut d));
        ulib::con_write(b" refused full\r\n");
        ulib::exit(0);
    }
    let r = ulib::syscall4(syscall_abi::MSG_SEND, dest, msg.as_ptr() as u64, len as u64, 0);
    if ulib::is_fs_error(r) {
        ulib::fs_error("send", r);
        ulib::exit(1);
    }
    ulib::exit(0);
}

/// `v` in decimal, into the end of `out`.
fn decimal(mut v: u64, out: &mut [u8; 20]) -> &[u8] {
    let mut i = out.len();
    loop {
        i -= 1;
        out[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            return &out[i..];
        }
    }
}
