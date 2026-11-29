//! The go / no-go rules of DECISION.md and the verdict over a [`RunResults`]. The rules are read from the one
//! fenced `toml` block of DECISION.md that follows the `decision-rules` marker, so the prose and the numbers the
//! harness applies cannot drift apart. The verdict reports; it does not judge beyond the rules.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::results::RunResults;
use crate::stats::Spread;

/// The marker line before the rules block.
pub const MARKER: &str = "<!-- decision-rules -->";

/// The thresholds, as DECISION.md states them.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    /// Rules format version.
    pub schema: u32,
    /// The engine decided about.
    pub subject: String,
    /// The engine it is compared to.
    pub baseline: String,
    /// The tier the decision is taken on.
    pub decision_tier: String,
    /// Query rows whose p99 decides go and no-go.
    pub core_rows: Vec<String>,
    /// Rows reported beside the verdict that do not decide it.
    pub informational_rows: Vec<String>,
    /// Go thresholds.
    pub go: Go,
    /// No-go thresholds.
    pub no_go: NoGo,
    /// Which relevance variants are compared.
    pub relevance: RelevanceRule,
    /// The typo row.
    pub typo: TypoRule,
    /// What makes a results file eligible for a verdict.
    pub eligibility: Eligibility,
}

/// Go thresholds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Go {
    /// subject p99 / baseline p99, per core row, at most this.
    pub query_p99_max_ratio: f64,
    /// baseline docs/s / subject docs/s, at most this.
    pub indexing_throughput_max_ratio: f64,
    /// (baseline nDCG@10 − subject nDCG@10) / baseline nDCG@10, at most this.
    pub ndcg10_max_relative_drop: f64,
}

/// No-go thresholds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoGo {
    /// subject p99 / baseline p99 on any core row at least this is a no-go.
    pub core_query_p99_min_ratio: f64,
}

/// Relevance variants compared.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelevanceRule {
    /// The subject's variant.
    pub subject_variant: String,
    /// The baseline's variant.
    pub baseline_variant: String,
}

/// The typo row.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypoRule {
    /// Row id.
    pub row: String,
    /// The subject's relaxed variant.
    pub subject_variant: String,
    /// The baseline variants that must be reported beside it.
    pub baseline_variants: Vec<String>,
}

/// Eligibility.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    /// Measured repetitions at least.
    pub min_repetitions: usize,
}

/// Reads the rules from DECISION.md text.
pub fn parse_rules(markdown: &str) -> Result<Rules> {
    let after = markdown
        .split_once(MARKER)
        .context("DECISION.md has no decision-rules marker")?
        .1;
    let start = after
        .find("```toml")
        .context("no ```toml block after the decision-rules marker")?;
    let body = after.get(start + "```toml".len()..).unwrap_or_default();
    let end = body.find("```").context("unterminated ```toml block")?;
    let rules: Rules =
        toml::from_str(body.get(..end).unwrap_or_default()).context("decision rules")?;
    if rules.schema != 1 {
        bail!("decision rules schema {} is not 1", rules.schema);
    }
    Ok(rules)
}

/// One rule's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Meets the go threshold.
    Go,
    /// Neither go nor no-go: a performance batch, then re-measure.
    InBetween,
    /// Meets a no-go threshold.
    NoGo,
}

impl Status {
    /// The printed word.
    pub fn word(self) -> &'static str {
        match self {
            Status::Go => "go",
            Status::InBetween => "in-between",
            Status::NoGo => "no-go",
        }
    }
}

/// One rule with the numbers behind it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleOutcome {
    /// Rule id.
    pub rule: String,
    /// Outcome.
    pub status: Status,
    /// The numbers, in words.
    pub detail: String,
}

/// The verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verdict {
    /// Run id.
    pub run_id: String,
    /// Tier of the results file.
    pub tier: String,
    /// Whether the file may carry a verdict at all.
    pub eligible: bool,
    /// Why not.
    pub ineligible_reasons: Vec<String>,
    /// Whether this tier is the decision tier.
    pub decision_tier: bool,
    /// Per rule.
    pub rules: Vec<RuleOutcome>,
    /// Rows reported, not decided on.
    pub informational: Vec<String>,
    /// The overall outcome (the worst rule): `None` when ineligible.
    pub overall: Option<Status>,
}

fn metric<'a>(r: &'a RunResults, engine: &str, key: &str) -> Option<&'a Spread> {
    r.summary.get(engine)?.get(key)
}

fn fmt_spread(s: &Spread) -> String {
    format!(
        "{:.4} (range {:.4}–{:.4}, n={})",
        s.median, s.min, s.max, s.n
    )
}

