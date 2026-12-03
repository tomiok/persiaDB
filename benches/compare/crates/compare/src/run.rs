//! The run protocol (README.md "Run protocol"): pins, quiet machine, the correctness pass before any timing
//! (fail fast), a discarded warm-up repetition, then measured repetitions with the engine order rotated. A
//! repetition set disturbed by other load or heat is discarded whole and logged, and run again; the best run is
//! never picked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use compare_core::corpus::sha256_file;
use compare_core::decision::summarize;
use compare_core::engine::{EngineInfo, EngineOptions};
use compare_core::env::{Env, LABEL, capture};
use compare_core::results::{
    Correctness, Discard, Protocol, Repetition, RunResults, SCHEMA_VERSION, TrialReport,
};
use compare_core::schema::K;
use compare_core::sys::{
    Quiet, cpu_temps, process_ticks, quiet_now, system_busy_ticks, ticks_per_second,
};
use compare_core::trial::TrialConfig;

/// Run parameters from the command line.
#[derive(Debug, Clone)]
pub struct RunArgs {
    /// Tier name (`200k`, `500k`, `1m`).
    pub tier: String,
    /// `data/msmarco/<tier>/` with corpus.jsonl, relevance.jsonl and the query file.
    pub tier_dir: PathBuf,
    /// Query file name inside `tier_dir`.
    pub queries: String,
    /// Committed checksum list for this tier (`datasets/checksums/<tier>.sha256`).
    pub checksums: PathBuf,
    /// Engines, in the order of repetition 1.
    pub engines: Vec<String>,
    /// Measured repetitions.
    pub reps: usize,
    /// Timed passes per repetition.
    pub passes: usize,
    /// Untimed passes before them.
    pub warmup_passes: usize,
    /// Documents per batch and durable commit.
    pub batch: usize,
    /// Quiet check: 1-minute load below this.
    pub max_load: f64,
    /// How long to wait for a quiet machine before a repetition set.
    pub quiet_wait: Duration,
    /// A trial is disturbed when other processes used more than this many cores on average.
    pub max_other_cores: f64,
    /// A trial is disturbed when a CPU sensor read above this, °C.
    pub max_temp_c: f64,
    /// Times a disturbed repetition set is run again before the run stops.
    pub max_retries: usize,
    /// Run although the machine is not quiet; the results are then ineligible for a verdict.
    pub allow_noisy: bool,
    /// Where the indexes go (removed after each trial).
    pub work_dir: PathBuf,
    /// Where results go (git-ignored).
    pub results_dir: PathBuf,
    /// Engine options (persia CLI, Meilisearch URL and data dir).
    pub options: EngineOptions,
    /// Repository root (for the git SHA).
    pub repo: PathBuf,
    /// Generator seed of the query file, for the record.
    pub seed: Option<u64>,
    /// For the 1M tier: the 500k results whose peak RSS decides whether it runs.
    pub rss_from: Option<PathBuf>,
}

/// The adapter binary of `engine`, beside this executable.
fn adapter(engine: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let p = exe.with_file_name(format!("adapter-{engine}"));
    if !p.exists() {
        bail!(
            "{} not built (cargo build --release in benches/compare)",
            p.display()
        );
    }
    Ok(p)
}

/// Verifies every file the run reads against the committed checksums; refuses on any mismatch.
fn verify_pins(args: &RunArgs) -> Result<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(&args.checksums).with_context(|| {
        format!(
            "read {} (pins are committed per tier)",
            args.checksums.display()
        )
    })?;
    let pins: BTreeMap<String, String> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            l.split_once("  ")
                .map(|(h, f)| (f.trim().to_owned(), h.trim().to_owned()))
        })
        .collect();
    let mut got = BTreeMap::new();
    for f in ["corpus.jsonl", "relevance.jsonl", args.queries.as_str()] {
        let want = pins
            .get(f)
            .with_context(|| format!("{} has no pin for {f}", args.checksums.display()))?;
        let have = sha256_file(&args.tier_dir.join(f))?;
        if &have != want {
            bail!(
                "checksum mismatch for {f}: pinned {want}, found {have}; refusing to run (BENCHMARKS.md §6.5)"
            );
        }
        got.insert(f.to_owned(), have);
    }
    Ok(got)
}

