# Fix: a `projection: "none"` hit on a small cache costs no more than its row read did (ROADMAP 15.2.26)

Status: measurement and fix with its before/after, 2026-11-30. Internal, single desktop, not publishable
(BENCHMARKS.md §1, §12). Every number names its bench id, file or head; nothing here is a product claim. Follows
`docs/perf/2026-11-30-cache-sweep.md` §2.2 item 7 and §4 (at head `06ce33c`, with a cache under 4 MiB on the 200k
index, `none` is slower than `all`, that is, than the row path 15.2.20 replaced, with about the same misses per
query; §4 named two candidates: the ends' block decoded twice per record read, or the ids' blocks decoding slower
than the rows') and `docs/perf/2026-11-30-projection-none.md`.

## 1. Measurement: which read costs the extra

Two measurements, one on a synthetic segment and one on the 200k index, at head `18f2669` (after 15.2.24).

### 1.1 `segment_record_reads` (criterion, `crates/persia-engine/benches/segment.rs`, new; means per 1 000 reads)

A segment of 50 000 documents with 7-digit ids and rows of about 60 words, 16 KiB blocks, opened with a block cache
of 0 (every read decodes), of one block (20 KiB: a record's two ends hit the block the first end decoded, and the
record's bytes evict it) and of 64 MiB (every block a hit). The difference `no_cache − one_block` is one decode of
the ends' block; `one_block − all` is one ends' decode plus one bytes' decode.

| bench id | per 1 000 reads | per read | reading |
|---|---|---|---|
| `id_of/no_cache` | 67.3 ms | 67.3 µs | three decodes |
| `id_of/one_block` | 48.5 ms | 48.5 µs | two decodes: the ends' block once, the ids' block |
| `id_of/all` | 0.388 ms | 0.39 µs | no decode |
| `document/no_cache` | 72.8 ms | 72.8 µs | three decodes |
| `document/one_block` | 53.4 ms | 53.4 µs | |
| `document/all` | 0.715 ms | 0.71 µs | the CBOR decode |

So on this segment an ends' block decode costs **18.8 µs** (`IdList`) against **19.3 µs** (`DocStore`), the same,
and a bytes' block **29.3 µs** (ids) against **33.4 µs** (rows): the synthetic ids' blocks decode a little
*faster* than the rows'. Which is not what the 200k index shows (1.2): the bench's ids (`1 000 000 + 7 919·i mod
9 000 000`, a regular sequence) compress well, the corpus's do not, and the bench is kept as the fixture for the
ends' cost and the per-section split, not for the ids' decode.

### 1.2 The 200k index (`adapter-persia profile`, the root profile's index, `term` and `and`, 20 passes, two repetitions, p50 ms, rep 1 / rep 2, and misses per query)

`/tmp/persia-wave8/l6/before-rep<n>-<size>-<projection>-<row>.json`, at head `18f2669`, the cells at 0, 20 KiB (one
block), 1 MiB and 64 MiB:

| cache | `term/none` p50, misses | `term/all` | `and/none` | `and/all` |
|---|---|---|---|---|
| 0 | 0.816 / 0.797, 58.1 | 0.726 / 0.725, 58.3 | 0.502 / 0.496, 58.7 | 0.463 / 0.457, 58.8 |
| 20 KiB (one block) | 0.643 / 0.632, 48.3 | 0.558 / 0.565, 48.5 | 0.402 / 0.405, 49.4 | 0.361 / 0.361, 49.5 |
| 1 MiB | 0.564 / 0.566, 31.5 | 0.536 / 0.544, 33.3 | 0.368 / 0.372, 40.3 | 0.358 / 0.363, 41.0 |
| 64 MiB | 0.083 / 0.082, 0 | 0.088 / 0.086, 0 | 0.088 / 0.087, 0 | 0.090 / 0.090, 0 |

Read as the bench's columns: from 0 to one block the misses fall by 9.8 per query (the ten hits' second end read,
which hits the block the first decoded) and the p50 by **0.169 ms** (`term/none`) against **0.164** (`term/all`):
the ends' block of the `IdList` costs the same to decode as the `DocStore`'s (16.9 against 16.4 µs per hit), so
**the ends' block read twice is not the extra**, it is paid alike on both paths. From one block to everything
cached, both paths lose ten ends' decodes, ten bytes' decodes and the same postings and term-info decodes (about
28 per query, the same misses on both projections): `none` falls 0.555 ms, `all` 0.475, and the 0.080 ms of
difference over ten hits is **the ids' block decoding 7.5–8 µs slower per hit than the row's block** (on `and`,
whose page reads are the same but whose list reads overlap on the pool, 4.5 µs). That is the whole of the gap
(`none` − `all` at 0: 0.081 ms at p50 on `term`, 0.040 on `and`). Why: the corpus's ids are 7-digit numbers in no
order, which zstd keeps mostly as literals, decoded through its Huffman tables; a 16 KiB block of English text
decodes through long matches. (`crc32c` is the same per block on both.)

## 2. The fix chosen, measured, and not landed in this batch

The leaf's first option, the record ends kept decoded per open segment, would spare both paths the same two ends'
decodes per hit (about 34 µs per query at a cache of 0) and leave the gap as it is: it is not the extra. The second,
the row path when the cache is below a threshold, would meet the [T] by construction and make where `none` is
read from depend on the cache's size (a SPEC §7.5.1 sentence and a corruption attribution that change with a
setting), for a threshold that moves with the index (the 200k and 500k grids cross at 4 and 8–16 MiB). The cause
is the ids' blocks decoding slowly, and the format already lets the writer choose the codec per block (SPEC §5.2:
`None` or zstd, recorded in the block's header; a reader takes either). So the fix chosen is: **the writer stores
the `IdList`'s and `BlobRefs`' blocks with codec `None`** (`record_array` in
`crates/persia-engine/src/segment/write/store.rs`; the `DocStore` keeps zstd). Nothing moves on disk, no reader
changes, no format version or feature flag: an older segment reads as before, a new one reads its ids by a CRC
check and a copy instead of a zstd decode. The cost is bytes on disk (the `IdList` no longer shrinks) and new
golden database files beside the kept ones (SPEC §15: a format version is frozen once tagged, which v1.0 is not).

