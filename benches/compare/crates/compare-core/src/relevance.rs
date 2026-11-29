//! Relevance metrics on official qrels (BENCHMARKS.md §8): MRR@10, nDCG@10, recall@10.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::query::Qrel;

/// Reciprocal rank of the first relevant hit within the first `k`, 0 when none.
pub fn reciprocal_rank(hits: &[String], qrels: &[Qrel], k: usize) -> f64 {
    hits.iter()
        .take(k)
        .position(|h| qrels.iter().any(|q| q.grade > 0 && &q.id == h))
        .map_or(0.0, |i| 1.0 / (i as f64 + 1.0))
}

/// nDCG@k with gain `2^grade - 1` and the log2 discount; the ideal ranking is the judgments sorted by grade.
pub fn ndcg(hits: &[String], qrels: &[Qrel], k: usize) -> f64 {
    let grades: HashMap<&str, u8> = qrels.iter().map(|q| (q.id.as_str(), q.grade)).collect();
    let gain = |g: u8| f64::from((1u32 << g.min(16)) - 1);
    let discount = |i: usize| 1.0 / (i as f64 + 2.0).log2();
    let dcg: f64 = hits
        .iter()
        .take(k)
        .enumerate()
        .map(|(i, h)| gain(*grades.get(h.as_str()).unwrap_or(&0)) * discount(i))
        .sum();
    let mut ideal: Vec<u8> = qrels.iter().map(|q| q.grade).filter(|&g| g > 0).collect();
    ideal.sort_unstable_by(|a, b| b.cmp(a));
    let idcg: f64 = ideal
        .iter()
        .take(k)
        .enumerate()
        .map(|(i, &g)| gain(g) * discount(i))
        .sum();
    if idcg > 0.0 { dcg / idcg } else { 0.0 }
}

/// Fraction of the relevant documents found in the first `k`.
pub fn recall(hits: &[String], qrels: &[Qrel], k: usize) -> f64 {
    let relevant = qrels.iter().filter(|q| q.grade > 0).count();
    if relevant == 0 {
        return 0.0;
    }
    let found = qrels
        .iter()
        .filter(|q| q.grade > 0 && hits.iter().take(k).any(|h| h == &q.id))
        .count();
    found as f64 / relevant as f64
}

/// Mean metrics over a query set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RelevanceScore {
    /// Judged queries run.
    pub queries: usize,
    /// Mean reciprocal rank at 10.
    pub mrr10: f64,
    /// Mean nDCG@10.
    pub ndcg10: f64,
    /// Mean recall@10.
    pub recall10: f64,
    /// Queries that returned no hit.
    pub zero_results: usize,
}

/// Accumulates [`RelevanceScore`].
#[derive(Debug, Default)]
pub struct RelevanceAcc {
    n: usize,
    mrr: f64,
    ndcg: f64,
    recall: f64,
    zero: usize,
}

impl RelevanceAcc {
    /// Adds one query's hits.
    pub fn add(&mut self, hits: &[String], qrels: &[Qrel]) {
        self.n += 1;
        self.mrr += reciprocal_rank(hits, qrels, 10);
        self.ndcg += ndcg(hits, qrels, 10);
        self.recall += recall(hits, qrels, 10);
        if hits.is_empty() {
            self.zero += 1;
        }
    }

    /// The means.
    pub fn finish(&self) -> RelevanceScore {
        let d = self.n.max(1) as f64;
        RelevanceScore {
            queries: self.n,
            mrr10: self.mrr / d,
            ndcg10: self.ndcg / d,
            recall10: self.recall / d,
            zero_results: self.zero,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(ids: &[&str]) -> Vec<Qrel> {
        ids.iter()
            .map(|i| Qrel {
                id: (*i).to_owned(),
                grade: 1,
            })
            .collect()
    }
    fn h(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn known_values() {
        assert_eq!(reciprocal_rank(&h(&["x", "a"]), &q(&["a"]), 10), 0.5);
        assert_eq!(reciprocal_rank(&h(&["x"]), &q(&["a"]), 10), 0.0);
        assert!((ndcg(&h(&["a"]), &q(&["a"]), 10) - 1.0).abs() < 1e-12);
        // Relevant at rank 2 of one: 1/log2(3).
        assert!((ndcg(&h(&["x", "a"]), &q(&["a"]), 10) - 1.0 / 3f64.log2()).abs() < 1e-12);
        assert_eq!(recall(&h(&["a", "x"]), &q(&["a", "b"]), 10), 0.5);
        // Hits past k do not count.
        let many: Vec<String> = (0..10)
            .map(|i| format!("x{i}"))
            .chain(["a".to_owned()])
            .collect();
        assert_eq!(reciprocal_rank(&many, &q(&["a"]), 10), 0.0);
    }

    #[test]
    fn means() {
        let mut acc = RelevanceAcc::default();
        acc.add(&h(&["a"]), &q(&["a"]));
        acc.add(&[], &q(&["a"]));
        let s = acc.finish();
        assert_eq!((s.queries, s.zero_results), (2, 1));
        assert!((s.mrr10 - 0.5).abs() < 1e-12);
    }
}
