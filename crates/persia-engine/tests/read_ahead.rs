//! What a database's searches ask their file to read ahead (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended), seen
//! through a `SimFile` that records the ranges it is asked for (it reads nothing ahead itself).
//!
//! Invariants:
//! 1. A search over segments read by ranges whose blocks are not cached asks for blocks ahead. The search after one
//!    that read from the file may still ask (it is planned while reads were missing, and a view whose lists a
//!    threshold prunes never caches them); the search after one that read nothing from the file asks for nothing.
//! 2. The hints change no result: the hits are those the same database returned before it was closed, when its
//!    segments were in memory and nothing was asked for.
//! 3. Every range asked for lies inside the committed frames of the file.
//! 4. A search stopped before its views run asks for nothing on their behalf.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty,
    missing_docs
)]

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CancelToken, Database, DatabaseOptions, Execution, ManualClock, ReadOnlyDatabase,
    SearchRequest, SegmentIds, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{BoolQuery, Query, TermQuery};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::{Projection, Pruning, RequestError, SearchPlan};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

fn schema() -> CollectionSchema {
    let mut text = TextOptions::default();
    text.positions = true;
    SchemaBuilder::new("a")
        .field("body", FieldKind::Text(text))
        .build()
        .unwrap()
}

/// No merge, so every commit stays a segment.
fn options() -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 100,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..DatabaseOptions::default()
    }
}

/// A database of `segments` segments of `docs` documents each (`common w<i % 150> u<i>`), closed: its file.
fn built(segments: usize, docs: usize) -> SimFile {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options()).unwrap();
    db.create_collection(schema()).unwrap();
    let body = schema().field("body").unwrap().id();
    for s in 0..segments {
        for i in 0..docs {
            let text = format!("common w{} u{i}", i % 150);
            let doc = Document::new(format!("s{s}-{i:03}")).with(body, Value::String(text));
            db.put("a", &doc, Durability::Buffered).unwrap();
        }
        db.commit().unwrap();
    }
    drop(db);
    file
}

fn term(t: &str) -> Query {
    let body = schema().field("body").unwrap().id();
    Query::Term(TermQuery {
        field: body,
        term: t.into(),
    })
}

fn both(a: &str, b: &str) -> Query {
    Query::Bool(BoolQuery {
        must: vec![term(a), term(b)],
        ..BoolQuery::default()
    })
}

/// The ids of the first `limit` hits of `query`, read as `projection` says, on the calling thread.
fn hits(
    snapshot: &Snapshot,
    query: &Query,
    projection: Projection,
    exec: &Execution,
) -> Result<Vec<String>, RequestError> {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let plan = SearchPlan::new(query, c.schema(), &c.search_statistics(&memtable)).unwrap();
    let request = SearchRequest {
        limit: 10,
        projection,
        ..SearchRequest::default()
    };
    Ok(c.views(&memtable)
        .unwrap()
        .search_with(&plan, &request, exec)?
        .hits
        .iter()
        .map(|h| h.document.id().to_owned())
        .collect())
}

fn current() -> Execution {
    Execution::new(Pruning::default()).threads(Threads::Current)
}

#[test]
fn a_cold_search_asks_ahead_and_a_warm_one_does_not_and_the_hits_are_the_same() {
    let queries = [
        term("common"),
        term("w77"),
        both("common", "w77"),
        term("absent"),
    ];
    // What the database returned while its segments were in memory (written by the handle): nothing is asked for.
    let file = SimFile::new();
    let expected: Vec<Vec<String>> = {
        let mut db = Database::create_on(file.clone(), [1; 16], options()).unwrap();
        db.create_collection(schema()).unwrap();
        let body = schema().field("body").unwrap().id();
        for s in 0..3 {
            for i in 0..400 {
                let text = format!("common w{} u{i}", i % 150);
                let doc = Document::new(format!("s{s}-{i:03}")).with(body, Value::String(text));
                db.put("a", &doc, Durability::Buffered).unwrap();
            }
            db.commit().unwrap();
        }
        file.record_advice();
        let snapshot = db.snapshot();
        let found = queries
            .iter()
            .map(|q| hits(&snapshot, q, Projection::None, &current()).unwrap())
            .collect();
        assert_eq!(
            file.take_advised(),
            [],
            "segments in memory ask for nothing"
        );
        found
    };
    assert_eq!(expected[0].len(), 10);
    // `w77` is in documents 77, 227 and 377 of each of the three segments.
    assert_eq!(expected[2].len(), 9);
    assert!(expected[3].is_empty());

    let db = Database::open_on(file.clone(), options()).unwrap();
    let end = u64::try_from(file.bytes().len()).unwrap();
    file.take_advised();
    let snapshot = db.snapshot();
    for (i, query) in queries.iter().enumerate() {
        let cold = hits(&snapshot, query, Projection::None, &current()).unwrap();
        assert_eq!(cold, expected[i], "query {i}, cold");
        let asked = file.take_advised();
        for (offset, len) in &asked {
            assert!(
                *len > 0 && *offset >= 12_288 && offset + len <= end,
                "query {i}: {offset}+{len}"
            );
        }
        if i == 0 {
            // The first search read its lists and its ids from the file: both were asked for.
            assert!(asked.len() >= 3, "query {i}: {asked:?}");
        }
        // Again, planned right after a search that read from the file: it reads nothing itself.
        let again = hits(&snapshot, query, Projection::None, &current()).unwrap();
        assert_eq!(again, expected[i], "query {i}, again");
        file.take_advised();
        // And again, after a search that read nothing from the file: nothing is asked for.
        let warm = hits(&snapshot, query, Projection::None, &current()).unwrap();
        assert_eq!(warm, expected[i], "query {i}, warm");
        assert_eq!(file.take_advised(), [], "query {i}: warm");
    }
}

