//! API keys (SPEC §12.3; ROADMAP 13.0.11; ADR-0080 items 3 and 4).
//!
//! The server holds the SHA-256 digests of its keys, read once from `--api-keys-file`, and never a key. A call
//! carries its key as `authorization: Bearer <key>`: [`presented`] reads the header and [`ApiKeys::admits`] hashes
//! the key and compares the digest with every stored one.
//!
//! Nothing here writes a key, a digest, or a line of the key file: a failure of the file names a line by its
//! number, and the debug outputs hold counts only.

use std::fmt;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest as _, Sha256};
use tonic::codegen::http::header::AUTHORIZATION;
use tonic::codegen::http::{HeaderMap, HeaderValue};

/// The longest key file the server reads, in bytes (SPEC §12.3): 1 MiB.
pub const MAX_KEY_FILE_BYTES: usize = 1 << 20;
/// The most entries of a key file (SPEC §12.3).
pub const MAX_KEYS: usize = 1024;
/// The shortest key the server admits, in bytes (SPEC §12.3): 32 characters of a random key hold 128 bits or more.
pub const MIN_KEY_BYTES: usize = 32;
/// The longest key the server admits, in bytes (SPEC §12.3).
pub const MAX_KEY_BYTES: usize = 512;

/// What an entry of the key file starts with: the digest's name.
const ENTRY_PREFIX: &[u8] = b"sha256:";
/// The hex digits of a SHA-256 digest.
const HEX_DIGITS: usize = 64;
/// The scheme of the `authorization` header, compared in any case.
const SCHEME: &[u8] = b"bearer";

/// A SHA-256 digest.
type Digest = [u8; 32];

/// Why a key file was refused. The text names a line by its number, never by what it holds: a line that is not an
/// entry may be a key someone wrote there by mistake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFileError {
    /// The file is longer than [`MAX_KEY_FILE_BYTES`].
    TooLong,
    /// The line of this number, counted from 1, is neither an entry, nor empty, nor a comment.
    Line(usize),
    /// The file holds no entry.
    NoKey,
    /// The file holds more than [`MAX_KEYS`] entries.
    TooManyKeys,
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => write!(f, "is longer than {MAX_KEY_FILE_BYTES} bytes"),
            Self::Line(number) => write!(
                f,
                "line {number} is not an entry: `sha256:` and the 64 lowercase hex digits of a key's SHA-256, \
                 with nothing before or after"
            ),
            Self::NoKey => f.write_str("holds no key"),
            Self::TooManyKeys => write!(f, "holds more than {MAX_KEYS} keys"),
        }
    }
}

impl std::error::Error for KeyFileError {}

/// The value of one lowercase hex digit.
const fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// The digest an entry names: `sha256:` and 64 lowercase hex digits, and nothing else.
fn entry(line: &[u8]) -> Option<Digest> {
    let hex = line.strip_prefix(ENTRY_PREFIX)?;
    if hex.len() != HEX_DIGITS {
        return None;
    }
    let mut digest = [0_u8; 32];
    let (pairs, _) = hex.as_chunks::<2>();
    for (byte, [high, low]) in digest.iter_mut().zip(pairs) {
        *byte = (hex_value(*high)? << 4) | hex_value(*low)?;
    }
    Some(digest)
}

/// Whether `key` is within the rule of a key (SPEC §12.3): 32 to 512 visible ASCII characters.
fn is_key(key: &[u8]) -> bool {
    (MIN_KEY_BYTES..=MAX_KEY_BYTES).contains(&key.len())
        && key.iter().all(|byte| (0x21..=0x7e).contains(byte))
}

/// Whether two digests are the same, written so that the time does not depend on where they differ: every byte is
/// folded in before the one comparison.
fn same(left: &Digest, right: &Digest) -> bool {
    let mut difference = 0_u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    // A hint to the optimizer and no promise: it is asked not to turn the loop above into one that stops at the
    // first difference. What a peer could time is the digest of its own guess against a stored digest, which
    // tells it nothing of a key (SPEC §12.3).
    std::hint::black_box(difference) == 0
}

/// The digests of the server's API keys (SPEC §12.3). Cheap to clone: every clone is the same list.
#[derive(Clone)]
pub struct ApiKeys {
    digests: Arc<[Digest]>,
}

impl fmt::Debug for ApiKeys {
    /// The count alone: a digest is not printed either.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiKeys")
            .field("keys", &self.digests.len())
            .finish()
    }
}

