# Finding: the per-posting cost of a single-term search (ROADMAP 15.2.18)

Status: finding, 2026-11-29. Internal, single desktop, not publishable. Every number names its bench or test id;
criterion numbers are means of two runs (run 1 / run 2) unless one run is stated. Follows
`docs/perf/2026-11-29-term-and.md`, whose fit (`search_fixed_cost_fit`) measured about 59 ns per posting of a
single term on the calling thread, where block-max WAND with `limit 10` was expected to skip most blocks.

## 1. Method (no profiler: `perf` is refused on this machine without root)

- **Counters** (`search::counters`, crate-private; `search::test_hooks` re-exports `snapshot`, `reset` and `Counters` under `test-hooks`; built only under `test-hooks` or `cfg(test)`, `bump` empty
  otherwise): blocks decoded (`Postings::load_block`), frequency blocks decoded (`load_freqs`), skip entries read,
  bounds taken (`WordMatcher::block_bound`), regions skipped by bound (`WordMatcher::competitive`, the branch whose
  bound is at most the threshold), documents scored (every document a collector's matcher yields, `collect` and
  `collect_where`), heap offers kept (`TopK::push` returned true), threshold updates (`set_min_competitive`), norm
  block misses (`NormsCursor::get_slow`). Thread-local, so every measured search runs on `Threads::Current`.
  The normal build is unchanged: `search_top10/term` 485.0 → 487.1 µs and `search_top10/and` 432.7 → 437.4 µs
  against the baseline taken just before the counters went in (+0.7 % / +1.2 %, the run-to-run range).
- **Split** (`search_single_term_split/{w3,w100,w199}/{setup,next,next_score,collect}`,
  `crates/persia-engine/benches/search.rs`): on the `search_fixed_cost` collection (50 000 synthetic documents in
  13 segments), per iteration a block-max WAND matcher per segment (`setup`), then walked with `next` alone (decode
  and iterate), `next` + `score` (adds the frequency, the norm and BM25), and `collect(k = 10)` (adds the heap, the
  threshold and the pruning). `(leg − setup) / df` is the cost per posting of each layer. The views are raw
  segment views: no interrupt wrapper (`Watched::step`, a `Cell` increment per `next`/`advance`) and no shared
  thresholds, so the real path pays a little more than `next` says.
- **Reconciliation test** (`tests/search_counters.rs::single_term_counters_reconcile_with_df_and_blocks`,
  `--features test-hooks`): the counters of a real `search_with` over the 13 views, asserted against `df` and the
  block count, printed with the **ideal skip count**: per segment, the blocks whose bound (`max_tf`, `min_norm`)
  scores at most that segment's final 10th score, the most block-max WAND could skip with a threshold it only
  reaches at the end. The real search can exceed it: the views share thresholds (SPEC §7.3), and a block whose
  first documents were scored before a threshold arrived is counted as decoded and then skipped for its rest.
- **200k index** (`tests/search_counters.rs::counters_on_the_200k_index`, `#[ignore]`, `PERSIA_PROFILE_INDEX` and
  `PERSIA_PROFILE_QUERIES`): the same counters over the comparison harness's 200k MS MARCO index (6 segments,
  200 000 documents, opened read-only) for the 200 `term` and 200 `and` queries of `queries-1.jsonl`, each compiled
  as the harness compiles it. Its microseconds are a debug build's and the governor's: not reported as time.

## 2. The split: ns per posting (run 1 / run 2)

| Query (`df` over 13 views) | `setup` µs | `next` µs | `next_score` µs | `collect` µs | iterate ns/posting | + score ns/posting | + heap, threshold, pruning ns/posting | total ns/posting |
|---|---|---|---|---|---|---|---|---|
| `w3` (8 571) | 10.40 / 10.41 | 210.4 / 210.4 | 475.9 / 466.0 | 539.9 / 537.7 | **23.3 / 23.3** | **+31.0 / +29.8** | **+7.5 / +8.4** | **61.8 / 61.5** |
| `w100` (4 603) | 11.06 / 11.03 | 119.0 / 119.6 | 260.7 / 261.6 | 312.4 / 310.6 | **23.5 / 23.6** | **+30.8 / +30.9** | **+11.2 / +10.6** | **65.5 / 65.1** |
| `w199` (27) | 9.85 / 9.75 | 12.72 / 12.73 | 16.41 / 16.28 | 18.08 / 16.72 | 106 (13 views for 27 postings: the per-view floor, not a per-posting cost) | +137 / +131 | +62 / +17 | 305 / 258 |

