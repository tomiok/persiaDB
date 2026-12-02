//! The matcher of one query word (ROADMAP 7.4.1): a `term` (one field) or a `combined` (several), the documents
//! holding the word in any of its fields, scored as one BM25F term (SPEC §7.2).
//!
//! Its bounds put the fields' `max_tf` and `min_norm` in place of a document's frequency and norm (ROADMAP 7.3.3):
//! the term's for the whole list, a postings block's for [`Matcher::block_bound`]. Given a threshold, it skips what
//! cannot beat it: under [`Pruning::BlockMaxWand`] the blocks whose bound is at most the threshold, under
//! [`Pruning::MaxScore`] the whole list when its bound is.

use crate::schema::FieldId;
use crate::score::{FieldHit, TermScorer};
use crate::segment::ReadError;
use crate::view::{BlockRest, NormReader, PostingsIterator, SearchView};

use super::counters::{Counter, bump};
use super::top_k::below_threshold;
use super::{Matcher, Pos, Pruning, ScoreBound, bounded_norm, raise};

/// One field of the word that the view holds the term in.
pub(super) struct WordField<'a, V: SearchView + 'a> {
    /// The field's index in the scorer's fields.
    pub(super) slot: usize,
    pub(super) postings: V::Postings<'a>,
    /// The field, for errors.
    pub(super) field: FieldId,
    /// `None` for a `keyword` field, which has no norms.
    pub(super) norms: Option<V::Norms<'a>>,
    /// The current block's last docid and `min_norm`, read once per block by the one-field path of
    /// [`Matcher::score`] (ROADMAP 15.2.19); `None` until a block is scored.
    pub(super) block_norm: Option<(u32, u8)>,
}

/// The union of a word's fields; at least one.
pub(super) struct WordMatcher<'a, V: SearchView> {
    fields: Vec<WordField<'a, V>>,
    scorer: &'a TermScorer,
    hits: Vec<Option<FieldHit>>,
    pos: Pos,
    /// [`Matcher::max_score`].
    max: f64,
    pruning: Pruning,
    /// The threshold of [`Matcher::set_min_competitive`], when pruning.
    min: Option<f64>,
    /// The last bound checked against `min`: it covers every document from where it was taken through `up_to`.
    region: Option<ScoreBound>,
}

impl<'a, V: SearchView + 'a> WordMatcher<'a, V> {
    pub(super) fn new(
        fields: Vec<WordField<'a, V>>,
        scorer: &'a TermScorer,
        pruning: Pruning,
    ) -> Self {
        let mut hits = vec![None; scorer.fields().len()];
        for field in &fields {
            if let Some(slot) = hits.get_mut(field.slot) {
                *slot = Some(field.postings.term_bound());
            }
        }
        let max = scorer.score(&hits);
        Self {
            fields,
            hits,
            scorer,
            pos: Pos::Unstarted,
            max,
            pruning,
            min: None,
            region: None,
        }
    }

    /// [`Matcher::block_bound`], on any error leaving some field's postings exhausted.
    fn field_blocks(&mut self, target: u32) -> Result<Option<ScoreBound>, ReadError> {
        self.hits.fill(None);
        let mut up_to = None::<u32>;
        for field in &mut self.fields {
            let Some(block) = field.postings.shallow_advance(target)? else {
                continue;
            };
            up_to = Some(up_to.map_or(block.last_docid, |u| u.min(block.last_docid)));
            if let Some(slot) = self.hits.get_mut(field.slot) {
                *slot = Some(FieldHit::from(block));
            }
        }
        Ok(up_to.map(|up_to| ScoreBound {
            up_to,
            score: self.scorer.score(&self.hits),
        }))
    }

    /// The current document's hit in each field of the scorer (`None` where it lacks the term), what
    /// [`Matcher::score`] scores; every field `None` when not on a document. A norm below its block's `min_norm` is
    /// corruption.
    pub(super) fn field_hits(&mut self) -> Result<&[Option<FieldHit>], ReadError> {
        self.hits.fill(None);
        let Some(doc) = self.pos.doc() else {
            return Ok(&self.hits);
        };
        for field in &mut self.fields {
            if field.postings.doc() != Some(doc) {
                continue;
            }
            let hit = FieldHit {
                tf: field.postings.freq()?,
                norm: match field.norms.as_mut() {
                    Some(norms) => {
                        let min_norm = field.postings.block_max().map(|b| b.min_norm);
                        bounded_norm(norms, field.field, doc, min_norm)?
                    }
                    None => 0,
                },
            };
            if let Some(slot) = self.hits.get_mut(field.slot) {
                *slot = Some(hit);
            }
        }
        Ok(&self.hits)
    }

    /// The first document at or after `target` of any field, stepping each field's postings only when behind.
    #[inline]
    fn step(&mut self, target: u32, started: bool) -> Result<Option<u32>, ReadError> {
        let mut min = None::<u32>;
        for field in &mut self.fields {
            let doc = match field.postings.doc() {
                None if started => None,
                Some(d) if d >= target => Some(d),
                _ => field.postings.advance(target)?,
            };
            if let Some(d) = doc {
                min = Some(min.map_or(d, |m| m.min(d)));
            }
        }
        Ok(min)
    }

    /// From `target` on, the first range whose bound beats `min`, as its first and last docid; `None` when no
    /// later document can. The documents it steps over cannot score above `min`.
    fn competitive(&mut self, mut target: u32, min: f64) -> Result<Option<(u32, u32)>, ReadError> {
        loop {
            let region = match self.region {
                // Taken at or before `target` (targets only grow), so it covers `target` too.
                Some(r) if target <= r.up_to => r,
                _ => {
                    let bound = match self.pruning {
                        Pruning::BlockMaxWand => self.block_bound(target)?,
                        Pruning::MaxScore | Pruning::Exhaustive => Some(ScoreBound {
                            up_to: u32::MAX,
                            score: self.max,
                        }),
                    };
                    let Some(bound) = bound else {
                        return Ok(None);
                    };
                    self.region = Some(bound);
                    bound
                }
            };
            if region.score > min {
                return Ok(Some((target, region.up_to)));
            }
            bump(Counter::BlocksSkippedByBound);
            // `up_to` is at least `target` (a block from `target` on ends there or later); `max` keeps the walk moving
            // whatever a bound says.
            let Some(after) = region.up_to.max(target).checked_add(1) else {
                return Ok(None);
            };
            target = after;
        }
    }
}

