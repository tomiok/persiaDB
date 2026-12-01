# Fix: one term-info lookup per term per view (ROADMAP 15.2.24)

Status: fix with its before/after, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12).
Every number names its bench id, file or head; nothing here is a product claim. Follows
`docs/perf/2026-11-30-root-profile.md` actionable 5 (a term's `df` read at plan time from the statistics and its
info decoded again at matcher build in each view: `SearchPlan::matcher_with` → `word_matcher` →
`SegmentView::postings` → `InfoReader::info`, 2.6 % (`term`) / 6.9 % (`and`) of the CPU samples at the 8 MiB
cache, plus an `FstRef::get` per view).

## 1. The change

The statistics' `df` cache (`SegmentStatistics`, `crates/persia-engine/src/stats.rs`) keeps, beside the summed
`df` of a term, the `TermInfo` it was summed from in each segment (`TermInfos`: one slot per segment, the open
segment's instance token and its info, `None` where the segment lacks the term), under the same 4 MiB cap, each
slot counted at its size. `StatisticsProvider::term_infos` hands them out (the default, for a provider without
segments, is none; `SearchStatistics` delegates to its segments). The plan's `Node::Word` carries one per term
(`known`), read at planning beside `df`, so a term's dictionary is read once per segment per plan.
`SearchView::postings_known` (`view.rs`) takes them: a segment view that finds its own segment's slot opens the
postings from that info (`TermIndex::postings`, which still refuses an info of another open segment as foreign),
or answers `None` without touching the segment when the slot says it lacks the term; a view of a segment the
infos do not cover, the memtable view and a view given none look the term up as `postings` does. The matcher
build (`word_matcher`, also under `explain`) asks with what the plan knows. The iterator is the same either way:
the info is the one the lookup would have read, so the hits, scores bit for bit, do not change.

Tests (`crates/persia-engine/tests/known_term_infos.rs`): the statistics' slots per segment and their sum
against `df`; a view given the infos opens the same postings and reads fewer blocks than the lookup (a segment
holding the term: the info's block saved; one lacking it: no read on either path, the pinned FST answers); a view
of another database's segments (foreign instance tokens) and a view given none look the term up. The differential
suite and every engine test pass unchanged. Mutation check: §4.

## 2. Criterion before/after (`--save-baseline before5` at `775b6cb`, `--baseline before5` at this change; means, µs, criterion's change)

`crates/persia-engine/benches/search.rs`, the 50 000-document, 13-segment fixture, `limit 10`, `projection:
"none"`; `stage/plan` is `SearchPlan::with_terms` alone, `execute` the search over the views with the plan built
once (its matcher build per view included), `plain` the statistics, the plan and the search per call.

| bench id | after (mean) | change | reading |
|---|---|---|---|
| `search_fixed_cost/term_rare/global/execute`, `current/execute` | 24.2, 24.5 | **−13.8 %, −13.6 %** | `w199`, `df` 27: the matcher build is most of a rare query's cost, and 13 dictionary reads of it are gone |
| `search_fixed_cost/term_rare/global/plain`, `current/plain` | 25.6, 25.4 | −13.2 %, −14.3 % | |
| `search_fixed_cost/and_rare/global/execute`, `current/execute` | 53.3, 52.6 | **−9.2 %, −10.7 %** | `w3 w199`: 26 reads gone |
| `search_fixed_cost/and_rare/global/plain`, `current/plain` | 56.2, 55.7 | −10.2 %, −9.4 % | |
| `search_fixed_cost/term/global/execute`, `global/plain` | 113.3, 114.5 | −2.8 %, −5.6 % | the dispatched `term` (`w3`) |
| `search_fixed_cost/and/global/execute`, `global/plain` | 201.5, 208.3 | −2.9 %, −2.2 % | |
| `search_fixed_cost/term/current/execute`, `and/current/execute` | 196.0, 469.7 | −1.1 %, −2.1 % | the long lists on the calling thread: the reads saved are a small share |
| `search_fixed_cost/term_mid/*/execute` | 132.5, 97.5 | −1.0 %, −0.9 % | |
| `search_fixed_cost/<row>/stage/plan` | 1.15 (`term`), 2.43 (`and`) | **+8 to +13 %** | the plan now takes the infos' `Arc` per term beside `df` (a cache read and a clone): about 0.1 µs per term, paid once per request against the 13 reads it saves |
| `search_top10/term`, `and` | 135.0, 404.1 | +0.1 %, −1.8 % | not regressed ([T]) |
| `search_top10/or`, `phrase`, `or50`, `and_proximity` | 1 099, 665.0, 22 984, 499.9 | +4.1 %, +3.2 %, −0.1 %, −0.3 % | `or` and `phrase` within this bench's run-to-run range (the leaf 4 run read them −5.5 % and +0.3 % on an identical phrase path); a phrase's postings are opened by `phrase_matcher`, which still looks its terms up (not changed here: a phrase plans its `df`s the same way and could carry its infos too, left for a later leaf) |

## 3. The `and` row's term-info share, before and after (`perf record` of the frame-pointer build, 100 passes, the 200k index, the block cache at its default)

Shares of all CPU samples of the process, the stacks collapsed as in the root profile (`/tmp/persia-wave8/l5/`,
`perf-before-<row>.data` at `775b6cb`, `perf-after-<row>.data` at this change):

| row | `word_matcher` (inclusive) | `InfoReader::info` under it | `FstRef::get` under it | `matcher_with` | `SearchPlan::with_terms` | p50 / p99 ms (context) |
|---|---|---|---|---|---|---|
| `and` before | 8.59 % | 3.15 % | 2.00 % | 10.48 % | 1.62 % | 0.096 / 0.435 |
| `and` after | **3.58 %** | **0.00 %** | **0.00 %** | 5.72 % | 2.04 % | 0.089 / 0.430 |
| `term` before | 3.44 % | 1.23 % | 0.56 % | 3.79 % | 0.63 % | 0.095 / 0.434 |
| `term` after | **1.94 %** | **0.00 %** | **0.00 %** | 2.53 % | 0.60 % | 0.088 / 0.423 |

The root profile's 6.9 % (`and`) was read at the 8 MiB cache, where the info's block was often decoded; at the
64 MiB default (15.2.4) the lookup had become 5.2 % of `and`'s samples (the info read 3.2 %, the FST get 2.0 %),
and it is 0.0 % after: the matcher build no longer reads a dictionary, and what is left of `word_matcher` (3.6 %)
is the norms' opening, `Postings::new` and the allocation per view. `with_terms` grows by 0.4 points on `and` (the
infos cloned into the plan). The rows' p50 read 0.007 ms lower on both (context numbers).

## 4. Mutation check

Each mutant was applied to the source, `known_term_infos` run, and the file restored byte for byte (`cmp`):

1. the segment view ignores the infos (always looks up): `a_view_given_the_infos_opens_the_same_postings_without_reading_the_info` fails (no read saved);
2. `TermInfos::for_segment` returns the first slot whatever the instance token: the same test fails and
   `a_view_of_a_segment_the_infos_do_not_cover_looks_the_term_up` fails (`TermIndex::postings` refuses the foreign
   info);
3. every slot `None`: `the_statistics_keep_each_segments_info_beside_the_summed_df` fails (per-segment `df`s) and
   the first test fails (`None` where the lookup finds postings).

[T] of 15.2.24: `search_fixed_cost/<row>/stage/plan` reads **higher** (+8 to +13 %, 0.1 µs per term: the infos
taken into the plan) while the matcher build reads lower by far more (`term_rare` −14 %, `and_rare` −10 %, the
dispatched `term` and `and` −3 %): the [T]'s "plan plus the matcher build read lower" holds for the sum, not for
the plan stage alone; the differential suite is unchanged; `search_top10` does not regress (`term` +0.1 %, `and`
−1.8 %).