It was built and measured (§3), and **it is not in this batch's PR**: its crash test found a recovery issue that
is its own change (§4). The writer change, the SPEC §5.3.6 sentence, the golden-fixture tests (the two older files
kept and opened by new tests, two new byte-stability files) and the CHANGELOG line are to land with ROADMAP 15.2.27's
fix, after that fix's own review.

## 3. After, measured on a scratch build: the same cells on an index written by the new writer

The 200k profile index was built again by `adapter-persia trial` at the writer change (`correctness_only: true`,
the same config as the root profile's, `data/work/profile-persia-ids/`, correctness pass green, two settling runs,
then byte-identical before and after the cells; `/tmp/persia-wave8/l6/after-rep<n>-<size>-<projection>-<row>.json`,
20 passes, two repetitions, p50 ms rep 1 / rep 2, misses per query). **On disk: 81 739 400 → 83 936 232 bytes
(+2 196 832, +2.7 %)**, the `IdList`'s ends and ids no longer compressed; the cache holds decoded bytes, so the
working sets of the sweep are unchanged.

| cache | `term/none` p50, misses | `term/all` | `and/none` | `and/all` |
|---|---|---|---|---|
| 0 | **0.132 / 0.133**, 58.1 | 0.724 / 0.731, 58.3 | **0.159 / 0.153**, 58.7 | 0.457 / 0.460, 58.8 |
| 20 KiB | 0.141 / 0.146, 48.3 | 0.559 / 0.557, 48.5 | 0.153 / 0.160, 49.3 | 0.365 / 0.366, 49.5 |
| 1 MiB | **0.138 / 0.137**, 31.5 | 0.536 / 0.525, 33.3 | **0.154 / 0.151**, 40.2 | 0.366 / 0.360, 41.0 |
| 8 MiB | 0.101 / 0.101, 5.1 | 0.383 / 0.384, 17.7 | 0.124 / 0.123, 11.4 | 0.272 / 0.276, 17.6 |
| 64 MiB (the default) | 0.083 / 0.082, 0 | 0.085 / 0.088, 0 | 0.088 / 0.088, 0 | 0.089 / 0.089, 0 |

