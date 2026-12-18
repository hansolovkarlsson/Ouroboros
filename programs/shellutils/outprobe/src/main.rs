//! `outprobe <n>`: writes `n` bytes to its stdout target, byte `i` being
//! `i % 251`, as fast as `write_out` takes them, in pieces of a message's
//! size (`MSG_MAX_LEN`). For `make test-ssh` (SSH step 4): output faster
//! than the connection carries it, so `sshd`'s engine fills and has to
//! hold a message it can take only part of, which no file on the image
//! made it do. 251 is prime, so a message dropped or repeated anywhere
//! changes every byte after it. The same pattern as the host harness's
//! `count` (`sshproto/examples/harness.rs`).

#![no_std]
#![no_main]

#[link_section = ".text.start"]
#[no_mangle]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: outprobe <n>  (n bytes of i % 251 to stdout)\r\n");
    let target = ulib::stdout_target();
    let mut a = [0u8; 16];
    let n = ulib::arg(1, &mut a).unwrap_or(0);
    let mut total = 0u64;
    for &c in &a[..n] {
        if !c.is_ascii_digit() || total > u64::MAX / 10 - 9 {
            ulib::con_write(b"outprobe: usage: outprobe <n>\r\n");
            ulib::exit(2);
        }
        total = total * 10 + (c - b'0') as u64;
    }
    if n == 0 {
        ulib::con_write(b"outprobe: usage: outprobe <n>\r\n");
        ulib::exit(2);
    }
    let mut piece = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let mut i = 0u64;
    while i < total {
        let k = (total - i).min(piece.len() as u64) as usize;
        for (j, b) in piece[..k].iter_mut().enumerate() {
            *b = ((i + j as u64) % 251) as u8;
        }
        ulib::write_out(target, &piece[..k]);
        i += k as u64;
    }
    ulib::end_of_stream(target);
    ulib::exit(0);
}
