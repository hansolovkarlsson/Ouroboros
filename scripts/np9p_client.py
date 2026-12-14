#!/usr/bin/env python3
r"""A minimal host-side client for Ouroboros's 9P-over-TCP export (cluster
Phase 1). Speaks the length-delimited `ninep-abi` frame to a netd export
listener (default guest port 564, reached via a SLIRP hostfwd) so you can read a
guest's filesystem over TCP from the host - the "foreign observer" that verifies
the export gateway (docs/roadmap/roadmap-cluster-phase1.md).

Usage:
    python3 scripts/np9p_client.py <host> <port> readdir <path>
    python3 scripts/np9p_client.py <host> <port> read    <path> [offset] [want]
    python3 scripts/np9p_client.py <host> <port> cat     <path>          # the whole file, its bytes alone, to stdout
    python3 scripts/np9p_client.py <host> <port> stat    <path>
    python3 scripts/np9p_client.py <host> <port> mv      <src> <dst>
    python3 scripts/np9p_client.py <host> <port> run     <command>
    python3 scripts/np9p_client.py <host> <port> noverb  <path> [verb]
    python3 scripts/np9p_client.py <host> <port> session <path>          # readdir+stat+read on ONE connection
    python3 scripts/np9p_client.py <host> <port> keyed <path>            # the same on a KEYED session (AUTHNP04)
    python3 scripts/np9p_client.py <host> <port> session-gate [hold_s]  # the step-4 checks, PASS/FAIL each
    python3 scripts/np9p_client.py <host> <port> fid-gate [path] [data_path]  # the step-5/6 checks: open/fstat/clunk, and pread to EOF, on a session
    python3 scripts/np9p_client.py <host> <port> path-gate              # the path verbs end to end on a scratch file, plus the console and /net arms
    python3 scripts/np9p_client.py <host> <port> keyed-gate [data_path] [user]  # session-auth step 6: the export keys a session, and refuses every forgery by closing
    python3 scripts/np9p_client.py <host> <port> impersonate-gate <stage>  # user-keys step 0: an authorized peer claims users it has no credential for (ext2 image)

The key a reply must carry is the dev node's at the address dialled, from
scripts/mkclusterkeys.py's tables (loopback is node-a, QEMU's hostfwd; a
two-VM rig's machine B, also on loopback, needs `--peer=node-b`). An
address no dev node has, a board on a home network say, is refused until
`--peer=<node>` names the node that is there.

Every request is SIGNED with a per-machine Ed25519 key: the auth header is
`[magic:8][nonce:16][name:32][pubkey:32][sig:64]` in front of the NP message,
signed over `domain-tag || nonce || name || np`, where `name` is the user the
request is made on behalf of. The exporter looks the offered public key up in
its `/etc/cluster/authorized` and refuses one it does not list.

The shared `\CLUSTER.KEY` this used to MAC with authenticates nothing any more.
`--legacy-mac` still builds a frame in that retired format, because proving the
guest refuses one requires being able to send one.

e.g. after `make run-image-9p`:
    python3 scripts/np9p_client.py localhost 5640 readdir /
    python3 scripts/np9p_client.py localhost 5640 read /EFI/ORBS/INIT.CFG
    python3 scripts/np9p_client.py localhost 5640 readdir / --sign=nobody      # -> refused (unauthorized key)
    python3 scripts/np9p_client.py localhost 5640 readdir / --legacy-mac       # -> refused (retired format)
    python3 scripts/np9p_client.py localhost 5640 read /etc/shadow --user user # -> refused (permissions)
    python3 scripts/np9p_client.py localhost 5641 stat /HELLO.TXT --peer=host --user user --password=user  # AUTHNP05, a user credential
    python3 scripts/np9p_client.py localhost 5641 stat /HELLO.TXT --peer=host --user user --password=user --cred-misbehave=other-export  # -> refused
    python3 scripts/np9p_client.py localhost 5640 noverb /                     # -> FS_ERR_NO_SUCH_VERB (NP_PWRITE)
    python3 scripts/np9p_client.py localhost 5640 noverb / 0x10c               # -> served: NP_STAT (the control)
"""
import hashlib
import hmac
import os
import socket
import struct
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import x25519_ref  # noqa: E402  RFC 7748's ladder, asserted against its vectors on load

# ninep-abi verb numbers (NP_BASE = 0x100).
NP_BASE = 0x100
NP_READDIR = NP_BASE + 0
NP_READ_FILE = NP_BASE + 1
NP_READ = NP_BASE + 2
NP_MV = NP_BASE + 9
NP_STAT = NP_BASE + 12
STAT_INFO_LEN = 27   # ninep-abi STAT_INFO_LEN; the NP_STAT result record
NP_WRITE_FILE = NP_BASE + 11
NP_WRITE_AT = NP_BASE + 4
NP_READ_AT = NP_BASE + 10
# The rest of the path verbs, spelled for `path-gate` (step 6 of
# docs/roadmap/roadmap-fid-verbs.md folded the fid verbs into the export's one
# dispatch, so every path verb now runs through a preamble that fold touched).
NP_WRITE = NP_BASE + 3
NP_TOUCH = NP_BASE + 5
NP_MKDIR = NP_BASE + 6
NP_RMDIR = NP_BASE + 7
NP_RM = NP_BASE + 8
NP_CHMOD = NP_BASE + 13
NP_OPEN = NP_BASE + 15  # a0 = OPEN_* flags, a1 = path length - the REVERSE of every other path verb
NP_PREAD = NP_BASE + 16  # a0 = fid, a1 = offset, a2 = count: no path at all. Served on a session since step 6 (2026-09-12)
NP_PWRITE = NP_BASE + 17  # a0 = fid: no path at all. Not served by the guest export yet (step 7)
NP_FSTAT = NP_BASE + 18  # a0 = fid
NP_CLUNK = NP_BASE + 19  # a0 = fid
OPEN_READ = 1  # ninep-abi OPEN_READ
# The most data one remote read carries: what a client asks per NP_PREAD and
# what the export caps a reply at. The fid gate's data check reads a file
# LONGER than this through a fid, so the rising offset is exercised and not
# just the first chunk.
NP_REMOTE_CHUNK = 512
NP_SESSION = NP_BASE + 0x21  # open a session on this connection (Decision 3, 2026-09-07)
# NOT syscall-abi's FS_ERR_MIN, and no longer named as if it were. This is a
# deliberately LOOSE host-side floor - 'anything in the top 64 is an error' -
# which is safe here and is what lets REPLY_UNVERIFIED (1 << 64) compare as an
# error. It carried the ABI name until 2026-09-05 and was invisible to
# check-wire-constants only because its spelling `(1 << 64) - 64` happens not
# to match the parser's `- 1 - N` idiom. That is luck, not design: the real
# FS_ERR_MIN is now a CHECKED constant, so a name collision here would compare
# a loose sentinel against the ABI and fail for a reason nobody would enjoy
# diagnosing. Renamed so it cannot.
ERR_BAND_FLOOR = (1 << 64) - 64
FS_ERR_AUTH = (1 << 64) - 1 - 30  # u64::MAX - 30
# The two statuses a SEALED post-authentication refusal can carry. They became
# worth naming when the exporter started signing that refusal: before, every
# client rejected the 12-byte unsealed denial on length and reported AUTH
# FAILED, so these values could not reach a caller at all.
NO_FS = (1 << 64) - 1 - 1  # u64::MAX - 1: no filesystem mounted (transient)
FS_ERR_NOT_FOUND = (1 << 64) - 1 - 2  # u64::MAX - 2: definitively absent

# NOT a wire value: what `recv_reply` returns when THIS CLIENT would not trust
# the reply it got - the exporter's signature did not verify against the key we
# expect for the host we dialled. Distinct from FS_ERR_AUTH because those are
# opposite failures, and reporting both as "AUTH FAILED" made this script agree
# with whatever the reader already believed. A negative control that cannot tell
# "the export refused me" from "I refused the export" proves neither.
# Deliberately ONE PAST the u64 range: it can never collide with a status the
# wire can carry, and it still compares `>= ERR_BAND_FLOOR`, so every existing
# "is this an error?" branch in this script keeps treating it as one instead of
# falling through to the success path or raising a TypeError.
REPLY_UNVERIFIED = 1 << 64
# `cat`: bytes a request (the export's FS_DATA_MAX), and the most it reads
# before calling a file that does not end a failure.
CAT_CHUNK = 512
CAT_MAX = 16 << 20

# Cluster auth wire constants (ninep-abi).
#
# The RETIRED shared-key format, kept only so `--legacy-mac` can build a frame
# the guest must refuse. It is not a format this client speaks any more.
RETIRED_MAC_MAGIC = int.from_bytes(b"AUTHNP02", "big")
NP_AUTH_MAGIC_SIGNED = int.from_bytes(b"AUTHNP03", "big")  # the per-machine-keypair format
NP_RUN = NP_BASE + 0x20  # remote execution (`cpu`)
NP_PUBKEY_LEN = 32
NP_SIG_LEN = 64
# A sanity ceiling on a DECLARED reply length, so recv_reply cannot be made to
# allocate on a number the peer chose. Deliberately NOT a mirror of ninep-abi's
# NP_FRAME_MAX (a little over 2 KB): a defensive bound only has to be finite and
# comfortably above real traffic, and mirroring the exact constant would add
# two more hand-copied ABI values (NP_NET_MAX and NP_FRAME_MAX) for no gain:
# a round 64 KiB couples to nothing and still refuses the 4 GiB case this
# exists for.
MAX_DECLARED_REPLY = 64 * 1024
# Signature DOMAIN TAGS - must match ninep-abi's SIG_DOMAIN_* byte for byte.
# They keep a signature made in one role from verifying in the other: without
# them a captured reply signature is structurally a valid request signature from
# the same key.
SIG_DOMAIN_REQUEST = b"ouroboros-cluster-request-v1\0"
SIG_DOMAIN_REPLY = b"ouroboros-cluster-reply-v1\0"

# Keyed sessions (ninep-abi's normative block, "Keyed sessions"; step 4 of
# docs/roadmap/roadmap-session-auth.md). Declared here ahead of step 5, which
# uses them, so check-wire-constants.py pins them from the step that defines them.
NP_AUTH_MAGIC_KEYED = int.from_bytes(b"AUTHNP04", "big")
NP_SEQ_LEN = 8
NP_KEYED_TAG_LEN = 32
NP_AUTH_HDR_KEYED = 8 + NP_SEQ_LEN + NP_KEYED_TAG_LEN
NP_EPHEMERAL_LEN = 32
NP_SESSION_KEY_LEN = 32
SIG_DOMAIN_SESSION = b"ouroboros-cluster-session-v1\0"
SIG_DOMAIN_EPHEMERAL_C = b"ouroboros-cluster-eph-c-v1\0"
SIG_DOMAIN_EPHEMERAL_E = b"ouroboros-cluster-eph-e-v1\0"

NP_NONCE_LEN = 16
NP_NAME_LEN = 32  # requesting user's name, NUL-padded - ninep-abi NP_NAME_LEN
NP_AUTH_HDR_SIGNED = 8 + NP_NONCE_LEN + NP_NAME_LEN + NP_PUBKEY_LEN + NP_SIG_LEN

# User credentials (ninep-abi's normative block, "User credentials"; step 5 of
# docs/roadmap/roadmap-user-keys.md). Declared here ahead of step 6, which
# uses them, so check-wire-constants.py pins them from the step that defines them.
NP_AUTH_MAGIC_USER = int.from_bytes(b"AUTHNP05", "big")
NP_CRED_KIND_LEN = 2
NP_CRED_LEN_LEN = 2
NP_CRED_HDR_LEN = NP_CRED_KIND_LEN + NP_CRED_LEN_LEN
NP_CRED_KIND_USER_SIG = 1
NP_CRED_USER_SIG_LEN = 64
NP_CRED_MAX = NP_CRED_USER_SIG_LEN
NP_AUTH_HDR_USER_MAX = NP_AUTH_HDR_SIGNED + NP_CRED_HDR_LEN + NP_CRED_MAX
NP_MSG_HASH_LEN = 64
NP_USER_SIG_PREFIX_LEN = NP_NONCE_LEN + NP_NAME_LEN + NP_PUBKEY_LEN + NP_PUBKEY_LEN + NP_MSG_HASH_LEN  # caller, then export
SIG_DOMAIN_USER = b"ouroboros-cluster-user-v1\0"
SIG_DOMAIN_REQUEST_CRED = b"ouroboros-cluster-credreq-v1\0"
# The user key's derivation. The client alone derives one (from --password);
# the server only verifies against a registered public key.
SIG_DOMAIN_USERKEY = b"ouroboros-cluster-userkey-v1\0"
USERKEY_ITERATIONS = 210_000
REALM_MAX = 32

# The seed this client signs with. Signing is no longer opt-in: it is the only
# format the guest accepts.
#
# THIS SCRIPT IS THE FOREIGN OBSERVER. A signer that shares none of the guest's
# code - Python against Rust - agreeing about a format neither can quietly
# redefine, is the only thing that can show the verifier is right rather than
# merely self-consistent.
# The dev nodes, by the SHORT NAME an `authorized` line carries, mapped to the
# seed label `mkclusterkeys.py` actually derives that node's key from.
#
# This map exists because the short name is the one a person reaches for, and
# passing it raw produced a control THAT COULD NOT FAIL FOR ITS STATED REASON:
# `--peer=node-b` derived sha256(b"node-b"), a key belonging to no machine in the
# cluster, so the run printed REPLY NOT VERIFIED whether or not the client checks
# the key for the address it dialled - it would print the same thing against an
# exporter that accepted ANY authorized signature, which is exactly the bug the
# control is meant to catch. Only a real other node's key distinguishes "a key I
# authorize" from "the key for the host I asked".
DEV_PEER_LABELS = {
    "node-a": "ouroboros-dev-node-a",
    "node-b": "ouroboros-dev-node-b",
    "host": "ouroboros-dev-host-peer",
    "intruder": "ouroboros-dev-intruder",  # impersonate-gate's hostile peer; no machine
}

SIGN_LABEL = DEV_PEER_LABELS["host"]
SIGN_KEY = None  # derived in main() from SIGN_LABEL, or --sign=<label>

# The retired shared key, set ONLY by `--legacy-mac[=<key>]`. When set, this
# client sends an old-format frame instead of a signed one - the flag day's
# negative control, and nothing else.
LEGACY_MAC_KEY = None


def dev_seed(label):
    """The same fixed dev seeds scripts/mkclusterkeys.py derives its keys from."""
    return hashlib.sha256(label.encode()).digest()


_ED_REFERENCE = None


def load_ed_reference():
    """The Ed25519 reference, which asserts itself against RFC 8032 when loaded.

    Memoized: loading it re-runs those self-assertions, which are two full
    pure-Python signatures. Once is the point (it proves the reference before
    anything trusts it); once PER FRAME made `dial` and `serve`, which issue
    several ops each, needlessly slow.
    """
    global _ED_REFERENCE
    if _ED_REFERENCE is None:
        import importlib.util
        import os.path
        here = os.path.dirname(os.path.abspath(__file__))
        spec = importlib.util.spec_from_file_location("edref", os.path.join(here, "gen-sign-vectors.py"))
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _ED_REFERENCE = mod
    return _ED_REFERENCE


# WHICH USER this client claims to be. The key authenticates the machine; the
# name says who on it is asking, and the guest resolves it through its OWN
# /etc/passwd - so a name it does not know is refused outright. Overridden with
# `--user <name>`; `root` keeps the pre-identity behaviour.
USER = b"root"

# The public key this client expects the EXPORTER to sign its replies with -
# i.e. the key for the host being dialled. `main()` finds it by the ADDRESS
# dialled (`peer_by_address`), as netd's client does with
# `clusterkeys::find_by_ip`: a board at 192.168.77.3 is node-b. Before
# 2026-12-14 it was node-a unless `--peer=` said otherwise, so reading board B
# without the flag failed as "reply was not verified", which reads like an
# attack and was a missing flag. A loopback address is a QEMU hostfwd, taken
# as node-a, the one guest of every single-guest rig; a two-VM rig's machine B
# is reached through loopback too and needs `--peer=node-b`. `--peer=<label>`
# overrides the lookup, including with a wrong key, to prove the check bites.
# The lookup is made when a signed reply is first checked (`peer_key()`), so
# an op that checks none (`--legacy-mac`) never needs it. A module importing
# this file and not calling `main()` gets node-a, as before.
#
# Held as a LABEL and derived on demand. Deriving it is a scalar multiplication
# in pure Python, and loading the reference runs its RFC 8032 self-check first -
# together about a second, which used to be paid by every invocation including
# `np9p_client.py` with no arguments at all. It is only ever needed to verify a
# SIGNED reply, so an unsigned run (and a usage error) now pays nothing.
PEER_LABEL = DEV_PEER_LABELS["node-a"]
# Set by `main()` with PEER_LABEL None when no flag names the peer: the host
# whose node `peer_key()` looks up.
DIAL_HOST = None
_PEER_KEY = None



