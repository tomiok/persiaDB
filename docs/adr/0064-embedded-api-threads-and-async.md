# ADR-0064: Threads of the embedded API: one maintenance thread per read-write `Db`, a bounded `Drop`, and an async API we own

- Status: proposed; amended 2026-11-30 (ROADMAP 15.2.23: the search pool is the engine's own, four threads, not
  rayon's global pool); its "Cloud backends and 0.6.11" consequence resolved 2026-12-23 by ADR-0078; amended
  2026-12-24 (ROADMAP 13.0.4: `persia-server` uses `AsyncDb`, `committed_seq` is public); amended 2026-12-25
  (ROADMAP 10.1.87, 13.0.23: `schema_json`, and a create that resolves to its stored schema's JSON); amended
  2026-12-25 (ROADMAP 13.0.20: the server's stop is bounded, and refuses writes once it began); amended
  2026-12-25 (ROADMAP 13.0.5: `AsyncCollection::put_batch_json`, the server gates its writes); amended
  2026-12-26 (ROADMAP 13.0.6: `AsyncCollection::search_json_text`, the server's `Search`; ROADMAP 13.0.7: the
  server's `PutBlob` is a gated write, its `GetBlob` a read); amended 2026-12-29 (ROADMAP 13.0.10: the stop
  answers the calls left at its bound, and the bound is a setting); amended 2026-12-30 (ROADMAP 13.0.46:
  `AsyncDb::is_poisoned`)
- Date: 2026-11-23
- Related: SPEC §8.1, §8.2, §8.4, §8.5, §14; ROADMAP 10.1.6, 10.1.11, 10.2.1–10.2.3, 10.2.6; ADR-0029, ADR-0032,
  ADR-0063; `docs/sdk/c-abi.md`

## Context

The engine commits and merges only when it is driven: `Database::tick` commits what the commit policy finds due,
`Database::merge_step` commits finished merges and starts new ones, and both take `&mut self` (ADR-0029, ADR-0032).
An application that embeds Persia must not have to call either, and its `put` must not be the call that happens to
pay for a merge commit. The public `Db` is `Send + Sync` with every method on `&self` (ADR-0063), so it needs a
writer mutex, and something must decide what happens to background work when a `Db` is closed, dropped, or dropped
while a thread is still inside a call. Separately, ROADMAP 10.1.6 asked for an async wrapper as a `tokio` feature,
and no crate of the embedded stack may depend on an async runtime. The owner decided these on 2026-11-23 (wave 7,
decisions d, e and o).

## Decision

### Threads (implemented in wave 7)

1. **A writer mutex.** A read-write `Db` holds its engine database behind one mutex. `put`, `put_batch`, `delete`,
   `commit`, and the collection changes each take it for one call: writes are ordered, not transactional. Reads
   never take it: `get` loads the published snapshot, which the engine swaps atomically (SPEC §8.4), and blob reads
   go through a shared handle on the pack. A blob's bytes are read and stored before the mutex is taken. (Since ROADMAP
   13.0.26 the first blob of a database takes it for a check of the database's file, between reading and storing its first window,
   and a close that comes there ends it as `Closed`: ADR-0049, amended 2026-12-30, item 4.)
2. **One maintenance thread per read-write `Db`**, started by the open and named `persia-maintenance`. None per
   collection. None on a read-only `Db`, whose `refresh()` is explicit. Merge workers stay the engine's pool
   (`merge_threads`); the maintenance thread is what drives them.
3. **Rounds.** A round is one `tick` and one `merge_step`, under the writer mutex. What is due in a round is the
   engine's `CommitPolicy` on the database's clock: a memtable at its size, idle for 10 s, or 60 s after its first
   unflushed write (SPEC §14 defaults). A commit and a merge commit therefore run off the application's threads.
4. **Parking.** While anything is unflushed or a merge is in flight, the thread runs a round every second. After a
   round that leaves neither, it parks with no timer until the next write. An open starts it active, because the
   open may have replayed writes. A write that arrives while a round runs is counted, so the round does not park
   over it.
5. **`close(self)`** sets the closed flag (every later call on any handle fails with `Closed`), tells the thread to
   stop, and waits for it without limit. The thread makes the final commit, cancels the merges in flight, drops the
   database (the pack before the container, ADR-0053), which releases the writer lock, and sends the first error:
   the first failure of a background round since the open, else the final commit's. `close` returns it.
6. **`Drop`** makes the same request and waits up to 5 s for the result (a channel and `recv_timeout`: a
   `JoinHandle` has no timed join). On time, an error is logged with `tracing::error!`. Past the bound it detaches
   the thread and logs: the thread still makes the final commit and releases the lock when the call that holds the
   writer mutex returns. **A detached thread keeps the writer lock until it ends**, so a reopen right after such a
   drop can fail with `Conflict`: callers should prefer `close()`. `Drop` never panics.
7. **Errors in the background.** A round that fails records the first error for `close`. If the failure poisoned
   the engine, every later write fails with `Poisoned` and the thread parks. A panic on the maintenance thread, or
   on any thread while it holds the writer mutex, poisons the mutex: later writes fail with `Poisoned`, reads keep
   working on the last published snapshot, and `close` or `Drop` then drops the database with no final commit (what
   the memtables hold after a panic is unknown) and reports `Poisoned`. A panic never propagates out of `close` or
   `Drop`.
8. **Handles are `'static` and `Closed`-aware.** `Collection` and `BlobReader` own an `Arc` of the database and no
   lock, so they can move to other threads and outlive the `Db`; after a close they fail with `Closed`, and the file
   can be reopened while they exist.
9. **Tests are deterministic.** The clock is injected (`ManualClock`, a hidden `OpenOptions::clock`), a hidden
   `Db::maintain_now()` asks the thread for one round and waits for it, a hidden `OpenOptions::hold_maintenance`
   lets the thread run only those requested rounds (no timed round can interleave), a hidden
   `Collection::hold_writer_while` holds the writer mutex as a long write would, and the `Drop` bound
   (`OpenOptions::drop_wait`) and the place a detached thread is put (`OpenOptions::detached_into`, so a test can
   join it) are hidden options. `Db::committed_seq` shows the latest commit. No test sleeps.

### Async (decided, implemented in wave 8: ROADMAP 10.1.11)

10. **No async runtime in the embedded stack.** `persia`, `persia-engine`, `persia-blob`, `persia-storage`,
    `persia-format`, `persia-analysis` and `persia-cli` have no `tokio`, `async-std` or `smol` in their resolved
    dependency graph, dev-dependencies included; `cargo xtask check-deps` enforces it (ROADMAP 0.6.11).
    `persia-server` may use tokio, axum and tonic, and uses the embedded crates only through their synchronous API.
11. **A runtime-agnostic async API that we own** replaces ROADMAP 10.1.6's `spawn_blocking` wrapper: `AsyncDb` and
    `AsyncCollection` behind the cargo feature `async`, which adds no dependency. They offer `open`, `close`,
    `put`, `put_batch`, `delete`, `get`, `commit` and `search`.
12. **Its own pool.** Each `Db` gets a pool of plain threads on first async use, `min(4, cores)` by default, joined
    on `close`, and not shared with the maintenance thread. A future is a handle on a job queued to that pool.
13. **Cancellation.** A future dropped before its job starts skips the job. A write that has started runs to its
    end and its result is discarded. A search or a get that has started has its `CancelToken` set. Jobs still
    queued at `close` complete with `Closed`.
14. **Tested without a runtime:** with a `block_on` written in the test. No runtime is a dev-dependency.
15. ROADMAP 10.1.6 is ticked "Done as: 10.1.11" only when 10.1.11 lands. Wave 7 only keeps the handles `'static`
    and `Closed`-aware (item 8), which is what lets a pool move them.
16. **As implemented (wave 8, 2026-11-25).** Items 11 to 14 hold as written; what they left open was settled so:
    - Every call returns `JobFuture<T>`, one named, `Unpin` future type (not `impl Future`), so callers can store
      it. Its job is queued when the method is called, not at the first poll: what "before its job starts" means
      in item 13 does not depend on when the caller first polls. Polled again after `Ready`, it returns
      `InvalidArgument`.
    - The pool belongs to the `AsyncDb` (one per `Db`) and its `AsyncCollection`s. `open` and `close` do not run on
      it: no pool exists before the open, and the close joins it. Each runs on a thread of its own, joined when its
      future takes the result; a dropped `open` future lets the open finish and closes what it opened, and a dropped
      `close` future lets the close finish.
    - Besides the eight calls, `AsyncDb` has `open_with(OpenOptions, location)` (an open needs its options) and a
      synchronous `collection(name)` (a lookup in the published state, which takes no lock). Collection management,
      blobs, `refresh` and the JSON and typed variants are not async yet (ROADMAP 10.1.26).
    - A get that has started checks its token before it reads: a get is one lookup, with no point to stop at inside.
    - Dropping an `AsyncDb` without `close` closes the pool (later jobs `Closed`, queued ones completed with
      `Closed`) but does not join its threads, which end after the job each runs: a destructor does not wait behind
      a long write. The `Db` inside is then dropped as item 6 says.
    - A job that panics resolves to `ErrorCode::Io` (an internal invariant that did not hold): `Panic` is the C
      ABI's alone. A panic inside a write still poisons the writer (item 7).
    - The pool size is a hidden test option (`OpenOptions::async_threads`); a public one is ROADMAP 10.1.27.

## Consequences

- A program that only opens, puts and closes names neither `tick` nor `merge_step`, and its data is committed by
  the idle flush, the interval, or the close.
- A `put` never pays for a merge commit. It can still pay for a flush commit: a memtable at its size threshold is
  flushed by the write that finds it full (SPEC §8.2 step 3), as in the engine.
- A long write (a large `put_batch`) delays the round behind it, and delays `close` and `Drop`. A blob upload delays
  no write and no round, since it runs before the mutex is taken, but it does delay `close` and `Drop`: the upload
  holds the read side's share of the pack, which the close drops before the container (ADR-0053 item 2), so the pack
  never outlives the writer lock its proof stood for.
- One idle thread per open read-write database. A process with thousands of open databases has thousands of
  parked threads; a shared pool would be a later change behind the same API.
- After a bounded `Drop` gave up, nothing reports the final commit's failure but the log.
- The 1 s period is not configurable. It bounds how late an idle flush or an interval commit can be.
- **The parents `Db::open` creates** (ROADMAP 10.1.9) are made durable by the engine's `create_parent_dirs`, which
  syncs each new directory's parent (SPEC §4.5.2), so a power loss right after the first commit cannot lose the file's
  directory entry. (`std::fs::create_dir_all`, which syncs nothing, was used until that helper reached `main`.)
- **Cloud backends and 0.6.11.** ROADMAP 12.1.1 plans `object_store` in `persia-storage`, and `object_store` needs
  tokio: under the no-runtime rule (item 10) it cannot be a dependency of an embedded crate as it is. Where the cloud
  backends' async I/O lives (a separate crate beside `persia-server`, a runtime-free client, or a change of the rule)
  is decided in M12's step 0 (owner decision o); 12.1.1 is unchanged until then.
  *Resolved 2026-12-23 by ADR-0078:* the cloud backends live in `persia-cloud`, outside the embedded stack, on a
  private runtime behind the synchronous `Storage`; item 10 is unchanged, and 12.1.1 was reworded to match.

## Alternatives considered

- **Commit and merge on the caller's thread** (the engine's model, with `put` calling `tick`). No thread, but an
  idle database never flushes, and one unlucky `put` pays for a merge commit.
- **A thread per collection, or a process-wide pool.** The writer mutex is per database, so per-collection threads
  would only queue on it; a process-wide pool couples the shutdown of unrelated databases.
- **`Drop` that joins without limit.** A destructor that can block forever behind another thread's call.
  **`Drop` that never waits.** Then a `drop(db)` followed by an open of the same path would usually fail on the
  writer lock.
- **An optional `tokio` feature** (ROADMAP 10.1.6 as written). It would put a runtime in the embedded crate's
  dependency graph and bind the API to one runtime.

## Amendment (2026-11-27): the async pool's size is a public option (ROADMAP 10.1.27)

Item 12 fixed the pool at `min(4, cores)` threads, and wave 8 had its size only as a hidden test hook. The owner
decided:

1. **`OpenOptions::async_threads(threads: usize)`**, public and documented, behind the feature `async` (no such
   setter without it). It takes a plain `usize`, so that 0 can be written: an open (`OpenOptions::open`, and so
   `AsyncDb::open_with`) with 0 fails with `ErrorCode::InvalidArgument` before it creates or reads anything, the way
   `memtable_bytes(0)` does, never a panic. The default stays `min(4, cores)` (`available_parallelism`, 1 when the OS
   does not say). The option is per open, like every other: nothing is stored in the database.
2. **No upper bound.** A count the OS cannot start is not refused at open; it fails the first job instead (item 3).
   No SPEC rule or measurement gives a bound to enforce, and a bound would refuse a machine that can run more. The
   pool does not preallocate for the count, so a huge one (`usize::MAX`) fails as the OS refuses a thread, never as an
   allocation. A refused start is not remembered: each later job tries the whole start again, under the pool's lock,
   so a `close` or a `Drop` that needs that lock waits for one such attempt, and a count the OS can never start costs
   every job a failed start. Accepted: retrying lets a pool start once the OS has threads again.
3. **All or nothing, never a panic.** The first job starts every thread of the pool. If the OS refuses one
   (`std::thread::Builder::spawn` returns an `io::Error`), that job resolves to `ErrorCode::Io` with the `io::Error`
   as its `source()`, and did not run. The threads that this start had already spawned end, and are joined before the
   call returns: each sees, under the pool's lock and before it takes a job, that the start's generation moved on.
   So a failed start leaves no thread behind. The next job tries the whole start again. (Wave 8 kept the threads
   that started and failed only a pool of none; a pool of fewer threads than set is no longer possible.) A pool given
   0 threads in code that bypasses the open's check refuses its jobs with `InvalidArgument` instead of queueing them
   for ever.
4. **Tested through hidden test hooks** (feature `test-hooks`, not in the public-API snapshot): `AsyncDb::pool_threads`
   (the threads the pool has installed: 0 until a start succeeds, the size set after it; a refused start installs
   none, by construction) and `OpenOptions::async_refuse_thread(n)` (the OS taken to refuse thread `n` at the pool's
   first start). `crates/persia/tests/async_api.rs`, and `async_lifecycle.rs`, whose census of the process's threads
   on Linux is what shows that a refused start's threads ended.
5. **No Go, TypeScript or C form yet.** The embedded bindings of ADR-0018 do not expose the async API (their calls
   are synchronous, and each language has its own way to run them off its event loop), so the option has no form
   there; it gets one with them if they ever expose async.

## Amendment (2026-11-27): the rest of the embedded API as async (ROADMAP 10.1.26)

Item 16 left collection management, blobs, `refresh`, `backup` and the JSON and typed variants without an async form,
so an async program created its collections through a `Db` first. The owner decided which get one. Every new call
runs on the same pool as item 11's (item 12), returns a `JobFuture<T>`, is queued when it is called, and follows item
13: a future dropped before its job starts skips it and leaves nothing; a job still queued at `close` completes with
`Closed`. What dropping the future of a job that has started does is per call, below. Arguments are owned, since the
job runs on another thread.

| Call | Form | Dropping the future once the job has started |
|---|---|---|
| `AsyncDb::create_collection(CollectionSchema)` | async, resolves to an `AsyncCollection` | runs to its end (created and committed) |
| `AsyncDb::create_collection_json(impl Into<String>)` | async; the JSON is read on the pool | runs to its end |
| `AsyncDb::collection_names()` | synchronous on `AsyncDb`: a lookup in the published state, which does no I/O of its own, as `AsyncDb::collection` (item 14) | (no job) |
| `AsyncDb::drop_collection(impl Into<String>)` | async | runs to its end (dropped and committed) |
| `AsyncDb::put_blob<R: Read + Send + 'static>(R, PutBlobOptions)` | async, owned reader | runs to its end (the blob is stored whole) |
| `Db::get_blob` | not offered | |
| `AsyncDb::get_blob_range(BlobRef, Range<u64>)` | async, a read | token set; checked before the read |
| `AsyncCollection::put_with_blob<R: Read + Send + 'static>(Document, R, PutBlobOptions)` | async, owned reader | runs to its end (blob stored, document put) |
| `AsyncDb::refresh()` | async | runs to its end (the new state, or the old one on an error) |
| `AsyncDb::backup(impl AsRef<Path>)` | async | runs to its end (the backup is complete, or cleaned up on an error) |
| `AsyncCollection::put_json(impl Into<String>)` | async; the JSON is read on the pool | runs to its end |
| `AsyncCollection::get_json(impl Into<String>)` | async, a read | token set; checked before the read |
| `AsyncCollection::put_struct<T: Serialize + ?Sized>(&T)` | async; the value is written as JSON on the caller's thread, then put as `put_json` | runs to its end |
| `AsyncCollection::get_struct<T: DeserializeOwned + Send + 'static>(impl Into<String>)` | async, a read; the `T` is built on the pool | token set; checked before the read |
| `AsyncCollection::search_json(impl Into<String>)` | async, a read | token set; the search stops soon after (SPEC §7.3) |
| `AsyncDb::path()`, `is_read_only()`, `block_cache_stats()` | synchronous on `AsyncDb`: they read the open's state (no I/O; `block_cache_stats` reads counters under the cache's mutex) | (no job) |
| `AsyncCollection::name()`, `schema()`, `durability()`, `with_durability(Durability)`, `to_struct(&Document)` | synchronous on `AsyncCollection`: a name, a lookup in the published state, a handle builder, a conversion of a document at hand; none does I/O of its own (item 14) | (no job) |
| `Db::open`, `OpenOptions::open`, `Db::close` | `AsyncDb::open`, `open_with`, `close` (item 16) | as item 16 |
| the hidden test hooks of `Db` and `Collection` (`maintain_now`, `committed_seq`, `with_writer`, `is_mapped`, `is_pack_mapped`, `hold_writer_while`) | not offered: test hooks, not API | |

