//! The bounding pairs of a postings block (ROADMAP 15.2.33; SPEC §5.1, §5.3.2, §7.2, §7.3; ADR-0071): what a `Skip`
//! entry of a segment written today carries, and what the scorer makes of it.
//!
//! Invariants:
//! 1. A segment written today has `incompat_flags` bit 0, `skip_pairs`, and nothing else; it verifies.
//! 2. Every block of a list with `Skip` entries (`df ≥ 128`) has one to `BLOCK_PAIRS` pairs, `tf` strictly
//!    decreasing and `norm` strictly decreasing; the first's `tf` is the block's largest frequency and the last's
//!    `norm` its smallest norm byte; every document of the block is covered by some pair. `shallow_advance` and
//!    `block_max` give the same pairs.
//! 3. `TermScorer::block_bound` of a block is the largest `TermScorer::score` of its documents, bit for bit, when
//!    the block's frontier has at most `BLOCK_PAIRS` pairs (the writer stores the frontier whole), and at least it
//!    otherwise (merged groups), with exactly `BLOCK_PAIRS` pairs stored then.
//! 4. Under other statistics (another document count and average field length) the bound is still at least every
//!    document's score, and still the best document's where the frontier fits.
//! 5. A merge of two segments (one with tombstones) writes a segment with the flag whose pairs satisfy 2.
//! 6. A memtable view's block is one pair, `(max_tf, min_norm)` of the list's visible documents (SPEC §7.3: the
//!    memtable takes no threshold).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    missing_docs
)] // Tests: inputs are fixed or seeded.

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{Database, DatabaseOptions, ManualClock, SegmentIds};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeSource, merge};
use persia_engine::query::TermQuery;
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldId, FieldKind, SchemaBuilder, TextOptions,
};
use persia_engine::score::{FieldHit, TermScorer};
use persia_engine::segment::{
    BLOCK_PAIRS, BlockMax, INCOMPAT_SKIP_PAIRS, ReadError, Segment, SegmentBuilder, SegmentMeta,
    SegmentWriter, WriteOptions, covered,
};
use persia_engine::stats::{FieldTotals, SegmentStatistics, StatisticsProvider};
use persia_engine::view::{NormReader, PostingsIterator, SearchView, SegmentView};
use persia_engine::wal::Durability;
use persia_format::ByteSource;
use persia_storage::container::sim::SimFile;

const BLOCK: usize = 128;
const TERM: &str = "t";

/// xorshift64*, seeded: the corpora are fixed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn schema() -> (CollectionSchema, FieldId) {
    let ws = AnalyzerRef::new("whitespace", 1).unwrap();
    let schema = SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default().analyzer(ws)))
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    (schema, body)
}

/// A document holding [`TERM`] `tf` times among `len − tf` distinct filler words: field length `len`.
fn doc(id: &str, body: FieldId, tf: u32, len: u32) -> Document {
    assert!(tf >= 1 && len >= tf);
    let words: Vec<String> = (0..tf)
        .map(|_| TERM.to_owned())
        .chain((0..len - tf).map(|j| format!("f{j}")))
        .collect();
    Document::new(id).with(body, Value::String(words.join(" ")))
}

/// `n` documents with frequencies `1..=6` and lengths from a few words to a few hundred, varied independently.
fn varied(seed: u64, n: usize, body: FieldId, prefix: &str) -> Vec<Document> {
    let mut rng = Rng(seed | 1);
    (0..n)
        .map(|i| {
            let tf = 1 + rng.below(6) as u32;
            let len = tf + rng.below(300) as u32;
            doc(&format!("{prefix}{i}"), body, tf, len)
        })
        .collect()
}

fn write(schema: &CollectionSchema, docs: &[Document], id: u128) -> Vec<u8> {
    let mut b = SegmentBuilder::new(schema, &AnalyzerRegistry::builtin()).unwrap();
    for d in docs {
        b.add(d).unwrap();
    }
    let meta = SegmentMeta {
        segment_id: id,
        created_at: 0,
        merge_generation: 0,
    };
    SegmentWriter::new(&b, meta).finish().unwrap()
}

fn open(schema: &CollectionSchema, bytes: Vec<u8>) -> Segment {
    Segment::open(ByteSource::new(bytes.into()), schema).unwrap()
}

