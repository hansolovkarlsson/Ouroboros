//! The kernel's random generator, behind the `RANDOM` syscall (SSH's step 2,
//! D3 of `docs/roadmap/roadmap-ssh.md`): ChaCha20 keyed by a seed that never
//! leaves the kernel, answering every task.
//!
//! ## The seed
//!
//! - **The firmware's RNG, a draw of its own.** [`draw_firmware_seed`] asks
//!   `EFI_RNG_PROTOCOL` for 32 bytes before the exit, separately from the 32
//!   `bootid.rs` asks for. Those are `netd`'s (`BOOT_ID_ENTROPY`); were the
//!   generator keyed from them, `netd` could compute every answer `RANDOM`
//!   gives any other task, `sshd`'s keys among them. Two draws are two
//!   secrets.
//! - **A virtio-rng's 32 bytes, XORed in** where there is one
//!   ([`mix_device`]). XOR keeps the seed as strong as the stronger source
//!   when the two are independent, and a weak one cannot take from the other.
//! - **Seeded only when one source gave all 32 bytes.** A short draw is not
//!   counted: where neither source answers in full (Parallels, and QEMU with
//!   no virtio-rng, whose firmware has no RNG then either), `RANDOM` answers
//!   `RANDOM_UNAVAILABLE`, as it did before, and callers degrade loudly.
//!   [`start`] logs which it was, once, after the exit.
//!
//! ## The output: fast key erasure
//!
//! Every call runs ChaCha20 under the current key (nonce 0, counter from 0)
//! and takes the first 32 bytes of that keystream as the next key; the
//! caller gets the bytes after them. The old key is overwritten before the
//! call returns, so a later read of the kernel's memory does not reveal what
//! was handed out before it (Bernstein's "fast-key-erasure RNG", 2017).
//! "Overwritten" covers every copy Rust code can reach: the generator's own
//! buffers by `chachapoly::wipe`, ChaCha20's working state inside
//! `chachapoly::chacha20_block_into`, and the seed's buffers here, in
//! `main.rs`'s `init_entropy` and in `virtio_rng`'s DMA buffer. A copy the
//! compiler keeps in a register or spill slot is beyond any of them.
//! A call is at most one user pointer's worth (`MAX_USER_LEN`, 512 bytes),
//! nine blocks, so the counter never comes near wrapping.
//!
//! The generator is never reseeded: there is no further source to reseed
//! from on any machine this runs on, and a 256-bit key run forward is not
//! worn out by use.

use crate::synccell::SyncCell;

/// The bytes of seed each source is asked for, and the key's length.
const SEED_LEN: usize = 32;

struct Generator {
    key: [u8; SEED_LEN],
    /// The firmware's draw was whole.
    firmware: bool,
    /// A virtio-rng's draw was whole and is mixed in.
    device: bool,
    /// [`start`] has run: the sources are final.
    started: bool,
}

static GEN: SyncCell<Generator> =
    SyncCell::new(Generator { key: [0; SEED_LEN], firmware: false, device: false, started: false });

/// Asks the firmware's RNG for the generator's own 32 bytes. Must run before
/// `exit_boot_services`, and before [`mix_device`] and [`start`].
pub(crate) fn draw_firmware_seed() {
    let mut seed = [0u8; SEED_LEN];
    let whole = crate::bootid::firmware_entropy(&mut seed, "random") == SEED_LEN;
    // SAFETY: single-core, before the exit: no task exists to read it.
    let g = unsafe { &mut *GEN.get() };
    if whole {
        xor_into(&mut g.key, &seed);
        g.firmware = true;
    }
    chachapoly::wipe(&mut seed);
    log::info!(
        "Ouroboros kernel: random: the firmware's RNG {}",
        if whole { "gave the generator 32 bytes" } else { "gave the generator nothing" }
    );
}

/// XORs a virtio-rng's 32 bytes into the seed. Before [`start`].
pub(crate) fn mix_device(bytes: &[u8; SEED_LEN]) {
    // SAFETY: single-core, during boot, before any task runs.
    let g = unsafe { &mut *GEN.get() };
    if g.started {
        return;
    }
    xor_into(&mut g.key, bytes);
    g.device = true;
}

/// Fixes the seed and says, once, whether `RANDOM` will answer this boot.
pub(crate) fn start() {
    // SAFETY: single-core, during boot, before any task runs.
    let g = unsafe { &mut *GEN.get() };
    g.started = true;
    let line = match (g.firmware, g.device) {
        (true, true) => "seeded from the firmware's RNG and a virtio-rng: RANDOM answers",
        (true, false) => "seeded from the firmware's RNG: RANDOM answers",
        (false, true) => "seeded from a virtio-rng: RANDOM answers",
        (false, false) => "NOT SEEDED (no firmware RNG and no virtio-rng): RANDOM answers unavailable",
    };
    crate::console::println!("Ouroboros kernel: random: {line}");
}

/// Whether `RANDOM` answers this boot.
fn seeded(g: &Generator) -> bool {
    g.started && (g.firmware || g.device)
}

fn xor_into(key: &mut [u8; SEED_LEN], bytes: &[u8; SEED_LEN]) {
    for (k, b) in key.iter_mut().zip(bytes.iter()) {
        *k ^= b;
    }
}

/// Fills `out` from the generator and moves its key on. `None`, with `out`
/// untouched, when it is not seeded. `out` is at most a user pointer's
/// length; the caller has bounded it.
pub(crate) fn fill(out: &mut [u8]) -> Option<usize> {
    // SAFETY: called from the syscall dispatch under the kernel lock, the
    // generator's only reader and writer after boot.
    let g = unsafe { &mut *GEN.get() };
    if !seeded(g) {
        return None;
    }
    const NONCE: [u8; 12] = [0; 12];
    let mut block = [0u8; 64];
    chachapoly::chacha20_block_into(&g.key, 0, &NONCE, &mut block);
    let mut next = [0u8; SEED_LEN];
    next.copy_from_slice(&block[..SEED_LEN]);
    // The rest of block 0, then whole blocks from 1.
    let mut written = 0;
    let mut start = SEED_LEN;
    let mut counter = 1u32;
    while written < out.len() {
        let take = (64 - start).min(out.len() - written);
        out[written..written + take].copy_from_slice(&block[start..start + take]);
        written += take;
        if written < out.len() {
            chachapoly::chacha20_block_into(&g.key, counter, &NONCE, &mut block);
            counter += 1;
            start = 0;
        }
    }
    g.key = next;
    // What this call held of the keystream, gone with the old key.
    chachapoly::wipe(&mut block);
    chachapoly::wipe(&mut next);
    Some(written)
}
