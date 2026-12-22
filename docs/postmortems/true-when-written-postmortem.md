# True when written

*A process retrospective, the twenty-ninth, covering 2026-09-03 and extended
through 2026-12-21. Five PRs, no new subsystem, and four defects that were all
the same defect: a statement that was correct on the day someone typed it, and
stopped being correct without anyone touching the file it lived in. The later
sections, each dated, add the variants found since: claims false on arrival, a
duplicated constant guarded by a comment, a claim of unreachability that
removed its own test, an authority that was already wrong, a diagnosis written
before its dump was read, a comment that named its own expiry, a limit's
"unreachable" made false by globbing, a comment falsified by a later
commit of its own pull request, a rig outside the suite reading a line
the suite's own change rewrote, a defect written down without reading
the code that would have produced it, a guard deleted as doing nothing
on a premise that held for one of its paths, claims a move left behind,
and a heuristic that one platform had already falsified and a vendor's
update falsified loudly, and a recommendation taken from records the
board's newest log had overtaken, and a prediction from a store the board
never had, and a roadmap item asking for what was already built, and four
sentences about a device no emulator has, each written from memory or from
an argument and none from the file it was about, and a comment on a wait
that said it looked first, which it never had, and a false comment I
built a line of code on, and a module doc promising an erasure its code
did not do.*

The previous day's retrospective
([`blind-instruments-postmortem.md`](blind-instruments-postmortem.md)) had the
spine *the observer is a check too, and it is the one nobody mutates*. The one
before it ([`repairing-the-repairs-postmortem.md`](repairing-the-repairs-postmortem.md))
found, among other things, a `rm -rf` guarded by a comment asserting the path
was safe, and drew the rule **a claim in a comment is not a check**.

This is the sequel to that rule, and it moves one step in a direction that is
harder to defend against:

> **THE COMMENT WAS TRUE WHEN IT WAS WRITTEN. THAT IS THE PROBLEM.** A claim
> that is wrong on arrival can be caught by anyone who reads it carefully. A
> claim that is *right* on arrival cannot — it passes every review it will ever
> get, and then some unrelated change in some other file makes it false, and
> nothing anywhere fails.

The `rm -rf` comment was wrong the moment it was typed. Every claim below was
accurate, defensible, and worth writing. One of them was falsified **four and a
half hours later**.

---

## The four

### 1. "A later phase concern" — which arrived the same afternoon

`ulib::fs_mv` resolved both of its paths through the namespace and then
dispatched on the *source's* target, handing that server the destination's
string. Above it:

```rust
// Both paths resolve through the namespace; in Phase 0 every binding is
// tree 0, so a cross-tree move can't arise yet (a later phase concern).
```

Correct, carefully reasoned, and explicit about its own scope — the good kind of
comment. It was written in `fce52d1`, *cluster: Phase 0 step 0c — per-task
namespaces + bind*, at **12:06 on 2026-08-25**.

`a9e7342`, *cluster: Phase 1 step 1c — the remote-mount client*, landed at
**16:37 the same day**. Four and a half hours. The "later phase" the comment
deferred to was the next commit series of the same afternoon, and `/proc` and
multi-mount followed within days.

The consequence sat there for nine days. `mv /F.TXT /mnt/a/NEW.TXT` renamed the
file to a **local** `/NEW.TXT`, left the remote mount untouched, and **exited
0**. No `NP_MV` ever reached the peer. The file was not where the user asked it
to go and nothing said so.

It was found on 2026-09-03 only because an unrelated fix — making a test peer
answer `FS_ERR_NOT_FOUND` instead of a generic error — unblocked the path that
had been reaching it. Before that, `mv`'s destructive-overwrite guard stopped on
"cannot tell whether the destination exists" and never got as far as the bug.
**A second defect had been standing in front of the first one, hiding it.**

### 2. A filename rule that a feature removed

The shell's error table rendered `FS_ERR_INVALID_NAME` as:

```
invalid name (must fit this kernel's 8.3 short-name subset)
```

True when written on **2026-08-17**, when the collapsed `FS_ERROR` sentinel was
split into specific codes. FAT32 could only create 8.3 short names, so telling
the user that is exactly right.

**2026-08-27**: `959a984`, *fsd/fat32: create long filenames (LFN write), not
just read them*. From that commit on, a name that does not fit 8.3 gets a
generated short alias beside its LFN entries. The restriction was gone; the
message describing it was not.

Ten days to falsification, seventeen to discovery — and it would still be there
if it had not been sitting next to something else being fixed.

### 3. A documented recipe that a client outgrew

`scripts/np9p_server.py` is a host-side 9P server whose docstring shows the
guest commands it supports:

```
mount -r 10.0.2.2:5641 /mnt/a
ls /mnt/a
cat /mnt/a/HELLO.TXT
```

Correct on **2026-08-25**, when the peer was written. `ls` at that point called
only `fs_list_dir`.

**2026-08-27**: `3cf79d1` gave `ls` its `-l` form and `54a9b01` gave it file
operands — and with them a call to `fs_stat`, so `ls` began stating a named
operand before listing it. The peer implemented no `NP_STAT`. From that day
`ls /mnt/a` failed, while `cat` under the same mount kept working.

Nothing in that story is a mistake. `ls` was right to grow the feature; the peer
was adequate for the recipe it documented on the day it was written; the recipe
was accurate. **The falsifying change was in `programs/fileutils/ls/`, and the
claim it falsified was in `scripts/`.**

It cost a full debugging session on 2026-09-03, and worse: it was recorded in
the roadmap for three days as a *guest-side path-resolution bug* — "probably an
empty path where the server expects `/`" — a diagnosis that was wrong in both
of its parts and would have sent the next reader into `resolve_ns`.

### 4. Mine, and it was never true at all

Two of the day's own claims, written by me while fixing the three above.

The wire-constant checker excludes some names deliberately. I added:

```
# NOT checked either: STAT_INFO_LEN's field OFFSETS. Only np9p_server.py
# spells them ... so there is no second declaration to compare, same as
# NP_MAC_LEN above.
```

Both halves false, and not by expiry — **false on arrival**. The script compares
each peer to the Rust crate, not the peers to each other, so one peer spelling a
name is sufficient; and `NP_MAC_LEN` is excluded for an unrelated reason (Rust
does not declare it at all). Adding the four offsets took one line and caught a
mutated offset immediately.

Then, having been corrected on that, I wrote in its place:

```
# NOT checked, and genuinely unpinnable as this script stands: STAT_FLAG_DIR
```

Also false. The bit was invisible because the script's patterns matched `usize`
and a literal, while the constant is `u32` and `1 << 0`. **The script's reach is
a property of the script.** I had recorded a limitation of my own tool as a fact
about the thing it was failing to see, in the sentence immediately following a
correction for doing that. Two regex lines per language fixed it.

There is also a smaller one of the same shape: the checker's `PEER_BASELINE`
carried prose saying "today the client spells 6 of these names and the server
4". The server had gone to 6 on **2026-09-01**, two days earlier. I then raised
both numbers again on 09-03 **without reading the sentence eight lines below the
value I was editing**.

---

## The mechanism: the falsifying edit is in a different file

Every one of these was falsified by a change somewhere else:

| the claim | lives in | falsified by a change in |
|---|---|---|
| "a cross-tree move can't arise yet" | `ulib/src/lib.rs` | `ninep-abi`, `netd`, the shell (remote mounts) |
| "must fit 8.3" | `programs/shell/src/main.rs` | `programs/servers/fsd/src/fat32.rs` |
| "`ls /mnt/a`" in the usage block | `scripts/np9p_server.py` | `programs/fileutils/ls/src/main.rs` |
| "the server spells 4" | `scripts/check-wire-constants.py` | `scripts/np9p_server.py` |

That single fact explains why none of the three defences this project relies on
caught any of them:

- **The compiler cannot see it.** Every one is a string or a comment. The code
  around them kept compiling perfectly, because the code was never the problem.
- **Tests cannot see it.** There is no test that a comment is true. The `mv` case
  had a *behavioural* consequence and still no test failed, because no test
  moved a file across a mount — the feature the comment said could not exist.
- **Review cannot see it.** A reviewer reads a diff. The diff that falsifies the
  claim **does not contain the claim**. The Phase 1c commit that broke `fs_mv`'s
  comment does not touch `fs_mv`; a perfect review of it would not have looked
  at the line it invalidated.

This is what makes the class different from the ones the last three
retrospectives covered. A check that cannot fail is at least *present* at the
place where it matters. An expired claim is present at a place that nobody has
any reason to visit.

---

## Two species, needing different answers

They are not all the same problem.

**Expired truths** (cases 1–3, and the baseline prose). Correct when written,
falsified later, by someone else, elsewhere. The author did nothing wrong. No
amount of care at writing time prevents these, because at writing time there is
nothing to catch.

**Never-true claims** (case 4). Wrong on arrival, and plausible enough to
survive. These *are* preventable at writing time, by the ordinary discipline of
checking a claim before making it — the same discipline as writing a test that
can fail. Both of mine took under a minute to disprove once anyone tried; nobody
tried, including me, and I wrote the second one immediately after being
corrected on the first.

Worth separating because the second species is the embarrassing one and the
first is the dangerous one, and conflating them leads to the wrong remedy —
"read more carefully" does nothing for a comment that was accurate when read.

---

## Duplication as an accidental detector

The one case found by anything resembling a system was the 8.3 message, and the
detector was **duplication**.

The shell keeps its own copy of the error-message table because it has its own
filesystem layer and cannot share `ulib`'s. That is normally a hazard, and this
project has written about it as one. But when the two copies were laid side by
side — for an unrelated reason, while fixing `ls` — they disagreed, and the
disagreement is what exposed the stale message. The shell was also missing two
codes entirely.

**Two copies of a claim are a poor cross-check, but they are not zero, provided
something ever compares them.** Nothing did; a human comparison happened by
accident.

