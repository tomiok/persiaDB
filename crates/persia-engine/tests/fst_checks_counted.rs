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
//! 4. to 6. A merge's publish (ROADMAP 15.2.47): see its section.
//! 7. A segment read by ranges (ROADMAP 15.2.43): an evolution's reopen reads no kept range and keeps the checks.

#![cfg(feature = "test-hooks")]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    missing_docs
)]

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    Database, DatabaseOptions, Execution, ManualClock, MergeOutcome, SearchRequest, SegmentIds,
    Snapshot, Threads,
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
    options_with(merge, 0)
}

/// Merges of `merge` segments on `threads` merge threads (0: inline).
fn options_with(merge: usize, threads: usize) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: merge,
                ..MergePolicy::default()
            },
            threads,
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
    // A merge's segment: its inputs' FSTs were checked at their commits, and the output's two (its `TermDict` and its
    // `IdMap`) by the merge's verifying open, once: the publish takes that instance, whose checks it keeps (ROADMAP
    // 15.2.47).
    let merged = checks(|| assert!(!db.merge_step().unwrap().is_empty()));
    assert_eq!(merged, 2, "the merged segment's FSTs, each checked once");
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

// ---- A merge's publish (ROADMAP 15.2.47) ----
//
// 4. A merge checks each FST of its output exactly once, in the worker's verifying open; the publish (`release_merge`
//    here, which commits a held merge) checks none: it takes that verified instance. The output's FSTs are one
//    `TermDict` per indexed field its documents give terms to, plus its `IdMap`. Inputs a reopen left unchecked are
//    checked by the merge too (each of their FSTs once), and nothing else.
// 5. That holds whatever the deletions: committed before the plan (the output leaves those documents, and a field
//    only they filled, out), or while the merge ran (caught up with a sidecar on the output, whose FSTs still hold
//    those documents' terms). The first search and `get` after the publish check nothing.
// 6. A merge whose documents were all deleted while it ran publishes no segment, and checks nothing beyond what its
//    worker's verify did.

/// `m`: two text fields, a keyword, a text field no document fills (no `TermDict`) and a numeric column (no FST).
fn multi_schema() -> CollectionSchema {
    SchemaBuilder::new("m")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("tag", FieldKind::Keyword(KeywordOptions::default()))
        .field("notes", FieldKind::Text(TextOptions::default()))
        .field("price", FieldKind::F64 { stored: true })
        .build()
        .unwrap()
}

/// One document of `m`; `title` only when given.
#[derive(Debug, Clone, Copy)]
struct Row {
    id: &'static str,
    title: Option<&'static str>,
    body: &'static str,
    tag: &'static str,
}

const fn row(
    id: &'static str,
    title: Option<&'static str>,
    body: &'static str,
    tag: &'static str,
) -> Row {
    Row {
        id,
        title,
        body,
        tag,
    }
}

impl Row {
    fn document(&self) -> Document {
        let schema = multi_schema();
        let field = |name| schema.field(name).unwrap().id();
        let price = f64::from(u32::try_from(self.body.len()).unwrap());
        let doc = Document::new(self.id)
            .with(field("body"), Value::String(self.body.into()))
            .with(field("tag"), Value::String(self.tag.into()))
            .with(field("price"), Value::F64(price));
        match self.title {
            Some(title) => doc.with(field("title"), Value::String(title.into())),
            None => doc,
        }
    }
}

const SEGMENT_A: &[Row] = &[
    row("a0", Some("red fox"), "alpha one", "x"),
    row("a1", None, "alpha two", "y"),
];
const SEGMENT_B: &[Row] = &[
    row("b0", Some("blue fox"), "beta three", "x"),
    row("b1", None, "alpha beta", "z"),
];
const SEGMENT_C: &[Row] = &[row("c0", None, "gamma alpha", "y")];

/// What a merge of `segments` is given, and the FSTs it must check.
#[derive(Debug)]
struct Shape {
    name: &'static str,
    /// One committed segment each, oldest first.
    segments: &'static [&'static [Row]],
    /// Deleted (and committed) before the merge is planned.
    deleted_first: &'static [&'static str],
    /// `segments_per_merge`: every case merges all its segments in one plan.
    merge: usize,
    /// The output's FSTs: a `TermDict` per field its live documents fill, and the `IdMap`.
    output: u64,
    /// The FSTs of all the inputs together, which a merge of inputs no search has reached checks too.
    inputs: u64,
}

