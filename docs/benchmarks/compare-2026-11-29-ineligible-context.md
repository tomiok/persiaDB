# Comparison run 2026-11-29, 200k tier, on the merge-base of performance batch 1

> **INELIGIBLE (governor `schedutil`, root not available this session); this is NOT the 15.2.8 before row; it is
> context.** The 15.2.8 "before" row needs an eligible run (`eligible: true`: the governor `performance`, a quiet
> machine, 5 measured repetitions). This run met every other condition (no `--allow-noisy`, no discarded set, 5
> measured repetitions, both correctness passes green) but the governor, which no one could change this session.
> Internal, single desktop, not publishable (BENCHMARKS.md §1, §12; `benches/compare/README.md`).

| Field | Value |
|---|---|
| Run id | `2026-11-29-200k-a73e04e38fef` |
| persia | `a73e04e38fef3f15e9f705fdcc4da2b9c84312a7` (commit 1 of the batch: docs only; the engine is the merge-base `11f62f3`'s) |
| Tantivy | `=0.27.0` |
| Results file | `benches/compare/results/2026-11-29-200k-a73e04e38fef.json`, SHA-256 `c67802579dd2f6b3998b2f1bc0efbfc23e22ada8aa0ace23fed2ddc47ba81148` (git-ignored; the list below checks the raw files) |
| Command | `cd benches/compare && ./target/release/compare run --tier 200k --engines persia,tantivy` (defaults: 5 repetitions after a discarded warm-up, 5 timed passes, 1 warm-up pass, batches of 10 000) |
| Wall time | 751 s for the whole run (correctness passes, 6 repetitions of both engines) |
| Governor | `schedutil` on every CPU (recorded as found; the reason the run is ineligible) |
| Load before the run | 0.16 (1-minute); no cargo, rustc or adapter process |
| Segments at query time | persia 6 in repetitions 1, 3, 4, 5 and 13 in repetition 2 (its tiered policy decides, SPEC §8.5, and the count depends on when the merges land before the close); Tantivy merged to 6 in every repetition, the count of the correctness pass, which the driver reads once per tier. The first ineligible run had persia at 13 in every repetition, so a run-to-run difference in persia's segment count is one more reason these numbers are context: a follow-up of the harness (ROADMAP 15.1) should pass each repetition's persia count to Tantivy |

What it says, read as context only: the six core rows' p99 ratios are in the same places the first (also
ineligible) run `2026-11-29-200k-d731ea904878` put them (`term` 19.1x against 17.7x, `and` 5.6x, `phrase` 3.5x,
`filtered` 4.4x, `sorted` 8.8x against 7.4x, `facet` 9.6x), persia's `term` p50 is 0.73 ms (0.70 before), and the
relevance, typo and over-constrained numbers repeat to the third decimal. The areas of `docs/perf-batch-roadmap.md`
stay in their order.

## SHA-256 of the results and raw files

`compare sha256 results/2026-11-29-200k-a73e04e38fef.json results/raw/2026-11-29-200k-a73e04e38fef/*`:

```text
c67802579dd2f6b3998b2f1bc0efbfc23e22ada8aa0ace23fed2ddc47ba81148  results/2026-11-29-200k-a73e04e38fef.json
89862b11b15277ef9fd1a35b43a33a4c105173eb91413599a958393f6c13b466  results/raw/2026-11-29-200k-a73e04e38fef/correctness-persia.config.json
15f79416f0687609a95fc548786b8cd3238078ceed59ab3b8a615a48e5c12527  results/raw/2026-11-29-200k-a73e04e38fef/correctness-persia.json
1e21f96e28217ac5dc061e84ab25dfe95d8da9eddcdfd45260becf4e0c0a65e8  results/raw/2026-11-29-200k-a73e04e38fef/correctness-tantivy.config.json
faa7c39e35b0077c2363202ade195099462d90c3634da992a3adaa710dde1b3d  results/raw/2026-11-29-200k-a73e04e38fef/correctness-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep0-try0-persia.config.json
4516843d168773c3d849cd7838e9e520f2faa7cc7351592cde580922b55417fa  results/raw/2026-11-29-200k-a73e04e38fef/rep0-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep0-try0-tantivy.config.json
d3356b382d1f058b3bd5769e92f0cea0ecd1aff4f2b7202c67ac278f735fad7d  results/raw/2026-11-29-200k-a73e04e38fef/rep0-try0-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep1-try0-persia.config.json
7016bae6c66a1ed618866928be2881f7705ff385cb8108dc1ba9c3369669a06e  results/raw/2026-11-29-200k-a73e04e38fef/rep1-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep1-try0-tantivy.config.json
73deabf666d728e07a045ed5795b73d4619206ec8a926d50e953a0ff6ca96c6a  results/raw/2026-11-29-200k-a73e04e38fef/rep1-try0-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep2-try0-persia.config.json
a84391a75b483dd13bd849a0d0737bff8a00393ec780e2175b4e3417eda29cfd  results/raw/2026-11-29-200k-a73e04e38fef/rep2-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep2-try0-tantivy.config.json
bd0aa6df73799153ef5a33954a0f99ea638c365d656fb5022395347b68761f8f  results/raw/2026-11-29-200k-a73e04e38fef/rep2-try0-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep3-try0-persia.config.json
46770fd65b7d8ec7ea02e1e6f74bc94bb47ad7a9321b51cd1f3b7904202a5218  results/raw/2026-11-29-200k-a73e04e38fef/rep3-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep3-try0-tantivy.config.json
7ba3a09bbb3b3c45afa6fa5be14fb6165572b96e279176d7d5954901509b7926  results/raw/2026-11-29-200k-a73e04e38fef/rep3-try0-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep4-try0-persia.config.json
b9df1c319d72d9d26823380434f014de80cb339d31aacbaf577dbc5827848fce  results/raw/2026-11-29-200k-a73e04e38fef/rep4-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep4-try0-tantivy.config.json
cfeb40e7a2c90a6f7400416e7e5a35d24881d3123c3f5a6b89a0624dd74f956e  results/raw/2026-11-29-200k-a73e04e38fef/rep4-try0-tantivy.json
da9f308a6512e87425d9b9a635ec6e5cf3534fe1bdefe50418ae7e8a25183c0b  results/raw/2026-11-29-200k-a73e04e38fef/rep5-try0-persia.config.json
fefed85c7536ad21fc45f19c38638cd795a4e3abcbf5cea7756fb9fdeafe865b  results/raw/2026-11-29-200k-a73e04e38fef/rep5-try0-persia.json
29d396d26d7fe013aff76416eb8df2f2d644b3338eda31f4d35906b9830612d5  results/raw/2026-11-29-200k-a73e04e38fef/rep5-try0-tantivy.config.json
cfa192c9ed8591ab9cb4eb7a783b3cd7b75e2cab6be0b4e8bdc15f62dc5020a8  results/raw/2026-11-29-200k-a73e04e38fef/rep5-try0-tantivy.json
```

## The report (`compare report results/2026-11-29-200k-a73e04e38fef.json`)