impl<'a, V: SearchView + 'a> Matcher for WordMatcher<'a, V> {
    /// The positions of the field's postings when they are on the current document.
    fn field_positions(&mut self, field: FieldId) -> Result<&[u32], ReadError> {
        let doc = self.pos.doc();
        match self
            .fields
            .iter_mut()
            .find(|f| f.field == field && doc.is_some() && f.postings.doc() == doc)
        {
            Some(f) => f.postings.positions(),
            None => Ok(&[]),
        }
    }

    fn cost(&self) -> u64 {
        self.fields.iter().fold(0_u64, |sum, f| {
            sum.saturating_add(u64::from(f.postings.df()))
        })
    }

    fn doc(&self) -> Option<u32> {
        self.pos.doc()
    }

    fn next(&mut self) -> Result<Option<u32>, ReadError> {
        let Some(target) = self.pos.next_target() else {
            self.pos = Pos::Done;
            return Ok(None);
        };
        self.advance(target)
    }

    fn advance(&mut self, mut target: u32) -> Result<Option<u32>, ReadError> {
        let mut started = match self.pos {
            Pos::At(d) if d >= target => return Ok(Some(d)),
            Pos::Done => return Ok(None),
            Pos::Unstarted => false,
            Pos::At(_) => true,
        };
        self.pos = Pos::Done;
        let Some(min) = self.min else {
            // No threshold: the plain union of the fields, as in a conjunction's leapfrog.
            let doc = self.step(target, started)?;
            self.pos = Pos::of(doc);
            return Ok(doc);
        };
        loop {
            let Some((from, up_to)) = self.competitive(target, min)? else {
                return Ok(None);
            };
            target = from;
            let Some(doc) = self.step(target, started)? else {
                return Ok(None);
            };
            started = true;
            // Past the region whose bound beat `min`: check the next one's before scoring there.
            if doc <= up_to {
                self.pos = Pos::At(doc);
                return Ok(Some(doc));
            }
            target = doc;
        }
    }

    fn score(&mut self) -> Result<f64, ReadError> {
        let Some(doc) = self.pos.doc() else {
            return Ok(0.0);
        };
        // One field (a `term` over one field, the common case, ROADMAP 15.2.19): its frequency and norm score
        // directly, without the per-field `Option`s, `hits.fill(None)` and a `block_max()` lookup per document.
        // `TermScorer::score_one` does the f64 operations of `TermScorer::score` of one hit in the same order, so the
        // score is bit for bit the same, and `bounded_norm` checks the norm against the block as before.
        if self.scorer.fields().len() == 1
            && let [field] = self.fields.as_mut_slice()
            && field.slot == 0
            && field.postings.doc() == Some(doc)
        {
            let tf = field.postings.freq()?;
            let norm = match field.norms.as_mut() {
                Some(norms) => {
                    // Blocks partition the list by docid, so a cached block holds every document up to its last.
                    let min_norm = match field.block_norm {
                        Some((last, min)) if doc <= last => Some(min),
                        _ => {
                            field.block_norm = field
                                .postings
                                .block_max()
                                .map(|b| (b.last_docid, b.min_norm));
                            field.block_norm.map(|(_, min)| min)
                        }
                    };
                    bounded_norm(norms, field.field, doc, min_norm)?
                }
                None => 0,
            };
            return Ok(self.scorer.score_one(tf, norm));
        }
        let scorer = self.scorer;
        Ok(scorer.score(self.field_hits()?))
    }

    fn max_score(&self) -> f64 {
        self.max
    }

    /// The fields' blocks holding their first document at or after `target`: through the first of those blocks to
    /// end, each field's documents in that range are in its block, so its `max_tf` and `min_norm` bound them.
    fn block_bound(&mut self, target: u32) -> Result<Option<ScoreBound>, ReadError> {
        bump(Counter::BoundsTaken);
        let bound = self.field_blocks(target);
        if bound.is_err() {
            // A field whose postings failed is exhausted: so is the word, rather than scoring without it.
            self.pos = Pos::Done;
        }
        bound
    }

    fn set_min_competitive(&mut self, score: f64) {
        if self.pruning != Pruning::Exhaustive {
            raise(&mut self.min, score);
        }
    }

    /// The one-field word's block path (ROADMAP 15.2.19): the rest of the current block, from the postings' decoded
    /// docids and frequencies, each scored as [`Matcher::score`] scores it (`score_one`, the norm checked against the
    /// block's `min_norm`), and offered in docid order. It stops where the per-document path would stop scoring the
    /// block: before a document when the threshold in force is at least the block's bound (`competitive` skips the
    /// rest then), so the same documents are scored, and the same corrupt norm fails the search, on either path.
    fn score_block(
        &mut self,
        budget: usize,
        threshold: Option<f64>,
        offer: &mut dyn FnMut(u32, f64) -> Option<f64>,
    ) -> Result<usize, ReadError> {
        let Some(doc) = self.pos.doc() else {
            return Ok(0);
        };
        if budget == 0 || self.scorer.fields().len() != 1 {
            return Ok(0);
        }
        // The bound the per-document path checks the threshold against for this block: its block bound under
        // block-max WAND, the word's under the other strategies (`competitive`). Reading it here costs the skip
        // entries the block's decode already read, so a threshold that first appears mid-block is checked exactly as
        // `competitive` would check it.
        let bound = match self.region {
            Some(region) if doc <= region.up_to => region,
            _ => {
                let bound = match self.pruning {
                    Pruning::BlockMaxWand => self.block_bound(doc)?,
                    Pruning::MaxScore | Pruning::Exhaustive => Some(ScoreBound {
                        up_to: u32::MAX,
                        score: self.max,
                    }),
                };
                let Some(bound) = bound else {
                    return Ok(0);
                };
                self.region = Some(bound);
                bound
            }
        };
        if self.min.is_some_and(|min| bound.score <= min) {
            return Ok(0);
        }
        let [field] = self.fields.as_mut_slice() else {
            return Ok(0);
        };
        if field.slot != 0 || field.postings.doc() != Some(doc) {
            return Ok(0);
        }
        let min_norm = match field.block_norm {
            Some((last, min)) if doc <= last => Some(min),
            _ => {
                field.block_norm = field
                    .postings
                    .block_max()
                    .map(|b| (b.last_docid, b.min_norm));
                field.block_norm.map(|(_, min)| min)
            }
        };
        let scorer = self.scorer;
        let prunes = self.pruning != Pruning::Exhaustive;
        let Some(rest) = field.postings.block_take(budget)? else {
            return Ok(0);
        };
        let mut pass = Pass {
            offer,
            threshold,
            bound: bound.score,
            prunes,
            raised: None,
            last: doc,
            scored: 0,
        };
        pass.score_runs(&mut field.norms, field.field, scorer, rest, min_norm)?;
        if prunes && let Some(t) = pass.raised {
            raise(&mut self.min, t);
        }
        self.pos = Pos::At(pass.last);
        Ok(pass.scored)
    }
}

