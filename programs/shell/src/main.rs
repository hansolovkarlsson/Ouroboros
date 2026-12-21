//! Ouroboros's default shell: a real, separately-loaded userland program,
//! not kernel code. This is the first thing the kernel loads and runs: see
//! `kernel/src/loader.rs` for how a binary gets from the ESP's filesystem
//! into memory, and `kernel/src/tasks.rs` for how it gets turned into a
//! running EL0 task. The kernel picks *which* binary to load from a config
//! file, so this program can be replaced without touching kernel code -
//! see `docs/processes.md` for the full mechanism and a guide to writing a
//! replacement.
//!
//! Everything here used to live at EL1, in the kernel's own `shell.rs`
//! (buffer, backspace handling, echo), driven by a dedicated `shell_input`
//! syscall from a trivial EL0 poll loop. That syscall is gone now - this
//! program calls `try_read_char`/`putc` directly and does its own line
//! editing, which is what "the shell is a separate process" actually means
//! in practice, not just in theory.
//!
//! Deliberately has no global mutable state (the input buffer, current
//! working directory, etc. are all locals in `main`'s stack frame, passed
//! down by `&mut` reference): `linker.ld` defines but asserts empty
//! `.data`/`.bss`, since there's no crt0 here to zero a real `.bss` before
//! `main` runs, and the loader only copies exactly the file's bytes - a
//! nonzero `.bss` would just be missing from memory entirely.
//!
//! ## Phase 2: commands
//!
//! [`on_byte`] no longer just echoes the completed line - [`run_line`]
//! tokenizes it (whitespace-split, no quoting) and dispatches to a small
//! builtin table. `uptime` is the first builtin that needs real kernel
//! state (`get_ticks`, `syscall_abi::GET_TICKS`) rather than being
//! another echo demo - this program can no longer just read
//! `exceptions.rs`'s statics directly the way the kernel-resident line
//! editor it replaced could, so exposing that state needed a new
//! syscall.
//!
//! ## Phase 3c: disk commands, and why path resolution needed no ".."/"."
//! ## special-casing
//!
//! `ls`/`cat`/`cd` call two new syscalls (`fs_list_dir`/`fs_read_file`,
//! `kernel/src/syscall.rs`) that only ever take a real kernel state -
//! there's no direct hardware access from EL0, same reasoning as
//! `try_read_char`/`putc`. Both syscalls now need more than one argument
//! (a path pointer/length, a buffer pointer/length), which is why the
//! syscall ABI itself grew from 1 argument to 4 - see `syscall`/`syscall4`
//! below and `kernel/src/exceptions.rs`'s module doc comment.
//!
//! `cd` needs relative-path support (`cd BOOT`, not just `cd /EFI/BOOT`) -
//! [`resolve_path`] just concatenates `cwd` and the given argument, with
//! **no special handling for `.` or `..`**. That's not a missing feature:
//! real FAT32 subdirectories contain genuine `.`/`..` directory entries
//! pointing at their own and their parent's cluster (confirmed directly
//! while testing phase 3b, listing `\EFI\BOOT` - `.` and `..` showed up as
//! ordinary entries), so the kernel-side `fat32.rs::Fs::find` already
//! resolves `..` correctly just by walking it like any other path
//! component. Only the root directory has no `..` (it has no parent) -
//! `cd ..` from `/` fails with "no such directory" rather than silently
//! staying put, a minor, acceptable rough edge for this phase.
//!
//! See `docs/processes.md` for the full syscall table, and
//! `docs/shell-commands.md` for a user-facing reference of every builtin
//! command below (syntax, behavior, known limitations).

#![no_std]
#![no_main]

mod login;

use core::arch::asm;
use core::panic::PanicInfo;

const BUFFER_SIZE: usize = 128;
const CWD_SIZE: usize = 128;
const PATH_SIZE: usize = 128;
/// The bytes of a program [`spawn_path`] reads a request (`NP_READ`, fsd
/// resolving the path once each), in the heap's last 8 KiB
/// ([`spawn_read_buffer`]): five requests for `ls` (32,864 bytes) and 128
/// for a 1 MiB program, each with one more for the read of 0 that ends it.
const SPAWN_READ: usize = 8 * 1024;
// Max argv entries passed to a spawned program (`exec prog a b c ...`), the
// command's own name included. The 128-byte input line holds many more words
// than this (64 one-letter ones), so a longer command is refused with a line
// rather than run on its first sixteen words ([`split_argv`]).
const MAX_ARGS: usize = 16;

// Max stages in a pipeline (`a | b | c | ...`). Generous; the real ceiling is
// spawnable task slots (five: 5..NUM_TASKS), so a chain longer than that fails
// at spawn with "no free task slot" rather than here - see cmd_pipeline.
const MAX_STAGES: usize = 8;

// Where an unknown command is looked up as a program: a `:`-separated list of
// directories searched in order. A constant for now; Stage 3 makes it a real
// `PATH` env var. `/bin` matches the uppercase on-disk `\BIN\` case-
// insensitively (fsd's `find`), so a lowercase-typed command works.
const DEFAULT_PATH: &str = "/bin";

// The shell environment: a small fixed table of NAME=VALUE variables, held
// stack-local in `main` and threaded by `&mut` (like `cwd`), since userland
// has no static mutable state. `PATH` lives here (drives command lookup);
// `$VAR` in a line expands from here. Shell-local only - not exported into
// child programs yet (that's a later, argv-like ABI). Sizes bound by the
// 128-byte input line (`PATH` is the longest value).
const MAX_ENV_VARS: usize = 16;
const ENV_NAME_SIZE: usize = 24;
const ENV_VALUE_SIZE: usize = 128;
// Buffer for a line after `$VAR` expansion (can grow past the 128-byte input
// when a variable's value is long).
const EXPAND_SIZE: usize = 256;

struct Env {
    names: [[u8; ENV_NAME_SIZE]; MAX_ENV_VARS],
    name_lens: [usize; MAX_ENV_VARS],
    vals: [[u8; ENV_VALUE_SIZE]; MAX_ENV_VARS],
    val_lens: [usize; MAX_ENV_VARS],
    count: usize,
    /// Set by the `exit`/`logout` builtin to end the current session (the shell
    /// stays alive - `main`'s outer loop restores root and re-prompts login).
    /// Rides in `Env` because it's already threaded `&mut` through the whole
    /// dispatch path, and the shell can't use a mutable static (PIE/.bss).
    logout: bool,
    /// Whether the "environment too large to export" warning has already been
    /// given for the environment AS IT STANDS. `spawn_path` is the shared tail
    /// of every spawn, so without this the warning prints once per command and
    /// once per PIPELINE STAGE - three lines for `a | b | c`, and one per
    /// iteration of any loop. That is the shape of the `xhci::report` flood
    /// that had to be deleted for drowning the Parallels console, and it would
    /// also perturb the driven rigs, which match exact shell output. A `Cell`
    /// so `spawn_path`'s `&Env` can still record it; cleared by `set`/`unset`,
    /// so a changed environment warns again.
    warned_truncated: core::cell::Cell<bool>,
}

impl Env {
    fn new() -> Self {
        let mut e = Env {
            names: [[0; ENV_NAME_SIZE]; MAX_ENV_VARS],
            name_lens: [0; MAX_ENV_VARS],
            vals: [[0; ENV_VALUE_SIZE]; MAX_ENV_VARS],
            val_lens: [0; MAX_ENV_VARS],
            count: 0,
            logout: false,
            warned_truncated: core::cell::Cell::new(false),
        };
        e.set("PATH", DEFAULT_PATH.as_bytes());
        e
    }

    fn index_of(&self, name: &[u8]) -> Option<usize> {
        (0..self.count).find(|&i| self.names[i][..self.name_lens[i]] == *name)
    }

    fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.index_of(name).map(|i| &self.vals[i][..self.val_lens[i]])
    }

    /// Set (or replace) `name`; `false` if the name/value is too long or the
    /// table is full.
    fn set(&mut self, name: &str, value: &[u8]) -> bool {
        // The environment changed, so a previous warning no longer describes it.
        self.warned_truncated.set(false);
        let nb = name.as_bytes();
        if nb.is_empty() || nb.len() > ENV_NAME_SIZE || value.len() > ENV_VALUE_SIZE {
            return false;
        }
        let i = match self.index_of(nb) {
            Some(i) => i,
            None => {
                if self.count >= MAX_ENV_VARS {
                    return false;
                }
                self.count += 1;
                self.count - 1
            }
        };
        self.names[i][..nb.len()].copy_from_slice(nb);
        self.name_lens[i] = nb.len();
        self.vals[i][..value.len()].copy_from_slice(value);
        self.val_lens[i] = value.len();
        true
    }

    /// Remove `name` (swap-remove); `false` if it wasn't set.
    fn unset(&mut self, name: &[u8]) -> bool {
        self.warned_truncated.set(false);
        let Some(i) = self.index_of(name) else {
            return false;
        };
        let last = self.count - 1;
        if i != last {
            self.names[i] = self.names[last];
            self.name_lens[i] = self.name_lens[last];
            self.vals[i] = self.vals[last];
            self.val_lens[i] = self.val_lens[last];
        }
        self.count -= 1;
        true
    }

    /// Serialize the environment into an `ENV_STAGE` blob: `[count: u32 LE]`
    /// then, per variable, `[len: u32 LE][NAME=VALUE bytes]` - the same
    /// encoding argv uses, so the kernel and child share the decoders. Bounded
    /// by `buf`; a variable that wouldn't fit is dropped (the documented cap).
    /// Returns the blob length. This is what makes a spawned command inherit
    /// the shell's env (see `spawn_path`).
    fn serialize(&self, buf: &mut [u8]) -> usize {
        if buf.len() < 4 {
            return 0;
        }
        let mut off = 4; // reserve the count header
        let mut count = 0u32;
        for i in 0..self.count {
            let name = &self.names[i][..self.name_lens[i]];
            let val = &self.vals[i][..self.val_lens[i]];
            let entry = name.len() + 1 + val.len(); // NAME=VALUE
            if off + 4 + entry > buf.len() {
                break;
            }
            buf[off..off + 4].copy_from_slice(&(entry as u32).to_le_bytes());
            off += 4;
            buf[off..off + name.len()].copy_from_slice(name);
            off += name.len();
            buf[off] = b'=';
            off += 1;
            buf[off..off + val.len()].copy_from_slice(val);
            off += val.len();
            count += 1;
        }
        buf[0..4].copy_from_slice(&count.to_le_bytes());
        off
    }
}

/// Expand `$VAR` references in `line` into `out`, returning the expanded
/// string. A `$` followed by `[A-Za-z0-9_]+` is replaced by that variable's
/// value (nothing if unset); a `$` not followed by a name is a literal `$`.
/// Hand-rolled scalar scan - no `core::fmt`, no slice-vs-literal comparisons.
fn expand_vars<'a>(line: &str, env: &Env, out: &'a mut [u8]) -> &'a str {
    let bytes = line.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > start {
                if let Some(val) = env.get(&bytes[start..j]) {
                    for &b in val {
                        if n < out.len() {
                            out[n] = b;
                            n += 1;
                        }
                    }
                }
                i = j;
                continue;
            }
        }
        if n < out.len() {
            out[n] = bytes[i];
            n += 1;
        }
        i += 1;
    }
    core::str::from_utf8(&out[..n]).unwrap_or("")
}

/// Expand a leading `~` in each word to `$HOME`. A `~` qualifies when it starts
/// a word (line start, or after whitespace / a `|`) and is followed by `/`,
/// whitespace, `|`, or the end of the line - so `~/x` and a bare `~` expand, but
/// `foo~` (mid-word) and `~bob` (the `~user` form we don't support) stay
/// literal. `HOME` defaults to `/` if unset (the no-`/etc/passwd` root session).
/// Byte-only (PIE-safe), same shape as [`expand_vars`].
fn expand_tilde<'a>(line: &str, env: &Env, out: &'a mut [u8]) -> &'a str {
    let bytes = line.as_bytes();
    let home = env.get(b"HOME").unwrap_or(b"/");
    let mut n = 0;
    let mut i = 0;
    let mut at_word_start = true;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'~' && at_word_start {
            let boundary = matches!(
                bytes.get(i + 1),
                None | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'|')
            );
            if boundary {
                for &b in home {
                    if n < out.len() {
                        out[n] = b;
                        n += 1;
                    }
                }
                i += 1;
                at_word_start = false;
                continue;
            }
        }
        at_word_start = matches!(c, b' ' | b'\t' | b'|');
        if n < out.len() {
            out[n] = c;
            n += 1;
        }
        i += 1;
    }
    core::str::from_utf8(&out[..n]).unwrap_or("")
}

/// ASCII case-insensitive byte equality, hand-rolled (the `str`/`u8` case
/// helpers in `core` pull in code the PIE loader can't link - see
/// `programs/linker.ld` / `selftest`).
fn ci_eq(a: u8, b: u8) -> bool {
    let fold = |c: u8| if c.is_ascii_uppercase() { c + 32 } else { c };
    fold(a) == fold(b)
}

/// Case-insensitive wildcard match: `*` matches any run (including empty), `?`
/// any single byte, everything else literally. Iterative (no recursion), the
/// standard backtrack-on-`*` algorithm.
fn wildcard_match(pat: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while n < name.len() {
        if p < pat.len() && (pat[p] == b'?' || ci_eq(pat[p], name[n])) {
            p += 1;
            n += 1;
        } else if p < pat.len() && pat[p] == b'*' {
            star = Some(p);
            mark = n;
            p += 1;
        } else if let Some(sp) = star {
            // Backtrack: the `*` swallows one more byte of `name`.
            p = sp + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

/// Split a glob token's bytes into its directory prefix (up to and including the
/// last `/`, or empty) and the filename pattern (after it). Works on bytes -
/// slicing a `&str` with a runtime index pulls in `core`'s formatted
/// char-boundary panic path, which the PIE loader can't link (see `selftest`).
fn glob_split(tok: &[u8]) -> (&[u8], &[u8]) {
    let mut i = tok.len();
    while i > 0 {
        i -= 1;
        if tok[i] == b'/' {
            return (&tok[..i + 1], &tok[i + 1..]);
        }
    }
    (&tok[..0], tok)
}

/// Expand a single glob token against the filesystem, writing space-separated
/// matches (`<dir>name`) into `out`. Returns the bytes written, or 0 if nothing
/// matched (the caller then keeps the token literal, bash-style). Dotfiles are
/// matched only when the pattern itself begins with `.` (so `*` skips `.`/`..`).
fn expand_one_glob(tok: &str, cwd: &str, out: &mut [u8]) -> usize {
    let (dir_part, pat) = glob_split(tok.as_bytes());
    // The directory to list: the dir prefix (sans trailing '/') resolved
    // against cwd, or cwd itself.
    let mut dirbuf = [0u8; PATH_SIZE];
    let dir = if dir_part.is_empty() {
        cwd
    } else {
        // `/` alone stays `/`: trimmed to empty it resolved as the cwd, so
        // `echo /*` typed in /etc gave /etc's names as `/passwd`, ... (found
        // 2026-11-07 by test-mount-points, with a glob from below the root).
        let trimmed = if dir_part.len() > 1 && dir_part.last() == Some(&b'/') {
            &dir_part[..dir_part.len() - 1]
        } else {
            dir_part
        };
        let Ok(trimmed_str) = core::str::from_utf8(trimmed) else { return 0 };
        match resolve_path(cwd, trimmed_str, &mut dirbuf) {
            Some(l) => core::str::from_utf8(&dirbuf[..l]).unwrap_or(cwd),
            None => return 0,
        }
    };

    let match_dot = pat.first() == Some(&b'.');

    let mut written = 0usize;
    let mut count = 0usize;
    let r = for_each_dir_entry(dir, |line, _is_dir| {
        let skip = !match_dot && line.first() == Some(&b'.');
        if !skip && !line.is_empty() && wildcard_match(pat, line) {
            if count > 0 && written < out.len() {
                out[written] = b' ';
                written += 1;
            }
            // <dir_part><name>
            for &b in dir_part {
                if written < out.len() {
                    out[written] = b;
                    written += 1;
                }
            }
            for &b in line {
                if written < out.len() {
                    out[written] = b;
                    written += 1;
                }
            }
            count += 1;
        }
    });
    if r >= FS_ERR_MIN {
        return 0;
    }
    if count == 0 {
        0
    } else {
        written
    }
}

/// Expand filename globs (`*`, `?`) in `line` against the filesystem, producing
/// a new line in `out`. Each whitespace token containing a wildcard is replaced
/// by its (space-separated) matches; a token with no wildcard, or one that
/// matches nothing, is copied verbatim. Pipeline/redirect tokens (`|`/`>`/`>>`)
/// have no wildcards, so they pass through untouched.
fn expand_globs<'a>(line: &str, cwd: &str, out: &'a mut [u8]) -> &'a str {
    let mut len = 0usize;
    let mut first = true;
    for tok in line.split_whitespace() {
        if !first && len < out.len() {
            out[len] = b' ';
            len += 1;
        }
        first = false;
        let expanded = if tok.contains('*') || tok.contains('?') {
            expand_one_glob(tok, cwd, &mut out[len..])
        } else {
            0
        };
        if expanded > 0 {
            len += expanded;
        } else {
            // No wildcard, or no match: keep the token literal.
            for &b in tok.as_bytes() {
                if len < out.len() {
                    out[len] = b;
                    len += 1;
                }
            }
        }
    }
    core::str::from_utf8(&out[..len]).unwrap_or("")
}

/// Iterate one page of a listing (`name\n`/`name/\n` lines), calling `f` with
/// each entry's name (trailing `/` stripped) and whether it's a directory.
fn for_each_entry(data: &[u8], mut f: impl FnMut(&[u8], bool)) {
    let mut start = 0usize;
    for i in 0..=data.len() {
        if i == data.len() || data[i] == b'\n' {
            if i > start {
                let mut name = &data[start..i];
                let is_dir = name.last() == Some(&b'/');
                if is_dir {
                    name = &name[..name.len() - 1];
                }
                f(name, is_dir);
            }
            start = i + 1;
        }
    }
}

/// Whether `name` begins with `prefix`, ASCII case-insensitively.
fn starts_with_ci(name: &[u8], prefix: &[u8]) -> bool {
    if prefix.len() > name.len() {
        return false;
    }
    for k in 0..prefix.len() {
        if !ci_eq(name[k], prefix[k]) {
            return false;
        }
    }
    true
}

/// Tab completion: complete the last word of the input line as a filename,
/// against the filesystem. A single match replaces the typed prefix with the
/// full name (filesystem case) plus `/` (directory) or a space (file); several
/// matches extend to their common prefix, and if that adds nothing, list them
/// and redraw. No match does nothing. Byte-based throughout (a `&str` runtime
/// slice pulls in `core`'s unlinkable formatted panic path - see `glob_split`).
fn complete_word(buf: &mut [u8; BUFFER_SIZE], len: &mut usize, cwd: &[u8; CWD_SIZE], cwd_len: usize) {
    // The word being completed: from the last space to the cursor.
    let mut ws = *len;
    while ws > 0 && buf[ws - 1] != b' ' {
        ws -= 1;
    }
    let mut word = [0u8; PATH_SIZE];
    let wn = (*len - ws).min(word.len());
    word[..wn].copy_from_slice(&buf[ws..ws + wn]);
    let (dir_part, prefix) = glob_split(&word[..wn]);

    // The directory to list, built into `dirbuf`.
    let mut dirbuf = [0u8; PATH_SIZE];
    let dir_len = if dir_part.is_empty() {
        let c = cwd_str(cwd, cwd_len).as_bytes();
        let n = c.len().min(dirbuf.len());
        dirbuf[..n].copy_from_slice(&c[..n]);
        n
    } else {
        let trimmed = if dir_part.last() == Some(&b'/') {
            &dir_part[..dir_part.len() - 1]
        } else {
            dir_part
        };
        let Ok(ts) = core::str::from_utf8(trimmed) else { return };
        match resolve_path(cwd_str(cwd, cwd_len), ts, &mut dirbuf) {
            Some(l) => l,
            None => return,
        }
    };
    let Ok(dir) = core::str::from_utf8(&dirbuf[..dir_len]) else { return };

    let match_dot = prefix.first() == Some(&b'.');

    // One pass over the listing, page after page: longest common prefix of
    // all matches, the count, and (for a lone match) whether it's a
    // directory.
    let mut lcp = [0u8; PATH_SIZE];
    let mut lcp_len = 0usize;
    let mut count = 0usize;
    let mut only_is_dir = false;
    let r = for_each_dir_entry(dir, |name, is_dir| {
        if name.is_empty() || (!match_dot && name.first() == Some(&b'.')) || !starts_with_ci(name, prefix) {
            return;
        }
        if count == 0 {
            let n = name.len().min(lcp.len());
            lcp[..n].copy_from_slice(&name[..n]);
            lcp_len = n;
            only_is_dir = is_dir;
        } else {
            let mut k = 0;
            while k < lcp_len && k < name.len() && ci_eq(lcp[k], name[k]) {
                k += 1;
            }
            lcp_len = k;
        }
        count += 1;
    });
    if r >= FS_ERR_MIN || count == 0 {
        return;
    }

    // Replace the typed prefix with the resolved-case completion (lcp), so
    // casing is consistent. Erase the prefix from display + buffer, retype lcp.
    for _ in 0..prefix.len() {
        if *len > ws {
            putc(BACKSPACE);
            putc(b' ');
            putc(BACKSPACE);
            *len -= 1;
        }
    }
    for &b in &lcp[..lcp_len] {
        if *len < BUFFER_SIZE {
            buf[*len] = b;
            *len += 1;
            putc(b);
        }
    }
    if count == 1 {
        let sep = if only_is_dir { b'/' } else { b' ' };
        if *len < BUFFER_SIZE {
            buf[*len] = sep;
            *len += 1;
            putc(sep);
        }
    } else if lcp_len == prefix.len() {
        // Ambiguous, no further common prefix: list the matches (the
        // directory read again, page by page), then redraw.
        putc(CR);
        putc(LF);
        for_each_dir_entry(dir, |name, is_dir| {
            if name.is_empty() || (!match_dot && name.first() == Some(&b'.')) || !starts_with_ci(name, prefix) {
                return;
            }
            for &b in name {
                putc(b);
            }
            if is_dir {
                putc(b'/');
            }
            putc(b' ');
        });
        putc(CR);
        putc(LF);
        print_prompt();
        for &b in &buf[..*len] {
            putc(b);
        }
    }
}
// (`LIST_BUFFER_SIZE` used to live here for the built-in `ls`'s listing
// buffer; `ls` is a /bin program now, so its listing buffer lives in the
// `ls` crate over `ulib`.)
// The redirect/pipe capture buffer used to be a fixed stack array
// (`CAPTURE_SIZE`, 1024 bytes); it's the program's heap region now
// (`get_heap` / `Output::Capture`), so a large capture like
// `cat big > file` fits and is written to disk in `SAFECOPY_MAX` chunks
// (`write_all`) rather than refused. Output larger than the heap still
// refuses-not-truncates.

const BACKSPACE: u8 = 0x08;
const DEL: u8 = 0x7f;
const TAB: u8 = 0x09;
const CR: u8 = b'\r';
const LF: u8 = b'\n';

/// The glob-expanded command line buffer (a `*`/`?` can expand to many
/// filenames). Larger than `EXPAND_SIZE` for that reason; an expansion that
/// overflows is truncated.
const GLOB_LINE_SIZE: usize = 1024;

/// `cd`'s window for the first page of the directory it checks. Globs and
/// tab completion page through [`ninep_abi::READDIR_PAGE`] instead
/// ([`for_each_dir_entry`]).
const LIST_SIZE: usize = 512;

// Syscall numbers and sentinel values come from the shared `syscall-abi`
// crate now, not hand-duplicated local consts - see its doc comment and
// `kernel/src/syscall.rs`'s dispatch table, the other side of this ABI.
use syscall_abi::{FS_ERR_MIN, FS_ERR_NOT_FOUND, MOUNT_ALREADY, MOUNT_NO_DEVICE, NO_FS, RECV_INTERRUPTED, TASK_KILLED_STATUS, TASK_STATE_BLOCKED, TASK_STATE_INVALID, TASK_STATE_RUNNABLE, TASK_STATE_UNUSED, TASK_STATE_ZOMBIE, WAIT_INTERRUPTED};

/// Placed first in `.text` by `linker.ld` (`KEEP(*(.text.start))`) so it
/// lands at file/VA offset 0 - `tasks.rs` sets a loaded program's
/// `elr_el1` to exactly the load base, no symbol table involved.
#[no_mangle]
#[link_section = ".text.start"]
pub extern "C" fn _start() -> ! {
    main()
}

fn main() -> ! {
    for &b in b"Ouroboros userland shell\r\n" {
        putc(b);
    }

    let mut buf = [0u8; BUFFER_SIZE];
    let mut cwd = [0u8; CWD_SIZE];
    // `sh -l`: started already logged in, by a server that authenticated the
    // user and spawned this shell as them (sshd, SSH step 7f, decision T6 of
    // docs/roadmap/roadmap-terminals.md). Never the boot shell, task 0, which
    // always runs the login gate: it is the console's.
    let logged_in = syscall(syscall_abi::SELF, 0) != 0 && has_arg(b"-l");

    // The outer session loop: authenticate, run one interactive session as that
    // user, and on logout restore root and loop back to the login prompt. The
    // shell stays task 0 throughout (the saved-uid model - see login.rs and the
    // kernel's SET_ID); each session gets a fresh Env + home cwd so nothing
    // leaks between users.
    loop {
        // Gate the session on login: prompts until a valid user (or auto-roots
        // if there's no /etc/passwd) and SET_IDs this task down to that user.
        let session = if logged_in { spawned_session(&mut cwd) } else { login::login(&mut cwd) };
        let mut cwd_len = session.cwd_len;
        let mut env = Env::new();
        // Export HOME = the login home dir, so `~` expands and children see it.
        env.set("HOME", &cwd[..cwd_len]);
        let mut len = 0usize;
        let mut keys = keyseq::KeySeq::new();

        print_prompt();
        while !env.logout {
            // Genuinely blocks (READ_CHAR suspends this task at the scheduler
            // level until a byte is available) rather than busy-polling; never
            // `wfe` (a confirmed real-Parallels EL0 hang - see tasks.rs).
            let keyseq::Fed::Byte(byte) = keys.feed(read_char()) else {
                continue; // part of an arrow or function key's sequence
            };
            on_byte(byte, &mut buf, &mut len, &mut cwd, &mut cwd_len, &mut env);
        }

        // A shell started logged in has no login to return to: its session
        // ends with it, and so does the terminal it is the root of.
        if logged_in {
            print_line("logout");
            syscall(syscall_abi::EXIT, 0);
        }
        // Logout: restore root (the kernel allows a non-root task to SET_ID back
        // to its saved identity), so the next login prompt runs privileged.
        // The 0/0 group arguments also CLEAR the old session's memberships - an
        // identity change carries no stale list by default. That matters here
        // because the shell never dies, so nothing else would clear them before
        // the next user logs in.
        syscall4(syscall_abi::SET_ID, 0, 0, 0, 0);
        // The session's cluster key goes with it (docs/roadmap/roadmap-user-keys.md,
        // Decision 4). By TASK, never by handle: this runs as root, which passes
        // a handle drop's owner check, so a stale handle would drop another
        // login's key (see drop_my_keys). The next prompt repeats it anyway.
        login::drop_my_keys();
        print_line("logout");
    }
}

/// Whether this shell was spawned with `arg` among its arguments.
fn has_arg(arg: &[u8]) -> bool {
    let argc = syscall(syscall_abi::GET_ARGC, 0);
    let mut word = [0u8; 16];
    (1..argc).any(|i| {
        let n = syscall4(syscall_abi::GET_ARG, i, word.as_mut_ptr() as u64, word.len() as u64, 0);
        n as usize == arg.len() && word[..arg.len()] == *arg
    })
}

/// The session of a shell started logged in (`sh -l`): this task already
/// runs as the user, and its home is the working directory it was spawned
/// in, which the spawner set to it.
fn spawned_session(cwd: &mut [u8; CWD_SIZE]) -> login::Session {
    let n = syscall4(syscall_abi::GET_CWD, cwd.as_mut_ptr() as u64, cwd.len() as u64, 0, 0) as usize;
    if n == 0 || n > cwd.len() {
        cwd[0] = b'/';
        return login::Session { cwd_len: 1 };
    }
    login::Session { cwd_len: n }
}

fn print_prompt() {
    // Root's prompt is '#', a normal user's '$' - the conventional Unix signal
    // of privilege, and the most visible sign of the identity primitive. The
    // boot shell starts as root, so the default prompt is '#' until a `su`.
    putc(if shell_uid() == 0 { b'#' } else { b'$' });
    putc(b' ');
}

/// Same shape as the kernel's old `shell.rs::on_byte`: CR/LF submits the
/// line (parsed and dispatched via [`run_line`], then a fresh prompt),
/// backspace/DEL erases via the standard destructive-backspace sequence,
/// anything else is appended and echoed immediately.
fn on_byte(byte: u8, buf: &mut [u8; BUFFER_SIZE], len: &mut usize, cwd: &mut [u8; CWD_SIZE], cwd_len: &mut usize, env: &mut Env) {
    match byte {
        CR | LF => {
            putc(CR);
            putc(LF);
            // buf[..*len] is whatever bytes read_char returned,
            // completely unfiltered (see the `byte` arm below) - not
            // guaranteed valid UTF-8 (e.g. a pasted multi-byte sequence
            // split across separate reads, or a stray high byte), so this
            // has to be checked, not assumed.
            match core::str::from_utf8(&buf[..*len]) {
                Ok(line) => run_line(line, cwd, cwd_len, env),
                Err(_) => print_line("input wasn't valid UTF-8"),
            }
            *len = 0;
            // On logout, don't reprint a prompt - main's session loop is about
            // to break and re-run login.
            if !env.logout {
                print_prompt();
            }
        }
        BACKSPACE | DEL => {
            if *len > 0 {
                *len -= 1;
                putc(BACKSPACE);
                putc(b' ');
                putc(BACKSPACE);
            }
        }
        TAB => {
            // Filename completion of the last word (see `complete_word`).
            complete_word(buf, len, cwd, *cwd_len);
        }
        byte => {
            // Unhandled C0 control bytes (anything below space that
            // isn't the CR/LF/backspace cases above) are ignored rather
            // than appended - they'd sit invisibly in the buffer and
            // corrupt the eventual command. The case that made this
            // real: a Ctrl+C typed while *this* shell owns the keyboard
            // arrives here as an ordinary 0x03 (the kernel only
            // intercepts it to reclaim the keyboard from a
            // *foregrounded* task - see `cmd_fg`), and should be a
            // clean no-op, not a hidden byte.
            if byte < 0x20 {
                return;
            }
            if *len < BUFFER_SIZE {
                buf[*len] = byte;
                *len += 1;
                putc(byte);
            }
            // Buffer full: silently drop further bytes, same as before.
        }
    }
}

/// Entry point for a submitted line: peels off a trailing `> file` /
/// `>> file` redirect if one is present (see [`parse_redirect`]), sets up
/// the matching [`Output`] sink, dispatches the rest of the line via
/// [`dispatch_line`], then - for a redirect - writes the captured output
/// to the target file ([`finish_redirect`]).
/// This program's heap region as a mutable byte slice (see the `heap_info`
/// syscall): a raw buffer of the size `HEAP_INFO` reports, which the shell
/// uses to hold a redirect/pipe capture far larger than its stack (the
/// loader's `STACK_PAGES`; `heap_info` reports both extents). Not an
/// allocator - just this program's own EL0-accessible heap area.
///
/// # Safety contract
/// Returns a `&'static mut` over a fixed region, so the caller must not
/// keep two of these alive at once (they'd alias). The shell only ever
/// captures one command at a time (a redirect *or* a pipeline, never
/// nested), so each call's slice is used and dropped within one command -
/// no aliasing in practice, the same single-address-space discipline the
/// shell already uses for its syscall buffers.
///
/// The last [`SPAWN_READ`] bytes are not in it: they are [`spawn_read_buffer`]'s,
/// split here once so the two can never overlap, since a pipeline stage is
/// spawned while the capture of the stage before it is live.
fn get_heap() -> &'static mut [u8] {
    let (base, capture, _) = heap_split();
    if base == 0 || capture == 0 {
        return &mut [];
    }
    unsafe { core::slice::from_raw_parts_mut(base as *mut u8, capture) }
}

