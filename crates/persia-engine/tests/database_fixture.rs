//! The golden databases (ROADMAP 6.3.8, 6.4.3; SPEC §4.4, §8.3, §9.1, §15): containers written by the commit path. The
//! first holds a Segment frame whose `BlobRefs` section has a `BlobRef` with non-empty `user_meta`, and one WAL record
//! after the last commit; the second, tombstone sidecars.
//!
//! Invariants:
//! 1. Writing the database again, with the same ids, clock and documents, gives exactly the bytes of
//!    `tests/fixtures/database/v1.0/blob-ref.persia`: a change to the commit path, the segment writer or any
//!    encoding inside shows up here. The file is never regenerated once released (SPEC §15);
//!    `PERSIA_WRITE_DATABASE_FIXTURES=1` writes it when missing.
//! 2. Opening the fixture shows the committed segment with the blob reference and its `user_meta`, and the replayed
//!    document after it.
//! 3. `tombstones.persia` (ROADMAP 6.4.3, ADR-0030), written by the commit path before ROADMAP 6.4.6, holds three
//!    segments, a second sidecar version that deletes all of the first segment, and a delete in the WAL. It opens
//!    forever to the documents the commits left, the replayed delete hiding a segment's document, and a merge drops
//!    the fully deleted segment.
//! 4. `emptied.persia` (ROADMAP 6.4.6): the same commits today, whose third removes the segment it empties instead of
//!    writing that sidecar. It is stable byte for byte and opens to the same documents.
//! 5. Since ROADMAP 15.2.26 the segment writer stores the `IdList` and `BlobRefs` blocks uncompressed (SPEC §5.2,
//!    §5.3.6): invariants 1 and 4's byte stability is that of `blob-ref-raw-ids.persia` and `emptied-raw-ids.persia`,
//!    and `blob-ref.persia` and `emptied.persia`, written with zstd `BlobRefs` blocks (asserted), are kept as an older
//!    writer's files and open forever to the same documents (SPEC §15: a reader takes either codec per block).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use persia_engine::db::{Database, DatabaseOptions, ManualClock, SegmentIds};
use persia_engine::document::{Document, Value};
use persia_engine::memtable::IdState;
use persia_engine::schema::{
    CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::segment::{SectionKind, Segment};
use persia_engine::view::SearchView;
use persia_engine::wal::Durability;
use persia_format::blob::{BlobId, BlobRef};
use persia_format::block::{BlockHeader, BlockReader};
use persia_format::compress::Codec;
use persia_format::frame::{FrameKind, FrameScanner};
use persia_format::superblock::FIRST_FRAME_OFFSET;
use persia_format::{ByteSource, Reader};
use persia_storage::container::sim::SimFile;
use persia_storage::container::{Container, Mode};

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/database/v1.0/blob-ref.persia")
}

fn schema() -> CollectionSchema {
    SchemaBuilder::new("files")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field("kind", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap()
}

fn blob_ref() -> BlobRef {
    let meta = BTreeMap::from([
        ("camera".to_owned(), "X100V".to_owned()),
        ("taken".to_owned(), "2026-10-01".to_owned()),
    ]);
    BlobRef::new(
        BlobId::from_bytes([0xab; 32]),
        3_000_000,
        "image/jpeg",
        1 << 20,
        meta,
    )
    .unwrap()
}

fn docs() -> (Document, Document, Document) {
    let s = schema();
    let title = s.field("title").unwrap().id();
    let kind = s.field("kind").unwrap().id();
    let mut photo = Document::new("photo-1")
        .with(title, Value::String("Sunset over the harbour".into()))
        .with(kind, Value::String("image".into()));
    photo.set_blob_ref(Some(blob_ref()));
    let note = Document::new("note-1")
        .with(title, Value::String("Shopping list".into()))
        .with(kind, Value::String("text".into()));
    let late = Document::new("note-2")
        .with(title, Value::String("Written after the commit".into()))
        .with(kind, Value::String("text".into()));
    (photo, note, late)
}

fn options() -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_790_000_000_000_000)),
        segment_ids: SegmentIds::seeded(2026),
        ..DatabaseOptions::default()
    }
}

/// The database, written by the commit path: create, collection, two puts and a flush, then one put left in the WAL.
fn write() -> Vec<u8> {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), *b"persia-golden-db", options()).unwrap();
    db.create_collection(schema()).unwrap();
    let (photo, note, late) = docs();
    db.put_batch("files", &[photo, note], Durability::Fsync)
        .unwrap();
    assert_eq!(db.commit().unwrap(), 3);
    db.put("files", &late, Durability::Fsync).unwrap();
    drop(db);
    file.durable_bytes()
}

#[test]
fn golden_database_is_stable_and_opens() {
    let written = write();
    let stored = stored("blob-ref-raw-ids.persia", || written.clone());
    assert_eq!(
        written, stored,
        "the commit path changed the database's bytes"
    );
    check_blob_ref(stored);
}