# Comparison run `2026-11-29-200k-a73e04e38fef`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-11-29-200k-a73e04e38fef (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [no-go     ] query p99 `term`: persia 2.3450 (range 2.3070–2.4770, n=5) ms / tantivy 0.1230 (range 0.1220–0.1260, n=5) ms = 19.065x (go ≤ 2x, no-go ≥ 5x)
  [no-go     ] query p99 `and`: persia 1.3290 (range 1.2700–1.3710, n=5) ms / tantivy 0.2360 (range 0.2240–0.2460, n=5) ms = 5.631x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `phrase`: persia 3.1610 (range 3.1170–3.2430, n=5) ms / tantivy 0.9010 (range 0.8930–0.9110, n=5) ms = 3.508x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `filtered`: persia 1.7740 (range 1.7580–1.7980, n=5) ms / tantivy 0.4030 (range 0.3950–0.4090, n=5) ms = 4.402x (go ≤ 2x, no-go ≥ 5x)
  [no-go     ] query p99 `sorted`: persia 2.3670 (range 2.2190–2.4170, n=5) ms / tantivy 0.2700 (range 0.2570–0.2900, n=5) ms = 8.767x (go ≤ 2x, no-go ≥ 5x)
  [no-go     ] query p99 `facet`: persia 3.7630 (range 3.6810–3.8150, n=5) ms / tantivy 0.3900 (range 0.3640–0.4080, n=5) ms = 9.649x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 53589.5663 (range 17815.9148–54645.2933, n=5) docs/s / persia 16903.0384 (range 16504.7031–17077.0760, n=5) docs/s = 3.170x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5841–0.5843, n=5) vs tantivy/or 0.6520 (range 0.6519–0.6521, n=5): relative drop 10.38% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3650 (range 0.3400–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: INELIGIBLE (no verdict):
  - governor ["schedutil"], not performance (recorded as found)
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-11-29-200k-a73e04e38fef`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.729 (0.703–0.753) | 2.345 (2.307–2.477) | 1267 (1212–1273) |
| `term` | tantivy | 0.085 (0.084–0.085) | 0.123 (0.122–0.126) | 11861 (11832–11928) |
| `and` | persia | 0.502 (0.482–0.525) | 1.329 (1.270–1.371) | 1776 (1727–1837) |
| `and` | tantivy | 0.080 (0.078–0.081) | 0.236 (0.224–0.246) | 11418 (11111–11450) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.173 (0.170–0.176) | 0.444 (0.435–0.459) | 5093 (5033–5140) |
| `phrase` | persia | 0.677 (0.664–0.685) | 3.161 (3.117–3.243) | 1176 (1155–1211) |
| `phrase` | tantivy | 0.095 (0.094–0.097) | 0.901 (0.893–0.911) | 6445 (6433–6490) |
| `filtered` | persia | 1.019 (1.007–1.025) | 1.774 (1.758–1.798) | 984 (973–1006) |
| `filtered` | tantivy | 0.119 (0.118–0.121) | 0.403 (0.395–0.409) | 7102 (7067–7127) |
| `sorted` | persia | 1.501 (1.474–1.520) | 2.367 (2.219–2.417) | 691 (678–696) |
| `sorted` | tantivy | 0.092 (0.091–0.093) | 0.270 (0.257–0.290) | 9609 (9561–9766) |
| `facet` | persia | 1.764 (1.755–1.779) | 3.763 (3.681–3.815) | 568 (559–570) |
| `facet` | tantivy | 0.135 (0.134–0.137) | 0.390 (0.364–0.408) | 6626 (6569–6724) |
| `typo/exact` | persia | 0.095 (0.094–0.097) | 0.835 (0.785–0.862) | 8779 (8524–9067) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.601 (1.593–1.606) | 7.615 (7.579–7.623) | 376 (374–379) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.013) | 0.065 (0.061–0.067) | 70084 (69644–71186) |
| `typo/relaxed` | persia | 0.873 (0.813–0.917) | 2.579 (2.509–2.773) | 1015 (990–1099) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.197 (0.193–0.205) | 0.846 (0.826–0.882) | 4182 (4043–4286) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.317 (2.293–2.321) | 9.535 (9.447–9.567) | 308 (307–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.037) | 0.130 (0.122–0.137) | 22105 (21919–22282) |
| `overconstrained/relaxed` | persia | 1.033 (0.970–1.089) | 2.022 (1.960–2.249) | 1003 (985–1058) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-11-29-200k-a73e04e38fef`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.728 (0.691–0.825) | 2.251 (2.016–2.505) | 1225 (1104–1295) |
| `term` | tantivy | 0.701 (0.604–0.809) | 7.683 (7.219–7.935) | 728 (711–738) |
| `and` | persia | 0.544 (0.485–0.679) | 1.424 (1.228–1.448) | 1637 (1393–1797) |
| `and` | tantivy | 0.145 (0.140–0.186) | 0.728 (0.728–0.939) | 5093 (4690–5386) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.214 (0.209–0.228) | 0.680 (0.602–0.731) | 3865 (3787–4018) |
| `phrase` | persia | 0.783 (0.735–0.846) | 2.869 (2.627–3.321) | 1074 (1034–1174) |
| `phrase` | tantivy | 0.124 (0.118–0.125) | 2.038 (1.945–2.067) | 3143 (3067–3338) |
| `filtered` | persia | 0.951 (0.845–1.023) | 1.757 (1.691–1.852) | 1043 (959–1122) |
| `filtered` | tantivy | 0.121 (0.115–0.123) | 0.411 (0.395–0.414) | 6902 (6885–7037) |
| `sorted` | persia | 1.521 (1.398–1.532) | 2.163 (2.027–2.221) | 681 (672–721) |
| `sorted` | tantivy | 0.092 (0.090–0.094) | 0.358 (0.352–0.368) | 9088 (9036–9335) |
| `facet` | persia | 1.799 (1.729–2.371) | 3.489 (3.301–4.323) | 564 (433–572) |
| `facet` | tantivy | 0.136 (0.131–0.143) | 0.366 (0.363–0.374) | 6577 (6312–6679) |
| `typo/exact` | persia | 0.112 (0.109–0.142) | 0.742 (0.641–1.026) | 7578 (5845–7851) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.611 (1.599–1.619) | 7.567 (7.511–7.607) | 373 (371–376) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.015) | 0.062 (0.059–0.130) | 69097 (44725–71424) |
| `typo/relaxed` | persia | 0.898 (0.679–0.991) | 2.505 (2.355–2.979) | 1001 (856–1252) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.243 (0.220–0.337) | 0.876 (0.816–1.240) | 3585 (2621–3967) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.313 (2.291–2.335) | 9.559 (9.447–9.607) | 307 (307–311) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.037 (0.037–0.041) | 0.139 (0.124–0.153) | 21890 (19878–22228) |
| `overconstrained/relaxed` | persia | 1.105 (0.962–1.154) | 2.085 (2.025–3.575) | 968 (888–1055) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-11-29-200k-a73e04e38fef`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16903 (16505–17077) | 53590 (17816–54645) |
| commit p99 ms | 343.04 (339.97–421.63) | 293.63 (261.25–5251.07) |
| index bytes | 81739400 (81739400–117463400) | 75488929 (75470224–75492035) |
| cold open ms | 242.67 (221.53–296.74) | 13.27 (12.48–13.61) |
| first query after cold open ms | 1.15 (0.89–1.29) | 19.91 (19.60–20.52) |
| peak RSS during load kB | 354744 (348672–375940) | 331456 (286112–350272) |
| peak RSS during queries kB | 177476 (156252–342772) | 340704 (308736–358744) |

## Relevance (MS MARCO dev small qrels)

Run `2026-11-29-200k-a73e04e38fef`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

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
| tantivy or.mrr10 | 0.6096 (0.6095–0.6097) |
| tantivy or.ndcg10 | 0.6520 (0.6519–0.6521) |
| tantivy or.recall10 | 0.7970 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-11-29-200k-a73e04e38fef`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.365 (0.340–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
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
  "ram_kb": 32805692,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-31-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "a73e04e38fef3f15e9f705fdcc4da2b9c84312a7",
  "load": [
    0.16,
    0.77,
    1.61
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      61.0
    ],
    [
      "k10temp/Tctl",
      66.5
    ]
  ],
  "uptime": "11:18:39 up 78 days, 23:31,  1 user,  load average: 0.16, 0.77, 1.61",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git a73e04e38fef3f15e9f705fdcc4da2b9c84312a7 (path dependency, this checkout)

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
| projection | none | id only, as on every engine |
| memtable / merges / block cache | defaults | SPEC §8.2, §8.5, §10.6 |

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

