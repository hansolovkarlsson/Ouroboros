//! **The boot log's ring**: every byte the console is given, kept in a fixed
//! buffer and read back by absolute offset (`docs/roadmap/roadmap-boot-log.md`,
//! step 0).
//!
//! The buffer holds `N` bytes. Its first `HEAD` are the boot's: the first
//! `HEAD` bytes ever written, kept whole for the life of the ring, so a long
//! session does not overwrite the lines most wanted after a bad boot (D1).
//! The other `N - HEAD` are a ring holding the most recent bytes after them.
//!
//! An **offset** is a byte's place in everything written since the ring was
//! made, counted from 0. A reader keeps its own and passes it back, so it
//! follows the log without missing or repeating a byte. Offsets below `HEAD`
//! are always held once written. Above it, the ring holds the last `N - HEAD`
//! bytes written, and a reader that fell further behind is told its bytes are
//! gone and where the held ones start again ([`Read::Overwritten`]), never
//! handed newer bytes as though they were the ones it asked for.
//!
//! The ring owns its buffer, so the buffer and the sizes cannot disagree, and
//! `HEAD <= N` is checked at compile time. Writing never fails, allocates or
//! panics, because the kernel calls it with the console lock held, on every
//! path that prints, fault reporters included (`kernel/src/bootlog.rs`, its
//! one caller). Offsets are `u64` throughout and narrowed only once they are bounded
//! by the buffer, so a count past 4 GiB is safe where `usize` is 32 bits.

#![cfg_attr(not(test), no_std)]

pub mod view;

/// The boot's bytes kept whole, then a ring of the latest. See the module doc.
///
/// `repr(C)`, so the layout is fixed for an observer that reads the ring
/// from memory and not through this code (QEMU's monitor, the kernel's rig):
/// the `N` bytes at offset 0, then the count written, a little-endian `u64`
/// at [`LogRing::WRITTEN_AT`].
#[repr(C)]
pub struct LogRing<const N: usize, const HEAD: usize> {
    buf: [u8; N],
    /// Bytes written since the ring was made: the offset the next byte gets.
    written: u64,
}

/// What a [`LogRing::read`] found.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Read {
    /// `n` bytes from the offset asked for, copied to the start of the
    /// reader's buffer; `end` is the offset the next byte written will get.
    /// `n` is 0 at or past `end`, or when the buffer is empty. Fewer than
    /// asked is not the end: read on from `offset + n`.
    Bytes { n: usize, end: u64 },
    /// The bytes at the offset asked for have been overwritten. `next` is
    /// the first offset past it still held; `end` as above.
    Overwritten { next: u64, end: u64 },
}

impl<const N: usize, const HEAD: usize> LogRing<N, HEAD> {
    /// The ring's own size, after the kept head.
    const RING: usize = N - HEAD;

    /// Where the count written lies in the struct, for an observer reading
    /// it from memory: just past the buffer, rounded up to a `u64`'s
    /// alignment.
    pub const WRITTEN_AT: usize = N.next_multiple_of(core::mem::align_of::<u64>());

    /// An empty ring. Usable as a static's initializer, and all zeros, so a
    /// static of it lands in `.bss`.
    pub const fn new() -> Self {
        // `N - HEAD` underflows, failing the build, when HEAD > N.
        let _ = Self::RING;
        Self { buf: [0; N], written: 0 }
    }

    /// The offset the next byte written will get: every byte so far.
    pub fn end(&self) -> u64 {
        self.written
    }

    /// The first offset at or past `HEAD` the ring still holds.
    fn ring_start(&self) -> u64 {
        (HEAD as u64).max(self.written.saturating_sub(Self::RING as u64))
    }

    /// Where offset `at` (at least `HEAD`) lives in `buf`.
    fn ring_pos(at: u64) -> usize {
        HEAD + ((at - HEAD as u64) % Self::RING as u64) as usize
    }

