# Comparison run 2026-11-30, 200k tier, performance batch 2 head (eligible)

> **Eligible run (`eligible: true`): governor `performance`, quiet machine, no `--allow-noisy`, 5 measured
> repetitions, no discarded set, both correctness passes green.** The closing row of performance batch 2, area 1
> (ROADMAP 15.2.4 revised by 15.2.25, 15.2.23, 15.2.22, 15.2.24; 15.2.26 measured only), read against the batch's
> two earlier eligible rows: `2026-11-30-200k-06ce33c969da` (`docs/benchmarks/compare-2026-11-30-200k-after-15.2.20.md`,
> the row before this batch, the 8 MiB cache) and `2026-11-30-200k-aa2c494eb5bb`
> (`docs/benchmarks/compare-2026-11-30-200k-after-15.2.4.md`, after the first leaf). The same machine, pins, data
> and protocol. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12; `benches/compare/README.md`).
> Nothing here is a product claim.

| Field | Value |
|---|---|
| Run id | `2026-11-30-200k-712183359f18` |
| persia | `712183359f18243a3ba96cf1fa0fd4f6dcc13168` (the batch head; clean tree, no `-dirty`) |
| Tantivy | `=0.27.0` |
| Results file | `benches/compare/results/2026-11-30-200k-712183359f18.json`, SHA-256 `ee765ee21b7bce9a80eaa9e229b45ef471b873af73e2b464db7512cd9189ff47` (git-ignored; the list below checks the raw files) |
| Command | `cd benches/compare && ./target/release/compare run --tier 200k --engines persia,tantivy` (the `just compare 200k` recipe's run line; `persia-cli` and the harness rebuilt at the head), through the session's serialized cargo wrapper, started by a loop that waited for the desktop's other processes to read under 0.35 cores over 60 s (0.13 when it started) |
| Wall time | 498 s (18:32:53 to 18:41:11 local) |
| Governor | `performance` on every CPU (recorded as found; `kernel.perf_event_paranoid` 1, `kptr_restrict` 1: the profiling state, read back, not changed) |
| Load before the run | 0.52 (1-minute); no cargo, rustc or adapter process; the idle Meilisearch container of the earlier runs still up (not an engine of this run) |
| Segments at query time | persia 6 in every repetition; Tantivy merged to 6 in every repetition |
| Discarded sets | none |
| Load outlier | repetition 4, persia: indexing 6 106 docs/s (the others 16 744 to 17 393) with one commit of 1 147 ms (`commit.max_ms`) and an index of 92 864 992 bytes against 81 739 400 in the others (the slow commit's segments merged into another shape); the disturbance check did not fire, the set is kept, the medians are unaffected and that repetition's query rows are within the others' ranges. The third such repetition in four runs on this SATA SSD: noted for 15.2.16 |

## Before → after, warm rows (medians of 5 measured repetitions; Tantivy's row of each run beside it)

| Row | before the batch (`06ce33c`, 8 MiB) p50 / p99 ms | after 15.2.4 (`aa2c494`, 64 MiB) | batch head (`7121833`) | change over the batch | Tantivy (this run) p50 / p99 | ratio before → head (each against its own run's Tantivy row) |
|---|---|---|---|---|---|---|
| `term` | 0.212 (0.206–0.215) / 0.519 (0.504–0.541) | 0.123 / 0.438 | **0.083 (0.082–0.085) / 0.389 (0.379–0.409)** | **−61 % / −25 %** | 0.086 (0.084–0.086) / 0.124 (0.122–0.126) | 2.5x / 4.2x → **0.97x / 3.14x** |
| `and` | 0.294 (0.291–0.302) / 0.739 (0.737–0.753) | 0.103 / 0.446 | **0.088 (0.087–0.089) / 0.398 (0.389–0.406)** | **−70 % / −46 %** | 0.078 (0.077–0.082) / 0.236 (0.234–0.245) | 3.6x / 3.1x → **1.13x / 1.69x** |

From the 15.2.4 row to the head (the pool of four, the calling thread's view, the re-fitted threshold, the term
infos carried: 15.2.23, 15.2.22, 15.2.24): `term` p50 0.123 → 0.083 (−33 %) and p99 0.438 → 0.389 (−11 %); `and`
0.103 → 0.088 (−15 %), 0.446 → 0.398 (−11 %). The other core rows (every one dispatches its views and reads a page):
`phrase` p99 1.426 → 1.430 ms, `filtered` 0.675 → 0.658, `sorted` 1.036 → 0.983, `facet` 1.740 → 1.771 (within
their ranges; their p50s 0.149 → 0.136, 0.266 → 0.223, 0.563 → 0.519, 0.794 → 0.789). The provisional verdict
stays IN-BETWEEN: at p99 `and`, `phrase` and `filtered` are under the 2x go line (1.69x, 1.62x, 1.63x), `term`
3.14x, `sorted` 3.60x and `facet` 4.36x in between; indexing 3.5x and nDCG@10 −10.4 % unchanged.

## Area 1's verdict (ROADMAP 15.2.10's exit: `term` and `and` p50 **and** p99 within 3x of Tantivy, eligible run)

**Not met.** `and` is met on both numbers (p50 1.13x, p99 1.69x). `term` is met at p50 (0.97x: persia's median
`term` query is now faster than Tantivy's on this index) and **not at p99: 3.14x** (0.389 against 0.124 ms; within
3x would be 0.372, 0.017 ms away, outside this run's range of 0.379–0.409). What `term`'s p99 is: the long-list
queries (`df` in the tens of thousands over six views), where a query's cost is the postings walked at 19 ns each
(15.2.19) and the merge of six views' top-k, not a fixed cost: the batch's leaves removed the fixed costs
(the cache misses, the pool's wake-ups, the dictionary reads), which is why the p50 fell 61 % and the p99 25 %.
DECISION.md's 2x go line is untouched. 15.2.8's note is not updated: the exit is not met.

## SHA-256 of the results and raw files

`compare sha256 results/2026-11-30-200k-712183359f18.json results/raw/2026-11-30-200k-712183359f18/*`:

```text
ee765ee21b7bce9a80eaa9e229b45ef471b873af73e2b464db7512cd9189ff47  results/2026-11-30-200k-712183359f18.json
d4cf3bd303886730f25a4b3455c127ca5efa01a1fe74fe8fb2451ae01ab7476b  results/raw/2026-11-30-200k-712183359f18/correctness-persia.config.json
d324362296e128e64bb852682454cf0c9d10e95af90302cca3c546c863c7da31  results/raw/2026-11-30-200k-712183359f18/correctness-persia.json
2526b287f06659554c26fdfea990791463fbdbf09a3cce8f1b318bcd17419c77  results/raw/2026-11-30-200k-712183359f18/correctness-tantivy.config.json
b4fe561c2622516b2b7c6d5be3858965446bf254b5af58ad2b5ec5e678b5cef8  results/raw/2026-11-30-200k-712183359f18/correctness-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep0-try0-persia.config.json
d6db6c6c1e9f25238470ae48173704c4411d1f2326d183667bb8a9e4f9805915  results/raw/2026-11-30-200k-712183359f18/rep0-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep0-try0-tantivy.config.json
91aee8e3b75decf222087242f11aa09d35732828591812aad5c75e113c2a82ac  results/raw/2026-11-30-200k-712183359f18/rep0-try0-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep1-try0-persia.config.json
df192d449050b0050e62607d514344b35fba339253fa4fd4cd860dc67d9f4de4  results/raw/2026-11-30-200k-712183359f18/rep1-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep1-try0-tantivy.config.json
2629e3453977c428565bc4b4e6085d02c0f2a77ef1e9de749cdd77b53f569dd8  results/raw/2026-11-30-200k-712183359f18/rep1-try0-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep2-try0-persia.config.json
5afa42921787e4990c22bf0b32c4e3d21513b1f6aa6daccab2152576f71e7313  results/raw/2026-11-30-200k-712183359f18/rep2-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep2-try0-tantivy.config.json
c77d7439de600b358cf70200623f8ba02b56813a06264c1c8fa7e51e19d6ef79  results/raw/2026-11-30-200k-712183359f18/rep2-try0-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep3-try0-persia.config.json
2a433e054fd9b3dc307b3ba51c020b1d18965fa99fb14b05bae00527fec4327c  results/raw/2026-11-30-200k-712183359f18/rep3-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep3-try0-tantivy.config.json
e2d31c5c6c1d058abeb831f9e312fbddaab2734765dfd7d2299a3a835a902e7d  results/raw/2026-11-30-200k-712183359f18/rep3-try0-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep4-try0-persia.config.json
4a3239c1d75cfb9da37ab0753fed3b9905b1a9d4f8f9a3dd757b722773b52f14  results/raw/2026-11-30-200k-712183359f18/rep4-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep4-try0-tantivy.config.json
7df4f42e8ca9faa3634add90c92ce3b6b14eacb4b7b1fbfb404a32a32e5ea171  results/raw/2026-11-30-200k-712183359f18/rep4-try0-tantivy.json
03d0090f18005a687cbccc1c0e3b8d8a3a7f70338958d0c602be9358d5457b1b  results/raw/2026-11-30-200k-712183359f18/rep5-try0-persia.config.json
64b531b779cc7e61b24b34a1ce0f0159a3b0b68a358e29dbb4c0005b1d4eba89  results/raw/2026-11-30-200k-712183359f18/rep5-try0-persia.json
30c7134956e8622695a70cf6b2fbfe8270db996b6cfad54928a653bcf572e948  results/raw/2026-11-30-200k-712183359f18/rep5-try0-tantivy.config.json
a5573f4e1b4599c80443adf5425e35cb2f6b507a9981018d818c5fc227f98878  results/raw/2026-11-30-200k-712183359f18/rep5-try0-tantivy.json
```

## The report (`compare report results/2026-11-30-200k-712183359f18.json`)

# Comparison run `2026-11-30-200k-712183359f18`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-11-30-200k-712183359f18 (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [in-between] query p99 `term`: persia 0.3890 (range 0.3790–0.4090, n=5) ms / tantivy 0.1240 (range 0.1220–0.1260, n=5) ms = 3.137x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `and`: persia 0.3980 (range 0.3890–0.4060, n=5) ms / tantivy 0.2360 (range 0.2340–0.2450, n=5) ms = 1.686x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.4300 (range 1.3870–1.5020, n=5) ms / tantivy 0.8830 (range 0.8790–0.8980, n=5) ms = 1.619x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `filtered`: persia 0.6580 (range 0.6570–0.6660, n=5) ms / tantivy 0.4050 (range 0.4020–0.4100, n=5) ms = 1.625x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 0.9830 (range 0.9310–1.0130, n=5) ms / tantivy 0.2730 (range 0.2700–0.2910, n=5) ms = 3.601x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `facet`: persia 1.7710 (range 1.5920–1.7860, n=5) ms / tantivy 0.4060 (range 0.3740–0.4140, n=5) ms = 4.362x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 59077.9018 (range 55231.2696–59729.8097, n=5) docs/s / persia 16814.3645 (range 6106.6024–17393.6359, n=5) docs/s = 3.514x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6520–0.6521, n=5): relative drop 10.39% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3600 (range 0.3450–0.3700, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: IN-BETWEEN — performance batch (ROADMAP 15.2.7 first), then re-measure
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-11-30-200k-712183359f18`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.083 (0.082–0.085) | 0.389 (0.379–0.409) | 9540 (9372–9729) |
| `term` | tantivy | 0.086 (0.084–0.086) | 0.124 (0.122–0.126) | 11834 (11759–11942) |
| `and` | persia | 0.088 (0.087–0.089) | 0.398 (0.389–0.406) | 8915 (8806–9091) |
| `and` | tantivy | 0.078 (0.077–0.082) | 0.236 (0.234–0.245) | 11370 (11272–11385) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.175 (0.171–0.177) | 0.449 (0.441–0.494) | 5057 (5044–5079) |
| `phrase` | persia | 0.136 (0.133–0.137) | 1.430 (1.387–1.502) | 4051 (4019–4109) |
| `phrase` | tantivy | 0.096 (0.095–0.098) | 0.883 (0.879–0.898) | 6433 (6397–6487) |
| `filtered` | persia | 0.223 (0.218–0.226) | 0.658 (0.657–0.666) | 3847 (3823–3951) |
| `filtered` | tantivy | 0.121 (0.118–0.122) | 0.405 (0.402–0.410) | 7039 (6906–7114) |
| `sorted` | persia | 0.519 (0.514–0.535) | 0.983 (0.931–1.013) | 1934 (1884–1947) |
| `sorted` | tantivy | 0.092 (0.091–0.093) | 0.273 (0.270–0.291) | 9551 (9525–9608) |
| `facet` | persia | 0.789 (0.771–0.794) | 1.771 (1.592–1.786) | 1294 (1288–1333) |
| `facet` | tantivy | 0.136 (0.134–0.138) | 0.406 (0.374–0.414) | 6511 (6486–6626) |
| `typo/exact` | persia | 0.015 (0.015–0.015) | 0.062 (0.057–0.111) | 56543 (55876–57572) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.612 (1.606–1.622) | 7.675 (7.571–7.739) | 373 (372–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.012–0.013) | 0.064 (0.060–0.067) | 71106 (70095–71148) |
| `typo/relaxed` | persia | 0.122 (0.117–0.124) | 0.436 (0.432–0.449) | 6702 (6639–6884) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.050 (0.049–0.052) | 0.187 (0.181–0.221) | 15635 (15179–15688) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.335 (2.315–2.337) | 9.607 (9.535–9.631) | 305 (305–309) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.036–0.037) | 0.129 (0.123–0.132) | 22132 (22049–22411) |
| `overconstrained/relaxed` | persia | 0.212 (0.205–0.214) | 0.717 (0.689–0.775) | 4058 (3972–4100) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-11-30-200k-712183359f18`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.132 (0.127–0.139) | 0.485 (0.476–0.603) | 6245 (6144–6436) |
| `term` | tantivy | 0.709 (0.618–0.770) | 7.219 (6.927–7.799) | 747 (744–764) |
| `and` | persia | 0.129 (0.110–0.133) | 0.409 (0.397–0.427) | 6732 (6723–7425) |
| `and` | tantivy | 0.089 (0.087–0.091) | 0.691 (0.453–0.995) | 7524 (6736–8401) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.181 (0.176–0.182) | 0.520 (0.449–0.582) | 4831 (4744–4873) |
| `phrase` | persia | 0.165 (0.150–0.175) | 1.288 (1.159–1.510) | 3739 (3486–3806) |
| `phrase` | tantivy | 0.113 (0.111–0.117) | 1.944 (1.861–1.997) | 3336 (3294–3384) |
| `filtered` | persia | 0.235 (0.224–0.240) | 0.653 (0.643–0.656) | 3709 (3604–3845) |
| `filtered` | tantivy | 0.119 (0.118–0.123) | 0.411 (0.396–0.416) | 6946 (6731–7017) |
| `sorted` | persia | 0.530 (0.523–0.540) | 0.949 (0.942–0.995) | 1892 (1857–1905) |
| `sorted` | tantivy | 0.093 (0.091–0.095) | 0.375 (0.357–0.382) | 9041 (8956–9164) |
| `facet` | persia | 0.795 (0.759–0.802) | 1.698 (1.567–1.736) | 1282 (1277–1349) |
| `facet` | tantivy | 0.137 (0.134–0.142) | 0.405 (0.366–0.452) | 6443 (6323–6698) |
| `typo/exact` | persia | 0.021 (0.020–0.022) | 0.063 (0.062–0.066) | 41339 (39753–42180) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.612 (1.585–1.622) | 7.539 (7.519–7.659) | 374 (370–378) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.012 (0.012–0.013) | 0.062 (0.058–0.087) | 71108 (66245–71477) |
| `typo/relaxed` | persia | 0.124 (0.121–0.129) | 0.540 (0.432–0.551) | 6687 (6552–6746) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.060 (0.058–0.061) | 0.238 (0.226–0.269) | 13570 (13462–13960) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.325 (2.297–2.341) | 9.583 (9.535–9.687) | 305 (304–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.036 (0.036–0.037) | 0.127 (0.122–0.137) | 22145 (21915–22616) |
| `overconstrained/relaxed` | persia | 0.211 (0.208–0.214) | 0.621 (0.597–0.823) | 4073 (4064–4124) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-11-30-200k-712183359f18`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16814 (6107–17394) | 59078 (55231–59730) |
| commit p99 ms | 341.50 (333.82–1146.88) | 231.42 (208.51–299.01) |
| index bytes | 81739400 (81739400–92864992) | 75485234 (75483256–75489498) |
| cold open ms | 205.86 (194.50–246.19) | 13.10 (12.82–13.34) |
| first query after cold open ms | 0.71 (0.70–0.72) | 19.75 (19.65–20.29) |
| peak RSS during load kB | 401936 (395428–412016) | 310740 (290516–314760) |
| peak RSS during queries kB | 147072 (146880–150668) | 306316 (290800–340300) |

## Relevance (MS MARCO dev small qrels)

Run `2026-11-30-200k-712183359f18`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.ndcg10 | 0.6520 (0.6520–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-11-30-200k-712183359f18`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.012 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.360 (0.345–0.370) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

None.

## Pins and environment

- corpus `data/msmarco/200k/corpus.jsonl` sha256 `81f689385e7ee56c7f3becf513dad5b3b87736c31d535b1101e6c0a34511e3ef` (200000 documents)
- queries `data/msmarco/200k/queries-1.jsonl` sha256 `f2dea26d7accf3116fa13287d3f1d8025ce2bfd41c08bc2467ce21e20f86b2b4` (seed Some(1))
- relevance `data/msmarco/200k/relevance.jsonl` sha256 `034cac43247a0bca36c767a5aa736cf9632cb4f2ed97569dd8e206813359e1d0`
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
  "git_sha": "712183359f18243a3ba96cf1fa0fd4f6dcc13168",
  "load": [
    0.52,
    0.74,
    1.48
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      64.5
    ],
    [
      "k10temp/Tctl",
      61.5
    ]
  ],
  "uptime": "18:32:53 up 80 days,  6:46,  1 user,  load average: 0.52, 0.74, 1.48",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 712183359f18243a3ba96cf1fa0fd4f6dcc13168 (path dependency, this checkout)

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

