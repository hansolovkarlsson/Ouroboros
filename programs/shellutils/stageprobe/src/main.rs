//! `stageprobe` - the owner of the kernel's spawn staging, for
//! `make test-spawn-owner` (`scripts/test-spawn-owner.py`). A probe, not a
//! tool: it claims the staging the way a spawner does (one `SPAWN_STAGE`
//! chunk) and then does NOT spawn, so the rig can see what the kernel does
//! for everyone else while a spawn is in progress, and when it ends.
//!
//! ```text
//! stageprobe hold <ms>            claim, hold for <ms>, exit without a SPAWN
//!                                 (the release is the task's end)
//! stageprobe hold <ms> abandon    claim, hold for <ms>, give the staging up
//!                                 with a SPAWN of total 0, then linger ten
//!                                 times as long before exiting (the release
//!                                 is the abandon, with the task still alive)
//! stageprobe over                 claim one 16-byte chunk, then SPAWN a total
//!                                 of 4096 with argv and cwd lengths of 512 and
//!                                 128: the kernel must answer SPAWN_ERROR (a
//!                                 total past what this owner staged), never
//!                                 read the previous stager's bytes as a program
//! stageprobe sparse <total>      one 16-byte chunk ending at <total>, with
//!                                 nothing staged below it, eight seconds'
//!                                 wait (the refusal must have claimed
//!                                 nothing, so another task spawns
//!                                 meanwhile), then a SPAWN of <total>: the
//!                                 kernel must refuse the chunk and the
//!                                 SPAWN with SPAWN_ERROR. Given the
//!                                 size of /bin/STAGEPROBE, the buffer below
//!                                 the chunk holds the shell's copy of this
//!                                 program, so a kernel that took the chunk
//!                                 starts that copy, which prints its usage
//!                                 (the high review of #303)
//! stageprobe check <ms>           wait <ms>, then try to claim every 20 ms:
//!                                 report the first refusal and the claim that
//!                                 follows it, give the claim up, exit 0; exit
//!                                 3 if never refused, 2 if never claimed
//! stageprobe churn <rounds>      spawn two children (`stageprobe nap`), end
//!                                 the FIRST one, then the second: each
//!                                 child's region freed out of the order it
//!                                 was taken, <rounds> times. A line every 10
//!                                 rounds, `churn done <rounds>` and exit 0 at
//!                                 the end; a refused spawn says its code
//!                                 and exits 6
//! stageprobe nap                  churn's child: sleep until killed
//! stageprobe identity            SPAWNED_ID (SSH step 6, S3): spawn a `nap`
//!                                 child, kill it before reading anything,
//!                                 so its slot is free (as one that faulted
//!                                 at once is, without a fault line in
//!                                 QEMU's trace), then a `nap` child that
//!                                 takes a free slot, then a SPAWN that
//!                                 fails. One line:
//!                                 `identity gone <id> slot <s> now <id>
//!                                 refilled <id> slot <s> failed <id>`:
//!                                 what SPAWNED_ID named for the gone child,
//!                                 its slot, what TASK_IDENTITY reads there
//!                                 after it ended, the same two for the nap
//!                                 child, and SPAWNED_ID after the failure
//! ```
//!
//! `churn` is for `make test-spawn-memory`: until 2026-12-16 a region ended
//! out of order was leaked, and the leaks walked the allocator down from the
//! top of RAM through the firmware's runtime memory and into the kernel's
//! own image (QEMU's `make run`: the 31st region down).
//!
//! Every line names the probe's own task slot, so the rig can `kill` a
//! holder and tell two probes' lines apart. Since 2026-10-11.

#![no_std]
#![no_main]

/// What `check` sleeps between tries, and how long it tries for.
const POLL_US: u64 = 20_000;
const GIVE_UP_US: u64 = 40_000_000;

/// The chunk a claim stages: any bytes, at offset 0. Never spawned.
static CHUNK: [u8; 16] = *b"stageprobe-chunk";

fn usage(target: u64) -> ! {
    ulib::write_out(target, b"usage: stageprobe hold <ms> [abandon] | check <ms> | over | sparse <total> | churn <rounds> | nap | identity\r\n");
    ulib::end_of_stream(target);
    ulib::exit(2);
}

/// One `SPAWN_STAGE` of [`CHUNK`] at offset 0: `0` when this task now owns
/// the staging, `SPAWN_ERR_STAGING_BUSY` while another does.
fn claim() -> u64 {
    ulib::syscall4(syscall_abi::SPAWN_STAGE, 0, CHUNK.as_ptr() as u64, CHUNK.len() as u64, 0)
}

