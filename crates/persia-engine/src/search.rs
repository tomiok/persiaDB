//! Query execution over one [`SearchView`] (SPEC §7.3, ROADMAP 7.4): a [`SearchPlan`] holds a query's scorers,
//! built once from the collection statistics; [`SearchPlan::matcher`] turns it into a tree of [`Matcher`]s over a
//! view (a segment or the memtable), and a [`TopK`] keeps the best hits.
//!
//! Matchers walk documents in docid order and skip with [`Matcher::advance`]: a term's postings, a conjunction
//! that leapfrogs its clauses from the cheapest, a disjunction, an exclusion, and a phrase that checks positions on
//! the documents holding all its terms. A `bool`'s filters become a bitmap per view, which its matcher keeps to
//! (SPEC §7.3). Views already leave deleted documents out (SPEC §8.3).
//!
//! ```
//! use std::sync::Arc;
//! use persia_analysis::AnalyzerRegistry;
//! use persia_engine::document::{Document, Value};
//! use persia_engine::query::{BoolQuery, Query, TermQuery};
//! use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
//! use persia_engine::search::SearchPlan;
//! use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
//! use persia_engine::stats::SegmentStatistics;
//! use persia_engine::view::SegmentView;
//! use persia_format::ByteSource;
//!
//! let schema = SchemaBuilder::new("c").field("body", FieldKind::Text(TextOptions::default())).build()?;
//! let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
//! let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
//! for (id, text) in [("a", "red shoes"), ("b", "red red hat"), ("c", "blue shoes")] {
//!     b.add(&Document::new(id).with(body, Value::String(text.into())))?;
//! }
//! let meta = SegmentMeta { segment_id: 1, created_at: 0, merge_generation: 0 };
//! let segment = Arc::new(Segment::open(ByteSource::new(SegmentWriter::new(&b, meta).finish()?.into()), &schema)?);
//! let schema = Arc::new(schema);
//! let stats = SegmentStatistics::new(&schema, &[Arc::clone(&segment)]);
//!
//! let term = |t: &str| Query::Term(TermQuery { field: body, term: t.into() });
//! // red AND NOT hat
//! let query = Query::Bool(BoolQuery { must: vec![term("red")], must_not: vec![term("hat")], ..BoolQuery::default() });
//! let plan = SearchPlan::new(&query, &schema, &stats)?;
//! let hits = plan.top_k(&SegmentView::new(&segment, None), 10)?;
//! assert_eq!(hits.iter().map(|h| h.docid).collect::<Vec<_>>(), [0]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod block_max_wand;
mod boolean;
mod check;
#[doc(hidden)]
pub mod counters;
mod expand;
mod explain;
mod facet;
mod filter;
mod interrupt;
mod max_score;
mod phrase;
mod plan;
mod proximity;
pub mod request;
mod sort;
mod static_rank;
mod top_k;
mod word;

pub(crate) use expand::expand;
pub use expand::{EachTerm, Expansion, TermSource};
pub(crate) use expand::{TermWalk, each_merged_term};
pub use explain::{
    Explanation, FieldExplanation, PairExplanation, PhraseExplanation, ProximityExplanation,
    RelaxedExplanation, WordExplanation,
};
pub(crate) use facet::FacetCounter;
pub use facet::{
    DEFAULT_FACET_SIZE, FacetCounts, FacetRequest, FacetValue, MAX_FACET_SIZE, MAX_FACETS,
};
pub(crate) use filter::Selections;
pub(crate) use interrupt::{Interruptible, Interrupts, Steps};
pub use plan::SearchPlan;
pub use request::{MAX_WINDOW, Projection, RequestError};
pub use sort::{MAX_SORT_KEYS, Missing, Order, Sort, SortKey, SortValue};
pub(crate) use sort::{Ties, sort_values, top_sorted};
pub use top_k::{Hit, TopK};

