//! One term-info lookup per term per view (ROADMAP 15.2.24, SPEC §7.3): the statistics keep each segment's
//! `TermInfo` beside the summed `df`, the plan carries them, and a segment's view opens the term's postings from its
//! own slot without a second dictionary read.
//!
//! Invariants:
//! 1. `term_infos` holds one slot per segment, in the statistics' order; a segment's slot is its info (its `df`
//!    part of the sum) or `None` when it lacks the term; the sum of the slots' `df`s is `df`.
//! 2. A segment view given the infos opens the same postings as the lookup gives, and reads no block for the
//!    term's info: the block cache's counters move less than on the lookup path, which reads the info's block.
//! 3. A view of a segment the infos do not cover, and a view given none, looks the term up as before.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)] // Tests: inputs are fixed.

use std::sync::Arc;

use persia_engine::db::{Database, DatabaseOptions, ManualClock, SegmentIds};
use persia_engine::document::{Document, Value};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::stats::StatisticsProvider;
use persia_engine::view::{PostingsIterator, SearchView};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

fn schema() -> CollectionSchema {
    SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

/// Three segments of five documents: `shared` in every document, `second` in the second segment only, `absent`
/// nowhere.
fn database() -> Database<SimFile> {
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [9; 16], options).unwrap();
    db.create_collection(schema()).unwrap();
    let body = schema().field("body").unwrap().id();
    for segment in 0..3 {
        for i in 0..5 {
            let text = if segment == 1 {
                "shared second"
            } else {
                "shared"
            };
            let doc =
                Document::new(format!("d{segment}-{i}")).with(body, Value::String(text.to_owned()));
            db.put("c", &doc, Durability::Buffered).unwrap();
        }
        db.commit().unwrap();
    }
    db
}

fn docids<P: PostingsIterator>(mut postings: P) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(docid) = postings.next().unwrap() {
        out.push(docid);
    }
    out
}

/// Which segments hold each term.
const TERMS: [(&str, [bool; 3]); 3] = [
    ("shared", [true, true, true]),
    ("second", [false, true, false]),
    ("absent", [false, false, false]),
];