/// A `SPAWN` with a total of `0`: refused as empty, and the staging released.
fn abandon() -> u64 {
    ulib::syscall4(syscall_abi::SPAWN, 0, syscall_abi::CON_TASK, 0, 0)
}

fn sleep_ms(ms: u64) {
    ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + ms * 1000);
}

fn say(target: u64, me: u64, text: &[u8], value: Option<u64>) {
    let mut out = [0u8; 128];
    let mut n = 0;
    ulib::emit(&mut out, &mut n, b"stageprobe ");
    ulib::emit_dec(&mut out, &mut n, me);
    ulib::emit(&mut out, &mut n, b": ");
    ulib::emit(&mut out, &mut n, text);
    if let Some(v) = value {
        ulib::emit_dec(&mut out, &mut n, v);
    }
    ulib::emit(&mut out, &mut n, b"\r\n");
    ulib::write_out(target, &out[..n]);
}

#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    let target = ulib::stdout_target();
    let me = ulib::self_task();
    let mut word = [0u8; 16];
    let Some(len) = ulib::arg(1, &mut word) else { usage(target) };
    let mode = match &word[..len.min(word.len())] {
        b"hold" => 0,
        b"check" => 1,
        b"over" => 2,
        b"sparse" => 3,
        b"churn" => 4,
        b"nap" => 5,
        b"identity" => 6,
        _ => usage(target),
    };
    if mode == 6 {
        identity(target, me);
    }
    if mode == 5 {
        // Blocked, not spinning, so a kill ends it where it sleeps.
        loop {
            sleep_ms(60_000);
        }
    }
    if mode == 2 {
        let r = claim();
        if r != 0 {
            say(target, me, b"could not claim the staging, code ", Some(r));
            ulib::end_of_stream(target);
            ulib::exit(1);
        }
        let r = ulib::syscall4(syscall_abi::SPAWN, 4096, syscall_abi::CON_TASK, 512, 128);
        say(target, me, b"spawn of a total past the staged chunk answered code ", Some(r));
        ulib::end_of_stream(target);
        ulib::exit(if r == syscall_abi::SPAWN_ERROR { 0 } else { 5 });
    }
    let mut num = [0u8; 16];
    let Some(len) = ulib::arg(2, &mut num) else { usage(target) };
    let Some(ms) = core::str::from_utf8(&num[..len.min(num.len())]).ok().and_then(ulib::parse_u64) else {
        usage(target)
    };
    if mode == 4 {
        churn(target, me, ms);
    }
    if mode == 3 {
        let total = ms;
        if total < CHUNK.len() as u64 {
            // Not usage(): the rig reads a usage line as the previous
            // stager's program started, and this is the probe's own
            // argument at fault.
            say(target, me, b"sparse total under the chunk's size: ", Some(total));
            ulib::end_of_stream(target);
            ulib::exit(2);
        }
        let offset = total - CHUNK.len() as u64;
        let r = ulib::syscall4(syscall_abi::SPAWN_STAGE, offset, CHUNK.as_ptr() as u64, CHUNK.len() as u64, 0);
        say(target, me, b"a chunk with nothing staged below it answered code ", Some(r));
        // Long enough for the rig's `echo` to stage and spawn whole before
        // this SPAWN, on four cores under TCG too (the third review).
        sleep_ms(8000);
        let s = ulib::syscall4(syscall_abi::SPAWN, total, syscall_abi::CON_TASK, 0, 0);
        say(target, me, b"spawn of the sparse total answered code ", Some(s));
        ulib::end_of_stream(target);
        ulib::exit(if r == syscall_abi::SPAWN_ERROR && s == syscall_abi::SPAWN_ERROR { 0 } else { 5 });
    }
    let mut abandon_it = false;
    if let Some(len) = ulib::arg(3, &mut word) {
        if &word[..len.min(word.len())] != b"abandon" {
            usage(target);
        }
        abandon_it = true;
    }

    if mode == 0 {
        let r = claim();
        if r != 0 {
            say(target, me, b"could not claim the staging, code ", Some(r));
            ulib::end_of_stream(target);
            ulib::exit(1);
        }
        say(target, me, b"holding the spawn staging for ms ", Some(ms));
        sleep_ms(ms);
        if abandon_it {
            // Refused as empty (SPAWN_ERR_TOO_LARGE), the staging released.
            let r = abandon();
            say(target, me, b"abandoned the staging, spawn answered code ", Some(r));
            sleep_ms(ms * 10);
        }
        say(target, me, b"exiting", None);
        ulib::end_of_stream(target);
        ulib::exit(0);
    }

    // check: wait, then try until refused and then until claimed.
    say(target, me, b"checking after ms ", Some(ms));
    sleep_ms(ms);
    let start = ulib::monotonic_us();
    let mut refusals = 0u64;
    loop {
        let r = claim();
        if r == 0 {
            break;
        }
        if r == syscall_abi::SPAWN_ERR_STAGING_BUSY {
            if refusals == 0 {
                say(target, me, b"refused, the staging is held, code ", Some(r));
            }
            refusals += 1;
        } else {
            say(target, me, b"claim failed with an unexpected code ", Some(r));
            ulib::end_of_stream(target);
            ulib::exit(4);
        }
        if ulib::monotonic_us() - start > GIVE_UP_US {
            say(target, me, b"never claimed, refusals ", Some(refusals));
            ulib::end_of_stream(target);
            ulib::exit(2);
        }
        ulib::syscall(syscall_abi::SLEEP_UNTIL, ulib::monotonic_us() + POLL_US);
    }
    say(target, me, b"claimed after refusals ", Some(refusals));
    abandon();
    ulib::end_of_stream(target);
    ulib::exit(if refusals > 0 { 0 } else { 3 });
}

