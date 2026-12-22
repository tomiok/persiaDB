//! Replay at open, against a model (ROADMAP 6.6.1, 6.6.2, 6.6.3, 6.6.5; SPEC §4.4, §8.2.1, §8.3, §8.6, ADR-0033).
//!
//! Invariants:
//! 1. Flushes during replay (6.6.5): a synced, uncommitted backlog of puts, upserts, deletes and batches over three
//!    collections, written with any WAL chunk size (so `Buffered` operations and batches share multi-record chunks
//!    and a replay flush lands in the middle of a chunk), reopens with a small memtable threshold to exactly the
//!    documents of a `BTreeMap` model, losing every unsynced write or none. A second open with another threshold
//!    shows the same documents, and so does one after a commit that flushes nothing (replayed records still hold
//!    `wal_start` back). Every stage passes `ReadOnlyDatabase::verify`, and no id is live in two segments (§8.3).
//! 2. A flush in the middle of a multi-record chunk keeps `wal_start` at that chunk: the next open replays the rest
//!    of it (SPEC §8.6 "its `wal_start` is at most the start of the chunk being replayed").
//! 3. Read-only replay equals read-write replay (6.6.2): on the same crashed bytes (frames after `log_end` included,
//!    with mixed `Buffered`/`Async`/`Fsync` operations and commits, a torn tail, or the file cut at any offset after
//!    `log_end`), a read-only open, a read-write open that does not flush and one that flushes show the same
//!    documents, and that is the model's state after a prefix of the operations holding every acknowledged one.
//! 4. `verify` fails as corruption (6.6.3): on a segment whose damage `Segment::open` misses but `Segment::verify`
//!    finds, behind a valid frame CRC (`OpenSegment`), and on an id live in two committed segments (`LiveTwice`);
//!    the same container with the second copy gone passes.
//! 5. An FST damaged behind valid CRCs (its own and the frame's) opens, read-write and read-only, and is a corruption
//!    at the first query that reads it and every one after (ROADMAP 15.2.13, ADR-0072): a term search for a
//!    `TermDict`, an id lookup for the `IdMap`; what does not read it still works, and `verify` reports it.
//! 6. to 8. Segment frames read by ranges (ROADMAP 15.2.43, ADR-0073): see the sections at the end.
//!
//! Seeds: `PROPTEST_RNG_SEED` (default fixed below) and `PROPTEST_CASES`; a failure prints the seed it ran with.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::needless_pass_by_value,
    missing_docs
)] // Tests: inputs are generated or fixed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CommitPolicy, Database, DatabaseError, DatabaseOptions, ManualClock, ReadOnlyDatabase,
    SearchRequest, SegmentIds, Snapshot, Tail,
};
use persia_engine::document::{Document, Value};
use persia_engine::manifest::{CollectionDiff, Location, Manifest, ManifestDiff, SegmentEntry};
use persia_engine::memtable::FlushPolicy;
use persia_engine::query::{DefaultFields, QueryCompiler, QueryLimits};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::{Pruning, RequestError, SearchError, SearchPlan};
use persia_engine::segment::{ReadError, SectionKind, Segment, SegmentCorruption};
use persia_engine::view::SearchView;
use persia_engine::wal::Durability;
use persia_format::ByteSource;
use persia_format::block::Compression;
use persia_format::checksum::crc32c;
use persia_format::frame::FrameKind;
use persia_storage::container::sim::{CrashLoss, SimFile};
use persia_storage::container::{Commit, Container};
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseError, TestRunner};

#[path = "support/chain.rs"]
mod chain;
use chain::chain;

const COLLECTIONS: [&str; 3] = ["a", "b", "c"];
const WORDS: [&str; 6] = ["alpha", "beta", "gamma", "delta", "common", "omega"];
const IDS: u8 = 12;
const BIG: usize = 1 << 30;

/// The fixed proptest seed; `PROPTEST_RNG_SEED` overrides it.
const PROPTEST_SEED: u64 = 0x0DB6_6005_0001;

/// Documents by collection and id, with their body.
type Docs = BTreeMap<String, BTreeMap<String, String>>;

/// Runs `test` on `cases` values of `strategy` (or `PROPTEST_CASES`) with a fixed seed, persisting failures next to
/// this file, and panics with the seed and the minimal failing input.
fn check<S>(
    name: &'static str,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S: Strategy,
    S::Value: Debug,
{
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(PROPTEST_SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(cases);
    let config = ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        source_file: Some(file!()),
        test_name: Some(name),
        ..ProptestConfig::default()
    };
    let mut runner = TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

fn cases(normal: u32, slow: u32) -> u32 {
    if cfg!(feature = "slow") { slow } else { normal }
}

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

fn options(memtable_bytes: usize, wal_chunk_target: usize) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        // The same seed on every open: the ids drawn collide with committed ones, which the database must skip.
        segment_ids: SegmentIds::seeded(3),
        policy: CommitPolicy {
            flush: FlushPolicy {
                memtable_bytes,
                ..FlushPolicy::default()
            },
            ..CommitPolicy::default()
        },
        wal_chunk_target,
        ..DatabaseOptions::default()
    }
}

fn registry() -> AnalyzerRegistry {
    AnalyzerRegistry::builtin()
}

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

/// SPEC §8.3: no id is live in two segments of a collection.
fn one_live_copy(snapshot: &Snapshot) -> Result<(), TestCaseError> {
    for (name, c) in snapshot.collections() {
        let mut seen = BTreeSet::new();
        for view in c.segment_views() {
            for docid in 0..view.doc_count() {
                if view.is_live(docid) {
                    let id = view.segment().id_of(docid).unwrap();
                    prop_assert!(seen.insert(id.clone()), "{}: {} is live twice", name, id);
                }
            }
        }
    }
    Ok(())
}

fn empty_docs() -> Docs {
    COLLECTIONS
        .iter()
        .map(|c| ((*c).to_owned(), BTreeMap::new()))
        .collect()
}

/// A new database on `file` with every collection committed.
fn create(file: &SimFile, wal_chunk_target: usize) -> Database<SimFile> {
    let mut db =
        Database::create_on(file.clone(), [0x66; 16], options(BIG, wal_chunk_target)).unwrap();
    for c in COLLECTIONS {
        db.create_collection(schema(c)).unwrap();
    }
    db
}

// ---- Operations ----

#[derive(Debug, Clone)]
enum Op {
    Put {
        c: usize,
        id: u8,
        text: Text,
        durability: Durability,
    },
    Delete {
        c: usize,
        id: u8,
        durability: Durability,
    },
    /// `put_batch`: every document but the last is logged `Buffered`, so the batch shares chunks.
    Batch {
        c: usize,
        docs: Vec<(u8, Text)>,
        durability: Durability,
    },
    Commit,
}

/// A body: some words and a filler of `pad` repetitions, so memtables grow at different rates.
#[derive(Debug, Clone)]
struct Text {
    words: Vec<u8>,
    pad: u8,
}

impl Text {
    fn render(&self, version: usize) -> String {
        let mut out: Vec<String> = self
            .words
            .iter()
            .map(|&w| WORDS[w as usize].to_owned())
            .collect();
        for i in 0..self.pad {
            out.push(format!("filler{i}"));
        }
        out.push(format!("v{version}"));
        out.join(" ")
    }
}

fn text() -> impl Strategy<Value = Text> {
    (prop::collection::vec(0..WORDS.len() as u8, 1..6), 0..24u8)
        .prop_map(|(words, pad)| Text { words, pad })
}

