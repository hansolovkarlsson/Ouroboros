//! `sshkeygen [-f | show | reload]`: make this machine's SSH host key (step 4 of
//! `docs/roadmap/roadmap-ssh.md`).
//!
//! Writes `/etc/ssh/host_ed25519`, mode 600 before any byte of the key lands
//! (`ulib::write_private_file`), and its public half as an OpenSSH line to
//! `/etc/ssh/host_ed25519.pub`, and prints that line as
//! `sshkeygen: ssh-ed25519 AAAA...`, for a client's `known_hosts`. With no
//! `-f` an existing key is kept: replacing it makes every client that knows
//! this machine refuse it. `sshkeygen show` prints the existing key's line.
//!
//! **Refuses**, writing nothing:
//! - unless run by root;
//! - where `RANDOM` cannot answer (no firmware RNG and no virtio-rng): a
//!   guessable host key lets anyone pose as this machine;
//! - where `/etc` is on a filesystem with no owners or modes (FAT32,
//!   exFAT): any user could read the key there, and `sshd` would not use it.
//!
//! Once the key is written it tells `sshd` (`SSHOP_HOSTKEY`), which reads
//! it again: an `sshd` that had no key starts listening, one already
//! listening takes the new key (after the connection it is serving, if
//! any). What `sshd` answers is printed after `sshkeygen: `, so it is told
//! from `sshd`'s own line on the console.
//!
//! `sshkeygen reload` tells `sshd` the same and makes nothing: for a key
//! `sshd` could not use when it looked (mode 644, since `chmod`ed; a root
//! disk mounted after boot), which only a new key would otherwise have
//! made it read again, and a new key makes every client refuse the
//! machine (the review of #540).
//!
//! The file's format and paths are `sshproto::hostkey`'s, the one copy
//! `sshd` reads with.

#![no_std]
#![no_main]

use sshproto::hostkey;

#[link_section = ".text.start"]
#[no_mangle]
pub extern "C" fn _start() -> ! {
    ulib::usage_if_requested(b"usage: sshkeygen [-f | show | reload]  (make this machine's SSH host key; root only)\r\n");
    let target = ulib::stdout_target();
    let mut a = [0u8; 8];
    let n = ulib::arg(1, &mut a).unwrap_or(0);
    let code = match &a[..n] {
        b"" => generate(target, false),
        b"-f" => generate(target, true),
        b"show" => show(target),
        b"reload" => reload(target),
        _ => {
            ulib::con_write(b"sshkeygen: usage: sshkeygen [-f | show | reload]\r\n");
            2
        }
    };
    ulib::end_of_stream(target);
    ulib::exit(code);
}

/// `sshd` told to read the key again, nothing made.
fn reload(target: u64) -> u64 {
    if ulib::getuid() != 0 {
        ulib::con_write(b"sshkeygen: only root may have sshd read the host key again\r\n");
        return 1;
    }
    tell_sshd(target);
    0
}

