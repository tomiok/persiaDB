# Finding: an open that reads footers, block tables and FSTs instead of whole frames (ROADMAP 15.2.43, phase 1)

Status: 2026-12-06, investigation only, no `src` change. Code: `origin/main` `9c0dfa1` (#166 merged). The 15.2.8 machine
(AMD Ryzen 5 3600, Linux 7.0.0-31-generic, rustc 1.99.0, the index on ext4 on a Crucial BX500 SATA SSD, `read_ahead_kb`
128, `max_sectors_kb` 4096). Internal, not publishable (BENCHMARKS.md §1, §12). Every number names its run, record or
file under `docs/perf/data/2026-12-06-open-without-frames/`, whose `README.md` names each file. Index: #165's base-shape
200k index (84 250 720 bytes, 6 segments, SHA-256 `b7f398a2…6f51`), copied to a scratch directory and checked by size
and SHA-256 before and after every run. The machine read governor `performance` on all 12 CPUs, `perf_event_paranoid` 1
and `kptr_restrict` 1 before and after every run, never changed (`machine-state.log`, 12 reads, 02:10:29 to 02:23:56).

**In one paragraph.** At `9c0dfa1` a cold `Db::open` of the 200k index takes **161.9 ms** read-write and **230.0 ms**
read-only (run `t43a`, medians of 15). 98.5 % of it is reading every segment frame whole for its frame CRC: 159.1 ms
read-write, 227.0 ms read-only (§2). The read-only open is slower because it reads the same 82 MB through 840 page
faults of about 98 KiB each, where the writer issues 32 reads of about 2.5 MiB (§3). An audit of every byte of a
Segment and TombstoneSidecar frame (§4) finds that the inner checksums cover every byte a read uses but one field:
the frame header's `flags` (bit0 selects decompression), which no writer ever sets for these kinds and which an open
can require to be zero. A throwaway prototype that runs the real container recovery and then reads only each
segment's frame header, footer, block tables, FSTs and the two record-array blocks the open checks, every inner
checksum verified and the frame CRC not, opens in **33.9 ms** cold (read-write and read-only by `pread`), **23.3 ms**
when it first asks the kernel to read those ranges ahead, and 44.4 ms read-only through the mapping (§5). Area 2's
50 ms exit is reachable in both modes, by an estimated 15 to 26 ms; the cost moves partly to the first query, which
would read about 51 blocks from the disk that it now reads from memory (§6). Moving the frame CRC off the open is
the SPEC decision of §7.

## 1. Method

- **Driver** (`scripts/cold_open43.rs.txt`): 15.2.45's `cold_open` (open as benches/compare's `open_cold` does, then the
  harness's first query `dimensions`), plus the partition's read counters (`/sys/block/sda/sda2/stat`: requests,
  merges, sectors, ms reading) around the open, so each open reports how many read requests reached the disk and their
  size. Built as an untracked example of `persia` in a worktree at `9c0dfa1` (`scripts/build-drivers.sh`, SHA-256 in
  `build/binaries.sha256`).
- **Step times**: the same driver against a worktree of `9c0dfa1` with #165's spans (`scripts/instr43.diff`: #165's
  `instr-after.diff` with its two conflicts resolved for 15.2.45's `read_at`, which now reserves and then `pread`s into
  the spare capacity: the spans are `X read_at reserve` and `X read_at pread`, the latter including the page faults of
  the fresh buffer). The instrumented open read 161.4 / 229.2 ms against the plain driver's 161.9 / 230.0 (`t43a`), so
  the spans cost nothing measurable.
- **Eviction, verified**: before each cold open, `fdatasync` + `posix_fadvise(POSIX_FADV_DONTNEED)` (#165's `pcache`, no
  sudo), then `mincore` over the whole file. **Every cold open of `t43a`, `t43b`, `t43c-stats` and the four perf
  records read 0 of 20 570 pages resident before it** (`resident_before` in `runs/*.jsonl`, `perf/*.resident`); the run
  script stops otherwise.
