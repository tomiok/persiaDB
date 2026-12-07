# Comparison run `2026-12-07T0445-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T0445-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1220 (range 0.1180–0.1560, n=5) ms / tantivy 0.1260 (range 0.1240–0.1310, n=5) ms = 0.968x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3580 (range 0.3320–0.4040, n=5) ms / tantivy 0.2370 (range 0.2270–0.2460, n=5) ms = 1.511x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2520 (range 1.1960–1.3550, n=5) ms / tantivy 0.9130 (range 0.9000–1.0500, n=5) ms = 1.371x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5080 (range 0.4920–0.5720, n=5) ms / tantivy 0.4130 (range 0.4070–0.4170, n=5) ms = 1.230x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6730 (range 0.5590–0.7330, n=5) ms / tantivy 0.2930 (range 0.2860–0.3650, n=5) ms = 2.297x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0140 (range 0.9220–1.0750, n=5) ms / tantivy 0.4160 (range 0.3840–0.4260, n=5) ms = 2.438x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 60374.7611 (range 58831.1219–60775.6896, n=5) docs/s / persia 17236.2467 (range 8502.5716–17344.9286, n=5) docs/s = 3.503x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3300–0.3650, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T0445-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.069 (0.067–0.107) | 0.122 (0.118–0.156) | 14666 (9633–14851) |
| `term` | tantivy | 0.087 (0.085–0.088) | 0.126 (0.124–0.131) | 11691 (11472–11878) |
| `and` | persia | 0.087 (0.085–0.122) | 0.358 (0.332–0.404) | 9498 (7254–9757) |
| `and` | tantivy | 0.081 (0.079–0.082) | 0.237 (0.227–0.246) | 11232 (11176–11412) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.173–0.181) | 0.447 (0.435–0.462) | 5008 (4935–5047) |
| `phrase` | persia | 0.123 (0.121–0.183) | 1.252 (1.196–1.355) | 4490 (3669–4572) |
| `phrase` | tantivy | 0.096 (0.093–0.097) | 0.913 (0.900–1.050) | 6342 (6220–6441) |
| `filtered` | persia | 0.214 (0.207–0.244) | 0.508 (0.492–0.572) | 4203 (3714–4359) |
| `filtered` | tantivy | 0.122 (0.120–0.123) | 0.413 (0.407–0.417) | 6978 (6924–7041) |
| `sorted` | persia | 0.172 (0.168–0.212) | 0.673 (0.559–0.733) | 5325 (4405–5469) |
| `sorted` | tantivy | 0.094 (0.092–0.095) | 0.293 (0.286–0.365) | 9366 (9289–9535) |
| `facet` | persia | 0.253 (0.253–0.312) | 1.014 (0.922–1.075) | 3496 (2926–3577) |
| `facet` | tantivy | 0.138 (0.135–0.139) | 0.416 (0.384–0.426) | 6457 (6405–6497) |
| `typo/exact` | persia | 0.016 (0.016–0.024) | 0.063 (0.057–0.101) | 52633 (35815–53520) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.624 (1.607–1.637) | 7.775 (7.663–7.815) | 370 (369–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.067 (0.062–0.075) | 69919 (67544–70508) |
| `typo/relaxed` | persia | 0.106 (0.105–0.154) | 0.229 (0.225–0.280) | 9225 (6528–9416) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.052 (0.051–0.082) | 0.168 (0.162–0.199) | 15413 (10510–15885) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.359 (2.325–2.365) | 9.671 (9.607–9.727) | 303 (302–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.125 (0.120–0.128) | 22065 (21841–22134) |
| `overconstrained/relaxed` | persia | 0.215 (0.210–0.265) | 0.620 (0.616–0.720) | 4158 (3409–4212) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T0445-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.915 (0.865–0.935) | 6.051 (5.851–9.847) | 783 (544–792) |
| `term` | tantivy | 0.705 (0.616–0.740) | 7.183 (6.895–7.871) | 758 (715–768) |
| `and` | persia | 0.200 (0.195–0.205) | 1.714 (1.520–2.019) | 2781 (2611–2971) |
| `and` | tantivy | 0.093 (0.088–0.103) | 0.760 (0.671–0.807) | 7299 (7052–8341) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.182 (0.180–0.187) | 0.524 (0.518–0.586) | 4735 (4673–4799) |
| `phrase` | persia | 0.378 (0.367–0.395) | 2.213 (2.032–3.563) | 1844 (1774–1931) |
| `phrase` | tantivy | 0.119 (0.111–0.122) | 2.103 (1.883–2.155) | 3297 (3204–3357) |
| `filtered` | persia | 0.219 (0.210–0.243) | 0.511 (0.507–0.538) | 4059 (3760–4202) |
| `filtered` | tantivy | 0.122 (0.121–0.134) | 0.421 (0.414–0.438) | 6748 (6172–6862) |
| `sorted` | persia | 0.178 (0.172–0.223) | 0.736 (0.650–0.936) | 5113 (4161–5278) |
| `sorted` | tantivy | 0.094 (0.093–0.096) | 0.378 (0.362–0.392) | 8872 (8780–9012) |
| `facet` | persia | 0.259 (0.243–0.301) | 0.938 (0.927–1.025) | 3436 (2942–3587) |
| `facet` | tantivy | 0.139 (0.135–0.139) | 0.382 (0.363–0.415) | 6448 (6185–6549) |
| `typo/exact` | persia | 0.023 (0.022–0.038) | 0.114 (0.090–0.128) | 36981 (23406–37684) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.630 (1.617–1.648) | 7.671 (7.527–7.727) | 369 (366–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.066 (0.058–0.071) | 69357 (68957–72026) |
| `typo/relaxed` | persia | 0.103 (0.100–0.145) | 0.216 (0.207–0.264) | 9417 (6963–9741) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.064 (0.063–0.097) | 0.230 (0.220–0.254) | 12958 (9563–13091) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.357 (2.341–2.373) | 9.759 (9.615–9.791) | 302 (301–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.127 (0.118–0.131) | 22053 (21201–22580) |
| `overconstrained/relaxed` | persia | 0.209 (0.198–0.241) | 0.598 (0.583–0.671) | 4289 (3710–4420) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T0445-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17236 (8503–17345) | 60375 (58831–60776) |
| commit p99 ms | 346.11 (339.20–1556.48) | 217.73 (200.57–239.87) |
| index bytes | 84250720 (84250720–119923168) | 75483050 (75478200–75492895) |
| cold open ms | 27.28 (26.99–46.26) | 12.99 (12.72–13.25) |
| first query after cold open ms | 32.02 (31.62–44.57) | 19.89 (19.74–21.12) |
| peak RSS during load kB | 410012 (404528–425644) | 314752 (287436–333592) |
| peak RSS during queries kB | 151268 (120232–256076) | 346528 (298388–369136) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T0445-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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

Run `2026-12-07T0445-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.330–0.365) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "196c6b18fef09aea2f48b0c17173839e9e9c101b",
  "dirty_paths": [],
  "load": [
    1.14,
    1.27,
    1.48
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.75
    ],
    [
      "k10temp/Tctl",
      77.125
    ]
  ],
  "uptime": "01:45:30 up 11:33,  1 user,  load average: 1.14, 1.27, 1.48",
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