fn durability(buffered_heavy: bool) -> BoxedStrategy<Durability> {
    if buffered_heavy {
        prop_oneof![
            3 => Just(Durability::Buffered),
            1 => Just(Durability::Async),
            2 => Just(Durability::Fsync),
        ]
        .boxed()
    } else {
        prop_oneof![
            2 => Just(Durability::Buffered),
            2 => Just(Durability::Async),
            1 => Just(Durability::Fsync),
        ]
        .boxed()
    }
}

/// Operations; `commits` allows `Commit` (rarely, so most of the sequence stays a backlog).
fn ops(len: std::ops::Range<usize>, commits: bool, buffered_heavy: bool) -> BoxedStrategy<Vec<Op>> {
    let c = 0..COLLECTIONS.len();
    let op = prop_oneof![
        6 => (c.clone(), 0..IDS, text(), durability(buffered_heavy))
            .prop_map(|(c, id, text, durability)| Op::Put { c, id, text, durability }),
        2 => (c.clone(), 0..IDS, durability(buffered_heavy))
            .prop_map(|(c, id, durability)| Op::Delete { c, id, durability }),
        2 => (c, prop::collection::vec((0..IDS, text()), 1..24), durability(buffered_heavy))
            .prop_map(|(c, docs, durability)| Op::Batch { c, docs, durability }),
        u32::from(commits) => Just(Op::Commit),
    ];
    prop::collection::vec(op, len).boxed()
}

fn chunk_target() -> impl Strategy<Value = usize> {
    // Tiny chunks rotate inside batches; the default holds a whole backlog in a few chunks.
    prop_oneof![Just(200usize), Just(2048), Just(16 << 10), Just(1 << 20)]
}

/// The model after every logged record (index `i` = after `i` records), and per record whether it was
/// acknowledged synced (`Fsync`, or a commit after it) or written out (`Async`), as the floor a crash may not go
/// below.
struct Run {
    states: Vec<Docs>,
    /// Records acknowledged on disk (`Fsync`, commit): a crash losing every unsynced write keeps at least these.
    synced: usize,
    /// Records acknowledged written (`Async` or more): a process crash keeps at least these.
    written: usize,
}

/// Applies `ops` to `db` and the model, recording the model after each record.
fn write(db: &mut Database<SimFile>, ops: &[Op]) -> Run {
    let mut model = empty_docs();
    let mut run = Run {
        states: vec![model.clone()],
        synced: 0,
        written: 0,
    };
    let mut version = 0usize;
    let ack = |run: &mut Run, d: Durability| {
        let n = run.states.len() - 1;
        match d {
            Durability::Buffered => {}
            Durability::Async => run.written = n,
            Durability::Fsync => {
                run.written = n;
                run.synced = n;
            }
        }
    };
    for op in ops {
        match op {
            Op::Put {
                c,
                id,
                text,
                durability,
            } => {
                let (name, id) = (COLLECTIONS[*c], format!("d{id}"));
                version += 1;
                let body = text.render(version);
                db.put(name, &doc(&id, &body), *durability).unwrap();
                model.get_mut(name).unwrap().insert(id, body);
                run.states.push(model.clone());
                ack(&mut run, *durability);
            }
            Op::Delete { c, id, durability } => {
                let (name, id) = (COLLECTIONS[*c], format!("d{id}"));
                db.delete(name, &id, *durability).unwrap();
                model.get_mut(name).unwrap().remove(&id);
                run.states.push(model.clone());
                ack(&mut run, *durability);
            }
            Op::Batch {
                c,
                docs,
                durability,
            } => {
                let name = COLLECTIONS[*c];
                let docs: Vec<(String, String)> = docs
                    .iter()
                    .map(|(id, text)| {
                        version += 1;
                        (format!("d{id}"), text.render(version))
                    })
                    .collect();
                let batch: Vec<Document> = docs.iter().map(|(id, t)| doc(id, t)).collect();
                db.put_batch(name, &batch, *durability).unwrap();
                for (id, body) in docs {
                    model.get_mut(name).unwrap().insert(id, body);
                    run.states.push(model.clone());
                }
                ack(&mut run, *durability);
            }
            Op::Commit => {
                db.commit().unwrap();
                ack(&mut run, Durability::Fsync);
            }
        }
    }
    run
}

// ---- Invariant 1: flushes during replay ----

#[derive(Debug, Clone)]
struct FlushCase {
    ops: Vec<Op>,
    chunk_target: usize,
    /// The memtable threshold of the first reopen: small, so replay flushes.
    small: usize,
    /// The threshold of the second reopen.
    second: usize,
}

fn flush_case() -> impl Strategy<Value = FlushCase> {
    let len = if cfg!(feature = "slow") {
        1..400
    } else {
        1..120
    };
    (
        ops(len, true, true),
        chunk_target(),
        1024usize..12 << 10,
        prop_oneof![Just(BIG), 1024usize..32 << 10],
    )
        .prop_map(|(ops, chunk_target, small, second)| FlushCase {
            ops,
            chunk_target,
            small,
            second,
        })
}

/// Cases in which the first reopen committed during replay, over the whole run.
static FLUSHED: AtomicU64 = AtomicU64::new(0);
static RAN: AtomicU64 = AtomicU64::new(0);

fn flush_during_replay(case: FlushCase) -> Result<(), TestCaseError> {
    let file = SimFile::new();
    let mut db = create(&file, case.chunk_target);
    let run = write(&mut db, &case.ops);
    // Make everything durable without a commit: an `Fsync` record that changes nothing.
    db.delete("a", "never-written", Durability::Fsync).unwrap();
    let base = db.seq();
    drop(db);
    let model = run.states.last().unwrap().clone();
    RAN.fetch_add(1, Ordering::Relaxed);

    for loss in [CrashLoss::All, CrashLoss::Nothing] {
        let crashed = file.crash(loss);
        let reader =
            ReadOnlyDatabase::open_on(SimFile::from_bytes(crashed.bytes()), &registry())
                .map_err(|e| TestCaseError::fail(format!("{loss:?}: read-only: {}", chain(&e))))?;
        prop_assert_eq!(
            &observed(&reader.snapshot()),
            &model,
            "{:?}: read-only",
            loss
        );
        reader.verify().unwrap();
        drop(reader);

        let db = Database::open_on(crashed.clone(), options(case.small, case.chunk_target))
            .map_err(|e| TestCaseError::fail(format!("{loss:?}: first reopen: {}", chain(&e))))?;
        prop_assert_eq!(
            &observed(&db.snapshot()),
            &model,
            "{:?}: first reopen",
            loss
        );
        one_live_copy(&db.snapshot())?;
        if loss == CrashLoss::All && db.seq() > base {
            FLUSHED.fetch_add(1, Ordering::Relaxed);
        }
        drop(db);

        // The commits of the first reopen are synced; its last memtables are replayed again.
        let again = crashed.crash(CrashLoss::All);
        let reader = ReadOnlyDatabase::open_on(SimFile::from_bytes(again.bytes()), &registry())
            .map_err(|e| {
                TestCaseError::fail(format!("{loss:?}: read-only after flushes: {}", chain(&e)))
            })?;
        prop_assert_eq!(
            &observed(&reader.snapshot()),
            &model,
            "{:?}: read-only after flushes",
            loss
        );
        reader.verify().map_err(|e| {
            TestCaseError::fail(format!("{loss:?}: verify after flushes: {}", chain(&e)))
        })?;
        drop(reader);
        let mut db = Database::open_on(again.clone(), options(case.second, case.chunk_target))
            .map_err(|e| TestCaseError::fail(format!("{loss:?}: second reopen: {}", chain(&e))))?;
        prop_assert_eq!(
            &observed(&db.snapshot()),
            &model,
            "{:?}: second reopen",
            loss
        );
        one_live_copy(&db.snapshot())?;
        // A commit that flushes nothing: the replayed records must keep holding `wal_start` back.
        db.create_collection(schema("z")).unwrap();
        drop(db);

        let last = again.crash(CrashLoss::All);
        let mut expected = model.clone();
        expected.insert("z".to_owned(), BTreeMap::new());
        let db = Database::open_on(last.clone(), options(BIG, case.chunk_target))
            .map_err(|e| TestCaseError::fail(format!("{loss:?}: third reopen: {}", chain(&e))))?;
        prop_assert_eq!(
            &observed(&db.snapshot()),
            &expected,
            "{:?}: after a create",
            loss
        );
        drop(db);
        let reader = ReadOnlyDatabase::open_on(last, &registry()).unwrap();
        prop_assert_eq!(
            &observed(&reader.snapshot()),
            &expected,
            "{:?}: read-only, last",
            loss
        );
        reader
            .verify()
            .map_err(|e| TestCaseError::fail(format!("{loss:?}: verify, last: {}", chain(&e))))?;
    }
    Ok(())
}