The contrast with constants is exact and uncomfortable. Wire *constants* have a
comparer: `scripts/check-wire-constants.py` reads three implementations and
fails when they disagree — and over the day it grew from 12 to 27 names,
catching every mutation aimed at it. Wire *prose* has nothing. The same day's
constant drift was caught mechanically in under a second; the same day's prose
drift was caught by luck, days late, three separate times.

---

## A related shape, earned two days later: the guard that stopped at one sibling

*Added 2026-09-03, after three more instances turned up in the same window.*

Case 4 above records that I wrote a lesson — *repairing one half of a pair is
not repairing the pair* — and that a review showed the history did not support
it for the case I had attached it to. That correction stands: the peer was
adequate when written, and a client grew a dependency.

But the lesson itself turned out to be real. I had simply claimed it before
earning it, on the wrong evidence. Three genuine instances appeared within two
days:

- **`ls` alone never called `ulib::fs_error`.** Every other command under
  `programs/fileutils/` rendered its errors through the shared helper, which
  distinguishes every `FS_ERR_*` the servers can return; `ls` hardcoded
  `"no such file or directory"` for all of them. A helper existed and one
  caller did not use it. (Deliberately no counts here: both the number of
  commands and the number of codes changed within a day of this being written,
  and a rotting number in *this* document would be a poor joke.)
- **`ls` alone never exited non-zero.** One `exit` call in the whole file,
  `exit(0)`, where every sibling exits 1 on failure. Same command, second
  instance, found separately.
- **`net_call` retried `MSG_ERR_DENIED`; `np_remote` and `np_netlocal` did
  not.** The retry carried a comment naming the hazard — "the brief
  delegation-not-yet-applied window" — and that comment was *true*, and scoped
  to the one function it sat in, while the window itself is a property of
  **every** call to `netd` from a spawned program. Two of the three callers
  raced. That was the residual half of the flake this project had been
  recording as a TCP problem for weeks.

The shell's duplicate error table, in the section above, is a fourth of the
same family — a copy that drifted rather than a caller that abstained, but the
same failure to travel.

**What connects it to the rest of this document** is scope. `net_call`'s
comment is a correct statement about a hazard, written in one of the three
places the hazard applies. Nothing is false; nothing expires. The *claim* is
local and the *condition* is global, and they diverge in silence exactly the
way a true-when-written comment does — because the thing that would reveal the
mismatch is, again, an edit in a different file: the sibling that was written
later, or the caller that was never revisited.

**The practical form.** A fix lands where the bug was *observed*, not
everywhere the bug is *possible*, and nothing marks the difference. So when a
guard, a retry or a shared renderer is added, the question is not "does this
fix the failure" but **"how many places could have this failure, and how would
I enumerate them?"** — which is answerable mechanically, and was in
every case here. `grep -c 'ulib::fs_error' programs/fileutils/*/src/main.rs`
returned a zero for exactly one command (it returns none now). Listing every
`MSG_CALL` to `NET_TASK` and asking which of them retried `DENIED` returned two
of three. Neither took a minute, and neither is prompted by the diff in front
of you — which is the whole difficulty: the question has to be asked
deliberately, because nothing in the change you are making raises it.

The fix for the third instance is the one to imitate: the retry now lives in a
single `net_msg_call` that all three callers share. A fourth caller cannot
reintroduce it, because there is no longer a version of the code that omits
it — [`unspellable-postmortem.md`](unspellable-postmortem.md)'s *make the wrong
thing unspellable, not un-grepped*, applied to a hazard rather than to a
privilege.

## The shape at its largest, earned a day later: a public copy, twelve days stale

*Added 2026-09-04, from a housekeeping pass that went looking for something
else entirely.*

Every case above is a claim inside the repository, falsified by an edit to
another file in the same repository. The largest instance of the shape is not
in the repository at all — it is **served to the public**.

`docs/` is a GitHub Pages site, and `docs/site/` is 23 hand-written HTML pages
abridging documents under `docs/`. Nothing generated them, so nothing noticed
when a source moved on and its page did not. The site **froze on 2026-08-23**.
Twelve days later it was still presenting v0.17.0 as current, with two releases,
twelve merged PRs, a closed frontier item and this postmortem absent from it —
and the pages themselves read as confident and finished, because they were true
when written.

That is the same mechanism as the four cases above, with two aggravations. The
distance between the claim and the edit that falsifies it is now a **file
format** as well as a file: no compiler, test, grep or review crosses from
`manual.md` to `manual.html`. And the audience is external, so the cost is not a
developer misled for an afternoon but a stranger given a wrong answer for as
long as nobody looks.

**The detector had to be built carefully, and the obvious version would have
been born green.** The natural check is "is the source's last commit newer than
the page's?" — and dates fail here twice over:

- **A repo-wide mechanical edit levels them.** The same day, a
  `roadmap.md` → `ROADMAP.md` rename rewrote all 23 pages and all their sources
  *in one commit*. Anchored on the current history, a date-based check would
  have reported every page fresh on the day it was written — a green signal
  produced by the rename, not by the site being current.
- **Dates are too coarse to see a same-day edit.** Comparing last-commit dates
  found 7 stale pages. Comparing the source **blob hash** each page was written
  against found **9**. The two dates missed had a matching date and 19–20
  changed lines each, one of them an entire *"this section's premise is now out
  of date"* block that had never reached the public page — a correction that had
  itself gone stale in copy.

So the check records the exact blob each page was abridged from. The cost is the
opposite error: a mechanical edit applied to *both* sides still changes the
blob, and reports a page that is genuinely in sync. That happened at exactly one
page (two lines, both the rename). It was diffed rather than assumed, confirmed
in sync, and re-stamped alone. Over-reporting in that direction is the safe one,
and saying which direction a check errs in is part of specifying it.

Two things this adds to the rules above rather than restating them:

- **A copy in another format is the same claim, with every detector removed.**
  The `duplication as an accidental detector` section notes that two copies
  disagreeing is what exposed the 8.3 message. That only works when something
  *lays them side by side*. Across a format boundary nothing ever does, so the
  duplication stops being an accidental detector and becomes a pure liability.
- **A detector for staleness can itself be stale-by-construction.** The
  date-based version would have passed on the day it was written, for a reason
  that had nothing to do with the property it claimed to check — the exact
  failure [`blind-instruments-postmortem.md`](blind-instruments-postmortem.md)
  is about, reached by a different road. It was caught only by asking what a
  known-stale page *should* produce and finding the answer was "green".

The check is `scripts/check-site-freshness.py` (`make check-site`), verified by
mutation: a changed source flags its page, an unregistered page under
`docs/site/` fails the manifest, and a manifest entry whose file is gone fails
too. The nine stale pages are not fixed by it and were not fixed that day — see
[`ROADMAP.md`](../ROADMAP.md). It is deliberately outside `make test` until they
are, because a suite that is permanently red teaches people to ignore it, which
would end with the detector as stale as the thing it detects.

## The variant that needs no time at all: false on arrival (2026-09-05)

*Added from the fid-verbs arc — seven PRs and three review rounds on one
twenty-line hunk.*

Everything above is a statement that **was** true and stopped being true. That
framing has a comfortable implication: the author was right, time did the
damage, and the remedy is detection. A day of writing claims under review
produced the harsher variant. **Most of the day's false statements were false
the moment they were typed**, by the person typing them, about code they had
just written and were looking at.

Four, all caught by review rather than by any check:

- **A docstring asserting the opposite of the dispatch beneath it.** The host
  peer's module note was rewritten to say the five fid verbs now answer "no
  such verb". They answered `FS_ERR_READ_ONLY`, because the refusal above them
  tested a *range* (`NP_BASE..NP_LIMIT`) that contains them. The file's own
  text already warned that nothing compared the prose to the chain.
- **Arithmetic invented to support a story.** A fixture comment asserted
  `1960 = 4 × 512`, "exactly `MAX_CONNS`". It is 2048, and the read is five
  round trips, not four. The tidy account built on it — a teardown bug passing
  because the fixture stopped one chunk short — described a coincidence that
  does not exist.
- **A diagnosis contradicting a measurement in the same file.** A new bug
  record blamed slot exhaustion. Twelve hundred lines further down, the same
  document already carried a measured table attributing that exact failure to
  the supervisor's wedge timer, with a round-trip cost and a 7-of-7 failure
  rate.
- **"Harmless … unchanged"**, written about a change that moved which party
  tears a TCP connection down.

**Why this is a different problem from the four above, and why detection does
not help.** A statement that rots can be caught by comparing it to the thing it
describes: that is what a blob-hash check, a self-test against a verb table, or
a duplicate that disagrees will do. A statement that is *born* wrong is
consistent with nothing, because it was never checked against anything — it was
written in the same motion as the code, from the same understanding, and it
inherits that understanding's errors exactly. The author is the worst available
reviewer of it, and was, four times in one day.

