# Comparison run `2026-12-07T1647-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1647-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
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
  - machine not quiet: load Some([1.26, 1.46, 1.45]), competing []
  - repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 0.59 cores on average (limit 0.5)
  - repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.58 cores on average (limit 0.5)
  - repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.85 cores on average (limit 0.5)
  - repetition 4 disturbed and kept (--allow-noisy): persia: other processes used 0.68 cores on average (limit 0.5)
  - repetition 5 disturbed and kept (--allow-noisy): persia: other processes used 0.80 cores on average (limit 0.5)
  - tantivy: no correctness pass
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1647-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.069 (0.068–0.072) | 0.129 (0.119–0.137) | 14207 (13664–14815) |
| `and` | persia | 0.089 (0.085–0.092) | 0.372 (0.344–0.382) | 9286 (9030–9614) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.126 (0.121–0.134) | 1.363 (1.236–1.399) | 4473 (4269–4672) |
| `filtered` | persia | 0.217 (0.196–0.231) | 0.517 (0.484–0.539) | 4162 (3974–4630) |
| `sorted` | persia | 0.172 (0.168–0.181) | 0.739 (0.578–0.752) | 5160 (5036–5450) |
| `facet` | persia | 0.255 (0.245–0.266) | 1.076 (0.965–1.103) | 3443 (3337–3640) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.069 (0.054–0.096) | 51770 (48810–53623) |
| `typo/relaxed` | persia | 0.108 (0.104–0.110) | 0.242 (0.233–0.249) | 9033 (8914–9277) |
| `overconstrained/exact` | persia | 0.053 (0.051–0.056) | 0.161 (0.159–0.171) | 15251 (14788–15714) |
| `overconstrained/relaxed` | persia | 0.211 (0.201–0.217) | 0.728 (0.641–0.782) | 4138 (4086–4347) |

## Cold rows: first pass after the cold open

Run `2026-12-07T1647-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.933 (0.912–0.974) | 5.959 (5.811–6.531) | 749 (723–796) |
| `and` | persia | 0.212 (0.191–0.226) | 1.663 (1.582–1.864) | 2556 (2492–2755) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.377 (0.369–0.397) | 2.279 (1.985–2.397) | 1803 (1792–1856) |
| `filtered` | persia | 0.224 (0.192–0.236) | 0.529 (0.451–0.648) | 4011 (3703–4665) |
| `sorted` | persia | 0.178 (0.172–0.185) | 0.770 (0.736–0.873) | 4989 (4863–5161) |
| `facet` | persia | 0.261 (0.250–0.277) | 0.963 (0.869–0.980) | 3344 (3276–3508) |
| `typo/exact` | persia | 0.024 (0.023–0.026) | 0.135 (0.112–0.138) | 36025 (34545–37336) |
| `typo/relaxed` | persia | 0.108 (0.103–0.111) | 0.230 (0.213–0.244) | 9104 (8679–9504) |
| `overconstrained/exact` | persia | 0.064 (0.061–0.073) | 0.256 (0.221–0.277) | 12793 (12204–13217) |
| `overconstrained/relaxed` | persia | 0.214 (0.207–0.226) | 0.665 (0.609–0.807) | 4167 (3919–4227) |

## Indexing, size, open, memory

Run `2026-12-07T1647-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia |
|---|---|
| indexing docs/s (durable commit per batch) | 16729 (5634–16929) |
| commit p99 ms | 360.45 (340.74–12214.27) |
| index bytes | 84250720 (84250720–99119664) |
| cold open ms | 27.56 (26.38–30.25) |
| first query after cold open ms | 33.20 (31.25–35.55) |
| peak RSS during load kB | 404364 (395488–415224) |
| peak RSS during queries kB | 110188 (77416–152824) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1647-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5132–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5470–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5841–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |

## Typo and over-constrained rows

Run `2026-12-07T1647-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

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
- eligible: false ["machine not quiet: load Some([1.26, 1.46, 1.45]), competing []", "repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 0.59 cores on average (limit 0.5)", "repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.58 cores on average (limit 0.5)", "repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.85 cores on average (limit 0.5)", "repetition 4 disturbed and kept (--allow-noisy): persia: other processes used 0.68 cores on average (limit 0.5)", "repetition 5 disturbed and kept (--allow-noisy): persia: other processes used 0.80 cores on average (limit 0.5)"]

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
  "git_sha": "196c6b18fef09aea2f48b0c17173839e9e9c101b",
  "dirty_paths": [],
  "load": [
    1.27,
    1.48,
    1.45
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      74.0
    ],
    [
      "k10temp/Tctl",
      80.5
    ]
  ],
  "uptime": "13:46:23 up 23:34,  1 user,  load average: 1.27, 1.48, 1.45",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 196c6b18fef09aea2f48b0c17173839e9e9c101b (path dependency, this checkout)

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

