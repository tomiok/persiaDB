# Finding: the term-level bound on lists shorter than a block (ROADMAP 15.2.37)

Status: measurement only, 2026-12-03, no engine code changed. Internal, single desktop, not publishable
(BENCHMARKS.md §1, §12). Every number names its run and its file under `docs/perf/data/2026-12-03-short-lists/`;
nothing here is a product claim.

**In one paragraph.** Since 15.2.33 a block of 128 documents is bounded by its bounding pairs (SPEC §5.3.2), but a
list shorter than a block has no Skip entry, and its one block is bounded by the TermInfo record's `max_tf` and
`min_norm` (SPEC §5.3.1), taken from different documents: the loose pair. Over the 200k index's `term`, `and` and
`or`-shaped queries (600 queries, six segment views each), that bound sits a median 1.10x above the list's best
document (p90 1.21x, at most 1.36x). A tight bound would let the threshold skip lists the loose one lets through
only on the `term` row and the `or` shape: 127 lists and 6 907 documents on `term`, 2.1 % of the 322 361 documents
the row's searches score; 83 lists and 5 523 documents on `or`, 4.0 % of 139 614; none on `and`. `from`, the `term`
row's p99 query, has no list shorter than a block. **It does not pay** a format change (a flag beside `skip_pairs`, an
ADR, golden files): no fix leaf is opened.

## 1. Method

- **Index and queries**: `profile-persia-t33-after`, the base-shape 200k index (six segments, 84 250 720 bytes, the
  index of 15.2.33–15.2.38's measurements), and the tier's `queries-1.jsonl`: its 200 `term` and 200 `and` queries,
  and its 200 `or` queries. The harness has no `or` row for persia (`benches/compare/EQUIVALENCE.md`: user text is
  AND), so the `or` shape is built from the engine API: the same analyzed words as a `bool` of `should` words, the
  shape a disjunction and the relaxation's dropped words take.
- **The test**: `tests/search_counters.rs::short_lists_on_the_200k_index` (ignored, `test-hooks`, release;
  `PERSIA_PROFILE_INDEX`, `PERSIA_PROFILE_QUERIES` as for `counters_on_the_200k_index`). Per query, the segment views
  in order, as a search on the calling thread runs them:
  - each word's list in the view: its **loose** bound, the TermInfo pair scored (the word matcher's
    `max_score`; since the range review the test asserts the two equal on every `term` view, and a check run after it
    printed the same tables, `short-lists-review-check.txt`), and its **tight** one, the best score any of its documents has (what the list's frontier would
    bound to where it fits in four pairs; an ideal);
  - the threshold the view **starts** from, the 10th best score of the earlier views' hits together (the merged
    threshold of `db::exec::Thresholds`, which covers every earlier view on the calling thread), and the view's
    **final** one, the larger of that and its own 10th;
  - a list shorter than 128 documents is **reached** when the loose bounds let the view score it at the start
    threshold, and **skippable** when tight bounds for the short lists would not: for `term` the list's bound above
    the threshold; for `and` the sum of the words' bounds (a view missing a word scores nothing); for `or` the list
    essential in `MaxScore`'s sense, the bounds up to and including its own, in ascending order, summing above the
    threshold;
  - per row, the documents the search itself scores (the engine's `docs_scored` counter over the row's searches),
    the scale of what a tighter bound could save.
  One field per word: the 200k schema has one text field (`body`), so each word is one list per view.
  The counts are ideals: what the threshold a view starts from (or ends with) would skip, not what a run with a
  tight bound measured. "Their docs" is the lists' `df`, an upper bound on the scoring work they cause (a
  conjunction scores only the documents every word has).
- **Runs**: two, `t37-2026-12-03T205545-r1` and `t37-2026-12-03T205545-r2` (the start second in UTC; both started in
  it, the suffix tells them apart), 17:55:45 and 17:55:46 local, with the binary `counters-t37`
  (`binaries-t37.sha256`) built from the branch with this test and 15.2.38's engine (`d96ded1`), which changes how skip
  entries are read and the cache's hash, not a score, a bound or a count. The profiling state read before and after
  each: `12 performance`, `perf_event_paranoid 1`, `kptr_restrict 1` (`machine-state.log`). The two outputs are
  identical byte for byte (`short-lists-t37-2026-12-03T205545-r1.txt`, `-r2.txt`).

## 2. What the runs read

| row | queries | lists in views | of them shorter than a block | their docs | reached | their docs | skippable at the start threshold | their docs | skippable at the final threshold | their docs | docs scored by the row's searches |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `term` | 200 | 1 168 | 506 | 23 225 | 470 | 22 882 | **127** | **6 907** | 127 | 6 907 | 322 361 |
| `and` | 200 | 2 764 | 1 170 | 54 129 | 1 170 | 54 129 | **0** | **0** | 0 | 0 | 12 638 |
| `or` shape | 200 | 2 896 | 1 251 | 58 270 | 1 053 | 45 191 | **83** | **5 523** | 84 | 5 590 | 139 614 |

How far `max_score` (the loose bound) sits above the list's best document, the ratio loose / tight over the lists
in each row (p50 · p90 · p99 · max):

| row | lists shorter than a block | longer lists (their term-level bound, not their blocks') |
|---|---|---|
| `term` | 1.100 · 1.211 · 1.289 · 1.360 | 1.116 · 1.180 · 1.251 · 1.329 |
| `and` | 1.099 · 1.218 · 1.307 · 1.401 | 1.119 · 1.187 · 1.257 · 1.306 |
| `or` shape | 1.095 · 1.203 · 1.288 · 1.356 | 1.119 · 1.182 · 1.241 · 1.292 |

- **`term`.** Of 470 short lists a view reaches, a tight bound would skip 127, 6 907 documents: 35 per query on
  average, 2.1 % of the documents the row scores, and none of them on its p99 query (`from`'s lists are 1 969 to
  16 847 documents per view, all with Skip entries). At the 160–190 cycles a scored document costs on `from` with
  everything else of its query (`docs/perf/2026-12-03-skip-entries-cache.md` §4.1), 35 documents are about 2 µs of a
  query whose mean is about 130 µs. The final threshold skips no more than the start one: in a single-word view the view's own 10th score is
  one of the list's documents, never above its best.
- **`and`.** None. A conjunction's bound is the sum of its words' bounds, and the start thresholds of this row sit
  below the sums with tight short lists too: the 1 170 short lists are all reached and all needed.
- **`or` shape.** 83 lists, 5 523 documents, 4.0 % of what the shape scores; not a harness row for persia.
- **Longer lists** carry the same gap at the term level (median 1.12x), which `MaxScore` and a disjunction's clause
  order read; their blocks are bounded by their pairs since 15.2.33, so the gap reaches them only through whole-list
  pruning and clause order, which this measurement does not count (the leaf asks about the short lists).

## 3. Does it pay

No. The best case, every skippable list skipped at no cost, removes 2.1 % of the `term` row's scored documents, none
of its p99 query's, 0 of `and`'s, and 4 % of a shape the harness does not run. Storing the list's pairs in the TermInfo
record is a layout change (a flag beside `skip_pairs`, ADR, golden files, a reader for both layouts) for a gain
inside the rows' run-to-run range. Deriving the whole-list bound from the block pairs, the leaf's other option, applies
only to lists with Skip entries, which are not the ones counted here. **No fix leaf is opened**; the leaf's question
is answered and 15.2.37 is ticked with this note.