/// [`spawn_path`]'s read buffer: the last [`SPAWN_READ`] bytes of the heap,
/// past every capture ([`get_heap`]), or `None` with no heap that large. Not
/// the stack: 8 KiB there is a frame past the single guard page, which with
/// no stack probes can step over it into the top of the heap, the capture,
/// without a fault (an 8 KiB buffer on `netd`'s stack faulted it at boot,
/// 2026-10-17). One spawn runs at a time, so one buffer is enough.
fn spawn_read_buffer() -> Option<&'static mut [u8]> {
    let (base, capture, size) = heap_split();
    if base == 0 || size - capture != SPAWN_READ {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts_mut((base as usize + capture) as *mut u8, SPAWN_READ) })
}

/// The heap's base, the bytes the capture may use, and its whole size: the
/// one place the split between [`get_heap`] and [`spawn_read_buffer`] is
/// made. A heap no larger than [`SPAWN_READ`] is all capture.
fn heap_split() -> (u64, usize, usize) {
    let base = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_BASE);
    let size = syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_SIZE) as usize;
    let capture = if size > SPAWN_READ { size - SPAWN_READ } else { size };
    (base, capture, size)
}

fn run_line(line: &str, cwd: &mut [u8; CWD_SIZE], cwd_len: &mut usize, env: &mut Env) {
    // Expand `$VAR` references first, using the current environment. The
    // expanded text lives in `ebuf` (a local) for the rest of this call; env
    // is only read here, so it's free to be borrowed mutably below.
    let mut ebuf = [0u8; EXPAND_SIZE];
    let line = expand_vars(line, env, &mut ebuf);

    // Expand a leading `~` in each word to $HOME (login sets HOME to the user's
    // home dir). After $VAR so `~$X` composes; before globbing so `~/dir/*`
    // globs against the expanded path.
    let mut tbuf = [0u8; EXPAND_SIZE];
    let line = expand_tilde(line, env, &mut tbuf);

    // Filename globbing: expand `*`/`?` tokens against the filesystem (only if
    // the line has a wildcard at all - most don't, so skip the fs work). The
    // expanded line lives in `gbuf` for the rest of the call.
    let mut gbuf = [0u8; GLOB_LINE_SIZE];
    let line = if line.contains('*') || line.contains('?') {
        expand_globs(line, cwd_str(cwd, *cwd_len), &mut gbuf)
    } else {
        line
    };

    // Parse a trailing `> file` / `>> file` redirect *first*, so it composes
    // with a pipeline: in `a | b > file` the redirect belongs to the whole
    // line and applies to the last stage's output. `parse_redirect` splits at
    // the (single, trailing) redirect operator, leaving any `|` in `cmd`.
    let (cmd, redirect) = match parse_redirect(line) {
        RedirectParse::Malformed(msg) => {
            print_line(msg);
            return;
        }
        RedirectParse::NoRedirect => (line, None),
        RedirectParse::Redirect { cmd, target, append } => (cmd, Some((target, append))),
    };

    // A standalone `|` token in the command part makes it a pipeline: N stages,
    // the first optionally a builtin (captured and streamed), every later stage
    // a program reading its predecessor's output. The (optional) redirect
    // applies to the last stage - its output is captured and written to the
    // file instead of going to the console (see cmd_pipeline).
    if cmd.split_whitespace().any(|t| t == "|") {
        let mut stages: [&str; MAX_STAGES] = [""; MAX_STAGES];
        match split_pipeline(cmd, &mut stages) {
            Ok(n) => cmd_pipeline(&stages[..n], cwd, cwd_len, env, redirect),
            Err(msg) => print_line(msg),
        }
        return;
    }

    // A single command, with or without a redirect.
    match redirect {
        None => {
            let mut out = Output::Console;
            dispatch_line(cmd, cwd, cwd_len, env, &mut out);
        }
        Some((target, append)) => {
            let capture = get_heap();
            let mut out = Output::Capture { buf: capture, len: 0, overflowed: false };
            dispatch_line(cmd, cwd, cwd_len, env, &mut out);
            let (buf, len, overflowed) = match out {
                Output::Capture { buf, len, overflowed } => (buf, len, overflowed),
                // Never constructed on this path; written out rather than
                // `unreachable!()` so a logic error here degrades to a
                // silently-skipped write, not a panic-handler hang.
                Output::Console => return,
            };
            finish_redirect(&buf[..len], overflowed, target, append, cwd, *cwd_len);
        }
    }
}

/// Split `line` into its `|`-separated stages (trimmed), filling `stages` and
/// returning the count. Each `|` must be its own whitespace token (same
/// no-quoting rule as `parse_redirect`); an empty stage or overflowing
/// `stages` is an error. Only called when a `|` token is present, so the count
/// is always >= 2.
fn split_pipeline<'a>(line: &'a str, stages: &mut [&'a str]) -> Result<usize, &'static str> {
    let base = line.as_ptr() as usize;
    let mut count = 0;
    let mut seg_start = 0usize;
    for token in line.split_whitespace() {
        if token == "|" {
            let tok_off = token.as_ptr() as usize - base;
            let seg = line.get(seg_start..tok_off).unwrap_or("").trim();
            if seg.is_empty() {
                return Err("pipe: empty pipeline stage (a `|` with no command beside it)");
            }
            if count >= stages.len() {
                return Err("pipe: too many pipeline stages");
            }
            stages[count] = seg;
            count += 1;
            seg_start = tok_off + 1;
        }
    }
    let seg = line.get(seg_start..).unwrap_or("").trim();
    if seg.is_empty() {
        return Err("pipe: missing command after |");
    }
    if count >= stages.len() {
        return Err("pipe: too many pipeline stages");
    }
    stages[count] = seg;
    Ok(count + 1)
}

/// Whether `cmd` is a shell builtin (so a pipeline's first stage can be one,
/// captured and streamed - a later stage can't, it must be a program that
/// reads its stdin). The list mirrors `dispatch_line`'s arms.
fn is_builtin(cmd: &str) -> bool {
    matches!(
        cmd,
        "help" | "cd" | "bind" | "mount" | "unmount" | "erase" | "partition" | "format"
            | "exec" | "exit" | "logout" | "shutdown" | "poweroff" | "halt" | "ps" | "kill"
            | "fg" | "wait" | "env" | "set" | "unset" | "cpu" | "su"
    )
}

/// Resolve a pipeline stage's command to a program path `spawn_path` can load:
/// a `/`- or `.`-containing token is used as-is (spawn_path resolves it against
/// the cwd), a bare name is looked up on `$PATH` (the `run_path_command` probe).
/// Returns the path written into `buf`, or `None` (not a program - a builtin,
/// a typo, or no filesystem this boot).
fn resolve_command<'a>(cmd: &str, env: &Env, buf: &'a mut [u8; PATH_SIZE]) -> Option<&'a str> {
    if cmd.as_bytes().first() == Some(&b'/') || cmd.as_bytes().contains(&b'/') {
        let b = cmd.as_bytes();
        if b.is_empty() || b.len() > buf.len() {
            return None;
        }
        buf[..b.len()].copy_from_slice(b);
        return core::str::from_utf8(&buf[..b.len()]).ok();
    }
    let path = env
        .get(b"PATH")
        .and_then(|v| core::str::from_utf8(v).ok())
        .unwrap_or(DEFAULT_PATH);
    for dir in path.split(':') {
        let mut c = 0;
        for &x in dir.as_bytes() {
            if c < buf.len() {
                buf[c] = x;
                c += 1;
            }
        }
        if (c == 0 || buf[c - 1] != b'/') && c < buf.len() {
            buf[c] = b'/';
            c += 1;
        }
        for &x in cmd.as_bytes() {
            if c < buf.len() {
                buf[c] = x;
                c += 1;
            }
        }
        let Ok(cand) = core::str::from_utf8(&buf[..c]) else {
            continue;
        };
        let mut probe = [0u8; 1];
        let r = fs_read_file(cand, &mut probe);
        if r == NO_FS {
            return None; // no filesystem this boot - nothing to find
        }
        if r < FS_ERR_MIN {
            return core::str::from_utf8(&buf[..c]).ok();
        }
    }
    None
}

/// Why [`split_argv`] refused a command. The caller refuses the command
/// whole, because running it on part of its words acts on a command nobody
/// typed (an `rm` of twenty files removing fifteen and saying nothing).
enum ArgvRefusal {
    /// More than [`MAX_ARGS`] words.
    TooMany,
    /// More bytes than the kernel's argv store holds (`ARGV_MAX`), as
    /// [`stage_argv`] encodes them. A typed line cannot reach it, but a glob
    /// can: the expanded line is up to `GLOB_LINE_SIZE` (1024) bytes.
    TooLong,
}

impl ArgvRefusal {
    fn print(&self, cmd: &str) {
        print_str(cmd);
        match self {
            ArgvRefusal::TooMany => {
                print_str(": too many words (at most ");
                print_u64(MAX_ARGS as u64);
                print_line(", the command's name included); nothing was run");
            }
            ArgvRefusal::TooLong => {
                print_str(": arguments too long (at most ");
                print_u64(syscall_abi::ARGV_MAX);
                print_line(" bytes staged, the command's name included); nothing was run");
            }
        }
    }
}

/// The bytes [`stage_argv`]'s blob spends: a 4-byte count, then a 4-byte
/// length before each word. One definition, so the refusal in [`split_argv`]
/// and the bound in [`stage_argv`] cannot disagree on where the limit is.
const ARGV_COUNT_BYTES: usize = 4;
fn argv_word_bytes(w: &str) -> usize {
    4 + w.len()
}

/// Split `words` into `buf` as argv, or say why the command is refused
/// ([`ArgvRefusal`]). Every place the shell builds an argv goes through here.
fn split_argv<'a>(words: impl Iterator<Item = &'a str>, buf: &mut [&'a str; MAX_ARGS]) -> Result<usize, ArgvRefusal> {
    let mut n = 0;
    let mut bytes = ARGV_COUNT_BYTES;
    for w in words {
        if n == MAX_ARGS {
            return Err(ArgvRefusal::TooMany);
        }
        bytes += argv_word_bytes(w);
        if bytes > syscall_abi::ARGV_MAX as usize {
            return Err(ArgvRefusal::TooLong);
        }
        buf[n] = w;
        n += 1;
    }
    Ok(n)
}

/// Spawn one program pipeline stage: tokenize `stage` into argv, resolve
/// `argv[0]` to a program path, and `spawn_path` it with `stdout_target`.
/// `Err(0)` = not a program / path too long; any other `Err` is a real spawn
/// status ([`NO_FS`] or an `FS_ERR_*`/`SPAWN_ERR_*` code).
fn spawn_stage(stage: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, env: &Env, stdout_target: u64) -> Result<u64, u64> {
    let mut argv_buf: [&str; MAX_ARGS] = [""; MAX_ARGS];
    // A refused argv is refused by the pipeline before any stage is spawned
    // (run_head_pipeline), so this `Err` is not reached from there.
    let Ok(n) = split_argv(stage.split_whitespace(), &mut argv_buf) else {
        return Err(0);
    };
    if n == 0 {
        return Err(0);
    }
    let mut path_buf = [0u8; PATH_SIZE];
    let Some(path) = resolve_command(argv_buf[0], env, &mut path_buf) else {
        return Err(0);
    };
    // `path` borrows `path_buf`; copy it out so spawn_path can take it while
    // argv (which borrows `stage`, a different buffer) stays valid.
    let mut owned = [0u8; PATH_SIZE];
    let plen = path.len();
    owned[..plen].copy_from_slice(path.as_bytes());
    let Ok(path) = core::str::from_utf8(&owned[..plen]) else {
        return Err(0);
    };
    spawn_path(path, &argv_buf[..n], cwd, cwd_len, env, stdout_target)
}

/// Where a pipeline segment's final output goes ([`run_head_pipeline`]).
enum PipeSink<'a> {
    /// The last stage writes to the console (an interactive last stage is
    /// foregrounded so it can read the keyboard).
    Console,
    /// The last stage's output is captured and written to `(path, append)`.
    Redirect(&'a str, bool),
    /// The last stage's output is drained and discarded - the program stages
    /// that sit *before* a non-first builtin, which ignores their bytes but
    /// must still run (for side effects), send here.
    Drain,
}

/// Run an N-stage pipeline (`a | b | c`, N >= 2), routing the last stage's
/// output per `redirect` (a trailing `> file`/`>> file`, else the console).
///
/// **Builtins in a pipeline.** A builtin runs *in the shell*, not as a task,
/// and no builtin reads stdin - so a builtin can only ever be a pipeline's
/// *source*, never a stream transformer. This function therefore allows a
/// single builtin **anywhere** in the pipeline: the stages *before* it are run
/// as a program pipeline whose output is drained and discarded (they run for
/// side effects; the builtin ignores their bytes), and the builtin then becomes
/// the effective source feeding the program stages *after* it. So `ps | grep x`
/// (builtin first), `cat f | ps` (builtin last), and `foo | ps | grep x`
/// (builtin in the middle - `foo` drained, `ps` feeds `grep`) all work. Two or
/// more builtins are refused: only one thing in a pipeline can be the source.
/// The heavy lifting is in [`run_head_pipeline`]; this classifies the stages
/// and splits the pipeline at the (single) builtin.
fn cmd_pipeline(
    stages: &[&str],
    cwd: &mut [u8; CWD_SIZE],
    cwd_len: &mut usize,
    env: &mut Env,
    redirect: Option<(&str, bool)>,
) {
    // Classify: locate the builtin(s). A stage that resolves to a program is a
    // program; one that doesn't must be a builtin (else it's unknown).
    let mut last_builtin: Option<usize> = None;
    let mut builtin_count = 0usize;
    for (i, stage) in stages.iter().enumerate() {
        let cmd = stage.split_whitespace().next().unwrap_or("");
        let mut buf = [0u8; PATH_SIZE];
        if resolve_command(cmd, env, &mut buf).is_none() {
            if !is_builtin(cmd) {
                print_str("unknown command: ");
                print_line(cmd);
                return;
            }
            last_builtin = Some(i);
            builtin_count += 1;
        }
    }

    let sink = match redirect {
        Some((target, append)) => PipeSink::Redirect(target, append),
        None => PipeSink::Console,
    };

    match last_builtin {
        // All programs, or a builtin head (stage 0): one straight segment.
        None | Some(0) => run_head_pipeline(stages, cwd, cwd_len, env, sink),
        // A builtin at a later position: everything before it must be programs
        // (a second builtin can't be the pipeline's source too).
        Some(k) => {
            if builtin_count > 1 {
                print_line(
                    "pipe: only one builtin per pipeline (a builtin can't transform piped input)",
                );
                return;
            }
            // Run the upstream programs for their side effects, discarding
            // their output (the builtin ignores it), then run the builtin as
            // the source of the remaining stages.
            run_head_pipeline(&stages[..k], cwd, cwd_len, env, PipeSink::Drain);
            run_head_pipeline(&stages[k..], cwd, cwd_len, env, sink);
        }
    }
}