Against §1.2's before: at a cache of 0 and of 1 MiB `none` reads far under `all` (`term` 0.132 against 0.727 ms
and `and` 0.156 against 0.459 at 0; 0.138 against 0.531 and 0.153 against 0.363 at 1 MiB; before, `none` was the
slower by 0.08 / 0.04 and 0.025 / 0.01), with the same misses per query (the same blocks are read, each `IdList`
miss now about 1 µs: the `none` row at 0 reads 0.13 ms with 58 misses, 30 of them the page's id reads); the `all`
rows are unchanged within range (0.724 / 0.731 against 0.726 / 0.725 at 0: `document` reads the row only, the
`DocStore` keeps zstd); at the 64 MiB default nothing moves (within 0.003 ms: every block a hit); at 8 MiB `none`
reads 0.101 / 0.124 with 5.1 / 11.4 misses (the sweep at `06ce33c` read 0.201 / 0.295 with 13.8 / 29.8: 15.2.24
removed the term-info reads, and the id reads are cheap). The [T]'s rows would read as it asks; they are a
scratch build's numbers until the change lands.

## 4. What its crash test found (ROADMAP 15.2.27)

With the writer change, `crates/persia-engine/tests/mark_only.rs`'s
`a_crash_at_any_write_of_its_replay_time_flushes_keeps_the_mark_the_writers` fails at "call 9 of 14, apply_first
false, Seeded(9)": the mark-only open after the crash refuses with "frames after the last commit are corrupt at
offset 30720 (bad frame magic), and the valid frame at 34464 may hold acknowledged writes". Triaged (the
`crash-triage` skill; the dumps are `/tmp/persia-wave8/triage/{faulted,crashed}-db.persia`, read with `persia
inspect container` and `persia verify`), the sequence is:

1. the base database's last commit is seq 5 (its Manifest frame at 29880, `log_end` 30720, `next_frame_seq` 23);
2. the mark-only open's replay flushes `plain`: it appends a Segment frame (`frame_seq` 23) at 30720, 3 744 bytes
   (3 728 with the zstd id list: the 16 bytes are the change), then a TombstoneSidecar frame (24) at 34464, 96
   bytes, both of one commit's step 1 (SPEC §4.5), then calls the step's `fdatasync`: call 9, which the fault
   fails ("I/O error in container sync: simulated failure of call 9"); the open stops;
3. the simulated crash with `Seeded(9)` loss keeps the sidecar's write and loses the segment's: the file ends at
   30720 with a corrupt frame there and a valid frame (24 ≥ 23) at 34464, which `persia verify` reports as "corrupt
   after its last commit";
4. the read-only open reads seq 5 (the test's checks before the open pass); the read-write open classifies the
   tail as `MayBeAcknowledged(34464)` (ADR-0014: a valid frame whose `frame_seq` is at least the expected one, after
   a corrupt stop, may be a synced WAL frame behind a damaged one) and refuses under `Repair::Safe`.

Nothing acknowledged is lost: both frames are a cut, unacknowledged commit's step 1, and a crash that reorders
un-synced pages (write-back) can leave exactly this on a real disk too. The refusal is ADR-0014's rule applied to
a frame it need not apply to: only a WalChunk frame is acknowledged by a sync alone (SPEC §4.5: appends between
commits are made durable in groups and acknowledged then); a Segment, TombstoneSidecar or Manifest frame after
`log_end` belongs to a commit that did not complete (its superblock slot was never written), so it holds no
acknowledged write whatever its `frame_seq`, and may be quarantined and truncated as the rest of a torn tail is.
The same state is reachable with today's writer (any commit whose step 1 appends two or more frames and crashes
with its pages reordered), and the test's sweep reaches it or not by the frames' sizes: a 16-byte change flipped it.
That refinement of the tail classification (`crates/persia-storage/src/container/tail.rs`, SPEC §4.4 and §4.5.1,
ADR-0014 amended, a deterministic regression test from the sequence above on a `SimFile`, its own `code-reviewer`
pass) is ROADMAP 15.2.27; this leaf's writer change lands after it. (Refined in the review of PR #155: a Manifest
frame there still refuses, since one is appended only after step 1's sync returned; ADR-0014 amendment item 2.)
The test was not weakened, skipped or rerun to green: the writer change was taken out of the branch instead.

[T] of 15.2.26, as of this batch: measured, chosen, and shown on a scratch build (§3); **not landed**, so the
sweep's rows at 0 and 1 MiB on the branch's head are §1.2's; `identity_reads_no_document_row` and the
equivalence test pass unchanged (the writer is unchanged on the branch). The `segment_record_reads` bench is on
the branch (committed with 15.2.24).

## 5. Landed (2026-12-01): the writer change and its before/after on the landing head

