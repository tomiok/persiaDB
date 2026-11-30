//! One repetition of one engine: bulk load with durable commits, the correctness pass, then (only if it passed)
//! size, cold open, the cold first pass, warm-up, the timed passes, relaxation quality and relevance.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::corpus::{CorpusReader, planted_token};
use crate::engine::{Engine, EngineOptions};
use crate::query::{Kind, Query, read_queries};
use crate::relevance::RelevanceAcc;
use crate::results::{Correctness, Indexing, OpenCold, RelaxQuality, Row, TrialReport};
use crate::schema::K;
use crate::stats::Latencies;
use crate::sys::{
    evict_page_cache, process_ticks, reset_peak_rss, self_status_kb, ticks_per_second,
};

/// What the driver asks an adapter to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrialConfig {
    /// Canonical corpus JSONL.
    pub corpus: PathBuf,
    /// Timed queries JSONL.
    pub queries: PathBuf,
    /// Relevance queries JSONL (with qrels), if any.
    pub relevance: Option<PathBuf>,
    /// Empty directory for the index; the adapter leaves it in place for the driver to remove.
    pub dir: PathBuf,
    /// Documents per batch and durable commit.
    pub batch_size: usize,
    /// Timed passes.
    pub passes: usize,
    /// Untimed passes first.
    pub warmup_passes: usize,
    /// Stop after the correctness pass (the pre-timing pass of the protocol).
    pub correctness_only: bool,
    /// Engine options.
    pub options: EngineOptions,
}

/// What `adapter-<engine> profile` runs (ROADMAP 15.2.9): passes over the rows of `kinds` alone, on an index an
/// earlier `trial` left in `dir` (`correctness_only: true` leaves it). No load, no cold open timing, no correctness
/// pass, no eligibility: it exists so a profiler can be attached to one row's searches, warm. Its numbers are
/// context, never a measured row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileConfig {
    /// The index directory of an earlier trial.
    pub dir: PathBuf,
    /// Timed queries JSONL (the tier's query file).
    pub queries: PathBuf,
    /// The rows to run; the others are skipped.
    pub kinds: Vec<Kind>,
    /// Timed passes.
    pub passes: usize,
    /// Untimed passes first.
    pub warmup_passes: usize,
    /// Engine options.
    pub options: EngineOptions,
}

/// What [`profile`] prints: the rows, and the engine's counters ([`Engine::counters`]) read after the warm-up
/// passes and after the timed passes, so a sweep (ROADMAP 15.2.21) reads the timed passes' difference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profiled {
    /// The options the run was given (the sweep's knobs among them).
    pub options: EngineOptions,
    /// The rows' latencies: context, never a measured row.
    pub rows: BTreeMap<String, Row>,
    /// The engine's counters after the warm-up passes, when it has any.
    pub counters_after_warmup: Option<BTreeMap<String, u64>>,
    /// The engine's counters after the timed passes, when it has any.
    pub counters_after_timed: Option<BTreeMap<String, u64>>,
}

/// Runs the rows of [`ProfileConfig::kinds`] on an existing index: the engine's cold open, the warm-up passes, then
/// the timed passes, as [`run`] times its warm rows (the same plan order and the same `K`).
pub fn profile<E: Engine>(cfg: &ProfileConfig) -> Result<Profiled> {
    let queries = read_queries(&cfg.queries)?;
    let mut engine = E::open_cold(&cfg.dir, &cfg.options)?;
    let plan: Vec<_> = plan::<E>(&queries)
        .into_iter()
        .filter(|(_, q, _)| cfg.kinds.contains(&q.kind))
        .collect();
    if plan.is_empty() {
        bail!("no runnable query of the kinds {:?}", cfg.kinds);
    }
    for _ in 0..cfg.warmup_passes {
        timed_passes(&mut engine, &plan, 1, &mut None)?;
    }
    let counters_after_warmup = engine.counters();
    let rows = timed_passes(&mut engine, &plan, cfg.passes, &mut None)?;
    let counters_after_timed = engine.counters();
    engine.close()?;
    Ok(Profiled {
        options: cfg.options.clone(),
        rows,
        counters_after_warmup,
        counters_after_timed,
    })
}

