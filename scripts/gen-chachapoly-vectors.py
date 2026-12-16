#!/usr/bin/env python3
"""Test vectors for the `chachapoly` crate, from two sources that are not it.

SSH's step 1 (docs/roadmap/roadmap-ssh.md): ChaCha20, Poly1305, RFC 8439's
AEAD and OpenSSH's chacha20-poly1305@openssh.com. Every expected value in
the crate's table is computed here by OpenSSL's `openssl` command (its
`enc -chacha20` and its `mac Poly1305`), which shares no code with the
Rust. The RFC's own Appendix A vectors are carried below as the RFC prints
them, extracted from its text by script (rfc-editor.org's rfc8439.txt,
2026-12-16) rather than typed, and OpenSSL must agree with every one of
them too: two oracles, each checking the other and both checking the crate.

OpenSSL's 16-byte ChaCha20 IV is the state's words 12 to 15: a 32-bit
little-endian block counter, then 12 bytes of nonce (RFC 8439's layout).
OpenSSH uses the original layout, a 64-bit counter in words 12 and 13 and
a 64-bit nonce in 14 and 15 (its chacha.c, `chacha_ivsetup`; the nonce is
the packet sequence number as a big-endian uint64, cipher-chachapoly.c).
With the counter below 2^32 the two agree once the nonce is given as four
zero bytes (the counter's high word) and the eight of the sequence number,
which is how the SSH cases are computed.

Prints `chachapoly/src/vectors.rs`. Regenerate with:

    python3 scripts/gen-chachapoly-vectors.py > chachapoly/src/vectors.rs

and `--check` (run by `make test`) recomputes every value and compares the
file whole. Needs OpenSSL 3 or later (`brew install openssl@3`), first on
PATH or named by OPENSSL=; macOS's own /usr/bin/openssl is LibreSSL, which
has no `mac` command, and is refused with a line saying so.

The cases beyond the RFC's are chosen where these go wrong if they go wrong:
lengths either side of the 64-byte block and the 16-byte Poly1305 block, an
empty input, a long one, keys whose clamped bits are set, and for SSH the
sequence numbers 0, 1 and 2^32 - 1 and packets from the shortest to several
blocks.
"""
import hashlib
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "chachapoly", "src", "vectors.rs")
OPENSSL = os.environ.get("OPENSSL", "openssl")

