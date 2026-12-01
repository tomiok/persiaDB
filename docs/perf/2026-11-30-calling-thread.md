# Fix: the threshold re-fitted and one view on the calling thread (ROADMAP 15.2.22)

Status: fix with its before/after, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12).
Every number names its bench id and head; nothing here is a product claim. Follows `docs/perf/2026-11-30-root-profile.md`
cost 2's latency part (the calling thread, a non-worker, slept on rayon's latch while the workers ran, 33
context switches per `term` query) and its actionable 3 (the 1 500-posting threshold of ROADMAP 15.2.10 was fitted
at 59 ns per posting, before 15.2.19's block scoring), and `docs/perf/2026-11-30-pool.md` (the shared pool of 4,
ROADMAP 15.2.23, the head this leaf's before rows were taken at: `061d8d5`).

## 1. The change

`Execution::run` (`crates/persia-engine/src/db/exec.rs`), under `Threads::Global` with a search dispatched (its
estimated work at or above the threshold, or none): the calling thread takes the first view itself and the pool
runs the rest, through the pool's `in_place_scope` (the body runs on the calling thread, the spawned job on the
pool, where `par_iter` splits the remaining views among the workers; the scope waits for the job). The results
keep view order, so the hits, scores bit for bit, are what they were when every view ran on the pool: a shared
threshold depends on which views finished (SPEC §7.3), never on which thread ran them. `Threads::Current` and an
own pool (`Threads::Pool`) are unchanged. SPEC §7.3 gains one sentence. `CALLING_THREAD_WORK` goes from 1 500 to
**2 000** postings, from the fit below.

Tests (`db::exec::tests`): `cheap_work_runs_on_the_calling_thread_under_the_global_pool` pins that a dispatched
search under the shared pool runs its first view on the calling thread and the others on threads that are not it,
and every view on the pool's threads under an own pool; `a_cheap_search_runs_its_views_on_the_calling_thread_and_a_long_one_on_the_pool`
counts the views a two-segment search ran on the caller (2 below the threshold, 1 dispatched under the shared
pool, 0 on an own pool); `the_shared_pool_has_four_threads_named_after_the_engine` expects one of six views on the
test's thread and five on `persia-search-N`. Mutation check: see §4.

## 2. The re-fit (`search_fixed_cost_fit`, criterion, the 50 000-document, 13-segment fixture, means)

The bench's `global` column is redirected to the calling thread below the threshold, so the two columns meet there
by construction. For the fit the threshold was set to 0 in a scratch build (not committed: `/tmp/persia-wave8/l4-fit0.log`),
so `global` dispatches every row, with the first view on the calling thread (this leaf's change in place) and the
rest on the shared pool of 4. `current` is the calling thread alone. The `df` of each word is printed by the bench.

| word | `df` (estimated work) | calling thread µs | pool µs (threshold off) | pool − calling |
|---|---|---|---|---|
| `w199` | 27 (40) | 27.7 | 58.2 | +30.5 |
| `w195` | 225 | 42.3 | 72.0 | +29.7 |
| `w190` | 415 | 44.1 | 70.7 | +26.6 |
| `w185` | 731 | 58.6 | 70.7 | +12.1 |
| `w180` | 974 | 59.0 | 72.7 | +13.7 |
| `w170` | 1 417 | 69.5 | 75.0 | +5.5 |
| `w150` | 2 391 | 88.9 | 84.3 | **−4.6** |
| `w100` | 4 603 | 135.9 | 95.5 | **−40.4** |
| `or10_rare` | ten rarest words as one disjunction (2 450) | 394.1 | 290.3 | −103.8 |

The calling thread reads 28 µs plus about **23.6 ns per posting** ((135.9 − 27.7) / (4 603 − 27)); the pool about
**30 µs of dispatch** over the calling thread at `df` 27 (58.2 − 27.7; the first fit, before 15.2.19 and
15.2.23, read 60 µs: 92 against 31) plus about 8.2 ns per posting ((95.5 − 58.2) / 4 576; 13 views over 4 threads
and the caller). The lines cross between `w170` (the caller wins by 5.5 µs at 1 417) and `w150` (the pool wins by
4.6 at 2 391), by linear interpolation near **1 950 postings**: the threshold is 2 000. The first fit's crossing
was near 1 560 at 59 ns per posting: block scoring cut the per-posting cost on the calling thread by 2.5x, and
this leaf's change cut the dispatch by half, which is why the crossing moved less than the per-posting cost did.
On the 200k tier's `term` row the median query's `df` is 1 850 (`docs/perf/2026-11-30-pool.md` §1), so the median
query now runs on the calling thread and the upper half dispatches; of the `and` row's queries (cheapest clause
median 577) a few more stay on the caller.

## 3. Criterion before/after (`--save-baseline before` at `061d8d5`, `--baseline before` at this change; means, µs, and criterion's change)

The engine's `search` bench (`crates/persia-engine/benches/search.rs`), the groups the leaf names, and the facade's
(`crates/persia/benches/search.rs`); the fixture is the 50 000-document, 13-segment collection, `limit 10`,
`projection: "none"`. Only rows that dispatch move: `current` rows and rows below the threshold run the same code.

