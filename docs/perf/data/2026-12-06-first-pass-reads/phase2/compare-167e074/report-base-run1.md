# Comparison run `2026-12-07T0646-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T0646-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1140 (range 0.1110–0.1260, n=5) ms / tantivy 0.1250 (range 0.1230–0.1280, n=5) ms = 0.912x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3500 (range 0.3360–0.3750, n=5) ms / tantivy 0.2360 (range 0.2300–0.2490, n=5) ms = 1.483x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.2480 (range 1.1780–1.3890, n=5) ms / tantivy 0.8880 (range 0.8670–0.9150, n=5) ms = 1.405x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5040 (range 0.4820–0.5550, n=5) ms / tantivy 0.4010 (range 0.3910–0.4090, n=5) ms = 1.257x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6400 (range 0.5880–0.7360, n=5) ms / tantivy 0.2890 (range 0.2640–0.3410, n=5) ms = 2.215x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9840 (range 0.9520–1.0760, n=5) ms / tantivy 0.4020 (range 0.3710–0.4050, n=5) ms = 2.448x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 57203.6545 (range 39602.0805–58469.1844, n=5) docs/s / persia 16999.0096 (range 16355.7108–17514.7787, n=5) docs/s = 3.365x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3750 (range 0.3450–0.3800, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T0646-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.065–0.069) | 0.114 (0.111–0.126) | 15141 (14488–15207) |
| `term` | tantivy | 0.085 (0.083–0.086) | 0.125 (0.123–0.128) | 11871 (11695–12137) |
| `and` | persia | 0.084 (0.083–0.085) | 0.350 (0.336–0.375) | 9759 (9492–9789) |
| `and` | tantivy | 0.079 (0.077–0.083) | 0.236 (0.230–0.249) | 11396 (11241–11592) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.173 (0.172–0.177) | 0.449 (0.435–0.508) | 5085 (5008–5156) |
| `phrase` | persia | 0.122 (0.120–0.123) | 1.248 (1.178–1.389) | 4552 (4493–4613) |
| `phrase` | tantivy | 0.096 (0.093–0.099) | 0.888 (0.867–0.915) | 6479 (6330–6584) |
| `filtered` | persia | 0.215 (0.207–0.218) | 0.504 (0.482–0.555) | 4248 (4099–4366) |
| `filtered` | tantivy | 0.118 (0.118–0.121) | 0.401 (0.391–0.409) | 7124 (7017–7229) |
| `sorted` | persia | 0.171 (0.168–0.174) | 0.640 (0.588–0.736) | 5350 (5102–5511) |
| `sorted` | tantivy | 0.093 (0.090–0.094) | 0.289 (0.264–0.341) | 9557 (9268–9677) |
| `facet` | persia | 0.254 (0.246–0.254) | 0.984 (0.952–1.076) | 3515 (3457–3596) |
| `facet` | tantivy | 0.134 (0.134–0.138) | 0.402 (0.371–0.405) | 6651 (6518–6715) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.060 (0.057–0.069) | 53557 (53240–54145) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.593 (1.578–1.617) | 7.691 (7.491–7.727) | 378 (371–383) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.065 (0.061–0.069) | 70832 (68611–72409) |
| `typo/relaxed` | persia | 0.105 (0.099–0.106) | 0.228 (0.222–0.229) | 9453 (9330–9741) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.051 (0.050–0.051) | 0.158 (0.153–0.163) | 15878 (15817–16224) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.303 (2.281–2.343) | 9.431 (9.351–9.655) | 311 (305–314) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.124 (0.117–0.128) | 22301 (21796–22701) |
| `overconstrained/relaxed` | persia | 0.209 (0.205–0.212) | 0.605 (0.604–0.671) | 4267 (4251–4328) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T0646-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.932 (0.886–0.952) | 6.087 (5.743–6.287) | 785 (758–795) |
| `term` | tantivy | 0.763 (0.611–0.814) | 7.451 (6.859–7.523) | 740 (737–770) |
| `and` | persia | 0.199 (0.191–0.203) | 1.613 (1.468–1.751) | 2740 (2636–2859) |
| `and` | tantivy | 0.094 (0.092–0.100) | 0.757 (0.689–0.890) | 7454 (7162–7772) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.180 (0.175–0.185) | 0.511 (0.440–0.552) | 4873 (4738–4933) |
| `phrase` | persia | 0.367 (0.355–0.381) | 2.157 (1.987–2.371) | 1868 (1845–1907) |
| `phrase` | tantivy | 0.117 (0.111–0.117) | 1.898 (1.871–2.036) | 3302 (3293–3355) |
| `filtered` | persia | 0.218 (0.211–0.226) | 0.523 (0.477–0.589) | 4054 (3945–4285) |
| `filtered` | tantivy | 0.118 (0.117–0.123) | 0.410 (0.397–0.418) | 6994 (6803–7103) |
| `sorted` | persia | 0.176 (0.173–0.179) | 0.760 (0.735–0.790) | 4994 (4948–5133) |
| `sorted` | tantivy | 0.093 (0.089–0.095) | 0.371 (0.362–0.375) | 8982 (8680–9243) |
| `facet` | persia | 0.258 (0.248–0.265) | 0.922 (0.902–1.038) | 3455 (3422–3518) |
| `facet` | tantivy | 0.134 (0.133–0.139) | 0.365 (0.357–0.433) | 6657 (6248–6773) |
| `typo/exact` | persia | 0.022 (0.022–0.024) | 0.113 (0.112–0.117) | 37978 (37046–38754) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.599 (1.589–1.634) | 7.555 (7.447–7.935) | 377 (370–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.063 (0.059–0.068) | 71150 (69534–71967) |
| `typo/relaxed` | persia | 0.104 (0.101–0.114) | 0.206 (0.201–0.229) | 9514 (8943–9749) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.061) | 0.226 (0.206–0.238) | 13563 (13351–13705) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.307 (2.275–2.341) | 9.479 (9.399–9.663) | 310 (305–313) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.035–0.037) | 0.122 (0.115–0.136) | 22610 (21587–22816) |
| `overconstrained/relaxed` | persia | 0.211 (0.200–0.221) | 0.604 (0.592–0.712) | 4308 (4065–4362) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T0646-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16999 (16356–17515) | 57204 (39602–58469) |
| commit p99 ms | 359.68 (341.76–1064.96) | 264.96 (244.74–1598.46) |
| index bytes | 84250720 (84250720–84250720) | 75480978 (75477151–75487970) |
| cold open ms | 27.24 (26.90–28.09) | 13.20 (13.01–13.35) |
| first query after cold open ms | 31.88 (31.31–32.39) | 20.05 (19.86–20.29) |
| peak RSS during load kB | 408640 (404176–411536) | 331588 (302044–350952) |
| peak RSS during queries kB | 146704 (87564–161352) | 323596 (282752–350376) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T0646-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T0646-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.375 (0.345–0.380) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 3: persia: other processes used 0.79 cores on average (limit 0.5)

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
    1.43,
    1.47,
    1.7
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      75.25
    ],
    [
      "k10temp/Tctl",
      78.875
    ]
  ],
  "uptime": "03:46:13 up 13:33,  1 user,  load average: 1.43, 1.47, 1.70",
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

