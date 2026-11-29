//! A results file as markdown: every row, losses included, in a fixed order (BENCHMARKS.md §3.4); Meilisearch
//! only under the §4.3 caption; the verdict with its numbers. Every table carries the label.

use std::fmt::Write as _;

use compare_core::decision::{Rules, render, verdict};
use compare_core::env::LABEL;
use compare_core::query::Kind;
use compare_core::results::RunResults;
use compare_core::stats::Spread;

/// The §4.3 caption, verbatim.
pub const CAPTION_4_3: &str = "Embedded against server measures the cost of a process boundary and a protocol, \
together with the engine. It is not evidence that one engine's index is faster than the other's.";

const EMBEDDED: [&str; 2] = ["persia", "tantivy"];

fn cell(s: Option<&Spread>, digits: usize) -> String {
    s.map_or_else(
        || "—".to_owned(),
        |s| format!("{:.d$} ({:.d$}–{:.d$})", s.median, s.min, s.max, d = digits),
    )
}

fn row_keys(r: &RunResults) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for k in Kind::TIMED {
        let name = k.name();
        let mut found: Vec<String> = r
            .summary
            .values()
            .flat_map(|m| m.keys())
            .filter_map(|m| m.strip_prefix("rows.")?.strip_suffix(".p99_ms"))
            .filter(|m| *m == name || m.starts_with(&format!("{name}/")))
            .map(str::to_owned)
            .collect();
        found.sort();
        found.dedup();
        if found.is_empty() {
            found.push(name.to_owned());
        }
        keys.extend(found);
    }
    keys
}

fn status_of(r: &RunResults, engine: &str, row: &str) -> Option<String> {
    let rep = r
        .repetitions
        .iter()
        .rev()
        .find(|x| x.engine == engine && x.rep > 0)?;
    let base = row.split('/').next().unwrap_or(row);
    if let Some(u) = rep.report.unsupported.get(base) {
        return Some(format!("unsupported: {u}"));
    }
    rep.report
        .rows
        .get(row)
        .and_then(|x| x.failed.as_ref())
        .map(|f| format!("failed: {f}"))
}

fn latency_table(s: &mut String, r: &RunResults, engines: &[&str], prefix: &str) {
    let _ = writeln!(
        s,
        "| Row | Engine | p50 ms | p99 ms | queries/s |\n|---|---|---|---|---|"
    );
    for row in row_keys(r) {
        for e in engines {
            let m = r.summary.get(*e);
            let get = |k: &str| m.and_then(|m| m.get(&format!("{prefix}.{row}.{k}")));
            if get("p99_ms").is_none() {
                let why = status_of(r, e, &row).unwrap_or_else(|| "no value".to_owned());
                let _ = writeln!(s, "| `{row}` | {e} | {why} | | |");
                continue;
            }
            let _ = writeln!(
                s,
                "| `{row}` | {e} | {} | {} | {} |",
                cell(get("p50_ms"), 3),
                cell(get("p99_ms"), 3),
                cell(get("qps"), 0)
            );
        }
    }
}

fn scalar_table(s: &mut String, r: &RunResults, engines: &[&str], metrics: &[(&str, &str, usize)]) {
    let _ = writeln!(
        s,
        "| Metric | {} |\n|---|{}",
        engines.join(" | "),
        "---|".repeat(engines.len())
    );
    for (key, name, digits) in metrics {
        let cells: Vec<String> = engines
            .iter()
            .map(|e| cell(r.summary.get(*e).and_then(|m| m.get(*key)), *digits))
            .collect();
        let _ = writeln!(s, "| {name} | {} |", cells.join(" | "));
    }
}

