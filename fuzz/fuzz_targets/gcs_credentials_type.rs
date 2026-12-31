//! Fuzz the scanner that reads the `type` of a GCS credentials file (ROADMAP 12.1.33; SPEC §10.3): any bytes are a type or
//! a refusal, and where the bytes are a JSON object it agrees with a JSON parser.
//!
//! The file is compiled by path, so the fuzz workspace does not depend on `persia-cloud` and its HTTP stack.
#![no_main]

use libfuzzer_sys::fuzz_target;
use serde_json::Value;

#[path = "../../crates/persia-cloud/src/credentials_file.rs"]
mod credentials_file;

use credentials_file::{FileType, file_type};

/// How deep arrays and objects nest in `value`, itself included.
fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Object(members) => 1 + members.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fuzz_target!(|data: &[u8]| {
    let found = file_type(data);
    if let Ok(FileType::Plain(text)) = &found {
        assert!(!text.contains(['"', '\\']), "{text:?}");
    }
    let Ok(Value::Object(members)) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    // The scanner's own limit is 64 levels under the object.
    let Ok(found) = found else {
        assert!(members.values().any(|value| depth(value) > 64));
        return;
    };
    // The parser keeps the last of two members with one name and the scanner the first, and an escape can spell the
    // name another way: compared where there is one, spelled plainly.
    let named = data.windows(6).filter(|w| *w == b"\"type\"").count();
    if named == 1 && !data.contains(&b'\\') {
        let expected = match members.get("type") {
            Some(Value::String(text)) => FileType::Plain(text.clone()),
            _ => FileType::Absent,
        };
        assert_eq!(found, expected);
    }
});