Why:

1. **Uploads take an owned reader.** A blob upload streams from a reader, and a job on a pool thread cannot borrow
   the caller's: the reader is moved into the job, so it is `Read + Send + 'static` (a `File`, a `Cursor` over owned
   bytes, a `&'static [u8]`, a channel's reader). `Blob<'r>` holds a `Box<dyn Read + 'r>` that need not be `Send`, so
   the async `put_with_blob` takes the reader and its `PutBlobOptions` instead of a `Blob`; making `Blob`'s reader
   `Send` would refuse a synchronous caller's non-`Send` reader. Bytes in a file are passed as the opened `File`; a
   blob already stored is put by giving the document its reference (`Document::set_blob_ref`) and calling `put`. The
   reader must not call back into the database, as for the synchronous form; on a pool of one thread such a call
   waits behind the upload for ever.
2. **An upload that has started is not cancelled.** Stopping it halfway would leave staged chunks waiting for a resume
   or a GC (ADR-0034), and the bytes the reader yielded would be lost to the caller. So it runs to its end, as a write
   does (item 13): the blob is durable and whole; a `put_blob` whose result is discarded leaves a blob no document
   references, which a later blob GC collects, exactly as a synchronous `put_blob` whose reference is dropped.
   `put_with_blob` stores the blob and puts the document. Cooperative cancellation of an upload is not offered: it
   would need a way for the blob store to stop between chunks and drop what it staged, which it does not have.
