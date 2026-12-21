//! Opening a database (ROADMAP 6.6.1, 6.6.2, 6.6.3, 6.6.5; SPEC §4.5.1, §8.2.1, §8.4, §8.6).
//!
//! Invariants:
//! 1. The open sequence is idempotent: opening read-write again and again without writing shows the same documents
//!    and `seq` and leaves the file's bytes as they were; a read-only open shows the same documents (6.6.1).
//! 2. One writer: a second read-write open of a file fails fast with `Locked` while the first is open, and succeeds
//!    once it is closed. A read-only open succeeds beside the writer, takes no lock, writes nothing (not even a torn
//!    tail's truncation), and keeps the snapshot it found while the writer commits (6.6.2).
//! 3. `verify` passes on a sound database, counting what it checked, reports a torn tail and stale frames (which a
//!    writer truncates too, so both agree), and fails as corruption on other corrupt bytes after `log_end` (6.6.3).
//! 4. A replayed backlog larger than a memtable's size threshold is flushed during the open, as writes would be, and
//!    shows exactly the documents of the model; the next open replays to the same state without committing again; a
//!    crash at any write of such an open, losing any unsynced part, reopens to the same documents (6.6.5).
//! 5. Replayed records stay needed until a flush covers them: a commit after the open that flushes nothing (a
//!    collection create) keeps `wal_start` before them, with or without flushes during the replay (6.6.5).
//! 6. A read-only open's `wal_end` is the end of the last WAL chunk it replayed: it moves with `replayed`, never with
//!    frames that are not WAL (the segment frames a commit writes before its Manifest), which `Container::end` counts,
//!    nor with the WAL after a Manifest committed during the scan. With no WAL to replay it is the committed
//!    `wal_start`. Under one `seq` it grows exactly when `replayed` does, across async and synced writes, batches,
//!    deletes, read-write reopens and commits that flush nothing. A torn or corrupt WAL tail yields the end of the
//!    last whole chunk before it, never past it; damage before `log_end` fails the open as corruption, never a panic.
//!
//! Seeds: fixed (`RngSeed::Fixed`), printed by proptest on failure.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    missing_docs
)] // Tests: inputs are fixed.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use persia_format::block::Compression;
use persia_format::frame::FrameKind;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CommitPolicy, Database, DatabaseError, DatabaseOptions, ManualClock, ReadOnlyDatabase,
    SegmentIds, Snapshot, Tail,
};
use persia_engine::document::{Document, Value};
use persia_engine::manifest::Location;
use persia_engine::memtable::FlushPolicy;
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::view::SearchView;
use persia_engine::wal::Durability;
use persia_storage::container::sim::{CrashLoss, SimFault, SimFile};
use persia_storage::container::{ContainerFile, Error as ContainerError, FrameRef, ReadOnlyReason};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[path = "support/chain.rs"]
mod chain;
use chain::chain;

type Docs = BTreeMap<String, BTreeMap<String, String>>;

fn schema(name: &str) -> CollectionSchema {
    SchemaBuilder::new(name)
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

fn doc(id: &str, text: &str) -> Document {
    let body = schema("x").field("body").unwrap().id();
    Document::new(id).with(body, Value::String(text.into()))
}

fn options(memtable_bytes: usize) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        policy: CommitPolicy {
            flush: FlushPolicy {
                memtable_bytes,
                ..FlushPolicy::default()
            },
            ..CommitPolicy::default()
        },
        ..DatabaseOptions::default()
    }
}

const BIG: usize = 64 << 20;

/// Every live document of every collection `snapshot` shows, by collection and id, with its body.
fn observed(snapshot: &Snapshot) -> Docs {
    let mut all = Docs::new();
    for (name, c) in snapshot.collections() {
        let memtable = c.memtable();
        let mut ids = BTreeSet::new();
        for docid in 0..memtable.doc_count() {
            if memtable.is_live(docid) {
                ids.insert(memtable.document(docid).unwrap().id().to_owned());
            }
        }
        for s in c.segments() {
            for docid in 0..s.doc_count() {
                ids.insert(s.id_of(docid).unwrap());
            }
        }
        let docs = all.entry(name.to_owned()).or_default();
        for id in ids {
            if let Some(d) = c.get(&id).unwrap() {
                let Some((_, Value::String(text))) = d.fields().next() else {
                    panic!("{id}: no body");
                };
                docs.insert(id, text.clone());
            }
        }
    }
    all
}

