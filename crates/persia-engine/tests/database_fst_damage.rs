//! FSTs damaged behind valid CRCs (their own and the frame's), through a database: the readers that ADR-0072 left to
//! check an FST at its first use (ROADMAP 15.2.13; SPEC §5.3, §8.6 step 3). `tests/database_replay.rs` invariant 5
//! covers the open, a term query and `get`; this file covers the other readers of a `TermDict` and the `IdMap`.
//!
//! Invariants:
//! 1. A commit that looks ids up in a segment whose `IdMap` is damaged (an upsert, a delete, a new id) fails as that
//!    segment's corruption while it is planned: it writes nothing, keeps the manifest, leaves the database usable,
//!    and fails again the next time. The writes it could not commit stay acknowledged: a reopen replays them, and
//!    a search over them never shows a copy they hide (it is the corruption instead).
//! 2. A schema evolution reopens the collection's segments (`Segment::reopen`) without checking their FSTs: it
//!    commits, and the damaged FST is still a corruption at its first use after it, and after a reopen.
//! 3. Every query that streams a damaged `TermDict` is a corruption: `prefix` and `fuzzy` expansions, and a relaxed
//!    search through every level and the `static_rank` fallback, which never answer from a level that does not read
//!    the dictionary instead.
//! 4. A background merge of an input whose `TermDict` or `IdMap` is damaged fails as that corruption (a merge checks
//!    every FST of its inputs, so a damaged `IdMap` is not silently replaced by the one rebuilt from the rows):
//!    nothing is committed or written, it is not planned again, and (for a `TermDict`) writes go on.
//! 5. A read-only handle's incremental refresh checks the FSTs of the segments it takes in at once (ADR-0072 decision
//!    3): a newly committed segment with a damaged `TermDict` or `IdMap` fails the refresh as that segment's
//!    corruption, while a fresh open of the same bytes, which leaves FSTs to their first use, succeeds.
//! 6. An FST whose structure is valid but whose values break the rule (a `TermDict` value other than its term's rank,
//!    an `IdMap` docid repeated) is exactly the value error (`Invalid`) at every use that reads it: queries, id
//!    lookups, a commit's id lookups (ROADMAP 15.2.44 decides a `TermDict`'s values without a stream).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    missing_docs
)] // Tests: inputs are fixed.

use std::fmt::Debug;
use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    Database, DatabaseError, DatabaseOptions, Execution, ManualClock, MergeOutcome,
    ReadOnlyDatabase, RelaxedSearchError, SearchRequest, SegmentIds, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::manifest::{
    CollectionChange, CollectionDiff, Location, Manifest, ManifestDiff, SegmentEntry,
};
use persia_engine::merge::{MergeError, MergeOptions, MergePolicy};
use persia_engine::query::{
    DefaultFields, FuzzyQuery, PrefixQuery, Query, QueryCompiler, QueryLimits,
};
use persia_engine::relax::{RelaxOptions, RelaxPlan};
use persia_engine::schema::{
    CollectionSchema, Fallback, FieldKind, KeywordOptions, Levels, RelaxationConfig, SchemaBuilder,
    TextOptions,
};
use persia_engine::search::{Projection, Pruning, RequestError, SearchError, SearchPlan};
use persia_engine::segment::{ReadError, SectionKind, Segment, SegmentCorruption};
use persia_engine::wal::Durability;
use persia_format::ByteSource;
use persia_format::block::Compression;
use persia_format::checksum::crc32c;
use persia_format::frame::FrameKind;
use persia_storage::container::sim::SimFile;
use persia_storage::container::{Commit, Container, Mode};

#[path = "support/chain.rs"]
mod chain;
use chain::chain;

const DOCS: [(&str, &str); 4] = [
    ("x01", "alpha beta"),
    ("x02", "gamma alpha"),
    ("x03", "delta omega"),
    ("x04", "alphabet soup"),
];

fn schema() -> CollectionSchema {
    SchemaBuilder::new("a")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

fn doc(id: &str, text: &str) -> Document {
    let body = schema().field("body").unwrap().id();
    Document::new(id).with(body, Value::String(text.into()))
}

fn registry() -> AnalyzerRegistry {
    AnalyzerRegistry::builtin()
}

/// Inline merges of two segments; segment ids from `seed`.
fn options(seed: u64) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(seed),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 2,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..DatabaseOptions::default()
    }
}