RFC_BLOCK = [
    ("rfc8439_a1_1", "0000000000000000000000000000000000000000000000000000000000000000", 0, "000000000000000000000000", (
            "76b8e0ada0f13d90405d6ae55386bd28bdd219b8a08ded1aa836efcc8b770dc7"
            "da41597c5157488d7724e03fb8d84a376a43b8f41518a11cc387b669b2ee6586"
        )),
    ("rfc8439_a1_2", "0000000000000000000000000000000000000000000000000000000000000000", 1, "000000000000000000000000", (
            "9f07e7be5551387a98ba977c732d080dcb0f29a048e3656912c6533e32ee7aed"
            "29b721769ce64e43d57133b074d839d531ed1f28510afb45ace10a1f4b794d6f"
        )),
    ("rfc8439_a1_3", "0000000000000000000000000000000000000000000000000000000000000001", 1, "000000000000000000000000", (
            "3aeb5224ecf849929b9d828db1ced4dd832025e8018b8160b82284f3c949aa5a"
            "8eca00bbb4a73bdad192b5c42f73f2fd4e273644c8b36125a64addeb006c13a0"
        )),
    ("rfc8439_a1_4", "00ff000000000000000000000000000000000000000000000000000000000000", 2, "000000000000000000000000", (
            "72d54dfbf12ec44b362692df94137f328fea8da73990265ec1bbbea1ae9af0ca"
            "13b25aa26cb4a648cb9b9d1be65b2c0924a66c54d545ec1b7374f4872e99f096"
        )),
    ("rfc8439_a1_5", "0000000000000000000000000000000000000000000000000000000000000000", 0, "000000000000000000000002", (
            "c2c64d378cd536374ae204b9ef933fcd1a8b2288b3dfa49672ab765b54ee27c7"
            "8a970e0e955c14f3a88e741b97c286f75f8fc299e8148362fa198a39531bed6d"
        )),
]
RFC_STREAM = [
    ("rfc8439_a2_1", "0000000000000000000000000000000000000000000000000000000000000000", 0, "000000000000000000000000",
     (
            "0000000000000000000000000000000000000000000000000000000000000000"
            "0000000000000000000000000000000000000000000000000000000000000000"
        ),
     (
            "76b8e0ada0f13d90405d6ae55386bd28bdd219b8a08ded1aa836efcc8b770dc7"
            "da41597c5157488d7724e03fb8d84a376a43b8f41518a11cc387b669b2ee6586"
        )),
    ("rfc8439_a2_2", "0000000000000000000000000000000000000000000000000000000000000001", 1, "000000000000000000000002",
     (
            "416e79207375626d697373696f6e20746f20746865204945544620696e74656e"
            "6465642062792074686520436f6e7472696275746f7220666f72207075626c69"
            "636174696f6e20617320616c6c206f722070617274206f6620616e2049455446"
            "20496e7465726e65742d4472616674206f722052464320616e6420616e792073"
            "746174656d656e74206d6164652077697468696e2074686520636f6e74657874"
            "206f6620616e204945544620616374697669747920697320636f6e7369646572"
            "656420616e20224945544620436f6e747269627574696f6e222e205375636820"
            "73746174656d656e747320696e636c756465206f72616c2073746174656d656e"
            "747320696e20494554462073657373696f6e732c2061732077656c6c20617320"
            "7772697474656e20616e6420656c656374726f6e696320636f6d6d756e696361"
            "74696f6e73206d61646520617420616e792074696d65206f7220706c6163652c"
            "207768696368206172652061646472657373656420746f"
        ),
     (
            "a3fbf07df3fa2fde4f376ca23e82737041605d9f4f4f57bd8cff2c1d4b7955ec"
            "2a97948bd3722915c8f3d337f7d370050e9e96d647b7c39f56e031ca5eb6250d"
            "4042e02785ececfa4b4bb5e8ead0440e20b6e8db09d881a7c6132f420e527950"
            "42bdfa7773d8a9051447b3291ce1411c680465552aa6c405b7764d5e87bea85a"
            "d00f8449ed8f72d0d662ab052691ca66424bc86d2df80ea41f43abf937d3259d"
            "c4b2d0dfb48a6c9139ddd7f76966e928e635553ba76c5c879d7b35d49eb2e62b"
            "0871cdac638939e25e8a1e0ef9d5280fa8ca328b351c3c765989cbcf3daa8b6c"
            "cc3aaf9f3979c92b3720fc88dc95ed84a1be059c6499b9fda236e7e818b04b0b"
            "c39c1e876b193bfe5569753f88128cc08aaa9b63d1a16f80ef2554d7189c411f"
            "5869ca52c5b83fa36ff216b9c1d30062bebcfd2dc5bce0911934fda79a86f6e6"
            "98ced759c3ff9b6477338f3da4f9cd8514ea9982ccafb341b2384dd902f3d1ab"
            "7ac61dd29c6f21ba5b862f3730e37cfdc4fd806c22f221"
        )),
    ("rfc8439_a2_3", "1c9240a5eb55d38af333888604f6b5f0473917c1402b80099dca5cbc207075c0", 42, "000000000000000000000002",
     (
            "2754776173206272696c6c69672c20616e642074686520736c6974687920746f"
            "7665730a446964206779726520616e642067696d626c6520696e207468652077"
            "6162653a0a416c6c206d696d737920776572652074686520626f726f676f7665"
            "732c0a416e6420746865206d6f6d65207261746873206f757467726162652e"
        ),
     (
            "62e6347f95ed87a45ffae7426f27a1df5fb69110044c0d73118effa95b01e5cf"
            "166d3df2d721caf9b21e5fb14c616871fd84c54f9d65b283196c7fe4f60553eb"
            "f39c6402c42234e32a356b3e764312a61a5532055716ead6962568f87d3f3f77"
            "04c6a8d1bcd1bf4d50d6154b6da731b187b58dfd728afa36757a797ac188d1"
        )),
]
RFC_POLY = [
    ("rfc8439_a3_1", "0000000000000000000000000000000000000000000000000000000000000000",
     (
            "0000000000000000000000000000000000000000000000000000000000000000"
            "0000000000000000000000000000000000000000000000000000000000000000"
        ),
     "00000000000000000000000000000000"),
    ("rfc8439_a3_2", "0000000000000000000000000000000036e5f6b5c5e06070f0efca96227a863e",
     (
            "416e79207375626d697373696f6e20746f20746865204945544620696e74656e"
            "6465642062792074686520436f6e7472696275746f7220666f72207075626c69"
            "636174696f6e20617320616c6c206f722070617274206f6620616e2049455446"
            "20496e7465726e65742d4472616674206f722052464320616e6420616e792073"
            "746174656d656e74206d6164652077697468696e2074686520636f6e74657874"
            "206f6620616e204945544620616374697669747920697320636f6e7369646572"
            "656420616e20224945544620436f6e747269627574696f6e222e205375636820"
            "73746174656d656e747320696e636c756465206f72616c2073746174656d656e"
            "747320696e20494554462073657373696f6e732c2061732077656c6c20617320"
            "7772697474656e20616e6420656c656374726f6e696320636f6d6d756e696361"
            "74696f6e73206d61646520617420616e792074696d65206f7220706c6163652c"
            "207768696368206172652061646472657373656420746f"
        ),
     "36e5f6b5c5e06070f0efca96227a863e"),
    ("rfc8439_a3_3", "36e5f6b5c5e06070f0efca96227a863e00000000000000000000000000000000",
     (
            "416e79207375626d697373696f6e20746f20746865204945544620696e74656e"
            "6465642062792074686520436f6e7472696275746f7220666f72207075626c69"
            "636174696f6e20617320616c6c206f722070617274206f6620616e2049455446"
            "20496e7465726e65742d4472616674206f722052464320616e6420616e792073"
            "746174656d656e74206d6164652077697468696e2074686520636f6e74657874"
            "206f6620616e204945544620616374697669747920697320636f6e7369646572"
            "656420616e20224945544620436f6e747269627574696f6e222e205375636820"
            "73746174656d656e747320696e636c756465206f72616c2073746174656d656e"
            "747320696e20494554462073657373696f6e732c2061732077656c6c20617320"
            "7772697474656e20616e6420656c656374726f6e696320636f6d6d756e696361"
            "74696f6e73206d61646520617420616e792074696d65206f7220706c6163652c"
            "207768696368206172652061646472657373656420746f"
        ),
     "f3477e7cd95417af89a6b8794c310cf0"),
    ("rfc8439_a3_4", "1c9240a5eb55d38af333888604f6b5f0473917c1402b80099dca5cbc207075c0",
     (
            "2754776173206272696c6c69672c20616e642074686520736c6974687920746f"
            "7665730a446964206779726520616e642067696d626c6520696e207468652077"
            "6162653a0a416c6c206d696d737920776572652074686520626f726f676f7665"
            "732c0a416e6420746865206d6f6d65207261746873206f757467726162652e"
        ),
     "4541669a7eaaee61e708dc7cbcc5eb62"),
    ("rfc8439_a3_5", "0200000000000000000000000000000000000000000000000000000000000000",
     "ffffffffffffffffffffffffffffffff",
     "03000000000000000000000000000000"),
    ("rfc8439_a3_6", "02000000000000000000000000000000ffffffffffffffffffffffffffffffff",
     "02000000000000000000000000000000",
     "03000000000000000000000000000000"),
    ("rfc8439_a3_7", "0100000000000000000000000000000000000000000000000000000000000000",
     (
            "fffffffffffffffffffffffffffffffff0ffffffffffffffffffffffffffffff"
            "11000000000000000000000000000000"
        ),
     "05000000000000000000000000000000"),
    ("rfc8439_a3_8", "0100000000000000000000000000000000000000000000000000000000000000",
     (
            "fffffffffffffffffffffffffffffffffbfefefefefefefefefefefefefefefe"
            "01010101010101010101010101010101"
        ),
     "00000000000000000000000000000000"),
    ("rfc8439_a3_9", "0200000000000000000000000000000000000000000000000000000000000000",
     "fdffffffffffffffffffffffffffffff",
     "faffffffffffffffffffffffffffffff"),
    ("rfc8439_a3_10", "0100000000000000040000000000000000000000000000000000000000000000",
     (
            "e33594d7505e43b900000000000000003394d7505e4379cd0100000000000000"
            "0000000000000000000000000000000001000000000000000000000000000000"
        ),
     "14000000000000005500000000000000"),
    ("rfc8439_a3_11", "0100000000000000040000000000000000000000000000000000000000000000",
     (
            "e33594d7505e43b900000000000000003394d7505e4379cd0100000000000000"
            "00000000000000000000000000000000"
        ),
     "13000000000000000000000000000000"),
]
RFC_KEYGEN = [
    ("rfc8439_a4_1", "0000000000000000000000000000000000000000000000000000000000000000", "000000000000000000000000", "76b8e0ada0f13d90405d6ae55386bd28bdd219b8a08ded1aa836efcc8b770dc7"),
    ("rfc8439_a4_2", "0000000000000000000000000000000000000000000000000000000000000001", "000000000000000000000002", "ecfa254f845f647473d3cb140da9e87606cb33066c447b87bc2666dde3fbb739"),
    ("rfc8439_a4_3", "1c9240a5eb55d38af333888604f6b5f0473917c1402b80099dca5cbc207075c0", "000000000000000000000002", "965e3bc6f9ec7ed9560808f4d229f94b137ff275ca9b3fcbdd59deaad23310ae"),
]
RFC_AEAD = [
    ("rfc8439_a5", "1c9240a5eb55d38af333888604f6b5f0473917c1402b80099dca5cbc207075c0", "000000000102030405060708", "f33388860000000000004e91",
     (
            "496e7465726e65742d4472616674732061726520647261667420646f63756d65"
            "6e74732076616c696420666f722061206d6178696d756d206f6620736978206d"
            "6f6e74687320616e64206d617920626520757064617465642c207265706c6163"
            "65642c206f72206f62736f6c65746564206279206f7468657220646f63756d65"
            "6e747320617420616e792074696d652e20497420697320696e617070726f7072"
            "6961746520746f2075736520496e7465726e65742d4472616674732061732072"
            "65666572656e6365206d6174657269616c206f7220746f206369746520746865"
            "6d206f74686572207468616e206173202fe2809c776f726b20696e2070726f67"
            "726573732e2fe2809d"
        ),
     (
            "64a0861575861af460f062c79be643bd5e805cfd345cf389f108670ac76c8cb2"
            "4c6cfc18755d43eea09ee94e382d26b0bdb7b73c321b0100d4f03b7f355894cf"
            "332f830e710b97ce98c8a84abd0b948114ad176e008d33bd60f982b1ff37c855"
            "9797a06ef4f0ef61c186324e2b3506383606907b6a7c02b0f9f6157b53c867e4"
            "b9166c767b804d46a59b5216cde7a4e99040c5a40433225ee282a1b0a06c523e"
            "af4534d7f83fa1155b0047718cbc546a0d072b04b3564eea1b422273f548271a"
            "0bb2316053fa76991955ebd63159434ecebb4e466dae5a1073a6727627097a10"
            "49e617d91d361094fa68f0ff77987130305beaba2eda04df997b714d6c6f2c29"
            "a6ad5cb4022b02709b"
        ),
     "eead9d67890cbb22392336fea1851f38"),
]


