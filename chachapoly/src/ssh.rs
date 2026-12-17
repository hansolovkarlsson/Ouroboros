//! chacha20-poly1305@openssh.com, OpenSSH's PROTOCOL.chacha20poly1305: the
//! cipher SSH's step 4 speaks (D4 of `docs/roadmap/roadmap-ssh.md`).
//!
//! A 64-byte key from the key exchange: the first 32 bytes are K_2, the
//! rest K_1. Each packet's nonce is its sequence number, a big-endian
//! uint64, in the original ChaCha's 64-bit nonce, with a 64-bit counter.
//!
//! - K_1, from block 0, encrypts the 4-byte packet length alone, so a
//!   receiver can learn how much to read before it has the tag, and learns
//!   nothing about the payload by doing so.
//! - K_2's block 0 gives the Poly1305 key; K_2 from block 1 encrypts the
//!   rest of the packet.
//! - The tag is Poly1305 over the encrypted length and the encrypted rest
//!   together, with no padding and no lengths (unlike RFC 8439's AEAD).
//!
//! A receiver checks the tag BEFORE it decrypts anything but the length,
//! in constant time. [`SshCipher::open`] does both in that order.
//! Checked against OpenSSL's ChaCha20 and Poly1305 composed as OpenSSH's
//! cipher-chachapoly.c composes them (`scripts/gen-chachapoly-vectors.py`);
//! the Mac's own `ssh` is the check of the whole at SSH's step 3.

use crate::chacha20::{block, xor, Counter};
use crate::poly1305::{tags_equal, Poly1305};

/// One direction's cipher: its 64 bytes of key, split.
///
/// The nonce is the sequence number and nothing else, so a sequence number
/// used twice under one key repeats the keystream and the Poly1305 key,
/// which gives away both packets and lets a tag be forged. The caller owns
/// that: it must rekey before its 32-bit sequence number wraps (RFC 4344
/// section 3.1; OpenSSH rekeys long before).
pub struct SshCipher {
    /// K_2: the Poly1305 key and the packet.
    main: [u8; 32],
    /// K_1: the length.
    header: [u8; 32],
}

/// The state tail for `seq` and a block `counter`: the 64-bit counter in
/// words 12 and 13, the big-endian sequence number's bytes in 14 and 15.
fn tail(seq: u32, counter: u32) -> [u32; 4] {
    let n = u64::from(seq).to_be_bytes();
    [
        counter,
        0,
        u32::from_le_bytes([n[0], n[1], n[2], n[3]]),
        u32::from_le_bytes([n[4], n[5], n[6], n[7]]),
    ]
}

impl SshCipher {
    pub fn new(key: &[u8; 64]) -> Self {
        let mut main = [0u8; 32];
        let mut header = [0u8; 32];
        main.copy_from_slice(&key[..32]);
        header.copy_from_slice(&key[32..]);
        SshCipher { main, header }
    }

    fn mac(&self, seq: u32, packet: &[u8]) -> [u8; 16] {
        let b = block(&self.main, tail(seq, 0));
        let mut otk = [0u8; 32];
        otk.copy_from_slice(&b[..32]);
        let mut p = Poly1305::new(&otk);
        p.update(packet);
        p.finalize()
    }

    /// The packet length a receiver has the first four encrypted bytes
    /// of: what to read before the tag can be checked. Untrusted until
    /// [`SshCipher::open`] has checked the tag: the caller bounds it.
    pub fn length(&self, seq: u32, encrypted: &[u8; 4]) -> u32 {
        let mut l = *encrypted;
        let ks = block(&self.header, tail(seq, 0));
        for i in 0..4 {
            l[i] ^= ks[i];
        }
        u32::from_be_bytes(l)
    }

