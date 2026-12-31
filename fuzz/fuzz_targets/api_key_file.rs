//! Fuzz the reader of the API key file (ROADMAP 13.0.27; SPEC §12.3 "API keys"): any bytes are a list of digests, or a
//! refusal that names the first line that is no entry by its number and says nothing of what the file holds.
//!
//! Each input is read twice: as the file, and with every line that starts with a `+` made an entry of the digits that
//! follow it, so that files of several whole entries are common.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_server::{ApiKeys, KeyFileError};

/// What a line is: an entry, nothing, or a fault.
fn entries(line: &[u8]) -> Option<usize> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() || line.starts_with(b"#") {
        return Some(0);
    }
    let hex = line.strip_prefix(b"sha256:")?;
    let digits = hex
        .iter()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    (hex.len() == 64 && digits).then_some(1)
}

fn check(file: &[u8]) {
    let mut keys = 0;
    let mut fault = None;
    for (n, line) in file.split(|byte| *byte == b'\n').enumerate() {
        match entries(line) {
            Some(entry) => keys += entry,
            None => {
                fault = Some(n + 1);
                break;
            }
        }
    }
    match ApiKeys::parse(file) {
        Ok(read) => {
            assert_eq!(fault, None);
            assert_eq!(read.len(), keys);
            assert!((1..=1024).contains(&keys));
        }
        Err(refused) => {
            match refused {
                KeyFileError::Line(n) => assert_eq!(fault, Some(n)),
                KeyFileError::NoKey => assert_eq!((fault, keys), (None, 0)),
                // Said at the 1025th entry, wherever a fault comes after it.
                KeyFileError::TooManyKeys => assert!(keys > 1024),
                KeyFileError::TooLong => assert!(file.len() > 1 << 20),
            }
            let KeyFileError::Line(n) = refused else {
                return;
            };
            let told = refused.to_string();
            let rest = told.strip_prefix(&format!("line {n} is not an entry: "));
            assert_eq!(
                rest,
                KeyFileError::Line(1)
                    .to_string()
                    .strip_prefix("line 1 is not an entry: ")
            );
        }
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
    let mut file = Vec::new();
    for line in data.split(|byte| *byte == b'\n') {
        if let Some(digits) = line.strip_prefix(b"+") {
            file.extend_from_slice(b"sha256:");
            let hex = b"0123456789abcdef";
            let digits = digits.iter().chain(std::iter::repeat(&0)).take(64);
            file.extend(digits.map(|byte| hex[usize::from(byte % 16)]));
        } else {
            file.extend_from_slice(line);
        }
        file.push(b'\n');
    }
    check(&file);
});