const SHAPES: &[Shape] = &[
    Shape {
        name: "two segments, every field",
        segments: &[SEGMENT_A, SEGMENT_B],
        deleted_first: &[],
        merge: 2,
        // `title`, `body`, `tag`, `IdMap`; `notes` has no terms, `price` is a column.
        output: 4,
        inputs: 4 + 4,
    },
    Shape {
        name: "three segments",
        segments: &[SEGMENT_A, SEGMENT_B, SEGMENT_C],
        deleted_first: &[],
        merge: 3,
        output: 4,
        // `SEGMENT_C` has no `title`.
        inputs: 4 + 4 + 3,
    },
    Shape {
        name: "inputs with deletions, the only titled documents deleted",
        segments: &[SEGMENT_A, SEGMENT_B],
        deleted_first: &["a0", "b0"],
        merge: 2,
        // No live document has a `title`: the output has no `TermDict` for it.
        output: 3,
        // The inputs still hold the deleted documents' terms.
        inputs: 4 + 4,
    },
    Shape {
        name: "inputs with deletions, every field still filled",
        segments: &[SEGMENT_A, SEGMENT_B, SEGMENT_C],
        deleted_first: &["a1", "b1"],
        merge: 3,
        output: 4,
        inputs: 4 + 4 + 3,
    },
];

impl Shape {
    fn rows(&self) -> impl Iterator<Item = &'static Row> + '_ {
        self.segments.iter().flat_map(|s| s.iter())
    }

    fn live(&self) -> Vec<&'static str> {
        self.rows()
            .map(|r| r.id)
            .filter(|id| !self.deleted_first.contains(id))
            .collect()
    }

    /// A database on `file` with `shape`'s segments and deletions committed.
    fn build(&self, file: &SimFile, threads: usize) -> Database<SimFile> {
        let mut db =
            Database::create_on(file.clone(), [1; 16], options_with(self.merge, threads)).unwrap();
        db.create_collection(multi_schema()).unwrap();
        for segment in self.segments {
            for r in *segment {
                db.put("m", &r.document(), Durability::Buffered).unwrap();
            }
            db.commit().unwrap();
        }
        if !self.deleted_first.is_empty() {
            for id in self.deleted_first {
                db.delete("m", id, Durability::Buffered).unwrap();
            }
            db.commit().unwrap();
        }
        db
    }
}

/// The hits of `text` in collection `m`, by id, searched on the calling thread.
fn hits_in(snapshot: &Snapshot, text: &str) -> Vec<String> {
    let c = snapshot.collection("m").unwrap();
    let query = c
        .compiler()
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
    let mut ids: Vec<String> = c
        .views(&memtable)
        .unwrap()
        .search_with(&plan, &request, &exec)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.document.id().to_owned())
        .collect();
    ids.sort();
    ids
}

/// The queries a reader of `m` runs after a publish: each text field, and the keyword.
const PROBES: [&str; 6] = ["alpha", "beta", "title:fox", "tag:x", "tag:y", "tag:z"];

/// What a reader sees of `m`: the hits of each probe, and which of `ids` `get` finds.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    hits: Vec<(&'static str, Vec<String>)>,
    found: Vec<String>,
}

fn seen(snapshot: &Snapshot, ids: &[&str]) -> Seen {
    let c = snapshot.collection("m").unwrap();
    Seen {
        hits: PROBES.iter().map(|q| (*q, hits_in(snapshot, q))).collect(),
        found: ids
            .iter()
            .filter(|id| c.get(id).unwrap().is_some())
            .map(|id| (*id).to_owned())
            .collect(),
    }
}