/// A database with committed segments in `a` and `b`, then a synced, uncommitted backlog of upserts, deletes and
/// fresh puts, mostly in `b`, that does not fit a memtable of a few KiB. Returns the file and the model.
fn backlog() -> (SimFile, Docs) {
    let file = SimFile::new();
    let mut model = Docs::new();
    let mut db = Database::create_on(file.clone(), [3; 16], options(BIG)).unwrap();
    for name in ["a", "b"] {
        db.create_collection(schema(name)).unwrap();
        model.insert(name.to_owned(), BTreeMap::new());
    }
    for i in 0..20 {
        put(
            &mut db,
            &mut model,
            "a",
            &format!("a{i}"),
            &format!("first alpha {i}"),
        );
        put(
            &mut db,
            &mut model,
            "b",
            &format!("b{i}"),
            &format!("first beta {i}"),
        );
    }
    db.commit().unwrap();
    // One record of `a` holds `wal_start` back for the whole backlog of `b`.
    put(&mut db, &mut model, "a", "a0", "held back");
    for i in 0..300 {
        let id = format!("b{}", i % 60);
        if i % 7 == 3 {
            db.delete("b", &id, Durability::Fsync).unwrap();
            model.get_mut("b").unwrap().remove(&id);
        } else {
            put(
                &mut db,
                &mut model,
                "b",
                &id,
                &format!("backlog beta {i} with a few more words"),
            );
        }
    }
    drop(db);
    (file.crash(CrashLoss::All), model)
}

#[test]
fn reopening_without_writes_changes_nothing() {
    let (file, model) = backlog();
    let bytes = file.bytes();
    let mut seq = None;
    for round in 0..3 {
        let db = Database::open_on(file.clone(), options(BIG)).unwrap();
        assert_eq!(observed(&db.snapshot()), model, "round {round}");
        assert_eq!(*seq.get_or_insert(db.seq()), db.seq(), "round {round}");
        drop(db);
        assert!(
            file.bytes() == bytes,
            "round {round}: the open changed the file"
        );
    }
    let reader = ReadOnlyDatabase::open_on(file.clone(), &AnalyzerRegistry::builtin()).unwrap();
    assert_eq!(observed(&reader.snapshot()), model);
    assert_eq!(Some(reader.seq()), seq);
    assert_eq!(reader.replayed(), 301);
}

/// Runs `hook` on the second `file_len`: after a read-only open has read the superblock slots and before it
/// samples the length the tail scan uses (SPEC §4.5.1).
struct OnSecondStat {
    file: SimFile,
    stats: AtomicU64,
    hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl std::fmt::Debug for OnSecondStat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnSecondStat")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl OnSecondStat {
    fn new(file: SimFile, hook: impl FnOnce() + Send + 'static) -> Self {
        Self {
            file,
            stats: AtomicU64::new(0),
            hook: Mutex::new(Some(Box::new(hook))),
        }
    }
}

impl ContainerFile for OnSecondStat {
    fn file_len(&self) -> io::Result<u64> {
        // The first stat sizes the header read. The second is the length the tail scan is bounded by, taken
        // after the slots were read (SPEC §4.5.1).
        if self.stats.fetch_add(1, Ordering::Relaxed) == 1
            && let Some(hook) = self.hook.lock().unwrap().take()
        {
            hook();
        }
        self.file.file_len()
    }
    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.file.read_exact_at(buf, offset)
    }
    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        self.file.write_all_at(buf, offset)
    }
    fn sync_data(&self) -> io::Result<()> {
        self.file.sync_data()
    }
    fn sync_all(&self) -> io::Result<()> {
        self.file.sync_all()
    }
    fn set_len(&self, len: u64) -> io::Result<()> {
        self.file.set_len(len)
    }
    fn try_lock(&self) -> io::Result<bool> {
        self.file.try_lock()
    }
}

/// A writer creates a collection and logs a put to it after the reader has read the superblock and before the
/// tail scan's length is taken (SPEC §8.4, §8.6). The open keeps the loaded snapshot: the older collection's
/// uncommitted put, not the new collection.
#[test]
fn a_read_only_open_stops_before_a_collection_created_during_its_scan() {
    let file = SimFile::new();
    let registry = AnalyzerRegistry::builtin();
    let mut db = Database::create_on(file.clone(), [3; 16], options(BIG)).unwrap();
    db.create_collection(schema("notes")).unwrap();
    db.put("notes", &doc("n1", "hello"), Durability::Fsync)
        .unwrap();
    let seq = db.seq();

    let racing = OnSecondStat::new(file.clone(), move || {
        db.create_collection(schema("extra")).unwrap();
        db.put("extra", &doc("e1", "during"), Durability::Fsync)
            .unwrap();
    });
    let reader = ReadOnlyDatabase::open_on(racing, &registry)
        .unwrap_or_else(|e| panic!("read-only open beside a creating writer: {}", chain(&e)));
    assert_eq!(reader.seq(), seq);
    assert_eq!(reader.replayed(), 1);
    assert_eq!(
        observed(&reader.snapshot()),
        Docs::from([(
            "notes".into(),
            BTreeMap::from([("n1".into(), "hello".into())])
        )])
    );
    // The scan did see the newer commit: its Manifest, then the put logged after it.
    let container = reader.container();
    let uncommitted = container.uncommitted_frames();
    let manifest = uncommitted
        .iter()
        .find(|f| f.kind == FrameKind::Manifest)
        .expect("the create's Manifest is in the scanned tail");
    assert!(
        uncommitted
            .iter()
            .any(|f| f.kind == FrameKind::WalChunk && f.offset >= manifest.end()),
        "the put logged after that Manifest was scanned: {uncommitted:?}"
    );
    // Invariant 6: `wal_end` is the end of the last chunk replayed, the one before that Manifest, not the end of the
    // last WAL chunk the scan saw (the next snapshot's).
    let replayed_chunk = container
        .frames()
        .iter()
        .rfind(|f| f.kind == FrameKind::WalChunk && f.offset < manifest.offset)
        .unwrap();
    assert_eq!(reader.wal_end(), replayed_chunk.end());
    assert!(reader.wal_end() <= manifest.offset);
    reader.verify().unwrap();

    // Opened again, against the superblock the create published: both collections.
    let later = ReadOnlyDatabase::open_on(file, &registry).unwrap();
    assert!(later.seq() > seq);
    let docs = observed(&later.snapshot());
    assert_eq!(docs["notes"]["n1"], "hello");
    assert_eq!(docs["extra"]["e1"], "during");
    later.verify().unwrap();
}

