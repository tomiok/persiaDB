//! What a single-term search does, counted (ROADMAP 15.2.18): blocks decoded and skipped by bound, documents scored,
//! heap offers and threshold updates (`persia_engine::search::counters`, `test-hooks` only), on the 13-segment
//! collection of `benches/search.rs`'s `search_fixed_cost` (the same generator and seed), and the ideal skip rate:
//! the blocks whose bound is at most the view's final 10th score, the most block-max WAND could skip. The ignored
//! test reads the same counters on the 200k MS MARCO index of `benches/compare` when `PERSIA_PROFILE_INDEX` names it,
//! and another what the term-level bound costs on its lists shorter than a block (ROADMAP 15.2.37).
//! Every search runs on the calling thread: the counters are thread-local.

#![cfg(feature = "test-hooks")]
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

use std::sync::Arc;
use std::time::Instant;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CollectionSnapshot, Database, DatabaseOptions, Execution, ManualClock, ReadOnlyDatabase,
    SearchRequest, SegmentIds, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{BoolQuery, DefaultFields, Query, QueryLimits, TermQuery};
use persia_engine::schema::{FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
use persia_engine::score::{FieldHit, TermScorer};
use persia_engine::search::test_hooks::{self as counters, Counters};
use persia_engine::search::{Matcher, Projection, Pruning, SearchPlan, collect};
use persia_engine::stats::StatisticsProvider;
use persia_engine::view::{SearchView, SegmentView};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

const DOCS: u64 = 50_000;
const SEGMENTS: u64 = 13;
const VOCABULARY: u64 = 200;
const BLOCK: u64 = 128;

/// xorshift64*: the bench's generator and seed, so the collection is the bench's.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn word(&mut self) -> u64 {
        let a = self.next() % VOCABULARY;
        let b = self.next() % VOCABULARY;
        a.min(b)
    }
}

/// `search_fixed_cost`'s collection: 50 000 documents in 13 segments, never merged.
fn fixture() -> (Database<SimFile>, FieldId) {
    let schema = SchemaBuilder::new("bench")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("price", FieldKind::I64 { stored: true })
        .field("at", FieldKind::Datetime { stored: false })
        .field(
            "tag",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .build()
        .unwrap();
    let id = |name: &str| schema.field(name).unwrap().id();
    let (body, price, tag, at) = (id("body"), id("price"), id("tag"), id("at"));
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(1),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: usize::try_from(SEGMENTS).unwrap() + 1,
                ..MergePolicy::default()
            },
            ..MergeOptions::default()
        },
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [1; 16], options).unwrap();
    db.create_collection(schema).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for i in 0..DOCS {
        let len = 5 + rng.next() % 30;
        let text: Vec<String> = (0..len).map(|_| format!("w{}", rng.word())).collect();
        let doc = Document::new(format!("d{i}"))
            .with(body, Value::String(text.join(" ")))
            .with(price, Value::I64(i64::try_from(rng.next() % 1000).unwrap()))
            .with(tag, Value::String(format!("t{}", rng.next() % 10)))
            .with(
                at,
                Value::Datetime(1_700_000_000_000_000 + i64::try_from(i).unwrap() * 1_000_000),
            );
        db.put("bench", &doc, Durability::Buffered).unwrap();
        if (i + 1) % DOCS.div_ceil(SEGMENTS) == 0 {
            db.commit().unwrap();
        }
    }
    db.commit().unwrap();
    (db, body)
}

/// The term's `df` summed over the segments, and its postings blocks (128 documents each, the last one shorter).
fn df_and_blocks(coll: &CollectionSnapshot, field: FieldId, term: &[u8]) -> (u64, u64) {
    let mut df = 0;
    let mut blocks = 0;
    for view in coll.segment_views() {
        if let Some(p) = view.postings(field, term).unwrap() {
            let d = u64::from(p.df());
            df += d;
            blocks += d.div_ceil(BLOCK);
        }
    }
    (df, blocks)
}