/// Applies `rules` to `results`.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one rule after another, in DECISION.md order
pub fn verdict(results: &RunResults, rules: &Rules) -> Verdict {
    let (s, b) = (rules.subject.as_str(), rules.baseline.as_str());
    let mut reasons = results.ineligible_reasons.clone();
    if !results.eligible && reasons.is_empty() {
        reasons.push("results marked ineligible".to_owned());
    }
    let measured = results.protocol.repetitions;
    if measured < rules.eligibility.min_repetitions {
        reasons.push(format!(
            "{measured} measured repetitions < {}",
            rules.eligibility.min_repetitions
        ));
    }
    for e in [s, b] {
        match results.correctness.get(e) {
            Some(c) if c.passed => {}
            Some(_) => reasons.push(format!("{e}: correctness pass failed")),
            None => reasons.push(format!("{e}: no correctness pass")),
        }
    }
    reasons.sort();
    reasons.dedup();

    let mut out = Vec::new();
    for row in &rules.core_rows {
        let key = format!("rows.{row}.p99_ms");
        out.push(match (metric(results, s, &key), metric(results, b, &key)) {
            (Some(sp), Some(bp)) if bp.median > 0.0 => {
                let ratio = sp.median / bp.median;
                let status = if ratio >= rules.no_go.core_query_p99_min_ratio {
                    Status::NoGo
                } else if ratio <= rules.go.query_p99_max_ratio {
                    Status::Go
                } else {
                    Status::InBetween
                };
                RuleOutcome {
                    rule: format!("query p99 `{row}`"),
                    status,
                    detail: format!(
                        "{s} {} ms / {b} {} ms = {ratio:.3}x (go ≤ {}x, no-go ≥ {}x)",
                        fmt_spread(sp),
                        fmt_spread(bp),
                        rules.go.query_p99_max_ratio,
                        rules.no_go.core_query_p99_min_ratio
                    ),
                }
            }
            _ => RuleOutcome {
                rule: format!("query p99 `{row}`"),
                status: Status::InBetween,
                detail: missing_row(results, s, b, row),
            },
        });
    }

    let key = "indexing.docs_per_s";
    out.push(match (metric(results, s, key), metric(results, b, key)) {
        (Some(sp), Some(bp)) if sp.median > 0.0 => {
            let ratio = bp.median / sp.median;
            RuleOutcome {
                rule: "indexing throughput".to_owned(),
                status: if ratio <= rules.go.indexing_throughput_max_ratio {
                    Status::Go
                } else {
                    Status::InBetween
                },
                detail: format!(
                    "{b} {} docs/s / {s} {} docs/s = {ratio:.3}x (go ≤ {}x)",
                    fmt_spread(bp),
                    fmt_spread(sp),
                    rules.go.indexing_throughput_max_ratio
                ),
            }
        }
        _ => RuleOutcome {
            rule: "indexing throughput".to_owned(),
            status: Status::InBetween,
            detail: "missing: indexing.docs_per_s for one engine".to_owned(),
        },
    });

    let sk = format!("relevance.{}.ndcg10", rules.relevance.subject_variant);
    let bk = format!("relevance.{}.ndcg10", rules.relevance.baseline_variant);
    out.push(match (metric(results, s, &sk), metric(results, b, &bk)) {
        (Some(sp), Some(bp)) if bp.median > 0.0 => {
            let drop = (bp.median - sp.median) / bp.median;
            RuleOutcome {
                rule: "nDCG@10".to_owned(),
                status: if drop <= rules.go.ndcg10_max_relative_drop {
                    Status::Go
                } else {
                    Status::InBetween
                },
                detail: format!(
                    "{s}/{} {} vs {b}/{} {}: relative drop {:.2}% (go ≤ {:.1}%)",
                    rules.relevance.subject_variant,
                    fmt_spread(sp),
                    rules.relevance.baseline_variant,
                    fmt_spread(bp),
                    drop * 100.0,
                    rules.go.ndcg10_max_relative_drop * 100.0
                ),
            }
        }
        _ => RuleOutcome {
            rule: "nDCG@10".to_owned(),
            status: Status::InBetween,
            detail: format!("missing: {sk} for {s} or {bk} for {b}"),
        },
    });

    out.push(typo_rule(results, rules));

    let informational = rules
        .informational_rows
        .iter()
        .map(|row| {
            let key = format!("rows.{row}.p99_ms");
            match (metric(results, s, &key), metric(results, b, &key)) {
                (Some(sp), Some(bp)) if bp.median > 0.0 => format!(
                    "`{row}` p99: {s} {} ms / {b} {} ms = {:.3}x (reported, not decided on)",
                    fmt_spread(sp),
                    fmt_spread(bp),
                    sp.median / bp.median
                ),
                _ => format!("`{row}`: {}", missing_row(results, s, b, row)),
            }
        })
        .collect();

    let eligible = reasons.is_empty();
    let overall = eligible.then(|| {
        out.iter()
            .map(|r| r.status)
            .max()
            .unwrap_or(Status::InBetween)
    });
    Verdict {
        run_id: results.run_id.clone(),
        tier: results.tier.clone(),
        eligible,
        ineligible_reasons: reasons,
        decision_tier: results.tier == rules.decision_tier,
        rules: out,
        informational,
        overall,
    }
}

