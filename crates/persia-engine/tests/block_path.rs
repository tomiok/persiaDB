//! The block path of a single-term search (ROADMAP 15.2.19) yields what the per-document path yields: over a
//! segment of several postings blocks whose frequencies and lengths vary, `collect` (which scores the rest of each
//! block in one pass) returns the same documents with the same scores, bit for bit, as walking the matcher with
//! `next` and `score`; with `k = 10` it returns the top 10 of that walk.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::document::{Document, Value};
use persia_engine::query::{Query, TermQuery};
use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::{Hit, Pruning, SearchPlan, collect};
use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter, WriteOptions};
use persia_engine::stats::SegmentStatistics;
use persia_engine::view::SegmentView;
use persia_format::ByteSource;

/// 700 documents (6 blocks of 128): document `i` holds `w` `1 + i % 4` times among `i % 7` other words, so
/// frequencies and norms vary within every block; every third document lacks `w`.
fn segment() -> (persia_engine::schema::CollectionSchema, Segment) {
    segment_with(WriteOptions::default())
}

/// [`segment`] written with `options`: a small `block_size` cuts its norms into blocks of that many documents.
fn segment_with(options: WriteOptions) -> (persia_engine::schema::CollectionSchema, Segment) {
    let schema = SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
    for i in 0..700_u32 {
        let mut words: Vec<String> = (0..i % 7).map(|j| format!("x{j}")).collect();
        if i % 3 != 0 {
            words.extend(std::iter::repeat_n(
                "w".to_owned(),
                usize::try_from(1 + i % 4).unwrap(),
            ));
        }
        if words.is_empty() {
            words.push("y".to_owned());
        }
        b.add(&Document::new(format!("d{i}")).with(body, Value::String(words.join(" "))))
            .unwrap();
    }
    let meta = SegmentMeta {
        segment_id: 1,
        created_at: 0,
        merge_generation: 0,
    };
    let bytes = SegmentWriter::new(&b, meta)
        .with_options(options)
        .finish()
        .unwrap();
    (
        schema.clone(),
        Segment::open(ByteSource::new(bytes.into()), &schema).unwrap(),
    )
}

#[test]
fn the_block_path_yields_what_the_per_document_path_yields() {
    let (schema, segment) = segment();
    let body = schema.field("body").unwrap().id();
    let segment = Arc::new(segment);
    let stats = SegmentStatistics::new(&Arc::new(schema.clone()), &[Arc::clone(&segment)]);
    let view = SegmentView::new(&segment, None);
    let query = Query::Term(TermQuery {
        field: body,
        term: "w".into(),
    });
    let plan = SearchPlan::new(&query, &schema, &stats).unwrap();
    // The per-document path: every document the matcher yields, with its score.
    let mut walked = Vec::new();
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    while let Some(docid) = matcher.next().unwrap() {
        walked.push(Hit {
            docid,
            score: matcher.score().unwrap(),
        });
    }
    assert_eq!(walked.len(), 466, "every document holding `w`");
    assert!(
        walked.iter().any(|h| h.docid >= 600),
        "the last block is walked"
    );
    // The block path, keeping every document: the same documents, the same scores bit for bit.
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    let mut all = collect(&mut matcher, walked.len()).unwrap();
    all.sort_by_key(|h| h.docid);
    let same = |a: &Hit, b: &Hit| a.docid == b.docid && a.score.to_bits() == b.score.to_bits();
    assert!(
        all.len() == walked.len() && all.iter().zip(&walked).all(|(a, b)| same(a, b)),
        "block path: {} hits, walk: {} hits",
        all.len(),
        walked.len()
    );
    // And the top 10 of the walk, pruned.
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    let top = collect(&mut matcher, 10).unwrap();
    let mut expected = walked.clone();
    expected.sort_by(Hit::rank);
    expected.truncate(10);
    assert!(top.iter().zip(&expected).all(|(a, b)| same(a, b)) && top.len() == 10);
}