/// The `(tf, norm)` of every document of the block ending at `last_docid` from `target`, with the docids.
fn block_docs(
    view: &SegmentView<'_>,
    body: FieldId,
    target: u32,
    last_docid: u32,
) -> Vec<(u32, u32, u8)> {
    let mut postings = view.postings(body, TERM.as_bytes()).unwrap().unwrap();
    let mut norms = view.norms(body).unwrap();
    let mut out = Vec::new();
    let mut doc = postings.advance(target).unwrap();
    while let Some(d) = doc {
        if d > last_docid {
            break;
        }
        out.push((d, postings.freq().unwrap(), norms.get(d).unwrap()));
        doc = postings.next().unwrap();
    }
    out
}

/// The frontier of `docs` (SPEC §5.3.2): the pairs no other pair covers, by `tf` descending.
fn frontier(docs: &[(u32, u32, u8)]) -> Vec<(u32, u8)> {
    let mut pairs: Vec<(u32, u8)> = docs.iter().map(|&(_, tf, norm)| (tf, norm)).collect();
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<(u32, u8)> = Vec::new();
    for (tf, norm) in pairs {
        if out.last().is_none_or(|last| norm < last.1) {
            out.push((tf, norm));
        }
    }
    out
}

/// Invariant 2 on one block: the pairs' count, order, extremes and coverage of `docs`.
fn check_block(block: &BlockMax, docs: &[(u32, u32, u8)], what: &str) {
    let pairs = block.pairs();
    assert!(
        (1..=BLOCK_PAIRS).contains(&pairs.len()),
        "{what}: {} pairs",
        pairs.len()
    );
    for w in pairs.windows(2) {
        assert!(
            w[1].tf < w[0].tf && w[1].norm < w[0].norm,
            "{what}: pairs out of order {pairs:?}"
        );
    }
    let max_tf = docs.iter().map(|d| d.1).max().unwrap();
    let min_norm = docs.iter().map(|d| d.2).min().unwrap();
    assert_eq!(
        (block.max_tf(), block.min_norm()),
        (max_tf, min_norm),
        "{what}: extremes of {pairs:?}"
    );
    assert_eq!(
        (pairs[0].tf, pairs[pairs.len() - 1].norm),
        (max_tf, min_norm)
    );
    for &(d, tf, norm) in docs {
        assert!(
            covered(pairs, tf, norm),
            "{what}: doc {d} ({tf}, {norm}) is not covered by {pairs:?}"
        );
    }
}

/// Invariant 2 over every block of [`TERM`]'s list in `segment`: the blocks, each with its documents.
/// A block's bounds and its documents as `(docid, tf, norm)`.
type Block = (BlockMax, Vec<(u32, u32, u8)>);

fn check_blocks(segment: &Segment, body: FieldId) -> Vec<Block> {
    let view = SegmentView::new(segment, None);
    let mut postings = view.postings(body, TERM.as_bytes()).unwrap().unwrap();
    assert!(
        postings.df() as usize >= BLOCK,
        "df {} gives no Skip entry",
        postings.df()
    );
    let mut out = Vec::new();
    let mut target = 0_u32;
    while let Some(block) = postings.shallow_advance(target).unwrap() {
        let docs = block_docs(&view, body, target, block.last_docid);
        assert!(!docs.is_empty() && docs.len() <= BLOCK);
        check_block(&block, &docs, &format!("block from {target}"));
        // `block_max` on a document of the block gives the same entry.
        let mut cursor = view.postings(body, TERM.as_bytes()).unwrap().unwrap();
        cursor.advance(docs[0].0).unwrap();
        assert_eq!(cursor.block_max().unwrap(), block);
        out.push((block, docs));
        let Some(next) = block.last_docid.checked_add(1) else {
            break;
        };
        target = next;
    }
    assert!(out.len() >= 2, "{} blocks", out.len());
    out
}

fn scorer(
    schema: &CollectionSchema,
    body: FieldId,
    stats: &(impl StatisticsProvider + ?Sized),
) -> TermScorer {
    TermScorer::for_term(
        &TermQuery {
            field: body,
            term: TERM.to_owned(),
        },
        schema,
        stats,
    )
    .unwrap()
}

/// Invariants 3 and 4 on one block under `scorer`: the bound against the documents' scores.
fn check_bound(scorer: &TermScorer, block: &BlockMax, docs: &[(u32, u32, u8)], what: &str) {
    let bound = scorer.block_bound(&[Some(*block)]);
    let best = docs
        .iter()
        .map(|&(_, tf, norm)| scorer.score(&[Some(FieldHit { tf, norm })]))
        .fold(f64::MIN, f64::max);
    assert!(best <= bound, "{what}: best {best} above bound {bound}");
    let frontier = frontier(docs);
    if frontier.len() <= BLOCK_PAIRS {
        assert_eq!(
            bound.to_bits(),
            best.to_bits(),
            "{what}: bound {bound} is not the best score {best} (frontier {frontier:?})"
        );
        // The frontier is stored whole.
        let stored: Vec<(u32, u8)> = block.pairs().iter().map(|p| (p.tf, p.norm)).collect();
        assert_eq!(stored, frontier, "{what}");
    } else {
        assert_eq!(
            block.pairs().len(),
            BLOCK_PAIRS,
            "{what}: a long frontier merged"
        );
    }
}

