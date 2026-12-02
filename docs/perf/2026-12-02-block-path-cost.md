# Fix: the per-posting cost of the block path (ROADMAP 15.2.34)

Status: fix with before/after measurements, 2026-12-02. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its run, bench or record id and its file under `docs/perf/data/2026-12-02-block-path-cost/`
(its `README.md` names each file); nothing here is a product claim. The finding this fixes is
`docs/perf/2026-12-02-term-p99.md` §4 (the measurement half of 15.2.30): on the `term` row's long lists persia spent
90–113 cycles per scored document against Tantivy's 18–21, of which `score_block` with the per-document norm check
35–40, `TopK::push` offered every document 11–13, the collector's loop 9–11 and a scalar block decode 20–24.

**The fix in one paragraph.** Four steps, each measured on `search_single_term_split/w3/collect` before the next, no
on-disk change, scores bit for bit the per-document path's and the same documents scored (`tests/block_path.rs`, the
counters test's `docs_scored` equality, the differential suite and the pruning proptest, unchanged except where a
test pins the new behaviour): (a) a score below the collector's threshold is refused before `TopK::push` is called
(`below_threshold`, what `push` would refuse); (b) the norms of a 32-document run come from the norms block the
cursor already holds, as a slice, and the `min_norm` check is a slice check over that run (SPEC §7.3's per-document
rule is kept per scored document: the pass can stop mid-block, so a whole-block check would fail searches the
per-document path completes; see §3); (c) the run's scores are computed as a slice and the threshold is compared in
the matcher, so `offer`, `keep` and `push` run only for candidates; (d) `read_packed_block` decodes one slot per
step across the four lanes (still scalar, no SIMD: 15.2.1's leaf) and `load_freqs` checks the frequencies as a slice.
On `from` (term-00114, `df` 41 235, 39 734 documents scored) the cost per scored document went from **93.7 / 96.4 to
53.9 / 53.9 cycles** (two runs each, `cycles-per-query.csv`), `search_top10/term` from 144.3 to 72.5 µs,
`search_fixed_cost/term/current/execute` from 200.8 to 129.3 µs, `w3/collect` from 174.4 to 108.8 µs
(`criterion/criterion-before.log`, `criterion/criterion-after.log`); nothing in `search_top10` or `search_relaxed`
regressed beyond the run-to-run range. The leaf's "toward 30–40" is not reached: what the 54 cycles still hold is in
§6.

## 1. Method

- **Machine**: the 15.2.8 machine, AMD Ryzen 5 3600 (6 cores, 12 threads), governor `performance` on every CPU,
  `kernel.perf_event_paranoid` 1, `kptr_restrict` 1, read back before and after every run and never changed
  (`machine-state.log`: 12:45:47 by hand, then 12:52:48 and every run's before/after read, all `12 performance`,
  `1`, `1`; the 1-minute load and the CPU temperatures at each read are in the log). Linux 7.0.0-31, perf 7.0.14,
  rustc 1.99.0. The desktop's own processes ran all along. **The CPU ran hot**: a criterion run heats it from
  65–78 °C to 87–96 °C by its end (`Tctl` in the log), the before baseline as much as the after run; `cycles:u`
  counts do not depend on the clock, criterion's times do, so the per-document cycles are the firmer numbers and the
  criterion changes carry the day's thermal range.
- **Heads**: before = `origin/main` `1a295c5` (its engine is `5d9b56c`'s, the head of the last eligible compare row);
  the steps are the branch's commits `5999684` (a), `b122c43` (b and c), `fbfdf0c` (d) and `21b9522` (the review's
  fix-up: the held prefix of a run, a counter, tests); after = `21b9522`. Every cargo command ran through the
  session's serialized wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at 16 GiB), one at a time.
- **Microbenches** (`crates/persia-engine/benches/search.rs`): the bench binary built at `1a295c5` (SHA-256 in
  `binaries.sha256`) ran `--save-baseline before` over `search_single_term_split`, `search_fixed_cost/term/current/
  execute`, `search_top10/` and `search_relaxed/` (`criterion/criterion-before.log`, 12:53:24 to 13:00:53); each step
  ran `--baseline before` on `w3/collect` alone (`criterion/criterion-a.log` … `-d.log`, the per-step times in §2);
  the after run at `21b9522` ran the whole set `--baseline before` (`criterion/criterion-after.log`, 14:19:33 to
  14:27:00). Criterion defaults (3 s warm-up, 5 s measurement, 100 samples). `bitpack/unpack`
  (`crates/persia-format/benches/bitpack.rs`): `--save-baseline before` at `b122c43` (the format crate untouched until
  step d; `criterion/criterion-bitpack-before.log`), then `--baseline before` at step d (`criterion-bitpack-d.log`).
- **Profiles**: the finding's method (`docs/perf/2026-12-02-term-p99.md` §1): `perf record -e cycles:u -F 4000 -D 500`
  of `adapter-persia profile --dir <profile index> --queries q/term-00114.jsonl --kinds term --passes 5000
  --warmup-passes 5` on the finding's profile index (`profile-persia-t30`, built at `308be48`, whose engine is the
  before head's: the on-disk format is unchanged, so the after head reads the same file), `perf report --no-children
  --sort sym -g none --percent-limit 0.25` (`self-time/`), the sampled window from `perf script -F time`
  (`profile-json/*.window`) over the timed passes' time (`profile-json/*.json`, the process's own `mean_ms`), the
  event count divided by the sampled fraction of the 5 000 queries, then by the query's 39 734 documents scored
  (`cycles-per-query.csv`; `scripts/perf-from.sh`, `scripts/derive.sh`). Two runs before (`persia-before-…-r1`, `-r2`,
  13:00:53 to 13:00:58) and two after (`persia-after-…-r1`, `-r2`, 14:27:00 to 14:27:04). The cost categories are
  `scripts/classify.awk`, the finding's with the new symbols added to `score` (`score_run`, `held_prefix`,
  `Pass::consider`, `Pass::score_runs`, the run loop's `Zip<Chunks>`), so `other` is comparable: 0.5–1.4 % on every
  record (`classified.csv`). **One loss**: an earlier after run at `fbfdf0c` (before the review's fix-up) wrote its
  records under the same names and was overwritten by the final one; its two `cycles-per-query.csv` lines (rows 3 and
  4, 55.6 and 55.2 cycles per document) are kept as context, their raw files are not.
- **Counters** (`tests/search_counters.rs`, `--features test-hooks`): the synthetic collection's test asserts the
  block path's `docs_scored` equal to the per-document path's (an explained search) and, new, that the heap was
  offered less than half of the scored documents on a long list and that at least one run had its norms held; the
  200k test ran once at the after head on the profile index (`counters-persia-after-r1.txt`): every count of the
  `term` and `and` rows equals the finding's (`docs/perf/data/2026-12-02-term-p99/counters-persia-r4.txt`), `from`
  39 734 documents scored, 408 kept, 291 threshold updates, 330 bounds; the µs column is context (a release test
  binary, no governor control of its own): `from` 470.4 against 798.6 there.
- **Mutation checks** (`mutations/`): one per step, the code broken on purpose, the targeted tests run, the exact
  bytes restored; §5.

## 2. The steps, on `search_single_term_split/w3/collect` (criterion means, µs, `--baseline before`)

| step | commit | what | `w3/collect` | against before | file |
|---|---|---|---|---|---|
| before | `1a295c5` | | **174.43** | | `criterion/criterion-before.log` |
| a | `5999684` | the threshold compared before `TopK::push` (`below_threshold` in the collector's closure) | 148.72 | −15.0 % | `criterion-a.log` |
| b | `b122c43` | norms of a 32-document run gathered from the held norms block, `min_norm` as a slice check, per-document fallback | 148.70 | −15.2 % (neutral on its own) | `criterion-b.log` |
| c | `b122c43` | scores as a slice (`score_run`), the threshold inside the matcher: `offer`/`keep`/`push` for candidates only | 124.65 | −28.9 % | `criterion-c.log` |
| d | `fbfdf0c` | `read_packed_block` one slot per step across the lanes; `load_freqs` as slice passes | 110.05 | −36.9 % | `criterion-d.log` |
| fix-up | `21b9522` | the held *prefix* of a run (a norms-block boundary costs the run's tail, not the run), one bounds check per norm | **108.76** | **−37.6 %** | `criterion-after.log` |

Step b was neutral because the per-document norm read already hit the held block; it is what lets step c compute
scores as a slice. Step d was taken because after a–c the decode was the largest share on the `w3/collect` profile
of the bench binary (decode symbols about 10.4 % against scoring about 9.2 % of a profile that includes the bench's
set-up; not kept as a file).

## 3. Where the `min_norm` check stays, and why not once per block

SPEC §7.3: a document whose norm is below its block's `min_norm` is corruption, "checked when it is scored"; and
15.2.19's rule (`docs/perf/2026-11-29-single-term.md` §6, `tests/segment/sections.rs::
the_block_path_skips_what_the_per_document_path_skips`): the block path scores exactly the documents the per-document
path scores, and stops mid-block once a kept hit raises the threshold to the block's bound. A check over the whole
block's norms before scoring would check documents past that stop, which the per-document path never reaches, and
fail searches it completes. So the check is made per run over the gathered norms (`norms.iter().all(|n| n >= m)`, one
vectorizable pass), and a run with a norm below `min_norm` goes down the per-document path, which fails at that
document after the same offers; a run that is not held (the first of a block, or one past the held norms block's end
for its tail) goes the same way, so a norms block is read exactly where the per-document path would read it. The
check costs a compare per document either way; what the slice form buys is the run shape, not the check.

## 4. Before / after

### 4.1 Per scored document on `from` (term-00114; `cycles-per-query.csv`, run 1 / run 2)

| | cycles per query | per scored document | `score` | `heap` | `collect` | `decode` (per decoded block) | `bound` | `alloc` | `other` |
|---|---|---|---|---|---|---|---|---|---|
| before, `1a295c5` (`persia-before-…-r1` / `-r2`) | 3.72 / 3.83 M | **93.7 / 96.4** | 40.5 / 43.6 | 11.4 / 11.1 | 8.3 / 8.4 | 20.1 / 20.6 (2 555 / 2 625) | 1.5 / 1.2 | 1.4 / 1.1 | 0.5 / 0.5 |
| after, `21b9522` (`persia-after-…-r1` / `-r2`) | 2.14 / 2.14 M | **53.9 / 53.9** | 21.2 / 20.9 | 1.3 / 1.3 | 2.9 / 3.1 | 15.1 / 15.8 (1 929 / 2 018) | 1.4 / 1.5 | 2.8 / 2.4 | 0.7 / 0.5 |
| context: after steps a–d at `fbfdf0c`, before the fix-up (csv rows 3 and 4; raw files overwritten) | 2.21 / 2.19 M | 55.6 / 55.2 | 21.7 / 21.4 | 1.5 / 1.2 | 3.0 / 2.7 | 15.9 / 16.2 | 1.2 / 1.3 | 2.4 / 2.7 | 0.9 / 1.3 |

The sampled fraction of the after records is 0.73 (the 500 ms start delay skips more of a shorter run) against
0.84–0.85 before; the division corrects it. The before numbers reproduce the finding's 92 / 90 within its range
(this session's records were taken right after a criterion run, CPU 87–88 °C against 73–84 there: cycles, not
time, so the difference is the cache and the pool's state, not the clock). The symbols behind the after categories
(`self-time/persia-after-term-00114-r1.txt`): `Pass::score_runs::<NormsCursor>` **36.4 %** (the run loop with
`held_prefix`, the slice check, `score_run` and `consider` inlined into it: `score`); `read_packed_block` 5.7 %,
`read_postings_block` 5.5 %, `load_freqs` 4.7 %, `Postings::entry` 4.5 %, `extent` 1.0 %, `cache::State::touch`
1.0 %, `Cursor::reader` 1.0 %, `read_run_into` 0.8 %, `Stream::block` 0.7 % (`decode`); the collector's closure 3.1 %
and `collect_where` 2.3 % (`collect`); `sift_down_range` 1.6 % and `TopK::push` 0.8 % (`heap`: offered only the
candidates); `shallow_advance` 1.3 %, `field_blocks` and `block_bound` (`bound`); `_int_malloc`, `_int_free`,
`malloc_consolidate` (`alloc`). Against the finding's before (`docs/perf/2026-12-02-term-p99.md` §4.1): the heap's
11–13 cycles are 1.3, the collector's 9–11 are 3, `score_block`'s 35–40 are 21, the decode's 20–24 are 15–16.

### 4.2 Criterion, the whole set (means, `criterion/criterion-before.log` at `1a295c5` against `criterion-after.log` at `21b9522`, criterion's change estimate)

| bench | before | after | change |
|---|---|---|---|
| `search_single_term_split/w3/collect` | 174.43 µs | **108.76 µs** | **−37.6 %** |
| `search_single_term_split/w100/collect` | 108.54 µs | 73.84 µs | −32.1 % |
| `search_single_term_split/w199/collect` | 13.47 µs | 14.14 µs | +5.0 % (27 documents over 13 segments: set-up, the day's range) |
| `search_single_term_split/w3/next`, `w100/next` (decode and iterate: step d alone) | 300.09, 165.49 µs | 197.77, 111.31 µs | −33.3 %, −33.2 % |
| `search_single_term_split/w3/next_score`, `w100/next_score` (the per-document path) | 422.39, 235.49 µs | 356.62, 201.56 µs | −15.3 %, −14.4 % |
| `search_single_term_split/{w3,w100,w199}/setup` | 7.65, 7.76, 6.82 µs | 7.70, 7.84, 6.75 µs | +1.2 %, +1.6 %, +1.6 % |
| `search_fixed_cost/term/current/execute` | 200.76 µs | **129.33 µs** | **−35.4 %** |
| `search_top10/term` | 144.29 µs | **72.54 µs** | **−49.4 %** |
| `search_top10/and` | 463.05 µs | 394.63 µs | −14.9 % |
| `search_top10/or`, `or50` | 1 114.1 µs, 24.55 ms | 1 114.6 µs, 23.41 ms | −0.5 %, −4.3 % |
| `search_top10/phrase`, `and_proximity` | 679.97, 555.08 µs | 622.20, 480.17 µs | −7.7 %, −12.4 % |
| `search_relaxed/plain`, `l0`, `off`, `l1` | 441.36, 449.13, 456.27, 869.62 µs | 419.83, 417.58, 416.77, 841.13 µs | −4.3 %, −5.7 %, −7.6 %, −3.0 % |
| `search_relaxed/l2`, `l3`, `l4`, `l5/recency`, `l5/static_rank` | 1.397 ms, 26.14 µs, 2.657 ms, 17.69 µs, 860.63 µs | 1.303 ms, 25.31 µs, 2.541 ms, 17.01 µs, 820.65 µs | −6.3 %, −1.8 %, −4.0 %, −3.9 %, −4.1 % |
| `search_relaxed/l3/tiers`, `l4/tiers`, `l3/two_letters` | 76.31 µs, 353.00 µs, 15.29 ms | 73.97 µs, 351.95 µs, 14.63 ms | −0.9 %, +0.4 %, −3.8 % |
| `search_relaxed/filters/never`, `filters/last_resort` | 275.81, 729.45 µs | 268.18, 698.37 µs | −2.0 %, −4.1 % |
| `search_relaxed/l0/compiled`, `l0/compiled_synonyms` | 454.47, 480.00 µs | 423.91, 438.89 µs | −5.7 %, −7.2 % |
| `search_relaxed/facets/top`, `deep`, `fill`, `fill/plain` | 11.68, 1.347, 12.34, 1.421 ms | 11.50, 1.263, 12.48, 1.287 ms | −1.1 %, −6.6 %, +1.8 %, −8.9 % |
| `search_relaxed/l2_every_step` | 11.92 ms | 11.47 ms | −3.3 % |

Every path that decodes blocks moved with step d (`w3/next` −33 %, `and` −15 %, `phrase` −8 %); the two-word and
relaxation rows, on the per-document path, moved a few percent, within the day's range or with the decode. The three
rises (`w199/collect` +5 %, `facets/fill` +1.8 %, `l4/tiers` +0.4 %) are a 14 µs bench and two 12 ms and 350 µs
benches that do not touch the block path; the before run ended at 88 °C and the after run at 87 °C
(`machine-state.log`), the two sets 1 h 20 min apart.

### 4.3 `bitpack/unpack` (ns per 128-value block; `criterion/criterion-bitpack-before.log` at `b122c43`, `criterion-bitpack-d.log` at `fbfdf0c`; `docs/benchmarks.md` has the dated throughput row)

| width | 1 | 4 | 8 | 13 | 20 | 32 |
|---|---|---|---|---|---|---|
| before | 71.5 | 79.4 | 87.0 | 100.8 | 132.1 | 165.2 |
| after (step d) | **43.6** | **44.1** | **43.7** | **49.9** | **52.8** | **44.8** |

The same bytes decode to the same values for every width (`bitpack::tests`: the golden layouts, every width's
extremes, the round trips; `fuzz/fuzz_targets/bitpack.rs` unchanged). A block's docids and frequencies are two unpacks
of its width, about 100–200 ns of the 2 600 cycles the finding measured per block; the decode category went from 20–24
to 15–16 cycles per document (§4.1), the rest of it is §6's.

## 5. Mutation checks (`mutations/`; one per step, the exact bytes restored after each)

| step | mutant | caught by |
|---|---|---|
| a | `below_threshold` always `false` (no pre-check) | `search::tests::the_block_path_looks_at_the_watch…` (`keep` would see every match) and, with `test-hooks`, `search_counters::single_term_counters_reconcile…` ("w3: 8364 of 8364 scored documents offered to the heap, 628 kept") |
| b | the slice `min_norm` check removed | `sections::a_norm_below_its_block_min_norm_fails_the_search`, `sections::the_block_path_skips_what_the_per_document_path_skips` |
| b | the gathered norm the next document's (`get(i + 1)`) | `search::tests::the_block_path_looks_at_the_watch…` (cargo stops at the first failing binary; `tests/block_path.rs` compares scores bit for bit and fails too) |
| c | the run's norms misaligned by one against its frequencies | `db::relaxed::tests::random::the_cascade_ranks_pages_and_prunes_as_one_ranking`, `facets::every_page_counts_the_facets_of_a_page_holding_every_hit`, `search::phrase::tests::stacked_document_tokens…`, the looks test |
| c | the pass never stops at the bound | `sections::the_block_path_skips_what_the_per_document_path_skips` |
| c | a document below the threshold not counted as scored | `search::tests::the_block_path_looks_at_the_watch…` (the looks drift) |
| d | the unpacked value shifted by one bit | `bitpack::tests::every_width_round_trips_its_extremes`, `decode_consumes_exactly_the_packed_length`, `golden_width_1_lanes` |
| d | the `max_tf` check removed from `load_freqs` | `sections::postings_and_skip_rules` |
| fix-up | `held_prefix` never holds (the slice path never taken) | `block_path::held_prefix_is_the_run_inside_the_held_norms_block`, `search_counters::single_term_counters_reconcile…` (`norm_runs_held` 0), while the four equivalence tests of `block_path.rs` still pass: the two paths are the same by construction, which is why the counter exists |

Not a bug, so no test can tell: a pre-check of `score <= t` instead of `score < t` (a tie loses to the kept hit on
docid either way, SPEC §7.3) and a stale threshold in the matcher (looser, never wrong).

## 6. What the 54 cycles still hold, and what is not opened here

By the after record (`self-time/persia-after-term-00114-r1.txt`, cycles per scored document from §4.1):

- **`score` 21**: the run loop, `Pass::score_runs` 36.4 %. Its floor is `score_tf`'s division (`top − top_k1 / (k1 +
  tf)`, bit-for-bit the per-document path's, SPEC §7.2's monotonic form): a `divsd` every document, about 4–5
  cycles of throughput on this core, plus the norm gather (one bounds check), the slice check, the threshold compare
  and `consider`'s bookkeeping. Tantivy's 10 cycles for its whole loop is an `f32` division with the norm from a byte
  array and no bound check. Getting under the division means another score form (not this leaf: SPEC §7.2 and the
  bound's bit-for-bit argument).
- **`decode` 15–16**: `read_packed_block` 5.7 % (3 cycles; the SIMD version is 15.2.1), `read_postings_block` 5.5 %
  (the header, the delta decode with its per-value overflow check, the last-docid check: 3 cycles), `load_freqs` 4.7 %
  (the run read, the slice max and shift: 2.5), `Postings::entry` 4.5 % and `extent` 1.0 % (the skip entries read
  again for every block's extent, three `entry` calls per `extent`, an `extent` per `load_block` and per
  `load_freqs`: about 3 cycles), the block cache's `touch`, `reader`, `block` 2.7 % (1.5).
- **`collect` 3, `alloc` 2.6, `bound` 1.4, `heap` 1.3**: the collector's loop per block and per look, the request's
  allocations, the block bounds, the heap for the candidates.

Opened as **ROADMAP 15.2.35** (v1.0): the decode's remaining scalar work above the unpacking, the skip entries re-read
per block (`extent` twice per block) and the delta decode's per-value check, about 5–6 cycles per document, measured by
this record's `decode` column. Not opened: the division (SPEC §7.2), the SIMD unpacking (15.2.1), and the number of
documents scored, which is 15.2.33's (the tight per-block bound: on `from`, 39 734 scored where Tantivy scores 14 889
at the same thresholds). The harness rows are in `docs/benchmarks/compare-2026-12-02-200k-after-15.2.34.md`.
