//! Shared parts of the comparison harness (benches/compare/README.md). Outputs are internal, single desktop, not
//! publishable (BENCHMARKS.md §1, §12).

#![forbid(unsafe_code)]

pub mod adapter_main;
pub mod corpus;
pub mod decision;
pub mod engine;
pub mod env;
pub mod query;
pub mod relevance;
pub mod results;
pub mod rng;
pub mod schema;
pub mod stats;
pub mod sys;
pub mod trial;

/// Judged queries over the tiny corpus, so the smoke test exercises the relevance path (constructed labels: they
/// test the plumbing, never reported as nDCG; BENCHMARKS.md §6.2).
pub fn smoke_relevance() -> Vec<query::Query> {
    [
        ("solar electricity homes", "tiny-0001"),
        ("roman aqueducts water", "tiny-0002"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (text, id))| query::Query {
        id: format!("smoke-{i}"),
        kind: query::Kind::Relevance,
        words: text.split(' ').map(str::to_owned).collect(),
        filter: None,
        sort: None,
        facet: None,
        source_doc: None,
        typo: None,
        qrels: vec![query::Qrel {
            id: id.to_owned(),
            grade: 1,
        }],
    })
    .collect()
}