/// Invariant 4's statistics: `docs` times the document count, `len` times the average field length of `inner`.
struct Skewed<'a> {
    inner: &'a SegmentStatistics,
    docs: f64,
    len: f64,
}

impl StatisticsProvider for Skewed<'_> {
    fn doc_count(&self) -> u64 {
        (self.inner.doc_count() as f64 * self.docs).max(1.0) as u64
    }

    fn field(&self, field: FieldId) -> FieldTotals {
        let t = self.inner.field(field);
        FieldTotals {
            docs_with_field: t.docs_with_field.max(1),
            sum_field_len: ((t.sum_field_len as f64 * self.len) as u64).max(1),
        }
    }

    fn df(&self, field: FieldId, term: &[u8]) -> Result<u64, ReadError> {
        self.inner.df(field, term)
    }
}

/// Invariants 1 and 2 on a long list of varied frequencies and lengths.
#[test]
fn a_segment_written_today_carries_valid_pairs_on_every_block() {
    let (schema, body) = schema();
    let docs = varied(3, 1000, body, "d");
    let segment = open(&schema, write(&schema, &docs, 1));
    assert!(segment.skip_pairs());
    assert_eq!(segment.incompat_flags(), INCOMPAT_SKIP_PAIRS);
    segment.verify().unwrap();
    let blocks = check_blocks(&segment, body);
    assert_eq!(blocks.len(), 1000_usize.div_ceil(BLOCK));
    // The corpus is varied enough that some block stores more than one pair.
    assert!(blocks.iter().any(|(b, _)| b.pairs().len() > 1));
}

/// Blocks built to have frontiers of exactly 1 to 6 pairs: higher frequencies on longer documents, so no pair
/// covers another. Block `k` cycles through the first `k + 1` of them.
fn staircase(body: FieldId) -> Vec<Document> {
    const STEPS: [(u32, u32); 6] = [(1, 10), (2, 20), (3, 30), (4, 50), (5, 70), (6, 100)];
    (0..6 * BLOCK)
        .map(|i| {
            let k = i / BLOCK;
            let (tf, len) = STEPS[i % (k + 1)];
            doc(&format!("d{i}"), body, tf, len)
        })
        .collect()
}

/// Invariant 3: the bound is the best document's score where the frontier fits, merged (and still a bound)
/// beyond. The frontiers here are 1, 2, 3, 4, 5 and 6 pairs long, one block each.
#[test]
fn the_block_bound_is_the_best_documents_score_where_the_frontier_fits() {
    let (schema, body) = schema();
    let segment = Arc::new(open(&schema, write(&schema, &staircase(body), 2)));
    segment.verify().unwrap();
    let blocks = check_blocks(&segment, body);
    let sizes: Vec<usize> = blocks
        .iter()
        .map(|(_, docs)| frontier(docs).len())
        .collect();
    assert_eq!(sizes, [1, 2, 3, 4, 5, 6]);
    let stored: Vec<usize> = blocks.iter().map(|(b, _)| b.pairs().len()).collect();
    assert_eq!(stored, [1, 2, 3, 4, 4, 4]);
    let stats = SegmentStatistics::new(&Arc::new(schema.clone()), &[Arc::clone(&segment)]);
    let scorer = scorer(&schema, body, &stats);
    for (i, (block, docs)) in blocks.iter().enumerate() {
        check_bound(&scorer, block, docs, &format!("block {i}"));
    }
    // A merged block stores a pair no document has: a group's pair takes the largest frequency of one document and
    // the shortest field of another (every document here is on the frontier, so a stored pair that is not a
    // document's is a merged group), and its documents' own pairs are all still covered (`check_blocks`).
    for (block, docs) in &blocks[4..] {
        let merged = block
            .pairs()
            .iter()
            .filter(|p| {
                !docs
                    .iter()
                    .any(|&(_, tf, norm)| (tf, norm) == (p.tf, p.norm))
            })
            .count();
        assert!(merged >= 1, "no merged group in {:?}", block.pairs());
    }
}

