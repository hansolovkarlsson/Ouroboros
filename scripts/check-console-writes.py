#!/usr/bin/env python3
"""Every console write in userland routes by terminal (SSH step 7d,
docs/roadmap/roadmap-terminals.md, decision T1).

A program's console output goes to the console server by a MSG_CALL to
CON_TASK, but on a session's terminal it must go into that terminal's output
by TERM_WRITE instead, or a session's output lands on the board's console.
Five Rust copies of that write exist (ulib, the shell, hello, args, pong) and
one C copy (libc's file.c), and each asks TERMINAL first. A new copy that
forgets is the defect this catches: every source file under ulib/, libc/ and
programs/ that sends a MSG_CALL to CON_TASK must also ask TERMINAL. The
servers are exempt: they are loaded at boot onto the console and never run on
a session's terminal.

It refuses too if it finds fewer copies than it knows exist, so a pattern
that stopped matching cannot pass by matching nothing, and its self-test runs
the rule on a file that forgets, which must be refused.
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DIRS = ("ulib", "libc", "programs")
EXEMPT = os.path.join("programs", "servers") + os.sep
# A MSG_CALL whose target is CON_TASK, in Rust (`syscall_abi::MSG_CALL,
# syscall_abi::CON_TASK`, across lines) or C (`SYS_MSG_CALL, CON_TASK`).
CALL = re.compile(r"MSG_CALL\s*,\s*(?:syscall_abi::|abi::)?CON_TASK\b")
ASKS = re.compile(r"(?:syscall_abi::|abi::)TERMINAL\b|\bSYS_TERMINAL\b")
KNOWN = 6


def problems_in(path, text):
    if CALL.search(text) and not ASKS.search(text):
        return [f"{path}: sends console output to CON_TASK without asking TERMINAL first"]
    return []


def self_test():
    forgets = "let r = syscall4(\n    syscall_abi::MSG_CALL,\n    syscall_abi::CON_TASK,\n    req, len, reply);"
    asks = "if syscall4(syscall_abi::TERMINAL, 0, 0, 0, 0) != 0 { return; }\n" + forgets
    c_forgets = "long r = __os_syscall4(SYS_MSG_CALL, CON_TASK, (long)req, n, (long)reply);"
    assert problems_in("x.rs", forgets), "a Rust write that forgets was not refused"
    assert not problems_in("x.rs", asks), "a Rust write that asks was refused"
    assert problems_in("x.c", c_forgets), "a C write that forgets was not refused"
    assert not problems_in("x.c", "if (__os_syscall1(SYS_TERMINAL, 0)) {}\n" + c_forgets), "a C write that asks was refused"


def main() -> int:
    self_test()
    print("check-console-writes self-test: ok")
    problems, found = [], 0
    for top in DIRS:
        for dirpath, dirnames, filenames in os.walk(os.path.join(ROOT, top)):
            dirnames[:] = [d for d in dirnames if d not in ("target", "third_party")]
            for name in filenames:
                if not name.endswith((".rs", ".c")):
                    continue
                path = os.path.join(dirpath, name)
                rel = os.path.relpath(path, ROOT)
                if rel.startswith(EXEMPT):
                    continue
                with open(path, errors="replace") as f:
                    text = f.read()
                if CALL.search(text):
                    found += 1
                problems += problems_in(rel, text)
    if found < KNOWN:
        problems.append(f"found {found} console write(s) outside the servers, fewer than the {KNOWN} known: "
                        "has the pattern stopped matching?")
    for p in problems:
        print(f"FAIL {p}")
    if problems:
        return 1
    print(f"check-console-writes: {found} console write(s) outside the servers, each asks TERMINAL")
    return 0


if __name__ == "__main__":
    sys.exit(main())