/// Run one pipeline segment whose first stage may be a builtin (captured and
/// streamed) or a program, with the final output sent per `sink`. The core the
/// `cmd_pipeline` classifier calls: for the whole pipeline when the only
/// builtin is at the head (or there's none), and twice when a later builtin
/// splits it (the drained upstream, then the builtin-headed remainder).
///
/// Program stages are spawned right-to-left so each producer has a live
/// consumer to point its stdout at; `SPAWN` itself grants each producer the
/// right to send to that consumer (a spawnable slot's static mask reaches the
/// console and the shell, but not a sibling), so no stage ever runs without
/// it. The shell waits on (and reaps) every program stage.
fn run_head_pipeline(
    stages: &[&str],
    cwd: &mut [u8; CWD_SIZE],
    cwd_len: &mut usize,
    env: &mut Env,
    sink: PipeSink,
) {
    let head_cmd = stages[0].split_whitespace().next().unwrap_or("");
    let mut head_buf = [0u8; PATH_SIZE];
    let builtin_head = resolve_command(head_cmd, env, &mut head_buf).is_none();

    // A lone builtin (no program stages after it): just run it, sending its
    // output where the sink says. This is the terminating-builtin case
    // (`… | ps`, `cat f | ps > out`).
    if builtin_head && stages.len() == 1 {
        match sink {
            PipeSink::Console => {
                let mut out = Output::Console;
                dispatch_line(stages[0], cwd, cwd_len, env, &mut out);
            }
            PipeSink::Redirect(target, append) => {
                let capture = get_heap();
                let mut out = Output::Capture { buf: capture, len: 0, overflowed: false };
                dispatch_line(stages[0], cwd, cwd_len, env, &mut out);
                if let Output::Capture { buf, len, overflowed } = out {
                    finish_redirect(&buf[..len], overflowed, target, append, cwd, *cwd_len);
                }
            }
            PipeSink::Drain => {
                // Run for side effects; its output is captured and discarded.
                let capture = get_heap();
                let mut out = Output::Capture { buf: capture, len: 0, overflowed: false };
                dispatch_line(stages[0], cwd, cwd_len, env, &mut out);
            }
        }
        return;
    }

    let prog_stages: &[&str] = if builtin_head { &stages[1..] } else { stages };

    // A stage whose argv is refused refuses the whole pipeline before
    // anything is spawned, so no stage runs with its input or output half
    // connected.
    let mut probe: [&str; MAX_ARGS] = [""; MAX_ARGS];
    for stage in prog_stages {
        if let Err(why) = split_argv(stage.split_whitespace(), &mut probe) {
            why.print(stage.split_whitespace().next().unwrap_or("pipe"));
            return;
        }
    }

    // The last stage writes to the console, or - for Redirect/Drain - back to
    // the shell so its output can be captured (then written to a file, or
    // discarded).
    let last_target = match sink {
        PipeSink::Console => syscall_abi::CON_TASK,
        PipeSink::Redirect(..) | PipeSink::Drain => self_task(),
    };
    let mut slots = [0u64; MAX_STAGES];
    let mut next_target = last_target;
    for i in (0..prog_stages.len()).rev() {
        match spawn_stage(prog_stages[i], cwd, *cwd_len, env, next_target) {
            Ok(slot) => {
                // `spawn_path` has already delegated `TO_NET`, and SPAWN
                // granted this stage's producer->consumer link. Both survive
                // only because `tasks.rs::DELEGATED_SEND` is a SET - as one
                // slot, whichever grant landed second silently revoked the
                // first.
                slots[i] = slot;
                next_target = slot;
            }
            Err(code) if code == syscall_abi::TASK_ERR_NO_SUCH_TASK && i + 1 < prog_stages.len() => {
                // SPAWN found this stage's consumer, a later stage, already
                // gone: usually a stage that rejected its own arguments (a
                // bad `grep` pattern, an unknown flag), printed its reason
                // and exited, so say nothing more; tear down, and let a stage
                // that ended on its own say how (`end_pipeline`). The shell's
                // DELEGATE answered this until SPAWN granted the link, with
                // the same limit: a consumer that exited 0 without reading
                // (`cp a b | echo hi`) also ends its producers, which then
                // never run, silently (ROADMAP.md's follow-up on a
                // pipeline's lifetime).
                end_pipeline(&prog_stages[i + 1..], &slots[i + 1..prog_stages.len()]);
                return;
            }
            Err(code) => {
                for s in &slots[i + 1..prog_stages.len()] {
                    kill_and_reap(*s);
                }
                let cmd = prog_stages[i].split_whitespace().next().unwrap_or("");
                match code {
                    syscall_abi::MSG_ERR_DENIED => print_fs_error("pipe: could not authorize the stream", code),
                    0 => {
                        print_str("pipe: ");
                        print_str(cmd);
                        print_line(": not found (a pipeline stage must be a program)");
                    }
                    NO_FS => print_no_fs(),
                    _ => print_fs_error("pipe", code),
                }
                return;
            }
        }
    }

    // Each producer->consumer link was authorized by its SPAWN: the kernel
    // grants a child the right to send to the stdout target it is spawned
    // with, or refuses the spawn (handled above: a consumer already gone, or
    // a link it may not grant), so no stage runs before it may write (a
    // DELEGATE here, after every stage was spawned, lost a stage's first
    // lines when spawning the rest took longer than `ulib::pipe_out` retried
    // a refusal). A stage that exits early sends its end-of-stream from
    // `ulib::exit`, so its consumer is not left waiting.

    // A builtin head: capture its output and stream it to the first program
    // stage (the shell is the byte path only for this one hop). A program head
    // streams itself, directly to stage 2 via its delegated stdout.
    if builtin_head {
        let capture = get_heap();
        let mut out = Output::Capture { buf: capture, len: 0, overflowed: false };
        dispatch_line(stages[0], cwd, cwd_len, env, &mut out);
        let (buf, len, overflowed) = match out {
            Output::Capture { buf, len, overflowed } => (buf, len, overflowed),
            Output::Console => {
                for s in &slots[..prog_stages.len()] {
                    kill_and_reap(*s);
                }
                return;
            }
        };
        if overflowed {
            print_line("pipe: left command's output exceeds the capture buffer - nothing was piped");
            for s in &slots[..prog_stages.len()] {
                kill_and_reap(*s);
            }
            return;
        }
        let mut sent = 0usize;
        loop {
            let chunk_len = (len - sent).min(syscall_abi::MSG_MAX_LEN as usize);
            if !pipe_send(slots[0], unsafe { buf.as_ptr().add(sent) }, chunk_len as u64) {
                for s in &slots[..prog_stages.len()] {
                    kill_and_reap(*s);
                }
                return;
            }
            if chunk_len == 0 {
                break; // the empty message was the end-of-stream marker
            }
            sent += chunk_len;
        }
    }

    let last = prog_stages.len() - 1;

    match sink {
        // Console: the last stage writes straight to the screen - hand it the
        // keyboard (an interactive last stage, e.g. `ls -l | more`) and reap
        // every stage in order.
        PipeSink::Console => {
            syscall4(syscall_abi::FG, slots[last], 1, 0, 0); // foreground command
            for i in 0..prog_stages.len() {
                let cmd = prog_stages[i].split_whitespace().next().unwrap_or("stage");
                wait_pipe_stage(cmd, slots[i]);
            }
        }
        // Drain: the last stage streamed to the shell; discard it (no size cap,
        // no message - these programs run only for side effects), then reap all.
        PipeSink::Drain => {
            drain_program_output(slots[last]);
            for i in 0..last {
                let cmd = prog_stages[i].split_whitespace().next().unwrap_or("stage");
                wait_pipe_stage(cmd, slots[i]);
            }
        }
        // Redirect: the last stage streamed to the shell; capture it and write
        // it to the file (the same path a single `cmd > file` uses). No `FG`:
        // the output goes to a file, not the screen.
        PipeSink::Redirect(target, append) => {
            let capture = get_heap();
            let mut out = Output::Capture { buf: capture, len: 0, overflowed: false };
            capture_program_output(slots[last], &mut out);
            if matches!(out, Output::Capture { overflowed: true, .. }) {
                // The last stage is already reaped on both routes out of
                // `capture_program_output` (its abandon path `kill_and_reap`s,
                // its normal path `WAIT`s), so there is nothing to collect here
                // - this used to carry an explicit `WAIT` for it, and the
                // comment saying the capture "didn't reap it" stopped being
                // true when the abandon path started reaping.
                //
                // The producers are likely still blocked feeding a consumer
                // that is now gone, so kill them. Deliberately a bare `KILL`
                // and NOT `kill_and_reap`, but NOT for the reason first written
                // here - that reason was backwards. A *successful* `KILL` frees
                // the slot to `Unused` outright, so the `wait_pipe_stage` loop
                // below gets `TASK_ERR_NO_SUCH_TASK` (which is above
                // `FS_ERR_MIN`) and prints "did not exit cleanly" either way.
                //
                // What the bare `KILL` actually buys is the *other* case, and
                // it is the common one: a producer that already exited on its
                // own is a `Zombie`, the `KILL` fails, and the loop's `WAIT`
                // reaps its REAL exit code and reports that instead. And it is
                // common because `ulib::pipe_out` fast-fails as soon as its
                // consumer is gone, so producers usually exit by themselves
                // here rather than needing to be killed. Reaping them here
                // would throw that status away.
                for s in &slots[..last] {
                    syscall(syscall_abi::KILL, *s);
                }
            }
            for i in 0..last {
                let cmd = prog_stages[i].split_whitespace().next().unwrap_or("stage");
                wait_pipe_stage(cmd, slots[i]);
            }
            if let Output::Capture { buf, len, overflowed } = out {
                finish_redirect(&buf[..len], overflowed, target, append, cwd, *cwd_len);
            }
        }
    }
}

/// Receive and **discard** a program's relayed output until its end-of-stream
/// message, then reap it - what [`run_head_pipeline`]'s `Drain` sink uses for
/// the program stages that sit before a non-first builtin (they run for side
/// effects; the builtin ignores their bytes). Unlike
/// [`capture_program_output`], there's no size cap and no error message - the
/// bytes are thrown away regardless. On Ctrl+C or a relay error it kills the
/// producer and returns.
fn drain_program_output(slot: u64) {
    let mut buf = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    loop {
        let packed = syscall4(syscall_abi::MSG_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
        if packed == RECV_INTERRUPTED || packed >= FS_ERR_MIN {
            kill_and_reap(slot);
            return;
        }
        if (packed & 0xffff_ffff) == 0 {
            break; // end of stream
        }
    }
    let _ = syscall(syscall_abi::WAIT, slot);
}

/// Ends a pipeline the shell will not run to completion: each stage still
/// live is killed (`KILL` ends it, at once on this core or, on another, at
/// that core's next entry into the kernel), and each that already exited is
/// reaped by [`wait_pipe_stage`], silent for exit 0 and reporting anything
/// else, so a stage that failed on its own still says how. `stages` and
/// `slots` are the same stages, in the same order. Its limits (a stored slot
/// is killed by number; a consumer that exited 0 without reading ends its
/// producers too) are ROADMAP.md's follow-up on a pipeline's lifetime.
fn end_pipeline(stages: &[&str], slots: &[u64]) {
    for (stage, &slot) in stages.iter().zip(slots) {
        if syscall(syscall_abi::KILL, slot) != 0 {
            let cmd = stage.split_whitespace().next().unwrap_or("stage");
            wait_pipe_stage(cmd, slot);
        }
    }
}

/// Kill a spawned task **and collect its slot** - what every "abandon this
/// child and give up" path here needs, and what a bare `KILL` does not do.
///
/// The gap is exactly one state. `KILL` frees a *live* task's slot outright
/// (`tasks::kill_task` sets it `Unused`), but a task that already exited on its
/// own is a **`Zombie`**, and the kernel's one liveness predicate
/// (`is_occupied`, behind `live_index`) counts only `Runnable`/`Blocked` -
/// so the kernel refuses the `KILL` with `TASK_ERR_NO_SUCH_TASK`, the result is
/// discarded, and only `WAIT` ever reaps. Every abandon path below therefore
/// leaked one of just **five** spawnable slots each time it ran, and the
/// commonest trigger is completely ordinary: a stage that rejects its own
/// arguments (`cat f | grep` with no pattern) prints its usage and exits before
/// the shell has finished wiring the pipeline, so the shell tears the pipeline
/// down and the already-dead stage is the one it cannot kill.
///
/// Measured, not reasoned: five `cat /etc/passwd | grep` (no pattern) leave all
/// five slots `exited (code 1) - `wait` to collect` in `ps`, after which **the
/// shell can no longer run any `/bin` program at all** - not just pipelines.
/// `echo still-alive` answers `echo: no free task slot`, and only `wait <n>`
/// five times over gets the machine back.
///
/// `WAIT` does not block on the task this was called for: if the `KILL`
/// succeeded the slot is already `Unused` and `WAIT` returns immediately, if it
/// failed the task is a `Zombie` and `WAIT` reaps it, and a slot below
/// `FIRST_SPAWNABLE` (an unfilled `slots[]` entry, which is 0) is refused up
/// front by both calls.
///
/// **Not the same as "cannot block", and the difference is a real if narrow
/// window.** The two syscalls are separate trips through EL0 and the shell is
/// preemptible between them. A successful `KILL` frees the slot, `tasks::spawn`
/// hands out the lowest free slot, and `netd` issues its own `SPAWN` for a
/// remote-exec child, so an inbound `cpu` request landing in that gap can take
/// the slot, and the `WAIT` then blocks on an unrelated task until it exits
/// (escapable with Ctrl+C, which returns `WAIT_INTERRUPTED`). Accepted rather
/// than closed: it needs a concurrent remote request inside a two-syscall
/// window, and the alternative is a combined kill-and-reap syscall for a
/// hazard that has never been observed. Recorded so the next reader does not
/// have to re-derive that the claim is "does not", not "cannot".
///
/// The *completion* paths do not need this - they already `wait_pipe_stage`
/// every stage, which is why the leak only ever showed on the error paths.
/// With one exception, which is a real remaining gap rather than a quibble:
/// `wait_pipe_stage` treats `WAIT_INTERRUPTED` as something to *report* ("it
/// may still be running - see ps") and moves on to the next stage without
/// reaping, so a Ctrl+C during a pipeline's wait loop holds slots exactly as
/// the bug this function fixes did. The difference is that it announces itself
/// and names the tool, which is why it is left alone here: the task may still
/// be alive, and reaping a live task is not a thing to do behind the user's
/// back. See ROADMAP.md's review ledger.
fn kill_and_reap(slot: u64) {
    syscall(syscall_abi::KILL, slot);
    let _ = syscall(syscall_abi::WAIT, slot);
}

/// Wait for one stage of a program-to-program pipe and report how it ended.
fn wait_pipe_stage(label: &str, slot: u64) {
    match syscall(syscall_abi::WAIT, slot) {
        0 => {}
        WAIT_INTERRUPTED => {
            print_str("pipe: ");
            print_str(label);
            print_line(" wait interrupted (it may still be running - see ps)");
        }
        TASK_KILLED_STATUS => {
            reset_after_kill();
            print_str("pipe: ");
            print_str(label);
            print_line(" was killed");
        }
        code if code >= FS_ERR_MIN => {
            print_str("pipe: ");
            print_str(label);
            print_line(" did not exit cleanly");
        }
        status => {
            print_str("pipe: ");
            print_str(label);
            print_str(" exited with code ");
            print_u64(status);
            print_line("");
        }
    }
}

/// One pipeline send with full-mailbox retry: a program that reads
/// slowly just makes this loop until space opens up (the tick
/// preempts the shell, the program drains, the retry succeeds), but a
/// program that never reads at all would hang the shell forever - so
/// the retry is bounded by real ticks (~3 seconds), after which the
/// program is killed and the pipe reports why. Returns whether the
/// send succeeded.
fn pipe_send(slot: u64, ptr: *const u8, len: u64) -> bool {
    let deadline = syscall(syscall_abi::GET_TICKS, 0) + 150;
    loop {
        match syscall4(syscall_abi::MSG_SEND, slot, ptr as u64, len, 0) {
            0 => return true,
            syscall_abi::MSG_ERR_FULL => {
                if syscall(syscall_abi::GET_TICKS, 0) > deadline {
                    print_line("pipe: program stopped reading its input - killing it");
                    // Teardown is the CALLER's - it kills and reaps every
                    // stage, this one included, the moment we return false.
                    // Doing it here as well killed and reaped `slots[0]` twice
                    // and left it ambiguous who owned the slot, which also made
                    // `kill_and_reap`'s slot-reuse window a guaranteed
                    // occurrence on this path rather than a rare race.
                    return false;
                }
            }
            syscall_abi::TASK_ERR_NO_SUCH_TASK => {
                // The program exited (or crashed) before reading
                // everything - a legitimate early exit for a filter;
                // stop streaming and let the caller's wait sort out
                // (and report) how it ended.
                return true;
            }
            _ => {
                print_line("pipe: send failed");
                return false;
            }
        }
    }
}

/// What [`parse_redirect`] found on a submitted line.
enum RedirectParse<'a> {
    /// No `>`/`>>` token anywhere - dispatch the whole line as-is.
    NoRedirect,
    /// A well-formed trailing redirect: dispatch `cmd` with a capture
    /// sink, then write the capture to `target` (append on `>>`).
    Redirect { cmd: &'a str, target: &'a str, append: bool },
    /// An operator was present but the rest of the line was wrong;
    /// the message says how. Nothing is dispatched.
    Malformed(&'static str),
}

/// Scans the line's whitespace tokens for the first standalone `>` or
/// `>>` and splits the line there. The operator must be its own token -
/// `echo hi>f` is one token, not a redirect, the same no-quoting/
/// no-glued-forms limitation the tokenizer already has everywhere else
/// (documented in `docs/shell-commands.md`, not treated as a bug).
///
/// The offset arithmetic relies on `split_whitespace` yielding subslices
/// of `line` itself, so `token.as_ptr() - line.as_ptr()` is the token's
/// byte offset - guaranteed by `str::split_whitespace`'s contract, not
/// an implementation accident. Operator detection uses scalar
/// length/byte checks ([`is_dot`]/[`is_dotdot`] style) rather than
/// `token == ">"` - literal comparisons are safe now that the loader
/// relocates (see `selftest` (now `/bin/selftest`)), this just keeps the file on one
/// idiom.
fn parse_redirect(line: &str) -> RedirectParse<'_> {
    for token in line.split_whitespace() {
        let bytes = token.as_bytes();
        let is_overwrite = bytes.len() == 1 && bytes[0] == b'>';
        let is_append = bytes.len() == 2 && bytes[0] == b'>' && bytes[1] == b'>';
        if !is_overwrite && !is_append {
            continue;
        }

        let offset = token.as_ptr() as usize - line.as_ptr() as usize;
        // `.get()` rather than `&line[..offset]`: both offsets are guaranteed
        // char boundaries (the token is a whitespace-split subslice of
        // `line`), but indexing's can't-happen failure path
        // (`str::slice_error_fail`) formats the offending string with enough
        // of `core::fmt` to drag prebuilt non-PIC libcore objects into the
        // link, which fails outright under this crate's PIE model (the same
        // "release-only builds" constraint documented in docs/CHANGELOG.md's
        // relocating-loader entry, hit here even in release). The Option path
        // pulls none of that in.
        let Some(cmd) = line.get(..offset) else { return RedirectParse::NoRedirect };
        let Some(rest) = line.get(offset + token.len()..) else { return RedirectParse::NoRedirect };
        let mut rest_words = rest.split_whitespace();
        let Some(target) = rest_words.next() else {
            return RedirectParse::Malformed("redirect: missing target file");
        };
        if rest_words.next().is_some() {
            return RedirectParse::Malformed("redirect: unexpected token after target file");
        }
        return RedirectParse::Redirect { cmd, target, append: is_append };
    }
    RedirectParse::NoRedirect
}

/// Writes `captured` (a command's redirected output) to `target` -
/// full replace for `>`, read-concatenate-rewrite for `>>`. The read
/// completes in full before the write starts, same
/// safe-by-construction ordering as `cp`. Like `sh`, the target is
/// still created/truncated even if the command itself printed nothing
/// (or only printed errors, which never enter the capture - see
/// [`Output`]); `> f` with no command at all legitimately creates an
/// empty file.
fn finish_redirect(captured: &[u8], overflowed: bool, target: &str, append: bool, cwd: &[u8; CWD_SIZE], cwd_len: usize) {
    if overflowed {
        print_line("redirect: output too large to capture - nothing written");
        return;
    }
    let mut path_buf = [0u8; PATH_SIZE];
    let Some(path_len) = resolve_path(cwd_str(cwd, cwd_len), target, &mut path_buf) else {
        print_line("redirect: path too long");
        return;
    };
    let Ok(path) = core::str::from_utf8(&path_buf[..path_len]) else {
        print_line("redirect: path too long");
        return;
    };

    let result = if append {
        // Append at the current end of file via the offset-write
        // primitive - no read-back of the existing content, so `>>` works
        // regardless of how large the target already is. Stat the size
        // first: a missing file is created (write from offset 0), an
        // existing one is appended to at its EOF.
        let mut probe = [0u8; 1];
        match fs_read_file(path, &mut probe) {
            // No such file: `>>` creates it, standard sh semantics.
            FS_ERR_NOT_FOUND => write_all(path, captured, 0, true),
            code if code >= FS_ERR_MIN => code, // NO_FS, is-a-directory, etc.
            size => write_all(path, captured, size, false),
        }
    } else {
        // `>`: full replace (truncate to empty, then write from offset 0).
        write_all(path, captured, 0, true)
    };
    match result {
        NO_FS => print_no_fs(),
        code if code >= FS_ERR_MIN => print_fs_error("redirect", mounts_only(path, code)),
        _ => {}
    }
}

/// `code` from making `path`, turned into `FS_ERR_MOUNTS_ONLY` when the
/// path's directory is made of mount points only: a binding lies below it
/// (`ninep_abi::mounts_parent`) and its own server has no directory there,
/// which is how a listing came to show it. Only a "not found" or "not a
/// directory" is turned, the two answers a server gives for a directory it
/// lacks (as `mounts_stand_in`); not `NO_FS`, which `/` also answers while
/// `fsd` restarts. Every other code, and any path whose directory the server
/// has, comes back as it was: `writeat /nofile` is still "no such file".
///
/// As `ulib`'s `mounts_only`: the shell keeps its own fs layer.
fn mounts_only(path: &str, code: u64) -> u64 {
    if code != syscall_abi::FS_ERR_NOT_FOUND && code != syscall_abi::FS_ERR_NOT_A_DIRECTORY {
        return code;
    }
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    let Some(dir) = ninep_abi::mounts_parent(&ns[..nlen], path.as_bytes()) else { return code };
    let Ok(dir) = core::str::from_utf8(dir) else { return code };
    // The directory's own server, not the union: `fs_stat` would answer the
    // mount point's stand-in record.
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(dir, &mut fsp);
    let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
    let st = np_dispatch(&r, ninep_abi::NP_STAT, [r.len as u64, 0, 0, 0], &fsp[..r.len], &[], &mut info);
    let lacks_dir = if st >= FS_ERR_MIN {
        st == syscall_abi::FS_ERR_NOT_FOUND || st == syscall_abi::FS_ERR_NOT_A_DIRECTORY
    } else {
        u32::from_le_bytes([info[ninep_abi::STAT_FLAGS_OFF], info[ninep_abi::STAT_FLAGS_OFF + 1], info[ninep_abi::STAT_FLAGS_OFF + 2], info[ninep_abi::STAT_FLAGS_OFF + 3]]) & ninep_abi::STAT_FLAG_DIR == 0
    };
    if lacks_dir { syscall_abi::FS_ERR_MOUNTS_ONLY } else { code }
}

/// Write `data` to `path` starting at `start_offset`, chunked at
/// `SAFECOPY_MAX` (a single `fs_write_*` can't exceed it, but a heap-backed
/// capture can be far larger). With `truncate`, the file is first replaced
/// with empty content (for `>` and for `>>` creating a new file), then
/// written from `start_offset`; without it (appending to an existing file)
/// the existing content is left in place. Returns `0` on success or the
/// first error code.
fn write_all(path: &str, data: &[u8], start_offset: u64, truncate: bool) -> u64 {
    if truncate {
        let r = fs_write_bulk(path, &[]); // create/truncate to empty
        if r >= FS_ERR_MIN {
            return r;
        }
    }
    let chunk = syscall_abi::SAFECOPY_MAX as usize;
    let mut off = 0usize;
    while off < data.len() {
        let n = (data.len() - off).min(chunk);
        let r = fs_write_at(path, start_offset + off as u64, &data[off..off + n]);
        if r >= FS_ERR_MIN {
            return r;
        }
        off += n;
    }
    0
}

/// Tokenizes on whitespace (no quoting - `echo "a b"` sees two words, not
/// one) and dispatches to a builtin by name. An empty line (just Enter,
/// or a line of only spaces) does nothing, same as a real shell. Command
/// *output* goes to `out` (so a redirect can capture it); command *error*
/// messages go straight to the console via [`print_line`] regardless -
/// see [`Output`]'s doc comment for the stdout/stderr reasoning.
/// The one-line usage for a builtin that takes arguments, or `None` for one
/// with no options (`help`/`exit`/`ps`/`unmount`/`shutdown`/`halt`) - those
/// just run. Backs the `-?` help convention (`<builtin> -?`).
fn builtin_usage(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "cd" => "usage: cd [path]  (change directory; no argument = /)",
        "bind" => "usage: bind <name> <path>  (bind a name into this shell's namespace)",
        "mount" => "usage: mount | mount -a | mount <n> <path> | mount -r <host:port> <path> | mount -p/-c/-n <path>",
        "erase" => "usage: erase disk  (zero the disk's leading sectors)",
        "partition" => "usage: partition [fat32|exfat|ext2]  (write a single-partition MBR)",
        "format" => "usage: format [fat32|exfat|ext2]  (lay a filesystem into the partition)",
        "exec" => "usage: exec <path> [args...]  (spawn a program in the background)",
        "cpu" => "usage: cpu <host:port> <command...>  (run a command on another machine)",
        "kill" => "usage: kill <task number>  (destroy a task; see ps)",
        "fg" => "usage: fg <task number>  (hand the keyboard to a task; 0 = give it back)",
        "wait" => "usage: wait <task number>  (block until a task exits, then reap it)",
        "set" | "export" => "usage: set NAME=VALUE  (set an environment variable)",
        "unset" => "usage: unset NAME  (remove an environment variable)",
        "su" => "usage: su <user> | <uid>[:<gid>]  (change this session's identity; root only)",
        _ => return None,
    })
}

