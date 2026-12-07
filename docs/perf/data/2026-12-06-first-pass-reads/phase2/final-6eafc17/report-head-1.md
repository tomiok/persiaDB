# Comparison run `2026-12-07T1845-200k-6eafc174482e`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1845-200k-6eafc174482e (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1110 (range 0.1090–0.1210, n=5) ms / tantivy 0.1220 (range 0.1200–0.1250, n=5) ms = 0.910x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3220 (range 0.3070–0.3350, n=5) ms / tantivy 0.2300 (range 0.2280–0.2400, n=5) ms = 1.400x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2970 (range 1.2000–1.3540, n=5) ms / tantivy 0.8720 (range 0.8650–0.8990, n=5) ms = 1.487x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5000 (range 0.4970–0.5210, n=5) ms / tantivy 0.4000 (range 0.3960–0.4090, n=5) ms = 1.250x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6860 (range 0.5740–0.6910, n=5) ms / tantivy 0.2840 (range 0.2760–0.2860, n=5) ms = 2.415x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9460 (range 0.9240–1.0010, n=5) ms / tantivy 0.4040 (range 0.3830–0.4180, n=5) ms = 2.342x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 58786.8655 (range 55081.6637–61308.4162, n=5) docs/s / persia 17373.6195 (range 4306.9815–18002.7522, n=5) docs/s = 3.384x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6522, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3600–0.3900, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1845-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.066 (0.065–0.070) | 0.111 (0.109–0.121) | 15447 (14447–15746) |
| `term` | tantivy | 0.085 (0.083–0.087) | 0.122 (0.120–0.125) | 11883 (11638–12061) |
| `and` | persia | 0.080 (0.079–0.082) | 0.322 (0.307–0.335) | 10235 (10154–10403) |
| `and` | tantivy | 0.080 (0.079–0.081) | 0.230 (0.228–0.240) | 11340 (11190–11481) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.172 (0.171–0.173) | 0.442 (0.433–0.453) | 5135 (5074–5182) |
| `phrase` | persia | 0.120 (0.119–0.122) | 1.297 (1.200–1.354) | 4679 (4623–4739) |
| `phrase` | tantivy | 0.095 (0.092–0.098) | 0.872 (0.865–0.899) | 6485 (6395–6527) |
| `filtered` | persia | 0.207 (0.204–0.210) | 0.500 (0.497–0.521) | 4342 (4267–4402) |
| `filtered` | tantivy | 0.119 (0.117–0.121) | 0.400 (0.396–0.409) | 7154 (6989–7186) |
| `sorted` | persia | 0.176 (0.174–0.178) | 0.686 (0.574–0.691) | 5149 (5144–5284) |
| `sorted` | tantivy | 0.090 (0.090–0.095) | 0.284 (0.276–0.286) | 9668 (9302–9730) |
| `facet` | persia | 0.247 (0.237–0.251) | 0.946 (0.924–1.001) | 3616 (3564–3683) |
| `facet` | tantivy | 0.135 (0.133–0.137) | 0.404 (0.383–0.418) | 6603 (6510–6706) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.059 (0.054–0.060) | 55177 (54522–55686) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.592 (1.583–1.632) | 7.595 (7.491–7.751) | 378 (370–381) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.062–0.066) | 70972 (69452–71778) |
| `typo/relaxed` | persia | 0.100 (0.098–0.106) | 0.218 (0.209–0.222) | 9757 (9367–10025) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.048 (0.048–0.049) | 0.151 (0.136–0.153) | 16741 (16592–17058) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.301 (2.285–2.355) | 9.479 (9.423–9.655) | 310 (303–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.128 (0.122–0.134) | 22076 (21825–22342) |
| `overconstrained/relaxed` | persia | 0.202 (0.192–0.205) | 0.578 (0.561–0.615) | 4435 (4377–4597) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1845-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.587 (0.564–0.647) | 2.071 (2.051–2.525) | 1526 (1350–1559) |
| `term` | tantivy | 0.681 (0.593–0.800) | 7.055 (7.007–7.275) | 765 (741–779) |
| `and` | persia | 0.279 (0.266–0.293) | 1.344 (1.244–1.432) | 2777 (2611–2888) |
| `and` | tantivy | 0.090 (0.086–0.099) | 0.725 (0.678–0.857) | 7635 (6928–8243) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.177–0.186) | 0.518 (0.439–0.611) | 4861 (4641–5053) |
| `phrase` | persia | 0.340 (0.332–0.364) | 1.781 (1.695–1.864) | 2208 (2098–2248) |
| `phrase` | tantivy | 0.116 (0.112–0.117) | 2.018 (1.815–2.159) | 3315 (3304–3353) |
| `filtered` | persia | 0.219 (0.201–0.241) | 0.571 (0.535–0.592) | 3914 (3615–4189) |
| `filtered` | tantivy | 0.121 (0.117–0.124) | 0.407 (0.399–0.417) | 6938 (6740–7015) |
| `sorted` | persia | 0.188 (0.184–0.190) | 0.747 (0.701–0.774) | 4684 (4643–4751) |
| `sorted` | tantivy | 0.091 (0.091–0.095) | 0.380 (0.373–0.391) | 9095 (8798–9136) |
| `facet` | persia | 0.258 (0.247–0.260) | 1.094 (1.004–1.121) | 3386 (3314–3518) |
| `facet` | tantivy | 0.135 (0.134–0.136) | 0.364 (0.361–0.398) | 6636 (6482–6712) |
| `typo/exact` | persia | 0.022 (0.021–0.023) | 0.111 (0.109–0.112) | 37739 (37267–38294) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.610 (1.582–1.641) | 7.507 (7.479–7.659) | 375 (369–379) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.063 (0.056–0.065) | 70935 (70091–71226) |
| `typo/relaxed` | persia | 0.101 (0.097–0.104) | 0.210 (0.206–0.226) | 9731 (9616–10099) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.064) | 0.331 (0.307–0.345) | 12961 (12669–13010) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.305 (2.289–2.357) | 9.551 (9.431–9.655) | 310 (303–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.129 (0.123–0.135) | 22076 (21664–22256) |
| `overconstrained/relaxed` | persia | 0.196 (0.190–0.215) | 0.552 (0.542–0.631) | 4607 (4291–4646) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1845-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17374 (4307–18003) | 58787 (55082–61308) |
| commit p99 ms | 337.92 (328.19–1508.35) | 249.09 (207.23–296.19) |
| index bytes | 84250720 (84250720–95376312) | 75482906 (75480319–75486955) |
| cold open ms | 19.88 (19.61–20.69) | 12.87 (12.80–13.19) |
| first query after cold open ms | 24.82 (24.35–25.06) | 19.73 (19.48–20.26) |
| peak RSS during load kB | 406896 (402932–414952) | 302644 (271184–316660) |
| peak RSS during queries kB | 123156 (112388–206656) | 320492 (284392–349124) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1845-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5133–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5471–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5842–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1845-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.360–0.390) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "6eafc174482e2701496f863edbefb38dca68f1f8",
  "dirty_paths": [],
  "load": [
    1.43,
    1.28,
    1.46
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.5
    ],
    [
      "k10temp/Tctl",
      76.625
    ]
  ],
  "uptime": "15:45:32 up 1 day,  1:33,  1 user,  load average: 1.43, 1.28, 1.46",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 6eafc174482e2701496f863edbefb38dca68f1f8 (path dependency, this checkout)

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

