# Comparison run `2026-12-07T2146-200k-afd3eba0fcc7`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2146-200k-afd3eba0fcc7 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1240 (range 0.1180–0.1260, n=5) ms / tantivy 0.1260 (range 0.1230–0.1390, n=5) ms = 0.984x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3220 (range 0.3060–0.3630, n=5) ms / tantivy 0.2370 (range 0.2220–0.2450, n=5) ms = 1.359x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.4090 (range 1.2200–1.4560, n=5) ms / tantivy 0.8940 (range 0.8770–0.9380, n=5) ms = 1.576x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5040 (range 0.5000–0.5050, n=5) ms / tantivy 0.4030 (range 0.3960–0.4080, n=5) ms = 1.251x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6030 (range 0.5800–0.7200, n=5) ms / tantivy 0.2780 (range 0.2760–0.3060, n=5) ms = 2.169x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0690 (range 0.9740–1.0960, n=5) ms / tantivy 0.4160 (range 0.4060–0.4280, n=5) ms = 2.570x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 54417.0771 (range 54183.1934–57676.4420, n=5) docs/s / persia 17294.3283 (range 17057.5146–17484.1923, n=5) docs/s = 3.147x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3750 (range 0.3550–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2146-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.069 (0.069–0.071) | 0.124 (0.118–0.126) | 14379 (14304–14682) |
| `term` | tantivy | 0.085 (0.085–0.087) | 0.126 (0.123–0.139) | 11706 (11530–11901) |
| `and` | persia | 0.082 (0.081–0.083) | 0.322 (0.306–0.363) | 9969 (9712–10077) |
| `and` | tantivy | 0.081 (0.080–0.082) | 0.237 (0.222–0.245) | 11231 (11045–11353) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.173 (0.171–0.176) | 0.446 (0.424–0.498) | 5073 (5001–5155) |
| `phrase` | persia | 0.123 (0.121–0.124) | 1.409 (1.220–1.456) | 4414 (4403–4509) |
| `phrase` | tantivy | 0.096 (0.094–0.098) | 0.894 (0.877–0.938) | 6436 (6328–6507) |
| `filtered` | persia | 0.210 (0.209–0.212) | 0.504 (0.500–0.505) | 4274 (4259–4294) |
| `filtered` | tantivy | 0.121 (0.119–0.124) | 0.403 (0.396–0.408) | 7042 (6929–7143) |
| `sorted` | persia | 0.169 (0.169–0.171) | 0.603 (0.580–0.720) | 5412 (5360–5435) |
| `sorted` | tantivy | 0.091 (0.091–0.094) | 0.278 (0.276–0.306) | 9570 (9262–9615) |
| `facet` | persia | 0.252 (0.250–0.253) | 1.069 (0.974–1.096) | 3506 (3374–3571) |
| `facet` | tantivy | 0.137 (0.136–0.141) | 0.416 (0.406–0.428) | 6414 (6320–6586) |
| `typo/exact` | persia | 0.016 (0.015–0.016) | 0.063 (0.054–0.065) | 54348 (53902–55906) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.621 (1.592–1.640) | 7.707 (7.591–7.771) | 371 (368–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.066 (0.062–0.067) | 70050 (68760–70803) |
| `typo/relaxed` | persia | 0.106 (0.104–0.108) | 0.222 (0.220–0.230) | 9338 (9113–9493) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.050–0.052) | 0.155 (0.151–0.157) | 16153 (16021–16328) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.343 (2.311–2.375) | 9.663 (9.495–9.735) | 304 (301–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.130 (0.129–0.142) | 21941 (21554–22132) |
| `overconstrained/relaxed` | persia | 0.210 (0.209–0.214) | 0.598 (0.585–0.637) | 4280 (4204–4296) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2146-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.604 (0.582–0.625) | 2.265 (2.195–2.347) | 1484 (1430–1532) |
| `term` | tantivy | 0.668 (0.596–0.782) | 7.263 (7.143–7.467) | 752 (731–767) |
| `and` | persia | 0.280 (0.275–0.308) | 1.364 (1.302–1.483) | 2777 (2619–2842) |
| `and` | tantivy | 0.094 (0.085–0.104) | 0.806 (0.681–0.867) | 7396 (6772–8053) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.181 (0.178–0.183) | 0.580 (0.528–0.672) | 4738 (4555–4911) |
| `phrase` | persia | 0.349 (0.332–0.356) | 1.829 (1.767–2.015) | 2142 (2109–2182) |
| `phrase` | tantivy | 0.115 (0.114–0.118) | 2.024 (1.946–2.071) | 3278 (3184–3320) |
| `filtered` | persia | 0.223 (0.217–0.228) | 0.547 (0.538–0.586) | 3865 (3778–3879) |
| `filtered` | tantivy | 0.121 (0.119–0.127) | 0.408 (0.399–0.422) | 6893 (6699–6981) |
| `sorted` | persia | 0.178 (0.173–0.181) | 0.751 (0.736–0.767) | 4853 (4705–4911) |
| `sorted` | tantivy | 0.092 (0.091–0.096) | 0.373 (0.372–0.389) | 9024 (8713–9117) |
| `facet` | persia | 0.257 (0.252–0.268) | 1.107 (1.087–1.146) | 3352 (2903–3376) |
| `facet` | tantivy | 0.139 (0.134–0.141) | 0.397 (0.372–0.422) | 6467 (6154–6559) |
| `typo/exact` | persia | 0.022 (0.022–0.024) | 0.111 (0.109–0.123) | 37759 (36519–38587) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.631 (1.605–1.664) | 7.711 (7.511–7.727) | 370 (363–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.060 (0.059–0.072) | 70638 (68590–70776) |
| `typo/relaxed` | persia | 0.105 (0.099–0.106) | 0.210 (0.208–0.247) | 9534 (9165–9919) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.064) | 0.322 (0.299–0.344) | 12788 (12452–12942) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.339 (2.299–2.393) | 9.735 (9.511–9.767) | 304 (300–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.136 (0.125–0.144) | 21997 (20787–22109) |
| `overconstrained/relaxed` | persia | 0.204 (0.194–0.212) | 0.574 (0.561–0.580) | 4322 (4304–4539) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2146-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17294 (17058–17484) | 54417 (54183–57676) |
| commit p99 ms | 339.97 (339.20–358.14) | 289.02 (245.89–323.07) |
| index bytes | 84250720 (84250720–84250720) | 75485844 (75474417–75490279) |
| cold open ms | 20.86 (20.61–21.47) | 13.12 (12.76–13.30) |
| first query after cold open ms | 24.93 (24.82–29.12) | 19.88 (19.69–20.32) |
| peak RSS during load kB | 409632 (404384–414208) | 307124 (279780–316504) |
| peak RSS during queries kB | 125164 (69608–204980) | 320900 (288348–335776) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2146-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2146-200k-afd3eba0fcc7`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.006) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.375 (0.355–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "afd3eba0fcc7cf4f9b163db5e6baadfed264967b",
  "dirty_paths": [],
  "load": [
    1.54,
    1.34,
    1.33
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.25
    ],
    [
      "k10temp/Tctl",
      79.375
    ]
  ],
  "uptime": "18:46:13 up 1 day,  4:33,  1 user,  load average: 1.54, 1.34, 1.33",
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

