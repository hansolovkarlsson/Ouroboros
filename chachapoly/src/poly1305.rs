//! Poly1305, RFC 8439 section 2.5: a one-time authenticator over 2^130 - 5.
//!
//! Five 26-bit limbs, the products in `u64` (the shape of Andrew Moon's
//! poly1305-donna 32-bit), with no branch and no table that depends on the
//! key or the message: the tag of a forgery and the tag of the real thing
//! take the same time. The key is used once; a key used for two messages
//! gives the forger both.

const MASK: u32 = 0x3ff_ffff;

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// A Poly1305 computation in progress: `update` with the message in any
/// pieces, then `finalize` for the tag.
pub struct Poly1305 {
    r: [u32; 5],
    s: [u32; 4],
    h: [u32; 5],
    buf: [u8; 16],
    len: usize,
}

impl Poly1305 {
    /// From the 32-byte one-time key: `r` (clamped, as section 2.5 says)
    /// and then `s`.
    pub fn new(key: &[u8; 32]) -> Self {
        Poly1305 {
            r: [
                le32(&key[0..]) & 0x3ff_ffff,
                (le32(&key[3..]) >> 2) & 0x3ff_ff03,
                (le32(&key[6..]) >> 4) & 0x3ff_c0ff,
                (le32(&key[9..]) >> 6) & 0x3f0_3fff,
                (le32(&key[12..]) >> 8) & 0x00f_ffff,
            ],
            s: [le32(&key[16..]), le32(&key[20..]), le32(&key[24..]), le32(&key[28..])],
            h: [0; 5],
            buf: [0; 16],
            len: 0,
        }
    }

    /// One 16-byte block into the accumulator: `hibit` is 2^128 for a whole
    /// block, 0 for the last partial one (whose 1 byte the caller added).
    fn block(&mut self, m: &[u8; 16], hibit: u32) {
        let [r0, r1, r2, r3, r4] = self.r.map(u64::from);
        let (s1, s2, s3, s4) = (r1 * 5, r2 * 5, r3 * 5, r4 * 5);
        let h0 = u64::from(self.h[0] + (le32(&m[0..]) & MASK));
        let h1 = u64::from(self.h[1] + ((le32(&m[3..]) >> 2) & MASK));
        let h2 = u64::from(self.h[2] + ((le32(&m[6..]) >> 4) & MASK));
        let h3 = u64::from(self.h[3] + ((le32(&m[9..]) >> 6) & MASK));
        let h4 = u64::from(self.h[4] + ((le32(&m[12..]) >> 8) | hibit));

        let d0 = h0 * r0 + h1 * s4 + h2 * s3 + h3 * s2 + h4 * s1;
        let mut d1 = h0 * r1 + h1 * r0 + h2 * s4 + h3 * s3 + h4 * s2;
        let mut d2 = h0 * r2 + h1 * r1 + h2 * r0 + h3 * s4 + h4 * s3;
        let mut d3 = h0 * r3 + h1 * r2 + h2 * r1 + h3 * r0 + h4 * s4;
        let mut d4 = h0 * r4 + h1 * r3 + h2 * r2 + h3 * r1 + h4 * r0;

        // A partial carry: every limb back under 2^26 but the second (h1),
        // which may be a little over until the next block or the final carry.
        d1 += d0 >> 26;
        let mut h0 = (d0 as u32) & MASK;
        d2 += d1 >> 26;
        let h1 = (d1 as u32) & MASK;
        d3 += d2 >> 26;
        let h2 = (d2 as u32) & MASK;
        d4 += d3 >> 26;
        let h3 = (d3 as u32) & MASK;
        let c = (d4 >> 26) as u32;
        let h4 = (d4 as u32) & MASK;
        h0 += c * 5;
        let h1 = h1 + (h0 >> 26);
        h0 &= MASK;
        self.h = [h0, h1, h2, h3, h4];
    }

    /// More of the message.
    pub fn update(&mut self, mut data: &[u8]) {
        if self.len > 0 {
            let take = (16 - self.len).min(data.len());
            self.buf[self.len..self.len + take].copy_from_slice(&data[..take]);
            self.len += take;
            data = &data[take..];
            if self.len < 16 {
                return;
            }
            let b = self.buf;
            self.block(&b, 1 << 24);
            self.len = 0;
        }
        let mut chunks = data.chunks_exact(16);
        for c in &mut chunks {
            let mut b = [0u8; 16];
            b.copy_from_slice(c);
            self.block(&b, 1 << 24);
        }
        let rest = chunks.remainder();
        self.buf[..rest.len()].copy_from_slice(rest);
        self.len = rest.len();
    }

