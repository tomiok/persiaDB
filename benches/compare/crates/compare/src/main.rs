//! `compare`: the driver of the comparison harness (benches/compare/README.md). Outputs are internal, single
//! desktop, not publishable.

#![forbid(unsafe_code)]
// A driver binary: long sequential protocol functions read better whole; tick counts are small non-negative floats.
#![allow(
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::large_enum_variant
)]

mod prepare;
mod report;
mod run;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use compare_core::corpus::{CorpusReader, sha256_file};
use compare_core::decision::{Rules, Status, parse_rules, render, verdict};
use compare_core::engine::EngineOptions;
use compare_core::query::{GenOptions, generate, write_queries};
use compare_core::results::RunResults;

/// The harness directory (benches/compare), from this crate's location at build time.
fn harness_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(Parser)]
#[command(about = "Comparison harness driver (internal, single desktop, not publishable)")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Split extracted MS MARCO files into the canonical tiers (deterministic).
    Prepare {
        /// Directory with collection.tsv, queries.dev.tsv and qrels.dev.small.tsv.
        #[arg(long, default_value = "data/download/msmarco-passage")]
        source: PathBuf,
        /// Output root; tiers go to <out>/<tier>/.
        #[arg(long, default_value = "data/msmarco")]
        out: PathBuf,
        /// Tiers to write.
        #[arg(long, value_delimiter = ',', default_value = "200k,500k,1m")]
        tiers: Vec<String>,
        /// Tier selection seed.
        #[arg(long, default_value_t = 20_261_128)]
        seed: u64,
    },
    /// Generate the seeded query set of a tier (same corpus and seed, same file).
    GenQueries {
        /// Canonical corpus.
        #[arg(long)]
        corpus: PathBuf,
        /// Output JSONL.
        #[arg(long)]
        out: PathBuf,
        /// Generator seed.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Queries per timed row.
        #[arg(long, default_value_t = 200)]
        per_kind: usize,
    },
    /// Print `sha256  file` lines for a tier's files (what datasets/checksums/<tier>.sha256 commits).
    Pin {
        /// Tier directory.
        #[arg(long)]
        tier_dir: PathBuf,
        /// Files to pin.
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "corpus.jsonl,relevance.jsonl,queries-1.jsonl"
        )]
        files: Vec<String>,
    },
    /// Run the protocol on one tier.
    Run {
        /// Tier.
        #[arg(long)]
        tier: String,
        /// Data root holding <tier>/.
        #[arg(long, default_value = "data/msmarco")]
        data: PathBuf,
        /// Query file inside the tier directory.
        #[arg(long, default_value = "queries-1.jsonl")]
        queries: String,
        /// Query generator seed, for the record.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Engines.
        #[arg(long, value_delimiter = ',', default_value = "persia,tantivy")]
        engines: Vec<String>,
        /// Measured repetitions (at least 5 for a verdict).
        #[arg(long, default_value_t = 5)]
        reps: usize,
        /// Timed passes over the query set per repetition.
        #[arg(long, default_value_t = 5)]
        passes: usize,
        /// Untimed passes first.
        #[arg(long, default_value_t = 1)]
        warmup_passes: usize,
        /// Documents per batch and durable commit.
        #[arg(long, default_value_t = 10_000)]
        batch: usize,
        /// Quiet machine: 1-minute load below this.
        #[arg(long, default_value_t = 1.0)]
        max_load: f64,
        /// Seconds to wait for a quiet machine.
        #[arg(long, default_value_t = 300)]
        quiet_wait: u64,
        /// Disturbance: other processes' average cores during a trial.
        #[arg(long, default_value_t = 0.5)]
        max_other_cores: f64,
        /// Disturbance: CPU sensor °C.
        #[arg(long, default_value_t = 90.0)]
        max_temp: f64,
        /// Re-runs of a disturbed repetition set before stopping.
        #[arg(long, default_value_t = 3)]
        max_retries: usize,
        /// Run on a noisy machine; the results are ineligible for a verdict.
        #[arg(long)]
        allow_noisy: bool,
        /// The persia CLI, for segment counts (`cargo build --release -p persia-cli` at the repo root).
        #[arg(long, default_value = "../../target/release/persia")]
        persia_cli: PathBuf,
        /// Meilisearch URL.
        #[arg(long, default_value = "http://127.0.0.1:7700")]
        meili_url: String,
        /// Host directory of the Meilisearch container's data.
        #[arg(long, default_value = "data/meili")]
        meili_data: PathBuf,
        /// Index work directory.
        #[arg(long, default_value = "data/work")]
        work: PathBuf,
        /// Results directory (git-ignored).
        #[arg(long, default_value = "results")]
        results: PathBuf,
        /// For 1m: the 500k results whose peak RSS decides whether 1m runs.
        #[arg(long)]
        rss_from: Option<PathBuf>,
        /// Checksum list to verify against (default: datasets/checksums/<tier>.sha256).
        #[arg(long)]
        checksums: Option<PathBuf>,
    },
    /// Apply DECISION.md to a results file.
    Verdict {
        /// Results JSON.
        results: PathBuf,
        /// The rules file.
        #[arg(long)]
        decision: Option<PathBuf>,
    },
    /// Render a results file as markdown (every row, the verdict, pins, env, knobs).
    Report {
        /// Results JSON.
        results: PathBuf,
        /// The rules file.
        #[arg(long)]
        decision: Option<PathBuf>,
    },
    /// Print the environment block as JSON.
    Env {
        /// Directory whose disk is recorded.
        #[arg(long, default_value = "data")]
        data: PathBuf,
    },
    /// Smoke-test one adapter on the built-in tiny corpus.
    Smoke {
        /// Engine.
        engine: String,
        /// Meilisearch URL (meilisearch only).
        #[arg(long, default_value = "http://127.0.0.1:7700")]
        meili_url: String,
    },
    /// Write the built-in tiny corpus as a tier (corpus, queries, relevance and a checksum list), to drive the
    /// whole protocol end to end in seconds. Its numbers mean nothing.
    SmokeTier {
        /// Output directory.
        #[arg(long, default_value = "data/smoke")]
        out: PathBuf,
    },
    /// Print SHA-256 of files (the raw results list the report is checked against).
    Sha256 {
        /// Files.
        files: Vec<PathBuf>,
    },
}

