//! Facet counts over segments of several FOR blocks (ROADMAP 15.2.41, 15.2.42; SPEC §7.5).
//!
//! Invariants:
//! 1. A facet counts, per value, the live matches that hold it, each document once per distinct value, whatever the
//!    density of the matches in a block of the keyword column (every document, most, a few, the blocks' edges), the
//!    sort (by score, or by a column, which visits every match too) and the threads: the counts and their order equal a
//!    model's that reads the documents, byte for byte.
//! 2. The values differ from block to block of the column, so a block's ords counted for another's change the counts.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Tests: inputs are fixed.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use persia_engine::db::{
    Database, DatabaseOptions, Execution, ManualClock, SearchPool, SearchRequest, SegmentIds,
    Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{Query, TermQuery};
use persia_engine::schema::{FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
use persia_engine::search::{FacetRequest, Order, Pruning, SearchPlan, Sort, SortKey};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

/// The segments' sizes, in commit order: each spans several FOR blocks of 1 024 documents, the last block short.
const SEGMENTS: [u32; 3] = [3_000, 2_100, 1_100];
/// Documents left in the memtable.
const MEMTABLE: u32 = 300;

struct Fields {
    body: FieldId,
    tag: FieldId,
    kind: FieldId,
    n: FieldId,
}

/// The words of document `i`, `local` its place in its segment: `all` in every document, `most` in four of five,
/// `half` in every other, `few` in one of 53, `edge` at the blocks' edges (the last two and first two documents of
/// each block of 1 024).
fn words(i: u32, local: u32) -> String {
    let mut w = vec!["all"];
    if !i.is_multiple_of(5) {
        w.push("most");
    }
    if i.is_multiple_of(2) {
        w.push("half");
    }
    if i.is_multiple_of(53) {
        w.push("few");
    }
    if matches!(local % 1024, 0 | 1 | 1022 | 1023) {
        w.push("edge");
    }
    w.join(" ")
}

/// The `tag` values of document `i`, by block of its segment: none for one in 11, else one to three, a repeat among
/// them, from a range that moves with the block.
fn tags(i: u32, local: u32) -> Vec<String> {
    if i.is_multiple_of(11) {
        return Vec::new();
    }
    let block = local / 1024;
    let base = block * 7;
    let mut t = vec![format!("v{:02}", base + i % 5)];
    if i.is_multiple_of(3) {
        t.push(format!("v{:02}", base + (i / 3) % 9));
    }
    if i.is_multiple_of(7) {
        t.push(t[0].clone());
    }
    t
}

/// The `kind` value of document `i`: one of a few, a single value per document.
fn kind(i: u32) -> String {
    format!("k{}", (i * 7 + i / 1000) % 6)
}

/// The collection: three committed segments (some of their documents deleted) and a memtable; the model's documents,
/// by id, the live ones.
fn fixture() -> (Database<SimFile>, Fields, BTreeMap<String, Document>) {
    let schema = SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field(
            "tag",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field(
            "kind",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field("n", FieldKind::I64 { stored: true })
        .build()
        .unwrap();
    let id = |name: &str| schema.field(name).unwrap().id();
    let f = Fields {
        body: id("body"),
        tag: id("tag"),
        kind: id("kind"),
        n: id("n"),
    };
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(1),
        // No merge: the segments keep their sizes.
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: SEGMENTS.len() + 2,
                ..MergePolicy::default()
            },
            ..MergeOptions::default()
        },
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [3; 16], options).unwrap();
    db.create_collection(schema).unwrap();
    let mut live = BTreeMap::new();
    let mut i = 0_u32;
    let mut put = |db: &mut Database<SimFile>, live: &mut BTreeMap<String, Document>, size: u32| {
        for local in 0..size {
            let mut doc = Document::new(format!("d{i:05}"))
                .with(f.body, Value::String(words(i, local)))
                .with(f.kind, Value::String(kind(i)))
                .with(f.n, Value::I64(i64::from((i * 37) % 1000)));
            let t = tags(i, local);
            if !t.is_empty() {
                doc = doc.with(f.tag, Value::Strings(t));
            }
            db.put("c", &doc, Durability::Buffered).unwrap();
            live.insert(doc.id().to_owned(), doc);
            i += 1;
        }
    };
    for size in SEGMENTS {
        put(&mut db, &mut live, size);
        db.commit().unwrap();
    }
    // Deleted after their segments were written: one in 13 of the first segment, the blocks' edges of the second.
    let deleted: Vec<String> = (0..SEGMENTS[0])
        .filter(|j| j.is_multiple_of(13))
        .chain(
            [1022, 1023, 1024, 1025]
                .into_iter()
                .map(|j| SEGMENTS[0] + j),
        )
        .map(|j| format!("d{j:05}"))
        .collect();
    for id in &deleted {
        db.delete("c", id, Durability::Buffered).unwrap();
        live.remove(id);
    }
    db.commit().unwrap();
    // Then the memtable's, one of them deleted.
    put(&mut db, &mut live, MEMTABLE);
    let id = format!("d{:05}", SEGMENTS.iter().sum::<u32>() + 3);
    db.delete("c", &id, Durability::Buffered).unwrap();
    live.remove(&id);
    (db, f, live)
}