/// A database committing `docs` into one segment of `a`, with segment ids from `seed`: the segment's entry and bytes.
fn one_segment(seed: u64, docs: &[(&str, &str)]) -> (SegmentEntry, Vec<u8>) {
    let mut db = Database::create_on(SimFile::new(), [1; 16], options(seed)).unwrap();
    db.create_collection(schema()).unwrap();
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
            schema: schema(),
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

/// `bytes` with its raw section of `kind` damaged behind a valid CRC: the FST's version set to 99 (SPEC §5.3:
/// "header version 3"), its CRC recomputed. The segment opens; the FST's first use is a corruption (ADR-0072).
fn fst_damaged(bytes: &[u8], kind: SectionKind) -> Vec<u8> {
    let segment = Segment::open(ByteSource::new(bytes.to_vec().into()), &schema()).unwrap();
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

/// `err` is the corruption of the FST of `kind`: what its first-use check reports for [`fst_damaged`].
fn is_fst_corruption(err: &ReadError, kind: SectionKind) -> bool {
    err.is_corruption()
        && matches!(
            err,
            ReadError::Section { kind: k, reason: SegmentCorruption::Fst, .. } if *k == kind
        )
}

fn assert_fst_corruption<T: Debug>(result: Result<T, ReadError>, kind: SectionKind, what: &str) {
    match result {
        Err(e) if is_fst_corruption(&e, kind) => {}
        other => panic!("{what}: expected the {kind:?} FST's corruption, got {other:?}"),
    }
}

fn read_error(e: SearchError) -> ReadError {
    match e {
        SearchError::Read(e) => e,
        other => panic!("not a read error: {other:?}"),
    }
}

fn request_read_error(e: RequestError) -> ReadError {
    match e {
        RequestError::Read(e) => e,
        other => panic!("not a read error: {other:?}"),
    }
}

/// The ids `query` finds in collection `a` of `snapshot`, sorted: planned over the views' terms (which a `prefix` or
/// `fuzzy` expands over, SPEC §7.1), then run. The read error of whichever step failed.
fn search(snapshot: &Snapshot, query: &Query) -> Result<Vec<String>, ReadError> {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable)?;
    let exec = Execution::new(Pruning::default()).threads(Threads::Current);
    let plan = SearchPlan::with_terms(
        query,
        c.schema(),
        &c.search_statistics(&memtable),
        &exec.terms(&views),
    )
    .map_err(read_error)?;
    let page = views
        .search_with(
            &plan,
            &SearchRequest {
                limit: 100,
                ..SearchRequest::default()
            },
            &exec,
        )
        .map_err(request_read_error)?;
    let mut ids: Vec<_> = page
        .hits
        .iter()
        .map(|h| h.document.id().to_owned())
        .collect();
    ids.sort();
    Ok(ids)
}

/// The text query `text` over every field.
fn text(snapshot: &Snapshot, text: &str) -> Result<Vec<String>, ReadError> {
    let c = snapshot.collection("a").unwrap();
    let query = QueryCompiler::new(c.schema(), &registry())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
        .into_query();
    search(snapshot, &query)
}

/// The ids a relaxed search for `text` returns (SPEC §7.6): every level, the most results a step may ask for (so
/// each level runs), and the `static_rank` fallback (which reads no `TermDict`).
fn relaxed(snapshot: &Snapshot, text: &str) -> Result<Vec<String>, ReadError> {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable)?;
    let compiled = QueryCompiler::new(c.schema(), &registry())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        );
    let relax = RelaxPlan::new(
        &RelaxationConfig::default(),
        &RelaxOptions::default()
            .min_results(*RelaxationConfig::MIN_RESULTS.end())
            .levels(Levels::Default)
            .fallback(Fallback::StaticRank),
    )
    .unwrap();
    let exec = Execution::new(Pruning::default())
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)));
    let request = SearchRequest {
        limit: 100,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let out = views
        .search_relaxed(&compiled, &request, &relax, &exec)
        .map_err(|e| match e {
            RelaxedSearchError::Plan(e) => read_error(e),
            RelaxedSearchError::Request(e) => request_read_error(e),
            other => panic!("not a read error: {other:?}"),
        })?;
    let mut ids: Vec<_> = out
        .hits
        .iter()
        .map(|h| h.hit.document.id().to_owned())
        .collect();
    ids.sort();
    Ok(ids)
}