use crate::query::QueryError;
use crate::schema::FieldId;
use crate::score::ScoreError;
use crate::segment::{ReadError, SectionKind, SegmentCorruption};
use crate::view::NormReader;
#[cfg(doc)]
use crate::view::SearchView;

/// How a top-k search skips documents that cannot enter it (SPEC §7.3, ROADMAP 7.4.4). Every strategy returns
/// the same hits, bit for bit: a score is always summed the same way, and a document is skipped only when an
/// upper bound of its score, summed in that same order, is at most the worst hit kept.
///
/// Pruning reaches the matchers a threshold on the whole score applies to: a term, the `should` clauses of a
/// `bool` without `must` (a filter scores 0, so with filters too), the `must` clause of a `bool` with one and no
/// `should` (filters or not), and what `must_not` or `boost` wraps. A conjunction of several `must` clauses, and
/// `should` clauses beside `must`, check their clauses' bounds against the threshold and skip what cannot beat it
/// (ROADMAP 7.4.8); their clauses get no threshold. A `minimum_should_match` without `must` prunes as its
/// disjunction does; beside `must`, its `should` clauses join the conjunction as one clause
/// and, like the others, get no threshold (ROADMAP 8.1.6, SPEC §7.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Pruning {
    /// Every match is scored.
    Exhaustive,
    /// `MaxScore`: a disjunction leaves out the clauses whose bounds together cannot beat the threshold, and only
    /// looks them up on the documents of the others; whole-list bounds (`max_tf`, `min_norm` of the term).
    MaxScore,
    /// Block-max WAND: a disjunction finds the first document whose clauses' bounds can beat the threshold, then
    /// checks the bounds of their postings blocks (the Skip entries, SPEC §5.3.2) before scoring it; a term skips
    /// the blocks that cannot.
    #[default]
    BlockMaxWand,
}

/// A bound of the score of every document a matcher matches from some target through `up_to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoreBound {
    /// The last docid the bound covers.
    pub up_to: u32,
    /// The bound, at least 0.
    pub score: f64,
}

/// `values` summed in order from `0.0`, as a disjunction or a conjunction sums its clauses' scores (SPEC §7.2).
/// Floating-point addition is monotonic in each argument, so with each value at least the score in its place
/// (0 for a clause that misses), the sum is at least the score: exactly, without rounding slack.
fn sum_in_order(values: impl IntoIterator<Item = f64>) -> f64 {
    values.into_iter().fold(0.0, |sum, v| sum + v)
}

/// A clause's bound from `target` under `pruning` (SPEC §7.3): its [`Matcher::block_bound`] under block-max WAND;
/// its whole-list [`Matcher::max_score`] otherwise, through the end of the view (`MaxScore` uses no block bounds).
/// `None` only when the clause matches nothing from `target` on.
fn bound_from(
    clause: &mut (impl Matcher + ?Sized),
    target: u32,
    pruning: Pruning,
) -> Result<Option<ScoreBound>, ReadError> {
    match pruning {
        Pruning::BlockMaxWand => clause.block_bound(target),
        Pruning::MaxScore | Pruning::Exhaustive => Ok(Some(ScoreBound {
            up_to: u32::MAX,
            score: clause.max_score(),
        })),
    }
}

/// [`Matcher::block_bound`] of a disjunction of `clauses` (in query order): the block bounds of the clauses with a
/// document from `target` on, summed in query order, through the first of their ranges to end. A document there
/// scores the sum of the clauses it matches, each at most its bound, and a clause it misses adds nothing where its
/// bound (at least 0) adds something, so the sum bounds it exactly ([`sum_in_order`]). `None` when no clause has a
/// document from `target` on.
fn union_bound<M: Matcher>(
    clauses: &mut [M],
    target: u32,
) -> Result<Option<ScoreBound>, ReadError> {
    let mut bound = None::<ScoreBound>;
    for clause in clauses {
        if let Some(b) = clause.block_bound(target)? {
            bound = Some(match bound {
                Some(sum) => ScoreBound {
                    up_to: sum.up_to.min(b.up_to),
                    score: sum.score + b.score,
                },
                None => b,
            });
        }
    }
    Ok(bound)
}