/// How many documents of a block the block path handles as one run (ROADMAP 15.2.34): their norms gathered from the
/// norms block the cursor holds and checked against `min_norm` as a slice, their scores computed as a slice. Correctness
/// does not depend on it (the per-document path takes whatever a run does not). The size is a trade-off, not
/// measured beyond `w3/collect`: a run's scores past the document where the pass stops are computed for nothing (at
/// most `RUN − 1`), the part of a run past the held norms block goes a document at a time (shorter runs lose less at
/// a block boundary), and a run bounds the two stack arrays; the whole block's rest (127) would waste more at a stop
/// and gain little, as the scoring loop is bound by its divisions, not by the loop's overhead.
const RUN: usize = 32;

/// One pass of [`WordMatcher::score_block`] over a block's rest: what every document scored in it goes through.
struct Pass<'o> {
    offer: &'o mut dyn FnMut(u32, f64) -> Option<f64>,
    /// The collector's threshold: what `offer` would refuse a score below (`below_threshold`), kept up to date from
    /// what `offer` returns.
    threshold: Option<f64>,
    /// The bound the per-document path checks the threshold against for this block.
    bound: f64,
    prunes: bool,
    /// The highest threshold `offer` returned.
    raised: Option<f64>,
    /// The last document scored.
    last: u32,
    scored: usize,
}