fn get(snapshot: &Snapshot, id: &str) -> Result<Option<String>, ReadError> {
    let body = schema().field("body").unwrap().id();
    Ok(snapshot
        .collection("a")
        .unwrap()
        .get(id)?
        .map(|d| match d.get(body) {
            Some(Value::String(s)) => s.clone(),
            other => panic!("{id}: body {other:?}"),
        }))
}

// ---- Invariant 1: a commit that looks ids up in a damaged IdMap ----

#[test]
fn a_commit_that_looks_up_ids_in_a_damaged_id_map_fails_and_writes_nothing() {
    let (entry, bytes) = one_segment(41, &DOCS);
    let file = crafted(&[(entry, fst_damaged(&bytes, SectionKind::IdMap))]);
    let mut db = Database::open_on(file.clone(), options(41)).unwrap();
    let seq = db.manifest().seq();
    let segments = db.manifest().collection("a").unwrap().segments().to_vec();
    // Acknowledged writes: an upsert of a committed id, a delete of one, a new id.
    db.put("a", &doc("x01", "alpha zeta"), Durability::Fsync)
        .unwrap();
    db.delete("a", "x03", Durability::Fsync).unwrap();
    db.put("a", &doc("x09", "fresh"), Durability::Fsync)
        .unwrap();

    let assert_commit_fails = |db: &mut Database<SimFile>, what: &str| {
        let before = file.mutations();
        let err = db.commit().unwrap_err();
        assert!(
            matches!(
                &err,
                DatabaseError::ReadSegment { collection, id, source }
                    if collection == "a" && *id == entry.id && is_fst_corruption(source, SectionKind::IdMap)
            ),
            "{what}: {err:?}"
        );
        assert!(err.is_corruption(), "{what}: {}", chain(&err));
        assert_eq!(
            file.mutations(),
            before,
            "{what}: the failed commit wrote nothing"
        );
        assert_eq!(db.manifest().seq(), seq, "{what}");
        assert_eq!(
            db.manifest().collection("a").unwrap().segments(),
            &segments[..],
            "{what}"
        );
    };
    for attempt in ["first commit", "second commit"] {
        assert_commit_fails(&mut db, attempt);
    }
    // Usable, not poisoned: the memtable's ids read from it; an id only the segment has needs the IdMap. A search
    // sees which segment copies the memtable hides through the IdMap, so it fails too rather than show the old `x01`.
    let snapshot = db.snapshot();
    assert_eq!(
        get(&snapshot, "x01").unwrap().as_deref(),
        Some("alpha zeta")
    );
    assert_eq!(get(&snapshot, "x03").unwrap(), None);
    assert_eq!(get(&snapshot, "x09").unwrap().as_deref(), Some("fresh"));
    assert_fst_corruption(get(&snapshot, "x02"), SectionKind::IdMap, "get x02");
    assert_fst_corruption(text(&snapshot, "alpha"), SectionKind::IdMap, "search");
    db.put("a", &doc("x10", "later"), Durability::Fsync)
        .unwrap();
    assert_commit_fails(&mut db, "commit after another write");
    drop((snapshot, db));

    // Every write was acknowledged, none committed: a reopen replays them all, and the commit fails as before.
    let db = Database::open_on(file.clone(), options(41)).unwrap();
    let snapshot = db.snapshot();
    assert_eq!(
        get(&snapshot, "x01").unwrap().as_deref(),
        Some("alpha zeta")
    );
    assert_eq!(get(&snapshot, "x03").unwrap(), None);
    assert_eq!(get(&snapshot, "x09").unwrap().as_deref(), Some("fresh"));
    assert_eq!(get(&snapshot, "x10").unwrap().as_deref(), Some("later"));
    let mut db = db;
    drop(snapshot);
    assert_commit_fails(&mut db, "commit after a reopen");
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert_eq!(
        get(&reader.snapshot(), "x09").unwrap().as_deref(),
        Some("fresh")
    );
    assert!(reader.verify().unwrap_err().is_corruption());
}