#[test]
fn flushes_during_replay_match_the_model() {
    check(
        "flushes_during_replay_match_the_model",
        cases(48, 512),
        flush_case(),
        flush_during_replay,
    );
    // The generator must reach the code under test: most cases flush during the first reopen.
    let (flushed, ran) = (FLUSHED.load(Ordering::Relaxed), RAN.load(Ordering::Relaxed));
    assert!(
        flushed * 3 >= ran,
        "only {flushed} of {ran} cases flushed during replay"
    );
}

// ---- Invariant 2: a flush in the middle of a chunk ----

#[test]
fn a_flush_in_the_middle_of_a_chunk_keeps_wal_start_at_it() {
    let file = SimFile::new();
    let mut db = create(&file, 1 << 20);
    // One batch, one chunk: 200 records of `b` and none of `a` or `c`.
    let docs: Vec<Document> = (0..200)
        .map(|i| {
            doc(
                &format!("d{}", i % 50),
                &format!("batch {i} {}", WORDS[i % 6]),
            )
        })
        .collect();
    db.put_batch("b", &docs, Durability::Fsync).unwrap();
    let base = db.seq();
    drop(db);
    let crashed = file.crash(CrashLoss::All);
    let chunks: Vec<u64> =
        Container::open_on(crashed.clone(), persia_storage::container::Mode::ReadOnly)
            .unwrap()
            .uncommitted_frames()
            .iter()
            .filter(|f| f.kind == FrameKind::WalChunk)
            .map(|f| f.offset)
            .collect();
    assert_eq!(chunks.len(), 1, "the batch is one chunk");
    let model: BTreeMap<String, String> = (150..200)
        .map(|i| {
            (
                format!("d{}", i % 50),
                format!("batch {i} {}", WORDS[i % 6]),
            )
        })
        .collect();

    let db = Database::open_on(crashed.clone(), options(2048, 1 << 20)).unwrap();
    assert!(db.seq() > base, "no flush during replay");
    // Every flush happened while replaying the one chunk: `wal_start` stays at it.
    assert_eq!(db.manifest().wal_start(), chunks[0]);
    let shown = observed(&db.snapshot());
    assert_eq!(shown["b"], model);
    drop(db);

    // The rest of the chunk (after the last flush) comes back from the WAL, the part before it again too.
    let again = crashed.crash(CrashLoss::All);
    let reader =
        ReadOnlyDatabase::open_on(SimFile::from_bytes(again.bytes()), &registry()).unwrap();
    assert_eq!(reader.replayed(), 200);
    assert_eq!(observed(&reader.snapshot())["b"], model);
    reader.verify().unwrap();
    for memtable_bytes in [BIG, 2048, 700] {
        let db = Database::open_on(
            again.crash(CrashLoss::All),
            options(memtable_bytes, 1 << 20),
        )
        .unwrap();
        assert_eq!(observed(&db.snapshot())["b"], model, "{memtable_bytes}");
        one_live_copy(&db.snapshot()).unwrap();
    }
}

// ---- Invariant 3: read-only replay equals read-write replay ----

#[derive(Debug, Clone)]
struct SameCase {
    ops: Vec<Op>,
    chunk_target: usize,
    small: usize,
    /// Where to cut the file after `log_end`, as fractions of the bytes there (per mille).
    cuts: Vec<u16>,
}

fn same_case() -> impl Strategy<Value = SameCase> {
    let len = if cfg!(feature = "slow") {
        1..300
    } else {
        1..80
    };
    (
        ops(len, true, false),
        chunk_target(),
        1024usize..12 << 10,
        prop::collection::vec(0..=1000u16, 1..4),
    )
        .prop_map(|(ops, chunk_target, small, cuts)| SameCase {
            ops,
            chunk_target,
            small,
            cuts,
        })
}

/// What a read-only open, a read-write open that does not flush, and a read-write open that flushes show of
/// `bytes`; all three must agree. Returns that state.
fn every_open_agrees(bytes: &[u8], case: &SameCase, what: &str) -> Result<Docs, TestCaseError> {
    let reader = ReadOnlyDatabase::open_on(SimFile::from_bytes(bytes.to_vec()), &registry())
        .map_err(|e| TestCaseError::fail(format!("{what}: read-only: {}", chain(&e))))?;
    let ro = observed(&reader.snapshot());
    drop(reader);
    for memtable_bytes in [BIG, case.small] {
        let file = SimFile::from_bytes(bytes.to_vec());
        let db = Database::open_on(file.clone(), options(memtable_bytes, case.chunk_target))
            .map_err(|e| {
                TestCaseError::fail(format!(
                    "{what}: read-write {memtable_bytes}: {}",
                    chain(&e)
                ))
            })?;
        prop_assert_eq!(
            &observed(&db.snapshot()),
            &ro,
            "{}: read-write {}",
            what,
            memtable_bytes
        );
        drop(db);
        // And a read-only open after the writer (truncated tail, replay flushes) still agrees.
        let reader =
            ReadOnlyDatabase::open_on(file.crash(CrashLoss::All), &registry()).map_err(|e| {
                TestCaseError::fail(format!(
                    "{what}: read-only after {memtable_bytes}: {}",
                    chain(&e)
                ))
            })?;
        prop_assert_eq!(
            &observed(&reader.snapshot()),
            &ro,
            "{}: read-only after {}",
            what,
            memtable_bytes
        );
        reader.verify().map_err(|e| {
            TestCaseError::fail(format!(
                "{what}: verify after {memtable_bytes}: {}",
                chain(&e)
            ))
        })?;
    }
    Ok(ro)
}

/// The index of the first state at or after `floor` equal to `docs`.
fn prefix_at(run: &Run, docs: &Docs, floor: usize) -> Option<usize> {
    (floor..run.states.len()).find(|&i| run.states[i] == *docs)
}