fn dispatch_line(line: &str, cwd: &mut [u8; CWD_SIZE], cwd_len: &mut usize, env: &mut Env, out: &mut Output) {
    let mut words = line.split_whitespace();
    let Some(command) = words.next() else { return };
    let arg = words.next().unwrap_or("");

    // `-?` prints a builtin's usage (the same convention `/bin` programs use).
    if arg == "-?" {
        if let Some(usage) = builtin_usage(command) {
            out.put_line(usage);
            return;
        }
    }

    match command {
        "help" => out.put_line("builtins: help, exit/logout, cd, bind, mount (-a/-r/-p/-c/-n), unmount, erase, partition, format, exec, cpu, ps, kill, fg, wait, shutdown, halt, env, set, unset, su. Everything else is a program in /bin (run `ls /bin` to see them). Add `-?` to any command for its usage, or `man <command>` for a full page (`man sh` for the shell itself). Also: $VAR expands; `> file`/`>> file` redirects, `| prog` pipes (`| more` to page)."),
        // echo, uptime, clear are externalized: they're /bin programs now
        // (found via PATH by the unknown-command arm), not builtins. See
        // "Standalone binaries, Stage 4".
        // ping, resolve, and fetch are externalized to /bin now (Stage 4) -
        // spawned programs that reach netd via the TO_NET capability the shell
        // delegates at spawn (see spawn_path / delegate_net).
        // pwd, ls, cat, mkdir, rmdir, touch, rm, cp, mv, writeat, and write are
        // externalized to /bin - spawned programs that inherit the shell's cwd
        // via GET_CWD. `cd`/`bind` stay because they mutate the shell's *own*
        // per-task state (cwd, namespace), which a spawned program can't touch.
        "cd" => cmd_cd(arg, cwd, cwd_len),
        "bind" => cmd_bind(line, cwd, *cwd_len, out),
        "exec" => cmd_exec(line, cwd, *cwd_len, env, out),
        "exit" | "logout" => cmd_exit(env),
        "shutdown" | "poweroff" => cmd_power(syscall_abi::POWER_OFF),
        "halt" => cmd_power(syscall_abi::POWER_HALT),
        "ps" => cmd_ps(out),
        "kill" => cmd_kill(arg),
        "fg" => cmd_fg(arg),
        "wait" => cmd_wait(arg),
        "mount" => cmd_mount(line, arg, cwd, *cwd_len, out),
        "cpu" => cmd_cpu(line, out),
        "unmount" => cmd_unmount(),
        "erase" => cmd_erase(arg),
        "partition" => cmd_partition(arg),
        "format" => cmd_format(arg),
        "env" => cmd_env(env, out),
        "set" | "export" => cmd_set(arg, env),
        "unset" => cmd_unset(arg, env),
        "su" => cmd_su(arg),
        _ => {
            // Not a builtin: try to run it as a program found on PATH
            // (`$PATH/<command>`). Only if that finds nothing is it "unknown".
            if !run_path_command(command, line, cwd, *cwd_len, env, out) {
                print_str("unknown command: ");
                print_line(command);
            }
        }
    }
}

fn cwd_str(cwd: &[u8; CWD_SIZE], cwd_len: usize) -> &str {
    core::str::from_utf8(&cwd[..cwd_len]).unwrap_or("/")
}

/// Resolves `component` against `cwd`, then normalizes (collapses `.`/
/// `..`), into `out`, returning the resolved length. An empty `component`
/// resolves to `cwd` itself (so `ls` with no argument lists the current
/// directory); a leading `/` is treated as already absolute.
///
/// **Deliberately no slice/array-literal equality comparisons** anywhere
/// in this function or [`normalize_path`] (e.g. `cwd_bytes != b"/"`, or
/// `component == ".."`) - a real, confirmed second instance of the same
/// class of bug `print_u64_decimal`'s doc comment already documents for
/// `core::fmt`. Comparing a `[u8]`/`&str` against a `b"..."`/`"..."`
/// literal crashed here (`ELR_EL1` inside this function, `FAR_EL1` a
/// small, build-layout-dependent address - the signature of a data
/// reference computed for this binary's link-time base of `0x0`, wrong
/// once loaded anywhere else), even though comparing individual `u8`
/// values never does. [`is_root`]/[`is_dot`]/[`is_dotdot`] use only
/// scalar (`len()`, indexed-byte) comparisons for exactly this reason.
///
/// **Normalization matters for more than cosmetics - found by testing,
/// not by inspection.** Without it, `cwd` accumulates a literal `..` for
/// every `cd ..` (`/EFI/BOOT` -> `/EFI/BOOT/..` -> `/EFI/BOOT/../..`,
/// unboundedly) rather than shrinking, which both looks wrong in `pwd`
/// and means every subsequent lookup re-walks the same already-visited
/// directories for no reason. Worse, it also means a `cd ..` that
/// resolves to a directory whose real on-disk `..` entry is cluster `0`
/// (the FAT32 convention for "this is root" - see `fat32.rs::Fs::find`'s
/// doc comment) always gets exercised on the *next* `cd ..` on top of an
/// already-unresolved one, doubly so. Collapsing here avoids re-walking
/// `..` more than once per real step.
fn resolve_path(cwd: &str, component: &str, out: &mut [u8; PATH_SIZE]) -> Option<usize> {
    let mut raw = [0u8; PATH_SIZE];
    let raw_len = concat_path(cwd, component, &mut raw)?;
    let raw_str = core::str::from_utf8(&raw[..raw_len]).ok()?;
    normalize_path(raw_str, out)
}

fn is_root(bytes: &[u8]) -> bool {
    bytes.len() == 1 && bytes[0] == b'/'
}

fn is_dot(s: &str) -> bool {
    s.len() == 1 && s.as_bytes()[0] == b'.'
}

fn is_dotdot(s: &str) -> bool {
    s.len() == 2 && s.as_bytes()[0] == b'.' && s.as_bytes()[1] == b'.'
}

/// The old `resolve_path` body, unchanged: plain string concatenation, no
/// `.`/`..` interpretation - [`normalize_path`] handles that afterward.
fn concat_path(cwd: &str, component: &str, out: &mut [u8; PATH_SIZE]) -> Option<usize> {
    if component.is_empty() {
        let bytes = cwd.as_bytes();
        if bytes.len() > out.len() {
            return None;
        }
        out[..bytes.len()].copy_from_slice(bytes);
        return Some(bytes.len());
    }
    if component.as_bytes()[0] == b'/' {
        let bytes = component.as_bytes();
        if bytes.len() > out.len() {
            return None;
        }
        out[..bytes.len()].copy_from_slice(bytes);
        return Some(bytes.len());
    }

    let mut len = 0;
    let cwd_bytes = cwd.as_bytes();
    if cwd_bytes.len() > out.len() {
        return None;
    }
    out[..cwd_bytes.len()].copy_from_slice(cwd_bytes);
    len += cwd_bytes.len();
    if !is_root(cwd_bytes) {
        if len >= out.len() {
            return None;
        }
        out[len] = b'/';
        len += 1;
    }
    let comp_bytes = component.as_bytes();
    if len + comp_bytes.len() > out.len() {
        return None;
    }
    out[len..len + comp_bytes.len()].copy_from_slice(comp_bytes);
    len += comp_bytes.len();
    Some(len)
}

/// Collapses `.` and `..` path components (`..` past the root is simply
/// dropped, same as a real shell - `cd ..` at `/` stays at `/`). At most
/// [`MAX_COMPONENTS`] path components deep; deeper paths fail rather than
/// silently truncating.
const MAX_COMPONENTS: usize = 16;