def peer_by_address(host):
    """The dev node whose key a reply from `host` must carry: the one
    `scripts/mkclusterkeys.py` places at its address, on QEMU's wire or the
    boards'. Read from that script's own tables (DEV_PEERS, DEV_NETS), not a
    copy, and parsed rather than imported, which would load and assert the
    Ed25519 reference on every run. A loopback address is node-a (a QEMU
    hostfwd; a two-VM rig's B needs --peer). An address with no node, or
    with more than one, is refused:
    guessing one is the trap this replaced."""
    import ast
    import os.path
    try:
        ip = socket.getaddrinfo(host, None, socket.AF_INET)[0][4][0]
    except OSError as exc:
        sys.exit(f"{host}: cannot resolve ({exc})")
    if ip.startswith("127."):
        return "node-a"
    here = os.path.dirname(os.path.abspath(__file__))
    tree = ast.parse(open(os.path.join(here, "mkclusterkeys.py")).read())
    at = {}
    for node in tree.body:
        if not (isinstance(node, ast.Assign) and len(node.targets) == 1
                and isinstance(node.targets[0], ast.Name)):
            continue
        name = node.targets[0].id
        if name == "DEV_PEERS":
            for n, a, _, _ in ast.literal_eval(node.value):
                at.setdefault(a, set()).add(n)
        elif name == "DEV_NETS":
            # The QEMU wire's table is built from DEV_PEERS; each other wire
            # is a literal.
            for v in node.value.values:
                if isinstance(v, ast.Dict):
                    for n, a in ast.literal_eval(v).items():
                        at.setdefault(a, set()).add(n)
    names = at.get(ip, set())
    if len(names) != 1:
        what = "no dev node" if not names else f"more than one dev node ({', '.join(sorted(names))})"
        sys.exit(f"{host} ({ip}): {what} at this address in mkclusterkeys.py; "
                 f"name the node whose key the reply must carry with --peer=<node>")
    return names.pop()


def peer_key():
    """The expected exporter public key, derived once, on first use."""
    global _PEER_KEY, PEER_LABEL
    if _PEER_KEY is None:
        if PEER_LABEL is None:
            PEER_LABEL = DEV_PEER_LABELS[peer_by_address(DIAL_HOST)]
        _PEER_KEY = load_ed_reference().public_key(dev_seed(PEER_LABEL))
    return _PEER_KEY


# Status codes worth NAMING in output. A probe that prints a bare
# 0xffffffffffffffd8 makes the reader do the arithmetic that the bug was about.
#
# BUILT FROM THE MODULE CONSTANTS, not from repeated literals. `check-wire-
# constants.py` parses `^NAME = ...` lines and pins those against Rust; a literal
# inside a dict body is invisible to it, so a code that moved would be caught in
# the constant and NOT in the table - and this probe would then print a
# confidently wrong name for the very status it exists to make honest.
FS_ERROR = (1 << 64) - 1
FS_ERR_READ_ONLY = (1 << 64) - 1 - 29  # u64::MAX - 29
FS_ERR_NOT_SUPPORTED = (1 << 64) - 1 - 31  # u64::MAX - 31: this filesystem cannot model it (chmod on FAT32)
FS_ERR_PERM = (1 << 64) - 1 - 32  # u64::MAX - 32
FS_ERR_NO_SUCH_VERB = (1 << 64) - 1 - 39  # u64::MAX - 39: no arm for that verb
FS_ERR_BUSY = (1 << 64) - 1 - 40  # u64::MAX - 40: the export's session budget is spent
STATUS_NAMES = {
    FS_ERROR: "FS_ERROR",
    NO_FS: "NO_FS",
    FS_ERR_NOT_FOUND: "FS_ERR_NOT_FOUND",
    FS_ERR_READ_ONLY: "FS_ERR_READ_ONLY",
    FS_ERR_AUTH: "FS_ERR_AUTH",
    FS_ERR_NOT_SUPPORTED: "FS_ERR_NOT_SUPPORTED",
    FS_ERR_PERM: "FS_ERR_PERM",
    FS_ERR_NO_SUCH_VERB: "FS_ERR_NO_SUCH_VERB",
    FS_ERR_BUSY: "FS_ERR_BUSY",
}


def status_name(status):
    """`FS_ERR_NO_SUCH_VERB` for a known code, else the raw value."""
    return STATUS_NAMES.get(status, f"0x{status:x}")


def build_frame(verb, tree, params, payload):
    # The bare NP message: [verb u64][tree u64][a0..a3 u64][payload].
    hdr = struct.pack("<Q", verb) + struct.pack("<Q", tree)
    for i in range(4):
        hdr += struct.pack("<Q", params[i] if i < len(params) else 0)
    return hdr + payload


def served(status):
    """Whether a status is an answer rather than a refusal: below the error
    band (which REPLY_UNVERIFIED sits above, so it reads as a refusal too)."""
    return status < ERR_BAND_FLOOR


# The request shapes the gates spell more than once, built in ONE place each.
# NP_OPEN's word order is the reverse of every other path verb's (a0 = flags,
# a1 = path length), and the host peer's self-test caught that swapped once
# already; a gate that opened with the words swapped would report the export
# broken for the wrong reason. `pb` is the path as bytes.
def open_frame(pb, flags=OPEN_READ):
    return build_frame(NP_OPEN, 0, [flags, len(pb)], pb)


def stat_frame(pb):
    return build_frame(NP_STAT, 0, [len(pb)], pb)


def read_at_frame(pb, offset, want):
    # read/read_at take the result window in a2, the offset in a1.
    return build_frame(NP_READ_AT, 0, [len(pb), offset, want], pb)


def signed_frame(np_msg, seed, user=None):
    """[u32 len][magic:8][nonce:16][name:32][pubkey:32][sig:64][np]

    The signature covers SIG_DOMAIN_REQUEST || nonce || name || np - the same
    bytes the retired MAC covered, after a domain tag that keeps a reply
    signature from being replayed as a request one. The public
    key travels in the frame the way SSH offers one; the exporter decides whether
    that key is authorized BEFORE it verifies anything.
    """
    nonce, name, public = header_fields(seed, user)
    return signed_body(NP_AUTH_MAGIC_SIGNED, SIG_DOMAIN_REQUEST, seed, nonce, name, public, np_msg)


def header_fields(seed, user=None):
    """(nonce, NUL-padded name, public key): the fields both signed formats
    open with, made one way."""
    user = USER if user is None else user
    if len(user) > NP_NAME_LEN:
        sys.exit(f"user name too long (max {NP_NAME_LEN})")
    return os.urandom(NP_NONCE_LEN), user.ljust(NP_NAME_LEN, b"\0"), load_ed_reference().public_key(seed)


def signed_body(magic, tag, seed, nonce, name, public, rest):
    """[u32 len][magic:8][nonce:16][name:32][pubkey:32][sig:64][rest], the
    signature `seed`'s over tag || nonce || name || rest; and the nonce."""
    sig = load_ed_reference().sign(seed, tag + nonce + name + rest)
    # ASSERTED, NOT ASSUMED. `NP_PUBKEY_LEN` and `NP_SIG_LEN` are two of the
    # names check-wire-constants.py compares against ninep-abi, and until these
    # lines existed this function built its header by concatenation and consulted
    # neither - so a reported disagreement could be "fixed" by editing a constant
    # no code reads, turning the check green over an unchanged frame.
    assert len(public) == NP_PUBKEY_LEN, "public key is not NP_PUBKEY_LEN bytes"
    assert len(sig) == NP_SIG_LEN, "signature is not NP_SIG_LEN bytes"
    body = struct.pack("<Q", magic) + nonce + name + public + sig + rest
    return struct.pack("<I", len(body)) + body, nonce


# USER CREDENTIALS (step 6 of docs/roadmap/roadmap-user-keys.md), transcribed
# from ninep-abi's normative block, "User credentials". The key derivation is
# written HERE, from the spec, and not borrowed from mkclusterkeys.py: this
# client is the third implementation of it (Risk 5), and only an independent
# one can disagree with the other two.
#
# `--password=<pw>` makes every request AUTHNP05, credentialed for `--user` in
# `--realm` (the public dev realm by default).
DEV_REALM = b"ouroboros-dev"
REALM = DEV_REALM
PASSWORD = None
_USER_SEEDS = {}


def user_seed(name, password, realm=None):
    """A user's Ed25519 seed: the first 32 bytes of PBKDF2-HMAC-SHA-512 over
    SIG_DOMAIN_USERKEY || len(realm):1 || realm || len(name):1 || name, at
    USERKEY_ITERATIONS. Memoized, since one is about 0.2s here."""
    realm = REALM if realm is None else realm
    if not 1 <= len(realm) <= REALM_MAX or not all(0x21 <= c <= 0x7e for c in realm):
        sys.exit(f"realm {realm!r} breaks the realm rule (1 to {REALM_MAX} bytes, 0x21 to 0x7e)")
    if not 1 <= len(name) <= NP_NAME_LEN:
        sys.exit(f"user name {name!r} cannot carry a user key (1 to {NP_NAME_LEN} bytes)")
    k = (name, password, realm)
    if k not in _USER_SEEDS:
        salt = SIG_DOMAIN_USERKEY + bytes([len(realm)]) + realm + bytes([len(name)]) + name
        _USER_SEEDS[k] = hashlib.pbkdf2_hmac("sha512", password, salt, USERKEY_ITERATIONS, 64)[:32]
    return _USER_SEEDS[k]


# `--cred-misbehave=<mode>`: send a credential a correct export must REFUSE,
# each mode wrong in exactly ONE way, so each is a check that the export binds
# that one thing (the server's self-test runs every one, and step 8 aims them
# at netd's export). The plan's four (Decision 8, step 6) are wrong-key,
# other-name, other-machine and other-nonce/other-message (a credential lifted
# from another request); other-export is the review's amendment; the last four
# are the block's and the machine signature's own rules.
#   wrong-key      the right bytes, signed with the key of another password
#   other-name     the signed input names `guest`, the header the real user
#   other-machine  the signed input carries another dev machine's key
#   other-export   the signed input carries another export's key
#   other-nonce    the signed input carries another nonce (lifted)
#   other-message  the signed input hashes another message (lifted)
#   unknown-kind   kind 9, a kind no implementation knows
#   bad-length     kind 1 with a 63-byte credential
#   old-tag        the MACHINE signature made under AUTHNP03's tag
#   relabel        an honest AUTHNP05 frame with its magic changed to AUTHNP03
CRED_MODES = ("wrong-key", "other-name", "other-machine", "other-export", "other-nonce",
              "other-message", "unknown-kind", "bad-length", "old-tag", "relabel")
CRED_MISBEHAVE = None
# The default of every `password` and `cred_mode` parameter: "as the flags
# say". None means none: an uncredentialed request, an honest credential.
# Were None the default, no caller could ask for either once a flag was set.
FROM_FLAGS = object()


_DEV_MEMBER_KEYS = None


def other_member(*not_these):
    """A dev machine's public key that is none of `not_these`: the field an
    `other-machine` or `other-export` credential signs, wrong and still a
    real cluster member's key. The server's self-test asks the same function,
    so its witness checks the one key the frame was made with. The keys are
    memoized, each a scalar multiplication here."""
    global _DEV_MEMBER_KEYS
    if _DEV_MEMBER_KEYS is None:
        ed = load_ed_reference()
        _DEV_MEMBER_KEYS = [ed.public_key(dev_seed(l)) for l in DEV_PEER_LABELS.values()]
    return next(k for k in _DEV_MEMBER_KEYS if k not in not_these)


def other_nonce(nonce):
    """The nonce an `other-nonce` credential signs: the frame's own with every
    bit flipped. Derived, not random, so the server's self-test can recompute
    it and show the credential wrong in that one field (its witness)."""
    return bytes(b ^ 0xFF for b in nonce)


def user_sig_input(nonce, name, caller, export, msg_hash):
    """SIG_DOMAIN_USER || nonce || name || caller's key || export's key ||
    SHA-512(NP message), the bytes a kind-1 credential signs."""
    prefix = nonce + name + caller + export + msg_hash
    assert len(prefix) == NP_USER_SIG_PREFIX_LEN, "user signature input is not NP_USER_SIG_PREFIX_LEN"
    return SIG_DOMAIN_USER + prefix


def credentialed_frame(np_msg, seed, password, user=None, mode=None):
    """[u32 len][magic:8][nonce:16][name:32][pubkey:32][sig:64]
    [kind:2][clen:2][credential][np]

    The credential is the USER's signature (a key derived from `password`)
    over user_sig_input, where the export's key is the key expected for the
    host dialled (`peer_key()`, the one the reply is checked against). The
    machine signature covers SIG_DOMAIN_REQUEST_CRED || nonce || name || the
    block || np. `mode` is one of CRED_MODES, or None for an honest frame."""
    ed = load_ed_reference()
    user = USER if user is None else user
    nonce, name, public = header_fields(seed, user)
    export = peer_key()
    in_nonce, in_name, in_caller, in_export, in_msg = nonce, name, public, export, np_msg
    if mode in ("other-machine", "other-export"):
        # A dev machine that is neither end, so the field is wrong and still a
        # real cluster member's key.
        other = other_member(public, export)
        if mode == "other-machine":
            in_caller = other
        else:
            in_export = other
    elif mode == "other-name":
        in_name = b"guest".ljust(NP_NAME_LEN, b"\0")
    elif mode == "other-nonce":
        in_nonce = other_nonce(nonce)
    elif mode == "other-message":
        in_msg = np_msg + b"\0"
    useed = user_seed(user, password + b"-wrong" if mode == "wrong-key" else password)
    cred = ed.sign(useed, user_sig_input(in_nonce, in_name, in_caller, in_export,
                                         hashlib.sha512(in_msg).digest()))
    assert len(cred) == NP_CRED_USER_SIG_LEN, "credential is not NP_CRED_USER_SIG_LEN bytes"
    kind = 9 if mode == "unknown-kind" else NP_CRED_KIND_USER_SIG
    if mode == "bad-length":
        cred = cred[:NP_CRED_USER_SIG_LEN - 1]
    block = struct.pack("<HH", kind, len(cred)) + cred
    assert len(block) - len(cred) == NP_CRED_HDR_LEN
    tag = SIG_DOMAIN_REQUEST if mode == "old-tag" else SIG_DOMAIN_REQUEST_CRED
    magic = NP_AUTH_MAGIC_SIGNED if mode == "relabel" else NP_AUTH_MAGIC_USER
    return signed_body(magic, tag, seed, nonce, name, public, block + np_msg)


def legacy_mac_frame(np_msg, key, user=None):
    """Build a frame in the RETIRED shared-key MAC format (`AUTHNP02`).

    Kept ONLY so the flag day has a negative control: the guest must refuse
    this, and a test that cannot produce an old frame cannot show that it does.
    Nothing here builds one by default.

    `[u32 len][magic:8][nonce:16][name:32][mac:32][np]`, where
    `mac = HMAC-SHA256(key, nonce || name || np)`.
    """
    nonce = os.urandom(NP_NONCE_LEN)
    user = USER if user is None else user
    if len(user) > NP_NAME_LEN:
        sys.exit(f"user name too long (max {NP_NAME_LEN})")
    name = user.ljust(NP_NAME_LEN, b"\0")
    mac = hmac.new(key, nonce + name + np_msg, hashlib.sha256).digest()
    auth = struct.pack("<Q", RETIRED_MAC_MAGIC) + nonce + name + mac
    body = auth + np_msg
    return struct.pack("<I", len(body)) + body, nonce


