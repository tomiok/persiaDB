//! The matcher of one query word (ROADMAP 7.4.1): a `term` (one field) or a `combined` (several), the documents
//! holding the word in any of its fields, scored as one BM25F term (SPEC §7.2).
//!
//! Its whole-list bound puts the fields' `max_tf` and `min_norm` in place of a document's frequency and norm (ROADMAP
//! 7.3.3); a postings block's bound, for [`Matcher::block_bound`], is the largest score of the block's bounding pairs
//! per field (SPEC §5.3.2, ROADMAP 15.2.33). Given a threshold, it skips what cannot beat it: under
//! [`Pruning::BlockMaxWand`] the blocks whose bound is at most the threshold, under [`Pruning::MaxScore`] the whole
//! list when its bound is. A document its block's pairs do not cover fails the search (SPEC §7.3).

use crate::schema::FieldId;
use crate::score::{FieldHit, TermScorer};
use crate::segment::ReadError;
use crate::view::{BlockRest, NormReader, PostingsIterator, SearchView};

use super::counters::{Counter, bump};
use super::top_k::below_threshold;
use super::{Matcher, Pos, Pruning, ScoreBound, above_pairs, bounded_norm, raise};

/// What a field keeps of the postings block it is in, read once per block (ROADMAP 15.2.19, 15.2.33): blocks
/// partition the list by docid, so it holds for every document up to `last`.
#[derive(Debug, Clone, Copy)]
pub(super) struct FieldBlock {
    /// The block's last docid.
    last: u32,
    /// The block's smallest norm byte: a document's norm below it is corruption (`bounded_norm`).
    min_norm: u8,
    /// The bound of the field's addend over the block, [`TermScorer::block_tf`]: a document's addend above it is
    /// corruption (SPEC §7.3).
    bound_tf: f64,
}

/// One field of the word that the view holds the term in.
pub(super) struct WordField<'a, V: SearchView + 'a> {
    /// The field's index in the scorer's fields.
    pub(super) slot: usize,
    pub(super) postings: V::Postings<'a>,
    /// The field, for errors.
    pub(super) field: FieldId,
    /// `None` for a `keyword` field, which has no norms.
    pub(super) norms: Option<V::Norms<'a>>,
    /// The current block's [`FieldBlock`]; `None` until a block is scored.
    pub(super) block: Option<FieldBlock>,
    /// The last block whose bound [`WordMatcher::field_blocks`] took, by its last docid (a block's identity in its
    /// list), and its [`TermScorer::block_tf`]: a bound taken again in the same block reuses it (ROADMAP 15.2.33).
    /// Valid while `postings` is the list it was taken from: a field's postings are never replaced, and one that
    /// were would have to clear this.
    pub(super) bound: Option<(u32, f64)>,
}

impl<'a, V: SearchView + 'a> WordField<'a, V> {
    /// The [`FieldBlock`] of the block holding `doc`, the postings' current document: the cached one when it still
    /// covers `doc`, else read from the postings' block bounds. `None` when the postings give none.
    #[inline]
    fn block_of(&mut self, doc: u32, scorer: &TermScorer) -> Option<FieldBlock> {
        match self.block {
            Some(b) if doc <= b.last => Some(b),
            _ => {
                self.block = self.postings.block_max().map(|b| FieldBlock {
                    last: b.last_docid,
                    min_norm: b.min_norm(),
                    bound_tf: scorer.block_tf(self.slot, &b),
                });
                self.block
            }
        }
    }
}

