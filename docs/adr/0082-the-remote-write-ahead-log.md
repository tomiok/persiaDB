# ADR-0082: The write-ahead log on object storage

- Status: proposed (ROADMAP 12.3.4). Nothing of it is built
- Date: 2026-12-31
- Related: SPEC §8.2.1, §8.6, §8.7, §10.4, §11.3; ADR-0028, ADR-0081 (rules 3, 4 and 6)

## Context

A document is acknowledged when its WAL record is durable, not when a manifest names it. ADR-0081 stops an earlier
writer's commits but leaves its log open: writer A stalls, writer B takes over, replays the log and goes on; A resumes,
writes one more WAL object and acknowledges a document that nobody will replay. An acknowledged write is lost.

A conditional create of the next key is not enough by itself:

- **Freed keys.** B replays, flushes and deletes old WAL objects. The key A wants next is free again, and its create
  succeeds.
- **Equal bytes.** `put_if_absent` resolves an unclear answer by comparing the object with the caller's bytes (§10.1).
  Two writers that log the same document write equal chunks, so A would take B's object for its own.

## Proposal: a fence object in the log, which is never deleted

1. **One sequence of keys.** WAL objects are `wal/<n:020>.wal`, `n` rising by one, each made by a conditional create.
   A writer has one create in flight and sends `n + 1` only after `n` is answered. Records that arrive meanwhile go
   into the next object (group commit).
2. **Each object says whose it is**: a header with the writer's fence token, `n` and a kind (records or fence), under a
   checksum, before the chunk of §8.2.1. Objects of two writers never have equal bytes.
3. **Opening**, after the new writer's first commit (ADR-0081, rule 4):
   a. list `wal/`, and create a fence object at the key after the highest;
   b. if the key is taken, or a second listing shows a higher one, go back to a. A higher token found in the log means
      this writer is itself fenced;
   c. replay from `wal_start` up to the fence.
4. **Acknowledging.** A document is acknowledged when the create of its object answered `Created`, or found its own
   bytes there. Another's object means the writer is fenced. An unclear answer is repeated as a commit's is (rule 3).
5. **What is kept.** A fence object is never deleted, nor is the newest object of the log. The others go once they are
   below the `wal_start` of a committed manifest, by the recorded deletion of rule 6.

**Why it holds.** A has one create in flight, so its next key is at most one past the last object it wrote. If that
object lands before B's fence, B finds its key taken, lists again and replays it. Otherwise the first key A can want
is the one B's fence holds, and that key is never free again. So A's create is refused however late it comes, with no
clock and no listing per write. Keeping the newest object makes sure that B's listing sees how far A had come.

## What it costs

- A durable write waits for one create. Writes that arrive during it share the next one, so throughput comes from
  batching, not from parallel uploads.
- One small object per writer open stays for the life of the database, and a listing of `wal/` passes over them.
- One create and two listings more per writer open.
- A new format for remote WAL objects: SPEC, golden file, fuzz target. The local file does not change.

## Alternatives

- **No remote log: acknowledge at commits only.** Nothing new to fence and no new format. But each durable write is a
  segment, a manifest and a listing in sequence, and single writes leave one tiny segment each for merges to collect.
- **A listing after each WAL object**, as commits do: no object is kept forever, but every durable write pays a second
  request.
- **Delete fence objects after some time** (30 days): bounds their number, but a process paused for longer than that
  loses an acknowledged write. It can be added later without a format change.
- **Trust the lease's expiry**: a paused process does not notice that its lease lapsed. ADR-0081 rejects it.

## To decide

1. The fenced log above, or acknowledging at commits only.
2. Whether fence objects are kept forever (proposed) or for a fixed time.
3. What `Durability::Async` means remotely. Proposed: the object's upload has started and the call does not wait for it,
   so the write is lost if the process dies first. Locally it survives that.

## Tests (with 12.3.4 and 12.3.5)

In the model of ADR-0081: a writer that stalls at any step and resumes after a takeover, a flush and a deletion never
acknowledges a record that a later open does not replay; two writers logging the same document; a fence create that
lands late; a new writer that stalls between its listing and its fence.