/// Per clause, the last block bound taken and the target it was taken at: it still holds for a later target up to
/// its `up_to` (or for any later target, when `None`: no document from there on), so a clause whose block has not
/// ended is not asked again (as block-max WAND caches them).
#[derive(Debug, Default)]
struct BoundCache(Vec<Option<(u32, Option<ScoreBound>)>>);

impl BoundCache {
    fn new(clauses: usize) -> Self {
        Self(vec![None; clauses])
    }

    /// [`bound_from`] of clause `i`, from the cache while it covers `target` (block bounds only: whole-list ones
    /// are read as cheaply).
    fn bound(
        &mut self,
        i: usize,
        clause: &mut (impl Matcher + ?Sized),
        target: u32,
        pruning: Pruning,
    ) -> Result<Option<ScoreBound>, ReadError> {
        if pruning != Pruning::BlockMaxWand {
            return bound_from(clause, target, pruning);
        }
        if let Some(&Some((from, bound))) = self.0.get(i)
            && from <= target
            && bound.is_none_or(|b| target <= b.up_to)
        {
            return Ok(bound);
        }
        let bound = clause.block_bound(target)?;
        if let Some(slot) = self.0.get_mut(i) {
            *slot = Some((target, bound));
        }
        Ok(bound)
    }
}

/// Why a query cannot be planned.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SearchError {
    /// A scorer cannot be built: a field of the wrong type, parameters out of range, a statistic unreadable.
    #[error(transparent)]
    Score(ScoreError),
    /// A `prefix` or `fuzzy` planned without the views' terms to expand over ([`SearchPlan::new`]; plan it with
    /// [`SearchPlan::with_terms`], SPEC §7.1).
    #[error("a {what} query expands over the collection's terms: plan it with them")]
    NeedsTerms {
        /// The query.
        what: &'static str,
    },
    /// A query [`crate::query::Query::validate`] rejects and that would otherwise plan into different results: a
    /// phrase on a field without positions or with decreasing positions, a boost or constant score out of range.
    #[error(transparent)]
    Query(#[from] QueryError),
    /// The terms a `prefix` or `fuzzy` expands over, or their collection `df`s, cannot be read: a view could not
    /// be read (corrupt, or not of the planned schema).
    #[error(transparent)]
    Read(ReadError),
    /// Planning was cancelled or ran past its deadline (ROADMAP 7.6.3): the terms were walked with
    /// [`crate::db::Execution::terms`].
    #[error(transparent)]
    Interrupted(Interrupt),
}

impl From<ScoreError> for SearchError {
    fn from(e: ScoreError) -> Self {
        match e {
            // Statistics are not read through a search's interrupts today; were they, a stop is still a stop.
            ScoreError::Read(ReadError::Interrupted(i)) => Self::Interrupted(i),
            e => Self::Score(e),
        }
    }
}

impl From<ReadError> for SearchError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Interrupted(i) => Self::Interrupted(i),
            e => Self::Read(e),
        }
    }
}

/// The documents a query matches in one view, in docid order, with their scores.
///
/// A new matcher is before its first document: [`Self::next`] or [`Self::advance`] moves it onto one. After the
/// last document, or an error from [`Self::next`] or [`Self::advance`], it is exhausted.
pub trait Matcher {
    /// An upper bound on the documents it matches, 0 only when it matches none; a conjunction leads with its
    /// cheapest clause.
    fn cost(&self) -> u64;

    /// The current document, `None` before the first and after the last.
    fn doc(&self) -> Option<u32>;

    /// Moves to the next document and returns it, or `None` at the end.
    ///
    /// # Errors
    /// A corruption of the view.
    fn next(&mut self) -> Result<Option<u32>, ReadError>;