/// The most block-max WAND could skip: per segment, the blocks whose bound (`max_tf`, `min_norm`) scores at most the
/// segment's final 10th score. A segment with fewer than 10 hits has no threshold, so none.
fn ideal_skips(
    coll: &CollectionSnapshot,
    plan: &SearchPlan,
    scorer: &TermScorer,
    field: FieldId,
    term: &[u8],
) -> u64 {
    let mut ideal = 0;
    for view in coll.segment_views() {
        let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
        let hits = collect(&mut matcher, 10).unwrap();
        let Some(threshold) = hits.get(9).map(|h| h.score) else {
            continue;
        };
        let Some(mut postings) = view.postings(field, term).unwrap() else {
            continue;
        };
        let mut target = 0_u32;
        while let Some(block) = postings.shallow_advance(target).unwrap() {
            if scorer.block_bound(&[Some(block)]) <= threshold {
                ideal += 1;
            }
            let Some(next) = block.last_docid.checked_add(1) else {
                break;
            };
            target = next;
        }
    }
    ideal
}

/// `ideal_skips` with two bounds per block (ROADMAP 15.2.30): the stored one (`max_tf` and `min_norm` scored
/// together, SPEC §5.3.2) and a tight one, the best score any document of the block actually has (the frequency and
/// norm of one document, what Tantivy's skip list stores per block). Returns `(stored, tight)`: the blocks each bound
/// would let the view's final threshold skip. `stored` is `ideal_skips`'s count, computed again as a check.
fn tight_ideal_skips(
    coll: &CollectionSnapshot,
    plan: &SearchPlan,
    scorer: &TermScorer,
    field: FieldId,
    term: &[u8],
) -> (u64, u64) {
    let (mut stored, mut tight) = (0, 0);
    for view in coll.segment_views() {
        let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
        let hits = collect(&mut matcher, 10).unwrap();
        let Some(threshold) = hits.get(9).map(|h| h.score) else {
            continue;
        };
        let Some(mut blocks) = view.postings(field, term).unwrap() else {
            continue;
        };
        let Some(mut docs) = view.postings(field, term).unwrap() else {
            continue;
        };
        let mut norms = view.norms(field).unwrap();
        let mut target = 0_u32;
        while let Some(block) = blocks.shallow_advance(target).unwrap() {
            if scorer.block_bound(&[Some(block)]) <= threshold {
                stored += 1;
            }
            let mut best = f64::MIN;
            let mut doc = docs.advance(target).unwrap();
            while let Some(d) = doc {
                if d > block.last_docid {
                    break;
                }
                let hit = FieldHit {
                    tf: docs.freq().unwrap(),
                    norm: norms.get(d).unwrap(),
                };
                best = best.max(scorer.score(&[Some(hit)]));
                doc = docs.next().unwrap();
            }
            if best <= threshold {
                tight += 1;
            }
            let Some(next) = block.last_docid.checked_add(1) else {
                break;
            };
            target = next;
        }
    }
    (stored, tight)
}

fn request() -> SearchRequest {
    SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    }
}

const HEADER: &str = "| query | df | blocks | decoded | skipped actual | skipped ideal | docs scored | heap kept | threshold updates | bounds taken | norm misses | µs |";

fn row(name: &str, df: u64, blocks: u64, ideal: u64, c: &Counters, micros: f64) -> String {
    format!(
        "| {name} | {df} | {blocks} | {} | {} | {ideal} | {} | {} | {} | {} | {} | {micros:.1} |",
        c.blocks_decoded,
        c.blocks_skipped_by_bound,
        c.docs_scored,
        c.heap_kept,
        c.threshold_updates,
        c.bounds_taken,
        c.norm_block_misses
    )
}

/// One query of the 200k index (ROADMAP 15.2.30: the `term` row split by `df`): the row's columns after the query's
/// id, its words, the analyzed terms and each term's `df` per segment view, in view order.
const PER_QUERY_HEADER: &str = "| query | words | terms | df per view | df | blocks | decoded | skipped actual | skipped ideal | docs scored | heap kept | threshold updates | bounds taken | norm misses | µs | skipped ideal, tight bound |";

