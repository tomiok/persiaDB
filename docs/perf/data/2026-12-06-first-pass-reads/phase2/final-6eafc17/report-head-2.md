# Comparison run `2026-12-07T1907-200k-6eafc174482e`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1907-200k-6eafc174482e (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1140 (range 0.1080–0.1270, n=5) ms / tantivy 0.1250 (range 0.1220–0.1300, n=5) ms = 0.912x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3170 (range 0.3100–0.3500, n=5) ms / tantivy 0.2300 (range 0.2290–0.2440, n=5) ms = 1.378x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1980 (range 1.1400–1.3530, n=5) ms / tantivy 0.8830 (range 0.8720–0.8890, n=5) ms = 1.357x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4980 (range 0.4690–0.5180, n=5) ms / tantivy 0.4040 (range 0.4010–0.4100, n=5) ms = 1.233x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6060 (range 0.5670–0.7170, n=5) ms / tantivy 0.2810 (range 0.2740–0.2930, n=5) ms = 2.157x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9410 (range 0.9120–0.9860, n=5) ms / tantivy 0.4100 (range 0.4080–0.4200, n=5) ms = 2.295x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 60618.3966 (range 58543.8774–60883.8671, n=5) docs/s / persia 17922.5675 (range 6978.8076–18033.2097, n=5) docs/s = 3.382x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3600–0.3900, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1907-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.065–0.071) | 0.114 (0.108–0.127) | 15060 (14266–15628) |
| `term` | tantivy | 0.086 (0.084–0.086) | 0.125 (0.122–0.130) | 11816 (11715–11969) |
| `and` | persia | 0.080 (0.080–0.082) | 0.317 (0.310–0.350) | 10153 (9918–10213) |
| `and` | tantivy | 0.080 (0.077–0.081) | 0.230 (0.229–0.244) | 11326 (11234–11542) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.172 (0.170–0.173) | 0.479 (0.446–0.487) | 5131 (5101–5183) |
| `phrase` | persia | 0.121 (0.119–0.123) | 1.198 (1.140–1.353) | 4637 (4552–4743) |
| `phrase` | tantivy | 0.096 (0.095–0.099) | 0.883 (0.872–0.889) | 6465 (6397–6513) |
| `filtered` | persia | 0.208 (0.197–0.218) | 0.498 (0.469–0.518) | 4341 (4181–4570) |
| `filtered` | tantivy | 0.121 (0.118–0.121) | 0.404 (0.401–0.410) | 7083 (7037–7155) |
| `sorted` | persia | 0.180 (0.172–0.186) | 0.606 (0.567–0.717) | 5096 (4930–5397) |
| `sorted` | tantivy | 0.092 (0.091–0.093) | 0.281 (0.274–0.293) | 9528 (9446–9651) |
| `facet` | persia | 0.250 (0.234–0.258) | 0.941 (0.912–0.986) | 3560 (3496–3813) |
| `facet` | tantivy | 0.135 (0.133–0.137) | 0.410 (0.408–0.420) | 6546 (6475–6600) |
| `typo/exact` | persia | 0.015 (0.015–0.016) | 0.059 (0.054–0.060) | 55941 (54183–56280) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.604 (1.580–1.625) | 7.619 (7.491–7.735) | 374 (371–381) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.059–0.072) | 70490 (69160–72428) |
| `typo/relaxed` | persia | 0.103 (0.098–0.105) | 0.211 (0.209–0.227) | 9620 (9446–9906) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.048–0.049) | 0.152 (0.145–0.153) | 16612 (16402–16753) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.327 (2.291–2.351) | 9.567 (9.415–9.663) | 307 (304–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.128 (0.120–0.132) | 22003 (21613–22385) |
| `overconstrained/relaxed` | persia | 0.205 (0.200–0.209) | 0.580 (0.576–0.620) | 4389 (4287–4517) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1907-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.615 (0.592–0.633) | 2.149 (2.055–2.373) | 1514 (1406–1521) |
| `term` | tantivy | 0.685 (0.539–0.811) | 7.107 (6.915–7.455) | 757 (742–789) |
| `and` | persia | 0.288 (0.272–0.307) | 1.358 (1.273–1.421) | 2727 (2606–2888) |
| `and` | tantivy | 0.093 (0.087–0.100) | 0.697 (0.503–0.837) | 7717 (7285–8028) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.178 (0.177–0.184) | 0.518 (0.479–0.639) | 4845 (4739–4947) |
| `phrase` | persia | 0.347 (0.329–0.364) | 1.883 (1.753–1.915) | 2168 (2040–2269) |
| `phrase` | tantivy | 0.115 (0.113–0.116) | 1.953 (1.868–2.131) | 3334 (3296–3344) |
| `filtered` | persia | 0.223 (0.219–0.243) | 0.550 (0.533–0.654) | 3862 (3540–3940) |
| `filtered` | tantivy | 0.119 (0.119–0.124) | 0.414 (0.407–0.423) | 6886 (6734–7006) |
| `sorted` | persia | 0.190 (0.187–0.193) | 0.769 (0.743–0.802) | 4581 (4342–4738) |
| `sorted` | tantivy | 0.092 (0.092–0.095) | 0.377 (0.370–0.387) | 9006 (8886–9102) |
| `facet` | persia | 0.264 (0.261–0.267) | 1.110 (1.086–1.259) | 3286 (3112–3306) |
| `facet` | tantivy | 0.135 (0.132–0.138) | 0.376 (0.362–0.412) | 6551 (6350–6616) |
| `typo/exact` | persia | 0.022 (0.021–0.022) | 0.112 (0.110–0.118) | 37857 (37721–38155) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.612 (1.590–1.629) | 7.595 (7.463–7.707) | 372 (369–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.061 (0.059–0.068) | 70619 (69374–71537) |
| `typo/relaxed` | persia | 0.109 (0.102–0.115) | 0.210 (0.200–0.217) | 9106 (8782–9744) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.061–0.062) | 0.332 (0.300–0.357) | 12787 (12637–12922) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.327 (2.291–2.345) | 9.591 (9.455–9.655) | 306 (304–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.131 (0.121–0.137) | 22157 (21562–22263) |
| `overconstrained/relaxed` | persia | 0.203 (0.195–0.213) | 0.586 (0.554–0.709) | 4404 (4033–4459) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1907-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17923 (6979–18033) | 60618 (58544–60884) |
| commit p99 ms | 336.89 (324.86–1085.44) | 223.23 (206.85–248.06) |
| index bytes | 84250720 (84250720–87971864) | 75486442 (75482403–75489807) |
| cold open ms | 20.18 (19.58–21.28) | 12.98 (12.70–13.12) |
| first query after cold open ms | 24.92 (24.04–26.55) | 19.83 (19.18–19.92) |
| peak RSS during load kB | 405308 (402188–413240) | 313892 (308528–316684) |
| peak RSS during queries kB | 151824 (69436–152960) | 335980 (294268–340596) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1907-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1907-200k-6eafc174482e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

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
    1.18,
    1.22,
    1.28
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.75
    ],
    [
      "k10temp/Tctl",
      76.625
    ]
  ],
  "uptime": "16:07:10 up 1 day,  1:54,  1 user,  load average: 1.18, 1.22, 1.28",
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