/// `Postings::block_take`'s contract (ROADMAP 15.2.19 review): a partial take gives the documents after the current
/// one with their frequencies and moves to the last taken; `next` then goes on from there, `freq` and `block_max`
/// unchanged; a take of the rest ends the block, and `next` enters the next one; `block_take(0)` gives nothing.
#[test]
fn a_partial_block_take_leaves_the_iterator_where_the_walk_would_be() {
    use persia_engine::view::SearchView;

    let (schema, segment) = segment();
    let body = schema.field("body").unwrap().id();
    let view = SegmentView::new(&segment, None);
    // The walk: every document with its frequency and its block's bounds.
    let mut walk = Vec::new();
    let mut p = view.postings(body, b"w").unwrap().unwrap();
    while let Some(d) = p.next().unwrap() {
        walk.push((d, p.freq().unwrap(), p.block_max().unwrap()));
    }
    assert!(walk.len() > 256, "several blocks");
    let mut p = view.postings(body, b"w").unwrap().unwrap();
    assert!(
        p.block_take(5).unwrap().is_none(),
        "nothing before the first document"
    );
    assert_eq!(p.next().unwrap(), Some(walk[0].0));
    assert!(p.block_take(0).unwrap().is_none());
    let rest = p.block_take(5).unwrap().unwrap();
    let (docs, freqs): (Vec<u32>, Vec<u32>) = (rest.docs.to_vec(), rest.freqs.to_vec());
    assert_eq!(docs, walk[1..6].iter().map(|w| w.0).collect::<Vec<_>>());
    assert_eq!(freqs, walk[1..6].iter().map(|w| w.1).collect::<Vec<_>>());
    assert_eq!(p.doc(), Some(walk[5].0), "moved to the last document taken");
    assert_eq!(p.block_max(), Some(walk[5].2));
    assert_eq!(
        p.next().unwrap(),
        Some(walk[6].0),
        "`next` goes on with the 7th document"
    );
    assert_eq!(p.freq().unwrap(), walk[6].1);
    assert_eq!(p.block_max(), Some(walk[6].2));
    let rest = p.block_take(usize::MAX).unwrap().unwrap();
    assert_eq!(rest.docs.len(), 128 - 7, "the rest of the first block");
    assert_eq!(rest.docs.last().copied(), Some(walk[127].0));
    assert!(
        p.block_take(usize::MAX).unwrap().is_none(),
        "the block is done"
    );
    assert_eq!(
        p.next().unwrap(),
        Some(walk[128].0),
        "`next` enters the next block"
    );
    assert_eq!(p.freq().unwrap(), walk[128].1);
}

/// Through `CollectionViews::top_k_with` (ROADMAP 15.2.19 review): two segments of 700 documents, more than 256
/// matches per view, so the collector's budget splits blocks between its looks at the watch; the hits are the
/// per-document walk's top 20, docids and scores bit for bit.
#[test]
fn the_collector_with_split_blocks_yields_the_walks_top_k() {
    use persia_engine::db::{Database, DatabaseOptions, Execution, Located, Threads};
    use persia_engine::wal::Durability;
    use persia_storage::container::sim::SimFile;

    let schema = SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    let mut db = Database::create_on(SimFile::new(), [9; 16], DatabaseOptions::default()).unwrap();
    db.create_collection(schema).unwrap();
    for segment in 0..2_u32 {
        for i in 0..700_u32 {
            let mut words: Vec<String> = (0..i % 7).map(|j| format!("x{j}")).collect();
            if i % 3 != 0 {
                words.extend(std::iter::repeat_n(
                    "w".to_owned(),
                    usize::try_from(1 + (i + segment) % 4).unwrap(),
                ));
            }
            if words.is_empty() {
                words.push("y".to_owned());
            }
            let doc =
                Document::new(format!("s{segment}d{i}")).with(body, Value::String(words.join(" ")));
            db.put("c", &doc, Durability::Buffered).unwrap();
        }
        db.commit().unwrap();
    }
    let snapshot = db.snapshot();
    let coll = snapshot.collection("c").unwrap();
    assert_eq!(coll.segments().len(), 2);
    let memtable = coll.memtable();
    let views = coll.views(&memtable).unwrap();
    let stats = coll.search_statistics(&memtable);
    let query = Query::Term(TermQuery {
        field: body,
        term: "w".into(),
    });
    let plan = SearchPlan::new(&query, coll.schema(), &stats).unwrap();
    let exec = Execution::default().threads(Threads::Current);
    let hits = views.top_k_with(&plan, 20, &exec).unwrap();
    // The walk over each segment view, merged by score, then view order, then docid (as `top_k_with` orders).
    let mut walked = Vec::new();
    for (index, view) in coll.segment_views().enumerate() {
        let mut m = plan.matcher_with(&view, Pruning::Exhaustive).unwrap();
        while let Some(docid) = m.next().unwrap() {
            walked.push((index, docid, m.score().unwrap()));
        }
    }
    assert!(walked.len() > 512);
    walked.sort_by(|a, b| {
        (b.2 + 0.0)
            .total_cmp(&(a.2 + 0.0))
            .then(a.0.cmp(&b.0))
            .then(a.1.cmp(&b.1))
    });
    walked.truncate(20);
    let got: Vec<(usize, u32, u64)> = hits
        .iter()
        .map(|h| match h.location {
            Located::Segment { index, docid } => (index, docid, h.score.to_bits()),
            Located::Memtable(docid) => (usize::MAX, docid, h.score.to_bits()),
        })
        .collect();
    let want: Vec<(usize, u32, u64)> = walked.iter().map(|w| (w.0, w.1, w.2.to_bits())).collect();
    assert_eq!(got, want);
}