fn normalize_path(path: &str, out: &mut [u8; PATH_SIZE]) -> Option<usize> {
    let mut stack: [&str; MAX_COMPONENTS] = [""; MAX_COMPONENTS];
    let mut depth = 0usize;

    for component in path.split('/').filter(|c| !c.is_empty()) {
        if is_dot(component) {
            continue;
        }
        if is_dotdot(component) {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth >= MAX_COMPONENTS {
            return None;
        }
        stack[depth] = component;
        depth += 1;
    }

    let mut len = 1;
    out[0] = b'/';
    for (i, comp) in stack[..depth].iter().enumerate() {
        let bytes = comp.as_bytes();
        if i > 0 {
            if len >= out.len() {
                return None;
            }
            out[len] = b'/';
            len += 1;
        }
        if len + bytes.len() > out.len() {
            return None;
        }
        out[len..len + bytes.len()].copy_from_slice(bytes);
        len += bytes.len();
    }
    Some(len)
}

/// Printed by every disk command whenever the kernel reports [`NO_FS`] -
/// distinct from a command-specific "not found"/"failed" message, since
/// no mounted filesystem means *no* path could ever resolve this boot,
/// not that this particular one was wrong. Added after real user
/// confusion testing `make run` (vvfat's disk is FAT16, not FAT32 - see
/// `fat32.rs`): every disk command failed with a generic error that read
/// exactly like a broken path or a corrupt disk, and the actual cause
/// (no FAT32 partition found at boot) was only ever visible in the
/// kernel's own boot log, never in the shell itself.
fn print_no_fs() {
    print_line("no filesystem mounted this boot (see the kernel boot log - `make run`'s disk is FAT16, not FAT32; use `make run-image` for disk commands)");
}

/// The shell's own spawn refusal: an empty program file. The kernel folds
/// that into `SPAWN_ERR_TOO_LARGE` (the staging bound), but `spawn_path`
/// knows it staged zero bytes before the kernel is asked, so it says so.
/// A small value, below every kernel code (all `>= FS_ERR_MIN`) and above
/// `0`, the existing "failed" sentinel, so it collides with nothing.
const SHELL_ERR_EMPTY_PROGRAM: u64 = 1;
/// The shell's other spawn refusal: the kernel refused the argv or cwd
/// staging (`ARGS_STAGE`/`CWD_STAGE` answered an error). It used to be
/// `Err(0)`, which every caller prints as "path too long" (the high review
/// of #268).
const SHELL_ERR_STAGE_REFUSED: u64 = 2;

/// Prints `"<cmd>: <one specific reason>"` for a kernel `FS_ERR_*` code -
/// the payoff of splitting the old single collapsed `FS_ERROR` sentinel:
/// no more guess-list error messages. Integer `match` plus `print_str`
/// of literals only - the two long-established relocation-safe patterns
/// (see [`resolve_path`]'s doc comment for the history; direct literal
/// comparisons are safe too since the relocating loader, this just stays
/// on one idiom).
fn print_fs_error(cmd: &str, code: u64) {
    print_str(cmd);
    print_str(": ");
    // The two spawn size refusals print their bounds as the kernel holds
    // them (the staging size from the ABI constant the kernel sizes its
    // buffer from; the image ceiling from the running kernel itself), not
    // a restated "128KB"/"2MB" that nothing would keep true.
    if code == syscall_abi::SPAWN_ERR_TOO_LARGE {
        print_str("program file is over the kernel's ");
        print_u64(syscall_abi::SPAWN_STAGING_SIZE as u64 / 1024);
        print_line("KB staging buffer (see ls -l)");
        return;
    }
    if code == syscall_abi::SPAWN_ERR_IMAGE_TOO_LARGE {
        print_str("program image (code, data and .bss together) is over the ");
        print_u64(syscall(syscall_abi::HEAP_INFO, syscall_abi::HEAP_INFO_IMAGE_MAX) / 1024);
        print_line("KB a program may occupy (the region slot minus the loader's heap, guard page and stack)");
        return;
    }
    print_line(match code {
        // This table is a second copy of `ulib::fs_error_msg`'s - the shell
        // keeps its own fs layer and cannot share it. The two had already
        // drifted when this was written: these two arms were missing here, so
        // both fell to the `_` default and printed "failed", and the
        // INVALID_NAME text below had gone stale in only one of the copies.
        syscall_abi::NO_FS => "no filesystem mounted this boot",
        syscall_abi::FS_ERR_READ_ONLY => "read-only filesystem",
        syscall_abi::FS_ERR_NOT_FOUND => "no such file or directory",
        syscall_abi::FS_ERR_NOT_A_FILE => "is a directory",
        syscall_abi::FS_ERR_NOT_A_DIRECTORY => "not a directory",
        // NOT "must fit this kernel's 8.3 short-name subset" any more: FAT32
        // long-filename WRITE support (2026-08-27) creates a name that does not
        // fit 8.3 by generating a short alias beside the LFN entries. Verified
        // by `touch /AVERYLONGFILENAME.TXT` on the FAT32 image, which succeeds
        // and lists under its full name. The message outlived the restriction
        // it described by a week.
        syscall_abi::FS_ERR_INVALID_NAME => "invalid name for this filesystem",
        syscall_abi::FS_ERR_ALREADY_EXISTS => "already exists",
        syscall_abi::FS_ERR_NOT_EMPTY => "directory not empty",
        syscall_abi::FS_ERR_IS_ROOT => "can't remove the root directory",
        syscall_abi::FS_ERR_DISK_FULL => "disk full",
        syscall_abi::FS_ERR_IO => "device I/O error",
        syscall_abi::FS_ERR_PERM => "permission denied",
        syscall_abi::FS_ERR_NOT_SUPPORTED => "not supported by this filesystem (mode/owner need ext2)",
        syscall_abi::FS_ERR_NO_SUCH_VERB => "that server does not implement this request, or not on this kind of connection (its log names the verb)",
        syscall_abi::FS_ERR_BUSY => "that server is out of room for this right now (try again later)",
        syscall_abi::FS_ERR_MOUNTS_ONLY => "its directory holds only mount points, so nothing can be made in it",
        syscall_abi::FS_ERR_AUTH => "cluster authentication failed (peer not authorized, or bad key/signature)",
        syscall_abi::FS_ERR_CROSS_DEVICE => "cannot move across mounts (copy it, then remove the original)",
        syscall_abi::MSG_ERR_FULL => "mailbox full",
        syscall_abi::MSG_ERR_TOO_BIG => "message too big (64-byte limit)",
        syscall_abi::MSG_ERR_DENIED => "permission denied (the IPC capability policy doesn't permit reaching that task)",
        syscall_abi::SPAWN_ERR_BAD_ELF => "not a loadable program (bad ELF)",
        // SPAWN_ERR_TOO_LARGE and SPAWN_ERR_IMAGE_TOO_LARGE are handled
        // above (they print numbers).
        SHELL_ERR_EMPTY_PROGRAM => "program file is empty",
        SHELL_ERR_STAGE_REFUSED => "the kernel refused the argument or working-directory staging",
        syscall_abi::SPAWN_ERR_NO_FREE_SLOT => "no free task slot",
        syscall_abi::SPAWN_ERR_NO_MEMORY => "no memory free to load a program into (every region is in use)",
        syscall_abi::SPAWN_ERR_STAGING_BUSY => "another task is mid-spawn and holds the kernel's spawn staging (try again)",
        syscall_abi::TASK_ERR_NO_SUCH_TASK => "no such task (see ps)",
        // Names the whole protected set: a message listing a stale subset is how
        // a reader concludes a newly added server is fair game.
        syscall_abi::TASK_ERR_PROTECTED => "that task is protected (the boot shell, idle, and the fsd/cond/netd/accountd/sshd servers are permanent)",
        syscall_abi::TASK_ERR_SELF => "that is this task itself (a task cannot kill, wait on or call itself)",
        _ => "failed",
    });
}

// ls, cat, mkdir, rmdir, touch, rm, cp, mv, and writeat are externalized to
// `/bin` now (Stage 4) - their logic moved into per-command crates over `ulib`,
// resolving paths against the cwd delivered at spawn (GET_CWD). The shared
// helpers that survive here (fs_list_dir, resolve_path, fs_write_file/at) stay
// because `cd` and `write` still use them.

fn cmd_cd(arg: &str, cwd: &mut [u8; CWD_SIZE], cwd_len: &mut usize) {
    let mut path_buf = [0u8; PATH_SIZE];
    let Some(path_len) = resolve_path(cwd_str(cwd, *cwd_len), arg, &mut path_buf) else {
        print_line("cd: path too long");
        return;
    };
    let Ok(path) = core::str::from_utf8(&path_buf[..path_len]) else {
        print_line("cd: path too long");
        return;
    };

    // No dedicated "does this directory exist" syscall - listing its first
    // page (into a throwaway buffer, contents unused) both validates the path
    // and confirms it's a directory. A whole page's window, since 2026-10-16:
    // a page refuses an entry too long for its window, so the 8-byte buffer
    // this used would have called a directory with a long first name an
    // error.
    //
    // A path the server has no directory for is still one to stand in when a
    // mount lies below it (`cd /mnt` after `mount 0 /mnt/boot`), as `ls`
    // lists it: `ninep_abi::MountPoints`, the one walk both use.
    let mut scratch = [0u8; LIST_SIZE];
    match fs_list_dir_page(path, 0, &mut scratch) {
        code if mounts_stand_in(code) && has_mount_below(path) => {}
        NO_FS => {
            print_no_fs();
            return;
        }
        code if code >= FS_ERR_MIN => {
            print_fs_error("cd", code);
            return;
        }
        _ => {}
    }
    if path_len > cwd.len() {
        print_line("cd: path too long");
        return;
    }
    cwd[..path_len].copy_from_slice(&path_buf[..path_len]);
    *cwd_len = path_len;
}

/// Drop one trailing `/` (except from root itself), so a `bind` target is
/// stored in the no-trailing-slash form `resolve_ns` expects.
fn strip_trailing_slash(p: &[u8]) -> &[u8] {
    if p.len() > 1 && p[p.len() - 1] == b'/' {
        &p[..p.len() - 1]
    } else {
        p
    }
}

/// `bind <newpath> <oldpath>` - map `newpath` in this shell's namespace onto the
/// existing subtree `oldpath` (both resolved against the cwd), so any path under
/// `newpath` resolves as if it were under `oldpath` (Plan 9 `bind`, cluster
/// Phase 0). **Per-task:** only this shell and the commands it spawns (which
/// inherit the namespace) see it. In Phase 0 every mount is tree 0, so `bind`
/// remaps within the one filesystem; multi-mount (a later step) will let
/// `newpath` point at a different disk. Appends one entry to this task's
/// namespace via `GET_NS`/`NS_SET`.
fn cmd_bind(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // skip "bind"
    let (Some(new_arg), Some(old_arg)) = (words.next(), words.next()) else {
        out.put_line("usage: bind <newpath> <oldpath>");
        return;
    };
    let mut newp = [0u8; PATH_SIZE];
    let mut oldp = [0u8; PATH_SIZE];
    let (Some(nl), Some(ol)) = (
        resolve_path(cwd_str(cwd, cwd_len), new_arg, &mut newp),
        resolve_path(cwd_str(cwd, cwd_len), old_arg, &mut oldp),
    ) else {
        out.put_line("bind: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&newp[..nl]);
    let target = strip_trailing_slash(&oldp[..ol]);
    // The new path must be a real absolute subpath, not root itself (root is the
    // implicit identity default and can't be usefully rebound in Phase 0).
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("bind: <newpath> must be a path below /");
        return;
    }
    // Bind within the current mount: tree 0, target = the existing subtree.
    if !ns_add(prefix, target, 0) {
        out.put_line("bind: path too long or namespace full");
    }
}

/// Loads and starts `arg` as a new, independent task alongside whatever is
/// already running - a real `tasks::spawn`, not a POSIX exec-replaces-
/// current-process. The new task keeps running after this command returns;
/// there's no way yet to wait for it, stop it, or free its memory once
/// started (see `tasks.rs`'s module doc comment).
fn cmd_exec(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, env: &Env, out: &mut Output) {
    // argv = the tokens after "exec": [program path, args...]. argv[0] is both
    // the path to load and the program's own argv[0].
    let mut argv_buf: [&str; MAX_ARGS] = [""; MAX_ARGS];
    let n = match split_argv(line.split_whitespace().skip(1), &mut argv_buf) {
        Ok(n) => n,
        Err(why) => {
            why.print("exec");
            return;
        }
    };
    if n == 0 {
        print_line("exec: missing program argument");
        return;
    }
    let argv = &argv_buf[..n];
    let path = argv[0];
    if out.is_console() {
        // Plain `exec prog [args]`: fire-and-forget, output straight to the
        // console.
        match spawn_path(path, argv, cwd, cwd_len, env, syscall_abi::CON_TASK) {
            Ok(_slot) => {}
            Err(0) => print_line("exec: path too long"),
            Err(NO_FS) => print_no_fs(),
            Err(code) => print_fs_error("exec", code),
        }
        return;
    }
    // `exec prog [args] > file`: route the program's output back to this shell
    // and capture it into the redirect sink, then wait for the program - the
    // caller (`run_line`) writes the capture to the file (`finish_redirect`).
    match spawn_path(path, argv, cwd, cwd_len, env, self_task()) {
        Ok(slot) => capture_program_output(slot, out),
        Err(0) => print_line("exec: path too long"),
        Err(NO_FS) => print_no_fs(),
        Err(code) => print_fs_error("exec", code),
    }
}

/// `env`: list every variable as `NAME=VALUE`.
fn cmd_env(env: &Env, out: &mut Output) {
    for i in 0..env.count {
        for &b in &env.names[i][..env.name_lens[i]] {
            out.put(b);
        }
        out.put(b'=');
        for &b in &env.vals[i][..env.val_lens[i]] {
            out.put(b);
        }
        out.put(CR);
        out.put(LF);
    }
}

/// `set NAME=VALUE` / `export NAME=VALUE`: set (or replace) a variable.
/// Value is a single token (no quoting - `set X=a b` sets `X=a`), same as
/// `echo`'s limitation. Not exported into child programs (shell-local).
fn cmd_set(arg: &str, env: &mut Env) {
    let Some((name, value)) = arg.split_once('=') else {
        print_line("usage: set NAME=VALUE");
        return;
    };
    if name.is_empty() {
        print_line("set: empty variable name");
        return;
    }
    if !env.set(name, value.as_bytes()) {
        print_line("set: name/value too long, or too many variables");
    }
}

/// `unset NAME`: remove a variable (silent if it wasn't set).
fn cmd_unset(arg: &str, env: &mut Env) {
    if arg.is_empty() {
        print_line("usage: unset NAME");
        return;
    }
    env.unset(arg.as_bytes());
}

/// `su <user>` or `su <uid>[:<gid>]`: change this session's user identity. A
/// builtin because it must change the shell's *own* task identity (`SET_ID` acts
/// on the caller); a `/bin` program would only set its short-lived child's.
///
/// A **username** is resolved against `/etc/passwd` and drops the session to that
/// account's uid *and* gid (`su user`); the **numeric** form still works
/// (`su 1000:1000`, an empty half left unchanged like `chown`).
///
/// **Root-only, enforced here.** The kernel's `SET_ID` allows a task to *restore*
/// its saved identity (root, for the shell's logout), so a logged-in user's
/// shell *could* `SET_ID(0)` at the kernel level - but that would let a user
/// escalate past login. The shell is the login TCB, so it refuses `su` for a
/// non-root session: the only saved-restore that ever happens is logout (which
/// immediately re-prompts login), and a user's child programs can't restore root
/// at all (their saved identity is their own uid). So `su` here is a *root
/// convenience* for dropping to a named user; a non-root user "becoming" another
/// user with their password would need a kernel-level change (the escalation
/// guard denies it) and is deliberately out of scope.
fn cmd_su(arg: &str) {
    if shell_uid() != 0 {
        print_line("su: denied (only root may change identity - log in as root)");
        return;
    }
    if arg.is_empty() {
        print_line("usage: su <user> | <uid>[:<gid>]  (root only)");
        return;
    }
    // Username form: anything that isn't the pure numeric uid[:gid] shape.
    let numeric = arg.bytes().all(|b| b.is_ascii_digit() || b == b':');
    if !numeric {
        su_by_name(arg);
        return;
    }
    let (uid_s, gid_s) = match arg.split_once(':') {
        Some((u, g)) => (u, g),
        None => (arg, ""),
    };
    let uid = if uid_s.is_empty() {
        shell_uid()
    } else {
        match parse_u64(uid_s) {
            Some(v) => v as u32,
            None => {
                print_line("su: invalid uid");
                return;
            }
        }
    };
    let gid = if gid_s.is_empty() {
        shell_gid()
    } else {
        match parse_u64(gid_s) {
            Some(v) => v as u32,
            None => {
                print_line("su: invalid gid");
                return;
            }
        }
    };
    // The numeric form must grant the same memberships as the by-name form.
    // `su alice` and `su 1000:1000` name the same session - manpages/su
    // documents them as equivalent - but arg2/arg3 are the supplementary group
    // list, so passing 0/0 here CLEARS it (see the kernel's SET_ID). The two
    // spellings therefore produced different effective permissions from the
    // same shell: `su alice` could read a root:staff 0640 file and
    // `su 1000:1000` could not, with nothing refusing either.
    //
    // Resolve the uid back to a name and take the same path. An unknown uid has
    // no memberships to grant, and an empty list is then the honest answer
    // rather than a leftover one.
    let mut gids = [0u32; syscall_abi::MAX_SUPP_GROUPS];
    let mut ngids = 0usize;
    let mut pbuf = [0u8; syscall_abi::SAFECOPY_MAX as usize];
    let plen = read_account_file("/etc/passwd", &mut pbuf);
    if let Some(acct) = accounts::find_user_by_uid(&pbuf[..plen], uid) {
        ngids = login::supplementary_groups(acct.name, gid, &mut gids);
    }
    if syscall4(
        syscall_abi::SET_ID,
        uid as u64,
        gid as u64,
        gids.as_ptr() as u64,
        ngids as u64,
    ) == syscall_abi::SET_ID_DENIED
    {
        print_line("su: denied (only root may change identity)");
    }
}

/// Read a small account file (`/etc/passwd`, `/etc/group`) into `buf`,
/// returning its length (`0` if there's no such file). fsd caps one inline read
/// at `FS_DATA_MAX` (512), so the file is read in 512-byte chunks at a rising
/// offset until a short read signals end of file.
///
/// The *first* chunk retries a bounded number of times while the reply is
/// `NO_FS` - at boot, `login` runs before fsd has necessarily finished mounting
/// the disk, and "no filesystem yet" must not be mistaken for "no accounts". A
/// real not-found returns `0` immediately (login's root-session fallback).
///
/// The single copy of this loop for the whole shell: `login` and `su`/`id`'s
/// name lookups all come through here.
pub(crate) fn read_account_file(path: &str, buf: &mut [u8]) -> usize {
    const CHUNK: usize = syscall_abi::FS_DATA_MAX as usize;
    let mut off = 0usize;
    let mut tries = 0;
    while off < buf.len() {
        let end = (off + CHUNK).min(buf.len());
        let r = fs_read_at(path, off as u64, &mut buf[off..end]);
        if r >= FS_ERR_MIN {
            if off == 0 && r == syscall_abi::NO_FS && tries < 200 {
                tries += 1;
                continue;
            }
            break; // no file, or a later chunk failed - keep what we have
        }
        let n = (r as usize).min(end - off);
        off += n;
        if n < CHUNK {
            break;
        }
    }
    // A buffer filled to the brim means the file is at least this long and may
    // be longer - so the database was CUT, and a cut one must not read as a
    // complete one. A line split by the cut still parses (four colon-fields is
    // enough), so login would accept a truncated home; an account past the cut
    // is simply invisible and its correct password is rejected. Report nothing
    // rather than something wrong; the caller falls back to a root session,
    // which is the same answer as "no /etc/passwd".
    if off == buf.len() {
        // Named, since /etc/cluster/realm comes through here too: a generic
        // "the account file" sent an operator to /etc/passwd for an oversized
        // realm (review of step 4).
        print_str("warning: ");
        print_str(path);
        print_line(" is larger than this shell can read - ignoring it");
        return 0;
    }
    off
}

/// Find the one line of a colon-separated account database whose first field is
/// `name`, copying it into `out` and returning its length.
///
/// [`read_account_file`] holds a whole file at once and reports `0` when it
/// overflows the buffer. For `/etc/passwd` that is a safe answer - `0` means
/// "no accounts", and `login` starts a root session. For `/etc/shadow` the same
/// `0` means "this user has no secret", which is not a fallback but a **total
/// lockout**: every password becomes wrong, root's included, and the login loop
/// has nowhere to go. The two halves of one database had opposite failure modes
/// for the same overflow, and the shadow half crosses first (a `name:salt:hash`
/// line is ~90 bytes against a 4-field passwd line's ~30).
///
/// So the secret lookup does not hold the file at all. It reads
/// [`syscall_abi::FS_DATA_MAX`] chunks at a rising offset, reassembles lines
/// across the chunk boundaries, and keeps only the line it was asked for - which
/// makes the size of the credential database irrelevant to whether anyone can
/// log in.
///
/// Returns `Ok(None)` when the file holds no such entry and `Err(code)` when it
/// could not be read (the `fsd` error, after the boot race's `NO_FS` retries);
/// the caller must treat both as "cannot verify" and refuse, never as "no
/// password". They are told apart so the caller can say which: on the Pi
/// 2026-10-04 root was refused for the first seconds after the prompt with
/// nothing to say whether the password or the read had failed.
/// A line too long for `out` is skipped rather than truncated, so a mangled
/// entry can never half-match a shorter name.
pub(crate) fn find_account_line(path: &str, name: &[u8], out: &mut [u8]) -> Result<Option<usize>, u64> {
    const CHUNK: usize = syscall_abi::FS_DATA_MAX as usize;
    let mut chunk = [0u8; CHUNK];
    let mut len = 0usize;
    let mut overlong = false;
    let mut off = 0u64;
    let mut tries = 0;

    loop {
        let r = fs_read_at(path, off, &mut chunk);
        if r >= FS_ERR_MIN {
            // Same bounded boot race read_account_file guards: login can run
            // before fsd has finished mounting, and "no filesystem yet" must
            // not read as "no such account".
            if off == 0 && r == syscall_abi::NO_FS && tries < 200 {
                tries += 1;
                continue;
            }
            return Err(r);
        }
        let n = (r as usize).min(CHUNK);
        off += n as u64;
        for &b in &chunk[..n] {
            if b == b'\n' {
                if !overlong && line_names(&out[..len], name) {
                    return Ok(Some(len));
                }
                len = 0;
                overlong = false;
            } else if b == b'\r' {
                // tolerate a CRLF database
            } else if len < out.len() {
                out[len] = b;
                len += 1;
            } else {
                overlong = true;
            }
        }
        if n < CHUNK {
            break; // short read = end of file
        }
    }
    // A final line with no trailing newline.
    if !overlong && len > 0 && line_names(&out[..len], name) {
        return Ok(Some(len));
    }
    Ok(None)
}

/// Whether `line`'s first colon-field is exactly `name`.
fn line_names(line: &[u8], name: &[u8]) -> bool {
    let end = match line.iter().position(|&c| c == b':') {
        Some(i) => i,
        None => line.len(),
    };
    &line[..end] == name
}

/// `su <user>`: resolve `user` in `/etc/passwd` and drop to its uid+gid. Root
/// only (the caller is already checked in [`cmd_su`]). No password is prompted
/// because only root reaches here, and root needs none to become a user.
fn su_by_name(name: &str) {
    let mut pbuf = [0u8; syscall_abi::SAFECOPY_MAX as usize];
    let plen = read_account_file("/etc/passwd", &mut pbuf);
    let passwd = &pbuf[..plen];
    match accounts::find_user_by_name(passwd, name.as_bytes()) {
        Some(acct) => {
            // Identity + memberships in one call, so the new identity cannot end
            // up carrying the previous session's groups.
            let mut gids = [0u32; syscall_abi::MAX_SUPP_GROUPS];
            let n = login::supplementary_groups(name.as_bytes(), acct.gid, &mut gids);
            if syscall4(
                syscall_abi::SET_ID,
                acct.uid as u64,
                acct.gid as u64,
                gids.as_ptr() as u64,
                n as u64,
            ) == syscall_abi::SET_ID_DENIED
            {
                print_line("su: denied");
            }
        }
        None => print_line("su: no such user"),
    }
}

/// Try to run an unknown command as a program found on `$PATH`:
/// for each `:`-separated directory, probe `<dir>/<command>` and, on the
/// first hit, spawn it with the whole line as its argv and run it in the
/// **foreground** - wait for it (which also reaps its slot, unlike `exec`'s
/// fire-and-forget). Returns `false` if no PATH directory has the command
/// (the caller then prints "unknown command"). A `>`/`>>` redirect routes
/// Delegate this shell's `TO_NET` send-capability to a freshly spawned command
/// (`slot`), so a network command (`ping`, `resolve`, `fetch`, or any program
/// reading a remote mount) can reach the network server - a spawnable slot
/// doesn't hold `TO_NET` statically (`tasks.rs::caps_for_slot` gives it
/// `TO_SHELL | TO_FSD | TO_CON | TO_ACCT`). The shell holds it, so it alone can
/// grant it, the same `DELEGATE` mechanism the program-to-program pipe uses.
///
/// **Called from [`spawn_path`] only** - every spawn in this shell goes through
/// it. It was five separate call sites until 2026-09-06, and two of them did
/// not call it, which is exactly the bug: see `spawn_path`'s own note.
///
/// Granting it to every command is a deliberate trade, and the cost is real:
/// a `wc` in a pipeline holds a send right to `netd` for its whole life,
/// which `caps_for_slot`'s refusal of `TO_NET` to spawnable slots is meant to
/// deny. The shell cannot know which `/bin` program needs the network, and
/// `netd` authorizes each request itself - the same reasoning `caps_for_slot`
/// already records for handing `TO_ACCT` to every slot rather than delegating
/// it per command.
///
/// **The result is deliberately discarded**, and that is the weakest part of
/// this: a failure here is silent, and the only signal is a network command
/// later failing for an unrelated-looking reason. The cases are netd absent
/// this boot or dead after a failed restart, and the child already gone -
/// both `TASK_ERR_NO_SUCH_TASK` since 2026-09-06 - and a `caps_for_slot`
/// edit that drops `TO_NET` from slot 0, the one `MSG_ERR_DENIED` among them,
/// which would return the whole tree to the pre-fix behaviour with no
/// diagnostic anywhere. A fourth since subtree delegation (2026-09-06): a
/// NESTED shell that never received `TO_NET` itself (netd absent or dead at
/// the moment it was spawned) is denied on every grant it makes, so one
/// dropped result here silences a whole subtree, not one command. Anyone
/// acting on this: test for `!= 0`, not for the denial code, or the common
/// cases stay silent behind a check. Left as-is
/// because a spawn that succeeded should not fail on a best-effort grant, but
/// it is a check that cannot fail (docs/postmortems/cluster-keys-postmortem.md) and is
/// listed as such in `ROADMAP.md`.
fn delegate_net(slot: u64) {
    let _ = syscall4(syscall_abi::DELEGATE, slot, syscall_abi::NET_TASK, 0, 0);
}

/// the program's output into the capture sink, exactly as `cmd_exec` does.
fn run_path_command(command: &str, line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, env: &Env, out: &mut Output) -> bool {
    // argv = every token on the line (argv[0] = the command as typed).
    let mut argv_buf: [&str; MAX_ARGS] = [""; MAX_ARGS];
    let n = match split_argv(line.split_whitespace(), &mut argv_buf) {
        Ok(n) => n,
        Err(why) => {
            // Handled: refused, not "unknown command".
            why.print(command);
            return true;
        }
    };
    let argv = &argv_buf[..n];

    // A command containing '/' is a PATHNAME, not a bare name: resolve it
    // against the cwd (absolute if it starts with '/') and run that file
    // directly - the standard shell rule that PATH is searched *only* for
    // names with no slash. Without this, `bin/echo` from `/` was turned into
    // `<PATH>/bin/echo` (= `/bin/bin/echo`) and never found, while
    // `../bin/echo` only "worked" by the accident of normalizing back onto
    // PATH (`/bin/../bin/echo` -> `/bin/echo`).
    if command.contains('/') {
        let mut cand = [0u8; PATH_SIZE];
        let Some(len) = resolve_path(cwd_str(cwd, cwd_len), command, &mut cand) else {
            return false;
        };
        let Ok(candidate) = core::str::from_utf8(&cand[..len]) else {
            return false;
        };
        // Probe for existence, same as the PATH loop below, so a missing
        // pathname falls through to "unknown command" rather than an error.
        let mut probe = [0u8; 1];
        let r = fs_read_file(candidate, &mut probe);
        if r == NO_FS || r >= FS_ERR_MIN {
            return false;
        }
        run_found_command(candidate, command, argv, cwd, cwd_len, env, out);
        return true;
    }

    // Search directories from the PATH env var (falling back to the default
    // if unset or not valid UTF-8).
    let path = env
        .get(b"PATH")
        .and_then(|v| core::str::from_utf8(v).ok())
        .unwrap_or(DEFAULT_PATH);
    for dir in path.split(':') {
        // Build "<dir>/<command>" into a fixed buffer (no allocation).
        let mut cand = [0u8; PATH_SIZE];
        let mut c = 0;
        for &b in dir.as_bytes() {
            if c < PATH_SIZE {
                cand[c] = b;
                c += 1;
            }
        }
        if (c == 0 || cand[c - 1] != b'/') && c < PATH_SIZE {
            cand[c] = b'/';
            c += 1;
        }
        for &b in command.as_bytes() {
            if c < PATH_SIZE {
                cand[c] = b;
                c += 1;
            }
        }
        let Ok(candidate) = core::str::from_utf8(&cand[..c]) else {
            continue;
        };

        // Probe: does this candidate exist as a file? (A one-byte read - the
        // pattern cmd_cp uses; a real size, including 0, means it's there.)
        let mut probe = [0u8; 1];
        let r = fs_read_file(candidate, &mut probe);
        if r == NO_FS {
            return false; // no filesystem this boot - nothing to find
        }
        if r >= FS_ERR_MIN {
            continue; // not in this directory - try the next
        }

        // Found it. Run it - foreground (console) or captured (redirect).
        run_found_command(candidate, command, argv, cwd, cwd_len, env, out);
        return true;
    }
    false
}

/// Spawn an already-resolved, already-found candidate path and run it -
/// foreground (wait+reap) when writing to the console, or captured when the
/// sink is a redirect/pipe - the shared tail of both command-lookup paths
/// (a bare name found on `$PATH`, and a `/`-containing pathname resolved
/// against the cwd). Always returns after running (the caller reports "found").
fn run_found_command(
    candidate: &str,
    command: &str,
    argv: &[&str],
    cwd: &[u8; CWD_SIZE],
    cwd_len: usize,
    env: &Env,
    out: &mut Output,
) {
    if out.is_console() {
        match spawn_path(candidate, argv, cwd, cwd_len, env, syscall_abi::CON_TASK) {
            Ok(slot) => {
                // Hand the foreground program the keyboard so it can read input
                // (an editor, a REPL, a pager) - only the keyboard owner gets
                // keystrokes, and the shell owns it by default. On the program's
                // death (exit *or* Ctrl+C kill) ownership reverts to whoever
                // held it at the FG (kernel `revert_input_owner_if`). That is
                // this shell on the assumption that it read the command line
                // from the keyboard, which only the owner can; FG refuses a
                // caller that is not the current owner (so the chain always
                // names the caller). This is what lets an interactive command
                // be an ordinary `/bin` program. The `1` marks it a foreground
                // command: Ctrl+C terminates it, where a bare `fg` (a handed-
                // over session) would detach.
                syscall4(syscall_abi::FG, slot, 1, 0, 0);
                // Foreground: wait for it (also reaps the slot). A Ctrl+C now
                // *terminates* the program (the kernel kills it and the wait
                // returns TASK_KILLED_STATUS); normal video and a newline, so
                // the next prompt starts clean.
                if syscall(syscall_abi::WAIT, slot) == TASK_KILLED_STATUS {
                    reset_after_kill();
                    print_line("");
                }
            }
            Err(0) => print_line("command path too long"),
            Err(NO_FS) => print_no_fs(),
            Err(code) => print_fs_error(command, code),
        }
    } else {
        match spawn_path(candidate, argv, cwd, cwd_len, env, self_task()) {
            Ok(slot) => capture_program_output(slot, out),
            Err(0) => print_line("command path too long"),
            Err(NO_FS) => print_no_fs(),
            Err(code) => print_fs_error(command, code),
        }
    }
}

/// Relay-capture a program's output (routed back to this shell as a raw
/// byte stream) into `out`, until its empty end-of-stream message, then
/// reap it. On Ctrl+C or a relay error the program is killed and the
/// capture is marked overflowed so the caller's `finish_redirect` refuses
/// to write a partial file.
fn capture_program_output(slot: u64, out: &mut Output) {
    let mut buf = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    loop {
        let packed = syscall4(syscall_abi::MSG_RECV, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
        if packed == RECV_INTERRUPTED || packed >= FS_ERR_MIN {
            print_line(if packed == RECV_INTERRUPTED {
                "exec: interrupted - killing the program, nothing written"
            } else {
                "exec: capture failed, nothing written"
            });
            kill_and_reap(slot);
            if let Output::Capture { overflowed, .. } = out {
                *overflowed = true;
            }
            return;
        }
        let len = (packed & 0xffff_ffff) as usize;
        if len == 0 {
            break; // end of stream
        }
        for &b in &buf[..len] {
            out.put(b);
        }
    }
    let _ = syscall(syscall_abi::WAIT, slot);
}

/// Encode `argv` into the `ARGS_STAGE` blob format (`[argc: u32 LE]` then
/// `[len: u32 LE][bytes]` per arg) and stage it in the kernel for the next
/// `SPAWN` to attach. Returns the blob length (SPAWN's arg2), or `Err(())`
/// if it doesn't fit `ARGV_MAX`, which [`split_argv`] has already refused
/// with its own message for every argv the shell builds (a glob can reach
/// it; a typed line cannot).
fn stage_argv(argv: &[&str]) -> Result<u64, ()> {
    const CAP: usize = syscall_abi::ARGV_MAX as usize;
    let mut blob = [0u8; CAP];
    blob[0..ARGV_COUNT_BYTES].copy_from_slice(&(argv.len() as u32).to_le_bytes());
    let mut off = ARGV_COUNT_BYTES;
    for a in argv {
        let bytes = a.as_bytes();
        if off + argv_word_bytes(a) > CAP {
            return Err(());
        }
        blob[off..off + 4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        off += 4;
        blob[off..off + bytes.len()].copy_from_slice(bytes);
        off += bytes.len();
    }
    if syscall4(syscall_abi::ARGS_STAGE, blob.as_ptr() as u64, off as u64, 0, 0) != 0 {
        return Err(());
    }
    Ok(off as u64)
}

/// Give up a staging this shell claimed and will not spawn: a `SPAWN` with a
/// total of `0`, refused as empty as it always was, which releases the
/// kernel's staging (one owner at a time since 2026-10-11). Called on every
/// failure after the first chunk went in. Without it the shell would hold
/// the staging until its own next spawn, and every other spawner (`netd`'s
/// `cpu`, a child shell, a program that spawns) would be refused meanwhile.
fn abandon_staging() {
    syscall4(syscall_abi::SPAWN, 0, syscall_abi::CON_TASK, 0, 0);
}

/// Resolves `arg` against the cwd and runs the two-step spawn flow
/// (the kernel has no filesystem to read a path with: read the program
/// via the filesystem server [`SPAWN_READ`] bytes a request, feed it into
/// the kernel's staging buffer via SPAWN_STAGE 512 bytes a call - the
/// per-call cap - then SPAWN the staged total, which returns the new
/// task's slot index).
/// Shared by `exec` and the pipeline flow (`left | program`), which
/// needs the slot to stream input to and wait on. `Err(0)` means the
/// path didn't resolve/encode (too long); any other `Err` is a real
/// code for [`print_fs_error`] (or [`NO_FS`]).
fn spawn_path(path: &str, argv: &[&str], cwd: &[u8; CWD_SIZE], cwd_len: usize, env: &Env, stdout_target: u64) -> Result<u64, u64> {
    let mut path_buf = [0u8; PATH_SIZE];
    let Some(path_len) = resolve_path(cwd_str(cwd, cwd_len), path, &mut path_buf) else {
        return Err(0);
    };
    let Ok(path) = core::str::from_utf8(&path_buf[..path_len]) else {
        return Err(0);
    };

    // The file is read SPAWN_READ bytes a request ([`fs_read_bulk`]: fsd
    // resolves the path once a request) and staged from memory, 512 bytes
    // a SPAWN_STAGE (the kernel's per-call cap). Until 2026-10-17 each
    // 512 bytes was its own read, resolving the path from the root again:
    // starting `ls` read about 1,040 sectors more than starting `echo`. A
    // read of 0 is the end; a short one is not (a remote mount answers 512
    // at most).
    let mut offset: u64 = 0;
    let mut small = [0u8; 512];
    let read = spawn_read_buffer().unwrap_or(&mut small);
    loop {
        let n = fs_read_bulk(path, offset, read);
        if n >= FS_ERR_MIN {
            if offset > 0 {
                abandon_staging();
            }
            return Err(n);
        }
        if n == 0 {
            break;
        }
        for chunk in read[..(n as usize).min(read.len())].chunks(512) {
            let staged = syscall4(syscall_abi::SPAWN_STAGE, offset, chunk.as_ptr() as u64, chunk.len() as u64, 0);
            if staged == syscall_abi::SPAWN_ERR_STAGING_BUSY {
                // Another task is mid-spawn and holds the staging; nothing
                // of ours went in (only the first chunk can meet this: it
                // is the one that claims), so there is nothing to give up.
                return Err(staged);
            }
            if staged != 0 {
                // Only reachable by staging past the kernel's staging
                // buffer - the same refusal SPAWN itself gives for that.
                // (The other SPAWN_STAGE refusal, a chunk out of order,
                // cannot come from this loop: it stages from 0, each chunk
                // at the last one's end.) The chunks before this one are
                // ours to give up.
                abandon_staging();
                return Err(syscall_abi::SPAWN_ERR_TOO_LARGE);
            }
            offset += chunk.len() as u64;
        }
    }
    if offset == 0 {
        // The kernel would refuse this as SPAWN_ERR_TOO_LARGE too; say
        // what it actually is.
        return Err(SHELL_ERR_EMPTY_PROGRAM);
    }
    // arg1 is the spawned program's stdout target: CON_TASK for a plain
    // `exec` (output straight to the console), or the shell's own task
    // index for a pipe/redirect producer (so its output routes back here to
    // be relayed/captured). Passed explicitly (not via the 1-arg `syscall`
    // helper, which would leave x1 as 0 - task 0 - and misroute the spawn).
    // Stage the argv blob (attached to this SPAWN via its arg2 = blob length;
    // the child reads it via GET_ARGC/GET_ARG). argv[0] is the program name.
    let argv_len = match stage_argv(argv) {
        Ok(n) => n,
        Err(()) => {
            abandon_staging();
            return Err(SHELL_ERR_STAGE_REFUSED);
        }
    };
    // Stage the cwd (arg3 = its length; the child reads it via GET_CWD), so a
    // spawned command inherits this shell's working directory and can resolve
    // relative paths / default to it.
    let cwd_stage_len = if cwd_len > 0 {
        if syscall4(syscall_abi::CWD_STAGE, cwd.as_ptr() as u64, cwd_len as u64, 0, 0) != 0 {
            abandon_staging();
            return Err(SHELL_ERR_STAGE_REFUSED);
        }
        cwd_len as u64
    } else {
        0
    };
    // Stage the environment for this SPAWN (a pending latch the kernel consumes
    // on spawn), so the spawned command inherits the shell's env vars and can
    // read them via GET_ENV / ulib::getenv. A blob of only the 4-byte count
    // header (no variables) is not worth staging.
    let mut env_buf = [0u8; syscall_abi::ENV_MAX as usize];
    let env_len = env.serialize(&mut env_buf);
    if env_len > 4 {
        // The result is CHECKED, like `ARGS_STAGE`'s and `CWD_STAGE`'s above.
        // It used to be discarded, and that is what made a real bug invisible:
        // the environment travels as ONE blob, so a refusal costs the child
        // its whole environment rather than a variable or two, and it did so
        // without a word. (The refusal itself was the kernel applying the
        // blanket 512-byte pointer cap to a call whose own limit is
        // `ENV_MAX`; fixed in `valid_stage_range`, but a staging call can
        // still legitimately refuse, and then the user should hear it.)
        //
        // `serialize` TRUNCATES rather than overflowing when the table does
        // not fit `ENV_MAX`, adjusting the count it encodes, so a short count
        // means variables were dropped. Both losses are reported, and neither
        // is fatal: the command still runs, with what could be passed.
        let staged = u32::from_le_bytes([env_buf[0], env_buf[1], env_buf[2], env_buf[3]]) as usize;
        if syscall4(syscall_abi::ENV_STAGE, env_buf.as_ptr() as u64, env_len as u64, 0, 0) != 0 {
            print_line("sh: the environment was refused, so this command gets none");
        } else if staged < env.count && !env.warned_truncated.replace(true) {
            let mut m = [0u8; 96];
            let mut n = 0;
            emit(&mut m, &mut n, b"sh: environment too large to export in full (");
            emit_dec(&mut m, &mut n, staged as u64);
            emit(&mut m, &mut n, b" of ");
            emit_dec(&mut m, &mut n, env.count as u64);
            emit(&mut m, &mut n, b" variables passed)\r\n");
            con_write(&m[..n]);
        }
    }
    match syscall4(syscall_abi::SPAWN, offset, stdout_target, argv_len, cwd_stage_len) {
        code if code >= FS_ERR_MIN => Err(code),
        slot => {
            // EVERY spawn gets `TO_NET`, here rather than at each call site.
            // It used to be the caller's job and two of the five callers did
            // not do it (`run_head_pipeline` and both `cmd_exec` arms), which
            // is the whole of the 2026-09-06 bug: a network program in a
            // pipeline was denied and reported a generic failure having sent
            // no packets. No caller legitimately withholds the grant, so a
            // per-caller copy carried no information and only offered a sixth
            // spawn site the same way to be wrong.
            delegate_net(slot);
            Ok(slot)
        }
    }
}

/// This shell's own task slot index (the boot shell is task 0, but a
/// foreground-spawned shell is a higher slot) - needed as a pipe
/// producer's stdout target so its output routes back here. See `SELF`.
fn self_task() -> u64 {
    syscall(syscall_abi::SELF, 0)
}

/// This shell's own uid (the user it runs as; `0` = root). `su` and the prompt
/// read it. The kernel carries identity per task (`GET_ID`); the packed value
/// is `(gid << 32) | uid`.
fn shell_uid() -> u32 {
    syscall(syscall_abi::GET_ID, self_task()) as u32
}

/// This shell's own gid (the high half of the packed identity).
fn shell_gid() -> u32 {
    (syscall(syscall_abi::GET_ID, self_task()) >> 32) as u32
}

/// Where a command's *output* goes: the console (the only choice before
/// output redirection existed) or a capture buffer that a `>`/`>>`
/// redirect writes to a file once the command returns. Passed down to
/// command handlers by `&mut` reference, exactly like `cwd` already is -
/// a module-level "current sink" static is impossible here, since this
/// program is deliberately built with no static mutable state at all
/// (`linker.ld` asserts `.data`/`.bss` empty - see the module doc
/// comment).
///
/// Only real output goes through this; **error messages deliberately
/// don't** - they keep printing straight to the console via
/// [`print_line`], the POSIX stdout/stderr split (a redirect takes
/// stdout, errors stay visible on the terminal) without needing a second
/// sink to represent stderr.
enum Output<'a> {
    Console,
    /// Captured for a pending redirect or pipe. `buf` is the program's
    /// heap region (see `get_heap`; 1 MiB, far larger than the stack), so
    /// a large capture like `cat big > file` fits. `len` counts stored
    /// bytes; once the buffer is full, further bytes are discarded (not
    /// wrapped) and `overflowed` is set so the redirect can refuse to
    /// write a silently-incomplete file - `cp`'s "a partial copy is a
    /// wrong copy" reasoning, not `cat`'s truncate-and-note.
    Capture { buf: &'a mut [u8], len: usize, overflowed: bool },
}

impl Output<'_> {
    fn put(&mut self, byte: u8) {
        match self {
            Output::Console => putc(byte),
            Output::Capture { buf, len, overflowed } => {
                if *len < buf.len() {
                    buf[*len] = byte;
                    *len += 1;
                } else {
                    *overflowed = true;
                }
            }
        }
    }

    fn put_str(&mut self, s: &str) {
        for b in s.bytes() {
            self.put(b);
        }
    }

    fn put_line(&mut self, s: &str) {
        self.put_str(s);
        self.put(CR);
        self.put(LF);
    }

    /// Hand-rolled decimal formatting. Historical note, kept because it
    /// explains why `selftest` (now `/bin/selftest`) exists and why this
    /// still hand-rolls rather than switching to `write!` itself: under the
    /// *old*, non-relocating flat-binary loader, `write!`/
    /// `core::fmt::Arguments` crashed here. That machinery builds its
    /// per-argument dispatch out of *data* (an array of function pointers,
    /// one per formatted argument) rather than direct `bl` calls - a binary
    /// linked for base `0x0` but loaded somewhere else (always, in practice)
    /// had no way to know those embedded pointer values needed correcting, so
    /// they pointed at whatever link-time address `0x0` would have meant
    /// (`ELR_EL1` landing on a tiny near-null address instead of real code,
    /// confirmed directly by trying `write!` here first). **This is now
    /// fixed**, since `loader.rs` processes real `R_AARCH64_RELATIVE`
    /// relocations against the actual runtime load address (see
    /// docs/CHANGELOG.md's "A real relocating loader" entry and `selftest`
    /// (now `/bin/selftest`), which proves it) - but this is left as
    /// hand-rolled decimal formatting anyway, simply because it was already
    /// written, works, and doesn't need `core::fmt`'s machinery to do
    /// something this simple.
    fn put_u64_decimal(&mut self, mut n: u64) {
        if n == 0 {
            self.put(b'0');
            return;
        }
        let mut digits = [0u8; 20]; // u64::MAX has 20 decimal digits
        let mut count = 0;
        while n > 0 {
            digits[count] = b'0' + (n % 10) as u8;
            n /= 10;
            count += 1;
        }
        while count > 0 {
            count -= 1;
            self.put(digits[count]);
        }
    }

    /// `cat` uses this to keep its display-only trailing-newline nicety
    /// off the captured byte stream, so `cat a > b` copies `a`'s bytes
    /// exactly (see [`cmd_cat`]).
    fn is_console(&self) -> bool {
        matches!(self, Output::Console)
    }
}

fn print_str(s: &str) {
    con_write(s.as_bytes());
}

/// After a program this shell waited on was killed: normal video again
/// (`CSI 0 m`) and the cursor shown (`CSI ? 25 h`), before anything else is
/// printed. A program killed between `ESC [ 7 m` and `ESC [ 0 m` (an editor
/// drawing its status line) leaves the console drawing inverted, and one
/// killed between `ESC [ ? 25 l` and `ESC [ ? 25 h` (the same editor, mid
/// redraw) leaves it with no cursor; only the shell knows the program is gone
/// (step 4 of `docs/roadmap/roadmap-ctrl-c.md`; the kernel does not know what
/// the program wrote). Right on a serial terminal too.
fn reset_after_kill() {
    con_write(syscall_abi::CON_RESET);
}

/// Append `bytes` to `buf[..*n]`, bounded. The shell's own copy: it does not
/// link `ulib` (which carries the same pair for the `/bin` programs), and
/// `core::fmt` is unusable in this userland at all - a runtime-indexed `&str`
/// slice pulls in relocations a PIE link rejects, the trap `selftest` guards
/// and `docs/processes.md` documents. Bytes, never `&str`, for that reason.
fn emit(buf: &mut [u8], n: &mut usize, bytes: &[u8]) {
    let room = buf.len().saturating_sub(*n);
    let take = bytes.len().min(room);
    buf[*n..*n + take].copy_from_slice(&bytes[..take]);
    *n += take;
}

/// Append `v` in decimal to `buf[..*n]`, hand-rolled for the same reason.
fn emit_dec(buf: &mut [u8], n: &mut usize, v: u64) {
    let mut d = [0u8; 20];
    let mut i = 20;
    let mut x = v;
    loop {
        i -= 1;
        d[i] = b'0' + (x % 10) as u8;
        x /= 10;
        if x == 0 {
            break;
        }
    }
    emit(buf, n, &d[i..]);
}

fn print_line(s: &str) {
    print_str(s);
    putc(CR);
    putc(LF);
}

/// One filesystem-server round trip, v2 protocol (fully self-contained - see
/// the protocol section in `syscall-abi`): builds a request from a header (op +
/// four params) plus up to two inline payload chunks (path, then data for the
/// ops that carry it), `MSG_CALL`s it to the server's fixed slot
/// ([`syscall_abi::FSD_TASK`]), and unpacks the reply - a status u64 carrying
/// exactly the old fs_* syscalls' return-value semantics, plus an inline result
/// payload copied out into `result`. No pointer of this task's ever crosses to
/// the server; the kernel's message machinery moves the bytes both ways, which
/// is what makes the protocol work under per-task page tables. The two
/// call-layer failures fold into the same status space: no server this boot
/// becomes [`NO_FS`] - literally true - and anything else (Ctrl+C mid-call, a
/// full server mailbox) becomes the generic [`FS_ERROR`].
fn fs_call(op: u64, params: [u64; 4], payload1: &[u8], payload2: &[u8], result: &mut [u8]) -> u64 {
    const HDR: usize = syscall_abi::FS_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&op.to_le_bytes());
    let mut i = 0;
    while i < 4 {
        let at = 8 + i * 8;
        req[at..at + 8].copy_from_slice(&params[i].to_le_bytes());
        i += 1;
    }
    let p1_end = HDR + payload1.len();
    let p2_end = p1_end + payload2.len();
    if p2_end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..p1_end].copy_from_slice(payload1);
    req[p1_end..p2_end].copy_from_slice(payload2);

    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        p2_end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed == syscall_abi::TASK_ERR_NO_SUCH_TASK {
        return NO_FS;
    }
    if packed >= FS_ERR_MIN {
        return syscall_abi::FS_ERROR;
    }
    let reply_len = ((packed & 0xffff_ffff) as usize).min(reply.len());
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    let status = u64::from_le_bytes([
        reply[0], reply[1], reply[2], reply[3], reply[4], reply[5], reply[6], reply[7],
    ]);
    let data_len = (reply_len - 8).min(result.len());
    result[..data_len].copy_from_slice(&reply[8..8 + data_len]);
    status
}

/// One filesystem-server round trip over the uniform verb set ([`ninep-abi`],
/// the Phase 0 cluster protocol) - [`fs_call`]'s sibling with the `tree` mount
/// selector at offset 8 and the payload at [`ninep_abi::NP_REQ_PAYLOAD`] (48).
/// `tree` is `0` for now (a single implicit mount); the per-task namespace
/// resolves it to a real mount in a later step. The reply shape (status u64 +
/// inline result) is identical to [`fs_call`]'s, so the wrappers below and
/// their callers are unchanged. The shell's *admin* ops (mount/format/…) keep
/// using [`fs_call`]/`FSOP_*` - they are `fsd`-specific control, not file verbs.
fn np_call(verb: u64, tree: u64, params: [u64; 4], payload1: &[u8], payload2: &[u8], result: &mut [u8]) -> u64 {
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&verb.to_le_bytes());
    req[8..16].copy_from_slice(&tree.to_le_bytes());
    let mut i = 0;
    while i < 4 {
        let at = 16 + i * 8;
        req[at..at + 8].copy_from_slice(&params[i].to_le_bytes());
        i += 1;
    }
    let p1_end = HDR + payload1.len();
    let p2_end = p1_end + payload2.len();
    if p2_end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..p1_end].copy_from_slice(payload1);
    req[p1_end..p2_end].copy_from_slice(payload2);

    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::FSD_TASK,
        req.as_ptr() as u64,
        p2_end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed == syscall_abi::TASK_ERR_NO_SUCH_TASK {
        return NO_FS;
    }
    if packed >= FS_ERR_MIN {
        return syscall_abi::FS_ERROR;
    }
    let reply_len = ((packed & 0xffff_ffff) as usize).min(reply.len());
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    let status = u64::from_le_bytes([
        reply[0], reply[1], reply[2], reply[3], reply[4], reply[5], reply[6], reply[7],
    ]);
    let data_len = (reply_len - 8).min(result.len());
    result[..data_len].copy_from_slice(&reply[8..8 + data_len]);
    status
}

