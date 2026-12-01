# ADR-0014: A read-write open quarantines a corrupt tail unless it may hold acknowledged writes

- Status: accepted; amended 2026-11-30 (ROADMAP 15.2.27: a cut commit's Segment, TombstoneSidecar or Manifest frame
  after the stop is never acknowledged, whatever its `frame_seq`)
- Date: 2026-10-16
- Related: SPEC §4.4, §4.5, §4.5.1, §8.2; ADR-0009, ADR-0013; ROADMAP 2.4.10, 15.2.27

## Context

The scan from `log_end` ends in *corruption* (ADR-0009) when the frame at the stop offset `o` is invalid and
non-zero bytes follow, or when a whole frame breaks the `frame_seq` run (ADR-0013). Until now a read-write open
then failed (`CorruptTail`), so a database whose writer crashed during an append whose pages reached the disk out
of order (delayed allocation, a lost first sector) could not be written again without manual work, although no
acknowledged data was at stake. The bytes alone cannot tell that crash from a damaged synced frame, but
`frame_seq` narrows it: a valid frame after `o` whose `frame_seq` is lower than the one expected at `o` can never
be acknowledged data of this file's run.

## Decision

On a scan that ends in corruption at `o`, a read-write open searches `o..end` for valid frames, trying every
8-aligned offset that holds the frame magic (frames are 8-aligned) and skipping valid frames whole. Then:

1. A valid frame with `frame_seq` ≥ the one expected at `o`, or a frame valid but for flags this build does not know
   (a newer writer's, which nothing may truncate, SPEC §4.4), may be an acknowledged write (a synced WAL frame behind a
   damaged one): the open fails with `CorruptTail`, naming that frame's offset, and changes nothing. A caller may ask
   for `Repair::Quarantine`, which treats it like case 3.
