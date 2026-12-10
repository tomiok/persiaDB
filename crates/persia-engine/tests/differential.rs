//! The differential suite (ROADMAP 7.8.1; SPEC §7.1–§7.4, §7.7, §8.3): random corpora written through a `Database`
//! (puts, upserts, deletes, commits that flush the memtable into segments and drop the segments left with no live
//! document), then random queries with filters at any depth, searched over the whole collection, against the
//! reference (`tests/reference`), which scans the live documents and counts the statistics itself. The reference
//! evaluates every filter kind SPEC §7.1.2 allows (ROADMAP 8.1.15: `term`, `terms`, `range` with every bound shape,
//! `exists`, `and`, `or`, `not`) by the documents' values, beside `must`, beside `should` alone and beside a
//! `minimum_should_match`.
//!
//! Invariants, after every operation:
//! 1. A search returns exactly the live documents the reference matches, filters included, each once, with
//!    the reference's score within [`EPSILON`] of the query's scale. Statistics count every document of every
//!    segment, deleted or replaced ones too, plus the memtable's live documents (SPEC §7.2).
//! 2. Hits rank in the reference's order: no hit above one the reference scores higher beyond the tolerance, every
//!    pair compared. Ties rank by segment order with the memtable last, then docid (SPEC §7.3).
//! 3. Every pruning strategy, on the calling thread and on a pool, returns the same page, scores bit for bit; a page
//!    of `k` is the first `k` of the full ranking, and the page after its last cursor is the next `k`.
//! 4. Each hit's explanation scores the hit, bit for bit; each field of a word lists the frequency the reference
//!    counts, and the contributions sum to its `tf~` (SPEC §7.7). Explaining every docid of a view in one pass
//!    (`SearchPlan::explain_all`, ROADMAP 7.7.2), in descending order and one past the end, gives what a fresh tree
//!    gives each of them, matched or not.
//! 5. Relaxed with the collection's levels, a search returns what the reference cascade returns (SPEC §7.6, ROADMAP
//!    8.1.2, 8.2.2, 8.2.5, 8.2.6, 8.1.15, 8.1.18, 8.1.19, 8.1.21): L0, then L1 `synonyms` for user text (below), then
//!    L2 `drop_terms`' `minimum_should_match` ladder over a root `bool`'s `must` clauses beside its `must_not` and
//!    `filter`, then L3 `prefix` (the last term of 2 characters or more and every other
//!    of 3 characters or more as a `prefix` of 50 expansions, after the tier step `prefix:last` unless L2's last rung
//!    came first), then L4 `fuzzy` (each term of 4 characters or more as a `fuzzy` of 50 expansions at 1 edit, 2
//!    from 8 characters, after the tier step `fuzzy:1` when a term takes 2), then L5 `fallback` (every live document
//!    the root's filters keep and its `must_not` does not match, by the collection's static rank, then recency: the
//!    memtable first, then segments and docids descending, invariant 7), and under `filters: "last_resort"` L6
//!    `filters` (the root without its filters, when it has some and searches a word: the case's filter is the soft one,
//!    `soft_filter` or marked soft, ROADMAP 8.2.13), each step's matches the earlier
//!    steps lack, scored as the reference scores that step; L0 alone, ranked as a plain search, when it has
//!    `min_results` hits. Every step after L0 is held to the case's `max_expansions` and `max_terms` beside the steps it
//!    excludes (SPEC §7.1.3): `applied` lists it `:cut` or `:skipped` as the reference does. The response is flagged
//!    `fallback` exactly when L5 is the last step that found a hit, and `filters_dropped` exactly when L6 is. User
//!    text, compiled as SPEC §7.1.1 says (checked), also states its `original` and its hit step's `effective` and
//!    `corrected` (L4's corrections: each word no document holds, replaced by the most frequent term within its
//!    distance over the fields). A plan without L1 and L2 runs too, so L3 and L4 meet L0's misses alone.
//!    L1 (ROADMAP 8.1.18): the collection has random synonym groups (SPEC §6.2.1), and user text compiles to the runs
//!    `tests/reference/synonyms.rs` finds (SPEC §6.3.2: the longest term at each word, in each default field, the
//!    alternatives in group then term order, each once, at most 50, compiled as quoted phrases, and at most
//!    `max_terms − 2 · n` in all when compiled at the case's `max_terms`), checked against `Compiled::synonyms`. Its
//!    step requires each run or one of its alternatives; over the limits each run keeps its first alternatives at the
//!    highest shared count that fits, then one more each in text order where the step still fits (`synonyms:cut`),
//!    or the step is skipped (`synonyms:skipped`); a compilation that left some out lists it cut. The reference's step
//!    matches every document L0 matches at every count of alternatives per run (a self-check; the engine's step, which
//!    no search can see, is checked for it in-crate, `relax::synonyms`). Each text with a run is also searched at a
//!    `max_terms` inside its cut window, a different one at each operation.
//!    The default fields analyze apart (ROADMAP 8.1.24): `title` by `whitespace`, `body` by `standard-stop` ([`analyze`],
//!    checked against both analyzers on the generated alphabet). User text and synonym terms have capitals and `-`
//!    at times, and the pool other writings of its terms, so a term matches in one field only, two writings are one
//!    term in `body` alone, and a word is one token in `title` and several in `body` (compiled as SPEC §7.1.1 says
//!    for fields that split it apart, also through L2's importance, L3's last term and L4's corrections). The runs
//!    are each field's own, merged as SPEC §6.3.2 says: the union in group then term order (a later field's term
//!    before an earlier one's), the later field's overlapping match dropped, an alternative compiled away as a
//!    duplicate over the fields; each is covered. `standard-stop` is `standard` with English `stop` (registered, ROADMAP
//!    8.1.25): user text and synonym terms hold its stopwords ([`STOPWORDS`]), which leave gaps in `body` and stay in
//!    `title`, so a term matches across a gap only where the gaps line up (SPEC §6.3.2), and L2 drops a stopword
//!    clause first (SPEC §7.6); both are covered. A run whose alternatives all compile away is unreachable through
//!    `compile`, for any schema and analyzer (ROADMAP 8.1.26), so the compiler's unit test checks that guard alone: (a)
//!    a run's own query is built of `combined` leaves (each of its words, as SPEC §7.1.1 compiles a word); (b) an
//!    alternative of several tokens in some default field compiles, per field, to a `term` (one token), a `phrase` or
//!    `term`s required, never to a `combined`, so it is not the run's query; (c) an alternative of at most one token
//!    per field compiles as a word, equal to the run's query only when its token is the run's in every field, and then
//!    every field's synonym map reads it as the run's own term, so no field reports it as an alternative.
//!    OR groups (ROADMAP 10.1.70, SPEC §7.1.1, §7.6): about one text in three is written by an [`OrPlan`], with groups
//!    of 2 to 4 operands (words, phrases, `title:` and `tag:` clauses, at times a doubled `OR`, and a group of one
//!    operand left, `x OR ""`), phrases and `field:` clauses outside groups, and decoys: stray `OR`s at either end and
//!    beside excluded clauses (`-—` too), `""` and `-""`, and `or`, `Or` and `"OR"`, which are text. The model reads
//!    them itself ([`Text`]): a group compiles to one required `bool { should: [operands], minimum_should_match: 1 }`
//!    in text order, and the compilation's clauses (spans, forms, stopword flags, operands) and `effective` are checked
//!    against it ([`check_clauses`]). Its cascade reads the clauses, not the query's shape: a group ends a synonym run,
//!    is one L2 term whose IDF is the largest of its operands some document holds, has its word operands rewritten in
//!    place by L3 and L4 (only its last operand can hold the last term), and has each word operand corrected inside its
//!    group's text. [`built_texts`] writes OR texts each of those steps finds a hit by, and one with every decoy.
//! 6. A sort led by the score with a later key on the `n` column (each order and `missing` pair, with the proximity
//!    bonus and without, in turn) ranks as the score order re-sorted, among exact score ties, by the reference's `n`
//!    values, then location: every strategy, pages walked by cursor across ties, and on the pool a page of `k` and
//!    the one after its cursor (ROADMAP 7.4.11; SPEC §7.4).
//! 7. With a static rank (ROADMAP 10.1.65; SPEC §6.2.3, §7.2, §7.6, ADR-0044), which most cases draw ([`rank`]: on an
//!    `i64`, `f64` or `datetime` field (`votes`), either `fn`, a weight that may be 0, values missing, negative, `±0.0`,
//!    equal, at the type's extremes and large enough to saturate; the other cases have none, as before), invariants
//!    1 to 6 hold on the totals: every hit of a search and of every relaxed step that scores a query scores the
//!    reference's score plus the reference's contribution of its document's value (`tests/reference/static_rank.rs`),
//!    and its explanation is a `with_static_rank` node stating that contribution and value, bit for bit, around the
//!    query's tree, exactly when the weight is above 0. The tolerance of a total is the query's, relative to the
//!    query's scale, plus the rounding of the sum, never a share of the contribution ([`Scored::tolerance`]); and
//!    since a large contribution's rounding hides an error in the query's score, each explained hit's query tree is
//!    also held to the reference's query score at the query's own tolerance ([`check_query_score`]). An L5 hit
//!    scores the contribution alone, explained as `static_rank` with the value it read (none at a weight of 0, where
//!    L5 reads none, SPEC §7.7), and L5's hits are in the reference's order ([`Reference::fallback_order`]):
//!    contribution descending, then most recently written first, which here is recency (no merge moves a document:
//!    [`database`]; the model counts the writes, [`Model::written`], and reads no location of the engine's). The
//!    response's `fallback` is `static_rank` when the weight is above 0 and `recency` otherwise. Each relaxed hit's
//!    explanation is a `relaxed` node of its step around that tree. Four tests by hand run fixed cases through
//!    these same checks and assert what SPEC gives, on every run: [`l5_ranks_by_static_rank_then_recency_by_hand`]
//!    one order for every type, `fn` and a weight of 0; [`a_weight_of_0_is_no_static_rank_by_hand`] a weight of 0 in
//!    a query's hit and in an L5 hit, over documents that hold each type's extremes; [`static_rank_edges_by_hand`]
//!    a missing value, a `-0.0` and a contribution past `f64::MAX` on an `f64` field; and
//!    [`static_rank_extremes_by_hand`] each type's extremes under both `fn`s, at the largest weight and under
//!    `linear` at 1 too, each value and `linear` contribution worked out by hand (a `log1p` one is held to 13 digits
//!    of the logarithm worked out by hand). The checks count the edges they compare
//!    ([`cover_rank_edges`], [`Reference::cover_fallback`]), and those tests assert the counts of their own cases.
//!
//! Queries hold `prefix` and `fuzzy` leaves of few expansions (SPEC §7.1: the terms of highest collection `df`, ties
//! by bytes, one shared `idf`, a `fuzzy` term's edit-distance weight), checked by invariants 1–4 like any leaf. The
//! vocabulary ([`VOCAB`], [`TYPOS`]) makes completions and one- and two-edit neighbours common, and the test counts the
//! steps the reference cascade builds, so the property does not pass vacuously. The rarest kinds of step are built
//! on purpose in every case, not left to the seed (ROADMAP 8.1.27): one synonym writing of each shape ([`synonyms`]),
//! compiled alone and once searched ([`shaped_text`]); texts built from the live documents ([`built_texts`]); and each
//! `fuzzy` step that finds a hit, searched again at the bound where its expansions are cut. So their coverage asserts
//! hold on any `PROPTEST_RNG_SEED`.
//!
//! A case's static rank is one draw, which no text can build, so its keys are counted over draws, and none of them
//! is asserted over the random cases: a change of the draws, or another seed, may leave one undrawn while every
//! comparison passes. The common ones ([`COMMON_RANK_DRAWS`]: a collection with a static rank and without, each type
//! and `fn`, L5 ordered by recency and by the static rank, an older document above a more recent one, equal static
//! ranks, a missing value) were each met by several cases of a run on the seeds measured (the least common, equal
//! static ranks above 0 at L5, by one case in ten or more); the rare ones ([`RARE_RANK_EDGES`]: a weight of 0, a
//! `-0.0`, a saturated contribution) by a few cases of a run, or none. The tests by hand of invariant 7 are the
//! coverage of both, as fixed cases whose counts they assert, and [`collection_searches_match_the_reference`] only
//! prints which of them its cases did not reach.
//!
//! After the last operation of a case with a static rank, [`check`] also compares a query that matches every live
//! document: one that holds no title or body word is found by no word, so no other query is sure to score it and
//! have its `with_static_rank` node compared. It is one more comparison of each such case, on every seed, and no
//! coverage assert counts on it.
//!
//! The coverage asserts over the random cases (the steps') run only where `PROPTEST_CASES` is unset (the suite's own
//! 48 cases, or 512 with `slow`): a run that sets it (the nightly job does, `just test-slow`) compares every case it
//! draws and asserts no coverage of them. The tests by hand draw nothing: they compare and assert the same on every
//! run, whatever `PROPTEST_CASES`, `PROPTEST_RNG_SEED` and the features are.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::float_cmp,
    missing_docs
)] // Tests: inputs are generated; scores tie exactly or not at all.

mod reference;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::ops::{Bound, Range};
use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    CollectionSnapshot, CollectionViews, Database, DatabaseOptions, Execution, Located,
    ManualClock, RelaxedQuery, RelaxedResults, SearchHit, SearchPool, SearchRequest, SegmentIds,
    Threads,
};

use persia_engine::document::{Document, MAX_DATETIME, MIN_DATETIME, Value};
use persia_engine::memtable::MemtableView;
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{
    BoolQuery, BoostQuery, ClauseKind, CombinedQuery, Compiled, ConstantScoreQuery, DefaultFields,
    Filter, FilterValue, FuzzyQuery, PhraseQuery, PhraseTerm, PrefixQuery, Query, QueryCompiler,
    QueryError, QueryLimits, TermQuery, WeightedTerm,
};
use persia_engine::relax::{FallbackOrder, RelaxLevel, RelaxOptions, RelaxPlan};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldId, FieldKind, FilterRelaxation, KeywordOptions, Level,
    Levels, RankFn, RankingConfig, SchemaBuilder, StaticRank, TextOptions,
};
use persia_engine::search::{
    Explanation, Missing, Order, Pruning, SearchPlan, Sort, SortKey, SortValue,
};
use persia_engine::view::SearchView;
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseError, TestRunner};
use reference::bm25f::{Clause, Corpus, Doc, Field as RefField};
use reference::filter::selects;
use reference::search::Query as RefQuery;
use reference::static_rank as ref_rank;

/// The suite's own pool: a `Threads::Global` search of these small cases runs on the calling thread (SPEC §7.3,
/// ROADMAP 15.2.10), so the concurrent legs (shared thresholds, pages on the pool) run on a pool of their own, which
/// is never redirected.
fn pool() -> SearchPool {
    static POOL: std::sync::OnceLock<SearchPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| SearchPool::new(std::num::NonZeroUsize::new(3).unwrap()).unwrap())
        .clone()
}

/// As `tests/search.rs`: the largest difference from the reference's score, relative to the query's scale.
const EPSILON: f64 = 1e-9;

/// The reference's score of a hit (invariants 1, 2, 5 and 7), with the query's part kept apart from the static rank
/// added to it: the tolerance is relative to the query's scale, never to the contribution.
#[derive(Debug, Clone, Copy)]
struct Scored {
    /// What the hit scores: the query's score plus its document's static rank (SPEC §7.2), or at L5 the static rank
    /// alone.
    score: f64,
    /// The query's own score, before the static rank: what the query's tree of an explanation scores. 0 at L5.
    query: f64,
    /// The query's scale, which [`EPSILON`] is relative to.
    scale: f64,
    /// The static rank added to the query's score, or scored alone at L5: 0 when there is none.
    contribution: f64,
}

impl Scored {
    /// A query's score and scale with the static rank `contribution` added (SPEC §7.2): 0 adds nothing.
    fn of_query((query, scale): (f64, f64), contribution: f64) -> Self {
        Self {
            score: ref_rank::total(query, contribution),
            query,
            scale,
            contribution,
        }
    }

    /// An L5 hit's: the static rank alone, which no query scored (SPEC §7.6).
    fn fallback(contribution: f64) -> Self {
        Self {
            score: contribution,
            query: 0.0,
            scale: 0.0,
            contribution,
        }
    }

    /// How far the engine's score of the query alone may be from [`Self::query`].
    fn query_tolerance(self) -> f64 {
        EPSILON * self.scale.max(1.0)
    }

    /// How far the engine's score may be from [`Self::score`]. Without a contribution it is the query's tolerance.
    /// With one, the engine and the reference each round the sum of their query score and the same contribution
    /// (compared bit for bit where a hit is explained), so the two totals differ by the query's tolerance and at
    /// most half an ulp of each total, which twice `f64::EPSILON` of the total bounds. A contribution of 10⁹ (a
    /// `linear` rank of a `datetime`) therefore widens the tolerance by its own rounding, under 10⁻⁶, and not by
    /// `EPSILON` times itself, which would be as large as a whole text score. What the total's rounding hides is
    /// compared on the query's tree ([`check_query_score`]).
    fn tolerance(self) -> f64 {
        if self.contribution > 0.0 {
            self.query_tolerance() + 2.0 * f64::EPSILON * self.score.abs()
        } else {
            self.query_tolerance()
        }
    }
}
/// The documents' words: families a prefix completes (`ca` and `car` start several) and one- and two-edit neighbours
/// (`cart` and `card`, `cafe` and `café` one character apart in two bytes, `elephnat` a swap from `elephant`, `elegant`
/// two edits from it), of 3 to 8 characters, so L3 (ROADMAP 8.1.19) and L4 (ROADMAP 8.1.21) build steps often.
const VOCAB: [&str; 10] = [
    "cat", "cats", "cart", "card", "café", "cafe", "bee", "elephant", "elephnat", "elegant",
];
/// Words of queries alone, which no document holds: prefixes of the documents' words (`c` shorter than L3 expands
/// even last, ROADMAP 8.1.20, `ca` shorter than it expands other than last, `ele` not) and typos (`crat` a swap from
/// `cart`, `elehpant` a swap from `elephant`, `elepant` one edit from both `elephant` and `elegant`, `bees` and `carts`
/// an insertion).
const TYPOS: [&str; 8] = [
    "c", "ca", "ele", "crat", "carts", "bees", "elepant", "elehpant",
];
/// Words of user text and synonym terms alone that `body`'s English `stop` filter removes, leaving a gap, and `title`
/// keeps (ROADMAP 8.1.25); `be` also starts `bee`, which L3 completes in `title`.
const STOPWORDS: [&str; 3] = ["the", "of", "be"];
const TAGS: [&str; 3] = ["x", "y", "z"];
const NS: [i64; 4] = [-1, 0, 1, 2];
const TITLE: usize = 0;
const BODY: usize = 1;
const TAG: usize = 2;
const IDS: u8 = 10;
const PROPTEST_SEED: u64 = 0x7801_0000_0001;
const STRATEGIES: [Pruning; 3] = [
    Pruning::Exhaustive,
    Pruning::MaxScore,
    Pruning::BlockMaxWand,
];

/// Per text field: `boost`, `k1`, `b`.
type Params = [(f64, f64, f64); 2];

/// The built-in analyzers and `standard-stop@1`, `body`'s: `standard` with the English `stop` filter after
/// `lowercase` (ROADMAP 8.1.25), which no built-in is (each one with `stop` also stems).
fn registry() -> &'static AnalyzerRegistry {
    static REGISTRY: std::sync::OnceLock<AnalyzerRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = AnalyzerRegistry::builtin();
        let analyzer = persia_analysis::Analyzer::builder(persia_analysis::StandardTokenizer)
            .filter(persia_analysis::NfkcFilter)
            .filter(persia_analysis::LowercaseFilter)
            .filter(persia_analysis::StopwordFilter::english())
            .filter(persia_analysis::TokenLengthGuard::default())
            .build();
        registry.register("standard-stop", 1, analyzer).unwrap();
        registry
    })
}

/// The schema of a collection without a static rank: `title`, `body`, `tag` and `n`.
fn schema(p: &Params, synonyms: &[Vec<String>]) -> CollectionSchema {
    schema_with(p, synonyms, None)
}

/// The field a case's static rank is on. A new schema's field ids follow the byte order of the names, and the
/// strategies build their filters and queries from the ids of [`schema`]'s fields before a case draws its static
/// rank, so the name sorts after theirs: `title`, `body`, `tag` and `n` keep their ids beside it.
const RANK: &str = "votes";

/// [`schema`], with the field [`RANK`] and the static rank on it when the case has one (invariant 7).
fn schema_with(p: &Params, synonyms: &[Vec<String>], rank: Option<Rank>) -> CollectionSchema {
    // `title` by `whitespace` and `body` by `standard-stop` (ROADMAP 8.1.24, 8.1.25): on the documents' lowercase words
    // (none a stopword) both give the words as they are, at positions 0, 1, 2... (the reference's tokens); user text
    // and synonym terms analyze apart in them ([`analyze`]).
    let text = |analyzer: &str, (boost, k1, b)| {
        FieldKind::Text(
            TextOptions::default()
                .analyzer(AnalyzerRef::parse_in(&format!("{analyzer}@1"), registry()).unwrap())
                .boost(boost)
                .k1(k1)
                .b(b)
                .positions(true),
        )
    };
    let builder = SchemaBuilder::new("c")
        .field("title", text("whitespace", p[0]))
        .field("body", text("standard-stop", p[1]))
        .field("tag", FieldKind::Keyword(KeywordOptions::default()))
        .field("n", FieldKind::I64 { stored: false })
        .synonyms(synonyms.to_vec());
    let builder = match rank {
        Some(rank) => {
            let mut static_rank = StaticRank::new(RANK);
            static_rank.weight = rank.weight;
            static_rank.function = if rank.linear {
                RankFn::Linear
            } else {
                RankFn::Log1p
            };
            let stored = rank.stored;
            let kind = match rank.kind {
                RankKind::I64 => FieldKind::I64 { stored },
                RankKind::F64 => FieldKind::F64 { stored },
                RankKind::Datetime => FieldKind::Datetime { stored },
            };
            builder
                .field(RANK, kind)
                .ranking(RankingConfig::default().static_rank(Some(static_rank)))
        }
        None => builder,
    };
    builder.build().unwrap()
}

/// The type of a case's [`RANK`] field: each one a static rank may be on (SPEC §6.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RankKind {
    I64,
    F64,
    Datetime,
}

/// A collection's static rank in a case (SPEC §6.2.3, invariant 7): `weight · fn(v)` of the field [`RANK`], of type
/// `kind`, stored or not (the column is read either way).
#[derive(Debug, Clone, Copy)]
struct Rank {
    /// `fn`: `linear`, else `log1p`.
    linear: bool,
    /// `0 ≤ weight ≤ 1000`; at 0 nothing is added and L5 ranks by recency alone.
    weight: f64,
    kind: RankKind,
    stored: bool,
}

/// What a document's [`RANK`] value was drawn as, whatever the field's type ([`Rank::value`] gives the type's value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// A small number, negative ones too (which rank as 0): the same order in every type, and two documents that
    /// draw the same one tie.
    Small(i64),
    /// One of the type's edges, `0..EDGES`: its extremes, zeros, and values that saturate a contribution or absorb a
    /// query's score.
    Edge(u8),
}

/// How many edges a type has ([`Drawn::Edge`]).
const EDGES: u8 = 6;

impl Rank {
    /// The [`RANK`] value written for `drawn`. An infinite `f64` cannot be indexed (SPEC §6.2.2).
    fn value(self, drawn: Drawn) -> Value {
        match (self.kind, drawn) {
            (RankKind::I64, Drawn::Small(v)) => Value::I64(v),
            // Sevenths: fractions no float holds exactly.
            #[allow(clippy::cast_precision_loss)] // small values, exact
            (RankKind::F64, Drawn::Small(v)) => Value::F64(v as f64 / 7.0),
            (RankKind::Datetime, Drawn::Small(v)) => Value::Datetime(v * 1_000_003),
            // `i64::MAX − 1` reads as the same float as `i64::MAX`: two keys, one contribution.
            (RankKind::I64, Drawn::Edge(e)) => {
                Value::I64([i64::MAX, i64::MIN, 1 << 60, 0, -1, i64::MAX - 1][usize::from(e)])
            }
            (RankKind::F64, Drawn::Edge(e)) => {
                Value::F64([f64::MAX, -1e300, 1e300, 0.0, -0.0, 1e-300][usize::from(e)])
            }
            // The last datetime and the one before it read as the same float too.
            (RankKind::Datetime, Drawn::Edge(e)) => Value::Datetime(
                [
                    MAX_DATETIME,
                    MIN_DATETIME,
                    1_700_000_000_000_000,
                    0,
                    -1,
                    MAX_DATETIME - 1,
                ][usize::from(e)],
            ),
        }
    }

    /// The reference's contribution of a document that drew `drawn` (`None`: no value), and the value it read, as
    /// SPEC §6.2.3 says: an integer or a datetime's microseconds as a float; `-0.0` is stored as `0.0` (§6.4.1).
    fn contribution(self, drawn: Option<Drawn>) -> (f64, Option<f64>) {
        #[allow(clippy::cast_precision_loss)]
        let value = drawn.map(|d| match self.value(d) {
            Value::I64(v) | Value::Datetime(v) => v as f64,
            Value::F64(v) => v + 0.0,
            other => panic!("{other:?}"),
        });
        let function = if self.linear {
            ref_rank::RankFn::Linear
        } else {
            ref_rank::RankFn::Log1p
        };
        (ref_rank::contribution(self.weight, function, value), value)
    }
}

/// `title`, `body`, `tag` (the reference's field indices), then `n`.
fn ids(schema: &CollectionSchema) -> [FieldId; 4] {
    ["title", "body", "tag", "n"].map(|n| schema.field(n).unwrap().id())
}

/// The default fields of user text, `title` and `body`, in ascending field id (SPEC §7.1.1).
fn default_fields(fields: &[FieldId; 4]) -> [usize; 2] {
    let mut order = [TITLE, BODY];
    order.sort_by_key(|&f| fields[f]);
    order
}

/// A token of a field's analysis: its text, its byte span in the analyzed text, and its position.
type Analyzed = (String, Range<usize>, u32);

/// How a default field analyzes `text` at query time (SPEC §6.3.3, §6.3.4), on the alphabet the generators write
/// (letters, a `-` inside a word, spaces): `title` by `whitespace`, each run of other characters as written; `body` by
/// `standard-stop`, whose UAX #29 words are there the runs of letters (`-` is a word break), NFKC (the letters are
/// already composed) and lowercased, so `Cat` and `cat` are one term in `body` alone, and `cat-bee` is two tokens there
/// and one in `title`; then English stopwords removed (ROADMAP 8.1.25). Positions 0, 1, 2... in word order: a removed
/// stopword keeps its position, so `cat the bee` is `cat` at 0 and `bee` at 2 in `body`.
fn analyze(field: usize, text: &str) -> Vec<Analyzed> {
    analyze_counted(field, text).0
}

/// [`analyze`], and how many positions the text took (the tokenizer's words, removed stopwords included).
fn analyze_counted(field: usize, text: &str) -> (Vec<Analyzed>, u32) {
    let breaks = |c: char| c.is_whitespace() || (field == BODY && (c == '-' || c == '—'));
    let mut out = Vec::new();
    let mut position = 0u32;
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, breaks(c)) {
            (None, false) => start = Some(i),
            (Some(s), true) => {
                let word = text.get(s..i).unwrap();
                let term = if field == BODY {
                    word.to_lowercase()
                } else {
                    word.to_owned()
                };
                let stopword =
                    field == BODY && persia_analysis::ENGLISH_STOPWORDS.contains(&term.as_str());
                if !stopword {
                    out.push((term, s..i, position));
                }
                position += 1;
                start = None;
            }
            _ => {}
        }
    }
    (out, position)
}

/// [`analyze`] as `tests/reference/synonyms.rs` reads an analysis: the tokens and the positions they took.
fn tokens(field: usize, text: &str) -> (Vec<reference::synonyms::Token>, u32) {
    let (analyzed, took) = analyze_counted(field, text);
    let tokens: Vec<_> = analyzed.into_iter().map(|(t, _, p)| (t, p)).collect();
    (tokens, took)
}

/// Whether a word is a stopword clause (SPEC §7.1.1, ROADMAP 8.2.2.1): `body` analyzes it to no token because its
/// `stop` filter removed one. `title` removes none.
fn stopword(word: &str) -> bool {
    let (tokens, took) = analyze_counted(BODY, word);
    tokens.is_empty() && took > 0
}

/// A query matching any of `alternatives`: itself when there is one (SPEC §7.1.1: "one of the fields must match").
fn one_of(mut alternatives: Vec<RefQuery>) -> Option<RefQuery> {
    match alternatives.len() {
        0 => None,
        1 => alternatives.pop(),
        _ => Some(RefQuery::Bool {
            must: Vec::new(),
            should: alternatives,
            must_not: Vec::new(),
            filter: Vec::new(),
            minimum_should_match: 0,
        }),
    }
}

/// SPEC §7.1.1's parts of a word over the default fields `order`, each field at its schema boost: fields where it
/// analyzes to no token are left out. When the fields agree on how to split it (no two token spans overlap unless
/// equal), each span is one required `combined` over the fields that have it; otherwise each field requires its own
/// tokens (each a one-field `combined`, several in a `bool`), and one of the fields must match: one part.
fn compile_word(word: &str, order: &[usize; 2], params: &Params) -> Vec<RefQuery> {
    let per_field: Vec<(usize, Vec<Analyzed>)> = order
        .iter()
        .map(|&f| (f, analyze(f, word)))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    let clause = |field: usize, term: &str| Clause {
        field,
        term: term.to_owned(),
        weight: params[field].0,
    };
    let mut spans: Vec<Range<usize>> = per_field
        .iter()
        .flat_map(|(_, t)| t.iter().map(|t| t.1.clone()))
        .collect();
    spans.sort_by_key(|s| (s.start, s.end));
    spans.dedup();
    if spans.windows(2).all(|w| w[0].end <= w[1].start) {
        return spans
            .iter()
            .map(|span| {
                RefQuery::Combined(
                    per_field
                        .iter()
                        .filter_map(|(f, t)| {
                            t.iter().find(|t| t.1 == *span).map(|t| clause(*f, &t.0))
                        })
                        .collect(),
                )
            })
            .collect();
    }
    let should = per_field
        .iter()
        .map(|(f, t)| {
            let mut must: Vec<RefQuery> = t
                .iter()
                .map(|t| RefQuery::Combined(vec![clause(*f, &t.0)]))
                .collect();
            if must.len() == 1 {
                return must.remove(0);
            }
            RefQuery::Bool {
                must,
                should: Vec::new(),
                must_not: Vec::new(),
                filter: Vec::new(),
                minimum_should_match: 0,
            }
        })
        .collect();
    one_of(should).into_iter().collect()
}

/// A synonym term compiled as the quoted phrase `"<term>"` would be (SPEC §6.3.2, §7.1.1): a word when it has at most
/// one token in every default field ([`compile_word`], its parts required together); else per field with a token a
/// `phrase` of its tokens at their relative positions (both fields have positions), a `term` where it has one, and
/// one of the fields must match. `None` when it has no token.
fn quoted(term: &str, order: &[usize; 2], params: &Params) -> Option<RefQuery> {
    let per_field: Vec<(usize, Vec<Analyzed>)> =
        order.iter().map(|&f| (f, analyze(f, term))).collect();
    if per_field.iter().all(|(_, t)| t.len() <= 1) {
        let mut parts = compile_word(term, order, params);
        // Several parts (fields that agree on a split) need an analyzer that splits like `standard` in both fields;
        // not reached with `whitespace` beside it.
        return match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(RefQuery::Bool {
                must: parts,
                should: Vec::new(),
                must_not: Vec::new(),
                filter: Vec::new(),
                minimum_should_match: 0,
            }),
        };
    }
    let should = per_field
        .into_iter()
        .filter(|(_, t)| !t.is_empty())
        .map(|(field, t)| {
            let weight = params[field].0;
            if let [(term, _, _)] = t.as_slice() {
                return RefQuery::Word(vec![Clause {
                    field,
                    term: term.clone(),
                    weight,
                }]);
            }
            let first = t[0].2;
            RefQuery::Phrase {
                field,
                terms: t
                    .into_iter()
                    .map(|(term, _, p)| (term, p - first))
                    .collect(),
                weight,
            }
        })
        .collect();
    one_of(should)
}

