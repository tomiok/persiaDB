# ADR-0081: Requests that land late on object storage

- Status: accepted (owner, 2026-12-31); rules 2, 5, 6, 8 and 9 were added and 3, 4 and 7 tightened in its review.
  Built: rules 1 to 5 and 9 for commits (13.1.1, ROADMAP 12.3.2, 12.3.3, 12.3.6). Not built: deletion, rules 6 to 8
  (12.3.8)
- Date: 2026-12-31
- Related: SPEC §9.4, §9.5, §10.1.2 ("A request given up on"), §10.4, §11.3; ROADMAP 12.1.39, 12.3.2, 12.3.3, 12.3.6,
  13.1.1, 13.1.2; ADR-0050, ADR-0052, ADR-0078

## Context

A client that gives up on a request (a timeout, a lost connection) cannot take it back. The request can reach the
provider after its retry was answered and after later calls. Part 44 saw it on MinIO, Azurite and fake-gcs-server: a
held `put` undid a newer acknowledged one. Four cases follow for Persia's keys, all four reproduced on the three
emulators (`crates/persia-cloud/tests/emulators/late.rs`):

1. **A late `put`** undoes a newer value (the lease).
2. **A late create of a manifest** publishes a commit whose writer read nothing, aborted and deleted its uploads.
3. **A late create of a deleted key** brings the object back (a manifest, a segment, a blob manifest without chunks).
4. **A late `delete`** removes an object created again under the same key. Only blob manifests are: their key is the
   blob's content hash. The sweep's `delete` times out, the same bytes are uploaded or deduplicated again, a document
   refers to them, and the first `delete` lands: an acknowledged blob is lost. The grace period does not help, since
   the new reference is made after the sweep chose.

How late is late: S3 refuses a request whose signed time is more than 15 minutes off, and Azure does for Shared Key.
For bearer tokens (GCS, Entra ID) and a SAS no such limit was found. The review of this record added a second cause
with the same effect: a **process that stalls** (a paused machine) and goes on with fresh requests, which no age limit
refuses, not knowing that another writer took over.

## Decision

1. **Nothing that matters is overwritten by a plain `put`.** Every object but `LEASE` is made by a conditional create.
   `LEASE` changes only by a compare-and-swap on the version last read (`If-Match`, GCS's generation), its bytes never
   repeat (a `renewal` counter, since an S3 ETag can be equal for equal bytes), and it is never deleted: a release
   writes an expired lease. There is no `CURRENT` object: it could only mislead a reader.
2. **A fence token belongs to one open of one process.** Taking the lease, one's own earlier one included, gives a
   token above both the lease's and the newest manifest's. It is below 2^32.
3. **A commit ends only when its key is taken.** After an error the writer repeats the same create with the same bytes
   until it is answered. `AlreadyExists` is another's commit: the writer is fenced. After `Created` the writer lists
   `manifests/`: a higher seq means another writer took over, after this commit or long before it (an old manifest's key
   is free once it is deleted). It is fenced, and the outcome is unknown. A read that finds nothing decides nothing. When the time budget ends first, the writer is
   poisoned: it commits no more, deletes nothing and reports the outcome as unknown.
4. **A new writer commits first**: the latest state again, at the next seq, under its token, before any other write or
   deletion (a probe of §10.1.2 apart). A lower token found at that key is the earlier writer's late commit: it is
   valid, and the new writer loads it and takes the next key. A higher one fences it. From its `Created` on no create of
   an earlier writer can become part of the history. The log needs the same step of its own, since a document is
   acknowledged by its WAL object and not by a manifest; ADR-0082 designs it (12.3.4).
5. **No key is used twice, but a blob's.** Segments and uploads have random ids. A sidecar's version is
   `token * 2^32 + n`, with `n` rising over the writer's life, so neither another writer nor a repeated plan writes the
   same key; remotely a version has to rise, not to be the next. A resume never stages under an upload whose chunks were
   deleted or are recorded as such: it starts a new one.
6. **Every deletion is recorded, then fenced, then done**, whatever it deletes:
   a. the writer fixes the list and creates `gc/<token>-<n>` with it;
   b. it commits a manifest (rule 3). Fenced, it deletes nothing;
   c. it deletes what is on the list and nothing else, for at most an hour from the record's `last_modified`, putting a
      blob's id or an upload's into its own quarantine, under the pins' lock, before the request is sent;
   d. when every request was answered at its first attempt it deletes the record. Otherwise the record stays.
   A new writer lists `gc/` after its first commit. So either the deleting writer's commit came first and the new one
   sees the record, or the deleting writer is fenced.
7. **Quarantine.** What a record names is not used again until the grace period (24 h) after the record's
   `last_modified`: a `put_blob` of such an id (a duplicate included), a document given a `BlobRef` to it, and a resume
   of such an upload's chunks. The first two fail with an error that says until when; a resume starts a new upload.
8. **What may be deleted**: a manifest, once the one after it is older than the grace period, oldest first and never the
   newest; a segment or sidecar that no manifest still there names and that is older than the grace period; a blob as
   SPEC §9.5 says.
9. **A reader finds the newest manifest by `list`**, never by asking for the next key, and never goes to a seq or a token
   below the one it has.

A store without `strong_list` or without both conditional operations cannot have a remote writer.

## What it costs

- One more commit per writer open and per garbage collection, one `list` of `manifests/` per commit, and one small
  object per garbage collection. The listing is as long as the manifests kept for the grace period.
- A commit can block for its budget when the store does not answer, and the database then needs a reopen. Each request
  has its own budget, so a store that comes and goes can hold a commit for longer.
- Storing a blob again within a day of a deletion that went unanswered fails.

## Time that is still trusted

- A deletion is sent within an hour of its record and lands within the grace period. A process that stalls between its
  last check of the time and the request, for longer than a day, breaks this on any provider.
- A blob's bind lands within the grace period (§9.4), and a reader refreshes within it.
- The writer's clock and the provider's `last_modified` agree to well within the grace period.

Commits and takeovers trust no clock.

## Alternatives

- **A grace period alone**: covers neither case 2, where a manifest lands after an abort, nor case 4.
- **Blob manifests under a key never used again** (`blobs/<xx>/<id>/<upload_id>`): no quarantine for a new upload, but
  every blob read needs a `list`, and deduplication onto an object whose delete is in flight still loses it.
- **Conditional deletes**: S3 has them, `object_store` does not offer them, and the same deduplication case remains.
- **The fence token in a sidecar's key**: the manifest gives a key "from the ids" (§8.7), so its encoding would change.

## Not decided here

- The remote WAL: decided since, in ADR-0082 (12.3.4).
- Replicated mode (§10.5): its manifests carry the local file's seqs, which rule 4's commit would take (12.5.1).

## Tests

A relay that holds a request and delivers it on cue shows each of the four cases on the three emulators, and that a
taken key refuses a late create (`tests/emulators/late.rs`). With the protocol (12.3.5), a model over the in-memory
store in which any request given up on may land at any later step and any writer may stall and go on: no acknowledged
commit, document or blob is lost, no manifest names a missing object, and no reader goes back.
