//! `chachapoly`: ChaCha20 and Poly1305, and the two ways they are put
//! together that this system needs. Step 1 of `docs/roadmap/roadmap-ssh.md`.
//!
//! - [`chacha20_block`], [`chacha20_xor`]: RFC 8439's ChaCha20 (a 32-bit
//!   counter, a 96-bit nonce), also the base of the kernel's random
//!   generator (SSH's step 2).
//! - [`Poly1305`], [`poly1305`], [`tags_equal`]: RFC 8439's Poly1305, and a
//!   constant-time compare for its tags.
//! - [`aead`]: AEAD_CHACHA20_POLY1305 (RFC 8439 section 2.8), for TLS (N9).
//! - [`SshCipher`]: chacha20-poly1305@openssh.com, the SSH cipher (D4).
//!
//! ## House rules, as in `ed25519`
//!
//! - **No heap, no statics that need relocating.** Every table is an array
//!   of plain integers: a table of references emits `R_AARCH64_ABS64`, which
//!   this project's loader cannot process (the test vectors are `&str` but
//!   are `cfg(test)`, built for the host alone).
//! - **Every value is checked against an implementation that is not this
//!   one.** The vectors (`vectors.rs`) are RFC 8439's Appendix A as printed
//!   and OpenSSL's answers for the rest; `scripts/gen-chachapoly-vectors.py
//!   --check`, run by `make test`, recomputes every one with OpenSSL and
//!   checks OpenSSL against the RFC. A test that shares this code's
//!   assumptions would confirm its bugs.
//! - **No branch or index on a secret.** The ChaCha20 rounds are additions,
//!   rotations and XORs; Poly1305's final reduction picks by a mask; a tag
//!   is compared byte for byte to the end ([`tags_equal`]).
//!
//! Keys are not wiped from memory when a value is dropped: a session's keys
//! live as long as the session. The one caller that must leave no copy of a
//! key behind, the kernel's generator (fast key erasure), has
//! [`chacha20_block_into`], whose working state is overwritten before it
//! returns, and [`wipe`] for its own buffers. Both use volatile writes, which
//! the compiler may not drop; a copy it made in a register or a spill slot is
//! beyond what any Rust code can reach, so this is the best effort there is.

#![no_std]

mod chacha20;
mod poly1305;
mod ssh;

pub mod aead;

pub use chacha20::{chacha20_block, chacha20_block_into, chacha20_xor};
pub use poly1305::{poly1305, tags_equal, Poly1305};
pub use ssh::SshCipher;

/// Overwrites `bytes` with zeros by volatile writes, which the compiler may
/// not remove as dead stores: for a key or keystream that must not outlive
/// its use.
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // SAFETY: a write through a valid `&mut u8`.
        unsafe { core::ptr::write_volatile(b, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn wipe_words(words: &mut [u32; 16]) {
    for w in words.iter_mut() {
        // SAFETY: a write through a valid `&mut u32`.
        unsafe { core::ptr::write_volatile(w, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod vectors;

/// Hex decoding for the tests' vectors.
#[cfg(test)]
mod test_hex {
    fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("not lowercase hex: {}", c as char),
        }
    }

    /// `s` decoded into `out`, returning the byte count.
    pub fn bytes_into(s: &str, out: &mut [u8]) -> usize {
        let s = s.as_bytes();
        assert!(s.len().is_multiple_of(2) && s.len() / 2 <= out.len(), "hex of {} chars into {}", s.len(), out.len());
        for i in 0..s.len() / 2 {
            out[i] = (nibble(s[2 * i]) << 4) | nibble(s[2 * i + 1]);
        }
        s.len() / 2
    }

    /// A fixed-size array, which the hex must fill exactly.
    pub fn arr<const N: usize>(s: &str) -> [u8; N] {
        let mut a = [0u8; N];
        assert_eq!(bytes_into(s, &mut a), N, "hex length for [u8; {N}]");
        a
    }

    /// Up to 2 KiB as a comparable buffer: `(bytes, len)` deref'd by the
    /// callers through `&bytes(s)[..]`.
    pub fn bytes(s: &str) -> Bytes {
        let mut b = Bytes([0; 2048], 0);
        b.1 = bytes_into(s, &mut b.0);
        b
    }

    pub struct Bytes([u8; 2048], usize);

    impl core::ops::Index<core::ops::RangeFull> for Bytes {
        type Output = [u8];
        fn index(&self, _: core::ops::RangeFull) -> &[u8] {
            &self.0[..self.1]
        }
    }
}
