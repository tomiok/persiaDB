//! The `type` of a GCS credentials file (SPEC §10.3): read by hand, so a file of a type the library cannot use fails
//! the open with Persia's words, naming its type, instead of the library's parse error, which can quote the file. Only
//! the top-level object's `"type"` member is looked at; whether the rest is a valid key is the library's to say.

/// The top-level `"type"` of a JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileType {
    /// No `"type"` member, or one that is not a string.
    Absent,
    /// A string with no escape in it.
    Plain(String),
    /// A string with an escape: no type the library knows, and not shown.
    Escaped,
}

/// How deep objects and arrays may nest before the text is called invalid: credentials files are flat.
const MAX_DEPTH: usize = 64;

/// The `"type"` of the JSON object `bytes` holds, the first if it has two.
///
/// # Errors
/// `()`: the text is not one JSON object (or nests deeper than 64).
pub(crate) fn file_type(bytes: &[u8]) -> Result<FileType, ()> {
    let mut scan = Scanner { bytes, at: 0 };
    scan.skip_ws();
    scan.expect(b'{')?;
    let mut found = FileType::Absent;
    let mut first = true;
    loop {
        scan.skip_ws();
        if scan.peek() == Some(b'}') {
            scan.at = scan.at.checked_add(1).ok_or(())?;
            break;
        }
        if !first {
            scan.expect(b',')?;
            scan.skip_ws();
        }
        first = false;
        let (key, key_escaped) = scan.string()?;
        scan.skip_ws();
        scan.expect(b':')?;
        scan.skip_ws();
        if key == b"type" && !key_escaped && found == FileType::Absent && scan.peek() == Some(b'"')
        {
            let (value, escaped) = scan.string()?;
            found = match (escaped, std::str::from_utf8(value)) {
                (false, Ok(text)) => FileType::Plain(text.to_owned()),
                _ => FileType::Escaped,
            };
        } else {
            scan.value()?;
        }
    }
    scan.skip_ws();
    if scan.at == bytes.len() {
        Ok(found)
    } else {
        Err(())
    }
}

struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn bump(&mut self) -> Result<u8, ()> {
        let byte = self.peek().ok_or(())?;
        self.at = self.at.checked_add(1).ok_or(())?;
        Ok(byte)
    }

    fn expect(&mut self, byte: u8) -> Result<(), ()> {
        if self.bump()? == byte {
            Ok(())
        } else {
            Err(())
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at = self.at.saturating_add(1);
        }
    }

    /// A string at the cursor: its raw bytes between the quotes, and whether it has an escape.
    fn string(&mut self) -> Result<(&'a [u8], bool), ()> {
        self.expect(b'"')?;
        let start = self.at;
        let mut escaped = false;
        loop {
            match self.bump()? {
                b'"' => break,
                b'\\' => {
                    escaped = true;
                    self.bump()?;
                }
                byte if byte < 0x20 => return Err(()),
                _ => {}
            }
        }
        let end = self.at.checked_sub(1).ok_or(())?;
        Ok((self.bytes.get(start..end).ok_or(())?, escaped))
    }

    /// Skips one value: a string, an object or array (its strings skipped whole), or a scalar.
    fn value(&mut self) -> Result<(), ()> {
        match self.peek().ok_or(())? {
            b'"' => self.string().map(drop),
            b'{' | b'[' => {
                let mut depth = 0_usize;
                loop {
                    match self.peek().ok_or(())? {
                        b'"' => {
                            self.string()?;
                            continue;
                        }
                        b'{' | b'[' => {
                            depth = depth.checked_add(1).ok_or(())?;
                            if depth > MAX_DEPTH {
                                return Err(());
                            }
                        }
                        b'}' | b']' => depth = depth.checked_sub(1).ok_or(())?,
                        _ => {}
                    }
                    self.bump()?;
                    if depth == 0 {
                        return Ok(());
                    }
                }
            }
            _ => {
                let start = self.at;
                while self
                    .peek()
                    .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'.'))
                {
                    self.at = self.at.saturating_add(1);
                }
                if self.at == start { Err(()) } else { Ok(()) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[allow(clippy::unnecessary_wraps)] // the shape `file_type` returns, for the table below
    fn plain(text: &str) -> Result<FileType, ()> {
        Ok(FileType::Plain(text.to_owned()))
    }

    #[test]
    fn the_top_level_type_is_found() {
        // A JSON escape, built so no tool or editor turns it into the character it names.
        const BS: char = '\\';
        for (json, expected) in [
            (
                r#"{"type": "service_account", "private_key": "FAKE"}"#,
                plain("service_account"),
            ),
            (
                r#"{"client_id":"x","type":"authorized_user"}"#,
                plain("authorized_user"),
            ),
            (
                r#"{"a": {"type": "nested"}, "b": [1, "x", {"c": null}], "type": "external_account"}"#,
                plain("external_account"),
            ),
            (r#"{"type":"first","type":"second"}"#, plain("first")),
            (
                r#"{"private_key": "FAKE", "n": -1.5e3, "t": true}"#,
                Ok(FileType::Absent),
            ),
            (r#"{"type": 3}"#, Ok(FileType::Absent)),
            (r#"{"type": "a\"b"}"#, Ok(FileType::Escaped)),
            (
                &format!(r#"{{"ty{BS}u0070e": "service_account"}}"#),
                Ok(FileType::Absent),
            ),
            ("  {}  \n", Ok(FileType::Absent)),
        ] {
            assert_eq!(file_type(json.as_bytes()), expected, "{json}");
        }
    }

    #[test]
    fn what_is_not_one_object_is_invalid() {
        for json in [
            "",
            "[]",
            "\"type\"",
            "{",
            r#"{"type": "x""#,
            r#"{"type" "x"}"#,
            r#"{"a": 1 "b": 2}"#,
            r#"{"a": }"#,
            r"{} {}",
            r#"{"a": [1, 2}"#,
            "{\"a\": \"line\nbreak\"}",
        ] {
            assert_eq!(file_type(json.as_bytes()), Err(()), "{json:?}");
        }
        let deep = format!("{{\"a\": {}{}}}", "[".repeat(100), "]".repeat(100));
        assert_eq!(file_type(deep.as_bytes()), Err(()));
    }

    proptest! {
        /// Whatever the bytes, the scan ends with a type or an error: no panic.
        #[test]
        fn any_bytes_scan_without_panic(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
            let _ = file_type(&bytes);
        }

        /// JSON-shaped text, which random bytes rarely are.
        #[test]
        fn any_json_shaped_text_scans_without_panic(text in r#"[{}\[\]":,\\ a-z0-9tye]{0,64}"#) {
            let _ = file_type(text.as_bytes());
        }

        /// A `"type"` among other members is always found.
        #[test]
        fn a_type_among_members_is_found(
            kind in "[a-z_]{1,20}",
            before in prop::collection::vec(("[a-z]{1,8}", "[a-zA-Z0-9 ]{0,8}"), 0..4),
        ) {
            let mut members: Vec<String> = before
                .iter()
                .filter(|(key, _)| key != "type")
                .map(|(key, value)| format!("\"{key}\": \"{value}\""))
                .collect();
            members.push(format!("\"type\": \"{kind}\""));
            let json = format!("{{{}}}", members.join(", "));
            prop_assert_eq!(file_type(json.as_bytes()), Ok(FileType::Plain(kind)));
        }
    }
}