fn rules(path: Option<PathBuf>) -> Result<Rules> {
    let p = path.unwrap_or_else(|| harness_dir().join("DECISION.md"));
    parse_rules(&std::fs::read_to_string(&p).with_context(|| format!("read {}", p.display()))?)
}

fn read_results(p: &PathBuf) -> Result<RunResults> {
    serde_json::from_slice(&std::fs::read(p).with_context(|| format!("read {}", p.display()))?)
        .context("results")
}

fn main() -> ExitCode {
    match dispatch() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch() -> Result<ExitCode> {
    match Cli::parse().command {
        Cmd::Prepare {
            source,
            out,
            tiers,
            seed,
        } => {
            for t in prepare::prepare(&source, &out, &tiers, seed)? {
                println!("{}", serde_json::to_string_pretty(&t)?);
            }
        }
        Cmd::GenQueries {
            corpus,
            out,
            seed,
            per_kind,
        } => {
            let docs = CorpusReader::read_all(&corpus)?;
            let qs = generate(&docs, GenOptions { seed, per_kind });
            write_queries(&out, &qs)?;
            println!("{} queries, sha256 {}", qs.len(), sha256_file(&out)?);
        }
        Cmd::Pin { tier_dir, files } => {
            for f in files {
                println!("{}  {f}", sha256_file(&tier_dir.join(&f))?);
            }
        }
        Cmd::Run {
            tier,
            data,
            queries,
            seed,
            engines,
            reps,
            passes,
            warmup_passes,
            batch,
            max_load,
            quiet_wait,
            max_other_cores,
            max_temp,
            max_retries,
            allow_noisy,
            persia_cli,
            meili_url,
            meili_data,
            work,
            results,
            rss_from,
            checksums,
        } => {
            if engines.iter().any(|e| e == "meilisearch") {
                let ok = Command::new("docker")
                    .args(["inspect", "persia-compare-meili"])
                    .output()
                    .is_ok_and(|o| o.status.success());
                if !ok {
                    bail!(
                        "meilisearch needs the container: docker compose -f docker-compose.meilisearch.yml up -d"
                    );
                }
            }
            if engines.iter().any(|e| e == "persia") && !persia_cli.exists() {
                bail!(
                    "{} missing: build it at the repo root (cargo build --release -p persia-cli)",
                    persia_cli.display()
                );
            }
            std::fs::create_dir_all(&results)?;
            std::fs::create_dir_all(&work)?;
            let args = run::RunArgs {
                tier_dir: data.join(&tier),
                checksums: checksums.unwrap_or_else(|| {
                    harness_dir()
                        .join("datasets/checksums")
                        .join(format!("{tier}.sha256"))
                }),
                tier,
                queries,
                engines,
                reps,
                passes,
                warmup_passes,
                batch,
                max_load,
                quiet_wait: Duration::from_secs(quiet_wait),
                max_other_cores,
                max_temp_c: max_temp,
                max_retries,
                allow_noisy,
                work_dir: std::path::absolute(&work)?,
                results_dir: results,
                options: EngineOptions {
                    target_segments: None,
                    persia_cli: Some(std::path::absolute(&persia_cli)?),
                    meili_url: Some(meili_url),
                    meili_data: Some(std::path::absolute(&meili_data)?),
                    // Sweep knobs of `adapter-persia profile` (ROADMAP 15.2.21): a run keeps the engine's defaults.
                    block_cache_bytes: None,
                    projection: None,
                },
                repo: harness_dir().join("../.."),
                seed: Some(seed),
                rss_from,
            };
            let path = run::run(&args)?;
            let r = read_results(&path)?;
            print!("{}", render(&verdict(&r, &rules(None)?)));
            println!(
                "results: {}  sha256 {}",
                path.display(),
                sha256_file(&path)?
            );
        }
        Cmd::Verdict { results, decision } => {
            let v = verdict(&read_results(&results)?, &rules(decision)?);
            print!("{}", render(&v));
            return Ok(match v.overall {
                Some(Status::Go) => ExitCode::SUCCESS,
                Some(Status::InBetween) => ExitCode::from(10),
                Some(Status::NoGo) => ExitCode::from(11),
                None => ExitCode::from(12),
            });
        }
        Cmd::Report { results, decision } => {
            print!(
                "{}",
                report::report(&read_results(&results)?, &rules(decision)?)
            );
        }
        Cmd::Env { data } => println!("{}", run::env_json(&data, &harness_dir().join("../.."))?),
        Cmd::Smoke { engine, meili_url } => {
            let exe = std::env::current_exe()?.with_file_name(format!("adapter-{engine}"));
            let opts = serde_json::to_string(&EngineOptions {
                meili_url: Some(meili_url),
                ..EngineOptions::default()
            })?;
            let status = Command::new(&exe)
                .args(["smoke", "--options", &opts])
                .status()
                .with_context(|| format!("run {}", exe.display()))?;
            return Ok(if status.success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        Cmd::SmokeTier { out } => {
            std::fs::create_dir_all(&out)?;
            let docs = compare_core::corpus::tiny_corpus();
            compare_core::corpus::write_jsonl(&out.join("corpus.jsonl"), &docs)?;
            write_queries(
                &out.join("queries-1.jsonl"),
                &generate(
                    &docs,
                    GenOptions {
                        seed: 1,
                        per_kind: 10,
                    },
                ),
            )?;
            write_queries(
                &out.join("relevance.jsonl"),
                &compare_core::smoke_relevance(),
            )?;
            let mut pins = String::from("# Smoke tier: the built-in tiny corpus. Not a dataset.\n");
            for f in ["corpus.jsonl", "relevance.jsonl", "queries-1.jsonl"] {
                writeln!(pins, "{}  {f}", sha256_file(&out.join(f))?)?;
            }
            std::fs::write(out.join("checksums.sha256"), pins)?;
            println!("{}", out.display());
        }
        Cmd::Sha256 { files } => {
            for f in files {
                println!("{}  {}", sha256_file(&f)?, f.display());
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
