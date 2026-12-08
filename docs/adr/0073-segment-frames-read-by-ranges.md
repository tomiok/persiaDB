# ADR-0073: A committed segment frame is read by ranges; its frame CRC is checked by verification

- Status: proposed
- Date: 2026-12-06
- Related: SPEC §4.4, §4.7, §5.1, §5.2, §5.3, §7.3, §8.6, §8.7.1, §10.1, §10.6; ROADMAP 15.2.43, 15.2.13, 15.2.49 (amendment below); amends ADR-0017
  (decision 4) and ADR-0029 (decisions 7 and 8); ADR-0009, ADR-0010, ADR-0067, ADR-0072;
  `docs/perf/2026-12-06-open-without-frames.md`

## Context

A database's open read every live segment frame whole and checked its frame CRC before it opened the segment
(SPEC §8.7.1 "each frame location names a valid frame", §4.4, §4.7, §10.1; ADR-0017 decision 4, ADR-0029 decisions 7
and 8). On the 200k comparison index that was 98.5 % of a cold open: 159.1 of 161.9 ms read-write, 227.0 of 230.0 ms
read-only (the finding, §2). The frame CRC needs the whole frame, so no open that keeps it can be short.

The finding audited every byte of a Segment frame (§4): every byte a read interprets is under an inner checksum (the
footer CRC, a block table CRC, a block CRC, a raw section CRC, then the FST checks), except the frame header's `flags`
(bit0 selects decompression), which no writer sets for a Segment frame. What only the frame CRC covers is interpreted
by no read: `frame_seq` below `wal_start`, the frame's padding, CRC and `reserved` word. The segment's zero padding
between sections has no checksum and no reader either.

A prototype that reads only the frame header, the footer, the block tables, the FSTs and the two record-array blocks
opened in 33.9 ms cold, read-write and read-only (23.3 ms with the ranges asked ahead).

## Decision

The user's decision of 2026-12-06 (three questions, the recommended option each time).

1. **The frame CRC of a committed Segment frame moves from the open to verification.** `persia verify` (and
   `ReadOnlyDatabase::verify`) reads every live segment frame whole and validates it (SPEC §4.4: CRC, padding,
   `reserved`), and checks the segment's zero padding (§5.1). A compaction keeps streaming every frame through its CRC
   when it copies it (SPEC §4.6), as before.
