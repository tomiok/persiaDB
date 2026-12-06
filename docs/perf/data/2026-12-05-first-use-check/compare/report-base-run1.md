# Comparison run `2026-12-06T0124-200k-8ae11eefa425`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T0124-200k-8ae11eefa425 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1190 (range 0.1070–0.1250, n=5) ms / tantivy 0.1290 (range 0.1250–0.1370, n=5) ms = 0.922x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3210 (range 0.3130–0.3320, n=5) ms / tantivy 0.2390 (range 0.2210–0.2580, n=5) ms = 1.343x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1770 (range 1.1540–1.3130, n=5) ms / tantivy 0.8840 (range 0.8690–0.9060, n=5) ms = 1.331x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5380 (range 0.5250–0.5470, n=5) ms / tantivy 0.4170 (range 0.4090–0.4180, n=5) ms = 1.290x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6180 (range 0.5720–0.6480, n=5) ms / tantivy 0.3030 (range 0.2830–0.3170, n=5) ms = 2.040x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9720 (range 0.9310–0.9880, n=5) ms / tantivy 0.3830 (range 0.3740–0.4060, n=5) ms = 2.538x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 55519.4366 (range 48359.0853–57858.2612, n=5) docs/s / persia 16443.0663 (range 3756.2051–16562.3739, n=5) docs/s = 3.376x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T0124-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.065–0.069) | 0.119 (0.107–0.125) | 15004 (14693–15738) |
| `term` | tantivy | 0.087 (0.086–0.087) | 0.129 (0.125–0.137) | 11617 (11362–11704) |
| `and` | persia | 0.079 (0.078–0.081) | 0.321 (0.313–0.332) | 10116 (10089–10379) |
| `and` | tantivy | 0.082 (0.079–0.084) | 0.239 (0.221–0.258) | 11210 (11059–11409) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.176 (0.174–0.177) | 0.451 (0.446–0.503) | 5007 (4985–5043) |
| `phrase` | persia | 0.120 (0.118–0.123) | 1.177 (1.154–1.313) | 4631 (4608–4745) |
| `phrase` | tantivy | 0.096 (0.095–0.098) | 0.884 (0.869–0.906) | 6404 (6326–6535) |
| `filtered` | persia | 0.210 (0.208–0.221) | 0.538 (0.525–0.547) | 4225 (4035–4273) |
| `filtered` | tantivy | 0.121 (0.120–0.124) | 0.417 (0.409–0.418) | 6941 (6905–7029) |
| `sorted` | persia | 0.180 (0.177–0.182) | 0.618 (0.572–0.648) | 5122 (5093–5261) |
| `sorted` | tantivy | 0.094 (0.093–0.095) | 0.303 (0.283–0.317) | 9319 (9250–9476) |
| `facet` | persia | 0.250 (0.235–0.254) | 0.972 (0.931–0.988) | 3536 (3483–3790) |
| `facet` | tantivy | 0.137 (0.136–0.139) | 0.383 (0.374–0.406) | 6525 (6484–6559) |
| `typo/exact` | persia | 0.015 (0.015–0.016) | 0.059 (0.053–0.100) | 55731 (54446–56447) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.641 (1.616–1.645) | 7.787 (7.767–7.811) | 367 (367–372) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.069 (0.068–0.069) | 69711 (68530–70118) |
| `typo/relaxed` | persia | 0.100 (0.098–0.104) | 0.228 (0.218–0.238) | 9671 (9533–9941) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.048 (0.047–0.048) | 0.150 (0.135–0.153) | 16914 (16786–17039) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.375 (2.339–2.383) | 9.751 (9.615–9.775) | 301 (299–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.130 (0.123–0.138) | 21693 (21550–21911) |
| `overconstrained/relaxed` | persia | 0.199 (0.194–0.205) | 0.598 (0.559–0.617) | 4401 (4326–4591) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T0124-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.094 (0.090–0.100) | 0.210 (0.200–0.215) | 9869 (9324–10356) |
| `term` | tantivy | 0.675 (0.619–0.804) | 7.303 (7.195–9.743) | 738 (707–746) |
| `and` | persia | 0.111 (0.100–0.119) | 0.318 (0.307–0.386) | 7819 (7592–8421) |
| `and` | tantivy | 0.093 (0.090–0.097) | 0.683 (0.550–1.000) | 7597 (6707–7823) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.186 (0.177–0.188) | 0.531 (0.482–0.604) | 4731 (4592–4863) |
| `phrase` | persia | 0.154 (0.140–0.156) | 1.146 (1.057–1.370) | 4110 (3939–4259) |
| `phrase` | tantivy | 0.114 (0.110–0.118) | 2.043 (1.892–2.135) | 3329 (3279–3337) |
| `filtered` | persia | 0.220 (0.219–0.228) | 0.538 (0.532–0.547) | 4015 (3915–4074) |
| `filtered` | tantivy | 0.123 (0.120–0.126) | 0.416 (0.404–0.424) | 6772 (6673–6914) |
| `sorted` | persia | 0.187 (0.183–0.190) | 0.560 (0.554–0.699) | 4997 (4797–5066) |
| `sorted` | tantivy | 0.094 (0.092–0.095) | 0.382 (0.369–0.406) | 8946 (8750–9046) |
| `facet` | persia | 0.255 (0.249–0.261) | 0.947 (0.893–1.098) | 3445 (3426–3510) |
| `facet` | tantivy | 0.137 (0.134–0.141) | 0.371 (0.369–0.375) | 6535 (6506–6692) |
| `typo/exact` | persia | 0.021 (0.021–0.023) | 0.059 (0.059–0.061) | 40547 (39060–41079) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.645 (1.615–1.652) | 7.735 (7.627–7.799) | 366 (365–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.067 (0.059–0.075) | 70125 (69380–70327) |
| `typo/relaxed` | persia | 0.108 (0.107–0.112) | 0.231 (0.210–0.245) | 9134 (8938–9244) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.059 (0.057–0.060) | 0.163 (0.157–0.173) | 14568 (14348–14847) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.375 (2.329–2.379) | 9.783 (9.607–9.799) | 301 (299–307) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.132 (0.124–0.145) | 21680 (21468–22162) |
| `overconstrained/relaxed` | persia | 0.207 (0.203–0.212) | 0.598 (0.573–0.648) | 4283 (4187–4389) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T0124-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16443 (3756–16562) | 55519 (48359–57858) |
| commit p99 ms | 357.89 (351.74–1639.42) | 279.81 (252.67–736.77) |
| index bytes | 84250720 (84250720–95376312) | 75487635 (75484230–75492655) |
| cold open ms | 175.25 (167.40–189.72) | 12.99 (12.83–13.15) |
| first query after cold open ms | 48.47 (48.01–49.43) | 19.91 (19.67–20.14) |
| peak RSS during load kB | 410996 (390716–418188) | 303564 (281528–320072) |
| peak RSS during queries kB | 149964 (149796–159020) | 316912 (304896–339872) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T0124-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T0124-200k-8ae11eefa425`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.345–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "8ae11eefa42563c03d6d3ff5582e0e8382de2743",
  "dirty_paths": [],
  "load": [
    2.0,
    1.61,
    1.7
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      71.5
    ],
    [
      "k10temp/Tctl",
      75.625
    ]
  ],
  "uptime": "22:23:20 up 85 days, 10:36,  1 user,  load average: 2.00, 1.61, 1.70",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 8ae11eefa42563c03d6d3ff5582e0e8382de2743 (path dependency, this checkout)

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

