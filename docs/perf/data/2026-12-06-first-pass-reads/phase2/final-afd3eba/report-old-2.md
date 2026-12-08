# Comparison run `2026-12-07T2131-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T2131-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1120–0.1330, n=5) ms / tantivy 0.1260 (range 0.1190–0.1290, n=5) ms = 0.937x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3580 (range 0.3480–0.3780, n=5) ms / tantivy 0.2340 (range 0.2280–0.2460, n=5) ms = 1.530x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1850 (range 1.1840–1.2160, n=5) ms / tantivy 0.8980 (range 0.8830–0.9340, n=5) ms = 1.320x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4920 (range 0.4830–0.5170, n=5) ms / tantivy 0.4030 (range 0.4000–0.4130, n=5) ms = 1.221x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6290 (range 0.5690–0.7390, n=5) ms / tantivy 0.2750 (range 0.2690–0.2960, n=5) ms = 2.287x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0350 (range 0.9400–1.0660, n=5) ms / tantivy 0.4090 (range 0.3940–0.4130, n=5) ms = 2.531x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 58366.3458 (range 36850.3154–60035.9908, n=5) docs/s / persia 16739.9259 (range 9642.2595–17310.4531, n=5) docs/s = 3.487x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6519–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3500 (range 0.3350–0.3950, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T2131-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.066–0.070) | 0.118 (0.112–0.133) | 14838 (14542–15284) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.126 (0.119–0.129) | 11707 (11671–11894) |
| `and` | persia | 0.084 (0.083–0.087) | 0.358 (0.348–0.378) | 9633 (9423–9897) |
| `and` | tantivy | 0.080 (0.077–0.081) | 0.234 (0.228–0.246) | 11279 (11259–11430) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.174–0.176) | 0.445 (0.440–0.463) | 5015 (5000–5090) |
| `phrase` | persia | 0.123 (0.121–0.128) | 1.185 (1.184–1.216) | 4502 (4419–4649) |
| `phrase` | tantivy | 0.096 (0.094–0.098) | 0.898 (0.883–0.934) | 6395 (6351–6456) |
| `filtered` | persia | 0.209 (0.203–0.225) | 0.492 (0.483–0.517) | 4325 (4066–4429) |
| `filtered` | tantivy | 0.120 (0.119–0.123) | 0.403 (0.400–0.413) | 7065 (6981–7112) |
| `sorted` | persia | 0.171 (0.164–0.177) | 0.629 (0.569–0.739) | 5445 (5234–5560) |
| `sorted` | tantivy | 0.093 (0.091–0.094) | 0.275 (0.269–0.296) | 9443 (9384–9615) |
| `facet` | persia | 0.252 (0.244–0.259) | 1.035 (0.940–1.066) | 3511 (3451–3648) |
| `facet` | tantivy | 0.137 (0.136–0.138) | 0.409 (0.394–0.413) | 6521 (6511–6591) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.060 (0.056–0.073) | 53233 (52196–53521) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.607 (1.602–1.619) | 7.595 (7.567–7.739) | 375 (370–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.061–0.074) | 70234 (68329–70916) |
| `typo/relaxed` | persia | 0.105 (0.099–0.107) | 0.233 (0.226–0.236) | 9303 (9181–9754) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.051–0.052) | 0.163 (0.151–0.167) | 15745 (15461–16052) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.327 (2.307–2.345) | 9.535 (9.479–9.679) | 307 (304–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.131 (0.123–0.132) | 21956 (21672–22336) |
| `overconstrained/relaxed` | persia | 0.210 (0.204–0.216) | 0.601 (0.599–0.645) | 4233 (4181–4345) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T2131-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.929 (0.913–0.940) | 5.995 (5.855–6.155) | 776 (762–814) |
| `term` | tantivy | 0.662 (0.577–0.793) | 7.143 (6.855–7.339) | 755 (747–780) |
| `and` | persia | 0.201 (0.193–0.214) | 1.693 (1.489–1.698) | 2665 (2599–2834) |
| `and` | tantivy | 0.090 (0.085–0.094) | 0.674 (0.655–0.793) | 7963 (7460–8245) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.183 (0.176–0.184) | 0.522 (0.444–0.547) | 4792 (4737–4954) |
| `phrase` | persia | 0.374 (0.360–0.392) | 2.181 (2.011–2.427) | 1831 (1705–1915) |
| `phrase` | tantivy | 0.117 (0.115–0.119) | 2.035 (1.914–2.151) | 3275 (3248–3328) |
| `filtered` | persia | 0.228 (0.209–0.244) | 0.540 (0.478–0.889) | 3955 (3455–4258) |
| `filtered` | tantivy | 0.122 (0.121–0.125) | 0.406 (0.399–0.418) | 6882 (6768–6973) |
| `sorted` | persia | 0.182 (0.176–0.186) | 0.757 (0.686–1.125) | 5040 (4563–5187) |
| `sorted` | tantivy | 0.093 (0.091–0.095) | 0.373 (0.360–0.389) | 9022 (8912–9144) |
| `facet` | persia | 0.260 (0.256–0.273) | 1.035 (0.917–1.280) | 3463 (3143–3501) |
| `facet` | tantivy | 0.137 (0.134–0.138) | 0.365 (0.361–0.445) | 6524 (6444–6644) |
| `typo/exact` | persia | 0.022 (0.022–0.026) | 0.115 (0.113–0.129) | 38069 (33794–38323) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.623 (1.607–1.633) | 7.587 (7.527–8.311) | 371 (352–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.061–0.067) | 70874 (68269–71495) |
| `typo/relaxed` | persia | 0.104 (0.102–0.116) | 0.210 (0.205–0.227) | 9384 (8627–9619) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.062) | 0.234 (0.225–0.248) | 13317 (13103–13550) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.339 (2.313–2.343) | 9.607 (9.495–9.663) | 306 (304–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.126 (0.124–0.133) | 22209 (21768–22433) |
| `overconstrained/relaxed` | persia | 0.202 (0.195–0.218) | 0.652 (0.568–0.722) | 4254 (4150–4426) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T2131-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16740 (9642–17310) | 58366 (36850–60036) |
| commit p99 ms | 348.42 (339.20–1390.59) | 240.00 (203.78–2269.18) |
| index bytes | 84250720 (84250720–84250720) | 75486178 (75480498–75489687) |
| cold open ms | 27.21 (26.88–27.77) | 13.11 (12.96–13.22) |
| first query after cold open ms | 31.97 (31.35–32.51) | 19.88 (19.77–20.17) |
| peak RSS during load kB | 408216 (407132–415136) | 313768 (284104–323160) |
| peak RSS during queries kB | 123548 (77936–157020) | 333700 (287160–336988) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T2131-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.ndcg10 | 0.6521 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T2131-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.350 (0.335–0.395) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.61,
    1.3,
    1.37
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      74.75
    ],
    [
      "k10temp/Tctl",
      78.5
    ]
  ],
  "uptime": "18:30:52 up 1 day,  4:18,  1 user,  load average: 1.61, 1.30, 1.37",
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

