# Comparison run `2026-12-07T0421-200k-10aa49f044fb`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T0421-200k-10aa49f044fb (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1150 (range 0.1110–0.1250, n=5) ms / tantivy 0.1260 (range 0.1240–0.1270, n=5) ms = 0.913x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3220 (range 0.3190–0.3430, n=5) ms / tantivy 0.2420 (range 0.2330–0.2530, n=5) ms = 1.331x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1990 (range 1.1470–1.3620, n=5) ms / tantivy 0.9070 (range 0.8920–0.9350, n=5) ms = 1.322x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4920 (range 0.4820–0.5090, n=5) ms / tantivy 0.4080 (range 0.4010–0.4120, n=5) ms = 1.206x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.5850 (range 0.5650–0.7380, n=5) ms / tantivy 0.2920 (range 0.2880–0.3160, n=5) ms = 2.003x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0060 (range 0.9300–1.0860, n=5) ms / tantivy 0.4070 (range 0.3980–0.4310, n=5) ms = 2.472x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 56710.0214 (range 51210.6624–60383.3292, n=5) docs/s / persia 17235.7304 (range 4976.3525–17853.0566, n=5) docs/s = 3.290x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3750 (range 0.3600–0.3950, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T0421-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.068 (0.067–0.070) | 0.115 (0.111–0.125) | 14978 (14371–15115) |
| `term` | tantivy | 0.086 (0.086–0.087) | 0.126 (0.124–0.127) | 11723 (11640–11793) |
| `and` | persia | 0.081 (0.080–0.082) | 0.322 (0.319–0.343) | 10142 (9984–10186) |
| `and` | tantivy | 0.081 (0.079–0.083) | 0.242 (0.233–0.253) | 11233 (11077–11282) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.175–0.181) | 0.460 (0.447–0.467) | 5016 (4991–5049) |
| `phrase` | persia | 0.121 (0.120–0.122) | 1.199 (1.147–1.362) | 4590 (4538–4638) |
| `phrase` | tantivy | 0.096 (0.095–0.098) | 0.907 (0.892–0.935) | 6391 (6349–6409) |
| `filtered` | persia | 0.208 (0.207–0.211) | 0.492 (0.482–0.509) | 4346 (4282–4374) |
| `filtered` | tantivy | 0.121 (0.121–0.124) | 0.408 (0.401–0.412) | 7021 (6930–7049) |
| `sorted` | persia | 0.178 (0.177–0.179) | 0.585 (0.565–0.738) | 5220 (5201–5245) |
| `sorted` | tantivy | 0.094 (0.093–0.095) | 0.292 (0.288–0.316) | 9361 (9348–9404) |
| `facet` | persia | 0.255 (0.252–0.257) | 1.006 (0.930–1.086) | 3511 (3474–3524) |
| `facet` | tantivy | 0.138 (0.135–0.140) | 0.407 (0.398–0.431) | 6525 (6374–6598) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.061 (0.056–0.062) | 54247 (54018–55205) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.618 (1.611–1.635) | 7.715 (7.675–7.727) | 371 (369–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.071 (0.068–0.073) | 69888 (69068–70064) |
| `typo/relaxed` | persia | 0.104 (0.103–0.105) | 0.225 (0.209–0.229) | 9572 (9354–9621) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.049 (0.048–0.050) | 0.153 (0.151–0.155) | 16597 (16393–16828) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.355 (2.333–2.369) | 9.687 (9.599–9.711) | 302 (302–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.125 (0.124–0.138) | 21953 (21667–22085) |
| `overconstrained/relaxed` | persia | 0.206 (0.199–0.207) | 0.572 (0.566–0.581) | 4388 (4364–4475) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T0421-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.603 (0.593–0.623) | 2.315 (2.211–2.333) | 1458 (1452–1498) |
| `term` | tantivy | 0.760 (0.596–0.766) | 7.499 (6.091–7.739) | 747 (740–747) |
| `and` | persia | 0.284 (0.273–0.300) | 1.323 (1.231–1.448) | 2742 (2597–2795) |
| `and` | tantivy | 0.095 (0.088–0.108) | 0.735 (0.675–0.750) | 7557 (6870–7767) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.182 (0.179–0.190) | 0.541 (0.530–0.626) | 4728 (4623–4825) |
| `phrase` | persia | 0.342 (0.333–0.359) | 1.789 (1.753–1.962) | 2176 (2069–2180) |
| `phrase` | tantivy | 0.118 (0.112–0.120) | 1.939 (1.895–2.285) | 3280 (3241–3347) |
| `filtered` | persia | 0.218 (0.216–0.243) | 0.599 (0.570–0.669) | 3876 (3561–3916) |
| `filtered` | tantivy | 0.121 (0.120–0.124) | 0.410 (0.396–0.413) | 6845 (6808–7021) |
| `sorted` | persia | 0.188 (0.186–0.192) | 0.734 (0.731–0.741) | 4655 (4524–4696) |
| `sorted` | tantivy | 0.094 (0.093–0.094) | 0.378 (0.376–0.398) | 8888 (8861–8933) |
| `facet` | persia | 0.269 (0.266–0.275) | 1.107 (1.100–1.278) | 3223 (3085–3275) |
| `facet` | tantivy | 0.137 (0.134–0.144) | 0.370 (0.362–0.414) | 6553 (6328–6627) |
| `typo/exact` | persia | 0.022 (0.022–0.023) | 0.110 (0.108–0.114) | 37443 (37400–37924) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.622 (1.606–1.647) | 7.699 (7.551–7.807) | 370 (366–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.067 (0.061–0.071) | 69725 (68361–70409) |
| `typo/relaxed` | persia | 0.106 (0.104–0.119) | 0.214 (0.206–0.235) | 9435 (8551–9585) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.060–0.062) | 0.328 (0.313–0.335) | 12661 (12580–12915) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.321 (2.307–2.365) | 9.639 (9.535–9.775) | 307 (301–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.124 (0.120–0.143) | 21955 (21274–22397) |
| `overconstrained/relaxed` | persia | 0.212 (0.204–0.227) | 0.582 (0.563–0.631) | 4361 (4039–4420) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T0421-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17236 (4976–17853) | 56710 (51211–60383) |
| commit p99 ms | 344.83 (329.73–1390.59) | 281.34 (237.95–756.22) |
| index bytes | 84250720 (84250720–84250720) | 75485334 (75481342–75489589) |
| cold open ms | 20.61 (20.56–21.21) | 12.85 (12.73–13.06) |
| first query after cold open ms | 25.40 (25.25–26.13) | 19.94 (19.78–21.29) |
| peak RSS during load kB | 406784 (403444–427484) | 305904 (279868–318028) |
| peak RSS during queries kB | 170316 (94772–177296) | 309808 (281956–329004) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T0421-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6096) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T0421-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.375 (0.360–0.395) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "git_sha": "10aa49f044fb8d981199c5945309e817bbc4bca9",
  "dirty_paths": [],
  "load": [
    1.99,
    2.25,
    2.36
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      79.5
    ],
    [
      "k10temp/Tctl",
      83.0
    ]
  ],
  "uptime": "01:20:32 up 11:08,  1 user,  load average: 1.99, 2.25, 2.36",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 10aa49f044fb8d981199c5945309e817bbc4bca9 (path dependency, this checkout)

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