/// The same over a segment whose norms are cut into blocks of 64 documents (ROADMAP 15.2.34 review): a 32-document
/// run of the block path straddles a norms block every other run, so its held prefix is scored as a slice and its
/// rest a document at a time, and the hits are still the walk's, docids and scores bit for bit.
#[test]
fn the_block_path_yields_what_the_walk_yields_across_norms_blocks() {
    let (schema, segment) = segment_with(WriteOptions {
        block_size: 64,
        ..WriteOptions::default()
    });
    let body = schema.field("body").unwrap().id();
    let segment = Arc::new(segment);
    let stats = SegmentStatistics::new(&Arc::new(schema.clone()), &[Arc::clone(&segment)]);
    let view = SegmentView::new(&segment, None);
    let query = Query::Term(TermQuery {
        field: body,
        term: "w".into(),
    });
    let plan = SearchPlan::new(&query, &schema, &stats).unwrap();
    let mut walked = Vec::new();
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    while let Some(docid) = matcher.next().unwrap() {
        walked.push(Hit {
            docid,
            score: matcher.score().unwrap(),
        });
    }
    assert_eq!(walked.len(), 466);
    let same = |a: &Hit, b: &Hit| a.docid == b.docid && a.score.to_bits() == b.score.to_bits();
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    let mut all = collect(&mut matcher, walked.len()).unwrap();
    all.sort_by_key(|h| h.docid);
    assert!(all.len() == walked.len() && all.iter().zip(&walked).all(|(a, b)| same(a, b)));
    let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    let top = collect(&mut matcher, 10).unwrap();
    let mut expected = walked;
    expected.sort_by(Hit::rank);
    expected.truncate(10);
    assert!(top.len() == 10 && top.iter().zip(&expected).all(|(a, b)| same(a, b)));
}

/// `NormsCursor::held_prefix` (ROADMAP 15.2.34): nothing before a read; after one, a run's prefix inside the held
/// block, slot for slot what `get` gives; a run straddling the block's end stops there; one past it gives nothing;
/// `out` bounds it; a read past the block holds the next one instead.
#[test]
fn held_prefix_is_the_run_inside_the_held_norms_block() {
    use persia_engine::view::SearchView;

    let (schema, segment) = segment_with(WriteOptions {
        block_size: 64,
        ..WriteOptions::default()
    });
    let body = schema.field("body").unwrap().id();
    let view = SegmentView::new(&segment, None);
    let mut norms = view.norms(body).unwrap();
    let mut out = [0_u8; 8];
    assert_eq!(
        norms.held_prefix(&[0, 1, 2], &mut out),
        0,
        "nothing is held before a read"
    );
    norms.get(5).unwrap();
    let run = [5_u32, 9, 40, 63];
    assert_eq!(
        norms.held_prefix(&run, &mut out),
        4,
        "the block holds 0..=63"
    );
    for (&got, &docid) in out.iter().zip(&run) {
        assert_eq!(got, norms.get(docid).unwrap(), "docid {docid}");
    }
    assert_eq!(
        norms.held_prefix(&[60, 63, 64, 65], &mut out),
        2,
        "the prefix stops at the block's end"
    );
    assert_eq!(
        norms.held_prefix(&[64, 65], &mut out),
        0,
        "a run past the block"
    );
    assert_eq!(norms.held_prefix(&[], &mut out), 0);
    assert_eq!(
        norms.held_prefix(&[1, 2, 3], &mut out[..2]),
        2,
        "`out` bounds the prefix"
    );
    norms.get(70).unwrap();
    assert_eq!(
        norms.held_prefix(&[64, 70, 127], &mut out),
        3,
        "the next block is held now"
    );
    assert_eq!(
        norms.held_prefix(&[63, 64], &mut out),
        0,
        "and the earlier one no longer"
    );
}