/// [`seen`] as the documents `rows` would give it: the probes' hits among the `live` ids.
fn expected_seen(rows: &[&Row], live: &[&str], ids: &[&str]) -> Seen {
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| live.contains(&r.id))
        .collect();
    let matching = |pred: &dyn Fn(&Row) -> bool| {
        let mut ids: Vec<String> = live
            .iter()
            .filter(|r| pred(r))
            .map(|r| r.id.to_owned())
            .collect();
        ids.sort();
        ids
    };
    let word = |w: &'static str| move |r: &Row| r.body.split(' ').any(|t| t == w);
    let tag = |t: &'static str| move |r: &Row| r.tag == t;
    Seen {
        hits: vec![
            ("alpha", matching(&word("alpha"))),
            ("beta", matching(&word("beta"))),
            (
                "title:fox",
                matching(&|r: &Row| r.title.is_some_and(|t| t.contains("fox"))),
            ),
            ("tag:x", matching(&tag("x"))),
            ("tag:y", matching(&tag("y"))),
            ("tag:z", matching(&tag("z"))),
        ],
        found: ids
            .iter()
            .filter(|id| live.iter().any(|r| r.id == **id))
            .map(|id| (*id).to_owned())
            .collect(),
    }
}

fn segments_of(db: &Database<SimFile>, collection: &str) -> usize {
    db.manifest()
        .collection(collection)
        .map_or(0, |c| c.segments().len())
}

/// Invariants 4 and 5 (deletions before the plan), for every shape, on a fresh database (inputs checked at their
/// commits) and on a reopened one (inputs unchecked), held (the worker's checks and the publish's counted apart) and
/// not (a step that merges and publishes).
#[test]
fn a_merge_checks_each_output_fst_once_and_its_publish_checks_none() {
    for shape in SHAPES {
        let rows: Vec<&Row> = shape.rows().collect();
        let all: Vec<&str> = rows.iter().map(|r| r.id).collect();
        let live = shape.live();
        for reopen in [false, true] {
            for held in [true, false] {
                let ctx = format!("{} (reopen {reopen}, held {held})", shape.name);
                let file = SimFile::new();
                let mut db = shape.build(&file, 0);
                if reopen {
                    drop(db);
                    db = Database::open_on(file.clone(), options(shape.merge)).unwrap();
                }
                assert_eq!(segments_of(&db, "m"), shape.segments.len(), "{ctx}");
                db.hold_merges(held);
                let verified = shape.output + if reopen { shape.inputs } else { 0 };
                let mut outcomes = Vec::new();
                let step = checks(|| outcomes = db.merge_step().unwrap());
                let outcome = if held {
                    assert!(outcomes.is_empty(), "{ctx}: held, {outcomes:?}");
                    assert_eq!(step, verified, "{ctx}: the worker's verify");
                    assert_eq!(db.merges_running(), 1, "{ctx}");
                    let mut released = None;
                    let published = checks(|| released = db.release_merge().unwrap());
                    assert_eq!(published, 0, "{ctx}: the publish checks nothing");
                    released.unwrap()
                } else {
                    assert_eq!(step, verified, "{ctx}: the merge and its publish");
                    assert_eq!(outcomes.len(), 1, "{ctx}: {outcomes:?}");
                    outcomes.pop().unwrap()
                };
                let MergeOutcome::Committed {
                    output: Some(output),
                    inputs,
                    reapplied: 0,
                    ..
                } = outcome
                else {
                    panic!("{ctx}: {outcome:?}");
                };
                assert_eq!(inputs.len(), shape.segments.len(), "{ctx}");
                assert_eq!(db.merges_running(), 0, "{ctx}");
                let entries = db.manifest().collection("m").unwrap().segments().to_vec();
                assert_eq!(entries.len(), 1, "{ctx}: {entries:?}");
                assert_eq!(entries[0].id, output, "{ctx}");
                assert_eq!(entries[0].doc_count as usize, live.len(), "{ctx}");
                assert_eq!(entries[0].tombstones, None, "{ctx}");
                // The first reads after the publish: every field's `TermDict` and the `IdMap` were checked.
                let snapshot = db.snapshot();
                let mut got = None;
                assert_eq!(
                    checks(|| got = Some(seen(&snapshot, &all))),
                    0,
                    "{ctx}: the first searches and gets after the publish"
                );
                assert_eq!(got.unwrap(), expected_seen(&rows, &live, &all), "{ctx}");
            }
        }
    }
}