// ---- Invariant 2: a schema evolution reopens segments without checking their FSTs ----

#[test]
fn evolving_a_collection_keeps_a_damaged_fst_a_corruption_at_its_first_use() {
    let (entry, bytes) = one_segment(42, &DOCS);
    let mut proposed = SchemaBuilder::new("a");
    for f in schema().fields() {
        proposed = proposed.field(f.name(), f.kind().clone());
    }
    let proposed = proposed
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    for kind in [SectionKind::TermDict, SectionKind::IdMap] {
        let file = crafted(&[(entry, fst_damaged(&bytes, kind))]);
        let mut db = Database::open_on(file.clone(), options(42)).unwrap();
        let seq = db.manifest().seq();
        let evolved = db
            .evolve_collection(&proposed)
            .unwrap_or_else(|e| panic!("{kind:?}: the evolution failed: {e:?}"));
        assert!(evolved > seq, "{kind:?}");
        let check = |snapshot: &Snapshot, what: &str| {
            assert!(
                snapshot
                    .collection("a")
                    .unwrap()
                    .schema()
                    .field("extra")
                    .is_some()
            );
            for attempt in ["first", "second"] {
                let what = format!("{kind:?}, {what}, {attempt} use");
                if kind == SectionKind::TermDict {
                    assert_fst_corruption(text(snapshot, "alpha"), kind, &what);
                    assert_eq!(
                        get(snapshot, "x02").unwrap().as_deref(),
                        Some("gamma alpha")
                    );
                } else {
                    assert_fst_corruption(get(snapshot, "x02"), kind, &what);
                    assert_eq!(text(snapshot, "omega").unwrap(), ["x03"]);
                }
            }
        };
        check(&db.snapshot(), "evolved");
        drop(db);
        let db = Database::open_on(file.clone(), options(42)).unwrap();
        assert_eq!(db.manifest().seq(), evolved, "{kind:?}");
        check(&db.snapshot(), "reopened");
        drop(db);
        let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
        check(&reader.snapshot(), "read-only");
        assert!(reader.verify().unwrap_err().is_corruption(), "{kind:?}");
    }
}

// ---- Invariant 3: every query that streams a damaged TermDict ----

#[test]
fn queries_that_stream_a_damaged_term_dict_are_a_corruption() {
    let body = schema().field("body").unwrap().id();
    let prefix = Query::Prefix(PrefixQuery {
        field: body,
        prefix: "alph".into(),
        max_expansions: 50,
    });
    let fuzzy = Query::Fuzzy(FuzzyQuery {
        field: body,
        term: "alpah".into(),
        distance: 1,
        max_expansions: 50,
    });
    let (entry, bytes) = one_segment(43, &DOCS);
    // The harness on the sound segment: each query finds what it should. A relaxed search asks for more results than
    // there are documents, so it runs every level and the fallback fills its page with every document: on the
    // damaged segment below, an answer instead of an error would come from a step that hid the corruption.
    let sound = Database::open_on(crafted(&[(entry, bytes.clone())]), options(43)).unwrap();
    let snapshot = sound.snapshot();
    assert_eq!(search(&snapshot, &prefix).unwrap(), ["x01", "x02", "x04"]);
    assert_eq!(search(&snapshot, &fuzzy).unwrap(), ["x01", "x02"]);
    for q in ["alpha", "alpah", "alph", "alpha nowhere", "qqqqqqqq"] {
        assert_eq!(
            relaxed(&snapshot, q).unwrap(),
            ["x01", "x02", "x03", "x04"],
            "{q:?}"
        );
    }
    drop((snapshot, sound));

    let file = crafted(&[(entry, fst_damaged(&bytes, SectionKind::TermDict))]);
    let db = Database::open_on(file, options(43)).unwrap();
    let kind = SectionKind::TermDict;
    for attempt in ["first", "second"] {
        let snapshot = db.snapshot();
        assert_fst_corruption(
            search(&snapshot, &prefix),
            kind,
            &format!("prefix, {attempt}"),
        );
        assert_fst_corruption(
            search(&snapshot, &fuzzy),
            kind,
            &format!("fuzzy, {attempt}"),
        );
        for q in ["alpha", "alpah", "alph", "alpha nowhere", "qqqqqqqq"] {
            assert_fst_corruption(
                relaxed(&snapshot, q),
                kind,
                &format!("relaxed {q:?}, {attempt}"),
            );
        }
    }
    // An id lookup does not read the TermDict.
    assert_eq!(
        get(&db.snapshot(), "x04").unwrap().as_deref(),
        Some("alphabet soup")
    );
}

