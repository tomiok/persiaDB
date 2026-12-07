# Comparison run `2026-12-07T1628-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1628-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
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
  - repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 0.58 cores on average (limit 0.5)
  - tantivy: no correctness pass
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1628-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.070 (0.063–0.071) | 0.122 (0.107–0.127) | 14322 (14162–15940) |
| `and` | persia | 0.087 (0.083–0.091) | 0.379 (0.357–0.384) | 9371 (9145–9806) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.124 (0.118–0.128) | 1.283 (1.273–1.382) | 4418 (4386–4588) |
| `filtered` | persia | 0.218 (0.211–0.222) | 0.523 (0.507–0.531) | 4116 (4067–4258) |
| `sorted` | persia | 0.174 (0.168–0.176) | 0.612 (0.582–0.735) | 5281 (5137–5384) |
| `facet` | persia | 0.255 (0.247–0.265) | 1.064 (0.991–1.104) | 3455 (3345–3552) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.064 (0.057–0.067) | 52291 (47485–52507) |
| `typo/relaxed` | persia | 0.108 (0.101–0.110) | 0.233 (0.231–0.237) | 9014 (8896–9458) |
| `overconstrained/exact` | persia | 0.053 (0.051–0.054) | 0.164 (0.159–0.173) | 15335 (14836–15848) |
| `overconstrained/relaxed` | persia | 0.216 (0.200–0.222) | 0.638 (0.608–0.702) | 4131 (4043–4363) |

## Cold rows: first pass after the cold open

Run `2026-12-07T1628-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.918 (0.902–0.947) | 6.259 (5.931–6.327) | 768 (748–804) |
| `and` | persia | 0.210 (0.206–0.211) | 1.537 (1.485–1.709) | 2675 (2567–2733) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `phrase` | persia | 0.376 (0.367–0.397) | 2.095 (2.002–2.147) | 1823 (1806–1856) |
| `filtered` | persia | 0.227 (0.222–0.242) | 0.533 (0.506–0.545) | 3967 (3799–4048) |
| `sorted` | persia | 0.186 (0.180–0.199) | 0.789 (0.749–0.847) | 4711 (4481–4980) |
| `facet` | persia | 0.266 (0.253–0.273) | 0.959 (0.932–1.087) | 3336 (3241–3430) |
| `typo/exact` | persia | 0.024 (0.023–0.025) | 0.115 (0.112–0.117) | 36174 (35297–36912) |
| `typo/relaxed` | persia | 0.109 (0.102–0.125) | 0.226 (0.217–0.272) | 8985 (7770–9308) |
| `overconstrained/exact` | persia | 0.065 (0.063–0.067) | 0.239 (0.221–0.247) | 12938 (12388–13074) |
| `overconstrained/relaxed` | persia | 0.215 (0.208–0.226) | 0.709 (0.624–1.603) | 4123 (3589–4187) |

## Indexing, size, open, memory

Run `2026-12-07T1628-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia |
|---|---|
| indexing docs/s (durable commit per batch) | 16353 (16221–16417) |
| commit p99 ms | 358.14 (352.25–371.71) |
| index bytes | 84250720 (84250720–84250720) |
| cold open ms | 27.06 (26.47–27.24) |
| first query after cold open ms | 32.24 (31.13–32.52) |
| peak RSS during load kB | 409264 (405300–414452) |
| peak RSS during queries kB | 77580 (69216–176700) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1628-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5135–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5281–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5473–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5843–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |

## Typo and over-constrained rows

Run `2026-12-07T1628-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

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
- eligible: false ["repetition 2 disturbed and kept (--allow-noisy): persia: other processes used 0.58 cores on average (limit 0.5)"]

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
    1.04,
    1.27,
    1.4
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.0
    ],
    [
      "k10temp/Tctl",
      67.0
    ]
  ],
  "uptime": "13:28:14 up 23:15,  1 user,  load average: 1.04, 1.27, 1.40",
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