/// How many stored bodies the correctness pass fetches back.
const ROUNDTRIP_SAMPLE: usize = 100;

/// Runs one trial.
pub fn run<E: Engine>(cfg: &TrialConfig) -> Result<TrialReport> {
    let mut report = run_inner::<E>(cfg)?;
    report.cpu_seconds =
        process_ticks(std::process::id()).map_or(0.0, |t| t as f64 / ticks_per_second());
    Ok(report)
}

fn run_inner<E: Engine>(cfg: &TrialConfig) -> Result<TrialReport> {
    let mut report = TrialReport {
        engine: Some(E::info(&cfg.options)?),
        ..TrialReport::default()
    };
    let queries = read_queries(&cfg.queries)?;
    std::fs::create_dir_all(&cfg.dir)?;
    reset_peak_rss();

    let mut engine = E::create(&cfg.dir, &cfg.options)?;
    let load = bulk_load(&mut engine, cfg)?;
    report.indexing = load.indexing;
    report.rss.peak_index_kb = self_status_kb("VmHWM");
    report.rss.server_peak_index_kb = engine.server_peak_kb();
    report.segments = engine.prepare_queries(&cfg.options)?;
    report.correctness = correctness(&mut engine, &load.planted, &load.sample, load.indexing_docs)?;
    if !report.correctness.passed || cfg.correctness_only {
        engine.close()?;
        report.size_bytes = E::size_on_disk(&cfg.dir, &cfg.options)?;
        return Ok(report);
    }
    engine.close()?;
    report.size_bytes = E::size_on_disk(&cfg.dir, &cfg.options)?;

    let cache_drop = evict_page_cache(&E::index_files(&cfg.dir));
    let t = Instant::now();
    let mut engine = E::open_cold(&cfg.dir, &cfg.options)?;
    let open_ms = ms(t.elapsed());
    let first = queries
        .iter()
        .find(|q| q.kind == Kind::Term)
        .context("no term query")?;
    engine.select_variant("exact")?;
    let t = Instant::now();
    engine.search(first, "exact", K)?;
    report.open_cold = OpenCold {
        cache_drop,
        open_ms,
        first_query_ms: ms(t.elapsed()),
    };
    report.rss.after_open_kb = self_status_kb("VmRSS");
    let query_peak_tracked = reset_peak_rss();

    for kind in Kind::TIMED {
        if let Some(reason) = E::unsupported(kind) {
            report
                .unsupported
                .insert(kind.name().to_owned(), reason.to_owned());
        }
    }
    let plan = plan::<E>(&queries);
    report.cold_rows = timed_passes(&mut engine, &plan, 1, &mut None)?;
    for _ in 0..cfg.warmup_passes {
        timed_passes(&mut engine, &plan, 1, &mut None)?;
    }
    let mut quality = Some(BTreeMap::new());
    report.rows = timed_passes(&mut engine, &plan, cfg.passes, &mut quality)?;
    report.relaxation = quality.unwrap_or_default();

    if let Some(path) = &cfg.relevance {
        let judged = read_queries(path)?;
        for variant in E::relevance_variants() {
            engine.select_variant(variant)?;
            let mut acc = RelevanceAcc::default();
            for q in &judged {
                let out = engine.search(q, variant, K)?;
                acc.add(&out.ids, &q.qrels);
            }
            report.relevance.insert((*variant).to_owned(), acc.finish());
        }
    }
    report.rss.peak_query_kb = if query_peak_tracked {
        self_status_kb("VmHWM")
    } else {
        None
    };
    report.rss.server_peak_query_kb = engine.server_peak_kb();
    engine.close()?;
    Ok(report)
}

struct Load {
    indexing: Indexing,
    indexing_docs: u64,
    planted: Vec<(String, String)>,
    sample: Vec<(String, String)>,
}