| bench id | after (mean) | change | reading |
|---|---|---|---|
| `search_fixed_cost/term/global/execute` | 118.8 | **−4.8 %** | the dispatched `term` (`w3`, a third of the documents): one wake-up fewer, the caller's view overlapping the pool's |
| `search_fixed_cost/term/global/plain` | 125.1 | −3.0 % | the same with the statistics and the plan per call |
| `search_fixed_cost/and/global/execute` | 212.5 | **−5.1 %** | the dispatched `and` |
| `search_fixed_cost/and/global/plain` | 207.7 | −7.2 % | |
| `search_fixed_cost/term_mid/global/execute` | 102.0 | +0.7 % | `w100`, `df` 4 603: dispatched before and after (above both thresholds); within range |
| `search_fixed_cost/term_rare/global/execute`, `and_rare/global/execute` | 28.4, 60.1 | +1.0 %, −0.4 % | below the threshold before and after: the calling thread, unchanged |
| `search_fixed_cost/<row>/current/*` | | −2.7 to +4.5 % | `Threads::Current`, untouched; the spread is the run-to-run range of this bench (`term_mid/current/execute` +4.2 %, `and/current/execute` −2.7 %) |
| `search_fixed_cost_fit/w199 … w170/global` | 28.0 … 69.6 | −0.6 to +1.8 % | `df` 27–1 417, below both thresholds: the calling thread |
| `search_fixed_cost_fit/w150/global` | 89.6 | −2.1 % | `df` 2 391: dispatched before and after |
| `search_fixed_cost_fit/w100/global` | 101.4 | −4.4 % | `df` 4 603: dispatched |
| `search_fixed_cost_fit/or10_rare/global` | 304.7 | **+6.6 %** | the ten rarest words as one disjunction, 13 views, 2 450 estimated: the one dispatched row that reads slower. Its calling-thread row (`current`) is 396.7 (+1.6 %), so the pool still wins by 92 µs; the view the caller takes here is a 10-term disjunction over the fixture's first segment, and the scope waits for it as for any worker's, so the caller's view is on the critical path when it is the slowest of the thirteen. Not a regression of the rows the leaf's [T] names; recorded, not hidden |
| `search_top10/term`, `and` | 133.7, 413.1 | **−2.7 %, −3.0 %** | not regressed ([T]) |
| `search_top10/or`, `or50` | 1 059, 22 896 | −5.5 %, −6.2 % | disjunctions, dispatched |
| `search_top10/phrase`, `and_proximity` | 643.4, 506.4 | +0.3 %, −0.6 % | within range |
| `search_relaxed/l0`, `l0/compiled`, `l0/compiled_synonyms` | 432.8, 434.8, 455.4 | **−2.6 %, −3.5 %, −2.9 %** | not regressed ([T]) |
| `facade_vs_engine/term/engine_search_with/global` | 119.5 | −7.2 % | the engine under the facade's request |
| `facade_vs_engine/term/collection_search_json/off`, `relaxed` | 136.0, 140.9 | −2.8 %, +2.1 % | the whole facade call; `relaxed` within range |
| `facade_vs_engine/and/engine_search_with/global` | 216.1 | −4.7 % | |
| `facade_vs_engine/and/collection_search_json/relaxed`, `off` | 232.7, 234.1 | **−10.5 %**, −1.4 % | |
| `facade_vs_engine/<row>/engine_search_with/current` and `engine_search_relaxed/current/*` | | −3.5 to +2.7 % | `Threads::Current`, untouched: the bench's range |

What moved and what did not: a dispatched `term` or `and` reads 5 % less of the execution alone (the wake-up pair
and the worker the caller replaces), the `current` rows and the rows under the threshold are within their range,
and one disjunction row reads 6.6 % slower on the pool while still 23 % faster than on the calling thread. The
`benches/compare` `term` and `and` rows before/after, eligible, are the batch's closing run
(`docs/benchmarks/compare-2026-11-30-200k-batch2.md`), not a run of this leaf alone.

## 4. Mutation check

Each mutant was applied to `crates/persia-engine/src/db/exec.rs`, the dispatch tests run, and the file restored
byte for byte (`cmp` against a copy):

1. every view on the pool (the `Some(pool)` arm back to `pool.install(|| views.par_iter() …)`): `cheap_work_runs_on_the_calling_thread_under_the_global_pool`
   fails (`ran[0]` is not the caller), `a_cheap_search_runs_its_views_on_the_calling_thread_and_a_long_one_on_the_pool`
   fails (`common` under the shared pool ran 0 views on the caller, not 1) and `the_shared_pool_has_four_threads_named_after_the_engine`
   fails (no view on the test's thread);
2. the first view's result appended after the others (view order lost): `cheap_work_runs_on_the_calling_thread_under_the_global_pool`
   fails (the caller's view is no longer first in the results), and the lib test binary stops there, so the
   differential suite was not reached under this mutant; the hits themselves carry their view (`Located`), so this
   mutant moves only the order of equal-score hits across views, which the dispatch test pins through the order.

The two-segment test's fixture grew from 800 to 1 100 documents per segment so that its `common` term (`df` 2 200)
stays above the new threshold.

[T] of 15.2.22: the fit's crossing is recorded with its rows (§2); `search_fixed_cost/term_mid/global` does **not**
read as the calling-thread row, because the fit says the pool wins at its `df` (4 603: 102 against 141 µs), so
the threshold stops at 2 000 and `term_mid` stays dispatched, which is the faster of the two; `search_top10` and
`search_relaxed/l0` do not regress (−2.7 to −3.5 %); the `benches/compare` rows are the closing run's.
