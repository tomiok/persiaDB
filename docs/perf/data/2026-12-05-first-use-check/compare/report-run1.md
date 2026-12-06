# Comparison run `2026-12-06T0114-200k-677ceed6837e`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T0114-200k-677ceed6837e (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1260 (range 0.1130–0.1330, n=5) ms / tantivy 0.1270 (range 0.1220–0.1300, n=5) ms = 0.992x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3430 (range 0.3190–0.3520, n=5) ms / tantivy 0.2320 (range 0.2280–0.2420, n=5) ms = 1.478x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2070 (range 1.1640–1.3470, n=5) ms / tantivy 0.8980 (range 0.8950–0.9230, n=5) ms = 1.344x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5230 (range 0.5100–0.5590, n=5) ms / tantivy 0.4070 (range 0.4020–0.4160, n=5) ms = 1.285x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6980 (range 0.6010–0.7190, n=5) ms / tantivy 0.3000 (range 0.2810–0.3060, n=5) ms = 2.327x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0080 (range 0.9680–1.1000, n=5) ms / tantivy 0.3930 (range 0.3810–0.4000, n=5) ms = 2.565x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 53087.5703 (range 8159.3016–55230.2801, n=5) docs/s / persia 16831.5467 (range 7329.1361–16946.8713, n=5) docs/s = 3.154x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6522, n=5): relative drop 10.40% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3650 (range 0.3500–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T0114-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.070 (0.065–0.091) | 0.126 (0.113–0.133) | 14388 (11305–15462) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.127 (0.122–0.130) | 11705 (11690–11767) |
| `and` | persia | 0.081 (0.081–0.113) | 0.343 (0.319–0.352) | 10033 (8087–10154) |
| `and` | tantivy | 0.081 (0.079–0.082) | 0.232 (0.228–0.242) | 11250 (11105–11335) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.175–0.179) | 0.461 (0.457–0.497) | 5011 (4967–5049) |
| `phrase` | persia | 0.122 (0.121–0.155) | 1.207 (1.164–1.347) | 4527 (4340–4584) |
| `phrase` | tantivy | 0.098 (0.095–0.098) | 0.898 (0.895–0.923) | 6366 (6278–6427) |
| `filtered` | persia | 0.224 (0.208–0.228) | 0.523 (0.510–0.559) | 4031 (3949–4319) |
| `filtered` | tantivy | 0.121 (0.120–0.122) | 0.407 (0.402–0.416) | 7010 (6923–7049) |
| `sorted` | persia | 0.179 (0.175–0.195) | 0.698 (0.601–0.719) | 5124 (4765–5208) |
| `sorted` | tantivy | 0.094 (0.091–0.096) | 0.300 (0.281–0.306) | 9310 (9263–9428) |
| `facet` | persia | 0.254 (0.249–0.285) | 1.008 (0.968–1.100) | 3498 (3177–3542) |
| `facet` | tantivy | 0.138 (0.135–0.138) | 0.393 (0.381–0.400) | 6554 (6476–6602) |
| `typo/exact` | persia | 0.016 (0.015–0.024) | 0.065 (0.058–0.083) | 53826 (37097–55950) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.619 (1.602–1.631) | 7.767 (7.619–8.027) | 372 (369–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.079 (0.069–0.088) | 69728 (66451–71067) |
| `typo/relaxed` | persia | 0.103 (0.100–0.144) | 0.237 (0.228–0.257) | 9596 (6947–9654) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.048–0.077) | 0.154 (0.149–0.156) | 16567 (11952–16879) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.351 (2.325–2.373) | 9.647 (9.543–9.743) | 304 (301–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.039) | 0.129 (0.124–0.140) | 21891 (20450–22088) |
| `overconstrained/relaxed` | persia | 0.208 (0.204–0.232) | 0.630 (0.599–0.700) | 4250 (3844–4305) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T0114-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.097 (0.084–0.122) | 0.196 (0.191–0.256) | 9609 (7480–10543) |
| `term` | tantivy | 0.796 (0.634–0.823) | 7.311 (7.303–7.567) | 726 (725–777) |
| `and` | persia | 0.122 (0.103–0.142) | 0.335 (0.327–0.356) | 7476 (6452–8254) |
| `and` | tantivy | 0.098 (0.091–0.105) | 0.673 (0.545–0.802) | 7409 (6751–8323) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.188 (0.180–0.189) | 0.545 (0.523–0.609) | 4711 (4648–4781) |
| `phrase` | persia | 0.154 (0.142–0.177) | 1.179 (1.078–1.203) | 4055 (3924–4130) |
| `phrase` | tantivy | 0.117 (0.112–0.119) | 2.011 (1.989–2.033) | 3299 (3258–3329) |
| `filtered` | persia | 0.223 (0.221–0.239) | 0.553 (0.496–0.618) | 3923 (3798–4064) |
| `filtered` | tantivy | 0.123 (0.120–0.126) | 0.408 (0.404–0.431) | 6764 (6628–6937) |
| `sorted` | persia | 0.181 (0.174–0.200) | 0.559 (0.535–0.623) | 5036 (4566–5140) |
| `sorted` | tantivy | 0.095 (0.093–0.108) | 0.383 (0.373–0.454) | 8711 (7791–8955) |
| `facet` | persia | 0.261 (0.253–0.262) | 0.968 (0.857–1.024) | 3424 (3413–3474) |
| `facet` | tantivy | 0.139 (0.134–0.142) | 0.371 (0.367–0.388) | 6524 (6346–6536) |
| `typo/exact` | persia | 0.022 (0.021–0.035) | 0.061 (0.060–0.087) | 40103 (25440–40402) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.635 (1.611–1.649) | 7.695 (7.539–7.739) | 366 (363–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.062 (0.057–0.069) | 69795 (68405–71007) |
| `typo/relaxed` | persia | 0.102 (0.102–0.140) | 0.214 (0.212–0.229) | 9614 (7278–9698) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.059 (0.058–0.090) | 0.159 (0.158–0.162) | 14436 (10347–14585) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.357 (2.317–2.375) | 9.695 (9.511–9.775) | 303 (301–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.131 (0.127–0.135) | 21775 (21451–22285) |
| `overconstrained/relaxed` | persia | 0.211 (0.201–0.227) | 0.602 (0.580–0.729) | 4218 (3975–4344) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T0114-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16832 (7329–16947) | 53088 (8159–55230) |
| commit p99 ms | 348.42 (337.66–2029.57) | 303.87 (270.85–7208.96) |
| index bytes | 84250720 (84250720–135327176) | 75485726 (75440520–75489672) |
| cold open ms | 168.26 (161.34–245.30) | 13.02 (12.77–13.40) |
| first query after cold open ms | 21.10 (20.96–29.90) | 20.02 (19.73–20.14) |
| peak RSS during load kB | 410180 (405132–428844) | 317740 (311476–327320) |
| peak RSS during queries kB | 148052 (147884–432148) | 320900 (277200–340168) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T0114-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6097 (0.6096–0.6098) |
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7971–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T0114-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.365 (0.350–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "677ceed6837e0bec66debee66d4830ed94f04c33",
  "dirty_paths": [],
  "load": [
    2.09,
    1.96,
    1.92
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      76.5
    ],
    [
      "k10temp/Tctl",
      81.125
    ]
  ],
  "uptime": "22:13:44 up 85 days, 10:26,  1 user,  load average: 2.09, 1.96, 1.92",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 677ceed6837e0bec66debee66d4830ed94f04c33 (path dependency, this checkout)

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

