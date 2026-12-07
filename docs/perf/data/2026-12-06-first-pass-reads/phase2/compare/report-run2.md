# Comparison run `2026-12-07T0437-200k-10aa49f044fb`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T0437-200k-10aa49f044fb (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1190 (range 0.1180–0.1240, n=5) ms / tantivy 0.1250 (range 0.1220–0.1280, n=5) ms = 0.952x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3350 (range 0.3090–0.3550, n=5) ms / tantivy 0.2310 (range 0.2300–0.2360, n=5) ms = 1.450x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1890 (range 1.1720–1.3490, n=5) ms / tantivy 0.8960 (range 0.8880–0.9420, n=5) ms = 1.327x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.5000 (range 0.4950–0.5130, n=5) ms / tantivy 0.4030 (range 0.4020–0.4140, n=5) ms = 1.241x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6140 (range 0.5940–0.7120, n=5) ms / tantivy 0.2950 (range 0.2930–0.3520, n=5) ms = 2.081x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.0120 (range 0.9850–1.0590, n=5) ms / tantivy 0.3990 (range 0.3770–0.4130, n=5) ms = 2.536x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 55910.5531 (range 48913.2437–56079.1769, n=5) docs/s / persia 17169.0107 (range 16874.2723–17201.0515, n=5) docs/s = 3.256x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3550 (range 0.3400–0.3750, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T0437-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.070 (0.066–0.072) | 0.119 (0.118–0.124) | 14618 (14159–15120) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.125 (0.122–0.128) | 11754 (11689–11809) |
| `and` | persia | 0.082 (0.081–0.086) | 0.335 (0.309–0.355) | 9950 (9507–10358) |
| `and` | tantivy | 0.081 (0.078–0.082) | 0.231 (0.230–0.236) | 11316 (11157–11359) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.174–0.177) | 0.453 (0.444–0.509) | 5032 (5005–5052) |
| `phrase` | persia | 0.124 (0.120–0.130) | 1.189 (1.172–1.349) | 4547 (4334–4670) |
| `phrase` | tantivy | 0.097 (0.095–0.098) | 0.896 (0.888–0.942) | 6380 (6344–6446) |
| `filtered` | persia | 0.214 (0.206–0.217) | 0.500 (0.495–0.513) | 4244 (4176–4391) |
| `filtered` | tantivy | 0.122 (0.119–0.123) | 0.403 (0.402–0.414) | 7011 (6966–7117) |
| `sorted` | persia | 0.180 (0.175–0.185) | 0.614 (0.594–0.712) | 5153 (5046–5261) |
| `sorted` | tantivy | 0.093 (0.093–0.094) | 0.295 (0.293–0.352) | 9389 (9330–9439) |
| `facet` | persia | 0.259 (0.252–0.266) | 1.012 (0.985–1.059) | 3458 (3373–3541) |
| `facet` | tantivy | 0.137 (0.135–0.139) | 0.399 (0.377–0.413) | 6553 (6505–6623) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.055 (0.054–0.064) | 54031 (51985–54823) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.616 (1.604–1.629) | 7.655 (7.615–7.747) | 372 (370–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.061–0.072) | 69721 (69448–70038) |
| `typo/relaxed` | persia | 0.106 (0.101–0.107) | 0.215 (0.214–0.227) | 9344 (9200–9543) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.050–0.052) | 0.156 (0.150–0.161) | 16275 (15914–16618) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.339 (2.313–2.357) | 9.623 (9.559–9.679) | 305 (303–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.038) | 0.126 (0.123–0.132) | 21931 (21703–22114) |
| `overconstrained/relaxed` | persia | 0.208 (0.199–0.212) | 0.580 (0.576–0.608) | 4344 (4275–4494) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T0437-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.603 (0.598–0.641) | 2.277 (2.163–2.627) | 1487 (1344–1521) |
| `term` | tantivy | 0.720 (0.577–0.778) | 7.363 (7.111–7.619) | 741 (719–764) |
| `and` | persia | 0.291 (0.279–0.295) | 1.320 (1.282–1.424) | 2744 (2693–2755) |
| `and` | tantivy | 0.094 (0.092–0.100) | 0.641 (0.498–0.996) | 7578 (6878–8280) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.182 (0.177–0.184) | 0.491 (0.433–0.539) | 4766 (4718–4956) |
| `phrase` | persia | 0.353 (0.345–0.354) | 1.698 (1.647–1.958) | 2115 (2083–2170) |
| `phrase` | tantivy | 0.117 (0.112–0.121) | 2.081 (1.930–2.231) | 3308 (3247–3312) |
| `filtered` | persia | 0.222 (0.220–0.234) | 0.583 (0.567–0.695) | 3805 (3655–3830) |
| `filtered` | tantivy | 0.121 (0.118–0.125) | 0.406 (0.398–0.476) | 6828 (6699–7036) |
| `sorted` | persia | 0.193 (0.183–0.196) | 0.741 (0.721–0.743) | 4584 (4379–4618) |
| `sorted` | tantivy | 0.093 (0.093–0.095) | 0.388 (0.384–0.400) | 8826 (8776–9033) |
| `facet` | persia | 0.268 (0.255–0.275) | 1.121 (1.068–1.245) | 3225 (3106–3354) |
| `facet` | tantivy | 0.139 (0.134–0.142) | 0.365 (0.355–0.423) | 6568 (6285–6629) |
| `typo/exact` | persia | 0.023 (0.022–0.024) | 0.113 (0.108–0.118) | 36859 (36517–38210) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.608 (1.607–1.639) | 7.651 (7.507–7.699) | 374 (368–377) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.060 (0.059–0.067) | 69852 (68000–70224) |
| `typo/relaxed` | persia | 0.107 (0.099–0.121) | 0.215 (0.197–0.236) | 9288 (8369–9928) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.063 (0.060–0.066) | 0.322 (0.316–0.327) | 12581 (12426–12783) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.331 (2.323–2.355) | 9.615 (9.495–9.687) | 306 (303–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.126 (0.122–0.130) | 21864 (21562–22347) |
| `overconstrained/relaxed` | persia | 0.210 (0.205–0.239) | 0.598 (0.586–0.679) | 4302 (3814–4391) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T0437-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17169 (16874–17201) | 55911 (48913–56079) |
| commit p99 ms | 346.37 (337.66–350.21) | 279.04 (261.89–498.43) |
| index bytes | 84250720 (84250720–84250720) | 75481274 (75476869–75490893) |
| cold open ms | 20.56 (20.09–22.52) | 12.83 (12.77–13.03) |
| first query after cold open ms | 25.39 (25.19–25.64) | 19.78 (19.63–20.54) |
| peak RSS during load kB | 410928 (405992–413308) | 293628 (282916–302612) |
| peak RSS during queries kB | 140092 (110420–209672) | 290700 (281528–311444) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T0437-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T0437-200k-10aa49f044fb`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.355 (0.340–0.375) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
    1.72,
    1.37,
    1.64
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      73.5
    ],
    [
      "k10temp/Tctl",
      79.0
    ]
  ],
  "uptime": "01:37:20 up 11:25,  1 user,  load average: 1.72, 1.37, 1.64",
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

