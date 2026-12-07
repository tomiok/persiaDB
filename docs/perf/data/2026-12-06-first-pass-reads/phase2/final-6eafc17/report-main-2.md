# Comparison run `2026-12-07T1859-200k-19ed142f99c2`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1859-200k-19ed142f99c2 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1150 (range 0.1110–0.1240, n=5) ms / tantivy 0.1230 (range 0.1200–0.1290, n=5) ms = 0.935x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3220 (range 0.3060–0.3390, n=5) ms / tantivy 0.2350 (range 0.2260–0.2500, n=5) ms = 1.370x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1870 (range 1.1420–1.3570, n=5) ms / tantivy 0.8620 (range 0.8590–0.8820, n=5) ms = 1.377x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4980 (range 0.4700–0.5190, n=5) ms / tantivy 0.4040 (range 0.3970–0.4130, n=5) ms = 1.233x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6000 (range 0.5920–0.6290, n=5) ms / tantivy 0.2800 (range 0.2690–0.2940, n=5) ms = 2.143x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9680 (range 0.9240–1.0890, n=5) ms / tantivy 0.3970 (range 0.3630–0.4080, n=5) ms = 2.438x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 56302.5956 (range 53455.6643–60532.1063, n=5) docs/s / persia 17447.0450 (range 6046.0276–17530.0206, n=5) docs/s = 3.227x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3650, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1859-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.067–0.068) | 0.115 (0.111–0.124) | 14996 (14860–15206) |
| `term` | tantivy | 0.085 (0.083–0.086) | 0.123 (0.120–0.129) | 11923 (11712–12023) |
| `and` | persia | 0.080 (0.080–0.082) | 0.322 (0.306–0.339) | 10103 (10017–10336) |
| `and` | tantivy | 0.079 (0.078–0.080) | 0.235 (0.226–0.250) | 11370 (11267–11541) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.172 (0.169–0.174) | 0.455 (0.444–0.479) | 5115 (5060–5134) |
| `phrase` | persia | 0.120 (0.118–0.121) | 1.187 (1.142–1.357) | 4622 (4549–4806) |
| `phrase` | tantivy | 0.095 (0.090–0.099) | 0.862 (0.859–0.882) | 6578 (6461–6609) |
| `filtered` | persia | 0.210 (0.196–0.225) | 0.498 (0.470–0.519) | 4285 (4037–4597) |
| `filtered` | tantivy | 0.120 (0.119–0.121) | 0.404 (0.397–0.413) | 7067 (6993–7122) |
| `sorted` | persia | 0.176 (0.167–0.179) | 0.600 (0.592–0.629) | 5196 (5084–5505) |
| `sorted` | tantivy | 0.092 (0.090–0.093) | 0.280 (0.269–0.294) | 9567 (9512–9694) |
| `facet` | persia | 0.252 (0.235–0.259) | 0.968 (0.924–1.089) | 3552 (3419–3771) |
| `facet` | tantivy | 0.135 (0.134–0.135) | 0.397 (0.363–0.408) | 6623 (6600–6690) |
| `typo/exact` | persia | 0.016 (0.015–0.016) | 0.058 (0.055–0.061) | 55444 (54519–56238) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.595 (1.579–1.628) | 7.571 (7.503–7.767) | 377 (370–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.065–0.069) | 70559 (70259–71614) |
| `typo/relaxed` | persia | 0.103 (0.102–0.104) | 0.228 (0.211–0.231) | 9626 (9431–9714) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.048–0.049) | 0.153 (0.133–0.155) | 16582 (16521–16808) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.313 (2.289–2.353) | 9.535 (9.447–9.671) | 309 (303–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.128 (0.117–0.131) | 22268 (21997–22433) |
| `overconstrained/relaxed` | persia | 0.204 (0.194–0.213) | 0.579 (0.560–0.622) | 4417 (4206–4593) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1859-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.610 (0.568–0.699) | 2.455 (2.034–2.739) | 1410 (1273–1551) |
| `term` | tantivy | 0.720 (0.696–0.810) | 7.043 (6.803–7.403) | 758 (735–768) |
| `and` | persia | 0.282 (0.265–0.316) | 1.338 (1.199–1.505) | 2728 (2483–2880) |
| `and` | tantivy | 0.090 (0.085–0.097) | 0.668 (0.525–0.939) | 7570 (7029–8460) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.178–0.183) | 0.561 (0.484–0.632) | 4809 (4650–4835) |
| `phrase` | persia | 0.337 (0.334–0.381) | 1.788 (1.742–1.988) | 2135 (2042–2259) |
| `phrase` | tantivy | 0.115 (0.111–0.119) | 1.904 (1.845–2.037) | 3328 (3299–3384) |
| `filtered` | persia | 0.222 (0.220–0.252) | 0.600 (0.554–0.649) | 3849 (3384–3881) |
| `filtered` | tantivy | 0.124 (0.119–0.126) | 0.411 (0.405–0.417) | 6796 (6716–6936) |
| `sorted` | persia | 0.187 (0.186–0.193) | 0.769 (0.752–0.807) | 4614 (4537–4768) |
| `sorted` | tantivy | 0.092 (0.091–0.094) | 0.374 (0.369–0.391) | 9094 (8965–9125) |
| `facet` | persia | 0.261 (0.257–0.265) | 1.107 (1.073–1.116) | 3313 (3256–3334) |
| `facet` | tantivy | 0.136 (0.134–0.137) | 0.374 (0.358–0.375) | 6616 (6541–6679) |
| `typo/exact` | persia | 0.022 (0.022–0.023) | 0.110 (0.109–0.114) | 38225 (37710–38508) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.609 (1.590–1.633) | 7.555 (7.467–7.667) | 375 (369–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.064 (0.060–0.065) | 70467 (69625–71781) |
| `typo/relaxed` | persia | 0.103 (0.099–0.112) | 0.226 (0.198–0.235) | 9637 (9127–9764) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.062) | 0.327 (0.302–0.365) | 12834 (12643–13048) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.321 (2.297–2.351) | 9.535 (9.511–9.759) | 308 (303–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.129 (0.116–0.130) | 22180 (21882–22372) |
| `overconstrained/relaxed` | persia | 0.204 (0.197–0.206) | 0.592 (0.578–0.729) | 4379 (4291–4400) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1859-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17447 (6046–17530) | 56303 (53456–60532) |
| commit p99 ms | 335.87 (332.03–1297.41) | 269.06 (238.21–309.76) |
| index bytes | 84250720 (84250720–95376312) | 75484841 (75481160–75490155) |
| cold open ms | 20.83 (20.00–21.79) | 12.99 (12.89–13.15) |
| first query after cold open ms | 25.22 (24.02–26.01) | 19.93 (19.68–20.31) |
| peak RSS during load kB | 406304 (405272–411324) | 312916 (295432–323204) |
| peak RSS during queries kB | 150484 (69668–199584) | 318344 (251036–332076) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1859-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7970) |

## Typo and over-constrained rows

Run `2026-12-07T1859-200k-19ed142f99c2`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.345–0.365) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    0.96,
    1.22,
    1.31
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.0
    ],
    [
      "k10temp/Tctl",
      75.625
    ]
  ],
  "uptime": "15:59:58 up 1 day,  1:47,  1 user,  load average: 0.96, 1.22, 1.31",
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

