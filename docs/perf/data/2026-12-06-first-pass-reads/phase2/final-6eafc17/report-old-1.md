# Comparison run `2026-12-07T1831-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1831-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1150–0.1230, n=5) ms / tantivy 0.1270 (range 0.1250–0.1270, n=5) ms = 0.929x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3470 (range 0.3350–0.3880, n=5) ms / tantivy 0.2360 (range 0.2290–0.2640, n=5) ms = 1.470x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2210 (range 1.1720–1.3880, n=5) ms / tantivy 0.9190 (range 0.8900–0.9260, n=5) ms = 1.329x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5030 (range 0.4900–0.5140, n=5) ms / tantivy 0.4090 (range 0.3900–0.4160, n=5) ms = 1.230x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6280 (range 0.5570–0.7330, n=5) ms / tantivy 0.2800 (range 0.2740–0.3020, n=5) ms = 2.243x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9610 (range 0.9280–0.9850, n=5) ms / tantivy 0.4090 (range 0.3720–0.4150, n=5) ms = 2.350x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 57698.0666 (range 54498.5528–60188.3809, n=5) docs/s / persia 16924.3847 (range 8500.4688–17047.8993, n=5) docs/s = 3.409x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3650 (range 0.3500–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1831-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.066–0.070) | 0.118 (0.115–0.123) | 15039 (14334–15289) |
| `term` | tantivy | 0.086 (0.085–0.086) | 0.127 (0.125–0.127) | 11715 (11667–11921) |
| `and` | persia | 0.084 (0.083–0.085) | 0.347 (0.335–0.388) | 9782 (9514–9800) |
| `and` | tantivy | 0.080 (0.077–0.083) | 0.236 (0.229–0.264) | 11251 (11230–11490) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.172–0.176) | 0.446 (0.442–0.450) | 5027 (5024–5070) |
| `phrase` | persia | 0.120 (0.119–0.123) | 1.221 (1.172–1.388) | 4559 (4447–4599) |
| `phrase` | tantivy | 0.097 (0.095–0.099) | 0.919 (0.890–0.926) | 6362 (6328–6464) |
| `filtered` | persia | 0.208 (0.205–0.226) | 0.503 (0.490–0.514) | 4302 (4068–4390) |
| `filtered` | tantivy | 0.121 (0.116–0.122) | 0.409 (0.390–0.416) | 7026 (7000–7166) |
| `sorted` | persia | 0.169 (0.168–0.176) | 0.628 (0.557–0.733) | 5428 (5215–5492) |
| `sorted` | tantivy | 0.092 (0.091–0.094) | 0.280 (0.274–0.302) | 9434 (9399–9572) |
| `facet` | persia | 0.251 (0.247–0.257) | 0.961 (0.928–0.985) | 3579 (3508–3643) |
| `facet` | tantivy | 0.135 (0.134–0.137) | 0.409 (0.372–0.415) | 6542 (6494–6664) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.055 (0.054–0.105) | 53696 (51683–54012) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.620 (1.588–1.629) | 7.695 (7.507–7.747) | 370 (370–379) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.062 (0.060–0.068) | 70892 (70230–71910) |
| `typo/relaxed` | persia | 0.104 (0.101–0.106) | 0.224 (0.223–0.226) | 9487 (9348–9882) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.050–0.051) | 0.158 (0.150–0.163) | 15964 (15822–16128) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.349 (2.295–2.353) | 9.679 (9.423–9.703) | 304 (303–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.131 (0.125–0.132) | 21943 (21875–22337) |
| `overconstrained/relaxed` | persia | 0.209 (0.205–0.217) | 0.595 (0.585–0.637) | 4308 (4184–4360) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1831-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.901 (0.895–0.965) | 6.075 (5.743–6.263) | 792 (772–805) |
| `term` | tantivy | 0.770 (0.743–0.828) | 7.311 (7.039–7.435) | 763 (743–770) |
| `and` | persia | 0.198 (0.194–0.211) | 1.531 (1.469–1.616) | 2792 (2673–2857) |
| `and` | tantivy | 0.096 (0.086–0.098) | 0.622 (0.530–0.802) | 7638 (7408–7943) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.182 (0.180–0.187) | 0.535 (0.449–0.572) | 4711 (4659–4962) |
| `phrase` | persia | 0.360 (0.358–0.380) | 2.061 (1.983–2.267) | 1911 (1828–1957) |
| `phrase` | tantivy | 0.116 (0.115–0.119) | 1.968 (1.872–2.040) | 3318 (3283–3349) |
| `filtered` | persia | 0.216 (0.207–0.232) | 0.506 (0.490–0.572) | 4181 (3848–4292) |
| `filtered` | tantivy | 0.121 (0.119–0.124) | 0.416 (0.398–0.421) | 6862 (6784–7006) |
| `sorted` | persia | 0.176 (0.166–0.184) | 0.737 (0.730–0.768) | 5144 (4863–5379) |
| `sorted` | tantivy | 0.094 (0.092–0.094) | 0.372 (0.361–0.390) | 8934 (8817–9045) |
| `facet` | persia | 0.267 (0.247–0.272) | 0.960 (0.887–1.276) | 3358 (3211–3644) |
| `facet` | tantivy | 0.135 (0.134–0.138) | 0.368 (0.357–0.380) | 6592 (6526–6702) |
| `typo/exact` | persia | 0.022 (0.022–0.023) | 0.115 (0.111–0.115) | 38092 (37307–38313) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.621 (1.594–1.639) | 7.659 (7.475–7.727) | 369 (368–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.062 (0.060–0.067) | 70369 (68868–71359) |
| `typo/relaxed` | persia | 0.106 (0.097–0.116) | 0.221 (0.199–0.239) | 9406 (8732–10095) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.062 (0.061–0.063) | 0.221 (0.217–0.242) | 13261 (12998–13616) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.349 (2.293–2.353) | 9.679 (9.567–9.759) | 304 (303–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.131 (0.126–0.143) | 22135 (21617–22307) |
| `overconstrained/relaxed` | persia | 0.207 (0.188–0.226) | 0.584 (0.569–0.748) | 4334 (4030–4606) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1831-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16924 (8500–17048) | 57698 (54499–60188) |
| commit p99 ms | 343.55 (338.43–1444.86) | 254.72 (209.28–295.42) |
| index bytes | 84250720 (84250720–84250720) | 75490888 (75482689–75494750) |
| cold open ms | 26.18 (25.22–26.54) | 13.02 (12.84–13.10) |
| first query after cold open ms | 31.06 (30.51–31.74) | 19.74 (19.67–19.81) |
| peak RSS during load kB | 407936 (402720–409652) | 315124 (292904–321076) |
| peak RSS during queries kB | 118056 (80752–154036) | 311152 (289396–353528) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1831-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1831-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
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
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "196c6b18fef09aea2f48b0c17173839e9e9c101b",
  "dirty_paths": [],
  "load": [
    1.56,
    1.97,
    1.85
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      72.5
    ],
    [
      "k10temp/Tctl",
      77.25
    ]
  ],
  "uptime": "15:31:09 up 1 day,  1:18,  1 user,  load average: 1.56, 1.97, 1.85",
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

