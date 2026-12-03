//! The bounding pairs of a postings block (SPEC §5.3.2, ADR-0071, ROADMAP 15.2.33): what a `Skip` entry stores in
//! place of one `(max_tf, min_norm)` pair, the writer's choice of them, and the coverage check `Segment::verify`
//! and the tests make. Pure: no I/O, no floating-point in anything a reader depends on.

use super::norms;

/// The most bounding pairs a `Skip` entry holds (SPEC §5.3.2).
pub const BLOCK_PAIRS: usize = 4;

/// One bounding pair of a postings block (SPEC §5.3.2): it *covers* a document whose frequency is at most `tf` and
/// whose norm byte is at least `norm`, and so scores at least that document under any statistics (SPEC §7.2: the
/// score is monotonic in the frequency and antitone in the norm byte). A pair with `tf` 0 is an unused slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockPair {
    /// The frequency, at least 1 for a used pair.
    pub tf: u32,
    /// The norm byte (SPEC §5.3.4); 0 for a `keyword` field.
    pub norm: u8,
}

impl BlockPair {
    /// An unused slot.
    pub const NONE: Self = Self { tf: 0, norm: 0 };

    /// Whether the pair covers a document with frequency `tf` and norm byte `norm`.
    #[inline]
    #[must_use]
    pub fn covers(self, tf: u32, norm: u8) -> bool {
        tf <= self.tf && norm >= self.norm
    }
}

/// Whether some pair of `pairs` covers a document with frequency `tf` and norm byte `norm` (SPEC §5.3.2).
#[must_use]
pub fn covered(pairs: &[BlockPair], tf: u32, norm: u8) -> bool {
    pairs.iter().any(|p| p.covers(tf, norm))
}

/// The length normalization a writer chooses a block's pairs under (SPEC §5.3.2): the field's `b` and the
/// segment's own average field length. The choice is the writer's; a reader depends only on the pairs covering
/// the block, so no reader ever evaluates this.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Normalization {
    /// The field's `b`, in `0..=1` (0 for a `keyword` field).
    pub(crate) b: f64,
    /// The segment's average field length, at least 1.
    pub(crate) avglen: f64,
}

impl Normalization {
    /// The line value `1/tf + r · len/tf` of a pair with `r = b / ((1 − b) · avglen)`: the smaller, the higher the
    /// pair scores under this normalization (`tf~ = tf / (1 − b + b · len/avglen)` is `1 / ((1 − b) · value)`).
    /// `b = 1` compares `len/tf` alone (the `1 − b` factor vanishes), `b = 0` compares `1/tf` alone.
    fn line(self, pair: BlockPair) -> f64 {
        let tf = f64::from(pair.tf.max(1));
        let len = f64::from(norms::decode(pair.norm));
        if self.b >= 1.0 {
            len / tf
        } else if self.b <= 0.0 {
            1.0 / tf
        } else {
            let r = self.b / ((1.0 - self.b) * self.avglen.max(1.0));
            1.0 / tf + r * len / tf
        }
    }
}