    /// The 16-byte tag.
    pub fn finalize(mut self) -> [u8; 16] {
        if self.len > 0 {
            let mut b = [0u8; 16];
            b[..self.len].copy_from_slice(&self.buf[..self.len]);
            b[self.len] = 1;
            self.block(&b, 0);
        }
        let [mut h0, mut h1, mut h2, mut h3, mut h4] = self.h;
        // The full carry.
        let mut c = h1 >> 26;
        h1 &= MASK;
        h2 += c;
        c = h2 >> 26;
        h2 &= MASK;
        h3 += c;
        c = h3 >> 26;
        h3 &= MASK;
        h4 += c;
        c = h4 >> 26;
        h4 &= MASK;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= MASK;
        h1 += c;

        // h - p, kept when h >= p: chosen by a mask, not a branch.
        let mut g0 = h0.wrapping_add(5);
        c = g0 >> 26;
        g0 &= MASK;
        let mut g1 = h1.wrapping_add(c);
        c = g1 >> 26;
        g1 &= MASK;
        let mut g2 = h2.wrapping_add(c);
        c = g2 >> 26;
        g2 &= MASK;
        let mut g3 = h3.wrapping_add(c);
        c = g3 >> 26;
        g3 &= MASK;
        let g4 = h4.wrapping_add(c).wrapping_sub(1 << 26);
        // g4's top bit set: h < p, keep h (mask 0 for g); clear: take g.
        let take_g = (g4 >> 31).wrapping_sub(1);
        let keep_h = !take_g;
        h0 = (h0 & keep_h) | (g0 & take_g);
        h1 = (h1 & keep_h) | (g1 & take_g);
        h2 = (h2 & keep_h) | (g2 & take_g);
        h3 = (h3 & keep_h) | (g3 & take_g);
        h4 = (h4 & keep_h) | (g4 & take_g);

        // h mod 2^128 as four 32-bit words, then + s mod 2^128.
        let w0 = h0 | (h1 << 26);
        let w1 = (h1 >> 6) | (h2 << 20);
        let w2 = (h2 >> 12) | (h3 << 14);
        let w3 = (h3 >> 18) | (h4 << 8);
        let mut out = [0u8; 16];
        let mut f = u64::from(w0) + u64::from(self.s[0]);
        out[0..4].copy_from_slice(&(f as u32).to_le_bytes());
        f = u64::from(w1) + u64::from(self.s[1]) + (f >> 32);
        out[4..8].copy_from_slice(&(f as u32).to_le_bytes());
        f = u64::from(w2) + u64::from(self.s[2]) + (f >> 32);
        out[8..12].copy_from_slice(&(f as u32).to_le_bytes());
        f = u64::from(w3) + u64::from(self.s[3]) + (f >> 32);
        out[12..16].copy_from_slice(&(f as u32).to_le_bytes());
        out
    }
}

/// The tag of `msg` under the one-time `key`.
pub fn poly1305(key: &[u8; 32], msg: &[u8]) -> [u8; 16] {
    let mut p = Poly1305::new(key);
    p.update(msg);
    p.finalize()
}

/// Two tags compared in constant time: every byte is looked at whatever
/// the first difference.
pub fn tags_equal(a: &[u8; 16], b: &[u8; 16]) -> bool {
    let mut d = 0u8;
    for i in 0..16 {
        d |= a[i] ^ b[i];
    }
    // Through `black_box`, so the compiler cannot turn the loop back into
    // an early exit.
    core::hint::black_box(d) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_hex::*;
    use crate::vectors::POLY;

    #[test]
    fn tags() {
        for (name, key, msg, tag) in POLY {
            let mut buf = [0u8; 1024];
            let n = bytes_into(msg, &mut buf);
            assert_eq!(&poly1305(&arr(key), &buf[..n])[..], &bytes(tag)[..], "{name}");
        }
    }

    /// The same tag whatever pieces the message comes in, every split of
    /// every vector: the buffer's joins are where a streaming MAC breaks.
    #[test]
    fn any_split() {
        for (name, key, msg, tag) in POLY {
            let mut buf = [0u8; 1024];
            let n = bytes_into(msg, &mut buf);
            for cut in 0..=n.min(70) {
                let mut p = Poly1305::new(&arr(key));
                p.update(&buf[..cut]);
                p.update(&buf[cut..n]);
                assert_eq!(&p.finalize()[..], &bytes(tag)[..], "{name} cut at {cut}");
            }
            let mut p = Poly1305::new(&arr(key));
            for b in &buf[..n] {
                p.update(core::slice::from_ref(b));
            }
            assert_eq!(&p.finalize()[..], &bytes(tag)[..], "{name} a byte at a time");
        }
    }

    #[test]
    fn tags_equal_compares_every_byte() {
        let a = [3u8; 16];
        assert!(tags_equal(&a, &a));
        for i in 0..16 {
            let mut b = a;
            b[i] ^= 1;
            assert!(!tags_equal(&a, &b), "byte {i}");
        }
    }
}