/// A document's values: the reference's fields, `n`, and what its [`RANK`] value was drawn as (written only in a case
/// with a static rank, [`Values::ranked`]).
#[derive(Debug, Clone)]
struct Values {
    doc: Doc,
    n: Option<i64>,
    rank: Option<Drawn>,
}

impl Values {
    /// [`Self::document`] with its [`RANK`] value under `rank` (the field's id and the case's static rank).
    fn ranked(&self, fields: &[FieldId; 4], id: &str, rank: Option<(FieldId, Rank)>) -> Document {
        let d = self.document(fields, id);
        match rank.zip(self.rank) {
            Some(((field, rank), drawn)) => d.with(field, rank.value(drawn)),
            None => d,
        }
    }

    fn document(&self, fields: &[FieldId; 4], id: &str) -> Document {
        let mut d = Document::new(id);
        for f in [TITLE, BODY] {
            if !self.doc[f].is_empty() {
                d = d.with(fields[f], Value::String(self.doc[f].join(" ")));
            }
        }
        match self.doc[TAG].as_slice() {
            [] => {}
            [one] => d = d.with(fields[TAG], Value::String(one.clone())),
            many => d = d.with(fields[TAG], Value::Strings(many.to_vec())),
        }
        if let Some(n) = self.n {
            d = d.with(fields[3], Value::I64(n));
        }
        d
    }
}

/// The engine's form of a reference query.
fn engine_query(q: &RefQuery, fields: &[FieldId; 4]) -> Query {
    match q {
        RefQuery::Word(clauses) if clauses.len() == 1 => Query::Term(TermQuery {
            field: fields[clauses[0].field],
            term: clauses[0].term.clone(),
        }),
        RefQuery::Word(clauses) | RefQuery::Combined(clauses) => Query::Combined(CombinedQuery {
            fields: clauses
                .iter()
                .map(|c| WeightedTerm {
                    field: fields[c.field],
                    term: c.term.clone(),
                    weight: c.weight,
                })
                .collect(),
        }),
        RefQuery::Phrase { field, terms, .. } => Query::Phrase(PhraseQuery {
            field: fields[*field],
            terms: terms
                .iter()
                .map(|(term, position)| PhraseTerm {
                    term: term.clone(),
                    position: *position,
                })
                .collect(),
        }),
        RefQuery::Bool {
            must,
            should,
            must_not,
            filter,
            minimum_should_match,
        } => {
            let all = |qs: &[RefQuery]| qs.iter().map(|q| engine_query(q, fields)).collect();
            Query::Bool(BoolQuery {
                must: all(must),
                should: all(should),
                must_not: all(must_not),
                filter: filter.clone(),
                minimum_should_match: u32::try_from(*minimum_should_match).unwrap(),
            })
        }
        RefQuery::Boost(inner, boost) => Query::Boost(BoostQuery {
            query: Box::new(engine_query(inner, fields)),
            boost: *boost,
        }),
        RefQuery::Constant(inner, score) => Query::ConstantScore(ConstantScoreQuery {
            query: Box::new(engine_query(inner, fields)),
            score: *score,
        }),
        RefQuery::All => Query::MatchAll,
        RefQuery::Prefix {
            field,
            prefix,
            max_expansions,
            ..
        } => Query::Prefix(PrefixQuery {
            field: fields[*field],
            prefix: prefix.clone(),
            max_expansions: u32::try_from(*max_expansions).unwrap(),
        }),
        RefQuery::Fuzzy {
            field,
            term,
            distance,
            max_expansions,
            ..
        } => Query::Fuzzy(FuzzyQuery {
            field: fields[*field],
            term: term.clone(),
            distance: *distance,
            max_expansions: u32::try_from(*max_expansions).unwrap(),
        }),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Strategies

fn word() -> impl Strategy<Value = String> {
    prop::sample::select(&VOCAB[..]).prop_map(str::to_owned)
}

/// A word of a query: mostly a document's, else one no document holds ([`TYPOS`]) or a document's word cut short,
/// which L3 completes.
fn query_word() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => word(),
        1 => prop::sample::select(&TYPOS[..]).prop_map(str::to_owned),
        1 => (word(), 2..8_usize).prop_map(|(w, n)| w.chars().take(n.min(w.chars().count() - 1)).collect()),
    ]
}

/// A word of user text: typos as often as the documents' words, so L4 has words to correct (ROADMAP 8.1.21); at times
/// with capitals ([`cased`]), which `body` lowercases and `title` keeps, or two words joined by `-`, which `body`
/// splits and `title` keeps whole (ROADMAP 8.1.24).
fn text_word() -> impl Strategy<Value = String> {
    let plain = || {
        prop_oneof![
            2 => word(),
            2 => prop::sample::select(&TYPOS[..]).prop_map(str::to_owned),
            1 => query_word(),
        ]
    };
    let maybe_cased = move || {
        prop_oneof![
            3 => plain(),
            1 => (plain(), any::<bool>()).prop_map(|(w, all)| cased(&w, all)),
        ]
    };
    prop_oneof![
        8 => plain(),
        1 => (plain(), any::<bool>()).prop_map(|(w, all)| cased(&w, all)),
        1 => (maybe_cased(), maybe_cased()).prop_map(|(a, b)| format!("{a}-{b}")),
    ]
}

/// Another writing of a synonym term that `body` analyzes alike: `how` 0 its first letter a capital, 1 every letter,
/// 2 its words joined by `-`.
fn writing(term: &str, how: u8) -> String {
    match how {
        0 => cased(term, false),
        1 => cased(term, true),
        _ => term.split_whitespace().collect::<Vec<_>>().join("-"),
    }
}

/// `text` with its first letter a capital (`Cat bee`), or every letter (`CAT BEE`, `CAFÉ`).
fn cased(text: &str, all: bool) -> String {
    if all {
        return text.to_uppercase();
    }
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A prefix of a query word, of 1 character or more.
fn prefix_of() -> impl Strategy<Value = String> {
    (query_word(), 1..9_usize).prop_map(|(w, n)| w.chars().take(n).collect())
}

/// The `max_expansions` of a programmatic `prefix`: small enough to cut the vocabulary's expansions short, or the 50
/// the engine builds.
fn max_expansions() -> impl Strategy<Value = usize> {
    prop_oneof![2 => 1..4_usize, 1 => Just(50_usize)]
}

fn words(max: usize) -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(word(), 0..max)
}

fn values() -> impl Strategy<Value = Values> {
    (
        prop_oneof![6 => words(6), 1 => words(40)],
        words(12),
        prop::collection::vec(
            prop::sample::select(&TAGS[..]).prop_map(str::to_owned),
            0..3,
        ),
        prop::option::of(prop::sample::select(&NS[..])),
        drawn(),
    )
        .prop_map(|(title, body, tags, n, rank)| Values {
            doc: vec![title, body, tags],
            n,
            rank,
        })
}

/// A document's [`RANK`] value (invariant 7): none for one in five; else a small number, often one of two that many
/// documents share, so equal static ranks (which recency orders) are common, or one of the type's edges.
fn drawn() -> impl Strategy<Value = Option<Drawn>> {
    prop::option::weighted(
        0.8,
        prop_oneof![
            4 => (-500..=1500_i64).prop_map(Drawn::Small),
            3 => prop::sample::select(&[7_i64, 300][..]).prop_map(Drawn::Small),
            3 => (0..EDGES).prop_map(Drawn::Edge),
        ],
    )
}

/// A case's static rank (invariant 7): none in three cases of ten, so the collections without one stay covered; else
/// on each type, with each `fn`, at the default weight, the largest, a random one, or 0 (which adds nothing and
/// leaves L5 to recency, SPEC §7.6).
fn rank() -> impl Strategy<Value = Option<Rank>> {
    prop::option::weighted(
        0.7,
        (
            any::<bool>(),
            prop_oneof![
                2 => Just(1.0),
                1 => Just(1000.0),
                3 => 0.001..10.0_f64,
                1 => Just(0.0),
            ],
            prop_oneof![
                Just(RankKind::I64),
                Just(RankKind::F64),
                Just(RankKind::Datetime)
            ],
            any::<bool>(),
        )
            .prop_map(|(linear, weight, kind, stored)| Rank {
                linear,
                weight,
                kind,
                stored,
            }),
    )
}

#[derive(Debug, Clone)]
enum Op {
    Put(u8, Values),
    Delete(u8),
    Commit,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (0..IDS, values()).prop_map(|(id, v)| Op::Put(id, v)),
        2 => (0..IDS).prop_map(Op::Delete),
        2 => Just(Op::Commit),
    ]
}

/// A leaf: a `term` on a text field or the keyword field, a `combined` over both text fields, a phrase, or
/// `match_all`.
fn leaf(params: Params) -> impl Strategy<Value = RefQuery> {
    let weight = prop_oneof![Just(1.0), 0.1..10.0_f64];
    prop_oneof![
        4 => (0..2_usize, query_word()).prop_map(move |(field, term)| RefQuery::Word(vec![Clause {
            field,
            term,
            weight: params[field].0,
        }])),
        1 => prop::sample::select(&TAGS[..]).prop_map(|t| RefQuery::Word(vec![Clause {
            field: TAG,
            term: t.to_owned(),
            weight: 1.0,
        }])),
        2 => (query_word(), query_word(), weight.clone(), weight).prop_map(|(a, b, wa, wb)| RefQuery::Word(vec![
            Clause { field: TITLE, term: a, weight: wa },
            Clause { field: BODY, term: b, weight: wb },
        ])),
        2 => (0..2_usize, prop::collection::vec((word(), 0..2_u32), 1..4)).prop_map(move |(field, terms)| {
            let mut at = 0;
            let terms = terms
                .into_iter()
                .enumerate()
                .map(|(i, (t, gap))| {
                    if i > 0 {
                        at += 1 + gap;
                    }
                    (t, at)
                })
                .collect();
            RefQuery::Phrase { field, terms, weight: params[field].0 }
        }),
        1 => Just(RefQuery::All),
        // SPEC §7.1 expansion (ROADMAP 8.1.19), its few `max_expansions` keeping the terms of highest `df`.
        1 => (0..2_usize, prefix_of(), max_expansions()).prop_map(move |(field, prefix, max_expansions)| {
            RefQuery::Prefix { field, prefix, max_expansions, weight: params[field].0 }
        }),
        // A `fuzzy` of either distance (ROADMAP 8.1.21): the vocabulary holds words one and two edits apart.
        1 => (0..2_usize, query_word(), 1..=2_u8, max_expansions()).prop_map(move |(field, term, distance, max_expansions)| {
            RefQuery::Fuzzy { field, term, distance, max_expansions, weight: params[field].0 }
        }),
        // On the keyword field: `x`, `y` and `z` are one substitution apart, so its cap and ties decide.
        1 => (prop::sample::select(&TAGS[..]), max_expansions()).prop_map(|(t, max_expansions)| RefQuery::Fuzzy {
            field: TAG, term: t.to_owned(), distance: 1, max_expansions, weight: 1.0,
        }),
    ]
}

/// `filter` clauses of a `bool`: none half the time, else one or two (ROADMAP 8.1.15).
fn filters(fields: [FieldId; 4]) -> impl Strategy<Value = Vec<Filter>> {
    prop_oneof![
        1 => Just(Vec::new()),
        1 => prop::collection::vec(filter(fields), 1..3),
    ]
}

/// A query of the reference, its `bool`s with filters at any depth (ROADMAP 8.1.15): beside `must`, beside `should`
/// alone (which they make optional, SPEC §7.1), and beside a `minimum_should_match`.
fn query(params: Params, fields: [FieldId; 4]) -> impl Strategy<Value = RefQuery> {
    leaf(params).prop_recursive(3, 16, 4, move |inner| {
        prop_oneof![
            4 => (
                prop::collection::vec(inner.clone(), 0..3),
                prop::collection::vec(inner.clone(), 0..3),
                prop::collection::vec(inner.clone(), 0..2),
                filters(fields),
            )
                .prop_map(|(must, should, must_not, filter)| RefQuery::Bool { must, should, must_not, filter, minimum_should_match: 0 }),
            // Several required clauses and no `should`: what L2 `drop_terms` relaxes (ROADMAP 8.2.2), its steps keeping
            // the root's filters.
            2 => (prop::collection::vec(inner.clone(), 2..6), prop::collection::vec(inner.clone(), 0..2), filters(fields))
                .prop_map(|(must, must_not, filter)| RefQuery::Bool { must, should: Vec::new(), must_not, filter, minimum_should_match: 0 }),
            // `minimum_should_match` (ROADMAP 8.1.6): up to one past the `should` clauses, with or without `must` and
            // filters. The count is drawn once the clauses are, so every value from 1 to one past them comes up.
            2 => (
                prop::collection::vec(inner.clone(), 0..2),
                prop::collection::vec(inner.clone(), 1..5),
                prop::collection::vec(inner.clone(), 0..2),
                filters(fields),
            )
                .prop_flat_map(|(must, should, must_not, filter)| {
                    let most = should.len() + 1;
                    (Just(must), Just(should), Just(must_not), Just(filter), 1..=most)
                })
                .prop_map(|(must, should, must_not, filter, minimum_should_match)| RefQuery::Bool { must, should, must_not, filter, minimum_should_match }),
            // `should` clauses beside filters alone: optional at 0 (every selected document matches), required at
            // `minimum_should_match` 1 or more (ROADMAP 8.1.15).
            2 => (
                prop::collection::vec(inner.clone(), 1..4),
                prop::collection::vec(filter(fields), 1..3),
                0..3_usize,
            )
                .prop_map(|(should, filter, minimum_should_match)| RefQuery::Bool { must: Vec::new(), should, must_not: Vec::new(), filter, minimum_should_match }),
            // Wide: a disjunction past its few-clause scan, onto its heap (ROADMAP 7.4.7).
            1 => prop::collection::vec(leaf(params), 9..14)
                .prop_map(|should| RefQuery::Bool { must: Vec::new(), should, must_not: Vec::new(), filter: Vec::new(), minimum_should_match: 0 }),
            // Wide with `minimum_should_match`: the heap skipping documents on too few clauses.
            1 => (prop::collection::vec(leaf(params), 9..14), 2..5_usize).prop_map(|(should, minimum_should_match)| {
                RefQuery::Bool { must: Vec::new(), should, must_not: Vec::new(), filter: Vec::new(), minimum_should_match }
            }),
            1 => (inner.clone(), 0.5..4.0_f64).prop_map(|(q, b)| RefQuery::Boost(Box::new(q), b)),
            1 => (inner, 0.0..5.0_f64).prop_map(|(q, s)| RefQuery::Constant(Box::new(q), s)),
        ]
    })
}

/// A range bound on `n`: none, inclusive or exclusive.
fn bound(kind: u8, v: i64) -> Bound<FilterValue> {
    match kind {
        0 => Bound::Unbounded,
        1 => Bound::Included(FilterValue::I64(v)),
        _ => Bound::Excluded(FilterValue::I64(v)),
    }
}

/// A filter of every kind SPEC §7.1.2 allows (ROADMAP 8.1.15), by field id (the schema's ids do not depend on the
/// parameters): `term` and `terms` on the `keyword` `tag` and the `i64` `n` (values `n` never holds too), `range` on
/// `n` with every bound shape (`gt`/`gte`, `lt`/`lte`, either side open; never empty), `exists` on `tag`, `n` and the
/// `text` `title`, and `and`, `or` (empty too) and `not` of those.
fn filter(fields: [FieldId; 4]) -> impl Strategy<Value = Filter> {
    let (title, tag, n) = (fields[TITLE], fields[TAG], fields[3]);
    let keyword = || prop::sample::select(&TAGS[..]).prop_map(|t| FilterValue::Keyword(t.into()));
    // One past the values the documents hold: a term that selects nothing.
    let number = || (-1_i64..4).prop_map(FilterValue::I64);
    let leaf = prop_oneof![
        2 => keyword().prop_map(move |value| Filter::Term { field: tag, value }),
        2 => prop::collection::vec(keyword(), 0..3)
            .prop_map(move |values| Filter::Terms { field: tag, values }),
        1 => number().prop_map(move |value| Filter::Term { field: n, value }),
        1 => prop::collection::vec(number(), 0..3)
            .prop_map(move |values| Filter::Terms { field: n, values }),
        3 => (0..3_u8, 0..3_u8, prop::sample::select(&NS[..]), prop::sample::select(&NS[..])).prop_map(
            move |(lo, hi, a, b)| {
                let (a, b) = (a.min(b), a.max(b));
                // At least one bound, and not empty: equal bounds are both inclusive (SPEC §7.1.2).
                let (lo, hi) = match (lo, hi) {
                    (0, 0) => (1, 0),
                    (lo, hi) if a == b && lo != 0 && hi != 0 => (1, 1),
                    kinds => kinds,
                };
                Filter::Range { field: n, lower: bound(lo, a), upper: bound(hi, b) }
            },
        ),
        1 => Just(Filter::Exists { field: n }),
        1 => Just(Filter::Exists { field: tag }),
        1 => Just(Filter::Exists { field: title }),
    ];
    leaf.prop_recursive(2, 6, 2, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Filter::And),
            prop::collection::vec(inner.clone(), 0..3).prop_map(Filter::Or),
            inner.prop_map(|f| Filter::Not(Box::new(f))),
        ]
    })
}

fn params() -> impl Strategy<Value = Params> {
    let field = (
        prop_oneof![Just(1.0), 0.5..5.0_f64],
        prop_oneof![Just(1.2), 0.0..3.0_f64],
        prop_oneof![Just(0.75), 0.0..=1.0_f64],
    );
    (field.clone(), field).prop_map(|(a, b)| [a, b])
}

#[derive(Debug, Clone)]
struct Case {
    params: Params,
    /// The collection's synonym groups (SPEC §6.2.1), which L1 expands user text with (ROADMAP 8.1.18).
    synonyms: Vec<Vec<String>>,
    ops: Vec<Op>,
    /// Each with an optional filter, and whether the query is beside it as a `should` (optional: every selected
    /// document matches, scoring the query or 0) rather than as the `must`.
    queries: Vec<(RefQuery, Option<(Filter, bool)>)>,
    /// User text, compiled and relaxed (invariant 5): what a level states of a query from `q`.
    texts: Texts,
    /// The `max_expansions` limit the relaxed steps are held to (SPEC §7.1.3).
    max_expansions: usize,
    /// The `max_terms` limit the relaxed steps are held to (SPEC §7.1.3), which cuts L1's alternatives; the other
    /// limits the defaults'.
    max_terms: usize,
    /// Whether user text is compiled at `max_terms` too (when its query fits it), so the compilation bounds the
    /// alternatives (SPEC §6.3.2), rather than at the defaults.
    compile_at_limit: bool,
    k: usize,
    /// The collection's static rank, when it has one (invariant 7).
    rank: Option<Rank>,
}

/// A case's user text (invariant 5).
#[derive(Debug, Clone)]
struct Texts {
    /// Searched after every operation.
    random: Vec<Text>,
    /// Written as terms the synonym groups were shaped for ([`shaped_text`]): searched after the case's last operation
    /// only, with [`built_texts`] (ROADMAP 8.1.27).
    shaped: Option<Text>,
    /// Each term a group was shaped for, as its own text: compiled after the case's last operation, its runs checked
    /// against the reference's (SPEC §6.3.2), and not searched, so every shape meets the compiler in every case.
    shapes: Vec<Text>,
}

/// A clause's form in user text, or an OR group operand's (SPEC §7.1.1, ROADMAP 10.1.70).
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    /// A word.
    Word(String),
    /// A `"phrase"`: its text between the quotes. `""` analyzes to no token.
    Phrase(String),
    /// `title:<word>` or `tag:<value>`: the field ([`TITLE`] or [`TAG`]) and the text after the colon.
    Field(usize, String),
}

impl Piece {
    /// As written in the text.
    fn written(&self) -> String {
        match self {
            Self::Word(w) => w.clone(),
            Self::Phrase(p) => format!("\"{p}\""),
            Self::Field(f, w) => format!("{}:{w}", if *f == TAG { "tag" } else { "title" }),
        }
    }

    /// Its form (SPEC §7.1.1).
    fn kind(&self) -> ClauseKind {
        match self {
            Self::Word(_) => ClauseKind::Word,
            Self::Phrase(_) => ClauseKind::Phrase,
            Self::Field(..) => ClauseKind::Field,
        }
    }

    /// Whether some default field analyzes it to a token (a `field:` clause always has one here): `""` has none.
    fn has_token(&self) -> bool {
        match self {
            Self::Word(w) | Self::Phrase(w) => {
                [TITLE, BODY].iter().any(|&f| !analyze(f, w).is_empty())
            }
            Self::Field(..) => true,
        }
    }

    /// SPEC §7.1.1's parts over the default fields `order`: a word's ([`compile_word`]); a phrase's as a word when it
    /// is at most one token in every default field, else per field ([`quoted`]), none without a token; `title:` a
    /// `term` of its one `whitespace` token, `tag:` a `term` of the value as written (a `keyword` field).
    fn parts(&self, order: &[usize; 2], params: &Params) -> Vec<RefQuery> {
        match self {
            Self::Word(w) => compile_word(w, order, params),
            Self::Phrase(p) if order.iter().all(|&f| analyze(f, p).len() <= 1) => {
                compile_word(p, order, params)
            }
            Self::Phrase(p) => quoted(p, order, params).into_iter().collect(),
            Self::Field(field, value) => {
                let (term, weight) = if *field == TAG {
                    (value.clone(), 1.0)
                } else {
                    let tokens = analyze(*field, value);
                    assert_eq!(tokens.len(), 1, "`title:` of one token: {value:?}");
                    (tokens[0].0.clone(), params[*field].0)
                };
                vec![RefQuery::Word(vec![Clause {
                    field: *field,
                    term,
                    weight,
                }])]
            }
        }
    }

    /// Whether it is a stopword clause (SPEC §7.1.1): a word or phrase `body`'s `stop` filter leaves no token of. A
    /// `field:` clause never is.
    fn stopword(&self) -> bool {
        match self {
            Self::Word(w) | Self::Phrase(w) => stopword(w),
            Self::Field(..) => false,
        }
    }
}

/// What user text holds between its clauses that compiles to nothing (SPEC §7.1.1): an `OR` that joins no two
/// operands (at the start or end, or beside an excluded clause), `""` and `-""` (no token).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Decoy {
    Or,
    Empty,
    ExcludedEmpty,
}

impl Decoy {
    fn written(self) -> &'static str {
        match self {
            Self::Or => "OR",
            Self::Empty => "\"\"",
            Self::ExcludedEmpty => "-\"\"",
        }
    }
}

/// A clause of user text as SPEC §7.1.1 reads it: one piece, excluded or not, or an OR group of two or more operands
/// (`a OR b`), never excluded.
#[derive(Debug, Clone)]
struct TextClause {
    /// One for a clause outside any group; a group's operands in text order, some of which may have no token.
    operands: Vec<Piece>,
    excluded: bool,
    /// Of a group, per operand after the first: whether two `OR`s join it to the one before (`a OR OR b`, one
    /// operator).
    doubled: Vec<bool>,
    /// What is written before it and compiles to nothing.
    before: Vec<Decoy>,
}

/// `parts` required together: the part itself when there is one, else a `bool` requiring them (SPEC §7.1.1: an
/// operand of several parts is one `should` clause).
fn all_of(mut parts: Vec<RefQuery>) -> RefQuery {
    if parts.len() == 1 {
        return parts.remove(0);
    }
    RefQuery::Bool {
        must: parts,
        should: Vec::new(),
        must_not: Vec::new(),
        filter: Vec::new(),
        minimum_should_match: 0,
    }
}

impl TextClause {
    /// A word clause outside any group.
    fn word(word: String, excluded: bool) -> Self {
        Self {
            operands: vec![Piece::Word(word)],
            excluded,
            doubled: Vec::new(),
            before: Vec::new(),
        }
    }

    /// Whether it is written as an OR group, also one with one operand left.
    fn group(&self) -> bool {
        self.operands.len() > 1
    }

    /// Its operands that compile to a part, each with its index among the operands (SPEC §7.1.1: one without a token
    /// is left out of its group).
    fn kept(&self) -> Vec<(usize, &Piece)> {
        self.operands
            .iter()
            .enumerate()
            .filter(|(_, p)| p.has_token())
            .collect()
    }

    /// Its text, its operands written as `with` gives them (each as written when it gives none): `-` before an
    /// excluded clause, a group's operands joined by its `OR`s.
    fn written_with(&self, with: &dyn Fn(usize) -> Option<String>) -> String {
        let mut out = if self.excluded {
            "-".to_owned()
        } else {
            String::new()
        };
        for (i, piece) in self.operands.iter().enumerate() {
            if i > 0 {
                out.push_str(if self.doubled[i - 1] {
                    " OR OR "
                } else {
                    " OR "
                });
            }
            out.push_str(&with(i).unwrap_or_else(|| piece.written()));
        }
        out
    }

    fn source(&self) -> String {
        self.written_with(&|_| None)
    }

    /// SPEC §7.1.1's parts: a piece's; of a group of two or more operands left, one `bool { should: [operands],
    /// minimum_should_match: 1 }`, each operand's parts as one `should` clause in text order; of a group of one left,
    /// that operand's.
    fn parts(&self, order: &[usize; 2], params: &Params) -> Vec<RefQuery> {
        if !self.group() {
            return self.operands[0].parts(order, params);
        }
        let mut kept: Vec<Vec<RefQuery>> = self
            .kept()
            .into_iter()
            .map(|(_, p)| p.parts(order, params))
            .collect();
        if kept.len() <= 1 {
            return kept.pop().unwrap_or_default();
        }
        vec![RefQuery::Bool {
            must: Vec::new(),
            should: kept.into_iter().map(all_of).collect(),
            must_not: Vec::new(),
            filter: Vec::new(),
            minimum_should_match: 1,
        }]
    }

    /// Its form (SPEC §7.1.1): a group of two or more operands left is [`ClauseKind::Or`], one of one left that
    /// operand's form.
    fn kind(&self) -> ClauseKind {
        match self.kept().as_slice() {
            [(_, piece)] => piece.kind(),
            _ if self.group() => ClauseKind::Or,
            _ => self.operands[0].kind(),
        }
    }

    /// Whether it is a stopword clause (SPEC §7.1.1): a group when each operand left is one.
    fn stopword(&self) -> bool {
        self.kept().iter().all(|(_, p)| p.stopword())
    }

    /// The word it is when it joins a synonym run (SPEC §6.3.2): a required word outside any group.
    fn run_word(&self) -> Option<&str> {
        match self.operands.as_slice() {
            [Piece::Word(w)] if !self.excluded => Some(w),
            _ => None,
        }
    }

    /// Whether a clause that compiles to nothing is written right before it: it ends a synonym run (SPEC §6.3.2: any
    /// clause other than a required word does), where a stray `OR` is no clause.
    fn ends_run_before(&self) -> bool {
        self.before.iter().any(|d| *d != Decoy::Or)
    }
}

/// A clause's bytes in the text written, and those of its operands left when it is an OR group ([`Text::written`]).
type Spans = (Range<usize>, Vec<Range<usize>>);

/// User text over the default fields `title` and `body` (SPEC §7.1.1): words, some excluded (`-`), and, written by an
/// [`OrPlan`], OR groups, phrases, `field:` clauses and text that compiles to nothing; and an optional request filter.
#[derive(Debug, Clone)]
struct Text {
    clauses: Vec<TextClause>,
    /// Written after the last clause.
    after: Vec<Decoy>,
    filter: Option<Filter>,
}

impl Text {
    /// Words, each excluded or not.
    fn plain(words: impl IntoIterator<Item = (String, bool)>, filter: Option<Filter>) -> Self {
        Self {
            clauses: words
                .into_iter()
                .map(|(w, excluded)| TextClause::word(w, excluded))
                .collect(),
            after: Vec::new(),
            filter,
        }
    }

    /// Each clause as written.
    fn sources(&self) -> Vec<String> {
        self.clauses.iter().map(TextClause::source).collect()
    }

    /// The text as written, one space apart, and each clause's bytes in it with those of its operands left when it is
    /// a group (SPEC §7.1.1: a group's from its first operand's first character to its last operand's last).
    fn written(&self) -> (String, Vec<Spans>) {
        let mut out = String::new();
        let put = |out: &mut String, s: &str| {
            if !out.is_empty() {
                out.push(' ');
            }
            let start = out.len();
            out.push_str(s);
            start..out.len()
        };
        let mut spans = Vec::new();
        for c in &self.clauses {
            for d in &c.before {
                put(&mut out, d.written());
            }
            if !c.group() {
                spans.push((put(&mut out, &c.source()), Vec::new()));
                continue;
            }
            let mut operands = Vec::new();
            for (i, piece) in c.operands.iter().enumerate() {
                if i > 0 {
                    put(&mut out, "OR");
                    if c.doubled[i - 1] {
                        put(&mut out, "OR");
                    }
                }
                let span = put(&mut out, &piece.written());
                if piece.has_token() {
                    operands.push(span);
                }
            }
            let start = out.len() - c.source().len();
            spans.push((start..out.len(), operands));
        }
        for d in &self.after {
            put(&mut out, d.written());
        }
        (out, spans)
    }

    fn render(&self) -> String {
        self.written().0
    }

    /// The clauses' text one space apart (SPEC §7.1.1, §7.6 `effective` at L0): what compiles to nothing is not in it.
    fn effective(&self) -> String {
        self.sources().join(" ")
    }

    /// Whether some clause is written as an OR group.
    fn has_group(&self) -> bool {
        self.clauses.iter().any(TextClause::group)
    }

    /// Each clause's parts ([`TextClause::parts`]): the entries of the root's `must`, or `must_not` when it is
    /// excluded.
    fn parts(&self, params: &Params, fields: &[FieldId; 4]) -> Vec<Vec<RefQuery>> {
        let order = default_fields(fields);
        self.clauses
            .iter()
            .map(|c| c.parts(&order, params))
            .collect()
    }

    /// Whether the query is one required part and nothing beside it, so that part is the query (SPEC §7.1.1).
    fn single(&self, params: &Params, fields: &[FieldId; 4]) -> bool {
        let parts = self.parts(params, fields);
        self.filter.is_none()
            && self.clauses.iter().all(|c| !c.excluded)
            && parts.iter().map(Vec::len).sum::<usize>() == 1
    }

    /// SPEC §7.1.1 for this text: each clause's parts ([`TextClause::parts`], an OR group's one `bool` of `should`
    /// clauses with `minimum_should_match` 1) required; the excluded ones the root's `must_not`; one required part
    /// alone is the query, unless a filter joins it.
    fn root(&self, params: &Params, fields: &[FieldId; 4]) -> RefQuery {
        let parts = self.parts(params, fields);
        let mut must: Vec<RefQuery> = Vec::new();
        let mut must_not: Vec<RefQuery> = Vec::new();
        for (c, parts) in self.clauses.iter().zip(parts) {
            if c.excluded {
                must_not.extend(parts);
            } else {
                must.extend(parts);
            }
        }
        let filter: Vec<Filter> = self.filter.iter().cloned().collect();
        if must.len() == 1 && must_not.is_empty() && filter.is_empty() {
            return must.remove(0);
        }
        RefQuery::Bool {
            must,
            should: Vec::new(),
            must_not,
            filter,
            minimum_should_match: 0,
        }
    }

