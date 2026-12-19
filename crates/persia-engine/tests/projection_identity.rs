//! A hit with `projection: "none"` is the `all` hit with its fields dropped (SPEC §7.5.1, ROADMAP 15.2.20): the same
//! id, blob reference, location, score, sort values and cursor, wherever its document is (a flushed segment, a merged
//! one, the memtable, over a version a segment still holds), through a term query, a sorted query paged by cursor,
//! and a relaxed search. The segment view reads `none` from the `IdList` and `BlobRefs` records and `all` from the
//! `DocStore` row, so the two paths agreeing is the invariant that lets `none` skip the row.
//!
//! Invariants:
//! 1. For every hit of a page, `none` returns the document `all` returns with every stored field and extra dropped,
//!    and the hit's location, score (bit for bit), sort values and relaxation step the same.
//! 2. The cursor of a `none` hit equals the cursor of the `all` hit, so a page taken after either continues the same
//!    ranking under either projection.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CollectionSnapshot, Database, DatabaseOptions, Execution, ManualClock, SearchHit,
    SearchRequest, SegmentIds,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{Compiled, DefaultFields, QueryCompiler, QueryLimits};
use persia_engine::relax::{RelaxOptions, RelaxPlan};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::{Order, Projection, Pruning, SearchPlan, Sort, SortKey};
use persia_engine::wal::Durability;
use persia_format::{BlobId, BlobRef};
use persia_storage::container::sim::SimFile;

fn schema() -> CollectionSchema {
    SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("price", FieldKind::I64 { stored: true })
        .build()
        .unwrap()
}

/// Two segments per merge step; `threads` 0 merges on `merge_step` alone.
fn options() -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(11),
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

fn blob(seed: u8) -> BlobRef {
    let meta = BTreeMap::from([("filename".to_owned(), format!("f{seed}.bin"))]);
    BlobRef::new(
        BlobId::from_bytes([seed; 32]),
        u64::from(seed) * 1000,
        "application/pdf",
        64 << 10,
        meta,
    )
    .unwrap()
}

/// Document `n`: `red` in two of three, a price that ties across documents, a blob in every even one.
fn doc(n: u8, version: u8) -> Document {
    let schema = schema();
    let body = schema.field("body").unwrap().id();
    let price = schema.field("price").unwrap().id();
    let text = match n % 3 {
        0 => format!("red shoes number {n} v{version}"),
        1 => format!("red hat number {n} v{version}"),
        _ => format!("blue sky number {n} v{version}"),
    };
    let mut d = Document::new(format!("d{n:02}"))
        .with(body, Value::String(text))
        .with(price, Value::I64(i64::from((n * 7) % 5)));
    if n.is_multiple_of(2) {
        d.set_blob_ref(Some(blob(n + version)));
    }
    d
}

/// Fifteen live documents: four segments of three flushed, one merge step over two of them (a merged segment beside
/// two flushed ones), then three new documents and two new versions in the memtable (`d00` changes its blob, `d04`
/// drops it; the segments still hold their first versions).
fn fixture() -> Database<SimFile> {
    let mut db = Database::create_on(SimFile::new(), [3; 16], options()).unwrap();
    db.create_collection(schema()).unwrap();
    for n in 0..12 {
        db.put("c", &doc(n, 1), Durability::Fsync).unwrap();
        if n % 3 == 2 {
            db.commit().unwrap();
        }
    }
    assert_eq!(db.snapshot().collection("c").unwrap().segments().len(), 4);
    let merged = db.merge_step().unwrap();
    assert_eq!(merged.len(), 1, "{merged:?}");
    for n in 12..15 {
        db.put("c", &doc(n, 1), Durability::Fsync).unwrap();
    }
    db.put("c", &doc(0, 2), Durability::Fsync).unwrap();
    let mut without_blob = doc(4, 2);
    without_blob.set_blob_ref(None);
    db.put("c", &without_blob, Durability::Fsync).unwrap();
    assert_eq!(
        db.snapshot().collection("c").unwrap().segments().len(),
        3,
        "a merged segment and two flushed ones"
    );
    db
}

fn compile(c: &CollectionSnapshot, text: &str) -> Compiled {
    QueryCompiler::new(c.schema(), &AnalyzerRegistry::builtin())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
}

fn request(projection: Projection, sort: Option<Sort>, limit: usize) -> SearchRequest {
    SearchRequest {
        limit,
        projection,
        sort: sort.unwrap_or_else(Sort::score),
        ..SearchRequest::default()
    }
}

/// Invariant 1 for one hit: `none` is `all` with its fields dropped and everything else the same.
fn assert_same_hit(all: &SearchHit, none: &SearchHit, what: &str) {
    let id = all.document.id();
    let mut expected = all.document.clone();
    expected.retain(|_| false, |_| false);
    assert_eq!(none.document, expected, "{what}: document of {id}");
    assert_eq!(
        all.document.fields().count(),
        2,
        "{what}: `all` carries both stored fields of {id}"
    );
    assert_eq!(none.location, all.location, "{what}: location of {id}");
    assert_eq!(
        none.score.to_bits(),
        all.score.to_bits(),
        "{what}: score of {id}"
    );
    assert_eq!(none.sort, all.sort, "{what}: sort values of {id}");
    // Invariant 2.
    assert_eq!(none.cursor(), all.cursor(), "{what}: cursor of {id}");
}