/// Lists `path`'s directory entries into `buf` as `name\n`/`name/\n` -
/// same format and truncation behavior as ever (the server implements
/// the old kernel handler verbatim, now into its own reply payload).
/// Returns a byte count on success, [`NO_FS`], or a specific
/// `FS_ERR_*` code (anything `>= FS_ERR_MIN`) - callers match on this
/// directly (see [`cmd_ls`] and [`print_fs_error`] - so every failure
/// reason gets its own accurate message). Every wrapper below is one
/// [`fs_call`] round trip to the filesystem server: the shell's "libc
/// layer" over IPC; the contracts are unchanged.
/// Largest resolved filesystem path (a `bind` target can be longer than the
/// prefix it replaces).
const FSP_MAX: usize = 256;

/// Read the shell's own namespace (set by `bind` via `NS_SET`, inherited by the
/// commands it spawns) into `buf`; returns its length (0 = none). See
/// [`resolve_ns`]. The shell reads its own namespace via `GET_NS` exactly as
/// `/bin` programs do (via `ulib`), so `cd`/`write` into a bound path resolve
/// the same way an `ls`/`cat` of it does.
fn get_ns(buf: &mut [u8]) -> usize {
    let n = syscall4(syscall_abi::GET_NS, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0);
    (n as usize).min(buf.len())
}

/// A resolved destination for a client path: which server task services it, the
/// mount selector there, and (for a remote mount) the endpoint. A duplicate of
/// `ulib::Resolved` - the shell keeps its own fs layer.
struct Resolved {
    server: u64,
    tree: u64,
    endpoint: [u8; ninep_abi::NS_ENDPOINT_LEN],
    len: usize,
}

/// Resolve an absolute `path` through the namespace `ns`: longest
/// component-aligned prefix `bind` wins, its target replacing the prefix. A
/// binding's `tree` selects a local mount, except the sentinel
/// [`ninep_abi::NS_REMOTE_TREE`] (`0xFF`), whose target is `[ip:4][port:2]` +
/// remote root and resolves to [`syscall_abi::NET_TASK`] (a remote mount over
/// TCP - cluster Phase 1c). No match is identity to the local boot mount. A
/// duplicate of `ulib::resolve_ns`; scalar-only, relocation-safe.
fn resolve_ns(ns: &[u8], path: &str, out: &mut [u8]) -> Resolved {
    // Shared resolution logic (`ninep_abi::resolve_ns` - one source of truth for
    // ulib, the shell, and netd's export); map its `NsTarget` to server/tree/ep.
    let r = ninep_abi::resolve_ns(ns, path.as_bytes(), out);
    let zero = [0u8; ninep_abi::NS_ENDPOINT_LEN];
    match r.target {
        ninep_abi::NsTarget::Fsd(tree) => Resolved { server: syscall_abi::FSD_TASK, tree: tree as u64, endpoint: zero, len: r.len },
        ninep_abi::NsTarget::Console => Resolved { server: syscall_abi::CON_TASK, tree: 0, endpoint: zero, len: r.len },
        ninep_abi::NsTarget::NetLocal => Resolved { server: syscall_abi::NET_TASK, tree: 0, endpoint: zero, len: r.len },
        ninep_abi::NsTarget::Remote(ep) => Resolved { server: syscall_abi::NET_TASK, tree: 0, endpoint: ep, len: r.len },
    }
}

/// Resolve `path` through the shell's namespace.
fn mount_resolve(path: &str, out: &mut [u8]) -> Resolved {
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    resolve_ns(&ns[..nlen], path, out)
}

/// Route a verb to its resolved destination - local `fsd` ([`np_call`]) or a
/// remote mount over TCP via `netd` ([`np_remote`]). A duplicate of
/// `ulib::np_dispatch`.
fn np_dispatch(r: &Resolved, verb: u64, params: [u64; 4], payload1: &[u8], payload2: &[u8], result: &mut [u8]) -> u64 {
    if r.server == syscall_abi::CON_TASK {
        syscall_abi::FS_ERROR // the console is write-only (writes con_write below)
    } else if is_local_net(r) {
        np_netlocal(verb, params, payload1, result)
    } else if r.server == syscall_abi::NET_TASK {
        np_remote(&r.endpoint, verb, params, payload1, payload2, result)
    } else {
        np_call(verb, r.tree, params, payload1, payload2, result)
    }
}

/// The local `/net` netd-fs (cluster Phase 3): `NET_TASK` with a zero endpoint (a
/// remote mount always has a real endpoint). A duplicate of `ulib::is_local_net`.
fn is_local_net(r: &Resolved) -> bool {
    r.server == syscall_abi::NET_TASK && r.endpoint == [0u8; ninep_abi::NS_ENDPOINT_LEN]
}

/// A direct NP read to `NET_TASK` for the local `/net` filesystem - like
/// `np_call` but addressed to `netd` (read-only, inline data). A duplicate of
/// `ulib::np_netlocal`.
fn np_netlocal(verb: u64, params: [u64; 4], payload1: &[u8], result: &mut [u8]) -> u64 {
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&verb.to_le_bytes());
    let mut i = 0;
    while i < 4 {
        let at = 16 + i * 8;
        req[at..at + 8].copy_from_slice(&params[i].to_le_bytes());
        i += 1;
    }
    let end = HDR + payload1.len();
    if end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[HDR..end].copy_from_slice(payload1);
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::NET_TASK,
        req.as_ptr() as u64,
        end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed == syscall_abi::TASK_ERR_NO_SUCH_TASK {
        return NO_FS;
    }
    if packed >= FS_ERR_MIN {
        return syscall_abi::FS_ERROR;
    }
    let reply_len = ((packed & 0xffff_ffff) as usize).min(reply.len());
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    let status = u64::from_le_bytes([
        reply[0], reply[1], reply[2], reply[3], reply[4], reply[5], reply[6], reply[7],
    ]);
    let data_len = (reply_len - 8).min(result.len());
    result[..data_len].copy_from_slice(&reply[8..8 + data_len]);
    status
}

/// One remote verb round trip via `netd`'s `NETOP_RMOUNT`. A duplicate of
/// `ulib::np_remote` (the shell keeps its own fs layer). The embedded NP
/// request's `tree` is `0` (the remote export serves its own boot mount).
fn np_remote(endpoint: &[u8; ninep_abi::NS_ENDPOINT_LEN], verb: u64, params: [u64; 4], payload1: &[u8], payload2: &[u8], result: &mut [u8]) -> u64 {
    const HDR: usize = ninep_abi::NP_REQ_PAYLOAD as usize;
    let base = syscall_abi::NETOP_RMOUNT_MSG;
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&syscall_abi::NETOP_RMOUNT.to_le_bytes());
    req[syscall_abi::NETOP_RMOUNT_ENDPOINT..syscall_abi::NETOP_RMOUNT_ENDPOINT + ninep_abi::NS_ENDPOINT_LEN]
        .copy_from_slice(&endpoint[..]);
    req[base..base + 8].copy_from_slice(&verb.to_le_bytes());
    req[base + 8..base + 16].copy_from_slice(&0u64.to_le_bytes());
    let mut i = 0;
    while i < 4 {
        let at = base + 16 + i * 8;
        req[at..at + 8].copy_from_slice(&params[i].to_le_bytes());
        i += 1;
    }
    let p1_start = base + HDR;
    let p1_end = p1_start + payload1.len();
    let p2_end = p1_end + payload2.len();
    if p2_end > req.len() {
        return syscall_abi::FS_ERROR;
    }
    req[p1_start..p1_end].copy_from_slice(payload1);
    req[p1_end..p2_end].copy_from_slice(payload2);

    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::NET_TASK,
        req.as_ptr() as u64,
        p2_end as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed == syscall_abi::TASK_ERR_NO_SUCH_TASK {
        return NO_FS;
    }
    if packed >= FS_ERR_MIN {
        return syscall_abi::FS_ERROR;
    }
    let reply_len = ((packed & 0xffff_ffff) as usize).min(reply.len());
    if reply_len < 8 {
        return syscall_abi::FS_ERROR;
    }
    let status = u64::from_le_bytes([
        reply[0], reply[1], reply[2], reply[3], reply[4], reply[5], reply[6], reply[7],
    ]);
    let data_len = (reply_len - 8).min(result.len());
    result[..data_len].copy_from_slice(&reply[8..8 + data_len]);
    status
}

/// Append one binding `[tree][prefix_len][target_len][prefix][target]` to this
/// shell's namespace (read via `GET_NS`, written back via `NS_SET`). Returns
/// `false` if a path is too long or the namespace is full. Shared by `bind`
/// (tree 0, target = an existing subtree) and `mount` (a fresh tree from
/// `FSOP_MOUNT_AT`, target = `/` - the mounted volume's root).
/// Removes every namespace entry bound to a partition tree (1 up to, not
/// including, `/proc`'s), keeping the root's, `/proc`'s and the remote,
/// network and console ones. See [`cmd_unmount`].
fn ns_drop_partition_trees() {
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    let mut kept = [0u8; syscall_abi::NS_MAX as usize];
    let mut klen = 0;
    let mut i = 0;
    while i + 3 <= nlen {
        let entry = 3 + ns[i + 1] as usize + ns[i + 2] as usize;
        if i + entry > nlen {
            break;
        }
        let tree = ns[i];
        if !(1..ninep_abi::NS_PROC_TREE).contains(&tree) {
            kept[klen..klen + entry].copy_from_slice(&ns[i..i + entry]);
            klen += entry;
        }
        i += entry;
    }
    if klen != nlen && syscall4(syscall_abi::NS_SET, kept.as_ptr() as u64, klen as u64, 0, 0) != 0 {
        print_line("unmount: could not drop this shell's partition bindings");
    }
}

fn ns_add(prefix: &[u8], target: &[u8], tree: u8) -> bool {
    if prefix.len() > 255 || target.len() > 255 {
        return false;
    }
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    let entry = 3 + prefix.len() + target.len();
    if nlen + entry > ns.len() {
        return false;
    }
    ns[nlen] = tree;
    ns[nlen + 1] = prefix.len() as u8;
    ns[nlen + 2] = target.len() as u8;
    ns[nlen + 3..nlen + 3 + prefix.len()].copy_from_slice(prefix);
    ns[nlen + 3 + prefix.len()..nlen + entry].copy_from_slice(target);
    syscall4(syscall_abi::NS_SET, ns.as_ptr() as u64, (nlen + entry) as u64, 0, 0) == 0
}

/// One page of `path`'s listing from entry `start`, as `ulib::fs_list_dir_page`
/// (the shell keeps its own fs layer): a run of whole `name\n`/`name/\n`
/// entries, empty at the end. A byte count, [`NO_FS`] or an `FS_ERR_*` code.
fn fs_list_dir_page(path: &str, start: u64, buf: &mut [u8]) -> u64 {
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    let want = if r.server == syscall_abi::NET_TASK {
        buf.len().min(ninep_abi::NP_REMOTE_CHUNK) as u64
    } else {
        buf.len().min(syscall_abi::FS_DATA_MAX as usize) as u64
    };
    np_dispatch(
        &r,
        ninep_abi::NP_READDIR,
        [r.len as u64, want, start, 0],
        &fsp[..r.len],
        &[],
        buf,
    )
}

/// Every entry of `dir`, page after page, each passed to `f` as
/// [`for_each_entry`] does (name with the `/` stripped, and whether it is a
/// directory). Returns `0`, or a page's error ([`NO_FS`] or an
/// `FS_ERR_*` code). One page's buffer at a time, so a directory of any size
/// is seen whole: until 2026-10-16 the shell read one reply, and a glob or a
/// completion in a directory longer than it missed names with no sign.
///
/// The mount points below `dir` in this shell's namespace come after the
/// server's entries, as directories, the union `ulib::fs_list_dir` lists
/// (`ninep_abi::MountPoints`); a `dir` the server lacks, with a mount below
/// it, gives those names alone.
fn for_each_dir_entry(dir: &str, mut f: impl FnMut(&[u8], bool)) -> u64 {
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    let points = ninep_abi::MountPoints::below(&ns[..nlen], dir.as_bytes());
    let mut page = [0u8; ninep_abi::READDIR_PAGE];
    let mut spare = [0u8; ninep_abi::READDIR_PAGE];
    let fetch = |start: u64, page: &mut [u8]| {
        let n = fs_list_dir_page(dir, start, page);
        if n >= FS_ERR_MIN { Err(n) } else { Ok(n as usize) }
    };
    // ninep_abi::readdir_pages is the one paging loop; a server from before
    // paging (an older peer's export) ends the listing at page one, as it
    // did before paging, and a broken page ends it where it broke.
    let status = match ninep_abi::readdir_pages(&mut page, &mut spare, fetch, |line| {
        // A name a binding shadows: the mount's entry stands in its place.
        if !points.shadows(line) {
            for_each_entry(line, &mut f);
        }
        true
    }) {
        Ok(_) => 0,
        Err(code) if !points.is_empty() && mounts_stand_in(code) => 0,
        Err(code) => return code,
    };
    points.for_each(|name, kind| {
        let is_dir = match kind {
            ninep_abi::MountKind::Dir => true,
            ninep_abi::MountKind::File => false,
            ninep_abi::MountKind::Stat => child_is_dir(dir, name),
        };
        f(name, is_dir)
    });
    status
}

/// Whether a server's answer for a path means it has no directory there, so a
/// mount below it stands in for one. As `ulib`'s `mounts_stand_in`.
fn mounts_stand_in(code: u64) -> bool {
    code == syscall_abi::FS_ERR_NOT_FOUND || code == syscall_abi::FS_ERR_NOT_A_DIRECTORY || code == NO_FS
}

/// Whether `dir`'s entry `name` is a directory, by an `NP_STAT` of the joined
/// path: what a mount point is where a `bind` of a subtree ends
/// (`ninep_abi::MountKind::Stat`), a local question. `false` when the stat
/// fails. As `ulib`'s `child_is_dir` (the shell keeps its own fs layer).
fn child_is_dir(dir: &str, name: &[u8]) -> bool {
    let d = dir.as_bytes();
    let d = if d.last() == Some(&b'/') { &d[..d.len() - 1] } else { d };
    let mut joined = [0u8; PATH_SIZE];
    let len = d.len() + 1 + name.len();
    if len > joined.len() {
        return false;
    }
    joined[..d.len()].copy_from_slice(d);
    joined[d.len()] = b'/';
    joined[d.len() + 1..len].copy_from_slice(name);
    let Ok(path) = core::str::from_utf8(&joined[..len]) else { return false };
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    let mut info = [0u8; ninep_abi::STAT_INFO_LEN];
    let status = np_dispatch(&r, ninep_abi::NP_STAT, [r.len as u64, 0, 0, 0], &fsp[..r.len], &[], &mut info);
    if status >= FS_ERR_MIN {
        return false;
    }
    let off = ninep_abi::STAT_FLAGS_OFF;
    u32::from_le_bytes([info[off], info[off + 1], info[off + 2], info[off + 3]]) & ninep_abi::STAT_FLAG_DIR != 0
}

