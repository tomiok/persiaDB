# Comparison run `2026-12-06T0142-200k-8ae11eefa425`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T0142-200k-8ae11eefa425 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1160 (range 0.1140–0.1340, n=5) ms / tantivy 0.1280 (range 0.1260–0.1310, n=5) ms = 0.906x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3360 (range 0.3140–0.3480, n=5) ms / tantivy 0.2420 (range 0.2330–0.2550, n=5) ms = 1.388x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2090 (range 1.1280–1.3580, n=5) ms / tantivy 0.9010 (range 0.8760–0.9190, n=5) ms = 1.342x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5450 (range 0.5400–0.5690, n=5) ms / tantivy 0.4140 (range 0.4090–0.4150, n=5) ms = 1.316x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6120 (range 0.5320–0.7250, n=5) ms / tantivy 0.2990 (range 0.2910–0.3110, n=5) ms = 2.047x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0060 (range 0.9820–1.0660, n=5) ms / tantivy 0.4190 (range 0.3770–0.4300, n=5) ms = 2.401x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 54246.4400 (range 52079.1704–58708.8386, n=5) docs/s / persia 16489.8236 (range 7522.2342–16658.5314, n=5) docs/s = 3.290x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3400–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T0142-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.067–0.091) | 0.116 (0.114–0.134) | 15065 (11292–15112) |
| `term` | tantivy | 0.087 (0.087–0.090) | 0.128 (0.126–0.131) | 11540 (11373–11651) |
| `and` | persia | 0.081 (0.079–0.108) | 0.336 (0.314–0.348) | 10150 (8414–10202) |
| `and` | tantivy | 0.081 (0.079–0.084) | 0.242 (0.233–0.255) | 11093 (10893–11233) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.176–0.181) | 0.483 (0.458–0.512) | 4993 (4924–5026) |
| `phrase` | persia | 0.122 (0.119–0.156) | 1.209 (1.128–1.358) | 4588 (4232–4702) |
| `phrase` | tantivy | 0.099 (0.099–0.100) | 0.901 (0.876–0.919) | 6354 (6337–6382) |
| `filtered` | persia | 0.215 (0.205–0.228) | 0.545 (0.540–0.569) | 4115 (3943–4322) |
| `filtered` | tantivy | 0.122 (0.120–0.123) | 0.414 (0.409–0.415) | 6957 (6914–6997) |
| `sorted` | persia | 0.184 (0.179–0.195) | 0.612 (0.532–0.725) | 5034 (4810–5125) |
| `sorted` | tantivy | 0.094 (0.094–0.096) | 0.299 (0.291–0.311) | 9246 (9155–9291) |
| `facet` | persia | 0.257 (0.250–0.275) | 1.006 (0.982–1.066) | 3477 (3294–3559) |
| `facet` | tantivy | 0.139 (0.137–0.141) | 0.419 (0.377–0.430) | 6438 (6384–6477) |
| `typo/exact` | persia | 0.015 (0.015–0.023) | 0.060 (0.054–0.091) | 55887 (38274–56114) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.633 (1.632–1.646) | 7.767 (7.715–7.875) | 368 (367–368) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.072 (0.063–0.086) | 68995 (68164–69207) |
| `typo/relaxed` | persia | 0.103 (0.101–0.145) | 0.225 (0.220–0.248) | 9633 (6935–9745) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.048–0.075) | 0.153 (0.150–0.175) | 16685 (11906–16759) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.365 (2.357–2.373) | 9.711 (9.679–9.735) | 302 (301–302) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.133 (0.129–0.136) | 21618 (21481–21732) |
| `overconstrained/relaxed` | persia | 0.205 (0.201–0.235) | 0.602 (0.584–0.640) | 4293 (3849–4384) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T0142-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.092 (0.091–0.122) | 0.205 (0.195–0.300) | 10047 (7578–10102) |
| `term` | tantivy | 0.669 (0.594–0.763) | 7.339 (6.955–7.467) | 748 (729–758) |
| `and` | persia | 0.113 (0.098–0.135) | 0.323 (0.314–0.335) | 7878 (6984–8537) |
| `and` | tantivy | 0.097 (0.088–0.105) | 0.722 (0.609–1.192) | 6982 (6574–7770) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.184 (0.179–0.186) | 0.520 (0.457–0.650) | 4800 (4597–4918) |
| `phrase` | persia | 0.150 (0.149–0.181) | 1.163 (1.149–1.191) | 4125 (3747–4153) |
| `phrase` | tantivy | 0.117 (0.113–0.123) | 1.960 (1.861–2.083) | 3313 (3194–3331) |
| `filtered` | persia | 0.222 (0.220–0.238) | 0.531 (0.512–0.550) | 4036 (3791–4065) |
| `filtered` | tantivy | 0.122 (0.121–0.126) | 0.420 (0.413–0.441) | 6757 (6700–6886) |
| `sorted` | persia | 0.185 (0.182–0.199) | 0.567 (0.551–0.713) | 5001 (4719–5029) |
| `sorted` | tantivy | 0.095 (0.092–0.098) | 0.394 (0.368–0.406) | 8754 (8691–9001) |
| `facet` | persia | 0.256 (0.250–0.264) | 0.940 (0.801–1.005) | 3471 (3309–3507) |
| `facet` | tantivy | 0.138 (0.136–0.144) | 0.401 (0.359–0.423) | 6442 (6316–6533) |
| `typo/exact` | persia | 0.021 (0.020–0.035) | 0.060 (0.059–0.084) | 41030 (25542–41602) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.643 (1.641–1.660) | 7.739 (7.691–7.775) | 366 (365–369) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.067 (0.057–0.090) | 68666 (67398–70765) |
| `typo/relaxed` | persia | 0.104 (0.099–0.137) | 0.222 (0.216–0.234) | 9516 (7443–9881) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.058 (0.057–0.089) | 0.163 (0.158–0.168) | 14616 (10521–14766) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.377 (2.351–2.387) | 9.783 (9.711–9.871) | 301 (298–303) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.135 (0.129–0.138) | 21609 (21354–21957) |
| `overconstrained/relaxed` | persia | 0.211 (0.205–0.229) | 0.602 (0.577–0.802) | 4244 (3993–4403) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T0142-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16490 (7522–16659) | 54246 (52079–58709) |
| commit p99 ms | 360.70 (350.46–1501.18) | 285.95 (249.60–294.65) |
| index bytes | 84250720 (84250720–135327176) | 75484472 (75475639–75486896) |
| cold open ms | 171.67 (171.43–243.98) | 13.02 (12.67–13.32) |
| first query after cold open ms | 48.72 (47.84–66.96) | 19.79 (19.67–20.14) |
| peak RSS during load kB | 412196 (407644–417356) | 308992 (296848–332492) |
| peak RSS during queries kB | 149976 (149852–343788) | 325716 (293960–344248) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T0142-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6095–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T0142-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.340–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "8ae11eefa42563c03d6d3ff5582e0e8382de2743",
  "dirty_paths": [],
  "load": [
    1.49,
    1.41,
    1.47
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      67.75
    ],
    [
      "k10temp/Tctl",
      84.875
    ]
  ],
  "uptime": "22:41:42 up 85 days, 10:54,  1 user,  load average: 1.49, 1.41, 1.47",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 8ae11eefa42563c03d6d3ff5582e0e8382de2743 (path dependency, this checkout)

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