#[test]
fn one_writer_and_read_only_readers_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let registry = AnalyzerRegistry::builtin();
    let mut db = Database::create(&path, options(BIG)).unwrap();
    db.create_collection(schema("a")).unwrap();
    db.put("a", &doc("a1", "one"), Durability::Fsync).unwrap();

    assert!(matches!(
        Database::open(&path, options(BIG)),
        Err(DatabaseError::Container(ContainerError::Locked))
    ));
    let reader = ReadOnlyDatabase::open(&path, &registry).unwrap();
    let before = observed(&reader.snapshot());
    assert_eq!(before["a"].len(), 1);
    assert_eq!(reader.seq(), db.seq());
    // Several readers at once, none of them a writer.
    let second = ReadOnlyDatabase::open(&path, &registry).unwrap();
    assert_eq!(observed(&second.snapshot()), before);

    // The writer commits; the reader keeps what it found.
    db.put("a", &doc("a2", "two"), Durability::Fsync).unwrap();
    db.commit().unwrap();
    assert_eq!(observed(&reader.snapshot()), before);
    assert!(reader.seq() < db.seq());
    let later = ReadOnlyDatabase::open(&path, &registry).unwrap();
    assert_eq!(later.seq(), db.seq());
    assert_eq!(observed(&later.snapshot())["a"].len(), 2);

    drop(db);
    // The readers hold no lock: the next writer opens beside them.
    let db = Database::open(&path, options(BIG)).unwrap();
    assert_eq!(observed(&db.snapshot()), observed(&later.snapshot()));
}

#[test]
fn a_read_only_open_never_writes_and_verify_reports_the_tail() {
    let (file, model) = backlog();
    let registry = AnalyzerRegistry::builtin();
    // Zeros after the last frame: a torn tail, which a read-write open would truncate.
    let mut bytes = file.bytes();
    let end = bytes.len();
    bytes.resize(end + 4096, 0);
    let torn = SimFile::from_bytes(bytes.clone());
    let reader = ReadOnlyDatabase::open_on(torn.clone(), &registry).unwrap();
    assert_eq!(observed(&reader.snapshot()), model);
    let report = reader.verify().unwrap();
    assert_eq!(report.tail, Tail::Torn { offset: end as u64 });
    assert_eq!(report.collections, 2);
    assert_eq!(
        (report.segments, report.documents, report.deleted),
        (2, 40, 0)
    );
    assert_eq!(report.replayed, 301);
    // Every backlog put was synced as its own chunk, after the last commit.
    assert_eq!(report.uncommitted_frames, 301);
    drop(reader);
    assert_eq!(torn.mutations(), 0);
    assert_eq!(torn.bytes(), bytes);

    // Non-zero bytes after it: corruption, read up to by a read-only open, failed by `verify`.
    bytes[end + 100] = 0x5a;
    let corrupt = SimFile::from_bytes(bytes.clone());
    let reader = ReadOnlyDatabase::open_on(corrupt.clone(), &registry).unwrap();
    assert_eq!(observed(&reader.snapshot()), model);
    let error = reader.verify().unwrap_err();
    assert!(
        matches!(error, DatabaseError::CorruptTail { offset } if offset == end as u64),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption());
    assert_eq!(corrupt.mutations(), 0);
    assert_eq!(corrupt.bytes(), bytes);
}

#[test]
fn verify_counts_deletions_after_a_commit() {
    let (file, model) = backlog();
    let mut db = Database::open_on(file.clone(), options(BIG)).unwrap();
    db.commit().unwrap();
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &AnalyzerRegistry::builtin()).unwrap();
    let report = reader.verify().unwrap();
    assert_eq!((report.replayed, report.uncommitted_frames), (0, 0));
    assert_eq!(report.tail, Tail::Clean);
    // The base segments lost every id the backlog touched (one lost all and was removed, ROADMAP 6.4.6); the new ones
    // hold the backlog's live documents.
    assert_eq!(report.segments, 3);
    let live: usize = model.values().map(BTreeMap::len).sum();
    assert_eq!(report.documents - report.deleted, live as u64);
}

