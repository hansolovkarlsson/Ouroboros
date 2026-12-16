//! AEAD_CHACHA20_POLY1305, RFC 8439 section 2.8: the IETF construction
//! TLS uses (N9 on `ROADMAP.md`). SSH does not use it (see `ssh.rs`); it is
//! here because its vectors are the RFC's own check of the two primitives
//! put together.

use crate::chacha20::{block, ietf_tail, xor, Counter};
use crate::poly1305::{tags_equal, Poly1305};

/// The Poly1305 one-time key for `key` and `nonce` (section 2.6): the
/// first 32 bytes of block 0.
pub fn poly1305_key(key: &[u8; 32], nonce: &[u8; 12]) -> [u8; 32] {
    let b = block(key, ietf_tail(0, nonce));
    let mut k = [0u8; 32];
    k.copy_from_slice(&b[..32]);
    k
}

fn tag(otk: &[u8; 32], aad: &[u8], ct: &[u8]) -> [u8; 16] {
    const ZEROS: [u8; 16] = [0; 16];
    let mut p = Poly1305::new(otk);
    p.update(aad);
    p.update(&ZEROS[..(16 - aad.len() % 16) % 16]);
    p.update(ct);
    p.update(&ZEROS[..(16 - ct.len() % 16) % 16]);
    p.update(&(aad.len() as u64).to_le_bytes());
    p.update(&(ct.len() as u64).to_le_bytes());
    p.finalize()
}

/// Encrypts `data` in place and returns the tag. `None`, with `data`
/// untouched, past the counter's reach (about 256 GiB).
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Option<[u8; 16]> {
    xor(key, ietf_tail(1, nonce), Counter::Bits32, data)?;
    Some(tag(&poly1305_key(key, nonce), aad, data))
}

/// Checks the tag and only then decrypts `data` in place. `false`, with
/// `data` untouched, when the tag is wrong or `data` is past the counter's
/// reach.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], received: &[u8; 16]) -> bool {
    if !tags_equal(&tag(&poly1305_key(key, nonce), aad, data), received) {
        return false;
    }
    xor(key, ietf_tail(1, nonce), Counter::Bits32, data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_hex::*;
    use crate::vectors::{AEAD, KEYGEN};

    #[test]
    fn one_time_keys() {
        for (name, key, nonce, otk) in KEYGEN {
            assert_eq!(&poly1305_key(&arr(key), &arr(nonce))[..], &bytes(otk)[..], "{name}");
        }
    }

    #[test]
    fn seal_and_open() {
        for (name, key, nonce, aad, pt, ct, tag) in AEAD {
            let (key, nonce, tag) = (arr(key), arr::<12>(nonce), arr::<16>(tag));
            let mut a = [0u8; 64];
            let alen = bytes_into(aad, &mut a);
            let mut buf = [0u8; 1024];
            let n = bytes_into(pt, &mut buf);
            assert_eq!(seal(&key, &nonce, &a[..alen], &mut buf[..n]), Some(tag), "{name} tag");
            assert_eq!(&buf[..n], &bytes(ct)[..], "{name} ciphertext");
            assert!(open(&key, &nonce, &a[..alen], &mut buf[..n], &tag), "{name} open");
            assert_eq!(&buf[..n], &bytes(pt)[..], "{name} round trip");
        }
    }

    /// A flipped bit anywhere, in the ciphertext, the AAD or the tag, is
    /// refused, and the refused data is left as it came.
    #[test]
    fn tampering_refused() {
        let (_, key, nonce, aad, _, ct, tag) = AEAD[0];
        let (key, nonce, tag) = (arr(key), arr::<12>(nonce), arr::<16>(tag));
        let mut a = [0u8; 64];
        let alen = bytes_into(aad, &mut a);
        let mut c = [0u8; 1024];
        let n = bytes_into(ct, &mut c);
        for i in 0..n {
            let mut bad = c;
            bad[i] ^= 0x10;
            let before = bad;
            assert!(!open(&key, &nonce, &a[..alen], &mut bad[..n], &tag), "ciphertext byte {i}");
            assert_eq!(bad, before, "ciphertext byte {i} changed by a refused open");
        }
        for i in 0..alen {
            let mut bad = a;
            bad[i] ^= 0x01;
            assert!(!open(&key, &nonce, &bad[..alen], &mut { c }[..n], &tag), "aad byte {i}");
        }
        for i in 0..16 {
            let mut bad = tag;
            bad[i] ^= 0x80;
            assert!(!open(&key, &nonce, &a[..alen], &mut { c }[..n], &bad), "tag byte {i}");
        }
    }
}
