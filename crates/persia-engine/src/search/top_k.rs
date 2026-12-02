//! The top-k collector (ROADMAP 7.4.3): a bounded heap whose order is total and deterministic.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// A matching document and its score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// The document in its view.
    pub docid: u32,
    /// Its score (SPEC §7.2).
    pub score: f64,
}

impl Hit {
    /// The rank order: a higher score first, then a lower docid; total, so the top `k` of a set of hits is always
    /// the same, whatever order they come in. `-0.0` ties with `0.0`.
    pub fn rank(&self, other: &Self) -> Ordering {
        (other.score + 0.0)
            .total_cmp(&(self.score + 0.0))
            .then(self.docid.cmp(&other.docid))
    }
}

/// [`Hit`] ordered so the heap's greatest element is the worst hit kept, the one a better hit replaces.
#[derive(Debug, Clone, Copy)]
struct Worst(Hit);

impl PartialEq for Worst {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Worst {}

impl PartialOrd for Worst {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Worst {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.rank(&other.0)
    }
}

/// Whether a hit scoring `score` is certainly not kept by a collector whose [`TopK::threshold`] is `threshold`:
/// `k` hits are kept and `score` is below the worst of them, so [`TopK::push`] would refuse it whatever its docid
/// (ROADMAP 15.2.34: a caller compares here before calling `push`, which costs a heap peek and a [`Hit::rank`]).
/// `None` (fewer than `k` kept) and a NaN score give `false`: `push` then decides as it always did. Exactly `push`'s
/// refusal where it returns `true`: `score < t` holds only for two numbers, where it is [`f64::total_cmp`]'s `Less`
/// (`-0.0` is not below `0.0` either way), the first key of [`Hit::rank`], which no docid tie-break overturns.
///
/// ```
/// use persia_engine::search::{TopK, below_threshold};
///
/// let mut top = TopK::new(1);
/// top.push(7, 2.0);
/// assert!(below_threshold(top.threshold(), 1.5));
/// assert!(!below_threshold(top.threshold(), 2.0), "a tie is `push`'s to refuse");
/// assert!(!below_threshold(None, 1.5));
/// ```
#[inline]
#[must_use]
pub fn below_threshold(threshold: Option<f64>, score: f64) -> bool {
    threshold.is_some_and(|t| score < t)
}

/// The best `k` hits pushed so far, by [`Hit::rank`]: O(log k) per hit, `k` hits of memory.
///
/// ```
/// use persia_engine::search::TopK;
///
/// let mut top = TopK::new(2);
/// for (docid, score) in [(0, 1.0), (1, 3.0), (2, 1.0), (3, 2.0)] {
///     top.push(docid, score);
/// }
/// let hits: Vec<_> = top.into_hits().iter().map(|h| (h.docid, h.score)).collect();
/// assert_eq!(hits, [(1, 3.0), (3, 2.0)]);
/// ```
#[derive(Debug, Clone)]
pub struct TopK {
    k: usize,
    heap: BinaryHeap<Worst>,
}

impl TopK {
    /// A collector of at most `k` hits; it keeps none for `k = 0`.
    pub fn new(k: usize) -> Self {
        Self {
            k,
            // A huge `k` (a deep page) should not reserve memory for hits that never come.
            heap: BinaryHeap::with_capacity(k.min(1024)),
        }
    }

    /// Offers a hit; it is kept if fewer than `k` are, or if it ranks above the worst kept one, which it replaces.
    /// A score of `-0.0` counts as `0.0`, so equal scores tie on docid. Returns whether it was kept.
    pub fn push(&mut self, docid: u32, score: f64) -> bool {
        if self.k == 0 {
            return false;
        }
        let hit = Worst(Hit {
            docid,
            score: score + 0.0,
        });
        if self.heap.len() < self.k {
            self.heap.push(hit);
            return true;
        }
        if let Some(mut worst) = self.heap.peek_mut()
            && hit < *worst
        {
            *worst = hit;
            return true;
        }
        false
    }

    /// The score a hit must beat to be kept, once `k` are: the worst kept one's. A later hit with that score and a
    /// higher docid ranks below it. `None` while fewer than `k` are kept (and always for `k = 0`).
    pub fn threshold(&self) -> Option<f64> {
        if self.k == 0 || self.heap.len() < self.k {
            return None;
        }
        self.heap.peek().map(|w| w.0.score)
    }

    /// Hits kept so far.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Whether no hit is kept.
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// The kept hits, best first.
    pub fn into_hits(self) -> Vec<Hit> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|w| w.0)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `below_threshold` refuses exactly what `push` refuses: for every score it says `true` of, a full heap with
    /// that threshold keeps nothing; where it says `false`, `push` decides (a tie, a NaN, `-0.0` against `0.0`).
    #[test]
    fn below_threshold_agrees_with_push() {
        let full = |threshold: f64| {
            let mut top = TopK::new(2);
            top.push(1, threshold + 1.0);
            top.push(2, threshold);
            assert_eq!(top.threshold(), Some(threshold));
            top
        };
        for (score, threshold) in [
            (0.5, 1.0),
            (1.0, 1.0),
            (1.5, 1.0),
            (-0.0, 0.0),
            (0.0, 0.0),
            (f64::NAN, 1.0),
            (-f64::NAN, 1.0),
            (f64::MIN_POSITIVE, 0.0),
        ] {
            let kept = full(threshold).push(9, score);
            if below_threshold(Some(threshold), score) {
                assert!(!kept, "score {score} against {threshold}: refused by both");
            }
            if !score.is_nan() {
                assert_eq!(kept, score > threshold, "score {score} against {threshold}");
            }
        }
        assert!(!below_threshold(None, 0.0), "no threshold refuses nothing");
        assert!(!below_threshold(Some(f64::NAN), 0.0));
    }
}
