# Comparison run `2026-12-05T1946-200k-57857907314d`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-05T1946-200k-57857907314d (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1180 (range 0.1130–0.1260, n=5) ms / tantivy 0.1260 (range 0.1240–0.1290, n=5) ms = 0.937x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3270 (range 0.3080–0.3370, n=5) ms / tantivy 0.2400 (range 0.2320–0.2520, n=5) ms = 1.363x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3320 (range 1.1420–1.3840, n=5) ms / tantivy 0.9030 (range 0.8870–0.9320, n=5) ms = 1.475x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5420 (range 0.5270–0.5620, n=5) ms / tantivy 0.4050 (range 0.4000–0.4150, n=5) ms = 1.338x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6620 (range 0.6250–0.7410, n=5) ms / tantivy 0.2990 (range 0.2880–0.3530, n=5) ms = 2.214x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9560 (range 0.9360–1.0780, n=5) ms / tantivy 0.3990 (range 0.3600–0.4070, n=5) ms = 2.396x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 54588.3373 (range 9226.4468–56211.7104, n=5) docs/s / persia 16863.3482 (range 5350.5930–16989.2726, n=5) docs/s = 3.237x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6522, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3300–0.3800, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-05T1946-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.066–0.069) | 0.118 (0.113–0.126) | 14984 (14557–15296) |
| `term` | tantivy | 0.087 (0.085–0.088) | 0.126 (0.124–0.129) | 11587 (11552–11913) |
| `and` | persia | 0.079 (0.079–0.080) | 0.327 (0.308–0.337) | 10307 (10079–10480) |
| `and` | tantivy | 0.081 (0.079–0.082) | 0.240 (0.232–0.252) | 11228 (11144–11389) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.173–0.179) | 0.460 (0.445–0.473) | 4986 (4963–5094) |
| `phrase` | persia | 0.118 (0.117–0.120) | 1.332 (1.142–1.384) | 4682 (4593–4774) |
| `phrase` | tantivy | 0.096 (0.094–0.097) | 0.903 (0.887–0.932) | 6381 (6368–6523) |
| `filtered` | persia | 0.216 (0.209–0.223) | 0.542 (0.527–0.562) | 4137 (4012–4250) |
| `filtered` | tantivy | 0.121 (0.119–0.121) | 0.405 (0.400–0.415) | 7001 (6988–7150) |
| `sorted` | persia | 0.179 (0.176–0.182) | 0.662 (0.625–0.741) | 5083 (5012–5274) |
| `sorted` | tantivy | 0.093 (0.091–0.095) | 0.299 (0.288–0.353) | 9286 (9267–9530) |
| `facet` | persia | 0.252 (0.238–0.253) | 0.956 (0.936–1.078) | 3544 (3484–3688) |
| `facet` | tantivy | 0.138 (0.134–0.144) | 0.399 (0.360–0.407) | 6543 (6302–6712) |
| `typo/exact` | persia | 0.015 (0.015–0.016) | 0.059 (0.055–0.060) | 56431 (55376–56732) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.634 (1.607–1.644) | 7.763 (7.575–7.791) | 368 (367–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.067 (0.065–0.111) | 69116 (67645–70242) |
| `typo/relaxed` | persia | 0.101 (0.101–0.102) | 0.224 (0.222–0.229) | 9847 (9638–9896) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.047 (0.047–0.048) | 0.150 (0.148–0.155) | 17075 (16845–17151) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.371 (2.315–2.373) | 9.703 (9.495–9.775) | 302 (300–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.038) | 0.130 (0.124–0.135) | 21873 (21390–22115) |
| `overconstrained/relaxed` | persia | 0.200 (0.198–0.205) | 0.578 (0.568–0.590) | 4479 (4374–4511) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-05T1946-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.093 (0.093–0.103) | 0.200 (0.189–0.233) | 9974 (8888–10090) |
| `term` | tantivy | 0.762 (0.639–0.841) | 7.419 (7.315–7.495) | 743 (738–750) |
| `and` | persia | 0.102 (0.100–0.122) | 0.337 (0.320–0.342) | 8469 (7380–8614) |
| `and` | tantivy | 0.096 (0.088–0.102) | 0.698 (0.541–0.854) | 7476 (6445–8307) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.181 (0.180–0.186) | 0.572 (0.507–0.596) | 4790 (4638–4845) |
| `phrase` | persia | 0.135 (0.132–0.154) | 1.164 (1.088–1.180) | 4283 (4128–4380) |
| `phrase` | tantivy | 0.116 (0.110–0.121) | 1.960 (1.856–2.077) | 3318 (3276–3355) |
| `filtered` | persia | 0.223 (0.218–0.250) | 0.536 (0.505–0.554) | 4066 (3669–4138) |
| `filtered` | tantivy | 0.121 (0.119–0.123) | 0.407 (0.395–0.421) | 6902 (6711–6987) |
| `sorted` | persia | 0.186 (0.182–0.195) | 0.600 (0.561–0.625) | 4933 (4709–5016) |
| `sorted` | tantivy | 0.092 (0.092–0.095) | 0.383 (0.363–0.400) | 9036 (8769–9057) |
| `facet` | persia | 0.252 (0.248–0.254) | 0.924 (0.893–0.979) | 3471 (3429–3525) |
| `facet` | tantivy | 0.137 (0.133–0.141) | 0.373 (0.355–0.411) | 6622 (6370–6694) |
| `typo/exact` | persia | 0.021 (0.020–0.023) | 0.060 (0.058–0.068) | 41158 (39511–41981) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.644 (1.612–1.669) | 7.663 (7.523–7.871) | 369 (361–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.063 (0.058–0.068) | 69752 (69017–70592) |
| `typo/relaxed` | persia | 0.102 (0.095–0.104) | 0.203 (0.194–0.225) | 9853 (9597–10307) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.057 (0.056–0.059) | 0.155 (0.149–0.171) | 14860 (14451–14981) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.367 (2.311–2.395) | 9.679 (9.495–9.879) | 302 (299–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.130 (0.126–0.137) | 22107 (21628–22208) |
| `overconstrained/relaxed` | persia | 0.201 (0.186–0.213) | 0.570 (0.535–0.685) | 4429 (4188–4726) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-05T1946-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16863 (5351–16989) | 54588 (9226–56212) |
| commit p99 ms | 351.74 (342.01–1422.34) | 290.56 (264.19–7426.05) |
| index bytes | 84250720 (84250720–95376312) | 75483498 (75428875–75486072) |
| cold open ms | 160.16 (159.58–181.90) | 13.18 (12.71–13.90) |
| first query after cold open ms | 48.96 (47.79–49.81) | 19.88 (19.69–20.07) |
| peak RSS during load kB | 417472 (405720–421868) | 315052 (305684–323264) |
| peak RSS during queries kB | 150160 (149972–160996) | 324784 (301564–356344) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-05T1946-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-05T1946-200k-57857907314d`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.330–0.380) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "ram_kb": 32805692,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-31-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "57857907314dc81bf67307fd63f10740b4b651b7",
  "dirty_paths": [],
  "load": [
    2.21,
    2.11,
    2.43
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      76.75
    ],
    [
      "k10temp/Tctl",
      82.5
    ]
  ],
  "uptime": "16:45:56 up 85 days,  4:59,  1 user,  load average: 2.21, 2.11, 2.43",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 57857907314dc81bf67307fd63f10740b4b651b7 (path dependency, this checkout)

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

