//! Base64 (RFC 4648 section 4, the standard alphabet, with `=` padding):
//! the encoding of a key in OpenSSH's one-line formats, `authorized_keys`
//! and `known_hosts`.

const ALPHABET: [u8; 64] = *b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The length of `n` bytes encoded.
pub const fn encoded_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// Encodes `src` into `out` and returns the length written, or `None`,
/// with nothing written, when `out` is shorter than [`encoded_len`].
pub fn encode(src: &[u8], out: &mut [u8]) -> Option<usize> {
    let len = encoded_len(src.len());
    if out.len() < len {
        return None;
    }
    for (i, chunk) in src.chunks(3).enumerate() {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let o = &mut out[i * 4..i * 4 + 4];
        o[0] = ALPHABET[(n >> 18) as usize & 63];
        o[1] = ALPHABET[(n >> 12) as usize & 63];
        o[2] = if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] } else { b'=' };
        o[3] = if chunk.len() > 2 { ALPHABET[n as usize & 63] } else { b'=' };
    }
    Some(len)
}

fn value(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some(u32::from(c - b'A')),
        b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decodes `src` into `out` and returns the length written. `None` for
/// anything that is not canonical base64: a length not a multiple of four,
/// a character outside the alphabet, `=` anywhere but the last one or two
/// places, nonzero bits under the padding, or an `out` too short. A key is
/// compared as decoded bytes, so one text for one key is what keeps a
/// lookup honest.
pub fn decode(src: &[u8], out: &mut [u8]) -> Option<usize> {
    if !src.len().is_multiple_of(4) {
        return None;
    }
    let mut w = 0;
    let quads = src.len() / 4;
    for (q, c) in src.chunks(4).enumerate() {
        let pad = match (c[2], c[3]) {
            (b'=', b'=') => 2,
            (_, b'=') => 1,
            _ => 0,
        };
        if pad > 0 && q + 1 != quads {
            return None;
        }
        let mut n = 0u32;
        for (i, &ch) in c.iter().enumerate() {
            let v = if i >= 4 - pad { 0 } else { value(ch)? };
            n = (n << 6) | v;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        let keep = 3 - pad;
        // Canonical: the bits the padding stands over are zero.
        if bytes[keep..].iter().any(|&b| b != 0) {
            return None;
        }
        if out.len() < w + keep {
            return None;
        }
        out[w..w + keep].copy_from_slice(&bytes[..keep]);
        w += keep;
    }
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4648 section 10's vectors.
    const RFC: [(&[u8], &[u8]); 7] = [
        (b"", b""),
        (b"f", b"Zg=="),
        (b"fo", b"Zm8="),
        (b"foo", b"Zm9v"),
        (b"foob", b"Zm9vYg=="),
        (b"fooba", b"Zm9vYmE="),
        (b"foobar", b"Zm9vYmFy"),
    ];

    #[test]
    fn rfc_vectors() {
        for (plain, coded) in RFC {
            let mut out = [0u8; 16];
            let n = encode(plain, &mut out).unwrap();
            assert_eq!(&out[..n], coded);
            let n = decode(coded, &mut out).unwrap();
            assert_eq!(&out[..n], plain);
        }
    }

    /// An ssh-ed25519 public key blob as `ssh-keygen` printed it, against
    /// its bytes as Python's `base64` decoded it.
    #[test]
    fn a_key_line() {
        let text = b"AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
        let mut out = [0u8; 64];
        let n = decode(text, &mut out).unwrap();
        assert_eq!(n, 51);
        assert_eq!(&out[..15], b"\0\0\0\x0bssh-ed25519");
        assert_eq!(&out[15..19], &[0, 0, 0, 32]);
        assert_eq!(out[19], 0xe3);
        assert_eq!(out[50], 0x65);
        let mut back = [0u8; 68];
        let m = encode(&out[..n], &mut back).unwrap();
        assert_eq!(&back[..m], &text[..]);
    }

    #[test]
    fn refused() {
        let mut out = [0u8; 16];
        for bad in [
            &b"Zg="[..],      // not a multiple of four
            b"Zg=a",          // `=` before a character
            b"Zh==",          // bits under the padding
            b"Zm9v!A==",      // outside the alphabet
            b"Zg==Zg==",      // padding before the end
        ] {
            assert_eq!(decode(bad, &mut out), None, "{:?}", bad);
        }
        assert_eq!(decode(b"Zm9vYmFy", &mut out[..5]), None);
        assert_eq!(encode(b"foo", &mut out[..3]), None);
    }
}