3. **No async `get_blob`.** It returns a `BlobReader`, whose reads are I/O on the caller's thread: an async form would
   resolve to a handle that then blocks the caller's executor on every read. An async program reads a blob by ranges
   with `get_blob_range`, each a job on the pool. (Between two range reads a blob that no document references can be
   collected; a `BlobReader` pins it. A program that streams a whole blob from async code can move a synchronous
   `Db`'s `BlobReader` to a thread of its own.) `get_blob` does not write into a caller's writer, so there is no
   borrowed writer to decide about.
4. **Typed values.** `put_struct` writes the value as JSON on the caller's thread when it is called, so it borrows the
   value only for the call and needs no `Send + 'static` bound on `T`; a value that cannot be written is refused at
   once with `InvalidArgument`, and nothing is queued. The JSON is read against the schema on the pool, as
   `put_json` does. `get_struct` builds its `T` on the pool, so `T: DeserializeOwned + Send + 'static`.
5. **`backup` runs to its end.** A backup is a copy of two files (SPEC §4.8) with no point to stop at that would leave
   nothing: `write_backup` has no cancellation, and its clean-up runs only on an error. So a dropped future does not
   stop a long copy; the backup ends complete at `dest`, or is cleaned up as on any error. A caller that wants no
   backup drops the future before the job starts, or removes `dest` after.
6. **`refresh`** reopens and swaps in one state under its lock: no halfway state, so it runs to its end.
7. **`collection_names` stays synchronous**, as `collection` does (item 16): a lookup in the published state, which
   does no I/O of its own, so a job would only add a thread hop (item 14 on the lock it reads under).
8. **Reads** (`get_json`, `get_struct`, `get_blob_range`, `search_json`) run under a token, as `get` and `search` do:
   a dropped future sets it; a lookup checks it before it reads (it has no point to stop at inside), and
   `search_json` passes it to the search, which stops soon after.
9. **Tested** in `crates/persia/tests/async_calls.rs` through the test `block_on`, on a pool of one thread held by the
   test hook: each call against its synchronous result and its job kind; each dropped before it starts (skipped,
   nothing left: no collection, document, blob or backup file); each change dropped after it starts (it ran whole);
   each read dropped after it starts (its token set, `Cancelled`); jobs queued at `close` (`Closed`); every owned
   reader dropped once its job is gone; and every test closes and reopens the file.
10. **No Go, TypeScript or C form yet.** The embedded bindings of ADR-0018 do not expose the async API, so these
    calls have no form there.
11. **`backup`'s `dest` is read at the call** (review): parsed as the synchronous backup parses it (a `file://` URL
    read, an empty or malformed one `InvalidArgument`, another scheme `Unsupported`), refused at once with nothing
    queued, and a relative path made absolute against the working directory at the call, so a later change of it does
    not move the backup. Whether `dest` is free is still checked by the job, when it runs.