fn assert_same_page(all: &[SearchHit], none: &[SearchHit], what: &str) {
    assert_eq!(all.len(), none.len(), "{what}: page sizes");
    for (a, n) in all.iter().zip(none) {
        assert_same_hit(a, n, what);
    }
}

/// A term query, scored: every `red` document, in every place a document can be.
#[test]
fn a_term_query_reads_the_same_hits_under_none_and_all() {
    let db = fixture();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let stats = c.search_statistics(&memtable);
    let plan = SearchPlan::new(compile(c, "red").query(), c.schema(), &stats).unwrap();
    let all = views
        .search(
            &plan,
            &request(Projection::All, None, 100),
            Pruning::default(),
        )
        .unwrap();
    let none = views
        .search(
            &plan,
            &request(Projection::None, None, 100),
            Pruning::default(),
        )
        .unwrap();
    assert_eq!(all.hits.len(), 10, "ten `red` documents are live");
    assert_same_page(&all.hits, &none.hits, "term");
    let by_id = |id: &str| all.hits.iter().find(|h| h.document.id() == id).unwrap();
    assert_eq!(
        by_id("d00").document.blob_ref(),
        Some(&blob(2)),
        "the memtable's version of d00"
    );
    assert_eq!(
        by_id("d04").document.blob_ref(),
        None,
        "the memtable's version of d04 dropped its blob"
    );
    assert_eq!(
        by_id("d06").document.blob_ref(),
        Some(&blob(7)),
        "a segment's"
    );
    assert!(by_id("d12").document.blob_ref().is_some(), "a new one's");
    let d03 = none.hits.iter().find(|h| h.document.id() == "d03").unwrap();
    assert_eq!(d03.document.fields().count(), 0);
}

/// A sorted query with ties, paged by cursor: the second page taken after either projection's first page is the same
/// page under either projection.
#[test]
fn a_sorted_query_pages_the_same_under_none_and_all() {
    let db = fixture();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let stats = c.search_statistics(&memtable);
    let plan = SearchPlan::new(compile(c, "number").query(), c.schema(), &stats).unwrap();
    let price = c.schema().field("price").unwrap().id();
    let by_price = || {
        Sort::new(
            [SortKey::field(price, Order::Asc), SortKey::score()],
            c.schema(),
        )
        .unwrap()
    };
    let page = |projection: Projection, after: Option<&SearchHit>| {
        let request = SearchRequest {
            search_after: after.map(SearchHit::cursor),
            ..request(projection, Some(by_price()), 6)
        };
        views
            .search(&plan, &request, Pruning::default())
            .unwrap()
            .hits
    };
    let all_1 = page(Projection::All, None);
    let none_1 = page(Projection::None, None);
    assert_eq!(all_1.len(), 6);
    assert_same_page(&all_1, &none_1, "sorted, page 1");
    let all_2 = page(Projection::All, all_1.last());
    let none_2 = page(Projection::None, none_1.last());
    let crossed = page(Projection::None, all_1.last());
    assert_eq!(all_2.len(), 6, "fifteen live documents: two full pages");
    assert_same_page(&all_2, &none_2, "sorted, page 2");
    assert_same_page(&all_2, &crossed, "sorted, page 2 after the `all` cursor");
    let ids: BTreeSet<&str> = all_1
        .iter()
        .chain(&all_2)
        .map(|h| h.document.id())
        .collect();
    assert_eq!(ids.len(), 12, "no document twice across the pages");
}

/// A relaxed search: "red purple" matches nothing at L0; dropping a term finds the red documents.
#[test]
fn a_relaxed_search_reads_the_same_hits_under_none_and_all() {
    let db = fixture();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let relax = RelaxPlan::new(c.schema().relaxation(), &RelaxOptions::default()).unwrap();
    // Both searches read one clock that does not move: the budget (SPEC §7.6) cuts neither, however loaded the machine
    // (ROADMAP 10.5.39). The database's clock does not reach the budget.
    let exec = Execution::default().budget_clock(Arc::new(ManualClock::new(0)));
    let relaxed = |projection: Projection| {
        views
            .search_relaxed(
                &compile(c, "red purple"),
                &request(projection, None, 100),
                &relax,
                &exec,
            )
            .unwrap()
    };
    let all = relaxed(Projection::All);
    let none = relaxed(Projection::None);
    assert_eq!(
        all.hits.len(),
        10,
        "the relaxed search finds every `red` document"
    );
    assert_eq!(all.hits.len(), none.hits.len());
    for (a, n) in all.hits.iter().zip(&none.hits) {
        let id = a.hit.document.id();
        assert!(a.step > 0, "{id} at L0");
        assert_eq!(
            (a.level, a.step),
            (n.level, n.step),
            "relaxed: step of {id}"
        );
        assert_eq!(
            a.rank_score.to_bits(),
            n.rank_score.to_bits(),
            "relaxed: rank score of {id}"
        );
        assert_same_hit(&a.hit, &n.hit, "relaxed");
    }
}
