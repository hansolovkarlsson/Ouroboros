//! ChaCha20: RFC 8439 section 2.3's block function and section 2.4's
//! stream, in both layouts of the state's last four words.
//!
//! RFC 8439 puts a 32-bit block counter in word 12 and a 96-bit nonce in
//! words 13 to 15. The original ChaCha, which OpenSSH uses, puts a 64-bit
//! counter in words 12 and 13 and a 64-bit nonce in 14 and 15. The block
//! function is the same; only what counts up, and how far, differs, so
//! both callers pass the four words and say how wide the counter is.

/// "expand 32-byte k", the four constant words.
const SIGMA: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// One 64-byte block of keystream for `key` and the state's words 12 to 15.
pub(crate) fn block(key: &[u8; 32], tail: [u32; 4]) -> [u8; 64] {
    let mut out = [0u8; 64];
    block_into(key, tail, &mut out);
    out
}

/// [`block`] into the caller's buffer, the working state (which holds the
/// key) overwritten before it returns: for a caller that must leave no copy
/// of a key behind (the kernel's generator), with [`crate::wipe`] for its own.
pub(crate) fn block_into(key: &[u8; 32], tail: [u32; 4], out: &mut [u8; 64]) {
    let mut init = [0u32; 16];
    init[..4].copy_from_slice(&SIGMA);
    for i in 0..8 {
        init[4 + i] = u32::from_le_bytes([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]);
    }
    init[12..].copy_from_slice(&tail);
    let mut s = init;
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    for i in 0..16 {
        out[4 * i..4 * i + 4].copy_from_slice(&s[i].wrapping_add(init[i]).to_le_bytes());
    }
    crate::wipe_words(&mut init);
    crate::wipe_words(&mut s);
}

/// How wide the block counter is: RFC 8439's 32 bits (word 12 alone), or
/// the original 64 (words 12 and 13, OpenSSH's).
#[derive(Clone, Copy)]
pub(crate) enum Counter {
    Bits32,
    Bits64,
}

/// XOR `data` with the keystream from the block `tail` names, counting the
/// counter up a block at a time. `None`, with `data` untouched, when the
/// counter would wrap before the end: a wrapped counter repeats keystream,
/// which is the one thing a stream cipher must never do.
pub(crate) fn xor(key: &[u8; 32], tail: [u32; 4], width: Counter, data: &mut [u8]) -> Option<()> {
    let blocks = data.len().div_ceil(64) as u64;
    let start = match width {
        Counter::Bits32 => u64::from(tail[0]),
        Counter::Bits64 => u64::from(tail[0]) | (u64::from(tail[1]) << 32),
    };
    let max = match width {
        Counter::Bits32 => u64::from(u32::MAX),
        Counter::Bits64 => u64::MAX,
    };
    // The last block used is start + blocks - 1, which must not pass `max`
    // (`start <= max` always: it came from the same words).
    if blocks > 0 && blocks - 1 > max - start {
        return None;
    }
    let mut tail = tail;
    let mut counter = start;
    for chunk in data.chunks_mut(64) {
        tail[0] = counter as u32;
        if let Counter::Bits64 = width {
            tail[1] = (counter >> 32) as u32;
        }
        let ks = block(key, tail);
        for (b, k) in chunk.iter_mut().zip(ks.iter()) {
            *b ^= k;
        }
        counter = counter.wrapping_add(1);
    }
    Some(())
}

/// RFC 8439's state tail: the counter, then the nonce's three words.
pub(crate) fn ietf_tail(counter: u32, nonce: &[u8; 12]) -> [u32; 4] {
    let w = |i: usize| u32::from_le_bytes([nonce[4 * i], nonce[4 * i + 1], nonce[4 * i + 2], nonce[4 * i + 3]]);
    [counter, w(0), w(1), w(2)]
}

/// One block of RFC 8439 keystream (section 2.3).
pub fn chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    block(key, ietf_tail(counter, nonce))
}

/// [`chacha20_block`] into `out`, its working state overwritten before it
/// returns, so the key is left nowhere but in the caller's hands.
pub fn chacha20_block_into(key: &[u8; 32], counter: u32, nonce: &[u8; 12], out: &mut [u8; 64]) {
    block_into(key, ietf_tail(counter, nonce), out)
}

/// RFC 8439's ChaCha20 (section 2.4): `data` XORed in place with the
/// keystream from block `counter`. `None`, with `data` untouched, when the
/// 32-bit counter would wrap first (more than 256 GiB from counter 0).
pub fn chacha20_xor(key: &[u8; 32], counter: u32, nonce: &[u8; 12], data: &mut [u8]) -> Option<()> {
    xor(key, ietf_tail(counter, nonce), Counter::Bits32, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_hex::*;
    use crate::vectors::{BLOCK, STREAM};

    /// RFC 8439 section 2.1.1, the quarter round alone.
    #[test]
    fn quarter_round_rfc_2_1_1() {
        let mut s = [0u32; 16];
        s[0] = 0x1111_1111;
        s[1] = 0x0102_0304;
        s[2] = 0x9b8d_6f43;
        s[3] = 0x0123_4567;
        quarter(&mut s, 0, 1, 2, 3);
        assert_eq!(&s[..4], &[0xea2a_92f4, 0xcb1c_f8ce, 0x4581_472e, 0x5881_c4bb]);
    }

    #[test]
    fn blocks() {
        for (name, key, counter, nonce, want) in BLOCK {
            let got = chacha20_block(&arr(key), *counter, &arr(nonce));
            assert_eq!(&got[..], &bytes(want)[..], "{name}");
            let mut into = [0x55u8; 64];
            chacha20_block_into(&arr(key), *counter, &arr(nonce), &mut into);
            assert_eq!(&into[..], &bytes(want)[..], "{name} into");
        }
    }

    #[test]
    fn streams() {
        for (name, key, counter, nonce, pt, ct) in STREAM {
            let mut buf = [0u8; 1024];
            let pt = bytes_into(pt, &mut buf);
            chacha20_xor(&arr(key), *counter, &arr(nonce), &mut buf[..pt]).unwrap();
            assert_eq!(&buf[..pt], &bytes(ct)[..], "{name}");
        }
    }

    /// The counter's end: the last block is allowed, one more is not, and
    /// a refused call leaves the data as it was.
    #[test]
    fn counter_wrap_refused() {
        let key = [7u8; 32];
        let nonce = [9u8; 12];
        let mut one = [0u8; 64];
        assert!(chacha20_xor(&key, u32::MAX, &nonce, &mut one).is_some());
        let mut two = [0x5au8; 65];
        assert!(chacha20_xor(&key, u32::MAX, &nonce, &mut two).is_none());
        assert!(two.iter().all(|&b| b == 0x5a));
        let mut empty = [0u8; 0];
        assert!(chacha20_xor(&key, u32::MAX, &nonce, &mut empty).is_some());
        // The 64-bit counter carries into word 13 instead of wrapping.
        let tail = [u32::MAX, 0, 1, 2];
        let mut data = [0u8; 128];
        xor(&key, tail, Counter::Bits64, &mut data).unwrap();
        assert_eq!(&data[64..], &block(&key, [0, 1, 1, 2])[..]);
    }
}
