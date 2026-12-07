# Finding: the first pass after a cold open reads its blocks one at a time (ROADMAP 15.2.49, phase 1)

Status: 2026-12-06, investigation only, no `src` change. Code: `origin/main` `196c6b1` (#167 and #168 merged). The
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
0.24 ms each. The harness's cold `term` row reads **1.05 / 6.98 ms** (p50 / p99) read-write: its 200 queries read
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

- **Read-write (`pread`): nothing.** A block is 16 400 bytes, 4 or 5 pages; the row reads 18.8 KiB per request and one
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
- **`phrase` needs its positions asked for** (`lists=2`: p50 −39 %, p99 −50 %, sum −45 %), and a `term` row must not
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