    /// Moves to the first document at or after `target` and returns it, or `None` if there is none. Never moves
    /// back: when the current document is already at or after `target`, it stays.
    ///
    /// # Errors
    /// As [`Self::next`].
    fn advance(&mut self, target: u32) -> Result<Option<u32>, ReadError>;

    /// The current document's score (SPEC §7.2); 0 when not on a document. Calling it twice gives the same score.
    ///
    /// # Errors
    /// As [`Self::next`].
    fn score(&mut self) -> Result<f64, ReadError>;

    /// An upper bound of [`Self::score`] on every document it matches in the view (SPEC §7.3): at least the score,
    /// exactly, so a document whose bound is at most a threshold cannot score above it.
    fn max_score(&self) -> f64;

    /// An upper bound of the score of each document it matches from `target` through [`ScoreBound::up_to`]; `None`
    /// when it matches none at or after `target`. Does not move the matcher. By default the whole view and
    /// [`Self::max_score`]; a term narrows it to its postings blocks holding the first document at or after `target`
    /// (block-max WAND, SPEC §5.3.2). `up_to` is at least `target`.
    ///
    /// # Errors
    /// As [`Self::next`]; the matcher is exhausted after one.
    fn block_bound(&mut self, _target: u32) -> Result<Option<ScoreBound>, ReadError> {
        Ok(Some(ScoreBound {
            up_to: u32::MAX,
            score: self.max_score(),
        }))
    }

    /// From now on, [`Self::next`] and [`Self::advance`] may skip documents that score at most `score`: they cannot
    /// enter a top-k whose worst hit scores `score`, because each hit it keeps has a lower docid and wins the tie
    /// (ROADMAP 7.4.4). A sort led by the score with further keys, where a tie may still win on a later key, passes
    /// the next float below its threshold (`top_sorted`, ROADMAP 7.4.11). A threshold at or below the one in force,
    /// or NaN, is ignored. By default nothing is skipped.
    fn set_min_competitive(&mut self, _score: f64) {}

    /// The positions of the current document in `field`, when this is a word holding it there (a `bool`'s proximity
    /// reads them, SPEC §7.2); empty otherwise. By default empty.
    ///
    /// # Errors
    /// A corruption of the view.
    fn field_positions(&mut self, _field: FieldId) -> Result<&[u32], ReadError> {
        Ok(&[])
    }

    /// Scores the documents after the current one through its block's end, at most `budget` of them, offering each
    /// to `offer` with its score in docid order, and moves to the last of them (ROADMAP 15.2.19): the documents
    /// [`Self::next`] would yield next, with the scores [`Self::score`] would give, in one pass over the decoded
    /// block. Returns how many; 0 when the block is done, or when the matcher has no block path (the default:
    /// every matcher but a word over one field), and the caller goes on with [`Self::next`]. A document is offered
    /// once: never one `next` yielded or will yield.
    ///
    /// # Errors
    /// As [`Self::score`]: a corrupt norm of an offered document fails it, as scoring the document would.
    fn score_block(
        &mut self,
        _budget: usize,
        _offer: &mut dyn FnMut(u32, f64),
    ) -> Result<usize, ReadError> {
        Ok(0)
    }
}

impl<M: Matcher + ?Sized> Matcher for Box<M> {
    fn field_positions(&mut self, field: FieldId) -> Result<&[u32], ReadError> {
        (**self).field_positions(field)
    }

    fn score_block(
        &mut self,
        budget: usize,
        offer: &mut dyn FnMut(u32, f64),
    ) -> Result<usize, ReadError> {
        (**self).score_block(budget, offer)
    }

    fn cost(&self) -> u64 {
        (**self).cost()
    }

    fn doc(&self) -> Option<u32> {
        (**self).doc()
    }

    fn next(&mut self) -> Result<Option<u32>, ReadError> {
        (**self).next()
    }

    fn advance(&mut self, target: u32) -> Result<Option<u32>, ReadError> {
        (**self).advance(target)
    }