Run 2 against run 1 (criterion): every `w3` and `w100` leg within −2.2 % … +0.5 %; `w199/collect` −6.2 % on a 17 µs
bench (its per-posting figures are floor-dominated and not used below). The total of 61.5–65.5 ns per posting
reproduces the 59 ns of `search_fixed_cost_fit` (which includes the setup in its slope).

**Attribution of the 62–65 ns:** iterating 23 ns (**37 %**: block decode of docids, in-block stepping, `Pos`
bookkeeping, the region check of `competitive`), scoring 30–31 ns (**48 %**: `field_hits` — `hits.fill(None)`,
`freq()` after its block's lazy decode, `block_max()` for the block's `min_norm`, `bounded_norm` through the norms
cursor — then `TermScorer::score`: one table lookup, a multiply and a division), the heap, the threshold and the
pruning 8–11 ns (**15 %**: `TopK::push`'s `peek_mut` compare per offered document, the `Ticks` check, the threshold
compare). Decode itself is a small part of the 23 ns: a block of 128 docids plus its 128 frequencies unpacks at
about 1.4 ns per value (`docs/benchmarks.md`, `postings_block/decode`), about 3 ns of the 23.

## 3. The counters: what pruning removes

`tests/search_counters.rs`, fixture (13 segments, `limit 10`):

| Query | `df` | blocks | decoded | skipped (actual) | skipped (ideal) | docs scored | scored / `df` | heap kept | threshold updates | bounds taken | norm misses |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `w3` | 8 571 | 75 | 70 | 5 | 3 | 8 364 | 97.6 % | 628 | 333 | 88 | 13 |
| `w100` | 4 603 | 40 | 39 | 1 | 1 | 4 600 | 99.9 % | 576 | 290 | 53 | 13 |
| `w199` | 27 | 11 | 11 | 2 | 0 | 24 | 88.9 % | 24 | 0 | 14 | 9 |

200k MS MARCO index (6 segments), sums over the 200 queries of each row:

| Row | `df` (sum) | blocks | decoded | skipped (actual) | skipped (ideal) | docs scored | scored / `df` | heap kept | threshold updates | bounds taken | norm misses |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `term` | 935 677 | 7 995 | 7 567 (94.6 %) | 464 | 293 | 900 124 | **96.2 %** | 42 567 (4.7 % of scored) | 26 442 | 9 130 | 2 684 |
| `and` | 2 193 356 | 18 778 | 13 201 (70.3 %) | 0 | 0 | 12 638 | 0.6 % | 5 136 | 2 002 | 5 821 | 2 816 |

Reading:
- **Cause 1 (pruning does not bite) is confirmed, and it is structure, not a bug.** A `term` query scores 96–100 %
  of its postings; block-max WAND skips 1–7 % of the blocks, and the ideal (the final threshold applied to every
  block) is no better: 3 of 75 for `w3`, 293 of 7 995 on the 200k `term` row. With 6–13 segments a list of a few
  thousand postings is 3–6 blocks per view, the threshold exists only after 10 hits of the view, and a bound over
  128 documents (`max_tf`, `min_norm`) is almost always above the 10th score. Skipping is correct and cheap where
  it happens (a skipped block is never decoded: `shallow_advance` reads skip entries only), there is just almost
  nothing to skip at this list length and segment count. The `and` row is different in kind: its conjunction
  decodes 70 % of its terms' blocks (the leapfrog's `advance` decodes the block it lands in) to score 0.6 % of the
  postings, so there the cost is decode and skip-entry walking, not scoring.
- **Cause 2 (per-document cost) is the bulk**: 48 % scoring, 15 % heap and threshold, and most of the 37 %
  "iterate" is per-document bookkeeping, not decode. Each scored document costs ~10 calls and several `Option`
  branches, and the heap is consulted for every document although only 4.7 % of them are kept.