#[test]
fn a_read_write_open_of_a_read_only_container_is_refused() {
    let (file, _) = backlog();
    let container = persia_storage::container::Container::open_on(
        file,
        persia_storage::container::Mode::ReadOnly,
    )
    .unwrap();
    assert!(matches!(
        Database::open_container(container, options(BIG)),
        Err(DatabaseError::Container(ContainerError::ReadOnly {
            reason: ReadOnlyReason::OpenedReadOnly
        }))
    ));
}

#[test]
fn a_backlog_past_the_size_threshold_is_flushed_during_replay() {
    let (file, model) = backlog();
    let base = Database::open_on(file.clone(), options(BIG)).unwrap().seq();
    let small = 16 << 10;

    let db = Database::open_on(file.clone(), options(small)).unwrap();
    assert_eq!(observed(&db.snapshot()), model);
    let commits = db.seq() - base;
    assert!(commits >= 2, "{commits} commits during replay");
    assert!(db.manifest().wal_start() > 0);
    // Replay holds `wal_start` at its chunk, so segments it flushed lie after it; they count as live there, and
    // `space_usage` still accounts every byte (ROADMAP 6.5.10).
    let wal_start = db.container().superblock().wal_start;
    let after: Vec<_> = db
        .manifest()
        .collections()
        .flat_map(persia_engine::manifest::CollectionEntry::segments)
        .filter(|s| matches!(s.location, Location::Frame { offset, .. } if offset >= wal_start))
        .collect();
    assert!(
        !after.is_empty(),
        "no replay-flushed segment after wal_start {wal_start}"
    );
    let usage = db.space_usage().unwrap();
    assert_eq!(usage.live + usage.dead(), usage.total);
    assert!(usage.live >= usage.total - wal_start);
    drop(db);

    // Losing nothing or every unsynced write: the next open replays from the last flush and does not commit again.
    for loss in [CrashLoss::All, CrashLoss::Nothing] {
        let again = file.crash(loss);
        let db = Database::open_on(again.clone(), options(small)).unwrap();
        assert_eq!(observed(&db.snapshot()), model, "{loss:?}");
        assert_eq!(db.seq(), base + commits, "{loss:?}");
        let reader = ReadOnlyDatabase::open_on(again, &AnalyzerRegistry::builtin()).unwrap();
        assert_eq!(observed(&reader.snapshot()), model, "{loss:?}");
        reader.verify().unwrap();
    }
}

#[test]
fn a_crash_while_replay_flushes_reopens_to_the_same_documents() {
    let (file, model) = backlog();
    let bytes = file.bytes();
    let small = 16 << 10;
    let total = {
        let file = SimFile::from_bytes(bytes.clone());
        let start = file.mutations();
        Database::open_on(file.clone(), options(small)).unwrap();
        file.mutations() - start
    };
    assert!(total > 10, "{total} mutating calls");
    for point in 0..total {
        for apply_first in [false, true] {
            let file = SimFile::from_bytes(bytes.clone());
            let at = file.mutations() + point;
            file.set_fault(Some(if apply_first {
                SimFault::ApplyThenFail(at)
            } else {
                SimFault::FailAt(at)
            }));
            assert!(
                Database::open_on(file.clone(), options(small)).is_err(),
                "call {point}: the fault did not fail the open"
            );
            // Out-of-order sector loss (`CrashLoss::Seeded`) is the container's quarantine path, tested in
            // `database_crash.rs`.
            for loss in [CrashLoss::All, CrashLoss::Nothing] {
                let ctx = format!("call {point}, apply first {apply_first}, {loss:?}");
                let crashed = file.crash(loss);
                let db = Database::open_on(crashed.clone(), options(small))
                    .unwrap_or_else(|e| panic!("{ctx}: {}", chain(&e)));
                assert_eq!(observed(&db.snapshot()), model, "{ctx}");
                drop(db);
                let db = Database::open_on(crashed.crash(CrashLoss::All), options(BIG))
                    .unwrap_or_else(|e| panic!("{ctx}: second reopen: {}", chain(&e)));
                assert_eq!(observed(&db.snapshot()), model, "{ctx}: second reopen");
            }
        }
    }
}

#[test]
fn replayed_records_hold_wal_start_until_a_flush() {
    let (file, model) = backlog();
    for memtable_bytes in [BIG, 16 << 10] {
        let crashed = file.crash(CrashLoss::All);
        let mut db = Database::open_on(crashed.clone(), options(memtable_bytes)).unwrap();
        // A commit that flushes nothing must keep the replayed records needed.
        db.create_collection(schema("c")).unwrap();
        drop(db);
        let db = Database::open_on(crashed.crash(CrashLoss::All), options(BIG)).unwrap();
        let mut expected = model.clone();
        expected.insert("c".to_owned(), BTreeMap::new());
        assert_eq!(observed(&db.snapshot()), expected, "{memtable_bytes}");
    }
}