12. **A skipped upload keeps its reader until the pool reaches it** (review): dropping a queued upload's future marks
    it skipped, but the job, and the reader moved into it, stay in the queue until a pool thread takes it or the close
    (or the drop of the `AsyncDb`) completes the queue. A reader that holds a file or a socket keeps it until then.
13. **The synchronous calls on the async handles** (review): every call of `Db` and `Collection` that does
    no I/O of its own has a synchronous form on `AsyncDb` or `AsyncCollection` (the rows above), so an async program
    needs no `Db` beside its `AsyncDb`. Only `get_blob` (item 3) and the hidden test hooks have none.
14. **"No lock" means no writer mutex** (re-review). `collection`, `collection_names`, `AsyncCollection::schema` and
    `to_struct` read the published state through the read side of its lock, and `block_cache_stats` reads counters
    under the cache's mutex. None does I/O of its own and none waits for the writer. On a read-write database the
    write side of the state lock is taken only at close. On a read-only database a running `refresh` holds it while it
    refreshes the pack, so these calls can wait for that I/O. Item 16 above says `collection` "takes no lock": read it
    with this correction. Moving the pack refresh out from under the write side is not part of this change.

## Amendment (2026-11-27): `JobFuture`'s auto traits in public terms (ROADMAP 10.1.36)

The public-API snapshot (`crates/persia/public-api.txt`, ADR-0063) listed `JobFuture<T>`'s auto-trait impls as
`where alloc::rcs::arc::Arc<Slot<T>>: Send` (and `Sync`, `Unpin`), naming the facade's private `Slot<T>`. The rustdoc
of the dated nightly writes a synthesized auto-trait impl's bounds as the types of the fields that carry the type
parameters, without reducing them to the parameters (a scratch crate shows it for any field: `Mutex<Option<T>>`,
`PhantomData<T>` and a private wrapper are written as they are; only a field of type `T` reads `T: Send`).