- **Cause 3 (scalar decode, 15.2.1)** is ~3 ns of 62 (≈ 5 %): SIMD unpacking would not move a `term` row.

Why the harness's `term` row is 0.7 ms: its mean `df` is 4 678 over 6 segments (935 677 / 200), scored at
~62 ns per posting plus the per-view floor gives about 0.3–0.35 ms of engine time per query on the calling thread;
the rest is the pool dispatch of the default `Threads::Global` for lists above the 15.2.10 threshold (most of
them), the facade, and the long tail of frequent words (the p99 queries have `df` in the tens of thousands).

## 4. What this implies for a fix (proposed next leaf 15.2.19, not implemented here)

**Block-at-a-time scoring of a word** (15.2.2-shaped): when a word's matcher enters a decoded block, decode the
block's frequencies and read the block's norm bytes once, compute the 128 scores in one tight loop (the same
`TermScorer::score_tf(tf · factor[norm])` per document, so every score is bit for bit the same), and offer the
heap only the documents whose score is above the threshold in force. It removes, per posting, the `field_hits`
assembly (`fill`, `Option`s, `block_max`), the per-document `bounded_norm` call, most heap compares and most of
the `Pos` bookkeeping: an expected ~62 → ~25–30 ns per posting, i.e. `search_top10/term` 487 → ~250 µs and the
`term` row's engine time about halved, with the corruption checks kept per document (`tf ≤ max_tf` at decode,
`norm ≥ min_norm` per document). Hits and scores unchanged (SPEC §7.3's pruning rules are untouched: the
threshold is applied to the same scores). No SPEC change (the execution strategy is not specified beyond the
bit-for-bit rule), no on-disk change. A cheaper first step inside the same leaf: for a one-field word, skip
`hits.fill(None)` and the `Option` wrapping, read `min_norm` once per block instead of `block_max()` per document.

Not proposed: pruning changes (there is nothing to skip at these list lengths), SIMD decode (5 %).

## 5. What this finding cannot say without `perf`

How the 23 ns of "iterate" split between decode, the in-block step and the `Pos`/region bookkeeping, and how the
30 ns of "score" split between `field_hits` and the BM25 arithmetic; only a profile or a further split of the
code (not of the API) can. The 200k microseconds are a debug build's. The `w199/collect` run-to-run change of
6 % is a 17 µs bench's noise.

[T] of 15.2.18: the counter totals reconcile with `df` and the block count per view (asserted by the test on the
fixture and on the 200k index); the split numbers reproduce within 2.2 % on the second run for `w3` and `w100`
(`w199/collect`, not used for a conclusion, moved 6 %).

## 6. Fix (15.2.19)

### Phase 1: a one-field word scores directly

`WordMatcher::score` (`search/word.rs`) takes a one-field path when the scorer has one field and the matcher one
`WordField`: the document's frequency and norm go to `TermScorer::score_one(tf, norm)` (`score.rs`), which does
the f64 operations of `TermScorer::score` of one hit in the same order (`0.0 + tf · factor[norm]`, then
`score_tf`), so every score is bit for bit the general path's; `bounded_norm` still checks the norm against the
block's `min_norm`, now read once per block (`WordField::block_norm`) instead of a `block_max()` lookup per
document; `hits.fill(None)` and the per-field `Option`s are gone from the path. A word with several fields, a
`keyword` field's word (no norms: unchanged path through the same branch), a phrase, a `bool`: untouched.

Before (`p0`, the saved baseline at 681fd7e) → after (`p1`), criterion means, µs, one run each:

