//! Fuzz the reader of the `authorization` headers of a call (ROADMAP 13.0.27; SPEC §12.3 "API keys"): any values are a key
//! within the rule, or a refusal, and nothing it prints holds what it read.
//!
//! The input is the values, one a line: no header value holds a line break.
#![no_main]

use libfuzzer_sys::fuzz_target;

#[allow(dead_code)] // The id's half is `request_id`'s.
#[path = "../../crates/persia-server/src/headers.rs"]
mod headers;

use headers::Presented;

/// The key of one value, read back to front: another way than the server's.
fn key(value: &[u8]) -> Option<&[u8]> {
    let space = value.iter().position(|byte| *byte == b' ')?;
    let (scheme, key) = (value.get(..space)?, value.get(space + 1..)?);
    let bearer = String::from_utf8_lossy(scheme).to_lowercase() == "bearer" && scheme.is_ascii();
    let visible = key.iter().all(u8::is_ascii_graphic);
    (bearer && visible && key.len() >= 32 && key.len() <= 512).then_some(key)
}

fuzz_target!(|data: &[u8]| {
    let values: Vec<&[u8]> = if data.is_empty() {
        Vec::new()
    } else {
        data.split(|byte| *byte == b'\n').collect()
    };
    let expected = match values.as_slice() {
        [] => Presented::Absent,
        [value] => key(value).map_or(Presented::Malformed, Presented::Key),
        _ => Presented::Malformed,
    };
    let presented = headers::presented(values.iter().copied());
    assert_eq!(presented, expected);
    let printed = format!("{presented:?}");
    match presented {
        Presented::Absent => assert_eq!(printed, "Absent"),
        Presented::Malformed => assert_eq!(printed, "Malformed"),
        Presented::Key(key) => assert_eq!(printed, format!("Key({} bytes)", key.len())),
    }
});