fn read_only_equals_read_write(case: SameCase) -> Result<(), TestCaseError> {
    let file = SimFile::new();
    let mut db = create(&file, case.chunk_target);
    let run = write(&mut db, &case.ops);
    drop(db);

    for (loss, floor) in [
        (CrashLoss::All, run.synced),
        (CrashLoss::Nothing, run.written),
    ] {
        let crashed = file.crash(loss);
        let bytes = crashed.bytes();
        let shown = every_open_agrees(&bytes, &case, &format!("{loss:?}"))?;
        prop_assert!(
            prefix_at(&run, &shown, floor).is_some(),
            "{:?}: not the state of a prefix holding the {} acknowledged records: {:?}",
            loss,
            floor,
            shown
        );

        // Zeros after the last frame: a torn tail, which a read-write open truncates and a read-only one reads up to.
        let mut torn = bytes.clone();
        torn.resize(torn.len() + 1000, 0);
        prop_assert_eq!(
            &every_open_agrees(&torn, &case, &format!("{loss:?}, torn"))?,
            &shown
        );

        // Cut anywhere after `log_end`: a prefix of the uncommitted frames survives.
        let log_end = Container::open_on(
            SimFile::from_bytes(bytes.clone()),
            persia_storage::container::Mode::ReadOnly,
        )
        .unwrap()
        .superblock()
        .log_end;
        let after = bytes.len() as u64 - log_end;
        for &cut in &case.cuts {
            let at = log_end + after * u64::from(cut) / 1000;
            let what = format!("{loss:?}, cut at {at} of {}", bytes.len());
            let cut_shown = every_open_agrees(&bytes[..at as usize], &case, &what)?;
            // Never a state that skips a record and keeps a later one; and the committed records stay.
            let at_state = (0..run.states.len()).find(|&i| run.states[i] == cut_shown);
            prop_assert!(
                at_state.is_some(),
                "{}: not a prefix: {:?}",
                what,
                cut_shown
            );
        }
    }
    Ok(())
}

#[test]
fn read_only_replay_equals_read_write_replay() {
    check(
        "read_only_replay_equals_read_write_replay",
        cases(32, 384),
        same_case(),
        read_only_equals_read_write,
    );
}

/// Every cut after `log_end`, on one fixed backlog of mixed chunk sizes (slow: every byte; default: a stride).
#[test]
fn every_cut_after_log_end_opens_alike() {
    let file = SimFile::new();
    let mut db = create(&file, 600);
    db.put("a", &doc("d0", "committed alpha"), Durability::Fsync)
        .unwrap();
    db.commit().unwrap();
    for i in 0..30 {
        let c = COLLECTIONS[i % 3];
        if i % 4 == 3 {
            let batch: Vec<Document> = (0..5)
                .map(|j| doc(&format!("d{}", (i + j) % 7), &format!("batch {i} {j} beta")))
                .collect();
            db.put_batch(c, &batch, Durability::Async).unwrap();
        } else if i % 5 == 2 {
            db.delete(c, &format!("d{}", i % 7), Durability::Buffered)
                .unwrap();
        } else {
            db.put(
                c,
                &doc(&format!("d{}", i % 7), &format!("put {i} gamma")),
                Durability::Fsync,
            )
            .unwrap();
        }
    }
    drop(db);
    let bytes = file.crash(CrashLoss::Nothing).bytes();
    let log_end = Container::open_on(
        SimFile::from_bytes(bytes.clone()),
        persia_storage::container::Mode::ReadOnly,
    )
    .unwrap()
    .superblock()
    .log_end as usize;
    assert!(bytes.len() > log_end + 1000, "a backlog after log_end");
    let case = SameCase {
        ops: Vec::new(),
        chunk_target: 600,
        small: 1024,
        cuts: Vec::new(),
    };
    let stride = if cfg!(feature = "slow") { 1 } else { 37 };
    let mut previous: Option<Docs> = None;
    let mut distinct = 0;
    for at in (log_end..=bytes.len()).step_by(stride) {
        let shown = every_open_agrees(&bytes[..at], &case, &format!("cut at {at}"))
            .unwrap_or_else(|e| panic!("{e}"));
        if previous.as_ref() != Some(&shown) {
            distinct += 1;
        }
        previous = Some(shown);
    }
    assert!(distinct > 5, "{distinct} distinct prefixes");
}

// ---- Invariant 4: verify failures ----

/// A database committing `docs` into one segment of `a`, with segment ids from `seed`: the segment's entry and bytes.
fn one_segment(seed: u64, docs: &[(&str, &str)]) -> (SegmentEntry, Vec<u8>) {
    let file = SimFile::new();
    let mut options = options(BIG, 1 << 20);
    options.segment_ids = SegmentIds::seeded(seed);
    let mut db = Database::create_on(file, [1; 16], options).unwrap();
    db.create_collection(schema("a")).unwrap();
    for (id, text) in docs {
        db.put("a", &doc(id, text), Durability::Buffered).unwrap();
    }
    db.commit().unwrap();
    let entry = db.manifest().collection("a").unwrap().segments()[0];
    let Location::Frame { offset, .. } = entry.location else {
        panic!("a local segment is a frame")
    };
    let bytes = db
        .container()
        .read_frame(offset, usize::MAX)
        .unwrap()
        .payload;
    (entry, bytes)
}

/// A container whose committed manifest has collection `a` with `segments` (entry, bytes), each appended as a
/// Segment frame with a valid CRC, in order.
fn crafted(segments: &[(SegmentEntry, Vec<u8>)]) -> SimFile {
    let file = SimFile::new();
    let mut c = Container::create_on(file.clone(), [8; 16]).unwrap();
    let mut entries = Vec::new();
    for (entry, bytes) in segments {
        let f = c
            .append(FrameKind::Segment, bytes, Compression::None)
            .unwrap();
        entries.push(SegmentEntry {
            size: bytes.len() as u64,
            location: Location::Frame {
                offset: f.offset,
                len: f.len,
            },
            tombstones: None,
            ..*entry
        });
    }
    c.sync().unwrap();
    let wal_start = c.end();
    let mut diff = ManifestDiff {
        wal_start: Some(wal_start),
        ..ManifestDiff::default()
    };
    diff.collections.insert(
        "a".into(),
        CollectionDiff::Create {
            schema: schema("a"),
            segments: entries,
        },
    );
    let next = Manifest::empty().apply(&diff).unwrap();
    let frame = c
        .append(
            FrameKind::Manifest,
            &next.encode().unwrap(),
            Compression::None,
        )
        .unwrap();
    c.commit(Commit {
        manifest: frame,
        wal_start,
        fence_token: next.fence_token(),
    })
    .unwrap();
    file
}

#[test]
fn verify_fails_on_damage_that_open_misses() {
    let docs: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("x{i:02}"),
                format!("{} {} number {i}", WORDS[i % 6], WORDS[(i * 5 + 1) % 6]),
            )
        })
        .collect();
    let docs: Vec<(&str, &str)> = docs.iter().map(|(i, t)| (i.as_str(), t.as_str())).collect();
    let (entry, bytes) = one_segment(11, &docs);
    let sound = crafted(&[(entry, bytes.clone())]);
    let report = ReadOnlyDatabase::open_on(sound, &registry())
        .unwrap()
        .verify()
        .unwrap();
    assert_eq!((report.segments, report.documents), (1, 40));

    // The first single-bit flip that `Segment::open` accepts (same id and count) and `Segment::verify` rejects.
    let s = schema("a");
    let damaged = (0..bytes.len())
        .find_map(|at| {
            let mut edited = bytes.clone();
            edited[at] ^= 0x01;
            let seg = Segment::open(ByteSource::new(edited.clone().into()), &s).ok()?;
            let same = seg.segment_id() == entry.id.get() && seg.doc_count() == entry.doc_count;
            (same && seg.verify().is_err()).then_some(edited)
        })
        .expect("damage that only verify finds");
    let file = crafted(&[(entry, damaged)]);
    // Behind a valid frame CRC, every open succeeds; only verify reads the whole segment.
    let before = file.mutations();
    let reader = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
    let error = reader.verify().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::OpenSegment { collection, id, .. } if collection == "a" && *id == entry.id),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption(), "{}", chain(&error));
    assert_eq!(
        file.mutations(),
        before,
        "the read-only open and verify wrote nothing"
    );
    drop(reader);
    // A read-write open does not check whole segments either.
    Database::open_on(file, options(BIG, 1 << 20)).unwrap();
}