| Bench | p0 | p1 | change |
|---|---|---|---|
| `search_single_term_split/w3/next` | 207.9 | 200.7 | −3.4 % | — || `search_single_term_split/w3/next_score` | 470.5 | 382.4 | **−18.7 %** | — || `search_single_term_split/w3/collect` | 536.8 | 444.1 | **−17.3 %** |
| `search_single_term_split/w100/next_score` | 262.1 | 218.0 | −16.8 % |
| `search_single_term_split/w100/collect` | 306.4 | 257.9 | −15.8 % |
| `search_single_term_split/w199/collect` | 16.71 | 16.81 | +0.6 % | — || `search_top10/term` | 480.5 | 394.5 | **−17.9 %** |
| `search_top10/or` | 1 222.6 | 1 065.9 | −12.8 % |
| `search_top10/and` | 439.3 | 408.2 | −7.1 % | — || `search_top10/phrase` | 661.2 | 638.7 | −3.4 % |
| `search_fixed_cost/term/current/execute` | 494.2 | 452.2 | −8.5 % |
| `search_fixed_cost/term/global/execute` | 197.0 | 186.0 | −5.6 % | — || `search_fixed_cost/term_mid/current/execute` | 299.0 | 282.4 | −5.5 % |
| `search_fixed_cost/term_rare/current/execute` | 32.2 | 31.4 | −2.5 % | — || `search_fixed_cost/and_rare/current/execute` | 63.2 | 62.6 | −1.0 % | — || `search_relaxed/plain`, `l0`, `off`, `l1` | 447.1, 447.1, 447.0, 907.8 | 435.6, 430.7, 436.4, 865.2 | −2.6 %, −3.7 %, −2.4 %, −4.7 % | — |
Per posting on `w3`: scoring 31 → 21 ns, the whole `collect` 61.4 → 50.6 ns. `cargo test -p persia-engine` green
(the differential suite and the pruning proptest among them: scores bit for bit), the counters test reconciles with
the same table as §3. Mutations: the fast path passing `None` as `min_norm` (the norm check skipped) fails
`segment::sections::a_norm_below_its_block_min_norm_fails_the_search`; the fast path scoring with norm 0 fails the
relaxation and pruning suites (`db::relaxed::tests::random::the_cascade_ranks_pages_and_prunes_as_one_ranking` and
seven more in the first batch). Phase 1 leaves 21 of the 31 ns of scoring and the 8–11 ns of the heap, so phase 2
follows.

### Phase 2: a block scored in one pass

`Matcher::score_block(budget, offer)` (`search.rs`; default: nothing, so every matcher but a one-field word keeps
the per-document path) and `PostingsIterator::block_take(n)` (`view.rs`; default `None`: the memtable's postings,
and a segment list with tombstones, which `next` skips document by document) let `WordMatcher` (`search/word.rs`)
score the rest of the current block from the decoded docids and frequencies (`Postings::block_take`:
`load_freqs` once per block, `tf ≤ max_tf` checked there as before) with the norm of each document read through the
norms cursor and checked against the block's `min_norm` (`bounded_norm`, as the per-document path), each score by
`score_one` (bit for bit the general path's), and offer every document to the collector, where `keep` (the cursor
filter) and `TopK::push` decide as they decide a yielded document (the block path has no threshold compare of
its own: `push` decides every offer). A word's competitive region is its block, so the documents scored are
exactly those `next` would yield. The collector (`collect`, `collect_where`) runs the block path only when
`blockwise` (the caller's: `prune && !explain`, i.e. the score alone, no facets, no explain; `top_k_with`
always) and scores at most `Ticks::until_due()` documents per pass, so the looks at the watch (deadline,
cancellation, shared thresholds) fall on the same matches as today; the interrupt wrapper counts one reader
step per document taken (`Watched::block_take`), the same count as `next` would. A raised threshold goes back to the matcher
at once (`offer` returns it): the pass stops before the next document when the threshold reaches the block's
bound, exactly where `competitive` would skip the block's rest on the per-document path, and a pass that starts
under such a threshold scores nothing, so the same documents are scored on both paths and the same corrupt norm
fails a search (review of 15.2.19: a first version scored the whole block, up to 127 documents the per-document
path skips, and `tests/segment/sections.rs::the_block_path_skips_what_the_per_document_path_skips` now holds
both paths to it; `tests/search_counters.rs` asserts `docs_scored` equal between a block-wise run and an
explained one, which takes the per-document path). The looks at the watch come before the due match on both
paths (`Ticks` keeps the due match pending after a look taken for it). Deleted documents: a list with tombstones
takes the per-document path. No on-disk change.

p1 → p2 (criterion means, µs, one run each; `p0` for reference):

