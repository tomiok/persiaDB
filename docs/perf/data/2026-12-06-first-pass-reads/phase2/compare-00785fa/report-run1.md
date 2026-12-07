# Comparison run `2026-12-07T1519-200k-00785fa5eb04`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1519-200k-00785fa5eb04 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1070–0.1360, n=5) ms / tantivy 0.1290 (range 0.1230–0.1340, n=5) ms = 0.915x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3230 (range 0.3100–0.3570, n=5) ms / tantivy 0.2490 (range 0.2440–0.2560, n=5) ms = 1.297x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2220 (range 1.1940–1.2560, n=5) ms / tantivy 0.9250 (range 0.8940–0.9480, n=5) ms = 1.321x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5100 (range 0.4800–0.5220, n=5) ms / tantivy 0.4120 (range 0.4070–0.4170, n=5) ms = 1.238x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.7170 (range 0.5860–0.7300, n=5) ms / tantivy 0.2980 (range 0.2910–0.3310, n=5) ms = 2.406x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0760 (range 0.9220–1.0930, n=5) ms / tantivy 0.4120 (range 0.3930–0.4200, n=5) ms = 2.612x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 56148.1051 (range 53780.9400–59167.2105, n=5) docs/s / persia 16857.4118 (range 6311.4695–17415.0093, n=5) docs/s = 3.331x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6522, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3550–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1519-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.070 (0.067–0.072) | 0.118 (0.107–0.136) | 14546 (13845–15303) |
| `term` | tantivy | 0.088 (0.086–0.088) | 0.129 (0.123–0.134) | 11541 (11484–11589) |
| `and` | persia | 0.083 (0.082–0.090) | 0.323 (0.310–0.357) | 9921 (9251–10184) |
| `and` | tantivy | 0.083 (0.081–0.084) | 0.249 (0.244–0.256) | 11096 (11025–11167) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.177–0.182) | 0.458 (0.447–0.511) | 4934 (4894–4972) |
| `phrase` | persia | 0.123 (0.119–0.127) | 1.222 (1.194–1.256) | 4524 (4400–4776) |
| `phrase` | tantivy | 0.100 (0.098–0.100) | 0.925 (0.894–0.948) | 6295 (6228–6330) |
| `filtered` | persia | 0.210 (0.194–0.219) | 0.510 (0.480–0.522) | 4249 (4104–4612) |
| `filtered` | tantivy | 0.122 (0.121–0.126) | 0.412 (0.407–0.417) | 6925 (6831–6943) |
| `sorted` | persia | 0.179 (0.174–0.184) | 0.717 (0.586–0.730) | 5071 (4978–5364) |
| `sorted` | tantivy | 0.096 (0.093–0.098) | 0.298 (0.291–0.331) | 9220 (8962–9304) |
| `facet` | persia | 0.256 (0.247–0.262) | 1.076 (0.922–1.093) | 3477 (3375–3628) |
| `facet` | tantivy | 0.142 (0.139–0.146) | 0.412 (0.393–0.420) | 6327 (6231–6497) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.067 (0.057–0.102) | 52881 (48291–53790) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.643 (1.622–1.649) | 7.739 (7.707–7.859) | 368 (365–370) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.071 (0.068–0.075) | 67955 (66576–68656) |
| `typo/relaxed` | persia | 0.107 (0.102–0.111) | 0.230 (0.225–0.236) | 9093 (8923–9598) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.050–0.051) | 0.152 (0.141–0.157) | 16111 (15993–16285) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.365 (2.359–2.391) | 9.703 (9.631–9.767) | 302 (298–303) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.038 (0.037–0.041) | 0.131 (0.128–0.149) | 21667 (19961–21756) |
| `overconstrained/relaxed` | persia | 0.209 (0.198–0.220) | 0.600 (0.564–0.647) | 4292 (4107–4498) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1519-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.621 (0.589–0.637) | 2.347 (2.185–2.463) | 1441 (1373–1485) |
| `term` | tantivy | 0.701 (0.674–0.827) | 7.111 (6.839–7.351) | 748 (739–761) |
| `and` | persia | 0.300 (0.282–0.302) | 1.404 (1.233–1.468) | 2688 (2645–2747) |
| `and` | tantivy | 0.098 (0.089–0.102) | 0.664 (0.586–0.901) | 7495 (7052–8021) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.188 (0.184–0.198) | 0.590 (0.505–0.687) | 4638 (4476–4717) |
| `phrase` | persia | 0.347 (0.340–0.357) | 1.905 (1.761–1.961) | 2139 (2106–2154) |
| `phrase` | tantivy | 0.122 (0.116–0.123) | 2.003 (1.887–2.189) | 3277 (3227–3284) |
| `filtered` | persia | 0.226 (0.221–0.237) | 0.583 (0.549–0.639) | 3780 (3639–3891) |
| `filtered` | tantivy | 0.122 (0.122–0.123) | 0.410 (0.395–0.417) | 6840 (6720–6957) |
| `sorted` | persia | 0.192 (0.177–0.196) | 0.741 (0.655–0.754) | 4491 (4430–4967) |
| `sorted` | tantivy | 0.095 (0.094–0.100) | 0.386 (0.381–0.400) | 8721 (8514–8848) |
| `facet` | persia | 0.261 (0.251–0.281) | 1.096 (1.077–1.210) | 3243 (3061–3272) |
| `facet` | tantivy | 0.140 (0.136–0.142) | 0.372 (0.368–0.377) | 6390 (6341–6492) |
| `typo/exact` | persia | 0.023 (0.022–0.025) | 0.110 (0.109–0.138) | 36691 (34031–37738) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.655 (1.628–1.702) | 7.671 (7.551–8.431) | 362 (358–370) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.014) | 0.067 (0.058–0.094) | 69228 (60175–71264) |
| `typo/relaxed` | persia | 0.103 (0.099–0.110) | 0.206 (0.201–0.232) | 9648 (8983–9703) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.063 (0.061–0.069) | 0.336 (0.313–0.360) | 12566 (11939–12883) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.377 (2.361–2.403) | 9.775 (9.631–9.887) | 302 (297–303) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.045) | 0.131 (0.125–0.152) | 21774 (17941–21952) |
| `overconstrained/relaxed` | persia | 0.202 (0.196–0.216) | 0.594 (0.578–0.772) | 4304 (4230–4508) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1519-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16857 (6311–17415) | 56148 (53781–59167) |
| commit p99 ms | 346.37 (335.62–1259.52) | 285.18 (226.81–329.47) |
| index bytes | 84250720 (84250720–91645792) | 75486179 (75479879–75490141) |
| cold open ms | 20.98 (20.44–113.89) | 13.17 (13.00–14.01) |
| first query after cold open ms | 25.97 (25.35–26.05) | 20.33 (20.08–22.52) |
| peak RSS during load kB | 411444 (406836–414712) | 295624 (286440–321424) |
| peak RSS during queries kB | 184116 (70092–226168) | 335424 (263156–354560) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1519-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5134–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5280–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5472–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5842–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6095 (0.6095–0.6098) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1519-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.355–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 2: persia: other processes used 0.51 cores on average (limit 0.5)
- repetition 2: tantivy: other processes used 0.67 cores on average (limit 0.5)
- repetition 3: tantivy: other processes used 0.59 cores on average (limit 0.5)
- repetition 3: tantivy: other processes used 0.55 cores on average (limit 0.5)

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
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "00785fa5eb040f05bbd14f03d09b042a65cb472e",
  "dirty_paths": [],
  "load": [
    2.41,
    2.51,
    2.49
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      73.0
    ],
    [
      "k10temp/Tctl",
      80.375
    ]
  ],
  "uptime": "12:18:47 up 22:06,  1 user,  load average: 2.41, 2.51, 2.49",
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