    /// Leaves out every stray `OR` that would join two operands (SPEC §7.1.1: an `OR` joins the clauses beside it,
    /// past other `OR`s, when neither is excluded), so each one left joins nothing: at the start or the end, or beside
    /// an excluded clause (`-""` too). `""` is a clause that is not excluded.
    fn strip_joining_ors(&mut self) {
        /// A clause of the text as written (excluded or not), or an `OR`: a group's own, or a stray one at its slot
        /// (a clause's index, the clauses' count for the text's end) and its index there.
        enum Raw {
            Clause(bool),
            Or(Option<(usize, usize)>),
        }
        /// Whether the nearest clause of `items`, past `OR`s, is excluded; `None` without one.
        fn beside<'r>(mut items: impl Iterator<Item = &'r Raw>) -> Option<bool> {
            items.find_map(|r| match r {
                Raw::Clause(excluded) => Some(*excluded),
                Raw::Or(_) => None,
            })
        }
        let mut raw = Vec::new();
        let decoys = |raw: &mut Vec<Raw>, slot: usize, list: &[Decoy]| {
            for (i, d) in list.iter().enumerate() {
                raw.push(match d {
                    Decoy::Or => Raw::Or(Some((slot, i))),
                    Decoy::Empty => Raw::Clause(false),
                    Decoy::ExcludedEmpty => Raw::Clause(true),
                });
            }
        };
        for (slot, c) in self.clauses.iter().enumerate() {
            decoys(&mut raw, slot, &c.before);
            for i in 0..c.operands.len() {
                if i > 0 {
                    raw.push(Raw::Or(None));
                }
                raw.push(Raw::Clause(c.excluded));
            }
        }
        decoys(&mut raw, self.clauses.len(), &self.after);
        let mut joining = Vec::new();
        for (p, r) in raw.iter().enumerate() {
            if let Raw::Or(Some(at)) = r
                && beside(raw[..p].iter().rev()) == Some(false)
                && beside(raw[p + 1..].iter()) == Some(false)
            {
                joining.push(*at);
            }
        }
        for &(slot, i) in joining.iter().rev() {
            let list = match self.clauses.get_mut(slot) {
                Some(c) => &mut c.before,
                None => &mut self.after,
            };
            list.remove(i);
        }
    }
}

/// How [`text_with`] writes OR into a text (ROADMAP 10.1.70), drawn beside the words: per clause (by index, cycled),
/// whether an OR group of up to 2 to 4 operands starts there and its form; per operand whether its `OR` is doubled;
/// decoys between clauses (a stray `OR`, `OR OR`, `""`, `-""`, each `OR` kept only where it joins nothing); decoy
/// clauses (`or`, `Or` and `"OR"`, which are text, and `-—`, an excluded clause with no `body` token); and at times a
/// group of one operand left (`x OR ""`).
#[derive(Debug, Clone)]
struct OrPlan {
    starts: Vec<(bool, usize)>,
    /// 0 to 5 a word, 6 a one-word phrase, 7 a two-word phrase, 8 `title:`, 9 `tag:`.
    forms: Vec<u8>,
    doubled: Vec<bool>,
    decoys: Vec<(prop::sample::Index, u8)>,
    words: Vec<(prop::sample::Index, u8)>,
    /// A group of one operand left, its `""` first or last.
    lone: Option<bool>,
}

fn or_plan() -> impl Strategy<Value = OrPlan> {
    (
        prop::collection::vec((prop::bool::weighted(0.5), 2..5_usize), 8),
        prop::collection::vec(0..10_u8, 8),
        prop::collection::vec(prop::bool::weighted(0.2), 8),
        prop::collection::vec((any::<prop::sample::Index>(), 0..4_u8), 0..4),
        prop::collection::vec((any::<prop::sample::Index>(), 0..4_u8), 0..3),
        prop::option::weighted(0.2, any::<bool>()),
    )
        .prop_map(|(starts, forms, doubled, decoys, words, lone)| OrPlan {
            starts,
            forms,
            doubled,
            decoys,
            words,
            lone,
        })
}

impl OrPlan {
    /// `words` (each excluded or not) written by this plan.
    fn apply(&self, words: Vec<(String, bool)>, filter: Option<Filter>) -> Text {
        let n = self.forms.len();
        let mut pieces: Vec<(Piece, bool)> = words
            .into_iter()
            .enumerate()
            .map(|(i, (w, excluded))| {
                if excluded {
                    return (Piece::Word(w), true);
                }
                let piece = match self.forms[i % n] {
                    6 => Piece::Phrase(w),
                    7 => Piece::Phrase(format!("{w} {}", VOCAB[(3 * i + 1) % VOCAB.len()])),
                    8 => Piece::Field(TITLE, w),
                    9 => Piece::Field(TAG, TAGS[i % TAGS.len()].to_owned()),
                    _ => Piece::Word(w),
                };
                (piece, false)
            })
            .collect();
        for (at, kind) in &self.words {
            let decoy = match kind {
                0 => (Piece::Word("or".to_owned()), false),
                1 => (Piece::Word("Or".to_owned()), false),
                2 => (Piece::Phrase("OR".to_owned()), false),
                _ => (Piece::Word("—".to_owned()), true),
            };
            pieces.insert(at.index(pieces.len() + 1), decoy);
        }
        let mut clauses: Vec<TextClause> = Vec::new();
        let mut i = 0;
        while i < pieces.len() {
            let (starts, most) = self.starts[i % n];
            let end = if starts && !pieces[i].1 {
                i + pieces[i..].iter().take(most).take_while(|p| !p.1).count()
            } else {
                i + 1
            };
            let operands: Vec<Piece> = pieces[i..end].iter().map(|p| p.0.clone()).collect();
            let doubled = (1..operands.len())
                .map(|o| self.doubled[(i + o) % n])
                .collect();
            clauses.push(TextClause {
                operands,
                excluded: pieces[i].1,
                doubled,
                before: Vec::new(),
            });
            i = end;
        }
        if let Some(first) = self.lone
            && let Some(c) = clauses.iter_mut().find(|c| !c.excluded && !c.group())
        {
            let empty = Piece::Phrase(String::new());
            if first {
                c.operands.insert(0, empty);
            } else {
                c.operands.push(empty);
            }
            c.doubled.push(false);
        }
        let mut after = Vec::new();
        for (at, kind) in &self.decoys {
            let slot = at.index(clauses.len() + 1);
            let list = match clauses.get_mut(slot) {
                Some(c) => &mut c.before,
                None => &mut after,
            };
            match kind {
                0 => list.push(Decoy::Or),
                1 => list.extend([Decoy::Or, Decoy::Or]),
                2 => list.push(Decoy::Empty),
                _ => list.push(Decoy::ExcludedEmpty),
            }
        }
        let mut text = Text {
            clauses,
            after,
            filter,
        };
        text.strip_joining_ors();
        text
    }
}