#[allow(clippy::many_single_char_names)] // s(ubject), b(aseline), t(ypo rule), p(recision), z(ero rate)
fn typo_rule(results: &RunResults, rules: &Rules) -> RuleOutcome {
    let (s, b) = (rules.subject.as_str(), rules.baseline.as_str());
    let t = &rules.typo;
    let sk = format!("relaxation.{}/{}", t.row, t.subject_variant);
    let mut parts = Vec::new();
    let mut ok = true;
    if let (Some(p), Some(z)) = (
        metric(results, s, &format!("{sk}.precision_at10")),
        metric(results, s, &format!("{sk}.zero_result_rate")),
    ) {
        parts.push(format!(
            "{s}/{}: precision@10 {}, zero-result rate {}",
            t.subject_variant,
            fmt_spread(p),
            fmt_spread(z)
        ));
        if z.median >= 1.0 {
            ok = false;
            parts.push(format!("{s} returned no relaxed hit"));
        }
    } else {
        ok = false;
        parts.push(format!("missing: {sk} for {s}"));
    }
    for v in &t.baseline_variants {
        let bk = format!("relaxation.{}/{v}", t.row);
        if let Some(p) = metric(results, b, &format!("{bk}.precision_at10")) {
            let z = metric(results, b, &format!("{bk}.zero_result_rate"))
                .map_or_else(|| "?".to_owned(), fmt_spread);
            parts.push(format!(
                "{b}/{v}: precision@10 {}, zero-result rate {z}",
                fmt_spread(p)
            ));
        } else {
            ok = false;
            parts.push(format!("missing: {bk} for {b}"));
        }
    }
    RuleOutcome {
        rule: format!("typo row `{}`", t.row),
        status: if ok { Status::Go } else { Status::InBetween },
        detail: parts.join("; "),
    }
}

fn missing_row(results: &RunResults, s: &str, b: &str, row: &str) -> String {
    let why = |e: &str| {
        let rep = results
            .repetitions
            .iter()
            .rev()
            .find(|r| r.engine == e && r.rep > 0);
        match rep {
            Some(r) => {
                if let Some(u) = r.report.unsupported.get(row) {
                    format!("{e} unsupported: {u}")
                } else if let Some(f) = r.report.rows.get(row).and_then(|x| x.failed.as_ref()) {
                    format!("{e} failed: {f}")
                } else {
                    format!("{e} has no value")
                }
            }
            None => format!("{e} has no measured repetition"),
        }
    };
    format!("missing ({}; {})", why(s), why(b))
}

/// The verdict as text, for the terminal and the report.
pub fn render(v: &Verdict) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "Run {} (tier {}) — {}",
        v.run_id,
        v.tier,
        crate::env::LABEL
    );
    if !v.decision_tier {
        let _ = writeln!(
            s,
            "Note: not the decision tier of DECISION.md; this verdict is provisional."
        );
    }
    for r in &v.rules {
        let _ = writeln!(s, "  [{:<10}] {}: {}", r.status.word(), r.rule, r.detail);
    }
    for i in &v.informational {
        let _ = writeln!(s, "  [info      ] {i}");
    }
    match v.overall {
        Some(Status::Go) => {
            let _ = writeln!(s, "Verdict: GO");
        }
        Some(Status::NoGo) => {
            let _ = writeln!(s, "Verdict: NO-GO");
        }
        Some(Status::InBetween) => {
            let _ = writeln!(
                s,
                "Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure"
            );
        }
        None => {
            let _ = writeln!(s, "Verdict: INELIGIBLE (no verdict):");
            for r in &v.ineligible_reasons {
                let _ = writeln!(s, "  - {r}");
            }
        }
    }
    s
}