def recv_reply(sock, nonce, peer_key=None):
    # The server frames [u32 len][sig:64][status u64][data] then FINs
    # (reply-auth). Verify the signature against the nonce WE sent before
    # trusting a byte; a failure (tamper, or an unauthorized peer) -> refusal.
    # READ EXACTLY WHAT THE FRAME SAYS, rather than to EOF.
    #
    # The reply is `[u32 len][sig:64][status u64][data]`, so its length is on
    # the wire and the server's FIN was never NEEDED to know where it ends -
    # only convenient. Waiting for one is what makes this client unable to talk
    # to an export that keeps the connection open between requests, which is
    # what a fid SESSION is (decision 3, docs/roadmap/roadmap-fid-verbs.md): it would
    # block here forever on a reply it had already received in full.
    #
    # Landed on its own, and BEFORE any session exists, because it is a no-op
    # against today's FIN-closing export - the bytes and the parse are
    # identical, only the stopping condition changes - and it is required under
    # every option for the wire signal that is still undecided.
    # BOUNDED, because `flen` comes off the wire BEFORE any signature is
    # checked. Reading to EOF was inherently bounded by the peer closing;
    # reading a DECLARED length is not, and `sock.recv(n)` allocates n bytes -
    # so `len = 0xFFFFFFFF` would attempt a 4 GiB allocation on the first call.
    # This script is the foreign observer for a security boundary, and one that
    # the observed party can hang or exhaust is a poor witness.
    #
    # ONE bound, and the per-read `min(...)` below is loop shape rather than a
    # second one: the declared-length check runs first and uses the same 64 KiB
    # figure, so the per-call cap can never limit anything it has not already
    # limited. Calling that defence-in-depth would be describing a guard that
    # cannot fire.
    def read_exactly(n):
        out = b""
        while len(out) < n:
            chunk = sock.recv(min(n - len(out), 65536))
            if not chunk:
                break  # EOF - let the caller report a short reply
            out += chunk
        return out

    buf = read_exactly(4)
    if len(buf) < 4:
        raise RuntimeError(f"short reply ({len(buf)} bytes)")
    (flen,) = struct.unpack("<I", buf[:4])
    if flen > MAX_DECLARED_REPLY:
        raise RuntimeError(
            f"reply header declares {flen} bytes, far beyond anything this "
            f"protocol produces (cap {MAX_DECLARED_REPLY}) - refusing to read it")
    buf += read_exactly(flen)
    if len(buf) < 4 + flen:
        raise RuntimeError(
            f"truncated reply: header says {flen} bytes, got {len(buf) - 4}")
    body = buf[4:4 + flen]
    # The reply is signed, and it must verify against the key expected for the
    # HOST WE DIALLED, not against any key we happen to authorize. Accepting the
    # latter would authenticate "some cluster member" rather than "the machine
    # I asked".
    #
    # A body too short to hold a signature is not a mangled reply, it is the
    # DENIAL shape: the export refuses an unauthorized request with a bare
    # `[len=8][FS_ERR_AUTH]` and no signature, because it has nothing to sign
    # with on behalf of a caller it just rejected. Confirmed on the wire: 12
    # bytes total. So report the export's refusal, not ours.
    #
    # A hostile middlebox could truncate a real reply into this shape and make
    # us print "refused" for something else. That costs a diagnostic, not a
    # trust decision - both paths refuse the reply either way.
    if len(body) < NP_SIG_LEN + 8:
        return FS_ERR_AUTH, b""
    sig, np = body[:NP_SIG_LEN], body[NP_SIG_LEN:]
    if peer_key is None or not load_ed_reference().verify(peer_key, SIG_DOMAIN_REPLY + nonce + np, sig):
        return REPLY_UNVERIFIED, b""
    (status,) = struct.unpack("<Q", np[:8])
    return status, np[8:]


def request_frame(np_msg, user=None, seed=None, password=FROM_FLAGS, cred_mode=FROM_FLAGS):
    """The frame EVERY request goes out as: signed, or - when `--legacy-mac`
    asked for the negative control - the retired MAC format the export must
    refuse. One builder, because `Session.op` grew its own send path with only
    the signed arm, so `session ... --legacy-mac` sent a properly signed frame
    and printed a success for a refusal it never asked for (review of #123)."""
    if LEGACY_MAC_KEY is not None:
        return legacy_mac_frame(np_msg, LEGACY_MAC_KEY, user=user)
    # `seed`: sign as a DIFFERENT machine, for the one check that must reach
    # the export's unauthorized-key refusal on a session.
    seed = SIGN_KEY if seed is None else seed
    # A password, given here or by `--password`, makes the request AUTHNP05.
    password = PASSWORD if password is FROM_FLAGS else password
    if password is not None:
        return credentialed_frame(np_msg, seed, password, user=user,
                                  mode=CRED_MISBEHAVE if cred_mode is FROM_FLAGS else cred_mode)
    return signed_frame(np_msg, seed, user=user)


def one_op(host, port, np_msg, timeout=10):
    """Run one authenticated NP op over a fresh export connection; return (status, data)."""
    frame, nonce = request_frame(np_msg)
    with socket.create_connection((host, port), timeout=timeout) as s:
        s.sendall(frame)
        status, data = recv_reply(s, nonce, peer_key=peer_key())
    return status, data


def run_op(host, port, command, timeout=10):
    """Send an NP_RUN (`cpu`) frame and return the export's RAW reply bytes.

    Not `one_op`: a remote-run reply is an output STREAM, not a framed
    `[len][sig][status][data]`, so there is nothing to parse or verify - the
    caller gets exactly what crossed the wire. That is what makes this usable as
    a probe: a refusal on this path is a human-readable line, and comparing the
    line two different machines send is how you check that an unauthenticated
    caller cannot tell them apart.

    `--legacy-mac` is REFUSED here rather than supported. The export cannot peek
    the verb of a retired frame - it does not parse that format at all - so it
    answers with a *framed* reply whichever verb was inside, and this function
    would print those bytes raw, as binary. The retired-format control belongs
    on the fs path, where the reply is decoded and the refusal is legible.
    """
    if LEGACY_MAC_KEY is not None:
        sys.exit("run: --legacy-mac has no readable answer on this path (the "
                 "export replies to a retired frame with a framed status, not "
                 "text); use it with readdir/read/stat instead")
    cmd = command.encode()
    # a0 = command-line length; a1/a2 would be the caller's endpoint for the
    # /host namespace import (cluster Phase 4b), which a host peer does not
    # offer - it exports nothing back - so they stay zero and the command runs
    # with the remote's own namespace only.
    np_msg = build_frame(NP_RUN, 0, [len(cmd), 0, 0, 0], cmd)
    # request_frame, so `--password` and `--cred-misbehave` reach NP_RUN too:
    # Decision 7's run is the one a credential has to open.
    frame, _nonce = request_frame(np_msg)
    out = b""
    with socket.create_connection((host, port), timeout=timeout) as s:
        s.sendall(frame)
        try:
            while True:
                b = s.recv(4096)
                if not b:
                    break
                out += b
        except socket.timeout:
            pass
    return out


# KEYED SESSIONS (step 5 of docs/roadmap/roadmap-session-auth.md), from
# ninep-abi's normative block, "Keyed sessions". The client's ephemeral
# derivation and its key schedule are written HERE, separately from
# np9p_server.py's: a shared helper would make the plan's control (drop one
# input from ONE side's derivation) unable to fail.

# This peer's stand-in for a boot ID: fixed for the process, never repeated
# across runs. The spec: a host peer with no boot ID uses its own
# non-repeating value in its place.
CLIENT_BOOT_ID = struct.pack("<Q", time.time_ns()) + os.urandom(8)