#[test]
fn verify_fails_on_an_id_live_in_two_segments() {
    let (first, first_bytes) = one_segment(21, &[("x", "one alpha"), ("y", "two beta")]);
    let (second, second_bytes) = one_segment(22, &[("z", "three gamma"), ("x", "four delta")]);
    assert_ne!(first.id, second.id);
    let file = crafted(&[(first, first_bytes.clone()), (second, second_bytes)]);
    // Open checks no overlap: a lookup shows one copy, verify finds both.
    let before = file.mutations();
    let reader = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
    let error = reader.verify().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::LiveTwice { collection, id } if collection == "a" && id == "x"),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption(), "{}", chain(&error));
    assert_eq!(file.mutations(), before, "verify wrote nothing");

    // Control: the same layout without the duplicate passes.
    let (other, other_bytes) = one_segment(22, &[("z", "three gamma"), ("w", "four delta")]);
    let file = crafted(&[(first, first_bytes), (other, other_bytes)]);
    let report = ReadOnlyDatabase::open_on(file, &registry())
        .unwrap()
        .verify()
        .unwrap();
    assert_eq!(
        (report.segments, report.documents, report.deleted),
        (2, 4, 0)
    );
    assert_eq!(report.tail, Tail::Clean);
}

// ---- Invariant 5: FST damage found at first use ----

/// `bytes`, a segment of [`one_segment`], with its first raw section of `kind` damaged behind a valid CRC: the FST's
/// version set to 99 (SPEC §5.3: "header version 3"), its CRC recomputed.
fn fst_damaged(bytes: &[u8], kind: SectionKind) -> Vec<u8> {
    let segment = Segment::open(ByteSource::new(bytes.to_vec().into()), &schema("a")).unwrap();
    let section = segment
        .sections()
        .unwrap()
        .into_iter()
        .find(|s| s.kind == kind)
        .unwrap();
    let start = usize::try_from(section.offset).unwrap();
    let end = start + usize::try_from(section.len).unwrap() - 4;
    let mut edited = bytes.to_vec();
    edited[start..start + 8].copy_from_slice(&99_u64.to_le_bytes());
    let crc = crc32c(&edited[start..end]);
    edited[end..end + 4].copy_from_slice(&crc.to_le_bytes());
    edited
}

/// The ids the text `text` finds in collection `a` of `snapshot`, sorted: a query as a search runs it, planned (which
/// reads each term's document frequency), then run. The read error of whichever step failed.
fn query(snapshot: &Snapshot, text: &str) -> Result<Vec<String>, ReadError> {
    let c = snapshot.collection("a").unwrap();
    let query = QueryCompiler::new(c.schema(), &registry())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
        .into_query();
    let memtable = c.memtable();
    let plan = SearchPlan::new(&query, c.schema(), &c.search_statistics(&memtable)).map_err(
        |e| match e {
            SearchError::Read(e) => e,
            other => panic!("plan: not a read error: {other:?}"),
        },
    )?;
    let page = c
        .views(&memtable)?
        .search(
            &plan,
            &SearchRequest {
                limit: 100,
                ..SearchRequest::default()
            },
            Pruning::default(),
        )
        .map_err(|e| match e {
            RequestError::Read(e) => e,
            other => panic!("search: not a read error: {other:?}"),
        })?;
    let mut ids: Vec<_> = page
        .hits
        .iter()
        .map(|h| h.document.id().to_owned())
        .collect();
    ids.sort();
    Ok(ids)
}

/// `result` failed as an FST corruption of a section of `kind` (SPEC §5.3), with `what` naming the read.
fn assert_corrupt_section<T: Debug>(result: Result<T, ReadError>, kind: SectionKind, what: &str) {
    match result {
        Err(
            e @ ReadError::Section {
                kind: k,
                reason: SegmentCorruption::Fst,
                ..
            },
        ) if k == kind => {
            assert!(e.is_corruption(), "{what}: {}", chain(&e));
        }
        other => panic!("{what}: expected a corrupt {kind:?} section, got {other:?}"),
    }
}

#[test]
fn a_damaged_fst_opens_and_is_corrupt_at_the_first_query_that_reads_it() {
    let docs = [
        ("x01", "alpha beta"),
        ("x02", "gamma alpha"),
        ("x03", "delta omega"),
    ];
    let (entry, bytes) = one_segment(31, &docs);
    let sound = crafted(&[(entry, bytes.clone())]);
    let db = Database::open_on(sound, options(BIG, 1 << 20)).unwrap();
    assert_eq!(query(&db.snapshot(), "alpha").unwrap(), ["x01", "x02"]);
    assert!(
        db.snapshot()
            .collection("a")
            .unwrap()
            .get("x03")
            .unwrap()
            .is_some()
    );
    drop(db);

    // A damaged `TermDict`: the opens succeed (an open checks its CRC only); the first query that reads it fails, and
    // so does every query after, on the writer and on a reader; an id lookup, which does not read it, works.
    let file = crafted(&[(entry, fst_damaged(&bytes, SectionKind::TermDict))]);
    let db = Database::open_on(file.clone(), options(BIG, 1 << 20)).unwrap();
    for attempt in ["first", "second"] {
        assert_corrupt_section(
            query(&db.snapshot(), "alpha"),
            SectionKind::TermDict,
            attempt,
        );
    }
    assert!(
        db.snapshot()
            .collection("a")
            .unwrap()
            .get("x01")
            .unwrap()
            .is_some()
    );
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
    assert_corrupt_section(
        query(&reader.snapshot(), "omega"),
        SectionKind::TermDict,
        "reader",
    );
    let error = reader.verify().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::OpenSegment { id, .. } if *id == entry.id),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption(), "{}", chain(&error));

    // A damaged `IdMap`: the opens succeed; an id lookup is a corruption, every time. A query reads its hits' ids from
    // the `IdList`, so with an empty memtable it works; once the memtable holds an id written after the commit, the
    // views look that id up in every segment and the query fails too (`database_fst_damage.rs`).
    let file = crafted(&[(entry, fst_damaged(&bytes, SectionKind::IdMap))]);
    let db = Database::open_on(file.clone(), options(BIG, 1 << 20)).unwrap();
    for (attempt, id) in [("first", "x01"), ("second", "x02"), ("third", "absent")] {
        assert_corrupt_section(
            db.snapshot().collection("a").unwrap().get(id),
            SectionKind::IdMap,
            attempt,
        );
    }
    assert_eq!(query(&db.snapshot(), "alpha").unwrap(), ["x01", "x02"]);
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert!(reader.verify().unwrap_err().is_corruption());
}

// ROADMAP 15.2.43, ADR-0073: a committed segment frame is read by ranges. Its header is checked against the manifest
// entry at the open; what only the frame CRC covers is verification's; every byte a read uses is under an inner
// checksum that the open or the first read checks.

/// Where `crafted` puts the first segment frame, and its payload.
const FRAME: u64 = 12_288;
const PAYLOAD: u64 = FRAME + 24;

/// `file` with `bytes` written at `offset`.
fn patched(file: &SimFile, offset: u64, bytes: &[u8]) -> SimFile {
    use persia_storage::container::ContainerFile;
    let copy = SimFile::from_bytes(file.bytes());
    copy.write_all_at(bytes, offset).unwrap();
    copy
}