/// The bounding pairs of a block whose documents have the `(tf, norm)` pairs in `docs` (SPEC §5.3.2, ADR-0071
/// decision 3): the frontier, the documents' pairs no other covers, in `tf` descending order; when longer than
/// [`BLOCK_PAIRS`], its neighbours merged into that many groups, each stored as the pair covering its group (its
/// largest `tf`, its smallest `norm`), the groups chosen so that the bound under `normalization` is tightest (the
/// smallest line value of the groups' pairs as large as possible, by a max-min dynamic programme; ties broken by
/// the earliest start of each group, walking back from the last group). Every document is covered by some pair, the pairs have `tf` strictly decreasing and `norm`
/// strictly decreasing too (no pair covers another), the first has the block's largest `tf` and the last its smallest `norm`. `docs` is reordered.
///
/// Deterministic in `docs` and `normalization` (IEEE arithmetic in a fixed order), so a merge and a flush of the same
/// documents write the same pairs (SPEC §5.5).
pub(crate) fn bounding_pairs(
    docs: &mut [BlockPair],
    normalization: Normalization,
) -> [BlockPair; BLOCK_PAIRS] {
    let mut out = [BlockPair::NONE; BLOCK_PAIRS];
    // The frontier: by `tf` descending (ties by `norm` ascending), keep a pair when its norm is below every norm
    // before it; the ones dropped are covered by the one kept before them.
    docs.sort_unstable_by(|a, b| b.tf.cmp(&a.tf).then(a.norm.cmp(&b.norm)));
    let mut frontier = Vec::with_capacity(docs.len().min(BLOCK_PAIRS * 4));
    let mut best_norm: Option<u8> = None;
    for &p in docs.iter() {
        if p.tf == 0 {
            continue;
        }
        if best_norm.is_none_or(|n| p.norm < n) {
            frontier.push(p);
            best_norm = Some(p.norm);
        }
    }
    if frontier.len() <= BLOCK_PAIRS {
        for (slot, p) in out.iter_mut().zip(&frontier) {
            *slot = *p;
        }
        return out;
    }
    let m = frontier.len();
    // The covering pair of the group `frontier[i..j]`: the first's `tf` (the largest), the last's `norm` (the
    // smallest), and its line value under the normalization.
    let group = |i: usize, j: usize| BlockPair {
        tf: frontier.get(i).map_or(0, |p| p.tf),
        norm: frontier.get(j.wrapping_sub(1)).map_or(0, |p| p.norm),
    };
    let value = |i: usize, j: usize| normalization.line(group(i, j));
    // `best[k][j]`: the largest achievable smallest line value when `frontier[..j]` is cut into `k + 1` groups;
    // `cut[k][j]` the start of the last group that achieves it (the earliest start on ties).
    let mut best = vec![vec![f64::NEG_INFINITY; m + 1]; BLOCK_PAIRS];
    let mut cut = vec![vec![0_usize; m + 1]; BLOCK_PAIRS];
    for j in 1..=m {
        if let Some(b) = best.get_mut(0).and_then(|row| row.get_mut(j)) {
            *b = value(0, j);
        }
    }
    for k in 1..BLOCK_PAIRS {
        for j in (k + 1)..=m {
            let mut acc = f64::NEG_INFINITY;
            let mut at = k;
            for i in k..j {
                let prev = best
                    .get(k - 1)
                    .and_then(|row| row.get(i))
                    .copied()
                    .unwrap_or(f64::NEG_INFINITY);
                let v = prev.min(value(i, j));
                if v > acc {
                    acc = v;
                    at = i;
                }
            }
            if let Some(b) = best.get_mut(k).and_then(|row| row.get_mut(j)) {
                *b = acc;
            }
            if let Some(c) = cut.get_mut(k).and_then(|row| row.get_mut(j)) {
                *c = at;
            }
        }
    }
    // More groups never loosen the bound (a group's pair covers the pairs of any split of it), so exactly
    // `BLOCK_PAIRS` groups; walk the cuts back from the end.
    let mut j = m;
    for k in (0..BLOCK_PAIRS).rev() {
        let i = if k == 0 {
            0
        } else {
            cut.get(k).and_then(|row| row.get(j)).copied().unwrap_or(0)
        };
        if let Some(slot) = out.get_mut(k) {
            *slot = group(i, j);
        }
        j = i;
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn pairs_of(docs: &[(u32, u8)], b: f64, avglen: f64) -> Vec<BlockPair> {
        let mut v: Vec<BlockPair> = docs
            .iter()
            .map(|&(tf, norm)| BlockPair { tf, norm })
            .collect();
        let out = bounding_pairs(&mut v, Normalization { b, avglen });
        out.iter().copied().take_while(|p| p.tf != 0).collect()
    }

    #[test]
    fn a_frontier_that_fits_is_stored_whole() {
        // (8, 12) covers nothing else; (1, 1) is the shortest; (3, 5) is between.
        let pairs = pairs_of(
            &[(1, 9), (8, 12), (3, 5), (1, 1), (2, 7), (3, 6)],
            0.75,
            10.0,
        );
        assert_eq!(
            pairs,
            [
                BlockPair { tf: 8, norm: 12 },
                BlockPair { tf: 3, norm: 5 },
                BlockPair { tf: 1, norm: 1 }
            ]
        );
    }

    #[test]
    fn one_document_covering_all_is_one_pair() {
        let pairs = pairs_of(&[(2, 3), (1, 5), (1, 3), (2, 9)], 0.75, 10.0);
        assert_eq!(pairs, [BlockPair { tf: 2, norm: 3 }]);
    }

    #[test]
    fn a_keyword_block_is_one_pair() {
        let pairs = pairs_of(&[(1, 0), (3, 0), (2, 0)], 0.0, 1.0);
        assert_eq!(pairs, [BlockPair { tf: 3, norm: 0 }]);
    }

    #[test]
    fn a_long_frontier_is_merged_into_four_groups_tightest_under_the_normalization() {
        // Six frontier points; under b = 0.75 and a short average the shortest documents score highest, so the
        // merge keeps the low-norm end exact and merges the high-tf, long end.
        let docs = [(9, 60), (7, 50), (5, 40), (4, 30), (2, 20), (1, 10)];
        let pairs = pairs_of(&docs, 0.75, 12.0);
        assert_eq!(pairs.len(), 4);
        assert_eq!(pairs[0].tf, 9);
        assert_eq!(pairs[3].norm, 10);
        for &(tf, norm) in &docs {
            assert!(
                covered(&pairs, tf, norm),
                "{tf} {norm} uncovered by {pairs:?}"
            );
        }
        // Under b = 0 (frequency alone) the high-tf end is kept exact instead.
        let by_tf = pairs_of(&docs, 0.0, 12.0);
        assert_eq!(by_tf[0], BlockPair { tf: 9, norm: 60 });
        assert_eq!(by_tf[1], BlockPair { tf: 7, norm: 50 });
        assert_ne!(pairs, by_tf);
    }

    proptest! {
        #[test]
        fn pairs_cover_every_document_and_are_ordered(
            docs in prop::collection::vec((1_u32..40, any::<u8>()), 1..128),
            b in 0.0_f64..=1.0,
            avglen in 1.0_f64..1000.0,
        ) {
            let pairs = pairs_of(&docs, b, avglen);
            prop_assert!(!pairs.is_empty() && pairs.len() <= BLOCK_PAIRS);
            for w in pairs.windows(2) {
                prop_assert!(w[1].tf < w[0].tf && w[1].norm < w[0].norm, "{pairs:?}");
            }
            let max_tf = docs.iter().map(|d| d.0).max().unwrap();
            let min_norm = docs.iter().map(|d| d.1).min().unwrap();
            prop_assert_eq!((pairs[0].tf, pairs[pairs.len() - 1].norm), (max_tf, min_norm));
            for &(tf, norm) in &docs {
                prop_assert!(covered(&pairs, tf, norm), "{} {} by {:?}", tf, norm, pairs);
            }
            // Every stored pair is a document's own pair or covers one: it never exceeds the block's extremes.
            for p in &pairs {
                prop_assert!(p.tf <= max_tf && p.norm >= min_norm);
            }
        }

        /// The DP's cut is the best one (ADR-0071 decision 3): on frontiers of 5 to 9 pairs (a staircase: `tf` and
        /// `norm` both strictly decreasing, so every document is on the frontier), the smallest line value of the
        /// stored pairs equals, bit for bit, the largest such value over every cut into four groups, by brute force.
        #[test]
        fn the_merge_is_the_tightest_cut_into_four_groups(
            tfs in prop::collection::btree_set(1_u32..200, 5..=9),
            norms in prop::collection::btree_set(any::<u8>(), 9),
            b in 0.0_f64..=1.0,
            avglen in 1.0_f64..1000.0,
        ) {
            let m = tfs.len();
            // Pair the largest `tf` with the largest norm, and so on down: a frontier of `m` pairs, `tf` descending.
            let frontier: Vec<BlockPair> = tfs
                .iter()
                .rev()
                .zip(norms.iter().rev())
                .map(|(&tf, &norm)| BlockPair { tf, norm })
                .collect();
            prop_assume!(frontier.len() == m);
            let normalization = Normalization { b, avglen };
            let mut docs = frontier.clone();
            let stored = bounding_pairs(&mut docs, normalization);
            let value = |pairs: &[BlockPair]| {
                pairs.iter().map(|&p| normalization.line(p)).fold(f64::INFINITY, f64::min)
            };
            let got = value(&stored);
            let group = |i: usize, j: usize| BlockPair { tf: frontier[i].tf, norm: frontier[j - 1].norm };
            let mut best = f64::NEG_INFINITY;
            for c1 in 1..m {
                for c2 in c1 + 1..m {
                    for c3 in c2 + 1..m {
                        let v = value(&[group(0, c1), group(c1, c2), group(c2, c3), group(c3, m)]);
                        best = best.max(v);
                    }
                }
            }
            prop_assert_eq!(got.to_bits(), best.to_bits(), "stored {:?}", stored);
        }

        #[test]
        fn the_same_documents_in_any_order_give_the_same_pairs(
            docs in prop::collection::vec((1_u32..40, any::<u8>()), 1..128),
            seed in any::<u64>(),
        ) {
            let mut shuffled = docs.clone();
            let mut x = seed | 1;
            for i in (1..shuffled.len()).rev() {
                x ^= x << 13; x ^= x >> 7; x ^= x << 17;
                let j = usize::try_from(x % (i as u64 + 1)).unwrap();
                shuffled.swap(i, j);
            }
            prop_assert_eq!(pairs_of(&docs, 0.75, 50.0), pairs_of(&shuffled, 0.75, 50.0));
        }
    }
}