fn bulk_load<E: Engine>(engine: &mut E, cfg: &TrialConfig) -> Result<Load> {
    let mut reader = CorpusReader::open(&cfg.corpus)?;
    let mut commits = Latencies::new();
    let mut engine_seconds = 0.0;
    let (mut docs, mut batches) = (0u64, 0u64);
    let mut planted = Vec::new();
    let mut sample = Vec::new();
    loop {
        let batch = reader.batch(cfg.batch_size.max(1))?;
        if batch.is_empty() {
            break;
        }
        for d in &batch {
            if let Some(n) =
                d.id.strip_prefix("planted-")
                    .and_then(|n| n.parse::<usize>().ok())
            {
                planted.push((d.id.clone(), planted_token(n)));
            } else if docs % 997 == 0 && sample.len() < ROUNDTRIP_SAMPLE {
                sample.push((d.id.clone(), d.fields.body.clone()));
            }
            docs += 1;
        }
        let t = Instant::now();
        engine.index(&batch)?;
        let c = Instant::now();
        engine.commit()?;
        commits.record(c.elapsed());
        engine_seconds += t.elapsed().as_secs_f64();
        batches += 1;
    }
    Ok(Load {
        indexing: Indexing {
            docs,
            batch_size: cfg.batch_size,
            batches,
            engine_seconds,
            docs_per_s: if engine_seconds > 0.0 {
                docs as f64 / engine_seconds
            } else {
                0.0
            },
            commit: commits.summary(),
        },
        indexing_docs: docs,
        planted,
        sample,
    })
}

/// The correctness pass: every line indexed, every planted token found as the only hit, stored bodies intact.
pub fn correctness<E: Engine>(
    engine: &mut E,
    planted: &[(String, String)],
    sample: &[(String, String)],
    expected_docs: u64,
) -> Result<Correctness> {
    let mut c = Correctness {
        expected_docs,
        planted_total: planted.len(),
        roundtrip_total: sample.len(),
        ..Correctness::default()
    };
    c.doc_count = engine.doc_count()?;
    if c.doc_count != expected_docs {
        c.failures.push(format!(
            "doc count {} != corpus {expected_docs}",
            c.doc_count
        ));
    }
    if planted.is_empty() {
        c.failures
            .push("corpus holds no planted documents".to_owned());
    }
    for (id, token) in planted {
        let q = Query {
            id: format!("planted-{token}"),
            kind: Kind::Term,
            words: vec![token.clone()],
            filter: None,
            sort: None,
            facet: None,
            source_doc: Some(id.clone()),
            typo: None,
            qrels: Vec::new(),
        };
        let out = engine.search(&q, "exact", K)?;
        if out.ids == [id.clone()] {
            c.planted_found += 1;
        } else {
            c.failures.push(format!(
                "planted {token}: expected [{id}], got {:?}",
                out.ids
            ));
        }
    }
    for (id, body) in sample {
        match engine.fetch_body(id)? {
            Some(b) if &b == body => c.roundtrip_ok += 1,
            Some(_) => c
                .failures
                .push(format!("{id}: stored body differs from the corpus")),
            None => c.failures.push(format!("{id}: not found by id")),
        }
    }
    c.passed = c.failures.is_empty();
    Ok(c)
}

/// The searches of one pass: `(row key, query, variant)`. Every query in file order with the exact variant (the
/// first of [`Engine::variants`] for relaxing rows), then the relaxing queries once per further variant. Grouped by
/// variant so an engine that switches tolerance per index ([`Engine::select_variant`]) switches once per group;
/// the same order on every engine.
fn plan<E: Engine>(queries: &[Query]) -> Vec<(String, &Query, &'static str)> {
    let runnable: Vec<&Query> = queries
        .iter()
        .filter(|q| q.kind != Kind::Relevance && E::unsupported(q.kind).is_none())
        .collect();
    let mut out = Vec::new();
    let first = E::variants().first().copied().unwrap_or("exact");
    for q in &runnable {
        if q.kind.is_relaxing() {
            out.push((format!("{}/{first}", q.kind.name()), *q, first));
        } else {
            out.push((q.kind.name().to_owned(), *q, "exact"));
        }
    }
    for v in E::variants().iter().skip(1) {
        for q in runnable.iter().filter(|q| q.kind.is_relaxing()) {
            out.push((format!("{}/{v}", q.kind.name()), *q, *v));
        }
    }
    out
}

