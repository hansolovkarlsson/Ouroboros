//! RFC 4251 section 5's data types, read from and written to byte slices:
//! `byte`, `boolean`, `uint32`, `string`, `mpint` and `name-list`.

/// A reader over one packet's payload. Every read is checked against what
/// is left; a short read answers `None` and leaves the reader where it was.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }

    /// How far into the payload the next read starts.
    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn byte(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    /// RFC 4251: any nonzero value is TRUE.
    pub fn boolean(&mut self) -> Option<bool> {
        Some(self.byte()? != 0)
    }

    pub fn u32(&mut self) -> Option<u32> {
        let b = self.buf.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let b = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(b)
    }

    pub fn string(&mut self) -> Option<&'a [u8]> {
        let start = self.pos;
        let n = self.u32()? as usize;
        let s = self.bytes(n);
        if s.is_none() {
            self.pos = start;
        }
        s
    }

    /// Whether every byte has been read.
    pub fn done(&self) -> bool {
        self.pos == self.buf.len()
    }
}

/// A writer into a fixed buffer. A write that does not fit sets a flag
/// and writes nothing more, so a caller checks once at the end ([`Writer::ok`])
/// rather than at every field.
pub struct Writer<'a> {
    buf: &'a mut [u8],
    pos: usize,
    overflow: bool,
}

impl<'a> Writer<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Writer { buf, pos: 0, overflow: false }
    }

    /// The written length, or `None` if anything did not fit.
    pub fn ok(&self) -> Option<usize> {
        if self.overflow {
            None
        } else {
            Some(self.pos)
        }
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        if self.overflow || self.buf.len() - self.pos < b.len() {
            self.overflow = true;
        } else {
            self.buf[self.pos..self.pos + b.len()].copy_from_slice(b);
            self.pos += b.len();
        }
        self
    }

    pub fn byte(&mut self, b: u8) -> &mut Self {
        self.bytes(&[b])
    }

    pub fn boolean(&mut self, b: bool) -> &mut Self {
        self.byte(u8::from(b))
    }

    pub fn u32(&mut self, n: u32) -> &mut Self {
        self.bytes(&n.to_be_bytes())
    }

    pub fn string(&mut self, s: &[u8]) -> &mut Self {
        match u32::try_from(s.len()) {
            Ok(n) => self.u32(n).bytes(s),
            Err(_) => {
                self.overflow = true;
                self
            }
        }
    }

    /// `n` as an mpint: the unsigned big-endian number in `n`, its leading
    /// zero bytes dropped, and one zero byte put back in front when the
    /// first remaining byte has its top bit set, since an mpint is signed.
    pub fn mpint(&mut self, n: &[u8]) -> &mut Self {
        let mut mp = [0u8; 4 + 1 + MPINT_MAX];
        let len = mpint(n, &mut mp);
        self.bytes(&mp[..len])
    }
}

/// The largest unsigned number [`mpint`] encodes, in bytes.
pub const MPINT_MAX: usize = 64;

/// Writes `n` (unsigned, big-endian, at most [`MPINT_MAX`] bytes) as an
/// mpint with its length field into `out`, which must hold
/// `5 + n.len()` bytes, and returns the length written.
pub fn mpint(n: &[u8], out: &mut [u8]) -> usize {
    assert!(n.len() <= MPINT_MAX);
    let skip = n.iter().take_while(|&&b| b == 0).count();
    let n = &n[skip..];
    let lead = usize::from(n.first().is_some_and(|&b| b & 0x80 != 0));
    let len = lead + n.len();
    out[..4].copy_from_slice(&(len as u32).to_be_bytes());
    out[4] = 0;
    out[4 + lead..4 + len].copy_from_slice(n);
    4 + len
}

/// The length of an `ssh-ed25519` public key blob: `string "ssh-ed25519"`,
/// `string key`.
pub const KEY_BLOB_LEN: usize = 4 + 11 + 4 + 32;