/// The model: per value of `field`, the live documents holding `word` that hold it, by count then bytes, at most
/// `size`.
fn model(
    live: &BTreeMap<String, Document>,
    f: &Fields,
    field: FieldId,
    word: &str,
    size: usize,
) -> Vec<(Vec<u8>, u64)> {
    let mut counts = BTreeMap::<Vec<u8>, u64>::new();
    for doc in live.values() {
        let Some(Value::String(body)) = doc.get(f.body) else {
            continue;
        };
        if !body.split(' ').any(|w| w == word) {
            continue;
        }
        let values: BTreeSet<&str> = match doc.get(field) {
            Some(Value::String(s)) => [s.as_str()].into(),
            Some(Value::Strings(list)) => list.iter().map(String::as_str).collect(),
            _ => BTreeSet::new(),
        };
        for v in values {
            *counts.entry(v.as_bytes().to_vec()).or_default() += 1;
        }
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    counts.truncate(size);
    counts
}

#[test]
fn facets_over_blocks_of_every_density_equal_the_model() {
    let (db, f, live) = fixture();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    assert_eq!(views.segments().count(), SEGMENTS.len(), "no merge ran");
    let pool = SearchPool::new(NonZeroUsize::new(3).unwrap()).unwrap();
    let sorts = [
        ("score", Sort::score()),
        (
            "column",
            Sort::new(
                [SortKey::Field {
                    field: f.n,
                    order: Order::Desc,
                    missing: persia_engine::search::Missing::Last,
                }],
                c.schema(),
            )
            .unwrap(),
        ),
    ];
    for word in ["all", "most", "half", "few", "edge"] {
        let query = Query::Term(TermQuery {
            field: f.body,
            term: word.into(),
        });
        let plan = SearchPlan::new(&query, c.schema(), &c.search_statistics(&memtable)).unwrap();
        let expected_tag = model(&live, &f, f.tag, word, 1000);
        let expected_kind = model(&live, &f, f.kind, word, 3);
        assert!(
            expected_tag.len() > 10,
            "{word}: values from several blocks"
        );
        for (name, sort) in &sorts {
            let request = SearchRequest {
                sort: sort.clone(),
                limit: 5,
                facets: vec![
                    FacetRequest::new(f.tag, 1000, c.schema()).unwrap(),
                    FacetRequest::new(f.kind, 3, c.schema()).unwrap(),
                ],
                ..SearchRequest::default()
            };
            for threads in [Threads::Current, Threads::Pool(pool.clone())] {
                let exec = Execution::new(Pruning::default()).threads(threads);
                let results = views.search_with(&plan, &request, &exec).unwrap();
                let got = |i: usize| -> Vec<(Vec<u8>, u64)> {
                    results.facets[i]
                        .values
                        .iter()
                        .map(|v| (v.value.clone(), v.count))
                        .collect()
                };
                assert_eq!(got(0), expected_tag, "{word}, sorted by {name}: tag");
                assert_eq!(got(1), expected_kind, "{word}, sorted by {name}: kind");
            }
        }
    }
}