#[test]
fn golden_database_with_compressed_ids_still_opens() {
    // Kept as a file of the segment writer before ROADMAP 15.2.26, which stored `IdList` and `BlobRefs` blocks in
    // zstd where zstd shrank them, so such segments keep opening: do not regenerate it.
    let stored = std::fs::read(path()).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: kept as written before ROADMAP 15.2.26; restore it from git",
            path().display()
        )
    });
    // What it is kept for: its `BlobRefs` block is zstd (rewritten by today's writer it would be `None`, and the test
    // would prove nothing). Its one `IdList` block was too small for zstd to shrink, so the older writer stored it
    // `None` as well; `multiblock.pseg` pins reading zstd `IdList` blocks (`tests/segment/golden.rs`).
    let blob_refs = codecs(&stored, SectionKind::BlobRefs);
    assert_eq!(blob_refs, [Codec::Zstd]);
    assert_eq!(codecs(&stored, SectionKind::IdList), [Codec::None]);
    check_blob_ref(stored);
}

/// What both blob-reference databases show: the committed segment with the blob reference and its `user_meta`, and
/// the replayed document after it.
fn check_blob_ref(stored: Vec<u8>) {
    // The frames, as a container reader sees them.
    let container =
        Container::open_on(SimFile::from_bytes(stored.clone()), Mode::ReadOnly).unwrap();
    assert_eq!(container.superblock().seq, 3);
    let kinds: Vec<FrameKind> = container.frames().iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [FrameKind::Manifest, FrameKind::WalChunk]);
    drop(container);

    let db = Database::open_on(SimFile::from_bytes(stored), options()).unwrap();
    let snapshot = db.snapshot();
    let files = snapshot.collection("files").unwrap();
    assert_eq!(files.segments().len(), 1);
    let segment = &files.segments()[0];
    let (photo, note, late) = docs();
    let (docid, found) = segment.document_by_id("photo-1").unwrap().unwrap();
    assert_eq!(found, photo);
    let blob = segment.blob_ref(docid).unwrap().unwrap();
    assert_eq!(blob, blob_ref());
    assert!(!blob.user_meta().is_empty());
    assert_eq!(segment.document_by_id("note-1").unwrap().unwrap().1, note);
    let memtable = files.memtable();
    let Some(IdState::Live(late_id)) = memtable.lookup("note-2") else {
        panic!("note-2 is not replayed");
    };
    assert_eq!(memtable.document(late_id).unwrap(), late);
}

fn database_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/database/v1.0")
        .join(name)
}

/// The database with tombstone sidecars (ROADMAP 6.4.3), written by the commit path: `photo-1` and `note-1` flushed
/// into S1; `note-1` deleted and `note-2` put (S1's sidecar v1, S2); `photo-1` replaced (S3; this deletes the rest
/// of S1, which the commit removes, ROADMAP 6.4.6; builds before wrote S1's sidecar v2); then a delete of `note-2`
/// left in the WAL.
fn write_tombstones() -> Vec<u8> {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), *b"persia-golden-tb", options()).unwrap();
    db.create_collection(schema()).unwrap();
    let (photo, note, late) = docs();
    db.put_batch("files", &[photo.clone(), note], Durability::Fsync)
        .unwrap();
    assert_eq!(db.commit().unwrap(), 3);
    db.delete("files", "note-1", Durability::Fsync).unwrap();
    db.put("files", &late, Durability::Fsync).unwrap();
    assert_eq!(db.commit().unwrap(), 4);
    db.put("files", &replaced(&photo), Durability::Fsync)
        .unwrap();
    assert_eq!(db.commit().unwrap(), 5);
    db.delete("files", "note-2", Durability::Fsync).unwrap();
    drop(db);
    file.durable_bytes()
}

fn replaced(photo: &Document) -> Document {
    let title = schema().field("title").unwrap().id();
    photo
        .clone()
        .with(title, Value::String("Sunrise over the harbour".into()))
}

/// The stored database `name`, written by `write` when missing and `PERSIA_WRITE_DATABASE_FIXTURES` is set.
fn stored(name: &str, write: impl FnOnce() -> Vec<u8>) -> Vec<u8> {
    let path = database_path(name);
    if std::env::var_os("PERSIA_WRITE_DATABASE_FIXTURES").is_some() && !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, write()).unwrap();
    }
    std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (PERSIA_WRITE_DATABASE_FIXTURES=1 writes it)",
            path.display()
        )
    })
}