def client_ephemeral(seed):
    """The client's ephemeral secret: SIG_DOMAIN_EPHEMERAL_C, the machine key,
    the boot ID, the clock and fresh entropy, hashed; X25519 clamps it."""
    h = hashlib.sha512(SIG_DOMAIN_EPHEMERAL_C + seed + CLIENT_BOOT_ID
                       + struct.pack("<Q", time.monotonic_ns() // 1000) + os.urandom(32))
    return h.digest()[:32]


def derive_session_keys(shared, request_nonce, eph_client, eph_export):
    """(k_c2s, k_s2c): the two halves of SHA-512(SIG_DOMAIN_SESSION ‖ shared ‖
    request_nonce ‖ eph_client ‖ eph_export)."""
    k = hashlib.sha512(SIG_DOMAIN_SESSION + shared + request_nonce + eph_client + eph_export).digest()
    return k[:NP_SESSION_KEY_LEN], k[NP_SESSION_KEY_LEN:2 * NP_SESSION_KEY_LEN]


def tag_of(key, seq, data):
    """HMAC-SHA-512(key, seq ‖ data), truncated to NP_KEYED_TAG_LEN."""
    return hmac.new(key, struct.pack("<Q", seq) + data, hashlib.sha512).digest()[:NP_KEYED_TAG_LEN]


class Session:
    """One export connection held across requests: the step-4 shape.

    `open()` sends NP_SESSION; status 0 means every later `op()` on this object
    is served on the SAME TCP connection, which is what a fid's lifetime will
    hang off. Against an export that predates the verb, `open()` answers
    FS_ERR_NO_SUCH_VERB and the connection closes after it, as it always did -
    so the caller learns "no sessions here" from the one answer that cannot be
    mistaken for a key problem.
    """

    def __init__(self, host, port, timeout=10):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        # (k_c2s, k_s2c) once the export has keyed this session, and the seq of
        # the last keyed request sent.
        self.keys = None
        self.seq = 0

    def op(self, np_msg, user=None, seed=None, password=FROM_FLAGS, cred_mode=FROM_FLAGS):
        if self.keys is not None:
            return self._keyed_op(np_msg)
        frame, nonce = request_frame(np_msg, user=user, seed=seed, password=password,
                                     cred_mode=cred_mode)
        self.sock.sendall(frame)
        return recv_reply(self.sock, nonce, peer_key=peer_key())

    def open(self, keyed=False, user=None, password=FROM_FLAGS, cred_mode=FROM_FLAGS):
        """Send NP_SESSION. With `keyed`, offer an ephemeral X25519 key as its
        payload: an export that keys answers with its own in the SIGNED reply,
        and every later op is AUTHNP04; one that does not answers an empty
        result, and the session stays per-request signed. Either way the
        answer came in a reply whose signature was checked, so an attacker
        cannot strip the offer or swap a key."""
        if not keyed:
            return self.op(build_frame(NP_SESSION, 0, [], b""), user=user, password=password,
                           cred_mode=cred_mode)
        secret = client_ephemeral(SIGN_KEY)
        eph_client = x25519_ref.public(secret)
        frame, nonce = request_frame(build_frame(NP_SESSION, 0, [], eph_client), user=user,
                                     password=password, cred_mode=cred_mode)
        self.sock.sendall(frame)
        status, data = recv_reply(self.sock, nonce, peer_key=peer_key())
        if status != 0 or not data:
            return status, data
        if len(data) != NP_EPHEMERAL_LEN:
            self.abort()
            return FS_ERR_AUTH, b""
        shared = x25519_ref.shared(secret, data)
        if shared is None:
            # An all-zero shared secret: close, never fall back to unkeyed.
            self.abort()
            return FS_ERR_AUTH, b""
        self.keys = derive_session_keys(shared, nonce, eph_client, data)
        return 0, data

    def send_keyed_raw(self, np_msg, seq=None, magic=NP_AUTH_MAGIC_KEYED, flip_tag=False,
                       trailing=b"", declare_extra=0):
        """Send one keyed-shaped frame with a chosen `seq`, magic or a flipped
        tag bit, and read nothing: the keyed gate's controls, each of which a
        correct export answers by closing. Advances `self.seq` only for a
        well-formed frame, as `_keyed_op` does."""
        k_c2s, _ = self.keys
        if seq is None:
            self.seq += 1
            seq = self.seq
        tag = bytearray(tag_of(k_c2s, seq, np_msg))
        if flip_tag:
            tag[0] ^= 1
        body = struct.pack("<QQ", magic, seq) + bytes(tag) + np_msg
        # `trailing`: bytes after the frame, outside its declared length.
        # `declare_extra`: a declared length longer than the bytes sent.
        self.sock.sendall(struct.pack("<I", len(body) + declare_extra) + body + trailing)

    def closed_without_reply(self):
        """Whether the export ended the connection (an RST or a FIN) without
        sending a single byte: the one answer an auth failure on a keyed
        session may have. A reply, of any shape, is the failure."""
        try:
            return self.sock.recv(1) == b""
        except ConnectionResetError:
            return True
        except socket.timeout:
            return False

    def _keyed_op(self, np_msg):
        """One AUTHNP04 request and its reply. A reply whose tag does not
        verify under k_s2c over THIS request's seq is FS_ERR_AUTH, and the
        session is closed, as a bad reply signature is. A connection the export
        closed (its answer to an auth failure) raises, like a short reply."""
        k_c2s, k_s2c = self.keys
        self.seq += 1
        body = (struct.pack("<QQ", NP_AUTH_MAGIC_KEYED, self.seq)
                + tag_of(k_c2s, self.seq, np_msg) + np_msg)
        self.sock.sendall(struct.pack("<I", len(body)) + body)
        hdr = self._read(4)
        (flen,) = struct.unpack("<I", hdr)
        if flen > MAX_DECLARED_REPLY or flen < NP_KEYED_TAG_LEN + 8:
            self.abort()
            return FS_ERR_AUTH, b""
        framed = self._read(flen)
        tag, inner = framed[:NP_KEYED_TAG_LEN], framed[NP_KEYED_TAG_LEN:]
        if not hmac.compare_digest(tag, tag_of(k_s2c, self.seq, inner)):
            self.abort()
            return FS_ERR_AUTH, b""
        (status,) = struct.unpack("<Q", inner[:8])
        return status, inner[8:]

    def _read(self, n):
        out = b""
        while len(out) < n:
            chunk = self.sock.recv(min(n - len(out), 65536))
            if not chunk:
                raise RuntimeError(f"the export closed the connection ({len(out)} of {n} bytes)")
            out += chunk
        return out

    def close(self):
        self.sock.close()

    def abort(self):
        """Close with a RST rather than a FIN: the shape of a peer that dies
        mid-session (SO_LINGER with a zero timeout)."""
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        self.sock.close()


# What the guest export budgets: SESSION_MAX in netd is MAX_CONNS - 1 = 3, so
# the fourth session on a fresh export must be refused with FS_ERR_BUSY. Spelled
# here as the EXPECTATION the gate checks, not as a mirror of the constant.
EXPECTED_SESSIONS = 3
# netd reaps a silent connection after CONN_IDLE_TICKS, which is 30 s of GUEST
# TICKS - and a guest tick is not a wall-clock 20 ms. Under TCG the timer
# fires at whatever rate the host affords (docs/boot-history.md records ~37 ms
# once), so the same 1500 ticks can be 30 s or well over a minute of the
# host's time, varying with host load. A single fixed wait therefore measured
# the host's clock against the guest's and flaked: three runs of the same
# build gave 3/3, 2/3 and 0/3 reaped. So the check ESCALATES instead: wait,
# probe once, and if the session is still served wait longer, up to the last
# of these. It still fails if the reap never happens, which is the property
# under test; what it no longer does is fail because QEMU was slow. A probe
# RESETS the idle timer (an accepted segment refreshes `last_rx`), which is
# why each attempt opens its own session rather than re-probing one.
REAP_WAITS_S = (40, 75, 120)


def do_session(host, port, path):
    """readdir, stat and read `path` over ONE connection, and say so."""
    s = Session(host, port)
    st, _ = s.open()
    if st != 0:
        print(f"session refused: {status_name(st)}")
        s.close()
        sys.exit(1)
    pb = path.encode()
    st, data = s.op(build_frame(NP_READDIR, 0, [len(pb), 4096], pb))
    print(f"[same connection] readdir -> {status_name(st) if st >= ERR_BAND_FLOOR else f'{len(data)} bytes'}")
    st, data = s.op(stat_frame(pb))
    print(f"[same connection] stat    -> {status_name(st) if st >= ERR_BAND_FLOOR else f'record of {len(data)} bytes'}")
    st, data = s.op(build_frame(NP_READ, 0, [len(pb), 0, 64], pb))
    print(f"[same connection] read    -> {status_name(st) if st >= ERR_BAND_FLOOR else data[:64]!r}")
    s.close()


def do_keyed(host, port, path):
    """Open a KEYED session and readdir, stat and read `path` on it."""
    s = Session(host, port)
    st, eph = s.open(keyed=True)
    if st != 0:
        print(f"session refused: {status_name(st)}")
        s.close()
        sys.exit(1)
    if s.keys is None:
        print("the export answered without a key: an UNKEYED session (a v0.20.0-shaped export)")
    else:
        print(f"keyed session: the export's ephemeral key {eph.hex()[:16]}...")
    pb = path.encode()
    for label, frame in (("readdir", build_frame(NP_READDIR, 0, [len(pb), 4096], pb)),
                         ("stat", stat_frame(pb)),
                         ("read", build_frame(NP_READ, 0, [len(pb), 0, 64], pb))):
        st, data = s.op(frame)
        shown = status_name(st) if st >= ERR_BAND_FLOOR else f"{len(data)} bytes"
        print(f"[{'keyed' if s.keys else 'signed'}] {label:7} -> {shown}")
    s.close()


def do_keyed_gate(host, port, data_path, low_user):
    """Step 6 of docs/roadmap/roadmap-session-auth.md: the guest export keys a
    session, checked from the host, one PASS/FAIL line per check, exit status
    the number that failed:

      1. a KEYED session serves a `cbig`-shaped run: open a fid on
         `data_path`, NP_PREAD it to EOF in NP_REMOTE_CHUNK pieces, clunk, and
         the bytes equal the same file read path-based over one-shot signed
         connections (which must be longer than one chunk, or the check fails);
         and on the same session a payload-less NP_SESSION answers 0 under a
         valid tag, and NP_RUN answers FS_ERR_NO_SUCH_VERB under one;
      2. two keyed sessions get two different export keys (the ephemeral is
         derived per handshake, never stored);
      3. an old-style NP_SESSION (no payload) still gets today's unkeyed,
         signed session;
      4. the refusals, each on a fresh keyed session, each answered by closing
         with NO reply: a tag with one bit flipped, a replayed seq, a skipped
         seq, an AUTHNP03 frame, a second NP_SESSION offering a key; and on
         the handshake itself a low-order ephemeral (u = 0) and a key offered
         mid-stream on an unkeyed session; after each the export must still
         serve a one-shot request (the refusal closed ONE connection); and
         the declared length bounds a keyed frame both ways: trailing bytes
         past it are ignored and the request served, a length longer than
         the segment closes;
      5. a path verb on a keyed session runs as the session's user: `/etc/shadow`
         read on a session keyed as `low_user` is refused FS_ERR_PERM, and read
         on one keyed as root is served. ext2 only: FAT32 records no modes, so
         there every read is served and this check FAILS, and says why.

    Against an export that does not key (v0.20.0, or a node whose boot counter
    is unusable), check 1 fails at the open with "not keyed", and every check
    that needs a keyed session fails with it.
    """
    failed = 0

    def check(name, ok, detail):
        nonlocal failed
        close_all()  # whatever the check opened, before the next one runs
        print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)
        if not ok:
            failed += 1

    root = build_frame(NP_READDIR, 0, [1, 4096], b"/")

    # EVERY session this gate opens is closed on every path, a raise included:
    # the export has three session slots, so one leaked by an early check
    # would turn a later check's open into FS_ERR_BUSY, reported as "not
    # keyed", blaming keying for a budget the gate spent (review of step 6).
    opened = []

    def keyed_session(user=None):
        s = Session(host, port)
        opened.append(s)
        st, eph = s.open(keyed=True, user=user)
        if st != 0 or s.keys is None:
            raise RuntimeError(f"not keyed (NP_SESSION -> {status_name(st)}, "
                               f"{len(eph)}-byte result)")
        return s, eph

    def plain_session():
        s = Session(host, port)
        opened.append(s)
        return s

    def close_all():
        while opened:
            try:
                opened.pop().close()
            except OSError:
                pass

    def still_serves():
        try:
            st, _ = one_op(host, port, root)
            return served(st), status_name(st) if not served(st) else "served"
        except (RuntimeError, OSError) as exc:
            return False, f"no reply ({exc.__class__.__name__})"

    # 1. the cbig-shaped run
    db = data_path.encode()

    def read_to_eof(fetch):
        got = b""
        for _ in range(64):
            st, chunk = fetch(len(got))
            if not served(st) or st != len(chunk):
                return got, f"at {len(got)} -> {status_name(st)}"
            if st == 0:
                return got, ""
            got += chunk
        return got, "no EOF within 64 chunks"

    try:
        s, _ = keyed_session()
        st, data = s.op(open_frame(db))
        if not served(st):
            raise RuntimeError(f"open {data_path} -> {status_name(st)}")
        fid = st
        via_fid, stop = read_to_eof(lambda off: s.op(build_frame(NP_PREAD, 0, [fid, off, NP_REMOTE_CHUNK], b"")))
        st_c, _ = s.op(build_frame(NP_CLUNK, 0, [fid], b""))
        st_again, res_again = s.op(build_frame(NP_SESSION, 0, [], b""))
        st_run, _ = s.op(build_frame(NP_RUN, 0, [2, 0, 0, 0], b"id"))
        s.close()
        via_path, stop_p = read_to_eof(lambda off: one_op(host, port, read_at_frame(db, off, NP_REMOTE_CHUNK)))
        ok = (not stop and not stop_p and via_fid == via_path and len(via_fid) > NP_REMOTE_CHUNK
              and st_c == 0 and st_again == 0 and res_again == b"" and st_run == FS_ERR_NO_SUCH_VERB)
        detail = (f"{len(via_fid)} bytes via the fid, {len(via_path)} path-based, "
                  f"{'equal' if via_fid == via_path else 'DIFFER'}"
                  f"{'' if len(via_fid) > NP_REMOTE_CHUNK else ', NOT longer than one chunk'}; "
                  f"clunk -> {status_name(st_c)}, bare NP_SESSION -> {status_name(st_again)}, "
                  f"NP_RUN -> {status_name(st_run)}" + (f" ({stop or stop_p})" if stop or stop_p else ""))
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("a keyed session serves open, pread to EOF and clunk, all tagged", ok, detail)

    # 2. a fresh export key per handshake
    try:
        a, eph_a = keyed_session()
        a.close()
        b, eph_b = keyed_session()
        b.close()
        ok, detail = eph_a != eph_b, f"{eph_a.hex()[:16]}... then {eph_b.hex()[:16]}..."
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("two keyed sessions get two different export keys", ok, detail)

    # 3. the old-style session
    try:
        s = plain_session()
        st, res = s.open()
        st2, _ = s.op(root)
        s.close()
        ok = st == 0 and res == b"" and s.keys is None and served(st2)
        detail = f"NP_SESSION -> {status_name(st)}, {len(res)}-byte result, then a signed readdir -> {status_name(st2) if not served(st2) else 'served'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("an NP_SESSION with no payload still gets today's signed session", ok, detail)

    # 4. the refusals
    def refusal(name, act):
        try:
            closed, how = act()
        except (RuntimeError, OSError) as exc:
            closed, how = False, f"{exc}"
        close_all()  # before the liveness probe, which needs a free slot too
        alive, after = still_serves()
        check(name, closed and alive,
              f"{'closed without a reply' if closed else 'NOT closed: ' + how}; a one-shot after -> {after}")

    def on_keyed(send):
        s, _ = keyed_session()
        s.sock.settimeout(10)
        send(s)
        closed = s.closed_without_reply()
        s.close()
        return closed, "a reply arrived"

    refusal("a request tag with one bit flipped", lambda: on_keyed(
        lambda s: s.send_keyed_raw(root, flip_tag=True)))

    def replay(s):
        st, _ = s.op(root)
        if not served(st):
            raise RuntimeError(f"seq 1 -> {status_name(st)}")
        s.send_keyed_raw(root, seq=1)
    refusal("a replayed seq", lambda: on_keyed(replay))
    refusal("a skipped seq (2 first)", lambda: on_keyed(lambda s: s.send_keyed_raw(root, seq=2)))

    def signed_on_keyed(s):
        frame, _ = request_frame(root)
        s.sock.sendall(frame)
    refusal("an AUTHNP03 frame on a keyed session", lambda: on_keyed(signed_on_keyed))
    refusal("a second NP_SESSION offering a key", lambda: on_keyed(
        lambda s: s.send_keyed_raw(build_frame(NP_SESSION, 0, [], x25519_ref.public(os.urandom(32))))))

    def low_order():
        # u = 0 is of small order: every scalar maps it to the all-zero secret.
        s = plain_session()
        s.sock.settimeout(10)
        frame, _ = request_frame(build_frame(NP_SESSION, 0, [], b"\0" * NP_EPHEMERAL_LEN))
        s.sock.sendall(frame)
        closed = s.closed_without_reply()
        s.close()
        return closed, "a reply arrived"
    refusal("a low-order ephemeral key closes the handshake", low_order)

    def mid_stream():
        s = plain_session()
        s.sock.settimeout(10)
        st, _ = s.open()
        if st != 0:
            raise RuntimeError(f"unkeyed NP_SESSION -> {status_name(st)}")
        frame, _ = request_frame(build_frame(NP_SESSION, 0, [], x25519_ref.public(os.urandom(32))))
        s.sock.sendall(frame)
        closed = s.closed_without_reply()
        s.close()
        return closed, "a reply arrived"
    refusal("a key offered mid-stream on an unkeyed session", mid_stream)

    # 4b. the declared length bounds the request, both ways
    try:
        s, _ = keyed_session()
        s.send_keyed_raw(root, trailing=b"\xa5" * 16)
        (flen,) = struct.unpack("<I", s._read(4))
        framed = s._read(flen)
        k_s2c = s.keys[1]
        tag_ok = hmac.compare_digest(framed[:NP_KEYED_TAG_LEN], tag_of(k_s2c, s.seq, framed[NP_KEYED_TAG_LEN:]))
        (st,) = struct.unpack("<Q", framed[NP_KEYED_TAG_LEN:NP_KEYED_TAG_LEN + 8])
        ok, detail = tag_ok and served(st), f"readdir with 16 trailing bytes -> {status_name(st) if not served(st) else 'served'}, tag {'verifies' if tag_ok else 'DOES NOT verify'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("bytes past a keyed frame's declared length are not part of it", ok, detail)
    refusal("a keyed frame declaring more than its segment holds", lambda: on_keyed(
        lambda s: s.send_keyed_raw(root, declare_extra=64)))

    # 5. the session's user, not a name of the frame's own
    shadow = b"/etc/shadow"
    try:
        lo, _ = keyed_session(user=low_user.encode())
        st_lo, _ = lo.op(read_at_frame(shadow, 0, 64))
        lo.close()
        hi, _ = keyed_session(user=b"root")
        st_hi, _ = hi.op(read_at_frame(shadow, 0, 64))
        hi.close()
        ok = st_lo == FS_ERR_PERM and served(st_hi)
        detail = (f"as {low_user} -> {status_name(st_lo) if not served(st_lo) else 'SERVED'}, "
                  f"as root -> {status_name(st_hi) if not served(st_hi) else 'served'}")
        if served(st_lo) and served(st_hi):
            # Two causes, and the gate cannot tell them apart, so it names
            # both: a mutation that ran every verb as root read exactly like
            # this on the ext2 image, under a hint that blamed FAT32.
            detail += (" (both served: the export ran the verb as someone other than the"
                       " session's user, or the image is FAT32, which enforces no modes)")
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("a path verb on a keyed session runs as the session's user", ok, detail)

    print(f"keyed-gate: {failed} check(s) failed", flush=True)
    return failed

def do_session_gate(host, port, hold_s=10):
    """The step-4 session gate (docs/roadmap/roadmap-fid-verbs.md), run end to
    end against a live export, one PASS/FAIL line per check:

      1. a session idle for `hold_s` seconds still answers on the same
         connection (the guest transcript is the other half of this check: it
         must show no `server slot 4 ... restart` line), and NP_RUN on it is
         refused FRAMED with the session still in phase, three ways: a valid
         caller ("no arm"), an unknown user name, an unauthorized key;
      2. the budget: three sessions accepted, the fourth refused with
         FS_ERR_BUSY; a one-shot request still served beside them; none of the
         three evicted; with the table full a fifth connection is refused
         (reset or EOF), not hung; a session its peer aborts returns its slot
         at once;
      3. sessions abandoned without a FIN are reaped by the idle timeout, and
         their slots come back.

    Every check can fail against an export without the feature: 1 and 2 fail
    on FS_ERR_NO_SUCH_VERB at the first open, and 3 on the slots never coming
    back. Exit status is the number of failed checks.
    """
    import time
    failed = 0

    def check(name, ok, detail):
        nonlocal failed
        print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)
        if not ok:
            failed += 1

    root = build_frame(NP_READDIR, 0, [1, 4096], b"/")

    # 1. idle hold
    s = Session(host, port, timeout=hold_s + 20)
    st, _ = s.open()
    if st != 0:
        check("open a session", False, status_name(st))
        s.close()
        return failed
    # In a try: the failure this check EXISTS to detect - the session dying
    # during the hold - arrives as an exception, so bare calls made the one
    # event under test abort the whole run with a traceback and lose the ten
    # checks after it. The three below were written with the guard; this one,
    # first and oldest, was not (review of #124).
    try:
        st1, d1 = s.op(root)
        time.sleep(hold_s)
        st2, d2 = s.op(root)
        ok = served(st1) and served(st2) and d1 == d2
        detail = f"readdir before/after: {status_name(st1)}/{status_name(st2)}, {len(d1)}/{len(d2)} bytes"
    except (RuntimeError, OSError) as exc:
        st1, d1 = FS_ERROR, b""
        ok, detail = False, f"the session died during the hold ({exc.__class__.__name__})"
    check(f"a session idle {hold_s}s still answers on the same connection", ok, detail)
    # NP_RUN on a session is refused FRAMED, whether the refusal is "no arm on
    # this connection" (a valid caller) or an auth refusal (an unknown user):
    # the export's raw-text refusal has no FIN behind it on a session, so it
    # would leave every later reply out of phase (review of #123). The readdir
    # after each is what shows the session is still in phase.
    run = build_frame(NP_RUN, 0, [len(b"echo x"), 0, 0, 0], b"echo x")
    try:
        st_run, _ = s.op(run)
        st_after, d_after = s.op(root)
        detail = f"run -> {status_name(st_run)}, then readdir -> {status_name(st_after) if not served(st_after) else f'{len(d_after)} bytes'}"
        ok = st_run == FS_ERR_NO_SUCH_VERB and served(st_after) and d_after == d1
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("NP_RUN on a session is refused framed and the session stays in phase", ok, detail)
    try:
        st_run, _ = s.op(run, user=b"nobody-here")
        st_after, d_after = s.op(root)
        detail = f"run as an unknown user -> {status_name(st_run)}, then readdir -> {status_name(st_after) if not served(st_after) else f'{len(d_after)} bytes'}"
        # The property is FRAMED-AND-IN-PHASE, so the refusal status is
        # accepted as a set: deny_unknown_user answers NO_FS or FS_ERR_NOT_FOUND
        # when the export cannot read its own /etc/passwd, and pinning
        # FS_ERR_AUTH made this fail for a reason it is not about (review #124).
        ok = st_run in (FS_ERR_AUTH, FS_ERR_NOT_FOUND, NO_FS) and served(st_after) and d_after == d1
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("an auth-refused NP_RUN on a session is refused framed and the session stays in phase", ok, detail)
    # The check above reaches deny_unknown_user (a valid key, an unknown name).
    # deny_9p is the OTHER refusal path, reached by an unauthorized KEY, and it
    # had its own copy of the raw-vs-framed rule - so it needs its own check
    # that can fail (review of #124).
    try:
        st_run, _ = s.op(run, seed=dev_seed("nobody"))
        st_after, d_after = s.op(root)
        detail = f"run with an unauthorized key -> {status_name(st_run)}, then readdir -> {status_name(st_after) if not served(st_after) else f'{len(d_after)} bytes'}"
        ok = st_run == FS_ERR_AUTH and served(st_after) and d_after == d1
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("an NP_RUN with an unauthorized key on a session is refused framed and the session stays in phase", ok, detail)
    s.close()
    time.sleep(0.5)

    # 2. budget
    held = []
    refusal = None
    # In a try like every other check in this file: a socket timeout, a netd
    # restart, or a RST from a table still tearing down after section 1 used to
    # raise straight out of do_session_gate, losing the six checks after it -
    # which is the hardening this whole file was given and this loop had missed
    # (review of #124).
    for i in range(EXPECTED_SESSIONS + 1):
        s = None
        try:
            s = Session(host, port)
            st, _ = s.open()
        except (RuntimeError, OSError) as exc:
            if s is not None:
                s.close()
            refusal = (i + 1, None, exc.__class__.__name__)
            break
        if st == 0:
            held.append(s)
        else:
            refusal = (i + 1, st, None)
            s.close()
            break
    check(f"{EXPECTED_SESSIONS} sessions accepted, the next refused with FS_ERR_BUSY",
          len(held) == EXPECTED_SESSIONS and refusal is not None and refusal[1] == FS_ERR_BUSY,
          f"accepted {len(held)}, refusal " + (
              "none" if refusal is None
              else f"#{refusal[0]} {refusal[2]}" if refusal[1] is None
              else f"#{refusal[0]} {status_name(refusal[1])}"))
    try:
        st, _ = one_op(host, port, root)
        detail = "served" if served(st) else status_name(st)
    except (RuntimeError, OSError) as exc:
        st, detail = FS_ERROR, f"no reply ({exc.__class__.__name__})"
    check("a one-shot request is served beside the held sessions", served(st), detail)

    def answers(s):
        try:
            return served(s.op(root)[0])
        except (RuntimeError, OSError):
            return False
    alive = sum(1 for s in held if answers(s))
    check("no held session was evicted", alive == len(held), f"{alive}/{len(held)} still answer")
    # The table is full once a bare 4th connection is open (SYN only, no
    # request). A 5th must be refused: SLIRP accepts the host's connect on the
    # guest's behalf, so the refusal shows on the first read as a reset or EOF,
    # never as a served reply and never as a hang.
    # `bare` is the PRECONDITION - the fourth connection, which must SUCCEED to
    # fill the table - and `fifth` is the one under test. They are caught
    # separately: with both in one try, a refusal of `bare` (an earlier one-shot
    # still tearing down, so the table was already full) set the outcome and the
    # check reported the property proven from the refusal of the connection that
    # was supposed to establish it (review of #124).
    bare = None
    fifth = None
    outcome = None
    try:
        bare = socket.create_connection((host, port), timeout=10)
    except OSError as exc:
        outcome = f"precondition failed: the 4th connection was refused ({exc.__class__.__name__})"
    try:
        if bare is None:
            raise RuntimeError("no precondition")
        time.sleep(0.5)
        fifth = socket.create_connection((host, port), timeout=10)
        frame, _nonce = request_frame(root)
        fifth.settimeout(8)
        fifth.sendall(frame)
        got = fifth.recv(4)
        outcome = "EOF" if not got else f"served {len(got)}+ bytes"
    except socket.timeout:
        outcome = "hang (8s timeout)"
    except RuntimeError:
        pass  # the precondition already failed; its message is the outcome
    except OSError as exc:
        outcome = f"reset ({exc.__class__.__name__})"
    check("with the table full, a 5th connection is refused rather than hung",
          bare is not None and (outcome == "EOF" or outcome.startswith("reset")), outcome)
    for sk in (fifth, bare):
        if sk is not None:
            sk.close()
    time.sleep(0.5)
    # A peer that dies mid-session sends a RST (or its OS does); the slot must
    # be back immediately, not after the idle timeout.
    if not held:
        # `abort()` on an empty list raised IndexError and took the run with it,
        # after check 5 had already reported the failure (review of #124).
        check("a session aborted by its peer (RST) returns its slot at once", False,
              "no session was held to abort")
        return failed
    held.pop(0).abort()
    # Guarded and retried, like every other socket pair in this function: the
    # abort frees a slot on netd's next event-loop wake, and a SYN into that
    # window is answered with a RST that reaches the host as a connect-time
    # ConnectionRefusedError. Unguarded, it left the run as a traceback with no
    # verdict line and exit 1 - which reads exactly like "one check failed"
    # (review of #124). It was the only call site the hardening pass missed.
    st = None
    detail = "no reply"
    s = None
    for _ in range(6):
        time.sleep(0.5)
        s = None
        try:
            s = Session(host, port)
            st, _ = s.open()
            detail = status_name(st) if st else "accepted"
            break
        except (RuntimeError, OSError) as exc:
            if s is not None:
                s.close()
            s = None
            st = None
            detail = f"{exc.__class__.__name__}"
    check("a session aborted by its peer (RST) returns its slot at once", st == 0, detail)
    if st == 0 and s is not None:
        held.append(s)
    elif s is not None:
        s.close()

    # 3. the idle reap, escalating (see REAP_WAITS_S for why it is not one
    # wait). The budget check's sessions are KEPT for it: a reap matters because
    # it returns a slot, so holding the table FULL is what lets the check after
    # this one ("the slots are back") fail for the reason it names.
    reaped_after = None
    detail = "no session held"
    for wait in REAP_WAITS_S:
        # RETRIED WITH A SETTLE, like the "slots are back" loop below. Rounds 2
        # and 3 start immediately after the previous round closed its sessions,
        # so their FINs are still in flight and netd frees a slot only on its
        # next wake: a refill into that window got FS_ERR_BUSY or a RST, broke
        # with fewer sessions than it needs, and burned a whole escalation round
        # (sleeping 75 s or 120 s for a verdict it could no longer reach)
        # against a perfectly healthy export (review of #124).
        for _ in range(8):
            while len(held) < EXPECTED_SESSIONS:
                s = None
                try:
                    s = Session(host, port, timeout=20)
                    st, _ = s.open()
                except (RuntimeError, OSError):
                    # CLOSED before breaking: the socket exists by then, so netd
                    # has a slot for it, and abandoning it here held that slot
                    # through the whole measurement window this loop is about to
                    # open (review of #124).
                    if s is not None:
                        s.close()
                    break
                if st != 0:
                    s.close()
                    break
                held.append(s)
            if len(held) == EXPECTED_SESSIONS:
                break
            time.sleep(2)
        if not held:
            detail = "could not hold a session to test"
            continue
        print(f"  holding {len(held)} session(s) silent for {wait}s ...", flush=True)
        time.sleep(wait)
        reaped = 0
        for s in held:
            try:
                s.sock.settimeout(15)
                # ANY REPLY, including a framed error, means the session is
                # ALIVE. Scoring this by `served()` counted every error status
                # as "reaped", so a session that answered FS_ERR_BUSY passed the
                # check while demonstrably answering (review of #124).
                s.op(root)
            except socket.timeout:
                pass  # neither answering nor refused: not evidence either way
            except (RuntimeError, OSError):
                reaped += 1  # EOF or reset: the export dropped it
        held_now = len(held)
        detail = f"{reaped}/{held_now} reaped after {wait}s (held {held_now} of {EXPECTED_SESSIONS})"
        for s in held:
            s.close()
        held = []
        # Against what was actually HELD, not the target: the refill above
        # breaks on a transient, and scoring 2 reaped out of 2 against a target
        # of 3 reported failure while printing the property satisfied on its own
        # evidence, then slept through the whole escalation (review of #124).
        # At least TWO, and all of them. Scoring `reaped == held_now` alone let
        # a run that could only hold one session pass on that single reap -
        # weakest exactly on the slow, loaded runs the escalation exists for
        # (review of #124).
        if held_now >= 2 and reaped == held_now:
            reaped_after = wait
            break
    check("sessions silent past the export's idle limit are reaped", reaped_after is not None, detail)
    time.sleep(1)
    # The slots come back - RETRIED, because teardown is asynchronous: the RST
    # for a reaped session and the FINs for the ones just closed are still in
    # flight, and a connection opened into that moment can be answered with a
    # bare close. That surfaced as an uncaught "short reply (0 bytes)" that
    # killed the whole run after every check had passed.
    fresh = []
    why_stopped = ""
    for attempt in range(6):
        while len(fresh) < EXPECTED_SESSIONS:
            # The CONNECT is inside the try as well: a SYN against a table that
            # has not finished tearing down is answered with a RST (by design
            # since #123), which SLIRP reports to the host as a refused
            # connection - from socket.create_connection, before any frame is
            # sent. Catching only the open() left that as an uncaught
            # ConnectionRefusedError.
            s = None
            try:
                s = Session(host, port)
                st, _ = s.open()
            except (RuntimeError, OSError) as exc:
                if s is not None:
                    s.close()  # see the reap loop: an abandoned socket holds a slot
                why_stopped = f"{exc.__class__.__name__} on open #{len(fresh) + 1}"
                break
            if st != 0:
                s.close()
                why_stopped = f"{status_name(st)} on open #{len(fresh) + 1}"
                break
            fresh.append(s)
        if len(fresh) == EXPECTED_SESSIONS:
            break
        for s in fresh:
            s.close()
        fresh = []
        time.sleep(2)
    check(f"the reaped slots are back: {EXPECTED_SESSIONS} fresh sessions accepted",
          len(fresh) == EXPECTED_SESSIONS,
          f"{len(fresh)} accepted" + (f" ({why_stopped})" if why_stopped and len(fresh) < EXPECTED_SESSIONS else ""))
    for s in fresh:
        s.close()
    print(f"session-gate: {failed} check(s) failed", flush=True)
    return failed


