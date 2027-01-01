# ADR-0081: Requests that land late on object storage

- Status: accepted (owner, 2026-12-31); not built yet (ROADMAP 12.3.2, 12.3.5, 12.3.6, 12.3.8, 13.1.1)
- Date: 2026-12-31
- Related: SPEC §9.4, §9.5, §10.1.2 ("A request given up on"), §10.4, §11.3; ROADMAP 12.1.39, 12.3.2, 12.3.3, 12.3.6,
  13.1.1, 13.1.2; ADR-0050, ADR-0052, ADR-0078

## Context

A client that gives up on a request (a timeout, a lost connection) cannot take it back. The request can reach the
provider after its retry was answered and after later calls. Part 44 saw it on MinIO, Azurite and fake-gcs-server: a
held `put` undid a newer acknowledged one. Four cases follow for Persia's keys, all four reproduced on the three
emulators (`crates/persia-cloud/tests/emulators/late.rs`):

1. **A late `put`** undoes a newer value (`LEASE`, `CURRENT`).
2. **A late create of a manifest** publishes a commit whose writer read nothing, aborted and deleted its uploads.
3. **A late create of a deleted key** brings the object back (a manifest, a segment, a blob manifest without chunks).
4. **A late `delete`** removes an object created again under the same key. Only blob manifests are: their key is the
   blob's content hash. The sweep's `delete` times out, the same bytes are uploaded or deduplicated again, a document
   refers to them, and the first `delete` lands: an acknowledged blob is lost. The grace period does not help, since
   the new reference is made after the sweep chose.

How late is late: S3 refuses a request whose signed time is more than 15 minutes off, and Azure does for Shared Key.
For bearer tokens (GCS, Entra ID) and a SAS no such limit was found. So no rule below relies on a time where a rule
without one exists.

## Decision

1. **No key whose value matters is overwritten by a plain `put`.** `LEASE` changes only by a compare-and-swap on the
   version last read (S3 and Azure `If-Match`, GCS's generation), and every version's bytes differ (a counter), since
   an S3 ETag can be equal for equal bytes. `CURRENT` is a hint: a reader takes it as a lower bound and looks on.
2. **A commit ends only when its key is taken.** After an error the writer repeats the same create with the same bytes
   until it is answered, as a blob's binding does (§9.4). `Created` is its commit, `AlreadyExists` another's; either
   way the key is taken and every late copy is refused. A read that finds nothing decides nothing. When its time budget
   ends first, the writer is poisoned: it commits no more, deletes nothing and reports the outcome as unknown.
3. **A new writer commits before it does anything else.** After taking the lease it commits the latest state again at
   the next seq under its own, higher fence token. If it finds that key taken by an older token, that is the earlier
   writer's late commit: it is valid, so the new writer loads it and takes the next one (a higher token there means it
   is itself fenced, and it stops). Once its own manifest is
   there, no create of an earlier writer can succeed, and that writer learns from the key that it is fenced. So two
   writers are safe without trusting clocks or the lease; the lease only keeps them from fighting.
4. **Remote deletion starts only after rule 3**, so nothing it deletes can be named by a manifest still to land. Keys
   with a random id (segments, sidecars, chunks) are never used again: one that lands late is garbage for the next
   sweep. An old manifest is deleted only when older than the grace period (24 h), and never the newest.
5. **A blob's deletion is written down first.** The sweep creates `blobs/gc/<sweep_id>`, the ids it is about to
   delete, then deletes them. When every delete was answered at its first attempt, no copy is in flight and the sweep
   removes the record. Otherwise the record stays for the grace period, and meanwhile those ids are in **quarantine**:
   `put_blob` of one fails with an error that says so and until when. A writer reads the records when it opens, so a
   crash does not forget them. For this `Storage` must say whether a call needed more than one attempt.

## What it costs

- One more commit per writer open, one small object per blob sweep, and one `list` of `blobs/gc/` per open.
- A commit can block for its budget when the store does not answer, and the database then needs a reopen.
- Re-adding a blob within a day of a deletion that went unanswered fails. It needs the same bytes, in that window,
  after a network failure inside a sweep.
- Rule 5 relies on time (24 h) for stores without a request age limit; nothing else does.

## Alternatives

- **A grace period alone**: does not cover case 2, where a manifest lands after an abort, nor case 4.
- **Blob manifests under a key never used again** (`blobs/<xx>/<id>/<upload_id>`): no quarantine for a new upload, but
  every blob read needs a `list`, and deduplication onto an object whose delete is in flight still loses it.
- **Conditional deletes**: S3 has them, `object_store` does not offer them, and the same deduplication case remains.
- **The writer takes the key with an empty commit to abort**: the same request as repeating its own, for less.

## Tests

A relay that holds a request and delivers it on cue shows each of the four cases on the three emulators, and that a
taken key refuses a late create (`tests/emulators/late.rs`). With the protocol (12.3.5), a model over the in-memory store in which any given-up request may land at any later step: no acknowledged commit, document or blob
is lost, and no manifest names a missing object.
