# Comparison run `2026-12-07T1638-200k-00785fa5eb04`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1638-200k-00785fa5eb04 (tier 200k) — internal, single desktop, not publishable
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
  - machine not quiet: load Some([1.09, 1.29, 1.38]), competing []
  - repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 0.61 cores on average (limit 0.5)
  - repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.63 cores on average (limit 0.5)
  - repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 1.08 cores on average (limit 0.5)
  - repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.62 cores on average (limit 0.5)
  - repetition 4 disturbed and kept (--allow-noisy): persia: other processes used 0.53 cores on average (limit 0.5)
  - repetition 5 disturbed and kept (--allow-noisy): persia: other processes used 0.56 cores on average (limit 0.5)
  - tantivy: no correctness pass
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1638-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.071 (0.068–0.104) | 0.134 (0.125–0.163) | 13773 (9743–14531) |
| `and` | persia | 0.085 (0.083–0.114) | 0.341 (0.327–0.390) | 9608 (7660–9748) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.127 (0.124–0.172) | 1.397 (1.328–1.665) | 4363 (3561–4433) |
| `filtered` | persia | 0.223 (0.219–0.255) | 0.556 (0.528–0.651) | 3996 (3507–4086) |
| `sorted` | persia | 0.184 (0.179–0.226) | 0.702 (0.610–0.755) | 4943 (4030–5117) |
| `facet` | persia | 0.258 (0.251–0.315) | 1.085 (0.982–1.215) | 3411 (2693–3470) |
| `typo/exact` | persia | 0.017 (0.016–0.025) | 0.069 (0.059–0.108) | 49755 (35729–52689) |
| `typo/relaxed` | persia | 0.107 (0.103–0.153) | 0.229 (0.223–0.304) | 8952 (6370–9401) |
| `overconstrained/exact` | persia | 0.052 (0.050–0.080) | 0.157 (0.150–0.187) | 15653 (11169–16401) |
| `overconstrained/relaxed` | persia | 0.216 (0.201–0.256) | 0.729 (0.651–0.738) | 4147 (3434–4426) |

## Cold rows: first pass after the cold open

Run `2026-12-07T1638-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.601 (0.596–0.747) | 2.315 (2.173–4.093) | 1451 (1019–1500) |
| `and` | persia | 0.299 (0.279–0.308) | 1.476 (1.297–1.645) | 2668 (2562–2729) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.358 (0.346–0.361) | 1.901 (1.722–2.499) | 2095 (1981–2143) |
| `filtered` | persia | 0.238 (0.231–0.254) | 0.630 (0.581–0.639) | 3630 (3528–3718) |
| `sorted` | persia | 0.196 (0.191–0.214) | 0.755 (0.732–0.805) | 4351 (4050–4441) |
| `facet` | persia | 0.271 (0.260–0.326) | 1.167 (1.129–1.319) | 3147 (2489–3179) |
| `typo/exact` | persia | 0.026 (0.024–0.037) | 0.120 (0.115–0.149) | 33534 (22595–35985) |
| `typo/relaxed` | persia | 0.102 (0.098–0.147) | 0.208 (0.197–0.258) | 9389 (6808–9625) |
| `overconstrained/exact` | persia | 0.066 (0.063–0.097) | 0.326 (0.284–0.350) | 12250 (9423–12748) |
| `overconstrained/relaxed` | persia | 0.211 (0.202–0.257) | 0.696 (0.626–0.760) | 4249 (3492–4437) |

## Indexing, size, open, memory

Run `2026-12-07T1638-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia |
|---|---|
| indexing docs/s (durable commit per batch) | 16576 (5987–17334) |
| commit p99 ms | 349.44 (340.74–2539.52) |
| index bytes | 84250720 (84250720–127690608) |
| cold open ms | 21.42 (20.14–42.87) |
| first query after cold open ms | 26.33 (25.85–36.02) |
| peak RSS during load kB | 413008 (406336–416840) |
| peak RSS during queries kB | 150980 (119420–272532) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1638-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5132–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5470–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5841–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |

## Typo and over-constrained rows

Run `2026-12-07T1638-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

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
- eligible: false ["machine not quiet: load Some([1.09, 1.29, 1.38]), competing []", "repetition 0 disturbed and kept (--allow-noisy): persia: other processes used 0.61 cores on average (limit 0.5)", "repetition 1 disturbed and kept (--allow-noisy): persia: other processes used 0.63 cores on average (limit 0.5)", "repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 1.08 cores on average (limit 0.5)", "repetition 3 disturbed and kept (--allow-noisy): persia: other processes used 0.62 cores on average (limit 0.5)", "repetition 4 disturbed and kept (--allow-noisy): persia: other processes used 0.53 cores on average (limit 0.5)", "repetition 5 disturbed and kept (--allow-noisy): persia: other processes used 0.56 cores on average (limit 0.5)"]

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
    1.49,
    1.39,
    1.42
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      73.0
    ],
    [
      "k10temp/Tctl",
      79.125
    ]
  ],
  "uptime": "13:37:11 up 23:24,  1 user,  load average: 1.49, 1.39, 1.42",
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

