//! `logprobe` - the `LOG_READ` syscall from an ordinary task, for
//! `make test-boot-log` (`scripts/test-boot-log.py`). A probe, not a tool:
//! it asks the kernel for the boot log's first bytes, which only the
//! filesystem server may read (it serves them as `/proc/log`, root's file),
//! and prints the answer by name:
//!
//! ```text
//! logprobe: denied          LOG_DENIED, the gate (the expected answer, even as root)
//! logprobe: read <n>        n bytes of the log: the gate is open
//! logprobe: bad             LOG_BAD
//! logprobe: busy            LOG_BUSY
//! logprobe: overwritten     LOG_OVERWRITTEN
//! ```
//!
//! Exits 0 when denied, 1 otherwise. The buffer and `info` are its own, so
//! a refusal is the gate's and not the range check's.

#![no_std]
#![no_main]

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: logprobe  (LOG_READ from this task; prints the kernel's answer)\r\n");
    let mut buf = [0u8; 64];
    let mut info = [0u64; 2];
    let r = ulib::syscall4(
        syscall_abi::LOG_READ,
        0,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        info.as_mut_ptr() as u64,
    );
    let mut line = [0u8; 48];
    let mut n = 0;
    ulib::emit(&mut line, &mut n, b"logprobe: ");
    match r {
        syscall_abi::LOG_DENIED => ulib::emit(&mut line, &mut n, b"denied"),
        syscall_abi::LOG_BAD => ulib::emit(&mut line, &mut n, b"bad"),
        syscall_abi::LOG_BUSY => ulib::emit(&mut line, &mut n, b"busy"),
        syscall_abi::LOG_OVERWRITTEN => ulib::emit(&mut line, &mut n, b"overwritten"),
        read => {
            ulib::emit(&mut line, &mut n, b"read ");
            ulib::emit_dec(&mut line, &mut n, read);
        }
    }
    ulib::emit(&mut line, &mut n, b"\r\n");
    ulib::con_write(&line[..n]);
    ulib::exit(if r == syscall_abi::LOG_DENIED { 0 } else { 1 });
}
