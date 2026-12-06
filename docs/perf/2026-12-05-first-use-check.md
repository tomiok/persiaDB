# Finding: the first-use FST check made cheaper, a merge's output checked once, the frame buffer's zero-fill (ROADMAP 15.2.44, 15.2.48, 15.2.47, 15.2.45)

Status: 2026-12-05, after #165 (`origin/main` `8ae11ee`). The 15.2.8 machine (AMD Ryzen 5 3600, Linux 7.0.0-31-generic,
rustc 1.99.0). Internal, not publishable (BENCHMARKS.md §1, §12). Every number names its run, record or bench and its
file under `docs/perf/data/2026-12-05-first-use-check/`, whose `README.md` names each file. The machine read
governor `performance`, `perf_event_paranoid` 1 and `kptr_restrict` 1 before and after every run, never changed
(`machine-state.log`).

**In one paragraph.** The first query after a cold open of the 200k index paid the body `TermDict` checks that #165
moved to first use: 48.96 and 49.15 ms in the compare harness. The check spent most of its time streaming the FST to
compare each value with its rank (§1). That rank check is now decided bottom-up inside the structure pass, with 12-byte
records per node (§2), and an `IdMap` walk uses a plain bitmap (§3). It accepts and rejects exactly what it did,
with the same errors. Results:
- `segment_open/large_dict_first_use`: 86.85 → 51.03 ms (−41 %, §7);
- the harness's first query: 21.10 and 20.89 ms (−57 %, §8).