fn timed_passes<E: Engine>(
    engine: &mut E,
    plan: &[(String, &Query, &'static str)],
    passes: usize,
    quality: &mut Option<BTreeMap<String, RelaxQuality>>,
) -> Result<BTreeMap<String, Row>> {
    let mut hist: BTreeMap<String, (Latencies, f64, u64, usize)> = BTreeMap::new();
    let mut failed: BTreeMap<String, String> = BTreeMap::new();
    for pass in 0..passes {
        let mut selected: Option<&str> = None;
        for (key, q, variant) in plan {
            if failed.contains_key(key) {
                continue;
            }
            if selected != Some(*variant) {
                engine.select_variant(variant)?;
                selected = Some(*variant);
            }
            let t = Instant::now();
            let out = match engine.search(q, variant, K) {
                Ok(o) => o,
                Err(e) => {
                    failed.insert(key.clone(), format!("{} ({}): {e:#}", q.id, variant));
                    continue;
                }
            };
            let d = t.elapsed();
            let h = hist
                .entry(key.clone())
                .or_insert_with(|| (Latencies::new(), 0.0, 0, 0));
            h.0.record(d);
            h.1 += d.as_secs_f64();
            if out.ids.is_empty() {
                h.2 += 1;
            }
            if pass == 0 {
                h.3 += 1;
            }
            if pass + 1 == passes
                && q.kind.is_relaxing()
                && let Some(qmap) = quality.as_mut()
            {
                let r = qmap.entry(key.clone()).or_default();
                r.queries += 1;
                if out.ids.is_empty() {
                    r.zero_results += 1;
                }
                if q.source_doc
                    .as_ref()
                    .is_some_and(|s| out.ids.iter().take(10).any(|i| i == s))
                {
                    r.source_in_top10 += 1;
                }
                if let Some(l) = &out.level {
                    *r.levels.entry(l.clone()).or_default() += 1;
                }
                if out.truncated {
                    r.truncated += 1;
                }
            }
        }
    }
    if let Some(qmap) = quality.as_mut() {
        for r in qmap.values_mut() {
            let n = r.queries.max(1) as f64;
            r.precision_at10 = r.source_in_top10 as f64 / n;
            r.zero_result_rate = r.zero_results as f64 / n;
        }
    }
    let mut rows: BTreeMap<String, Row> = hist
        .into_iter()
        .map(|(k, (h, secs, zero, queries))| {
            let row = Row {
                latency: h.summary(),
                qps: if secs > 0.0 {
                    h.len() as f64 / secs
                } else {
                    0.0
                },
                queries,
                zero_results: zero,
                failed: None,
            };
            (k, row)
        })
        .collect();
    for (k, reason) in failed {
        rows.entry(k).or_default().failed = Some(reason);
    }
    Ok(rows)
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{Doc, tiny_corpus, write_jsonl};
    use crate::engine::{EngineInfo, Outcome, Segments};
    use crate::query::{GenOptions, generate, write_queries};
    use crate::schema::plain_words;
    use std::path::Path;

    /// A naive in-memory engine: AND over plain words. `SKIP` drops every n-th document at index time (an engine
    /// that "indexes" faster by skipping input, BENCHMARKS.md §3.1); `MANGLE` stores bodies wrongly.
    struct Fake<const SKIP: usize, const MANGLE: bool> {
        docs: Vec<Doc>,
        seen: usize,
    }

    impl<const SKIP: usize, const MANGLE: bool> Engine for Fake<SKIP, MANGLE> {
        fn info(_: &EngineOptions) -> Result<EngineInfo> {
            Ok(EngineInfo {
                name: "fake".into(),
                version: "0".into(),
                category: "test".into(),
                knobs: vec![],
            })
        }
        fn create(_: &Path, _: &EngineOptions) -> Result<Self> {
            Ok(Self {
                docs: vec![],
                seen: 0,
            })
        }
        fn index(&mut self, docs: &[Doc]) -> Result<()> {
            for d in docs {
                self.seen += 1;
                if SKIP == 0 || !self.seen.is_multiple_of(SKIP) {
                    let mut d = d.clone();
                    if MANGLE {
                        d.fields.body.push('!');
                    }
                    self.docs.push(d);
                }
            }
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn prepare_queries(&mut self, _: &EngineOptions) -> Result<Segments> {
            Ok(Segments::default())
        }
        fn variants() -> &'static [&'static str] {
            &["exact"]
        }
        fn relevance_variants() -> &'static [&'static str] {
            &["exact"]
        }
        fn unsupported(_: Kind) -> Option<&'static str> {
            None
        }
        fn search(&mut self, q: &Query, _: &str, k: usize) -> Result<Outcome> {
            let ids = self
                .docs
                .iter()
                .filter(|d| {
                    let words: Vec<String> = plain_words(&d.fields.body.replace(['.', ','], " "))
                        .into_iter()
                        .flatten()
                        .collect();
                    q.words.iter().all(|w| words.contains(w))
                })
                .take(k)
                .map(|d| d.id.clone())
                .collect();
            Ok(Outcome {
                ids,
                ..Outcome::default()
            })
        }
        fn doc_count(&mut self) -> Result<u64> {
            Ok(self.docs.len() as u64)
        }
        fn fetch_body(&mut self, id: &str) -> Result<Option<String>> {
            Ok(self
                .docs
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.fields.body.clone()))
        }
        fn close(self) -> Result<()> {
            Ok(())
        }
        fn open_cold(_: &Path, _: &EngineOptions) -> Result<Self> {
            anyhow::bail!("the fake engine keeps nothing on disk")
        }
    }

    fn config(dir: &Path) -> TrialConfig {
        let docs = tiny_corpus();
        write_jsonl(&dir.join("c.jsonl"), &docs).unwrap();
        write_queries(
            &dir.join("q.jsonl"),
            &generate(
                &docs,
                GenOptions {
                    seed: 1,
                    per_kind: 3,
                },
            ),
        )
        .unwrap();
        TrialConfig {
            corpus: dir.join("c.jsonl"),
            queries: dir.join("q.jsonl"),
            relevance: None,
            dir: dir.join("index"),
            batch_size: 32,
            passes: 1,
            warmup_passes: 0,
            correctness_only: true,
            options: EngineOptions::default(),
        }
    }

    #[test]
    fn a_faithful_engine_passes() {
        let d = tempfile::tempdir().unwrap();
        let r = run::<Fake<0, false>>(&config(d.path())).unwrap();
        assert!(r.correctness.passed, "{:?}", r.correctness.failures);
        assert_eq!(r.correctness.planted_found, 8);
        assert_eq!(r.indexing.batches, (248_u64).div_ceil(32));
        assert!(r.rows.is_empty(), "correctness_only times nothing");
    }

    #[test]
    fn an_engine_that_skips_input_fails_before_any_timing() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = config(d.path());
        cfg.correctness_only = false;
        // Every 31st document dropped: the count and some planted tokens go missing. The trial must stop at the
        // correctness pass (the fake cannot even open cold, so reaching the timing phase would be an error).
        let r = run::<Fake<31, false>>(&cfg).unwrap();
        assert!(!r.correctness.passed);
        assert!(
            r.correctness
                .failures
                .iter()
                .any(|f| f.contains("doc count")),
            "{:?}",
            r.correctness.failures
        );
        assert!(r.correctness.planted_found < r.correctness.planted_total);
        assert!(r.rows.is_empty());
    }

    #[test]
    fn an_engine_that_changes_stored_text_fails() {
        let d = tempfile::tempdir().unwrap();
        let r = run::<Fake<0, true>>(&config(d.path())).unwrap();
        assert!(!r.correctness.passed);
        assert!(
            r.correctness
                .failures
                .iter()
                .any(|f| f.contains("stored body differs")),
            "{:?}",
            r.correctness.failures
        );
    }
}
