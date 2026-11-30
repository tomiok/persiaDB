//! The adapter trait. One implementation per engine, each in its own binary (`adapter-<engine>`), so a timing
//! process never links two engines and its peak RSS is that engine's plus the harness.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::corpus::Doc;
use crate::query::{Kind, Query};

/// One engine knob as the adapter set it (EQUIVALENCE.md collects these per engine).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    /// The engine's own name for the knob.
    pub name: String,
    /// The value this harness sets or leaves.
    pub value: String,
    /// Why, and how it maps onto the shared definition (or where it does not).
    pub note: String,
}

impl Knob {
    /// A knob.
    pub fn new(name: &str, value: impl Into<String>, note: &str) -> Self {
        Self {
            name: name.to_owned(),
            value: value.into(),
            note: note.to_owned(),
        }
    }
}

/// What an adapter says about itself; written into every results file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// `persia`, `tantivy`, `meilisearch`.
    pub name: String,
    /// Exact version or pin (git SHA, crate version, image digest).
    pub version: String,
    /// BENCHMARKS.md §4: `embedded` or `server`.
    pub category: String,
    /// Every knob the adapter sets.
    pub knobs: Vec<Knob>,
}

/// Options the driver passes to every adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineOptions {
    /// Bring the index to this many segments before query timing (Tantivy: forced merge; BENCHMARKS.md §3.1).
    /// `None` leaves the engine's own merge policy result.
    pub target_segments: Option<u64>,
    /// Engine-specific: the persia CLI binary used to read segment counts (`persia stats --json`).
    pub persia_cli: Option<PathBuf>,
    /// Engine-specific: the Meilisearch base URL.
    pub meili_url: Option<String>,
    /// Engine-specific: the host directory bound to the Meilisearch container's data dir.
    pub meili_data: Option<PathBuf>,
    /// Engine-specific (persia, ROADMAP 15.2.21): the block cache size in decoded bytes
    /// (`OpenOptions::block_cache_bytes`); `None` leaves the engine's default. A sweep knob of `adapter-persia
    /// profile`, never set by `compare run`.
    #[serde(default)]
    pub block_cache_bytes: Option<u64>,
    /// Engine-specific (persia, ROADMAP 15.2.21): the projection of every timed request (`"none"` or `"all"`,
    /// SPEC §7.5.1); `None` is `"none"`, the id alone, as on every engine. A sweep knob of `adapter-persia
    /// profile`, never set by `compare run`.
    #[serde(default)]
    pub projection: Option<String>,
}

/// One search's result, reduced to what the harness checks and scores.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// Hit document ids, best first, at most `k`.
    pub ids: Vec<String>,
    /// Relaxation level or tolerance that answered (persia `relaxation.level`), when the engine reports one.
    pub level: Option<String>,
    /// Whether a time budget cut the search (persia `relaxation.truncated`).
    pub truncated: bool,
    /// Number of facet values returned, for facet queries.
    pub facet_values: usize,
}

/// Segments before and after the query-timing preparation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segments {
    /// After the bulk load and its commits, before any forced merge.
    pub after_load: Option<u64>,
    /// When query timing starts.
    pub at_query: Option<u64>,
}

/// A search engine under test.
pub trait Engine: Sized {
    /// Self-description (version, knobs). Called without an index.
    fn info(opts: &EngineOptions) -> Result<EngineInfo>;

    /// A new, empty index in `dir` (which exists and is empty).
    fn create(dir: &Path, opts: &EngineOptions) -> Result<Self>;

    /// Adds a batch of documents. Not durable by itself.
    fn index(&mut self, docs: &[Doc]) -> Result<()>;

    /// Makes everything indexed so far durable and visible to search: synced before it returns
    /// (BENCHMARKS.md §3.9).
    fn commit(&mut self) -> Result<()>;

    /// Waits for background merges and brings the index to `opts.target_segments` where the engine allows it.
    /// Called once after the bulk load, before any query is timed.
    fn prepare_queries(&mut self, opts: &EngineOptions) -> Result<Segments>;

    /// The relaxation variants this engine runs for [`Kind::is_relaxing`] rows. The first is the exact one.
    fn variants() -> &'static [&'static str];

    /// The relevance variants this engine runs. The first is the one DECISION.md compares.
    fn relevance_variants() -> &'static [&'static str];

    /// `Some(reason)` when the engine cannot run `kind` equivalently: the row is reported `unsupported`, never
    /// as a zero or a win (BENCHMARKS.md §7.3).
    fn unsupported(kind: Kind) -> Option<&'static str>;

    /// Runs `query` and returns at most `k` hits. `variant` is one of [`Engine::variants`] for relaxing rows,
    /// [`Engine::relevance_variants`] for relevance, and `exact` for every other row.
    fn search(&mut self, query: &Query, variant: &str, k: usize) -> Result<Outcome>;

    /// Called, untimed, before a run of searches of one `variant`. Engines whose tolerance is an index setting
    /// rather than a search parameter (Meilisearch's `typoTolerance`) switch it here.
    fn select_variant(&mut self, variant: &str) -> Result<()> {
        let _ = variant;
        Ok(())
    }

    /// Peak memory of the engine's own process when it is not this one (a server), kB.
    fn server_peak_kb(&self) -> Option<u64> {
        None
    }

    /// The engine's own counters since its open, when it has any (persia: its block cache's hits, misses, entries,
    /// bytes and capacity, SPEC §10.6). Read by `adapter-<engine> profile` around its passes (ROADMAP 15.2.21);
    /// never a measured row.
    fn counters(&self) -> Option<std::collections::BTreeMap<String, u64>> {
        None
    }

    /// Live documents, as a search sees them.
    fn doc_count(&mut self) -> Result<u64>;

    /// The stored `body` of `id`.
    fn fetch_body(&mut self, id: &str) -> Result<Option<String>>;

    /// Bytes of the files needed to serve the index in `dir` after a quiescent commit (engine closed).
    fn size_on_disk(dir: &Path, opts: &EngineOptions) -> Result<u64> {
        let _ = opts;
        crate::sys::dir_size(dir)
    }

    /// Closes, releasing every file and joining background threads.
    fn close(self) -> Result<()>;

    /// Opens the existing index in `dir` in a state ready to search. Timed as the cold open.
    fn open_cold(dir: &Path, opts: &EngineOptions) -> Result<Self>;

    /// Files whose page cache the cold condition evicts.
    fn index_files(dir: &Path) -> Vec<PathBuf> {
        crate::sys::files_under(dir)
    }
}