/// `words` with one of [`STOPWORDS`] put in at times (ROADMAP 8.1.25): chosen from the words themselves, not drawn,
/// so the generators draw what they drew before stopwords and every other case stays as it was. About one in `every`,
/// none for 0; `inside` keeps it between two words, so a synonym term's gap is inside it and a text drawn from the term
/// lines up with it.
fn with_stopword(mut words: Vec<String>, every: u64, inside: bool) -> Vec<String> {
    if every == 0 {
        return words;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in words.iter().flat_map(|w| w.bytes().chain(*b" ")) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let slots = if inside {
        words.len().saturating_sub(1)
    } else {
        words.len() + 1
    };
    if !h.is_multiple_of(every) || slots == 0 {
        return words;
    }
    let stopword = STOPWORDS[usize::try_from((h >> 8) % 3).unwrap()];
    let at =
        usize::try_from((h >> 16) % u64::try_from(slots).unwrap()).unwrap() + usize::from(inside);
    words.insert(at, stopword.to_owned());
    words
}

/// User text drawn from the synonym terms (`pool`, each split into its words, or at times at its `-` too, so the words
/// of a term `body` splits are clauses of their own) and from [`text_word`], so runs of one and several words are
/// common: at most 6 words (a term past the sixth is cut short, on purpose: a partial run), each excluded at times
/// (which ends a run, SPEC §6.3.2).
/// With a stopword in about one text in `stopwords` ([`with_stopword`]; none for 0). About one text in three is written
/// by an [`OrPlan`] (ROADMAP 10.1.70): OR groups, phrases, `field:` clauses and OR decoys among its words.
fn text_with(
    fields: [FieldId; 4],
    pool: Vec<String>,
    stopwords: u64,
) -> impl Strategy<Value = Text> {
    let split = |t: String, at: fn(char) -> bool| {
        t.split(at)
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    // Another writing of a term, which `body` analyzes as the term and `title` may not: lowercase, capitals, its
    // words split at `-` too, or joined by `-`; or the term with `w` joined to its last word or before its first, so
    // in `body` the term ends or starts inside a word, and must not hide a shorter term that ends or starts with one.
    let other = move |t: String, how: u8, w: String| {
        let mut words = split(t.clone(), char::is_whitespace);
        match how {
            0 => split(t.to_lowercase(), char::is_whitespace),
            1 => split(cased(&t, true), char::is_whitespace),
            2 => split(t, |c| c.is_whitespace() || c == '-'),
            3 => vec![words.join("-")],
            4 => {
                if let Some(last) = words.last_mut() {
                    *last = format!("{last}-{w}");
                }
                words
            }
            _ => {
                if let Some(first) = words.first_mut() {
                    *first = format!("{w}-{first}");
                }
                words
            }
        }
    };
    let chunk = prop_oneof![
        4 => prop::sample::select(pool.clone()).prop_map(move |t| split(t, char::is_whitespace)),
        2 => (prop::sample::select(pool), 0..6_u8, word()).prop_map(move |(t, how, w)| other(t, how, w)),
        3 => text_word().prop_map(|w| vec![w]),
    ];
    (
        prop::collection::vec(chunk, 1..4),
        prop::collection::vec(prop::bool::weighted(0.2), 6),
        prop::option::weighted(0.3, filter(fields)),
        prop::option::weighted(0.35, or_plan()),
    )
        .prop_map(move |(chunks, excluded, filter, plan)| {
            let words: Vec<(String, bool)> =
                with_stopword(chunks.into_iter().flatten().collect(), stopwords, false)
                    .into_iter()
                    .zip(excluded)
                    .collect();
            match plan {
                Some(plan) => plan.apply(words, filter),
                None => Text::plain(words, filter),
            }
        })
}

/// A collection's synonym groups (SPEC §6.2.1) and the terms they hold, which user text draws from: groups of 2 to
/// 4 terms picked from a few terms of 1 to 3 words, so a term is often in several groups and a longer term often
/// starts with a shorter one; at times two spaces between words (equal after analysis to one, so a group may shrink
/// to one term); and at times a word with more alternatives than the 50 a match reports (ROADMAP 8.1.18). The terms'
/// words come from [`text_word`], so they have capitals and `-` at times, and the pool also holds other writings of
/// some of its terms, with capitals or with `-` for spaces, which `body` analyzes alike and `title` does not, so a
/// group may shrink to one term in `body` alone, and a field may match where the other does not (ROADMAP 8.1.24).
/// Every case has one writing of each shape (ROADMAP 8.1.27), and also returns the term each shape is for, so text
/// written as it meets the shape whatever the seed draws.
fn synonyms() -> impl Strategy<Value = (Vec<String>, Vec<Vec<String>>, Vec<String>)> {
    synonyms_with(0)
}

/// [`synonyms`], with a stopword inside about one term of several words in `stopwords` ([`with_stopword`]; none for
/// 0).
fn synonyms_with(
    stopwords: u64,
) -> impl Strategy<Value = (Vec<String>, Vec<Vec<String>>, Vec<String>)> {
    let term = (
        prop_oneof![3 => 1..2_usize, 2 => 2..4_usize],
        prop::collection::vec(text_word(), 3),
        prop::bool::weighted(0.1),
    )
        .prop_map(|(n, words, wide)| words[..n].join(if wide { "  " } else { " " }));
    let pairs: Vec<String> = VOCAB
        .iter()
        .flat_map(|a| VOCAB.iter().map(move |b| format!("{a} {b}")))
        .collect();
    let many = (word(), prop::sample::subsequence(pairs, 52..64));
    (
        prop::collection::vec(term, 2..7),
        prop::collection::vec(
            prop::collection::vec(any::<prop::sample::Index>(), 2..5),
            0..5,
        ),
        prop::option::weighted(0.25, many),
        // One writing of each kind that builds a shape (1 to 5, ROADMAP 8.1.27), then up to 3 more of any kind.
        (
            prop::collection::vec(
                (prop::array::uniform3(any::<prop::sample::Index>()), 0..3_u8),
                5,
            ),
            prop::collection::vec(
                (
                    prop::array::uniform3(any::<prop::sample::Index>()),
                    0..3_u8,
                    0..6_u8,
                ),
                0..4,
            ),
        )
            .prop_map(|(built, more)| {
                let built = built
                    .into_iter()
                    .zip(1..=5_u8)
                    .map(|((t, how), kind)| (t, how, kind));
                built.chain(more).collect::<Vec<_>>()
            }),
    )
        .prop_map(move |(mut pool, picks, many, writings)| {
            // A stopword inside some terms of several words (ROADMAP 8.1.25), which `body` reads as a gap.
            for t in &mut pool {
                let words: Vec<String> = t.split(' ').map(str::to_owned).collect();
                *t = with_stopword(words, stopwords, true).join(" ");
            }
            // Other writings of some terms (ROADMAP 8.1.24), each alone or in two groups with other terms `x` and
            // `y`: the writing with `x`, then the term (or its first word) with `y` (`x` again at times). For text
            // written as the term, `body` (the first default field) reads both groups and `title` the second only,
            // so `body` reports `x` beside the shared `y`, compiles `x` again when `y` is `x` (a duplicate over the
            // fields), or matches the longer term over clauses `title` matches part of (an overlap). Kind 4 also puts
            // the writing and the term in one group before those, a term of its own in `title` and one term in `body`
            // (which never matches it), so `title` reports a place before `body`'s: a union of both fields with the
            // later field's term first. Kind 5 puts them in that one group alone: a run `title` alone matches.
            let mut groups: Vec<Vec<String>> = Vec::new();
            // The term each writing's shape is for, in writing order (ROADMAP 8.1.27): user text written as it meets the shape.
            let mut shaped: Vec<String> = Vec::new();
            for ([t, x, y], how, kind) in writings {
                let (mut t, x, y) = (
                    t.get(&pool).clone(),
                    x.get(&pool).clone(),
                    y.get(&pool).clone(),
                );
                // For an overlap, a term of two words or more, whose first word is the second group's term.
                if kind == 3 && !t.contains(char::is_whitespace) {
                    t = format!("{t} {y}");
                }
                // For a run `title` alone matches, a term of no other group (ROADMAP 8.1.27): its words and `y`'s first, joined by
                // `-`, one clause no other group's match in `body` covers whole, so no `body` match overlaps it.
                if kind == 5 {
                    let words = t.split_whitespace().chain(y.split_whitespace().take(1));
                    t = words.collect::<Vec<_>>().join("-");
                }
                let Some(other) = (0..3).map(|k| writing(&t, (how + k) % 3)).find(|o| *o != t)
                else {
                    continue;
                };
                for term in [&t, &other] {
                    if !pool.contains(term) {
                        pool.push(term.clone());
                    }
                }
                let first = t.split_whitespace().next().unwrap_or_default().to_owned();
                if (1..=5).contains(&kind) {
                    shaped.push(t.clone());
                }
                let pair = match kind {
                    1 => Some((t, y)),
                    2 => Some((t, x.clone())),
                    3 => Some((first, y)),
                    4 => {
                        groups.push(vec![t.clone(), other.clone()]);
                        Some((t, y))
                    }
                    5 => {
                        groups.push(vec![t.clone(), other.clone()]);
                        None
                    }
                    _ => None,
                };
                if let Some((term, with)) = pair {
                    for group in [[other.clone(), x.clone()], [term, with]] {
                        if group[0] != group[1] {
                            groups.push(group.to_vec());
                        }
                    }
                }
            }
            for pick in picks {
                let mut group: Vec<String> = Vec::new();
                for i in pick {
                    let t = i.get(&pool);
                    if !group.contains(t) {
                        group.push(t.clone());
                    }
                }
                if group.len() >= 2 {
                    groups.push(group);
                }
            }
            if let Some((w, pairs)) = many {
                groups.push(std::iter::once(w.clone()).chain(pairs).collect());
                pool.push(w);
            }
            (pool, groups, shaped)
        })
}

/// `term` as user text: its words, none excluded, no filter.
fn words_of(term: &str) -> Text {
    Text::plain(term.split_whitespace().map(|w| (w.to_owned(), false)), None)
}

/// User text written as the terms the synonym groups were shaped for ([`synonyms`], ROADMAP 8.1.27): one term, or two in
/// a row (two runs, or one over both), so each shape meets text on every seed, not only where [`text_with`] happens to
/// draw its term. `None` when no writing built a shape.
fn shaped_text(shaped: Vec<String>) -> impl Strategy<Value = Option<Text>> {
    let words = |t: &String| {
        t.split_whitespace()
            .map(|w| (w.to_owned(), false))
            .collect::<Vec<_>>()
    };
    let n = shaped.len();
    (0..n.max(1), prop::option::of(0..n.max(1))).prop_map(move |(a, b)| {
        let first = shaped.get(a)?;
        let mut clauses = words(first);
        if let Some(second) = b.and_then(|b| shaped.get(b)) {
            clauses.extend(words(second));
        }
        Some(Text::plain(clauses, None))
    })
}

fn case() -> impl Strategy<Value = Case> {
    case_with(0)
}

/// [`case`], its user text and synonym terms holding stopwords as [`text_with`] and [`synonyms_with`] put them in.
fn case_with(stopwords: u64) -> impl Strategy<Value = Case> {
    let fields = ids(&schema(&[(1.0, 1.2, 0.75); 2], &[]));
    (params(), synonyms_with(stopwords)).prop_flat_map(move |(p, (pool, synonyms, shaped))| {
        (
            Just(p),
            Just(synonyms),
            prop::collection::vec(op(), 1..20),
            prop::collection::vec(
                (
                    query(p, fields),
                    prop::option::weighted(0.5, (filter(fields), any::<bool>())),
                ),
                1..4,
            ),
            (
                prop::collection::vec(text_with(fields, pool, stopwords), 1..4),
                shaped_text(shaped.clone()),
            )
                .prop_map(move |(random, shaped_text)| Texts {
                    random,
                    shaped: shaped_text,
                    shapes: shaped.iter().map(|t| words_of(t)).collect(),
                }),
            // The default, which the steps' 50-term expansions reach late in a cascade, or a limit that cuts them
            // and skips steps sooner (ROADMAP 8.1.19).
            prop_oneof![2 => Just(QueryLimits::default().max_expansions), 1 => 1..12_usize, 1 => 40..240_usize],
            // The default, or a limit that cuts L1's alternatives, or skips L1 and the steps that exclude it
            // (ROADMAP 8.1.18).
            prop_oneof![3 => Just(QueryLimits::default().max_terms), 1 => 8..60_usize, 1 => 60..300_usize],
            // Compiled at the case's `max_terms` most of the time, so the compilation's bound cuts runs (ROADMAP 8.1.24).
            prop::bool::weighted(0.7),
            1..6_usize,
            rank(),
        )
            .prop_map(
                |(
                    params,
                    synonyms,
                    ops,
                    queries,
                    texts,
                    max_expansions,
                    max_terms,
                    compile_at_limit,
                    k,
                    rank,
                )| Case {
                    params,
                    synonyms,
                    ops,
                    queries,
                    texts,
                    max_expansions,
                    max_terms,
                    compile_at_limit,
                    k,
                    rank,
                },
            )
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The model

/// What the collection holds, as the reference sees it: every segment's documents (deleted ones too, which the
/// statistics count), the memtable's operations since the last commit, and when each id was last written.
#[derive(Default)]
struct Model {
    /// Per segment in manifest order: each document's id, values, and whether it is the live copy of its id.
    segments: Vec<Vec<(String, Values, bool)>>,
    /// Per id, its last put (`Some`) or delete (`None`) since the last commit.
    memtable: BTreeMap<String, Option<Values>>,
    /// Per id, the count of writes when it was last written: of two live documents, the one written later is the more
    /// recent. That is L5's recency (SPEC §7.6: the memtable first, then the segments from the last to the first, each
    /// by docid descending) as long as no merge moves a document, as here ([`database`]): docids are in insertion order
    /// (SPEC §5.4), a flush keeps it (§8.3), and segments are listed in commit order.
    written: BTreeMap<String, u64>,
}

impl Model {
    fn write(&mut self, id: &str, values: Option<Values>) {
        self.memtable.insert(id.to_owned(), values);
        let count = self.written.values().max().map_or(0, |last| last + 1);
        self.written.insert(id.to_owned(), count);
    }

    /// A commit: the memtable's puts become a segment, every older copy of an id it names is deleted, and a segment
    /// left with no live document is dropped (SPEC §8.3, §8.5).
    fn commit(&mut self) {
        let memtable = std::mem::take(&mut self.memtable);
        for segment in &mut self.segments {
            for (id, _, live) in segment.iter_mut() {
                if memtable.contains_key(id) {
                    *live = false;
                }
            }
        }
        let flushed: Vec<_> = memtable
            .into_iter()
            .filter_map(|(id, v)| v.map(|v| (id, v, true)))
            .collect();
        if !flushed.is_empty() {
            self.segments.push(flushed);
        }
        self.segments.retain(|s| s.iter().any(|(_, _, live)| *live));
    }

    /// The live documents by id.
    fn live(&self) -> BTreeMap<String, Values> {
        let mut live = BTreeMap::new();
        for segment in &self.segments {
            for (id, v, alive) in segment {
                if *alive && !self.memtable.contains_key(id) {
                    live.insert(id.clone(), v.clone());
                }
            }
        }
        for (id, v) in &self.memtable {
            if let Some(v) = v {
                live.insert(id.clone(), v.clone());
            }
        }
        live
    }

    /// What the statistics count (SPEC §7.2).
    fn corpus(&self, params: &Params) -> Corpus {
        let mut counted: Vec<Doc> = self
            .segments
            .iter()
            .flatten()
            .map(|(_, v, _)| v.doc.clone())
            .collect();
        counted.extend(self.memtable.values().flatten().map(|v| v.doc.clone()));
        let text = |(_, k1, b): (f64, f64, f64)| RefField {
            k1,
            b,
            keyword: false,
            positions: true,
        };
        Corpus {
            fields: vec![
                text(params[0]),
                text(params[1]),
                RefField {
                    k1: 1.2,
                    b: 0.0,
                    keyword: true,
                    positions: false,
                },
            ],
            counted,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The check

fn order(location: Located) -> (usize, u32) {
    match location {
        Located::Segment { index, docid } => (index, docid),
        Located::Memtable(docid) => (usize::MAX, docid),
    }
}

fn bits(hits: &[SearchHit]) -> Vec<(Located, u64, String)> {
    hits.iter()
        .map(|h| (h.location, h.score.to_bits(), h.document.id().to_owned()))
        .collect()
}

/// The segments the engine holds are the model's: the same ids in each, in manifest order.
fn same_segments(c: &CollectionSnapshot, model: &Model) -> Result<(), TestCaseError> {
    let engine: Vec<Vec<String>> = c
        .segments()
        .iter()
        .map(|s| {
            let mut ids: Vec<String> = (0..s.doc_count()).map(|d| s.id_of(d).unwrap()).collect();
            ids.sort();
            ids
        })
        .collect();
    let modelled: Vec<Vec<String>> = model
        .segments
        .iter()
        .map(|s| {
            let mut ids: Vec<String> = s.iter().map(|(id, _, _)| id.clone()).collect();
            ids.sort();
            ids
        })
        .collect();
    prop_assert_eq!(engine, modelled);
    Ok(())
}

/// Every docid of `view`, and one past it, explained in one pass from the last: the same as each alone (ROADMAP
/// 7.7.2).
fn one_pass<V: SearchView>(plan: &SearchPlan, view: &V) -> Result<(), TestCaseError> {
    let docids: Vec<u32> = (0..=view.doc_count()).rev().collect();
    let together = plan.explain_all(view, &docids).unwrap();
    for (&docid, e) in docids.iter().zip(together) {
        prop_assert_eq!(e, plan.explain(view, docid).unwrap(), "docid {}", docid);
    }
    Ok(())
}

/// Checks a Word explanation's fields against the document: frequencies the reference counts, contributions
/// summing to `tf~`; recurses through the tree.
fn check_explanation(
    e: &Explanation,
    doc: &Doc,
    fields: &[FieldId; 4],
) -> Result<(), TestCaseError> {
    match e {
        Explanation::Word(w) => {
            let mut tf = 0.0;
            for f in &w.fields {
                let index = fields.iter().position(|&id| id == f.field).unwrap();
                let counted = doc[index]
                    .iter()
                    .filter(|t| t.as_bytes() == f.term.as_slice())
                    .count();
                prop_assert_eq!(f.tf as usize, counted);
                prop_assert_eq!(
                    f.contribution.to_bits(),
                    (f64::from(f.tf) * f.factor).to_bits()
                );
                prop_assert_eq!(f.length.is_none(), index == TAG);
                tf += f.contribution;
            }
            prop_assert_eq!(w.tf.to_bits(), tf.to_bits());
        }
        Explanation::Phrase(p) => {
            prop_assert!(p.freq >= 1);
            prop_assert_eq!(p.tf.to_bits(), (f64::from(p.freq) * p.factor).to_bits());
        }
        Explanation::Bool { must, should, .. } => {
            for c in must.iter().chain(should) {
                check_explanation(c, doc, fields)?;
            }
        }
        Explanation::Boost { query, .. } | Explanation::Constant { query, .. } => {
            check_explanation(query, doc, fields)?;
        }
        Explanation::All => {}
        other => prop_assert!(false, "unknown explanation {:?}", other),
    }
    Ok(())
}

/// Invariant 7 for a hit a query scored. With a static rank of weight above 0 (`weighted`), `e` is a
/// `with_static_rank` node: its contribution and the value read are the reference's (`rank`), bit for bit, and its
/// score is its query's tree's plus the contribution, saturated (SPEC §7.2, §7.7). Otherwise `e` is the query's tree
/// alone. Returns that tree.
fn check_static_rank(
    e: &Explanation,
    rank: (f64, Option<f64>),
    weighted: bool,
) -> Result<&Explanation, TestCaseError> {
    let Explanation::WithStaticRank {
        score,
        query,
        static_rank,
        value,
    } = e
    else {
        prop_assert!(!weighted, "no static rank node: {:?}", e);
        return Ok(e);
    };
    prop_assert!(weighted, "a static rank node of no static rank: {:?}", e);
    prop_assert_eq!(static_rank.to_bits(), rank.0.to_bits(), "{:?}", e);
    prop_assert_eq!(value.map(f64::to_bits), rank.1.map(f64::to_bits), "{:?}", e);
    prop_assert_eq!(
        score.to_bits(),
        ref_rank::total(query.score(), rank.0).to_bits(),
        "{:?}",
        e
    );
    Ok(query)
}

/// Invariants 1 and 7 for the query's part of an explained hit: `tree`, the query's own tree
/// ([`check_static_rank`]), scores what the reference scores the query alone, within [`EPSILON`] of the query's
/// scale, whatever static rank is added to it. The hit's total cannot say so under a large contribution, whose
/// rounding absorbs an error in the query's score ([`Scored::tolerance`]).
fn check_query_score(tree: &Explanation, want: Scored) -> Result<(), TestCaseError> {
    prop_assert!(
        (tree.score() - want.query).abs() <= want.query_tolerance(),
        "the query's tree scores {} vs reference {} (scale {}): {:?}",
        tree.score(),
        want.query,
        want.scale,
        tree
    );
    Ok(())
}

/// Coverage of the static rank's edges (invariant 7), for an explained hit whose node (`node`: a query hit's
/// `with_static_rank`, or L5's `static_rank`) was just compared with the reference, bit for bit: a document without
/// a value, a contribution saturated at `f64::MAX` (SPEC §7.2), and an `f64` value written as `-0.0`, which is
/// stored and read as `0.0` (SPEC §6.4.1). Those only with a static rank of weight above 0, which is what has such a
/// node or reads a value. With one of weight 0, the hit of a query that was just found to have no `with_static_rank`
/// node ([`check_static_rank`]) is counted as [`WEIGHT_0_QUERY`]; L5's node at weight 0 is counted where its value is
/// compared ([`check_relaxed`]).
fn cover_rank_edges(rank: Option<Rank>, drawn: Option<Drawn>, node: &str) {
    let Some(rank) = rank else {
        return;
    };
    if rank.weight <= 0.0 {
        if node == QUERY_NODE {
            cover(WEIGHT_0_QUERY.to_owned());
        }
        return;
    }
    let (contribution, value) = rank.contribution(drawn);
    if value.is_none() {
        cover(format!("{node} without a value"));
    }
    if contribution == f64::MAX {
        cover(format!("{node} saturated"));
    }
    let negative_zero = drawn.is_some_and(
        |d| matches!(rank.value(d), Value::F64(v) if v == 0.0 && v.is_sign_negative()),
    );
    if negative_zero {
        cover(format!("{node} of -0.0 read as 0.0"));
    }
}

/// What [`cover_rank_edges`] counts a query hit's `with_static_rank` node under.
const QUERY_NODE: &str = "static rank";
/// What [`cover_rank_edges`] counts an L5 hit's `static_rank` node under.
const L5_NODE: &str = "fallback static rank";
/// What [`cover_rank_edges`] counts a query's hit under in a collection whose static rank has weight 0: it has no
/// `with_static_rank` node, and scores its query's score alone (SPEC §7.2, §7.7).
const WEIGHT_0_QUERY: &str = "query hit without a static rank node at weight 0";

/// The static rank's rare edges (invariant 7), as the checks count them: a weight of 0 (one case with a static rank
/// in seven), and a saturated contribution and a `-0.0` (an `f64` field, and one document in twenty-five). A run's
/// random cases may draw none of one, so no assert counts on them there: the tests by hand run each as a fixed case
/// through the same checks and assert its count, on every run ([`a_weight_of_0_is_no_static_rank_by_hand`],
/// [`static_rank_edges_by_hand`], [`static_rank_extremes_by_hand`]).
const RARE_RANK_EDGES: [&str; 7] = [
    "fallback hit by recency at weight 0",
    "fallback value not stated at weight 0",
    WEIGHT_0_QUERY,
    "static rank of -0.0 read as 0.0",
    "static rank saturated",
    "fallback static rank saturated",
    "fallback static rank of -0.0 read as 0.0",
];

/// The static rank's common draws (invariant 7), as the checks count them: a collection without a static rank and
/// with one of each type and `fn`, L5 ordered by recency and by the static rank, an older document above a more
/// recent one, equal static ranks, and a document without a value. Several cases of a run drew each on the seeds
/// measured, but they are draws ([`rank`], [`drawn`]), not built on purpose, so no assert counts on them over the
/// random cases either: the tests by hand assert each over fixed cases, on every run
/// ([`l5_ranks_by_static_rank_then_recency_by_hand`] all but the query node's missing value, which
/// [`static_rank_edges_by_hand`] and [`static_rank_extremes_by_hand`] assert).
const COMMON_RANK_DRAWS: [&str; 13] = [
    "no static rank",
    "static rank on I64",
    "static rank on F64",
    "static rank on Datetime",
    "static rank linear: true",
    "static rank linear: false",
    "fallback hit by recency",
    "fallback hit by static rank",
    "fallback static rank above a more recent document",
    "fallback equal static ranks by recency",
    "fallback equal static ranks above 0 by recency",
    "static rank without a value",
    "fallback static rank without a value",
];

/// The count of each coverage key so far on this thread ([`COVERAGE`]).
fn coverage() -> BTreeMap<String, usize> {
    COVERAGE.with_borrow(Clone::clone)
}

/// Asserts that the checks counted each of `keys` since `before` was read ([`coverage`]): a test by hand's own cases
/// reached it, whatever another test counted on the same thread before.
fn assert_covered_since(before: &BTreeMap<String, usize>, keys: &[&str]) {
    let now = coverage();
    let count = |map: &BTreeMap<String, usize>, key: &str| map.get(key).copied().unwrap_or(0);
    for &key in keys {
        assert!(
            count(&now, key) > count(before, key),
            "no {key} in this test's cases: {now:#?}"
        );
    }
}

/// Invariants 1 to 7 after an operation; `last` after the case's last one, which also searches the texts built from the
/// live documents ([`built_texts`]) and, in a case with a static rank, a query that matches every one of them.
fn check(
    c: &CollectionSnapshot,
    memtable: &MemtableView,
    model: &Model,
    (case, last): (&Case, bool),
) -> Result<(), TestCaseError> {
    same_segments(c, model)?;
    let schema = c.schema();
    let fields = ids(schema);
    let live = model.live();
    let corpus = model.corpus(&case.params);
    let views = c.views(memtable).unwrap();
    let stats = c.search_statistics(memtable);
    let all = live.len().max(1);
    // Invariant 7: the reference's static rank of live document `id`, its contribution and the value read; nothing
    // without a static rank. A weight of 0 adds nothing and has no explanation node (SPEC §7.2, §7.7).
    let static_rank = |id: &str| {
        case.rank
            .map_or((0.0, None), |r| r.contribution(live[id].rank))
    };
    let weighted = case.rank.is_some_and(|r| r.weight > 0.0);
    if let Some(rank) = case.rank {
        cover(format!("static rank on {:?}", rank.kind));
        cover(format!("static rank linear: {}", rank.linear));
    } else {
        cover("no static rank".to_owned());
    }
    // The reference's score of `step` for live document `id`, its filters selecting by the document's values: the
    // query's score plus the static rank's contribution (SPEC §7.2), which is no part of the query's scale
    // ([`Scored::tolerance`]).
    let eval = |step: &RefQuery, id: &str, proximity: bool| {
        let v = &live[id];
        let document = v.document(&fields, id);
        let (contribution, _) = static_rank(id);
        corpus
            .eval_filtered(step, &v.doc, proximity, &|f| selects(f, &document, schema))
            .map(|scored| Scored::of_query(scored, contribution))
    };
    // After the last operation of a case with a static rank, also a query that matches every live document
    // (invariant 7), checked as the case's own are. A document that holds no title or body word is found by no
    // word, so no other query is sure to score it, and L5 would be the one step that compares its static rank. No
    // coverage assert counts on this query: it is here for the comparison, of every live document's
    // `with_static_rank` node in each such case. It is built, not drawn, and comes after the case's own, so the cases
    // of a seed and the turns of their queries stay the same.
    let match_all = (last && case.rank.is_some()).then_some((RefQuery::All, None));
    for (i, (q, filter)) in case.queries.iter().chain(&match_all).enumerate() {
        // A case's filter joins its query at a root of its own (SPEC §7.1): the query beside it as the `must`, or as a
        // `should`, which the filter makes optional (every selected document matches, scoring the query or 0). The
        // reference evaluates that root, filters included (ROADMAP 8.1.15).
        let root = match filter {
            Some((f, should)) => {
                let (must, should) = if *should {
                    (Vec::new(), vec![q.clone()])
                } else {
                    (vec![q.clone()], Vec::new())
                };
                RefQuery::Bool {
                    must,
                    should,
                    must_not: Vec::new(),
                    filter: vec![f.clone()],
                    minimum_should_match: 0,
                }
            }
            None => q.clone(),
        };
        let query = engine_query(&root, &fields);
        query.validate(schema, &QueryLimits::default()).unwrap();
        // Planned over the views' terms, which a `prefix` expands over (SPEC §7.1).
        let plan = SearchPlan::with_terms(&query, schema, &stats, &views)
            .unwrap()
            .with_proximity();

        // Invariant 1: the matches and their scores, with the proximity bonus on (SPEC §7.2; off by default).
        let matches = |proximity: bool| -> BTreeMap<&String, Scored> {
            live.keys()
                .filter_map(|id| eval(&root, id, proximity).map(|s| (id, s)))
                .collect()
        };
        let want = matches(true);
        let request = SearchRequest {
            limit: all,
            explain: true,
            ..SearchRequest::default()
        };
        let full = views
            .search(&plan, &request, Pruning::Exhaustive)
            .unwrap()
            .hits;
        let got: BTreeMap<&str, f64> = full.iter().map(|h| (h.document.id(), h.score)).collect();
        prop_assert_eq!(got.len(), full.len(), "an id twice");
        prop_assert_eq!(
            got.keys().copied().collect::<Vec<_>>(),
            want.keys().map(|s| s.as_str()).collect::<Vec<_>>(),
            "{:?}",
            query
        );
        for (id, scored) in &want {
            let s = got[id.as_str()];
            prop_assert!(
                (s - scored.score).abs() <= scored.tolerance(),
                "{}: {} vs reference {:?} for {:?}",
                id,
                s,
                scored,
                query
            );
        }

        // Invariant 1 without the proximity bonus (SPEC §7.2): the same matches, scored as the reference does
        // without it.
        let off = plan.clone().without_proximity();
        let no_bonus = views
            .search(&off, &request, Pruning::Exhaustive)
            .unwrap()
            .hits;
        let ids: BTreeMap<&str, f64> = no_bonus
            .iter()
            .map(|h| (h.document.id(), h.score))
            .collect();
        prop_assert_eq!(ids.len(), no_bonus.len(), "an id twice without proximity");
        prop_assert_eq!(
            ids.keys().copied().collect::<Vec<_>>(),
            want.keys().map(|s| s.as_str()).collect::<Vec<_>>(),
            "without proximity: {:?}",
            query
        );
        for h in &no_bonus {
            let scored = eval(&root, h.document.id(), false).unwrap();
            prop_assert!(
                (h.score - scored.score).abs() <= scored.tolerance(),
                "{}: {} vs reference {:?} without proximity for {:?}",
                h.document.id(),
                h.score,
                scored,
                query
            );
            // The query's part alone, which a static rank's rounding may hide in the total (invariant 7).
            let e = h.explanation.as_ref().unwrap();
            let tree = check_static_rank(e, static_rank(h.document.id()), weighted)?;
            check_query_score(tree, scored)?;
        }

        // Invariant 2: the order is the reference's: no hit ranks above one the reference scores higher beyond the
        // scores' tolerance (every pair, since a tolerance is not transitive), so a page of `k` is the reference's top
        // `k` up to near-ties.
        let reference: Vec<Scored> = full
            .iter()
            .map(|h| {
                want.iter()
                    .find(|(id, _)| id.as_str() == h.document.id())
                    .map(|(_, s)| *s)
                    .unwrap()
            })
            .collect();
        for (i, above) in reference.iter().enumerate() {
            for (j, below) in reference.iter().enumerate().skip(i + 1) {
                let tolerance = 2.0 * above.tolerance().max(below.tolerance());
                prop_assert!(
                    above.score >= below.score - tolerance,
                    "rank {} ({}, reference {:?}) above rank {} ({}, reference {:?}) for {:?}",
                    i,
                    full[i].document.id(),
                    above,
                    j,
                    full[j].document.id(),
                    below,
                    query
                );
            }
        }
        for pair in full.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            prop_assert!(
                a.score > b.score || (a.score == b.score && order(a.location) < order(b.location)),
                "{:?} before {:?}",
                (a.location, a.score),
                (b.location, b.score)
            );
        }

        // Invariant 4: explanations. The query's tree also scores the reference's query score, the part of
        // invariant 1 that a static rank's rounding may hide in the total (invariant 7).
        for (h, scored) in full.iter().zip(&reference) {
            let e = h.explanation.as_ref().unwrap();
            prop_assert_eq!(e.score().to_bits(), h.score.to_bits());
            let id = h.document.id();
            let tree = check_static_rank(e, static_rank(id), weighted)?;
            check_query_score(tree, *scored)?;
            cover_rank_edges(case.rank, live[id].rank, QUERY_NODE);
            check_explanation(tree, &live[id].doc, &fields)?;
        }
        for segment in views.segments() {
            one_pass(&plan, &segment)?;
        }
        one_pass(&plan, views.memtable())?;

        // Invariant 3: every strategy and thread, pages and cursors.
        for pruning in STRATEGIES {
            // The pool is the test's own: the shared one would run these small cases on the calling thread (SPEC §7.3).
            for threads in [Threads::Current, Threads::Pool(pool())] {
                let exec = Execution::new(pruning).threads(threads);
                let whole = views.search_with(&plan, &request, &exec).unwrap().hits;
                prop_assert_eq!(bits(&whole), bits(&full), "{:?}", pruning);
                let page = SearchRequest {
                    limit: case.k,
                    ..SearchRequest::default()
                };
                let first = views.search_with(&plan, &page, &exec).unwrap().hits;
                prop_assert_eq!(&bits(&first)[..], &bits(&full)[..case.k.min(full.len())]);
                if let Some(last) = first.last() {
                    let next = SearchRequest {
                        search_after: Some(last.cursor()),
                        ..page
                    };
                    let second = views.search_with(&plan, &next, &exec).unwrap().hits;
                    let end = (2 * case.k).min(full.len());
                    prop_assert_eq!(bits(&second), bits(&full[first.len()..end]).clone());
                }
            }
        }

        check_score_then_column(
            &views,
            [(&plan, &full), (&off, &no_bonus)],
            &live,
            (schema, fields[3]),
            (case.k, live.len() + i),
        )?;

        // Invariant 5: relaxed, the reference cascade's steps (ROADMAP 8.1.19).
        let reference = Reference {
            schema,
            corpus: &corpus,
            params: &case.params,
            live: &live,
            eval: &|q, id| eval(q, id, false),
            static_rank: &static_rank,
            rank: case.rank,
            weighted,
            written: &model.written,
            max_expansions: case.max_expansions,
            max_terms: case.max_terms,
            runs: &[],
        };
        check_relaxed(
            &views,
            Engine::Query(&query),
            &reference,
            (&root, None),
            Some(&no_bonus),
            (case, false),
        )?;
    }
    // Invariant 5 for user text: compiled as SPEC §7.1.1 says (checked against the reference's own form), then
    // relaxed, each step's `effective` the reference's.
    let registry = registry();
    let text_compiler = QueryCompiler::new(schema, registry).unwrap();
    let defaults = DefaultFields::all(schema);
    // After the last operation, the texts built on purpose (ROADMAP 8.1.27): searched, then compiled alone (`false`).
    let (built, shapes): (Vec<Text>, &[Text]) = if last {
        let shaped = case.texts.shaped.iter().cloned();
        let shaped_or = case
            .texts
            .shaped
            .iter()
            .flat_map(|s| shaped_or_texts(s, &live));
        (
            shaped
                .chain(shaped_or)
                .chain(built_texts(&live, case.rank.is_some()))
                .collect(),
            &case.texts.shapes,
        )
    } else {
        (Vec::new(), &[])
    };
    let texts = case.texts.random.iter().chain(&built).map(|t| (t, true));
    for (t, (text, searched)) in texts.chain(shapes.iter().map(|t| (t, false))).enumerate() {
        // Compiled at the case's `max_terms` when its query fits it (SPEC §6.3.2: the compilation then bounds the
        // alternatives), else at the defaults.
        let unfiltered = Text {
            filter: None,
            ..text.clone()
        }
        .root(&case.params, &fields);
        let compile_limits = if case.compile_at_limit && terms(&unfiltered) <= case.max_terms {
            QueryLimits {
                max_terms: case.max_terms,
                ..QueryLimits::default()
            }
        } else {
            QueryLimits::default()
        };
        let mut compiled = text_compiler.compile(&text.render(), &defaults, &compile_limits);
        if let Some(f) = &text.filter {
            compiled = compiled.with_soft_filter([f.clone()]);
        }
        let root = text.root(&case.params, &fields);
        prop_assert_eq!(
            compiled.query(),
            &engine_query(&root, &fields),
            "{}",
            text.render()
        );
        check_clauses(&compiled, text)?;
        // The runs and their alternatives, as SPEC §6.3.2 finds them (checked).
        let n = terms(&unfiltered);
        let same_runs = |compiled: &Compiled, runs: &[RefRun]| {
            let found: Vec<(Range<usize>, Vec<Query>, bool)> = compiled
                .synonyms
                .iter()
                .map(|s| (s.clauses.clone(), s.alternatives.clone(), s.cut))
                .collect();
            let want: Vec<(Range<usize>, Vec<Query>, bool)> = runs
                .iter()
                .map(|r| {
                    let alternatives = r.alternatives.iter().map(|a| engine_query(a, &fields));
                    (r.clauses.clone(), alternatives.collect(), r.cut)
                })
                .collect();
            prop_assert_eq!(found, want, "{} over {:?}", text.render(), case.synonyms);
            Ok(())
        };
        let runs_at =
            |max_terms| reference_runs(text, &case.synonyms, &case.params, &fields, (max_terms, n));
        let runs = runs_at(compile_limits.max_terms);
        same_runs(&compiled, &runs)?;
        // The compilation's bound where it binds (ROADMAP 8.1.24): one alternative fewer in all than the runs keep at
        // the defaults, when some run keeps more than one. The shares count the terms reported, so one that compiles
        // away may leave every run uncut even then.
        let at_defaults = runs_at(QueryLimits::default().max_terms);
        let kept: usize = at_defaults.iter().map(|r| r.alternatives.len()).sum();
        let mut bound_compiled: Option<(Compiled, Vec<RefRun>)> = None;
        if kept > at_defaults.len() {
            let max_terms = 2 * n + kept - 1;
            let limits = QueryLimits {
                max_terms,
                ..QueryLimits::default()
            };
            let bound = runs_at(max_terms);
            let mut at_bound = text_compiler.compile(&text.render(), &defaults, &limits);
            // The same query: the bound limits the alternatives, not the text (at least `n` terms fit).
            prop_assert_eq!(at_bound.query(), &engine_query(&unfiltered, &fields));
            same_runs(&at_bound, &bound)?;
            if bound.iter().any(|r| r.cut) {
                cover("synonyms compiled cut".to_owned());
                if let Some(f) = &text.filter {
                    at_bound = at_bound.with_soft_filter([f.clone()]);
                }
                bound_compiled = Some((at_bound, bound));
            }
        }
        for run in &runs {
            if run.cut {
                cover("synonyms compiled cut".to_owned());
            }
            if run.alternatives.len() == reference::synonyms::CAP {
                cover("synonyms at the cap".to_owned());
            }
            if run.clauses.len() > 1 {
                cover("synonyms run of words".to_owned());
            }
            // ROADMAP 10.1.70: a run that ends where an OR group starts, compared with the engine's above.
            if text
                .clauses
                .get(run.clauses.end)
                .is_some_and(TextClause::group)
            {
                cover("or group ends a run".to_owned());
            }
        }
        // ROADMAP 10.1.70, SPEC §6.3.2: a group whose first word operand ends a synonym term that the required words
        // right before it begin, so no run takes the term: the runs compared above hold none over it.
        for (i, c) in text.clauses.iter().enumerate() {
            let Some(Piece::Word(first)) = c.operands.first().filter(|_| c.group()) else {
                continue;
            };
            let splits = case.synonyms.iter().flatten().any(|term| {
                let words: Vec<&str> = term.split_whitespace().collect();
                let n = words.len();
                n >= 2
                    && n <= i + 1
                    && words[n - 1] == first
                    && text.clauses[i + 1 - n..i]
                        .iter()
                        .map(TextClause::run_word)
                        .eq(words[..n - 1].iter().map(|&w| Some(w)))
            });
            if splits {
                cover("or group splits a synonym term".to_owned());
            }
        }
        if !searched {
            continue;
        }
        let reference = Reference {
            schema,
            corpus: &corpus,
            params: &case.params,
            live: &live,
            eval: &|q, id| eval(q, id, false),
            static_rank: &static_rank,
            rank: case.rank,
            weighted,
            written: &model.written,
            max_expansions: case.max_expansions,
            max_terms: case.max_terms,
            runs: &runs,
        };
        check_relaxed(
            &views,
            Engine::Compiled(&compiled),
            &reference,
            (&root, Some(text)),
            None,
            (case, false),
        )?;
        // L4 at the bound where it binds (ROADMAP 8.1.27), every fourth text and operation: a `fuzzy` step that found a hit
        // uncut (at the largest `min_results`, which reaches it most) is searched again at one expansion fewer than it
        // needs beside the steps it excludes, so it is cut and its hits checked (`fuzzy:cut hit`), however rarely the
        // case's own limit falls there. Every earlier step needs no more than the expansions it excludes, so it stays as it
        // was.
        let levels = [
            RelaxLevel::Synonyms,
            RelaxLevel::DropTerms,
            RelaxLevel::Prefix,
            RelaxLevel::Fuzzy,
        ];
        let steps = if (live.len() + t).is_multiple_of(4) {
            reference.cascade(&root, Some(text), &levels, 10_000, true)
        } else {
            Vec::new()
        };
        let found = |s: &&RefStep| s.matches.as_ref().is_some_and(|m| !m.is_empty());
        if let Some(step) = steps.iter().find(|s| s.applied == "fuzzy" && found(s)) {
            let tight = Case {
                max_expansions: step.needs - 1,
                ..case.clone()
            };
            let reference = Reference {
                max_expansions: tight.max_expansions,
                ..reference
            };
            check_relaxed(
                &views,
                Engine::Compiled(&compiled),
                &reference,
                (&root, Some(text)),
                None,
                (&tight, false),
            )?;
        }
        // L1's cut at a `max_terms` within its window (SPEC §7.1.3): from one term below L1's step with one
        // alternative per run beside L0 (skipped) to that step with every alternative the compilation kept (as it is,
        // listed cut when the compilation cut it), a different one at each operation (`t` and the live count), so the
        // cases meet every cut of their runs. A text whose compilation did not cut its runs takes, every other
        // operation, the compilation at its bound instead, and a compilation that cut its runs is searched at the
        // window's top every other time it comes, so the step it keeps whole is met listed cut (ROADMAP 8.1.24: those
        // compilations are rarer than the window is wide). The rest of `turn` walks the window's offsets.
        let mut turn = live.len() + t;
        let (compiled, runs) = match &bound_compiled {
            Some((c, r)) if !runs.iter().any(|r| r.cut) && !turn.is_multiple_of(2) => {
                (c, r.as_slice())
            }
            _ => (&compiled, runs.as_slice()),
        };
        if bound_compiled.is_some() {
            turn /= 2;
        }
        if !runs.is_empty() {
            let excluded = [(RelaxLevel::Exact, root.clone())];
            let at = |counts: &[usize]| {
                terms(&Reference::whole(
                    reference.synonyms_step(&root, text, counts),
                    &excluded,
                ))
            };
            let lens: Vec<usize> = runs.iter().map(|r| r.alternatives.len()).collect();
            let (lo, hi) = (at(&vec![1; runs.len()]), at(&lens));
            let max_terms = if !runs.iter().any(|r| r.cut) {
                lo - 1 + turn % (hi - lo + 2)
            } else if turn.is_multiple_of(2) {
                hi
            } else {
                lo - 1 + (turn / 2) % (hi - lo + 2)
            };
            cover("synonyms window".to_owned());
            let tight = Case {
                max_terms,
                ..case.clone()
            };
            let reference = Reference {
                max_terms,
                runs,
                ..reference
            };
            check_relaxed(
                &views,
                Engine::Compiled(compiled),
                &reference,
                (&root, Some(text)),
                None,
                (&tight, true),
            )?;
        }
    }
    Ok(())
}

/// The clauses `text` compiled to, as SPEC §7.1.1 states them (ROADMAP 8.1.7, 8.2.3, 10.1.70), against the model's own
/// reading of the text it wrote ([`Text::written`]): the text read is the whole text; each clause's span, whether it
/// is excluded, its form, whether it is a stopword, and of an OR group its operands left (each with its span, form and
/// stopword flag; a group of one operand left is that operand's form and still lists it); and `effective`, the
/// clauses' text one space apart, without what compiles to nothing. Covers the OR forms the text holds.
fn check_clauses(compiled: &Compiled, text: &Text) -> Result<(), TestCaseError> {
    type Operands = Vec<(Range<usize>, ClauseKind, bool)>;
    let (written, spans) = text.written();
    prop_assert_eq!(&compiled.text, &written);
    prop_assert_eq!(compiled.effective(), text.effective(), "{}", written);
    let found: Vec<(Range<usize>, bool, ClauseKind, bool, Operands)> = compiled
        .clauses
        .iter()
        .map(|c| {
            let operands = c
                .operands
                .iter()
                .map(|o| (o.span.clone(), o.kind, o.stopword));
            (
                c.span.clone(),
                c.negated,
                c.kind,
                c.stopword,
                operands.collect(),
            )
        })
        .collect();
    let want: Vec<(Range<usize>, bool, ClauseKind, bool, Operands)> = text
        .clauses
        .iter()
        .zip(spans)
        .map(|(c, (span, operand_spans))| {
            let operands = c
                .kept()
                .into_iter()
                .zip(operand_spans)
                .map(|((_, piece), span)| (span, piece.kind(), piece.stopword()));
            (span, c.excluded, c.kind(), c.stopword(), operands.collect())
        })
        .collect();
    prop_assert_eq!(found, want, "{}", written);
    for (k, c) in text.clauses.iter().enumerate() {
        if c.group() {
            cover(match c.kind() {
                ClauseKind::Or => "or group".to_owned(),
                _ => "or group of one operand left".to_owned(),
            });
        }
        if c.doubled.contains(&true) {
            cover("or doubled".to_owned());
        }
        if c.before.contains(&Decoy::Or) && k > 0 {
            // Not at the start, and joining nothing: beside an excluded clause.
            cover("or stray beside an excluded clause".to_owned());
        }
        for piece in &c.operands {
            match piece {
                Piece::Phrase(p) if p == "OR" => cover("or quoted".to_owned()),
                Piece::Word(w) if w == "or" || w == "Or" => cover("or as a word".to_owned()),
                Piece::Phrase(p) if c.group() && !p.is_empty() => {
                    cover("or phrase operand".to_owned());
                }
                Piece::Field(..) if c.group() => cover("or field operand".to_owned()),
                _ => {}
            }
        }
    }
    if text.after.contains(&Decoy::Or)
        || text
            .clauses
            .first()
            .is_some_and(|c| c.before.contains(&Decoy::Or))
    {
        cover("or stray at an end".to_owned());
    }
    Ok(())
}

/// A synonym-shaped text ([`shaped_text`]) beside OR groups (ROADMAP 10.1.70, SPEC §6.3.2), searched after the case's
/// last operation: the shaped words followed by a group of the first title or body word of each live document, which
/// every live document with such a word matches, so L1 finds a hit by the run before the group about as often as
/// without it (`or synonyms hit`); and, of a text of two or more words, its last word made the first operand of a group
/// with such a word, so a run cannot take the term the words spell (`or group splits a synonym term`). The first
/// needs two distinct first words, the second one other than its last word.
fn shaped_or_texts(shaped: &Text, live: &BTreeMap<String, Values>) -> Vec<Text> {
    let mut firsts: Vec<String> = Vec::new();
    for v in live.values() {
        if let Some(w) = [TITLE, BODY].into_iter().find_map(|f| v.doc[f].first())
            && !firsts.contains(w)
        {
            firsts.push(w.clone());
        }
    }
    let group = |operands: Vec<String>| TextClause {
        doubled: vec![false; operands.len().saturating_sub(1)],
        operands: operands.into_iter().map(Piece::Word).collect(),
        excluded: false,
        before: Vec::new(),
    };
    let mut out = Vec::new();
    if firsts.len() >= 2 {
        let mut after = shaped.clone();
        after.clauses.push(group(firsts.clone()));
        out.push(after);
    }
    if let (true, Some(Piece::Word(last))) = (
        shaped.clauses.len() >= 2,
        shaped.clauses.last().and_then(|c| c.operands.first()),
    ) && let Some(other) = firsts.iter().find(|w| *w != last)
    {
        let mut split = shaped.clone();
        let last = last.clone();
        split.clauses.pop();
        split.clauses.push(group(vec![last, other.clone()]));
        out.push(split);
    }
    out
}

/// User text built from the live documents (ROADMAP 8.1.27), so the steps that need a document of one shape meet one
/// whatever the seed, from the first live document that has the words: `<word> <prefix>`, a title or body word as it
/// is and the first 2 characters of another word of the same field (no document holds a 2-character word), which
/// L3's tier step `prefix:last` finds the document by when L2 does not run before it; `<word>-<prefix>` of two body
/// words, one clause that `body` splits in two and `title` keeps whole, a last word the fields split apart that L3
/// completes; and `<typo>-<typo>`, two body words of 4 characters or more with their second character a `q` (in no
/// word), split alike, which only L4 finds the document by, and does not correct (a word of several tokens). Searched
/// after the case's last operation only.
///
/// In a case with a static rank (`ranked`, invariant 7), also a word of the first live document that drew each edge
/// of the rank field ([`Drawn::Edge`]: the extremes, the zeros, a value that saturates) and holds a title or body
/// word, so user text scores a document of that edge whenever the last state holds one with such a word, its edge in
/// the total and in the `with_static_rank` node. An edge whose live documents hold no title or body word gets no
/// text: no word finds them. The match-all query [`check`] runs after the last operation of such a case scores those
/// too, as a programmatic query; without the two, L5, which returns every document, would be the only step sure to
/// meet an edge the random queries miss.
fn built_texts(live: &BTreeMap<String, Values>, ranked: bool) -> Vec<Text> {
    let text = |words: Vec<String>| Text::plain(words.into_iter().map(|w| (w, false)), None);
    let typo = |w: &String| {
        let mut chars: Vec<char> = w.chars().collect();
        chars[1] = 'q';
        chars.into_iter().collect::<String>()
    };
    let mut out = Vec::new();
    let prefixed = live.values().find_map(|v| {
        [TITLE, BODY].into_iter().find_map(|f| {
            let words = &v.doc[f];
            let (a, b) = (words.first()?, words.get(1)?);
            Some(text(vec![a.clone(), b.chars().take(2).collect()]))
        })
    });
    out.extend(prefixed);
    let split_prefix = live.values().find_map(|v| {
        let words = &v.doc[BODY];
        let (a, b) = (words.first()?, words.get(1)?);
        Some(text(vec![format!(
            "{a}-{}",
            b.chars().take(2).collect::<String>()
        )]))
    });
    out.extend(split_prefix);
    let split = live.values().find_map(|v| {
        let long: Vec<&String> = v.doc[BODY]
            .iter()
            .filter(|w| w.chars().count() >= 4)
            .collect();
        let (a, b) = (long.first()?, long.get(1)?);
        Some(text(vec![format!("{}-{}", typo(a), typo(b))]))
    });
    out.extend(split);
    // OR groups (ROADMAP 10.1.70) of a document's words, one of 4 characters or more as a typo L4 alone finds: `<word>
    // OR <typo>`, which L0 finds by the word; `<word> OR <typo> <typo>`, which L2 finds by the group; `<typo> OR
    // <prefix>` with the first 2 characters of a word of the same field, a last operand `prefix:last` completes (L2
    // builds no step for one group); and `<typo> OR <typo>`, which only L4 finds, correcting the operands.
    let grouped = |groups: Vec<Vec<String>>| Text {
        clauses: groups
            .into_iter()
            .map(|words| TextClause {
                doubled: vec![false; words.len().saturating_sub(1)],
                operands: words.into_iter().map(Piece::Word).collect(),
                excluded: false,
                before: Vec::new(),
            })
            .collect(),
        after: Vec::new(),
        filter: None,
    };
    let or_texts = live.values().find_map(|v| {
        [TITLE, BODY].into_iter().find_map(|f| {
            let words = &v.doc[f];
            let long: Vec<&String> = words.iter().filter(|w| w.chars().count() >= 4).collect();
            let (a, c, d) = (words.first()?, long.first()?, long.get(1)?);
            let b = words.iter().find(|w| *w != a)?;
            let prefix: String = b.chars().take(2).collect();
            Some([
                grouped(vec![vec![a.clone(), typo(c)]]),
                grouped(vec![vec![a.clone(), typo(c)], vec![typo(d)]]),
                grouped(vec![vec![typo(c), prefix]]),
                grouped(vec![vec![typo(c), typo(d)]]),
            ])
        })
    });
    out.extend(or_texts.into_iter().flatten());
    // Every OR decoy of SPEC §7.1.1 in one text, so each meets the compiler and the cascade on every seed: `OR OR -— OR
    // cat OR OR "OR" OR title:bee "" or "" OR eqephant -"" OR "cat bee" OR tag:x OR Or OR`, stray `OR`s at both ends
    // and beside excluded clauses, a doubled `OR` inside a group, `"OR"`, `or` and `Or` as text, a phrase and `field:`
    // operands, and a group of one operand left.
    let clause = |operands: Vec<Piece>, doubled: Vec<bool>, before: Vec<Decoy>| TextClause {
        operands,
        excluded: false,
        doubled,
        before,
    };
    let word = |w: &str| Piece::Word(w.to_owned());
    let mut decoys = Text {
        clauses: vec![
            TextClause {
                before: vec![Decoy::Or, Decoy::Or],
                ..TextClause::word("—".to_owned(), true)
            },
            clause(
                vec![
                    word("cat"),
                    Piece::Phrase("OR".to_owned()),
                    Piece::Field(TITLE, "bee".to_owned()),
                ],
                vec![true, false],
                vec![Decoy::Or],
            ),
            clause(vec![word("or")], Vec::new(), vec![Decoy::Empty]),
            clause(
                vec![Piece::Phrase(String::new()), word("eqephant")],
                vec![false],
                Vec::new(),
            ),
            clause(
                vec![
                    Piece::Phrase("cat bee".to_owned()),
                    Piece::Field(TAG, "x".to_owned()),
                    word("Or"),
                ],
                vec![false, false],
                vec![Decoy::ExcludedEmpty, Decoy::Or],
            ),
        ],
        after: vec![Decoy::Or],
        filter: None,
    };
    let before = decoys.render();
    decoys.strip_joining_ors();
    assert_eq!(
        decoys.render(),
        before,
        "every `OR` of the decoys joins nothing"
    );
    out.push(decoys);
    for edge in (0..EDGES).filter(|_| ranked) {
        let word = live
            .values()
            .filter(|v| v.rank == Some(Drawn::Edge(edge)))
            .find_map(|v| [TITLE, BODY].into_iter().find_map(|f| v.doc[f].first()));
        out.extend(word.map(|w| text(vec![w.clone()])));
    }
    out
}

/// Invariant 6: a sort led by the score with a later key on the `n` column (ROADMAP 7.4.11; SPEC §7.4), both orders
/// and `missing` placements, ranks as the reference does: a plan's whole score order (its scores the reference's
/// within the tolerance) re-sorted, among hits tied bit for bit on the score, by the reference's own `n` values, then
/// location. On the calling thread every strategy returns that order, scores bit for bit, and so do pages of `k`
/// walked by cursor, a page boundary falling inside a tie group (the vocabulary and `n` are small, so ties are
/// common). On the pool, where only a page smaller than the matches gives the views a threshold to share, the first
/// page of `k` and the page after its cursor are slices of it.
///
/// Each call runs two sorts, one per plan (with proximity, then the default plan without it), each costing a whole
/// search, a cursor walk and two pages per strategy. `turn` picks which of the four order and `missing` pairs: the
/// plan with proximity takes pair `turn % 4`, the default plan the next one, so as `turn` varies (it is the live
/// count plus the query's index, and the check runs after every operation) each plan meets every pair.
fn check_score_then_column(
    views: &CollectionViews<'_>,
    plans: [(&SearchPlan, &[SearchHit]); 2],
    live: &BTreeMap<String, Values>,
    (schema, n): (&CollectionSchema, FieldId),
    (k, turn): (usize, usize),
) -> Result<(), TestCaseError> {
    const PAIRS: [(Order, Missing); 4] = [
        (Order::Desc, Missing::Last),
        (Order::Asc, Missing::First),
        (Order::Desc, Missing::First),
        (Order::Asc, Missing::Last),
    ];
    let sorts = [PAIRS[turn % 4], PAIRS[(turn + 1) % 4]];
    for ((plan, full), (order, missing)) in plans.into_iter().zip(sorts) {
        let later = SortKey::Field {
            field: n,
            order,
            missing,
        };
        let rank = |h: &SearchHit| -> (bool, i64) {
            let v = live[h.document.id()].n;
            let first = v.is_none() == (missing == Missing::First);
            let v = v.unwrap_or(0);
            (!first, if order == Order::Desc { -v } else { v })
        };
        let mut want: Vec<SearchHit> = full.to_vec();
        // `full` is in score order, ties by location: a stable sort keeps the location order within a tie on `n`.
        want.sort_by(|a, b| {
            (b.score + 0.0)
                .total_cmp(&(a.score + 0.0))
                .then_with(|| rank(a).cmp(&rank(b)))
        });
        let sort = Sort::new([SortKey::score(), later], schema).unwrap();
        let what = (order, missing, plan.proximity());
        for pruning in STRATEGIES {
            let exec = Execution::new(pruning).threads(Threads::Current);
            let whole = SearchRequest {
                sort: sort.clone(),
                limit: full.len().max(1),
                ..SearchRequest::default()
            };
            let got = views.search_with(plan, &whole, &exec).unwrap().hits;
            prop_assert_eq!(bits(&got), bits(&want), "{:?} {:?}", what, pruning);
            for h in &got {
                let key = live[h.document.id()].n.map_or(SortValue::Missing, |v| {
                    SortValue::Key(persia_format::for_codec::i64_to_key(v))
                });
                prop_assert_eq!(&h.sort[1], &key);
            }
            let page = |after: Option<persia_engine::db::Cursor>| SearchRequest {
                sort: sort.clone(),
                limit: k,
                search_after: after,
                ..SearchRequest::default()
            };
            let mut seen: Vec<SearchHit> = Vec::new();
            let mut after = None;
            loop {
                let hits = views.search_with(plan, &page(after), &exec).unwrap().hits;
                let Some(last) = hits.last() else {
                    break;
                };
                after = Some(last.cursor());
                seen.extend(hits);
                prop_assert!(seen.len() <= want.len(), "pages repeat hits");
            }
            prop_assert_eq!(
                bits(&seen),
                bits(&want),
                "pages of {}, {:?} {:?}",
                k,
                what,
                pruning
            );
            // On the pool: a page of `k`, then the page after its last cursor.
            let pool = Execution::new(pruning).threads(Threads::Pool(pool()));
            let first = views.search_with(plan, &page(None), &pool).unwrap().hits;
            prop_assert_eq!(&bits(&first)[..], &bits(&want)[..k.min(want.len())]);
            if let Some(last) = first.last() {
                let second = views
                    .search_with(plan, &page(Some(last.cursor())), &pool)
                    .unwrap()
                    .hits;
                let end = (first.len() + k).min(want.len());
                prop_assert_eq!(
                    bits(&second),
                    bits(&want[first.len()..end]),
                    "pool, {:?} {:?}",
                    what,
                    pruning
                );
            }
        }
    }
    Ok(())
}

fn database(schema: CollectionSchema) -> Database<SimFile> {
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(1),
        registry: registry().clone(),
        // No tier merge or deletion rewrite, so every segment keeps what it was flushed with (the model's); a segment
        // with no live document is still dropped, as the model does. Merges run inside the commit.
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: usize::MAX,
                deleted_percent: 100,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [5; 16], options).unwrap();
    db.create_collection(schema).unwrap();
    db
}

fn run_case(case: &Case) -> Result<(), TestCaseError> {
    let schema = schema_with(&case.params, &case.synonyms, case.rank);
    let rank = case.rank.map(|r| (schema.field(RANK).unwrap().id(), r));
    let fields = ids(&schema);
    let mut db = database(schema);
    let mut model = Model::default();
    for (i, op) in case.ops.iter().enumerate() {
        match op {
            Op::Put(id, v) => {
                let id = format!("d{id}");
                db.put("c", &v.ranked(&fields, &id, rank), Durability::Buffered)
                    .unwrap();
                model.write(&id, Some(v.clone()));
            }
            Op::Delete(id) => {
                let id = format!("d{id}");
                db.delete("c", &id, Durability::Buffered).unwrap();
                model.write(&id, None);
            }
            Op::Commit => {
                db.commit().unwrap();
                model.commit();
            }
        }
        let snapshot = db.snapshot();
        let c = snapshot.collection("c").unwrap();
        let memtable = c.memtable();
        check(c, &memtable, &model, (case, i + 1 == case.ops.len()))?;
    }
    Ok(())
}

fn run<S>(
    name: &'static str,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S: Strategy,
    S::Value: Debug,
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
        source_file: Some(file!()),
        test_name: Some(name),
        ..ProptestConfig::default()
    };
    let mut runner = TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

/// Invariants 1–7 over random histories and queries. The cascade's levels must run, or invariant 5 passes vacuously:
/// each kind of step listed is built, and finds hits, in some case (ROADMAP 8.1.19), on any seed (ROADMAP 8.1.27).
/// The static rank's keys (invariant 7) are not in that list: they are draws, which the tests by hand assert over
/// fixed cases, and this test prints the ones its cases did not reach.
#[test]
fn collection_searches_match_the_reference() {
    let cases = if cfg!(feature = "slow") { 512 } else { 48 };
    run(
        "collection_searches_match_the_reference",
        cases,
        case(),
        |case| run_case(&case),
    );
    let coverage = COVERAGE.with_borrow(Clone::clone);
    eprintln!("steps the reference cascade built: {coverage:#?}");
    if std::env::var("PROPTEST_CASES").is_err() {
        for key in [
            "synonyms hit",
            "synonyms:cut hit",
            "synonyms:skipped",
            "synonyms compiled cut",
            "synonyms compiled cut that fits",
            "synonyms at the cap",
            "synonyms run of words",
            "synonyms window",
            "synonyms cut one more",
            // Default fields that analyze apart (ROADMAP 8.1.24).
            "synonyms match in the first field only",
            "synonyms match in the later field only",
            "synonyms union of both fields",
            "synonyms later field's term first",
            "synonyms overlap dropped",
            "synonyms duplicate across fields",
            "synonyms alike in one field only",
            "synonyms run over a word of several tokens",
            "drop_terms hit step over a word the fields split apart",
            "prefix hit over a last word the fields split apart",
            "fuzzy hit step beside a split word not corrected",
            "drop_terms:75% hit",
            "prefix:last hit",
            "prefix hit",
            "prefix:cut",
            "prefix:last:cut",
            "prefix:skipped",
            "prefix last term of one character kept",
            "fuzzy:1 hit",
            "fuzzy hit",
            "fuzzy:cut hit",
            "fuzzy:skipped",
            "corrected",
            "fallback hit",
            "filters hit",
            // OR groups (ROADMAP 10.1.70): the forms the compilation is checked over ([`check_clauses`]), and the steps
            // that found a hit for text with a group, which [`built_texts`] writes on purpose.
            "or group",
            "or group of one operand left",
            "or doubled",
            "or stray at an end",
            "or stray beside an excluded clause",
            "or quoted",
            "or as a word",
            "or phrase operand",
            "or field operand",
            "or group ends a run",
            "or group splits a synonym term",
            "or exact hit",
            "or synonyms hit",
            "or drop_terms:75% hit",
            "or prefix:last hit",
            "or operand corrected",
            "or fallback hit",
        ] {
            assert!(coverage.get(key).is_some_and(|&n| n > 0), "no {key} step");
        }
    }
    // Invariant 7's keys (ROADMAP 10.1.65) are asserted over no random case, the common draws
    // ([`COMMON_RANK_DRAWS`]) no more than the rare edges ([`RARE_RANK_EDGES`]): a static rank is drawn, not built
    // on purpose, so a run may draw none of one, and the tests by hand assert each over fixed cases on every run.
    // This only says which of them this run's cases did not reach, for whoever changes the draws (run with
    // `-- --nocapture`: a passing test's output is captured); it fails nothing.
    let missed: Vec<&str> = COMMON_RANK_DRAWS
        .into_iter()
        .chain(RARE_RANK_EDGES)
        .filter(|&key| coverage.get(key).is_none_or(|&n| n == 0))
        .collect();
    if !missed.is_empty() {
        eprintln!(
            "static rank draws no case of this run made (the tests by hand assert them): {missed:?}"
        );
    }
}

/// Invariants 1–5 with `body`'s stopwords in every text and in every synonym term of several words (ROADMAP 8.1.25,
/// [`case_with`]), so the gap rule of SPEC §6.3.2 and L2's stopword order (SPEC §7.6) meet the reference in cases of
/// their own, while [`collection_searches_match_the_reference`] draws as before. Each is covered.
#[test]
fn stopword_gaps_match_the_reference() {
    let cases = if cfg!(feature = "slow") { 128 } else { 16 };
    run(
        "stopword_gaps_match_the_reference",
        cases,
        case_with(1),
        |case| run_case(&case),
    );
    let coverage = COVERAGE.with_borrow(Clone::clone);
    eprintln!("steps the reference cascade built: {coverage:#?}");
    if std::env::var("PROPTEST_CASES").is_err() {
        for key in [
            "synonyms match across a stopword gap",
            "synonyms hit",
            "drop_terms hit step over a stopword",
        ] {
            assert!(
                coverage.get(key).is_some_and(|&n| n > 0),
                "no {key} step: {coverage:#?}"
            );
        }
    }
}

/// The reference's analysis ([`analyze`]) is `whitespace` and `standard-stop`, written from SPEC §6.3.3 for the
/// alphabet the generators write (ROADMAP 8.1.24, 8.1.25), and its stopword clauses and positions taken ([`stopword`],
/// [`tokens`]) are what the analyzers report: a self-check of that premise on the words and synonym terms they write, and
/// on some by hand, against the built-in analyzers. It checks the suite's model, not the analyzers, which their own
/// tests pin.
#[test]
fn the_reference_analysis_is_the_analyzers_on_the_generated_alphabet() {
    let analyzers = [(TITLE, "whitespace"), (BODY, "standard-stop")]
        .map(|(f, name)| (f, Arc::clone(registry().get(name, 1).unwrap())));
    let check = |text: &str| -> Result<(), TestCaseError> {
        for (field, analyzer) in &analyzers {
            let mut out = persia_analysis::TokenStream::new();
            let counted = analyzer.analyze_query_counted(text, &mut out);
            prop_assert_eq!(
                (
                    counted.positions,
                    *field == BODY && out.is_empty() && counted.stopword
                ),
                (tokens(*field, text).1, *field == BODY && stopword(text)),
                "{:?} in field {}",
                text,
                field
            );
            let engine: Vec<Analyzed> = out
                .into_vec()
                .into_iter()
                .map(|t| (t.text, t.start..t.end, t.position))
                .collect();
            prop_assert_eq!(
                &analyze(*field, text),
                &engine,
                "{:?} in field {}",
                text,
                field
            );
        }
        Ok(())
    };
    for text in [
        "Cat-bee",
        "CAFÉ café",
        "cat  bee",
        "elephant-Cats-ca",
        "Café-bee cats",
        "the Cat of-bee",
        "THE be",
        "be-of",
        "cat-the bee",
        "OR or Or",
        "—",
        "cat—bee the",
    ] {
        check(text).unwrap();
    }
    let terms = synonyms().prop_map(|(pool, groups, _)| (pool, groups.concat()));
    run(
        "the_reference_analysis_is_the_analyzers_on_the_generated_alphabet",
        64,
        (prop::collection::vec(text_word(), 1..6), terms),
        |(words, (pool, terms))| {
            for text in words.iter().chain(&pool).chain(&terms) {
                check(text)?;
            }
            check(&words.join(" "))
        },
    );
}

/// The model's own assumptions, by hand: a commit deletes older copies, flushes only puts, and drops a segment
/// with no live document; the statistics count deleted copies until then.
#[test]
fn the_model_tracks_segments() {
    let params = [(1.0, 1.2, 0.75); 2];
    let v = |w: &str| Values {
        doc: vec![vec![], vec![w.to_owned()], vec![]],
        n: None,
        rank: None,
    };
    let schema = schema(&params, &[]);
    let fields = ids(&schema);
    let mut db = database(schema);
    let mut model = Model::default();
    let step = |db: &mut Database<SimFile>, model: &mut Model, op: Op| {
        match &op {
            Op::Put(id, val) => {
                let id = format!("d{id}");
                db.put("c", &val.document(&fields, &id), Durability::Buffered)
                    .unwrap();
                model.write(&id, Some(val.clone()));
            }
            Op::Delete(id) => {
                let id = format!("d{id}");
                db.delete("c", &id, Durability::Buffered).unwrap();
                model.write(&id, None);
            }
            Op::Commit => {
                db.commit().unwrap();
                model.commit();
            }
        }
        let snapshot = db.snapshot();
        same_segments(snapshot.collection("c").unwrap(), model).unwrap();
    };
    step(&mut db, &mut model, Op::Put(1, v("ant")));
    step(&mut db, &mut model, Op::Put(2, v("bee")));
    step(&mut db, &mut model, Op::Commit);
    step(&mut db, &mut model, Op::Put(1, v("cat")));
    step(&mut db, &mut model, Op::Put(3, v("dog")));
    step(&mut db, &mut model, Op::Delete(3));
    step(&mut db, &mut model, Op::Commit);
    assert_eq!(model.segments.len(), 2);
    // `d1`'s first copy still counts: 3 documents, `d3` never flushed.
    assert_eq!(model.corpus(&params).counted.len(), 3);
    step(&mut db, &mut model, Op::Delete(2));
    step(&mut db, &mut model, Op::Commit);
    // The first segment has no live document left: dropped.
    assert_eq!(model.segments.len(), 1);
    assert_eq!(model.live().len(), 1);
}

/// One operation on both the database and the model.
fn apply(db: &mut Database<SimFile>, model: &mut Model, fields: &[FieldId; 4], op: &Op) {
    match op {
        Op::Put(id, v) => {
            let id = format!("d{id}");
            db.put("c", &v.document(fields, &id), Durability::Buffered)
                .unwrap();
            model.write(&id, Some(v.clone()));
        }
        Op::Delete(id) => {
            let id = format!("d{id}");
            db.delete("c", &id, Durability::Buffered).unwrap();
            model.write(&id, None);
        }
        Op::Commit => {
            db.commit().unwrap();
            model.commit();
        }
    }
}

/// SPEC §7.1 by hand (ROADMAP 8.1.19), through a database and the reference alike: a `prefix` of one expansion keeps
/// the term of highest collection `df`, which counts a segment's deleted documents and the memtable's live ones, and a
/// tie goes to the lower bytes. The term kept may be one no live document holds: the query then matches nothing.
#[test]
fn a_prefix_keeps_the_term_of_highest_collection_df() {
    let params = [(1.0, 1.2, 0.75); 2];
    let schema = schema(&params, &[]);
    let fields = ids(&schema);
    let mut db = database(schema);
    let mut model = Model::default();
    let body = |w: &str| Values {
        doc: vec![vec![], vec![w.to_owned()], vec![]],
        n: None,
        rank: None,
    };
    let prefix = RefQuery::Prefix {
        field: BODY,
        prefix: "ca".to_owned(),
        max_expansions: 1,
        weight: 1.0,
    };
    // The term the reference keeps, its matches and the engine's hits.
    let kept = |db: &Database<SimFile>, model: &Model| {
        let corpus = model.corpus(&params);
        let terms = corpus.prefix_terms(BODY, "ca", 1);
        let mut matches: Vec<String> = model
            .live()
            .iter()
            .filter(|(_, v)| corpus.eval(&prefix, &v.doc).is_some())
            .map(|(id, _)| id.clone())
            .collect();
        matches.sort();
        let snapshot = db.snapshot();
        let c = snapshot.collection("c").unwrap();
        let memtable = c.memtable();
        let views = c.views(&memtable).unwrap();
        let stats = c.search_statistics(&memtable);
        let query = engine_query(&prefix, &ids(c.schema()));
        let plan = SearchPlan::with_terms(&query, c.schema(), &stats, &views).unwrap();
        let request = SearchRequest {
            limit: 10,
            ..SearchRequest::default()
        };
        let out = views.search(&plan, &request, Pruning::Exhaustive).unwrap();
        let mut hits: Vec<String> = out
            .hits
            .iter()
            .map(|h| h.document.id().to_owned())
            .collect();
        hits.sort();
        assert_eq!(hits, matches);
        (terms, hits)
    };
    for op in [
        Op::Put(0, body("cart")),
        Op::Put(1, body("cart")),
        Op::Put(2, body("cat")),
        Op::Commit,
        Op::Delete(0),
        Op::Delete(1),
        Op::Commit,
    ] {
        apply(&mut db, &mut model, &fields, &op);
    }
    // Both `cart`s are deleted, and still count: `cart` 2 over `cat` 1. No live document holds it.
    assert_eq!(model.segments.len(), 1);
    assert_eq!(kept(&db, &model), (vec![("cart".to_owned(), 2)], vec![]));
    // A live `cat` in the memtable ties them at 2: the lower bytes, `cart`, still.
    apply(&mut db, &mut model, &fields, &Op::Put(3, body("cat")));
    assert_eq!(kept(&db, &model), (vec![("cart".to_owned(), 2)], vec![]));
    // A memtable `cat` replaced by `cats` counts no more; a third live `cat` does: 3 over 2.
    apply(&mut db, &mut model, &fields, &Op::Put(4, body("cat")));
    apply(&mut db, &mut model, &fields, &Op::Put(4, body("cats")));
    assert_eq!(kept(&db, &model).0, [("cart".to_owned(), 2)]);
    apply(&mut db, &mut model, &fields, &Op::Put(5, body("cat")));
    let ids = |ids: &[&str]| ids.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        kept(&db, &model),
        (vec![("cat".to_owned(), 3)], ids(&["d2", "d3", "d5"]))
    );
}

/// A document of `title` and `body` words.
fn titled(title: &[&str], body: &[&str]) -> Values {
    let words = |ws: &[&str]| ws.iter().map(|&w| w.to_owned()).collect();
    Values {
        doc: vec![words(title), words(body), Vec::new()],
        n: None,
        rank: None,
    }
}

/// A query a hand test relaxes: user text, or a programmatic query.
enum Input<'a> {
    Text(&'a str),
    Query(RefQuery),
}

/// `input` relaxed with the collection's levels over the collection `ops` leave, its steps held to `max_expansions`,
/// after every operation of the case is checked against the reference (invariants 1–5).
fn search_input(ops: &[Op], input: &Input<'_>, max_expansions: usize) -> RelaxedResults {
    search_ranked(ops, input, max_expansions, None)
}

/// [`search_input`] in a collection with the static rank `rank` (invariant 7), explained.
fn search_ranked(
    ops: &[Op],
    input: &Input<'_>,
    max_expansions: usize,
    rank: Option<Rank>,
) -> RelaxedResults {
    let (queries, texts) = match input {
        Input::Text(text) => {
            let clauses = text.split(' ').map(|w| (w.to_owned(), false));
            (Vec::new(), vec![Text::plain(clauses, None)])
        }
        Input::Query(q) => (vec![(q.clone(), None)], Vec::new()),
    };
    let case = Case {
        params: [(1.0, 1.2, 0.75); 2],
        synonyms: Vec::new(),
        ops: ops.to_vec(),
        queries,
        texts: Texts {
            random: texts,
            shaped: None,
            shapes: Vec::new(),
        },
        max_expansions,
        max_terms: QueryLimits::default().max_terms,
        compile_at_limit: false,
        k: 2,
        rank,
    };
    run_case(&case).unwrap();
    let schema = schema_with(&case.params, &case.synonyms, rank);
    let fields = ids(&schema);
    let ranked = rank.map(|r| (schema.field(RANK).unwrap().id(), r));
    let mut db = database(schema.clone());
    for op in ops {
        match op {
            Op::Put(id, v) => {
                let id = format!("d{id}");
                db.put("c", &v.ranked(&fields, &id, ranked), Durability::Buffered)
                    .unwrap();
            }
            Op::Delete(id) => {
                db.delete("c", &format!("d{id}"), Durability::Buffered)
                    .unwrap();
            }
            Op::Commit => {
                db.commit().unwrap();
            }
        }
    }
    let relax = RelaxPlan::new(schema.relaxation(), &RelaxOptions::default())
        .unwrap()
        .with_limits(QueryLimits {
            max_expansions,
            ..QueryLimits::default()
        });
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let request = SearchRequest {
        limit: 10,
        explain: true,
        ..SearchRequest::default()
    };
    // A clock that never moves, as `check_relaxed` gives the cascade: the relaxation budget is otherwise read on the
    // system clock, and a test thread held off for 50 ms mid-cascade would answer `truncated`.
    let exec = Execution::default()
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)));
    match input {
        Input::Text(text) => {
            let registry = registry();
            let compiled = QueryCompiler::new(&schema, registry).unwrap().compile(
                text,
                &DefaultFields::all(&schema),
                &QueryLimits::default(),
            );
            views.search_relaxed(&compiled, &request, &relax, &exec)
        }
        Input::Query(q) => {
            let query = engine_query(q, &fields);
            views.search_relaxed(&query, &request, &relax, &exec)
        }
    }
    .unwrap()
}

fn search_text(ops: &[Op], text: &str, max_expansions: usize) -> RelaxedResults {
    search_input(ops, &Input::Text(text), max_expansions)
}

fn hit_ids(out: &RelaxedResults) -> Vec<&str> {
    let mut hits: Vec<&str> = out.hits.iter().map(|h| h.hit.document.id()).collect();
    hits.sort_unstable();
    hits
}

/// SPEC §7.6's L5 order by hand (ROADMAP 10.1.65, ADR-0044), for every type and `fn` of a static rank: the static
/// rank descending, then recency. `bee` is in no document and too short for L4, so L5 returns them all. `d3` has the
/// largest value; `d1` (written again, in the memtable), `d2` and `d0` share one, most recent first; `d5` has none
/// and `d4` a negative one, which rank as 0, the memtable's first. With a weight of 0, or without a static rank,
/// every score is 0 and recency alone orders. Each hit's `static_rank` node states its document's value under a
/// weight above 0, and none otherwise (SPEC §7.7). Each history is also checked against the reference after every
/// operation (invariants 1–7), and those checks counted, in these cases alone, each kind of collection and of L5
/// order the random cases commonly draw ([`COMMON_RANK_DRAWS`]) and are not asserted to.
#[test]
fn l5_ranks_by_static_rank_then_recency_by_hand() {
    let before = coverage();
    let doc = |rank: Option<i64>| Values {
        rank: rank.map(Drawn::Small),
        ..titled(&[], &["cat"])
    };
    let ops = [
        Op::Put(0, doc(Some(5))),
        Op::Put(1, doc(None)),
        Op::Commit,
        Op::Put(2, doc(Some(5))),
        Op::Put(3, doc(Some(900))),
        Op::Put(4, doc(Some(-3))),
        Op::Commit,
        Op::Put(5, doc(None)),
        Op::Put(1, doc(Some(5))),
    ];
    let search = |rank: Option<Rank>| {
        let out = search_ranked(&ops, &Input::Text("bee"), 1000, rank);
        assert_eq!(out.relaxation.level, RelaxLevel::Fallback, "{rank:?}");
        let ids: Vec<String> = out
            .hits
            .iter()
            .map(|h| h.hit.document.id().to_owned())
            .collect();
        let scores: Vec<f64> = out.hits.iter().map(|h| h.hit.score).collect();
        // The value each hit's `static_rank` node states (SPEC §7.7).
        let values: Vec<Option<f64>> = out
            .hits
            .iter()
            .map(
                |h| match h.hit.explanation.as_ref().map(Explanation::scoring) {
                    Some(Explanation::StaticRank { value, .. }) => *value,
                    other => panic!("L5 explained as {other:?}"),
                },
            )
            .collect();
        (ids, scores, values, out.relaxation.fallback)
    };
    let by_recency = ["d1", "d5", "d4", "d3", "d2", "d0"];
    let (ids, scores, values, order) = search(None);
    assert_eq!(ids, by_recency);
    assert_eq!(scores, [0.0; 6]);
    assert_eq!(values, [None; 6], "no static rank, no value");
    assert_eq!(order, Some(FallbackOrder::Recency));
    for kind in [RankKind::I64, RankKind::F64, RankKind::Datetime] {
        for linear in [false, true] {
            let rank = |weight| Rank {
                linear,
                weight,
                kind,
                stored: linear,
            };
            let (ids, scores, values, order) = search(Some(rank(0.5)));
            assert_eq!(
                ids,
                ["d3", "d1", "d2", "d0", "d5", "d4"],
                "{kind:?} {linear}"
            );
            assert!(scores[0] > scores[1] && scores[1] > 0.0, "{scores:?}");
            assert!(scores[1] == scores[2] && scores[2] == scores[3]);
            assert_eq!(scores[4..], [0.0; 2]);
            assert_eq!(order, Some(FallbackOrder::StaticRank));
            // Each node states its document's value: `d5` has none, and `d4`'s negative one is stated as it is.
            let stated: Vec<bool> = values.iter().map(Option::is_some).collect();
            assert_eq!(stated, [true, true, true, true, false, true], "{values:?}");
            assert!(values[5] < Some(0.0) && values[0] > values[1], "{values:?}");
            if (kind, linear) == (RankKind::I64, true) {
                assert_eq!(scores, [450.0, 2.5, 2.5, 2.5, 0.0, 0.0]);
                let read = [
                    Some(900.0),
                    Some(5.0),
                    Some(5.0),
                    Some(5.0),
                    None,
                    Some(-3.0),
                ];
                assert_eq!(values, read);
            }
            let (ids, scores, values, order) = search(Some(rank(0.0)));
            assert_eq!(ids, by_recency, "{kind:?} {linear} at weight 0");
            assert_eq!(scores, [0.0; 6]);
            // A weight of 0 is no static rank to L5: it reads no value, and states none, also for the documents
            // that have one (SPEC §7.6, §7.7).
            assert_eq!(values, [None; 6], "{kind:?} {linear} at weight 0");
            assert_eq!(order, Some(FallbackOrder::Recency));
        }
    }
    assert_covered_since(
        &before,
        &[
            "no static rank",
            "static rank on I64",
            "static rank on F64",
            "static rank on Datetime",
            "static rank linear: true",
            "static rank linear: false",
            "fallback hit by recency",
            "fallback hit by static rank",
            "fallback static rank above a more recent document",
            "fallback equal static ranks by recency",
            "fallback equal static ranks above 0 by recency",
            "fallback static rank without a value",
            "fallback hit by recency at weight 0",
            "fallback value not stated at weight 0",
        ],
    );
}

/// The static rank's edges by hand (ROADMAP 10.1.65; SPEC §6.2.3, §6.4.1, §7.2), which a run's random cases may
/// not draw: an `f64` value written as `-0.0` is read as `0.0`, a contribution past `f64::MAX` saturates there, as
/// the total of a query's hit does, and a document without a value adds nothing. Each is stated by a query hit's
/// `with_static_rank` node (`cat`, in every document) and by an L5 hit's `static_rank` node (`bee`, in none), and
/// each history is checked against the reference (invariants 1–7), whose checks count the edges they compared
/// ([`cover_rank_edges`]): the counts say that those checks reached each edge in these cases, on every run.
/// [`static_rank_extremes_by_hand`] does the same for each type's extremes under both `fn`s.
#[test]
fn static_rank_edges_by_hand() {
    let before = coverage();
    let doc = |rank: Option<Drawn>| Values {
        rank,
        ..titled(&[], &["cat"])
    };
    let rank = Rank {
        linear: true,
        weight: 2.0,
        kind: RankKind::F64,
        stored: true,
    };
    let (largest, negative_zero) = (Drawn::Edge(0), Drawn::Edge(4));
    assert!(matches!(rank.value(largest), Value::F64(v) if v == f64::MAX));
    assert!(matches!(rank.value(negative_zero), Value::F64(v) if v == 0.0 && v.is_sign_negative()));
    let ops = [
        Op::Put(0, doc(Some(largest))),
        Op::Put(1, doc(Some(negative_zero))),
        Op::Commit,
        Op::Put(2, doc(None)),
        Op::Put(3, doc(Some(Drawn::Small(7)))),
    ];
    // By the total, then segment order with the memtable last; and at L5 by the static rank, then recency.
    let cases = [
        ("cat", RelaxLevel::Exact, ["d0", "d3", "d1", "d2"]),
        ("bee", RelaxLevel::Fallback, ["d0", "d3", "d2", "d1"]),
    ];
    for (text, level, order) in cases {
        let out = search_ranked(&ops, &Input::Text(text), 1000, Some(rank));
        assert_eq!(out.relaxation.level, level, "{text}");
        let ids: Vec<&str> = out.hits.iter().map(|h| h.hit.document.id()).collect();
        assert_eq!(ids, order, "{text}");
        // The contribution and the value each hit's node states, the value as bits: `0.0` is not `-0.0`.
        let stated = |id: &str| {
            let hit = out.hits.iter().find(|h| h.hit.document.id() == id).unwrap();
            match hit.hit.explanation.as_ref().map(Explanation::scoring) {
                Some(Explanation::StaticRank { score, value }) => (*score, value.map(f64::to_bits)),
                Some(Explanation::WithStaticRank {
                    static_rank, value, ..
                }) => (*static_rank, value.map(f64::to_bits)),
                other => panic!("{text}: {id} explained as {other:?}"),
            }
        };
        let bits = |v: f64| Some(v.to_bits());
        assert_eq!(
            stated("d0"),
            (f64::MAX, bits(f64::MAX)),
            "{text}: saturated"
        );
        assert_eq!(stated("d3"), (2.0, bits(1.0)), "{text}");
        assert_eq!(
            stated("d1"),
            (0.0, bits(0.0)),
            "{text}: -0.0 is read as 0.0"
        );
        assert_eq!(stated("d2"), (0.0, None), "{text}: no value");
        // The largest total is `f64::MAX` too: a query's score added to it saturates (SPEC §7.2).
        assert_eq!(out.hits[0].hit.score, f64::MAX, "{text}");
    }
    assert_covered_since(&before, &RANK_EDGE_KEYS);
}

/// What the checks count a missing value, a saturated contribution and a `-0.0` under ([`cover_rank_edges`]), in a
/// query's hit and in an L5 hit.
const RANK_EDGE_KEYS: [&str; 6] = [
    "static rank without a value",
    "static rank saturated",
    "static rank of -0.0 read as 0.0",
    "fallback static rank without a value",
    "fallback static rank saturated",
    "fallback static rank of -0.0 read as 0.0",
];

/// The largest `weight` a static rank may have (SPEC §6.2.3).
const LARGEST_WEIGHT: f64 = 1000.0;

/// One document of the static rank's extremes by hand ([`rank_extremes`]): the value written to its [`RANK`] field
/// (`None`: no value), and what SPEC §6.2.3 gives it, each worked out by hand and none read from the engine or from
/// the reference.
struct Extreme {
    written: Option<Value>,
    /// The float the value reads as: an integer or a datetime's microseconds as the nearest float, a `-0.0` as `0.0`
    /// (§6.4.1).
    read: Option<f64>,
    /// `linear` at the largest weight: `1000 · max(v, 0)`, at most `f64::MAX`.
    linear: f64,
    /// `ln(1 + max(v, 0))` to 15 digits, which `log1p` is within a rounding of.
    ln: f64,
}

impl Extreme {
    /// `max(v, 0)`, which both functions see (SPEC §6.2.3): 0 for a negative value and for none.
    fn clamped(&self) -> f64 {
        self.read.map_or(0.0, |v| v.max(0.0))
    }

    /// The contribution SPEC §6.2.3 gives the document: `weight · fn(v)`, a product above `f64::MAX` saturated there.
    /// `linear` at the largest weight is the table's own number, and at a weight of 1 it is `max(v, 0)` itself;
    /// `log1p` is the product as a float computes it, which [`Self::ln`] holds to 13 digits.
    fn contribution(&self, linear: bool, weight: f64) -> f64 {
        if !linear {
            let product = weight * self.clamped().ln_1p();
            let by_hand = weight * self.ln;
            assert!(
                (product - by_hand).abs() <= 1e-13 * by_hand,
                "log1p of {:?}: {product} is not {by_hand}",
                self.read
            );
            product
        } else if weight == LARGEST_WEIGHT {
            self.linear
        } else {
            assert!(weight == 1.0, "no number by hand at weight {weight}");
            self.clamped()
        }
    }
}

/// The documents `d0` to `d6` of [`static_rank_extremes_by_hand`] and [`a_weight_of_0_is_no_static_rank_by_hand`] for
/// a [`RANK`] field of `kind`: `d0` to `d5` hold the type's edges as the random cases draw them ([`Drawn::Edge`],
/// checked against what [`Rank::value`] writes), and `d6` has no value.
///
/// Whether a contribution can reach `f64::MAX`, where SPEC §6.2.3 saturates it, with a `weight` of at most 1000:
/// - `i64`: no. `i64::MAX` is no float, and reads as the nearest, 2⁶³ (as `i64::MAX − 1` does), so `linear` gives at
///   most 1000 · 2⁶³ = 125 · 2⁶⁶, a float, about 9.2 · 10²¹.
/// - `datetime`: no. The last one, 253 402 300 799 999 999 µs, is no float either: floats are 32 apart there, and the
///   nearest is 253 402 300 800 000 000 (the datetime before it reads as the same), so `linear` gives at most about
///   2.5 · 10²⁰.
/// - `f64`: yes, under `linear` alone. `f64::MAX` at a weight above 1 is past it, and saturates; at a weight of 1 it
///   is `f64::MAX` itself. 10³⁰⁰ at the largest weight is about 10³⁰³, below it.
/// - `log1p` of any of them: no. `ln(1 + f64::MAX)` is about 709.78, so it gives at most about 7.1 · 10⁵.
///
/// A negative value contributes 0 under both functions, the type's smallest too, as a 0 and a missing value do
/// (`max(v, 0)`); its node states the value as it is. An `f64` written as `-0.0` is read as `0.0`.
fn rank_extremes(kind: RankKind) -> Vec<Extreme> {
    const TWO_63: f64 = 9_223_372_036_854_775_808.0;
    const TWO_60: f64 = 1_152_921_504_606_846_976.0;
    /// The float nearest to the last datetime.
    const LAST: f64 = 253_402_300_800_000_000.0;
    let rows: [(Value, f64, f64, f64); 6] = match kind {
        RankKind::I64 => [
            // ln(1 + 2⁶³) = 63 ln 2, to 15 digits.
            (
                Value::I64(i64::MAX),
                TWO_63,
                9_223_372_036_854_775_808_000.0,
                43.668_272_375_276_6,
            ),
            (Value::I64(i64::MIN), -TWO_63, 0.0, 0.0),
            // 1000 · 2⁶⁰ = 125 · 2⁶³, a float; ln(1 + 2⁶⁰) = 60 ln 2.
            (
                Value::I64(1 << 60),
                TWO_60,
                1_152_921_504_606_846_976_000.0,
                41.588_830_833_596_7,
            ),
            (Value::I64(0), 0.0, 0.0, 0.0),
            (Value::I64(-1), -1.0, 0.0, 0.0),
            (
                Value::I64(i64::MAX - 1),
                TWO_63,
                9_223_372_036_854_775_808_000.0,
                43.668_272_375_276_6,
            ),
        ],
        RankKind::F64 => [
            // 1000 times `f64::MAX` is past `f64::MAX`. ln(1 + f64::MAX) = 1024 ln 2, to 15 digits.
            (
                Value::F64(f64::MAX),
                f64::MAX,
                f64::MAX,
                709.782_712_893_384,
            ),
            (Value::F64(-1e300), -1e300, 0.0, 0.0),
            // ln(1 + 10³⁰⁰) = 300 ln 10.
            (
                Value::F64(1e300),
                1e300,
                1000.0 * 1e300,
                690.775_527_898_214,
            ),
            (Value::F64(0.0), 0.0, 0.0, 0.0),
            (Value::F64(-0.0), 0.0, 0.0, 0.0),
            // ln(1 + x) = x − x²/2 + …, and x² is below every float here.
            (Value::F64(1e-300), 1e-300, 1000.0 * 1e-300, 1e-300),
        ],
        RankKind::Datetime => [
            // 9999-12-31T23:59:59.999999Z. 1000 · 253 402 300 800 000 000 is a float.
            (
                Value::Datetime(253_402_300_799_999_999),
                LAST,
                253_402_300_800_000_000_000.0,
                40.073_754_742_472_4,
            ),
            // 0000-01-01T00:00:00Z, a float.
            (
                Value::Datetime(-62_167_219_200_000_000),
                -62_167_219_200_000_000.0,
                0.0,
                0.0,
            ),
            (
                Value::Datetime(1_700_000_000_000_000),
                1_700_000_000_000_000.0,
                1_700_000_000_000_000_000.0,
                35.069_404_645_972_9,
            ),
            (Value::Datetime(0), 0.0, 0.0, 0.0),
            (Value::Datetime(-1), -1.0, 0.0, 0.0),
            (
                Value::Datetime(253_402_300_799_999_998),
                LAST,
                253_402_300_800_000_000_000.0,
                40.073_754_742_472_4,
            ),
        ],
    };
    assert_eq!(
        (MIN_DATETIME, MAX_DATETIME),
        (-62_167_219_200_000_000, 253_402_300_799_999_999),
        "the datetimes the table is written for (SPEC §6.4.1)"
    );
    // The value a rank of this type writes for each edge, sign of a zero included.
    let rank = Rank {
        linear: true,
        weight: 1.0,
        kind,
        stored: true,
    };
    let same = |a: &Value, b: &Value| match (a, b) {
        (Value::F64(a), Value::F64(b)) => a.to_bits() == b.to_bits(),
        _ => a == b,
    };
    let mut extremes: Vec<Extreme> = (0..EDGES)
        .zip(rows)
        .map(|(edge, (written, read, linear, ln))| {
            let drawn = rank.value(Drawn::Edge(edge));
            assert!(
                same(&drawn, &written),
                "{kind:?} edge {edge}: {drawn:?} is not the table's {written:?}"
            );
            Extreme {
                written: Some(written),
                read: Some(read),
                linear,
                ln,
            }
        })
        .collect();
    extremes.push(Extreme {
        written: None,
        read: None,
        linear: 0.0,
        ln: 0.0,
    });
    extremes
}

/// The history of [`rank_extremes`]' documents, the same for every type: `d0` and `d1` in a first segment, `d2` to
/// `d4` in a second, `d5` and `d6` in the memtable, each with the one word `cat` in `body`. So a query for `cat`
/// scores every document the same, its ties rank in the order of the ids (segment order with the memtable last,
/// then docid, SPEC §7.3), and L5's recency is the reverse of it (SPEC §7.6).
fn extreme_ops() -> Vec<Op> {
    let doc = |edge: Option<u8>| Values {
        rank: edge.map(Drawn::Edge),
        ..titled(&[], &["cat"])
    };
    vec![
        Op::Put(0, doc(Some(0))),
        Op::Put(1, doc(Some(1))),
        Op::Commit,
        Op::Put(2, doc(Some(2))),
        Op::Put(3, doc(Some(3))),
        Op::Put(4, doc(Some(4))),
        Op::Commit,
        Op::Put(5, doc(Some(5))),
        Op::Put(6, doc(None)),
    ]
}

/// What an explained hit states of its static rank (SPEC §7.7), from its `with_static_rank` node (a query's hit) or
/// its `static_rank` node (L5's).
struct Stated {
    id: String,
    /// The hit's score.
    score: f64,
    /// The node's score.
    node: f64,
    /// A `with_static_rank` node's query score; none at L5, which scores no query.
    query: Option<f64>,
    contribution: f64,
    value: Option<f64>,
}

fn stated(out: &RelaxedResults) -> Vec<Stated> {
    out.hits
        .iter()
        .map(|h| {
            let id = h.hit.document.id().to_owned();
            let score = h.hit.score;
            match h.hit.explanation.as_ref().map(Explanation::scoring) {
                Some(Explanation::StaticRank { score: node, value }) => Stated {
                    id,
                    score,
                    node: *node,
                    query: None,
                    contribution: *node,
                    value: *value,
                },
                Some(Explanation::WithStaticRank {
                    score: node,
                    query,
                    static_rank,
                    value,
                }) => Stated {
                    id,
                    score,
                    node: *node,
                    query: Some(query.score()),
                    contribution: *static_rank,
                    value: *value,
                },
                other => panic!("{id} explained as {other:?}"),
            }
        })
        .collect()
}

/// Each type's extremes by hand (ROADMAP 10.1.65; SPEC §6.2.3, §6.4.1, §7.2, §7.6, §7.7), as fixed cases: whatever a
/// run's random cases draw, every run compares these and asserts them. For an `i64`, an `f64` and a `datetime` field,
/// under `linear` at a weight of 1 and at the largest weight, and under `log1p` at the largest weight, the documents
/// of [`rank_extremes`] (the type's largest and smallest values, large ones, the zeros, a tiny one, none) are
/// searched for `cat`, which they all hold (a query's hits, explained by `with_static_rank` nodes), and for `bee`,
/// which none holds (L5's hits, explained by `static_rank` nodes). Each hit's node states the contribution and the
/// value the table gives, bit for bit; a query's hit scores the query's score plus the contribution, saturated at
/// `f64::MAX`, and an L5 hit the contribution alone; a query's hits rank by that total and L5's by the contribution,
/// then recency. A contribution is `f64::MAX` only where [`rank_extremes`] says one can be: an `f64` field's largest
/// value under `linear`.
///
/// [`search_ranked`] also runs each case through the suite's own checks after every operation (invariants 1–7): the
/// reference's contribution and value are compared with the engine's there, and those checks counted each edge in
/// these cases.
#[test]
fn static_rank_extremes_by_hand() {
    let before = coverage();
    let ops = extreme_ops();
    // The query's score of every document, which holds the same one word: read where nothing is added to it, in the
    // collection without a static rank.
    let unranked = search_ranked(&ops, &Input::Text("cat"), 1000, None);
    let q = unranked.hits[0].hit.score;
    assert_eq!(unranked.hits.len(), 7);
    assert!(q > 0.0 && unranked.hits.iter().all(|h| h.hit.score == q));
    assert!((LARGEST_WEIGHT * f64::MAX).is_infinite(), "past `f64::MAX`");
    for kind in [RankKind::I64, RankKind::F64, RankKind::Datetime] {
        let extremes = rank_extremes(kind);
        // By the total, ties in the order of the ids; and at L5 by the contribution, ties in the reverse order. The
        // largest value and the one before it read as one float in an `i64` and a `datetime` field, and tie. A
        // tiny `f64` (`d5`) is above 0, so it ranks above the zeros at L5, and is lost in the total of a query's
        // hit, which rounds to the query's score: there it ties with them.
        let (by_total, by_rank) = if kind == RankKind::F64 {
            (
                ["d0", "d2", "d1", "d3", "d4", "d5", "d6"],
                ["d0", "d2", "d5", "d6", "d4", "d3", "d1"],
            )
        } else {
            (
                ["d0", "d5", "d2", "d1", "d3", "d4", "d6"],
                ["d5", "d0", "d2", "d6", "d4", "d3", "d1"],
            )
        };
        for (linear, weight) in [(true, 1.0), (true, LARGEST_WEIGHT), (false, LARGEST_WEIGHT)] {
            let rank = Rank {
                linear,
                weight,
                kind,
                stored: linear,
            };
            let expected: Vec<f64> = extremes
                .iter()
                .map(|e| e.contribution(linear, weight))
                .collect();
            let cases = [
                ("cat", RelaxLevel::Exact, by_total, None),
                (
                    "bee",
                    RelaxLevel::Fallback,
                    by_rank,
                    Some(FallbackOrder::StaticRank),
                ),
            ];
            for (text, level, order, fallback) in cases {
                let what = format!("{kind:?}, linear: {linear}, weight {weight}, {text}");
                let out = search_ranked(&ops, &Input::Text(text), 1000, Some(rank));
                assert_eq!(out.relaxation.level, level, "{what}");
                assert_eq!(out.relaxation.fallback, fallback, "{what}");
                let hits = stated(&out);
                let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
                assert_eq!(ids, order, "{what}");
                let mut saturated = Vec::new();
                for hit in &hits {
                    let what = format!("{what}, {}", hit.id);
                    let index: usize = hit.id.trim_start_matches('d').parse().unwrap();
                    let (extreme, contribution) = (&extremes[index], expected[index]);
                    assert_eq!(
                        hit.contribution.to_bits(),
                        contribution.to_bits(),
                        "{what}: {} is not {contribution}",
                        hit.contribution
                    );
                    assert_eq!(
                        hit.value.map(f64::to_bits),
                        extreme.read.map(f64::to_bits),
                        "{what}: {:?} is not {:?}, written as {:?}",
                        hit.value,
                        extreme.read,
                        extreme.written
                    );
                    // The total (SPEC §7.2): the query's score plus the contribution, saturated; at L5 the
                    // contribution alone (§7.6).
                    let total = match hit.query {
                        Some(query) => {
                            assert_eq!(query.to_bits(), q.to_bits(), "{what}");
                            (q + contribution).min(f64::MAX)
                        }
                        None => contribution,
                    };
                    assert_eq!(hit.query.is_some(), level == RelaxLevel::Exact, "{what}");
                    assert_eq!(hit.node.to_bits(), total.to_bits(), "{what}");
                    assert_eq!(hit.score.to_bits(), total.to_bits(), "{what}");
                    if hit.contribution == f64::MAX {
                        saturated.push(hit.id.as_str());
                    }
                }
                let reaches = if kind == RankKind::F64 && linear {
                    vec!["d0"]
                } else {
                    Vec::new()
                };
                assert_eq!(saturated, reaches, "{what}");
            }
        }
    }
    assert_covered_since(&before, &RANK_EDGE_KEYS);
}

/// A static rank of weight 0 by hand (ROADMAP 10.1.65; SPEC §7.2, §7.6, §7.7), as fixed cases every run compares and
/// asserts: it is no static rank. For an `i64`, an `f64` and a `datetime` field and both `fn`s, over the documents
/// of [`rank_extremes`], so the values a weight above 0 would rank by are each type's extremes: a search answers
/// exactly what it answers in the collection without a static rank (the hits, their order, their scores bit for
/// bit, their explanations and the response's relaxation). By hand, a query's hit (`cat`) scores its query's score
/// and has no `with_static_rank` node; an L5 hit (`bee`) scores 0, its `static_rank` node states no value, also
/// for a document that has one, and L5's order is recency alone, which the response says.
///
/// [`search_ranked`] also runs each case through the suite's own checks (invariants 1–7), which counted a weight of
/// 0 in a query's hit and in an L5 hit in these cases.
#[test]
fn a_weight_of_0_is_no_static_rank_by_hand() {
    let before = coverage();
    let ops = extreme_ops();
    let seen = |out: &RelaxedResults| -> Vec<_> {
        out.hits
            .iter()
            .map(|h| {
                let (id, score) = (h.hit.document.id().to_owned(), h.hit.score.to_bits());
                let explanation = h.hit.explanation.clone();
                (id, score, h.hit.location, h.level, h.step, explanation)
            })
            .collect()
    };
    let ascending = ["d0", "d1", "d2", "d3", "d4", "d5", "d6"];
    let descending = ["d6", "d5", "d4", "d3", "d2", "d1", "d0"];
    for (text, level, order) in [
        ("cat", RelaxLevel::Exact, ascending),
        ("bee", RelaxLevel::Fallback, descending),
    ] {
        let unranked = search_ranked(&ops, &Input::Text(text), 1000, None);
        for kind in [RankKind::I64, RankKind::F64, RankKind::Datetime] {
            // The documents hold the type's extremes.
            assert_eq!(rank_extremes(kind).len(), ascending.len());
            for linear in [false, true] {
                let what = format!("{kind:?}, linear: {linear}, {text}");
                let rank = Rank {
                    linear,
                    weight: 0.0,
                    kind,
                    stored: linear,
                };
                let out = search_ranked(&ops, &Input::Text(text), 1000, Some(rank));
                assert_eq!(out.relaxation, unranked.relaxation, "{what}");
                assert_eq!(seen(&out), seen(&unranked), "{what}");
                assert_eq!(out.relaxation.level, level, "{what}");
                let ids: Vec<&str> = out.hits.iter().map(|h| h.hit.document.id()).collect();
                assert_eq!(ids, order, "{what}");
                for h in &out.hits {
                    let scoring = h.hit.explanation.as_ref().map(Explanation::scoring);
                    if level == RelaxLevel::Fallback {
                        // Score 0, and no value: `d0` to `d5` have one.
                        assert_eq!(h.hit.score.to_bits(), 0.0_f64.to_bits(), "{what}");
                        let Some(Explanation::StaticRank { score, value }) = scoring else {
                            panic!("{what}: L5 explained as {scoring:?}");
                        };
                        assert_eq!((score.to_bits(), *value), (0, None), "{what}");
                    } else {
                        // The query's score alone, the same for every document, and the query's tree alone.
                        assert!(h.hit.score > 0.0, "{what}");
                        assert_eq!(h.hit.score.to_bits(), out.hits[0].hit.score.to_bits());
                        let node = matches!(
                            scoring,
                            Some(
                                Explanation::WithStaticRank { .. } | Explanation::StaticRank { .. }
                            )
                        );
                        assert!(!node, "{what}: a static rank node at weight 0: {scoring:?}");
                        assert_eq!(scoring.map(Explanation::score), Some(h.hit.score), "{what}");
                    }
                }
                let by_recency = (level == RelaxLevel::Fallback).then_some(FallbackOrder::Recency);
                assert_eq!(out.relaxation.fallback, by_recency, "{what}");
            }
        }
    }
    assert_covered_since(
        &before,
        &[
            "fallback hit by recency at weight 0",
            "fallback value not stated at weight 0",
            WEIGHT_0_QUERY,
        ],
    );
}

/// SPEC §7.1.3 by hand (ROADMAP 8.1.19): L3's step for `ca` over `body` and `title` holds two `prefix`es of 50, and a
/// limit of 3 expansions cuts them to 1 each, the one left to the first in query order (`body`, the lower field id):
/// `body` keeps `cat` and `cart`, `title` its most frequent, `cafe`, not `card`.
#[test]
fn a_cut_gives_the_expansions_left_in_query_order() {
    let fields = ids(&schema(&[(1.0, 1.2, 0.75); 2], &[]));
    assert!(fields[BODY] < fields[TITLE], "body is first in query order");
    let ops = [
        Op::Put(0, titled(&[], &["cat"])),
        Op::Put(1, titled(&[], &["cat"])),
        Op::Put(2, titled(&[], &["cart"])),
        Op::Put(3, titled(&["cafe"], &[])),
        Op::Put(4, titled(&["cafe"], &[])),
        Op::Put(5, titled(&["card"], &[])),
        Op::Commit,
    ];
    let out = search_text(&ops, "ca", 3);
    assert_eq!(out.relaxation.applied, ["prefix:cut"]);
    assert_eq!(hit_ids(&out), ["d0", "d1", "d2", "d3", "d4"]);
}

/// SPEC §7.1.3 and §7.6 by hand (ROADMAP 8.1.19, 8.2.12): an expansion a step excludes that the step itself holds
/// counts once. `bool { must: [prefix(ca, 50), cat, bee] }` under a limit of 120: each L2 rung holds L0's
/// `prefix(ca, 50)`, so neither the L0 copy nor the 75% rung's counts again beside the 50% rung, which fits uncut (it
/// was cut to the 20 left before 8.2.12). L3's step (`prefix` of `ca`, `cat` and `bee`, 150) is over the limit beside
/// L0 and the 50% rung (which stands for the 75% one): cut to 40 each, its `prefix(ca)` keeps fewer terms than the
/// copies it excludes, which then count again (100), so it is cut to the 20 left (`prefix:cut`). Its tier step is not
/// built: L2's last rung was built and searched. L5 finds the one document.
#[test]
fn an_expansion_a_rung_excludes_and_holds_counts_once() {
    let word = |w: &str| {
        RefQuery::Word(vec![Clause {
            field: BODY,
            term: w.to_owned(),
            weight: 1.0,
        }])
    };
    let root = RefQuery::Bool {
        must: vec![
            RefQuery::Prefix {
                field: BODY,
                prefix: "ca".to_owned(),
                max_expansions: 50,
                weight: 1.0,
            },
            word("cat"),
            word("bee"),
        ],
        should: Vec::new(),
        must_not: Vec::new(),
        filter: Vec::new(),
        minimum_should_match: 0,
    };
    let ops = [Op::Put(0, titled(&[], &["elephant"]))];
    let out = search_input(&ops, &Input::Query(root), 120);
    assert_eq!(
        out.relaxation.applied,
        ["drop_terms:75%", "drop_terms:50%", "prefix:cut", "fallback"]
    );
    assert_eq!(hit_ids(&out), ["d0"]);
}

/// SPEC §7.6 by hand (ROADMAP 8.1.21): a word no document holds is corrected to the term of highest `df` within its
/// distance over the default fields, ties to the field first in the `combined` (`body`), and `effective` reads it.
/// `crat` is one swap from `cart` and one deletion from `cat`; `elehpant`, of 8 characters, is one swap from
/// `elephant`, so the tier step `fuzzy:1` corrects it. L3 comes first and finds nothing.
#[test]
fn a_correction_is_the_highest_df_over_the_fields_ties_to_the_first() {
    let fields = ids(&schema(&[(1.0, 1.2, 0.75); 2], &[]));
    assert!(fields[BODY] < fields[TITLE], "body is first in query order");
    let correction = |out: &RelaxedResults| -> Vec<(String, String)> {
        let c = &out.relaxation.corrected;
        c.iter()
            .map(|c| (c.original.clone(), c.corrected.clone()))
            .collect()
    };
    let pair = |a: &str, b: &str| vec![(a.to_owned(), b.to_owned())];
    // `title` `cart` 2 over `body` `cat` 1.
    let ops = [
        Op::Put(0, titled(&["cart"], &[])),
        Op::Put(1, titled(&["cart"], &[])),
        Op::Put(2, titled(&[], &["cat"])),
    ];
    let out = search_text(&ops, "crat", 1024);
    assert_eq!(out.relaxation.applied, ["prefix", "fuzzy"]);
    assert_eq!(correction(&out), pair("crat", "cart"));
    assert_eq!(out.relaxation.effective.as_deref(), Some("cart"));
    // 1 each: the field first in query order, `body`.
    let out = search_text(&ops[1..], "crat", 1024);
    assert_eq!(correction(&out), pair("crat", "cat"));
    let ops = [
        Op::Put(0, titled(&["elephant"], &[])),
        Op::Put(1, titled(&["elegant"], &["elegant"])),
    ];
    let out = search_text(&ops, "elehpant", 1024);
    // The tier step finds `d0`, enough: `elegant`, two edits away, is not searched.
    assert_eq!(out.relaxation.applied, ["prefix", "fuzzy:1"]);
    assert_eq!(correction(&out), pair("elehpant", "elephant"));
    assert_eq!(hit_ids(&out), ["d0"]);
}

/// SPEC §5.3.4's properties of a scored length `q` of `n`: never above `n`, exactly `n` below 40, and otherwise
/// below it by less than `(n − 24) / 8`; longer fields never score as shorter ones (checked by the callers).
fn spec_quantization(n: u64, q: u64) -> Result<(), String> {
    if q > n {
        return Err(format!("{n} scores as {q}, above it"));
    }
    if n < 40 && q != n {
        return Err(format!("{n} scores as {q}, not exactly"));
    }
    if n >= 40 && (n - q) * 8 >= n - 24 {
        return Err(format!("{n} scores as {q}: (n - 24) / 8 or more below"));
    }
    Ok(())
}

/// SPEC §5.3.4 by hand: 41 − 24 = 17 = `0b1_0001` keeps `0b1000 << 1` = 16, so 40; 100 − 24 = 76 = `0b100_1100`
/// keeps `0b1001 << 3` = 72, so 96.
#[test]
fn quantization_by_hand() {
    use reference::bm25f::quantized;
    assert_eq!([23, 39, 41, 100].map(quantized), [23, 39, 40, 96]);
}

/// The reference's quantization and the engine's codec agree on every length up to 2^17, where real fields are,
/// and both keep the SPEC's properties there (ROADMAP 7.8.5): the reference states the rounding, the engine encodes
/// a byte, and neither is derived from the other.
#[test]
fn quantization_matches_the_engine_and_the_spec_for_every_short_length() {
    use reference::bm25f::quantized;
    let mut previous = 0;
    for n in 0..1u64 << 17 {
        let q = quantized(n);
        spec_quantization(n, q).unwrap();
        assert!(q >= previous, "{n} scores shorter than {}", n - 1);
        previous = q;
        let engine = persia_engine::segment::scored_length(u32::try_from(n).unwrap());
        assert_eq!(u64::from(engine), q, "length {n}");
    }
}

proptest! {
    /// As above, for lengths up to 2^31 (past it every length shares the last code).
    #[test]
    fn quantization_matches_the_engine_and_the_spec(a in 0u64..1 << 31, b in 0u64..1 << 31) {
        use reference::bm25f::quantized;
        for n in [a, b] {
            let q = quantized(n);
            prop_assert!(spec_quantization(n, q).is_ok(), "{:?}", spec_quantization(n, q));
            let engine = persia_engine::segment::scored_length(u32::try_from(n).unwrap());
            prop_assert_eq!(u64::from(engine), q, "length {}", n);
        }
        let (lo, hi) = (a.min(b), a.max(b));
        prop_assert!(quantized(lo) <= quantized(hi), "{} scores longer than {}", lo, hi);
    }
}

/// The engine's form of a query a relaxed search runs: programmatic, or compiled from user text.
#[derive(Clone, Copy)]
enum Engine<'a> {
    Query(&'a Query),
    Compiled(&'a Compiled),
}

fn search_relaxed(
    views: &CollectionViews<'_>,
    query: Engine<'_>,
    request: &SearchRequest,
    relax: &RelaxPlan,
    exec: &Execution,
) -> RelaxedResults {
    match query {
        // The root's filters are the case's soft filter (ROADMAP 8.2.13): `last_resort` may drop them, as it may the
        // compiled text's `soft_filter`. Hard filters, which no level drops, are `tests/relax_hard_filters.rs`'s.
        Engine::Query(q) => {
            let soft = match q {
                Query::Bool(root) => root.filter.as_slice(),
                _ => &[],
            };
            views.search_relaxed(
                RelaxedQuery::from(q).with_soft_filter(soft),
                request,
                relax,
                exec,
            )
        }
        Engine::Compiled(c) => views.search_relaxed(c, request, relax, exec),
    }
    .unwrap()
}

thread_local! {
    /// How often the reference cascade built each kind of step, over a test's cases (ROADMAP 8.1.19, 8.1.21): its
    /// `applied` (`:cut` and `:skipped` included), and `"<applied> hit"` when it found a hit. The property must not pass
    /// because the levels it checks never run. Per thread, as proptest runs a test's cases on its own thread: another test
    /// of the binary, run beside it by `cargo test`, does not count.
    static COVERAGE: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
}

fn cover(key: String) {
    COVERAGE.with_borrow_mut(|c| *c.entry(key).or_default() += 1);
}

/// Invariant 5: relaxed with the collection's levels (ROADMAP 8.1.19), held to the case's `max_expansions` and
/// `max_terms` (SPEC §7.1.3), a search returns what the reference cascade ([`Reference::cascade`]) returns: the same
/// steps, in order, with what each applied (`:cut` and `:skipped` included) and its level; each step's matches the
/// earlier steps lack, scored and ranked as the reference scores the step's query (L5: by its static rank, then
/// recency, in the reference's order exactly, invariant 7); each hit's explanation, a `relaxed` node of its step; the
/// response's `level`, its `fallback` (L5's order) and `filters_dropped` flags, and for user text its `original` and
/// its hit step's `effective`. L0 alone ranks as the `plain` search when it has `min_results` hits, and pages are
/// slices of the one ranking. A `window` pass (L1's cut window, ROADMAP 8.1.18) runs only the plans that hold L1.
fn check_relaxed(
    views: &CollectionViews<'_>,
    engine: Engine<'_>,
    reference: &Reference<'_>,
    (root, text): (&RefQuery, Option<&Text>),
    plain: Option<&[SearchHit]>,
    (case, window): (&Case, bool),
) -> Result<(), TestCaseError> {
    let schema = reference.schema;
    let request = SearchRequest {
        limit: reference.live.len().max(1),
        explain: true,
        ..SearchRequest::default()
    };
    let limits = QueryLimits {
        max_expansions: case.max_expansions,
        max_terms: case.max_terms,
        ..QueryLimits::default()
    };
    let exec = Execution::default()
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)));
    // The collection's levels (L1 builds a step for user text with a run of synonym terms, never for a programmatic
    // query, which has no text), then a plan without L1 and L2, whose L3 and L4 run on L0's misses alone, and whose
    // L3 builds the tier step `prefix:last` whenever it expands another term beside the last (SPEC §7.6).
    prop_assert_eq!(
        schema.relaxation().levels.resolve(),
        [
            Level::Synonyms,
            Level::DropTerms,
            Level::Prefix,
            Level::Fuzzy
        ]
    );
    let collection = [
        RelaxLevel::Synonyms,
        RelaxLevel::DropTerms,
        RelaxLevel::Prefix,
        RelaxLevel::Fuzzy,
    ];
    let without_l2 = [RelaxLevel::Prefix, RelaxLevel::Fuzzy];
    // `"last_resort"` builds what `"never"` does, and L6 after it, so `"never"` runs once, on the plan without L2.
    for (min_results, filters, words, levels) in [
        (1, FilterRelaxation::LastResort, &collection[..], None),
        (10_000, FilterRelaxation::LastResort, &collection[..], None),
        (10_000, FilterRelaxation::Never, &without_l2[..], Some(())),
    ] {
        // The window pass checks L1 alone: the plan without L1 builds what the case already checked.
        if window && levels.is_some() {
            continue;
        }
        let levels = levels.map(|()| Levels::Custom(words.iter().map(|&l| level_of(l)).collect()));
        let relax = RelaxPlan::new(
            schema.relaxation(),
            &RelaxOptions {
                min_results: Some(min_results),
                levels,
                filters: Some(filters),
                ..RelaxOptions::default()
            },
        )
        .unwrap()
        .with_limits(limits);
        let relaxed = search_relaxed(views, engine, &request, &relax, &exec);
        let last_resort = filters == FilterRelaxation::LastResort;
        let steps = reference.cascade(root, text, words, min_results as usize, last_resort);
        for step in &steps[1..] {
            cover(step.applied.clone());
            if step.matches.as_ref().is_some_and(|m| !m.is_empty()) {
                cover(format!("{} hit", step.applied));
            }
        }
        let what = || format!("{root:?} / {:?}", text.map(Text::render));
        let applied: Vec<&str> = steps[1..].iter().map(|s| s.applied.as_str()).collect();
        prop_assert_eq!(&relaxed.relaxation.applied, &applied, "{}", what());
        let level = steps[1..]
            .iter()
            .rev()
            .find(|s| s.matches.is_some())
            .map_or(RelaxLevel::Exact, |s| s.level);
        prop_assert_eq!(relaxed.relaxation.level, level, "{}", what());
        // The hit step: the last that found a hit, L0 when none did (SPEC §7.6, ROADMAP 8.1.22).
        let hit_step = steps
            .iter()
            .rposition(|s| s.matches.as_ref().is_some_and(|m| !m.is_empty()))
            .unwrap_or(0);
        let hit_level = steps[hit_step].level;
        // Flagged when L5 is the hit step, with the order it ranked by (SPEC §7.6): the static rank when its weight
        // is above 0, recency alone otherwise.
        let order_of = if reference.weighted {
            FallbackOrder::StaticRank
        } else {
            FallbackOrder::Recency
        };
        prop_assert_eq!(
            relaxed.relaxation.fallback,
            (hit_level == RelaxLevel::Fallback).then_some(order_of),
            "{}",
            what()
        );
        prop_assert_eq!(
            relaxed.relaxation.filters_dropped,
            hit_level == RelaxLevel::Filters
        );
        let corrected: Vec<(&str, &str)> = relaxed
            .relaxation
            .corrected
            .iter()
            .map(|c| (c.original.as_str(), c.corrected.as_str()))
            .collect();
        let want: Vec<(&str, &str)> = steps[hit_step]
            .corrected
            .iter()
            .map(|(o, c)| (o.as_str(), c.as_str()))
            .collect();
        if !want.is_empty() {
            cover("corrected".to_owned());
        }
        prop_assert_eq!(corrected, want, "{}", what());
        prop_assert_eq!(
            &relaxed.relaxation.original,
            &text.map(Text::render),
            "{}",
            what()
        );
        prop_assert_eq!(
            &relaxed.relaxation.effective,
            &steps[hit_step].effective,
            "step {} of {}",
            hit_step,
            what()
        );
        if let Some(t) = text {
            reference.cover_split(t, &steps, hit_step);
            Reference::cover_stopwords(t, &steps, hit_step);
        }
        // Text with an OR group (ROADMAP 10.1.70): each step that found a hit, and the hit step's corrections of an
        // operand, which the comparisons above held to the reference's.
        if text.is_some_and(Text::has_group) {
            for s in &steps {
                if s.matches.as_ref().is_some_and(|m| !m.is_empty()) {
                    let applied = if s.applied.is_empty() {
                        "exact"
                    } else {
                        &s.applied
                    };
                    cover(format!("or {applied} hit"));
                }
            }
            if steps[hit_step].or_corrected {
                cover("or operand corrected".to_owned());
            }
        }
        // Step order first, each step's hits its reference matches, within the tolerance, in the reference order.
        prop_assert!(relaxed.hits.windows(2).all(|w| w[0].step <= w[1].step));
        let none = BTreeMap::new();
        for (i, step) in steps.iter().enumerate() {
            let matches = step.matches.as_ref().unwrap_or(&none);
            let hits: Vec<_> = relaxed.hits.iter().filter(|h| h.step == i).collect();
            for h in &hits {
                prop_assert_eq!(h.level, step.level);
            }
            let ids: Vec<&str> = {
                let mut ids: Vec<&str> = hits.iter().map(|h| h.hit.document.id()).collect();
                ids.sort_unstable();
                ids
            };
            prop_assert_eq!(
                ids,
                matches.keys().map(String::as_str).collect::<Vec<_>>(),
                "step {} ({}) of {}",
                i,
                step.applied,
                what()
            );
            let scores: Vec<Scored> = hits.iter().map(|h| matches[h.hit.document.id()]).collect();
            for (h, scored) in hits.iter().zip(&scores) {
                prop_assert!(
                    (h.hit.score - scored.score).abs() <= scored.tolerance(),
                    "step {} ({}): {} vs reference {:?} for {}",
                    i,
                    step.applied,
                    h.hit.score,
                    scored,
                    what()
                );
            }
            for (a, above) in scores.iter().enumerate() {
                for below in scores.iter().skip(a + 1) {
                    let tolerance = 2.0 * above.tolerance().max(below.tolerance());
                    prop_assert!(
                        above.score >= below.score - tolerance,
                        "step {} out of order for {}",
                        i,
                        what()
                    );
                }
            }
            // Within a step, as in a plain search: score descending, ties by segment order (memtable last), then
            // docid (SPEC §7.3). L5 ranks by its static rank, the hit's score (0 for every hit without one of weight
            // above 0), then by recency: the memtable first, then segments and docids descending.
            let l5 = step.level == RelaxLevel::Fallback;
            for pair in hits.windows(2) {
                let (a, b) = (&pair[0].hit, &pair[1].hit);
                prop_assert!(
                    a.score > b.score
                        || l5 && a.score == b.score && order(a.location) > order(b.location)
                        || !l5 && a.score == b.score && order(a.location) < order(b.location),
                    "step {}: {:?} before {:?}",
                    i,
                    (a.location, a.score),
                    (b.location, b.score)
                );
            }
            // Invariant 7. L5's hits score the reference's static rank, bit for bit, in the reference's order, which
            // reads no location of the engine's: the static rank, then the document written last.
            if l5 {
                let found: Vec<&str> = hits.iter().map(|h| h.hit.document.id()).collect();
                let want = reference.fallback_order(matches.keys());
                prop_assert_eq!(&found, &want, "L5's order for {}", what());
                for h in &hits {
                    let (contribution, _) = (reference.static_rank)(h.hit.document.id());
                    prop_assert_eq!(h.hit.score.to_bits(), contribution.to_bits());
                    prop_assert!(reference.weighted || h.hit.score.to_bits() == 0);
                }
                reference.cover_fallback(&want);
            }
            // Each hit's explanation (SPEC §7.7): a `relaxed` node of its step around the step's tree, which is
            // `static_rank` at L5 and the query's tree elsewhere, around its static rank when the collection has one.
            for h in &hits {
                let id = h.hit.document.id();
                let Some(Explanation::Relaxed(wrapped)) = h.hit.explanation.as_ref() else {
                    prop_assert!(false, "not a relaxed node: {:?}", h.hit.explanation);
                    continue;
                };
                prop_assert_eq!((wrapped.level, wrapped.step), (step.level, i));
                let applied = (i > 0).then_some(step.applied.as_str());
                prop_assert_eq!(wrapped.applied.as_deref(), applied);
                prop_assert_eq!(wrapped.explanation.score().to_bits(), h.hit.score.to_bits());
                let (contribution, value) = (reference.static_rank)(id);
                if l5 {
                    let Explanation::StaticRank { score, value: read } = &*wrapped.explanation
                    else {
                        prop_assert!(false, "L5 explained as {:?}", wrapped.explanation);
                        continue;
                    };
                    prop_assert_eq!(score.to_bits(), contribution.to_bits());
                    // The value the static rank came from (SPEC §7.7): the document's, bit for bit, under a static
                    // rank of weight above 0, and none otherwise. A weight of 0 is no static rank to L5, which then
                    // ranks by recency and reads no value (§7.6), as it is none to a query's hit, which has no
                    // `with_static_rank` node (§7.7): the node states none, also for a document that has a value.
                    let stated = value.filter(|_| reference.weighted);
                    prop_assert_eq!(
                        read.map(f64::to_bits),
                        stated.map(f64::to_bits),
                        "L5's value for {} at weight above 0: {}",
                        id,
                        reference.weighted
                    );
                    if value.is_some() && !reference.weighted {
                        cover("fallback value not stated at weight 0".to_owned());
                    }
                    cover_rank_edges(reference.rank, reference.live[id].rank, L5_NODE);
                } else {
                    let rank = (contribution, value);
                    let tree = check_static_rank(&wrapped.explanation, rank, reference.weighted)?;
                    let nested = matches!(tree, Explanation::StaticRank { .. });
                    prop_assert!(!nested, "L5's node at another step: {:?}", tree);
                    // The query's part alone, at the query's own tolerance (invariants 1 and 7).
                    check_query_score(tree, matches[id])?;
                    cover_rank_edges(reference.rank, reference.live[id].rank, QUERY_NODE);
                }
            }
        }
        let whole: Vec<SearchHit> = relaxed.hits.iter().map(|h| h.hit.clone()).collect();
        if let (1, Some(plain)) = (steps.len(), plain) {
            // L0 alone ranks as a plain search under the default plan (no proximity).
            prop_assert_eq!(bits(&whole), bits(plain));
        }
        // At every step: a page of `k` is the first `k` of the whole ranking, and the page after its last cursor
        // the next `k` (SPEC §7.6: the pages of one query are slices of one ranking).
        let page = SearchRequest {
            limit: case.k,
            ..SearchRequest::default()
        };
        let first = search_relaxed(views, engine, &page, &relax, &exec);
        let first_hits: Vec<SearchHit> = first.hits.iter().map(|h| h.hit.clone()).collect();
        prop_assert_eq!(
            &bits(&first_hits)[..],
            &bits(&whole)[..case.k.min(whole.len())]
        );
        prop_assert_eq!(&first.relaxation, &relaxed.relaxation);
        if let Some(last) = first.hits.last() {
            let next = SearchRequest {
                limit: case.k,
                search_after: Some(last.cursor()),
                ..SearchRequest::default()
            };
            let second = search_relaxed(views, engine, &next, &relax, &exec);
            prop_assert_eq!(&second.relaxation, &first.relaxation);
            let hits: Vec<SearchHit> = second.hits.into_iter().map(|h| h.hit).collect();
            let end = (first_hits.len() + case.k).min(whole.len());
            prop_assert_eq!(bits(&hits), bits(&whole[first_hits.len()..end]));
        }
    }
    Ok(())
}

