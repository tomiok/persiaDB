//! The encoding of a remote log's objects (ROADMAP 12.3.4; SPEC §10.4 "The log", ADR-0082).
//!
//! Invariants:
//! 1. Golden files: the objects below encode to exactly the bytes in `tests/fixtures/log-object/v1/` and decode back to
//!    themselves. They are never regenerated once released (SPEC §15); `PERSIA_WRITE_LOG_OBJECT_FIXTURES=1` writes the
//!    missing ones.
//! 2. Any valid object round-trips, and its header reads the same without its payload.
//! 3. Any bit flip, truncation or extension is corruption; a field that breaks a rule is, under valid checksums too.
//! 4. Arbitrary bytes never panic, and what decodes encodes to the same bytes.
//! 5. Objects of two writers, or at two places, never have equal bytes, whatever they hold.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::path::PathBuf;

use persia_engine::lease::TOKEN_LIMIT;
use persia_engine::wal::{
    LogHeader, LogKind, LogObject, LogObjectError, MAX_CHUNK_LEN, WalRecord, decode_chunk,
    encode_chunk,
};
use persia_format::checksum::crc32c;
use proptest::prelude::*;

fn chunk() -> Vec<u8> {
    let records = [
        WalRecord::put("notes", b"an encoded document").unwrap(),
        WalRecord::delete("notes", "n0").unwrap(),
    ];
    encode_chunk(&records).unwrap()
}

/// An object written field by field, with valid checksums.
fn sealed(version: u32, token: u64, n: u64, kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = b"PWLO".to_vec();
    b.extend(version.to_le_bytes());
    b.extend(token.to_le_bytes());
    b.extend(n.to_le_bytes());
    b.extend(kind.to_le_bytes());
    b.extend(crc32c(payload).to_le_bytes());
    b.extend(crc32c(&b).to_le_bytes());
    b.extend_from_slice(payload);
    b
}

#[test]
fn golden_fixtures_decode_and_reencode_byte_for_byte() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/log-object/v1");
    let write = std::env::var_os("PERSIA_WRITE_LOG_OBJECT_FIXTURES").is_some();
    let chunk = chunk();
    for (name, object) in [
        ("records.wal", LogObject::records(5, 42, &chunk).unwrap()),
        (
            "fence.wal",
            LogObject::fence(TOKEN_LIMIT - 1, u64::MAX).unwrap(),
        ),
    ] {
        let path = dir.join(name);
        if write && !path.exists() {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, object.encode()).unwrap();
        }
        let stored = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (PERSIA_WRITE_LOG_OBJECT_FIXTURES=1 writes it)",
                path.display()
            )
        });
        assert_eq!(LogObject::decode(&stored).unwrap(), object, "{name}");
        assert_eq!(object.encode(), stored, "{name}: encoding changed");
    }
}

#[test]
fn the_bytes_are_the_specs() {
    let chunk = chunk();
    let records = LogObject::records(5, 42, &chunk).unwrap();
    assert_eq!(records.encode(), sealed(1, 5, 42, 1, &chunk));
    let fence = LogObject::fence(5, 42).unwrap();
    assert_eq!(fence.encode(), sealed(1, 5, 42, 2, &[]));
    assert_eq!(fence.encode().len(), LogHeader::LEN);
    assert_eq!((fence.chunk(), records.chunk()), (None, Some(&chunk[..])));
}

#[test]
fn fields_that_break_a_rule_are_corruption_under_valid_checksums() {
    let chunk = chunk();
    for (what, bytes) in [
        ("version 0", sealed(0, 5, 1, 1, &chunk)),
        ("token 0", sealed(1, 0, 1, 1, &chunk)),
        ("a token at the limit", sealed(1, TOKEN_LIMIT, 1, 1, &chunk)),
        ("kind 0", sealed(1, 5, 1, 0, &chunk)),
        ("kind 3", sealed(1, 5, 1, 3, &chunk)),
        ("records without a chunk", sealed(1, 5, 1, 1, &[])),
        ("a fence with a payload", sealed(1, 5, 1, 2, &chunk)),
    ] {
        let err = LogObject::decode(&bytes).unwrap_err();
        assert!(err.is_corruption(), "{what}: {err}");
    }
    // A newer encoding is not damage, with its payload or without.
    let newer = sealed(2, 5, 1, 9, &[7; 16]);
    let unsupported = LogObjectError::UnsupportedVersion { version: 2 };
    assert_eq!(LogObject::decode(&newer), Err(unsupported.clone()));
    assert_eq!(
        LogHeader::decode(&newer[..LogHeader::LEN]),
        Err(unsupported)
    );
}