/// Metric keys the summary holds, for one report (shared by the driver and the tests).
pub fn report_metrics(report: &crate::results::TrialReport) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    m.insert("indexing.docs_per_s".to_owned(), report.indexing.docs_per_s);
    m.insert(
        "indexing.commit_p99_ms".to_owned(),
        report.indexing.commit.p99_ms,
    );
    m.insert("size_bytes".to_owned(), report.size_bytes as f64);
    m.insert("open_cold.open_ms".to_owned(), report.open_cold.open_ms);
    m.insert(
        "open_cold.first_query_ms".to_owned(),
        report.open_cold.first_query_ms,
    );
    for (k, v) in [
        ("rss.peak_index_kb", report.rss.peak_index_kb),
        ("rss.after_open_kb", report.rss.after_open_kb),
        ("rss.peak_query_kb", report.rss.peak_query_kb),
        ("rss.server_peak_index_kb", report.rss.server_peak_index_kb),
        ("rss.server_peak_query_kb", report.rss.server_peak_query_kb),
    ] {
        if let Some(v) = v {
            m.insert(k.to_owned(), v as f64);
        }
    }
    for (prefix, rows) in [("rows", &report.rows), ("cold_rows", &report.cold_rows)] {
        for (k, r) in rows {
            if r.failed.is_some() {
                continue;
            }
            m.insert(format!("{prefix}.{k}.p50_ms"), r.latency.p50_ms);
            m.insert(format!("{prefix}.{k}.p99_ms"), r.latency.p99_ms);
            m.insert(format!("{prefix}.{k}.qps"), r.qps);
        }
    }
    for (k, r) in &report.relevance {
        m.insert(format!("relevance.{k}.ndcg10"), r.ndcg10);
        m.insert(format!("relevance.{k}.mrr10"), r.mrr10);
        m.insert(format!("relevance.{k}.recall10"), r.recall10);
    }
    for (k, r) in &report.relaxation {
        m.insert(format!("relaxation.{k}.precision_at10"), r.precision_at10);
        m.insert(
            format!("relaxation.{k}.zero_result_rate"),
            r.zero_result_rate,
        );
    }
    m
}

