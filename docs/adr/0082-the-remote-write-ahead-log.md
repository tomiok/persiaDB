# ADR-0082: The write-ahead log on object storage

- Status: accepted (owner, 2026-12-31). Built 2027-01-02 (ROADMAP 12.3.4), but for the deletion in decision 6 (12.3.8)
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

## Decision: a fence object in the log, which is never deleted

1. **One sequence of keys.** WAL objects are `wal/<n:020>.wal`, `n` rising by one, each made by a conditional create.
   A writer has one create in flight and sends `n + 1` only after `n` is answered. Records that arrive meanwhile go
   into the next object (group commit). A writer that could not renew its lease in time sends no new object.
2. **Each object says whose it is**: a header with the writer's fence token, `n` and a kind (records or fence), under a
   checksum, before the chunk of §8.2.1. Objects of two writers never have equal bytes.
3. **Opening**, after the new writer's first commit (ADR-0081, rule 4):
   a. list `wal/` and read the header of the highest object. A token above its own means this writer is itself fenced:
      it stops, and writes nothing to the log;
   b. create a fence object at the next key. If the key is taken, read its header: a higher token stops this writer, a
      lower one is the earlier writer's, and the next key is tried;
   c. list again: if there is an object above the fence, go back to a;
   d. replay from `wal_start` up to the fence. No write is acknowledged before the replay has finished.
   An object that is gone when a or b reads it means going back to a. In d every `n` from `wal_start` to the fence has to
   be there: when one is missing, a later writer may have deleted it, so this writer looks for a higher token in the log
   or a newer manifest. With one it is itself fenced; without one the log is corrupt. It never skips a gap.
4. **Acknowledging.** A document is acknowledged when the create of its object answered `Created`, or found its own
   bytes there. Another's object means the writer is fenced. An unclear answer is repeated as a commit's is (rule 3).
5. **`wal_start`** in a remote manifest is the `n` of the first object still needed. A commit takes it only after the
   create of every object before it was answered, so it is at most one past the last answered object (§8.2.1 gives the
   same order locally).
6. **What is kept.** A fence object is never deleted, nor is the newest object of the log. The others go once they are
   below the `wal_start` of a committed manifest, by the recorded deletion of ADR-0081 (rule 6).

**Why it holds.** Let A be the earlier writer and B the new one. A has one create in flight, for key `k`, and every
object below `k` is answered.

- The object at `k` landed before B's fence. B finds the key taken, or lists it, and replays it. A may still be waiting
  for the answer. If B has since flushed and deleted `k`, A's repeated create succeeds again and A acknowledges: that
  is right, since the document is in a committed segment.
- It did not. Then B's fence is at `k`, which is never free again, so A's create is refused however late it comes.

In the first case the key after `k` is the one B's fence holds, so A stops there. No clock is trusted, and no write needs
a listing. Keeping the newest object makes sure that B's listing sees how far A had come.

**A writer that stalls while it opens** cannot fence out a later one. Once the later writer C has its fence, the highest
object is C's or a later writer's, so step a stops B. If C's fence comes after B read that header, B's key is taken by C,
or is a freed key below the end of the log, which step c finds.

**Freed keys can be created again** by such a late or stale create, which ADR-0081's rule 5 otherwise excludes. It is
harmless: they lie below `wal_start`, so no replay reads them, and below the kept newest object, so a late `delete` of
one removes nothing that is needed.

## What it costs

- A durable write waits for one create, or for up to two when it arrives just after one was sent. Writes that arrive
  meanwhile share the next one, so throughput comes from batching, not from parallel uploads.
- One small object per writer open stays for the life of the database, and a listing of `wal/` passes over them.
- A writer open costs two listings, the read of a header, a create, and one read per object to replay. While an earlier
  writer that still holds its lease in its own view keeps logging, step b can lose the race for a key several times: at
  most until that writer's next commit, which is refused, or until its lease lapses.
- Deleting old objects takes a `gc/` record and a commit, as every remote deletion does.
- A new format for remote WAL objects: SPEC, golden file, fuzz target. The local file does not change.

## Alternatives

- **No remote log: acknowledge at commits only.** Nothing new to fence and no new format. But each durable write is a
  segment, a manifest and a listing in sequence, and single writes leave one tiny segment each for merges to collect.
- **A listing after each WAL object**, as commits do: no object is kept forever, but every durable write pays a second
  request.
- **Delete fence objects after some time** (30 days): bounds their number, but a process paused for longer than that
  loses an acknowledged write. It can be added later without a format change.
- **Trust the lease's expiry**: a paused process does not notice that its lease lapsed. ADR-0081 rejects it.

## Also decided

- Fence objects are kept for the life of the database, not for a fixed time.
- `Durability::Async` remotely: the call returns once the upload of the record's object has started, without waiting for
  its answer. Two consequences:
  - one create is in flight at a time, so the call can wait for the one before it, and for its whole time budget when the
    store is down;
  - the write is lost if the process dies before the answer, and also if the create is then refused (another writer took
    over) or its budget ends. The writer stops in both cases, and its next call fails with that error.

  Locally an `Async` write survives the process. `Fsync` waits for the answer, and `Buffered` stays in memory until the
  next object.

## The object's bytes (built 2027-01-02, ROADMAP 12.3.4)

Decision 2 in bytes: a header of 36 bytes with the magic `PWLO`, an encoding version, the fence token, `n`, the kind and
the payload's CRC32C, under a CRC32C of its own; then the chunk, or nothing for a fence (SPEC §10.4, `LogObject`).

- **The header has its own checksum**, apart from the payload's, since steps 3a and 3b read only the header: a chunk can
  be 64 MiB.
- **The payload's checksum is in the header.** A chunk's records have theirs, but the chunk's head (magic, version,
  count) is covered only by the frame it is in locally. Alone, one flipped bit there reads as a newer encoding.
- **`n` is in the object and in its key**: an object copied under another key is corruption, and two objects of one
  writer never have equal bytes either.
- Golden files, a property test, every bit flip and a fuzz target (`log_object`).

## Left open above, and settled in the building of it

- `n` starts at 0. A database made before there was a log has `wal_start` 0 and no object, and opens.
- A log that ends before `wal_start` gets no fence and is reported as corruption: the newest object is never deleted, so
  some of it is lost, and objects after such a fence would be below `wal_start`.
- A create that finds log objects and no manifest is refused as an existing database.
- "Another's object" after an unclear answer leaves the outcome unknown, not failed: the first try may have landed, and
  its object been replayed and deleted before the key was taken.
- An object's upload runs on a thread of its own, so that `Async` need not wait for it, and the next append joins it.
- The records a commit holds go to the log too, as locally (§8.2.1): one more request per commit. Skipping it is
  ROADMAP 12.3.12.

## Tests (with 12.3.4 and 12.3.5)

In the model of ADR-0081: a writer that stalls at any step and resumes after a takeover, a flush and a deletion never
acknowledges a record that a later open does not replay; two writers logging the same document; a fence create that
lands late; a new writer that stalls between its commit and its listing, or between its listing and its fence, while a
later one opens; a flush during the replay.
