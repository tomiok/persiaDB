//! Read-ahead hints change no result (SPEC §10.6: "a hint, with no effect on results or errors"; ROADMAP 15.2.49,
//! ADR-0073 amended), at database level.
//!
//! `tests/read_ahead.rs` pins what is asked for; this file pins that asking changes nothing.
//!
//! Invariants:
//! 1. Differential: for random corpora over several segments (terms in only some of them, documents replaced and
//!    deleted across segments, a memtable with documents) and random searches (terms, conjunctions, disjunctions,
//!    phrases, exclusions, filters, sorts by a column, facets, `prefix` and `fuzzy` planned with
//!    `SearchPlan::with_terms`, both projections, `offset` and `search_after` pages, explanations) and relaxed
//!    searches, the outcome on the database that wrote its segments (they are in its memory: no hint is possible)
//!    is the outcome after a reopen of the same file (segments read by ranges, hints given), read-write and
//!    read-only, on the calling thread and on a pool, with the default block cache and with one that keeps nothing,
//!    cold and warm, and with a fresh open per search: the same hits (ids, scores bit for bit, order, sort values,
//!    documents, locations), facets, relaxation and errors.
//! 2. Every range asked for is a non-empty range of the committed frames, and a database whose segments are in
//!    memory asks for nothing.
//! 3. Gate edges: a block cache that keeps nothing counts no miss, so its searches ask for nothing; a plan run twice
//!    asks once; two databases under one block cache ask only within their own files, and neither's searches arm
//!    the other's plans; a miss that is no search of the collection (a document read, a merge, a search of another
//!    collection) arms no plan, while a search of it that read from the file arms the next; an evolution's reopen
//!    asks for nothing and the search after it asks again; a read-only refresh asks for the segments it takes in
//!    and for none it keeps.
//! 4. Interruption (SPEC §7.3): a search past its deadline before its views run is `DeadlineExceeded` as on a
//!    database with no hint to give, and asks for no list; a search cancelled between two views is `Cancelled`
//!    whatever was asked, and the same plan then answers as if nothing had happened.
//! 5. The real system call: on a real file, opened read-write and read-only (mapped and not), cold and warm, both
//!    projections, the hits are those of the database that wrote it; also right after a compaction moved the open
//!    segments to a new file, cold and warm, and after a reopen of it.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    missing_docs
)] // Tests: inputs are generated or fixed.

#[path = "support/ahead.rs"]
mod ahead;

use core::ops::Bound;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CancelToken, Clock, Database, DatabaseOptions, Execution, Located, ManualClock, MappedReads,
    ReadOnlyDatabase, ReadOnlyOptions, Refreshed, SearchRequest, SearchResults, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{
    BoolQuery, DefaultFields, Filter, FilterValue, FuzzyQuery, PhraseQuery, PhraseTerm,
    PrefixQuery, Query, QueryLimits, TermQuery,
};
use persia_engine::relax::{RelaxOptions, RelaxPlan};
use persia_engine::schema::{CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder};
use persia_engine::search::{
    FacetCounts, FacetRequest, Interrupt, Order, Projection, Pruning, RequestError, SearchPlan,
    Sort, SortKey,
};
use persia_engine::segment::{BlockCache, SectionKind};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestRunner};

use ahead::{
    HitKey, Layout, asked_sections, body_term, built, current, debug, exec, fields, fill,
    fill_into, hit_key, hits, id_blocks, ids_by_n, lists, options, plan, pool, schema,
    schema_named, search,
};

// ---- The seeded runner (the repository's convention: a fixed seed, printed on failure, no failure file) ----

/// The fixed proptest seed of this file; `PROPTEST_RNG_SEED` overrides it.
const PROPTEST_SEED: u64 = 0x0015_0249_0001;