def det(label, n):
    """`n` bytes that are the same on every run and every machine: SHA-256
    in counter mode over a label. Not random, and not meant to be: an input
    is only a test input."""
    out = b""
    i = 0
    while len(out) < n:
        out += hashlib.sha256(f"{label}/{i}".encode()).digest()
        i += 1
    return out[:n]


def chacha(key, counter, nonce12, data):
    iv = counter.to_bytes(4, "little") + nonce12
    return subprocess.run(
        [OPENSSL, "enc", "-chacha20", "-K", key.hex(), "-iv", iv.hex(), "-nosalt"],
        input=data, capture_output=True, check=True).stdout


def poly(key, msg):
    return subprocess.run(
        [OPENSSL, "mac", "-macopt", "hexkey:" + key.hex(), "-binary", "Poly1305"],
        input=msg, capture_output=True, check=True).stdout


def pad16(n):
    return bytes((16 - n % 16) % 16)


def aead(key, nonce, aad, pt):
    """RFC 8439 section 2.8, from OpenSSL's two primitives."""
    otk = chacha(key, 0, nonce, bytes(32))
    ct = chacha(key, 1, nonce, pt)
    mac = aad + pad16(len(aad)) + ct + pad16(len(ct)) + len(aad).to_bytes(8, "little") + len(ct).to_bytes(8, "little")
    return ct, poly(otk, mac)


