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
//! 6. Since ROADMAP 15.2.33 the segment writer stores up to four bounding `(tf, norm)` pairs per `Skip` entry (48 bytes)
//!    behind `incompat_flags` bit 0, `skip_pairs` (SPEC §5.1, §5.3.2; ADR-0071): invariants 1 and 4's byte stability
//!    is now that of `blob-ref-skip-pairs.persia` and `emptied-skip-pairs.persia`, whose segments carry the flag, and
//!    the `-raw-ids` files join `blob-ref.persia`, `emptied.persia` and `tombstones.persia` as older writers' files
//!    (40-byte entries, `incompat_flags` 0, asserted) that open forever to the same documents and hits; a merge of
//!    such segments writes one with the flag.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CollectionSnapshot, Database, DatabaseOptions, Execution, ManualClock, SearchRequest,
    SegmentIds, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::memtable::IdState;
use persia_engine::merge::{MergeSource, merge};
use persia_engine::query::{Query, TermQuery};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::search::{Projection, SearchPlan};
use persia_engine::segment::{INCOMPAT_SKIP_PAIRS, SectionKind, Segment, WriteOptions};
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

/// The schema of every golden database, its text field at `standard@1` with the version written out. The files were
/// written at version 1, and a build that has a newer version of `standard` keeps version 1, which it runs on its own
/// Unicode tables (SPEC §6.3.1, ADR-0025 decision 3). An unversioned `TextOptions::default()` follows the current
/// version: it would then neither write these bytes again nor have the schema hash the files' segments record.
fn schema() -> CollectionSchema {
    SchemaBuilder::new("files")
        .field(
            "title",
            FieldKind::Text(
                TextOptions::default().analyzer(AnalyzerRef::new("standard", 1).unwrap()),
            ),
        )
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
    let stored = stored("blob-ref-skip-pairs.persia", || written.clone());
    assert_eq!(
        written, stored,
        "the commit path changed the database's bytes"
    );
    // Invariant 6: today's writer sets `skip_pairs` on every segment (SPEC §5.1, ADR-0071 decision 4).
    assert_eq!(flags(&stored), [(true, INCOMPAT_SKIP_PAIRS)]);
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
    // Written before ROADMAP 15.2.33 too: 40-byte `Skip` entries, no flag.
    assert_eq!(flags(&stored), [(false, 0)]);
    check_blob_ref(stored);
}

#[test]
fn golden_database_with_loose_skip_entries_still_opens() {
    // Kept as a file of the segment writer before ROADMAP 15.2.33 (40-byte `Skip` entries, `incompat_flags` 0, the
    // byte-stable file of ROADMAP 15.2.26), so such segments keep opening: do not regenerate it.
    let stored = stored("blob-ref-raw-ids.persia", || {
        panic!(
            "blob-ref-raw-ids.persia is kept as written before ROADMAP 15.2.33; restore it from git"
        )
    });
    // What it is kept for: no `skip_pairs` flag (rewritten by today's writer it would carry it, and the test would
    // prove nothing). Its ids are uncompressed, as 15.2.26 left them.
    assert_eq!(flags(&stored), [(false, 0)]);
    assert_eq!(codecs(&stored, SectionKind::BlobRefs), [Codec::None]);
    check_blob_ref(stored);
}

/// What both blob-reference databases show: the committed segment with the blob reference and its `user_meta`, and
/// the replayed document after it; and a search on the segment and the replayed document finds them (whatever the
/// layout of the segment's `Skip` entries, SPEC §5.3.2).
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
    // Searches read the segment and the memtable's list (no list here reaches 128 documents, so no `Skip` entry:
    // the 40-byte layout is read by the frozen segment goldens, `tests/segment/golden.rs`).
    assert_eq!(search_ids(files, "title", "harbour"), ["photo-1"]);
    assert_eq!(search_ids(files, "title", "list"), ["note-1"]);
    assert_eq!(search_ids(files, "title", "commit"), ["note-2"]);
    assert_eq!(search_ids(files, "kind", "text"), ["note-1", "note-2"]);
    assert_eq!(search_ids(files, "title", "missing"), Vec::<String>::new());
}

/// The ids of the hits of a `term` query on `field`, by score then id order (SPEC §7.4), through the database's
/// search path (block-max WAND over every view, SPEC §7.3).
fn search_ids(files: &CollectionSnapshot, field: &str, term: &str) -> Vec<String> {
    let memtable = files.memtable();
    let views = files.views(&memtable).unwrap();
    let stats = files.search_statistics(&memtable);
    let query = Query::Term(TermQuery {
        field: files.schema().field(field).unwrap().id(),
        term: term.to_owned(),
    });
    let plan = SearchPlan::new(&query, files.schema(), &stats).unwrap();
    let request = SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let exec = Execution::default().threads(Threads::Current);
    let mut ids: Vec<String> = views
        .search_with(&plan, &request, &exec)
        .unwrap()
        .hits
        .iter()
        .map(|h| h.document.id().to_owned())
        .collect();
    // Two hits of equal score rank by location, which this test does not pin: compare as a set.
    ids.sort();
    ids
}

/// `(skip_pairs, incompat_flags)` of every Segment frame of the container `bytes`, in frame order (SPEC §5.1).
fn flags(bytes: &[u8]) -> Vec<(bool, u64)> {
    segments(bytes)
        .iter()
        .map(|s| (s.skip_pairs(), s.incompat_flags()))
        .collect()
}