fn put(db: &mut Database<SimFile>, model: &mut Docs, c: &str, id: &str, text: &str) {
    db.put(c, &doc(id, text), Durability::Fsync).unwrap();
    model
        .get_mut(c)
        .unwrap()
        .insert(id.to_owned(), text.to_owned());
}

#[test]
fn verify_agrees_with_a_writer_on_a_stale_tail() {
    let (file, model) = backlog();
    let registry = AnalyzerRegistry::builtin();
    // A copy of an earlier frame after the last one: valid, but with a lower `frame_seq` (ADR-0013), as a crash
    // that loses a truncation can leave. A writer truncates it like a torn tail.
    let mut bytes = file.bytes();
    let end = bytes.len();
    let stale = {
        let reader = ReadOnlyDatabase::open_on(file.clone(), &registry).unwrap();
        reader.container().uncommitted_frames()[0]
    };
    let (from, len) = (
        usize::try_from(stale.offset).unwrap(),
        usize::try_from(stale.len).unwrap(),
    );
    let copy = bytes[from..from + len].to_vec();
    bytes.extend_from_slice(&copy);

    let reader = ReadOnlyDatabase::open_on(SimFile::from_bytes(bytes.clone()), &registry).unwrap();
    assert!(reader.container().recovery().stale_tail);
    assert_eq!(observed(&reader.snapshot()), model);
    let report = reader.verify().unwrap();
    assert_eq!(report.tail, Tail::Stale { offset: end as u64 });

    let written = SimFile::from_bytes(bytes);
    let db = Database::open_on(written.clone(), options(BIG)).unwrap();
    assert_eq!(observed(&db.snapshot()), model);
    drop(db);
    let report = ReadOnlyDatabase::open_on(written, &registry)
        .unwrap()
        .verify()
        .unwrap();
    assert_eq!(report.tail, Tail::Clean);
}

/// `open_container` accepts a read-write container. One whose open already quarantined a garbage tail and
/// truncated it no longer holds those bytes, so `verify` reports a clean end (ADR-0014).
#[test]
fn verify_reports_clean_after_a_read_write_open_quarantined_the_tail() {
    use persia_format::frame::ScanEnd;
    use persia_storage::container::{Container, Mode};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let registry = AnalyzerRegistry::builtin();
    let mut db = Database::create(&path, options(BIG)).unwrap();
    db.create_collection(schema("notes")).unwrap();
    db.put("notes", &doc("n1", "hello"), Durability::Fsync)
        .unwrap();
    drop(db);

    let mut raw = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let end = raw.metadata().unwrap().len();
    io::Write::write_all(&mut raw, &[0x5a; 64]).unwrap();
    raw.sync_all().unwrap();
    drop(raw);

    let container = Container::open(&path, Mode::ReadWrite).unwrap();
    assert!(
        matches!(container.recovery().scan_end, ScanEnd::Corrupt { offset, .. } if offset == end),
        "{:?}",
        container.recovery()
    );
    assert!(container.recovery().quarantined.is_some());
    assert!(container.recovery().truncated_from.is_some());
    assert!(!container.recovery().stale_tail);

    let reader = ReadOnlyDatabase::open_container(container, &registry).unwrap();
    let report = reader.verify().unwrap();
    assert_eq!(report.tail, Tail::Clean);
    assert_eq!(observed(&reader.snapshot())["notes"]["n1"], "hello");
}

/// Invariant 6: `wal_end` moves with the replayed records only. A refresh compares two opens of one `seq` by it
/// (`persia`'s `ReadOnlyBlobDatabase::refresh`), so a commit in progress must not look like another WAL.
#[test]
fn wal_end_moves_with_the_replayed_records_only() {
    use persia_storage::container::{Container, Mode};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let registry = AnalyzerRegistry::builtin();
    let mut db = Database::create(&path, options(BIG)).unwrap();
    db.create_collection(schema("a")).unwrap();
    let empty = ReadOnlyDatabase::open(&path, &registry).unwrap();
    assert_eq!(empty.replayed(), 0);
    assert_eq!(empty.wal_end(), empty.container().superblock().wal_start);

    db.put("a", &doc("a1", "one"), Durability::Fsync).unwrap();
    db.put("a", &doc("a2", "two"), Durability::Fsync).unwrap();
    drop(db);
    let reader = ReadOnlyDatabase::open(&path, &registry).unwrap();
    assert_eq!((reader.seq(), reader.replayed()), (empty.seq(), 2));
    let container = reader.container();
    let last = container
        .frames()
        .iter()
        .rfind(|f| f.kind == FrameKind::WalChunk)
        .unwrap();
    assert_eq!(reader.wal_end(), last.end());
    assert!(reader.wal_end() > empty.wal_end());

    // A segment frame after them, not committed: what a commit in progress leaves before its Manifest.
    let mut container = Container::open(&path, Mode::ReadWrite).unwrap();
    container
        .append(
            FrameKind::Segment,
            b"a commit in progress",
            Compression::None,
        )
        .unwrap();
    container.sync().unwrap();
    drop(container);
    let later = ReadOnlyDatabase::open(&path, &registry).unwrap();
    assert_eq!(
        (later.seq(), later.replayed()),
        (reader.seq(), reader.replayed())
    );
    assert!(later.container().end() > reader.container().end());
    assert_eq!(later.wal_end(), reader.wal_end());
}