# What the guest export budgets PER SESSION: SESSION_FIDS in netd is 4. Spelled
# here as the expectation the gate checks, like EXPECTED_SESSIONS above.
EXPECTED_SESSION_FIDS = 4
# fsd's own table is ninep-abi's MAX_FIDS, shared by every local C program and
# every remote session. The gate opens EXPECTED_SESSION_FIDS on each of
# FID_BUDGET_ROUNDS sessions, closing each session before the next, so the
# total EXCEEDS MAX_FIDS: every open succeeds only if closing a session really
# clunks its fids on fsd. That is the check that fails when the clunk is
# missing, and it is the only one here that can - a per-connection table
# refuses an old number on a new session whether or not fsd was told.
#
# The numbers are NOT quoted here, on purpose: this comment used to say "the
# total (12) exceeds fsd's 8", and raising MAX_FIDS to 16 would have left a
# check that passes with the clunk deleted while every copy kept saying 8.
# check-wire-constants.py asserts ROUNDS * EXPECTED_SESSION_FIDS > MAX_FIDS
# against ninep-abi on every `make test`, which is where a raise is caught.
FID_BUDGET_ROUNDS = 3


def do_fid_gate(host, port, path, data_path):
    """The fid gate (docs/roadmap/roadmap-fid-verbs.md steps 5 and 6): NP_OPEN,
    NP_FSTAT, NP_CLUNK and NP_PREAD over one session against a live export, one PASS/FAIL line
    per check, exit status the number that failed:

      1. open -> fstat -> clunk on one session, the fstat record byte-equal to
         NP_STAT's record for the same path (two paths to the same bytes), and
         the clunked fid refused afterwards;
      2. the three negative controls the plan names: a fid never opened is
         refused; a fid opened on session A is refused on session B while A
         still holds it; closing a session clunks its fids - an old number is
         dead on a fresh session, AND fsd's MAX_FIDS-slot table survives more
         opens than that across closed sessions (the half a per-connection
         table alone cannot pass);
      3. the boundaries of what step 5 is: the per-session budget (a fifth
         open refused FS_ERR_BUSY); a fid verb on a ONE-SHOT connection refused
         FS_ERR_NO_SUCH_VERB ("not on this connection", the mirror of NP_RUN on
         a session); a fid opened as root refused FS_ERR_PERM to another user
         on the same session, and still served to root after (fsd was not
         asked, so it did not drop it);
      4. step 6, the data path: NP_PREAD on a fid the session never opened
         refused; NP_PREAD as another user refused FS_ERR_PERM with the
         owner's next read still served; a zero-count NP_PREAD answering 0
         with no bytes (the POSIX shape, and the check that failed while fsd
         refused it); `data_path` read TO EOF through a fid
         in NP_REMOTE_CHUNK pieces and byte-compared against the same file
         read path-based (NP_READ_AT over one-shot connections: two
         independent paths to the same bytes), and the file must be LONGER
         than one chunk or the check FAILS - a same-length compare that
         passes on a short read is the failure mode, and a file that fits one
         chunk cannot show it; then EOF answered 0 and the session still in
         phase.

    Against an export that predates step 5 every check fails at its first open
    with FS_ERR_NO_SUCH_VERB; against step 5's, the four step-6 checks fail
    with NP_PREAD refused the same way.
    """
    import time
    failed = 0

    def check(name, ok, detail):
        nonlocal failed
        print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)
        if not ok:
            failed += 1

    pb = path.encode()
    root = build_frame(NP_READDIR, 0, [1, 4096], b"/")
    open_r = open_frame(pb)

    def fstat(fid):
        return build_frame(NP_FSTAT, 0, [fid], b"")

    def clunk(fid):
        return build_frame(NP_CLUNK, 0, [fid], b"")

    def pread(fid, offset, count):
        return build_frame(NP_PREAD, 0, [fid, offset, count], b"")

    def session():
        """A session, or None with the refusal printed."""
        s = None
        try:
            s = Session(host, port)
            st, _ = s.open()
        except (RuntimeError, OSError) as exc:
            if s is not None:
                s.close()
            print(f"  could not open a session: {exc.__class__.__name__}", flush=True)
            return None
        if st != 0:
            s.close()
            print(f"  session refused: {status_name(st)}", flush=True)
            return None
        return s

    # 1. the round trip, and the record compared against the path verb's.
    a = session()
    if a is None:
        check("open -> fstat -> clunk on one session", False, "no session")
        return failed
    try:
        st_open, _ = a.op(open_r)
        if served(st_open):
            fid = st_open
            st_f, rec_f = a.op(fstat(fid))
            st_s, rec_s = a.op(stat_frame(pb))
            st_c, _ = a.op(clunk(fid))
            ok = (st_f == STAT_INFO_LEN and st_s == STAT_INFO_LEN and rec_f == rec_s
                  and st_c == 0)
            detail = (f"open -> fid {fid}, fstat -> {status_name(st_f) if not served(st_f) else f'{len(rec_f)} bytes'}, "
                      f"stat -> {status_name(st_s) if not served(st_s) else f'{len(rec_s)} bytes'}, "
                      f"records {'equal' if rec_f == rec_s else 'DIFFER'}, clunk -> {status_name(st_c)}")
        else:
            fid = None
            ok, detail = False, f"open -> {status_name(st_open)}"
    except (RuntimeError, OSError) as exc:
        fid = None
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("open -> fstat -> clunk on one session, fstat's record equal to stat's", ok, detail)
    try:
        if fid is None:
            raise RuntimeError("no fid")
        st, _ = a.op(fstat(fid))
        ok, detail = st == FS_ERROR, f"fstat after clunk -> {status_name(st)}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"no fid to test ({exc})"
    check("the clunked fid is refused", ok, detail)

    # 2. the negative controls. Session `a` is still open and holds nothing.
    # NOT fid 3: `a` opened and clunked 3 a moment ago, so fstat(3) here would
    # be the clunked-fid check again under another name (review of the first
    # version). 3 + EXPECTED_SESSION_FIDS is one past the table, a number this
    # session could never have filled, and it pins the bounds arm as well.
    never = 3 + EXPECTED_SESSION_FIDS
    try:
        st, _ = a.op(fstat(never))
        ok, detail = st == FS_ERROR, f"fstat of never-opened fid {never} -> {status_name(st)}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("a fid the session never opened is refused", ok, detail)
    b = session()
    fid_a = None
    try:
        st_open, _ = a.op(open_r)
        if not served(st_open):
            raise RuntimeError(f"open on A -> {status_name(st_open)}")
        fid_a = st_open
        if b is None:
            raise RuntimeError("no second session")
        st_b, _ = b.op(fstat(fid_a))
        st_a, rec_a = a.op(fstat(fid_a))
        ok = st_b == FS_ERROR and st_a == STAT_INFO_LEN
        detail = f"fid {fid_a} opened on A: fstat on B -> {status_name(st_b)}, on A -> {status_name(st_a) if not served(st_a) else 'served'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("a fid opened on session A is refused on session B, and still served on A", ok, detail)
    if b is not None:
        b.close()
    # Close A with its fid still open; a fresh session must find the number dead.
    a.close()
    time.sleep(0.5)
    c = session()
    try:
        if c is None or fid_a is None:
            raise RuntimeError("no session or no fid")
        st, _ = c.op(fstat(fid_a))
        ok, detail = st == FS_ERROR, f"session A closed holding fid {fid_a}; fstat on a fresh session -> {status_name(st)}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("closing a session leaves its fid numbers dead on the next", ok, detail)
    if c is not None:
        c.close()
        time.sleep(0.5)
    # fsd's budget: more opens than MAX_FIDS across closed sessions succeed only if each
    # close clunked. Every open is scored, and the fifth on a session must be
    # the per-session refusal, not fsd's.
    opened = 0
    fifth = None
    stopped = ""
    for rnd in range(FID_BUDGET_ROUNDS):
        s = session()
        if s is None:
            stopped = f"no session for round {rnd + 1}"
            break
        try:
            for i in range(EXPECTED_SESSION_FIDS):
                st, _ = s.op(open_r)
                if not served(st):
                    stopped = f"open #{opened + 1} (round {rnd + 1}) -> {status_name(st)}"
                    break
                opened += 1
            else:
                if rnd == 0:
                    fifth, _ = s.op(open_r)
        except (RuntimeError, OSError) as exc:
            stopped = f"session lost in round {rnd + 1} ({exc.__class__.__name__})"
        s.close()
        if stopped:
            break
        time.sleep(0.5)
    want = FID_BUDGET_ROUNDS * EXPECTED_SESSION_FIDS
    check(f"closing a session clunks its fids on fsd: {want} opens over {FID_BUDGET_ROUNDS} closed sessions all succeed",
          opened == want, f"{opened}/{want} opens succeeded" + (f" ({stopped})" if stopped else ""))
    check(f"a session's {EXPECTED_SESSION_FIDS + 1}th open is refused FS_ERR_BUSY",
          fifth == FS_ERR_BUSY, "no fifth open made" if fifth is None else status_name(fifth))

    # 3. the boundaries.
    try:
        st, _ = one_op(host, port, open_r)
        st_p, _ = one_op(host, port, pread(3, 0, 16))
        ok = st == FS_ERR_NO_SUCH_VERB and st_p == FS_ERR_NO_SUCH_VERB
        detail = f"on a one-shot connection: NP_OPEN -> {status_name(st)}, NP_PREAD -> {status_name(st_p)}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"no reply ({exc.__class__.__name__})"
    check("a fid verb on a one-shot connection is refused FS_ERR_NO_SUCH_VERB", ok, detail)
    d = session()
    st_open = FS_ERROR
    try:
        if d is None:
            raise RuntimeError("no session")
        st_open, _ = d.op(open_r)
        if not served(st_open):
            raise RuntimeError(f"open -> {status_name(st_open)}")
        st_u, _ = d.op(fstat(st_open), user=b"guest")
        st_r, _ = d.op(fstat(st_open))
        ok = st_u == FS_ERR_PERM and st_r == STAT_INFO_LEN
        detail = f"fid {st_open} opened as root: fstat as guest -> {status_name(st_u)}, then as root -> {status_name(st_r) if not served(st_r) else 'served'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("another user on the same session is refused the fid, and the owner still has it", ok, detail)
    # The same wall for NP_CLUNK, which fsd used to skip: before the review of
    # #130 no rig ever sent a clunk from a differing user, so the ownership test
    # on the freeing verb had no observer at all.
    try:
        if d is None or not served(st_open):
            raise RuntimeError("no fid to probe")
        st_c, _ = d.op(clunk(st_open), user=b"guest")
        st_r2, _ = d.op(fstat(st_open))
        st_own, _ = d.op(clunk(st_open))
        ok = st_c == FS_ERR_PERM and st_r2 == STAT_INFO_LEN and st_own == 0
        detail = f"clunk as guest -> {status_name(st_c)}, owner's fstat -> {status_name(st_r2) if not served(st_r2) else 'served'}, owner's clunk -> {status_name(st_own) if not served(st_own) else '0'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("another user's clunk is refused and the owner still holds the fid, then closes it", ok, detail)

    # 4. step 6: the data path. Session `d` is open and holds nothing (its fid
    # was clunked above), so `never` is a number it could not have filled.
    try:
        if d is None:
            raise RuntimeError("no session")
        st, _ = d.op(pread(never, 0, NP_REMOTE_CHUNK))
        ok, detail = st == FS_ERROR, f"pread of never-opened fid {never} -> {status_name(st)}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"session lost ({exc.__class__.__name__})"
    check("a pread of a fid the session never opened is refused", ok, detail)
    db = data_path.encode()
    open_data = open_frame(db)
    data_fid = None
    try:
        if d is None:
            raise RuntimeError("no session")
        st_open, _ = d.op(open_data)
        if not served(st_open):
            raise RuntimeError(f"open {data_path} -> {status_name(st_open)}")
        data_fid = st_open
        st_u, _ = d.op(pread(data_fid, 0, NP_REMOTE_CHUNK), user=b"guest")
        st_r, chunk_r = d.op(pread(data_fid, 0, NP_REMOTE_CHUNK))
        ok = st_u == FS_ERR_PERM and served(st_r) and st_r == len(chunk_r) and st_r > 0
        detail = (f"fid {data_fid} opened as root: pread as guest -> {status_name(st_u)}, "
                  f"then as root -> {status_name(st_r) if not served(st_r) else f'{st_r} bytes'}")
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("another user's pread is refused FS_ERR_PERM, and the owner's next pread is served", ok, detail)
    # A count of 0 at offset 0 of a file that has bytes: the POSIX shape is a
    # read that answers 0 and delivers nothing, with the fid intact (the EOF
    # loop below is what proves it still reads). Not EOF under another name:
    # the offset is 0 and the file is longer than a chunk, so the only way to
    # answer 0 here is to treat the count as legal. Until 2026-09-21 fsd refused
    # it FS_ERROR through `want_len` while the host peer answered 0, the
    # divergence docs/roadmap/roadmap-fid-verbs.md's ledger recorded; this is
    # the check that failed on that tree.
    try:
        if d is None or data_fid is None:
            raise RuntimeError("no data fid")
        st_z, chunk_z = d.op(pread(data_fid, 0, 0))
        ok = st_z == 0 and len(chunk_z) == 0
        detail = f"pread(fid {data_fid}, offset 0, count 0) -> {status_name(st_z) if not served(st_z) else f'{st_z}, {len(chunk_z)} bytes'}"
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("a zero-count pread answers 0 with no bytes, not an error", ok, detail)
    # The file to EOF, twice, through ONE loop applied to two fetchers: rising
    # offsets, one chunk per request, until the export answers 0, with the
    # status checked against the bytes delivered on BOTH sides (the first
    # version checked it on the fid side only, so the oracle was held to a
    # looser standard than the subject, found by review). A short read is
    # continued from, not taken as EOF: it is legal, and a control that
    # shortens every chunk by one must still deliver the whole file. Bounded,
    # so a file that never ends the loop fails the check instead of hanging
    # it.
    MAX_CHUNKS = 64

    def read_to_eof(fetch, what):
        """(bytes, reason, saw_eof): `fetch(offset)` -> (status, chunk)."""
        got = b""
        try:
            for _ in range(MAX_CHUNKS):
                st, chunk = fetch(len(got))
                if not served(st):
                    return got, f"{what} at {len(got)} -> {status_name(st)}", False
                if st != len(chunk):
                    return got, f"{what} at {len(got)}: status {st} != {len(chunk)} bytes delivered", False
                if st == 0:
                    return got, "", True
                got += chunk
        except (RuntimeError, OSError) as exc:
            return got, f"{what}: no reply ({exc.__class__.__name__})", False
        return got, f"{what}: no EOF within {MAX_CHUNKS} chunks - pick a smaller data_path", False

    if d is not None and data_fid is not None:
        via_fid, stopped, saw_eof = read_to_eof(lambda off: d.op(pread(data_fid, off, NP_REMOTE_CHUNK)), "pread")
    else:
        via_fid, stopped, saw_eof = b"", "no data fid", False
    # The same file path-based, over fresh one-shot connections: the export's
    # NP_READ_AT arm, fsd's grant-bridged read, nothing shared with the fid path
    # past fsd's filesystem code.
    via_path, stopped_path, _ = read_to_eof(lambda off: one_op(host, port, read_at_frame(db, off, NP_REMOTE_CHUNK)), "read_at")
    stopped = stopped or stopped_path
    ok = (not stopped and via_fid == via_path and len(via_fid) > NP_REMOTE_CHUNK)
    detail = (f"{data_path}: {len(via_fid)} bytes through the fid, {len(via_path)} path-based, "
              f"{'equal' if via_fid == via_path else 'DIFFER'}, "
              f"{'longer' if len(via_fid) > NP_REMOTE_CHUNK else 'NOT longer'} than one chunk ({NP_REMOTE_CHUNK})"
              + (f" ({stopped})" if stopped else ""))
    check("a file longer than one chunk read to EOF through a fid equals the same file read path-based", ok, detail)
    try:
        if d is None or data_fid is None:
            raise RuntimeError("no data fid")
        st_c, _ = d.op(clunk(data_fid))
        st_after, _ = d.op(root)
        ok = saw_eof and st_c == 0 and served(st_after)
        detail = (f"EOF -> {'0' if saw_eof else 'never seen'}, clunk -> {status_name(st_c)}, "
                  f"then readdir -> {'served' if served(st_after) else status_name(st_after)}")
    except (RuntimeError, OSError) as exc:
        ok, detail = False, f"{exc}"
    check("EOF answers 0, the data fid clunks, and the session stays in phase", ok, detail)
    if d is not None:
        d.close()
    print(f"fid-gate: {failed} check(s) failed", flush=True)
    return failed



