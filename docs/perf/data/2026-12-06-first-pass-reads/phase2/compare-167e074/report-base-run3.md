# Comparison run `2026-12-07T1340-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1340-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1170 (range 0.1060–0.1200, n=5) ms / tantivy 0.1270 (range 0.1220–0.1270, n=5) ms = 0.921x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3640 (range 0.3280–0.3750, n=5) ms / tantivy 0.2390 (range 0.2310–0.2530, n=5) ms = 1.523x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2210 (range 1.1530–1.3670, n=5) ms / tantivy 0.9080 (range 0.8890–0.9860, n=5) ms = 1.345x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4930 (range 0.4690–0.5090, n=5) ms / tantivy 0.4060 (range 0.4040–0.4150, n=5) ms = 1.214x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6150 (range 0.5660–0.6540, n=5) ms / tantivy 0.2900 (range 0.2760–0.3330, n=5) ms = 2.121x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9930 (range 0.9440–1.0870, n=5) ms / tantivy 0.4100 (range 0.3710–0.4210, n=5) ms = 2.422x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 60076.0137 (range 58156.8611–61240.9683, n=5) docs/s / persia 17275.5257 (range 6418.3852–17364.7904, n=5) docs/s = 3.478x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3400–0.4000, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1340-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.067–0.068) | 0.117 (0.106–0.120) | 14943 (14883–15460) |
| `term` | tantivy | 0.087 (0.085–0.088) | 0.127 (0.122–0.127) | 11668 (11551–11793) |
| `and` | persia | 0.084 (0.083–0.085) | 0.364 (0.328–0.375) | 9654 (9581–9959) |
| `and` | tantivy | 0.082 (0.079–0.082) | 0.239 (0.231–0.253) | 11184 (11096–11265) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.175–0.178) | 0.450 (0.446–0.507) | 4985 (4971–5077) |
| `phrase` | persia | 0.122 (0.117–0.123) | 1.221 (1.153–1.367) | 4579 (4526–4827) |
| `phrase` | tantivy | 0.098 (0.096–0.100) | 0.908 (0.889–0.986) | 6301 (6272–6393) |
| `filtered` | persia | 0.207 (0.196–0.210) | 0.493 (0.469–0.509) | 4358 (4260–4583) |
| `filtered` | tantivy | 0.121 (0.119–0.122) | 0.406 (0.404–0.415) | 6987 (6931–7073) |
| `sorted` | persia | 0.170 (0.164–0.172) | 0.615 (0.566–0.654) | 5388 (5349–5647) |
| `sorted` | tantivy | 0.094 (0.093–0.095) | 0.290 (0.276–0.333) | 9384 (9372–9444) |
| `facet` | persia | 0.253 (0.235–0.254) | 0.993 (0.944–1.087) | 3554 (3477–3746) |
| `facet` | tantivy | 0.137 (0.136–0.139) | 0.410 (0.371–0.421) | 6501 (6381–6526) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.055 (0.054–0.067) | 53673 (53147–54423) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.634 (1.609–1.644) | 7.735 (7.735–7.755) | 368 (367–374) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.068 (0.059–0.074) | 69243 (68344–70841) |
| `typo/relaxed` | persia | 0.104 (0.102–0.107) | 0.227 (0.215–0.231) | 9394 (9267–9631) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.050–0.052) | 0.156 (0.150–0.161) | 15878 (15748–16061) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.369 (2.325–2.371) | 9.727 (9.567–9.767) | 302 (301–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.133 (0.127–0.134) | 21822 (21748–22162) |
| `overconstrained/relaxed` | persia | 0.211 (0.200–0.217) | 0.604 (0.586–0.627) | 4223 (4172–4446) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1340-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.898 (0.879–0.932) | 5.883 (5.535–6.187) | 783 (759–795) |
| `term` | tantivy | 0.690 (0.609–0.866) | 7.191 (6.923–7.607) | 752 (745–766) |
| `and` | persia | 0.192 (0.177–0.203) | 1.508 (1.492–1.731) | 2822 (2664–2848) |
| `and` | tantivy | 0.094 (0.085–0.103) | 0.717 (0.641–0.747) | 7367 (7053–8248) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.183 (0.177–0.186) | 0.535 (0.487–0.642) | 4759 (4723–4817) |
| `phrase` | persia | 0.366 (0.346–0.378) | 2.069 (1.890–2.183) | 1919 (1858–1980) |
| `phrase` | tantivy | 0.116 (0.113–0.122) | 1.894 (1.867–2.000) | 3295 (3276–3344) |
| `filtered` | persia | 0.216 (0.201–0.220) | 0.507 (0.478–0.513) | 4130 (4091–4445) |
| `filtered` | tantivy | 0.123 (0.117–0.126) | 0.414 (0.404–0.416) | 6748 (6724–6914) |
| `sorted` | persia | 0.178 (0.168–0.211) | 0.765 (0.688–0.902) | 5082 (4262–5450) |
| `sorted` | tantivy | 0.094 (0.092–0.096) | 0.381 (0.373–0.387) | 8930 (8863–8969) |
| `facet` | persia | 0.257 (0.240–0.267) | 0.928 (0.909–0.974) | 3454 (3383–3609) |
| `facet` | tantivy | 0.137 (0.135–0.140) | 0.381 (0.366–0.417) | 6435 (6343–6605) |
| `typo/exact` | persia | 0.023 (0.022–0.023) | 0.113 (0.111–0.118) | 37513 (37080–38031) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.637 (1.612–1.642) | 7.651 (7.531–7.715) | 370 (366–374) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.064 (0.059–0.072) | 69622 (68967–70827) |
| `typo/relaxed` | persia | 0.104 (0.098–0.118) | 0.219 (0.198–0.241) | 9524 (8594–10062) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.062 (0.061–0.063) | 0.222 (0.216–0.239) | 13320 (13055–13709) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.351 (2.335–2.363) | 9.711 (9.559–9.839) | 304 (301–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.133 (0.128–0.137) | 21876 (21814–22286) |
| `overconstrained/relaxed` | persia | 0.201 (0.192–0.228) | 0.612 (0.531–0.641) | 4358 (3996–4631) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1340-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17276 (6418–17365) | 60076 (58157–61241) |
| commit p99 ms | 337.66 (332.03–1144.83) | 216.96 (201.60–253.82) |
| index bytes | 84250720 (84250720–95376312) | 75486304 (75481046–75490344) |
| cold open ms | 27.24 (26.51–41.20) | 12.95 (12.67–13.23) |
| first query after cold open ms | 31.90 (31.18–32.29) | 19.73 (19.20–20.08) |
| peak RSS during load kB | 405752 (400560–416504) | 298524 (278364–330768) |
| peak RSS during queries kB | 107644 (69452–160220) | 322596 (263932–353696) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1340-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1340-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.340–0.400) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.12,
    1.28,
    1.37
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      69.5
    ],
    [
      "k10temp/Tctl",
      76.0
    ]
  ],
  "uptime": "10:40:03 up 20:27,  1 user,  load average: 1.12, 1.28, 1.37",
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