    /// Append `bytes`. Never fails: bytes past what the ring holds push the
    /// oldest out, and with no ring past the head (`N == HEAD`) they are
    /// counted and dropped.
    pub fn write(&mut self, bytes: &[u8]) {
        let mut data = bytes;
        if self.written < HEAD as u64 {
            let at = self.written as usize;
            let k = (HEAD - at).min(data.len());
            self.buf[at..at + k].copy_from_slice(&data[..k]);
            self.written += k as u64;
            data = &data[k..];
        }
        if data.is_empty() {
            return;
        }
        if Self::RING == 0 {
            self.written += data.len() as u64;
            return;
        }
        // Of more than the ring holds only the last RING bytes would be left:
        // the rest are counted and never copied.
        if data.len() > Self::RING {
            let skip = data.len() - Self::RING;
            self.written += skip as u64;
            data = &data[skip..];
        }
        let pos = Self::ring_pos(self.written);
        let first = (N - pos).min(data.len());
        self.buf[pos..pos + first].copy_from_slice(&data[..first]);
        let rest = data.len() - first;
        self.buf[HEAD..HEAD + rest].copy_from_slice(&data[first..]);
        self.written += data.len() as u64;
    }

    /// Copy what is held from `offset` on into `out`, up to its length.
    pub fn read(&self, offset: u64, out: &mut [u8]) -> Read {
        let end = self.written;
        let start = self.ring_start();
        if offset >= HEAD as u64 && offset < start {
            return Read::Overwritten { next: start, end };
        }
        let mut n = 0;
        let mut at = offset;
        while n < out.len() && at < end {
            let k = if at < HEAD as u64 {
                let from = at as usize;
                let k = (((HEAD as u64).min(end) - at) as usize).min(out.len() - n);
                out[n..n + k].copy_from_slice(&self.buf[from..from + k]);
                k
            } else {
                // Read from the head on into the ring only where the ring
                // still holds the byte after the head; otherwise this read
                // stops at the head's end and the next is told.
                if at < start {
                    break;
                }
                let pos = Self::ring_pos(at);
                let k = ((N - pos) as u64).min(end - at).min((out.len() - n) as u64) as usize;
                out[n..n + k].copy_from_slice(&self.buf[pos..pos + k]);
                k
            };
            // Every step copies at least a byte; one that copied none would
            // spin here under the console lock, so it ends the read instead.
            if k == 0 {
                break;
            }
            n += k;
            at += k as u64;
        }
        Read::Bytes { n, end }
    }
}