2. Only zeros and stale frames (`frame_seq` below the expected one): truncated at `o` like a torn tail. (A cut
   commit's frames are case 3, see the 2026-11-30 amendment.)
3. Anything else: the bytes `o..end` are first copied to `<name>.quarantine.<o as 16 hex digits>.<nonce>.<n>` next to the
   container, the copy is synced and its directory synced; only then is the container truncated at `o` and synced.
   The open reports the copy's path (`Recovery::quarantined`).

The search and the copy read in 64 KiB chunks. Every 8-aligned word holding the magic is checked as a frame, which
reads the extent its header claims, so a hostile tail could make the search quadratic: it may read at most four times
the tail's length, and past that budget nothing is known and the open fails as in case 1 (without an offset). A container opened without a path (`open_on`) has nowhere to put a
copy: case 3 fails like case 1, without an offset. A read-only open never changes anything (unchanged).

## Consequences

- The common crash patterns no longer block writers; nothing that might be acknowledged is lost silently, and the
  bytes that are removed are kept in a file the operator can inspect or delete.
- A crash at any step leaves the container unchanged, or truncated with a durable quarantine copy (tested on the
  simulated file system, ROADMAP 2.4.11).
- Quarantine files accumulate if corruption recurs; they are never removed by Persia (a `persia` CLI command may list
  them, together with the stale temporary files of ROADMAP 2.4.15).
- After a truncation at `o`, new frames are numbered on from the `frame_seq` expected at `o`, so they reuse values that
  frames in the quarantine file may carry: the quarantine file is evidence, not a WAL to re-apply as is.
- A frame inside the garbage that happens to look valid with a high `frame_seq` (e.g. a container stored as a
  payload) makes the open refuse: a false alarm, never a loss.

## Alternatives considered

- **Always refuse** (the previous behavior): safe but turns an ordinary crash into an outage.
- **Truncate without a copy when no candidate frame exists**: the bytes might be a damaged synced frame whose loss
  an operator would want to investigate; the copy costs little.
- **Resume the scan after the damaged frame** (skip it and keep later frames): would replay a WAL with a hole in it;
  the engine cannot know what the lost frame held.

## Amendment (2026-11-30): a cut commit's frames after the stop are never acknowledged (ROADMAP 15.2.27)

Found by the crash test of ROADMAP 15.2.26 (`crates/persia-engine/tests/mark_only.rs`,
`a_crash_at_any_write_of_its_replay_time_flushes_keeps_the_mark_the_writers`, "call 9 of 14, Seeded(9)"; triaged
in `docs/perf/2026-11-30-record-reads.md` §4): a flush commit's step 1 (SPEC §4.5) appends a Segment frame and a
TombstoneSidecar frame and its `fdatasync` fails; a crash whose write-back reorders the two leaves the segment torn
at `log_end` and the sidecar valid behind it. Decision 1 above called the sidecar `MayBeAcknowledged`, its
`frame_seq` being at least the expected one, and the open refused under `Repair::Safe`, though nothing acknowledged
was at stake: both frames belong to a commit whose superblock slot was never written. The same state is reachable
with any commit whose step 1 appends two or more frames, and whether a given sweep reaches it depends on the frames'
sizes (a 16-byte change in the segment flipped it).

1. **Decision 1 is for the frames a sync alone acknowledges.** A WalChunk frame is acknowledged when its group's
   `fdatasync` returns (SPEC §4.5, §8.2), so one behind a damaged frame may be an acknowledged write and the rule
   stands for it. A Segment, TombstoneSidecar or Manifest frame is acknowledged only by its commit's step 3; after
   `log_end` it belongs to a commit cut before that step, so it holds no acknowledged write whatever its
   `frame_seq`, so it never decides case 1. The search skips such a frame whole and goes on behind it: a WalChunk
   frame there at or above the expected `frame_seq` still decides case 1.
2. **Such a frame is case 3, not case 2: copied aside, never discarded.** The frame is not itself acknowledged,
   but its payload may be the only surviving copy of acknowledged records: a synced WAL frame at `o`, damaged to
   zeros, whose records a later flush wrote into the segment behind it. The classifier cannot tell that from a
   stop at the cut commit's own torn frame, so "the WAL still holds them" is not something it can rely on, and
   the Consequences above (nothing that might be acknowledged is lost silently; the bytes removed are kept in a
   file) apply. The tail is quarantined, then truncated; without a path (`open_on`) it still fails, as case 3
   does. What changes is only that a `Repair::Safe` open with a path no longer refuses the state the crash test
   found; the embedded API always opens with a path.
   **The loss this accepts.** Before, a synced WAL frame at `o` damaged after its sync (media corruption, not a
   crash), with only a cut commit's frames behind it, made a `Repair::Safe` open refuse; now it opens, and that
   frame's acknowledged records are only in the quarantine file (in the cut segment's payload, if the flush
   covered them). Refusing only that case would need the classifier to know which WAL records a cut commit's
   Segment or Manifest frame covers: the damaged frame's header is covered only by the CRC in its trailer, so its
   kind cannot be trusted, and a segment's or manifest's payload is the engine's format, which `persia-storage`
   does not read. That would take a format change (e.g. the WAL range a commit covers in a frame header) for a
   case outside the crash model, so the loss is accepted, made visible instead: the open logs a warning with the
   container's path, `o` and the bytes copied, and `Db::quarantined` names the file. Pinned by
   `container_tail.rs` invariant 7.
3. **Padding, blob and unknown kinds stay under decision 1.** No writer of a container appends a Padding frame
   today, blob kinds belong to the pack, and an unknown kind is a newer writer's: nothing here vouches for them, so
   a valid one at or above the expected `frame_seq` keeps the open refusing. A false alarm, never a loss.
4. **Tests**: `crates/persia-storage/tests/container_tail.rs` (invariant 6: both crash shapes for each kind order
   quarantined then truncated, and refused without a path; a WAL or Padding frame behind a cut commit's frame still
   kept) and `crates/persia-engine/tests/database_crash.rs`
   (invariant 6: a flush cut at every mutating call of its commit on a simulated file system, the triaged state
   reached by seeded crashes, the writer's open succeeding and keeping every acknowledged write, shown to fail first
   with the sidecar named). SPEC §4.4 and §4.5 say the rule.
5. **It assumes `log_end` is the newest slot's.** Every Segment, TombstoneSidecar or Manifest frame after a
   `log_end` is a cut commit's only if that `log_end` comes from the newest slot written. A newer slot damaged
   later, so that recovery picks the older one, leaves a committed commit's frames after the older `log_end`; this
   rule would quarantine and truncate them. That is outside the contract, as SPEC §4.7 says of a slot damaged
   later; SPEC §4.4 says so too.