#[test]
fn the_statistics_keep_each_segments_info_beside_the_summed_df() {
    let db = database();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    assert_eq!(c.segments().len(), 3);
    let body = c.schema().field("body").unwrap().id();
    let memtable = c.memtable();
    let stats = c.search_statistics(&memtable);
    for (term, present) in TERMS {
        let infos = stats.term_infos(body, term.as_bytes()).unwrap().unwrap();
        let per_segment: Vec<u32> = infos
            .slots()
            .iter()
            .map(|(_, info)| {
                info.as_ref()
                    .map_or(0, persia_engine::segment::TermInfo::df)
            })
            .collect();
        let expected: Vec<u32> = present.iter().map(|p| if *p { 5 } else { 0 }).collect();
        assert_eq!(per_segment, expected, "{term}");
        assert_eq!(
            u64::from(per_segment.iter().sum::<u32>()),
            stats.df(body, term.as_bytes()).unwrap(),
            "{term}"
        );
        // The second call is the cached entry: the same slots.
        let again = stats.term_infos(body, term.as_bytes()).unwrap().unwrap();
        assert_eq!(again.slots().len(), 3);
        assert_eq!(
            again
                .slots()
                .iter()
                .map(|(instance, _)| *instance)
                .collect::<Vec<_>>(),
            infos
                .slots()
                .iter()
                .map(|(instance, _)| *instance)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_view_given_the_infos_opens_the_same_postings_without_reading_the_info() {
    let db = database();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let body = c.schema().field("body").unwrap().id();
    let memtable = c.memtable();
    let stats = c.search_statistics(&memtable);
    let views = c.views(&memtable).unwrap();
    let cache = db.block_cache();
    let reads = || {
        let s = cache.stats();
        s.hits + s.misses
    };
    // A segment that lacks the term answers from its pinned dictionary (the FST) on either path, reading no
    // block; one that holds it reads the info's block on the lookup path, and both paths read what opening the
    // list itself reads.
    for (term, present) in TERMS {
        // Planning reads the infos (and warms the term's blocks); the views' reads below are counted alone.
        let infos = stats.term_infos(body, term.as_bytes()).unwrap().unwrap();
        for (segment, view) in views.segments().enumerate() {
            let before = reads();
            let looked_up = view.postings(body, term.as_bytes()).unwrap().map(docids);
            let lookup_reads = reads() - before;
            let before = reads();
            let known = view
                .postings_known(body, term.as_bytes(), Some(&infos))
                .unwrap()
                .map(docids);
            let known_reads = reads() - before;
            assert_eq!(known, looked_up, "{term} in segment {segment}");
            assert_eq!(
                known.is_some(),
                present[segment],
                "{term} in segment {segment}"
            );
            if present[segment] {
                assert_eq!(
                    known.as_ref().map(Vec::len),
                    Some(5),
                    "{term} in segment {segment}"
                );
                assert!(
                    known_reads < lookup_reads,
                    "{term} in segment {segment}: known {known_reads} reads, lookup {lookup_reads}"
                );
            } else {
                assert_eq!(
                    (known_reads, lookup_reads),
                    (0, 0),
                    "{term} in segment {segment}"
                );
            }
            // Without infos, the view looks the term up as before.
            let before = reads();
            let none = view
                .postings_known(body, term.as_bytes(), None)
                .unwrap()
                .map(docids);
            assert_eq!(none, looked_up, "{term} in segment {segment}");
            assert_eq!(
                reads() - before,
                lookup_reads,
                "{term} in segment {segment}"
            );
        }
    }
}

#[test]
fn a_view_of_a_segment_the_infos_do_not_cover_looks_the_term_up() {
    let db = database();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let body = c.schema().field("body").unwrap().id();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    // Another database's infos: its segments' instance tokens are not these.
    let other = database();
    let other_snapshot = other.snapshot();
    let oc = other_snapshot.collection("c").unwrap();
    let other_memtable = oc.memtable();
    let foreign = oc
        .search_statistics(&other_memtable)
        .term_infos(body, b"second")
        .unwrap()
        .unwrap();
    let cache = db.block_cache();
    let reads = || {
        let s = cache.stats();
        s.hits + s.misses
    };
    for (segment, view) in views.segments().enumerate() {
        let before = reads();
        let expected = view.postings(body, b"second").unwrap().map(docids);
        let lookup_reads = reads() - before;
        let before = reads();
        let got = view
            .postings_known(body, b"second", Some(&foreign))
            .unwrap()
            .map(docids);
        assert_eq!(got, expected, "segment {segment}");
        assert_eq!(
            reads() - before,
            lookup_reads,
            "segment {segment}: looked up, as without infos"
        );
        if segment == 1 {
            assert!(lookup_reads >= 1, "the info's block");
        }
    }
}

#[test]
fn a_view_given_the_infos_leaves_the_deleted_documents_out_as_the_lookup_does() {
    let mut db = database();
    // Delete two documents of the second segment: the next commit writes a tombstone sidecar for it.
    db.delete("c", "d1-1", Durability::Buffered).unwrap();
    db.delete("c", "d1-3", Durability::Buffered).unwrap();
    db.commit().unwrap();
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let body = c.schema().field("body").unwrap().id();
    let memtable = c.memtable();
    let stats = c.search_statistics(&memtable);
    let views = c.views(&memtable).unwrap();
    let mut deleted_seen = 0;
    for term in ["shared", "second"] {
        let infos = stats.term_infos(body, term.as_bytes()).unwrap().unwrap();
        for (segment, view) in views.segments().enumerate() {
            let looked_up = view.postings(body, term.as_bytes()).unwrap().map(docids);
            let known = view
                .postings_known(body, term.as_bytes(), Some(&infos))
                .unwrap()
                .map(docids);
            assert_eq!(known, looked_up, "{term} in segment {segment}");
            // The segment's `df` still counts the deleted documents (SPEC §7.2); the iterator leaves them out.
            if let Some(ids) = &known {
                let df = infos.slots()[segment].1.as_ref().unwrap().df();
                if ids.len() < usize::try_from(df).unwrap() {
                    deleted_seen += 1;
                    assert_eq!(ids.len(), 3, "{term} in segment {segment}");
                    assert!(!ids.contains(&1) && !ids.contains(&3), "{term}: {ids:?}");
                }
            }
        }
    }
    assert_eq!(deleted_seen, 2, "both terms of the tombstoned segment");
}
