# Comparison run `2026-12-07T1323-200k-196c6b18fef0`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-07T1323-200k-196c6b18fef0 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1150 (range 0.1020–0.1220, n=5) ms / tantivy 0.1250 (range 0.1210–0.1290, n=5) ms = 0.920x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3390 (range 0.3350–0.3610, n=5) ms / tantivy 0.2360 (range 0.2310–0.2610, n=5) ms = 1.436x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.1930 (range 1.1690–1.2740, n=5) ms / tantivy 0.9150 (range 0.9040–0.9310, n=5) ms = 1.304x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.4910 (range 0.4820–0.5000, n=5) ms / tantivy 0.4110 (range 0.4050–0.4170, n=5) ms = 1.195x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.6840 (range 0.5580–0.7280, n=5) ms / tantivy 0.2920 (range 0.2760–0.3120, n=5) ms = 2.342x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 0.9310 (range 0.9170–1.0080, n=5) ms / tantivy 0.4060 (range 0.3860–0.4640, n=5) ms = 2.293x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59444.6045 (range 54717.4295–60377.1123, n=5) docs/s / persia 17333.5048 (range 16751.0902–17424.8646, n=5) docs/s = 3.429x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5843–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3800, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-07T1323-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.066 (0.064–0.068) | 0.115 (0.102–0.122) | 15267 (15047–15954) |
| `term` | tantivy | 0.086 (0.085–0.087) | 0.125 (0.121–0.129) | 11684 (11573–11696) |
| `and` | persia | 0.083 (0.083–0.085) | 0.339 (0.335–0.361) | 9770 (9729–9957) |
| `and` | tantivy | 0.080 (0.080–0.082) | 0.236 (0.231–0.261) | 11205 (11068–11237) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.177 (0.176–0.179) | 0.466 (0.449–0.480) | 4985 (4941–5010) |
| `phrase` | persia | 0.121 (0.118–0.122) | 1.193 (1.169–1.274) | 4603 (4559–4697) |
| `phrase` | tantivy | 0.097 (0.096–0.098) | 0.915 (0.904–0.931) | 6350 (6337–6375) |
| `filtered` | persia | 0.207 (0.201–0.211) | 0.491 (0.482–0.500) | 4334 (4280–4473) |
| `filtered` | tantivy | 0.121 (0.120–0.121) | 0.411 (0.405–0.417) | 6973 (6941–7035) |
| `sorted` | persia | 0.169 (0.163–0.172) | 0.684 (0.558–0.728) | 5435 (5289–5572) |
| `sorted` | tantivy | 0.094 (0.093–0.094) | 0.292 (0.276–0.312) | 9385 (9347–9437) |
| `facet` | persia | 0.251 (0.243–0.256) | 0.931 (0.917–1.008) | 3605 (3482–3651) |
| `facet` | tantivy | 0.138 (0.137–0.141) | 0.406 (0.386–0.464) | 6468 (6212–6520) |
| `typo/exact` | persia | 0.016 (0.016–0.016) | 0.055 (0.054–0.065) | 53366 (53281–53613) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.625 (1.618–1.654) | 7.711 (7.659–8.155) | 370 (367–372) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.060–0.075) | 69565 (68903–69765) |
| `typo/relaxed` | persia | 0.102 (0.099–0.104) | 0.226 (0.222–0.230) | 9640 (9498–9863) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.050–0.051) | 0.156 (0.147–0.165) | 16046 (15748–16217) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.349 (2.341–2.359) | 9.631 (9.615–9.695) | 304 (303–305) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.128 (0.124–0.131) | 21849 (21730–21927) |
| `overconstrained/relaxed` | persia | 0.205 (0.197–0.208) | 0.592 (0.585–0.606) | 4333 (4284–4470) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-07T1323-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.910 (0.895–0.961) | 5.983 (5.975–6.051) | 771 (738–795) |
| `term` | tantivy | 0.658 (0.510–0.763) | 7.307 (7.051–7.395) | 764 (758–773) |
| `and` | persia | 0.202 (0.192–0.206) | 1.659 (1.575–1.769) | 2689 (2613–2807) |
| `and` | tantivy | 0.092 (0.089–0.098) | 0.805 (0.604–0.884) | 7127 (7046–8143) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.183 (0.180–0.190) | 0.543 (0.516–0.614) | 4725 (4673–4884) |
| `phrase` | persia | 0.364 (0.357–0.375) | 2.255 (1.981–2.475) | 1867 (1785–1905) |
| `phrase` | tantivy | 0.116 (0.113–0.118) | 1.988 (1.885–2.057) | 3322 (3301–3331) |
| `filtered` | persia | 0.210 (0.205–0.212) | 0.493 (0.476–0.504) | 4279 (4216–4327) |
| `filtered` | tantivy | 0.122 (0.120–0.122) | 0.411 (0.406–0.421) | 6860 (6835–6958) |
| `sorted` | persia | 0.175 (0.169–0.179) | 0.737 (0.721–0.773) | 5163 (5124–5299) |
| `sorted` | tantivy | 0.093 (0.093–0.095) | 0.382 (0.372–0.392) | 8950 (8864–9001) |
| `facet` | persia | 0.257 (0.247–0.259) | 0.918 (0.908–0.988) | 3488 (3390–3623) |
| `facet` | tantivy | 0.138 (0.135–0.142) | 0.405 (0.361–0.471) | 6513 (6038–6644) |
| `typo/exact` | persia | 0.022 (0.022–0.023) | 0.113 (0.112–0.114) | 37945 (37325–38685) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.630 (1.609–1.655) | 7.611 (7.543–7.811) | 371 (366–375) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.060 (0.058–0.069) | 70747 (68408–71052) |
| `typo/relaxed` | persia | 0.104 (0.097–0.109) | 0.202 (0.200–0.226) | 9557 (9132–10178) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.061 (0.059–0.064) | 0.240 (0.225–0.254) | 13396 (13130–13833) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.345 (2.327–2.355) | 9.623 (9.599–9.759) | 303 (303–308) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.044) | 0.132 (0.123–0.172) | 21872 (18545–22099) |
| `overconstrained/relaxed` | persia | 0.205 (0.190–0.208) | 0.588 (0.574–0.762) | 4326 (4137–4580) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-07T1323-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 17334 (16751–17425) | 59445 (54717–60377) |
| commit p99 ms | 344.06 (337.92–369.66) | 241.79 (229.50–273.41) |
| index bytes | 84250720 (84250720–84250720) | 75480906 (75474482–75487398) |
| cold open ms | 26.95 (26.78–34.12) | 13.08 (12.99–13.32) |
| first query after cold open ms | 31.55 (31.23–31.92) | 19.83 (19.65–19.89) |
| peak RSS during load kB | 414084 (405488–417704) | 299268 (286304–346216) |
| peak RSS during queries kB | 153260 (69392–222944) | 303056 (280508–334476) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-07T1323-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6095 (0.6094–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-07T1323-200k-196c6b18fef0`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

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
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "196c6b18fef09aea2f48b0c17173839e9e9c101b",
  "dirty_paths": [],
  "load": [
    1.53,
    1.45,
    1.57
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      68.75
    ],
    [
      "k10temp/Tctl",
      71.25
    ]
  ],
  "uptime": "10:22:38 up 20:10,  1 user,  load average: 1.53, 1.45, 1.57",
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

