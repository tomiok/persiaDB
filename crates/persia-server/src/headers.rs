//! The rules of the two request headers the service reads: the request id (SPEC §12.2 "Request ids") and the API key
//! (SPEC §12.3 "API keys"). Any peer writes both, so nothing here fails, whatever the bytes: an id is taken or it is not,
//! and a key is one within the rule or the header is malformed.
//!
//! This file depends on std alone, so that the fuzz targets can include it (`fuzz/fuzz_targets/request_id.rs` and
//! `authorization.rs`; ROADMAP 13.0.27): the crate's own types stay private.

use std::fmt;

/// The longest id a client may send, in bytes.
const MAX_ID_BYTES: usize = 128;

/// The shortest key the server admits, in bytes (SPEC §12.3): 32 characters of a random key hold 128 bits or more.
pub const MIN_KEY_BYTES: usize = 32;
/// The longest key the server admits, in bytes (SPEC §12.3).
pub const MAX_KEY_BYTES: usize = 512;

/// The scheme of the `authorization` header, compared in any case.
const SCHEME: &[u8] = b"bearer";

/// The client's id in the value `sent`, when it follows the rule (SPEC §12.2): 1 to 128 of `A`–`Z`, `a`–`z`, `0`–`9`,
/// `-`, `_`, `.` and `:`.
pub(crate) fn request_id(sent: &[u8]) -> Option<&str> {
    let follows = (1..=MAX_ID_BYTES).contains(&sent.len())
        && sent
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'));
    // The rule admits ASCII only, so an id that follows it is text.
    std::str::from_utf8(sent).ok().filter(|_| follows)
}

/// What a request carries as its key (SPEC §12.3).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presented<'a> {
    /// No `authorization` header.
    Absent,
    /// More than one such header, another scheme than `Bearer`, or a key outside the rule of a key.
    Malformed,
    /// A key within the rule: 32 to 512 visible ASCII characters. Whether it is one of the server's is
    /// `ApiKeys::admits`'s to say.
    Key(&'a [u8]),
}

/// The kind and, for a key, its length: never the key, so a log line or a failed assertion that formats one of
/// these holds no key (SPEC §12.3).
impl fmt::Debug for Presented<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent => f.write_str("Absent"),
            Self::Malformed => f.write_str("Malformed"),
            Self::Key(key) => write!(f, "Key({} bytes)", key.len()),
        }
    }
}

/// The key in `values`, the values of a request's `authorization` headers (SPEC §12.3): `Bearer <key>` once, the scheme
/// in any case, one space, the key and nothing after it.
pub(crate) fn presented<'a>(mut values: impl Iterator<Item = &'a [u8]>) -> Presented<'a> {
    let Some(value) = values.next() else {
        return Presented::Absent;
    };
    if values.next().is_some() {
        return Presented::Malformed;
    }
    let (Some(scheme), Some(b' '), Some(key)) = (
        value.get(..SCHEME.len()),
        value.get(SCHEME.len()),
        value.get(SCHEME.len().saturating_add(1)..),
    ) else {
        return Presented::Malformed;
    };
    if scheme.eq_ignore_ascii_case(SCHEME) && is_key(key) {
        Presented::Key(key)
    } else {
        Presented::Malformed
    }
}

/// Whether `key` is within the rule of a key (SPEC §12.3): 32 to 512 visible ASCII characters.
pub(crate) fn is_key(key: &[u8]) -> bool {
    (MIN_KEY_BYTES..=MAX_KEY_BYTES).contains(&key.len())
        && key.iter().all(|byte| (0x21..=0x7e).contains(byte))
}