/// The reference's score of a query for the live document of an id, `None` when it does not match.
type Eval<'a> = dyn Fn(&RefQuery, &str) -> Option<Scored> + 'a;

/// The reference cascade's view of a collection (SPEC §7.6): its statistics, its live documents, how the reference
/// scores a query for one of them (filters selecting by its values), the `max_expansions` and `max_terms` limits the
/// steps after L0 are held to (SPEC §7.1.3; the other limits the defaults), and the runs of user text L1 expands.
struct Reference<'a> {
    schema: &'a CollectionSchema,
    corpus: &'a Corpus,
    params: &'a Params,
    live: &'a BTreeMap<String, Values>,
    eval: &'a Eval<'a>,
    /// The static rank of the live document of an id (invariant 7; SPEC §6.2.3): its contribution, which is what L5
    /// scores and orders its hits by, and the value it read. `(0, None)` without a static rank.
    static_rank: &'a dyn Fn(&str) -> (f64, Option<f64>),
    /// The collection's static rank, when it has one: what [`cover_rank_edges`] reads a hit's edges by.
    rank: Option<Rank>,
    /// Whether the collection has a static rank of weight above 0: every hit of a query then adds its contribution,
    /// and L5 ranks by it; otherwise nothing is added and L5 ranks by recency alone (SPEC §7.2, §7.6).
    weighted: bool,
    /// When each id was last written ([`Model::written`]): of two live documents, the greater is the more recent.
    written: &'a BTreeMap<String, u64>,
    max_expansions: usize,
    max_terms: usize,
    runs: &'a [RefRun],
}