**What the conditions are** (unchanged by this amendment, derived from the fields): `JobFuture<T>` holds
`Arc<Slot<T>>`, `Option<JoinHandle<()>>` and a `bool`; the last two are `Send`, `Sync` and `Unpin` for every `T`.
`Arc<X>` is `Send` and `Sync` exactly when `X: Send + Sync`. `Slot<T>` holds `Mutex<State<T>>` and
`Option<CancelToken>` (`Arc<AtomicBool>`: both always). `Mutex<S>` is `Send` when `S: Send` and `Sync` when `S: Send`;
`State<T>` holds a `Phase`, an `Option<Waker>` and an `Option<Result<T, persia::Error>>`, whose error is `Send + Sync`,
so `State<T>: Send` exactly when `T: Send`. Therefore:

- `JobFuture<T>: Send` exactly when `T: Send`;
- `JobFuture<T>: Sync` exactly when `T: Send` (not `T: Sync`: the result crosses threads through the mutex, and a
  shared `&JobFuture` gives no access to it);
- `JobFuture<T>: Unpin` for every `T` (`Arc` is always `Unpin`; `poll` already relies on it through `Pin::get_mut`);
- `UnwindSafe` and `RefUnwindSafe`: never, as before (the snapshot's `!` lines are unchanged).

**Decision.** `Unpin` is stated in code, `impl<T> Unpin for JobFuture<T> {}`: a safe trait, so a plain impl, exactly
today's condition, and the snapshot reads `impl<T> core::marker::Unpin for persia::JobFuture<T>`. `Send` and `Sync` are
unsafe traits: an explicit impl needs `unsafe`, which this crate forbids (CLAUDE.md), so they stay derived by the
compiler, and the snapshot's renderer states their bounds: `STATED_AUTO_TRAIT_BOUNDS` in
`xtask/src/public_api/render.rs` holds `(persia::JobFuture<T>, Send, T: core::marker::Send)` and the same for `Sync`,
and a synthesized auto-trait impl whose bounds name a type rustdoc's `paths` does not list is rendered with its entry,
or fails the rendering without one (so a new private name in such bounds cannot reach the snapshot unnoticed). The
entries are not computed by the renderer; what keeps them true is `crates/persia/tests/job_future_auto_traits.rs`:
generic functions the compiler checks for every `T: Send` (`Send` and `Sync`) and every `T` (`Unpin`), and
compile-time probes (an inherent associated constant behind a `Send` or `Sync` bound, with a trait's constant of the
same name standing in when the bound does not hold, checked against `u8`, `Rc`, `Cell` and `MutexGuard` first) that
`JobFuture<Rc<u8>>` and `JobFuture<MutexGuard<'static, u8>>` are neither `Send` nor `Sync` and `JobFuture<Cell<u8>>`
is both. A change of the fields that changes a condition fails that test to compile, and the entry is updated with it.

**Alternatives turned down.** Restructuring the fields so rustdoc writes public bounds: only a field of type `T` does,
which a shared slot cannot be; a field of public std types (`Arc<Mutex<(..)>>`) would still be written whole, would
need the slot's phase and waker in std types too, and would bend the code to the renderer. A type-erased slot
(`Arc<dyn Any + Send + Sync>` and a marker) needs `T: 'static` and a downcast at every poll. Renderer rules that compute
auto traits would reimplement the trait solver.

Snapshot change: the three lines `where alloc::rcs::arc::Arc<Slot<T>>: ...` became
`impl<T> core::marker::Send for persia::JobFuture<T> where T: core::marker::Send`, the same for `Sync`, and
`impl<T> core::marker::Unpin for persia::JobFuture<T>`. The snapshot test now checks that no line names `Slot<` and
that the three lines are listed.

## Amendment (2026-11-28): the pack refresh stays under the state lock (ROADMAP 10.1.38)

Item 14 of the 2026-11-27 amendment recorded that on a read-only database a running `refresh` holds the write side of
the state lock while it refreshes the pack, so the lookups that take the read side (`collection`, `collection_names`,
`Collection::schema` and its async form, `to_struct`, and every search, get and blob read, which take it too) wait
for that I/O, and left moving it out for later. Decided now: **it stays**, and SPEC §10.6 says what a lookup
observes.

1. **Why it cannot simply move.** The pack is one `PackStore` handle behind an `Arc` that every blob read shares, and
   `PackStore::refresh` catches it up **in place**. Refreshing it before the swap, outside the lock, would make the new
   pack visible to blob reads while the documents are still the old ones: a mix SPEC §9.3's pairing rule (documents
   change only together with the pack refresh) forbids, and one a read of a blob a later document references could
   observe before that document exists. The swap of the documents and the pack must be one event under the write side.
2. **Why a second handle is not taken.** A move that keeps the pairing needs a fresh pack handle prepared outside the
   lock and swapped in with the documents. The only primitive for that is `PackStore::reopen`, which is a full
   read-only open: recovery rebuilds the index by scanning every committed frame (`12288..log_end`), so each refresh
   would re-read the whole pack, where today's `refresh` reads the slot and only the frames appended since. A
   primitive that forks the current handle's index and catches the fork up incrementally (and remaps the fork where
   the mapped-pack path of ROADMAP 10.1.23 is on) is a new persia-blob API whose design belongs to an ADR of its own,
   and is not needed for correctness.
3. **What the wait is.** A lookup that arrives during the event waits for the documents' swap and the pack's catch-up:
   one open of the pack file, the slot pages, and a scan of the frames committed since the last refresh. Two cases
   read the pack whole: a refresh that finds the pack newly created (the first `put_blob`), and one that finds it
   replaced by a GC rewrite (`PackReplaced`, then `PackStore::reopen`). The reopen of the documents, the longer part
   of a refresh, runs before the lock is taken, as before; only another refresh waits for it.
