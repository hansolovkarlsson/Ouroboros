# Blind instruments

*A process retrospective, 2026-09-02, extended through 2026-12-20. It began
with a day of small roadmap items (five PRs, one release, no arc) during which
five separate tools reported success while proving nothing. Every later day
that found another instrument of the same kind added a dated section after
"What shipped": test rigs, mutation harnesses, gate hints, firmware dumps read
off a phone photo, the Raspberry Pi's bench tools, and on 2026-10-09 the
stale-image guard and the four blind spots in the guard that replaced it, and
on 2026-10-10 the controls a keyboard change blinded and then the multi-core
rigs, and on 2026-10-14 the one-disk stick's and the linker choice's, and on 2026-10-15 the C library's, and on 2026-10-19 the filesystem hardening's, and on 2026-10-20 the volume bounds', and on 2026-10-21 the exFAT sets' and names', and on 2026-10-22 the stall classifier's and sector 0's, and on 2026-10-23 the blank disk's, and on 2026-10-24 the exFAT frees' mutants and plants, and on 2026-10-25 the disk-trace stalls' classifier, fake, arithmetic and a host sleep, and on 2026-10-28 the read-only gate's control, review, run script and wait, and on 2026-10-29 the open probes' and the disk gate rig's silence, sites, truncate check and unspellable control, and on 2026-10-30 the read-only mount's shared tail, unheld order, overwritten transcript and unread pass, and the disk-gate staging's check run once, and that evening the boot start's bug no mount showed, its rig's absent step read as empty and its recomputed signature, and on 2026-10-31 the exFAT free's counts blind to order, the batch model's assertion that skipped the head, a fix no boot could grade, and a count I predicted for an order, and on 2026-11-01 an exit code that flattened two verdicts, a hint a byte wide read a cluster at a time, a model that started where it assumed and two citations that pointed at nothing, and on 2026-11-04 a rig that attached its disks so macOS could not mount them, a test helper whose encoding broke a deep nest before the walk reached it, and a grep that hid where a fault happened, and on 2026-11-05 a probe whose two writes libc joined into one, a control run without its boot flag, and a diagnostic whose only first run was on the Pi, and on 2026-11-07 a self-test case refused by the wrong rule, a rig that graded only runs that succeed, and a mutation caught as a crash, and on 2026-11-08 a filter that read a refused boot as silence, a control placed where the two answers agree, and a glob that read yesterday's logs, and on 2026-11-09 a control the far side's reap graded, a control a new guard answered for, and a review that read a mutant as the code, and on 2026-11-10 to 2026-11-11 a rig whose two rounds could have been one, a mark that covered only the paths driven, a reading that dropped the calls it could not name, a self-test that passed on text its author wrote, and a clause and a premise nothing observed, and on 2026-11-11 to 2026-11-12 an instrument's note taken for a finding, a check that passed for another reason, an observer too patient to see the fault, and a round that passed with its fix taken out, and later on 2026-11-12, from the Pi's Ethernet scan, a test that broke two things at once, a reading taken at the wrong moment, a rig named as the guard of code it never runs, and a list of what must not appear that was already short, and on 2026-11-13, from the Pi's first frame, an observer placed where neither answer could reach it and a pass that prints nothing, and on 2026-11-15, from the Pi's receive path and its address, a model written from the driver it tests, a line said once, a checksum of an error page, a comparison with a copy the device did not hold, and a wait that passed over its own answer, and on 2026-11-16, from the supervisor's restart rigs and the Pi's receive interrupt, a serving check that passed with its server dead, a check that passed in its own control, a count that passed with the fault in it, two tests that checked the parts and not the property, and a write no emulator could make fail, and on 2026-11-17 to 2026-11-18, from `netd`'s waits and its receive loop, a duration the mutation also met, a rig that checked a restart did not happen and never that one did, and a probe that judged the kernel's answer with a reading of its own, and on 2026-11-19, from the Pi net plan's last open items, a board run with nothing to test, a stop that was the firmware's, and tests named for a defect that lived elsewhere, and on 2026-11-19 to 2026-11-20, from the echo reply and the lint, cases an earlier check turned away, an observer with a floor above the answer, a mutation cut in half by precedence, and a suite green on a tree its own clippy refused, and on 2026-11-21, from the lint's reach and `wait_for`, a guard narrower than the property it guards, an observer's rule that was wrong for one reason and right for another, and a rig red on main that nobody ran, and on 2026-12-04 to 2026-12-05, from the clone fixes and the boot log's ring, an anchor taken from the thing being checked, a mutation that hung instead of failing, two readings taken at different moments compared as one, and a blind spot already written down, and on 2026-12-06 to 2026-12-07, from the boot log's last three steps, a count the failure also reached, a rig that booted a stand-in for the board's card, and a capture that edits what it records, and on 2026-12-08 to 2026-12-12, from a download onto the board, a tool that said done when it was not, a check the subject's own behaviour could pass, a rig that named the wrong peer, and an expected number from another day, and on 2026-12-19 to 2026-12-20, from SSH's capacity step, an observer that echoes whatever number it is sent, a window wide enough for the fault, a control stated and not run, and a reviewer's finding passed on unread. The spine below has held for all of them.*

The previous day's retrospective
([`repairing-the-repairs-postmortem.md`](repairing-the-repairs-postmortem.md))
had the spine *a repair is a change*, and before it
([`cluster-keys-postmortem.md`](cluster-keys-postmortem.md)) *a step is only
verifiable if the check can fail*. This is the third in that family and it moves
the question one level out:

> **THE OBSERVER IS A CHECK TOO, AND IT IS THE ONE NOBODY MUTATES.** A test gets
> broken on purpose to prove it can fail. The tool used to *watch* the test —
> the client, the harness, the linter, the `cat`, the release script — is
> trusted on the strength of having worked before.

None of the five was found by reading. Each was found the same way: by breaking
the thing underneath and checking whether the instrument noticed.

---

## The five

| instrument | what it reported | what it was actually doing | wrong for |
| --- | --- | --- | --- |
| `np9p_client.py stat` | `size: 38` | sending `NP_READ_FILE`, not `NP_STAT` | since it was written |
| `drive-qemu.py` | steps passed | silently skipping any step with empty input | since it was written |
| `cargo doc` | 39 warnings | drowning a real one in pre-existing noise | since the userland crates existed |
| `cat` | the correct file contents | reading data a freed FAT chain still holds | always — it is not that kind of tool |
| `release.sh publish` | `published: <url>` | tagging and releasing without pushing the branch | **fourteen releases** |

## `stat` that was not a stat

The day's first item was an `fsd` permission divergence: `NP_STAT`, `NP_CHMOD`
and `NP_CHOWN` skipped a short-circuit every other verb had. The roadmap said
the symptom was `cat ../f` succeeding while `ls -l ../f` was refused, from the
shell.

Booting `main` to get a baseline, `ls -l /BIN/../ETC/PASSWD` worked fine. It
cannot fail: `ulib::normalize_path` collapses `..` client-side, so no `/bin`
program can send `fsd` a path containing one. **The stated symptom could not
happen.** The divergence was real but reachable only from the 9P export, which
sends raw paths — so the export became the observer.

Three probes through `np9p_client.py` came back green against a guest that
definitely had the bug. They were green because the tool's `stat` op sends
`NP_READ_FILE` with `want=1` and prints the returned byte count as a "size".
That is a plausible-looking answer produced by an entirely different verb, and
`NP_STAT` is the *only* verb that reaches `ancestors_searchable` without going
through `path_allows`. **The one arm most in need of a foreign observer was
precisely the one this tool could not address.**

Fixed the client; the divergence reproduced on the first attempt —
`FS_ERR_PERM` against `main`, served against the branch.

## A harness that could not press Enter

`useradd` accepted an empty password where `passwd` refused one, so an account
created by pressing Enter twice was loginable by pressing Enter. A three-line
fix.

Proving it needed the harness to type an empty line, and `drive-qemu.py`'s step
loop is `if text: self.type_line(text)` — an empty TYPE waits and types nothing.
So **every "refuse an empty answer" rule in the system was untestable from the
rig**, including the one being added. Not a wrong answer; no answer, reported as
a passing step.

A `<ENTER>` sentinel now types a bare Enter, which is what let the bug be
demonstrated on `main` first: `useradd bob`, Enter, Enter, `useradd: created
bob`, then `login: bob` + Enter reaching a shell as `uid=1001(bob)`.

## A linter nobody reads

Fixing the `fsd` divergence meant inserting a function above `remove_dirent`.
Its doc comment was **absorbed**: `set_dirent_inode` opened its rustdoc with
"Unlink `name` from directory `dir`…", and `remove_dirent` was left undocumented.

This is not a new failure mode here. `cargo doc` caught exactly this defect
during the cluster-keys arc, which is why the kernel is held at **zero**
unresolved intra-doc links — a baseline created deliberately so the next one
would be visible. It did not catch this one, because the userland crates emit
**39**:

```
cargo doc --no-deps -p ouroboros-kernel        ->  0
cargo doc --no-deps -p fsd -p ulib -p mv -p cp -> 39
```

The lesson from the earlier arc was *make a clean baseline*. It was applied to
the kernel and not to userland, and the half without a baseline is the half
where the defect shipped. Recorded as a roadmap item: the value of zero is
entirely in what it makes visible.

## `cat` is not an integrity checker

A code review pointed out that the FAT arms lacked a guard the ext2 arm had
just gained: two directory entries cross-linked to one first cluster, where the
replace path would free the chain the *surviving* name points at.

Neither this OS nor its tools can produce that, so it was forged — a script
patched `B.TXT`'s first-cluster field to `A.TXT`'s, the FAT analogue of the
`debugfs` hard link used for the ext2 case an hour earlier. Then the guard was
removed and the operation run.

`cat /B.TXT` printed the right contents.

Freeing a chain marks clusters free in the FAT and never touches the data, so
the file reads correctly until something reuses the space. **The damage was
latent, and the instrument was incapable of seeing latent damage.**
`fsck_msdos`, three ways, could:

| | result |
| --- | --- |
| forged, no `mv` | `/B.TXT starts with cross-linked cluster (3)` |
| forged + `mv`, guard in | cross-link **resolved**; only the orphan the forging left |
| forged + `mv`, guard out | `/B.TXT starts with free cluster` |

The guard turned out to do better than avoid harm — it collapses the two names
and leaves the volume cleaner than it found it. That is the part a passing `cat`
would also have hidden.

## "published"

The day ended by cutting v0.17.0. `scripts/release.sh publish` printed its
success line having created the annotated tag, pushed the tag, and created the
GitHub Release. It never pushed `main`.

So the release pointed at a commit that existed on the remote **only via the
tag**: `origin/main` was one commit behind and the repository still advertised
`VERSION 0.16.0`. Caught by running `git rev-parse HEAD origin/main` after the
success line rather than trusting it.

It has been wrong since the script was written — **fourteen releases** — and
never showed, because the next merged PR carried the release commit up
afterwards. The state repaired itself, just never while anyone was looking.

And the reason nobody read the script against the docs is that **the docs were
right**. `RELEASING.md` has listed "push `main`" as the first publish step all
along. A correct description of an incorrect implementation is harder to catch
than a wrong description, because the thing you would check against already
says what you expect.

---

## What they have in common

**Every one produced a plausible result, not an error.** A green step, a
`size: 38`, correct file contents, a URL. Nothing crashed, nothing timed out,
nothing printed a warning. The failure mode of an instrument is not noise — it
is *confident, well-formed output about a question it did not ask*.

**Three of the five were self-repairing, which is why they lasted.** The release
gap was fixed by the next merged PR. The `cargo doc` warning was buried by other
warnings rather than absent. The freed FAT chain read correctly until reuse. A
wrong result that corrects itself before anyone looks is indistinguishable from
a right one, and it accumulates a long lifetime for exactly that reason.

**The bug's age tracks the tool's familiarity, inversely to attention.**

| tool | age of defect | how much I questioned it |
| --- | --- | --- |
| `np9p_client.py`, `drive-qemu.py` | since written | extended them the same day, still missed it |
| `cargo doc`, `cat`, `release.sh` | since written / always / 14 releases | not at all — load-bearing, long-standing, assumed |

The two I was actively editing I still got wrong. The three I had never thought
about were wrong for far longer. **Familiarity is not evidence**, and a tool
that has "always worked" has usually only ever been run against cases where its
blind spot did not matter.

## Two adjacent cases, same disease

**A mutation that did not apply.** While mutation-testing the new POSIX
character classes, one of six reported `test result: ok` — which would mean the
tests could not detect that mutation. It had not applied: a shell-quoting slip
meant the anchor never matched. **A mutation that fails to apply looks exactly
like a test that cannot fail.** The scripts now assert the anchor is unique
before reading the result.

**A roadmap claim that could not happen.** The `ls -l ../f` symptom above. Not
an instrument, but the same shape: a confident, specific, plausible statement
that nothing had ever checked. Corrected in place rather than quietly dropped,
because a reader who tries it deserves to know why it does not reproduce.

## The counter-practice

Everything that worked today was a variation on one move: **break the thing
underneath and watch whether the instrument notices.**

- **Forge the condition when the system cannot produce it.** A `debugfs` hard
  link (two names, link count 1) and a hand-patched FAT first-cluster field.
  Both guards were then demonstrated *both ways* — with the ext2 guard removed,
  `cat` returned empty and `mv` still exited 0.
- **Mutate the code the check guards, and confirm the mutation applied.**
  Thirteen across the day: six against the POSIX character classes, three
  against the mount-info flag (whose other three branches are unreachable on a
  healthy boot), and four against the `mv` guards — the cleanup, the self-move
  check, the same-inode clause and the cross-link check. Restore from a backup
  copy and `cmp` or `git diff` afterwards; do not repair by hand.
- **Pick an instrument that can see the damage you are causing.** `fsck_msdos`
  and `e2fsck` for allocator and directory damage; `cat` for contents and
  nothing else. `e2fsck` reporting `Unattached inode 153` when the cleanup was
  mutated away is what made its clean run mean anything.
- **Check the state, not the success message.** `git rev-parse HEAD origin/main`
  after "published". Unzipping the packaged artifact to confirm a smoke test
  that wrote files had not contaminated it.
- **Baseline on `main` first.** Every fix today was preceded by demonstrating
  the defect against `main` — which is how the roadmap's impossible symptom was
  caught within minutes rather than after the fix was written.

## What it cost, and what it bought

Two review rounds on one PR produced eighteen findings. Round 1 found ten, two
of which could destroy a file — both FAT arms freeing the destination before
writing the replacement (fine against a crash, wrong against an ordinary error),
and ext2's replace path freeing an inode two names shared. Round 2, scoped to
the repairs as the previous postmortem recommends, found eight — **four of them
prose that round 1's own reorder had invalidated**, sitting in the commit whose
message was partly about fixing stale doc comments.

That last one is the previous retrospective's lesson arriving on schedule, and
it is worth stating without softening: fixing a class of defect in a commit is
not protection against committing that defect in the same commit.

## What shipped

v0.17.0. `mv` replaces an existing file on all three filesystems — near-atomically
on ext2, one write of the directory entry — and `mv`/`cp` require `-f` to do it,
a deliberate departure from POSIX on a system with no undo. POSIX character
classes in `grep`, computed rather than transcribed. Two permission fixes.
`useradd`'s empty-password refusal. Seven roadmap ledger entries struck, two new
ones recorded.

And five instruments that can now fail.

## Two more, earned four days later (2026-09-06)

Both are the spine again, and both were found the same way as the five: not by
reading, but by a result that did not fit any version of the code.

**An instrument that could not tell two shells apart.** The nested-shell check
types `exec /EFI/ORBS/SH.BIN`, `fg 6`, logs in, and runs a pipeline. The first
run against the parent-tracking fix showed the first two pipelines refused and
the next two working, which no version of the rule predicts. The edit script
had stopped on its first assertion and written nothing, so that was the *old*
kernel; and the old kernel was showing something else. After any command in the
nested shell, even a builtin, the keyboard goes back to the boot shell, and both
shells print the same `# `. The "working" pipelines ran in the other shell. The
transcript was confident, well-formed, and about a question it had not asked:
*which task answered*. The recipe now types `fg 6` before every nested command,
keys each step on the previous command's output rather than the prompt, and
ends with a `ps` whose `task 6: runnable` is the only line that says who ran
the test. The keyboard revert itself is a pre-existing bug, on the ledger.

**A fix that fails to apply looks exactly like a partial fix.** Twice in one
afternoon an edit script asserted an anchor, missed it, exited, and wrote
nothing, and the "after" run was the "before" tree. The adjacent case above
("a mutation that did not apply") is this one's dual: there, an unapplied
mutation looked like a test that could not fail; here, an unapplied fix looked
like a fix that half worked, and the half that "worked" was the other bug. A
third time the script applied and the build reported success with a warning
the log did not surface: a fold over teardown sites had matched the new
helper's own body and turned it into a call to itself, and the guest never
reached the login prompt. The counter-practice is the same as before with one
line added: **confirm the change applied before reading the result** (print
per step, write per file, `grep` the symbol you expect), and treat a build
that succeeds with a new warning as a build that has not been read.

**Eight review rounds, and the delta every one found.** Four PRs today went
through eight rounds of `/code-review`. Every round found at least one real
defect, and in seven of the eight it was in code that had changed since the
previous round: the fix for the previous round's finding. The one regression
that would have shipped (a sentinel equal to "no identity", so the kernel's
health ping matched every idle connection and the supervisor restarted `netd`)
was in a round-two repair. That is
[`repairing-the-repairs-postmortem.md`](repairing-the-repairs-postmortem.md)'s
number arriving on schedule, and it is what makes "the code that was reviewed
is not the code on the branch" a reason to run the next round rather than a
reason to skip it.


## Two more, from a day of moving files (2026-09-07)