/// The `WalChunk` frames `reader`'s container holds, from `wal_start` on.
fn wal_frames<F: ContainerFile + Sync + 'static>(reader: &ReadOnlyDatabase<F>) -> Vec<FrameRef> {
    reader
        .container()
        .frames()
        .iter()
        .filter(|f| f.kind == FrameKind::WalChunk)
        .copied()
        .collect()
}

/// Invariant 6: with no WAL to replay, `wal_end` is the committed `wal_start`: on a created database, and after a
/// commit that flushed the WAL and moved `wal_start` past it. The WAL after that commit counts from the new
/// `wal_start`; a commit that flushes nothing keeps `wal_start` and the replayed WAL before its Manifest.
#[test]
fn wal_end_is_wal_start_without_a_wal_and_counts_from_it() {
    let registry = AnalyzerRegistry::builtin();
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [3; 16], options(BIG)).unwrap();
    let open = || ReadOnlyDatabase::open_on(file.clone(), &registry).unwrap();
    let created = open();
    assert_eq!(created.replayed(), 0);
    assert_eq!(wal_frames(&created), []);
    assert_eq!(
        created.wal_end(),
        created.container().superblock().wal_start
    );

    db.create_collection(schema("a")).unwrap();
    for i in 0..3 {
        db.put("a", &doc(&format!("a{i}"), "before"), Durability::Fsync)
            .unwrap();
    }
    let logged = open();
    assert_eq!(logged.replayed(), 3);
    assert_eq!(logged.wal_end(), wal_frames(&logged).last().unwrap().end());

    // A commit that flushes them: nothing left to replay, and `wal_end` is the new `wal_start`, past the old WAL.
    db.commit().unwrap();
    let flushed = open();
    let wal_start = flushed.container().superblock().wal_start;
    assert!(flushed.seq() > logged.seq());
    assert_eq!(flushed.replayed(), 0);
    assert_eq!(wal_frames(&flushed), []);
    assert_eq!(flushed.wal_end(), wal_start);
    assert!(wal_start > logged.wal_end());

    // The WAL after it: only its chunk counts.
    db.put("a", &doc("a3", "after"), Durability::Fsync).unwrap();
    let after = open();
    assert_eq!((after.seq(), after.replayed()), (flushed.seq(), 1));
    let chunks = wal_frames(&after);
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].offset >= wal_start);
    assert_eq!(after.wal_end(), chunks[0].end());

    // A commit that flushes nothing moves `wal_start` only up to that record's chunk, the first still needed (invariant
    // 5): the next `seq` replays it and its WAL ends where it did, before the commit's Manifest.
    db.create_collection(schema("b")).unwrap();
    let kept = open();
    let sb = *kept.container().superblock();
    assert!(kept.seq() > after.seq());
    assert_eq!(sb.wal_start, chunks[0].offset);
    assert_eq!((kept.replayed(), kept.wal_end()), (1, after.wal_end()));
    assert!(kept.wal_end() < sb.log_end && sb.log_end <= kept.container().end());
}

/// A database whose WAL lies on both sides of `log_end`: puts of `a`, then a commit that flushes nothing (a
/// collection create), then more puts; one synced put per chunk. Returns its bytes and the ids in log order.
fn wal_across_log_end() -> (Vec<u8>, Vec<String>) {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [3; 16], options(BIG)).unwrap();
    db.create_collection(schema("a")).unwrap();
    let mut ids = Vec::new();
    for i in 0..5 {
        if i == 2 {
            db.create_collection(schema("b")).unwrap();
        }
        let id = format!("a{i}");
        db.put("a", &doc(&id, &format!("wal {id}")), Durability::Fsync)
            .unwrap();
        ids.push(id);
    }
    drop(db);
    (file.bytes(), ids)
}

/// What a read-only open shows after replaying the first `k` of `ids` (from [`wal_across_log_end`]).
fn replayed_prefix(ids: &[String], k: usize) -> Docs {
    let a = ids[..k]
        .iter()
        .map(|id| (id.clone(), format!("wal {id}")))
        .collect();
    Docs::from([("a".to_owned(), a), ("b".to_owned(), BTreeMap::new())])
}