/// Invariants 3 and 4 over the varied corpus: tight where the frontier fits, a bound everywhere, under the
/// segment's own statistics and under two others.
#[test]
fn the_bound_holds_and_stays_tight_under_other_statistics() {
    let (schema, body) = schema();
    // Uniform frequencies and lengths rarely give a frontier longer than four: the staircase's blocks (frontiers of
    // 1 to 6) follow, so both branches of invariant 3 are taken.
    let mut docs = varied(5, 1500, body, "v");
    docs.extend(staircase(body));
    let segment = Arc::new(open(&schema, write(&schema, &docs, 3)));
    let blocks = check_blocks(&segment, body);
    let (fits, merged): (Vec<_>, Vec<_>) = blocks
        .iter()
        .partition(|(_, docs)| frontier(docs).len() <= BLOCK_PAIRS);
    assert!(
        !fits.is_empty() && !merged.is_empty(),
        "{} fit, {} merged: a branch of invariant 3 is never taken",
        fits.len(),
        merged.len()
    );
    let stats = SegmentStatistics::new(&Arc::new(schema.clone()), &[Arc::clone(&segment)]);
    for (docs_scale, len) in [(1.0, 1.0), (1.0, 0.01), (1000.0, 100.0)] {
        let skewed = Skewed {
            inner: &stats,
            docs: docs_scale,
            len,
        };
        let scorer = scorer(&schema, body, &skewed);
        for (i, (block, docs)) in blocks.iter().enumerate() {
            check_bound(
                &scorer,
                block,
                docs,
                &format!("block {i} under x{docs_scale} documents, x{len} lengths"),
            );
        }
    }
}

/// Invariant 5: a merge of two segments, the first with tombstones, writes a segment with the flag and valid pairs.
#[test]
fn a_merge_writes_a_segment_with_the_flag_and_valid_pairs() {
    let (schema, body) = schema();
    let first = open(&schema, write(&schema, &varied(11, 700, body, "a"), 4));
    let second = open(&schema, write(&schema, &varied(13, 500, body, "b"), 5));
    let deleted = (0..700_u32).filter(|d| d % 3 == 0).collect();
    let tombstones = first.tombstones(deleted).unwrap();
    let sources = [
        MergeSource {
            segment: &first,
            tombstones: Some(&tombstones),
        },
        MergeSource {
            segment: &second,
            tombstones: None,
        },
    ];
    let merged = merge(&schema, &AnalyzerRegistry::builtin(), &sources)
        .unwrap()
        .unwrap();
    let segment = open(
        &schema,
        merged.write(6, 1, WriteOptions::default()).unwrap(),
    );
    assert!(segment.skip_pairs());
    assert_eq!(segment.incompat_flags(), INCOMPAT_SKIP_PAIRS);
    segment.verify().unwrap();
    assert_eq!(segment.doc_count(), 700 - 234 + 500);
    let blocks = check_blocks(&segment, body);
    assert_eq!(blocks.len(), (700_usize - 234 + 500).div_ceil(BLOCK));
    let stats = SegmentStatistics::new(&Arc::new(schema.clone()), &[Arc::new(segment)]);
    let scorer = scorer(&schema, body, &stats);
    for (i, (block, docs)) in blocks.iter().enumerate() {
        check_bound(&scorer, block, docs, &format!("merged block {i}"));
    }
}

/// Invariant 6: the memtable's block is one pair, the list's `(max_tf, min_norm)` over its visible documents.
#[test]
fn a_memtable_block_is_one_pair_of_max_tf_and_min_norm() {
    let (schema, body) = schema();
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)),
        segment_ids: SegmentIds::seeded(1),
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [7; 16], options).unwrap();
    db.create_collection(schema.clone()).unwrap();
    for d in varied(17, 300, body, "m") {
        db.put("c", &d, Durability::Buffered).unwrap();
    }
    // A replaced document and a deleted one: the bounds are over the visible versions only. `m0`'s new version
    // has the largest frequency of the list (9, where `varied` gives at most 6); `m1`'s would have (20) but it is
    // deleted.
    db.put("c", &doc("m0", body, 9, 9), Durability::Buffered)
        .unwrap();
    db.put("c", &doc("m1", body, 20, 20), Durability::Buffered)
        .unwrap();
    db.delete("c", "m1", Durability::Buffered).unwrap();
    let snapshot = db.snapshot();
    let coll = snapshot.collection("c").unwrap();
    assert!(coll.segments().is_empty(), "nothing is committed");
    let view = coll.memtable();
    let mut postings = view.postings(body, TERM.as_bytes()).unwrap().unwrap();
    let shallow = postings.shallow_advance(0).unwrap().unwrap();
    assert_eq!(shallow.pairs().len(), 1);
    // Walk the list for its real extremes.
    let mut norms = view.norms(body).unwrap();
    let (mut max_tf, mut min_norm, mut last) = (0, u8::MAX, None);
    while let Some(d) = postings.next().unwrap() {
        max_tf = max_tf.max(postings.freq().unwrap());
        min_norm = min_norm.min(norms.get(d).unwrap());
        last = Some(d);
        assert_eq!(postings.block_max().unwrap(), shallow);
    }
    assert_eq!(
        (
            shallow.max_tf(),
            shallow.min_norm(),
            Some(shallow.last_docid)
        ),
        (max_tf, min_norm, last)
    );
    // The replaced `m0` sets the frequency; the deleted `m1` is not seen.
    assert_eq!(shallow.pairs()[0].tf, 9);
    assert_eq!(shallow.pairs()[0].norm, min_norm);
}