**The progression across three reviews is the finding.** Round one found a real
defect. Round two found a real defect *and* the invented arithmetic. Round three
found **no code defects at all** — only claims: a prerequisite marked DONE that
covered one of two read paths, with the second (`cpu`'s `NP_RUN` stream) unable
to follow because it carries no length prefix; a comment describing behaviour
the same pull request had just removed; and an "it is not hypothetical"
justification for a branch that no rig in the tree can reach.

That ordering is not luck. The code converged because it was executed —
compiled, booted, byte-compared against a file. The claims did not converge,
because nothing executes a claim. **By the third round the defects had migrated
entirely out of the code and into what had been said about it**, and they were
still arriving at the same rate.

Two things follow, and neither is a detector:

1. **A claim written beside new code has the defect rate of new code, and none
   of its verification.** It should be reviewed as code, not read as
   documentation — which is an argument for review specifically, over any
   check that could have been automated.
2. **The claims that survive are the ones that name their own limits.** The
   comments from this day that no review touched are the ones that said what
   they could *not* do: "this arm is unexercised by any rig in the tree",
   "verified by construction rather than by test", "the HTTP path cannot be
   tested because `fetch` hardcodes port 80". A hedge is not weakness in a
   comment; it is the part that stays true.

## The strongest claim is a measurement, and it rots the same way (2026-09-06)

*Added from the day that closed roadmap frontier item 2's remaining bug — which
turned out not to be the bug the roadmap said it was.*

Everything above is prose: a comment, a docstring, an error string, a recipe.
The natural defence, stated at the end of this file, is to convert a claim that
guards behaviour into a check, and the reason that works is that a measurement
is better than an assertion. 2026-09-06 supplies the case where the claim
**was** a measurement — a table of round-trip counts, timings and a 7-of-7
failure rate — and it rotted exactly like a comment, for exactly the reason in
"The mechanism": the edit that falsified it was in another file.

### The citation

On 2026-09-03 the remote-read flake was traced to the supervisor's wedge timer
and a measured table was written into `ROADMAP.md`: `cat HELLO.TXT` is five
round trips at 0.6 s, 3.01 s, over the 2.56 s threshold, failed 7 of 7. That
was true. **The same day**, a heartbeat was added so a busy `netd` reports
progress unprompted, and the table's cause stopped being reachable — but the
table stayed, correctly, as the record of what had been measured.

On 2026-09-05 a remote `cat` failed again, and the new bug record did the thing
this project recommends: it checked the "new" bug against the documented,
measured analysis rather than guessing, found the table, and attributed the
failure to it. It even noted, proudly, that a fresh guess had *nearly*
overwritten the analysis. It was wrong. The heartbeat fix worked; nothing had
been restarted; the 17-second unpiped read of a 13,600-byte file succeeded on
every run. The failing command was the *piped* one, because two of the shell's
five spawn paths had never delegated `TO_NET` — a capability denial, instant,
zero packets, entirely unrelated to timing.

What went wrong is precise, and it is not "the table was stale". The 09-05
entry matched the new failure to the old cause on the **symptom** — a remote
read fails — and never re-observed the old cause's **signature**. The wedge
timer announces itself: `server slot 4 wedged - no progress (runnable)` on the
console. That line was absent from every failing run, and nobody looked,
because a citation feels like rigour. The entry also recorded the unpiped
`BIG.TXT` as failing when it did not — the one observation that would have
collapsed the timing theory in a minute, written down as supporting it.

So the rule this earns is narrower and more useful than "measurements go
stale":

> **A stored analysis is evidence for the run it was measured on, and a
> hypothesis for every run after.** Re-using it is not wrong — it is the right
> first move — but it is re-used by re-observing its *signature*, not by
> matching its *symptom*. A symptom matched to a stored cause is a guess
> wearing a citation.

Two smaller shapes from the same day, both already catalogued above and both
hit again while fixing this:

- **A safety property nobody had claimed.** `DELEGATE` had never validated
  which slot may *receive* a grant, so any program could hand a server a send
  right. That was harmless only because a second grant overwrote the first —
  an accident nobody had written down as a guard. Making the delegation set
  accumulate (the fix for the pipeline bug, in `tasks.rs`) removed the accident;
  the hole opened in `syscall.rs`, a file the diff did not touch, and no check
  could have noticed because there had never been a claim to falsify. This is
  the inverse of everything above: not a claim that rotted, but a property that
  was never stated, so it was guarded by coincidence until the coincidence was
  edited. Review found it. Nothing else could have.
- **False on arrival, with a twist.** A comment justifying a deliberate bare
  `KILL` gave a reason that was backwards — the decision was right, the reason
  written beside it was not. A wrong reason attached to a right decision is
  more dangerous than a missing one: the next reader who checks it finds it
  false and reasonably undoes the decision.

And the mechanism, one more time, because it held in every case: the 09-03
table was falsified by the 09-03 heartbeat commit (a different file); the
`DELEGATE` bound was removed by a change to `tasks.rs` (a different file); the
"(but didn't reap it)" comment in the redirect block was falsified by making
`capture_program_output` reap (a different function, two hundred lines away).
The compiler saw strings, no test asserts a table, and each reviewer read a
diff that did not contain the claim it invalidated.

## The copy beside the copy (2026-09-12)

The smallest instance yet, and the one that shows the shape survives being
known. The `fsd` fid change of 2026-09-12 (#130) made a leaked fid reapable by
task identity, which falsified a comment in `libc/src/file.c` saying a leaked
fid was permanent. That comment was found and rewritten *in the same commit*,
with the lesson above in mind. Six lines away, `libc/src/os.c` carried a
one-sentence paraphrase of it ("a leaked one is unreapable once the task's slot
is recycled"), and the commit left that one standing. The review caught it: two
comments on the same fact, now contradicting each other, a reader of `_exit`
following whichever one they opened first.

The fix was not a third paraphrase. `os.c` now points at `__libc_close_all`'s
comment, which carries the explanation once. That is the cheap half of *compute
the property*: where a claim cannot be a check, keep it in one place and make
every other mention a pointer, so the edit that falsifies it has one line to
find. The `netd` comment that said `fsd` drops a fid on a uid mismatch was the
same day's other copy, in another server, and went the same way.

## The strongest kind: a duplicated constant, and the check is a comment (2026-09-12)

The client-side export session (Decision 4) made `netd` nest one call level
deeper, so its stack outgrew the 32 KB it ran on and the EL0 stack had to grow
to 40 KB. `STACK_PAGES` sets that size, and it is written **twice**:
`kernel/src/loader.rs` allocates the region, `kernel/src/mmu.rs` places the
guard page `STACK_PAGES + 1` from the end. I changed `loader.rs` to 10 and left
`mmu.rs` at 8.

Nothing failed to compile. Nothing failed loudly at all. The loader now handed
each task a 40 KB stack while `mmu.rs` mapped the guard page where the 32 KB
stack used to end, which is 8 KB *below* the new top. The guard was now sitting
in the middle of live stack, and the top 8 KB had no guard beneath it. A clean
stack overflow (grow past the bottom, hit an EL1-only page, take a clean EL0
fault) had become an overflow that walked through mapped memory and faulted
somewhere arbitrary, or not where the numbers said it should.

This is the spine at its worst. The `mmu.rs` constant carries the comment
`// must match loader.rs (32KB stack)`, a claim that was true the day it was
typed, guarding behaviour, in a *different file* from the edit that falsified
it. It passed every review it will ever get. And it did not merely go stale
quietly the way a doc count does: a misplaced guard page turns the one
mechanism that makes overflow *safe* into a source of silent corruption, so the
falsification cost more than the feature. It also poisoned the diagnosis. Every
"grow the stack and see if the fault moves" experiment I ran was measuring a
layout where the guard was in the wrong place, so the fault behaved as if the
stack size did not matter, which reads as unbounded recursion and sent me
hunting a cycle that was not there. The trap did not just hide; it lied about
its own shape.

What finally broke it was decoding the fault address against the region layout
and finding the overflow point scaled with the *allocated* size while the guard
did not move with it, a contradiction a correctly-placed guard cannot produce.
The comment `must match loader.rs` was the tell, read at last as an instruction
I had not followed rather than a note.

The comment is the weakest possible check, and the residual is stated where it
will be read: both `STACK_PAGES` now say 40 KB, `loader.rs`'s history block
explains the growth and warns about the duplicate, and the `mmu.rs` comment
still says `must match loader.rs`. That is *keep it in one place and point*
applied to a constant that genuinely lives in two modules. The honest fix is a
single shared `STACK_PAGES` the two read, and until that exists the pair is a
grep away from the next person who grows one and not the other. The lesson costs
nothing to state and cost a real chunk of a debugging session to learn.

*(Update, 2026-09-13: that fix landed the next morning, and a review of it
found the trap one file further out. `loader.rs` now owns the region layout
outright: `guard_page_addr` moved there beside `heap_area`, `STACK_PAGES` is
private again, and `mmu.rs` asks rather than re-deriving; a compile-time
assert pins the one page `build_view` maps to `GUARD_PAGES`. The further copy
was `/bin/edtest`'s stack probe, which carried its own `STACK_BYTES = 32 *
1024` under a "must match the loader's `STACK_PAGES`" comment: the 40 KB growth
left it stale, its sanity check refused every run, and the peak-stack
measurement had been printing "unavailable" since, with nothing failing. It
now asks the loader for the extent through `HEAP_INFO`'s new stack fields.
Measured both ways on the same kernel: the old probe prints "unavailable"
twice, the new one calibrates and reports 3456 of 40960.)*

## The copy is always one hop further out than the fix (2026-09-13)

The shared-constant fix landed the next morning and was reviewed five times
across two pull requests before it was done, and the sequence is the lesson.
Sharing `STACK_PAGES` left `mmu.rs` re-deriving the layout from the shared
numbers. Moving the derivation into the loader left `/bin/edtest` with its own
`STACK_BYTES`, stale since the growth, its measurement silently dead. Fixing
that left the slot size in three untied copies. Tying those left `build_view`
trusting the invariant with a fail-safe that was partial and, on the
framebuffer platforms, silent. Each fix was right. Each review found the same
shape one file further from the last one. Nothing in the tree could have
found any of them, because each was a claim beside a check rather than a
check.

The other lesson of the day is about my own claims in review. The reviews
asked four times for a distinct spawn error code, and I refused three times
because "moving `FS_ERR_MIN` is a cross-node flag day". That sentence is true
and is written in the ABI, scoped to *a code that crosses the wire*; no spawn
code does, and `FS_ERR_BUSY` had moved the floor on that very reasoning six
days earlier. A true statement reused past the case it was written for is
this postmortem's spine applied to an argument instead of a comment, and it
was harder to see because I had made it, restated it, and recorded it in two
commit messages and a pull request body by the time it was checked. The
review that overturned it did so by reading the doc I was citing.

## Each round found what the previous round wrote (2026-09-19)

The newtype that followed the shared constant took twenty reviews on one pull
request, and from the tenth round on the findings were almost entirely claims
written in the round before. The ledger named a `CurrentCell` as the example
Sync wrapper after the same PR's third commit had deleted it. A shell message
said "use exit" to a child shell whose `exit` only logs out, which I had
watched happen in a witness run without reading it. The architecture doc's
`wait` row was corrected to say only the boot shell's wait is interrupted by
Ctrl+C, and the same commit wrote the old claim into the manual's `wait` row.
The `fg` row said Ctrl+C ends a nested shell after its keyboard has reverted,
when in that state Ctrl+C marks nothing. Every caller inventory in a doc
comment ("used by `KILL`, `FG` and `MSG_CALL`") was wrong within a round,
because the next commit added a caller.

Two things about this are worth keeping. The first is that these claims were
not true when written and then falsified elsewhere; they were false on
arrival, by the same hand, each one an inference from the fix I had just made
rather than a reading of the code. The variant from 2026-09-05 above, false
on arrival, was one author's mistake on one day; here it was systematic,
because every review round produced a fix and every fix produced new
sentences, and the sentences were where the next round's findings lived. The
second is what stopped it. Not better corrections. Fewer claims: caller lists
replaced by "which arms use it is a grep, not a list", advice removed from
error messages, docs that state the mechanism and stop, and a rule in the PR
body that a further round is warranted only for a finding that changes
behaviour, a check that cannot fail, or a claim the kernel contradicts. Under
that rule the rounds ended.

A smaller variant is worth its own line: a published page edited past its
source. The manual's `fg` row on the site said Ctrl+C terminates the
foreground program while the manual's own row still said "or on Ctrl+C", and
the freshness check could not see it, because it hashes the source. The
manifest hash was regenerated with the page ahead of the text it abridges. The
rule for that check is to update the page to the source and then stamp, in
that order; the day found the one way to satisfy it while making it lie, which
is to update the page past the source.

## The claim I wrote, and the round that read it (2026-09-20)

Yesterday's section was about each round finding what the previous round
wrote. Today the same thing happened to a claim I wrote as a *conclusion*
rather than as a description, and it is worth its own entry because it is
the strongest kind: a sentence that says what cannot happen.

**"Nothing strands."** The third review of #140 found that `fg` back to a
task already in the keyboard chain recorded a cycle, and that a kill inside
the cycle made a task its own previous owner. I normalised a self-naming
entry to "none", filed stack semantics as a design change, and wrote in the
ledger that with the normalisation and the splice "every revert still lands
on a live task or task 0, so nothing strands". The review of #142, two pull
requests later, produced the four-deep sequence in which the keyboard lands
on task 0 while task 0 is blocked in `WAIT` on a shell that sits at a live
prompt nothing can reach. The sentence was true of every case I had traced
and false of the first one I had not. The fix it was arguing against went in
the same day as #143, and the ledger entry now records the sentence and the
case that refuted it.

**"EL1 never runs with IRQs unmasked."** The soundness argument every
`SyncCell` rests on, written in #142, stated as a property of the kernel. It
was a property of the kernel except for the few instructions in `main.rs`
between `msr daifclr, #2` and the first `eret`. The argument was true of
every context I had listed and the exception was in the one file I had not
read while writing it. Same shape as the `fs_mv` precondition in the original
entry: a claim that guards behaviour, whose falsifying edit lives elsewhere.
The exception was removed and vector slot 5 now checks the claim, which is
the conversion this retrospective keeps recommending.

**"Named below."** The module doc said the twenty-three remaining wrappers
were named below; the text named five. False on the day it was written,
caught by the third review, and replaced by the grep that lists them.

**A rig caveat that outlived its bug.** The subtree-delegation recipe in the
testing guide said the keyboard goes back to the boot shell after every
nested command and typed `fg 6` before each; the same file, fifty lines
above, described the fix. Run without the `fg` lines it passed, and it is
written as run now.

The common shape, sharper than yesterday's: a claim written as a conclusion
("nothing strands", "never unmasked", "named below") is a claim about every
case, and I had checked the cases I could think of. The next reader thought
of one more. The remedy was the same each time: state the mechanism, measure
the number, or turn the claim into a check. Two of the four became checks
(`make test-keyboard-chain`, the slot 5 halt); one became a measurement; one
became a recipe run as written.

## A claim as analysis, and a fix scoped to the symptom (2026-09-20, later)

The same day's afternoon took three items off the standup, and the third, the
`tcp_run` re-entrant nesting, produced two more instances of the shape, one in
a document and one in code.

**"The one-shot path is latent."** The fid-verbs ledger predicted that a remote
mount reaching `netd` mid-`cpu`-run would fault the guard page, and said the
one-shot path was one call level shallower and so only *latent*. Written as
analysis, never run: a rig built this session held a run open with an
unreachable ping and drove `cat` (the one-shot path) into it, and it faulted as
readily as the session path. The word "latent" was a conclusion about a case
nobody had measured, in exactly the family this retrospective collects, except
that the falsifying evidence was a test that had not been built rather than an
edit in another file.

**A fix that made the reproducible fault stop, not the cause.** The deeper
instance was in the fix, not a comment. The overflow is the depth of *any*
handler reached from the re-entrant drain; the first fault I reproduced
happened to carry `NETOP_RMOUNT`, so I refused `NETOP_RMOUNT` there, watched the
`cat` and `cbig` recipes pass, and opened the pull request believing it done.
The review's finding was that a bystander `resolve` needs no mount and runs a
DNS lookup just as deep from the same drain; I drove it and it faulted. The
right refusal is by *sender*, not by op, servicing only the supervisor's
identity-less health ping and refusing every identified client. The lesson is
narrower than "true when written" and worth stating on its own: making the
fault you can reproduce stop is not the same as making its cause stop, and the
op the first fault carried was a property of the case I reproduced, not of the
bug. The review that named it was the same discipline as the claim-reading
rounds above, applied to a fix rather than a sentence.

There was also a comment of the older kind, caught in the same review: the
`handle_client` remote-mount arm said a re-entrant mount "never reaches here",
which was true for a bystander client and false for the `cpu` child's own
Phase 4b remote-fs, which reaches it at the same deep frame. Corrected to name
the child's path as still-deep and latent rather than asserting safety it does
not have.

## A behaviour change, the comments it left standing, and a doc bound to the wrong symbol (2026-09-21)

Changing what Ctrl+C does to a foregrounded task (terminate a command,
detach a `fg`-handed session) and refusing `FG` from a non-owner falsified
three comments that the edit never touched, and a review caught all three.
`run_found_command` still said "FG itself does not check that its caller is
the owner" beside the very call the new refusal now guards. `interrupt_key_check`'s
own head doc still said a `fg`-handed shell is "marked for death", the exact
case the change now detaches. The `WaitReason::TaskExit` poll still said "any
other owner is marked for death by the poll itself", now a terminate *or* a
detach. Two of the three are in a different function from the edit that broke
them; one is in a different file. This is the family's plainest form: a
behaviour change makes true statements about the old behaviour false, in files
the diff does not open, and nothing but a reader notices.

The novel one this session was not a false claim but a correctly-worded one
attached to the wrong thing. Fixing the review's earlier findings I inserted a
new helper, `task_waited_on`, and its one-line doc *in the middle of*
`interrupt_key_check`'s doc comment. In Rust a run of `///` lines binds to the
next item, so the whole forty-line terminate-vs-detach explanation rebound to
the trivial helper and the function it describes was left undocumented. The
compiler is silent: it is valid Rust, every word still true, just describing
the wrong symbol. In a project whose `CLAUDE.md` treats the doc comment as the
authority, the authority now pointed at the wrong function. The check that
found it was the same review discipline, reading the rendered structure rather
than the diff. The fix was to move the helper above the block, which is the
general remedy: a doc comment is positional, and an insertion into a comment
block is an edit to what that block documents even when no word changes.

A third strand ran under the day without a comment to point at. Twice the
first form of a *fix* was wrong and an existing check, not a new one, said so:
a source-port collision I dismissed as unreachable that the next review showed
the async design had made reachable, and a Ctrl+C classification keyed on the
parent's live `WAIT` state whose window a review exposed and whose flag-only
replacement then failed an existing keyboard-chain recipe. The recurring shape
is the one 09-20 named for a fix scoped to a symptom: the confident quick
answer, `next_src_port` is fine / the flag is enough, was the reproducible
signal that happened to be wrong, and the discipline that caught it was reading
what I had claimed rather than trusting that it passed.

## The claim that decides how it is tested, and the authority that was already wrong (2026-09-22)

*Added from the day the async remote mount finished, four PRs and four reviews
producing twenty findings. Two of them are new species for this file, and the
first is the worst one in it.*

Everything above is a claim that misleads a **reader**. The defence the file
ends on is to turn a claim that guards behaviour into a check, on the grounds
that a check fails when the claim stops being true. 2026-09-22 supplies the
case that attacks the defence itself.

### The species: a false claim that removes the check

The shell gained a warning for an environment too large to export in full. I
went looking for how to exercise that branch, worked out that it could not be
reached by typed input, and exercised it by temporarily lowering `ENV_MAX`
instead, reverting afterwards. Then I wrote the conclusion into the journal and
the pull request: *the branch is defensive rather than reachable, and saying
which it is seems better than leaving a reader to assume it had been
exercised.*

The arithmetic was wrong. I had bounded the value by `ENV_VALUE_SIZE` and
assumed a short name. The real bound is the 128-byte input **line**, which
covers the name and the value together, so an entry is at most 128 bytes
whatever the split, and sixteen of them are 2052 against a limit of 2048. It
overflows by four bytes. A reviewer did the arithmetic in one line.

Note what the false claim did. It did not merely sit in a file being wrong. It
**decided the test strategy**: because the branch was unreachable, a mutation
was the honest way to cover it; had it been reachable, driving it for real was
obviously better and is what happened once the claim collapsed. So this is a
claim that reached forward and removed the check that would have caught it.

> **A CLAIM ABOUT REACHABILITY IS A CLAIM ABOUT WHAT THE TESTS CAN COVER, AND
> IT IS SELF-SEALING.** A stale comment is found by the next person who reads
> it. A false "this cannot happen" is not, because it is the reason nobody
> built the thing that would have found it. It closes its own detector.

The general form: any claim of the shape *this case cannot arise* should be
read as a **proposal to not test something**, and priced accordingly. The
project already knows the neighbouring rule, from
[`cluster-keys-postmortem.md`](cluster-keys-postmortem.md): a step is only
verifiable if the check can fail. This is the step before it. A check that was
never written because a claim said it was unnecessary cannot fail either, and
it leaves no absence for anyone to notice.

### The second species: the copy was faithful and the original had rotted

The same day, a documentation pass wrote out the kernel's syscall table in
full, including a row for `set_id`. The row said a non-root task cannot change
its uid at all. The kernel actually permits a non-root task to restore its
**saved** identity, and the shell depends on exactly that at logout.

The row was not careless. It was written *from* `syscall-abi`'s own doc
comment, which is the authority this project names for the ABI, and that doc
comment said the same wrong thing. Doing the recommended thing, writing from
the source of truth rather than from memory, propagated the error into a second
place and gave it a second witness.

Everything above in this file is a copy drifting from an original that stayed
right. This is the inverse: the copy was faithful, and the original was already
wrong. Which means **"check it against the authority" is not sufficient** when
the authority is prose rather than code. The fix corrected both, because
correcting only the row would have regrown it the next time someone did the
right thing.

### And the ordinary kind, twice, in code written the same hour

For completeness, because it shows the classic pattern does not need time to
work: a comment in `service_remotes` stated that a peer which answered without
acknowledging our request "is refused below, not trusted". It was not. Control
fell through to an arm that passed the session handshake's own success code
back as the caller's result, so a C program would have proceeded with a file
handle that was never issued. The comment described the intended behaviour of
code that had never been written that way, and it was written and reviewed the
same day.

The dispatch arm for `NETOP_RMOUNT` likewise still said a fid verb "answers
here" in the same change that stopped it answering there. Both were caught by
review, neither by a compiler or a test, which is the mechanism this file
opened with: the falsifying edit is in the same file, and nothing anywhere
fails.

## A diagnosis in six copies, and a platform claim in three (2026-10-02)

Two cases from the Raspberry Pi work, both claims that were false when
written, which is the sharper end of this document's class: not a statement
that rotted, but one that was never checked against the evidence it stood
next to.

**The timer that was never read.** Under QEMU with the firmware at EL2, the
boot reached `shell ready` and faulted at address 0 through the firmware's
vectors. The plan written that night said "the firmware's EL2 timer
interrupt, which the kernel's EL1 timer setup never stopped"; the rig's
docstring, two testing guides, a Makefile comment and the module doc said
it after it, six copies. A review observed that the kernel's own tick fit as
well, and all six were hedged to "most likely the kernel's own tick"; still
no one had read the interrupt number, and still no one had read the dump.
The fifth review did: `esr=0x86000007` is an instruction abort taken at the
same EL, `elr=0`, `spsr=0x800003c9` is EL2h with every interrupt masked. No
interrupt produces that; the first `eret` into task 0, made at EL2, restoring
the firmware's stale `ELR_EL2` of zero, produces exactly that, and the plan's
own register table had said so in its row for `eret`. Six copies of a
mechanism were replaced by one reading of three fields that had been printed
on the first boot. The rule from the 2026-09-22 section applies with its
object changed: **a diagnosis is a claim about the machine, and the dump is
its check**; a diagnosis written before its dump is read is the kind of
claim this document collects, however many files repeat it.

**The address assumed free.** The reporter's planted test fault was moved
from bit 47 to "the first byte past RAM", and the doc comment, the testing
guide and the journal all said that on a Pi 4 this is "the GPU's memory,
which no firmware maps and no read disturbs". A review noted that nothing
had checked the memory map for a reserved or MMIO descriptor at that
address, that the board in use caps RAM at 3 GB so the byte past it is not
GPU memory at all, and that the Pi firmware does map its GPU carve-out. The
code now chooses the lowest page past RAM that no descriptor of any type
covers, from the map, and the three records say that instead. The claim had
the shape of a fact and the provenance of a guess, and three copies of it
went in on the same afternoon the six copies above came out.

## A comment that named its own expiry (2026-10-07)

`exceptions.rs`'s module doc said FP/SIMD state is "deliberately *not*
saved here. Nothing running today uses them ... this stops being safe the
moment there's real interruptible work with FP/SIMD state." `tasks.rs`,
`architecture.md` and CLAUDE.md (twice) repeated it. It was true when written: the only EL0 code
was two hand-written assembly loops. It stopped being true the day the first
Rust program ran, because `aarch64-unknown-none` emits vector instructions
freely (`shell` has 1329 of them) and the kernel's own memcpy runs through
`q0`, so a vector register live across any syscall came back changed. It
stayed false for weeks, guarding behaviour, in four files.

What makes this one sharper than the rest of this document is that the
comment did everything this document asks: it stated its premise, and it
named the condition under which it would become false. Nobody checked the
condition when it was met, because meeting it was not an edit to any of the
four files; it was a compiler doing what compilers do in a crate that did
not exist yet. The condition was observable in one command at any time
(`llvm-objdump -d` of any userland binary, counting `q` and `v` registers).
It surfaced only when `cond`'s reverse video drew wrong rows under a rig that
reads pixels (#227). The rule from the end of this document applies with one
addition: **a comment that names its own expiry condition is a check with
the test written out in English**, and the condition should be turned into a
check the day the comment is written. Here that check is `make
test-fpsimd`, and it came after the damage.

## Unreachable with a 128-byte line (2026-10-09)

On 2026-08-22, when spawned programs first received arguments, the shell
gained two comments about the same premise. `stage_argv`, which encodes argv
into the kernel's 512-byte store, said it fails "if it doesn't fit
`ARGV_MAX` (unreachable with a 128-byte input line)", and `MAX_ARGS` said
"the 128-byte input line can't hold more real tokens than this in practice".
The first was true: 16 words cannot spend 512 bytes from a 128-byte line.
The second was already loose (seventeen one-letter words fit), hedged by "in
practice". Five days later globbing arrived, in the same file but another
function, and expanded the line into a 1024-byte buffer before either
comment's code ran. Both claims were then false, and both guarded behaviour
for six weeks: the sixteen-word cut dropped words without a message, and a
glob past 512 bytes was refused through the same `Err(0)` as a path that does
not resolve, so the shell said "not found" for a program that existed.

They were found in different ways. The word cut was found on 2026-10-05 by
`make test-cargs`, written for the C runtime (the C-hosting plan's step 1). The byte case was found on
2026-10-09 an hour after the word cut was fixed (#248), by asking whether the
same bug sat one layer down. My first answer to Hans, from memory, was that
it would be cut silently; reading `stage_argv` corrected it to a refusal
with the wrong message, and the "unreachable" comment was sitting on that
refusal. #250 moved the byte count into `split_argv`, from one definition
shared with `stage_argv`, and a rig stages exactly 512 bytes and then 513.

The lesson this document already draws covers it; what is worth adding is
where to look. **When a fix lands for one limit, read the comments on every
neighbouring limit that rests on the same premise**: here both rested on "the
line is 128 bytes", and the change that broke the premise (globbing) touched
neither comment's function.

## Falsified in the same pull request (2026-10-09)

The comment on the USB Escape key's new arm in `xhci.rs`, written in #253's
first commit, said the shell's `keyseq` "still drops a printable byte typed
straight after it". It was true. Two commits later, in the same pull
request, option 2 changed `keyseq` so that the byte is kept, and that commit
touched `keyseq/src/lib.rs` and the rigs but not `xhci.rs`. The second high
review found the comment, and two in `keyseq`'s own queue describing the drop
path as it was. The shape is this document's, compressed: the claim and the
edit that falsified it were hours apart and in different files, and here
they were even in one diff, which is no protection when a reviewer reads the
commits that changed behaviour and not the comments that described the old
one. **When a decision changes in the middle of a pull request, grep the
pull request's own earlier commits for the sentences that stated the old
decision.**

## A rig the suite does not run (2026-10-11)

`scripts/test-keyboard-chain.sh` graded its six nested-shell recipes on
`ps`'s lines, among them `^task 6: runnable` for the shell underneath. That
was true from the day it was written until #271's first commit made `ps`
print `running on core N` for a task on a core, which on four cores the
inner shell always is. The rig takes minutes and is outside `make test`, so
nothing ran it; the suite stayed green; the second high review found the
patterns by reading the rig, and the rerun showed four of the six recipes
red. The shape of every section above, one layer out: the claim was not a
comment but a check, and a check nobody runs is a claim with a shebang.
**Before changing what a command prints, grep the rigs for the lines they
read from it**, and run each one found whether or not the suite does;
`grep -rn 'task [0-9]*: ' scripts/` would have named this one.

Two smaller ones from the same pull request, both false on arrival. A
comment in `tasks.rs` pointed the reader at a roadmap item, "a task stranded
on a core that halted", that did not exist until the third review asked
where it was; it exists now. And the remote kill's line, "task N is running
on core C, which ends it", is a claim about every case, and the stranded
task is the case where it is false: the core that would end it has halted
with every interrupt masked. The line stands, since the roadmap item is what
makes it true in every case, and it is the same claim-as-conclusion that
the 09-20 section named.

The evening's cursor pull request (#274, four reviews) added three more,
each a species this document already has. A doc comment in `cond` said
`cursor_on` reads the visibility flag, and `cursor_on` had become
`cursor_settle` in the same commit: falsified in the same pull request,
the 10-09 shape, by a rename this time. `fbdev.rs`'s module doc said the
kernel's framebuffer console and the server's primitives "never run
concurrently" because one core is in the kernel at a time, while the SAFETY
note thirty lines below it said a halting core's fault report takes no
kernel lock; the module doc was the copy and the SAFETY note the original,
and the fourth review read both. And the list of gated framebuffer
primitives was spelled in four index lines; two gained the new one and two
did not, until the third review counted. The same day's rule holds for all
three: the edit that falsifies a claim is in another place, and a review
that reads only the diff never sees the claim.

## A defect written down without reading its cause (2026-10-12)

The 10-11 section above ends with the roadmap item for the stranded task
making the kill's line true "in every case". The next morning, sizing that
item's fix meant reading the halt it was about, and `power::halt` already
halted the whole kernel when the faulting core ran a program
(`runs_a_program`, from the review of #266 a day before the item was
written): a core halts alone only on the idle slot, so no task is ever
stranded, and the kill's line was true in every case all along. The item was
the false claim, made by a review that read the readers of `CURRENT` and not
the one function that decides what a halting core leaves in it. A claim
written to keep another claim honest is a claim too, and it needs the same
check: **before writing down a defect, read the code that would have to
produce it**, not only the code that would show it.

The correction then repeated the document's oldest shape within the hour.
The pull request closing the item (#278) rewrote the comment in `tasks.rs`
to say a halted core's `CURRENT` "is always the idle slot", a claim only a
test in `power.rs` made true, in another file, and the same pull request
proposed, as a roadmap item, the very change to `power::halt` that would
falsify it. Its review read both. The rule moved into the one function that
marks a core down, `smp::halt_alone_here`, which refuses a core running a
program, so the comment now describes what that function enforces. The
review also found the closure's "every halt on a secondary goes through
`power::halt`" false (a core without a GIC interface parks in its own loop):
the verdict held, since such a core never ran a task, but an "every" offered
as evidence is a claim of its own, the kind the paragraph above it said to
read the code for.

## Three claims false on arrival (2026-10-19)

Three statements written on 2026-10-19 were false the day they were written,
and a review found each.

The first was mine, in the code and the CHANGELOG of #327: with one exFAT
lookup, "a change to matching, such as reading the volume's up-case table, now
lands in one function". exFAT matched names by FAT32's `names_match`, and the
NameHash it writes up-cased by its own `upcase`: a change made where the claim
pointed would have left NameHash on the old rule, or changed FAT32's matching.
The fix was to make the claim true rather than reword it: exFAT's own
`names_match`, built on `upcase`, so matching and NameHash are one rule, and a
byte-compare control shows the new rule is the one in force.

The second, in #323's CHANGELOG: "every FAT32 walk goes through it", of a
bound on the links a walk follows. A walk starts at a directory entry's first
cluster, which no link check sees, and a damaged one still reached past the
volume. The bound moved to the three places a cluster meets the disk, and the
CHANGELOG was rewritten to claim what the rig shows.

The third was the document's oldest shape. #326 renamed `slot_addr` to
`slot_at`, and CLAUDE.md, the Makefile and `test-long-set.py` still listed
`slot_addr` among the changes that owe `make test-long-set` a run. A session
changing `slot_at` and searching for its name would not have found the rig
that covers it. **A rename is an edit to every record that names the old
name, and a search for the old name is the check.**

## A claim that something can no longer happen (2026-10-20)

Five statements written on 2026-10-20 were false: four the day they were
written, and one by the next pull request, hours later, in the same file.

Two were the old shape, a claim false on arrival that a review found. The
roadmap's allocator paragraph, added from the third review of #330, said
"the bound in `block_lba` refuses it as an I/O error" a paragraph after
saying that bound did not exist. And a comment in ext2's mount, justifying
the per-group bitmap limits, said the bitmap code "reads past its buffer";
`bitmap_alloc` caps its scan, and the real effect was in `bitmap_free`,
which the comment did not name. A later change relaxing the limit because
"alloc is capped anyway" would have brought back the loss.

The third was mine and the costliest. #331's free path got a doc comment
saying a free could no longer stop halfway, after the first round taught it
to skip a pointer block past the volume. The second round found it stopping
halfway through a bitmap past the volume, a path the comment had not looked
at. **A claim that something can no longer happen is a claim about every
path to it; list the paths it covers, or it covers the one you fixed.**

The fourth was the document's own shape: two of mount's comments in
`ext2.rs`, written in #330, said block numbers read from an inode were
unchecked "(the roadmap)", true that morning. #331 made `Volume` check them
in the same file that afternoon and left both comments standing; its third
review found them.

The fifth was a rig's docstring: "with the allocator's block cap out, B's
write lands in the witness". Running the control showed an I/O error instead,
since `Volume` refuses the block the allocator hands out; the docstring was
written from the design and corrected from the run. CLAUDE.md's figures for
`test-listing-walk` (70, 74 and 126 sectors) had drifted the same way before
this branch, and read 63, 64 and 121 when run. **A record of what a control
shows is written after the control has run.**

## A claim that was harmless until the code read it (2026-10-21)

`upcase` in fsd's `exfat.rs` carried a doc comment saying the standard exFAT
up-case table "is the identity for non-ASCII". It was false on the day it
was written: the table maps `é` to `É`. It did no harm while every name was
compared as its ASCII rendering, since then no unit outside ASCII ever
reached `upcase`. #339 made lookups compare UTF-16 units, so the false
sentence became the stated reason why `CAFÉ` and `café` are two names here.
The review of #339 found it, and found it in a worse state: inserting
`names_match` and `units_match` above `upcase` had left the comment sitting
on `names_match`, so rustdoc gave `names_match` the text "ASCII up-case one
UTF-16 unit". That is 2026-09-21's comment bound to the wrong symbol by a
helper inserted mid-block. The same commit left the module doc naming
`names_match` as the rule lookups go through, a line below one it had just
updated, though `entry_in` no longer called it.

**A claim's harm is set by what reads its subject, and that changes in
another commit.** A claim about behaviour nothing exercises is safe only
until something exercises it, and the commit that does is a change to the
code, not to the comment, so the comment's review never comes. When a change
lets new inputs reach a function, read that function's comments as claims
about the new inputs.

One more from the same day. #336's roadmap item called the firmware stall
NVMe's, because all four boots that stalled were in rigs that boot from
NVMe. `test-long-set`, which boots from virtio, stalled the same way that
afternoon, and the item was corrected on #338. It is the 2026-10-12 shape: a
diagnosis written before its cause was looked at, here named from the one
property its few instances happened to share.

## A claim that a guard does nothing (2026-11-02)

The roadmap asked for a rig that could fail exFAT's allocator lowering its
hint when a bitmap write is refused (`end_alloc_hold`), since deleting the
lowering passed every rig. I argued instead that it could not be failed:
since #384's medium review the scan starts at the first byte of the hint's
sector, the hint is never past the sector a refused write drops, so the
lowering changes no scan. Hans took the recommendation and the line was
deleted, with a doc saying why.

The first medium review reversed it on a different ground: with the
lowering gone, the one thing keeping a dropped find's clusters in use was
that rounding, in another function, which nothing checks and which the
scan had not done a day earlier. The deleted `min` cost nothing and made
the function correct by itself; deleting it turned a property the code
held into one the comments asserted, and made `clear_bit`'s comment
("every byte below the hint stays full") false in a file the change did
not touch. It went back, with a doc saying no rig can fail it and why it is
kept.

The second review then found the premise itself false. A request that
answers `DiskFull` after the scan's second pass ends holding the sector
before the hint's, dirty with the volume's own clusters it marked on the
way, and there the lowering does move the hint. The claim "never past the
held sector" was a claim about every path that leaves a sector held, and I
had pictured the one with a find. Checking the rewrite before the third
review turned up a third path (`DiskFull` with no second pass); the doc now
lists all three, after confirming that only `alloc_scan` sets bits in the
held sector, which is what bounds the list. 2026-10-20's rule again, from
the other side: **a claim that something has no effect is a claim about
every path through it; list the paths, and say what bounds the list.**

And one about the decision: **"no rig can fail it" is a reason to say so,
not a reason to delete it.** A guard that is redundant today is the only
local defence the day the thing it duplicates changes, and that day no rig
will notice either. The third review found only records disagreeing with
each other, all of them wording written in the first two rounds; the fix
was to keep the argument once, in the function's doc, and have the roadmap
and CHANGELOG point to it.

## Claims a move left behind (2026-11-03)

#386 moved two thirds of `CLAUDE.md` out word for word, and nothing it
moved was wrong. Thirty-four comments in the code and about thirty
pointers in the documents still sent the reader to "CLAUDE.md's ..." for
sections that now lived in the CHANGELOG or `boot-history.md`, or had gone
there long before. A move is this file's mechanism at its purest: the
falsifying edit touches only the destination, and every sentence that
named the old place is in a file the diff never opens.

Repointing them turned up two older claims of the same kind. `tasks.rs`
said the runtime-region allocator never frees and that no task destruction
exists; `free_runtime_region` has given regions back since `exit` landed,
in another function of the same file. And `gicv3.rs` argued three times
from a single core, true when written and false since multi-core; `SGI_BASE`
in particular was "this CPU's" frame, which is now right only on the boot
core. Neither was found by looking for it. Both were found because a
mechanical task, fixing a pointer, made someone read the paragraph around
it. The high review then found five pointers that named a section which
existed and did not hold what the comment promised.

The answer this time was the one the file closes on, a claim that guards
behaviour made into a check: `scripts/check-doc-pointers.py` fails when a
quoted section name is not a heading or bold lead-in of the file named. Its
own limit is the second finding above. **A check that a pointer's section
exists says the address is valid, not that the letter still says what the
pointer promised.** The name can be checked mechanically; the content
cannot, and the review that read the content found what the name check
would have passed.

The same day showed the copy beside the copy once more, inside one sweep.
Two cluster phase plans quoted sentences of `roadmap-cluster.md`; #398
reworded those sentences to remove their dashes, and the quotes, faithful
copies, were wrong the moment it merged. They were found only because the
next PR swept the files that held them. **When a change rewords a sentence,
grep for the sentence before calling the change done: a quotation is a copy
that does not know it is one.**

## A heuristic another platform had falsified first (2026-11-04)

The kernel decided whether to scan QEMU's hardcoded virtio-mmio slots by
whether it had found a serial console before the exit, and its comment said
exactly what that was: "still a heuristic, not a proof", but "grounded in
the one real data point this project has", QEMU being the only platform
with a discoverable console. `CLAUDE.md` said the same thing as a rule: all three
console mechanisms "are dead on Parallels". Both were true when written.

On 2026-11-03 Parallels Desktop updated itself to 27.1, its VM gained a
serial console the kernel could find, the scan ran, and every Parallels
boot halted on a synchronous external abort at `0xa000000`. No file in the
repository changed. This is the purest case this file has met: the
falsifying edit was not in another file of the tree but outside the tree,
in a vendor's release.

The part worth keeping is that the heuristic had been false since
2026-09-28, when the Pi 4 first booted with a console found through its
devicetree. From then on the Pi passed the same gate and read `0xa000000`
on every boot. There it is RAM, the reads returned no magic value, and the
boot went on, so nothing reported it. The line `virtio-blk discovery failed
(no virtio-mmio block device found)` sat in `testing-pi4.md` as an ordinary
result. **A heuristic is a claim about every platform it has not met; the
first one that falsifies it quietly is the one to look for, because the
loud one comes later.** The fix removed the inference: the kernel now
probes only what the firmware's DSDT declares present.

## A recommendation from a record the morning had overtaken (2026-11-05)

The SD-card plan's first decision recommended finding the Pi's controller
through its devicetree, "which already finds the Pi's console". That came
from `dtranges.rs`'s doc, which names the Pi 4's PL011 by its devicetree bus
address, and from the September records of the Pi's first boots, where the
console line read `via devicetree`. Both were true when written. By
2026-11-04 the board, as configured, published no devicetree:
`testing-pi4.md` recorded `NoDtb` on both of that day's boots, and the
serial log of the morning the plan was written said `devicetree console
discovery failed (NoDtb)`, then `via ACPI SPCR`. Hans settled the
decision as recommended; starting step 0, I read the log and the premise
was gone. Nothing broke, because step 0 was built to read both sources and
let the board choose, which is the one thing the recommendation got right.
**A claim about hardware is about its configuration on the day it was
read; read the newest log of the board before a summary of an older one.**

## A store the summary named and the board never had (2026-11-07)

Before the first board run of `make sdcard` as a boot-partition-only
re-stage, I predicted that the boot counter would survive it.
`testing-pi4.md` section 4 said the counter's preferred store was the UEFI
variable, kept in `RPI_EFI.fd`, and the script keeps that file. The run
read boot 1 after boot 6. The variable had read absent on every Pi boot
since 2026-10-01, and every `bootid` line in the board's logs said
`variable no, file yes`, so the file the script replaced was the only
store. The section was true of the design, which writes both stores. It was
never true of this board. This is the 2026-11-05 entry again, one day
later, with the newest log a few hundred lines above the summary I read.
**A claim about which store holds a value is a claim about one firmware;
check it against the line the board prints, which here said so on every
boot.**

The same day I wrote down an unchecked add in `bootid.rs` (`v + 1`) after
seeing that one line. The match arm above it already turns any `v` of at
least `BOOT_ID_NONE - 1` into no counter, and `BOOT_ID_NONE` is `u64::MAX`,
so the add cannot wrap. It is the 2026-10-12 shape, a defect written down
without reading the code that would have to produce it. It cost nothing,
because the fix began by reading the function.

Later that day, Pi item 1 on `ROADMAP.md` turned out to ask for what was
already built. It said `fsd` "mounts only the first one that probes" and
wanted a second partition mountable beside the root, but `mount <n>
<path>` had done that since 2026-08-25. The item was written on
2026-10-03, so it was false on arrival, and for a month it stood as one of
the two candidates for the next arc. When the board ran the check, the
claim nearly got a second life. A mount that succeeds prints nothing, bare
`mount` lists only `/`, and `ls /mnt` says `no such file or directory`, so
the first try on the card looked like the item's own premise confirmed.
`ls /mnt/boot` settled it. **A roadmap item is a claim about the code that
nobody runs; read the reference for the feature before planning it, and
when a check seems to confirm a claim, look at the thing itself and not at
the tools that report on it.**

## Sentences about a device nobody here can run (2026-11-13)

Four pull requests built the Pi's Ethernet driver in a day (#454 to #457),
for a device no emulator models, so that every claim about it stood
unchecked by any run. Four reviews found no wrong register offset. They
found 39 other things, and four of them were sentences of mine that were
false on the day I wrote them, each in a record or a doc and not in code.

*The device does not pad a short frame, so the caller must.* Written into
the plan from memory, and a 60-byte minimum built on it. Linux's transmit
path says in a comment that software padding would be needed only without
the flag this driver sets. I found it an hour later, looking in that file
for the line to cite for the minimum. The citation table the step's check
asked for is what made me open the file.

*Nothing reaches the driver around the enum, since `syscall.rs` and
`exceptions.rs` no longer name `virtio_net`.* One of those files never
had, the conclusion does not follow from the premise, and the PR offered
it in place of a mutation run. The true reason was one line away in
`main.rs`.

*In U-Boot's order the PHY ends as it does under U-Boot either way.* True
only if the PHY starts where U-Boot finds it. Here it starts where the
board's UEFI firmware left it, which I had written two paragraphs
earlier. The fix was to stop arguing: the set-up reads the registers back
and returns them.

*The three copies of the rule cannot differ, since a list of one cannot
have dropped any.* The count I reasoned about has a second source,
`amlscan`'s own candidate limit, in a file I had edited that day. The
sentence justified leaving the SD card's copy alone.

Each was an argument where a look would have done, and each was about
code or hardware that nothing here executes: a reviewer reading the file
the sentence was about is the only thing that found three of the four.
The same reviews found the older shape as well, in the code's own
comments: `on_net_irq` still giving a virtio detail as its reason after
the enum made it an arm's promise, `mac.rs` calling the PHY's set-up an
open question in the PR that settled it, `main.rs` counting five devices
from six candidates when there were seven. And one variant new to this
file: a test that asserted the PHY's delay settings after a reset, in a
model whose reset did nothing to them, beside a module doc saying whether
a reset keeps them is not known. A green test read as evidence for the
one thing the code said it could not know.
**Where nothing can run the code, the sentences are the only test there
is, and they need what a test needs: the thing itself opened, not
remembered or deduced. A citation the build asks for is one way to force
that; a read-back is another.**

## The record of a fix, written from the fix (2026-11-13, written 2026-11-14)

The same evening, #463 (the transmitter, step 6 of the Pi's Ethernet) was
reviewed twice. The first review read the whole branch and found nine
things; five were fixed in `dd245c3b`. The second read that fix alone,
found no fault in its code, and found three statements of mine false.
All three were hours old, and all three were written while fixing.

*"The length is checked first, as the function's own doc said."* The
plan's record of the first fix. `send_frame`'s doc had said the link
first, and the old code did what it said. What the old code broke was a
different sentence of the same doc, that the length is checked before
anything is written, since starting the MAC writes registers. I had the
fix in front of me and described the doc as the fix needed it to have
been. The doc was thirty lines up, in the diff I was summarising.

*"The link is read once, with no wait."* In `send_frame`'s doc and the
module doc of `genetnic.rs`. Once in one send, which is not what a reader
takes from it: every send asks again while the MAC is not started, each
asking is up to three MDIO reads under the kernel lock, and each read may
poll for 20 ms on a bus that does not answer. The sentence was true of
the design as decision D3 put it and was copied from there. The review's
own open finding, that a send with no link reads the PHY every time, was
in the plan four paragraphs from a comment saying it did not.

*Three lists of the lines said once, each one short.* The fix added a
fourth line, for a link that does not read. `send_frame`'s doc,
`nic.rs`'s doc on its error type and the source map each listed the
three there had been. This is the file's oldest shape, a list in three
copies and an edit that knew of none of them, except that the edit and
the lists were in one commit by one author.

None of the three was on a frame's path, and no test could have failed
for any of them. What they share is when they were written: after the
code was right and the checks were green, in the minutes when the work
feels finished. The first review's fixes were checked by `make test`,
`make test-netdump` and eleven mutations. The sentences describing them
were checked by nothing until a second reader opened the files.
**The record of a fix is a claim about two versions of the code, the one
before and the one after, and it is written with only the second on the
screen. Read the old lines before saying what they did; and when a fix
adds a case, grep for the lists of the cases there were.**

**Eight more, the day this section was written (2026-11-14).** #465
moved the GENET's barrier into a function and was reviewed twice the
same way. The second review, of the first one's fixes, found no fault in
the code and eight statements that did not match it, written within the
hour by the author of the paragraphs above. "A second caller does not
compile" stood in four records without "outside the module". "The
scan's one MDIO write" was one store that up to about 128 commands go through.
The plan quoted a corrected wording that was in no file. And one had a
cost attached: the plan said printing the status the stop read needed a
change to the `genet` crate, when both registers are public and the
caller holds the bus. That sentence closed a question by naming a
blocker nobody had looked for, and the next board trip would have gone
without the reading. The same day the wire falsified an older one, in
the plan since 2026-11-13: that the Pi's ARP request would ask for the
gateway. `netd`'s `ping` does not route, and the comment on `next_hop`
says which paths do.
Knowing the rule did not help, the morning's section being the proof.
What stopped it was not a third review, which would have read the second
round's sentences, but ending the rounds and handing the diff to a
reader. **A sentence that says a thing cannot be done yet is the one to
open the code for: it ends the looking, so it is checked by nobody.**

## The comment that said the wait looked first (2026-11-16)

Pi net step 9 changed what the GENET's interrupt ack does and was reviewed
three times. The reviews found no wrong register and the same kind of
sentence each time, in four shapes, one of them old enough to have a
commit.

*The sentences the change falsified, in other files.* The ack had
cleared receive done so that the device could raise the next interrupt.
It now masks it, and the next interrupt comes after the reader has asked
to wait. `nic.rs`'s contract said "clears ... so it can raise the next
one", `exceptions.rs` said the same at the call, `genetnic.rs`'s module
doc described the clear-only build, `start`'s doc said its writes were
U-Boot's when two were Linux's, and the bit's doc said "not yet read on
the board" the day it was read. Five sentences in four files, each true
of the commit before. The first review found them by reading the files
the diff did not touch. This is the file's oldest shape, with one
difference: they were mine, from the same two days, and the change that
falsified them was a commit I had just made.

*The invariant written beside its fix.* The second review's fix moved
the rearm into `NET_WAIT` and the module doc said that no reader, a
restarted `netd` included, could now wait with receive done masked. It
was false whenever a frame waited at the rearm: the rearm left it masked,
`NET_WAIT` blocked anyway, and the reader waited masked until the tick.
The third review found it, and the fix was to make the sentence true
rather than reword it: `NET_WAIT` returns for the frame. The same shape
as the 11-13 section above: the record of a fix written with only the
fixed code on the screen.

*A comment that had never been true.* In `NET_WAIT`'s arm of the
syscall: "Block until a frame arrives, a message is queued, or the
deadline passes (or one is already true - the poll checks up front,
never sleeping through pending input)." It came in with the TCP
retransmit timeout on 2026-08-21 (`2fe61b16`), and the arm at that
commit calls `block_current_and_switch` straight away, which blocks
without asking: only the tick's wake check ever asked. So for three
months a frame that came in before `netd` reached its wait cost a tick,
on virtio-net, with the comment saying it could not. Nothing measured
it, because nothing gave a tick that meaning. What did was the mask: a
frame left behind a masked interrupt would wait for the tick with
nothing to wake it. The measurement came after the finding, as it should
not have had to: 100 HTTP fetches on QEMU took 0.25 s with the check
and 2.78 s without it. The comment was a claim that guarded a behaviour
(latency) and so was a check nobody had written; the review that found
it read the callee, `block_current_and_switch`, which the diff did not
touch. And it had been believed: `testing-pi4.md`'s risk 4b said that
with a frame waiting `NET_WAIT` "returns in microseconds" and the plan's
step 8 said "returns at once", the second written on 2026-11-15 by me
and carried in yesterday's standup. Both follow the comment's claim and
were false of the kernel until #475. The closeout
found them and says what the old behaviour was.

*A premise about a device the target lacks.* `gicv2.rs` left the trigger
mode at reset because QEMU's virtio-mmio drives its line level-style,
"so no extra config is needed for this project's one SPI user". The
Pi's one SPI user is the GENET, which QEMU does not model, so the
premise was about a different machine than the code runs on, and the
mask-and-rearm design holds only for a level line. The kernel now sets
a declared SPI level and prints what the GIC held. On the Pi's firmware
that was level, so nothing was wrong. The comment was.

And the one that was not a comment: the kernel's boot warning for a
transmit index off a multiple of 256, which rested on my claim that a
wrong rule fails silently. The control for #472 put the old rule back and
the first send timed out.

**A comment that says the code looks before it acts is a check on a
behaviour nothing exercised. It stayed for three months because the only
thing it guarded was a delay, and a delay is the one defect a green suite
reports as correct. Where a comment claims a wait or a blocking path
checks its condition first, read the call below it, and time the case
the comment says is free.**

## Built on a comment, and a promise written ahead of its code (2026-12-16)

Three of the day's four pull requests had a review that found a sentence
of this kind, and in two of them the sentence was the reason for code.

*A line of code built on a comment.* The fix for a spawn's memory with no
floor (#534) gave a region back when `install_task` replaced a wedged
server, because `supervisor.rs` said "a wedged server is replaced without
`end_task`". Both wedge branches in `on_tick` call `end_task` before the
restart, so the region was always back already and the new free never
ran. The review found it by reading `on_tick`, which the diff did not
touch. The free is gone and the comment says what the code does. This is
the 2026-09 shape, "an authority that was already wrong", with the cost
moved: the false sentence did not hide a defect, it produced dead code
that a later reader would have had to reason about.

*A promise in a module doc that the code did not keep.* The kernel's
random generator (#536) is there for fast key erasure, and its doc said a
later read of kernel memory "does not reveal what was handed out before".
The code overwrote its own key and nothing else. ChaCha20's working state,
holding the key, stayed in a dead stack frame after every call. The
virtio-rng's DMA buffer kept 32 seed bytes for the whole boot, and on a
boot where the firmware's draw fails those bytes are the whole starting
key. The seed's locals were never cleared. The review found it by reading
the crate the generator calls. The fix makes the sentence true rather
than rewording it: volatile wipes in the crate, the generator, the seed
paths and the DMA buffer. The doc now says what no Rust code can reach (a
copy in a register or a spill slot). A promise about memory is a check on
a behaviour no test observes: `make test-random` reads answers, never the
kernel's memory, and its docstring now says so.

*A comment naming the wrong limb.* `chachapoly`'s Poly1305 said every
limb is under 2^26 after the partial carry "but the first", when it is the
second. Nothing was wrong in the code, but this is the sentence a later
edit of the reduction would reason from (#535's review).

And one in a plan, caught before any code: D3 of `roadmap-ssh.md` said the
generator would be "seeded from the boot entropy" and that "the seed never
leaves the kernel", and `netd` already reads the boot entropy. The two
could not both hold. Reading `BOOT_ID`'s handler while writing the
generator found it, and the kernel now asks the firmware's RNG for a draw
of its own.

**A sentence that is the reason for a line of code is checked before the
line is written: read the code it describes, not the comment. And a
module doc that promises a property of memory is written after the code
that keeps it, with the list of the copies it covers.**

## A board's figure from the wrong engine (2026-12-21)

SSH's step 8 pulled the cable at board A with a session open, and the
session ended. The serial capture has no times, so how long it took was
never measured. The record I wrote the same afternoon gave a figure
anyway, from the code: netd gives a segment up after `RTO_MAX_RETRIES`
(5) retransmits, the wait capped at 2 s, so about 10 s. From the record
the figure went into `CHANGELOG.md`, `man sshd` and `ROADMAP.md`'s
follow-up, where it was the reason for a proposal: other stacks retry for
minutes, so lengthen netd's.

netd has two TCP engines. `RTO_MAX_RETRIES` is `service_rto`'s, for
netd's own connections on ports 80 and 564. `sshd`'s sessions are
`/net/tcp` dial-in slots, which resend every `DIAL_RETX_WAIT` (240 ms)
with no backoff and give up after `DIAL_DATA_TRIES` (8): about 2 s. Both
engines end with a RST and a close, so the reading matched the symptom,
and nothing in the board's capture could tell the two apart. The review
of step 9 found it by asking which slot `sshd`'s connection is.

Two more from the same review were never true either, and both were in
records written that day. The manual's SSH setup example had `#`
comments, which the shell does not have: typed as shown, `sshkeygen #`
prints its usage. And the gap analysis said the keyboard mode was a
terminal's, when `KBD_MODE` is each task's. Nobody ran the example and
nobody opened the code for the mode; each was a sentence about how it
would be, written beside work that had been checked.

The correction is under step 8's record in `testing-pi4.md`, dated, with
the original kept, and the follow-up was rewritten to name what lengthening
the budget would move (the remote-mount slots, the held sessions,
`REMOTE_DEADLINE_TICKS`, two rigs), so it went to Hans as a decision and
not as a fix. **A constant cited for an observed object is read off that
object's path: when a component has two engines for one job, name the one
the object is on before citing its numbers. And a figure inferred from
code, where the run did not measure it, says so in the sentence that gives
it.**

## What actually worked

Three things, none of them "be more careful".

**Compute the property instead of stating it.** The `fs_mv` fix does not say a
cross-target move cannot arise; it compares the two resolutions and refuses when
they differ. This is the lesson
[`cluster-keys-postmortem.md`](cluster-keys-postmortem.md) reached from the
other direction — a hand-transcribed table of small-order keys replaced by
`[8]P == identity`, the definition, which cannot be transcribed wrongly. A
statement decays; a computation of the same property does not, because the thing
that would falsify it now breaks the computation instead, loudly.

Note what this buys in case 1 specifically: the comparison lives in the same
function as the dispatch it constrains, so a future change to the dispatch
cannot get past it.

**Ask the question mechanically.** `FS_ERROR` was added to the checked
constants not because anyone remembered it, but because the question "which
names does a peer spell that Rust also declares and this list omits?" was asked
as a script rather than from memory. It returned exactly one name — one nobody
would have thought to look for. The generalisation is cheap: when maintaining a
list of things that must agree, derive the *candidates* rather than curating
them.

**Forge the condition and watch the damage.** The roadmap claimed a drifted
`STAT_FLAG_DIR` would make "every remote directory render as a file". Rather
than ship that as a prediction, the bit was set to `1 << 1` and the guest run:

```
# ls -l /mnt/a
-rw-r--r--    -    -         0        -         /mnt/a
```

The mount **root** is classified as a file, so `ls` prints one zero-byte entry
and never enumerates the directory — the contents do not appear at all, exit
code 0, no error at any layer. Worse than the prediction, and now the roadmap
says what actually happens rather than what seemed likely.

---

## The honest limit

Most claims cannot be converted into checks. "In Phase 0 every binding is tree
0" is a statement about a design era, not a computable property, and demanding a
check for every such sentence would mean writing far fewer of them — which would
be worse, because the comments in this codebase are load-bearing and several of
today's fixes depended on reading old ones.

So the realistic position is narrower:

- **A claim that guards behaviour must be a check.** `fs_mv`'s comment was not
  documentation, it was a *precondition* — the code was only correct while it
  held. That is the category to convert, and it is recognisable: if the code
  would be wrong when the claim is false, the claim is a check that has not been
  written yet.
- **A claim that merely explains may stay prose**, and should say when it was
  true. "In Phase 0…" was doing this honestly; it was simply attached to code
  that depended on it.
- **A user-facing string is a claim with the widest blast radius**, because it is
  read by people who cannot check it. The 8.3 message told users a rule about
  their own filenames that had not been true for ten days.

And one observation to close on, stated carefully because the tidier version of
it is the kind of claim this whole retrospective is about. **All five of the
day's PRs corrected a statement** — an error message, a comment, a docstring, a
roadmap diagnosis, or an index that had drifted from the directory it described.
Three of them also fixed real logic: a missing verb, a status code, a cross-mount
rename. So the honest form is not "the day was all prose"; it is that *every*
change, whatever else it did, turned out to be carrying a correction to something
the code had said about itself.

In each of the four cases above, the code was doing exactly what it had been
written to do. What had rotted was the description — and the description is what
the next person reads first, which is why a wrong one cost three days of a
roadmap entry pointing at the wrong subsystem.