4. **What a lookup observes.** Before the event the old pair, after it the new pair, never a mix; a blob stream in
   flight keeps the handle it reads. On an error nothing changes: the documents are put back when the pack refresh
   fails, and the reader lease is updated (`set_open`) only when it succeeds. This amendment changes no code path;
   it adds the hidden test hook `OpenOptions::refresh_hook` (`RefreshHook`, `RefreshStep::{Reopened, RefreshingPack}`,
   item 9's kind of hook), called on the refreshing thread, so `crates/persia/tests/refresh_lock.rs` can hold a refresh
   inside its pack refresh and pin that lookups started meanwhile complete with the new state once it ends, and that
   two refreshes and a lookup racing it all complete.
5. **When to revisit.** If a reader that refreshes on a timer (SPEC §11.4) shows lookups waiting on packs the writer
   appends to heavily, the fork-and-catch-up primitive of item 2 is the way, with its own ADR and a benchmark.

## Amendment (2026-11-30): the search pool is the engine's own, of four threads (ROADMAP 15.2.23)

The decision above counts the embedded stack's threads (one maintenance thread per read-write `Db`, joined at
`close`; the async pool with the feature). One set was implicit: the views of a search under `Threads::Global`,
the facade's only choice, ran on **rayon's global pool**, one thread per logical CPU, started by rayon on first use,
never joined, and shared with whatever else the embedding runs on rayon (ADR-0032 noted the sharing for merges,
which got a thread of their own). ROADMAP 15.2.23 measured that pool (`docs/perf/2026-11-30-pool.md`): a query has
as many tasks as views (six on the harness's 200k index), so twelve workers woken per query found nothing to do
most of the time, which cost 0.74 ms of CPU and 17 context switches per `term` query of 0.13 ms, and bought no
latency over four threads (p99 0.42 ms with four against 0.45 with twelve; p50 0.10 against 0.13).

1. **`Threads::Global` runs on a pool the engine owns**: `SHARED_POOL_THREADS` (4, or the machine's parallelism
   when that is less) rayon threads named `persia-search-N`, built on first use (`LazyLock`), shared by every
   search of the process that chooses it. Rayon's global pool is no longer used by the engine, and
   `RAYON_NUM_THREADS` no longer sizes searches; a caller that wants another size builds a `SearchPool` and picks
   `Threads::Pool`, as before.
2. **Thread accounting.** Four process-wide threads, started lazily by the first dispatched search, not joined at
   any `Db`'s `close` (they belong to the process, as rayon's did, and park on a futex when idle); the facade's
   `close` promise (item 2 of the decision) is unchanged, since these threads hold no handle to a `Db`: a view's
   task borrows the snapshot for the search's duration, and `close` waits for searches as it did. Should the
   operating system refuse the threads, the pool is `Err` and every `Threads::Global` search runs on the calling
   thread (no panic in a library on an OS failure).
3. **The number is measured at concurrency 1 on a 6-core machine**; the server's load test (ROADMAP 15.1.3) is
   where concurrency is read, and the constant is re-fitted there if it reads otherwise. The engine's
   calling-thread threshold (SPEC §7.3, 15.2.10) and 15.2.22's view on the calling thread stand beside it.
   What that leaves open, stated plainly (the review of PR #154): the default was fitted on a single client, one
   search at a time, and it trades CPU per query for parallelism the process no longer has. Searches running
   concurrently from several threads of the embedding share the four threads, where on rayon's pool each found
   idle workers of its own, so under concurrent load the process's search throughput may be lower than before
   this amendment. That is not a measured fact either way: the harness's `profile` has one client, and the size
   is not raised to the CPU count on the strength of that guess. 15.1.3 measures it; SPEC §7.3 says the same, so
   an embedding that runs many concurrent searches knows to build its own `SearchPool` meanwhile.

## Amendment (2026-12-24): `persia-server` reaches the database through `AsyncDb`; `committed_seq` is public (ROADMAP 13.0.4)

Decided by the owner on 2026-12-24 (part 32, decisions 3 and 4), before the server's first handler.

1. **Item 10 reads** "... `persia-server` may use tokio, axum and tonic, and uses the embedded crates only through
   their runtime-free API: the synchronous calls, and the `async` feature's `AsyncDb`, which needs no runtime."
   `cargo xtask check-deps` is unchanged: `async` adds no dependency and the walk resolves `--all-features`.
2. **No `spawn_blocking` on the database.** The server calls it only through `AsyncDb` and `AsyncCollection`. A
   dropped RPC future skips a queued job and cancels a running search or get (item 13). The database's threads stay
   its own, joined by `AsyncDb::close`. A running blocking task cannot be cancelled, and dropping the runtime
   waits for it without bound (or leaves it running, under `shutdown_background`).
3. **What the server owns.** It bounds what it submits (the queue is unbounded; ROADMAP 13.0.12). It holds the
   `AsyncDb` by value behind a lock, never in an `Arc` it must unwrap. It stops in this order: stop accepting,
   drain, `AsyncDb::close` awaited to its end, then the runtime. A job still queued at close resolves `Closed`.
   The drain is the transport's: it waits for every connection, with no deadline until ROADMAP 13.0.10, so a peer
   that does not answer the shutdown holds the close (SPEC §14).
4. **`AsyncDb::committed_seq(&self) -> Result<u64>`**, synchronous with no job, is the form of the now public
   `Db::committed_seq` (ADR-0063, amendment of ROADMAP 13.0.4) that item 13 of the **ROADMAP 10.1.26 amendment**
   requires. That amendment's table row of hidden test hooks no longer lists it. Item 9's
   "`Db::committed_seq` shows the latest commit" now names the public call.

## Amendment (2026-12-25): the async forms of `schema_json` and `create_collection_json_stored` (ROADMAP 10.1.87, 13.0.23)

Decided by the owner on 2026-12-25 (part 33, decision D3), with ADR-0063's amendment of the same leaves. Two rows join
the table of the ROADMAP 10.1.26 amendment:

| Call | Form | Dropping the future once the job has started |
|---|---|---|
| `AsyncDb::create_collection_json_stored(impl Into<String>)` | async, resolves to `(AsyncCollection, String)`; the JSON is read, and the stored schema's text written, on the pool | runs to its end (created and committed; the handle and the text are discarded) |
| `AsyncCollection::schema_json()` | synchronous on `AsyncCollection`: a lookup in the published state and a text written from it on the caller's thread, as `schema()` | (no job) |

1. **`AsyncCollection::schema_json`** is the synchronous form that item 13 of the ROADMAP 10.1.26 amendment
   requires of a call that does no I/O of its own; item 14 there covers it as it covers `schema()`. Tested in
   `crates/persia/tests/async_calls.rs`: it queues no job.
2. **One job.** The create, its commit and the stored schema's text are one job of the pool, under the writer's
   mutex (item 1): what the future resolves to is fixed before the job ends, so nothing that runs after it, a drop
   or another create of the name, reaches it. A schema read through the handle afterwards is the schema of the
   collection the name reaches then.
3. **Item 13, as for every write.** Dropped before its job starts, it is skipped and creates nothing; once started
   it runs to its end; still queued at `close`, it resolves `Closed`. Its job kind is the creates'.
4. **The server** (the amendment of ROADMAP 13.0.4) builds `CreateCollection`'s answer from that one future and
   reads only `manifest_seq` after it (SPEC §12.2). It does not call `AsyncCollection::schema_json`, which would
   write the text on a runtime thread.
5. **Tested** in `crates/persia/tests/async_calls.rs`: in the tables of item 9 of the ROADMAP 10.1.26 amendment,
   and on a pool of one thread with a create, a drop and a create of another schema queued in that order, where
   the first future resolves to its own text. That order does not hold the read's place under the mutex
   (ADR-0063, the amendment of the same leaves, item 6).
6. **No Go, TypeScript or C form** of the async call (item 10 of the ROADMAP 10.1.26 amendment).

## Amendment (2026-12-25): the server's stop is bounded (ROADMAP 13.0.20)

Decided by the owner on 2026-12-25 (part 33, decision D1), before the document calls.

1. **Item 3 of the 2026-12-24 amendment reads** "... It stops in this order: stop accepting and refuse writes,
   wait for its connections for at most the stop bound (SPEC §14), `AsyncDb::close` awaited to its end, then the
   runtime. A job still queued at close resolves `Closed`." Its last sentence, on a drain with no deadline, is
   replaced by items 2 and 3 here.
2. **The wait is the transport's, the bound is the server's.** tonic's serve future ends only when every
   connection has, with no timer, and tonic spawns each connection without keeping a handle on it. The server
   races that future against a timer that starts when the stop fires (`STOP_BOUND`, 5 s, a constant until ROADMAP
   13.0.10 makes it a setting, with 11.4.1), and at the bound stops waiting. It cannot end the connections: they
   are dropped with the runtime, after the close, and a peer reads its connection's end with no status (`UNKNOWN`,
   "transport error", at a tonic client) unless a `Closed` answer could still be written. The server exits 0 and
   logs one warning. An orderly cut is ROADMAP 13.0.10.