/// The ideal skip rate needs one term and its scorer: the `term` row's shape (0 for any other query). `tight` is
/// the same count with the block's best document's own score as the bound (ROADMAP 15.2.30); the stored bound's
/// count is computed both ways and must agree.
fn ideal_and_tight(
    coll: &CollectionSnapshot,
    plan: &SearchPlan,
    stats: &(impl StatisticsProvider + ?Sized),
    terms: &[(FieldId, Vec<u8>)],
) -> (u64, u64) {
    let [(field, term)] = terms else {
        return (0, 0);
    };
    let scorer = TermScorer::for_term(
        &TermQuery {
            field: *field,
            term: String::from_utf8_lossy(term).into_owned(),
        },
        coll.schema(),
        stats,
    )
    .unwrap();
    let ideal = ideal_skips(coll, plan, &scorer, *field, term);
    let (stored, tight) = tight_ideal_skips(coll, plan, &scorer, *field, term);
    assert_eq!(stored, ideal, "the two ideal counts differ");
    // The stored pairs cover every document (SPEC §5.3.2), so their bound is at least the block's best score: a
    // block the stored bound lets the threshold skip, the tight one does too (ROADMAP 15.2.33).
    assert!(
        stored <= tight,
        "stored bound skips {stored}, the tight ideal only {tight}"
    );
    (ideal, tight)
}