/// Invariant 5, deletions committed while the merge is held: the commit of the deletions checks nothing, the merge
/// commit catches up with them (a sidecar on the output) and checks nothing, and the output's FSTs were checked once,
/// by the worker, including the terms of the documents deleted meanwhile (here every `title`). Each input keeps a live document, so neither is removed.
#[test]
fn deletions_while_a_merge_is_held_are_caught_up_by_a_publish_that_checks_nothing() {
    let shape = &SHAPES[0];
    let rows: Vec<&Row> = shape.rows().collect();
    let all: Vec<&str> = rows.iter().map(|r| r.id).collect();
    let mut db = shape.build(&SimFile::new(), 0);
    db.hold_merges(true);
    assert_eq!(
        checks(|| assert!(db.merge_step().unwrap().is_empty())),
        shape.output,
        "the worker's verify"
    );
    let gone = ["a0", "b0"];
    let deleting = checks(|| {
        for id in gone {
            db.delete("m", id, Durability::Fsync).unwrap();
        }
        db.commit().unwrap();
    });
    assert_eq!(deleting, 0, "a commit of deletions opens no segment");
    let mut outcome = None;
    assert_eq!(
        checks(|| outcome = db.release_merge().unwrap()),
        0,
        "the publish"
    );
    let Some(MergeOutcome::Committed {
        output: Some(output),
        reapplied: 2,
        ..
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    let entries = db.manifest().collection("m").unwrap().segments().to_vec();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!((entries[0].id, entries[0].doc_count), (output, 4));
    assert_eq!(
        entries[0].tombstones.map(|t| (t.version, t.deleted)),
        Some((1, 2))
    );
    let live: Vec<&str> = all
        .iter()
        .copied()
        .filter(|id| !gone.contains(id))
        .collect();
    let snapshot = db.snapshot();
    let mut got = None;
    assert_eq!(checks(|| got = Some(seen(&snapshot, &all))), 0);
    assert_eq!(got.unwrap(), expected_seen(&rows, &live, &all));
    assert_eq!(db.merge_stats().caught_up, 1);
}

/// Invariant 4 off the calling thread: a threaded merge's checks run on its worker, so the writer's thread counts only
/// what the publish checks: nothing, held or not, fresh or reopened.
#[test]
fn a_threaded_merge_is_published_without_a_check_on_the_writer() {
    for shape in SHAPES {
        let rows: Vec<&Row> = shape.rows().collect();
        let all: Vec<&str> = rows.iter().map(|r| r.id).collect();
        let live = shape.live();
        for reopen in [false, true] {
            let ctx = format!("{} (reopen {reopen})", shape.name);
            let file = SimFile::new();
            let mut db = shape.build(&file, 1);
            if reopen {
                drop(db);
                db = Database::open_on(file.clone(), options_with(shape.merge, 1)).unwrap();
            }
            db.hold_merges(true);
            assert_eq!(
                checks(|| assert!(db.merge_step().unwrap().is_empty())),
                0,
                "{ctx}: the step only starts the merge"
            );
            let mut outcome = None;
            assert_eq!(
                checks(|| outcome = db.release_merge().unwrap()),
                0,
                "{ctx}: the publish"
            );
            assert!(
                matches!(
                    outcome,
                    Some(MergeOutcome::Committed {
                        output: Some(_),
                        ..
                    })
                ),
                "{ctx}: {outcome:?}"
            );
            let snapshot = db.snapshot();
            let mut got = None;
            assert_eq!(checks(|| got = Some(seen(&snapshot, &all))), 0, "{ctx}");
            assert_eq!(got.unwrap(), expected_seen(&rows, &live, &all), "{ctx}");
        }
    }
}

/// Invariant 6. Deleting every document a held merge read empties (and so removes, ROADMAP 6.4.6) each of its inputs,
/// so the merge commits nothing: it is discarded (`Conflict`, the inputs are gone) rather than committed without an
/// output. Either way no segment is published, and only the worker's verify checked anything.
#[test]
fn a_merge_whose_documents_were_all_deleted_meanwhile_publishes_nothing() {
    let shape = &SHAPES[0];
    let all: Vec<&str> = shape.rows().map(|r| r.id).collect();
    let mut db = shape.build(&SimFile::new(), 0);
    db.hold_merges(true);
    assert_eq!(
        checks(|| assert!(db.merge_step().unwrap().is_empty())),
        shape.output,
        "the worker's verify"
    );
    let deleting = checks(|| {
        for id in &all {
            db.delete("m", id, Durability::Fsync).unwrap();
        }
        db.commit().unwrap();
    });
    assert_eq!(deleting, 0);
    assert_eq!(segments_of(&db, "m"), 0, "the commit removed both inputs");
    let seq = db.seq();
    let mut outcome = None;
    assert_eq!(
        checks(|| outcome = db.release_merge().unwrap()),
        0,
        "nothing published, nothing checked"
    );
    assert!(
        matches!(outcome, Some(MergeOutcome::Conflict { ref inputs, .. }) if inputs.len() == 2),
        "{outcome:?}"
    );
    assert_eq!(db.seq(), seq, "no merge commit");
    assert_eq!(segments_of(&db, "m"), 0);
    assert!(db.snapshot().collection("m").unwrap().segments().is_empty());
    let snapshot = db.snapshot();
    let mut got = None;
    assert_eq!(checks(|| got = Some(seen(&snapshot, &all))), 0);
    assert_eq!(got.unwrap(), expected_seen(&[], &[], &all));
    // Nothing is left to plan.
    assert_eq!(checks(|| assert!(db.merge_step().unwrap().is_empty())), 0);
    assert_eq!(db.merges_running(), 0);
}

/// Invariant 4 across a schema evolution: the worker's instance is opened with the job's schema, so a merge held
/// across an evolution is discarded, not published (`catch_up`), and checks nothing at its release. The next merge
/// runs with the evolved schema (the evolution kept the inputs' checks) and checks only its output's FSTs, once; a
/// later merge whose output has the new field's `TermDict` checks that too, and searches of it find its documents
/// without a check.
#[test]
fn a_merge_held_across_an_evolution_is_discarded_and_the_next_one_checks_once() {
    let shape = &SHAPES[0];
    let mut db = shape.build(&SimFile::new(), 0);
    db.hold_merges(true);
    assert_eq!(
        checks(|| assert!(db.merge_step().unwrap().is_empty())),
        shape.output
    );
    let evolved = SchemaBuilder::new("m")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("tag", FieldKind::Keyword(KeywordOptions::default()))
        .field("notes", FieldKind::Text(TextOptions::default()))
        .field("price", FieldKind::F64 { stored: true })
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    db.evolve_collection(&evolved).unwrap();
    let mut outcome = None;
    assert_eq!(
        checks(|| outcome = db.release_merge().unwrap()),
        0,
        "a discarded merge publishes nothing"
    );
    assert!(
        matches!(outcome, Some(MergeOutcome::Conflict { .. })),
        "{outcome:?}"
    );
    assert_eq!(segments_of(&db, "m"), 2);

    db.hold_merges(false);
    let mut outcomes = Vec::new();
    assert_eq!(
        checks(|| outcomes = db.merge_step().unwrap()),
        shape.output,
        "the replanned merge: its output, once; the evolution kept its inputs' checks"
    );
    assert!(
        matches!(
            outcomes.as_slice(),
            [MergeOutcome::Committed {
                output: Some(_),
                ..
            }]
        ),
        "{outcomes:?}"
    );
    // A document with the new field, in its own segment; the next merge takes both.
    // The committed schema keeps the old ids and appends `extra`; a builder numbers its fields by name.
    let extra = db
        .snapshot()
        .collection("m")
        .unwrap()
        .schema()
        .field("extra")
        .unwrap()
        .id();
    let e0 = row("e0", Some("green"), "alpha omega", "y")
        .document()
        .with(extra, Value::String("k".into()));
    db.put("m", &e0, Durability::Buffered).unwrap();
    db.commit().unwrap();
    assert_eq!(segments_of(&db, "m"), 2);
    assert_eq!(
        checks(|| outcomes = db.merge_step().unwrap()),
        shape.output + 1,
        "`title`, `body`, `tag`, `extra` and the `IdMap` of the output, once each"
    );
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(segments_of(&db, "m"), 1);
    let snapshot = db.snapshot();
    let mut hits = Vec::new();
    assert_eq!(
        checks(|| {
            hits = hits_in(&snapshot, "extra:k");
            let got = snapshot
                .collection("m")
                .unwrap()
                .get("e0")
                .unwrap()
                .unwrap();
            assert_eq!(got.get(extra), Some(&Value::String("k".into())));
        }),
        0
    );
    assert_eq!(hits, ["e0"]);
}

// ---- A segment read by ranges (ROADMAP 15.2.43, ADR-0073) ----
//
// 7. A schema evolution's reopen of a segment read by ranges reads none of the ranges the first open kept (the footer,
//    the block tables, the raw sections, the FSTs among them) and keeps the checks the first instance ran: an FST it
//    checked is not checked again, one it did not use is checked at its first use.

/// A segment's bytes in memory, read by ranges, every range recorded.
#[derive(Debug)]
struct Recorded {
    bytes: persia_format::ByteSource,
    reads: std::sync::Mutex<Vec<std::ops::Range<u64>>>,
}

impl persia_engine::segment::SegmentRanges for Recorded {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn base_offset(&self) -> u64 {
        0
    }

    fn first_read_len(&self) -> u64 {
        32
    }

    fn read(
        &self,
        range: std::ops::Range<u64>,
    ) -> Result<persia_format::ByteSource, persia_engine::segment::ReadError> {
        self.reads.lock().unwrap().push(range.clone());
        self.bytes
            .slice(range)
            .map_err(persia_engine::segment::ReadError::Format)
    }

    fn read_whole(&self) -> Result<persia_format::ByteSource, persia_engine::segment::ReadError> {
        self.reads.lock().unwrap().push(0..self.len());
        Ok(self.bytes.clone())
    }
}

#[test]
fn an_evolutions_reopen_of_a_ranged_segment_reads_no_kept_range_and_keeps_the_checks() {
    use persia_engine::segment::{BlockCache, Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
    let schema = schema();
    let body = schema.field("body").unwrap().id();
    let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
    for i in 0..300 {
        let text = format!("alpha word{} common {i}", i % 7);
        builder
            .add(&Document::new(format!("d{i:03}")).with(body, Value::String(text)))
            .unwrap();
    }
    let meta = SegmentMeta {
        segment_id: 9,
        created_at: 0,
        merge_generation: 0,
    };
    let bytes = SegmentWriter::new(&builder, meta).finish().unwrap();
    let ranges = Arc::new(Recorded {
        bytes: persia_format::ByteSource::new(bytes.clone().into()),
        reads: std::sync::Mutex::default(),
    });
    let segment = Segment::open_ranged(
        Arc::clone(&ranges) as _,
        &schema,
        Arc::new(BlockCache::new(1 << 20)),
    )
    .unwrap();
    // The `TermDict`'s check, at its first use; the `IdMap` stays unchecked.
    let df = |s: &Segment| s.terms(body).unwrap().get(b"alpha").unwrap().unwrap().df();
    assert_eq!(checks(|| assert_eq!(df(&segment), 300)), 1);
    let read = ranges.reads.lock().unwrap().len();
    let proposed = SchemaBuilder::new("a")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let evolved = schema.evolve(&proposed).unwrap();
    let mut reopened = None;
    assert_eq!(
        checks(|| reopened = Some(segment.reopen(&evolved).unwrap())),
        0,
        "the reopen"
    );
    let reopened = reopened.unwrap();
    // Only blocks (the record arrays' its own checks decode, cached apart for a new instance): none ends where the
    // segment or a section ends, as the footer, a table and a raw section do.
    let len = bytes.len() as u64;
    let sections = segment.sections().unwrap();
    let again = ranges.reads.lock().unwrap()[read..].to_vec();
    for r in &again {
        assert!(
            r.end != len && sections.iter().all(|s| r.end != s.offset + s.len),
            "the reopen read a kept range again: {r:?} of {again:?}"
        );
    }
    assert_eq!(checks(|| assert_eq!(df(&reopened), 300)), 0, "the TermDict");
    assert_eq!(
        checks(|| assert_eq!(reopened.docid_of("d123").unwrap(), Some(123))),
        1,
        "the IdMap, at its first use"
    );
    assert_eq!(
        checks(|| assert_eq!(reopened.docid_of("d124").unwrap(), Some(124))),
        0
    );
    reopened.verify().unwrap();
}