impl Pass<'_> {
    /// Scores `rest`, the block's documents taken, one run of [`RUN`] at a time, each document through
    /// [`Self::consider`] in order, until the pass ends or the documents run out.
    ///
    /// # Errors
    /// A norm below `min_norm`, or a norms block that fails to read, at the document the per-document path would fail.
    fn score_runs<N: NormReader>(
        &mut self,
        norms: &mut Option<N>,
        field: FieldId,
        scorer: &TermScorer,
        rest: BlockRest<'_>,
        min_norm: Option<u8>,
    ) -> Result<(), ReadError> {
        let mut norms_run = [0_u8; RUN];
        let mut run_scores = [0.0_f64; RUN];
        'runs: for (docs, tfs) in rest.docs.chunks(RUN).zip(rest.freqs.chunks(RUN)) {
            let n = docs.len().min(tfs.len());
            // The held prefix of the run as slices (ROADMAP 15.2.34): its norms from the norms block the cursor holds
            // (a `keyword` field has none: every norm 0), each at or above `min_norm` (the check `bounded_norm` makes
            // per document, made over the slice; a norm below it sends the whole run down the per-document path, which
            // fails at that document), its scores in one pass, then each document considered in order.
            let held = match (norms_run.get_mut(..n), norms.as_mut()) {
                (Some(buf), Some(norms)) => norms.held_prefix(docs, buf),
                (Some(buf), None) => {
                    buf.fill(0);
                    n
                }
                (None, _) => 0,
            };
            let held = match norms_run.get(..held) {
                Some(held_norms)
                    if min_norm.is_none_or(|m| held_norms.iter().all(|&norm| norm >= m)) =>
                {
                    held
                }
                _ => 0,
            };
            if let (Some(held_norms), Some(scores), Some(docs), Some(tfs)) = (
                norms_run.get(..held),
                run_scores.get_mut(..held),
                docs.get(..held),
                tfs.get(..held),
            ) && held > 0
            {
                bump(Counter::NormRunsHeld);
                scorer.score_run(tfs, held_norms, scores);
                for (&d, &score) in docs.iter().zip(&*scores) {
                    if self.consider(d, score) {
                        break 'runs;
                    }
                }
            }
            // The rest of the run, past the held norms block (or the whole run, with a norm below `min_norm` in the
            // prefix), a document at a time, in order, as `Matcher::score` reads them: a norms block is read (and held
            // for the next run), and a norm below `min_norm` fails the search, at the same document and after the
            // same offers as on the per-document path, which never reaches the documents past where the pass stops.
            for (&d, &tf) in docs.iter().zip(tfs).skip(held) {
                let norm = match norms.as_mut() {
                    Some(norms) => bounded_norm(norms, field, d, min_norm)?,
                    None => 0,
                };
                if self.consider(d, scorer.score_one(tf, norm)) {
                    break 'runs;
                }
            }
        }
        Ok(())
    }

    /// Counts `doc` as scored and offers it unless its score is below the threshold (what `offer` would refuse);
    /// `true` when the pass ends here: a raised threshold that reaches the bound ends the block, as `competitive`
    /// would skip its rest, and the documents taken past `doc` are the ones it skips (`next` moves past the block
    /// from here).
    #[inline]
    fn consider(&mut self, doc: u32, score: f64) -> bool {
        bump(Counter::DocsScored);
        self.last = doc;
        self.scored = self.scored.saturating_add(1);
        if below_threshold(self.threshold, score) {
            return false;
        }
        let Some(t) = (self.offer)(doc, score) else {
            return false;
        };
        self.threshold = Some(t);
        self.prunes && raise(&mut self.raised, t) && self.bound <= t
    }
}
