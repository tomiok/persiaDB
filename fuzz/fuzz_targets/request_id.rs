//! Fuzz the rule of a client's request id (ROADMAP 13.0.27; SPEC §12.2 "Request ids"): any bytes of an `x-request-id`
//! header are taken as they are, or not at all, and what is taken can neither end a log line nor leave a quoted text.
#![no_main]

use libfuzzer_sys::fuzz_target;

#[allow(dead_code)] // The key's half is `authorization`'s.
#[path = "../../crates/persia-server/src/headers.rs"]
mod headers;

fuzz_target!(|data: &[u8]| {
    let follows = (1..129).contains(&data.len())
        && data.iter().all(
            |byte| matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'_' | b'.' | b'0'..=b':'),
        );
    match headers::request_id(data) {
        Some(id) => {
            assert!(follows, "taken: {data:?}");
            assert_eq!(id.as_bytes(), data);
            assert_eq!(format!("{id:?}"), format!("\"{id}\""), "needs an escape");
        }
        None => assert!(!follows, "not taken: {data:?}"),
    }
});
