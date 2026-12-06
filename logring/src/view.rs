//! **The boot log as a file**: how `fsd`'s `/proc/log` turns reads of the
//! ring by absolute offset into a file a reader can read to its end
//! (`docs/roadmap/roadmap-boot-log.md`, step 2).
//!
//! Two things make the ring unlike a file, and a [`View`] answers both:
//!
//! - **It grows while it is read, by what is read.** The ring holds what the
//!   console shows, so `cat /proc/log` on a serial console writes every byte
//!   it reads back into the ring. Read to its end it never ends: each read
//!   adds what it returned, and the distance to the end stays the same. So a
//!   read at offset 0 **fixes the reader's end** at the ring's end as that
//!   read found it, and the reader's later reads stop there.
//! - **Part of it can be gone.** Past the kept head the ring holds only the
//!   latest bytes, and a reader cannot be handed a stretch of millions of
//!   offsets it has no bytes for. So an overwritten stretch reads as one
//!   **marker line** ([`overwritten_marker`]) saying how many bytes it was,
//!   and the reader's next offset is moved past it, a little further than
//!   the first byte held (`SLACK`, which says why).
//!
//! Both are state about one reader, and a reader is not always a
//! descriptor here: `cat` reads by path and offset, opening nothing. So a
//! view keeps a few readers' states, each keyed by who reads ([`Reader`]:
//! the reading task's identity, which a later task in the same slot does
//! not share; the user it reads as, which tells apart remote users behind
//! one network server; and the descriptor it reads through, if any), the
//! least recently used given up for a new one.
//!
//! **Two readers with one key share a state**, and one's read at 0 moves
//! the other's end and the offsets past its markers. Through a descriptor
//! that cannot happen. By path it can for two reads by one task, and for
//! two cluster peers acting as the same user, since every request the
//! network server proxies carries its own identity, and a peer's client may
//! read each piece on a connection of its own (the host's does), so the
//! connection could not key it either. Telling those peers apart needs the
//! network server to name the session; until then a path reader over the
//! export is one per remote user. A reader whose
//! state was given up reads on with a new one: its end fixed at its next
//! read, its offsets taken as the ring's.
//!
//! Read sequentially from 0, a reader gets the head, a marker for each
//! stretch overwritten before it got there, and the ring's bytes, up to the
//! end its first read fixed, and then 0. A read at an earlier offset than
//! the last, past a marker, is not the same bytes again; a read at 0 starts
//! afresh.

use crate::Read;

/// Who reads: the reading task's packed identity (slot and generation), the
/// user it reads as, and the descriptor it reads through, 0 for a read by
/// path. See the module doc for who shares one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub task: u64,
    pub uid: u32,
    pub handle: u64,
}

/// One reader's state.
#[derive(Clone, Copy)]
struct Slot {
    who: Option<Reader>,
    /// The ring offset the reader's reads stop at, fixed by its first read.
    end: Option<u64>,
    /// The reader's offsets from `from` on are the ring's plus `skew`
    /// (wrapping), moved at each marker; below `from` they are the ring's.
    from: u64,
    skew: u64,
    /// When it was last used, for giving up the least recent.
    last: u64,
}

impl Slot {
    const EMPTY: Slot = Slot { who: None, end: None, from: u64::MAX, skew: 0, last: 0 };
}

/// Up to `K` readers' states. See the module doc.
pub struct View<const K: usize> {
    slots: [Slot; K],
    clock: u64,
}

/// The longest marker either function here writes.
pub const MARKER_MAX: usize = 64;

/// How far past the first byte still held a reader goes on after a marker.
/// Put at that byte exactly, a reader on the console is lapped by its own
/// marker: printing it pushes that many of the oldest bytes out of the ring,
/// its next read is overwritten again, and it prints marker after marker to
/// its end (the host model found it). A marker's length of slack leaves the
/// echo room, and after it each chunk read and echoed moves the reader and
/// the ring's start alike. A reader that does not echo (over the export)
/// loses these bytes, a 64th of a KB in the 192 KB the ring holds.
const SLACK: u64 = MARKER_MAX as u64;