/// The ids of a page are asked for only when the page reads ids alone (projection `none`): another projection reads
/// the documents' rows, which this leaf leaves to their reads.
#[test]
fn only_a_page_of_ids_asks_for_its_ids() {
    // 3 000 ids: the record ends alone are 24 000 bytes, so the `IdList` spans blocks and the open cached only its last.
    let file = built(2, 3_000);
    let asked = |projection: Projection| {
        let db = Database::open_on(file.clone(), options()).unwrap();
        file.record_advice();
        let found = hits(&db.snapshot(), &term("common"), projection, &current()).unwrap();
        assert_eq!(found.len(), 10);
        file.take_advised().len()
    };
    let (ids, rows) = (asked(Projection::None), asked(Projection::All));
    assert!(ids > rows, "{ids} ranges with ids, {rows} with rows");
    assert!(rows > 0, "the lists are asked for either way");
}

/// A search cancelled before its views run fails as it did, and asks for none of their lists: the hint pass comes
/// after the search's first look at its token.
#[test]
fn a_cancelled_search_asks_for_no_lists() {
    let file = built(2, 400);
    let db = Database::open_on(file.clone(), options()).unwrap();
    // The lookups of planning read (and may ask for their records); the views never run.
    let token = CancelToken::new();
    token.cancel();
    let exec = current().cancel(token);
    file.record_advice();
    let snapshot = db.snapshot();
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let plan =
        SearchPlan::new(&term("common"), c.schema(), &c.search_statistics(&memtable)).unwrap();
    file.take_advised();
    let err = c
        .views(&memtable)
        .unwrap()
        .search_with(&plan, &SearchRequest::default(), &exec)
        .unwrap_err();
    assert!(matches!(err, RequestError::Interrupted(_)), "{err:?}");
    assert_eq!(file.take_advised(), []);
    // The plan still holds its hint: the search that does run its views asks.
    let found = c
        .views(&memtable)
        .unwrap()
        .search_with(&plan, &SearchRequest::default(), &current())
        .unwrap();
    assert!(!found.hits.is_empty());
    assert!(!file.take_advised().is_empty());
}

/// The ranges an open of `file` asks for, by `open` (which opens it and may drop the handle).
fn asked_by_open(file: &SimFile, open: impl FnOnce(SimFile)) -> Vec<(u64, u64)> {
    file.record_advice();
    open(file.clone());
    file.take_advised()
}

/// An open asks for every segment frame's header (24 bytes) and footer tail (the payload's last 4 096 bytes) before it
/// reads the first segment, then, segment by segment, for what each open reads; read-write and read-only alike.
#[test]
fn an_open_asks_for_every_segments_header_and_footer_first() {
    let segments = 3;
    let file = built(segments, 400);
    let end = u64::try_from(file.bytes().len()).unwrap();
    let read_write = asked_by_open(&file, |f| drop(Database::open_on(f, options()).unwrap()));
    let read_only = asked_by_open(&file, |f| {
        drop(ReadOnlyDatabase::open_on(f, &AnalyzerRegistry::builtin()).unwrap());
    });
    assert_eq!(read_write, read_only, "both opens read the same ranges");
    let asked = read_write;
    // Header and tail of each segment, in the manifest's order (the order they were committed in, so by offset).
    let (first, rest) = asked.split_at(2 * segments);
    let mut frames = Vec::new();
    for pair in first.chunks(2) {
        let [(header, 24), (tail, 4096)] = pair else {
            panic!("not a header and a footer tail: {pair:?}");
        };
        assert!(*header >= 12_288 && header % 8 == 0, "{header}");
        // The payload starts after the 24-byte header and ends with the tail.
        frames.push(header + 24..tail + 4096);
    }
    assert!(
        frames.windows(2).all(|w| w[0].end <= w[1].start),
        "{frames:?}"
    );
    // Then each segment's own hints, a segment at a time, each inside its frame's payload.
    assert!(rest.len() >= segments * 10, "{} ranges", rest.len());
    let mut at = 0;
    for (offset, len) in rest {
        assert!(*len > 0 && offset + len <= end);
        while !(frames[at].start <= *offset && offset + len <= frames[at].end) {
            at += 1;
            assert!(at < segments, "{offset}+{len} is in no later segment");
        }
    }
    assert_eq!(at, segments - 1, "every segment asked");
}

