# Comparison run `2026-12-07T1838-200k-19ed142f99c2`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1838-200k-19ed142f99c2 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1170 (range 0.1080–0.1490, n=5) ms / tantivy 0.1250 (range 0.1230–0.1290, n=5) ms = 0.936x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3200 (range 0.3080–0.3750, n=5) ms / tantivy 0.2370 (range 0.2290–0.2470, n=5) ms = 1.350x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2960 (range 1.1520–1.3740, n=5) ms / tantivy 0.8790 (range 0.8540–0.9520, n=5) ms = 1.474x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5020 (range 0.4800–0.5590, n=5) ms / tantivy 0.4040 (range 0.3970–0.4080, n=5) ms = 1.243x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6550 (range 0.5590–0.7600, n=5) ms / tantivy 0.2820 (range 0.2760–0.3030, n=5) ms = 2.323x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0780 (range 0.9770–1.1190, n=5) ms / tantivy 0.3840 (range 0.3750–0.4090, n=5) ms = 2.807x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59116.5440 (range 50557.3519–59888.5508, n=5) docs/s / persia 17916.6658 (range 9729.8744–18032.1039, n=5) docs/s = 3.300x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3350–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1838-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.064–0.101) | 0.117 (0.108–0.149) | 15043 (10318–15859) |
| `term` | tantivy | 0.086 (0.085–0.086) | 0.125 (0.123–0.129) | 11817 (11761–11880) |
| `and` | persia | 0.082 (0.079–0.116) | 0.320 (0.308–0.375) | 10098 (7471–10370) |
| `and` | tantivy | 0.081 (0.077–0.081) | 0.237 (0.229–0.247) | 11227 (11146–11513) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.170–0.174) | 0.452 (0.441–0.489) | 5045 (5022–5167) |
| `phrase` | persia | 0.120 (0.118–0.172) | 1.296 (1.152–1.374) | 4609 (3786–4710) |
| `phrase` | tantivy | 0.095 (0.094–0.099) | 0.879 (0.854–0.952) | 6461 (6427–6587) |
| `filtered` | persia | 0.209 (0.199–0.252) | 0.502 (0.480–0.559) | 4304 (3663–4510) |
| `filtered` | tantivy | 0.120 (0.118–0.120) | 0.404 (0.397–0.408) | 6997 (6969–7151) |
| `sorted` | persia | 0.175 (0.169–0.227) | 0.655 (0.559–0.760) | 5175 (4040–5369) |
| `sorted` | tantivy | 0.092 (0.090–0.093) | 0.282 (0.276–0.303) | 9580 (9535–9683) |
| `facet` | persia | 0.251 (0.243–0.314) | 1.078 (0.977–1.119) | 3510 (2874–3665) |
| `facet` | tantivy | 0.136 (0.133–0.137) | 0.384 (0.375–0.409) | 6589 (6546–6714) |
| `typo/exact` | persia | 0.016 (0.015–0.024) | 0.056 (0.053–0.108) | 54912 (36215–56257) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.618 (1.588–1.625) | 7.675 (7.511–7.783) | 371 (370–379) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.060–0.075) | 69765 (68851–71388) |
| `typo/relaxed` | persia | 0.104 (0.096–0.156) | 0.226 (0.208–0.260) | 9610 (6451–10173) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.048–0.080) | 0.152 (0.149–0.186) | 16472 (11221–16880) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.339 (2.299–2.359) | 9.655 (9.447–9.711) | 304 (303–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.127 (0.122–0.133) | 21895 (21799–22430) |
| `overconstrained/relaxed` | persia | 0.204 (0.194–0.261) | 0.583 (0.571–0.743) | 4373 (3402–4555) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1838-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.595 (0.576–0.636) | 2.157 (2.049–3.357) | 1499 (1226–1531) |
| `term` | tantivy | 0.747 (0.694–0.755) | 6.999 (6.955–7.359) | 754 (739–771) |
| `and` | persia | 0.273 (0.259–0.286) | 1.326 (1.295–1.347) | 2856 (2740–2968) |
| `and` | tantivy | 0.094 (0.085–0.098) | 0.649 (0.597–0.719) | 7608 (7603–8053) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.182 (0.179–0.185) | 0.549 (0.500–0.729) | 4774 (4733–4805) |
| `phrase` | persia | 0.331 (0.327–0.345) | 1.780 (1.732–2.383) | 2235 (2173–2243) |
| `phrase` | tantivy | 0.115 (0.110–0.117) | 1.977 (1.881–2.109) | 3345 (3329–3386) |
| `filtered` | persia | 0.240 (0.219–0.287) | 0.553 (0.541–0.596) | 3653 (3136–3977) |
| `filtered` | tantivy | 0.122 (0.118–0.125) | 0.409 (0.398–0.420) | 6902 (6758–7002) |
| `sorted` | persia | 0.191 (0.187–0.233) | 0.767 (0.758–0.917) | 4549 (3958–4602) |
| `sorted` | tantivy | 0.092 (0.091–0.095) | 0.372 (0.365–0.379) | 9032 (8997–9087) |
| `facet` | persia | 0.259 (0.252–0.321) | 1.110 (1.095–1.334) | 3300 (2688–3318) |
| `facet` | tantivy | 0.137 (0.135–0.138) | 0.370 (0.358–0.377) | 6567 (6507–6646) |
| `typo/exact` | persia | 0.022 (0.021–0.037) | 0.111 (0.108–0.148) | 38573 (23305–39120) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.628 (1.592–1.630) | 7.663 (7.479–7.707) | 369 (368–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.061 (0.059–0.067) | 69343 (69275–70931) |
| `typo/relaxed` | persia | 0.106 (0.102–0.147) | 0.226 (0.193–0.248) | 9288 (6867–9654) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.060 (0.060–0.098) | 0.307 (0.273–0.325) | 13042 (9437–13205) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.339 (2.297–2.363) | 9.647 (9.519–9.719) | 304 (302–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.127 (0.119–0.133) | 21836 (21648–22464) |
| `overconstrained/relaxed` | persia | 0.217 (0.204–0.248) | 0.613 (0.584–0.709) | 4170 (3561–4440) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1838-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17917 (9730–18032) | 59117 (50557–59889) |
| commit p99 ms | 328.96 (326.91–1339.39) | 243.71 (209.66–886.78) |
| index bytes | 84250720 (84250720–119923168) | 75483128 (75477021–75492103) |
| cold open ms | 20.13 (19.63–38.52) | 12.93 (12.79–12.96) |
| first query after cold open ms | 24.45 (24.09–34.67) | 19.57 (19.08–19.98) |
| peak RSS during load kB | 411832 (405364–416248) | 312564 (299880–330336) |
| peak RSS during queries kB | 181424 (69348–269384) | 317728 (273080–354364) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1838-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1838-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.335–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "19ed142f99c22f43454a8aea4b372e43a4338f15",
  "dirty_paths": [],
  "load": [
    1.52,
    1.47,
    1.62
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.25
    ],
    [
      "k10temp/Tctl",
      74.625
    ]
  ],
  "uptime": "15:38:21 up 1 day,  1:26,  1 user,  load average: 1.52, 1.47, 1.62",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 19ed142f99c22f43454a8aea4b372e43a4338f15 (path dependency, this checkout)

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

