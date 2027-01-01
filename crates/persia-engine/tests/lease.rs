//! The writer lease's encoding (ROADMAP 13.1.1; SPEC §11.3, ADR-0083).
//!
//! Invariants:
//! 1. Golden files: the leases below encode to exactly the bytes in `tests/fixtures/lease/v1/` and decode back to
//!    themselves. They are never regenerated once released (SPEC §15); `PERSIA_WRITE_LEASE_FIXTURES=1` writes the
//!    missing ones.
//! 2. Any valid lease round-trips.
//! 3. Any bit flip, truncation or extension is corruption; a field that breaks a rule is, under a valid checksum too.
//! 4. Arbitrary bytes never panic, and what decodes encodes to the same bytes.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::path::PathBuf;

use persia_engine::lease::{LeaseRecord, LeaseRecordError, TOKEN_LIMIT};
use persia_format::checksum::crc32c;
use proptest::prelude::*;

const HOLDER: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;

fn held() -> LeaseRecord {
    LeaseRecord::new(HOLDER, 5, 3, 1_798_761_600_000).unwrap()
}

fn released() -> LeaseRecord {
    LeaseRecord::new(u128::MAX, TOKEN_LIMIT - 1, u64::MAX, 0).unwrap()
}

#[test]
fn golden_fixtures_decode_and_reencode_byte_for_byte() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lease/v1");
    let write = std::env::var_os("PERSIA_WRITE_LEASE_FIXTURES").is_some();
    for (name, lease) in [("held.lease", held()), ("released.lease", released())] {
        let path = dir.join(name);
        if write && !path.exists() {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, lease.encode()).unwrap();
        }
        let stored = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (PERSIA_WRITE_LEASE_FIXTURES=1 writes it)",
                path.display()
            )
        });
        assert_eq!(LeaseRecord::decode(&stored).unwrap(), lease, "{name}");
        assert_eq!(lease.encode(), stored, "{name}: encoding changed");
    }
}

/// An encoding written field by field, with a valid checksum.
fn sealed(version: u32, token: u64, renewal: u64, extra: &[u8]) -> Vec<u8> {
    let mut b = b"PLSE".to_vec();
    b.extend(version.to_le_bytes());
    b.extend(HOLDER.to_le_bytes());
    b.extend(token.to_le_bytes());
    b.extend(renewal.to_le_bytes());
    b.extend(1_798_761_600_000_u64.to_le_bytes());
    b.extend_from_slice(extra);
    b.extend(crc32c(&b).to_le_bytes());
    b
}

#[test]
fn the_bytes_are_the_specs() {
    assert_eq!(held().encode(), sealed(1, 5, 3, &[]));
    assert_eq!(held().encode().len(), 52);
}

#[test]
fn fields_that_break_a_rule_are_corruption_under_a_valid_checksum() {
    for (what, bytes) in [
        ("version 0", sealed(0, 5, 3, &[])),
        ("token 0", sealed(1, 0, 3, &[])),
        ("a token at the limit", sealed(1, TOKEN_LIMIT, 3, &[])),
        ("renewal 0", sealed(1, 5, 0, &[])),
        ("a longer body", sealed(1, 5, 3, &[0; 8])),
    ] {
        let err = LeaseRecord::decode(&bytes).unwrap_err();
        assert!(err.is_corruption(), "{what}: {err}");
    }
    // A newer encoding may be of any length, and is not damage.
    for extra in [&[][..], &[7; 16]] {
        assert_eq!(
            LeaseRecord::decode(&sealed(2, 5, 3, extra)),
            Err(LeaseRecordError::UnsupportedVersion { version: 2 })
        );
    }
    for (token, renewal) in [(0, 1), (TOKEN_LIMIT, 1), (1, 0)] {
        let err = LeaseRecord::new(1, token, renewal, 0).unwrap_err();
        assert!(!err.is_corruption(), "{err}");
    }
}

#[test]
fn every_bit_flip_truncation_and_extension_is_corruption() {
    let bytes = held().encode();
    let corrupt = |b: &[u8]| LeaseRecord::decode(b).unwrap_err().is_corruption();
    for bit in 0..bytes.len() * 8 {
        let mut b = bytes.clone();
        b[bit / 8] ^= 1 << (bit % 8);
        assert!(corrupt(&b), "bit {bit}");
    }
    for end in 0..bytes.len() {
        assert!(corrupt(&bytes[..end]), "cut at {end}");
    }
    let mut long = bytes;
    long.push(0);
    assert!(corrupt(&long));
}

proptest! {
    #[test]
    fn round_trips(holder in any::<u128>(), token in 1..TOKEN_LIMIT, renewal in 1..=u64::MAX, end in any::<u64>()) {
        let lease = LeaseRecord::new(holder, token, renewal, end).unwrap();
        prop_assert_eq!(LeaseRecord::decode(&lease.encode()).unwrap(), lease);
        prop_assert_eq!(
            (lease.holder_id(), lease.fence_token(), lease.renewal(), lease.expires_at()),
            (holder, token, renewal, end)
        );
    }

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..80)) {
        if let Ok(lease) = LeaseRecord::decode(&bytes) {
            prop_assert_eq!(lease.encode(), bytes);
        }
    }
}