/// Renders the report.
pub fn report(r: &RunResults, rules: &Rules) -> String {
    let mut s = String::new();
    let caption = format!(
        "Run `{}`, tier `{}`, {} measured repetitions (median, range in parentheses), {LABEL}.",
        r.run_id, r.tier, r.protocol.repetitions
    );
    let _ = writeln!(
        s,
        "# Comparison run `{}`\n\n> {LABEL}. Not a claim (BENCHMARKS.md §1, §12).\n",
        r.run_id
    );
    let _ = writeln!(
        s,
        "## Verdict (DECISION.md)\n\n```text\n{}```\n",
        render(&verdict(r, rules))
    );
    let engines: Vec<&str> = EMBEDDED
        .iter()
        .copied()
        .filter(|e| r.summary.contains_key(*e) || r.correctness.contains_key(*e))
        .collect();
    let _ = writeln!(
        s,
        "## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)\n\n{caption}\n"
    );
    latency_table(&mut s, r, &engines, "rows");
    let _ = writeln!(
        s,
        "\n## Cold rows: first pass after the cold open\n\n{caption} Cache drop: see `open_cold.cache_drop` in the raw record.\n"
    );
    latency_table(&mut s, r, &engines, "cold_rows");
    let _ = writeln!(s, "\n## Indexing, size, open, memory\n\n{caption}\n");
    let lifecycle = [
        (
            "indexing.docs_per_s",
            "indexing docs/s (durable commit per batch)",
            0,
        ),
        ("indexing.commit_p99_ms", "commit p99 ms", 2),
        ("size_bytes", "index bytes", 0),
        ("open_cold.open_ms", "cold open ms", 2),
        (
            "open_cold.first_query_ms",
            "first query after cold open ms",
            2,
        ),
        ("rss.peak_index_kb", "peak RSS during load kB", 0),
        ("rss.peak_query_kb", "peak RSS during queries kB", 0),
    ];
    scalar_table(&mut s, r, &engines, &lifecycle);
    let _ = writeln!(
        s,
        "\n## Relevance (MS MARCO dev small qrels)\n\n{caption} Tiers hold every judged passage, so values are above full-collection ones.\n"
    );
    let mut rel: Vec<(String, String, usize)> = Vec::new();
    for e in &engines {
        if let Some(m) = r.summary.get(*e) {
            for k in m.keys().filter(|k| k.starts_with("relevance.")) {
                rel.push((
                    k.clone(),
                    format!("{e} {}", k.trim_start_matches("relevance.")),
                    4,
                ));
            }
        }
    }
    let _ = writeln!(s, "| Engine / variant / metric | value |\n|---|---|");
    for (k, name, _) in &rel {
        let e = name.split(' ').next().unwrap_or_default();
        let _ = writeln!(
            s,
            "| {name} | {} |",
            cell(r.summary.get(e).and_then(|m| m.get(k)), 4)
        );
    }
    let _ = writeln!(
        s,
        "\n## Typo and over-constrained rows\n\n{caption} Precision: the source document in the top 10.\n"
    );
    let _ = writeln!(
        s,
        "| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |\n|---|---|---|---|---|"
    );
    for e in &engines {
        let Some(m) = r.summary.get(*e) else { continue };
        let last = r
            .repetitions
            .iter()
            .rev()
            .find(|x| x.engine == *e && x.rep > 0);
        for k in m.keys().filter_map(|k| {
            k.strip_prefix("relaxation.")?
                .strip_suffix(".precision_at10")
        }) {
            let levels = last
                .and_then(|x| x.report.relaxation.get(k))
                .map(|q| format!("{:?}", q.levels))
                .unwrap_or_default();
            let _ = writeln!(
                s,
                "| `{k}` | {e} | {} | {} | {levels} |",
                cell(m.get(&format!("relaxation.{k}.precision_at10")), 3),
                cell(m.get(&format!("relaxation.{k}.zero_result_rate")), 3)
            );
        }
    }
    if r.summary.contains_key("meilisearch") || r.correctness.contains_key("meilisearch") {
        let _ = writeln!(
            s,
            "\n## Meilisearch (embedded against server, BENCHMARKS.md §4.3)\n\n> {CAPTION_4_3}\n\n{caption}\n"
        );
        latency_table(&mut s, r, &["meilisearch"], "rows");
        let mut server = lifecycle.to_vec();
        server.push((
            "rss.server_peak_index_kb",
            "container peak during load kB",
            0,
        ));
        server.push((
            "rss.server_peak_query_kb",
            "container peak during queries kB",
            0,
        ));
        scalar_table(&mut s, r, &["meilisearch"], &server);
    }
    let _ = writeln!(
        s,
        "\n## Correctness pass\n\n| Engine | passed | docs | planted found | bodies round-tripped |\n|---|---|---|---|---|"
    );
    for (e, c) in &r.correctness {
        let _ = writeln!(
            s,
            "| {e} | {} | {}/{} | {}/{} | {}/{} |",
            c.passed,
            c.doc_count,
            c.expected_docs,
            c.planted_found,
            c.planted_total,
            c.roundtrip_ok,
            c.roundtrip_total
        );
    }
    let _ = writeln!(s, "\n## Discarded repetition sets\n");
    if r.discards.is_empty() {
        let _ = writeln!(s, "None.");
    }
    for d in &r.discards {
        let _ = writeln!(s, "- repetition {}: {}", d.rep, d.reason);
    }
    let _ = writeln!(
        s,
        "\n## Pins and environment\n\n- corpus `{}` sha256 `{}` ({} documents)\n- queries `{}` sha256 `{}` (seed {:?})",
        r.corpus.0, r.corpus.1, r.corpus.2, r.queries.0, r.queries.1, r.protocol.seed
    );
    if let Some((p, h)) = &r.relevance_queries {
        let _ = writeln!(s, "- relevance `{p}` sha256 `{h}`");
    }
    let _ = writeln!(
        s,
        "- eligible: {} {:?}\n\n```json\n{}\n```",
        r.eligible,
        r.ineligible_reasons,
        serde_json::to_string_pretty(&r.env).unwrap_or_default()
    );
    let _ = writeln!(s, "\n## Knobs\n");
    for (e, info) in &r.engines {
        let _ = writeln!(
            s,
            "### {e} — {}\n\n| Knob | Value | Note |\n|---|---|---|",
            info.version
        );
        for k in &info.knobs {
            let _ = writeln!(s, "| {} | {} | {} |", k.name, k.value, k.note);
        }
        let _ = writeln!(s);
    }
    s
}