    /// Encrypts `packet` in place, its first four bytes the length, and
    /// returns the tag to send after it. `None`, with `packet` untouched,
    /// when it is shorter than the length field.
    pub fn seal(&self, seq: u32, packet: &mut [u8]) -> Option<[u8; 16]> {
        if packet.len() < 4 {
            return None;
        }
        let (len, rest) = packet.split_at_mut(4);
        // A 64-bit counter from 1 cannot wrap on any slice there is.
        xor(&self.header, tail(seq, 0), Counter::Bits64, len)?;
        xor(&self.main, tail(seq, 1), Counter::Bits64, rest)?;
        Some(self.mac(seq, packet))
    }

    /// Overwrites both keys with zeros. [`Drop`] calls it, so a cipher a
    /// rekey replaces, or a connection's end drops, leaves no key behind
    /// where Rust can reach it.
    pub fn wipe(&mut self) {
        crate::wipe(&mut self.main);
        crate::wipe(&mut self.header);
    }

    /// Checks the tag over the whole received `packet` (length included),
    /// and only if it is right decrypts it in place. `false`, with `packet`
    /// untouched, when the tag is wrong or the packet is shorter than the
    /// length field.
    pub fn open(&self, seq: u32, packet: &mut [u8], received: &[u8; 16]) -> bool {
        if packet.len() < 4 || !tags_equal(&self.mac(seq, packet), received) {
            return false;
        }
        let (len, rest) = packet.split_at_mut(4);
        xor(&self.header, tail(seq, 0), Counter::Bits64, len).is_some()
            && xor(&self.main, tail(seq, 1), Counter::Bits64, rest).is_some()
    }
}

impl Drop for SshCipher {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_hex::*;
    use crate::vectors::SSH;

    #[test]
    fn packets() {
        for (name, key, seq, packet, sealed, tag) in SSH {
            let c = SshCipher::new(&arr(key));
            let mut buf = [0u8; 2048];
            let n = bytes_into(packet, &mut buf);
            let plain = buf;
            assert_eq!(c.seal(*seq, &mut buf[..n]), Some(arr(tag)), "{name} tag");
            assert_eq!(&buf[..n], &bytes(sealed)[..], "{name} sealed");
            let mut first = [0u8; 4];
            first.copy_from_slice(&buf[..4]);
            assert_eq!(c.length(*seq, &first), (n - 4) as u32, "{name} length");
            assert!(c.open(*seq, &mut buf[..n], &arr(tag)), "{name} open");
            assert_eq!(&buf[..n], &plain[..n], "{name} round trip");
        }
    }

    /// The review of #538: a cipher's keys are wiped when it is dropped,
    /// as they are when a rekey replaces it.
    #[test]
    fn wipe_clears_both_keys() {
        let mut c = SshCipher::new(&[0xa5; 64]);
        c.wipe();
        assert_eq!(c.main, [0; 32]);
        assert_eq!(c.header, [0; 32]);
    }

    /// The tag covers the length, the body and itself; the sequence number
    /// is bound in too. A refused packet is left as it came.
    #[test]
    fn tampering_refused() {
        let (_, key, seq, packet, _, _) = SSH[2];
        let c = SshCipher::new(&arr(key));
        let mut buf = [0u8; 2048];
        let n = bytes_into(packet, &mut buf);
        let tag = c.seal(seq, &mut buf[..n]).unwrap();
        for i in 0..n {
            let mut bad = buf;
            bad[i] ^= 0x04;
            let before = bad;
            assert!(!c.open(seq, &mut bad[..n], &tag), "byte {i}");
            assert_eq!(bad, before, "byte {i} changed by a refused open");
        }
        for i in 0..16 {
            let mut t = tag;
            t[i] ^= 1;
            assert!(!c.open(seq, &mut { buf }[..n], &t), "tag byte {i}");
        }
        assert!(!c.open(seq + 1, &mut { buf }[..n], &tag), "another sequence number");
        assert!(!c.open(seq, &mut { buf }[..n - 1], &tag), "a byte short");
    }

    #[test]
    fn too_short_refused() {
        let c = SshCipher::new(&[1u8; 64]);
        let mut three = [0u8; 3];
        assert_eq!(c.seal(0, &mut three), None);
        assert!(!c.open(0, &mut three, &[0u8; 16]));
    }
}
