# Persia DB — Specification

Status: **Draft v0.1** · Format version: **1.0** (frozen since `v0.1.0-alpha`, §15; no compatibility promise until the v1.0 release)

Keywords: MUST, SHOULD, MAY follow RFC 2119.

---

## 1. Goals and non-goals

### 1.1 Goals
- Embedded, single-file search database ("SQLite for search") with an optional server mode.
- Full-text search with BM25F ranking, filters, facets, and **zero-results avoidance by default**.
- Storable in the local filesystem **or** object storage (S3, GCS, Azure Blob) using the same segment bytes.
- Horizontal scalability: stateless query nodes, immutable segments, shard-per-writer.
- Content-addressed blob storage for client files (pdf, jpg, mp4...) referenced from documents.
- First-class SDKs: the embedded Rust API; embedded Go and TypeScript bindings (§13.1, ADR-0018); network
  clients in Rust and Go over gRPC, and in TypeScript (`@persiadb/client`) over HTTP/JSON (§13.2).
- Crash-safe: a power loss at any instruction never corrupts committed data.

### 1.2 Non-goals (v1)
- Text extraction, OCR, transcription (clients supply metadata/text; blobs are opaque).
- Vector / semantic search (planned post-v1, format reserves feature flags).
- SQL, joins, multi-document transactions, cross-collection queries.
- Multi-writer on the same shard (single writer per shard, enforced by lease).
- Encryption at rest inside the format (delegated to storage layer / disk in v1).

---

## 2. Terminology

| Term | Meaning |
|---|---|
| **Database** | One logical Persia DB: a set of collections + blobs. Opened via path or URL. |
| **Collection** | Named set of documents sharing a schema, analyzers and ranking config. |
| **Document** | A record: external `id` (string), typed fields, optional `blob_ref`. |
| **Segment** | Immutable, self-contained index unit for one collection (SPEC §5). |
| **Memtable** | In-memory mutable buffer of recent writes; searchable (near-real-time). |
| **WAL** | Write-ahead log of operations not yet flushed to a segment. |
| **Manifest** | Versioned snapshot listing live segments per collection + schemas (SPEC §8.7). |
| **Commit** | Atomic publication of a new manifest. |
| **Frame** | Checksummed record in the single-file container (SPEC §4). |
| **Blob** | Opaque client file, content-addressed, stored by chunks (SPEC §9). |
| **Blob manifest** | A blob's chunk list; writing it binds the verified `blob_id` to the staged chunks (SPEC §9.1.1). |
| **Shard** | An independent Database that owns a hash range of document ids (SPEC §11). |
| **Relaxation** | Controlled loosening of a query to avoid empty results (SPEC §7.6). |
| **Step** | One query the relaxation cascade runs: a level builds zero or more, strictest first (SPEC §7.6). |

---

## 3. Architecture overview

```
 ┌───────────────── persia (embedded facade) ─────────────────┐
 │  Db ── Collection ── put/get/delete/search/blob             │
 ├──────────────┬──────────────┬───────────────┬──────────────┤
 │ persia-engine│ persia-blob  │persia-analysis│              │
 │ memtable/WAL │ chunks/dedup │ analyzers     │              │
 │ segments     │              │               │              │
 │ query+rank   │              │               │              │
 ├──────────────┴──────────────┴───────────────┴──────────────┤
 │ persia-storage:  Storage trait                              │
 │   memory │ local file │ s3, gcs, azure: persia-cloud §10.1.2│
 ├─────────────────────────────────────────────────────────────┤
 │ persia-format: encodings, frames, superblock, checksums     │
 └─────────────────────────────────────────────────────────────┘
      ▲ persia-server (gRPC/HTTP) embeds the same engine ◀── network SDKs (§13.2)
      ▲ embedded bindings (Go via cgo by default, or purego; TypeScript via N-API) call persia through persia-ffi (§13.1, ADR-0018)
```

Principles:
1. **Immutable segments** + **append-only metadata** ⇒ trivial crash recovery, caching and replication.
2. **Logical objects**: Segment, Manifest, WalChunk, Blob. Backends decide physical layout. A local database (§4)
   keeps segments, manifests and WAL chunks as frames in its container, and blobs as frames in a blob pack beside
   it, created by the first blob stored (§9.3). Remotely a segment, manifest or WAL chunk is one object, and a blob
   is its blob manifest object plus one object per chunk, unless it is a small blob stored inline in its manifest
   (§9.4, §10.4). Segment bytes are identical in both.
3. **Engine is synchronous and storage-agnostic.** No crate of the embedded stack depends on an async runtime
   (ADR-0064 item 10); `persia-server` may, and uses the embedded crates only through their runtime-free API: the
   synchronous calls and `AsyncDb` (ADR-0064, amended for ROADMAP 13.0.4). The
   facade's optional `async` feature adds the runtime-agnostic `AsyncDb`, whose calls that do I/O run on plain
   threads the database owns (ADR-0064 items 11-16). The cloud backends' async I/O lives in `persia-cloud`, which is not
   an embedded crate: a private runtime on a thread each store owns, behind the synchronous `Storage` (§10.1.2,
   ADR-0078).

---

## 4. Local file container

A local database is one file, or two once the first blob is stored:
- `<name>.persia` — index container (header + frames).
- `<name>.persia.blobs` — blob pack file (SPEC §9.3), created by the first blob stored: a database without blobs is
  the one `.persia` file.

A copy or backup takes the pack too when there is one (§4.8).

### 4.1 Conventions
- All integers little-endian. All structures 8-byte aligned, except inside a block-framed section (SPEC §5.2), whose
  blocks and block table are byte-aligned (only the section start is aligned). Offsets are absolute `u64`, except inside a segment, whose offsets are relative to its first byte (§5.1).
- Checksum: **CRC32C** for headers/frames; **xxh3-64** (or xxh3-128) for internal content hashes and routing where
  noted, always with the default secret and seed 0: persisted hashes depend on it, so changing it is a format change.
  Blob ids are **SHA-256** (SPEC §9.1, ADR-0002).
- Compression: **zstd** (level configurable); every compressed unit declares its codec.
- Varints: unsigned LEB128, least significant 7-bit group first, high bit = "more bytes follow". Only the shortest
  encoding is valid; an overlong encoding, or a value wider than its declared type (`u32`: at most 5 bytes, the 5th
  holding 4 bits; `u64`: at most 10 bytes, the 10th exactly `0x01`), is corruption.
- Zigzag: a signed integer `n` is stored as the unsigned `(n << 1) ^ (n >> (bits - 1))` (arithmetic shift), i.e.
  `0, -1, 1, -2, ...` → `0, 1, 2, 3, ...`; a signed varint is the varint of its zigzag value.

### 4.2 Header (first 12288 bytes: header page + two superblock pages)
```
0      8   magic          "PERSIA\0\1"
8      2   format_major   u16   (reader MUST reject unknown major)
10     2   format_minor   u16
12     4   header_crc     u32   (over bytes 0..12 + 16..4096)
16     8   incompat_flags u64   (reader MUST reject unknown bits)
24     8   rocompat_flags u64   (unknown bits => open read-only)
32    16   db_uuid
48     4   page_size      u32   (default 4096)
52  4044   reserved       MUST be zero
4096  4096  superblock slot A (see 4.3)
8192  4096  superblock slot B
12288       first frame (SPEC §4.4)
```
The header and each slot occupy their own 4096-byte page (ADR-0008), so a torn or unreadable sector damages at most
one of the three; 4096 bytes is the largest physical sector in common use. These offsets are fixed: they do not
depend on `page_size`.

Validation (ADR-0007), in this order, so a newer format is never misreported as corruption:
1. `magic` differs ⇒ corruption (not a Persia container).
2. `format_major` ≠ 1 (the only major so far) ⇒ *unsupported*, not corruption: a future major may move every other
   field, `header_crc` included, so nothing past `format_major` is interpreted. Any `format_minor` is accepted.
3. `header_crc` mismatch ⇒ corruption.
4. Any `incompat_flags` bit this reader does not know ⇒ *unsupported*. No bits are assigned yet.
5. `page_size` not a power of two in `4096..=65536`, or non-zero `reserved` bytes ⇒ corruption.
6. Any `rocompat_flags` bit this reader does not know ⇒ the container opens **read-only**. No bits are assigned yet.

A writer sets only bits it knows, and records `format_minor = max(the container's minor, its own minor)` when it
creates or rewrites the container (SPEC §4.6): minors are additive (SPEC §15), so the field names the newest minor
that has created or rewritten the container and never decreases (ADR-0008). The header page is never written in
place, since it has no second copy (ADR-0015): a read-write open by a newer build leaves `format_minor` as it is
until the next rewrite, so the field is a lower bound on the minors that have written the container.

`page_size` is advisory (ADR-0008): the alignment a writer may give Segment frame payloads, using Padding frames
(SPEC §4.4), so a mapped segment starts on a page boundary. No offset a reader computes depends on it, and a
container may be rewritten with a different value.

### 4.3 Superblock (double-buffered, LMDB-style)
Each slot is one 4096-byte page (slot A at 4096, slot B at 8192; ADR-0008):
```
0   8  seq            u64  (monotonic commit counter)
8   8  manifest_off   u64  (offset of the Manifest frame)
16  8  manifest_len   u64
24  8  log_end        u64  (end of last durable frame)
32  8  wal_start      u64  (first WAL frame still needed)
40  8  fence_token    u64  (writer fencing, SPEC §11.3)
48  8  next_frame_seq u64  (frame_seq of the frame at log_end, SPEC §4.4)
56  ..  reserved      MUST be zero
4092 4 crc            u32  (CRC32C over bytes 0..4092 of the slot)
```
A slot is *valid* when its CRC matches and its reserved bytes are zero; a never-written (all-zero) slot is invalid.
A new container has no frames yet: both slots hold `seq = 0`, `log_end = wal_start = 12288` (the first frame
offset), `next_frame_seq = 1` and zero manifest fields, so recovery (SPEC §4.4) scans from 12288 (ADR-0008).
Slot decoding does not check the offsets; the container reader checks the active slot against the file before
using any of them, and any violation is corruption:
- `wal_start` and `log_end` are multiples of 8 with `12288 ≤ wal_start ≤ log_end ≤` file length;
- `next_frame_seq ≥ 1`, and `≥ 2` after a commit (a commit has at least its Manifest frame);
- `seq = 0` (never committed) holds exactly the new-container values above for `log_end`, `next_frame_seq` and the
  manifest fields;
- otherwise the Manifest frame lies in `12288..log_end` (`manifest_off` and `manifest_len` multiples of 8,
  `manifest_len ≥ 32`), and the frame there is a valid Manifest frame of exactly `manifest_len` bytes.

Open: read both slots, discard invalid ones, use the one with the highest `seq` (ADR-0007):

| Slot A  | Slot B  | Active                                                                       |
|---------|---------|------------------------------------------------------------------------------|
| valid   | valid   | higher `seq`; equal `seq` with identical bytes ⇒ A; equal `seq` with different contents ⇒ corruption |
| valid   | invalid | A                                                                            |
| invalid | valid   | B                                                                            |
| invalid | invalid | corruption (no valid superblock)                                             |

Two different commits can never share a `seq` (each writes `seq+1` into the inactive slot), so equal `seq` with
different contents means one slot is wrong and there is no way to tell which. Commit alternates slots: the next
commit writes the slot that is not active.

### 4.4 Frames
From byte 12288 (after slot B) the file is an append-only sequence of frames:
```
0   4  frame_magic   bytes "PFR1" (0x50 0x46 0x52 0x31)
4   1  kind          1=WalChunk 2=Segment 3=Manifest 4=Padding 5=TombstoneSidecar 6=BlobChunk 7=BlobIndex
5   3  flags         (bit0: zstd-compressed payload)
8   8  payload_len   u64  (unpadded length)
16  8  frame_seq     u64
24  ..  payload       zero-padded to the next multiple of 8 bytes
..  4  crc32c        u32  over bytes 4..(24 + padded payload), i.e. kind..padding
..  4  reserved      u32  MUST be zero
```
Total frame length is `24 + pad8(payload_len) + 8`, so every frame starts 8-byte aligned (SPEC §4.1).
`flags` is a 24-bit little-endian integer.

`frame_seq` numbers the frames of a container file in append order (ADR-0013): each frame's is one more than the
previous frame's, Padding and unknown kinds included, so a file's frames form one contiguous run. Values are in
`1..u64::MAX`: 0 and `u64::MAX` are never written. The first frame of a new container has `frame_seq = 1`; a
rewrite (§4.6) numbers the frames of the new file on from one more than the `frame_seq` of the last valid frame of
the old file (committed or not, so acknowledged WAL frames after `log_end` keep their numbers unique), and writes
both of its slots as commits (`seq ≥ 1`), so a database never gives one `frame_seq` to two different frames. Frame
decoding does not interpret the field; the container reader checks it (below).

Validation (ADR-0009), in this order. A frame at offset `o` in input that ends at `E` is *invalid* when:
1. fewer than 32 bytes (the smallest frame) remain, or `frame_magic` differs;
2. its total length overflows `u64` or runs past `E`;
3. `crc32c` does not match;
4. padding or `reserved` bytes are non-zero.

A frame that passes these checks but sets a `flags` bit this reader does not know is *unsupported*, not invalid
(bit0 is the only one assigned). New flags, like any feature older readers cannot handle, also set an
`incompat_flags` bit (SPEC §15), so a reader that opened the container never sees one from a correct writer.

**Streaming and ranged access.** A writer that streams a payload too large to buffer declares `payload_len` in the
header before the payload follows, and stores it uncompressed (a compressed length is unknown until compression
ends); the frame must then hold exactly that many payload bytes. A range reader fetches the 24-byte header first and
sizes the read of the whole frame from its magic and `payload_len`. Before fetching or allocating, it MUST bound the
total length by the end `E` of the container or object (validation rule 2 above); nothing else in the header is
trusted until the whole frame passes the validation checks above (ADR-0009). The one exception is a committed
`Segment` frame that a manifest locates (§8.7.1, ADR-0073): its header is trusted on equalities with the manifest
entry, and its payload is read by ranges, each covered by an inner checksum (§5); its frame CRC is checked by
verification (§8.6).

**Kinds.** Unknown `kind` values (including 0) with a valid frame are skipped (forward compatibility); a reader
MUST NOT interpret them. Padding frames carry no meaning: their payload exists to align what follows. Kinds 6 and 7 belong
to the blob pack (§9.3): a container reader skips them like unknown kinds, and a pack reader treats every other kind
as corruption.

**Compressed payload** (flags bit0). The stored payload is `uncompressed_len u64` followed by exactly one zstd
frame with the same rules as a `Zstd` block (SPEC §5.2): it declares a content size equal to `uncompressed_len`,
with no skippable frames and no trailing bytes. `payload_len` counts both. A reader passes the largest payload it
accepts for the frame's kind (decompression-bomb guard): a compressed payload whose `uncompressed_len` is larger is
rejected before decoding, and an uncompressed one longer than it likewise, so the limit means the same whichever
way the writer stored the frame. Either is corruption, as is a malformed compressed payload in a valid frame; both
are found when the payload is decoded, not while scanning.

**Scanning.** A scan reads frames from an offset until the first invalid or unsupported frame, or the end of the
input. It ends in one of four ways, at the offset `o` where it stopped:
- *clean end*: the input ends exactly at a frame boundary;
- *torn tail*: the frame at `o` is invalid and is the last thing written: fewer than 32 bytes remain, or its
  total length runs past `E`, or no non-zero byte follows its end (a frame whose magic differs has no known end,
  so every byte from `o` must be zero). This is the usual result of a crash during an append: a short file, or a
  file whose length grew before all of its data reached the disk (missing data reads as zeros);
- *corruption*: the frame at `o` is invalid and non-zero bytes follow it. Either written data after `o` is lost
  (bit rot, a damaged synced frame), or the crash interrupted an append whose pages reached the disk out of order
  (e.g. delayed allocation leaving a hole inside a large frame). The bytes alone cannot tell these apart;
- *unsupported*: the frame at `o` is unsupported. Nothing is truncated; the container cannot be opened by this
  build.

Recovery: starting at `log_end` from the chosen superblock, scan forward, expecting `frame_seq = next_frame_seq`
at `log_end` and one more for each later frame; a valid frame with any other `frame_seq` (a leftover or misplaced
frame) ends the scan as *corruption* at that frame (ADR-0013). A torn tail or corruption terminates the scan, and
the file is logically truncated at `o`. On a torn tail, before appending again the writer truncates
the file at `o` and syncs it, so frames that once followed `o` cannot reappear behind new ones (ROADMAP 2.4.4).
On corruption the bytes after `o` may hold acknowledged writes (WAL frames synced after `log_end`, SPEC §8.2), so
they are not destroyed silently (ADR-0014): a read-write open searches them for valid frames (at 8-aligned offsets
holding the magic). If one has a `frame_seq` at or above the one expected at `o` and is of a kind a sync alone
acknowledges (a WalChunk frame, §4.5; a Padding, blob or unknown kind, which nothing vouches for, counts as one), or
has flags this build does not know (a newer writer's frame), it may be acknowledged: the open fails, naming it,
unless the caller asks for quarantine. A Segment or TombstoneSidecar frame after `o` at or above the expected
`frame_seq` is never acknowledged: it belongs to step 1 of a commit cut before its superblock slot (§4.5), so the
search skips it whole and goes on behind it; it does not refuse the open, but its payload may hold the only copy
of acknowledged records (a synced WAL frame at `o`, damaged, that a later flush covered), so it counts as other
bytes below (ADR-0014 amended, ROADMAP 15.2.27). A Manifest frame there is not exempt: it is appended only after
step 1's sync succeeded (§4.5), so everything in front of it was synced, the damage at `o` is not a crash's, and
it may be acknowledged like a WalChunk frame. Two limits follow. The rule assumes `log_end` is the newest valid
slot's, so that every such frame after it is a cut commit's; a newer slot damaged later, so that recovery picks the
older one, is outside this contract, as in §4.7. And the guarantee is narrowed for one shape of media damage: a
synced WAL frame at `o` damaged after its sync, with only a cut commit's step 1 frames behind it, opens under the
default policy, and its acknowledged records are then only in the quarantine file. The search cannot tell that
from a crash that tore the cut commit's own first frame: a damaged frame's header is checked only by the CRC in its
trailer, and which records a segment holds is not the container's to read. Zeros and stale frames (lower
`frame_seq`, of any kind, ADR-0013) are truncated like a torn tail. Anything else is first copied to
`<name>.persia.quarantine.<o as 16 hex digits>.<nonce>.<n>` next to the container (its file name with the suffix
appended; file and directory synced), then
truncated. Without a path there is nowhere to copy to, and the open fails. A quarantine is logged as a warning with
the container's path, `o` and the bytes copied, and the embedded API reports the file (`Db::quarantined`,
`AsyncDb::quarantined`). The search reads at most four times the tail's length; past that budget (many bogus frame
candidates) nothing is known and the open fails as in the first case.

### 4.5 Commit protocol (local)
1. Append Segment / WalChunk frames. `fdatasync`.
2. Append Manifest frame referencing live segments. `fdatasync`.
3. Write the *inactive* superblock slot with `seq+1`. `fdatasync`.
4. Publish in-memory state to readers.

A crash before step 3 completes leaves the previous superblock valid ⇒ the prior commit. The Segment,
TombstoneSidecar and Manifest frames of its steps 1 and 2 are then unacknowledged whatever their `frame_seq`.
Step 1's Segment and TombstoneSidecar frames never make recovery refuse the open: it copies them aside and
truncates them with the rest of a corrupt tail (§4.4). Step 2's Manifest frame is appended only after step 1's
`fdatasync` returned, so a valid one proves that what precedes it was synced, and damage in front of it is refused
as for a WalChunk frame, which is acknowledged by a sync alone (below, §8.2).

The new slot holds `log_end` = the end of the last appended frame (frames appended after the Manifest are committed
with it), `next_frame_seq` = the next frame's `frame_seq`, and a `wal_start` that is a frame start (or `log_end`)
no lower than the previous one: the WAL only advances (§8.2). Appends between commits are made durable in groups,
with one `fdatasync` for every frame appended since the last (group commit); a synced frame survives a crash before
the next commit, and recovery finds it after `log_end` (§4.4). If any write, truncation or `fdatasync` fails, the
writer stops writing: after a failed `fdatasync` the OS may have dropped the unwritten pages, so repeating it proves
nothing. The container is reopened, and recovery decides what survived.

### 4.5.1 Opening a container
- **Create** never truncates or replaces a file (§4.7): the header and both slots (the new-container state of
  §4.3, with a random `db_uuid`) are written to a temporary file `<name>.persia.tmp.<nonce>.<n>` (the container's file
  name with the suffix appended, as for every side file of §4) in the same directory and synced; the file is
  hard-linked to the container name, which fails if the name exists; then the temporary name is removed and the
  directory synced. A crash leaves no container or a complete one, and possibly a stale temporary file. The file
  system must support hard links. A writer removes the stale temporary files of creates and compactions of its
  container (`<name>.persia.tmp.*`, `<name>.persia.compact.*`) on request (`sweep_stale_files`, ROADMAP 2.4.15):
  holding the writer lock, no compaction can be in flight, and a temporary file whose own lock is held belongs to a live create,
  which is skipped. Quarantine files (§4.4) are never removed by that sweep: they may hold acknowledged writes, and a
  writer removes them only on an operator's explicit request, naming them (`remove_quarantine_files`; the CLI names
  those listed before its own open). Both kinds can be listed
  by path without opening the container (`side_files`), each temporary file with whether its lock is held
  (ADR-0019, ROADMAP 2.4.19; `persia container sweep`). Both unlock a temporary file they took the lock of and keep
  before closing it, as the writer lock is released (below), so a later sweep does not find it in use (ADR-0019
  decision 7, ROADMAP 2.3.11).
- **Writer lock.** A read-write open holds an exclusive lock while it is open, and fails at once if another handle
  holds it, in this process or another (§8.4). On Unix it is an advisory `flock` on the container file; after
  locking, the open checks that the path still names the locked file and reopens if not: a compaction (§4.6) may
  have renamed a new file over it, and the old one's lock is released when its writer moves on. On Windows,
  `LockFileEx` locks are mandatory, so a lock on the container would keep every reader out: the lock is on a file
  `<name>.persia.lock` next to the container instead (its file name with `.lock` appended), created if missing and
  never removed (removing it would race with a writer taking it); since it is never renamed, no recheck is needed
  (ADR-0016). Read-only opens take no lock.
  Dropping the writer releases the lock before the descriptor is closed. `close` alone does not: the lock stays
  held while any descriptor duplicated or inherited from it is open, including a child process between `fork` and
  `exec` (it receives a copy of every descriptor). The release is an explicit unlock on that descriptor, so the
  next read-write open succeeds at once (ROADMAP 6.6.11). Limit: on NFS,
  Linux emulates `flock` with per-process POSIX locks, so two handles of one process are not excluded from each
  other.
- **Read-only open.** Never writes, truncates or locks. A torn tail or corruption after `log_end` is truncated only
  logically. A container with unknown `rocompat_flags` (§4.2) opens only read-only: a read-write open fails, naming
  the flags. As it holds no lock, a writer may commit or truncate a torn tail while it opens: it checks the active
  slot against a file length taken *after* reading the slots (a commit writes its frames before its slot, §4.5), and
  when its scan from `log_end` hits the end of the file (a writer's recovery truncates a torn tail, never below
  `log_end`, §4.7, and may append again at once, even back to the same length) it scans again up to the file's
  current end, at most 8 times. A short read that persists past those, or a file that shrank below `log_end`, still
  fails the open.
- **Recovery** (§8.6), in this order, for both modes: validate the header (§4.2); pick the active slot (§4.3) and
  check it against the file length (§4.3); check that `manifest_off` holds a valid Manifest frame of `manifest_len`
  bytes; validate the frames of `wal_start..log_end` (§8.6); scan from `log_end` (§4.4). Then by the scan's end:
  clean, the next frame goes at the end of the file; torn tail, a read-write open truncates the file there;
  corruption, a read-write open truncates or quarantines as in §4.4 (or fails) and a read-only open reads up to it;
  unsupported, the open fails. A read-write open then syncs the file before anything else: what it read may still be only in the page
  cache of a writer that died without syncing, and a commit must never reach the disk before the frames it covers
  (§4.5). Valid frames after `log_end` are then durable but not committed (synced WAL frames, §8.2, or the frames
  of a commit that did not complete); the next commit's `log_end` covers them. Recovery reads frames in bounded chunks
  (64 KiB), never a whole frame or tail at once, so its memory does not grow with the size of a frame or of a torn tail
  (only its list of frames from `wal_start` grows with their number; ROADMAP 2.4.12).

### 4.5.2 Platform durability notes
"Sync" in this document means the following calls (Rust's standard library, checked against the pinned toolchain's
sources; ROADMAP 2.4.8, ADR-0016). Each must reach stable storage, including the drive's volatile write cache, before the
call returns:

| Platform | File data (`sync_data`) | File data and metadata (`sync_all`) | Directory entries |
|----------|-------------------------|-------------------------------------|-------------------|
| Linux, other Unix | `fdatasync` (`fsync` where unavailable) | `fsync` | `open` the directory, `fsync` |
| macOS, iOS | `fcntl(F_FULLFSYNC)` | `fcntl(F_FULLFSYNC)` | `open` the directory, `fcntl(F_FULLFSYNC)` |
| Windows | `FlushFileBuffers` | `FlushFileBuffers` | open with `FILE_FLAG_BACKUP_SEMANTICS` and write access, `FlushFileBuffers` |

- macOS `fsync` only hands data to the drive, which may keep it in its cache across a power loss; `F_FULLFSYNC` also
  flushes the drive cache. It is much slower (milliseconds), which is why commits group their syncs (§4.5).
- Linux `fdatasync` flushes the file's data and the metadata needed to read it back (its size), not timestamps;
  ext4, XFS and btrfs also flush the drive cache unless mounted with barriers off (`nobarrier`), which voids these
  guarantees.
- A new or renamed name is durable only after its directory is synced (on Linux a file's `fsync` does not cover its
  entry). Windows directory entries are flushed the same way; NTFS also journals metadata, but only lazily. A volume
  whose directories cannot be flushed (FAT, some network redirectors on Windows) fails every operation that needs
  it with an I/O error, rather than acknowledging a write it cannot make durable.
- A failed sync leaves what reached the disk unknown, and repeating it proves nothing (§4.5): writers stop and
  recovery decides. Network file systems (NFS, SMB) may report success before the server has the data; they are
  outside these guarantees.
- Tests (CI on Linux, macOS and Windows) check that each call succeeds on files and directories; whether a drive
  honors a flush cannot be observed from software, so crash behavior is tested on simulated files (ROADMAP 2.4.11).

### 4.5.3 A file moved, removed, replaced or cut under its writer
Nothing outside Persia may write, cut, move, replace or remove the container while a writer has it open; the lock of
§4.5.1 keeps other Persia writers out, and no one else. An operator's mistake of that kind (a `rm`, a restore put over a
running database, a `mv` of its directory) is noticed, so that a write is not acknowledged into a file that no path names
(ROADMAP 13.0.26; owner, 2026-12-30). The writer checks two things: that its canonical path (§4.5.1) names the file it
has open (the identity §4.6 compares before its rename), and that the file is as long as the frames it knows.

- **When.** Before anything of the call is written: before a `put`, `put_batch` or `delete` with `Fsync`; before every
  commit, whatever asked for it (`commit`, a full memtable, `tick`, the close, and one that has nothing to flush); before a
  collection is created, changed or dropped; before each round of merges and each compaction. A `Buffered` or `Async` write
  is not checked, unless it finds its memtable full: those levels do not promise that the write survives (§8.2.1), and the
  next commit is checked. The check costs a `stat` of the path and two of the open file on Unix, and an open of the path on
  Windows: small beside the sync it precedes.
- **What a refusal is.** A path that names no file, or another one, is a conflict (`Conflict`): "moved, removed or
  replaced". A file that is shorter or longer than its frames is corruption (`Corrupt`), at the offset where they end.
  Nothing was written and nothing failed, so the writer is not poisoned (§8.4, `Db::is_poisoned`): reads go on from the file
  that is open, each later write checks again, and writing resumes once the path names the file again. A `put_batch`
  refused by a flush inside it keeps the documents before that point as `Buffered` writes are kept: visible, and
  durable only with a later commit. A blob put with its document is stored first (§9.4), in the pack, which has its own
  check: when the document is refused, the blob stays there with nothing that references it, until a garbage
  collection (§9.5). Merges in flight wait. The writer never writes to a file that took the path.
- **The close** makes a last commit, so it reports the refusal. What `Fsync` writes acknowledged before is in the file that
  was open, which a move leaves at its new name and a removal loses when the writer lets go of it; until then its
  documents can still be read. `Buffered` writes since the last commit are lost with the close, as a crash would lose
  them.
- **What it does not see.** A write acknowledged before the mistake, and one that races it: the check comes before the write,
  not with it. A file of the right length with other bytes (the CRCs find those when they are read). A cut that later
  `Buffered` or `Async` writes grow over before a check: they leave a hole below the frames, which the next read of it, or
  the next open, finds corrupt. An error of the check itself other than "no such file" and "not a directory"
  (a permission, an unreachable network file system) counts as no answer, and the write goes on. A read-only open that
  maps the file ends
  by SIGBUS when the file is cut (§4.7). On a platform that is neither Unix nor Windows there is no file identity: only a
  path that names nothing is refused.
- **What is refused though nothing was lost.** The directory of the database renamed, or the process moved into another root
  (`chroot`), after the open: the canonical path names nothing, so writes are refused until it does.

The blob pack has the same two checks before each append, and the first blob, which creates the pack, asks these (§9.3).

### 4.6 Compaction of the container
Dead frames (replaced segments, superseded tombstone sidecars, old manifests, consumed WAL chunks) are reclaimed by
**rewriting the live frames into a new file** and atomically `rename`-ing it over the old one. The container does
not interpret payloads, so the writer (the engine, from its manifest) names the live frames below `wal_start`;
every frame from `wal_start` on is kept, since the WAL range and the frames after `log_end` (acknowledged WAL
frames, §8.2) are needed by recovery.

**Driven by the writer** (ROADMAP 6.5.8). The engine names the live frames below `wal_start`: the segment and
sidecar frames its manifest lists, and the obsolete ones a snapshot, job or reader still holds (§8.5); the rest are
reclaimed, and the obsolete objects among them are no longer tracked. It builds the new Manifest from where the
frames moved (§8.7.2 "Relocation"), with the new `wal_start` the container decided (step 3) and passes to it, so
the Manifest and the slot cannot disagree. If the writer cannot build that Manifest, the compaction fails before
anything is committed. Once the new file is in place, everything the writer holds that names an offset
follows it: the manifest, the positions of the WAL chunks that hold `wal_start` back, and the obsolete objects. Open
segments hold their bytes (read, or mapped from the old file, §4.7), so snapshots and merges in flight read on. A
compaction runs on request, and on its own at each merge step when it is due: dead bytes reach the dead-space ratio
**and** a floor (`compaction.min_dead_bytes`, default 1 MiB), so a small file is not rewritten for a few dead
frames (`compaction.automatic` turns that off). One that fails leaves the database usable (unless
syncing the old file failed, §4.5, or its rename may have happened, below): it is counted, and does not fail the merge
step, whose merges are committed. A
container opened without a path (on a bare file) cannot be renamed over, and is not compacted.
A compaction is not a WAL write-out (§8.2 "Writing"): its commit holds the snapshot already committed, so it copies
only the frames in the file, and the in-memory WAL chunk stays buffered, to be written after the new `log_end`. A
`Buffered` record stays as durable as it was; a frame written and not yet synced (`Async`) is synced with the new file.

**Space accounting.** The *live* bytes are the 12288-byte prefix, the live frames below `wal_start`, and everything
from `wal_start` to the end of the valid frames; the rest of that end is *dead*. Compaction is due when dead bytes
reach the dead-space ratio of the end (default 40%). Dead frames in `wal_start..log_end` (an old Manifest) count as
live; they are few and small.

**From the command line** (ROADMAP 10.4.1, 10.4.4). `persia compact <path>` runs one compaction on request, whatever the
dead space. It opens the database read-write as any writer does, so it fails while another writer holds the lock, and
recovery runs first (§8.6). It commits no document of its own; as with any writer's open, recovery may flush a WAL
backlog larger than the default memtable, or retire a cut commit (§8.6), so the compacted `seq` may be more than one
above the last commit before the command. Otherwise the WAL records after the last commit stay WAL records. It
prints the space before and after (`--json` for one JSON object, keys in the README's command-line section). It has
the built-in analyzers only, so it opens with the **compaction-only open** (ROADMAP 10.4.4, ADR-0068,
`CompactOnlyDatabase`): the writer's open above, except that a `text` field whose analyzer it lacks (a registered one,
§6.2.2) is indexed with the stand-in of a read-only open that skips analysis (§8.6, one that emits no token), and
that its pre-scan (§8.6, ROADMAP 10.4.8) refuses the open (`AnalysisSkipped`, status 1) when the WAL from
`wal_start` holds a *pending record* of a collection with such a field (as §8.6 defines it): such records can only
be indexed, and flushed, with the analyzer. The refusal comes before the replay, wherever a flush
would be due, so the refused command writes nothing but the container's tail repair: no segment, no commit, and it
compacts nothing. It follows a crash of the application (or a handle dropped without a commit) that left such
records; the application then opens the database with its analyzer and closes it (closing a `persia::Db` commits,
which flushes every memtable), and the command compacts after it. Otherwise no record of such a collection is
replayed: its committed segments are copied (above) and nothing is lost, resurrected, or committed without its
terms. The handle has no call that writes a document, commits, merges or changes a schema; when its registry has
every analyzer it is exactly the writer's open.
It never opens the blob pack (§9.3), whose space blob GC reclaims (§9.5). `persia stats` reports whether a
compaction is due by the default thresholds only, and says so: the application's own are not in the file. Like every compaction it puts the read-only
handles of other processes behind until they refresh (§9.5), and it must not run during a copy taken with the files
in use (§4.8).

**The new file**, written by the single writer while it holds the lock:
1. The live frames below `wal_start`, in their old order, then the frames of `wal_start..log_end`, each copied with
   its stored payload unchanged and a new `frame_seq`, numbered on from one more than the `frame_seq` of the last
   valid frame of the old file (§4.4). Each frame is validated as it is copied (a corrupt one fails the compaction,
   leaving the old container) and streamed in bounded chunks (64 KiB), like recovery reads it (§4.5.1), so memory
   does not grow with the size of a frame, compressed or not (ROADMAP 2.4.17).
2. A new Manifest frame, which the writer builds from where the frames moved (the offsets it references change).
3. Both slots hold the same commit: `seq` one above the old one, `log_end` the end of the new Manifest, `wal_start`
   the new offset of the old `wal_start` frame (the new Manifest frame itself if the old WAL range was empty, as after
   any commit, §4.5), the old `fence_token`, and `next_frame_seq` one above the Manifest's. It is decided before
   step 2, which must record it.
4. The old frames after `log_end`, copied the same way after the new `log_end`, so they stay uncommitted.
5. The header is the old one with `format_minor = max(old, own)` (§4.2).

The new file is written under a temporary name `<name>.persia.compact.<nonce>.<n>` in the same directory and locked,
synced, renamed over the container, and the directory synced. The old file is never written, so a crash before
the rename leaves the old container (and a stale temporary file); the rename replaces the name atomically, so the
path names a complete old or new container at every instant. Readers that opened the old file keep reading it
(§4.7). If the directory sync fails after the rename, the writer continues on the new file but stops writing until
reopened, since the rename may not be durable; it still learns where the frames moved. A rename that reports an error may
have happened all the same (a network file system that lost the answer): the writer asks what the path names. If it
still names the old file, the compaction failed and the writer goes on with it. If not, or if that cannot be told, the
writer stops until reopened (§4.5): the next open finds what the path names. The rename goes to the
canonical path resolved at open, so a symbolic link to the container keeps pointing at it; other hard links to the
file are not supported (they keep the old contents). The writer refuses to rename if that path no longer names its
file: same device and inode on Unix, same volume serial number and file id on Windows (ADR-0021). It asks before the
copy as well (§4.5.3), so a compaction of a file that is away costs no copy.
Because a compaction changes which file the path names, a read-write open checks after taking the lock that
the path still names the file it locked, and opens again if not (§4.5.1).

### 4.7 Memory-mapped reads
A local reader may memory-map byte ranges of the container instead of reading them (ADR-0010). Only bytes that are
never written again may be mapped: frames in `12288..log_end` of a superblock the reader has read. The header and
superblock pages are rewritten in place, so they are always read with ordinary reads. To keep every mapping valid,
a writer never truncates, hole-punches or rewrites the container below the `log_end` of the superblock it opened
with or has since committed:
- recovery (§8.6) truncates only at the end of the §4.4 scan, which starts at `log_end`; an invalid frame below
  `log_end` is corruption and is never truncated;
- compaction (§4.6) writes a new file instead of shrinking the old one, so existing mappings keep the old file's
  contents; a live mapping does not block the rename over the container on Unix, nor on Windows where the standard
  library renames with POSIX semantics (Windows 10 1607 and later, NTFS; ADR-0016). Elsewhere (FAT, exFAT)
  `MoveFileExW` may refuse to replace a mapped file, and compaction then fails without harm;
- creating a container never truncates an existing file (create-new, or write elsewhere and rename).

A slot damaged after another process read it is outside this contract: recovery may then pick the older slot and
truncate below the `log_end` that process mapped. A fault on a mapped page (a read error, or a truncation by another
program) raises `SIGBUS` on Unix (`EXCEPTION_IN_PAGE_ERROR` on Windows) and ends the process; a reader that cannot
accept that reads with ordinary reads instead.

Mapping is on by default for read-only handles on local disks, except on Windows, and off for read-write ones
(ADR-0017, amended 2026-11-23). A read-only database opened by path (`ReadOnlyDatabase::open_with_options`, which the
embedded API's read-only open is to use, ROADMAP 10.2.4) maps its container when the file is on a local disk file
system (below), through `Container::map_read_only_if_local`, which refuses a read-write container and maps only a file
Persia opened by path itself on the operating system's file system (`Container::open` and its reopens). That storage
call is an `unsafe fn`: no safe public function of `persia-storage` maps a file. The engine calls it from one module
(`db/read_only/mapped.rs`, the only engine file allowed `unsafe` code, ADR-0017), for the containers its read-only
open by path opens itself, so the read-only open is the one safe way to a mapping, and its residual (below) is the
one the owner accepted. A container on a file the caller handed in (`Container::open_on`, or a path opened through
the caller's own `Vfs`) is never mapped by it: the caller may hold another handle of that file (a clone) and truncate
it from safe code. Its options set `MappedReads`: `IfLocal` maps as above, `Never` reads with ordinary reads. The
default is `IfLocal`, except on Windows, where it is `Never`: there a reader's mapping keeps a writer from truncating a
torn tail and can make its compactions fail on FAT32 or exFAT (below), which a default reader should not impose on
the writer. A Windows reader asks for `IfLocal` to map. The engine's read-only opens of a given file or container, and its
older ones that take a registry alone, read with ordinary reads; a container the caller mapped itself and passed to
such an open is read through its mapping until the first refresh that finds something new, which reopens it unmapped.
A read-write database never maps: the writer's handle always reads with ordinary reads. The call's checks take on
the part of the mapping contract that is Persia's own: no Persia writer changes the bytes below a committed `log_end`
(above), the mapping handle is read-only and its file handle is never handed out, and on the allow-listed local file
systems the writer lock belongs to the open file, so no second writer can exist in the same process. It cannot take
on the rest, which stays with the deployment: while a read-only handle is open, nothing but Persia writes, truncates
or hole-punches the container file, neither another program nor a handle of the file the process opens on its own.
A write under a mapping is undefined behaviour, a truncation ends the process as above, and a
slot damaged later stays outside the contract (above). A deployment that cannot rule that out opens with ordinary
reads. A read-only handle never commits, so it never remaps: a refresh (ADR-0060) reopens the container and, when it
finds something new, maps the new handle before it opens a segment from it, up to the new `log_end` (after a
compaction, the file renamed over the path). A snapshot taken before keeps the mapping its segments were opened on,
and so does the reader itself for segments an incremental refresh reuses: a long-lived reader can hold several
mappings of the file at once, one per container its live segments were opened from.
A mapping that fails at an open or a refresh is not an error of either: the handle reads with ordinary reads, and a
warning is logged.
The blob pack beside a read-only database (§9.3) is read the same way (ROADMAP 10.1.23, ADR-0017 amended 2026-11-26):
the embedded API's read-only open takes the container's `MappedReads` for the pack too, so `OpenOptions::mapped_reads`
chooses for both files. With `IfLocal` it opens the pack with `PackStore::open_mapped_if_local`, which maps
`12288..log_end` of the pack's committed slot when the pack file is on a local disk (`MapPermit::read_only_if_local`,
an `unsafe fn` of `persia-storage`, called from one audited module of `persia-blob`, `pack/store/read_only_mapped.rs`),
maps again at each refresh that finds new frames or a pack created since the open, and maps the new file when a
refresh reopens a pack a GC rewrite replaced. The residual is the container's, for the pack file. The writer's pack
never maps by default.

Mapping anything else (a read-write container, or a file the caller vouches for) is an `unsafe` call
(`enable_mapped_reads`, ADR-0017): the embedder states that nothing outside Persia writes, truncates or hole-punches
the file below the mapped `log_end` while a mapping lives. A failed remap falls back to ordinary reads, logs a warning and is counted (`mapping_failures`). The automatic
choice maps only a container on a local disk file system (`enable_mapped_reads_if_local`): on Linux, those in an
allow-list of `f_type`s (ext2-4, XFS, Btrfs and other allow-listed local types; ADR-0021), on macOS local volumes other than FUSE, FAT and exFAT, on Windows fixed
and RAM disks. Network, FUSE, overlay, removable and unlisted file systems keep ordinary reads, since a failed page read
there can end the process (ADR-0021, ROADMAP 2.3.10). A container with mapped reads holds one mapping of
`12288..log_end`, made again after each commit and on the new file after a compaction. If making it again fails, the
previous mapping stays (after a compaction: none), so the mapping covers `12288..` the `log_end` of the last mapping
that succeeded. A frame the mapping covers is read from it; any other (after that end) is read with ordinary reads.
Either way a frame read whole is validated on every read (§4.4); a committed `Segment` frame is read by ranges, its
header checked against the manifest (§8.7.1), each range through the mapping when it covers it. On Windows a live mapping keeps the file from being shrunk,
so a read-write open that must truncate a torn or corrupt tail (§4.4, §8.6) fails with an I/O error and leaves the
container unchanged until the mapping is gone; a corrupt tail's quarantine copy (§4.4) may be left behind by each
such attempt. A reader of a container on a Windows fixed or RAM disk opened with `MappedReads::IfLocal` holds a
mapping while it is open (or while a snapshot taken from it lives): a writer that stopped uncleanly with a torn or
corrupt tail cannot open read-write until every such reader has closed. A clean tail needs no truncation and opens.
On a fixed drive formatted FAT32 or exFAT, which counts as a local disk, the rename of a compaction over a file a
reader maps may also be refused (above): the writer's compaction then fails without harm for as long as such a
reader is open. That is why the default on Windows is `MappedReads::Never`; ROADMAP 10.1.22 (v1.1) revisits it.

### 4.8 Copying and backing up a database
A database is its container and, once a blob is stored, its pack (§4). A copy of `<name>.persia` alone keeps every document's `BlobRef` but none of
the bytes behind it: each reference is dangling, `get_blob` fails for it, and `verify` reports it (§9.5). A
database that never stored a blob has no `.persia.blobs` file (§9.3), and is copied whole by copying `<name>.persia`.
**`Db::backup(dest)`** (ROADMAP 10.1.8, ADR-0067) copies both files consistently, with the writer open and not
blocked for the copy:
1. `dest` names the copy's container; its pack goes to `<dest>.blobs` beside it (§9.3), only if the database has a
   pack. If anything is at either name the backup fails with `AlreadyExists` before anything is written: a backup
   never replaces a file. The directory of `dest` must exist (it is not created) and support hard links. A relative
   `dest` resolves against the process's current working directory at the call, a bare file name (`copy.persia`)
   meaning the working directory itself; `<dest>.blobs` is derived from the same `dest`, so both files land in that
   one directory, and so do the temporary names of step 4. The async form (`AsyncDb::backup`, ADR-0064 item 11)
   makes the path absolute at the call, so a change of the working directory before its job runs does not move the
   backup; the synchronous form writes while the call runs. A `file://` URL has no relative form (§10.2): one
   without an absolute path is `InvalidArgument`. So is a `dest` with no file name (it ends in `..`) at which
   nothing is: it is refused before the commit of step 2 and before anything is written (ROADMAP 13.0.22;
   ADR-0063, amended).
2. On a read-write database, under the writer mutex (one write's time): a commit (§4.5), so the copy holds every
   write that returned before the call; then a hold on automatic compaction (§4.6) and one on blob GC (§9.5), kept
   until the copy ends; then the container's committed state, then the pack's, in that order (the rule of the third
   way below). A committed state is the header, the active superblock, and the frames `12288..log_end`, read from a
   second handle on the file the commit was made in. The writer mutex is then released: writes, commits and reads go
   on during the copy, and none of them is in it. On a read-only database (its writer is another process, or none):
   the last commit of the state it shows (its open's or its last refresh's, §8.4) and its pack handle's committed
   state, under its own state lock, with no hold: another process's compaction or GC renames a new file over a path,
   which a handle the copy holds does not follow (§4.6, §9.3). The WAL records a read-only open replayed after its
   commit are not copied.
3. Each copy is the header page as the file holds it, read when the image is taken (no writer of this version
   rewrites it in place: a compaction writes a new one into its new file, §4.6), so a header with flags this build
   does not know is copied unchanged, after a check that it decodes and equals the header the file was opened with
   (a page damaged or rewritten since fails the backup as corruption); **both** slots holding that commit (as after a compaction, §4.6 step 3),
   and the frames `12288..log_end` copied byte for byte. No byte at or after `log_end` is copied (acknowledged WAL
   frames after the commit, §8.2; chunks staged for an unbound upload, §9.3), and the slots, the only bytes rewritten
   in place, are written from memory: the copy opens at exactly that commit, with no torn tail. Below a committed
   `log_end` no writer writes again (§4.7), so the bytes read are the commit's even while the writer appends. The
   frames' checksums are not checked on the way: run `verify` on the copy to check it. Where locks belong to the
   process rather than the handle (`locks_per_handle` false, §9.3; NFS-style emulated `flock`), closing any descriptor
   of the container would drop the writer lock (§4.5.1): the container's second handle is then opened once and kept
   open until the writer's container handle closes, after its lock is released. The pack's second handle closes no
   lock: its writer lock is the file beside it (§9.3). This keeps a backup from dropping the lock; it does not lift the
   limit such mounts already have: a read-only open and close of the database in the writer's own process (a
   read-only `Db`, its backup included) opens and closes descriptors of the container, and so can drop that
   process's writer lock, as any read-only open there already can (§4.5.1, ADR-0019).
4. Durable, whole or absent: each file is written to a temporary name beside its destination, its destination's name
   with `.backup.<nonce>.<n>` appended (`<dest>.backup.<nonce>.<n>`, `<dest>.blobs.backup.<nonce>.<n>`), and synced
   (data and length, §4.5.2); then hard-linked to its name, which fails if the name has appeared, and its directory
   synced, **the pack before the container**, so a crash never leaves `dest` without its pack; then the temporary
   names are removed and the directory synced. A failure undoes the links in the other
   order, the container first, syncing the directory after each removal before the next one, and stops at the first
   removal or sync that fails, so at every instant and across a crash the names left are the pack alone, both, or
   neither; then it removes the temporary files. A crash may leave `<dest>.blobs` alone (no `dest`: remove it before
   trying again) or stale temporary files, never a partial file under either name. Once both links are made, a
   temporary name that cannot be removed is logged and left (it is not part of the backup) and the backup succeeds;
   a failure of the last directory sync is an `Io` error that says the backup was written, with both files complete
   at their names but maybe not durable. So an error does not mean `dest` is free.
5. The destination is checked first without following a symbolic link: a dangling link at `dest` is a name that
   exists. A writer that a failed write poisoned (§4.5) cannot make the commit of step 2: its backup fails with
   `Poisoned`, and nothing is copied.

Besides `backup`, a manual copy is safe in these ways:
- **Closed.** Copy both files while no process has the database open read-write (read-only opens may stay: they
  write nothing to either file). This is the recommended way. `<name>.persia.lock` (Windows, ADR-0016) holds no data
  and is not copied. A copy need not take `<name>.persia.blobs.leases/` either: a copied reader lease is unlocked,
  so the copy's writer removes it as stale (§9.3).
- **A snapshot of the volume** (LVM, ZFS, a cloud disk snapshot) that takes both files at one instant, even with
  the writer open: it is the state a crash would leave, and an open recovers it as it recovers a crash (§4.5.1, §8.6).
- **With the writer open,** copy the **container first, then the pack**, each read once from its start to its end,
  and let no blob GC rewrite the pack (§9.5) and no compaction rewrite the container (§4.6) until both copies end.
  The pack's index covering a blob is written before any container byte that references the blob (a
  WAL record or a commit, §9.5), and outside a GC rewrite the pack only grows, so a pack copied after the container
  holds every blob the container copy references; any answer to §18.9 must keep that order. The other order is not
  safe: a pack copied first misses the blobs bound, then referenced by a commit, while it was being copied. A file
  copied while it is appended to may end in a torn tail, which the copy's first open truncates (§4.4).

A restore puts both files back side by side under one `<name>`.

---

## 5. Segment format

A segment is a **self-contained byte string** with its own footer, usable as a frame payload (local)
or as an independent object (remote). Segments belong to exactly one collection and never change.

### 5.1 Layout
```
[ section 0 ][ section 1 ] ... [ section N ][ footer ][ footer_len u32 ][ magic "PSEG" ]
```
Offsets in a segment are relative to its first byte (a segment is a frame payload or an object). Every section and the
footer start at a multiple of 8, after zero padding (§4.1); sections are block-framed or raw (§5.3). The last 8 bytes,
the **locator**, hold `footer_len` (the footer's length, its CRC included, at most 1 MiB) and the magic `PSEG`. A reader
fetches the segment's last 4096 bytes, which hold the whole footer of a typical segment, and the rest of the footer only
when `footer_len` says it is longer (a segment with many fields; 1024 fields of statistics alone take 16 KiB). The
footer (ADR-0027):
```
0    2   format_major         u16 = 1    (§15; another major is unsupported)
2    2   format_minor         u16 = 0    (readers never branch on it, only on flags)
4    4   reserved             MUST be zero
8    8   incompat_flags       u64        bit 0 `skip_pairs` (§5.3.2, ADR-0071; set on every segment this writer writes); any other bit is unsupported
16   8   rocompat_flags       u64        none defined: a reader may read a segment with unknown bits, a merge must not rewrite it
24   16  segment_id           u128
40   16  schema_hash          u128       §6.2.5
56   1   schema_encoding_version u8      §6.2.5
57   3   reserved             MUST be zero
60   4   schema_field_count   u32        fields the hash covers: the schema's first field_count fields (§6.2.5)
64   4   doc_count            u32        1..=2^31 (§5.4)
68   4   merge_generation     u32        0 for a flush; one more than the highest input for a merge (§5.5)
72   8   created_at           i64        microseconds since the Unix epoch, UTC
80   4   field_stats_count    u32
84   4   section_count        u32
88   16·field_stats_count     field statistics: field_id u32, docs_with_field u32, sum_field_len u64
..   24·section_count         section table: section_kind u16, reserved u16 (zero), field_id u32, offset u64, len u64
..   2+a  min_id              u16 length, then the smallest document id in the segment (byte order)
..   2+b  max_id              u16 length, then the largest
..   4    crc32c              u32 over every footer byte before it
```
There is no deleted count: deletions live outside the segment (SPEC §8.3). Field statistics list every `text` and
`keyword` field below `schema_field_count`, in ascending field id, including those no document has (zeros):
`docs_with_field` counts the documents with at least one token (`text`) or value (`keyword`) in the field, and
`sum_field_len` sums the field lengths of §5.3.4. The section table lists every section in segment order, which is
ascending `(field_id, section_kind)`: a field's sections in kind order, field by field, then the segment-level sections
(`field_id` `0xFFFF_FFFF`, §5.3). `min_id`/`max_id` allow routing and pruning by document id. A reader checks the
locator, bounds `footer_len`, and verifies the CRC before it uses any other footer field. Then each of these is
corruption:
- `footer_len` below 98 (the 88-byte fixed part, two ids of at least 1 byte with their `u16` lengths, and the
  CRC) or above 1 MiB, or a footer start (`len − 8 − footer_len`) that is negative or not a multiple of 8; bytes
  between `max_id` and the CRC (the CRC is the footer's last 4 bytes, so `max_id` must end exactly there);
- a non-zero reserved byte; `doc_count` outside `1..=2^31`; `schema_field_count` above the current schema's field
  count, or a schema hash other than its hash over that many fields (§6.2.5);
- `field_stats_count` other than the number of `text` and `keyword` fields below `schema_field_count`, or statistics
  out of field order, of another field type, or with `docs_with_field > doc_count`;
- a section table not in strictly ascending `(field_id, section_kind)`; a section whose offset is not a multiple of
  8, that starts before the previous one ends or 8 or more bytes after it, or that ends after the footer start (or
  more than 7 bytes before it); non-zero padding (no read uses the padding bytes, so a reader that fetches ranges
  leaves them to verification, §8.6, and `Segment::verify` checks them; ADR-0073);
- `min_id` or `max_id` outside 1..=512 bytes, or `min_id > max_id`.

### 5.2 Blocks
All large sections are split into **fixed-size logical blocks (default 16 KiB uncompressed)**, each
with a header holding its CRC32C, codec and lengths (layout below). Blocks are independently decodable ⇒ range requests
and per-block caching work on object storage.

**Codecs** (ADR-0005). Every block names its codec in the `codec` byte of its header:

| `codec` | Name | Payload |
|---|---|---|
| 0 | `None` | the bytes as is; length must equal `uncompressed_len` |
| 1 | `Zstd` | exactly **one** zstd frame (RFC 8878, magic `0xFD2FB528`) whose header declares a content size equal to `uncompressed_len`; no skippable frames, no trailing bytes. Writers set neither a dictionary id nor the frame checksum (the block CRC covers the bytes); readers accept a checksum, and a frame that needs a dictionary fails to decode |

Any other value is corruption. Readers apply a **decompression-bomb guard**: the caller passes the largest
`uncompressed_len` it accepts (for blocks, the section's block size), and a larger value is rejected before any
allocation or decoding. A payload that expands, or declares that it expands, to another length is corruption.
Writers choose the codec per block (e.g. `None` when zstd does not shrink it); the zstd level is not recorded.
Frame payloads compress with the same zstd rules (SPEC §4.4). Which `section_kind`s are block-framed is in §5.3.

**Block layout** (ADR-0006). A block is a 16-byte header followed by its payload; blocks are byte-aligned
and not padded:
```
0   4  crc32c            u32  over bytes 4 up to the block's end (from the block table): the rest of the
                              header and the payload
4   1  codec             u8   (table above)
5   3  reserved          MUST be zero
8   4  uncompressed_len  u32
12  4  stored_len        u32  (payload length)
16  ..  payload           stored_len bytes
```
The CRC is verified before any other field is interpreted; its range comes from the block table, not from
`stored_len`. In this section "block" means such a framed block, not the 128-docid postings blocks or 1024-value
FOR blocks of §5.2.1, which are encoded inside a framed block's stream.

**Block-framed sections** (ADR-0006). A block-framed section stores a logical byte stream of `total_len`
bytes cut into blocks of `block_size` uncompressed bytes: block `i` holds stream bytes
`[i·block_size, min((i+1)·block_size, total_len))`, so every block but the last is full, the last holds
`1..=block_size` bytes, and an empty stream has no blocks. Stream position `p` is in block `p div block_size`.
The blocks are followed by the **block table**, which ends the section:
```
[ block 0 ][ block 1 ] ... [ block n-1 ][ block table ]

block table (8·n + 24 bytes)
0      8·n  block_end    u64 each: end of block i, relative to the section start
                         (block 0 starts at 0, block i at block_end[i-1])
8n     8    total_len    u64
8n+8   4    block_size   u32  (1..=1 MiB, i.e. at most 1048576)
8n+12  4    block_count  u32  (n)
8n+16  4    reserved     u32  MUST be zero
8n+20  4    crc32c       u32  over table bytes 0..8n+20
```
A reader reads `block_count` from the fixed 24-byte trailer, checks that the table fits in the section, then
verifies the table CRC before using any other field. The following are corruption: a `block_size` outside
`1..=1 MiB`; `block_count ≠ ceil(total_len / block_size)`; a block shorter than its 16-byte header; a block
longer than its header plus `block_size`; a last `block_end` (or `0` when `n = 0`) other than the table's start.
The length bound means fetching one block never costs more than `16 + block_size` bytes, whatever its header
says; writers store a block as `None` when zstd would not shrink it, which keeps every block within it. When
block `i` is decoded, its header must agree with the table: `stored_len = block_end[i] - start - 16`, and
`uncompressed_len` equals the length the formula above gives for block `i`. A block's errors name its index.

The table's `block_size` is the decompression-bomb limit for its blocks, so a reader needs nothing outside
the section to decode it (no footer field). Any reader may use a smaller limit of its own.
Records in a block-framed section are addressed by stream position, not by block, and every offset that points
into a block-framed section (from TermInfo, Skip, ...) is a stream position. So a record may span blocks: a
reader decodes every block that overlaps the record. In particular a DocStore row may be larger than one
block (rows are addressed through a record array, §5.3.6). Whether a section is block-framed is
fixed by its `section_kind` (SPEC §5.3), and each block names its own codec, so the section
table has no `codec` field.

### 5.2.1 Integer codecs
Building blocks of the Postings, Freqs, Skip and Columns sections (SPEC §5.3), ADR-0004. They live inside
blocks, so they are byte-aligned (the 8-byte alignment of SPEC §4.1 applies to frames and sections). Every
width, count and length below is validated before use; anything out of range is corruption.

**Delta coding (sorted `u32`).** A strictly increasing sequence `v0 < v1 < ...` is stored as gaps
`g_i = v_i - v_(i-1) - 1`, where `v_(-1)` is the previous block's last value, or `-1` for the first block of
a list (so the first gap is `v0` itself, and consecutive ids cost 0 bits). A decoded value above `u32::MAX`
is corruption.

**Bit-packed block (128 × `u32`, width `w` in `0..=32`).** Exactly `16·w` bytes, read as `4·w` little-endian
`u32` words; word `k` is lane `k mod 4`, row `k div 4`. Value `i` belongs to lane `i mod 4`, slot `i div 4`.
Each lane is a little-endian bit stream made of its `w` words (row 0 first, least significant bit first), and
slot `j` holds bits `[j·w, (j+1)·w)`. (This is the SIMD-BP128 "vertical" layout: one row is one 128-bit SIMD
word, so a vectorised decoder reads the same bytes as the scalar one.) Writers use the minimal width, the
bit length of the largest value; a width above 32 is corruption.

**Postings blocks.** A posting list of `n` docids is `n div 128` full blocks, then a tail block if
`n mod 128 > 0`. Docids are delta coded across the whole list.
```
full block                                  tail block
0  4  last_docid u32 (absolute)             0  1  count  u8 (1..=127)
4  1  width      u8  (0..=32)               1  .. count gaps, varint u32 each
5  16·width  bit-packed gaps
```
`last_docid` lets a reader skip a full block without unpacking it. It must be at least `prev + 128` (127 for
a list's first block), checked when the header is read, whether the block is skipped or decoded. It must also
equal the block's last decoded docid. A violation of either is corruption. So a list stays strictly increasing
however skipping and decoding are mixed. A tail's `count` must equal the term's `df mod 128`. Docids must be
below the segment's `doc_count` (SPEC §5.4). The section reader checks both; the block codec cannot.
Block-max data (the bounding pairs, `max_tf` and `min_norm` among them) is not part of these blocks: it lives only in the Skip section. Term
frequencies live in the Freqs section, in blocks aligned with these (§5.3.2).

**Frame-of-reference (FOR) block (numeric columns).** A column is cut into FOR blocks of exactly 1024
values; only the last may be shorter. So docid `d` is value `d mod 1024` of block `d div 1024`. Each block
stores its values as offsets from their minimum, horizontally bit-packed so any value can be read in O(1):
```
0   8  min    u64  (order-preserving key, below)
8   4  count  u32  (1..=1024)
12  1  width  u8   (0..=64)
13  ceil(count·width / 8) bytes
```
Value `i` is `min + (bits [i·w, (i+1)·w) of a little-endian, least-significant-bit-first bit stream)`. The unused
high bits of the last byte are zero. A count outside `1..=1024` or a value above `u64::MAX` is corruption. The column reader checks that every block
but the last has `count = 1024` and that the counts sum to the segment's `doc_count`; a mismatch is corruption.
Writers use the true minimum and the minimal width.

**Order-preserving keys.** Signed and floating-point columns are stored as `u64` keys whose unsigned order is
the value order. `i64`: flip the sign bit. `f64` (the IEEE-754 bits): if the sign bit is clear, set it;
otherwise invert all bits. This matches `f64::total_cmp` (`-0.0 < +0.0`, and NaNs sort at the ends), and every
bit pattern round-trips exactly. Writers never key `-0.0`, NaN or an infinity in an `f64` column, nor a
`datetime` outside its §6.4.1 range: a document holds none of them (§6.4.1). A document's key that
decodes to one is corruption. A reader that decodes one value at a time need not check it; a check of the whole segment
(every column read in full, as `persia inspect segment --verify` does) must report it. A document without a value
holds an unspecified key (§5.3.5), which is not checked.
*Amendment (2026-11-27, review of ROADMAP 10.1.29–10.1.31):* a sorted search checks each key it states as a hit's sort
value (§7.4, the value its cursor holds): a key no document can hold (a `bool` other than 0 or 1, and the keys above) is
the corruption of the column at the hit's docid, never a value of the response.

### 5.3 Sections (per segment)
| Section | `section_kind` | Per | Framed | Content | Encoding |
|---|---|---|---|---|---|
| `TermDict` | 1 | text/keyword field | raw | term → index into TermInfo | FST (§5.3.1) |
| `TermInfo` | 2 | text/keyword field | block | `{postings_off, freqs_off, skip_off, positions_off, ttf, df}` | fixed-width records (§5.3.1) |
| `Postings` | 3 | text/keyword field | block | doc ids | blocks of **128** delta-coded, bit-packed; tail block varint (§5.2.1) |
| `Freqs` | 4 | text/keyword field | block | term frequencies | blocks of 128 bit-packed, aligned with Postings (§5.3.2) |
| `Skip` | 5 | text/keyword field | block | per block: `last_docid`, offsets, the bounding pairs (`max_tf`, `min_norm` among them) | fixed-width entries; enables skipping and block-max WAND (§5.3.2) |
| `Positions` | 6 | text field (opt-in) | block | token positions | delta + bit-packed; only if field has `positions: true` (§5.3.3) |
| `Norms` | 7 | text field | block | quantized field length per doc (1 byte, Lucene-style) | array (§5.3.4) |
| `Columns` | 8 | keyword/i64/f64/datetime/bool field | block | doc values for filter/sort/facet | keyword = dictionary + ords; numerics = FOR; bool = roaring (§5.3.5) |
| `DocStore` | 9 | segment | block | stored fields of documents (CBOR, §6.4.2) | record array, zstd blocks (§5.3.6) |
| `IdMap` | 10 | segment | raw | external id → internal `docid` | FST (§5.3.6) |
| `IdList` | 11 | segment | block | internal `docid` → external id | record array, uncompressed blocks (§5.3.6) |
| `BlobRefs` | 12 | segment | block | docid → blob_ref | record array, uncompressed blocks (§5.3.6) |

Deleted docids are **not** a segment section: segments are immutable, so deletions are stored in
tombstone sidecars (SPEC §8.3).

**Framing** (ROADMAP 5.2.9, ADR-0027). A *block* section is block-framed (§5.2): offsets into it are stream positions.
A *raw* section is its payload followed by a `u32` CRC32C of the payload: the two FSTs, which are read whole and used
in place. A CRC proves only that the bytes are the ones written, so a reader checks an FST's structure before using
it: header version 3; nodes laid out back to back from the end of the 16-byte header to the root, whose last byte is
the one before the footer; packed sizes of at most 8 bytes; every transition pointing to the last byte of a node below
its own, or to the empty node (so no cycles); transitions in strictly increasing byte order, with an index (when
present) that agrees with them; output sums that fit a `u64` along every path; every node but an empty map's root
holding at least one key (a stream walks every path, and a few hundred bytes of keyless nodes can hold 2^60 paths;
ROADMAP 15.2.48); and a key count equal to the keys the nodes hold. Anything else is corruption, as is a path longer
than the longest key of §5.3.1 and §5.3.6. A reader checks a raw section's CRC when it opens the segment, and an
FST's structure and values (§5.3.1, §5.3.6) at the FST's first use, once (ROADMAP 15.2.13, ADR-0072): a segment
whose FST is damaged behind a valid CRC opens, every read that uses that FST is corruption, and `Segment::verify`
checks every FST (a database's open leaves them to their first use; what it publishes after the open is checked when
it does, §8.6). Any other `section_kind` is corruption (a new kind needs an `incompat_flags` bit), and so is a
kind under a field of the wrong type, two sections with the same `(section_kind, field_id)`, or a `field_id` at or above
`schema_field_count` (other than `0xFFFF_FFFF` for the segment-level kinds 9–12, which use nothing else).

**Presence.** A section that would hold nothing is left out, and readers treat a missing one as empty:
- a `text` field with at least one token in the segment has TermDict, TermInfo, Postings, Freqs and Norms, Positions
  if `positions: true`, and Skip if some term has `df ≥ 128`; with none, it has no sections;
- a `keyword` field with at least one value has TermDict, TermInfo, Postings, Freqs, Columns, and Skip as above;
- an `i64`, `f64`, `datetime` or `bool` field with at least one value has Columns; a `stored` field has none;
- every segment has DocStore, IdMap and IdList, and BlobRefs if a document has a blob.

#### 5.3.1 Term dictionary
`TermDict` is an FST (the `fst` crate's map format, version 3) whose keys are the field's terms (UTF-8 bytes, in byte
order) and whose value is the term's ordinal: its rank in that order. A `keyword` field's terms are its values, so no
path of its FST is longer than the longest keyword value (32 KiB, §6.4.1). A `text` field's terms are analyzer tokens,
bounded by the same 32 KiB: a builder rejects a document whose analyzer yields a longer token (an analyzer need not
apply the length guard of §6.3.1, and the guard's limit is the analyzer's). In any `TermDict`, a path longer than
32 KiB is corruption. `TermInfo` is the stream of one 56-byte record per term, record `i` at position `56·i`:
```
0   8  postings_off   u64  start of the term's list in Postings
8   8  freqs_off      u64  start of its frequencies in Freqs
16  8  skip_off       u64  start of its entries in Skip; 0 when df < 128 (no entries)
24  8  positions_off  u64  start of its positions in Positions; 0 without Positions
32  8  ttf            u64  sum of the term's frequencies
40  4  df             u32  documents with the term, ≥ 1
44  4  max_tf         u32  largest frequency of the term in any document
48  1  min_norm       u8   smallest norm byte (§5.3.4) of the term's documents; 0 for a keyword field
49  7  reserved       MUST be zero
```
`max_tf` and `min_norm` bound the term's score before its list is read (MaxScore and block-max WAND, §7.3), without
scanning its Skip entries; they are the largest `max_tf` and the smallest `min_norm` of those entries when it has
them (§5.3.2). The record keeps this one loose pair (ROADMAP 15.2.33 changed the block entries, not it): it is the whole-list
bound, the one `MaxScore` prunes by, a phrase's bound and the bound of a list shorter than a block, and tightening
it is ROADMAP 15.2.37.
A `text` field's terms are the token texts of its analyzer (§6.3); a `keyword` field's are its values, as they are.
Lists MUST be written in term order, back to back: the `postings_off`, `freqs_off` and (with Positions)
`positions_off` of record `i + 1` are where term `i`'s data ends in those streams, and the last term's ends at the
stream's end; likewise the `skip_off` of each term with `df ≥ 128` is where the previous such term's entries end. A reader finds a list's length that way; anything
else is corruption, as is a `df` of 0, an offset past its stream, `skip_off` other than 0 when `df < 128`, or
`positions_off` other than 0 without Positions.

#### 5.3.2 Postings, freqs and skip entries
A term's postings are the blocks of §5.2.1. Its frequencies (`tf ≥ 1`, occurrences of the term in the document's
field) are stored as `tf − 1`, in blocks aligned with the postings blocks: a full block is a width byte then 128
values bit-packed as in §5.2.1 (`16·width` bytes); the tail is `df mod 128` varints, without a count. In general, a
**run** of `n` values is `n div 128` such packed groups followed by `n mod 128` varints.

A term with `df ≥ 128` has one `Skip` entry per postings block, tail included (`ceil(df / 128)` entries). With
`incompat_flags` bit 0, `skip_pairs` (§5.1; ROADMAP 15.2.33, ADR-0071), an entry is 48 bytes:
```
0   4  last_docid      u32  the block's last docid
4   8  postings_off    u64  the block's start in Postings
12  8  freqs_off       u64  its start in Freqs
20  8  positions_off   u64  its run's start in Positions; 0 without Positions
28  20 pairs           4 × (tf u32, norm u8): the block's bounding pairs, below; unused ones zero, after the used ones
```
**Bounding pairs.** A pair `(tf, norm)` *covers* a document when the document's frequency is at most `tf` and its
norm byte (§5.3.4) is at least `norm`. §7.2's score is monotonic in the frequency and antitone in the norm byte, so a
pair's score, computed as a document's with any statistics, is at least the score of every document it covers. An
entry's pairs MUST together cover every document of the block: the largest of their scores then bounds every score
in the block (§7.3), exactly and under any later average field length, `k1` or `b`, as the single pair of the
layout without the flag does. They are ordered by `tf` strictly decreasing and `norm` strictly decreasing too (so no
pair covers another), at least one and at most four; the first's `tf` is the block's **`max_tf`**, its largest
frequency (MUST equal it: the decoder of §5.2.1 checks the frequencies against it), and the last's `norm` its
**`min_norm`**, its smallest norm byte (MUST equal it; 0 in a `keyword` field, where every pair's `norm` is 0).
A writer stores the block's *frontier*: the documents' `(tf, norm)` pairs that no other document's pair covers, so
the bound is the score a document of the block has (tight; the one loose pair was the score of a document that
would have both the block's largest frequency and its shortest field, which a block of a common word almost never
holds: `docs/perf/2026-12-02-term-p99.md` §5). A frontier longer than four is merged into at most four groups of
neighbouring pairs, each stored as the pair covering its group (the largest `tf`, the smallest `norm`), the groups
chosen as the ones whose bound is tightest under the segment's own statistics (ADR-0071; the choice is the writer's,
deterministic in the documents, so §5.5's byte identity holds; a reader needs only the MUSTs above). A reader checks
the order, the count, the consistency with the TermInfo record (every `tf` in `1..=max_tf` of the term, every `norm`
at or above its `min_norm`), and the frequencies and norms it reads against the pairs (§7.3); `Segment::verify`
checks that the pairs cover every document of the block.

Without the flag (a segment written before ROADMAP 15.2.33) an entry is 40 bytes, with one pair:
```
0   4  last_docid      u32  the block's last docid
4   4  max_tf          u32  largest frequency in the block
8   8  postings_off    u64  the block's start in Postings
16  8  freqs_off       u64  its start in Freqs
24  8  positions_off   u64  its run's start in Positions; 0 without Positions
32  1  min_norm        u8   smallest norm byte of the block's documents (§5.3.4); 0 for a keyword field
33  7  reserved        MUST be zero
```
`(max_tf, min_norm)` covers every document of the block, so the rules above hold with it as the block's only pair;
the writer of this version never writes this layout. In either layout the first entry's offsets equal the
TermInfo's. A shorter list is one tail block and needs none: the TermInfo's `(max_tf, min_norm)` is its pair.

#### 5.3.3 Positions
A token's position is its position in its value (§6.3.1) plus the value's base. `base_0 = 0` and
`base_(i+1) = base_i + end_i + 100` (`POSITION_GAP`), where `end_i` is one more than the largest position of a token
of value `i` within that value, or 0 when it has none: so a phrase never matches across values. A position above
`u32::MAX` is not representable; the builder rejects the document. For each postings block of a term, its documents'
positions form one run (§5.3.2) of `Σ tf` values: per document, in docid order, its `tf` positions in non-decreasing order (stacked tokens may share
one), the first as is and each next one as the difference to the previous (0 for a repeat). Each block's run starts at its Skip entry's
`positions_off` (the first at the TermInfo's).

#### 5.3.4 Norms
The **field length** is the number of tokens the analyzer produced for the field, all values together (for a
`keyword` field, which has no Norms, the number of values). `Norms` is `doc_count` bytes, byte `d` the norm of docid
`d`, 0 for a document without tokens. A length `n` is stored as Lucene's `SmallFloat.intToByte4`: `n` itself below
24; otherwise `24 + c` where, for `x = min(n, 2^31 − 1) − 24` of bit length `k`, `c = x` when `k < 4`, else
`c = ((x >> (k − 4)) & 7) | ((k − 3) << 3)`. A byte `b ≥ 24` stands for `24 + v`, `v = c` when `c < 8`, else
`v = ((c & 7) | 8) << ((c >> 3) − 1)` (`c = b − 24`). Encoding rounds down: the decoded length is exact below 40,
never above `n`, and below it by less than `(n − 24) / 8` (under 12.5 %). The code is monotonic, so `min_norm` bounds
a block's shortest field.

#### 5.3.5 Columns
A `Columns` stream starts with a tag byte and 7 zero bytes. A **FOR column** of `count` values is `count u64`, then
the end of each of its `ceil(count / 1024)` FOR blocks (`u64`, relative to the first block), then the blocks (§5.2.1);
every block but the last has 1024 values. A **bitmap** is `len u64` then `len` bytes of a roaring bitmap in the
portable serialization format; a **presence** bitmap of length 0 means every document has a value.
- **Numeric** (tag 1; `i64`, `f64`, `datetime`): presence, then a FOR column of `doc_count` order-preserving keys
  (§5.2.1). A document without a value holds an unspecified key (writers store its block's minimum).
- **Bool** (tag 2): presence, then the bitmap of the documents whose value is `true` (always written, so its `len` is
  never 0; a subset of the present ones).
- **Keyword** (tag 3): `starts_off u64` and `ords_off u64`, where the two FOR columns below start (stream positions,
  so a reader fetches any part without reading what precedes it); the dictionary, `count u64` (at least 1), `count`
  value ends (`u64`, relative to the first value), the values (distinct, strictly increasing bytes; ord `i` is value `i`); then a FOR column of `doc_count + 1` starts and
  a FOR column of ords: document `d` has ords `starts[d]..starts[d+1]`, strictly increasing (its distinct values). An
  empty list holds no ords, so it reads as missing. `starts[0] = 0`, starts never decrease, the last start is the number
  of ords, and every ord is below `count`.

Anything else is corruption: an unknown tag, non-zero reserved bytes, a FOR column whose `count` differs from the
one stated above or whose block ends do not increase, a bitmap that does not deserialize or holds a docid at or above
`doc_count`, trailing bytes after the last part.

#### 5.3.6 Documents, ids and blobs
A **record array** of `n` records is `n` record ends (`u64`, relative to the first record), then the records
back to back: record `d` spans `[end[d−1], end[d])` (`end[−1] = 0`). `DocStore` holds the documents' rows (§6.4.2),
`IdList` their ids (UTF-8 bytes) and `BlobRefs` their `BlobRef` encodings (§9.1), empty for a document without a blob;
each has `doc_count` records, in docid order. A record may span blocks (§5.2). Ends that decrease, or a last end
other than the stream length minus `8·n`, are corruption, and so is an empty `IdList` record or a non-empty `BlobRefs`
record that is not exactly one `BlobRef` encoding. The codec is the writer's per block (§5.2), and a reader takes
either: today's writer stores `DocStore` blocks with `Zstd` and `IdList` and `BlobRefs` blocks with `None` (ROADMAP
15.2.26: a zstd decode of an ids block cost a `projection: "none"` hit more than the row read it replaced, on a
small block cache, `docs/perf/2026-11-30-record-reads.md`); segments written before have `Zstd` there where zstd
shrank a block, and read the same. `IdMap` is an FST from each id to its
docid; no path of it is longer than the longest id (512 bytes, §6.4.1), and a segment holds an id at most once (the builder rejects a duplicate; the memtable keeps one version per id, and a flush tombstones the older segments' copies, §8.3).

### 5.4 Internal doc ids
`docid` is a segment-local `u32`, dense `0..doc_count`. Segments MUST NOT exceed `2^31` docs.
Doc order within a segment is insertion order unless the collection declares `index_sort` (optional, post-v1).

### 5.5 Merging
Merging reads N segments, drops tombstoned docs, remaps docids, and writes one new segment
(fresh statistics). Merge policy: tiered (see 8.5).
The inputs' live documents keep their order, input by input in the plan's order (§8.5). Nothing is analyzed
again: postings, frequencies and positions are copied with their docids remapped, and column values, `DocStore` rows
(as stored, ADR-0023), ids and blob references are copied as they are. Every statistic (term statistics, norms, field
statistics) is computed from what was copied, so the merged segment is byte for byte the segment a flush of the
same documents in the same order writes, with the same `segment_id`, `created_at` and `merge_generation`, whenever a
flush accepts them; rows that a flush would reject (extras of a collection that became `strict`, §6.4.2) are copied as
stored all the same. Each input's terms are added to one dictionary that the writer sorts, as for a flush. The output
uses the collection's current schema; an input written before fields were added (§6.2.4) has no values for them, and
every input must be read with that schema. A merge refuses an input with unknown `rocompat_flags` (§5.1) and an id
live in two inputs (a commit leaves at most one, §8.3). A merge reads its inputs as any reader does, without
`verify`: damage only `verify` finds is copied (and found by verifying the merged segment, which happens before a
commit adds it, ROADMAP 6.5.3), except an `IdList`, `IdMap` or `BlobRefs` that disagrees with the rows, which the
rows override (ADR-0031, ROADMAP 6.5.2). It first checks every FST of its inputs (§5.3), the `IdMap` it does not
read included, so an FST that breaks §5.3 fails the merge as corruption (ROADMAP 15.2.13, ADR-0072).

---

## 6. Schema, collections, documents

### 6.1 Field types
| Type | Indexed as | Notes |
|---|---|---|
| `text` | analyzed terms + norms (+positions opt-in) | BM25F candidate |
| `keyword` | exact term, doc values | filters, facets, sort |
| `i64`, `f64` | doc values (+ range via column scan/skip) | |
| `bool` | doc values | |
| `datetime` | `i64` microseconds UTC | |
| `stored` | DocStore only | not searchable |

Every document additionally has: `id` (string, ≤ 512 bytes, unique per collection) and optional `blob` (SPEC §9).

### 6.2 Collection definition
```jsonc
{
  "name": "products",
  "fields": {
    "title": { "type": "text", "analyzer": "es", "boost": 3.0, "positions": true, "k1": 1.2, "b": 0.75 },
    "body":  { "type": "text", "analyzer": "es", "boost": 1.0 },
    "brand": { "type": "keyword", "facet": true },
    "price": { "type": "f64" },
    "sales": { "type": "i64" }
  },
  "ranking": { "static_rank": { "field": "sales", "weight": 0.1, "fn": "log1p" } },
  "relaxation": { "enabled": true, "min_results": 1, "levels": "default", "fallback": "static_rank" },
  "synonyms": [["tv","television"]]
}
```
- Schema is **declared at creation**. Adding fields is allowed (existing docs read as missing); changing a field type is NOT
  (§6.2.4).
- Schema hash is recorded in every segment; the manifest holds the current schema (§6.2.5).

#### 6.2.1 Keys, names and limits
The definition is parsed **strictly**: an unknown key at any level, a duplicate key, or an option that does not apply to
the field's type is an error, never ignored (ADR-0022). Every level is a JSON object: the positional array form serde would
otherwise accept is rejected. A definition is at most 4 MiB of JSON.

| Key | Required | Default | Rule |
|---|---|---|---|
| `name` | yes | | 1–64 bytes, `[a-z][a-z0-9_-]*` (it appears in storage keys, §10.1) |
| `fields` | yes | | object, at most **1024** fields |
| `ranking` | no | no static rank | §6.2.3 |
| `relaxation` | no | all defaults | §6.2.3 |
| `synonyms` | no | `[]` | at most 10 000 groups; a group has 2–64 distinct terms; a term is 1–256 bytes, not only Unicode `White_Space`, without control characters; at most 1 MiB of terms in total. Stored as given; analyzed by the L1 level (§7.6) |
| `strict` | no | `true` | unknown document fields rejected (`true`) or kept as `stored` (`false`), §6.4 |

Field names are 1–64 bytes, `[A-Za-z][A-Za-z0-9_]*`. Names starting with `_` are reserved for the engine, and so are `id`
and `blob` in any letter case (every document has them, §6.1).

Every field has a **field id** (`u32`), the number segments use for it. A definition gives either no `id` (the engine
assigns `0..n` in ascending byte order of the names, so the order of keys in the JSON never matters) or an `id` on every
field, which must then be exactly `0..n`. The engine writes the ids when it serializes a schema.

#### 6.2.2 Field options
| Type | Options (default; valid range) |
|---|---|
| `text` | `analyzer` (`"standard"`), `boost` (`1.0`; `0 < boost ≤ 1000`), `positions` (`false`), `k1` (`1.2`; `0 ≤ k1 ≤ 10`), `b` (`0.75`; `0 ≤ b ≤ 1`), `stored` (`true`) |
| `keyword` | `facet` (`false`), `stored` (`true`) |
| `i64`, `f64`, `bool`, `datetime` | `stored` (`true`) |
| `stored` | none (always stored, never indexed) |

`stored: false` keeps the value out of the `DocStore` (it is indexed but `get` does not return it). Floats must be finite;
`-0.0` reads as `0.0`. `analyzer` names a built-in analyzer (§6.3.3) or one registered with the `AnalyzerRegistry` the
definition is read with (`AnalyzerRegistry::register`, `CollectionSchema::from_json_in`; ROADMAP 6.6.8, ADR-0059), as
`"name"` (its current version; for a registered one, its highest registered version) or `"name@version"`; the engine
writes `"name@version"`, so a stored schema pins the version it was indexed with. A registered name has the shape of a
built-in name (§6.3.3): `register` refuses any other, and every built-in name at every version. A registered analyzer
is stored and hashed exactly as a built-in one (§6.2.5). A definition naming an analyzer or version that is neither
built in nor registered is rejected (unknown analyzer); a built-in name never resolves to a registered analyzer.
A stored schema (§8.7) is read without a registry, and its `analyzer` is:
- a version this build lacks of a built-in name (`es@2` read by a build that only has `es@1`): written by a newer
  build. Like an unknown format feature (§15), it is reported as *unsupported*, never as corruption, and as with
  one the whole manifest is then unsupported: a build cannot open a database one of whose collections it cannot
  analyze, since it could neither query that collection nor keep it intact on its next commit;
- any other well-formed `name@version` (a name of that shape, a canonical version): a registered analyzer, and the
  schema decodes. A database is opened with a registry (`DatabaseOptions::registry`, the one `ReadOnlyDatabase::open`
  takes), to which every built-in analyzer is added. If it lacks the analyzer, the open fails with
  `DatabaseError::UnregisteredAnalyzer` before any segment is read, for the same reason; that is not corruption
  either. The open cannot tell a registered analyzer from a newer build's built-in it lacks (`nl@1`): both are
  unregistered to it. A build from before registered analyzers reads such a schema as written by a newer build
  (unsupported), since the name has built-in shape. Two opens are the exception, for a tool that has the built-ins
  only: a read-only open that skips analysis (`ReadOnlyDatabase::open_skipping_analysis`, ROADMAP 6.6.8, §8.6) and
  the compaction-only open (`CompactOnlyDatabase`, §4.6, ADR-0068) index such a field with a stand-in that emits no
  token, and the latter never commits a memtable so indexed (it refuses a WAL with a record of such a collection,
  §8.6);
- a malformed one (`es@01`, `ES@1`): corruption.

#### 6.2.3 Ranking and relaxation
`ranking.static_rank` (optional): `field` (required: an `i64`, `f64` or `datetime` field), `weight` (`1.0`;
`0 ≤ weight ≤ 1000`), `fn` (`"log1p"` or `"linear"`, default `"log1p"`). The scorer adds `weight · fn(v)` (§7.2), where `v` is the field's value as
a float (`datetime`: microseconds since the epoch, as stored). Both functions see only `max(v, 0)`: `log1p(v)` is
`ln(1 + max(v, 0))` and `linear(v)` is `max(v, 0)`. A document without the field, or whose value is not finite,
contributes 0, and a product above `f64::MAX` saturates at `f64::MAX`, so the contribution is always finite and never
negative.

`relaxation` holds the collection defaults of the cascade (§7.6); a query's `relax` overrides them:

| Key | Default | Rule |
|---|---|---|
| `enabled` | `true` | `false` runs L0 only |
| `min_results` | `1` | `1–10 000` |
| `levels` | `"default"` | `"default"` (every level after L0, as the engine defines them) or an array of `"synonyms"`, `"drop_terms"`, `"prefix"`, `"fuzzy"`: distinct, in cascade order. L0 always runs and is not listed; L5 is `fallback`. `[]` runs L0, then the fallback (and L6 with `filters: "last_resort"`) |
| `fallback` | `"static_rank"` | `"static_rank"` or `"none"`; without `ranking.static_rank`, `static_rank` returns the most recently indexed documents, recent by where the index holds them, not by write time (§7.6 L5) |
| `fill` | `false` | §7.6 |
| `filters` | `"never"` | `"never"` or `"last_resort"`: the explicit opt-in to the filter step, after every other level (§7.6) |
| `budget_ms` | `50` | `1–60 000` |

#### 6.2.4 Evolution
A new definition replaces the current schema when, matching fields **by name**:
- the collection `name` is the same;
- every current field is still present (fields are never removed in v1) with the same `type`, `analyzer` (name and
  version), `positions`, `facet` and `stored`: these shape what is indexed, so changing them needs a reindex into a new
  collection (§6.3);
- added fields are allowed: they get the next ids in ascending byte order of their names, and documents indexed earlier
  read as missing them. Ids in the new definition are ignored (they are internal): existing fields keep theirs.
- an `analyzer` given without a version binds to the version the field has (its stored version, which may be
  superseded) when it names the same analyzer, so
  re-applying an unchanged definition after a release adds a newer analyzer version is not a change (the field keeps
  its version); a pinned different version (`"es@2"` for a field at `es@1`) or another analyzer still is.

`boost`, `k1`, `b`, `ranking`, `relaxation`, `synonyms` and `strict` may change freely: they act at query or write time.

#### 6.2.5 Canonical encoding and schema hash
The **schema hash** identifies what a segment was indexed with: XXH3-128 (§4.1's fixed variant) of the canonical
encoding of the collection's *index definition*: its name and, per field, everything §6.2.4 forbids changing. Query-time
settings (`boost`, `k1`, `b`, `ranking`, `relaxation`, `synonyms`, `strict`) are not covered, so tuning them keeps the hash.
```
u8      encoding_version = 1
str     collection name                  (str = varint u32 byte length + UTF-8 bytes)
varint  field_count
per field, in ascending field id (ids are 0..n, so the id is the position):
  str     name
  u8      type        1 text · 2 keyword · 3 i64 · 4 f64 · 5 bool · 6 datetime · 7 stored
  varint  option_count
  per option, in ascending tag:  u8 tag, value
          1 analyzer   str name, varint u32 version    (text)
          2 positions  u8 0|1                          (text)
          3 facet      u8 0|1                          (keyword)
          4 stored     u8 0|1                          (every type but stored)
```
Varints are §4.1's LEB128. Every encoding-version-1 option of the field's type is written, defaults included. The encoding is frozen: a
later option gets a new tag and is written only when its value differs from the behavior before the option existed, so an
older schema keeps its hash; anything else is a new `encoding_version`. Golden vectors pin the hash (ADR-0022).
A segment records the hash, its `encoding_version` and the number of fields it was indexed with (§5.1). Evolution only
appends fields and never changes what the hash covers (§6.2.4), so the hash of any earlier version is the current
schema's hash over its first `field_count` fields: a reader verifies an old segment against the current schema alone.
Readers keep the encoder of every `encoding_version` they accept.

### 6.3 Analyzers
Pipeline: `char_filter* → tokenizer → token_filter*`. Char filters rewrite the field value before tokenization, and
the analyzer maps token spans back to the original value (§6.3.1); no built-in analyzer has one.
Built-ins (§6.3.3): `standard` (Unicode UAX#29 words, NFKC, lowercase), `keyword`, `whitespace`, and the language
analyzers `en`, `es`, `pt`, `fr`, `de` and `it` (stopwords + Snowball stemmer + accent folding).
Analyzers are looked up by name and version (`persia_analysis::AnalyzerRegistry`), which holds the built-ins and
those a caller registers (`AnalyzerRegistry::register`, §6.2.2). Analyzer name+version is recorded
in the schema (§6.2.2); a released version never changes its chain or its own tables (stopword lists, stemmer
rules), so any change to a built-in analyzer is a new version. A caller must keep the same promise for the versions it registers; the engine cannot check it. Only a change of the Unicode data or algorithms the build uses (a Unicode version bump, or a
dependency or toolchain update that fixes them within one) can change a released version's output, and the analyzer
then gets a new version that supersedes it (§6.3.1). This holds as far as the fingerprints of §6.3.1 see: a change visible only
outside their probe contexts could move an output unversioned. Changing a field's analyzer requires a reindex into a new collection
(§6.2.4).

#### 6.3.1 Tokens and tokenizers
A token is `{text, start, end, position}`. `start..end` is its byte span in the field value, on UTF-8 character
boundaries; a tokenizer sets `text` to that span of its input, and token filters may rewrite `text` but never the
span, so the span always points at the characters the token came from (through char filters, which change the
tokenizer's input, the analyzer maps spans back to the original value, see below). `position` counts tokens from 0 within one value;
a filter that removes a token leaves a gap, so a phrase never matches across it. The tokens a tokenizer emits for one
value have strictly increasing, non-overlapping spans (filters that stack tokens relax this, §6.3.2). Tokenizers never fail and never panic, on any UTF-8 input. Tokenization is
defined by one Unicode version (18.0.0; `persia_analysis::UNICODE_VERSION`), and CI fails if a dependency or toolchain
update moves it unnoticed. Each current built-in version has a fingerprint of its output over every Unicode scalar
value in a set of probe contexts chosen to tell the UAX #29 word-break classes apart (alone, between letters and
digits, after `a.` and `1.`, before a quote, doubled, around a period, next to an accent), and a test, run on every
pull request, lists the analyzers whose fingerprint moved. Any dependency or toolchain change that moves one (moving
to another Unicode version, or a fix within one) gives a new version, with the same chain, to every built-in analyzer
whose fingerprint it moves, and only to those (ADR-0025); a change visible only outside the probe contexts can go
unnoticed. The versions they supersede stay available and run on the build's Unicode tables, as a build has only one set: a field
indexed with one keeps working, and only text affected by the changed tables or algorithms may analyze differently
than when it was indexed, until the collection is reindexed at the new version (§6.2.4).

- **standard**: Unicode word boundaries (UAX #29), keeping the segments that contain an alphanumeric character;
  punctuation, symbols and emoji produce no token (a keycap emoji such as `1️⃣` keeps its digit and is one).
  Consequences of UAX #29, relied on and tested: numbers with inner separators stay whole (`3.14`, `1,000`); an
  apostrophe between letters joins them (`don't`, `O'Neil`, also `’`); emails and URLs split at `@` and `/` while
  dotted names stay whole (`ana@example.com` → `ana`, `example.com`); a colon joins letters on both sides
  (`mailto:ana`, `key:value`) and splits otherwise (`https://`, `12:30`); `_` joins (`snake_case`); scripts written
  without spaces (Han, Hiragana, Thai, ...) fall back to one token per character, while Katakana runs and Hangul
  words stay whole. No dictionary segmentation in v1.
- **whitespace**: splits at Unicode `White_Space`; everything else, punctuation included, stays in the token.
- **keyword**: the whole value is one token (none for an empty value).

**Char filters.** A char filter consumes the field value from its start in pieces of whole characters, keeping each
piece or replacing it with other text (possibly empty, which deletes it; a replaced empty piece is an insertion), and
never fails or panics. The analyzer tokenizes the last filter's output and maps every span back through each
filter, last first, before any token filter runs, so spans always index the original value: an offset in kept text
maps to the same character of the input; a span start inside a replacement maps to the start of the replaced piece
and a span end inside one to its end, so the span covers every character its text came from; at a deletion a start
maps past the deleted piece and an end before it (deleting `<b>` from `x<b>bold` gives the token `xbold` the span
`x<b>bold`; replacing `<b>` with a space gives `bold` the span `bold`). Mapped spans lie on character boundaries
of the original value, and their starts and their ends never decrease; they need not be strictly increasing or
disjoint, as one replacement can yield several tokens (`½` → ` one half ` gives `one` and `half` the span of `½`) or
the end of one token and the start of the next, and a token made only of inserted text has an empty span at the
insertion point (when chained filters map such an empty span onto a deletion, it takes the position before the
deletion). Positions are unaffected.

**Max token length.** A length guard bounds token texts in bytes of UTF-8 (default 255): `truncate` (default) keeps
the longest prefix that fits and ends on a character boundary (a token whose first character does not fit is
dropped); `drop` removes the token. Kept tokens keep their span and position. Which built-in analyzers apply the
guard, and with which limit, is part of their definition (§6.3.3). Whatever the guard, a field cannot index a token longer
than 32 KiB: the document is rejected (§5.3.1).

#### 6.3.2 Token filters
A token filter rewrites, removes or adds tokens; it never changes a token's span, and never fails or panics. A filter
that leaves a token's text empty removes the token. Removing a token leaves a gap in positions (§6.3.1). Filters that
add tokens (edge n-grams) stack them on the position and span of the token they came from, so after such a filter
positions are non-decreasing rather than strictly increasing; spans of different positions still increase and do not
overlap. Every filter is defined by the Unicode version of §6.3.1, and the embedded tables and algorithms below (stopword
lists, folding table, stemmers) are part of the definition of every analyzer that uses them: changing one changes
those analyzers' versions.

- **nfkc**: Unicode NFKC normalization of the token text (`ﬁ` → `fi`, full-width `Ａ` → `A`, `²` → `2`). The result
  may contain characters a tokenizer would have split at (`⑴` → `(1)`); it is not re-tokenized.
- **lowercase**: the Unicode default lowercase mapping (`str::to_lowercase`), locale-independent, with the
  `Final_Sigma` rule applied inside the token (`ΟΔΟΣ` → `οδος`). Lowercasing is not case folding: `ß` stays `ß` and
  `ẞ` becomes `ß` (the `fold` filter maps both to `ss`). Turkish and Azeri casing is not tailored: `I` → `i`,
  `İ` → `i̇` (`i` + U+0307, which `fold` reduces to `i`) and `ı` stays `ı`; a Turkish analyzer would need its own
  filter.
- **fold** (accent/diacritic folding): every character outside a per-filter *preserved* set is replaced by its
  canonical decomposition without the combining marks U+0300–U+036F (Latin, Greek and Cyrillic accents: `é` → `e`,
  `ü` → `u`, `ç` → `c`, `ǖ` → `u`, `ά` → `α`, `ё` → `е`), and the result is recomposed (NFC), so marks of other
  scripts and Hangul syllables are unchanged. Letters with no decomposition fold by a fixed table, also when a
  decomposition yields them (`Ǣ` → `AE`): `ß`/`ẞ` → `ss`, `æ` → `ae`, `Æ` → `AE`, `œ` → `oe`, `Œ` → `OE`, `ø` → `o`,
  `Ø` → `O`, `đ`/`ð` → `d`, `Đ`/`Ð` → `D`, `ł` → `l`, `Ł` → `L`, `þ` → `th`, `Þ` → `TH`, `ħ` → `h`, `Ħ` → `H`,
  `ı` → `i` (nothing else: `ŧ`, `ƀ`, `ɨ` and the like are kept). Preserved characters are kept as listed, also
  inside a decomposition, and only the text between them is recomposed (case matters: preserving `ñ` does not
  preserve `Ñ`). The preserved set of each built-in analyzer is part of its definition (§6.3.3); preserving `ñ`
  keeps `año` and `ano` distinct. A preserved character only matches as listed, so put `nfkc` first: a decomposed
  `n` + U+0303 is not a preserved `ñ`. Folding is idempotent.
- **apostrophe**: replaces the typographic apostrophes `‘` (U+2018) and `’` (U+2019) with `'` (U+0027). UAX #29
  joins letters across all three (`don’t` is one token), but the English stemmer knows only U+0027.
- **stop**: removes tokens whose text is exactly a word of a list. The embedded lists (English, Spanish, Portuguese, French, German, Italian)
  are lowercase NFC with their accents, so `stop` runs after `lowercase` and before `fold`; a custom list is matched
  as given. The lists hold closed-class words only: articles, prepositions, conjunctions and negation in all of them;
  English keeps the classic 33-word list, while the others also list personal pronouns, possessives,
  demonstratives and the commonest forms of the auxiliaries (`ser`, `estar`, `haber`; `être`, `avoir`; `sein`,
  `haben`, `werden`; `essere`, `avere`), leaving out words that are just as often content words (`bajo`, `ante`,
  `era`; `or`, `car`, `été`; `stato`, `più`). The normative lists are `persia_analysis::ENGLISH_STOPWORDS`,
  `SPANISH_STOPWORDS`, `PORTUGUESE_STOPWORDS`, `FRENCH_STOPWORDS`, `GERMAN_STOPWORDS` and `ITALIAN_STOPWORDS`, pinned
  by a fingerprint test. German leaves out the modal verbs (`kann`, `will`, also a
  noun) and keeps `sein` and `man`, which are nouns far less often than function words; French keeps `est` (also
  "east") and the possessive `son` (also "sound"), Italian drops `sei` (also "six"). In `fr` and `it`, `elision`
  runs before `stop`, so `c'est` and `l'ho` are the stopwords `est` and `ho`.
- **elision** `{prefixes}`: removes a leading listed word and the U+0027 after it, when something follows
  (`l'été` → `été`; `l'` alone is kept). The embedded lists (`persia_analysis::FRENCH_ELISIONS`, `ITALIAN_ELISIONS`)
  hold the prefixes the French and Italian stemmers remove (`stem` below) plus, for French, the conjunctions ending in `qu`
  (`lorsqu'`, `puisqu'`, `jusqu'`, `quelqu'`, `quoiqu'`). It runs after `apostrophe` (`l’été`) and before `stop`.
- **stem** `{language}`: replaces the token text with its stem, by the Snowball algorithm of the language
  (snowballstem.org, `algorithms/<language>.sbl` of Snowball v3.1.1): `english` (Porter2), `spanish`,
  `portuguese`, `french`, `german`, `italian`. The Snowball test vocabularies (`voc.txt` → `output.txt` of snowball-data at commit
  `019921c3a41c2b70063ee3feb215a00c8e594597`, checked in with the stemmer tests) are normative: every word stems to
  its listed stem. The algorithms expect lowercase text with its accents, so `stem` runs after `nfkc` (to them a
  decomposed accent is a consonant), `lowercase` and `stop`, and before `fold`. English treats only U+0027 as an
  apostrophe (the `en` analyzer maps `‘` and `’` to it first, §6.3.3) and leaves words of fewer than 3 characters alone;
  Spanish drops the acute accents of `á é í ó ú` and keeps `ñ` and `ü`; Portuguese keeps its accents except that a
  final `ç` becomes `c`, and, as it writes `ã` and `õ` as `a~` and `o~` while stemming, turns a literal `a~` or `o~`
  into `ã` or `õ` (only the `whitespace` and `keyword` tokenizers keep `~` inside a token). Stemming is not
  idempotent (`accelerated` → `acceler` → `accel`), so a query is stemmed once, by the same analyzer as the field. A
  stem can be empty (`''s`), which removes the token. French and Italian remove a leading
  elided article, pronoun or preposition before U+0027 (French `c' d' j' l' m' n' s' t' qu'`; Italian `l' d' dell'
  nell' un'` and the others of `italian.sbl`) when something follows it; French writes `ë` and `ï` back after
  stemming; German writes `ß` as `ss` and `ae`, `oe`, `ue` as umlauts (not in `qu`), then removes the umlauts from
  the stem; Italian reads acute accents as grave ones and keeps them.
- **edge_ngram** `{min, max}` (1 ≤ `min` ≤ `max`, in characters: Unicode scalar values, not grapheme clusters):
  replaces a token with its prefixes of `min..=max` characters, shortest first; a token shorter than `min` produces
  none. With `preserve_original`, the whole token follows them when it is longer than `max` or shorter than `min`.
  Used for optional prefix indexing. It stacks tokens, so it applies at index time only (§6.3.4).
- **synonyms** (query time only, §7.6 L1): not a filter of the token stream but a lookup over it. Each term of every
  group (§6.2.1) is analyzed with the field's query-time analysis (§6.3.4) into a token sequence; a term that yields no tokens is ignored,
  and terms equal after analysis are one term, which a group gives at its first place there, written as there (an
  alternative compiles that writing over the other fields). A term whose groups all shrink to it alone (`["New York", "new york"]`
  under lowercasing) has nothing to expand to and never matches. Scanning the analyzed query left to right, the
  longest term starting at each token matches when its texts are equal and its position gaps equal (a stopword gap
  must line up), the matched tokens are skipped, and the match reports, in group order, then term order, the other
  terms of every group containing it, each once, up to a cap (default 50, §7.6 L1). Matches never overlap; the query
  compiler ORs the match with its alternatives. A term is reported at its place in the group it expands from, so a
  term given in several groups comes where that group lists it.

  The query compiler (§7.1.1, ROADMAP 8.2.1, ADR-0039) scans each default field's analysis of the query: the
  tokens of its required words (not `-`, not a phrase, not `field:`, not in an OR group, also one with one operand left, any of which ends the scan's run; ROADMAP
  10.1.70), each word
  analyzed alone but numbered after the words before it by the positions they took (a removed token keeps its
  position, so the run reads as one analysis of its words). A match starts at a word's first token and ends with a
  word's last, so it stands for whole clauses: the longest term from each such start that ends on such an end. Fields
  that match the same clauses share their alternatives: the union of the terms each reports, each place once, in group
  order, then term order (each term at its place in the group it is reported from), so a later field's term may come
  before an earlier field's. A match of another field that overlaps those clauses without matching them exactly is
  dropped, the earlier default field winning. Each alternative is the term as written, compiled over the default
  fields as the quoted phrase `"<term>"` would be (§7.1.1: a phrase in a field with positions, every term required in
  one without, a `term` in a field where it is one token; a word when it is at most one token in every field), each
  once, and none that compiles to the run's own query: at most 50
  compiled alternatives per run (the union may report more terms). L1's step holds the query's terms twice (§7.6), and
  at least one per alternative, so the compilation keeps (`Compiled::synonyms`) at most `max_terms − 2 · n`
  alternatives in all, `n` the terms of its query as `max_terms` counts them (§7.1.3; a request's `filter` joins the
  query after compilation, §7.1.1, so its values are not among them), each run's share as §7.1.3 shares expansions over
  the terms its fields report (at most 50; a term that compiles away, as a duplicate or the run's own query, still
  counts, so a run may keep fewer than its share). A run that keeps no alternative is dropped, and its share goes to no
  other run. When `max_terms − 2 · n` is less than one per run, the bound does not apply: each run keeps one
  alternative, so the step cannot fit and the cascade lists it skipped (§7.1.3). The bound limits what is compiled; it
  does not make the step fit, since an alternative of several words or over several fields takes more terms. The
  cascade still holds the step to the limits (§7.1.3). A run whose share left out an alternative that the 50-cap keeps is marked
  `CompiledSynonym::cut`.

`nfkc`, `lowercase` and `fold` may lengthen a token (`ﷺ` becomes 18 characters, `ß` → `ss`), so an analyzer that
bounds token length puts the length guard (§6.3.1) after them, and before `edge_ngram` so a token's prefixes stay
bounded.

#### 6.3.3 Built-in analyzers
`standard` and the six language analyzers are at version 2, `keyword` and `whitespace` at version 1
(`persia_analysis::BUILTIN_ANALYZERS`; `builtin_analyzer(name, version)` builds one). Version 2 came with the move from
Unicode 17.0.0 to 18.0.0 (§6.3.1, ADR-0025; ROADMAP 10.5.19): it has the chain of version 1, and in the probe
contexts of §6.3.1 the new tables change its output only for text with characters first assigned in Unicode 18.0
(12,860 code points; none assigned earlier). Version 1 of those seven is superseded and stays available: a field
indexed with it keeps it (§6.2.4) and is analyzed with this build's tables, a name without a version is version 2 in a
new definition (§6.2.2: a new collection, or a field added to one), and a build that has only version 1 refuses a
database with a field at version 2 as unsupported (§6.2.2). The open says nothing of a field on a superseded version;
`persia stats` names each `text` field's analyzer and version and marks the superseded ones (§8.6). Built-in names are, and will stay, of the shape `[a-z][a-z0-9_-]*`
(`persia_analysis::is_analyzer_name`), and so are registered ones (§6.2.2). A later release may make a name a
caller registered a built-in: its `register` then fails (`RegisterError::Reserved`), before the caller's database
opens with the built-in chain in place of its own. Each chain below is the whole definition of that version, with the tables and Unicode version its
filters name (§6.3.2); `guard` is the length guard of §6.3.1 at its defaults (255 bytes, `truncate`), last in every
chain so it bounds the final terms.

| Analyzer | Tokenizer | Token filters, in order |
|---|---|---|
| `standard@1`, `standard@2` | `standard` | `nfkc`, `lowercase`, `guard` |
| `keyword@1` | `keyword` | `guard` |
| `whitespace@1` | `whitespace` | `guard` |
| `en@1`, `en@2` | `standard` | `nfkc`, `lowercase`, `apostrophe`, `stop` (English), `stem` (`english`), `fold` (preserves nothing), `guard` |
| `es@1`, `es@2` | `standard` | `nfkc`, `lowercase`, `stop` (Spanish), `stem` (`spanish`), `fold` (preserves `ñ`), `guard` |
| `pt@1`, `pt@2` | `standard` | `nfkc`, `lowercase`, `stop` (Portuguese), `stem` (`portuguese`), `fold` (preserves nothing), `guard` |
| `fr@1`, `fr@2` | `standard` | `nfkc`, `lowercase`, `apostrophe`, `elision` (French), `stop` (French), `stem` (`french`), `fold` (preserves nothing), `guard` |
| `de@1`, `de@2` | `standard` | `nfkc`, `lowercase`, `apostrophe`, `stop` (German), `stem` (`german`), `fold` (preserves nothing), `guard` |
| `it@1`, `it@2` | `standard` | `nfkc`, `lowercase`, `apostrophe`, `elision` (Italian), `stop` (Italian), `stem` (`italian`), `fold` (preserves nothing), `guard` |

`keyword` and `whitespace` do not normalize: case and accents are significant. The guard truncates each token, so
under `keyword` (one token per value) two values that share their first 255 bytes are one term, and under
`whitespace` two words that do; exact matching of long values is what the `keyword` field type is for (§6.1, §6.4).
`es` keeps `ñ` because it tells words apart (`año`, `ano`); `ü` and the acute accents fold, so `pingüino` and `pinguino` are one term. `en` maps `’` before
stemming, so `John’s` and `John's` both stem to `john`; `fr` and `it` map it too, as their elisions (`l’été`, `nell’estate`)
are written with `’` as often as with `'`, and `de` for its `'s` endings (`Grimm’sche`). Stemming before folding means a query typed without accents
can stem differently from the accented word (`maçã` and `maca` in `pt`); the relaxation cascade (§7.6) is what
bridges such misses. A test pins the output of every listed version of every built-in on a fixed text, the superseded
versions with the current ones, so a change to a chain cannot ship as the same version.

#### 6.3.4 Query-time analysis
Queries (§7) and synonym terms (§6.3.2) are analyzed with the field's analyzer **without the filters that stack
tokens** (`edge_ngram`; `TokenFilter::stacks_tokens`): an index-time prefix such as `lapt` must match the query term
`lapt` as is, and a query or synonym term expanded into prefixes could never line up with an analyzed query. Every
other filter applies at both times, in the same order, so terms meet in the same form. Without `preserve_original`, a query
word longer than `max` analyzes to the whole word, which was never indexed, and no level of the cascade (§7.6)
shortens it: L3 leaves a stacking field's terms exact (§7.6), and a prefix `laptop*` would match no prefix of at
most `max` characters anyway. A field
that expects longer query words sets `preserve_original` or a larger `max`. No built-in analyzer stacks
tokens, so for them query-time and index-time analysis are the same.

### 6.4 Documents
Documents are submitted as JSON (or typed structs in SDKs) and stored as CBOR in `DocStore` (ADR-0023).

#### 6.4.1 Values and limits
A document is an `id`, an optional `blob` reference (§9.1) and a value per field it has; every field is optional.

| Field type | Value | JSON form |
|---|---|---|
| `text`, `keyword` | a string, or a list of strings (multi-valued) | a string, or an array of strings |
| `i64` | a signed 64-bit integer | an integer in the `i64` range (no fraction or exponent; `-0` is 0, and so is a negative zero written with a fraction or exponent, which JSON parsers cannot tell apart) |
| `f64` | a finite `f64`; `-0.0` is stored as `0.0` | any number (integers are converted to the nearest `f64`) |
| `bool` | `true` or `false` | `true` or `false` |
| `datetime` | microseconds since the Unix epoch, UTC, from `0000-01-01T00:00:00Z` to `9999-12-31T23:59:59.999999Z` | an integer (microseconds) or an RFC 3339 string with a `Z` or `±hh:mm` offset, at most 6 fractional digits and seconds `00`–`59` (no leap seconds); written as RFC 3339 in UTC, `YYYY-MM-DDTHH:MM:SSZ` with `.ffffff` when the microseconds are not zero |
| `stored` | any JSON value | any JSON value |

- Only `text` and `keyword` fields are multi-valued: numeric, `bool` and `datetime` doc values hold one value per
  document (§5.2.1). A list keeps its order; an empty list is a value (it indexes nothing).
- `null` as a field's JSON value means the field is absent, as does `"blob": null`; `null` inside a `stored` value
  is kept. A `null` inside a list of strings is an error, and so is a `null` stored value in a typed API.
- **Floats (`f64` fields).** NaN and the infinities are rejected (JSON cannot express them; typed APIs reject them).
  `-0.0` becomes `0.0` when the value enters a document, so the order-preserving key of §5.2.1 never sees `-0.0` or
  NaN and a range filter on either side of zero includes zero. Numbers inside a `stored` value are kept as parsed:
  an integer in `-2^63..2^64` exactly, any other number as the nearest `f64` (so `-0` reads as `-0.0`).
- **Keys.** `id` and `blob` are the document's id and blob reference. Any other key is a field name. A key the
  schema does not have is an error when the collection is `strict` (the default, §6.2.1). Otherwise it is kept as an
  extra `stored` value under that name, which must satisfy the field name rules of §6.2.1. Duplicate keys at any level
  are errors.
- **Limits.** `id` is 1–512 bytes of UTF-8. A `keyword` value is at most 32 KiB. A document has at most 1024
  fields, schema fields and extra fields together. A `stored` value nests arrays and objects at most 64 levels
  deep. A document holds at most 1 048 576 values: each field value, each element of a list, and each value inside
  a `stored` or extra value (array elements and object members, at any depth) counts once. The JSON text is at most
  16 MiB, and so is the binary encoding (§6.4.2) of the whole document.
- **Output.** `get` writes an object with `id`, then `blob` if present, then the fields and extra fields in
  ascending byte order of their names; values in the forms above.
  *Amendment (2026-11-27, ROADMAP 10.1.31):* the `blob` object's keys come in byte order, `blob_id`, `chunk_size`,
  `mime`, `size`, then `user_meta` when it is not empty (its keys in byte order too), as the output has always
  written them; the engine's one writer of this form is `persia_engine::document::DocumentJson`.
- **Typed values** (ROADMAP 10.1.4). The embedded API's `put_struct(&value)` is exactly `put` of the document this
  JSON form reads from `serde_json`'s text of the value, and `get_struct` / `to_struct` read the output above with
  `serde_json`: these rules are the only mapping between a Rust type and a document.

#### 6.4.2 Binary encoding
The encoding of a document in `DocStore` (and anywhere else a document is persisted) is CBOR (RFC 8949) restricted so
that each document has exactly one encoding (ADR-0023):
- definite lengths only; every argument in its shortest form; no tags; text strings are valid UTF-8;
- the only simple values are `false`, `true` and `null`; floats are always 64-bit (`0xfb`), never 16- or 32-bit;
- map keys are strictly increasing: unsigned integers by value, text strings by their UTF-8 bytes.

Anything else is corruption, and so is a value the rules of §6.4.1 reject.
```
array(5) [
  version   uint    1 (0 is corruption; above 1 is unsupported, read before the array length is checked,
                    so a later version may change it)
  id        text
  blob      bytes (exactly one BlobRef encoding, §9.1) or null
  fields    map: uint field id -> value, ids of the collection's schema
  extra     map: text name -> JSON value (non-strict collections, §6.4.1)
]
```
Values by field type: `text`/`keyword` a text string, or an array of text strings for a list; `i64` and `datetime` an
integer; `f64` a float that is neither NaN, an infinity nor `-0.0`; `bool` a simple value; `stored` and `extra` a
JSON value other than `null` (an absent value is left out): `false`, `true`, an integer in `-2^63..2^64`, a finite
float, a text string, an array, or a map with text keys, whose elements and values may also be `null`.
`DocStore` rows encode the stored fields only (`stored: true`, §6.2.2); the id, the blob reference and the extra
fields are always included. A reader decodes a row with the collection's current schema: evolution keeps
field ids and types (§6.2.4). An extra field named like a field added to the schema later stays an extra field
(but an extra field next to a value of the schema field of that name is corruption). So a row may hold what a new
document could not (such an extra field, or extra fields of a collection that has since become `strict`): it is
returned as it is, and copied as bytes, never re-validated.

---

## 7. Search

### 7.1 Query model
```jsonc
{
  "q": "zapatillas rojas nike",          // user text, analyzed per field
  "fields": ["title^3", "body"],          // default: all text fields with schema boosts
  "filter": {"term": ["tenant","t1"]},    // hard: no relaxation level drops it
  "soft_filter": { "and": [ {"term": ["brand","nike"]}, {"range": ["price", {"lte": 100}]} ] },  // only L6 may drop it
  "sort": "score",                        // or [{"field":"price","order":"asc"}]
  "limit": 20, "offset": 0,               // or "search_after": a cursor token (§7.4)
  "facets": ["brand"],                    // or {"field": "brand", "size": 5}
  "relax": { "min_results": 1 },          // overrides collection default
  "explain": false,
  "proximity": false,                     // true scores the proximity bonus (§7.2); needs "relax": false
  "projection": "all",                    // or "none", or ["title", "price"]: the stored fields a hit returns (§7.5.1)
  "timeout_ms": 200                       // optional: past it the search fails, deadline exceeded (§7.1.4, §7.3)
}
```
Programmatic query AST (term, combined, phrase, prefix, fuzzy, bool must/should/must_not, filter, boost,
constant_score, match_all) is the internal form; `q` text is compiled to it (§7.1.1, default operator AND, explicit
`OR` between clauses), and
`filter` and `soft_filter` become the filter clauses of its root bool (§7.1.2), hard ones first. Terms in the AST are analyzed terms, as the index holds
them. `combined` is one query word over several `text` fields, each with its own analyzed term and weight `w_f`,
scored as one BM25F term (§7.2). A `bool` matches a document that matches every `must` and `filter` clause, no
`must_not` clause, and at least one `should` clause when it has no `must` or `filter` clause but some `should`; so an
empty `bool` matches every document, and one with only `must_not` clauses matches every other document. `must` and `should`
score; `filter` and `must_not` do not. A `bool`'s `minimum_should_match` is a count `m` of its `should` clauses
(ROADMAP 8.1.6, for L2 `drop_terms`, §7.6). Its default is 0, which keeps the rule above. With `m ≥ 1`, a document
matches only when it also matches at least `m` `should` clauses, beside every `must` and `filter` clause and with or
without them: beside `must` or a filter, `should` clauses then stop being optional. An `m` above the number of
`should` clauses matches nothing, as does any `m ≥ 1` with none. `m` changes which documents match, never a score:
a match still scores its `must` clauses plus the `should` clauses it matches. The AST holds a count, not a
percentage. L2's percentages (§7.6) are turned into counts by the level that builds the query. A hand-built query is validated against the schema and the limits (§7.1.3):
`term`, `prefix`, `fuzzy` take `text` or `keyword` fields, `combined` distinct `text` fields, `phrase` a `text` field
with `positions` and terms in non-decreasing relative positions; terms are at most 32 KiB (§5.3.1), prefixes not
empty; `fuzzy` distance is 1 or 2; `prefix` and `fuzzy` expand to at most `max_expansions` terms (≥ 1; 50 when the
engine builds them, §7.6); `boost` and field weights are in `0 < w ≤ 1000` (as §6.2.2's `boost`), a constant score is
finite and ≥ 0.

`prefix` and `fuzzy` expand once, when the query is planned, over the terms of their field in every view the plan
runs on (each segment and the memtable view), so every view scores the same terms (ROADMAP 7.4.12). The prefix and
the fuzzy term are raw bytes, compared to the terms the index stores. The field's analyzer is not run on them. A
prefix `Run` does not match a `text` field whose analyzer stored `running`. A fuzzy term is not normalized either:
`RUNNING` is seven substitutions from `running`, so distance 2 does not match it, while `Running` is one substitution
and distance 1 does. M8 typo tolerance (ROADMAP 8.2.3, 8.2.4) must run the field's query-time analyzer (§6.3.4) and
only then build the `prefix` or `fuzzy`, so the bytes it expands are the form the index holds. Planning does not.

A `prefix` takes the terms that start with its bytes. A `fuzzy` takes the terms within its `distance` of its term,
the term itself included: the optimal string alignment distance over Unicode scalar values (an insertion, a deletion,
a substitution, or a swap of two adjacent characters each count 1, and no character is edited twice). A byte of a
term that is not part of valid UTF-8 counts as a character no query character equals. When more than
`max_expansions` terms qualify, a `prefix` keeps those with the highest collection `df` (§7.2: the `df` scoring uses,
not a view's own), and a `fuzzy` those with the fewest edits, then the highest collection `df` (ROADMAP 8.2.12, as
Lucene's fuzzy query ranks its expansions), ties broken by byte order. So a `fuzzy` keeps every term a `fuzzy` of the
same field and term at a lower distance and no more `max_expansions` keeps: those terms come first in the same order
(L4's tier steps nest on it, §7.6). The views' term walks are merged in byte order and each term's `df` is
the sum of the counts the views' walks give it (a segment's counts its deleted documents, as §7.2 does; the memtable
its live ones), so planning does not look a term up in each view again (ROADMAP 7.4.14, 7.4.15); statistics over other
segments than the views' (global ones, §11.5) look it up. With no term kept the query matches nothing. A plan without the views'
terms (`SearchPlan::new`) rejects both.

The terms kept are one query. Each is scored as a `term` (§7.2) with the same document frequency: the largest `df`
among them, a lower bound on the documents holding any kept term and the `df` of the most common one. `idf` is §7.2's
of that `df`. A term's own `idf` is not used: at the same frequency and field length it would rank a rare
misspelling, or a rare prefix completion, above the common term. Frequency and field length still count. A `fuzzy` score is then multiplied by
`(distance + 1 − d) / (distance + 1)`, where `d` is that term's optimal string alignment distance from the query term
and `distance` is the query's. An exact term weighs 1, and each further edit weighs strictly less, down to
`1 / (distance + 1)`. A `prefix` term is not multiplied. A document matches when it holds any kept term. Its score is
the sum of those scores, added in byte order of the terms, as a `bool` of `should` clauses (§7.2).

#### 7.1.1 User text
`q` is compiled to the AST and **never fails**: syntax that does not parse is read as plain text. Clauses are separated
by Unicode whitespace and all required (default AND), except that `OR` between two clauses joins them into one
required *OR group* (below; ROADMAP 10.1.70, ADR-0074); each is `[-][field:](word | "phrase")`:

- A **word** is analyzed with the query-time analyzer (§6.3.4) of each default field: the `text` fields named by
  `fields` (`"name"` or `"name^weight"`; a weight overrides the schema `boost` as `w_f`), or every `text` field with its
  `boost`. The default fields are in that order: as `fields` names them, else in ascending field id (§6.2.1), and each
  `combined` lists its fields in it. Fields where the word analyzes to no token (a stopword) are left out. When the fields agree on how to
  split the word (no two of their token spans overlap unless equal; a field may lack a span, as for a stopword), the
  tokens of each span become one `combined` over the fields that have it, each required: `e-mail` gives two. When
  they split it differently (`standard` gives `e`, `mail`; `whitespace` keeps `e-mail`), one field's split must not
  add requirements on another: each field requires its own tokens (each a one-field `combined`), and one of the
  fields must match.
- A **`"phrase"`** becomes, per default field: a `term` where it has one token (`"e-mail"` in `whitespace`), else a
  `phrase` of its tokens (relative positions keep the gaps stopwords leave) or, in a field without `positions`, a
  `bool` requiring each; a field where it has none is left out, and one of the fields must match. A phrase of
  at most one token in every field is a word. Phrases score with the schema `boost`; the weights of `fields` apply to
  words.
- **`field:`** before a word or phrase limits it to that `text` or `keyword` field, which need not be a default field:
  a `text` field gets `term`s (one token: a `term`; more: as a phrase in that field), a `keyword` field one `term` of
  the text as given, unanalyzed.
- **`-`** before a clause excludes the documents it matches (`must_not`).
- **`OR`** between two clauses that are not excluded joins them into an *OR group*, which requires any one of them, its
  *operands*. `OR` is the operator where a clause of the text, split as above, is exactly the two ASCII capitals, with
  no `-` or `field:` (`"x"OR y` is `"x" OR y`): `or`, `Or`, `ＯＲ`, `OR,`, `-OR`, `title:OR` and `"OR"` are text, read
  as before. It binds tighter than the default AND and a chain is one group: `a b OR c` requires `a` and one of `b`,
  `c`; `a OR b OR c` is one group of three; `a OR b c OR d` two groups. An operand is one clause, so `new york OR
  boston` requires `new` and one of `york`, `boston`, and `"new york" OR boston` makes the phrase one operand. There
  are no parentheses (a `(` is a character of its word). An operand is a word, a `"phrase"` or a `field:` clause,
  compiled as it would be alone: `field:` scopes its own operand only (`title:a OR b` is `title:a` or `b` over the
  default fields). Several `OR`s in a row between two operands are one operator (`a OR OR b` is `a OR b`). A group
  compiles to one required clause, `bool { should: [operands], minimum_should_match: 1 }`, each operand's parts as one
  `should` clause (a `bool` requiring them when it has several), in text order, so a document scores the sum of the
  operands it matches (§7.2) and an operand given twice counts twice. An operand that analyzes to no token is left out
  of its group, which then requires one of its other operands (`shoes OR the` under `en` requires `shoes`, as Lucene
  reads it); a group with one operand left is that operand's clause (below), and a group with none is left out. Text in
  which no clause is exactly `OR` compiles as it would without this rule.

Degradation: `-` and `field:` count only when the clause continues after them without whitespace; `field:` only when
`field` is a `text` or `keyword` field of the schema (case-sensitive), otherwise `field:word` is a word; a `"` without a
closing quote is a plain character. An `OR` that joins no two operands (at the start or end of the text, beside an
excluded clause, or alone) is left out, not read as the word `or`, so `effective` (below) recompiles to the same query
and cannot turn such an `OR` into an operator (`a OR -— b` under `standard` would otherwise require `or`, and its
`effective` `a OR b` would not). `"OR"` searches the word. Clauses that analyze to no token are left out, and so are
tokens longer than 32 KiB (no document holds one). With no clause left, the query is `match_all`: empty text browses
(§7.6's fallback ranks it). A query with exactly one required clause is that clause, so `max_depth` sees that
clause's own depth (a single term fits `max_depth` 1; a query that is one OR group is the group's `bool`, one more than
its deepest operand: `a OR b` needs `max_depth` 2, and 3 when an operand has several parts, a word split in two or a
phrase over several fields). Text beyond `max_text_len` bytes is left out at a character boundary, then moved back to
the end of the last clause that lies wholly inside the cut: a word the cut would split (`running` kept as `runn`) and a
phrase whose closing quote the cut would remove are left out with it. Either would become a required term and, under
the default AND, match nothing. An OR group is kept whole or left out whole, since a group cut short requires more
than the text asked: the cut leaves out a group that does not end inside it, and also a clause that is not excluded
(alone, or the last operand of a group, with its group) when the clause after it in the full text is exactly `OR`
(`x a| OR b` keeps `x`; so do `x a O|R b`, `x a OR| b` and `x a OR b|b`). An excluded clause is kept. It may leave out
more than a full read would (`x a| OR -b` and `x a| OR` at the end also keep `x`), never less. Only the capped prefix
is compiled; to find that `OR`, the cut reads past the cap only the whitespace after it, then the 2 bytes of `OR` and
the character after them. So a cut only ever leaves out requirements. Every clause from the first one that would
exceed a limit of §7.1.3 is left out too, an OR group whole, and the response reports it as `query_truncated: true`
(distinct from relaxation's `truncated`, §7.6); the compiled query always satisfies the limits. The clause count
includes a root `bool` even when the query is a single clause.

Sources (ROADMAP 8.1.7): the compiled query keeps the text read (the capped prefix; §7.6's `original`) and, for each
clause that compiled to part of it, in text order, its byte span in that text and its parts. A span runs from the
clause's first character (its `-`, field name or body) to its last (a phrase's closing quote), without the whitespace
around it; spans are on character boundaries and do not overlap. An OR group is one clause: its span runs from its
first operand's first character to its last operand's last, with its `OR`s and any operand left out inside it. Each
clause's parts are its entries of the root `must` (or `must_not` for `-`); a group's are one `must` entry, its `bool`; a
single required part is the query itself. A clause left out (no token, past a
limit) has none. A request's `filter`, then its `soft_filter` (ROADMAP 8.2.13), join the compiled query as the filter
clauses of its root `bool` (§7.1, ROADMAP 8.1.17): added to the root's when the query is a `bool` around the clauses,
else the query is wrapped,
`bool { must: [query], filter }`. A single part that is a `bool` itself (a phrase in a field without positions, a
word the fields split apart) is wrapped too: a filter beside its `should` clauses would make them optional. So is an
OR group's, though its `minimum_should_match` 1 keeps it required, so that every single `bool` part joins its filters
alike. The
clauses keep their parts either way, so the cascade (§7.6) reads the same clauses, and every step keeps the filter.
The compiled query keeps the request filter beside its query too (ROADMAP 8.2.14, ADR-0048), the hard `filter` and
the `soft_filter` apart (`Compiled::filter`, `Compiled::soft_filter`; a filter given as both is hard), and its query is
replaced only through it (`Compiled::with_query`): the query a caller puts in is joined to both again, as the
request's filters join `q` (added to a root `bool` without `should` clauses or a `minimum_should_match`, else
wrapped; a filter the root holds already is not added twice). No query a caller puts in can drop them, so no level of
§7.6 searches without the hard `filter`, and none but L6 under `"last_resort"` without the `soft_filter`, by design
(ROADMAP 8.2.13, ADR-0056). The filters the root `bool` of the query a caller puts in holds itself (in place, or in the
root the join wraps) are the caller's own, and hard: no level drops them, also one equal to a `soft_filter`, which the
join then does not add twice (ROADMAP 8.2.13; the filter step drops neither, §7.6). So `Compiled::with_query` is safe
for access filters: a query put in can drop no request filter, its own root filters are hard, and no level loosens a
filter it holds deeper (L5 and L2 build no step rather than drop one, §7.6). The clauses
describe the new query only while it holds their parts where they were: for a single required part, that part, or a
`bool` whose first `must` entry is that part (without `should` clauses or a `minimum_should_match`; exclusions,
filters and further required clauses beside it are allowed); for any other compilation, a root `bool` without those
whose `must` starts with the clauses' entries and whose `must_not` holds theirs at the same indexes (exclusions a
caller adds come after them). The `must` entries after the clauses' are required clauses a caller added
(`Compiled::extra_must`, ROADMAP 8.2.15, ADR-0056): every step of the cascade carries them unchanged beside what it
builds from the clauses (§7.6), so no level relaxes them away. A required clause put before the clauses' entries
moves them, and detaches them. A query that does not hold them leaves the clauses without parts, and the cascade
builds no step from them. A single required part is described again by a later query that holds it; any other
compilation stays detached from then on. The clauses' text joined by single spaces is the query's *effective* text,
which compiles to the same query; a caller's added clauses have no source text, so no `effective` names them. Each clause also states whether it is a *stopword* (ROADMAP 8.2.2.1, for §7.6's L2): a word or phrase
that a default field analyzes to no token because its analyzer's stopword filter removed one. The language analyzers
(`en`, `es`, `pt`, `fr`, `de`, `it`; §6.3.3) have such a filter, which runs after they normalize (`The`, `the,`,
`ｔｈｅ`). Text in which a field's tokenizer finds no word (`—`) is not a stopword, whatever the field. Another default
field may keep a stopword, so it stays a clause: `the` over a `standard` title and an `en` body is a stopword. A
`field:` clause is never one (its field would leave nothing to compile). Each clause states its form too (ROADMAP 8.2.3,
for §7.6's L3): a word, a `"phrase"` (also one of a single token, which compiles as a word), a `field:` clause, or an
OR group (ROADMAP 10.1.70). A group lists its operands that compiled, in text order, each with its span, its form (a
word, a phrase or a `field:` clause) and whether it is a stopword, and is a stopword itself when each of them is one.
A group with one operand left is that operand's clause, of its form, with the group's span, so `effective` recompiles
it; it still lists that operand with its own span, which L4 reads (§7.6), and still ends an L1 run (§6.3.2).

#### 7.1.2 Filters
`filter` and `soft_filter` (ROADMAP 8.2.13, ADR-0056) are each one JSON object of the same grammar and limits, with
exactly one key, the operator; keys are never duplicated (strict JSON, as §6.2.1). Both select documents alike: a
search, relaxed or not, applies both. They differ only under relaxation (§7.6): `filter` is *hard*, never dropped by
any level, the place for tenancy and permission filters; `soft_filter` is what `relax.filters = "last_resort"` may
drop at the filter step, and nothing else drops it. Either may be absent. A filter given in both is hard. The
operators:

| Form | Fields | Selects |
|---|---|---|
| `{"term": [field, value]}` | `keyword`, `i64`, `f64`, `bool`, `datetime` | documents whose field holds `value` |
| `{"terms": [field, [values]]}` | as `term` | documents holding any of the values (`[]`: none) |
| `{"range": [field, {bounds}]}` | `i64`, `f64`, `datetime` | documents whose value is within the bounds: `gt` or `gte`, `lt` or `lte`, at least one |
| `{"exists": field}` | any but `stored` | documents with a value (`text`: at least one token) |
| `{"and": [filters]}`, `{"or": [filters]}` | | all (`[]`: every document) / any (`[]`: none) |
| `{"not": filter}` | | documents the filter does not select |

Values take §6.4.1's JSON forms for the field's type and must be valid values of it: a `keyword` string of at most
32 KiB, an `i64` integer, any number for `f64` (`-0.0` is 0), a `bool`, a `datetime` integer or RFC 3339 string in the
datetime range. An `i64` or `datetime` number with a fraction or an exponent, or outside the `i64` range, is an error
that says which. A range with no bound is an error, and so is an empty one: the lower bound above the upper, or the
two bounds equal with either side exclusive (`gt`/`lt`). `gte` 5 and `lte` 5 is that one value, not empty. A value of
another type, an unknown field, an unknown operator or bound, and filter JSON longer than
1 MiB are errors: filters are written by programs, so unlike `q` they fail explicitly.

The reader bounds the nesting of the text itself (ROADMAP 13.0.32): at most 126 arrays and objects are open at once,
counted from the text's root (in a request, §7.1.4, the request's own object is the first), and the 127th is refused
where it opens. What that answers depends on what the reader was reading there. On a *path of filter nesting* it is a
filter nested too deep: the error of `max_depth` (§7.1.3), `LIMIT` (§7.1.4), as at every depth past `max_depth`, so a
client that branches on the code is told the same at 33 levels and at 100 000. The path is: an object where a filter
is expected (the root of a filter's text; in a request, the value of `filter` or `soft_filter`); in such an object,
the value of `not`, where a filter is expected again, and the value of `and` or `or`, where a list is expected: an
array, each element of which is a place where a filter is expected; and a leaf's own arrays and objects: the
`[field, value]` array of a `term`, `terms` or `range`, and an array directly in that of a `terms` (its values) or an
object directly in that of a `range` (its bounds). Anything else leaves the path for good: the value of any other
key, an array where an object is expected or an object where an array is, an array nested in the list of an `and` or
`or`, and whatever a `term`'s value, a value of `terms` or a bound of a `range` nests. Off the path the 127th is what
such text is at every depth, text that is not a filter (`INVALID_ARGUMENT`), with a message of the reader's own that
states the bound. The reader stops at the first fault it meets, in text order: text that is also malformed after the
point where the bound refuses it on a path of filter nesting (filters nested 100 000 deep and never closed) is the
filter's limit, and text malformed before that point is malformed. The same holds for a fault of another kind: a filter
nested past the bound that also names an unknown field, or whose leaf has the wrong shape, is the filter's limit,
where under the bound it is that other fault.

No filter within the default limits comes near the bound: 32 levels are at most 65 arrays and objects, 66 in a
request. The bound caps what a larger `max_depth` (§7.1.3) admits from JSON text: a filter built in code is held to
`max_depth` alone, one read from text also to the 126 arrays and objects, which admit every filter of up to 62 levels
and none of more than 126. The error then names the smaller of `max_depth` and the levels the filter is certainly
nested deeper than where the reader stopped: the `not`, `and` and `or` nodes open above the array or object it
refused, not counting an `and` or `or` whose own list is the one refused, which may be empty. So "nested deeper than
N levels" is true of the filter whatever `max_depth` is, and at the default it always names `max_depth`, since 126
arrays and objects of filter nesting are at least 62 levels. The JSON parser's own bound, one array or object later,
stays behind the reader's as the stack's backstop; its error is never the answer.

#### 7.1.3 Limits
Queries and filters are bounded; a hand-built query or a filter over a bound is rejected with an error naming it, and
user text is cut (§7.1.1). The relaxation cascade (§7.6) holds each step after L0 to the same limits as the query
it runs, `bool { must: [step], must_not: [the earlier steps it excludes] }`, so the steps it excludes count in full
(ROADMAP 8.1.8). Those are the earlier steps searched, except the steps of a nested level that a later step of the
level stands for (§7.6, ROADMAP 8.2.2.4, 8.2.12): an L2 step counts L0, L1's step and the latest L2 step built and not cut (with
any cut ones after it), not every one, and a step after L4 counts L4's `fuzzy` step, not `fuzzy:1` beside it. An
expansion of the steps it excludes that the step itself subsumes counts once, as the step's (ROADMAP 8.2.12): an
excluded `prefix` the step holds outside a `must_not` with as many `max_expansions` or more, or an excluded `fuzzy` of
a field and term the step holds a `fuzzy` of, outside a `must_not`, at a distance and `max_expansions` at least its
own (§7.1: its terms are among the step's). Planning expands it to terms the step expands anyway. So L4's `fuzzy`
counts its own expansions, not again those of the `fuzzy:1` it excludes, and an L2 rung the `prefix` it holds as L0
does once; a query with many long words is not cut or skipped at L4 sooner than without the tier step. A cut that
lowers such a query below the one it subsumes counts that one again: the step is cut with the credit first and, when
the cut loses it, cut again with none. Excluded expansions over the limit alone skip only the steps that do not
subsume enough of them. The limits are the ones the search sets, else those a compiled query was compiled with, else the
defaults; L0 is the caller's query, already held to them, and is only checked to be valid. A step over a limit has
its expansions cut to what is left: the `max_expansions` of its `prefix` and `fuzzy` queries are lowered, the largest
first and none below 1, to sum to exactly the expansions left (each query keeps its first terms by §7.1's order), and
`applied` lists it as `"<applied>:cut"`. Each such `max_expansions` becomes the smaller of its own and one shared count
`c`, the highest `c` whose sum fits; the expansions left over at `c` (fewer than the queries `c` lowered) go one each, in
query order (depth first, a `bool`'s `must` clauses before its `should` clauses), to the first queries `c` lowered, as
L1's alternatives are cut below (ROADMAP 8.1.19). Those under a `must_not` of the step count but are not cut: fewer would
exclude less, so the step would match more than its level built. A step that fits no cut (over terms, clauses or depth, or with fewer expansions left than it has
such queries) is *skipped*: it is not searched, `applied` lists it as `"<applied>:skipped"`, later steps do not
exclude its matches, and the cascade goes on to the next step, checked the same way. A step that is invalid for
another reason is an error. An L1 `synonyms` step (§7.6) that does not fit has its synonym alternatives cut
(ROADMAP 8.1.13): each run keeps its first alternatives in their order (§6.3.2), every list is lowered to the highest
count that fits, the longest first and none below 1, and then, in text order, a list that count cut takes one more where
the step still fits. It is listed as `synonyms:cut`, and as `synonyms:skipped` when one alternative each does not fit.
The compilation already holds no more alternatives than its own limits could allow the step (§6.3.2). A step whose
compilation left some out is listed as `synonyms:cut` even when it fits as it is, also at larger limits than the
compilation's, which see only those. Defaults, configurable per engine:

| Limit | Default | Counts |
|---|---|---|
| `max_terms` | 1024 | leaf terms: per `term`, `prefix` and `fuzzy`, per field of a `combined`, per `phrase` term, per filter value (`terms` values, range bounds) |
| `max_clauses` | 1024 | query and filter nodes, at every level |
| `max_expansions` | 1024 | the `max_expansions` of every `prefix` and `fuzzy`, summed |
| `max_depth` | 32 | nesting: a leaf is 1, a node one more than its deepest child (a filter's JSON text is also held to §7.1.2's 126 arrays and objects) |
| `max_text_len` | 8 KiB | bytes of `q` compiled (a cut reads one character past them and, to find an `OR` after them, the whitespace there, the 2 bytes of `OR` and the character after them, §7.1.1) |

#### 7.1.4 Request JSON
The request is one JSON object of the keys of §7.1's example (ROADMAP 10.1.10, ADR-0062), each optional. Requests
are written by programs, so the object is read as strictly as a collection definition (§6.2.1) and a filter (§7.1.2):
an unknown key, a key repeated at any depth, `null` for a key, a value of another shape than its key's, and text
longer than 1 MiB are errors, and one about a key names it. Nothing is ignored or guessed. Only the text inside `q`
never fails (§7.1.1).

| Key | Value | Left out |
|---|---|---|
| `q` | a string: the user text (§7.1.1) | `""`, which matches every document |
| `fields` | an array of one or more `"name"` or `"name^weight"`, distinct `text` fields (§7.1.1) | every `text` field with its `boost` |
| `filter`, `soft_filter` | one filter object each (§7.1.2) | no filter |
| `sort` | `"score"` or a non-empty array of keys (§7.4); `[]` is an error, since it names no order | `"score"` |
| `limit`, `offset` | integers of at least 0, written without a fraction or an exponent (§7.4); `-0` is an error of its own (a facet's `size` too) | 20 and 0 |
| `search_after` | a cursor token (§7.4) | the page starts at the top |
| `facets` | an array of at most 16 entries, each a field name or `{"field": name, "size": n}` (§7.5) | no facet |
| `relax` | `false`, `true` or an object (§7.6) | the collection's settings |
| `explain` | `true` or `false` (§7.7) | `false` |
| `proximity` | `true` or `false` (§7.2) | `false` |
| `projection` | `"all"`, `"none"`, or a non-empty array of distinct names, each a stored field or, in a collection that is not `strict`, an extra field (§7.5.1) | `"all"` |
| `timeout_ms` | an integer of milliseconds of at least 0, written without a fraction or an exponent, at most 2^64 − 1 (ROADMAP 10.1.44); `-0` is an error of its own | no timeout |

Each value is read by the rules of its own section. A `sort` key object takes `field`, `order` and `missing`, or
`score` alone with an object of `order` (§7.4); a facet object takes `field` and `size` (default 10); any other key in
either is an error. `projection` (ROADMAP 10.1.20, ADR-0065) is `"all"` (every stored and extra field), `"none"` (the
id and the blob reference only) or a list of names; `[]` is an error, since it names no field (write `"none"`), and
so are a repeated name, another string, and a name §7.5.1 refuses (an invalid argument that names it).
The 1 MiB bound is that of a filter's JSON (§7.1.2), which the
request holds: inside a request, the request's bound is the one that applies to `filter`, `soft_filter` and `relax`
(§7.6's 64 KiB is for a `relax` read on its own). The nesting bound is §7.1.2's too, 126 arrays and objects counted
from the request's own object (ROADMAP 13.0.32), with its two answers: past it, the nesting of the filters of
`filter` or `soft_filter` is a filter past `max_depth`, `LIMIT`, and any other nesting (a deep `q`, `sort`, `facets`
or `relax`, the value of an unknown key, a deep value inside a `term`) is a value of another shape,
`INVALID_ARGUMENT`, as it is at every depth. A `filter` and a `soft_filter` are each held to §7.1.3's limits
when parsed. When the request runs, the compiled `q` joined to both (§7.1.1) is held to them again, since the filters
add their nodes, their terms and a level of depth, and a query over a limit is an error that names it. A page whose
`offset + limit` is over 10 000 (§7.4), and a cursor that does not fit the search, are errors of the run.

The engine holds the request as one typed value, which a caller also builds in code without JSON (the embedded API,
ROADMAP 10.1.3): both run through the same function, on one snapshot of a collection and a view of its memtable taken
then. `q` is compiled with the analyzers the collection indexes its `text` fields with (the database's registry,
§6.2.2), over `fields`. `filter` joins it hard and `soft_filter` soft (§7.1.1). The relaxation settings are the
collection's as `relax` overrides them (§7.6). When they relax, the relaxed search runs, with the request's compiled
query (so its text is stated in `original` and `effective`, and `filter` is hard at every level) and its steps held
to the same limits. When they run L0 alone (`relax: false`, a collection that disables the cascade, or a plan with no
level, no fallback and no filter step), the plain search runs: its hits have no level or rank score, an explained
one has no `relaxed` node (§7.7), and its page from the top counts in the relaxation metrics as a query at level
`exact` (§7.6, ROADMAP 10.1.21). A
response states such a search as `level: "exact"` with nothing applied (§7.6; the response JSON is §7.5.2).
`proximity` (ROADMAP 10.1.7, ADR-0036) plans the plain search with the proximity bonus of §7.2 when `true`
(`SearchPlan::with_proximity`) and without it when `false` or left out (`SearchPlan::without_proximity`). The
relaxed search plans every step without the bonus (§7.2), so `"proximity": true` on a request whose settings
relax, which is the default, is an error that names the fix, `"relax": false`; it is not ignored. The bonus
across relaxed steps is ROADMAP 10.1.14. A cursor records the setting of its search (§7.4), and the request path
returns the search's error for a cursor given to a search with the other one.
A request is built for one schema, whose fields its filters, sort, facets and default fields name by id (§6.2.1):
run on a snapshot of another schema, default fields of another schema are an error, and the sort, the facets and the
filters are checked against the snapshot's schema again.

A request built in code takes a filter in its JSON form too (ROADMAP 10.1.35, ADR-0063): the embedded API's
`SearchRequest::filter_json` and `soft_filter_json` hold the text of one §7.1.2 object, which names its fields, and the
search parses it as this section reads `filter` and `soft_filter`: by the same parser, against the schema of the
snapshot the search runs on, held to the same limits. Those are the database's query limits, §7.1.3's defaults, which
the embedded API does not change; the request JSON's filters and every search are held to them. A filter so given and
the same filter inside a request JSON therefore select the same documents, rank them alike and page with the same
cursors, and fail alike: text that is not a filter (malformed, a repeated key, an unknown operator or field, a value of
another type, longer than 1 MiB) is `INVALID_ARGUMENT`, and a filter past a limit is `LIMIT`, as every query past a
§7.1.3 limit is (ADR-0063 item 8). A filter nested past the reader's bound (§7.1.2) is past `max_depth`, so it is
`LIMIT` at every depth, also when its text is malformed after the point where the reader stops (never closed, say):
the reader answers the first fault it meets. Either setter takes its request's one hard or soft filter, as the typed
setters do:
the later call is the one kept. The filter's text is parsed when the request runs, not by the setter, since a request
names no schema until then (as `fields` does, by name); the API has no parser that returns a typed filter.

`timeout_ms` (ROADMAP 10.1.44, ADR-0063) is the request's deadline (§7.3), given as a time from when the request
starts to run, not as an instant: an instant means something only on one clock (a monotonic instant is not even
comparable across processes), and JSON, a server header or a C call carries a duration as it is. The embedded API's
`SearchRequest::timeout` takes a `Duration` (sub-millisecond ones too) and is the same timeout. The run reads the
clock once, before anything else it does, and the deadline is that instant plus the timeout, on the database's clock:
the monotonic clock its commit policy reads (§8.2), the system's unless a test injects one. The relaxation budget
(§7.6) reads the same clock; a run given its own deadline as well (the engine's `RunOptions::deadline`) stops at the
first of the two. `0` has passed at the search's first read, so the search fails there: a caller that hands on what
is left of a deadline of its own gets the error, not an invalid request. There is no upper bound: an end the clock
cannot represent (checked arithmetic; a timeout of centuries) is no end. A search past it fails as at any deadline:
at the first read of §7.3 that finds the clock at or past it, with no hits, at every relaxation level, L0 and L5
included, never as a truncated or early relaxed page (§7.6: the budget is what truncates). In the embedded API that
error is `CANCELLED` (ADR-0063 item 7: the call was cancelled or ran past its deadline): a synchronous search has no
other interrupt, and an async search whose future was dropped returns to nobody. An async search's timeout runs from
when its job starts on the pool, not while it is queued. The timeout is not part of the cursor's request fingerprint
(§7.4): it does not change the ranking.

### 7.2 Scoring: BM25F
Per term `t` and doc `d` over fields `f` with weights `w_f`:
```
tf~(t,d) = Σ_f  w_f · tf(t,d,f) / (1 − b_f + b_f · len_f(d)/avglen_f)
score(t,d) = idf(t) · tf~ · (k1+1) / (k1 + tf~)
idf(t) = ln(1 + (N − df + 0.5)/(df + 0.5))
```
For a `combined` query (§7.1), `t` is one query word and each field `f` has its own analyzed term `t_f`;
`tf(t,d,f)` is the frequency of `t_f`, and `df` is `max_f df_f(t_f)` (a lower bound on the documents holding any of
them, computable from per-field statistics alone). A `term` query on a `text` field is a `combined` over that field
with its schema `boost` as `w_f`; one on a `keyword` field has `w_f = 1`, `b_f = 0` (no norms) and `k1 = 1.2`, so
a document holding the value once scores `idf(t)` (one holding it `n` times has `tf = n`, as §5.3.4 counts values). `k1` is the fields' weighted mean `Σ_f w_f · k1_f / Σ_f w_f`:
their common `k1` when they agree. `b_f` and `k1_f` are the schema's (§6.2.2).
A `phrase` is one term over its field, with the schema `boost` as `w_f` (as Lucene scores a phrase): `tf(t,d,f)` is
the phrase frequency, the number of distinct positions `s` such that every phrase term holds position `s` plus its
position relative to the first term, and `idf(t)` is the sum of its terms' `idf`s, each from that term's own `df`. So a phrase of one
term scores as a `term` query (unless an analyzer stacks a token on itself, at one position: a start counts once),
and a phrase matches what holds it at least once.
A `bool` scores the sum of its `must` clauses, then its proximity bonus (below), plus the sum of its matching `should`
clauses, each added in query order
(so a document's score does not depend on which segment holds it); `boost` multiplies its query's score, `constant_score` gives each match its
score, and `match_all` scores 0. A `prefix` or `fuzzy` is that sum over the terms it kept, each with the shared `idf`
and, for `fuzzy`, the edit-distance weight of §7.1.
Every score saturates at `f64::MAX` (ROADMAP 8.1.12): a `bool`'s sum and a `boost`'s product that overflow to `+∞`
are `f64::MAX` (a `constant_score` near `f64::MAX` under a `boost` above 1, or a `bool` summing large ones). Each
node saturates its own score, a `bool` the sum of its clauses' saturated scores and a `boost` its query's saturated
score times the boost, so a `boost` of 0.5 around an overflowing `bool` scores `f64::MAX · 0.5`. Scores are never
negative, so a sum saturated at the end equals one saturated at every addition. So no hit, rank score (§7.6) or
explanation (§7.7) carries `+∞`, and a JSON response, which has no `Infinity`, states every score as a plain number.
Saturating is monotonic and never raises a score: finite scores keep their order, scores that overflow tie at
`f64::MAX` (and rank by location, §7.4), and every bound pruning uses (§7.3) still holds.

**Proximity** (ADR-0036). A `bool` adds a bonus for its *adjacent words*: two `must` clauses next to each other in
query order that are both words (a `term` or a `combined`, not under `boost`). For such a pair `(i, j)` and a `text`
field `f` with `positions` in which both words have a term (`t_{i,f}`, `t_{j,f}`), `d_f` is the least, over an
occurrence of `t_{i,f}` at position `p` and one of `t_{j,f}` at `q` (`p ≠ q` when the two terms are the same), of
`q − p` when `q > p` and `p − q + 1` otherwise (reversed, or stacked at one position, costs one more). The pair's
closeness is `π = max_f π(d_f)` over the fields holding both terms in the document, with `π(d) = 1/d²` for `d ≤ 5`
and 0 beyond (0 with no such field). Then
```
bonus = Σ_{adjacent pairs (i, j), query order}  (λ · min(idf_i, idf_j)) · π_{i,j}        λ = 1
```
with each word's `idf` as above (a `combined`'s from its largest `df`); a pair with no field where both words have a
term is left out. A `prefix` or `fuzzy` is not a word here, even one that kept a single term. The `bool` scores `(Σ must) + bonus + (Σ matching should)`, added in that order. No other clause
pairs: not a `phrase`, `should`, `filter` or `must_not` clauses, a word under `boost` (a `fuzzy` term's weight
included), nor a field without positions; a single word is no `bool` (§7.1.1). An OR group (§7.1.1) is a `bool` of `should`
clauses, no word: it pairs with neither neighbour, so no two words pair across it (`red a OR b shoes` has no pair). The bonus is **off by default**: a plan
adds it only when asked (`SearchPlan::with_proximity`). Its measured cost on AND queries buys no nDCG@10 gain yet
(ADR-0036, Results; §16.1), so it stays opt-in until judged queries it can decide show a gain (ROADMAP 15.1.6). A request asks for it with `"proximity": true` (§7.1.4, ROADMAP 10.1.7), which only a search that does not relax takes: a
relaxed search (§7.6) plans every step without it (the bonus across relaxed steps is ROADMAP 10.1.14). Without it the bonus is 0 and not added. With
`B = Σ_pairs (λ · min(idf_i, idf_j))`, summed in pair order, `bonus ≤ B` exactly: each product is monotonic in
`π ≤ 1`, and the sum in each addend. `λ` and the window are constants of the scorer: changing them changes ranking
and goes through the nDCG@10 gate (§16.1).

The typo and exactness tiers (§7.6, ROADMAP 8.2.7) add nothing to the score. A `fuzzy` term's score keeps the
edit-distance weight of §7.1, which orders hits within a step. Across a relaxation level's steps, hits that need fewer
edits, or match words as typed rather than by completion, rank first because they are earlier steps of the cascade,
not because they score higher.

Total = Σ_t score + static_rank contribution (§6.2.3). **Static rank** (ROADMAP 10.1.45). With
`ranking.static_rank`, every hit of a query scores its query's score `q` (the root's, the proximity bonus included
when the plan scores it) plus the contribution `s` of its document, added last: `sat(q + s)`, saturated at
`f64::MAX` as any score. That holds in every view, for a plain search and for every relaxed step that scores a
query (L0 to L4 and L6, §7.6), so it is the score a `score` sort key, a cursor and a rank score see, and of two
documents with equal text scores the one of higher static rank ranks first. L5 `fallback` hits score `s` alone: its
step scores no word, and L5 ranks by the contribution itself, not adding it again (§7.6). Without a static rank, or
with `weight` 0, nothing is added and a hit scores its query's score. The contribution is not normalized to the text
score: BM25F scores are a few units of `idf`, so a `weight` of 1 on `log1p` of a count in the thousands (about 7) can
outweigh the text, and a caller tunes `weight` to the share it wants (the relevance gates of §16.1 run on
collections without a static rank). A view reads each scored document's value from its column (§5.3.5); pruning
bounds the contribution as §7.3 says.

`N`, `df`, `avglen` are **collection-level**, summed across live segments
(and across shards when `global_stats: true`, SPEC §11.5). They are summed from each segment's stored statistics
(§5.1, term `df`, field statistics), which count the segment's deleted documents too until a merge drops them
(§5.5), as in Lucene: a merge of segments without deletions leaves every score unchanged, and one that drops deleted
documents may move scores toward what the live documents alone give (ROADMAP 6.5.5, 7.2.1). The memtable adds its
live documents, as the segment it flushes to will count them. So `N` is the segments' `doc_count`s plus the
memtable's live documents; `df` is the segments' term `df`s plus the memtable's live documents holding the term
(so at most `N`); and `avglen_f = Σ sum_field_len / Σ docs_with_field` (the
mean over the documents that have the field, as Lucene; 1 when none has it). A snapshot computes its segments'
statistics once; a search adds those of its memtable view.

`len_f(d)` is the length the norm byte stores (§5.3.4), not the exact token count: up to 12.5 % lower from 40 tokens
on. `tf~` is summed over the fields in a fixed order, a field without the term adding nothing, of correctly
rounded non-negative products `tf · (w_f / denominator)`, the parenthesis one table entry per norm byte. The score is evaluated as `idf·(k1+1) − idf·(k1+1)·k1 / (k1 + tf~)`, equal to the formula above, because every
floating-point step of that form is monotonic in `tf~`, and each product `tf · (w_f / denominator)` is monotonic in
`tf` and antitone in the norm byte (the denominator's table never decreases with it): so a term's `max_tf` and
`min_norm` (§5.3.1), put in place of a document's frequency and norm byte, give an upper bound of every score in its
list, exactly, and a block's bounding pairs (§5.3.2), each put in place the same way, give in the largest of their
scores an upper bound of every score in the block (every document is covered by one of them), exactly, for MaxScore
and block-max WAND (§7.3). For a `combined` word each field's bound is its block's largest pair product, and the
bound sums them in field order as `tf~` does. A length-normalization denominator is at least `f64::EPSILON` (a damaged norm
byte never divides by zero). The implementation MUST match the reference (`persia-engine/tests/reference`), which
evaluates the formula above on the quantized lengths, within `1e-9 · idf·(k1+1)` (absolute, scaled by the word's
largest score): the subtraction loses relative precision when `tf~` is far below `k1`, but never more than a few ulps
of `idf·(k1+1)`. A score of 0 is what a document that misses the term scores, and also what a document that holds
it can score when `tf~` is positive but this form rounds to 0 or just below (the implementation takes `max(0, …)`,
so a bound stays non-negative). Whether a document matched is which postings it is on, not whether its score is
positive. The weight is not given a floor: any finite `w_f` in `(0, 1000]` is legal (§6.2.2).

### 7.3 Execution
- Per segment: build term iterators → boolean combination → collect top-k with **block-max WAND** (or `MaxScore`).
  Pruning never changes results: a document is skipped only when an upper bound of its score, summed in the same
  (query) order as the score with each clause's bound in its place (a term's `max_tf` and `min_norm`, or the largest
  of a block's bounding pairs' scores, §7.2), is at most the score of the `k`-th hit kept (strictly below it for a sort led by the score with further keys,
  §7.4). Floating-point addition is monotonic, so such a bound holds exactly. Hits rank by score descending, then
  docid ascending, and a view is walked in docid order, so under the score alone a document scoring at most the
  `k`-th kept hit loses to every hit kept.
  Pruned and exhaustive top-k are the same hits, scores bit for bit.
  A threshold on the whole score reaches a `term`, the `should` clauses of a `bool` without `must` (a filter scores 0,
  so with filters too), the `must` clause of a `bool` with one and no `should` (a filter scores 0, so with filters
  too), and what `must_not` and `boost` wrap. A `bool` with several `must` clauses, or with `should` clauses beside
  `must`, takes the threshold itself (ROADMAP 7.4.8), and its clauses get none (what one may skip depends on what
  the others score there; but its `should` clauses do when its `must` clauses cannot score above 0, the whole score
  being theirs): from each target it sums its clauses' bounds in query order, as the score is, through
  the first of their ranges to end, and skips that range when the sum is at most the threshold (block-max AND; a
  `should` side without a document there adds nothing). A `bool` with a proximity bonus (§7.2) adds its `B` after its `must`
  clauses' bounds, where its score adds the bonus, so each of these bounds still holds exactly; the `must` side's bound
  below includes it. A document whose clauses, scored, plus `B` are at most the threshold is skipped
  before its positions are read. Its clauses are scored for that before a filter checked per candidate or a
  `must_not` clause rejects it, so a corrupt norm of such a document can fail the search. Where the `must` clauses' bound alone is at most the
  threshold, a document the `should` clauses miss scores at most it, so only documents holding a `should` clause
  are scored in that range, and the walk to the next one never passes the range's end (as Lucene's ReqOpt). Every document a pruned matcher returns has its exhaustive score. A
  disjunction's block bound is the block bounds of its clauses with a document there, summed in query order.
  Clauses under `constant_score` are walked exhaustively. A disjunction prunes with block-max WAND by default;
  `MaxScore` (whole-list bounds only) is the other strategy, and where a clause has no block bounds (a phrase)
  block-max WAND uses its whole-list bound.
  A `minimum_should_match` `m ≥ 1` (§7.1) makes the `should` clauses one required disjunction of at least `m` of
  them, pruned as any disjunction. It takes the threshold on the whole score when the `bool` has no `must` (a filter
  scores 0). Beside `must` it is one more clause of the `must` conjunction, after them in query order, so the
  conjunction takes the threshold (block-max AND) and the score is the same sum. Under block-max WAND its pivot is
  also at least its `m`-th clause in document order (a document before that one's holds fewer clauses), and
  `MaxScore` stops looking a document's clauses up once those found and those left cannot reach `m`. Exhaustively,
  a document on fewer than `m` clauses is passed over, on to the `m`-th smallest of the clauses' next documents.
  When `m` is the number of clauses that can match in the view, it is their conjunction, summed in query order as
  the disjunction sums them. A bound stays the disjunction's: `m` only removes matches, so it lowers no score.
  A bound is only as good as the block it describes: scoring a document whose frequency is above its block's `max_tf`
  (checked when the block decodes), whose norm is below its block's `min_norm` (checked when it is scored), or whose
  product `tf · (w_f / denominator)` in a field (§7.2) is above the largest of its block's pairs' products in that
  field (checked when a word scores it: a pair that covers the document, §5.3.2, gives at least its product, so a
  valid block never fails this; a phrase scores its own frequency, not a term's, and checks only the norm) is
  corruption: a search that scores such a document fails instead of ranking it above a bound another document was
  skipped by. Blocks pruning skips are not read, so their bounds are checked only by `Segment::verify`.
  With a static rank (§7.2, ROADMAP 10.1.45), the whole score is the query's plus the contribution, and the bound
  adds a bound of the contribution the same way: per segment, `M`, the contribution of the largest key the FOR blocks
  of the static rank's column may hold (the largest of the blocks' minimum plus `2^width − 1`, §5.2.1, stopped at
  `f64::MAX`'s key for an `f64` column; the contribution never decreases with the key, §6.2.3), and 0 for a column
  without values (a field added since the segment was written, say). A bound `Q` of the query's score gives
  `sat(Q + M)`, which bounds `sat(q + s)` exactly, as addition and saturation are monotonic. A threshold `t` on the
  whole score reaches the query's matchers as the largest `t'` found with `sat(t' + M) ≤ t`, so a document they
  skip scores at most `t` in all. The segment's largest key is read from its column's block bounds the first time a
  view of it takes a threshold or a bound, not before (L5's walk, a facet count and an exhaustive search read none:
  an exhaustive search's matchers ignore a threshold, so none is passed on), and kept: a segment never changes, so
  later searches read no block for it. A corrupt block fails a search that reads it, and a failed read is not kept,
  so every search that needs it fails the same way. A view without block bounds (the memtable) takes no threshold:
  its matches are all scored. Pruned and exhaustive top-k are still the same hits, scores bit for bit.
- Filters evaluate to roaring bitmaps (or column predicates) intersected with candidates before a document is
  scored. Each view evaluates a `bool`'s filters once: `term` and `terms` on a `keyword` field from its postings,
  on a `bool` field from which documents have a value and which hold `true` (a segment's presence and `true` bitmaps,
  §5.3.5; `false` is a document with a value that does not hold `true`), on a numeric or `datetime` field (and
  `range`) from the column's order-preserving keys (§5.2.1, an exclusive bound being the next key inward), `exists`
  from which documents have a value, and `not` as the complement among the view's documents;
  the deleted ones are then left out, so no filter selects one. A segment scans a numeric or `datetime` column's keys
  by FOR block (§5.2.1): a block whose bounds (its minimum, and the minimum plus `2^width − 1`) hold no key the filter
  selects is not decoded (it is still read and checked as a FOR block), and one whose bounds the filter selects whole
  selects its documents with a value without decoding their keys. A `bool`'s filters that read only column keys
  (`range`, and `term`, `terms` and `exists` on a numeric, `datetime` or `bool` field, and `and`, `or`, `not` of those)
  may be checked per candidate instead, as column predicates, when its `must` clauses match few of the view's
  documents (by their cost estimate): at most a third with no other filter, at most a fifth beside filters that read
  postings, norms or ords, which are then selected as a bitmap and the column ones checked among its documents
  (ROADMAP 7.4.13, 7.4.16; the shares are fitted on a benchmark sweep, `docs/benchmarks.md`). The documents and
  scores are the same either way. A segment's tombstones
  are excluded by its postings iterator before a document is scored or offered to the top-k collector, so a deleted
  document cannot enter the heap or raise the competitive threshold. Block upper bounds may still cover deleted
  documents; that only loosens pruning.
- Segments are searched in parallel: each non-empty view (a segment or the memtable with a document; an empty one
  matches nothing) is a task on a thread pool (the caller's choice: the calling thread, a shared default pool, or its
  own pool). The shared default pool is the engine's own, of four threads (fewer on a machine with less parallelism),
  started on first use and shared by every search of the process that chooses it (ROADMAP 15.2.23, measured: a
  query has as many tasks as views, and a pool of one thread per logical CPU woke workers that found no view, which
  cost CPU and context switches and bought no latency; `docs/perf/2026-11-30-pool.md`); a caller that wants
  another size builds its own pool. **The four were fitted on one client**, a search at a time: with searches
  running concurrently from several threads, four threads are shared by all of them, and the process's search
  throughput may be lower than it was on rayon's pool of one thread per logical CPU, where each search found idle
  workers; that case is not measured, the server's load test (ROADMAP 15.1.3) reads it, and the size is re-fitted
  there if it reads otherwise. Under the shared default pool the calling thread, which is not one of the
  pool's threads, runs the first view itself while the pool runs the others, instead of waiting idle for them
  (ROADMAP 15.2.22: one worker and one wake-up fewer per search; the hits are the same, since each view keeps its
  own top-k and the merge is in view order, below). Under the shared default pool, a search whose estimated work is below an engine threshold runs its views
  on the calling thread instead, in view order, as the calling-thread choice does (ROADMAP 15.2.10: dispatching a task
  per view costs more than such a search). The estimate is the postings the query's matchers walk at most, read from
  the collection statistics the plan already holds (a term's `df`, a combined's fields' `df`s summed, a phrase's or a
  conjunction's cheapest clause, a disjunction's clauses summed, an expansion's kept terms at the most common one's
  `df`, and every word at least a floor of a few dozen postings, what opening its list in each view costs); a query
  whose work is not bounded by postings (e.g. `match_all`, a `bool` with filters, a `bool` of exclusions alone) has
  none and keeps the pool. The threshold is the engine's, fitted on its benchmarks, not a setting. A search that chose the calling thread
  or its own pool is never redirected. Each view keeps its own top-k; they merge in view order into the global top-k
  (the order below), so the hits, scores bit for bit, do not depend on the threads or the timing, the redirection
  included. A view that keeps `k` hits shares the worst one's score `t` with the others while they run:
  with the score alone, a later view may skip a document scoring at most `t` (the shared hits win its ties), an earlier view only one
  scoring below `t` (its tie would rank first). When the views that have finished are a prefix of the view order
  (always on the calling thread, where they run in order), the `k`-th best score of all their hits merged is shared
  as well; every view still running comes after them, so it may skip a document scoring at most that. With a sort led
  by the score with further keys (§7.4), every view skips only a document scoring below either shared threshold,
  whichever view it came from: one tied with it may still win on a later key. With facets every match is counted,
  and each view counts its own; the counts are summed. When several views fail, the error returned is that of the
  first of them in order. Whether a
  view fails can depend on the timing: a pruned view does not read the blocks a threshold skips (their bounds are
  checked only by `Segment::verify`), and the threshold may come from another view. Hits returned without an error
  are the same either way.
- A search may carry a deadline (an instant of an injected clock; a request gives it as `timeout_ms`, a time from when
  it starts to run, §7.1.4) and a cancellation token. They are read before the search starts (so a search with no
  view to run, or `k = 0`, stops too), as each view's collector starts (after its
  matcher is built), every 256 matches a view yields, before each facet a view counts, before the page's
  documents are read, and before the hits of each view are explained (§7.7). The readers of a view a search opens read them too, every
  1024 steps of all of them together: a postings list (a document moved to, a block bound skipped to), a term stream,
  a column scan, a column's keys or values read by docid, and a scan for the next live document (`match_all`); a
  §7.1 expansion walked through the search counts its steps over every view as one. So a matcher's walk between two matches (a phrase whose terms never
  line up, a conjunction or a pruning disjunction skipping), a filter's scan while a view's matcher is built,
  counting a facet, a column sort, explaining a hit and, when planning walks the terms through the search's
  execution, a §7.1 expansion stop too. At the first read that finds the token cancelled or
  the clock at or past the deadline, the search stops with an error (cancelled, or deadline exceeded; a cancellation
  wins) and returns no hits: a page cut short would rank hits a full search does not return. Between two reads
  nothing is interrupted: a step of a reader (one block decoded, one term of an automaton's walk over the
  dictionary), set operations on bitmaps, one chunk of the memtable's copies for a view (a fixed number of items under one read lock, 1024 today, a tuning
  value: its terms, column keys, deletions, a `bool` column's trues, which documents have a value, a field's keys or
  keyword values, and norms; ROADMAP 7.6.5, 7.6.6), reading the page's documents, asking the operating system for
  the search's next blocks ahead (§10.6: one pass over the segments before the first view, calls that do not wait),
  and the check of an FST at its
  first use (§5.3, ADR-0072: one walk of a segment's `TermDict` or `IdMap`, the first time a search reads it after the
  database's open) run to their end first. Those
  copies step between their chunks, never under the lock: one step per term tried and one additional step per matched term after its `df` is counted, column key, kill version, length,
  keyword posting and keyword value, so an expansion that matches nothing in a large memtable or a filter, sort or
  facet over one stops too; norms one step per chunk, since copying a norm costs less than a step. When another view
  of the same documents has shared a field's column keys or `keyword` column (§10.6, ROADMAP 7.5.7), a view reads
  that shared copy: it copies nothing and takes no step for the copy, and a filter scan of those keys still steps once
  per key. Reads the search asked the operating system for ahead (§10.6) may still be in flight after a deadline or a
  cancellation; the hints ignore their own failures and never run a check the search would not run at that point, so
  the order of reported errors is unchanged.
  Returning the best so far is relaxation's budget (§7.6), not this.
- Memtable is searched like a tiny segment (near-real-time visibility after `put` returns), after the segments.
  Until the commit that flushes it tombstones them (§8.3), the copies in the segments of every id the memtable has a
  put or a delete of are left out like deleted documents, as of the memtable view searched, so each id shows once.
  Across views, hits rank by score descending, then segment order (the manifest's) with the memtable last, then
  docid.

### 7.4 Sorting, pagination
`sort` is `"score"` or a list of at most 16 keys, each `"score"`, `{"score": {"order"}}` or
`{"field", "order", "missing"}`. In the request JSON (§7.1.4), `[]` is an error, since it names no order (write
`"score"`); in the embedded Rust API, `Sort::new` with no keys is `Sort::score()`.
A field key names a field with a column (§5.3.5): `keyword`, `i64`, `f64`, `datetime` or `bool`. `order` is `"asc"` or
`"desc"` (default: `"desc"` for `score`, `"asc"` for a field); `missing` is `"last"` (default) or `"first"`, wherever
`order` puts the values. Values compare as their type does: numbers and datetimes by value (as the column's
order-preserving keys, §5.2.1), `false` before `true`, keywords by bytes. A document with several keyword values sorts
by its smallest one ascending and by its largest one descending. Scores compare with `-0.0` equal to `0.0`. Hits rank
by the keys in order, then as §7.3 breaks ties: segment order (the manifest's) with the memtable last, then docid. Every
hit has its score, sorted by it or not.

The page is `offset` (default 0) hits from the top, then `limit` (default 20); `offset + limit` is at most 10 000
(a constant, not an option). `search_after` is the cursor of a hit returned before: its sort values (one per key: the score, the key, the
keyword bytes, or missing) and its location (segment index or memtable, and docid). The page then starts after it:
only hits that rank after the cursor count, `offset` included. The cursor records the sort it was ranked by: each
key's field (or the score), order and placement of missing values. A cursor of another sort (another key, order or
placement, or another number of keys; the score descending and the score ascending are different keys) is an error,
and so is one whose values do not match the sort's keys in number and type, or whose location names a segment the
view does not have. The cursor also records the snapshot it came from (the commit `seq`), the collection,
and the memtable view's version. A search on another snapshot, collection, or memtable view is an error: locations
are indices into the view that returned the cursor, so using it elsewhere would repeat a hit tied with it on every
key or pass one over. The same snapshot and the same memtable view page exactly. A cursor from a relaxed search
also records its hit's step, its cascade's last step and its hit step (§7.6). It also records whether its plan scored proximity
(§7.2): a page under a plan with the other setting is an error, since the bonus changes the scores and so the order.
It records the relaxation settings of its search too, none for a plain search or one of L0 alone, and a page under
other settings is an error (§7.6, ROADMAP 8.3.1).
A cursor from a request (§7.1.4) also records the *request fingerprint* (ROADMAP 10.1.24): XXH3-64 of a canonical
encoding of its `q` (as written), the fields it searches (when `fields` is left out, every `text` field with its
boost), `filter`, `soft_filter` and the limits of §7.1.3, the parts its ranking depends on that the cursor records
nowhere else. A page of a request whose fingerprint differs is an error (an invalid argument), checked after the
checks above, so a cursor of another view, sort or setting is reported as that. The page (`limit`, `offset`), the
facets, the projection and `explain` do not count, as they do not change the ranking. A search run without a request
(the engine's own `search` and relaxed search) records none, so its cursors and a request's do not page each other. The
encoding is ADR-0062's (item 11, amended); `q` is hashed as written, not as analyzed or compiled. So a `q` holding `OR`
has the fingerprint it had when a build read `OR` as a word (before ROADMAP 10.1.70): that change of what `q` means
took a new token version, 3, so that such a token is refused rather than paging another ranking (ADR-0074).
A request sets `proximity` (§7.1.4), and a caller building its own
`SearchPlan` sets it on the plan; the relaxed search always plans without it, so a cursor from a proximity-on search
pages only a plain search asked with `"proximity": true`.

In JSON a cursor is a *cursor token* (ROADMAP 10.1.10, ADR-0062): a request's `search_after` takes one, and a response
gives each hit's cursor as one (ROADMAP 10.1.13). A token is opaque text: base64url without padding (RFC 4648 §5) of a
binary encoding of the cursor that starts with a version byte and ends with the CRC-32C of every byte before it.
Version 3, integers little-endian, `varint` as §4.1:
```
u8      version = 3
u8      flags: 1 proximity, 2 has step, 4 has relaxation settings, 8 the location is the memtable, 16 has a request
        fingerprint, 32 the step is L5 `fallback`'s (only with "has step"); other bits 0
u64     snapshot seq
u64     memtable view version
varint  collection name length, then its UTF-8 bytes
varint  segment index            (absent when the location is the memtable)
varint  docid (u32)
varint  number of sort values, then each: u8 tag, 0 missing | 1 score (u64: the f64's bits) | 2 column key (u64) |
        3 keyword (varint length, bytes)
varint  number of sort keys (at most 16), then each: u8 bits, 1 a field (else the score) | 2 descending |
        4 missing first (a field's only); then, for a field, varint field id
varint  step, varint last step, varint hit step                              (only with "has step")
varint  level bits (bit i: level Li), varint min_results, u8 1 fill | 2 filters last_resort
                                                                             (only with "has relaxation settings")
u64     request fingerprint                                                  (only with "has a request fingerprint")
u32     CRC-32C of every byte above
```
Version 1 (ROADMAP 10.1.10) had neither the flag 16 nor the fingerprint. Version 2 has version 3's layout, but its search
read `OR` in `q` as a word (ROADMAP 10.1.70, ADR-0074): its fingerprint would accept a page whose query now groups the
words, and whose steps are other steps. Version 3 refuses both as any version it does not read (an invalid argument
that names the version): there is no compatibility promise before 1.0, and a page of either could not be checked
against its request.
Nothing stores a token, so it is not an on-disk format (§15) and has no fixture directory. Clients hold tokens
between requests, though, and a token outlives the process that made it while its snapshot and memtable view are
still the ones searched, so the version byte is its compatibility rule: any change to the layout, or to what a field
means (a new level, a new kind of sort value), takes a new version; a build refuses the versions it does not read;
and a golden test per version pins the text. Decoding reads the version first (a later version may define the rest
differently), then the checksum, then each field, and never panics. It accepts only the one encoding of a cursor: no
unknown flag, tag, level bit, sort key bit or setting bit, no overlong varint, no byte left over, no padding, so encoding a decoded
cursor gives back the token. Text longer than 1 MiB (a request's bound, §7.1.4), text that is not base64url, another
version, a checksum that does not match and a field that is not well formed are each an error of the request (an
invalid argument), not a different cursor. The checksum finds damage, not forgery: a token is not authenticated, so a
decoded cursor is checked as any cursor is (the checks above), and one from another collection, snapshot, sort or
`relax` is refused by them. A cursor only says where a page starts in a ranking the caller could already ask for: it
grants nothing a request without it could not read.

Without a facet, two sorts skip matches; with one, every match is visited (a facet counts them all). Pruning (§7.3)
applies when the first key is the score descending (`"score"`, or a list led by it): then only the threshold of the
hits after the cursor matters. With the score alone a match scoring at most the worst kept hit is skipped (it loses
the tie by location). With further keys, such as `["score", {"field": "updated_at", "order": "desc"}]` to break
ties by recency (ROADMAP 7.4.11), a match scoring as much may still win on a later key, so only one scoring below it
is skipped, in every view, whichever view the threshold came from; a match scoring below it is not compared on the
later keys either (their columns are not read). A sort whose first key
is a numeric or `datetime` field with `missing: "last"` skips in each segment the FOR blocks (§5.2.1) whose keys all
rank after the worst of the hits the view keeps: a block's keys lie between its minimum and the minimum plus
`2^width − 1`, and a document without a value ranks after every value; with that one key, a tie ranks after the kept
hit too (docids ascend). A skipped match is not scored, and a column sort without a `score` key scores only the
matches it keeps, so a corrupt norm of a match it does not keep is not found (as with pruning, §7.3). Either way the
hits are those of visiting every match. Every other sort visits every match: led by the score ascending, by a
`keyword` or `bool` field, or by a column with `missing: "first"`. A collection-level default tie-break would be a
schema option, so a new manifest `version` (§8.7); it is not part of v1 (ROADMAP 32.5.1).

### 7.5 Facets
`facets` lists at most 16 `keyword` fields with `facet: true` (§6.2.2; a field may repeat), each with `size` (top-N
values, 1 to 1 000, default 10).
A facet counts, per value, the live documents the query matches that hold it (a document counts once per distinct value),
over every match, whatever the page: per segment from its keyword column (§5.3.5) for its matches, in the
memtable from its postings, then merged by value bytes, so counts are exact. The values returned are the `size` with the
highest count, then ascending bytes; a value no match holds is not returned. When the
relaxation cascade runs (§7.6), a facet counts the matches of every step up to and including the hit step that a page
holding every hit would build, each document once, at its first step (ROADMAP 8.1.9, ADR-0061). That page is the one
from the top whose window is past every hit: without `fill` it builds the steps every page builds; with `fill`, every
step of the levels that fill, until the steps run out. It collects every match of each step it searches, so its steps
after its hit step match nothing, and the set is every step it builds. So every page of one query on one snapshot
counts the same, with or without `fill`, by offset or by cursor. The filter step (`filters: "last_resort"`, §7.6)
counts when it is among those steps (when the steps before it found fewer than `min_results` hits from the top): its
matches are documents the request's `soft_filter` rejects. A skipped step (§7.1.3) matches nothing, and a cut one
counts its cut matches, as every page cuts it alike. A page with `fill` and facets therefore builds, once it has its
hits, the remaining steps of the levels that fill, and searches each only to count it: those steps collect no hit, are
not listed in `applied` or `level`, and are not the cascade's last step a hit's cursor records. They are excluded from
the later steps and held to the limits as any step. A page the budget truncates (§7.6) counts the steps it completed.
After a cursor of L5's step (§7.6 "Budget", ROADMAP 8.1.34), a `fill` page with facets builds no step past its own
only to count it, and still counts as a page holding every hit: L5 matches every document the filters keep that no
earlier step matched, so the steps through L5 count each such document once, whichever steps came before it.
When the budget passes in a step a page searches only to count it, the page is not truncated (its hits, `level` and
`applied` are whole, §7.6), but its facets count only the steps searched before that one: they are partial, and the
response does not say so (ROADMAP 8.1.31). The counts are kept once per query (ROADMAP 8.1.11): a collection's
snapshot keeps the counts of a page from the top (without a cursor) that counted every such step, the budget passing
in none of them. A cursor page keeps none: its cursor may come from a page the budget truncated, whose last step
(§7.6) stops short of the steps a page from the top builds, so it may count fewer. They are keyed by the memtable
view's version, the query and its compilation,
the soft filters the filter step may drop, the relaxation settings, the step limits and the facets asked for, and a later page of the
same query reads them instead of searching any step only to count it. The cache holds at most 32 counts and 1 MiB,
evicts the least recently used first (by a counter of uses, not a clock), and goes with its snapshot at the next
publish.

#### 7.5.1 Hits
A hit returns its location, score, sort values (§7.4: its cursor) and document: the id, the blob reference when it has
one (§9.1), and its stored fields (§6.4.2) after the projection. The projection is every stored and extra field
(default), none, or a list of names: a field of the schema with `stored: true`, or in a collection that is not
`strict` an extra field; another name is an error. A document lacking a projected field returns without it. In a
request's JSON it is the key `projection` (§7.1.4). With `none`, a hit of a segment is read from its `IdList` and
`BlobRefs` records alone (§5.3.6), never from its `DocStore` row: the row's blocks are neither decoded nor checked,
so a damaged row fails only a search whose projection is not `none`, and a damaged `IdList` or `BlobRefs` record
only a search whose projection is `none` (the row carries the id and the blob reference too, §6.4.2; `verify` checks
that the records and the rows agree, §5.5, ADR-0031) (ROADMAP 15.2.20).

#### 7.5.2 Response JSON
A response is one JSON object (ROADMAP 10.1.13, ADR-0065), written by the engine beside the request JSON it answers
(§7.1.4), so the embedded API, its bindings and the server write the same text. The embedded API writes it from its own
response (`persia::SearchResponse::to_json`, also its `serde::Serialize` impl; ROADMAP 10.1.25, ADR-0065 amended), the
same text as the engine's for the same search; a hit's typed getters (`Hit::sort_values`, `step`, `rank_score`; ROADMAP
10.1.30, ADR-0065 amended) return what its JSON states. Its keys come in this order, and so do
the keys of each object in it; a value that is absent is left out, never `null`:
```jsonc
{"hits": [{"document": {"id": "a", "title": "red shoes", "price": 80.5},   // §6.4.1's output form, projected (§7.5.1)
           "score": 1.25,
           "sort": [1.25, 80.5],                 // one per sort key (§7.4); null for a document without a value
           "cursor": "AwAD...",                  // the cursor token of the page after this hit (§7.4)
           "explanation": {"relaxed": {...}},    // only with "explain": true (§7.7)
           "level": "exact", "step": 0, "rank_score": 1.25}],   // a relaxed search's hits only (§7.6)
 "facets": [{"field": "brand", "values": [{"value": "nike", "count": 3}]}],   // request order (§7.5)
 "relaxation": {"level": "exact", "applied": [], "original": "red shoes", "effective": "red shoes",
                "corrected": {}, "truncated": false, "filters_dropped": false},   // §7.6
 "query_truncated": false}               // §7.1.1
```
- `document` is the hit's document in the output form of §6.4.1: `id`, then `blob` when it has a blob reference
  (§9.1), then its projected fields in name order.
- Every number is a plain finite JSON number (§7.2: a score is never `Infinity` or `NaN`), written in the shortest form
  that reads back as the same `f64`; counts, steps and positions are integers.
- A sort value is typed by its key: the score and an `f64` field as numbers, an `i64` as an integer, a `datetime` as
  §6.4.1's output text, a `bool` as `true` or `false`, a `keyword` as below, and `null` when the document has no value.
- A *keyword value* (a keyword sort value, a facet value, an explained term) is a JSON string when its bytes are UTF-8,
  and otherwise the object `{"base64url": "<text>"}`, its bytes as the cursor token's base64url without padding
  (§7.4). Documents write their keywords as strings, so the object form is for values the index holds as bytes.
- `relaxation` has `level`, `applied`, `original` and `effective` when the query was compiled from `q`, `corrected`
  (an object from each word the fuzzy level replaced to the term it searched, in query order; a word the query repeats
  is named once, as its corrections are the same), `truncated`, `fallback` when L5 found the hits, and
  `filters_dropped` (§7.6). A plain search (`relax: false`, §7.1.4) states `level: "exact"`, `applied: []`,
  `truncated: false`, `filters_dropped: false`, and its text as L0 states it (`original` as read, `effective` the
  clauses that compiled), as a relaxed search that stops at L0 does; its hits have no `level`, `step` or
  `rank_score`.
- An explanation node (§7.7) is an object of one key naming its kind, whose value holds its parts: `word` (`score`,
  `idf`, `k1`, `tf`, `fields`: each `field` by name, `term` as a keyword value, `tf`, `norm`, `length` except for a
  `keyword` field, `factor`, `contribution`), `phrase` (`score`, `field`, `terms`, `idf`, `k1`, `freq`, `norm`,
  `length`, `factor`, `tf`), `bool` (`score`, `must`, `proximity` when it has one: `score` and `pairs`, each `first`,
  `weight`, `field` and `distance` when a field holds both words, `closeness`, `score`; then `should`), `boost`
  (`score`, `boost`, `query`), `constant_score` (`score`, `query`), `match_all` (`score`), `static_rank` (`score`,
  `value` when the document has one and the static rank a `weight` above 0, §7.7), `with_static_rank` (`score`,
  `query`, `static_rank`: an object of `score` and `value` when the document has one, as the `static_rank` node
  holds them; ROADMAP 10.1.45) and `relaxed` (`level`,
  `step`, `applied` except at L0, `score`, `explanation`).

Writing a response fails only on a broken invariant (a field id of another schema, a value of another type than its
field, a number that is not finite): it is reported, not written as JSON a reader would take for a value.

### 7.6 Zero-results avoidance (default on)
If the number of hits `< relax.min_results` (default **1**), the engine runs the **relaxation cascade**,
stopping at the first level that satisfies `min_results` (or continuing to fill `limit` if `relax.fill = true`):

| Level | Name | Behavior |
|---|---|---|
| L0 | `exact` | All query terms required (AND), analyzed; an OR group is satisfied by any one of its operands (§7.1.1) |
| L1 | `synonyms` | Expand terms with collection synonyms (OR within group; cap expansions per matched term, default 50; §6.3.2) |
| L2 | `drop_terms` | `minimum_should_match` (§7.1) steps over the `n` terms: 100% → 75% → 50% → 1 term, each percentage `p` the count `max(1, ⌊p · n / 100⌋)` (rounded down, as Elasticsearch does; a step whose count repeats the previous one, L0's `n` first, is not built, so 100% never is). Any `count` of the terms match; stopwords and low-IDF terms are the ones a step reports dropped first (below) |
| L3 | `prefix` | Prefix-expand the last term if len ≥ 2 (and others if len ≥ 3) via FST range scan (cap expansions, default 50) |
| L4 | `fuzzy` | Edit distance 1 (len 4–7) / 2 (len ≥ 8) via Levenshtein automaton ∩ FST (cap expansions, default 50); corrected terms reported |
| L5 | `fallback` | Per collection: `static_rank` (top by static rank / recency), `none` |
| L6 | `filters` | Only with `relax.filters = "last_resort"` while the cascade is enabled: L0's query without its soft filters (`soft_filter`, §7.1.2; the hard `filter` stays), when the query has one, searches a word and every earlier step found fewer than `min_results` hits (below). A query without a soft filter, or that searches no word, builds none |

Rules:
- Results from a stricter level always rank above results from a looser level: the level (its step) leads the rank
  key, before the sort (ROADMAP 8.1.3, below).
- The response MUST state what happened. For `zapatilas rojs` over a collection with one `standard` text field
  whose only document holds `zapatillas rojas`, no synonyms and the default relaxation (the default levels,
  `min_results` 1, `fallback` `static_rank`, no `fill`), L1 builds no step, L2's one rung (`drop_terms:75%`, one of
  the two words) and L3's `prefix` step find nothing, and L4, since `zapatilas` may take two edits, first searches
  every word within one edit (`fuzzy:1`, ROADMAP 8.2.7), which finds the document
  (`crates/persia-engine/tests/relax_spec_example.rs` runs it):
```jsonc
"relaxation": { "level": "fuzzy", "applied": ["drop_terms:75%","prefix","fuzzy:1"],
                "original": "zapatilas rojs", "effective": "zapatillas rojas",
                "corrected": {"zapatilas":"zapatillas","rojs":"rojas"}, "truncated": false,
                "filters_dropped": false }
// when L5 found the hits:  "level": "fallback", "applied": [..., "fallback"], "fallback": "static_rank"
// when the filter step found hits: "level": "filters", "applied": [..., "filters"], "filters_dropped": true
```
  `level` is the level of the last step the cascade built and did not skip (`exact` when L0 had enough or no later
  level built a step that fits the limits; a cursor's page builds the steps before its own without searching them), `applied` what each step after L0 applied in build order (empty when no level built a
  step; a step cut or skipped to fit §7.1.3's limits is listed with `:cut` or `:skipped`), `original` the
  user text, `effective` the text of the *hit step*'s query, `corrected` each term the fuzzy level replaced in it, in
  query order, `fallback` the order L5 ranked its hits in (`"static_rank"` or `"recency"`, below) when the hit step is
  L5's and absent otherwise (the explicit flag that the query's ranking ends with documents its words do not match: as
  `effective`, it is the cascade's, the same on every page, and each hit's `level` says which hits are L5's), `filters_dropped` whether the hit step is the filter step (`true` only then: some hit of the ranking does not pass the
  request's `soft_filter` (the hard `filter` it passes); the same on every page, as `fallback`, and each hit's `level` `filters` says which, ROADMAP 8.2.6), and `truncated` whether the budget cut a step of the page (below; not a step searched only to count facets, §7.5). Without `fill`, every page of one query on
  one snapshot states the same, unless the budget truncated it; with `fill`, a deeper page may build, and state, more
  steps. Each hit also states its `level`, its step and its rank score (below). The engine's `Relaxation` (ROADMAP
  8.1.5) defines every field. The *hit step* (ROADMAP 8.1.22, ADR-0043) is the last step of the cascade that found a
  hit, L0 when none did: `level` and `applied` say what the cascade built, `effective` and `corrected` what the hits
  were searched for, so a last step that adds no hit (its matches all an earlier step's) does not name terms or
  corrections no hit was found by. A step found a hit when its search collected one; every step a page searches from the top
  is searched for at least one hit (it is built only while hits are missing), so whether it found one does not
  depend on the page. A hit's cursor records the hit step (below), and a cursor's page states the later of the
  cursor's and the last step that found a hit on that page, as it may not search the step again. `original` is the text read of `q` (§7.1.1's sources), and `effective` the text of
  the hit step's query, rendered from its clauses' source text: at L0 the clauses that compiled, one space apart
  (ROADMAP 8.1.7), at L1 the same (its step keeps every clause, ROADMAP 8.2.1, below), at L2 the clauses its step keeps
  (ROADMAP 8.2.2.2, below), at L3 L0's, at L4 L0's with each corrected word replaced by its correction (ROADMAP
  8.2.4.3, below), and at L5 its excluded clauses alone (empty when it has none: no word was searched, ROADMAP 8.2.5), and at L6
  L0's (ROADMAP 8.2.6). Every step a level builds from a query compiled from `q` states its text, the tier steps
  (`prefix:last`, `fuzzy:1`) included, so `effective` is present for a compiled query whichever step is the hit step
  (ROADMAP 8.1.14). `original`, `effective` and `corrected` are absent (empty) when the query was not compiled from `q` (a
  programmatic query): it has no user text, and the AST has no faithful `q` form (combined weights, boost, prefix,
  fuzzy). `corrected` is empty unless the hit step is L4's.
- Filters are **never** relaxed unless `relax.filters = "last_resort"` is explicitly set (default: never), and the
  request's `filter` never at all (ROADMAP 8.2.13). With `last_resort`, one step after every other level, L6
  `filters`, drops the request's `soft_filter`, only when those levels found fewer than `min_results` hits (ROADMAP
  8.2.6, below).
- Relaxation has a time budget (`relax.budget_ms`, default 50 ms); exceeding it returns the best so far with
  `truncated: true` (below).
- Disable per query with `relax: false`.

The plan (ROADMAP 8.1.1): L0, then the levels `relaxation.levels` names in cascade order, then L5 unless `fallback`
is `"none"`, then L6 when `filters` is `"last_resort"`. A level builds
its queries only when the cascade reaches it, so a query that has `min_results` hits at L0 builds nothing more. A
level may build several queries, its *steps*, strictest first (L2's ladder). A level that builds none for a query is
skipped and not listed in `applied`. Every level builds its steps from L0's query, not from an earlier level's steps:
L4 `fuzzy` corrects every term of the query, not only those the last L2 step requires (the example above keeps both
words; ROADMAP 8.1.10). Every level builds queries; L5 builds one whose hits it ranks itself (ROADMAP 8.2.5, below).

A required clause a caller added beside a compiled query's clauses (§7.1.1, `Compiled::with_query`, ROADMAP 8.2.15,
ADR-0056) is carried unchanged by every step: L1 requires it beside the runs and other clauses, every L2 rung requires
it beside its `minimum_should_match` over the terms (it is not a term), L3 and L4 keep it after the words they
rewrite (it is not rewritten, and the last term stays the last clause's), L5 selects only documents that match it,
and the filter step keeps it, as L0's root. It is not rendered in any step's `effective`, which names the clauses
alone.

An OR group (§7.1.1, ROADMAP 10.1.70, ADR-0074) is one required clause to every level, and the cascade is the same for
a query that holds one: `min_results` counts its hits from the top as for any query (a group widens L0, so such a
query relaxes only when L0 still found fewer), every level builds its steps from L0's query, and the steps nest and
exclude as below. L1 does not expand inside a group (a group ends a run; ROADMAP 10.1.71). L2 keeps or drops a group whole, as one
term: dropping one of its operands would require more, not less. L3 and L4 rewrite the word operands of a group in
place, as they rewrite word clauses, and leave its phrase and `field:` operands exact: a group stays a group, each
operand matching as its word does at that level. L5 drops a group with the other required clauses (of `a OR b` alone,
the query is the group's `bool`, which has no `must_not` or `filter`, so L5's query is `match_all` under the
request's filters), and L6 keeps it. A query whose one required clause is a group (`a OR b`, also `a OR b -c`) has one
term, so L2 builds no step for it.

A query's `relax` (ROADMAP 8.3.1, ADR-0045) is `false`, `true` or an object. `false` is `{"enabled": false}`, and
`true` is `{"enabled": true}`. The object takes the keys of §6.2.3's `relaxation`: `enabled`, `min_results`, `levels`,
`fallback`, `fill`, `filters` and `budget_ms`. No key is for the collection only. The limits a step is held to
(§7.1.3) are the engine's, not a key. The JSON is read as strictly as a collection definition (§6.2.1). An unknown
or repeated key, `null` for a key, any other shape, and more than 64 KiB of text (of a `relax` read on its own; inside a request the request's bound applies, §7.1.4) are errors. The settings merge one
key at a time: the query's value, else the collection's, else §6.2.3's default. A collection definition that leaves
a key out has the default. `levels` is one key, so a list replaces the collection's list whole. Each value the query
gives is held to §6.2.3's rule, also when the query or the collection disables the cascade: `min_results` in
`1–10 000`, `budget_ms` in `1–60 000`, custom `levels` distinct and in cascade order. A value that breaks its rule
is an error that names the key. When the cascade is enabled, `filters: "last_resort"` plans L6 `filters` (below).

`enabled: false` (`relax: false`), from the query or from the collection when the query does not turn it on, runs L0
alone. So does a plan whose `levels` is `[]` with `fallback: "none"` and `filters: "never"`. The response then states `level: "exact"`, no
`applied`, no `fallback` and `truncated: false`. Its page holds L0's hits, and may be empty. A search without a
cascade (the engine's plain `search`, which plans its query alone) is `relax: false`. A request that wants
relaxation runs the relaxed search with the merged settings.

A cursor records the *relaxation settings* of the search that made it: the levels its plan runs (L5 included),
`min_results`, `fill` and `filters`. A plan of L0 alone records none, and neither does a plain search, so their
cursors page each other. `budget_ms` is not recorded. The budget only truncates a page, and the cursor's last step
already lets the next page try again (below). A page whose settings differ from its cursor's is an error. It would
build other steps or stop elsewhere, so it would not be a slice of the cursor's ranking. The check runs with the
cursor's origin and proximity checks (§7.4). A cursor from a step after L0 given to a search of L0 alone is the step
error (below), checked first.

`fill` (ROADMAP 8.3.2) is a key of `relax` like any other, and part of the settings a cursor records. With it, each
page builds steps until it has `offset + limit` hits from the top (from its cursor's step, after a cursor) or the
steps run out, and L5 fills what the earlier steps leave. L6 never fills (below): it is built only to reach
`min_results`, also with `fill`. Every page builds only the steps it needs. A deeper page
may build, search and state more steps than the first one (`level`, `applied`, the hit step's text and `fallback`).
Its facets do not change: every page counts the steps a page holding every hit builds (§7.5, ROADMAP 8.1.9). The pages of one query, by offset
or by cursor, are still slices of one ranking: that of a page holding every hit, as without `fill`. A budget that
passes while a page fills truncates that page only. The page's cursor records the steps it completed, and the next
page builds the rest again. The request's deadline and cancellation stay errors.

L1 `synonyms` (ROADMAP 8.2.1, ADR-0039). It builds one step, listed as `synonyms`, from the runs of words the query
compiler found to be synonym terms (§6.3.2): L0's query with each run required as `bool { should: [the run, its
alternatives...] }` (the run's clauses alone, or all of them required), so a document matches with the run or any
alternative, and BM25F sums those it holds. L0's other required clauses, its excluded clauses (not expanded: more
alternatives would exclude more) and its filters stay as they are. Its `effective` is L0's: every clause is kept. An
OR group (§7.1.1) ends a run and stays as it is: its operands are not expanded (ROADMAP 10.1.70; 10.1.71 expands them). A
query without such a run, or not compiled from `q`, skips the level: a programmatic query has no text to scan. The step
reads no statistics. Within §7.1.3's limits it keeps fewer alternatives (`synonyms:cut`), or is skipped.

L2 `drop_terms` (ROADMAP 8.2.2, ADR-0038). Its *terms* are the query's required clauses: of a query compiled from `q`, each
clause of §7.1.1 that is not excluded (`-`), whatever its parts (a phrase, a word split in two, a word over several
fields, an OR group is one term); of a programmatic query, the `must` clauses of a root `bool` that has no `should` clauses and a
`minimum_should_match` of 0, none of which holds a filter at any depth (a step that did not require such a clause
would match documents its filter rejects, ROADMAP 8.2.13). Any other query, and one of fewer than 2 terms, skips the
level (ROADMAP 8.2.2.3): no
count is below L0's, and dropping the one term would match every document the excluded clauses and filters leave. The step of count `k` is a `bool` whose
`should` clauses are the terms (a clause of several parts as a `bool` requiring them), with `minimum_should_match` `k`,
and L0's root `must_not` and `filter` clauses, so excluded clauses stay excluded and filters are not relaxed. Its
`applied` is `drop_terms:75%`, `drop_terms:50%` or `drop_terms:1`, for the rung that first gave its count (2 terms:
one step, `drop_terms:75%`, of count 1). The terms are ordered by *importance* (ROADMAP 8.2.2.1), compared
lexicographically with no weight to tune: a term no document holds is less important than any other (ROADMAP
8.2.2.5, ADR-0042: no hit of a step holds it, so `effective` must not name it), then a stopword (§7.1.1) is less
important than any other term, then a lower IDF, then a later position in the query (of two terms as rare, the
earlier is kept: `red running shoes` keeps `red` over `shoes`). A term holds no document when the `df`s its IDF
reads say so: a `term` or every field of a `combined` of `df` 0, a `phrase` with a term of `df` 0, a `bool`
with such a `must` clause or with fewer other `should` clauses than it requires (its `minimum_should_match`,
and at least one with no `must` or `filter` clause), and a `boost` or `constant_score` around such a query. A
term's IDF is about
as BM25F scores it (§7.2), over the search's statistics: a `term`'s, a `combined`'s of its largest `df`, a `phrase`'s
the sum of its terms', a `bool`'s the sum of its `must` clauses' and the largest of its `should` clauses' (of an OR
group, the largest of its operands' that some document holds, when one does: an operand no document holds, a typo,
would otherwise lend the group the largest IDF; a kept group's `effective` is its whole span, operands no document
holds included, since they are not terms of their own), `boost` and
`constant_score` their query's, and 0 for `prefix`, `fuzzy` and `match_all`. Importance does not change which
documents match: it orders the `should` clauses, most important first, and decides the step's `effective`, the text
of its `k` most important terms and every excluded clause, in text order, one space apart. That text names the terms
the step keeps; it is not a query that compiles to the step's (which matches any `k` of them). A programmatic
query's step has no `effective`. Building the steps reads the `df`s each term's IDF needs (one per field of a `combined`,
one per term of a `phrase`); the request's deadline and
cancellation (§7.3) are checked before a level builds, the budget (below) before and after.

L3 `prefix` (ROADMAP 8.2.3, ADR-0040). It builds one step, listed as `prefix`, from L0's query (and before it the tier step
of ROADMAP 8.2.7, below): each *term* it expands
becomes a `prefix` of that term with `max_expansions` 50, which planning expands over the views' terms and keeps by
collection `df` (§7.1). A term is a field's analyzed term of a word: of a query compiled from `q`, one per field of a
word clause's parts (each `combined`, and each field of a word the fields split apart), and so of each word operand
of an OR group (§7.1.1, ROADMAP 10.1.70); of a programmatic query, each
`term` and `combined` field of a root `bool`'s `must` clauses (under `bool` and `boost`), or of a `term` or
`combined` alone. Within a nested `bool`, its last `must` clause holds the last term of the clause that holds it, and
so does each of its `should` clauses (each one field's reading of the same word, as the compiler builds them). Of a
query compiled from `q`, an OR group's `should` clauses are its operands, other words, not readings of one: only its
last operand can hold the last term (the clause model, not the shape, tells a group; a programmatic query's nested
`bool` is read as above). A term is expanded when its field is a `text` field whose analyzer does not stack tokens, and it is
the *last term* and has at least 2 characters, or has at least 3 characters (Unicode scalar values of the analyzed
term: `running` under `en` is `run`, 3; `ñu` is 2, in 3 bytes). The last term is the last part of the last required
clause when that clause is a word (of a word the fields split apart, each field's last token), or an OR group whose
last operand is a word (that operand's last part: `red OR blu` completes `blu`), and the last `must`
clause of a programmatic root `bool`: it is expanded shorter than the others, as the word a user may still be typing,
but not from one character, whose prefix starts a large share of a field's terms, all walked in every view before
the 50 are kept by `df`, to complete a word that says almost nothing (ROADMAP 8.1.20, ADR-0057). A last term of one
character stays exact, so the tier step `prefix:last` (below), which expands it alone, is not built. Excluded clauses, phrases (even of one token)
and `field:` clauses are not expanded, since they ask for their text exactly, also as operands of an OR group. Neither are a field's terms when its
analyzer stacks tokens (`edge_ngram`, §6.3.2): its index already holds each word's prefixes, so the term matches the
documents a prefix would, and the stacked grams would add their scores together. An expanded `combined` becomes a
`bool` of `should` clauses: its exact fields as one `combined`, and per expanded field, in the `combined`'s order, the
`prefix`; a `bool` of a single `should` clause is that clause (a one-field `combined`, as of a word the fields split apart, becomes its `prefix`). A `prefix`
scores with its field's schema `boost` as the field weight (§7.2), as a `term` does, so it is under a `boost` only
when the word's `fields` weight differs from that boost. The boost is their ratio, clamped to
`[f64::from_bits(1), 1000]` (§7.1: `0 < w ≤ 1000`; the low end is the least positive `f64`, because a ratio
that underflows to 0 is not a valid boost). A `fields` weight far above the schema boost therefore
gives the prefix a boost of 1000, not a field weight of 1000. So a document matches the word when an exact field holds the term or an
expanded field holds a term starting with it, and each expanded field scores its own prefix (§7.1's shared `df`).
L0's other required clauses stay as they are, and so do its root's `must_not` (its excluded clauses) and `filter`, and a programmatic root `bool`
with `should` clauses or a `minimum_should_match` is not relaxed (as L2). A query that expands no term skips the
level. Its `effective` is L0's text, as every clause is kept. Building the step reads no statistics (planning reads the `df`s that keep the
expansions, §7.1); held to §7.1.3's limits,
its prefixes are cut (`prefix:cut`) or it is skipped (`prefix:skipped`). Unless L2's one-term rung came first, L3 may
first build a tier step, `prefix:last` (below). Its steps are not nested (each `prefix` keeps its own 50 terms), so each stays
excluded from the later steps (the cascade, below).

L4 `fuzzy` (ROADMAP 8.2.4, ADR-0042). It builds one step, listed as `fuzzy`, from L0's query (and before it the tier step of
ROADMAP 8.2.7, below): each term it rewrites
becomes a `fuzzy` of that term with `max_expansions` 50, which planning expands over the views' terms (each view's
term dictionary intersected with the optimal string alignment automaton) and keeps by collection `df` (§7.1). Its
terms are L3's: a field's analyzed term of a word clause or of a word operand of an OR group, or a `term` or `combined` field of a programmatic query, in
a `text` field whose analyzer does not stack tokens; excluded clauses, phrases, `field:` clauses, filters and a
programmatic root `bool` with `should` clauses or a `minimum_should_match` stay as they are, for L3's reasons. A
term's *length* is its number of Unicode scalar values after analysis, as at L3 (`café` is 4, in 5 bytes), and it
sets the distance (ROADMAP 8.2.4.4): no `fuzzy` below 4, distance 1 from 4 to 7, distance 2 from 8. Unlike L3, the
last term has no rule of its own: a short word stays exact wherever it is. A rewritten `combined` becomes a `bool` of
`should` clauses as at L3 (its exact fields as one `combined`, a `fuzzy` per rewritten field, under the ratio
`boost` of a `fields` weight), and a `fuzzy` scores with the edit-distance weight of §7.1, so an exact term outranks a
correction at the same frequency and length. A query that rewrites no term skips the level. Held to §7.1.3's limits,
its `fuzzy` queries are cut (`fuzzy:cut`) or it is skipped (`fuzzy:skipped`). A term of 8 characters or more first
gets a tier step, `fuzzy:1` (below). Its steps are nested (below, ROADMAP 8.2.12), unlike L3's.
Its `corrected` and `effective` say what L4 changed ("did you mean", ROADMAP 8.2.4.3). A word is *corrected* when it
is a required word clause of one part (one token over the default fields: a `term` or a `combined`), or such a word
operand of an OR group (ROADMAP 10.1.70; of a group with one operand left, that operand: `corrected` names its text
as written, and `effective` replaces its span inside the group's), no field of it
holds its term (collection `df` 0, so no document does), and a field the step rewrites has a term within the word's
distance of collection `df` above 0 (a segment's deleted documents count, §7.2, so until a merge drops them the term may
be one only deleted documents hold). Its correction is the term that field's `fuzzy` keeps first (§7.1: the fewest
edits, then the highest collection `df`, ties by byte order), the first by that order over the word's fields, ties to
the field first in the `combined`: so the step searches it under any cut of §7.1.3, which keeps each query's first
terms (ROADMAP 8.2.12: of a word of 8 characters or more, the closest term, not the most frequent within two edits).
`corrected` lists
each such word in text order, as written (`Zapatilas`), with its correction as the index holds it (`zapatillas`:
analyzed, so lowercased, and a stem under a stemming analyzer). `effective` is L0's text with each corrected word's
clause replaced by its correction (an operand's span, inside its group's: `shoez OR boots` gives `shoes OR boots`), every other clause, excluded ones included, as written. A word some document holds
is widened by its `fuzzy` but not reported: it matched as typed. A word of several tokens (`e-mial`) is matched
fuzzily per token but neither corrected nor rewritten in `effective`, which has no text per token. Finding the
corrections walks each such field's terms as planning does (§7.1), keeping one, under the request's deadline,
cancellation and the budget: a budget that passes during the walk stops the cascade before the level, as before a
step. A query whose words some document holds, or that is not compiled from `q`, has no correction. As for every
level, the response states L4's `corrected` and `effective` only when L4 is the hit step (above): with one word some
document holds and one typo (`red shoez` over `red shoes`), L2's last rung already matches every document L4 can, so
the response states L2's `effective` (`red`) and no correction, though L4 was built (`level` `fuzzy`). The same
holds at L3, whose `effective` is L0's (ROADMAP 8.1.22). A correction that is exactly `OR` (a field whose analyzer keeps case) is written `"OR"` in `effective`, so it
reads as the word, not the operator. The length rule above makes none today (a 2-character term is more edits from a
word of 4 characters or more than its distance allows): the rule holds should that change. `effective` sets each correction in as the index holds it, not quoted: it names the terms
searched and need not compile back to the step's query (a stem, or a term holding `:`).

Typo and exactness tiers (ROADMAP 8.2.7, ADR-0046). Within a level, a hit that needs fewer edits ranks above one that
needs more, and a word matched as typed ranks above one matched by a completion, before BM25F. The tiers are steps of
the cascade, built strictest first, not a key or a part of the score. So every rule of steps holds for them:
exclusion, ranking by step before the request's sort, rank scores, paging, pruning, the budget, facets and `explain`.

- **L4, `fuzzy:1`.** When a term the step rewrites has 8 characters or more (distance 2), L4 first builds the same
  query with every distance capped at 1, listed as `fuzzy:1`, then its step at each term's own distance, `fuzzy`.
  Each `fuzzy` keeps its own 50 terms within its distance, the fewest edits first (§7.1), so each of `fuzzy:1` keeps
  only terms the same word's `fuzzy` keeps, and `fuzzy` matches every document `fuzzy:1` matches: the two are nested
  (ROADMAP 8.2.12). The tier is the most edits any one rewritten word
  needs, not their sum: `fuzzy:1` holds the documents within one edit of every rewritten required word, and of at least one
  rewritten operand of each OR group (§7.1.1). A query whose terms
  are all shorter has the one step. Its corrections are found within the capped distances, so when `fuzzy:1` is the hit
  step, `corrected` and `effective` name the terms within one edit.
- **L3, `prefix:last`.** When L3 expands another term beside the last one, L3 first builds its query with the last
  term alone expanded, listed as `prefix:last`, then its step, `prefix`. Every other word must then be held as typed,
  so a document holding it exactly ranks above one that needs it completed. The tier step is not built when the
  cascade built L2's last rung (one term) before it and did not skip it. That rung took every document holding one of
  the query's terms as typed, so the tier step would match nothing. It is built in the other cases: a plan without
  L2, a query L2 builds no step for (one required clause, also a word the analyzer splits, as `spider-ma` into
  `spider` and `ma`, or one OR group), or a rung skipped for the limits. The decision depends only on the steps built, so every page
  of a query makes the same one. Both steps state L0's text. In an OR group the other operands are optional, so there
  `prefix:last` ranks completions of the last operand above completions of the others (`red OR blu`: a document
  holding `blue` alone above one holding `reddish` alone), while every word outside the group is still held as typed.
- **Not tiered.** L0's stemming is not tiered: a word matched as typed does not rank above one matched by its stem.
  The index holds the stems alone, so the two cannot be told apart (ROADMAP 8.2.10). L1 is not tiered either. Every
  L1 hit lacks the original of some run, since L0 took those documents, and counting runs per hit would need a key
  per hit (ROADMAP 8.2.11). L2's rungs are already tiers, by how many words a hit holds.

The tier steps change only the order across steps, never a score. They lead the rank key before the request's sort
too, so under a field sort each tier step is sorted by the field on its own. A cursor records a tier step's index as
it records any step's. Its relaxation settings do not change: the tier steps follow from the levels. Each step
prunes as its own search does, with the score-led tie-break of ROADMAP 7.4.11, and thresholds are not shared. An
explained hit's `relaxed` node names its step's `applied` (`fuzzy:1`, `prefix:last`, §7.7). A tier step counts
against §7.1.3's limits like any step. Once searched, it is excluded from the later steps. `prefix:last`'s expansions
count there in full, but for its last term's `prefix`, which `prefix` holds itself and counts once (§7.1.3). L4's
steps are nested (ROADMAP 8.2.12): `fuzzy` excludes `fuzzy:1` and counts its expansions once, as its own, and the
steps after L4 exclude `fuzzy` alone when it was not cut. So a query with many long words reaches `fuzzy:cut` or
`fuzzy:skipped` no sooner than without the tier.

L5 `fallback` (ROADMAP 8.2.5, ADR-0044). With `fallback: "static_rank"` (the default) the plan ends with L5, which
builds one step, listed as `fallback`; `"none"` builds no L5. Its query is L0's root `must_not` and `filter` around
`match_all`: a root `bool`'s `must_not` and `filter`, none for any other root, and of a query compiled from `q` the
request's filters too, hard and soft, which the compiled query keeps beside its query (§7.1.1, ROADMAP 8.2.13,
8.2.14, ADR-0048), and the required clauses a caller added beside its clauses (§7.1.1, ROADMAP 8.2.15). So no query
a caller puts in place of the compiled one loses the request filter at L5: it is joined to that query's root, and L5
reads it from the compilation. A compiled query's excluded clauses are its root's `must_not`; of a query a caller put
in, L5 keeps the exclusions and filters its own root `bool` holds, also when the join wrapped it (a root with `should`
clauses, one level down, ROADMAP 8.2.13). L5 never selects a document a filter of L0 rejects (ROADMAP 8.2.13,
ADR-0056): when L0 holds a filter in a clause L5 drops (below the root and outside its `must_not`: a programmatic
`boost` or `constant_score` of a filtered `bool`, a filtered `bool` as a `must` or `should` clause of the root or of a
wrapped caller root), `match_all` would not apply it, so L5 builds no step; a filter inside an excluded clause, or in a
required clause a caller added, is kept with it. Excluded clauses at the root stay excluded and filters are not
relaxed (L6 drops soft ones, below), and, as every step, it
excludes the steps searched before it (the cascade, below): its hits are the live documents the filters keep, the
excluded clauses do not match and no earlier step matched. A deleted document is never one (§7.3: no search matches
it). Held to §7.1.3's limits beside the steps it excludes, it is `fallback:cut` or `fallback:skipped` as any step.
Unlike the other steps, L5 has no words to score, so it ranks its hits by its own order, whatever the request's
sort: the static rank (§6.2.3), which is each hit's score, descending, then *recency*, most recent first. Recency is
where the index holds a document: the memtable first, then the segments from the last the manifest lists to the
first, each by docid descending (the reverse of §7.3's location order). It is not write time: nothing stores when a
document was written, and a merged segment is added after the kept segments (§8.5), so once a merge commits its
documents rank as more recent than those of segments flushed after its inputs. An upsert is a new document in the
memtable, so the newest version of a document is the most recent. A durable per-document index order is ROADMAP
8.2.8 (v1.1). Without `ranking.static_rank`, or with its `weight` 0, every score is 0 and recency alone orders the
hits (`fallback: "recency"` in the response, `"static_rank"` otherwise). The order is a function of the snapshot and
memtable view: it is the same on every page, and a value's place by static rank is the same whatever the segments
hold it; only the order of equal static ranks may change once a merge commits. Each hit's sort values are the
request's keys' values for its document (a `score` key is its static rank), as a hit of any step states them; a
cursor from an L5 hit pages by L5's order from the cursor's location, whose static rank the page reads again there.
Each hit's rank score is its step's (below), so L5's hits rank below every earlier step's. An explained L5 hit gives
its static rank, inside the `relaxed` node every explained relaxed hit has (§7.7). L5 reads no term statistics and scores nothing: with a static rank, each segment visits its FOR blocks
(§5.2.1) best first by the static rank of their bound, stops at the first that cannot beat the worst hit kept, and
within a block passes over a candidate whose column key is below the smallest key that could (the memtable, without
bounds, is walked in docid order); by recency alone, it reads each view's
candidates from its last docid back, newest view first, and stops once it has the hits it needs. With facets
(§7.5) every candidate is visited and counted, as for any step. Its `effective` is its excluded clauses (empty when
it has none) and it has no `corrected`; when it is the hit step (above), the response's `fallback` names its order,
so a client can tell the hits are the collection's ranking, not matches of the words. As every step it collects only
the hits still missing, so without `fill` it runs only when the earlier steps found fewer than `min_results`, and
with `fill` it fills the rest of the page below their hits. The request's deadline,
cancellation and the budget apply as in any step: L5 is built only when the cascade reaches it, checked before it
is searched and at its reads (§7.3), and dropped whole when the budget passes during it, then run again past the
budget when the page would otherwise be empty ("Budget", below).

L6 `filters` (ROADMAP 8.2.6, ADR-0047). Only `filters: "last_resort"` (the request's, else the collection's) plans it,
as the plan's last level: after L5, or after the last word level when `fallback` is `"none"`, or right after L0 when
the plan has no other level. It is the explicit opt-in to drop filters, so the default never builds it. It builds one
step, listed as `filters`, whose query is L0's with the *soft* filters dropped from its root `bool` (ROADMAP 8.2.13,
ADR-0056): of a query compiled from `q`, the request's `soft_filter`, which the compiled query keeps beside its query
(§7.1.1, ROADMAP 8.2.14, ADR-0048), and nothing else; of a programmatic query, the filters of its root `bool` its
caller marked soft (`RelaxedQuery::with_soft_filter`), every other one being hard. The request's `filter` is hard and
stays, also when given as soft too. A query a caller put in place of the compiled one holds the request's filters at
its root (they are joined to it, §7.1.1), and the step drops the soft ones alone: a filter the caller's root `bool`
holds itself is part of that query and stays, also when it equals a soft filter (ROADMAP 8.2.13: the caller's own
filters are hard; the join does not add an equal soft one twice, so the two cannot be told apart, and the step drops
neither). When the join wrapped the caller's query (a root with `should` clauses or a `minimum_should_match`), the
caller's root is the one it wrapped, which holds the caller's own filters alone: it stays whole, and the soft filters
are dropped from the wrap. A caller who puts back a clone of the compiled query, which holds the soft filters, so
makes them its own: no filter step. Every other
clause stays as L0 has it: its required clauses (a caller's added ones too, ROADMAP 8.2.15), its `should` clauses and
`minimum_should_match`, its excluded clauses (a user who wrote `-blue` never gets blue, as at L5), its hard filters,
and any filter deeper in the query. The soft filters are dropped together, in no order. A request whose filters enforce
access puts them in `filter`, which no level drops, so it may set `last_resort` for its `soft_filter`. The level is
skipped when there is nothing to drop: a query whose root holds no soft filter (a compiled query with no
`soft_filter`, or whose soft filters the root of a query a caller put in holds itself, even when that root has
filters of its own; a programmatic one with none marked, or whose root is not a `bool`). So does a query that
searches no word. A clause searches a word when it is a `term`, `combined`, `phrase`, `prefix` or `fuzzy`, or a
`bool`, `boost` or `constant_score` that holds such a clause in `must` or `should` (a term only in `must_not` does
not). `match_all`, an empty `bool` and a `bool` of exclusions alone search none, and neither does a wrapper of one
of those at any depth: a root whose `must` and `should` are only those (an empty `q`, stopwords only, excluded
clauses alone, a filter-only `bool`, `should: [match_all]`, `boost` or `constant_score` of `match_all`, a nested
empty `bool`) builds no step. Without its filters it would match every live
document the exclusions leave, at score 0: the collection's documents, not matches of any word. A root of `should`
clauses alone keeps them, and without the filters one of them is required (§7.1: a `bool` with neither `must` nor
`filter` clauses requires one `should` clause), where L0 under its filters only scored them. Its
`effective` is L0's text (no word changes, and filters are not part of `q`) and it has no `corrected`. Its hits rank
by the request's sort, as any step that scores words, and an explained one is L0's tree around its words (§7.7).

L6 is built only while the steps before it found fewer than `min_results` hits from the top, `fill` or not: a
filtered page is never padded with documents its filters reject because the page has room. Once built, it collects
the hits still missing, as every step does, so it fills the page as far as its matches go. Since every earlier step
keeps L0's root filters, and an uncut L5 step (when the plan has L5) returns every document those filters keep and the excluded
clauses do not match, L6 with L5 present is reached only when fewer than `min_results` documents pass the
filters and the excluded clauses at all. Without L5 (`fallback: "none"`), that same `min_results` threshold is the hits of the preceding word levels, and L6's hits are ranked by the request's sort. Its hits are then the documents L0's words match that the filters reject and no earlier step matched.
The decision counts hits from the top, so every page of a query makes the same one: a cursor's page builds L6 only
when the cursor's page did (its last step), and a deeper page with `fill` does not build it when the first page did
not. A budget that stops a page before L6 therefore holds for the query's later cursor pages, `fill` or not: unlike
the word levels and L5, L6 is not built again to fill them. The budget, the request's deadline and cancellation, and §7.1.3's limits apply as at any step (`filters:cut` or
`filters:skipped`; a compiled query's step has no expansions to cut, a programmatic one's `prefix` and `fuzzy` may). Facets count its matches when it is built (§7.5). The response's `level` is
`filters` once it is built, and `filters_dropped` is `true` when it is the hit step, so a client can tell that some
hits do not pass the request's filters; each such hit's `level` is `filters`. With it the hit step, `fallback` is
absent: L5 is not the hit step. Its place is after every step a plan without it builds, so it changes no earlier
step's index, `applied` entry or ranking, and a cursor records it through the settings it already records (`filters`).

The cascade (ROADMAP 8.1.2, ADR-0037): each step after the first searches its query with every earlier step's query
excluded (`must_not`), so a document is a hit of the first step that matches it, once, at that step's score. A
level whose steps are *nested*, each matching every document the level's earlier steps match, with the same
`must_not` and `filter` (L2's ladder: `minimum_should_match` lowered over the same terms; L4's tier steps, ROADMAP 8.2.12), needs only its latest
step searched excluded, which excludes the earlier ones with it (ROADMAP 8.2.2.4). A step then excludes the steps
searched in earlier levels, L0 included, and of its own level the latest one searched. A step cut to fit the limits
(§7.1.3) matches less than it was built to, so it does not stand for the level's earlier steps, which stay excluded
beside it. The next step not cut stands for them all again, as a cut step matches only documents its uncut query
matches. L1's and L3's steps are not nested, and every one stays excluded. L5's step, when searched uncut, matches every document any earlier step
matches (`match_all` under L0's root `must_not` and `filter`, which every earlier step keeps), so a step after it
(L6) excludes that uncut step alone (ADR-0047). A cut L5 step (`fallback:cut`) matches less than it was built to, so it does not stand for the earlier steps, which stay excluded beside it (§7.1.3). The hits are those of excluding every earlier step;
a long query keeps more of its L2 steps within `max_terms`, and planning re-plans fewer excluded steps. Hits
count from the top: the cascade needs `max(offset + limit, min_results)` of them, each step collects (pruned, §7.3)
the ones still missing, and the cascade stops once the hits found reach `min_results` (with `fill`, also
`offset + limit`) or the steps run out. Without `fill`, whether a query relaxes therefore does not depend on the
page; with `fill`, a deeper page may relax further. A query whose L0 has `min_results` hits (with `fill`, also
`offset + limit`) runs one search of its query, as without relaxation, collecting `min_results` hits when that is
more than `offset + limit`. The page is the steps' hits in step order, each step's by the request's sort, from
`offset`. Facets count the matches of every step a page holding every hit builds (§7.5, ROADMAP 8.1.9).

Ranking across levels (ROADMAP 8.1.3, ADR-0037): hits compare by their step first (ascending), then by the request's
sort and location (§7.4), so every hit of a stricter step ranks above every hit of a looser one, at any score. This
is the "score offset per level": no offset added to an `f64` score can give it for every score. Scores range over
every finite value `≥ 0` (a `constant_score` may be any finite one, and `boost`s and sums over large ones saturate
at `f64::MAX`, §7.2, ROADMAP 8.1.12), and a strictly increasing map of that range
into a part of it below another copy of it would need twice as many floating-point values as the range holds. An
added offset large enough to separate two levels also rounds away the low bits of their scores, which ties or
reorders hits within a level. So each hit keeps its step's own score, and also reports its level, its step and a
*rank score* for clients that order by one number: `2^−(step+1) · (1 + g(score))`, where `g(s) = 1 − 1/(1 + s)` is
evaluated in that order, rounded at each operation. Every operation is monotonic and the power of two is exact, so
step `i`'s rank scores lie in `[2^−(i+1), 2^−i]` and never decrease with the score within it, and no hit of a step
has one below any hit of a later step (`f64::MAX` gives the step's top). The rank score therefore does not increase down
a page whose request sorts by score descending (step ascending, then score descending). It ties there where the
scores round alike, and where two steps' bands meet: a step's lowest (scores up to about `2^−53`) equals the next
step's highest (scores from about `2^52.4`), so only the hit's step tells such hits apart. From step 1022 on it is
0. Within a step, pruning
(§7.3) and column-sort skipping (§7.4) are those of the step's own search, with its earlier steps excluded.
Thresholds are not shared across steps: a looser hit ranks below a stricter one whatever it scores.

Paging (ROADMAP 8.1.3): `offset` counts the hits from the top across steps. A hit's cursor also records its step,
the cascade's last step on its page, and its hit step (ROADMAP 8.1.22). A search after it builds the steps through that
last one (the same queries: the same snapshot and query build them alike), skips the steps before the cursor's
(still excluded, and still searched when the request counts facets and no page of the query kept its counts, §7.5, ROADMAP 8.1.11), and searches the cursor's step after the
cursor and the later steps from their top while the page has room. So, without `fill`, every page reports the same
`level` and `applied`, and, through the hit step its cursor carries, the same `effective` and `corrected`, though the
page may not search that step again. With `fill` it builds past the last step while the page has room. The pages of
one query on one snapshot, by `offset` or by cursor, are therefore slices of one ranking, as without relaxation
(§7.4). A cursor without a step (from a search that did not relax) is step 0 of a cascade that stopped at L0, its hit
step 0. A cursor whose step is after its last, or whose hit step is before its step or after its last, is an error,
and so is a cursor from a step after L0 given to a plain search or to one with
`relax: false`: every hit it returns ranks before the cursor. A cursor from a search with another `relax` is an
error (its settings, above). A cursor from a step the plan no longer builds under the same settings (other limits,
§7.1.3, which the cursor does not record) pages nothing.

Budget (ROADMAP 8.1.4): `budget_ms` runs on the clock the search is given (injected: its budget clock, else its
deadline's, else the system's; the embedded API gives the database's, which its `timeout_ms` reads too, §7.1.4) from
the moment L0 finishes, so L0 is never cut by it. The request's own deadline (its `timeout_ms` included) and
cancellation (§7.3) still apply to every step, L0 included, and are errors. The budget is checked before each level
builds its steps, before each step, and inside each step's planning and search, at the reads of §7.3. Once it has
passed, the cascade stops. A step in progress is dropped whole: it has not seen all its matches, so the hits it holds
need not be its best, and a page of them would rank hits the full step ranks lower or does not return. The response
holds the hits of the steps completed, ranked and paged as above, with `truncated: true`. Its `level` and `applied`
describe those steps, its hit step is the last of them that found a hit, and a hit's cursor records the last of them as the cascade's last step (on a cursor page, that
or the cursor's own last step, whichever is later, so the next page tries again). On a page with facets whose counts
no page of the query kept (§7.5, ROADMAP 8.1.11), the steps a page searches only to count them spend the budget too.
On a cursor page, those before the cursor's step are steps of the page (it builds them again), so such a page may be
truncated before any hit. With `fill`, those past the page's own come after its hits: the budget passing in one of
them leaves the page whole and not truncated, and its facets partial (§7.5). Once a page from the top counted every
one of them, later pages read the counts and search only their own steps. A cascade whose page's steps end before the
budget passes is not truncated.
When the budget passed in a step of the page and the page would otherwise be empty (the steps
completed found no more hits than its `offset`, and the cascade still wants hits), a plan with L5 still runs L5
`fallback` past the budget (ROADMAP 8.1.33, ADR-0066), as its own step after the steps completed, bounded by the
request's deadline and cancellation (errors, as at any step) and not by the budget, so the page is not empty (pillar
3). The steps the budget skipped stay skipped (L6 too), the page stays `truncated: true`, and `level`, `applied` and
`fallback` state L5 as for any page whose hit step it is. Without L5 (`fallback: "none"`), or when L5 was already
built (searched, or skipped for the limits), the empty truncated page is the answer; a budget that passed inside L5
dropped it whole, so it runs again, whole. On a cursor's page (ROADMAP 8.1.34) L5 never takes the cursor's step from another level:
a cursor records whether its step is L5's (§7.4), and the page after an L5 hit builds the steps before the cursor's,
then L5 at the cursor's step whatever level the cascade would build there, searched after the cursor and past the
budget, so it continues the cursor's ranking exactly, the page L5 filled past the budget included. After a cursor of
another level's step, L5 runs past the budget only once the cursor's step was rebuilt and searched (then from its top);
when the budget passes before that, the page is the empty truncated page, as L5 would otherwise read that level's
cursor in its own order.

Metrics (ROADMAP 8.3.3). Each collection counts its relaxed searches since the database was opened, in counters its
snapshots share (atomic, so a search on any thread counts without a lock; nothing is stored, a reopened database
counts from 0). A *query* is a relaxed search that returned a response and was given no cursor: a cursor's page
continues a query counted on its first page and counts nowhere, while a page by `offset` runs the cascade from the
top and counts as a query.
A request whose settings run L0 alone runs the plain search (§7.1.4) and counts as a query too (ROADMAP 10.1.21,
ADR-0065), by the same rules at level `exact`: never `relaxed`, in `empty` when L0 found no hit from the top (a page by
`offset` or of `limit` 0 included: it searches for one hit at least), else at level `exact`; a cursor's page counts
nowhere. It is still the plain search, so its proximity bonus and its explanations (no `relaxed` node, §7.7) do not
change. The engine's own plain search, run without a request, counts nowhere.
Per query: `queries` counts it; `relaxed` counts
it when the response's `level` is not `exact` (a step after L0 was built and not skipped); `empty` counts it when no
step of its cascade found a hit, L0 included (the zero-result queries, after whatever relaxation ran, `relax: false`
included); otherwise the level of its hit step (above) counts it, once. So the per-level counts are the level
histogram, and add up to `queries − empty` when no search is in flight: each count is its own counter, added to and
read one at a time, so counts read during a search may hold some of its counts and not the others (in any order), and
an exporter that subtracts them uses saturating subtraction. `relaxed / queries` is the share relaxed and
`empty / queries` the share still empty. A cascade the budget truncated counts the same way, by the steps it ran. The
engine reads them as a `RelaxationStats` per collection (`CollectionSnapshot::relaxation_stats`) and for the database
(`Database::relaxation_stats`: the collections' sum, with what each dropped collection counted until its drop, so no
count goes down; a search made after a drop on a snapshot taken before it counts in that snapshot's collection
only). Each relaxed search (its `level` not `exact`, cursor pages included) also emits one `tracing` event at debug
level, `relaxed search`, with its collection, `level`, `applied`, the page's hit count (`hits`) and `truncated`.

### 7.7 Highlighting / explain
`explain: true` returns, with each hit of the page, how its score adds up: a tree like the query's with only the
clauses that match the document. A word (a `term`, a `combined`, or a term a `prefix` or `fuzzy` kept) gives its
score, `idf`, `k1` and `tf~` (§7.2), and for each field holding it, in query order: the field, its analyzed term,
the frequency, the norm byte and the length it stands for (none for a `keyword` field), the factor
`w_f / (1 − b_f + b_f · len_f(d)/avglen_f)` and the contribution `tf · factor`; the contributions summed in that
order are `tf~`. A `phrase` gives its terms, phrase frequency, norm byte, length, factor, `tf~`, `k1` and summed `idf`.
A `bool` lists every `must` clause and the `should` clauses that match, in query order (filters and `must_not` score
nothing and are not listed); a `bool` with proximity pairs (§7.2) also lists, between them, its bonus and per pair the
first word's index, `λ · min(idf)`, the field the closeness came from, `d`, `π` and their product (0 when no field
holds both within the window); a `boost` reports its factor (for a fuzzy term, the edit-distance weight from §7.1); a
`constant_score` its score; `match_all` scores 0. An L5 `fallback` hit (§7.6) is explained as `static_rank`: its score,
the static rank of §6.2.3 (0 without `ranking.static_rank`, or with its `weight` 0), and the field's value it came from
(none when the document lacks it). A static rank of `weight` 0 is none here too (ROADMAP 10.1.65): L5 then ranks by
recency and reads no value (§7.6), so the node states none, also for a document that has one, as a query's hit then has
no `with_static_rank` node to state it in (below). A hit of a query in a collection with a static rank
(§7.2, ROADMAP 10.1.45) is explained as `with_static_rank` around its query's tree: its score, the tree, and the
contribution as L5 states it (`static_rank`: its score and the value), the tree's score plus the contribution; in a
relaxed hit's `relaxed` node (below) the step's tree is this node, except at L5, whose tree is `static_rank` alone.
Without a static rank, or with `weight` 0, there is no such node. Each node gives its score, and the root's is the
hit's, bit for
bit: it reads the same postings and norms, and sums in the same order. The page's hits are explained one view at a
time, in one pass: the view's tree is built once (each leaf an unpruned matcher, each `bool`'s filters the documents
the search's matcher selected in that view, ROADMAP 7.7.3; selected the first time they are needed when that matcher
did not read them) and advanced over its hits in docid order, so a page costs about one unpruned search of each view
holding its hits. It is done for the page's hits only, and a deadline or a cancellation is read before
each view and while its readers walk (§7.3).

A hit of a relaxed search (§7.6, ROADMAP 8.3.4) is explained inside a root `relaxed` node. The node holds the hit's
`level`, its `step` (0 for L0), that step's entry of the response's `applied`, and the step's own tree. The entry
includes `:cut` when the step was cut, and is absent at L0, which applies nothing. The node's score is the tree's,
bit for bit. Every level has one: L0's around its query's tree, L1 to L4 around their step's query, and L5 around its
`static_rank`; L6 `filters` around its query's tree (`applied` `"filters"`). Nodes under the root never have one. A plain search's hits have none either, while a relaxed search
with `relax: false` wraps its L0 hits as step 0: the two rank alike (§7.6), but their explanations differ by this
node. The JSON below is illustrative. The node is one object key, and the JSON of the tree inside it is §7.5.2's
(ROADMAP 10.1.13):
```jsonc
"explanation": { "relaxed": { "level": "fuzzy", "step": 4, "applied": "fuzzy", "score": 1.25,
                              "explanation": { /* the step's tree, as above */ } } }
```
At L0 `applied` is left out. Each hit also states its `level` and `step` outside the explanation (§7.6), whether
explained or not. The node lets a client that reads only the explanation see what the score belongs to. Highlights
are post-v1.

---

## 8. Write path and lifecycle

### 8.1 Operations
`put(doc)` (upsert by id), `delete(id)`, `put_batch`, `commit()`/auto-commit policy, `get(id)`.

**Open** (ROADMAP 10.1.9). `Db::open(path)` is the same rule in every language (§13.1). It opens the
database at a filesystem path. When the container does not exist, the open creates it, after creating any
missing parent directories. An existing container is opened and is never replaced. A read-write
open's recovery may still truncate or quarantine an uncommitted tail (§4.5.1). A read-only open does not.
`OpenOptions` (§14):

- `create_if_missing` defaults to true. `false` fails when the container is absent and creates nothing,
  parents included.
- `read_only` opens an existing container read-only (§4.5.1, §8.6): no lock, no write, and no create of
  the container or of a parent. A read-only open of a missing path fails.
- `create_if_missing(true)` together with `read_only` is not an error: read-only wins. The open does not
  create the container or any parent, and a missing path fails. The same combination is Go
  `WithCreate(true)` with `WithReadOnly()`, TypeScript `{ create: true, readOnly: true }`, and C
  `PERSIA_OPEN_READ_ONLY` with creation left at its default (there is no create flag). `WithReadOnly()`
  alone, `{ readOnly: true }` alone, and `PERSIA_OPEN_READ_ONLY` alone are that combination, because
  creation defaults on. `PERSIA_OPEN_MUST_EXIST` beside `PERSIA_OPEN_READ_ONLY` is the same open.

A parent that exists and is not a directory is an error (an invalid argument: the path cannot name a file), for
every mode, and nothing is created. A path with no file name (it ends in `..`) that names nothing cannot name a
file either: where the open would create the container it is an invalid argument and nothing is created, parents
included (ROADMAP 13.0.22; ADR-0063, amended), and an open that does not create fails as for any missing path.
Creating the directories is the facade's step (`persia::Db`, ROADMAP 10.1.9):
it creates the missing parents, then the container. The container create of §4.5.1 still writes a temporary file
in a directory that already exists, and still refuses to replace a name that is taken.
`persia_engine::db::Database` keeps its separate `create` and `open`, and that `create` fails when the parent
directory is missing.

**Racing opens.** The facade looks for the file, then opens or creates it, so the file can appear or vanish in
between. A create that finds the name taken (another open created it first) starts over and opens the file; an
open that finds the file gone starts over and decides again. On Windows a create takes the writer lock beside the
path (§4.5.1) before it writes the file, so a create that finds that lock taken and no file meets another writer
(a create in progress, or one that removed what it created): it fails at once as a second writer, as it would
once the file is there (ROADMAP 10.2.9).
So when several read-write opens of one missing path race, one of them creates the database and holds it, and
each of the others either opens it once the holder closed or fails at once as a second writer (§8.4): none is
told the file exists, is missing or is damaged, and the file is never replaced. A reader racing the create finds
no file, or the database (empty until its first commit). After 8 starts the open fails as transient. A blob pack
left at `<name>.persia.blobs` with no container beside it refuses the create (a conflict: the new database could
not use it), and nothing is created.

**What a path is.** The argument of `Db::open` is a filesystem path, or a URL (§10.2). It is a URL only when it
starts with `scheme://`, so `C:\data\app.persia` is a path, and a path is never percent-decoded. An empty
argument is an invalid argument.

### 8.2 Flow
1. Op appended to the **WAL** (batched, group commit). Durability level per call: `Buffered | Async | Fsync`, default `Fsync`
   (§8.2.1); a commit syncs whatever is still buffered.
2. Op applied to the **memtable** (visible to searches).
3. When memtable exceeds size/age threshold (default 64 MiB / 10 s idle), it is **flushed** into a new segment (frame/object). The size counts the column copies its views share (§10.6), so reads can bring a flush earlier; where a flush falls never changes what a snapshot shows.
   Writes that never pause for 10 s and stay under the size are flushed by the auto-commit interval (§14
   `commit_interval`, ROADMAP 6.3.4), which bounds the WAL that recovery replays.
4. A **commit** publishes a new manifest (local: SPEC §4.5; remote: SPEC §10.4).
5. WAL chunks fully covered by committed segments are dropped (`wal_start` advances).

Locally (ROADMAP 6.3, ADR-0029) a flush and its commit are one step, and it flushes every memtable that holds
operations, each into one segment of its live documents in docid order (none if every document was replaced or
deleted), with the tombstone sidecars that delete the older segments' copies of the ids it touched (§8.3), whatever triggered it: `commit()`; a memtable at its size threshold, before the next write to it; or
`tick()`, which the embedding calls periodically (commits stay on the caller's thread; merge workers only
merge, ADR-0032) and which commits when any memtable is idle or reached `commit_interval` since its first unflushed
write. Callers of the public `Db` never call `tick()` or `merge_step()` (ROADMAP 10.2.6): the facade's maintenance
thread (one per read-write `Db`, a round every second while there is work, ADR-0064) calls them, so a commit and a
merge both run off the application's thread, and `close` joins it (the engine's merge workers are joined when the
database drops). On the engine, a commit still runs on the thread that calls `tick` or `merge_step`, and merge
workers only merge. Operations replayed at an open count as
written at the open (their age is not logged), so a replayed backlog waits up to one more interval. Flushing all of them makes the
commit's `wal_start` the end of the log, so a crash never replays a record that is already in a segment. A commit builds every segment before it writes anything, so a failure there changes nothing; a failed
write, sync or commit after that poisons the database until it is reopened (§4.5). Creating a collection is a commit
of its own, so its records follow it in the log.

#### 8.2.1 WAL chunks (ADR-0028)
The WAL is one ordered log of operations for the whole database (single writer, §8.4), stored as **chunks**: locally
each chunk is the payload of one `WalChunk` frame (§4.4), remotely one object, after a header (`wal/<n:020>.wal`, §10.4).
Operations are in log order: chunk order, then record order within a chunk.
```
0   4  magic          bytes "PWAL" (0x50 0x57 0x41 0x4C)
4   4  version        u32 = 1
8   4  record_count   u32  (≥ 1)
12  ..  records, record_count times:
          4  body_len    u32  (≥ 3)
          ..  body:
                1  op          1 = put, 2 = delete
                1  name_len    u8, then name_len bytes: the collection name (§6.2.1 rule)
                ..  payload    the rest of the body:
                                 put    the document's encoding with every field (§6.4.2, `FieldSet::All`)
                                 delete the document id, 1..=512 bytes of UTF-8 (§6.4.1)
          4  crc32c      u32  over body_len and body
```
A chunk is at most 64 MiB (the bomb limit its readers pass, §4.4), holds no bytes after its last record, and a put
payload is at most the document limit (16 MiB, §6.4.2). Reading: magic, `version` (0 is corruption; above 1 is
unsupported), then each record's CRC before its body. Anything else that does not hold is corruption: an unknown
`op` (a new op is a new `version`), a name that breaks the rule, an id out of range. A put's document is decoded
during replay, against its collection's schema (below), and a document that does not decode is corruption too.
The per-record CRC is redundant inside a frame, whose own CRC covers it, but not in a remote object.

**Writing** (group commit). The writer encodes records into an in-memory chunk and writes it out (one frame) when
it reaches the target size (default 1 MiB; rotation) or at a sync point; a record that does not fit the 64 MiB limit
next to the buffered ones closes the chunk first. Durability is chosen per call (default `Fsync`). What follows is for a
local file; §10.4 ("The log") says what each level means in an object store:
- `Buffered`: the record stays in the in-memory chunk until the next write-out. A crash loses it.
- `Async`: before the call returns, the in-memory chunk is written to the file, not synced. It survives the process
  dying (the next read-write open syncs what it reads, §4.5.1), not the OS or the machine failing.
- `Fsync`: the file is checked (§4.5.3), and the chunk is written and synced before the call returns. One sync covers every record written since the
  last one, `Buffered` and `Async` ones included, and a batch of records (`put_batch`) takes one sync; chunks may
  still rotate inside it, so a crash may keep a prefix of a batch.
A commit (every one but a compaction's, §4.6) writes and syncs the in-memory chunk before its Manifest (§4.5 step 1),
and only then takes its `wal_start`, so no record written before the commit lands after it. A failed write or sync stops the
writer, like the container it writes to (§4.5): the records it held are lost or not, and only a reopen tells.

**What may be logged.** Replay must be able to apply every record, or every later open fails. A record is
logged only for an operation that replay can apply: its collection is in the committed manifest (a created
collection's commit completes before its first record), and its collection's memtable accepts it (a put's
document validates and indexes: a docid left, no term over the limit a custom analyzer could emit). The write path must guarantee this
before acknowledging (ROADMAP 6.3.9); the WAL itself checks only the record's framing.

The write path does it in three steps (ADR-0029): the memtable *stages* the operation (validates and indexes a put,
interns the id, but publishes nothing: no view sees it), the record is logged, and only then the memtable *publishes*
it. A rejected operation is never logged, and no reader sees an operation that was not logged. A single `put` or
`delete` is logged with its durability before it is published, so it is visible only once durable at that level. A
`put_batch` logs the documents before the last `Buffered` and the last one with the batch's durability (one sync
for all), and a batch of two or more *holds* the memtable while it runs (ROADMAP 6.3.12): a view taken meanwhile
sees the collection as it was before the batch, and the batch becomes visible only once it is durable at its level
(at `Buffered` and `Async`, the level a single `put` reaches before it is visible). A batch whose document is
rejected keeps the ones before it, made durable at the batch's level and then visible. A flush commit inside
a batch (the size threshold) syncs the WAL first and publishes the prefix it flushed, durable. One that is refused
because the file was changed from outside (§4.5.3) ends the batch: the documents before it become visible, and are only as
durable as `Buffered` writes, since the file must not be written; a later commit makes them durable. A sync that
fails poisons the database before any reader saw the part of the batch that is not durable; a reopen decides
what survived. When a batch ends early (a rejected document) and the sync of the ones before it then fails too, the
error is the first failure, with the sync failure added to it, never replacing it; the database is poisoned as
for any failed sync. A memtable a batch left held (a panic unwound it) poisons the database at the next `put`,
`put_batch` or `delete` to it, rather than take writes no reader would see, and at the next commit, tick, schema
change or drop, before it flushes anything, since the held documents may not be durable.

Schema changes are the other way a logged record could stop applying: replay decodes with the committed schema, and a
put of a non-`strict` collection that kept extra fields fails validation once the collection is `strict` (§6.2.4).
So a commit that changes a schema flushes every memtable first, like a drop: its `wal_start` is the end of the log,
and no record encoded under an earlier schema is ever replayed (ROADMAP 6.3.10). The writer then opens the
collection's segments again with the new schema, so a field added since reads as empty in them; snapshots taken
before keep the schema and segments they hold.

**`wal_start`** (§8.2 step 5) is the start of the oldest chunk that holds a record of a collection not yet covered by
a committed flush; with no such chunk, the end of the log. A flush starts from a point in the log (when its memtable
stops taking writes) and covers the records of its collection logged before that point; records logged while the
flush runs keep holding `wal_start` back. The writer counts a flush once its segment is written, before the commit
that publishes it takes its `wal_start`; if that commit fails, the writer stops (§4.5), so nothing builds on it. Chunks from `wal_start` on may therefore hold records already in committed
segments (of another collection's chunk, or of the same chunk); replaying them is harmless (below).

**Schemas and collections.** A put is encoded with its collection's schema when it is written. A schema change is
committed (§8.7.2) before any record that uses it; since an evolved schema decodes the encodings of every earlier
version (§6.4.2), replay decodes every record with the schema of the manifest it starts from. A commit that drops a
collection flushes every memtable first, so its `wal_start` is the end of the log and no record of the dropped
collection, or of an earlier collection of the same name, is ever replayed. Replay treats a record of a collection
the manifest lacks as corruption.

**Replay** (§8.6) reads the chunks from `wal_start` in log order, the committed ones (`wal_start..log_end`) and the
ones recovery found after `log_end`, and applies each record to its collection's memtable: put as an upsert, delete
as a delete (§8.3). The chunks are whole frames that passed validation, so a torn write never reaches replay: an
invalid chunk or record stops it with corruption, at the first invalid byte, and the open fails. Replay is
idempotent: by id, the state after a put or delete depends only on the last operation on that id, so applying a
suffix of the log again, to a fresh memtable or on top of segments that already hold some of it, gives the same
documents. Replay writes to memtables, and a memtable's version of an id, live or deleted, hides every older
segment's version of it (§8.3), so a segment copy of a replayed id is never visible, and the commit after replay
tombstones it (ROADMAP 6.4.3). A writer's replay also flushes, as writes do (§8.6, ROADMAP 6.6.5).

### 8.3 Upserts and deletes
Upsert = insert into the memtable + tombstones, at the next commit, for every live copy of the id in the committed
segments (looked up via `IdMap`, write path below).
Delete = tombstone only. Tombstones are the only mutable-looking state; they live in per-segment **tombstone sidecars**
(versioned, referenced by the manifest), never inside the immutable segment bytes.
Inside the memtable an upsert replaces in place: the new version gets the next memtable docid and the earlier one is
marked dead, so no search sees it and the flush leaves it out. A delete marks the memtable's version dead and is
recorded even for an id the memtable lacks, so it hides the id in older segments until its tombstone is committed.

Tombstone sidecar (ADR-0030; the layout closes SPEC §18.3):
- One sidecar per `(segment_id, version)`; `version` is a `u64`: 1 for a segment's first sidecar, one more per rewrite
  (§8.7.2); in an object store it holds the writer's fence token and only rises (§10.4). It holds the **full** set of the segment's deleted docids, not a delta, so one sidecar is enough to read;
  each version is a superset of the previous one (deletions are never undone), which the writer checks before
  committing it.
```
0   4  magic       bytes "PTMB" (0x50 0x54 0x4D 0x42)
4   4  version     u32 = 1 (the encoding)
8   16 segment_id  u128
24  8  sidecar     u64  (the sidecar's version, ≥ 1)
32  4  doc_count   u32  (the segment's, 1..=2^31)
36  4  deleted     u32  (1..=doc_count)
40  ..  the deleted docids: a roaring bitmap, portable serialization
..  4  crc32c      u32  over every byte before it
```
- Reading: the length (at most 2^28 + 2^20 bytes, which bounds the writer's encoding of any segment: an encoding
  above it is corruption), the magic, the CRC32C trailer, then `version` (0 is corruption;
  above 1 is unsupported), then the rest. Anything else that does not hold is corruption: `sidecar` 0, `doc_count`
  or `deleted` out of range, a bitmap that does not deserialize or does not end at the trailer, a cardinality other
  than `deleted`, a docid `>= doc_count`. The bitmap's container kinds and offsets are free (the writer uses run
  containers where they are smaller); nothing hashes a sidecar. Opening a database checks `segment_id`, `sidecar`,
  `doc_count` and `deleted` against the segment's manifest entry, as corruption.
- Stored locally as a `TombstoneSidecar` frame (SPEC §4.4), remotely as `tombstones/<collection>/<segment_id>.<ver>.tomb` (SPEC §10.4).
- The manifest maps each live segment to its current sidecar version (absent = no deletions). Superseded sidecars become
  garbage once no snapshot references them (same lifetime rule as segments, SPEC §8.5).

**Write path** (ROADMAP 6.4.3). A flush commit (§8.2) tombstones, for each memtable it flushes, every live copy in
the collection's committed segments of every id the memtable has an operation for (put or delete, replayed or not):
an upsert's older version and a deleted document alike. Each segment that loses documents gets its next sidecar
version, appended after the new segments and before the WAL's commit point and the manifest (§4.5 step 1), and an
updated entry in the commit's diff. A segment that would lose its last live document gets no sidecar: the diff removes it, at
the sidecar version it has (0 for none), and it is obsolete from that commit on, like a merged-away segment (§8.5,
ROADMAP 6.4.6). So a commit leaves at most one live copy of each id, and every snapshot shows
each id at most once: the memtable's version or delete before the commit, the new segment and the sidecars after.

**Lookup** (ROADMAP 6.4.1, 6.5.13): the memtable's version or delete of an id hides every segment's; otherwise the
lookup returns the live copy, searching the segments whose `IdMap` holds the id (§5.3.6) newest first and passing
deleted copies; none if every copy is deleted. A commit leaves at most one live copy (above), so the order only
decides which deleted copies are passed. The newest segment holding an id is not always the one with its live copy:
a merge that caught up with an upsert keeps the old copy, deleted, in the merged segment, which goes after the
segment of the new copy (§8.5). (Until 6.5.13 the newest copy decided, live or not, and older copies were never
consulted; that hid the new copy after such a merge.) A file with two live copies of an id breaks §8.3 and fails
`verify`.

### 8.4 Concurrency
- **Single writer** per database/shard (file lock locally; lease remotely, SPEC §11.3). Opening a second writer fails fast.
- Readers in other processes open the database read-only (§8.6): no lock, a fixed snapshot of what the open found.
- Any number of readers; readers see a consistent manifest snapshot (MVCC by manifest `seq`).
- The memtable has one writer too. A reader's memtable view holds exactly the operations applied before it was
  taken (docids and operations are numbered, and a replaced or deleted document records the operation that ended it),
  and a later write never changes what the view returns. Readers take the memtable's lock only while copying data
  out, never for a whole search.
- **Snapshots** (§4.5 step 4, ROADMAP 6.3.3): once a commit's slot is durable, the writer swaps in a new snapshot
  atomically: the manifest, each collection's open segments and a read handle on its memtable. Readers load the
  current one without locks and keep it as long as they like; it shows the committed segments plus the memtable's
  writes as of each view taken from it. A memtable a commit flushes stays in the older snapshots and takes no more
  writes, so every snapshot shows a flushed document exactly once: in the memtable before, in the segment after.
- **The committed seq** (ROADMAP 13.0.4, ADR-0063 amended). `Db::committed_seq` is the `seq` (§8.7) of the commit
  the `Db`'s published snapshot shows: on a read-write `Db` the writer's newest commit, shown once its slot is
  durable (§4.5 step 4); on a read-only one the commit its open or last `refresh` found (§8.6). Every commit raises
  it: a flush, a created, changed or dropped collection, a merge (§8.5), a container compaction (§4.6). A write not
  yet committed does not, though reads see it, and a commit with nothing to flush leaves it unchanged. It never goes
  down on one `Db`: a refresh that finds an older commit is refused (§8.6). It is 0 only before the first commit,
  which a create makes at once with an empty manifest, so only a `Db` that opened a container whose create had not
  committed yet shows 0: a reader that raced the create (§8.1), or a writer that reopened a container a crash cut
  before its first commit, until that writer's first commit. Reading it takes no writer mutex and does no I/O. It
  is the `manifest_seq` of §12.2.
- **Whether the writer stopped** (ROADMAP 13.0.46, ADR-0063 amended). `Db::is_poisoned` is true once a write, sync or
  commit of the database or of its blob pack failed in a way that stops that file's writes until the database is
  opened again (§4.5, §8.2, §9.3), or a write panicked. It is set before the call that failed returns, or the
  background commit or merge that did, so a program that writes nothing more still learns of it. It never turns
  back: closing the database and opening it again is what helps. A write refused because the file was changed from
  outside does not set it (§4.5.3). It is false on a read-only `Db`, which writes
  nothing. Reading it takes no lock and does no I/O, so it answers beside a commit that runs.
- **Read-your-writes** (the embedded API, ROADMAP 10.2.2). On a read-write `Db`, a read that starts after a write
  returned sees it, from any handle and any thread, whatever the write's durability, before and after the commit that
  flushes it: `get` loads the latest snapshot, and the write was applied to the memtable that snapshot reads before
  the write returned. A `put_batch` that returns `Ok` is seen whole from then on, and none of it before, except
  a prefix that a flush commit inside it publishes once it is durable (§8.2.1); one that fails shows the documents before the
  rejected one, as its error says, and one refused for a file changed from outside those before the refused flush, not yet
  durable (§4.5.3). A read-only `Db` sees a write
  after a `refresh` that starts once the write is in the file (`Async` or `Fsync`, or a later sync or commit).

### 8.5 Compaction (merge policy)
Tiered: group segments by size tier (factor 10), merge when ≥ 8 in a tier or when deleted ratio > 20%.
The policy is a pure function (ADR-0031, ROADMAP 6.5.1): a collection's live segments as the manifest lists them,
and the ones a running merge already holds, in; disjoint merge plans out. Each plan lists its input segments in
manifest order, with the sidecar version it read (§8.7.2). For a segment, `live = doc_count - deleted` and its
**live size** is `size × live / doc_count` (rounded down; the manifest has no other size). Segments a running merge
holds are left out. Then, in this order:
1. **Drop**: every segment with `live = 0` goes in one plan that writes no segment (it only removes them). A
   flush commit already removes the segments it leaves without a live document (§8.3); this plan covers the ones
   earlier builds kept listed.
2. **Tier merges**: a segment's tier is 0 when its live size is below `tier_floor × tier_factor`, and otherwise the
   largest `t` with `live size ≥ tier_floor × tier_factor^t`. Segments whose live size is at least
   `max_merged_bytes` take no part. Within each tier, from tier 0 up: while at least `segments_per_merge` segments
   are left, the `segments_per_merge` smallest (by live size, then manifest order) form one plan, if their live
   sizes add up to at most `max_merged_bytes` and their live documents to at most `max_merged_docs`; otherwise the
   tier plans no more merges.
3. **Deletion rewrites**: every segment left with `deleted × 100 > doc_count × deleted_percent` is rewritten alone,
   whatever its size.

Plans come in that order, tier merges by tier then by size, rewrites in manifest order. Defaults (SPEC §14):
`tier_floor` 2 MiB, `tier_factor` 10, `segments_per_merge` 8, `deleted_percent` 20, `max_merged_bytes` 5 GiB,
`max_merged_docs` 2^31; a `tier_factor` or `segments_per_merge` below 2, or a `tier_floor` of 0, counts as 2 or 1,
and a `max_merged_docs` above 2^31 as 2^31.
Live sizes are estimates, so a merged segment may come out somewhat above `max_merged_bytes`.
A merged segment lists its inputs' documents in plan order (§5.5) and is added after the kept segments (§8.7.2).
Order does not matter for lookups: a commit leaves at most one live copy of each id (§8.3), and a lookup by id
returns that copy wherever it is, passing deleted ones. The newest segment holding an id may hold it deleted: a
merge that caught up with an upsert (below) keeps the old copy, deleted, in the merged segment, which goes after
the segment of the new copy (ROADMAP 6.5.13).
Merges are crash-safe (new segment + new manifest commit) and never block reads. With `merge_threads` 1 or more (§14)
they run on background threads: the writer only plans them and commits their results (Scheduling, below), so
writes do not wait for the merge itself.
With `merge_threads` 0 a merge runs on the writer's thread, and writes wait for it.
**Scheduling** (ADR-0032, ROADMAP 6.5.3). The writer plans, a pool of `merge_threads` worker threads (§14, default 1)
merges, and the writer commits. Each plan becomes a job holding its inputs as the writer's open segments and their
deletions at the plan's sidecar versions; a worker merges them (§5.5), writes the merged segment, opens it and runs
`Segment::verify` on it, all in memory. At most one job per thread is in flight, finished ones included, so merged
bytes waiting for their commit are bounded too (backpressure); plans that find no room are made again later. With
`merge_threads` 0 a merge runs on the writer's thread, one per step. The embedding drives the writer, from its background threads rather than from application code (ROADMAP
10.2.6): a merge step
commits the jobs that finished, then plans and submits; finishing waits for every merge until the policy plans none;
cancelling stops every job in flight at its next field or stage and commits nothing; closing the database cancels
and joins its workers. Tests may hold finished jobs (a hidden `hold_merges` hook, ROADMAP 6.5.14): a step then
commits none, and each waits for an explicit release, a finish, a cancel or the close, so which writes a merge in flight spans
depends on the calls alone, not on a worker's speed. A **merge commit** appends the merged segment's frame and a manifest whose diff removes the
inputs and adds the merged segment (none for a drop plan), following the commit protocol (§4.5); `wal_start` stays
where the WAL puts it. Commits may delete from the inputs while a merge runs (ROADMAP 6.5.9): the merge then
**catches up**. The merge kept, with its result, the merged docid of each input document it copied; the documents
deleted from each input since the plan's sidecar version (the current deletions less the ones the plan read, which
they include, §8.3) are mapped through it, and the merge commit writes them as the merged segment's first sidecar
(`version = 1`; remotely as §10.4 numbers it), a `TombstoneSidecar` frame after its `Segment` frame, and removes each input at its *current*
sidecar version. If they cover every merged document, it adds no segment. So a deleted document never comes back,
and steady deletes do not keep merges from committing. The writer checks before writing anything that the schema is
unchanged and every input is still live; otherwise (a flush deleted an input's last documents and removed it, or its
collection was dropped) the result is discarded, counted (`merge_stats`), and the segments are planned again. A merge that fails, the
merged segment's `verify` included, commits nothing, and its inputs are left out of planning until the database is
reopened, so damage is not merged over and over. A merge's output id is reserved while it runs: no flush draws it.
**Obsolete objects** (ROADMAP 6.5.4): a segment a merge commit removes, and its sidecar, the segments and sidecars of
a collection a commit drops (ROADMAP 6.3.10), and a sidecar a later version
supersedes (§8.3), are obsolete from that commit on, but older snapshots, and merges in flight, may still read them.
The writer tracks each with a weak reference to what readers hold of it (the open segment, every instance opened
with an earlier schema of its collection included, and the decoded deletions):
once no snapshot, job or reader holds it, it is unreferenced and may be deleted. Locally it is a frame, which a
container compaction (§4.6) reclaims; a compaction must keep the obsolete frames still referenced. Remotely (M12)
it is an object to delete. Older manifests are not tracked: no snapshot reads its manifest's frame again.

### 8.6 Recovery
On open: pick superblock → load manifest → replay WAL frames from `wal_start` into a memtable (validating CRCs, §8.2.1)
→ ready. Frames in `wal_start..log_end` were committed: an invalid one there is corruption, never truncated, and
so is a break in their `frame_seq` run or a last frame whose `frame_seq` is not `next_frame_seq - 1` (ADR-0013). Only
the scan from `log_end` (§4.4) ends at a torn tail that is truncated, so mapped bytes never change (§4.7).
Recovery MUST be idempotent.

The open sequence (ROADMAP 6.6.1, ADR-0033), the same for a writer and a read-only open:
1. The container's recovery (§4.5.1): header, active slot, the frames of `wal_start..log_end`, the scan from
   `log_end`.
2. The committed manifest (none for `seq` 0): its frame, decoded and checked against the slot and the local layout
   (§8.7.1).
3. Each collection's segments and tombstone sidecars, opened through the container and checked against their
   manifest entries (§8.3, §8.7.1), and an empty memtable per collection. Opening a segment checks its frame's header against its entry (§8.7.1),
   its footer, section table, block tables, raw section CRCs and record arrays (§5.1–§5.3); an FST's structure and
   values are checked at its first use, not here (§5.3, ROADMAP 15.2.13, ADR-0072), and a block's CRC when it is
   decoded (§5.2). A segment the database publishes or takes in after the open (a flush's, a merge's, the new
   segments of an incremental refresh; a full reload is an open) has its FSTs checked when it does, and a merge
   checks every FST of its inputs. A schema evolution's reopen of a segment (§6.2.4) keeps the checks the segment
   ran.
4. The `WalChunk` frames from `wal_start` on (those after `log_end` included), in log order, each record applied to
   its collection's memtable (§8.2.1). A read-only open stops at a Manifest frame after the loaded `log_end` whose
   `seq` is greater than the loaded manifest's only when a fresh read of the superblock names that frame as the
   committed manifest, and does not apply the frames after it (below). A writer replays every chunk, then, if a
   Manifest frame is still after `log_end`, commits once before it accepts writes (below).
5. Ready: the first snapshot shows the segments and the replayed memtables. Replayed operations count as written at
   the open (§8.2).

Nothing before step 4 writes but the container's tail repair (§4.4); a read-only open writes nothing (the engine's;
a `ReadOnlyBlobDatabase`, and `persia verify`, also create `<name>.persia.blobs.leases/` and one reader lease file
beside the pack, §9.3). One
collection's unflushed record holds `wal_start` back for every collection (§8.2.1), so a backlog can be larger than a memtable: a **writer's replay flushes** (ROADMAP 6.6.5). Before applying a
record it commits if the record's memtable reached its size threshold (as a write does, §8.2 step 3), and when a
memtable has no room left for the record (no docid, operation or id left: `SegmentError::Full` or `TooLarge`, which
an empty memtable would not report) it commits and applies the record again. Such a commit flushes every memtable
(§8.2) and is a normal commit (§4.5), except that its `wal_start` is at most the start of the chunk being replayed:
the records from there on may not be in a memtable yet. The records of that chunk before the flush are then replayed
again by the next open, which is harmless (§8.2.1). Records replayed after the last such commit hold `wal_start` back
until a later flush covers them, like records written after the open. An open that fails or crashes during these
commits leaves a state from which the next open reaches the same documents.

An **open that skips analysis** (the compaction-only open, §4.6, ADR-0068, and the mark-only open, §9.5, ADR-0069,
which share one open; a `text` field whose analyzer the registry lacks is indexed with a stand-in that emits no
token) **pre-scans** the WAL between steps 3 and 4 (ROADMAP 10.4.8): it reads the `WalChunk` frames step 4 replays
(a writer's: every one from `wal_start`, those after `log_end` and after a cut commit's Manifest included) once, and
decodes each record as the replay does (its chunk, its collection in the loaded manifest, a put's document with
that collection's schema), applying none. A **pending record** of a collection is a put or a delete of that
collection (of any id, one no document has included) among those records that decodes, before the first record that
does not. So it is every record the replay would apply to the collection, and possibly more: a record that decodes
but that a memtable rejects (an id too long for it, or a term too long with the real analyzer) fails the writer's
replay there, yet does not stop the pre-scan, so a later record of a skipped collection still counts as pending and
refuses the open. That errs on the refusing side. If a collection with a skipped field has a pending record, the open
fails with `AnalysisSkipped`, naming the first such field (collection, then field order), before step 4: it writes
nothing but the container's tail repair (§4.4), so no segment, no segment id, no commit and no retiring commit,
wherever a flush would have been due. A collection with a skipped field therefore never holds a replayed record, and
its memtable is never flushed (the flush planning also refuses such a flush, as a backstop that the pre-scan leaves
unreachable). Without a pending record, and with every chunk read, the open is exactly the writer's: its replay
applies the other collections' records and may flush and retire as above. A chunk the pre-scan cannot read (below)
fails it at once and writes nothing, where the writer's open may flush first or report an earlier memtable error:
the safer side. The cases:
- Records in chunks before `wal_start` are not replayed, so not pending. A record a segment already holds (a chunk
  replayed again after a replay-time flush, above) is pending: the replay applies it again.
- A drop or a schema change of the collection commits after flushing every other memtable, so its `wal_start` is the
  end of the log (§8.2.1): no record before it is replayed, so none is pending. A collection created by a commit is
  in the loaded manifest, and its records after that commit are pending like any other. A record that names a
  collection the manifest lacks is corruption (§8.2.1), not pending.
- A cut commit (a Manifest after `log_end`) never took effect: the records before and after it are replayed onto the
  loaded manifest, so they are pending, whatever the cut commit flushed, dropped or changed. A refused open leaves
  the cut commit for the next writer's open to retire.
- A chunk the pre-scan cannot read (an I/O error, or a frame that does not decode) fails the open at once with that
  error, whatever came before and before anything is written: a read can fail once and succeed when the replay
  repeats it, and the replay would then apply what the chunk holds.
- A record after the first one that does not decode (a chunk or record that does not decode, a document that does not
  decode with its schema, an unknown collection) is never applied, so not pending, and a record of such a collection
  that does not decode is not pending either. Such an error is the same at every read of the same bytes. When the
  pre-scan meets it after a pending record, the open fails at once with that record's error, the replay's for those
  bytes (corruption, or a newer encoding), which the writer's open, with the analyzer, gives too; before any pending
  record nothing is refused, and the replay runs and fails on it as in any writer's open.

The pre-scan costs one more read of the WAL range, only in an open that skips a field.

A **read-only open** (ROADMAP 6.6.2) runs the same sequence on a container opened read-only (§4.5.1): no lock, no
write, so it opens beside a live writer, any number at once. It cannot flush, and it does not stop at the size
threshold, so memory grows with each collection's unflushed backlog until the memtable's docid limit (about 2^31
operations) fails the open. A read-write open flushes at the threshold (above) and so bounds that memory. It
shows the snapshot it found until it is **refreshed** (`ReadOnlyDatabase::refresh`, ROADMAP 6.6.6, ADR-0060),
which reopens the container read-only (at its path when it was opened by one, so it follows a compaction, §4.6) and
swaps in the next state at once: a search, or any holder of a snapshot, keeps the one it took. Another `db_uuid`
there, or an older committed `seq` (a restore; or, until the restarted writer's open commits, ROADMAP 6.6.9, a power
loss on the writer's host that dropped the slot the reader read before its `fdatasync`), is refused and nothing
changes. When the WAL chunks already replayed are the
first ones the new scan finds from the new `wal_start` (the same offset, length and `frame_seq`, and each one past
the `log_end` of the slot the current state was read with holds the same bytes: its payload's XXH3-128, kept from
the replay, not a CRC-32C, which over records ending in their own CRC-32C depends only on their lengths, §8.2.1)
and the commits since dropped no collection and changed no schema (a merge, a retiring
commit, a created collection, a flush of records this reader never replayed), only the chunks after them are
replayed (with the stop below) into the same memtables, held until the swap and released one after another after it
(a view of a collection's memtable shows none or all of the records applied to it; views of two collections taken
during the release can straddle it), and only
the segments and sidecars whose manifest entry changed are opened. Anything else (a flush commit moved `wal_start`
past a replayed chunk, a collection was dropped or its schema changed, another history is at the path, or an earlier
refresh failed while applying records) runs this open sequence again on the reopened container, with the open's
registry and analysis. Those chunks past `log_end` are the ones a power loss on the writer's host (the reader may
be on another, sharing the disk) may still drop, the restarted writer then logging others at the same places; it
may drop several, so any of them, not only the last, can be where the histories part. The chunks before `log_end`
are never read again: a commit writes its slot only after it synced every frame before its `log_end` (§4.5), so
they survive a power loss even if the slot does not. A refresh that fails leaves what readers see unchanged; one
that failed while applying records leaves its memtables held, and the next refresh reloads in full. Because it holds no
lock, a writer may commit while the tail is scanned (§4.5.1). The scan can then include that commit's Manifest
frame, after the loaded `log_end`, and WAL frames logged after it — including records of a collection the loaded
manifest does not have. At each Manifest frame after the loaded `log_end` whose `seq` is greater than the loaded
manifest's, the open reads the superblock again. It stops when that read names the frame (`manifest_off` is the
frame, so the frame is below the fresh `log_end`): the snapshot stays the one the open loaded, the committed
manifest plus WAL from `wal_start` up to that Manifest. WAL between the loaded `log_end` and that Manifest was
logged before the newer commit and belongs to the loaded snapshot. Applying what follows the Manifest would mix
two commits, or fail the open on a collection the loaded manifest lacks. A Manifest the fresh slot still leaves
after `log_end` was cut before its superblock write (§4.5) and never took effect, so the WAL after it belongs to
the loaded snapshot and is replayed: that is where a writer used to acknowledge puts that a later open then
dropped (ROADMAP 6.6.9). A fresh slot that names a later Manifest has covered this frame; the WAL up to that
later Manifest was logged before it and is replayed too. The open then stops at the Manifest the slot names.

A **writer** holds the lock, so nothing commits during its scan. A Manifest it finds after `log_end` is one a crash
cut before its superblock slot (§4.5). That commit never took effect, so every frame after it was logged by a later
writer that loaded the same manifest. The writer does not stop there: it replays every chunk. Then, if a Manifest
frame is still after `log_end` (no replay-time flush committed past it), it commits once before it accepts writes.
That commit flushes nothing and takes `wal_start` as any commit does (§8.2.1), so every replayed record stays needed.
It moves `log_end` past the stray Manifest. Without it the writer would log its next puts behind that Manifest.
A read-only open replays those puts while the slot still leaves the Manifest after `log_end` (above), and the
retiring commit makes that unnecessary: after it, no open consults the Manifest again (ROADMAP 6.6.9).

**Verification** (ROADMAP 6.6.3, `persia verify`) is a read-only open plus what no open or lookup checks: every live
segment's whole bytes (`Segment::verify`, §5.5), each live `Segment` frame read whole and valid (§4.4: its CRC,
padding and `reserved` word, which the open does not read, §8.7.1) with the segment's zero padding (§5.1), that no document id is live in two segments of a collection (§8.3),
and that the bytes after `log_end` are clean, a torn tail, or only zeros and stale frames (a lower `frame_seq`,
which a read-write open truncates too; a read-only open classifies them by reading, §4.4); any other corruption there,
which a read-write open refuses or quarantines, fails it. It writes nothing. `persia verify` (like every `persia` command) exits
with status 3 when it fails on corruption, status 4 when the file is not a Persia container (the header magic differs, or
the file is too short to hold the magic; §4.2 still calls that corruption), and 1 on any other failure (ROADMAP 6.6.7),
so a script separates a wrong file, a damaged database, and any other failed run. It has the built-in analyzers
only and cannot load registered ones (§6.2.2): a `text` field whose analyzer it lacks is not analyzed
(`ReadOnlyDatabase::open_skipping_analysis`, ROADMAP 6.6.8). Replay still decodes each of its records, validates it
against the schema and applies it, and every other check runs; only that field's terms in the WAL are unchecked.
The output names each such field on its `analysis` row (`collection.field (name@version)`, else `every text
field`). A skip is not a failure (status 0). A version this build lacks of a built-in analyzer still fails the open
as unsupported (status 1).

**Inspection** (ROADMAP 6.6.10, `persia inspect container`) is a read-only container open (§4.4) that prints what
recovery reads: the active slot's superblock, every frame from `wal_start` (offset, length, `frame_seq`, kind, and
whether it lies after `log_end`), the `seq` each Manifest frame holds, and, for a document id, the WAL records that
put or delete it (a put names its document by the id of its encoding, read without the schema, §6.4.2). A frame whose
payload does not decode is reported on its row; inspection is a debugging aid and does not fail on it, `persia verify`
does.

**Statistics and dumps** (ROADMAP 10.4.1). `persia stats` and `persia dump documents` are read-only opens too: no
lock, nothing written, and no reader lease, since neither reads a blob. Like `verify` they skip the analysis of a
`text` field whose registered analyzer they lack. `stats` prints the last commit's `seq`, the container's live and
dead bytes (§4.6, counted from the manifest alone: a live writer may still hold obsolete frames for its readers,
§8.5) and whether a compaction is due with the default thresholds (§14; an application's own thresholds are not
stored, so the output says which it used), the valid frames and WAL chunks after `log_end`, the replayed WAL records, the blob pack's size if there is
one (§9.3), and per collection its schema, with each `text` field's analyzer and version and a mark on a version
that a newer built-in supersedes (§6.3.3; a name that is no built-in of this build is marked as such, as the command
cannot load it: an analyzer the application registered, or a newer build's built-in, which the open cannot tell apart, §6.2.2), its segments (documents, deleted, size) and its live documents as a reader sees them. `--json` writes one JSON object whose keys the README's command-line section lists (as for
`compact` and `bench`); keys are only ever added to it. `dump documents --collection <name>` writes the live documents of that snapshot as JSON Lines, each in
the output form of §6.4.1 (what `get` returns: the stored fields, and a blob as its reference), so
`Document::from_json` reads a line back. The order is storage order: the segments as the manifest lists them, each in
ascending docid, then the documents of the WAL records not yet in a segment, in log order. It is the same for every
dump of one file state; a merge or a commit changes the order, not the set. A segment's documents are streamed one at a time; the WAL's
are in memory, as the open replayed them (§8.6).

**Import and search** (ROADMAP 10.4.2), for quick experiments, go through the embedded API. `persia import <path>
--collection <name> [--input <file>]` reads JSON Lines (the file, or the standard input) into the collection: one
document per line in the JSON form of §6.4.1, so a `dump documents` line imports back. It opens read-write as any
writer does (it fails while another writer holds the lock, and recovery runs first). The collection must exist unless
`--schema <file>` gives its schema (§6.2): the database is then created if no file is at the path, the collection if
the database lacks it, and an existing collection must have exactly that schema, where an analyzer the file names
without a version is the field's stored version, as on evolution (§6.2.4). A line ends at `\n` (a `\r` before it
is dropped), is at most 16 MiB (the longest document JSON text, checked in bounded memory) and valid UTF-8; empty and
blank lines (JSON whitespace only) are skipped and still counted; an input that starts with a UTF-8 byte order mark
is refused at line 1. Each document is put (an upsert by id, §8.3), logged `Buffered`, and the import commits at
least at its end (the maintenance thread may commit during a long import, as for any write, §8.2). **The first bad
line stops it**: a line that is not UTF-8, too long, not JSON, not a document of the schema, or that the put refuses
(a blob reference, §9.6, or a memtable rejection). The command then commits the documents of the lines before it
and fails, naming the line (1-based) and why: nothing from that line on is imported, so an import resumes there, and
running one again is harmless. A crash leaves a prefix of the lines imported. `persia search <path> --collection
<name> (--query <text> | --request <json>)` runs one search (§7.1.1 user text with every default, or a request
JSON, §7.1.4) on a read-only open, without the lock; as any read-only handle of the embedded API, it takes a reader
lease (§9.3). It prints each hit's rank, score and document, or with `--json` the response JSON of §7.5.2. Both have
the built-in analyzers only: a schema that names a registered analyzer (§6.2.2) fails their open. Both take their exit
status from the embedded API's `ErrorCode` (ROADMAP 10.1.33): 3 for `Corrupt` (stored damage, also when a put or a
read reaches it, such as a damaged blob manifest frame), 4 for a file that is not a container, and 1 for any other
failure (a blob reference that names a stored blob with another size or chunk size is `InvalidArgument`, §9.6).

### 8.7 Manifest
A manifest is the snapshot one commit publishes (ADR-0024): the commit's `seq`, the committing writer's
`fence_token` (§11.3), `wal_start`, and per collection its current schema and live segments, each with its current
tombstone sidecar (§8.3). Locally it is the payload of the Manifest frame the superblock points at (§4.3), and its
`seq`, `fence_token` and `wal_start` equal those of the slot that commits it (`wal_start` is a container offset);
remotely it is `manifests/<seq:020>.mf` (§10.4), where `wal_start` is the `n` of the first WAL object still needed
(§10.4, "The log").
```
0   4  magic             bytes "PMNF" (0x50 0x4D 0x4E 0x46)
4   4  version           u32 = 1
8   8  seq               u64
16  8  fence_token       u64
24  8  wal_start         u64
32  4  collection_count  u32
36  ..  collections, in strictly ascending byte order of their names:
          u32 schema_len, then schema_len bytes: the schema as JSON (§6.2), every field with its `id` and
              every text field with an `analyzer` of the form "name@version"
          u32 segment_count, then the live segments, oldest first (the order commits added them):
            16  segment_id     u128
            4   doc_count      u32
            8   size           u64  (length of the segment's bytes, §5.1)
            ..  location
            1   tombstones     0 = none, 1 = present, followed by:
                  8 version u64, 4 deleted u32, location
..  4  crc32c            u32  over every byte before it
location:  u8 1 = object (key from the ids, §10.4) | 2 = frame, followed by u64 offset, u64 len (whole frame, §4.4)
```
A manifest is at most 64 MiB. Reading it: the length, the magic, then the CRC32C trailer (it ends every version, so
a damaged `version` reads as corruption), then `version` (0 is corruption; above 1 is unsupported), then the rest.
Fields have one encoding each except the schema text: any valid JSON definition (§6.2) that gives every option
explicitly, ids and `"name@version"` analyzers included, in any key order or spacing. Nothing is left to the reading
build's defaults, so the same bytes read the same schema in every build (`"levels": "default"` follows the engine
by design, §6.2.3). A schema option added later is a new manifest
`version` (older readers then report it unsupported rather than corrupt); a newer build reading version 1 gives the
option the behavior from before it existed. `ManifestHash` is XXH3-128 (§4.1) of the bytes as stored: a replica
(§10.5) copies them, never a re-encoding.

#### 8.7.1 Rules
Anything else is corruption:
- `segment_id`s are unique across the whole manifest; `1 ≤ doc_count ≤ 2^31` (§5.4); `size ≥ 1`.
- A frame location has `offset` and `len` multiples of 8, `offset ≥ 12288`, `len ≥ 32`, and `offset + len` fits a
  `u64`. That the frame exists, lies below `log_end` and has the right kind is checked when it is read.
- A tombstone sidecar has `version ≥ 1` and `1 ≤ deleted ≤ doc_count`. A segment without deletions has none.
- The stored schema is valid (§6.2.1–§6.2.3) and gives every option (§8.7); without ids a reader would assign them
  by name order, and without versions bind the current analyzer, silently changing an evolved schema.

The encoding allows both kinds of location in one manifest, but no layout uses that yet: a local container's
manifest holds only frame locations and a remote one only object locations, and their readers treat any other
location as corruption (ROADMAP 6.3.7). Opening a local database therefore checks, as corruption, that the
committed manifest's `seq`, `fence_token` and `wal_start` equal the active slot's, that it holds no object location,
that each frame location ends at or below `log_end`, and that each location names a frame of the right kind and exactly
that length. A `TombstoneSidecar` frame is read whole and must be valid (§4.4). A `Segment` frame is read by ranges
(ROADMAP 15.2.43, ADR-0073): its 24-byte header must hold the frame magic, kind `Segment`, `flags` 0 and a `payload_len`
equal to the entry's `size` (so its total length is the location's `len`); these are equalities with the checksummed
manifest, so the header is trusted without the frame CRC. Then the payload's inner checksums are checked as §5 says:
the footer (its CRC first), every block table's CRC and every raw section's CRC at the open, the block of `DocStore`,
`IdList` and `BlobRefs` that holds the last record end with the record arrays (§5.3.6), each other block when it is
read (§5.2), each FST's structure and
values at its first use (§5.3). Every byte a read interprets is under one of them. What only the frame CRC covers (the
frame's `frame_seq`, padding, CRC and `reserved` word) and the segment's zero padding (§5.1) are interpreted by no read
and are checked by verification (§8.6), which reads every live segment frame whole. The open also checks each
segment's footer `segment_id` and `doc_count` against its entry. A remote reader (M12) applies the same layout check with object locations only.

**Segment ids.** Writers draw each new `segment_id` at random: 128 bits from a keyed pseudo-random function whose key comes from the
operating system's randomness (ADR-0029). What matters is uniqueness, not unpredictability; an id already in the
manifest is drawn again.
An id is never reused: older snapshots may still reference a segment that was merged away (§8.5), and remote keys
of segments and sidecars (§10.4) are named by it. A manifest can only check uniqueness within itself and against the
manifest a commit builds on (§8.7.2); random ids make a collision with an older, no longer listed segment
negligible (about `n² / 2^129` for `n` segments ever written).

#### 8.7.2 Commits as diffs
A commit is planned as a diff against the manifest it builds on: per collection, create (schema and first segments),
drop, or change (a replacement schema; segments removed, each with the sidecar version it was read at, 0 for none;
new entries for kept segments; segments added), and optionally a new `fence_token` and `wal_start`. Applying it
gives the next manifest, `seq + 1`, and fails unless:
- `fence_token` and `wal_start` do not go below the base's (§11.3, §8.2);
- a created collection does not exist and its schema has its name; a dropped or changed one exists;
- a replacement schema is what evolving the current one into it gives (§6.2.4), ids included;
- removed and updated segments are live in that collection; each id appears once in the diff; an added segment's
  id is in no collection of the base;
- a removed segment's sidecar version is the one the diff names: a merge drops the documents deleted at that
  version, so deletions committed since would come back in the merged segment (a merge that caught up with them
  names the current version, §8.5);
- an updated entry keeps `doc_count`, `size` and location; its sidecar is the next version (`version + 1`,
  `deleted` not lower) or the first (`version = 1`) of a segment that had none, never the current one (two deletes
  planned on one manifest would both write the next version); deletions are never removed. The manifest sees only
  the `deleted` count, so it can reject a lower count but not a new set that drops some docids while keeping the
  count: the writer builds each sidecar version as a superset of the previous one and checks that before it
  commits (§8.3, ROADMAP 6.4.2). An added segment's sidecar, if any, has version 1. For a segment in an object store
  (location kind 1) a version holds the fence token of its writer (§10.4), so the next one is any above the current one
  and the first one any; the encoding is the same.

Kept segments stay in their order and added segments follow, in the diff's order. Diffs name segments by id, never
by position, so one planned against an older manifest (a background merge) still applies to a newer one when the
segments it touches are unchanged, sidecars included, and the rest of the diff is still a valid step from the newer
manifest: its `fence_token` and `wal_start`, if given, are not below the newer ones, a replacement schema evolves from
the newer schema, and collections it creates or drops have not been created or dropped meanwhile. Otherwise it fails
and is replanned. A merge diff, which gives no `fence_token`, `wal_start` or schema, conflicts only on its segments. The diff between two
manifests is the one that applies to the first and gives the second (`seq` aside); there is none if no single
commit leads from one to the other.

**Relocation.** A container compaction (§4.6) is not a diff: it moves frames down, so `wal_start` (a container
offset) may go below the current one. Its manifest is the current one with `seq + 1`, every frame location moved
to where the compaction copied the frame (same length), and the new `wal_start`; nothing else changes.

---

## 9. Blobs

### 9.1 Model
Documents may reference one blob (v1): `blob_ref = { blob_id, size, mime, chunk_size, user_meta? }`.
The index NEVER contains blob bytes — only the reference. `blob_id` is the **SHA-256** of the blob's bytes (32 bytes;
hex-encoded, lowercase, wherever it appears as text) (ADR-0002). Persia always computes it from the bytes it receives;
if a caller supplies an expected id, a mismatch is an error. Chunks must not become addressable under a
`blob_id` before it is verified (upload staging: §9.2, ADR-0034). `BlobRef`/`BlobId` are value types in `persia-format` so
that documents and segments can carry them without depending on `persia-blob`.

Fields: `size` is the blob length in bytes (0 is valid); `chunk_size` is the chunk length used to store it (SPEC
§9.2), `1..=64 MiB` in the encoding (a writer uses at least 64 KiB, §9.2), and the chunk count
`ceil(size / chunk_size)` fits in a `u32`; `mime` is 1..=255 bytes of printable ASCII (`0x20..=0x7E`), stored as
given (RFC 6838 caps type and subtype at 127 characters each); `user_meta` is an optional map of UTF-8 strings, at
most 32 entries, keys 1..=128 bytes, values 0..=1024 bytes. An absent `user_meta` and an empty one are the same
value. Searchable metadata belongs in document fields, not here.

Binary encoding (ADR-0011), byte-aligned and self-delimiting, embedded in structures that carry their own checksum
(the `BlobRefs` column, DocStore, WAL records), so it has none itself:
```
0   1   version     u8 = 1
1   32  blob_id     SHA-256 bytes
33  ..  size        varint u64
..  ..  chunk_size  varint u32
..  1   mime_len    u8, then mime_len bytes of mime
..  ..  meta_count  varint u32, then per entry: key_len varint u32, key, value_len varint u32, value
```
Entries are sorted by key bytes, strictly increasing, so each value has exactly one encoding. Any rule above that
does not hold is corruption (the chunk-count rule is reported at `chunk_size`), and so is `version` 0, which no
writer produces; a `version` above 1 is unsupported. Writing a new `version` must be gated by an `incompat_flags`
bit or a format major bump (SPEC §15), so a reader rejects the container at open rather than mid-query or
mid-replay; the byte is a safety net. The largest encoding is 37 295 bytes.

### 9.1.1 Blob manifest
The chunk list that binds a `blob_id` to its staged chunks (§9.2, ADR-0034), encoded as (ADR-0035), little-endian:
```
0   4    magic       bytes "PBLM" (0x50 0x42 0x4C 0x4D)
4   4    version     u32 = 1 (the encoding)
8   4    flags       u32: 0, or bit 0 INLINE (ROADMAP 9.3.3, ADR-0050); other bits reserved
12  32   blob_id     SHA-256 bytes
44  8    size        u64
52  4    chunk_size  u32, 1..=64 MiB
56  16   upload_id   u128 (text form: 32 lowercase hex digits)
72  4·n  chunk_crc   u32 per chunk, the CRC32C of its bytes, in chunk order; n = ceil(size / chunk_size)
..  4    crc32c      u32 over every byte before it
```
With `INLINE` the blob is exactly one chunk (`1 ≤ size ≤ chunk_size`), `upload_id` is 0, the CRC list is its one
chunk's CRC32C, and the blob's `size` bytes follow it, before the trailer; nothing is staged. An empty blob is never
inline (its plain manifest is already one object), so each value keeps one encoding. A writer inlines blobs of at
most 64 KiB (§9.4); the encoding allows any one-chunk blob, so the threshold can move without a format change.
Version 1 without flags is `76 + 4·n` bytes long, with `INLINE` `80 + size`. A reader fetches the whole object and may
use that length, once it has read `version` and `flags`, as a sanity bound. The magic starts
and the CRC32C trailer ends every version and flag layout, so a damaged `version` or `flags` reads as corruption. The trailer is
redundant inside a `BlobIndex` frame but not in a remote object, like the manifest's (§8.7) and the tombstone
sidecars' (§8.3). Reading checks, in this order: at least 76 bytes, the magic, the CRC32C trailer, then `version` (0 is
corruption, above 1 is unsupported), then `flags` (a bit other than `INLINE` is unsupported: a newer writer's
layout), then `chunk_size` in range and `n` fits in a `u32`; then without `INLINE` exactly `4·n` bytes of CRCs before
the trailer and `size` 0 only with the SHA-256 of no bytes as `blob_id`; with `INLINE` `n` is 1, `upload_id` is 0,
exactly `4 + size` bytes before the trailer (checked before allocating), and the chunk CRC is the CRC32C of the bytes. Anything else that does not hold is corruption.
Decoding allocates at most its input's length. Each value has exactly one encoding.

### 9.2 Properties
- Content-addressed ⇒ automatic **dedup**, idempotent `put`.
- Chunked (default **4 MiB**), each chunk with CRC32C ⇒ resumable upload, **range reads**, streaming.
- Not compressed (clients' files are already compressed).
- Metadata (mime, filename, tags) lives in the document and is indexed per schema; the engine never inspects blob content.

**Chunking** is fixed-size (ADR-0034): chunk `i` holds bytes `[i·chunk_size, min((i+1)·chunk_size, size))`, every
chunk but the last is full, and an empty blob has no chunks. The boundaries depend only on `size` and `chunk_size`,
never on how the bytes were delivered. The SHA-256 is computed over the bytes in order while they are chunked.

**Limits** (ROADMAP 9.4.4, ADR-0041). A writer (`put_blob`, through `ChunkSize::new`) uses a `chunk_size` of **64 KiB to
64 MiB**, default 4 MiB; below 64 KiB is a caller's error (`ChunkSizeBelowMin`), not corruption. `put_blob` rejects
a chunk size below the floor however it was built, a resumed upload's token included (§9.4), since
`ChunkSize::from_encoding` (a reader's) admits one. The floor bounds a blob manifest this writer writes (§9.1.1) at `76 + 4·ceil(size / 64 KiB)` bytes, 4 bytes per 64 KiB of blob: 256 KiB for a 4 GiB blob, where a
`chunk_size` of 1 would need 16 GiB. A blob holds at most `u32::MAX` chunks, so at most `u32::MAX · chunk_size`
bytes (about 256 TiB at the floor, 16 PiB at the default). The floor is a writer's rule, not the encodings': a reader
accepts the encodings' `1..=64 MiB` (§9.1, §9.1.1), so no stored `BlobRef` or manifest becomes invalid and the floor
can move without a format change. A manifest written by another writer may still be larger (up to 16 GiB), and decoding
it allocates at most its length; a remote reader may check a manifest's length against `76 + 4·n` before it fetches
it (§9.1.1).

**Staging and binding** (ADR-0034). An upload draws a 128-bit `upload_id` at random, like a `segment_id` (§8.7: a
keyed pseudo-random function seeded from the operating system; uniqueness matters, not unpredictability, because
integrity never depends on it), and writes its chunks under `(upload_id, chunk_idx)`, never under a `blob_id`. A
staged chunk is never overwritten. When the last byte is read the id is known; the blob becomes addressable only when
its **blob manifest** (`blob_id`, `size`, `chunk_size`, `upload_id`, one CRC32C per chunk; encoding in §9.1.1) is
durable, and only after every chunk write it names was acknowledged. If the id is already bound, the upload is a
duplicate and `put_blob` returns a `BlobRef` with the bound blob's `chunk_size`; the duplicate's staged chunks are
deleted best-effort remotely (GC is the backstop). Locally the writer asks first (ROADMAP 13.0.31): once the last byte is
read and the id is known, it pins the id (§9.5) and looks it up, before it stages the chunks it still has in memory. If
the id is bound it writes nothing more, so **a blob put again leaves the pack as it is** when it has fewer chunks
than a window of the upload (8 chunks of the default 4 MiB, so a blob of up to 28 MiB; at most 64 chunks), as every blob
a server takes has (§12.2). The look-up is made by the pack's writer and refused as an append would be: on a pack that stopped, was cut,
grown, moved or replaced (§9.3), a `put_blob` fails also for bytes the pack holds. Two cases still write bytes that are
not used: a longer blob staged its earlier windows before its id was known, and puts of one new blob at the same time
each stage it, since none is bound yet, and one binds. The duplicate's bind writes nothing, so those chunks lie
past `log_end`: the next read-write open truncates them (§9.3), unless a later bind was committed after them, which
leaves them to the pack rewrite. Before it returns the bound blob, `put_blob` decodes its manifest and checks it
names the id (`check_blob_id`): a manifest that does not decode or names another blob is `Corrupt`, never silently
reused, and `verify` reports it (ROADMAP 9.5.3). Dedup never skips reading the bytes.

### 9.3 Local layout (`.persia.blobs`)
Pack file (ADR-0049): a header with the layout and rules of §4.2 and the magic `"PERSIAB\x01"`, in its own flag
namespace (no bit assigned); its `db_uuid` is the database's, and an open by another database fails. Two superblock
slots at 4096 and 8192, chosen as in §4.3: `seq, index_off, index_len, log_end, generation, blob_count,
next_frame_seq u64; pack_id u128; reserved zero; crc32c at 4092`. A new pack has `seq 0`, `log_end 12288`,
`generation 1`, `blob_count 0`, `next_frame_seq 1` and a random `pack_id`. A committed slot has
`1 ≤ blob_count ≤ (log_end − 12288)/120` and its last `BlobIndex` frame ending at `log_end`. Frames (§4.4, never
compressed) from 12288: `BlobChunk` (kind 6) `{upload_id u128, chunk_idx u32, len u32, crc u32, reserved u32, bytes}`
and `BlobIndex` (kind 7) `{manifest_len u32, reserved u32, blob manifest padded to 8, one u64 BlobChunk frame offset
per chunk}`. `bind` appends the `BlobIndex` frame after the chunks staged before it, syncs the pack's data, writes
and syncs the inactive slot, and only then returns `Bound` (§18.9); it refuses a manifest whose upload is already
bound to another blob (the same manifest again, a retry after an unknown outcome, is `AlreadyBound`). A blob is
visible once a durable slot covers its `BlobIndex` frame; the writer shows a binding (dedup,
lookups) only after its slot sync returns. Chunk frames no committed `BlobIndex` names are staging or orphans. The
open rebuilds the index by scanning the frames of `12288..log_end`; a read-write open then commits the longest fully
valid frame run after `log_end` that ends in a complete `BlobIndex` whose chunk frames match its manifest (a cut
bind, or one whose newer slot was damaged) and truncates the rest. A read checks the manifest it found against the `BlobRef` it reads by (`check_given_ref`: id,
size, chunk size; a size or chunk-size mismatch is the caller's error, §9.6), then each chunk's length and CRC32C. A pack reader reads each chunk's `BlobChunk` frame in one read sized by the
manifest (`24 + pad8(32 + len) + 8`, bounded by the frames it knows; a frame that would run past them is corruption)
and checks the frame (§4.4) and the chunk's CRC32C in one pass over its bytes (ROADMAP 9.2.9). A corruption error of
the pack names the offset of the slot or frame it found damaged (the header: 0; ROADMAP 9.2.8).

**GC of the pack** (ROADMAP 9.5.2, ADR-0052) has no grace period: only the writer writes the pack, local uploads are
not resumable, and pins cover every `put_blob` in flight. A blob is kept when it, or its upload, is marked or pinned
(§9.5); the chunks this handle staged are kept when their upload is; everything else is dropped. The pack is
rewritten only when the frames nothing keeps hold at least `rewrite_ratio` of its frame bytes (default 0.5; 0 forces
it), and never in place. Holding its writer mutex throughout, the writer writes `<name>.persia.blobs.tmp.<nonce>.<n>`
(the name a creation uses, which a read-write open sweeps): the header; both slots at `generation + 1` with a new
random `pack_id` (`seq 1` with the last `BlobIndex` frame ending at `log_end`, or exactly the new-pack values when no
blob is kept); each kept blob's chunk frames and then its `BlobIndex` frame, renumbered from `frame_seq` 1. The
manifest is written again from the one the old frame held, so its `upload_id` and each chunk's CRC32C are unchanged,
and the chunk bytes are copied only after that CRC check: a reader of a kept blob does not see `Corrupt`. Then the
chunks staged for pinned uploads, after `log_end`. The writer mutex is held from the start of that copy through the
directory sync. It syncs the file, then, as one step under the pin set's lock, re-checks the pins
(`unless_pinned`) and renames it over the pack only while nothing dropped is pinned and the path still names the
handle's file, syncs the directory, and swaps the handle's file and index at once. A pin taken since the plan on
anything dropped defers the rewrite, and the file is removed. A failed directory sync, or a rename that reported an
error but happened, poisons the handle (§18.10 (b)).

**When the pack stops being written** (ROADMAP 13.0.33). A failed append, slot write or sync of the pack stops it from
writing until the database is opened again, as §4.5 has it for the container: what reached the disk is not known. So does
a creation that fails once the new file may have the pack's name, and a rewrite (§9.5) that fails once its rename may
have happened, the directory sync after either included. A failure before that is one of the temporary file, which is
removed: the pack is as it was, or there is still none, and the next `put_blob` tries again.
Once a pack stopped, every `put_blob` fails as `Poisoned`, also one of bytes the pack holds, and
`Db::is_poisoned` is true (§8.4). Reads of blobs go on. So do the container's writes: a document, a commit and a new
collection are made as before, since the container's file has not failed, and none of them needs the pack; a document that
references a new blob cannot be put, as its blob comes first (§9.4). The open that follows decides what survived.

A pack that was **cut or grown from outside** is not written either. Before the writer appends a chunk, and again
before it appends the `BlobIndex` that binds a blob, it compares the file's length with the end of the frames it knows.
If they differ the `put_blob` fails as `Corrupt`, naming that end: nothing was written, and appending would have left a
hole, or frames of nobody, below a committed `log_end`, which the next open refuses. This does not poison the handle,
since no write failed, and each `put_blob` checks again. A read that finds the file ending before a frame the pack
holds is `Corrupt` too, not `Io`: the bytes are gone, and the call that repeats it fails as well. Neither check sees a
file whose length is right and whose bytes are not; the CRC of what is read does.

A pack that was **moved, removed or replaced from outside** (ROADMAP 13.0.26) is not written either: before the same two
appends the writer checks that the pack's path names the file it has open, as §4.5.3 has it for the container. If not, the
`put_blob` fails as `Conflict`, nothing was written, the handle is not poisoned, and blobs go on being read from the open
file. A rewrite (§9.5) refused for the same reason does not poison it. A document that references a blob the pack held is
put without this check: what it asks is whether the blob is bound, which the open file answers.

The **first blob** of a database has no pack to check, and creates one. So once the bytes that come before its first write
are read (the whole blob, or its first window), it takes the writer for the time of the checks of §4.5.3 of the
container, and fails as they do, `Conflict` or `Corrupt`, with nothing created: a pack beside a file that is not this
database's would keep whatever is opened there next from its own. On a poisoned database it fails as `Poisoned`, since the
length of a file whose write failed says nothing. A close that comes between the reading and the write ends the upload as
`Closed`, where it waits for any other upload in flight. A pack that is
at the name already, though this writer opened none, was put there from outside: `Conflict` too, it is left alone, and
the handle is not poisoned.

The pack is created **lazily**, by the first `put_blob` (ROADMAP 9.2.1): opening or creating a database creates no
pack, a database that never stored a blob has none, and an open that finds none has no blobs (a document that
references one is dangling, which `verify` reports, §9.5). A read-only database opens its pack read-only and never creates it: with
no pack, a `get_blob` fails as not bound, and its refresh opens a pack the writer has created since (ROADMAP 9.4.5). That refresh takes a newer read-only
open of the documents, then refreshes the pack, in that order: a blob is bound before any document that references
it is logged. The reopened documents must be this database (the same `db_uuid` and canonical path) and no older. A lower manifest
`seq` is older. Within one `seq` the WAL only grows, so the replayed WAL records and the end of the last WAL chunk
replayed (`ReadOnlyDatabase::wal_end`; not the container's end, which also counts the segment and Manifest frames of a
commit in progress) move together: more of both, or both the same, is taken; fewer of both is older
(`RefreshedOlder`); any other combination is another history of the file at that path, such as a copy or a restore
put there (`RefreshDiverged`). Both are refused and nothing changes. Detection is best-effort: another history with
a higher `seq`, or with the same `seq`, records and end, is taken; do not rely on `RefreshDiverged` to catch a copy
or a restore. An open in the same state is taken, and the
refresh's return value reports only whether the pack found anything new. If the pack refresh reports `PackReplaced`,
the reader reopens the pack read-only at the same path with the same `db_uuid` (the refresh holds the reader
mutably, so no stream still borrows the old pack). Any other pack error, and a reopen that fails (a damaged
replacement, or the pack of another database), restores the previous documents and keeps the old pack handle, so the
documents and the pack stay paired. The pack may be newer than the reopened documents: if the writer deletes a
document and GC sweeps its blob between the documents' open and the refresh, the reader shows the document and
`get_blob` fails with `BlobNotFound` for its blob, while every other blob reads on. That happens only to a reader
without a lease, or to a writer that ignores leases (one from before ADR-0054): a reader lease (below) holds GC back
while the reader holds those documents.
`PackStore::refresh` itself does not reopen or remap (ROADMAP 9.2.13). The pack is found beside the container's canonical path, so a database opened through a symlink uses
the pack beside the real file. Creating it is durable before the first blob is bound: the
file with its header and superblock synced, then its directory synced (§4.5.2). A read-write open first removes the stale
temporary files a crashed creation or pack rewrite left beside the pack (`<name>.persia.blobs.tmp.<nonce>.<n>`), then
syncs the directory; only the container's writer opens the pack read-write, so none is in use. It proves it: a
read-write open takes the container's `WriterProof`, which only a read-write container handle mints, and the pack
carries that proof's `db_uuid` (ROADMAP 9.2.7, ADR-0053). A read-write pack handle holds the pack's writer lock from
open to drop: on every platform the locked file `<name>.persia.blobs.lock` beside it (created if missing, never removed,
not synced), taken before the open sweeps, recovers or creates anything (ROADMAP 9.2.15). A second read-write open
fails with `PackLocked`, however the first handle is kept alive, also before the pack exists. `Container::side_files` lists the
pack's stale temporaries, its lock file and `<name>.persia.blobs.leases/`; `sweep_stale_files` (and `persia container
sweep`) removes those temporaries only while it holds the pack's writer lock, with one directory sync, and never
removes the lock file or the leases directory (ROADMAP 9.2.10). The open's sweep relies on
§18.10 (b): nothing is bound into the new pack until its directory sync succeeds, and writing stops if it fails, so a
swept rewrite file holds no blob a reader can still name. A removal or directory sync that fails is logged and does
not fail the open (ROADMAP 9.2.6). The next open does not retry that directory sync: a name the removal left, or that
a crash brings back, is swept again. A blob is durable per bind, before any
document that references it is logged (§18.9). A reader learns that the pack was replaced from its
`(pack_id, generation)` (§18.10). A copy of the database takes both files (§4.8); the lock file need not be copied.

**Reader leases** (ROADMAP 9.2.16, ADR-0054). A read-only handle (`ReadOnlyBlobDatabase`) holds a reader lease from
before it opens its documents until it is dropped: the file `<lease_id>.lease` (`lease_id` a random `u128`, 32
lowercase hex digits) in `<pack>.leases/` (`<name>.persia.blobs.leases/` beside the pack found from the container's
canonical path), which a reader creates if missing and nothing removes. The handle holds the file's lock for its life,
with the container's primitive (§4.5.1): the file itself on Unix; on Windows, where a lock is mandatory, the sidecar
`<lease_id>.lease.lock` (`lock_beside`), so the record stays readable. The file is one record, little-endian:
```
0   4   magic         bytes "PRLS" (0x50 0x52 0x4C 0x53)
4   4   version       u32 = 1
8   4   flags         u32 = 0 (no bit assigned)
12  4   pid           u32: the holder's process id, for operators only (never trusted)
16  16  db_uuid       the container's db_uuid; all zero while the handle opens its documents
32  16  lease_id      u128, the id in the file's name
48  8   manifest_seq  u64: the committed seq of the documents the handle holds; 0 while it opens them
56  4   reserved      u32 = 0
60  4   crc32c        u32 over bytes 0..60
```
**Opening** is a zero `db_uuid` with `manifest_seq` 0; **open** is any other `db_uuid` with the seq of its documents,
which may be 0. A zero `db_uuid` with another seq is corruption, so each state has one encoding. Decoding checks, in
this order: at least 8 bytes, the magic, `version` (0 is corruption, above 1 unsupported: a later version may be
longer), exactly 64 bytes, the CRC32C, `flags` (any bit unsupported), `reserved` zero, the opening rule; then
`lease_id` against the name and an open `db_uuid` against the pack's. Anything else is corruption. The writer reads at
most 4096 bytes of one.

A take first opens the container (its canonical path; nothing is created beside a file that is not a container, and
that failure is the container's, reported by `ReadOnlyBlobDatabase` as the documents' open would report it), creates
the file, writes the opening record, takes the lock, checks that the lease's path (and, on Windows, the sidecar's)
still names the locked file, then reopens the container to read its committed seq (the **taken seq**), through the pack's
file system: the documents and the pack share one. A refused lock, a sidecar or name that is delete pending (Windows
`PermissionDenied`), or a name removed before the lock, starts it again under a new id; a failed attempt removes what
it created before releasing its lock. At most 3 attempts; then it fails with `LeaseContended`. `open`
takes the lease, opens the documents, then writes the open record. Documents given to `with_lease` (and
`with_pack_beside`, which takes its lease after them) must not be older than the taken seq (`OpenedBeforeLease`; equal
is safe) and must use the pack beside which the lease lies (`LeaseElsewhere`, also after `open`, against a symbolic
link retargeted in between). A `refresh` rewrites the record in place (one 64-byte write at offset 0) only after it
succeeded. A drop removes the name(s), then unlocks explicitly. Nothing about a lease is synced: a machine crash ends
every reader.

A `<pack>.leases` that is not a directory fails the take. Only when creating the directory or the lease file fails
with permission denied or a read-only file system does the handle open
without a lease and logs a warning naming the path. GC may then sweep a blob a document it shows references, which
reads as `BlobNotFound`, never as other bytes.

A lease's lock can be judged only where locks belong to the handle (`locks_per_handle`; on Linux ext2/3/4, XFS, Btrfs,
F2FS, ZFS, bcachefs, JFS, ReiserFS, NILFS, tmpfs, ramfs). Everywhere else (overlayfs in a Docker container, vfat,
exFAT, 9p such as WSL2's `/mnt/c`, virtiofs, NFS, CIFS, FUSE) every lease counts as live, and one left by a crashed
reader holds GC back until an operator removes it; a directory listing cached by another client may also miss a new
lease. Remote readers are ROADMAP 13.2.4 and 13.2.5.

### 9.4 Remote layout
```
blobs/<hex[0..2]>/<hex(blob_id)>              blob manifest, created with put_if_absent (the binding)
blobs/uploads/<upload_id:032x>/<chunk_idx:010> staged chunk: the chunk's raw bytes, created with put_if_absent
```
`hex(blob_id)` is 64 lowercase hex characters (`uploads` is not two hex digits, so the two kinds of key never meet).
A key under `blobs/` that is not exactly of these forms (lowercase hex, `<xx>` the id's first byte, a 10-digit index
≤ `u32::MAX`) was not written by Persia and is ignored by every listing, the sweep's included.
Binding: `Created` binds the id; `AlreadyExists` (resolved against the writer's own bytes, §10.1) means another upload
bound it first, so this one is a duplicate (§9.2); an error leaves the outcome unknown: the writer retries the same
`put_if_absent` (same bytes) until it gets an answer, with jittered exponential backoff (50 ms doubling to 5 s), for
at most a time budget (`bind_budget`, default 60 s, at most
`MAX_BIND_BUDGET`, 1 h; ADR-0051). GC's grace period (§9.5) must be at least `2 * MAX_BIND_BUDGET`, strictly above
every budget: an attempt started just before the deadline can land its `put_if_absent` after the budget ends, and a
grace of only the budget could sweep those chunks while that write is still in flight. `gc` (ROADMAP 9.5.2)
rejects a shorter grace. A plain error after an unknown outcome answers nothing
and is retried too. When the budget runs out, `put_blob` fails with the unknown outcome, returns no `BlobRef`, and
the document is not logged. A store that refuses every write until it is reopened (the pack after a failed sync, §4.5) ends
the retries at once, still unknown: when it refuses after an unknown outcome, or its refusal is itself outcome-unknown;
only a reopen tells what was bound (ROADMAP 9.4.7). The writer never deletes the chunks of an upload whose binding outcome was once unknown
(an S3 conditional write still in flight may land later), leaving them to GC under that same grace floor.
A backend without
`conditional_put` cannot store blobs (`Unsupported`). A read gets the blob manifest, checks it against the `BlobRef`
(`check_given_ref`; a manifest under the wrong key would otherwise serve another blob's bytes with every CRC valid;
a size or chunk-size mismatch is the caller's error, §9.6), then
gets whole chunks and checks each chunk's length and CRC32C against it (a mismatch is `Corrupt`).
**Resume** (ROADMAP 9.3.2). The resume token is the `upload_id` and the `chunk_size` the upload started with (chunk
objects do not record it). The writer lists the staged chunks (their indices taken sorted and without duplicates, whatever order the backend
returns; a repeated index whose listed lengths differ ends the kept run before it), keeps the run of full-length chunks from chunk 0,
re-hashes their bytes and continues after them; hasher state is never persisted. Chunk writes are `put_if_absent`, so
a chunk already there with other bytes (`AlreadyExists`, e.g. the short last chunk of an upload that was already
bound) is never replaced: the resume restarts under a new `upload_id`. The id is computed from the stored bytes, so a
reader that ends exactly where the kept run ends is a whole, shorter blob, so a resume must carry the whole blob's
`expected_id` or `expected_size` (§9.6): one with neither fails with `ResumeUnchecked` before any byte is read or
written, and before the store is asked to resume (ROADMAP 9.3.7). A token is not checked against the store: it holds only the
`upload_id` and the `chunk_size`, so a token of an unknown upload, or of another prefix or bucket, cannot be told from
an upload whose chunks were swept. Its empty listing starts the blob from chunk 0 under the token's `upload_id` (an
empty blob writes no chunk, so the ROADMAP 9.3.6 rule below binds it under a new one). A chunk under that id that the
kept run does not include, and that a chunk write meets with other bytes (`AlreadyExists`), restarts the upload under
a new `upload_id`, as below, and is left to GC. A token whose chunk size is not the one its upload was staged with is
such a case: its chunk 0 is not of the token's length (unless the blob is that one, short chunk, which is then kept),
so the kept run is empty and the first staged index the resume writes conflicts. Full chunks of the token's chunk size
from chunk 0 that are not the reader's bytes are `InvalidResume`, and nothing is staged. A chunk listed full but read
back at another length, gone, or whose read reports corruption, ends the kept run. After an `AlreadyExists` on a
chunk, the writer copies the chunks it has (the kept run and those staged since, each checked against its CRC32C)
under the new `upload_id` and continues there, so the client never rewinds (ADR-0050). A caller gets the token from
the error of a `put_blob` that failed once it attempted a chunk write, or while resuming
(`UploadInterrupted { token, source }`); its pins drop with the error, and the grace period keeps the upload resumable
(§9.5). It passes the token as `PutBlobOptions::resume` with a reader of the whole blob, from its start, and its `expected_id` or `expected_size`: `put_blob`
pins the old `upload_id` before listing, skips the bytes of the kept run without uploading them, pins the new
`upload_id` before restaging, and rejects a token whose chunk size is below the floor (§9.2; ROADMAP 9.3.4). The
token's chunk size is the blob's: `PutBlobOptions::chunk_size` is ignored on a resume. Each kept chunk the reader
yields is checked against the staged chunk's CRC32C; a reader that ends inside the kept run or differs there is a
caller's error (`InvalidResume`), never wrapped. A staged chunk whose read reports corruption ends the kept run there,
as a missing chunk does, so the resume does not fail with that corruption wrapped in the same token. The object stays:
staging that index conflicts when the stored bytes differ, and the upload restarts under a new id. `UploadInterrupted`
wraps a reader error, or a staging, restaging or listing error of the store, once the upload attempted a chunk write
(it may have staged none) or, on a resume, while listing and skipping the kept run, and a bind's backend error whose
outcome is known; never an unknown outcome, `BlobIdMismatch`, `BlobSizeMismatch`, a caller's error or a small blob. It is not itself
corruption (`is_corruption` is false, and `corrupt_offset` is none) even when its source is: the upload can be
resumed, and the source carries the cause. A resume that fails again returns the token of the upload it was staging:
after a restage that followed a conflict, the new one. A resume that writes no chunk its listing did not show (it may
re-stage, with the same bytes, a chunk already there, which leaves its age unchanged) copies every chunk before its
last window to a new `upload_id` and stages that last window there before binding, so its chunks are young again: the
sweep counts an upload's age from its newest chunk, and a binding after its manifest listing is not in its view
(ROADMAP 9.3.6). Only the remote layout resumes; any other store fails with `ResumeUnsupported` before reading
(ADR-0053). Chunk transfers, uploads and downloads, run with at most `parallelism` requests in flight (default 8).
**Small blobs** (ROADMAP 9.3.3). A blob of at most 64 KiB (the chunk size floor, §9.2) is buffered and hashed before
any write and stored in its blob manifest (`INLINE`, §9.1.1) at `blobs/<xx>/<id>`: one `put_if_absent`, nothing
staged, and a read is the one `get` of the manifest; the empty blob writes its plain manifest the same way. Its
`upload_id` is 0, so two writers of the same small blob at the same `chunk_size` (the inline manifest records it)
write equal bytes and both get `Created` (§10.1); at different chunk sizes the second gets `AlreadyExists` and is a
duplicate (§9.2). The
mark takes no upload id from it (§9.5). A resume stores its blob chunked even when it is at most 64 KiB and the kept run is empty: only a new
upload takes the inline path. An unknown outcome of a small blob's write is retried as the same single
object, never as a staged blob (a plain manifest with no chunk behind it).

### 9.5 Write ordering and GC
1. Write blob chunks; once every chunk write is acknowledged, write the blob manifest (binding). Durable.
2. Commit the document referencing it.
A crash between 1 and 2 leaves an **orphan blob** (harmless); a crash during 1 leaves staged chunks (harmless).
GC runs only in the writer (the process holding the container's writer lock, or the writer lease remotely, §11.3),
the same process that runs `put_blob`, and keeps a **pin set** with it:
- `put_blob` pins its `upload_id` before its first chunk write (or, on resume, before listing), and the `blob_id` it
  returns (bound or deduplicated) before it binds or looks it up; both stay pinned until the document referencing the
  blob is durable (its WAL record covered by a sync: logged `Fsync`, or followed by an `Fsync` operation or a commit,
  §8.2.1), or the caller drops the upload. A document logged `Buffered` or `Async` keeps its pins until such a sync,
  and a poisoned writer keeps its pins until it is dropped: GC deletes less, never more. A duplicate, and a
  `put(doc, blob)` given a `BlobRef`, also pin the upload the bound manifest names, after reading it; the sweep does
  not delete an upload's chunks while a pinned blob's manifest names it (ADR-0051).
  A read pins too: a `get_blob` stream pins its `blob_id` before it looks the manifest up and the upload the manifest
  names right after, until the stream is dropped, and `get_blob_range` pins the `blob_id` for the call, so a sweep
  never takes a blob mid-read (§18.10 (c)).
- Remotely (ADR-0081; not built yet, ROADMAP 12.3.8) every deletion is recorded, fenced and then done, and what it names
  is in quarantine for a while, since a `delete` given up on can land after the same bytes were stored again under the
  same id, and since another writer may have taken over: §10.4, "Deletion".
- Mark (ADR-0052): the `blob_id`s of the documents the writer's view can still show: those live in the current state
  (segments only as their committed tombstones leave them, memtables whole, replaced and deleted documents included);
  those in every older collection snapshot, memtable view or sidecar a reader of this process holds; every document of
  the obsolete segments still held (§8.5); and every put of the WAL records from the committed `wal_start` on (§8.2),
  those after `log_end` included. A `Buffered` or `Async` delete or replace is not durable: the segment still shows
  the earlier document, and the memtable still holds the new one, so the mark keeps a blob a crash would revive.
  A caller that holds a bare `Arc<Segment>` and has dropped the snapshot and the tombstones it was read with is not
  tracked. Then the pinned ids, then the upload ids their blob manifests name (none for an inline manifest; a marked
  blob whose manifest was missing is not resolved, so a later pin still makes the sweep read it), and the pinned
  upload ids. GC runs only when the writer calls `gc`, never in the background, and between writes. `persia gc <path>`
  (ROADMAP 10.4.5) is such a writer: it opens the database read-write with its pack (the writer locks of both, so it
  fails while another writer has it, and recovery runs first), runs one GC with the default rewrite ratio and
  `--grace` (24 h by default; the GC refuses one below its floor), and reports the mark, the sweep, the rewrite, the
  pack's size before and after and the reader leases (§9.3). A database without a pack has nothing to collect. It has
  the built-in analyzers only, so it opens with the **mark-only open** (ROADMAP 10.4.7, ADR-0069,
  `MarkOnlyDatabase`): the compaction-only open's recovery (§4.6, §8.6, ADR-0068; one function), in which a `text`
  field whose analyzer it lacks is indexed with a stand-in that emits no token, and whose pre-scan refuses the open
  (`AnalysisSkipped`, status 1) when the WAL from `wal_start` holds a pending record of its collection (§8.6, ROADMAP
  10.4.8): before the replay, so nothing is marked, swept or written but the container's tail repair, and the blobs
  of those records stay as they are. The application then opens the database and closes it (closing a `persia::Db`
  commits), and the command collects after it. The mark reads no term: it lists the references of the stored
  documents and of every WAL put from `wal_start` on (of collections without a skipped field only, after the
  pre-scan), and the sweep and the pack rewrite need no analyzer. The handle offers the mark, the committed
  seq and the writer proof the pack opens with, and nothing that writes a document, commits, merges, compacts or
  changes a schema. With every analyzer it is the writer's open.
- Sweep: unmarked blob manifests, then staged chunks of uploads no marked manifest names, each only once older than a
  grace period (default 24 h, and at least `2 * MAX_BIND_BUDGET`, §9.4; for staged chunks counted from the upload's
  newest chunk, so an idle upload stays
  resumable that long). Ages are objects' `last_modified` (§10.1); an object whose age is unknown is never taken
  as older than the grace period. A blob manifest is deleted before its upload's chunks, so a crash mid-sweep leaves chunks
  without a manifest, never a manifest without chunks. Checking an object against the pin set and deleting it is one
  step under the pin set's lock, so a pin taken after the mark still protects it. Remotely the sweep lists
  `blobs/<xx>/` per hex prefix and `blobs/uploads/` apart (a `list` is recursive, §10.1). An object
  is expired once `now − last_modified > grace`, and one written after `now` is young. Locally there is none (§9.3). A
  manifest kept for any reason is read, so its upload's chunks stay; an unreadable one leaves every staged chunk.
  Before deleting an upload's chunks, under the lock, the sweep checks every pinned blob's manifest (reading those it
  has not seen, including a marked blob whose manifest the mark did not resolve) and keeps the chunks one names. It ages an
  upload from its listing of `blobs/uploads/`, then, under the lock, lists that upload's chunks again
  (`blobs/uploads/<upload_id>/`) and deletes them only when that listing shows exactly the chunks of the first (each
  index, size and `last_modified`): a resume may have staged a new chunk under the upload, bound it and dropped its
  pins between the two, and without `strong_list` the first listing may have missed a fresh chunk. Any difference (a
  chunk added, gone, or of another size or age, an unknown one included) keeps the upload that round, with no retry;
  the next sweep decides again (`SweepReport::changed`, ROADMAP 9.5.10). A backend whose two listings both miss a
  just-written chunk is not covered.
  Readers in other processes are not in the writer's view. `PackStore::refresh` keeps the pack file it opened, and
  the bytes it mapped, until it is dropped; after `PackReplaced` it needs no reopen or remap of its own (ROADMAP 9.2.13).
  `ReadOnlyBlobDatabase::refresh` reopens a read-only pack at the same path on that error, and on any other pack
  error restores the documents it had, so a long-lived reader stays paired after a GC rewrite. A read-only handle, in
  another process or this one, is not in the mark. After the mark, and before the sweep, GC on the pack scans the
  reader leases (§9.3), holding the pack's writer lock. Where locks cannot be judged (asked of the pack file first),
  every lease counts live, none is opened, none is removed. Elsewhere each regular file `<id>.lease` is judged by its
  lock, never by its record, and its kind is checked again right before its open (anything but a regular file is
  skipped):
  - one the writer is granted is stale: removed with its sidecar, then unlocked, whatever its record says, unread
    (garbage, any version or length);
  - one held elsewhere is live, and its record is read (at most 4096 bytes);
  - a name gone since the listing is skipped;
  - a sidecar whose lease is gone is removed only if its lease does not exist once the sidecar's lock is granted;
  - a leases path that cannot be listed (one that is not a directory included) holds GC back;
  - an open or lock error, or a record that does not decode (torn, another version, another database or id), is live
    and unreadable.

  None of these fails GC. **GC does not sweep the pack (no rewrite, nothing dropped) while any live reader lease is
  opening, unreadable, behind the writer's committed seq, or ahead of it** (logged with its path). Only a lease open
  at exactly the committed seq lets the sweep run. Every commit, and every container compaction (§4.6 step 3), puts
  every read-only handle in another process behind until it refreshes, so a writer that deletes, commits and runs
  `gc` does not sweep while such a reader lives and has not refreshed. `GcReport::readers` reports the counts and
  whether the sweep was held back. A snapshot taken from a read-only handle and kept across its `refresh` is not
  protected: the handle's reader lease names its newer documents only, so after a GC a blob only that snapshot shows
  reads as `BlobNotFound`, never as other bytes. Remotely one that lags may find the blob of a document the writer deleted gone after the grace
  period (ROADMAP 13.2.5, which extends 13.2.4).
The grace period covers a crashed or replaced writer's uploads; the pins are what keeps a blob that a not-yet-committed
document references. A referenced blob must never be missing. `verify` (ROADMAP 9.5.3) **fails** on one: a live document,
in a segment or in a WAL record from `wal_start` on, whose `BlobRef` names a blob the store has not bound (no
manifest, or no pack at all), or whose manifest does not match it (`check_ref`), is an error that names the
collection, the document id and the `blob_id`, never a warning. By default `verify` also scans the pack: every frame's
checksum and every chunk's CRC32C, orphans included; `--quick` skips that scan, and `--deep` also re-hashes every
referenced blob against its `blob_id` (ADR-0053). It checks the local layout; the remote one is ROADMAP 13.2.6. The references checked are those
`ReadOnlyDatabase::blob_references` lists: each document of a committed segment that its committed tombstones leave
live, and every put of the WAL chunks the read-only open replayed, replaced since or not. That is a subset of the WAL
chunk frames GC's mark keeps (every WAL chunk frame, not only the ones a read-only open replayed): verify checks no
reference GC would drop. The
scan reads only the committed frames `12288..log_end` and bounds each frame's length before reading it; that bound
applies after the pack is opened. The open bounds each frame by its kind too, before reading it into memory: a
committed frame longer than any frame of its kind is corruption, and an oversize tail frame ends the roll-forward and
is truncated, never read into memory whole (only the checksum pass streams it, in bounded pieces; ROADMAP 9.2.14). An orphan chunk is one no bound blob names, counted and never
an error. `persia verify` checks the documents before it opens the pack, so a document error is reported without
opening the pack. A dangling reference found once the container's
committed seq has moved since the documents were opened is reported as "changed during verify, rerun" (exit status 1), not as damage (exit
status 3). The engine itself does not look a `BlobRef` up when
it logs or commits a document (it does not depend on `persia-blob`); the public API is what keeps references bound
(§9.6).

### 9.6 API
`put_blob(reader, &PutBlobOptions { mime, user_meta, expected_id, expected_size, chunk_size, bind_budget, resume }) -> BlobRef`,
`get_blob(blob_ref) -> Stream`, `get_blob_range(blob_ref, range)` (by reference: a read checks the manifest against it,
`check_given_ref`, and a stream reads by that manifest, looked up once), `delete` via document delete + GC.
In the embedded API, `persia::PutBlobOptions` is a builder of those seven options (`PutBlobOptions::new().mime(..)
.chunk_size(..)`; ROADMAP 10.1.15, ADR-0063 amended), checked when the blob is stored, and the token is a
`persia::ResumeToken` (its `upload_id` and `chunk_size`), which `persia::Error::resume_token()` returns for an
interrupted upload. A reference a program kept outside the database is built again with `persia::blob_ref(blob_id,
size, mime, chunk_size, user_meta)`, which checks the value rules of §9.1 (`InvalidArgument` otherwise; ROADMAP
10.1.29, ADR-0063 amended); a put checks it against the store as any reference it is given (below).
`expected_id` (optional) is checked against the computed id when the reader ends; a mismatch is
`BlobIdMismatch { expected, actual }` (a caller error, not corruption) and binds nothing (ADR-0034). Over gRPC it is
`PutBlobRequest.expected_blob_id`, an optional field (64 lowercase hex digits, as `BlobRef.blob_id`), which the
response echoes when the server checked it (§12.2; ROADMAP 13.0.7); the unary call has no expected size, since its
message is the whole blob. Over HTTP it is the `Repr-Digest: sha-256=:<base64>:` header (RFC 9530). `expected_size`
(optional, the whole blob's length in bytes) bounds the reader at one byte past it: a longer reader is
`BlobSizeMismatch { expected, actual }` at that byte (`actual` = `expected_size + 1`; a resume whose kept run is
already longer reports the kept run), before anything past the blob is staged. Otherwise `expected_id` is checked
first, then the size. Both are checked before the last window is staged and before a resume's restage. A mismatch is a
caller error, not corruption, and binds nothing. A resume needs one of the two (§9.4).
A read-only handle holds a reader lease (§9.3): `ReaderLease::take_beside(path)` (or `take_in`), then
`ReadOnlyBlobDatabase::with_lease(lease, db, path)` (or `with_lease_in`). `ReadOnlyBlobDatabase::open` does both
around its document open; `with_pack_beside` and `with_pack_in` take the lease after the given documents. `lease()`
is `None` when the directory refused writes. Errors: `OpenedBeforeLease { opened, taken }`, `LeaseElsewhere { lease,
expected }`, `LeaseContended { attempts }` when the take's 3 attempts were refused, and `NoContainerPath` when
`with_pack_in` is given documents of a container opened without a path. A container failure while taking the lease
is `Error::Database` from `ReadOnlyBlobDatabase` and `persia_blob::Error::Container` from `ReaderLease`.
Convenience: `put(doc, blob: Blob::from_path(..))` performs both steps in the right order: it logs the document only
after the blob is durable (`put_blob` returned) or, for a given `BlobRef`, pinned and found bound, at every WAL
durability (ADR-0051).

**No dangling references** (ROADMAP 9.5.6). The engine's `Document::set_blob_ref` takes any `BlobRef`, and
`persia-engine` commits it without looking it up (§9.5), so a reference with no bytes behind it can be committed
below the public API. The public embedded API (M10, `persia`) re-exports `Document` with its `set_blob_ref`, but
never logs a reference it has not checked: `put(doc)` of a document that carries one is `put(doc,
Blob::Stored(reference))` (ADR-0063 item 5), and in Rust `put(doc, blob)` is `Collection::put_with_blob`. A document
gets a blob only through `put(doc, blob)`, where `blob` is either bytes to store (`Blob::from_path`, `Blob::from_reader`),
which `put` stores first (§9.5), or a `BlobRef` that this database's `put_blob` returned, which `put` checks is bound
in this database's store (and pinned, §9.5) before it logs the document; a `BlobRef` it does not find is an error
and logs nothing. The server and the SDKs (ROADMAP 13.0, M14) go through the same calls, and so does `persia import` (§8.6),
which stops at a line whose reference this database's store does not hold, naming the line and the `blob_id`: a dump
carries references, not blob bytes, so it imports with its blobs only into the database it came from, or a copy with
its pack (§4.8), until `dump documents` exports blobs (ROADMAP 10.4.6). A dangling reference that reaches a
database anyway (written below the public API, or by copying only the container, §4.8) is reported by `verify`
(§9.5), and `get_blob` fails for it.

**A caller's reference that does not match its blob** (ROADMAP 10.1.33). The rule: a reference the caller passes is
input; a stored reference that disagrees with its manifest is damage. A `BlobRef` given to `put(doc, blob)`, to
`get_blob` or to `get_blob_range` whose `blob_id` this store has bound, but whose `size` or `chunk_size` is not the
bound manifest's, is refused (a put logs nothing, as for a reference it does not find). It is the caller's error,
not corruption (a caller builds any reference, with `persia::blob_ref`, and the same `blob_id` can hold another chunk
size in another database):
`BlobManifest::check_given_ref` reports `persia_blob::Error::BlobRefMismatch { blob_id, field, given, stored }` (the
first of the size and the chunk size that differs), `ErrorCode::InvalidArgument` in the embedded API, and `persia
import` exits 1 at its line (§8.6). The call site decides, never an error's text: `check_ref`, which reports the
same mismatch as corruption, is used only where the reference is read out of stored data, by `verify` (a document of
a segment or a WAL record: a dangling reference, §9.5). On every path a manifest bound under the id that names
another blob is corruption, and so is any stored damage a put or a read reaches (a damaged blob manifest frame,
`ErrorCode::Corrupt`).

---

## 10. Storage abstraction and cloud backends

### 10.1 Trait
```rust
pub trait Storage: Send + Sync {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource>;
    fn get(&self, key: &Key) -> Result<Bytes>;
    fn put(&self, key: &Key, data: Bytes) -> Result<()>;                 // atomic visibility
    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome>; // commit primitive
    fn get_versioned(&self, key: &Key) -> Result<(Bytes, ObjectVersion)>;  // provided: `Unsupported`
    fn put_if_version(&self, key: &Key, data: Bytes, expected: &ObjectVersion) -> Result<ObjectVersion>; // provided too
    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>>;
    fn delete(&self, key: &Key) -> Result<()>;
    fn capabilities(&self) -> Capabilities; // conditional_put, compare_and_swap, strong_list, append
    fn unsupported_reason(&self, op: Op) -> Cow<'static, str>; // provided: why `op` would be `Unsupported`
}
```
A **container adapter** implements the local single-file layout (SPEC §4) on top of the filesystem and
presents the same logical objects to the engine. A container stores no names, so the names come from the committed
manifest and superblock (ROADMAP 6.3.6, ADR-0029), with the keys of the remote layout (§10.4):
`manifests/<seq:020>.mf` is the committed Manifest frame, `segments/<collection>/<segment_id>.seg` and
`tombstones/<collection>/<segment_id>.<version>.tomb` the frames the manifest locates (`segment_id` as 32 lowercase hex
digits), `wal/<frame_seq:020>.wal` the `WalChunk` frames of `wal_start..log_end`. The view is read-only: a commit
appends frames and writes a slot (§4.5), which no `put` or `put_if_absent` of one object expresses, so writes are
`Unsupported` and it claims no capability. Every read checks that the frame is of the kind and length the location
gives and lies below `log_end` (§8.7.1); anything else is `Corrupt`. A segment's frame is read by ranges: its header is
checked against the manifest entry, and each range read is covered by an inner checksum of the segment (§8.7.1,
ADR-0073); the whole frame is read and validated by verification.

**Keys.** A `Key` is UTF-8, 1–1024 bytes (the S3/GCS limit), made of `/`-separated segments. Every segment is
non-empty (so no leading, trailing or doubled `/`) and is not `.` or `..`; no character is a control character
(U+0000–U+001F, U+007F), `\` or `:` (a Windows drive or alternate data stream). Keys are validated on construction,
so no key can name a parent directory, an absolute path or a drive. Filesystem-specific limits are the local
backend's job (§10.1.1): a segment whose file name is over 255 bytes, and on Windows a file name that is reserved
(`con`, `nul`, …) or ends in `.`, are rejected there as `InvalidInput`. A `KeyPrefix` follows the same rules
except that it may be empty and may end with `/` (its last segment is incomplete, so it may also be `.` or `..`); it
matches keys by plain byte prefix, as in S3. A backend never resolves a prefix as a path: it lists the directory
part (up to the last `/`) and filters names by the rest.
Keys form a flat namespace, as in S3: `a` and `a/b` may both exist. A backend on a hierarchical store (the local
filesystem) must store both, by encoding names so that an object never collides with a directory (§10.1.1). Keys
are opaque bytes to a backend: it returns them exactly as written (no Unicode normalization, such as macOS NFD file
names, and no case folding).

**Semantics.**
- `get` / `get_range` of a missing key: `NotFound`. `get_range` returns a `ByteSource` whose base offset is
  `range.start` (SPEC §4.1: decoders report absolute offsets) and holds exactly `range.end - range.start` bytes.
  An inverted range is a caller error; a range that extends past the object's end, or a backend returning a
  different length than requested, is `ShortRead`, which is corruption: offsets come from committed metadata.
  A transfer the backend knows was cut off (connection dropped, body shorter than its `Content-Length`) is
  `Transient`, detected before the length check.
- `put` replaces the object; readers see the old or the new bytes, never a mix. An acknowledged `put` or
  `put_if_absent` is durable: it survives a crash of the process or the machine (the local backend fsyncs the file
  and its directory before returning, §10.1.1).
- `put_if_absent` returns `Created` or `AlreadyExists`, atomically. A backend without `conditional_put` returns
  `Unsupported` instead of emulating it with a racy check. **`AlreadyExists` is ambiguous**: an attempt that failed
  may have been applied (including a retry inside the backend's SDK, invisible to Persia), so the object found may be
  this writer's own. The backend resolves it before answering: on every `AlreadyExists` it reads the object and
  returns `Created` if the bytes equal `data`, `AlreadyExists` otherwise (manifests embed their writer's fence token,
  SPEC §11.3, so two writers never produce equal container manifests; equal blob manifests, such as two writers'
  inline small blob, §9.4, resolving to `Created` for both is intended: they bind the same bytes). It never reports an unresolved `AlreadyExists`, which the
  commit protocol (§10.4) would take as a lost commit. An **error** from `put_if_absent` (retries exhausted) leaves
  the outcome unknown: the write may have been applied.
- `put_if_version` replaces the object only while its version is `expected`, atomically, and returns the new one: the
  compare-and-swap of the writer lease (§11.3, ADR-0083), and of nothing else. `get_versioned` reads the first version. A
  version is opaque (an `ETag`, GCS's generation). It never creates: without an object it is `NotFound`. A backend
  without `compare_and_swap` (the local directory) returns `Unsupported` for both. Another version is as ambiguous as
  `AlreadyExists`: the backend reads the object back, and with the bytes of `data` there the swap is this caller's own
  and succeeded; with others it is `Conflict`; with the expected version still there nothing happened, and it is
  `Transient`. So the caller's bytes must be its own and never repeat. Any other error leaves the outcome unknown.
- `list` returns every object whose key starts with the prefix, sorted by key bytes. Without `strong_list` a
  just-written object may be missing from it. Names under the prefix that are not valid keys were not written by
  Persia (e.g. a shared bucket) and are skipped. Each `ObjectMeta` holds `key`, `size` and
  `last_modified: Option<SystemTime>`: when the object's current bytes were written, by the backend's clock (memory:
  its injectable clock; local: the file's modification time; object stores: `Last-Modified`). A `put_if_absent` that
  finds equal bytes does not change it. `None` means the backend cannot tell (the container adapter, a simulated file
  system without a clock: `SimFs::with_clock` stamps files at creation, write and length change, and a crash keeps the
  stamp); a sweep never takes an unknown age for an expired one (§9.5).
- `delete` of a missing key succeeds (idempotent).

**Errors.** Every error has one kind: `NotFound`, `Conflict` (a compare-and-swap update lost a race, e.g. renewing
the writer lease, SPEC §11.3: `put_if_version` returns it; `put_if_absent` reports `AlreadyExists` instead), `Transient` (throttling, timeouts, 5xx, and a conditional write that conflicts with one still in flight,
e.g. S3's 409 `ConditionalRequestConflict`: the operation may succeed if repeated), `Corrupt` (stored bytes violate
the format, incl. `ShortRead`), `Io` (an I/O failure), `InvalidInput` (bad key or range), `Unsupported`
(missing capability; the error carries a reason in the backend's words, which `unsupported_reason` gives without a
request) and `Denied` (an object store refused the credentials, ROADMAP 12.1.7; a local file's permission error stays
`Io`). The kinds are `#[non_exhaustive]`: a layer that maps them has a wildcard arm, and a test over `ErrorKind::ALL`.
Only `Transient` is retryable; backends classify their native errors into it, so callers never inspect
backend-specific errors.

**Retries.** Backends retry `Transient` errors with a shared policy: at most `max_attempts` attempts (default 5),
waiting before retry `n` (from 0) a uniformly random duration in `0..=min(max_delay, base_delay·2ⁿ)` ("full
jitter"; defaults 50 ms and 5 s). Sleeping goes through an injectable clock and the randomness through a seeded
generator, so tests are deterministic. `put_if_absent` is the exception to blind retries: see its ambiguity rule
above.
A backend may also bound a call's retries by a **request budget** (ROADMAP 12.1.5; `RetryPolicy::run_within`): one
deadline per `Storage` call, counted from the call's start on the clock's monotonic time (`Clock::monotonic`, which a
change of the wall clock does not move) and shared by every retry loop the call runs (a `get_range` that also asks
the object's size; a `put_if_absent` attempt reads the object back within itself). A retry starts only if its delay
ends within the deadline; otherwise the call fails with the last error as it is (`Transient`). The first attempt
always runs and an attempt in progress is never cut: a stalled transfer is the idle timeout's (§10.1.2). The budget
bounds retries, not a call: a call can last its budget plus the attempt in flight of each retry loop it runs (a
`get_range` whose range is refused also asks the size, whose first attempt always runs; one `put_if_absent` attempt
is the create and its read-back). It is unlimited unless set (a budget whose deadline the clock cannot represent
counts as unset), so `max_attempts` is the bound; `persia-cloud` takes it as `CloudOptions::request_budget`.

**Tracing** (ROADMAP 12.1.5). `TracedStorage` wraps any `Storage` and states each call as one `debug` event (target
`persia_storage::traced`): the operation, the key or prefix, the range, the bytes read or written or the objects
listed, the outcome (`ok`, `created` or `already_exists`, or the error's kind and its top-level message) and the time the call took on the wrapper's
clock. It forwards every call and the capabilities unchanged, starts no thread and keeps no state but its clock. The
retry loop states each retry as a `debug` event (target `persia_storage::retry`: the operation, the key or prefix,
the retry's number, its delay and the error's kind), and a loop its request budget ended as one more. No event holds
a URL, an endpoint, a bucket, a query string, a header, a credential, a response body or an error's causes (a
library's error can hold a request's URL): an error is its kind and top-level message only. Keys and prefixes are
recorded: they name collections and blob ids, so a host that must not log them filters these targets out. Where a
store gets the wrapper is decided where stores are opened (ROADMAP 12.1.13, 12.3).

### 10.1.1 Local backend layout (object-per-file, ADR-0012)
`file:///…` stores each object as one file under a root directory. A key `s1/s2/…/sn` is the file
`<root>/d(s1)/d(s2)/…/f(sn)`, where `f(s)` is the **encoded** segment and `d(s) = f(s) + "@"` names a directory:
- **Encoding.** Bytes `a`–`z`, `0`–`9`, `.`, `_` and `-` stand for themselves; every other byte of the segment's
  UTF-8 (uppercase letters, space, `%`, `@`, non-ASCII, …) is `%` followed by two **uppercase** hex digits
  (`É` → `%C3%89`, `A` → `%41`). File names are therefore ASCII, so a normalizing filesystem (HFS+ stores NFD) has
  nothing to rewrite, and they stay distinct under case folding (NTFS, APFS): outside an escape no letter is
  uppercase, inside one none is lowercase. A name is decoded only if it is canonical (re-encoding the decoded segment
  gives the name back) and the result is valid UTF-8; any other name was not written by Persia and is skipped.
- **Objects never collide with directories.** A directory name ends with `@`, which an encoded segment never
  contains, so the object `a` (file `a`) and the objects under `a/` (directory `a@`) coexist.
- **Limits.** A file name `f(s)` or `d(s)` over 255 bytes is `InvalidInput` (the common filesystem limit), so a
  segment of plain characters is at most 255 bytes as the last segment and 254 bytes before a `/`. On Windows a name
  that is reserved (`con`, `prn`, `aux`, `nul`, `com1`–`com9`, `lpt1`–`lpt9`, alone or before a `.`, ignoring case)
  or that ends in `.` is `InvalidInput` too. On Unix, so is an object whose file path, or the path of its temporary
  file (below), is longer than `PATH_MAX` allows (4095 bytes on Linux, 1023 on macOS and the BSDs): it depends on the
  root's path, and on macOS and the BSDs even the longest key (§10.1) exceeds it under any root. The root's path is
  measured as given (made absolute, symbolic links not resolved); a root behind a symbolic link whose target path is
  longer can still fail with an I/O error instead.
- **Temporary files** are named `@tmp.<nonce>.<n>` (a random per-process nonce in hex and a counter); they start with
  `@`, so they never decode, live in the directory of the object they become, and are skipped by `list`. A crash may
  leave one behind; it holds no acknowledged data. A `put` holds an exclusive lock on its temporary file (Unix
  `flock`) from just after creating it until the name is gone, and after locking checks that the name still names
  its file, taking another name if not (removing its file first if another handle holds the lock: a listing).
  `sweep_temporaries` removes, only on request (never at `open`), every temporary file whose lock it can take, while
  holding it; on Windows, where files are not locked, it removes none unless forced (ADR-0019, ROADMAP 2.3.8;
  `persia store sweep`). A lock counts only on a local disk file system: where `flock` is emulated with per-process
  locks (Linux NFS, some FUSE mounts), a lock taken may be a writer's of the same process, so the file's use is
  unknown and only a forced sweep removes it (ADR-0019 decision 6). A listing or sweep that took the lock of a file it
  keeps unlocks it before closing it: a child forked meanwhile holds a copy of the descriptor until its `exec`, and
  would keep the lock past the close (§4.5.1; ADR-0019 decision 7). So does a `put` or `put_if_absent` that fails and
  cannot remove its temporary file; one whose temporary name is gone (renamed, linked and removed) leaves the lock to
  the close, since nothing locks an object file (objects are used only through the store: opening one in place, e.g.
  as a container, which locks its file, is outside the contract).
- **Writes.** `put` writes a temporary file, fsyncs it, renames it over the object and fsyncs the directory.
  `put_if_absent` does the same but hard-links the temporary file to the object name instead of renaming (link fails
  if the name exists, atomically), then removes the temporary file and fsyncs the directory, whatever the outcome
  (an object found may not be synced yet); `AlreadyExists` is resolved as in §10.1. A filesystem without hard links
  therefore cannot run `put_if_absent` (`Io` error). Before writing into a directory for the first time, a store
  creates the missing directories and fsyncs the parent of each one on the path, so an acknowledged object is never
  lost with a directory entry another writer has not synced yet; a name on the path that exists but is not a real
  directory (a file, a symbolic link) is an `Io` error. `open` does the same for the root's missing ancestors and
  the root's own entry; ancestors that already existed are taken as durable. `delete` removes the file and fsyncs its
  directory (an object behind a symbolic link or a file on the path does not exist, so `delete` succeeds without
  touching it); directories are never removed by Persia, so a concurrent `put` never finds its directory gone. A
  directory removed by someone else is created again by the next write into it.
  Directory syncs work on Unix and Windows alike (§4.5.2, ADR-0016).
- **Reads** open the file (a rename never changes an open file, so a read sees one version); on Windows an open
  that a concurrent `put` is replacing can briefly fail with `ERROR_ACCESS_DENIED` (the replaced file is pending
  deletion), and is retried. Reads use positioned reads (`pread`); `get_range` checks the range against the file length first, so a range past the end is
  `ShortRead` without reading it, as is a file found shorter while reading. An entry `list` would skip (a symbolic
  link, also one on the path, a FIFO, a file where a directory of the path should be) reads as `NotFound`. `list` lists the directory named
  by the prefix's directory part (missing, a file or a symbolic link: nothing matches; a missing root is `Io`, so an
  unmounted store never looks empty), keeps the decodable names whose decoded segment starts
  with the prefix's last part, descends into every matching directory, and sorts the keys by bytes. Symbolic links
  and other non-regular entries are skipped. The root's contents are otherwise trusted: another program changing
  files under it is outside this contract.

### 10.1.2 Cloud backends (`persia-cloud`, ADR-0078)
`persia_cloud::CloudStorage` implements `Storage` over S3, GCS and Azure Blob Storage (ROADMAP 12.1.1). It is opened
from a `CloudUrl` (§10.2) and `CloudOptions`; its API names no type of the libraries it is built on (object_store,
tokio, reqwest, rustls). No embedded crate depends on it yet: how `persia` opens a database on it is ROADMAP 12.1.13
(with 12.3 and 12.5), so `Db::open("s3://…")` is still `Unsupported` (§10.2).
- **Objects.** A key `k` is the object `<prefix>/k` in the URL's bucket (or account and container), or `k` when the
  URL has no prefix, with its text unchanged: a `Key` (§10.1) has no character the providers' object names refuse.
  An object name is at most 1024 bytes (S3 and GCS; Azure's 1024 characters are no fewer), so under a prefix a key
  whose name would be longer is refused before any request (`InvalidKey`, defect `ObjectNameTooLong`). Azure also
  caps a blob name at 254 `/`-separated parts, which the remote layout (§10.4) never comes near; a longer name is
  refused by the provider (`Io`).
  `list` lists the objects under the directory part of `<prefix>/<list prefix>` (up to its last `/`) and keeps the
  names that start with the whole of it, so a prefix matches by plain bytes as §10.1 says; a name outside the URL's
  prefix, or not a valid key once the prefix is taken off, is skipped. Such a name's entry is cut out of the
  provider's answer before the library parses it (ROADMAP 12.1.18): the library fails a whole listing for a name it
  refuses (an empty or `.` segment, a control character) and drops a `/` at a name's end (a console's folder marker).
  Azure's percent-encoded names (`Encoded="true"`, for a character XML cannot hold) are decoded there too. An answer
  that is not a listing's XML is left as it is, and fails the call; one with a comment or a CDATA section, which no
  provider writes, is left to the library too. `get_range` checks that the
  store returned exactly the bytes asked for (`ShortRead` otherwise, §10.1; a response that ignores the range is
  `Io`); `delete` of a missing object succeeds. S3 and GCS delete with one request per key, never their bulk calls;
  Azure's library deletes through Blob Batch, which reports a failed key inside a successful response, so a busy
  provider's failure there is `Io`, not retried, and so is a refusal of that one key (ROADMAP 12.1.17).
- **Threads.** Each store owns one runtime, built, driven and dropped only on its own thread (`persia-cloud-io`, its
  name resolution, and the EKS token file's read (§10.3), on at most 2 threads named `persia-cloud-blocking`). A name
  resolution or a file read blocked in the operating system can outlive a drop on its `persia-cloud-blocking` thread,
  which holds no store (ROADMAP 12.1.21). A call is queued to it and waited for on the
  caller's thread, which never runs the runtime itself, so a call from inside another runtime's task does not panic
  (it blocks that thread as local file I/O does). If the thread has stopped, or the store is used in a child after
  `fork`, the call fails at once (`Io`), never hangs. Dropping a store stops its thread and waits for it up to 5 s,
  then leaves it to end alone and logs an error; it never panics.
- **Retries.** Persia's HTTP client and the library under it make one attempt per request (their own retries are off),
  and the store retries `Transient` failures with the shared policy of §10.1 (`CloudOptions::retry`, its clock and its
  seeded jitter, and the request budget `CloudOptions::request_budget`, unlimited unless set), so no retry happens
  outside that policy, except the HTTP stack's resend of a request it never
  sent (a pooled connection it saw closed first), which cannot have been applied. A request written to a pooled
  connection the server closed before the stack noticed is not resent there: it fails `Transient`, unapplied, and
  the policy retries it; pooled connections idle for 15 s are dropped, below the providers' own idle closes, to make
  that rare. One attempt can still be applied and reported as failed: the ambiguity rule of `put_if_absent` (§10.1)
  is unchanged, and an `AlreadyExists` is read back before it is reported. Redirects are not followed and no
  `Referer` is sent (ROADMAP 12.1.26): a 3xx response is `Io`, so no request, its signature or a SAS query included,
  reaches another host than the endpoint.
- **Timeouts** (ROADMAP 12.1.5): `CloudOptions::connect_timeout`, default 5 s, and `CloudOptions::idle_timeout`,
  default 30 s, each from 1 ms to 1 h (another value fails the open, `OpenError::InvalidOption`, naming the option).
  - A connection must be open within the connect timeout, its name resolution, TLS handshake and proxy tunnel
    included, and never later than the idle timeout: the bound is the smaller of the two. The credential clients that
    read the instance metadata endpoints (AWS IMDS, the GCE metadata server, Azure IMDS) ask for 1 s and get the
    smaller of 1 s and the connect timeout, so a machine off the cloud fails fast; every other connection (the
    store's, and the container, STS and OAuth credential clients) gets the connect timeout.
  - Once it has started, a request fails `Transient` when it makes no **progress** for the idle timeout, in either
    direction: progress is the HTTP stack taking the next piece (at most 64 KiB) of the request body, the response
    headers arriving, or a piece of the response body arriving. No limit applies to a whole request: a transfer that
    keeps moving is never cut off, whatever its length or speed. One exception: each request of `get_versioned` and
    `put_if_version` fails `Transient` after 5 s as a whole, and the call is retried for 10 s at most (less with a
    smaller request budget), so it returns within about 20 s: they carry the 52 bytes of the writer lease, whose holder
    must hear of an unanswered renewal while there is time to repeat it (§11.3).
  - Progress is counted where the HTTP stack takes the body, so after the last piece is taken up to about 0.5 MiB
    (the HTTP and TLS buffers) plus the operating system's send buffer must reach the server, and its answer begin,
    within one idle timeout: at the default, an upload slower than about 16 KiB/s can fail at its end.
  - On Linux a connection also sets `TCP_USER_TIMEOUT` to the idle timeout (data sent and unacknowledged that long
    closes it) and TCP keepalive (15 s idle, 15 s interval, 3 probes).
  - A timeout closes the connection; the attempt is `Transient` and the policy retries it, an upload from its start.
- **TLS** is rustls with the platform's certificate verifier, on the ring provider, which a store installs as the
  process's default rustls provider when none is installed (a provider the process installed first is used instead,
  and a later `install_default` elsewhere in the process returns an error). `http://` endpoints are refused
  unless the options allow them (an emulator), except the endpoints the libraries read credentials from: the instance
  metadata endpoints, ECS's `169.254.170.2`, a container full URI on a host §10.3 allows, and Azure's identity
  endpoint.
- **Errors**, mapped from the library's: a missing object is `NotFound` (a 404 to a read or a delete); a 5xx other than 501, a 429, a 408, a
  timeout (connect or idle), a connection or transfer failure and a response the HTTP stack cannot parse are
  `Transient`; a 501 to a conditional create or update is `Unsupported` (the endpoint does not implement it; ROADMAP
  12.1.4, 13.1.1);
  any other 501, and a 3xx (redirects are not followed: S3's answer to a bucket in another region than the store's is
  one), are `Io`, not retried; a 409 on a plain `put` is `Transient`; a conditional create that finds the object (a
  412 or a 409, and a 304, which GCS and Azure send, from any provider: the read-back decides) is `AlreadyExists`
  (then resolved, §10.1), and one whose read-back finds no object is `Transient` (it conflicted with a write in
  flight, S3's 409 `ConditionalRequestConflict`), so no response body is parsed for it; the same answers to a
  conditional update are resolved by its read-back: the caller's bytes mean it was made, the expected version still in
  place is `Transient`, any other is `Conflict`, and no object is `NotFound`; 401 and 403 are
  `Denied`, not retried (ROADMAP 12.1.7), from the endpoints credentials come from too. The status decides, so S3's 403
  for a missing object, which it gives a caller without `s3:ListBucket`, and for an archived one are `Denied`, and its
  400 `ExpiredToken` is `Io` (ROADMAP 12.1.37); anything else is `Io`. An error's text and causes never
  hold a response body, a request URL, a header or a credential: a cloud error is described by its operation, its
  key, the HTTP status and, for a request that got no response, the transport cause (connect, timeout, interrupted,
  with the operating system's error kind); the library's error is read to classify it, then dropped. The provider's
  error code (the body's first `<Code>`) joins the status when it is one Persia lists (ROADMAP 12.1.6); of a code it
  does not list the error says only that there was one.
- **A missing bucket** or container (ROADMAP 12.1.6) is `Io` for every call, naming the bucket, not retried: never
  `NotFound`, an empty listing or a delete's success, as a missing root is locally (§10.1.1). A 404 with the code
  `NoSuchBucket` (S3, GCS) or `ContainerNotFound` (Azure) is one. A 404 to a write or a listing is one too when it has
  no code Persia knows, since neither needs an object; the error then says the bucket may not exist. A read or a delete
  answered without a code is a missing object: an endpoint that names none there (fake-gcs-server) cannot be told apart.
  Answered with a code Persia does not know, it is `Io`: the server gave a reason, and not that the object is missing. A
  404 with a code about something else (Azure's `ResourceNotFound`, for a request without credentials) is `Io` for
  every call. Two answers have no body to read: a HEAD's (an empty range asks the object's size), and Azure's Blob
  Batch, whose library keeps no code; after a 404 from either, one read of the object's first byte asks for the code. A
  read refused there is `Denied`, so deleting a missing blob on Azure needs the read permission too.
- **A request given up on** (a timeout, a lost connection) can still reach the provider and be applied later, after its
  call was retried and returned, and after calls made since. A late create is refused only when its key exists by then. So a
  late `put` can undo a newer one, a late create can bring back a deleted object, and a create that failed for its
  caller can succeed after the caller read the key and found nothing: that read does not settle a commit (§10.4, step 2).
  And a late `delete` removes an object created again under its key. Each was seen on the three emulators with a relay
  that holds a request (`tests/emulators/late.rs`). The rules against it are ADR-0081's: §10.4 (the
  commit and deletion) and §11.3 (the lease).
- **Capabilities.** `conditional_put` for the providers' own endpoints (unless `CloudOptions::conditional_put(false)`).
  With an overridden endpoint a store that ignores `If-None-Match` would let two writers both see `Created`, so it is
  claimed only when `CloudOptions::conditional_put(true)` says the endpoint honours it. That claim is trusted: nothing
  tells a store that ignores the condition from one that honours it on a single create, so claiming it for such a
  store can let two writers both see `Created` (§10.4). Without the capability `put_if_absent` is `Unsupported` before
  any request, and so is one the endpoint answers with a 501, which also withdraws the capability for the store's
  life: `capabilities()` says what a caller can count on from then on. A `warn` event (target `persia_cloud`), once per
  store, names the provider and the option, and so does the reason of the error (`unsupported_reason`, §10.1; ROADMAP
  12.1.7), which persia-blob's `ConditionalPutUnsupported` carries on. Decided, not yet built (ROADMAP 12.1.29): with
  the option unset on an overridden endpoint, a writer's open probes it (two conditional creates of one `probes/<32 hex digits>` object with
  different bytes, then its delete; the capability is claimed when the second create is refused); a read-only open
  never probes, and an explicit setting is never probed. `strong_list`: yes (S3, GCS and Azure list read-after-write).
  `append`: no. `compare_and_swap` (ADR-0083): `If-Match` with the `ETag` on S3 and Azure, the generation on GCS. It is
  claimed by the same rule under an option of its own, `CloudOptions::compare_and_swap`, since an endpoint can honour
  one condition and ignore the other; its warning, its reason and its 501 are its own too. A false claim lets two
  writers take the same fence token, and then each can lose what the other commits (§11.3).
- **Secrets** (SPEC §17). An explicit credential, a proxy's user information and every value of the store's
  environment (§10.3) are kept out of every `Debug`, `Display`, error and `tracing` event of `persia-cloud`:
  `CloudOptions`' and `CloudStorage`'s `Debug` show the credential's kind, the names of the environment's variables,
  and an endpoint or a proxy without its user information, query or fragment. An endpoint (and a container, STS or
  metadata endpoint from the environment) with user information, a query or a fragment fails the open. Credentials are
  not wiped from memory: the provider library keeps its own copies.
- **What a store reads from its machine** is §10.3's.
- **What the emulators show** (ROADMAP 12.2.4). CI runs the conformance suite of §10.1 against MinIO, Azurite and
  fake-gcs-server on every pull request, with listings over their real continuation tokens, their missing buckets and
  names that are no keys. MinIO and Azurite honour the conditional create Persia sends (`If-None-Match: *`) and its
  conditional update (`If-Match`): of the writers of one key, one wins. Three limits are the servers' own:
  - MinIO does not list a key under another key's name (`a/b` while `a` exists), against §10.1's flat namespace,
    though it reads it. No key of the remote layout (§10.4) is under another, so nothing Persia writes is hidden.
  - fake-gcs-server takes no upload of GCS's XML API, which Persia sends. The tests translate an upload to its JSON
    API, so they show what Persia makes of the answers, not that GCS honours `x-goog-if-generation-match`.
  - It names no code for a missing bucket.

  **Unverified, since only a real provider shows it** (ROADMAP 12.2.5): GCS honouring that header; S3's 409
  `ConditionalRequestConflict`; the providers' own answers for a missing bucket, Azure's batch included; when they close
  an idle connection; workload and managed identity.
- **Decided, not yet built**: the AWS shared config and credentials files (ROADMAP 12.1.8).

### 10.2 URL schemes
`persia::open("app.persia")`, `file:///…`, `s3://bucket/prefix`, `gs://bucket/prefix`, `az://account/container/prefix`,
`memory://`. Scheme selects the backend. **Zero Persia-specific configuration** is required when the ambient environment
provides credentials.

**Before M12** (ROADMAP 10.1.1, ADR-0063) `persia::Db::open` accepts a path and `file://`. A `file://` URL has an
empty host or `localhost` (any case) and an absolute path, percent-encoded: `%XX` is the byte it names, on Unix
any byte but NUL, elsewhere the decoded bytes must be UTF-8 and `/C:/dir` is `C:/dir` on Windows. A host, a
port, a query, a fragment, or a `%` not followed by two hex digits is an invalid argument: nothing is guessed.
Every other scheme is *unsupported* (`PERSIA_UNSUPPORTED`, naming the scheme): `s3://`, `gs://`, `az://` and
`memory://` until their backends exist, and any scheme this build has no backend for. Only malformed input (an
empty location, a malformed `file://` URL, a malformed cloud URL, below) is an invalid argument. Schemes compare without case. The parser is written by
hand: no URL crate is a dependency.

**Cloud URLs** (ROADMAP 12.1.2; `persia_storage::CloudUrl`) are parsed before any backend is chosen, with no network,
environment or credentials, so a malformed one is an invalid argument whether or not this build has its backend:
- `s3://bucket[/prefix]`, `gs://bucket[/prefix]`, `az://account/container[/prefix]`. The scheme has no case; nothing
  else is folded. No user, port, query or fragment: a `?` or `#` anywhere is refused (`%3F`, `%23` in the prefix),
  since dropping it would open another location than the text says. Region, endpoint and credentials are options
  (§10.3), never part of the URL.
- **Names** follow the provider's rules that their text shows. S3 bucket: 3–63 characters of lowercase letters,
  digits, `.` and `-`, starting and ending with a letter or digit, no `..`, not four dot-separated numbers (an IPv4
  address). GCS bucket: lowercase letters, digits, `-`, `_` and `.`, starting and ending with a letter or digit,
  3–63 characters, or up to 222 when dotted with every dot-separated part 1–63, not an IPv4 address. Azure account:
  3–24 lowercase letters and digits. Azure container: 3–63 lowercase letters, digits and `-`, starting and ending
  with a letter or digit, no `--` (so `$root` and `$web` are not database roots). Reserved names that only the
  provider knows (S3's `xn--` prefix, GCS's `goog`) are left to the provider: a suffix such as S3's `--x-s3` names a
  bucket that exists (a directory bucket). The S3 rule is today's: a legacy us-east-1 bucket named before March 2018
  (uppercase letters, `_`, up to 255 characters) and a bucket of an S3-compatible store with relaxed names cannot be
  opened yet (ROADMAP 12.1.19).
- **The prefix** is the root of the remote layout (§10.4): percent-decoded once (`%XX` is the byte it names; a `%`
  not followed by two hex digits is invalid, and the result must be UTF-8), one trailing `/` dropped, then empty
  (the bucket's root) or a valid `Key` (§10.1: no empty, `.` or `..` segment, no control character, `\` or `:`, at
  most 1024 bytes). An encoded `/` is a separator once decoded. Where the layout's keys under a long prefix would
  pass 1024 bytes is the remote layout's check (ROADMAP 12.3.1), not the URL's.
- A URL that parses has one **canonical text**: the scheme in lowercase, the names, and the prefix with every byte but
  ASCII letters, digits, `-`, `.`, `_`, `~` and `/` percent-encoded in uppercase hex; it parses back to the same URL.
- `memory://` has no form yet: it is unsupported whatever follows it.
- A refused URL is quoted in the error with its user information, and everything from its first `?` or `#` after it,
  replaced by `<redacted>`: either can hold a credential (a SAS token is a query). The user information is everything
  before the last `@` anywhere in the text, since a password can hold a `/`, a `?` or a `#`; a prefix or a query with
  an `@` is redacted with it, an over-redaction, never a leak. A name the error quotes is `<redacted>` too when the
  text has an `@`.

### 10.3 Credentials
Use each provider's standard chain: env vars, shared config files, IMDS / IRSA / Workload Identity / managed identity.
Explicit options are overrides, not requirements. Endpoint override supported (MinIO, fake-gcs, Azurite).

In `persia-cloud` (§10.1.2, ROADMAP 12.1.3):
- **The environment.** A store reads its configuration from an `Environment`: by default a snapshot of the process
  environment taken when the store is opened, or the one `CloudOptions::environment` gives (a test passes
  `Environment::empty()` with its own variables). Persia reads only the variables listed here from it, never from the
  process, and gives what it found to the provider's library as explicit settings, so the library's own readers of
  the environment are never used; the reads the libraries still make themselves are listed under "Read by the
  libraries". A variable set to the empty string is unset. On Windows, names compare without ASCII case. A value that
  must be text and is not UTF-8 fails the open, naming the variable. A file a variable names (a token file, a
  credentials file) is read when the library reads it: the GCS credentials file when the store is opened, a token file
  when a credential is first needed.
- **Explicit credentials** (`CloudOptions::credentials`) replace the provider's chain: an AWS access key with its
  secret and an optional session token; a GCS service-account key, or a credentials file (a service account's or
  gcloud's authorized user's); an Azure account key, SAS token, client secret (tenant, client, secret) or managed
  identity (optionally a user-assigned one's client id). Credentials of another provider than the URL's fail the
  open (`OpenError::Credentials`), and so does a session token on credentials other than an AWS key. The endpoints
  explicit credentials use still come from the environment (`AZURE_AUTHORITY_HOST`, `IDENTITY_ENDPOINT`). No
  credential runs a process: the Azure CLI's is never used, whatever the environment says.
- **S3**, the first step that applies:
  1. explicit credentials;
  2. `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, with `AWS_SESSION_TOKEN` if set (one of the pair without the
     other fails the open, naming the missing one);
  3. web identity (IRSA): `AWS_WEB_IDENTITY_TOKEN_FILE` and `AWS_ROLE_ARN`, with `AWS_ROLE_SESSION_NAME`, at the STS
     endpoint `AWS_ENDPOINT_URL_STS` names (HTTPS only) or the region's;
  4. an ECS task role: `AWS_CONTAINER_CREDENTIALS_RELATIVE_URI`, at `http://169.254.170.2` (a path that starts with
     `/`, without `@` or `\`, so it cannot move the host);
  5. EKS Pod Identity or another container endpoint: `AWS_CONTAINER_CREDENTIALS_FULL_URI` with
     `AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE`, over `https://` to any host, over `http://` only to an IP address in
     loopback, `169.254.170.2`, `169.254.170.23`, `fd00:ec2::23`, or `localhost` (no name is resolved at open);
  6. the instance metadata (IMDSv2) at `AWS_EC2_METADATA_SERVICE_ENDPOINT`, or `http://169.254.169.254`.

  Refused, the open failing with the variable named, only where the chain reaches that step: a full URI without a
  token file (`AWS_CONTAINER_AUTHORIZATION_TOKEN`, the token by value, is not supported; when both are set the file
  wins, as in the AWS SDKs), or over `http://` to another host; and, at step 6, `AWS_EC2_METADATA_DISABLED=true`
  (nothing is left) or `AWS_PROFILE`, `AWS_CONFIG_FILE` or `AWS_SHARED_CREDENTIALS_FILE` set (the shared files are
  ROADMAP 12.1.8: refused rather than silently passed over for the instance metadata). The region is
  `CloudOptions::region`, else `AWS_REGION`, else `AWS_DEFAULT_REGION`, else `us-east-1` (no discovery: ROADMAP
  12.1.27). Endpoints from the environment (`AWS_ENDPOINT_URL`, `AWS_ENDPOINT_URL_S3`) are 12.1.8's, with the
  profiles' endpoints.
- **GCS**, the first step that applies:
  1. explicit credentials;
  2. the file `GOOGLE_APPLICATION_CREDENTIALS` names (it must exist);
  3. gcloud's file `$HOME/.config/gcloud/application_default_credentials.json`
     (`%APPDATA%\gcloud\application_default_credentials.json` on Windows), the variable from the store's environment,
     if the file exists;
  4. the GCE metadata server.

  A credentials file is read when the store opens: a regular file of at most 1 MiB (anything else, such as a
  directory, a FIFO or `/dev/zero`, fails the open; the library reads the path again, ROADMAP 12.1.35). One of a
  type the library cannot use (anything but `service_account` and `authorized_user`, such as `external_account` and
  `impersonated_service_account`: ROADMAP 12.1.9), or not valid, fails the open, naming where it came from and,
  when it has one, its type, never its content. `CLOUDSDK_CONFIG` is not read. A store always names its endpoint
  (Google's, or `CloudOptions::endpoint`), so a service-account key's own `gcs_base_url` never moves it; a key's
  `disable_oauth: true` turns signing off.
- **Azure**, the first step that applies (the library's order: workload identity before a client secret):
  1. explicit credentials;
  2. `AZURE_STORAGE_KEY`, the account key;
  3. workload identity: `AZURE_CLIENT_ID`, `AZURE_TENANT_ID` and `AZURE_FEDERATED_TOKEN_FILE`, at the authority
     `AZURE_AUTHORITY_HOST` names (HTTPS only, so a token or a secret never crosses plain HTTP)
     or Microsoft's;
  4. a client secret: `AZURE_CLIENT_ID`, `AZURE_TENANT_ID` and `AZURE_CLIENT_SECRET`, at the same authority;
  5. `AZURE_STORAGE_SAS_TOKEN`;
  6. managed identity (a user-assigned one when `AZURE_CLIENT_ID` is set), at `IDENTITY_ENDPOINT` or the instance
     metadata endpoint.

  Persia gives the library only the step it picked.
- **Not read**, by any provider: variables that allow plain HTTP or skip certificate checks (`*_ALLOW_HTTP`,
  `*_ALLOW_INVALID_CERTIFICATES`), `AZURE_USE_AZURE_CLI`, `AZURE_CREDENTIAL_TYPE`, `AZURE_STORAGE_USE_EMULATOR`, the
  library's other names for these variables and its Fabric variables; the AWS shared files (ROADMAP 12.1.8); SSO,
  `credential_process` and `external_account` (12.1.9).
- **Proxy.** Requests go through the proxy `CloudOptions::proxy` names (or none, `Proxy::none()`), else the one the
  store's environment names, read as hyper-util and most tools read it: `HTTPS_PROXY` (else `https_proxy`) for
  `https://`, `HTTP_PROXY` (else `http_proxy`) for `http://`, `ALL_PROXY` (else `all_proxy`) for either when that
  one is unset; hosts `NO_PROXY` (else `no_proxy`) lists go direct (it applies to a proxy from the environment, not
  to the option's); and none at all when `REQUEST_METHOD` is set (a CGI process, where `HTTP_PROXY` can come from a
  request's header). A value without a scheme is `http://`; a proxy has no path (a trailing `/` aside). Only
  `http://` and `https://` proxies: another scheme (SOCKS) or a value that does not parse fails the open, naming
  the variable or the option, never the value. A proxy's user information is sent as `Proxy-Authorization` only.
  The default instance metadata hosts, and the container, identity and instance metadata endpoints the store's
  environment names, never go through a proxy; a GCE metadata host the library takes from the process (Read by the
  libraries, below) is not excluded until ROADMAP 12.1.22. STS and the OAuth authorities go through it, as the
  store's own requests.
- **Endpoints.** `CloudOptions::endpoint`, and every endpoint read from the environment, is
  `http(s)://host[:port][/path]`: user information (an `@` anywhere, as redaction takes everything before the last
  one for it), a query or a fragment fails the open (§10.1.2, Secrets).
- **Read by the libraries**, from the process, not the store's environment (ROADMAP 12.1.22 for the credentials,
  12.1.24 for the TLS roots): on GCS, when the store's environment leads to no credentials file, gcloud's file under
  the process's `$HOME` (`%APPDATA%`), then the metadata server at the host `GCE_METADATA_HOST`, `GCE_METADATA_ROOT`
  or `GCE_METADATA_IP` names (plain HTTP); on Azure managed identity, `IDENTITY_HEADER`, sent to the identity
  endpoint, the instance metadata's included; the TLS roots `SSL_CERT_FILE` and `SSL_CERT_DIR` (the platform
  verifier, on Linux and the BSDs); `TOKIO_UNSTABLE_SHARDED_BLOCKING_QUEUE` (the runtime); and the operating system
  resolver's configuration.

### 10.4 Remote commit protocol
Remote layout:
```
<prefix>/
  manifests/<seq:020>.mf        immutable, created with put_if_absent
  segments/<collection>/<segment_id>.seg
  tombstones/<collection>/<segment_id>.<ver>.tomb
  wal/<n:020>.wal               the log (see The log)
  blobs/...
  gc/<token:010>-<n:010>         what one garbage collection deletes (see Deletion)
  LEASE                          writer lease (SPEC §11.3)
```
1. Upload new segments, sidecars and WAL objects, each by a conditional create (ADR-0081: a plain `put` can
   land late, and no key is used twice but a blob's and, harmlessly, a freed WAL key's, ADR-0082). A segment's id is random (§8.7.1). A sidecar's version is `fence_token * 2^32 + n`, `n` rising over
   the writer's life: remotely a version has to rise, where locally it is the next one (§8.7.2).
2. **Commit = `put_if_absent(manifests/<seq+1>.mf)`**, resolved against the writer's own bytes (§10.1). `AlreadyExists` ⇒
   another writer's commit ⇒ this one is fenced. `Created` ⇒ the writer lists `manifests/`: with no higher seq the commit
   is done. With one, another writer took over, either after this commit or long before it (the key was then free only
   because an old manifest had been deleted): the writer is fenced and reports the outcome as unknown. An error
   ⇒ outcome unknown: the writer keeps its uploads (the manifest may refer to them) and repeats the same create with the
   same bytes until it is answered, for at most a time budget (60 s by default, 10 minutes at most). A read that
   finds nothing resolves nothing: the create can still land (§10.1.2, "A request given up on"). When the budget ends
   first, the writer is poisoned: it commits no more, deletes nothing, and reports the outcome as unknown.
3. **A new writer commits first**: after taking the lease (§11.3), and before any other write or deletion (the probe of
   §10.1.2 apart), it commits the latest state again at the next seq under its own fence token. A manifest with a lower
   token found there is the earlier writer's late commit: it is valid, and the new writer loads it and takes the next
   seq. One with a higher token means the new writer is itself fenced. From its `Created` on, no create of an earlier
   writer can become part of the history.
4. Readers find the newest manifest by `list`, never by asking for the next key, which a deletion can have freed and a
   late create taken. They never go to a seq or a fence token below the one they have.

**Deletion.** Whatever a writer deletes (manifests, segments, sidecars, WAL objects, blobs, uploads), it
1. fixes the list and creates `gc/<token>-<n>` with it;
2. commits a manifest (step 2 above); fenced, it deletes nothing;
3. deletes what is on the list and nothing else, for at most one hour from the record's `last_modified`;
4. deletes the record when every request was answered at its first attempt; otherwise the record stays.

A new writer lists `gc/` after its first commit, so it sees the record of every deletion that was not fenced. What a
record names is in **quarantine** until the grace period (§9.5) after the record's `last_modified`, and for the deleting
writer from before the request is sent: a `put_blob` of such a blob (a duplicate included) and a document given a
`BlobRef` to it fail with an error that says until when, and a resume of such an upload starts a new one.
A manifest may be deleted once the one after it is older than the grace period, oldest first and never the newest; a
segment or sidecar once no manifest still there names it and it is older than the grace period; a blob as §9.5 says.

A remote writer needs `strong_list`, conditional creates and a compare-and-swap. What still trusts time is listed in
ADR-0081; commits and takeovers do not. The remote WAL is fenced by an object of its own (below), and
replicated mode (§10.5) has to fit step 3 (ROADMAP 12.5.1). Built: steps 1 to 4 and the log (ROADMAP 12.3), and no
deletion.

**The writer** (`RemoteWriter` in `persia-engine`, ROADMAP 12.3.2, 12.3.6) is the writer of a container with another end: it
plans, merges and publishes the same way. Its rules beside the steps above:
- It opens in this order: list and read the newest manifest, take the lease, list and load the newest manifest, make the
  first commit, and read `LEASE` once more. If the lease is no longer its own, something deleted it, and another writer
  may have the same fence token: this one stops. Then it fences the log and replays it (below). A failure at any step
  releases the lease.
- It checks its lease before every upload and before a commit's create. The repeats of a manifest's create, and the
  listing after it, go on when the lease ends meanwhile: they ask what became of a request already sent, and the create
  is safe by itself. The writer stops after that commit.
- An upload the store does not answer is repeated for the same budget, or until the lease ends, which an outage that also
  stops the renewals brings about first with the defaults. The writer is then poisoned, and the
  commit did not happen: no manifest was sent. The budget is each request's own, so a commit of several can wait longer.
  Any other failure (denied, a missing bucket) ends the writer at once; of a
  manifest's create it leaves the outcome unknown, since a try before it inside the backend may have landed.
- A create that finds a manifest, before or after it takes the lease, fails: the database exists. So does one that finds,
  before it takes the lease, a log object and no manifest: what is left of a database is neither replayed into a new one
  nor hidden by it.
- As locally (§8.2.1), a commit puts the records still in memory in the log before its manifest, which is one request
  more. Whatever becomes of that commit then, failed or unknown, the next open finds its documents in the log.
- An object found under a segment's or a sidecar's key with other bytes is another writer's: this one is fenced.
- Objects no manifest names any more stay in the store until deletion is built (ROADMAP 12.3.8).

**The reader** (`RemoteDatabase` in `persia-engine`, ROADMAP 12.3.3, 12.3.7) opens what the newest manifest names through any
`Storage`, and writes nothing. Its rules:
- Under `manifests/` only `<seq:020>.mf` keys count. A manifest whose `seq` is not its key's, or that holds a frame
  location (§8.7.1), is corruption. Without a manifest there is no database.
- A refresh that finds a lower `seq` or fence token than it shows, or no manifest, fails and keeps what it shows.
- When an object the manifest names is missing, the reader lists again. With a newer manifest it starts over from that
  one: a deletion overtook it. Without one the object is lost, which is corruption. This is for what an open or a refresh
  reads. A block that a later search reads and the store lacks is a failed read of that search (ROADMAP 12.3.1).
- It shows commits only: what is in the log alone is its writer's until a commit has it.

**The log** (ADR-0082, ROADMAP 12.3.4). `wal/<n:020>.wal` is one sequence, `n` rising by one from 0, each object
made by a conditional create with one in flight, and headed by its writer's fence token, `n` and its kind. Other keys
under `wal/` are passed over. After its first commit a new writer
1. reads the token of the newest object: a higher one than its own stops it;
2. creates a **fence object** at the next key. At a taken key it reads the token: a higher one stops it, a lower one means
   that it tries the key after;
3. lists again, and starts over if an object is above the fence;
4. replays from `wal_start` up to the fence, and acknowledges nothing before that is done. It flushes as it goes, as a
   local replay does (§8.6), and then the log is still needed from the first object not flushed. A missing object is never
   skipped: a later writer deleted it, which fences this one, or the log is corrupt. A later writer shows as a newer
   manifest or as a higher token in the newest object. A log that ends before `wal_start` is corrupt too, and gets no
   fence: what comes after that fence would never be read.

A writer that meets another's object at its key is fenced. A document is acknowledged when its object is created. Fence
objects and the newest object are never deleted; the others once they are below a committed `wal_start`, which is the `n`
of the first object still needed. A writer checks its lease once, before it sends an object. An unclear answer is asked
about again for the time budget of a commit's create, also when the lease ends meanwhile. When the budget ends first, or
another's object is there after an unclear answer, the outcome is unknown: the writer stops, and the next open finds out.
An error speaks of one object: what went out in the objects before it (buffered writes, the first documents of a batch
larger than one chunk) is durable, and the next open has it, as a crash may keep a prefix of a batch (§8.2.1).

What each durability gives and costs remotely:

| | The call returns | The write is lost if | Cost |
|---|---|---|---|
| `Fsync` | once the store has the object | never | one request for each object the call fills (a small one: one), after the one under way |
| `Async` | once the upload has started | the process dies before the answer, or the upload fails | as `Fsync`, and the caller waits only for the upload before |
| `Buffered` | at once, unless it fills the chunk (1 MiB), which starts an upload as `Async` does, or the memtable, which commits | the process dies before the next upload or commit is answered, or that fails | none of its own |

- One upload at a time means that throughput comes from batches, not from parallel calls: a `put_batch` is one object, or
  one for each 1 MiB (the chunk's target size, §8.2.1), and takes the buffered records before it along.
- The failure of an `Async` upload is given to the next call, or to `close`, and the writer is poisoned from the moment it
  failed. A `close` waits for an upload under way; a drop does not repeat it.
- The durable mark (§9.5) passes an `Async` write when its answer comes, without a sync.

**A log object** (ADR-0082; `LogObject` in `persia-engine`), little-endian:
```
0   4  magic        bytes "PWLO" (0x50 0x57 0x4C 0x4F)
4   4  version      u32 = 1 (the encoding)
8   8  fence_token  u64  (1..2^32: its writer's)
16  8  n            u64  (the one in its key)
24  4  kind         u32  (1 = records, 2 = fence)
28  4  payload_crc  u32  CRC32C of every byte after the header
32  4  crc32c       u32  over the 32 bytes before it
36  ..  records: one chunk (§8.2.1, 1 byte to 64 MiB); fence: nothing
```
A reader checks the magic, then the header's checksum, which is there in every version, then the version (0 is corruption,
above 1 is unsupported), then the fields; of a whole object also its length, before anything else, and the payload's
checksum. The header can be read alone: an open reads only that of the newest object. An object whose `n` is not its
key's is corruption. The chunk's records have checksums of their own, but its head (its magic, version and count) has
none outside a frame, which is why the payload has one here.

### 10.5 Local-first replication ("replicated" mode)
`db.replicate("s3://…")`: local file is the primary; a background replicator uploads committed segments
and then manifests in order, tracks the **replicated seq**, and is resumable. Local writes never block on the network.
Remote readers can open the replica read-only (eventually consistent, lag exposed as a metric).

### 10.6 Read path and cache
Remote reads go through a **block cache** (RAM + local NVMe, LRU/ARC, keyed by `(object, block)`), with:
range-request coalescing, readahead for sequential sections, request hedging (optional), and singleflight to
dedup concurrent identical fetches. Segment footers and FSTs are pinned on open (held, not
checked: an FST's structure and values are checked at its first use, §5.3, ADR-0072). A segment a local database's open reads (a flush's or a merge's, written by the
handle, stays in its memory) is read the same way (ROADMAP 15.2.43, ADR-0073): its open reads the frame header, the footer, the block tables and the
raw sections (the FSTs) and keeps them, with the record arrays' blocks it checks (§8.7.1) in the cache; every other block
is read from the file (or its mapping) when it is first decoded. The local read path may ask the operating system to
read ahead the blocks a search or an open is about to read (ROADMAP 15.2.49, ADR-0073 amended): it is a hint, with no
effect on results or errors, and a no-op where the platform has no such call.
Above it, an open segment reads its block-framed sections (SPEC §5.2) through a cache of **decoded** blocks keyed by
`(open segment, section, block)`, LRU and bounded in bytes, which any number of segments may share (each opening of a
segment has its own entries, dropped with it): once a block is in it, term lookups, posting lists, norms, columns and
document fetches reuse it without decompressing it or checking its CRC again. The same cache keeps a `keyword` column's
dictionary decoded and checked (keyed by open segment and field, its cost its decoded bytes), so sorts and facets
over it do not decode it per request (ROADMAP 7.5.5); `Segment::verify` reads its own copy. Readers that miss the
same block at the same time may each decode it; one copy is kept. A database reads every segment it opens through
one such cache (ROADMAP 10.2.5): the segments an open recovers, those a flush and a merge write (the merge worker's
verifying open included), those a schema change opens again, and those of a read-only database, at its open and at
each refresh. The cache is an option of the open (`DatabaseOptions::block_cache`; `ReadOnlyOptions::block_cache`
for a read-only one), unset by default: each open then makes a new one for that database, of 64 MiB
(`BlockCache::DEFAULT_CAPACITY`, the floor of the embedded API's measured rule below, ROADMAP 15.2.4 and
ADR-0070), so two databases of one process do not evict each other's blocks, however their options were built. One cache given to several databases is shared by them under its
one budget. Its counters (hits, misses, entries, bytes)
are read from the database (`Database::block_cache_stats`, `ReadOnlyDatabase::block_cache_stats`). That is the
engine's side. A segment opened outside a database without a given cache reads through one per
process (64 MiB, `BlockCache::shared`). The capacity bounds what the cache keeps: a reader keeps
the block it is reading in each stream it reads, also after the cache evicts it; a column reader keeps the framed
blocks that hold its column's block ends and the FOR block it reads (or a copy of one that spans two), and that FOR
block decoded once its reads of it are dense (ROADMAP 15.2.15, 15.2.40).
It holds no state of its own on disk.

The embedded API (ROADMAP 10.2.5, ADR-0063 amended) gives every `Db` one such cache of its own, which it hands to the
engine at a read-write open, at a read-only open and at each refresh of that one: never the per-process cache, and
never another `Db`'s, of the same file or of another.
- **Size.** `OpenOptions::block_cache_bytes(u64)`, in decoded bytes. Unset, the size is **half the container's
  length at the open, at least 64 MiB** (`BlockCache::DEFAULT_CAPACITY`, the floor and the engine's own default),
  a measured rule (ROADMAP 15.2.4 as revised by 15.2.25, ADR-0070 amended; the engine started at a fixed 8 MiB,
  which was not measured). What it is sized to: on the comparison harness's indexes, the decoded working set of a
  row's 200 queries over a warm run is under 0.36 of the file's length with `projection: "none"` and under 0.57
  with `all`, the default projection (the page's rows beside the postings, term info and record arrays), at the
  200k tier (82 MB on disk, six segments: 24–29 MB and 44–47 MB) and at the 500k tier (193 MB, eight segments:
  47–61 MB and 71–77 MB), so half the file holds either with a margin and a warm `term` or `and` query misses
  nothing, while a fixed 64 MiB held the 500k tier's `none` rows and not its `all` rows, and 8 MiB held none of
  them (`docs/perf/2026-11-30-cache-sweep.md` §2, §5, §7; the eligible before/after rows at 200k, where the rule
  gives 64 MiB, are `docs/benchmarks/compare-2026-11-30-200k-after-15.2.4.md`). The length is the container
  file's, read once at the open (dead space counts, so the size is a little generous before a compaction, §4.6):
  a database that grows afterwards keeps that size until it is opened again, and a file the open creates starts at
  the floor. What it costs: memory in proportion to the index, at most this many decoded bytes per `Db` once the
  cache is full, held until the `Db` closes (two `Db`s cost twice), nothing at the open, where the cache is empty,
  and nothing reserved; the adapter's peak RSS at 8 MiB and at 64 MiB is in the report above. A process holding
  many `Db`s, or one on a large index with little memory, sets a size, which is taken as it is whatever the file's
  length. **The rule has a floor and no ceiling**, and it was measured at those two tiers only: a container far
  larger (several GB) opens with a cache of half its length per `Db`, filled only if its queries decode that much,
  and no measurement yet says whether its working set keeps the share the two tiers read or whether a cap, fixed
  or a fraction of the machine's memory, is needed; that is ROADMAP 15.2.28, decided on a grid there, and until
  then a `Db` on such a container sets a size. Every value is a valid size, and none is refused or
  clamped at the open, which reserves nothing (the cache grows as blocks are read). `0` keeps nothing, so every read
  decodes and checks its block again and returns what it would with a cache. A block that decodes to more than the
  size is not kept. A size above what the database's segments decode to, `u64::MAX` included, never evicts: the
  cache keeps each block read until its segment is dropped. The accounting is in `u64` and saturates, on 32-bit
  targets too.
- **Counters.** `Db::block_cache_stats` (and `AsyncDb::block_cache_stats`, on the caller's thread) reads
  `BlockCacheStats`. `hits` and `misses` count the `Db`'s reads since its open, the open's own reads included, and
  nothing resets them: not a commit, a merge or a refresh, which all keep the cache. `entries` and `bytes` are what
  the cache holds at the call: `bytes` never passes `capacity`, and both fall when the cache evicts and when a
  segment is dropped with its entries (a merge or a refresh replaced it and no read holds it). `capacity` is the
  size. Nothing of it is on disk or shared: a `Db` opened again, after a close or beside the first, starts with an
  empty cache and its counters at 0.
- **Refresh.** A `Db::refresh` keeps the cache, its size and its counters, and the reads after it go through it.
  Which entries it keeps follows from which segments it replaces, and that is the implementation's, not a promise:
  today the facade's refresh is a new read-only open of the database, swapped in (ADR-0060), so it replaces every
  segment, also when it finds nothing new, the entries of all of them leave the cache, and the reads after it decode
  their blocks again. A reader that refreshes on a timer (§11.4) therefore reads through a cache each refresh
  empties. A refresh in place (ROADMAP 6.6.13) would refresh the documents with the engine's
  `ReadOnlyDatabase::refresh` (ADR-0060), which keeps the segments that did not change, and with them their entries,
  when it finds nothing new and when it takes what is new incrementally (new WAL records, or a later commit, of
  which it opens only the segments whose manifest entry changed: the new ones, and those whose tombstones did).
  When it reloads in full it opens every segment again, as today's refresh
  does (ADR-0060 item 4): after a commit that flushed records the reader had replayed from the WAL, a dropped
  collection, a changed schema, or another history at the path. So 6.6.13 would end the emptying at the refreshes
  between such commits, not the one at each flush commit that a reader following the WAL meets (keeping the
  segments across such a flush is ROADMAP 6.6.14). Nothing above changes with either.
- **A refresh and the lookups beside it.** On a read-only `Db` the refresh swaps the documents and refreshes the pack
  as one event, under the write side of the state's lock: the reopened documents go in and the pack handle, which
  every blob read shares, is caught up in place (§9.3, ADR-0060), both while the lock is held. Every call that reads
  the state (`collection`, `collection_names`, `Collection::schema`, `to_struct`, a search or get, a blob read) takes
  the read side, so one that runs during a refresh observes the pair before that event or the pair after it, never
  the new documents with the old pack or the old documents with the new one, and one that arrives while the event
  runs waits for it, the pack refresh included (ADR-0064 item 14 and its 2026-11-28 amendment: the pack refresh is
  not moved out from under the lock, because the pack is one shared handle refreshed in place, and a second handle
  would re-read the whole pack at each refresh). The wait is bounded by what the writer appended to the pack since
  the last refresh, except at a refresh that finds the pack newly created or replaced by a GC rewrite (§18.10), which
  reads it whole. The reopen of the documents, the longer part, runs before the lock is taken; only another refresh
  waits for it. A blob stream already in flight keeps the handle it reads. Nothing changes on an error: the lookups
  after a failed refresh see the pair they saw before it.
- **One cache for several `Db`s** has no form in the embedded API, and the server needs none. The engine allows it
  (above), but the facade exposes no cache handle, and a `Db` can only be given a size. One server process opens one
  database (§12; ROADMAP 13.0.13; owner, 2026-12-29), so what the server needs (ROADMAP 11.4.7: the cache of all its
  segments sized by a flag, its hits and misses in the metrics, §12.4 "cache hit ratio") is this option and these
  counters on its one `Db`. A process that opened several `Db`s under one budget would need a facade handle with a
  lifetime of its own, in every binding too (ADR-0018). No such handle is planned: a program that embeds several
  databases sizes each.

The memtable's views share one copy per field of its column keys and of a `keyword` column's dictionary and ords
(ROADMAP 7.5.7), as the segments share their decoded dictionaries. A view's copy is the part of the column below its
document count, which later writes never change (they append; which documents are live is read from the view's own
kill versions, never from the copy), so views of the same documents share it whatever operations each saw, and a view
of other documents copies its own. The memtable keeps, per field, the copy of the most documents copied so far, counts
it in its size (the flush threshold, §8.2), and drops it with itself (a flush starts a new memtable).

---

## 11. Distribution

### 11.1 Model
A **cluster** is a set of **shards** — each shard is an independent Database (own manifest chain) under
`<prefix>/shard-<n>/`. Documents route by `hash(id) mod shard_count` (xxh3). `shard_count` is fixed at collection-set
creation in v1; resharding (split) is a post-v1 operation designed around segment immutability.

### 11.2 Roles (all in `persia-server`, selected by flags/env)
- **writer**: owns one shard's lease, accepts writes, runs compaction, uploads segments.
- **reader**: serves queries from committed manifests; stateless; scales via HPA; warms cache from object storage.
- **router/coordinator** (may be co-located, in the process of a writer or a reader, whose one database that
  process serves, §12): scatter-gather queries across shards; merges top-k and facets.

### 11.3 Writer lease and fencing
Lease object `LEASE` = `{holder_id, fence_token, expires_at, renewal}` (ADR-0081), changed only by a compare-and-swap on
the version last read (`put_if_version`, §10.1: `If-Match`, or GCS's generation), never by a plain `put`, which can land late (§10.1.2), and never
deleted: a release writes an expired one. `renewal` counts up, so no two versions have equal bytes, and so an equal S3
`ETag`; a holder whose swap had an unknown outcome repeats it with the same bytes, and has won if the store finds them
there (§10.1). Nobody else may delete it either: the writer that holds it may not have committed yet, so the next one,
with only the manifests to go by, would take the same fence token. An open that finds manifests and no lease therefore
fails and writes nothing.
`holder_id` is random for each open. Every acquisition, of one's own earlier lease too, takes a fence token above both the
lease's and the newest manifest's, below 2^32. Every manifest embeds it. A writer whose lease lapsed MUST stop writing.
The lease only keeps writers from fighting: what makes two of them safe is the commit (§10.4), which trusts no clock: a
stale writer's create is refused, or found out by the listing after it, and readers reject a lower token.

**The object** (ADR-0083; `LeaseRecord` in `persia-engine`), little-endian:
```
0   4  magic        bytes "PLSE" (0x50 0x4C 0x53 0x45)
4   4  version      u32 = 1 (the encoding)
8   16 holder_id    u128
24  8  fence_token  u64  (1..2^32)
32  8  renewal      u64  (>= 1)
40  8  expires_at   u64  (milliseconds since the Unix epoch by the holder's clock; 0: released)
48  4  crc32c       u32  over every byte before it
```
A reader checks the magic, then the checksum (the last 4 bytes of any version), then the version; any other length or a
field outside its range is corruption. A lease that does not decode fails the open and is not overwritten.

**Its time** (`WriterLease`, ROADMAP 13.1.1). It lasts 30 s from each renewal, and a thread of the writer renews it every
10 s. While `expires_at` is ahead of the clock of another open, that open fails at once and says how long is left. The
holder goes by its own monotonic clock, from before each request was sent; once that time is over the lease is lost for
good, and the writer checks it before each request that writes (the repeats of a commit's create apart, §10.4). A renewal the store did not answer is repeated with the
same bytes, before any other change, 2 s after the store gave up on it (at most about 20 s on the cloud backends,
§10.1.2). It lasts from when it was first sent, so once it is settled a renewal from now follows at once. A close
releases the lease (`RemoteWriter::close`); after a crash, or a drop without it, the next writer waits for its end.

### 11.4 Replica refresh
Readers poll for the next manifest seq (default 1 s, with jitter) and swap snapshots atomically.
Staleness is exposed as `persia_replica_lag_seconds`.

### 11.5 Cross-shard scoring
Default: shard-local statistics (fast, slightly inexact). Option `global_stats: true`: router gathers `(N, df, avglen)`
per query term from shards in a pre-phase (DFS-style) before scoring.

### 11.6 Kubernetes
Shipped artifacts: OCI image (distroless, non-root, read-only rootfs), Helm chart:
`StatefulSet` for writers (one pod per shard, PVC for cache/WAL), `Deployment` + `HPA` (QPS/CPU) for readers,
headless Service for shard discovery, PodDisruptionBudgets, readiness/liveness (`/readyz`, `/livez`),
graceful shutdown (drain, flush, release lease), `ServiceMonitor`.

---

## 12. Server and API

One server process opens one database, the one `--db` names (§14; ROADMAP 13.0.13; owner, 2026-12-29). A node of a
cluster is one process over one shard's database (§11.1, §11.2), and a router that shares a process with a writer
or a reader serves that node's one database and reaches the other shards over the network, as any router does. So
the server needs nothing of the embedded API that spans databases: its block cache is its one `Db`'s, sized by
`OpenOptions::block_cache_bytes` (§10.6; ROADMAP 11.4.7 makes that a setting of the server), and the cache's
counters are `Db::block_cache_stats`, which `Stats` returns (§12.2).

### 12.1 Transports
gRPC (tonic) is primary; HTTP/JSON (axum, ROADMAP 11.3.1) mirrors it for tooling and the TypeScript client (§13.2).
Both follow `persia.proto` (§12.2). The SPEC's JSON payloads below are the HTTP bodies, byte for byte; how the typed
fields (collection, id, `min_seq`, `manifest_seq`, `BlobRef`) and the `Put` stream map onto routes is ROADMAP 11.3.1.

### 12.2 Services (ADR-0079)
The protocol is `crates/persia-proto/proto/persia/v1/persia.proto`, package `persia.v1`, one service `PersiaService`
(ROADMAP 13.0.1). Its generated Rust code is committed in `persia-proto` and regenerated by `cargo xtask proto`
(ADR-0003, ROADMAP 13.0.2, 13.0.3).

```proto
service PersiaService {
  rpc CreateCollection(CreateCollectionRequest) returns (CreateCollectionResponse);
  rpc ListCollections(ListCollectionsRequest) returns (ListCollectionsResponse);
  rpc DropCollection(DropCollectionRequest) returns (DropCollectionResponse);
  rpc Put(stream PutRequest) returns (PutResponse);
  rpc Delete(DeleteRequest) returns (DeleteResponse);
  rpc Get(GetRequest) returns (GetResponse);
  rpc Search(SearchRequest) returns (SearchResponse);
  rpc PutBlob(PutBlobRequest) returns (PutBlobResponse);
  rpc GetBlob(GetBlobRequest) returns (GetBlobResponse);
  rpc Commit(CommitRequest) returns (CommitResponse);
  rpc Stats(StatsRequest) returns (StatsResponse);
}
```

**The SPEC's JSON travels as text.** A collection schema (§6.2), a document (§6.4.1), a search request (§7.1.4) and
a search response (§7.5.2) are proto3 `string` fields named `*_json`, holding exactly the JSON those sections define,
parsed and written by the same code as the embedded API, with the same strictness and errors: protobuf's own rules
(unknown fields skipped, the last occurrence of a singular field kept) apply only to the small typed layer around
them. A search response is the text `SearchResponse::to_json` writes (§7.5.2), passed through unchanged; the server
never re-serializes it. A `string` that is not UTF-8 is refused by the protobuf decoder before the server sees it
(tonic answers `INTERNAL`). Only the blob reference is typed, `BlobRef`: the §9.1 fields under the §6.4.1 key names,
`blob_id` as 64 lowercase hex digits and `user_meta` as repeated key and value entries (a repeated key is an error,
as in §6.4.1; a response lists them in key byte order, as §9.1 encodes them), never a protobuf `map`, which keeps the
last duplicate. A request whose `BlobRef` is absent is an invalid argument.

**Calls.**
- `CreateCollection` takes a schema's JSON and returns the stored schema's JSON (field ids filled); `ListCollections`
  returns every collection name, never paged (a paged listing would be a new call); `DropCollection` takes a name
  (ROADMAP 13.0.18). Create and drop commit before they return, so their `manifest_seq` includes the change.
  The schema `CreateCollection` returns is the one its own call stored (ROADMAP 13.0.23): the create returns it
  with its commit, so a `DropCollection` of that name, or a drop followed by another create, that lands before
  the response is built changes neither the answer's code nor its schema. Its `manifest_seq` is read after, and
  may include such a later change.
- `Put` is a client stream of messages (ROADMAP 13.0.5). Blob bytes never travel in it: a document refers to a blob
  stored by `PutBlob` through its `blob` object (§9.5, §9.6).
  - **A message** names a collection and holds one or more documents' JSON (§6.4.1; its size: "Message sizes",
    below). The messages of one stream may name different collections. The collection is looked up by name when
    its message is put: a name no collection has is `NOT_FOUND`, so is a collection dropped meanwhile, and one
    dropped and created again takes the later messages. The server reads every text of a message with the
    collection's schema before it puts any document, then puts them as one `put_batch` (§8.2.1) in the message's
    order: of two documents with one id the later stays. A message with no documents is refused, `INVALID_ARGUMENT`
    with `PERSIA_INVALID_ARGUMENT`: a server that skipped a field it does not know ("Evolution", below) must not
    acknowledge documents it never read. A message with more than 10 000 documents is refused, `RESOURCE_EXHAUSTED`
    with `PERSIA_LIMIT` (ROADMAP 13.0.12); the status message names the message's count and the cap, and a client
    sends more documents in further messages of the stream. The cap is a constant, the bound of a `Search` page
    (§7.4), and counts the entries of `documents_json`, whatever their texts. It bounds what a stream holds while
    its batch waits its turn, the length of one write job, and what decoding the message takes: the entries are
    counted in the message's bytes, before it is decoded ("Message sizes", below). The server
    checks both counts as soon as it has read the message: before the message waits its turn among the writes ("Load", below), before the stop's refusal of a
    write, and before the collection is looked up or a text is read. So a message over the cap is `PERSIA_LIMIT`
    also when no collection has the name it gives, and so is one the server had read when the stop began. Either
    refusal ends the call as every failure does, with the stream's count (below). A stream with no messages puts
    nothing and succeeds.
  - **A stream** is its messages in order and nothing more: no transaction ties them, and writes of other calls may
    land between two of them. The server puts one message of a stream at a time and reads the next only once that
    batch returned; the first failure ends the call. No message is acknowledged alone: a client learns what was
    put from the `PutResponse` or from the count of a failed status, and from nothing else. Each message costs one
    sync (§8.2.1), so a client sends its documents in batches. Order holds inside a stream only: two streams, or a
    stream and another call, that write one id leave the write the writer made last. The end of a stream writes
    nothing, so a stream its client cancels leaves the messages the server put and nothing more.
  - **`PutResponse`** means every document of every message was put, not committed. A document is put as the
    embedded `put_batch` puts it (§8.2.1; the server leaves the database's durability at its default, `Fsync`),
    and every read on this node sees it from then on (§8.4). The call asks for no commit and waits for none; a
    memtable that fills commits (§8.2 step 3), so `manifest_seq` may or may not include the documents.
    Read-your-writes on another node is `Commit`, then its `manifest_seq` as `min_seq`. A message is seen whole
    once it is put and not before, except a prefix that a flush inside it publishes (§8.4), and it stays put
    whatever happens to the rest of its stream.
  - **A failure** ends the call at the failing message: the messages before it stay put, and the server reads none
    after it. The status is that message's ("Errors", below) and is sent at once, while the client may still be
    sending. What the failing message leaves depends on the failure. A text that does not read as a valid document
    of the collection (bad JSON, a field the schema refuses, a limit of §6.4.1), or a `blob` this database's store
    does not hold (§9.6), refuses the whole message: none of its documents is put. A rejection met while the batch
    is put (a limit of the memtable, a collection changed since the texts were read: ROADMAP 10.1.90) keeps the
    documents before the rejected one, durable and visible, as §8.2.1 says of a batch whose document is rejected.
    A failed write or sync leaves the message unseen, apart from a prefix that a flush inside it published, and
    undecided until the server restarts (§8.2.1); until then a later write that reaches the writer answers
    `UNAVAILABLE` with `PERSIA_POISONED`. A message refused because the database's file was changed from outside
    (§4.5.3) leaves nothing, unless the change came while it was put and a flush inside it met it: then the documents
    before that flush are seen, and are durable only with a later commit.
  - **The count.** A failed call returns no `PutResponse`. Every status the `Put` handler returns carries the
    metadata key `persia-put-count`: in decimal, the number of documents of the messages put before the failing
    one, `0` included. That many documents, the first of the stream, were put as a `PutResponse` means it; a
    document of the failing message is never counted, whatever that message left. The statuses tonic makes for the
    stream itself (a message that does not decode, a stream that ends inside a message; "Errors", below) reach the
    handler, which returns them with their code and message unchanged and adds the count. A message over the request
    limit ends the call the same way and carries the count too, with the service's own code and message:
    `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` ("Message sizes", below). A status without the key says nothing about
    what was put: absent means unknown, never zero.
  - **A call that ends with no answer of the service's** has no count: a client deadline that passes (tonic's
    `CANCELLED`, with no request id either), a call its client cancels, a connection or a server that is lost.
    Any message the server had received may then be put, at most one of them after the server saw the call end; a
    server that is killed may keep a prefix of the batch it was writing (§8.2.1). Nothing is promised for a
    connection lost without a reset: the server may not see that call end. A stream sent again, whole or from the
    count on, leaves the same documents, since a put replaces the document of its id (§8.3), unless another call
    wrote one of those ids in between.
  - **The stop.** Once the stop begins (§14) the server reads no further message of an open stream, and puts none
    it had read and not yet submitted. After the batch it is putting, the stream is answered `UNAVAILABLE` with
    `PERSIA_CLOSED` and its count, the documents of every message put; a message it had read whose count of
    documents it refuses ("A message", above) is answered for that count instead. A client that is still sending may
    read a transport error in place of that answer, with no count.
  - **Load.** The server bounds the writes it submits to the database at a time, over all calls (today one fewer
    than the database's async threads, at least one; §14). That is a mitigation for reads that would queue behind
    writes, not a promise that a read never waits, and a write whose call was dropped is not counted. A stream is
    not read while its batch is put or waits its turn, so the transport's flow control holds a client that sends
    faster than the server writes. The transport also charges a connection for every DATA frame under 256 bytes that no call has read yet
    (256 bytes less the frame's length), against half the connection's flow-control window, and past that it ends
    the connection, with no status of the service. The server sets a stream's window to 64 KiB (65 536) and the connection's to 2 MiB (2 097 152), the
    smallest pair that holds what follows, so that charge may reach 1 MiB (ROADMAP 13.0.37): a stream holds at
    most 64 KiB unread, so one stream of messages of 16 bytes or more, each in a frame of its own, is held by flow control and
    never ended (4 096 frames of 16 bytes charge 983 040; a stream of 3 000 one-document messages, more than its window, is
    put, tested;
    at a window of 1 MiB the transport ended it after some 2 300). Frames shorter than that, or several such
    streams on one connection, can still reach the charge (two streams of 25-byte frames: 1 210 902), and that
    connection is ended; a client puts several documents in one message, since a frame of 256 bytes or more is not
    charged. Both windows are constants. A connection can therefore hold 2 MiB of request bytes
    no call has read, where it held 1 MiB, and the transport's bookkeeping for up to 1 MiB of charged small
    frames, where it held 512 KiB; a message longer than a stream's window is sent in as many rounds of window
    updates; the limit on connections bounds the sum ("Load limits", below). The transport also
    ends a connection that sent more than 100 empty DATA frames that did not end a stream, whatever the windows.
    The charge of a small frame is given back when a call reads the frame, and no call reads the message of a call
    that was refused at its headers ("Load limits" below, and a call refused for its key or its certificate, §12.3).
    So the server reads that message itself, without making the refusal wait for it, and drops it (ROADMAP 13.0.54):
    at most 64 KiB of the call's request, until 1 second after the refusal, and no longer than until the stop begins.
    Until then, or until its client ends it, the refused call's stream is open and is one of those its connection may
    have ("Load limits", below); a gRPC client ends it when it reads the status.
    A client whose message comes later than that, or never ends, still leaves the charge of what comes then on its
    connection, for as long as the connection lives: some 4 178 such messages of 5 bytes end it (1 048 576 / 251),
    with no status of the service. The transport's library has a fix that gives the charge back by itself, in no
    release yet; the server's own read goes once one holds it (ROADMAP 13.0.55). The calls of one HTTP/2 connection share its window, so with 32 streams
    unread the other calls of that connection may wait: a client that puts in bulk and reads at the same time
    uses a connection for each. The streams of a connection, the connections, the calls served at a time and how
    long a stream waits for its client are bounded by settings ("Load limits", below).
- `Delete` and `Get` take a collection and a document id, and are the embedded `delete` and `get_json` of that
  collection (§8.1), validated by the embedded API alone (ROADMAP 13.0.5). The collection is looked up by name at
  each call: a name no collection has is `NOT_FOUND`, whatever its form, and so is a collection dropped while the
  call waits; after a drop and a create the call reaches the new collection.
  - `Delete` removes the document with that id. An id that has no document is not an error: the call succeeds, so
    a retried `Delete` is safe (it is logged all the same, §8.3). An empty id is `INVALID_ARGUMENT` and one above
    512 bytes `RESOURCE_EXHAUSTED` (§6.4.1). When the call returns, the delete is logged as the embedded `delete`
    logs it (§8.2.1; the server leaves the database's durability at its default, `Fsync`) and no read on this node
    sees the document any more (§8.4). The call asks for no commit, so `DeleteResponse.manifest_seq` may or may
    not include the delete. A blob the document referred to is not removed with it: blobs are collected apart
    (§9.5). `Delete` is a write: the stop refuses it ("Errors", below), and a read-only node (ROADMAP 13.2)
    answers `FAILED_PRECONDITION`.
  - `Get` returns the document in `document_json`: the output text of §6.4.1 as the embedded `get_json` writes it,
    sent unchanged (`id`, then `blob`, then the fields in byte order of their names, so one document always gives
    one text; its size: "Message sizes", below). An id that has no document returns no `document_json` (the field
    is absent), as the embedded `get` returns none; it is not an error, and neither is an id no document can have
    (empty, or above 512 bytes). `Get` checks `min_seq` first, so a `min_seq` above the newest commit is refused
    ("Errors", below) also when the collection does not exist; then it looks the collection up, reads the node's
    newest state, and reads `manifest_seq`. Last it checks the response's length: a `GetResponse` over
    `--max-response-bytes` is refused, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, once the document was read and its
    text written ("Message sizes", below). The answer is never older than `min_seq`, and on the writer it may hold a
    write newer than the `manifest_seq` returned with it.
- `Search` takes a collection and a search request's JSON (§7.1.4) and returns the response's JSON (§7.5.2). It is
  the embedded `search_json` of that collection, validated by the embedded API alone: the server adds no check of
  its own on the request (ROADMAP 13.0.6), and one on the response, its length ("Message sizes", below).
  - **The order.** `Search` checks `min_seq` first, so a `min_seq` above the newest commit is refused ("Errors",
    below) also when the collection does not exist or the request's JSON is not valid. Then it looks the collection
    up by name, as `Get` does: a name no collection has is `NOT_FOUND`, also when the request's JSON is not valid.
    Then the request's JSON is read and the search runs, both on one of the database's threads. `manifest_seq` is
    read after the search, and the response's length is checked last, against `--max-response-bytes` ("Message
    sizes", below). `min_seq` is a floor, as for `Get`: the search runs on the node's newest state, and on the
    writer it also finds writes that returned and are not committed yet (§8.4).
  - **The response.** `response_json` is the text the embedded `SearchResponse::to_json` writes for that search
    (§7.5.2), byte for byte: it is written on the database's thread and sent unchanged. It carries the relaxation
    information of §7.6: `relaxation` (its `level`, `applied`, `original`, `effective`, `corrected`, `truncated`,
    `fallback` when L5 found the hits, and `filters_dropped`), and on every hit of a relaxed search its `level`,
    `step` and `rank_score`. A search that finds nothing is not an error: `hits` is empty. Its size: "Message
    sizes", below.
  - **Refusals** are the embedded API's, with its messages ("Errors", below), but the last row, which is the
    service's own:

    | Refusal | gRPC code | `persia-error-code` |
    |---|---|---|
    | `min_seq` above the newest commit (checked first) | `ABORTED` | `PERSIA_CONFLICT` |
    | No collection of that name | `NOT_FOUND` | `PERSIA_NOT_FOUND` |
    | A request's JSON that is not valid (§7.1.4): malformed, an unknown or repeated key, a value of another shape (nested past the reader's bound of §7.1.2 too, unless that nesting is a filter's), an empty text | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | A request's JSON over 1 MiB (§7.1.4) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | A cursor that is stale, another collection's, another request's, or garbled (§7.4) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | `offset + limit` over 10 000 (§7.4), more than 16 facets or sort keys, a facet's size, a query limit of §7.1.3 (a filter nested deeper than `max_depth` at every depth, past the reader's bound of §7.1.2 and never closed too) | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
    | The request's `timeout_ms` passed (§7.1.4) | `DEADLINE_EXCEEDED` | `PERSIA_CANCELLED` |
    | A response over `--max-response-bytes` (checked last; "Message sizes", below) | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |

    `timeout_ms` runs from when the search starts on the database's thread, not while it waits for one. A client's
    gRPC deadline is not the search's: when it passes, the client reads tonic's `CANCELLED` ("Errors", below), and
    the server sees a call its client gave up. That deadline does not feed `timeout_ms` (ROADMAP 13.0.42).
  - **Cursors** stay inside the JSON (§7.4): a hit's `cursor` goes into the `search_after` of a later request for
    the same search of the same collection (its page, facets, projection and `explain` may differ). A cursor
    belongs to its snapshot and to its view of the memtable, so one used after a write to its collection (any
    client's), after a commit that publishes a new snapshot, or on another reader node, is refused. Such a commit
    is every one that raises the committed seq (§8.4): a flush, a collection created, changed or dropped (another
    collection too), a merge (§8.5) or a container compaction, the server's own background work included. A
    `Commit` with nothing to flush publishes none and refuses no cursor. A stale cursor answers as a garbled one
    does, `INVALID_ARGUMENT`: a client that reads it for a cursor it did not alter pages again from the top. The
    code does not tell the two apart (ROADMAP 13.0.30).
  - **A client that cancels or disconnects** gets nothing, and the server stops what it can: a search still waiting
    for one of the database's threads is skipped and never runs; one that has started stops at its next check
    (§7.3) and its result is discarded. Reading the documents of a page that was already ranked and writing its
    text are not interrupted. A search writes nothing, so nothing is left behind either way.
- `PutBlob` and `GetBlob` are unary (ROADMAP 13.0.7): the whole blob is one message. They are the embedded
  `put_blob` and `get_blob_range` of the database (§9.6). There are no ranges and no resumed uploads. Streamed blob
  calls (ROADMAP 11.2.5) are new calls beside these, never changes to them.
  - **The blob cap.** One message carries at most the blob cap of blob data: the smaller of 16 MiB (16 777 216
    bytes) and `--max-response-bytes` less 16 bytes ("Message sizes", below; ROADMAP 13.0.12), so 16 MiB at the
    default limits. It is one number for both calls, at most the size a document's text may have (§6.4.1), and a cap
    of the data, not of the message, so it does not move with a request's `mime` and `user_meta`. The 16 bytes are
    what a `GetBlobResponse` adds to its data at most, so a blob within the cap fits a response the server sends.
    `PutBlob` data over the cap, in a message under the request limit ("Message sizes", below), is
    `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`; the status message names the data's size and the cap, and
    `--max-response-bytes` when that flag holds the cap under 16 MiB; nothing is stored. A message over the request
    limit is refused as any message is, before the service sees its data, with the same code and the request limit's
    message. The longest request the cap allows (data of 16 MiB, the longest `mime` and `user_meta` of §9.1, an
    expected id) is 16 814 697 bytes, under the default request limit: at the default limits no request the cap
    allows meets the message's refusal. A `--max-request-bytes` set under the cap gets no rule of its own: a
    `PutBlob` whose message is over it is refused by the message's size, so that server takes the data that fits a
    message, and an operator who lowers the request limit under the cap chose the smaller bound. Every blob
    `PutBlob` took fits a `GetBlob` answer of a server with the same `--max-response-bytes`, whatever that is. A
    blob over the cap is stored and read through the embedded API, or through the streamed calls once they exist; so
    is one that a server run with a larger `--max-response-bytes` stored, which a server with the smaller cap
    refuses to read (`GetBlob`, below).
  - **`PutBlob`** stores `data` as a blob and returns its `BlobRef`, for a document's `blob` object (§6.4.1). Its
    checks come in this order. First the request's own faults, which the server finds before the call waits for
    anything: more than 32 `user_meta` entries (§9.1), `INVALID_ARGUMENT`, whatever their keys, counted before the
    message is decoded ("Message sizes", below; ROADMAP 13.0.34); `data` over the cap; an `expected_blob_id` that is
    not an id (below); a `user_meta` key that appears twice, `INVALID_ARGUMENT` (the embedded options would keep the
    last value, silently), whose message quotes the key, or gives the length of a key over 128 bytes. Then the
    write's: `PutBlob` is a write, so it takes its turn among the writes ("Load", above), the stop refuses it
    ("Errors", below; §14), and a read-only node answers `FAILED_PRECONDITION`. So data over the cap is
    `PERSIA_LIMIT` also during the stop. Then the store's checks, which are the embedded API's, with its codes and
    messages: a `mime` that is not 1 to 255 bytes of printable ASCII, a key that is not 1 to 128 bytes, a value
    over 1024 bytes (§9.1; each `INVALID_ARGUMENT`), and the expected id against the bytes. A blob refused there
    is not stored. An empty `mime` is no `mime` given: the blob gets the embedded default,
    `application/octet-stream`.
  - **Durable when it answers.** `PutBlob` answers once the blob is durable in the pack (§9.3, §9.5 step 1): no
    `Commit` is needed, and the blob is there after a crash. `manifest_seq` is read after the blob is stored, as
    in every call, and a blob does not move it: a blob is not a write of a collection. A call whose client went
    away after the upload started stores the blob all the same.
  - **The same bytes put twice are one blob**, by its id (§9.2). The second answer carries its own call's `mime`
    and `user_meta`, which are no part of a blob's identity, and the stored blob's `chunk_size`; both references
    read the blob. The second put writes nothing to the pack: the server knows the blob's id
    before it writes, and finds it bound (§9.2; ROADMAP 13.0.31). So a client that repeats a put does not make
    `<db>.blobs` grow. Puts of one new blob at the same time can each write it, at most once for each
    thread that runs the database's jobs (§14, `async_threads`): what is left over stays until the next read-write open, or, when another blob was stored after it,
    until a pack rewrite (`persia gc`, §9.5).
  - **A blob no document names** stays until a garbage collection (§9.5), which only `persia gc` runs, on a
    database no server holds: the command takes the writer's lock. The server never collects, and gives a blob no
    expiry. A client puts the document that names the blob (`Put`, whose `blob` object holds the `BlobRef`) before
    anyone runs `persia gc` on the database.
  - **`expected_blob_id`** (§9.6) is an optional field of `PutBlobRequest`: 64 lowercase hex digits, as
    `BlobRef.blob_id`. Any other text, the empty text too, is `INVALID_ARGUMENT`, a refusal the server makes
    itself. An id the bytes do not have is `INVALID_ARGUMENT` with the embedded message, and nothing is stored.
    `PutBlobResponse.expected_blob_id` echoes the id the server checked, and is absent when it checked none: a
    client that sent an id and reads no echo knows that the server did not check it ("Evolution", below), and
    compares the `blob_id` it got with its own. There is no expected size: the message's data is the whole blob.
  - **`GetBlob`** takes a `BlobRef` and returns the blob's bytes, whole. A reference of more than 32 `user_meta`
    entries is refused before the message is decoded, as in `PutBlob`. Then it checks `min_seq`, as `Get` does,
    so a `min_seq` above the newest commit is refused ("Errors", below) also when the reference is absent or
    otherwise broken. In order:

    | Refusal | gRPC code | `persia-error-code` |
    |---|---|---|
    | More than 32 `user_meta` entries, over every `blob_ref` the message writes (the decoder merges them; before it is decoded) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | `min_seq` above the newest commit | `ABORTED` | `PERSIA_CONFLICT` |
    | No `BlobRef` | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | A `blob_id` that is not 64 lowercase hex digits; then a `user_meta` key that appears twice (the server's own checks) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | A reference that breaks a value rule of §9.1, as `persia::blob_ref` refuses it (§9.6): a `chunk_size` of 0 or over 64 MiB, a `size` of more chunks than a blob may have (2^64 − 1 is one), a `mime`, a `user_meta` key or a `user_meta` value outside its limits | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
    | A `size` over the blob cap | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
    | A blob the database does not hold | `NOT_FOUND` | `PERSIA_NOT_FOUND` |
    | A blob the database holds with another `size` or `chunk_size` (§9.6) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |

    An empty `mime` in a `GetBlob` reference is a fault of the fourth row, where an empty `mime` in `PutBlob` is
    the default: a reference carries the `mime` it was returned with. `mime` and `user_meta` are checked for their
    form and compared with nothing. The cap is checked on the `size` the reference gives, before anything is
    queued or read, so a reference over the cap answers `PERSIA_LIMIT` also when the database does not hold its
    blob, and so does a blob over the cap that the embedded API stored, or a server run with a larger
    `--max-response-bytes`. The status message names the `size` and the cap, and `--max-response-bytes` when that
    flag holds the cap under 16 MiB. The size is the caller's value and cannot make the server read more than the
    cap: the read checks the reference against the stored blob before it reads or reserves anything (§9.6). Then the
    server reads the whole blob and reads `manifest_seq` last. The cap is how `GetBlob` keeps the response limit: an
    answer whose data is within the cap is within `--max-response-bytes` ("Message sizes", below), so the call
    checks no length after the read. `GetBlob` is a read: the stop still serves it (§14), and so does a read-only
    node. A client reads a blob over 4 MiB only with its own receive limit raised, as for `Get` ("Message sizes",
    below).
- `Commit` commits every collection (the embedded `Db::commit`); it names none.
- `Stats` returns `manifest_seq` and the block cache's counters (hits, misses, entries, bytes, capacity, as the
  embedded `Db::block_cache_stats`); later counters are added as new fields.

**Load limits.** Three settings of the server bound its load (§14; ROADMAP 13.0.12), beside the write gate and the
flow-control windows of "Load", above. What is over a limit is refused or left waiting outside the server; the
server queues none of it.

- **Connections.** The server holds at most `--max-connections` connections (default 512). It accepts on a listener
  of its own, one connection at a time, and only while it holds fewer than the limit and its reserve for the health
  checks, below: past both a new connection waits in the operating system's listen queue until a connection of the
  server's ends, and is sent nothing meanwhile; past that queue's length the operating system answers no connect. A connection counts from its accept
  until the transport has dropped it. A connection whose peer has sent no byte 10 seconds after its accept is
  closed (a constant): without that, peers that connect and send nothing would hold the limit. Under TLS the byte
  is the first of a request, so the handshake is within the 10 seconds (§12.3). A peer that has
  spoken may then stay idle for as long as it likes, as a client's pooled connection does, and counts. An accept
  that fails is tried again after 100 ms, not at once: for want of file descriptors or memory (`EMFILE`, `ENFILE`,
  `ENOBUFS`, `ENOMEM`) or for any reason the server does not know (ROADMAP 13.0.24: the transport's own loop
  retried with no pause, which took a whole core); the connections the server holds are served meanwhile, and a
  run of such failures is logged as one warning. Only an accept that failed for its own connection, which its peer
  reset or aborted first, is tried again at once: the next one is another connection.
  Beside the limit the server keeps a reserve of 8 connections for the health checks (a constant; "Health", below;
  ROADMAP 13.0.44). While it holds `--max-connections` it still accepts, up to 8 connections more, and such a
  connection serves `/livez` and `/readyz` only: a call on it is answered `UNAVAILABLE` with `PERSIA_TRANSIENT`
  before its request message is read, as a call over the limit below is, and any other request over HTTP/1.1 is
  refused as on every connection ("Health"). A reserve connection is closed 1 second after its accept (a constant),
  whatever it has served, and an answer over HTTP/1.1 on it carries `connection: close`: a client that got one
  connects again, and peers that keep their connections cannot keep the reserve. Whether a connection is of the
  reserve is decided at its accept and never changes: a connection accepted under the limit is never one. So the
  server holds at most `--max-connections` plus 8 connections, and a connection waits in the listen queue only
  when the reserve is held too. On a server that authenticates, a connection that has authenticated nothing gives
  its place to a new one before the reserve is used (§12.3 "What authentication bounds").
- **Concurrent requests.** The server serves at most `--max-concurrent-requests` calls at a time, over all
  connections (default 128). A call over that is answered at once, `UNAVAILABLE` with `PERSIA_TRANSIENT`, before its
  request message is read, and waits nowhere: it is worth retrying with backoff ("Errors", below). What the client
  still sends of a refused call is read and dropped after the answer ("Load", above). A call counts
  from its headers until its response is sent (ROADMAP 13.0.47): until the last byte of the
  response message has left for the connection's socket, or was dropped, because the client reset the stream or the
  connection ended. A tail that the connection has taken into buffers of its own has left too, so it holds no place and is not timed: a last
  frame of under 256 bytes, and under TLS up to 64 KiB. So a `Put` stream counts for as long as it is open, and a client that does not read a response holds the
  call's place, for at most the request timeout, below. A response with no message (every refusal, and every failure of
  a call) holds no place while it is sent. A client that has read the end of a response finds its place free. The same
  number is the most streams one HTTP/2 connection may have open (`SETTINGS_MAX_CONCURRENT_STREAMS`): the transport
  refuses a stream over that itself (`REFUSED_STREAM`), with no status of the service.
- **Request timeout.** `--request-timeout` (default 300 seconds) bounds each wait of a call that is not a job: a
  write's wait for its turn among the writes ("Load", above), and a `Put` stream's wait for its client's next
  message, the first included. Each wait is timed on its own, so a `Put` stream is timed per message and never as a
  whole. The wait for a message ends when the whole message has arrived, so a message that takes longer than the
  timeout to arrive is cut too. A wait that passes the timeout ends the call, `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED`, and nothing of
  that wait was submitted; a `Put` stream's status carries its count. A job is never timed (ADR-0064): a write that
  was submitted runs to its end and is answered, however long it takes, and a read is submitted at once, so the
  setting bounds no read (a `Search` has its own `timeout_ms`, §7.1.4). They are the two waits the stop ends (§14).
  The same timeout bounds the time the request of a unary call takes to arrive (ROADMAP 13.0.41). The transport
  reads a unary call's message, and the end of its stream, before the call's handler runs, so the service times
  that itself, from the call's headers until its handler starts: a call whose message or whose end of stream has
  not arrived by then is answered `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED` and gives its place back, and nothing
  of it was submitted. Without that, a client that sent a call's headers and nothing more held one of the
  `--max-concurrent-requests` for as long as its connection lived. The stop does not end this wait; the stop bound
  does (§14).
  And it bounds the time a response takes to be sent (ROADMAP 13.0.47), counted from the service's answer: a response
  that is not sent by then, because its client does not read, ends the connection, with every other call on it. The
  connection and not the stream, because a peer that does not read its socket would not see the end of a stream
  either. No status says so, since what is left of the response stands before it: the client reads the end of its
  connection, which tonic's client reports as `UNKNOWN`. A client that reads steadily and too slowly for the timeout
  is cut too: at the default, 300 seconds, a response of 17 MiB needs 60 KB/s. What a call whose response was cut did
  is done: a write is applied.
  A client's own deadline (`grpc-timeout`) is kept by the transport, not by the service ("Errors", below).

Three constants of the transport are set beside them. A request's header list is at most 16 384 bytes
(`SETTINGS_MAX_HEADER_LIST_SIZE`, the transport's default, now set explicitly): a call over it is answered by the
transport, HTTP status 431 with no status of the service and no request id, and its connection stays. A connection on which the server had to reset more than 1 024 streams for the peer's protocol
errors is ended (ROADMAP 13.0.36: the transport's library ran with no limit). And the two windows of "Load".

What the server can hold unread follows, at the defaults (computed, not measured): at most 520 connections, the
512 and the health checks' reserve of 8, of 2 MiB each, so 1 040 MiB of request bytes that no call has read, with
the transport's bookkeeping for up to 1 MiB of charged small frames a connection (520 MiB); and at most 128 calls
that each assemble one request message of at most `--max-request-bytes`, 17 MiB, so 2 176 MiB of messages being
read. An operator lowers the three numbers together: the sum is `--max-connections` plus 8, times 2 MiB, and
`--max-concurrent-requests` times `--max-request-bytes`. Under TLS each connection also has the library's record
buffers, which the sum leaves out.
The responses are bounded by the same number of calls, since a call keeps its place until its response is sent: at most
`--max-concurrent-requests` of `--max-response-bytes` each.
What a call holds while it makes its response (a page of hits before it is text, a document) is not in either sum.

**Health.** The server answers two health checks on the port of the gRPC service, as plain HTTP, over HTTP/1.1 and
over HTTP/2 (ROADMAP 13.0.9, 13.0.19): `GET` or `HEAD` of `/livez` and of `/readyz`. An answer is a status with no
body. Any other method on the two paths is 405 with `allow: GET, HEAD`, and any other path is the gRPC service's.

- `/livez` is 200 while the process runs and serves its connections, and 503 once the database is poisoned
  (`Db::is_poisoned`, §8.4), for as long as the process lives (ROADMAP 13.0.43; owner, 2026-12-28). The blob
  pack counts (ROADMAP 13.0.33; owner, 2026-12-30): a node whose pack stopped being written still answers every other
  call, but no `PutBlob` until it is restarted. A poisoned writer needs a restart ("Errors", below), and an
  orchestrator such as Kubernetes restarts a container on its liveness check only: on a failed readiness check it takes the node out and leaves it running, so a poisoned node would
  never come back by itself. The cost: where the poison comes from a disk that is full or broken, the restarted
  server is poisoned again at its first write, or fails its open, and the orchestrator restarts it in a loop, at
  its own backoff, until the disk is seen to. `/livez` says nothing else about the database: a server that is
  starting or stopping is alive.
- `/readyz` is 200 while the server serves calls, and 503 otherwise: while the database opens (recovery is part of
  the open, §8.6), once the stop began (§14; the listener is closed then, so only a connection that is already open
  can ask, and the transport closes an idle HTTP/1.1 connection when it is told of the stop, so such a check reads
  503 or the end of its connection, never 200), and once the database is poisoned, for as long as the process
  lives.
- Both checks ask the database each time (ROADMAP 13.0.46). So they fail from the write that failed on: its own
  answer is `PERSIA_IO` (`PERSIA_POISONED` for a `PutBlob` whose outcome is not known), and a check that starts after it
  reads 503, with no further call. A background commit or
  merge that failed, which no client is told of, fails them too. A check waits for no write that runs: beside a
  long commit it answers what was true before it.
- A health check is not a call: it has no request id, needs no API key and no client certificate (§12.3), and
  takes no place among the `--max-concurrent-requests`, so
  a server at that limit answers its checks. A server at `--max-connections` answers them too (ROADMAP 13.0.44;
  owner, 2026-12-28): it accepts up to 8 connections beyond the limit, the checks' reserve, which serve the two
  checks and nothing else ("Load limits", above). The server cannot know a probe from any other peer before it has
  read a request, so every peer that connects to a server at its limit gets a reserve connection, and a call on it
  is refused. A check waits in the listen queue only while the 8 are held as well; none is held for longer than 1
  second, so peers that connect faster than 8 a second can still make a check wait.

For the checks to be answered while the database opens, the server accepts connections before the open ends
(§14). A call that arrives meanwhile is answered `UNAVAILABLE` with `PERSIA_CLOSED` ("the server is starting")
instead of waiting in the listen queue, and the "listening on" line is logged once the database serves. A stop
that comes during the open stays a stop: the open runs to its end, the database it returns is closed without
having served a write, and the server exits 0.

The server therefore accepts HTTP/1.1 beside HTTP/2, and the transport reads a connection's first bytes to tell
them apart. Over HTTP/1.1 it answers the two checks and nothing else: any other request is refused with 505 (HTTP
Version Not Supported), no body, and reaches no call. That refusal is the server's own, not the transport's: the
transport's library would run a call posted over HTTP/1.1 whatever its content type, so a web page could post a
write to a server on loopback; a call needs HTTP/2, which no browser speaks without TLS. Over HTTP/2 a request that
is not a health check is a call only when its content type is gRPC's: `application/grpc`, in any case, alone or
followed by `+` or `;` and more. Any other content type, or none, is refused with 415 (Unsupported Media Type),
with no body and no request id, before the authentication of §12.3, on every connection, and reaches no call
(ROADMAP 13.0.11). That refusal is the server's own too: a browser speaks HTTP/2 over TLS and posts a form's
content types across origins without asking, so the transport's library would run a call that a web page posted
to a server that serves TLS, with the certificate the browser holds for it. With gRPC's content type a browser
asks first (a CORS preflight: an `OPTIONS` request, which has no such content type and is refused the same way).
Three things
follow for a peer that is no gRPC client (observed with hyper 1.13.1; constants of the transport, not settings):
the server sends nothing to a peer that has not spoken, where it sent its HTTP/2 settings first; a peer that
connected and never spoke is dropped when the stop begins, so it no longer holds the stop to its bound (§14); and
an HTTP/1.1 connection that is kept alive is closed after 30 seconds without a request.

**Message sizes.** Two settings of the server bound a message (§14; ROADMAP 13.0.12): `--max-request-bytes`, the
longest request message the server reads, and `--max-response-bytes`, the longest `Get`, `Search` or `GetBlob`
response it sends. Each is a count of bytes, the request limit from 1 024 to 1 073 741 824 (1 GiB) and the response
limit from 1 024 to 4 294 967 295, and bounds the length a gRPC message's prefix declares: the encoded message,
without the five bytes of the prefix. A message of exactly the limit passes, and one a byte longer is refused. The
response limit's largest value is the largest length a prefix declares, and the smallest value of either keeps the
blob cap above zero ("Calls", above). The request limit's largest value is lower because the transport reserves the
length a request's prefix declares, up to the limit, before any byte of the body (below): a limit of 4 GiB would be
a setting most machines cannot serve, and 1 GiB still raises the default 60 times over.

The request limit is 17 MiB (17 825 792 bytes) by default, and is the same for every call. A request message over it
is refused from its declared length, before its body is read: `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and the
call's `x-request-id` ("Errors", below), for a unary call before its handler runs, for a `Put` when its stream
reaches that message. In `Put` that status also carries the stream's `persia-put-count`, and ends the call ("Calls",
above). The status message is the service's own text: it names the limit and the flag, `--max-request-bytes`, and
not the length the message declared. The default lets through every JSON text the embedded `put_json` takes: a
`PutRequest` with one document of 16 MiB (§6.4.1) is at most 71 bytes longer than the document. It lets through the
longest `PutBlob` request the blob cap allows too ("Calls", above). A limit set lower refuses whatever no longer
fits it, by the message's size and with this code alone: a document `put_json` would take, a schema within its own
4 MiB, a `PutBlob` within the blob cap.

The request limit is the service's, not a call's, and comes before every other check. The two counts of a message's
entries come next, before the message is decoded (below). In a message within both, what is too large is refused by the
rule it breaks, at that rule's place in its call's order ("Calls", above). For a
message, a text, a blob and a response:

| Too large | gRPC code | `persia-error-code` |
|---|---|---|
| A request message over `--max-request-bytes`, of any call | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
| A `Put` message of more than 10 000 documents | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
| A document whose text is over 16 MiB, as `put_json` refuses it (§6.4.1; ROADMAP 10.1.88) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
| A document's text of at most 16 MiB whose binary encoding (§6.4.2) is over 16 MiB | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
| A schema over its own 4 MiB (§6.2.1) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
| A search request's JSON over 1 MiB, as `search_json` refuses it (§7.1.4) | `INVALID_ARGUMENT` | `PERSIA_INVALID_ARGUMENT` |
| `PutBlob` data over the blob cap, or a `GetBlob` reference whose `size` is over it (ROADMAP 13.0.7) | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |
| A `Get` or `Search` response over `--max-response-bytes` | `RESOURCE_EXHAUSTED` | `PERSIA_LIMIT` |

Every row is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` but the three texts that the embedded API refuses for their
length, which keep its code. The first, the second, the blob cap's and the last are refusals the service makes
itself, with its own messages.

Each open call, unary or `Put`, can hold one request message of the limit in the server's memory, beside what it is
decoded to. The transport buffers a whole message and decodes all of it before any handler runs, and an entry of a
list takes two bytes to send and 24 or 48 to hold, so the server counts the entries of a message in its bytes, before
the decoder sees it (ROADMAP 13.0.34): the documents of a `Put` message, and the `user_meta` entries of a `PutBlob` or of
the reference of a `GetBlob`. A message over its cap (10 000, and 32) is refused then, with the refusal "Calls" gives
and the count of all its entries, also when something behind them would not have decoded; a message that breaks off
before it reaches the cap is the decoder's to refuse. No other request has a list. So what a message decodes to is at
most its own length and less than 1 MiB more (computed: 10 000 texts of 24 bytes in a list that doubles as it grows,
and an allocation for each). Lowering `--max-request-bytes` bounds the message itself, at the price of the
longest one a client can send. Raising the flag raises that memory with it, and has a
cost of its own: the transport reserves a message's declared length when its five-byte prefix arrives, before any
byte of the body. On Linux that reservation took no memory until the bytes came (measured, ADR-0079 item 8). Where
an allocator commits memory when it is reserved, a raised limit would let five bytes ask for that much, and where the
system refuses the reservation (strict overcommit, an address-space limit, a declared length above memory and swap)
the allocation fails, which ends the process: with the flag raised that far, five bytes from any peer could stop the
server. Both are inferred from the transport's code, and were not run; the default limit is not affected. The flag's
largest value, 1 GiB, bounds one such reservation and not their sum: every open call can declare one. A prefix
that sets the compressed flag is refused for the flag before its length is looked at, so such a message answers
`INTERNAL` at any length, over the limit too, with no `persia-error-code`; the server takes no compressed message.
That is the transport's answer, and stays: a client sends such a message only against the server's own headers.

The figures are measured by a system test, which prints them (`tests/system/resources.rs` of `persia-server`,
`a_message_of_many_small_entries_is_refused_in_the_memory_of_its_bytes`; ADR-0079 item 11): on Linux, a debug build of the
binary, one request to a server of its own for each figure, a message that is entries and nothing else, as many as
fill the request limit; the figure is the server's peak resident memory (`VmHWM`) after the call less the peak
before it, so it is the transport's buffer of the message. The
figures before are of 2026-12-27, when the count was made after the message was decoded, and `GetBlob`'s of
2026-12-31 (x86-64; a release build for that one):

| Message | At the default, 17 825 792 bytes | At `--max-request-bytes 1048576` | Before, at the default |
|---|---|---|---|
| `Put`: `documents_json` entries with no text, 2 bytes each | 16.6 MiB, about the message | 0.5 MiB | 221 MiB, 13 times the message |
| `PutBlob`: `user_meta` entries with no key and no value, 2 bytes each | 16.8 MiB | 0.6 MiB | 425 MiB, 25 times |
| `PutBlob`: `user_meta` entries with a key and a value of one byte each, 8 bytes each | 16.5 MiB | 0.8 MiB | 255 MiB, 15 times |
| `GetBlob`: `blob_ref` written again and again, each with one empty `user_meta` entry, 4 bytes each | 16.7 MiB | 0.5 MiB | 220 MiB, 13 times |

The test holds each to twice the message and 8 MiB. The count is one walk over the message's keys and lengths: 55 ms
for the 8.9 million entries of the first row, whose decoding took 291 ms, and 0.1 ms for 10 000 documents of 1 700 bytes.

A message over a cap is refused before it waits its turn among the writes; a `Put` message within its cap is held
while its batch waits, its texts and at most 10 000
entries. A `PutBlob` whose client went away while its job was still queued gives its turn among the writes back at
once, but its data stays in the database's queue until one of the database's threads reaches the job: the bound on
the writes submitted ("Load", above) does not bound that memory.

The response limit is 128 MiB (134 217 728 bytes) by default. The server holds three responses to it, the ones that
carry stored data back: `GetResponse`, `SearchResponse` and `GetBlobResponse`. A `Get` or a `Search` whose response
is over the limit is refused, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`. The status message is the service's own
text: it names the limit and the flag, `--max-response-bytes`, and for `Search` the client's levers too, `limit` and
`projection`. It does not name the response's length, which nobody measured: the limit also bounds what the call
builds. The job writes at most the limit less two bytes of text (a response adds a tag and a length to its text, two
bytes at least) and stops at the first byte over it, and a `Search` stops reading the page's documents once their
values alone show that the page is over it (`Collection::get_json_within`, `Collection::search_json_text_within`). So
a refused page has cost its text up to the limit and its documents up to the one that passed the limit, not the page;
a refused `Get` has cost its document, which is read whole, and its text up to the limit. Both calls check the exact
length of the encoded response last, once their work is done and `manifest_seq` is read ("Calls", above). `GetBlob` keeps the limit before it reads, by the blob cap ("Calls", above): the cap is at most the
limit less 16 bytes, and a `GetBlobResponse` is at most 16 bytes longer than its data, the 5 bytes of the data's tag
and length and the 11 of the largest `manifest_seq`. The longest one is 16 777 232 bytes, with data of 16 MiB.

The server checks no other response, so no write is refused for its answer after it was applied. `Put`, `Delete`,
`DropCollection` and `Commit` answer a `manifest_seq` alone, 11 bytes at most; `CreateCollection` answers the stored
schema, about 4 MiB at most (§6.2.1); `PutBlob` its reference, about 37 KiB at most (§9.1); `ListCollections` the
names, at most 64 bytes each (§6.2), as many as there are collections; `Stats` a few numbers. Those are sent
whatever `--max-response-bytes` is.

A `GetResponse` holds the text `get` writes (§6.4.1 "Output"), which can be longer than the text that was put and
longer than `put_json` takes back (ROADMAP 10.1.89): numbers and dates come back in `get`'s own form, and a document
written through the typed embedded API can read back as about six times its encoding, some 96 MiB for an encoding of
16 MiB. The default limit is above that figure, which is computed and not shown to be the longest text a document
can have. A `SearchResponse` holds a page of up to 10 000 hits (§7.4), each with its whole document as `get` writes
it unless `projection` narrows it (§7.5.1), so a page can pass the limit: a client keeps it small with `limit` and
`projection`. A client's own receive limit decides what it reads of a response the server sent: tonic's default is
4 MiB, a response above it fails in the client and not in the server, with the client's own `OUT_OF_RANGE`, and a
client that reads large documents, pages or blobs raises it. A receive limit of 17 MiB reads every blob `GetBlob`
returns, at any setting of the server.

A `GetBlob` in flight holds its answer, up to the blob cap, and the transport's encoded copy of it; a `Get` or a
`Search` in flight holds the text it built, at most the limit, beside the documents it wrote it from. A read takes no
turn among the writes, so the reads in flight multiply that, up to the calls the server takes at once ("Load limits",
above).

**Sequence numbers.** Every response carries `manifest_seq`: the newest committed manifest seq this node had
published when the call returned. It is a lower bound for a later `min_seq`, not the snapshot an answer was read
from: on the writer a read also sees writes that returned but are not committed yet (§8.4), and a write's response
may not include the write. The read-your-writes token is `CommitResponse.manifest_seq`, or any `manifest_seq` read
after that commit. `Get`, `Search`, `GetBlob` and `ListCollections` take `min_seq`: the server answers from a
manifest at least that new, and `0` asks for nothing. How a node behind `min_seq` answers is ROADMAP 13.2.
The server reads `manifest_seq` with `Db::committed_seq` (§8.4) once the call's own work has completed, so a call
that commits (`Commit`, `CreateCollection`, `DropCollection`) returns a seq that includes its commit.

**Errors.** A failed call returns a gRPC status and no response message, so it carries no `manifest_seq`. Its code
follows the embedded `ErrorCode` (`docs/sdk/c-abi.md`):

| `ErrorCode` | gRPC code |
|---|---|
| `NotFound` | `NOT_FOUND` |
| `AlreadyExists` | `ALREADY_EXISTS` |
| `Conflict` | `ABORTED` |
| `InvalidArgument` | `INVALID_ARGUMENT` |
| `Corrupt` | `DATA_LOSS` |
| `Unsupported`, `ReadOnly` | `FAILED_PRECONDITION` |
| `Io`, `Denied` (the node's credentials at its object store, never the caller's) (and `Busy`, `Panic`, which Rust never returns) | `INTERNAL` |
| `Transient`, `Closed`, `Poisoned` | `UNAVAILABLE` |
| `Limit` | `RESOURCE_EXHAUSTED` |
| `Cancelled` | `DEADLINE_EXCEEDED` |
| `Unauthenticated` (the server's own, §12.3: the embedded API never returns it) | `UNAUTHENTICATED` |

The metadata key `persia-error-code` holds the code's name (`PERSIA_NOT_FOUND`, ...). It is the stable part to branch
on, since several codes share a gRPC code. The service's own refusals carry it too: a node that is starting or stopping
answers `UNAVAILABLE` with `PERSIA_CLOSED`; a `min_seq` above the newest commit of a read-write node (whose seqs come
from no other node until ROADMAP 13.2) answers `ABORTED` with `PERSIA_CONFLICT`; an absent `BlobRef`, a blob id that is
not 64 lowercase hex digits (`BlobRef.blob_id`, `expected_blob_id`), more than 32 `user_meta` entries, a `user_meta`
key that appears twice, or a `Put` message with no documents, answers `INVALID_ARGUMENT` with
`PERSIA_INVALID_ARGUMENT`; a request message over `--max-request-bytes`, a `Put` message of more than 10 000
documents, blob data over the blob cap, a `GetBlob` reference whose `size` is over it, or a `Get` or `Search`
response over `--max-response-bytes`, answers `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` ("Calls" and "Message sizes",
above); a call over `--max-concurrent-requests`, or on a connection of the health checks' reserve, answers
`UNAVAILABLE` with `PERSIA_TRANSIENT`, and a wait that passed `--request-timeout`, the wait for a unary call's
request included, `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED` ("Load limits", above); a call without the key or
the client certificate the server asks for, `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED` (§12.3); the message
of each is the
service's own text, since no embedded call refused the request. A client meets a
starting node while the database opens, since the server accepts before its open ends ("Health", above). A stopping
node (§14) answers `PERSIA_CLOSED` to a write that reaches the service once the stop began, to a call that is still
open at the stop bound unless it has queued a write, to every call that reaches the service after the bound, and to a
read whose job was still queued when the database closed. A unary write that is answered `PERSIA_CLOSED` was not
applied: one that was is answered with its result, also during the stop (§14; ROADMAP 13.0.50). During a stop a client can also read the transport's
refusals, which carry none of the service's keys and whose code is the client library's (observed with a tonic 0.14
client: a refused connection is `UNAVAILABLE`, a call started on a connection that was told to go away `CANCELLED`, a
stream that the shutdown's last-stream id leaves out `INTERNAL` ("h2 protocol error"), and a call whose connection
the server closed with no status `UNKNOWN`; that mapping depends on how the client is built, and tonic promises none
of it). The stop makes them rare and cannot exclude them (ROADMAP 13.0.10). Measured over 100 stops of a server
under four client loops, each loop ending at its first failed call: 400 of 400 loops ended on `PERSIA_CLOSED`; with
the transport told at the signal, as before, 131 did, 233 read a refused connection, 33 `INTERNAL`, 2 `UNKNOWN` and
1 `CANCELLED`. What is left is the call that a client starts just as its connection is told to go away, which is 50
ms after the last call of any client or at the stop bound (§14): the transport ignores a stream that arrives once
its peer has acknowledged the shutdown, so the service never sees that call and no status of its own can be
written for it; and a client that calls a stopped server's address reads a refused connection. A client treats
`UNAVAILABLE`, `CANCELLED`, `INTERNAL` and `UNKNOWN` from a server that is being stopped as "not known to be
applied", below (ROADMAP 13.0.45). The
server serves every call of `persia.proto` (ROADMAP 13.0.7 wired the last two), so no status of the service's own is
`UNIMPLEMENTED`: from this server that code means that the method is not one of the protocol's, as a client built from
a later `persia.proto` would find, or that the call's `grpc-encoding` names a compression, which the server takes from no
client; it comes from tonic, without the key and, in `Put`, without a count, since no handler ran. tonic's other
handling before or around the service has no key either: a message that does not decode (`INTERNAL`), a client deadline that passed
(`CANCELLED`). In a `Put` stream the first, and a stream that ends inside a message (`INTERNAL`), reach the handler,
which returns them with their code and message unchanged and adds `persia-put-count` ("Calls", above); they still
carry no `persia-error-code`. A passed client deadline carries none of the three keys. A request message over
`--max-request-bytes` is not among them: the transport refuses it from its declared length, and the client reads the
service's own refusal above, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, the request id and, in a `Put` stream, the
count ("Message sizes", above). So no status of this server is `OUT_OF_RANGE`: a tonic client that reads that code
met its own receive limit, on a response longer than that limit admits.

A write that is refused because the database's file, or its blob pack, was moved, removed or replaced under the server
(§4.5.3, §9.3) is `ABORTED` with `PERSIA_CONFLICT`, and `DATA_LOSS` with `PERSIA_CORRUPT` when the file was cut or grown;
the status has the fixed text and the log the path. The node is not poisoned, so `/livez` and `/readyz` stay 200 (owner,
2026-12-30): reads are served, and a restart would not bring the file back but, where it was removed, create an empty
database in its place. An operator learns of it from the log, one `ERROR` line for each refused call and one for the
background commits.

Only `UNAVAILABLE` is worth retrying
blindly, with backoff, as only
`Transient` is in the embedded API; a poisoned writer stays unavailable until it is restarted, and `/readyz` and `/livez`
fail from the failure that poisoned it on ("Health", above).
A client's own deadline (`grpc-timeout`) is kept by the transport and not by the service (decided, ROADMAP
13.0.42). tonic times every call that carries one, whatever the server's settings, and when the deadline passes it
drops the call's handler and answers `CANCELLED` with the message "Timeout expired" and none of the three keys.
For the server the call then ended as one its client reset. It gives its place among the calls back at that
moment. A write that was not submitted yet, or whose job was still queued, never runs; a write whose job had
started runs to its end and is applied, with nobody left to answer; a `Search` or a `Get` that is running is
cancelled at its next check; a `Put` stream keeps what it had put ("Calls", above). So a client whose deadline
passed on a write does not know whether it was applied, as the next paragraph says. The service does not answer
first with a status of its own (`DEADLINE_EXCEEDED` with `PERSIA_CANCELLED`, the id and the count): its timer
would race tonic's, of the same length. The deadline changes neither `--request-timeout`, whose waits end with the
service's status when they are the shorter ("Load limits", above), nor a search's `timeout_ms`.

A write whose client gave up (`CANCELLED`, `DEADLINE_EXCEEDED`), that failed with `UNAVAILABLE`, `INTERNAL` or
`DATA_LOSS`, or whose connection was closed with no status (`UNKNOWN` at a tonic client), may have been applied: a
retried `Put` replaces the same documents, a retried `Delete` succeeds again, a retried `PutBlob` answers the same
blob (one blob by its id), and a retried `CreateCollection` may answer `ALREADY_EXISTS`.

The status message is for people and not stable. For the codes a request causes (`NOT_FOUND`, `ALREADY_EXISTS`,
`INVALID_ARGUMENT`, `RESOURCE_EXHAUSTED`, `FAILED_PRECONDITION`, `DEADLINE_EXCEEDED`), it is the embedded error's
message, the same text the embedded API gives. For the others it names the code and the request id: the embedded
message, which may name the server's files, is logged by the server under that id. The server decides from the
code alone, so the embedded API keeps two failures of its storage layers out of those codes (ROADMAP 13.0.22;
ADR-0063, amended): an object the store lacks, and a key, a range or an argument a storage layer refuses, are `Io`
(`INTERNAL`), not `NotFound` or `InvalidArgument`. Their status names no key and no path, and the cause is in the
log under the request id. A blob chunk object (§9.4) that its manifest names and the store lacks is `Corrupt`
(`DATA_LOSS`), as it was. A blob whose manifest object the store lacks is `NotFound` (`NOT_FOUND`), as a reference
that names no stored blob is (§9.5). What a remote reader answers for a segment object it does not find is ROADMAP
12.3.1 and 13.2.5. A stored document that does not fit its collection's schema when it is written as JSON is `Io`
as well. A message is cut to 1024 bytes at a character boundary.

**Request ids.** A request may carry the metadata key `x-request-id`: 1 to 128 bytes of `A`–`Z`, `a`–`z`, `0`–`9`,
`-`, `_`, `.`, `:`. The server replaces an absent one, or one that breaks that rule, with an id of its own: 32
lowercase hex digits, unique within the process and not secret. Every response the service produces, success or
failure, returns the id it used as `x-request-id`, and the call's `tracing` span records it (§12.4). Statuses tonic
produces around the service (a passed client deadline, an overload refusal) have none, and neither have the
refusals that are plain HTTP (505 and 415, "Health", above). On a success the id is in the
response's initial metadata. On a failure it travels with the status, next to `persia-error-code`: a failed call is
a Trailers-Only response, whose fields a client other than tonic reads as trailing metadata.

**Evolution.** Field numbers are never reused: a removed field's number and name become `reserved`. Every enum starts
with a `*_UNSPECIFIED = 0` value. The file imports nothing (no well-known types). An older server skips a request
field it does not know, so a request field whose loss would weaken a guarantee (a durability level, an expected blob
id) is either echoed in the response, so the client sees what it got, or gated by a capability the server
advertises. The expected blob id is echoed: `PutBlobResponse.expected_blob_id` (ROADMAP 13.0.7; "Calls", above).
`persia.v1` stays the package through the 0.x releases, which may still break it (docs/stability.md);
after 1.0 an incompatible change is a new package, `persia.v2`, served beside v1. The message limits are a server's
settings, not the protocol's ("Message sizes", above; §14): two servers of one `persia.proto` may refuse different
sizes. So are the limits on load ("Load limits", above).

### 12.3 Auth and transport security

The embedded API has neither: whoever can open the file reads and writes it. The server has three settings, each
off until its flag is given (§14; ROADMAP 13.0.11; ADR-0080): TLS, API keys, and client certificates (mTLS). Every
file they name is read once, before the server binds its address; a change needs a restart (ROADMAP 13.0.51). A
file that cannot be read, or that breaks its rule below, ends the start with exit status 1 and a message that
names the file and, for a key file, the line, and never what the file holds. Each file is at most 1 MiB: the
server reads no more than that and one byte of it, whatever the file is.

**TLS.** `--tls-cert <PATH>` and `--tls-key <PATH>`, both or neither. The first is a PEM file of the server's
certificate followed by the rest of its chain, the second a PEM file of that certificate's private key, not
encrypted (PKCS#8, PKCS#1 or SEC1). With them the port serves TLS only, versions 1.2 and 1.3: a peer that speaks
cleartext to it fails its handshake and is served nothing. Without them the port serves cleartext only. The library
is rustls on the ring provider, which the server installs as the process's default at its start (ADR-0078 bans the
others); the cipher suites are that provider's defaults. The key exchange groups are X25519, P-256 and P-384. The
server takes X25519 from every client that offers it; from any other, P-384 before P-256 (the library's own choice,
which would also take P-384 before X25519, at more than the rest of a handshake costs the server). A client whose
first guess is another group makes one more round trip. None is post-quantum. One certificate answers every name: the server does not use the name a client asks for (SNI). The library
reads it all the same, and fails the handshake of a peer whose name is not a host name.

The server offers two protocols in the handshake (ALPN), `h2` and `http/1.1`, and a peer that names neither of them
fails its handshake; a peer that offers none is served by its first bytes, as over cleartext. So the health checks
of §12.2 are answered over TLS on the same port, over HTTP/2 and over HTTP/1.1, and a probe that does not verify
the certificate (Kubernetes' `httpGet` with `scheme: HTTPS`) needs nothing else. Everything of §12.2 holds over
TLS as it does over cleartext: the limits, the request ids, the stop.

The handshake is the server's own step between the accept and the transport, one task a connection, so a peer that
is slow at it delays no other. A connection counts against `--max-connections` from its accept, its handshake
included, and the 10 seconds of §12.2 "Load limits" cover the handshake too: a connection whose peer has not
finished the handshake and sent the first byte of a request 10 seconds after the accept is closed. A connection of
the health checks' reserve still lives 1 second, handshake included. A handshake that fails is logged at `debug`
and no higher, with the library's reason; a peer can make the server log nothing above that level by failing
handshakes. The library's own log records are not written, at any level: at `warn` they hold what a peer sent
before it authenticated anything (an alert, a server name that is not one). A handshake in progress when the stop
begins is dropped with its connection (§14).

**API keys.** `--api-keys-file <PATH>` names a file of the keys' SHA-256 digests, not of the keys: one entry a
line, `sha256:` and 64 lowercase hex digits, the digest of the key's bytes (`printf %s "$KEY" | sha256sum`). A line
that is empty or starts with `#` is skipped; a line may end in CR LF; any other line is refused, with no space
before, inside or after an entry. The file holds at least one entry and at most 1 024, in at most 1 MiB; an entry
that appears twice counts twice. A key is 32 to 512 visible ASCII characters (0x21 to 0x7E) that its owner drew at
random, with at least 128 bits (`openssl rand -hex 32`): SHA-256 is fast, so the file protects a random key and
would not protect a password. Every key may call everything (scopes, enforced filters and expiry are ROADMAP
11.4.10 to 11.4.12).

With a key file, a call carries the header `authorization: Bearer <key>`: the scheme in any case, one space, the
key. A call with no such header, with more than one `authorization` header, with a key outside the rule above, or
with a key whose digest the file does not hold, is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED` (code
16 of `docs/sdk/c-abi.md`, which the embedded API never returns) and the call's request id. The refusal is made at
the call's headers: before any message of the call is read, before the call takes a place among the
`--max-concurrent-requests`, and before the refusal of a call on a connection of the health checks' reserve, so the
refusal of a call with no key is the same whatever the server's load. (A connection of the reserve is still told
`connection: close` and closed after 1 second, key or no key: that much shows a peer that the server is at
`--max-connections`.) Nothing of a refused call is applied. The status says the
same for every cause; the cause's kind (no header, a malformed one, an unknown key) is logged at `debug`. Every
call of `persia.proto` needs a key, `Stats` included. The health checks need none: `/livez` and `/readyz` say
whether the server is alive and ready, to anyone.

The server compares the digest of the key it was sent with every digest of the file, and the comparison is written
so that its time does not depend on where they differ or on which entry matched; no test measures that, and what a
peer could time is the digest of its own guess against a stored digest, which tells it nothing of a key. It never
writes a key: not to a log at any level, not into a status, not into a span, not into a debug output, and it takes
the header out of the request before the call's handler sees it. The digests are not printed either.

**Client certificates (mTLS).** `--tls-client-ca <PATH>`, with the two TLS flags: a PEM file of one or more CA
certificates. The handshake then asks the peer for a certificate and does not require one, so a probe that has
none still reads the health checks. A peer that presents a certificate which does not chain to one of those CAs,
or is not valid at that time, fails its handshake. So does a peer that sends more than 2 certificates beside its own
(a constant; ROADMAP 13.0.53, 13.0.56), a root it sends along included, and it reads the TLS alert
`certificate_unknown`: a chain of clients has one or two intermediates, a root is the server's to have, and each
certificate the server verifies costs it before the peer has authenticated anything. A call on a connection whose
peer presented no certificate is refused as a call with no key is: `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED`, at its headers. With a key file
too, a call needs both, the certificate and the key. A certificate is not mapped to an identity: any certificate
of those CAs that is one for clients may call everything (the library refuses one whose extended key usage does
not include client authentication, a server's certificate for one), and its names are not read. No revocation
list is read: a certificate is taken back by replacing the CA. Every certificate of the file is a trust anchor,
whatever its extensions say: the server does not check that it is a CA's. With a client CA the server resumes no
TLS session, so each connection's certificate is verified at its own handshake: a resumed session would carry the
certificate its first handshake verified, also after that certificate expired. A certificate is verified at the
handshake only: a connection made with a valid certificate is served for as long as it stays open, also after the
certificate expired.

**The listen rule.** The server refuses to start on an address that is not loopback with neither a key file nor a
client CA: a usage error (exit status 2), unless `--allow-unauthenticated` is given, a flag that says so by name
and does nothing else. It is refused together with `--api-keys-file` or `--tls-client-ca`, which it would
contradict. TLS alone authenticates no client, so it does not satisfy the rule. An address that is not loopback is
any address `--listen` takes other than `127.0.0.0/8` and `::1`; the unspecified addresses (`0.0.0.0`, `::`) and an
IPv4 address mapped into IPv6 are not loopback. Two starts log a warning: a key file without TLS on an address that
is not loopback (the keys travel in cleartext), and `--allow-unauthenticated` on such an address (whoever reaches
it may call everything). On loopback the server starts with no authentication, as before: the default.

**What authentication bounds.** On a server that authenticates (a key file or a client CA), a connection that has
authenticated nothing keeps its place only while there is room (ROADMAP 13.0.53). When the server holds
`--max-connections` and a new connection comes, the server ends one that has authenticated nothing, and the new one
takes its place: of the address that has the most such connections, the oldest; of two addresses that have as many,
the one whose oldest connection is older. An address is an IPv4 address, also one mapped into IPv6, or the first 64
bits of an IPv6 address. A connection has authenticated once one of its calls has been admitted (its key, and its
certificate where one is asked for); where a certificate is all the server asks for, once its handshake has verified
one. From then on it is never ended for another, for as long as it lives. So peers with no credentials keep out no
client of another address, however many connections they open. Of an address with several connections that have
authenticated nothing, its own oldest goes first: a client that opens many at once, or one behind the same proxy,
NAT or load balancer as such peers, may lose its connection before its first call, and connects again; under a
steady flood from its own address it may lose that one too (measured: 10 of 40 calls, 256 handshakes at a time
against `--max-connections 64`). The connection that is ended is closed with no word, whatever it was
doing: a handshake, a health check. When every connection has authenticated, a new one is of the health checks'
reserve, as on a server that authenticates nobody, where nothing changes (§12.2 "Load limits"). It is also of the
reserve when the place does not come free within 100 ms.

A connection that keeps failing is slowed (ROADMAP 13.0.52): after 16 calls in a row on it that were refused for
their credentials, each further such refusal on it is sent 1 second after the call (both are constants). The server
delays no call that is admitted, also while refusals of its connection wait, and such a call starts the count again. A refusal that
waits takes no place among the calls, holds its stream, and is sent at once when the stop begins. So one connection
reads at most `--max-concurrent-requests` such refusals a second, its limit of open streams; while they hold all of
them, a client's next call on that connection waits in the client. The count is a
connection's and not an address's: many clients may share one address, and a peer that connects again starts with 16
free attempts, at the price of a connection and its handshake. What bounds guessing is still the key's 128 bits.

**What authentication does not bound.** A peer with no key, or with no certificate, still holds a connection once it
has spoken, for as long as nobody takes its place, up to `--max-connections` of them, and on each the request bytes its
flow-control windows admit unread (§12.2 "Load limits"); it can open calls, each refused at its headers; and it
can ask the health checks. It takes no place among the calls, and of a refused call's
message the server reads and drops at most 64 KiB (§12.2 "Load"). A
client that has not made its first call is one of those a new connection may replace: a client that connects long
before it calls may find its connection closed, and connects again. Each handshake costs the server a signature with
its private key, and with a client CA the verification of the chain the peer presents, before the peer has
authenticated anything. That work runs on the threads that serve the calls, and the server does not bound how many
handshakes it makes at a time beyond its connections. Measured on 2026-12-30 (one core of a desktop x86-64, a
release build; processor time of the server per handshake): 0.39 ms with a P-256 certificate, 1.2 ms with an
RSA-2048 one; a client that offers no X25519 makes the server take P-384, 1 ms more. The worst chain found, 2
intermediates with keys of their own that carry the CA's name as the client's issuer does, costs 6.0 ms under a CA
with a P-384 key, since the library tries every order of them, and 12.0 ms when the file holds two CAs of that name,
as during a rotation: as much again for each CA of one name (ROADMAP 13.0.56; the chain is a test's fixture). A
client's `Stats`, 0.17 ms at the 99th percentile alone, took 4.4 ms beside a peer that made 64 plain handshakes at a
time without a pause, and 4.0 and 5.5 ms beside 16 at a time with that chain, under one such CA and two. The
memory of a connection is not in the sum of §12.2 "Load limits" either: 7 to 12 KiB for one that sent nothing, 67 KiB for one
that sent 64 KiB of a `ClientHello`, 25 KiB for an idle HTTP/2 connection over TLS and 17 KiB in cleartext. The server
keeps no count of an address and refuses none: failed attempts slow the connection they come on, and a failed
handshake is counted nowhere. A call whose content type is not gRPC's
is refused before any of this (§12.2 "Health"), so a web page cannot post a call to a server that serves TLS.

### 12.4 Observability
`tracing` spans + OpenTelemetry export; Prometheus `/metrics`
(query latency histograms by relaxation level, cache hit ratio, segments/collection, merge backlog, WAL bytes,
replica lag, blob throughput). Structured JSON logs. Relaxation counters per collection (§7.6 "Metrics": queries,
relaxed, still empty, and queries per hit-step level) are read from the engine's `RelaxationStats` and exported as
Prometheus counters with a `collection` label (and a `level` label for the histogram); the engine's `relaxed search`
debug event is a `tracing` event the server's subscriber logs or drops by level (ROADMAP 8.3.3, M11).

---

## 13. SDKs

Two client families are planned. They are not interchangeable, and neither is implemented. The embedded
Rust facade they would sit beside is the `persia` crate (`crates/persia`, ROADMAP M10): `Db` and
`Collection`, and with the cargo feature `async`, `AsyncDb` and `AsyncCollection` (ADR-0064).

### 13.1 Embedded bindings (Go, TypeScript)

A Go or TypeScript program opens a `.persia` file in-process, the way the Rust `Db` API does (ROADMAP M10,
SPEC §8, §9.6, §14). Every language uses the open rule in §8.1: the call creates the container and any
missing parent directories; an option turns creation off (`OpenOptions::create_if_missing(false)`, Go
`WithCreate(false)`, TypeScript `{ create: false }`, C `PERSIA_OPEN_MUST_EXIST`); read-only is its own mode
and does not create the file (`read_only(true)`, `WithReadOnly`, `{ readOnly: true }`,
`PERSIA_OPEN_READ_ONLY`). Read-only wins when creation is also requested, including the default: that
combination is not an error, nothing is created, and a missing path fails. The binding strategy is ADR-0018 (proposed): one crate, `persia-ffi`, exposes a C
ABI. Go links it with cgo and a static library by default, and may instead dynamically load the shared
library under the `persia_purego` build tag with `CGO_ENABLED=0` (Unix `Dlopen`, Windows `LoadLibrary`).
TypeScript calls the safe Rust API through N-API. wazero
is not a binding. A later WASM build for browsers and edge isolates is a separate package and is not the
first release. The design is `docs/sdk/`.

These bindings add no on-disk bytes. A file written by Rust, Go, or TypeScript is the same file (§15).
They are blocked on the embedded API (M10). They do not replace the `persia` crate.

### 13.2 Network clients (Rust, Go, TypeScript)

- **Rust** (`sdk/rust`, crate `persia-client`) and **Go** (`sdk/go`, module `persia-go`).
- Generated stubs from `persia-proto` + thin idiomatic layer: connection pooling, client-side load balancing
  (shard-aware for writes), retries with backoff on idempotent ops, deadlines, batching, blob streaming helpers.
- **TypeScript** (package `@persiadb/client`, ROADMAP 14.5) speaks the HTTP/JSON API (§12.1) instead of gRPC, and
  runs the conformance suite below through its own adapter. It needs the HTTP/JSON gateway (ROADMAP 11.3.1).
- A **shared conformance suite** (language-neutral scenarios in YAML/JSON) runs against the network clients and the
  server in CI.
  The embedded bindings (§13.1) reuse that scenario format with a `transport` field once it exists (ROADMAP 14.1);
  they do not wait on the server to test a local file.
- Semantic versioning; SDK ↔ server compatibility matrix documented. The embedded packages version
  separately (ABI, file format, language module); see ADR-0018.

---

## 14. Configuration

Embedded: builder options (`OpenOptions`), sensible defaults, no files. `Db::open(path)` creates the
container and any missing parent directories when the path does not exist (§8.1). `create_if_missing` defaults
to true; `false` requires the container to exist and creates nothing. `read_only` opens an existing
container and does not create it. Read-only wins when `create_if_missing` is also true (§8.1).
Server: flags → env (`PERSIA_*`) → optional TOML. Defaults MUST be production-safe.
Until ROADMAP 11.4.1 the server takes flags only: `--db <PATH>` (required; the open rule of §8.1, so a missing
container is created), `--must-exist` (create nothing), `--listen <IP:PORT>` (default `127.0.0.1:7878`, loopback: an
address that is not loopback needs authentication or `--allow-unauthenticated`, below; port 0 picks a free one), `--log-level`
(`error`|`warn`|`info`|`debug`|`trace`, default `info`, plain text to standard error), `--max-request-bytes <BYTES>`
(default `17825792`, 17 MiB: the longest request message the server reads), `--max-response-bytes <BYTES>` (default
`134217728`, 128 MiB: the longest `Get`, `Search` or `GetBlob` response it sends), `--version`. The two sizes are
the message limits of §12.2 "Message sizes" (ROADMAP 13.0.12). Each takes a count of bytes written in decimal digits
alone: `--max-request-bytes` from 1 024 to 1 073 741 824 (1 GiB: the transport reserves the length a request's prefix
declares, up to the limit, §12.2), `--max-response-bytes` from 1 024 to 4 294 967 295 (the largest length a gRPC
message's prefix declares). No sign, no separator and no unit suffix: a value of another form or outside its flag's
range is a usage error. The blob cap follows from
`--max-response-bytes`: the smaller of 16 MiB and that limit less 16 bytes (§12.2). Raising `--max-request-bytes`
raises the memory one request message can take in the server, and lowering it is the operator's bound on that memory
(§12.2). Three more flags are the limits on load of §12.2 "Load limits" (ROADMAP 13.0.12), each a count in decimal
digits alone, with no sign, separator or unit: `--max-connections <COUNT>` (default `512`, from 1 to 65 536: the
connections the server holds), `--max-concurrent-requests <COUNT>` (default `128`, from 1 to 65 536: the calls it
serves at a time, and the streams of one connection) and `--request-timeout <SECONDS>` (default `300`, from 1 to
86 400: the longest a call waits for its turn among the writes, for its client's next message, or for the request
of a unary call, and the longest a client may take to read a response, §12.2 "Load limits"). A value of another form or outside its flag's range is a usage error. `--shutdown-timeout <SECONDS>`
(default `5`, from 1 to 86 400, in the same form) is the stop bound, below (ROADMAP 13.0.10). Five flags are those
of §12.3 (ROADMAP 13.0.11), each off unless given: `--tls-cert <PATH>` and `--tls-key <PATH>` (the server's
certificate chain and its private key, PEM; both or neither, and with them the port serves TLS only),
`--tls-client-ca <PATH>` (the CAs of the client certificates, PEM; with the two TLS flags only),
`--api-keys-file <PATH>` (the SHA-256 digests of the API keys, one a line) and `--allow-unauthenticated` (start on
an address that is not loopback with neither a key file nor a client CA; refused together with either). One flag
without the flag it needs, two that contradict each other, or an address that is not loopback with no
authentication and without `--allow-unauthenticated`, is a usage error. No key and no private key is ever a flag's
value: a process's arguments can be read by other users of its machine, so each is a file, which the server reads
once at its start and whose mode it does not check. The process needs a
file descriptor for each connection beside those of its database, and holds up to 8 connections more than
`--max-connections` (the health checks' reserve, §12.2 "Load limits"), so `--max-connections` plus 8 belongs under
the descriptor limit it runs with; where it is not, the server waits and accepts again once a descriptor is free
(§12.2). It serves read-write only until ROADMAP 13.2.
It reads the files of §12.3, then binds its address, then opens the database, so a file it refuses binds nothing
and an address in use creates no file; it accepts connections from
the bind on, and answers the health checks `/livez` and `/readyz` on the same port while the database opens and
afterwards (§12.2 "Health"; ROADMAP 13.0.9). An open that fails ends the server with the open's exit status, below,
once the connections it accepted meanwhile have ended, or at the stop bound and the second that follows it.
It stops on SIGINT or SIGTERM (Ctrl-C on Windows), in this order (ROADMAP 13.0.20, 13.0.10; ADR-0079 item 14). It
closes its listener, so a connection it has not accepted is refused by the operating system, and a connection whose
TLS handshake has not finished is dropped (§12.3).
From then on a write (`Put`, `Delete`, `PutBlob`, `Commit`, `CreateCollection`, `DropCollection`) that reaches the
service is refused with `UNAVAILABLE` and `PERSIA_CLOSED` and is not applied (a request message of a unary call over
`--max-request-bytes` is refused for its size first, and a `PutBlob` whose request has a fault of its own is
answered for that fault first: blob data over the blob cap is `PERSIA_LIMIT` during the stop too, §12.2); a read
(`Get`, `Search`, `GetBlob`, `ListCollections`, `Stats`) is still served, and so is a call in
flight, until the stop bound. An open `Put` stream reads no
further message: it is answered, once the batch it is applying has returned, with `PERSIA_CLOSED` and its count
(§12.2).

The transport is told of the stop once no call has been in flight for 50 milliseconds (a constant), and at the
bound at the latest: only then is each connection sent the shutdown (HTTP/2's `GOAWAY`, with a `PING`). Until then a
call that a client starts reaches the service, where a write reads `PERSIA_CLOSED`: clients learn of the stop from
the service's status, and stop calling, before their connections are told to go away. Told at the signal instead, a
client's library fails the calls that race the shutdown with statuses of its own (§12.2 "Errors", with the measured
counts). The cost: a stop lasts at least those 50 ms, and clients that keep calling, reads included, hold it to the
bound, so an operator who needs a short stop under load lowers the bound. `/readyz` is 503 from the signal on (§12.2
"Health"), so whatever routes clients by it stops sending them.

The server waits for its connections to end, for at most the stop bound: `--shutdown-timeout`, 5 seconds by default,
counted from the signal. A connection with no call in flight ends when its peer acknowledges the shutdown, so only a
peer that never answers or a call that has not ended holds the wait to the bound; a peer that connected and never
sent a byte is dropped when the transport is told (§12.2 "Health").

At the bound the transport is told, if it was not, and the service answers every call that is still open,
`UNAVAILABLE` with `PERSIA_CLOSED` and the call's request id, in one frame that also ends the call's stream,
whatever its client is still sending: a unary call whose request has not arrived, a read whose job is queued or
running. That drops the call: a job still queued never runs, and a `Search` or a `Get` that is running is cancelled
and stops at its next check (§7.3; ADR-0064); any other read that is running runs to its end, and its result is
discarded. One kind of call is not answered so, a call that has queued a write: a write that started runs to its end
(ADR-0064), so the call is awaited, and its own handler answers it once its job has ended, with the write's own
result (ROADMAP 13.0.50): a unary write (`Delete`, `PutBlob`, `Commit`, `CreateCollection`, `DropCollection`) is
answered as at any other time, with the `manifest_seq` read after its job, and a `Put` stream with `PERSIA_CLOSED`
and the count of what it put, which the bound's answer would lack. A call that reaches the service after the bound
is answered `PERSIA_CLOSED` at its headers, whatever it asks, and is not started: also while the node is still
stopping because the close waits for a write in flight (below; ROADMAP 13.0.50), on a connection that is still open.
Only a call that was in flight when the bound passed is asked first, so an answer it has at that moment is sent
instead of the bound's. A stop that reached its bound logs one warning.

At the bound, or earlier once every connection has ended, the server closes the database, and first it waits for
the writes in flight (ROADMAP 13.0.50). A write holds its place among the writes (§12.2 "Load") from before its job
is queued until its handler has read its answer, and the database is closed only once every place is free: a write
queued before the stop runs, also one whose job had not started at the bound, and its handler reads the answer's
`manifest_seq` from a database that is still open. No write takes a place during that wait: the stop refuses
them. A write whose call its client has reset holds no place: its job is skipped if it had not started (ADR-0064).
Then a read's job that is still queued is refused with `PERSIA_CLOSED`, a job that is running runs to its end, and
the final commit is made. The close is never cut and the bound does not cover it, so the writes in flight at the
bound, at most as many as the server submits at a time, hold the stop past it for as long as they take, and a read
that is running holds it until it stops or ends. After a close that followed the
bound, the server serves its connections for 1 second more (a constant), or until the last of them has ended: a
call that reaches the service in that time is answered `PERSIA_CLOSED`, an answer that was not written yet is
written, and a connection whose peer acknowledges the shutdown ends in order. A connection still
open after it ends with the process, with no status, which a client's library reports in its own way (§12.2
"Errors"). Three things the bound's answer cannot reach: a call whose response had begun, its headers sent and its
body held by a client that reads slowly, is cut with its connection; the transport has no shutdown to send over
HTTP/1.1, or to a peer it has read nothing from, so such a connection is closed with no word; and an answer that
its client did not read within that second is lost with the connection. A write in flight at the bound is applied,
and its client reads its result, a `Put` stream `PERSIA_CLOSED` with a count that includes it, or a closed
connection where the answer was not written in that second: a client that read no status does not know whether its
write was applied, and a client that read `PERSIA_CLOSED` for a unary write knows that it was not (§12.2
"Errors"). The server
exits 0, also when the bound cut the wait. Whoever sends the signal and kills after a grace period allows for the
bound, for the writes in flight at the bound, for the final commit and for that second.

A second signal ends the waits (ROADMAP 13.0.10): the bound passes at once, so the calls still open are answered as
at the bound, the writes in flight run to their end, the ones still queued included (above), the database is closed with its final commit, and the
server exits without the second that follows a bound, so an answer not yet written is lost with its connection. The
close is not cut by any signal. The server still exits 0, and signals after the second change nothing.

A signal in the first milliseconds of the process can be lost (ROADMAP 13.0.25). The server installs its signal
handlers first of all, before it binds, and a signal that arrives while they are being installed may neither end
the process nor stop it: the server then serves until the next signal, which stops it as a first one (measured: 3 of
1 999 starts that were signalled at a random point of their first 8 ms). The windows are in the libraries that
install the handlers (read in tokio 1.55.0 and signal-hook-registry 1.4.9, not confirmed with a debugger): a
handler replaces the signal's default action before its listener exists. Closing them needs the two signals blocked
while the handlers are installed, an operating-system call the server does not make (owner, 2026-12-28). So whoever
stops a server it has just started signals again when the server does not stop; an orchestrator's second signal,
the kill after its grace period, ends such a server, and the database is crash safe (§8), so nothing that was
acknowledged is lost by it.

A log line that cannot be written is dropped. Exit status: 2 for a usage error, 3
when the open fails on corrupt bytes, 1 for any other failure (a file of §12.3 that cannot be read or breaks its
rule is one; so is a close that fails, as it does when the database's file was moved, removed, replaced or cut under
the server and is still not back, §4.5.3).
`PERSIA_LIB` is not a server knob. It is a runtime variable of the Go embedded SDK only
(`persia_purego`, `docs/sdk/go.md`): the path of the shared library, read when that package's `Open`
runs. The server does not read it, and a future server knob must not take that name.
Key knobs: `memtable_bytes`, `commit_interval`, `fsync_policy`, `merge_threads`, `merge.*` (§8.5), `compaction.*`
(§4.6), `search_threads`,
`cache_ram_bytes`, `cache_disk_path/bytes`, `block_size`, `blob_chunk_size`, `relax.*`, `query.*` (limits, §7.1.3).
Defaults: `memtable_bytes` 64 MiB (with a 10 s idle flush), `commit_interval` 60 s (§8.2 step 3); `merge_threads` 1
(0 merges on the writer's thread); `merge.*` as in §8.5; `compaction.dead_space_percent` 40 and
`compaction.min_dead_bytes` 1 MiB, `compaction.automatic` on (§4.6).
`block_cache_bytes`, the size of a database's cache of decoded blocks (§10.6; `OpenOptions::block_cache_bytes`,
apart from `cache_ram_bytes` and `cache_disk_*`, the caches of remote reads): unset, half the container's length at
the open, at least 64 MiB, measured (ROADMAP 15.2.4 as revised by 15.2.25, ADR-0070 amended; the engine's first
value was a fixed 8 MiB); every size is accepted, taken as it is, and 0 keeps nothing.
Embedded only, with the cargo feature `async`: `async_threads`, the threads of a database's async pool
(`OpenOptions::async_threads`), default `min(4, cores)`, 0 refused at open (ADR-0064); the server sets
`min(4, cores)` itself until ROADMAP 11.4.1 and bounds the writes it submits at a time from it: one fewer, and at
least one (§12.2).

**The image.** The repository's `Dockerfile` builds the server's container image (ROADMAP 13.0.14); none is
published yet (ROADMAP 13.0.15). It has two stages: the official Rust image at the pinned toolchain builds
`persia-server` with `--locked`, and the binary is copied into distroless `cc` (Debian 12: glibc, libgcc, the CA
certificates, no shell and no package manager). Both base images are pinned by the digest of their multi-arch
index. The image's user is `65532:65532` (distroless's `nonroot`), in numbers, so that an orchestrator can check
that it is not root. The server writes to its database and nowhere else, and in the image the database is on the
volume `/data`, so the root filesystem can be read-only (`docker run --read-only`, Kubernetes'
`readOnlyRootFilesystem`) and the container needs no capability. The image declares no `HEALTHCHECK`: it holds
nothing to probe with, and an orchestrator asks `/livez` and `/readyz` (§12.2 "Health"). Its stop signal is
SIGTERM, the server's stop (above); the grace period of a stop must be longer than `--shutdown-timeout`, the
writes in flight at the bound and the final commit after them. `/data` in the image belongs to that user, and a
new named volume of Docker takes that owner; a bind mount or a Kubernetes volume must be writable by uid 65532
itself (its owner, or `fsGroup: 65532`). The image's default arguments are `--db /data/app.persia --listen 0.0.0.0:7878`: an address
beyond loopback, as a container needs, and so refused by themselves (exit status 2, §12.3) until `--api-keys-file`,
a client CA or `--allow-unauthenticated` is added; arguments given to the container replace the whole list.
`docker-compose.yml` is an example of one node (ROADMAP 11.5.2): the image built from the repository, the database
on a named volume, a key file mounted as a secret, the port published on the host's loopback only (the example
serves cleartext), a read-only root filesystem and no capabilities. `just image` builds the image and tests the
image's properties on containers it starts with a read-only root filesystem and no capabilities; of the example it
checks what `docker compose config` resolves it to (the key file's flag and secret, the volume, the loopback port,
the read-only root, every capability dropped and none added) and does not start it. It is not part of `just
check`, as it needs Docker and the network. `cargo test -p xtask` holds the Dockerfile to the pinned toolchain, a
locked build, the digests, the user and the absent `HEALTHCHECK`.

---

## 15. Versioning and compatibility

- Two version numbers. The **release version** (`MAJOR.MINOR.PATCH`, shared by every crate of the workspace, the
  server and the CLI) follows Semantic Versioning for the Rust API of `persia` and the server's HTTP API. The
  **format version** below is the on-disk format's own, and a release names the one it writes. What a major, a minor
  and a patch release may change in each of the three, and what holds before 1.0, is `docs/stability.md`
  (ROADMAP 10.5.8); the format rows there restate this section and never loosen it.
- `format_major` bump = breaking; readers reject. `format_minor` bump = additive: a writer of an older minor may
  still write (and rewrite, SPEC §4.6) a newer-minor container, so anything an older writer could not maintain must
  be gated by a `rocompat_flags` bit instead. Readers never branch on `format_minor`, only on flags (ADR-0008).
- `incompat_flags` for features old readers cannot handle; `rocompat_flags` for read-only-safe features.
- Each segment records its own format version ⇒ mixed-version databases are valid; compaction upgrades gradually.
- Golden files live **in the crate whose tests own them**, under `crates/<owner>/tests/fixtures/<family>/v<version>/`
  (ROADMAP 10.1.55, ADR-0063): a published crate's package ships its tests with every file they read, so a test of
  the published crate runs from the package alone. The families and their owners: `format` (`persia-format`),
  `manifest`, `tombstones`, `wal`, `segment` and `database` (`persia-engine`), `blob-manifest`, `blob-pack` and
  `blob-lease` (`persia-blob`), `local` (`persia-storage`). A test of another crate that needs a family reads a
  byte-equal copy under its own `tests/fixtures/<family>/` (`persia-storage`'s container tests read `format/v1.0`,
  `persia-cli`'s segment tests four files of `segment/v1.0`); a repo check (`cargo test -p xtask`) requires each copy
  to equal the owner's file byte for byte, and no golden family at the repository root. `.gitattributes` marks every
  `tests/fixtures/` tree binary.
- Golden files for every released format version live in `crates/persia-format/tests/fixtures/format/v<major>.<minor>/`
  and are kept forever, and CI opens them: a release reads them, or, before 1.0, refuses those of a version it no
  longer reads, which its test then checks (the last point below). `cargo xtask fixtures` writes (and CI checks) only
  the directory of the version the build writes; for a released version it writes only the files the directory lacks
  and rewrites none (its list of released versions, `RELEASED` in `xtask/src/fixtures.rs`, is held by a repo check to
  the format versions the changelog's released sections name).
- Encodings that live inside frames or objects rather than in the container layout have their own version field and
  golden files under `<owner>/tests/fixtures/<encoding>/v<version>/` (manifests: `crates/persia-engine/tests/fixtures/manifest/v1/`, ADR-0024; tombstone sidecars: `crates/persia-engine/tests/fixtures/tombstones/v1/`, ADR-0030; writer leases: `crates/persia-engine/tests/fixtures/lease/v1/`, ADR-0083; the objects of a remote log: `crates/persia-engine/tests/fixtures/log-object/v1/`, ADR-0082; blob manifests: `crates/persia-blob/tests/fixtures/blob-manifest/v1/`, ADR-0035),
  checked by the owning crate's tests; missing ones are written on request (`PERSIA_WRITE_MANIFEST_FIXTURES=1`, `PERSIA_WRITE_TOMBSTONE_FIXTURES=1`, `PERSIA_WRITE_LEASE_FIXTURES=1`, `PERSIA_WRITE_LOG_OBJECT_FIXTURES=1`, `PERSIA_WRITE_BLOB_MANIFEST_FIXTURES=1`),
  existing ones never.
- Whole databases written by the engine's commit path, which exercise every encoding inside a container together,
  live in `crates/persia-engine/tests/fixtures/database/v<major>.<minor>/` (container format version), checked by `persia-engine`'s tests
  and written on request when missing (`PERSIA_WRITE_DATABASE_FIXTURES=1`; ROADMAP 6.3.8). `blob-ref.persia` holds a
  segment whose `BlobRef` has `user_meta`, and a WAL record after the last commit; `tombstones.persia` (ROADMAP 6.4.3)
  three segments, two versions of one tombstone sidecar, and a delete in the WAL. `emptied.persia` (ROADMAP 6.4.6): the same
  commits, whose third removes the segment it empties instead of writing its second sidecar. Since ROADMAP 15.2.26
  (`IdList` and `BlobRefs` blocks uncompressed, §5.3.6) the byte-stable files of the first and last are
  `blob-ref-raw-ids.persia` and `emptied-raw-ids.persia`; `blob-ref.persia` and `emptied.persia`, an older writer's,
  are kept and only opened, as `tombstones.persia` is. Since ROADMAP 15.2.33 (`skip_pairs`, the first `incompat_flags`
  bit, §5.3.2) the byte-stable files are `blob-ref-skip-pairs.persia` and `emptied-skip-pairs.persia`, and the
  `-raw-ids` files join the ones kept and only opened; likewise the golden segments `segment/v1.0/basic.pseg` and
  `multiblock.pseg` (40-byte entries, flags 0) are kept and opened, and `basic-skip-pairs.pseg` and
  `multiblock-skip-pairs.pseg` pin today's writer. A flag, not a version: SPEC §15 reserves `format_minor` for
  additive changes, and a reader of the old layout cannot read the new one.
- A format version is frozen once a release writes it, a release before 1.0 included: `v0.1.0-alpha` (2026-12-14)
  froze format 1.0 (ROADMAP 10.5.28). Until then its layout may be amended in place by an ADR (e.g. ADR-0008). After
  that, a layout change never reuses the frozen version and flags: it sets an `incompat_flags` or `rocompat_flags`
  bit, bumps `format_major`, or bumps the version of the encoding it changes, so that a release that does not know
  the change never misreads the file: it refuses it, or, for a `rocompat_flags` bit, reads it without rewriting what
  it does not know (§4.2, §5.1). A `format_minor` bump alone is no such guard, since readers never branch on it. The
  frozen version's golden files stay byte for byte, and the change adds its own beside them (as `skip_pairs` did,
  above).
- Until v1.0 there is no compatibility promise across released versions: a later `0.x` release may stop reading a
  frozen layout, and then refuses it as unsupported, never misreads it. From v1.0 on a release reads every format
  version a release since v1.0 wrote (`docs/stability.md`): that promise starts with the v1.0 release (ROADMAP
  15.5.2, "Format 1.0 freeze"), while the bytes of format 1.0 stopped changing at `v0.1.0-alpha`.

---

## 16. Quality requirements

### 16.1 Testing (normative)
- Unit + property tests for every primitive and round-trip.
- Fuzz targets for: frame reader, superblock, segment footer, each section decoder, query parser, WAL replay.
- **Differential testing**: random operation sequences (put/delete/commit/merge/reopen/crash) executed against the engine and the
  reference model; results (hit sets, scores within epsilon) MUST match.
- **Crash testing**: fault-injecting `Storage` (torn writes, dropped fsync, partial uploads, reordering) and `kill -9` loops.
  `FaultyStorage` wraps any backend and injects errors, latency, torn and dropped writes, and applied writes whose
  response is lost, on a schedule scripted per call or drawn from a seed, so a failure replays from its seed when
  the calls are made in a deterministic order (e.g. one thread).
  A crash fault models process death: that call (applied or not) and every later one fail. In volatile mode, which
  breaks the durability §10.1 promises on purpose, acknowledged writes stay readable but unsynced until the test
  syncs them, and a crash loses a seeded subset: a suffix of all unsynced writes (an ordered write-back cache, which
  correctly ordered software survives), or a suffix per object (writes to different objects reordered, to check
  that the damage is detected rather than a panic). A crash never undoes an object another writer has replaced since.
- **Storage conformance**: every `Storage` backend passes one shared suite of the §10.1 contract, including a
  model-based random operation sequence and concurrent `put_if_absent` races.
- Integration against MinIO, fake-gcs-server, Azurite via docker-compose.
- Synthetic load + soak tests, relevance regression suite (fixed corpora + judged queries; nDCG@10 per query and its
  mean gated in CI against a recorded baseline, with a tolerance of one unit of its last recorded digit (0.0001). A move beyond that fails in either direction, so an improvement updates the baseline on purpose, and a changed query set or order fails (docs/benchmarks.md).
- Relaxation quality gate (ROADMAP 8.4.3): synthetic corpora and typo and term-drop queries of 1 to 3 words with
  known ground truth (the documents holding every word a query meant), searched through the cascade (§7.6) on a
  budget clock that never moves. It fails when, with the collection's default settings, any query has no hit; when,
  with `fallback: "none"`, more than 2% have none; or when the first-relaxed-hit precision (of the queries whose first
  hit a step after L0 found, the share whose first hit is a document the query meant) falls more than 2 points below
  a baseline recorded in the repository (`crates/persia-engine-tests/tests/relax_quality/baseline.txt`). A rise passes;
  a query count other than the baseline's fails too, as a changed suite. The baseline is recorded again only on
  purpose, the PR saying why it moved. A small fixed-seed suite runs in every test run, a larger one over more seeds
  in the extended tests. A second test asserts a hit for every synthetic query with the default settings over several
  corpus shapes, query lengths and index layouts.

### 16.2 Performance (targets, to be validated by benchmarks — not promises)
| Metric | Target |
|---|---|
| Query p50 (warm, 10M short docs, 1 node) | < 10 ms |
| Query p99 (warm) | < 50 ms |
| Cold namespace first query (object storage) | < 500 ms |
| Indexing throughput (1 writer) | ≥ 50k docs/s (short docs) |
| Open time (1 GB db, local) | < 100 ms |
| Recovery after crash | proportional to WAL size, < 5 s for 64 MiB WAL |

### 16.3 Benchmarks
Reproducible harness (`benches/`, dataset download scripts, pinned configs), tracked in CI for regressions (> 5% fails).
Comparison against other engines is reported with methodology, never cherry-picked.
`persia bench` (ROADMAP 10.4.3) is not part of that harness. It is a quick local check: a seeded synthetic corpus
indexed into a new database in a scratch directory the command creates and removes, then a seeded query mix, reported
as documents per second, the commit time and latency percentiles per kind of query (text, or `--json`, keys in the
README's command-line section). The same seed gives the same corpus and queries, and the same hits while no query is
`truncated`: the relaxation budget (§7.6) reads the wall clock, so each kind reports how many of its queries it
truncated. Its numbers are local guidance only and are never a published result: its help and
its output say so, and reproducible numbers, with their method, go in `docs/benchmarks.md`.

---

## 17. Security considerations

- Treat every byte read from disk/network as hostile (fuzzing; bounds-checked parsing; decompression-bomb limits).
- Limits: max doc size, max field count, max query terms, max fuzzy expansions, max result window.
- A cursor token (§7.4) is client-held input like any other: checksummed against damage, not authenticated, decoded
  without panicking, and checked against the search it is given to.
- Path traversal safe (collection/blob names validated); no shelling out.
- Secrets never logged; redaction in debug output of storage config. The server takes an API key and a TLS private
  key from a file, never as a flag's value; it keeps digests of the keys, and writes no key to a log, a status or a
  span (§12.3).
- Supply chain: `cargo deny`, `cargo audit`, pinned toolchain, reproducible container builds, SBOM. A release's
  prebuilt archives come with a checksum file and a keyless signature of it and of each archive, made by the release
  workflow and checked with the commands of `docs/releasing.md` (ADR-0077).

---

## 18. Open questions (track as ADRs)

1. ~~Blob hash~~: resolved by ADR-0002, SHA-256 (§9.1).
2. Single blob per document vs many (`blobs: []`) in v1.
3. ~~Tombstone sidecar format vs copy-on-write segment footers~~: resolved by ADR-0030, full-set sidecars (§8.3).
4. Positions: always-on vs opt-in (current: opt-in).
5. Resharding strategy (split-by-hash-range using immutable segments + filtering merge).
6. Vector search layout (IVF-style clusters in segments) — reserve `incompat_flags` bit.
7. Language analyzers scope for v1 (en, es, pt first).
8. ~~Blob upload staging and expected id~~: resolved by ADR-0034, upload-id staging bound by a blob manifest (§9.2–§9.6).
9. ~~Pack durability order~~: resolved by ADR-0049 (ROADMAP 9.2.2): one sync per blob. `bind` appends the
   `BlobIndex` frame after the chunks staged before it, syncs the pack's data, writes and syncs its inactive slot, and
   only then returns `Bound`; the first blob also creates the pack durably (§9.3: file with header and superblock
   synced, then its own directory sync, not shared with the container's). The blob is therefore durable before any
   document that references it is logged, at every WAL durability (§9.5, §9.6), so a `Buffered` or `Async` document
   promises nothing more about its blob, and the pack's index covers a blob before any container byte references it
   (which a live copy relies on, §4.8). A crash test (ROADMAP 9.5.4) covers it.
10. ~~Pack rewrite (GC) under readers, Windows included~~: resolved by ADR-0052 (ROADMAP 9.5.2; §9.3). The writer
    copies the live blobs into `<name>.persia.blobs.tmp.<nonce>.<n>` (a pack creation's temporary name, which a
    read-write open sweeps, ROADMAP 9.2.6), syncs it, renames it over the pack and syncs the directory, never a
    rewrite in place, so the path names a complete old or new pack at every instant. On Windows the rename over a
    file that readers hold open or mapped succeeds on NTFS (ADR-0016 item 2) and those readers keep the old bytes;
    where it fails the rewrite fails without harm. The container's writer lock covers the pack. (a) answered by
    ADR-0049: readers compare `(pack_id, generation)`. `PackStore::refresh` needs no reopen or remap of its own when it returns
    `PackReplaced` (ROADMAP 9.2.13). `ReadOnlyBlobDatabase::refresh` reopens the pack read-only. (b) answered: the writer holds its mutex from the start of the copy through
    the directory sync, and re-checks the pin set under that lock (`unless_pinned`) before the rename, so nothing is
    bound into the new pack before that sync succeeds; a failed sync poisons the handle, which has moved to the new
    file (a crash may bring back either; both are complete); confirmed by crash tests (ROADMAP 9.5.4). The kept
    manifests are written again from the bytes the old frames held, so `upload_id` and each chunk's CRC32C are
    unchanged and a live reader does not see `Corrupt` for a blob the rewrite kept. (c) answered for the writer
    process: a `get_blob` stream in the writer reads on, because the handle swaps file and index at once and looks
    every chunk up by id, and it pins its blob (§9.5). A read-only handle in another process keeps the file it opened
    only until `refresh` returns `PackReplaced` and does not reopen it. `ReadOnlyBlobDatabase::refresh` reopens the pack
    at that path.
    The mark keeps every blob a reader in the writer process can still name (§9.5), including one a non-durable
    `Buffered` or `Async` delete or replace would revive after a crash. A read-only handle in another process holds a
    reader lease (§9.3, ADR-0054); a remote reader lagging the writer is ROADMAP 13.2.4: readers pin old manifests while queries run, and GC respects reader
    leases and the grace period. Remote blob GC under those nodes is ROADMAP 13.2.5.