def do_path_gate(host, port):
    """The path-verb gate (step 6 of docs/roadmap/roadmap-fid-verbs.md): every
    path verb the export serves, end to end on a scratch file, one PASS/FAIL
    line each. It exists because step 6 folded the fid verbs into the export's
    ONE dispatch, and the fold rewrote the preamble every path verb runs
    through (the header decode, which request word carries the path length,
    the namespace resolution and the console / /net / remote refusals). The
    fid gate covers NP_OPEN/FSTAT/CLUNK/PREAD, readdir and stat; nothing
    covered NP_WRITE_FILE, NP_READ_AT, NP_WRITE_AT, NP_MV, NP_CHMOD, NP_TOUCH,
    NP_RM, NP_MKDIR, NP_RMDIR, or the console and /net arms, so a fold that
    broke any of them would have measured green.

    Each request is its own one-shot connection (the way these verbs have
    always been served), except the last check, which needs a session: an
    NP_OPEN of /net/ip and of /dev/cons must be refused FS_ERR_NO_SUCH_VERB
    (neither target has a fid model), and a path verb must still be served on
    the same session after.

    Writes /PGATE.TXT, /PGATE2.TXT, /PGATE3.TXT and /PGATED on the export's
    disk and removes them at the end. NP_CHMOD answers FS_ERR_NOT_SUPPORTED on
    FAT32 (no mode to set) and 0 on ext2; both mean the arm reached fsd, and
    either is accepted - FS_ERROR or FS_ERR_NO_SUCH_VERB is not.

    Shown failing by mutating the export's path-word selection (every path
    verb then reads its path length from the wrong word).
    """
    failed = 0

    def check(name, ok, detail):
        nonlocal failed
        print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)
        if not ok:
            failed += 1

    def op(np_msg):
        return one_op(host, port, np_msg)

    def path_op(verb, path, a1=0, a2=0, data=b""):
        pb = path.encode()
        return op(build_frame(verb, 0, [len(pb), a1, a2], pb + data))

    def read_at(path, offset, want):
        return op(read_at_frame(path.encode(), offset, want))

    def stat(path):
        return op(stat_frame(path.encode()))

    def stat_size(path):
        st, rec = stat(path)
        if st != STAT_INFO_LEN or len(rec) < STAT_INFO_LEN:
            return None
        return int.from_bytes(rec[0:8], "little")

    f1, f2, f3, d1 = "/PGATE.TXT", "/PGATE2.TXT", "/PGATE3.TXT", "/PGATED"
    # 300 bytes: past any small-buffer path, well inside one inline write.
    content = b"".join(f"path-gate line {i:04d}\n".encode() for i in range(15))
    assert len(content) == 300, len(content)
    # A run that died mid-way (a dropped connection, a guest killed under it)
    # leaves its scratch names on the disk, and the next run then fails on a
    # leftover rather than on the fold. Sweep first, statuses ignored: on a
    # clean disk every one of these is a not-found. Not try/finally, which
    # cannot run after the connection that would do the removing is gone.
    for scratch in (f1, f2, f3):
        try:
            path_op(NP_RM, scratch)
        except (RuntimeError, OSError):
            pass
    try:
        path_op(NP_RMDIR, d1)
    except (RuntimeError, OSError):
        pass

    def run(name, fn):
        try:
            ok, detail = fn()
        except (RuntimeError, OSError) as exc:
            ok, detail = False, f"no reply ({exc.__class__.__name__}: {exc})"
        check(name, ok, detail)

    def t_write_file():
        st, _ = path_op(NP_WRITE_FILE, f1, len(content), data=content)
        st_r, got = read_at(f1, 0, NP_REMOTE_CHUNK)
        ok = st == 0 and st_r == len(content) and got == content
        return ok, f"write_file -> {status_name(st)}, read_at 0 -> {status_name(st_r) if not served(st_r) else f'{st_r} bytes'}, {'equal' if got == content else 'DIFFER'}"
    run("NP_WRITE_FILE creates the file and NP_READ_AT reads it back", t_write_file)

    def t_read_at_offset():
        st, got = read_at(f1, 100, 50)
        ok = st == 50 and got == content[100:150]
        return ok, f"read_at 100/50 -> {status_name(st) if not served(st) else f'{st} bytes'}, {'the right window' if got == content[100:150] else 'WRONG window'}"
    run("NP_READ_AT honours its offset and count", t_read_at_offset)

    def t_write_at():
        st, _ = path_op(NP_WRITE_AT, f1, 4, 3, data=b"XYZ")
        want = content[:4] + b"XYZ" + content[7:]
        st_r, got = read_at(f1, 0, NP_REMOTE_CHUNK)
        ok = st == 0 and got == want
        return ok, f"write_at 4 -> {status_name(st)}, read back {'patched in place' if got == want else 'WRONG'}"
    run("NP_WRITE_AT patches in place", t_write_at)

    def t_stat():
        size = stat_size(f1)
        return size == len(content), f"stat size -> {size}"
    run("NP_STAT reports the size", t_stat)

    def t_mv():
        src, dst = f1.encode(), f2.encode()
        st, _ = op(build_frame(NP_MV, 0, [len(src), len(dst)], src + dst))
        st_old, _ = stat(f1)
        st_r, got = read_at(f2, 0, NP_REMOTE_CHUNK)
        want = content[:4] + b"XYZ" + content[7:]
        ok = st == 0 and not served(st_old) and st_old != FS_ERR_NO_SUCH_VERB and got == want
        return ok, f"mv -> {status_name(st)}, old name stat -> {status_name(st_old)}, new name reads {'the content' if got == want else 'WRONG'}"
    run("NP_MV renames: the old name is gone and the new one has the bytes", t_mv)

    def t_chmod():
        st, _ = path_op(NP_CHMOD, f2, 0o600)
        ok = st in (0, FS_ERR_NOT_SUPPORTED)
        return ok, f"chmod 0600 -> {status_name(st)}{' (a filesystem with no modes; the arm reached fsd)' if st == FS_ERR_NOT_SUPPORTED else ''}"
    run("NP_CHMOD reaches fsd (0, or FS_ERR_NOT_SUPPORTED where modes do not exist)", t_chmod)

    def t_touch():
        st, _ = path_op(NP_TOUCH, f3)
        size = stat_size(f3)
        return st == 0 and size == 0, f"touch -> {status_name(st)}, stat size -> {size}"
    run("NP_TOUCH creates an empty file", t_touch)

    def t_mkdir_rmdir():
        st, _ = path_op(NP_MKDIR, d1)
        st_l, listing = path_op(NP_READDIR, "/", 4096)
        listed = served(st_l) and (d1[1:] + "/").encode() in listing.split(b"\n")
        st_rm, _ = path_op(NP_RMDIR, d1)
        st_l2, listing2 = path_op(NP_READDIR, "/", 4096)
        gone = served(st_l2) and (d1[1:] + "/").encode() not in listing2.split(b"\n")
        ok = st == 0 and listed and st_rm == 0 and gone
        return ok, f"mkdir -> {status_name(st)}, listed {listed}, rmdir -> {status_name(st_rm)}, gone {gone}"
    run("NP_MKDIR then NP_RMDIR, seen by NP_READDIR between", t_mkdir_rmdir)

    def t_rm():
        st2, _ = path_op(NP_RM, f2)
        st3, _ = path_op(NP_RM, f3)
        s2, _ = stat(f2)
        s3, _ = stat(f3)
        ok = st2 == 0 and st3 == 0 and not served(s2) and not served(s3)
        return ok, f"rm -> {status_name(st2)}, {status_name(st3)}; stat after -> {status_name(s2)}, {status_name(s3)}"
    run("NP_RM removes both files", t_rm)

    def t_console():
        line = b"path-gate: hello from the host\n"
        st, _ = path_op(NP_WRITE, "/dev/cons", len(line), data=line)
        st_r, _ = read_at("/dev/cons", 0, 16)
        ok = st == 0 and st_r == FS_ERR_NO_SUCH_VERB
        return ok, f"write -> {status_name(st)} (look for the line on the guest console), read -> {status_name(st_r)}"
    run("the console arm: NP_WRITE to /dev/cons served, a read refused as no arm", t_console)

    def t_net():
        st, got = path_op(NP_READ, "/net/ip", 0, 64)
        text = got.decode("latin1").strip()
        ok = served(st) and text.count(".") == 3 and all(p.isdigit() for p in text.split("."))
        return ok, f"read /net/ip -> {status_name(st) if not served(st) else text!r}"
    run("the /net arm: NP_READ of /net/ip answers this machine's address", t_net)

    def t_open_non_fsd():
        s = Session(host, port)
        try:
            st, _ = s.open()
            if st != 0:
                return False, f"session refused: {status_name(st)}"
            # /net/tcp/clone and /net/tcp too, not just /net/ip: the /net
            # arm hands the whole /tcp subtree to the dial code BEFORE it
            # looks at the verb, so an open that reaches it is answered by
            # the clone/ctl/data logic with a bare status and no log line -
            # which is what the first fold did, and this check could not see
            # (review of the step-6 PR). The refusal has to happen at the
            # resolve point, for every non-fsd target, and this is what
            # measures that it does.
            targets = (b"/net/ip", b"/net/tcp/clone", b"/net/tcp", b"/dev/cons")
            got = [s.op(open_frame(t))[0] for t in targets]
            st_after, _ = s.op(stat_frame(b"/EFI/ORBS/INIT.CFG"))
            ok = all(g == FS_ERR_NO_SUCH_VERB for g in got) and st_after == STAT_INFO_LEN
            opens = ", ".join(f"open {t.decode()} -> {status_name(g)}" for t, g in zip(targets, got))
            return ok, f"{opens}, then stat on the session -> {status_name(st_after) if not served(st_after) else 'served'}"
        finally:
            s.close()
    run("NP_OPEN of every non-fsd target refused FS_ERR_NO_SUCH_VERB on a session, and a path verb still served after", t_open_non_fsd)

    print(f"path-gate: {failed} check(s) failed", flush=True)
    return failed

# The impersonation gate's fixtures on the ext2 image (the Makefile stages
# both). PRIVATE is 0600 and owned by `user`, so only `user` (and root) may read
# it; its content is compared, so a served row is shown to have read THAT file.
IMPERSONATE_PRIVATE = "/Users/user/PRIVATE.TXT"
IMPERSONATE_PRIVATE_TEXT = b"only user may read this\n"
IMPERSONATE_PUBLIC = "/HELLO.TXT"