/// This program's own file, read once into the heap and staged from there
/// for every child: churn measures the kernel, not the disk.
const SELF_PATH: &str = "/bin/STAGEPROBE";

/// Spawn one `stageprobe nap` from `image`: the staging, the argv, the
/// `SPAWN`. Its answer: the child's slot, or the kernel's code.
fn spawn_nap(image: &[u8]) -> u64 {
    spawn_child(image, b"nap")
}

/// Spawn one `stageprobe <word>` from `image`.
fn spawn_child(image: &[u8], mode: &[u8]) -> u64 {
    let mut offset = 0usize;
    while offset < image.len() {
        let end = (offset + 512).min(image.len());
        let chunk = &image[offset..end];
        let r = ulib::syscall4(syscall_abi::SPAWN_STAGE, offset as u64, chunk.as_ptr() as u64, chunk.len() as u64, 0);
        if r != 0 {
            if offset > 0 {
                abandon();
            }
            return r;
        }
        offset = end;
    }
    // argv: a count, then each word as a length and its bytes.
    let mut blob = [0u8; 32];
    let mut w = 0usize;
    blob[w..w + 4].copy_from_slice(&2u32.to_le_bytes());
    w += 4;
    for word in [&b"stageprobe"[..], mode] {
        blob[w..w + 4].copy_from_slice(&(word.len() as u32).to_le_bytes());
        w += 4;
        blob[w..w + word.len()].copy_from_slice(word);
        w += word.len();
    }
    if ulib::syscall4(syscall_abi::ARGS_STAGE, blob.as_ptr() as u64, w as u64, 0, 0) != 0 {
        abandon();
        return syscall_abi::SPAWN_ERROR;
    }
    ulib::syscall4(syscall_abi::SPAWN, image.len() as u64, syscall_abi::CON_TASK, w as u64, 0)
}

/// Kill `child` and wait, bounded, until its slot reads unused: a task on
/// another core ends at that core's next entry, so the slot may still be
/// held for a moment after `KILL` answers.
fn end_child(target: u64, me: u64, child: u64) {
    let r = ulib::syscall(syscall_abi::KILL, child);
    if r != 0 {
        say(target, me, b"kill refused, code ", Some(r));
        ulib::end_of_stream(target);
        ulib::exit(7);
    }
    for _ in 0..500 {
        if ulib::syscall(syscall_abi::TASK_STATE, child) == syscall_abi::TASK_STATE_UNUSED {
            return;
        }
        sleep_ms(2);
    }
    say(target, me, b"a killed child's slot never came back: ", Some(child));
    ulib::end_of_stream(target);
    ulib::exit(7);
}