/// A database created on an empty file, and one reopened with nothing committed, have no segment to ask for.
#[test]
fn an_open_without_segments_asks_for_nothing() {
    let file = SimFile::new();
    file.record_advice();
    let mut db = Database::create_on(file.clone(), [1; 16], options()).unwrap();
    db.create_collection(schema()).unwrap();
    drop(db);
    drop(Database::open_on(file.clone(), options()).unwrap());
    assert_eq!(file.take_advised(), []);
}

/// A search that was told nothing (its plan's lookups were answered by the statistics, and no search had read from the
/// file) still counts its views' own misses: its lists are read with no hint, and its page's ids are asked for.
#[test]
fn a_view_that_reads_from_the_file_asks_for_the_pages_ids() {
    // 3 000 ids per segment: the `IdList` spans blocks, and the open cached only its last.
    let file = built(2, 3_000);
    let db = Database::open_on(file.clone(), options()).unwrap();
    let snapshot = db.snapshot();
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let plan = |query: &Query| {
        SearchPlan::new(query, c.schema(), &c.search_statistics(&memtable)).unwrap()
    };
    // The first plan's lookups read the term's records from the file; it never runs. The second finds them in the
    // statistics: it reads nothing, and nothing has told the statistics of a search that did.
    drop(plan(&term("common")));
    let told_nothing = plan(&term("common"));
    file.record_advice();
    let request = SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let found = c
        .views(&memtable)
        .unwrap()
        .search_with(&told_nothing, &request, &current())
        .unwrap();
    assert_eq!(found.hits.len(), 10);
    // Its lists were read cold with no hint for them; what was asked for is the page's ids.
    let asked = file.take_advised();
    assert!(!asked.is_empty(), "the views' misses were not counted");
    assert!(
        asked.len() <= 2 * 10 * 2,
        "{} ranges for ten ids",
        asked.len()
    );
}

/// ROADMAP 15.2.56: a commit's new segment is held in memory until the database is reopened, so a read of it that
/// misses the block cache reads no source. Alone, it opens no gate: its own search asks for nothing, and the plan
/// after it was told of no read from the file, so its lookup reads the first segment's record before it asks for
/// the other's (a plan that had been told would ask for both before reading either).
#[test]
fn a_miss_on_a_segment_in_memory_alone_asks_for_nothing() {
    let file = built(2, 3_000);
    let mut db = Database::open_on(file.clone(), options()).unwrap();
    let body = schema().field("body").unwrap().id();
    for i in 0..3_000 {
        let text = format!("common fresh w{} u{i}", i % 150);
        let doc = Document::new(format!("new-{i:04}")).with(body, Value::String(text));
        db.put("a", &doc, Durability::Buffered).unwrap();
    }
    db.commit().unwrap();
    let snapshot = db.snapshot();
    let c = snapshot.collection("a").unwrap();
    assert_eq!(c.segments().len(), 3, "two read by ranges and the new one");

    // Only the new segment has `fresh`: the two on the file are asked whether they do (their FSTs are checked, no
    // block is read), and every block this search reads is decoded from memory.
    file.record_advice();
    let found = hits(&snapshot, &term("fresh"), Projection::None, &current()).unwrap();
    assert_eq!(found.len(), 10);
    assert!(found.iter().all(|id| id.starts_with("new-")), "{found:?}");
    assert_eq!(file.take_advised(), [], "a miss in memory asked the file");

    // The next plan looks `common` up in all three. It was told nothing, so it reads the first segment's record,
    // which misses, and only then asks for the second's: one range, not the two a told plan asks for at once.
    let memtable = c.memtable();
    drop(SearchPlan::new(&term("common"), c.schema(), &c.search_statistics(&memtable)).unwrap());
    let asked = file.take_advised();
    assert_eq!(asked.len(), 1, "asked for {asked:?}");
}