# What each row must answer, by stage of docs/roadmap/roadmap-user-keys.md.
# True is served, False refused. Stage 0 is `main` before the arc, where the gap
# is open: the gate's own control is that both rows are SERVED there, because a
# gate that already passes on the code it is meant to catch proves nothing.
# Stage 1 is root squash: the root claim is refused, and `user` is still
# claimable by anyone until the credential lands (step 7).
#
# A REFUSAL MEANS ONE OF THESE, not any status above the error band. A row that
# expects refused and passed on FS_ERR_NOT_FOUND or FS_ERR_BUSY would report the
# squash working because path resolution broke or the budget ran out. These two
# are the export's answers about WHO is asking: the name or key is refused
# (FS_ERR_AUTH), or the resolved user may not (FS_ERR_PERM).
IMPERSONATE_REFUSALS = (FS_ERR_AUTH, FS_ERR_PERM)
# A stage is what the run CLAIMS about the code it runs against. Stages 0 and
# 1 describe trees before user-keys step 7: against today's tree, whose dev
# registry lists `user`, their row 2 is refused, and the run to make is stage 7.
IMPERSONATE_STAGES = {
    0: {"row 1": True, "row 2": True},
    1: {"row 1": False, "row 2": True},
    # User-keys step 7: netd's export reads /etc/cluster/users. Every refusal
    # is "auth", FS_ERR_AUTH exactly: an FS_ERR_PERM would mean the claim was
    # SERVED as the user and only the file's mode stopped it.
    7: {"row 1": "auth", "row 2": "auth", "row 3": "auth", "row 4": True, "row 5": True},
}


def do_impersonate_gate(host, port, stage):
    """The impersonation gate: step 0 of docs/roadmap/roadmap-user-keys.md.

    Signs as `intruder`, an AUTHORIZED machine that nobody logged in on, and
    CLAIMS users: row 1 claims root and reads /etc/shadow, row 2 claims `user`
    and reads a file only `user` may read. Today both are served, which is the
    gap the plan closes; the stage argument says which answers are expected.

    Needs the ext2 image, the only one where fsd enforces modes. Four controls
    run first, because each way the rows could read "served" or "refused" for
    the wrong reason has one:

    - the export enforces modes at all (`user` claiming /etc/shadow is refused),
      or served rows would only show a disk that checks nothing;
    - the intruder key is authorized on this image (a public file is served),
      or every row would read refused and look like a squash;
    - an UNAUTHORIZED key is refused, so it is the intruder's line, not a
      permissive export, that lets the rows in;
    - the private file is 0600 and owned by uid 1000, observed through the
      `host` identity claiming root, so row 2 reads a file that really is
      `user`'s alone.

    Rows 3 to 5 (from stage 7, user-keys step 7) carry credentials: row 3
    `user`'s made from a wrong password, row 4 `user`'s own, row 5 none, for
    `guest`, whom the dev registry does not list. Before stage 7 they are n/a.

    The two controls that need a served non-root claim claim `guest`, the
    unregistered user, at every stage: from stage 7 an uncredentialed claim of
    `user` is refused before modes are ever consulted.
    """
    want = IMPERSONATE_STAGES.get(stage)
    if want is None:
        sys.exit(f"impersonate-gate: unknown stage {stage} "
                 f"(known: {', '.join(str(k) for k in sorted(IMPERSONATE_STAGES))})")
    failed = 0
    intruder = dev_seed(DEV_PEER_LABELS["intruder"])
    trusted = dev_seed(DEV_PEER_LABELS["host"])
    nobody = dev_seed("impersonate-gate-unauthorized")

    def check(name, ok, detail):
        nonlocal failed
        print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}", flush=True)
        if not ok:
            failed += 1

    def op(np_msg, seed, user, password=None, mode=None):
        """One signed request as `user`, signed by `seed`, credentialed with
        `password` if one is given. The exception is returned rather than
        raised, so a dead connection reads as its own outcome and never as a
        refusal."""
        if password is None:
            frame, nonce = signed_frame(np_msg, seed, user=user.encode())
        else:
            frame, nonce = credentialed_frame(np_msg, seed, password, user=user.encode(), mode=mode)
        try:
            with socket.create_connection((host, port), timeout=10) as s:
                s.sendall(frame)
                return recv_reply(s, nonce, peer_key=peer_key())
        except (RuntimeError, OSError) as exc:
            return None, f"{exc.__class__.__name__}: {exc}"

    def read(path, seed, user, password=None, mode=None):
        pb = path.encode()
        return op(build_frame(NP_READ, 0, [len(pb), 0, 4096], pb), seed, user, password, mode)

    def outcome(status, data):
        if status is None:
            return f"no reply ({data})"
        if served(status):
            return f"served, {len(data)} bytes"
        return f"refused {status_name(status)}"

    print(f"impersonate-gate: stage {stage}, signing as `intruder`", flush=True)

    st, data = read("/etc/shadow", intruder, "guest")
    check("control: the export enforces modes (`guest` claiming /etc/shadow is refused)",
          st == FS_ERR_PERM,
          outcome(st, data) + ("" if st == FS_ERR_PERM else
                               " - an export that serves this enforces nothing, so rows 1 and 2 "
                               "would prove nothing (FAT32 image? this gate needs ext2)"))

    st, data = read(IMPERSONATE_PUBLIC, intruder, "guest")
    check("control: the intruder key is authorized here (`guest` is served a public file)",
          st is not None and served(st),
          outcome(st, data) + ("" if st != FS_ERR_AUTH else
                               " - an image built before `intruder` was added to "
                               "mkclusterkeys.py refuses every row, which would read as a squash"))

    st, data = read("/etc/shadow", nobody, "root")
    check("control: an unauthorized key claiming root is refused",
          st == FS_ERR_AUTH, outcome(st, data))

    pb = IMPERSONATE_PRIVATE.encode()
    st, rec = op(stat_frame(pb), trusted, "root")
    if st == STAT_INFO_LEN and len(rec) >= STAT_INFO_LEN and rec[26]:
        mode = int.from_bytes(rec[20:22], "little") & 0o7777
        uid = int.from_bytes(rec[22:24], "little")
        gid = int.from_bytes(rec[24:26], "little")
        ok = mode == 0o600 and uid == 1000
        detail = f"mode={mode:04o} uid={uid} gid={gid}"
    else:
        ok, detail = False, f"no mode record: {outcome(st, rec)}"
    check(f"control: {IMPERSONATE_PRIVATE} is `user`'s alone (0600, uid 1000, seen as host/root)",
          ok, detail)

    def row(label, text, st, data, good_data):
        expect = want[label]
        if st is None:
            check(f"{label}: {text}", False, outcome(st, data))
            return
        got = served(st)
        if got and not good_data(data):
            check(f"{label}: {text}", False, f"served, but not the expected bytes: {data[:40]!r}")
            return
        if expect is True:
            ok, said = got, "served"
        elif expect == "auth":
            ok, said = st == FS_ERR_AUTH, "refused FS_ERR_AUTH"
        else:
            ok, said = st in IMPERSONATE_REFUSALS, "refused FS_ERR_AUTH or FS_ERR_PERM"
        check(f"{label}: {text}", ok, f"{outcome(st, data)}; stage {stage} expects {said}")

    st, data = read("/etc/shadow", intruder, "root")
    row("row 1", "intruder claims root, reads /etc/shadow", st, data,
        lambda d: d.startswith(b"root:"))

    st, data = read(IMPERSONATE_PRIVATE, intruder, "user")
    row("row 2", f"intruder claims `user`, reads {IMPERSONATE_PRIVATE}", st, data,
        lambda d: d == IMPERSONATE_PRIVATE_TEXT)

    if "row 3" not in want:
        print("[n/a ] rows 3 to 5: credentials and the registry, from stage 7", flush=True)
    else:
        st, data = read(IMPERSONATE_PRIVATE, intruder, "user", password=b"not-users-password")
        row("row 3", f"intruder claims `user` with a wrong-password credential, reads {IMPERSONATE_PRIVATE}",
            st, data, lambda d: d == IMPERSONATE_PRIVATE_TEXT)
        st, data = read(IMPERSONATE_PRIVATE, intruder, "user", password=b"user")
        row("row 4", f"intruder claims `user` with `user`'s credential, reads {IMPERSONATE_PRIVATE}",
            st, data, lambda d: d == IMPERSONATE_PRIVATE_TEXT)
        st, data = read(IMPERSONATE_PUBLIC, intruder, "guest")
        row("row 5", f"intruder claims `guest` (unregistered), no credential, reads {IMPERSONATE_PUBLIC}",
            st, data, lambda d: len(d) > 0)
        # Each of step 6's misbehaving credentials, wrong in exactly one way,
        # must be refused FS_ERR_AUTH; row 4 above is the same request made
        # honestly, so a refusal here is the binding the mode breaks.
        for mode in CRED_MODES:
            st, data = read(IMPERSONATE_PRIVATE, intruder, "user", password=b"user", mode=mode)
            check(f"misbehaving: a '{mode}' credential for `user` is refused",
                  st == FS_ERR_AUTH, outcome(st, data))
        # A `cpu` run refused for its block is told so as TEXT: the export
        # finds the verb past a block it cannot read by the block's own clen
        # (the high review of step 7; it answered a framed status, which a
        # `cpu` caller prints as binary).
        for mode in ("unknown-kind", "bad-length"):
            cmd = b"id"
            frame, _ = credentialed_frame(build_frame(NP_RUN, 0, [len(cmd), 0, 0, 0], cmd), intruder,
                                          b"user", user=b"user", mode=mode)
            try:
                with socket.create_connection((host, port), timeout=10) as s:
                    s.sendall(frame)
                    out = b""
                    while chunk := s.recv(4096):
                        out += chunk
                text = out.decode("latin-1")
            except OSError as exc:
                text = f"no reply ({exc})"
            check(f"a `cpu` run with a '{mode}' credential is refused as text",
                  text.startswith("cpu: the request's credential cannot be read"), repr(text[:80]))
        # Rule 1 as ninep-abi words it: the root flag serves root without a
        # credential, so one present and wrong is not read either (pinned in
        # np9p_server.py's self-test too). `host` is root-flagged.
        st, data = read("/etc/shadow", trusted, "root", password=b"not-roots-password")
        check("rule 1: a flagged peer claiming root with a wrong credential is served",
              st is not None and served(st) and data.startswith(b"root:"), outcome(st, data))
        # And without the flag, root's own credential cannot help while root
        # is unregistered here (the dev registry lists `user` only).
        st, data = read("/etc/shadow", intruder, "root", password=b"root")
        check("rule 1: an unflagged peer claiming root with root's credential, root unregistered, "
              "is refused", st == FS_ERR_AUTH, outcome(st, data))

    print(f"impersonate-gate: {failed} check(s) failed", flush=True)
    return failed


def np_readfile(host, port, path, want=512):
    pb = path.encode()
    return one_op(host, port, build_frame(NP_READ_FILE, 0, [len(pb), want], pb))


def np_writefile(host, port, path, data):
    pb = path.encode()
    # NP_WRITE_FILE: a0 = path len, a1 = data len; payload = path ++ data.
    msg = build_frame(NP_WRITE_FILE, 0, [len(pb), len(data)], pb + data)
    return one_op(host, port, msg)


def do_dial(host, port, dst_ip, dst_port, request):
    """Drive the GUEST's /net/tcp to dial dst_ip:dst_port out of ITS nic, over the
    export - "use the guest's network from here". Prints the response bytes."""
    import time
    base = "/net/tcp"
    st, data = np_readfile(host, port, base + "/clone")
    if st == REPLY_UNVERIFIED:
        print("status: REPLY NOT VERIFIED"); sys.exit(1)
    if st == FS_ERR_AUTH:
        print("status: AUTH FAILED"); sys.exit(1)
    if st >= ERR_BAND_FLOOR or not data.strip().isdigit():
        print(f"clone failed (status 0x{st:016x})"); sys.exit(1)
    n = int(data.strip())
    print(f"[clone] connection {n}")
    st, _ = np_writefile(host, port, f"{base}/{n}/ctl", f"connect {dst_ip}!{dst_port}".encode())
    if st >= ERR_BAND_FLOOR:
        print(f"connect failed (status 0x{st:016x})"); sys.exit(1)
    # Poll status until Established.
    for _ in range(50):
        st, data = np_readfile(host, port, f"{base}/{n}/status", want=16)
        s = data.split(b"\n")[0].decode("latin1", "replace")
        if s.startswith("Established"):
            print(f"[status] {s}"); break
        if s.startswith("Closed") or s.startswith("Reset"):
            print(f"[status] {s} - refused/unreachable"); sys.exit(1)
        time.sleep(0.1)
    else:
        print("connect timed out"); sys.exit(1)
    if request:
        np_writefile(host, port, f"{base}/{n}/data", request)
    print("[response]")
    got = b""
    empties = 0
    reset = False
    for _ in range(400):
        st, data = np_readfile(host, port, f"{base}/{n}/data", want=512)
        if st >= ERR_BAND_FLOOR:
            break
        if data:
            got += data; empties = 0
            continue
        st, sdata = np_readfile(host, port, f"{base}/{n}/status", want=16)
        line = sdata.split(b"\n")[0]
        if line.startswith(b"Closed") or line.startswith(b"Reset"):
            # `Reset`: the connection was cut short (the peer's RST, or netd
            # giving up), so what came is not the whole of it.
            reset = line.startswith(b"Reset")
            break
        empties += 1
        if empties > 40:
            break
        time.sleep(0.05)
    np_writefile(host, port, f"{base}/{n}/ctl", b"close")
    sys.stdout.buffer.write(got)
    sys.stdout.flush()
    if reset:
        print(f"\n[reset] {len(got)} bytes received before the connection was reset; not the whole response")
        sys.exit(1)
    print(f"\n[done] {len(got)} bytes received")


def do_serve(host, port, announce_port, extern_port, response):
    """Drive the GUEST's /net/tcp DIAL-IN over the export: announce a port on the
    guest's NIC, then a host socket connects to the guest at that port (via the
    hostfwd `extern_port`) as the external client; the guest accepts, we relay
    the request/response over the export, and the external client sees the reply.
    Proves "accept inbound on the guest's network, served from here.\""""
    import time
    base = "/net/tcp"
    st, data = np_readfile(host, port, base + "/clone")
    if st >= ERR_BAND_FLOOR or not data.strip().isdigit():
        print(f"clone failed (0x{st:016x})"); sys.exit(1)
    n = int(data.strip())
    print(f"[clone] listener {n}")
    st, _ = np_writefile(host, port, f"{base}/{n}/ctl", f"announce {announce_port}".encode())
    if st >= ERR_BAND_FLOOR:
        print(f"announce failed (0x{st:016x})"); sys.exit(1)
    print(f"[announce] listening on guest:{announce_port}")

    # The external client connects to the guest at announce_port (hostfwd).
    ext = socket.create_connection(("localhost", extern_port), timeout=10)
    req = b"PING-FROM-EXTERNAL-CLIENT\r\n"
    ext.sendall(req)
    print(f"[external] connected to localhost:{extern_port} (-> guest:{announce_port}), sent {len(req)} bytes")

    # Accept: poll listen for the accepted connection M.
    m = None
    for _ in range(50):
        st, data = np_readfile(host, port, f"{base}/{n}/listen", want=16)
        if st < ERR_BAND_FLOOR and data.strip().isdigit():
            m = int(data.strip()); break
        time.sleep(0.1)
    if m is None:
        print("no connection accepted (timeout)"); sys.exit(1)
    print(f"[listen] accepted connection {m}")

    # Read the request the external client sent (relayed through the guest).
    got_req = b""
    for _ in range(50):
        st, data = np_readfile(host, port, f"{base}/{m}/data", want=512)
        if st < ERR_BAND_FLOOR and data:
            got_req += data; break
        time.sleep(0.05)
    print(f"[request] guest relayed: {got_req!r}")

    # Respond, then close.
    np_writefile(host, port, f"{base}/{m}/data", response)
    np_writefile(host, port, f"{base}/{m}/ctl", b"close")

    # The external client should receive the response the guest relayed.
    ext.settimeout(10)
    got_resp = b""
    try:
        while True:
            chunk = ext.recv(4096)
            if not chunk:
                break
            got_resp += chunk
    except OSError:
        pass
    ext.close()
    np_writefile(host, port, f"{base}/{n}/ctl", b"close")  # stop listening
    print(f"[external] received: {got_resp!r}")
    if got_resp.strip() == response.strip():
        print("[OK] external client got the response served from the export side")
    else:
        print("[FAIL] response mismatch"); sys.exit(1)


