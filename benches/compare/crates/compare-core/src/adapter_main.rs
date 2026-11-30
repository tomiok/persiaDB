//! The command line every adapter binary shares: `info`, `trial --config <json> --out <json>`, `smoke`.
//! An adapter's `main` is one call to [`main`] with its engine type.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use crate::corpus::{tiny_corpus, write_jsonl};
use crate::engine::{Engine, EngineOptions};
use crate::query::{GenOptions, Kind, generate, write_queries};
use crate::trial::{ProfileConfig, TrialConfig, profile, run};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the engine's version and knobs as JSON.
    Info {
        /// Engine options as JSON (the same object a trial config holds).
        #[arg(long)]
        options: Option<String>,
    },
    /// Run one trial from a config file and write its report.
    Trial {
        /// A `TrialConfig` JSON file.
        #[arg(long)]
        config: PathBuf,
        /// Where to write the `TrialReport` JSON.
        #[arg(long)]
        out: PathBuf,
    },
    /// Index the built-in tiny corpus, run the correctness pass and one pass of every row; no timing claim.
    Smoke {
        /// Engine options as JSON.
        #[arg(long)]
        options: Option<String>,
    },
    /// Warm passes over some rows on an index an earlier `trial` left in place (ROADMAP 15.2.9): a process a
    /// profiler can be attached to. Prints the rows' latencies as JSON; they are context, never a measured row.
    Profile {
        /// The index directory of an earlier trial (`correctness_only: true` leaves it there).
        #[arg(long)]
        dir: PathBuf,
        /// Timed queries JSONL.
        #[arg(long)]
        queries: PathBuf,
        /// Row ids to run (`term`, `and`, ...), comma-separated.
        #[arg(long, value_delimiter = ',')]
        kinds: Vec<String>,
        /// Timed passes.
        #[arg(long, default_value_t = 20)]
        passes: usize,
        /// Untimed passes first.
        #[arg(long, default_value_t = 1)]
        warmup_passes: usize,
        /// Engine options as JSON.
        #[arg(long)]
        options: Option<String>,
    },
}

/// Exit status of a trial whose correctness pass failed (the driver stops: fail fast).
pub const EXIT_CORRECTNESS: u8 = 2;

/// Runs the adapter command line for `E`.
pub fn main<E: Engine>() -> ExitCode {
    match dispatch::<E>() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn options(json: Option<&str>) -> Result<EngineOptions> {
    json.map_or_else(
        || Ok(EngineOptions::default()),
        |j| serde_json::from_str(j).context("--options"),
    )
}

fn dispatch<E: Engine>() -> Result<ExitCode> {
    match Cli::parse().command {
        Cmd::Info { options: o } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&E::info(&options(o.as_deref())?)?)?
            );
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Trial { config, out } => {
            let text = std::fs::read_to_string(&config)
                .with_context(|| format!("read {}", config.display()))?;
            let cfg: TrialConfig = serde_json::from_str(&text).context("trial config")?;
            let report = run::<E>(&cfg)?;
            std::fs::write(&out, serde_json::to_vec_pretty(&report)?)?;
            if report.correctness.passed {
                Ok(ExitCode::SUCCESS)
            } else {
                eprintln!("correctness pass failed: {:?}", report.correctness.failures);
                Ok(ExitCode::from(EXIT_CORRECTNESS))
            }
        }
        Cmd::Smoke { options: o } => {
            let report = smoke::<E>(options(o.as_deref())?)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(if report.correctness.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(EXIT_CORRECTNESS)
            })
        }
        Cmd::Profile {
            dir,
            queries,
            kinds,
            passes,
            warmup_passes,
            options: o,
        } => {
            // A row id is its kebab-case `Kind` (the query file's `kind` field).
            let kinds = kinds
                .iter()
                .map(|k| serde_json::from_value(serde_json::Value::String(k.clone())))
                .collect::<Result<Vec<Kind>, _>>()
                .context("--kinds")?;
            let cfg = ProfileConfig {
                dir,
                queries,
                kinds,
                passes,
                warmup_passes,
                options: options(o.as_deref())?,
            };
            let profiled = profile::<E>(&cfg)?;
            eprintln!(
                "profile: not a measured run (no load, no eligibility); numbers are context only"
            );
            println!("{}", serde_json::to_string_pretty(&profiled)?);
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// The smoke test: the tiny corpus through a full trial (one pass, no warm-up), in a temporary directory.
pub fn smoke<E: Engine>(options: EngineOptions) -> Result<crate::results::TrialReport> {
    let tmp = std::env::temp_dir().join(format!(
        "persia-compare-smoke-{}-{}",
        std::process::id(),
        unique()
    ));
    std::fs::create_dir_all(&tmp)?;
    let result = smoke_in::<E>(&tmp, options);
    std::fs::remove_dir_all(&tmp).with_context(|| format!("remove {}", tmp.display()))?;
    result
}

fn unique() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// [`smoke`] in a given directory (tests pass a `tempfile` directory).
pub fn smoke_in<E: Engine>(
    tmp: &std::path::Path,
    options: EngineOptions,
) -> Result<crate::results::TrialReport> {
    let docs = tiny_corpus();
    let corpus = tmp.join("corpus.jsonl");
    write_jsonl(&corpus, &docs)?;
    let queries = tmp.join("queries.jsonl");
    write_queries(
        &queries,
        &generate(
            &docs,
            GenOptions {
                seed: 1,
                per_kind: 10,
            },
        ),
    )?;
    let relevance = tmp.join("relevance.jsonl");
    write_queries(&relevance, &crate::smoke_relevance())?;
    let cfg = TrialConfig {
        corpus,
        queries,
        relevance: Some(relevance),
        dir: tmp.join("index"),
        batch_size: 50,
        passes: 1,
        warmup_passes: 0,
        correctness_only: false,
        options,
    };
    run::<E>(&cfg)
}