def ssh(key64, seq, packet):
    """chacha20-poly1305@openssh.com (OpenSSH's PROTOCOL.chacha20poly1305):
    K_2 is the first 32 bytes, K_1 the second; the length under K_1 at
    counter 0, the Poly1305 key the first 32 bytes of K_2's block 0, the
    rest under K_2 from block 1, the tag over the encrypted length and
    payload together."""
    k2, k1 = key64[:32], key64[32:]
    nonce = bytes(4) + seq.to_bytes(8, "big")
    enc = chacha(k1, 0, nonce, packet[:4]) + chacha(k2, 1, nonce, packet[4:])
    return enc, poly(chacha(k2, 0, nonce, bytes(32)), enc)


h = bytes.fromhex
STREAM_LENGTHS = [0, 1, 63, 64, 65, 129, 1000]
POLY_LENGTHS = [0, 1, 15, 16, 17, 31, 32, 33, 64, 1000]
AEAD_CASES = [(0, 0), (12, 0), (0, 1), (12, 114), (13, 64), (32, 1000)]
# (sequence number, packet length incl. the 4-byte length field)
SSH_CASES = [(0, 16), (1, 32), (3, 68), (4294967295, 64), (7, 129), (100, 1500)]


def problems_with_rfc():
    """Where OpenSSL and the RFC disagree: none, or the oracle is wrong."""
    bad = []
    for name, key, ctr, nonce, ks in RFC_BLOCK:
        if chacha(h(key), ctr, h(nonce), bytes(64)) != h(ks):
            bad.append(name)
    for name, key, ctr, nonce, pt, ct in RFC_STREAM:
        if chacha(h(key), ctr, h(nonce), h(pt)) != h(ct):
            bad.append(name)
    for name, key, msg, tag in RFC_POLY:
        if poly(h(key), h(msg)) != h(tag):
            bad.append(name)
    for name, key, nonce, otk in RFC_KEYGEN:
        if chacha(h(key), 0, h(nonce), bytes(32)) != h(otk):
            bad.append(name)
    for name, key, nonce, aad, pt, ct, tag in RFC_AEAD:
        if aead(h(key), h(nonce), h(aad), h(pt)) != (h(ct), h(tag)):
            bad.append(name)
    return bad