/// The public key blob for `key`, as RFC 8709 section 4 lays it out.
pub fn key_blob(key: &[u8; 32]) -> [u8; KEY_BLOB_LEN] {
    let mut out = [0u8; KEY_BLOB_LEN];
    let mut w = Writer::new(&mut out);
    w.string(b"ssh-ed25519").string(key);
    debug_assert_eq!(w.ok(), Some(KEY_BLOB_LEN));
    out
}

/// The key in an `ssh-ed25519` blob, or `None` for any other blob,
/// trailing bytes included.
pub fn parse_key_blob(blob: &[u8]) -> Option<[u8; 32]> {
    let mut r = Reader::new(blob);
    if r.string()? != b"ssh-ed25519" {
        return None;
    }
    let k = r.string()?;
    if k.len() != 32 || !r.done() {
        return None;
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(k);
    Some(out)
}

/// Whether the comma-separated `list` has `name` as one of its entries.
pub fn list_has(list: &[u8], name: &[u8]) -> bool {
    list.split(|&b| b == b',').any(|n| n == name)
}

/// The first entry of the client's `list` that is also in `ours`:
/// RFC 4253 section 7.1's rule, the client's order deciding.
pub fn negotiate<'a>(client: &'a [u8], ours: &[&[u8]]) -> Option<&'a [u8]> {
    client.split(|&b| b == b',').find(|n| ours.contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4251 section 5's mpint examples.
    #[test]
    fn mpint_examples() {
        let cases: [(&[u8], &[u8]); 4] = [
            (&[], &[0, 0, 0, 0]),
            (&[0, 0], &[0, 0, 0, 0]),
            (&[0x09, 0xa3, 0x78, 0xf9, 0xb2, 0xe3, 0x32, 0xa7], &[0, 0, 0, 8, 0x09, 0xa3, 0x78, 0xf9, 0xb2, 0xe3, 0x32, 0xa7]),
            (&[0x80], &[0, 0, 0, 2, 0, 0x80]),
        ];
        for (n, want) in cases {
            let mut out = [0u8; 16];
            let len = mpint(n, &mut out);
            assert_eq!(&out[..len], want, "{:02x?}", n);
        }
    }

    #[test]
    fn reader_bounds() {
        let mut r = Reader::new(&[0, 0, 0, 5, b'a', b'b']);
        assert_eq!(r.string(), None);
        assert_eq!(r.pos(), 0, "a short string leaves the reader where it was");
        assert_eq!(r.u32(), Some(5));
        assert_eq!(r.bytes(3), None);
        assert_eq!(r.bytes(2), Some(&b"ab"[..]));
        assert!(r.done());
        let mut huge = Reader::new(&[0xff, 0xff, 0xff, 0xff]);
        assert_eq!(huge.string(), None);
    }

    #[test]
    fn writer_overflow() {
        let mut buf = [0u8; 6];
        let mut w = Writer::new(&mut buf);
        w.string(b"ab");
        assert_eq!(w.ok(), Some(6));
        w.byte(1);
        assert_eq!(w.ok(), None);
    }

    #[test]
    fn negotiation() {
        let ours: [&[u8]; 2] = [b"b", b"c"];
        assert_eq!(negotiate(b"a,c,b", &ours), Some(&b"c"[..]));
        assert_eq!(negotiate(b"a,d", &ours), None);
        assert_eq!(negotiate(b"", &ours), None);
        assert!(list_has(b"x,kex-strict-c-v00@openssh.com", b"kex-strict-c-v00@openssh.com"));
        assert!(!list_has(b"kex-strict-c-v00@openssh.comx", b"kex-strict-c-v00@openssh.com"));
    }

    #[test]
    fn key_blobs() {
        let k = [7u8; 32];
        assert_eq!(parse_key_blob(&key_blob(&k)), Some(k));
        let mut long = [0u8; KEY_BLOB_LEN + 1];
        long[..KEY_BLOB_LEN].copy_from_slice(&key_blob(&k));
        assert_eq!(parse_key_blob(&long), None);
    }
}