// ---- Invariant 4: a background merge of a damaged input ----

/// A database whose collection `a` has two segments, the first with its FST of `kind` damaged, after a merge step
/// that planned them together: the merge failed as that FST's corruption, wrote and committed nothing, and is not
/// planned again. Returns the database, its file and the first segment's entry.
fn failed_merge(kind: SectionKind, seeds: [u64; 3]) -> (Database<SimFile>, SimFile, SegmentEntry) {
    let (first, first_bytes) = one_segment(seeds[0], &DOCS);
    let (second, second_bytes) = one_segment(seeds[1], &[("y1", "alpha omega"), ("y2", "beta")]);
    assert_ne!(first.id, second.id);
    let file = crafted(&[
        (first, fst_damaged(&first_bytes, kind)),
        (second, second_bytes),
    ]);
    let mut db = Database::open_on(file.clone(), options(seeds[2])).unwrap();
    let segments = db.manifest().collection("a").unwrap().segments().to_vec();
    let seq = db.manifest().seq();
    let before = file.mutations();
    // Steps, not `finish_merges`, which would never return if a failed merge were planned again.
    let outcomes = db.merge_step().unwrap();
    assert!(
        matches!(
            &outcomes[..],
            [MergeOutcome::Failed { inputs, error: MergeError::Read { segment, source }, .. }]
                if inputs.len() == 2 && *segment == first.id.get() && is_fst_corruption(source, kind)
        ),
        "{kind:?}: {outcomes:?}"
    );
    assert_eq!(
        file.mutations(),
        before,
        "{kind:?}: the failed merge wrote nothing"
    );
    assert_eq!(db.manifest().seq(), seq, "{kind:?}");
    assert_eq!(
        db.manifest().collection("a").unwrap().segments(),
        &segments[..],
        "{kind:?}"
    );
    assert!(
        db.merge_step().unwrap().is_empty(),
        "{kind:?}: planned again"
    );
    (db, file, first)
}

#[test]
fn a_merge_of_an_input_with_a_damaged_term_dict_fails_and_commits_nothing() {
    let (mut db, _, _) = failed_merge(SectionKind::TermDict, [44, 45, 46]);
    // Writes go on (their commit reads the IdMaps, which are sound); the damage is still found by its readers.
    db.put("a", &doc("z", "delta"), Durability::Fsync).unwrap();
    db.commit().unwrap();
    assert_eq!(
        get(&db.snapshot(), "x03").unwrap().as_deref(),
        Some("delta omega")
    );
    assert_fst_corruption(
        text(&db.snapshot(), "delta"),
        SectionKind::TermDict,
        "search",
    );
}

/// A merge never looks ids up in its inputs, and the merged segment's `IdMap` is rebuilt from the rows: it checks
/// every FST of each input before it copies it, so a damaged `IdMap` is reported, not silently replaced.
#[test]
fn a_merge_of_an_input_with_a_damaged_id_map_fails_and_commits_nothing() {
    let (db, file, first) = failed_merge(SectionKind::IdMap, [47, 48, 49]);
    // The damage is still found by its readers; what does not read the IdMap still works.
    assert_fst_corruption(get(&db.snapshot(), "x01"), SectionKind::IdMap, "get");
    assert_eq!(text(&db.snapshot(), "omega").unwrap(), ["x03", "y1"]);
    drop(db);
    let error = ReadOnlyDatabase::open_on(file, &registry())
        .unwrap()
        .verify()
        .unwrap_err();
    assert!(
        matches!(&error, DatabaseError::OpenSegment { id, .. } if *id == first.id),
        "{}",
        chain(&error)
    );
    assert!(error.is_corruption(), "{}", chain(&error));
}

// ---- Invariant 5: a refresh checks what it takes in ----

