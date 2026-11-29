//! The results files. One [`TrialReport`] per (engine, repetition), written by an adapter; one [`RunResults`] per
//! tier, written by the driver and read by `compare verdict`. Schema version 1 (BENCHMARKS.md §10.4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::engine::{EngineInfo, EngineOptions, Segments};
use crate::env::Env;
use crate::relevance::RelevanceScore;
use crate::stats::{Spread, Summary};
use crate::sys::{CacheDrop, Quiet};

/// Results schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// The correctness pass (BENCHMARKS.md §3.2 layer 2). Timing rows are written only when it passed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Correctness {
    /// Every check passed.
    pub passed: bool,
    /// Documents in the corpus file.
    pub expected_docs: u64,
    /// Documents the engine reports.
    pub doc_count: u64,
    /// Planted documents in the corpus.
    pub planted_total: usize,
    /// Planted documents an exact query for their token returned as its only hit.
    pub planted_found: usize,
    /// Sampled documents whose stored body was fetched back.
    pub roundtrip_total: usize,
    /// Of those, bodies equal to the corpus.
    pub roundtrip_ok: usize,
    /// What failed, one line each.
    pub failures: Vec<String>,
}

/// The bulk load (`index.bulk`, BENCHMARKS.md §7.2): durable commit after every batch, inside the interval.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Indexing {
    /// Documents indexed.
    pub docs: u64,
    /// Documents per batch; one durable commit per batch.
    pub batch_size: usize,
    /// Batches (= commits).
    pub batches: u64,
    /// Time inside `index` and `commit` calls, seconds. Reading and parsing the corpus is outside it.
    pub engine_seconds: f64,
    /// `docs / engine_seconds`.
    pub docs_per_s: f64,
    /// Latency of each `commit` call.
    pub commit: Summary,
}

/// The cold open (`open.cold`, BENCHMARKS.md §7.6).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenCold {
    /// How the OS cache drop went.
    pub cache_drop: CacheDrop,
    /// `open_cold` until ready, ms.
    pub open_ms: f64,
    /// The first query after it, ms.
    pub first_query_ms: f64,
}

/// One query row of one repetition.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// Latency percentiles over every timed pass.
    pub latency: Summary,
    /// Queries per second, one thread: samples over the time spent in this row's searches.
    pub qps: f64,
    /// Distinct queries in the row.
    pub queries: usize,
    /// Searches that returned no hit, over every pass.
    pub zero_results: u64,
    /// Set when a search failed: the row stops and is reported `failed: <reason>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// What a relaxing row (typo, over-constrained) returned (BENCHMARKS.md §8, ROADMAP 8.4.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RelaxQuality {
    /// Queries.
    pub queries: usize,
    /// Queries with no hit.
    pub zero_results: usize,
    /// Queries whose source document is in the top 10: precision against the ground truth.
    pub source_in_top10: usize,
    /// `source_in_top10 / queries`.
    pub precision_at10: f64,
    /// `zero_results / queries`.
    pub zero_result_rate: f64,
    /// Queries per answering level (persia `relaxation.level`), when the engine reports one.
    pub levels: BTreeMap<String, usize>,
    /// Queries a time budget cut.
    pub truncated: usize,
}

/// Process memory, kB (`/proc/self/status`; harness included, corpus streamed so it adds little).
#[allow(clippy::struct_field_names)] // every field is a kB figure, and says so
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rss {
    /// `VmHWM` at the end of the bulk load.
    pub peak_index_kb: Option<u64>,
    /// `VmRSS` after the cold open, before queries.
    pub after_open_kb: Option<u64>,
    /// `VmHWM` over the query phase (reset after the open when the kernel allows).
    pub peak_query_kb: Option<u64>,
    /// Peak of the engine's own process over the load, when it is not this one (Meilisearch container, cgroup
    /// `memory.peak`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_peak_index_kb: Option<u64>,
    /// The same over the query phase (the container restarts at the cold open, which resets the peak).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_peak_query_kb: Option<u64>,
}