15.2.27's fix landed first on the same branch (`641bea4`, `cd003a9`), then the writer change (`0186d16`: `IdList`
and `BlobRefs` blocks with codec `None`, the `DocStore` keeping zstd; golden files as §2 says). `mark_only.rs`
passes with it, the sweep that found 15.2.27 included.

Measured at head `0186d16` (clean tree; governor `performance` on every core, `perf_event_paranoid` 1,
`kptr_restrict` 1; load under 1.0 at the start), both sides read by that head's `adapter-persia profile`, 20 passes,
2 warm-up passes, two repetitions: **before** is the root profile's index (`data/work/profile-persia`, written by
the old writer, 81 739 400 bytes), **after** an index written by `adapter-persia trial` at this head with the same
configuration (`data/work/profile-persia-raw-ids`, 83 936 232 bytes, the scratch build's size to the byte; two
settling passes first). Both indexes hashed the same before and after the cells. Outputs:
`/tmp/persia-wave8/l6h/<side>-rep<n>-<size>-<projection>-<row>.json`, kept uncommitted on the 15.2.8 machine.
Cells: p50 rep 1 / rep 2, p99 rep 1 / rep 2 (ms), misses per timed query.

Before:

| cache | `term/none` | `term/all` | `and/none` | `and/all` |
|---|---|---|---|---|
| 0 | 0.806 / 0.809, 1.146 / 1.135, 58.1 | 0.720 / 0.727, 1.019 / 1.026, 58.3 | 0.495 / 0.496, 1.161 / 1.141, 58.7 | 0.452 / 0.461, 1.074 / 1.075, 58.8 |
| 1 MiB | 0.571 / 0.568, 0.926 / 0.923, 31.6 | 0.536 / 0.538, 0.851 / 0.864, 33.3 | 0.374 / 0.366, 0.951 / 0.938, 40.2 | 0.362 / 0.357, 0.883 / 0.886, 41.0 |
| 8 MiB | 0.110 / 0.108, 0.403 / 0.402, 5.1 | 0.377 / 0.385, 0.672 / 0.693, 17.7 | 0.173 / 0.172, 0.595 / 0.600, 11.4 | 0.269 / 0.272, 0.775 / 0.770, 17.6 |
| 64 MiB | 0.082 / 0.082, 0.396 / 0.395, 0 | 0.086 / 0.086, 0.399 / 0.402, 0 | 0.086 / 0.086, 0.403 / 0.409, 0 | 0.090 / 0.090, 0.415 / 0.432, 0 |

After:

| cache | `term/none` | `term/all` | `and/none` | `and/all` |
|---|---|---|---|---|
| 0 | **0.134 / 0.136**, 0.436 / 0.444, 58.1 | 0.717 / 0.726, 1.020 / 1.024, 58.3 | **0.150 / 0.154**, 0.457 / 0.460, 58.7 | 0.452 / 0.450, 1.061 / 1.064, 58.8 |
| 1 MiB | **0.137 / 0.135**, 0.450 / 0.449, 31.6 | 0.534 / 0.530, 0.850 / 0.848, 33.3 | **0.150 / 0.151**, 0.467 / 0.465, 40.3 | 0.358 / 0.356, 0.873 / 0.861, 41.0 |
| 8 MiB | 0.098 / 0.100, 0.399 / 0.405, 5.1 | 0.381 / 0.384, 0.696 / 0.698, 17.7 | 0.121 / 0.121, 0.432 / 0.435, 11.4 | 0.271 / 0.276, 0.757 / 0.777, 17.6 |
| 64 MiB | 0.082 / 0.083, 0.393 / 0.401, 0 | 0.088 / 0.086, 0.407 / 0.398, 0 | 0.088 / 0.087, 0.411 / 0.405, 0 | 0.089 / 0.089, 0.421 / 0.427, 0 |

Read against the leaf's [T]: at 0 and 1 MiB the `none` rows read far under the `all` rows (`term` 0.135 against
0.72 ms at 0, `and` 0.15 against 0.45; before, `none` was the slower by 0.08 / 0.04 ms), with the same misses per
query; the `all` rows are unchanged within range at every size; at 64 MiB, the default's floor, every row is
unchanged within range (p50 within 0.002 ms, p99 within 0.017). At 8 MiB, no longer the default, the `none` rows
read lower (`and` 0.172 → 0.121 ms) and the `all` rows the same. The numbers agree with §3's scratch build within
0.005 ms at p50. `identity_reads_no_document_row` and the database-level equivalence test pass unchanged.