/// Invariant 7: a word's block bound, which `WordMatcher` takes from each field's addend bound cached by the block's
/// last docid (ROADMAP 15.2.33), is `TermScorer::block_bound` of the fields' blocks at that target, bit for bit, at
/// every target: several inside one block (the cache reused), across blocks (refreshed), for a `combined` word over two
/// fields whose blocks end at different docids. A cache that returned another block's bound would differ here, though
/// a higher one would pass every soundness test.
#[test]
fn a_cached_block_bound_is_the_bound_of_the_blocks_at_every_target() {
    use persia_engine::query::{CombinedQuery, Query, WeightedTerm};
    use persia_engine::search::{Matcher, Pruning, SearchPlan};

    let ws = AnalyzerRef::new("whitespace", 1).unwrap();
    let schema = SchemaBuilder::new("c")
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(ws.clone())),
        )
        .field(
            "title",
            FieldKind::Text(TextOptions::default().analyzer(ws)),
        )
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    let title = schema.field("title").unwrap().id();
    // `title` holds the term in two documents of three, `body` in all: the fields' blocks end at different docids.
    let mut rng = Rng(23);
    let docs: Vec<Document> = (0..1500)
        .map(|i| {
            let mut d = doc(
                &format!("d{i}"),
                body,
                1 + rng.below(6) as u32,
                8 + rng.below(200) as u32,
            );
            if i % 3 != 0 {
                let (tf, len) = (1 + rng.below(4) as u32, 6 + rng.below(40) as u32);
                let words: Vec<String> = (0..tf)
                    .map(|_| TERM.to_owned())
                    .chain((0..len - tf).map(|j| format!("g{j}")))
                    .collect();
                d = d.with(title, Value::String(words.join(" ")));
            }
            d
        })
        .collect();
    let segment = Arc::new(open(&schema, write(&schema, &docs, 7)));
    assert!(segment.skip_pairs());
    let schema = Arc::new(schema);
    let stats = SegmentStatistics::new(&schema, &[Arc::clone(&segment)]);
    let view = SegmentView::new(&segment, None);
    let combined = CombinedQuery {
        fields: vec![
            WeightedTerm {
                field: body,
                term: TERM.into(),
                weight: 1.0,
            },
            WeightedTerm {
                field: title,
                term: TERM.into(),
                weight: 2.5,
            },
        ],
    };
    let scorer = TermScorer::for_combined(&combined, &schema, &stats).unwrap();
    let plan = SearchPlan::new(&Query::Combined(combined), &schema, &stats).unwrap();
    let mut m = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
    let mut fields = [
        view.postings(body, TERM.as_bytes()).unwrap().unwrap(),
        view.postings(title, TERM.as_bytes()).unwrap().unwrap(),
    ];
    let (mut checked, mut repeated) = (0, 0);
    let mut last_up_to = None;
    // Targets only grow, as a matcher's do; steps of 37 put several targets inside each 128-document block.
    for target in (0..1500_u32).step_by(37) {
        let Some(bound) = m.block_bound(target).unwrap() else {
            break;
        };
        let blocks: Vec<Option<BlockMax>> = fields
            .iter_mut()
            .map(|p| p.shallow_advance(target).unwrap())
            .collect();
        let up_to = blocks.iter().flatten().map(|b| b.last_docid).min().unwrap();
        assert_eq!(bound.up_to, up_to, "target {target}");
        assert_eq!(
            bound.score.to_bits(),
            scorer.block_bound(&blocks).to_bits(),
            "target {target}: the matcher's bound {} against the blocks' {}",
            bound.score,
            scorer.block_bound(&blocks)
        );
        checked += 1;
        if last_up_to == Some(up_to) {
            repeated += 1;
        }
        last_up_to = Some(up_to);
    }
    assert!(
        checked > 20 && repeated > 10,
        "{checked} targets, {repeated} in an earlier target's block"
    );
}
