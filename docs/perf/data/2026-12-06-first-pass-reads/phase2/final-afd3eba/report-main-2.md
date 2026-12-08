# Comparison run `2026-12-07T2138-200k-7c24d4852e73`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2138-200k-7c24d4852e73 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1010–0.1540, n=5) ms / tantivy 0.1250 (range 0.1210–0.1310, n=5) ms = 0.944x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3230 (range 0.3150–0.3660, n=5) ms / tantivy 0.2350 (range 0.2320–0.2530, n=5) ms = 1.374x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2160 (range 1.1760–1.3150, n=5) ms / tantivy 0.8780 (range 0.8690–0.8940, n=5) ms = 1.385x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4990 (range 0.4940–0.5480, n=5) ms / tantivy 0.4100 (range 0.4080–0.4120, n=5) ms = 1.217x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6830 (range 0.5920–0.7550, n=5) ms / tantivy 0.3000 (range 0.2850–0.3110, n=5) ms = 2.277x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9700 (range 0.9430–1.1260, n=5) ms / tantivy 0.3850 (range 0.3760–0.4110, n=5) ms = 2.519x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59551.5523 (range 51121.2506–62554.8130, n=5) docs/s / persia 17714.5958 (range 9231.3270–17934.4471, n=5) docs/s = 3.362x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3500 (range 0.3400–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2138-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.065–0.101) | 0.118 (0.101–0.154) | 14705 (10238–15786) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.125 (0.121–0.131) | 11675 (11575–11818) |
| `and` | persia | 0.080 (0.080–0.116) | 0.323 (0.315–0.366) | 10099 (7540–10227) |
| `and` | tantivy | 0.080 (0.079–0.081) | 0.235 (0.232–0.253) | 11218 (11094–11243) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.175–0.176) | 0.459 (0.442–0.518) | 5021 (4995–5091) |
| `phrase` | persia | 0.122 (0.119–0.175) | 1.216 (1.176–1.315) | 4557 (3810–4683) |
| `phrase` | tantivy | 0.097 (0.095–0.098) | 0.878 (0.869–0.894) | 6437 (6387–6503) |
| `filtered` | persia | 0.213 (0.201–0.248) | 0.499 (0.494–0.548) | 4257 (3737–4448) |
| `filtered` | tantivy | 0.121 (0.120–0.122) | 0.410 (0.408–0.412) | 6977 (6949–7059) |
| `sorted` | persia | 0.180 (0.173–0.221) | 0.683 (0.592–0.755) | 5119 (4181–5245) |
| `sorted` | tantivy | 0.093 (0.092–0.094) | 0.300 (0.285–0.311) | 9475 (9418–9524) |
| `facet` | persia | 0.255 (0.247–0.322) | 0.970 (0.943–1.126) | 3490 (2811–3629) |
| `facet` | tantivy | 0.138 (0.135–0.139) | 0.385 (0.376–0.411) | 6520 (6493–6597) |
| `typo/exact` | persia | 0.016 (0.015–0.024) | 0.060 (0.054–0.115) | 54584 (37118–55635) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.619 (1.617–1.631) | 7.763 (7.639–7.807) | 371 (369–372) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.068 (0.064–0.078) | 69236 (68496–70664) |
| `typo/relaxed` | persia | 0.107 (0.100–0.161) | 0.219 (0.209–0.279) | 9274 (6231–9844) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.079) | 0.151 (0.139–0.201) | 16532 (11373–16838) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.345 (2.343–2.365) | 9.671 (9.575–9.711) | 305 (301–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.130 (0.126–0.131) | 21935 (21725–22124) |
| `overconstrained/relaxed` | persia | 0.211 (0.193–0.265) | 0.609 (0.555–0.732) | 4271 (3412–4555) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2138-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.632 (0.580–0.654) | 2.485 (2.199–3.719) | 1350 (1125–1501) |
| `term` | tantivy | 0.704 (0.571–0.803) | 6.943 (6.835–7.455) | 766 (753–772) |
| `and` | persia | 0.276 (0.257–0.296) | 1.338 (1.240–1.435) | 2703 (2641–2933) |
| `and` | tantivy | 0.095 (0.088–0.096) | 0.715 (0.555–0.768) | 7657 (6841–8452) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.181 (0.179–0.188) | 0.512 (0.482–0.616) | 4807 (4549–4895) |
| `phrase` | persia | 0.344 (0.337–0.352) | 1.923 (1.673–2.211) | 2138 (2075–2201) |
| `phrase` | tantivy | 0.118 (0.115–0.124) | 1.962 (1.844–1.971) | 3298 (3269–3352) |
| `filtered` | persia | 0.222 (0.215–0.263) | 0.593 (0.565–0.641) | 3785 (3497–3972) |
| `filtered` | tantivy | 0.123 (0.119–0.133) | 0.410 (0.405–0.414) | 6781 (6545–6828) |
| `sorted` | persia | 0.190 (0.185–0.223) | 0.774 (0.752–0.854) | 4549 (4060–4663) |
| `sorted` | tantivy | 0.093 (0.091–0.098) | 0.386 (0.371–0.396) | 8987 (8151–9034) |
| `facet` | persia | 0.263 (0.255–0.293) | 1.107 (1.064–1.227) | 3263 (2817–3310) |
| `facet` | tantivy | 0.140 (0.134–0.142) | 0.376 (0.370–0.422) | 6398 (6325–6623) |
| `typo/exact` | persia | 0.023 (0.022–0.036) | 0.110 (0.108–0.155) | 37592 (23907–38203) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.641 (1.622–1.649) | 7.675 (7.647–7.711) | 369 (368–371) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.066 (0.060–0.076) | 70016 (69365–70613) |
| `typo/relaxed` | persia | 0.105 (0.099–0.151) | 0.221 (0.192–0.259) | 9223 (6694–9907) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.063 (0.061–0.096) | 0.330 (0.308–0.336) | 12669 (9539–12873) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.353 (2.335–2.369) | 9.687 (9.679–9.735) | 304 (300–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.039) | 0.130 (0.129–0.138) | 21930 (20757–22087) |
| `overconstrained/relaxed` | persia | 0.207 (0.189–0.251) | 0.581 (0.554–0.655) | 4354 (3610–4600) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2138-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17715 (9231–17934) | 59552 (51121–62555) |
| commit p99 ms | 341.25 (331.26–1271.81) | 226.05 (209.15–877.05) |
| index bytes | 84250720 (84250720–119923168) | 75486088 (75480155–75489977) |
| cold open ms | 21.80 (20.20–40.23) | 13.03 (12.83–13.95) |
| first query after cold open ms | 25.61 (25.14–35.40) | 19.74 (19.41–20.07) |
| peak RSS during load kB | 411716 (404480–421796) | 322060 (285772–339388) |
| peak RSS during queries kB | 178200 (94608–358716) | 305436 (238244–354612) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2138-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2138-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.350 (0.340–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "7c24d4852e73ebf95ff6ac1962edfb075ca3f632",
  "dirty_paths": [],
  "load": [
    1.21,
    1.24,
    1.31
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.5
    ],
    [
      "k10temp/Tctl",
      79.0
    ]
  ],
  "uptime": "18:38:20 up 1 day,  4:26,  1 user,  load average: 1.21, 1.24, 1.31",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 7c24d4852e73ebf95ff6ac1962edfb075ca3f632 (path dependency, this checkout)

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