/// A run of user text that is a synonym term (SPEC §6.3.2): the clauses it covers (indexes into [`Text::clauses`]),
/// its alternatives compiled, and whether the compilation's bound left some out.
#[derive(Debug)]
struct RefRun {
    clauses: Range<usize>,
    alternatives: Vec<RefQuery>,
    cut: bool,
}

/// SPEC §6.3.2's runs of `text` over the default fields `title` and `body`, in each maximal stretch of required words
/// (which an excluded word ends). Each field scans its own analysis ([`analyze`]: `whitespace`, `standard-stop`) of the
/// groups and of the words ([`reference::synonyms::field_matches`]), the fields' matches merge
/// ([`reference::synonyms::merge`]: the union of the same clauses' alternatives in group then term order, a later
/// field's match that overlaps them otherwise dropped), each alternative compiles as the quoted phrase `"<term>"` would
/// ([`quoted`]), each once and none the run's own query (its clauses' parts), and the compilation keeps at most
/// `max_terms − 2 · n` of them (`(max_terms, n)` its limit and its query's terms, [`reference::synonyms::bound`]).
/// Covers each way the two analyses tell the runs apart ([`cover_fields`]).
fn reference_runs(
    text: &Text,
    groups: &[Vec<String>],
    params: &Params,
    fields: &[FieldId; 4],
    (max_terms, n): (usize, usize),
) -> Vec<RefRun> {
    let order = default_fields(fields);
    let synonyms = order.map(|f| reference::synonyms::Synonyms::new(groups, &|s| tokens(f, s)));
    let parts = text.parts(params, fields);
    let mut runs: Vec<(Range<usize>, usize, Vec<RefQuery>)> = Vec::new();
    let mut start = 0;
    // A stretch is of required words outside any OR group: an excluded clause, a phrase, a `field:` clause, a group
    // (also one of one operand left) and a clause that compiles to nothing (`""`, `-""`) end it; a stray `OR` is no
    // clause (ROADMAP 10.1.70).
    let n_clauses = text.clauses.len();
    while start < n_clauses {
        if text.clauses[start].run_word().is_none() {
            start += 1;
            continue;
        }
        let end = (start + 1..n_clauses)
            .find(|&i| text.clauses[i].run_word().is_none() || text.clauses[i].ends_run_before())
            .unwrap_or(n_clauses);
        let words: Vec<&str> = text.clauses[start..end]
            .iter()
            .filter_map(TextClause::run_word)
            .collect();
        let per_field: Vec<_> = order
            .iter()
            .zip(&synonyms)
            .map(|(&f, s)| reference::synonyms::field_matches(s, &words, &|w| tokens(f, w)))
            .collect();
        cover_fields(&per_field);
        // A match in `body` over a stopword inside it: its term's gap lined up with the text's (ROADMAP 8.1.25).
        for (&f, matches) in order.iter().zip(&per_field) {
            let gap = |w: &&str| {
                let (tokens, took) = analyze_counted(f, w);
                tokens.len() < usize::try_from(took).unwrap()
            };
            if matches
                .iter()
                .any(|(range, _)| words[range.clone()].iter().any(gap))
            {
                cover("synonyms match across a stopword gap".to_owned());
            }
        }
        for (covered, terms) in reference::synonyms::merge(per_field) {
            let clauses = start + covered.start..start + covered.end;
            let mut own: Vec<RefQuery> = parts[clauses.clone()].concat();
            let own = if own.len() == 1 {
                own.remove(0)
            } else {
                RefQuery::Bool {
                    must: own,
                    should: Vec::new(),
                    must_not: Vec::new(),
                    filter: Vec::new(),
                    minimum_should_match: 0,
                }
            };
            if words[covered.clone()]
                .iter()
                .any(|w| analyze(BODY, w).len() > 1)
            {
                cover("synonyms run over a word of several tokens".to_owned());
            }
            let run_text = words[covered].join(" ");
            // Every term the fields report compiled, each once, none the run's own query; the run's share is of the
            // terms reported (at most 50), so one that compiles away still counts.
            let reported = terms.len().min(reference::synonyms::CAP);
            let mut alternatives: Vec<RefQuery> = Vec::new();
            for (_, t) in terms {
                // A term one field analyzes as it does the run's words and the other does not: the other field
                // reported it, as the field that reads it as the run cannot.
                let alike = order.map(|f| tokens(f, &t).0 == tokens(f, &run_text).0);
                if alike[0] != alike[1] {
                    cover("synonyms alike in one field only".to_owned());
                }
                let Some(q) = quoted(&t, &order, params) else {
                    continue;
                };
                if q == own {
                    continue;
                }
                // Each field reports a term once, and terms a field tells apart compile apart: a duplicate is a term
                // of one field's report compiled as another of the other field's.
                if alternatives.contains(&q) {
                    cover("synonyms duplicate across fields".to_owned());
                    continue;
                }
                alternatives.push(q);
            }
            // A run whose terms all compile away still takes its share, and is then no run (SPEC §6.3.2). Not reached
            // here: a term that compiles to the run's own query analyzes as the run in every field, so no field
            // reports it, and dropping duplicates keeps the first (`relax_synonyms` and the compiler's unit tests).
            runs.push((clauses, reported, alternatives));
        }
        start = end;
    }
    let lens: Vec<usize> = runs.iter().map(|r| r.1).collect();
    runs.into_iter()
        .zip(reference::synonyms::bound(&lens, max_terms, n))
        .filter(|((_, _, alternatives), _)| !alternatives.is_empty())
        .map(|((clauses, _, mut alternatives), keep)| {
            // Cut when the share left out an alternative the 50-cap keeps.
            let keep = keep.min(reference::synonyms::CAP);
            let cut = alternatives.len() > keep && keep < reference::synonyms::CAP;
            alternatives.truncate(keep);
            RefRun {
                clauses,
                alternatives,
                cut,
            }
        })
        .collect()
}

