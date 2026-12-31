//! JSON text of at most a given length (ROADMAP 13.0.35; ADR-0063 amended): the writer stops at the bound, so a text
//! that is refused was never whole in memory.

use std::io;

use serde::Serialize;

use crate::{Error, ErrorCode, Result};

/// What the writer starts with, as `serde_json::to_string` does.
const START: usize = 128;

/// The bytes written so far, at most `max`.
struct Bounded {
    text: Vec<u8>,
    max: usize,
    /// A write did not fit.
    over: bool,
}

impl io::Write for Bounded {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        let len = self.text.len().checked_add(buf.len());
        let Some(len) = len.filter(|len| *len <= self.max) else {
            self.over = true;
            return Err(io::Error::other("over the bound"));
        };
        if len > self.text.capacity() {
            // Doubled as a `Vec` grows, but never past the bound.
            let grown = self.text.capacity().saturating_mul(2).clamp(len, self.max);
            self.text
                .reserve_exact(grown.saturating_sub(self.text.len()));
        }
        self.text.extend_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `value` as JSON of at most `max` bytes, byte for byte what `serde_json::to_string` writes.
///
/// # Errors
/// [`ErrorCode::Limit`] for a longer text, with the engine's message for a page that is too long
/// (`RequestError::PageTooLong`), and `failed`'s error for a value that cannot be written.
pub(crate) fn to_json_within(
    value: &impl Serialize,
    max: usize,
    failed: impl FnOnce(&serde_json::Error) -> Error,
) -> Result<String> {
    let mut out = Bounded {
        text: Vec::with_capacity(START.min(max)),
        max,
        over: false,
    };
    match serde_json::to_writer(&mut out, value) {
        Ok(()) => String::from_utf8(out.text).map_err(|e| {
            // `serde_json` writes UTF-8 only.
            Error::new(ErrorCode::Io, format!("cannot write the JSON text: {e}"))
        }),
        Err(_) if out.over => Err(Error::new(
            ErrorCode::Limit,
            format!("the JSON text is longer than the {max} bytes asked for"),
        )),
        Err(e) => Err(failed(&e)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    fn failed(e: &serde_json::Error) -> Error {
        Error::new(ErrorCode::Io, e.to_string())
    }

    /// The text of every length up to the bound is `serde_json`'s; one byte less is refused, with no more than the
    /// bound held.
    #[test]
    fn a_text_is_written_up_to_the_bound_and_refused_a_byte_past_it() {
        for len in [0, 1, 126, 127, 128, 129, 1_000, 70_000] {
            let value = serde_json::json!({"a": "é\n".repeat(len), "b": [1, 2.5, null, true]});
            let text = serde_json::to_string(&value).unwrap();
            for max in [text.len(), text.len() + 1, usize::MAX] {
                assert_eq!(to_json_within(&value, max, failed).unwrap(), text);
            }
            for max in [text.len() - 1, text.len() / 2, 1, 0] {
                let e = to_json_within(&value, max, failed).unwrap_err();
                assert_eq!(e.code(), ErrorCode::Limit, "{len}, {max}");
                assert_eq!(
                    e.message(),
                    format!("the JSON text is longer than the {max} bytes asked for")
                );
            }
        }
    }

    #[test]
    fn the_buffer_never_grows_past_the_bound() {
        use std::io::Write as _;
        let mut out = Bounded {
            text: Vec::new(),
            max: 1_000,
            over: false,
        };
        while out.write_all(b"0123456").is_ok() {
            assert!(out.text.capacity() <= 1_000, "{}", out.text.capacity());
        }
        assert!(out.over);
        assert_eq!(out.text.len(), 994, "what fitted, and nothing of the rest");
    }

    /// A value that is not JSON is the caller's failure, not the bound's.
    #[test]
    fn a_value_that_cannot_be_written_is_not_over_the_bound() {
        let keys = std::collections::BTreeMap::from([((1, 2), 3)]);
        let e = to_json_within(&keys, 1_000, failed).unwrap_err();
        assert_eq!(e.code(), ErrorCode::Io, "{e}");
    }
}
