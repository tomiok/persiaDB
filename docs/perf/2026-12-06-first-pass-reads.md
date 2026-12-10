# Finding: the first pass after a cold open reads its blocks one at a time (ROADMAP 15.2.49, phase 1)

Status: 2026-12-06, investigation only, no `src` change (§1 to §8); phase 2, the implementation measured, is §9
(2026-12-07), which corrects two claims of §4 and §5.1. Code: `origin/main` `196c6b1` (#167 and #168 merged). The
15.2.8 machine (AMD Ryzen 5 3600, Linux 7.0.0-44-generic, rustc 1.99.0, the index on ext4 on a Crucial BX500 SATA SSD,
`mq-deadline`, queue depth 32, `read_ahead_kb` 128, `max_sectors_kb` 4096). Internal, not publishable (BENCHMARKS.md
§1, §12). Every number names its run, record or file under `docs/perf/data/2026-12-06-first-pass-reads/`, whose
`README.md` names each file. Index: #165's base-shape 200k index (84 250 720 bytes, 6 segments, SHA-256
`b7f398a2…6f51`), the copy 15.2.43 used, checked by size and SHA-256 before and after every run. The machine read
governor `performance` on all 12 CPUs, `perf_event_paranoid` 1 and `kptr_restrict` 1 before and after every run and
record, never changed (`profiling-state.csv`, 33 reads, 20:28:16 to 21:10:00). So these numbers do not compare with
15.2.43's phase 2, which ran under `schedutil`: the base is measured again here.

**In one paragraph.** After a cold open the first query takes **34.6 ms** read-write and **35.7 ms** read-only against
22.4 and 22.8 warm (run `t49a`); the 12 to 13 ms between are 51 blocks read from the disk one after another, about
0.24 ms each. The harness's cold `term` row reads **1.06 / 6.98 ms** (p50 / p99) read-write: its 200 queries read
1 425 blocks in 1 394 disk requests of 18.8 KiB, 279 of the row's 310 ms inside a read, 17 ms decoding (`t49b`). The
kernel reads nothing ahead on these positioned reads; through the read-only mapping every fault reads 128 KiB, which
is why the read-only row reads 0.16 / 7.38 ms with a quarter of the requests. A cold `term` query is three dependent
stages of reads, each serial today: the term's `TermInfo` block in every segment (6 reads for 56 bytes each: 42 % of
the row's blocks), the first blocks of its lists per segment, then two `IdList` blocks per hit. A prototype that asks
the kernel for each stage's blocks before reading them (`posix_fadvise(WILLNEED)`, (a)) takes the cold `term` row to
**0.66 / 2.49 ms** and the first query to **27.6–28.0 ms**; asked at the open as well, the cold open goes from 31.9 to
**27.1 ms** read-write and from 45.2 to **25.7 ms** read-only, through the mapping, which beats reading the kept
ranges by `pread` ((d): 34.7 ms, and 4 MB of heap). Reading a miss's whole 128 KiB group (c) gives the best medians
(`term` p50 0.17 ms) and the worst tails (p99 8.7 ms): it moves the cost to the first queries. Coalescing neighbouring
reads (b) has nothing to coalesce: 1 419 runs for 1 425 blocks. No block-cache-warm row moves; the first pass over a
warm page cache costs about 8 % more with advice. §6 has the options and a recommendation.

## 1. Method

- **Driver** (`scripts/first_pass.rs.txt`; `first_pass-v1.rs.txt` for runs `t49a`–`t49e`): 15.2.43's `cold_open`
  driver extended to the compare harness's cold pass. One `Db::open` as benches/compare's `open_cold` times it, the
  harness's first query (the first `term` query, `dimensions`, `exact`), then with `--pass` every query of the
  harness's plan in its order (200 each of `term`, `and`, `phrase`, `filtered`, `sorted`, `facet`, `typo`, 165
  `overconstrained`, then the relaxing kinds again `relaxed`; `or` is not run, as in the persia adapter), each request
  built as `adapter-persia` builds it (`limit` 10, projection `none`). Around the open, the first query and every
  query of the pass it reads the partition's counters (`/sys/block/sda/sda2/stat`: requests, merges, sectors, ms
  reading), the process's page faults and the block cache's hits and misses. An untracked example of `persia` in a
  worktree at `196c6b1` (`scripts/build49.sh`, SHA-256 in `build/binaries.sha256`).
