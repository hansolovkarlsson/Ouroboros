//! `randprobe` - the `RANDOM` syscall's answers, for `make test-random`
//! (`scripts/test-random.py`, SSH's step 2). A probe, not a tool: two reads
//! of 32 bytes printed in hex, then a read of the most a call may ask for,
//! 512 bytes, by its count:
//!
//! ```text
//! randprobe: a 9f3c...
//! randprobe: b 51d0...
//! randprobe: 512 gave 512
//! ```
//!
//! or, on a boot whose generator is not seeded, the one line
//! `randprobe: unavailable`. It calls the syscall itself, not `ulib::random`,
//! so the rig sees the kernel's own answer and not a wrapper's reading of it.

#![no_std]
#![no_main]

fn random(buf: &mut [u8]) -> u64 {
    ulib::syscall4(syscall_abi::RANDOM, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0)
}

fn hex_line(tag: &[u8], bytes: &[u8; 32]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut line = [0u8; 96];
    let mut n = 0;
    ulib::emit(&mut line, &mut n, b"randprobe: ");
    ulib::emit(&mut line, &mut n, tag);
    ulib::emit(&mut line, &mut n, b" ");
    for b in bytes {
        line[n] = HEX[(b >> 4) as usize];
        line[n + 1] = HEX[(b & 15) as usize];
        n += 2;
    }
    ulib::emit(&mut line, &mut n, b"\r\n");
    ulib::con_write(&line[..n]);
}

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: randprobe  (two RANDOM reads in hex, and one of 512 bytes by its count)\r\n");
    let mut a = [0u8; 32];
    let mut b = [0u8; 32];
    let ra = random(&mut a);
    let rb = random(&mut b);
    if ra == syscall_abi::RANDOM_UNAVAILABLE || rb == syscall_abi::RANDOM_UNAVAILABLE {
        ulib::con_write(b"randprobe: unavailable\r\n");
        ulib::exit(0);
    }
    if ra != 32 || rb != 32 {
        ulib::con_write(b"randprobe: short read\r\n");
        ulib::exit(1);
    }
    hex_line(b"a", &a);
    hex_line(b"b", &b);
    let mut big = [0u8; 512];
    let r = random(&mut big);
    let mut line = [0u8; 48];
    let mut n = 0;
    ulib::emit(&mut line, &mut n, b"randprobe: 512 gave ");
    if r == syscall_abi::RANDOM_UNAVAILABLE {
        ulib::emit(&mut line, &mut n, b"unavailable");
    } else {
        ulib::emit_dec(&mut line, &mut n, r);
    }
    ulib::emit(&mut line, &mut n, b"\r\n");
    ulib::con_write(&line[..n]);
    ulib::exit(0);
}
