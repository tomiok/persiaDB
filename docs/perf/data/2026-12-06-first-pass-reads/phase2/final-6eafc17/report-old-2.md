# Comparison run `2026-12-07T1852-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1852-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1140 (range 0.1120–0.1210, n=5) ms / tantivy 0.1230 (range 0.1200–0.1270, n=5) ms = 0.927x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3600 (range 0.3410–0.3770, n=5) ms / tantivy 0.2380 (range 0.2250–0.2430, n=5) ms = 1.513x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3830 (range 1.1600–1.3840, n=5) ms / tantivy 0.8900 (range 0.8790–0.9340, n=5) ms = 1.554x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4920 (range 0.4890–0.5130, n=5) ms / tantivy 0.4030 (range 0.3910–0.4040, n=5) ms = 1.221x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5810 (range 0.5640–0.6950, n=5) ms / tantivy 0.2830 (range 0.2730–0.2860, n=5) ms = 2.053x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9710 (range 0.9160–1.0490, n=5) ms / tantivy 0.3940 (range 0.3710–0.4300, n=5) ms = 2.464x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 61453.8370 (range 51893.9987–62162.1126, n=5) docs/s / persia 17414.8271 (range 17368.8867–17534.6093, n=5) docs/s = 3.529x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3650 (range 0.3450–0.3700, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1852-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.065–0.071) | 0.114 (0.112–0.121) | 14887 (14386–15493) |
| `term` | tantivy | 0.085 (0.084–0.086) | 0.123 (0.120–0.127) | 11913 (11763–12037) |
| `and` | persia | 0.085 (0.083–0.085) | 0.360 (0.341–0.377) | 9678 (9630–9770) |
| `and` | tantivy | 0.078 (0.077–0.081) | 0.238 (0.225–0.243) | 11505 (11399–11554) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.172 (0.172–0.173) | 0.446 (0.435–0.468) | 5126 (5092–5142) |
| `phrase` | persia | 0.121 (0.120–0.123) | 1.383 (1.160–1.384) | 4547 (4535–4587) |
| `phrase` | tantivy | 0.096 (0.095–0.098) | 0.890 (0.879–0.934) | 6503 (6443–6516) |
| `filtered` | persia | 0.206 (0.205–0.213) | 0.492 (0.489–0.513) | 4349 (4221–4372) |
| `filtered` | tantivy | 0.118 (0.117–0.120) | 0.403 (0.391–0.404) | 7165 (7095–7212) |
| `sorted` | persia | 0.168 (0.164–0.171) | 0.581 (0.564–0.695) | 5499 (5327–5567) |
| `sorted` | tantivy | 0.092 (0.090–0.094) | 0.283 (0.273–0.286) | 9632 (9471–9723) |
| `facet` | persia | 0.250 (0.244–0.253) | 0.971 (0.916–1.049) | 3612 (3552–3648) |
| `facet` | tantivy | 0.133 (0.132–0.136) | 0.394 (0.371–0.430) | 6701 (6450–6749) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.059 (0.055–0.062) | 53216 (52720–54458) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.595 (1.584–1.599) | 7.543 (7.479–7.643) | 379 (375–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.012 (0.012–0.013) | 0.067 (0.057–0.072) | 70998 (70807–72342) |
| `typo/relaxed` | persia | 0.102 (0.099–0.105) | 0.224 (0.219–0.225) | 9668 (9337–9844) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.050–0.051) | 0.155 (0.150–0.157) | 16090 (15846–16236) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.301 (2.285–2.321) | 9.471 (9.423–9.551) | 310 (308–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.127 (0.124–0.131) | 22268 (22163–22551) |
| `overconstrained/relaxed` | persia | 0.208 (0.196–0.211) | 0.583 (0.578–0.598) | 4343 (4227–4461) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1852-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.916 (0.881–0.944) | 6.035 (5.939–6.243) | 788 (740–801) |
| `term` | tantivy | 0.657 (0.619–0.775) | 7.035 (6.747–7.343) | 762 (747–776) |
| `and` | persia | 0.190 (0.182–0.202) | 1.637 (1.508–1.827) | 2747 (2470–2868) |
| `and` | tantivy | 0.087 (0.084–0.089) | 0.677 (0.507–0.879) | 7517 (7103–8250) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.179 (0.176–0.185) | 0.517 (0.437–0.617) | 4794 (4662–4926) |
| `phrase` | persia | 0.357 (0.346–0.376) | 2.034 (1.913–2.293) | 1900 (1788–1921) |
| `phrase` | tantivy | 0.117 (0.115–0.118) | 2.006 (1.962–2.095) | 3334 (3276–3357) |
| `filtered` | persia | 0.213 (0.200–0.234) | 0.506 (0.488–0.545) | 4192 (3832–4415) |
| `filtered` | tantivy | 0.120 (0.119–0.121) | 0.406 (0.401–0.415) | 6978 (6903–6985) |
| `sorted` | persia | 0.180 (0.168–0.182) | 0.764 (0.733–0.829) | 5079 (4829–5338) |
| `sorted` | tantivy | 0.093 (0.091–0.094) | 0.373 (0.363–0.377) | 9051 (8998–9168) |
| `facet` | persia | 0.258 (0.248–0.271) | 0.928 (0.894–0.962) | 3438 (3228–3569) |
| `facet` | tantivy | 0.133 (0.131–0.136) | 0.361 (0.357–0.403) | 6708 (6574–6788) |
| `typo/exact` | persia | 0.023 (0.022–0.023) | 0.112 (0.111–0.113) | 38018 (37557–38594) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.600 (1.597–1.610) | 7.507 (7.503–7.607) | 376 (374–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.063 (0.057–0.064) | 70189 (69799–72528) |
| `typo/relaxed` | persia | 0.109 (0.104–0.117) | 0.224 (0.210–0.234) | 9285 (8778–9538) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.061–0.064) | 0.234 (0.221–0.237) | 13443 (13284–13543) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.301 (2.283–2.321) | 9.471 (9.455–9.543) | 310 (308–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.130 (0.125–0.133) | 22115 (22082–22582) |
| `overconstrained/relaxed` | persia | 0.217 (0.205–0.222) | 0.652 (0.592–0.706) | 4127 (4103–4367) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1852-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17415 (17369–17535) | 61454 (51894–62162) |
| commit p99 ms | 339.97 (330.50–346.11) | 203.01 (189.57–787.97) |
| index bytes | 84250720 (84250720–84250720) | 75483785 (75465774–75489181) |
| cold open ms | 26.08 (25.82–28.62) | 12.94 (12.82–13.10) |
| first query after cold open ms | 31.44 (31.11–32.01) | 19.83 (19.76–20.33) |
| peak RSS during load kB | 413412 (404832–421404) | 304532 (294660–331792) |
| peak RSS during queries kB | 90888 (69872–215220) | 332128 (300264–355344) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1852-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5135–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5281–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5473–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5843–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6096 (0.6096–0.6097) |
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1852-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.365 (0.345–0.370) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.23,
    1.2,
    1.35
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.25
    ],
    [
      "k10temp/Tctl",
      77.125
    ]
  ],
  "uptime": "15:52:22 up 1 day,  1:40,  1 user,  load average: 1.23, 1.20, 1.35",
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