/// SPAWNED_ID against TASK_IDENTITY read after the spawn (S3 of
/// `roadmap-ssh.md`): see the module doc's `identity`.
fn identity(target: u64, me: u64) -> ! {
    let image = read_self(target, me);
    let gone_slot = spawn_child(image, b"nap");
    if gone_slot >= syscall_abi::FS_ERR_MIN {
        say(target, me, b"first child refused, code ", Some(gone_slot));
        ulib::end_of_stream(target);
        ulib::exit(6);
    }
    // Gone, and its slot free, before its identity is read.
    end_child(target, me, gone_slot);
    let gone = ulib::syscall(syscall_abi::SPAWNED_ID, 0);
    let now = ulib::syscall(syscall_abi::TASK_IDENTITY, gone_slot);
    let nap_slot = spawn_child(image, b"nap");
    if nap_slot >= syscall_abi::FS_ERR_MIN {
        say(target, me, b"nap child refused, code ", Some(nap_slot));
        ulib::end_of_stream(target);
        ulib::exit(6);
    }
    let refilled = ulib::syscall(syscall_abi::SPAWNED_ID, 0);
    // A SPAWN the owner check refuses, nothing staged, after that success:
    // it must not leave the record naming the nap child (the review of #543).
    let _ = ulib::syscall4(syscall_abi::SPAWN, 0, syscall_abi::CON_TASK, 0, 0);
    let refused = ulib::syscall(syscall_abi::SPAWNED_ID, 0);
    end_child(target, me, nap_slot);
    // Another success, so the next failure has a record to clear.
    let again_slot = spawn_child(image, b"nap");
    if again_slot >= syscall_abi::FS_ERR_MIN {
        say(target, me, b"third child refused, code ", Some(again_slot));
        ulib::end_of_stream(target);
        ulib::exit(6);
    }
    end_child(target, me, again_slot);
    // A SPAWN that fails past the owner check: staged, then given up with
    // a total of 0.
    let _ = claim();
    let _ = abandon();
    let failed = ulib::syscall(syscall_abi::SPAWNED_ID, 0);
    let mut out = [0u8; 200];
    let mut n = 0;
    ulib::emit(&mut out, &mut n, b"stageprobe ");
    ulib::emit_dec(&mut out, &mut n, me);
    ulib::emit(&mut out, &mut n, b": identity gone ");
    ulib::emit_dec(&mut out, &mut n, gone);
    ulib::emit(&mut out, &mut n, b" slot ");
    ulib::emit_dec(&mut out, &mut n, gone_slot);
    ulib::emit(&mut out, &mut n, b" now ");
    ulib::emit_dec(&mut out, &mut n, now);
    ulib::emit(&mut out, &mut n, b" refilled ");
    ulib::emit_dec(&mut out, &mut n, refilled);
    ulib::emit(&mut out, &mut n, b" slot ");
    ulib::emit_dec(&mut out, &mut n, nap_slot);
    ulib::emit(&mut out, &mut n, b" refused ");
    ulib::emit_dec(&mut out, &mut n, refused);
    ulib::emit(&mut out, &mut n, b" failed ");
    ulib::emit_dec(&mut out, &mut n, failed);
    ulib::emit(&mut out, &mut n, b"\r\n");
    ulib::write_out(target, &out[..n]);
    ulib::end_of_stream(target);
    ulib::exit(0);
}

/// This program's file, read whole into the heap.
fn read_self(target: u64, me: u64) -> &'static [u8] {
    let heap = ulib::heap();
    let mut len = 0usize;
    loop {
        if len >= heap.len() {
            say(target, me, b"own image larger than the heap", None);
            ulib::end_of_stream(target);
            ulib::exit(2);
        }
        // A piece at a time: a grant of the whole heap is refused.
        let end = (len + 16 * 1024).min(heap.len());
        let r = ulib::fs_read_bulk(SELF_PATH, len as u64, &mut heap[len..end]);
        if r >= syscall_abi::FS_ERR_MIN {
            say(target, me, b"could not read /bin/STAGEPROBE, code ", Some(r));
            ulib::end_of_stream(target);
            ulib::exit(2);
        }
        if r == 0 {
            break;
        }
        len += r as usize;
    }
    &heap[..len]
}

fn churn(target: u64, me: u64, rounds: u64) -> ! {
    let image = read_self(target, me);
    say(target, me, b"churn rounds ", Some(rounds));
    for round in 1..=rounds {
        let first = spawn_nap(image);
        if first >= syscall_abi::FS_ERR_MIN {
            say(target, me, b"first spawn refused at round ", Some(round));
            say(target, me, b"code ", Some(first));
            ulib::end_of_stream(target);
            ulib::exit(6);
        }
        let second = spawn_nap(image);
        if second >= syscall_abi::FS_ERR_MIN {
            say(target, me, b"second spawn refused at round ", Some(round));
            say(target, me, b"code ", Some(second));
            end_child(target, me, first);
            ulib::end_of_stream(target);
            ulib::exit(6);
        }
        // The first-taken region freed first: the out-of-order case.
        end_child(target, me, first);
        end_child(target, me, second);
        if round % 10 == 0 {
            say(target, me, b"churn round ", Some(round));
        }
    }
    say(target, me, b"churn done ", Some(rounds));
    ulib::end_of_stream(target);
    ulib::exit(0);
}
