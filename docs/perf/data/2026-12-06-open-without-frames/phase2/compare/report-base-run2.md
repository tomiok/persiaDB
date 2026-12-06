# Comparison run `2026-12-06T1956-200k-9c0dfa1f7722`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T1956-200k-9c0dfa1f7722 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1530 (range 0.1390–0.1550, n=5) ms / tantivy 0.1220 (range 0.1180–0.1250, n=5) ms = 1.254x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `and`: persia 0.5090 (range 0.5020–0.5290, n=5) ms / tantivy 0.2310 (range 0.2220–0.2360, n=5) ms = 2.203x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `phrase`: persia 2.1510 (range 1.5510–2.1950, n=5) ms / tantivy 0.9000 (range 0.8960–0.9540, n=5) ms = 2.390x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.7610 (range 0.6950–0.7910, n=5) ms / tantivy 0.4000 (range 0.3990–0.4070, n=5) ms = 1.902x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 1.0110 (range 0.9560–1.0200, n=5) ms / tantivy 0.2860 (range 0.2720–0.3180, n=5) ms = 3.535x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.6050 (range 1.5450–1.8260, n=5) ms / tantivy 0.4010 (range 0.3950–0.4110, n=5) ms = 4.002x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 51224.9496 (range 9823.2700–55542.9149, n=5) docs/s / persia 16779.3480 (range 16701.4613–16810.2289, n=5) docs/s = 3.053x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6522, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3650 (range 0.3600–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: INELIGIBLE (no verdict):
  - governor ["schedutil"], not performance (recorded as found)
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T1956-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.072 (0.065–0.072) | 0.153 (0.139–0.155) | 13299 (13041–14632) |
| `term` | tantivy | 0.085 (0.084–0.086) | 0.122 (0.118–0.125) | 11870 (11826–11957) |
| `and` | persia | 0.080 (0.077–0.082) | 0.509 (0.502–0.529) | 8531 (8345–8963) |
| `and` | tantivy | 0.078 (0.078–0.080) | 0.231 (0.222–0.236) | 11468 (11309–11584) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.172–0.178) | 0.453 (0.441–0.462) | 5120 (4936–5153) |
| `phrase` | persia | 0.122 (0.117–0.124) | 2.151 (1.551–2.195) | 3363 (3157–3746) |
| `phrase` | tantivy | 0.094 (0.091–0.096) | 0.900 (0.896–0.954) | 6461 (6376–6493) |
| `filtered` | persia | 0.335 (0.315–0.346) | 0.761 (0.695–0.791) | 2776 (2630–3012) |
| `filtered` | tantivy | 0.119 (0.117–0.119) | 0.400 (0.399–0.407) | 7161 (7080–7177) |
| `sorted` | persia | 0.201 (0.184–0.207) | 1.011 (0.956–1.020) | 3791 (3694–4184) |
| `sorted` | tantivy | 0.092 (0.091–0.094) | 0.286 (0.272–0.318) | 9620 (9419–9680) |
| `facet` | persia | 0.299 (0.283–0.317) | 1.605 (1.545–1.826) | 2551 (2416–2749) |
| `facet` | tantivy | 0.134 (0.133–0.138) | 0.401 (0.395–0.411) | 6632 (6478–6706) |
| `typo/exact` | persia | 0.015 (0.015–0.016) | 0.057 (0.053–0.072) | 55805 (52412–56589) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.594 (1.586–1.728) | 7.535 (7.483–8.207) | 378 (348–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.012 (0.012–0.013) | 0.068 (0.057–0.071) | 71061 (69632–71878) |
| `typo/relaxed` | persia | 0.116 (0.111–0.120) | 0.312 (0.306–0.325) | 8631 (8512–9141) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.048 (0.046–0.049) | 0.208 (0.203–0.218) | 16027 (15444–16447) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.297 (2.289–2.509) | 9.495 (9.439–10.287) | 310 (285–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.127 (0.120–0.131) | 22349 (22010–22462) |
| `overconstrained/relaxed` | persia | 0.273 (0.264–0.279) | 0.976 (0.928–1.018) | 3165 (3088–3200) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T1956-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.124 (0.101–0.126) | 0.291 (0.277–0.321) | 7320 (6993–8585) |
| `term` | tantivy | 0.736 (0.590–0.748) | 7.427 (7.111–7.623) | 743 (733–751) |
| `and` | persia | 0.126 (0.100–0.152) | 0.514 (0.510–0.547) | 6330 (5704–7430) |
| `and` | tantivy | 0.140 (0.116–0.163) | 0.806 (0.726–0.866) | 5131 (4683–5428) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.213 (0.207–0.219) | 0.626 (0.605–0.642) | 3992 (3905–4152) |
| `phrase` | persia | 0.133 (0.131–0.157) | 2.043 (1.669–2.093) | 3039 (2920–3486) |
| `phrase` | tantivy | 0.116 (0.113–0.129) | 2.015 (1.879–2.149) | 3302 (3168–3353) |
| `filtered` | persia | 0.352 (0.317–0.356) | 0.741 (0.716–0.814) | 2567 (2545–2863) |
| `filtered` | tantivy | 0.118 (0.118–0.120) | 0.406 (0.402–0.431) | 7033 (6794–7043) |
| `sorted` | persia | 0.193 (0.190–0.276) | 0.962 (0.925–0.975) | 3674 (3025–4045) |
| `sorted` | tantivy | 0.092 (0.091–0.095) | 0.373 (0.354–0.376) | 9142 (8814–9162) |
| `facet` | persia | 0.312 (0.300–0.362) | 1.614 (1.357–1.785) | 2400 (2247–2719) |
| `facet` | tantivy | 0.133 (0.132–0.135) | 0.400 (0.361–0.407) | 6642 (6552–6743) |
| `typo/exact` | persia | 0.021 (0.020–0.022) | 0.058 (0.057–0.060) | 41804 (41297–42703) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.600 (1.595–1.732) | 7.535 (7.471–8.131) | 373 (347–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.066 (0.055–0.073) | 71760 (69450–71847) |
| `typo/relaxed` | persia | 0.117 (0.116–0.122) | 0.306 (0.225–0.312) | 8782 (8330–8869) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.056 (0.055–0.058) | 0.221 (0.178–0.224) | 14154 (14138–14887) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.309 (2.281–2.507) | 9.599 (9.455–10.295) | 310 (285–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.132 (0.121–0.133) | 22291 (21963–22409) |
| `overconstrained/relaxed` | persia | 0.273 (0.242–0.284) | 1.015 (0.854–1.030) | 3108 (3084–3602) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T1956-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16779 (16701–16810) | 51225 (9823–55543) |
| commit p99 ms | 355.33 (352.51–366.33) | 280.57 (260.61–6361.09) |
| index bytes | 84250720 (84250720–84250720) | 75484070 (75421534–75489355) |
| cold open ms | 155.99 (153.95–157.01) | 13.43 (12.98–13.54) |
| first query after cold open ms | 32.66 (20.87–34.06) | 19.97 (19.60–20.41) |
| peak RSS during load kB | 412168 (410976–413308) | 298412 (280556–335244) |
| peak RSS during queries kB | 148024 (147916–208136) | 316360 (302196–361380) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T1956-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6098) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6522) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T1956-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.365 (0.360–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
- eligible: false ["governor [\"schedutil\"], not performance (recorded as found)"]

```json
{
  "label": "internal, single desktop, not publishable",
  "cpu_model": "AMD Ryzen 5 3600 6-Core Processor",
  "cpu_topology": "1 socket(s) x 6 core(s) x 2 thread(s) = 12 logical",
  "cores": 6,
  "threads": 12,
  "cpu_mhz": "min 2200.0000 max 4208.2031",
  "governor": [
    "schedutil"
  ],
  "turbo": "cpufreq/boost=1",
  "smt": "on",
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "9c0dfa1f7722789b4df28ebe93229c76cdadbebf",
  "dirty_paths": [],
  "load": [
    1.69,
    1.43,
    1.46
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      65.0
    ],
    [
      "k10temp/Tctl",
      75.5
    ]
  ],
  "uptime": "16:55:27 up  2:43,  1 user,  load average: 1.69, 1.43, 1.46",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 9c0dfa1f7722789b4df28ebe93229c76cdadbebf (path dependency, this checkout)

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