/// Runs `test` on `cases` values of `strategy` (or `PROPTEST_CASES`) with a fixed seed, and panics with the seed and
/// the minimal failing input. No failure file is written: a failure prints the seed that reproduces it.
fn check<S>(
    name: &'static str,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S: Strategy,
    S::Value: std::fmt::Debug,
{
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(PROPTEST_SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(cases);
    let config = ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let mut runner = TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

fn cases(normal: u32, slow: u32) -> u32 {
    if cfg!(feature = "slow") { slow } else { normal }
}

// ---- Generated corpora ----

/// The words documents and queries are made of. Short lists (`rare*`, `zeta`) live in few segments; `common` leads
/// most bodies, so a batch of more than 128 documents gives it skip entries.
const WORDS: [&str; 12] = [
    "common", "w0", "w1", "w2", "w3", "w4", "w5", "w6", "rare0", "rare1", "rare2", "zeta",
];

#[derive(Debug, Clone)]
struct Doc {
    id: u16,
    /// Whether the body starts with `common`.
    lead: bool,
    title: Vec<usize>,
    body: Vec<usize>,
    tag: Option<u8>,
    n: Option<i8>,
}

impl Doc {
    fn document(&self) -> Document {
        let f = fields();
        let words = |w: &[usize]| w.iter().map(|&i| WORDS[i]).collect::<Vec<_>>();
        let mut d = Document::new(format!("d{:03}", self.id));
        if !self.title.is_empty() {
            d = d.with(f.title, Value::String(words(&self.title).join(" ")));
        }
        let mut body = words(&self.body);
        if self.lead {
            body.insert(0, "common");
        }
        if !body.is_empty() {
            d = d.with(f.body, Value::String(body.join(" ")));
        }
        if let Some(t) = self.tag {
            d = d.with(f.tag, Value::String(format!("t{t}")));
        }
        if let Some(n) = self.n {
            d = d.with(f.n, Value::I64(i64::from(n)));
        }
        d
    }
}

#[derive(Debug, Clone)]
enum Op {
    Put(Doc),
    Delete(u16),
}

/// Ids are drawn from a small space, so later batches replace and delete documents of earlier segments.
const IDS: u16 = 400;

fn arb_op() -> impl Strategy<Value = Op> {
    let doc = (
        0..IDS,
        prop::bool::weighted(0.85),
        prop::collection::vec(0..WORDS.len(), 0..3),
        prop::collection::vec(1..WORDS.len(), 0..6),
        prop::option::weighted(0.8, 0..4_u8),
        prop::option::weighted(0.8, -3..4_i8),
    )
        .prop_map(|(id, lead, title, body, tag, n)| Doc {
            id,
            lead,
            title,
            body,
            tag,
            n,
        });
    prop_oneof![
        9 => doc.prop_map(Op::Put),
        1 => (0..IDS).prop_map(Op::Delete),
    ]
}

// ---- Generated searches ----

/// `(in the title, the word)`: a term of `title` or of `body`.
type Word = (bool, usize);

#[derive(Debug, Clone)]
enum Shape {
    Term(Word),
    And(Vec<Word>),
    Or(Vec<Word>),
    /// Two words of one field, the second right after the first.
    Phrase(bool, usize, usize),
    Bool {
        must: Vec<Word>,
        should: Vec<Word>,
        must_not: Vec<Word>,
    },
    Prefix(bool, &'static str, u32),
    /// The word with its last letter replaced, within one edit.
    Fuzzy(Word, u32),
    All,
}

#[derive(Debug, Clone)]
enum Narrow {
    Tag(u8),
    NotTag(u8),
    AtLeast(i8),
    HasN,
}

#[derive(Debug, Clone, Copy)]
enum By {
    Score,
    NAscThenScore,
    NDesc,
}

// Independent choices of a generated search, not a state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
struct Search {
    shape: Shape,
    narrow: Option<Narrow>,
    by: By,
    facets: bool,
    offset: usize,
    limit: usize,
    /// Projection `none` (the page reads ids alone, which is what asks for the `IdList` blocks) or `all`.
    none: bool,
    explain: bool,
    /// Whether a second page is taken after the first's last hit, with the same plan.
    next_page: bool,
}

fn arb_word() -> impl Strategy<Value = Word> {
    (prop::bool::weighted(0.25), 0..WORDS.len())
}

fn arb_shape() -> impl Strategy<Value = Shape> {
    let words = |n| prop::collection::vec(arb_word(), n);
    prop_oneof![
        3 => arb_word().prop_map(Shape::Term),
        2 => words(2..4).prop_map(Shape::And),
        2 => words(2..4).prop_map(Shape::Or),
        2 => (prop::bool::weighted(0.25), 0..WORDS.len(), 0..WORDS.len())
            .prop_map(|(title, a, b)| Shape::Phrase(title, a, b)),
        2 => (words(0..3), words(0..3), words(0..2))
            .prop_map(|(must, should, must_not)| Shape::Bool { must, should, must_not }),
        1 => (any::<bool>(), prop::sample::select(vec!["w", "ra", "c", "zz"]), 1..6_u32)
            .prop_map(|(title, prefix, max)| Shape::Prefix(title, prefix, max)),
        1 => (arb_word(), 1..6_u32).prop_map(|(w, max)| Shape::Fuzzy(w, max)),
        1 => Just(Shape::All),
    ]
}

fn arb_search() -> impl Strategy<Value = Search> {
    let narrow = prop_oneof![
        (0..4_u8).prop_map(Narrow::Tag),
        (0..4_u8).prop_map(Narrow::NotTag),
        (-3..4_i8).prop_map(Narrow::AtLeast),
        Just(Narrow::HasN),
    ];
    let by = prop_oneof![
        3 => Just(By::Score),
        1 => Just(By::NAscThenScore),
        1 => Just(By::NDesc),
    ];
    // A window past `MAX_WINDOW` is an error before any read: the same error everywhere.
    let limit = prop_oneof![12 => 1..14_usize, 1 => Just(10_001_usize)];
    (
        arb_shape(),
        prop::option::weighted(0.3, narrow),
        by,
        prop::bool::weighted(0.3),
        0..3_usize,
        limit,
        any::<bool>(),
        prop::bool::weighted(0.15),
        prop::bool::weighted(0.4),
    )
        .prop_map(
            |(shape, narrow, by, facets, offset, limit, none, explain, next_page)| Search {
                shape,
                narrow,
                by,
                facets,
                offset,
                limit,
                none,
                explain,
                next_page,
            },
        )
}

impl Search {
    fn query(&self) -> Query {
        let f = fields();
        let field = |title: bool| if title { f.title } else { f.body };
        let term = |&(title, w): &Word| {
            Query::Term(TermQuery {
                field: field(title),
                term: WORDS[w].into(),
            })
        };
        let terms = |words: &[Word]| words.iter().map(term).collect::<Vec<_>>();
        let query = match &self.shape {
            Shape::Term(w) => term(w),
            Shape::And(words) => Query::Bool(BoolQuery {
                must: terms(words),
                ..BoolQuery::default()
            }),
            Shape::Or(words) => Query::Bool(BoolQuery {
                should: terms(words),
                ..BoolQuery::default()
            }),
            Shape::Phrase(title, a, b) => Query::Phrase(PhraseQuery {
                field: field(*title),
                terms: vec![
                    PhraseTerm {
                        term: WORDS[*a].into(),
                        position: 0,
                    },
                    PhraseTerm {
                        term: WORDS[*b].into(),
                        position: 1,
                    },
                ],
            }),
            Shape::Bool {
                must,
                should,
                must_not,
            } => Query::Bool(BoolQuery {
                must: terms(must),
                should: terms(should),
                must_not: terms(must_not),
                ..BoolQuery::default()
            }),
            Shape::Prefix(title, prefix, max_expansions) => Query::Prefix(PrefixQuery {
                field: field(*title),
                prefix: (*prefix).into(),
                max_expansions: *max_expansions,
            }),
            Shape::Fuzzy((title, w), max_expansions) => {
                let mut term = WORDS[*w].to_owned();
                term.pop();
                term.push('x');
                Query::Fuzzy(FuzzyQuery {
                    field: field(*title),
                    term,
                    distance: 1,
                    max_expansions: *max_expansions,
                })
            }
            Shape::All => Query::MatchAll,
        };
        let Some(narrow) = &self.narrow else {
            return query;
        };
        let tag = |t: &u8| Filter::Term {
            field: f.tag,
            value: FilterValue::Keyword(format!("t{t}")),
        };
        let filter = match narrow {
            Narrow::Tag(t) => tag(t),
            Narrow::NotTag(t) => Filter::Not(Box::new(tag(t))),
            Narrow::AtLeast(n) => Filter::Range {
                field: f.n,
                lower: Bound::Included(FilterValue::I64(i64::from(*n))),
                upper: Bound::Unbounded,
            },
            Narrow::HasN => Filter::Exists { field: f.n },
        };
        Query::Bool(BoolQuery {
            must: vec![query],
            filter: vec![filter],
            ..BoolQuery::default()
        })
    }

    fn request(&self, schema: &CollectionSchema) -> SearchRequest {
        let f = fields();
        let sort = match self.by {
            By::Score => Sort::score(),
            By::NAscThenScore => {
                Sort::new([SortKey::field(f.n, Order::Asc), SortKey::score()], schema).unwrap()
            }
            By::NDesc => Sort::new([SortKey::field(f.n, Order::Desc)], schema).unwrap(),
        };
        SearchRequest {
            sort,
            offset: self.offset,
            limit: self.limit,
            search_after: None,
            facets: if self.facets {
                vec![FacetRequest::new(f.tag, 3, schema).unwrap()]
            } else {
                Vec::new()
            },
            projection: if self.none {
                Projection::None
            } else {
                Projection::All
            },
            explain: self.explain,
        }
    }
}

#[derive(Debug, Clone)]
enum Token {
    Word(usize),
    /// A word with its last letter replaced: only a correction finds it.
    Misspelled(usize),
    /// A word no document holds.
    Absent,
}

#[derive(Debug, Clone)]
struct Relaxed {
    text: Vec<Token>,
    limit: usize,
    none: bool,
    facets: bool,
    /// `min_results` of the request, so cascades of different depths run.
    min_results: Option<u32>,
}

fn arb_relaxed() -> impl Strategy<Value = Relaxed> {
    let token = prop_oneof![
        5 => (0..WORDS.len()).prop_map(Token::Word),
        2 => (0..WORDS.len()).prop_map(Token::Misspelled),
        1 => Just(Token::Absent),
    ];
    (
        prop::collection::vec(token, 1..4),
        1..14_usize,
        any::<bool>(),
        prop::bool::weighted(0.3),
        prop::option::of(prop::sample::select(vec![1_u32, 5, 40])),
    )
        .prop_map(|(text, limit, none, facets, min_results)| Relaxed {
            text,
            limit,
            none,
            facets,
            min_results,
        })
}

impl Relaxed {
    fn text(&self) -> String {
        self.text
            .iter()
            .map(|t| match t {
                Token::Word(w) => WORDS[*w].to_owned(),
                Token::Misspelled(w) => {
                    let mut word = WORDS[*w].to_owned();
                    word.pop();
                    word.push('x');
                    word
                }
                Token::Absent => "nowhere".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone)]
struct Case {
    block_size: u32,
    /// Each one committed: a segment (unless it leaves no live document).
    batches: Vec<Vec<Op>>,
    /// Written after the last commit: the memtable, and after a reopen the replayed WAL.
    memtable: Vec<Op>,
    searches: Vec<Search>,
    relaxed: Vec<Relaxed>,
}

fn arb_case() -> impl Strategy<Value = Case> {
    let batch = prop_oneof![
        3 => prop::collection::vec(arb_op(), 1..24),
        // More than 128 documents with `common`: a list with skip entries, sections of several blocks.
        1 => prop::collection::vec(arb_op(), 190..260),
    ];
    (
        prop::sample::select(vec![64_u32, 256, 4096, 16 * 1024]),
        prop::collection::vec(batch, 1..5),
        prop::collection::vec(arb_op(), 0..8),
        prop::collection::vec(arb_search(), 1..7),
        prop::collection::vec(arb_relaxed(), 0..3),
    )
        .prop_map(|(block_size, batches, memtable, searches, relaxed)| Case {
            block_size,
            batches,
            memtable,
            searches,
            relaxed,
        })
}

// ---- Outcomes ----

#[derive(Debug, Clone, PartialEq)]
struct Page {
    hits: Vec<HitKey>,
    facets: Vec<FacetCounts>,
}

fn page(results: &SearchResults) -> Page {
    Page {
        hits: results.hits.iter().map(hit_key).collect(),
        facets: results.facets.clone(),
    }
}

/// What a search returned: its pages, or its error as it prints.
type Outcome = Result<Vec<Page>, String>;

/// `search` on `snapshot`: planned over the views' terms (which a `prefix` or a `fuzzy` expands over), run, and its
/// second page taken with the same plan when it asks for one.
fn run(snapshot: &Snapshot, search: &Search, exec: &Execution) -> Outcome {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).map_err(debug)?;
    let stats = c.search_statistics(&memtable);
    let plan = SearchPlan::with_terms(&search.query(), c.schema(), &stats, &exec.terms(&views))
        .map_err(debug)?;
    let request = search.request(c.schema());
    let first = views.search_with(&plan, &request, exec).map_err(debug)?;
    let mut pages = vec![page(&first)];
    if search.next_page
        && let Some(last) = first.hits.last()
    {
        let next = SearchRequest {
            search_after: Some(last.cursor()),
            offset: 0,
            ..request
        };
        pages.push(page(&views.search_with(&plan, &next, exec).map_err(debug)?));
    }
    Ok(pages)
}

/// What a relaxed search returned: per hit its key, level, step and rank score, then the facets and what the cascade
/// did, as they print; or its error.
type RelaxedOutcome = Result<(Vec<(HitKey, String, usize, u64)>, String), String>;

fn run_relaxed(snapshot: &Snapshot, relaxed: &Relaxed, exec: &Execution) -> RelaxedOutcome {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).map_err(debug)?;
    let compiled = c.compiler().compile(
        &relaxed.text(),
        &DefaultFields::all(c.schema()),
        &QueryLimits::default(),
    );
    let plan = RelaxPlan::new(
        c.schema().relaxation(),
        &RelaxOptions {
            min_results: relaxed.min_results,
            ..RelaxOptions::default()
        },
    )
    .map_err(debug)?;
    let request = SearchRequest {
        limit: relaxed.limit,
        projection: if relaxed.none {
            Projection::None
        } else {
            Projection::All
        },
        facets: if relaxed.facets {
            vec![FacetRequest::new(fields().tag, 3, c.schema()).unwrap()]
        } else {
            Vec::new()
        },
        ..SearchRequest::default()
    };
    let out = views
        .search_relaxed(&compiled, &request, &plan, exec)
        .map_err(debug)?;
    Ok((
        out.hits
            .iter()
            .map(|h| {
                (
                    hit_key(&h.hit),
                    format!("{:?}", h.level),
                    h.step,
                    h.rank_score.to_bits(),
                )
            })
            .collect(),
        format!("{:?} {:?}", out.facets, out.relaxation),
    ))
}

/// Every search of `case` on `snapshot`, in order.
fn outcomes(
    snapshot: &Snapshot,
    case: &Case,
    exec: &Execution,
) -> (Vec<Outcome>, Vec<RelaxedOutcome>) {
    (
        case.searches
            .iter()
            .map(|s| run(snapshot, s, exec))
            .collect(),
        case.relaxed
            .iter()
            .map(|r| run_relaxed(snapshot, r, exec))
            .collect(),
    )
}

// ---- The database under test ----

fn apply(db: &mut Database<SimFile>, ops: &[Op], durability: Durability) {
    for op in ops {
        match op {
            Op::Put(doc) => db.put("a", &doc.document(), durability).unwrap(),
            Op::Delete(id) => db.delete("a", &format!("d{id:03}"), durability).unwrap(),
        }
    }
}

/// The database of `case`, as the handle that wrote it: its segments are in its memory, its last writes in its
/// memtable (and durable in the WAL).
fn written(case: &Case, file: &SimFile) -> Database<SimFile> {
    let mut db =
        Database::create_on(file.clone(), [1; 16], options(case.block_size, None)).unwrap();
    db.create_collection(schema()).unwrap();
    for batch in &case.batches {
        apply(&mut db, batch, Durability::Buffered);
        db.commit().unwrap();
    }
    apply(&mut db, &case.memtable, Durability::Fsync);
    db
}

/// A handle on a database's file whose segments are read by ranges.
#[allow(clippy::large_enum_variant)] // A handful of values, each used at once.
enum Opened {
    ReadWrite(Database<SimFile>),
    ReadOnly(ReadOnlyDatabase<SimFile>),
}

impl Opened {
    fn open(file: &SimFile, block_size: u32, read_only: bool, cache: Option<u64>) -> Self {
        if read_only {
            let mut options = ReadOnlyOptions::new();
            if let Some(capacity) = cache {
                options = options.block_cache(Arc::new(BlockCache::new(capacity)));
            }
            Self::ReadOnly(ReadOnlyDatabase::open_on_with_options(file.clone(), &options).unwrap())
        } else {
            Self::ReadWrite(Database::open_on(file.clone(), options(block_size, cache)).unwrap())
        }
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        match self {
            Self::ReadWrite(db) => db.snapshot(),
            Self::ReadOnly(db) => db.snapshot(),
        }
    }
}

/// Invariant 2 for the ranges `file` was asked for since the last call; how many there were.
fn asked_within_frames(file: &SimFile, what: &str) -> Result<u64, TestCaseError> {
    let end = file.bytes().len() as u64;
    let asked = file.take_advised();
    for (offset, len) in &asked {
        prop_assert!(
            *len > 0 && *offset >= 12_288 && offset + len <= end,
            "{}: asked for {}+{} of a file of {} bytes",
            what,
            offset,
            len,
            end
        );
    }
    Ok(asked.len() as u64)
}

/// What the generated cases exercised, over a whole run: the property says little if its searches find nothing, or
/// ask for nothing.
#[derive(Debug, Default)]
struct Tally {
    /// Ranges the searches asked their files for (the opens' not counted).
    asked: AtomicU64,
    /// Cases with two segments or more.
    several_segments: AtomicU64,
    /// Searches that found a hit in a segment, and in the memtable.
    segment_hits: AtomicU64,
    memtable_hits: AtomicU64,
    /// Searches that took a second page with a hit on it.
    second_pages: AtomicU64,
    /// Searches that counted a facet value.
    facets: AtomicU64,
    /// Searches that failed (the same error everywhere).
    errors: AtomicU64,
    /// Relaxed searches with a hit from a step after L0.
    relaxed: AtomicU64,
}

impl Tally {
    fn count(&self, segments: usize, (searches, relaxed): &(Vec<Outcome>, Vec<RelaxedOutcome>)) {
        let add = |counter: &AtomicU64, yes: bool| {
            counter.fetch_add(u64::from(yes), Ordering::Relaxed);
        };
        add(&self.several_segments, segments > 1);
        for outcome in searches {
            let Ok(pages) = outcome else {
                add(&self.errors, true);
                continue;
            };
            let located = |memtable: bool| {
                pages
                    .iter()
                    .flat_map(|p| &p.hits)
                    .any(|h| matches!(h.location, Located::Memtable(_)) == memtable)
            };
            add(&self.segment_hits, located(false));
            add(&self.memtable_hits, located(true));
            add(
                &self.second_pages,
                pages.get(1).is_some_and(|p| !p.hits.is_empty()),
            );
            add(
                &self.facets,
                pages
                    .iter()
                    .flat_map(|p| &p.facets)
                    .any(|f| !f.values.is_empty()),
            );
        }
        for outcome in relaxed {
            add(
                &self.relaxed,
                outcome
                    .as_ref()
                    .is_ok_and(|(hits, _)| hits.iter().any(|(_, _, step, _)| *step > 0)),
            );
        }
    }
}

/// Invariants 1 and 2 for one case.
fn hints_change_nothing(case: &Case, tally: &Tally) -> Result<(), TestCaseError> {
    let asked = &tally.asked;
    let file = SimFile::new();
    file.record_advice();
    let (expected, segments) = {
        let db = written(case, &file);
        let snapshot = db.snapshot();
        let expected = outcomes(&snapshot, case, &current());
        // On the pool too: the reference itself does not depend on its threads.
        prop_assert_eq!(
            &outcomes(&snapshot, case, &exec(Threads::Pool(pool()))),
            &expected,
            "the writing handle, on the pool"
        );
        (expected, snapshot.collection("a").unwrap().segments().len())
    };
    tally.count(segments, &expected);
    prop_assert!(
        file.take_advised().is_empty(),
        "a database whose segments are in its memory asked for something"
    );

    for read_only in [false, true] {
        for cache in [None, Some(0)] {
            for threads in [Threads::Current, Threads::Pool(pool())] {
                let what = format!("read_only {read_only}, cache {cache:?}, {threads:?}");
                let opened = Opened::open(&file, case.block_size, read_only, cache);
                let at_open = asked_within_frames(&file, &what)?;
                prop_assert_eq!(
                    at_open > 0,
                    segments > 0,
                    "{}: {} ranges for {} segments at the open",
                    what,
                    at_open,
                    segments
                );
                let snapshot = opened.snapshot();
                let exec = exec(threads);
                for pass in ["cold", "warm"] {
                    let got = outcomes(&snapshot, case, &exec);
                    prop_assert_eq!(&got, &expected, "{}, {}", what, pass);
                    asked.fetch_add(asked_within_frames(&file, &what)?, Ordering::Relaxed);
                }
            }
        }
    }

    // Every search cold: a fresh open for each, read-write and read-only in turn.
    for (i, search) in case.searches.iter().enumerate() {
        let opened = Opened::open(&file, case.block_size, i % 2 == 1, None);
        file.take_advised();
        prop_assert_eq!(
            &run(&opened.snapshot(), search, &current()),
            &expected.0[i],
            "search {} after a fresh open",
            i
        );
        asked.fetch_add(
            asked_within_frames(&file, "a fresh open")?,
            Ordering::Relaxed,
        );
    }
    for (i, relaxed) in case.relaxed.iter().enumerate() {
        let opened = Opened::open(&file, case.block_size, i % 2 == 0, None);
        file.take_advised();
        prop_assert_eq!(
            &run_relaxed(&opened.snapshot(), relaxed, &current()),
            &expected.1[i],
            "relaxed search {} after a fresh open",
            i
        );
        asked.fetch_add(
            asked_within_frames(&file, "a fresh open")?,
            Ordering::Relaxed,
        );
    }
    Ok(())
}

/// Invariants 1 and 2.
#[test]
fn hints_change_no_hit_no_facet_and_no_error() {
    let tally = Tally::default();
    check(
        "hints_change_no_hit_no_facet_and_no_error",
        cases(48, 1024),
        arb_case(),
        |case| hints_change_nothing(&case, &tally),
    );
    // The property is not vacuous: the searches it compared found hits in segments and in the memtable, paged,
    // counted facets, failed, relaxed, and asked for blocks ahead. (Every generated case counts, also those a
    // shrink would try; the bounds are far below what the fixed seed gives.)
    let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    assert!(
        read(&tally.asked) > 1_000
            && read(&tally.several_segments) >= 10
            && read(&tally.segment_hits) >= 40
            && read(&tally.memtable_hits) >= 3
            && read(&tally.second_pages) >= 5
            && read(&tally.facets) >= 5
            && read(&tally.errors) >= 2
            && read(&tally.relaxed) >= 3,
        "the generated cases exercised too little: {tally:?}"
    );
}

// ---- Invariant 3: gate edges ----

/// A block cache that keeps nothing misses at every read by construction, which tells nothing about the file: its
/// searches ask for nothing (they would ask again at every search, for ever), and find what the others find.
#[test]
fn a_cache_that_keeps_nothing_asks_for_nothing() {
    let file = built(3, 600);
    let expected = {
        let db = Database::open_on(file.clone(), options(512, None)).unwrap();
        search(&db.snapshot(), &body_term("common"), &ids_by_n(10))
    };
    assert_eq!(expected.len(), 10);
    let db = Database::open_on(file.clone(), options(512, Some(0))).unwrap();
    let snapshot = db.snapshot();
    file.record_advice();
    for round in 0..4 {
        let got = search(&snapshot, &body_term("common"), &ids_by_n(10));
        assert_eq!(got, expected, "round {round}");
        assert_eq!(file.take_advised(), [], "round {round}");
    }
    assert_eq!(db.block_cache_stats().blocks, 0);
}

/// A plan gives its hint up once: run again it asks for nothing; a clone taken before the first run has its own hint
/// (whose pass finds the lists cached; `search::ahead`'s unit tests pin the flag itself). The hits never change.
#[test]
fn a_plan_run_twice_asks_for_its_lists_once() {
    let file = built(3, 600);
    let db = Database::open_on(file.clone(), options(512, None)).unwrap();
    let snapshot = db.snapshot();
    let layout = Layout::of(&snapshot, "a");
    let plan = plan(&snapshot, &body_term("common"));
    let before = plan.clone();
    let request = ids_by_n(10);
    file.record_advice();

    let first = hits(&snapshot, &plan, &request, &current()).unwrap();
    let asked = asked_sections(&file, &layout);
    assert!(lists(&asked) >= 3 && id_blocks(&asked) >= 2, "{asked:?}");

    for again in [&plan, &plan.clone()] {
        assert_eq!(hits(&snapshot, again, &request, &current()).unwrap(), first);
        assert_eq!(file.take_advised(), [], "a second run asked again");
    }

    assert_eq!(
        hits(&snapshot, &before, &request, &current()).unwrap(),
        first
    );
    let asked = asked_sections(&file, &layout);
    // The earlier clone has its own hint: its pass runs, and asks only for lists no run cached (those of views a
    // threshold pruned, if any). Nothing of the page: no read of this run missed.
    assert_eq!(id_blocks(&asked), 0, "{asked:?}");
    assert_eq!(
        hits(&snapshot, &before, &request, &current()).unwrap(),
        first
    );
    assert_eq!(file.take_advised(), []);
}

/// Two databases reading through one block cache: a search tells its own snapshot of its misses, so neither arms the
/// other. Each asks only for ranges of its own file's segments, and both answer as alone.
#[test]
fn two_databases_under_one_cache_ask_within_their_own_files() {
    let (file_a, file_b) = (built(3, 600), built(2, 450));
    let alone = |file: &SimFile, term: &str| {
        let db = Database::open_on(file.clone(), options(512, None)).unwrap();
        search(&db.snapshot(), &body_term(term), &ids_by_n(10))
    };
    let expected = [
        [alone(&file_a, "common"), alone(&file_a, "w77")],
        [alone(&file_b, "common"), alone(&file_b, "w77")],
    ];
    let cache = Arc::new(BlockCache::new(64 << 20));
    let shared = || DatabaseOptions {
        block_cache: Some(Arc::clone(&cache)),
        ..options(512, None)
    };
    let a = Database::open_on(file_a.clone(), shared()).unwrap();
    let b = Database::open_on(file_b.clone(), shared()).unwrap();
    assert!(Arc::ptr_eq(a.block_cache(), b.block_cache()));
    let (snapshot_a, snapshot_b) = (a.snapshot(), b.snapshot());
    let (layout_a, layout_b) = (Layout::of(&snapshot_a, "a"), Layout::of(&snapshot_b, "a"));
    file_a.record_advice();
    file_b.record_advice();
    // The first search of each database reads from its file, and asks. The round after may still ask (its plans are
    // made after a search of their own snapshot told of a miss, for lists the first round never read). By the third
    // no search of either has read from its file since, and nothing is asked for.
    let gate = |asked: &[(usize, SectionKind)], round: usize, i: usize, who: &str| {
        if round == 0 && i == 0 {
            assert!(
                lists(asked) >= 3 && id_blocks(asked) >= 2,
                "{who}, cold: {asked:?}"
            );
        }
        if round == 2 {
            assert!(asked.is_empty(), "{who}, search {i}, warm: {asked:?}");
        }
    };
    for round in 0..3 {
        for (i, term) in ["common", "w77"].into_iter().enumerate() {
            // `a` searches (and reads from its file on its first round); `b`'s plan is made right after.
            let got = search(&snapshot_a, &body_term(term), &ids_by_n(10));
            assert_eq!(got, expected[0][i], "a, {term}, round {round}");
            assert!(
                file_b.take_advised().is_empty(),
                "b was asked for a's blocks"
            );
            // Panics if a range is in no section of `a`'s own segments.
            let asked_a = asked_sections(&file_a, &layout_a);
            gate(&asked_a, round, i, "a");

            let got = search(&snapshot_b, &body_term(term), &ids_by_n(10));
            assert_eq!(got, expected[1][i], "b, {term}, round {round}");
            assert!(
                file_a.take_advised().is_empty(),
                "a was asked for b's blocks"
            );
            let asked_b = asked_sections(&file_b, &layout_b);
            gate(&asked_b, round, i, "b");
        }
    }

    // Neither arms the other. A query of `b` by score, whose armed plan asks every time for the lists its pruned
    // view never reads: cold, armed, then warm.
    let by_score = SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let title = |t: &str| {
        Query::Term(TermQuery {
            field: fields().title,
            term: t.into(),
        })
    };
    let warm_b = || {
        let found = search(&snapshot_b, &title("head"), &by_score);
        (found, asked_sections(&file_b, &layout_b))
    };
    let (found, _) = warm_b();
    let (_, armed) = warm_b();
    assert!(
        lists(&armed) >= 1,
        "an armed plan asks for nothing: {armed:?}"
    );
    assert_eq!(warm_b(), (found.clone(), Vec::new()));
    // A search of `a` reads from its file, through the cache both read through: `b`'s next plan is not armed.
    let misses = cache.stats().misses;
    assert_eq!(search(&snapshot_a, &title("head"), &by_score).len(), 10);
    assert!(cache.stats().misses > misses, "a's search read nothing");
    assert!(
        !file_a.take_advised().is_empty(),
        "a's search asked for nothing"
    );
    assert_eq!(warm_b(), (found.clone(), Vec::new()), "after a search of a");
    // A search of `b` itself that reads from its file (another field's lists) does arm it.
    let misses = cache.stats().misses;
    assert_eq!(search(&snapshot_b, &body_term("u7"), &by_score).len(), 2);
    assert!(cache.stats().misses > misses);
    file_b.take_advised();
    assert_eq!(warm_b(), (found, armed), "after a search of b");
}

/// An evolution reopens the collection's segments from what they keep: it asks for nothing. Their blocks are cached
/// apart from the earlier instances', so the search right after it reads from the file again, asks again, and
/// returns the hits it returned before.
#[test]
fn a_search_right_after_an_evolution_asks_again_and_finds_the_same() {
    let file = built(3, 600);
    let mut db = Database::open_on(file.clone(), options(512, None)).unwrap();
    let request = ids_by_n(10);
    let before = search(&db.snapshot(), &body_term("common"), &request);
    // Warm: the same search asks for nothing more.
    search(&db.snapshot(), &body_term("common"), &request);
    file.record_advice();
    search(&db.snapshot(), &body_term("common"), &request);
    assert_eq!(file.take_advised(), [], "warm");

    let s = schema();
    let mut proposed = SchemaBuilder::new("a");
    for f in s.fields() {
        proposed = proposed.field(f.name(), f.kind().clone());
    }
    let proposed = proposed
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    db.evolve_collection(&proposed).unwrap();
    assert_eq!(file.take_advised(), [], "the evolution's reopen");

    let snapshot = db.snapshot();
    let layout = Layout::of(&snapshot, "a");
    let after = search(&snapshot, &body_term("common"), &request);
    assert_eq!(after, before);
    let asked = asked_sections(&file, &layout);
    assert!(lists(&asked) >= 3 && id_blocks(&asked) >= 2, "{asked:?}");
    assert_eq!(search(&snapshot, &body_term("common"), &request), before);
}

/// A read-only handle's refresh opens the segments committed since its open, each asking for its tables, raw
/// sections and checked records; the segments it keeps ask for nothing. The search after it finds the new documents.
#[test]
fn a_refresh_asks_for_the_segments_it_takes_in_and_none_it_keeps() {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options(512, None)).unwrap();
    db.create_collection(schema()).unwrap();
    fill(&mut db, 2, 300);
    let reader = ReadOnlyDatabase::open_on(file.clone(), &AnalyzerRegistry::builtin()).unwrap();
    let old = Layout::of(&reader.snapshot(), "a");
    assert_eq!(old.0.len(), 2);
    let request = SearchRequest {
        limit: 1_000,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    assert_eq!(
        search(&reader.snapshot(), &body_term("w77"), &request).len(),
        4
    );

    // A third segment, with ids of its own.
    let f = fields();
    for i in 0..300 {
        let doc = Document::new(format!("new-{i:04}"))
            .with(f.body, Value::String(format!("common w{} u{i}", i % 150)));
        db.put("a", &doc, Durability::Buffered).unwrap();
    }
    db.commit().unwrap();
    file.record_advice();
    assert!(matches!(
        reader.refresh().unwrap(),
        Refreshed::Incremental { .. }
    ));
    let asked = file.take_advised();
    let snapshot = reader.snapshot();
    let new = Layout::of(&snapshot, "a");
    assert_eq!(new.0.len(), 3);
    assert_eq!(new.0[0].payload, old.0[0].payload);
    assert_eq!(new.0[1].payload, old.0[1].payload);
    assert!(
        asked.len() >= 10,
        "the new segment's open asked for {asked:?}"
    );
    for (offset, len) in &asked {
        assert!(
            new.0[2].payload.start <= *offset && offset + len <= new.0[2].payload.end,
            "{offset}+{len} is not in the segment taken in ({:?})",
            new.0[2].payload
        );
    }
    // The writer's own search of the same data: its new segment is in its memory.
    let expected = search(&db.snapshot(), &body_term("w77"), &request);
    assert_eq!(expected.len(), 6);
    file.take_advised();
    assert_eq!(search(&snapshot, &body_term("w77"), &request), expected);
}

/// A page whose own reads go to the file tells its snapshot too: a warm query (its lists cached) read with the
/// default projection reads its hits' rows from the file, with no hint (this leaf asks for ids only), and the plan
/// made after it is armed: it asks again for the lists no search cached.
#[test]
fn a_page_that_reads_from_the_file_arms_the_next_plan() {
    let file = built(3, 600);
    let db = Database::open_on(file.clone(), options(512, None)).unwrap();
    let snapshot = db.snapshot();
    let layout = Layout::of(&snapshot, "a");
    file.record_advice();
    let ids = SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let rows = SearchRequest {
        projection: Projection::All,
        ..ids.clone()
    };
    let expected = search(&snapshot, &body_term("common"), &ids);
    // Warm: the second search may still ask (it is planned after one that read), the third asks for nothing.
    search(&snapshot, &body_term("common"), &ids);
    file.take_advised();
    assert_eq!(search(&snapshot, &body_term("common"), &ids), expected);
    assert_eq!(file.take_advised(), [], "warm");

    // The same hits with their rows: the lists are cached, so no view misses and nothing is asked for; the rows are
    // read from the file by the page.
    let misses = db.block_cache_stats().misses;
    let ids_of = |hits: &[HitKey]| hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
    assert_eq!(
        ids_of(&search(&snapshot, &body_term("common"), &rows)),
        ids_of(&expected)
    );
    assert_eq!(file.take_advised(), [], "a page of rows asks for nothing");
    assert!(
        db.block_cache_stats().misses > misses,
        "the rows were read from the file"
    );

    // The next plan heard of it: its pass runs, and asks for the lists of the views a threshold prunes, which no
    // search caches.
    assert_eq!(search(&snapshot, &body_term("common"), &ids), expected);
    let armed = asked_sections(&file, &layout);
    assert!(lists(&armed) >= 2 && id_blocks(&armed) == 0, "{armed:?}");
    // And the one after that, planned after a search that read nothing, asks for nothing.
    assert_eq!(search(&snapshot, &body_term("common"), &ids), expected);
    assert_eq!(file.take_advised(), []);
}

/// Only a search tells its snapshot that the file is being read from (`SegmentStatistics::note_missed`), and only
/// of its own reads. A warm query (one that asks for nothing) still asks for nothing after reads that are no search
/// of its collection, though they miss the same block cache on the same thread: a document fetched by id, a cold
/// search of another collection of the database, a merge of the collection's own segments. A search of its own
/// collection that reads from the file does arm its next plan: the control that the recording sees an armed plan.
#[test]
fn a_miss_that_is_no_search_of_the_collection_arms_no_plan() {
    let file = SimFile::new();
    {
        let mut db = Database::create_on(file.clone(), [1; 16], options(512, None)).unwrap();
        db.create_collection(schema()).unwrap();
        db.create_collection(schema_named("b")).unwrap();
        fill(&mut db, 3, 600);
        fill_into(&mut db, "b", (2, 450), false);
    }
    // Merges of three segments, run by `merge_step` on this thread.
    let merging = DatabaseOptions {
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 3,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..options(512, None)
    };
    let mut db = Database::open_on(file.clone(), merging).unwrap();
    let snapshot = db.snapshot();
    let layout = Layout::of(&snapshot, "a");
    assert_eq!(layout.0.len(), 3);
    file.record_advice();
    // By score: the first segment's hits rule the later segments' blocks out, so their lists are never read, never
    // cached, and an armed plan asks for them every time.
    let request = SearchRequest {
        limit: 10,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    let warm = || {
        let found = search(&snapshot, &body_term("common"), &request);
        (found, asked_sections(&file, &layout))
    };
    let misses = |db: &Database<SimFile>| db.block_cache_stats().misses;

    let (expected, cold) = warm();
    assert_eq!(expected.len(), 10);
    assert!(lists(&cold) >= 3 && id_blocks(&cold) >= 1, "{cold:?}");
    // Planned after a search that read from the file: armed. Its pass asks for the lists no search has cached.
    let (found, armed) = warm();
    assert_eq!(found, expected);
    assert!(
        lists(&armed) >= 2 && id_blocks(&armed) == 0,
        "an armed plan asks for too little to be seen: {armed:?}"
    );
    // That search read nothing: the query is warm.
    for _ in 0..2 {
        assert_eq!(warm(), (expected.clone(), Vec::new()));
    }

    // A document fetched by id: its row is read from the file, on this thread, through the same cache.
    let before = misses(&db);
    let c = snapshot.collection("a").unwrap();
    assert_eq!(c.get("s2-0555").unwrap().unwrap().id(), "s2-0555");
    assert!(misses(&db) > before, "the document's blocks were cached");
    assert_eq!(file.take_advised(), [], "a document read asked ahead");
    assert_eq!(
        warm(),
        (expected.clone(), Vec::new()),
        "after a document read"
    );

    // A cold search of another collection: it asks for its own blocks, and tells its own snapshot.
    let before = misses(&db);
    {
        let b = snapshot.collection("b").unwrap();
        let memtable = b.memtable();
        let plan = SearchPlan::new(
            &body_term("common"),
            b.schema(),
            &b.search_statistics(&memtable),
        )
        .unwrap();
        let found = b
            .views(&memtable)
            .unwrap()
            .search_with(&plan, &request, &current())
            .unwrap();
        assert_eq!(found.hits.len(), 10);
    }
    assert!(misses(&db) > before, "the other collection was cached");
    let asked = file.take_advised();
    assert!(asked.len() >= 3, "the other collection's search: {asked:?}");
    for (offset, len) in asked {
        assert_eq!(
            layout.locate(&(offset..offset + len)),
            None,
            "the other collection asked for a range of this one"
        );
    }
    assert_eq!(
        warm(),
        (expected.clone(), Vec::new()),
        "after a search of another collection"
    );

    // The control: a search of this collection that reads from the file (another field's lists) arms the next plan,
    // which asks what an armed plan asked before; the one after it is warm again.
    let before = misses(&db);
    let title = Query::Term(TermQuery {
        field: fields().title,
        term: "t3".into(),
    });
    assert_eq!(search(&snapshot, &title, &request).len(), 10);
    assert!(misses(&db) > before);
    file.take_advised();
    assert_eq!(
        warm(),
        (expected.clone(), armed),
        "after a search that read"
    );
    assert_eq!(warm(), (expected.clone(), Vec::new()));

    // A merge of the collection's segments, on this thread: it reads every block of them through the same cache.
    let before = misses(&db);
    let merged = db.merge_step().unwrap();
    assert!(!merged.is_empty(), "no merge ran");
    assert_eq!(db.snapshot().collection("a").unwrap().segments().len(), 1);
    assert!(misses(&db) > before, "the merge read nothing from the file");
    assert_eq!(file.take_advised(), [], "a merge asked ahead");
    // The snapshot from before the merge still reads its three segments by ranges.
    assert_eq!(warm(), (expected, Vec::new()), "after a merge");
}

// ---- Invariant 4: interruption ----

/// A deadline already passed stops the search before its views run, with the error a database with no hint to give
/// returns, and no list is asked for: the hint pass comes after the search's first look at its clock.
#[test]
fn a_search_past_its_deadline_asks_for_no_list_and_fails_as_without_hints() {
    let clock = Arc::new(ManualClock::new(0));
    let expired = |threads: Threads| {
        Execution::new(Pruning::default())
            .threads(threads)
            .deadline(clock.clone(), clock.now())
    };
    // The reference: segments in memory.
    let in_memory = {
        let mut db = Database::create_on(SimFile::new(), [1; 16], options(512, None)).unwrap();
        db.create_collection(schema()).unwrap();
        fill(&mut db, 3, 600);
        let snapshot = db.snapshot();
        let plan = plan(&snapshot, &body_term("common"));
        debug(hits(&snapshot, &plan, &ids_by_n(10), &expired(Threads::Current)).unwrap_err())
    };
    assert!(in_memory.contains("DeadlineExceeded"), "{in_memory}");

    let file = built(3, 600);
    for threads in [Threads::Current, Threads::Global, Threads::Pool(pool())] {
        let db = Database::open_on(file.clone(), options(512, None)).unwrap();
        let snapshot = db.snapshot();
        let layout = Layout::of(&snapshot, "a");
        file.record_advice();
        // Planning reads the term's records (and may ask for them); the views never run.
        let plan = plan(&snapshot, &body_term("common"));
        let planning = asked_sections(&file, &layout);
        assert!(
            planning
                .iter()
                .all(|(_, kind)| *kind == SectionKind::TermInfo),
            "{planning:?}"
        );
        let err = hits(&snapshot, &plan, &ids_by_n(10), &expired(threads.clone())).unwrap_err();
        assert!(
            matches!(err, RequestError::Interrupted(Interrupt::DeadlineExceeded)),
            "{threads:?}: {err:?}"
        );
        assert_eq!(debug(&err), in_memory, "{threads:?}");
        assert_eq!(file.take_advised(), [], "{threads:?}");
        // The deadline moved away, the same plan still holds its hint, asks, and answers.
        let later = Execution::new(Pruning::default())
            .threads(threads.clone())
            .deadline(
                clock.clone(),
                clock.now() + std::time::Duration::from_secs(1),
            );
        let found = hits(&snapshot, &plan, &ids_by_n(10), &later).unwrap();
        assert_eq!(found.len(), 10, "{threads:?}");
        let asked = asked_sections(&file, &layout);
        assert!(
            lists(&asked) >= 3 && id_blocks(&asked) >= 2,
            "{threads:?}: {asked:?}"
        );
    }
}

/// A clock that cancels a token at its `at`-th reading (counted from 1) and never reaches a deadline: a search on
/// the calling thread reads it once before its views and once before each view, so the token is cancelled between
/// two views.
#[derive(Debug)]
struct CancellingClock {
    start: Instant,
    reads: AtomicU64,
    at: u64,
    token: CancelToken,
}

impl Clock for CancellingClock {
    fn now(&self) -> Instant {
        if self.reads.fetch_add(1, Ordering::Relaxed) + 1 == self.at {
            self.token.cancel();
        }
        self.start
    }

    fn unix_micros(&self) -> i64 {
        0
    }
}

/// A search cancelled after its hints were given and one of its views ran is `Cancelled`, with no hits, whatever
/// was asked; nothing is left behind: the same plan (its hint spent) and a new one then return the hits of an
/// undisturbed search.
#[test]
fn a_search_cancelled_between_two_views_is_interrupted_whatever_was_asked() {
    let file = built(4, 600);
    let request = ids_by_n(10);
    let expected = {
        let db = Database::open_on(file.clone(), options(512, None)).unwrap();
        search(&db.snapshot(), &body_term("common"), &request)
    };
    // The reading at which the token is cancelled: before the views (1), then one per view.
    for at in 1..=5 {
        let db = Database::open_on(file.clone(), options(512, None)).unwrap();
        let snapshot = db.snapshot();
        let layout = Layout::of(&snapshot, "a");
        let plan = plan(&snapshot, &body_term("common"));
        let token = CancelToken::new();
        let start = Instant::now();
        let clock = Arc::new(CancellingClock {
            start,
            reads: AtomicU64::new(0),
            at,
            token: token.clone(),
        });
        let exec = Execution::new(Pruning::default())
            .threads(Threads::Current)
            .deadline(clock.clone(), start + std::time::Duration::from_secs(3_600))
            .cancel(token.clone());
        file.record_advice();
        let err = hits(&snapshot, &plan, &request, &exec).unwrap_err();
        assert!(
            matches!(err, RequestError::Interrupted(Interrupt::Cancelled)),
            "cancelled at reading {at}: {err:?}"
        );
        assert!(token.is_cancelled() && clock.reads.load(Ordering::Relaxed) >= at);
        let asked = asked_sections(&file, &layout);
        // The views started: their lists had been asked for, in every segment, and no page was read.
        assert!(lists(&asked) >= 4, "cancelled at reading {at}: {asked:?}");
        assert_eq!(id_blocks(&asked), 0, "cancelled at reading {at}: {asked:?}");
        // Undisturbed, with the same plan and with a new one.
        assert_eq!(
            hits(&snapshot, &plan, &request, &current()).unwrap(),
            expected,
            "at {at}"
        );
        assert_eq!(
            search(&snapshot, &body_term("common"), &request),
            expected,
            "at {at}"
        );
    }
}

// ---- Invariant 5: the real system call ----

/// The searches of the real-file test: a term with a long list, a short one, a conjunction, a phrase and a sorted
/// page, each under both projections.
fn real_searches() -> Vec<(Query, SearchRequest)> {
    let f = fields();
    let phrase = Query::Phrase(PhraseQuery {
        field: f.body,
        terms: vec![
            PhraseTerm {
                term: "common".into(),
                position: 0,
            },
            PhraseTerm {
                term: "w77".into(),
                position: 1,
            },
        ],
    });
    let both = Query::Bool(BoolQuery {
        must: vec![body_term("common"), body_term("w42")],
        ..BoolQuery::default()
    });
    let mut searches = Vec::new();
    for projection in [Projection::None, Projection::All] {
        let by_score = SearchRequest {
            limit: 25,
            projection: projection.clone(),
            ..SearchRequest::default()
        };
        searches.push((body_term("common"), by_score.clone()));
        searches.push((body_term("w77"), by_score.clone()));
        searches.push((both.clone(), by_score.clone()));
        searches.push((phrase.clone(), by_score));
        searches.push((
            body_term("common"),
            SearchRequest {
                projection,
                ..ids_by_n(25)
            },
        ));
    }
    searches
}

fn all_hits(snapshot: &Snapshot) -> Vec<Vec<HitKey>> {
    real_searches()
        .iter()
        .map(|(query, request)| search(snapshot, query, request))
        .collect()
}

/// On a real file the hint is `posix_fadvise(WILLNEED)` on Linux and Android, through the descriptor a read-write
/// database reads with and under the mapping a read-only one reads through, and nothing elsewhere: the same hits
/// either way, cold and warm. No timing is asserted.
#[test]
fn a_database_on_a_real_file_finds_the_same_hits_cold_and_warm() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let expected = {
        let mut db = Database::create(&path, options(512, None)).unwrap();
        db.create_collection(schema()).unwrap();
        fill(&mut db, 3, 2_000);
        // Its segments are in its memory: no hint.
        all_hits(&db.snapshot())
    };
    assert!(expected.iter().all(|hits| !hits.is_empty()));
    let check = |snapshot: &Snapshot, what: &str| {
        for pass in ["cold", "warm"] {
            assert_eq!(all_hits(snapshot), expected, "{what}, {pass}");
        }
    };
    {
        let db = Database::open(&path, options(512, None)).unwrap();
        assert!(!db.container().is_mapped());
        check(&db.snapshot(), "read-write");
    }
    {
        // A cache that keeps nothing: every search reads everything from the file again, and asks for nothing.
        let db = Database::open(&path, options(512, Some(0))).unwrap();
        check(&db.snapshot(), "read-write, a cache that keeps nothing");
    }
    for mapped_reads in [MappedReads::IfLocal, MappedReads::Never] {
        for cache in [64 << 20, 0] {
            let options = ReadOnlyOptions::new()
                .mapped_reads(mapped_reads)
                .block_cache(Arc::new(BlockCache::new(cache)));
            let reader = ReadOnlyDatabase::open_with_options(&path, &options).unwrap();
            // Where the mapped tests of `tests/read_only_mapped.rs` run, a temporary directory is on a local disk and
            // the reader maps: the hints then go to the descriptor beside the mapping.
            let maps = mapped_reads == MappedReads::IfLocal
                && cfg!(any(target_os = "linux", target_os = "macos", windows));
            if maps || mapped_reads == MappedReads::Never {
                assert_eq!(reader.container().is_mapped(), maps, "{mapped_reads:?}");
            }
            check(
                &reader.snapshot(),
                &format!("read-only, {mapped_reads:?}, cache {cache}"),
            );
        }
    }
    // A compaction copies the live frames to a new file, and the open segments read (and ask) there from then on
    // (`Segment::relocate`). Twice on one handle: with nothing of the segments cached, then with a warm cache, each
    // time through the snapshot taken before it too. The same hits, cold and warm.
    {
        let mut db = Database::open(&path, options(512, None)).unwrap();
        let f = fields();
        let location =
            |db: &Database| db.manifest().collection("a").unwrap().segments()[0].location;
        for round in ["cold", "warm"] {
            let was_at = location(&db);
            // A dead frame to reclaim, so the segments move.
            db.put(
                "a",
                &Document::new("extra").with(f.title, Value::String("unrelated".into())),
                Durability::Fsync,
            )
            .unwrap();
            db.commit().unwrap();
            db.delete("a", "extra", Durability::Fsync).unwrap();
            db.commit().unwrap();
            // Taken once its memtable takes no more writes: what it shows is what the commits left.
            let before = db.snapshot();
            let done = db.compact().unwrap();
            // A new file, without the dead frames; the first compaction also moves the segments to new offsets (the
            // second finds them at the front already, and copies them there).
            assert!(done.after.total < done.before.total, "{round}: {done:?}");
            if round == "cold" {
                assert_ne!(location(&db), was_at, "the segments did not move");
            }
            check(
                &db.snapshot(),
                &format!("read-write, right after a compaction, {round}"),
            );
            check(
                &before,
                &format!("the snapshot from before the compaction, {round}"),
            );
        }
    }
    let db = Database::open(&path, options(512, None)).unwrap();
    check(&db.snapshot(), "read-write, reopened after a compaction");
    let reader = ReadOnlyDatabase::open_with_options(
        &path,
        &ReadOnlyOptions::new().mapped_reads(MappedReads::IfLocal),
    )
    .unwrap();
    check(&reader.snapshot(), "read-only, after a compaction");
}