fn generate(target: u64, force: bool) -> u64 {
    if ulib::getuid() != 0 {
        ulib::con_write(b"sshkeygen: only root may make the host key\r\n");
        return 1;
    }
    let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
    if ulib::is_fs_error(ulib::fs_stat("/etc", &mut info)) {
        ulib::con_write(b"sshkeygen: there is no /etc (is the root disk mounted?)\r\n");
        return 1;
    }
    if ulib::stat_mode(&info).is_none() {
        ulib::con_write(b"sshkeygen: /etc is on a filesystem with no owners or modes, where any\r\n");
        ulib::con_write(b"  user could read the key; sshd uses a host key only on one that has them.\r\n");
        return 1;
    }
    let mut old = [0u8; hostkey::FILE_LEN + 1];
    match ulib::fs_read_bulk(hostkey::PATH, 0, &mut old) {
        syscall_abi::FS_ERR_NOT_FOUND => {}
        _ if force => {}
        r if ulib::is_fs_error(r) => {
            // Fails closed: "could not read it" is not "it is not there".
            ulib::con_write(b"sshkeygen: cannot tell whether a host key exists, so not replacing it\r\n");
            return 1;
        }
        _ => {
            ulib::con_write(b"sshkeygen: a host key already exists. Replacing it makes every client\r\n");
            ulib::con_write(b"  that knows this machine refuse it: 'sshkeygen -f' if that is meant.\r\n");
            return 1;
        }
    }
    let mut seed = [0u8; 32];
    if ulib::random(&mut seed) != seed.len() {
        ulib::con_write(b"sshkeygen: no random generator this boot, so no key was made.\r\n");
        ulib::con_write(b"  A guessable host key lets anyone pose as this machine. On QEMU add\r\n");
        ulib::con_write(b"  '-device virtio-rng-device'.\r\n");
        return 1;
    }
    let mkdir = ulib::fs_op_path(syscall_abi::FSOP_MKDIR, hostkey::DIR);
    if ulib::is_fs_error(mkdir) && mkdir != syscall_abi::FS_ERR_ALREADY_EXISTS {
        ulib::fs_error("sshkeygen: /etc/ssh", mkdir);
        return 1;
    }
    let file = hostkey::encode(&seed);
    let wrote = ulib::write_private_file(hostkey::PATH, &file);
    if ulib::is_fs_error(wrote) {
        ulib::fs_error("sshkeygen: /etc/ssh/host_ed25519", wrote);
        return 1;
    }
    let mut line = [0u8; hostkey::LINE_LEN + 1];
    let n = hostkey::public_line(&ed25519::public_key(&seed), (&mut line[..hostkey::LINE_LEN]).try_into().unwrap());
    line[n] = b'\n';
    if ulib::is_fs_error(ulib::fs_write_bulk(hostkey::PUB_PATH, &line[..n + 1])) {
        // Only a copy: sshd derives the public half from the key itself.
        ulib::con_write(b"sshkeygen: WARNING could not write /etc/ssh/host_ed25519.pub\r\n");
    }
    print_line(target, &line[..n]);
    tell_sshd(target);
    0
}

/// `SSHOP_HOSTKEY` to the SSH server, and its answer printed: whether it
/// is listening now, and if not, why.
fn tell_sshd(target: u64) {
    let mut req = [0u8; 40];
    req[..8].copy_from_slice(&syscall_abi::SSHOP_HOSTKEY.to_le_bytes());
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = ulib::syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::SSHD_TASK,
        req.as_ptr() as u64,
        req.len() as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed == syscall_abi::RECV_INTERRUPTED {
        ulib::con_write(b"sshkeygen: interrupted before sshd answered\r\n");
        return;
    }
    if packed == syscall_abi::MSG_ERR_FULL {
        // sshd is running and its mailbox full (the second review of #540).
        ulib::con_write(b"sshkeygen: sshd is busy and was not told; run `sshkeygen reload`\r\n");
        return;
    }
    if packed >= syscall_abi::FS_ERR_MIN {
        ulib::con_write(b"sshkeygen: no SSH server is running (is SSHD.BIN staged?)\r\n");
        return;
    }
    let n = ((packed & 0xffff_ffff) as usize).min(reply.len());
    let line = reply[..n].strip_suffix(b"\n").unwrap_or(&reply[..n]);
    if line.is_empty() {
        ulib::con_write(b"sshkeygen: the SSH server sent no answer\r\n");
        return;
    }
    ulib::write_out(target, b"sshkeygen: ");
    ulib::write_out(target, line);
    ulib::write_out(target, b"\r\n");
}

/// The existing key's public line, derived from the key itself.
fn show(target: u64) -> u64 {
    let mut file = [0u8; hostkey::FILE_LEN + 1];
    let r = ulib::fs_read_bulk(hostkey::PATH, 0, &mut file);
    if ulib::is_fs_error(r) {
        ulib::fs_error("sshkeygen: /etc/ssh/host_ed25519", r);
        return 1;
    }
    let Some(seed) = hostkey::decode(&file[..(r as usize).min(file.len())]) else {
        ulib::con_write(b"sshkeygen: /etc/ssh/host_ed25519 is not a host key\r\n");
        return 1;
    };
    let mut line = [0u8; hostkey::LINE_LEN];
    let n = hostkey::public_line(&ed25519::public_key(&seed), &mut line);
    print_line(target, &line[..n]);
    0
}

fn print_line(target: u64, line: &[u8]) {
    ulib::write_out(target, b"sshkeygen: ");
    ulib::write_out(target, line);
    ulib::write_out(target, b"\r\n");
}