| Bench | p0 | p1 | p2 | p1 → p2 | p3 (shipped: after the review fix-up, the bound check per offer) |
|---|---|---|---|---|---|
| `search_single_term_split/w3/collect` | 536.8 | 444.1 | **149.6** | **−66.3 %** | **174.1** (+16 % vs p2, −67.6 % vs p0) |
| `search_single_term_split/w100/collect` | 306.4 | 257.9 | **97.6** | **−62.2 %** | **108.4** (+11 %, −64.6 % vs p0) |
| `search_single_term_split/w199/collect` | 16.71 | 16.81 | 16.30 | −3.0 % | — || `search_single_term_split/w3/next`, `/next_score` (unchanged paths) | 207.9, 470.5 | 200.7, 382.4 | 201.3, 379.3 | +0.3 %, −0.8 % | — || `search_top10/term` | 480.5 | 394.5 | **116.2** | **−70.6 %** | **136.8** (+17 %, −71.5 % vs p0) |
| `search_top10/and`, `or`, `phrase` | 439.3, 1 222.6, 661.2 | 408.2, 1 065.9, 638.7 | 415.2, 1 079.5, 650.2 | +1.7 %, +1.3 %, +1.8 % (within range; below p0) | — || `search_fixed_cost/term/current/execute` | 494.2 | 452.2 | **208.1** | −54.0 % | **203.9** (−2 %) |
| `search_fixed_cost/term/global/execute` | 197.0 | 186.0 | 144.9 | −22.1 % | — || `search_fixed_cost/term_mid/current/execute` | 299.0 | 282.4 | 140.4 | −50.3 % | 137.4 (−2 %) |
| `search_fixed_cost/term_rare/current/execute` | 32.2 | 31.4 | 31.6 | +0.6 % | — || `search_fixed_cost/and_rare/current/execute`, `and/current/execute` | 63.2, 496.5 | 62.6, 487.4 | 62.8, 495.3 | +0.3 %, +1.6 % | — || `search_relaxed/plain`, `l0`, `off`, `l1` (a two-word query: the per-document path) | 447.1, 447.1, 447.0, 907.8 | 435.6, 430.7, 436.4, 865.2 | 444.0, 439.4, 446.0, 894.5 | +1.9 … +3.4 % against p1, −0.7 … −1.7 % against p0 | — |
Per posting on `w3`, `collect`: 61.4 (p0) → 50.6 (p1) → 16.2 ns (p2) → **19.1 ns (p3, shipped)**: the scoring and
heap layers went from 38 ns to about 3 (the bound check per offer the review asked for), and the block path halves
the iterate layer's 23 ns too (no `Pos`/region step per document). Counters (`tests/search_counters.rs`, p3): the
same documents scored as the per-document path (`w3` 8 364, `w100` 4 600, `w199` 24, asserted), the same blocks
decoded and skipped, the same heap offers kept (628, 576, 24), threshold updates 333 and 290 as before (a raise
reaches the matcher per kept hit); bounds taken 88, 53 and 18 (18 against 14 for `w199`: the block path takes a
block's bound before any threshold exists, as `competitive` would at the first threshold). `cargo test -p persia-engine` and
`cargo test -p persia` green: the differential suite and the pruning proptest see scores bit for bit and the same
hits. Mutations (phase 2): the block path passing `None` as `min_norm` fails
`segment::sections::a_norm_below_its_block_min_norm_fails_the_search`; the block path offering without `keep` fails
the cursor and relaxation suites; the block path's frequencies misaligned by one passes the differential suite (its corpora hold every term once,
and a dropped last document rarely reaches a top 10) and fails the new `tests/block_path.rs`, which compares the
block path's `collect` with the per-document walk over 6 blocks of varied frequencies and lengths, docids and
scores bit for bit; a block path that leaves the block's last document out changes nothing, since `next` yields
whatever the block path did not take (that composition is why the path is safe to cut short at a look). The block path has no threshold compare to mutate: `TopK::push`
decides every offer, as the leaf allows.

What the harness would see: the `term` row's engine time per query is dominated by scoring ~4 700 postings over
6 views; at 16 ns instead of 62 ns per posting that is ~75 µs instead of ~290 µs of scoring per query. The
`benches/compare` rows are the root session's (ROADMAP 15.2.19's text).