/// Coverage of how the default fields' matches (`per_field`, in field order) meet (SPEC §6.3.2): a match in one field
/// only, and kept; the same clauses matched in both, each reporting a place the other does not, and a later field's place
/// before an earlier field's; and a later field's match dropped for overlapping an earlier one's otherwise.
fn cover_fields(per_field: &[Vec<(Range<usize>, Vec<reference::synonyms::Alternative>)>]) {
    let [first, later] = per_field else {
        panic!("two default fields");
    };
    // A match the other field lacks and that is kept: a later field's overlapping an earlier one's is dropped.
    for (i, (mine, theirs)) in [(first, later), (later, first)].into_iter().enumerate() {
        for (range, _) in mine {
            let overlaps = |t: &&(Range<usize>, _)| t.0.start < range.end && range.start < t.0.end;
            if !theirs.iter().any(|t| t.0 == *range)
                && (i == 0 || !theirs.iter().any(|t| overlaps(&t)))
            {
                cover(format!(
                    "synonyms match in the {} field only",
                    ["first", "later"][i]
                ));
            }
        }
    }
    for (range, places) in later {
        let place = |a: &reference::synonyms::Alternative| a.0;
        if let Some((_, earlier)) = first.iter().find(|f| f.0 == *range) {
            let own: Vec<_> = places
                .iter()
                .map(place)
                .filter(|p| !earlier.iter().any(|e| e.0 == *p))
                .collect();
            if !own.is_empty() && earlier.iter().any(|e| !places.iter().any(|p| p.0 == e.0)) {
                cover("synonyms union of both fields".to_owned());
            }
            if own.iter().any(|p| earlier.iter().any(|e| *p < e.0)) {
                cover("synonyms later field's term first".to_owned());
            }
        } else if first
            .iter()
            .any(|f| f.0.start < range.end && range.start < f.0.end)
        {
            cover("synonyms overlap dropped".to_owned());
        }
    }
}

/// A step of the reference cascade: its query as searched (cut when the limits cut it), what it applied, its level,
/// its matches the earlier steps lack (`None` when skipped), and of user text its `effective` and `corrected`.
#[derive(Debug)]
struct RefStep {
    applied: String,
    level: RelaxLevel,
    matches: Option<BTreeMap<String, Scored>>,
    effective: Option<String>,
    corrected: Vec<(String, String)>,
    /// Whether a correction is of an operand of an OR group of two or more operands left (ROADMAP 10.1.70), for
    /// coverage.
    or_corrected: bool,
    /// The expansions the step as built needs beside the steps it excludes (SPEC §7.1.3): the `max_expansions` it fits
    /// uncut from (0 for L0).
    needs: usize,
}

/// A step a level built, before the limits hold it.
struct Built {
    query: RefQuery,
    applied: String,
    effective: Option<String>,
    corrected: Vec<(String, String)>,
    or_corrected: bool,
}

/// The query a level puts in place of a field's analyzed term: `(field, term, last)`, `last` for the last term.
type Leaf<'l> = dyn Fn(usize, &str, bool) -> Option<RefQuery> + 'l;

/// The fewest characters of a term L3 expands when it is not the last (SPEC §7.6).
const PREFIX_LEN: usize = 3;
/// The fewest characters of the last term L3 expands (SPEC §7.6, ROADMAP 8.1.20).
const LAST_PREFIX_LEN: usize = 2;