3. **The close is never raced.** The bound covers the wait for connections only. `AsyncDb::close` is awaited to
   its end whatever the bound cut: a close whose future is dropped finishes on a detached thread, which the
   process's exit would kill in the middle of the final commit. A job that is running at the close runs to its end
   (item 13), so a long job, unlike a slow peer, still holds a stop past the bound (ROADMAP 13.0.10).
4. **Writes are refused from the stop on.** The server's phase gains `Stopping`, between `Ready` and `Closing`, set
   before the transport is told to stop: the database is still there, a read and the `manifest_seq` of a call in
   flight are served, and a write is refused with `Closed` under the lock that queues one, so no write is queued
   once the stop began. One helper submits every write the server serves. A handler that waits on its client and
   not on a job (the `Put` stream of ROADMAP 13.0.5) watches a signal the stop sets, raced against its read and
   never against a job: it reads no further message and is answered `Closed` once its batch returned. "Answered"
   is what the server does: a client still sending large messages read a transport error in 13 of 75 stops.
5. **What the refusal does not say.** It means "not applied" inside the server only. A write in flight whose job
   ends during the close is applied and answers `Closed` too (its `manifest_seq` is read after the job, from a node
   that is closing), so SPEC §12.2's rule stands: a write that failed `UNAVAILABLE` may have been applied.
6. **The bound is a parameter, for the tests.** `serve` takes one options value. The binary passes `STOP_BOUND`;
   a test that is not about the bound passes `Duration::MAX`, so a stop that needed the bound fails it. A zero
   bound is a timer of about a millisecond (measured: never ready at its first poll): it is used only beside a
   peer that can never end, or by a test that asserts nothing after its stop, and orders nothing. No paused clock
   (tokio's `test-util`).
7. **Nothing new is depended on.** The timer and the signal are tokio's `time` and `sync`, which the workspace
   entry turns on. No `spawn_blocking`, no facade call, no change to the signal handlers or to the close.

## Amendment (2026-12-25): `AsyncCollection::put_batch_json`; the server gates its writes (ROADMAP 13.0.5)

Decided by the owner on 2026-12-25 (part 33, decision D4), before the server's first document call.

1. **One more row of the ROADMAP 10.1.26 amendment's table**: `AsyncCollection::put_batch_json(Vec<String>)`, async;
   every text is read on the pool, before any document is put; dropping the future once the job has started: runs
   to its end. Its hidden `JobKind` is `PutBatchJson`, a write (ADR-0063, amendment of ROADMAP 13.0.5).
2. **Item 3 of the ROADMAP 13.0.4 amendment, "It bounds what it submits", starts with the writes.** A write job
   waits on the writer mutex (item 1) while it holds a pool thread, and reads share the pool (item 12): writes
   submitted without a bound hold every thread, and a read then waits in the queue (measured in part 33 with 16
   writers: a `get` at 34 ms, against tens of microseconds once fewer writes are submitted than the pool has
   threads). So `persia-server` takes a permit before it submits a write job (`Commit`, `CreateCollection`,
   `DropCollection`, `Delete`, each message of a `Put`), through the one helper that also checks the stop's phase
   (amendment of ROADMAP 13.0.20), and holds it until the job returned and, since ROADMAP 13.0.50, the handler
   has read the answer's `manifest_seq`: the stop takes every permit before it closes the database, which is how
   it waits for the writes in flight. There are `max(1, threads - 1)` permits,
   where `threads` is the `OpenOptions::async_threads` the server opens the database with, set explicitly to the
   default's value (`min(4, cores)`): `AsyncDb` has no public getter for its pool's size, and `serve` takes the
   gate's size in its options, beside the stop's bound, for a database a test opened.
3. **A mitigation, not a promise.** With one thread the gate has one permit, the pool's size, and a read waits. A
   write whose call was dropped (a reset, a client deadline) gives its permit back while its started job runs to
   its end (item 13), so it is no longer counted. The server promises only that it bounds the writes it submits at
   a time.
4. **A `Put` stream has one job at a time**: the server reads a stream's next message only once the batch of the
   one before returned. The wait for a permit and the read of the next message are raced against the stop's signal;
   a job is never raced.
5. **No facade change.** The gate is the server's (`tokio::sync::Semaphore`; tokio's `sync` is on in the workspace
   entry). The queue itself, the calls, the streams and the connections stay unbounded until ROADMAP 13.0.12.

