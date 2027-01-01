//! The pieces of the remote reader that need no database; the rest is in `tests/remote_database.rs`.

#![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

use super::*;

#[test]
fn only_a_manifests_own_key_has_a_seq() {
    assert_eq!(manifest_seq("manifests/00000000000000000042.mf"), Some(42));
    assert_eq!(
        manifest_seq("manifests/18446744073709551615.mf"),
        Some(u64::MAX)
    );
    for key in [
        "manifests/00000000000000000000.mf", // no commit has seq 0
        "manifests/18446744073709551616.mf", // above u64
        "manifests/42.mf",
        "manifests/+0000000000000000042.mf",
        "manifests/000000000000000000042.mf",
        "manifests/00000000000000000042.mf.tmp",
        "manifests/00000000000000000042",
        "manifests/a/00000000000000000042.mf",
        "segments/00000000000000000042.mf",
    ] {
        assert_eq!(manifest_seq(key), None, "{key}");
    }
}

#[test]
fn a_store_error_keeps_what_it_says_about_the_bytes() {
    let key = || Key::new("segments/c/1.seg").unwrap();
    let short = StorageError::ShortRead {
        key: key(),
        requested: 10..30,
        returned: 4,
    };
    assert!(matches!(
        read_error(&(10..30), short),
        ReadError::Format(persia_format::Error::Corrupt {
            offset: 10,
            reason: Corruption::UnexpectedEof {
                needed: 20,
                available: 4
            }
        })
    ));
    let denied = StorageError::Denied {
        op: persia_storage::Op::GetRange,
        target: "segments/c/1.seg".into(),
        source: "403".into(),
    };
    for (error, expected) in [
        (StorageError::NotFound { key: key() }, ErrorKind::NotFound),
        (denied, ErrorKind::Denied),
        (
            // A store's own file is missing: no object is.
            StorageError::Io {
                op: persia_storage::Op::GetRange,
                target: "segments/c/1.seg".into(),
                source: std::io::ErrorKind::NotFound.into(),
            },
            ErrorKind::Io,
        ),
    ] {
        let read = read_error(&(10..30), error);
        assert!(!read.is_corruption());
        assert!(
            matches!(&read, ReadError::Store { offset: 10, len: 20, kind, message }
                if *kind == expected && message.contains("segments/c/1.seg")),
            "{read:?}"
        );
    }
}
