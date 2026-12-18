//! `authorized_keys`, in OpenSSH's one-line format (D5 of
//! `docs/roadmap/roadmap-ssh.md`): `ssh-ed25519 <base64 blob> [comment]`,
//! one key a line, `#` starting a comment line.
//!
//! **A line with options is not honoured.** OpenSSH allows options before
//! the key type (`from="10.0.0.1"`, `command="..."`, `restrict`), and each
//! narrows what the key may do. A reader that skipped the options and
//! matched the key would grant that key more than its line says, so a line
//! that does not start with the key type matches nothing. That is the safe
//! direction: such a key is refused, never widened. The same holds for a
//! key type other than `ssh-ed25519`, the only one D4 accepts.

use crate::base64;
use crate::wire::{key_blob, KEY_BLOB_LEN};

const KEY_TYPE: &[u8] = b"ssh-ed25519";

/// Whether `file` has a line that authorises `key`, an Ed25519 public key.
/// The blob on the line is compared whole, so its type name inside the
/// blob must say `ssh-ed25519` too.
pub fn contains(file: &[u8], key: &[u8; 32]) -> bool {
    let want = key_blob(key);
    let mut found = false;
    for line in file.split(|&b| b == b'\n') {
        let line = trim(line);
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        let mut words = line.split(|&b| b == b' ' || b == b'\t').filter(|w| !w.is_empty());
        if words.next() != Some(KEY_TYPE) {
            continue;
        }
        let Some(text) = words.next() else { continue };
        let mut blob = [0u8; KEY_BLOB_LEN + 3];
        if base64::decode(text, &mut blob) == Some(KEY_BLOB_LEN) && blob[..KEY_BLOB_LEN] == want {
            // No early return: every line is read either way.
            found = true;
        }
    }
    found
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t' | b'\r', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t' | b'\r'] = s {
        s = rest;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key `ssh-keygen -t ed25519` made, its line as written to
    /// `id_ed25519.pub`, and its 32 bytes as Python decoded them.
    const LINE: &[u8] =
        b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl hans@mac";

    fn key() -> [u8; 32] {
        let mut blob = [0u8; 54];
        let n = base64::decode(&LINE[12..80], &mut blob).unwrap();
        assert_eq!(n, 51);
        let mut k = [0u8; 32];
        k.copy_from_slice(&blob[19..51]);
        k
    }

    #[test]
    fn found() {
        let k = key();
        assert!(contains(LINE, &k));
        let mut file = b"# mine\n\nssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA== x\n".to_vec();
        file.extend_from_slice(LINE);
        file.extend_from_slice(b"\r\n");
        assert!(contains(&file, &k));
        // Tabs and a missing comment are a line all the same.
        assert!(contains(&LINE[..80].iter().map(|&b| if b == b' ' { b'\t' } else { b }).collect::<std::vec::Vec<u8>>(), &k));
    }

    #[test]
    fn not_found() {
        let k = key();
        let mut other = k;
        other[0] ^= 1;
        assert!(!contains(LINE, &other));
        // Options narrow a key: a line with them matches nothing.
        let mut opt = b"from=\"10.0.0.1\" ".to_vec();
        opt.extend_from_slice(LINE);
        assert!(!contains(&opt, &k));
        let mut restrict = b"restrict ".to_vec();
        restrict.extend_from_slice(LINE);
        assert!(!contains(&restrict, &k));
        // Commented out.
        let mut hashed = b"#".to_vec();
        hashed.extend_from_slice(LINE);
        assert!(!contains(&hashed, &k));
        // Another type name in front of the same blob.
        let mut rsa = b"ssh-rsa".to_vec();
        rsa.extend_from_slice(&LINE[11..]);
        assert!(!contains(&rsa, &k));
        // The blob cut short.
        assert!(!contains(&LINE[..76], &k));
        assert!(!contains(b"", &k));
    }
}