impl Reference<'_> {
    /// SPEC §7.6's cascade for `root` (of user `text`, or programmatic): L0, then the plan's `words` levels in cascade
    /// order (L1 `synonyms`, L2 `drop_terms`, L3 `prefix`, L4 `fuzzy`), L5 `fallback` and, `last_resort`, L6 `filters`. A level is built only
    /// while the hits found are fewer than `min_results`, and so is each of its steps. A step is held to the limit
    /// beside the earlier steps it excludes ([`Self::fit`], [`Self::fit_synonyms`]): as built, cut (`:cut`) or skipped (`:skipped`, not
    /// searched, excluded from none). A searched step's matches are the live documents it matches that no earlier
    /// step took.
    fn cascade(
        &self,
        root: &RefQuery,
        text: Option<&Text>,
        words: &[RelaxLevel],
        min_results: usize,
        last_resort: bool,
    ) -> Vec<RefStep> {
        let l0: BTreeMap<String, Scored> = self
            .live
            .keys()
            .filter_map(|id| (self.eval)(root, id).map(|s| (id.clone(), s)))
            .collect();
        let mut taken: BTreeSet<String> = l0.keys().cloned().collect();
        let mut steps = vec![RefStep {
            applied: String::new(),
            level: RelaxLevel::Exact,
            matches: Some(l0),
            effective: text.map(Text::effective),
            corrected: Vec::new(),
            or_corrected: false,
            needs: 0,
        }];
        // What the later steps exclude (SPEC §7.6, the cascade), each with its level: every step searched, except the
        // earlier steps of a nested level (L2, and L4 since ROADMAP 8.2.12) that its latest uncut step stands for, and
        // every step before an uncut L5, which stands for them all.
        let mut excluded = vec![(RelaxLevel::Exact, root.clone())];
        let mut levels = words.to_vec();
        levels.push(RelaxLevel::Fallback);
        if last_resort {
            levels.push(RelaxLevel::Filters);
        }
        'levels: for level in levels {
            if taken.len() >= min_results {
                break;
            }
            for built in self.level(level, root, text, &steps) {
                if taken.len() >= min_results {
                    break 'levels;
                }
                let needs = excluded.iter().map(|(_, q)| expansions(q)).sum::<usize>()
                    + expansions(&built.query);
                let fitted = if level == RelaxLevel::Synonyms {
                    self.fit_synonyms(root, text, &excluded, &steps[0])
                } else {
                    self.fit(&built.query, &excluded)
                };
                let Some((query, cut)) = fitted else {
                    steps.push(RefStep {
                        applied: format!("{}:skipped", built.applied),
                        level,
                        matches: None,
                        effective: None,
                        corrected: Vec::new(),
                        or_corrected: false,
                        needs,
                    });
                    continue;
                };
                // L5 scores no word: its step only selects, and a hit's score is its static rank alone (SPEC §7.2,
                // §7.6), not the step's query's score with the static rank added.
                let l5 = level == RelaxLevel::Fallback;
                let matches: BTreeMap<String, Scored> = self
                    .live
                    .keys()
                    .filter(|id| !taken.contains(*id))
                    .filter_map(|id| {
                        let scored = (self.eval)(&query, id)?;
                        let (contribution, _) = (self.static_rank)(id);
                        let scored = if l5 {
                            Scored::fallback(contribution)
                        } else {
                            scored
                        };
                        Some((id.clone(), scored))
                    })
                    .collect();
                taken.extend(matches.keys().cloned());
                // A cut step matches less than its level built, so it stands for no earlier step (SPEC §7.1.3).
                if !cut && matches!(level, RelaxLevel::DropTerms | RelaxLevel::Fuzzy) {
                    excluded.retain(|(l, _)| *l != level);
                }
                if !cut && level == RelaxLevel::Fallback {
                    excluded.clear();
                }
                excluded.push((level, query));
                steps.push(RefStep {
                    applied: if cut {
                        format!("{}:cut", built.applied)
                    } else {
                        built.applied
                    },
                    level,
                    matches: Some(matches),
                    effective: built.effective,
                    corrected: built.corrected,
                    or_corrected: built.or_corrected,
                    needs,
                });
            }
        }
        steps
    }

    /// L5's order of the documents `ids` (SPEC §7.6, ADR-0044): the static rank descending, then recency, the
    /// document written last first ([`Model::written`]). Without a static rank of weight above 0 every static rank is
    /// 0, and recency alone orders.
    fn fallback_order<'i>(&self, ids: impl Iterator<Item = &'i String>) -> Vec<&'i str> {
        let mut ids: Vec<&str> = ids.map(String::as_str).collect();
        ids.sort_by(|a, b| {
            let (rank_a, rank_b) = ((self.static_rank)(a).0, (self.static_rank)(b).0);
            rank_b
                .total_cmp(&rank_a)
                .then_with(|| self.written[*b].cmp(&self.written[*a]))
        });
        ids
    }

    /// Coverage of L5's order (invariant 7), for its hits in order: by recency alone, without a static rank or with
    /// one of weight 0; by a static rank that put an older document above a more recent one; and equal static ranks,
    /// above 0 too, which recency ordered.
    fn cover_fallback(&self, ordered: &[&str]) {
        if ordered.is_empty() {
            return;
        }
        if !self.weighted {
            cover("fallback hit by recency".to_owned());
            if self.schema.ranking().static_rank.is_some() {
                cover("fallback hit by recency at weight 0".to_owned());
            }
            return;
        }
        cover("fallback hit by static rank".to_owned());
        for pair in ordered.windows(2) {
            let (above, below) = ((self.static_rank)(pair[0]).0, (self.static_rank)(pair[1]).0);
            if above > below && self.written[pair[0]] < self.written[pair[1]] {
                cover("fallback static rank above a more recent document".to_owned());
            }
            if above == below {
                cover("fallback equal static ranks by recency".to_owned());
                if above > 0.0 {
                    cover("fallback equal static ranks above 0 by recency".to_owned());
                }
            }
        }
    }

    /// The steps `level` builds for `root` once the cascade reaches it, after `steps` (SPEC §7.6).
    fn level(
        &self,
        level: RelaxLevel,
        root: &RefQuery,
        text: Option<&Text>,
        steps: &[RefStep],
    ) -> Vec<Built> {
        let l0_text = || text.map(Text::effective);
        let built = |query, applied: &str, effective| Built {
            query,
            applied: applied.to_owned(),
            effective,
            corrected: Vec::new(),
            or_corrected: false,
        };
        match level {
            // One step of user text with a run (SPEC §7.6 L1), its `effective` L0's; the limits hold it apart
            // ([`Self::fit_synonyms`]).
            RelaxLevel::Synonyms => match text {
                Some(t) if !self.runs.is_empty() => {
                    let all: Vec<usize> = self.runs.iter().map(|r| r.alternatives.len()).collect();
                    vec![built(
                        self.synonyms_step(root, t, &all),
                        "synonyms",
                        l0_text(),
                    )]
                }
                _ => Vec::new(),
            },
            RelaxLevel::DropTerms => drop_terms_steps(root)
                .into_iter()
                .map(|(q, applied, k)| {
                    let effective = text.map(|t| self.drop_terms_effective(t, k));
                    built(q, &applied, effective)
                })
                .collect(),
            RelaxLevel::Prefix => {
                let prefix = |field: usize, term: &str| RefQuery::Prefix {
                    field,
                    prefix: term.to_owned(),
                    max_expansions: 50,
                    weight: self.params[field].0,
                };
                let every = |f: usize, t: &str, last: bool| {
                    let len = t.chars().count();
                    if last && len < LAST_PREFIX_LEN {
                        cover("prefix last term of one character kept".to_owned());
                    }
                    (last && len >= LAST_PREFIX_LEN || len >= PREFIX_LEN).then(|| prefix(f, t))
                };
                let Some(full) = self.rewrite_root(root, text, &every) else {
                    return Vec::new();
                };
                // The tier step `prefix:last` (ROADMAP 8.2.7): unless L2's last rung was built and not skipped.
                let dropped = steps
                    .iter()
                    .rfind(|s| s.level == RelaxLevel::DropTerms)
                    .is_some_and(|s| s.matches.is_some());
                let last = |f: usize, t: &str, last: bool| {
                    (last && t.chars().count() >= LAST_PREFIX_LEN).then(|| prefix(f, t))
                };
                let mut out = Vec::new();
                if !dropped
                    && let Some(tier) = self.rewrite_root(root, text, &last)
                    && tier != full
                {
                    out.push(built(tier, "prefix:last", l0_text()));
                }
                out.push(built(full, "prefix", l0_text()));
                out
            }
            RelaxLevel::Fuzzy => {
                let Some(full) = self.rewrite_root(root, text, &|f, t, _| self.fuzzy(f, t, 2))
                else {
                    return Vec::new();
                };
                // The tier step `fuzzy:1` (ROADMAP 8.2.7) when a term may take two edits.
                let mut out = Vec::new();
                if let Some(near) = self.rewrite_root(root, text, &|f, t, _| self.fuzzy(f, t, 1))
                    && near != full
                {
                    out.push(self.fuzzy_step(near, "fuzzy:1", text, 1));
                }
                out.push(self.fuzzy_step(full, "fuzzy", text, 2));
                out
            }
            RelaxLevel::Fallback => {
                let excluded = text.map(|t| {
                    t.sources()
                        .into_iter()
                        .zip(&t.clauses)
                        .filter(|(_, c)| c.excluded)
                        .map(|(s, _)| s)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                reference_fallback(root)
                    .map(|q| built(q, "fallback", excluded))
                    .into_iter()
                    .collect()
            }
            RelaxLevel::Filters => reference_unfiltered(root)
                .map(|q| built(q, "filters", l0_text()))
                .into_iter()
                .collect(),
            other => panic!("no reference for {other:?}"),
        }
    }

    /// L4's `fuzzy` for `term` of `field` (SPEC §7.6): none below 4 characters, distance 1 up to 7 and 2 from 8, capped
    /// at `max`.
    fn fuzzy(&self, field: usize, term: &str, max: u8) -> Option<RefQuery> {
        let distance = match term.chars().count() {
            0..=3 => return None,
            4..=7 => 1,
            _ => 2,
        };
        Some(RefQuery::Fuzzy {
            field,
            term: term.to_owned(),
            distance: max.min(distance),
            max_expansions: 50,
            weight: self.params[field].0,
        })
    }

    /// An L4 step of user `text` (SPEC §7.6, ROADMAP 8.2.4.3): its corrections within distances capped at `max`, and
    /// `effective` L0's text with each corrected word replaced by its correction: a word clause whole, a word operand
    /// of an OR group inside its group's text (ROADMAP 10.1.70: `shoez OR boots` gives `shoes OR boots`), a correction
    /// that is exactly `OR` written `"OR"`.
    fn fuzzy_step(&self, query: RefQuery, applied: &str, text: Option<&Text>, max: u8) -> Built {
        let Some(text) = text else {
            return Built {
                query,
                applied: applied.to_owned(),
                effective: None,
                corrected: Vec::new(),
                or_corrected: false,
            };
        };
        let corrections = self.corrections(text, max);
        let effective = text
            .clauses
            .iter()
            .enumerate()
            .map(|(i, c)| {
                c.written_with(&|operand| {
                    let (.., corrected) =
                        corrections.iter().find(|r| r.0 == i && r.1 == operand)?;
                    Some(if corrected == "OR" {
                        "\"OR\"".to_owned()
                    } else {
                        corrected.clone()
                    })
                })
            })
            .collect::<Vec<_>>()
            .join(" ");
        Built {
            query,
            applied: applied.to_owned(),
            effective: Some(effective),
            or_corrected: corrections
                .iter()
                .any(|r| text.clauses[r.0].kind() == ClauseKind::Or),
            corrected: corrections.into_iter().map(|(.., o, c)| (o, c)).collect(),
        }
    }

    /// The corrections of `text`'s words at distances capped at `max` (SPEC §7.6, ROADMAP 10.1.70), each with its
    /// clause's index and the operand's index in it, in text order: a required word of one part, one token over the
    /// default fields (not one they split apart), or such a word operand of an OR group (of a group of one operand left,
    /// that operand), no field of which holds its analyzed term (collection `df` 0), whose rewritten fields hold a term
    /// within its distance; its correction the term that field's `fuzzy` keeps first (the fewest edits, then the
    /// highest `df`, ties by bytes), the first by that order over the fields, ties to the field first in the
    /// `combined` (the schema's order). Phrases and `field:` clauses, also as operands, are not corrected.
    fn corrections(&self, text: &Text, max: u8) -> Vec<(usize, usize, String, String)> {
        let order = default_fields(&ids(self.schema));
        let mut out = Vec::new();
        for (i, c) in text.clauses.iter().enumerate() {
            if c.excluded {
                continue;
            }
            for (o, piece) in c.kept() {
                let Piece::Word(word) = piece else {
                    continue;
                };
                // A word of one part, one token over the default fields: its `combined` lists each field's term.
                let parts = piece.parts(&order, self.params);
                let [RefQuery::Combined(clauses)] = parts.as_slice() else {
                    continue;
                };
                if clauses.iter().any(|c| self.corpus.df(c.field, &c.term) > 0) {
                    continue;
                }
                // The first by the order a `fuzzy` keeps its terms in: the fewest edits, then the highest `df`.
                let mut best: Option<(usize, u64, String)> = None;
                for Clause { field, term, .. } in clauses {
                    let Some(RefQuery::Fuzzy { distance, .. }) = self.fuzzy(*field, term, max)
                    else {
                        continue;
                    };
                    if let Some((term, df, d)) =
                        self.corpus.fuzzy_terms(*field, term, distance, 1).pop()
                        && best
                            .as_ref()
                            .is_none_or(|(e, top, _)| d < *e || d == *e && df > *top)
                    {
                        best = Some((d, df, term));
                    }
                }
                if let Some((_, _, term)) = best {
                    out.push((i, o, word.clone(), term));
                }
            }
        }
        out
    }

    /// L2's weight of an OR group's part (SPEC §7.6, ROADMAP 10.1.70): as [`Self::weigh`] reads a `bool`, but its IDF
    /// the largest of its operands' that some document holds, when one does (a typo would otherwise lend the group the
    /// largest IDF).
    fn weigh_group(&self, q: &RefQuery) -> (bool, f64) {
        let RefQuery::Bool { should, .. } = q else {
            return self.weigh(q);
        };
        let held = should
            .iter()
            .map(|s| self.weigh(s))
            .filter(|w| !w.0)
            .map(|w| w.1)
            .reduce(f64::max);
        match held {
            Some(idf) => (false, idf),
            None => self.weigh(q),
        }
    }

    /// L2's `effective` for user text at count `k` (SPEC §7.6, ROADMAP 8.2.2.2): its `k` most important required
    /// clauses and every excluded one, in text order. A clause's term is its parts (several required together; an OR
    /// group one term, ROADMAP 10.1.70, weighed by [`Self::weigh_group`] and kept with its whole text), and a term no
    /// document holds is the least important ([`Self::weigh`]), then a stopword ([`TextClause::stopword`], ROADMAP
    /// 8.1.25), then a lower IDF, then a later position.
    fn drop_terms_effective(&self, text: &Text, k: usize) -> String {
        let parts = text.parts(self.params, &ids(self.schema));
        let mut required: Vec<(bool, bool, f64, usize)> = text
            .clauses
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.excluded)
            .map(|(i, c)| {
                // A clause of several parts is not reached here (see [`quoted`]): `drop_terms_steps` reads the root's
                // `must` entries as the terms, which are the clauses only while each has one part.
                let (none, idf) = match parts[i].as_slice() {
                    [one] if c.kind() == ClauseKind::Or => self.weigh_group(one),
                    [one] => self.weigh(one),
                    many => self.weigh(&all_of(many.to_vec())),
                };
                (none, c.stopword(), idf, i)
            })
            .collect();
        // Most important first.
        required.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(b.2.total_cmp(&a.2))
                .then(a.3.cmp(&b.3))
        });
        let kept: BTreeSet<usize> = required.iter().take(k).map(|r| r.3).collect();
        text.sources()
            .into_iter()
            .enumerate()
            .filter(|(i, _)| text.clauses[*i].excluded || kept.contains(i))
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Coverage of stopword clauses where the cascade's compared output reads them (ROADMAP 8.1.25): L2's hit step,
    /// whose `effective` drops a stopword before any other term a document holds (SPEC §7.6).
    fn cover_stopwords(text: &Text, steps: &[RefStep], hit_step: usize) {
        let stopwords = text
            .clauses
            .iter()
            .filter(|c| !c.excluded && c.stopword())
            .count();
        let required = text.clauses.iter().filter(|c| !c.excluded).count();
        if steps[hit_step].level == RelaxLevel::DropTerms && stopwords > 0 && required > stopwords {
            cover("drop_terms hit step over a stopword".to_owned());
        }
    }

    /// Coverage of a word the default fields split apart (SPEC §7.1.1) where the cascade's compared output reads it
    /// (ROADMAP 8.1.24): L2's hit step, whose `effective` the words' importance decides; an L3 step with hits whose
    /// last required clause is one (each field's last token its last term); and L4's hit step beside one whose tokens
    /// no document holds though one of them has a correction, which a word of one token would get (SPEC §7.6: a word
    /// of several tokens is neither corrected nor rewritten in `effective`).
    fn cover_split(&self, text: &Text, steps: &[RefStep], hit_step: usize) {
        let parts = text.parts(self.params, &ids(self.schema));
        let required: Vec<usize> = (0..text.clauses.len())
            .filter(|&i| !text.clauses[i].excluded)
            .collect();
        let split = |i: usize| {
            text.clauses[i].kind() == ClauseKind::Word
                && matches!(parts[i].as_slice(), [RefQuery::Bool { .. }])
        };
        let hit = &steps[hit_step];
        if hit.level == RelaxLevel::DropTerms && required.iter().any(|&i| split(i)) {
            cover("drop_terms hit step over a word the fields split apart".to_owned());
        }
        let found = |s: &RefStep| s.matches.as_ref().is_some_and(|m| !m.is_empty());
        if required.last().is_some_and(|&i| split(i))
            && steps
                .iter()
                .any(|s| s.level == RelaxLevel::Prefix && found(s))
        {
            cover("prefix hit over a last word the fields split apart".to_owned());
        }
        if hit.level == RelaxLevel::Fuzzy
            && required
                .iter()
                .any(|&i| split(i) && self.uncorrected(&parts[i][0]))
        {
            cover("fuzzy hit step beside a split word not corrected".to_owned());
        }
    }

    /// Whether no document holds any of `q`'s one-field terms and one of them has a term within its distance that
    /// some document holds: what a word of one token would be corrected to.
    fn uncorrected(&self, q: &RefQuery) -> bool {
        fn leaves<'q>(q: &'q RefQuery, out: &mut Vec<&'q Clause>) {
            match q {
                RefQuery::Combined(clauses) | RefQuery::Word(clauses) => out.extend(clauses),
                RefQuery::Bool { must, should, .. } => {
                    for c in must.iter().chain(should) {
                        leaves(c, out);
                    }
                }
                _ => {}
            }
        }
        let mut terms = Vec::new();
        leaves(q, &mut terms);
        terms.iter().all(|c| self.corpus.df(c.field, &c.term) == 0)
            && terms.iter().any(|c| {
                let Some(RefQuery::Fuzzy { distance, .. }) = self.fuzzy(c.field, &c.term, 2) else {
                    return false;
                };
                !self
                    .corpus
                    .fuzzy_terms(c.field, &c.term, distance, 1)
                    .is_empty()
            })
    }

    /// SPEC §7.6 L2's reading of a term `q`: whether it holds no document by the `df`s its IDF reads, and that IDF,
    /// over the search's statistics. A `term` or a `combined` holds none when every field's `df` is 0, and its IDF is of
    /// its largest `df`; a `phrase` holds none with a term of `df` 0, and its IDF is its terms' summed; a `bool` holds
    /// none with such a `must` clause or fewer other `should` clauses than it requires (its `minimum_should_match`, and
    /// at least one with no `must` or `filter` clause), and its IDF is its `must` clauses' summed plus the largest of
    /// its `should` clauses'; a `boost` or `constant_score` is its query's; an expansion and `match_all` have IDF 0.
    fn weigh(&self, q: &RefQuery) -> (bool, f64) {
        let n = self.corpus.n();
        match q {
            RefQuery::Word(clauses) | RefQuery::Combined(clauses) => {
                let df = clauses
                    .iter()
                    .map(|c| self.corpus.df(c.field, &c.term))
                    .max()
                    .unwrap_or(0);
                (df == 0, reference::search::idf(n, df))
            }
            RefQuery::Phrase { field, terms, .. } => {
                let dfs: Vec<u64> = terms.iter().map(|t| self.corpus.df(*field, &t.0)).collect();
                let idf = dfs.iter().map(|&df| reference::search::idf(n, df)).sum();
                (dfs.contains(&0), idf)
            }
            RefQuery::Bool {
                must,
                should,
                filter,
                minimum_should_match,
                ..
            } => {
                let must: Vec<(bool, f64)> = must.iter().map(|c| self.weigh(c)).collect();
                let should: Vec<(bool, f64)> = should.iter().map(|c| self.weigh(c)).collect();
                let requires = match *minimum_should_match {
                    0 if must.is_empty() && filter.is_empty() && !should.is_empty() => 1,
                    m => m,
                };
                let holding = should.iter().filter(|s| !s.0).count();
                let none = must.iter().any(|m| m.0) || holding < requires;
                let idf = must.iter().map(|m| m.1).sum::<f64>()
                    + should.iter().map(|s| s.1).fold(0.0, f64::max);
                (none, idf)
            }
            RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => self.weigh(inner),
            RefQuery::Prefix { .. } | RefQuery::Fuzzy { .. } | RefQuery::All => (false, 0.0),
        }
    }

    /// Whether `whole` (a step beside the steps it excludes) is within the limits other than `max_expansions` (SPEC
    /// §7.1.3): at most `max_terms` leaf terms ([`terms`]), and the default `max_clauses` and `max_depth`, which the
    /// engine's validation judges (the reference counts no nodes). The term count must be the engine's: its
    /// validation accepts exactly that many.
    fn within(&self, whole: &RefQuery) -> bool {
        let fields = ids(self.schema);
        let query = engine_query(whole, &fields);
        let at = |max_terms| {
            let limits = QueryLimits {
                max_terms,
                max_expansions: usize::MAX,
                ..QueryLimits::default()
            };
            query.validate(self.schema, &limits)
        };
        // Over the clauses or the depth, the step is skipped; invalid for another reason, it is an error (SPEC
        // §7.1.3), which no generated step is.
        match at(usize::MAX) {
            Ok(()) => {}
            Err(QueryError::TooManyClauses { .. } | QueryError::TooDeep { .. }) => return false,
            Err(e) => panic!("an invalid step: {e:?} in {whole:?}"),
        }
        let n = terms(whole);
        assert!(
            at(n).is_ok() && (n == 0 || at(n - 1).is_err()),
            "the reference counts {n} terms in {whole:?}"
        );
        n <= self.max_terms
    }

    /// `step` beside the steps it excludes, as the limits count it (SPEC §7.1.3).
    fn whole(step: RefQuery, excluded: &[(RelaxLevel, RefQuery)]) -> RefQuery {
        RefQuery::Bool {
            must: vec![step],
            should: Vec::new(),
            must_not: excluded.iter().map(|(_, q)| q.clone()).collect(),
            filter: Vec::new(),
            minimum_should_match: 0,
        }
    }

    /// `step` held to the limits beside the `excluded` steps (SPEC §7.1.3). Over the terms, clauses or depth, `None`
    /// (skipped): cutting expansions removes no term. Otherwise every `max_expansions` of the step and of the steps it
    /// excludes is counted, those under a `must_not` too. Within the limit, the step as built (`false`). Over it, the
    /// step's own `prefix`s and `fuzzy`s outside a `must_not` are cut ([`share`]) to the expansions left (`true`);
    /// `None` (skipped) when fewer are left than it has such queries.
    fn fit(
        &self,
        step: &RefQuery,
        excluded: &[(RelaxLevel, RefQuery)],
    ) -> Option<(RefQuery, bool)> {
        if !self.within(&Self::whole(step.clone(), excluded)) {
            return None;
        }
        let before: usize = excluded.iter().map(|(_, q)| expansions(q)).sum();
        let own = expansions(step);
        if before - credit(step, excluded) + own <= self.max_expansions {
            return Some((step.clone(), false));
        }
        // A cut that lowers a subsuming cap below the one it subsumes counts that one again: tried with the step's
        // credit as built, then with none.
        for credit in [credit(step, excluded), 0] {
            let mut cut = step.clone();
            let mut caps = Vec::new();
            cuttable(&mut cut, &mut caps);
            let fixed = own - caps.iter().map(|c| **c).sum::<usize>();
            let left = self
                .max_expansions
                .checked_sub(before - credit)?
                .checked_sub(fixed)?;
            if caps.is_empty() || caps.len() > left {
                return None;
            }
            share(&mut caps, left);
            if before - self::credit(&cut, excluded) + expansions(&cut) <= self.max_expansions {
                return Some((cut, true));
            }
        }
        None
    }

    /// L1's step held to the limits beside the `excluded` steps (SPEC §7.1.3, ROADMAP 8.1.13): with every alternative
    /// the compilation kept when it fits (cut, `true`, when the compilation left some out), else with each run's
    /// first alternatives as [`reference::synonyms::cut`] counts them (`true`), else `None` (skipped). The reference's
    /// own step, at every shared count of alternatives per run and at the cut's counts, matches each document `l0`
    /// matched (ROADMAP 8.1.18): a self-check of how it puts the runs in place. The engine's step is checked for the
    /// same by `relax::synonyms` in-crate, as no search can see it (L0's documents are excluded from L1's hits).
    fn fit_synonyms(
        &self,
        root: &RefQuery,
        text: Option<&Text>,
        excluded: &[(RelaxLevel, RefQuery)],
        l0: &RefStep,
    ) -> Option<(RefQuery, bool)> {
        let Some(text) = text else {
            panic!("L1 builds from user text alone");
        };
        let lens: Vec<usize> = self.runs.iter().map(|r| r.alternatives.len()).collect();
        let step = |counts: &[usize]| self.synonyms_step(root, text, counts);
        let l0 = l0.matches.as_ref().unwrap();
        let holds_l0 = |counts: &[usize]| {
            let q = step(counts);
            for id in l0.keys() {
                assert!(
                    (self.eval)(&q, id).is_some(),
                    "L1's step with {counts:?} alternatives misses {id}, which L0 matches: {q:?}"
                );
            }
        };
        let top = lens.iter().copied().max().unwrap_or(0);
        for c in 1..=top {
            holds_l0(&lens.iter().map(|&l| l.min(c)).collect::<Vec<_>>());
        }
        let fits = |counts: &[usize]| {
            let whole = Self::whole(step(counts), excluded);
            self.within(&whole) && expansions(&whole) <= self.max_expansions
        };
        if fits(&lens) {
            let compiled_cut = self.runs.iter().any(|r| r.cut);
            if compiled_cut {
                cover("synonyms compiled cut that fits".to_owned());
            }
            return Some((step(&lens), compiled_cut));
        }
        let (shared, counts) = reference::synonyms::cut(&lens, &fits)?;
        holds_l0(&counts);
        // The cut's second phase gave a list one more than the shared count.
        if counts.iter().any(|&c| c > shared) {
            cover("synonyms cut one more".to_owned());
        }
        Some((step(&counts), true))
    }

    /// L1's step for `root` of user `text` (SPEC §7.6): each run, with its first `counts` alternatives, required as
    /// `bool { should: [the run, its alternatives...] }` (the run its word, or a `bool` requiring its words) in place
    /// of its words in the root's `must`; L0's other required words, its excluded words and its filter as they are.
    /// A root of one word is that `bool` alone.
    fn synonyms_step(&self, root: &RefQuery, text: &Text, counts: &[usize]) -> RefQuery {
        let (must_not, filter) = match root {
            RefQuery::Bool {
                must_not, filter, ..
            } if !text.single(self.params, &ids(self.schema)) => (must_not.clone(), filter.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        // Each clause's parts in the root.
        let parts = text.parts(self.params, &ids(self.schema));
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.clauses.len() {
            if text.clauses[i].excluded {
                i += 1;
                continue;
            }
            let Some((run, &count)) = self
                .runs
                .iter()
                .zip(counts)
                .find(|(r, _)| r.clauses.start == i)
            else {
                out.extend(parts[i].iter().cloned());
                i += 1;
                continue;
            };
            let mut own: Vec<RefQuery> = parts[run.clauses.clone()].concat();
            let own = if own.len() == 1 {
                own.remove(0)
            } else {
                RefQuery::Bool {
                    must: own,
                    should: Vec::new(),
                    must_not: Vec::new(),
                    filter: Vec::new(),
                    minimum_should_match: 0,
                }
            };
            out.push(RefQuery::Bool {
                must: Vec::new(),
                should: std::iter::once(own)
                    .chain(run.alternatives[..count].iter().cloned())
                    .collect(),
                must_not: Vec::new(),
                filter: Vec::new(),
                minimum_should_match: 0,
            });
            i = run.clauses.end;
        }
        if out.len() == 1 && must_not.is_empty() && filter.is_empty() {
            return out.remove(0);
        }
        RefQuery::Bool {
            must: out,
            should: Vec::new(),
            must_not,
            filter,
            minimum_should_match: 0,
        }
    }

    /// L3's and L4's step for `root` (SPEC §7.6): of user `text`, its clauses' ([`Self::rewrite_text`]); of a
    /// programmatic query, the terms of a root `bool`'s `must` clauses rewritten by `leaf`, the last clause's last term
    /// the last term, or of a word alone (under `boost`s); `None` when no term is rewritten or a programmatic root
    /// `bool` has `should` clauses or a `minimum_should_match`.
    fn rewrite_root(
        &self,
        root: &RefQuery,
        text: Option<&Text>,
        leaf: &Leaf<'_>,
    ) -> Option<RefQuery> {
        if let Some(text) = text {
            return self.rewrite_text(root, text, leaf);
        }
        match root {
            RefQuery::Bool {
                should,
                minimum_should_match,
                ..
            } if !should.is_empty() || *minimum_should_match != 0 => None,
            RefQuery::Bool {
                must,
                should,
                must_not,
                filter,
                minimum_should_match,
            } => {
                let (must, changed) = self.rewrite_all(must, true, leaf);
                changed.then(|| RefQuery::Bool {
                    must,
                    should: should.clone(),
                    must_not: must_not.clone(),
                    filter: filter.clone(),
                    minimum_should_match: *minimum_should_match,
                })
            }
            other => self.rewrite(other, true, leaf),
        }
    }

    /// L3's and L4's step for user `text` compiled to `root` (SPEC §7.6, ROADMAP 10.1.70), read by its clauses, not by
    /// the query's shape: each required word clause's parts rewritten by `leaf` ([`Self::rewrite`]); each OR group's
    /// word operands in place, its phrase and `field:` operands exact, so it stays a group; phrases, `field:` clauses,
    /// excluded clauses and the filter as they are. The last term is the last part of the last required clause when
    /// that clause is a word, or of its last operand when it is a group whose last operand is a word (a group's
    /// `should` clauses are other words, not readings of one). One required part and nothing beside it is the step
    /// itself. `None` when no term is rewritten.
    fn rewrite_text(&self, root: &RefQuery, text: &Text, leaf: &Leaf<'_>) -> Option<RefQuery> {
        let fields = ids(self.schema);
        let order = default_fields(&fields);
        let last = text.clauses.iter().rposition(|c| !c.excluded);
        let mut must = Vec::new();
        let mut changed = false;
        for (i, c) in text.clauses.iter().enumerate() {
            if c.excluded {
                continue;
            }
            let parts = c.parts(&order, self.params);
            let n = parts.len();
            for (j, part) in parts.into_iter().enumerate() {
                let is_last = Some(i) == last && j + 1 == n;
                let rewritten = match c.kind() {
                    ClauseKind::Word => self.rewrite(&part, is_last, leaf),
                    ClauseKind::Or => {
                        let RefQuery::Bool {
                            must: none,
                            should,
                            must_not,
                            filter,
                            minimum_should_match,
                        } = &part
                        else {
                            panic!("an OR group's part is a `bool`: {part:?}");
                        };
                        let kept = c.kept();
                        let k = kept.len();
                        let mut any = false;
                        let should = should
                            .iter()
                            .zip(kept)
                            .enumerate()
                            .map(|(o, (s, (_, piece)))| {
                                let out = matches!(piece, Piece::Word(_))
                                    .then(|| self.rewrite(s, is_last && o + 1 == k, leaf))
                                    .flatten();
                                any |= out.is_some();
                                out.unwrap_or_else(|| s.clone())
                            })
                            .collect();
                        any.then(|| RefQuery::Bool {
                            must: none.clone(),
                            should,
                            must_not: must_not.clone(),
                            filter: filter.clone(),
                            minimum_should_match: *minimum_should_match,
                        })
                    }
                    _ => None,
                };
                changed |= rewritten.is_some();
                must.push(rewritten.unwrap_or(part));
            }
        }
        if !changed {
            return None;
        }
        if text.single(self.params, &fields) {
            return must.pop();
        }
        let RefQuery::Bool {
            must_not, filter, ..
        } = root
        else {
            panic!(
                "user text of several parts, or with a filter or an exclusion, is a `bool`: {root:?}"
            );
        };
        Some(RefQuery::Bool {
            must,
            should: Vec::new(),
            must_not: must_not.clone(),
            filter: filter.clone(),
            minimum_should_match: 0,
        })
    }

    /// `must` rewritten, its last clause holding the last term when `last`; whether any changed.
    fn rewrite_all(&self, must: &[RefQuery], last: bool, leaf: &Leaf<'_>) -> (Vec<RefQuery>, bool) {
        let n = must.len();
        let mut changed = false;
        let out = must
            .iter()
            .enumerate()
            .map(|(i, c)| match self.rewrite(c, last && i + 1 == n, leaf) {
                Some(q) => {
                    changed = true;
                    q
                }
                None => c.clone(),
            })
            .collect();
        (out, changed)
    }

    /// `q` with its words' terms rewritten (SPEC §7.6 L3): a word's text fields by `leaf`, a `combined` then a `bool`
    /// of `should` clauses, its exact fields as one word and each rewritten field's query, under a `boost` of the
    /// field's weight over its schema boost when they differ; within a `bool` its `must` and `should` clauses (the
    /// last `must` clause and every `should` clause holding the last term of a last `q`), and under a `boost`.
    /// Phrases, `must_not`, filters, expansions, `match_all` and `constant_score` stay as they are.
    ///
    /// A `combined` left with one `should` clause is that clause (SPEC §7.6 L3: a one-field `combined`, as of a word the
    /// fields split apart, becomes its expansion). One detail follows the engine (`relax/words.rs`), not a SPEC rule,
    /// and these generators never reach it: an empty term is kept exact.
    fn rewrite(&self, q: &RefQuery, last: bool, leaf: &Leaf<'_>) -> Option<RefQuery> {
        let open = |c: &Clause| {
            (c.field != TAG && !c.term.is_empty()).then(|| leaf(c.field, &c.term, last))?
        };
        match q {
            RefQuery::Word(clauses) | RefQuery::Combined(clauses) if clauses.len() == 1 => {
                open(&clauses[0])
            }
            RefQuery::Word(clauses) | RefQuery::Combined(clauses) => {
                let mut exact = Vec::new();
                let mut should = Vec::new();
                for c in clauses {
                    match open(c) {
                        Some(q) => {
                            let ratio = (c.weight / self.params[c.field].0)
                                .clamp(f64::from_bits(1), 1000.0);
                            should.push(if ratio == 1.0 {
                                q
                            } else {
                                RefQuery::Boost(Box::new(q), ratio)
                            });
                        }
                        None => exact.push(c.clone()),
                    }
                }
                if should.is_empty() {
                    return None;
                }
                if !exact.is_empty() {
                    should.insert(0, RefQuery::Word(exact));
                }
                Some(if should.len() == 1 {
                    should.remove(0)
                } else {
                    RefQuery::Bool {
                        must: Vec::new(),
                        should,
                        must_not: Vec::new(),
                        filter: Vec::new(),
                        minimum_should_match: 0,
                    }
                })
            }
            RefQuery::Bool {
                must,
                should,
                must_not,
                filter,
                minimum_should_match,
            } => {
                let (must, mut changed) = self.rewrite_all(must, last, leaf);
                let should = should
                    .iter()
                    .map(|c| match self.rewrite(c, last, leaf) {
                        Some(q) => {
                            changed = true;
                            q
                        }
                        None => c.clone(),
                    })
                    .collect();
                changed.then(|| RefQuery::Bool {
                    must,
                    should,
                    must_not: must_not.clone(),
                    filter: filter.clone(),
                    minimum_should_match: *minimum_should_match,
                })
            }
            RefQuery::Boost(inner, boost) => self
                .rewrite(inner, last, leaf)
                .map(|q| RefQuery::Boost(Box::new(q), *boost)),
            _ => None,
        }
    }
}

/// The `max_expansions` of every `prefix` and `fuzzy` in `q`, under a `must_not` too, summed (SPEC §7.1.3).
fn expansions(q: &RefQuery) -> usize {
    match q {
        RefQuery::Prefix { max_expansions, .. } | RefQuery::Fuzzy { max_expansions, .. } => {
            *max_expansions
        }
        RefQuery::Bool {
            must,
            should,
            must_not,
            ..
        } => must
            .iter()
            .chain(should)
            .chain(must_not)
            .map(expansions)
            .sum(),
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => expansions(inner),
        RefQuery::Word(_) | RefQuery::Combined(_) | RefQuery::Phrase { .. } | RefQuery::All => 0,
    }
}

/// A `prefix` (distance 0) or `fuzzy` of `q` by what decides its terms (SPEC §7.1): whether it is a `fuzzy`, its
/// field, bytes, distance and `max_expansions`.
type Expanded = (bool, usize, String, u8, usize);

/// Every `prefix` and `fuzzy` of `q`, those under a `must_not` too when `negated`.
fn expanded(q: &RefQuery, negated: bool, out: &mut Vec<Expanded>) {
    match q {
        RefQuery::Prefix {
            field,
            prefix,
            max_expansions,
            ..
        } => out.push((false, *field, prefix.clone(), 0, *max_expansions)),
        RefQuery::Fuzzy {
            field,
            term,
            distance,
            max_expansions,
            ..
        } => out.push((true, *field, term.clone(), *distance, *max_expansions)),
        RefQuery::Bool {
            must,
            should,
            must_not,
            ..
        } => {
            for c in must.iter().chain(should) {
                expanded(c, negated, out);
            }
            if negated {
                for c in must_not {
                    expanded(c, negated, out);
                }
            }
        }
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => expanded(inner, negated, out),
        RefQuery::Word(_) | RefQuery::Combined(_) | RefQuery::Phrase { .. } | RefQuery::All => {}
    }
}

/// The expansions of the `excluded` steps that `step`'s own subsume, which count once (SPEC §7.1.3, ROADMAP 8.2.12):
/// an excluded `prefix` the step holds with as many expansions or more, an excluded `fuzzy` of a term the step holds a
/// `fuzzy` of at a distance and with expansions at least its own (a `fuzzy` keeps the fewest edits first, so its
/// terms are among the step's). Its `max_expansions` summed.
fn credit(step: &RefQuery, excluded: &[(RelaxLevel, RefQuery)]) -> usize {
    let mut own = Vec::new();
    expanded(step, false, &mut own);
    let mut out = Vec::new();
    for (_, q) in excluded {
        expanded(q, true, &mut out);
    }
    out.iter()
        .filter(|(f, field, bytes, d, cap)| {
            own.iter().any(|(of, ofield, obytes, od, ocap)| {
                of == f && ofield == field && obytes == bytes && d <= od && cap <= ocap
            })
        })
        .map(|e| e.4)
        .sum()
}

/// SPEC §7.1.3's `max_terms` count of `q`: per field of a word (a `term` or `combined`), per `prefix` and `fuzzy`, per
/// `phrase` term, and per filter value ([`filter_terms`]).
fn terms(q: &RefQuery) -> usize {
    match q {
        RefQuery::Word(clauses) | RefQuery::Combined(clauses) => clauses.len(),
        RefQuery::Phrase { terms, .. } => terms.len(),
        RefQuery::Prefix { .. } | RefQuery::Fuzzy { .. } => 1,
        RefQuery::Bool {
            must,
            should,
            must_not,
            filter,
            ..
        } => {
            must.iter()
                .chain(should)
                .chain(must_not)
                .map(terms)
                .sum::<usize>()
                + filter.iter().map(filter_terms).sum::<usize>()
        }
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => terms(inner),
        RefQuery::All => 0,
    }
}

/// A filter's values as `max_terms` counts them (SPEC §7.1.3): a `term`'s one, a `terms`' each, a `range`'s bounds.
fn filter_terms(f: &Filter) -> usize {
    match f {
        Filter::Term { .. } => 1,
        Filter::Terms { values, .. } => values.len(),
        Filter::Range { lower, upper, .. } => [lower, upper]
            .iter()
            .filter(|b| !matches!(b, Bound::Unbounded))
            .count(),
        Filter::Exists { .. } => 0,
        Filter::And(fs) | Filter::Or(fs) => fs.iter().map(filter_terms).sum(),
        Filter::Not(inner) => filter_terms(inner),
        other => panic!("not a filter the suite generates: {other:?}"),
    }
}

/// The `max_expansions` a cut may lower in `q` (SPEC §7.1.3), in query order: depth first, a `bool`'s `must` clauses
/// before its `should` clauses; not those under a `must_not`, which would exclude less.
fn cuttable<'q>(q: &'q mut RefQuery, caps: &mut Vec<&'q mut usize>) {
    match q {
        RefQuery::Prefix { max_expansions, .. } | RefQuery::Fuzzy { max_expansions, .. } => {
            caps.push(max_expansions);
        }
        RefQuery::Bool { must, should, .. } => {
            for c in must.iter_mut().chain(should.iter_mut()) {
                cuttable(c, caps);
            }
        }
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => cuttable(inner, caps),
        RefQuery::Word(_) | RefQuery::Combined(_) | RefQuery::Phrase { .. } | RefQuery::All => {}
    }
}

/// SPEC §7.1.3's cut of `caps` to sum to `left`, at least 1 each: each becomes the smaller of its own and the highest
/// shared count whose sum fits, and the expansions that count leaves go one each, in query order, to those it lowered.
fn share(caps: &mut [&mut usize], left: usize) {
    let sum =
        |caps: &[&mut usize], level: usize| caps.iter().map(|c| (**c).min(level)).sum::<usize>();
    let mut level = caps.iter().map(|c| **c).max().unwrap_or(1);
    while sum(caps, level) > left {
        level -= 1;
    }
    let mut rest = left - sum(caps, level);
    for cap in caps.iter_mut() {
        if **cap > level {
            **cap = level;
            if rest > 0 {
                **cap += 1;
                rest -= 1;
            }
        }
    }
}

/// L2 `drop_terms`' steps for reference query `q` (SPEC §7.6), each with what it applied and its count: over the
/// `must` clauses of a root `bool` without `should` or a `minimum_should_match`, `minimum_should_match` of them at 75%
/// and 50% of the `n` terms (`max(1, ⌊p · n / 100⌋)`) and at 1, each count once and below L0's `n`, with the root's
/// `must_not` and `filter` (filters are not relaxed, ROADMAP 8.1.15). A query whose filter wraps it (`must: [query]`)
/// has one term. Written from the SPEC, not from the engine's ladder.
fn drop_terms_steps(q: &RefQuery) -> Vec<(RefQuery, String, usize)> {
    let mut steps = Vec::new();
    let RefQuery::Bool {
        must,
        should,
        must_not,
        filter,
        minimum_should_match: 0,
    } = q
    else {
        return steps;
    };
    // A `must` clause that holds a filter is not a term to drop (ROADMAP 8.2.13): no step.
    if !should.is_empty() || must.iter().any(holds_filter) {
        return steps;
    }
    let n = must.len();
    let mut previous = n;
    for (label, count) in [
        ("75%", (n * 75 / 100).max(1)),
        ("50%", (n * 50 / 100).max(1)),
        ("1", 1),
    ] {
        if count == previous || n < 2 {
            continue;
        }
        previous = count;
        let step = RefQuery::Bool {
            must: Vec::new(),
            should: must.clone(),
            must_not: must_not.clone(),
            filter: filter.clone(),
            minimum_should_match: count,
        };
        steps.push((step, format!("drop_terms:{label}"), count));
    }
    steps
}

/// L5 `fallback`'s step as SPEC §7.6 builds it from `q`: `match_all` beside the root `bool`'s `must_not` and `filter`,
/// so excluded clauses stay excluded and filters are not relaxed; `match_all` alone without either, or for a root of
/// another kind. `None` when a clause it drops (the root's `must` and `should`, or a root of another kind) holds a
/// filter, which `match_all` would not apply (ROADMAP 8.2.13).
fn reference_fallback(q: &RefQuery) -> Option<RefQuery> {
    match q {
        RefQuery::Bool { must, should, .. } if must.iter().chain(should).any(holds_filter) => None,
        RefQuery::Bool {
            must_not, filter, ..
        } if !must_not.is_empty() || !filter.is_empty() => Some(RefQuery::Bool {
            must: vec![RefQuery::All],
            should: Vec::new(),
            must_not: must_not.clone(),
            filter: filter.clone(),
            minimum_should_match: 0,
        }),
        RefQuery::Bool { .. } => Some(RefQuery::All),
        other => (!holds_filter(other)).then_some(RefQuery::All),
    }
}

/// Whether `q` holds a filter at any depth (its `must_not` included).
fn holds_filter(q: &RefQuery) -> bool {
    match q {
        RefQuery::Bool {
            must,
            should,
            must_not,
            filter,
            ..
        } => !filter.is_empty() || must.iter().chain(should).chain(must_not).any(holds_filter),
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => holds_filter(inner),
        _ => false,
    }
}

/// L6 `filters`' step as SPEC §7.6 builds it from a programmatic `q` (ROADMAP 8.2.6, 8.1.15): its root `bool` without
/// its filters, every other clause as it is; `None` when the root has no filter, is not a `bool`, or searches no word.
fn reference_unfiltered(q: &RefQuery) -> Option<RefQuery> {
    let RefQuery::Bool {
        must,
        should,
        must_not,
        filter,
        minimum_should_match,
    } = q
    else {
        return None;
    };
    let words = must.iter().any(searches_word) || should.iter().any(searches_word);
    (words && !filter.is_empty()).then(|| RefQuery::Bool {
        must: must.clone(),
        should: should.clone(),
        must_not: must_not.clone(),
        filter: Vec::new(),
        minimum_should_match: *minimum_should_match,
    })
}

/// Whether `q` searches a word (SPEC §7.6): a word, a phrase or an expansion, or a `bool`, `boost` or `constant_score` holding one in
/// `must` or `should`. `match_all`, an empty `bool` and exclusions alone do not.
fn searches_word(q: &RefQuery) -> bool {
    match q {
        RefQuery::Word(_)
        | RefQuery::Combined(_)
        | RefQuery::Phrase { .. }
        | RefQuery::Prefix { .. }
        | RefQuery::Fuzzy { .. } => true,
        RefQuery::All => false,
        RefQuery::Bool { must, should, .. } => {
            must.iter().any(searches_word) || should.iter().any(searches_word)
        }
        RefQuery::Boost(inner, _) | RefQuery::Constant(inner, _) => searches_word(inner),
    }
}

/// The schema's name of a word level.
fn level_of(level: RelaxLevel) -> Level {
    match level {
        RelaxLevel::Synonyms => Level::Synonyms,
        RelaxLevel::DropTerms => Level::DropTerms,
        RelaxLevel::Prefix => Level::Prefix,
        RelaxLevel::Fuzzy => Level::Fuzzy,
        other => panic!("not a word level: {other:?}"),
    }
}
