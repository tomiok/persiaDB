# Go / no-go rules for the persia vs Tantivy comparison

Status: **pre-registered, 2026-11-28, before any measurement.** No timing of this harness existed when this file was
written. Changing a threshold after a run has been seen starts a new decision (BENCHMARKS.md §3.5). The change goes
in a new commit that says why, and the earlier results stay in the record.

Scope: an **internal** decision on whether persia's engine is close enough to Tantivy to continue without a
performance batch. These results are internal, from a single desktop, and are not publishable. They are not a claim
(BENCHMARKS.md §1, §12). Meilisearch rows are reported under the BENCHMARKS.md §4.3 caption and never decide
anything here.

## What is compared

- **Subject:** persia embedded, at the git SHA of the run. **Baseline:** Tantivy embedded, at the exact pin in
  `Cargo.toml` (`=0.27.0`).
- **Decision tier:** `500k`. The `200k` tier is the development tier: its verdict is printed as provisional. The
  `1M` tier, when RAM allows it (README.md), confirms the `500k` result. It does not replace it.
- **Point and spread:** every number is the median over the measured repetitions (at least 5, warm-up discarded),
  printed with its range. A rule compares medians.
- **Warm rows decide.** Cold rows, index size, cold open and peak RSS are reported beside the verdict. They do not
  decide it.

## Rules

A rule is either **go**, **in-between**, or **no-go**. The verdict is the worst rule.

1. **Query p99, core rows.** For each core row, ratio = persia p99 / Tantivy p99.
   - go: ratio ≤ 2.0 on every core row.
   - no-go: ratio ≥ 5.0 on **any** core row.
   - otherwise in-between.
   - A core row that persia does not run (`unsupported`) or that fails cannot be go. It is in-between, and the
     verdict names it.
   - Core rows: `term`, `and`, `phrase`, `filtered`, `sorted`, `facet`.
   - `or` is reported beside the verdict, not decided on. When this protocol was registered, persia's request API
     had no disjunction operator (SPEC §7.1.1: user text was AND), so the row was `unsupported` on persia. Stating
     that before the run kept it from being read as a loss or a win. User text now has an explicit `OR` (ROADMAP
     10.1.70, ADR-0074), and persia runs the row as one OR group of the query words (EQUIVALENCE.md); the row stays
     informational, as registered.
2. **Indexing throughput.** ratio = Tantivy docs/s / persia docs/s over the bulk load (one durable commit per batch
   on both, EQUIVALENCE.md). go: ratio ≤ 2.0, else in-between.
3. **Relevance.** relative drop = (Tantivy nDCG@10 − persia nDCG@10) / Tantivy nDCG@10, on the MS MARCO dev
   (small) qrels. go: drop ≤ 3%, else in-between.
   - Tantivy variant `or`: BM25, query words as a disjunction. This is the standard BM25 baseline, and what
     Tantivy's query parser does by default.
   - persia variant `fill10`: the query text with relaxation filling the 10-hit window (`relax: {"min_results": 10,
     "fill": true}`). persia's user text is AND by default, and AND alone leaves most of the window empty on
     natural-language questions. The relaxation cascade is persia's documented way to rank past AND (SPEC §7.6).
     Without `fill`, persia's top 10 would be judged against a Tantivy top 10 that ranks every document holding any
     query word.
   - Also reported, not decided on: persia `default` (product defaults, `min_results` 1) and Tantivy `and`.
4. **Typo row.** go when all of these are reported for the `typo` row:
   - persia `relaxed`: the relaxation cascade on. It must return relaxed hits, so its zero-result rate is below
     100%. Its precision is reported: the ground-truth document in the top 10.
   - Tantivy `fuzzy`: every query word as a fuzzy term, at the distance persia's L4 uses (1 for 4–7 characters, 2
     for 8 or more), transpositions counted as one edit.
   - Tantivy `plain`: no typo tolerance.

   Each variant's precision and zero-result rate are printed, and so is the persia level that answered. Missing
   any of them is in-between. The rule checks that the row exists and that relaxation returns hits. It is not a
   precision threshold: none was pre-registered.

**Outcome.** Every rule go: **go**. Any no-go: **no-go**. Otherwise: **in-between**, which means a performance batch
with ROADMAP 15.2.7 first (its re-measure of `search_relaxed`), then this protocol again on the same machine and
the same pins except the persia SHA.

**Eligibility.** A results file gets no verdict, only the word *ineligible* and the reasons, when any of these
holds:
- fewer than 5 measured repetitions;
- a correctness pass failed or did not run for persia or Tantivy;
- the driver marked the run ineligible: a repetition set was not quiet before it started (load ≥ 1.0, or a cargo,
  rustc or adapter process running), or the governor was not `performance` (recorded as found, never changed by the
  harness).

`compare verdict <results.json>` applies the block below. It is the only place these numbers are read from.

<!-- decision-rules -->
```toml
schema = 1
subject = "persia"
baseline = "tantivy"
decision_tier = "500k"
core_rows = ["term", "and", "phrase", "filtered", "sorted", "facet"]
informational_rows = ["or"]

[go]
query_p99_max_ratio = 2.0
indexing_throughput_max_ratio = 2.0
ndcg10_max_relative_drop = 0.03

[no_go]
core_query_p99_min_ratio = 5.0

[relevance]
subject_variant = "fill10"
baseline_variant = "or"

[typo]
row = "typo"
subject_variant = "relaxed"
baseline_variants = ["fuzzy", "plain"]

[eligibility]
min_repetitions = 5
```