## Amendment (2026-12-26): `AsyncCollection::search_json_text`; the server's `Search` (ROADMAP 13.0.6)

Decided by the owner on 2026-12-26 (part 35, decisions 1 to 3 and 5), before the server's `Search`.

1. **One more row of the ROADMAP 10.1.26 amendment's table**: `AsyncCollection::search_json_text(impl Into<String>)`,
   async, a read, resolves to a `String`; the request JSON is read, the search run and the response's JSON text
   written on the pool (ADR-0063, amendment of ROADMAP 13.0.6). Dropping the future once the job has started: token
   set, as for `search_json`; the search stops soon after (SPEC §7.3) with `Cancelled`, which nobody receives.
   Reading the documents of a page that was already ranked and writing its text are not interrupted. A `timeout_ms`
   runs from when the job starts, not while it is queued. Its hidden `JobKind` is `SearchJson`, a read: one kind for
   both forms, as `get_json` and `get_struct` share `GetJson`.
2. **The server's `Search` is that one future.** The handler checks `min_seq`, looks the collection up, queues the
   job under the read side of its lock, awaits it, and reads `manifest_seq` (SPEC §12.2): the shape of `Get`. It
   never calls `SearchResponse::to_json` itself, which would write a page on a thread of the runtime.
3. **A client that cancels or disconnects adds no mechanism.** The handler's future is dropped (item 2 of the
   ROADMAP 13.0.4 amendment), and its `JobFuture` with it: a search still queued is skipped, and one that has
   started has its token set (item 13). The server tests the queued half (`src/service.rs`: a handler polled once
   and dropped behind a held pool thread, observed through the block cache's counters, which a search of a segment
   moves). That a search which has started stops is this crate's test, with the pool's hook
   (`crates/persia/tests/async_calls.rs`); the server does not turn `test-hooks` on (ADR-0079 item 8), so it does
   not show that half.
4. **The stop is unchanged** (the amendment of ROADMAP 13.0.20). A `Search` is a read: a stopping node queues it
   (item 4 there), a search still queued at the close resolves `Closed`, and a search that is running at the
   bound holds the close, as any running job does (item 3 there). Nothing cancels a running read at the stop or at
   the bound, and a request has no `timeout_ms` unless it sets one: cancelling the reads in flight is the stop's
   design, ROADMAP 13.0.10.
5. **No bound on the response.** The job builds the whole page in memory, and the server sets no send limit (the
   amendment of ROADMAP 13.0.5): a client keeps a page small with `limit` and `projection`. What bounds it is
   ROADMAP 13.0.12, with every other response. **Amended 2026-12-27 (part 36):** `--max-response-bytes` now bounds
   the response the server sends, checked once the page is built (ADR-0079 item 11); a bound while the text is
   written is ROADMAP 13.0.35 (part 43: the job now writes at most the
   limit, ADR-0063 amended 2026-12-31).
6. **The blob calls (ROADMAP 13.0.7) add no row and no mechanism.** The server's `PutBlob` is `AsyncDb::put_blob`
   over the message's bytes, a write: the sixth that takes a permit of the write gate, through the same helper
   (item 2 of the amendment of ROADMAP 13.0.5 lists five: `Commit`, `CreateCollection`, `DropCollection`, `Delete`,
   each message of a `Put`), so the stop refuses it as it refuses them. A `PutBlob` whose handler is dropped once
   its job has started runs to its end (the ROADMAP 10.1.26 amendment's table); one dropped while its job is still
   queued is skipped, and its bytes stay in the queued job until the pool reaches it. The server's `GetBlob` is
   `AsyncDb::get_blob_range` over the whole blob, a read: it takes no permit, and a stopping node serves it.

## Amendment (2026-12-29): the stop answers the calls left at its bound (ROADMAP 13.0.10)

Decided by the owner on 2026-12-28 (part 39). The design is ADR-0079 item 14; what it changes here:

1. **The bound is a setting**, `--shutdown-timeout` (5 s by default), no longer `STOP_BOUND` (item 2 of the
   amendment for ROADMAP 13.0.20).
2. **At the bound the server ends the calls, not only its wait.** The request-id service drops the future of each
   call that is still open and answers `Closed` itself. That is item 13's cancellation and nothing new in the
   facade: a queued job is skipped, a search or a get that is running has its token set. A call that queued a
   write is awaited instead, since its job runs to its end. So a read no longer holds a stop past the bound (item
   3 of that amendment, and item 4 of the amendment for ROADMAP 13.0.6); a write that is running still does.
3. **The close is still never raced**: not by the bound, and not by a second signal, which only passes the bound
   at once.

## Amendment (2026-12-30): `AsyncDb::is_poisoned` (ROADMAP 13.0.46)

`AsyncDb::is_poisoned(&self) -> bool` is the form of `Db::is_poisoned` (ADR-0063, amendment of the same leaf):
synchronous with no job, as `committed_seq`. It must not be a job: the pool may be full of the writes that wait behind the one
that fails, and the server asks from its health checks, which wait for none. The flags are set under the writer mutex,
when the call that had it ends (a write, a round of the maintenance thread, the close), and read without it.
