# The `/net/tcp` sender's persist timer: the plan

*Asked by Hans on 2026-12-14, after #528: the last of the three fixes the Pi
net arc left, and the one its roadmap item says to start with a rig. This
is the plan for `ROADMAP.md`'s "No zero-window persist timer" bullet (under
"Review findings against shipped code", the receive-path ledger), as far as
it concerns the `/net/tcp` sender. Six decisions for Hans are at the end,
each with a recommendation.*

**Status: done for `/net/tcp`, 2026-12-15 (#530), the board-to-board
run excepted.** Hans settled D1 to D6 as recommended on 2026-12-14
("Agree. Commence"). The rig failed on `main` as predicted (step 1) and
passes on the fix (steps 2 to 4); controls, each part of the fix removed
alone and each failing its own check, are listed in `make-targets.md`;
step 5 passed after every review round; step 6 ran on board A with the
Mac as the reader (board B had no shell with `/net`); step 7's records
are written. Five review rounds of #530 reshaped the close path; each
step below says what they changed.

## Why

TCP's receiver tells its sender how much room it has, the window. A reader
that stops reading (`dial ... | more`, paused on a key) fills its buffer
and advertises 0, and when it reads again it says so with a window update:
a bare ACK, which nothing retransmits. Lose that one segment and both ends
wait for ever. RFC 1122 4.2.2.17 makes the sender responsible: while the
window is 0 it sends a **probe** now and then, backing off, and the
receiver must answer each with its current window, so a lost update is
sent again as the answer to the next probe. A sender that probes may hold
a zero window as long as the receiver keeps answering.

`netd`'s `/net/tcp` sender (the `Wire` engine's send half, in `pump_dials`)
does none of this, and worse, it does not read the window at all:

- **The window is never parsed.** The dial engine's segment, `TcpSeg`
  (`programs/servers/netd/src/main.rs`), has `seq`, `ack`, `flags` and the
  payload's place, and no `window`. The server engine's segment has one;
  this one does not.
- **It sends whenever nothing is in flight**: `pump_dials`'s
  `Established | Closing` arm sends `min(slen, DIAL_MSS)` bytes (at most
  `DIAL_SBUF`, 512) once `inflight` is 0, whatever the peer said.
- **It counts a shut window as loss.** Each unanswered send is a try
  against `DIAL_DATA_TRIES` (8, `DIAL_RETX_WAIT` 12 ticks apart, about
  2 s), and then the slot is `Closed`, cut, **with nothing sent to the
  peer**, so the reader's `dial` learns of it only by 10 s of silence.

What that does, recorded in `ROADMAP.md` (the second review of Pi net
step 10b, 2026-12-09): a board's `/net/tcp` sender writing to another
board's `dial ... | more`, paused, gives up after about 2 s, and the
reader's `dial` exits 1 with a short file. Before step 10b it was the
same by another road (the receiver dropped what did not fit and the tries
ran out). Step 10b fixed the **receiving** half: a `/net/tcp` connection
that advertised 0 resends its update until its peer sends again
(`Wire::owes_window`), because its peer may be `netd`'s own server, which
has no persist timer either. The sending half is this plan.

**Why a rig first, and why one is possible now.** The last attempt at
`netd`'s TCP hardening, persist timer included, was abandoned after ten
review rounds in one day found about fifty defects, six of them
regressions of its own ("Why the fix was abandoned rather than repaired",
under the same ledger item). Every change rested on reading, because no rig
could make a segment go missing or a window stay shut: SLIRP loses
nothing. That is no longer true. **`make test-net-dial` runs the guest's
NIC on a QEMU socket netdev whose far end is the Python script**, which
builds and reads every frame itself (its check 11 ignores two window
updates as if lost and sends no probe). The same peer can advertise a
small window, hold a zero one for a minute, answer a probe or not, and
check every segment the guest sends. So step 1 is that rig, run against
`main` until it fails for the reasons above, before a line of the fix.

## What it will look like

The decisions below change the details. As recommended:

- `TcpSeg` carries the window, and `Wire` keeps the peer's last one
  (`snd_wnd`), taken from every acceptable segment with an ACK, an ACK
  equal to `snd_una` included (a window update acknowledges nothing new,
  and today's ACK arm looks only at a `seq_gt(s.ack, c.snd_una)`).
- The sender sends `min(slen, DIAL_MSS, snd_wnd)` and nothing while
  `snd_wnd` is 0.
- With data to send, nothing in flight and `snd_wnd` 0, the connection is
  **persisting**: it sends a zero-length probe at `snd_una - 1` (the
  keepalive shape, which `netd`'s own receiver already answers with an
  ACK carrying its window, since 2026-11-12) on a backing-off schedule,
  and no try is counted against `DIAL_DATA_TRIES`. Any segment from the
  peer showing room ends it.
- The schedule and its two bounds (D2, D3) are a pure function in
  `dialslots`, host-tested like the slot rules there, so `netd` asks
  "probe now, wait, or give up" and every answer is walked on the host.
- A give-up is a cut (`Wire::cut_short`, the slot reads `Reset`) **and a
  RST to the peer** (D4), so the far reader is told at once.
- Only the `/net/tcp` table does this (D1): the code is behind `Wire`'s
  `F` parameter, as the honest window and its resend are.

## Steps

Each step has a check that can fail; a step is done when its check passes
and a control showed the check fail without it.

**Step 0. The decisions. Done 2026-12-14:** D1 to D6 as recommended.

**Step 1. The rig, failing on `main`. Done 2026-12-14.** On `main`'s
`netd`, checks 1 to 5 failed, each for its stated reason: 256-byte
segments (`pour` writes 256 at a time, and the sender sends each write as
it comes) into a window of 100; no probe and nine data segments into the
zero window, the first and `DIAL_DATA_TRIES`' eight, the connection cut at
about 2 s and `pour` saying `poured 1536 stopped Reset`; nothing to resume;
no RST in runs B and C. Check 6 and the fault check passed. Checks 4 and
5 fail on `main` for the RST alone, so they are evidence for D4 and guards
for the bounds. A new probe mode and a new target.

- `dialprobe pour <port> <bytes>`: clone, `announce <port>`, take one
  connection from `listen`, write `<bytes>` of a known pattern to its
  `data` (a write takes what fits in `DIAL_SBUF` and says how much, so it
  loops), print `dialprobe: poured <n>` and its exit status's reason, read
  `status` at the end and print it, `close`. A listener, so the board run
  (step 6) can use it as is.
- `scripts/test-dial-persist.py`, `make test-dial-persist`: one boot on the
  socket netdev, the frame helpers taken from `test-echo-reply.py` as
  `test-net-dial.py` takes them. The guest runs `dialprobe pour 9400
  65536`; the script connects and is the reader. The checks:
  1. **The window is honoured.** The script advertises 100: no data
     segment from the guest is longer than the window last advertised.
  2. **A zero window is held, not given up.** The script advertises 0 and
     holds it for 60 s, answering each probe with 0. The guest sends
     probes, spaced as D3 says, no data into the window, no RST; the slot
     stays `Established`.
  3. **A lost update is recovered by a probe.** The script then opens the
     window by answering a probe only, never with an update of its own:
     the guest must resume within one probe interval, and all 65536
     bytes must arrive in order, byte for byte, and `pour` exit 0.
  4. **A dead reader is given up on.** A second run where the script
     stops answering anything once the window is 0: the guest gives up
     within D3's bound, sends a RST (D4), and `pour` reads `Reset`.
  5. **The cap.** A third run where the script answers every probe with
     0 for longer than D2's cap: the guest gives up at the cap, RST, and
     `Reset`. (About five minutes if D2 is taken as recommended, so this
     check runs last and the target's line says how long.)
  6. No server called wedged or restarted, no fault line.
- **Run against `main`, the control that comes first**: checks 1 to 3
  must fail there, for the stated reason (a 512-byte segment into a
  window of 100; the slot `Closed` about 2 s into the zero window; the
  bytes short), and the output is recorded in the step's commit.
  Checks 4 and 5 may pass on `main` by accident (it gives up on
  everything) and are guards for the fix, not evidence of the defect.
- Recorded in `docs/testing/make-targets.md` and the `CLAUDE.md` list.

**Step 2. Read the window. Done 2026-12-14.** `TcpSeg.window`,
`Wire::snd_wnd`, the sender bounded by it. Check 1 passes; control: the
bound removed fails it. **Found in the writing:** the shut a full receiver
makes, which is the board's (a `netd` reader with no room ACKs the old
sequence number with 0 and keeps none of the segment), leaves the sender
with bytes in flight, and it retransmitted them as tries into the shut
window. Not retransmitting while the window is 0, and probing instead, is
part of this step, and run A of the rig now shuts its window that way;
runs B and C shut it with nothing in flight. (The first version took the
bytes back into the send buffer, a rewind of `snd_nxt`; the first review
of #530 showed a later ACK of those bytes could then pass `snd_nxt`, and
it went. Leaving them in flight moves no sequence number.)
**The first review of #530 also found** that the idle reap, 12 s on the
`/net/tcp` table, freed a waiting connection whose client had gone quiet,
since probes 16 and 30 s apart leave it idler than that; a persisting
slot is now the timer's to end (`dialslots::Life::persisting`). And the
give-up RST went at `snd_nxt`, where an RFC 5961 stack only challenges
it; it now goes at `snd_una`, and the rig reads the RST's sequence number
and has a run D, a reader that never acknowledges. Run with `pour` napping,
the rig then found a cut slot freed by the idle reap before its sleeping
client could read `Reset`: a cut slot is now not empty to the reap while
a task holds it (`dialslots::Life::cut`), kept until the task closes it,
exits, or the five-minute backstop. **The second review of #530** found
the FIN give-up resetting a peer that had ACKed our FIN and was only
slow to close its own half (a RST now only while our FIN is
unacknowledged, and check 3 holds the half open 5 s), a retransmit not
bounded by the window, a persist timer surviving between two waits, and
no SND.WL1/WL2 order on the window; the last three no run reaches. **The
third review of #530** found a lost ACK of our FIN reset a peer that had
everything (the FIN is now resent first, and netd's loop keeps its timer
while it is unacknowledged, which it did not), a reader reopening by a
byte and refusing it held its slot for ever (the tries now reset only on
progress; run E), and the reap's own close kept slots five minutes (only
a give-up's or the peer's cut now does). **The fourth review** found a
failed connect's slot also kept five minutes (now only a give-up or the
peer's RST owes a `Reset`, `Wire::owes_reset`) and no FIN-WAIT-2: the
peer's FIN, after ours was ACKed, was never ACKed (now `DIAL_FIN_WAIT`,
10 s; check 3 requires it). **The fifth review** found the reap's close
still kept five minutes when the dead peer's FIN went unanswered (a
give-up owes a `Reset` only if it is the cut), the FIN resend reaching
the remote and session tables (now `/net/tcp`'s alone, D1), and no RST
at the FIN wait's end with the peer's bytes unread; none of the three is
reached by a run. It also found, older than this plan, that a peer's FIN
with bytes still queued loses them: on `docs/ROADMAP.md`'s ledger.
Thirteen controls, all failing their own check; step 5's rigs passed
again.

**Step 3. The persist timer. Done 2026-12-14.** The persisting state, the probe, the
schedule from `dialslots`, no tries counted while the window is 0, resume
on any segment that shows room. Checks 2 and 3 pass; `dialslots`'s host
tests walk the schedule (every count, every clock, both bounds); controls:
the probe not sent fails check 3, the tries still counted fails check 2.
**Found in the writing:** `netd`'s loop blocks in `NET_WAIT` with no
timeout unless a connection has bytes in flight, and a persisting one has
none, so the probes would have waited for some other frame to wake it.
`Wire::persisting` is the one definition, used by the pump and by the
loop's timer test both.

**Step 4. The bounds and the RST. Done 2026-12-14.** Give-up on D3's unanswered probes and
on D2's cap, each a cut with a RST, and the RST also on the existing
give-ups of a synchronized connection (`DIAL_DATA_TRIES`, our FIN
unanswered). Checks 4 and 5 pass; controls: each bound removed in turn
fails its check.

**Step 5. Nothing else moved. Done 2026-12-14, and again after each
review of #530:** `make test`, `test-net-dial` (check 11 included),
`test-dial-download` and `test-async-rmount` (all six boots) passed;
`check-stack-chains` left `netd`'s margin at 33,392 bytes, as before the
change, and `check-supervised-images` passed. The plan, as written:
`make test`, `make test-net-dial` (check
11 above all: the receiver's resend stays, for peers that do not probe),
`make test-dial-download`, `make test-async-rmount` (the remote and
session tables share `Wire`; they must not change), `make
check-stack-chains` and `make check-supervised-images`: `netd` has
overflowed its stack twice, and the abandoned branch took `fetch`'s path
to 32,272 of 32,768 bytes, so the frame is measured, not assumed.

**Step 6. The board. Run 2026-12-15, the Mac as the reader** (`testing-pi4.md`
has the record): a reader paused 60 s on board A's `pour` got all
1048576 bytes right after it; a reader made dead by pulling the Mac's
cable was given up on with a RST 3 min 14 s after the pull, the time the
schedule gives, and A's slot came back. **Board to board not run:** a
remote run on B has no `/net`, and B had no shell of its own; a keyboard
and screen on B would run it. The plan as written: two Pi 4s on the switch. Board A runs `dialprobe
pour 9400 1048576`; board B runs `dial /net 192.168.77.2 9400 | more`,
pauses on the first screen for a minute, then reads to the end, and a
second run through `| wc -c` counts it. Then B's reader killed mid-pause:
A's slot must come back within D3's bound. The board is the only peer
here that is not our own code at both ends: the Mac's TCP is the other
foreign observer, and a Mac reader paused on `nc` is worth a run too.

**Step 7. The records. Done 2026-12-15.** `ROADMAP.md`'s bullet closed (the `/net/tcp`
half; the server engine's stays, D1), the changelog, the journal,
`testing-pi4.md`.

**Done when** the rig's checks pass with each control recorded, and on two
boards a `dial | more` paused for a minute resumes and ends with every
byte, and a killed reader's slot comes back.

## Decisions for Hans

**D1. Scope: the `/net/tcp` sender only.** *Recommended.* The plan
changes `Wire`'s sender behind its `F` parameter, the `/net/tcp` table
alone. The remote and session tables send to another `netd`'s export,
whose receiver advertises its fixed window and never 0, so they gain
nothing and risk the change; they stay as they are. **`netd`'s server
engine** (`TcpConn`: the HTTP server and the 9P export) has the same gap
the other way round, and a paused HTTP reader is reset by its 30 s reap,
but it is the older engine with the abandoned branch's history, and a
different sender (congestion window, go-back-N, `rewind_to`). It gets its
own plan after this one, on this one's rig. *Alternative:* both engines
in one plan, which is the scope that was abandoned.

**D2. How long a zero window may hold a slot: five minutes.**
*Recommended:* a connection whose peer has answered every probe with 0
for `dialslots::HELD_IDLE_TICKS` (five minutes, the backstop the idle
reap already uses for a quiet held slot) is cut, with a RST. The table has
three slots, and a peer that answers and never reads would otherwise hold
one for the boot, which is what the abandoned branch's persist timer did
(it "removed an existing bound"). One number for both backstops. A reader
paused longer than five minutes loses its connection and is told so.
*Alternatives:* no cap, which RFC 1122 permits but three slots cannot
afford; or a shorter one (a minute), which cuts readers who only went for
coffee.

**D3. The probe schedule, and a reader that stops answering.**
*Recommended:* the first probe one second after the window shut, then
doubling (1, 2, 4, 8, 16 s) up to 30 s apart; given up on after **six
probes in a row with no answer** (about a minute and a half after the
window shut, as built: the probes at 1, 3, 7, 15 and 31 s, the sixth at
61 s, and its 30 s wait), a cut with a RST. A
reader whose machine died answers nothing, and a minute is well inside the
five-minute cap and long enough for a peer slowed by its own load.
*Alternative:* count unanswered probes against `DIAL_DATA_TRIES` as data
is counted now: eight tries 12 ticks apart is about 2 s, which a busy
board's reader can miss.

**D4. A give-up tells the peer: a RST.** *Recommended:* every give-up of
a synchronized `/net/tcp` connection (unanswered data, unanswered probes,
the cap, our FIN unanswered) sends a RST, so the far reader reads `Reset`
at once (since #528) instead of waiting out `dial`'s 10 s of silence.
Today every give-up is silent. *Alternative:* stay silent and let the
reader's silence bound do it.

**D5. The probe's shape: zero-length, at `snd_una - 1`.** *Recommended:*
an old sequence number with no data, which every receiver must answer
with an ACK carrying its window (RFC 793), the shape Linux sends when
nothing fits, and the one `netd`'s own receiver already answers. It moves
no data, so nothing in `inflight` or `sbuf` changes. *Alternative:* the
RFC's other shape, one byte of new data past the window, which carries
data when the window has opened but makes a probe a send to account for.

**D6. A small window is honoured, with no sender-side silly-window
avoidance.** *Recommended:* send what the window allows, however little.
Our sends are at most 512 bytes, and a `netd` receiver already advertises
0 under half its buffer (step 10b), so the tiny-segment case comes only
from a foreign receiver offering a sliver, and the cost there is a few
small segments. *Alternative:* RFC 1122's sender rule (send only a full
segment, or half the largest window seen, or the last of the data), which
is more state for little gain at these sizes.
