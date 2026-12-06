# ADR-0072: A database's open leaves each FST's structure and values to its first use

- Status: proposed
- Date: 2026-12-05
- Related: SPEC §5.3, §5.3.1, §5.3.6, §7 (interruption), §8.6, §10.6; ROADMAP 15.2.12, 15.2.13; ADR-0027
  (decisions 3 and 12), ADR-0032, ADR-0033, ADR-0010, ADR-0060; `docs/perf/2026-12-05-cold-open.md`

## Context

`Segment::open` checked every FST of the segment in full before it returned:
- the raw section's CRC;
- `fst_check`, the structure SPEC §5.3 lists ("header version 3; nodes laid out back to back …; and a key count equal
  to the keys the nodes hold");
- `check_fst_values`, a stream over every key: each `TermDict` value is the term's rank (§5.3.1), each `IdMap` value
  a distinct docid below `doc_count` (§5.3, §5.3.6).

15.2.12 measured the cold read-write open of the 200k index at 244.4 ms (`docs/perf/2026-12-05-cold-open.md` §2):
- the structure check and the value walk of its 18 FSTs: **71.6 ms of CPU**, the same warm or cold (§3.2);
- the frame read and its CRC: 169.9 ms;
- everything else together: under 3 ms.

SPEC requires the frame check at open (§8.7.1). For an FST it says "a reader checks an FST's structure before using
it" (§5.3), and states the value rules without saying when they are checked. Doing both at open was a choice, and
ADR-0027 decision 12 assumed it ("walking it at open costs keys × path length").

A database opens every segment, but a query reads only the `TermDict`s of the fields it searches. The `IdMap` is read:
- by an id lookup (`get`);
- by a commit's tombstone planning (`plan_sidecars`);
- by every search's views once the memtable holds an id written after the last commit (`Snapshot::views` looks each
  such id up in every segment to hide its older copy).

The open paid for checks that a session may need much later, or never.

## Decision

1. **The open sequence (SPEC §8.6) checks each FST's raw CRC; the structure check and the value walk run at the
   FST's first use.**
   - `Segment::terms` checks the field's `TermDict` before it returns the index, and `Segment::docid_of` checks the
     `IdMap` before the lookup.
   - The check is the one the open ran, unchanged: `fst_check` with the key length bound, the key count against the
     `TermInfo` records (a `TermDict`) or `doc_count` (the `IdMap`), and the value walk.
   - It runs once per opened segment, whichever reader thread comes first (a `OnceLock`).
   - This applies to the database's open, the read-only open, and a read-only handle's full reload, which is an open
     (ADR-0060).
2. **A damaged FST is never used.** The check's result is kept with the FST: a corruption is returned by the use
   that found it and by every use after, as the same `ReadError::Section` the open returned before. A reader can
   never see a partially checked map. The check must never call back into the first-use path (the `OnceLock` would
   deadlock), and must fail only for what the bytes are, since its result is kept for the segment's lifetime.
3. **What a database publishes or takes in after its open is checked when it does, as before.** Its FSTs are checked
   before it becomes visible, so a query after a publish never pays for the walk:
   - a flush's segment;
   - a merge's segment;
   - the new segments of an incremental refresh.

   Only the open sequence, whose cost 15.2.12 measured, is lazy. A schema evolution's reopen of a segment
   (`Segment::reopen`, SPEC §6.2.4) keeps each FST's kept result: a check depends on the bytes alone, never on the
   schema, so an FST checked before the evolution is not checked again, and one found damaged stays a corruption.
4. **A merge checks every FST of its inputs** before it reads them. A merge reads its inputs' `TermDict`s through
   `terms`, but never their `IdMap`s (the output's is rebuilt from the `IdList`). Without this, damage in an input's
   `IdMap` that the open used to report would disappear unreported with the input.
5. **What the open still checks, all of it at open as before:**
   - the frame (SPEC §4.4, §8.7.1);
   - the footer, its CRC first (§5.1);
   - the section table and padding;
   - which sections are present (§5.3);
   - every block table's CRC (§5.2);
   - every raw section's CRC;
   - the record arrays' shape, with the first block of `DocStore` and `IdList`;
   - a `TermInfo` stream's length, which must be whole 56-byte records and belong to a field with a `TermDict`;
   - the footer's `segment_id` and `doc_count` against the manifest entry (§8.7.1).

   Behind a valid frame CRC, only damage with a matching raw CRC changes where it is reported: a writer's bug, or
   bytes changed under a mapping (ADR-0010). Such damage moves from the open to the first read.
6. **`Segment::verify` checks every FST**, whether or not its other checks would reach it. `persia verify` and a
   merge worker's verifying open (ADR-0032) still check every byte.
7. **The first-use check runs to its end**, like reading a page's documents: SPEC §7's interruption checks do not
   cut it. It is one walk per FST and segment after the open, never again while that segment stays open.
8. **No format change.** Every byte keeps its checksum. Only the time of the structural check changes.

## Evidence

The numbers quoted in this ADR come from `docs/perf/2026-12-05-cold-open.md` (§2, §3.2, §9) and
`docs/benchmarks/compare-2026-12-05-200k-after-15.2.13.md`, where each names its run and file: internal, single
desktop, not publishable (BENCHMARKS.md §1, §12).

## Consequences

- The open no longer walks the FSTs: the 15.2.12 finding puts them at 71.6 ms of the 200k index's 244 ms cold open.
  The first query of each searched field pays for that field's `TermDict` in every segment (the body field's are
  most of the 71.6 ms on the 200k index). The first `get`, commit or search with memtable ids pays for the `IdMap`.
  That is a cost moved to the first query, not removed.