/// One query's line under `PER_QUERY_HEADER` without its last column: the id, the words, the leaf terms as analyzed
/// and each one's `df` per view, then `row`'s columns from `(df, blocks, ideal)`.
fn per_query_row(
    coll: &CollectionSnapshot,
    id: &str,
    words: &[&str],
    terms: &[(FieldId, Vec<u8>)],
    (df, blocks, ideal): (u64, u64, u64),
    c: &Counters,
    micros: f64,
) -> String {
    let analyzed: Vec<String> = terms
        .iter()
        .map(|(_, t)| String::from_utf8_lossy(t).into_owned())
        .collect();
    let per_view: Vec<String> = terms
        .iter()
        .map(|(f, t)| {
            view_dfs(coll, *f, t)
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect();
    row(
        &format!(
            "{id} | {} | {} | {}",
            words.join(" "),
            analyzed.join(" "),
            per_view.join(" ; ")
        ),
        df,
        blocks,
        ideal,
        c,
        micros,
    )
}

/// The term's `df` in each segment view, in view order: a view without the term reads 0.
fn view_dfs(coll: &CollectionSnapshot, field: FieldId, term: &[u8]) -> Vec<u64> {
    coll.segment_views()
        .map(|view| {
            view.postings(field, term)
                .unwrap()
                .map_or(0, |p| u64::from(p.df()))
        })
        .collect()
}

/// The counters of `w3` (about a third of the documents), `w100` (about 0.5 %) and `w199` (27 documents) over 13
/// segments reconcile with the term's `df` and its blocks: no more documents scored than `df`, no more blocks
/// decoded or skipped than there are, frequencies decoded at most once per decoded block, 10 hits kept at least.
#[test]
fn single_term_counters_reconcile_with_df_and_blocks() {
    let (db, body) = fixture();
    let snapshot = db.snapshot();
    let coll = snapshot.collection("bench").unwrap();
    assert_eq!(coll.segments().len(), usize::try_from(SEGMENTS).unwrap());
    let memtable = coll.memtable();
    let views = coll.views(&memtable).unwrap();
    let stats = coll.search_statistics(&memtable);
    let exec = Execution::default().threads(Threads::Current);
    println!("{HEADER}");
    for word in ["w3", "w100", "w199"] {
        let term = TermQuery {
            field: body,
            term: word.into(),
        };
        let plan = SearchPlan::new(&Query::Term(term.clone()), coll.schema(), &stats).unwrap();
        let scorer = TermScorer::for_term(&term, coll.schema(), &stats).unwrap();
        let (df, blocks) = df_and_blocks(coll, body, word.as_bytes());
        assert_eq!(df, stats.df(body, word.as_bytes()).unwrap());
        counters::reset();
        let start = Instant::now();
        let hits = views.search_with(&plan, &request(), &exec).unwrap().hits;
        let micros = start.elapsed().as_secs_f64() * 1e6;
        let c = counters::snapshot();
        assert_eq!(hits.len(), usize::try_from(df.min(10)).unwrap());
        assert!(
            c.docs_scored <= df,
            "{word}: scored {} of df {df}",
            c.docs_scored
        );
        // A block can be both decoded (its first documents scored before a threshold arrived) and then skipped for
        // the rest of it, so the two are bounded by the block count each, not together.
        assert!(
            c.blocks_decoded <= blocks && c.blocks_skipped_by_bound <= blocks,
            "{word}: decoded {} and skipped {} over {blocks} blocks",
            c.blocks_decoded,
            c.blocks_skipped_by_bound
        );
        assert!(c.freq_blocks_decoded <= c.blocks_decoded);
        assert!(c.heap_kept >= df.min(10));
        // The block path offers the heap only the documents not below its threshold (ROADMAP 15.2.34): on a long
        // list, a small part of those scored; every kept hit was offered.
        assert!(
            c.heap_offers >= c.heap_kept && (df < 1000 || c.heap_offers * 2 < c.docs_scored),
            "{word}: {} of {} scored documents offered to the heap, {} kept",
            c.heap_offers,
            c.docs_scored,
            c.heap_kept
        );
        // The block path's runs took their norms from the held norms block as slices (ROADMAP 15.2.34): the path
        // is bit for bit the per-document one, so only this counter tells it ran.
        assert!(
            df < 1000 || c.norm_runs_held > 0,
            "{word}: no run of the block path had its norms held"
        );
        let ideal = ideal_skips(coll, &plan, &scorer, body, word.as_bytes());
        assert!(ideal <= blocks);
        // The per-document path (an explained search, which the block path leaves alone) scores the same
        // documents (ROADMAP 15.2.19): the pass stops where that path stops scoring a block.
        counters::reset();
        let explained = SearchRequest {
            explain: true,
            ..request()
        };
        views.search_with(&plan, &explained, &exec).unwrap();
        let per_document = counters::snapshot();
        assert_eq!(
            per_document.docs_scored, c.docs_scored,
            "{word}: the block path scores {} documents, the per-document path {}",
            c.docs_scored, per_document.docs_scored
        );
        // An explained search decodes blocks again to explain its page's hits, so only the documents scored compare.
        assert!(per_document.blocks_decoded >= c.blocks_decoded);
        println!("{}", row(word, df, blocks, ideal, &c, micros));
    }
}

/// The `(field, term)` leaves of a compiled query: its words, each field of a combined, through `bool` and `boost`.
fn leaf_terms(query: &Query, out: &mut Vec<(FieldId, Vec<u8>)>) {
    match query {
        Query::Term(t) => out.push((t.field, t.term.as_bytes().to_vec())),
        Query::Combined(c) => {
            for w in &c.fields {
                out.push((w.field, w.term.as_bytes().to_vec()));
            }
        }
        Query::Bool(b) => {
            for q in b.must.iter().chain(&b.should) {
                leaf_terms(q, out);
            }
        }
        Query::Boost(b) => leaf_terms(&b.query, out),
        _ => {}
    }
}

#[derive(Default)]
struct Aggregate {
    queries: u64,
    df: u64,
    blocks: u64,
    ideal: u64,
    counters: Counters,
    micros: f64,
}

impl Aggregate {
    fn add(&mut self, df: u64, blocks: u64, ideal: u64, c: &Counters, micros: f64) {
        self.queries += 1;
        self.df += df;
        self.blocks += blocks;
        self.ideal += ideal;
        let s = &mut self.counters;
        s.blocks_decoded += c.blocks_decoded;
        s.freq_blocks_decoded += c.freq_blocks_decoded;
        s.skip_entries_read += c.skip_entries_read;
        s.bounds_taken += c.bounds_taken;
        s.blocks_skipped_by_bound += c.blocks_skipped_by_bound;
        s.docs_scored += c.docs_scored;
        s.heap_kept += c.heap_kept;
        s.threshold_updates += c.threshold_updates;
        s.norm_block_misses += c.norm_block_misses;
        self.micros += micros;
    }
}

/// The same counters on the comparison harness's 200k MS MARCO index (`benches/compare`, ROADMAP 15.2.18), opened
/// read-only, over the `term` and `and` rows of its query file: per row, the sums over its 200 queries and the mean
/// microseconds per query (context: the governor is not controlled here). `PERSIA_PROFILE_INDEX` names the index
/// file, `PERSIA_PROFILE_QUERIES` the query file (the tier's `queries-1.jsonl`); both are read as given, never a path built
/// from this crate's directory (the published-crate rule of `xtask`).
#[test]
#[ignore = "ROADMAP 15.2.18: needs PERSIA_PROFILE_INDEX and PERSIA_PROFILE_QUERIES, the 200k MS MARCO index and query file of benches/compare"]
fn counters_on_the_200k_index() {
    let Ok(index) = std::env::var("PERSIA_PROFILE_INDEX") else {
        eprintln!("PERSIA_PROFILE_INDEX unset: nothing to read");
        return;
    };
    let Ok(queries) = std::env::var("PERSIA_PROFILE_QUERIES") else {
        eprintln!("PERSIA_PROFILE_QUERIES unset: nothing to read");
        return;
    };
    let db = ReadOnlyDatabase::open(&index, &AnalyzerRegistry::builtin()).unwrap();
    let snapshot = db.snapshot();
    let coll = snapshot.collection("docs").unwrap();
    let schema = coll.schema();
    println!(
        "index {index}: {} segments, {} documents",
        coll.segments().len(),
        coll.search_statistics(&coll.memtable()).doc_count()
    );
    let memtable = coll.memtable();
    let views = coll.views(&memtable).unwrap();
    let stats = coll.search_statistics(&memtable);
    let exec = Execution::default().threads(Threads::Current);
    let fields = DefaultFields::all(schema);
    let text = std::fs::read_to_string(&queries).unwrap();
    for kind in ["term", "and"] {
        let mut agg = Aggregate::default();
        println!("{PER_QUERY_HEADER}");
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["kind"] != kind {
                continue;
            }
            let words: Vec<&str> = v["words"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|w| w.as_str())
                .collect();
            let compiled =
                coll.compiler()
                    .compile(&words.join(" "), &fields, &QueryLimits::default());
            let plan =
                SearchPlan::with_terms(compiled.query(), schema, &stats, &exec.terms(&views))
                    .unwrap();
            let mut terms = Vec::new();
            leaf_terms(compiled.query(), &mut terms);
            let (mut df, mut blocks) = (0, 0);
            for (field, term) in &terms {
                let (d, b) = df_and_blocks(coll, *field, term);
                df += d;
                blocks += b;
            }
            counters::reset();
            let start = Instant::now();
            views.search_with(&plan, &request(), &exec).unwrap();
            let micros = start.elapsed().as_secs_f64() * 1e6;
            let c = counters::snapshot();
            let (ideal, tight) = if kind == "term" {
                ideal_and_tight(coll, &plan, &stats, &terms)
            } else {
                (0, 0)
            };
            assert!(
                c.docs_scored <= df,
                "{}: scored {} of df {df}",
                v["id"],
                c.docs_scored
            );
            assert!(c.blocks_decoded <= blocks && c.blocks_skipped_by_bound <= blocks);
            println!(
                "{} {tight} |",
                per_query_row(
                    coll,
                    v["id"].as_str().unwrap_or(""),
                    &words,
                    &terms,
                    (df, blocks, ideal),
                    &c,
                    micros
                )
            );
            agg.add(df, blocks, ideal, &c, micros);
        }
        let n = agg.queries.max(1) as f64;
        println!("{HEADER}");
        println!(
            "{}",
            row(
                &format!("{kind} ({} queries, sums; mean µs)", agg.queries),
                agg.df,
                agg.blocks,
                agg.ideal,
                &agg.counters,
                agg.micros / n
            )
        );
    }
}

/// What the term-level bound costs on lists shorter than a block (ROADMAP 15.2.37, the measurement only), on the
/// 200k MS MARCO index of `benches/compare` (`PERSIA_PROFILE_INDEX`, `PERSIA_PROFILE_QUERIES` as for
/// `counters_on_the_200k_index`). A list of fewer than 128 documents has no Skip entry: its one block is bounded by
/// the `TermInfo`'s `max_tf` and `min_norm` (SPEC §5.3.1), taken from different documents, the loose pair, where a
/// longer list's blocks carry their bounding pairs since 15.2.33. Per row, `term`, `and` (the query text, AND as the
/// harness sends it) and `or` (the same words as a `bool` of `should` words, the shape a disjunction and the
/// relaxation's dropped words take; the harness has no `or` row for persia, `benches/compare/EQUIVALENCE.md`), over
/// the segment views in order as a search on the calling thread runs them:
///
/// - `loose`: the list's bound as the matcher has it, its term-level pair scored (`Matcher::max_score` of the word);
///   `tight`: the best score any of its documents has, what its frontier's pairs bound to where the frontier fits
///   (SPEC §5.3.2), so an ideal;
/// - the threshold a view starts from, the 10th best score of the views before it together (the merged threshold of
///   `db::exec::Thresholds`, which on the calling thread covers every earlier view), and the view's final one, the
///   larger of that and its own 10th;
/// - a short list is *reached* when the loose bounds let the view score it at the threshold the view starts from,
///   and *skippable* when the tight ones would not: for `term`, the list's bound above the threshold; for `and`, the
///   sum of the words' bounds (every word in the view, else nothing is scored); for `or`, the list essential in
///   `MaxScore`'s sense, the bounds up to its own (in ascending order) summing above the threshold;
/// - the documents scored per row by the search itself (`counters`), the scale of what a tighter bound could save.
///
/// One field per word is assumed, as the 200k schema has (`body`): a word of several fields would split into one
/// list per field here (`leaf_terms`), each scored alone. On the `term` row the loose bound is checked against the
/// matcher's own `max_score`.
///
/// Counts only: deterministic, so two runs print the same lines.
#[test]
#[ignore = "ROADMAP 15.2.37: needs PERSIA_PROFILE_INDEX and PERSIA_PROFILE_QUERIES, the 200k MS MARCO index and query file of benches/compare"]
fn short_lists_on_the_200k_index() {
    let Ok(index) = std::env::var("PERSIA_PROFILE_INDEX") else {
        eprintln!("PERSIA_PROFILE_INDEX unset: nothing to read");
        return;
    };
    let Ok(queries) = std::env::var("PERSIA_PROFILE_QUERIES") else {
        eprintln!("PERSIA_PROFILE_QUERIES unset: nothing to read");
        return;
    };
    let db = ReadOnlyDatabase::open(&index, &AnalyzerRegistry::builtin()).unwrap();
    let snapshot = db.snapshot();
    let coll = snapshot.collection("docs").unwrap();
    let schema = coll.schema();
    let memtable = coll.memtable();
    let views = coll.views(&memtable).unwrap();
    let stats = coll.search_statistics(&memtable);
    let exec = Execution::default().threads(Threads::Current);
    let fields = DefaultFields::all(schema);
    let text = std::fs::read_to_string(&queries).unwrap();
    println!(
        "index {index}: {} segments, {} documents",
        coll.segments().len(),
        stats.doc_count()
    );
    println!("{SHORT_HEADER}");
    for kind in ["term", "and", "or"] {
        let mut row = ShortRow::default();
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["kind"] != kind {
                continue;
            }
            let words: Vec<&str> = v["words"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|w| w.as_str())
                .collect();
            let compiled =
                coll.compiler()
                    .compile(&words.join(" "), &fields, &QueryLimits::default());
            let mut terms = Vec::new();
            leaf_terms(compiled.query(), &mut terms);
            let query = if kind == "or" {
                Query::Bool(BoolQuery {
                    should: terms
                        .iter()
                        .map(|(field, term)| {
                            Query::Term(TermQuery {
                                field: *field,
                                term: String::from_utf8_lossy(term).into_owned(),
                            })
                        })
                        .collect(),
                    ..BoolQuery::default()
                })
            } else {
                compiled.query().clone()
            };
            let plan = SearchPlan::with_terms(&query, schema, &stats, &exec.terms(&views)).unwrap();
            counters::reset();
            views.search_with(&plan, &request(), &exec).unwrap();
            row.docs_scored += counters::snapshot().docs_scored;
            row.queries += 1;
            let scorers: Vec<TermScorer> = terms
                .iter()
                .map(|(field, term)| {
                    TermScorer::for_term(
                        &TermQuery {
                            field: *field,
                            term: String::from_utf8_lossy(term).into_owned(),
                        },
                        schema,
                        &stats,
                    )
                    .unwrap()
                })
                .collect();
            let id = v["id"].as_str().unwrap_or("");
            add_views(&mut row, (kind, id), coll, &plan, (&terms, &scorers));
        }
        row.print(kind);
    }
}