def rust():
    """The whole of chachapoly/src/vectors.rs."""
    L = [
        "//! Test vectors, generated by `scripts/gen-chachapoly-vectors.py`: do not edit.",
        "//! The `rfc8439_*` rows are RFC 8439's Appendix A as printed; every row's",
        "//! expected value is also OpenSSL's answer (`--check`, run by `make test`).",
        "//! Each field is lowercase hex.",
        "",
        "/// (name, key, counter, nonce, the 64-byte block)",
        "pub const BLOCK: &[(&str, &str, u32, &str, &str)] = &[",
    ]
    for name, key, ctr, nonce, _ in RFC_BLOCK:
        L.append(f'    ("{name}", "{key}", {ctr}, "{nonce}", "{chacha(h(key), ctr, h(nonce), bytes(64)).hex()}"),')
    L += ["];", "", "/// (name, key, counter, nonce, plaintext, ciphertext)",
          "pub const STREAM: &[(&str, &str, u32, &str, &str, &str)] = &["]
    rows = [(n, h(k), c, h(no), h(p)) for n, k, c, no, p, _ in RFC_STREAM]
    for n in STREAM_LENGTHS:
        rows.append((f"len_{n}", det(f"stream-key-{n}", 32), 7, det(f"stream-nonce-{n}", 12), det(f"stream-pt-{n}", n)))
    for name, key, ctr, nonce, pt in rows:
        L.append(f'    ("{name}", "{key.hex()}", {ctr}, "{nonce.hex()}", "{pt.hex()}", "{chacha(key, ctr, nonce, pt).hex()}"),')
    L += ["];", "", "/// (name, one-time key, message, tag)", "pub const POLY: &[(&str, &str, &str, &str)] = &["]
    rows = [(n, h(k), h(m)) for n, k, m, _ in RFC_POLY]
    for n in POLY_LENGTHS:
        rows.append((f"len_{n}", det(f"poly-key-{n}", 32), det(f"poly-msg-{n}", n)))
    rows.append(("clamped_bits_set", b"\xff" * 32, det("poly-msg-clamp", 80)))
    for name, key, msg in rows:
        L.append(f'    ("{name}", "{key.hex()}", "{msg.hex()}", "{poly(key, msg).hex()}"),')
    L += ["];", "", "/// (name, key, nonce, the Poly1305 one-time key)",
          "pub const KEYGEN: &[(&str, &str, &str, &str)] = &["]
    for name, key, nonce, _ in RFC_KEYGEN:
        L.append(f'    ("{name}", "{key}", "{nonce}", "{chacha(h(key), 0, h(nonce), bytes(32)).hex()}"),')
    L += ["];", "", "/// (name, key, nonce, aad, plaintext, ciphertext, tag)",
          "pub const AEAD: &[(&str, &str, &str, &str, &str, &str, &str)] = &["]
    rows = [(n, h(k), h(no), h(a), h(p)) for n, k, no, a, p, _, _ in RFC_AEAD]
    for alen, plen in AEAD_CASES:
        rows.append((f"aad_{alen}_pt_{plen}", det(f"aead-key-{alen}-{plen}", 32), det(f"aead-nonce-{alen}-{plen}", 12),
                     det(f"aead-aad-{alen}-{plen}", alen), det(f"aead-pt-{alen}-{plen}", plen)))
    for name, key, nonce, aad, pt in rows:
        ct, tag = aead(key, nonce, aad, pt)
        L.append(f'    ("{name}", "{key.hex()}", "{nonce.hex()}", "{aad.hex()}", "{pt.hex()}", "{ct.hex()}", "{tag.hex()}"),')
    L += ["];", "", "/// (name, 64-byte key, sequence number, packet, sealed packet, tag)",
          "pub const SSH: &[(&str, &str, u32, &str, &str, &str)] = &["]
    for seq, n in SSH_CASES:
        key = det(f"ssh-key-{seq}-{n}", 64)
        packet = (n - 4).to_bytes(4, "big") + det(f"ssh-body-{seq}-{n}", n - 4)
        enc, tag = ssh(key, seq, packet)
        L.append(f'    ("seq_{seq}_len_{n}", "{key.hex()}", {seq}, "{packet.hex()}", "{enc.hex()}", "{tag.hex()}"),')
    L += ["];", ""]
    return "\n".join(L)