/// One adapter process's work: one repetition for one engine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrialReport {
    /// The engine and its knobs.
    pub engine: Option<EngineInfo>,
    /// The correctness pass on this repetition's index.
    pub correctness: Correctness,
    /// Bulk load.
    pub indexing: Indexing,
    /// Segment counts.
    pub segments: Segments,
    /// Index bytes after a quiescent commit.
    pub size_bytes: u64,
    /// Cold open.
    pub open_cold: OpenCold,
    /// Warm rows: `<kind>` for exact rows, `<kind>/<variant>` for relaxing rows.
    pub rows: BTreeMap<String, Row>,
    /// The first pass after the cold open, same keys.
    pub cold_rows: BTreeMap<String, Row>,
    /// Relevance per variant.
    pub relevance: BTreeMap<String, RelevanceScore>,
    /// Relaxing rows' quality, `<kind>/<variant>`.
    pub relaxation: BTreeMap<String, RelaxQuality>,
    /// Rows the engine cannot run equivalently, with the reason.
    pub unsupported: BTreeMap<String, String>,
    /// Memory.
    pub rss: Rss,
    /// CPU seconds this process and its waited-for children used (`/proc/self/stat`), read just before the report
    /// is returned: the driver subtracts it to measure what other processes used meanwhile.
    #[serde(default)]
    pub cpu_seconds: f64,
}

/// One repetition of one engine, as the driver logged it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repetition {
    /// 0 is the warm-up repetition (discarded); 1.. are measured.
    pub rep: usize,
    /// Engine name.
    pub engine: String,
    /// Position of the engine in this repetition's order.
    pub order: usize,
    /// Wall-clock start, seconds since the Unix epoch (BENCHMARKS.md §3.3).
    pub started_unix: u64,
    /// The machine check before the trial.
    pub before: Quiet,
    /// The machine check after the trial.
    pub after: Quiet,
    /// CPU temperatures after the trial.
    pub temps_after_c: Vec<(String, f64)>,
    /// The adapter's report.
    pub report: TrialReport,
}

/// A repetition set (every engine once) the protocol threw away, and why. Never deleted from the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Discard {
    /// The repetition number.
    pub rep: usize,
    /// Why (load spike, competing process, throttling).
    pub reason: String,
    /// The repetitions of the set, kept for the record.
    pub repetitions: Vec<Repetition>,
}

/// One summarized metric of one engine across measured repetitions.
pub type Summaries = BTreeMap<String, Spread>;

/// One tier's results: what `compare run` writes and `compare verdict` reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResults {
    /// [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// [`crate::env::LABEL`].
    pub label: String,
    /// `<date>-<tier>-<short sha>`.
    pub run_id: String,
    /// `200k`, `500k`, `1m`, or `tiny` for smoke runs.
    pub tier: String,
    /// Corpus file, its SHA-256 and document count.
    pub corpus: (String, String, u64),
    /// Query file and its SHA-256.
    pub queries: (String, String),
    /// Relevance query file and its SHA-256, when relevance ran.
    pub relevance_queries: Option<(String, String)>,
    /// The protocol parameters as run.
    pub protocol: Protocol,
    /// Machine.
    pub env: Env,
    /// Whether the run meets the protocol: every repetition quiet, enough of them, governor `performance`.
    /// `compare verdict` reports an ineligible run as ineligible, not as a verdict.
    pub eligible: bool,
    /// Why not, when not.
    pub ineligible_reasons: Vec<String>,
    /// The correctness pass per engine (before any timing).
    pub correctness: BTreeMap<String, Correctness>,
    /// Engines and their knobs.
    pub engines: BTreeMap<String, EngineInfo>,
    /// Every kept repetition, warm-up included (rep 0).
    pub repetitions: Vec<Repetition>,
    /// Discarded repetition sets.
    pub discards: Vec<Discard>,
    /// `engine -> metric -> spread` over measured repetitions (rep ≥ 1).
    pub summary: BTreeMap<String, Summaries>,
}

/// The run protocol parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Protocol {
    /// Measured repetitions (warm-up excluded).
    pub repetitions: usize,
    /// Timed passes over the query set per repetition.
    pub passes: usize,
    /// Untimed passes before them.
    pub warmup_passes: usize,
    /// Documents per batch and durable commit.
    pub batch_size: usize,
    /// Result window.
    pub k: usize,
    /// Load-average ceiling of the quiet check.
    pub max_load: f64,
    /// Engine order of each repetition, rotated.
    pub orders: Vec<Vec<String>>,
    /// Options passed to adapters.
    pub options: EngineOptions,
    /// Generator seed of the query file.
    pub seed: Option<u64>,
}
