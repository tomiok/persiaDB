# Comparison run `2026-12-06T1938-200k-9c0dfa1f7722`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-06T1938-200k-9c0dfa1f7722 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [go        ] query p99 `term`: persia 0.1510 (range 0.1420–0.2440, n=5) ms / tantivy 0.1220 (range 0.1210–0.1240, n=5) ms = 1.238x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `and`: persia 0.5090 (range 0.4860–0.6340, n=5) ms / tantivy 0.2340 (range 0.2280–0.2520, n=5) ms = 2.175x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `phrase`: persia 2.0330 (range 1.7440–2.4950, n=5) ms / tantivy 0.8970 (range 0.8670–0.9120, n=5) ms = 2.266x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.7440 (range 0.6830–1.0560, n=5) ms / tantivy 0.4060 (range 0.3940–0.4100, n=5) ms = 1.833x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.9420 (range 0.7440–1.1100, n=5) ms / tantivy 0.2750 (range 0.2710–0.2860, n=5) ms = 3.425x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.6270 (range 1.3310–1.9000, n=5) ms / tantivy 0.4000 (range 0.3730–0.4120, n=5) ms = 4.067x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 51860.7739 (range 49536.5044–54190.6250, n=5) docs/s / persia 16603.0700 (range 4245.2303–16904.1197, n=5) docs/s = 3.124x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6522, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3700 (range 0.3300–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: INELIGIBLE (no verdict):
  - governor ["schedutil"], not performance (recorded as found)
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-06T1938-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.070 (0.067–0.149) | 0.151 (0.142–0.244) | 13303 (6782–13945) |
| `term` | tantivy | 0.085 (0.085–0.088) | 0.122 (0.121–0.124) | 11816 (11599–11913) |
| `and` | persia | 0.080 (0.079–0.181) | 0.509 (0.486–0.634) | 8663 (4821–8943) |
| `and` | tantivy | 0.080 (0.080–0.083) | 0.234 (0.228–0.252) | 11341 (11124–11478) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.174–0.178) | 0.450 (0.434–0.466) | 5052 (4988–5105) |
| `phrase` | persia | 0.122 (0.120–0.271) | 2.033 (1.744–2.495) | 3316 (2262–3711) |
| `phrase` | tantivy | 0.097 (0.094–0.098) | 0.897 (0.867–0.912) | 6412 (6368–6511) |
| `filtered` | persia | 0.332 (0.287–0.412) | 0.744 (0.683–1.056) | 2771 (2187–3229) |
| `filtered` | tantivy | 0.119 (0.117–0.121) | 0.406 (0.394–0.410) | 7034 (7007–7181) |
| `sorted` | persia | 0.202 (0.177–0.335) | 0.942 (0.744–1.110) | 3881 (2759–4732) |
| `sorted` | tantivy | 0.092 (0.091–0.093) | 0.275 (0.271–0.286) | 9548 (9451–9657) |
| `facet` | persia | 0.316 (0.254–0.495) | 1.627 (1.331–1.900) | 2457 (1765–3191) |
| `facet` | tantivy | 0.135 (0.133–0.137) | 0.400 (0.373–0.412) | 6595 (6512–6668) |
| `typo/exact` | persia | 0.015 (0.015–0.042) | 0.057 (0.053–0.164) | 56278 (22130–58363) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.613 (1.581–1.620) | 7.643 (7.543–7.671) | 373 (372–381) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.066 (0.057–0.070) | 70094 (69225–72005) |
| `typo/relaxed` | persia | 0.117 (0.110–0.194) | 0.323 (0.287–0.404) | 8651 (5152–9058) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.048 (0.047–0.119) | 0.209 (0.171–0.295) | 15992 (7565–16598) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.331 (2.285–2.343) | 9.591 (9.423–9.623) | 306 (305–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.128 (0.123–0.134) | 22062 (21709–22473) |
| `overconstrained/relaxed` | persia | 0.278 (0.243–0.373) | 0.995 (0.967–1.254) | 3059 (2304–3454) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-06T1938-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.132 (0.125–0.196) | 0.306 (0.273–0.459) | 7087 (4509–7355) |
| `term` | tantivy | 0.736 (0.588–0.881) | 7.555 (7.411–7.799) | 729 (720–742) |
| `and` | persia | 0.133 (0.104–0.176) | 0.571 (0.523–0.585) | 5838 (4810–7101) |
| `and` | tantivy | 0.145 (0.129–0.180) | 0.785 (0.731–0.844) | 5165 (4575–6031) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.210 (0.188–0.224) | 0.607 (0.596–0.648) | 4039 (3807–4446) |
| `phrase` | persia | 0.174 (0.137–0.256) | 2.105 (1.571–2.435) | 2841 (2367–3411) |
| `phrase` | tantivy | 0.118 (0.115–0.127) | 2.019 (1.921–2.787) | 3259 (3163–3335) |
| `filtered` | persia | 0.359 (0.231–0.399) | 0.750 (0.550–0.884) | 2547 (2317–3856) |
| `filtered` | tantivy | 0.121 (0.119–0.124) | 0.409 (0.396–0.421) | 6915 (6814–7011) |
| `sorted` | persia | 0.209 (0.178–0.341) | 0.820 (0.578–1.002) | 4091 (2667–5048) |
| `sorted` | tantivy | 0.092 (0.091–0.094) | 0.369 (0.360–0.376) | 9033 (8941–9138) |
| `facet` | persia | 0.301 (0.256–0.476) | 1.465 (1.081–1.646) | 2646 (1874–3207) |
| `facet` | tantivy | 0.135 (0.132–0.137) | 0.370 (0.363–0.399) | 6607 (6471–6690) |
| `typo/exact` | persia | 0.021 (0.020–0.034) | 0.059 (0.058–0.088) | 41824 (25512–42553) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.627 (1.583–1.628) | 7.607 (7.471–7.635) | 371 (370–380) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.012 (0.012–0.013) | 0.064 (0.055–0.078) | 70618 (68941–72577) |
| `typo/relaxed` | persia | 0.123 (0.117–0.167) | 0.318 (0.306–0.374) | 8330 (5982–8808) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.058 (0.056–0.115) | 0.214 (0.201–0.240) | 14168 (8343–14478) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.337 (2.293–2.341) | 9.671 (9.503–9.711) | 306 (304–312) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.128 (0.119–0.141) | 22119 (21931–22552) |
| `overconstrained/relaxed` | persia | 0.287 (0.260–0.356) | 1.038 (0.987–1.087) | 2992 (2439–3321) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-06T1938-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16603 (4245–16904) | 51861 (49537–54191) |
| commit p99 ms | 346.11 (344.32–1453.06) | 312.83 (294.14–331.77) |
| index bytes | 84250720 (84250720–131511240) | 75481923 (75478504–75487059) |
| cold open ms | 155.60 (153.51–237.42) | 13.22 (13.07–13.46) |
| first query after cold open ms | 33.65 (32.53–43.18) | 19.95 (19.11–20.01) |
| peak RSS during load kB | 409744 (402440–413776) | 313628 (312332–320852) |
| peak RSS during queries kB | 230372 (148376–334492) | 315392 (289996–324012) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-06T1938-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5132–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5470–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5841–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6096 (0.6095–0.6098) |
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-06T1938-200k-9c0dfa1f7722`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.370 (0.330–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
- eligible: false ["governor [\"schedutil\"], not performance (recorded as found)"]

```json
{
  "label": "internal, single desktop, not publishable",
  "cpu_model": "AMD Ryzen 5 3600 6-Core Processor",
  "cpu_topology": "1 socket(s) x 6 core(s) x 2 thread(s) = 12 logical",
  "cores": 6,
  "threads": 12,
  "cpu_mhz": "min 2200.0000 max 4208.2031",
  "governor": [
    "schedutil"
  ],
  "turbo": "cpufreq/boost=1",
  "smt": "on",
  "ram_kb": 32805640,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-44-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "9c0dfa1f7722789b4df28ebe93229c76cdadbebf",
  "dirty_paths": [],
  "load": [
    1.03,
    1.29,
    1.64
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      68.25
    ],
    [
      "k10temp/Tctl",
      77.75
    ]
  ],
  "uptime": "16:38:33 up  2:26,  1 user,  load average: 1.03, 1.29, 1.64",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 9c0dfa1f7722789b4df28ebe93229c76cdadbebf (path dependency, this checkout)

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

