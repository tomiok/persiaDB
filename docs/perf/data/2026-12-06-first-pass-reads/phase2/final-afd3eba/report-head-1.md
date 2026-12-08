# Comparison run `2026-12-07T2122-200k-afd3eba0fcc7`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2122-200k-afd3eba0fcc7 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1060–0.1300, n=5) ms / tantivy 0.1290 (range 0.1230–0.1300, n=5) ms = 0.915x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3330 (range 0.3180–0.3500, n=5) ms / tantivy 0.2430 (range 0.2340–0.2590, n=5) ms = 1.370x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3020 (range 1.2550–1.4530, n=5) ms / tantivy 0.8910 (range 0.8730–0.9720, n=5) ms = 1.461x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5040 (range 0.4820–0.5330, n=5) ms / tantivy 0.4040 (range 0.3980–0.4080, n=5) ms = 1.248x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5860 (range 0.5470–0.7350, n=5) ms / tantivy 0.2890 (range 0.2740–0.3170, n=5) ms = 2.028x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0650 (range 0.9930–1.0860, n=5) ms / tantivy 0.4140 (range 0.4060–0.4340, n=5) ms = 2.572x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59221.4809 (range 55649.5994–60083.8003, n=5) docs/s / persia 17770.3804 (range 17047.8441–17924.3654, n=5) docs/s = 3.333x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3850 (range 0.3750–0.4000, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2122-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.064–0.069) | 0.118 (0.106–0.130) | 14928 (14320–15982) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.129 (0.123–0.130) | 11675 (11523–11799) |
| `and` | persia | 0.080 (0.080–0.083) | 0.333 (0.318–0.350) | 10001 (9937–10350) |
| `and` | tantivy | 0.082 (0.078–0.083) | 0.243 (0.234–0.259) | 11120 (11051–11233) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.175–0.182) | 0.467 (0.438–0.533) | 5043 (4891–5079) |
| `phrase` | persia | 0.122 (0.120–0.123) | 1.302 (1.255–1.453) | 4464 (4254–4584) |
| `phrase` | tantivy | 0.097 (0.096–0.099) | 0.891 (0.873–0.972) | 6411 (6360–6440) |
| `filtered` | persia | 0.210 (0.199–0.219) | 0.504 (0.482–0.533) | 4315 (4111–4502) |
| `filtered` | tantivy | 0.121 (0.120–0.123) | 0.404 (0.398–0.408) | 6997 (6982–7020) |
| `sorted` | persia | 0.167 (0.159–0.171) | 0.586 (0.547–0.735) | 5476 (5242–5738) |
| `sorted` | tantivy | 0.092 (0.091–0.093) | 0.289 (0.274–0.317) | 9476 (9352–9559) |
| `facet` | persia | 0.252 (0.243–0.254) | 1.065 (0.993–1.086) | 3541 (3427–3654) |
| `facet` | tantivy | 0.138 (0.137–0.140) | 0.414 (0.406–0.434) | 6451 (6323–6501) |
| `typo/exact` | persia | 0.016 (0.015–0.016) | 0.060 (0.053–0.067) | 54697 (54028–56683) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.624 (1.613–1.635) | 7.671 (7.611–7.755) | 372 (369–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.073 (0.067–0.092) | 69104 (68056–69933) |
| `typo/relaxed` | persia | 0.106 (0.098–0.109) | 0.221 (0.216–0.225) | 9302 (9082–9917) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.051) | 0.154 (0.148–0.156) | 16278 (16010–16753) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.343 (2.333–2.363) | 9.615 (9.487–9.687) | 305 (303–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.130 (0.127–0.133) | 21606 (21518–21827) |
| `overconstrained/relaxed` | persia | 0.206 (0.198–0.213) | 0.597 (0.566–0.660) | 4281 (4204–4528) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2122-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.597 (0.578–0.609) | 2.267 (2.179–2.311) | 1494 (1472–1541) |
| `term` | tantivy | 0.719 (0.604–0.800) | 7.295 (6.851–7.443) | 763 (744–769) |
| `and` | persia | 0.279 (0.274–0.290) | 1.317 (1.303–1.402) | 2797 (2714–2852) |
| `and` | tantivy | 0.094 (0.090–0.100) | 0.796 (0.585–0.930) | 7032 (6840–7609) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.184 (0.179–0.186) | 0.510 (0.453–0.553) | 4733 (4658–4832) |
| `phrase` | persia | 0.348 (0.332–0.352) | 1.864 (1.665–2.035) | 2181 (2148–2231) |
| `phrase` | tantivy | 0.119 (0.114–0.123) | 2.081 (1.916–2.119) | 3272 (3099–3324) |
| `filtered` | persia | 0.220 (0.212–0.238) | 0.555 (0.538–0.694) | 3881 (3628–3988) |
| `filtered` | tantivy | 0.122 (0.121–0.123) | 0.403 (0.397–0.416) | 6809 (6716–6954) |
| `sorted` | persia | 0.176 (0.170–0.185) | 0.737 (0.654–0.764) | 4850 (4475–5049) |
| `sorted` | tantivy | 0.092 (0.090–0.093) | 0.369 (0.368–0.404) | 9031 (8842–9159) |
| `facet` | persia | 0.260 (0.254–0.275) | 1.119 (1.079–1.148) | 3317 (3079–3378) |
| `facet` | tantivy | 0.137 (0.135–0.144) | 0.372 (0.369–0.466) | 6533 (6144–6560) |
| `typo/exact` | persia | 0.023 (0.022–0.023) | 0.110 (0.108–0.115) | 37112 (35352–38661) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.609 (1.600–1.629) | 7.583 (7.527–7.667) | 373 (369–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.066 (0.062–0.068) | 69348 (68076–70713) |
| `typo/relaxed` | persia | 0.107 (0.099–0.117) | 0.211 (0.199–0.224) | 9319 (8640–9801) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.063 (0.062–0.063) | 0.306 (0.300–0.322) | 12659 (12562–12782) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.335 (2.321–2.347) | 9.599 (9.567–9.679) | 306 (303–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.133 (0.126–0.138) | 21802 (21713–22067) |
| `overconstrained/relaxed` | persia | 0.212 (0.198–0.222) | 0.596 (0.565–0.701) | 4305 (4049–4422) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2122-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17770 (17048–17924) | 59221 (55650–60084) |
| commit p99 ms | 340.74 (328.45–347.90) | 236.41 (229.50–301.31) |
| index bytes | 84250720 (84250720–84250720) | 75484484 (75478659–75489649) |
| cold open ms | 20.60 (20.27–20.94) | 12.96 (12.75–13.07) |
| first query after cold open ms | 25.23 (25.01–26.23) | 19.78 (19.35–20.13) |
| peak RSS during load kB | 407888 (406856–411900) | 302972 (294040–332848) |
| peak RSS during queries kB | 138020 (117124–163756) | 330348 (313848–343800) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2122-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2122-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.385 (0.375–0.400) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 4: tantivy: CPU sensor at 90.5 °C (limit 90)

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
  "git_sha": "afd3eba0fcc7cf4f9b163db5e6baadfed264967b",
  "dirty_paths": [],
  "load": [
    1.9,
    1.45,
    1.53
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.5
    ],
    [
      "k10temp/Tctl",
      78.625
    ]
  ],
  "uptime": "18:21:18 up 1 day,  4:08,  1 user,  load average: 1.90, 1.45, 1.53",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git afd3eba0fcc7cf4f9b163db5e6baadfed264967b (path dependency, this checkout)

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