    fn score(&mut self) -> Result<f64, ReadError> {
        (**self).score()
    }

    fn max_score(&self) -> f64 {
        (**self).max_score()
    }

    fn block_bound(&mut self, target: u32) -> Result<Option<ScoreBound>, ReadError> {
        (**self).block_bound(target)
    }

    fn set_min_competitive(&mut self, score: f64) {
        (**self).set_min_competitive(score);
    }
}

/// Where a matcher is: the state [`Matcher::doc`] alone cannot tell apart (before the first, after the last).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    Unstarted,
    At(u32),
    Done,
}

impl Pos {
    fn doc(self) -> Option<u32> {
        match self {
            Self::At(d) => Some(d),
            Self::Unstarted | Self::Done => None,
        }
    }

    /// The target [`Matcher::next`] advances to; `None` when there is no next document.
    fn next_target(self) -> Option<u32> {
        match self {
            Self::Unstarted => Some(0),
            Self::At(d) => d.checked_add(1),
            Self::Done => None,
        }
    }

    fn of(doc: Option<u32>) -> Self {
        doc.map_or(Self::Done, Self::At)
    }
}

/// Runs `matcher` to its end and keeps its best `k` hits, best first (score descending, then docid ascending).
/// Once `k` are kept, the worst one's score goes to [`Matcher::set_min_competitive`] each time it rises, so a
/// pruning matcher can skip what could not replace it.
///
/// # Errors
/// A corruption of the view the matcher reads.
pub fn collect(matcher: &mut (impl Matcher + ?Sized), k: usize) -> Result<Vec<Hit>, ReadError> {
    if k == 0 {
        return Ok(Vec::new());
    }
    let mut top = TopK::new(k);
    let mut threshold = None;
    while let Some(docid) = matcher.next()? {
        counters::bump(counters::Counter::DocsScored);
        // The threshold only moves when a hit is kept; most are not, once the heap is warm.
        if top.push(docid, matcher.score()?) {
            counters::bump(counters::Counter::HeapKept);
        }
        // The rest of the block in one pass, where the matcher has a block path (ROADMAP 15.2.19): `push` decides
        // each offer as it decides a yielded document's, and the threshold moves after the pass, which changes no
        // result (a region in force is scored whole either way, SPEC §7.3).
        while matcher.score_block(usize::MAX, &mut |d, s| {
            counters::bump(counters::Counter::DocsScored);
            if top.push(d, s) {
                counters::bump(counters::Counter::HeapKept);
            }
        })? > 0
        {}
        if let Some(t) = top.threshold()
            && threshold.is_none_or(|old| t > old)
        {
            counters::bump(counters::Counter::ThresholdUpdates);
            threshold = Some(t);
            matcher.set_min_competitive(t);
        }
    }
    Ok(top.into_hits())
}

/// Why a search stopped before its end (SPEC §7.3, ROADMAP 7.6.2). It returns no hits then: a page cut short would
/// rank hits a full search would not return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Interrupt {
    /// Its cancellation token was cancelled.
    #[error("the search was cancelled")]
    Cancelled,
    /// Its deadline passed.
    #[error("the search ran past its deadline")]
    DeadlineExceeded,
}

/// Why running a plan over a collection's views failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecError {
    /// A corruption of a view.
    #[error(transparent)]
    Read(ReadError),
    /// The search was cancelled or ran past its deadline.
    #[error(transparent)]
    Interrupted(#[from] Interrupt),
}

impl From<ReadError> for ExecError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Interrupted(i) => Self::Interrupted(i),
            e => Self::Read(e),
        }
    }
}

impl ExecError {
    /// Whether a view's bytes are corrupt ([`ReadError::is_corruption`]); an interrupt is not.
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::Read(e) => e.is_corruption(),
            Self::Interrupted(_) => false,
        }
    }
}

