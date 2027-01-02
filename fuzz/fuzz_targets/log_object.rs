//! Fuzz the objects of a remote log (ROADMAP 12.3.4; SPEC §10.4 "The log", ADR-0082): arbitrary bytes never panic, as an
//! object, as a header alone, or as the chunk inside, and an accepted object encodes back to the bytes it came from.
//!
//! The first input byte picks the mode: odd, the rest is decoded as it is; even, its two checksums are recomputed
//! first, so mutations reach the rules behind them and the chunk.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_engine::wal::{LogHeader, LogObject, decode_chunk};
use persia_format::checksum::crc32c;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let mut input = rest.to_vec();
    if mode % 2 == 0 && input.len() >= LogHeader::LEN {
        let payload = crc32c(&input[LogHeader::LEN..]);
        input[28..32].copy_from_slice(&payload.to_le_bytes());
        let header = crc32c(&input[..32]);
        input[32..36].copy_from_slice(&header.to_le_bytes());
    }
    let header = LogHeader::decode(&input);
    if let Ok(object) = LogObject::decode(&input) {
        assert_eq!(object.encode(), input);
        let header = header.expect("the whole object decodes");
        assert_eq!(
            (header.fence_token(), header.n()),
            (object.fence_token(), object.n())
        );
        if let Some(records) = object.chunk().and_then(|chunk| decode_chunk(chunk).ok()) {
            records.for_each(drop);
        }
    }
});