- **Runs** (`scripts/run-cold43.sh`; one process per open, the order rotating each iteration, then 5 warm opens each,
  after a quiet wait: 1-minute load under 1.0, no cargo or rustc):
  - `t43a` (02:20:22 to 02:20:53): 15 iterations of eight sides, today's driver read-write and read-only (`head-*`), its
    instrumented copy (`instr-*`) and four prototype variants (§5).
  - `t43b` (02:23:17 to 02:23:35): 15 iterations of `head-rw` and four prototype variants, the `--willneed` ones new.
  - `t43c-stats` (02:23:54 to 02:23:56, context): 3 cold opens per mode by a variant of the driver that prints the
    database's block-cache counters after the first query (`scripts/cold_open43-stats.rs.txt`).
- **Disturbance**: a machine-wide stall hit iteration 14 of `t43a` (`instr-ro` 10 282 ms, `lazy-rw` 1 897 ms) and
  iterations 13 and 14 of `t43b` (every side: `head-rw` 673 ms, `lazy-rw` 2 943 ms, the `--willneed` sides 278–450 ms).
  The medians stand with them; the min–max columns show them.
- **Records**: `perf record -e cycles -F 20000 --call-graph fp` of 10 cold opens each, each after a verified eviction and
  followed by the first query, two per mode (`perf/cold-{rw,ro}-r{1,2}`, `scripts/rec43.sh`), with a frame-pointer
  build of the driver (`-C force-frame-pointers=yes`, line tables). Stacks folded with `inferno-collapse-perf` and
  split by `scripts/split43.awk` (#165's, with 15.2.45's read path and this build's short symbol names). Kernel frames
  are unresolved (`kptr_restrict` 1), so a kernel sample counts under its user-space caller. The `.data` and `.folded`
  files (3.4–4.0 MB folded) are not committed.

## 2. The cold open today, by step (`runs/steps-instr-*-cold.tsv`, from `t43a`)

| Step, read-write cold (median of 15) | ms |
|---|--:|
| facade before the engine (stat, block cache, parents, exists, options) | 0.07 |
| container: path, lock, superblock, manifest frame check, `wal_start..log_end`, tail, `fdatasync` | 0.86 |
| manifest read and decode, collections, `ContainerObjects` | 0.08 |
| **segment frames, 6 (`objects.get_range`)** | **159.07** |
| of which `pread` into reserved capacity, 15 calls, with the buffer's page faults | 146.01 |
| of which frame CRC (`Frame::decode`), 7 frames (6 segments, the manifest) | 13.35 |
| of which the buffer's reservation | 0.07 |
| segment open without the FSTs (footer, presence, block tables, raw CRCs, 12 record blocks) | 1.08 |
| WAL, pack, facade after the engine | 0.17 |
| `Db::open_at` (instrumented) / the plain driver's open (`head-rw`) | 161.39 / 161.87 |

| Step, read-only cold (median of 15) | ms |
|---|--:|
| reader lease (two container opens) | 0.82 |
| container open, map, registry, manifest, collections | 0.10 |
| **segment frames, 6: frame CRC over the mapping, which faults every page in** | **227.03** |
| segment open without the FSTs | 1.09 |
| pack, lease, facade | 0.04 |
| `Db::open_at` (instrumented) / the plain driver's open (`head-ro`) | 229.18 / 230.03 |

The perf records agree (`perf/cold-*-r*.split.txt`, shares of the cycles inside `Db::open_at`):

| Bucket | rw r1 | rw r2 | ro r1 | ro r2 |
|---|--:|--:|--:|--:|
| frame `pread` (kernel copy, readahead, page faults of the buffer) | 73.77 % | 73.15 % | — | — |
| frame CRC (ro: with the mapping's page faults) | 23.65 % | 24.25 % | 96.49 % | 96.56 % |
| section, table and block CRCs in `Segment::open` | 1.15 % | 1.17 % | 1.42 % | 1.40 % |
| the rest of `Segment::open` | 0.58 % | 0.57 % | 0.88 % | 0.87 % |
| container open, the rest of the open | 0.83 % | 0.83 % | 1.21 % | 1.16 % |
| open cycles per record (10 opens) | 3.22 G | 3.20 G | 1.94 G | 1.97 G |

About 320 M cycles per read-write open is roughly 76 ms of CPU of its 162 ms; a read-only open's 194 M cycles are
about 46 ms of its 230. The rest is waiting for the disk. The first query, which now pays the body `TermDict` check
(ADR-0072, 15.2.44), is 23.4 ms after the read-write open and 22.9 after the read-only one (`t43a`), the same warm.

`t45b` (#166) read 172.1 ms read-write and 243.9 ms read-only for the same code (`677ceed6` and `9c0dfa1` have the
same tree). This session's index copy and binaries read 10–14 ms less in both modes; the comparisons below are within
one run.

## 3. Why the read-only open is slower (`runs/t43a-table.json`)

| `t43a`, cold, medians | read-write | read-only |
|---|--:|--:|
| open, ms (min–max) | 161.9 (161.0–174.2) | 230.0 (227.3–286.1) |
| read requests to the disk | 32 | 840 |
| KiB read | 82 280 | 82 280 |
| KiB per request | 2 571 | 98 |
| major page faults | 0 | 239 |
| minor page faults | 20 697 | 1 298 |
| warm open, ms | 61.9 | 16.5 |

Both opens read the whole file. The writer reads each frame with one `pread` of up to 47 MB, which reaches the disk
as 32 requests of 2.5 MiB on average (`max_sectors_kb` is 4 MiB). The read-only open maps the file and
lets the frame CRC touch each page; a fault reads around it with the 128 KiB readahead window: 840 requests of about
98 KiB, each one waited for by the faulting CRC loop before it goes on (239 major faults). The same 82 MB take
68 ms longer that way. Warm, the read-only open is the faster one (16.5 against 61.9 ms): no copy, no buffer page
faults. So the gap is the I/O pattern of reading whole frames through a mapping, and it disappears with the whole-frame
read (§5): read through the mapping or by `pread`, an open that reads 4.6 to 5.9 MB costs 23 to 44 ms in either mode.

## 4. What the inner checksums cover (`audit/coverage-workflow.json`)

The leaf states that the inner checksums cover every byte a read uses. A read-only audit checked it byte by byte: five
readers, one per region (frame envelope, footer and locator, block-framed sections, raw sections, sidecars and other
frames), each row and gap then checked by an independent reader told to refute it (73 checks: 8 refuted in detail, none
in conclusion), then a completeness pass. I re-read the code behind the gaps. Line numbers are at `9c0dfa1`.

### 4.1 Segment frame, region by region

| Bytes | Covered by | Checked by | When |
|---|---|---|---|
| frame magic (0..4) | an exact value (outside the frame CRC even today) | `persia-format/src/frame.rs:276` | open |
| frame `kind` (4) | equality with the kind the (CRC-checked) manifest's location implies | `persia-engine/src/db/objects.rs:194` | open |
| frame `flags` (5..8) | **the frame CRC only** (§4.3) | `frame.rs:569`; used at `frame.rs:584`, `:595` | open |
| frame `payload_len` (8..16) | equality: total length = location `len` and payload = entry `size` (both from the manifest) | `objects.rs:194`, `:197-198`; bounds `container.rs:1012` | open |
| frame `frame_seq` (16..24), below `wal_start` | the frame CRC only; **no read uses it** | `frame.rs:569` | open |
| segment locator (last 8 bytes) | magic: exact value; `footer_len`: bounds and alignment, then the footer CRC lands on it | `segment/read/footer.rs:162`, `:170-174` | open |
| footer (fixed fields, field stats, section table, ids) | footer CRC32C over every footer byte before it | `footer.rs:175-183`, then structural checks `:240-288`, `:315-363` | open |
| block-framed section: block table | table CRC over bytes `0..8n+20`; the blocks tile `0..table_start` exactly | `persia-format/src/block.rs:462-465`, `:477-478`, `:851-869` | open (`validate_tables`, `read.rs:215`) |
| block-framed section: each block, header and payload | block CRC over bytes `4..block_end`, its range from the table, before any field is read | `block.rs:572-581`, then `:584-606` | the block's first read (cached after, SPEC §10.6); the first `DocStore` and `IdList` block at open (`store.rs:20`) |
| raw section (`TermDict`, `IdMap`): payload | raw CRC32C over exactly the payload | `segment/read.rs:950-971` (`raw_payload`) | open; structure and values at first use (`read.rs:858-925`, ADR-0072) |
| padding between sections and before the footer (0..7 bytes each) | a zero check only; **no read uses it** | `footer.rs:345`, `:354`, `:363`, `:401-406` | open (needs those bytes) |
| frame padding after the payload (0..7) | the frame CRC and a zero check; **no read uses it** | `frame.rs:582` | open |
| frame CRC, reserved (last 8 bytes) | the CRC itself; `reserved` a zero check (outside the CRC even today); **no read uses them** | `frame.rs:569-573`, `:583` | open |

Every path into block-framed bytes goes through `Stream` (`segment/read/stream.rs:21`, whose `BlockReader` is private)
and so through a block CRC: term infos (`terms.rs:121`), postings, freqs and skips (`postings.rs:657`, `:755`, `:1171`,
`:1188`), norms and columns (`columns.rs:54–442`, `:1307`), record arrays (`store.rs:20–69`). Every FST use goes through
the checked map (`read.rs:858-863`): term lookups, prefix, fuzzy and range automata (`terms.rs:237`, `:280`, `:344`),
`docid_of` (`read.rs:558`), a merge's postings copy (`merge/merger.rs:429-430`), `verify`. No read slices
`source.as_slice()` outside a section or the footer: the only other use is its length, in `check_id_values`
(`read.rs:921`).

### 4.2 TombstoneSidecar frames and the rest

- A sidecar's payload ends in its own CRC32C over every byte before it (SPEC §8.3; `tombstone.rs:213-231`), then its
  ids and counts are checked against the manifest entry (`db/recovery.rs:501-510`). Its envelope is as in §4.1. Sidecars
  are a few hundred bytes and read whole: dropping their frame CRC saves nothing measurable.
- The Manifest frame and the `WalChunk` frames of `wal_start..log_end` and after `log_end` are read whole and checked by
  the container's own scans (`container.rs:1290`, `:1320`, `:530`); they are not segment frames and stay as they are.
- A precedent: the blob pack already opens on frame headers alone. Its recovery reads each `BlobChunk` frame's 24-byte
  header (`persia-blob/src/pack/store/recover.rs:244`), and the frame and chunk CRCs are checked when the chunk is read.

### 4.3 What only the frame CRC covers

1. **`flags` (frame bytes 5..8), used by reads.** Bit0 selects the decompression path (`frame.rs:595`, `:689`), and an
   unknown bit makes the frame unsupported instead of corrupt (`frame.rs:584`). No writer ever stores a Segment or
   TombstoneSidecar frame compressed: every append passes `Compression::None` (`db.rs:1433`, `:1650`,
   `merging.rs:598`, `:603`), compaction copies `flags` as they are (`container.rs:1490`), and the streaming encoder
   writes 0 (`frame.rs:420`); SPEC §4.4 still allows it. A range reader must read the header anyway (magic, kind,
   `payload_len`), so it can require `flags == 0` for a Segment frame and treat anything else as a frame it cannot
   read by ranges: corrupt, or read whole with its CRC (§7). A flipped bit is then found at open either way, and no
   byte a read uses is left to the frame CRC. **Not a format change** in either form.
2. **Bytes no read uses**: `frame_seq` of a frame below `wal_start`, the frame's padding, CRC and `reserved` word, and the
   segment's padding between sections. Today the open reads them (the frame CRC; the zero checks of `footer.rs:401-406`
   and `frame.rs:582-583`). An open that reads ranges would not, so they become `persia verify`'s.

### 4.4 What else changes for `verify`, a flush and a merge

- `Segment::verify` (`segment/read/verify.rs:79-134`) does not re-run `footer::parse` or the padding check, and
  `ReadOnlyDatabase::verify` (`db/verify.rs:79`) relies on the open for the frame check. A `verify` that is to find a
  frame damaged behind its inner checksums must read each segment frame whole and check it, and check the padding.
  `footer.rs:401-405` passes a range it does not hold (`unwrap_or_default`), which a range-reading footer parse must
  not inherit.
- The writer never reads back what it appends: a flush's and a merge's segments are opened from the bytes in memory
  (`db.rs:1543-1545`, `merging.rs:555`). A frame damaged on its way to the disk is found today at the next open by its
  frame CRC; after the change, at the first read of the damaged block or FST, or by `verify` or a compaction (which
  streams every frame through its CRC, `container.rs:1490`).
- A merge copies rows only after their block CRC and a decode (`merger.rs:355`, `:373`) and checks every input FST
  first (`merger.rs:274-282`), so it cannot copy damage a read would find into a new frame with a fresh CRC.

**Conclusion**: the claim holds, with the `flags` field as the one exception, closed by a header check at open. No
format change is needed.

## 5. The prototype: footers, tables and FSTs by range (`scripts/lazy_open.rs.txt`, `lazy_open2.rs.txt`)

A throwaway example of `persia-engine` (never committed as code), built like the driver:
- the real `Container::open` (header, slots, manifest frame, `wal_start..log_end`, tail scan, and for a writer the lock
  and `fdatasync`), then the manifest read and decoded as the engine does;
- per segment, through a second handle: the frame header (24 bytes: magic, kind 2, `flags` 0, `payload_len` against the
  entry, the length against the location), the payload's last 4 096 bytes (the footer, its CRC, the section table),
  each block-framed section's last 4 096 bytes (its table, re-read when longer; its CRC), each raw section whole (its
  CRC; the payload kept for the FST's first use), and the first block of `DocStore` and `IdList` (their CRCs);
- variants: `pread`, or slices of one read-only mapping of `12288..log_end` (`--mmap`); with each frame's 8-byte trailer
  read with the footer (`--trailer`); and `--willneed` (`lazy_open2`), which first asks the kernel to read every frame
  header and footer tail (`posix_fadvise(POSIX_FADV_WILLNEED)`), then each segment's sections once its footer is read.

Not in it: the schema hash and footer field checks, presence, the record arrays' shape beyond the block CRC, the
`DocStore` block's zstd decode, the facade. That is CPU on bytes already read: 1.08 ms for all six segments' open
without the FSTs in §2, of which the raw CRCs (0.56 ms) and the record blocks' CRCs are in the prototype.

On the 200k index it reads 6 segments, 108 sections: 134 reads, 4 182 433 bytes, of which 3 673 492 are FST payloads
kept (2 block tables longer than 4 096 bytes are read twice).

| Cold, medians of 15 (min–max) | open, ms | disk requests | KiB | KiB per request | run |
|---|--:|--:|--:|--:|---|
| today's driver, read-write | 161.9 (161.0–174.2) | 32 | 82 280 | 2 571 | `t43a` |
| today's driver, read-only | 230.0 (227.3–286.1) | 840 | 82 280 | 98 | `t43a` |
| prototype, read-write, `pread` | **33.9** (33.4–1 896.8) | 107 | 5 920 | 55 | `t43a` |
| prototype, read-write, `pread`, with each frame's trailer | 33.9 (33.3–35.1) | 107 | 5 920 | 55 | `t43a` |
| prototype, read-only, `pread` | **33.8** (33.5–34.0) | 107 | 5 920 | 55 | `t43a` |
| prototype, read-only, the mapping | 44.4 (43.9–60.2) | 107 | 10 780 | 101 | `t43a` |
| today's driver, read-write | 161.4 (161.2–673.3) | 32 | 82 280 | 2 571 | `t43b` |
| prototype, read-write, `pread` (`lazy_open`, again) | 33.7 (33.4–2 942.9) | 107 | 5 920 | 55 | `t43b` |
| prototype (`lazy_open2`), read-write, `pread` | 33.9 (33.3–2 971.1) | 107 | 5 920 | 55 | `t43b` |
| prototype, read-write, `--willneed` | **23.3** (23.0–410.0) | 114 | 4 636 | 41 | `t43b` |
| prototype, read-only, `--willneed` | **23.3** (23.0–337.1) | 114 | 4 636 | 41 | `t43b` |

Warm, the prototype opens in 4.2–4.5 ms by `pread` and 3.0 ms through the mapping (`t43a`, `t43b`).

- **The serial reads are disk latency**: 107 requests in 33.9 ms, about 0.32 ms each, one at a time. Asking for the
  ranges ahead lets the disk work on several at once and takes 10.5 ms off. The same could come from reading a
  segment's metadata in fewer, larger ranges; neither is a check.
- **The frame trailer costs nothing** read with the footer (the same request): an open could check `reserved` there.
  Its CRC cannot be checked without the whole frame.
- **The mapping is the slowest way** to read these ranges (44.4 ms): each fault reads 128 KiB around a page it touches,
  10.8 MB for 4.2 MB used, waited for one by one. A read-only open would read its footers, tables and FSTs by `pread`
  (or advise the mapping) and map for the blocks.

## 6. What a real open would cost, and what moves to the first query

**Estimate** (the prototype's medians plus §2's steps it leaves out: facade, collections, pack and thread about 0.3 ms;
the segment open's CPU beyond the CRCs about 0.5 ms; for a read-only open the reader lease 0.82 ms):

| Cold open, 200k index (estimate) | serial reads | reads asked ahead |
|---|--:|--:|
| read-write | about 34.7 ms | about 24.1 ms |
| read-only, by `pread` | about 35.4 ms | about 24.9 ms |
| read-only, through the mapping | about 45.9 ms | — |

So **50 ms is reachable in both modes**, by about 15 ms with plain serial reads and about 25 ms with the ranges asked
ahead; through the mapping, the read-only open would sit at about 46 ms, too close to rely on. The compare harness's
cold-open row read 165–168 ms when the driver read 172 (#166), so the harness should land near the driver.

**The first query pays for the blocks.** Today the open leaves every byte in memory, so the first query decodes its
blocks from RAM. After a cold open the first query misses the block cache 51 times (63 misses with the open's 12 record
blocks, 1.0 MB decoded, `runs/t43c-stats.jsonl`, context). Read from the disk one at a time at the prototype's 0.32 ms
per request, that is up to about 16 ms more on today's 22.9 ms (an upper bound: neighbouring blocks share requests, and
the kernel's readahead may cover some); and the rest of the index is read only when queries need it. The RSS of a
read-write open also drops: today it keeps every frame (about 84 MB) in buffers.

**What remains** after such an open, read-write, serial: 0.9 ms of container recovery (`fdatasync` 0.14), 0.3 ms of
facade and collections, about 33 ms of reading 4.2 MB of footers, tables and FSTs (the FSTs are 88 % of it), 0.6 ms of
CRCs over them, about 0.5 ms of footer and record-array checks.

## 7. The decision this needs (for the user, before any code)

SPEC requires the whole-frame check at open: §8.7.1 ("each frame location names a valid frame of the right kind … and
exactly that length"), §4.4's validation (the CRC is part of valid; "nothing else in the header is trusted until the
whole frame passes"), §4.7 ("the frame is validated on every read"), §10.1 ("Every read checks that the frame is of
the kind and length the location gives"), ADR-0017 decision 4 and ADR-0029 decisions 7 and 8. The questions, the
options and a recommendation went to the user with this finding. **The user decided (2026-12-06)**, each time the
recommended option: the frame CRC of a committed Segment frame moves to verification only; at the open, §8.7.1 becomes
the frame header against the manifest entry (magic, kind, `flags` 0, `payload_len` equal to the entry's `size`) and
the inner checks of §5; crash recovery (§4.5.1, §8.6) is unchanged. SPEC amendment and ADR-0073.

## 8. What phase 1 asked

| Item | Where |
|---|---|
| The cold open split by step, read-write and read-only, with a frame-pointer record and the driver, eviction verified | §2 (`t43a`, `perf/`), §1 |
| Why the read-only open is slower | §3: 840 page-fault reads of 98 KiB against 32 reads of 2.5 MiB |
| The inner checksums against every byte a read uses, as a table; what only the frame CRC covers | §4.1–§4.3: `flags` (used; closed by a header check), `frame_seq`, frame padding and trailer, segment padding (unused) |
| The cost of an open that reads footers, tables and FSTs by range | §5 (prototype), §6 (estimate: 50 ms reachable read-write and read-only; the first query reads about 51 blocks from the disk) |

## 9. Phase 2: the open by ranges, measured (ADR-0073)

The implementation follows §7's decision: commits `8e7b914` (format), `845dced` (storage), `37e5c8c` (engine), the
review fix-up `393412b`, the test-writer's tests `b2f4f69` and `f3b3e04`. Code measured: `f3b3e04`; base `9c0dfa1`.

**The machine changed.** A power loss on 2026-12-06 wiped `/tmp` (the session's binaries and index copy, rebuilt from
the committed scripts; the index copied again from the pinned `profile-persia-t33-after`, SHA-256 checked) and came
back on kernel 7.0.0-44 with governor `schedutil` and `perf_event_paranoid` 4. The user chose to measure as it is, the
state read back (never changed) before and after every run (`phase2/machine-state.log`). So phase 2's numbers compare
only with each other: the base is measured again in every run, never taken from phase 1.

### 9.1 Cold open, the driver (`phase2/runs/t43d.jsonl`, run `t43d`, 16:24:45 to 16:24:57)

15 iterations rotating four sides, the driver of §1 at the base and at the head (`scripts/build-ab.sh`, SHA-256 in
`phase2/build/binaries-ab.sha256`), every cold open after an eviction `mincore` verified at 0 of 20 570 pages; then 5
warm opens each. Medians (min–max), `phase2/runs/t43d-table.json`:

| | base `9c0dfa1` | head `f3b3e04` | change |
|---|--:|--:|--:|
| read-write cold open, ms | 170.7 (158.6–175.9) | **33.0** (32.6–54.5) | −81 % |
| read-only cold open, ms | 223.2 (222.4–224.9) | **44.9** (44.7–45.8) | −80 % |
| read-write warm open, ms | 59.8 | 3.6 | |
| read-only warm open, ms | 17.8 | 1.7 | |
| first query after the read-write cold open, ms | 26.4 | **46.0** | +19.6 |
| first query after the read-only cold open, ms | 22.3 | **47.3** | +25.0 |
| disk requests of the read-write / read-only cold open | 32 / 840 | 105 / 111 | |
| KiB read by the read-write / read-only cold open | 82 280 / 82 280 | 5 488 / 10 360 | |
| disk requests of the first query, read-write / read-only | 0 / 0 | 57 / 28 | |

The opens land where §6 estimated (34.7 read-write; 45.9 read-only through the mapping). The read-only open reads
through the mapping, so each range faults in 128 KiB around it (10 MB for about 4 MB used), as the prototype's
`lazy-rom` did; §5 showed that reading those ranges by `pread` would take about 11 ms off. The first query pays for
its blocks: 57 positioned reads after the read-write open where the base read none.

### 9.2 Cold open, the compare harness (`docs/benchmarks/compare-2026-12-06-200k-after-15.2.43.md`)

Two runs at the head alternating with two at the base, 16:30:56 to 17:04:12, **all ineligible for the governor alone**:
cold open **27.24 and 27.51 ms** against 155.6 and 156.0 at the base (#166: 168.3 / 165.2); first query 46.15 and 44.57
against 33.65 and 32.66 (#166: 21.10 / 20.89). The first pass of each query kind after the open is slower (`term` p50
0.95 against 0.13 ms, p99 6.3 against 0.30): ROADMAP 15.2.49. The warm rows overlap.

### 9.3 Engine benches (`phase2/bench/`)

Criterion medians (95 % CI), run `after43` (its builds after the compare runs ended at 17:04:12, done by 17:06:58; the runs 17:06:59 to 17:13:37; `scripts/bench43.sh`, base binaries from the base
worktree, head binaries from the main checkout, SHA-256 in `phase2/bench/binaries-after43.sha256`; base then head for
each binary; `phase2/bench/before-after.txt`, estimates under `phase2/bench/estimates/`):

| Bench | before | after | change |
|---|--:|--:|--:|
| `database/open_13_segments` | 20.09 ms | **6.21 ms** | −69.1 % |
| `read_only/reopen_13_segments` | 15.08 ms | **0.74 ms** | −95.1 % |
| `read_only/reopen` | 7.07 ms | 7.27 ms | +2.9 % |
| `read_only/refresh_one_put` | 124.2 µs | 137.2 µs | +10.5 % |
| `read_only/refresh_unchanged`, `refresh_unchanged_backlog` | 100.0, 215.4 µs | 99.8, 216.8 µs | −0.2, +0.7 % |
| `segment_open/large_dict` | 635.8 µs | 587.5 µs | −7.6 % |
| `segment_open/large_dict_first_use` | 51.51 ms | 50.80 ms | −1.4 % |
| `segment_merge/copy_8`, `copy_and_write_8` | 31.78, 53.32 ms | 31.75, 52.83 ms | −0.1, −0.9 % |
| `search_suite` rows | | | −2.5 % to +7.2 % (`term` +7.2, `or` +4.8, `sorted` +2.9) |

`segment_open` and `segment_merge` open segments from bytes in memory, which read as before. `open_13_segments` and
`reopen_13_segments` open a `SimFile` container, so they take the ranged path: their −69 % and −95 % are the open no
longer copying and checking every frame.

**Regressions, A/B and placement.**
- A/B, base, head, base, head on the same binaries (`scripts/ab43.sh`, run `ab1`, 17:14 to 17:18,
  `phase2/bench/ab1-table.txt`): `refresh_one_put` 123.0, 123.5, 124.3, 124.5 µs and `term` 44.9, 44.3, 45.2, 45.3 µs
  are level; `reopen` 7.02, 7.10, 7.15, 7.26 ms, `sorted` 135.6, 141.9, 136.1, 140.4 µs and `or` 273.5, 355.7, 309.8,
  382.1 µs read higher at the head.
- Aligned rebuilds of both (`-C llvm-args=-align-all-functions=6`, own target directories), base, head, head, base
  (`scripts/ab-align43.sh`, 17:21:58 to 17:24:37, `phase2/bench/align-table.txt`): `reopen` 7.14, 7.10, 7.19, 7.20 ms;
  `or` 294.0, 278.4, 281.8, 291.9 µs; `sorted` 140.6, 134.0, 138.2, 144.8 µs: level or faster at the head.
- No read of a segment held in memory changed but one `match` per block access (`Stream`'s two kinds of blocks), and
  the search benches open their segments from memory. **Reading**: placement and session noise, as #165 and #166 found
  for the same rows. The 1-minute load read 2.2–3.8 through these benches (`phase2/machine-state.log`): the quiet wait
  passed at their start, the load rose during them.

### 9.4 Corruption handling (what the leaf's [T] asked)

- **The corruption suites detect the same damage.** `segment`, `database_fst_damage`, `database_replay`,
  `database_crash`, `database_merge_crash`, `database_process` and `fst_checks_counted` pass unchanged at every commit
  of the range (`cargo test -p persia-engine --features test-hooks`, 81 binaries). The test-writer's tests run every
  structured corruption case of `tests/segment/sections.rs`, every golden-fixture byte flip and every truncation also
  through `open_ranged` (first reads of 1, 32 and 4 096 bytes) and require the same section, reason and step, at the
  open or at the first read; the zero padding between sections is the one damage the ranged open accepts, and its
  `verify` reports it (`tests/segment/ranged.rs`).
- **A frame damaged behind its inner checksums is found by `verify`**: `frame_seq`, the frame CRC, `reserved` and the
  frame padding each open and query fine, and `ReadOnlyDatabase::verify` reports the segment corrupt
  (`database_replay.rs::bytes_only_the_frame_crc_covers_are_found_by_verify_not_the_open`); the segment padding
  likewise (`damaged_padding_between_sections_opens_and_queries_and_is_found_by_verify`). A frame with `flags` set is
  corrupt at the open; a location past `log_end`, on a valid uncommitted frame, too.
- **Mutation check** (`scripts/mut43.sh`, `mut43/`): skipping the footer CRC (m1), the block-table CRC (m2), a block's
  CRC (m3), the location's `log_end` check (m4a) or the frame's end check (m4b), treating a torn tail as clean (m5),
  dropping the per-process-lock guard (m6), marking merge inputs failed on an I/O error (m7), checking padding on a
  partial tail (m8): each makes tests fail. m4b first survived and m4a did not run (its line holds the script's separator; run by hand, it
  survived too); each got a test that fails without it
  (`f3b3e04`, `mut43/reruns.txt`).
- **Fuzz**: `segment` (which now also opens every input by ranges, with first reads of 32 to 543 bytes, and checks it
  agrees with the whole open) 4 886 runs, `database_open` 59 268, `container` 274 855, `container_header` 3 429 105,
  180 s each, clean, on `f3b3e04` (`phase2/fuzz/`).

### 9.5 Area 2's exit

A cold open of the 200k index under 50 ms: **33.0 ms read-write and 44.9 ms read-only in the driver, 27.2 and 27.5 ms
in the compare harness** (read-write). Met, with two caveats stated where the numbers are: the harness runs are
ineligible for the governor (the user's choice after the power loss), and the cost moved to the first query (+12 to
+25 ms) and to the first pass of each query kind (ROADMAP 15.2.49). 15.2.13 is ticked with 15.2.43.