On the way, the check turned out to hang on FST nodes that hold no keys; they are now corruption (15.2.48, §4, the
user's decision). A merge's output is checked once instead of twice (15.2.47, §5). A read-write open reads each
segment frame into its buffer with a `pread` into spare capacity instead of zero-filling it first (15.2.45, §6):
193.6 → 172.1 ms cold in the driver, the read-only open unchanged. Area 2's exit (a cold open under 50 ms) is still
not met: ROADMAP 15.2.43.

## 1. Where the first-use check spent its time (`perf/base-r1.incl.txt`)

A frame-pointer record of `segment_open/large_dict_first_use` (the open of a segment holding a `keyword` field of
200 000 distinct terms, then one term lookup and one id lookup, which check its `TermDict` and its `IdMap`) at the
base, inclusive shares of all samples (86.2 % of them inside the checks, the rest building the segment):

| Part | share |
|---|--:|
| `fst`'s stream (`StreamWithState::next_with`): the value walk of both FSTs | 47.6 % |
| `fst_check::check`: the structure pass | 34.4 % |
| of which `NodeSet::sums` (the pass up the nodes) | 26.2 % |
| of which `NodeSet::down_from` (the pass down) | 7.0 % |
| `RoaringBitmap::insert` (the `IdMap`'s docids) | 2.4 % |
| the `TermDict`'s check (`Segment::terms`) / the `IdMap`'s (`Segment::docid_of`) | 74.8 % / 11.4 % |

The leaf's three options, against that:
- **One pass for `fst_check` and the value walk**: the walk is the larger half. For a `TermDict` it checks that each
  value is its key's rank, which a bottom-up pass can decide without visiting a key (§2). An `IdMap`'s values must be
  distinct docids, a set property: no bottom-up form, it needs every value.
- **A plain bitmap for the `IdMap`'s docids**: at most the 2.4 % the bitmap takes.
- **A segment's dictionaries in parallel**: no measured row checks two dictionaries of one segment at once. The first
  query after a cold open checks one `TermDict` per segment (the body field's); `large_dict_first_use` checks its two
  FSTs at two uses; only `verify`, a merge's inputs and a publish check a whole segment. Not pursued.

## 2. The `TermDict`'s values without the walk, in 12-byte records

**The rank check, bottom-up** (`fst_check.rs`, `Run`). `fst`'s stream (0.4.7, `StreamWithState::next_with`) yields a
node's own key first if the node is final, then each transition's keys in transition order. So the keys below any path
to a node are a contiguous run of the stream, and their values are the path's output sum plus their values relative to
the node. The values of an FST are `0, 1, 2, …` exactly when:
- every node a path reaches holds consecutive values;
- each part of a node (its own key, then each child's keys shifted by the transition's output) starts where the one
  before ends;
- and the root's start at 0.

The structure pass already visits every node bottom-up, so it decides this for each node from its children's runs at
a few operations per transition. `check_fst` then returns the walk's error, after the same checks, in the same
order. The tests that pin "the same": a hand table and a seeded property against a stream (`fst_check.rs`), and the
test-writer's differential tests at segment level against a copy of the old check (5 000 cases each, identical
errors; `tests/segment/fst_values.rs`).

**The records.** The run made each node's record 40 bytes (`Sums`, with a `u64` start and a tag). Short criterion
runs, alternating with the base binary (context; `proto/`):

| `large_dict_first_use`, ms | base | prototype |
|---|--:|--:|
| `v1`: the run computed, the walk still on (`proto/v1.txt`) | 90.05, 89.44 | 110.99, 112.19 |
| `v1b`: the walk off (`proto/v1b.txt`) | 90.28, 88.46 | 65.39, 65.84 |
| `v2`: 12-byte narrow records first (`proto/v2.txt`) | 90.18, 90.64 | 52.80, 52.91 |

`v1` cost 21 ms more than the base with no work removed, and `v1b` kept that cost. Its record
(`perf/v1b-r1.incl.txt`) put 27.6 % of all samples in kernel frames (`[unknown]`, `kptr_restrict` 1) under
`NodeSet::sums`. That is page faults: 898 829 nodes for this dictionary (2.54 MB, counted by a scratch test) at 40
bytes is 36 MB, past glibc's largest mmap threshold (32 MiB), so each check mapped and faulted it in afresh. The
base's 21.6 MB vector was reused once glibc raised its threshold (1.6 % kernel frames in `base-r1`).

`Narrow` keeps `u32` keys, longest path and run start, 12 bytes. Instead of each node's largest output sum it adds up
every output of the FST once: when that total fits a `u64`, no path's sum can overflow, since a path visits a node at
most once. Whenever a count does not fit, the total overflows, or anything fails, the exact `Sums` pass decides alone.
So the result, and the error, are what `Sums` alone returns. `perf/v2-r1.incl.txt`: kernel frames 1.9 %; the
structure pass is now 73.6 % of all samples, the `IdMap`'s walk (`next_with`) 7.6 %, `RoaringBitmap::insert` 4.0 %.

**What is left of the structure pass** (`perf/v2d-r1.incl.txt`, line tables): parsing every node twice (down, then up),
and moving `Node::parse`'s `Result` through `?`, about 14 % self; `Node::transition` 4.8 % self, the rank lookups'
popcount 4.0 %. Reshaping the audited parser for that was not worth its risk here.

## 3. The `IdMap`'s docids in a plain bitmap

`v2bm` against `v2`, alternating (context, `proto/v2bm.txt`): 52.46, 52.46 → 50.34, 50.26 ms (−4 %). A bitmap sized by
`doc_count` alone could allocate 512 MiB for a damaged footer: `doc_count` is not bounded by the file's size (the
record arrays' lengths come from block tables). So the walk uses the plain bitmap only when the map holds at least
`doc_count` keys, else the `RoaringBitmap`, and falls back to it if the reservation fails.

The range review then found that `keys` bounds nothing (a small graph holds more keys than any `doc_count`): a footer
claiming `u32::MAX` documents over such a map would zero-fill 512 MiB and fail at the second key. The plain bitmap now
also needs its `doc_count / 8` bytes to be no more than the segment's, which the process already holds (review fix-up
`75f6a89`). Either way the same values pass and the same error is returned.

## 4. Found on the way: FST nodes that hold no keys (15.2.48)

`fst`'s stream visits every path from the root (`next_with` pushes each transition's node), the ones that end in no
key too, and `fst_check` did not bound them. A hand-built FST of one key, `depth` layers of two transitions each over
a non-final node with no transitions, passed the structure check. Its value walk took (`keyless/stream-times.txt`,
context, one run):

| depth | bytes | stream |
|--:|--:|--:|
| 12 | 111 | 0.23 ms |
| 16 | 135 | 3.6 ms |
| 20 | 159 | 57.9 ms |
| 22 | 171 | 232.8 ms |

Twice as long per layer. At 60 layers, behind a valid CRC, the first query of the field (or the first `get`), `verify`,
and prefix, fuzzy or range queries over the dictionary never end. 15.2.44's bottom-up rank check does not walk, so it
would have accepted such a `TermDict` (one key, rank 0) where the walk hung, leaving the hang to later queries. The
user chose to reject the keyless node instead: SPEC §5.3 "Framing" and an ADR-0072 amendment; `fst`'s writer never
writes one. With the rule, every prefix a stream visits leads to a key. The mutation check (`mut48/`): without the
rule, the segment test that splices such a `TermDict` (60 layers) into a real segment did not finish in 300 s.

## 5. A merge's output checked once (15.2.47)

The worker's verifying open (ADR-0032) checks every FST of the merged segment, then dropped that instance. After the
commit, the writer opened the same bytes again and checked every FST again (ADR-0072 decision 3) on its commit path.
`Merged` now carries the verified instance, and the commit publishes it: the footer checked against the manifest
entry, then the same FST check, which returns at once (the instance keeps each result). `tests/fst_checks_counted.rs`
counts 2 checks for a merge step, the output's `TermDict` and `IdMap` (it allowed `>= 2` before; the code before
15.2.47 counts 4).