/// The union of a word's fields; at least one.
pub(super) struct WordMatcher<'a, V: SearchView> {
    fields: Vec<WordField<'a, V>>,
    scorer: &'a TermScorer,
    hits: Vec<Option<FieldHit>>,
    /// The fields' block bounds of the addend, [`TermScorer::block_tf`], for [`Self::field_blocks`].
    tfs: Vec<Option<f64>>,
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
            tfs: vec![None; hits.len()],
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
        self.tfs.fill(None);
        let scorer = self.scorer;
        let mut up_to = None::<u32>;
        for field in &mut self.fields {
            let Some(block) = field.postings.shallow_advance(target)? else {
                continue;
            };
            up_to = Some(up_to.map_or(block.last_docid, |u| u.min(block.last_docid)));
            let tf = match field.bound {
                Some((last, tf)) if last == block.last_docid => tf,
                _ => {
                    let tf = scorer.block_tf(field.slot, &block);
                    field.bound = Some((block.last_docid, tf));
                    tf
                }
            };
            if let Some(slot) = self.tfs.get_mut(field.slot) {
                *slot = Some(tf);
            }
        }
        // `TermScorer::block_bound` of the same blocks, bit for bit: the same addends summed in the same order.
        Ok(up_to.map(|up_to| ScoreBound {
            up_to,
            score: scorer.bound_of_tfs(&self.tfs),
        }))
    }

    /// The current document's hit in each field of the scorer (`None` where it lacks the term), what
    /// [`Matcher::score`] scores; every field `None` when not on a document. A norm below its block's `min_norm`, or
    /// a hit whose addend is above its block's bound (a document the block's pairs do not cover), is corruption
    /// (SPEC §7.3).
    pub(super) fn field_hits(&mut self) -> Result<&[Option<FieldHit>], ReadError> {
        self.hits.fill(None);
        let Some(doc) = self.pos.doc() else {
            return Ok(&self.hits);
        };
        let scorer = self.scorer;
        for field in &mut self.fields {
            if field.postings.doc() != Some(doc) {
                continue;
            }
            let block = field.block_of(doc, scorer);
            let tf = field.postings.freq()?;
            let norm = match field.norms.as_mut() {
                Some(norms) => bounded_norm(norms, field.field, doc, block.map(|b| b.min_norm))?,
                None => 0,
            };
            if block.is_some_and(|b| scorer.product(field.slot, tf, norm) > b.bound_tf) {
                return Err(above_pairs(field.field, doc));
            }
            if let Some(slot) = self.hits.get_mut(field.slot) {
                *slot = Some(FieldHit { tf, norm });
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
        // `TermScorer::product` then `score_tf` do the f64 operations of `TermScorer::score` of one hit in the same
        // order (`score_one`), so the score is bit for bit the same; `bounded_norm` checks the norm against the
        // block, and the addend is checked against the block's bound (SPEC §7.3), as `field_hits` does.
        let scorer = self.scorer;
        if scorer.fields().len() == 1
            && let [field] = self.fields.as_mut_slice()
            && field.slot == 0
            && field.postings.doc() == Some(doc)
        {
            let block = field.block_of(doc, scorer);
            let tf = field.postings.freq()?;
            let norm = match field.norms.as_mut() {
                Some(norms) => bounded_norm(norms, field.field, doc, block.map(|b| b.min_norm))?,
                None => 0,
            };
            let weighted = scorer.product(0, tf, norm);
            if block.is_some_and(|b| weighted > b.bound_tf) {
                return Err(above_pairs(field.field, doc));
            }
            return Ok(scorer.score_tf(weighted));
        }
        Ok(scorer.score(self.field_hits()?))
    }

    fn max_score(&self) -> f64 {
        self.max
    }

    /// The fields' blocks holding their first document at or after `target`: through the first of those blocks to
    /// end, each field's documents in that range are in its block, so its bounding pairs bound them.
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
    /// block's `min_norm` and the addend against the block's bound), and offered in docid order. It stops where the
    /// per-document path would stop scoring the block: before a document when the threshold in force is at least the
    /// block's bound (`competitive` skips the rest then), so the same documents are scored, and the same corrupt
    /// document fails the search, on either path.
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
        let scorer = self.scorer;
        let block = field.block_of(doc, scorer);
        let prunes = self.pruning != Pruning::Exhaustive;
        let Some(rest) = field.postings.block_take(budget)? else {
            return Ok(0);
        };
        let mut pass = Pass {
            offer,
            threshold,
            bound: bound.score,
            // A block without bounds (none in practice: the block path runs on a segment's postings) checks no addend.
            bound_tf: block.map_or(f64::INFINITY, |b| b.bound_tf),
            prunes,
            raised: None,
            last: doc,
            scored: 0,
        };
        pass.score_runs(
            &mut field.norms,
            field.field,
            scorer,
            rest,
            block.map(|b| b.min_norm),
        )?;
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
    /// The block's bound of the field's addend ([`TermScorer::block_tf`]): a document above it is corruption.
    bound_tf: f64,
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
    /// A norm below `min_norm`, an addend above the block's bound, or a norms block that fails to read, at the
    /// document the per-document path would fail.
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
            let mut held = held;
            if let (Some(held_norms), Some(scores), Some(docs), Some(tfs)) = (
                norms_run.get(..held),
                run_scores.get_mut(..held),
                docs.get(..held),
                tfs.get(..held),
            ) && held > 0
            {
                bump(Counter::NormRunsHeld);
                if scorer.score_run(tfs, held_norms, self.bound_tf, scores) {
                    for (&d, &score) in docs.iter().zip(&*scores) {
                        if self.consider(d, score) {
                            break 'runs;
                        }
                    }
                } else {
                    // A document of the run is above the block's bound (SPEC §7.3): the whole run goes down the
                    // per-document path below, as for a norm below `min_norm`, so the search fails at that document
                    // only if the pass reaches it (an offer before it may end the block, as `competitive` would).
                    held = 0;
                }
            }
            // The rest of the run, past the held norms block (or the whole run, with a norm below `min_norm` or an
            // addend above the block's bound in the prefix), a document at a time, in order, as `Matcher::score` reads
            // them: a norms block is read (and held for the next run), and a corrupt document fails the search, at the
            // same document and after the same offers as on the per-document path, which never reaches the documents
            // past where the pass stops.
            for (&d, &tf) in docs.iter().zip(tfs).skip(held) {
                let norm = match norms.as_mut() {
                    Some(norms) => bounded_norm(norms, field, d, min_norm)?,
                    None => 0,
                };
                let weighted = scorer.product(0, tf, norm);
                if weighted > self.bound_tf {
                    return Err(above_pairs(field, d));
                }
                if self.consider(d, scorer.score_tf(weighted)) {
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