/// The three documents of the frame tests, in one segment.
fn three_docs() -> (SegmentEntry, Vec<u8>) {
    one_segment(
        43,
        &[
            ("x01", "alpha beta"),
            ("x02", "gamma alpha"),
            ("x03", "delta omega"),
        ],
    )
}

#[test]
fn bytes_only_the_frame_crc_covers_are_found_by_verify_not_the_open() {
    let (entry, bytes) = three_docs();
    let sound = crafted(&[(entry, bytes.clone())]);
    let len = bytes.len() as u64;
    let padded = len.div_ceil(8) * 8;
    let mut damages = vec![
        ("frame_seq", FRAME + 16, vec![0x7f]),
        ("frame CRC", PAYLOAD + padded, vec![0x5a]),
        ("reserved", PAYLOAD + padded + 4, vec![1]),
    ];
    if padded > len {
        damages.push(("frame padding", PAYLOAD + len, vec![1]));
    }
    for (what, at, value) in damages {
        let file = patched(&sound, at, &value);
        let db = Database::open_on(file.clone(), options(BIG, 1 << 20)).unwrap();
        assert_eq!(
            query(&db.snapshot(), "alpha").unwrap(),
            ["x01", "x02"],
            "{what}"
        );
        assert!(
            db.snapshot()
                .collection("a")
                .unwrap()
                .get("x03")
                .unwrap()
                .is_some(),
            "{what}"
        );
        drop(db);
        let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
        assert_eq!(
            query(&reader.snapshot(), "omega").unwrap(),
            ["x03"],
            "{what}"
        );
        let error = reader.verify().unwrap_err();
        assert!(
            matches!(&error, DatabaseError::OpenSegment { id, .. } if *id == entry.id),
            "{what}: {}",
            chain(&error)
        );
        assert!(error.is_corruption(), "{what}: {}", chain(&error));
    }
    // The sound file verifies.
    ReadOnlyDatabase::open_on(sound, &registry())
        .unwrap()
        .verify()
        .unwrap();
}

#[test]
fn a_damaged_block_opens_and_is_corrupt_at_its_first_read_and_in_verify() {
    let (entry, bytes) = three_docs();
    let segment = Segment::open(ByteSource::new(bytes.clone().into()), &schema("a")).unwrap();
    let postings = segment
        .sections()
        .unwrap()
        .into_iter()
        .find(|s| s.kind == SectionKind::Postings)
        .unwrap();
    // A payload byte of the Postings section's first block (past its 16-byte header): no open reads it.
    let file = patched(
        &crafted(&[(entry, bytes)]),
        PAYLOAD + postings.offset + 17,
        &[0xa5],
    );
    let db = Database::open_on(file.clone(), options(BIG, 1 << 20)).unwrap();
    for attempt in ["first", "second"] {
        let error = query(&db.snapshot(), "alpha").unwrap_err();
        assert!(error.is_corruption(), "{attempt}: {}", chain(&error));
    }
    // An id lookup does not read the Postings section.
    assert!(
        db.snapshot()
            .collection("a")
            .unwrap()
            .get("x01")
            .unwrap()
            .is_some()
    );
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert!(
        query(&reader.snapshot(), "alpha")
            .unwrap_err()
            .is_corruption()
    );
    assert!(reader.verify().unwrap_err().is_corruption());
}

#[test]
fn a_segment_frame_that_sets_flags_is_corrupt_at_the_open() {
    let (entry, bytes) = three_docs();
    let file = patched(&crafted(&[(entry, bytes)]), FRAME + 5, &[1]);
    let error = Database::open_on(file.clone(), options(BIG, 1 << 20)).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
    let error = ReadOnlyDatabase::open_on(file, &registry()).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
}

