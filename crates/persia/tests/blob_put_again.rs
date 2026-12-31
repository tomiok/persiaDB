//! A blob put again does not grow the pack (ROADMAP 13.0.31; SPEC §9.2, §9.3): the writer hashes the bytes, asks whether
//! the blob is bound, and stages only what is not.
//!
//! Invariants:
//! 1. A blob of fewer chunks than a window put again leaves the pack's bytes as they are, whatever its size, and answers
//!    the bound blob with this call's own `mime`; one of a window or more writes again the windows that filled before
//!    its end was read, which is all of it when its last chunk fills one.
//! 2. Puts of one new blob at once are one blob; each writes it at most once, and none after them writes at all.
#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, missing_docs)] // Tests: inputs are fixed.

use std::path::{Path, PathBuf};
use std::sync::Barrier;

use persia::{Db, PutBlobOptions};

/// The least chunk; a window is 64 of them.
const CHUNK: u32 = 64 << 10;
const WINDOW: usize = 64 * CHUNK as usize;

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed) ^ ((i >> 11) as u8))
        .collect()
}

fn pack(path: &Path) -> PathBuf {
    path.with_extension("persia.blobs")
}

fn small_chunks() -> PutBlobOptions {
    PutBlobOptions::new().chunk_size(CHUNK)
}

#[test]
fn a_blob_put_again_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let sizes = [
        0,
        1,
        1_000,
        64 << 10,
        (64 << 10) + 1,
        200_000,
        WINDOW - CHUNK as usize,
    ];
    for (seed, len) in sizes.into_iter().enumerate() {
        let data = bytes(len, seed as u8);
        let first = db.put_blob(&data[..], &small_chunks()).unwrap();
        let once = std::fs::read(pack(&path)).unwrap();
        for options in [
            small_chunks().mime("text/plain"),
            // Another chunk size: the bound blob keeps its own.
            PutBlobOptions::new().mime("text/plain"),
            small_chunks()
                .mime("text/plain")
                .expected_size(len as u64)
                .expected_id(first.blob_id()),
        ] {
            let again = db.put_blob(&data[..], &options).unwrap();
            assert_eq!(again.blob_id(), first.blob_id(), "{len}");
            assert_eq!(again.chunk_size(), first.chunk_size(), "{len}");
            assert_eq!(again.mime(), "text/plain", "{len}");
            assert!(std::fs::read(pack(&path)).unwrap() == once, "{len}");
            assert!(db.get_blob_range(&again, 0..len as u64).unwrap() == data);
        }
    }
    db.close().unwrap();
}

#[test]
fn a_blob_of_two_windows_put_again_writes_the_first_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let data = bytes(WINDOW + WINDOW / 2, 1);
    let first = db.put_blob(&data[..], &small_chunks()).unwrap();
    let once = std::fs::metadata(pack(&path)).unwrap().len();
    assert_eq!(db.put_blob(&data[..], &small_chunks()).unwrap(), first);
    let grown = std::fs::metadata(pack(&path)).unwrap().len() - once;
    // 64 chunks, each in a frame with 64 bytes of its own.
    assert_eq!(grown, WINDOW as u64 + 64 * 64);
    assert!(db.get_blob_range(&first, 0..first.size()).unwrap() == data);
    db.close().unwrap();
    // Nothing was bound after them, so the next writer's open cuts them off.
    Db::open(&path).unwrap().close().unwrap();
    assert_eq!(std::fs::metadata(pack(&path)).unwrap().len(), once);
}

#[test]
fn puts_of_one_new_blob_at_once_are_one_blob() {
    const PUTS: usize = 4;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let options = PutBlobOptions::new();
    db.put_blob(&b"the pack is there"[..], &options).unwrap();
    for round in 0..20 {
        let data = bytes(100_000, round);
        let before = std::fs::metadata(pack(&path)).unwrap().len();
        let barrier = Barrier::new(PUTS);
        let stored: Vec<_> = std::thread::scope(|scope| {
            let puts: Vec<_> = (0..PUTS)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        db.put_blob(&data[..], &options).unwrap()
                    })
                })
                .collect();
            puts.into_iter().map(|put| put.join().unwrap()).collect()
        });
        assert!(
            stored.iter().all(|r| *r == stored[0]),
            "{round}: {stored:?}"
        );
        let after = std::fs::metadata(pack(&path)).unwrap().len();
        // The chunk of each put that found nothing, and one index: less than a chunk's length besides.
        let copies = (after - before) / 100_000;
        assert!((1..=PUTS as u64).contains(&copies), "{round}: {copies}");
        assert_eq!(db.put_blob(&data[..], &options).unwrap(), stored[0]);
        assert_eq!(std::fs::metadata(pack(&path)).unwrap().len(), after);
        assert!(db.get_blob_range(&stored[0], 0..100_000).unwrap() == data);
    }
    db.close().unwrap();
}