/// `engine -> metric -> spread` over the measured repetitions (rep ≥ 1).
pub fn summarize(
    reps: &[crate::results::Repetition],
) -> BTreeMap<String, BTreeMap<String, Spread>> {
    let mut values: BTreeMap<String, BTreeMap<String, Vec<f64>>> = BTreeMap::new();
    for r in reps
        .iter()
        .filter(|r| r.rep > 0 && r.report.correctness.passed)
    {
        for (k, v) in report_metrics(&r.report) {
            values
                .entry(r.engine.clone())
                .or_default()
                .entry(k)
                .or_default()
                .push(v);
        }
    }
    values
        .into_iter()
        .map(|(e, m)| {
            (
                e,
                m.into_iter()
                    .filter_map(|(k, v)| Some((k, Spread::of(&v)?)))
                    .collect(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineOptions;
    use crate::results::{Correctness, Protocol, Repetition, Row, RunResults, TrialReport};
    use crate::sys::Quiet;

    const DECISION: &str = include_str!("../../../DECISION.md");

    fn rules() -> Rules {
        parse_rules(DECISION).unwrap()
    }

    /// A report whose rows scale persia's latency by `p99_factor` against Tantivy's 1 ms.
    fn report(engine: &str, p99_ms: f64, docs_per_s: f64, ndcg: f64) -> TrialReport {
        let mut r = TrialReport {
            correctness: Correctness {
                passed: true,
                ..Correctness::default()
            },
            ..Default::default()
        };
        r.indexing.docs_per_s = docs_per_s;
        for row in ["term", "and", "phrase", "filtered", "sorted", "facet", "or"] {
            if engine == "persia" && row == "or" {
                r.unsupported.insert("or".into(), "no disjunction".into());
                continue;
            }
            let mut x = Row::default();
            x.latency.p99_ms = p99_ms;
            r.rows.insert(row.into(), x);
        }
        let variant = if engine == "persia" { "fill10" } else { "or" };
        r.relevance.insert(
            variant.into(),
            crate::relevance::RelevanceScore {
                ndcg10: ndcg,
                ..Default::default()
            },
        );
        let variants: &[&str] = if engine == "persia" {
            &["relaxed"]
        } else {
            &["fuzzy", "plain"]
        };
        for v in variants {
            r.relaxation.insert(
                format!("typo/{v}"),
                crate::results::RelaxQuality {
                    precision_at10: 0.5,
                    zero_result_rate: 0.1,
                    ..Default::default()
                },
            );
        }
        r
    }

    fn results(persia: (f64, f64, f64), reps: usize) -> RunResults {
        let quiet = Quiet {
            load: Some([0.1; 3]),
            competing: vec![],
            passed: true,
        };
        let mut repetitions = Vec::new();
        for rep in 0..=reps {
            for (engine, (p99, dps, ndcg)) in
                [("persia", persia), ("tantivy", (1.0, 10_000.0, 0.30))]
            {
                repetitions.push(Repetition {
                    rep,
                    engine: engine.into(),
                    order: 0,
                    started_unix: 0,
                    before: quiet.clone(),
                    after: quiet.clone(),
                    temps_after_c: vec![],
                    report: report(engine, p99, dps, ndcg),
                });
            }
        }
        let passed = Correctness {
            passed: true,
            ..Correctness::default()
        };
        RunResults {
            schema_version: 1,
            label: crate::env::LABEL.into(),
            run_id: "test".into(),
            tier: "500k".into(),
            corpus: (String::new(), String::new(), 0),
            queries: (String::new(), String::new()),
            relevance_queries: None,
            protocol: Protocol {
                repetitions: reps,
                passes: 1,
                warmup_passes: 1,
                batch_size: 1,
                k: 10,
                max_load: 1.0,
                orders: vec![],
                options: EngineOptions::default(),
                seed: None,
            },
            env: crate::env::capture(std::path::Path::new("."), std::path::Path::new(".")),
            eligible: true,
            ineligible_reasons: vec![],
            correctness: [
                ("persia".into(), passed.clone()),
                ("tantivy".into(), passed),
            ]
            .into(),
            engines: BTreeMap::new(),
            summary: summarize(&repetitions),
            repetitions,
            discards: vec![],
        }
    }

    #[test]
    fn decision_md_rules_parse_and_match_the_prose() {
        let r = rules();
        assert_eq!(
            (r.subject.as_str(), r.baseline.as_str()),
            ("persia", "tantivy")
        );
        assert_eq!(r.go.query_p99_max_ratio, 2.0);
        assert_eq!(r.go.indexing_throughput_max_ratio, 2.0);
        assert_eq!(r.go.ndcg10_max_relative_drop, 0.03);
        assert_eq!(r.no_go.core_query_p99_min_ratio, 5.0);
        assert_eq!(r.eligibility.min_repetitions, 5);
        assert_eq!(r.decision_tier, "500k");
    }

    #[test]
    fn go_when_every_rule_is_within_bounds() {
        let v = verdict(&results((2.0, 5_000.0, 0.30 * 0.975), 5), &rules());
        assert_eq!(v.overall, Some(Status::Go), "{}", render(&v));
        assert!(v.decision_tier);
        assert!(render(&v).contains("2.000x"));
        assert!(
            v.informational
                .iter()
                .any(|i| i.contains("persia unsupported")),
            "{:?}",
            v.informational
        );
    }

    #[test]
    fn no_go_at_five_times_on_a_core_row() {
        let v = verdict(&results((5.0, 10_000.0, 0.30), 5), &rules());
        assert_eq!(v.overall, Some(Status::NoGo), "{}", render(&v));
    }

    #[test]
    fn in_between_past_any_go_threshold() {
        for persia in [
            (2.01, 10_000.0, 0.30),
            (1.0, 4_999.0, 0.30),
            (1.0, 10_000.0, 0.30 * 0.96),
        ] {
            let v = verdict(&results(persia, 5), &rules());
            assert_eq!(
                v.overall,
                Some(Status::InBetween),
                "{persia:?}\n{}",
                render(&v)
            );
            assert!(render(&v).contains("15.2.7"));
        }
    }

    #[test]
    fn ineligible_without_enough_repetitions_or_quiet() {
        let v = verdict(&results((1.0, 10_000.0, 0.30), 4), &rules());
        assert_eq!(v.overall, None);
        assert!(render(&v).contains("INELIGIBLE"));
        let mut r = results((1.0, 10_000.0, 0.30), 5);
        r.eligible = false;
        r.ineligible_reasons = vec!["governor schedutil".into()];
        let v = verdict(&r, &rules());
        assert_eq!(v.overall, None);
        assert_eq!(v.ineligible_reasons, ["governor schedutil"]);
    }

    #[test]
    fn a_missing_core_row_is_never_go() {
        let mut r = results((1.0, 10_000.0, 0.30), 5);
        for rep in &mut r.repetitions {
            if rep.engine == "persia" {
                rep.report.rows.remove("phrase");
                rep.report
                    .unsupported
                    .insert("phrase".into(), "test".into());
            }
        }
        r.summary = summarize(&r.repetitions);
        let v = verdict(&r, &rules());
        assert_eq!(v.overall, Some(Status::InBetween), "{}", render(&v));
        assert!(render(&v).contains("persia unsupported: test"));
    }
}