#[test]
fn a_read_write_open_reads_no_block_but_the_record_arrays() {
    let docs: Vec<(String, String)> = (0..2000)
        .map(|i| {
            (
                format!("d{i:05}"),
                format!("alpha word{} more text {i}", i % 97),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = docs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (entry, bytes) = one_segment(44, &refs);
    let db = Database::open_on(crafted(&[(entry, bytes)]), options(BIG, 1 << 20)).unwrap();
    // The open decodes the blocks `check_records` reads (the last record end of `DocStore` and `IdList`), and no other.
    let opened = db.block_cache_stats();
    assert!(opened.misses <= 4, "{opened:?}");
    assert_ne!(
        query(&db.snapshot(), "word5").unwrap(),
        Vec::<String>::new()
    );
    assert!(db.block_cache_stats().misses > opened.misses);
}

// ROADMAP 15.2.43 (code review): what no read uses, I/O errors, and files without a second handle.
//
// 6. The zero padding between a committed segment's sections has no checksum and no reader: damaged, every open
//    and query works, and `ReadOnlyDatabase::verify` reports it (SPEC §5.1, §8.6, ADR-0073).
// 7. An I/O error while a segment frame is read by ranges is not a corruption and is not kept (ADR-0073 decision 6):
//    a query, an id lookup or an open that meets it fails with it, at every read where it can happen, and the same
//    call succeeds once the reads do; a merge that meets it leaves its inputs to a later merge step.
// 8. A file with no second handle (`try_clone_handle` unsupported) opens its segments whole, frame CRC included, as
//    before 15.2.43: a damaged frame CRC fails that open.

/// A [`SimFile`] whose reads fail on demand, and which may refuse a second handle. Clones share the control.
#[derive(Debug, Clone)]
struct FaultyReads {
    file: SimFile,
    ctl: Arc<ReadControl>,
}

#[derive(Debug, Default)]
struct ReadControl {
    /// The read overlapping the range that comes after `skip` such reads fails with an I/O error; then it disarms.
    armed: std::sync::Mutex<Option<(std::ops::Range<u64>, usize)>>,
    /// `try_clone_handle` reports `Unsupported`.
    no_second_handle: bool,
}

impl FaultyReads {
    fn new(file: SimFile) -> Self {
        Self {
            file,
            ctl: Arc::default(),
        }
    }

    fn without_second_handle(file: SimFile) -> Self {
        Self {
            file,
            ctl: Arc::new(ReadControl {
                no_second_handle: true,
                ..ReadControl::default()
            }),
        }
    }

    /// Fails the read overlapping `range` that comes after `skip` such reads.
    fn arm(&self, range: std::ops::Range<u64>, skip: usize) {
        *self.ctl.armed.lock().unwrap() = Some((range, skip));
    }

    /// Whether the armed failure has not happened yet (and disarms it).
    fn disarm(&self) -> bool {
        self.ctl.armed.lock().unwrap().take().is_some()
    }
}

impl persia_storage::container::ContainerFile for FaultyReads {
    fn file_len(&self) -> std::io::Result<u64> {
        self.file.file_len()
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
        {
            let mut armed = self.ctl.armed.lock().unwrap();
            if let Some((range, skip)) = armed.as_mut() {
                let end = offset + buf.len() as u64;
                if offset < range.end && range.start < end {
                    if *skip == 0 {
                        *armed = None;
                        return Err(std::io::Error::other("injected read failure"));
                    }
                    *skip -= 1;
                }
            }
        }
        self.file.read_exact_at(buf, offset)
    }

    fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()> {
        self.file.write_all_at(buf, offset)
    }

    fn sync_data(&self) -> std::io::Result<()> {
        self.file.sync_data()
    }

    fn sync_all(&self) -> std::io::Result<()> {
        self.file.sync_all()
    }

    fn set_len(&self, len: u64) -> std::io::Result<()> {
        self.file.set_len(len)
    }

    fn try_lock(&self) -> std::io::Result<bool> {
        self.file.try_lock()
    }

    fn try_clone_handle(&self) -> std::io::Result<Self> {
        if self.ctl.no_second_handle {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        Ok(self.clone())
    }
}

/// 2 000 documents in one segment, far longer than a first read (4 096 bytes): its entry, bytes, and the ids each
/// word finds.
fn large() -> (SegmentEntry, Vec<u8>, Vec<(String, String)>) {
    let docs: Vec<(String, String)> = (0..2000)
        .map(|i| {
            (
                format!("d{i:05}"),
                format!("alpha word{} more text {i}", i % 97),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = docs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (entry, bytes) = one_segment(45, &refs);
    assert!(bytes.len() > 4096 * 4, "{}", bytes.len());
    (entry, bytes, docs)
}

/// The ids `word` finds among `docs`, sorted.
fn finds(docs: &[(String, String)], word: &str) -> Vec<String> {
    let mut ids: Vec<String> = docs
        .iter()
        .filter(|(_, t)| t.split(' ').any(|w| w == word))
        .map(|(i, _)| i.clone())
        .collect();
    ids.sort();
    ids
}

/// Read-only options whose block cache keeps nothing.
fn cold_reader() -> persia_engine::db::ReadOnlyOptions {
    persia_engine::db::ReadOnlyOptions::new()
        .registry(registry())
        .block_cache(Arc::new(persia_engine::segment::BlockCache::new(0)))
}

/// Options whose block cache keeps nothing: every block read goes to the file.
fn cold() -> DatabaseOptions {
    let mut o = options(BIG, 1 << 20);
    o.block_cache = Some(Arc::new(persia_engine::segment::BlockCache::new(0)));
    o
}

/// The positions of `bytes` (a sound segment of [`schema`] `a`) that are zero padding: in no section, before the footer.
fn padding(bytes: &[u8]) -> Vec<usize> {
    let seg = Segment::open(ByteSource::new(bytes.to_vec().into()), &schema("a")).unwrap();
    let len = bytes.len();
    let footer_len = u32::from_le_bytes(bytes[len - 8..len - 4].try_into().unwrap()) as usize;
    let sections = seg.sections().unwrap();
    (0..len - 8 - footer_len)
        .filter(|&i| {
            let i = i as u64;
            !sections
                .iter()
                .any(|s| s.offset <= i && i < s.offset + s.len)
        })
        .collect()
}

#[test]
fn damaged_padding_between_sections_opens_and_queries_and_is_found_by_verify() {
    let (entry, bytes, docs) = large();
    let pad = padding(&bytes);
    // Padding between sections, not the padding before the footer (which the footer's first read may hold).
    let first_section = Segment::open(ByteSource::new(bytes.clone().into()), &schema("a"))
        .unwrap()
        .sections()
        .unwrap()[0];
    let at = *pad
        .iter()
        .find(|&&i| i as u64 > first_section.offset && (i as u64) < bytes.len() as u64 - 4096)
        .expect("padding between sections, outside the footer's first read");
    let mut damaged = bytes.clone();
    damaged[at] = 0x5a;
    // A whole open checks the padding: the damage is real.
    let whole = Segment::open(ByteSource::new(damaged.clone().into()), &schema("a")).unwrap_err();
    assert!(whole.is_corruption(), "{}", chain(&whole));
    // Behind a valid frame CRC, so only the padding check can find it.
    let file = crafted(&[(entry, damaged)]);
    let want = finds(&docs, "word5");
    let db = Database::open_on(file.clone(), cold()).unwrap();
    assert_eq!(query(&db.snapshot(), "word5").unwrap(), want);
    let c = db.snapshot();
    assert!(c.collection("a").unwrap().get("d01234").unwrap().is_some());
    drop((c, db));
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert_eq!(query(&reader.snapshot(), "word5").unwrap(), want);
    let error = reader.verify().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::OpenSegment { id, .. } if *id == entry.id),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption(), "{}", chain(&error));
    // The sound file verifies.
    ReadOnlyDatabase::open_on(crafted(&[(entry, bytes)]), &registry())
        .unwrap()
        .verify()
        .unwrap();
}

/// Where `crafted` put the frame of a segment of `len` bytes: its whole extent.
fn frame_range(len: usize) -> std::ops::Range<u64> {
    FRAME..PAYLOAD + (len as u64).div_ceil(8) * 8 + 8
}

fn is_io(e: &ReadError) -> bool {
    matches!(e, ReadError::Io { .. }) && !e.is_corruption()
}

#[test]
fn an_io_error_at_any_read_of_a_query_or_lookup_fails_it_and_the_retry_succeeds() {
    let (entry, bytes, docs) = large();
    let frame = frame_range(bytes.len());
    let want = finds(&docs, "word5");
    let file = FaultyReads::new(crafted(&[(entry, bytes)]));
    let db = Database::open_on(file.clone(), cold()).unwrap();
    let reader = ReadOnlyDatabase::open_on_with_options(file.clone(), &cold_reader()).unwrap();
    for (who, snapshot) in [
        ("read-write", db.snapshot()),
        ("read-only", reader.snapshot()),
    ] {
        let mut failed = 0;
        for k in 0.. {
            file.arm(frame.clone(), k);
            let result = query(&snapshot, "word5");
            if file.disarm() {
                assert_eq!(result.unwrap(), want, "{who}");
                break;
            }
            let e = result.unwrap_err();
            assert!(is_io(&e), "{who}, read {k}: {e:?}");
            failed += 1;
            assert_eq!(query(&snapshot, "word5").unwrap(), want, "{who}, read {k}");
        }
        assert!(failed > 0, "{who}: the query read nothing");
        // An id lookup: its document's block.
        let c = snapshot.collection("a").unwrap();
        file.arm(frame.clone(), 0);
        let e = c.get("d01234").unwrap_err();
        assert!(is_io(&e), "{who}: {e:?}");
        let got = c.get("d01234").unwrap().unwrap();
        assert_eq!(got, doc("d01234", "alpha word70 more text 1234"), "{who}");
    }
}

#[test]
fn an_io_error_at_any_read_of_an_open_fails_it_and_the_retry_opens() {
    let (entry, bytes, docs) = large();
    let frame = frame_range(bytes.len());
    let want = finds(&docs, "word5");
    let sound = crafted(&[(entry, bytes)]);
    for read_only in [false, true] {
        let mut failed = 0;
        let mut segment_reads = 0;
        for k in 0.. {
            let file = FaultyReads::new(SimFile::from_bytes(sound.bytes()));
            file.arm(frame.clone(), k);
            let opened: Result<Arc<Snapshot>, DatabaseError> = if read_only {
                ReadOnlyDatabase::open_on(file.clone(), &registry()).map(|r| r.snapshot())
            } else {
                Database::open_on(file.clone(), cold()).map(|d| d.snapshot())
            };
            if file.disarm() {
                assert_eq!(query(&opened.unwrap(), "word5").unwrap(), want);
                break;
            }
            let e = opened.unwrap_err();
            assert!(
                !e.is_corruption(),
                "read-only {read_only}, read {k}: {}",
                chain(&e)
            );
            if let DatabaseError::OpenSegment { source, id, .. } = &e {
                assert_eq!(*id, entry.id);
                assert!(is_io(source), "read-only {read_only}, read {k}: {source:?}");
                segment_reads += 1;
            }
            failed += 1;
            let snapshot = if read_only {
                ReadOnlyDatabase::open_on(file, &registry())
                    .unwrap()
                    .snapshot()
            } else {
                Database::open_on(file, cold()).unwrap().snapshot()
            };
            assert_eq!(query(&snapshot, "word5").unwrap(), want, "read {k}");
        }
        // The frame's header, then the segment's own reads: footer, tables, raw sections, record blocks.
        assert!(failed > 3, "read-only {read_only}: {failed}");
        assert!(segment_reads > 2, "read-only {read_only}: {segment_reads}");
    }
}

/// Merges two at a time, inline, on a cache that keeps nothing.
fn merging() -> DatabaseOptions {
    let mut o = cold();
    o.merge = persia_engine::merge::MergeOptions {
        policy: persia_engine::merge::MergePolicy {
            segments_per_merge: 2,
            ..persia_engine::merge::MergePolicy::default()
        },
        threads: 0,
    };
    o
}

#[test]
fn a_merge_that_meets_an_io_error_leaves_its_inputs_to_a_later_step() {
    use persia_engine::db::MergeOutcome;
    use persia_engine::merge::MergeError;
    let file = FaultyReads::new(SimFile::new());
    let mut db = Database::create_on(file.clone(), [1; 16], merging()).unwrap();
    db.create_collection(schema("a")).unwrap();
    for batch in 0..2 {
        for i in 0..300 {
            let id = format!("b{batch}-{i:03}");
            db.put(
                "a",
                &doc(&id, &format!("alpha word{} {i}", i % 13)),
                Durability::Buffered,
            )
            .unwrap();
        }
        db.commit().unwrap();
    }
    drop(db);
    // Reopened, both segments are read by ranges.
    let mut db = Database::open_on(file.clone(), merging()).unwrap();
    let inputs: BTreeSet<_> = db
        .manifest()
        .collection("a")
        .unwrap()
        .segments()
        .iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(inputs.len(), 2);
    let log_end = db.container().superblock().log_end;
    file.arm(12_288..log_end, 0);
    let outcomes = db.merge_step().unwrap();
    assert!(!file.disarm(), "the merge read nothing");
    match outcomes.as_slice() {
        [
            MergeOutcome::Failed {
                inputs: failed,
                error: MergeError::Read { source, .. },
                ..
            },
        ] => {
            assert!(is_io(source), "{source:?}");
            assert_eq!(failed.iter().copied().collect::<BTreeSet<_>>(), inputs);
        }
        other => panic!("expected one failed merge, got {other:?}"),
    }
    // The inputs are not marked failed: the next step merges them.
    let outcomes = db.merge_step().unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [MergeOutcome::Committed { inputs: merged, output: Some(_), .. }]
                if merged.iter().copied().collect::<BTreeSet<_>>() == inputs
        ),
        "{outcomes:?}"
    );
    assert_eq!(db.manifest().collection("a").unwrap().segments().len(), 1);
    assert_eq!(query(&db.snapshot(), "word3").unwrap().len(), 2 * 23);
}

#[test]
fn a_file_without_a_second_handle_opens_segments_whole_and_checks_the_frame_crc() {
    let (entry, bytes) = three_docs();
    let sound = crafted(&[(entry, bytes.clone())]);
    let file = FaultyReads::without_second_handle(SimFile::from_bytes(sound.bytes()));
    let db = Database::open_on(file.clone(), cold()).unwrap();
    assert_eq!(query(&db.snapshot(), "alpha").unwrap(), ["x01", "x02"]);
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert_eq!(query(&reader.snapshot(), "omega").unwrap(), ["x03"]);
    reader.verify().unwrap();
    // A damaged frame CRC: the whole-frame path checks it at the open, read-write and read-only.
    let padded = (bytes.len() as u64).div_ceil(8) * 8;
    let damaged = patched(&sound, PAYLOAD + padded, &[0x5a]);
    let file = FaultyReads::without_second_handle(damaged.clone());
    let error = Database::open_on(file.clone(), cold()).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
    let error = ReadOnlyDatabase::open_on(file, &registry()).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
    // With a second handle, the same file opens (the frame CRC is verification's).
    Database::open_on(FaultyReads::new(damaged), cold()).unwrap();
}

/// A manifest whose segment location names a valid Segment frame after the committed `log_end` (written after the
/// commit, never committed) is corruption at the open (SPEC §8.7.1: a location ends at or below `log_end`), though
/// the frame is valid and below the container's end.
#[test]
fn a_segment_location_past_log_end_is_corrupt_even_on_a_valid_frame() {
    let (entry, bytes) = three_docs();
    let file = SimFile::new();
    let mut c = Container::create_on(file.clone(), [8; 16]).unwrap();
    c.sync().unwrap();
    let wal_start = c.end();
    let frame_len = 24 + (bytes.len() as u64).div_ceil(8) * 8 + 8;
    // The location of the frame appended after the manifest: found by building the manifest until it is stable.
    let mut offset = wal_start;
    let encoded = loop {
        let mut diff = ManifestDiff {
            wal_start: Some(wal_start),
            ..ManifestDiff::default()
        };
        diff.collections.insert(
            "a".into(),
            CollectionDiff::Create {
                schema: schema("a"),
                segments: vec![SegmentEntry {
                    size: bytes.len() as u64,
                    location: Location::Frame {
                        offset,
                        len: frame_len,
                    },
                    tombstones: None,
                    ..entry
                }],
            },
        );
        let next = Manifest::empty().apply(&diff).unwrap();
        let encoded = next.encode().unwrap();
        let after = wal_start + 24 + (encoded.len() as u64).div_ceil(8) * 8 + 8;
        if after == offset {
            break (next, encoded);
        }
        offset = after;
    };
    let manifest = c
        .append(FrameKind::Manifest, &encoded.1, Compression::None)
        .unwrap();
    c.commit(Commit {
        manifest,
        wal_start,
        fence_token: encoded.0.fence_token(),
    })
    .unwrap();
    let late = c
        .append(FrameKind::Segment, &bytes, Compression::None)
        .unwrap();
    assert_eq!((late.offset, late.len), (offset, frame_len));
    c.sync().unwrap();
    drop(c);
    let error = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
    let error = Database::open_on(file, options(BIG, 1 << 20)).unwrap_err();
    assert!(error.is_corruption(), "{}", chain(&error));
}

/// An I/O error that does not go away (a bad sector in an input) does not replan the same merge forever: after three
/// merges of the same inputs fail on it, they are left out of planning like inputs a merge failed on otherwise.
#[test]
fn a_merge_that_keeps_meeting_an_io_error_gives_up_after_three_attempts() {
    use persia_engine::db::MergeOutcome;
    let file = FaultyReads::new(SimFile::new());
    let mut db = Database::create_on(file.clone(), [1; 16], merging()).unwrap();
    db.create_collection(schema("a")).unwrap();
    for batch in 0..2 {
        for i in 0..300 {
            let id = format!("b{batch}-{i:03}");
            db.put(
                "a",
                &doc(&id, &format!("alpha word{} {i}", i % 13)),
                Durability::Buffered,
            )
            .unwrap();
        }
        db.commit().unwrap();
    }
    drop(db);
    let mut db = Database::open_on(file.clone(), merging()).unwrap();
    let log_end = db.container().superblock().log_end;
    for attempt in 1..=3 {
        file.arm(12_288..log_end, 0);
        let outcomes = db.merge_step().unwrap();
        assert!(
            matches!(outcomes.as_slice(), [MergeOutcome::Failed { .. }]),
            "attempt {attempt}: {outcomes:?}"
        );
    }
    // Unarmed now, but the inputs are left out: nothing is planned.
    let outcomes = db.merge_step().unwrap();
    assert!(outcomes.is_empty(), "{outcomes:?}");
    assert_eq!(db.manifest().collection("a").unwrap().segments().len(), 2);
    // Reads still work: the bytes are fine.
    assert_eq!(query(&db.snapshot(), "word3").unwrap().len(), 2 * 23);
}
