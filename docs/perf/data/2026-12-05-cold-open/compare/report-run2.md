# Comparison run `2026-12-05T2005-200k-57857907314d`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-05T2005-200k-57857907314d (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1150 (range 0.0980–0.1380, n=5) ms / tantivy 0.1270 (range 0.1230–0.1320, n=5) ms = 0.906x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3130 (range 0.3010–0.3330, n=5) ms / tantivy 0.2410 (range 0.2390–0.2440, n=5) ms = 1.299x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1460 (range 1.0620–1.1600, n=5) ms / tantivy 0.9030 (range 0.8990–0.9160, n=5) ms = 1.269x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5250 (range 0.5020–0.5620, n=5) ms / tantivy 0.4060 (range 0.4030–0.4090, n=5) ms = 1.293x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6120 (range 0.5670–0.7100, n=5) ms / tantivy 0.2980 (range 0.2850–0.3050, n=5) ms = 2.054x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9650 (range 0.9450–1.0730, n=5) ms / tantivy 0.4010 (range 0.3670–0.4700, n=5) ms = 2.406x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59963.7858 (range 53892.8074–61593.4743, n=5) docs/s / persia 17342.5638 (range 5227.4888–17766.8595, n=5) docs/s = 3.458x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-05T2005-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.066–0.097) | 0.115 (0.098–0.138) | 15220 (10680–15537) |
| `term` | tantivy | 0.088 (0.086–0.089) | 0.127 (0.123–0.132) | 11554 (11399–11703) |
| `and` | persia | 0.079 (0.078–0.111) | 0.313 (0.301–0.333) | 10210 (8287–10525) |
| `and` | tantivy | 0.081 (0.079–0.083) | 0.241 (0.239–0.244) | 11219 (11136–11371) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.175–0.178) | 0.455 (0.446–0.464) | 5003 (4964–5023) |
| `phrase` | persia | 0.118 (0.116–0.157) | 1.146 (1.062–1.160) | 4669 (4394–4925) |
| `phrase` | tantivy | 0.097 (0.095–0.099) | 0.903 (0.899–0.916) | 6343 (6297–6426) |
| `filtered` | persia | 0.215 (0.200–0.220) | 0.525 (0.502–0.562) | 4136 (4057–4512) |
| `filtered` | tantivy | 0.121 (0.119–0.123) | 0.406 (0.403–0.409) | 6986 (6973–7054) |
| `sorted` | persia | 0.180 (0.173–0.194) | 0.612 (0.567–0.710) | 5100 (4735–5403) |
| `sorted` | tantivy | 0.094 (0.092–0.095) | 0.298 (0.285–0.305) | 9332 (9285–9385) |
| `facet` | persia | 0.252 (0.238–0.278) | 0.965 (0.945–1.073) | 3508 (3306–3734) |
| `facet` | tantivy | 0.138 (0.137–0.140) | 0.401 (0.367–0.470) | 6534 (6113–6568) |
| `typo/exact` | persia | 0.015 (0.015–0.023) | 0.060 (0.056–0.090) | 56556 (38975–57873) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.640 (1.617–1.649) | 7.783 (7.719–7.807) | 368 (365–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.068 (0.060–0.068) | 69206 (68806–69937) |
| `typo/relaxed` | persia | 0.102 (0.101–0.138) | 0.222 (0.212–0.239) | 9709 (7257–9818) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.047 (0.047–0.074) | 0.151 (0.142–0.159) | 17114 (12072–17298) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.371 (2.351–2.387) | 9.703 (9.647–9.775) | 302 (299–304) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.128 (0.125–0.133) | 21966 (21725–22133) |
| `overconstrained/relaxed` | persia | 0.205 (0.196–0.232) | 0.575 (0.561–0.589) | 4385 (3945–4591) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-05T2005-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.100 (0.092–0.123) | 0.208 (0.197–0.264) | 9098 (7741–10076) |
| `term` | tantivy | 0.627 (0.559–0.643) | 7.071 (6.871–7.539) | 747 (736–750) |
| `and` | persia | 0.119 (0.102–0.132) | 0.324 (0.306–0.374) | 7598 (7094–8432) |
| `and` | tantivy | 0.093 (0.086–0.095) | 0.687 (0.556–0.824) | 7698 (7388–8136) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.185 (0.183–0.189) | 0.535 (0.475–0.558) | 4744 (4609–4820) |
| `phrase` | persia | 0.156 (0.134–0.176) | 1.124 (1.002–1.161) | 4160 (4058–4293) |
| `phrase` | tantivy | 0.117 (0.111–0.122) | 1.996 (1.925–2.045) | 3276 (3251–3335) |
| `filtered` | persia | 0.219 (0.196–0.224) | 0.527 (0.478–0.540) | 4073 (3970–4583) |
| `filtered` | tantivy | 0.123 (0.119–0.125) | 0.411 (0.404–0.420) | 6783 (6694–6916) |
| `sorted` | persia | 0.183 (0.181–0.198) | 0.595 (0.521–0.635) | 4922 (4627–5209) |
| `sorted` | tantivy | 0.094 (0.092–0.095) | 0.381 (0.376–0.408) | 8830 (8751–9001) |
| `facet` | persia | 0.256 (0.238–0.262) | 0.928 (0.880–0.943) | 3471 (3431–3765) |
| `facet` | tantivy | 0.138 (0.135–0.139) | 0.370 (0.361–0.417) | 6538 (6335–6616) |
| `typo/exact` | persia | 0.021 (0.021–0.033) | 0.060 (0.058–0.091) | 40978 (25891–41839) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.640 (1.607–1.659) | 7.587 (7.499–7.779) | 370 (362–374) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.068 (0.066–0.074) | 69249 (67777–70821) |
| `typo/relaxed` | persia | 0.103 (0.099–0.127) | 0.217 (0.212–0.227) | 9729 (7895–9933) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.058 (0.056–0.090) | 0.158 (0.144–0.163) | 14712 (10593–15014) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.369 (2.329–2.391) | 9.767 (9.487–9.959) | 301 (299–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.131 (0.119–0.137) | 21622 (21420–22374) |
| `overconstrained/relaxed` | persia | 0.204 (0.192–0.207) | 0.569 (0.518–0.611) | 4431 (4328–4647) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-05T2005-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17343 (5227–17767) | 59964 (53893–61593) |
| commit p99 ms | 343.55 (331.77–1601.54) | 224.51 (207.49–288.00) |
| index bytes | 84250720 (84250720–135327176) | 75488599 (75480064–75493433) |
| cold open ms | 166.08 (158.30–230.94) | 12.92 (12.85–13.19) |
| first query after cold open ms | 49.15 (47.79–67.09) | 20.20 (19.80–21.30) |
| peak RSS during load kB | 417156 (409852–418528) | 316276 (294276–320708) |
| peak RSS during queries kB | 149980 (149704–343480) | 307252 (276392–343776) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-05T2005-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5132–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5470–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5841–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-05T2005-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.345–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

None.

## Pins and environment

- corpus `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/corpus.jsonl` sha256 `81f689385e7ee56c7f3becf513dad5b3b87736c31d535b1101e6c0a34511e3ef` (200000 documents)
- queries `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl` sha256 `f2dea26d7accf3116fa13287d3f1d8025ce2bfd41c08bc2467ce21e20f86b2b4` (seed Some(1))
- relevance `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/relevance.jsonl` sha256 `034cac43247a0bca36c767a5aa736cf9632cb4f2ed97569dd8e206813359e1d0`
- eligible: true []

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
  "ram_kb": 32805692,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-31-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "57857907314dc81bf67307fd63f10740b4b651b7",
  "dirty_paths": [],
  "load": [
    1.74,
    1.44,
    1.65
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.25
    ],
    [
      "k10temp/Tctl",
      77.625
    ]
  ],
  "uptime": "17:05:02 up 85 days,  5:18,  1 user,  load average: 1.74, 1.44, 1.65",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 57857907314dc81bf67307fd63f10740b4b651b7 (path dependency, this checkout)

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

### tantivy — tantivy 0.27.0 (crates.io, exact pin)

| Knob | Value | Note |
|---|---|---|
| IndexWriter::commit | after every batch | fsyncs segment files and meta.json before it returns |
| Index::writer heap | 268435456 bytes | split over min(cores, 8) indexing threads |
| merge policy | LogMergePolicy (default) | during the load |
| segment parity | wait_merging_threads, then merge to the persia segment count (EngineOptions::target_segments) | NoMergePolicy afterwards; BENCHMARKS.md §3.1 |
| body tokenizer | SimpleTokenizer, RemoveLongFilter(256), LowerCaser, StopWordFilter(persia en list), Stemmer(English), AsciiFoldingFilter | closest chain to persia en@1; SimpleTokenizer splits on non-alphanumerics, not UAX#29 |
| body index option | WithFreqsAndPositions, stored | phrase rows; stored for the round-trip check |
| BM25 | k1 1.2, b 0.75 | Tantivy's fixed constants; BM25, not BM25F |
| category | STRING | FAST | filter (const score 0) and terms aggregation for facets |
| year / popularity | i64 INDEXED|FAST / FAST | range filter / sort by fast field |
| typo (fuzzy variant) | FuzzyTermQuery per term, distance 1 (4–7 chars) / 2 (≥ 8), transposition 1 | persia L4's distances |
| typo (plain variant) | no tolerance | exact terms |
| relevance or / and | BooleanQuery Should / Must of TermQuery | or = the query parser's default |
| reader reload | Manual, after prepare | every query sees the whole committed corpus |