impl<const K: usize> View<K> {
    pub const fn new() -> Self {
        // A view with no room for a reader could not keep an end.
        assert!(K > 0);
        View { slots: [Slot::EMPTY; K], clock: 0 }
    }

    /// `who`'s read of up to `out.len()` bytes at `offset` of the file,
    /// through `ring`, a read of the ring by absolute offset (the kernel's
    /// `LOG_READ`; [`crate::LogRing::read`] on the host). The count of bytes
    /// put in `out`, 0 at the reader's end; a `ring` error is passed back.
    pub fn read<E>(
        &mut self,
        who: Reader,
        offset: u64,
        out: &mut [u8],
        mut ring: impl FnMut(u64, &mut [u8]) -> Result<Read, E>,
    ) -> Result<usize, E> {
        if out.is_empty() {
            return Ok(0);
        }
        self.clock += 1;
        let i = self.slot_for(who, offset == 0);
        let clock = self.clock;
        let slot = &mut self.slots[i];
        slot.last = clock;
        let at = if offset < slot.from { offset } else { offset.wrapping_add(slot.skew) };
        let room = match slot.end {
            Some(end) if at >= end => return Ok(0),
            Some(end) => out.len().min((end - at).min(usize::MAX as u64) as usize),
            None => out.len(),
        };
        match ring(at, &mut out[..room])? {
            Read::Bytes { n, end } => {
                slot.end.get_or_insert(end);
                Ok(n)
            }
            Read::Overwritten { next, end } => {
                let end = *slot.end.get_or_insert(end);
                // Where the reader goes on from: SLACK past the first byte
                // held, and never past its own end, which a reader lapped by
                // its own echo can be (`next` is the ring's, not the
                // reader's). `at < next` and `at < end`, so it moves on.
                let to = next.saturating_add(SLACK).min(end);
                let mut line = [0u8; MARKER_MAX];
                let len = overwritten_marker(to - at, &mut line);
                let n = len.min(out.len());
                out[..n].copy_from_slice(&line[..n]);
                // The reader's next offset, `offset + n`, is the ring's `to`.
                slot.from = slot.from.min(offset);
                slot.skew = to.wrapping_sub(offset + n as u64);
                Ok(n)
            }
        }
    }

    /// The slot for `who`: its own, made afresh when `fresh` (a read at 0),
    /// or else a new one, in a free slot or the least recently used.
    fn slot_for(&mut self, who: Reader, fresh: bool) -> usize {
        let i = match self.slots.iter().position(|s| s.who == Some(who)) {
            Some(i) if !fresh => return i,
            Some(i) => i,
            None => {
                let mut pick = 0;
                for (j, s) in self.slots.iter().enumerate() {
                    if s.who.is_none() {
                        pick = j;
                        break;
                    }
                    if s.last < self.slots[pick].last {
                        pick = j;
                    }
                }
                pick
            }
        };
        self.slots[i] = Slot { who: Some(who), ..Slot::EMPTY };
        i
    }
}

impl<const K: usize> Default for View<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// The line a reader of the file gets for `count` bytes the ring no longer
/// holds, into `out`; its length. `\n[boot log: 1234 bytes overwritten]\n`:
/// on a line of its own wherever the stretch began.
pub fn overwritten_marker(count: u64, out: &mut [u8; MARKER_MAX]) -> usize {
    marker(count, b" bytes overwritten]\n", out)
}

/// The line the kernel writes into the ring for `count` bytes it did not
/// record, because another writer was in the ring (`kernel/src/bootlog.rs`'s
/// `DROPPED`); its length. `\n[boot log: 12 bytes not recorded]\n`.
pub fn dropped_marker(count: u64, out: &mut [u8; MARKER_MAX]) -> usize {
    marker(count, b" bytes not recorded]\n", out)
}