impl<const N: usize, const HEAD: usize> Default for LogRing<N, HEAD> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything ever written, the model the ring is checked against.
    struct Model {
        all: Vec<u8>,
        n: usize,
        head: usize,
    }

    impl Model {
        /// Whether the ring must still hold offset `at`.
        fn held(&self, at: usize) -> bool {
            at < self.all.len() && (at < self.head || at + (self.n - self.head) >= self.all.len())
        }
    }

    /// Read everything from `offset` the way a follower does, a `chunk` at a
    /// time, collecting the bytes and each overwritten answer's `next`.
    fn follow<const N: usize, const H: usize>(r: &LogRing<N, H>, mut offset: u64, chunk: usize) -> (Vec<u8>, Vec<u64>) {
        let mut got = Vec::new();
        let mut skips = Vec::new();
        let mut buf = vec![0u8; chunk];
        // Each pass reads a byte or moves past a gap, so it ends within the
        // bytes written: a ring that sent it round again fails, not hangs.
        for _ in 0..=r.end() + 1 {
            match r.read(offset, &mut buf) {
                Read::Bytes { n: 0, .. } => return (got, skips),
                Read::Bytes { n, .. } => {
                    got.extend_from_slice(&buf[..n]);
                    offset += n as u64;
                }
                Read::Overwritten { next, .. } => {
                    assert!(next > offset, "an overwritten answer moves the reader on");
                    skips.push(next);
                    offset = next;
                }
            }
        }
        panic!("a follower from {offset} did not reach the end, {}", r.end());
    }

    fn bytes(from: usize, len: usize) -> Vec<u8> {
        (from..from + len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_write_that_wraps_keeps_the_latest() {
        // Head 4, ring 8. 14 bytes: 0..4 in the head, 4..14 through a ring of
        // 8, so 4 and 5 are overwritten and 6..14 held.
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 10));
        r.write(&bytes(10, 4));
        assert_eq!(r.end(), 14);
        let mut out = [0u8; 32];
        assert_eq!(r.read(6, &mut out), Read::Bytes { n: 8, end: 14 });
        assert_eq!(&out[..8], &bytes(6, 8)[..]);
    }

    #[test]
    fn a_read_across_the_wrap_is_in_order() {
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 11));
        r.write(&bytes(11, 3)); // offsets 12 and 13 land at the ring's start
        let mut out = [0u8; 5];
        // 9..14 crosses the ring's end (offset 11 is the last slot before it).
        assert_eq!(r.read(9, &mut out), Read::Bytes { n: 5, end: 14 });
        assert_eq!(&out[..], &bytes(9, 5)[..]);
    }

    #[test]
    fn an_offset_just_overwritten_is_said_so() {
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 14)); // ring holds 6..14
        let mut out = [0u8; 4];
        assert_eq!(r.read(5, &mut out), Read::Overwritten { next: 6, end: 14 });
        assert_eq!(r.read(4, &mut out), Read::Overwritten { next: 6, end: 14 });
        // The first byte still held is read, not refused.
        assert_eq!(r.read(6, &mut out), Read::Bytes { n: 4, end: 14 });
        assert_eq!(&out[..], &bytes(6, 4)[..]);
    }

    #[test]
    fn the_head_is_kept_past_a_wrap() {
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 100));
        let mut out = [0u8; 16];
        // The head is read whole, and stops at its end: the byte after it is gone.
        assert_eq!(r.read(0, &mut out), Read::Bytes { n: 4, end: 100 });
        assert_eq!(&out[..4], &bytes(0, 4)[..]);
        assert_eq!(r.read(4, &mut out), Read::Overwritten { next: 92, end: 100 });
    }

    #[test]
    fn a_read_runs_from_the_head_into_the_ring_while_nothing_is_lost() {
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 12)); // exactly full: nothing overwritten
        let mut out = [0u8; 16];
        assert_eq!(r.read(2, &mut out), Read::Bytes { n: 10, end: 12 });
        assert_eq!(&out[..10], &bytes(2, 10)[..]);
    }

    #[test]
    fn one_write_crosses_the_head_and_wraps() {
        let mut r = LogRing::<12, 4>::new();
        r.write(&bytes(0, 2));
        r.write(&bytes(2, 30)); // the head's last two, then 28 through a ring of 8
        assert_eq!(r.end(), 32);
        assert_eq!(follow(&r, 0, 64), ([bytes(0, 4), bytes(24, 8)].concat(), vec![24]));
    }

    #[test]
    fn at_and_past_the_end_nothing_is_read() {
        let mut r = LogRing::<12, 4>::new();
        let mut out = [0u8; 4];
        assert_eq!(r.read(0, &mut out), Read::Bytes { n: 0, end: 0 });
        r.write(b"abc");
        assert_eq!(r.read(3, &mut out), Read::Bytes { n: 0, end: 3 });
        assert_eq!(r.read(9, &mut out), Read::Bytes { n: 0, end: 3 });
        assert_eq!(r.read(0, &mut []), Read::Bytes { n: 0, end: 3 });
    }

    #[test]
    fn with_no_ring_past_the_head_the_rest_is_counted_and_dropped() {
        let mut r = LogRing::<4, 4>::new();
        r.write(&bytes(0, 10));
        let mut out = [0u8; 8];
        assert_eq!(r.read(0, &mut out), Read::Bytes { n: 4, end: 10 });
        assert_eq!(r.read(4, &mut out), Read::Overwritten { next: 10, end: 10 });
    }

    #[test]
    fn with_no_head_it_is_a_plain_ring() {
        let mut r = LogRing::<8, 0>::new();
        r.write(&bytes(0, 13));
        assert_eq!(follow(&r, 0, 3), (bytes(5, 8), vec![5]));
    }

    /// Every write length and read chunk against the model: what a follower
    /// from 0 collects is exactly the held bytes in order, with one
    /// overwritten answer per gap, and every single offset reads as the
    /// model says it is held or not.
    #[test]
    fn every_shape_against_the_model() {
        fn run<const N: usize, const H: usize>() {
            let mut seed = 0x2545_f491_4f6c_dd1du64;
            for round in 0..200 {
                let mut r = LogRing::<N, H>::new();
                let mut m = Model { all: Vec::new(), n: N, head: H };
                for _ in 0..(round % 12) {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let len = (seed % (2 * N as u64 + 3)) as usize;
                    let chunk = bytes(m.all.len(), len);
                    r.write(&chunk);
                    m.all.extend_from_slice(&chunk);
                    assert_eq!(r.end(), m.all.len() as u64);
                }
                let held: Vec<u8> = (0..m.all.len()).filter(|&i| m.held(i)).map(|i| m.all[i]).collect();
                for chunk in [1, 3, N, 2 * N] {
                    let (got, skips) = follow(&r, 0, chunk);
                    assert_eq!(got, held, "N={N} H={H} round {round} chunk {chunk}");
                    // One overwritten answer exactly when something was.
                    assert_eq!(skips.len(), usize::from(m.all.len() > N));
                }
                for at in 0..m.all.len() + 2 {
                    let mut one = [0u8; 1];
                    match r.read(at as u64, &mut one) {
                        Read::Bytes { n: 1, .. } => {
                            assert!(m.held(at), "offset {at} read but not held");
                            assert_eq!(one[0], m.all[at]);
                        }
                        Read::Bytes { n: 0, .. } => assert!(at >= m.all.len()),
                        Read::Bytes { .. } => unreachable!(),
                        Read::Overwritten { next, .. } => {
                            assert!(!m.held(at) && at < m.all.len(), "offset {at} refused but held");
                            assert!(next as usize == m.all.len() || m.held(next as usize));
                            assert!((at..next as usize).all(|i| !m.held(i)), "next skips a held byte");
                        }
                    }
                }
            }
        }
        run::<12, 4>();
        run::<8, 0>();
        run::<4, 4>();
        run::<16, 15>();
        run::<1, 0>();
    }

    #[test]
    fn the_layout_is_the_one_an_observer_reads() {
        assert_eq!(core::mem::offset_of!(LogRing<12, 4>, written), LogRing::<12, 4>::WRITTEN_AT);
        assert_eq!(core::mem::offset_of!(LogRing<13, 4>, written), LogRing::<13, 4>::WRITTEN_AT);
        assert_eq!(core::mem::offset_of!(LogRing<{ 256 * 1024 }, { 64 * 1024 }>, written), 256 * 1024);
        let mut r = LogRing::<13, 4>::new();
        r.write(b"abcdef");
        // SAFETY: reading the struct's own bytes, within its size.
        let raw = unsafe { core::slice::from_raw_parts(&r as *const _ as *const u8, core::mem::size_of_val(&r)) };
        assert_eq!(&raw[..6], b"abcdef");
        let at = LogRing::<13, 4>::WRITTEN_AT;
        assert_eq!(u64::from_le_bytes(raw[at..at + 8].try_into().unwrap()), 6);
    }

    #[test]
    fn the_planned_sizes_build_and_hold_their_head() {
        let mut r = Box::new(LogRing::<{ 256 * 1024 }, { 64 * 1024 }>::new());
        r.write(&bytes(0, 64 * 1024));
        for i in 0..10 {
            r.write(&bytes(64 * 1024 + i * 100_000, 100_000));
        }
        let mut out = vec![0u8; 64 * 1024];
        assert_eq!(r.read(0, &mut out), Read::Bytes { n: 64 * 1024, end: 64 * 1024 + 1_000_000 });
        assert_eq!(out, bytes(0, 64 * 1024));
    }
}
