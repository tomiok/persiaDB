# Comparison run `2026-12-06T1931-200k-f3b3e04d9b84`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T1931-200k-f3b3e04d9b84 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1480 (range 0.1430–0.1590, n=5) ms / tantivy 0.1240 (range 0.1210–0.1250, n=5) ms = 1.194x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `and`: persia 0.5270 (range 0.5160–0.5620, n=5) ms / tantivy 0.2440 (range 0.2250–0.2530, n=5) ms = 2.160x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `phrase`: persia 2.0850 (range 1.9920–2.1890, n=5) ms / tantivy 0.8880 (range 0.8700–0.9070, n=5) ms = 2.348x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.7680 (range 0.7300–0.7790, n=5) ms / tantivy 0.4060 (range 0.3940–0.4080, n=5) ms = 1.892x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.9680 (range 0.9130–1.0090, n=5) ms / tantivy 0.2920 (range 0.2760–0.2980, n=5) ms = 3.315x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.6690 (range 1.6230–1.7510, n=5) ms / tantivy 0.3810 (range 0.3600–0.4120, n=5) ms = 4.381x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 51264.3249 (range 9321.1161–53882.8026, n=5) docs/s / persia 17427.5898 (range 17258.1959–17554.3050, n=5) docs/s = 2.942x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6522, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3550 (range 0.3350–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: INELIGIBLE (no verdict):
  - governor ["schedutil"], not performance (recorded as found)
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T1931-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.071 (0.070–0.072) | 0.148 (0.143–0.159) | 13242 (12981–13496) |
| `term` | tantivy | 0.085 (0.084–0.087) | 0.124 (0.121–0.125) | 11896 (11624–12022) |
| `and` | persia | 0.081 (0.079–0.082) | 0.527 (0.516–0.562) | 8464 (8310–8590) |
| `and` | tantivy | 0.079 (0.078–0.082) | 0.244 (0.225–0.253) | 11332 (11124–11455) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.173–0.176) | 0.445 (0.441–0.479) | 5067 (5008–5102) |
| `phrase` | persia | 0.126 (0.124–0.128) | 2.085 (1.992–2.189) | 3132 (3079–3323) |
| `phrase` | tantivy | 0.096 (0.093–0.097) | 0.888 (0.870–0.907) | 6485 (6359–6519) |
| `filtered` | persia | 0.324 (0.298–0.337) | 0.768 (0.730–0.779) | 2786 (2690–3010) |
| `filtered` | tantivy | 0.119 (0.117–0.121) | 0.406 (0.394–0.408) | 7112 (7037–7207) |
| `sorted` | persia | 0.192 (0.177–0.209) | 0.968 (0.913–1.009) | 3930 (3703–4283) |
| `sorted` | tantivy | 0.092 (0.090–0.095) | 0.292 (0.276–0.298) | 9557 (9337–9688) |
| `facet` | persia | 0.275 (0.264–0.310) | 1.669 (1.623–1.751) | 2531 (2388–2705) |
| `facet` | tantivy | 0.134 (0.132–0.137) | 0.381 (0.360–0.412) | 6582 (6550–6760) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.055 (0.053–0.059) | 54368 (52425–54868) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.595 (1.587–1.614) | 7.579 (7.515–7.651) | 377 (373–379) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.063 (0.058–0.071) | 70530 (68568–71699) |
| `typo/relaxed` | persia | 0.122 (0.116–0.127) | 0.335 (0.327–0.391) | 8369 (8077–8517) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.049–0.049) | 0.213 (0.203–0.217) | 15727 (15441–15782) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.309 (2.297–2.339) | 9.495 (9.487–9.623) | 309 (305–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.126 (0.123–0.127) | 22308 (21702–22499) |
| `overconstrained/relaxed` | persia | 0.275 (0.251–0.277) | 0.959 (0.931–0.986) | 3132 (3100–3384) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T1931-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.948 (0.931–1.011) | 6.367 (6.087–6.443) | 756 (724–772) |
| `term` | tantivy | 0.730 (0.668–0.764) | 7.479 (7.431–8.023) | 729 (713–748) |
| `and` | persia | 0.247 (0.225–0.253) | 1.648 (1.476–1.769) | 2492 (2453–2714) |
| `and` | tantivy | 0.139 (0.105–0.158) | 0.682 (0.608–1.053) | 5533 (4594–6877) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.209 (0.196–0.224) | 0.657 (0.605–0.742) | 4019 (3797–4373) |
| `phrase` | persia | 0.480 (0.467–0.487) | 2.609 (2.603–2.941) | 1451 (1430–1479) |
| `phrase` | tantivy | 0.119 (0.110–0.120) | 1.969 (1.830–2.011) | 3313 (3230–3333) |
| `filtered` | persia | 0.372 (0.361–0.379) | 0.878 (0.856–0.890) | 2420 (2389–2464) |
| `filtered` | tantivy | 0.119 (0.118–0.121) | 0.410 (0.401–0.413) | 6893 (6771–6961) |
| `sorted` | persia | 0.259 (0.245–0.271) | 1.301 (1.078–1.335) | 3395 (3159–3518) |
| `sorted` | tantivy | 0.093 (0.090–0.102) | 0.372 (0.365–0.413) | 9015 (7944–9198) |
| `facet` | persia | 0.322 (0.313–0.331) | 1.733 (1.381–1.753) | 2331 (2302–2624) |
| `facet` | tantivy | 0.135 (0.133–0.142) | 0.379 (0.366–0.415) | 6571 (6492–6724) |
| `typo/exact` | persia | 0.022 (0.021–0.023) | 0.109 (0.106–0.111) | 38787 (36583–38994) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.602 (1.589–1.624) | 7.519 (7.511–7.679) | 376 (370–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.059 (0.057–0.072) | 69815 (69500–72193) |
| `typo/relaxed` | persia | 0.123 (0.119–0.127) | 0.317 (0.271–0.368) | 8339 (8003–8520) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.060 (0.059–0.062) | 0.234 (0.219–0.244) | 13164 (13030–13687) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.319 (2.293–2.397) | 9.519 (9.511–9.831) | 309 (295–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.127 (0.124–0.135) | 22172 (21679–22417) |
| `overconstrained/relaxed` | persia | 0.272 (0.265–0.275) | 0.956 (0.952–1.025) | 3151 (3087–3230) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T1931-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17428 (17258–17554) | 51264 (9321–53883) |
| commit p99 ms | 329.47 (325.63–333.82) | 308.22 (289.79–6651.90) |
| index bytes | 84250720 (84250720–84250720) | 75479949 (75432756–75490656) |
| cold open ms | 27.24 (26.69–27.51) | 13.25 (13.17–13.57) |
| first query after cold open ms | 46.15 (31.03–48.94) | 19.80 (19.21–20.71) |
| peak RSS during load kB | 411168 (404888–417588) | 305244 (297260–340792) |
| peak RSS during queries kB | 123236 (69288–221688) | 326568 (298888–358572) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T1931-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6098) |
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T1931-200k-f3b3e04d9b84`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.355 (0.335–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    2.15,
    2.02,
    2.01
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      72.25
    ],
    [
      "k10temp/Tctl",
      77.25
    ]
  ],
  "uptime": "16:30:56 up  2:18,  1 user,  load average: 2.15, 2.02, 2.01",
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

