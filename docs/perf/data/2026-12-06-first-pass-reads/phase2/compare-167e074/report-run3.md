# Comparison run `2026-12-07T1333-200k-167e074e82da`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1333-200k-167e074e82da (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1140 (range 0.1050–0.1420, n=5) ms / tantivy 0.1260 (range 0.1230–0.1290, n=5) ms = 0.905x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3250 (range 0.3120–0.3580, n=5) ms / tantivy 0.2430 (range 0.2310–0.2500, n=5) ms = 1.337x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3440 (range 1.1290–1.3870, n=5) ms / tantivy 0.9060 (range 0.8850–0.9140, n=5) ms = 1.483x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5010 (range 0.4730–0.5450, n=5) ms / tantivy 0.4070 (range 0.4050–0.4170, n=5) ms = 1.231x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6680 (range 0.5950–0.7700, n=5) ms / tantivy 0.2930 (range 0.2860–0.3160, n=5) ms = 2.280x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9680 (range 0.9470–1.0970, n=5) ms / tantivy 0.4050 (range 0.3950–0.4110, n=5) ms = 2.390x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 56025.4204 (range 53789.3472–60713.4911, n=5) docs/s / persia 17194.8959 (range 4646.9512–17771.0807, n=5) docs/s = 3.258x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3500 (range 0.3400–0.4200, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1333-200k-167e074e82da`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.064–0.096) | 0.114 (0.105–0.142) | 15025 (10707–15743) |
| `term` | tantivy | 0.087 (0.085–0.088) | 0.126 (0.123–0.129) | 11574 (11469–11888) |
| `and` | persia | 0.081 (0.081–0.114) | 0.325 (0.312–0.358) | 10045 (7674–10315) |
| `and` | tantivy | 0.081 (0.080–0.082) | 0.243 (0.231–0.250) | 11193 (11113–11319) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.176–0.178) | 0.474 (0.454–0.528) | 4960 (4917–5063) |
| `phrase` | persia | 0.121 (0.119–0.174) | 1.344 (1.129–1.387) | 4573 (3752–4802) |
| `phrase` | tantivy | 0.098 (0.095–0.099) | 0.906 (0.885–0.914) | 6360 (6289–6444) |
| `filtered` | persia | 0.208 (0.205–0.246) | 0.501 (0.473–0.545) | 4331 (3717–4439) |
| `filtered` | tantivy | 0.122 (0.120–0.124) | 0.407 (0.405–0.417) | 6950 (6876–7055) |
| `sorted` | persia | 0.176 (0.166–0.226) | 0.668 (0.595–0.770) | 5223 (4149–5566) |
| `sorted` | tantivy | 0.095 (0.093–0.096) | 0.293 (0.286–0.316) | 9330 (9177–9383) |
| `facet` | persia | 0.252 (0.234–0.310) | 0.968 (0.947–1.097) | 3508 (2913–3794) |
| `facet` | tantivy | 0.138 (0.136–0.143) | 0.405 (0.395–0.411) | 6471 (6340–6590) |
| `typo/exact` | persia | 0.016 (0.016–0.025) | 0.065 (0.053–0.101) | 53130 (35133–54840) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.628 (1.610–1.635) | 7.719 (7.703–7.751) | 369 (368–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.069 (0.061–0.081) | 69004 (67975–69945) |
| `typo/relaxed` | persia | 0.105 (0.099–0.157) | 0.219 (0.213–0.278) | 9458 (6435–9883) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.082) | 0.154 (0.137–0.189) | 16253 (11010–16817) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.355 (2.319–2.369) | 9.663 (9.527–9.759) | 304 (302–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.130 (0.128–0.137) | 21693 (21371–22312) |
| `overconstrained/relaxed` | persia | 0.206 (0.194–0.250) | 0.597 (0.564–0.712) | 4349 (3555–4602) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1333-200k-167e074e82da`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.593 (0.578–0.663) | 2.303 (2.257–3.749) | 1487 (1141–1510) |
| `term` | tantivy | 0.690 (0.594–0.753) | 7.279 (7.103–7.567) | 762 (739–768) |
| `and` | persia | 0.275 (0.266–0.281) | 1.292 (1.187–1.382) | 2822 (2734–2869) |
| `and` | tantivy | 0.091 (0.084–0.099) | 0.774 (0.555–0.861) | 7604 (7410–7740) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.184 (0.178–0.186) | 0.533 (0.459–0.583) | 4774 (4619–4905) |
| `phrase` | persia | 0.336 (0.331–0.344) | 1.744 (1.683–1.969) | 2191 (2154–2232) |
| `phrase` | tantivy | 0.118 (0.108–0.120) | 2.032 (1.939–2.127) | 3324 (3308–3361) |
| `filtered` | persia | 0.222 (0.208–0.235) | 0.619 (0.540–0.692) | 3874 (3835–3979) |
| `filtered` | tantivy | 0.122 (0.121–0.127) | 0.422 (0.409–0.449) | 6834 (6584–6887) |
| `sorted` | persia | 0.180 (0.178–0.214) | 0.737 (0.652–0.758) | 4746 (4330–5027) |
| `sorted` | tantivy | 0.095 (0.091–0.096) | 0.385 (0.381–0.390) | 8869 (8771–9018) |
| `facet` | persia | 0.251 (0.238–0.283) | 1.099 (1.088–1.146) | 3353 (2865–3521) |
| `facet` | tantivy | 0.138 (0.137–0.140) | 0.379 (0.364–0.405) | 6516 (6447–6649) |
| `typo/exact` | persia | 0.024 (0.022–0.038) | 0.120 (0.109–0.146) | 36408 (23055–37353) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.632 (1.605–1.644) | 7.715 (7.667–7.763) | 368 (367–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.067 (0.061–0.071) | 69381 (68686–71237) |
| `typo/relaxed` | persia | 0.100 (0.097–0.146) | 0.212 (0.192–0.275) | 9914 (6842–10064) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.062 (0.061–0.097) | 0.344 (0.298–0.356) | 12717 (9445–12912) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.355 (2.325–2.373) | 9.695 (9.631–9.815) | 303 (301–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.130 (0.129–0.139) | 21782 (21712–22386) |
| `overconstrained/relaxed` | persia | 0.202 (0.184–0.260) | 0.606 (0.529–0.688) | 4419 (3477–4823) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1333-200k-167e074e82da`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17195 (4647–17771) | 56025 (53789–60713) |
| commit p99 ms | 337.15 (327.68–1286.14) | 279.04 (200.57–290.30) |
| index bytes | 84250720 (84250720–119923168) | 75484516 (75476224–75488869) |
| cold open ms | 20.64 (20.37–90.61) | 13.06 (12.92–13.24) |
| first query after cold open ms | 25.64 (24.86–34.62) | 19.75 (19.38–20.35) |
| peak RSS during load kB | 409076 (403672–421608) | 304464 (303400–349644) |
| peak RSS during queries kB | 176304 (94644–291304) | 337992 (288656–356896) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1333-200k-167e074e82da`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1333-200k-167e074e82da`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.350 (0.340–0.420) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "167e074e82daa30e2696658332205b52b826ffeb",
  "dirty_paths": [],
  "load": [
    0.61,
    1.14,
    1.37
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      67.75
    ],
    [
      "k10temp/Tctl",
      69.0
    ]
  ],
  "uptime": "10:33:02 up 20:20,  1 user,  load average: 0.61, 1.14, 1.37",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 167e074e82daa30e2696658332205b52b826ffeb (path dependency, this checkout)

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