## 6. The frame buffer's zero-fill (15.2.45)

`read_at` (`persia-storage/src/container.rs`) reserved a whole frame, zero-filled it, then `pread` into it; on the
200k index, 84 MB per read-write open. Measured first, three binaries in one target directory (`scripts/build45.sh`),
run `t45` (`cold/t45.jsonl`, `cold/t45-table.txt`; 15 iterations rotating them, every cold open after an eviction
`mincore` verified at 0 resident pages):

| read-write open, medians | `head` (zero-fill) | `calloc` (`vec![0; len]`) | `readbuf` (seek, `read_to_end`) |
|---|--:|--:|--:|
| cold, ms | 191.6 | 172.9 | 172.8 |
| warm, ms | 65.3 | 62.7 | 61.3 |
| minor page faults per open | 20 692 | 20 696 | 20 690 |
| read-only cold, ms | 242.4 | 242.4 | 248.6 |

- **The faults move, they are not removed.** The counts do not change: without the fill, the kernel faults the pages
  in during the copy.
- **But the cold open is 19 ms shorter.** Warm, it is 3–4 ms: the fill itself. Cold, the faults no longer sit before
  the disk read; they overlap it.
- **Reusing a buffer does not apply**: each segment keeps its frame's buffer for its lifetime.
- Stable Rust (1.99) has no fallible zeroed allocation and no positional read into spare capacity
  (`try_new_zeroed_slice` and `read_buf_at` are unstable). `vec![0; len]` aborts where `read_at` returns
  `OutOfMemory`.

The user first chose the seek, under a process-wide lock (`ef52e898`). The range review found two problems with it.
- The seek moves the descriptor's cursor, which a caller's clone of the file (`*_on` take a `File`) or a forked
  process can share.
- Its read-only cold open read 6.2 ms slower (248.6 against 242.4 ms in `t45`, the distributions apart).

The user then chose a `pread` into the spare capacity, in `persia-storage`'s `sys.rs` (the ADR-0021 `unsafe` module,
amended). It moves no cursor and takes no lock; a range past a 32-bit `off_t` reads the zero-filling way.

