# Fix: the decode's scalar work above the unpacking (ROADMAP 15.2.35)

Status: re-measurement, fix and before/after, 2026-12-03. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its record, bench or run id and its file under `docs/perf/data/2026-12-03-decode-scalar/`
(its `README.md` names each file); nothing here is a product claim. The leaf comes from
`docs/perf/2026-12-02-block-path-cost.md` §6 (after 15.2.34): on `from` (term-00114) a scored document cost 15–16
cycles of decode, about 3 of them the bit unpacking (15.2.1's), and three causes above it: the skip entries read again
for every block's extent (`Postings::entry` 4.5 %, `extent` 1.0 %), the delta decode's per-value overflow check
(`read_postings_block` 5.5 %) and the frequencies' run read (`load_freqs` 4.7 %, `read_run_into` 0.8 %).

**In one paragraph.** 15.2.33 (merged as `105750a`) changed how the walk holds skip entries and made block-max WAND
skip 283 of `from`'s 324 blocks, so the profile was taken again on `origin/main` before any code (§2). Of the three
causes, the skip entries read again are no longer a cost of their own (`Postings::entry` is not a symbol any more,
`extent` is 0.6 %): that part of the leaf is **dropped**, not optimized. The other two remain and are fixed (§3): a
full block's gaps are decoded without a per-value overflow check when `prev + 128 · 2^w ≤ 2^32` (the same values, the
same `Corruption::ValueOverflow` otherwise), and `load_freqs` checks `max_tf` and shifts the frequencies in one pass
instead of an emulated unsigned maximum and a second pass. The changed functions' own cost on `from` fell from 9.3–12.5
to 5.9–7.2 cycles per scored document (every record, alternating base and head, `changed-functions.csv`);
`search_single_term_split/w3/collect` −4.1 %, `w3/next` −0.7 % (−3.3 to −3.8 % in the alternating A/B);
the `decode` column of the `from` record went from 49.8 / 45.2 to 44.4 / 40.0 cycles per scored document. It does not
go "toward 10": since 15.2.33 that column is mostly what §2 names, outside the leaf. Two eligible `benches/compare` rows
at the head read `term` p99 at **1.94x** Tantivy on both runs, under DECISION.md's 2x line, where two same-afternoon
rows at the base read 2.19x and 2.03x (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.35.md`).

## 1. Method

- **Machine**: the 15.2.8 machine, AMD Ryzen 5 3600 (6 cores, 12 threads), Linux 7.0.0-31, rustc 1.99.0. The profiling
  state was read back before and after every run and never changed (`machine-state.log`: 13:03:48 by hand at the
  session's start, 13:08:40 before the first chain, then every run's before and after read through 14:45:03, all
  `12 performance`, `perf_event_paranoid 1`, `kptr_restrict 1`; the 1-minute load and the CPU temperatures at each
  read are in the log). The desktop's own processes ran all along.
- **Heads**: base = `origin/main` `105750a` (15.2.33 merged), built in a worktree with its own target directory, so its
  binaries stayed for the A/B (`binaries-base.sha256`); head = `c7270de`, the leaf's code commit
  (`binaries-c7270de.sha256`). The branch's first commit, `bb0edcb` (15.2.36), changes only `benches/compare`'s
  driver: the engine and `adapter-persia`'s query path are the base's. Every cargo command ran through the session's
  serialized wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at 16 GiB), one at a time; no cargo ran
  between a build and its measurements.
- **Index**: `profile-persia-t33-after`, the 200k index 15.2.33 rebuilt to the base's shape (six segments,
  84 250 720 bytes, `from`'s views `16382+2013+2011+1969+2013+16847`; `perf-from.sh` refuses any other size). The
  format did not change since, so base and head read the same file.
- **Counters** (`tests/search_counters.rs::counters_on_the_200k_index`, release, `test-hooks`), twice at each head on
  that index (`counters-base-r1.txt`, `-r2`; `counters-c7270de-r1.txt`, `-r2`): every count of the `term` and `and`
  rows is equal across the four files and equal to 15.2.33's after counts
  (`docs/perf/data/2026-12-02-skip-pairs/counters-after-r1.txt`); `from` 41 235 `df`, 324 blocks, **42 decoded**, 283
  skipped, **5 364 documents scored**. The µs column is context.
- **Profiles**: 15.2.34's method (`docs/perf/2026-12-02-term-p99.md` §1, `docs/perf/2026-12-02-block-path-cost.md`
  §1): `perf record -e cycles:u -F 4000 -D 500` of `adapter-persia profile --queries q/term-00114.jsonl --kinds term
  --passes 5000 --warmup-passes 5`, `perf report --no-children --sort sym -g none --percent-limit 0.25`
  (`self-time/`), the event count divided by the sampled fraction of the timed passes and by `from`'s 5 364 scored
  documents (`cycles-per-query.csv`; `scripts/perf-from.sh`, `scripts/derive.sh`, 15.2.34's `classify.awk`
  unchanged). Two records at each head, each right after that head's criterion run (`persia-base-term-00114-r1`,
  `-r2`, 13:21:07–08; `persia-c7270de-term-00114-r1`, `-r2`, 13:46:45–46). **One weakness of the method here**: since
  15.2.33 `from` takes 0.13–0.15 ms, so 5 000 passes last 0.7 s and the 500 ms start delay leaves a sampled fraction
  of 0.46–0.52 and 5–6 K samples per record (15.2.34's had 14 K); the two records of one head differ by up to 10 % on
  the whole query. So, labelled **context**, longer records of the same command with 50 000 passes (109–122 K
  samples, fraction 0.95–0.96): two at the base (`…-r1-p50000`, `-r2-p50000`), then base and head alternating twice
  (`persia-base-ab1-…`, `persia-c7270de-ab1-…`, `-ab2-…`). And two head records taken right after the builds, before
  the head's criterion run (`persia-c7270de-term-00114-prebench-r1`, `-r2`: `after.sh`'s criterion step failed and its
  records ran early, §5), kept as context.
- **The changed functions alone** (`changed-functions.csv`, `scripts/symcost.sh`): each record's self share of
  `read_postings_block`, `load_freqs` and `read_run_into` times its cycles per query, per decoded block (/ 42) and per
  scored document (/ 5 364). That isolates the change from the whole query's record-to-record noise.
- **Microbenches** (`crates/persia-engine/benches/search.rs`): the base binary ran `--save-baseline t35-before` over
  `search_single_term_split`, `search_fixed_cost/term/current/execute`, `search_top10/` and `search_relaxed/`
  (`criterion/criterion-before.log`, 13:13:49 to 13:21:06); the head binary the same set `--baseline t35-before`
  (`criterion/criterion-after.log`, 13:39:13 to 13:46:44). Rows flagged as regressed were then run alternately, base
  and head binaries, twice each (`ab/`, 13:48 to 14:03:29, each binary with its own `CRITERION_HOME`). Criterion
  defaults (3 s warm-up, 5 s measurement, 100 samples).
- **Mutation checks**: `scripts/mutate.sh`, each mutant's failing tests in `mutations/`, the exact bytes restored
  after each (compared with copies of the files taken before).

## 2. The re-measurement on `origin/main`: what the profile still names

Shares of `from`'s cycles (`self-time/`; records r1 / r2, then the long context records r1 / r2):

| symbol | 15.2.34's after (`persia-after-term-00114-r1`, 312 blocks decoded) | base, r1 / r2 | base, 50 000 passes, r1 / r2 | the leaf's cause |
|---|---|---|---|---|
| `Postings::entry` | 4.5 % | below 0.25 % (not listed) | below 0.25 % | skip entries read again |
| `Postings::extent` | 1.0 % | 0.43 / 0.46 % | 0.60 / 0.57 % | skip entries read again |
| `Reader::read_postings_block` | 5.5 % | 3.05 / 2.61 % | 2.68 / 2.80 % | the delta's per-value check |
| `Postings::load_freqs` + `read_run_into` | 4.7 + 0.8 % | 2.53 + 0.44 / 2.24 + 0.33 % | 2.31 + 0.30 / 2.43 + 0.29 % | the freqs run read |
| `Reader::read_packed_block` | 5.7 % | 3.38 / 3.65 % | 3.05 / 3.20 % | (15.2.1's SIMD leaf) |
| `Postings::load_entries` | not listed | 5.89 / 5.81 % | 6.17 / 6.36 % | none |
| block cache: `State::touch`, `get_item`, SipHash `write`, `hash_one`, the `HashMap` lookup, `VecDeque::retain` | 1.0 % (`touch`) | 6.71 / 6.96 % | 6.38 / 6.36 % | none |
| `field_blocks` + `shallow_advance` (`bound`) | 2.61 % (1.28 + 1.33) | 6.90 / 6.96 % | 6.28 / 6.24 % | none |

- **The skip entries read again are gone as a cost of their own.** 15.2.33 keeps each entry's walk data in a 32-byte
  `Entry` vector and its pairs beside it, and `entry` now inlines to a vector read: the symbol no longer reaches the
  report's 0.25 % floor, and `extent` (two calls per decoded block, one from `load_block`, one from `load_freqs`) is
  0.4–0.6 %. Keeping a block's extent would save one of the two calls, about 0.3 % of the query, below the records'
  own spread. **Dropped**, as the session's instructions say for a cause the profile no longer names: no code.
- **The delta's per-value check is still there.** The annotation of `read_postings_block` (`annotate/base-r1-p50000-
  read_postings_block.txt`) puts most of the symbol in the delta loop, two values per iteration, each with a
  `shr $32` and a `jne` to the overflow exit.
- **The freqs run read is still there**, and not where 15.2.34 left it: `load_freqs`' samples
  (`annotate/base-r1-p50000-load_freqs.txt`) sit in the `max_tf` check's slice maximum, an unsigned 32-bit maximum the
  baseline x86-64 target (SSE2) has no instruction for, emulated with `pxor`, `pcmpgtd`, `pand`, `pandn` and `por`,
  then in the second pass that adds one to every value.
- **What else the profile names, outside the leaf.** The `decode` column of 15.2.34's method counts by symbol
  (`classify.awk`), and since 15.2.33 most of it is work the leaf does not own: `load_entries`, the first read and
  validation of all of `from`'s 324 skip entries (each one's offsets, last docid and bounding pairs checked) so
  that 283 blocks can be skipped, 5.8–6.4 %; and the block cache's per-access work, 6.4–7.0 %, of which SipHash
  (`RandomState`) on the cache key alone is 1.5–2.4 %. Per decoded block the `decode` column is now 5 770–6 360 cycles
  against 15.2.34's 1 930–2 020: not the decoding of a block costing three times more, but 42 blocks carrying the
  skip-entry reads and cache lookups of 324. Opened as **ROADMAP 15.2.38**.

## 3. The fix (`c7270de`)

- **The gaps' overflow check, hoisted** (`persia-format`, `delta::decode_packed_in_place`, called by
  `Reader::read_postings_block`). `read_packed_block` leaves every gap below `2^w`, so 128 gaps after `prev` reach at
  most `first_after(prev) + 128 · 2^w − 1`. When that is at most `u32::MAX`, no value can overflow and none is
  checked: a running `u32` sum, the `+ 1` of each gap computed off the dependency chain. Otherwise the block goes
  through `decode_in_place` as before, checking every value. The same values in both cases, and the same
  `Corruption::ValueOverflow` at the block's start. The bound is computed in a `u64` with checked steps; a width-32
  block never takes the unchecked path (128 · 2^32 > 2^32), and neither does a tail block (`read_postings_tail` keeps
  `decode_in_place`: its varints have no width). On this index every segment holds fewer than 2^18 documents, so
  no gap needs more than 18 bits and every full block takes the unchecked path. The head's annotation
  (`annotate/c7270de-r1-read_postings_block.txt`): the loop unrolled four times, no branch per value.
- **The frequencies' check and shift, one pass** (`persia-engine`, `Postings::load_freqs`): each value is shifted by
  one and flagged when it is at or above the block's `max_tf` (`tf + 1 > max_tf`, `u32::MAX` included). The error is
  the block's `a frequency above its block's max_tf` at the run's start, whichever value is over, as before. On that
  error the slice is left shifted where it used to be left unshifted: nothing reads it (`tfs_of` is not set, and every
  caller ends the iterator on the error). The head's annotation (`annotate/c7270de-r1-load_freqs.txt`): one compare,
  one `por` and one add per four values.
- **No on-disk change; the same bytes decode to the same values.** `cargo test -p persia-format` (the golden blocks,
  `postings_props`, `postings_corruption`, `delta_props`) and `cargo test -p persia-engine` pass unchanged
  (78 suites, `search_counters` with `test-hooks` too); the counters are identical before and after (§1).
  New tests: `delta::tests::the_hoisted_check_keeps_the_values_and_the_overflow` (at every width 0–32 and 1, 2, 127 and
  128 gaps: the widest gaps at the bound's edge end at `u32::MAX` exactly, one docid later they are refused, zero gaps
  one later pass; both decoders compared on each case) and
  `postings_corruption::the_hoisted_overflow_check_matches_the_reference` (a proptest: random packed gaps of every
  width, `prev` drawn near three anchors per width, where the widest gaps just fit, where random gaps cross
  `u32::MAX` and where any gap does, read by `read_postings_block` against the SPEC reference decoder: the same docids
  or the same error at the same offset, and the reader unmoved on error).

## 4. Before / after

### 4.1 `from` (term-00114), per scored document (`cycles-per-query.csv`; 15.2.34's method)

| record | cycles per query | per scored document | `score` | `heap` | `collect` | `decode` (per decoded block) | `bound` | `alloc` | `other` |
|---|---|---|---|---|---|---|---|---|---|
| base `105750a`, `persia-base-term-00114-r1` / `-r2` | 1.06 / 0.96 M | 198.1 / 178.8 | 37.5 / 34.7 | 6.9 / 6.6 | 13.4 / 11.7 | **49.8 / 45.2** (6 357 / 5 772) | 13.7 / 12.4 | 17.8 / 12.2 | 11.6 / 10.5 |
| head `c7270de`, `persia-c7270de-term-00114-r1` / `-r2` | 1.00 / 0.97 M | 187.4 / 181.6 | 39.8 / 40.1 | 7.0 / 6.7 | 10.8 / 11.0 | **44.4 / 40.0** (5 676 / 5 105) | 12.4 / 11.7 | 16.4 / 17.6 | 11.1 / 12.2 |
| context: base, 50 000 passes, r1 / r2 | 1.05 / 1.04 M | 196.4 / 194.0 | 39.2 / 39.0 | 7.4 / 7.4 | 13.0 / 12.0 | 48.2 / 48.7 (6 154 / 6 214) | 12.3 / 12.1 | 17.6 / 17.0 | 11.3 / 11.7 |
| context: alternating, 50 000 passes: base ab1, head ab1, base ab2, head ab2 | 0.96, 1.05, 1.06, 0.99 M | 179.1, 195.8, 197.5, 184.5 | | | | 45.9, 46.0, 51.5, 43.4 | | | |
| context: head right after its builds, `-prebench-r1` / `-r2` | 0.97 / 0.90 M | 181.1 / 168.3 | | | | 43.9 / 38.3 | | | |

The `decode` column fell by about 5 cycles per scored document on the method's records (49.8 / 45.2 to 44.4 / 40.0),
but the records' spread is as large as the change: one long base record (ab2, 51.5) sits above every head record and
another (ab1, 45.9) at the level of one (ab1, 46.0). The whole query moves by ±10 % between records at either head,
more than the 2–3 % this change can remove.

### 4.2 The changed functions alone (`changed-functions.csv`)

| records | `read_postings_block` per decoded block | `load_freqs` + `read_run_into` per decoded block | the three per scored document |
|---|---|---|---|
| base: r1, r2, two at 50 000 passes, ab1, ab2 | 772, 596, 672, 694, 675, 784 | 752, 587, 655, 674, 661, 815 | **11.9, 9.3, 10.4, 10.7, 10.5, 12.5** |
| head: r1, r2, ab1, ab2, prebench r1, r2 | 481, 480, 503, 469, 437, 402 | 397, 327\*, 418, 391, 317\*, 346\* | **6.9, 6.3, 7.2, 6.7, 5.9, 5.9** |

Every head record is below every base record: the delta loop from 596–784 to 402–503 cycles per 128-docid block, the
frequency pass from 587–815 to 317–418 (391–418 on the head records that list `read_run_into`; \* marks a record
where it fell below the report's 0.25 % floor and counts as 0, a lower bound by up to about 55 cycles per block),
**4 to 5 cycles per scored document**, about the "5–6 cycles" 15.2.34's §6
expected from the three causes together, of which the one dropped here was worth about one.

### 4.3 Criterion (means, `criterion/criterion-before.log` at `105750a` against `criterion/criterion-after.log` at `c7270de`; then the alternating A/B, `ab/`)

| bench | before | after | criterion's change | A/B round 1: base / head | A/B round 2: base / head |
|---|---|---|---|---|---|
| `search_single_term_split/w3/next` | 183.04 µs | 181.26 | −0.7 % | 189.09 / 181.86 | 184.74 / 178.73 |
| `search_single_term_split/w3/collect` | 109.64 | 105.22 | **−4.1 %** | 111.30 / 106.55 | 108.27 / 105.16 |
| `search_single_term_split/w100/next_score` | 199.41 | 203.66 | +1.8 % (flagged) | 205.72 / 200.36 | 200.97 / 198.47 |
| `search_single_term_split/w199/collect` | 14.489 | 14.690 | +2.0 % (flagged) | 14.984 / 14.592 | 14.719 / 14.790 |
| `search_single_term_split/w3/setup`, `w199/setup` (code not changed) | 8.143, 7.008 | 8.296, 7.225 | +1.4 %, +2.2 % (flagged) | 8.432 / 8.564, 7.163 / 7.049 | 8.319 / 8.072, 7.114 / 7.036 |
| `search_fixed_cost/term/current/execute` | 77.770 | 75.998 | −2.4 % | 78.672 / 76.928 | 76.848 / 75.881 |
| `search_top10/term` | 34.747 | 33.863 | −3.1 % | 34.879 / 33.942 | 34.482 / 33.102 |
| `search_top10/and` | 368.51 | 378.34 | +2.7 % (flagged) | 381.21 / 381.37 | 371.94 / 373.66 |
| `search_relaxed/l3` | 24.656 | 26.162 | +7.4 % (flagged) | 24.504 / 24.904 | 24.342 / 24.446 |
| `search_relaxed/l3/tiers` | 74.640 | 77.847 | +5.3 % (flagged) | 76.928 / 77.134 | 74.289 / 74.879 |
| `search_relaxed/l5/recency` | 16.721 | 17.345 | +5.7 % (flagged) | 17.329 / 17.514 | 16.630 / 17.262 |
| `search_relaxed/l5/static_rank` | 808.62 | 854.59 | +4.6 % (flagged) | 838.11 / 840.10 | 812.24 / 825.54 |
| `search_relaxed/filters/never` | 279.76 | 286.97 | +2.5 % (flagged) | 279.80 / 284.36 | 276.41 / 277.92 |
| `search_relaxed/facets/fill/plain` | 1.2972 ms | 1.3084 | +2.7 % (flagged) | 1.3177 / 1.3201 | 1.2952 / 1.2899 |

- **The walk rows do not regress.** Run alternately, no `search_single_term_split` row of the head is above the
  base's by more than 0.6 % in either round (`w3/next_score` +0.5 % in round 1, `w199/collect` +0.5 % and
  `w199/next_score` +0.1 % in round 2) but `w3/setup` in round 1 (+1.6 %, code this leaf does not touch), and
  `w3/next` (−3.8 %, −3.3 %) and `w3/collect` (−4.3 %, −2.9 %) are down in both rounds. The after run's flags on
  `w100/next_score` and `w199/collect` came with the same flags on the `setup` rows, which run no changed code: heat.
- **The flagged `search_relaxed` and `search_top10/and` rows** read between −0.4 % and +3.8 % in the A/B, the largest
  `l5/recency`'s round 2 (+3.8 %, a 17 µs bench whose base moved 4.0 % between its own two rounds). Each within 4 %,
  the size of the base's own moves between its two rounds on these rows (0.7 to 4.0 %). The rest of the set
  (`criterion-after.log`): `search_top10/term` −3.1 %, `or50` −4.3 %, `search_relaxed/plain` −3.1 %, `facets/fill`
  −3.5 %, the others within ±2 %.

### 4.4 The `benches/compare` rows

Two eligible runs at the head, `2026-12-03T1706-200k-c7270de1df44` and `2026-12-03T1715-200k-c7270de1df44` (15.2.36's
ids), and, labelled context, two eligible runs at the base the same afternoon, `2026-12-03-200k-105750ac7540-run1` and
`-run2`: `term` p99 0.248 and 0.248 ms against Tantivy's 0.128 and 0.128 (**1.94x, 1.94x**), the base 0.269 and 0.258
against 0.123 and 0.127 (2.19x, 2.03x); 15.2.33's after rows of the night before, 0.272 and 0.267 (2.11x, 2.10x). The
tables, the ranges and DECISION.md's reading are in `docs/benchmarks/compare-2026-12-03-200k-after-15.2.35.md`.

## 5. Tests, mutations, and one failed step

- **Mutations** (`mutations/summary.txt`; `scripts/mutate.sh`, the targeted tests of `persia-format` (lib,
  `postings_corruption`, `postings_props`) or `persia-engine` (`segment`, `block_path`), the exact bytes restored after
  each):
  - m1, the hoisted check always skipped (`reach <= u64::MAX`): **the leaf's mutation, a block whose gaps overflow must
    still fail.** Failed: `delta::tests::the_hoisted_check_keeps_the_values_and_the_overflow`,
    `postings::tests::overflow_is_corrupt_at_block_start`, `full_block_readers_match_spec_reference`,
    `the_hoisted_overflow_check_matches_the_reference`, `every_bit_flip_in_a_full_block_is_detected_or_harmless`.
  - m2, the width ignored in the bound (`2^0` per gap): the same five.
  - m3, the bound 128 too generous: the unit test and `overflow_is_corrupt_at_block_start`. The proptest's draws
    (uniform bytes, ±3 000 around its anchors) could not reach it: random gaps sum to about half the maximum, and only
    the widest gaps pass `u32::MAX` within 128 of the edge. The range review found it; the fix-up draws all-ones gaps a
    third of the time and `prev` within ±200 of the anchors half the time, and m3 then fails the proptest too (three
    runs, `mutations/summary.txt`).
  - m4, the frequency check off by one (`>` for `>=`), and m5, the frequency check removed:
    `sections::postings_and_skip_rules` (its "a frequency above its block's max_tf" cases).
- **One failed step, recovered.** `after.sh` looked for the head's bench and counters binaries by an absolute path,
  and the main checkout's build logs print a relative one: the copies failed, so its counters and criterion steps
  exited 127 and only its `perf` records ran, right after the builds. Those two records are kept as context
  (`-prebench-`); `after2.sh` copied the same binaries (no source change, no cargo in between), ran the counters, the
  criterion run and the two records in the base chain's order. Both chains' logs are `after.out` and `after2.out`.

## 6. What the leaf's [T] asked, and what is left

- `search_single_term_split/w3/next` and `w3/collect` before/after: −0.7 % and −4.1 % (criterion), −3.3 to −3.8 % and
  −2.9 to −4.3 % (A/B). The `decode` column of the `from` record: 49.8 / 45.2 to 44.4 / 40.0, **not toward 10**: the
  three causes were worth about 6 cycles of it, of which the change removes 4 to 5 (§4.2); the rest of the column is
  15.2.38's. `cargo test -p persia-format` and the segment tests unchanged; the mutation of a hoisted overflow check
  fails (m1).
- **Opened, ROADMAP 15.2.38** (v1.0): on a list whose blocks are mostly skipped, the skip entries' first read and
  validation (`load_entries`, 5.8–6.4 % of `from` on the base records r1, r2 and the two 50 000-pass ones) and
  the block cache's per-access cost (6.4–7.0 %, SipHash on the key 1.5–2.4 %) are now the decode column's largest parts.
- **Not opened**: the bit unpacking (`read_packed_block` 3.05–3.65 %, the same four records) is 15.2.1's SIMD leaf;
  `score_runs` (16.9–18.1 %) is
  the division 15.2.34's §6 describes.