/// Whether a mount lies below `path` in this shell's namespace, so a `path`
/// the server lacks is still the mounts' parent (`ninep_abi::MountPoints`).
fn has_mount_below(path: &str) -> bool {
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    !ninep_abi::MountPoints::below(&ns[..nlen], path.as_bytes()).is_empty()
}

/// Reads `path`'s contents into `buf`. Returns the file's *real* size
/// on success (which may exceed `buf.len()` - compare to detect
/// truncation), [`NO_FS`], or a specific `FS_ERR_*` code - same
/// contract as ever, same reasoning as [`fs_list_dir_page`].
fn fs_read_file(path: &str, buf: &mut [u8]) -> u64 {
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    let want = if r.server == syscall_abi::NET_TASK {
        buf.len().min(ninep_abi::NP_REMOTE_CHUNK) as u64
    } else {
        buf.len() as u64
    };
    np_dispatch(
        &r,
        ninep_abi::NP_READ_FILE,
        [r.len as u64, want, 0, 0],
        &fsp[..r.len],
        &[],
        buf,
    )
}

/// Reads up to `buf.len()` bytes of `path` from `offset` for
/// [`spawn_path`]: from the local filesystem server through a grant
/// (`NP_READ`, the path resolved once for up to `NP_READ_MAX` bytes), and
/// anywhere else as [`fs_read_at`] does, inline. Returns the bytes copied
/// (`0` at end of file; fewer than asked is not the end), [`NO_FS`], or an
/// `FS_ERR_*` code. A duplicate of `ulib::fs_read_bulk`'s local case.
fn fs_read_bulk(path: &str, offset: u64, buf: &mut [u8]) -> u64 {
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    if r.server == syscall_abi::CON_TASK || r.server == syscall_abi::NET_TASK {
        return fs_read_at(path, offset, buf);
    }
    let want = buf.len() as u64;
    if syscall4(syscall_abi::GRANT, syscall_abi::FSD_TASK, buf.as_mut_ptr() as u64, want, syscall_abi::GRANT_WRITE) != 0 {
        return syscall_abi::FS_ERROR;
    }
    np_call(ninep_abi::NP_READ, r.tree, [r.len as u64, offset, want, 0], &fsp[..r.len], &[], &mut [])
}

/// Reads up to `buf.len()` bytes of `path` starting at byte `offset`,
/// returning how many were copied (`0` at/past end of file), inline: the
/// reply carries the bytes, 512 at most. Same error space as
/// [`fs_read_file`].
fn fs_read_at(path: &str, offset: u64, buf: &mut [u8]) -> u64 {
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    let want = if r.server == syscall_abi::NET_TASK {
        buf.len().min(ninep_abi::NP_REMOTE_CHUNK) as u64
    } else {
        buf.len() as u64
    };
    np_dispatch(
        &r,
        ninep_abi::NP_READ_AT,
        [r.len as u64, offset, want, 0],
        &fsp[..r.len],
        &[],
        buf,
    )
}


/// Creates or fully overwrites `path` with `data` via the grant/safecopy
/// bulk path (rather than inline in the request, which [`fs_write_file`]'s
/// 512-byte cap bounds): grants `data` to the filesystem server as a
/// `GRANT_READ` buffer - the server `SAFECOPY`s it out during the call -
/// then issues the bulk write. Returns `0` on success, [`NO_FS`], or a
/// specific `FS_ERR_*` code. `data.len()` must be `<= SAFECOPY_MAX`.
/// Zero-length `data` is valid (truncate-to-empty) and skips the grant.
fn fs_write_bulk(path: &str, data: &[u8]) -> u64 {
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    if r.server == syscall_abi::CON_TASK {
        con_write(data); // /dev/cons
        return 0;
    }
    if is_local_net(&r) {
        return syscall_abi::FS_ERROR; // /net is read-only
    }
    if r.server == syscall_abi::NET_TASK {
        // Remote full overwrite: truncate-and-write the first chunk (NP_WRITE),
        // then stream the rest (NP_WRITE_AT). See ulib::fs_write_bulk.
        let first = data.len().min(ninep_abi::NP_REMOTE_CHUNK);
        let st = np_remote(
            &r.endpoint,
            ninep_abi::NP_WRITE,
            [r.len as u64, first as u64, 0, 0],
            &fsp[..r.len],
            &data[..first],
            &mut [],
        );
        if st != 0 {
            return st;
        }
        let mut off = first;
        while off < data.len() {
            let end = (off + ninep_abi::NP_REMOTE_CHUNK).min(data.len());
            let st = np_remote(
                &r.endpoint,
                ninep_abi::NP_WRITE_AT,
                [r.len as u64, off as u64, (end - off) as u64, 0],
                &fsp[..r.len],
                &data[off..end],
                &mut [],
            );
            if st != 0 {
                return st;
            }
            off = end;
        }
        return 0;
    }
    if !data.is_empty() {
        let granted = syscall4(
            syscall_abi::GRANT,
            syscall_abi::FSD_TASK,
            data.as_ptr() as u64,
            data.len() as u64,
            syscall_abi::GRANT_READ,
        );
        if granted != 0 {
            return syscall_abi::FS_ERROR;
        }
    }
    np_call(
        ninep_abi::NP_WRITE,
        r.tree,
        [r.len as u64, data.len() as u64, 0, 0],
        &fsp[..r.len],
        &[],
        &mut [],
    )
}

/// Writes `data` at byte `offset` in `path`, extending the file without
/// rewriting the bytes before `offset` (the FAT32 offset-write
/// primitive), via the grant/safecopy bulk path (`GRANT_READ`). Returns
/// `0`, [`NO_FS`], or an `FS_ERR_*` code. `data.len()` must be
/// `<= SAFECOPY_MAX`. Loop with a rising `offset` to write a file of any
/// size one chunk at a time - see [`cmd_cp`]. Empty `data` is a no-op.
fn fs_write_at(path: &str, offset: u64, data: &[u8]) -> u64 {
    if data.is_empty() {
        return 0;
    }
    let mut fsp = [0u8; FSP_MAX];
    let r = mount_resolve(path, &mut fsp);
    if r.server == syscall_abi::CON_TASK {
        con_write(data); // /dev/cons (offset ignored - the console is a stream)
        return 0;
    }
    if is_local_net(&r) {
        return syscall_abi::FS_ERROR; // /net is read-only
    }
    if r.server == syscall_abi::NET_TASK {
        // Remote: chunk to the inline cap, one NP_WRITE_AT per <=NP_REMOTE_CHUNK
        // at rising offsets. See ulib::fs_write_at.
        let mut off = 0usize;
        while off < data.len() {
            let end = (off + ninep_abi::NP_REMOTE_CHUNK).min(data.len());
            let st = np_remote(
                &r.endpoint,
                ninep_abi::NP_WRITE_AT,
                [r.len as u64, offset + off as u64, (end - off) as u64, 0],
                &fsp[..r.len],
                &data[off..end],
                &mut [],
            );
            if st != 0 {
                return st;
            }
            off = end;
        }
        return 0;
    }
    let granted = syscall4(
        syscall_abi::GRANT,
        syscall_abi::FSD_TASK,
        data.as_ptr() as u64,
        data.len() as u64,
        syscall_abi::GRANT_READ,
    );
    if granted != 0 {
        return syscall_abi::FS_ERROR;
    }
    np_call(
        ninep_abi::NP_WRITE_AT,
        r.tree,
        [r.len as u64, offset, data.len() as u64, 0],
        &fsp[..r.len],
        &[],
        &mut [],
    )
}

/// Task `i`'s scheduler state (`TASK_STATE` syscall) - see [`cmd_ps`].
fn task_state(i: u64) -> u64 {
    syscall(syscall_abi::TASK_STATE, i)
}

/// Task `i`'s name (`argv[0]`) via the `TASK_NAME` syscall, copied into
/// `buf`; returns the number of bytes written (0 if the slot is nameless -
/// an unused slot, or a spawned task that somehow carried no argv). See
/// [`cmd_ps`].
fn task_name(i: u64, buf: &mut [u8]) -> usize {
    let len = syscall4(
        syscall_abi::TASK_NAME,
        i,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    );
    (len as usize).min(buf.len())
}

/// `ps` builtin: one line per scheduler slot, probing indices upward
/// until the kernel answers [`TASK_STATE_INVALID`] (how the slot count
/// is discovered without it leaking into the ABI as a constant). Each
/// line carries the task's name (`argv[0]`, via [`task_name`]) after its
/// state - the servers and init are named by the kernel, spawned commands
/// by the argv they were launched with. A runnable task a core is
/// executing at that instant prints as `running on core N` (since
/// 2026-10-11, `CORE_INFO_TASK_CORE`; this shell is one such task while it
/// runs `ps`), and one waiting its turn as `runnable`: with programs placed
/// on the secondaries the two are different things. Real output, so it
/// goes through the sink (redirectable like any other command's).
fn cmd_ps(out: &mut Output) {
    let mut i = 0u64;
    loop {
        let state = task_state(i);
        if state == TASK_STATE_INVALID {
            break;
        }
        out.put_str("task ");
        out.put_u64_decimal(i);
        if state == TASK_STATE_ZOMBIE {
            // Show the exit code (peeked without reaping) so `ps` says *why*
            // the zombie is holding its slot, before anyone `wait`s on it.
            out.put_str(": exited (code ");
            let code = syscall4(syscall_abi::TASK_EXIT_CODE, i, 0, 0, 0);
            if code == syscall_abi::TASK_NO_EXIT_CODE {
                out.put(b'?');
            } else {
                out.put_u64_decimal(code);
            }
            out.put_str(") - `wait` to collect");
        } else {
            // A runnable task on a core right now is a third state, not a
            // kind of runnable: with programs placed on the secondaries
            // (multi-core step 4(d)) `runnable` alone hid it. This shell is
            // itself one such task while it runs `ps`. Only a task on a
            // core has a core; a runnable one waiting its turn has none.
            let core = if state == TASK_STATE_RUNNABLE {
                syscall_abi::core_of(syscall4(syscall_abi::CORE_INFO, syscall_abi::CORE_INFO_TASK_CORE, i, 0, 0))
            } else {
                None
            };
            if let Some(core) = core {
                out.put_str(": running on core ");
                out.put_u64_decimal(core);
            } else {
                out.put_str(match state {
                    TASK_STATE_UNUSED => ": unused",
                    TASK_STATE_RUNNABLE => ": runnable",
                    TASK_STATE_BLOCKED => ": blocked (waiting)",
                    _ => ": ?",
                });
            }
        }
        // Append the name, when the slot has one (unused slots don't).
        let mut name = [0u8; syscall_abi::TASK_NAME_MAX as usize];
        let n = task_name(i, &mut name);
        if n > 0 {
            out.put_str("  ");
            for &b in &name[..n] {
                out.put(b);
            }
        }
        out.put(CR);
        out.put(LF);
        i += 1;
    }
}

