# Comparison run `2026-12-06T0132-200k-677ceed6837e`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T0132-200k-677ceed6837e (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1230 (range 0.1160–0.1250, n=5) ms / tantivy 0.1300 (range 0.1240–0.1340, n=5) ms = 0.946x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3290 (range 0.3170–0.3510, n=5) ms / tantivy 0.2500 (range 0.2290–0.2520, n=5) ms = 1.316x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.3400 (range 1.1720–1.4000, n=5) ms / tantivy 0.9100 (range 0.8830–0.9250, n=5) ms = 1.473x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5250 (range 0.4820–0.5330, n=5) ms / tantivy 0.4120 (range 0.4080–0.4160, n=5) ms = 1.274x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6120 (range 0.5640–0.6470, n=5) ms / tantivy 0.3020 (range 0.2930–0.3520, n=5) ms = 2.026x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9840 (range 0.9290–1.0830, n=5) ms / tantivy 0.4060 (range 0.3820–0.4160, n=5) ms = 2.424x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 57631.1925 (range 7499.1606–59253.8178, n=5) docs/s / persia 17364.1919 (range 5334.3602–17557.7770, n=5) docs/s = 3.319x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3800, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T0132-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.069 (0.067–0.070) | 0.123 (0.116–0.125) | 14765 (14475–14957) |
| `term` | tantivy | 0.088 (0.086–0.089) | 0.130 (0.124–0.134) | 11492 (11254–11787) |
| `and` | persia | 0.080 (0.080–0.082) | 0.329 (0.317–0.351) | 10037 (9913–10248) |
| `and` | tantivy | 0.082 (0.081–0.083) | 0.250 (0.229–0.252) | 11115 (11001–11298) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.175–0.180) | 0.474 (0.458–0.514) | 4956 (4944–5033) |
| `phrase` | persia | 0.122 (0.119–0.123) | 1.340 (1.172–1.400) | 4529 (4483–4762) |
| `phrase` | tantivy | 0.097 (0.096–0.100) | 0.910 (0.883–0.925) | 6312 (6278–6431) |
| `filtered` | persia | 0.221 (0.203–0.227) | 0.525 (0.482–0.533) | 4083 (3993–4428) |
| `filtered` | tantivy | 0.121 (0.120–0.123) | 0.412 (0.408–0.416) | 6938 (6896–7034) |
| `sorted` | persia | 0.177 (0.170–0.177) | 0.612 (0.564–0.647) | 5199 (5189–5468) |
| `sorted` | tantivy | 0.094 (0.092–0.096) | 0.302 (0.293–0.352) | 9284 (9160–9429) |
| `facet` | persia | 0.251 (0.239–0.254) | 0.984 (0.929–1.083) | 3529 (3516–3662) |
| `facet` | tantivy | 0.138 (0.136–0.140) | 0.406 (0.382–0.416) | 6499 (6406–6545) |
| `typo/exact` | persia | 0.016 (0.015–0.016) | 0.057 (0.054–0.097) | 54939 (54276–55719) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.631 (1.604–1.646) | 7.723 (7.679–7.803) | 369 (367–374) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.069 (0.065–0.087) | 69456 (68397–70307) |
| `typo/relaxed` | persia | 0.104 (0.103–0.104) | 0.227 (0.218–0.238) | 9511 (9339–9608) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.049–0.050) | 0.153 (0.144–0.154) | 16576 (16209–16857) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.357 (2.335–2.373) | 9.695 (9.551–9.735) | 302 (301–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.129 (0.126–0.135) | 21760 (21452–22124) |
| `overconstrained/relaxed` | persia | 0.210 (0.196–0.213) | 0.619 (0.575–0.627) | 4264 (4188–4481) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T0132-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.098 (0.090–0.103) | 0.182 (0.176–0.216) | 9641 (9143–10516) |
| `term` | tantivy | 0.741 (0.661–0.772) | 7.347 (7.191–7.827) | 743 (723–757) |
| `and` | persia | 0.120 (0.100–0.122) | 0.332 (0.300–0.363) | 7385 (7276–8593) |
| `and` | tantivy | 0.091 (0.088–0.093) | 0.645 (0.615–0.711) | 7777 (7306–8022) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.179–0.189) | 0.535 (0.506–0.608) | 4723 (4603–4790) |
| `phrase` | persia | 0.153 (0.131–0.158) | 1.204 (1.056–1.460) | 4109 (3923–4522) |
| `phrase` | tantivy | 0.117 (0.114–0.121) | 2.036 (1.901–2.307) | 3290 (3208–3337) |
| `filtered` | persia | 0.225 (0.204–0.229) | 0.508 (0.482–0.524) | 3994 (3953–4371) |
| `filtered` | tantivy | 0.122 (0.120–0.127) | 0.421 (0.410–0.432) | 6819 (6639–6879) |
| `sorted` | persia | 0.186 (0.174–0.190) | 0.565 (0.554–0.569) | 4988 (4974–5427) |
| `sorted` | tantivy | 0.095 (0.092–0.096) | 0.395 (0.373–0.397) | 8818 (8687–8881) |
| `facet` | persia | 0.257 (0.242–0.263) | 0.944 (0.843–0.965) | 3475 (3370–3703) |
| `facet` | tantivy | 0.138 (0.138–0.140) | 0.391 (0.375–0.415) | 6444 (6355–6500) |
| `typo/exact` | persia | 0.022 (0.021–0.023) | 0.062 (0.059–0.062) | 39717 (38529–40502) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.638 (1.613–1.668) | 7.691 (7.619–7.775) | 369 (365–372) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.064–0.066) | 69220 (68129–70603) |
| `typo/relaxed` | persia | 0.103 (0.101–0.113) | 0.212 (0.208–0.244) | 9526 (8905–9671) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.059 (0.058–0.064) | 0.162 (0.152–0.171) | 14384 (13794–14946) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.363 (2.333–2.393) | 9.751 (9.559–9.815) | 301 (299–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.038 (0.037–0.038) | 0.128 (0.125–0.143) | 21708 (21428–21853) |
| `overconstrained/relaxed` | persia | 0.206 (0.200–0.213) | 0.648 (0.589–0.785) | 4334 (4245–4399) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T0132-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17364 (5334–17558) | 57631 (7499–59254) |
| commit p99 ms | 349.95 (334.33–1456.13) | 229.38 (214.91–6447.10) |
| index bytes | 84250720 (84250720–95376312) | 75485686 (75409752–75493353) |
| cold open ms | 165.16 (159.86–186.38) | 13.05 (12.92–13.19) |
| first query after cold open ms | 20.89 (20.55–21.29) | 20.15 (19.73–20.49) |
| peak RSS during load kB | 411676 (409420–415972) | 308452 (293128–322840) |
| peak RSS during queries kB | 229528 (148204–231180) | 319372 (303564–359892) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T0132-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T0132-200k-677ceed6837e`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.345–0.380) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "677ceed6837e0bec66debee66d4830ed94f04c33",
  "dirty_paths": [],
  "load": [
    1.4,
    1.37,
    1.51
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      65.25
    ],
    [
      "k10temp/Tctl",
      75.875
    ]
  ],
  "uptime": "22:32:27 up 85 days, 10:45,  1 user,  load average: 1.40, 1.37, 1.51",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 677ceed6837e0bec66debee66d4830ed94f04c33 (path dependency, this checkout)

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