/// The reader of `bytes`, its WAL chunks, and how many of them lie before `log_end`, for a clean file.
fn clean_wal(bytes: &[u8], ids: &[String]) -> (ReadOnlyDatabase<SimFile>, Vec<FrameRef>, usize) {
    let clean = ReadOnlyDatabase::open_on(
        SimFile::from_bytes(bytes.to_vec()),
        &AnalyzerRegistry::builtin(),
    )
    .unwrap();
    let chunks = wal_frames(&clean);
    assert_eq!(chunks.len(), ids.len(), "one chunk per put");
    assert_eq!(clean.replayed(), ids.len() as u64);
    assert_eq!(clean.wal_end(), chunks.last().unwrap().end());
    let log_end = clean.container().superblock().log_end;
    let committed = chunks.iter().filter(|c| c.end() <= log_end).count();
    assert!(
        committed > 0 && committed < chunks.len(),
        "chunks on both sides of log_end {log_end}: {chunks:?}"
    );
    (clean, chunks, committed)
}

/// Invariant 6: a WAL tail torn at any byte from `log_end` on (cut short, or zeros from there) is read up to the last
/// whole chunk: `replayed` counts the whole chunks and `wal_end` is the end of the last of them, never past the
/// first damaged byte. Zeros over a frame's padding, already zero, damage nothing.
#[test]
fn a_torn_wal_tail_ends_wal_end_at_the_last_whole_chunk() {
    let registry = AnalyzerRegistry::builtin();
    let (bytes, ids) = wal_across_log_end();
    let (clean, chunks, committed) = clean_wal(&bytes, &ids);
    let log_end = clean.container().superblock().log_end;
    let end_of = |k: usize| chunks[k - 1].end();
    for len in log_end..=bytes.len() as u64 {
        let cut = usize::try_from(len).unwrap();
        for zeroed in [false, true] {
            let ctx = format!("torn at {len}, zeroed {zeroed}");
            let mut torn = bytes.clone();
            // The first byte the tear changed.
            let damage = if zeroed {
                torn[cut..].fill(0);
                bytes[cut..]
                    .iter()
                    .position(|&b| b != 0)
                    .map_or(bytes.len() as u64, |i| len + i as u64)
            } else {
                torn.truncate(cut);
                len
            };
            let whole = chunks.iter().filter(|c| c.end() <= damage).count();
            assert!(whole >= committed, "{ctx}");
            let reader = ReadOnlyDatabase::open_on(SimFile::from_bytes(torn), &registry)
                .unwrap_or_else(|e| panic!("{ctx}: {}", chain(&e)));
            assert_eq!(
                (reader.seq(), reader.replayed(), reader.wal_end()),
                (clean.seq(), whole as u64, end_of(whole)),
                "{ctx}"
            );
            assert!(reader.wal_end() <= damage, "{ctx}");
            assert_eq!(
                observed(&reader.snapshot()),
                replayed_prefix(&ids, whole),
                "{ctx}"
            );
        }
    }
}

/// Invariant 6: every single-bit flip from `wal_start` to the end either fails the open as corruption or is read
/// as a torn tail at the damaged chunk: never a panic, never a `wal_end` past the replayed records, never a dropped
/// record from before `log_end` (those are committed: damage there fails the open).
#[test]
fn a_flipped_bit_in_the_wal_fails_as_corruption_or_ends_before_the_damaged_chunk() {
    let registry = AnalyzerRegistry::builtin();
    let (bytes, ids) = wal_across_log_end();
    let (clean, chunks, committed) = clean_wal(&bytes, &ids);
    let sb = *clean.container().superblock();
    let end_of = |k: usize| {
        if k == 0 {
            sb.wal_start
        } else {
            chunks[k - 1].end()
        }
    };
    let (mut failed, mut torn) = (0, 0);
    for offset in sb.wal_start..bytes.len() as u64 {
        let at = usize::try_from(offset).unwrap();
        // The chunk the flipped byte is in, if any.
        let hit = chunks
            .iter()
            .position(|c| c.offset <= offset && offset < c.end());
        for bit in 0..8 {
            let ctx = format!("bit {bit} of byte {offset} (chunk {hit:?})");
            let mut flipped = bytes.clone();
            flipped[at] ^= 1 << bit;
            match ReadOnlyDatabase::open_on(SimFile::from_bytes(flipped), &registry) {
                Err(e) => {
                    assert!(e.is_corruption(), "{ctx}: {e:?}");
                    failed += 1;
                }
                Ok(reader) => {
                    let k = usize::try_from(reader.replayed()).unwrap();
                    assert!(
                        offset >= sb.log_end,
                        "{ctx}: damage before log_end was read"
                    );
                    assert!(k >= committed, "{ctx}: a committed record was dropped");
                    assert_eq!(hit, Some(k), "{ctx}: not cut at the damaged chunk");
                    assert_eq!(reader.wal_end(), end_of(k), "{ctx}");
                    assert!(reader.wal_end() <= offset, "{ctx}");
                    assert_eq!(reader.seq(), clean.seq(), "{ctx}");
                    assert_eq!(
                        observed(&reader.snapshot()),
                        replayed_prefix(&ids, k),
                        "{ctx}"
                    );
                    torn += 1;
                }
            }
        }
    }
    assert!(failed > 0 && torn > 0, "{failed} failed, {torn} torn");
}

