# Comparison run `2026-12-05T1956-200k-548f1327a1a0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-05T1956-200k-548f1327a1a0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1200 (range 0.1170–0.1270, n=5) ms / tantivy 0.1270 (range 0.1260–0.1330, n=5) ms = 0.945x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3310 (range 0.3180–0.3650, n=5) ms / tantivy 0.2400 (range 0.2360–0.2460, n=5) ms = 1.379x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3720 (range 1.1540–1.3830, n=5) ms / tantivy 0.8920 (range 0.8800–0.9030, n=5) ms = 1.538x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5200 (range 0.5050–0.5230, n=5) ms / tantivy 0.4110 (range 0.4100–0.4140, n=5) ms = 1.265x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5920 (range 0.5790–0.7130, n=5) ms / tantivy 0.2910 (range 0.2710–0.3640, n=5) ms = 2.034x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0000 (range 0.9320–1.0720, n=5) ms / tantivy 0.4110 (range 0.3680–0.4200, n=5) ms = 2.433x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 55460.8760 (range 39520.0747–57695.1145, n=5) docs/s / persia 16838.2962 (range 16832.4060–16855.6317, n=5) docs/s = 3.294x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3500–0.3900, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-05T1956-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.068–0.070) | 0.120 (0.117–0.127) | 14737 (14252–14922) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.127 (0.126–0.133) | 11648 (11536–11793) |
| `and` | persia | 0.081 (0.080–0.082) | 0.331 (0.318–0.365) | 10094 (9944–10147) |
| `and` | tantivy | 0.080 (0.079–0.081) | 0.240 (0.236–0.246) | 11197 (11180–11239) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.173–0.179) | 0.452 (0.436–0.482) | 5044 (5029–5068) |
| `phrase` | persia | 0.121 (0.120–0.125) | 1.372 (1.154–1.383) | 4593 (4521–4642) |
| `phrase` | tantivy | 0.097 (0.096–0.099) | 0.892 (0.880–0.903) | 6405 (6388–6446) |
| `filtered` | persia | 0.217 (0.214–0.223) | 0.520 (0.505–0.523) | 4158 (4084–4170) |
| `filtered` | tantivy | 0.120 (0.120–0.123) | 0.411 (0.410–0.414) | 7010 (6936–7020) |
| `sorted` | persia | 0.175 (0.173–0.175) | 0.592 (0.579–0.713) | 5223 (5162–5249) |
| `sorted` | tantivy | 0.093 (0.092–0.094) | 0.291 (0.271–0.364) | 9440 (9436–9467) |
| `facet` | persia | 0.254 (0.244–0.256) | 1.000 (0.932–1.072) | 3514 (3488–3600) |
| `facet` | tantivy | 0.137 (0.135–0.139) | 0.411 (0.368–0.420) | 6511 (6425–6554) |
| `typo/exact` | persia | 0.015 (0.015–0.016) | 0.054 (0.052–0.063) | 56510 (55394–57282) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.630 (1.624–1.637) | 7.771 (7.723–7.831) | 369 (368–369) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.062–0.072) | 69480 (68978–69763) |
| `typo/relaxed` | persia | 0.104 (0.100–0.104) | 0.226 (0.221–0.231) | 9541 (9467–9700) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.048 (0.046–0.048) | 0.151 (0.142–0.158) | 16910 (16785–17367) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.361 (2.341–2.367) | 9.743 (9.663–9.759) | 302 (301–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.131 (0.127–0.134) | 21676 (21543–21794) |
| `overconstrained/relaxed` | persia | 0.206 (0.204–0.207) | 0.602 (0.575–0.629) | 4339 (4271–4364) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-05T1956-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.096 (0.093–0.103) | 0.207 (0.196–0.210) | 9615 (9027–9912) |
| `term` | tantivy | 0.722 (0.535–0.884) | 6.987 (6.643–7.555) | 747 (712–775) |
| `and` | persia | 0.116 (0.103–0.120) | 0.339 (0.329–0.356) | 7559 (7404–8560) |
| `and` | tantivy | 0.091 (0.089–0.096) | 0.614 (0.501–0.857) | 8120 (6260–8509) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.184 (0.177–0.190) | 0.529 (0.437–0.716) | 4754 (4630–4999) |
| `phrase` | persia | 0.155 (0.143–0.162) | 1.181 (1.168–1.398) | 4058 (3975–4084) |
| `phrase` | tantivy | 0.118 (0.114–0.128) | 2.049 (1.919–2.175) | 3313 (3226–3338) |
| `filtered` | persia | 0.223 (0.221–0.241) | 0.523 (0.507–0.577) | 4029 (3746–4071) |
| `filtered` | tantivy | 0.121 (0.121–0.124) | 0.412 (0.406–0.414) | 6861 (6763–6885) |
| `sorted` | persia | 0.181 (0.177–0.188) | 0.572 (0.534–0.602) | 5014 (4825–5108) |
| `sorted` | tantivy | 0.093 (0.093–0.095) | 0.373 (0.364–0.381) | 8892 (8790–8975) |
| `facet` | persia | 0.258 (0.248–0.270) | 0.958 (0.948–0.959) | 3379 (3324–3511) |
| `facet` | tantivy | 0.136 (0.135–0.138) | 0.370 (0.369–0.409) | 6519 (6420–6530) |
| `typo/exact` | persia | 0.021 (0.021–0.022) | 0.060 (0.059–0.064) | 41772 (40555–42536) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.631 (1.620–1.648) | 7.707 (7.659–7.791) | 368 (366–370) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.062 (0.059–0.069) | 68848 (68535–69915) |
| `typo/relaxed` | persia | 0.109 (0.101–0.112) | 0.211 (0.207–0.225) | 9121 (8943–9948) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.058 (0.056–0.063) | 0.162 (0.158–0.171) | 14592 (13384–14930) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.363 (2.359–2.367) | 9.743 (9.727–9.839) | 302 (300–302) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.134 (0.129–0.134) | 21618 (21538–21742) |
| `overconstrained/relaxed` | persia | 0.215 (0.203–0.219) | 0.592 (0.586–0.643) | 4225 (4147–4454) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-05T1956-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16838 (16832–16856) | 55461 (39520–57695) |
| commit p99 ms | 345.09 (344.06–374.27) | 279.81 (264.70–1792.00) |
| index bytes | 84250720 (84250720–84250720) | 75485782 (75480744–75491351) |
| cold open ms | 214.49 (203.63–217.28) | 13.17 (12.67–13.73) |
| first query after cold open ms | 0.30 (0.28–0.30) | 19.70 (19.26–20.28) |
| peak RSS during load kB | 405060 (395684–407732) | 327776 (307472–330644) |
| peak RSS during queries kB | 149944 (149900–153112) | 348568 (261260–357736) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-05T1956-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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

Run `2026-12-05T1956-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.350–0.390) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "ram_kb": 32805692,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-31-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "548f1327a1a0e4d1cbbf35f978ff8eab98e53223",
  "dirty_paths": [],
  "load": [
    1.71,
    1.5,
    1.88
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      70.75
    ],
    [
      "k10temp/Tctl",
      77.75
    ]
  ],
  "uptime": "16:56:22 up 85 days,  5:09,  1 user,  load average: 1.71, 1.50, 1.88",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 548f1327a1a0e4d1cbbf35f978ff8eab98e53223 (path dependency, this checkout)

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

