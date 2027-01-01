# ADR-0083: The writer lease: its object, its clocks and its token

- Status: accepted (owner, 2027-01-01)
- Date: 2027-01-01
- Related: SPEC §10.1, §10.4, §11.3; ROADMAP 13.1.1, 13.1.2, 13.1.5; ADR-0081 (rules 1 and 2), ADR-0082

## Context

ADR-0081 decides how the lease changes (a compare-and-swap, bytes that never repeat, never deleted) and that it gives
every open a fence token of its own. It leaves open the operation on `Storage`, the object's encoding, and how long a
lease lasts. The token is what a remote writer cannot do without: two opens that took the same one from the newest
manifest would write equal first commits, and `put_if_absent` resolves equal bytes as the caller's own (SPEC §10.1), so
both would believe they had won.

## Decision

1. **`Storage` gets `get_versioned` and `put_if_version`**, under a capability of their own, `compare_and_swap`. Both are
   provided and refuse, so a backend without them needs no change. A version is the provider's `ETag` (S3, Azure) or
   generation (GCS), opaque to the caller. As with `put_if_absent`, a backend that finds another version reads the
   object back: with the caller's bytes there the swap is its own. A refusal that leaves the expected version in place
   (S3's 409 of a write in flight) is `Transient`, not a loss.
2. **GCS's `ETag` is never a version.** When an answer names no generation, the object is read back.
3. **The object** is one fixed record of 52 bytes: magic `PLSE`, encoding version, `holder_id` (`u128`), `fence_token`,
   `renewal`, `expires_at` (milliseconds since the epoch, 0 when released), CRC32C.
4. **Two clocks.** `expires_at` comes from the holder's wall clock and others compare it with theirs. The holder itself
   goes by its monotonic clock, from before the request was sent, so a wall clock set back or ahead does not move its
   own view. A lease that lapsed is lost for good, even if nobody took it: its writer may have acted on that.
5. **30 s, renewed every 10 s by a thread of its own** (owner, 2027-01-01). A second writer fails at once while it is
   held. A close releases it (`WriterLease::release`); a crash, or a drop without it, leaves it to end, so the next writer waits for up to 30 s.
6. **A renewal without an answer is repeated with the same bytes** before any other change, 2 s after the store gave up
   on it. Were it replaced by a new one, the writer would find its own earlier renewal and take it for another's. The
   repeat lasts from when the renewal was first sent, so a new one follows it at once.
7. **The cloud backends give up on these requests early**: 5 s for each, 10 s of retries for a call. The idle timeout
   alone (30 s by default) is as long as the lease, so one request without an answer would lose it.
8. **A database with manifests and no lease gets no writer.** Something deleted the lease, and the writer that held it
   may not have committed yet: its token is then in no manifest, and the next open would take the same one. Ending this
   state is an operator's decision (ROADMAP 13.1.5).
9. **An option of its own, `CloudOptions::compare_and_swap`.** An overridden endpoint that honours `If-None-Match` can
   ignore `If-Match`, and a false claim gives two writers one token. So `conditional_put(true)` does not cover it.

## What it costs

- One small thread per remote writer, and one request every 10 s.
- After a crash, up to 30 s before the next writer.
- Wall clocks that disagree. A held lease has about 20 s left just before its renewal, and less when one was late: an
  opener whose clock is ahead of the holder's by more than that takes it, and the earlier writer is fenced (safe,
  §10.4). An opener behind the holder waits for that much longer after a crash, without a bound if the holder's clock
  was far ahead. An operator's way to end such a lease is ROADMAP 13.1.5.
- A machine that sleeps: on Linux the monotonic clock stands still meanwhile, so the holder learns that it lost the lease
  at its next renewal, and until then from its next commit.

## Alternatives

- **No lease, a claim object per token** (`put_if_absent("tokens/<n>")`): unique tokens without a compare-and-swap, but
  nothing keeps a second writer from opening, and the two fence each other out in turn.
- **A random number in each manifest** in place of unique tokens: changes the manifest's encoding, and readers need an
  order between writers all the same.
- **Renewal by the writes themselves**, with no thread: a database that is open and idle for 30 s would lose its lease,
  and its next write would fail.

## Tests

The record: golden files, a property test, every bit flip, a fuzz target. The operation: in the conformance suite, so on
memory, on the local directory (refused), and on MinIO, Azurite and fake-gcs-server; a swap given up on that arrives
late is refused on all three (`tests/emulators/late.rs`). Real providers: unverified (ROADMAP 12.2.5).
