# Comparison run `2026-12-07T2102-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2102-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1160 (range 0.1070–0.1680, n=5) ms / tantivy 0.1240 (range 0.1220–0.1300, n=5) ms = 0.935x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3570 (range 0.3420–0.3970, n=5) ms / tantivy 0.2340 (range 0.2230–0.2490, n=5) ms = 1.526x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2670 (range 1.2160–1.4440, n=5) ms / tantivy 0.9410 (range 0.9250–0.9800, n=5) ms = 1.346x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5010 (range 0.4870–0.5760, n=5) ms / tantivy 0.4120 (range 0.4050–0.4190, n=5) ms = 1.216x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6370 (range 0.5610–0.6950, n=5) ms / tantivy 0.2890 (range 0.2770–0.3360, n=5) ms = 2.204x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9680 (range 0.9290–1.1670, n=5) ms / tantivy 0.4060 (range 0.4000–0.4520, n=5) ms = 2.384x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59696.8791 (range 47691.0283–61247.7330, n=5) docs/s / persia 16926.2045 (range 8757.8819–17306.3953, n=5) docs/s = 3.527x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3500–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2102-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.069 (0.065–0.113) | 0.116 (0.107–0.168) | 14822 (9198–15618) |
| `term` | tantivy | 0.086 (0.085–0.089) | 0.124 (0.122–0.130) | 11782 (11421–11859) |
| `and` | persia | 0.086 (0.083–0.121) | 0.357 (0.342–0.397) | 9511 (7246–9968) |
| `and` | tantivy | 0.081 (0.080–0.083) | 0.234 (0.223–0.249) | 11254 (11143–11334) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.175–0.178) | 0.458 (0.438–0.469) | 5022 (4963–5040) |
| `phrase` | persia | 0.123 (0.120–0.187) | 1.267 (1.216–1.444) | 4514 (3583–4658) |
| `phrase` | tantivy | 0.096 (0.093–0.099) | 0.941 (0.925–0.980) | 6353 (6256–6396) |
| `filtered` | persia | 0.211 (0.200–0.248) | 0.501 (0.487–0.576) | 4250 (3679–4488) |
| `filtered` | tantivy | 0.121 (0.120–0.123) | 0.412 (0.405–0.419) | 7006 (6893–7087) |
| `sorted` | persia | 0.170 (0.160–0.218) | 0.637 (0.561–0.695) | 5396 (4260–5673) |
| `sorted` | tantivy | 0.094 (0.093–0.095) | 0.289 (0.277–0.336) | 9424 (9332–9500) |
| `facet` | persia | 0.256 (0.244–0.313) | 0.968 (0.929–1.167) | 3527 (2888–3675) |
| `facet` | tantivy | 0.138 (0.136–0.140) | 0.406 (0.400–0.452) | 6443 (6347–6576) |
| `typo/exact` | persia | 0.016 (0.016–0.025) | 0.064 (0.054–0.098) | 53095 (36039–55217) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.619 (1.596–1.636) | 7.699 (7.591–7.763) | 372 (368–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.064 (0.061–0.078) | 69920 (68467–70669) |
| `typo/relaxed` | persia | 0.105 (0.098–0.160) | 0.233 (0.205–0.286) | 9451 (6272–9984) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.052 (0.050–0.084) | 0.159 (0.152–0.204) | 15566 (10698–16168) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.343 (2.319–2.363) | 9.615 (9.511–9.719) | 305 (302–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.130 (0.116–0.135) | 22046 (21659–22173) |
| `overconstrained/relaxed` | persia | 0.214 (0.197–0.288) | 0.615 (0.574–0.979) | 4183 (3224–4477) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2102-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.941 (0.879–0.951) | 6.083 (5.827–10.367) | 767 (528–783) |
| `term` | tantivy | 0.655 (0.630–0.769) | 7.075 (6.895–7.383) | 760 (750–765) |
| `and` | persia | 0.200 (0.192–0.214) | 1.663 (1.625–1.986) | 2667 (2578–2947) |
| `and` | tantivy | 0.093 (0.086–0.106) | 0.666 (0.616–0.726) | 7767 (7434–8012) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.183 (0.179–0.191) | 0.520 (0.508–0.564) | 4738 (4608–4819) |
| `phrase` | persia | 0.371 (0.347–0.386) | 2.097 (1.869–3.707) | 1845 (1794–1919) |
| `phrase` | tantivy | 0.119 (0.116–0.124) | 1.964 (1.874–2.229) | 3272 (3231–3340) |
| `filtered` | persia | 0.215 (0.201–0.247) | 0.509 (0.484–0.576) | 4170 (3683–4374) |
| `filtered` | tantivy | 0.123 (0.120–0.124) | 0.412 (0.400–0.429) | 6815 (6642–7031) |
| `sorted` | persia | 0.175 (0.166–0.217) | 0.760 (0.734–0.785) | 5103 (4296–5384) |
| `sorted` | tantivy | 0.094 (0.094–0.096) | 0.373 (0.370–0.390) | 8908 (8855–9032) |
| `facet` | persia | 0.256 (0.248–0.303) | 0.917 (0.914–1.062) | 3448 (2981–3575) |
| `facet` | tantivy | 0.139 (0.136–0.139) | 0.388 (0.368–0.413) | 6418 (6390–6594) |
| `typo/exact` | persia | 0.023 (0.022–0.037) | 0.112 (0.095–0.126) | 37714 (23676–37897) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.620 (1.596–1.660) | 7.623 (7.571–7.731) | 370 (366–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.064 (0.058–0.069) | 70247 (68152–70596) |
| `typo/relaxed` | persia | 0.105 (0.103–0.153) | 0.216 (0.209–1.974) | 9240 (6379–9574) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.063 (0.061–0.098) | 0.236 (0.181–0.267) | 12915 (9501–13194) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.333 (2.319–2.403) | 9.647 (9.575–9.759) | 306 (294–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.131 (0.125–0.138) | 21955 (21591–22263) |
| `overconstrained/relaxed` | persia | 0.211 (0.207–0.257) | 0.669 (0.580–1.078) | 4210 (3513–4329) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2102-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16926 (8758–17306) | 59697 (47691–61248) |
| commit p99 ms | 350.46 (333.82–1531.90) | 222.85 (205.69–832.00) |
| index bytes | 84250720 (84250720–119923168) | 75484884 (75471059–75487510) |
| cold open ms | 27.83 (26.86–48.07) | 13.02 (12.77–13.21) |
| first query after cold open ms | 31.76 (31.55–43.87) | 19.81 (19.60–19.99) |
| peak RSS during load kB | 413492 (403060–413964) | 308356 (299864–320368) |
| peak RSS during queries kB | 77484 (69776–286176) | 315068 (291500–354620) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2102-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2102-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.350–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.59,
    2.12,
    2.06
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      75.0
    ],
    [
      "k10temp/Tctl",
      82.0
    ]
  ],
  "uptime": "18:02:24 up 1 day,  3:50,  1 user,  load average: 1.59, 2.12, 2.06",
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