/// Hand-rolled decimal parse (the shell's first numeric argument) - a
/// digit loop, no `core::fmt`, `None` for empty/non-digit input.
fn parse_u64(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut n: u64 = 0;
    for b in s.bytes() {
        if !b.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(n)
}

/// `kill <n>` - destroys another task (the `KILL` syscall). The kernel
/// refuses the protected slots (every one below the first spawnable:
/// the boot shell, idle and the servers), empty slots, and the caller's
/// own slot, each with its own
/// code; [`print_fs_error`]'s task arms carry the messages.
fn cmd_kill(arg: &str) {
    let Some(n) = parse_u64(arg) else {
        print_line("kill: usage: kill <task number> (see ps)");
        return;
    };
    match syscall(syscall_abi::KILL, n) {
        code if code >= FS_ERR_MIN => print_fs_error("kill", code),
        _ => {}
    }
}

/// `fg <n>` - hands the keyboard to task `n` (the `FG` syscall). This
/// shell's own next read then waits until that task exits or is killed
/// (ownership reverts to whoever held it at the `FG`: this shell, on the
/// assumption that it read the command from the keyboard).
/// Ctrl+C intercepted by the kernel whenever a task other than the boot
/// shell owns the keyboard: it TERMINATES a foreground command (the shell
/// that ran it is blocked in a `wait` on it) but DETACHES a `fg`-handed
/// session (its parent is at its own prompt), reverting ownership to the
/// parent without killing the session, which `fg` can resume. `FG` is
/// refused from a task that does not currently own the keyboard.
fn cmd_fg(arg: &str) {
    let Some(n) = parse_u64(arg) else {
        print_line("fg: usage: fg <task number> (see ps)");
        return;
    };
    match syscall(syscall_abi::FG, n) {
        code if code >= FS_ERR_MIN => print_fs_error("fg", code),
        _ => {}
    }
}

/// `wait <n>` - blocks until task `n` dies, then reports its collected
/// exit status (which is also what reaps it: an un-waited exited task
/// holds its slot as a zombie - see `ps`). In the boot shell Ctrl+C
/// interrupts the wait (the task keeps running); in a nested shell it
/// detaches that shell back to its parent (the wait keeps running; the
/// session survives, `fg` resumes it). Any other typing during a wait is
/// discarded, same spirit as typing at a busy foreground job in `sh`.
fn cmd_wait(arg: &str) {
    let Some(n) = parse_u64(arg) else {
        print_line("wait: usage: wait <task number> (see ps)");
        return;
    };
    match syscall(syscall_abi::WAIT, n) {
        WAIT_INTERRUPTED => print_line("wait: interrupted (the task keeps running)"),
        TASK_KILLED_STATUS => {
            reset_after_kill();
            print_str("task ");
            print_u64(n);
            print_line(" was killed");
        }
        code if code >= FS_ERR_MIN => print_fs_error("wait", code),
        status => {
            print_str("task ");
            print_u64(n);
            print_str(" exited with code ");
            print_u64(status);
            print_line("");
        }
    }
}

/// Console-side decimal print (the [`Output`] sink has its own
/// `put_u64_decimal`; this is the same digit loop for the handful of
/// console-only messages that need a number).
fn print_u64(n: u64) {
    let mut out = Output::Console;
    out.put_u64_decimal(n);
}

/// `mount` (no arg) reports what's mounted; `mount -a` performs the
/// mount action. The disk-tools arc (milestone 1) repurposed the bare
/// command to *list*, Unix-style - the mounting action moved to `-a`.
fn cmd_mount(line: &str, arg: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    match arg {
        "" => mount_info(out),
        "-a" => mount_disk(),
        "-r" => cmd_mount_remote(line, cwd, cwd_len, out),
        "-p" => cmd_mount_proc(line, cwd, cwd_len, out),
        "-c" => cmd_mount_con(line, cwd, cwd_len, out),
        "-n" => cmd_mount_net(line, cwd, cwd_len, out),
        _ => cmd_mount_at(line, cwd, cwd_len, out),
    }
}

/// `mount -n <path>` - bind the network server's synthetic `/net` (this machine's
/// network identity as read-only files, cluster Phase 3) at `<path>`. Then `ls
/// <path>` shows `ip`/`mac` and `cat <path>/ip` reads this machine's address. A
/// remote machine's `/net` needs no bind - `cat <remote-mount>/net/ip` reads it
/// (netd's export routes `/net`). Usually `mount -n /net`.
fn cmd_mount_net(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "mount"
    words.next(); // "-n"
    let Some(path_arg) = words.next() else {
        out.put_line("mount: usage: mount -n <path>  (e.g. mount -n /net)");
        return;
    };
    let mut pbuf = [0u8; PATH_SIZE];
    let Some(pl) = resolve_path(cwd_str(cwd, cwd_len), path_arg, &mut pbuf) else {
        out.put_line("mount: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&pbuf[..pl]);
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("mount: <path> must be a path below /");
        return;
    }
    if ns_add(prefix, b"/", ninep_abi::NS_NET_TREE) {
        out.put_str("net mounted at ");
        if let Ok(p) = core::str::from_utf8(prefix) {
            out.put_line(p);
        } else {
            out.put_line("");
        }
    } else {
        out.put_line("mount: path too long or namespace full");
    }
}

/// `mount -c <path>` - bind the console (`cond`, `CON_TASK`) as a writable file at
/// `<path>` (cluster Phase 3 `/dev/cons`). A write to `<path>` then renders on the
/// console; reads are refused (write-only). Usually `mount -c /dev/cons`. A remote
/// machine's console needs no bind here - write `<remote-mount>/dev/cons` and
/// netd's export routes it (so `echo hi > /mnt/a/dev/cons` prints on A's screen).
fn cmd_mount_con(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "mount"
    words.next(); // "-c"
    let Some(path_arg) = words.next() else {
        out.put_line("mount: usage: mount -c <path>  (e.g. mount -c /dev/cons)");
        return;
    };
    let mut pbuf = [0u8; PATH_SIZE];
    let Some(pl) = resolve_path(cwd_str(cwd, cwd_len), path_arg, &mut pbuf) else {
        out.put_line("mount: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&pbuf[..pl]);
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("mount: <path> must be a path below /");
        return;
    }
    if ns_add(prefix, b"/", ninep_abi::NS_CON_TREE) {
        out.put_str("console mounted at ");
        if let Ok(p) = core::str::from_utf8(prefix) {
            out.put_line(p);
        } else {
            out.put_line("");
        }
    } else {
        out.put_line("mount: path too long or namespace full");
    }
}

/// `mount -p <path>` - bind the synthetic `/proc` filesystem (the process table
/// as files, cluster Phase 3) at `<path>` in this shell's namespace. `fsd`
/// auto-mounts `/proc` at the reserved `NS_PROC_TREE` at boot, so this is just a
/// namespace bind (like `mount <n> <path>` for a disk tree). Then `ls <path>`
/// lists `cpus` (how many cores take tasks, since 2026-10-11) and one dir per
/// task slot, and `cat <path>/<n>/state` reads a slot's scheduler
/// state. A remote machine's `/proc` needs no bind here - read it at
/// `<remote-mount>/proc` (netd's export routes it). Usually `mount -p /proc`.
fn cmd_mount_proc(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "mount"
    words.next(); // "-p"
    let Some(path_arg) = words.next() else {
        out.put_line("mount: usage: mount -p <path>  (e.g. mount -p /proc)");
        return;
    };
    let mut pbuf = [0u8; PATH_SIZE];
    let Some(pl) = resolve_path(cwd_str(cwd, cwd_len), path_arg, &mut pbuf) else {
        out.put_line("mount: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&pbuf[..pl]);
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("mount: <path> must be a path below /");
        return;
    }
    if ns_add(prefix, b"/", ninep_abi::NS_PROC_TREE) {
        out.put_str("proc mounted at ");
        if let Ok(p) = core::str::from_utf8(prefix) {
            out.put_line(p);
        } else {
            out.put_line("");
        }
    } else {
        out.put_line("mount: path too long or namespace full");
    }
}

/// `mount -r <host:port> <path>` - remote-mount another machine's 9P export
/// (cluster Phase 1c) into this shell's namespace at `<path>`. A path under
/// `<path>` then resolves to a `NETOP_RMOUNT` round trip through `netd` to
/// `host:port`, so `ls <path>` / `cat <path>/file` read the *remote* machine's
/// disk over TCP - the pivot to distributed. The binding is per-task and
/// inherited by spawned commands, exactly like every other namespace change.
///
/// **Authenticated in both directions.** `netd` signs the request with this
/// machine's private key and verifies the exporter's signed reply against the
/// key it holds for the address dialled, so BOTH machines need an
/// `/etc/cluster/` identity and each must list the other in `authorized`. A
/// missing local line for the dialled host fails here, before a packet leaves.
/// `host` is a dotted-quad IPv4 (name resolution is a later nicety); `port`
/// defaults to 564 ([`ninep_abi::NP_NET_PORT`]) if omitted.
fn cmd_mount_remote(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "mount"
    words.next(); // "-r"
    let (Some(hostport), Some(path_arg)) = (words.next(), words.next()) else {
        out.put_line("mount: usage: mount -r <host:port> <path>  (both machines need /etc/cluster keys)");
        return;
    };
    // Split host[:port] on the ':' byte; default port NP_NET_PORT (564). Byte
    // scanning (not `split`/`rsplit_once`) keeps the PIE relocation-safe - a
    // char-pattern search emits an R_AARCH64_ABS64 against a core lookup table
    // (see docs/processes.md).
    let hb = hostport.as_bytes();
    let colon = {
        let mut idx = None;
        let mut i = 0;
        while i < hb.len() {
            if hb[i] == b':' {
                idx = Some(i);
            }
            i += 1;
        }
        idx
    };
    let (host, port) = match colon {
        Some(c) => {
            // Byte slices (not `&hostport[..c]`): str range-indexing inserts a
            // UTF-8 char-boundary check whose panic path pulls in core's
            // formatting tables and breaks the PIE link (R_AARCH64_ABS64) - the
            // same relocation trap docs/processes.md warns about.
            let h = core::str::from_utf8(&hb[..c]).unwrap_or("");
            let p = core::str::from_utf8(&hb[c + 1..]).unwrap_or("");
            match parse_u64(p) {
                Some(pn) if pn <= u16::MAX as u64 => (h, pn as u16),
                _ => {
                    out.put_line("mount: bad port");
                    return;
                }
            }
        }
        None => (hostport, ninep_abi::NP_NET_PORT),
    };
    let Some(ip) = netaddr::parse_ip(host.as_bytes()) else {
        out.put_line("mount: <host> must be a dotted-quad IPv4 (e.g. 10.0.2.2)");
        return;
    };
    let mut pbuf = [0u8; PATH_SIZE];
    let Some(pl) = resolve_path(cwd_str(cwd, cwd_len), path_arg, &mut pbuf) else {
        out.put_line("mount: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&pbuf[..pl]);
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("mount: <path> must be a path below /");
        return;
    }
    // Remote binding target: [ip:4][port:2 LE][remote-root]. The root is "/"
    // (the remote export serves its whole boot mount).
    let mut target = [0u8; ninep_abi::NS_ENDPOINT_LEN + 1];
    target[0..4].copy_from_slice(&ip);
    target[4..6].copy_from_slice(&port.to_le_bytes());
    target[6] = b'/';
    if ns_add(prefix, &target, ninep_abi::NS_REMOTE_TREE) {
        // NOT "(cluster-key auth)". The shell does not choose the mechanism -
        // netd does, per frame, from whether this machine has an /etc/cluster/id
        // to sign with - so naming one here was a restatement of a fact owned
        // elsewhere, and it drifted: a two-node run whose wire carried five
        // SIGNED frames and zero MAC'd ones still printed "cluster-key auth".
        // netd already logs which identity it holds at boot; the shell reports
        // only what it did.
        out.put_str("remote-mounted at ");
        if let Ok(p) = core::str::from_utf8(prefix) {
            out.put_line(p);
        } else {
            out.put_line("");
        }
    } else {
        out.put_line("mount: path too long or namespace full");
    }
}

/// `cpu <host:port> <command...>` - remote execution (the Plan 9 `cpu` model):
/// run `<command>` on the remote machine and print its output here. It runs on
/// the remote's CPU using the *remote's* resources (its `/bin`, its disk), with
/// this machine's namespace bound at `/host` so it can read *our* files too.
/// Authenticated: the request is signed with this machine's key and the remote
/// resolves the calling user through its own `/etc/passwd`. Output past the
/// one-message cap is pulled in chunks (`NETOP_RUN_MORE`), bounded by `netd`'s
/// run buffer. E.g. `cpu 10.0.2.10:564 ls /`.
fn cmd_cpu(line: &str, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "cpu"
    let Some(hostport) = words.next() else {
        out.put_line("cpu: usage: cpu <host:port> <command...>  (e.g. cpu 10.0.2.10:564 ls /)");
        return;
    };
    // Split host[:port] on the ':' byte (PIE-safe byte scan, see cmd_mount_remote).
    let hb = hostport.as_bytes();
    let mut colon = None;
    let mut i = 0;
    while i < hb.len() {
        if hb[i] == b':' {
            colon = Some(i);
        }
        i += 1;
    }
    let (host, port) = match colon {
        Some(c) => {
            let h = core::str::from_utf8(&hb[..c]).unwrap_or("");
            let p = core::str::from_utf8(&hb[c + 1..]).unwrap_or("");
            match parse_u64(p) {
                Some(pn) if pn <= u16::MAX as u64 => (h, pn as u16),
                _ => {
                    out.put_line("cpu: bad port");
                    return;
                }
            }
        }
        None => (hostport, ninep_abi::NP_NET_PORT),
    };
    let Some(ip) = netaddr::parse_ip(host.as_bytes()) else {
        out.put_line("cpu: <host> must be a dotted-quad IPv4 (e.g. 10.0.2.10)");
        return;
    };
    // The command = the remaining words joined by single spaces (spacing is
    // irrelevant; the remote re-splits on spaces into argv).
    let mut cmd = [0u8; 256];
    let mut cl = 0usize;
    for w in words {
        if cl > 0 && cl < cmd.len() {
            cmd[cl] = b' ';
            cl += 1;
        }
        for &b in w.as_bytes() {
            if cl < cmd.len() {
                cmd[cl] = b;
                cl += 1;
            }
        }
    }
    if cl == 0 {
        out.put_line("cpu: usage: cpu <host:port> <command...>");
        return;
    }
    // NETOP_RUN request: [op][ip:4][port:2 LE][pad:2][command line]. Sent to the
    // local network server, which does the remote round trip and returns the
    // command's output.
    let mut req = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    req[0..8].copy_from_slice(&syscall_abi::NETOP_RUN.to_le_bytes());
    req[8..12].copy_from_slice(&ip);
    req[12..14].copy_from_slice(&port.to_le_bytes());
    let base = 16usize;
    let n = cl.min(req.len() - base);
    req[base..base + n].copy_from_slice(&cmd[..n]);
    let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
    let packed = syscall4(
        syscall_abi::MSG_CALL,
        syscall_abi::NET_TASK,
        req.as_ptr() as u64,
        (base + n) as u64,
        reply.as_mut_ptr() as u64,
    );
    if packed >= FS_ERR_MIN {
        out.put_line("cpu: could not reach the network server");
        return;
    }
    let rlen = ((packed & 0xffff_ffff) as usize).min(reply.len());
    for &b in &reply[..rlen] {
        out.put(b);
    }
    // Pull the rest of the output in chunks (netd delivers one MSG_MAX_LEN chunk
    // per NETOP_RUN_MORE; an empty reply = end of stream). This lifts `cpu`
    // output past one message. Bounded loop as a safety net.
    let mut more = [0u8; 8];
    more[0..8].copy_from_slice(&syscall_abi::NETOP_RUN_MORE.to_le_bytes());
    for _ in 0..8 {
        let packed = syscall4(
            syscall_abi::MSG_CALL,
            syscall_abi::NET_TASK,
            more.as_ptr() as u64,
            8,
            reply.as_mut_ptr() as u64,
        );
        if packed >= FS_ERR_MIN {
            break;
        }
        let n = ((packed & 0xffff_ffff) as usize).min(reply.len());
        if n == 0 {
            break; // end of stream
        }
        for &b in &reply[..n] {
            out.put(b);
        }
    }
}

/// `mount <partition> <path>` - mount the disk's Nth partition and make it
/// visible at `<path>` in this shell's namespace (cluster Phase 0 multi-mount).
/// `fsd` mounts the partition (`FSOP_MOUNT_AT`) and returns its tree id, an
/// existing tree if the partition is already mounted (even tree 0, `/`
/// itself); we `bind` `<path>` onto that tree's root. A path under `<path>`
/// then resolves to that filesystem - a **second disk visible alongside** the
/// boot mount at `/`, which the old single-mount model physically couldn't
/// express. Per-task, like every namespace change.
fn cmd_mount_at(line: &str, cwd: &[u8; CWD_SIZE], cwd_len: usize, out: &mut Output) {
    let mut words = line.split_whitespace();
    words.next(); // "mount"
    let (Some(idx_arg), Some(path_arg)) = (words.next(), words.next()) else {
        out.put_line("mount: usage: `mount` | `mount -a` | `mount <partition> <path>` | `mount -r <host:port> <path>`");
        return;
    };
    let Some(index) = parse_u64(idx_arg) else {
        out.put_line("mount: <partition> must be a number (0, 1, ...)");
        return;
    };
    let mut pbuf = [0u8; PATH_SIZE];
    let Some(pl) = resolve_path(cwd_str(cwd, cwd_len), path_arg, &mut pbuf) else {
        out.put_line("mount: path too long");
        return;
    };
    let prefix = strip_trailing_slash(&pbuf[..pl]);
    if prefix.len() < 2 || prefix[0] != b'/' {
        out.put_line("mount: <path> must be a path below /");
        return;
    }
    // fsd mounts the partition into a tree and returns the tree id (a small
    // number < FS_ERR_MIN; an error is >= FS_ERR_MIN).
    let tree = fs_call(syscall_abi::FSOP_MOUNT_AT, [index, 0, 0, 0], &[], &[], &mut []);
    if tree == MOUNT_ALREADY {
        // A partition already mounted comes back as its existing tree, so
        // this means only that every tree slot is taken.
        out.put_line("mount: every mount slot is in use");
        return;
    }
    if tree == NO_FS {
        out.put_line("mount: no such partition, no filesystem on it, or `/` not mounted yet (`mount -a` first)");
        return;
    }
    if tree >= FS_ERR_MIN {
        print_fs_error("mount", tree);
        return;
    }
    if !ns_add(prefix, b"/", tree as u8) {
        out.put_line("mount: path too long or namespace full");
    }
}

/// Whether the mounted filesystem cannot model permissions - anything but ext2
/// today. Used by `login` to say out loud that the account database is
/// unprotected here (FAT32/exFAT record no mode, so `fsd` lets every access
/// through and `/etc/shadow` is world-writable however it was chmod'd at build
/// time). `false` when nothing is mounted: the root-session fallback covers it.
/// Whether the mounted filesystem CANNOT enforce permissions - the question
/// behind login's warning.
///
/// Two things this deliberately does not do any more. It no longer compares the
/// format NAME against `"ext2"`: whether modes are enforced is `fsd`'s to
/// answer, and a name comparison would raise a false alarm for the next
/// filesystem that models them. And it no longer treats every non-zero status
/// as "enforced": that folded `NO_FS` - which at boot means "`fsd` has not
/// finished mounting yet" - into the reassuring answer.
///
/// There is no retry here, and that is the fix rather than an omission: `login`
/// now calls this only AFTER `read_account_file`, whose own bounded `NO_FS`
/// retry exists for exactly this race. By the time we ask, `fsd` has answered
/// something. Waiting twice for one race would be two budgets to keep in step.
pub(crate) fn mounted_fs_unprotected() -> bool {
    let mut info = [0u8; 48];
    match fs_call(syscall_abi::FSOP_MOUNT_INFO, [0; 4], &[], &[], &mut info) {
        0 => {}
        // Nothing is mounted, so there is no filesystem to make a claim about -
        // and no /etc/shadow either. `login` says "no /etc/passwd" for itself,
        // which is the louder and more accurate message.
        syscall_abi::NO_FS => return false,
        // Anything else: we asked and cannot tell. A guarantee we cannot
        // confirm should announce its absence, which is what this warning is.
        _ => return true,
    }
    let flags = u64::from_le_bytes([
        info[16], info[17], info[18], info[19], info[20], info[21], info[22], info[23],
    ]);
    flags & syscall_abi::MOUNT_FLAG_ENFORCES_MODES == 0
}

/// `mount` with no argument: every mount this shell can see, one line each.
/// First `/`, the root mount (tree 0, `FSOP_MOUNT_INFO`): its format, its
/// partition's first sector and the disk's capacity, or that nothing is
/// mounted. Then each binding in this shell's namespace, in the order it was
/// made, with the path it is bound at. Until 2026-11-07 this printed the root
/// alone, so on the Pi a working `mount 0 /mnt/boot` could not be seen except
/// at its own path (`docs/ROADMAP.md`, Pi item 1).
///
/// The root line keeps its words up to the disk's size, which the rigs read
/// (`scripts/test-sd.py`, `test-blank-disk.py`, `test-probe-ioerr.py`,
/// `test-volume-bound.py`); ` on /` follows.
fn mount_info(out: &mut Output) {
    match mount_info_of(0) {
        None => out.put_line("nothing mounted (run `mount -a` to mount the disk)"),
        Some(Err(())) => out.put_line("mount: unexpected return"),
        Some(Ok(info)) => {
            let part_lba = u64::from_le_bytes([
                info[0], info[1], info[2], info[3], info[4], info[5], info[6], info[7],
            ]);
            let capacity = u64::from_le_bytes([
                info[8], info[9], info[10], info[11], info[12], info[13], info[14], info[15],
            ]);
            out_bytes(out, mount_info_name(&info));
            out.put_str(" mounted at partition LBA ");
            out.put_u64_decimal(part_lba);
            // 512-byte sectors -> MiB is sectors / 2048.
            out.put_str(" (disk ");
            out.put_u64_decimal(capacity);
            out.put_str(" sectors, ");
            out.put_u64_decimal(capacity / 2048);
            out.put_line(" MiB) on /");
        }
    }
    let mut ns = [0u8; syscall_abi::NS_MAX as usize];
    let nlen = get_ns(&mut ns);
    ninep_abi::for_each_binding(&ns[..nlen], |tree, prefix, target| {
        match tree {
            ninep_abi::NS_NET_TREE => out.put_str("the network server's /net"),
            ninep_abi::NS_CON_TREE => out.put_str("the console"),
            ninep_abi::NS_REMOTE_TREE if target.len() >= ninep_abi::NS_ENDPOINT_LEN => {
                out.put_str("remote ");
                let mut text = [0u8; netaddr::IP_TEXT_MAX];
                let n = netaddr::format_ip(&[target[0], target[1], target[2], target[3]], &mut text);
                out_bytes(out, &text[..n]);
                out.put(b':');
                out.put_u64_decimal(u16::from_le_bytes([target[4], target[5]]) as u64);
                out_bytes(out, &target[ninep_abi::NS_ENDPOINT_LEN..]);
            }
            // A `bind` within the root mount: tree 0, the subtree it stands
            // for. Tree 0 bound at `/` is the root's own partition (`mount 1
            // /mnt/root` on disk.img binds tree 0), so it is named below.
            0 if target != b"/" => {
                out.put_str("bind of ");
                out_bytes(out, target);
            }
            _ => match mount_info_of(tree as u64) {
                Some(Ok(info)) => {
                    out_bytes(out, mount_info_name(&info));
                    if tree != ninep_abi::NS_PROC_TREE {
                        out.put_str(" mounted at partition LBA ");
                        out.put_u64_decimal(u64::from_le_bytes([
                            info[0], info[1], info[2], info[3], info[4], info[5], info[6], info[7],
                        ]));
                    }
                }
                // Another shell's `unmount` emptied the tree under this binding.
                None => out.put_str("nothing (unmounted since it was bound)"),
                Some(Err(())) => out.put_str("mount: unexpected return"),
            },
        }
        out.put_str(" on ");
        out_bytes(out, prefix);
        out.put_line("");
    });
}

/// `FSOP_MOUNT_INFO` for `tree`: the reply payload, `None` when nothing is
/// mounted there, `Err` for any other answer. Payload: partition_lba (u64),
/// capacity_sectors (u64), flags (u64), then the format name as ASCII to the
/// end. Zero-initialised, so the name ends at a 0.
fn mount_info_of(tree: u64) -> Option<Result<[u8; 48], ()>> {
    let mut info = [0u8; 48];
    match fs_call(syscall_abi::FSOP_MOUNT_INFO, [tree, 0, 0, 0], &[], &[], &mut info) {
        0 => Some(Ok(info)),
        NO_FS => None,
        _ => Some(Err(())),
    }
}

/// The format name in a [`mount_info_of`] payload (from byte 24, after the
/// flags word).
fn mount_info_name(info: &[u8; 48]) -> &[u8] {
    let end = info[24..].iter().position(|&b| b == 0).map_or(info.len(), |e| e + 24);
    &info[24..end]
}

fn out_bytes(out: &mut Output, bytes: &[u8]) {
    for &b in bytes {
        out.put(b);
    }
}

/// `mount -a` - mounts the disk's filesystem, rescanning the USB ports for a
/// storage device that attached after boot if the disk the kernel holds has
/// none. The Parallels workflow: a passed-through stick appears a few seconds
/// after the VM starts, later than the kernel's boot-time scan - boot, wait a
/// moment, type `mount -a`, and the disk commands come alive.
///
/// One request (`FSOP_MOUNT`): the server mounts what the kernel holds, and if
/// that gives nothing and nothing is mounted, has the kernel rescan and install
/// a found stick in its place, then mounts that. An unmountable boot-time
/// device (e.g. `make run`'s FAT16 vvfat disk) never blocks a later USB stick
/// from becoming the disk. The shell made the rescan itself until 2026-10-19
/// (the `MOUNT` syscall, on the server's word that nothing was mounted); the
/// kernel answers it to the server alone now, the one task that knows.
fn mount_disk() {
    match fs_call(syscall_abi::FSOP_MOUNT, [0; 4], &[], &[], &mut []) {
        0 => print_line("mounted - disk commands available"),
        MOUNT_ALREADY => print_line("mount: a filesystem is already mounted"),
        MOUNT_NO_DEVICE => {
            print_line("mount: no USB storage device found (see the kernel log; is the stick attached to the VM?)")
        }
        // Whether a stick was found and installed is the kernel's line just
        // above (`usb-msd block device installed`); one code covers both.
        NO_FS => print_line("mount: no mountable filesystem (on the disk, or on the USB stick if the kernel just installed one; see the server's log line)"),
        syscall_abi::FS_ERR_IO => print_line("mount: the disk answered with an I/O error; it was not replaced by a USB stick"),
        syscall_abi::BLOCK_ERR_DENIED => print_line("mount: the kernel refused the server's USB rescan (the server lacks CAP_BLOCK)"),
        _ => print_line("mount: unexpected return"),
    }
}

/// `unmount` - drops every disk filesystem the server has mounted, `/` and
/// any `mount <n> <path>` partitions (FSOP_UNMOUNT), so the disk can be
/// reformatted or a different volume mounted; files open on them answer
/// `NO_FS` from then on. The kernel's block device is untouched; `mount -a`
/// re-probes and remounts it. The disk-tools arc, milestone 1.
///
/// Also removes this shell's own bindings to partition trees: a binding
/// holds a bare tree number, and a later `mount <n>` may put another
/// partition in that slot, which the stale path would then reach. Only
/// this shell's namespace (and what its later children inherit); another
/// shell's bindings stay until a per-tree generation exists (roadmap).
fn cmd_unmount() {
    match fs_call(syscall_abi::FSOP_UNMOUNT, [0; 4], &[], &[], &mut []) {
        0 => {
            ns_drop_partition_trees();
            print_line("unmounted")
        }
        NO_FS => print_line("unmount: nothing was mounted"),
        _ => print_line("unmount: unexpected return"),
    }
}

/// `erase disk` - zeroes the disk's first sectors (`FSOP_ERASE`), wiping the
/// partition table and any filesystem metadata near the start so the disk can
/// be freshly partitioned. Requires the literal argument `disk` as a guard
/// against an accidental bare `erase`, and refuses while a filesystem is
/// mounted. Disk-tools milestone 2. **Destructive.** Must be a builtin, not a
/// `/bin` program: it runs when nothing is mounted, which is exactly when
/// `/bin` can't be read to load a program.
fn cmd_erase(arg: &str) {
    if arg != "disk" {
        print_line("erase: usage: `erase disk` (wipes the start of the disk; unmount first; destructive)");
        return;
    }
    match fs_call(syscall_abi::FSOP_ERASE, [0; 4], &[], &[], &mut []) {
        0 => print_line("erased - disk start wiped; run `partition` next"),
        MOUNT_ALREADY => print_line("erase: a filesystem is mounted - run `unmount` first"),
        MOUNT_NO_DEVICE => print_line("erase: no disk device"),
        // The driver declined (`BLOCK_ERR_PROTECTED` through fsd): nothing
        // failed, so it is not called an I/O error (since 2026-11-11).
        syscall_abi::FS_ERR_READ_ONLY => print_declined("erase"),
        _ => print_line("erase: I/O error"),
    }
}

/// A disk command's line for a write the disk's driver declined
/// (`FS_ERR_READ_ONLY` from `erase`, `partition` or `format`): the one
/// spelling for the three. It names both causes the kernel has, since the
/// status does not say which; the kernel's own log does.
fn print_declined(command: &str) {
    print_str(command);
    print_line(": read-only: the disk's driver does not write there (an SD card's firmware partition or write-protect switch)");
}

/// `partition [fat32|exfat|ext2]` - writes a single-partition MBR spanning the
/// disk (`FSOP_PARTITION`), tagging the partition with the given type byte
/// (default fat32). Refuses while a filesystem is mounted. The partition is
/// left unformatted - `format` (a later milestone) lays a filesystem into it.
/// Disk-tools milestone 2. **Destructive** (overwrites the partition table).
/// A builtin for the same reason as `erase`.
fn cmd_partition(arg: &str) {
    let type_byte: u64 = match arg {
        "" | "fat32" => 0x0C,
        "exfat" => 0x07,
        "ext2" | "linux" => 0x83,
        _ => {
            print_line("partition: usage: `partition [fat32|exfat|ext2]` (default fat32; unmount first)");
            return;
        }
    };
    match fs_call(syscall_abi::FSOP_PARTITION, [type_byte, 0, 0, 0], &[], &[], &mut []) {
        0 => print_line("partitioned - one MBR partition spanning the disk (unformatted; use `format` next)"),
        MOUNT_ALREADY => print_line("partition: a filesystem is mounted - run `unmount` first"),
        MOUNT_NO_DEVICE => print_line("partition: no disk device"),
        syscall_abi::FS_ERR_NOT_SUPPORTED => print_line("partition: the disk holds a GPT, which this would not replace - run `erase disk` first"),
        syscall_abi::FS_ERR_READ_ONLY => print_declined("partition"),
        _ => print_line("partition: disk too small or I/O error"),
    }
}

/// `format [fat32|exfat|ext2]` - lays a fresh filesystem into the disk's first
/// partition (`FSOP_FORMAT`); FAT32, exFAT, and ext2 are all supported.
/// Refuses while a filesystem is mounted; the partition must already exist
/// (`partition` first). Disk-tools milestone 3. **Destructive.** A builtin for
/// the same reason as `erase`/`partition`.
fn cmd_format(arg: &str) {
    let fstype: u64 = match arg {
        "" | "fat32" => syscall_abi::FMT_FAT32,
        "exfat" => syscall_abi::FMT_EXFAT,
        "ext2" => syscall_abi::FMT_EXT2,
        _ => {
            print_line("format: usage: `format [fat32|exfat|ext2]` (unmount first)");
            return;
        }
    };
    match fs_call(syscall_abi::FSOP_FORMAT, [fstype, 0, 0, 0], &[], &[], &mut []) {
        0 => print_line("formatted - run `mount -a`, then `ls`"),
        MOUNT_ALREADY => print_line("format: a filesystem is mounted - run `unmount` first"),
        MOUNT_NO_DEVICE => print_line("format: no disk device"),
        FS_ERR_NOT_FOUND => print_line("format: no MBR partition to format - run `partition` first (a GPT disk is not formatted here)"),
        syscall_abi::FS_ERR_READ_ONLY => print_declined("format"),
        _ => print_line("format: the partition is too small, or an I/O error occurred"),
    }
}

/// `exit` builtin. This boot-loaded shell is task 0, which the kernel
/// refuses to let exit (it's the one task that ever receives keyboard
/// input - if it died, nothing could type again this boot), so for this
/// program the command always reports the refusal. The builtin exists
/// anyway because a *replacement* program someone writes and spawns
/// (see docs/processes.md) genuinely can exit - and the syscall wrapper
/// here is the reference for how.
/// `exit`/`logout`: end the current login session. The shell itself never
/// exits (it's task 0 - the sole keyboard owner - so a real `EXIT` is refused);
/// instead this signals `main`'s outer loop, which restores root identity
/// (`SET_ID` back to the saved root) and re-prompts login. A fresh login starts
/// a clean session (new env, home cwd), so nothing leaks between users.
fn cmd_exit(env: &mut Env) {
    env.logout = true;
}

/// `shutdown`/`poweroff` (mode `POWER_OFF`) and `halt` (mode `POWER_HALT`).
/// A **builtin**, not a `/bin` program, deliberately: you must be able to
/// power the machine down even with no disk mounted (exactly when `/bin`
/// can't be read), the same reasoning as `erase`/`partition`/`format`. The
/// `POWER` syscall doesn't return on success (the kernel powers off or
/// halts), so reaching the line after it means an unrecognized mode.
fn cmd_power(mode: u64) {
    print_line(if mode == syscall_abi::POWER_HALT {
        "halting..."
    } else {
        "shutting down..."
    });
    syscall(syscall_abi::POWER, mode);
    // Only reached if the kernel rejected the mode (it doesn't return
    // otherwise) - shouldn't happen from here, but report rather than hang.
    print_line("power: not supported");
}

/// The 1-argument syscalls this program used before phase 3c - a thin
/// wrapper over [`syscall4`] with the unused arguments zeroed.
#[inline(always)]
fn syscall(number: u64, arg0: u64) -> u64 {
    syscall4(number, arg0, 0, 0, 0)
}

#[inline(always)]
fn syscall4(number: u64, arg0: u64, arg1: u64, arg2: u64, arg3: u64) -> u64 {
    let ret: u64;
    unsafe {
        asm!(
            "svc #0",
            inout("x0") arg0 => ret,
            in("x1") arg1,
            in("x2") arg2,
            in("x3") arg3,
            in("x8") number,
            options(nostack),
        );
    }
    ret
}

/// Blocks until a byte is available - see `main`'s loop for why this
/// replaced a busy-poll around the non-blocking `TRY_READ_CHAR` syscall
/// (still available in `syscall-abi` for any caller that genuinely wants
/// non-blocking semantics; this program just isn't one anymore).
fn read_char() -> u8 {
    syscall(syscall_abi::READ_CHAR, 0) as u8
}

fn putc(byte: u8) {
    con_write(&[byte]);
}

/// Writes `bytes` into this task's session terminal (SSH step 7d,
/// docs/roadmap/roadmap-terminals.md, decision T1): `TERM_WRITE` takes what
/// fits, and waits for room, answering 0, when nothing does. A refusal
/// ends the write, as there is nowhere else to put it.
fn term_write(bytes: &[u8]) {
    let mut off = 0;
    while off < bytes.len() {
        let r = syscall4(syscall_abi::TERM_WRITE, bytes[off..].as_ptr() as u64, (bytes.len() - off) as u64, 0, 0);
        if r >= syscall_abi::FS_ERR_MIN {
            return;
        }
        off += r as usize;
    }
}

/// Route output to the console server (task `CON_TASK`) as batched
/// `DSPOP_WRITE` messages, rather than one `PUTC` syscall per byte. The
/// console server owns the steady-state console (it renders to a
/// framebuffer, or forwards to the kernel's byte-stream console); this
/// is the client half of moving the console out of the kernel.
///
/// Falls back to the kernel's own console (`PUTC`) whenever the call
/// fails - most importantly when there's no console server this boot
/// (`TASK_ERR_NO_SUCH_TASK`), but also on any other reserved-band error -
/// so output always reaches *a* console. Longer strings are split into
/// `FS_DATA_MAX` chunks; each carries a 768-byte reply buffer (the
/// `MSG_CALL` ABI's fixed reply size), the one real stack cost here.
fn con_write(bytes: &[u8]) {
    // A task on a session's terminal writes there; the console server is
    // the console's alone (terminal 0).
    if syscall4(syscall_abi::TERMINAL, 0, 0, 0, 0) != 0 {
        term_write(bytes);
        return;
    }
    let payload_off = ninep_abi::NP_REQ_PAYLOAD as usize;
    let mut off = 0;
    while off < bytes.len() {
        let n = (bytes.len() - off).min(syscall_abi::FS_DATA_MAX as usize);
        let mut req = [0u8; ninep_abi::NP_REQ_PAYLOAD as usize + syscall_abi::FS_DATA_MAX as usize];
        req[0..8].copy_from_slice(&ninep_abi::NP_WRITE_FILE.to_le_bytes());
        // tree (a8) and path_len (a16) stay 0; data_len at a1 (offset 24).
        req[24..32].copy_from_slice(&(n as u64).to_le_bytes());
        req[payload_off..payload_off + n].copy_from_slice(&bytes[off..off + n]);
        let mut reply = [0u8; syscall_abi::MSG_MAX_LEN as usize];
        let r = syscall4(
            syscall_abi::MSG_CALL,
            syscall_abi::CON_TASK,
            req.as_ptr() as u64,
            (payload_off + n) as u64,
            reply.as_mut_ptr() as u64,
        );
        if r >= syscall_abi::FS_ERR_MIN {
            for &b in &bytes[off..off + n] {
                syscall(syscall_abi::PUTC, b as u64);
            }
        }
        off += n;
    }
}

fn wfe() {
    unsafe {
        asm!("wfe", options(nomem, nostack, preserves_flags));
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        wfe();
    }
}