impl ApiKeys {
    /// The keys of a key file's bytes (SPEC §12.3): one entry a line, `sha256:` and the 64 lowercase hex digits of
    /// the key's SHA-256. A line that is empty or starts with `#` is skipped, and a line may end in CR LF.
    ///
    /// # Errors
    /// A file over [`MAX_KEY_FILE_BYTES`], a line that is none of those, no entry, or more than [`MAX_KEYS`].
    pub fn parse(file: &[u8]) -> Result<Self, KeyFileError> {
        if file.len() > MAX_KEY_FILE_BYTES {
            return Err(KeyFileError::TooLong);
        }
        let mut digests = Vec::new();
        for (index, line) in file.split(|byte| *byte == b'\n').enumerate() {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let digest = entry(line).ok_or(KeyFileError::Line(index.saturating_add(1)))?;
            if digests.len() == MAX_KEYS {
                return Err(KeyFileError::TooManyKeys);
            }
            digests.push(digest);
        }
        if digests.is_empty() {
            return Err(KeyFileError::NoKey);
        }
        Ok(Self {
            digests: digests.into(),
        })
    }

    /// [`ApiKeys::parse`] of the file `--api-keys-file` names (SPEC §14). At most [`MAX_KEY_FILE_BYTES`] and one
    /// byte are read, whatever the file is.
    ///
    /// # Errors
    /// A file that cannot be read, and [`ApiKeys::parse`]'s. The message names the flag, the path and, for a line,
    /// its number: never what the file holds.
    pub fn from_file(path: &Path) -> anyhow::Result<Self> {
        let flag = "--api-keys-file";
        let failed = |err: &dyn fmt::Display| anyhow::anyhow!("{flag} {}: {err}", path.display());
        let file = std::fs::File::open(path).map_err(|err| failed(&err))?;
        let mut bytes = Vec::new();
        let limit = u64::try_from(MAX_KEY_FILE_BYTES)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|err| failed(&err))?;
        Self::parse(&bytes).map_err(|err| failed(&err))
    }

    /// The keys' digests from the keys themselves, for a test: a server never holds a key in the clear.
    #[must_use]
    pub fn of_keys(keys: &[&str]) -> Self {
        Self {
            digests: keys
                .iter()
                .map(|key| Sha256::digest(key.as_bytes()).into())
                .collect(),
        }
    }

    /// How many keys the server holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.digests.len()
    }

    /// Whether the server holds no key: never, for a list read from a file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.digests.is_empty()
    }

    /// Whether `key` is one of the server's (SPEC §12.3): within the rule of a key, and its digest among the
    /// stored ones. Every stored digest is compared, whichever matched, each in a time that does not depend on
    /// where it differs.
    pub(crate) fn admits(&self, key: &[u8]) -> bool {
        if !is_key(key) {
            return false;
        }
        let digest: Digest = Sha256::digest(key).into();
        let mut found = false;
        for stored in self.digests.iter() {
            found |= same(stored, &digest);
        }
        found
    }
}

/// What a request's `authorization` header holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presented<'a> {
    /// No such header.
    Absent,
    /// More than one such header, another scheme than `Bearer`, or a key outside the rule of a key.
    Malformed,
    /// A key within the rule: 32 to 512 visible ASCII characters. Whether it is one of the server's is
    /// [`ApiKeys::admits`]'s to say.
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