#[test]
fn objects_that_break_a_rule_are_not_built() {
    let long = vec![0; MAX_CHUNK_LEN + 1];
    for built in [
        LogObject::fence(0, 1),
        LogObject::fence(TOKEN_LIMIT, 1),
        LogObject::records(0, 1, b"x"),
        LogObject::records(1, 1, &[]),
        LogObject::records(1, 1, &long),
    ] {
        let err = built.unwrap_err();
        assert!(
            matches!(err, LogObjectError::Invalid { .. }) && !err.is_corruption(),
            "{err}"
        );
    }
    let longest = LogObject::records(1, 1, &long[1..]).unwrap().encode();
    assert_eq!(longest.len(), LogObject::MAX_LEN);
    assert!(LogObject::decode(&longest).is_ok());
    let err = LogObject::decode(&sealed(1, 1, 1, 1, &long)).unwrap_err();
    assert!(err.is_corruption(), "{err}");
}

#[test]
fn every_bit_flip_truncation_and_extension_is_corruption() {
    let chunk = chunk();
    for bytes in [
        LogObject::records(5, 42, &chunk).unwrap().encode(),
        LogObject::fence(5, 42).unwrap().encode(),
    ] {
        let corrupt = |b: &[u8]| LogObject::decode(b).unwrap_err().is_corruption();
        for bit in 0..bytes.len() * 8 {
            let mut b = bytes.clone();
            b[bit / 8] ^= 1 << (bit % 8);
            assert!(corrupt(&b), "bit {bit}");
            if bit / 8 < LogHeader::LEN {
                let header = LogHeader::decode(&b[..LogHeader::LEN]);
                assert!(header.unwrap_err().is_corruption(), "bit {bit}");
            }
        }
        for end in 0..bytes.len() {
            assert!(corrupt(&bytes[..end]), "cut at {end}");
        }
        let mut long = bytes;
        long.push(0);
        assert!(corrupt(&long));
    }
}

/// The chunk's head has no checksum of its own, and a damaged one could read as another chunk.
#[test]
fn a_chunk_whose_head_was_damaged_never_decodes() {
    let chunk = chunk();
    let mut bytes = LogObject::records(5, 42, &chunk).unwrap().encode();
    bytes[LogHeader::LEN + 4] = 9;
    let chunk = &bytes[LogHeader::LEN..];
    assert!(
        !decode_chunk(chunk).unwrap_err().is_corruption(),
        "alone it looks like a newer chunk"
    );
    assert!(LogObject::decode(&bytes).unwrap_err().is_corruption());
}

proptest! {
    #[test]
    fn round_trips(
        token in 1..TOKEN_LIMIT,
        n in any::<u64>(),
        payload in prop::collection::vec(any::<u8>(), 0..200),
    ) {
        let object = if payload.is_empty() {
            LogObject::fence(token, n)
        } else {
            LogObject::records(token, n, &payload)
        };
        let object = object.unwrap();
        let bytes = object.encode();
        let decoded = LogObject::decode(&bytes).unwrap();
        prop_assert_eq!(decoded, object);
        prop_assert_eq!((decoded.fence_token(), decoded.n()), (token, n));
        prop_assert_eq!(decoded.chunk(), (!payload.is_empty()).then_some(&payload[..]));
        let header = LogHeader::decode(&bytes[..LogHeader::LEN]).unwrap();
        prop_assert_eq!((header.fence_token(), header.n()), (token, n));
        prop_assert_eq!(header.kind() == LogKind::Fence, payload.is_empty());
    }

    #[test]
    fn two_writers_or_places_never_give_equal_bytes(
        a in (1..4u64, 0..4u64),
        b in (1..4u64, 0..4u64),
        payload in prop::collection::vec(any::<u8>(), 1..50),
    ) {
        let bytes = |(token, n)| LogObject::records(token, n, &payload).unwrap().encode();
        prop_assert_eq!(bytes(a) == bytes(b), a == b);
    }

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..80)) {
        let _ = LogHeader::decode(&bytes);
        if let Ok(object) = LogObject::decode(&bytes) {
            prop_assert_eq!(object.encode(), bytes);
        }
    }
}
