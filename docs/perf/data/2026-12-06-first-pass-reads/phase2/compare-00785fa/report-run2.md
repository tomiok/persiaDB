# Comparison run `2026-12-07T1556-200k-00785fa5eb04`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1556-200k-00785fa5eb04 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1260 (range 0.1240–0.1390, n=5) ms / tantivy 0.1310 (range 0.1270–0.1430, n=5) ms = 0.962x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3350 (range 0.3210–0.3560, n=5) ms / tantivy 0.2530 (range 0.2460–0.2570, n=5) ms = 1.324x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3520 (range 1.2260–1.3780, n=5) ms / tantivy 0.9320 (range 0.9060–0.9750, n=5) ms = 1.451x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5370 (range 0.5130–0.5570, n=5) ms / tantivy 0.4140 (range 0.4030–0.4220, n=5) ms = 1.297x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.7230 (range 0.6900–0.7610, n=5) ms / tantivy 0.3120 (range 0.2940–0.3290, n=5) ms = 2.317x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0850 (range 0.9580–1.0960, n=5) ms / tantivy 0.3960 (range 0.3780–0.4150, n=5) ms = 2.740x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 57538.2149 (range 53271.2363–58201.5230, n=5) docs/s / persia 16783.6804 (range 3873.5942–17408.5193, n=5) docs/s = 3.428x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6520–0.6522, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3500–0.3700, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1556-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.068–0.073) | 0.126 (0.124–0.139) | 14412 (13458–14816) |
| `term` | tantivy | 0.089 (0.087–0.090) | 0.131 (0.127–0.143) | 11344 (11223–11598) |
| `and` | persia | 0.083 (0.081–0.087) | 0.335 (0.321–0.356) | 9991 (9545–10197) |
| `and` | tantivy | 0.081 (0.080–0.084) | 0.253 (0.246–0.257) | 11121 (10820–11164) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.179 (0.176–0.185) | 0.488 (0.468–0.520) | 4931 (4833–5005) |
| `phrase` | persia | 0.121 (0.119–0.132) | 1.352 (1.226–1.378) | 4472 (4183–4568) |
| `phrase` | tantivy | 0.100 (0.099–0.101) | 0.932 (0.906–0.975) | 6266 (6168–6348) |
| `filtered` | persia | 0.218 (0.215–0.228) | 0.537 (0.513–0.557) | 4084 (3985–4182) |
| `filtered` | tantivy | 0.123 (0.122–0.125) | 0.414 (0.403–0.422) | 6861 (6786–6908) |
| `sorted` | persia | 0.179 (0.177–0.185) | 0.723 (0.690–0.761) | 5030 (4878–5123) |
| `sorted` | tantivy | 0.096 (0.094–0.097) | 0.312 (0.294–0.329) | 9153 (8997–9357) |
| `facet` | persia | 0.252 (0.248–0.259) | 1.085 (0.958–1.096) | 3426 (3347–3508) |
| `facet` | tantivy | 0.140 (0.138–0.144) | 0.396 (0.378–0.415) | 6441 (6234–6529) |
| `typo/exact` | persia | 0.016 (0.016–0.017) | 0.061 (0.055–0.097) | 53209 (50067–53405) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.643 (1.636–1.686) | 7.839 (7.755–7.899) | 366 (361–368) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.059–0.079) | 68345 (67736–70694) |
| `typo/relaxed` | persia | 0.103 (0.101–0.109) | 0.231 (0.225–0.275) | 9345 (8505–9442) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.050–0.053) | 0.151 (0.144–0.159) | 16327 (15621–16476) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.387 (2.353–2.413) | 9.719 (9.623–9.871) | 300 (296–303) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.038 (0.037–0.038) | 0.132 (0.124–0.143) | 21545 (20926–21789) |
| `overconstrained/relaxed` | persia | 0.202 (0.200–0.216) | 0.623 (0.605–0.797) | 4331 (4106–4435) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1556-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.642 (0.628–0.680) | 2.453 (2.337–2.501) | 1393 (1317–1407) |
| `term` | tantivy | 0.721 (0.679–0.779) | 7.195 (6.843–7.447) | 746 (732–758) |
| `and` | persia | 0.305 (0.298–0.323) | 1.378 (1.257–1.565) | 2609 (2494–2676) |
| `and` | tantivy | 0.094 (0.090–0.101) | 0.812 (0.710–0.929) | 7441 (6741–7540) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.190 (0.183–0.206) | 0.528 (0.453–0.548) | 4703 (4337–4755) |
| `phrase` | persia | 0.345 (0.338–0.401) | 1.903 (1.841–1.977) | 2090 (1977–2132) |
| `phrase` | tantivy | 0.122 (0.116–0.128) | 2.027 (1.954–2.109) | 3241 (3185–3274) |
| `filtered` | persia | 0.228 (0.213–0.242) | 0.595 (0.585–0.853) | 3725 (3581–4005) |
| `filtered` | tantivy | 0.123 (0.121–0.131) | 0.420 (0.410–0.424) | 6732 (6519–6804) |
| `sorted` | persia | 0.193 (0.183–0.200) | 0.777 (0.742–0.808) | 4427 (4255–4653) |
| `sorted` | tantivy | 0.095 (0.093–0.101) | 0.390 (0.382–0.396) | 8719 (8362–8870) |
| `facet` | persia | 0.263 (0.256–0.273) | 1.140 (1.078–1.194) | 3216 (3154–3220) |
| `facet` | tantivy | 0.145 (0.137–0.151) | 0.380 (0.369–0.430) | 6311 (5904–6553) |
| `typo/exact` | persia | 0.025 (0.023–0.032) | 0.125 (0.109–0.140) | 35712 (26713–36641) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.645 (1.643–1.680) | 7.747 (7.635–7.791) | 366 (359–370) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.016) | 0.065 (0.064–0.094) | 68884 (56265–70200) |
| `typo/relaxed` | persia | 0.109 (0.104–0.113) | 0.236 (0.227–0.272) | 8989 (8280–9332) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.066 (0.065–0.079) | 0.347 (0.321–0.362) | 12029 (10679–12638) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.357 (2.349–2.379) | 9.735 (9.639–9.831) | 303 (297–304) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.039 (0.037–0.042) | 0.142 (0.130–0.156) | 21151 (19252–21767) |
| `overconstrained/relaxed` | persia | 0.203 (0.195–0.204) | 0.683 (0.550–0.854) | 4416 (4168–4510) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1556-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16784 (3874–17409) | 57538 (53271–58202) |
| commit p99 ms | 398.08 (338.94–1967.10) | 243.46 (228.86–312.57) |
| index bytes | 84250720 (84250720–95376312) | 75482244 (75472406–75484849) |
| cold open ms | 21.77 (20.93–29.09) | 13.00 (12.82–13.24) |
| first query after cold open ms | 25.83 (25.26–27.55) | 20.15 (19.85–20.25) |
| peak RSS during load kB | 406240 (403224–411256) | 304048 (299880–313016) |
| peak RSS during queries kB | 124276 (110620–175568) | 309060 (290452–328760) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1556-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6096–0.6098) |
| tantivy or.ndcg10 | 0.6521 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1556-200k-00785fa5eb04`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.012–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.350–0.370) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 0: tantivy: other processes used 0.64 cores on average (limit 0.5)
- repetition 1: tantivy: other processes used 0.59 cores on average (limit 0.5)
- repetition 2: persia: other processes used 0.51 cores on average (limit 0.5)
- repetition 3: tantivy: other processes used 0.53 cores on average (limit 0.5)
- repetition 3: tantivy: other processes used 0.80 cores on average (limit 0.5)
- repetition 4: persia: other processes used 1.07 cores on average (limit 0.5)
- repetition 5: tantivy: other processes used 0.97 cores on average (limit 0.5)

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
  "git_sha": "00785fa5eb040f05bbd14f03d09b042a65cb472e",
  "dirty_paths": [],
  "load": [
    1.91,
    1.6,
    1.7
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.5
    ],
    [
      "k10temp/Tctl",
      81.375
    ]
  ],
  "uptime": "12:53:54 up 22:41,  1 user,  load average: 1.91, 1.60, 1.70",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 00785fa5eb040f05bbd14f03d09b042a65cb472e (path dependency, this checkout)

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

