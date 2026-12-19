//! **A task's mailbox: one FIFO ring with a place kept for every sender**
//! (`docs/roadmap/roadmap-mailbox.md`).
//!
//! Until this crate, a mailbox was a ring of four refused to anyone once
//! full, and every program may send to the servers: one program sending as
//! fast as it could kept `fsd`'s full, and every other program's file
//! operations were refused (`make test-mailbox-flood`, 2026-12-19).
//!
//! The ring has `DEPTH` places for `SENDERS` senders, `DEPTH >= SENDERS`.
//! **A message is taken when, after it, the free places still number at
//! least the other senders with nothing queued** ([`Ring::admits`]). That
//! keeps one invariant, checked by every test: the free places are never
//! fewer than the senders with nothing queued. So a sender with nothing
//! queued always has a place, whatever the others have sent, and the
//! `DEPTH - SENDERS` places beyond those are shared, first come.
//!
//! Order is one FIFO across all senders: a message is taken out in the
//! order it was let in, whoever sent it. A sender's messages stay queued
//! after it is gone, and count against it until they are taken: `sshd`
//! takes a command's last output after the command exits, and the
//! kernel's `clear_mailbox` empties only the dead task's own ring.
//!
//! Senders are numbers below `SENDERS`; the kernel numbers tasks by slot
//! and its own ping as one more (D4 of the plan).

#![no_std]

/// A ring of up to `DEPTH` messages of type `T` from `SENDERS` senders.
pub struct Ring<T: Copy, const SENDERS: usize, const DEPTH: usize> {
    msgs: [T; DEPTH],
    from: [u8; DEPTH],
    head: usize,
    count: usize,
    /// How many of each sender's messages are queued.
    queued: [u8; SENDERS],
}

/// Why a message was not taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// No place this sender may use now: the shared ones are taken, and the
    /// rest are kept for senders with nothing queued.
    Full,
    /// Not a sender this ring counts.
    NoSuchSender,
}

impl<T: Copy, const SENDERS: usize, const DEPTH: usize> Ring<T, SENDERS, DEPTH> {
    const FITS: () = {
        assert!(SENDERS > 0 && DEPTH >= SENDERS, "a place for every sender");
        assert!(DEPTH <= u8::MAX as usize, "a sender's count is a u8");
        assert!(SENDERS <= u8::MAX as usize + 1, "a sender is a u8");
    };

    /// An empty ring, every place holding `fill`.
    pub const fn new(fill: T) -> Self {
        let () = Self::FITS;
        Ring { msgs: [fill; DEPTH], from: [0; DEPTH], head: 0, count: 0, queued: [0; SENDERS] }
    }

    /// How many messages are queued.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Whether a message from `sender` would be taken now: the free places,
    /// less the one it would use, still at least the other senders with
    /// nothing queued.
    pub fn admits(&self, sender: usize) -> Result<(), Refused> {
        if sender >= SENDERS {
            return Err(Refused::NoSuchSender);
        }
        let free = DEPTH - self.count;
        let others_waiting = (0..SENDERS).filter(|&s| s != sender && self.queued[s] == 0).count();
        if free > others_waiting {
            Ok(())
        } else {
            Err(Refused::Full)
        }
    }

    /// `msg` from `sender` at the back, if [`admits`](Self::admits) says so.
    pub fn push(&mut self, sender: usize, msg: T) -> Result<(), Refused> {
        self.push_with(sender, |place| *place = msg)
    }

    /// A message from `sender` at the back, written by `fill` into its
    /// place where it lies, if [`admits`](Self::admits) says so; `fill` is
    /// not called on a refusal. The place holds whatever was there before,
    /// so `fill` sets every part the reader will look at. For a large `T`
    /// (the kernel's 840-byte message) this spares a copy built on the
    /// stack (the review of #542).
    pub fn push_with(&mut self, sender: usize, fill: impl FnOnce(&mut T)) -> Result<(), Refused> {
        self.admits(sender)?;
        let at = (self.head + self.count) % DEPTH;
        fill(&mut self.msgs[at]);
        self.from[at] = sender as u8;
        self.count += 1;
        self.queued[sender] += 1;
        Ok(())
    }