/// What both tombstone databases show: `photo-1` replaced, `note-1` deleted by a sidecar, `note-2` in a segment and
/// hidden by the replayed delete.
fn check_tombstoned(db: &Database<SimFile>, note_segment: usize) {
    let snapshot = db.snapshot();
    let files = snapshot.collection("files").unwrap();
    let (photo, _, _) = docs();
    assert_eq!(files.get("photo-1").unwrap(), Some(replaced(&photo)));
    assert_eq!(files.get("note-1").unwrap(), None);
    // In a segment, hidden by the replayed delete.
    assert_eq!(files.get("note-2").unwrap(), None);
    assert!(
        files.segments()[note_segment]
            .document_by_id("note-2")
            .unwrap()
            .is_some()
    );
    assert_eq!(files.memtable().lookup("note-2"), Some(IdState::Deleted));
}

fn sidecars(db: &Database<SimFile>) -> Vec<Option<(u64, u32)>> {
    db.manifest()
        .collection("files")
        .unwrap()
        .segments()
        .iter()
        .map(|e| e.tombstones.map(|t| (t.version, t.deleted)))
        .collect()
}

#[test]
fn golden_database_with_a_fully_deleted_segment_still_opens() {
    // Kept as a file of the commit path before ROADMAP 6.4.6, so a fully deleted listed segment keeps opening: do
    // not regenerate it.
    let stored = stored("tombstones.persia", || {
        panic!("tombstones.persia is kept as written before ROADMAP 6.4.6; restore it from git")
    });
    let mut db = Database::open_on(SimFile::from_bytes(stored), options()).unwrap();
    assert_eq!(db.seq(), 5);
    assert_eq!(sidecars(&db), [Some((2, 2)), None, None]);
    // The decoded sidecar, not only the manifest's counts.
    let snapshot = db.snapshot();
    let deleted: Vec<u32> = snapshot.collection("files").unwrap().tombstones()[0]
        .as_ref()
        .unwrap()
        .docids()
        .iter()
        .collect();
    assert_eq!(deleted, [0, 1]);
    check_tombstoned(&db, 1);
    // The merge policy's drop plan removes the fully deleted segment (SPEC §8.5).
    db.finish_merges().unwrap();
    assert_eq!(sidecars(&db), [None, None]);
    check_tombstoned(&db, 0);
}

#[test]
fn golden_database_dropping_an_emptied_segment_is_stable_and_opens() {
    let written = write_tombstones();
    let stored = stored("emptied-raw-ids.persia", || written.clone());
    assert_eq!(
        written, stored,
        "the commit path changed the database's bytes"
    );
    check_emptied(stored);
}

#[test]
fn golden_database_dropping_an_emptied_segment_with_compressed_ids_still_opens() {
    // Kept as a file of the segment writer before ROADMAP 15.2.26 (zstd `BlobRefs` blocks): do not regenerate it.
    let stored = stored("emptied.persia", || {
        panic!("emptied.persia is kept as written before ROADMAP 15.2.26; restore it from git")
    });
    // What it is kept for, as for `blob-ref.persia`: zstd `BlobRefs` blocks.
    assert_eq!(
        codecs(&stored, SectionKind::BlobRefs),
        [Codec::Zstd, Codec::Zstd]
    );
    check_emptied(stored);
}

/// What both emptied databases show (ROADMAP 6.4.6).
fn check_emptied(stored: Vec<u8>) {
    let db = Database::open_on(SimFile::from_bytes(stored), options()).unwrap();
    assert_eq!(db.seq(), 5);
    // S1 is gone: its last live document was deleted by the commit that replaced `photo-1` (ROADMAP 6.4.6).
    assert_eq!(sidecars(&db), [None, None]);
    check_tombstoned(&db, 0);
}

/// The codec of every block of each `kind` section of every Segment frame in the container `bytes`, so a test of an
/// older writer's file can show the file still holds what it is kept for.
fn codecs(bytes: &[u8], kind: SectionKind) -> Vec<Codec> {
    let start = usize::try_from(FIRST_FRAME_OFFSET).unwrap();
    let mut codecs = Vec::new();
    for frame in FrameScanner::new(&bytes[start..], FIRST_FRAME_OFFSET) {
        if frame.kind() != FrameKind::Segment {
            continue;
        }
        let payload = frame.payload(usize::MAX).unwrap().into_owned();
        let segment = Segment::open(ByteSource::new(payload.clone().into()), &schema()).unwrap();
        for s in segment
            .sections()
            .unwrap()
            .iter()
            .filter(|s| s.kind == kind)
        {
            let at = usize::try_from(s.offset).unwrap();
            let section = &payload[at..at + usize::try_from(s.len).unwrap()];
            let reader = BlockReader::open(section, 0).unwrap();
            for i in 0..reader.block_count() {
                let block = usize::try_from(reader.block_range(i).unwrap().start).unwrap();
                let header = BlockHeader::decode(&mut Reader::new(&section[block..])).unwrap();
                codecs.push(header.codec);
            }
        }
    }
    codecs
}
