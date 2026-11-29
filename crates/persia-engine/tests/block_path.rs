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
use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
use persia_engine::stats::SegmentStatistics;
use persia_engine::view::SegmentView;
use persia_format::ByteSource;

/// 700 documents (6 blocks of 128): document `i` holds `w` `1 + i % 4` times among `i % 7` other words, so
/// frequencies and norms vary within every block; every third document lacks `w`.
fn segment() -> (persia_engine::schema::CollectionSchema, Segment) {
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
    let bytes = SegmentWriter::new(&b, meta).finish().unwrap();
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
