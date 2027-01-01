//! Fuzz the writer lease's encoding (ROADMAP 13.1.1; SPEC §11.3, ADR-0083): arbitrary bytes never panic, and an accepted
//! lease encodes back to the bytes it came from.
//!
//! The first input byte picks the mode: odd, the rest is decoded as it is; even, its CRC32C trailer is recomputed
//! first, so mutations reach the rules behind the checksum.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_engine::lease::LeaseRecord;
use persia_format::checksum::crc32c;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let mut input = rest.to_vec();
    if mode % 2 == 0
        && let Some(end) = input.len().checked_sub(4)
    {
        let crc = crc32c(&input[..end]);
        input[end..].copy_from_slice(&crc.to_le_bytes());
    }
    if let Ok(lease) = LeaseRecord::decode(&input) {
        assert_eq!(lease.encode(), input);
    }
});