/// The 10th best of `scores`, the merged threshold of the views they come from; `None` with fewer than 10.
fn tenth(scores: &[f64]) -> Option<f64> {
    let mut s = scores.to_vec();
    s.sort_by(|a, b| b.total_cmp(a));
    s.get(9).copied()
}

/// A word's list in `view`: its loose bound (the `TermInfo`'s pair scored), its tight one (its best document's score)
/// and its `df`; `None` where the view lacks the word.
fn list_bounds(
    view: &SegmentView<'_>,
    field: FieldId,
    term: &[u8],
    scorer: &TermScorer,
) -> Option<(f64, f64, u64)> {
    let mut postings = view.postings(field, term).unwrap()?;
    let info = postings.term_info();
    let bound = FieldHit {
        tf: info.max_tf(),
        norm: info.min_norm(),
    };
    let loose = scorer.score(&[Some(bound)]);
    let mut norms = view.norms(field).unwrap();
    let mut tight = 0.0_f64;
    let mut df = 0_u64;
    while let Some(d) = postings.next().unwrap() {
        let hit = FieldHit {
            tf: postings.freq().unwrap(),
            norm: norms.get(d).unwrap(),
        };
        tight = tight.max(scorer.score(&[Some(hit)]));
        df += 1;
    }
    assert!(
        tight <= loose,
        "a document above its list's bound: {tight} > {loose}"
    );
    Some((loose, tight, df))
}