/// `\n[boot log: ` then `count` in decimal then `tail`. Digits by hand, no
/// `core::fmt`: `fsd` is a PIE program (docs/processes.md).
fn marker(count: u64, tail: &[u8], out: &mut [u8; MARKER_MAX]) -> usize {
    const OPEN: &[u8] = b"\n[boot log: ";
    let mut n = OPEN.len();
    out[..n].copy_from_slice(OPEN);
    let mut digits = [0u8; 20];
    let mut d = 0;
    let mut v = count;
    loop {
        digits[d] = b'0' + (v % 10) as u8;
        d += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for k in (0..d).rev() {
        out[n] = digits[k];
        n += 1;
    }
    out[n..n + tail.len()].copy_from_slice(tail);
    n + tail.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LogRing;

    const ME: Reader = Reader { task: 7, uid: 0, handle: 0 };

    fn bytes(from: usize, len: usize) -> Vec<u8> {
        (from..from + len).map(|i| b'a' + (i % 26) as u8).collect()
    }

    fn src<const N: usize, const H: usize>(r: &LogRing<N, H>) -> impl FnMut(u64, &mut [u8]) -> Result<Read, ()> + '_ {
        move |at, out| Ok(r.read(at, out))
    }

    /// `cat` on a console the ring records: reads from 0 a `chunk` at a time
    /// until a 0, and every byte it gets is written into the ring again
    /// when `echo`. What it read; panics if it does not end.
    fn cat<const N: usize, const H: usize, const K: usize>(
        v: &mut View<K>,
        r: &mut LogRing<N, H>,
        who: Reader,
        chunk: usize,
        echo: bool,
    ) -> Vec<u8> {
        let mut got = Vec::new();
        let mut buf = vec![0u8; chunk];
        for _ in 0..100_000 {
            let n = v.read(who, got.len() as u64, &mut buf, src(r)).unwrap();
            if n == 0 {
                return got;
            }
            got.extend_from_slice(&buf[..n]);
            if echo {
                r.write(&buf[..n]);
            }
        }
        panic!("cat did not end: {} bytes read", got.len());
    }

    /// The runs of the log's own bytes a reader got, each with the offset it
    /// starts at, read back through the markers: a run starts where the last
    /// ended plus the marker's count. Panics where a marker is malformed.
    fn runs(got: &[u8]) -> Vec<(u64, Vec<u8>)> {
        const OPEN: &[u8] = b"\n[boot log: ";
        const TAIL: &[u8] = b" bytes overwritten]\n";
        let mut out = vec![(0u64, Vec::new())];
        let mut i = 0;
        while i < got.len() {
            if got[i..].starts_with(OPEN) {
                let rest = &got[i + OPEN.len()..];
                let d = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                assert!(d > 0 && rest[d..].starts_with(TAIL), "a malformed marker at {i}");
                let count: u64 = std::str::from_utf8(&rest[..d]).unwrap().parse().unwrap();
                let (at, run) = out.last().unwrap();
                let next = at + run.len() as u64 + count;
                out.push((next, Vec::new()));
                i += OPEN.len() + d + TAIL.len();
            } else {
                out.last_mut().unwrap().1.push(got[i]);
                i += 1;
            }
        }
        out
    }

    /// Every run is the log's bytes at its offset, `all` being every byte
    /// ever written, and the last ends at `end`.
    fn check_runs(got: &[u8], all: &[u8], end: u64) {
        let rs = runs(got);
        for (at, run) in &rs {
            let at = *at as usize;
            assert_eq!(&all[at..at + run.len()], &run[..], "a run at {at} is not the log's bytes there");
        }
        let (at, run) = rs.last().unwrap();
        assert_eq!(at + run.len() as u64, end, "the reader ends where its first read fixed");
    }

    #[test]
    fn cat_on_the_console_ends_at_the_end_its_first_read_found() {
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 40));
        let mut v = View::<2>::new();
        // Echoed, every read grows the ring by what it returned.
        let got = cat(&mut v, &mut r, ME, 8, true);
        assert_eq!(got, bytes(0, 40));
        assert_eq!(r.end(), 80);
    }

    #[test]
    fn an_overwritten_stretch_reads_as_one_marker_with_its_count() {
        let mut r = LogRing::<300, 4>::new();
        r.write(&bytes(0, 400)); // head 0..4, ring holds 104..400
        let mut v = View::<2>::new();
        let got = cat(&mut v, &mut r, ME, 64, false);
        // The reader goes on SLACK past the first byte held: 4..168 is gone to it.
        let mut want = bytes(0, 4);
        want.extend_from_slice(b"\n[boot log: 164 bytes overwritten]\n");
        want.extend_from_slice(&bytes(168, 232));
        assert_eq!(got, want);
    }

    #[test]
    fn a_reader_echoing_itself_is_not_lapped_by_its_own_marker() {
        // Without SLACK, the marker's echo pushed out the byte the reader was
        // put at, and it printed a marker each read to its end.
        let mut r = LogRing::<400, 8>::new();
        let mut all = bytes(0, 1000);
        r.write(&all);
        let mut v = View::<2>::new();
        let got = cat(&mut v, &mut r, ME, MARKER_MAX + 6, true);
        all.extend_from_slice(&got); // what the ring was given, in order
        check_runs(&got, &all, 1000);
        assert_eq!(runs(&got).len(), 2, "the head, one marker, the rest");
    }

    #[test]
    fn a_reader_lapped_while_it_reads_gets_a_marker_each_time_and_ends() {
        // Each chunk echoed with bytes of its own added (as a console server
        // could), so the ring's start gains on the reader: it is lapped
        // again and again, told each time, and still ends.
        let mut r = LogRing::<400, 8>::new();
        let mut all = bytes(0, 1000);
        r.write(&all);
        let mut v = View::<2>::new();
        let mut got = Vec::new();
        let mut buf = vec![0u8; MARKER_MAX + 6];
        for _ in 0..100_000 {
            let n = v.read(ME, got.len() as u64, &mut buf, src(&r)).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            for piece in [&buf[..n], &b"0123456789012345"[..]] {
                r.write(piece);
                all.extend_from_slice(piece);
            }
        }
        check_runs(&got, &all, 1000);
        assert!(runs(&got).len() > 2, "lapped more than once: {} runs", runs(&got).len());
    }

    #[test]
    fn a_marker_cut_by_a_small_buffer_moves_the_reader_past_the_stretch() {
        let mut r = LogRing::<300, 4>::new();
        r.write(&bytes(0, 400));
        let mut v = View::<2>::new();
        let mut buf = [0u8; 3];
        let mut got = Vec::new();
        for _ in 0..10_000 {
            let n = v.read(ME, got.len() as u64, &mut buf, src(&r)).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        // The head, the marker's first three bytes, then the held bytes.
        let mut want = bytes(0, 4);
        want.extend_from_slice(b"\n[b");
        want.extend_from_slice(&bytes(168, 232));
        assert_eq!(got, want);
    }

    #[test]
    fn a_read_at_0_starts_afresh_with_a_later_end() {
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 10));
        let mut v = View::<2>::new();
        assert_eq!(cat(&mut v, &mut r, ME, 4, false).len(), 10);
        r.write(&bytes(10, 5));
        assert_eq!(cat(&mut v, &mut r, ME, 4, false), bytes(0, 15));
    }

    #[test]
    fn two_readers_keep_their_own_ends() {
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 10));
        let mut v = View::<2>::new();
        let a = ME;
        let b = Reader { task: 7, uid: 1000, handle: 0 }; // the same task, another user (a server's remote users)
        let mut buf = [0u8; 4];
        assert_eq!(v.read(a, 0, &mut buf, src(&r)), Ok(4));
        r.write(&bytes(10, 20));
        assert_eq!(cat(&mut v, &mut r, b, 4, false).len(), 30);
        // a's end is still the one its first read found.
        let mut got = buf.to_vec();
        for _ in 0..100 {
            let n = v.read(a, got.len() as u64, &mut buf, src(&r)).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        assert_eq!(got, bytes(0, 10));
    }

    #[test]
    fn two_descriptors_of_one_task_keep_their_own_ends() {
        // One task, one user, two descriptors: what a peer's two fids, or a
        // program's two opens, look like.
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 10));
        let mut v = View::<2>::new();
        let a = Reader { handle: 101, ..ME };
        let b = Reader { handle: 102, ..ME };
        let mut buf = [0u8; 4];
        assert_eq!(v.read(a, 0, &mut buf, src(&r)), Ok(4));
        r.write(&bytes(10, 20));
        assert_eq!(v.read(b, 0, &mut buf, src(&r)), Ok(4), "b's read at 0 does not touch a's end");
        assert_eq!(v.read(a, 8, &mut buf, src(&r)), Ok(2), "a's end is still 10");
    }

    #[test]
    fn the_least_recent_reader_is_given_up_and_reads_on_with_a_new_end() {
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 10));
        let mut v = View::<2>::new();
        let (a, b, c) = (ME, Reader { task: 8, uid: 0, handle: 0 }, Reader { task: 9, uid: 0, handle: 0 });
        let mut buf = [0u8; 4];
        assert_eq!(v.read(a, 0, &mut buf, src(&r)), Ok(4));
        assert_eq!(v.read(b, 0, &mut buf, src(&r)), Ok(4));
        r.write(&bytes(10, 5));
        assert_eq!(v.read(c, 0, &mut buf, src(&r)), Ok(4)); // gives up a, the least recent
        // b kept its end of 10; a's next read finds a new one, the ring's 15.
        assert_eq!(v.read(b, 8, &mut buf, src(&r)), Ok(2));
        assert_eq!(v.read(a, 12, &mut buf, src(&r)), Ok(3));
    }

    #[test]
    fn an_empty_buffer_reads_nothing_and_changes_nothing() {
        let mut r = LogRing::<64, 16>::new();
        r.write(&bytes(0, 10));
        let mut v = View::<1>::new();
        let mut buf = [0u8; 4];
        assert_eq!(v.read(ME, 0, &mut buf, src(&r)), Ok(4));
        r.write(&bytes(10, 5));
        assert_eq!(v.read(ME, 0, &mut [], src(&r)), Ok(0));
        assert_eq!(v.read(ME, 8, &mut buf, src(&r)), Ok(2), "the end is still 10");
    }

    #[test]
    fn the_ring_s_error_is_passed_back() {
        let mut v = View::<1>::new();
        let mut buf = [0u8; 4];
        assert_eq!(v.read(ME, 0, &mut buf, |_, _| Err::<Read, _>("busy")), Err("busy"));
    }

    #[test]
    fn the_markers_read_as_written() {
        let mut out = [0u8; MARKER_MAX];
        let n = overwritten_marker(0, &mut out);
        assert_eq!(&out[..n], b"\n[boot log: 0 bytes overwritten]\n");
        let n = overwritten_marker(u64::MAX, &mut out);
        assert_eq!(&out[..n], b"\n[boot log: 18446744073709551615 bytes overwritten]\n");
        let n = dropped_marker(12, &mut out);
        assert_eq!(&out[..n], b"\n[boot log: 12 bytes not recorded]\n");
        let n = dropped_marker(u64::MAX, &mut out);
        assert!(n <= MARKER_MAX);
    }

    /// Every shape against the log as written: ring sizes, a log written in
    /// pieces, chunk sizes, echoed or not. What a reader gets is the log's
    /// own bytes at their offsets between the markers, ending at the end
    /// its first read found, and it always ends.
    #[test]
    fn every_shape_against_the_log_as_written() {
        fn run<const N: usize, const H: usize>() {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            for round in 0..150 {
                for echo in [false, true] {
                    let mut all = Vec::new();
                    for _ in 0..(round % 9) {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        all.extend_from_slice(&bytes(all.len(), (seed % (2 * N as u64 + 3)) as usize));
                    }
                    let end = all.len() as u64;
                    for chunk in [1, 2, 7, N, 3 * N, MARKER_MAX + 1] {
                        // A fresh ring each pass when echoed: the echo grows it.
                        let mut ring = LogRing::<N, H>::new();
                        ring.write(&all);
                        let mut written = all.clone();
                        let mut v = View::<3>::new();
                        let got = cat(&mut v, &mut ring, ME, chunk, echo);
                        if echo {
                            written.extend_from_slice(&got);
                        }
                        // A chunk shorter than a marker cuts it, so its count
                        // cannot be read back; the length still must end.
                        if chunk >= MARKER_MAX {
                            check_runs(&got, &written, end);
                        }
                        if !echo && all.len() <= N {
                            assert_eq!(got, all, "nothing overwritten reads whole");
                        }
                    }
                }
            }
        }
        run::<200, 40>();
        run::<150, 0>();
        run::<100, 100>();
        run::<300, 77>();
    }
}