Both from the reorganization of `docs/` (#114 to #117), and both are the
spine again: an instrument that answered a question adjacent to the one asked,
and a result read before confirming what the change had actually done.

**A count of the wrong population.** Before moving the postmortems, the audit
estimated how many site pages would need re-stamping by counting, in each
abridged postmortem, the links that would change. The grep counted outward
links across all 29 postmortems and the estimate said eight; the move showed
two. Nineteen of the 29 are not abridged by the site at all, so most of what
was counted could not affect any page. The number was exact, computed, and
about a different question. The check that actually settled it was the site
checker itself after the rewrite, which reports pages behind their source by
blob hash and cannot count a file the site does not carry. An estimate is an
instrument too, and the population it counts is the first thing to state.

**A stash that carried more than its pathspec.** The roadmap's seven new
open-gap lines were set aside with `git stash push -- docs/ROADMAP.md` so the
journal PR could go first. `journal.md`'s deletion was staged on the same
branch at that moment, and the stash took the staged deletion along. Popped
onto a fresh branch and committed with `-a`, the "roadmap only" commit held
`docs/ROADMAP.md` plus 3489 deleted lines of `docs/journal.md`, and the PR
would have removed the journal with nothing in its place. It was caught by
reading `git show --stat` on the commit before reporting the PR open, which is
the one-line version of "confirm the change applied before reading the
result" from the 09-06 section above: here, confirm the change is *only* the
change. Amended, pushed with lease, and the PR's file list checked against the
remote rather than the local branch, since the first `gh pr view` after the
force push still showed the stale two files.

## The rig that measured a dead guest (2026-09-07, later the same day)

The worst instance in this file so far, because the instrument reported
**PASS** for the property under test while the subject was not running.

`np9p_client.py session-gate` checks the export's session handling against a
booted guest: eleven checks, ending with an idle session being reaped after
30 s of silence and its slot coming back. The guest was booted by
`drive-qemu.py`, which drives the *shell*: it types its steps, lingers four
seconds and kills QEMU. The gate needs a minute or more. So the guest was
being killed part-way through, and every socket error after that read to the
client as **the export refusing it** - which is exactly what a reaped session
looks like from the host. The reap check reported `3/3 reaped`. Nothing had
been reaped; the process was gone.

**What it looked like from outside.** The gate flaked: 11/11, then 10/11 with
`0/3 reaped`, then 11/11 again. The obvious reading is a timing-sensitive
guest, and the fix that suggests itself is a longer wait - which would have
made the false pass more reliable rather than less. Two hypotheses were tried
against it and both were wrong: that the guest tick under TCG is not
wall-clock (true, and not the cause), and that a change in this branch had
made a connection immortal (false, and the tightening it produced was kept
because it is correct on its own terms).

**What settled it** was refusing to keep guessing and instrumenting the guest:
a temporary log of the connection table whenever a SYN was refused, then of
every slot creation and free with the peer's port. The table was full of
*recently created* connections with ages of 22 to 73 ticks - nothing like the
1500-tick idle limit - which is impossible if the table were merely
un-reaped, and pointed straight at the client's own connections. From there
the driver's `finally: g.stop()` was three lines of reading away.

**The lesson is the file's, sharpened.** Every earlier section here is about
an instrument answering a different question than the one asked. This one is
about an instrument answering a question about *nothing at all*: the subject
had stopped existing, and the harness had no way to say so, because nothing
in it ever asked whether the guest was still there. A test rig needs a
liveness assertion about its subject for the same reason
`trace-remote-flake.py` refuses to report unless the peer's request count
rose - and that precedent was in the tree, in a sibling script, and was not
carried across.

**What shipped:** `scripts/run-guest.sh`, which boots a guest for exactly as
long as a host-side client needs, waits for the export to announce itself
rather than sleeping a fixed time, and **asserts the guest is still alive
before believing the run**, exiting 99 when it is not. Under it the same gate
is 11/11 three times with the guest alive at the end, zero restarts and zero
aborts. The earlier "8 of 8" and "11 of 11" runs recorded for step 4 of the
fid-verbs plan were re-measured; the early checks in those runs were real (the
guest was alive for them), and the late ones were not evidence either way.

## Five more, from one pull request (2026-09-19)

The newtype day added five to the catalogue, and three of them were mine in
the sense that I built the instrument and read its answer.

**A mutation that fails for another reason.** A `const` assert tying two
literals was "shown to fail" by setting one literal to twelve. The review
deleted the assert and ran the same mutation: the build failed on four type
mismatches, because the equality was already enforced by array-typed
parameters. The mutation had never asked the assert anything. The honest
control is the mutation with the check removed, and the difference between
the two runs is the evidence.

**A mutation that is not in situ.** A runtime refusal in the view switch was
exercised by calling the switch directly from `main.rs` with a bad slot, and
the refusal printed. Every real caller indexes the task table before it
switches, so a real bad slot panics there and the refusal never runs. The
guard had been proved to work in a position no caller reaches. A mutation has
to enter where a caller would.

**A drive against a stale image.** A `cargo build` failed in the middle of a
chained command, `make image` then staged the previous kernel without
complaint, and the driven boot that followed passed. Only the build line in
the output said otherwise. The image timestamp is checked against the edit
before a transcript is read as evidence, and chained commands stop at the
first failure.

**A boot with stdin closed.** A one-off QEMU runner passed a closed stdin;
the firmware read the end-of-file as a keypress, dropped to its boot menu,
and the capture showed only firmware lines and two minutes of firmware timer
interrupts. The kernel had never run. `drive-qemu.py` holds a pipe open even
when it types nothing, and the reason is now written down.

**A push that pushed nothing.** After one commit a review run had checked out
the remote ref in the working tree. Two later commits landed on a detached
HEAD, and each `git push origin <branch>` pushed the unchanged branch ref and
printed success; the pull request was two commits behind while every push
"worked". The reviewer's own remark that the remote was behind was the only
signal. Now the branch name is checked before every commit and the PR's head
is read back after every push.

The common line, same as the one this retrospective opened with: each of these
returned a well-formed answer to a question it had not been asked, and each was
caught by reading a second instrument that could disagree with the first.

## The check that reported four failures (2026-09-20)

The day's new instrument was `scripts/test-keyboard-chain.sh`: four driven
boots through the nested-shell keyboard recipes, each graded on the lines its
negative control lacked. Three things it did wrong before it did anything
right, all found the same day.

**Four failures, two of them false.** Its first run against the push-only
mutant reported every recipe failing. Two of the four should have passed on
that mutant, and by hand they did. The script kept no transcript, so it could
say only "expected /EFI after pwd" and not why. Once it kept them, the answer
was that three of the four boots had hung in the firmware before its own boot
entry, before any kernel code ran, and only the fourth had run and failed as
the mutant should. A check that cannot show its transcript cannot be
distinguished from the failure it is looking for. It keeps them now, prints
where the driver gave up and the tail, and retries a boot whose transcript
never shows `BdsDxe: starting`, saying so; a boot past that line is never
retried, because from there a hang is the kernel's.

**A hang I read as evidence three times.** Before the script existed the same
firmware hang had cost an hour: three boots in a row ended at the firmware's
clear-screen with no kernel output, each right after a rebuild, and I stashed
and rebuilt the committed kernel to find out whether my change had broken
boot. It had not; the committed kernel hung the same way once. Measured
directly afterwards: one hang in six bare boots, pauses between boots making
no difference, the same image booting on every retry. The guide now carries
the measurement, and the rule that a boot without the firmware's boot-entry
line is not evidence about the kernel.

**A target that would grade a stale image.** `make test-keyboard-chain` did
not depend on `image`, and the script tested only that the image file
existed; an edit to `revert_input_owner_if` followed by the target alone
would have booted the previous kernel four times and printed four `ok`
lines. Found by review before it happened. The target depends on `image`
now, and the script refuses an image older than the kernel of its profile
or the staged copy in the ESP tree.

And one more, smaller, from the same day: the `SyncCell` ledger entry quoted
a grep and a number, and the grep did not produce the number. The count is
stated once now, with the anchored command that reproduces it.

## A rig that would have failed for the wrong reason (2026-09-20, later)

The afternoon's new instrument was `scripts/test-reentrant-session.sh`, a
two-node rig that drives a remote request into `netd` while `netd` is inside a
`cpu` run and grades whether the request is refused rather than faulting the
guard page. Its `check()` helper took a fourth parameter, the regex that says
"the client SUCCEEDED, so the run returned before it asked and the re-entrant
condition was never created", a case that should be retried, since it proves
nothing, rather than failed. The parameter was assigned and never read. A run that
never created the condition would have burned its retries and then reported a
hard failure, the instrument turning red for a reason that has nothing to do
with the kernel. The condition happened to be created reliably (the unreachable
ping's ARP wait holds the run open), so it never misled in practice, but that
is luck, not a working check. The third review found the dead parameter; it is
wired into both the retry note and the final message now, so a persistent
"client kept succeeding" points at the ping timing and a persistent silence
points at the shared socket link, and neither is graded as a fault.

The same rig carries a witness it deliberately does not grade. The session-path
client `cbig` reaches `netd` only intermittently: a pre-existing race delegates
a spawned task's `netd` send right just after spawn, so its first request is
sometimes refused by capability before any remote request, unrelated to what
the rig tests. Grading `cbig` would have made the rig fail on that race, the
blind-instrument inverse: a red that is not the defect. The rig grades `cat`
and `resolve`, which reach `netd` deterministically, and reports the `cbig`
race rather than failing on it. A check that can turn red for a cause outside
its subject is as broken as one that cannot turn red at all.

The line is the one this retrospective always ends on. An instrument that
cannot fail for the reason it was built for, or cannot show why it failed, is
not measuring; and the first thing to mutate is the instrument.

## Four instruments in one day of building (2026-09-23)

*Added from the day session-scoped authentication went from plan to step 5,
seven PRs, each with a review.* Four of the day's defects were in the
instruments, not the code they measured, and each had passed.

**The probe that measured its neighbours.** `/bin/edtest` gained an HMAC arm in
the same `work` function as sign+verify and X25519, and its timing buffer sat in
`_start`. The stack probe reads depth from the top of the stack, so both 2 KB
buffers were counted in every reading: sign+verify read 8,960 bytes, then 6,320
after the first fix, where it has read 3,584 since 2026-08-31. The calibration
passed throughout, because a 4 KB pad still moved the reading by 4 KB; the
calibration proves the probe responds, not that it measures only its subject.
What caught it was a historical figure to compare against. Each operation has
its own frame now.

**The restore that ran the mutation.** A Python control flipped a bit in the
X25519 reference's own vector and was reverted; the reverted file then failed
the same assertion. Python had reused the mutated bytecode, because the
mutation and the restore were the same size and landed in the same second. The
control's result was right and its cleanup lied, which is worse than either
alone, since it points at the code under test. Python controls run with `-B`.

**The check that passed on a crash.** The keyed self-test's "the export closes
on a skipped seq" check passed when the client saw the connection end. A server
that crashed on that frame also ends it, so the check could not tell the
refusal it was named for from a defect that would kill the server's accept loop
in production. It was found by review (#165), and its control is exactly that
crash: the check now requires the server to say it refused.

**The read-back that proved less than its comment.** The boot counter's
read-back after writing was documented as going "back to the volume". edk2's
FAT driver caches, so it can be answered from the cache; it proves the firmware
took the write, and only the next boot proves the medium did. Found by the
high-effort review of #163; the comment says so now, and the two-boot check is
what carries the durability claim.

And one entry from this file's last section closed. The 2026-09-20 rig declined
to grade `cbig` because of a capability race that refused its first request, and
said so rather than failing on it. That race was the 2026-09-03 delegation fix
never carried into libc's NP call; a control on `main` reproduced it one boot in
three, and #161 fixed it (twenty clean boots against three failures in sixteen).
The ungraded witness was the right call, and naming why it was ungraded is what
kept it findable.


## Two more, from the arc's last day (2026-09-26)

*Added from the day session-scoped authentication closed, steps 6 to 8 and
v0.21.0.* Both instruments were right about what they were built to measure and
wrong about something next to it.

**The timing probe that measured its own dump.** Step 7 re-ran step 0's
counters around the four keyed operations. The per-operation figures were
sound (169 µs against 2,926, each count matching the packet capture), but the
round-trip counter read an 18 ms median verb, against step 0's 6.65 ms: taken
at its word, keying had made every verb slower. The capture of the same kind of
run showed replies in about 1.4 ms. The probe's dump is a blocking console
write at the top of `serve`'s loop and fires on every counted event, which puts
it between framing a request and sending it, inside the interval it timed. Step
0's probe, re-run the same day, still read 5.9 ms, so the host was not the
cause. What caught it was an observer that shares no code with `netd`; the verb
figures in the plan come from the capture, on non-probed builds of both trees,
and the probe's round trip is recorded as the one figure it got wrong.

**The gate whose hint blamed the wrong thing.** `keyed-gate`'s user check
fails when a keyed session as a non-root user reads `/etc/shadow`, and when both
reads are served it added "a FAT32 image enforces no modes". Under the mutation
that ran every keyed verb as root, on the ext2 image, it printed exactly that
hint. The check failed correctly and then sent the reader to the image. It names
both causes now. A diagnostic written for the likely failure is read during the
unlikely one, which is when it is needed.

## Six more, from one evening of the per-user keys arc (2026-09-26, later)

*Added from steps 0 to 4 of
[`roadmap-user-keys.md`](../roadmap/roadmap-user-keys.md), built the same
evening on stacked branches.* Every one of these was an instrument I had just
written, which is the case this document keeps finding.

**A timing that moved with the code.** `edtest`'s PBKDF2 figure read 4.2 µs an
iteration on one build and 6.2 µs, steadily, on the next. The next build had a
review's fixes in it, so the obvious reading was a regression. An A/B on one
host put the new crate under the old `edtest` at 3.9, and the disassembly
showed `pbkdf2_hmac_sha512` was the same 1,598 instructions in both binaries,
at `0x6cac` and `0x6d48`. Under TCG the address alone moved the figure by half.
The instrument's own scaling check had refused two earlier versions of the
measurement for real causes, which made its later readings easy to trust. What
settled this one was the disassembly, an observer the timing could not
influence.

**A diagnostic that changed what it diagnosed.** A `netd` wedge came about one
run in four. I added a kernel line naming what a wedged server was blocked on,
and it caught one: `netd` in a `MSG_CALL` to `fsd`, no reply. Extending it to
print `fsd`'s state stopped the wedge: 42 runs, none. The observer is part of
the timing it observes, on an emulator where placement changes timing.

**The gate's hint, again.** `impersonate-gate`'s check that the intruder key is
authorized failed on FAT32 because `/HELLO.TXT` is not on that image, and its
hint said the image predated the `intruder` line. It is the same fault
`keyed-gate` had this morning (a hint written for the likely cause, read during
another), made again by the same hand the same day. The hint now fires only on
the status it describes.

**A check that passed over its own failures.** The held-key rig's `keyprobe`
check asked whether the probe reached its last line. Under two mutations it
printed `[FAIL]` lines and reached its last line, and the scenario still failed,
but only through a separate check of the table. Found by reading the transcript
of a mutation run. It checks the probe's exit code now, which is its failure
count.

**Scenarios that shared a disk.** The same rig booted one image for every
scenario, and a guest writes to the image it boots. `no-realm` deletes
`/etc/cluster/realm`, so `full-table`, running after it, held no keys and
failed for a reason that had nothing to do with full tables. Each scenario now
boots its own copy. The first full run looked like a regression in the table.

**A batch of gates that ran nothing.** Four host gates were run in one loop that
word-split a variable, and zsh does not word-split. Three gates received one
argument and printed their usage. My filter matched the usage line's own
`PASS/FAIL` and the guest's "alive" line, so the batch read as three quiet
passes. The fourth, a single word, ran, and failed because it stats a FAT32
path on the ext2 image. Each gate re-run on its documented image, with its
arguments as separate words, passed. A loop that runs checks is a check.

## Six more, from the day the wedge was found (2026-09-27)

*Added from the hunt for step 4's `netd` wedge and its fix (#175), recorded in
[`2026-09-27.md`](../work-journal/2026-09-27.md).* The wedge itself turned out
to be the supervisor's instrument misreading a busy server as a dead one, which
is this document's subject in the kernel's own voice. The rest were mine.

**A saved context read as a live one.** To see what `fsd` was doing when
`netd` wedged, I printed its PC from `TASKS[f]`, and two wedges running put it
right after the `svc` of `MSG_RECV`: "woken and never scheduled", a
starvation. But `TASKS[f]` is the context saved when the task was last
switched out, and when the task is the one running at the tick it is stale: a
task that blocked in `MSG_RECV` and has run since always shows exactly that PC.
The instrument could only ever print one answer for a running server. The
version that read the live frame and the runnable set put `fsd` in
`fat32::Fs::find` ten times out of ten.

**A batch whose rig left with the branch.** A hundred-run batch on a scratch
branch ran `scripts/test-held-keys.py` from the working tree. I switched the
tree to the fix branch to edit a document, the script did not exist there, and
99 runs "failed" in no time. The wrapper counted a missing file as a failing
test. It stops now when the script is gone, and the rule is to stay on a
batch's branch until it ends. The same wrapper's first "answered" check would
have counted a Python traceback as an answer; it was tightened to the node's
64-hex key before it was used.

**A forcing mutation that forced one time in ten.** To show the wedge on
demand I set `PING_INTERVAL` to 2, so a ping lands in every spawn, and got one
wedge in ten. The mutation was right about the ping and wrong about the spawn,
which usually finishes inside the 8-tick timeout; only `PING_TIMEOUT` at 3 made
it four in four. A control that fires one time in ten is not a control, and it
was measured before it was trusted, which is the only reason that is known.

**A control chosen by the fix's author.** The kernel rule paused a server's
ping while its partner ran, and my control for "a busy partner that is really
stuck" was an `fsd` that spins forever. It passed. The review found the case it
could not show: a partner that never replies but blocks briefly now and then
resets its own heartbeat, so neither detector fires. A spin never blocks. The
control tested the shape the fix handled, not the one it broke, and the fix was
replaced.

**A page name the checker prints and refuses.** `check-site-freshness.py`
reports a stale page as `docs/site/<page>` and tells you to re-stamp it with
`--update <page>`, but its manifest keys pages as `site/<page>`, and the name
it printed was refused as "not currently reported stale". Found by following
its own instructions. Not fixed yet.

**A description that said every one.** #175's description said all twelve
wedges showed `fsd` in `find`. Ten had been measured; the first printed no PC
and the second printed the stale one above. Corrected after merge, and marked
as corrected. The count was right and the claim about it was wider than the
instrument that produced it.

## Seven more, from porting to a board that was not on the desk (2026-09-27, later)

*Added from the afternoon's Raspberry Pi 400 work (#176 to #179), recorded in
[`2026-09-27.md`](../work-journal/2026-09-27.md).* Every check of the day ran
on QEMU, standing in for a machine it differs from in exactly the places the
work was about. Most of these are that difference, seen late.

**A rig broken for a month that nothing depended on.** `make run-usb-kbd` had
found no xHCI controller since 2026-08-29: the discovery code's exclusive
open of the PCI root bridge was refused once `virtio-rng` joined every disk
target, and the loop skipped the refusal without a log line. No automated
check noticed, because every driven test types over the serial console, and
the boot still reached a prompt. It was found by running the target by hand
for a different reason. A rig that nothing fails without is not checked by
anything.

**A platform that cannot see the property under test.** QEMU and Parallels
both model coherent DMA and no caches worth the name, and the Pi's PCIe is not
coherent. Every USB check in the project, and every framebuffer check, was
therefore blind to the one thing that decides whether USB and HDMI work on the
board; the difference was found by reading the firmware's ACPI source, not by
any run. The compensating instrument is the kernel's own table-walker
self-check, which proves the mapping, and says in its log what it cannot prove.

**A translation QEMU sets to zero.** On QEMU the PCI address translation is 0,
so no run could tell a right sign from a wrong one in my first fix's
arithmetic. The fix that landed stopped doing arithmetic: it takes firmware's
own host address and refuses it unless it gives back the raw BAR, a check that
can fail on QEMU too (it did, under a mutation).

**A control that passed both ways.** Leaving one hub request unrung produced a
real timeout, and the kernel with EP0 recovery passed; so did the kernel
without it, because QEMU completes a ring the moment it is rung and the
off-by-one pairing of requests with answers never shows. The only tell was one
stray completion in the log. And the review then found that the line I used as
the old bug's signature, `unexpected event type=32`, is also what a correct
recovery prints on real hardware, so on the board it would not have told a
fixed kernel from a broken one. The line now names a stopped request's event
as such.

**A check that failed for a different reason.** Checking that `mount -a`
retries a device that failed at boot, typed on the USB keyboard, the second
`mount -a` never arrived. The retry was fine; the keyboard had died, because a
keystroke that lands while the kernel waits on a controller command was
dropped (a real bug, already on `main`). Typed over serial, the check passed.
A failing check says something failed, not what.

**A self-check that looked at two bytes in one view.** The first version of
the non-cacheable mapping's self-check walked the two ends of each range under
the current task's tables. A wrong 2 MB slot in the middle, or a wrong entry
in the shared tables that only an empty task's view uses, would have passed.
The review found it; the check now walks every page in every view, plus the
page either side and the kernel's own data, and a mutation of each path was
shown to trip it.

**A boundary check on offsets that cannot fail.** The compile-time assertion
that no xHCI ring crosses 64 KB tests offsets inside the DMA pool, and the
pool is aligned to 4 KB, not 64 KB, so the assertion says nothing about the
real addresses. Found by the last review of the day: the right check is the
4 KB page, which the pool's alignment makes exact. Its sibling, the page check
on the contexts, is sound, and was shown to fail with `MAX_DEVICES` set to 7.
(Fixed the next morning on #179's branch: the rings are checked against the
page, and an event ring made larger than a page now fails the build.)

## Three more, from the first boots on the boards (2026-09-28)

The Pi 400 and a 1 GB Pi 4 booted for the first time, watched over HDMI with no
serial cable, through a phone camera. Every observation came through at least
two instruments that had never been checked: the screen and the photo of it.

**A screen that stopped updating, read as a machine that stopped.** The first
boot ended on the firmware's text, partway through the line after the xHCI
command-register write, and I said it had frozen at that write. Two boots with
flags later I said the opposite: the firmware's ACPI names a serial port, so
the kernel's own lines after the exit go to serial only, and the Pi might be at
the shell with nothing reaching HDMI. Both were readings of the screen, not of
the machine. What settled it was booting QEMU with `-device ramfb` and looking:
the console server draws on the framebuffer whenever one exists (`CON_INFO`
asks `fbdev`, not the kernel's console), so an HDMI screen that never changes
means the boot never reached it. The fix to the instrument was to make the
screen report: `\FBCON` puts the kernel's framebuffer console up right after
the exit, and progress squares cover the stretch before any console exists.
Each was shown to fail on QEMU with a planted fault or hang.

**A photo read wrong, twice, each time to an answer that looked like one.** The
firmware printed only `Synchronous Exception at 0x…` on HDMI, and the kernel
now logs where it was loaded. From a 480×360 photo I read the image base
`0x376d0000`: the address fell in `.rdata`, on a `core::panic::Location`.
Correcting one digit by the image's size gave `0x376d7000`: the address fell on
a stack store between two stack stores that had succeeded. Both were readings
of blurred hex digits, and both produced a symbol name. The check that caught
them was a property the answer had to have: the loaded image is exactly
`SizeOfImage` long (0x1e9000, seen on QEMU), so a base and end read off the
screen must differ by that. A sharp photo gave `0x376df000..0x378c8000`, which
does, and an instruction that can fault. I had asked for the sharper photo
only because the answers were impossible; a plausible wrong one would have
gone through.

**A disk image that was not the card.** `make sdcard` was tested against
`hdiutil` FAT32 images, every guard shown to fail. On the first real card it
stopped with `rm: .Spotlight-V100: Operation not permitted`: Spotlight indexes
a mounted card and macOS will not let its folder go, and the images were
never indexed in time. Rerunning the old script on a fresh image passed, so the
image could not reproduce it at all. It reproduced every time with an `rm`
shim that refuses that one path: the old script failed, the fix passed. The
stand-in has to be made to do what the real thing does, not assumed to.

## Two more, from the review of the bench tools (2026-10-01)

The diagnostics built for the first boots went through a review before their
pull request (#181). Neither of its two real findings had been seen on QEMU,
because every QEMU run had been set up so that it could not show them.

**A tool built after the lesson, without the lesson in it.** The section above
ends on the property that caught two misread photos: a base and end read off
the screen must differ by the image's `SizeOfImage`. `scripts/efi-symbol.py`
was written the same day, to turn exactly those readings into a function name,
and it did not check that property. Given a base with one blurred digit it
printed a confident `symbol + offset`, and the same for a map relinked from a
different profile than the card's binary. The check had been applied by hand
and written down as the lesson, but never put into the tool. The script now
takes the relinked `.efi` as a required argument and refuses before naming
anything unless the map and the `.efi` share a link timestamp and `<end>-<base>`
is that `.efi`'s `SizeOfImage`. Both refusals were run: a base off by one digit,
and an `.efi` whose timestamp was patched.

**A flag that made the screen report could make nothing report.** `\FBCON`
puts the framebuffer console up instead of the serial one. It dropped the
serial console whenever the flag was set, whether or not a framebuffer existed,
so on a board with a UART and no usable GOP the flag removed the only console,
and every line after the exit went nowhere, the kernel's own `EXCEPTION`
report included. Every QEMU check of `\FBCON` had run with `-device ramfb`,
because the point was to see the screen, so the case without a framebuffer
never ran. The review found it by reading. The fix drops the serial console
only when there is a framebuffer to replace it with, and the control is the old
filter put back: with no `ramfb`, that boot's serial log ends at
`exiting boot services`, where the fixed one reaches the shell.

## Three more, from the storage recovery (2026-10-01, later)

The rest of the day turned two storage defects found by reading into defects
observed on QEMU, and built a committed test for each (#184 to #186). Three of
the instruments built along the way passed while blind to the thing they were
named for, and one more was blind by design and is recorded as such.

**A harness whose every tree had one answer.** The fix for the devicetree's
missing `/chosen` (#182) was checked by a host harness running the old and the
new console lookup side by side on hand-built trees. Each tree had one PL011,
so "`stdout-path` resolved" and "`stdout-path` failed, fell back to the first
PL011" returned the same node, and a lookup that dropped the last byte of a
path agreed with one that did not. The review's fix for exactly that byte
passed the harness before the harness could see it. A decoy PL011 placed
ahead of the real one in every tree made the two outcomes different; then the
old code's truncation showed (it fell back to the decoy), and putting either
old behaviour back was caught.

**A "recovered" check that saw a retry begin.** The first version of
`test-usb-hub.py --stall` (#185) passed `recovered` on the kernel's `retry 1/3`
line, which is printed before the reset and the retry run, and passed `no
transfer timed out` on the absence of a line the kernel stops printing after
sixteen recoveries, in a boot that has thirty. A recovery that never worked
would have passed both. The review found it by reading the log limit against
the measured count. The check became exact: one `retry 1/` line per Stall by
QEMU's own count, no `retry 2/`, no `giving up`, with the cap lifted while the
fault is armed. The rewind from before #184 put back then fails it with 56
first retries and 18 further for 19 Stalls.

**A Stall test that only ever stalled one direction.** The same test
corrupted CBWs, so only Bulk-OUT ever halted, and at every recovery the IN
endpoint was Running and its reset was refused and discarded. The max review
deleted the IN half of the recovery outright and every check stayed green.
It then moved one Stall from the CBW to the CSW read, and found the driver bug
the test could not reach: after a Bulk-IN Stall the device still owes its CSW,
and the driver's fresh CBW is stalled in turn, so the command gave up and
nothing mounted (fixed in #186). The test now also reads some CSWs short,
which QEMU stalls with the CSW owed, and the same deletion fails it.

**Blind by design, and said so.** The device-side CLEAR_FEATURE(ENDPOINT_HALT)
added in #186 is something QEMU does not need: the Stall test passes with it
removed, and with it sent to the wrong endpoint, since QEMU accepts any
endpoint address. The one thing QEMU can see is a refusal, and a class-type
request in its place fails the check with sixty. That reach is written into
the roadmap entry, so a green `--stall` is not read as evidence that a real
stick's halt was cleared. It is not; the board decides.

It is this document's spine again: each was found by breaking the thing
underneath (a decoy, a deletion, a moved Stall) and watching whether the
instrument noticed, and none by the instrument's own green.

## Three more, from the Pi 4's first boots with serial (2026-10-01, evening)

The early fault reporter (#187) was built so a Pi could say what the
firmware's one-line exception report does not. Its first dump on the board
said the kernel was running at EL2, and in doing so named the oldest blind
instrument in the tree.

**A log line that reported the registers, not the machine.** `identity map
installed, MMU running on our own tables` has printed on every post-exit boot
since the MMU milestone, and `mmu.rs` backs it with a check: after the
switch it asks the hardware walker (`AT S1E1R`, `PAR_EL1`) whether the serial
console is Device memory. On the Pi both passed, and neither was true of the
machine, because `TTBR0_EL1`, `TCR_EL1` and `MAIR_EL1` had been written at
EL2, where they govern nothing, and `AT S1E1R` walks exactly those tables.
The check confirmed that the tables the kernel wrote describe what the kernel
wrote. `exceptions.rs` had said since its first day that the kernel "assumes
EL1, not verified at any other EL", which is the honest form of the claim;
nothing turned it into a check, and the instrument that finally did was built
for a different question. The one-line fix that should have existed all
along, log `CurrentEL` after the exit, is step 0 of the plan.

**A round trip spent on the previous build.** The first boot after the merge
was staged from the tree before the merge had reached it, and ran the old
kernel. Nothing on the bench checks which build a card carries. What caught
it was incidental: the kernel's log lines carry their source line numbers,
and those did not match the file; the `armed` line the new kernel prints was
absent. A boot should say what it is: the image range is already logged, and
a build identity beside it (the commit, or the binary's link timestamp) would
have made this a one-second check instead of a round trip read backwards.

**A dump that ordered its fragile part before its robust part.** The
reporter prints the backtrace before the register rows, and on the Pi the
backtrace's tenth frame led the image-naming walk into a translation fault of
its own. The reentrancy guard did its job and halted, and the register rows,
which need nothing but the context the firmware had already saved, were never
printed. The instrument lost its most reliable output to its least reliable
one. Rows first, then the walk, and the walk bounded, is on the roadmap.

## Three more, and the one that worked (2026-10-02)

The day the Pi 4's firmware faults were finally read. Four of them in two
days, at four addresses, in four kernel steps, and the dumps from the
reporter built the day before were in hand for all but the first.

**A rig blind by platform.** Every check this kernel has ran on QEMU, whose
firmware gives the loader a 128 KB stack with its page tables somewhere else.
The Pi firmware gives it 16 KB with the tables directly beneath. The kernel's
deepest pre-exit calls, a debug build with the firmware's timer interrupt
landing on top, pushed past that bottom and wrote frames over the tables,
and the TLB kept the firmware running until a cold page was walked. No rig
could have seen it, and none did: the two-day search went through the xHCI,
the exit, the console and the variable store because those were where the
cold walks happened. The 2026-09-27 section of this document says QEMU
differs from the Pi exactly where the work lives; this is the sharpest case
yet, since the difference was in the one thing the kernel never measured
because it never owned it, the stack it was entered on. The fix is a stack of
its own; the lesson for the instruments is that a kernel's log should say
what it was given (`PcdCPUCorePrimaryStackSize` is a number in a public
file) before it runs on it.

**A bound narrower than it claimed, and honest about it.** The reporter's
image walk was bounded to the memory map's RAM ranges, capped at 64, and the
cap was applied before contiguous descriptors were merged. The Pi's map has
more than 64, so the walk kept the lowest ones and dropped the top of RAM,
where every firmware image lives, and a dump placed `elr` and three
firmware frames in no image. What caught it was the instrument's own line:
`bounded to 3 RAM range(s) ... (the map had more; the rest are outside the
walk)`. An instrument that states its own narrowing is caught on its first
bad reading; one that does not is caught on its first wrong one. The cap
now counts merged ranges, with the smallest giving way at it, and the line
lists the ranges.

**A diagnosis written six times and measured never.** The fault at address
0 that the EL1 drop closed was written down as "the firmware's leftover EL2
timer" in the plan, the rig's docstring, two testing guides, a Makefile
comment and the module doc, then hedged to "most likely the kernel's own
tick" in all six, before a reviewer read the dump's fields: `spsr=0x800003c9`,
EL2h with interrupts masked, `elr=0`, an instruction abort at the same EL.
No interrupt can produce that. It was the first `eret` into task 0, made at
EL2, restoring the firmware's stale `ELR_EL2`. The fields had been on the
screen all along; what was missing was anyone matching them to the
mechanism rather than reasoning from what the kernel had done last. This is
[`true-when-written`](true-when-written-postmortem.md)'s class as much as
this one's, and it is recorded there too.

**And the one that worked.** After the third firmware fault the question was
whether the firmware's table entry was zero (cleared) or garbage (overwritten),
and the instrument for it was a line in the dump: walk the firmware's live
tables for `far` and print each level's entry. It was built and checked on
QEMU in an afternoon, with the planted test fault moved to the first byte
past RAM so the walk had entries to read and the rig could require the
walk's level to agree with the ESR's. Its first boot on the board printed
`L0[0x0] @ 0x3b3fa000 = 0x3b3fa038 (invalid), neighbours: [0x1]=0x388
[0x2]=0x0`, a saved frame pointer and a count where descriptors should be,
and the two-day search ended. The spine of this document is that the
observer is a check too. Its converse held today: an observer that reads the
machine, rather than the registers the kernel wrote or the story the kernel
told, answers in one boot what six written diagnoses could not.

## Three more, from the Pi's USB controller (2026-10-03)

The day the xHCI driver met its first real controller since Parallels: the
Pi 4's VL805, behind the BCM2711's PCIe bridge. Four board boots, four pull
requests (#192 to #195), and by the end a full session over a USB keyboard
and a USB stick. Each stop on the way was a limit or an assumption that
QEMU had made invisible, and each was found by a different kind of
instrument.

**A limit sized by the only controller it had met.** The driver reserved
eight scratchpad pages, and QEMU's controller asks for none, so the number
was never exercised. The VL805 asks for 31. What caught it was the driver's
own refusal, `controller wants 31 scratchpad buffers, only 8 are
supported`: a limit that names itself when it is hit is found on the first
boot that hits it. The rigs could not have; QEMU reports `scratchpads=0`,
which the controller line now logs, so the fact is on every boot rather
than in a comment about QEMU that nothing checked. The compile-time layout
assertions caught the next mistake, a 256-byte array pushing a ring across
a page, before anything ran.

**A store that every working driver splits, and this one did not.** With
the scratchpads in place the first command timed out. The symptom was the
one predicted for non-coherent DMA, whose fix was in and whose self-check
passed, so the reading went elsewhere: the driver against the three that
work on this controller (edk2's, Linux's, U-Boot's), which all write a
64-bit xHCI register as two 32-bit halves where this one used one 64-bit
store across the bridge. The first build of the fix also added a barrier
and a probe that logged what a single 64-bit store read back as. The review
caught that the probe was the suspect access itself, able to damage the
register beside it while reading back intact, and that the round now
changed three things at once. The board round shipped with the split write
alone and passive logging, and its answer was unambiguous: Enable Slot
completed. **An instrument built to observe a suspect operation must not
perform it**; this one would have been the observer that broke the thing.

**A field read at the one instant it is not valid.** A USB 3 stick on a
SuperSpeed root port came out of every reset with `speed=0`, at boot and on
rescan, and the log said nothing more. The next build logged the port's
state before and after the reset and watched it for a second. The first
boot with it read: enabled at SuperSpeed before the reset, in Polling with
no speed at the moment the reset-complete bit was set, back at SuperSpeed
within the watch. The old code had read the speed in exactly that window,
on every boot. The warm-reset fallback built beside the watch was never
needed. The logging, not the reasoning, found it: three plausible causes had
been written down, and the right one was the least interesting.

What the three share is the 2026-10-02 lesson again from a new direction:
QEMU's controller differs from the board in its scratchpad count, its bus
and its link timing, and none of those differences can be seen from QEMU.
What found them was, in order, a limit that says when it is hit, a
comparison with code that already works on the hardware, and a log of the
state rather than the conclusion. The one instrument the review stopped,
the probe, is the one that would have taken the round's answer with it.


## Two more, from the ordering fixes (2026-10-03, afternoon)

Two barrier fixes in the xHCI driver after the board was up, #196 (a `dsb`
before the registers that hand the controller its rings) and
`pi4/trb-cycle-order` (a TD published whole, its first TRB's cycle bit
flipped last behind `dmb oshst`). Neither changes anything QEMU can see.

**Rigs that pass either way.** `test-usb-hub` and `test-el1-drop` were green
on both branches and would have been green without either fix: QEMU's
controller is emulated in the same process and sees guest memory as the
CPU last wrote it, with no write buffer between them. A green rig here proves the change broke nothing; it says
nothing about the change. Both branches said so in their own text, and
both found a second instrument. For #196 it was the image, the count of
`dsb sy` up by four. For the TD it was a mutation that can fail: with the
final flip removed, the rig went red on every device and the timeout dump
showed the Enable Slot command held in the ring with its cycle bit 0. That
proves the hold, not the barrier; nothing on QEMU can prove the barrier,
and the image is the only place it is visible at all.

**An image check written up from a sample.** A count of barriers in the
image proves they exist, not where. The first roadmap note on the
cycle-bit fix said each of the 17 `dmb oshst` sat between the `+0x8` and
`+0xc` stores, written after looking at three. Checking all 17 found five
with other instructions between the barrier and the store; the property
that held for all of them, and the one that matters, is that the first
store after each barrier is the cycle word. The note was narrowed to that.
And nothing in the tree re-runs either check: the counts were run by hand
once, and a later edit can drop a barrier with every rig still green. The
structure narrows that (one function is now the only way a TRB reaches a
live ring, so there is one barrier to lose rather than one per caller) but
does not close it: the branch's second review said so, and a scripted
disassembly check, shown to fail by deleting a barrier, is on the roadmap.

## Two more, from the evening (2026-10-03)

The same day, after the barriers were on the board: the committed check the
afternoon's section asked for, and the build line the 10-01 section asked
for. Each turned up an instrument that would have read the wrong thing.

**An image check run on the build the card does not carry.** Every
disassembly check of the afternoon (the barrier counts, the flip as the
first store after each `dmb oshst`) was run on the release image, because
release is where the pattern was tidy. `make sdcard` stages the debug
build. Writing the committed check showed the difference: in debug, the
flip after `dmb oshst` is a call into `write_volatile`, not an adjacent
store, so the afternoon's property was never true of the kernel on the
card; it was true of a kernel nobody boots. The barrier was there in both,
and the debug build is still correct, but the check was an observation of
a different artifact. The fix moved the property out of the compiler's
hands: each barrier and its store became a naked function of fixed
instructions (#198), the same in every profile, and
`scripts/check-xhci-barriers.py` checks the profile `make sdcard` stages.
Check the artifact that ships, not the one that is easiest to read.

**A build line that would have named the previous commit.** The line that
says which build is running (#199) is baked in by a build script, and the
idiomatic `rerun-if-changed=build.rs` was measured before it went in: after
a commit that changed no source (a new HEAD, the same files), the image
kept the old commit and cargo did not even recompile. That is the one case
the line exists for, a card staged right after a commit. So the script
reruns on every build, at about a second a build, and the QEMU rig reads the
identity from the staged image and requires the boot to log it and its
commit to be HEAD's; a stale ESP fails it. An instrument that says which
build ran has to be the one thing that cannot be stale, so it was mutated
before it was trusted: the idiom was the mutation.

## Four more, from the register rounds (2026-10-04)

A day of four small xHCI changes, each a board round (#200 to #203), and one
rig fix (#204). The controller changes were all spec form: on the Pi 4
every one of them turned out to write what the code before it wrote. That
is what made the instruments the day's real subject, since the only way to
know a change was a no-op was to see it.

**A claim with no instrument under it.** The first version of the RsvdP
change (#201) said in its commit and on the roadmap that the RsvdP bits
"read 0 after HCRST on every controller seen". Nothing in the tree had ever
printed them before the write; the only reads were in the command-timeout
dump, which runs after the writes and only on a timeout. The review asked
where they had been seen. One line at init printing the kept bits made the
claim an observation, and the board then confirmed it (`RsvdP kept: ERSTSZ
0x0, ERSTBA 0x0`). The sentence was true; it had simply never been checked,
and a sentence like that reads the same either way.

**A check that could not fail, said so by its own author.** The follow-up
(#202) put five registers behind one merge helper, and its roadmap note
admitted that no rig could fail on it: QEMU reads 0 in every RsvdP field,
so a helper that dropped the kept bits passed `test-usb-hub`,
`test-el1-drop` and `make test` alike. Saying so was honest and not
enough. The review moved the merge into a pure `const fn` under const
asserts, and two mutations of it then broke the build. Where the system
under test cannot produce the condition, move the property to where it can
be checked: here, the compiler. The same review moved the log line from
after the writes it reports to before them, since a write that hung the
board would otherwise have left the capture without the one value the
round was for.

**An observer shown wrong before it was trusted.** The HCRST question (is
the controller still running when it is reset?) was answered with a
read-only line (#203), and QEMU only ever shows a halted controller, so the
line had only ever printed one answer. It was mutated: with the controller
started just before the read, both lines said `R/S true ... HCH false`. The
same mutation showed something no reading could: QEMU accepted the reset
of a running controller and the rig stayed green, so only the board could
say whether this mattered. It did not; the Pi's firmware hands the
controller over halted. The review also caught that the first version read
HCH and then printed before the write, and a serial line takes long enough
for a controller that was still halting to finish.

**A rig that failed a kernel that never ran, and then lost the evidence.**
One `test-usb-hub` run reported five FAILs. The transcript, 667 bytes, had
no kernel line in it: QEMU's own firmware had stalled in its USB boot. An
instrument that grades a run it never observed reads exactly like a
regression. The fix (#204) calls that case INCONCLUSIVE, and only that
case, because the loose version, "no kernel line", would also have hidden
a kernel that hangs before printing; a saved passing transcript showed
such a kernel ends on `BdsDxe: starting`, and the self-test now holds that
case graded. Its review found two more blind spots in the fix itself: a
count of stalls has no denominator, so it grows the same at any stall rate
(every run's verdict is logged now, and the stall prints as a rate); and
the rerun the rig asks for overwrites the transcript, which is how the
first stall was lost and why its fixture had to be transcribed from the
session that saw it. A verdict that says "run it again" has to keep what
it saw first.

## Four more, from the night (2026-10-04, after the closeout)

The evening closeout ended on *build the observation into the change, and
review the observation as hard as the change*. Three PRs followed the same
night (#205 to #207), and each found a blind instrument, two of them built
that night by the session that had just written that sentence.

**A log field that said what the code meant to do.** The halt before HCRST
(#205) added a field to the reset line, `halted here first`, set from the
condition that decided whether to halt. QEMU hands the controller over
halted, so the halt path was run by mutation: the controller started before
the handover read. A second mutation then kept it running and skipped the
halt. The line printed `HCH false` at the reset write, which caught it, and
beside it `halted here first true`, which lied. The field reported the
branch, not the act. Renamed `found running`, what was read, so a halt shows
as `found running true` beside `HCH true` and a missing one as `HCH false`.
Only the mutation that removed the thing the field described could show the
field wrong.

**One verdict for three failures.** On the Pi, `root` was refused for the
first seconds after the prompt and accepted a few seconds later. The login
says `Login incorrect` for a wrong password, for no `/etc/shadow` entry, and
for any read error from `fsd` other than "no filesystem yet". Nothing on the
screen could say which, and the password is not echoed, so the capture
could not even rule out a typo. #206 gives each lookup failure its own line
and leaves the verdict alone, each line forced once on QEMU by a mutation.
Four boots since have not refused, so the instrument is armed and has
reported nothing yet. That is still better than the old state, where a
recurrence would have taught us nothing.

**The instrument a refactor quietly blinded.** `check-xhci-barriers.py`
requires each barrier store in the image exactly once *and at least one call
to it*. Before #207, `write32` was the store's only caller, so routing a
write around the barrier left the store uncalled, dead, and the check red.
#207 split the writes into handles, and `Kept32::write` called the store
directly beside `Whole32::write`: two callers, so rerouting either left "at
least one call" true. Nobody had asked. It turned up because the review
said a docstring example was vague, and the corrected example was tested
before it was written: callers went from 2 to 1 and the check exited 0. The
reserved-bit writes now go through the whole writes, one caller per store,
and a reroute fails (`found 0 times`). The next review then found the claim
made of that fix still too wide. A reserved-bit write routed around the
whole write is not seen either, since the doorbells keep calling it. That
was shown by mutation too, and the comments now say so. A change that alters
a function's callers can blind a check that counts calls, and nothing in the
check will say so.

**A mutation read through a stale image.** The first run of that mutation
called the script directly on the kernel image already in `target/`, built
before the mutation, while the rebuilding `make` run beside it had its
output hidden. The result, green with two callers, was about the old code.
It was caught because the count had not moved. A mutation test has an
observer of its own, here the image the script reads, and it has to be shown
to be looking at the mutated build: the rerun through `make`, output shown,
said 1 caller.

## Six more, from the storage and C-library day (2026-10-05)

Eight PRs (#209 to #216), each reviewed, and the reviews kept finding the
same thing: a check written alongside the change that could not have failed.
One instrument was the system's own.

**The supervisor's heartbeat saw only what its sampling let it see.** `cp`
of a 758 KB file had `fsd` restarted as wedged near 170 KB. The first account,
written into the roadmap, was one request too slow for the 2.5 s limit.
Counters put into `fsd` said each 2 KiB write finished inside two ticks. The
heartbeat samples task state at the tick, and the tick reaches the CPU only
at EL0, so a tick fired during a disk-read syscall is taken as `fsd` returns
to EL0, when it is runnable by definition. Every sample of a server busy in
the kernel reads runnable, so a long enough stream of requests looks like a
wedge: 128 samples in a row (`WEDGE_TICKS`), which the 758 KB `cp` gave it. Found by measuring the thing
the observer was judging, not the observer's verdict (#211).

**A program that printed the number and exited 0 whatever it was.** The
first `cmem` mallocd the heap and printed its size, `heap 1048576`, and
returned success on any size. With 64 pages it printed `heap 262144` and
still exited 0, so only a person reading the line would see the regression.
Found by the review of #210; `cmem` now fails under 1 MiB, and `make
test-heap` reads its exit.

**A summary that every passing line also contained.** `test-crename` graded
`"crename: ok" in out`, and every passing check line begins `crename: ok`.
A run cut short after its first check would have passed, and the rig typed
`ls /` on that first line instead of waiting for the end. Found by the
review of #215; the rig now waits for and grades the summary line exactly.

**A value compared with itself.** `cfstat` built the struct it expected from
the zero struct plus the four fields `fstat` fills, copying `st_uid` and
`st_gid` from the result itself, and `/etc/passwd` happened to be 0:0. Had
`fstat` never filled them, or filled them from the wrong offset, the check
still matched. Found by the review of #216; the rig now compares them with
`ls -l /etc/passwd`, which reads them through the shell's own path, and a
mutation reading uid from the gid offset fails it.

**A path that the layer below fixed anyway.** The `..` collapse in libc was
tested with `rename("/etc/../x", ...)`. With the collapse removed by
mutation, the test still passed: `fsd` follows `..` entries on disk itself.
The library's part only shows where `..` climbs out of a MOUNT, which no
disk can resolve, so the check now uses `/mnt/f/../..`, and the mutation
fails it on both formats. The mutation was run because the check was new;
had it not been, the check would have been believed.

**A test image that could not show the bug.** The review of #212 found the
free-cluster scan bounded by the FAT's capacity, not the volume's clusters,
so the zeroed entries a rounded-up FAT holds past its last cluster read as
free. The test image's FAT is exactly the size of its volume, so no rig on
it could ever reach them. A copy with 1,000 sectors cut from its recorded
size, filled from the Mac, made the bug reachable: with the old bound the same `cp` wrote about
500 KB past the volume, and `fsck_msdos` named the chain out of range; with
the new one `cp` says `disk full` and `fsck_msdos` finds nothing.

And the one that worked the other way: `cfstat`, written to check that
`fstat` zeroes what it does not fill, failed before the zeroing was even
in, and the reason was larger than its subject. The picolibc port had been
built against the hand-rolled `struct stat`, so `fstat` wrote a program's
file size into `st_dev`/`st_ino`, and Proem's file identity had been the
file size. A check that compares the whole struct, not the fields under
test, saw what a field check would have passed.

## Four more, from the C runtime (2026-10-05, evening)

Steps 1 to 3 of the C-hosting plan (#219 to #221), each with a rig that
passed on its first run. Three of the four were found by the review, one
while writing the check.

**An exit check that read every exit line.** `test-cargs` first graded "every
CARGS exited 0" by counting `exited (code 0)` lines in the whole transcript.
The fence's `echo` and the Rust `ARGS` each supply one, so a C program that
exited 1 would still have been counted among enough zeros. Found while
writing the next change to the rig, before any boot relied on it; it now
reads the exit line that follows the C program's own last output.

**A remote check given a local path.** `cremote` and `cbig` gained their path
as an argument, defaulting to the old remote one. Given a local path, the
remote read became a local read, the "remote write is refused" check was
refused for the read-only fd rather than for being remote, and `cbig`
compared a local file with itself. Every line said ok. Found by the review
of #219; both now refuse a path that does not resolve to a remote mount,
and a mutation making that test always say "remote" fails both refusal
checks.

**A check whose setup failed into its own expected answer.** `cerrno`'s two
mode checks opened a file and then wrote to the read-only fd or read the
write-only one, expecting `EBADF`. The `open` was never checked, and a failed
`open` returns -1, for which the library answers `EBADF` itself, without
asking the server. So a broken `open` would have passed the two checks meant
to reach fsd. Found by the review of #220; each `open` is a check of its own
now.

**A bound named as tested that the rig cannot reach.** `test-cargs` called
its fifteen-argument case "the longest vector a command line can stage". It
is the most arguments, but 163 bytes of the 512 `crt0` sizes its buffer by,
so the code at that bound never ran. Found by the review of #219; the
docstring and the plan now say the byte bound is not reached, and why: the
shell's 128-byte line keeps every blob far below it.

## Nine more, from the C-hosting finish (2026-10-06)

Steps 3 to 8 of the C-hosting plan (#221 to #226), each reviewed until a
round found nothing. Seven of the nine were found by a review, two by a
control run on purpose. Four of the nine were made by the previous round's
own fix, which is
[`repairing-the-repairs-postmortem.md`](repairing-the-repairs-postmortem.md)'s
spine meeting this one's: the repair added an instrument, and nobody mutated
the instrument.

**A wire check that never saw a syscall number.** `check-wire-constants.py`
matches names exactly, and the C header spells the syscall numbers
`SYS_GET_ENV` where `syscall-abi` says `GET_ENV`. So none of the fifteen was
ever compared, and a typo in one would have made every C program call
another syscall at start-up with `make test` green. Found by the review of
#221; the script now pairs every `SYS_*` with its Rust name, with a floor,
and a mutated number, a renamed one and a deleted one each fail it.

**An expectation copied from the program under comparison.** `test-cenv`
checked `getenv`'s answers against the values `printenv` printed. Had
`printenv` lost `PATH`, the check would have expected "unset", and a C side
broken the same way would have passed. Found by the review of #221; the
expected values are the rig's own, and a control with the shell's default
`PATH` changed fails exactly the two `PATH` checks.

**A comparison of two outputs from one decoder.** #223's `stat` check
compared its record with `fstat`'s, both decoded by the new shared
`stat_from_record`, so a decoding mistake would have agreed with itself.
Found by its review; `cerrno` now checks the mode and owner of two files as
`debugfs` reads them off the ext2 image. A control swapping uid and gid in
the decoder passed the old comparison and failed the new one. The new check
found something on its first run: `/etc/shadow` on that image is owned by
the build host's user (501:20), the carried "ext2 uid 501" item.

**A routing check that two servers answer alike.** With `stat` of a `/net`
path sent to fsd instead of `netd` (a control), "`/net` is a directory" and
"a missing `/net` file is `ENOENT`" both still passed: fsd also has a `/`,
and also says a missing file is missing. Only `/net/ip` told the servers
apart. Found by running the control, not by a review; the `/net` routing was
later taken back out for another reason.

**A tolerance wider than the error it was for.** `test-cclock` allowed the
guest's clock 2 s across a 9 s gap, so a clock 20% wrong passed. Found by the
review of #224. The first tightening, half a second plus 3%, still passed a
control clock made 5% fast (9.55 s against 9.09 s); the gap is 20 s now and
the slack 0.3 s plus 1%, and the 5% clock fails (22.11 s against 21.08 s)
while a correct one passes with 0.01 s to spare. A clock 1000 times slow
passed all nine of `CCLOCK`'s own checks: only the host's clock could see it.

**A by-path check that echoes what it was given.** `test-include` proved
every staged header there by `ls -l` with the file names as operands. `ls`
prints an operand as typed, and FAT32 and exFAT look names up regardless of
case, so the check proved existence and size and nothing about a name's
case, which is what the day's FAT32 fix was about. Found by the review of
#225; the report says what it proves, and the listings carry the case check.

**An observer that quietly finished the job.** `test-cpp` had clang compile
the guest's preprocessed output as `-x c`, with picolibc's include path. A
guest `cpp` that left `#include <stdio.h>` unexpanded would have passed,
clang resolving it from the host. Found by the review of #226; it is
`-x cpp-output` now, and a file with an `#include` left in is a fatal error
there, where `-x c` passed it.

**An exit read for a command never typed, then one borrowed from the next.**
`test-cpp`'s first run reported "cpp picodemo.c exited 0" for a command the
harness never typed: with no echo of it in the transcript, the search read
the whole transcript and found `hello`'s exit. Fixed on that run to read
after the command's own echo; the review of #226 then found it unbounded
the other way, so a run that faulted (no exit line) would borrow the next
command's. It stops at the next command's echo now.

**The fault count, read from a buffer that a kill throws away.** Every QEMU
rig counts fault lines in QEMU's `-d int` trace. Most read it while QEMU ran,
though `drive-qemu.py`'s own `main` warned that QEMU buffers it; the second
review of #226 moved four rigs' reads after `stop()`, and the third found
that `stop()` sent SIGKILL, which discards the buffer anyway. So a fault in a
rig's last command could have been missed in every rig the project has.
Fixed once, in the harness: `stop()` sends SIGTERM, whose exit flushes the
log, and `aborts()` stops the guest itself before reading, so no rig can read
it early.

One more from the same day belongs to this family though it is no observer:
a high-byte input added to catch a lexer leaning on `char`'s sign, with the
reference forced to unsigned `char` like the target, so the one difference it
was for could not show. The third review of #226 found it; the reference is
built both ways now, and the guest must match both. Built both ways, the two
give the same output for those bytes: `cpp` does not lean on the sign there,
and the input proves the bytes survive, not that a sign bug would be caught.

## Ten more, from the editor's console (2026-10-07)

Three of Edit's four items and the first steps of the fourth (#227 to #233),
each reviewed high and then low. Six of the ten were found by a review, four
by a control run on purpose. The day's best instrument went the other way: a
rig that reads the framebuffer back by pixel, decoding each cell with `cond`'s
own font, found a kernel bug no other rig could have seen (#227, the FP/SIMD
registers never saved), because it was the first observer that looked at what
a program had actually drawn.

**A control whose two halves never met.** `fpprobe | fpprobe -` was meant to
switch between two tasks that both held live vector state, and the FPCR
control (the kernel's FPCR restore removed) passed. The first probe wrote its
first line into the pipe and blocked until the second read it, which was after
the second had finished, so the two spins never ran side by side. Found by
running the control; the probe reports once, at the end, and the control fails
with `first: fpcr`.

**A register saved and never checked.** The same probe compared all 32 vector
registers and FPCR, and not FPSR, so removing FPSR's restore left `make
test-fpsimd` green. Found by the high review of #227; each probe sets its own
FPSR flags now, and that control fails with `first: fpsr`.

**A fill that looks the same scrolled.** `test-cond-vt`'s first step filled
every row with `#` and claimed that the bottom row's last glyph must not
scroll the screen. A scroll there shifts identical rows. Found by the high
review of #228; each row is its own letter, and a mutation scrolling only on
the bottom-right cell turns 873 cells red.

**A refusal folded into "unknown".** `ioctl(TIOCGWINSZ)` and
`ulib::screen_size` turned a kernel refusal into "size unknown", which on a
serial console is also the right answer, so `test-cwinsz`'s serial boot could
not see the `CON_INFO` gate closed again. Found by the high review of #230; a
refusal is `EIO` now, and the gate control fails both serial checks.

**A step counted done whatever its wait said.** `test-nav-keys` appended each
step to its done list after the wait, not on the wait's success, so the login
check passed with login's filter removed and `Login incorrect` on the screen.
Found by running that control; a step counts only when its wait matched.

**A check that an undelivered key passes.** The same rig typed `echo a`, six
navigation keys on USB, then `b`, and looked for `ab`. If no USB key reached
the shell at all, `ab` printed just the same. Found by the high review of
#229; a USB `x` among them makes it `axb`.

**A leak check on a program that never exits.** "Nothing of the Down left for
the shell" could only fail if `more` exited right after the key, and with a
3147-line file it never did. Found by running the `more` control (it passed
that check while failing the real one); the check was removed.

**A wait the probe was never in.** `test-kbd-queue`'s message-wait check had
the probe write to the console during its spin, so it would be blocked in
`con_write`'s call to `cond`. `cond` answers within the tick, so the probe
was almost never in the wait when a tick landed, and the check passed with
the waits discarding bytes again. Found by running that control; the probe is
now a pipeline's last stage blocked in `MSG_RECV` for three seconds.

**A probe that drained its own input.** `readkey spin` read every byte
waiting before it exited, so the bytes the kernel's exit and message waits
threw away were never missed, and #232's rig could not see that the PR's
headline case, an editor redrawing, was still losing keys. Found by the high
review of #232, by reading; `readkey spin keep` exits without reading, and
`echo kept` typed meanwhile must run whole in the shell.

**A full queue the check never filled.** #233's whole-key check sent 62
letters then Up: ESC and `[` fit in the two places left and only `A` met a
full queue, so the branch that drops the rest of a key whose front did not fit
was never reached, and could be broken with the check green. Found by the high
review of #233; 63 letters reach it, and both the no-take-back and the
never-drop mutations fail.

## Nine more, from the Ctrl-C plan and `poll` (2026-10-08)

The rest of Edit's request and the `poll` that followed it (#235 to #240),
sixteen high reviews. Six of the nine were found by a review, three by a
control run on purpose or by its output looking wrong. The day's best answer
to an instrument that could not see went furthest: the keyboard queue moved
out of the kernel into the `keyseq` crate, where `make test` can push bytes
at chosen ticks, because no QEMU rig could time the case that mattered.

**A rule masked by its neighbour.** `test-kbd-cut`'s check that nothing typed
after a kill is eaten (decision E1) passed with E1 reverted, because at typing
pace E2's 40 ms bare-Escape interval had already reset the parser before the
next key arrived. Found by running the control: only E1 and E2 removed
together failed it. The rule is now a host test, `nothing_typed_after_an_interrupt_is_eaten`,
which pushes the next byte at the same tick.

**A slot assumed.** `test-kbd-mode`'s "the next task in a raw task's slot
starts cooked" looked for `mode cooked` and never confirmed that `readkey
mode` ran in the slot the raw run had used. Found by the first high review of
#235; both modes print their slot, and the check compares them.

**A wait arm with no check.** Ctrl+\ interrupting the boot shell's stuck
`wait` was a new line in `keyboard_interrupts_wait` that no step exercised.
Found by the same review; the rig waits on `recv` and presses Ctrl+\, later
behind 70 queued letters.

**A no-zombie check that never queued anything.** "A raw owner's queued
Ctrl-C left no zombie" passed whether or not the 0x03 had reached the queue
when the program exited. Found by the fourth high review of #235; `echo qk`
typed behind the Ctrl-C must run as the shell's next line, which proves the
queue held both.

**A readback the recipe could not tell apart.** `test-ctermios` checked that
`tcgetattr` gave back what Edit's raw recipe set, and the mutation "settings
not stored" survived: the recipe only clears flags the console already
lacks, so the fixed settings read back the same. Found by running the
control; a check now sets flags the console never has.

**A reset both runs made themselves.** "The next program starts with `ISIG`
set" could not fail, because both earlier `ctermios` runs turned cooked
before ending, so the kernel's reset at death was never what made the third
run cooked. Found by the first high review of #236; a run now ends by Ctrl+\
while still raw.

**A pass that an error message could give.** `test-edit` counted the editor
open when `hello.txt` appeared after the command, which an error naming the
file, or the shell's "not found", would also satisfy. Found by the first high
review of #240; it waits for Edit's status line, `Line 1  Col 1`.

**A check that a skipped fd passes.** `test-cpoll`'s "with fd 1 ready, fd 0 is
answered too" ran with nothing typed, so a `poll` that skipped fd 0 also
answered `key=0` at once. Found by the second high review of #240; a key is
typed before the poll, and the answer must be `POLLIN`.

**A mutation harness that ran nothing.** The mutation run for #240's third
round wrapped each rig in `timeout 300`, which macOS does not have. Every run
failed to start, the `grep` for `FAIL` printed nothing, and three mutations
read as survivors until the emptiness itself looked wrong. Found by that;
the rerun prints each rig's "driven to the end" line beside the failures, so
a run that did not happen cannot read as a pass. The family's spine in one
line: the harness that runs the controls is a check too.

## Six more, from the stale reply (2026-10-09)

One fix, #244, built three times over four high reviews, with a new rig,
`test-call-interrupt`, rebuilt for each design. Three of the six were found
by running a control and finding it passed, two by review, one by a hang
that turned out to be the rig's image and not the kernel.

**A control the serial line could not fail.** The first design's read-ahead
during a call was guarded by keys typed while the call was held, and the
control (the read-ahead removed) passed: QEMU holds a serial byte until the
guest reads it, so nothing typed on the serial line is ever lost to a guest
that is not looking. Found by running the control; the keys moved to QEMU's
USB keyboard.

**And a control six keys could not fail.** On the USB keyboard the same
control passed again: QEMU's keyboard queues sixteen events, and six keys,
pressed and released, fit. Found by running it; seventeen keys overflow the
queue, and the control then lost eight of twelve `k`s.

**A timing check the script's own sleeps satisfied.** "The call ran to the
peer's answer" was `waited >= hold - 1 s`, and the script slept and typed
for longer than that before it began to wait, so a call cut short at 0.6 s
still read as 3.6 s. Found by the first high review of #244. The checks now
read a snapshot of the transcript 0.8 s after the key, far inside the hold.

**A control whose wrong answer was the right one.** The drain design's "the
abandoned call not recorded" control passed: in the rig's first order, the
late answer the next call took belonged to a second interrupted `cd` to the
same missing directory, so it said "no such file", exactly what the next
call's own answer would. Found by running the control; the steps were
reordered so the late answer ("exists") and the right one differ.

**A guard that compared times, not contents.** One run of the drain design
hung, and it looked like a kernel bug. It was the rig: run directly instead
of through `make`, it booted the image the last mutation control had built,
the "answer not dropped" kernel, whose predicted symptom is a hang. `git
checkout` had restored the source; nothing rebuilt the image, and the rig's
staleness guard, which compares modification times, saw nothing newer than
it. Found by six reruns with debug lines that all passed. Every run since
goes through `make test-call-interrupt`, which rebuilds the image first.

**A prompt check that searched the wrong text.** "The prompt is back" took
the text after the echoed command, and when the echo was not found it took
the whole snapshot, where any earlier `# ` counted. Found by the second high
review of #244; the echo must now be present and the prompt must follow it.

## Four more, from the guard that replaced it (2026-10-09, afternoon)

The last case above was fixed the same afternoon (#247): `scripts/srcid.py`
stamps each ESP with the git tree id of the source it was staged from, and
`drive-qemu.py`'s `Guest` refuses an image whose stamp is not the tree's. Its
control was the morning's trap itself, reproduced (a mutant built, `git
checkout`, the old guard passing and the new one refusing). That control
proved the case the guard was built for and nothing else, and the guard,
being an instrument, had blind spots of its own. All four were found by
Hans's high review of #247, none by a run.

**A guard that broke the rigs it guards.** `test-early-fault` and
`test-el1-drop` boot an ESP directory through vvfat and hand `Guest` a
placeholder path that does not exist, so the guard's `open()` raised before
QEMU started. I had confirmed the guard on `test-heap`, a rig that boots a
disk image like most of them. Now `Guest` takes `stamp_from`, and the check
reads `\EFI\ORBS\SRCID.TXT` from a directory; both rigs pass and refuse a
changed tree.

**A stamp taken at the wrong end.** The tree was hashed after every program
had been built, so an edit made during the build would be stamped as the
source of binaries compiled before it: the exact staleness the guard exists
to refuse, written in by the guard. Now the tree is hashed before the build
and again at the stamp, and a difference fails the build.

**A boot that never asked.** `run-guest.sh` starts QEMU itself, so it never
went through `Guest`, while the docs written the same hour said every boot
did. Its `NO_BUILD=1` mode, kept for mutation runs, was the stale-image case
left open. Now it asks `srcid.py require` and exits 95.

**A refusal described for a stamp that was not there.** The module doc said
an image whose data partition came from an older ESP holds two stamps and is
refused. The ext2 and exFAT payloads copy `/bin` and `/include` from the ESP,
never the stamp, so such an image held one stamp and passed. Now both
payloads carry it as `/etc/srcid`.

The four share a shape: each was a rig or a build step of a different shape
from the one in mind when the guard was written (a directory, not an image;
an edit during the build, not after it; a script that launches QEMU itself;
a partition built separately). The control could not see them because it was
chosen for the case the guard was built for. **A new instrument needs its
controls chosen against its own blind spots, not against the bug it was
built to catch**, and for a guard that claims "every boot", the first control
is to list every boot.

## Three more, from the Escape key (2026-10-09, evening, to 2026-10-10)

**A change that blinded its own controls.** #253 first made the USB Escape
key send a bare ESC, then, after its first high review, changed `keyseq` so
that a bare ESC followed by any byte but `[` or `O` is Escape and then that
byte. Every control that proved a rule by typing a letter after an Esc and
checking the letter survived (`test-kbd-cut`'s checks 2, 3 and 6, the E1 and
E2 host tests, the three new USB tests) now passed whatever the rule did: the
parser kept the letter itself. Nothing went red, because nothing could. I
caught it by asking, before running anything, which checks had leaned on the
old refusal; the fix was to type `O`, which the new rule still treats as a
sequence's start, and to run each check against its part removed. Every one
failed as it should. **A change that widens what a system accepts silently
blinds every check whose control relied on the old refusal**; the question to
ask is which inputs the new rule still treats specially, and to build the
controls from those.

**A check that could not fail, on main too.** `test-kbd-mode`'s `zq` check
was documented as failing with the queue's parser not fed the boot shell's
interrupt byte (E1). With E1 removed it passed, on #253's branch and on
main's version alike. The first explanation was E2: the queue closes a bare
ESC 40 ms after reading it, long before the Ctrl+\ typed 0.5 s later. But it
also passed with E1 and E2 removed together, which E2 could not explain. A
first attempt (typing the Esc and the Ctrl+\ 20 ms apart) changed nothing,
because it reasoned about when bytes arrive, where the queue goes by when
they are read. The transcript of the E1-and-E2 run showed the answer: the rig
typed the shell's next command, `readkey spin 100 keep`, between the
interrupt and the probe, and its `r` ended the Esc under the new `keyseq`.
#253 printed the check as a note rather than a pass; #254 made `Ozq` the
shell's next line, and it now fails with E1 and E2 removed together. E1 alone
no rig can see, since the shell's wake outlasts E2's interval, so its host
test is the check. The general shape: **the bytes a probe means to test must
be the first the system reads after the event**; anything typed between is
an input too, and may do the probe's job for it.

**A verdict that was another verdict.** The new "Escape then q quits `more`"
line in `test-nav-keys` tested only that the `more` step finished, which
"driven to the end" already required, so it could not fail on its own; and
it and the `k7` line pass with Escape unmapped, where only the READKEY check
sees the mapping, while the records said each check fails with its part
removed. Both found by the second high review. The line was folded into the
`--More--` count, and the docstring now says which check sees what. A
dependent line reads as independent coverage, and a count of passes is only
as honest as the independence of what it counts.

## Seven more, from the multi-core rigs (2026-10-10)

Steps 4(c) and 4(d) of the multi-core arc (#265, #266) built the SGI between
cores and the placement of programs on them, and `make test-smp` grew a check
for each. Seven of its instruments, or the measurements beside them, could
not see what they were for until something broke them.

**A failure pattern that missed a wording.** The first green run of 4(c)
printed `core 0 (the boot core) cannot be sent an SGI` on the `-smp 1` boot,
and the rig passed: its pattern for a core that cannot be kicked was
`smp: core N cannot ...`, and the boot core's line put `(the boot core)`
between the two. The line itself was noise (a uniprocessor GICv2 reads
`ITARGETSR` as zero), but a real failure in that wording would have passed
the same way. **A pattern written for the lines one has seen is blind to the
line one has not**; read the transcript of a green run for anything shaped
like a failure the pattern does not take.

**A check that trusted a timing.** The kick's boot check held the kernel
lock for 50 ms after the SGI and required no answer meanwhile, to show the
kicked core's handler waits for the lock. It assumed the SGI arrives inside
the 50 ms; a slower delivery would have passed a handler that skipped the
lock, the defect the check existed for. Found by the high review. The check
now acknowledges the interrupt before the lock and records which one each
core waits with, and holds the lock until it sees the kick itself waiting,
retrying when a tick got there first. **Decisive by observation, not by a
fixed window**: a hold long enough on one host is short on the next.

**A control masked by another mechanism.** With the partition removed, so
the boot core could take programs, the placement checks stayed green: with
two probes and three idle secondaries, the idle-core kick sent each new
program to a secondary before the boot core's round reached it. The
partition was real and the rig could not see it. Four probes in one pipeline
on four cores, more work than secondaries, separate the two: three at once
with the partition, four without. **When two mechanisms produce the same
outcome, a control for one needs the case where the other cannot.**

**A regex the shell's echo satisfied.** "The shell answered after the
kill" waited for `after-the-kill` and the prompt, and the shell echoes the
typed `echo after-the-kill` before running it, so the check passed whether
`echo` ran or not. Found by the high review; it now takes the output on a
line of its own. The same shape as the 2026-09-06 shells that printed the
same prompt: **an input the rig types is in the transcript too.**

**A check red for a correct kernel.** The kill check compared the core that
ended `coreprobe hold` with the core the probe said it started on. A program
moves between secondaries whenever it blocks, and the probe's own "holding"
line is a call to the console server, so on one boot it started on core 3
and was ended, correctly, on core 1. It now compares with the core the kill
line names. This file's 2026-09-20 rule: **a check that can turn red for a
cause outside its subject is as broken as one that cannot.**

**A notice that was not where it was looked for.** `SMP=4` adds a line,
`booting with -smp 4`, to the driver's stderr; two of the ten rigs run under
it are shell scripts that capture the driver's output into a variable, so
their logs lacked it and read as "not applied". Their own transcripts said
`MADT: 4 cores` on every boot. The run was right; the notice was not where
the summary looked. **Confirm a setting from the guest's own account of
itself, not from the harness's account of what it passed.**

**A measurement of the artifact that does not ship.** The idle-core kick
looked like 8 to 10 us a syscall under TCG on four cores, measured in
alternating rounds, enough to want a per-wake-site flag the review had
suggested. The rigs boot a debug kernel, unoptimized; on a release kernel
the difference was not measurable (13.2 to 13.8 us with the kick, 13.3 to
18.7 us without). The flag would have added a rule to every place a task
becomes runnable, for a cost a real build does not have. The 2026-10-03 rule
again: **check the artifact that ships.**

## Five more, from the one-disk stick (2026-10-14)

`make bootstick` (#293, #294), the root by its type (#295) and `parttable`
(#296) each came with a rig or host tests and a mutation for every check.
Five of those instruments could not see what they were for until a review
or a run showed it.

**A self-test written from the code's own mistake.** `homes_from_passwd`
read Unix's seven-field passwd (uid in the third field, home in the sixth);
this project's is `name:uid:gid:home`. Its self-test fed it
`ann:x:1002:1002::/Users/ann:/bin/sh`, the format I believed in, so the
code and its test agreed and every home carried from a `make stick` stick
would have gone to root. Found by the high review, which read
`accounts::parse_account`. **A test whose input comes from the same belief
as the code checks the code against itself.** The input now comes from the
format's own source (`mkpasswd.py`'s output in the rig, the real field
order in the self-test).

**A check that said "file for file" over four files.** The Pi stick's
firmware check compared `RPI_EFI.fd`, `config.txt`, `start4.elf` and one
overlay against the pinned zip, which ships fifteen. A filter that dropped
`fixup4.dat` or a device tree would have passed, and the Pi will not boot
without them; QEMU cannot run pftf to show it. It now compares every file
in `unzip -Z1` but the readme, and a mutation installing one file short
fails it. **A check's name is a claim; count what it compares.**

**A rig built for the case I pictured.** #295's three new boots all ran
with the kernel naming the boot partition, the case the rule was designed
around. The review found the rule broken exactly when the boot partition is
unknown: the ESP or a data partition came up as a writable `/`. The rig
could not have failed for that, because no boot it made reached the case.
The fourth boot reaches it by booting `esp.img` from NVMe, which the kernel
cannot drive, so the disk under test goes in as virtio's fallback and
`BLOCK_BOOT_START` answers 0. **Before trusting a rig for a rule, list the
inputs the rule branches on and check each has a boot.**

**A mutation caught as a crash.** Mutating #294's fix so an unmountable
ESP was always refused made the rig exit 1 with a traceback and no check
lines: its own mount of the still-broken ESP raised. The mutation was
caught, by accident; the rig graded nothing. The check now takes a failed
mount as "not repaired". **A crash is not a failed check: a rig must grade
the condition it exists to test, including when that condition breaks the
rig's own tools.**

**Exit codes that looked like mutations caught.** The first mutation pass
on #293 printed `rc=2` for all four mutants, which reads as four caught.
None was graded: the stale-image guard refused every boot, because the
mutated writer is in the source hash. On #295 one mutant was refused the
same way because I edited `CLAUDE.md` while its image built. Both were the
guard working. Read without the check lines, though, each looked like a
mutant caught. **A nonzero exit says a run stopped, not that a check
failed: read the FAIL lines.** The writer's mutations now run with
`OUROBOROS_STALE_OK=1`, the reason stated in the rig, since the image they
boot contains none of the writer.

**And one that worked:** `parttable`'s nineteen host tests passed on their
first run, which this file has learned to distrust, so six mutations went
in before anything else (no backup, unread taken as no, no header CRC, no
capacity bound, the signature ignored, any type a root) and each failed
them. The review still found a case none reached, a GPT copy unread partway
through its array, and wrote the mutation for it.

## Two more, from the linker choice (2026-10-14, evening)

Fixing the second review round of `make CLINK=devtools` (DevTools's `ld`
for `/bin/edit` and `/bin/cpp`), a test of whether `ld` is rebuilt when a
source is deleted printed "ld kept". Two of my own instruments then sent
the diagnosis the wrong way before the third found the cause.

**A grep that matched the flag, not the file.** To see whether the record
of `ld`'s inputs still named the deleted `extra.c`, I ran `grep -c extra`
on it and got 1. The record was right: the match was `-Wextra`, in the
compiler flags it also holds. I began reasoning about a record that was
not rewritten. **A count says something matched, not what: print the
match.**

**A rig whose arguments arrived as one.** The next run put its make
variables in one shell variable, `B="BUILD_DIR=... CLINK=devtools
LD_DIR=..."`, and passed `$B`. zsh does not split words, so make got one
argument, took it as a target, and stopped; every line of my harness
printed "ld kept", now even for the source added. The trap was a known
one, and the harness read make's output only for one pattern, so a make that ran nothing
looked like a make that rebuilt nothing. **A harness must tell "did not
run" from "ran and found nothing"; this one printed the same word for
both.** The arguments are now written out, and the third run, with `ld`
backdated by `touch -A -10`, rebuilt it: the cause was make's whole-second
timestamps (the evening's section of
[`repairing-the-repairs-postmortem.md`](repairing-the-repairs-postmortem.md)).

**And three more the same night, from the mutation controls of #300.** The
mutation that removed the kept-image refusal let bootstick go ahead, write
the stick and, its write having succeeded, delete the kept image; the rig's
next line opened that image and crashed. The mutation that wrote no
firmware manifest crashed the rig the same way, on a step that removed the
manifest before testing the fallback. Each was "caught" only by the
traceback, the exact failure this file recorded from #294 this morning, and
each was a step that assumed the step before it had worked. Both now grade
an absent file as a failed check, and both mutations fail their own
checks. The third was my mutation harness: it read the rig's last line of
output as its summary, and on a run that printed nothing it crashed instead
of saying so. **Every step after the one a mutation breaks is running on a
state nobody designed for; it has to grade that state, not assume it
away.**

## Six more, from the C library (2026-10-15)

DevTools's nano-malloc note (#301) went through three reviews in a day, and
the defect it ended up fixing had lived in `main` for seven weeks behind an
observer that said NO to everything.

**A build system's probes, all answering NO.** picolibc's meson build asks
the compiler, flag by flag, whether it takes each optional flag, and leaves
out what it refuses. Our cross file put `--ld-path` on the compiler line;
clang warned it unused on every compile; meson probes with
`-Werror=unused-command-line-argument`; so 30 of 31 probes failed, and the
library was built without `-fno-builtin-malloc`, `-fno-builtin-free`,
`-frounding-math` and the rest. The one YES was
`-Wno-unused-command-line-argument`, which picolibc then adds to every
compile, silencing the one warning that would have shown it. It surfaced
only when newlib's binned malloc, built for the note, faulted on its first
`calloc` (`memset(mem, 0, -8)`), and the hunt for why led to the meson log.
Without `-fno-builtin-free` the nano-malloc `main` shipped had been deleting
a chunk's size store before `free` all along, and could hang in `realloc`.
**A probe that answers is not a probe that works: read what it was asked
and what it said, at least once.**

**A ratio whose denominator carried the start-up.** The first `make
test-malloc` timed the 500-slot count first, so it absorbed the program's
first touches, and the grade, the largest count's cost under twice the
smallest's, passed at 0.6. I wrote "about 110 ns at every size" beside
"0.6 times" in four records without seeing they could not both be true. A
high review did. **A ratio has two ends; grade what each one measured.**

**A control run before the code it controlled existed.** The nano-malloc
control, 6.4 times and failing as it should, ran against a CMALLOC that did
not yet call `calloc`. When the review's rework added it, the same library
never printed a line: the hang above. The control had proved the timing
could fail, and nothing about the program as it then stood.
**Re-run every control after the change that adds what it controls.**

**A pass on the binary from before.** Restoring the binned `libc.a` with
`cp -R` gave it the time of the copy, a minute older than an `edit.elf`
linked against nano-malloc for a control, so make did not relink, and
`test-edit` passed: on the wrong allocator. I caught it only because a pass
there made no sense, and the two timestamps showed why. **A pass is evidence about the binary that ran; check
it is the one meant.**

**A guard that could not see what it guarded.** `check-picolibc`, written in
the same PR to keep the defect out of `make test`, checked which archive
members define `malloc`, `free` and `realloc`. `main`'s hanging library
defines them in the same members. The second max review ran the check on it
and it passed. It now hashes `libc.a` whole, which rebuilds byte for byte,
and fails on `main`'s. **Mutate a new check with the defect it was written
for, before anything else.**

**A control that the allocator made blind.** "A calloc that clears only 16
bytes must fail the calloc check" passed: nano-malloc's own `malloc` zeroes
every block, so a calloc built on it returns zeros whatever it clears. The
control was replaced with a calloc that leaves a byte set, and the docs now
say the calloc and memalign counters cannot fail under nano at all. **A
mutation tests the check only where the system under it can show the
fault.**

## Five more, from the filesystem hardening (2026-10-19)

Six pull requests (#322 to #327) each built a rig that reproduced its defect
before the fix, and each rig had a control. The controls were sound; five of
the instruments around them were not, and three of the five were found by a
review, not by me.

**A check that could not tell two disks apart.** `make test-mount-gate`'s
"the boot disk is the virtio copy, fsd mounted FAT32" passed whichever disk
was `/`: the USB stick beside it was FAT32 too, the same 64 MiB, the same
partition table. The review found it. The rig now attaches a copy of the
stick 1 MiB longer, and the builtin `mount` must report the virtio disk's
size before the swap and the stick's after. **A check names one thing; make
sure nothing else answers to that name.**

**A rig that never asked what it booted.** `make test-mv-into` ran its exFAT
checks on `espexfat.img`, which carries the FAT32 ESP beside the exFAT root.
Had fsd ever mounted the ESP there, every exFAT check would have passed while
testing FAT32, which folds case the same way. The review found it; every boot
now checks fsd's mount line. **When two configurations would pass the same
checks, check which one ran.**

**An observer that reported corruption that was not there.** `make
test-fat-link` failed "FAT entry 1 as it was in both copies": copy 1 read 52
where it had been `0x0FFFFFFF`. Dumping both copies' first sectors showed them
identical. The rig had seeked to copy 1's entry and then, in the same
expression, called the reader's `entry(1)`, which seeks to copy 0's and reads;
the next read took bytes from the wrong place. The shared reader,
`scripts/fat32img.py`, now reads an entry from a copy by number. **A failure
from an observer is a claim about the observer first.**

**A rig that graded half of its change.** `make test-dir-scan` bounded the
reads of a directory's sectors, which the scan's held sector cut, and passed
whether or not the set's writes were batched or the slot cursor kept. The
review found it. The rig now counts writes too (`disktrace` gained a write
counter), and says the cursor cannot be graded at all: its saving is FAT
lookups that hit fsd's one-sector cache and reach no disk counter. My first
write bound, 3 a file, sat 8% under the old code's 3.24; it is 2.5. **Grade
each part of a change, and say which part no instrument can see.**

**A planted case the old code would also pass.** `make test-long-set` plants
PRIM, a set with a volume label primary inside it, for the walker to refuse.
As first written its SecondaryCount did not count the label, so the old
walker closed the set before its name, never found it, and would have passed
the check too. I saw it while working out what the old code would do, before
the first run, and planted it as the old walker takes it; the control then
failed on PRIM's slots, as it should. **Work out what the old code does with a
planted case before relying on the case.**

## Six more, from the volume bounds (2026-10-20)

Three pull requests (#329 to #331) each built a rig with a control, and each
control in the end failed where it should. Six instruments around them did
not do what they seemed to, and I found five of them by running, one by a
review.

**A fault injected where something else reads too.** `make test-probe-ioerr`
failed one sector through QEMU's blkdebug to show the probe taking a read
error for "no filesystem". As first written it passed with main's rule put
back: the sector was LBA 1, which the partition table's GPT check reads
before any probe, so the error stopped both trees at the same place. The rig
now fails an exFAT root directory sector, which only the probe reads. **Put a
fault where only the code under test goes, and show the control failing
before trusting the pass.**

**A mutation that reached one copy.** `make test-volume-bound`'s length rule
was taken out, and the boot holding its case still passed: `mount_partition`
had a second call site, and the mutation changed one. Both mutated, the boot
failed. **A control is the rule removed everywhere it is stated; count the
sites before reading the result.**

**An observer that crashed on what a control did.** With `Volume`'s bound out,
`make test-ext2-blocks` took a block from a "bitmap" in the zeroed witness,
bit 0, block 1 of volume C: its superblock, which the write zeroed. The host's
reader divided by the zeroed inodes-per-group and the rig died in a
traceback, reporting none of its verdicts. A traceback is a
failure, but not a report. The verdicts now check each volume's superblock
first and say which one is gone. **An observer must survive the worst its
controls do to the thing it reads.**

**A failure from an observer, again.** The first OWI check, an overwrite of a
file whose indirect pointer lay past the volume, failed on correct code: it
wanted `x\n`, and `echo` writes CR LF. The transcript showed `cat` printing
`x`, which pointed at the check, as 2026-10-19's FAT entry 1 had. It now reads
the file's bytes off the disk. **The rule from 2026-10-19 held; it is still
the first question.**

**A control that never reached its case.** One control boot timed out at the
login prompt and failed all twenty checks, which said nothing about the rule
it removed. Rerun alone it failed exactly one, the free counts. **A control's
result counts only if the boot reached the case; a failure everywhere is a
broken boot, not a strong result.**

**A control that holds by the layout.** The control for `free_block`
freeing past the volume shows only because RD's witness block lies in group 1,
whose descriptor slot the rig fills with group 0's. A larger root partition
or a reordering would put it in group 2, where the clear lands in the boot
block and the bitmap check passes with the rule removed. The review found
it; the condition is now a plant check. **When a control depends on where
something lands, check that it lands there before the boot.**

## Five more, from the exFAT sets and names (2026-10-21)

Two pull requests (#338 and #339) each built a rig with controls. Five
instruments around them did not do what they seemed to. I found four of
them by running and one by reading a transcript.

**A control that failed for another reason.** `make test-exfat-names`'s
first control was main's own `exfat.rs`, and it failed the rig, nine checks
of it. None of them was the collision: main looked names up by their `?`
rendering, so it found no UTF-8 name at all and answered every `cat`
"no such file". A second control kept the new UTF-8 listing and folded
every unit outside ASCII to one in the lookup, the old rule alone, and it
failed four checks that were the bug itself: `cat /cafè` printed `café`'s
bytes and `echo > /cafë` overwrote `café`. **A control is the old rule, not
the old tree: when the tree differs in more than the rule, the control can
fail before it reaches the case.**

**A mutation that did not model the old code.** STRAY, in
`test-long-set`, is a set whose name entry follows a vendor entry. Its first
control, `|| i > 2 + rest`, was meant to stand for the old rule of dropping
only the name entries straight after the Stream. It passed the rig, because
it was not that rule. `|| rest > 0` was, and it failed the rig as it
should. **A mutation that passes says nothing until it is shown to be the
old rule; write it from the old code, not from the description of it.**

**An observer that counted the wrong unit.** `scripts/exfatimg.py`, the
one set walker the exFAT rigs share, cut a name at NameLength in Python
characters. NameLength counts UTF-16 units, and a surrogate pair is two
units and one Python character, so `caf` plus U+1F600 came back with a
padding NUL. It was found because the new rig checks its own plants before
the boot, and that check failed. Every exFAT rig before had planted only
ASCII names, where characters and units are the same. **An observer is
right only for the inputs it has been run on; a new kind of input is a new
test of the observer.**

**A display that cut what it showed.** The rig's 100-character fallback
name came out of `ls /` as 84 `?`s run into the next name. `/bin/ls` builds
each line in `TERM_WIDTH + 4` bytes and drops what does not fit, the
newline included, for any name, ASCII names on ext2 too. fsd had listed the
name whole: `echo /*`, through the shell's glob, printed all 100. **Before
grading a listing, check the listing is what the server sent; the program
showing it is a second observer.**

**A rig that cannot tell a stall from a failure.** Four boots across
`test-volume-bound` and `test-probe-ioerr` failed every guest check and
passed on a rerun. Each had stopped in QEMU's firmware before the kernel
printed a line. `test-usb-hub` already calls its own stall INCONCLUSIVE;
these rigs report it as the code failing. The roadmap item (#336) at first
blamed NVMe, since all four rigs boot from it, until `test-long-set`, which
boots from virtio, stalled the same way. **A verdict needs a third answer
for a run that never reached the code, and a cause named from four
instances that share a property is a guess about that property.**

## Four more, from the stall classifier and sector 0 (2026-10-22)

Two branches built rigs with controls (#342, and #343 with its three high
reviews). Four instruments did not do what they seemed to. Two were found by
a control that passed when it should have failed, two by review.

**A patch that never reached the copy.** The forced-stall control patched
`drive_qemu.firmware_stalled` in memory, so every boot would read as
stalled. `test-usb-hub` had taken the function into a name of its own at
import (`firmware_stalled = drive_qemu.firmware_stalled`), so the patch
never reached it and the rig graded its boots as if nothing had changed.
It now calls `drive_qemu.firmware_stalled` directly. **A control that
patches a name reaches only the callers that look the name up at the
call; a copy taken at import is a second observer the control never
touched.**

**A default bound at definition.** `record_run(label, verdict,
log=STALL_LOG)` took the log's path when the function was defined, so the
same wrapper's redirect of `STALL_LOG` to its scratch file did nothing, and
forced stalls were written into the real run log, the one that turns a
stall into a rate. It now takes `log=None` and reads `STALL_LOG` when
called. **A default argument is evaluated once; an instrument that is
meant to be redirected must read its target at the call.**

**A check with nothing to see.** SECTOR0's first version booted with no USB
stick attached, and checked "no stick installed". With no stick there,
that could not fail. The bug it guarded, the kernel installing the stick
when it drops the disk, needs a stick to install. The high review found
it; SECTOR0 boots with the stick now, and the control that drops the disk
fails five checks, the stick at `/` among them. **A check that something
did not happen proves nothing unless the rig provides the thing that
could have happened.**

**A grade that matched the wrong answer.** GPT0 checks that the kernel took
a GPT disk with an unreadable protective MBR for the boot disk. Its first
grade was the line saying the disk was installed, and the kernel prints
that line whether the boot-disk check answered "yes" or "unknown". So a
`parttable` that answered unknown for every GPT disk passed, which is the
regression the case exists for. The install line now names the boot
partition's start when there is one, GPT0 is graded on that, and the
control (GPT answered unknown) fails exactly that check. **Grade on
evidence only the right answer produces; a line two answers share tells
them apart from neither.**

## Four more, from the blank disk (2026-10-23)

One branch (#346) built `make test-blank-disk` with a control for each
check, and a max review then read the rig against the code. Four instruments
did not do what they seemed to; three were found by the review, one by the
last run before the push.

**A line printed before the act it names.** The checks "the kernel held the
disk as blank" read the kernel's `held as blank` line, which `init_storage`
printed before its `return`. The control for the old drop changed the return
and kept the line, so those checks passed while the disk was dropped, and the
control's recorded count (8) was not the count main's own code gives (11).
The hold is graded now on what follows from it: the fallback line, the
partition `format` wrote, the disk's bytes on the host. **A message printed
on the way to an act is evidence that the code got that far, not that the
act happened; grade the act's consequence.**

**A wait that a different line satisfied.** STICK's "reached the login
prompt" waited for `login:`, and on a stick with no `/etc/passwd` the line
`login: no /etc/passwd - starting a root session` matches it, under the
mutant too. Beside it, one clause could not fail (its text is printed only
inside a line the next check already ruled out), and the premise that makes
the stick "not the boot disk", two disks of one layout told apart only by
their signatures, was never asserted. STICK now grades the disk mounted by
its size, which differs from the blank disk's, and asserts both premises
first. **A pattern is a claim about every line the system can print; the
shortest pattern is the one most lines satisfy.**

**A sentence about reachability, copied into a second rig.** "No rig boots
that way (QEMU's firmware always names the partition)" was written into
`test-probe-ioerr` on the 22nd and copied into `test-blank-disk` and three
records on the 23rd. A superfloppy ESP on NVMe, esp.img's FAT32 with no
table, boots, and its device path names no partition: the unknown boot
partition, where holding a blank disk differs most, was reachable all along.
UNKNOWN runs there now, and its control (no blank test) fails it. **A claim
that a case cannot be reached decides that it will not be tested; it is the
first claim to try to break.**

**A rename that a grep did not cover.** The kernel's `read of sector 0
failed` line became `its first sectors failed twice` when the first read
moved into `is_blank`. Before the change I grepped the rigs for fsd's
changed line and not for the kernel's, and `test-probe-ioerr`'s SECTOR0 and
GPT0 failed on the final run with the behaviour they guard intact. The rule
is 2026-10-11's (before changing what a command prints, grep the rigs for
the lines they read); it was applied to one of the two lines the change
renamed. **Every line a change rewords is a line some rig may read; grep for
each, not for the one in mind.**

## Three more, from the exFAT frees (2026-10-24)

One branch (#348) took exFAT's free of vendor allocations through seven
review rounds, and each round's fixes were graded by mutants of
`make test-long-set`. Three of those instruments passed what they were
built to fail; each was caught because the mutant's result was read against
what it should have done, not taken as a verdict.

**A mutant that restored half of the old code.** The fix for the mount's
scan took the first bitmap entry even when damaged, by a found-flag; the
mutant meant to restore the old rule (take the first entry naming a cluster
above 0) changed the test and kept the flags. With both, the scan stopped
at the up-case entry before it reached the planted good copy, and VFIRST
passed. With the old code restored whole, VFIRST failed as it should. **A
mutant is a claim about which code it brings back; restore the old code
whole, or check that the half you restored does what the old code did.**

**A mutant that did not remove what it named.** `meets_system` was to
answer false; the edit put `false &&` before the first of three terms
joined by `||`, so it read `(false && a) || b || c` and still tested the
bitmap's range, the one the plant was on. The rig passed, and the line
looked like a check that could not fail. The 2026-09-06 rule (a mutation
that fails to apply looks like a test that cannot fail) holds for one that
applies and does nothing: **a mutant that compiles is not a mutant that
removes the check; make it return outright, or read what the edited
expression now computes.**

**A plant whose damage wrote the value already there.** VSYSW, a contiguous
file on the bitmap's cluster, was one cluster long. With `ensure_chained`'s
check removed, linking the run wrote end of chain into the bitmap's FAT
entry, which already held end of chain, and the first-cluster check added
beside it the same day refused the write before any byte reached the
bitmap. Both observers, the FAT entry and the bitmap's first byte, saw
nothing, though the check was gone. VSYSW is two clusters long now, and the
missing check shows as the entry changing (`ffffffff` to `03000000`). **A
plant must be one where the act under test changes something the rig looks
at; a write of the value already there, or an act a neighbouring check
undoes, grades nothing.**

## Four more, from the disk-trace stalls (2026-10-25)

One branch (#350) moved the four disk-trace rigs onto `boot_stalled` and
went through five review rounds. Four of the instruments it touched had been
reporting something they could not see.

**A classifier that could not see a stall after the stop.**
`firmware_stalled` judged a transcript by its last line, and
`Guest.aborts()` asked it only after stopping QEMU, by which time the last
line was QEMU's own `terminating on signal 15 from pid ...`. The note
`aborts()` prints to name a stall, for every rig not on `boot_stalled`, had
never once been able to print, from the day it was written (2026-10-22).
Nothing showed it because the rigs on `boot_stalled` read their transcript
before the stop, and the classifier's self-test fed it transcripts nobody
had stopped. **A classifier is a check on its input as the caller actually
hands it over; a fixture taken before the step that changes the input
grades a different question.**

**A fake that did not do what the real thing does.** `disktrace.py
--self-test` drove `boot` with a fake guest whose `aborts()` left the guest
running, where the real one stops it. So the self-test could not see the
order that brings the bug back (reading the transcript after the stop), and
that order was the one that hid the classifier's blindness above. The fake
now stops, ends its transcript with QEMU's signal line once stopped, ends
its lines CR LF and reads two sectors a request, as QEMU's guest does.
**A fake is an observer of the code under test and a claim about the thing
it replaces; write it from the real thing's behaviour, read off a real run,
not from what the caller is believed to need.**

**Arithmetic that discarded the evidence against it.** `per_run` took the
graded boot's per-sector reads minus the base boot's with `Counter`
subtraction, which drops any count that goes negative. A sector the graded
boot read fewer times than the base, the one sign the two boots did not do
the same work outside the graded act, vanished from the difference before
any check looked. The fix refuses that case, and only inside the region a
rig grades: on the whole disk the refusal failed `test-write-walk`'s FAT32
pair on an exFAT sector read 14 times and then 12, nowhere near the FAT.
**An operation that floors, clamps or drops is a filter on the evidence;
know what it removes before it stands between two measurements.**

**A sleep that reads as a stall.** On battery at 3%, the host slept twice
during the last rerun (`pmset -g log`: 19:49 to 19:59, 20:02 to 20:17). A
QEMU suspended in the firmware and woken past the 90 s step timeout leaves
the transcript of a firmware stall, and `boot_stalled` logged one a second
after the wake, into the same run log that was being read as evidence that
the stall follows the exFAT image. The 2026-09-20 rule (a check that can
turn red for a cause outside its subject is as broken as one that cannot)
holds for a rate as much as a verdict. **A count of events is only as clean
as the events it admits: before reading an entry in, rule out the causes
the instrument cannot tell apart, here the host's own sleep.**

## Four more, from the read-only gate (2026-10-28)

One branch (#364) put fsd's read-only gate on every tree and went through
five review rounds over what `O_CREAT` changes. Each round was run against
controls that removed one rule. Four of the observers around them reported
something they could not see.

**A control that could not fail, because another branch answers first.** The
third round made the gate answer ENOTDIR when the "parent" of a missing file
is a regular file, and `test-boot-partition`'s disk-badroot gained a check
that `ccreat /etc/passwd/x` on the read-only fallback is errno 20. Control E
removed the rule, and the check still passed: FAT32's stat of
`/etc/passwd/x` answers "not a directory" itself, so the gate takes the
branch for a failed stat and never reaches the one that was removed. The
answer is right either way, and the rule is graded by no boot. **A check on
an answer grades a branch only if no other branch can give that answer
first; run the control before saying which branch the check covers.**

**A review that read nothing and answered "(none)".** `/code-review low`,
run with no target, reviews the working tree's diff, and the tree was clean
after #364's push. It made two tool calls in 16 seconds and reported no
findings, which reads the same as a clean review of the PR. The time and the
tool count gave it away; run again as `/code-review low 364`, it read the
diff and also found nothing, this time with something read. **An empty
result is a claim about the input as much as the code: before reading "no
findings" as a verdict, check what the reviewer was given.**

**A run script that ran nothing and exited 0.** The fifth round's script was
made from the fourth's by `sed 's/c4-/c5-/g'`, meant for the control logs'
names. It also matched the `47c4-` inside the scratchpad's own path, so every
rig and control wrote to a directory that does not exist. Each step failed
at once, each control was applied to the tree and restored, and the script
ended with exit 0 after a few seconds. The steps' own codes, 1 where the rigs
answer 0, 2 or 100, showed it. **A substitution meant for a name matches
every place its text occurs; and a batch runner's exit code is the code of
its last line, not a verdict on its steps.**

**A wait that earlier output had already satisfied.** `test-cerrno`'s new
`user` steps typed each `ccreat` command on a `$ ` match. `drive_qemu`'s
wait searches from the end of the last match plus a settle, so a prompt that
arrived after the settle, printed before the previous command's output,
satisfied the next wait, and the next command could be typed ahead and
interleave with the line the check reads. The third medium review found it;
no run was seen to misfire. Each step now waits for its own `ccreat:` line.
**A wait is a check on the guest's state: a pattern that output from before
the step can satisfy waits for nothing.**

## Four more, from the open refusals and the disk gate (2026-10-29)

Three PRs (#369, #370, #371), each a rig or a probe built to grade code that
no boot reached. Each instrument was new, and four of them, two of them the
same mistake, reported something they had not seen.

**Silence read as the expected refusal, twice.** `/bin/OPENPROBE` (#369)
graded two of fsd's `NP_OPEN` refusals by an answer of FS_ERROR, and made
its call through ulib's `np_call`, which also answers FS_ERROR for a call
fsd never answered. An fsd that panicked on `OPEN_EXCL` alone passed both
checks while the supervisor restarted it. The probe now makes its own
`MSG_CALL` and prints `no answer`, and the panic control fails two checks.
Two days of work later, #371's rig checked in each ordinary boot that the
disk-gate build's line was absent, so a boot that died before fsd printed
anything counted as the shipped fsd. It now needs fsd's ready line beside
the absence. **A check that passes on an answer has to tell the answer
from no answer; one that passes on an absence has to see the thing that
would have spoken.**

**"Every boot" checked at six of fourteen.** #371's build check, which says
which fsd a boot ran, was added by hand to the two boot functions the gate
mode uses. The docstring, `CLAUDE.md` and the CHANGELOG all said every boot
checked it, and the other eight never did. The first medium review found
it. `boot()` now records every transcript and `main` checks them all, so a
boot added later cannot skip it. It is this file's `fsd_write_at` grep in a
rig: **a property claimed of every site is held by the one place every
site passes through, not by the sites someone remembered.**

**A check that could not tell the fix from the code before it.** #370 made
fsd refuse a truncate, write or create open of a directory, and the rig
opened the root four ways. With the refusal removed, the truncate open was
still refused, by `write_file`'s own refusal of a directory, since every
truncate reaches it. Both reviews proposed a different truncate check, and
it would not have graded the fix either. The control that removed the
refusal showed which checks fell (three root opens and `user`'s through the
probe), and the CHANGELOG says three of the four root opens grade it.
**Count the checks a control fails, not the checks that were written for
the change.**

**A control the code could not express.** The second review of #371 asked
`make test` to build fsd with the rig's feature, which nothing compiled, so
a change breaking only that path would go unseen. The check went in. Its
control, a change that breaks only the feature's path, could not be built:
fsd reads the feature through `cfg!()`, so the default build already
compiles both branches. What only the new check sees is the feature renamed
or dropped, and that control (renamed in `Cargo.toml`) makes `make test`
exit 2. **When a control cannot be spelled, the check guards less than its
reason says; find the failure it does catch, and write that down.**

## Five more, from the read-only mount and the disk-gate staging (2026-10-30)

Three PRs (#373, #374, #375), a refactor of fsd's read-only gate and two of
the rigs around it. Every rig passed in the end; five of the instruments
along the way said something they had not seen, three of them mine.

**A check that matched what two messages shared.** `test-boot-partition`'s
disk-badroot checked for "the boot partition is `/`, read-only", the tail
the typed and the untyped fallback reasons both ended in. #373 changed the
wording, and I guessed which reason that boot printed and guessed wrong: its
root is typed. The first run said so, and the high review then found that
the untyped reason was graded by no boot at all, since the shared tail had
been the only place it would pass. A new boot, disk-untyped, prints it.
**A substring check of a message checks what its variants have in common;
to grade one variant, match what only it says, and know which boot says
it.**

**An order the code chose and no check held.** The old fallback line came
before the mount line, and a comment said why: so fsd does not run on the
ESP's tree without a word first. #373 moved it after, and nothing failed.
The high review found it by quoting the old comment, whose word "first"
#373's own diff had dropped while rewording it.
Both rigs that print the reason now check it comes first, and a control
that prints it after fails both. It is `true-when-written-postmortem.md`'s
case in the output instead of the code: **a deliberate order is a claim,
and a claim that guards behaviour is a check nobody has written yet.**

**A control that overwrote the evidence it followed.** One run of
`test-boot-partition` failed seven checks on disk-badroot: fsd printed its
lines and the boot never reached the login prompt. The same background
chain then ran the mutation control, which writes the same transcript file,
and the failing boot's transcript was gone before anyone read it. The next
clean run passed, so the hang is recorded as unexplained, a second beside
the 27th's, with nothing to read. **A run whose failure is not yet
understood keeps its transcript before anything else runs; chain a control
after a rig only once the rig's result is read.**

**A pass written before the result was read.** After #373's medium review
I posted a PR comment that the second run had passed, in the same command
that first printed the run's result, which was exit 100, INCONCLUSIVE. It
was caught in that command's own output and corrected. This is
`review-and-split-postmortem.md`'s green signal in my own hand: the
comment was a claim, and nothing had been read to make it. **Read the
verdict, then write the claim, in two steps; a command that does both
publishes a guess.**

**A check added everywhere and run once.** #374 added the which-fsd check
to every boot of `test-volume-bound` through `checks_of`, which every boot
passes through (yesterday's lesson, applied), then ran BESIDE alone and
wrote in the CHANGELOG that BESIDE checks it. Thirteen boots carried a
check no run had seen; the medium review found the CHANGELOG's claim
narrower than the code and the code wider than the runs. All fourteen ran
after it, each confirming the shipped fsd. The same review found
`make test-disk-gate`'s "worse exit" took the first code that was not 0 or
100, and the table that tested its replacement printed 2 for every pair,
twice wrong: zsh did not split the loop's words, and make exits 2 on any
failure, the recipe's code only in its `Error N` line. **Putting a check
where every site passes makes it every site's; it is not graded until
every site has run, and the tool that tests a ranking has to be able to
see the rank.**


## Three more, from the boot start (2026-10-30, evening)

One PR (#377), the kernel's `BLOCK_BOOT_START` answered from the partition
table as it stands. Three of its instruments said something they had not
seen; the fourth, the source-stamp guard, refused a boot on a tree I had
edited mid-build, and was right.

**A defect no mount could show.** disk-rewrite was built to grade the
kernel forgetting a stale start: `erase disk`, `partition ext2`,
`format ext2`, `mount -a`, then a write to the new root. With the fix taken
out it passed too. `partition` makes one partition, and a disk whose only
partition is the boot one mounts it writable whatever the start says, so the
rig's check stood on behaviour the bug did not change. I first recorded the
fix as graded by no boot. Once the review changed the design, Hans chose to
make the answer visible instead: fsd prints the start after its mount line,
and the control, a kernel answering its first start forever, fails exactly
the check that the line is gone after `mount -a`. **When a defect changes
no behaviour a rig can reach, the instrument is the value itself; print it
where the rig reads, then mutate.**

**Absent read as empty, and a slice anchored on a word that came earlier.**
The rig's `answer(command)` returned "" for a command the transcript never
echoed, so a check that the boot-partition line was absent from the answer
passed on a boot that never ran the command. The remount's text was taken
from the first `mount -a` onward, and `format`'s own hint, printed before,
says to run `mount -a`, so the slice started a step early. The medium review
found both. `answer()` now returns None for a step not echoed, and the
remount is `mount -a`'s own answer. **An absence check is only as good as
the read that says the place was looked at; "not found" and "not run" must
be different values.**

**An expected value recomputed instead of read.** The check that
`partition` signed its table anew compared the new signature against the
copy's old one, computed in the rig by a second copy of `make_copies`'
formula. Had the recipe changed, the two would have agreed with each other
and not with the disk. The third medium review found it, and the rig now
reads sector 0's signature off the image before the boot. It is 2026-10-14's
self-test written from the code's own belief, one step removed: **the
"before" of a before-and-after check is read off the thing, not derived from
how it was made.**

## Four more, from the FAT batch (2026-10-31)

Two PRs (#379, #380): exFAT's free and its allocation made to write the FAT
and the bitmap a sector at a time, graded by QEMU's disk trace. Four times an
instrument, or my reading of one, said more than it had seen.

**Counts that could not see an order.** `test-free-chain`'s first version
compared each sector's write count with a model of the walk, and the first
version of the free passed it: 10 FAT writes, 3 bitmap writes, 3 reads, the
model's numbers. The model was the code's own procedure, so it agreed with
the code, and the procedure was wrong: zeroed FAT entries reached the disk
before the bits they belonged to, a leak if fsd is restarted mid-free, the
case the change existed for. The medium review found it by reading. The rig
now records the order of writes (`disktrace`'s `order`) and requires the
model's sequence exactly, and the model refuses to build a sequence that
breaks the property; a control that swaps only the free's last two writes
fails on the order with every count right. **A model of the procedure grades
the procedure; grade the property the procedure is for, and let the model
refuse to break it.**

**An assertion that skipped the one case it was cited for.** After declining
a finding that `write_chain`'s give-back could walk stale FAT entries, I had
`test-alloc-batch`'s model assert that every link reaches the disk after the
entry it names, and wrote that the model held the rule that kept the
give-back safe. The assertion checked link targets. The give-back starts its
walk at the chain's head, which is no link's target, and whose end of chain
waits in the cache like the rest; the next review found a refused first
flush leaving the head's old entry on the disk, a stale link there leading
the walk into a live file. The check could not fail for that cluster
whatever the code did. The claim was cut to what the assertion covers, and
the head is graded by a rig that refuses the write (below). **Before citing
a check as proof of a property, ask which input the property is about, and
whether the check ever looks at it.**

**A fix shipped graded by no boot.** The first medium round's stale cursor
(a write's cursor outliving a refused flush) was fixed and recorded as
"graded by no boot", since no rig could make a FAT write fail, and the
fix's own reasoning was the only evidence. Two rounds later the head's stale
entry sat on the same unreachable path. `test-batch-refused` is the
instrument both needed: QEMU's blkdebug fails the first write of two FAT
sectors once, and each fix taken out fails its own case (a live file's first
cluster freed; an append's file one cluster for 515 bytes). The high review
also found the rigs' models raising a bare `AssertionError` inside the run,
so a model refusing an order would have ended the rig with a traceback and
no verdict; both now report it as a failing check. **When the worst findings
of two rounds sit on one path no rig reaches, the missing instrument is the
finding; and an instrument that can crash must crash into its verdict.**

**A prediction of the wrong quantity.** For the high review's fix that
leaves the write cursor on a linked run's last cluster, I told Hans that
`test-alloc-batch` would show fewer FAT writes. It showed 14, as before. The
walk from the head had written the run's last FAT sector early and again
later, and the cursor writes it later only: the same count, a different
order, and the re-reads the fix saves are reads the rig does not grade. The
control (the cursor not set) fails on the order at write 16, which is what
the rig can see, and the records say the reads are unmeasured. **Name the
quantity a fix changes before naming the instrument that will show it; a
right instrument read for the wrong quantity reports a wrong result with
confidence.**

## Four more, from the batch's give-back, type and hint (2026-11-01)

Three PRs (#382, #383, #384): a failed exFAT batch given back by its bits,
the batch made a type, and the allocator's hint kept across requests. Four
times an instrument, or my reading of one, said more than it had seen.

**An exit code that flattened two verdicts.** The loops that run the eleven
exFAT rigs log each target's exit status, and on #383's final tree one line
read `test-long-set exit 2`. The rig exits 100 for a boot the firmware
never started and 1 for a failed check; `make` reports both as 2. Only the
rig's own last line said INCONCLUSIVE, no check failed, and it passed when
run again, which I read before Hans merged. The summary was built to save
reading the logs, and on that line it could not say what it was for. **A
wrapper's exit status is the wrapper's verdict; when the thing inside has
more than two answers, log its own line, not the status that reaches you.**

**A hint a byte wide, read a cluster at a time.** For #384 I named three
rigs that would fail if a free stopped lowering the hint, and ran the
mutant. Two failed; `test-batch-refused` passed. Its given-back clusters
lie in the bitmap byte the hint already points at, and the hint is kept a
byte at a time, eight clusters, so lowering it or not changes nothing that
rig does. Two rounds later I made the same mistake by hand. I declined a
review finding with arithmetic: on a full volume the wrapped scan reads
every bitmap sector once. It read the hint's own sector twice, because the
second pass ran up to the hint's byte, inside the sector the first pass
began in; the medium review counted it. Both times the quantity was right
and its unit was wrong. The control's pass is in the CHANGELOG as a pass,
and the scan now starts at the hint's sector. **Before predicting what a
check or a count will see, name the unit the state is kept in; a byte, a
sector and a cluster are three different instruments.**

**A model that started where it assumed.** `test-alloc-batch`'s model
counts the bitmap sectors each allocation's scan enters, and once the hint
was kept across requests it had to start somewhere. I started it at 0, and
wrote that the setup left fsd's hint in the first sector, "where 0 puts it
too". The high review asked for the premise to be checked, so the rig
checked that every fill file lay in the first sector. The medium review
found that weaker than it looked: the setup's last find could be a root
growth, and a model started at 0 cannot see a wrap at its first
allocation, so its new wrap assertion could not fire there. The model now
starts at the setup's highest find, read off the base boot's disk. **A
model's starting state is an input like any other; read it off the system
rather than asserting the value that makes the arithmetic agree.**

**Two citations that pointed at nothing.** #383's first review comment was
posted with a placeholder where the fix commit's hash belonged, and the zsh
substitution meant to fill it failed on its own pattern. #384's second
comment cited the commit by its hash before I amended a roadmap item into
it, so the hash named a commit nobody can fetch. Both were corrected through
the API, from a file. The reviews' readers would have checked the change
against a commit that did not hold it. **A hash is evidence only once it
names what was pushed; take it from `git rev-parse` after the last amend,
never from memory of an earlier one.**

## Three more, from the pointer check and the style sweep (2026-11-03)

A day of records rather than code: #390 and #391 repointed the code's
references into a `CLAUDE.md` that had moved and added a check for them,
and #394 to #404 removed the em dash from every living document. Three
times an instrument said more than it had seen.

**A matcher that passed on the neighbours.** `check-doc-pointers.py`'s
first version accepted a pointer when any heading of the file contained the
quoted name. It was mutation-tested three ways and failed each time, as it
should. The high review found the case none of those mutations made: rename
"Phase 4" and the pointer stayed green on the cluster's "4a" and "4b". Eight
pointers had been leaning on a neighbour all along. A name that several
anchors hold must now equal one of them whole. **A containment match is
graded by the anchors that are left after the one it was meant to find is
gone; mutate by renaming the target, not only by breaking the tool.**

**A commit message written from the plan.** #391's first commit said
`architecture.md`'s syscall-5 row was fixed. The edit sat in a batch of
replacements whose helper asserts each anchor occurs once and stops at the
first that does not; an earlier anchor failed, so the row was never
touched, and the message described the batch I had written rather than the
diff I had made. The review read the row. This file has recorded a fix that
fails to apply since 2026-09-06; the helper that refuses a bad anchor is
that lesson built in, and it did its job. What it cannot do is stop the
summary being written before its output is read. **Write the commit message
from `git diff`, not from the list of edits you meant to make.**

**A scan whose exemptions belonged to another repository.** The no-em-dash
scan came from the `/style-check` skill, written for Metaxis, and skips
every line starting with `>` as a quotation. `ROADMAP.md`'s callouts are
`>` lines and are the document's own current prose. #396 reported zero
dashes left in `ROADMAP.md` with sixteen still in its callouts, found only
by a `grep -c` run after the merge to confirm the zero. The scan now reads
`>` lines, and the sweeps after #397 found them where they were. **An
exemption is a claim about the documents it was written for; carried to
another tree, it is a blind spot until someone checks what that tree puts
on the lines it skips.**

## Three more, from the first real stick and the ACPI walk (2026-11-04)

**A rig that could not see the mount.** `make test-bootstick` passed 48 of
48 on the morning the first real stick failed its read-back. Every image it
wrote was attached with `hdiutil -nomount`, `bootstick.py`'s own way of
attaching a file, so macOS never mounted the new ESP and never wrote into it
between the write and the comparison. The real stick, which macOS mounts the
moment it has a table, was the first disk to show it. The new case attaches
one image with mounting allowed, and its second check is the observer's:
that macOS did mount it, since without the mount the first check proves
nothing. With the disk attached `-nomount` that check fails. **A rig that
attaches its target more gently than the world does cannot fail on what the
world does to it.**

**A helper whose encoding broke the test before the walk did.** The test of
the walk's nesting bound built a `Scope (\)` nest ten thousand deep with a
helper that wrote at most a two-byte PkgLength. Past a few hundred levels
every length was truncated, the nest was malformed, and the walk stopped at
the first bad length long before the bound, so the test passed for the
wrong reason. Found by asking what the test would do with the bound
removed. The helper now encodes one to four bytes, the test asserts the
outer package covers the whole nest, and with the bound removed the test
overflows its stack and aborts. **When a test builds its input, check the
input is what the test says before trusting what the code did with it.**

**A grep that moved the fault.** The first Parallels boot of the fix
faulted at `0x2180000`, and my filter of the serial log kept `console live`
and `EXCEPTION` and dropped the xHCI lines between them, so the fault read
as coming right after the exit. A second boot with a wider filter showed it
after `keyboard ready`, where the storage step probes, which is what led to
the declared GPU. **A filter decides what the evidence says; read the
unfiltered log around any line the filter makes look adjacent.**

## Three more, from the console's newline and the SD card's step 0 (2026-11-05)

**A probe whose two writes were one.** `ctermios nl` was written to show
that a `\r` at the end of one write and a `\n` at the start of the next go
out as `\r\n`, not `\r\r\n`: the carry across writes. It wrote both to
fd 1 with an `fflush` between them, and passed. libc holds fd 1 in a line
buffer until a `\n`, `fflush` included, so the two bytes always left in one
write and the carry was never exercised; the review found it, not a
mutation, because dropping the carry changed nothing the probe could see.
Every piece now goes to fd 2, which writes at once, and dropping the carry
fails exactly the `nl` check. **A test of a boundary must first show the
boundary is there: the layer below can join what the test splits.**

**A control that ran without its condition.** To show the `sdscan` panic
was the one the Pi had, the old code was booted on QEMU with a patch that
gave it a matching table and a NUL-filled ID. It did not panic, and the
line it printed stopped in the same place, which looked like half a
reproduction. The boot flag `\SDDUMP` was not set: `make esp` re-stages the
ESP and had removed it, so the dump never ran. With the flag the old code
reproduced the Pi's output byte for byte. **Before reading a control's
result, check it ran under the condition it is the control for.**

**A path only the board could reach.** `sdscan`'s dump runs only when a
table declares an SD controller, and QEMU's arm `virt` declares none and
refuses `-acpitable`, so the first run of the dump was on the Pi, and it
ended the boot: `uefi::println!` panics when the UEFI console refuses a
string, and the Pi's DSDT's OEM table ID holds bytes it refuses. The `_HID`
search had host tests and the QEMU boot logged its "none found" lines, so
everything that could be checked was green. The panic is fixed, and the
path was then reached on QEMU by a temporary patch before the board saw it
again. **When no rig reaches a path, the first run is on the hardware: make
that path's failure cost a line, or find a way to reach it before it ships.**


## Three more, from the SD card's driver and its ranking rule (2026-11-06)

**Mutations the emulator could not fail.** Step 1's plan named three
mutations for `make test-sd`, and two of them passed when run. QEMU's
`sdhci-pci` models no data lines, so a driver that never sends ACMD6 and
leaves the card 1-bit while the controller is 4-bit reads every sector
correctly. QEMU also has no multi-block read to take a CMD12 from. In step 2,
a write whose completion is never waited for passed too, because QEMU
finishes a write at once. Each was replaced by a mutation the rig does fail
(CMD7 with no RCA, the wrong address rule either way, the refusal removed),
and the three it could not see were written into the plan as the board's
to show. The Pi then ran the card 4-bit at 25 MHz on its first boot. **A
mutation that passes is a finding about the instrument: write down what
the rig cannot model, and give that check to the place that can.**

**A rig built beside its rule.** Step 4's ranking rule put a card that is
the boot disk ahead of a USB stick, and the seventh boot of `make test-sd`
showed it working: a card holding the whole system, beside a stick. That
was the layout the rule was written for. The layout `make sdcard` has
staged since September is also a boot card, but one that holds only the
firmware partition, every sector of it refused, with its root on the stick.
The rule ranked that card ahead of its own root. Neither the rig nor the
high review that had just finished found it; it turned up after the review.
The eighth boot is that layout, and
it fails under the old rule. **A rig written with a rule tests the case the
rule was written for; walk the layouts already in use before calling it
graded.**

**A copy of a rule that had already drifted.** The fix for that gap asked
whether the card holds a root of its own, and answered with a test that
restated fsd's root rule in the kernel. The next review found the copy
already disagreed with fsd on the day it was written: it took only
partitions typed as roots, where fsd falls back to an untyped one when none
is typed, and it took a typed root with no filesystem on it. No boot could
show either difference, because every card the rig made had a typed root
with a filesystem. `parttable::root_candidates` is now the one rule, used
by fsd's `root_order` and by the kernel, and a candidate needs an ext2,
FAT32 or exFAT mark. The ninth boot zeroes the card root's superblock, and
with the mark always true its checks fail. **Two copies of a rule agree on
every input their tests share; the rig needs the input where they
differ, or there should be one copy.**

## Three more, from `make sdcard`'s boot counter (2026-11-07)

**A self-test case refused for the wrong reason.** `bootcounter.py`'s
self-test had a case named "a non-ASCII digit is no counter", with an
Arabic-Indic digit in the nineteenth place. That digit is two bytes in
UTF-8, so the input was 22 bytes, and the length rule refused it before
the digit rule was reached. Loosening the digit class would have passed.
The second review of #417 found it by reading, and the case is now 21 bytes
with an `x` in it. **A case that can be refused by more than one rule tests
only the first rule to reach it; build the input so that the rule it names
is the only one that can refuse it.**

**A rig that graded only the runs that succeed.** `test-sdcard` had a case
for a card left mid-swap, with only `EFI/ORBS.sdnew` holding the counter,
and the fix passed it. Every case ran `sdcard.sh` to an exit of 0, though,
and the defect was in what a run that fails leaves behind. The repair
copied the leftover's counter to a host temp file and deleted `.sdnew`, so
a copy that failed after that point left the count only in `$TMPDIR`, and
the next run staged 0. The case that shows it, `cut-twice`, needs two
things at once: an interrupted card, and a re-stage whose copy fails (an
unreadable file in the build tree). It reads 0 against that repair. **A
copy-then-swap is only as safe as the state a failed run leaves; grade the
failure, not just the interruption.**

**A mutation caught as a crash.** Of the three mutations run against the
second fix, the loosened digit class did not print a FAIL line. `int()`
could not parse the `x` the class now let through, so the self-test raised
a traceback. The exit was nonzero and `make test` would have gone red, so
it was caught, but the check did not grade it. The earlier version of the
rig had the same shape, a `FileNotFoundError` under the u64 mutation, and
that was made a failed check. This one is recorded instead of fixed,
because the rule under test is what keeps `int()` from ever seeing such a
record. **The 2026-10-14 entry's rule holds here too: a nonzero exit says a
run stopped, not which check failed.**

## Three more, from the mount points' refusal (2026-11-08)

**A filter that read a refused boot as silence.** The first two mutants of
`FS_ERR_MOUNTS_ONLY` were run by calling `scripts/test-mount-points.py`
directly, its output piped through `grep "^FAIL"`, and nothing came out. I
put that down to a stale `disk.img`, since only `make` rebuilds the disk,
told Hans so, and reran both through `make test-mount-points`, where each
failed as it should. The explanation was wrong. At the closeout the same
call on a changed tree printed `refusing to boot ... the source has changed
since ... was staged` and exited 2: the stale-image guard had worked, and
its line does not start with `FAIL`. The 2026-10-14 entry has this shape
from the other side, nonzero exits read as mutants caught. **A filter for
the failure line is part of the observer; print the exit code and the
verdict lines beside it, or the guard that refuses a run reads as a run that
passed.**

**A control placed where the two answers agree.** The first version asked
the namespace whether the path's directory had a binding below it, and
turned a "not found" into "holds only mount points" if so. The rig's one
control was `write /mnt/boot/nope/x`, a missing directory inside a mount,
where nothing is bound below and both versions say "no such file". `/` has
bindings below it on every boot, so `writeat /nofile 0 x` would have said
"mount points only"; the high review found it by reading. The mutant I ran
against the pure check (always true) was caught by that control and looked
like coverage. The one that mattered, "turn it whenever anything is bound",
was not in the set. The fix asks the directory's own server for its stat,
and `writeat /nofile` is now a control. **A control has to sit where the
check and the truth could disagree; one placed where they always agree
grades nothing.**

**A glob that read yesterday's logs.** Checking the final rigs, I grepped
`FAIL` over the scratchpad's `*.log`, and it printed ten `FAIL` lines on a
tree where every rig had exited 0. They were the earlier mutants' logs, kept
beside the new ones. I read the paths before reporting and saw it.
**Name the logs of the run being judged, not a pattern that also matches
the runs before it.**

## Three more, from the user credential's client (2026-11-08 to 2026-11-09)

**A control the far side's reap graded.** `make test-cred-client` holds a
remote fid open across the user's logout and checks that it is dead after
it, which only `close_unheld` should cause. The control that removes
`close_unheld` passed those checks anyway. The fid was held for 60 seconds,
and the far export reaps a session idle for 30, so the fid died at the
export whatever the client did. Held for 25 seconds, inside the reap, the
control fails both fid checks (`18baeafc`). **When a check's outcome has
two possible causes, the control has to remove the one under test while the
other cannot happen; otherwise the second cause grades the check.**

**A control a new guard answered for.** After step 8's medium review,
`park_session` closes a stale attested session itself when a request for
that uid parks. The no-close control then went from caught to not caught on
its check for the FIN at the logout: the `su`'d request that follows the
logout parks, and the new close sends that FIN. The control is still caught,
by the FIN after a kill, which no request follows and only `close_unheld`
sends, and its expected list now names that check alone. **Adding a second
mechanism that produces the same observable makes every control of the
first one blind at that observable; rerun the controls after a fix, not
only the rig.**

**A review that read a mutant as the code.** The medium review of step 9 ran
while a mutation control was applied to `clusterkey`'s retype check, and its
first finding was that "an uncommitted edit adds `&& pwl == usize::MAX`",
making the check unable to fire. It was the control's edit, reverted by the
control script a few minutes later. Here the review said "uncommitted", so it
was told apart. A review that had read the mutant without noticing would
have reported a defect that does not exist, or, worse, passed a file whose
mutant it took for the code. **A review reads the working tree, so it is an
observer of whatever state the tree is in; run it on a quiet tree, or run
the controls where it cannot see them.**

## Five more, from the stack's mark and its chains (2026-11-10 to 2026-11-11)

**A rig whose two rounds could have been one.** `make test-run-orphan`
closes a run's connection once by a FIN and once by a RST, to show the
command dies either way. The host's socket and the guest are joined by
SLIRP, and nothing says SLIRP relays a reset as a reset: the RST round
could have reached the guest as a second FIN and every check would have
passed (the high review of #437). The rig now reads QEMU's capture of the
guest's NIC and counts which close arrived. **When a rig varies an input
through an intermediary, the rig has to observe the input where it lands,
not where it was sent.**

**A mark that covered only the paths something drove.** The kernel's stack
mark replaced a probe in `netd`, and `make test-async-rmount` read it each
boot: 2,528 bytes never written, the same in six boots. The records said
"at most 2,528" and were careful about one limit, that the mark counts
writes and not the stack pointer. They did not say the other: the mark is
the deepest moment of what the rigs ran. Read off the binary, the deepest
chain was `resolve_ip` into `arp_resolve`, which leaves 1,168, and one
`resolve example.com` measured exactly that. No rig resolved a name. **A
high-water mark is a fact about the workload. Six boots that agree are six
samples of one path, and the figure for the program has to be computed, not
observed.** It is now `make check-stack-chains`.

**A reading that dropped what it could not name.** That check follows every
direct call from `_start`, and kept a call only when its target was a
symbol. The binaries DevTools's linker makes keep no symbols for static
functions, so in them half the calls were dropped in silence: one build of
the editor read as 3,360 bytes deep with no recursion, beside a build of the
same source that read 15,744 and recursive (the review of #441). Any
address a `bl` names is now a function. The first version of the script had
the same shape of fault one level down: it did not read a probed frame's
page loop and reported the deepest chain as 19 KB, and only the kernel's
mark, reading 52 KB at the prompt, said the instrument was wrong. **An
analysis that skips what it cannot resolve reports the remainder as the
whole. Count what was skipped and fail on it, and keep one independent
measurement the analysis has to agree with.**

**A self-test that passed on text its author wrote.** The check has a
self-test, a small disassembly whose answer is known by hand, and a canary:
`stackprobe`'s `dig` frame must read as the 1,072 bytes the stack rig
measures. Rewriting the parser broke the pattern for an instruction line,
because the real disassembler pads with spaces before the tab and the
hand-written sample did not. The self-test passed. Every real binary read
as empty, zero bytes deep, comfortably above the floor, and the check would
have reported 103 programs sound. The canary failed the run. **A fixture
written by the author of the parser shares the author's idea of the format.
The check that matters is one made from the real tool's output and tied to
a number measured some other way.**

**A clause and a premise nothing observed.** Two smaller ones of one kind.
The kernel's rule for who may read the mark first named `fsd`'s slot beside
root and the task itself; the control that removed the clause changed no
check, since `fsd` runs as root, and the clause was removed and not left as
a line nobody could test. And a check that `ls -l` gives two `stackfree`
files the same size could only fail while their counts differed in digits,
which it did not assert; made to assert it, it failed the next day when
`netd`'s count grew a digit, on the premise and with the reason printed,
where the unasserted version would have gone on passing and proving
nothing. **A control that changes no check has found dead text or a blind
rig, and either is worth the minute it takes to learn which. A check's
precondition belongs in the check.**

## Four more, from a day of fixes (2026-11-11 to 2026-11-12)

**An instrument's note taken for a finding.** `make check-stack-chains`
cannot bound a program that recurses by its input, so it prints each one
with a line saying why. For `tree` the line said "about forty levels deep is
the guard page", and the roadmap and the standup carried that as a defect to
repair with an explicit stack. It was the check describing what it could not
see. `tree` has capped its walk at sixteen levels since the day it was
written, in a variable, and a reading that follows calls does not read
variables. Opening the source to plan the repair is what found it; nothing
had been run. What was wrong was smaller and elsewhere: the two constants
the cap is computed from were a comment's measurements, 1,024 and 8 KiB
against a binary of 1,312 and 8,240 (#444). **When an instrument says it
cannot bound something, that is a statement about the instrument. Before it
goes on a list as a defect, someone has to look at the thing.** The check
now reads `tree`'s three constants from its source and holds them against
the binary.

**A check that passed for another reason.** `make test-sd` had a check named
"format over the firmware partition refused". `format` picks its target by
`mount`'s rule, which on that card is the root, 24 MiB and too small for
FAT32: it was refused before any write, by arithmetic, and the SD driver's
guard was never reached. The check had passed since the day it was written,
through the control that removed the guard as well, which the entry in
`make-targets.md` nonetheless listed as failing it. It was found when the
same refusal was given a new message and `format`'s did not change (#445).
A tenth boot now puts the firmware partition where `format` targets it, and
the kernel's line must name that partition's first sector. **A check named
for a cause proves the outcome and not the cause. Where two rules can
produce the same refusal, the check has to observe which one spoke.**

**An observer too patient to see the fault.** The export did not acknowledge
a `cpu` run's request until its reply, which is held until the command ends.
A dispatching `netd` retransmits eight times and closes its side, so every
run between two nodes that took over about four and a half seconds failed on
the caller and ran on, orphaned, on the far machine. The rigs that hold a
run open for long (`test-run-orphan`, and the first half of the new
`test-run-silent`) dispatch from the host, through the host's TCP, which
retransmits for minutes and so never gave up. The two-node rigs use our own
dial side and run commands that end in a second. The defect needed our
client and a slow command at once, and no rig had both; it was seen in a
capture taken for something else, nine copies of one segment with no answer
(#449). The host peers are the foreign observer by design, there to catch
what two copies of one implementation agree on. **A foreign observer also
brings its own tolerances, and where it is more forgiving than the real
peer it hides the fault. Each behaviour needs one check driven by the peer
that will really be there.**

**A round that passed with its fix taken out.** The review of #449 found
that `netd`'s blocking waits drop every frame but their own reply, so a
keepalive's answer could be swallowed and a live caller's run ended. The
fix gives that time back to the run's clock. I added a round to the rig,
forty-five seconds of back-to-back pings of a dead address during a run,
and it passed. Its control, the fix's one line removed, passed too: the
shell's paced typing left the loop passes enough to hear an answer. The
round also failed once on its own floor of ten pings, with nothing wrong.
It was removed, and the fix stays on reading alone, said so in five places.
**This is the first rule of the family again, and the reason the control is
run even for a round that was hard to build: a new check is a claim until it
has been seen to fail. One that cannot is worse than none, since it reads as
coverage.**

## Four more, from the Pi's Ethernet scan (2026-11-12)

The Pi's network arc began the same day, with a device no emulator has
(#451, #452). Its second step is itself an instrument, a boot that reads
the controller once so that the plan can stop predicting, and three reviews
were mostly about whether that reading could be believed. None of the four
below was found by a run. Each was found by reading.

**A test that broke two things at once.** `amlscan` gained a third `_CRS`
shape, and one condition of it is that the method ends in a `Return`. The
test written for that condition built its bad method by cutting the bytes
short, which broke the name after the opcode as well, and the walk refused
it for the name. With the condition taken out the test still failed its
input, for the other reason, and so still passed. A patching `_CRS` beside
a local one had no test at all. Both have one now, each seen to fail with
its condition out. **A test of a refusal has to break one thing. An input
wrong in two ways proves the first rule that reaches it, and that need not
be the one the test is named for.**

**A reading taken at the wrong moment.** The scan logs whether the
firmware has the controller's transmit, receive and DMA enables on, and
the plan said this settles whether the firmware leaves DMA running for the
kernel. The scan runs before `exit_boot_services`, because that is where
the logger is. The firmware's driver may stop the device in its exit
notification, so the line would have been true and would have answered a
question nobody asked, and step 5's design was waiting on it. The log line
now says "before the exit", and the design quiets the device whatever it
reads. **A reading is of a moment as well as of a register. Where the
question is about a later state, a true reading of an earlier one is the
well-formed wrong answer this document is about.**

**A rig named as the guard of code it never runs.** `make test-netdump`
boots QEMU with the flag set and checks that the scan touches nothing
where no GENET is declared. Its entry in `make-targets.md` and the
Makefile's comment listed "the `genet` crate" among the changes that owe a
run of it. On QEMU no GENET is declared, so not one line of that crate
executes there. For that trigger the rig could not fail, and the grep that
finds the rigs a change owes would have sent a `genet` change to it and
come back green. The clause is gone and says why. **The "run it when X
changes" clause is a claim that the rig executes X. It is written from
what the rig is about, and it has to be written from what the rig runs.**

**A list of what must not appear, already short.** The same rig refused a
register or PHY line by a hand-kept list of the scan's line prefixes. The
list was written beside the first version of the scan, and by the rework
the scan printed a line the list did not have. It now names the two lines
a machine with no GENET may print and refuses every other line of the
scan, so a line added later is refused without the rig being told.
**A must-not list is a copy of the code's output, and it drifts the way
copies do. Where the allowed set is small, name that.**

## Two more, from the Pi's first frame (2026-11-13)

The Pi's Ethernet sent its first frame today, or the device said it did.
Both of these are about what was watching.

**An observer placed where neither answer could reach it.** Step 6's
check is `tcpdump` on the Mac, the foreign observer, showing the board's
ARP request. The plan I wrote for the run said a direct cable is the best
observer, because a switch drops a frame with a bad checksum, and then
gave the command as `tcpdump -i en0`. On Hans's Mac `en0` is the Wi-Fi.
He ran it as written, behind the router, and it showed nothing. A frame
with a bad checksum dies at the router's switch. A good ARP request for
an address outside the router's subnet may not be passed to the wireless
side. So the capture was silent for a bad frame, silent for no frame, and
quite possibly silent for a good one, and its silence was the whole
result. Nothing was concluded from it, because Hans asked whether the
wireless mattered before I read it as a failure; had the transmit clock
delay been in doubt that hour, the next thing built would have been the
other pairing, on the word of an instrument that could not have said
otherwise. The control was cheap and was not run: before the Pi was
booted, show that capture one frame from the wire it is meant to watch.
**An observer's silence is a result only where its noise has been seen.
Show it the kind of thing it is waiting for, from where that thing will
come, before the run whose answer is "nothing".** The run waits for a USB
Ethernet adapter and a cable with nothing between.

**A pass that prints nothing.** The same morning's boots answered whether
the code that stops the device works against a live one: the firmware
leaves the MAC and both DMAs running, and three boots raised no line. The
driver prints a warning when a DMA does not say it stopped and nothing
when it does. So "it stopped" was read from the absence of a line, in a
log where a boot that skipped the stop entirely would have printed the
same. The records say "raised no line" and not "confirmed", which is the
honest wording and is not a check. The line step 6 added for a send does
it the other way: `first frame sent: 42 bytes, taken by the device` is
printed on success, once, and a timeout has a line of its own, so the two
outcomes and "the code did not run" are three different logs. **Where a
log is the only instrument, success needs a line as much as failure
does: a pass told by silence cannot be told from the code not having
run.** The stop still has no such line; it is on the list for the next
change to `genetnic.rs`.

**Both answered on 2026-11-14, one of them by a run.** The adapter came,
and the capture was shown its noise before it was asked for a silence:
`tcpdump` on the adapter's interface with no filter, started before the
Pi had power, and watched first. The Mac's own DHCP and ARP printed as
the link came up, 211 frames, and then the Pi's one, whole. The control
cost nothing but dropping the source filter the plan's command had
carried, which would have hidden the very frames that prove the capture
sees. The stop has its line too (#465), with the time it took and both
status registers. That one is not answered yet in the sense this file
means: no board has printed it, so today it is a line that a boot which
skipped the stop would also not print. It becomes an instrument at the
first boot that shows it.

## Five more, from the Pi's receive path and its address (2026-11-15)

The board received its first frames today, on the third try, and took its
address from a file. The fault it found was real and was the driver's.
These five are about what was watching, and the first is the one that
cost the boots.

**The model was written from the driver it tests.** The `genet` crate
looked for a received frame in the descriptor named by the producer
index's low byte. The device fills the ring from where its write pointer
was set, and the firmware had left the index at 10, so every frame was
looked for ten descriptors from where it lay. The crate's tests had
started that index at 5, at `0x00f0` and at `0xfffe` on purpose, and
passed: the model of the device placed each frame by the index's low
byte too. One reading of U-Boot produced both, so the tests showed that
two things I wrote agreed. The crate's doc already said "the model is
ours: only the board is a foreign observer", and that sentence had not
changed what a green suite was taken to mean. With the model made to do
what the board was seen to do, four tests failed against the unfixed
driver. **A model built from the same reading as the code it tests can
only fail where the two were typed differently. What it holds beyond
that has to be marked as seen on the device or as assumed, and the
assumed part is not evidence.** The transmit ring is indexed the same
way and its model is still the assumed kind: the index read 0 on the
board, so nothing has been seen.

**A line said once could not tell one from all.** The first boot's log
had `a received frame was dropped (Oversize; 0 taken before it); said
once`, and then nothing. One bad frame followed by a quiet wire prints
that. So does every frame dropped. A review earlier the same day had
said so and asked for the counts; they were printed only at 256 frames
taken and after, so the first boot, which took none, did not show them.
By the third boot `256 frames received so far; dropped: 0` is
what showed the ring had gone round. A count printed only on success
is still silent on the day it is wanted: the dropped count has no line
of its own while nothing is taken. **"Said once" keeps a log short by
discarding the only thing a second line would have added. Where it is
used, a count has to be printed somewhere, or the line reads the same
for the rare case and the total one.**

**Twenty equal checksums were of an error page.** I gave Hans `curl -s
http://10.0.2.34/bin/CPP | shasum`, twenty times, to compare with the
local file. The card spells it `/bin/cpp`. `curl -s` printed the `404`
body as it would have printed the file, and twenty identical hashes came
back that did not match. They read as a stable wrong answer and were a
stable nothing; on the boot before, the same command hashed empty input.
**A pipeline that hashes whatever came back passes an error through as
data. One response looked at, or `curl -f`, before the twenty.**

**The comparison was against a copy the device did not hold.** With the
name right the file still differed from `build/esp/bin/CPP`, and so did
every binary, because `make sdcard` stages the boot partition and the
card's root was an older build. For a few minutes that was a board
corrupting files in transit. What settled it was a man page: the card's
`man/tree` was its text from before an edit four days old. The check was
then made against what could not have changed, 241 static files, and
against the board's own first answer. **Before a device's bytes are
compared with a reference, ask what put those bytes on the device and
when. The plan's check named the staged file as the reference and no
step of the plan writes it to the card.**

**A wait that passed over its own answer.** `make test-net-config`
failed two checks on its first run with the guest having printed both
lines wanted. `drive-qemu.py`'s `wait_for` moves its mark to the end of
everything that has arrived once it finds a match, so of two lines
printed together it finds the first and can no longer see the second.
Every rig that waits for one line and then for the next has that in it,
and passes because lines usually arrive apart. This one was caught for
being red; the same slip in a rig whose second pattern is a "must not"
would be green. **An observer that consumes more than it matched has
lost evidence it never looked at.** The rig reads the whole transcript
now; `wait_for` is unchanged and is on the list.

And one from 2026-11-13 closed. The stop's line (`made quiet in N us`)
was "a line that a boot which skipped the stop would also not print"
until a board printed it. It printed on every one of today's seven
boots, 13 us each time.

## Five more, from the restart rigs and the receive interrupt (2026-11-16)

Every supervised server has a restart rig now, and the Pi's Ethernet
takes its receive interrupt. Both arcs were built check first, each
check run against a control, and the controls found five instruments
that would have read green over the fault.

**A serving check passed with the server dead.** The rig for `cond`
asked, after each restart, whether an `echo` printed. The control
refused cond's slot in `supervisor::register` and 5 of 12 checks failed
where accountd's, built the same way, failed 7 of 12. The `echo` still
printed with cond gone: `ulib::con_write` hands the bytes of a failed
call to the kernel's `PUTC`, so anything a program prints reaches the
console whether cond is alive or not. The rig's cond now answers a file
holding `restart-rig-echo` with a line only it writes, and the control
failed 7. **A check that a server serves has to be a request only that
server can answer. Where a fallback prints the same thing, the fallback
is part of what the check measures.**

**A check that passed in its own control.** fsd's rig had a thirteenth
check, that the kernel never said it had no kept image. With the old
192 KB limit put back, eight others failed and that one passed: an
unregistered server never reaches the line it looks for. It was removed.
**A check is only as good as the control that was run against it, and a
control that is only counted in its failures never says which checks sat
through it.** The control listed every check's verdict, which is what
showed it.

**"At least a hundred interrupts" passed with the fault in it.** The
step's check asked for a count of at least a hundred after a hundred
pings. The first build took 304 interrupts by 256 frames, more than
frames, and met it; so did every later build. The count is one interrupt
for a frame or a burst of them, so it cannot be graded against the
frames. The property is a count above 0 with the unmask in place and
exactly 0 with it left out, and that is what the board's control gave.
The extra interrupts were not found by the check. They were found by
the log, because I printed the count beside the frames taken. **A
threshold that the fault also clears is a floor, not a check; say what
the count must be in the control too.**

**Two tests that checked the parts and not the property.** Both found by
mutation, in the same pull request. The ack's read-back of the mask was to come
after its two writes, and the test compared the writes and then the
reads, each correct; with the read moved in front of the writes it
passed. It now records the three in the order they came. And `start`'s
reset of the masked flag, taken out, failed nothing, because every test
that mattered ended on a rearm that cleared the flag itself. Each got a
test that fails alone. **When a rule is an order or a state carried
across calls, a test of the calls one at a time cannot see it.** A third
was the model's own: a test that wrote a clear to the device's model and
asserted the model's re-raise, which no change to the driver could make
fail, and which hung the re-raise on every `Bus::read`, so other tests
passed on reads the driver happened to make. The model holds the rule
whatever is read now, and the test says it tests the model.

**A write no emulator can make fail.** The kernel sets a declared SPI
level-triggered at the GIC before enabling it, because the mask and the
rearm hold only for a level line. QEMU leaves its SPIs level already, so
with the write taken out nothing changes on any rig in the tree. It has
no control and says so: the boot line says what the GIC held, and on the
Pi's firmware it read level, so the write changed nothing there either.
A check for it would have to be a boot with the firmware's trigger forced
to edge, which nothing here can arrange. **Where no control can be
built, the record says which writes have none, and the board's line is
the only observer.**

## Three more, from `netd`'s waits and its receive loop (2026-11-17 to 2026-11-18)

Five of the Pi net plan's open items were fixed over two days, each with
a rig or a control on the board. Three of the rigs first passed over the
fault they were written for. Two were caught by a review and one by its
mutation.

**A duration the mutation also met.** `netd`'s load retried with
`NET_WAIT(40)` as a sleep, which returns at once with a message waiting,
and the fix (#477) made the 2 s budget a deadline on the clock.
`test-blank-disk`'s LOAD case typed `cpu` during the load and asked that
the wait last at least 1900 ms. The mutation that put `NET_WAIT` back
passed: the deadline holds the budget whatever the wait does, and the
early return only spins inside it, 2702 retries in 2003 ms, each a read
of `fsd`. The case now bounds the retries at 60 as well, and the
mutation fails. **When the fix is two mechanisms, a deadline and a sleep,
a check of what the first guarantees cannot see the second break.**

**A rig that checked a restart did not happen, and never that one did.**
The drain fix (#481) needed the supervisor to see progress at `NET_WAIT`,
and its first rule counted every `NET_WAIT`. `test-net-flood` checked
that no server was called wedged during a flood, and the rule passed it,
as did the board's flood. The review found what the rule hid: a `netd`
spinning through `NET_WAIT` taking nothing would never be restarted
either, and no check asked for a restart. The rule became progress only
after a pass that took input, and the rig gained a restart-rig `netd`
that spins on `NET_WAIT` and must be called wedged. Run against both
rules, the old one passes the flood and misses the spin, and a rule that
never marks fails the flood with four wedges. **A check that a watchdog
stays quiet is half a check. Its partner is a case where the watchdog
must fire, run in the same rig against the same rule.**

**A probe that judged the kernel's answer with a reading of its own.**
`NET_RECV` now answers `NET_FRAME_CUT` for a frame longer than the buffer
(#482), and `netd`'s `recv_one` has a branch for it. QEMU never sends a
frame over the 1600 bytes that branch needs, so the rig's `netd` asked
with a 16-byte buffer instead, and logged whether the answer was the
sentinel. It called the syscall and compared the answer itself, so
`recv_one`'s branch could read the sentinel as nothing, ending every
drain at the first long frame, and the rig still passed. The review
found it. The reading is now one function, `got`, which both call, and
the probe's line says how `got` read the answer; with `got` reading the
sentinel as nothing, the rig failed. **A probe built beside the code it
stands in for checks the probe. Have it call the code.**

## Three more, from the Pi net plan's last open items (2026-11-19)

Four pull requests closed the step 6 and step 8 items and #487's board
question, and each first version had its central claim corrected by a
review. Three of the corrections were instruments that could not see
what they were run for.

**A board run with nothing to test.** #487's review asked whether a
frame in the transmitter when the link drops leaves it busy afterwards,
and only the board could say. Boot 46 pulled the cable, put it back,
pinged, and passed. Its log showed `first frame sent` after the cable
went back in: nothing had been sent before the pull, so no frame could
have been stranded, and the run would have passed with the transmitter
broken in exactly the way asked about. Boot 47 pinged first, then
pulled. **A run for a state has to put the device in that state first.
Read the log for the event that makes the check mean something, not
only for the absence of the failure.**

**A stop that was the firmware's.** #488's first version stopped a boot
with an unusable timer frequency by `panic!`, and its QEMU table said 0
and 999 "stopped with the line". The rows were read from the first five
lines of each log. uefi's panic handler prints, then stalls ten seconds
on the firmware's timer (the one just found unusable), then calls
`ResetSystem(SHUTDOWN)`. The 0 run's log, read whole, went on to edk2's
`ASSERT ... TimerFreq != 0` inside that stall, and on a release firmware
the board would have powered off with the line gone. The control (0
with no check) had hit the same `ASSERT`, so the check and its control
ended alike, and the table could not tell them apart. The review read
the handler's source. The stop now parks in a loop of its own, and the
line is the console's last. **Where a run ends is part of its result.
Read the end of the log, and compare the check's ending with the
control's: if they are the same, the check has shown nothing.**

**Tests named for a defect that lived elsewhere.** #490 merged five
address parsers into `netconf`'s and added two tests for `netd`'s wrap
(`18446744073709551617.0.0.1` read as `1.0.0.1`). `netconf`'s parser had
always refused a part of four digits, so both tests passed on the code
before the change and could not fail on any code the change touched.
The wrap was in `netd`'s copy and its decimal reader, and neither was
tested. The review found it. The wrap tests now sit beside the readers
that had the fault (`accounts::parse_dec`, which `netd` now calls), and
fail with the wrapping arithmetic put back. **A test is for the code
that had the fault. Run it against the old code first: a regression
test that passes there was written for a different defect.**

## Four more, from the echo reply and the lint (2026-11-19 to 2026-11-20)

`netd` learned to answer a ping (#492), to answer it while it waits on
an op of its own (#493), and `make test` learned to lint the kernel and
the servers (#495). Each first version had an instrument that could not
see what it was there for, and every one of the four was found by a
review or a mutation, none by a failure.

**Cases that an earlier check turned away.** `test-echo-reply` had a
case for a request with IP options and one for a total too short for an
echo, and each passed with the guard it was named for removed. The
options broke the header checksum and the short total the ICMP one, so
both frames were refused before they reached their guard. They were
rebuilt to pass every check but their own: option words that sum to
zero, and a bare 4-byte ICMP message with a good checksum. The record
had also said fourteen guards were controlled; it was twelve, and is
nineteen now, each removed in turn and failing its own check alone.
**A case named for a guard has to pass every check before it, or it
tests the first one that refuses it.**

**An observer with a floor above the answer.** The same rig counted a
frame from the guest as ICMP only from 42 bytes up, an echo's minimum
with its 8-byte header. The reply to the bare 4-byte message is 38, so
with the short-total guard removed `netd` would have answered and the
rig would have reported nothing heard: a pass. The floor is 34, the
Ethernet and IP headers. A match on the sequence number, tried for the
"must not answer" cases, went back to any ICMP frame for the same
reason: a mangled reply is still an answer. **A "nothing came back"
check is only as wide as the observer's idea of what can come back.**

**A mutation cut in half by precedence.** To remove `answer_echo`'s
source checks at once, I put `if false &&` in front of a condition
whose tests were joined by `||`. `&&` binds tighter, so only the first
test, the Ethernet source, was removed; the others still refused, and
their cases passed for the wrong reason. The source checks were then
mutated one at a time, with cases of their own. **A mutation is code:
read what it removes, not what it was meant to remove.**

**A suite green on a tree its own tools refuse, and the fix's comment
the next gap.** Removing a dead arm in #493 left a one-arm `match`;
`cargo clippy -p netd -- -D warnings` refused it and `make test` exited
0, because its clippy covered the pure crates and nothing else. #495
added the kernel and the four servers, with a planted lint as the
control for each. Its Makefile comment then said the servers' rig
builds needed no lint, since every rig reads its feature through
`cfg!()`. That was true of all eleven feature reads and checked by
nothing, and the first `#[cfg(feature = "restart-rig")]` item would
have reopened the gap with `make test` green. The review found it. The
five `cargo check` runs of the rig builds are clippy now, and a lint
planted under that `cfg` passes the default clippy and fails
`make test`. **A comment that explains why a check is not needed is a
check nobody runs; replace it with the check where it costs nothing.**

The board added a repeat of 11-19's first lesson rather than a new
one. Boot 50's first run, ten pings from the Mac with two Pi pings
somewhere in it, could not show #493: with no timestamps nothing said
the waits overlapped the Mac's pings, so it would have passed with the
fix taken out. The run that could fail was a hundred Mac pings every
0.2 s across seven Pi waits of a second each. It passed, and it rests
on when the Pi's pings were typed, with no control on the board.

## Three more, from the lint's reach and `wait_for` (2026-11-21)

`make test` came to lint every userland crate in one clippy run (#498),
and `wait_for` came to mark the end of its match (#499). Two of the
three were found by review and settled by a check; the third was found
by running every rig for a change that had nothing to do with it.

**A guard narrower than the property it guards.** One clippy run over
69 crates is a lint of what ships only while nothing in that build turns
on a dependency's feature, because cargo unifies features across a run.
The first commit said so in its message ("none sets a feature, so each
builds as it ships"), and the review made it a check: a crate that sets
a dependency's `features` or `default-features = false` is refused by
name. The next review found the check looking at the wrong population.
It read only the crates being linted, while the pure crates are in the
same build as their dependencies, and only a dependency's `features`,
while a `[features]` entry naming another crate's (`ulib/ctl`) turns one
on just as well. `clusterkeys` setting a feature on `ed25519`, and `cat`
with `default = ["ulib/ctl"]`, would both have passed the first guard
and changed what every crate beside them was linted as. Both are refused
now, each by a control. **A guard has to read everything the property is
about, not everything the guarded step names.**

**An observer's rule that was wrong for one reason and right for
another.** `wait_for` moved its mark to the end of the buffer, which
lost the second of two lines printed together (2026-11-15). Moving it to
the end of the match fixed that, and the self-test held both halves:
later output is found, earlier output is not. The review found what the
old rule had also been doing: it passed over a second copy of a prompt,
which two shells on one console can print within the settle, and the new
rule keeps that copy for the next wait. The self-test could not see the
difference, because every case filled its buffer before the wait with
the settle at 0, so nothing ever arrived after a match. Sixty of the 61
rigs that wait through `wait_for` passed on the new rule, the two the
review named among them, so it was kept. The self-test gained the case,
and rule 2 says a rig given two prompts waits for both. The same review
found a wait that never waits: a pattern that can match the empty
string returns at once without moving the mark. It is refused, and
removing the refusal fails the self-test. **When an instrument's rule
changes, list what the old rule did, not only what it got wrong; the
cases it handled by accident are the ones the new rule drops.**

**A rig red on main that nobody ran.** The 61 rigs were run for #499,
and `test-long-set` failed two of its setups on the Mac, before any boot.
With main's `drive-qemu.py` it failed the same way. Nothing in `make
test` runs it, and its entry in `make-targets.md` owes a run to changes
in `fsd`'s exFAT code and mount lines, so a change to anything else that
reaches the image owes it nothing, and when it went red is not known. A
rig that is run only when its subject changes says nothing about whether
it still works when something else does. It is on the roadmap. **An instrument nobody runs
is not green; it is unread.**

## Four more, from the clone fixes and the boot log's ring (2026-12-04 to 2026-12-05)

Two small `netd` fixes (#511, #512) and the boot log's first two steps
(#514, #515). One was found by a control, one by a mutation harness, one by
review, and one was found again after it had already been written down.

**An anchor taken from the thing being checked.** `make test-boot-log`
compares the kernel's ring, dumped from guest memory by QEMU's monitor,
with the serial capture, byte for byte. It found where to start in the
capture by searching for the ring's own first line. It passed on its first
real run, and the control with the pre-exit logger not recording passed the
comparison too: a ring missing its first 2 KB began at a later line, the
capture was found to agree from there on, and only the separate check for
a pre-exit line failed. The comparison now starts at the kernel's first
byte as found in the capture, and the control fails it. **Where a check
starts reading is part of what it checks; take the start from the
observer's side, never from the thing observed.**

**A mutation that hangs is not a mutation caught.** The `logring` crate's
nine mutations were run by a harness with no timeout, and two of them
never ended. One sent the test helper that follows the log round forever;
the other made `read`'s own copy step zero bytes long, so `read` spun. A
hang never turns `make test` red, so both rules were in fact unchecked
while the tests looked complete. The helper now fails when it has not
reached the end within the bytes written, and `read` ends at a step that
copies nothing, which in the kernel is also a spin under the console lock
avoided. With both changed, all nine fail. **Bound every loop a test
drives, and give the harness a timeout: a check that can only stop, not
fail, is a check that cannot fail.**

**Two readings taken at different moments, compared as one.** The same
rig's first version dumped the ring and then read the capture again, and
compared the two. A byte the guest wrote between them, or one QEMU had not
yet delivered when the ring was taken, would have failed a correct kernel.
The review found it before it did. The capture is now read before the
dump and after it: the ring must hold all of the first and nothing beyond
the second. **An observer that reads two things to compare them has to
say when it read each, or the comparison grades the timing.**

**A blind spot written down is still a blind spot.** On 2026-11-22 a
`test-run-orphan` boot stalled in the firmware with an ending
`firmware_stalled` did not know (`start failed: Aborted`, two `Tpm2` lines,
the screen clears), and the roadmap recorded that the classifier lacked it.
On 2026-12-04 the same ending stopped a `test-net-dial` boot, a rig that
does call `boot_stalled`, which graded it FAILED and wrote `booted` in the
stall log. The note had described the gap accurately for eleven days, and
nothing about the classifier had changed. The transcript is kept this
time, and the one thing to settle first, a kernel hanging before its first
line leaves the same transcript, is beside it on the roadmap. **A known
gap in an instrument keeps misreporting until the instrument changes; the
record of it changes nothing that runs.**

## Three more, from the boot log's last three steps (2026-12-06 to 2026-12-07)

`/proc/log` (#518), the card's copy (#519), the board (#520) and the
records (#521). One was found by a control, one by staging the board, and
one on the board itself.

**A count that the failure also produces.** `make test-boot-log` decided
that root's `cat /proc/log` ended by counting the `task N exited` lines
that come back when it does: the ones before it, echoed, and its own. The
control with the reader's end not fixed, in which `cat` never ends, passed
that check. The endless `cat` printed the log, which held the exit lines,
and then its own echo of them, so the count was reached by the failure it
was there to catch. The check now also wants the console silent at the
prompt, and no more than the expected count; the control fails it with 792
exit lines against 7. **A count is a check only if the failure cannot reach
the same number; ask what the broken run prints before trusting what the
working one does.**

**A rig that boots a stand-in.** `make test-log-copy` boots a copy of
`disk.img` and passed, with three controls failing it, and step 3's records
said `make disk`, "the Pi's layout", gave the board its `/var/log`. The
board's card is not written by `make disk`. `make bootstick` builds its
root from `ext2part.img`, which had no `/var/log`, so on the one machine
the copy exists for it would never have run. It was found only on
staging the card for step 4, by reading the `bootstick` target. Both now
write one root, and `make test-bootstick`, which runs `bootstick.py`
itself, checks a written card has the directory, failing with the old
image put back. **A rig checks the artifact it builds; when the shipped
one is built by another path, the check belongs on that path.**

**The capture is an observer, and it edits.** Step 1's comparison, ring
against serial capture byte for byte, passed on QEMU on every run. On the
Pi the same comparison would have failed at byte 37: the board's firmware
console wraps a line at 80 columns, inserting a line break the kernel never
wrote, and its boot prompt had taken the first 43. The ring was right and
the capture was not the stream. QEMU's firmware does not wrap, so no rig
could have shown it. The board's comparison takes the line breaks out
before the exit and is byte for byte after it, and `testing-pi4.md` says
so. **The reference a check compares against was produced by something too;
on a new platform, find out what that something does to the bytes before
reading a difference as the subject's.**

## Four more, from a download onto the board (2026-12-08 to 2026-12-12)

Pi net step 10b (#525) and the arc's records (#526). One was found on the
board, two by the reviews, and one by measuring again.

**A tool that says done when it is not.** `dial` ended a 4 MiB download
after 969 bytes with exit 0, and the shell wrote what it had into the file
as it would have written the whole. Nothing in the run said it was short:
the header and the bytes kept were right, and the exit code was the one a
whole transfer gives. It was found because the board's file was compared
with the size of the Mac's, which was only done because the arc's **Done
when** asked for the bytes to be checked and step 10 had not. `dial` now
gives up with a line and exit 1, and `make test-dial-download` has a
server that goes silent mid-file. **A program's exit status is an
observer's verdict; check what it says for the failure it is meant to
report before trusting what it says for success.**

**A check the subject's own behaviour could pass.** `make test-net-dial`'s
check 11 proved the window resend by an update arriving half a second
after the first, the reads' updates ignored. `dial` drains the buffer in
two reads, each sending an update, and on a slow guest the second could
come after the half second, so the check would pass with the resend taken
out. The first control passed only because the guest was quick. The check
now wants a second update with the full window of 768, which no read
sends, since no read frees the whole buffer twice. **A timing gap is not
a property: find the thing only the mechanism under test can produce, and
check for that.**

**A rig that names the wrong peer.** `make test-dial-download` said the
host's own TCP was the guest's peer, "as the Mac's is on the board, with
the persist timer a real stack has", and the step's records repeated it.
Under QEMU's user network the guest talks to SLIRP's own BSD-derived stack,
which relays to the host over sockets, so the rig had never met the Mac's
stack; the second review read it from how SLIRP works. The rig and the
records now say SLIRP, and the board run is named as the only one that
meets the Mac. **Before a rig is evidence about a foreign system, find out
which system it actually talked to.**

**An expected number from another day.** The board's 4 MiB count was
4194505, and the number I had given to expect was 4194501, the total from
2026-12-08's run. The difference was the header: the server's answer that
day was 197 bytes, and on 2026-12-11 it was 201. Measured again against
the same server at the time of the run, the count was exact. The rig
already did this, reading the header's length from the server it was
about to use, and I had not done it by hand. **An expected value is
measured too, and it belongs to the run it is compared with.**

## Four more, from SSH's capacity step (2026-12-19 to 2026-12-20)

SSH step 6 (#543), its review, and the reading of step 6b (#544). Two
were found by the review, one by a question the review prompted, and
one by reading the code the review pointed at.

**An observer that echoes whatever number it is sent.** The refusal a
third connection gets carried reason 4, "too many connections", and
`make test-sshproto` and `make test-ssh-capacity` both checked that
OpenSSH printed `:4: too many connections`. Both passed from the first
run. RFC 4253 gives `SSH_DISCONNECT_TOO_MANY_CONNECTIONS` as 12, and 4
is `RESERVED`: the number came from my recommendation for S2, the code
was written from the decision, and the checks were written from the
code. OpenSSH prints any reason it is given, so it confirmed my number
back to me. A mutation to reason 3 failed the check, and that showed the
check could tell two numbers apart, not that either was right. Found
while answering the review of #543, which did not raise it. **When the
observer reports what it was sent, the check grades the sender's belief:
the expected value needs a source outside the code, here the RFC's
table.**

**A window wide enough for the fault.** The keepalive check required
`sshd` to give up on a silent client between 120 s and 270 s after it
went quiet. Three keepalives 60 s apart close it near 240 s, but one
would close it at 120 s and two at 180 s, both inside the window, and
the console line is a fixed string. The run on the `sshd` before step 6
failed the check because it had no keepalive at all, which was the
only control run. The review of #543 found it. The floor is now 195 s,
and `KEEPALIVES` set to 2 fails it (closed at 180 s). **A bound is a
check only for the values outside it: put the wrong count's value
outside, and run that count.**

**A control stated and not run.** `test-spawn-owner`'s docstring said
that on a kernel with no `SPAWNED_ID` all four identity checks fail.
Two would pass: an unknown syscall answers `u64::MAX`, which is
`GET_ID_ERR`, the value two checks expect. The controls that were run
removed one half of the kernel's change at a time, and each failed what
it should; the whole-syscall case was written down as a consequence and
never booted. The review found it from the dispatch table's default arm.
**A control is what was run; a control inferred from the ones that
were is a claim, and the sentinel an unknown call returns is the first
thing it gets wrong.**

**A reviewer's finding passed on unread.** The review of #543 reported,
as pre-existing, that `sshd` grants netd's capability by slot after the
`SPAWN`, so a task that refilled the slot of a command that ended at
once would get the grant. I relayed it to Hans as a kernel change wanted
before the board, and wrote it into `roadmap-ssh.md` in the same PR.
When I came to fix it the next morning, the code refused it in one
line: `DELEGATE` grants only to the caller's own child, and
`is_child_of` compares the grantee's recorded spawner identity with the
caller's current occupant, so a stranger in the slot is refused. #544
corrects the record. **A finding is an observer's report too: read the
code it names before it becomes a roadmap item, not after.**