- **Read log** (`scripts/instr49.diff`, sides `instr-*`): the same worktree with every ranged read logged: section,
  field, block, offset, length, the time in the source's read (`pread`, or the slice of the mapping) and the time
  decoding (CRC and codec; a mapped read's page faults land here). It costs nothing measurable: `instr-rw` reads
  32.07 / 34.90 ms where `base-rw` reads 32.04 / 34.59 (`t49a`).
- **Eviction, verified**: before each cold run, `fdatasync` + `posix_fadvise(POSIX_FADV_DONTNEED)` (#165's `pcache`,
  no sudo), then `mincore` over the whole file. **Every cold run of `t49a`–`t49h` and of the four perf records read 0
  of 20 570 pages resident before it** (`runs/*.meta.jsonl`, `perf/*.resident`); the run script stops otherwise.
- **Runs** (`scripts/run49.sh`: one process per run, the order rotating each iteration, then warm runs with the file
  read first; a quiet wait before each: 1-minute load under 1.0, no cargo or rustc; `runs/times.txt`):
  `t49a` (15 cold iterations of four sides, the open and the first query), `t49b` (7 iterations, the cold pass, base
  and read log), `t49c` and `t49h` (15 iterations, the open and first query of the prototype's variants), `t49d`,
  `t49e`, `t49f` (7 iterations each, the cold pass of the variants), `t49g` (7 warm runs of five passes each: the warm
  cost).
- **Prototype** (`scripts/proto49-v2.diff`, a worktree at `196c6b1`, never merged): one binary, each option behind
  the environment variable `P49` (`scripts/variants.tsv` names each side's switches). With no switch it reads as the
  base: 31.63 / 34.90 ms against 31.51 / 35.14 (`t49c`, `p-none-rw` and `base-rw`).
- **Disturbance**: machine-wide stalls of 0.5 to 2.9 s hit iterations 1 and 2 of `t49c` and 9, 10 and 14 of `t49h`
  (12 and 15 runs, every side that ran then; `runs/t49c-first.jsonl`, `t49h-first.jsonl`). The medians of 15 stand
  with them; the min–max columns show them. `t49a` had none.
- **Records**: `perf record -e cycles -F 20000 --call-graph fp` of 10 cold runs each (the open, the first query, the
  `term`, `and` and `phrase` rows), two per mode (`perf/cold-{rw,ro}-r{1,2}`, `scripts/rec49.sh`), with a
  frame-pointer build of the driver. Stacks folded with `inferno-collapse-perf`, split by `scripts/split49.awk`.
  Kernel frames are unresolved (`kptr_restrict` 1), so a kernel sample counts under its user-space caller. The
  records are on-CPU cycles: the wait for the disk is not in them, and comes from the read log. The `.data` and
  `.folded` files (22–108 MB) are not committed.

## 2. The first query after a cold open (`runs/t49a-table.json`, run `t49a`, 20:38:01 to 20:38:07)

Medians of 15 (min–max), every eviction verified:

| | read-write | read-only |
|---|--:|--:|
| cold open, ms | 32.04 (31.76–34.99) | 45.54 (45.08–46.19) |
| disk requests / KiB of the open | 105 / 5 488 | 111 / 10 360 |
| **first query after the cold open, ms** | **34.59** (34.15–35.49) | **35.74** (35.30–36.82) |
| first query after a warm open, ms (5 runs) | 22.42 | 22.82 |
| blocks it decodes (block-cache misses) | 51 | 51 |
| disk requests / KiB / KiB per request | 57 / 1 200 / 21.1 | 28 / 3 064 / 109.4 |
| major page faults | 0 | 28 |
| in the source's reads / decoding, ms (read log) | 12.2 / 0.4 | 0.0 / 13.6 (the faults are in the decode) |

The 22.4 ms a warm first query takes is mostly the first-use FST check of six segments (ADR-0072). The cold surplus, 12.2 ms
read-write, is the 51 blocks (`runs/t49b-sections-rw-cold-1.tsv`): 17 of `IdList` (5.0 ms), 14 of `Norms` (1.5 ms:
each segment's norms are read whole at their first use, and the kernel does read ahead on those sequential reads),
6 each of `TermInfo`, `Postings` and `Freqs` (1.7, 2.3, 1.4 ms) and 2 of `Skip` (0.5 ms). One request per block
read-write (the 6 more are the kernel's own). Read-only, the mapping reads 128 KiB around each fault, so 28 requests
bring 3.0 MB for the same 0.8 MB of blocks, and take as long.

## 3. The cold pass (`runs/t49b-pass.tsv`, run `t49b`, 20:38:07 to 20:38:38)

Medians of 7 cold iterations (the pass follows the open and the first query in the same process), then 3 warm ones
(the file in the page cache, the block cache empty). p50 / p99 over a row's 200 queries, and their sum:

| Row | read-write cold, ms | sum | read-only cold, ms | sum | read-write warm, ms | sum |
|---|--:|--:|--:|--:|--:|--:|
| `term` | **1.064 / 6.981** | 308.5 | 0.161 / 7.378 | 152.7 | 0.154 / 0.479 | 36.0 |
| `and` | 0.202 / 1.891 | 84.9 | 0.131 / 0.384 | 30.1 | 0.135 / 0.338 | 30.2 |
| `phrase` | 0.426 / 2.579 | 121.3 | 0.178 / 2.696 | 75.7 | 0.176 / 1.145 | 51.9 |
| `filtered` | 0.233 / 0.536 | 50.8 | 0.224 / 0.517 | 49.2 | 0.217 / 0.508 | 48.8 |
| `sorted` | 0.185 / 0.811 | 41.0 | 0.180 / 0.790 | 39.7 | 0.179 / 0.563 | 38.9 |
| `facet` | 0.268 / 0.953 | 59.0 | 0.260 / 0.944 | 58.4 | 0.262 / 0.951 | 58.1 |

(The harness read 0.948 / 6.367 and 0.958 / 6.263 for the cold `term` row under `schedutil`,
`docs/benchmarks/compare-2026-12-06-200k-after-15.2.43.md`: the driver replays its row.)

**Requests and sizes** (the same medians):

| Row | blocks decoded | queries doing I/O | read-write: requests / KiB / KiB per request | read-only: requests / KiB / KiB per request |
|---|--:|--:|--:|--:|
| `term` | 1 425 | 164 of 200 | 1 394 / 26 216 / 18.8 | 339 / 26 576 / 78.4 (238 major faults) |
| `and` | 414 | 91 | 307 / 4 776 / 15.6 | 7 / 140 / 20.0 |
| `phrase` | 472 | 113 | 399 / 7 588 / 19.0 | 74 / 6 360 / 85.9 |
| `filtered`, `sorted`, `facet` | 49, 31, 42 | 6, 4, 3 | 9, 11, 4 requests | 0, 2, 4 requests |

**Where the time goes** (read log, iteration 1, `runs/t49b-wait-rw-cold-1.tsv`; "in a read" is the union of the
reads' intervals, since a search may run its views on the pool and read several segments at once):

| Read-write, cold | row's ms | in a read | decoding | the rest |
|---|--:|--:|--:|--:|
| first query | 34.9 | 12.4 | 0.4 | 22.1 (the FST checks) |
| `term` | 309.7 | **279.2** | 17.0 | 13.5 |
| `and` | 83.9 | 55.2 | 4.8 | 23.9 |
| `phrase` | 119.6 | 71.5 | 5.7 | 42.4 |
| `term`, warm page cache | 36.8 | 5.4 | 17.0 | 14.4 |

So 90 % of the cold `term` row is waiting in `pread`, about 0.2 ms a block; the decode (CRC, codec, copy) is the same
17 ms cold and warm. The perf records agree on the CPU side (`perf/cold-rw-r1.split.txt`, `-r2`): of the cycles inside
`search_json`, 23.5 and 23.4 % are in the source's read (the system call, the kernel's copy, the page cache), 3.3 and
3.4 % the block CRC, 11.1 and 10.9 % the rest of the decode, 12.9 and 13.0 % the first-use FST check, 49.0 and 49.2 %
everything else. Read-only (`perf/cold-ro-r1.split.txt`, `-r2`) the source's read is 0.1 % and the page faults sit in
the CRC: 17.7 and 17.8 %.

**Which sections** (`runs/t49b-sections-rw-cold-1.tsv`, blocks, queries reading the section, ms in its reads):

| Row | `TermInfo` | `Postings` | `Freqs` | `Skip` | `Positions` | `IdList` |
|---|--:|--:|--:|--:|--:|--:|
| `term` | **603** (158 q, 144.5 ms) | 368 (142 q, 90.9) | 184 (79 q, 41.6) | 107 (55 q, 22.0) | | 163 (30 q, 26.0) |
| `and` | **297** (112 q, 47.5) | 109 (63 q, 7.9) | 8 | | | |
| `phrase` | 67 (47 q, 8.4) | 8 | | | **397** (124 q, 80.8) | |

`TermInfo` is 42 % of the `term` row's blocks and 72 % of `and`'s. It is 19.8 MB of the 84.2 MB file (23.5 %, 1 217
blocks, stored uncompressed, `runs/sections-by-segment.tsv`), and a term lookup reads one 16 KiB block of it per
segment to use 56 or 112 bytes: the `term` row's 200 words touch half of all `TermInfo` blocks. That is a property of
the format (SPEC §5.3.1), out of this leaf's scope (format: no); §6 names it as a new leaf.

**One query** (`runs/t49b-term-00002-rw-cold-1.tsv`, `term-00002`, "mixed", the slowest of the row at 9.19 ms): 36
reads, each 0.16 to 0.34 ms, back to back: 6 `TermInfo` (one per segment, from the statistics' lookup,
`stats.rs::lookup`), then per segment its `Skip`, `Postings` and `Freqs` blocks (14), then 16 of `IdList` for the 10
hits (the record ends' block and the id's block of each, `Segment::id_of`). Every stage's blocks are known before its
first read: the `TermInfo` blocks from the FSTs, which are in memory; the lists' first blocks from the infos; the
`IdList` blocks from the hits' docids.

## 4. What the kernel reads ahead

- **Read-write (`pread`): nothing.** (Corrected in §9.4: it does read ahead where a read's neighbours are already
  in the page cache, which a fifth of this row's block reads and half of `and`'s were living on.) A block is 16 400
  bytes, 4 or 5 pages; the row reads 18.8 KiB per request and one
  request per block (1 394 for 1 425). The reads land all over the file, so the kernel's sequential detection never
  starts, except for `Norms` (5 consecutive blocks: 14 blocks in 1.5 ms in the first query).
- **Read-only (the mapping): 128 KiB around every fault** (`read_ahead_kb`), wanted or not. For the cold `term` row
  that is 339 requests of 78 KiB for the same 26 MB, and half the row's time (152.7 ms against 308.5): the row is dense
  enough on this index that the neighbours get used. A query whose blocks are all new still waits for one fault after
  another: the p99 is the same in both modes (7.4 and 7.0 ms). At the open the same read-around is waste: 10.4 MB read
  for 4.2 MB used (15.2.43's finding).
- **Neighbours, counted** (`runs/t49b-adjacent-rw-cold-1.tsv`, the read log in order): within a query, consecutive
  blocks of one section are rare: 1 419 runs for the `term` row's 1 425 blocks, 413 for `and`'s 414, 452 for
  `phrase`'s 472, 43 for the first query's 51 (the norms). Across the pass they are common: had every miss read its
  aligned group of 8 blocks (128 KiB), the `term` row's 1 425 blocks would be 243 requests, and 60 with groups of 32.

## 5. The prototypes

### 5.1 (a) Asking for a plan's blocks before reading them

`posix_fadvise(POSIX_FADV_WILLNEED)` on the segment's file handle for exactly the blocks about to be read (blocks the
block cache holds are skipped), at three places: `terminfo`, in the statistics' lookup, the term's `TermInfo` block in
every segment before the first is read; `lists`, once a segment's info is read, the first block of its `Postings` and
`Freqs` and its `Skip` entries (`lists=2` also the first `Positions` block); `ids`, before the page's documents are
read, the `IdList` blocks holding every hit's record ends, then the blocks holding the ids. It works for the mapping
too: the advice fills the page cache the mapping reads.

Cold pass, read-write, medians of 7 (`runs/t49d-pass.tsv`; p50 / p99, the row's sum):

| Variant | `term` | sum | `and` | sum | `phrase` | sum |
|---|--:|--:|--:|--:|--:|--:|
| base | 1.053 / 6.912 | 308.6 | 0.202 / 1.915 | 84.7 | 0.423 / 2.498 | 119.6 |
| `terminfo` | 0.751 / 6.038 | 224.4 | 0.322 / 1.360 | 77.1 | 0.455 / 2.461 | 124.6 |
| `terminfo,lists` | 0.656 / 4.752 | 161.0 | 0.340 / 1.161 | 77.6 | 0.464 / 2.872 | 126.1 |
| `ids` alone | 1.050 / 5.494 | 298.3 | 0.206 / 1.897 | 85.1 | 0.425 / 2.479 | 121.1 |
| **`terminfo,lists,ids`** (`p-all`) | **0.655 / 2.494** | **148.5** | 0.334 / 1.172 | 77.6 | 0.466 / 2.792 | 125.8 |
| the same with `lists=2` (positions) | 0.691 / 2.756 | 164.7 | 0.349 / 1.316 | 82.6 | **0.259 / 1.249** | **65.6** |

The open and the first query, medians of 15 (`runs/t49h-table.json`; `t49c` reads the same within 0.4 ms):

| Cold | open, ms | first query, ms | open + first |
|---|--:|--:|--:|
| base, read-write | 31.88 | 34.96 | 66.8 |
| `p-all`, read-write | 31.80 | **28.01** | 59.8 |
| base, read-only | 45.21 | 36.06 | 81.3 |
| `p-all`, read-only | 45.22 | **24.73** | 69.9 |

What it does and does not do:
- **The tail and the first query.** The `term` p99 falls 64 %, its sum 52 %, the first query 7.0 and 11.3 ms of its
  11.9 and 12.8 ms cold surplus (`t49h`). A traced query (`runs/t49f-term-00016-alllog-rw-cold-1.tsv`): the six `TermInfo`
  blocks arrive in 0.4 ms (§3's six serial reads took 1.6), the lists in 0.9, the ids in 1.2. What stays serial in the first query: the
  norms (14 blocks, 2.4 ms, not advised in the prototype) and what is left of the ids (1.8 ms).
- **`phrase` needs its positions asked for** (`lists=2`: p50 −39 %, p99 −50 %, sum −45 %; an artifact of the
  prototype, §9.4: the earlier rows had asked for those positions), and a `term` row must not
  be: advising positions for every term costs the `term` row 311 requests and 10 % of its sum. Which lists a term's
  matcher will read is known to the plan, not to the statistics' lookup, where the prototype hooks.
- **The `and` median gets worse** (0.202 → 0.334 ms) while its p99 (−39 %) and its sum (−8 %) improve. Per query
  (`t49f` iteration 3): of the 118 queries that read blocks, 46 are faster and 51 slower; the 82 that read none are
  unchanged. A conjunction reads little of its lists (109 `Postings` and 8 `Freqs` blocks for 297 `TermInfo`), and
  the prototype asks for every term's lists in every segment: an advice for pages not in the page cache costs about
  16 µs of kernel time (1 463 calls in the `term` pass, `strace -c`, context), wasted when the block is not read.
  `lists=3` (no `Freqs`) does not help (`t49f`: 0.342 / 1.173, sum 78.4). An implementation hooks where the matcher is
  built, and asks only for what that matcher opens.
- **`filtered` and `sorted` cold, +8 to +10 %** on their sums (`t49f`: 50.0 → 55.1 and 41.4 → 44.7 ms; the prototype
  binary with no switch reads 50.5 and 42.5): rows that read almost nothing (49 and 31 blocks) pay the prototype's
  ungated calls. Same remedy: nothing is asked for unless a read missed.
- **Read-only, the advice replaces the mapping's read-around**, which that pass was living on (`t49d`, `p-all-ro`):
  `term` 0.159 / 7.396 → 0.622 / 2.863 (sum 153.8 → 141.0), `and` 0.129 / 0.384 → 0.332 / 1.085 (sum 29.9 → 76.6),
  `phrase` 0.179 / 2.942 → 0.266 / 2.880 (sum 75.8 → 86.8): the tail and the first query gain, the medians and the
  pass's total lose (259.5 → 304.4 ms). Asking for aligned groups of 8 blocks instead (`pg=8`, `t49f`,
  `p-allpg8-ro`) keeps the read-around: 0.177 / 7.386 (129.4), 0.155 / 0.414 (35.5), 0.198 / 2.698 (79.4), total 244.2,
  and no gain on the tail. It is one or the other (§5.3).

### 5.2 (b) Coalescing neighbouring block reads

There is almost nothing to coalesce (§4: 1 419 runs for 1 425 blocks). The `span` switch asks for every block of a
multi-block read at once: the cold `term`, `and` and `phrase` rows read 1.059 / 6.901, 0.203 / 1.939 and
0.424 / 2.514 against the base's 1.053 / 6.912, 0.202 / 1.915 and 0.423 / 2.498 (`t49d`, `p-span-rw`). The one place
with runs is a segment's norms at their first use (14 blocks, 5 in the largest segment), where the kernel's own
readahead already merges requests (1.5 ms for the 14). Not worth a change by itself.

### 5.3 (c) Reading a miss's blocks in larger ranges

`ra=G`: a miss asks the kernel for its aligned group of G blocks, then reads its own. Read-write, cold `term`,
medians of 7 (`runs/t49e-pass.tsv`):

| G (KiB) | p50 / p99, ms | sum | requests | KiB read |
|---|--:|--:|--:|--:|
| base | 1.075 / 7.033 | 309.9 | 1 403 | 26 232 |
| 2 (32) | 0.697 / 7.324 | 252.8 | 848 | 27 024 |
| 4 (64) | 0.431 / 6.829 | 200.8 | 462 | 28 684 |
| 8 (128) | **0.164 / 8.666** | 148.9 | 239 | 28 352 |
| 16 (256) | 0.173 / 9.766 | 123.8 | 114 | 26 424 |
| 32 (512) | 0.188 / 7.339 | 108.0 | 57 | 22 728 |

With 8, `and` reads 0.141 / 0.389 (sum 32.8) and `phrase` 0.188 / 2.822 (78.2): the read-write pass then reads as
the read-only one does today. The medians gain because this pass is dense on a small index: a row's 200 queries use
the neighbours an earlier miss brought in. The tail does not gain, and loses from 8 up, because the first queries of
the pass pay for the groups: a query of 36 new blocks reads 4.6 MB instead of 0.6 MB, at the disk's rate. Combined
with the plan's advice it is worse on the tail than the advice alone (`t49d`, `terminfo,lists,ids,ra=8`: `term`
0.181 / 7.219; `t49f`, `pg=8`: 0.190 / 8.021): large requests queue in front of the blocks the query waits for. On an
index much larger than its queries' working set the neighbours are not used, and a miss costs 8 times its bytes.

### 5.4 (d) The read-only open's kept ranges, and the open in both modes

Cold open, medians of 15 (`runs/t49h-table.json`; first query after it; warm open, 5 runs; anonymous and file-backed
resident memory after the open, kB):

| Variant | cold open, ms | first query, ms | warm open, ms | RssAnon / RssFile |
|---|--:|--:|--:|--:|
| read-only, base (the mapping) | 45.21 | 36.06 | 1.854 | 2 816 / 13 452 |
| read-only, kept ranges by `pread` (`kept-pread`) | 34.68 | 42.05 | 3.830 | 6 796 / 7 020 |
| read-only, the mapping, the kept ranges asked ahead (`open`) | 29.42 | 41.98 | 2.000 | 2 816 / 11 332 |
| read-only, `open` and the record blocks asked exactly (`open,span`) | **25.68** | 40.63 | 2.027 | 2 816 / 10 584 |
| read-only, `open,kept-pread` | 30.81 | 42.28 | 3.916 | 6 796 / 7 084 |
| read-only, `open,span` + the plan's advice (`p-fullb`) | **25.71** | **28.30** | 2.002 | 2 812 / 10 600 |
| read-write, base | 31.88 | 34.96 | 3.837 | 6 816 / 5 872 |
| read-write, `open` | **27.10** | 35.53 | 4.047 | 6 816 / 6 124 |
| read-write, `open,span` + the plan's advice (`p-fullb`) | **27.13** | **28.02** | 4.063 | 6 820 / 6 244 |

`open`: before the first segment, the advice for every segment frame's header and footer tail; after each footer,
for every block table's tail and every raw section.

- **`pread` for the kept ranges works as 15.2.43's prototype said** (45.2 → 34.7 ms; it read 33.8 against 44.4), and
  costs 4.0 MB of heap for this index (the FSTs copied instead of mapped: `RssAnon` 2.8 → 6.8 MB, what the
  read-write open holds) and a warm open twice as long (1.85 → 3.83 ms: the copy).
- **Asking ahead through the mapping is better on each count**: 25.7 ms cold with the record blocks included, no
  copy, a warm open 0.15 ms longer. It reads 4.5 MB instead of 10.4.
- **The first query pays for what the open no longer drags in**: every variant that stops the read-around at the open
  takes the read-only first query from 36.1 to 40.6–42.3 ms, unless the query's own blocks are asked for (28.3). Open
  plus first query: base 81.3 ms; `kept-pread` 76.7; `open,span` 66.3; with the plan's advice 54.0.
- **Read-write the open gains 4.8 ms** (31.9 → 27.1). 15.2.43's prototype read 23.3; the real open also reads the
  record arrays' blocks and tombstone sidecars.

### 5.5 What it costs warm, and memory

Seven warm runs of five passes per side (`runs/t49g-warm.tsv`, run `t49g`; the file in the page cache). Passes 2–5 read
every block from the block cache, as the harness's warm rows do; pass 1 decodes each block once from the page cache.

| `term`, ms (median of 7 files; minimum) | base | prototype, no switch | `ids` | `terminfo,lists,ids` | `ra=8` |
|---|--:|--:|--:|--:|--:|
| warm p50 (passes 2–5, 800 queries) | 0.0730; 0.0714 | 0.0730; 0.0700 | 0.0740; 0.0716 | 0.0758; 0.0719 | 0.0728; 0.0717 |
| warm sum | 57.94; 56.16 | 56.96; 55.11 | 59.04; 56.42 | 59.53; 57.69 | 58.37; 56.89 |
| pass 1 sum (page cache warm, block cache empty) | 36.52; 36.16 | 36.96; 36.30 | 37.25; 36.28 | **39.35**; 38.72 | **39.68**; 39.28 |

- **Block-cache-warm rows**: level within the run's spread. The prototype's hooks are not gated (its `ids` hook
  probes the cache for every hit of every query, 1 to 3 µs); an implementation asks only after a read missed the
  block cache, so a warm query pays one comparison. The `terminfo` and `lists` hooks sit in the statistics' lookup,
  which runs once per term and snapshot (the lookup is cached): they never run for a warm query.
- **The first pass on a warm page cache: +7.7 %** (`terminfo,lists,ids`) and +8.7 % (`ra=8`) on the `term` row's
  sum: an advice for pages already resident is a system call of about 2 µs per block's first read (1 425 blocks,
  2.8 ms). `and`: 30.75 → 32.95 ms; `phrase` 52.09 → 53.91.
- **A warm open: +0.15 ms read-only, +0.21 ms read-write** with `open` (about 115 calls); +1.98 ms read-only with
  `kept-pread`.
- **Criterion's benches** open `SimFile` containers or segments in memory: an advice there is a trait method that does
  nothing. Not measured in phase 1 (no `src` change to bench).
- **Memory**: (a) and (c) allocate nothing in the process; what they read sits in the page cache, which the kernel
  reclaims. (a) reads the blocks the query then reads (plus what it over-asks: +32 % requests on the prototype's `and`
  row); (c) reads up to G times a miss's bytes (on this pass the total is the same, 28 against 26 MB). (d) by `pread`
  adds the kept ranges to the heap, 4.0 MB here, per read-only handle, where the mapping shares them between
  processes. The read-only open's file-backed resident memory falls with the advice (13.5 → 10.6 MB): no read-around.

## 6. Options, and a recommendation

| | Option | Gains (cold, this index) | Costs |
|---|---|---|---|
| A | **Ask for a search's blocks before reading them**: a term's `TermInfo` block in every segment, the first blocks of the lists its matcher opens (positions for a phrase), a text field's norms at their first use, the page's `IdList` blocks. Only after a read missed the block cache. | `term` 1.05 / 6.91 → 0.66 / 2.49 ms, sum −52 %; first query 35.0 → 28.0 read-write, 36.1 → 24.7 read-only; `phrase` 0.42 / 2.50 → 0.26 / 1.25 with positions | first pass on a warm page cache +8 % (2 µs per block's first read); `and` p50 0.20 → 0.33 in the prototype (over-asking; the matcher-level hook is meant to remove it, unmeasured); read-only medians lose the mapping's read-around (`term` p50 0.16 → 0.62, the pass's total +17 %) |
| B | **Ask for the open's ranges ahead**: every frame header and footer tail first, then each segment's table tails and raw sections, and the record blocks the open checks; the read-only open keeps the mapping | cold open 31.9 → 27.1 read-write, 45.2 → 25.7 read-only | warm open +0.15 to +0.21 ms (about 115 system calls); the read-only first query loses the open's read-around (36.1 → 40.6) unless A is in |
| C | The read-only open's kept ranges by `pread` (the leaf's (d)) | cold open 45.2 → 34.7 | 4.0 MB of heap per handle; warm open 1.85 → 3.83 ms; first query 36.1 → 42.1 |
| D | A miss reads its aligned group (128 KiB) | `term` p50 1.05 → 0.17, sum −52 %; `and` 0.20 / 1.92 → 0.14 / 0.39 | `term` p99 6.9 → 8.7; up to 8 times a miss's bytes on an index larger than the working set; undoes A's tail |
| E | Coalesce multi-block reads | none measurable | |

**Recommendation: A and B; not C, D or E.**
- A is what the leaf is about: a query that needs blocks from the disk waits for one round per stage instead of one
  per block. It changes no result, no error and no check, and it is exact: it asks for blocks the query reads next.
- B is the same idea at the open, gains more than C on the read-only open without C's copy, and makes the two modes
  open alike (27.1 and 25.7 ms). B without A makes the read-only first query slower, so B goes with A.
- D buys the harness's cold medians with its tails, on the strength of this pass being dense on a small index. If the
  cold p50 matters more than the cold p99 and the first query, D with groups of 8 is the option, alone, and then
  read-write behaves as read-only does today. I would not: the row a user feels after an open is the first query.
- **What A will not do**: bring the cold `term` p50 near the 0.13 ms of the whole-frame open (0.66 is the estimate),
  or fix that a term lookup reads 16 KiB per segment for one 56-byte record.

**Two points to decide with A** (both follow from §5.1):
1. Read-only, exact advice trades the pass's medians for its tail and its first query. The alternative is to leave a
   mapped segment's block reads to the mapping (no A when mapped): then B must not be applied read-only either, or
   the first query pays (§5.4), and the read-only open stays at 45 ms unless C is taken. I recommend exact advice in
   both modes: one read path, the same tails.
2. The 8 % on the first pass over a warm page cache. It can be removed by not advising once reads come back fast
   (a heuristic), or by trying a non-blocking read first (`preadv2` with `RWF_NOWAIT`, Linux only). I recommend
   accepting it in this leaf and measuring: no block-cache-warm row pays it.

**New leaves this finding suggests** (to add in phase 2, not done here):
- `TermInfo` is 23.5 % of the file, uncompressed, and a lookup reads a 16 KiB block per segment for 56 bytes; 42 % of
  the cold `term` row's blocks and 72 % of `and`'s. A format question (SPEC §5.3.1): smaller blocks for that section,
  or the record's hot fields beside the FST.
- A hit's id costs two `IdList` blocks (its record ends and its bytes): 16 reads for 10 hits.

**Platforms.** `posix_fadvise` exists on Linux, Android and the BSDs; macOS has `fcntl(F_RDADVISE)`; Windows has
nothing for a file handle. Elsewhere the advice is a no-op and the reads are as today. The call goes in
`persia_storage::sys` beside `pread` (ADR-0021).

## 7. SPEC and ADRs

- **No rule of SPEC changes**: no result, error, check or on-disk byte. §10.6 already lists readahead as the read
  path's ("range-request coalescing, readahead for sequential sections"), there for remote reads; its paragraph on a
  local database's segments (ADR-0073) says each block "is read from the file (or its mapping) when it is first
  decoded", which stays true: an advice reads nothing into the process. I propose one sentence there saying that the
  local read path may ask the operating system to read ahead the blocks a search or an open is about to read, that it
  is a hint with no effect on results or errors, and where it is a no-op.
- **§7.3 (interruption)** says what runs to its end past a deadline: "a step of a reader (one block decoded…)". An
  advice does not block and is not a step. One consequence to state: a search stopped at its deadline or cancelled
  may leave advised reads in flight in the kernel, which finish and stay in the page cache. The hints themselves must
  ignore their own failures and must not run a check the search would not run at that point (a hint for a segment
  whose FST is not checked yet would have to check it): so the order in which errors are reported is unchanged. I
  propose a clause in §7.3 with the §10.6 sentence.
- **ADR-0021** (OS calls std lacks) needs an amendment for `posix_fadvise`; **ADR-0073** decision 4 (how the bytes are
  read) one for the advice. No new ADR, unless D is chosen (a readahead policy is a decision of its own).
- **Format: no.**

## 8. What phase 1 asked

| Item | Where |
|---|---|
| The first query after a cold open, read-write and read-only, eviction verified | §2 (`t49a`) |
| The harness's cold `term`, `and` and `phrase` passes: blocks, sections, requests and sizes, disk wait against decode | §3 (`t49b`, the read log, the perf records) |
| The readahead the kernel does | §4 |
| (a) `posix_fadvise(WILLNEED)` of a plan's ranges | §5.1 |
| (b) coalescing neighbouring block reads | §5.2: nothing to coalesce |
| (c) larger ranges on a cold cache | §5.3 |
| (d) the read-only open's kept ranges by `pread` | §5.4: 34.7 ms against 45.2; asking ahead through the mapping reads 25.7 |
| Warm cost and memory of each | §5.5 |
| Options and a recommendation; SPEC | §6, §7 |

## 9. Phase 2: the hints, implemented and measured (ADR-0073 amended)

The user chose options A and B (2026-12-06): exact hints in both modes, the 8 % on a first pass over a warm page
cache accepted, one sentence in SPEC §10.6 and one clause in §7.3, ADR-0021 and ADR-0073 amended, no format change.
Commits: `2ac09e4e` (SPEC, ADRs), `145449fe` (storage: `posix_fadvise` behind `ContainerFile::advise_willneed`),
`6a44bf6b` (A: a search asks ahead), `068f4626` (B: an open asks ahead), `239159cf` (the gate across searches),
`9dd731bf` (the test-writer's tests), `2843fe9f`, `080f89b1`, the review fix-up `f8a60c81`, `10aa49f0` (a test for
the mutation check's one survivor). Code measured: **`10aa49f0`**; base `196c6b1`. Governor `performance`,
`perf_event_paranoid` 1 and `kptr_restrict` 1 before and after every run, never changed
(`phase2/profiling-state-phase2.csv`, 202 reads, 2026-12-06 22:36 to 2026-12-07 16:24). Data under
`docs/perf/data/2026-12-06-first-pass-reads/phase2/`.

**What a hint is.** `posix_fadvise(WILLNEED)` on the frame's file handle for bytes about to be read (Linux and
Android; nothing elsewhere), given only after one of a search's own reads missed the block cache: a thread counts
its own misses, a search reads the count around its planning, its views and its page, and tells its snapshot's
statistics when it missed, which the next plan hears once. A search asks for: a term's `TermInfo` block in every
segment whose FST is checked; before its views run, the first blocks of the lists each view's matcher opens (by the
shape of the plan) and the scored fields' norms; before a page of ids is read, the blocks of the hits' record ends,
then of the ids. An open asks for every segment's header and footer, then each segment's tables, raw sections and
checked record blocks. Hints change no result and no error, and never run an FST's first-use check.

### 9.1 The driver: cold open, first query, cold pass (`phase2/runs/`)

Run `t49p` (01:05:45 to 01:06:03): 15 cold iterations of four sides, the driver at the base and at the head
(`scripts/build-head49.sh`, SHA-256 in `phase2/build/binaries-head.sha256`), every eviction `mincore` verified at 0 of
20 570 pages; then 5 warm runs each. Medians (min–max), `phase2/runs/t49p-table.json`. A machine-wide stall hit
iterations 7 to 9 (6 runs of 60: `t49p-first.jsonl`); the medians stand with them.

| | base `196c6b1` | head `10aa49f` | change |
|---|--:|--:|--:|
| read-write cold open, ms | 31.49 (30.75–2 910.6) | **25.19** (24.69–375.4) | −20 % |
| read-only cold open, ms | 45.05 (44.56–2 634.4) | **24.15** (23.66–342.9) | −46 % |
| first query after the read-write cold open, ms | 35.13 (34.21–1 358.1) | **27.39** (26.76–293.5) | −22 % |
| first query after the read-only cold open, ms | 36.06 (35.30–907.6) | **28.80** (28.31–293.5) | −20 % |
| read-write warm open, ms | 3.799 | 3.892 | +0.09 ms |
| read-only warm open, ms | 1.865 | 1.946 | +0.08 ms |
| first query after a warm open, read-write / read-only, ms | 22.81 / 22.68 | 22.82 / 22.61 | |
| disk requests / KiB of the cold open, read-write | 105 / 5 488 | 114 / 4 424 | |
| disk requests / KiB of the cold open, read-only | 111 / 10 360 | 113 / 4 552 | |
| disk requests / KiB of the first query, read-write | 57 / 1 200 | 39 / 872 | |
| disk requests / KiB of the first query, read-only | 28 / 3 064 | 39 / 1 520 | |

The cold open is under 50 ms in both modes, and the two modes now open alike. The first query's cold surplus over a
warm one went from 12.3 to 4.6 ms read-write and from 13.4 to 6.2 read-only. What is left of it is serial by rule:
no FST is checked when the first query looks its term up, so its six `TermInfo` reads get no hint (ADR-0073's
amendment, decision 1), and the prototype's 28.0 ms had them (§5.1: it checked every segment's FST before the first
read, which changes the order of the checks).

Run `t49q` (01:06:03 to 01:06:45): 7 cold iterations of the pass, then 3 warm. `phase2/runs/t49q-pass.tsv`, p50 / p99
ms and the row's sum:

| Cold row | base, read-write | sum | head, read-write | sum | base, read-only | sum | head, read-only | sum |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| `term` | 1.055 / 7.115 | 308.5 | **0.723 / 2.583** | 162.5 | 0.158 / 7.418 | 152.0 | 0.690 / 2.762 | 164.6 |
| `and` | 0.197 / 1.888 | 83.9 | 0.336 / 1.588 | 84.5 | 0.130 / 0.387 | 30.0 | 0.233 / 1.671 | 72.5 |
| `phrase` | 0.423 / 2.487 | 121.5 | 0.400 / 1.876 | 104.8 | 0.176 / 2.730 | 75.8 | 0.355 / 2.018 | 94.2 |
| `filtered` | 0.221 / 0.527 | 49.6 | 0.224 / 0.610 | 52.9 | 0.231 / 0.534 | 51.5 | 0.220 / 0.535 | 50.2 |
| `sorted` | 0.187 / 0.811 | 42.1 | 0.193 / 0.763 | 44.1 | 0.182 / 0.776 | 40.0 | 0.186 / 0.762 | 43.9 |
| `facet` | 0.263 / 0.947 | 58.4 | 0.263 / 1.121 | 60.8 | 0.261 / 0.930 | 58.5 | 0.261 / 0.927 | 59.1 |

- **Read-write `term`**: p50 −31 %, p99 −64 %, sum −47 %. `phrase`: −5 %, −25 %, −14 %.
- **Read-write `and`: p99 −16 %, sum +0.8 %, p50 +71 %** (0.197 → 0.336 ms). §9.4 has the cause: not over-asking,
  as §5.1 supposed, but the kernel's own readahead, which a hinted read no longer starts.
- **`filtered`, `sorted`, `facet`** read few blocks: their sums read 4 to 7 % higher, `facet`'s p99 0.95 → 1.12.
- **Read-only**, as the decision accepted (ADR-0073 amended): the hints replace the mapping's read-around. `term` p50
  0.158 → 0.690 ms and p99 7.42 → 2.76; `and` 0.130 / 0.387 → 0.233 / 1.671; `phrase` 0.176 / 2.730 → 0.355 /
  2.018; the three rows' total 257.7 → 331.3 ms (+29 %; the prototype measured +17 %).

### 9.2 Warm cost (`phase2/runs/t49r-warm.tsv`, run `t49r`, 01:07:10 to 01:08:14)

Seven warm runs of five passes per side. Passes 2–5 read every block from the block cache (the harness's warm rows);
pass 1 decodes each block once from the page cache. Median of 7 files (minimum):

| Row, ms | base, read-write | head, read-write | base, read-only | head, read-only |
|---|--:|--:|--:|--:|
| `term`, warm p50 | 0.0723 (0.0722) | 0.0723 (0.0701) | 0.0718 (0.0714) | 0.0731 (0.0718) |
| `and`, warm p50 | 0.0862 (0.0860) | 0.0871 (0.0855) | 0.0855 (0.0852) | 0.0867 (0.0854) |
| `phrase`, warm p50 | 0.1262 (0.1238) | 0.1266 (0.1251) | 0.1247 (0.1236) | 0.1275 (0.1266) |
| `filtered`, warm p50 | 0.2166 (0.2103) | 0.2120 (0.2081) | 0.2134 (0.2040) | 0.2136 (0.2091) |
| `sorted`, warm p50 | 0.1779 (0.1736) | 0.1804 (0.1753) | 0.1759 (0.1676) | 0.1810 (0.1787) |
| `facet`, warm p50 | 0.2523 (0.2510) | 0.2530 (0.2443) | 0.2523 (0.2453) | 0.2527 (0.2511) |
| `term`, pass 1 sum (page cache warm, block cache empty) | 36.05 | **38.70** (+7.4 %) | 34.05 | **36.51** (+7.2 %) |
| `and`, pass 1 sum | 30.30 | 31.84 (+5.1 %) | 29.00 | 30.87 (+6.4 %) |
| `phrase`, pass 1 sum | 51.02 | 53.32 (+4.5 %) | 50.46 | 52.65 (+4.3 %) |

The table's block-cache-warm rows read −2.1 to +1.4 % read-write (`sorted` +1.4 %) and 0 to +2.9 % read-only
(`sorted` +2.9 %, `phrase` +2.2 %, `term` +1.8 %, `and` +1.4 %). The first pass of `term`, `and` and `phrase` over
a warm page cache costs 4 to 7 % more (the other rows −1.6 to +3.0 %), as accepted: a hint for pages already
resident is a system call per block's first read.

**The warm rows on aligned rebuilds of the driver** (run `t49s`, 02:49:48 to 02:50:52: `scripts/drv-align49.sh`,
the driver rebuilt at the base and at the head with `-C llvm-args=-align-all-functions=6`, the same seven warm runs,
`phase2/runs/t49s-warm.tsv`), warm p50, base → head: `term` 0.0726 → 0.0730 read-write and 0.0719 → 0.0721
read-only, `and` 0.0862 → 0.0861 and 0.0853 → 0.0863, `phrase` 0.1251 → 0.1254 and 0.1247 → 0.1247, `filtered`
0.2118 → 0.2162 and 0.2151 → 0.2120, `facet` 0.2534 → 0.2541 and 0.2531 → 0.2546: within 0.6 % but for `filtered`
(+2.1 % read-write, −1.4 % read-only) and `and` read-only (+1.2 %), so what `t49r` read on `term` and `phrase`
read-only was placement. **`sorted` stays slower: 0.1709 → 0.1754 (+2.6 %) read-write and 0.1716 → 0.1740
(+1.4 %) read-only**, which the rounds below confirm for that row alone.

**`sorted` alone, 20 rounds of base, head, head, base per mode** (`scripts/sorted49.sh`: each run opens the index
and runs the row's 200 queries nine times, the last eight warm; the p50 of each run's 1 600 warm queries; no
block-cache miss in any warm pass):

| Binaries | mode | base, median of 40 runs (quartiles) | head | rounds with the head slower | median of the rounds' differences |
|---|---|--:|--:|--:|--:|
| as measured (`t49u`, 02:54:21 to 02:55:47) | read-write | 0.1739 (0.1731–0.1750) | 0.1787 (0.1767–0.1801) | 19 of 20 | +2.4 % |
| | read-only | 0.1745 (0.1734–0.1758) | 0.1799 (0.1786–0.1811) | 20 of 20 | +2.8 % |
| aligned (`t49t`, 02:52:01 to 02:53:25) | read-write | 0.1700 (0.1678–0.1710) | 0.1716 (0.1700–0.1732) | 18 of 20 | +1.0 % |
| | read-only | 0.1694 (0.1677–0.1707) | 0.1727 (0.1712–0.1742) | 17 of 20 | +1.7 % |

**The warm `sorted` row is slower at the head, by 2.4 to 2.8 % at its median, 1.0 to 1.7 % with every function
aligned.** It is not work the hints add: no read of these passes misses the block cache, so no hint is asked for,
and the whole run executes the same instructions within 0.1 % (`perf stat`, user space, three runs per side and
mode, `phase2/runs/t49v-perfstat.tsv`: 5.9081 against 5.9132 × 10⁹ read-write, 5.9073 against 5.9108 read-only;
aligned 5.9078 against 5.9103 and 5.9058 against 5.9103; the open's hint calls are in those counts). The same
instructions take longer: code layout inside a hot function, which aligning function starts does not undo. The row
looks the block cache up about 1 100 times per query (ROADMAP 15.2.40), and this leaf added a line to that
function's miss path. §9.7 follows that lead: a change there was tried, measured and reverted; ROADMAP 15.2.56.

### 9.3 Engine benches, A/B and placement (`phase2/bench/`)

Criterion medians (95 % CI), run `after49` (01:09:18 to 01:15:30; `scripts/bench49.sh`, base binaries from the base
worktree, head binaries from the main checkout, SHA-256 in `phase2/build/binaries-after49.sha256`; base then head
for each binary; `phase2/bench/before-after.txt`, estimates under `phase2/bench/estimates/`):

| Bench | before | after | change |
|---|--:|--:|--:|
| `database/open_13_segments` | 6.243 ms | 6.230 ms | −0.2 % |
| `read_only/reopen_13_segments` | 740.3 µs | 765.1 µs | **+3.4 %** |
| `read_only/reopen` | 7.015 ms | 7.046 ms | +0.4 % |
| `read_only/refresh_one_put`, `refresh_unchanged`, `refresh_unchanged_backlog` | 124.9, 100.8, 216.9 µs | 124.0, 102.0, 216.4 µs | −0.7, +1.2, −0.2 % |
| `segment_open/large_dict`, `large_dict_first_use` | 594.6 µs, 50.91 ms | 559.5 µs, 48.27 ms | −5.9, −5.2 % |
| `search_suite/term`, `and`, `or` | 45.52, 145.2, 304.7 µs | 45.44, 138.7, 283.3 µs | −0.2, −4.5, −7.0 % |
| `search_suite/phrase` | 188.3 µs | 209.7 µs (198.8–221.4) | **+11.3 %** |
| `search_suite/sorted`, `filtered`, `facets` | 145.3, 162.2, 170.8 µs | 147.7, 148.5, 167.9 µs | +1.7, −8.4, −1.7 % |
| `search_suite/explain`, `explain_filtered` | 130.5, 176.1 µs | 129.5, 175.4 µs | −0.8, −0.4 % |

These benches open `SimFile` containers or segments in memory, where a hint is a call that does nothing.

**Regressions, A/B and placement.**
- A/B, base, head, base, head on the same binaries (`scripts/ab49.sh`, run `ab1`, 01:56 to 02:00,
  `phase2/bench/ab1-*-table.txt`): `phrase` 197.6, 191.7, 194.1, 195.1 µs and `refresh_unchanged` 101.7, 100.1,
  101.5, 100.1 µs are level (the first readings were noise); `reopen_13_segments` 738.0, 748.2, 755.1, 773.4 µs,
  `term` 46.18, 47.06, 46.78, 47.46 µs and `sorted` 144.0, 143.6, 147.7, 152.1 µs read higher at the head or mixed.
- Aligned rebuilds of both (`-C llvm-args=-align-all-functions=6`, own target directories), base, head, head, base
  (`scripts/ab-align49.sh`, 02:04:02 to 02:06:40, `phase2/bench/align-table.txt`): `term` 45.72, 45.47, 46.68, 46.52
  µs and `sorted` 148.5, 146.4, 147.7, 152.1 µs are level: **placement**. `reopen_13_segments` 751.5, 763.5, 764.9,
  755.7 µs stays **+1.4 %** at the head.
- **`reopen_13_segments` is option B's warm-open cost in a simulated file**: about 300 hint calls for 13 segments
  that do nothing but take the `SimFile`'s recording lock and clone the segment's source handle, some 10 µs. On a
  real file it is the +0.08 to +0.09 ms of §9.1's warm opens (the decision's table said +0.15 to +0.21). Left as it
  is and recorded as ROADMAP 15.2.55.
- The compare harness's warm `sorted` p50 (+5 %, `docs/benchmarks/compare-2026-12-07-200k-after-15.2.49.md`) is the
  same row. Criterion's `sorted` is level under aligned rebuilds here; the driver's is not (§9.2: +1.0 to +1.7 %
  aligned, +2.4 to +2.8 % as measured, on the same instructions): a warm row that is slower, ROADMAP 15.2.56.

### 9.4 Two corrections to phase 1

- **§4 said the kernel reads nothing ahead on the read-write path. It does, once the neighbours of a read are in
  the page cache.** At the base, 207 of the cold `and` row's 414 block reads returned in under 30 µs, their pages
  already read by the kernel around earlier reads; 265 of `term`'s 1 425 and 173 of `phrase`'s 472
  (`runs/t49b-pagecache-rw-cold-1.tsv`, the phase-1 read log). A hint fills the page cache before the read, so the
  read finds its pages and never starts that readahead: the head's `and` row makes 397 disk requests where the base
  makes 306 (`t49q`). That, not over-asking, is why the `and` median is worse: on a sanity build
  with the read log (the lookup gate of `s5`, one cold pass, context) every block the `and` row was hinted for was
  then read by the query that asked (`phase2/sanity/s5-log-rw-summary.tsv`: 52 of 52 `Postings`, 209 of 209
  `TermInfo`; of the row's 414 block reads, 261 were asked for first). A rule that leaves a block to the kernel
  when the block before it is
  cached was tried (sanity run `s6`, 3 iterations, context): it gives the `and` row back (0.209 / 1.72 ms, sum 85.4)
  and takes half of `term`'s gain (0.929 / 3.80, sum 220.5 against 0.756 / 2.73, 170.6 without it). Not adopted;
  ROADMAP 15.2.53.
- **§5.1's `phrase` numbers with `lists=2` (0.259 / 1.249 ms) were an artifact.** The prototype asked for the
  positions of every term at its first lookup, in the `term` and `and` rows too (the 311 extra requests §5.1 counted
  as a cost), so the `phrase` row found them in the page cache. Asking for positions only when a phrase is planned,
  as the implementation does, the row reads 0.400 / 1.876 ms against the base's 0.423 / 2.487.

### 9.5 Tests, mutation, fuzz, review

- **The corruption suites detect what they detected**: `segment` (134 tests, 3 new), `database_replay`,
  `database_fst_damage`, `fst_checks_counted` pass unchanged; `tests/segment/advised.rs` opens every golden
  fixture's byte flips through a hinting source and requires the open of a source without hints.
- **The test-writer's pass** (tests only): `tests/read_ahead_equivalence.rs` (a seeded property: the writer's
  segments in memory against read-write and read-only reopens, cold and warm, the calling thread and the pool: the
  same hits, scores, facets and errors; the gate's edges; a database on a real file, mapped and not),
  `tests/read_ahead_errors.rs` (damaged blocks and FSTs: the same error, in the same order, with the same FST checks
  and reads as without hints; I/O errors reported by their read and not kept).
- **Mutation check** (`scripts/mut49.sh`, `phase2/mut/`): 28 mutants at `080f89b1`, all killed; after the review
  fix-up the 13 it touched at `f8a60c81`: 12 killed, one survived (a view's own misses ignored), which got a test
  (`10aa49f0`) and is killed (`results-run3.txt`). Each mutant compiled; files restored from copies, the tree equal
  to HEAD after each run.
- **Fuzz**: `segment` (which opens every input by ranges too) 4 589 runs in 181 s on `f8a60c81`, clean
  (`phase2/fuzz/segment.log`).
- **Review**: four `code-reviewer` passes (correctness, SPEC and error order, storage and API, warm cost and tests),
  each finding checked by a second reader: no blocker, three majors after de-duplication (`phase2/review/
  verdicts.tsv`), fixed in `f8a60c81`: the gate listened to every miss of the shared block cache (a merge, a
  document read, another collection); a cache of capacity 0 never closed it; half of the plan walk's branches had
  no test.
- **Not covered by a test**: that `File`'s `advise_willneed` reaches the kernel (removing the override fails no
  test: a hint has no result to observe but the page cache, which the driver's `mincore` checks and the timings
  above read, on Linux only), and hints to the file a compaction wrote (`SimFs` records no advice for it; the engine's
  `hints_follow_a_relocated_segment` covers the segment's side).

### 9.6 The leaf's [T]

| [T] | Before (base `196c6b1`) | After (head `10aa49f`) | Where |
|---|--:|--:|---|
| harness, cold `term` p50 / p99, ms | 0.924 / 6.011, 0.915 / 6.051 | **0.603 / 2.315, 0.603 / 2.277** | the compare write-up |
| harness, cold `and` | 0.198 / 1.642, 0.200 / 1.714 | 0.284 / 1.323, 0.291 / 1.320 | p50 worse, §9.4 |
| harness, cold `phrase` | 0.360 / 2.083, 0.378 / 2.213 | 0.342 / 1.789, 0.353 / 1.698 | |
| harness, first query after a cold open, ms | 31.44, 32.02 | **25.40, 25.39** | |
| harness, cold open, ms | 27.63, 27.28 | **20.61, 20.56** | |
| driver, cold open read-write / read-only, ms | 31.49 / 45.05 | **25.19 / 24.15** | §9.1, both under 50 |
| driver, first query read-write / read-only, ms | 35.13 / 36.06 | **27.39 / 28.80** | §9.1 |
| no warm row slower under A/B | | **not met for two rows**: `reopen_13_segments` +1.4 % (B's warm-open cost, 15.2.55) and warm `sorted` +1.0 to +1.7 % under aligned rebuilds of the driver (15.2.56); the others level | §9.2, §9.3 |

Left for later, each a ROADMAP leaf: `TermInfo`'s 16 KiB per lookup (15.2.50), two `IdList` blocks per hit (15.2.51),
a page of rows (15.2.52), the kernel's readahead beside the hints (15.2.53), a hint longer than the device's cut
(15.2.54), the warm open's hint calls (15.2.55), the warm `sorted` row (15.2.56), and CI running the engine's
`test-hooks` suites (0.6.14).

### 9.7 The warm `sorted` row: one change tried, measured and reverted

**Where the cycles are** (`perf record -e cycles:u` at 20 kHz, three runs per side of §9.2's `sorted`-alone run,
read-write, 03:09:43 to 03:09:48; `phase2/runs/t49-perf-symbols-sorted.tsv`: the difference, the base and the head in
10⁶ cycles by symbol; context, the record's own cost is in it): at the head `BlockCache::get_item` is a function of
its own (26.0 of the run's 2 684) where the base has it inlined into its callers, and two functions this leaf did
not touch take more: `top_sorted` 385.6 → 443.6 and `Postings::advance` 195.6 → 233.6. The per-thread count this
leaf added to `get_item`'s miss path changed what the compiler inlines around the lookup.

**The change**: the count in a `#[cold] #[inline(never)]` function of its own (`167e074e`; `scripts/
exp56-cold-miss.diff` is its scratch form on `10aa49f0`). A mutant of the moved line is killed (`phase2/mut/
results-run4.txt`). Everything was measured again at `167e074e` against the base (`scripts/remeasure49.sh`, 03:20
to 03:35, then the comparison runs).

| Build | `sorted` warm p50 over 20 rounds, read-write: base → head, median of the rounds' differences (rounds with the head slower) | read-only |
|---|--:|--:|
| `10aa49f0` as built (`t49u`, §9.2) | 0.1739 → 0.1787, +2.4 % (19) | 0.1745 → 0.1799, +2.8 % (20) |
| `10aa49f0`, every function aligned (`t49t`) | 0.1700 → 0.1716, +1.0 % (18) | 0.1694 → 0.1727, +1.7 % (17) |
| the change, scratch build on `10aa49f0` (`t49w`, 03:11:27 to 03:12:53) | 0.1748 → 0.1738, −0.2 % (9) | 0.1755 → 0.1736, −1.0 % (5) |
| `167e074e` as built (`t49ab`, 03:24:55 to 03:26:21) | 0.1749 → 0.1754, +0.6 % (14) | 0.1758 → 0.1763, +0.5 % (14) |
| `167e074e`, every function aligned (`t49ac`, 03:27:01 to 03:28:27) | 0.1694 → 0.1761, +3.7 % (19) | 0.1696 → 0.1749, +3.0 % (19) |

- **The compare harness at `167e074e`** (`phase2/compare-167e074/`: head runs `2026-12-07T0637-200k-167e074e82da`
  and `2026-12-07T1333-200k-167e074e82da`; base runs `2026-12-07T0646-200k-196c6b18fef0`,
  `2026-12-07T1323-200k-196c6b18fef0`, `2026-12-07T1340-200k-196c6b18fef0`; all five eligible, governor
  `performance`). The machine suspended from 03:50:42 to 10:04:59, inside the first base run (`…T0646…`: one
  repetition set discarded, the one the suspend fell into; two measured repetitions before it and three after);
  a head run started at 10:11 stopped, disturbed four times just after the resume, and left no result; the last
  head and base runs ran under an inhibitor lock against another suspend (`scripts/compare49c.sh`). Warm
  `sorted` p50: **0.175 and 0.176 ms against 0.171, 0.169 and 0.170** (+3 %; it was 0.178 and 0.180 against
  0.169 and 0.172); warm `and` reads lower, 0.081 and 0.081 against 0.084, 0.083 and 0.084; the other warm rows
  overlap.
- **Criterion at `167e074e`, one before/after, not repeated** (`phase2/bench/before-after-after49b.txt`):
  `search_suite/filtered` 152.0 → 191.8 µs (**+26.2 %**) and `explain_filtered` 175.5 → 219.0 µs (**+24.7 %**),
  which read −8.4 and −0.4 % at `10aa49f0`; `and` +6.3 %, `sorted` +0.6 %, `reopen_13_segments` +1.6 %,
  `open_13_segments` +2.3 %.
- **The cold numbers are the same at both commits** (context for §9.1 and the compare write-up, from a commit
  whose read path differs only in where that count is compiled). Harness: cold open 21.10 and 20.64 ms against
  27.24, 26.95, 27.24; first query 25.36 and 25.64 against 31.88, 31.55, 31.90; cold `term` 0.599 / 2.335 and
  0.593 / 2.303 against 0.932 / 6.087, 0.910 / 5.983, 0.898 / 5.883; `and` 0.288 / 1.292 and 0.275 / 1.292
  against 0.199 / 1.613, 0.202 / 1.659, 0.192 / 1.508; `phrase` 0.340 / 1.842 and 0.336 / 1.744 against 0.367 /
  2.157, 0.364 / 2.255, 0.366 / 2.069. Driver (`t49x`, 15 cold iterations; `t49y`, 7; `t49z`, warm): cold open
  31.66 → 25.52 ms read-write and 45.15 → 24.31 read-only, first query 34.76 → 27.08 and 35.81 → 28.78; cold
  `term` 1.059 / 7.094 → 0.730 / 2.625 read-write; warm `sorted` 0.1769 → 0.1774 and 0.1768 → 0.1768.

**Reading.** The same queries, doing the same work, read between −1.0 and +3.7 % of the base on five builds; a
cold function for the count made the as-built driver level, left the harness 3 % slower, made the aligned build
worse, and moved two criterion rows by a quarter in the one reading taken. That is one more layout, not a fix:
**reverted** (`eb469d73`; the code is `10aa49f0`'s again, which §9.1 to §9.6 and the compare write-up measure).
What is established: the row is slower at this leaf's code as built, by 2.4 to 2.8 % in the driver and 5 % in the
harness, on the same instructions, and the inlining around the block cache's lookup is where it changed. What is
not: a change that holds on every build. ROADMAP 15.2.56.

### 9.8 The count out of the block cache (ROADMAP 15.2.56, 2026-12-07, after #169)

**The change** (`00785fa5`, test `9421cfd2`). §9.7 left the per-thread count in `BlockCache::get_item`'s miss path
and showed that it changed what is inlined around the lookup. The count leaves the block cache: `get_item` is the
base's code again, line for line. A block read from a ranged segment's source counts instead
(`Ranged::read_block` in `segment/read/source.rs`, never inlined; `segment::thread_source_reads`), and only when
the cache that missed keeps blocks, which the miss path alone finds out. A read past the cache and a cache of
capacity 0 count nothing, as before. **One case changes**: a segment held in memory (a flush's or a merge's new
segment, until the database is reopened) reads no source, so a miss on it no longer counts; before, it did, and
a search that missed only there asked for the blocks of the snapshot's ranged segments. A block decoded from
memory says nothing about the disk, so this is what the gate means; it changes which hints are given, never a
result. The gate's readers are unchanged but for the name.

**Tests.** The engine suite passes (1 799 tests, `--features test-hooks`); the count's own test
(`a_thread_counts_its_own_reads_of_blocks_a_keeping_cache_missed`) replaces the block cache's. Mutation
(`phase2/mut/`): run 5 at `00785fa5` killed three of five, one mutant survived (a read past the cache counted:
no caller reads a ranged stream that way today, verification reads the whole frame) and one did not apply (its
line was written wrong); run 6 at `9421cfd2`, which adds a read past the cache to the count's test, kills all
five (`results-run6.txt`).

**Measured at `00785fa5` against the base `196c6b1`** (`scripts/chain57.sh`, `remeasure57.sh`; 11:55 to 12:17 on
2026-12-07, **the machine in use**: every number of this section is higher and wider than the night's, on both
sides).

| `sorted` warm p50 over 20 rounds, base → head, median of the rounds' differences (rounds with the head slower) | read-write | read-only |
|---|--:|--:|
| `10aa49f0` as built (`t49u`, §9.2) | 0.1739 → 0.1787, +2.4 % (19) | 0.1745 → 0.1799, +2.8 % (20) |
| `10aa49f0`, every function aligned (`t49t`) | 0.1700 → 0.1716, +1.0 % (18) | 0.1694 → 0.1727, +1.7 % (17) |
| **`00785fa5` as built** (`t57s`, 12:05:47 to 12:07:15) | 0.1772 → 0.1749, **−1.2 %** (7) | 0.1782 → 0.1781, **+0.3 %** (10) |
| **`00785fa5`, every function aligned** (`t57t`, 12:08:51 to 12:10:19) | 0.1737 → 0.1721, **0.0 %** (10) | 0.1724 → 0.1731, **+0.7 %** (13) |

- **The driver's other runs** (`t57p`, 15 cold iterations; `t57q`, 7; `t57r`, 7 warm runs of five passes): cold open
  32.94 → 26.78 ms read-write and 46.85 → 25.60 read-only; first query 36.08 → 27.85 and 37.14 → 29.15; cold `term`
  1.08 / 7.609 → 0.735 / 2.831 read-write and 0.161 / 7.512 → 0.704 / 2.933 read-only; cold `and` 0.201 / 1.941 →
  0.344 / 1.636. The hints do what they did. Warm p50: `sorted` 0.1780 → 0.1776 and 0.1769 → 0.1744, `term`
  0.0723 → 0.0735 and 0.0710 → 0.0710, `and` 0.0863 → 0.0874 and 0.0853 → 0.0849, `filtered` 0.2176 → 0.2179 and
  0.2162 → 0.2157; read-write `phrase` 0.1226 → 0.1306 (+6.5 %) and `facet` 0.2525 → 0.2618 (+3.7 %) stand out,
  where read-only reads 0.1207 → 0.1225 and 0.2498 → 0.2511; so do read-write `typo/relaxed` 0.1070 → 0.1126
  (+5.2 %) and `overconstrained/relaxed` 0.2100 → 0.2157 (+2.7 %), read-only 0.1075 → 0.1063 and 0.2030 → 0.2037:
  one run of 7 files on a busy machine, not repeated.
- **Criterion, one before/after on the busy machine, not repeated** (`phase2/bench/before-after-after57.txt`):
  `sorted` −5.4 %, `term` −4.6 %, `facets` −10.7 %, `filtered` +16.9 %, `or` +20.3 %, `and` +4.1 %,
  `reopen_13_segments` +1.0 %. Three single readings of these rows now disagree by more than they measure
  (`filtered`: −8.4 % at `10aa49f0`, +26.2 % at `167e074e`, +16.9 % here); none was taken under A/B.
- **The compare harness** (`phase2/compare-00785fa/`). Two eligible head runs, `2026-12-07T1519-200k-00785fa5eb04`
  (4 repetition sets discarded) and `2026-12-07T1556-200k-00785fa5eb04` (7): warm `sorted` p50 **0.179 and 0.179
  ms**. The two base runs between them stopped, disturbed four times each (`base-runs-stopped.txt`), so these head
  runs have no base of their session; the night's base runs read 0.169 to 0.172. A same-session A/B that is **not
  eligible** (`scripts/compare57n.sh`: persia only, `--allow-noisy`, base, head, base, head, 13:28 to 14:03): warm
  `sorted` p50 **0.174, 0.184, 0.172, 0.180 ms**; the other warm rows of those four runs: `term` 0.070, 0.071,
  0.069, 0.071; `and` 0.087, 0.085, 0.089, 0.083; `phrase` 0.124, 0.127, 0.126, 0.125; `filtered` 0.218, 0.223,
  0.217, 0.217; `facet` 0.255, 0.258, 0.255, 0.259.

**Reading.** In the driver the slowdown is gone, as built and with every function aligned: the count in the
lookup's miss path was its cause there. In the harness the row still reads about 5 % above the base in the one
same-session comparison there is, which is not eligible; the adapter is another binary, built in the
`benches/compare` workspace. **The harness verdict is open** until two eligible runs per side, alternating, are
taken on an idle machine (`scripts/harness-tonight.sh`). ROADMAP 15.2.49 and 15.2.56 stay open; if the harness still
reads the row slower, the next step is cycles by symbol of the adapter at base and head.

### 9.9 One clean set at `6eafc17`, and the adapter's profile (2026-12-07, 15:31 to 16:25, the machine idle)

**The head** adds two things to §9.8's (`6eafc174`): a source read counts once it has its bytes (a read that fails
fetched no block; `a_read_that_fails_is_not_counted`), and a database-level test on a snapshot of two segments read
by ranges and one held in memory (`a_miss_on_a_segment_in_memory_alone_asks_for_nothing`: on `main` it fails, the
plan after an in-memory miss asks for two segments' records at once). Engine suite: 1 801 tests.

**One session, one sleep inhibitor** (`scripts/build-final57.sh`, then `scripts/final57.sh`; data under
`phase2/final-6eafc17/`). Three sides, every binary built first and checked by SHA-256: **old**, `196c6b1`, the code
before #169, which the leaves' [T] compare against; **main**, `19ed142` (#169 squashed, #170); **head**, `6eafc17`.

**The comparison harness**: six runs, old, main, head, twice, in that order. **All six are eligible**, each at its
first try, no repetition set discarded, no suspend (`final57.out`).

| p50 / p99 ms | old `…T1831…`, `…T1852…` | main `…T1838…`, `…T1859…` | head `…T1845…`, `…T1907…` |
|---|--:|--:|--:|
| **warm `sorted`** | **0.169 / 0.628, 0.168 / 0.581** | **0.175 / 0.655, 0.176 / 0.600** | **0.176 / 0.686, 0.180 / 0.606** |
| warm `term` | 0.067 / 0.118, 0.068 / 0.114 | 0.068 / 0.117, 0.068 / 0.115 | 0.066 / 0.111, 0.068 / 0.114 |
| warm `and` | 0.084 / 0.347, 0.085 / 0.360 | 0.082 / 0.320, 0.080 / 0.322 | 0.080 / 0.322, 0.080 / 0.317 |
| warm `phrase` | 0.120 / 1.221, 0.121 / 1.383 | 0.120 / 1.296, 0.120 / 1.187 | 0.120 / 1.297, 0.121 / 1.198 |
| warm `filtered` | 0.208 / 0.503, 0.206 / 0.492 | 0.209 / 0.502, 0.210 / 0.498 | 0.207 / 0.500, 0.208 / 0.498 |
| warm `facet` | 0.251 / 0.961, 0.250 / 0.971 | 0.251 / 1.078, 0.252 / 0.968 | 0.247 / 0.946, 0.250 / 0.941 |
| cold open, ms | 26.18, 26.08 | 20.13, 20.83 | 19.88, 20.18 |
| first query after it, ms | 31.06, 31.44 | 24.45, 25.22 | 24.82, 24.92 |
| cold `term` | 0.901 / 6.075, 0.916 / 6.035 | 0.595 / 2.157, 0.610 / 2.455 | 0.587 / 2.071, 0.615 / 2.149 |
| cold `and` | 0.198 / 1.531, 0.190 / 1.637 | 0.273 / 1.326, 0.282 / 1.338 | 0.279 / 1.344, 0.288 / 1.358 |
| cold `phrase` | 0.360 / 2.061, 0.357 / 2.034 | 0.331 / 1.780, 0.337 / 1.788 | 0.340 / 1.781, 0.347 / 1.883 |
| cold `overconstrained/exact` | 0.062 / 0.221, 0.061 / 0.234 | 0.060 / 0.307, 0.061 / 0.327 | 0.061 / 0.331, 0.061 / 0.332 |

(Run ids: `2026-12-07T<hhmm>-200k-<commit>`, the minute in UTC; `report-{old,main,head}-{1,2}.md`.)

- **Warm `sorted` in the harness is still slower than before #169**: 0.176 and 0.180 ms at the head against 0.169
  and 0.168 (+4 to +7 %). Against main the head is level within the two runs (0.176, 0.180 against 0.175, 0.176):
  the change of §9.8 adds nothing and removes nothing there. The other warm rows are level across the three sides
  (`and` reads lower at main and head).
- **The cold rows** are what #169 measured, at main and at the head alike.

**The driver** (old against head): cold open 31.93 → 25.73 ms read-write and 45.24 → 24.32 read-only; first query
34.62 → 27.12 and 35.78 → 28.58 (`t58p`, 15 cold iterations); cold `term` 1.049 / 7.154 → 0.721 / 2.707 read-write
and 0.156 / 7.562 → 0.690 / 2.824 read-only, `and` 0.195 / 1.895 → 0.333 / 1.583 and 0.130 / 0.382 → 0.229 / 1.679,
`phrase` 0.421 / 2.528 → 0.397 / 1.933 and 0.175 / 2.522 → 0.355 / 2.069; the read-only cold pass's three rows
257.3 → 331.3 ms, +29 % (`t58q`). Warm `sorted`, 20 rounds:

| `sorted` warm p50, old → head, median of the rounds' differences (rounds with the head slower) | read-write | read-only |
|---|--:|--:|
| as built (`t58s`, 16:17:45 to 16:19:11) | 0.1729 → 0.1730, **+0.2 %** (12) | 0.1742 → 0.1744, **−0.2 %** (8) |
| every function aligned (`t58t`, 16:19:31 to 16:20:58) | 0.1679 → 0.1863, **+10.9 %** (20) | 0.1685 → 0.1866, **+10.9 %** (20) |

As built the driver is level. The aligned build of this head is 11 % slower in every round, where the aligned build
of `00785fa5` was level (§9.8) and the two differ by a line in a function no warm query runs: the row follows how
the code is laid out, not what it does.

**`read_only/reopen_13_segments`** (criterion, medians, µs): as built, old, main, head, twice: 738.0, 755.3, 763.0,
747.6, 754.8, 767.8 (main +1.7 %, head +3.0 % over old); aligned, old, head, head, old: 735.7, 740.6, 763.8, 733.2
(`reopen-table.txt`). The open's hint calls, ROADMAP 15.2.55; the head's two aligned readings are 3 % apart.

**The adapter's profile** (`scripts/prof57.sh`, 16:24; `phase2/final-6eafc17/prof/`): `adapter-persia profile
--kinds sorted --passes 20` (4 000 warm `sorted` queries) on one index for the three sides, three rounds
alternating, once under `perf stat` and once under `perf record -e cycles:u -F 20000`. The latencies it prints are
context, never a measured row.

| mean of three | old | main | head |
|---|--:|--:|--:|
| `sorted` p50 under `perf stat`, ms (the three runs) | 0.173, 0.173, 0.175 | 0.183, 0.182, 0.181 | 0.183, 0.184, 0.185 |
| instructions, 10⁹ | 13.135 | 13.110 | 13.112 |
| cycles, 10⁹ | 5.302 | 5.587 (+5.4 %) | 5.576 (+5.2 %) |
| branch misses, 10⁶ | 11.51 | 11.72 | 11.06 |

The adapter alone reproduces the harness: +5 % at its median at main and at the head, on **0.2 % fewer**
instructions. By symbol (`symbols.tsv`: head minus old, main minus old, old, main, head, in 10⁶ cycles; the file
cuts the symbols' type arguments, so its `<>::block` and `<>::get_slow` rows each add several types' methods: the
two rows below marked with their type are split from the records):

| Symbol | old | main | head |
|---|--:|--:|--:|
| `top_sorted` | 883.8 | 1 034.2 | 1 066.6 (+21 %) |
| `Postings::advance` | 400.7 | 455.8 | 579.2 (+45 %) |
| `BlockCache::get_item` (a function of its own) | 0 (inlined) | 61.7 | 64.4 |
| `HashMap<Key, usize>::get` (a function of its own) | 0 (inlined) | 38.7 | 38.9 |
| `RawTable::find` | 22.2 | 0 | 0 |
| `postings::advance_to` | 169.0 | 212.7 | 226.4 |
| `ForBuf::get_slow` | 104.3 | 116.8 | 159.8 |
| `Stream::block` (holds the lookup where it is inlined) | 51.4 | 3.7 | 3.0 |
| all symbols | 5 148 | 5 561 | 5 796 |

**What differs.** In the adapter, as in the driver at `10aa49f0` (§9.7), the block cache's lookup (`get_item`, and
the hash map's `get` inside it) is compiled as functions of their own at main and at the head, where the code before
#169 has them inlined into their callers; the loops that make the lookups, `top_sorted` and `Postings::advance`,
then cost more cycles for the same instructions (17 and 14 % more at main, 21 and 45 % at the head; the lookup
itself, `Stream::block` and the table's `find` before, `get_item` and `get` after, 74 → 104 → 106). At the head
`get_item`'s source is the old one, line
for line, and it is still not inlined: what decides is not that function's text but the compiler's inlining of it
into `Stream::block` and its callers, which #169 gave more of (the hints read through the same streams) and whose
miss closure changed. Moving the count (§9.7, §9.8) changes that decision in one binary and not in another: the
driver as built is level, the adapter is not, the aligned driver is 11 % slower.

**Verdict.** Under eligible A/B the harness's warm `sorted` row is still 4 to 7 % slower than before #169, so the
leaves' [T] is not met: **ROADMAP 15.2.49 and 15.2.56 stay open.** Against main this branch is level. What the
profile points to as the next step is to stop leaving the lookup's inlining to the compiler's heuristics: the hit
path of `BlockCache::get_item` marked to be inlined always, its miss path a cold function of its own, then the
same three-sided measurement. Not done here.

### 9.10 The lookup's hit inlined always, its miss a cold function (ROADMAP 15.2.56, measured 2026-12-07, after #171)

**The change** (`8e2c9954`, tests `afd3eba0`; the commits after it change comments and tests only). §9.9 ended on
what the profile pointed to: stop leaving the lookup's inlining to the compiler. `BlockCache::get_item` is now two
functions. The hit is `get_item` itself, marked `#[inline(always)]`, and `BlockCache::get`, the wrapper every block
read goes through, with it: the lookup's counter, the test of the capacity, the lock, the call of `State::touch`,
the count of a hit, the cached item's return. The miss is `BlockCache::miss`, `#[cold]` and `#[inline(never)]`: the
count of a miss, the decode, the second look under the lock, the insert. Nothing a caller can see changes: the same
results, the same counts of lookups, hits and misses, the same number of lock takes, the same order of use and of
eviction. The two paths were compared case by case before anything was measured, and again by the review of this
PR (a cache of capacity 0, a hit, a hit of another type, a decode that fails, an item larger than the capacity, two
readers racing on one block, an insert that evicts): no difference found.

**Tests.** The engine suite passes (1 803 tests, none failed, 2 ignored, at `a3f5319e`; `--features test-hooks`;
`phase2/final-afd3eba/engine-suite.txt`), the gate tests of #169 and #171 among them, unchanged. Mutation
(`phase2/mut/`, sixteen mutants of the hit and of the miss, all killed in the end):

- Run 7 on the tree of `8e2c9954` (but for comments reworded before that commit was amended), nine mutants: seven
  killed; two survived, the miss not looking again under the lock and the
  reader that lost a race returning its own copy (no test compared which copy came back).
- Run 8 at `afd3eba0`, which makes `two_readers_missing_one_block_keep_one_copy` compare the two copies and
  `a_replaced_entry_gives_its_bytes_back` check the counts, and adds `a_block_costs_its_capacity`: the two
  survivors killed, and two more (a block costing its length; every entry a lookup finds counted as a hit before
  its type is checked, which older tests kill as well).
- Run 9 at `a3f5319e`, after the review, which adds `a_read_locks_once_to_look_up_and_once_more_to_keep`, makes the
  capacity-0 test's control exact (2, 2 and 1 lock takes for a kept block, a kept item and a decode that fails),
  and asserts that the racing readers count no hit and that a failed decode with a capacity is one miss: five more
  mutants, all killed (`results-run9.txt`). Three need an assertion this commit adds: a hit counted when the miss
  finds the other reader's copy, the hit taking the lock twice, every miss of a keeping cache taking the lock once
  more. Two are killed by older tests as well: an entry of another type counted as a hit, a failed decode not
  counted as a miss. So no mutant of the sixteen needs `afd3eba0`'s assertion on the counts of a miss of another
  type, nor run 9's on a miss too large to keep: they pin what the split must not change, and nothing tried
  broke only them.


**Which functions are symbols of their own** (`phase2/final-afd3eba/symbols-nm.txt`: `nm` on each side's four
binaries, the adapter and the driver, as built and with every function aligned; the four of a side agree on every
line):

| Symbol | old `196c6b1` | main `7c24d48` | head `afd3eba` |
|---|--:|--:|--:|
| `BlockCache::get_item` | none (inlined) | 2 | **none** |
| `BlockCache::miss` | | | 2 |
| `HashMap<Key, usize>::get` | none (inlined into `State::touch`) | 1 | **1** |
| `RawTable<(Key, usize)>::find` | 1 | none | none |
| `State::touch` | 1 | 1 | 1 |
| `Stream::block` | 1 | 1 | 1 |

In the adapter's records (`prof/lookup-symbols-in-records.tsv`, percent of a record's samples, three records a
side, as built): old `State::touch` 2.05 to 2.59, `Stream::block` 0.83 to 1.13, `RawTable::find` 0.42 to 0.45; main
`touch` 1.61 to 2.19, `get_item` 0.81 to 1.19, `HashMap::get` 0.56 to 0.85, `Stream::block` 0.04 to 0.07; head
`touch` 2.13 to 2.40, `Stream::block` 0.94 to 1.05, `HashMap::get` 0.63 to 0.69, `BlockCache::miss` 0.01 in one
record.

**The check set for this change holds by half.** It was: neither `get_item` nor the hash map's `get` shows as a
symbol of its own in the adapter's records, in the adapter and the driver, as built and aligned. `get_item` is a
symbol in none of the head's four binaries. The hash map's `get` still is, in all four, and holds 0.5 to 0.7 % of
the adapter's samples (six records, as built and aligned): the hit calls `State::touch`, and inside `touch` the
compiler keeps `get` out of line at the head as at main, where the code before #169 had `get` inlined into `touch`
and the table's `find` out of line. Nothing in the code makes `touch` a function of its own either; it is what the
compiler chose in these builds. The standard library's `HashMap::get` cannot be marked. Two variants that go
further were built and measured as context, below: `State::touch` inlined always too (vB), and the map's `get`
given one caller so that the compiler inlines it into `touch` (vC).

**Five timed sessions**, each under a sleep inhibitor; data under `phase2/final-afd3eba/`. Three sides, each
binary checked by SHA-256 before it is run: **old**, `196c6b1`, the code before #169 (its as-built binaries are
§9.9's, not rebuilt); **main**, `7c24d48` (#169, #170, #171); **head**, `afd3eba`.

1. 18:02 to 19:24 (`scripts/build-final58.sh` and `build-final58b.sh`, then `scripts/final58.sh` and `prof58.sh`
   in one inhibited command): the harness, the driver, criterion, the adapter's profile.
2. 22:15 to 22:27 (`scripts/x58a.sh`): variant B, and a second set of the head's aligned driver rounds.
3. 22:27 to 22:54 (`scripts/x58b.sh`): criterion's `search_suite` again.
4. 23:12 to 23:19 (`scripts/x58c.sh`), after the review: the driver's warm pass over every row, and criterion's
   record reads through a cache of capacity 0.
5. 23:34 to 23:36 (`scripts/x58d.sh`): the adapters of old, the head and variant B built the same way.

Between the first and the second the machine was suspended, 19:30 to 22:14 (`suspend-journal.txt`), during a build
that was not under an inhibitor; nothing was being timed.

**The comparison harness**: six runs, old, main, head, twice, in that order. **All six are eligible**, each at its
first try, no suspend. Main's first run discarded two repetition sets (18:12 and 18:13) and the head's first run one
(18:27), each for the CPU sensor above its 90 °C limit; the other four discarded none (`final58.out`, the reports'
"Discarded repetition sets"). Two runs hold one measured repetition on a larger index, 119 923 168 bytes against
84 250 720 (old's first run, repetition 3; main's second, repetition 1): every warm row of that repetition reads
slower at its median (warm `sorted` 0.218 and 0.221) and is the upper end of its p50 range. Without it the p50
below move by at most 2.8 % (main's second warm `sorted` 0.180 → 0.1775, which makes main +4.5 % over old at the
mean of two instead of +5.3 %) and a few p99 by 4 to 5 %.

| p50 / p99 ms | old `…T2102…`, `…T2131…` | main `…T2111…`, `…T2138…` | head `…T2122…`, `…T2146…` |
|---|--:|--:|--:|
| **warm `sorted`** | **0.170 / 0.637, 0.171 / 0.629** | **0.179 / 0.669, 0.180 / 0.683** | **0.167 / 0.586, 0.169 / 0.603** |
| warm `term` | 0.069 / 0.116, 0.068 / 0.118 | 0.067 / 0.121, 0.068 / 0.118 | 0.067 / 0.118, 0.069 / 0.124 |
| warm `and` | 0.086 / 0.357, 0.084 / 0.358 | 0.082 / 0.341, 0.080 / 0.323 | 0.080 / 0.333, 0.082 / 0.322 |
| warm `phrase` | 0.123 / 1.267, 0.123 / 1.185 | 0.121 / 1.317, 0.122 / 1.216 | 0.122 / 1.302, 0.123 / 1.409 |
| warm `filtered` | 0.211 / 0.501, 0.209 / 0.492 | 0.213 / 0.506, 0.213 / 0.499 | 0.210 / 0.504, 0.210 / 0.504 |
| warm `facet` | 0.256 / 0.968, 0.252 / 1.035 | 0.253 / 1.001, 0.255 / 0.970 | 0.252 / 1.065, 0.252 / 1.069 |
| warm `typo/exact` | 0.016 / 0.064, 0.016 / 0.060 | 0.016 / 0.066, 0.016 / 0.060 | 0.016 / 0.060, 0.016 / 0.063 |
| warm `typo/relaxed` | 0.105 / 0.233, 0.105 / 0.233 | 0.106 / 0.218, 0.107 / 0.219 | 0.106 / 0.221, 0.106 / 0.222 |
| warm `overconstrained/exact` | 0.052 / 0.159, 0.051 / 0.163 | 0.050 / 0.152, 0.050 / 0.151 | 0.050 / 0.154, 0.050 / 0.155 |
| warm `overconstrained/relaxed` | 0.214 / 0.615, 0.210 / 0.601 | 0.210 / 0.595, 0.211 / 0.609 | 0.206 / 0.597, 0.210 / 0.598 |
| cold open, ms | 27.83, 27.21 | 20.83, 21.80 | 20.60, 20.86 |
| first query after it, ms | 31.76, 31.97 | 24.67, 25.61 | 25.23, 24.93 |
| cold `term` | 0.941 / 6.083, 0.929 / 5.995 | 0.593 / 2.253, 0.632 / 2.485 | 0.597 / 2.267, 0.604 / 2.265 |
| cold `and` | 0.200 / 1.663, 0.201 / 1.693 | 0.272 / 1.303, 0.276 / 1.338 | 0.279 / 1.317, 0.280 / 1.364 |
| cold `phrase` | 0.371 / 2.097, 0.374 / 2.181 | 0.337 / 1.770, 0.344 / 1.923 | 0.348 / 1.864, 0.349 / 1.829 |
| cold `filtered` | 0.215 / 0.509, 0.228 / 0.540 | 0.218 / 0.617, 0.222 / 0.593 | 0.220 / 0.555, 0.223 / 0.547 |
| cold `sorted` | 0.175 / 0.760, 0.182 / 0.757 | 0.185 / 0.762, 0.190 / 0.774 | 0.176 / 0.737, 0.178 / 0.751 |
| cold `facet` | 0.256 / 0.917, 0.260 / 1.035 | 0.262 / 1.104, 0.263 / 1.107 | 0.260 / 1.119, 0.257 / 1.107 |
| cold `overconstrained/exact` | 0.063 / 0.236, 0.061 / 0.234 | 0.061 / 0.312, 0.063 / 0.330 | 0.063 / 0.306, 0.061 / 0.322 |

(Run ids: `2026-12-07T<hhmm>-200k-<commit>`, the minute in UTC; `report-{old,main,head}-{1,2}.md`.)

- **Warm `sorted` in the harness is level with the code before #169**: 0.167 and 0.169 ms at the head against 0.170
  and 0.171, where main reads 0.179 and 0.180 (+5 %). Its p99 reads 0.586 and 0.603 against 0.637 and 0.629.
- **The other warm medians** are level across the three sides (`and` and `overconstrained/exact` read lower at
  main and at the head; the largest plus at the head is `typo/relaxed`, 0.106 against 0.105).
- **Two warm p99 read higher at the head in both runs, and ten repetitions a side do not settle them.** `facet`:
  1.065 and 1.069 against 0.968 and 1.035 (main 1.001 and 0.970); the head's two medians are above the medians of
  old's four runs of the day (0.961 and 0.971 in §9.9's session), and the head's second run is above the whole
  range of old's second (0.940 to 1.066). `phrase`: 1.302 and 1.409 against 1.267 and 1.185 (main 1.317 and 1.216);
  the row reads in two levels on every side (in §9.9's session 1.19 to 1.38 across the three), and 1.409 is the
  highest of the two sessions' twelve medians. Warm `term` and `filtered` p99 read a little higher in both runs too
  (0.118 and 0.124 against 0.116 and 0.118; 0.504 and 0.504 against 0.501 and 0.492), inside old's ranges. The
  medians of the four rows are level. Not explained; a row of this kind is what the
  leaf's "no other warm row slower" is for, and at the median it holds.
- **The cold rows** keep what #169 measured: cold open 20.6 and 20.9 ms against 27.8 and 27.2, the first query
  25.2 and 24.9 against 31.8 and 32.0, cold `term` 0.597 / 2.267 and 0.604 / 2.265 against 0.941 / 6.083 and 0.929 /
  5.995. The cold `sorted` row is back with the warm one (0.176 and 0.178 against 0.175 and 0.182; main 0.185 and
  0.190). What #169 costs cold is there at main and at the head, as in §9.9's reports: the cold `and` median and
  the p99 of cold `overconstrained/exact` (ROADMAP 15.2.57), the p99 of cold `facet` (1.10 to 1.12 against 0.92 and
  1.04; in §9.9's session 1.09 to 1.11 against 0.93 and 0.96) and of cold `filtered` (main 0.617 and 0.593, the
  head 0.555 and 0.547, against 0.509 and 0.540; in §9.9's session 0.55 to 0.60 against 0.51).

**The driver** (old against head): cold open 31.99 → 25.65 ms read-write and 45.25 → 24.28 read-only; first query
34.98 → 27.55 and 35.97 → 28.72 (`t59p`, 15 cold iterations); cold `term` 1.054 / 7.105 → 0.728 / 2.653 read-write
and 0.158 / 7.471 → 0.700 / 2.788 read-only, `and` 0.203 / 1.899 → 0.347 / 1.587 and 0.132 / 0.394 → 0.234 / 1.714,
`phrase` 0.422 / 2.695 → 0.403 / 1.816 and 0.179 / 2.679 → 0.357 / 2.043; the read-only cold pass's three rows
259.0 → 333.3 ms, +28.7 % (`t59q`; its page-cache-warm pass with an empty block cache reads `term` at 36.78 →
38.96 ms read-write and 34.70 → 37.30 read-only, the cost §9.2 measured). All of it is what §9.9 read at `6eafc17`.
Warm `sorted`, 20 rounds a set:

| `sorted` warm p50, median of the rounds' differences (rounds with the second side slower) | read-write | read-only |
|---|--:|--:|
| old → head as built (`t59s`, 18:56) | 0.1775 → 0.1724, **−2.9 %** (0) | 0.1771 → 0.1727, **−2.5 %** (3) |
| old → head, every function aligned (`t59t`, 18:58) | 0.1701 → 0.1696, **+0.54 %** (11) | 0.1695 → 0.1704, **+0.47 %** (14) |
| the same, a second set (`t59y`, 22:21) | 0.1635 → 0.1634, **−0.12 %** (9) | 0.1647 → 0.1642, **−0.20 %** (9) |
| the two aligned sets together, 40 rounds | **0.00 %** (20) | **+0.16 %** (23) |
| main → head as built (`t59u`, 19:00) | 0.1748 → 0.1722, −1.3 % (1) | 0.1753 → 0.1717, −1.7 % (2) |
| main → head, every function aligned (`t59v`, 19:02) | 0.1896 → 0.1705, −10.3 % (0) | 0.1902 → 0.1706, −10.1 % (0) |

- **As built the head is faster than old**, by 2.5 to 2.9 % in this set; the same comparison through main (`t59u`
  and §9.9's `t58s`, whose head driver has the bytes of this main's) reads 1.1 to 1.9 %, and through vB (`t59w`,
  `t59z` below) 2.1 to 2.6 %. The driver reads main 1.3 to 1.7 % slower than the head where the harness reads 7 %.
- **Aligned, the leaf's own protocol (20 rounds a mode, within 0.5 %) reads over the line in one mode**: +0.54 %
  read-write, +0.47 % read-only, with the rounds' differences between −5.5 and +2.8 %. Twenty rounds do not resolve
  half a percent, so a second set was taken, **after the first was seen**, three hours later in the second session:
  −0.12 and −0.20 %, and the forty rounds together 0.00 and +0.16 %. Both sides read 2.8 to 3.9 % lower in the
  second set; a binary's set median moves between sets by amounts of that order (old's aligned driver read 0.1676
  and 0.1679 in `t59x`, three minutes before `t59y`'s 0.1635 and 0.1647).
- Main's aligned driver is the slow one of §9.9 (`6eafc17` has main's code): the head's is 10 % faster.

**The driver's warm pass over every row** (`t59r`, §9.2's protocol, 7 warm runs of five passes a side;
`t59r-warm.tsv`; the fourth session). Warm p50, old → head, read-write then read-only: `term` 0.0715 → 0.0705 and
0.0732 → 0.0723, `and` 0.0853 → 0.0849 and 0.0875 → 0.0843, `phrase` 0.1254 → 0.1236 and 0.1274 → 0.1238, `filtered`
0.2153 → 0.2088 and 0.2172 → 0.2167, `sorted` 0.1788 → 0.1698 (−5.0 %) and 0.1781 → 0.1742 (−2.2 %), `facet` 0.2558 →
0.2526 and 0.2532 → 0.2543, `typo/exact` 0.0197 → 0.0196 and 0.0197 → 0.0193, `typo/relaxed` 0.1109 → 0.1084 and
0.1097 → 0.1109, `overconstrained/exact` 0.0534 → 0.0531 and 0.0542 → 0.0521, `overconstrained/relaxed` 0.2134 →
0.2116 and 0.2155 → 0.2166. Of the twenty medians three read higher at the head, all read-only: `typo/relaxed` 1.1 %
(2.3 % lower read-write), `overconstrained/relaxed` 0.5 %, `facet` 0.4 %. The two p99 that read higher in the harness
are lower here read-write and higher read-only: `facet` 0.975 → 0.949 and 0.962 → 0.988, `phrase` 1.246 → 1.144 and
1.145 → 1.191. One run of seven files a side.


**`read_only/reopen_13_segments`** (criterion, medians, µs): as built, old, main, head, twice: 750.1, 775.7, 766.0,
741.2, 771.5, 746.7 (main +3.7 %, head +1.4 % over old at the mean of two; the head's two runs are 2.6 % apart);
aligned, old, head, head, old: 742.4, 765.7, 758.0, 752.2 (+2.0 %, both of the head's runs above both of old's;
`reopen-table.txt`). The open's hint calls, ROADMAP 15.2.55; this change does not touch the open.

**Criterion's `search_suite`** (the leaf's [T]; `scripts/final58.sh`, then `scripts/x58b.sh`; `search-table.txt`,
`search-table-all.txt`, `search-table-means.txt`). The first session's two runs a side did not settle the rows:
one binary's two medians of a row differ by 21 % on `and` (the head as built, 136.3 and 164.6 µs) and by up to 29 %
on `or`. Four more runs a side were taken as built and four with every function aligned, old, head, head, old,
twice: six runs a side in each build. One method for every difference here: a side's figure is the mean of its
runs, a run being criterion's median estimate, and a difference is the head's mean over old's
(`scripts/searchmean58.sh` reads the same runs again, to three decimals; `search-table-all.txt` has each side's
median of them).

| mean of the six runs' medians, µs (their range) | old, as built | head, as built | old, aligned | head, aligned |
|---|--:|--:|--:|--:|
| `term` | 44.7 (43.8–46.2) | 44.9 (43.5–46.1) | 44.9 (43.8–46.3) | 45.2 (44.6–46.2) |
| `and` | 147.2 (135.0–163.5) | 139.7 (133.9–164.6) | 143.9 (134.6–176.9) | **160.3 (143.0–185.6)** |
| `or` | 319.7 (284.2–351.4) | 305.2 (277.9–335.8) | 354.3 (291.7–389.9) | 352.9 (294.9–381.0) |
| `phrase` | 188.6 (185.5–192.7) | 189.7 (184.5–196.8) | 197.0 (192.0–210.4) | 190.7 (187.1–201.9) |
| `filtered` | 157.5 (146.3–170.0) | 150.1 (145.0–158.3) | 150.8 (143.6–156.2) | 154.9 (144.3–183.0) |
| `sorted` | 146.1 (140.9–156.8) | 141.2 (135.7–151.4) | 143.0 (136.2–153.8) | **158.2 (149.6–187.2)** |
| `facets` | 174.0 (163.1–206.2) | 166.4 (161.8–175.2) | 170.5 (164.5–186.2) | 177.4 (167.5–206.5) |
| `explain` | 130.2 (127.1–135.0) | 128.2 (124.6–131.4) | 129.8 (127.5–131.5) | 127.7 (126.2–130.8) |
| `explain_filtered` | 174.2 (168.4–182.4) | 173.5 (170.7–178.3) | 180.0 (173.6–196.6) | 173.4 (163.7–180.8) |

- **As built, no row is resolved slower at the head**: the two sides' runs overlap on all nine rows. Seven means
  read under old's (`sorted` −3.4 %, `filtered` −4.7 %, `explain_filtered` −0.4 %) and two over it (`term` and
  `phrase`, +0.6 % each); each of the nine differences is smaller than either side's range. Over the first
  session's two runs a side alone the same method reads five rows higher at the head (`and` +4.9 %, `filtered`
  +2.7 %, `phrase` +2.5 %, `sorted` +1.4 %, `facets` +0.1 %), `filtered` and `phrase` with both of the head's runs
  above both of old's; over the six runs those two read −4.7 % and +0.6 %. Main's two as-built runs read `phrase`
  at 199.4 and 204.0, above all twelve runs of old and of the head, and `sorted` at 151.1 and 150.0, above ten of
  the twelve.
- **With every function aligned, two rows are slower at the head**: `and` +11.4 % and `sorted` +10.6 % at the mean
  of the six runs a side (143.9 → 160.3 and 143.0 → 158.2 µs), and the head's lowest run of each (143.0, 149.6) is
  above five of old's six. Over the first session's two runs a side alone, which are the four that `final58.out`
  and `search-table.txt` hold, the same method reads `and` +15.4 % and `sorted` +3.3 % (and `explain_filtered`
  +3.1 %, both of the head's runs above both of old's; −3.7 % over the six). `facets` reads +4.0 %, and
  in the last four runs a side each of the head's is above each of old's; `filtered` reads +2.7 %, which is the
  head's fifth run (183.0; its other five are between 144.3 and 156.0, old's six between 143.6 and 156.2); `term`
  reads +0.8 %. The other four are lower. A mean carries a high run whole, on either side: the head's fifth aligned
  run is the upper end of four rows' ranges (`and` 185.6, `sorted` 187.2, `facets` 206.5, `filtered` 183.0), and
  old's sixth is that of `and` (176.9, its other five between 134.6 and 142.2). Criterion's aligned bench agrees
  with the aligned adapter below.

**Record reads through a cache of capacity 0** (criterion's `segment_record_reads`, old, head, head, old, old,
head, as built; `scripts/build-final58c.sh`, `x58c.sh`, `segment-table.txt`; the fourth session). With a capacity
of 0 every read takes the miss, which is now a cold function. Each side's three medians, µs per 1 000 reads:

| | old | head |
|---|--:|--:|
| `id_of`, capacity 0 | 8 983, 9 074, 9 033 | 8 703, 8 554, 8 493 |
| `id_of`, a cache of one block | 6 410, 6 411, 6 223 | 5 999, 6 075, 6 073 |
| `id_of`, everything cached | 176.0, 171.9, 171.9 | 174.0, 175.1, 174.5 |
| `document`, capacity 0 | 72 959, 73 080, 71 415 | 71 491, 72 966, 73 344 |
| `document`, a cache of one block | 53 293, 52 426, 53 116 | 53 011, 53 071, 53 368 |
| `document`, everything cached | 384.0, 382.9, 393.9 | 387.2, 397.0, 398.8 |

The miss as a cold function costs the reads that take it nothing: `id_of` reads 5 % lower at the head with a
capacity of 0 and with one block (each run under each of old's), `document` level. The two rows that only hit read
1.5 and 3.4 % higher at the median of three, the runs overlapping; it is old against the head, so #169 and #171
are in that difference too. Not repeated.


**The adapter's profile** (`scripts/prof58.sh`, 19:23 to 19:24; `phase2/final-afd3eba/prof/`): §9.9's protocol,
`adapter-persia profile --kinds sorted --passes 20` on one index, three rounds alternating, under `perf stat` and
under `perf record -e cycles:u -F 20000`; then the same on the three adapters built with every function aligned.
The latencies it prints are context, never a measured row.

| mean of three | old | main | head | old, aligned | main, aligned | head, aligned |
|---|--:|--:|--:|--:|--:|--:|
| `sorted` p50 under `perf stat`, ms (the three runs) | 0.183, 0.174, 0.174 | 0.183, 0.184, 0.182 | 0.172, 0.173, 0.171 | 0.177, 0.176, 0.172 | 0.184, 0.183, 0.188 | 0.188, 0.188, 0.186 |
| instructions, 10⁹ | 13.128 | 13.111 | 13.114 | 13.135 | 13.108 | 13.117 |
| cycles, 10⁹ | 5.332 | 5.567 (+4.4 %) | 5.250 (−1.6 %) | 5.254 | 5.747 (+9.4 %) | **5.995 (+14.1 %)** |
| branch misses, 10⁶ | 12.29 | 11.70 | 11.93 | 12.00 | 12.79 | 12.47 |

By symbol (`symbols.tsv` and `symbols-aligned.tsv`: head minus old, then old, main, head, in 10⁶ cycles, the mean of
three records a side, the symbols whole):

| Symbol | old | main | head | old, aligned | main, aligned | head, aligned |
|---|--:|--:|--:|--:|--:|--:|
| `top_sorted` | 942.7 | 1 153.4 | 925.4 | 919.7 | 1 064.3 | **1 172.2** |
| `Postings::advance` | 431.2 | 431.2 | 409.0 | 430.1 | 500.6 | **662.9** |
| `postings::advance_to` | 184.3 | 161.9 | 169.5 | 187.4 | 218.4 | 259.8 |
| `ForBuf::get_slow` | 104.2 | 135.3 | 110.5 | 105.1 | 101.3 | 153.2 |
| `BlockCache::get_item` | 0 (inlined) | 57.4 | 0 (inlined) | 0 | 61.9 | 0 |
| `HashMap<Key, usize>::get` | 0 (inlined) | 40.4 | 35.8 | 0 | 35.9 | 34.9 |
| `RawTable::find` | 24.0 | 0 | 0 | 23.8 | 0 | 0 |
| `State::touch` | 126.3 | 112.7 | 123.9 | 123.5 | 132.5 | 98.7 |
| `Stream::block` (holds the hit where it is inlined) | 56.1 | 3.3 | 53.5 | 52.8 | 3.6 | 43.5 |
| all symbols | 5 417 | 5 689 | 5 364 | 5 394 | 5 650 | 6 176 |

- **As built, the split does what §9.9 expected.** The adapter at the head is level with old on the same
  instructions (1.6 % fewer cycles in the mean of three, the runs overlapping: 5.150 to 5.330 against 5.262 to
  5.392; main's three are all above both), `Stream::block` holds the hit again (56 → 3 → 54), and `top_sorted` is
  back at old's cost (943 → 1 153 → 925). The lookup's own functions (`Stream::block`, and `find` or `get_item` and
  `get`, as §9.9 counted them) read 80 → 101 → 89, and 206 → 214 → 213 with `touch`: what #169 cost was mostly in
  the loops that make the lookup, not in it.
- **With every function aligned, the adapter says the opposite.** The head's hit is inlined there just the same (no
  `get_item`, `Stream::block` 43.5), and on the same instructions `top_sorted` and `Postings::advance` take 27 and
  54 % more cycles than old's aligned build, more than main's aligned build takes (16 and 16 %): 14 % more cycles in
  all, every run of the head above every run of old (its printed p50 reads 7 % higher), where the aligned driver of
  the same commit is level (above). So whether `get_item` is inlined is not what decides what these loops cost:
  where the code falls is. §9.9 saw the same at `6eafc17` on other builds (the driver as built level, the aligned
  driver 11 % slower, the adapter as built 5 % slower; no aligned adapter was built there). The aligned adapters
  are also built for the adapter's package alone, where the as-built ones are built with the workspace; the head
  built alone and not aligned is level with old (the fifth session, under the variants below), so the 14 % goes
  with the alignment.

**Two variants, context** (`scripts/exp58-B-touch-inlined.diff`, `exp58-C-get-inlined-into-touch.diff`, each on
top of the head; `scripts/build-vB58.sh`, `x58a.sh`, `x58d.sh`; neither was run in the harness or under criterion):

- **vB: `State::touch` inlined always too.** In its four binaries `touch` is no symbol; the map's `get` is still one
  (`symbols-nm-vB.txt`), called off the hit (by the miss or by `State::insert`): in the nine records of vB's two
  adapters in the second session and `prof58.sh`'s, `get` is at 0.00 % of the samples in two and absent from seven,
  and `Stream::block` holds the whole lookup, 3.1 to 4.3 % (`prof/lookup-symbols-in-records.tsv`, `-x58a.tsv`; the two
  drivers were not recorded). This is the variant that passes the check above where it was looked at.
  - **Its adapter as built, like for like.** The harness's as-built adapters are built with the whole compare
    workspace (`cargo build --workspace`); the aligned adapters and the variants were built for the adapter's package
    alone, which gives another binary of the same code (another SHA-256, 53.5 MB against 57.3 MB; presumably the
    dependencies' features, which cargo resolves for the packages it is asked to build). So `prof58.sh`'s last group
    and `x58a.sh`'s as-built group set vB against old and head binaries of the other kind, and are not used here. The
    fifth session (`scripts/x58d.sh`, `prof/perfstat-x58d.tsv`) profiles old, the head and vB all built alone
    (`scripts/build-p58.txt`; the head at `a3f5319e`, whose code is `afd3eba`'s but for a comment), with the harness's
    old and head in the same rounds: three rounds, then six more after the three were seen (the head built alone read
    2.4 % over old at the mean of the first three, and under old in each of the next six). Cycles under `perf stat`,
    10⁹, the median of nine (their range): built alone, old 5.289 (5.202–5.631), the head 5.230 (5.095–5.546), vB
    5.379 (5.168–5.498); built with the workspace, old 5.314 (5.104–5.932), the head 5.207 (5.152–5.502). The head is
    level with old in both kinds of build (−1.1 and −2.0 % at the median). vB reads 1.7 % over old and 2.8 % over the
    head, inside the runs' ranges, on 0.4 % fewer instructions than old.
  - **Its adapter aligned** (all three built alone): 5.353 against old's 5.199 (+3.0 %, the runs overlapping) and
    the head's 5.935 (+14.2 %). The records' totals of the same rounds put vB under old (−2.7 %), with `top_sorted`
    and `Postings::advance` at old's cost (928 and 380 against 893 and 415; the head 1 135 and 615).
  - **Its driver is slower than the head's.** The rounds, 20 a set: old → vB as built −1.2 % (4) and −1.4 % (6)
    (`t59w`), aligned **+1.5 % (17) and +1.6 % (16)** (`t59x`); head → vB as built +0.9 % (14) and +1.3 % (16)
    (`t59z`), aligned +1.6 % (16) and +1.4 % (15) (`t60a`).
  - So vB's aligned driver is outside the leaf's 0.5 %, where the head's is inside it over 40 rounds; and vB's
    aligned adapter is level, where the head's takes 14 % more cycles.
- **vC: `touch` never inlined, and the map's `get` inlined into it** (`State::insert` looks the key up with
  `get_mut`, so `get` has one caller). Measured on one build only, the adapter built alone, as built, three runs
  (`prof58.sh`'s last group): 5.531 against vB's 5.435 in the same rounds, built the same way, +1.8 % at the mean
  and +3.4 % at the median, the runs overlapping; the records' totals read 7.5 % over vB's, and its printed p50 is
  above vB's in every run. It was not taken further.


**The leaf's [T]** (ROADMAP 15.2.56):

| [T] | Measured | |
|---|---|---|
| the driver's `sorted`-alone rounds (20 rounds per mode) within 0.5 % of `196c6b1`, as built | −2.9 % and −2.5 % | met, the head faster |
| the same, every function aligned | +0.54 % and +0.47 % (the first set); −0.12 % and −0.20 % (a second set, taken after the first was seen); 0.00 % and +0.16 % (the 40 rounds) | **open**: one mode of the first set is over the line; met by the second set and by the two together |
| the harness's warm `sorted` p50 against the base's (0.169 to 0.172 ms), two eligible runs each side | 0.167 and 0.169 against 0.170 and 0.171 | met |
| criterion's `search_suite` rows under A/B, `filtered` and `explain_filtered` among them | as built, six runs a side: no row resolved slower; aligned, at the mean of six runs a side: `and` +11.4 %, `sorted` +10.6 % (and `facets` +4.0 %, `filtered` +2.7 %, `term` +0.8 %; the other four lower) | **open**: met as built, not aligned (the [T] names no build) |
| no other warm row slower | the harness's other warm medians level on the three sides, and the driver's (`t59r`: three of twenty 0.4 to 1.1 % higher); warm `facet` and `phrase` p99 higher in both of the harness's head runs, and in the driver read-only but not read-write | met at the median; two p99 not settled |

**Verdict.** Under eligible A/B the harness's warm `sorted` row is level with the code before #169: 0.167 and 0.169
ms against 0.170 and 0.171, where main reads 0.179 and 0.180. The driver as built, the adapter's cycles as built
(in both kinds of build) and criterion as built agree. **ROADMAP 15.2.56 and 15.2.49 are not ticked here.** For
15.2.56, two rows of its [T] are met only on a favourable reading and a third at the median only, and what the leaf
asks for ("make the row's time hold … and check the fix on more than one build") is not shown. 15.2.49 waits on
the same row (its "no warm row slower under A/B", for warm `sorted`): the harness and every as-built build meet
it, two aligned builds do not, so it goes with 15.2.56. The maintainer decided it on #172 (2026-12-08): both leaves
stay open, and the change stays the plain split, without vB's `State::touch` inlined. What stands against a tick:

- **The row's cost still follows where the code falls.** Seven builds of the head were measured against old's: the
  adapter built with the workspace, alone, and alone with every function aligned; the driver and criterion's
  `search` bench, each as built and aligned. Five are level with old or faster. Two are slower: the aligned
  adapter, 14 % more cycles on the same instructions (worse than main's aligned adapter, +9 %), and the aligned
  bench, `sorted` +10.6 % and `and` +11.4 % at the mean of six runs a side. So what #169 changed for `top_sorted`
  and `Postings::advance` is not only whether `get_item` is inlined: the split puts the builds that are measured
  as they ship on the fast side, and a later change to the engine can move them again. What the leaf names first
  is still to do: cycles by line of those two loops, at old and at the head, in the aligned adapter, where the
  head is slow.
- **The aligned driver's first 20-round set is over the line in one mode** (+0.54 %); the second set, taken
  because of it, and the forty rounds together are inside.
- **Two warm p99 are not settled**: `facet` and `phrase` read higher in both of the harness's head runs and move
  both ways in the driver. Criterion's `segment` bench, the one measurement of record reads that only hit, reads
  1.5 and 3.4 % higher at the head in three runs a side, the runs overlapping.
- **The check on the symbols holds by half.** `get_item` is gone from the four binaries; the hash map's `get` is
  still a function of its own under `State::touch`. vB takes it out of the hit and reads 1.5 to 1.6 % slow in the
  aligned driver (and 1.7 % over old in the adapter as built, not resolved); vC was measured on one build only.

### 9.11 Cycles by line in the aligned builds: the same code, placed elsewhere (ROADMAP 15.2.56, its first step; measured 2026-12-08, after #172)

**What this is.** The leaf's first step, and nothing else: find which loop of `top_sorted` and `Postings::advance`
moves, at old and at the head, in the builds with every function aligned, where §9.10 left the head's adapter 14 %
slower. No engine code changes here and nothing is ticked. Sides: **old**, `196c6b1`, the code before #169; **head**,
`4f00e71`, `main` after #172 (its engine code is `afd3eba`'s but for comments and tests: the aligned adapter and
the aligned driver built here have the `.text` section of §9.10's, byte for byte). Data: `phase2/lines-4f00e71/`.
One method for every figure: a side's figure is the mean of its runs (or of its records), a difference is the head
over old. Everything here is one machine (a Ryzen 5 3600, Zen 2), internal, and about user-space cycles of two
programs on one row; none of it is a claim about Persia's speed.

**The builds** (`scripts/build61.sh`; `SHA256SUMS`), each with every function the build compiles aligned to 64
bytes (`-C llvm-args=-align-all-functions=6`; the prebuilt standard library's own functions keep their alignment),
old and head of each:

| Kind | Binary | Built |
|---|---|---|
| `aa` | the comparison harness's adapter, for its package alone | as §9.10's aligned adapter (old's is §9.10's file) |
| `af` | the same | with frame pointers too (`-C force-frame-pointers=yes`) |
| `da` | the finding's driver (`first_pass`) | as §9.10's aligned driver (old's is §9.10's file); no line tables |
| `df` | the same | with frame pointers and line tables |

So each side has two aligned builds of each program, and `af` and `df` are the frame-pointer builds the leaf asks
for. The adapter runs `profile --kinds sorted --passes 20 --warmup-passes 1` (4 000 warm `sorted` queries, as
§9.9's profile), the driver `--passes 9 --kinds sorted` read-write (1 600 warm queries, the row of §9.2). Three
timed sessions and two short ones, each one command under a sleep inhibitor, every binary built first and checked
by SHA-256, the index checked before and after the counters and the records (the leaf's protocol at the end of
the first session checks neither; the next session's check covers it), no suspend: 18:22:03 to 18:41:20
(`scripts/sess61a.sh`), 18:51:35 to 18:56:13 (`scripts/sess61b.sh`) and, after the reviews of the text, 19:26:57
to 19:33:09 (`scripts/sess61c.sh`), 19:53:53 to 19:55:08 (`scripts/sess61d.sh`) and 21:15:36 to 21:22:01
(`scripts/sess61e.sh`). The profiling state read `performance`, 1, 1 in each of the day's 76 reads.

**1. The two functions are the same code on both sides, in every build** (`tables/same-<kind>.tsv`,
`scripts/same61.pl`: the instructions of a symbol at old and at the head, jumps written by offset, calls by symbol,
`%rip`-relative operands without their displacement):

| | `top_sorted` (over a segment view) | `Postings::advance` |
|---|--:|--:|
| instructions, `aa` and `da` (and the adapter as built) | 2 450, 12 163 bytes | 248, 1 063 bytes |
| instructions, `af` and `df` | 2 457, 11 602 bytes | 249, 1 102 bytes |
| lines of that comparison that differ between old and head, in each of the five builds | 0 | 0 |
| address in `aa`, old → head | `30c880` → `26a080` | `3d2480` → `2d94c0` |
| address in `df`, old → head | `202840` → `2362c0` | `298940` → `3719c0` |

Before the comparison drops what the linker places (which slot of the global offset table an indirect call reads,
where an anonymous constant lies), 20 and 2 operands differ, nothing else. Between old and the head the two functions
the leaf names did not change: they are the same 2 450 and 248 instructions at both, and what differs between the
two sides is where they start. The commits in between did change one of them as compiled: at `main` before #172
(`7c24d48`, #169 to #171) `top_sorted` is other code, 2 192 instructions (`tables/same-main.tsv`), and #172 gave
back old's.

Of the 56 symbols that hold 10 × 10⁶ cycles or more on a side in `aa`'s records, 39 are the same code on both
sides, 8 are not in the binary (the C library, samples outside a symbol), 2 are names two symbols share, and 7 are
where the sides differ: `Stream::block` (478 instructions at old, 223 at the head: the miss is `BlockCache::miss`
now), `State::touch` (107 and 79: old has the map's `get` inlined and the table's `find` a function of its own, the
head has `get` a function of its own), `CollectionViews::collect` and its closure (old calls `db::search::merge`,
the head has it inlined; once per view of a query, not per document). **Where the block lookup sits**: in neither
of the two functions. The hit is inlined into `Stream::block`, a function of its own on both sides, which calls
`State::touch`; its callers in the call-graph records are `Stream::read_into`, `Cursor::load`,
`Stream::block_held` and `NormsCursor::get_slow` (`tables/callers-af.tsv`), under the columns', the postings' and
the record arrays' readers. Its own cost (`tables/symbols-<kind>.tsv`, 10⁶ cycles, old → head, `Stream::block` +
`State::touch` + the map's `get` or the table's `find`) moves by 0 to 1 % in three kinds and by +2.6 % in `df`,
where the side's total goes down (three records a side, their spread not kept): `aa` 205.8 → 207.8 (49.2 + 130.3
+ 26.3 → 48.2 + 127.1 + 32.5), `af` 213.9 → 214.8, `da` 91.8 → 91.8, `df` 90.8 → 93.2.

**2. The counters, ten rounds a kind** (`scripts/stat61.sh`, run `s61a`; old, head, head, old in each round, so 20
runs a side; `stat-kinds.tsv`, `stat-events.tsv`, `stat-rounds.tsv`). User-space counts under `perf stat`, at most
five events a run so that none is multiplexed. The cycles, instructions and branch misses below are of the runs of
group m (the method of §9.9 and §9.10), the µops of the runs of group f:

| Kind | cycles, 10⁹: old → head | head over old | rounds with the head above old | instructions | branch misses | µops from the decoder, 10⁹: old → head | the decoder's share of the µops: old → head |
|---|--:|--:|--:|--:|--:|--:|--:|
| `aa` | 5.397 → 6.056 | **+12.20 %** | 10 of 10 | −0.14 % | +0.62 % | 3.401 → 8.653 | 26.8 % → 67.9 % |
| `af` | 5.770 → 5.875 | +1.81 % | 8 of 10 | −0.15 % | −1.74 % | 5.900 → 6.545 | 44.6 % → 49.5 % |
| `da` | 2.491 → 2.466 | −0.99 % | 4 of 10 | −0.07 % | +0.47 % | 1.625 → 1.598 | 28.0 % → 27.5 % |
| `df` | 2.824 → 2.564 | **−9.21 %** | 0 of 10 | −0.05 % | −0.51 % | 2.976 → 1.829 | 48.8 % → 30.2 % |

(The same binaries' cycles in the runs of the three other groups, s, f and b: `aa` +13.69, +11.50, +11.82 %; `af`
+1.82, +1.40, +1.93 %; `da` +0.45, +1.18, +0.06 %; `df` −7.70, −7.64, −8.58 %. For `df` group m's is the largest
of the four.)

- **§9.10's 14 % is there again** on the same code bytes: +12.20 % over 20 runs a side, the head above old in each
  of the ten rounds.
- **With frame pointers the same two commits read the other way in the driver**: the head takes 9.21 % fewer
  cycles than old (old 10.15 % more than the head), in each of the ten rounds; that pair was read in the first
  session only (the counters, the records and `t61u`). In the adapter with frame pointers
  the head is 1.81 % above; in the driver without them, 0.99 % below. Frame pointers change the instructions and
  the driver is another program, so the four kinds are four pairs of builds, not one build moved four times; what
  they share is the two commits.
- **What moves with the cycles is which path supplies the µops.** The instructions are the same within 0.15 % and
  the branch misses within 1.8 %. In `aa` the decoder dispatches 2.5 times the µops at the head (8.653 against
  3.401 × 10⁹) and the op cache less than half (4.098 against 9.266); in `df` it is old whose decoder dispatches
  more (2.976 against 1.829). Of the ten other counters taken, none moves in `aa` by more than 3.5 % but the
  indirect mispredicts, a count under 10⁶:
  store-to-load forwards +0.29 %, loads blocked behind a store +0.24 %, pipeline resyncs +0.05 %, misaligned loads
  +0.66 %, L1 data misses −2.80 %, the first-level target buffer's overrides of a prediction −0.95 %, the
  second-level's +3.35 %, the decoder's redirects −0.02 %, indirect mispredicts −7.01 % (0.84 → 0.78 × 10⁶; runs of
  0.68 to 1.11 at old, 0.61 to 1.08 at the head); the cycles in which the instruction cache's pipe is stalled read
  +3.47 % (2.445 → 2.530 × 10⁹), which item 4 below comes back to. In `df` the
  decoder's share is not the only counter that goes with the cycles: the second-level target buffer's overrides
  read 86.1 → 62.4 × 10⁶ (−27.48 %, every run of old above every run of the head) and the decoder's redirects
  −31.39 % (three of old's 20 runs read 10.3 to 10.6 × 10⁶ against 2.7 to 3.6 for the rest; without them −6.6 %).
- **The leaf's own protocol on the two pairs of aligned drivers** (`scripts/sorted49.sh`, 20 rounds a mode;
  `sorted-means.tsv`, `sorted-table.tsv`). `da` (`t61t`): the mean of a side's 40 runs' p50 reads 0.1706 → 0.1726
  ms read-write (+1.22 %) and 0.1708 → 0.1733 read-only (+1.47 %), the head slower in 17 rounds of 20 in each mode
  (the leaf's figure, the median of the rounds' differences: +1.24 % and +1.19 %). `df` (`t61u`): 0.1894 → 0.1760
  (−7.09 %) and 0.1893 → 0.1760 (−7.04 %), the head slower in no round (−7.20 % and −6.85 %). The `da` pair has the
  code bytes of §9.10's pair (old's file is the same; the head's is another file with the same `.text`), which by
  the leaf's figure read +0.54 % and +0.47 % in `t59t` and −0.12 % and −0.20 % in `t59y`. Three sets of 20 rounds
  on the same code at the same addresses read, by the leaf's figure, between −0.20 % and +1.24 % (by the means of
  the runs −0.32 to +1.47 %), and within a set the sign can be
  resolved (17 rounds of 20 here; 9 of 20 in `t59y`, 11 and 14 in `t59t`): something that is neither the code nor
  where it is linked moves this row by up to 1.4 points between sets (1.8 by the means), and a set does not
  resolve the leaf's 0.5 %. It is not explained here; the one set that resolves its sign is also the one on the
  other file. Under `perf stat` the same pair's cycles read −0.99 % in group m's runs.

**3. Where the cycles go** (`scripts/rec61.sh`, `scripts/post61.sh`: three records a side and kind of `cycles:u` at
20 kHz, three of the µops the decoder dispatched, one sample every 200 003; `tables/`; 10⁶, the mean of three
records). A sample falls on the instruction the pipeline waits at, not on the one that is slow, so what follows
says where the wait shows. The records are not counterbalanced: in each of the three rounds old's record was taken
before head's (`rec61.sh`), and the profiling state was read before and after each `rec61.sh` run, not around each
record. A drift within a round is therefore charged to the head in every per-symbol, per-loop and per-line figure
below; the counters of item 2, whose runs alternate old, head, head, old, are not exposed to it.

By symbol, in `aa` (the symbols of 10⁶ cycles or more sum to 5 319 → 6 012): `Postings::advance` 405.2 → 643.6,
`top_sorted` 915.4 → 1 117.7, `postings::advance_to` 178.9 → 257.8, `SegmentKeys::key` 167.9 → 232.1,
`ForBuf::get_slow` 105.8 → 150.7, `WordMatcher::next` 73.2 → 101.4; those six, the chain of calls made for each
document, hold 657 of the head's 693 more. In `df` the hot symbols read the other way: `top_sorted` 491.2 →
418.8, `Postings::advance` 206.8 → 176.2, `WordMatcher::advance` 191.0 → 160.5, `postings::advance_to` 118.7 →
91.2, `ForBuf::get_slow` 59.0 → 39.1 (`WordMatcher::next` is level there, 42.0 → 41.1).

By loop (`tables/<kind>-ts-loop.tsv`: the function cut into basic blocks at its jumps, a loop being a strongly
connected component of that graph, the loops inside it those of the component without its head). Offsets and
instruction counts are those without frame pointers (`aa`, `da`); with them (`af`, `df`) the same two loops are
headed at `+0x717` and `+0x730` and hold 1 256 and 251 instructions:

| `top_sorted`, cycles old → head (µops from the decoder old → head) | `aa` | `af` | `da` | `df` |
|---|--:|--:|--:|--:|
| the whole function | 915.4 → 1 117.7 (485 → 1 748) | 1 064.9 → 1 077.1 (1 062 → 1 220) | 382.1 → 389.1 (228 → 215) | 491.2 → 418.8 (503 → 259) |
| **the loop over the matches** (`while let Some(docid) = next`, `sort.rs:520`; 1 250 instructions, `+0x7a1` to `+0x1e83`) | 889.6 → 1 092.7 (466 → 1 726) | 1 041.1 → 1 054.9 (1 042 → 1 199) | 373.0 → 378.6 (217 → 203) | 482.0 → 407.2 (494 → 251) |
| of it, the loop inside it headed at `+0x7bc`: the tick and the test for a block that loses (`sort.rs:521` to `542`; 249 instructions; the skip itself, line 544, takes no sample) | 182.0 → 276.8 (100 → 446) | 267.3 → 265.8 (280 → 319) | 74.7 → 81.2 (44 → 41) | 113.6 → 100.7 (131 → 62) |
| of it, its own blocks: `consider(…)` and `matcher.next()` (`sort.rs:548` to `569`) | 626.6 → 735.3 (302 → 1 153) | 692.3 → 707.3 (661 → 775) | 264.1 → 264.6 (140 → 133) | 332.3 → 268.8 (318 → 153) |
| of it, the rest: the loops inside `consider` | 81.0 → 80.7 | 81.5 → 81.8 | 34.1 → 32.8 | 36.0 → 37.7 |

**The loop that moves is the loop over the matches, nearly all of it, and it moves both ways.** It holds 97 to 98
% of the function's cycles on either side in every kind. In `aa` it takes 203 more at the head, 95 of them in the
test for a losing block and 109 in its own blocks, with 3.7 times the decoder's µops; in `df` it takes 75 fewer at
the head with half the decoder's µops; in `af` and `da` it moves by +1.3 and +1.5 % (+13.8 and +5.6; three
records a side, their spread not kept); the loops inside `consider` move by under 5 % in all four.
`Postings::advance` has no loop that matters (its skip loop at `+0xa0` holds 32.1 → 50.2 in `aa`): it is called
once per document, and the whole function takes 405.2 → 643.6 in `aa` (190 → 1 019 from the decoder), 373.1 →
593.4 of it outside that loop, and 206.8 → 176.2 in `df` (216 → 99).

By line (`tables/<kind>-<fn>-own.tsv`: by the function's own source line, what is inlined into a line counted
for it; `-line.tsv` has the inline chains, `-insn.tsv` the instructions, `tables/annotate/` `perf annotate
--stdio -l` of each side's first record for `aa` and `df`):

| The function's line | `aa`, old → head | `df`, old → head |
|---|--:|--:|
| `sort.rs:548`, `consider(…)` and all it inlines (1 057 instructions; 1 053 with frame pointers) | 615.7 → 673.5 | 291.3 → 256.5 |
| `sort.rs:533`, the worst kept hit's first key, before the test for a losing block | 38.1 → 113.2 | 28.4 → 22.0 |
| `sort.rs:569`, `matcher.next()?` | 41.9 → 82.1 | 31.0 → 24.7 |
| `postings.rs:322`, `advance_inner` | 245.6 → 304.4 | 104.7 → 101.2 |
| `postings.rs:323`, `done_on_error`: the result copied out of `advance` (`postings.rs:428`) | 64.4 → 180.3 | 43.5 → 29.9 |
| `postings.rs:321`, `advance`'s prologue (the pushes, the stack adjustment, two moves) | 62.2 → 114.0 | 47.8 → 26.4 |

In `aa` the head's more cycles are spread over 316 of `top_sorted`'s 2 450 instructions (+363.6, with 293 that
read lower, −161.3), many of them at the first instructions after a call returns, a branch lands or a
conditional branch falls through. The single instruction that gains most in `aa` is the one that loses most in
`df`: the load of the result's bytes 1 and 2 in that copy (`movzwl`, `+0x31b`; `+0x344` with frame pointers)
reads 11.5 → 135.8 in `aa` and 22.4 → 5.4 in `df`. One instruction is where a wait shows and can trade samples
with its neighbours (the three instructions after `compare_local` returns hold 102.7 → 109.3 in `aa` while the
sample moves from one of them to another), so the lines above are the firmer reading.

**4. The same object code at other addresses** (`scripts/shuf61.sh`, `scripts/statx61.sh`, runs `s61x` and `s61y`;
`layouts-table.tsv`, `layouts-summary.txt`, `scripts/layouts61.sh`). The aligned adapter of each side was linked
again 48 times with the linker's section shuffle (`--shuffle-sections=.text*=<seed>`, given to the last `rustc`
alone): every function the build compiles keeps its instructions and its 64-byte alignment and gets another
address, and for each relink `top_sorted` and `Postings::advance` were compared with the unshuffled ones. Twelve
relinks a side were measured in the first session (four runs each of the cycles and of the decoder's counts); they
read the head +1.80 % over old with a standard error of 1.65 %, which settles nothing, so 36 more a side were
measured in the second session (two runs each), **after the twelve were seen**. A binary's figure is the mean of
its runs, a side's the mean of its 48 relinks.

| 48 relinks a side | old | head |
|---|--:|--:|
| cycles, 10⁹: mean | 5.772 | 5.746 |
| standard deviation over the relinks | 0.323 (5.60 %) | 0.204 (3.55 %) |
| lowest, median, highest | 5.394, 5.713, 7.102 | 5.412, 5.725, 6.248 |
| the decoder's share of the µops: mean (lowest to highest) | 44.0 % (26.0 to 69.6) | 43.5 % (24.4 to 64.1) |
| **head over old, the means** | | **−0.45 %**, standard error 0.96 % |

- **Over 48 placements of each side no difference between the two commits is resolved**: −0.45 %, with a standard
  error of 0.96 %, so that only a difference beyond about 1.9 % either way would show. The 36 relinks taken after
  the look read −1.19 % on their own (standard error 1.15 %), the first twelve +1.80 % (1.65 %): the sign changes
  between the two parts and each is within two standard errors of zero. The medians of the 48 read +0.21 % (5.713
  → 5.725).
- **Old's seed 36 is not a placement.** It reads 7.02 to 7.18 in its four runs of the second session (7.102 at
  the mean of group m's two, 23 % over old's mean, with a decoder's share of 54.3 %); the same binary read 5.62 to
  5.73 in its four runs of the third session. Without it old's mean is 5.744, its standard deviation 4.52 %, and
  the head reads +0.04 % (standard error 0.84 %). What those four runs paid for is not known; its two runs of
  group f have the highest count of the instruction cache's stalled cycles of the 96 relinks (3.07 × 10⁹ against
  a mean of 2.54).
- **One side's placements differ among themselves by more than the two sides do**: 5.39 to 6.32 at old without
  seed 36 and 5.41 to 6.25 at the head, a standard deviation of 3.5 to 4.5 % of the mean (5.6 % at old with seed
  36; 4.3 and 3.9 % for old and `main` in the third session). Part of it is the measurement: old's 48 relinks,
  measured again in the third session, differ from their first figures with a standard deviation of 2.5 % (seed
  36 apart; `layouts-old-repeat.txt`), their decoder's share hardly at all in 45 of the 48 (r = 0.96 between the
  two measurements; 0.83 for the cycles, seed 36 apart). Two binaries read another share in the third session with their
  addresses unchanged (seed 42: 47.2 → 68.1 %; seed 10: 48.8 → 33.5 %), which is not explained either: a relink's
  decoder's share is mostly, not wholly, a property of the link.
- **The unshuffled pair** (`s0`, which is `aa`: 5.439 → 6.043 here) has, if the toolchain's own order is taken as
  one more order, a fast draw at old (a decoder's share of 26.4 %, the third lowest of old's 49) and a slow one at
  the head (68.3 %, above all 48 of the head's relinks; old's relinks reach 69.6 %).
- **The cycles correlate with the decoder's µops** across the 96 relinks: r = 0.807 (r² = 0.65), with a fitted
  slope of 0.13 cycles for each µop the decoder dispatches (0.12 to 0.14 over the parts and sessions). It is a
  correlation across binaries, not a cost: within the `aa` pair some symbols take many more µops from the decoder
  and no more cycles (`ForBuf::read_one`: 216 → 627 × 10⁶ µops, 384.2 → 379.3 cycles). With the instruction
  cache's stalled cycles of the same runs beside it the fit reads R² = 0.85; most of that gain is seed 36 (without
  it 0.80 → 0.85; in the third session 0.80 → 0.82).
- **The adapters as built** (no alignment, the linker's own order, built alone, in the same rounds): 5.526 →
  5.403 in group m's four runs a side (−2.22 %, one of old's four at 5.823) and 5.372 → 5.461 in group f's (+1.66
  %): level within their runs. The decoder's share is 28.0 % and 26.6 %, and by group m's cycles the head's is
  under all 48 of its aligned relinks and old's under 33 of its 48. They are not draws of the relinked
  population; the control below comes back to builds in the linker's order.

**The control: `main` before #172** (asked for by the reviews of the text; `scripts/shuf61m.sh`, `shuf61u.sh`,
`sess61c.sh`, `sess61d.sh`, `sess61e.sh`; runs `s61z`, `s61w`, `s61v`; `layouts-main-*`, `layouts-unaligned-*`,
`stat-main-*`). The leaf is open because the code of #169 read about 5 % slower on this row: the harness's warm
`sorted` p50 in three sessions (the compare write-up, §9.9, §9.10) and the adapter's cycles as built (+5.4 and
+4.4 %; §9.9, §9.10). `7c24d48` (#169, #170, #171; its `top_sorted` is other code, 2 192 instructions,
`tables/same-main.tsv`) was measured against old three ways.

*The builds measured before, with the decoder's counters* (the fourth session, ten rounds, old then `main` and
`main` then old alternating; cycles of group m, µops of group f):

| old → `main` before #172 | cycles, 10⁹ | `main` over old | rounds with `main` above | the decoder's share of the µops |
|---|--:|--:|--:|--:|
| the adapters as the harness ran them in §9.10 (built with the compare workspace) | 5.449 → 5.691 | **+4.45 %** | 9 of 10 | 28.2 % → 40.2 % |
| the unshuffled aligned adapters (§9.10's) | 5.339 → 5.714 | +7.02 % | 10 of 10 | 26.6 % → 43.2 % |

The 5 % is still there on those builds (+4.92 % in group f's runs of the harness's pair), with the decoder's share
higher at `main`, on 0.18 % fewer instructions.

*The aligned adapters relinked* (the third session: `main`'s aligned adapter relinked 48 times as old's and the
head's were, against old's 48 relinks, two runs each):

| 48 relinks a side, aligned, the third session | old | `main` before #172 |
|---|--:|--:|
| cycles, 10⁹: mean | 5.737 | 5.758 |
| standard deviation over the relinks | 0.245 (4.27 %) | 0.222 (3.86 %) |
| lowest, median, highest | 5.319, 5.689, 6.446 | 5.283, 5.765, 6.181 |
| the decoder's share of the µops: mean | 43.8 % | 42.0 % |
| **`main` over old, the means** | | **+0.35 %**, standard error 0.83 % |

*The unaligned adapters relinked* (the fifth session: each side's adapter built for its package alone, as built,
relinked 48 times the same way, `scripts/shuf61u.sh`; with the as-built adapters and the harness's in the same
two rounds):

| 48 relinks a side, as built, the fifth session | old | `main` before #172 |
|---|--:|--:|
| cycles, 10⁹: mean | 5.721 | 5.775 |
| standard deviation over the relinks | 0.195 (3.41 %) | 0.236 (4.09 %) |
| lowest, median, highest | 5.423, 5.691, 6.174 | 5.385, 5.734, 6.416 |
| **`main` over old, the means** | | **+0.93 %**, standard error 0.77 % |
| the adapter built alone, unshuffled: cycles (group m; group f) | 5.480 (5.323) | 5.519 (5.605) |
| the harness's adapter: cycles (group m; group f) | 5.336 (5.430) | 5.546 (5.648) |
| relinks with fewer cycles than the build alone; than the harness's (both groups' runs together) | 0; 0 of 48 | 9; 11 of 48 |

- **Over shuffled placements the relinks read no 5 %**, aligned or not: +0.35 % (standard error 0.83 %) and +0.93
  % (0.77 %) in group m's runs; +0.65 % and +1.21 % in both groups' runs together of the same binaries (+0.94 % and
  +1.49 % in group f's alone); +1.34 % and +0.76 % at the medians of group m. A difference of 5 % in the mean over
  such placements is excluded; one of up to about 2.5 % is not, and every estimate has the regression's sign.
- **The builds in the linker's order sit at the fast end of the unaligned relinks.** With both groups' runs
  together (four a binary), old's two take fewer cycles than all 48 of old's relinks, by 0.9 and 1.3 % (about one
  standard error of a four-run figure), and `main`'s two fewer than 39 and 37 of its 48; by group m's runs alone,
  fewer than 43 and 48, and 41 and 40. Two limits: they ran first in each round, so an effect of the order of
  running is not excluded; and only the builds alone are of the relinked object code, the harness's adapters
  being other binaries (built with the compare workspace). Against the aligned relinks, other object code of
  another session, the head's built alone (5.403) is under all 48 of the head's by 0.17 % and old's (5.526) under
  33 of old's 48; the head's unaligned relinks were not made.
- **Between the as-built builds `main` reads slower by different amounts**, two runs a group each: the harness's
  pair +3.94 % in group m and +4.02 % in group f, the pair built alone +0.70 % and +5.29 % (+2.96 % with both
  groups together). The pair built alone is not settled by two runs a group; the harness's pair is settled by the
  fourth session's ten rounds (+4.45 %, 9 of 10), which its two runs here agree with.

**What the control leaves open.** The code of #169 does not move the mean over shuffled placements by 5 % (+0.93 %,
standard error 0.77 %). The 5 % shows only in the builds in the linker's order (the harness's pair +4.45 % over
ten rounds; the pair built alone +2.96 % over four runs a side), one build of each kind per commit, and old's sit
at the fast end of old's placements: the likely reading is that it lies in where that order puts each commit's
code. Whether a code change moves that position systematically (the code's effect on what the toolchain builds,
which is what a binary built from it gets) or redraws it (so that the next change may give the 5 % back, or take
it again), this data cannot tell. The head's built alone reads −2.22 % and +1.66 % against old's in the two
groups of the first session, and #172's harness rows read 0.167 and 0.169 ms against old's 0.170 and 0.171 on the
warm `sorted` p50 (§9.10, two runs a side); that is one more point, not a test. The harness's own builds and rows
were not relinked (a harness run takes seven to eleven minutes).

**5. Reading.** The difference §9.10 found in the aligned adapter is **placement, not code** in this sense: the
same instructions read differently where they are put, and the mean over placements moves by no more than about 2
% (−0.45 %, standard error 0.96 %):

- the two functions are the same instructions on both sides in every build, and so are 39 of the 46 hot symbols
  the binary holds; the lookup's own functions, which do differ, cost the same on both sides within 1 % in three
  kinds (+2.6 % in the fourth, where the run is 9 % faster);
- the same two commits read +12.20 % in one aligned build and −9.21 % in another (that pair read in one session),
  in every round of ten, and in both the cycles go with the share of the µops the decoder supplies;
- the same object code at 48 other addresses a side reads −0.45 % (standard error 0.96 %), with a standard
  deviation between the placements of one side of 3.5 to 4.5 % (5.6 % with one binary's bad session);
- the code the leaf is open for reads +0.35 % and +0.93 % (standard errors 0.83 and 0.77 %) over aligned and
  unaligned placements, while its builds in the linker's order read +3.9 to +7.0 % against old's (the harness's
  pair and the aligned pair) and +0.70 % and +5.29 % in the two groups for the pair built alone; old's as-built
  builds sit at the fast end of old's unaligned placements.

So the 14 % of §9.10's aligned adapter is not a difference in the mean over shuffled placements: the toolchain's
order puts old's aligned build under 42 of old's 48 aligned relinks and the head's over 45 of the head's 48 (Not
established (6)). Criterion's
aligned `sorted` row (11 %) and §9.9's aligned driver (11 %, at `6eafc17`) were not relinked; that they are the
same is the likely reading, not a measured one. In the adapter's user-space cycles one aligned shuffled build of a
commit reads its commit's mean give or take about 4 %, and a comparison of one such build a side has a standard
deviation of about 5.8 % (6.6 % with old's seed 36; less at the p50 the adapter prints, which moved +6 % over all
the runs where the cycles moved +12 % in `aa`). Builds in the linker's order are not drawn from that population at
random, so for single builds as built the spread to set against the leaf's 0.5 % is not known, and the runs of
the as-built pairs measured here (−2.22 % and +1.66 % for old and the head, +0.70 % and +5.29 % for old and
`main` built alone) do not resolve 0.5 % either.

**Not established.** (1) Why a placement loses the op cache. In `aa` the decoder's µops for each cycle rise at the
head at all 64 values of a line's index (address / 64 mod 64; `tables/sets-aa.tsv`), so the loss is not confined to
a few; the count of hot lines per index (at most 7 on either side) decides nothing without the op cache's
organisation, which was not looked up in AMD's documentation and is not modelled here. (2) Whether another processor
shows it at all: one machine, Zen 2. (3) What old's seed 36 paid for in the second session, and why two relinks
changed their decoder's share between sessions. (4) A difference between the commits' means smaller than about 2 %:
the relinks do not exclude one. Every estimate of `main` over old over the 48 relinks a side has the regression's
sign (+0.25 to +1.82 % by group, by both groups together and at the medians, aligned and unaligned); over a part of
them it need not (the third session's 36 aligned relinks after s12 alone read −0.08 %); item 7 measures the head
against `main` directly. (5) Why one pair of aligned drivers reads +1.24 % in one set of rounds and −0.12 % in
another, the code and its addresses being the same; and whether the relinks' spread contains that. (6) Whether a
commit's position in the linker's order is moved by its code or redrawn by any change: the unaligned builds as built
sit at the fast end of their shuffled populations (old's beyond every relink with both groups together, by about a
standard error), the head's aligned build at the slow end of its own (over 45 of 48); one build of each kind per
commit was measured, run first in each round. Item 7 suggests the code moves it, over three commits (old and the
head, the same functions at different addresses, both land at the very fast end). (7) The harness's rows, the
driver's and criterion's over placements: only the adapter's cycles were relinked. (8) The `df` pair a second time
(read in the first session only); `main` against the head in one session and the head's unaligned relinks, open when
this list was written, are measured in item 7.

**6. Options for the fix, for a decision** (nothing below is implemented):

- **A. Read the row over placements, not on one build.** Each side's mean over N relinks with the sections
  shuffled, in the adapter's user-space cycles, with the row's instruction count beside it as a check no placement
  moves (within 0.24 % in every pair here, 0.18 % in the means over the relinks; within 0.11 % across the
  placements of one side). The scripts are here: 48 relinks of a side build in three or
  four minutes (`shuf61m.out`, `shuf61u.out`) and 48 a side, at two runs each of two groups of counters, measure
  in six (`sess61c.out`, `sess61e.out`), which resolves 1.5 to 1.9 % at two standard errors. 0.5 % would take 450
  to 700 relinks a side at these spreads, which is no gate, so the leaf's bound cannot be kept as it is written. What A
  measures is the code's mean over placements; it is not the leaf's own instrument (the harness's and the driver's
  p50, criterion's rows; relinking the harness's runs would take a day), and it does not see where the linker's
  order puts a commit (the 5 % of `main` before #172 is invisible to it). By it `main` before #172 and the head are
  each within 1 % of old today (+0.35 %, +0.93 % and −0.45 %; standard errors 0.83, 0.77 and 0.96 %), and none of
  the three excludes a difference of up to about 2.5 %; the two were not measured against each other.
- **B. Make the per-document path smaller.** Each is an engine change, none is shown to help, and none is ranked
  against the others by this data:
  - B1, the leaf's first idea: the block looked up once per run of documents. The lookup's own functions hold
    205.8 of old's 5 319 × 10⁶ cycles in `aa` (3.9 % of the run).
  - B2: `Result<Option<u32>, ReadError>` is 64 bytes (what the copy moves) and every `advance` and `next` returns
    it through memory; the instructions of the copy out of `Postings::advance` hold 64.4 of old's 5 319 in `aa`
    (1.2 % of the run, 16 % of the function; where the wait shows, by item 3's caveat, not what the copy costs).
    A result that fits two registers on these calls would remove those instructions. `ReadError` is a public
    type of the engine, so it needs its own look at the API.
  - B3: `top_sorted`'s loop over the matches is 1 250 instructions in 294 blocks over 5.7 KiB, the paths of its
    errors among the hot ones; the cold ones moved out of it would make what runs per document denser. No share
    of the run is measured for it.

  B2's 1.2 % is below what 48 relinks a side resolve (1.5 to 1.9 %): judging it by A needs 80 to 120 relinks a
  side, or its instruction count; B1 would show at 48 only if most of the lookup's 3.9 % went. Fewer instructions
  are not shown to make the row hold against placement: here the instructions are level within 0.24 % while the
  cycles move by 12 %. A smaller hot path might make the linker's order matter less; that is not measured.
- **C. Fix the placement of the hot path**: an order file or profile-guided layout for the binaries this
  repository links (the harness's adapters, `persia-cli`, later `persia-server`). This is the one option that acts
  on where the linker's order puts the code, which is where the 5 % of `main` before #172 lives. Not tried here:
  whether a fixed order is a fast one, and whether it holds when a hot function changes size. It does nothing for
  an embedding user's binary, where the final link is theirs.
- **D. Close the leaves as placement**, with this section as the reason: no difference above about 2.5 % in the
  code's mean over shuffled placements, before #172 or after it. That leaves the linker's order of a given commit
  unwatched: a 5 % like `main`'s before #172 can come back with any change, and nothing here would see it but the
  harness.
- **E. Cheap and still missing**: the head's unaligned relinks and the head against `main` in one session (done, item
  7); the `aa` pair and a dozen relinks on another processor, since everything here is one Zen 2 (still open).

**Recommendation, for the maintainer's decision: A as the measure of the code, the harness kept as the measure of
what ships, and no engine change as this leaf's fix.** By A, `main` before #172 and the head each read within 1 % of
old, none excluding a difference of up to about 2.5 % (the two were not measured against each other). The harness's
5 % on `main` before #172 is real for the builds that ran and shows only in builds in the linker's order, where the
likely reading puts it; no option here but C acts on that, and this data can neither attribute it to the code nor
clear the code of it (Not established (6)). If it is the code's doing, the 5 % is what a binary built from it gets,
and the recommendation of no engine change rests on that being open. What remains of 15.2.56 and of 15.2.49's "no
warm row slower" is a decision only the maintainer can take: to restate their [T] so that it can be met or failed
(for the code: the mean over N relinks a side under a bound fixed beforehand, for instance 48 and 2 %, with the
instruction count level; for what ships: the harness's warm rows as today, knowing that they move with the linker's
order by a few per cent with no change of the code's mean), and then D, or C if a stable order for the repository's
own binaries is wanted. E is cheap. B1 to B3 may each be worth doing for the instructions they remove, but this data
gives no order among them and no reason to expect any of them to fix the row, so none is recommended as this leaf's
fix. Nothing is ticked: **ROADMAP 15.2.56 and 15.2.49 stay open.**

**7. Decided on #173 (2026-12-08), and step E measured.** The maintainer chose A and E; no engine change in this
leaf (neither B nor C for now); D deferred until E is in; the text of the [T] of 15.2.56 and 15.2.49 is not edited
and ROADMAP is untouched here.

*The method from here on (A).* The measure of the code is the mean over shuffled relinks: each side's build linked
again N times with the linker's section shuffle (`--shuffle-sections=.text*=<seed>`), each relink measured with the
counters of groups m and f (`statx61.sh`), a side's figure the mean of its relinks' figures, a difference the second
side over the first with its standard error, and the instruction count beside it. The measure of what ships stays
the comparison harness on the builds as they are linked. The scripts are `shuf61.sh` (aligned), `shuf61u.sh`
(unaligned, as built), `statx61.sh`, `layouts61.sh`.

*The closing criterion proposed for a future "Done as:"* (not written into ROADMAP): for the code, the mean over 48
relinks a side within 2 % of the base, two standard errors included, with the instruction count level; for what
ships, the harness's warm rows against the base's as today.

*Step E* (`scripts/build61h.sh`, the head's harness adapter and its 48 unaligned relinks; `scripts/sess61f.sh` and
`sess61g.sh`, one inhibited command, 23:42 to 00:07; runs `s61u`, `s61t`, `s61s`, `s61r`; `layouts-e-*`,
`stat-e-kinds.tsv`):

| (b) the head's unaligned relinks against old's (two rounds) | old | head |
|---|--:|--:|
| cycles, 10⁹: mean (standard deviation) | 5.793 (3.41 %) | 5.787 (3.13 %) |
| median | 5.765 | 5.807 |
| **head over old, the means** | | **−0.12 %**, standard error 0.67 % (+0.18 % in group f, +0.03 % with both groups) |
| relinks with fewer cycles than the build alone; than the harness's (both groups together) | 3; 0 of 48 | 1; 2 of 48 |

| (a) the head against `main` before #172, one session | `main` | head | head over `main` |
|---|--:|--:|--:|
| the harness's adapters, ten rounds: cycles 10⁹ (decoder's share) | 5.782 (40.6 %) | 5.460 (26.1 %) | **−5.57 %**, the head lower in 10 of 10 rounds (−5.52 % in group f) |
| the adapters built alone, ten rounds | 5.691 (28.1 %) | 5.501 (26.1 %) | −3.34 %, lower in 8 of 10 (−3.17 %) |
| the unshuffled aligned adapters, ten rounds | 5.720 (43.4 %) | 6.131 (67.5 %) | +7.19 %, higher in 10 of 10 (+6.73 %) |
| 48 aligned relinks a side, two rounds: mean (standard deviation) | 5.846 (3.82 %) | 5.796 (4.19 %) | −0.86 %, standard error 0.81 % (−0.37 % in group f) |
| 48 unaligned relinks a side, two rounds | 5.859 (3.68 %) | 5.773 (3.28 %) | **−1.47 %, standard error 0.71 %** (−1.39 % in group f, −1.43 % with both) |
| unaligned relinks with fewer cycles than the build alone; than the harness's (both groups together) | 8; 21 of 48 | 0; 0 of 48 | |

The head runs 0.03 to 0.05 % more instructions than `main` on the three builds.

*What step E says about point 5* (the harness's 5 % on `main` before #172 being placement): **supported in part;
still open in part.**

- **A part is in the code's mean over placements, now indicated.** Over the unaligned relinks of the builds alone,
  the head reads −1.47 % against `main` (standard error 0.71 %, about two standard errors) and `main` +0.93 % against
  old (1.2 standard errors); over the aligned relinks −0.86 % (about one) and +0.35 %. The head against old reads
  −0.12 % unaligned and −0.45 % aligned. So `main` before #172 was about 1 to 1.5 % slower over unaligned placements
  (0.35 to 0.9 % aligned), and #172 removed it: the head is level with old within about 1.4 % (two standard
  errors) over unaligned placements. Only the unaligned head-over-`main` figure reaches about two standard errors.
- **The rest is where each build lands, as far as these ranks can say.** For the relinked object code itself (the
  builds alone), the head over `main` reads −3.34 %: −1.47 % in the means over placements and −1.87 % in where the
  two builds land in their populations. Every as-built build measured sits on the fast side of its own commit's
  unaligned relinks (both groups' runs together): old's built alone 0 of 48 faster in the fifth session and 3 here,
  the head's 0 in session (a) and 1 in session (b), `main`'s 8 in session (a) and 9 in the fifth session. The
  harness's adapters rank the same way (old 0 and 0, the head 0 and 2, `main` 21), but they are other binaries
  than the relinked builds (built with the whole compare workspace; other instruction counts), so their split
  against the relinks' means is not made here.
- **These ranks are not firm.** In session (a) the builds were read in another run of the session than the relinks
  (ten rounds, 20 runs a build, against two rounds, 4 runs a relink, ten minutes apart); the head's two builds are
  under its fastest relink by only 0.05 and 0.21 %; one binary moves between sessions by more than the relinks
  spread (`main`'s harness adapter reads 5.546, 5.691 and 5.782 in the fifth session, the fourth and session (a),
  which ranks it 4th to 21st among `main`'s relinks); and in session (b) and the fifth the builds ran first in each
  round.
- **Whether the landing follows the code** is suggested, not shown: old and the head, whose two functions are the
  same instructions (at different addresses), both land at the very fast end of their populations; `main`, whose
  `top_sorted` is other code, lands in its fastest fifth but not at the end. Over three commits that is a difference
  of degree. If it does follow the code, what a binary built from it gets is that landing (the control's second
  reading), and #172 put the head's back at the fast end, as old's is.

So the reading of §5 holds for old against the head (no difference in the code's mean beyond about 1.4 %; the 14 %
of the aligned adapter is a placement), and for `main` before #172 it is refined: about 1 to 1.5 % of its 5 % is in
the code's mean over unaligned placements (now indicated), and the rest in where its builds land, which these ranks
measure only roughly. Still open: another processor (everything here is one Zen 2); the harness's own builds
relinked and its rows over placements; the `df` pair a second time; a difference of 0.5 %, which no measure here
resolves.

### 9.12 What the cold dense rows lived on, and which blocks to leave to the kernel (ROADMAP 15.2.53 and 15.2.57, step 1; measured 2026-12-09, no code change)

**What this is.** The first step of 15.2.53 and 15.2.57, measurement only: for the cold `and`, `term` and
`overconstrained/exact` rows, at the code before the hints (**old**, `196c6b1`) and at **main** (`2fcd79d5`, whose
engine code is `4f00e71`'s: #173 changed no source), the disk requests per query and their sizes, how many block
reads return in under 30 µs, and which hinted blocks the kernel's own readahead would have brought; then the three
candidate rules of 15.2.53 ranked by that data. Nothing is implemented and nothing is ticked. Data:
`phase2/hintrule-2fcd79d/`. One method for every figure: a side's figure is the median over its iterations of a
per-run figure (the row's count or sum in that run; a run where a count does not occur counts 0), the method of §9.1's
tables; a change is main against old. Where a figure is per query, each query's median over the iterations is taken
first, and the text says so. One machine, the finding's driver, internal; not a claim about Persia's speed.

**The kernel's rule** (mainline `mm/readahead.c`, `mm/filemap.c` and `mm/fadvise.c`, read on 2026-12-09; the machine
runs 7.0.0-44, whose source was not compared line by line). A positioned read looks its pages up in the page cache;
at its first page that is not there, it asks for the rest of its range, r pages, and the kernel reads ahead when:
(1) that page follows the same open file's previous read (or the read starts the file): an initial window of
`get_init_ra_size(r)` pages, 8 for r = 4 and 16 for r = 5 (a 16 400-byte block whose first page was the previous
read's last asks for 4 more); (2) more pages are present right before that page than r (pages in flight count): a
window of min(before + r, 32) pages from it, 128 KiB at most here. Otherwise it reads the r pages. Both windows set a
readahead mark on a page inside them; (3) a later read that reaches a marked page starts the next window even when it
finds all its pages present, and the windows grow from there. A hint (`POSIX_FADV_WILLNEED`) reads exactly its pages
and sets no mark. So a block that is hinted before its read is found present: its read opens no window of case (2),
and the reads such a window would have served wait for the disk.

**The builds and the runs** (`scripts/build53.sh`, `build/binaries.sha256`): the driver of §9.1 unchanged
(`first_pass.rs.txt`) at old (§9.1's binary) and at main; and the read log at both (`instr53-base-i.diff`,
`instr53-main-i.diff`: 15.2.49's `instr49.diff`, every hint of the pass logged too, and, when `P53_PROBE` names the
index, the page cache read by `mincore` over the range and the 32 pages on each side, before and after each read and
before each hint, `readprobe53.rs.txt`; the open's reads and hints are taken away before the first query, as in
§3). The old log reads as 15.2.49's: 204 of the `and` row's 414 block reads under 30 µs, 203 with 15.2.49's own
binary in the same runs (`instr49`; §9.4 read 207 in one iteration). One session under a sleep inhibitor
(`scripts/sess53a.sh`, 19:22:21 to 19:24:35, no suspend in the journal): `t53a`, 7 cold iterations of the pass without
instrumentation, both sides, read-write and read-only; `t53b`, 5 of the read log, read-write; `t53c`, 3 of the read
log with the probes, read-write and read-only (the probes cost time, so `t53c` attributes and does not time). Every
cold run's eviction was `mincore`-verified at 0 of 20 570 pages; governor `performance`, `perf_event_paranoid` 1,
`kptr_restrict` 1 in each of the 8 reads (`profiling-state.csv`, the smoke run's two included). Every table is made by
`scripts/post53.sh` into `tables/`.

**1. The rows** (`t53a-pass.tsv`, p50 / p99 ms and the row's sum; `t53a-first.tsv`):

| Cold row | old, read-write | main, read-write | old, read-only | main, read-only |
|---|--:|--:|--:|--:|
| `term` | 1.050 / 7.063, 309.3 | **0.738 / 2.718**, 164.8 | 0.166 / 7.246, 155.1 | 0.691 / 2.708, 166.1 |
| `and` | **0.202** / 1.910, 86.3 | 0.338 / **1.594**, 84.9 | 0.134 / 0.390, 30.9 | 0.238 / 1.690, 72.7 |
| `phrase` | 0.427 / 2.415, 120.3 | 0.401 / 1.848, 105.0 | 0.185 / 2.486, 78.2 | 0.362 / 2.111, 95.4 |
| `overconstrained/exact` | 0.067 / **0.251**, 13.0 | 0.067 / 0.406, 14.3 | 0.066 / 0.178, 12.6 | 0.069 / 0.250, 13.1 |
| first query after the cold open, ms | 35.32 | 27.43 | 36.38 | 28.95 |

Read-write, the driver reads what §9.1 and the compare write-up read: `term` gains at both ends, `and` loses its
median and gains its tail, `overconstrained/exact` loses its tail. Read-only, as ADR-0073 accepted, the mapping's
read-around is replaced: `term` loses its median and gains its tail, `and` loses both. The read-only pass's `term`,
`and` and `phrase` rows: 264.2 ms at old, 334.1 at main (+26.5 %; §9.1 measured +29 % on the same three).

**2. Requests per query and their sizes** (`t53a-requests.tsv`, read-write; requests and sectors are the partition's
counters around each query, so a request is what reached the disk, merged or not; "queries with I/O" made one or more):

| Row (queries) | side | queries with I/O | requests | per query with I/O: mean, median, p90, max | KiB per request | requests in queries averaging ≤ 20 / 20–40 / > 40 KiB per request |
|---|---|--:|--:|--:|--:|--:|
| `term` (200) | old | 164 | 1 399 | 8.54, 6, 17, 41 | 18.8 | 968 / 435 / 2 |
| | main | 166 | 1 395 | 8.40, 7, 18, 38 | 17.1 | 1 280 / 115 / 0 |
| `and` (200) | old | **92** | 309 | 3.33, 3, 6, 11 | 15.6 | 254 / 53 / 2 |
| | main | **118** | 398 | 3.37, 3, 7, 12 | 14.8 | 380 / 18 / 0 |
| `overconstrained/exact` (165) | old | 3 | 4 | 1.33, 1, 2, 2 | 7.0 | 4 / 0 / 0 |
| | main | 6 | 8 | 1.33, 1, 2, 2 | 11.5 | 8 / 0 / 0 |

A query that reads makes about as many requests on both sides; what changes is **how many queries read at all**, and
that the larger requests (20 to 40 KiB a request: a block with some of a window) are fewer at main (`term` 435 → 115,
`and` 53 → 18).

**3. The queries that read at main and not at old** (`t53a-pairs.tsv`: each query's median over the 7 iterations,
the queries grouped by whether they made a request at old / at main; the median latency of each group, ms):

| Row | none / none | **none / I/O** | I/O / none | I/O / I/O |
|---|--:|--:|--:|--:|
| `and` | 77: 0.118 → 0.114 | **30: 0.124 → 0.362** | 5: 0.132 → 0.128 | 88: 0.734 → 0.652 |
| `term` | 33: 0.089 → 0.092 | 5: 0.114 → 0.263 | 1 | 161: 1.390 → 0.876 |
| `phrase` | 68 | 20: 0.127 → 0.330 | 13: 0.398 → 0.196 | 99: 0.793 → 0.628 |
| `overconstrained/exact` | 158 | **4: 0.081 → 0.292** | 1 | 2: 0.286 → 0.420 |

**This is the median.** At old 108 of the `and` row's 200 queries make no request (the median over the runs; 107 in
the table, which groups each query by its own median), so its p50, the 100th query, is one of them; at main 82 make
none. The 30 queries that moved found every block they needed already in the page cache at old and wait for one or
more requests at main. The 88 that read at both got faster as a group (35 of them, one by one, are slower), which is
the tail's gain. In `overconstrained/exact` the four that moved and the two that read at both are the row's six
slowest at main (`t53a-queries.tsv`), and so its p99. Those two read their first block without a hint (a search asks
ahead only once a read of its own missed), and at old found it present (`t53b`, the median of 5: query 1484, 8 µs at
old and 139 µs at main; query 1505, 11 and 227 µs).

**4. The block reads and the hints** (`t53b-rows.tsv`, `t53b-blocks.tsv`; "fast": under 30 µs; "hinted": a hint of
the same query asked for the block before its read):

| Row | block reads | fast at old | fast at main | reads hinted at main | of them fast |
|---|--:|--:|--:|--:|--:|
| `term` | 1 425 | 266 | 619 | 1 377 | 617 |
| `and` | 414 | **204** | **131** | 292 (238 `TermInfo`, 54 `Postings`) | 102 |
| `overconstrained/exact` | 13 | 10 | 5 | 6 | 2 |

Main against old, block by block (`t53b-join-rows.tsv`, `t53b-join.tsv`; the same query reads the same blocks on both
sides, but for 1 to 4 blocks a run in `term`; a class's median need not add up with the others to the row's):

| Row | blocks main hints that old read in under 30 µs | of old's fast reads, at main: hinted and fast / hinted and slow / not hinted and fast / not hinted and slow |
|---|--:|--:|
| `term` | 256 of 1 381 hinted blocks (4 never read) | 126 / 129 / 2 / 8 |
| `and` | **138 of 292** (101 of 238 `TermInfo`, 37 of 54 `Postings`) | 63 / **75** / 27 / **39** |
| `overconstrained/exact` | 4 of 6 | 2 / 2 / 2 / 4 |

So **138 of the 292 blocks the `and` row hints were already in the page cache at old** when their read came, and 114
of old's 204 fast reads wait at main: 75 that main hints (given just before the read, the hint leaves the read waiting
for it) and 39 that it does not hint. Those 39 found a window at old that some other read had opened; which read, the
join does not say: that it is one main hints is the likely reading, not a measured one. If so, leaving the hinted
blocks alone does not by itself restore the row: a window is opened by one read and used by others.

**5. Where the kernel would have read ahead** (`t53c-probe.tsv`, read-write, probes; "context": the pages present
right before a range outnumber its pages, the kernel's case (2) tested at the range's first page, which undercounts
it: the kernel tests at the first missing page, and counts pages in flight that `mincore` does not see):

| Row | old: block reads that missed / of them in the context case | main: hints with pages to read / of them in the context case | the window the kernel would have read past those hints, pages |
|---|--:|--:|--:|
| `term` | 1 150 / 182 | 1 327 / 278 | 4 465 |
| `and` | 205 / 89 | 262 / **137** | 2 567 |
| `overconstrained/exact` | 2 / 2 | 4 / 4 | 79 |

At old, the 30 flipped `and` queries found 50 blocks present before their read, in 26 of the queries
(`t53c-origin.tsv`, by the kernel's cases (1) and (2) applied to old's misses in the log): 33 or 34 of them lie in a
case (2) window (24 opened in the `and` row, 9 or 10 in `term`), 1 in a case (1) window, and 15 or 16 in none that the
model opens: a case (3) window (not modelled), the undercount above, or the open's reads. Read-only, 412 of `and`'s
414 blocks were present before their read at old, the mapping's read-around being the likely cause (not attributed
here); main's read-only hints with pages to read are 163, 82 of them in the context case.

**Can the engine see the kernel's condition?** (`t53c-proxy-rows.tsv`, main's read-write hints with pages to read,
against what the process had done before each hint; per run, then the median:)

| Row | hints in the context case | "the block before was read": in it / outside it | "the two blocks before were read" | "the two blocks before were read or hinted" | (a)'s condition: read, hinted or in an earlier window (`AW`) |
|---|--:|--:|--:|--:|--:|
| `term` | 278 | 261 / 229 | 247 / 0 | 250 / 0 | 253 / 229 |
| `and` | 137 | 137 / 37 | **136 / 0** | 136 / 0 | 137 / **67** |
| `overconstrained/exact` | 4 | 4 / 0 | 4 / 0 | 4 / 0 | 4 / 0 |
| `phrase` | 105 | 92 / 33 | 81 / 0 | 94 / 1 | 99 / 47 |

"The block before was read" catches the condition but also fires where the kernel would not read ahead (37 hints in
`and`, 229 in `term`); it is close to what sanity run `s6` left to the kernel ("the block before is cached"), which
made those reads wait alone again. "The two blocks before" marks no hint outside the condition in these rows, and one
in `phrase` when hinted blocks count. Candidate (a)'s condition below also counts a block inside a window an earlier
hint opened (`AW`: `scripts/proxy53.awk` replays `sim53.awk`'s rule over these runs); that clause adds few hints in the
context case (1 in `and`, 3 in `term`) and more outside it (67 in `and`, 229 in `term`). Those count only through
the clause (the two-blocks proxy marks none outside), so a block before each lies in a window (a) opened earlier:
under (a) it would have been asked for, and the probe, taken on main's page cache without those windows, cannot say
whether the kernel would read ahead there. What their windows add is in the blocks counted under (a) below.

**6. The candidates, ranked by this data.** Each one is judged on what the [T] asks for: give back the `and` median
(the 30 flipped queries), the `overconstrained/exact` tail (its six slowest), and keep `term`'s gains (its median gains
mostly from the `TermInfo` hints, its tail from the hints for its lists and ids, §5.1: base 1.053 / 6.912 ms,
`terminfo` alone 0.751 / 6.038, with lists and ids 0.655 / 2.494). The estimates are in the driver's units; 15.2.57's
bounds are the harness's (0.20 ms for the `and` p50 against the harness's 0.198 and 0.200 at old; 0.25 for the
`overconstrained/exact` p99 against 0.243 and 0.230), so the driver's own old figures (0.207 and 0.251 on the
per-query medians) are the reference here.

1. **(a) Hint in the kernel's unit where the neighbours are asked for**: where the two blocks before a hinted block
   (same section) were read, hinted, or inside an earlier such window, ask for 8 blocks (128 KiB, the kernel's largest
   window here) from it instead of the block alone; every other hint as today. It keeps every hint (no read goes back
   to waiting alone, which is what `s6` lost) and opens the windows the hints close. Simulated over main's log
   (`scripts/sim53.awk`, `t53b-sim-A.tsv`, `t53b-sim-A-pass.tsv`; not a measurement: the page cache and the timings
   would change with it): of the `and` row's 283 reads that wait at main, 174 fall in such a window asked for earlier;
   of the 30 flipped queries, 26 wait for a block read of their own (the other 4 make one small request that is not
   one of their block reads), and 26 of their 33 waits are covered, 19 of those 26 queries entirely
   (`t53b-flipped-A.tsv`); all 8 of `overconstrained/exact`'s; 210 of `term`'s 806. Over the whole pass its windows
   ask for 1 200 blocks neither read nor hinted before (about 18.8 MiB; at most 268 of them, 4.2 MiB, never read in
   the pass, the windows not being cut at a section's end) and 1 124 already read (in the page cache), against the
   38.5 MiB of blocks the pass reads (`t53b-pass-bytes.tsv`). **Estimate** (`scripts/est53.sh`, `t53b-est.tsv`: each
   query whose waits the windows all cover given the lower of its old and its main latency, the others their main
   latency; the coverage is t53b's first iteration, and each of the other four gives the same figures,
   `t53b-est-iters.tsv`): the `and` p50 about **0.25 ms** (0.33 at main, 0.21 at old; 48 queries covered, 19 of them
   flipped), its p99 unchanged (1.59; 1.91 at old), the `overconstrained/exact` p99 **0.25** (0.41 at main, 0.25 at
   old: its six slowest are all covered). With "read" alone as the condition (`t53b-sim-R.tsv`): 122 of 283 covered,
   15 flipped queries entirely, the `and` p50 about 0.28 (31 queries covered; 30 in one iteration, same figures). Its
   risk is §5.3's: 128 KiB requests queued in front of the blocks a query waits for took `term`'s tail back
   (`terminfo,lists,ids,ra=8`: 0.181 / 7.219 ms) when every miss read one; here 520 of the 1 381 blocks `term` hints
   would open a window. Asking for a stage's own blocks first and the windows' rest after them is the order to try;
   this data does not show whether that is enough.
2. **(b) Hint the `TermInfo` stage alone on a dense pass.** Of the 114 fast reads `and` loses, 44 are `Postings` and
   `Freqs` blocks (19 hinted at main, 25 not) and 70 `TermInfo` blocks (56 hinted, 14 not), which this rule keeps
   hinting (`t53b-join.tsv`): it can give back at most about 40 % of the loss, and in `overconstrained/exact` none
   (its blocks are all `TermInfo`). It needs a signal for "dense" that this data gives no threshold for, and on `term`
   it would remove the hints its tail lives on (§5.1) unless that signal is off there.
3. **(c) A hint that leaves the read's own readahead armed** (ask for a block but a page, so that its read misses and
   the kernel decides): applied to every hint, each hinted read with pages to read waits for a request of its own
   again, 262 in `and` and 1 327 in `term`, which undoes the hints; applied only where the kernel would read ahead (by
   the proxy "the two blocks before were read or hinted": 136 in `and`, 250 in `term`), those wait again so that the
   kernel opens its window there. (a) asks for a window at those hints without the wait, and also where a block before
   lies in one of its own earlier windows (its condition above). (c) on that set is `s6`'s trade on a narrower one
   (`s6` left about 490 of `term`'s hints by the one-block-before proxy above, and lost more than half of its median
   gain, about 58 % against §9.1's base, and a quarter of its p99 gain, §9.4); by this data it opens no window that
   (a) does not also ask for, and costs a wait that (a) does not.

**Reading.** (a) is the only candidate this data says can move the `and` median while keeping every hint `term`'s
tail lives on; the risk to that tail from its larger requests is untested. By the estimate it brings the driver's
`overconstrained/exact` p99 to old's (0.25 ms) and the `and` p50 from 0.33 to about 0.25, short of old's 0.21: 7
flipped queries keep a wait (a) does not cover (7 waiting reads), 15 or 16 of the 50 blocks the flipped queries found
present at old lie in no window the model opens (case (3), or the undercount), and the estimate cannot say where a
covered query lands. **For the maintainer's decision**: implement (a) and measure it against the [T] (step 2), knowing
that the estimate falls short of the `and` median; or decide, as 15.2.53 allows, which row leads. ROADMAP is not
touched.

**Not established.** (1) The simulation of (a) replays main's log with windows added; it cannot say what the windows'
requests do to the device's queue, which is where (a)'s risk is. (2) The estimate gives a covered query the lower of
its two latencies; it may need less (a window brings more than old's read did) or more (a window asked for but still
in flight). (3) The probes see finished pages only and test the context case at a range's first page, so the case
is undercounted at old (89 of 205 misses) and the blocks with no modelled window are an upper bound; case (3), the
marks, is not modelled. (4) Read-only, (a) is not simulated: the mapping reads 128 KiB around a fault, and the hints
replace that (the accepted cost of ADR-0073). (5) The kernel's source was read at mainline, not at 7.0.0-44's exact
tree.

**Closing (decided 2026-12-09).** The perf investigation of the first pass closes here, with no new measurement and
no candidate implemented. The hint rule of 15.2.49 stays as it is. The cause of the cold `and` median, and of the
`overconstrained/exact` tail, is the one this section measured: a hint given just before a read makes that read wait
for it, on blocks the page cache often held already at old (138 of the 292 the `and` row hints); and a hinted read
never starts the kernel's own readahead, so the windows the dense rows lived on close (114 of old's 204 fast `and`
reads wait at main, 39 of them on blocks main does not hint). Candidate (a) is recorded as the best next step, ROADMAP
15.2.58: by the estimate above, the driver's cold `and` p50 about 0.25 ms (0.33 at main, 0.21 at old), its p99
unchanged (1.59), the `overconstrained/exact` p99 0.25 (old's), for about 1 200 blocks (18.8 MiB) the pass did not ask
for before; its risk to `term`'s tail from 128 KiB requests queued in front of the blocks a query waits for (§5.3) is
untested. 15.2.49, 15.2.53 and 15.2.57 stay open. Every figure of §9.12 is the median over iterations, like §9.1's
tables (not the mean of runs).