/// How many matches a collector yields between two looks at its [`Watch`]: an interrupt is seen within that many
/// matches, and reading a clock per match would cost more than most matches do.
pub(crate) const WATCH_EVERY: u32 = 256;

/// What a collector over one view of a collection looks at while it runs (ROADMAP 7.6): whether to stop, and the
/// threshold the other views' hits give it.
pub(crate) trait Watch {
    /// An interrupt, or the threshold the other views' hits allow this view to skip by ([`Matcher::set_min_competitive`]),
    /// if any. Called before the first match and every [`WATCH_EVERY`] matches.
    ///
    /// # Errors
    /// The search was cancelled or ran past its deadline.
    fn check(&mut self) -> Result<Option<f64>, Interrupt>;

    /// This view keeps `k` hits and the worst scores `score`, higher than before.
    fn publish(&mut self, score: f64);

    /// This view finished pruning with `hits` kept, best first: its share of a threshold merged over the views
    /// before the ones still running (ROADMAP 7.6.4).
    fn finish(&mut self, hits: &[Hit]);
}

/// Counts matches towards the next look at a [`Watch`].
#[derive(Debug, Default)]
pub(crate) struct Ticks(u32);

impl Ticks {
    /// Whether the [`WATCH_EVERY`]th match since the last look was just yielded.
    pub(crate) fn due(&mut self) -> bool {
        self.0 += 1;
        if self.0 < WATCH_EVERY {
            return false;
        }
        self.0 = 0;
        true
    }

    /// Matches that may still be yielded before the next look: what a block path may score at once (ROADMAP
    /// 15.2.19). The match after them is the one [`Self::due`] reports.
    pub(crate) fn until_due(&self) -> usize {
        usize::try_from(WATCH_EVERY.saturating_sub(self.0).saturating_sub(1)).unwrap_or(0)
    }

    /// Counts `n` matches a block path yielded without a look, at most [`Self::until_due`].
    pub(crate) fn credit(&mut self, n: usize) {
        self.0 = self.0.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
    }
}

/// As [`collect`], keeping only the matches `keep` accepts (a cursor's, SPEC §7.4); `keep` sees every match the
/// matcher yields, in docid order. Without `prune`, no threshold is passed on, so the matcher yields every match (a
/// facet counts them all, SPEC §7.5), and it runs to its end even for `k = 0`. With `prune`, each rise of the
/// threshold is published to `watch`, and the threshold `watch` gives is applied too.
///
/// # Errors
/// A corruption of the view the matcher reads; the interrupt `watch` reports.
pub(crate) fn collect_where(
    matcher: &mut (impl Matcher + ?Sized),
    k: usize,
    prune: bool,
    blockwise: bool,
    mut keep: impl FnMut(u32, f64) -> bool,
    watch: &mut impl Watch,
) -> Result<Vec<Hit>, ExecError> {
    if k == 0 && prune {
        return Ok(Vec::new());
    }
    look(watch, matcher, prune)?;
    let mut top = TopK::new(k);
    let mut threshold = None;
    let mut ticks = Ticks::default();
    while let Some(docid) = matcher.next()? {
        counters::bump(counters::Counter::DocsScored);
        if ticks.due() {
            look(watch, matcher, prune)?;
        }
        let score = matcher.score()?;
        let mut kept = keep(docid, score) && top.push(docid, score);
        if kept {
            counters::bump(counters::Counter::HeapKept);
        }
        // The rest of the block in one pass where the matcher has a block path and the search prunes by the score
        // alone (ROADMAP 15.2.19): the same documents, scores and `keep` decisions `next` would give; the looks at
        // `watch` at the same matches (a pass scores at most the matches left before the next look); the threshold
        // moved after the pass, which changes no result, as a region in force is scored whole either way (SPEC §7.3).
        if blockwise && prune {
            loop {
                let budget = ticks.until_due();
                let scored = matcher.score_block(budget, &mut |d, s| {
                    counters::bump(counters::Counter::DocsScored);
                    if keep(d, s) && top.push(d, s) {
                        counters::bump(counters::Counter::HeapKept);
                        kept = true;
                    }
                })?;
                ticks.credit(scored);
                if scored < budget {
                    break;
                }
                // The next document is the one a look is due at.
                if ticks.due() {
                    look(watch, matcher, prune)?;
                }
            }
        }
        // The threshold only moves when a hit is kept; most are not, once the heap is warm.
        if kept
            && prune
            && let Some(t) = top.threshold()
            && threshold.is_none_or(|old| t > old)
        {
            counters::bump(counters::Counter::ThresholdUpdates);
            threshold = Some(t);
            matcher.set_min_competitive(t);
            watch.publish(t);
        }
    }
    let hits = top.into_hits();
    if prune {
        watch.finish(&hits);
    }
    Ok(hits)
}