const SHORT_HEADER: &str = "| row | queries | view lists | short lists | their docs | reached | reached docs | skippable at the start threshold | their docs | skippable at the view's final threshold | their docs | docs scored by the search | loose / tight, short lists: p50 · p90 · p99 · max | long lists: p50 · p90 · p99 · max |";

#[derive(Default)]
struct ShortRow {
    queries: u64,
    lists: u64,
    short: u64,
    short_docs: u64,
    reached: u64,
    reached_docs: u64,
    at_start: u64,
    at_start_docs: u64,
    at_last: u64,
    at_last_docs: u64,
    docs_scored: u64,
    short_ratios: Vec<f64>,
    long_ratios: Vec<f64>,
}

impl ShortRow {
    /// One view's lists of one query, at the threshold the view starts from and its final one.
    fn add_view(
        &mut self,
        kind: &str,
        lists: &[Option<(f64, f64, u64)>],
        start: Option<f64>,
        last: Option<f64>,
    ) {
        let present: Vec<(f64, f64, u64)> = lists.iter().flatten().copied().collect();
        if kind == "and" && present.len() < lists.len() {
            // A word missing from the view: the conjunction matches nothing there, no list is scored.
            return;
        }
        for (i, &(loose, tight, df)) in present.iter().enumerate() {
            self.lists += 1;
            let ratio = if tight > 0.0 {
                loose / tight
            } else {
                f64::INFINITY
            };
            if df >= 128 {
                self.long_ratios.push(ratio);
                continue;
            }
            self.short += 1;
            self.short_docs += df;
            self.short_ratios.push(ratio);
            // The bound the view's search can prune list `i` by, with every short list's bound loose or tight.
            let needed = |theta: Option<f64>, tight_short: bool| {
                let Some(theta) = theta else {
                    return true;
                };
                let bound =
                    |&(l, t, d): &(f64, f64, u64)| if tight_short && d < 128 { t } else { l };
                match kind {
                    "term" => bound(&present[i]) > theta,
                    "and" => present.iter().map(bound).sum::<f64>() > theta,
                    _ => {
                        // MaxScore: the clauses in ascending bound order; a clause is essential when the bounds
                        // up to and including its own sum above the threshold.
                        let mine = bound(&present[i]);
                        let below: f64 = present
                            .iter()
                            .enumerate()
                            .filter(|&(j, c)| {
                                let b = bound(c);
                                b.total_cmp(&mine).then(j.cmp(&i)).is_le()
                            })
                            .map(|(_, c)| bound(c))
                            .sum();
                        below > theta
                    }
                }
            };
            if !needed(start, false) {
                continue;
            }
            self.reached += 1;
            self.reached_docs += df;
            if !needed(start, true) {
                self.at_start += 1;
                self.at_start_docs += df;
            }
            if !needed(last, true) {
                self.at_last += 1;
                self.at_last_docs += df;
            }
        }
    }

