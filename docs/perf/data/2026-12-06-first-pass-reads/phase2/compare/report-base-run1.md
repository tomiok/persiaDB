# Comparison run `2026-12-07T0430-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T0430-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1190 (range 0.1100–0.1430, n=5) ms / tantivy 0.1280 (range 0.1250–0.1290, n=5) ms = 0.930x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3450 (range 0.3360–0.3650, n=5) ms / tantivy 0.2340 (range 0.2270–0.2470, n=5) ms = 1.474x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2220 (range 1.1570–1.3650, n=5) ms / tantivy 0.9150 (range 0.8960–0.9680, n=5) ms = 1.336x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4880 (range 0.4830–0.5020, n=5) ms / tantivy 0.4090 (range 0.4030–0.4160, n=5) ms = 1.193x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5880 (range 0.5520–0.6490, n=5) ms / tantivy 0.2860 (range 0.2710–0.3050, n=5) ms = 2.056x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9920 (range 0.9580–1.0470, n=5) ms / tantivy 0.4100 (range 0.3790–0.4130, n=5) ms = 2.420x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 61142.6326 (range 58325.3683–62165.6272, n=5) docs/s / persia 17337.8751 (range 5980.0744–17413.8138, n=5) docs/s = 3.527x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3600–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T0430-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.067–0.099) | 0.119 (0.110–0.143) | 15083 (10393–15337) |
| `term` | tantivy | 0.086 (0.085–0.088) | 0.128 (0.125–0.129) | 11697 (11523–11751) |
| `and` | persia | 0.084 (0.084–0.116) | 0.345 (0.336–0.365) | 9629 (7911–9813) |
| `and` | tantivy | 0.079 (0.078–0.082) | 0.234 (0.227–0.247) | 11251 (11214–11340) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.173–0.177) | 0.462 (0.441–0.498) | 5030 (4966–5034) |
| `phrase` | persia | 0.121 (0.120–0.165) | 1.222 (1.157–1.365) | 4570 (4121–4636) |
| `phrase` | tantivy | 0.097 (0.094–0.099) | 0.915 (0.896–0.968) | 6368 (6305–6398) |
| `filtered` | persia | 0.205 (0.201–0.214) | 0.488 (0.483–0.502) | 4395 (4217–4480) |
| `filtered` | tantivy | 0.120 (0.119–0.121) | 0.409 (0.403–0.416) | 7040 (6968–7066) |
| `sorted` | persia | 0.169 (0.168–0.193) | 0.588 (0.552–0.649) | 5471 (4763–5539) |
| `sorted` | tantivy | 0.093 (0.091–0.094) | 0.286 (0.271–0.305) | 9495 (9367–9563) |
| `facet` | persia | 0.253 (0.247–0.286) | 0.992 (0.958–1.047) | 3532 (3189–3624) |
| `facet` | tantivy | 0.137 (0.135–0.138) | 0.410 (0.379–0.413) | 6538 (6437–6607) |
| `typo/exact` | persia | 0.016 (0.016–0.024) | 0.061 (0.058–0.113) | 52374 (35973–54008) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.622 (1.614–1.631) | 7.703 (7.623–7.883) | 371 (369–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.063 (0.060–0.070) | 69944 (68865–70998) |
| `typo/relaxed` | persia | 0.104 (0.102–0.145) | 0.226 (0.213–0.255) | 9502 (6907–9615) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.051–0.082) | 0.161 (0.155–0.178) | 15851 (11082–15898) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.349 (2.339–2.359) | 9.655 (9.607–9.727) | 304 (303–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.126 (0.124–0.133) | 22074 (21694–22241) |
| `overconstrained/relaxed` | persia | 0.206 (0.204–0.242) | 0.600 (0.585–0.614) | 4320 (3768–4325) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T0430-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.924 (0.921–1.012) | 6.011 (5.787–10.351) | 774 (550–792) |
| `term` | tantivy | 0.637 (0.562–0.783) | 7.423 (7.015–7.563) | 748 (740–750) |
| `and` | persia | 0.198 (0.195–0.209) | 1.642 (1.586–1.777) | 2732 (2565–3044) |
| `and` | tantivy | 0.093 (0.090–0.105) | 0.664 (0.657–0.852) | 7601 (6584–7808) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.179–0.182) | 0.476 (0.437–0.572) | 4814 (4706–4889) |
| `phrase` | persia | 0.360 (0.327–0.376) | 2.083 (2.018–3.973) | 1888 (1818–1990) |
| `phrase` | tantivy | 0.118 (0.110–0.119) | 2.008 (1.892–2.107) | 3290 (3262–3349) |
| `filtered` | persia | 0.225 (0.203–0.227) | 0.518 (0.483–0.529) | 4073 (3987–4366) |
| `filtered` | tantivy | 0.121 (0.118–0.124) | 0.415 (0.408–0.471) | 6875 (6798–6991) |
| `sorted` | persia | 0.174 (0.167–0.182) | 0.745 (0.542–0.760) | 5193 (4988–5349) |
| `sorted` | tantivy | 0.092 (0.092–0.094) | 0.375 (0.371–0.387) | 8898 (8828–9100) |
| `facet` | persia | 0.257 (0.249–0.263) | 0.922 (0.829–0.955) | 3484 (3422–3550) |
| `facet` | tantivy | 0.137 (0.134–0.137) | 0.370 (0.366–0.399) | 6600 (6502–6642) |
| `typo/exact` | persia | 0.023 (0.022–0.037) | 0.114 (0.090–0.116) | 36929 (23664–38672) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.623 (1.599–1.639) | 7.611 (7.511–7.687) | 370 (368–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.064 (0.057–0.066) | 70133 (67645–72157) |
| `typo/relaxed` | persia | 0.104 (0.101–0.136) | 0.219 (0.207–0.226) | 9558 (7402–9693) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.062 (0.061–0.095) | 0.243 (0.220–0.249) | 13256 (9647–13358) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.335 (2.299–2.359) | 9.647 (9.567–9.719) | 305 (302–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.127 (0.119–0.134) | 22083 (21504–22268) |
| `overconstrained/relaxed` | persia | 0.208 (0.202–0.236) | 0.601 (0.554–0.608) | 4252 (3947–4434) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T0430-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17338 (5980–17414) | 61143 (58325–62166) |
| commit p99 ms | 350.72 (336.89–1486.85) | 220.93 (211.46–236.03) |
| index bytes | 84250720 (84250720–135327176) | 75483971 (75480303–75497017) |
| cold open ms | 27.63 (27.28–46.55) | 12.96 (12.82–13.06) |
| first query after cold open ms | 31.44 (31.29–43.29) | 19.90 (19.53–20.00) |
| peak RSS during load kB | 409776 (407340–415456) | 300820 (284156–331172) |
| peak RSS during queries kB | 177580 (69348–252704) | 306052 (277824–325516) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T0430-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T0430-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.360–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "196c6b18fef09aea2f48b0c17173839e9e9c101b",
  "dirty_paths": [],
  "load": [
    1.79,
    1.57,
    1.92
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.5
    ],
    [
      "k10temp/Tctl",
      77.5
    ]
  ],
  "uptime": "01:29:35 up 11:17,  1 user,  load average: 1.79, 1.57, 1.92",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 196c6b18fef09aea2f48b0c17173839e9e9c101b (path dependency, this checkout)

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