/// Commits `segment` (entry, bytes) into collection `a` of the container in `file` as one more segment, as a writer's
/// commit would: a Segment frame with a valid CRC, then a manifest that adds it to the committed one.
fn commit_another(file: &SimFile, (entry, bytes): (SegmentEntry, Vec<u8>)) {
    let mut c = Container::open_on(file.clone(), Mode::ReadWrite).unwrap();
    let sb = *c.superblock();
    let base =
        Manifest::decode(&c.read_frame(sb.manifest_off, usize::MAX).unwrap().payload).unwrap();
    let f = c
        .append(FrameKind::Segment, &bytes, Compression::None)
        .unwrap();
    let added = SegmentEntry {
        size: bytes.len() as u64,
        location: Location::Frame {
            offset: f.offset,
            len: f.len,
        },
        tombstones: None,
        ..entry
    };
    c.sync().unwrap();
    let wal_start = c.end();
    let mut diff = ManifestDiff {
        wal_start: Some(wal_start),
        ..ManifestDiff::default()
    };
    diff.collections.insert(
        "a".into(),
        CollectionDiff::Change(CollectionChange {
            added: vec![added],
            ..CollectionChange::default()
        }),
    );
    let next = base.apply(&diff).unwrap();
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
}

#[test]
fn a_refresh_checks_the_fsts_of_the_segments_it_takes_in() {
    let (first, first_bytes) = one_segment(41, &[("x01", "alpha beta")]);
    let (second, second_bytes) = one_segment(42, &[("y01", "gamma alpha")]);
    assert_ne!(first.id, second.id);

    // Control: a sound segment committed after the reader opened is taken in, and found.
    let file = crafted(&[(first, first_bytes.clone())]);
    let reader = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
    commit_another(&file, (second, second_bytes.clone()));
    reader.refresh().unwrap();
    assert_eq!(text(&reader.snapshot(), "alpha").unwrap(), ["x01", "y01"]);

    for kind in [SectionKind::TermDict, SectionKind::IdMap] {
        let file = crafted(&[(first, first_bytes.clone())]);
        let reader = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
        assert_eq!(text(&reader.snapshot(), "alpha").unwrap(), ["x01"]);
        commit_another(&file, (second, fst_damaged(&second_bytes, kind)));
        let error = reader.refresh().unwrap_err();
        assert!(
            matches!(&error, DatabaseError::OpenSegment { id, source, .. }
                if *id == second.id && is_fst_corruption(source, kind)),
            "{kind:?}: {}",
            chain(&error)
        );
        assert!(error.is_corruption(), "{kind:?}: {}", chain(&error));
        // A fresh open of the same bytes is an open: it leaves the FSTs to their first use, and succeeds.
        ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    }
}

// ---- Invariant 6: values that are not ranks or distinct docids (ROADMAP 15.2.44) ----

/// `bytes` with the FST of `kind` rebuilt with its values edited by `edit` (same keys, so a valid structure), spliced
/// in place (the rebuild must keep the payload's length) behind a recomputed CRC.
fn values_damaged(
    bytes: &[u8],
    kind: SectionKind,
    edit: impl FnOnce(&mut std::collections::BTreeMap<Vec<u8>, u64>),
) -> Vec<u8> {
    let segment = Segment::open(ByteSource::new(bytes.to_vec().into()), &schema()).unwrap();
    let section = segment
        .sections()
        .unwrap()
        .into_iter()
        .find(|s| s.kind == kind)
        .unwrap();
    let start = usize::try_from(section.offset).unwrap();
    let end = start + usize::try_from(section.len).unwrap() - 4;
    let map = fst::Map::new(bytes[start..end].to_vec()).unwrap();
    let mut entries = std::collections::BTreeMap::new();
    let mut stream = map.stream();
    while let Some((k, v)) = fst::Streamer::next(&mut stream) {
        entries.insert(k.to_vec(), v);
    }
    let before = entries.clone();
    edit(&mut entries);
    assert_ne!(entries, before, "{kind:?}: the edit changed nothing");
    let payload = fst::Map::from_iter(entries)
        .unwrap()
        .into_fst()
        .into_inner();
    assert_eq!(
        payload.len(),
        end - start,
        "{kind:?}: the rebuild changed the length"
    );
    let mut edited = bytes.to_vec();
    edited[start..end].copy_from_slice(&payload);
    let crc = crc32c(&edited[start..end]);
    edited[end..end + 4].copy_from_slice(&crc.to_le_bytes());
    edited
}

