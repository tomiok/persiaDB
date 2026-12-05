//! When an FST is checked (ROADMAP 15.2.13, ADR-0072), counted by `persia_engine::search::counters::fst_checks`
//! (`test-hooks` only; thread-local, so every step here runs on the calling thread: searches on `Threads::Current`,
//! merges inline).
//!
//! Invariants:
//! 1. A database's open checks no FST; the first search of a field checks its `TermDict` in each segment, once: a
//!    second search checks nothing.
//! 2. A segment the database publishes after its open is checked when it is published, so the first search after it
//!    checks nothing: a flush's (`commit`), a merge's (`merge_step`).
//! 3. A schema evolution's reopen keeps the checks the segments ran: a search after it checks nothing more than one
//!    before it would have.

#![cfg(feature = "test-hooks")]
#![allow(clippy::unwrap_used, missing_docs)]

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    Database, DatabaseOptions, Execution, ManualClock, SearchRequest, SegmentIds, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{DefaultFields, QueryCompiler, QueryLimits};
use persia_engine::schema::{
    CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::search::test_hooks as counters;
use persia_engine::search::{Pruning, SearchPlan};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

fn schema() -> CollectionSchema {
    SchemaBuilder::new("a")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

/// Merges of `merge` segments, inline (no merge thread), so a merge's publish runs on the calling thread.
fn options(merge: usize) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: merge,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..DatabaseOptions::default()
    }
}

/// Puts `n` documents with ids `<prefix><i>`, then commits them into one segment.
fn commit_batch(db: &mut Database<SimFile>, prefix: &str, n: usize) {
    let body = schema().field("body").unwrap().id();
    for i in 0..n {
        let text = format!("alpha word{} common", i % 7);
        let doc = Document::new(format!("{prefix}{i}")).with(body, Value::String(text));
        db.put("a", &doc, Durability::Buffered).unwrap();
    }
    db.commit().unwrap();
}

/// How many hits `text` finds in collection `a`, searched on the calling thread.
fn search(snapshot: &Snapshot, text: &str) -> usize {
    let c = snapshot.collection("a").unwrap();
    let query = QueryCompiler::new(c.schema(), &AnalyzerRegistry::builtin())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
        .into_query();
    let memtable = c.memtable();
    let plan = SearchPlan::new(&query, c.schema(), &c.search_statistics(&memtable)).unwrap();
    let exec = Execution::new(Pruning::default()).threads(Threads::Current);
    let request = SearchRequest {
        limit: 1000,
        ..SearchRequest::default()
    };
    c.views(&memtable)
        .unwrap()
        .search_with(&plan, &request, &exec)
        .unwrap()
        .hits
        .len()
}

/// The FST checks `f` ran on this thread.
fn checks(f: impl FnOnce()) -> u64 {
    counters::reset();
    f();
    counters::snapshot().fst_checks
}

#[test]
fn an_open_checks_no_fst_and_a_field_is_checked_once_at_its_first_search() {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options(10)).unwrap();
    db.create_collection(schema()).unwrap();
    for s in 0..3 {
        commit_batch(&mut db, &format!("s{s}-"), 20);
    }
    drop(db);
    let mut opened = None;
    assert_eq!(
        checks(|| opened = Some(Database::open_on(file, options(10)).unwrap())),
        0,
        "the open"
    );
    let db = opened.unwrap();
    assert_eq!(db.snapshot().collection("a").unwrap().segments().len(), 3);
    // One `TermDict` (the only field) per segment.
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "alpha"), 60)),
        3
    );
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "common"), 60)),
        0
    );
    // The `IdMap`s, at the first id lookup that reaches them: a lookup goes from the newest segment to the one holding
    // the id, here the oldest.
    let get = || {
        let snapshot = db.snapshot();
        assert!(
            snapshot
                .collection("a")
                .unwrap()
                .get("s0-3")
                .unwrap()
                .is_some()
        );
    };
    assert_eq!(checks(get), 3);
    assert_eq!(checks(get), 0);
}

#[test]
fn a_published_segment_is_checked_when_it_is_published() {
    let mut db = Database::create_on(SimFile::new(), [1; 16], options(2)).unwrap();
    db.create_collection(schema()).unwrap();
    // A flush's segment: its `TermDict` and `IdMap`, at the commit.
    assert_eq!(checks(|| commit_batch(&mut db, "a-", 20)), 2);
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "alpha"), 20)),
        0
    );
    commit_batch(&mut db, "b-", 20);
    assert_eq!(db.snapshot().collection("a").unwrap().segments().len(), 2);
    // A merge's segment: its inputs' FSTs (already checked, at their commits) and the output's, checked by the
    // merge's verifying open and again at its publish (ADR-0072 Consequences: the output is checked twice).
    let merged = checks(|| assert!(!db.merge_step().unwrap().is_empty()));
    assert!(
        merged >= 2,
        "the merged segment's FSTs were checked: {merged}"
    );
    assert_eq!(db.snapshot().collection("a").unwrap().segments().len(), 1);
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "alpha"), 40)),
        0
    );
}

#[test]
fn an_evolution_keeps_the_checks_its_segments_ran() {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options(10)).unwrap();
    db.create_collection(schema()).unwrap();
    commit_batch(&mut db, "a-", 20);
    commit_batch(&mut db, "b-", 20);
    drop(db);
    let mut db = Database::open_on(file, options(10)).unwrap();
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "alpha"), 40)),
        2
    );
    let proposed = SchemaBuilder::new("a")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    db.evolve_collection(&proposed).unwrap();
    // The `TermDict`s were checked before the evolution: not again. The `IdMap`s were not: their first use checks
    // them, as it would have without the evolution.
    assert_eq!(
        checks(|| assert_eq!(search(&db.snapshot(), "alpha"), 40)),
        0
    );
    let get = || {
        let snapshot = db.snapshot();
        assert!(
            snapshot
                .collection("a")
                .unwrap()
                .get("a-3")
                .unwrap()
                .is_some()
        );
    };
    assert_eq!(checks(get), 2);
}