    fn print(&mut self, kind: &str) {
        let q = |v: &mut Vec<f64>| -> String {
            if v.is_empty() {
                return "–".into();
            }
            v.sort_by(f64::total_cmp);
            let at = |permille: usize| v[(v.len() - 1) * permille / 1000];
            format!(
                "{:.3} · {:.3} · {:.3} · {:.3}",
                at(500),
                at(900),
                at(990),
                v[v.len() - 1]
            )
        };
        let short = q(&mut self.short_ratios);
        let long = q(&mut self.long_ratios);
        println!(
            "| {kind} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {short} | {long} |",
            self.queries,
            self.lists,
            self.short,
            self.short_docs,
            self.reached,
            self.reached_docs,
            self.at_start,
            self.at_start_docs,
            self.at_last,
            self.at_last_docs,
            self.docs_scored
        );
    }
}

/// One query's views in order, as a search on the calling thread runs them: each view's start and final thresholds
/// and its words' lists, added to `row` (`short_lists_on_the_200k_index`).
fn add_views(
    row: &mut ShortRow,
    (kind, id): (&str, &str),
    coll: &CollectionSnapshot,
    plan: &SearchPlan,
    (terms, scorers): (&[(FieldId, Vec<u8>)], &[TermScorer]),
) {
    let mut earlier: Vec<f64> = Vec::new();
    for view in coll.segment_views() {
        let start = tenth(&earlier);
        let mut matcher = plan.matcher_with(&view, Pruning::BlockMaxWand).unwrap();
        let max_score = matcher.max_score();
        let hits = collect(&mut matcher, 10).unwrap();
        let own = hits.get(9).map(|h| h.score);
        let last = match (start, own) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        earlier.extend(hits.iter().map(|h| h.score));
        // Each word's list in this view: (loose, tight, df).
        let lists: Vec<Option<(f64, f64, u64)>> = terms
            .iter()
            .zip(scorers)
            .map(|((field, term), scorer)| list_bounds(&view, *field, term, scorer))
            .collect();
        // The loose bound is the matcher's own: a word's `max_score` is its list's pair scored.
        if let ("term", [Some((loose, _, _))]) = (kind, lists.as_slice()) {
            assert!(
                (loose - max_score).abs() <= f64::EPSILON * max_score.max(1.0),
                "{id}: loose {loose} against the matcher's max_score {max_score}"
            );
        }
        row.add_view(kind, &lists, start, last);
    }
}