def main():
    if "--help" in sys.argv or "-h" in sys.argv:
        print(__doc__)
        return
    args = sys.argv[1:]
    # `--legacy-mac[=<key>]`: send a frame in the RETIRED shared-key format,
    # which the guest must refuse. This is the flag day's negative control - a
    # test that cannot produce an old frame cannot show that one is rejected.
    global LEGACY_MAC_KEY
    for i, a in enumerate(list(args)):
        if a == "--legacy-mac":
            LEGACY_MAC_KEY = b"ouroboros-dev-cluster-key-v1"
            del args[i]
            break
        if a.startswith("--legacy-mac="):
            LEGACY_MAC_KEY = a[len("--legacy-mac="):].encode()
            del args[i]
            break
    # `--user <name>`: who this request claims to be (default root). The guest
    # applies ITS permission model to that name, so this is what makes an
    # unprivileged remote read testable from the host.
    # `--sign=<label>`: sign with a DIFFERENT seed - which is how a key the guest
    # does NOT authorize gets tested. Signing itself is no longer opt-in, so a
    # bare `--sign` is accepted and means the default identity.
    #
    # NOT `--sign <label>` with a heuristic: guessing whether the next token is a
    # label or a positional silently swallowed arguments. `read --sign FILE 0 100`
    # signed with the label "FILE" and read the path "0" - a test that would have
    # "proved" a refusal for entirely the wrong reason.
    global SIGN_LABEL, SIGN_KEY
    for i, a in enumerate(list(args)):
        if a == "--sign":
            # A bare `--sign` means the default identity. But `--sign nobody`
            # is the likeliest typo for the documented control, and it used to
            # leave "nobody" as an ignored positional and sign with the DEFAULT
            # key - so a run meant to prove an unauthorized key is refused
            # instead proved an authorized one is served, silently. The
            # `leftover` check below cannot catch it: the orphan is not a flag.
            # Refuse rather than guess which was meant.
            if i + 1 < len(args) and not args[i + 1].startswith("-"):
                sys.exit(f"--sign takes no separate argument; write "
                         f"--sign={args[i + 1]} (or a bare --sign for the "
                         f"default identity)")
            del args[i]
            break
        if a.startswith("--sign="):
            SIGN_LABEL = a[len("--sign="):]
            del args[i]
            break
    SIGN_KEY = dev_seed(SIGN_LABEL)
    # `--peer=<node>`: whose signature to expect on the reply. Recorded, not
    # derived - see `peer_key()`. The short dev node name is translated to the
    # seed label that node's key is really derived from.
    #
    # AN UNKNOWN NAME IS AN ERROR, not a fallback. It used to pass the raw
    # string through, so `--peer=nodeb` derived a key NO MACHINE HOLDS and the
    # run printed "REPLY NOT VERIFIED" - which it would also print against an
    # exporter that wrongly accepted any authorized signature. The control then
    # passes for the wrong reason, which is the exact defect
    # `check_dev_peer_labels` was added to prevent, reachable through a typo.
    # `--peer-label=` below is the escape hatch for a deliberately-nobody key,
    # where saying so explicitly is the point.
    global PEER_LABEL, DIAL_HOST
    peer_given = False
    for i, a in enumerate(list(args)):
        if a.startswith("--peer="):
            want = a[len("--peer="):]
            if want not in DEV_PEER_LABELS:
                sys.exit(f"--peer={want}: unknown node (known: "
                         f"{', '.join(sorted(DEV_PEER_LABELS))}); "
                         f"use --peer-label=<seed> for a key no machine holds")
            PEER_LABEL = DEV_PEER_LABELS[want]
            peer_given = True
            del args[i]
            break
    for i, a in enumerate(list(args)):
        if a.startswith("--peer-label="):
            PEER_LABEL = a[len("--peer-label="):]
            peer_given = True
            del args[i]
            break
    # `--password=<pw>`: credential every request for `--user` (AUTHNP05), with
    # a key derived from it in `--realm=<realm>` (the dev realm by default).
    # `--cred-misbehave=<mode>`: one of CRED_MODES, a credential a correct
    # export refuses. Written `=` form only, for the reason `--sign=` is.
    global PASSWORD, REALM, CRED_MISBEHAVE
    for flag in ("--password=", "--realm=", "--cred-misbehave="):
        for i, a in enumerate(list(args)):
            if a.startswith(flag):
                v = a[len(flag):]
                if flag == "--password=":
                    PASSWORD = v.encode()
                elif flag == "--realm=":
                    REALM = v.encode()
                else:
                    if v not in CRED_MODES:
                        sys.exit(f"--cred-misbehave={v}: one of {', '.join(CRED_MODES)}")
                    CRED_MISBEHAVE = v
                del args[i]
                break
    if CRED_MISBEHAVE is not None and PASSWORD is None:
        sys.exit("--cred-misbehave needs --password: it misbehaves in a credential")
    if "--user" in args:
        global USER
        i = args.index("--user")
        if i + 1 >= len(args):
            sys.exit("--user needs a name")
        USER = args[i + 1].encode()
        del args[i:i + 2]
    # EVERY FLAG MUST HAVE BEEN CONSUMED BY NOW.
    #
    # An unrecognised `--flag` used to fall through as an ignored positional, so
    # the request went out with DEFAULT settings while the operator believed
    # they had changed something - a negative control that quietly becomes a
    # successful authenticated run. `--key wrong` was documented as a control
    # for exactly that until the flag day removed the flag, and it did not start
    # failing, it started SUCCEEDING. A typo (`--sing=nobody`) does the same,
    # and so does a repeated flag, since each loop above deletes one and breaks.
    # `dial` and `serve` forward args[5:] to the guest as arbitrary text, so a
    # `--`-prefixed word there is payload, not a flag. Everything up to the
    # fixed positionals is checked for every op.
    checked = args[:5] if (len(args) > 2 and args[2] in ("dial", "serve")) else args
    leftover = [a for a in checked if a.startswith("--")]
    if leftover:
        sys.exit(f"unknown or repeated option(s): {' '.join(leftover)}")
    if len(args) < 4 and not (len(args) == 3 and args[2] in ("session-gate", "fid-gate", "path-gate",
                                                           "impersonate-gate")):
        print(__doc__)
        sys.exit(2)
    host, port, op = args[0], int(args[1]), args[2]
    if not peer_given:
        PEER_LABEL, DIAL_HOST = None, host

    if op == "serve":
        # serve <host> <port> serve <announce_port> <extern_hostfwd_port> [response...]
        if len(args) < 5:
            print("usage: np9p_client.py <host> <port> serve <announce_port> <extern_port> [response...]")
            sys.exit(2)
        announce_port, extern_port = int(args[3]), int(args[4])
        response = ((" ".join(args[5:]) if len(args) > 5 else "HELLO-SERVED-VIA-GUEST") + "\r\n").encode()
        do_serve(host, port, announce_port, extern_port, response)
        return

    if op == "badwrite":
        # badwrite <host> <port> badwrite [path]
        #
        # A deliberately MALFORMED but correctly-SIGNED NP_WRITE_AT: a0 (the
        # path length) is 0xFFFF against a payload of a dozen bytes. The export
        # used to slice `&payload[a0..a0 + dlen]` without clamping the range
        # START, so this panicked netd - killing every live TCP connection,
        # dial slot and export session, and burning a supervisor restart.
        #
        # It needs a valid MAC, so it is a trusted-peer fault rather than an
        # open one - but a truncated or mis-built frame arrives here by
        # accident, which is the likelier way to meet it. Kept as a regression
        # probe: run it and the guest should answer an error and stay up.
        path = (args[3] if len(args) > 3 else "/HELLO.TXT").encode()
        np = build_frame(NP_WRITE_AT, 0, [0xFFFF, 0, 0, 0], path)
        try:
            status, data = one_op(host, port, np)
            print(f"guest answered status=0x{status:x} ({len(data)} bytes) - it survived")
        except Exception as exc:
            print(f"no usable answer: {exc!r}")
        return

    if op == "noverb":
        # noverb <host> <port> noverb [path] [verb]
        #
        # Send a correctly-signed request for a verb the export has NO ARM for -
        # NP_PWRITE by default, the one fid verb still unserved after step 6 of
        # docs/roadmap/roadmap-fid-verbs.md (it was NP_OPEN until step 5, then
        # NP_PREAD until step 6). The point is the STATUS the guest answers
        # with, not the data. The frame is the generic path-verb shape, which
        # for a fid verb puts the path length where the fid goes; that is fine
        # here, since the verb is refused before any fid is looked at (and on a
        # one-shot connection every fid verb is refused, session or not).
        #
        # Until 2026-09-05 that status was the generic FS_ERROR, which every
        # client renders as "no such file or directory" - a message about a
        # path, for a request whose path was fine. It is now
        # FS_ERR_NO_SUCH_VERB, and netd LOGS the verb number on the guest
        # console (a status code cannot carry it).
        #
        # THE CONTROL IS THE SECOND ARGUMENT: pass a verb the export DOES serve
        # (0x10c = NP_STAT) and this must NOT answer FS_ERR_NO_SUCH_VERB. A
        # probe that reports "not implemented" for everything, including what is
        # implemented, proves nothing about either.
        # `path` is REQUIRED, not defaulted: main() already exits on
        # `len(args) < 4`, so an `else "/"` default here could never be reached
        # and the usage line promised a bare `noverb` that only ever printed the
        # docstring.
        path = args[3].encode()
        verb = int(args[4], 0) if len(args) > 4 else NP_PWRITE
        np = build_frame(verb, 0, [len(path), 0, 0, 0], path)
        try:
            status, data = one_op(host, port, np)
            print(f"verb 0x{verb:x} path={path!r} -> {status_name(status)} "
                  f"({len(data)} bytes of data)")
        except Exception as exc:
            print(f"no usable answer: {exc!r}")
        return

    if op == "fid-gate":
        fid_path = args[3] if len(args) > 3 else "/EFI/ORBS/INIT.CFG"
        # The data check needs a file LONGER than NP_REMOTE_CHUNK; the gate
        # fails, rather than passes, on one that is not (see do_fid_gate).
        data_path = args[4] if len(args) > 4 else "/man/grep"
        sys.exit(min(do_fid_gate(host, port, fid_path, data_path), 125))

    if op == "keyed-gate":
        # A file LONGER than NP_REMOTE_CHUNK, and a non-root account the
        # image's /etc/passwd has (the ext2 image's is `user`).
        data_path = args[3] if len(args) > 3 else "/man/grep"
        # `guest`, not `user`: since user-keys step 7 the dev registry makes an
        # uncredentialed claim of `user` FS_ERR_AUTH before the session's user
        # is ever consulted, and check 5 needs a claim that is SERVED as a
        # non-root user. `guest` is the unregistered one.
        low_user = args[4] if len(args) > 4 else "guest"
        sys.exit(min(do_keyed_gate(host, port, data_path, low_user), 125))

    if op == "path-gate":
        sys.exit(min(do_path_gate(host, port), 125))

    if op == "impersonate-gate":
        # REQUIRED. It defaulted to 0, the pre-squash expectation, so a bare
        # run against today's tree reported row 1 as a failure and read like a
        # regression. The stage is what the run claims about the code, and a
        # claim should be stated, not defaulted.
        if len(args) < 4:
            sys.exit("impersonate-gate: give the stage the code is at "
                     f"({', '.join(str(k) for k in sorted(IMPERSONATE_STAGES))}); "
                     "1 is root squash, the current code")
        try:
            stage = int(args[3])
        except ValueError:
            sys.exit(f"impersonate-gate: the stage is a number, not {args[3]!r}")
        if PASSWORD is not None:
            # Refused, not ignored: every row is a claim made WITHOUT the
            # user's credential, which is what the gate exists to send.
            sys.exit("impersonate-gate: --password does not apply; the gate's claims carry "
                     "no credential on purpose")
        sys.exit(min(do_impersonate_gate(host, port, stage), 125))

    if op == "session-gate":
        hold = int(args[3]) if len(args) > 3 else 10
        sys.exit(min(do_session_gate(host, port, hold), 125))

    if op == "session":
        do_session(host, port, args[3])
        return

    if op == "keyed":
        do_keyed(host, port, args[3])
        return

    if op == "dial":
        # dial <host> <port> dial <dst_ip> <dst_port> [request words...]
        if len(args) < 5:
            print("usage: np9p_client.py <host> <port> dial <dst_ip> <dst_port> [request...]")
            sys.exit(2)
        dst_ip, dst_port = args[3], int(args[4])
        request = (" ".join(args[5:]) + "\r\n\r\n").encode() if len(args) > 5 else b""
        do_dial(host, port, dst_ip, dst_port, request)
        return

    path = args[3]
    pb = path.encode()

    if op == "cat":
        # The whole file, read from 0 to the answer of 0 bytes as the guest's
        # `cat` reads, 512 bytes (FS_DATA_MAX) a request, each on a connection
        # of its own as `read` makes one; its bytes alone on stdout, so the
        # output is the file. How a board's boot log is read with no serial
        # cable (`cat /proc/log`, testing-pi4.md section 6). A failed read
        # says where on stderr and exits 1, the bytes before it written.
        offset = 0
        while offset < CAT_MAX:
            status, data = one_op(host, port, build_frame(NP_READ, 0, [len(pb), offset, CAT_CHUNK], pb))
            if status == REPLY_UNVERIFIED or status >= ERR_BAND_FLOOR:
                why = "the reply was not verified" if status == REPLY_UNVERIFIED else f"status 0x{status:016x}"
                print(f"cat: {path} at offset {offset}: {why}", file=sys.stderr)
                sys.exit(1)
            if not data:
                return
            sys.stdout.buffer.write(data)
            sys.stdout.flush()
            offset += len(data)
        print(f"cat: {path} did not end in {CAT_MAX} bytes", file=sys.stderr)
        sys.exit(1)
    if op == "run":
        # `<path>` is the command line here. The reply is raw text, so this
        # returns before any of the framed-reply handling below.
        sys.stdout.write(run_op(host, port, path).decode("utf-8", "replace"))
        return
    if op == "readdir":
        np_msg = build_frame(NP_READDIR, 0, [len(pb), 4096], pb)
    elif op == "read":
        offset = int(args[4]) if len(args) > 4 else 0
        want = int(args[5]) if len(args) > 5 else 4096
        np_msg = build_frame(NP_READ, 0, [len(pb), offset, want], pb)
    elif op == "mv":
        # Two paths in one payload, lengths in a0/a1. Present because the
        # guest's own /bin/mv guards `mv f f` before fsd ever sees it, so the
        # server-side guard - the one that protects THIS path, where paths
        # arrive raw - had no client that could reach it.
        if len(args) < 5:
            sys.exit("mv needs <src> <dst>")
        src = args[3].encode()
        dst = args[4].encode()
        np_msg = build_frame(NP_MV, 0, [len(src), len(dst)], src + dst)
    elif op == "stat":
        # NP_STAT, not NP_READ_FILE. This op sent NP_READ_FILE with want=1 and
        # printed its byte count as a "size", which is a plausible-looking
        # answer produced by a completely different verb: NP_STAT is the only
        # verb reached through `ancestors_searchable` rather than
        # `path_allows`, so the one arm this tool could not exercise was the
        # one that most needed a foreign observer.
        np_msg = stat_frame(pb)
    else:
        print(f"unknown op {op!r}", file=sys.stderr)
        sys.exit(2)
    # one_op signs, sends, reads the reply, and verifies the reply MAC (reply-auth).
    status, data = one_op(host, port, np_msg)

    if status == REPLY_UNVERIFIED:
        print("status: REPLY NOT VERIFIED (the export answered, but not with the "
              "signature we expect from the host we dialled)")
        sys.exit(1)
    if status == FS_ERR_AUTH:
        # The wire cannot say WHICH half failed, and deliberately so - telling a
        # caller "the key was fine, the name was wrong" would enumerate accounts.
        print("status: AUTH FAILED (export refused our key, our --user name, "
              "or the frame format)")
        sys.exit(1)
    if status == NO_FS:
        print("status: NO FILESYSTEM on the export (its disk is not mounted, or "
              "fsd is restarting) - this one is worth retrying")
        sys.exit(1)
    if status == FS_ERR_NOT_FOUND:
        print("status: NOT FOUND on the export - for a whole request this means "
              "it has no readable /etc/passwd to resolve our name, which will "
              "not clear by itself")
        sys.exit(1)
    if status >= ERR_BAND_FLOOR:
        print(f"status: ERROR 0x{status:016x}")
        sys.exit(1)
    print(f"status: {status}")
    if op == "readdir":
        print("entries:")
        sys.stdout.write(data.decode("latin1"))
    elif op == "stat":
        # status is STAT_INFO_LEN on success; the record is in `data`.
        if len(data) < STAT_INFO_LEN:
            print(f"status: {status}; short stat record ({len(data)} bytes)")
            sys.exit(1)
        size = int.from_bytes(data[0:8], "little")
        flags = int.from_bytes(data[8:12], "little")
        kind = "dir" if flags & 1 else "file"
        line = f"{kind}  size={size}"
        if data[19]:
            year = int.from_bytes(data[12:14], "little")
            line += (f"  {year:04d}-{data[14]:02d}-{data[15]:02d} "
                     f"{data[16]:02d}:{data[17]:02d}:{data[18]:02d}")
        if data[26]:
            mode = int.from_bytes(data[20:22], "little")
            uid = int.from_bytes(data[22:24], "little")
            gid = int.from_bytes(data[24:26], "little")
            line += f"  mode={mode:04o} uid={uid} gid={gid}"
        else:
            line += "  (filesystem records no mode)"
        print(line)
    else:
        sys.stdout.buffer.write(data)
        sys.stdout.flush()


if __name__ == "__main__":
    main()