/// One step of a writer under [`wal_end_grows_exactly_with_replayed_under_one_seq`].
#[derive(Debug, Clone)]
enum WalStep {
    /// A put of `d{id}` with a body of `words` words, synced or async.
    Put { id: u8, words: usize, sync: bool },
    /// A delete of `d{id}`, which is logged whether or not the id exists.
    Delete { id: u8, sync: bool },
    /// A batch of puts, one sync for all of them.
    Batch { ids: Vec<u8>, sync: bool },
    /// A collection create: a commit that flushes nothing, so `wal_start` stays.
    CreateCollection,
    /// A commit, which flushes every memtable.
    Commit,
    /// The writer closes and opens read-write again: replay commits nothing.
    Reopen,
}

fn wal_step() -> impl Strategy<Value = WalStep> {
    let durability = any::<bool>();
    prop_oneof![
        6 => (0u8..8, 0usize..40, durability)
            .prop_map(|(id, words, sync)| WalStep::Put { id, words, sync }),
        2 => (0u8..8, durability).prop_map(|(id, sync)| WalStep::Delete { id, sync }),
        2 => (prop::collection::vec(0u8..8, 2..5), durability)
            .prop_map(|(ids, sync)| WalStep::Batch { ids, sync }),
        1 => Just(WalStep::CreateCollection),
        1 => Just(WalStep::Commit),
        1 => Just(WalStep::Reopen),
    ]
}

fn wal_cases() -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(feature = "slow") { 512 } else { 48 })
}

proptest! {
    #![proptest_config(Config {
        cases: wal_cases(),
        rng_seed: RngSeed::Fixed(0x6_6_e),
        failure_persistence: None,
        ..Config::default()
    })]

    /// Invariant 6: after every step a read-only open replays exactly the records logged since the last flushing
    /// commit, its `wal_end` is the end of the last WAL chunk (or `wal_start`), and under one `seq` `replayed` and
    /// `wal_end` move together: both grow, or neither does (what `ReadOnlyBlobDatabase::refresh` relies on).
    #[test]
    fn wal_end_grows_exactly_with_replayed_under_one_seq(
        steps in prop::collection::vec(wal_step(), 1..24),
    ) {
        use std::cmp::Ordering::{Equal, Greater};
        let registry = AnalyzerRegistry::builtin();
        let file = SimFile::new();
        let mut db = Database::create_on(file.clone(), [3; 16], options(BIG)).unwrap();
        db.create_collection(schema("a")).unwrap();
        let durability = |sync| if sync { Durability::Fsync } else { Durability::Async };
        let body = |words: usize| "word ".repeat(words);
        let mut logged = 0u64;
        let mut collections = 0;
        let mut previous: Option<(u64, u64, u64)> = None;
        for (i, step) in steps.iter().enumerate() {
            match step {
                WalStep::Put { id, words, sync } => {
                    db.put("a", &doc(&format!("d{id}"), &body(*words)), durability(*sync)).unwrap();
                    logged += 1;
                }
                WalStep::Delete { id, sync } => {
                    db.delete("a", &format!("d{id}"), durability(*sync)).unwrap();
                    logged += 1;
                }
                WalStep::Batch { ids, sync } => {
                    let docs: Vec<_> = ids.iter().map(|id| doc(&format!("d{id}"), "batched")).collect();
                    db.put_batch("a", &docs, durability(*sync)).unwrap();
                    logged += ids.len() as u64;
                }
                WalStep::CreateCollection => {
                    collections += 1;
                    db.create_collection(schema(&format!("c{collections}"))).unwrap();
                }
                WalStep::Commit => {
                    db.commit().unwrap();
                    logged = 0;
                }
                WalStep::Reopen => {
                    drop(db);
                    db = Database::open_on(file.clone(), options(BIG)).unwrap();
                }
            }
            let reader = ReadOnlyDatabase::open_on(file.clone(), &registry).unwrap();
            let sb = *reader.container().superblock();
            let (seq, replayed, end) = (reader.seq(), reader.replayed(), reader.wal_end());
            prop_assert_eq!(replayed, logged, "step {}: {:?}", i, step);
            prop_assert_eq!(
                end,
                wal_frames(&reader).last().map_or(sb.wal_start, FrameRef::end),
                "step {}: {:?}", i, step
            );
            prop_assert!(sb.wal_start <= end && end <= reader.container().end(), "step {}", i);
            if let Some((p_seq, p_replayed, p_end)) = previous {
                prop_assert!(seq >= p_seq, "step {}: seq {} after {}", i, seq, p_seq);
                if seq == p_seq {
                    let order = (replayed.cmp(&p_replayed), end.cmp(&p_end));
                    prop_assert!(
                        matches!(order, (Greater, Greater) | (Equal, Equal)),
                        "step {} {:?} at seq {}: replayed {} -> {}, wal_end {} -> {}",
                        i, step, seq, p_replayed, replayed, p_end, end
                    );
                }
            }
            previous = Some((seq, replayed, end));
        }
    }
}
