# Comparison run `2026-12-05T2014-200k-548f1327a1a0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-05T2014-200k-548f1327a1a0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1230 (range 0.1030–0.1280, n=5) ms / tantivy 0.1260 (range 0.1200–0.1300, n=5) ms = 0.976x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3310 (range 0.3020–0.3420, n=5) ms / tantivy 0.2460 (range 0.2360–0.2550, n=5) ms = 1.346x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1750 (range 1.1620–1.3360, n=5) ms / tantivy 0.8890 (range 0.8780–0.8990, n=5) ms = 1.322x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5120 (range 0.5060–0.5200, n=5) ms / tantivy 0.4070 (range 0.4020–0.4080, n=5) ms = 1.258x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5980 (range 0.5680–0.7650, n=5) ms / tantivy 0.2820 (range 0.2790–0.2860, n=5) ms = 2.121x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9880 (range 0.9380–1.0970, n=5) ms / tantivy 0.4070 (range 0.3800–0.4070, n=5) ms = 2.428x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59707.1380 (range 49675.8830–61356.5694, n=5) docs/s / persia 17427.4693 (range 17368.0637–17523.0814, n=5) docs/s = 3.426x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6522, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3500–0.3800, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-05T2014-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.067 (0.065–0.070) | 0.123 (0.103–0.128) | 14618 (14362–15887) |
| `term` | tantivy | 0.085 (0.084–0.086) | 0.126 (0.120–0.130) | 11787 (11628–12026) |
| `and` | persia | 0.080 (0.078–0.081) | 0.331 (0.302–0.342) | 10113 (9904–10511) |
| `and` | tantivy | 0.081 (0.079–0.082) | 0.246 (0.236–0.255) | 11338 (11150–11498) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.174 (0.171–0.175) | 0.463 (0.451–0.514) | 5066 (5020–5152) |
| `phrase` | persia | 0.121 (0.120–0.121) | 1.175 (1.162–1.336) | 4630 (4560–4638) |
| `phrase` | tantivy | 0.095 (0.093–0.097) | 0.889 (0.878–0.899) | 6464 (6387–6521) |
| `filtered` | persia | 0.216 (0.211–0.222) | 0.512 (0.506–0.520) | 4167 (4091–4217) |
| `filtered` | tantivy | 0.120 (0.118–0.123) | 0.407 (0.402–0.408) | 7073 (7018–7161) |
| `sorted` | persia | 0.174 (0.170–0.175) | 0.598 (0.568–0.765) | 5259 (5236–5354) |
| `sorted` | tantivy | 0.092 (0.092–0.094) | 0.282 (0.279–0.286) | 9540 (9403–9620) |
| `facet` | persia | 0.252 (0.246–0.253) | 0.988 (0.938–1.097) | 3536 (3505–3637) |
| `facet` | tantivy | 0.136 (0.135–0.137) | 0.407 (0.380–0.407) | 6574 (6548–6578) |
| `typo/exact` | persia | 0.015 (0.015–0.015) | 0.056 (0.053–0.058) | 56131 (55446–57164) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.611 (1.591–1.633) | 7.647 (7.583–8.239) | 374 (368–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.066 (0.058–0.088) | 70174 (69027–70879) |
| `typo/relaxed` | persia | 0.102 (0.097–0.108) | 0.224 (0.221–0.227) | 9711 (9233–9994) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.047 (0.047–0.048) | 0.152 (0.145–0.156) | 17039 (16684–17085) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.327 (2.307–2.357) | 9.559 (9.519–9.751) | 306 (302–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.129 (0.125–0.135) | 21884 (21680–22128) |
| `overconstrained/relaxed` | persia | 0.202 (0.194–0.211) | 0.590 (0.583–0.606) | 4406 (4269–4561) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-05T2014-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.095 (0.091–0.100) | 0.201 (0.197–0.217) | 9788 (9334–10108) |
| `term` | tantivy | 0.666 (0.607–0.739) | 7.235 (6.363–7.287) | 763 (750–773) |
| `and` | persia | 0.112 (0.105–0.119) | 0.340 (0.328–0.369) | 7772 (7353–8407) |
| `and` | tantivy | 0.092 (0.090–0.095) | 0.711 (0.626–0.787) | 7336 (7086–8036) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.176–0.182) | 0.467 (0.443–0.582) | 4849 (4807–4974) |
| `phrase` | persia | 0.154 (0.136–0.162) | 1.186 (1.162–1.207) | 4063 (4000–4271) |
| `phrase` | tantivy | 0.116 (0.112–0.121) | 1.964 (1.908–2.945) | 3306 (2934–3386) |
| `filtered` | persia | 0.222 (0.206–0.223) | 0.504 (0.496–0.507) | 4080 (4059–4278) |
| `filtered` | tantivy | 0.122 (0.119–0.122) | 0.416 (0.406–0.417) | 6866 (6730–6991) |
| `sorted` | persia | 0.180 (0.169–0.181) | 0.567 (0.561–0.589) | 5079 (5034–5276) |
| `sorted` | tantivy | 0.094 (0.091–0.095) | 0.376 (0.368–0.383) | 9018 (8854–9149) |
| `facet` | persia | 0.258 (0.243–0.262) | 0.941 (0.936–0.962) | 3474 (3429–3611) |
| `facet` | tantivy | 0.136 (0.134–0.139) | 0.367 (0.352–0.398) | 6558 (6528–6675) |
| `typo/exact` | persia | 0.021 (0.021–0.022) | 0.061 (0.059–0.075) | 41010 (40676–41725) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.622 (1.598–1.656) | 7.587 (7.527–7.751) | 372 (365–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.063 (0.056–0.065) | 70606 (69098–70701) |
| `typo/relaxed` | persia | 0.103 (0.096–0.109) | 0.210 (0.205–0.237) | 9616 (9203–10214) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.058 (0.057–0.058) | 0.158 (0.141–0.225) | 14690 (14394–14868) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.355 (2.301–2.365) | 9.615 (9.535–9.783) | 306 (300–310) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.130 (0.125–0.140) | 21977 (21563–22338) |
| `overconstrained/relaxed` | persia | 0.204 (0.194–0.209) | 0.594 (0.573–0.668) | 4415 (4328–4501) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-05T2014-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17427 (17368–17523) | 59707 (49676–61357) |
| commit p99 ms | 343.04 (336.38–350.46) | 223.87 (208.77–854.53) |
| index bytes | 84250720 (84250720–84250720) | 75489280 (75485231–75491038) |
| cold open ms | 213.56 (211.63–228.09) | 12.88 (12.79–13.23) |
| first query after cold open ms | 0.28 (0.28–0.29) | 20.13 (19.60–20.22) |
| peak RSS during load kB | 415116 (403532–419000) | 313068 (299044–325636) |
| peak RSS during queries kB | 149880 (149816–150352) | 322080 (312408–340572) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-05T2014-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6098) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-05T2014-200k-548f1327a1a0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.350–0.380) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.27,
    1.27,
    1.45
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      72.0
    ],
    [
      "k10temp/Tctl",
      84.875
    ]
  ],
  "uptime": "17:13:55 up 85 days,  5:27,  1 user,  load average: 1.27, 1.27, 1.45",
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

