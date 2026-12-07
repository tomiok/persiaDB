# Comparison run `2026-12-07T1655-200k-00785fa5eb04`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1655-200k-00785fa5eb04 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [in-between] query p99 `term`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] query p99 `and`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] query p99 `phrase`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] query p99 `filtered`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] query p99 `sorted`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] query p99 `facet`: missing (persia has no value; tantivy has no measured repetition)
  [in-between] indexing throughput: missing: indexing.docs_per_s for one engine
  [in-between] nDCG@10: missing: relevance.fill10.ndcg10 for persia or relevance.or.ndcg10 for tantivy
  [in-between] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); missing: relaxation.typo/fuzzy for tantivy; missing: relaxation.typo/plain for tantivy
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no measured repetition)
Verdict: INELIGIBLE (no verdict):
  - machine not quiet: load Some([2.31, 1.91, 1.61]), competing []
  - repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 1.01 cores on average (limit 0.5)
  - repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.97 cores on average (limit 0.5)
  - repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 0.50 cores on average (limit 0.5)
  - repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.77 cores on average (limit 0.5)
  - tantivy: no correctness pass
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1655-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.071 (0.067–0.074) | 0.123 (0.116–0.125) | 14402 (13595–14794) |
| `and` | persia | 0.083 (0.081–0.093) | 0.338 (0.318–0.368) | 9885 (8921–10051) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.125 (0.121–0.135) | 1.349 (1.210–1.419) | 4451 (4186–4505) |
| `filtered` | persia | 0.217 (0.215–0.233) | 0.524 (0.519–0.565) | 4153 (3889–4159) |
| `sorted` | persia | 0.180 (0.176–0.195) | 0.623 (0.599–0.711) | 5136 (4760–5148) |
| `facet` | persia | 0.259 (0.248–0.278) | 1.075 (0.950–1.162) | 3445 (3081–3464) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.063 (0.059–0.079) | 52608 (51106–54163) |
| `typo/relaxed` | persia | 0.108 (0.102–0.113) | 0.236 (0.234–0.252) | 9128 (8493–9426) |
| `overconstrained/exact` | persia | 0.051 (0.050–0.054) | 0.158 (0.150–0.168) | 16029 (15164–16345) |
| `overconstrained/relaxed` | persia | 0.210 (0.202–0.219) | 0.604 (0.581–0.630) | 4272 (4111–4393) |

## Cold rows: first pass after the cold open

Run `2026-12-07T1655-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.591 (0.568–0.639) | 2.289 (2.253–2.431) | 1441 (1378–1543) |
| `and` | persia | 0.288 (0.262–0.302) | 1.266 (1.226–1.391) | 2739 (2706–2867) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.336 (0.330–0.354) | 1.895 (1.777–1.981) | 2152 (2091–2214) |
| `filtered` | persia | 0.226 (0.221–0.231) | 0.570 (0.536–0.643) | 3802 (3706–3806) |
| `sorted` | persia | 0.195 (0.191–0.205) | 0.764 (0.748–0.788) | 4457 (4332–4566) |
| `facet` | persia | 0.280 (0.269–0.286) | 1.151 (1.137–1.384) | 3023 (2946–3179) |
| `typo/exact` | persia | 0.024 (0.022–0.025) | 0.113 (0.109–0.128) | 35906 (34934–37525) |
| `typo/relaxed` | persia | 0.111 (0.107–0.124) | 0.230 (0.219–0.309) | 8947 (7613–9117) |
| `overconstrained/exact` | persia | 0.063 (0.062–0.085) | 0.323 (0.296–0.373) | 12460 (10098–12839) |
| `overconstrained/relaxed` | persia | 0.217 (0.196–0.266) | 0.580 (0.555–0.795) | 4201 (3385–4493) |

## Indexing, size, open, memory

Run `2026-12-07T1655-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia |
|---|---|
| indexing docs/s (durable commit per batch) | 17143 (16880–17537) |
| commit p99 ms | 346.11 (334.59–367.36) |
| index bytes | 84250720 (84250720–84250720) |
| cold open ms | 20.56 (19.80–21.36) |
| first query after cold open ms | 25.34 (25.18–25.74) |
| peak RSS during load kB | 410220 (401352–420752) |
| peak RSS during queries kB | 178168 (175172–202280) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1655-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5135–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5281–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5473–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5843–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |

## Typo and over-constrained rows

Run `2026-12-07T1655-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

None.

## Pins and environment

- corpus `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/corpus.jsonl` sha256 `81f689385e7ee56c7f3becf513dad5b3b87736c31d535b1101e6c0a34511e3ef` (200000 documents)
- queries `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl` sha256 `f2dea26d7accf3116fa13287d3f1d8025ce2bfd41c08bc2467ce21e20f86b2b4` (seed Some(1))
- relevance `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/relevance.jsonl` sha256 `034cac43247a0bca36c767a5aa736cf9632cb4f2ed97569dd8e206813359e1d0`
- eligible: false ["machine not quiet: load Some([2.31, 1.91, 1.61]), competing []", "repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 1.01 cores on average (limit 0.5)", "repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.97 cores on average (limit 0.5)", "repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 0.50 cores on average (limit 0.5)", "repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.77 cores on average (limit 0.5)"]

```json
{
  "label": "internal, single desktop, not publishable",
  "cpu_model": "AMD Ryzen 5 3600 6-Core Processor",
  "cpu_topology": "1 socket(s) x 6 core(s) x 2 thread(s) = 12 logical",
  "cores": 6,
  "threads": 12,
  "cpu_mhz": "min 2200.0000 max 4208.2031",
  "governor": [
    "performance"
  ],
  "turbo": "cpufreq/boost=1",
  "smt": "on",
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "00785fa5eb040f05bbd14f03d09b042a65cb472e",
  "dirty_paths": [],
  "load": [
    3.97,
    2.06,
    1.63
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      72.0
    ],
    [
      "k10temp/Tctl",
      83.5
    ]
  ],
  "uptime": "13:54:31 up 23:42,  1 user,  load average: 3.97, 2.06, 1.63",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 00785fa5eb040f05bbd14f03d09b042a65cb472e (path dependency, this checkout)

| Knob | Value | Note |
|---|---|---|
| OpenOptions::durability | Fsync | acknowledged write survives power loss (SPEC §8.2.1) |
| write path | put_batch(batch) then Db::commit() per batch | put_batch syncs the WAL once per batch; commit flushes the memtable to a segment and syncs, the analogue of Tantivy's commit per batch |
| body.analyzer | en@1 | the shared analyzer (SPEC §6.3.3) |
| body.positions | true | phrase rows (BENCHMARKS.md §3.1) |
| body.k1 / body.b | 1.2 / 0.75 | SPEC §6.2 defaults, set explicitly |
| body.boost | 1.0 | default |
| category | keyword, facet: true | filter and facet rows |
| year / popularity | i64 | range filter / sort |
| relax (exact rows) | false | typo tolerance off on exact rows (BENCHMARKS.md §7.4) |
| relax (relaxed variant) | collection defaults | enabled, min_results 1, levels default, fallback static_rank (recency without a static rank), budget_ms 50, expansion cap 50 (SPEC §7.6) |
| relax (relevance fill10) | {min_results: 10, fill: true} | DECISION.md rule 3 |
| proximity | false | default (ADR-0036) |
| projection | none | `none`: id only, as on every engine; `all` only as a sweep knob of `profile` (ROADMAP 15.2.21) |
| block cache | default (SPEC §10.6) | OpenOptions::block_cache_bytes |
| memtable / merges | defaults | SPEC §8.2, §8.5 |