**The driver before and after** (run `t45b`, `cold/t45b.jsonl`, `cold/t45b-table.txt`, 21:46:34 to 21:47:01; the same
eviction check; `base` is `8ae11ee`, `head` the batch before 15.2.45 (`43680ac0`'s code), `impl` the final
`677ceed6`):

| median of 15 cold / 5 warm | `base` | `head` | `impl` |
|---|--:|--:|--:|
| read-write cold open, ms | 192.8 | 193.6 | **172.1** |
| read-write warm open, ms | 66.9 | 66.5 | 63.0 |
| read-only cold open, ms | 243.8 | 243.9 | 243.9 |
| first query after the read-write cold open, ms | 51.9 | 22.7 | 22.8 |
| minor page faults per read-write open | 20 695 | 20 702 | 20 694 |

The `pread` keeps the read-write gain (−21.4 ms against `head`, −11 %) without the read-only cost. The first-query row
is 15.2.44's (§2): 51.9 → 22.7 ms.

## 7. Engine benches (`bench/`)

Criterion medians (95 % CI) from `estimates.json`. The base binaries were built at `a8981e15` (`8ae11ee`'s code plus
the 15.2.46 test) and the head's at `677ceed6`, in the same target directory (`bench/binaries-*.sha256`). Run
`after44` (`scripts/bench44.sh`, 21:47 to 21:53), base then head for each binary (`bench/before-after.txt`):

| Bench | before | after | change |
|---|--:|--:|--:|
| `segment_open/large_dict_first_use` | 86.85 ms (86.79–86.93) | **51.03 ms** (49.48–52.23) | −41.2 % |
| `segment_open/large_dict` | 569.6 µs | 570.3 µs | +0.1 % |
| `read_only/reopen_13_segments` | 35.05 ms | 25.28 ms | −27.9 % |
| `segment_merge/copy_8` | 32.68 ms | 32.85 ms | +0.5 % |
| `segment_merge/copy_and_write_8` | 54.03 ms | 48.49 ms | −10.3 % |
| `database/open_13_segments` | 21.21 ms | 39.44 ms | +86 % (bimodal; see below) |
| `search_suite` rows | | | −15.5 % to +39.4 % (see below) |

- `read_only/reopen_13_segments` reads a `SimFile`, which keeps the zero-filling default: its −28 % is not 15.2.45's.
  Alternating base, head, base, head (`bench/ab-reopen.txt`): 33.93, 24.57, 34.61, 24.81 ms, consistent and not
  bimodal. Self-time records of both (`perf/reopen-*.self.txt`, the whole process, the fixture's build included) have
  the same composition. Measured, not attributed.
- `segment_merge` merges and writes but publishes nothing, so 15.2.47 is not in it: `copy_8` is unchanged, and
  `copy_and_write_8`'s −10 % is not attributed (no A/B was run for an improvement). 15.2.47 removes the output's
  second FST check from the writer's commit path: for a 200k-term output, the work `large_dict_first_use` times, 51 ms
  at the head (87 at the base), now done once, by the worker.

**Regressions, A/B and placement.**
- `open_13_segments`, alternating base, head, base, head (`bench/ab-open.txt`): 21.09, 20.42, 33.26, 20.49 ms. The
  bench is bimodal (about 20 or 30–40 ms), and its `SimFile` reads do not reach the new read path.
- `search_suite`, alternating twice (`bench/ab-search.txt`, warm-up 1 s, measurement 3 s): every row overlaps. For
  example `facets` base 176.9 and 188.1 against head 187.3 and 177.2; `filtered` 176.3, 182.5 against 171.6, 153.5;
  `sorted` 150.9, 141.7 against 149.1, 155.6.
- **Placement**: an aligned rebuild of both (`-C llvm-args=-align-all-functions=6`, own target directories), run
  base, head, head, base (`scripts/ab-align.sh`, `bench/ab-align-table.txt`, to 22:09):
  - `open_13_segments` 29.8 / 29.7 / 20.5 / 39.9 ms;
  - `facets` and `filtered` overlap;
  - `sorted` reads higher at the head in both aligned runs (170.0, 162.8 against 148.9, 158.8 µs).
- **Records** of `sorted` on both aligned binaries (`perf/sorted-*-align.self.txt`): the same functions in the same
  order, every share within 0.2 points, no FST-check symbol in either top 16. No search path changed in this batch;
  the checks run once, in the warm-up.
- **Reading**: session noise and placement, as #165 found for the same rows (`docs/perf/2026-12-05-cold-open.md`
  §9.4).

## 8. The compare harness (`docs/benchmarks/compare-2026-12-05-200k-after-15.2.44.md`)

Two eligible 200k runs at the head `677ceed6`, alternating with two at the base `8ae11ee` (22:13 to 22:50, no discarded
set, `compare/`):

| Row | head `…T0114…` | head `…T0132…` | base `…T0124…` | base `…T0142…` | #165's head |
|---|--:|--:|--:|--:|--:|
| first query after the cold open, ms | **21.10** | **20.89** | 48.47 | 48.72 | 48.96, 49.15 |
| cold open, ms | 168.3 | 165.2 | 175.2 | 171.7 | 160.2, 166.1 |
| cold open, base-shape repetitions only, ms | 166.6 | 165.0 | 173.6 | 171.7 | — |

The warm rows overlap, but for `term` p99 (0.126 and 0.123 against 0.119 and 0.116) and `filtered` p50; the engine
benches' A/B and aligned rebuilds put `term` level with the base (§7). Area 2's exit, a cold open under 50 ms, is not
met (ROADMAP 15.2.43).

## 9. What the leaves' [T] asked

| Leaf | [T] | Where |
|---|---|---|
| 15.2.46 | the shrunk case passes or is rejected as vacuous by construction; the test reruns deterministically | corpora from 600 documents (`pruning/styles-bound.txt`, `sweep-*.txt`); a seeded runner; `mut46/` (the same seed and minimal input twice) |
| 15.2.48 (new) | a keyless node, reached or not, is an FST corruption at the first use; a segment test that hung before; the corruption tests unchanged otherwise | §4; `mut48/` |
| 15.2.44 | `large_dict_first_use` before/after; the compare harness's first-query row before/after (base 48.96 / 49.15 ms); the corruption tests unchanged | 86.85 → 51.03 ms (§7); 21.10 / 20.89 ms (§8); the suites pass unchanged, the test-writer's differential tests agree on 5 000 cases each; fuzz (`fuzz/`), mutation (`mut44/`) |
| 15.2.47 | `tests/fst_checks_counted.rs` counts one check per FST of a merged segment; merge benches before/after; `database_merge_crash` and `database_process` unchanged | 2 checks (§5; `mut47/`: 4 before); `segment_merge` (§7, no publish in it); both green |
| 15.2.45 | the cold-open driver before/after, with eviction verified | 193.6 → 172.1 ms read-write, read-only unchanged (§6, `cold/t45b.jsonl`) |