def openssl_problem():
    """Why the `openssl` to be run cannot be the oracle, or None."""
    try:
        v = subprocess.run([OPENSSL, "version"], capture_output=True, text=True).stdout.strip()
    except OSError:
        return f"no `{OPENSSL}` to run"
    parts = v.split()
    if len(parts) < 2 or parts[0] != "OpenSSL" or not parts[1].split(".")[0].isdigit() \
            or int(parts[1].split(".")[0]) < 3:
        return f"`{OPENSSL}` is {v or 'unknown'}, and ChaCha20 and Poly1305 need OpenSSL 3 or later"
    return None


def main():
    why = openssl_problem()
    if why:
        print(f"gen-chachapoly-vectors: {why} (brew install openssl@3, or OPENSSL=/path/to/openssl)")
        sys.exit(1)
    bad = problems_with_rfc()
    if bad:
        print("gen-chachapoly-vectors: OpenSSL disagrees with RFC 8439 on: " + ", ".join(bad))
        sys.exit(1)
    text = rust()
    if "--check" in sys.argv:
        try:
            have = open(OUT).read()
        except OSError:
            have = ""
        if have != text:
            print("gen-chachapoly-vectors --check: chachapoly/src/vectors.rs is not this script's output "
                  "(regenerate: python3 scripts/gen-chachapoly-vectors.py > chachapoly/src/vectors.rs)")
            sys.exit(1)
        n = sum(text.count(f"pub const {k}:") for k in ("BLOCK", "STREAM", "POLY", "KEYGEN", "AEAD", "SSH"))
        rows = text.count('\n    ("')
        print(f"gen-chachapoly-vectors: {rows} vectors in {n} tables are OpenSSL's answers, "
              f"and OpenSSL agrees with RFC 8439's {len(RFC_BLOCK) + len(RFC_STREAM) + len(RFC_POLY) + len(RFC_KEYGEN) + len(RFC_AEAD)}")
        return
    sys.stdout.write(text)


if __name__ == "__main__":
    main()