/// Looks at `watch`, applying the threshold it gives when the collector prunes.
fn look(
    watch: &mut impl Watch,
    matcher: &mut (impl Matcher + ?Sized),
    prune: bool,
) -> Result<(), Interrupt> {
    if let Some(t) = watch.check()?
        && prune
    {
        matcher.set_min_competitive(t);
    }
    Ok(())
}

/// Raises the threshold `min` to `score`; `false`, leaving it, when `score` is NaN or not above it, so a
/// threshold only rises and a pruning matcher never needs to step back ([`Matcher::set_min_competitive`]).
fn raise(min: &mut Option<f64>, score: f64) -> bool {
    if score.is_nan() || min.is_some_and(|m| score <= m) {
        return false;
    }
    *min = Some(score);
    true
}

/// The norm byte of `docid` in `field`, checked against `min_norm`, the smallest norm of a postings block holding it
/// (SPEC §5.3.2): a norm below it scores above the bound pruning skips by, so a document scored and one skipped
/// would disagree. It is corruption, never a hit dropped silently (ROADMAP 7.4.10).
fn bounded_norm(
    norms: &mut impl NormReader,
    field: FieldId,
    docid: u32,
    min_norm: Option<u8>,
) -> Result<u8, ReadError> {
    let norm = norms.get(docid)?;
    if min_norm.is_some_and(|m| norm < m) {
        return Err(ReadError::Section {
            kind: SectionKind::Norms,
            field: field.get(),
            position: u64::from(docid),
            reason: SegmentCorruption::Invalid {
                what: "a norm below its postings block's min_norm",
            },
        });
    }
    Ok(norm)
}

#[cfg(test)]
mod tests {
    use roaring::RoaringBitmap;

    use super::filter::FilterDocs;
    use super::*;

    /// Records what a collector tells it.
    #[derive(Default)]
    struct Recorder {
        published: Vec<f64>,
        finished: Option<Vec<u32>>,
    }

    impl Watch for Recorder {
        fn check(&mut self) -> Result<Option<f64>, Interrupt> {
            Ok(None)
        }

        fn publish(&mut self, score: f64) {
            self.published.push(score);
        }

        fn finish(&mut self, hits: &[Hit]) {
            self.finished = Some(hits.iter().map(|h| h.docid).collect());
        }
    }

    fn docs() -> FilterDocs {
        FilterDocs::new([1, 2, 3].into_iter().collect::<RoaringBitmap>())
    }

    #[test]
    fn a_pruning_collector_hands_its_hits_to_the_merged_threshold() {
        let mut watch = Recorder::default();
        let hits = collect_where(&mut docs(), 2, true, false, |_, _| true, &mut watch).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(watch.finished, Some(vec![1, 2]));
        assert_eq!(watch.published, [0.0]);
    }

    #[test]
    fn a_collector_that_does_not_prune_hands_nothing() {
        let mut watch = Recorder::default();
        collect_where(&mut docs(), 2, false, false, |_, _| true, &mut watch).unwrap();
        assert_eq!(watch.finished, None);
        assert_eq!(watch.published, [] as [f64; 0]);
    }
}