- A segment whose FST is damaged behind valid CRCs now opens:
  - A damaged `TermDict` fails every query of its field and nothing else.
  - A damaged `IdMap` fails every `get`. Once the memtable holds an id written after the last commit, it also fails
    every search of the collection and every commit. A failed commit leaves the database as it was; writes still
    reach the WAL.
  - `verify` reports both, as before.
  - A read-only handle whose incremental refresh meets a newly committed segment with a damaged FST fails that
    refresh, and every refresh after it the same way (decision 3). A fresh open of the same file succeeds, being an
    open.
- The corruption tests (`tests/segment/sections.rs`, `fst_damage.rs`) find the same damage, now at the first read
  (`At::Read`, and a check that every later use fails too). `tests/database_replay.rs` invariant 5 checks this through
  a real container: the open succeeds, the first query (or `get`) is corruption, and so is every one after.
- `persia compact` copies segment frames as they are, and a compaction-only open (ADR-0068) is an open. So it no
  longer reports damage behind valid CRCs in an FST it never reads. It copies those bytes unchanged, and `verify` on
  the copy reports them.
- A merge's output is checked twice: by the worker's `Segment::verify` before the commit (ADR-0032), and by the writer
  when it publishes the segment (decision 3). The second check repeats what the open did before this change, on the
  writer's commit path. Handing the verified instance to the publish would remove it.
- The `segment` fuzz target edits FSTs behind a recomputed CRC and runs a full read, `verify`, a merge and a search,
  so it exercises the first-use check. `database_open` fixes frame CRCs only, so its edits inside an FST still fail
  the raw CRC at open, as before.

## Alternatives considered

- **Keep the checks at open and make them cheaper**: fuse `fst_check` with the value walk, or use a plain bitmap for
  the `IdMap`'s docids. That saves part of the 71.6 ms and keeps every report at open. It was not chosen for 15.2.13,
  whose options the user decided after 15.2.12. A cheaper check would also lower the cost now paid at first use.
- **Leave published segments lazy too**: a query after every flush or merge publish would then pay the walk of the
  new segment, a steady-state tail cost the open's measurement does not justify. Rejected (decision 3).
- **Move the frame CRC and the whole-frame read off the open too**: the 50 ms exit of area 2 needs it (the finding,
  §7). It changes SPEC §4.4, §4.7, §8.7.1 and §10.1 and ADR-0017 and ADR-0029, and it is a reader refactor. It was
  left for a later leaf, by decision.
- **Check the FSTs in the background after the open**: this reports the damage at no defined point, and it needs a
  thread the engine does not have (ADR-0064). Rejected.

## Amendment (2026-12-05, ROADMAP 15.2.48): a node that holds no keys is corruption

15.2.44's profile of the first-use check found that `fst`'s stream walks every path from the root, the ones that end
in no key too, and that `fst_check` did not bound them. A 171-byte FST of one key (22 layers of two transitions each,
over a non-final node with no transitions) passed the structure check, and its value walk took 233 ms, twice as long
per layer (`docs/perf/data/2026-12-05-first-use-check/keyless/stream-times.txt`, context only). At 60 layers, behind
a valid CRC, these would never end:
- the first query of the field (a `TermDict`) or the first `get` (the `IdMap`);
- `verify`;
- a prefix, fuzzy or range query over the dictionary.

This held at open too, before this ADR.

**Decision.** The structure check rejects a node that holds no keys, except the root of an FST of one node, an empty
map (SPEC §5.3 "Framing").
- `fst`'s writer never writes one.
- Every prefix a stream visits then leads to a key, so a stream costs at most the total length of the FST's keys (of
  the keys it yields, without an automaton or bounds): the bound the path check (§5.3.1, §5.3.6) assumed.
- The rule rejects only what the check accepted: a keyless node no transition reaches, or one a stream reaches and
  walks for nothing, which a few hundred bytes can make endless.
- A rejection is `SegmentCorruption::Fst` at the FST's first use, like the rest of the check (decision 1).
- **Format**: no.

## Amendment (2026-12-05, ROADMAP 15.2.47): a merge's output is checked once

The Consequences above noted that a merge's output was checked twice. The commit now publishes the instance the merge
worker opened through the database's cache and verified (ADR-0032), instead of opening the same bytes again.
- Before the segment becomes visible the writer still checks its footer against the manifest entry, and still runs
  the FST check of decision 3.
- That check returns at once: the worker's `verify` ran it on this instance, which keeps each FST's result
  (decision 2).
- The checks a merged segment passes before it is visible are the ones it passed before, on the same bytes.
- The writer's commit path no longer walks the output's FSTs a second time.
- `tests/fst_checks_counted.rs` counts one check per FST of the merged segment.

## Amendment (2026-12-06, ROADMAP 15.2.43): the frame is checked by its header

Decision 5's first item, "the frame (SPEC §4.4, §8.7.1)", is now the frame's header against the manifest entry; the
frame CRC moved to verification (ADR-0073). Every other check decision 5 lists stays at the open.