/// The value check's error (SPEC §5.3.1, §5.3.6): the same before and after ROADMAP 15.2.44.
fn bad_value(kind: SectionKind, field: u32) -> ReadError {
    ReadError::Section {
        kind,
        field,
        position: 0,
        reason: SegmentCorruption::Invalid {
            what: "an FST value other than the term's rank or a distinct docid",
        },
    }
}

/// Through a database, an FST whose structure is valid but whose values break the rule: a `TermDict` with two ranks
/// swapped (decided by the structure pass since ROADMAP 15.2.44, without a stream) makes every query that reads it
/// exactly the value error, at every use, while ids still read; an `IdMap` with a docid repeated makes every id
/// lookup, and a commit that looks ids up, exactly that error, while queries without memtable writes still run.
#[test]
fn fst_values_that_break_the_rule_are_the_value_error_at_every_use() {
    let (entry, bytes) = one_segment(44, &DOCS);
    let body = schema().field("body").unwrap().id();
    let prefix = Query::Prefix(PrefixQuery {
        field: body,
        prefix: "alph".into(),
        max_expansions: 50,
    });

    let dict = values_damaged(&bytes, SectionKind::TermDict, |e| {
        let keys: Vec<Vec<u8>> = e.keys().cloned().collect();
        let (a, b) = (e[&keys[1]], e[&keys[2]]);
        e.insert(keys[1].clone(), b);
        e.insert(keys[2].clone(), a);
    });
    let want = bad_value(SectionKind::TermDict, body.get());
    let file = crafted(&[(entry, dict)]);
    let db = Database::open_on(file.clone(), options(44)).unwrap();
    for attempt in ["first", "second"] {
        let snapshot = db.snapshot();
        assert_eq!(
            text(&snapshot, "alpha"),
            Err(want.clone()),
            "text, {attempt}"
        );
        assert_eq!(
            search(&snapshot, &prefix),
            Err(want.clone()),
            "prefix, {attempt}"
        );
        assert_eq!(
            relaxed(&snapshot, "alpah"),
            Err(want.clone()),
            "relaxed, {attempt}"
        );
        assert_eq!(
            get(&snapshot, "x04").unwrap().as_deref(),
            Some("alphabet soup")
        );
    }
    drop(db);
    let reader = ReadOnlyDatabase::open_on(file, &registry()).unwrap();
    assert_eq!(text(&reader.snapshot(), "omega"), Err(want.clone()));
    assert!(reader.verify().unwrap_err().is_corruption());

    // `x02` takes `x01`'s docid: four ids, four documents, a repeat (and docid 1 never met).
    let ids = values_damaged(&bytes, SectionKind::IdMap, |e| {
        let first = e[&b"x01"[..]];
        e.insert(b"x02".to_vec(), first);
    });
    let want = bad_value(SectionKind::IdMap, persia_engine::segment::SEGMENT_FIELD);
    let file = crafted(&[(entry, ids)]);
    let mut db = Database::open_on(file.clone(), options(44)).unwrap();
    for id in ["x03", "x02", "absent"] {
        assert_eq!(get(&db.snapshot(), id), Err(want.clone()), "get {id}");
    }
    assert_eq!(text(&db.snapshot(), "omega").unwrap(), ["x03"]);
    let seq = db.manifest().seq();
    db.put("a", &doc("x09", "fresh"), Durability::Fsync)
        .unwrap();
    for attempt in ["first", "second"] {
        let before = file.mutations();
        match db.commit() {
            Err(DatabaseError::ReadSegment { id, source, .. })
                if id == entry.id && source == want => {}
            other => panic!("commit, {attempt}: expected the IdMap's value error, got {other:?}"),
        }
        assert_eq!(file.mutations(), before, "commit, {attempt}: wrote nothing");
        assert_eq!(db.manifest().seq(), seq);
    }
    assert_eq!(
        get(&db.snapshot(), "x09").unwrap().as_deref(),
        Some("fresh")
    );
}