/// The key a request carries (SPEC §12.3): `authorization: Bearer <key>`, the scheme in any case, one space, the
/// key and nothing after it.
pub(crate) fn presented(headers: &HeaderMap) -> Presented<'_> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let Some(value) = values.next().map(HeaderValue::as_bytes) else {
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use std::fmt::Write as _;

    use super::*;

    /// A TEST key: 44 visible ASCII characters, a credential of nothing.
    const TEST_KEY: &str = "TEST-KEY-A-not-a-credential-0123456789abcdef";
    /// Its entry, as `printf %s "$KEY" | sha256sum` gives the digest (SPEC §12.3).
    const TEST_ENTRY: &str =
        "sha256:ca07550f1ef682f7437898d5b5cacd05761ae2b34b96b986117ea46a8cc16dcf";
    /// Another TEST key, which no file here holds.
    const OTHER_KEY: &str = "TEST-KEY-B-not-a-credential-0123456789abcdef";

    fn entry_of(key: &str) -> String {
        let digest: Digest = Sha256::digest(key.as_bytes()).into();
        let mut entry = String::from("sha256:");
        for byte in digest {
            write!(entry, "{byte:02x}").unwrap();
        }
        entry
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    /// SPEC §12.3: an entry is `sha256:` and the 64 lowercase hex digits `sha256sum` prints for the key's bytes.
    #[test]
    fn an_entry_is_the_digest_sha256sum_prints_and_admits_its_key_only() {
        assert_eq!(entry_of(TEST_KEY), TEST_ENTRY);
        let keys = ApiKeys::parse(TEST_ENTRY.as_bytes()).unwrap();
        assert_eq!(keys.len(), 1);
        assert!(!keys.is_empty());
        assert!(keys.admits(TEST_KEY.as_bytes()));
        assert!(!keys.admits(OTHER_KEY.as_bytes()));
        // Not the entry itself, and not the key with anything more or less.
        assert!(!keys.admits(TEST_ENTRY.as_bytes()));
        assert!(!keys.admits(format!("{TEST_KEY}x").as_bytes()));
        assert!(!keys.admits(TEST_KEY.strip_suffix('f').unwrap().as_bytes()));
    }

    /// SPEC §12.3: a line that is empty or starts with `#` is skipped, a line may end in CR LF, the last line needs
    /// no end, and an entry that appears twice counts twice.
    #[test]
    fn comments_empty_lines_and_crlf_are_read_past() {
        let other = entry_of(OTHER_KEY);
        let file = format!(
            "# the keys of the tests\r\n\r\n{TEST_ENTRY}\r\n#{other}\n\n{other}\n{TEST_ENTRY}"
        );
        let keys = ApiKeys::parse(file.as_bytes()).unwrap();
        assert_eq!(keys.len(), 3);
        assert!(keys.admits(TEST_KEY.as_bytes()) && keys.admits(OTHER_KEY.as_bytes()));
    }

    /// SPEC §12.3: any other line is refused, by its number and with nothing of what it holds: such a line may be
    /// a key written there by mistake.
    #[test]
    fn a_line_that_is_not_an_entry_is_refused_by_its_number_and_never_quoted() {
        let hex = TEST_ENTRY.strip_prefix("sha256:").unwrap();
        let upper = hex.to_ascii_uppercase();
        let lines: Vec<String> = vec![
            TEST_KEY.to_owned(),
            hex.to_owned(),
            format!("sha256:{upper}"),
            format!("SHA256:{hex}"),
            format!("sha256:{}", hex.get(1..).unwrap()),
            format!("sha256:{hex}0"),
            format!(" {TEST_ENTRY}"),
            format!("{TEST_ENTRY} "),
            format!("{TEST_ENTRY}\t"),
            format!("{TEST_ENTRY} # the test key"),
            format!("sha256: {hex}"),
            format!("sha512:{hex}"),
            "sha256:".to_owned(),
            format!("\u{feff}{TEST_ENTRY}"),
            format!("sha256:{}g", hex.get(1..).unwrap()),
            " ".to_owned(),
            // One CR is the end of a line; a second one is not.
            "\r\r".to_owned(),
        ];
        for line in &lines {
            let file = format!("# first\n{TEST_ENTRY}\n{line}\n{TEST_ENTRY}\n");
            let read = ApiKeys::parse(file.as_bytes());
            let Err(err) = read else {
                panic!("{line:?} was read as an entry");
            };
            assert_eq!(err, KeyFileError::Line(3), "{line:?}");
            let said = err.to_string();
            assert!(said.starts_with("line 3 is not an entry"), "{said}");
            assert!(!said.contains(TEST_KEY) && !said.contains(hex), "{said}");
        }
        // Bytes that are not text.
        let mut file = TEST_ENTRY.as_bytes().to_vec();
        file.extend_from_slice(b"\n\xff\xfe\n");
        assert_eq!(ApiKeys::parse(&file).unwrap_err(), KeyFileError::Line(2));
    }

    /// SPEC §12.3: at least one entry and at most 1 024, in at most 1 MiB.
    #[test]
    fn a_file_holds_one_to_1024_keys_in_at_most_a_mebibyte() {
        assert_eq!((MAX_KEYS, MAX_KEY_FILE_BYTES), (1024, 1 << 20));
        for none in ["", "\n", "# only a comment\n", "\r\n\r\n"] {
            let err = ApiKeys::parse(none.as_bytes()).unwrap_err();
            assert_eq!(err, KeyFileError::NoKey, "{none:?}");
            assert_eq!(err.to_string(), "holds no key");
        }
        let line = format!("{TEST_ENTRY}\n");
        let full = line.repeat(MAX_KEYS);
        assert_eq!(ApiKeys::parse(full.as_bytes()).unwrap().len(), MAX_KEYS);
        let over = line.repeat(MAX_KEYS + 1);
        let err = ApiKeys::parse(over.as_bytes()).unwrap_err();
        assert_eq!(err, KeyFileError::TooManyKeys);
        assert_eq!(err.to_string(), "holds more than 1024 keys");

        // One entry and comments up to the limit exactly, then one byte more.
        let mut file = line.clone().into_bytes();
        file.resize(MAX_KEY_FILE_BYTES, b'\n');
        assert_eq!(ApiKeys::parse(&file).unwrap().len(), 1);
        file.push(b'\n');
        let err = ApiKeys::parse(&file).unwrap_err();
        assert_eq!(err, KeyFileError::TooLong);
        assert_eq!(err.to_string(), "is longer than 1048576 bytes");
    }

    /// SPEC §12.3: a key is 32 to 512 visible ASCII characters. A shorter or longer one, or one with a space, a
    /// control character or a byte that is not ASCII, never authenticates, even when the file holds its digest.
    #[test]
    fn a_key_outside_the_rule_never_authenticates_even_with_its_digest_in_the_file() {
        assert_eq!((MIN_KEY_BYTES, MAX_KEY_BYTES), (32, 512));
        let shortest = "k".repeat(32);
        let longest = "K".repeat(512);
        let too_short = "k".repeat(31);
        let too_long = "K".repeat(513);
        let spaced = format!("{} {}", "a".repeat(20), "b".repeat(20));
        let control = format!("{}\u{7f}", "c".repeat(40));
        let tab = format!("{}\t", "d".repeat(40));
        let accented = format!("{}é", "e".repeat(40));
        let all = [
            shortest.as_str(),
            longest.as_str(),
            too_short.as_str(),
            too_long.as_str(),
            spaced.as_str(),
            control.as_str(),
            tab.as_str(),
            accented.as_str(),
            "",
        ];
        let keys = ApiKeys::of_keys(&all);
        assert!(keys.admits(shortest.as_bytes()));
        assert!(keys.admits(longest.as_bytes()));
        for refused in &all[2..] {
            assert!(!keys.admits(refused.as_bytes()), "{refused:?}");
        }
        // Every visible ASCII character is admitted.
        let visible: String = (0x21_u8..=0x7e).map(char::from).collect();
        assert!(ApiKeys::of_keys(&[&visible]).admits(visible.as_bytes()));
    }

    /// The comparison says "same" for equal digests only, wherever the two differ.
    #[test]
    fn two_digests_are_the_same_only_when_every_bit_is() {
        let digest: Digest = Sha256::digest(TEST_KEY.as_bytes()).into();
        assert!(same(&digest, &digest));
        for byte in 0..digest.len() {
            for bit in 0..8 {
                let mut other = digest;
                other[byte] ^= 1 << bit;
                assert!(!same(&digest, &other), "byte {byte}, bit {bit}");
            }
        }
    }

    /// Every stored digest is compared: the key matches wherever its entry is in the file.
    #[test]
    fn a_key_is_admitted_wherever_its_entry_stands() {
        let filler: Vec<String> = (0..9).map(|n| format!("TEST-KEY-filler-{n:032}")).collect();
        for at in 0..=filler.len() {
            let mut all: Vec<&str> = filler.iter().map(String::as_str).collect();
            all.insert(at, TEST_KEY);
            let keys = ApiKeys::of_keys(&all);
            assert!(keys.admits(TEST_KEY.as_bytes()), "at {at}");
            assert!(!keys.admits(OTHER_KEY.as_bytes()), "at {at}");
        }
    }

    /// SPEC §12.3: `authorization: Bearer <key>`, the scheme in any case, one space, the key and nothing after.
    #[test]
    fn the_header_is_bearer_one_space_and_a_key_within_the_rule() {
        assert_eq!(presented(&HeaderMap::new()), Presented::Absent);
        for scheme in ["Bearer", "bearer", "BEARER", "bEaReR"] {
            let value = format!("{scheme} {TEST_KEY}");
            assert_eq!(
                presented(&headers(&[&value])),
                Presented::Key(TEST_KEY.as_bytes()),
                "{scheme}"
            );
        }
        let short = "k".repeat(31);
        let long = "k".repeat(513);
        for malformed in [
            TEST_KEY.to_owned(),
            format!("Basic {TEST_KEY}"),
            // Another scheme of six letters, which only the scheme's own text tells from `Bearer`.
            format!("Digest {TEST_KEY}"),
            format!("Bearex {TEST_KEY}"),
            format!("Bearer{TEST_KEY}"),
            format!("Bearer  {TEST_KEY}"),
            format!("Bearer\t{TEST_KEY}"),
            format!("Bearer {TEST_KEY} "),
            format!("Bearer {TEST_KEY} more"),
            format!("Bearer {TEST_KEY},{TEST_KEY}"),
            format!("Bearers {TEST_KEY}"),
            format!("Bearer {short}"),
            format!("Bearer {long}"),
            "Bearer ".to_owned(),
            "Bearer".to_owned(),
            "Bear".to_owned(),
            String::new(),
        ] {
            // A comma is a visible character, so that one is a key by the rule; it is no key of any file.
            let expected = if malformed.contains(',') {
                let key = malformed.strip_prefix("Bearer ").unwrap();
                Presented::Key(key.as_bytes())
            } else {
                Presented::Malformed
            };
            assert_eq!(
                presented(&headers(&[&malformed])),
                expected,
                "{malformed:?}"
            );
        }
        // More than one header, even the same key twice: which one would count is not for the server to guess.
        let value = format!("Bearer {TEST_KEY}");
        assert_eq!(presented(&headers(&[&value, &value])), Presented::Malformed);
        // Bytes that are not ASCII.
        let mut odd = HeaderMap::new();
        let bytes = [b"Bearer ".as_slice(), &[0xe9; 40]].concat();
        odd.insert(AUTHORIZATION, HeaderValue::from_bytes(&bytes).unwrap());
        assert_eq!(presented(&odd), Presented::Malformed);
    }

    #[test]
    fn the_debug_output_holds_a_count_and_no_digest() {
        let keys = ApiKeys::of_keys(&[TEST_KEY, OTHER_KEY]);
        assert_eq!(format!("{keys:?}"), "ApiKeys { keys: 2 }");
    }

    /// SPEC §12.3, §14: a failure names the flag, the path and, for a line, its number.
    #[test]
    fn a_key_file_that_is_refused_names_its_flag_its_path_and_the_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys");
        let missing = ApiKeys::from_file(&path).unwrap_err().to_string();
        assert!(
            missing.starts_with(&format!("--api-keys-file {}: ", path.display())),
            "{missing}"
        );
        std::fs::write(&path, format!("{TEST_ENTRY}\n{TEST_KEY}\n")).unwrap();
        let refused = ApiKeys::from_file(&path).unwrap_err().to_string();
        assert!(
            refused.starts_with(&format!(
                "--api-keys-file {}: line 2 is not an entry",
                path.display()
            )),
            "{refused}"
        );
        assert!(!refused.contains(TEST_KEY), "{refused}");
        // A file over the limit is refused for its length, whatever it holds, and is not read to its end.
        let mut long = format!("{TEST_ENTRY}\n").into_bytes();
        long.resize(MAX_KEY_FILE_BYTES + 4096, b'#');
        std::fs::write(&path, &long).unwrap();
        let refused = ApiKeys::from_file(&path).unwrap_err().to_string();
        assert_eq!(
            refused,
            format!(
                "--api-keys-file {}: is longer than 1048576 bytes",
                path.display()
            )
        );
        std::fs::write(&path, format!("# one key\n{TEST_ENTRY}\n")).unwrap();
        assert!(
            ApiKeys::from_file(&path)
                .unwrap()
                .admits(TEST_KEY.as_bytes())
        );
    }

    /// SPEC §12.3: no more than the limit and one byte is read of the key file, so a device that never ends is
    /// refused for its length and does not grow the process.
    #[cfg(unix)]
    #[test]
    fn a_key_file_that_never_ends_is_refused_and_not_read_to_its_end() {
        let refused = ApiKeys::from_file(Path::new("/dev/zero"))
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            "--api-keys-file /dev/zero: is longer than 1048576 bytes"
        );
    }

    /// SPEC §12.3: a key is in no debug output. What a header holds is printed by its kind and its length.
    #[test]
    fn the_debug_output_of_a_presented_key_holds_its_length_and_not_the_key() {
        let map = headers(&[&format!("Bearer {TEST_KEY}")]);
        let key = presented(&map);
        assert_eq!(key, Presented::Key(TEST_KEY.as_bytes()));
        let printed = format!("{key:?}");
        assert_eq!(printed, format!("Key({} bytes)", TEST_KEY.len()));
        assert!(!printed.contains(TEST_KEY));
        assert_eq!(format!("{:?}", Presented::Absent), "Absent");
        assert_eq!(format!("{:?}", Presented::Malformed), "Malformed");
    }
}