/// Every Segment frame of the container `bytes`, opened, in frame order.
fn segments(bytes: &[u8]) -> Vec<Segment> {
    let start = usize::try_from(FIRST_FRAME_OFFSET).unwrap();
    FrameScanner::new(&bytes[start..], FIRST_FRAME_OFFSET)
        .filter(|frame| frame.kind() == FrameKind::Segment)
        .map(|frame| {
            let payload = frame.payload(usize::MAX).unwrap().into_owned();
            Segment::open(ByteSource::new(payload.into()), &schema()).unwrap()
        })
        .collect()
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
    // Searches over the segments (either `Skip` layout) see the sidecar's and the replayed deletes.
    assert_eq!(search_ids(files, "title", "harbour"), ["photo-1"]);
    assert_eq!(search_ids(files, "title", "sunrise"), ["photo-1"]);
    assert_eq!(search_ids(files, "title", "sunset"), Vec::<String>::new());
    assert_eq!(search_ids(files, "title", "list"), Vec::<String>::new());
    assert_eq!(search_ids(files, "title", "commit"), Vec::<String>::new());
    assert_eq!(search_ids(files, "kind", "image"), ["photo-1"]);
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
    // Written before ROADMAP 15.2.33 too: three segments with 40-byte `Skip` entries and no flag.
    assert_eq!(flags(&stored), [(false, 0), (false, 0), (false, 0)]);
    let mut db = Database::open_on(SimFile::from_bytes(stored), options()).unwrap();
    assert_eq!(db.seq(), 5);
    assert_eq!(sidecars(&db), [Some((2, 2)), None, None]);
    // A merge of these old-layout segments, with their tombstones, writes a segment of today's layout (ADR-0071:
    // "merges rewrite old segments with pairs"), which verifies and holds the live documents.
    check_merge_rewrites_with_pairs(&db);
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
    let stored = stored("emptied-skip-pairs.persia", || written.clone());
    assert_eq!(
        written, stored,
        "the commit path changed the database's bytes"
    );
    // Invariant 6: the removed S1 included, every segment the commits wrote carries the flag; S2 and S3 remain.
    assert_eq!(
        flags(&stored),
        [
            (true, INCOMPAT_SKIP_PAIRS),
            (true, INCOMPAT_SKIP_PAIRS),
            (true, INCOMPAT_SKIP_PAIRS)
        ]
    );
    check_emptied(stored);
}

#[test]
fn golden_database_dropping_an_emptied_segment_with_compressed_ids_still_opens() {
    // Kept as a file of the segment writer before ROADMAP 15.2.26 (zstd `BlobRefs` blocks): do not regenerate it.
    let stored = stored("emptied.persia", || {
        panic!("emptied.persia is kept as written before ROADMAP 15.2.26; restore it from git")
    });
    // What it is kept for, as for `blob-ref.persia`: zstd `BlobRefs` blocks. Before ROADMAP 15.2.33 too: no flag.
    assert_eq!(
        codecs(&stored, SectionKind::BlobRefs),
        [Codec::Zstd, Codec::Zstd]
    );
    assert_eq!(flags(&stored), [(false, 0), (false, 0), (false, 0)]);
    check_emptied(stored);
}

#[test]
fn golden_database_dropping_an_emptied_segment_with_loose_skip_entries_still_opens() {
    // Kept as a file of the segment writer before ROADMAP 15.2.33 (40-byte `Skip` entries, no flag; the byte-stable
    // file of ROADMAP 15.2.26): do not regenerate it.
    let stored = stored("emptied-raw-ids.persia", || {
        panic!(
            "emptied-raw-ids.persia is kept as written before ROADMAP 15.2.33; restore it from git"
        )
    });
    // What it is kept for: three segments without the flag, their ids uncompressed as 15.2.26 left them.
    assert_eq!(flags(&stored), [(false, 0), (false, 0), (false, 0)]);
    assert_eq!(
        codecs(&stored, SectionKind::BlobRefs),
        [Codec::None, Codec::None]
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
    check_merge_rewrites_with_pairs(&db);
}

/// A merge of the database's segments (SPEC §5.5), whatever their `Skip` layout, writes a segment of today's layout
/// (`skip_pairs` set, ADR-0071) that verifies and holds exactly the live documents: `photo-1` replaced and `note-2`
/// (its WAL delete is not a segment's tombstone, so the merge keeps it).
fn check_merge_rewrites_with_pairs(db: &Database<SimFile>) {
    let snapshot = db.snapshot();
    let files = snapshot.collection("files").unwrap();
    let sources: Vec<MergeSource<'_>> = files
        .segments()
        .iter()
        .zip(files.tombstones())
        .map(|(segment, tombstones)| MergeSource {
            segment,
            tombstones: tombstones.as_deref(),
        })
        .collect();
    let merged = merge(files.schema(), &AnalyzerRegistry::builtin(), &sources)
        .unwrap()
        .unwrap();
    let bytes = merged
        .write(0xfeed, 1_790_000_000_000_001, WriteOptions::default())
        .unwrap();
    let segment = Segment::open(ByteSource::new(bytes.into()), files.schema()).unwrap();
    assert!(segment.skip_pairs());
    assert_eq!(segment.incompat_flags(), INCOMPAT_SKIP_PAIRS);
    segment.verify().unwrap();
    assert_eq!(segment.doc_count(), 2);
    let (photo, _, late) = docs();
    let found = segment.document_by_id("photo-1").unwrap().unwrap().1;
    assert_eq!(found, replaced(&photo));
    assert_eq!(segment.document_by_id("note-2").unwrap().unwrap().1, late);
    assert!(segment.document_by_id("note-1").unwrap().is_none());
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