    /// The oldest message and its sender, taken out.
    pub fn pop(&mut self) -> Option<(usize, T)> {
        self.pop_with(|sender, msg| (sender, *msg))
    }

    /// The oldest message taken out, `read` given its sender and the
    /// message where it lies, its answer returned.
    pub fn pop_with<R>(&mut self, read: impl FnOnce(usize, &T) -> R) -> Option<R> {
        if self.count == 0 {
            return None;
        }
        let at = self.head;
        let sender = self.from[at] as usize;
        self.head = (self.head + 1) % DEPTH;
        self.count -= 1;
        self.queued[sender] -= 1;
        Some(read(sender, &self.msgs[at]))
    }

    /// Every message dropped: the ring of a task that is gone.
    pub fn clear(&mut self) {
        self.head = 0;
        self.count = 0;
        self.queued = [0; SENDERS];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The invariant every state must keep.
    fn holds<const S: usize, const D: usize>(r: &Ring<u32, S, D>) -> bool {
        let empty = r.queued.iter().filter(|&&q| q == 0).count();
        let counted: usize = r.queued.iter().map(|&q| q as usize).sum();
        D - r.count >= empty && counted == r.count
    }

    #[test]
    fn one_sender_cannot_take_the_others_places() {
        // 12 tasks and the kernel, 4 shared: the plan's 17.
        let mut r: Ring<u32, 13, 17> = Ring::new(0);
        let mut taken = 0;
        while r.push(7, taken).is_ok() {
            taken += 1;
        }
        // Its own place and the four shared, no more.
        assert_eq!(taken, 5);
        assert_eq!(r.push(7, 99), Err(Refused::Full));
        for s in (0..13).filter(|&s| s != 7) {
            assert_eq!(r.push(s, 100 + s as u32), Ok(()), "sender {s} has its place");
            assert!(holds(&r));
        }
        assert_eq!(r.len(), 17);
    }

    #[test]
    fn three_flooders_leave_every_other_sender_a_place() {
        let mut r: Ring<u32, 13, 17> = Ring::new(0);
        for round in 0..10 {
            for f in [8, 9, 10] {
                let _ = r.push(f, round);
            }
        }
        assert!(holds(&r));
        for s in [0, 1, 2, 3, 4, 5, 6, 11, 12] {
            assert_eq!(r.push(s, 1), Ok(()), "sender {s}");
        }
        assert!(holds(&r));
    }

    #[test]
    fn order_is_one_fifo_across_senders() {
        let mut r: Ring<u32, 4, 6> = Ring::new(0);
        let sent = [(0, 10), (1, 11), (0, 12), (2, 13), (3, 14), (1, 15)];
        for (s, m) in sent {
            r.push(s, m).unwrap();
        }
        for want in sent {
            assert_eq!(r.pop(), Some(want));
        }
        assert_eq!(r.pop(), None);
        assert!(holds(&r));
    }

    #[test]
    fn a_taken_message_frees_its_senders_place() {
        let mut r: Ring<u32, 2, 3> = Ring::new(0);
        r.push(0, 1).unwrap();
        r.push(0, 2).unwrap();
        assert_eq!(r.push(0, 3), Err(Refused::Full), "the last place is sender 1's");
        assert_eq!(r.pop(), Some((0, 1)));
        assert_eq!(r.push(0, 3), Ok(()));
        // Sender 1's place is still kept, and now the ring is full.
        assert_eq!(r.push(1, 4), Ok(()));
        assert_eq!(r.push(0, 5), Err(Refused::Full));
        assert_eq!(r.pop(), Some((0, 2)));
        assert_eq!(r.push(0, 5), Ok(()));
        assert!(holds(&r));
    }

    #[test]
    fn a_gone_senders_messages_stay_until_taken() {
        // Nothing here knows a sender is gone: its messages are taken in
        // their turn, and its count with them.
        let mut r: Ring<u32, 3, 5> = Ring::new(0);
        r.push(2, 1).unwrap();
        r.push(2, 2).unwrap();
        r.push(0, 3).unwrap();
        assert_eq!(r.pop(), Some((2, 1)));
        assert_eq!(r.pop(), Some((2, 2)));
        assert_eq!(r.queued[2], 0);
        assert!(holds(&r));
    }

    #[test]
    fn clear_empties_and_forgets() {
        let mut r: Ring<u32, 3, 4> = Ring::new(0);
        r.push(0, 1).unwrap();
        r.push(1, 2).unwrap();
        r.clear();
        assert!(r.is_empty());
        assert_eq!(r.pop(), None);
        assert!(holds(&r));
        for s in 0..3 {
            r.push(s, s as u32).unwrap();
        }
    }

    #[test]
    fn push_with_fills_in_place_and_not_on_a_refusal() {
        let mut r: Ring<[u32; 2], 2, 2> = Ring::new([0, 0]);
        r.push_with(0, |m| m[0] = 7).unwrap();
        let mut called = false;
        assert_eq!(r.push_with(0, |_| called = true), Err(Refused::Full));
        assert!(!called, "fill called for a refused message");
        r.push_with(1, |m| *m = [8, 9]).unwrap();
        assert_eq!(r.pop_with(|s, m| (s, m[0])), Some((0, 7)));
        assert_eq!(r.pop(), Some((1, [8, 9])));
        assert_eq!(r.pop_with(|_, m| m[0]), None);
    }

    #[test]
    fn a_sender_past_the_count_is_refused() {
        let mut r: Ring<u32, 3, 4> = Ring::new(0);
        assert_eq!(r.push(3, 1), Err(Refused::NoSuchSender));
        assert!(r.is_empty());
    }

    #[test]
    fn with_no_shared_places_each_sender_has_exactly_one() {
        let mut r: Ring<u32, 3, 3> = Ring::new(0);
        for s in 0..3 {
            r.push(s, 0).unwrap();
            assert_eq!(r.push(s, 1), Err(Refused::Full));
        }
    }

    /// A random walk against a model: every push the rule takes keeps the
    /// invariant, a sender with nothing queued is never refused, the shared
    /// places are used before anyone is refused for want of them, and the
    /// order out is the order in.
    #[test]
    fn a_random_walk_keeps_the_rule() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut r: Ring<u32, 13, 17> = Ring::new(0);
        let mut model: [(usize, u32); 64] = [(0, 0); 64];
        let (mut mhead, mut mlen) = (0usize, 0usize);
        let mut serial = 0u32;
        for _ in 0..200_000 {
            let roll = next();
            if roll % 3 == 0 {
                let got = r.pop();
                let want = (mlen > 0).then(|| model[mhead]);
                assert_eq!(got, want);
                if mlen > 0 {
                    mhead = (mhead + 1) % 64;
                    mlen -= 1;
                }
            } else {
                // A flooder or two most of the time, anyone else sometimes.
                let s = if roll % 5 < 3 { 8 + (roll as usize >> 8) % 2 } else { (roll as usize >> 16) % 13 };
                let had_none = r.queued[s] == 0;
                let shared_free = 17 - r.len() > r.queued.iter().filter(|&&q| q == 0).count();
                serial += 1;
                match r.push(s, serial) {
                    Ok(()) => {
                        model[(mhead + mlen) % 64] = (s, serial);
                        mlen += 1;
                    }
                    Err(e) => {
                        assert_eq!(e, Refused::Full);
                        assert!(!had_none, "a sender with nothing queued was refused");
                        assert!(!shared_free, "refused with a shared place free");
                    }
                }
            }
            assert!(holds(&r));
            assert_eq!(r.len(), mlen);
        }
    }
}
