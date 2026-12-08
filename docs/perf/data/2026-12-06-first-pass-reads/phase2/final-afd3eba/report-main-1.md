# Comparison run `2026-12-07T2111-200k-7c24d4852e73`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2111-200k-7c24d4852e73 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1210 (range 0.1120–0.1280, n=5) ms / tantivy 0.1240 (range 0.1200–0.1320, n=5) ms = 0.976x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3410 (range 0.3190–0.3610, n=5) ms / tantivy 0.2390 (range 0.2220–0.2440, n=5) ms = 1.427x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3170 (range 1.1580–1.3640, n=5) ms / tantivy 0.8790 (range 0.8670–0.8920, n=5) ms = 1.498x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5060 (range 0.4840–0.5270, n=5) ms / tantivy 0.4060 (range 0.4010–0.4080, n=5) ms = 1.246x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6690 (range 0.5820–0.7570, n=5) ms / tantivy 0.2820 (range 0.2770–0.3800, n=5) ms = 2.372x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0010 (range 0.9230–1.0790, n=5) ms / tantivy 0.3970 (range 0.3870–0.4170, n=5) ms = 2.521x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 56457.5524 (range 55160.0151–57146.4930, n=5) docs/s / persia 17153.0502 (range 16998.4434–17425.9518, n=5) docs/s = 3.291x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3800 (range 0.3700–0.3950, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2111-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.066–0.071) | 0.121 (0.112–0.128) | 15017 (14100–15146) |
| `term` | tantivy | 0.085 (0.083–0.086) | 0.124 (0.120–0.132) | 11822 (11672–12088) |
| `and` | persia | 0.082 (0.080–0.087) | 0.341 (0.319–0.361) | 10153 (9396–10180) |
| `and` | tantivy | 0.081 (0.079–0.083) | 0.239 (0.222–0.244) | 11294 (11104–11472) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.175–0.178) | 0.499 (0.449–0.522) | 5036 (5016–5124) |
| `phrase` | persia | 0.121 (0.119–0.125) | 1.317 (1.158–1.364) | 4609 (4477–4627) |
| `phrase` | tantivy | 0.097 (0.094–0.098) | 0.879 (0.867–0.892) | 6461 (6402–6599) |
| `filtered` | persia | 0.213 (0.204–0.216) | 0.506 (0.484–0.527) | 4246 (4161–4411) |
| `filtered` | tantivy | 0.121 (0.119–0.122) | 0.406 (0.401–0.408) | 7015 (6960–7122) |
| `sorted` | persia | 0.179 (0.177–0.182) | 0.669 (0.582–0.757) | 5121 (4996–5181) |
| `sorted` | tantivy | 0.092 (0.091–0.094) | 0.282 (0.277–0.380) | 9463 (9422–9722) |
| `facet` | persia | 0.253 (0.250–0.254) | 1.001 (0.923–1.079) | 3532 (3507–3557) |
| `facet` | tantivy | 0.137 (0.134–0.138) | 0.397 (0.387–0.417) | 6508 (6459–6707) |
| `typo/exact` | persia | 0.016 (0.015–0.016) | 0.066 (0.054–0.100) | 54234 (52945–54645) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.618 (1.601–1.631) | 7.643 (7.611–7.747) | 372 (369–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.063 (0.059–0.070) | 69695 (68770–70074) |
| `typo/relaxed` | persia | 0.106 (0.104–0.107) | 0.218 (0.210–0.229) | 9288 (9089–9536) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.051) | 0.152 (0.145–0.157) | 16309 (16061–16486) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.337 (2.311–2.359) | 9.527 (9.487–9.663) | 306 (302–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.125 (0.122–0.138) | 21883 (21618–22339) |
| `overconstrained/relaxed` | persia | 0.210 (0.207–0.215) | 0.595 (0.583–0.610) | 4300 (4214–4322) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2111-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.593 (0.570–0.608) | 2.253 (2.197–2.305) | 1488 (1472–1541) |
| `term` | tantivy | 0.634 (0.621–0.793) | 7.327 (6.975–7.483) | 765 (740–767) |
| `and` | persia | 0.272 (0.268–0.296) | 1.303 (1.245–1.353) | 2816 (2660–2853) |
| `and` | tantivy | 0.090 (0.087–0.097) | 0.685 (0.598–0.810) | 7420 (6940–8148) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.185 (0.184–0.187) | 0.526 (0.444–0.575) | 4727 (4619–4885) |
| `phrase` | persia | 0.337 (0.332–0.351) | 1.770 (1.667–1.834) | 2185 (2148–2254) |
| `phrase` | tantivy | 0.118 (0.114–0.126) | 2.073 (1.982–2.303) | 3252 (3145–3342) |
| `filtered` | persia | 0.218 (0.210–0.227) | 0.617 (0.574–0.707) | 3848 (3742–4033) |
| `filtered` | tantivy | 0.122 (0.121–0.124) | 0.409 (0.396–0.468) | 6840 (6678–6958) |
| `sorted` | persia | 0.185 (0.178–0.197) | 0.762 (0.741–0.794) | 4642 (4389–4744) |
| `sorted` | tantivy | 0.093 (0.092–0.094) | 0.386 (0.368–0.389) | 8956 (8883–9200) |
| `facet` | persia | 0.262 (0.255–0.276) | 1.104 (1.090–1.111) | 3297 (3090–3337) |
| `facet` | tantivy | 0.138 (0.132–0.139) | 0.413 (0.365–0.421) | 6490 (6313–6726) |
| `typo/exact` | persia | 0.022 (0.022–0.024) | 0.112 (0.110–0.116) | 38005 (36138–38576) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.630 (1.601–1.646) | 7.683 (7.519–7.827) | 370 (367–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.064 (0.058–0.078) | 69589 (69094–71955) |
| `typo/relaxed` | persia | 0.109 (0.106–0.114) | 0.216 (0.201–0.228) | 9233 (8715–9311) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.061–0.063) | 0.312 (0.297–0.351) | 12731 (12394–13212) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.349 (2.303–2.369) | 9.695 (9.471–9.847) | 304 (302–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.131 (0.122–0.138) | 21844 (21673–22541) |
| `overconstrained/relaxed` | persia | 0.211 (0.196–0.225) | 0.695 (0.568–0.737) | 4300 (4085–4506) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2111-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17153 (16998–17426) | 56458 (55160–57146) |
| commit p99 ms | 344.06 (330.75–353.02) | 275.97 (267.52–326.40) |
| index bytes | 84250720 (84250720–84250720) | 75480727 (75474451–75482134) |
| cold open ms | 20.83 (20.39–21.39) | 12.97 (12.83–13.11) |
| first query after cold open ms | 24.67 (24.43–25.37) | 19.90 (19.33–20.36) |
| peak RSS during load kB | 409176 (406392–410996) | 313736 (306452–348184) |
| peak RSS during queries kB | 94636 (69880–162012) | 304760 (292708–370544) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2111-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2111-200k-7c24d4852e73`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.380 (0.370–0.395) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 1: persia: CPU sensor at 90.2 °C (limit 90)
- repetition 1: persia: CPU sensor at 90.2 °C (limit 90)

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
  "git_sha": "7c24d4852e73ebf95ff6ac1962edfb075ca3f632",
  "dirty_paths": [],
  "load": [
    1.73,
    1.45,
    1.73
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      75.0
    ],
    [
      "k10temp/Tctl",
      81.875
    ]
  ],
  "uptime": "18:10:12 up 1 day,  3:57,  1 user,  load average: 1.73, 1.45, 1.73",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 7c24d4852e73ebf95ff6ac1962edfb075ca3f632 (path dependency, this checkout)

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