/// The 1M tier runs only if twice the 500k peak RSS, the Meilisearch container included, stays under 70% of RAM.
pub fn ram_gate(rss_from: &Path, ram_kb: u64) -> Result<(bool, String)> {
    let r: RunResults = serde_json::from_slice(&std::fs::read(rss_from)?)?;
    let mut peak = 0f64;
    let mut parts = Vec::new();
    for (engine, m) in &r.summary {
        let own = ["rss.peak_index_kb", "rss.peak_query_kb"]
            .iter()
            .filter_map(|k| m.get(*k))
            .map(|s| s.max)
            .fold(0.0, f64::max);
        let server = ["rss.server_peak_index_kb", "rss.server_peak_query_kb"]
            .iter()
            .filter_map(|k| m.get(*k))
            .map(|s| s.max)
            .fold(0.0, f64::max);
        let e = own + server;
        parts.push(format!("{engine} {:.0} MiB", e / 1024.0));
        peak = peak.max(e);
    }
    let projected = 2.0 * peak;
    let limit = 0.7 * ram_kb as f64;
    let ok = projected < limit;
    Ok((
        ok,
        format!(
            "500k peak RSS ({}) x2 = {:.0} MiB vs 70% of RAM {:.0} MiB: {}",
            parts.join(", "),
            projected / 1024.0,
            limit / 1024.0,
            if ok { "runs" } else { "skipped: RAM" }
        ),
    ))
}