2. **What the open checks for a Segment frame** (SPEC §8.7.1):
   - the location ends at or below `log_end`;
   - the 24-byte header: the frame magic, kind `Segment`, `flags` 0, and `payload_len` equal to the entry's `size`
     (so the total length equals the location's `len`). Each is an equality with the CRC-checked manifest, so the
     header needs no frame CRC. `flags` other than 0 is corruption (no writer ever compressed a Segment frame; a
     compressed payload cannot be read by ranges);
   - then the inner checks it ran before: the footer, its CRC first; every block table's CRC; every raw section's CRC;
     the record arrays with the block of `DocStore`, `IdList` and `BlobRefs` holding the last record end; the footer's `segment_id` and `doc_count`
     against the entry. Each other block is checked when it is decoded (§5.2), each FST at its first use (ADR-0072).
   - A `TombstoneSidecar` frame is still read whole and validated: it is small and carries its own CRC.
3. **Crash recovery is unchanged** (SPEC §4.5.1, §8.6): header, slot against the file length, the Manifest frame,
   `wal_start..log_end`, the tail scan with every frame's CRC, `fdatasync`. Commit step 1 syncs a segment's frame
   before step 3 writes the slot that commits it, so a crash cannot tear a committed Segment frame; only damage after
   the fact can, and the inner checksums report it where a read meets it.
4. **How the bytes are read** (`persia_storage::container::FrameRanges`). A segment opened from a container holds a
   handle on the frame: a second handle on the file (`ContainerFile::try_clone_handle`, made once and kept by the
   container for its lifetime, so no descriptor of the file closes before the container's own) and, when the container
   maps, the mapping's window. A range inside the window is a slice of it; any other range is a `pread`. The writer
   never changes bytes below a committed `log_end` (§4.7) and a compaction renames a new file over the path without
   touching the old one, so a segment's handle stays valid for as long as the segment lives. A file without a second
   handle (`io::ErrorKind::Unsupported`) is read whole, as before, frame CRC included.
   - **Locks that belong to the process** (`!locks_per_handle`: NFS-style emulated `flock`, ADR-0019, ADR-0067): a
     writer's container hands out no second handle, and its segments are read whole. A snapshot can outlive the
     database (the code review of this change): its segments' handle would then close after the container's, and
     closing any descriptor of the file drops every lock this process holds on it, including one a writer opened since
     on the same file took. A read-only container holds no lock, and reads by ranges.
   - **After a compaction** the writer points every live segment read by ranges at its frame in the new file
     (`Segment::relocate`, the header checked against the entry as at an open): the bytes are the same, and a segment
     still reading the old file would keep its blocks, the dead space included, on disk after the rename. Segments only
     an older snapshot holds keep the old file until they are dropped. The re-pointing is best effort: a segment
     whose new header cannot be read (an I/O error, no second handle) keeps reading the old file, which stays valid,
     and a warning is logged; only a new frame that disagrees with the manifest is an error (the database is then
     poisoned, as for any failure after a compaction's rename).
5. **What the segment keeps.** Its open reads the footer (the payload's last 4 096 bytes, more when `footer_len` says
   so), each block-framed section's table (its last 4 096 bytes, more when the table is longer), and each raw section
   whole, and keeps them for the segment's lifetime (SPEC §10.6). Blocks are read when they are decoded and kept in
   the block cache like any decoded block. A segment opened from bytes in memory (`Segment::open`, a flush's or a
   merge's output) reads them as before.
6. **Errors.** An I/O error while a block is read is an error of that read, not a corruption, and is not kept: the next
   read tries again (the block cache, the kept ranges and an FST's first-use result keep only successes). A merge that
   fails on such an error does not mark its inputs failed, so a later plan picks them again, up to three times
   (an error that persists, such as a bad sector, then leaves them out like any failed merge's). A short read of a range
   the footer or table vouches for is corruption, as a short `get_range` is (SPEC §10.1).

## Consequences

- The open of the 200k index reads about 4.2 MB instead of 84 MB; the finding estimates 35 ms read-write and
  read-only (§6). The read-write open's RSS no longer holds every frame.
- The first query after a cold open reads its blocks from the disk (about 51 on the 200k index, finding §6) where it
  read them from memory. That is cost moved, not removed: measured in the leaf's write-up.
- **Damage moves from the open to verification** only where no read looks: a frame's `frame_seq`, padding, CRC and
  `reserved` word, the segment's padding. Damage a read interprets is found by the read, as the inner checksums
  found it before: at the open for the footer, tables, raw sections and the first record blocks; at the first read of
  a block; at the first use of an FST.
- The writer never reads back what it appends (a flush's and a merge's segment are opened from memory). A frame
  damaged on its way to the disk was found by the next open's frame CRC; now by the first read of the damaged block or
  FST, by `verify`, or by a compaction.
- A segment holds a file handle. On Unix the old file of a compaction stays readable through it after the rename; on
  Windows the standard library opens files with `FILE_SHARE_DELETE`, so the rename over it succeeds (SPEC §4.6, §4.7).
- The `database_open` fuzz target fixed frame CRCs; its edits now reach the inner checks without needing that.
- Where locks belong to the process (`!locks_per_handle`: Linux NFS, some FUSE and CIFS mounts, ADR-0019), a writer
  reads whole frames (decision 4) and keeps the old open's cost; its read-only handles read by ranges.

## Alternatives considered

- **The frame CRC at the first read of the segment**: reading the whole frame then moves 160–230 ms into the first
  query. Rejected by the user.
- **Keep the frame CRC at open**: area 2's exit cannot be met; rejected by the user.
- **Read back and check each new frame at commit, or check every frame after an unclean stop**: offered, not chosen;
  the inner checksums report damage a read meets, and `verify` the rest.
- **A non-zero `flags` read whole with its CRC instead of corruption**: keeps SPEC §4.4's permission for a compressed
  Segment frame, which no writer uses; not chosen.

## Amendment (2026-12-06, ROADMAP 15.2.49): the read path asks for its blocks ahead

Decision 4 left every block to the read that decodes it. Measured on the 200k comparison index
(`docs/perf/2026-12-06-first-pass-reads.md`): the first query after a cold open took 34.6 ms read-write and 35.7 ms
read-only against 22.4 and 22.8 warm, its 51 blocks read one after another; the comparison harness's cold `term` row,
replayed by the finding's driver, read 1.06 / 6.98 ms (p50 / p99), 279 of its 310 ms inside a read. The kernel reads
ahead on these positioned reads only where the neighbours of a read are already in the page cache (a fifth of that
row's block reads; half of the `and` row's, the finding's §9.4). A cold term query is three stages, each serial: the term's `TermInfo` block in
every segment, the first blocks of its lists, two `IdList` blocks per hit.

**Decision** (the user's, 2026-12-06: options A and B of the finding's §6; not C, D or E).

1. **A hint, not a read of its own.** `SegmentRanges::advise(range)` asks for bytes the segment is about to read; the
   database's implementation passes it to the file handle its ranges are read through
   (`persia_storage::container::FrameRanges::advise`, `posix_fadvise(WILLNEED)` on Linux and Android, ADR-0021
   amended), which fills the page cache a `pread` and the mapping both read. It is a provided method that does
   nothing: a segment held in memory, a `SimFile` and every other platform read as before. A hint has no effect on
   results or errors (SPEC §10.6). It ignores its own failures, and it never runs a check the search would not run at
   that point: a hint for a segment whose FST is not checked yet (ADR-0072) is not given, since finding a term's
   record needs the FST. So the order in which errors are reported is the one it was (SPEC §7.3). Reads asked for may
   still be in flight when a search stops at its deadline or is cancelled; they finish in the kernel. One hint reads:
   the page's (below) reads its hits' record ends, which the page's read is about to read, to find the blocks of the
   ids; it checks them as that read does and asks for no more than a valid id's blocks. The kernel may read less
   than a hint names: Linux cuts one call to the larger of the device's I/O size and its read-ahead window (4 MiB on
   the measured disk), and the read that follows reads the rest as it always did.
2. **What a search asks for (A)**, only after one of a search's own reads missed the block cache. A thread counts
   the blocks its own reads fetch from a segment's source because the block cache did not hold them
   (`segment::thread_source_reads`; the caches that keep blocks only; counted where the source is read, outside
   the cache's lookup, since 2026-12-07: see the last of the accepted costs), and a search reads the
   count around its planning, each of its views and its page, on the thread that runs each: the misses of a merge,
   of a document read, of another collection or database under the same cache, and of the open are not a search's
   and arm nothing. A search that missed tells its snapshot's statistics (`SegmentStatistics::note_missed`); the
   next plan made from them hears it once (`StatisticsProvider::take_missed`). A search made while every read finds
   its block cached pays loads of three flags (two of the statistics, one of the plan) and of its thread's counter,
   and writes to no shared line. A block cache of capacity 0 misses at every read by construction, which says
   nothing about the disk: its reads are not counted, and its searches ask for nothing (an open still asks).
   - at a term's lookup by the statistics (once per term and snapshot), in the segments whose `TermDict` is checked:
     the term's `TermInfo` block in every segment before the first is read, when the plan heard that a search of the
     snapshot missed since the plan before it (the searches are reading from the disk); otherwise in the later
     segments, at the lookup's first read that misses;
   - before a plan's views run, once per plan, when the plan heard of such a miss or its own planning missed: per
     view, the first blocks of the lists its matcher opens. A word walked from its start and scored (a lone word, a
     disjunction's clause, a lone required clause with or without optional clauses beside it): its `Skip` entries (at
     most 16 KiB of them), `Postings` and `Freqs`. A conjunction: `Skip` and `Postings` of its cheapest word in that
     segment, and of the others, of its optional clauses and of its exclusions their `Skip` entries (the `Postings`
     of a list too short to have any); nothing for a segment that lacks a required word. A phrase: `Skip`,
     `Postings`, `Freqs` and `Positions` of each term. And the `Norms` of each scored `text` field, once, whole,
     when they are at most 64 blocks. The pass is not interrupted (SPEC §7.3): calls that do not wait, a few per
     term and segment;
   - before the page's documents are read (projection `none`), when the lists were asked for or a view's read
     missed: the `IdList` blocks holding the hits' record ends, then, those read, the blocks holding the ids.

   A search planned right after one that read from the disk asks once more for what it does not read: the lists of
   a view whose matcher a threshold prunes are never cached, so they are asked for again (pages already in the page
   cache: a system call each). The search after one that read nothing asks for nothing.
3. **What an open asks for (B)**: every live segment frame's header and footer tail before the first segment is
   opened; then, per segment, once its footer is read, every block table's tail and every raw section; then, the
   tables read, the record arrays' blocks the open checks. A segment no longer than the open's first read (4 096
   bytes) asks for nothing of its own: that read is all of it, and the database's open has asked for it (its frame
   header and its payload). The read-only open keeps its mapping: the hints fill the page
   cache it reads, and stop the 128 KiB the kernel reads around each fault.
4. **Not chosen**: reading the read-only open's kept ranges by `pread` (34.7 ms against 25.7 with the hints, 4 MB of
   heap per handle, a warm open twice as long); a miss reading its aligned 128 KiB group (the cold `term` p50 0.17 ms
   but its p99 8.7); coalescing multi-block reads (1 419 runs for 1 425 blocks).

**Accepted costs.** The numbers the decision was taken on are the finding's prototype (§5); beside each, what the
implementation measured (the finding's §9, code `10aa49f0`, the same index and machine).
- **Read-only, the hints replace the mapping's read-around, deliberately.** A cold pass over a mapped index was
  living on the 128 KiB the kernel reads around every fault. With exact hints the prototype's read-only cold `term`
  row went from 0.16 to 0.62 ms at p50 and the pass's total (`term`, `and`, `phrase`) from 259.5 to 304.4 ms (+17 %),
  while its p99 went from 7.4 to 2.9 ms and the first query from 36.1 to 24.7 ms. The user chose exact hints in both
  modes: one read path, the same tails, and the query a user waits for after an open is the first one. This is a
  decision, not a regression that went unseen. **Measured**: `term` 0.158 / 7.418 → 0.690 / 2.762 ms, `and` 0.130 /
  0.387 → 0.233 / 1.671, `phrase` 0.176 / 2.730 → 0.355 / 2.018, the three rows' total 257.7 → 331.3 ms (+29 %); the
  first query 36.06 → 28.80 ms; the read-only cold open 45.05 → 24.15 ms.
  **Accepted at the measured figure** (the owner's decision, 2026-12-07, on #169): +29 % on the three rows of the
  read-only cold pass, where the decision was taken on the prototype's +17 %, for the same reasons: one read
  path in both modes, the tails (`term` p99 7.4 → 2.8 ms), and the first query and the open, which are what a
  user waits for after opening a database read-only.
- **The same trade read-write, found while implementing**: the kernel reads ahead on a positioned read whose
  neighbours are cached, and a hinted read never starts that. A dense cold row lived on it: the harness's cold `and`
  row reads 0.284 / 1.323 and 0.291 / 1.320 ms against the base's 0.198 / 1.642 and 0.200 / 1.714 (p50 +44 %, p99
  −21 % over the two runs of each side; `term` 0.603 / 2.315 and 0.603 / 2.277 against 0.924 / 6.011 and 0.915 /
  6.051). The decision's table had this row at "0.20 → 0.33 in the prototype", put down to over-asking; the cause is
  this one. A rule that leaves a block to the kernel when the block before it is cached gives the row back and
  takes half of `term`'s gain: not adopted (ROADMAP 15.2.53).
  The small cold `overconstrained/exact` row shows the same at its tail: p99 0.328 and 0.322 ms against 0.243 and
  0.230, its median level (0.061 and 0.063 against 0.062 and 0.064). **Accepted for now** (the owner's decision,
  2026-12-07, on #169): the cold `and` median (0.198 → 0.284 ms in the first run of each side) and that p99 stay
  as measured, against `and`'s p99 (1.64 → 1.32 ms) and the `term` row (0.92 / 6.0 → 0.60 / 2.3 ms). Getting the
  medians back without giving the tails away is ROADMAP 15.2.57; 15.2.53 looks for the rule.
- **The first pass over a warm page cache** (the block cache empty, the file in memory): a hint for pages already
  resident is a system call per block's first read, +8 % on that pass's `term` row in the prototype. Accepted and
  measured in this leaf; no "reads are fast" gate and no `preadv2(RWF_NOWAIT)` for now. **Measured**: +7.4 %
  read-write and +7.2 % read-only on `term`, +5 % on `and`, +4.5 % on `phrase`.
- **A warm open**: about 115 hints, +0.15 ms read-only and +0.21 ms read-write in the prototype. **Measured**: +0.08
  and +0.09 ms; +1.4 % on criterion's `read_only/reopen_13_segments` under aligned rebuilds (ROADMAP 15.2.55).
- **The first query's `TermInfo` reads stay serial**: no FST is checked yet when it looks its term up (decision 1).
  **Measured**: the first query reads 27.4 ms read-write (the prototype, which checked every FST before the first
  read, read 28.0); 4.6 ms of it are still the disk.
- **Not a cost of the decision, found while measuring it**: the warm `sorted` row reads 2.4 to 2.8 % slower at its
  median at the implementation's commit, 1.0 to 1.7 % with every function aligned, on the same instructions (the
  finding's §9.2): no hint is asked for on that path. The per-thread miss count of decision 2 changed what the
  compiler inlines around the block cache's lookup; counting in a cold function was measured and reverted, it
  moved the cost between builds and rows (§9.7). ROADMAP 15.2.56.
  **Amended 2026-12-07 (ROADMAP 15.2.56, after #169)**: the count left the lookup. A block read from a ranged
  segment's source counts, in a function that is never inlined, when the cache that missed keeps blocks;
  `BlockCache::get_item` is the code it was before this amendment. One case changes: a miss on a segment held in
  memory (a flush's or a merge's new segment) no longer counts, where it used to ask for the blocks of its
  snapshot's ranged segments; such a miss says nothing about the disk. Measured (the finding's §9.8, on a machine in
  use): the driver's warm `sorted` row is level as built (−1.2 % read-write, +0.3 % read-only over 20 rounds) and
  with every function aligned (0.0 %, +0.7 %). The comparison harness still read the row at 0.179 ms in two
  eligible head runs whose base runs stopped, disturbed, and at 0.184 and 0.180 against 0.174 and 0.172 in a
  same-session A/B that is not eligible. **The harness verdict is open**, and ROADMAP 15.2.49 and 15.2.56 with
  it, until eligible runs on an idle machine show no warm slowdown.
  **The eligible runs** (the finding's §9.9: one idle session, the code before #169, main and this change at
  `6eafc17`, two runs each, all six eligible): warm `sorted` p50 0.169 and 0.168 ms before #169, 0.175 and 0.176
  at main, 0.176 and 0.180 with the count out of the lookup. Level with main, still 4 to 7 % slower than before
  #169: the leaves stay open. The adapter's profile: the same instructions (0.2 % fewer), 5 % more cycles; the
  lookup is still compiled as a function of its own there, though its source is the old one, and `top_sorted`
  and `Postings::advance` cost 21 and 45 % more at the head (17 and 14 % at main). What decides is the compiler's inlining of the lookup into its
  callers, not the count's place. A source read also counts only once it has its bytes (a failed read fetched
  no block).
  **Amended 2026-12-08 (ROADMAP 15.2.56, after #171; measured 2026-12-07)**: `BlockCache::get_item` is two
  functions. Its hit (the test of the capacity, the lock, `State::touch`, the count of a hit, the return) is
  inlined into every caller (`#[inline(always)]`, `BlockCache::get` with it); its miss is `BlockCache::miss`, cold
  and never inlined. No behaviour changes. Measured (the finding's §9.10: the code before #169, main and this
  change at `afd3eba`; the comparison harness in one idle session, two eligible runs each, the rest in the five
  sessions of that day): warm
  `sorted` p50 0.170 and 0.171 ms before #169, 0.179 and 0.180 at main, 0.167 and 0.169 with the split; the
  driver's rounds −2.9 and −2.5 % as built; the adapter level with the code before #169 on the same instructions
  (main +4.4 % cycles). With every function aligned the builds disagree: the driver reads +0.54 and +0.47 % over
  20 rounds, −0.12 and −0.20 % over 20 more taken after those were seen, and 0.00 and +0.16 % over the 40; the
  adapter takes 14 % more cycles than the old code's; and criterion reads `and` +11.4 % and `sorted` +10.6 % at the
  mean of six runs a side. So the sentence above, that the compiler's inlining of the lookup is what decides, is
  not all of it: with the hit inlined the row's cost still follows where the code falls. The hash map's `get` is
  also still compiled as a function of its own, under `State::touch`. ROADMAP 15.2.56 and 15.2.49 stay open on
  this, and `State::touch` is left to the compiler (decided on #172, 2026-12-08): the variant that inlines it too
  takes the hash map's `get` out of the hit, and its aligned driver reads 1.5 and 1.6 % slower than the code before
  #169.
