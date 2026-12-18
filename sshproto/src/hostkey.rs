//! The host key's file, `/etc/ssh/host_ed25519`: where it is and what it
//! holds, written by `sshkeygen` and read by `sshd`, so the two cannot
//! disagree. The file is the 32-byte Ed25519 seed as 64 lower-case hex
//! digits and a newline, as `/etc/cluster/id` is; the public half is
//! derived from it, never read from a second file.

/// The directory the key lives in.
pub const DIR: &str = "/etc/ssh";
/// The private key: root's alone (owner root, no group or other access),
/// or `sshd` does not use it.
pub const PATH: &str = "/etc/ssh/host_ed25519";
/// The public half as an OpenSSH line, for a client's `known_hosts`. A
/// copy for people: `sshd` never reads it.
pub const PUB_PATH: &str = "/etc/ssh/host_ed25519.pub";
/// The file's length: 64 hex digits and a newline.
pub const FILE_LEN: usize = 65;

const HEX: &[u8; 16] = b"0123456789abcdef";

/// The file's bytes for `seed`.
pub fn encode(seed: &[u8; 32]) -> [u8; FILE_LEN] {
    let mut out = [0u8; FILE_LEN];
    for (i, b) in seed.iter().enumerate() {
        out[2 * i] = HEX[(b >> 4) as usize];
        out[2 * i + 1] = HEX[(b & 15) as usize];
    }
    out[64] = b'\n';
    out
}

/// The seed a file holds: exactly 64 hex digits, then a newline or
/// nothing. Anything else is `None`: a key file damaged is not one to
/// guess at.
pub fn decode(file: &[u8]) -> Option<[u8; 32]> {
    let digits = match file.len() {
        64 => file,
        65 if file[64] == b'\n' => &file[..64],
        _ => return None,
    };
    let mut seed = [0u8; 32];
    for (i, pair) in digits.chunks(2).enumerate() {
        seed[i] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(seed)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// The OpenSSH public-key line for `public`, `ssh-ed25519 <base64>`, with
/// no comment and no newline, into `out`; its length.
pub fn public_line(public: &[u8; 32], out: &mut [u8; LINE_LEN]) -> usize {
    const PREFIX: &[u8] = b"ssh-ed25519 ";
    out[..PREFIX.len()].copy_from_slice(PREFIX);
    let blob = crate::wire::key_blob(public);
    let n = crate::base64::encode(&blob, &mut out[PREFIX.len()..]).expect("LINE_LEN has room");
    PREFIX.len() + n
}

/// [`public_line`]'s length.
pub const LINE_LEN: usize = 12 + crate::base64::encoded_len(crate::wire::KEY_BLOB_LEN);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let seed: [u8; 32] = core::array::from_fn(|i| (i * 37 + 5) as u8);
        let f = encode(&seed);
        assert_eq!(decode(&f), Some(seed));
        assert_eq!(decode(&f[..64]), Some(seed));
    }

    #[test]
    fn damaged_files_are_refused() {
        let f = encode(&[0xab; 32]);
        assert_eq!(decode(&f[..63]), None);
        let mut long = [b'0'; 66];
        long[64] = b'\n';
        assert_eq!(decode(&long), None);
        let mut bad = f;
        bad[10] = b'g';
        assert_eq!(decode(&bad), None);
        let mut crlf = f;
        crlf[64] = b'\r';
        assert_eq!(decode(&crlf), None);
    }

    #[test]
    fn the_public_line_is_openssh_s() {
        // RFC 8032's test 1 public key, and what ssh-keygen prints for it.
        let mut public = [0u8; 32];
        let hex = b"d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        for i in 0..32 {
            public[i] = (nibble(hex[2 * i]).unwrap() << 4) | nibble(hex[2 * i + 1]).unwrap();
        }
        let mut out = [0u8; LINE_LEN];
        let n = public_line(&public, &mut out);
        assert_eq!(&out[..n], &b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINdamAGCsQq31Uv+08lkBzoO4XLz2qYjJa8CGmj3B1Ea"[..]);
    }
}