/// Waits up to `wait` for a quiet machine.
fn wait_quiet(max_load: f64, wait: Duration) -> Quiet {
    let start = Instant::now();
    loop {
        let q = quiet_now(max_load);
        if q.passed || start.elapsed() >= wait {
            return q;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

struct TrialRun {
    report: TrialReport,
    exit_ok: bool,
    other_cores: f64,
    max_temp: f64,
    before: Quiet,
    after: Quiet,
    started_unix: u64,
}

/// Runs one adapter trial process, measuring the CPU other processes used meanwhile.
fn trial(
    engine: &str,
    cfg: &TrialConfig,
    raw_dir: &Path,
    label: &str,
    max_load: f64,
    git_sha: &str,
) -> Result<TrialRun> {
    let cfg_path = raw_dir.join(format!("{label}.config.json"));
    let out_path = raw_dir.join(format!("{label}.json"));
    std::fs::write(&cfg_path, serde_json::to_vec_pretty(cfg)?)?;
    let before = quiet_now(max_load);
    let started_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let busy0 = system_busy_ticks();
    let server0 = container_usage_ticks(engine);
    let t0 = Instant::now();
    let mut child = Command::new(adapter(engine)?)
        .args(["trial", "--config"])
        .arg(&cfg_path)
        .arg("--out")
        .arg(&out_path)
        .env("PERSIA_COMPARE_GIT_SHA", git_sha)
        .envs(
            cfg.options
                .meili_data
                .as_ref()
                .map(|d| ("PERSIA_COMPARE_MEILI_DATA", d.as_os_str())),
        )
        .spawn()?;
    let pid = child.id();
    let mut child_ticks = 0u64;
    let mut max_temp = 0f64;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if let Some(t) = process_ticks(pid) {
            child_ticks = t;
        }
        for (_, c) in cpu_temps() {
            max_temp = max_temp.max(c);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let wall = t0.elapsed().as_secs_f64();
    let busy = system_busy_ticks()
        .zip(busy0)
        .map_or(0, |(a, b)| a.saturating_sub(b));
    let server = container_usage_ticks(engine)
        .zip(server0)
        .map_or(0, |(a, b)| a.saturating_sub(b));
    let after = quiet_now(max_load);
    let report: TrialReport = match std::fs::read(&out_path) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(_) => bail!("{engine} trial wrote no report (exit {status}); see its stderr above"),
    };
    // The adapter's own count is exact; the sampled one misses up to one sampling interval at the end.
    let tps = ticks_per_second();
    let own = ((report.cpu_seconds * tps) as u64).max(child_ticks);
    let other = busy.saturating_sub(own).saturating_sub(server) as f64 / tps;
    Ok(TrialRun {
        report,
        exit_ok: status.success(),
        other_cores: if wall > 0.0 { other / wall } else { 0.0 },
        max_temp,
        before,
        after,
        started_unix,
    })
}

/// CPU the Meilisearch container used, in clock ticks (cgroup v2 `cpu.stat` `usage_usec`), so server work does not
/// count as a disturbance.
fn container_usage_ticks(engine: &str) -> Option<u64> {
    if engine != "meilisearch" {
        return Some(0);
    }
    let out = Command::new("docker")
        .args(["inspect", "-f", "{{.Id}}", "persia-compare-meili"])
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stat = std::fs::read_to_string(format!(
        "/sys/fs/cgroup/system.slice/docker-{id}.scope/cpu.stat"
    ))
    .ok()?;
    let usec: f64 = stat
        .lines()
        .find_map(|l| l.strip_prefix("usage_usec ")?.parse().ok())?;
    Some((usec / 1e6 * ticks_per_second()) as u64)
}

/// Runs the protocol for one tier and writes the results file. Returns its path.
pub fn run(args: &RunArgs) -> Result<PathBuf> {
    let pins = verify_pins(args)?;
    let env = capture(&args.work_dir, &args.repo);
    if args.tier == "1m" {
        let from = args
            .rss_from
            .as_ref()
            .context("the 1m tier needs --rss-from <500k results.json> (RAM gate)")?;
        let (ok, why) = ram_gate(from, env.ram_kb)?;
        eprintln!("{why}");
        if !ok {
            bail!("{why}");
        }
    }
    let mut ineligible = Vec::new();
    if env.governor != ["performance"] {
        ineligible.push(format!(
            "governor {:?}, not performance (recorded as found)",
            env.governor
        ));
    }
    let q = wait_quiet(args.max_load, args.quiet_wait);
    if !q.passed {
        let msg = format!(
            "machine not quiet: load {:?}, competing {:?}",
            q.load, q.competing
        );
        if !args.allow_noisy {
            bail!(
                "{msg}; refusing to start the tier (--allow-noisy runs it, ineligible for a verdict)"
            );
        }
        ineligible.push(msg);
    }

    let (run_id, raw_dir) = claim_run_id(
        &args.results_dir,
        &base_run_id(SystemTime::now(), &args.tier, &env.git_sha),
    )?;
    eprintln!("run id {run_id}");
    let mut options = args.options.clone();
    let base = |dir: PathBuf, correctness_only: bool, options: EngineOptions| TrialConfig {
        corpus: args.tier_dir.join("corpus.jsonl"),
        queries: args.tier_dir.join(&args.queries),
        relevance: Some(args.tier_dir.join("relevance.jsonl")),
        dir,
        batch_size: args.batch,
        passes: args.passes,
        warmup_passes: args.warmup_passes,
        correctness_only,
        options,
    };

    // 1. Correctness pass, every engine, before any timing. Fail fast.
    let mut correctness: BTreeMap<String, Correctness> = BTreeMap::new();
    let mut engines: BTreeMap<String, EngineInfo> = BTreeMap::new();
    for e in &args.engines {
        let dir = fresh(&args.work_dir, e)?;
        eprintln!("correctness pass: {e}");
        let t = trial(
            e,
            &base(dir.clone(), true, options.clone()),
            &raw_dir,
            &format!("correctness-{e}"),
            args.max_load,
            &env.git_sha,
        )?;
        remove(&dir)?;
        if !t.exit_ok || !t.report.correctness.passed {
            bail!(
                "{e}: correctness pass failed: {:?}; no timing run (BENCHMARKS.md §3.2)",
                t.report.correctness.failures
            );
        }
        if e == "persia" {
            // Tantivy is merged to persia's segment count before query timing (EQUIVALENCE.md).
            options.target_segments = options.target_segments.or(t.report.segments.at_query);
        }
        if let Some(info) = t.report.engine.clone() {
            engines.insert(e.clone(), info);
        }
        correctness.insert(e.clone(), t.report.correctness);
    }

    // 2. Repetition 0 (warm-up, discarded from the summary), then 1..=reps, order rotated each time.
    let mut repetitions = Vec::new();
    let mut discards = Vec::new();
    let mut orders = Vec::new();
    let mut rep = 0;
    let mut retries = 0;
    while rep <= args.reps {
        let mut order = args.engines.clone();
        let n = order.len().max(1);
        order.rotate_left(rep % n);
        let q = wait_quiet(args.max_load, args.quiet_wait);
        if !q.passed && !args.allow_noisy {
            bail!(
                "machine not quiet before repetition {rep}: load {:?}, competing {:?}",
                q.load,
                q.competing
            );
        }
        let mut set = Vec::new();
        let mut disturbed = None;
        for (i, e) in order.iter().enumerate() {
            let dir = fresh(&args.work_dir, e)?;
            eprintln!("repetition {rep}/{}: {e}", args.reps);
            let label = format!("rep{rep}-try{retries}-{e}");
            let t = trial(
                e,
                &base(dir.clone(), false, options.clone()),
                &raw_dir,
                &label,
                args.max_load,
                &env.git_sha,
            )?;
            remove(&dir)?;
            if !t.exit_ok || !t.report.correctness.passed {
                bail!(
                    "{e}: correctness failed in repetition {rep}: {:?}",
                    t.report.correctness.failures
                );
            }
            if t.other_cores > args.max_other_cores {
                disturbed.get_or_insert(format!(
                    "{e}: other processes used {:.2} cores on average (limit {})",
                    t.other_cores, args.max_other_cores
                ));
            }
            if t.max_temp > args.max_temp_c {
                disturbed.get_or_insert(format!(
                    "{e}: CPU sensor at {:.1} °C (limit {})",
                    t.max_temp, args.max_temp_c
                ));
            }
            set.push(Repetition {
                rep,
                engine: e.clone(),
                order: i,
                started_unix: t.started_unix,
                before: t.before,
                after: t.after,
                temps_after_c: cpu_temps(),
                report: t.report,
            });
        }
        match disturbed {
            Some(reason) if !args.allow_noisy => {
                eprintln!("discarding repetition set {rep}: {reason}");
                discards.push(Discard {
                    rep,
                    reason,
                    repetitions: set,
                });
                retries += 1;
                if retries > args.max_retries {
                    bail!(
                        "repetition {rep} disturbed {retries} times; stopping (results so far are in {})",
                        raw_dir.display()
                    );
                }
            }
            other => {
                if let Some(reason) = other {
                    ineligible.push(format!(
                        "repetition {rep} disturbed and kept (--allow-noisy): {reason}"
                    ));
                }
                orders.push(order);
                repetitions.extend(set);
                rep += 1;
                retries = 0;
            }
        }
    }

    let results = RunResults {
        schema_version: SCHEMA_VERSION,
        label: LABEL.to_owned(),
        run_id: run_id.clone(),
        tier: args.tier.clone(),
        corpus: (
            args.tier_dir.join("corpus.jsonl").display().to_string(),
            pins.get("corpus.jsonl").cloned().unwrap_or_default(),
            correctness.values().next().map_or(0, |c| c.expected_docs),
        ),
        queries: (
            args.tier_dir.join(&args.queries).display().to_string(),
            pins.get(&args.queries).cloned().unwrap_or_default(),
        ),
        relevance_queries: Some((
            args.tier_dir.join("relevance.jsonl").display().to_string(),
            pins.get("relevance.jsonl").cloned().unwrap_or_default(),
        )),
        protocol: Protocol {
            repetitions: args.reps,
            passes: args.passes,
            warmup_passes: args.warmup_passes,
            batch_size: args.batch,
            k: K,
            max_load: args.max_load,
            orders,
            options,
            seed: args.seed,
        },
        env,
        eligible: ineligible.is_empty(),
        ineligible_reasons: ineligible,
        correctness,
        engines,
        summary: summarize(&repetitions),
        repetitions,
        discards,
    };
    write_results(
        &args.results_dir,
        &run_id,
        &serde_json::to_vec_pretty(&results)?,
    )
}

/// The run's id before any collision: its start, the tier and the commit, `<YYYY-MM-DD>T<HHMM>-<tier>-<sha12>`
/// (UTC). The day alone let two runs at one commit write the same id (ROADMAP 15.2.36). A dirty tree shows in
/// `env.git_sha` and `env.dirty_paths`, not here.
pub fn base_run_id(start: SystemTime, tier: &str, git_sha: &str) -> String {
    let sha = git_sha.strip_suffix("-dirty").unwrap_or(git_sha);
    format!("{}-{tier}-{}", minute(start), sha.get(..12).unwrap_or(sha))
}

/// The most ids [`claim_run_id`] tries after `base`.
const MAX_RUN_IDS: usize = 100;

/// Claims the first free id of `base`, `base-2`, `base-3`... (two runs started the same minute at one commit get
/// two ids) and returns it with its raw directory, created. An id is free when neither `results/<id>.json` nor
/// `results/raw/<id>/` exists: the results are the record of an eligible run (README "Run protocol"), never
/// overwritten. The directory is created with `create_dir`, so two runs racing for one id cannot both get it.
pub fn claim_run_id(results_dir: &Path, base: &str) -> Result<(String, PathBuf)> {
    for n in 1..=MAX_RUN_IDS {
        let id = if n == 1 {
            base.to_owned()
        } else {
            format!("{base}-{n}")
        };
        match claim(results_dir, &id)? {
            Some(raw) => return Ok((id, raw)),
            None => eprintln!("run id {id} is taken (its results file or raw directory exists)"),
        }
    }
    bail!(
        "run ids {base} to {base}-{MAX_RUN_IDS} are all taken in {}; refusing to start",
        results_dir.display()
    )
}

/// Creates `results/raw/<id>/` for a run, or refuses (`None`) when `results/<id>.json` or that directory already
/// exists, touching neither.
pub fn claim(results_dir: &Path, id: &str) -> Result<Option<PathBuf>> {
    let file = results_dir.join(format!("{id}.json"));
    if file
        .try_exists()
        .with_context(|| format!("check {}", file.display()))?
    {
        return Ok(None);
    }
    let parent = results_dir.join("raw");
    std::fs::create_dir_all(&parent).with_context(|| format!("create {}", parent.display()))?;
    let raw = parent.join(id);
    match std::fs::create_dir(&raw) {
        Ok(()) => Ok(Some(raw)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e).with_context(|| format!("create {}", raw.display())),
    }
}

/// Writes `results/<id>.json`, refusing when it exists (`create_new`): a results file is never overwritten.
pub fn write_results(results_dir: &Path, id: &str, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write as _;
    let path = results_dir.join(format!("{id}.json"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("create {} (results are never overwritten)", path.display()))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

/// Makes an empty work directory for `engine`.
fn fresh(work: &Path, engine: &str) -> Result<PathBuf> {
    let dir = work.join(engine);
    remove(&dir)?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn remove(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("remove {}", dir.display())),
    }
}

/// `t` to the minute, UTC, `YYYY-MM-DDTHHMM`.
pub fn minute(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let of_day = secs % 86_400;
    format!(
        "{}T{:02}{:02}",
        date(secs / 86_400),
        of_day / 3600,
        of_day % 3600 / 60
    )
}

/// The date of `days` since the Unix epoch, `YYYY-MM-DD` (days-from-civil, no date crate).
fn date(days: u64) -> String {
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The environment, for `compare env`.
pub fn env_json(data_dir: &Path, repo: &Path) -> Result<String> {
    let e: Env = capture(data_dir, repo);
    Ok(serde_json::to_string_pretty(&e)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_is_utc() {
        assert_eq!(minute(UNIX_EPOCH), "1970-01-01T0000");
        // 2026-12-02T23:59:59Z, then the next second.
        let t = UNIX_EPOCH + Duration::from_secs(1_796_255_999);
        assert_eq!(minute(t), "2026-12-02T2359");
        assert_eq!(minute(t + Duration::from_secs(1)), "2026-12-03T0000");
        assert_eq!(minute(SystemTime::now()).len(), 15);
    }

    #[test]
    fn the_base_id_is_the_start_minute_the_tier_and_the_commit() {
        let t = UNIX_EPOCH + Duration::from_secs(1_796_255_999);
        let sha = "21b952299686aaaabbbbccccddddeeeeffff0000";
        assert_eq!(
            base_run_id(t, "200k", sha),
            "2026-12-02T2359-200k-21b952299686"
        );
        assert_eq!(
            base_run_id(t, "200k", &format!("{sha}-dirty")),
            "2026-12-02T2359-200k-21b952299686"
        );
        assert_eq!(
            base_run_id(t, "1m", "unknown"),
            "2026-12-02T2359-1m-unknown"
        );
    }

    /// ROADMAP 15.2.36: two runs started the same minute at one commit leave two results files and two raw
    /// directories, neither over the other.
    #[test]
    fn two_runs_in_one_minute_get_two_ids() {
        let d = tempfile::tempdir().unwrap();
        let base = "2026-12-02T2359-200k-21b952299686";
        let (a, raw_a) = claim_run_id(d.path(), base).unwrap();
        let (b, raw_b) = claim_run_id(d.path(), base).unwrap();
        assert_eq!(a, base);
        assert_eq!(b, format!("{base}-2"));
        assert!(raw_a.is_dir() && raw_b.is_dir() && raw_a != raw_b);
        let fa = write_results(d.path(), &a, b"first").unwrap();
        let fb = write_results(d.path(), &b, b"second").unwrap();
        assert_eq!(std::fs::read(fa).unwrap(), b"first");
        assert_eq!(std::fs::read(fb).unwrap(), b"second");
        // A third run that minute, whose earlier id lost its raw directory, still takes neither.
        std::fs::remove_dir_all(&raw_a).unwrap();
        let (c, _) = claim_run_id(d.path(), base).unwrap();
        assert_eq!(c, format!("{base}-3"));
    }

    /// ROADMAP 15.2.36: an id whose results file or raw directory exists is refused before anything is written, and
    /// a results file is never overwritten.
    #[test]
    fn an_existing_id_is_refused() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.json"), b"kept").unwrap();
        assert_eq!(claim(d.path(), "x").unwrap(), None);
        assert!(!d.path().join("raw/x").exists());

        std::fs::create_dir_all(d.path().join("raw/y")).unwrap();
        std::fs::write(d.path().join("raw/y/rep1.json"), b"kept").unwrap();
        assert_eq!(claim(d.path(), "y").unwrap(), None);
        assert_eq!(
            std::fs::read(d.path().join("raw/y/rep1.json")).unwrap(),
            b"kept"
        );

        assert!(write_results(d.path(), "x", b"over").is_err());
        assert_eq!(std::fs::read(d.path().join("x.json")).unwrap(), b"kept");

        for n in 1..=MAX_RUN_IDS {
            let id = if n == 1 {
                "z".to_owned()
            } else {
                format!("z-{n}")
            };
            std::fs::create_dir_all(d.path().join("raw").join(id)).unwrap();
        }
        assert!(claim_run_id(d.path(), "z").is_err());
    }
}
