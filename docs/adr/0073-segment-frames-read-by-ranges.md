# ADR-0073: A committed segment frame is read by ranges; its frame CRC is checked by verification

- Status: proposed
- Date: 2026-12-06
- Related: SPEC §4.4, §4.7, §5.1, §5.2, §5.3, §8.6, §8.7.1, §10.1, §10.6; ROADMAP 15.2.43, 15.2.13; amends ADR-0017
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
