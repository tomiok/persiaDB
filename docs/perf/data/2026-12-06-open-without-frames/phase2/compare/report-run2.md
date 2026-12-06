# Comparison run `2026-12-06T1946-200k-f3b3e04d9b84`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T1946-200k-f3b3e04d9b84 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1510 (range 0.1400–0.1650, n=5) ms / tantivy 0.1250 (range 0.1200–0.1270, n=5) ms = 1.208x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `and`: persia 0.5180 (range 0.5030–0.5700, n=5) ms / tantivy 0.2320 (range 0.2260–0.2400, n=5) ms = 2.233x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `phrase`: persia 2.0850 (range 2.0320–2.1050, n=5) ms / tantivy 0.8800 (range 0.8780–0.8950, n=5) ms = 2.369x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.7320 (range 0.7220–0.7710, n=5) ms / tantivy 0.3990 (range 0.3950–0.4070, n=5) ms = 1.835x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.9620 (range 0.9010–0.9700, n=5) ms / tantivy 0.2940 (range 0.2850–0.3500, n=5) ms = 3.272x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.7040 (range 1.5410–1.7210, n=5) ms / tantivy 0.3960 (range 0.3620–0.4780, n=5) ms = 4.303x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 50272.4002 (range 45973.7292–52253.7444, n=5) docs/s / persia 17231.0681 (range 5424.6544–17333.7605, n=5) docs/s = 2.918x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3750 (range 0.3600–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: INELIGIBLE (no verdict):
  - governor ["schedutil"], not performance (recorded as found)
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T1946-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.072 (0.070–0.073) | 0.151 (0.140–0.165) | 13038 (12683–13461) |
| `term` | tantivy | 0.085 (0.085–0.086) | 0.125 (0.120–0.127) | 11885 (11816–12046) |
| `and` | persia | 0.081 (0.080–0.081) | 0.518 (0.503–0.570) | 8613 (8341–8688) |
| `and` | tantivy | 0.077 (0.077–0.079) | 0.232 (0.226–0.240) | 11456 (11372–11617) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.168–0.176) | 0.434 (0.431–0.489) | 5121 (5082–5144) |
| `phrase` | persia | 0.127 (0.124–0.128) | 2.085 (2.032–2.105) | 3233 (3217–3380) |
| `phrase` | tantivy | 0.095 (0.092–0.097) | 0.880 (0.878–0.895) | 6520 (6449–6535) |
| `filtered` | persia | 0.327 (0.309–0.328) | 0.732 (0.722–0.771) | 2808 (2772–2976) |
| `filtered` | tantivy | 0.119 (0.117–0.121) | 0.399 (0.395–0.407) | 7148 (7098–7196) |
| `sorted` | persia | 0.184 (0.177–0.185) | 0.962 (0.901–0.970) | 4073 (4016–4266) |
| `sorted` | tantivy | 0.092 (0.089–0.092) | 0.294 (0.285–0.350) | 9537 (9495–9592) |
| `facet` | persia | 0.303 (0.268–0.321) | 1.704 (1.541–1.721) | 2543 (2385–2816) |
| `facet` | tantivy | 0.135 (0.133–0.137) | 0.396 (0.362–0.478) | 6670 (6293–6711) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.056 (0.056–0.061) | 54643 (52356–55453) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.592 (1.577–1.596) | 7.511 (7.479–7.631) | 379 (376–381) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.067 (0.058–0.072) | 70783 (69595–71605) |
| `typo/relaxed` | persia | 0.122 (0.115–0.123) | 0.329 (0.320–0.336) | 8375 (8132–8646) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.050) | 0.207 (0.194–0.211) | 15925 (15518–16050) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.293 (2.287–2.315) | 9.447 (9.407–9.567) | 312 (308–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.127 (0.121–0.136) | 22330 (21964–22527) |
| `overconstrained/relaxed` | persia | 0.276 (0.255–0.278) | 0.963 (0.935–0.989) | 3121 (3054–3342) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T1946-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.958 (0.952–1.040) | 6.263 (6.095–6.407) | 743 (730–767) |
| `term` | tantivy | 0.682 (0.598–0.784) | 7.363 (6.551–7.531) | 738 (715–762) |
| `and` | persia | 0.254 (0.223–0.260) | 1.690 (1.496–2.289) | 2473 (2466–2583) |
| `and` | tantivy | 0.146 (0.115–0.184) | 0.808 (0.745–0.864) | 5215 (4588–5710) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.209 (0.180–0.216) | 0.623 (0.608–0.709) | 4088 (3958–4811) |
| `phrase` | persia | 0.493 (0.471–0.508) | 2.607 (2.343–2.813) | 1420 (1399–1516) |
| `phrase` | tantivy | 0.125 (0.112–0.131) | 1.879 (1.837–2.231) | 3232 (3098–3361) |
| `filtered` | persia | 0.362 (0.352–0.409) | 0.867 (0.844–0.877) | 2477 (2263–2632) |
| `filtered` | tantivy | 0.120 (0.118–0.122) | 0.407 (0.400–0.413) | 6925 (6853–6995) |
| `sorted` | persia | 0.259 (0.248–0.272) | 1.303 (1.167–1.338) | 3312 (3250–3518) |
| `sorted` | tantivy | 0.092 (0.090–0.092) | 0.380 (0.375–0.388) | 9036 (8892–9103) |
| `facet` | persia | 0.326 (0.322–0.385) | 1.727 (1.594–1.750) | 2291 (2191–2492) |
| `facet` | tantivy | 0.134 (0.133–0.137) | 0.362 (0.360–0.413) | 6606 (6453–6721) |
| `typo/exact` | persia | 0.022 (0.022–0.023) | 0.107 (0.061–0.110) | 39102 (38395–39776) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.592 (1.588–1.610) | 7.503 (7.451–7.527) | 378 (373–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.066 (0.057–0.107) | 69937 (67821–71489) |
| `typo/relaxed` | persia | 0.125 (0.118–0.135) | 0.326 (0.315–0.346) | 8152 (7743–8659) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.059–0.061) | 0.238 (0.205–0.260) | 13153 (12881–13504) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.293 (2.285–2.311) | 9.495 (9.431–9.591) | 311 (308–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.129 (0.122–0.139) | 22162 (21787–22401) |
| `overconstrained/relaxed` | persia | 0.292 (0.272–0.316) | 1.035 (0.976–1.041) | 2990 (2839–3131) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T1946-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17231 (5425–17334) | 50272 (45974–52254) |
| commit p99 ms | 353.28 (334.85–1394.69) | 319.23 (300.80–910.34) |
| index bytes | 84250720 (84250720–95376312) | 75482780 (75476971–75487857) |
| cold open ms | 27.51 (27.10–130.51) | 13.29 (13.07–13.58) |
| first query after cold open ms | 44.57 (40.41–47.67) | 20.05 (19.12–20.10) |
| peak RSS during load kB | 405652 (402192–407940) | 314836 (287168–333360) |
| peak RSS during queries kB | 107572 (85968–166516) | 325444 (283748–364704) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T1946-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T1946-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.375 (0.360–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "f3b3e04d9b84c14be14ea813c1976efc43f6cf42",
  "dirty_paths": [],
  "load": [
    1.65,
    1.38,
    1.53
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      68.0
    ],
    [
      "k10temp/Tctl",
      69.125
    ]
  ],
  "uptime": "16:46:11 up  2:33,  1 user,  load average: 1.65, 1.38, 1.53",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git f3b3e04d9b84c14be14ea813c1976efc43f6cf42 (path dependency, this checkout)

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

