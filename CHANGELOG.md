# Changelog

All notable, user-visible changes to Persia DB are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). On-disk format versions are tracked separately
(SPEC §15) and are called out under **Format**, a project-specific section added to the standard ones.
Each release has a section `## [X.Y.Z] - YYYY-MM-DD`, newest first, under `## [Unreleased]`; `docs/releasing.md`
says how a release closes it, and `cargo test -p xtask` checks the shape. What a version number promises is
`docs/stability.md`. An entry that breaks a crate's API starts `` - **Breaking** (`crate`, ...): ``; for `persia`, CI's
`semver` job reads `[Unreleased]` for one (`docs/stability.md`, "How a change is checked").

## [Unreleased]

### Added

- `persia-engine`: `RemoteWriter` creates and writes a database in an object store, through any `Storage` with a strong
  listing, conditional creates and a compare-and-swap (ROADMAP 12.3.2, 12.3.6; SPEC §10.4). It commits, merges, and
  changes schemas as `Database` does. Nothing is deleted from the store yet, and `persia` does not open cloud URLs yet.
  A commit the store does not answer is repeated for `RemoteOptions::commit_budget` (60 s). `DatabaseError` has four new
  variants for it: `DatabaseExists`, `Lease`, `Fenced` and `CommitUnknown`. `Database<F>` is now an alias of
  `DatabaseWriter<Container<F>>`; code that uses it does not change.
- `persia-engine`: the write-ahead log of a database in an object store (ROADMAP 12.3.4; SPEC §10.4, ADR-0082):
  `RemoteWriter` takes `Fsync` and `Async` writes, which go to objects of the log, one for a whole batch, and an open
  replays what no commit has. A fence object of each open keeps an earlier writer's late writes out. `wal::LogObject` is the object's
  encoding, and `DatabaseError` has two new variants: `WriteUnknown` and `LogObject`.
- `persia-engine`: `lease::WriterLease`, the writer lease of a database on an object store (ROADMAP 13.1.1; SPEC §11.3,
  ADR-0083): it keeps a second writer out and gives each open a fence token of its own.
- `persia-storage`, `persia-cloud`: a compare-and-swap, `Storage::get_versioned` and `Storage::put_if_version`, on the
  memory and cloud backends (SPEC §10.1). Both are provided methods that answer `Unsupported`. An overridden endpoint
  has it only with `CloudOptions::compare_and_swap(true)`.
- `persia-engine`: `RemoteDatabase` opens and refreshes a database read-only from any `Storage` holding the remote layout
  (ROADMAP 12.3.3, 12.3.7; SPEC §10.4). It shows committed documents only, and `persia` does not open cloud URLs yet.
  `DatabaseError` has four new variants for it: `NoDatabase`, `MissingObject`,
  `ManifestKey` and `WentBack`; `ReadError` has `Store`, which keeps the class of a store's failure.
- JSON text of at most a length (ROADMAP 13.0.35; ADR-0063 amended): `Collection::get_json_within` and
  `Collection::search_json_text_within`, and the same two on `AsyncCollection`, take the most bytes the caller has a
  use for and refuse a longer text with `ErrorCode::Limit`, without holding it whole; a search stops reading its
  page's documents once they are known to pass the bound.
- CI checks `persia`'s public API with cargo-semver-checks (ROADMAP 10.5.12; `just semver`, `scripts/semver.sh`):
  the `semver` job compares it with the release on crates.io (the default features and `async`, the surface
  `docs/stability.md` covers) and fails a change that breaks it without the bump that page requires. Between two
  releases a break passes when `[Unreleased]` of this file declares it, with an entry `` - **Breaking** (`persia`): ... ``,
  and after that declaration nothing more is checked until the release; a release PR fails when its version does not
  carry the bump its breaks need, except from a pre-release such as `0.1.0-alpha`, after which the tool reads `0.1.0`
  or a later pre-release as a major release. The tool is a download pinned by version and SHA-256, a dependency of no
  crate. The tool does not follow the types `persia` re-exports from its dependencies (`Document`, `CollectionSchema`,
  the query and relaxation types, `BlobRef`), so the job also compares `crates/persia/public-api.txt` with the one in
  the release's package on crates.io while the workspace's version is a release there (ROADMAP 10.5.29): a line of
  the release's that is gone or changed, or a variant added where it shows no `#[non_exhaustive]`, fails under the
  same rule; `docs/stability.md` lists what that comparison cannot see.
- A list of accepted snapshot changes, `scripts/semver-accepted.txt` (ROADMAP 10.5.32): the snapshot comparison also
  fails changes that break no caller (a renamed parameter, a function made `const`, a new rendering of the same
  signature after a change of the renderer or of the nightly). Such a change now passes without a `**Breaking**`
  declaration when its pull request adds an entry to the list: the release's line (`- ...`) and the line that
  replaces it (`+ ...`), where review sees them. An entry the change does not need fails the job, declared or not,
  and while the workspace's version is not released (the release PR, which empties the list) any entry fails it.
- The snapshot `crates/persia/public-api.txt` shows whether a struct can be built by its fields (ROADMAP 10.5.33): a
  struct with a private field ends with `{ /* private fields */ }`, as a tuple struct shows one as `_`. The `semver`
  job now also fails a field added to a struct the release shows as buildable (neither `#[non_exhaustive]` nor
  marked), which breaks a caller's struct literal, unless the break is declared. The new mark rewrote 22 lines of
  the snapshot, accepted in `scripts/semver-accepted.txt`; the structs themselves did not change. Four structs of
  `persia`'s surface could then be built by a caller: `BuiltinAnalyzer`, `FacetCounts`, `FacetValue` and
  `RelaxOptions`; since ROADMAP 10.5.35 only `BuiltinAnalyzer` can (see Changed).
- An install script for Linux and macOS, `scripts/install.sh` (POSIX `sh`, ROADMAP 10.5.7; `docs/releasing.md`, "The
  install script"): fetched from `main`, it installs `persia` from the newest Release (a pre-release included) or the
  one `--version` names, into `--to` (default `$PERSIA_INSTALL_DIR`, or `~/.local/bin`). It verifies the signature
  of `SHA256SUMS` with cosign and the documented identity, then the archive against its checksum before unpacking
  it, and installs nothing when either fails; without cosign, or with one older than 3.1.3, it stops unless
  `--no-signature` is given. On a machine with no archive it installs (Windows, which it sends to `install.ps1`;
  Linux with musl; 32-bit; another system) it says so and exits non-zero. CI's `install` job runs it on
  Linux and macOS.
- An install script for Windows, `scripts/install.ps1` (Windows PowerShell 5.1 or PowerShell 7, ROADMAP 10.5.7;
  `docs/releasing.md`, "The install script"): the same contract as `install.sh` for the `.zip` of
  `x86_64-pc-windows-msvc` (`-Version`, `-To`, default `$env:PERSIA_INSTALL_DIR` or `~\.local\bin`, and
  `-NoSignature`), fetched from `main` and run with `powershell -ExecutionPolicy Bypass -File .\install.ps1`. It does
  not change the PATH. On 64-bit Arm and 32-bit x86 Windows, which have no archive, it says so and exits non-zero.
  CI's `install` job runs it on Windows with a pinned cosign; `just lint` lints it with PSScriptAnalyzer, pinned
  with the PowerShell it runs on (`scripts/powershell.sh`).
- `cargo binstall` metadata in `persia-cli` and `persia-server` (ROADMAP 10.5.5; `docs/releasing.md`, "cargo
  binstall"): `[package.metadata.binstall]` names the release archive of each target and the binary inside it, so
  `cargo binstall persia-cli@X.Y.Z` installs the prebuilt `persia` from the release of that version (a pre-release
  is picked only when named), and builds from source on a target with no archive it can run (binstall's
  `quick-install`, a third party's builds, is off). It reaches crates.io with the next published release. binstall
  checks no Sigstore signature and no checksum: the table has no `signing` section (ROADMAP 10.5.31). CI's
  `binstall` job resolves every target against the Release and installs `persia` that way on Linux, macOS and
  Windows.
- A Homebrew tap, [`tomiok/homebrew-persia`](https://github.com/tomiok/homebrew-persia) (ROADMAP 10.5.6;
  `docs/releasing.md`, "Homebrew"): `brew install tomiok/persia/persia` installs `persia` on macOS (Apple silicon and
  Intel) and on Linux (x86_64 and 64-bit Arm) from the archive of the Release the tap was last updated to (the
  newest, a pre-release included, once the tap's `update` workflow has run for it), checked against the `sha256` its
  formula holds. The full name taps the repository and trusts that one formula of the tap (in a terminal Homebrew
  asks first), and after that install the short name works for that formula; to install by the short name,
  `brew install persia`, run `brew tap tomiok/persia` and `brew trust tomiok/persia` first. `scripts/tap.sh` writes the tap's two formulae (`persia`, and `persia-server`, a placeholder until the server exists)
  from a Release's `SHA256SUMS` after verifying its signature with cosign, and the tap's own `update` workflow,
  started by hand with the tag after a release, commits them with its run's own token: no secret is stored, and
  the release workflow did not change. That commit has not been made yet: the first formulae were pushed by hand,
  both runs for `v0.1.0-alpha` found nothing to commit, and the next release's run is the first that commits (ROADMAP
  10.5.47). Homebrew itself checks no signature, and on a Mac it installs these formulae only where Xcode or the
  Command Line Tools are. CI's `brew` job installs `persia` from the tap on `macos-26`, `macos-26-intel`,
  `ubuntu-latest` and `ubuntu-24.04-arm`, downloads `persia-server`'s archive against its formula's `sha256`
  (ROADMAP 10.5.49), and audits both formulae. A run of the tap's workflow with another `ref` of this repository,
  started on the tap's `main`, prints what it would change and commits nothing (ROADMAP 10.5.48).
- For contributors: a repo check reads the samples for the two limits a search reads on the database's monotonic
  clock (ROADMAP 10.5.43; `xtask/src/repo_checks/sample_clocks.rs`, run by `cargo test -p xtask`). In the Rust
  samples of the website guides, in `persia`'s examples and in `persia`'s doctests, a search timeout is zero or at
  least 5 seconds, written as `Duration::ZERO`, `Duration::from_secs(N)`, `Duration::from_millis(N)` or
  `"timeout_ms": N`; and a sample with a line that names a relaxation outcome (`relaxation.`, `.relaxation` or
  `RelaxLevel::`) sets `budget_ms` 60000, or has each such line in the check's list with its reason (it states what
  L0 or the L5 fallback returns, or only prints). An entry of the list that no line needs fails the check. Not
  covered: `persia-engine`'s doctests, a sample that states an outcome without those words (one that asserts only
  hits), and on which collection or request of a sample the budget is set; the module's docs list the rest.
- `persia stats` names each `text` field's analyzer and version, and marks a version that a newer built-in supersedes
  (ROADMAP 10.5.51; SPEC §8.6, ADR-0025). Each collection's block has an `analyzers` row, such as `"body" es@1
  (superseded by es@2), "title" standard@1 (superseded by standard@2)` for a database `0.1.0-alpha` wrote. In
  `--json`, the object of a `text` field gets the key `analyzer`, `{name, version, current, superseded}`. A name that
  is no built-in of this build, an analyzer the application registered or a newer build's built-in, is marked `(not
  a built-in of this build)`, and `current` and `superseded` are `null`: the command cannot load it or tell the two
  apart. The open still says nothing, and the embedded API has no method for this.
- `persia_storage::CloudUrl` parses the cloud URLs of SPEC §10.2 (ROADMAP 12.1.2): `s3://bucket/prefix`,
  `gs://bucket/prefix` and `az://account/container/prefix`, with each provider's bucket, account and container naming
  rules, a percent-decoded prefix that must be a valid key, and one canonical text that parses back to the same URL.
  No backend uses it yet.
- `persia_storage::ByteSource` re-exports `persia_format::ByteSource`, the type `Storage::get_range` returns, so a
  backend outside the workspace's format crate can name it (ROADMAP 12.1.1).
- `persia_storage::KeyDefect::ObjectNameTooLong`: a key whose object name in a cloud store (the URL's prefix, a `/`,
  then the key) would pass the providers' 1024 bytes (SPEC §10.1.2). Only the cloud backends report it.
- A request budget for storage retries (ROADMAP 12.1.5; SPEC §10.1): `persia_storage::retry::Clock::monotonic`, a
  provided method, is time since a fixed origin that a change of the wall clock does not move (`ManualClock` moves it
  with `advance` and `sleep`, never with `set`); `retry::deadline(clock, budget)` turns a budget into a deadline on
  it, unlimited when there is none or it would overflow; and `RetryPolicy::run_within` is `run` with that deadline: a
  retry starts only if its delay ends by the deadline, otherwise the call fails with the last error as it is. The
  first attempt always runs and an attempt in progress is never cut. `run` behaves as before. Each retry is now a
  `debug` event of target `persia_storage::retry` (the operation, the key or prefix, the retry's number, its delay and
  the error's kind), and a loop its budget ended is one more; no event holds an error's causes.
- `persia_storage::TracedStorage` wraps any `Storage` and states each call as one `debug` event of target
  `persia_storage::traced` (ROADMAP 12.1.5; SPEC §10.1): the operation, the key or prefix, the range, the bytes read
  or written or the objects listed, the outcome (`ok`, `created` or `already_exists`, or the error's kind with its
  top-level message, never its causes) and the time the call took on the wrapper's clock, read only while something
  listens. It forwards every call and the capabilities unchanged. No store uses it yet.
- `Db::committed_seq` and `AsyncDb::committed_seq` (ROADMAP 13.0.4): the seq of the newest commit a database shows,
  the `manifest_seq` the server returns (SPEC §8.4, §12.2). It grows with every commit and never goes down on one
  `Db`; on a read-only `Db` it moves at `refresh`. Before, it was a hidden test hook.
- `Db::is_poisoned` and `AsyncDb::is_poisoned` (ROADMAP 13.0.46; SPEC §8.4): whether a failed write, sync or commit of
  the database or of its blob pack, or a write that panicked, stopped it from writing until it is opened again. True
  before the call that failed returns, and after a background commit or merge that failed, which no call reports
  before `close`. It takes no lock, so it answers beside a commit that runs.
- `persia-server` is a gRPC server (ROADMAP 13.0.4; SPEC §12.2, §14), no longer the placeholder of `v0.1.0-alpha`:
  `persia-server --db <PATH>` serves one database over `persia.proto` v1, through the embedded `AsyncDb` (ADR-0064
  amended). It serves `Commit`, `Stats`, `CreateCollection`, `ListCollections` and `DropCollection` (ROADMAP
  13.0.18); the document calls came with ROADMAP 13.0.5, `Search` with ROADMAP 13.0.6 and the blob calls, `PutBlob`
  and `GetBlob`, with ROADMAP 13.0.7 (all below). `CreateCollection` returns the schema its own call
  stored, with its field ids (ROADMAP 13.0.23); `ListCollections` returns every name in byte order, and refuses a
  `min_seq` above the node's newest commit with `ABORTED` and `PERSIA_CONFLICT`. Flags: `--db` (required; a missing
  database is created), `--must-exist`, `--listen <IP:PORT>` (default `127.0.0.1:7878`: loopback, since the server
  has no authentication yet), `--log-level` and `--version`; the two flags of the message limits came with ROADMAP
  13.0.12 (below). It stops on SIGINT or SIGTERM (Ctrl-C on Windows;
  ROADMAP 13.0.20): it stops accepting, refuses with `UNAVAILABLE` and `PERSIA_CLOSED` the writes that reach it
  from then on, serves reads and the calls in flight, waits at most 5 seconds for its connections to end (a peer
  that never answers the shutdown, or one that connected and sent nothing, holds that wait for 5 seconds and no
  longer; the close is not counted in it), closes the database with its final commit, and exits 0, with a warning
  in the log when that bound cut the wait. A connection still open after the close is closed with no status (a
  tonic client reads `UNKNOWN`) unless its `PERSIA_CLOSED` answer could still be written. Exit status: 2 for a
  usage error, 3 when the open fails on corrupt bytes, 1 for any other failure. The Windows archive of
  `persia-server` imports `ws2_32.dll` (Windows Sockets).
- `persia-server` maps errors to gRPC statuses and gives every call a request id (ROADMAP 13.0.8; SPEC §12.2
  "Errors" and "Request ids", ADR-0079 item 7). A failed call's gRPC code follows the embedded `ErrorCode`
  (`NotFound` → `NOT_FOUND`, `AlreadyExists` → `ALREADY_EXISTS`, `Conflict` → `ABORTED`, `InvalidArgument` →
  `INVALID_ARGUMENT`, `Corrupt` → `DATA_LOSS`, `Unsupported` and `ReadOnly` → `FAILED_PRECONDITION`, `Io` →
  `INTERNAL`, `Transient`, `Closed` and `Poisoned` → `UNAVAILABLE`, `Limit` → `RESOURCE_EXHAUSTED`, `Cancelled` →
  `DEADLINE_EXCEEDED`), and the metadata key `persia-error-code` holds the code's name (`PERSIA_NOT_FOUND`, ...): the
  part to branch on. A write that reaches the service once the server is stopping, and any call that reaches it
  while its database is not open, answers `UNAVAILABLE` with `PERSIA_CLOSED` (a starting server accepts only once
  its database is open, so no client sees that half yet). A status message is the embedded message for the codes a
  request causes, and names only the code and the request id for the others (the server logs the rest); it is cut
  to 1024 bytes. A request may send `x-request-id` (1 to 128 bytes of letters, digits, `-`, `_`, `.`, `:`); the
  server makes one otherwise, returns it on every response the service produces (in the initial metadata of a
  success, with the status of a failure), and records it in the call's `tracing` span. `docs/stability.md` covers
  the codes and the key names (these two, and `persia-put-count`, which came with `Put`: below).
- `Collection::schema_json` and `AsyncCollection::schema_json` (ROADMAP 10.1.87; ADR-0063 and ADR-0064 amended): a
  collection's schema as JSON on `persia::Result`, with every option, its field ids and its analyzer versions.
  `Collection::schema` followed by `CollectionSchema::to_json` returns an engine error type. `persia-server` no
  longer formats an engine error for `CreateCollection`'s answer.
- `Db::create_collection_json_stored` and `AsyncDb::create_collection_json_stored` (ROADMAP 13.0.23; ADR-0063 and
  ADR-0064 amended): `create_collection_json` that also returns the JSON of the schema the call stored, the text
  of `Collection::schema_json`. The text is the create's own: a drop of the collection, or another create of its
  name, that runs afterwards does not change it, where `Collection::schema` reads the collection the name reaches
  at that moment.
- `Collection::put_batch_json` and `AsyncCollection::put_batch_json` (ROADMAP 13.0.5; ADR-0063 and ADR-0064
  amended): `put_batch` of documents given as JSON texts, each read with the collection's schema. Every text is read
  before any document is put, so a text that is not a valid document fails the call and puts nothing; its message
  starts with the text's position, counted from 0 (`document 1 of the batch: ...`). A closed or read-only database
  and a dropped collection are refused before a text is read. A document rejected while the batch is put keeps the
  ones before it, as in `put_batch`.
- `persia-server` serves `Delete` and `Get` (ROADMAP 13.0.5; SPEC §12.2, ADR-0079 item 8): the embedded `delete`
  and `get_json` of a collection, validated by the embedded API alone. `Delete` of an id that has no document
  succeeds, so a retried `Delete` is safe; an empty id is `INVALID_ARGUMENT`, one above 512 bytes
  `RESOURCE_EXHAUSTED`, and a read-only node (ROADMAP 13.2) answers `FAILED_PRECONDITION`. The call asks for no
  commit, so `DeleteResponse.manifest_seq` may or may not include the delete. `Get` returns the text the embedded
  `get_json` writes, unchanged, and no `document_json` for an id that has no document or that no document can have
  (empty, or above 512 bytes). It checks `min_seq` first: one above the node's newest commit is `ABORTED` with
  `PERSIA_CONFLICT`, also when the collection does not exist. A name no collection has is `NOT_FOUND` for both
  calls, and the collection is looked up at every call. A `Delete` that reaches the service once the server is
  stopping is refused with `UNAVAILABLE` and `PERSIA_CLOSED` and is not applied.
- `persia-server` reads a request message of at most 17 MiB by default (17 825 792 bytes; ROADMAP 13.0.5, SPEC §12.2
  "Message sizes", ADR-0079 items 8 and 11): one limit for every call, above the 16 MiB of the longest JSON text the
  embedded `put_json` takes (SPEC §6.4.1), and a setting, `--max-request-bytes` (ROADMAP 13.0.12, below). A longer
  message is refused from its declared length, before its body is read, with `RESOURCE_EXHAUSTED` and
  `PERSIA_LIMIT`: before its handler runs for a unary call, and in `Put` when the stream reaches that message. A
  schema over its own 4 MiB, in a message under the limit, is refused by the schema's rule (`INVALID_ARGUMENT`), not
  by the message's size. A `Get` response can be larger than the text that was put (about six times at worst, some
  96 MiB for a document whose encoding is 16 MiB), so a client that reads large documents back raises its own
  receive limit (4 MiB by default in tonic); what the server itself sends is bounded by `--max-response-bytes`
  (below). Concurrency and deadlines are ROADMAP 13.0.12.
- `persia-server` serves `Put` (ROADMAP 13.0.5; SPEC §12.2, ADR-0079 item 8): a client stream whose messages are
  each one batch for one collection (a stream may name several), put in order through `put_batch_json`; the server
  reads the next message only once the batch returned. A message with no document is `INVALID_ARGUMENT`; a stream
  with no message succeeds. `PutResponse` means every document of every message was put as the embedded `put_batch`
  puts it (SPEC §8.2.1, §8.4), not committed: the call asks for no commit and waits for none, and a memtable that
  fills commits, so `manifest_seq` may or may not include the documents. The first failure ends the call. A text
  that does not read, or a document the schema refuses, refuses its whole message; a rejection met while the batch
  is put (a limit of the memtable, a collection changed) keeps the documents before it; a failed write or sync
  leaves the message unseen, apart from a prefix a flush inside it published, and undecided until the server
  restarts, and later writes answer `PERSIA_POISONED`. "Too large" has four answers: a message over the request
  limit (17 MiB by default) ends the stream with `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`, and so does a message of
  more than 10 000 documents (ROADMAP 13.0.12, below); a document's text over 16 MiB is `INVALID_ARGUMENT`; and a
  text under 16 MiB whose encoding is over 16 MiB is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`. Every status the
  `Put` handler returns carries a third metadata key, `persia-put-count`: in
  decimal, the number of documents of the messages put before the failing one, 0 included. tonic's own stream errors
  (a message that does not decode, a stream that ends inside a message) carry it too, with their code and message
  unchanged; a status without the key says nothing about what was
  put (a client deadline that passed is tonic's `CANCELLED`, with no count). A stream open when the server stops
  reads no further message and is answered `UNAVAILABLE` with `PERSIA_CLOSED` and its count, after the batch it is
  applying. The end of a stream writes nothing. The server bounds the writes it submits to the database at a time
  (`Commit`, `CreateCollection`, `DropCollection`, `Delete` and each `Put` message; ADR-0064 amended).
  `docs/stability.md` covers the third key name.
- `Collection::search_json_text` and `AsyncCollection::search_json_text` (ROADMAP 13.0.6; ADR-0063 and ADR-0064
  amended): `search_json` that returns the response as its JSON text (SPEC §7.5.2), byte for byte the text
  `SearchResponse::to_json` writes for that search. The async form reads the request, runs the search and writes
  the text in one job on the database's own threads, so an async caller writes no page on its own thread; dropping
  its future cancels the search as it cancels `search_json`.
- `persia-server` serves `Search` (ROADMAP 13.0.6; SPEC §12.2, ADR-0079 item 9): the embedded `search_json` of a
  collection, validated by the embedded API alone. `response_json` is the text `SearchResponse::to_json` writes,
  sent unchanged, so it carries the relaxation information (`relaxation`, and each hit's `level`, `step` and
  `rank_score`). The call checks `min_seq` first: one above the node's newest commit is `ABORTED` with
  `PERSIA_CONFLICT`, also when the collection does not exist or the request is not valid; then a name no
  collection has is `NOT_FOUND`. A request's JSON that is not valid, one over 1 MiB, and a cursor that is stale,
  another collection's, another request's or garbled are `INVALID_ARGUMENT`; `offset + limit` over 10 000 and the
  other limits of a search are `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`; a `timeout_ms` that passed is
  `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED`. A cursor is refused after any write to its collection and after a
  commit that publishes a new snapshot, a merge included (a `Commit` with nothing to flush publishes none): page
  again from the top (the code does not tell a stale cursor from a malformed request; ROADMAP 13.0.30). A client
  that cancels or disconnects stops its search: one still queued never runs, one that started stops at its next
  check. A stopping server still serves `Search`, until its database closes. A page holds up to 10 000 hits with
  their whole documents, and a response over `--max-response-bytes` (128 MiB by default; ROADMAP 13.0.12, below) is
  refused with `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`: a client keeps a page small with `limit` and `projection`,
  and raises its own receive limit (4 MiB by default in tonic) for a response over that.
- `persia-server` serves `PutBlob` and `GetBlob` (ROADMAP 13.0.7; SPEC §12.2, ADR-0079 item 10), so it serves
  every call of `persia.proto` v1: from this server `UNIMPLEMENTED` now means a method the protocol does not have.
  Both calls are unary, the embedded `put_blob` and `get_blob_range` over the whole blob, and one message carries
  at most 16 MiB (16 777 216 bytes) of blob data, or 16 bytes less than `--max-response-bytes` where that is smaller
  (ROADMAP 13.0.12, below). `PutBlob` data over that cap is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and nothing is
  stored; a message over the request limit is refused with the same code, which at the default limits no request the
  cap allows meets. `PutBlob` answers once the blob is durable, with no `Commit`; it is a
  write, so it takes its turn among the writes, a stopping server refuses it and a read-only one answers
  `FAILED_PRECONDITION`, and a blob does not move `manifest_seq`. An empty `mime` is the embedded default; more
  than 32 `user_meta` entries, counted before the server gathers them, and a `user_meta` key given twice are each
  `INVALID_ARGUMENT`, the server's own refusals; a `mime`, a `user_meta` key or a `user_meta` value outside the
  limits of SPEC §9.1 is refused as the embedded API refuses it. The same bytes put twice are one blob, but the
  second put writes the blob's bytes to `<db>.blobs` again: those bytes stay while the server runs, and across its
  restarts when another blob was stored after them, until `persia gc` rewrites the pack. The server never
  collects: a blob no document names stays until `persia gc`, which runs on a database no server holds.
  `persia.proto` gains two fields:
  `optional string expected_blob_id = 4` in `PutBlobRequest` (64 lowercase hex digits; any other text is
  `INVALID_ARGUMENT`, and an id the bytes do not have is `INVALID_ARGUMENT` with nothing stored) and
  `optional string expected_blob_id = 3` in `PutBlobResponse`, the id the server checked, absent when it checked
  none, so a client can tell a server that skipped the field. `GetBlob` checks `min_seq` first (`ABORTED` with
  `PERSIA_CONFLICT`), then the reference: an absent one, a `blob_id` that is not 64 lowercase hex digits, more
  than 32 `user_meta` entries, a repeated `user_meta` key and a broken value rule are `INVALID_ARGUMENT`; a `size`
  over the cap is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, also for a blob the database does not hold and for one
  the embedded API stored over the cap; a blob the database does not hold is `NOT_FOUND`; one it holds with
  another `size` or `chunk_size` is `INVALID_ARGUMENT`. A stopping server still serves `GetBlob`. A client reads a
  blob over 4 MiB only with its own receive limit raised (tonic's default): the longest `GetBlobResponse` is
  16 777 232 bytes, so a limit of 17 MiB reads every blob. Streamed blob calls with ranges are ROADMAP 11.2.5.
- `persia-server` answers two health checks on its gRPC port, as plain HTTP over HTTP/1.1 and HTTP/2 (ROADMAP
  13.0.9, 13.0.19; SPEC §12.2 "Health", ADR-0079 item 13): `GET` or `HEAD` of `/livez` is 200 while the process
  serves its connections, and of `/readyz` 200 while the server serves calls and 503 while the database opens, once
  the stop began, and once the database is poisoned. An answer has no body. The server now
  accepts connections before its database is open, so a check is answered during recovery; a call that arrives
  then is answered `UNAVAILABLE` with `PERSIA_CLOSED`, where it waited, and the "listening on" log line still comes
  once the database serves. A stop during the open stays a stop. Over HTTP/1.1 the server answers the two checks
  and nothing else: any other request is refused with 505 and reaches no call.
- `persia-server` takes three flags for its limits on load (ROADMAP 13.0.12, the half that is about load, with
  13.0.24 and 13.0.36; SPEC §12.2 "Load limits", §14, ADR-0079 item 12), each a plain count in decimal digits.
  `--max-connections` (default 512, from 1 to 65 536): the connections the server holds; at the limit a new
  connection is one of the health checks' reserve, below, or waits to be accepted until one ends, and a connection
  whose peer sent nothing for 10 seconds is closed.
  `--max-concurrent-requests` (default 128, from 1 to 65 536): the calls it serves at a time over all connections,
  and the streams of one connection; a call over it is refused at once, `UNAVAILABLE` with `PERSIA_TRANSIENT`.
  `--request-timeout` (default 300 seconds, from 1 to 86 400): the longest a call waits for its turn among the
  writes or for the next message of its `Put` stream, after which it ends `DEADLINE_EXCEEDED` with
  `PERSIA_CANCELLED` (a `Put` stream with its count); a write or a read that has started is never cut by it. The
  server also ends a connection on which it had to reset more than 1 024 streams for the peer's protocol errors
  (the transport's library ran with no limit), and sets the request header list's limit, 16 384 bytes, explicitly.
- `persia-server` stops in order, and its stop bound is a flag (ROADMAP 13.0.10; SPEC §14, §12.2 "Errors",
  ADR-0079 item 14). `--shutdown-timeout` (default 5 seconds, from 1 to 86 400) is how long a stop waits for its
  connections, counted from the signal. At the signal the server closes its listener and refuses writes; it tells
  its connections to go away once no call has been in flight for 50 ms, so clients read the stop from the
  service's status first (measured over 100 stops under four client loops: 400 of 400 loops ended on
  `PERSIA_CLOSED`, where 131 did and 36 read `INTERNAL`, `UNKNOWN` or `CANCELLED` from their own transport). At the
  bound every call still open is answered `UNAVAILABLE` with `PERSIA_CLOSED` and its request id, in every run: a
  search or a get that is running is cancelled, and a call that queued a write is awaited instead: a `Put` stream
  is answered with the count of what it put, and a unary write that ends after the bound is answered with its
  result: the close waits for the writes in flight before it takes the database, so a unary write that reads
  `PERSIA_CLOSED` was not applied (ROADMAP 13.0.50). A call that arrives after the bound is answered `PERSIA_CLOSED`,
  a read too. The close is still never cut, and after a stop that reached its bound the server serves its
  connections for one second more, in which those answers are written. A stop now lasts at least 50 ms, and
  clients that keep calling hold it to the bound.
- A second SIGINT or SIGTERM (Ctrl-C on Windows) ends the waits of `persia-server`'s stop (ROADMAP 13.0.10; SPEC
  §14): the stop bound passes at once, the writes that are running run to their end, the database is closed with
  its final commit, and the server exits 0 without the second of serving that follows a bound. Until now a second
  signal did nothing. The close is not cut by any signal, and signals after the second change nothing.
- `persia-server` bounds the time the request of a unary call takes to arrive (ROADMAP 13.0.41; SPEC §12.2 "Load
  limits"): a call whose message, or whose end of stream, has not arrived `--request-timeout` after its headers is
  answered `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED` and gives back its place among the
  `--max-concurrent-requests`. A client that sent a call's headers and nothing more held that place for as long as
  its connection lived.
- `persia-server` counts a call among its `--max-concurrent-requests` until its response is sent, and gives a client
  `--request-timeout` to read it (ROADMAP 13.0.47; SPEC §12.2 "Load limits", ADR-0079 item 16): past it the
  connection is ended. A call gave its place back when it was answered, so clients that did not read held as many
  responses as they could open streams: 64 answers of 4 MiB at a limit of 8 calls.
- `/livez` of `persia-server` is 503 once the database is poisoned (ROADMAP 13.0.43, 13.0.46; SPEC §12.2 "Health"),
  as `/readyz` is, from the write, or the background commit, that failed on: both checks ask the database. A
  poisoned writer needs a restart, and an orchestrator that restarts on its liveness check alone, as Kubernetes does,
  now restarts the server. Where the poison comes from a disk that is full or broken, the restarted server is poisoned
  again and the orchestrator restarts it in a loop until the disk is seen to.
- `persia-server` keeps a reserve of 8 connections for its health checks (ROADMAP 13.0.44; SPEC §12.2 "Load
  limits" and "Health"): a server that holds `--max-connections` still accepts, up to 8 connections more, and such
  a connection serves `/livez` and `/readyz` only. A call on one is refused, `UNAVAILABLE` with `PERSIA_TRANSIENT`,
  and the connection is closed 1 second after its accept. A probe waited in the listen queue of a server at its
  limit, and a liveness probe with a short timeout failed on a healthy server. The process now needs file
  descriptors for `--max-connections` plus 8 connections.
- `persia-server` serves TLS (ROADMAP 13.0.11; SPEC §12.3, §14, ADR-0080): with `--tls-cert <PATH>` and
  `--tls-key <PATH>`, the server's certificate chain and its private key as PEM files, the port serves TLS only,
  versions 1.2 and 1.3, by rustls on the ring provider. The flags come together or not at all, and the files are
  read once, before the server binds: a file that cannot be read or is not what its flag asks for ends the start
  with exit status 1 and a line that names the flag and the path, never what the file holds. The server offers `h2`
  and `http/1.1`, so `/livez` and `/readyz` are answered over TLS on the same port, also to a probe that speaks
  HTTP/1.1 only. The handshake counts against `--max-connections` and is inside the 10 seconds a peer has to send
  its first byte of a request; a handshake that fails is logged at `debug` only, and the TLS library's own log
  records are written at no level (at `warn` they hold what a peer sent before it authenticated anything). Each
  file of a flag is at most 1 MiB. Replacing a certificate needs a
  restart (ROADMAP 13.0.51).
- `persia-server` authenticates its calls with API keys (ROADMAP 13.0.11; SPEC §12.3, §14, ADR-0080):
  `--api-keys-file <PATH>` names a file of the keys' SHA-256 digests, one `sha256:<64 lowercase hex digits>` a line
  (`printf %s "$KEY" | sha256sum`), with `#` comments and empty lines, at least one entry and at most 1 024. A key is
  32 to 512 visible ASCII characters drawn at random (`openssl rand -hex 32`). With the file every call carries
  `authorization: Bearer <key>`; a call without it, with a header of another form or with a key the file does not
  hold is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED` and its request id, at its headers: before any
  message of it is read and without a place among `--max-concurrent-requests`. Every call needs a key, `Stats`
  included; `/livez` and `/readyz` need none. Every key may call everything. The file is read once, before the
  server binds; one the server refuses ends the start with exit status 1 and a line that names the flag, the path
  and the line's number, never what the line holds. A key is written to no log, status or span. Replacing the keys needs a restart
  (ROADMAP 13.0.51).
- `persia-server` no longer loses a connection after some 4 178 calls that it refused at their headers, for a key or
  at `--max-concurrent-requests` (ROADMAP 13.0.54; SPEC §12.2 "Load"): the message of a refused call is read and
  dropped after its answer, at most 64 KiB of it and for at most 1 second. The transport charged the connection for
  each such message and never gave the charge back, so the calls open on it read a transport error.
- `persia-server` takes client certificates, mTLS (ROADMAP 13.0.11; SPEC §12.3 "Client certificates", §14,
  ADR-0080 item 6): `--tls-client-ca <PATH>`, with the two TLS flags, names a PEM file of one or more CA
  certificates. The handshake then asks the peer for a certificate and does not require one, so a probe without one
  still reads `/livez` and `/readyz`; a call on a connection whose peer presented none is refused `UNAUTHENTICATED`
  with `PERSIA_UNAUTHENTICATED`, at its headers. A certificate that does not chain to one of those CAs, or is not
  valid at that time, fails the handshake. With a key file too a call needs both. A certificate maps to no identity:
  any certificate of those CAs may call everything, and no revocation list is read. With a client CA the server
  resumes no TLS session. The flag satisfies the listen rule below, and `--allow-unauthenticated` is refused with it.
- `persia-server` slows a connection whose calls keep failing to authenticate (ROADMAP 13.0.52; SPEC §12.3 "What
  authentication bounds"): after 16 such refusals in a row on one connection each further one is sent after 1 second.
  A call with valid credentials is never delayed, and starts the count again.
- Peers with no credentials no longer keep the clients of other addresses out of a `persia-server` that authenticates (ROADMAP 13.0.53;
  SPEC §12.3 "What authentication bounds"): at `--max-connections` a new connection takes the place of one that has
  authenticated nothing, the oldest of the address that holds the most. A connection on which a call was admitted is
  never replaced; a client that connects and makes no call may find its connection closed at the limit. This holds
  against peers of other addresses: behind the same proxy, NAT or load balancer as such peers, a client may lose its
  connection before its first call, and connects again.
- A handshake with `persia-server` costs it less (ROADMAP 13.0.53; SPEC §12.3): it takes X25519 for the key exchange
  from a client that offers it, before P-256 and P-384 (0.39 ms of processor time a handshake with a P-256
  certificate, where it was 1.34 ms), and a client that sends more than 2 certificates beside its own fails its
  handshake.
- A `Dockerfile` for `persia-server`, and a `docker-compose.yml` example of one node (ROADMAP 13.0.14, 11.5.2;
  SPEC §14 "The image"). The image is distroless (`cc`, Debian 12), built in two stages with the pinned Rust, both
  base images pinned by digest. It runs as the user `65532`, keeps the database on the volume `/data` and writes
  nowhere else, so its root filesystem can be read-only, and it declares no `HEALTHCHECK` (`/livez` and `/readyz`
  are the probes). Its default arguments listen beyond loopback and are refused by themselves until a key file, a
  client CA or `--allow-unauthenticated` is added. The compose example mounts a key file as a secret, keeps the
  database on a named volume and publishes the port on the host's loopback only. `just image` builds the image and
  tests it on a container (non-root, read-only, a probe, a call with a key and one without, SIGTERM). No image is
  published yet (ROADMAP 13.0.15).
- `persia`: `ErrorCode::Unauthenticated`, number 16, `PERSIA_UNAUTHENTICATED` (SPEC §12.3, `docs/sdk/c-abi.md`):
  the code of a call the server refuses for its credentials. It is reserved for the server and its clients: no call
  of the embedded API returns it. `ErrorCode::ALL` has 16 codes.
- `persia-server` takes two flags for its message limits (ROADMAP 13.0.12, the half that is about messages; SPEC
  §12.2 "Message sizes", §14, ADR-0079 item 11): `--max-request-bytes`, the longest request message it reads
  (default 17 825 792, 17 MiB), and `--max-response-bytes`, the longest `Get`, `Search` or `GetBlob` response it
  sends (default 134 217 728, 128 MiB). Each takes a plain count of bytes in decimal digits, from 1 024 to
  1 073 741 824 (1 GiB) for `--max-request-bytes` and from 1 024 to 4 294 967 295 for `--max-response-bytes`; a unit
  suffix, a sign, a separator or a value outside the flag's range is a usage error (exit status 2). The request limit
  ends at 1 GiB because the transport reserves the length a request's prefix declares, up to the limit.
  A request message over the limit is refused with `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`, for a unary call and a
  `Put` stream alike, with its `x-request-id` and in `Put` with `persia-put-count`. The status message names the
  limit and the flag, not the length the message declared. Lowering `--max-request-bytes` is how an operator bounds
  the memory one message can take: the transport decodes a whole message before any handler runs, and a decoded
  message can take a multiple of its length: measured by a system test, a message of the default limit that is all
  empty entries took about 221 MiB as a `Put` (13 times the message) and 425 MiB as a `PutBlob` of `user_meta` entries
  (25 times), on Linux in a debug build, until the entries were counted before the decoding (ROADMAP 13.0.34, below). Raising it raises that
  memory. The limits on load (concurrent requests, connections, deadlines) are still ROADMAP 13.0.12.
- `persia-server` bounds the responses that carry stored data back (ROADMAP 13.0.12; SPEC §12.2 "Message sizes",
  ADR-0079 item 11). A `Get` or `Search` response longer than `--max-response-bytes` is refused with
  `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`; the status message names the limit and the flag, and for
  `Search` the client's levers, `limit` and `projection`. The limit also bounds what a refused call builds (ROADMAP
  13.0.35): the text stops at it, and a search stops reading its page's documents once they pass it. `GetBlob` is bounded before it reads, by the blob cap, the
  smaller of 16 MiB and `--max-response-bytes` less 16 bytes: `PutBlob` refuses data over it and `GetBlob` a
  reference whose `size` is over it, so every blob `PutBlob` took fits a `GetBlob` answer. No other response is
  checked, so no write is refused for its answer after it was applied.
- `persia-server` counts the entries of a request message before it decodes it (ROADMAP 13.0.34; SPEC §12.2 "Message
  sizes"): a `Put` message of more than 10 000 documents, and a `PutBlob` or a `GetBlob` of more than 32 `user_meta`
  entries, is refused in the memory of its own bytes, where a 17 MiB message of empty entries took 220 to 425 MiB. The
  refusals are as before, but the `user_meta` count now comes before a blob call's other checks.
- `persia-server` refuses a `Put` message of more than 10 000 documents (ROADMAP 13.0.12; SPEC §12.2, ADR-0079
  item 11): `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, before the message waits its turn among the writes, and the
  status carries the stream's `persia-put-count`. A client sends more documents in further messages of the stream.

### Changed

- A database whose file is moved, removed, replaced, cut or grown while it is open is not written any more (ROADMAP
  13.0.26; SPEC §4.5.3). An `Fsync` write, a commit, a schema change and a compaction fail with `ErrorCode::Conflict` (the path
  names no file, or another one) or `ErrorCode::Corrupt` (the file does not end where its frames do), and so does
  `Db::close`; `persia-server` answers `ABORTED` with `PERSIA_CONFLICT`, or `DATA_LOSS` with `PERSIA_CORRUPT`, and exits with
  status 1. Until now such writes were acknowledged into a file that no path named, and were gone with it. Nothing is
  poisoned: reads go on, `/livez` and `/readyz` stay 200, and writing goes on once the file is back. `Buffered` and
  `Async` writes are checked at the next commit. `put_blob` checks the blob pack the same way, and the database's file
  before the first blob creates the pack; a pack that someone put at its path before is a `Conflict` and is left alone
  (it was `Io`, and poisoned the pack). This also refuses writes
  after the directory of an open database was renamed, or the process changed its root: the path of the open names
  nothing then.
- A compaction of a container that its path no longer names fails as `container::Error::Moved` (was
  `Error::InvalidInput`); `persia_engine`'s `Database::compact`, which `persia compact` uses, fails before it writes
  its copy (ROADMAP 13.0.26). A compaction whose
  rename reports an error, though the path does not name the old file any more, stops the writer until the database is
  opened again (SPEC §4.6): it went on writing the old file, which nothing named. `persia-storage` and `persia-blob`
  have new error variants:
  `container::Error::Moved` and `LengthChanged`, `persia_blob::Error::PackMoved`; and `Container::check_unchanged`.
- A blob pack or a database file that was cut from outside reads as `Corrupt` everywhere (ROADMAP 13.0.33; SPEC §9.3):
  `get_blob` of a blob whose bytes are gone was `ErrorCode::Io`, and is `ErrorCode::Corrupt`; `GetBlob` of
  `persia-server` answered `INTERNAL` with `PERSIA_IO`, and answers `DATA_LOSS` with `PERSIA_CORRUPT`, as `Get` and
  `Search` do.
- `put_blob`, and `PutBlob` of `persia-server`, write nothing to a pack that was cut or grown from outside and fail as
  `Corrupt` (ROADMAP 13.0.33; SPEC §9.3). They answered OK, and the next open refused the whole pack.
- `persia-server` is neither ready nor alive once its blob pack stopped being written (ROADMAP 13.0.33; SPEC §12.2
  "Health"): a refused write of the pack fails every later `PutBlob` until a restart, while the other calls are
  served. SPEC §9.3 now states when the pack stops being written, and what goes on.
- `persia-server` refuses a request over HTTP/2 that is no health check and has not gRPC's content type (ROADMAP
  13.0.11; SPEC §12.2 "Health", ADR-0080 item 8): HTTP status 415, with no gRPC status and no request id. The
  content type is `application/grpc`, in any case, alone or followed by `+` or `;`. Until now the transport's
  library ran such a request as a call, and under TLS a web page can post one across origins with a content type
  that needs no preflight. Every gRPC client sends the content type, so no client changes.
- `persia-server` does not start on an address that is not loopback with no authentication (ROADMAP 13.0.11; SPEC
  §12.3 "The listen rule", ADR-0080 item 7): a `--listen` other than `127.0.0.0/8` and `::1` needs
  `--api-keys-file` or `--tls-client-ca`, or the new `--allow-unauthenticated`, which says by name that whoever
  reaches the address may call everything. Without one of them the start is a usage error (exit status 2) that names
  the address and the flags; TLS alone does not satisfy the rule, and `--allow-unauthenticated` with either of the
  other two is a usage error. Until now such a start served
  every peer. The server warns at its start when keys travel without TLS beyond loopback, and when
  `--allow-unauthenticated` is used there. A start on loopback, the default, is as before.
- `persia-server` accepts HTTP/1.1 beside HTTP/2, for its health checks (ROADMAP 13.0.9; SPEC §12.2 "Health"). The
  transport now reads a connection's first bytes before it writes: a peer that connected and never spoke is sent
  nothing, where it was sent the HTTP/2 settings, and is dropped when the stop begins, where it held the stop to
  its 5-second bound.
- `Db::open`, `OpenOptions::open` and `backup` refuse a malformed `s3://`, `gs://` or `az://` URL with
  `InvalidArgument`, saying which rule it breaks (an uppercase or too-short bucket, a missing Azure container, a query,
  a `..` in the prefix), instead of `Unsupported` (ROADMAP 12.1.2). A well-formed one is still `Unsupported`: those
  backends are not in this build yet. The message never repeats user information written before the bucket
  (`s3://key:secret@bucket`).
- A refused cloud URL (`persia_storage::InvalidUrl`, and the `InvalidArgument` of `Db::open` it becomes) is quoted
  with everything from its first `?` or `#` replaced by `<redacted>`, as its user information already was (now
  everything before the last `@`, since a password can hold a `/`, `?` or `#`), also when the text has no `://`
  (ROADMAP 12.1.3; SPEC §10.2): a query can be a credential, such as an Azure SAS token.
- The Homebrew formula of `persia-server`, written by `scripts/tap.sh`, is described as "Server of Persia DB over
  gRPC, an embedded single-file search database" from the next Release on (ROADMAP 13.0.4, 13.0.17): the formula of
  `v0.1.0-alpha` called its binary a placeholder, which that release's is. The server the query nodes run is ROADMAP
  13.0, renumbered from M11.
- **Breaking** (`persia-storage`): `Capabilities` has a field more, `compare_and_swap`, and `Op` two variants,
  `GetVersioned` and `PutIfVersion` (ROADMAP 13.1.1).
- **Breaking** (`persia-storage`, `persia-blob`): a storage error says who refused and why (ROADMAP 12.1.7,
  SPEC §10.1).
  New `Error::Denied { op, target, source }` of the new `ErrorKind::Denied`: an object store refused the credentials (a
  401 or a 403), which was `Error::Io`; a local file's permission error stays `Io`. `Error::Unsupported` has a `reason`,
  and `Storage::unsupported_reason(op)`, a provided method, gives it without a request: a wrapper of a `Storage` should
  forward it. `ErrorKind` is `#[non_exhaustive]`, with `ErrorKind::ALL` for a test over a mapping, so a `match` on it
  needs a wildcard arm. `persia_blob::Error::ConditionalPutUnsupported` has the `reason` too, so a blob store on an
  endpoint without conditional creates names the provider and `CloudOptions::conditional_put`. `persia` has a code for
  the refusal, `ErrorCode::Denied` (`17 PERSIA_DENIED`); no database opens on an object store yet.
- **Breaking** (`persia`): `RelaxOptions`, `FacetCounts` and `FacetValue` are `#[non_exhaustive]` (ROADMAP 10.5.35,
  ADR-0063 amendment of 2026-12-15), so a relaxation setting (SPEC §6.2.3) or a facet result can be added without
  another break once 1.0 is out. Their fields stay public to read and to assign, but a struct literal no longer
  builds them outside `persia-engine`: `RelaxOptions { enabled: Some(false), ..RelaxOptions::default() }` is now
  `RelaxOptions::default().enabled(false)` (or `RelaxOptions::disabled()`). `RelaxOptions` has one setter per
  setting, each taking the plain value and setting it to `Some`: `enabled`, `min_results`, `levels`, `fallback`,
  `fill`, `filters` and `budget_ms` (none checks its value; `validate` checks the ranges and the levels). `FacetValue::new(value, count)` and
  `FacetCounts::new(field, values)` build the values a caller expects of a search. A pattern that names their fields
  needs `..`. `BuiltinAnalyzer` stays buildable by its fields.
- **Breaking** (`persia`): `de`, `en`, `es`, `fr`, `it`, `pt` and `standard` have version 2 (SPEC §6.3.3, ADR-0025
  decision 5, ROADMAP 10.5.19): the chain of version 1 on the Unicode 18.0.0 tables (see the entries below on the
  MSRV and Unicode 18.0.0). `keyword` and `whitespace` stay at version 1. A name without a version
  (`"analyzer": "en"`, `AnalyzerRef::builtin("en")`, the default analyzer of a text field) is version 2 in a new
  definition: a new collection, or a field added to an existing one, whose stored schema then says `en@2`. A field
  that already exists stays at its version: the database opens with no message (`persia stats` marks such a field,
  see Added), and a field at version 1 is indexed and searched on the 18.0.0 tables, so text with characters first
  assigned in Unicode 18.0 can analyze differently than when `0.1.0-alpha` indexed it; exact agreement needs the
  documents indexed again into a new collection (SPEC §6.2.4). Version 1 stays listed and can be named (`"en@1"`),
  and `persia import --schema` still accepts the file a collection was created from: it reads an analyzer named
  without a version as the field's stored version (ROADMAP 10.5.50). `0.1.0-alpha` has only version 1: it refuses,
  as unsupported, a database with a text field at version 2 of one of the seven, also a database it wrote itself
  once this release has added such a field or collection to it (the message names the field and the analyzer).
- Docs: the project's status label is "Alpha", not "Pre-alpha", now that its first release, `v0.1.0-alpha`, is out
  (ROADMAP 10.5.27): the README's progress line, `docs/guide.md`, `docs/sdk/` and the website (its status notice, its
  pages' status lines, `llms.txt`). The on-disk format is still unstable until 1.0, and the release's notice still
  says what that means.
- Docs (SPEC §15, ROADMAP 10.5.28): a format version is frozen once a release writes it, a release before 1.0
  included, so `v0.1.0-alpha` froze format 1.0. A later change to the layout sets an `incompat_flags` or
  `rocompat_flags` bit, or bumps `format_major` or the changed encoding's version, so an older release never
  misreads a newer file: it refuses it, or for a `rocompat_flags` bit reads it without rewriting it. Before 1.0 a later
  release may still stop reading an older file, and then refuses it. `cargo xtask fixtures` writes only the missing
  golden files of a released format version and rewrites none. Nothing in the format changed.
- Docs (ROADMAP 10.5.41): the samples of four website guides (filtered, fuzzy, typo-tolerant, and synonym and
  prefix search) and the examples `quickstart` and `relaxation_demo` that assert what a relaxation step other than
  the L5 fallback returns (a level, `applied`, `corrected`, a hit) set their collection's relaxation budget to the
  largest allowed, `budget_ms` 60000, and say why. The default 50 ms budget, read on the database's monotonic clock
  from the end of L0, could skip those steps on a slow or busy machine (only the L5 fallback runs past it, and only
  for a page that would be empty). An application keeps the default, 50 ms, which did not change.
- Docs (ROADMAP 10.5.42): the `## Deadlines` sample of the website's faceted-search guide searches under a timeout
  of 5 seconds, not 200 ms (`SearchRequest::timeout(Duration::from_secs(5))` and `"timeout_ms": 5000`), and says
  why. A timeout is a hard limit read on the database's monotonic clock (the system's, which the relaxation budget
  reads too): when a slow or busy machine stalls a search past the timeout, the search fails with
  `ErrorCode::Cancelled` and returns no page. An application sets the timeout its caller can wait for; the engine
  did not change.
- Docs (ROADMAP 10.5.44): the quickstart in the README, on the website's landing page and in the getting-started
  guide says when its printed line holds. Its typo search prints
  `Fuzzy [Correction { original: "helo", corrected: "hello" }]` when the fuzzy step ran within the relaxation
  budget (50 ms by default), and `Fallback []` when a slow or busy machine stalls past the budget first: the L5
  fallback then fills the page. The guide's response JSON for the same query says the same, with what the object
  reads past the budget. The sample's code, its budget and the engine did not change.
- The MSRV is Rust 1.100.0 (was 1.99.0), and the pinned toolchain is 1.100.1 (ROADMAP 10.5.19; ADR-0075, amended
  2026-12-20; `docs/stability.md`). Rust 1.100.0 is the first whose standard library carries Unicode 18.0.0, which
  the analyzers now follow (next entry); an older Rust stops at Cargo's `rust-version` error. After a pre-release,
  its normal version or a later pre-release of it may raise the MSRV, move the exact pin and the bound, and add
  analyzer versions.
- Text analysis is defined by Unicode 18.0.0 (was 17.0.0; SPEC §6.3.1, `persia_analysis::UNICODE_VERSION`): the
  word boundaries of UAX #29, NFKC, and the case mappings and `char` properties of the standard library. In the
  contexts the fingerprint test probes, the output of `standard` and the six language analyzers differs on 12,860
  code points, all first assigned in Unicode 18.0, and none assigned earlier differs there; `keyword` and
  `whitespace` do not change.
- `unicode-segmentation` is required as `~1.14.0` (was `~1.13.3`) and `unicode-normalization` as `=0.1.26` (was
  `=0.1.25`), their releases on Unicode 18.0.0. A build that needs a `unicode-segmentation` below 1.14 or from
  1.15 on, or another `0.1.x` of `unicode-normalization`, cannot resolve with this `persia` (`docs/stability.md`).
- A build with Rust 1.100.0 or 1.100.1 no longer warns that its standard library's Unicode tables differ: they are
  at 18.0.0, the analyzers' version, so `persia_analysis::unicode_tables_warning()` is `None`, the engine logs no
  warning at the first create or open, and the `persia` command prints none. The report stays for a Rust whose standard library moves to
  another Unicode version. For contributors: no toolchain shows the warning any more, so `just repo-checks` and CI
  run its three tests a second time in a probe build on the pinned toolchain (`--cfg persia_unicode_report_probe`,
  in `target/unicode-report-probe`), where the report reads the standard library as at 99.0.0.
- For contributors: CI's `deny` job reads the lock files of all three workspaces with `--locked` (ROADMAP 10.5.53),
  each step running even when an earlier one failed, and so does the `lint` job's clippy on `fuzz/`. A root
  requirement moved without re-locking `fuzz/Cargo.lock` or `benches/compare/Cargo.lock` now fails those jobs with
  `cannot update the lock file <path>`, where before cargo re-resolved the file in the runner and the committed one
  stayed stale. The daily `audit` workflow passes `--locked` too (ROADMAP 10.5.57), and `fuzz.yml` checks
  `fuzz/Cargo.lock` with `cargo metadata --locked` before any fuzz job starts, since `cargo fuzz` has no `--locked`:
  a stale file that reached `main` fails them, named, instead of being audited and fuzzed at versions never
  committed. `just lint` and `just deny` pass `--locked` as well, and `just deny` now also checks `benches/compare/`
  as CI does.
- `persia-engine`: `DatabaseError::Manifest` no longer returns the `ManifestError` from `source()`; its message still
  ends with that error's, and matching the variant reaches it (ROADMAP 10.5.52). A program that joins the chain of
  causes, as `anyhow`'s `{:#}` does, printed the manifest error twice.
- `persia-engine` and `persia-storage`: 24 error variants that wrote their cause into their `Display` text and also
  returned it from `source()` now leave it to `source()`, as the Rust API guideline says (ROADMAP 10.5.58). A program
  that joins the chain of causes, as `anyhow`'s `{:#}` does, printed each of these causes twice. The text keeps the
  rest of its context (for example the offset, operation, object key or target, collection, segment id, document
  index or id, section kind and field), and every `source()` and field is the same. The variants:
  `DatabaseError::{Container, OpenSegment, ReadSegment, Sidecar, BatchRejected, Evolution, MergeThread, ThenFailed}`,
  `wal::ReplayError::Container`, `wal::WalWriteError::Log`, `memtable::Logged::Log`, `manifest::ApplyError::Evolution`,
  `segment::ReadError::{Block, Document}`, `merge::MergeError::{Read, Verify}`,
  `search::request::QueryRequestError::Cursor`, `search::request::ResponseJsonError::Document`,
  `persia_storage::Error::{Corrupt, Io, Transient}` and `persia_storage::container::Error::{Io, CorruptTail,
  CompactedNotDurable}`. For example `DatabaseError::Container` reads `container`, and `container::Error::Io` reads
  `I/O error in container <op>`. Two texts that had their cause mid-sentence are reworded, so the cause a printer
  puts after them follows the whole sentence: `CorruptTail` reads `frames after the last commit are corrupt at
  offset <offset> (open read-only to read the committed state, or repair it with Repair::Quarantine)`, and
  `CompactedNotDurable` reads `compacted the container; reopen it, since syncing its directory failed`.
  `DatabaseError::ThenFailed`, and the I/O error `persia-storage` returns when a step
  after a failure fails too, read `<step> then failed (<the later failure and its causes>), after the first error`:
  the first failure is the source, and the later one, which is no source, keeps its causes in the text. A program
  that shows one of these errors with `{}` alone now shows no cause: join the chain, or show the `persia::Error`'s
  message.
- `persia`: an `Error`'s message holds the whole chain below it: what was being done, then the text of the error
  underneath and of each of its causes, joined by `: ` (ROADMAP 10.5.58; `Error`'s documentation says so). It held
  the text of the error underneath only, which had its cause in it while the lower layers wrote it there. Since both
  changed together, most messages read as before, without a repeated cause: opening a file that is not a container
  still fails with `opening <path>: container: corrupt data at offset 0: bad magic: not a Persia container`. Where a
  lower layer's text changed (above), the cause now comes after it: a corrupt tail ends with `…repair it with
  Repair::Quarantine): <the format error>`, and a double failure reads `<step> then failed (<the later failure>),
  after the first error: <the first failure>`. Show the message: a printer that joins the chain of sources after
  it, such as `anyhow`'s `{:#}`, repeats the causes it holds, as it did before.
- `scripts/dist.sh` allows `ws2_32.dll` (Windows Sockets) in a Windows release binary, for the server's TCP listener
  (ROADMAP 13.0.4).
- `scripts/dist.sh` allows `bcrypt.dll` and `advapi32.dll` in a Windows release binary: the system's random source,
  which the server's TLS library reads through ring (ROADMAP 13.0.11). They are the two the release dry run of the
  server's pull request named.

### Fixed

- A blob put again no longer grows the blob pack (ROADMAP 13.0.31; SPEC §9.2, ADR-0034 amended): `put_blob`, and so the
  server's `PutBlob`, wrote the bytes to `<db>.persia.blobs` before it found the blob stored, so a client that repeated
  a put of 16 MiB grew the file by 16 MiB a call until the database was opened again, or for good when another blob
  followed. The writer now looks the id up once the bytes are hashed, and writes nothing for a blob it holds. A blob
  of more than 28 MiB still writes the windows of 8 chunks that filled before its end was read (ROADMAP 10.1.92).
- `persia-server` no longer takes a whole processor core while it is out of file descriptors (ROADMAP 13.0.24): it
  accepts on a listener of its own, which waits 100 ms after an accept the operating system refused, where the
  transport's loop retried at once.
- `persia-server` puts a `Put` stream of many small messages, each in an HTTP/2 frame of its own, sent faster than
  they are written (ROADMAP 13.0.37; SPEC §12.2 "Load", ADR-0079 item 8 amended): the transport ended such a
  connection after some 2 300 frames, with no status of the service and no count. The server now sets the
  stream's flow-control window to 64 KiB and the connection's to 2 MiB (they were 1 MiB each), so one stream of frames of 16 bytes or more
  is held by flow control. Shorter frames, or several such streams on one connection, can still end it; a client
  puts several documents in one message.
- `persia_storage::retry::RetryPolicy::run_put_if_absent` no longer reports a read-back that finds no object as
  `NotFound` (SPEC §10.1): after an `AlreadyExists` whose object is gone (deleted, or a conflict with a write in
  flight), it repeats the create within the policy's attempts, and past them the error is `Transient`, never
  `NotFound`, which read as "absent".
- Release: `scripts/dist.sh publish` no longer takes gh's `release not found` as "no Release and no draft of the
  tag" (ROADMAP 10.5.26). gh says that also when its own question about drafts failed, so a draft left by a failed run
  could get a second one. The job now also asks GitHub for the list of releases, drafts included, and stops when it
  holds the tag or when the list cannot be had.
- `persia` on Windows: when several opens of one missing path race, the ones that lose fail at once with
  `PERSIA_CONFLICT`, as SPEC §8.1 says, and no longer now and then with `PERSIA_TRANSIENT` while the winner is
  still writing the new file (ROADMAP 10.2.9). `persia-storage`'s `Container::create` and `create_in` report
  `Error::Locked`, not `Error::AlreadyExists`, when another handle holds the writer lock beside the path
  (`<name>.persia.lock`) and nothing is at the path yet, or only a file that waits to be deleted. Unix is unchanged.
- `persia` CLI: a failed command prints each cause once (ROADMAP 10.5.52). On a database with an analyzer version
  the build lacks, `persia stats`, `verify`, `dump documents`, `compact` and `gc` printed the sentence twice
  (`…which this build lacks: collection schema at offset 40: …which this build lacks`), and `search` and `import`
  three times, with `opening <path>` twice; each now prints it once. The engine's `DatabaseError::Manifest` no longer
  returns its cause from `source()` (see Changed). A `persia::Error` returns the lower layer's error from `source()`
  (ADR-0063 item 6) and its message holds every cause below it (ROADMAP 10.5.58, see Changed), so the CLI prints the
  chain of causes down to the first `persia::Error` and stops there: a reason only its source holds, such as the I/O
  error under `blob pack open failed`, is in that message. It adds no `opening <path>` where that message starts with
  it. Exit statuses are unchanged.
- `persia` CLI: on a file that is not a Persia container, `persia stats`, `dump documents`, `compact` and `gc` printed
  `bad magic: not a Persia container` twice (`container: corrupt data at offset 0: bad magic: not a Persia container:
  corrupt data at offset 0: bad magic: not a Persia container`), as the `0.1.0-alpha` binary does, which also printed
  it three times for `search` and `import`; each now prints it once (ROADMAP 10.5.58). Exit statuses are unchanged
  (4).
- `persia inspect container`: the row of a manifest whose schema names an analyzer version the build lacks gives the
  manifest's `seq` (with `, the slot's` when the superblock names it) and the refusal, which names the field and the
  analyzer, as in `seq 5, the slot's: collection schema at offset 40: field "body" uses analyzer "es@9", which this
  build lacks` (ROADMAP 10.5.59). Such a manifest is valid (SPEC §6.2.2), and the row called it `unreadable`. A
  corrupt manifest, or one of an encoding version the build does not read, is still `unreadable`.
- `persia`: a failure of the storage under an open database is no longer `NotFound` or `InvalidArgument` (ROADMAP
  13.0.22; ADR-0063 amended). A storage object that is not there was `NotFound` (`object <key> not found`), and a
  key, a range or a container argument that a storage layer refused was `InvalidArgument`: each is `Io` now, the
  code of a failure that is not the caller's. On a local file no call of `Db` is known to reach them short of a
  bug or an exhausted counter, except a path with no file name that names nothing that exists (`missing/..`),
  given to a `Db::open` that would create the file or to `Db::backup`: that is still `InvalidArgument`, now
  refused by `persia` itself, and the open no longer leaves the path's missing directories behind.
  `Collection::get_json` and `get_struct` report a stored document that does not fit its collection's schema as
  `Io` too, as `SearchResponse::to_json` does, where they answered `InvalidArgument` or `Limit`. No signature
  changes. For `persia-server` it means no storage `NotFound` or `InvalidInput` reaches a caller's code (SPEC
  §12.2 "Errors").
- `persia`, `persia-server`: a filter nested too deep is `Limit` at every depth (ROADMAP 13.0.32; SPEC §7.1.2,
  §7.1.4). Past the 32 levels of `max_depth` it was `Limit` ("nested deeper than 32 levels") only while the JSON
  parser could still read the text: from 126 nested `not`s in a request (127 in a filter given to `filter_json` or
  `soft_filter_json`), and from 63 and 64 levels of `and` or `or`, the same fault answered `InvalidArgument`
  ("recursion limit exceeded"), `INVALID_ARGUMENT` over gRPC, so a client that branches on the code was told at one
  depth that a limit was passed and at the next that its request was malformed. The request and filter readers now
  count the nesting themselves, at most 126 arrays and objects from the text's root: past that, the nesting of
  filters answers as every filter past `max_depth` does (`RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` from `Search`),
  also when the text is malformed further on, such as 100 000 nested filters never closed, which was
  `InvalidArgument`. Any other nesting past the bound (a deep `q`, `sort` or `relax`, a deep value inside a `term`)
  stays `InvalidArgument`, as at every depth, with a message that states the bound. A filter within the limits
  reads as before, and `put_json` is unchanged.

## [0.1.0-alpha] - 2026-12-14

**An alpha, with an unstable on-disk format.** `v0.1.0-alpha` is the first release of Persia DB, and a pre-release.
It writes format 1.0 (see **Format**), and no release before 1.0 promises to read a file another release wrote: a
later `0.x` release may refuse a file this one wrote, so a database may have to be built again from the data it was
indexed from (SPEC §15; `docs/stability.md`, "The on-disk format"). The Rust API follows Cargo's rule for `0.x`
versions: `0.1` to `0.2` may break anything, and as a pre-release `0.1.0-alpha` may not keep what `0.1.0` will
promise (`docs/stability.md`, "Before 1.0").

**What the release is.** The crates `persia` (the embedded API), `persia-engine`, `persia-blob`, `persia-storage`,
`persia-format`, `persia-analysis` and `persia-cli` (the `persia` command) at `0.1.0-alpha`, published to crates.io
by hand after this Release is made (`docs/releasing.md`, step 8); each requires the others at exactly that version,
and Cargo selects a pre-release only when a requirement names one: `persia = "=0.1.0-alpha"`. And prebuilt archives
of `persia` and `persia-server` for Linux (x86_64 and aarch64, glibc 2.28 or newer), macOS (x86_64 and arm64, not
signed with a Developer ID and not notarized) and Windows (x86_64), with `SHA256SUMS` and a keyless Sigstore
signature of it and of each archive; `docs/releasing.md` has the commands that verify a download and the macOS
install paths.

**`persia-server` is a placeholder.** There is no server yet (ROADMAP M11): the binary in its archives answers
`--version` and nothing else (`persia-server: not implemented (M11)`, exit status 1). The archives are in the
release because the release workflow builds both binaries; the crates `persia-server` and `persia-proto` are not
published to crates.io.

**Unicode tables.** Text analysis is defined by Unicode 17.0.0 (`persia_analysis::UNICODE_VERSION`, SPEC §6.3.1),
the version std carries in Rust 1.99.0, which is the MSRV and the toolchain the prebuilt binaries are built with.
Rust 1.100.0 and later carry Unicode 18.0.0 in std: a build on such a Rust compiles and reports it, with one
`tracing` warning per process the first time a database is created or opened, the same sentence on standard error
from the `persia` command, and `persia_analysis::UNICODE_TABLES`. As measured, no built-in analyzer's fingerprint
moves on 18.0.0, but text can analyze differently wherever the two versions differ, so index and query with the
same build (`docs/stability.md`, "Supported Rust versions"). A program that installs no `tracing` subscriber and
does not read `UNICODE_TABLES` sees no report.

**On the GitHub Release this list is cut**, inside **Added**: a Release's notes hold 125 000 characters, and the
whole list is about 212 000. The rest of **Added**, and **Changed**, **Fixed** and **Format**, are in `CHANGELOG.md`
at the tag; the last line of the Release's notes links it.

### Added
- Who may make a release is decided, and the repository can read it (ROADMAP 10.5.23, ADR-0077 amended). Two
  settings of the repository, the maintainer's to apply before a release tag: tag rulesets for
  `v*` (only the maintainer creates a release tag, and nobody moves or deletes one) and GitHub's immutable releases
  (the files and the tag of a published Release cannot be changed). `docs/releasing.md` ("Who may make a release")
  has the decision, the commands, and what the settings do not hold. For the maintainer,
  `cargo xtask release-settings [--check]` (`just release-settings`) prints both settings as GitHub's API answers
  them to a token with admin access to the repository, and changes nothing.
- Installing the macOS binaries is documented and checked in every run of the release workflow (ROADMAP 10.5.17,
  ADR-0076 amended; the leaf stays open until a published Release's downloads are checked). The macOS binaries are not
  signed with a Developer ID and not notarized. Downloaded with `curl` they start as they are; a download a browser
  marked needs `xattr -d com.apple.quarantine <archive>` before it is unpacked (`tar` and the Finder both pass the mark
  on). `docs/releasing.md` ("macOS: Gatekeeper and the quarantine mark") has the commands, and what no run on a hosted
  runner can show. For contributors, `scripts/dist.sh macos-install`.
  A manual workflow, `macos-install`, runs the same paths against a published Release's download address on a Mac
  of each architecture (`gh workflow run macos-install.yml -f tag=vX.Y.Z`); it reads only and signs nothing.
- The Windows binaries are started on a Windows without the Visual C++ runtime in every run of the release workflow
  (ROADMAP 10.5.22, ADR-0076 amended). The runner that builds them has the runtime, so the build job also runs both
  binaries, unpacked from their archives, in Microsoft's Nano Server image (pinned by digest), where no
  `vcruntime140.dll` is; a program built with the default, dynamic runtime must fail there, which shows the
  container would not start a binary that needs it. `docs/releasing.md` ("Windows: the C runtime"). For
  contributors, `scripts/dist.sh bare-windows` and `bare-report`.
- For contributors: the shell scripts and the workflows are linted (ROADMAP 10.5.24, ADR-0003 amended).
  `scripts/lint.sh`, which CI's lint job and `just check` run, checks `scripts/*.sh` with shellcheck and
  `.github/workflows/` with actionlint, expressions, job conditions and the `run:` blocks it reads as bash
  included, and fails on a finding of any severity. Both tools are downloads the script pins by version and SHA-256 (shellcheck 0.12.0,
  actionlint 1.7.12) and keeps under `target/tools/`, so `just check` needs `curl` and, the first time, the network.
- A release's files are checksummed and signed, and the release workflow can publish them (ROADMAP 10.5.4, ADR-0077;
  the publishing step runs for the first time on this release's tag). A release is the ten archives,
  `SHA256SUMS`, and a keyless Sigstore signature `<file>.sigstore.json` of the checksum file and of each archive,
  made by cosign in the workflow with the identity GitHub gives the run: there is no signing key and no secret.
  `docs/releasing.md` ("Verifying a download") has the commands: `sha256sum --check` (or `shasum`, `Get-FileHash`),
  and `cosign verify-blob` with the identity `.../.github/workflows/release.yml@refs/tags/vX.Y.Z`. On a version tag
  the workflow creates the GitHub Release as a draft, downloads its files again, checks them, and only then publishes
  it, with the version's section of `CHANGELOG.md` as its notes. Every run checks that each archive matches
  `SHA256SUMS` and that a copy with one byte changed does not; a run that signs (a pushed tag, a manual run on a
  branch, a pull request of this repository that changes the workflow or `scripts/dist.sh`) also checks every
  signature with the documented command and that a changed archive fails it. For contributors, `scripts/dist.sh` has the commands `assets`, `checksums`,
  `verify-checksums`, `signing`, `identity`, `cosign-install`, `sign`, `verify-release`, `notes` and `publish`, and
  `cargo test -p xtask` holds the workflow's permissions (`id-token: write` in `sign` only, `contents: write` in
  `release` only, on a tag only) and the page's commands to the script.
- The Windows archives need no Visual C++ Redistributable (ROADMAP 10.5.16): `persia.exe` and `persia-server.exe` link
  the C runtime statically (`+crt-static`, set by `scripts/dist.sh` for the release build only) and import only parts
  of Windows (`kernel32.dll`, `ntdll.dll`, `bcryptprimitives.dll`, `api-ms-win-core-synch-l1-2-0.dll`). The release
  workflow lists the DLLs each `.exe` imports, on the Windows runner and again on the packaged archive, and fails on
  any other. A build from source (`cargo install persia-cli --version 0.1.0-alpha`) keeps Rust's default, the
  dynamic runtime.
  `docs/releasing.md` ("Windows: the C runtime"). For contributors, `just dist` (`scripts/dist.sh package`) now
  refuses to run while `RUSTFLAGS` or another of cargo's rustc-flag variables is set, `scripts/dist.sh imports` checks
  the headers `objdump -p` prints, and `cargo test -p xtask` holds the list to the page.
- The Linux archives declare a glibc floor: **glibc 2.28 or newer** (ROADMAP 10.5.15). The release workflow builds the
  two Linux targets in a container of that glibc (pypa's `manylinux_2_28` image, pinned by digest, with a
  checksummed rustup), so a binary cannot be linked against a newer one, and `scripts/dist.sh` fails a build whose
  binary asks for a newer glibc, where it is built and again on the packaged archive. They were built on Ubuntu 24.04
  before and needed 2.34. `docs/releasing.md` ("Linux: the glibc floor") says what the floor covers and how to move
  it. There is no static musl archive (ROADMAP 10.5.21). For contributors, `scripts/dist.sh glibc` checks a symbol
  table (`objdump -T`) against the floor, and `cargo test -p xtask` holds the floor, the images and the page to each
  other.
- Prebuilt binaries are built by a workflow (ROADMAP 10.5.3). A `release` workflow
  (`.github/workflows/release.yml`) builds `persia` (the `persia-cli` crate) and `persia-server` with the pinned
  toolchain (the script refuses any other) on a GitHub-hosted runner of each target (`x86_64-unknown-linux-gnu`,
  `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`) and archives
  each with `LICENSE` and `NOTICE`: ten archives named `<binary>-vX.Y.Z-<target>.tar.gz` (`.zip` for Windows). A
  version tag runs it and must be `v` + the workspace's version; a pull request that changes the workflow,
  `scripts/dist.sh`, `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml`, or a manual run, is a dry run of the
  workspace's version. Each binary is unpacked from its archive and run on its runner, and must print the version.
  That workflow published nothing: the archives were artifacts of the run (the GitHub Release is ROADMAP 10.5.4). For
  contributors, `just dist` makes this machine's two archives with the same script, and `cargo test -p xtask` holds
  the workflow to the script's targets and to its permissions, and every workflow's actions to commit SHAs.
- `persia-server --version` (or `-V`) prints `persia-server X.Y.Z` and exits 0 (ROADMAP 10.5.3). The server is still a
  placeholder until M11: every other invocation prints `persia-server: not implemented (M11)` and exits 1.
- `docs/stability.md`, what a version number promises (ROADMAP 10.5.8; SPEC §15): the release version, shared by every
  crate, follows Semantic Versioning for the Rust API of `persia` (the surface `crates/persia/public-api.txt` records)
  and the server's HTTP API, and the on-disk format keeps a version of its own (SPEC §15). For each, what a major, a
  minor and a patch release may change, what is not covered, and what holds before 1.0. README and `CONTRIBUTING.md`
  link it. For contributors, `cargo test -p xtask` checks the page's three sections, its link to SPEC §15 and the two
  links.
- The deprecation policy, in `docs/stability.md` (ROADMAP 10.5.9): a public item carries
  `#[deprecated(since = "X.Y.Z", note = "...")]` naming its replacement, a request field and a CLI flag keep working
  with a warning from the server or the CLI, each has a **Deprecated** CHANGELOG entry, and only a major release removes
  one, after at least one minor release that ships it deprecated; before 1.0 a `0.x` minor may remove an item without
  a deprecation first; the on-disk format follows SPEC §15 instead. A worked example walks a rename through `1.4.0` to
  `2.0.0`. For contributors, `cargo test -p xtask` refuses a `#[deprecated]` in a published crate without `since` (a
  version) or a note.
- The crates are publishable, and CI proves it (ROADMAP 10.5.1, ADR-0076). The workspace's
  `publish` is `true`, every publishable crate (`persia-format`, `persia-storage`, `persia-analysis`, `persia-engine`,
  `persia-blob`, `persia`, `persia-proto`, `persia-server`, `persia-cli`) has the workspace's version and a description,
  and each requires the others at exactly that version (`=X.Y.Z`), so they are released together. `docs/releasing.md`
  is the release checklist: the version, the MSRV, the changelog section, the supported-versions table, the checks, the
  tag and `cargo publish`. For contributors, CI's new `publish-dry-run` job runs `just publish-dry-run`
  (`cargo publish --dry-run --workspace --locked`: every package built on its own, no upload); `cargo test -p xtask`
  checks the pins, the crates.io metadata and the shape of `CHANGELOG.md` (`[Unreleased]` first, released sections
  `[X.Y.Z] - YYYY-MM-DD` newest first with their link references and their subsections once each, in order); and
  `cargo xtask check-deps` allows a crate's path-only dev-dependency on itself, which `persia` now uses.
- Supported versions, in `SECURITY.md` and `docs/stability.md` (ROADMAP 10.5.11): a release line is `MAJOR.MINOR.x`.
  Before 1.0 only the newest `0.x` line receives fixes; from 1.0 the newest minor line receives bug and security fixes,
  the line before it security fixes for 3 months after its successor ships, and the last line of a previous major
  security fixes for 6 months. A table lists the lines supported today (`main`, and `0.1.x`, the line of this
  release); `docs/releasing.md`, the release checklist, updates it at each release. For contributors, `cargo test -p
  xtask` fails when the line of the workspace's version is missing from `SECURITY.md`'s table, or when the two tables
  differ.
- Explicit `OR` in user text `q` (`persia-engine`, `persia`; SPEC §7.1.1, §7.6, ADR-0074, ROADMAP 10.1.70). `OR`
  between two clauses that are not excluded joins them into one required OR group that any one of them, its
  operands, satisfies: it binds tighter than the default AND and a chain is one group (`a b OR c` requires `a` and
  one of `b`, `c`; `a OR b OR c` is one group of three; `a OR b c OR d` two groups), an operand is one clause (a
  word, a `"phrase"` or a `field:` clause, which scopes its own operand only), and there are no parentheses. Only a
  clause that is exactly the two ASCII capitals is the operator: `or`, `Or`, `"OR"`, `-OR` and `title:OR` are text.
  An `OR` that joins no two operands (at the start or end, beside an excluded clause, alone) is left out; several in
  a row are one. A group compiles to one required `bool { should: [operands], minimum_should_match: 1 }`, so a
  document scores the sum of the operands it holds; an operand that analyzes to no token is left out of its group,
  and a group with one operand left is that operand's clause. Truncation keeps a group whole or leaves it out whole.
  Under relaxation a group is one required clause to every level: L1 does not expand inside it and it ends a
  synonym run, L2 keeps or drops it whole as one term (a query that is one group builds no L2 step), L3 and L4
  rewrite its word operands in place (L3 completes the last operand, `red OR blu`; L4 corrects an operand and
  `effective` replaces it inside its group, `shoez OR boots` gives `shoes OR boots`), and L5 drops it with the other
  required clauses. A group is no word for the proximity bonus. The compiled clauses describe it (`persia-engine`):
  `ClauseKind::Or`, and `CompiledClause::operands`, each a `CompiledOperand` with its span, form and stopword flag.
- `Db::quarantined` (`persia`): the file a read-write open copied a corrupt tail of the database file to before
  truncating it, or `None` (SPEC §4.4, ADR-0014). Such a copy is now an ordinary outcome of some crashes (ROADMAP
  15.2.27), and `persia-storage` also logs a warning with the container's path, the offset and the bytes copied.
  Nothing removes the files yet (ROADMAP 15.2.29).
- `AsyncDb::quarantined` (`persia`, feature `async`; ROADMAP 10.1.77): `Db::quarantined` on the async handle, a
  synchronous method since the open records the file and the call reads none (ADR-0064, amended 2026-11-27, item 13).
  `AsyncDb` and `AsyncCollection` now lack only `get_blob` among the calls of `Db` and `Collection`.
- Four examples of the `persia` crate, `crates/persia/examples/` (ROADMAP 10.3.2), each a whole program over a
  temporary directory that asserts what it shows and exits non-zero otherwise, run by CI's test job and `just test`:
  `quickstart` (the README program over a temporary directory, its outcome asserted), `products_search` (a catalog
  schema built in code, a filter, a sort, facet counts, paging by `offset` and by cursor), `blobs` (`Db::put_blob`,
  `Db::get_blob`, `Db::get_blob_range`, `Collection::put_with_blob`, and a dangling `BlobRef` refused with
  `ErrorCode::NotFound`) and `relaxation_demo` (SPEC §7.6: a typo corrected at `fuzzy`, an absent word dropped at
  `drop_terms`, a query with no match answered by `fallback`, and the same queries with `RelaxOptions::disabled()`
  returning nothing). `cargo run -p persia --example <name>` runs one; the README and the embedded API guide link
  them.
- Every public item of `persia` has a doctest (ROADMAP 10.3.1, ADR-0063 amended): 102 runnable examples added to the
  docs of the items `crates/persia/public-api.txt` lists, in the crates that define them (`persia-engine`'s schema,
  document, filter, sort, facet, relaxation and explanation types and their setters; `persia`'s `Blob`,
  `BlobReader`, `Hit`, `Relaxation` and `SearchResponse`; `persia-format`'s `BlobRef`; `persia-analysis`'s
  `BuiltinAnalyzer`). The policy: a struct, enum, type alias, trait, free function and every method that is not a
  getter (one whose only parameter is `&self` and that returns no `Result` or `JobFuture`) carries a fenced Rust
  block rustdoc runs; a getter, a field, a variant and an associated constant are covered by their type's. For
  contributors, `cargo xtask public-api` (both modes, so CI's `repo-checks` job) now also fails naming each listed
  item that lacks one, and a stale exemption; the fence tokenizer the guide checks use moved to
  `xtask/src/fences.rs`, shared with it.
- Roadmap: added leaves for the gaps a review of the plan found (no code changes). In M10 and M11: release
  distribution (prebuilt signed binaries, checksums, `cargo-binstall`, a Homebrew tap, an install script; 10.5.3 to
  10.5.7), a stability policy (`docs/stability.md`, deprecation, MSRV after 1.0, supported versions,
  `cargo-semver-checks`; 10.5.8 to 10.5.12) and scoped search-only API keys (11.4.10 to 11.4.12, v1.1). In the
  post-MVP milestones: schema inference on import (19.1.4, 19.1.5), per-query pins and hides and a more-like-this
  query (32.6, 32.7), analyzers for `ru`, `nl`, `sv`, `tr` and `ar` and per-document analyzer selection (33.1.2 to
  33.1.5). New milestones: M37 bring-your-own vectors and hybrid search (v1.2, no bundled model), M38 static browser
  search (v1.1), M39 partial updates, conditional writes and expiry, M40 embedded observability, M41 RAG and
  framework integrations (v1.1), M42 community and governance. The MVP count grows by the ten v1.0 leaves of 10.5.
- `persia::SearchRequest::timeout(Duration)` and the request JSON's `timeout_ms` (ROADMAP 10.1.44, ADR-0063 amended;
  SPEC §7.1.4, §7.3): how long a search may run, from when the request starts to run, after it is parsed (for
  `AsyncCollection::search`, when its job starts on the pool). Past it the search fails at the engine's next check
  with `ErrorCode::Cancelled` and no hits, at every relaxation level: never a truncated or early relaxed page. `0`
  has passed at the first check; a timeout past what the clock represents is no limit. `timeout_ms` is an integer of
  at least 0 (`-0`, a fraction, an exponent, a string or a misspelt key are `ErrorCode::InvalidArgument`). It is
  read on the database's monotonic clock, which the relaxation budget (`budget_ms`) now reads too. The engine's
  `QueryRequest::with_timeout` and `timeout` are its typed form.
- `persia::SearchRequest::filter_json` and `soft_filter_json` (ROADMAP 10.1.35, ADR-0063 amended; SPEC §7.1.4): a
  hard or soft filter in its JSON form (SPEC §7.1.2, fields by name) on a request built in code, parsed when the
  search runs as `Collection::search_json` parses `filter` and `soft_filter`: the same parser, the schema of the
  snapshot searched, the database's query limits. The same filter in either form gives the same response. Text that
  is not a filter is `ErrorCode::InvalidArgument`, a filter past a query limit `ErrorCode::Limit`. Each takes the
  request's one hard or soft filter with `filter` and `soft_filter`: the later call is kept.
- `persia`'s async API covers the rest of the embedded API (feature `async`; ROADMAP 10.1.26, ADR-0064 amended), on
  the same per-database pool: `AsyncDb::create_collection`, `create_collection_json`, `drop_collection`, `refresh`,
  `backup`, `put_blob` and `get_blob_range`, and `AsyncCollection::put_json`, `get_json`, `put_struct`, `get_struct`,
  `search_json` and `put_with_blob`, each returning a `JobFuture`; `AsyncDb::collection_names` is synchronous, as
  `collection` is. Uploads take an owned reader (`Read + Send + 'static`) and its `PutBlobOptions`; `put_struct`
  writes its value as JSON on the caller's thread; `get_struct` needs `T: DeserializeOwned + Send + 'static`. A
  future dropped before its job starts skips it; a started change (the collection calls, the uploads, `put_json`,
  `put_struct`, `refresh`, `backup`) runs to its end with its result discarded; a started read (`get_json`,
  `get_struct`, `get_blob_range`, `search_json`) has its token set. There is no async `get_blob`: read a blob by
  ranges. The calls that do no I/O are synchronous on the async handles: `AsyncDb::path`, `is_read_only` and
  `block_cache_stats`, and `AsyncCollection::name`, `schema`, `durability`, `with_durability` and `to_struct`.
  `AsyncDb::backup` reads its `dest` at the call (a malformed one is refused at once; a relative one is made absolute
  against the working directory then).
- `persia::OpenOptions::async_threads(usize)` (feature `async`; ROADMAP 10.1.27, ADR-0064 amended): the number of
  threads of an `AsyncDb`'s pool, `min(4, cores)` by default, started by the first job and joined by `close`. 0 is
  refused at open with `ErrorCode::InvalidArgument`; there is no upper bound. The pool now starts all its threads or
  none: a thread the OS refuses fails the job that started it with `ErrorCode::Io` (the `io::Error` as its source),
  the threads already started are joined, and the next job tries again (before, the threads that started stayed and
  the pool ran with fewer).
- `persia::Hit::sort_values()`, `step()` and `rank_score()` (ROADMAP 10.1.30, ADR-0065 amended; SPEC §7.4, §7.5.2,
  §7.6): a hit's values for the request's sort keys as the new `#[non_exhaustive]` `persia::SortValue` (`Score`,
  `I64`, `F64`, `Datetime` in microseconds, `Bool`, `Keyword` bytes, `Missing`), and for a relaxed search's hit its
  cascade step and rank score (`None` for a plain search). Each states what `SearchResponse::to_json` writes for the
  hit: the `"sort"` array, and `"step"`, `"rank_score"` and `"level"` only for a relaxed search's hits. Underneath,
  `persia_engine::document::datetime_text` formats a `datetime` as SPEC §6.4.1 writes it, and the engine's new
  `TypedSortValue::of_owned` types a sort value it takes (a keyword's bytes move); see Changed for `Datetime`.
- `persia::blob_ref(blob_id, size, mime, chunk_size, user_meta) -> persia::Result<BlobRef>` (ROADMAP 10.1.29,
  ADR-0063 amended; SPEC §9.6): builds a blob reference from its fields (one a program kept outside the database),
  checking the value rules of SPEC §9.1; a rule that does not hold is `InvalidArgument`. A put checks the reference
  against the store as before (`NotFound`, or `InvalidArgument` for another size or chunk size).
- `persia gc` collects a database whose schema names an analyzer registered by its application (ROADMAP 10.4.7,
  ADR-0069; SPEC §9.5): it opens with the new `persia_engine::db::MarkOnlyDatabase`, the compaction-only open's
  recovery (one shared function: a no-token stand-in for each missing analyzer, and no flush of what it indexed,
  `DatabaseError::AnalysisSkipped`), which offers `referenced_blobs` (GC's mark), `seq`, `writer_proof`,
  `container_path` and `skipped_analysis`, and nothing that writes a document, commits, merges, compacts or changes a
  schema. The mark reads no term, so a WAL record of such a collection (never flushed) keeps its blob. It fails (status
  1, nothing marked or swept, the files as the refused open leaves them) only when its recovery would flush any
  collection while such a collection holds a replayed record; open the database with its application and commit,
  then collect. Exit statuses and `--json` output are otherwise unchanged. Underneath, `persia::internal`:
  `BlobDatabase::open_mark_only`, `BlobReferences` for `MarkOnlyDatabase`, and `BlobDatabase::mark`/`gc` (and `log`)
  no longer need a `DocumentLog`; `blobs` still does, so nothing can be stored through such a handle.
- `persia gc <path> [--grace <dur>] [--json]` (ROADMAP 10.4.5; SPEC §9.5): blob garbage collection from the command
  line, through `persia::internal`'s `BlobDatabase::gc` (mark, sweep, pack rewrite at the default ratio). It opens the
  database read-write with its pack, so it fails (status 1) while another writer holds either; the built-in analyzers
  only (a schema naming a registered one is collected with the mark-only open, ROADMAP 10.4.7, above). It reports
  what it marked, deleted (blobs, uploads, chunks) and kept (pinned, young, of unknown age, changed, unreadable), the
  rewrite's outcome and frame bytes, the pack file's size before and after, dangling references (`missing`), and the
  reader leases by state: a lease behind the committed seq (or opening, ahead, unreadable) holds the sweep back, and
  the report says so with status 0. `--grace` (`<n>s`, `m`, `h` or `d`; `24h` by default) is checked by the GC's own
  rule, the new `GcOptions::validate` (which `BlobDatabase::gc` also calls), before the database is opened: one below
  2 h exits 1 with every file unchanged; a malformed one is a usage error (status 2). The local pack keeps no ages:
  what the mark does not keep is dropped at once, so `young` is 0 locally. A database without a pack is a no-op report
  (the pack's writer lock file appears, no pack). A pack size that cannot be read after a successful GC is `null` in
  the report (said on stderr), not a failure. `--json` keys are in the README. `persia::internal::gc` re-exports
  `SweepReport`, `Rewrite`, `ReaderLeaseReport` and `BlobError` for it.
- `persia_engine::db::CompactOnlyDatabase` (ROADMAP 10.4.4, ADR-0068; SPEC §4.6): `open(path, options)` and
  `open_container(container, options)` run the writer's open exactly (lock, recovery, every segment checked, the whole
  WAL replayed, a cut commit retired), except that a `text` field whose analyzer `options.registry` lacks is indexed
  with a no-token stand-in (`skipped_analysis()` lists it) and no commit may flush a non-empty memtable of its
  collection: such a commit fails with the new `DatabaseError::AnalysisSkipped` before anything is written (code
  `Unsupported` in the embedded API). The handle offers `compact`, `space_usage` and `seq` only: no document write,
  commit, merge or schema change. Its WAL records of such a collection stay WAL records, which the compaction copies
  and the next writer's open indexes with the real analyzer. With every analyzer it is the writer's open.
- `persia compact` compacts a database whose schema names an analyzer registered by its application (ROADMAP 10.4.4):
  it opens with `CompactOnlyDatabase` and the built-in analyzers. It fails (status 1; the refused commit writes
  nothing) only when its recovery would flush any collection while such a collection holds a replayed WAL record:
  every flush flushes every memtable. A replay flushes when a memtable reaches the default 64 MiB (that of the
  stand-in, for such a collection: it holds no terms of the skipped field) or runs out of docids. Open the database
  with its application and commit (closing a `persia::Db` commits; a reopen alone may flush nothing), then compact.
  Exit statuses and `--json` output are unchanged.
- `persia-cli`: `persia import <path> --collection <name> [--input <file>] [--schema <file>] [--json]` and `persia
  search <path> --collection <name> (--query <text> | --request <json>) [--json]` (ROADMAP 10.4.2; SPEC §8.6), for
  quick experiments, through the embedded API. `import` reads JSON Lines (the file, or the standard input), one
  document per line in the form `persia dump documents` writes, so a dump imports back; lines end at `\n` or `\r\n`,
  are at most 16 MiB (read in bounded memory) and blank ones are skipped; an input that starts with a UTF-8 byte order
  mark is refused at line 1, saying so. Each document is put (an upsert by id) and the import commits at least at the
  end (the maintenance thread may commit during a long import). It opens read-write (status 1 while another writer
  holds the database); the collection must exist unless `--schema` gives its schema, which creates the database and
  the collection when missing (an existing collection must have exactly that schema). **The first bad line stops the
  import** with status 1 (3 when the put reaches stored damage, `ErrorCode::Corrupt`, ROADMAP 10.1.33) and an
  error naming the line (1-based) and why: not UTF-8, too long, not JSON, not a document of the schema, or a put the
  database refuses. The documents of the lines before it are committed, nothing from it on, so an import resumes
  there and repeats harmlessly. **A `BlobRef` the target database's blob store does not hold is refused** (the
  embedded API never logs a dangling reference, SPEC §9.6): the error names the line and the `blob_id`. A dump carries
  references, not blob bytes, so a dump with blobs imports only into its own database (or a copy with its pack) until
  ROADMAP 10.4.6. `search` opens read-only, without the lock (it takes a reader lease, as any read-only handle), and
  prints each hit's rank, score and document, or with `--json` the response JSON of SPEC §7.5.2. Both fail (status 1)
  on a schema that names a registered analyzer. `persia::internal::jsonl` holds the bounded line reader, for the CLI
  and the new `jsonl_lines` fuzz target.
- `cargo xtask public-api [--check]` and `just public-api` (ROADMAP 10.1.12, ADR-0063 amended): the public API of
  `persia` (default features and `async`), rendered from rustdoc's JSON with the dated nightly, re-exported engine
  items expanded, committed as `crates/persia/public-api.txt`; CI fails when the surface changes without it.
  `persia`'s re-exports of lower crates are `#[doc(inline)]`, so its documentation shows those items in full.
- `persia_engine::search::request::QueryResponse::to_json` writes a search response as the response JSON of SPEC §7.5.2
  (ROADMAP 10.1.13, ADR-0065): each hit's projected document, score, typed sort values, cursor token and, for a
  relaxed search, its level, step and rank score; the facets; `relaxation` as SPEC §7.6 lists it (a `relax: false`
  search states level `exact` and L0's text, `QueryResponse::relaxation`); `query_truncated`; and the explanation
  tree of SPEC §7.7. Keyword values that are not UTF-8 are written as `{"base64url": "..."}`. Writing fails only on a
  broken invariant (`ResponseJsonError`).
- The request JSON takes `projection` (ROADMAP 10.1.20; SPEC §7.1.4, §7.5.1; ADR-0065): `"all"` (the default), `"none"`
  (each hit returns its id and blob reference only) or a non-empty array of distinct stored field names (in a
  collection that is not `strict`, extra fields too). `[]`, a repeated name, another string, and a name that is not
  stored are invalid arguments; until now the key was unknown and every stored field came back.
- `persia`: `Db::backup(dest)` (ROADMAP 10.1.8; SPEC §4.8; ADR-0067) copies a database to `dest` (a path or a
  `file://` URL), and its blob pack, if it has one, to `<dest>.blobs`, with the writer open and not blocked for the
  copy. A read-write database commits first, so the backup holds every write that returned before the call; the
  copy opens at exactly that commit, with every blob its documents reference, and holds nothing written later. While
  it copies, no compaction or blob GC replaces a file. A read-only database backs up the state it shows. The files are
  written under temporary names, synced, and linked pack first, so `dest` never exists without its pack; a backup
  never replaces anything (`AlreadyExists`, a dangling symbolic link included), the directory of `dest` must exist,
  and its file system must support hard links (ROADMAP 10.1.28). A failed backup removes what it linked, container
  first; an error does not always mean `dest` is free (SPEC §4.8). The copy's checksums are not checked on the way
  (run `verify` on it), and a poisoned writer's backup fails with `Poisoned`.
- `persia`: a runtime-agnostic async API behind the cargo feature `async`, which adds no dependency (ROADMAP 10.1.11,
  ADR-0064). `AsyncDb::open`, `open_with`, `close`, `collection` and `commit`, and `AsyncCollection::put`,
  `put_batch`, `delete`, `get`, `commit` and `search`, return a `JobFuture<T>`: a std `Future` that any executor
  polls, no runtime named or needed. Each `AsyncDb` has its own pool of plain threads, started by its first job
  (`min(4, cores)` threads), not shared with the maintenance thread, and joined by `close` before the database
  closes. A job is queued when its method is called; dropping its future before it starts skips it, a write that has
  started runs to its end (its result discarded), and a search or get that has started is cancelled. Jobs still
  queued at `close` resolve to `ErrorCode::Closed`. `open` and `close` run on a thread of their own.
- `persia bench` (ROADMAP 10.4.3; SPEC §16.3): a quick micro-benchmark of this build on this machine. It indexes a
  seeded synthetic corpus into a new database in a scratch directory it creates and removes (`--dir`, default the
  system temporary directory; no existing database is opened), commits, and runs a seeded mix of five kinds of query.
  It prints documents per second, the commit time, each kind's latency percentiles (p50, p90, p99, max) and how many
  of its queries the relaxation time budget truncated, as text or as one JSON object (`--json`, keys in the README);
  `--docs`, `--queries` (at most 10 000 000) and `--seed` size and seed the run, and the same seed gives the same
  corpus and queries. One untimed query runs first. Its numbers are local guidance only, not a published benchmark,
  which its help and its output both say.
- `persia stats <path>`, `persia compact <path>` and `persia dump documents <path> --collection <name>` (ROADMAP
  10.4.1; SPEC §4.6, §8.6). `stats` reads a database without the writer lock and prints the last commit, the
  container's live and dead space, the WAL after the last commit, the blob pack's size and, per collection, its schema,
  documents and segments; `--json` writes one JSON object whose keys the README lists. `compact` rewrites the container
  without its dead frames and prints the space before and after (`--json` too); it opens read-write, so it fails while
  another writer has the database, its open recovers as any writer's does, and it leaves the blob pack alone. `dump
  documents` writes a collection's live documents as JSON Lines in the output form of SPEC §6.4.1, in storage order (a
  segment's documents streamed one at a time). The three exit
  with the statuses of the other commands (1, 3 for corruption, 4 for a file that is not a container); the `persia-cli`
  crate docs hold the table of every command's exit status.
- `persia`: the error type of the embedded API (ROADMAP 10.1.5, ADR-0063). `persia::Error` is opaque: a stable
  `ErrorCode` (`code()`), a message, and the engine's own error as `source()`; `persia::Result<T>` is the alias.
  `ErrorCode` is `#[non_exhaustive]` and has the numbers (`number()`, `from_number`) and names (`as_str()`,
  `PERSIA_NOT_FOUND`, ...) of the C ABI's error table in `docs/sdk/c-abi.md`, which gains `13 PERSIA_READ_ONLY`,
  `14 PERSIA_POISONED` and `15 PERSIA_CANCELLED`; `6 PERSIA_UNSUPPORTED` now also covers a URL scheme this build has
  no backend for. Codes are append-only. `9 PERSIA_BUSY` and `10 PERSIA_PANIC` are reserved for the ABI and never
  returned from Rust.
- `persia`: `Db::open(path | url)`, `OpenOptions` and `Db::close` (ROADMAP 10.1.1; SPEC §8.1, §10.2, §14).
  `Db::open` creates the database when no file is at the path and opens an existing one without replacing it.
  `OpenOptions` is a builder with SPEC §14's defaults (`create_if_missing`, `read_only`, `memtable_bytes`,
  `idle_flush`, `commit_interval`, `merge_threads`, `durability`); `persia::Durability` re-exports the engine's.
  A `memtable_bytes` of 0 is `InvalidArgument` at open; a zero `idle_flush` or `commit_interval` commits at every
  maintenance round that finds unflushed writes, and `merge_threads(0)` runs each merge on the maintenance thread.
- `persia`: what a `Db` reads through (ROADMAP 10.2.4, 10.2.5; SPEC §4.7, §10.6). Every `Db` has a block cache of its
  own, `OpenOptions::block_cache_bytes` in size (8 MiB by default), given to the engine explicitly on a read-write
  open and in the read-only opens and refreshes (`ReadOnlyDatabase::open_with_options`); `Db::block_cache_stats`
  (`BlockCacheStats`) reads it. A read-only `Db` maps its container on a local disk by default, except on Windows;
  `OpenOptions::mapped_reads(false)` forces ordinary reads, and a read-write `Db` never maps.
  A location is a URL only when it starts with `scheme://`: `file://` (empty host or `localhost`, percent-encoded
  absolute path) opens the file it names, every other scheme is `Unsupported` (`s3://`, `gs://`, `az://` and `memory://`
  until their backends exist), and only malformed input is `InvalidArgument`. `close` makes a final commit and releases the writer
  lock; dropping a `Db` does the same and logs a failure.
- `persia`: the SQLite-like open rule (ROADMAP 10.1.9; SPEC §8.1, §13.1). `Db::open` creates the missing parent
  directories of a missing path, then the database; the new directories are durable (each one's parent is synced, SPEC §4.5.2,
  through `persia_engine::db::create_parent_dirs`); `create_if_missing(false)` and `read_only(true)` (which wins
  over creation) create nothing, and a missing path fails with `NotFound`. A path under a file that is not a
  directory is `InvalidArgument` in every mode. Opens racing on one missing path agree: one creates the database,
  the others open it or fail with `Conflict` as a second writer, and the file is never replaced. A blob pack left at
  `<name>.persia.blobs` with no database beside it refuses the create with `Conflict`.
- `persia`: `Collection` handles (ROADMAP 10.1.2; SPEC §6.2). `Db::create_collection` (and `create_collection_json`),
  `Db::collection`, `Db::collection_names`, `Db::drop_collection`; `Collection::name` and `Collection::schema`. A
  handle owns a share of the database (no lifetime), is `Send + Sync + Clone`, names its collection (a dropped one
  is `NotFound`, one created again under the name is reached), and fails with `Closed` once the database is closed.
  The schema types are re-exported under `persia::` (`CollectionSchema`, `SchemaBuilder`, `Field`, `FieldId`,
  `FieldKind`, `FieldType`, `TextOptions`, `KeywordOptions`, `AnalyzerRef`, `RankingConfig`, `RelaxationConfig` and
  the types they name, ADR-0063).
- `persia`: documents and blobs (ROADMAP 10.1.3, search excepted; SPEC §6.4, §8.1, §8.2, §9.6). `Collection::put`,
  `put_batch`, `put_json`, `put_with_blob`, `delete`, `get`, `get_json`, `commit` and `with_durability`; `Db::commit`,
  `Db::put_blob`, `Db::get_blob` (a `BlobReader` that owns a share of the database) and `Db::get_blob_range`.
  `persia::Blob`, `PutBlobOptions`, `Document`, `Value`, `BlobRef` and `BlobId` are re-exported. A document that
  carries a blob reference is checked against this database's store (and pinned) before it is logged, as
  `put_with_blob(doc, Blob::Stored(..))` is; one the store lacks is `NotFound` and logs nothing. Blob bytes are stored
  before the writer mutex is taken. Writes take the writer mutex one at a time; reads never do.
- `persia`: search (ROADMAP 10.1.3; SPEC §7; ADR-0062, ADR-0063). `Collection::search(&SearchRequest)` and
  `Collection::search_json(&str)` lower to the engine's `QueryRequest` and run on the latest published snapshot.
  `SearchRequest` is a builder (`fields`, `filter`, `soft_filter`, `sort`, `limit`, `offset`, `after`, `facets`,
  `explain`, `relax`, `proximity`); `SearchResponse` holds `Hit`s (document, score, level, explanation, cursor
  token), facet counts, `Relaxation` and `query_truncated`, and `next_cursor()`. A damaged or foreign cursor token,
  and `proximity` on a search that relaxes, are `InvalidArgument`. `Filter`, `FilterValue`, `Sort`, `SortKey`,
  `Order`, `Missing`, `FacetRequest`, `FacetCounts`, `FacetValue`, `RelaxOptions`, `RelaxLevel` and `Explanation`
  are re-exported.
- `persia`: the test hooks (`Db::maintain_now`, `committed_seq`, `is_mapped`, `OpenOptions::{clock, hold_maintenance,
  drop_wait, detached_into}`, `DetachedSlot`, `Collection::hold_writer_while`) exist only with the non-default
  `test-hooks` feature, and `persia::internal` is public only with the non-default `internal` feature (which
  `persia-cli` and the fuzz targets enable): the default public API exposes neither (ADR-0063).
- `persia-format`: `Error::kind()` and `ErrorKind` (`Corrupt`, `Unsupported`, `OutOfMemory`, `InvalidInput`).
  `persia-storage`: `container::Error::kind()` and `container::ErrorKind`. `persia-engine`: `error_kinds` re-exports
  them with `persia_storage::ErrorKind`. `persia` classifies storage and format errors from these kinds, with
  exhaustive matches, instead of reading their `Debug` text (ADR-0063 item 9).
- `persia`: typed documents through `serde` (ROADMAP 10.1.4; SPEC §6.4.1). `Collection::put_struct(&T)` is exactly
  `put_json(serde_json::to_string(&T))`; `Collection::get_struct::<T>(id)` and `Collection::to_struct::<T>(&doc)` read
  a document's JSON output back. SPEC §6.4.1 is the only mapping. `persia` now depends on `serde` and `serde_json`.
- `persia`: `Db::refresh` brings a read-only database up to what its writer made durable since (ROADMAP 10.2.1;
  SPEC §8.4, §8.6); until then it shows one state, from every handle and thread. On a read-write database it does
  nothing. Every handle is `Send + Sync + 'static` (`BlobReader` is `Send`); a second read-write open of a database
  fails at once with `Conflict`.
- `persia`: read-your-writes is documented and tested (ROADMAP 10.2.2; SPEC §8.4): on a read-write `Db`, a read that
  starts after a write returned sees it from any handle and thread, at every durability, committed or not.
- `persia`: background commits and merges (ROADMAP 10.2.3; SPEC §8.2, §8.5, §14; ADR-0064). A read-write `Db` runs one
  thread, `persia-maintenance`, that commits what the commit policy finds due (`idle_flush`, `commit_interval`, a
  full memtable) and drives the engine's merges, every second while there is work and parked otherwise. `close`
  stops it and waits: the thread makes the final commit, cancels merges in flight and releases the writer lock;
  `close` returns the first background error, else the final commit's. `Drop` waits up to 5 s, then detaches the
  thread (which keeps the writer lock until it ends) and logs. A panic while holding the writer poisons writes
  (`Poisoned`); reads go on, and the close makes no final commit.
- `persia`: callers never call `tick` or `merge_step` (ROADMAP 10.2.6): a program that only opens, puts and closes
  has its writes committed, and `close` (or a drop on time) returns after the maintenance thread and the engine's
  merge workers stopped.
- `persia` review fix-ups: an error that reports corruption anywhere (also in a step that failed after the first error)
  is `Corrupt`; a blob file that does not exist is `NotFound`; `ErrorCode::ALL` is a `&'static [ErrorCode]` slice.
  `Db::open` at a link to a missing file is `NotFound` naming the target, and racing opens start over with a
  bounded backoff (1 ms doubling to 128 ms). Concurrent `refresh` calls run one at a time, so none is refused as
  older. A `BlobReader` serves nothing once its database is closed, even bytes it already holds.
- `persia-engine`: the whole search request (ROADMAP 10.1.10, ADR-0062; SPEC §7.1.4). `search::request::QueryRequest`
  holds a request's `q`, `fields`, `filter`, `soft_filter`, `sort`, `limit`, `offset`, `search_after`, `facets`,
  `relax` and `explain`, built in code (`QueryRequest::new` and its `with_` setters, which also set the projection)
  or parsed from the request JSON (`QueryRequest::from_json`), read strictly: an unknown or repeated key, `null` for a
  key, a value of another shape and more than 1 MiB of text (`MAX_REQUEST_JSON_LEN`) are errors. `QueryRequest::run`
  runs it on a `CollectionSnapshot` with `RunOptions` (threads, deadline, cancellation, budget clock, query limits)
  and returns a `QueryResponse`: the relaxed search's results when the collection's settings, as the request's `relax`
  overrides them, relax, the plain search's for `relax: false`, and `query_truncated`. `filter` is hard at every
  relaxation level and `soft_filter` is what `relax.filters = "last_resort"` drops; a filter given as both is hard.
  Errors are `QueryRequestError`, whose `interrupt()` tells a deadline or a cancellation from an invalid request.
- `persia-engine`: the request's `"proximity"` (ROADMAP 10.1.7; SPEC §7.1.4, §7.2). `true` plans the search with the
  proximity bonus, `false` or no key without it (`QueryRequest::with_proximity`, `proximity`). Only a search that does
  not relax takes it: on a request whose settings relax (the default), `"proximity": true` is
  `QueryRequestError::ProximityRelaxed`, whose message names the fix, `"relax": false`. A cursor from a search with
  the other setting is `RequestError::CursorProximity`.
- `persia-engine`, `persia-storage`: durable creation of a database file's missing parent directories, for the
  facade's open (ROADMAP 10.1.9; SPEC §4.5.2): `persia_engine::db::create_parent_dirs(path)` and
  `create_parent_dirs_in(vfs, path)` create them from the outermost missing one inward and sync each new directory's
  parent, through `persia_storage::vfs::create_dir_all_synced`, the walk `LocalStorage::open` already used.
- `persia-engine`: one block cache per database (engine side of ROADMAP 10.2.5; SPEC §10.6). `DatabaseOptions` has
  `block_cache: Option<Arc<BlockCache>>`: `None` by default, and each open then makes a new 8 MiB cache for that
  database; `Some` is a cache shared by every database given it. Every segment the database
  opens reads through it (recovery, flushes, merges and their verifying open, schema changes), no longer through the
  process-wide `BlockCache::shared()`. `Database::block_cache` and `block_cache_stats` read it. One `Arc` given to
  several databases is shared by them. `ReadOnlyOptions` (registry, `skip_unregistered_analysis`, `block_cache`) with
  `ReadOnlyDatabase::open_with_options`, `open_on_with_options` and `open_container_with_options`; a read-only
  database reads through its cache at the open and at each refresh (`ReadOnlyDatabase::block_cache`,
  `block_cache_stats`), and the existing `open*` functions give each database a cache of its own.
- `persia-storage`, `persia-engine`: mapped reads on by default for read-only handles on local disks, except on
  Windows (engine side of ROADMAP 10.2.4; SPEC §4.7, ADR-0017 amended 2026-11-23). `Container::map_read_only_if_local`
  is an `unsafe fn` (no safe public function of `persia-storage` maps a file) that maps a read-only container on a
  local disk file system and refuses a read-write one (`Error::InvalidInput`). It maps only a file Persia opened by
  path itself (`Container::open` and its reopens): a container on a file given to `open_on`, or opened through a
  caller's `Vfs`, returns `Ok(false)`. The engine calls it from one module, `db/read_only/mapped.rs`, the only engine
  file that allows `unsafe` code (its crate root now denies `unsafe_code` instead of forbidding it).
  `ReadOnlyDatabase::open_with_options` maps by default (`ReadOnlyOptions::mapped_reads`: `MappedReads::IfLocal` by
  default, `MappedReads::Never` on Windows, where a mapped reader keeps a writer that stopped with a torn tail from
  reopening until the reader closes, and on a FAT32 or exFAT fixed drive can make the writer's compactions fail), and
  each refresh that finds something new maps the container it reopened. A read-write `Database` never maps; the older
  read-only opens and those of a given file or container keep ordinary reads. A mapped reader requires that nothing
  but Persia writes or truncates the file while it is open (SPEC §4.7).
- `persia-engine`: a cursor as an opaque token (ROADMAP 10.1.10, ADR-0062; SPEC §7.4): `Cursor::to_token` and
  `Cursor::from_token`, base64url text of a versioned (`CURSOR_TOKEN_VERSION` 1), checksummed encoding. The request
  JSON's `search_after` takes one. A token that was cut, changed or written by another version is a
  `CursorTokenError`, never another cursor. A cursor records its sort's keys (`Cursor::sort`: each key's field or
  the score, order and placement of missing values), and a search refuses a cursor of another sort, or one naming a
  segment its view does not have, as `RequestError::Cursor`. The request JSON refuses `-0` as a count and
  `"sort": []`, each with its own message.
- `persia-engine`: `CollectionSnapshot::compiler`, the collection's `QueryCompiler` with the analyzers the database
  indexes with, shared by its snapshots until the schema changes; `DefaultFields::is_for`.
- `persia-fuzz`: targets `request_json` (any input to `QueryRequest::from_json` never panics, and an accepted request
  runs without panicking) and `cursor_token` (any token never panics, and an accepted one is the one encoding of its
  cursor).
- `persia-engine`: relaxation metrics (ROADMAP 8.3.3; SPEC §7.6, §12.4). Each collection counts its relaxed queries
  (searches without a cursor): how many, how many relaxed past L0, how many still found nothing, and how many found
  their hits at each level. Read them as `RelaxationStats` from `CollectionSnapshot::relaxation_stats` or, summed over
  the collections, `Database::relaxation_stats` (with `relaxed_ratio`, `empty_ratio` and the per-level `levels`). A
  relaxed search also emits one `tracing` debug event, `relaxed search`, with its level, applied steps, hit count and
  `truncated` flag. `persia-engine` now depends on `tracing`.
- `docs/relaxation.md`: a relaxation tuning guide (ROADMAP 8.4.4): the levels, the settings and when to change them,
  reading a response's `relaxation`, the relaxation metrics, and the synthetic quality gate.
- `persia-engine`: a schema can name an analyzer registered with `AnalyzerRegistry::register`
  (`CollectionSchema::from_json_in`, `AnalyzerRef::parse_in`, `AnalyzerRef::is_builtin`), stored and hashed as a
  built-in one (ROADMAP 6.6.8, ADR-0059). A database opens with `DatabaseOptions::registry` (the built-ins are always
  added); a stored schema naming an analyzer it lacks fails the open with `DatabaseError::UnregisteredAnalyzer`, not
  as corruption. `ReadOnlyDatabase::open_skipping_analysis` / `open_container_skipping_analysis` and
  `skipped_analysis()` (`SkippedAnalysis`) open such a database without those analyzers. `persia_engine::analysis`
  re-exports `persia_analysis`.
- `persia-analysis`: `is_analyzer_name`, `AnalyzerRegistry::with_builtins`.
- `persia verify`: checks a database whose schema names a registered analyzer, without analyzing those fields, and
  lists them on a new `analysis` row (exit status 0).
- `persia-engine`: `ReadOnlyDatabase::refresh` follows a writer in place (ROADMAP 6.6.6, ADR-0060): the WAL written
  since, and commits that flushed none of the reader's records and dropped or changed no collection, are applied
  incrementally; anything else reopens in full. The new state is swapped in atomically and running searches keep
  theirs (`Refreshed`, `DatabaseError::RefreshRefused` for another database or an older commit at the path). WAL
  chunks a power loss may still replace are compared by content, so a reader never keeps a write the writer lost.
- `persia-storage`: `Container::reopen_read_only`; `ContainerFile::try_clone_handle` (provided, `Unsupported` by
  default; implemented for `File` and `SimFile`).
- `persia-engine`: `ContainerObjects::shared`, a view that holds its container.
- `persia-blob` / `persia` (internal API): reader leases on the local pack (ROADMAP 9.2.16, ADR-0054). Every
  `ReadOnlyBlobDatabase` holds a 64-byte locked lease in `<name>.persia.blobs.leases/` naming the seq of the documents
  it holds; `refresh` advances it. `ReaderLease::take_beside`, `ReadOnlyBlobDatabase::with_lease` / `with_lease_in` /
  `lease()`; errors `OpenedBeforeLease`, `LeaseElsewhere`, `LeaseContended`. `GcReport::readers` reports the leases
  and whether they held the sweep back.
- `persia` (internal API): `PutBlobOptions::expected_size`, which bounds the reader one byte past it
  (`Error::BlobSizeMismatch`, binds nothing; ROADMAP 9.3.7).
- `persia-storage` (breaking: `SideFileKind` gains `Lock` and `Leases` and is now `#[non_exhaustive]`) / `persia container
  files`, `sweep`: the blob pack's stale temporary files are listed and removed
  (only while the pack's writer lock is free), and its lock file and lease directory are listed, never removed
  (`SideFileKind::Lock`, `SideFileKind::Leases`; ROADMAP 9.2.10).
- Roadmap: the read-only WASM build reads the blob pack (16.6.2, v1.1). It verifies chunk and frame checksums and the blob's SHA-256 id as the native reader does, with no write, no fsync and no lock (SPEC §9.3, §4.5, ADR-0018). A database without a pack works unchanged. Studio picks the `<name>.persia` file and an optional `<name>.persia.blobs` pack (31.1.5, SPEC §4) and can view a document's blobs (31.2.6). M0–M15 stay the MVP. The progress percentage still counts only those leaves.
- Roadmap: M35 Formal verification (v1.1), after M34. TLA+ for the remote commit (SPEC §10.4), the writer lease (SPEC §11.3), and blob GC (SPEC §9.5, ADR-0053); Kani on `MmapFile::map` and the M1 encodings; Loom on snapshot publish, pack reopen, and `PinSet`. M0–M15 stay the MVP. The progress percentage still counts only those leaves.
- `persia-engine`: `ReadOnlyDatabase::wal_end`, the end of the last WAL chunk a read-only open replayed.
- `persia` (internal API): `BlobDatabase::create` / `open` open a database with its blob pack `<name>.persia.blobs`,
  read-write with the container's writer proof; the pack is still created by the first `put_blob` (ROADMAP 9.4.5;
  ADR-0053). `ReadOnlyBlobDatabase` opens the pack read-only and never creates it; its `refresh` finds a pack the
  writer created since, and reopens the pack when a GC rewrite replaced it. Any other pack error, and a failed reopen,
  leaves the documents and the old pack as they were. Opens of one seq are ordered by replayed WAL records and
  `ReadOnlyDatabase::wal_end` (so a commit in progress is taken): fewer of both is `RefreshedOlder`, and a mix is
  `Error::RefreshDiverged` (another history of the file at that path, detected best-effort); both are refused and
  change nothing. A blob GC swept after a document's delete reads as `BlobNotFound` until the reader's documents
  catch up.
  `BlobDatabase::log_mut` checks in debug builds that the log still has the `db_uuid` the pack was opened with. If the pack fails
  to open after `create`, the new container is removed so a retry works.
- `persia verify` checks blobs (ROADMAP 9.5.3, 9.5.6): a live document or WAL put whose blob is missing is an error
  (exit 3) naming the collection, document id and `blob_id`. Document checks run before the pack is opened. By default
  it scans every pack frame's checksum and every chunk's CRC32C; `--quick` skips that scan, and `--deep` also
  re-hashes every referenced blob. The scan bounds each frame's length before reading it, and that bound applies
  after the pack is opened (the open itself is bounded since ROADMAP 9.2.14, under Fixed).
- `persia-blob`: `PackStore::scan_checksums`; `persia-engine`: `ReadOnlyDatabase::blob_references`;
  `persia-storage`: `WriterProof` and `Container::writer_proof` (ROADMAP 9.2.7, 9.5.3).
- `persia-blob`: the blob pack takes its own writer lock; a second writer fails with `PackLocked` (ROADMAP 9.2.7).
  `persia verify` exits 1 with "changed during verify, rerun" when a live writer commits during the run. The pack
  checksum scan bounds frame lengths before reading and checks every chunk an index names against its manifest.
  `BlobDatabase::create` refuses a leftover pack; `ReadOnlyBlobDatabase::refresh` refuses a copy at another path or an
  older open.
- `persia` (internal API): `put_blob` resumes an interrupted remote upload (ROADMAP 9.3.4; SPEC §9.4; ADR-0053): a
  failure once a chunk write was attempted returns `Error::UploadInterrupted { token, source }`, and
  `PutBlobOptions::resume = Some(token)` with a reader of the whole blob stages only the chunks that are missing, each
  kept chunk checked against its CRC32C. On a resume the token's chunk size wins over `chunk_size`, and a token chunk
  size below the floor is rejected before anything is read, staged or pinned. The kept run is the full chunks from
  index 0 after the listing is sorted by index; a repeated index whose lengths differ ends that run, and a chunk whose
  read reports corruption ends it too (staging that index then conflicts, and the upload restarts under a new id). A
  token is not checked against the store: one of an unknown upload, or of another prefix or bucket, stages the blob
  under its upload id; chunks there that the resume would write other bytes over (as with a token of another chunk
  size than its upload's) move the upload to a new id and are left to GC; full chunks of the token's size that are not
  the reader's bytes are `InvalidResume`, with nothing staged.
- `persia-blob`: `BlobStore::resumable`, `resume` and `restage`; by default they fail with `Error::ResumeUnsupported`,
  and the remote layout implements them (ADR-0053). Only a store that cannot resume (the pack, the memory store)
  returns `ResumeUnsupported`, before reading the blob.
- `persia-blob`: a resume that writes no chunk its listing did not show copies every chunk before its last window to a
  fresh upload id and stages that last window there before binding, so GC cannot sweep them as old (ROADMAP 9.3.6).
- `persia` (internal API): blob GC, `BlobDatabase::gc(&GcOptions) -> GcReport` (ROADMAP 9.5.1, 9.5.2, 9.5.8; SPEC
  §9.3, §9.5; ADR-0052). It marks the blobs the database's documents (the writer's view: live state, snapshots and
  memtable views readers still hold, obsolete segments still held, the WAL from `wal_start`) and the writer's pins
  reference. Remotely it deletes unmarked blob manifests, then the staged chunks of unreferenced uploads, once older
  than the grace period (`GcOptions::grace`, default 24 h, at least `2 * MAX_BIND_BUDGET`); objects of unknown age are
  kept and counted. Locally it rewrites the pack without them, by copy and rename, once at least `rewrite_ratio`
  (default 0.5) of its frame bytes is garbage.
- `persia-blob`: the `gc` module (`Mark`, `Sweep`, `SweepOptions`, `SweepReport`, `Rewrite`, `PinGate`/`PinCheck`)
  over `PackStore` and `RemoteBlobStore` (ROADMAP 9.5.1, 9.5.2).
- `persia-engine`: `Database::referenced_blobs`, the blob ids GC marks (ROADMAP 9.5.1).
- `persia-storage`: `SimFs::with_clock`, file modification times for simulated files, so crash tests can age
  objects (ROADMAP 9.5.7).
- `persia`: `get_blob` streams pin their blob and upload until dropped, and `get_blob_range` its blob for the call,
  so GC never takes a blob mid-read (SPEC §9.5).
- `persia-blob`: a read-write open of the pack removes the stale temporary files of crashed pack creations and
  rewrites, `<name>.persia.blobs.tmp.*` (`PackRecovery::swept`; ROADMAP 9.2.6).
- `persia-blob`: `Error::CorruptAt { encoding, what, offset }` and `Error::corrupt_offset`: a pack corruption error
  names the slot or frame it found damaged (ROADMAP 9.2.8).
- `persia-blob`: `BlobStore::read_chunks_checked`, a provided method that hands each checked chunk to a sink (with a
  caller's scratch buffer), so a store can serve bytes without a copy; `read_manifest_range_into`, which reuses one
  buffer across a stream (ROADMAP 9.2.9).
- `persia-blob`: `RemoteBlobStore`, the remote blob layout over any `Storage` with conditional put (SPEC §9.4,
  ADR-0050): blob manifests at `blobs/<xx>/<id>`, staged chunks at `blobs/uploads/<upload_id>/<chunk_idx>`, parallel
  chunk transfers (`with_parallelism`, default 8) and resumable uploads (`resume`, `restage`, `Chunker::resume`)
  (ROADMAP 9.3.1, 9.3.2).
- `persia-blob`: non-empty blobs of at most 64 KiB are stored inline in their blob manifest, one object and one
  request; the empty blob is its plain manifest, also one object (ROADMAP 9.3.3).
- `persia-storage`: `ObjectMeta::last_modified`, `Clock::now`, `ManualClock`, `MemoryStorage::with_clock` (ROADMAP
  9.5.5; SPEC §10.1).
- `persia` (internal, `persia::internal`, not a stable API until M10): `put_blob`, `get_blob` (a stream that reads
  by the manifest it checked once) and `get_blob_range`, and `put(doc, blob)`, which logs the document only after its
  blob is durable, or a given `BlobRef` is found bound and pinned, at every WAL durability (ROADMAP 9.4.1, 9.4.2;
  SPEC §9.5, §9.6; ADR-0051). The writer's pin set keeps GC off a blob until the document referencing it is durable;
  an unknown bind outcome is retried with backoff within `bind_budget` (default 60 s).
- `persia-engine`: `Database::wal_mark` and `Database::durable_mark` return WAL positions (`WalMark`): the end of what
  is logged and of what a sync covers. An operation is durable once `durable_mark` reaches the `wal_mark` read after
  it (ROADMAP 9.4.1).
- `persia-blob`: errors `BlobIdMismatch` and `InvalidBlobRef`; `read_manifest_range` (ROADMAP 9.4.2).
- `persia-blob`: the local blob pack `<name>.persia.blobs` (`PackStore`, SPEC §9.3, ADR-0049): created lazily by the
  first blob, a sync per blob (`bind` returns only once the blob is durable), recovery that rebuilds the index by scan
  and rolls a cut bind forward, `refresh` for read-only handles, and opt-in mapped reads (`MapPermit`) (ROADMAP
  9.2.1–9.2.4); fuzz target `pack_reader` (9.2.5).
- `persia-engine`: filter relaxation, `relax.filters: "last_resort"` (ROADMAP 8.2.6; SPEC §6.2.3, §7.5, §7.6, §7.7;
  ADR-0047). The explicit opt-in plans one last level, L6 `filters` (`RelaxLevel::Filters`), after L5 (or after the
  last word level with `fallback: "none"`). Its step is L0's query with the filters of its root `bool` dropped (a
  programmatic root `bool`'s `filter`, or a compiled query's request filter: the step drops it, and since ROADMAP 8.2.14
  the compilation stores it beside its query, `Compiled::filter`); excluded clauses (`-blue`) stay excluded.
  A query that searches no word builds no such step, so browsing a category never pads it with other categories.
  A clause searches a word when it names a term, or holds one in `must` or `should` through `bool`, `boost` and
  `constant_score`. `match_all`, an empty `bool`, exclusions alone, and a wrapper of those (including
  `should: [match_all]`) do not. An empty `q`, stopwords only, and a filter-only `bool` are that case.
  It is built only when every earlier step found fewer than `min_results` hits, never to fill a page under `fill`, so
  with the default fallback, and L5 searched uncut, it runs only when fewer than `min_results` documents pass both
  the filters and the excluded clauses. The response's `level` is `filters` once built, `applied` ends with `filters`, and the new flag
  `Relaxation::filters_dropped` (`"filters_dropped": true`) is set when the step found the hits; each such hit's
  `level` is `filters`, and its explanation's `relaxed` node names the step. Superseded by ROADMAP 8.2.13 (under
  Changed): the step now drops only the request's `soft_filter` (less a filter the caller's own root holds) or, of a
  programmatic query, the root filters marked with `RelaxedQuery::with_soft_filter`; `filter` is always hard.
  `"never"` (the default) is unchanged: same plan, steps, indices and `applied`. Benchmarks
  `search_relaxed/filters/never` and `search_relaxed/filters/last_resort`.
- `persia-engine`: a request's `relax` options (ROADMAP 8.3.1, 8.3.2; SPEC §6.2.3, §7.6; ADR-0045). `RelaxOptions::from_json`
  reads `false`, `true` or an object of every `relaxation` key (`enabled`, `min_results`, `levels`, `fallback`,
  `fill`, `filters`, `budget_ms`). It is strict: unknown or repeated keys, `null`, other shapes and more than 64 KiB
  are `RelaxError::Json`. `RelaxOptions::validate` checks the ranges also when the cascade is off. The settings merge
  over the collection's one key at a time in `RelaxPlan::new`. `relax: false` runs L0 alone and states `level:
  "exact"`. `fill` is a request key like the others: pages by cursor or offset stay slices of one ranking, and a
  deeper page may build, state and count (facets) more steps. New: `RelaxOptions::MAX_JSON_LEN`, `RelaxError::Json`,
  `relax::RelaxSettings` and `RelaxPlan::settings`; cursors record the settings (under Changed).
- `persia-fuzz`: target `relax_json` (ROADMAP 8.3.1) checks that any input to `RelaxOptions::from_json` never panics
  and that accepted options validate and plan.
- `persia-engine`: L5 `fallback` (ROADMAP 8.2.5; SPEC §6.2.3, §7.6, §7.7; ADR-0044). With `fallback: "static_rank"`
  (the default), a query that still has fewer than `min_results` hits after L4 relaxes to one last step, `fallback`:
  the live documents the request's filter keeps, its excluded clauses do not match and no earlier step matched,
  ranked by the collection's static rank (the hit's score), then by recency, most recent first, whatever the
  request's sort. Recency is where the index holds a document (the memtable, then segments newest first, docids
  descending), not write time: a merge moves the documents it rewrites above segments flushed after its inputs, so it
  can reorder the whole fallback without a static rank and ties with one (a durable index order is ROADMAP 8.2.8). Without
  `ranking.static_rank`, or with weight 0, recency alone orders. Nothing is scored: FOR blocks whose largest value
  cannot rank are skipped, and by recency alone each view is read back from its end. The response is flagged:
  `Relaxation::fallback` (`"fallback": "static_rank" | "recency"`) is set when L5 found the hits; `level` is
  `fallback`, `applied` lists `fallback`, `effective` is the excluded clauses alone. New: `relax::FallbackOrder` and
  `search::Explanation::StaticRank`. Benchmarks `search_relaxed/l5/recency` and `search_relaxed/l5/static_rank`.
- `persia-engine`: term proximity (ROADMAP 7.3.5; SPEC §7.2, §7.3, §7.7; ADR-0036), **off by default** until it is
  evaluated on judged queries (ROADMAP 15.1.6). `SearchPlan::with_proximity` turns it on: a `bool` then adds, after
  its `must` clauses, `Σ λ · min(idf) · 1/d²` over its adjacent `must` words (`term` or `combined`), `d` their least
  distance in a `text` field with `positions` (one more when reversed; nothing beyond 5 apart), `λ = 1`. Pruning stays
  exact: the bonus is at most `Σ λ · min(idf)`, which every bound of the `bool` adds. Turned on, it costs time on AND
  queries over fields with positions: `search_top10/and` +22 %, `search_suite/and` +45 %, `+78 %` exhaustively
  (docs/benchmarks.md). New in `persia_engine::search`: `ProximityExplanation`, `PairExplanation`,
  `SearchPlan::with_proximity`, `SearchPlan::without_proximity` and `SearchPlan::proximity`; `Matcher::field_positions`
  is a new provided method. A `search_after` cursor records whether its plan scored proximity, and a page under the
  other setting is `RequestError::CursorProximity`.
- `persia-engine` (breaking): `Explanation::Bool` has a `proximity` field, the bonus and its pairs (`None` while
  proximity is off), and `db::Cursor` a `proximity` field (whether its plan scored the bonus).
- `persia-engine`: L4 `fuzzy` (ROADMAP 8.2.4; SPEC §7.6, ADR-0042). A query with fewer than `min_results` hits after
  L3 relaxes to one step, `fuzzy`: each term L3 would rewrite (a word's analyzed term in a `text` field that does not
  stack tokens) of at least 4 characters becomes a `fuzzy` of 50 expansions kept by collection `df`, at distance 1
  for 4 to 7 characters and 2 from 8 (Unicode scalar values of the analyzed term). Shorter words, excluded clauses,
  phrases, `field:` clauses and filters stay exact. Over `QueryLimits` it is listed as `fuzzy:cut` or
  `fuzzy:skipped`. "Did you mean": `Relaxation::corrected` lists each required one-token word no document holds with
  the term its `fuzzy` keeps first (`Zapatilas` → `zapatillas`, the index's analyzed form), and `effective` is L0's
  text with those words replaced. Benchmark `search_relaxed/l4`.
- `persia-fuzz`: target `fuzzy_automaton` (ROADMAP 8.2.4.1) checks the `fuzzy` automaton against an optimal string
  alignment table on any query and term bytes.
- `persia-engine`: L3 `prefix` (ROADMAP 8.2.3; SPEC §7.6, ADR-0040). A query with fewer than `min_results` hits relaxes
  to one step, `prefix`. Its words also match the terms they start: the last term, and every other term of at least 3
  characters (of the analyzed term), becomes a `prefix` of 50 expansions, kept by collection `df`. Excluded clauses,
  phrases, `field:` clauses, filters and the terms of a field whose analyzer stacks tokens (`edge_ngram`) stay
  exact. A programmatic query expands the `term` and `combined` leaves of its root `bool`'s `must` clauses, the
  last one holding the last term. `effective` is L0's text. Over `QueryLimits` it is listed as `prefix:cut` or
  `prefix:skipped`. A one-term programmatic query now relaxes to L3 by default. Benchmark `search_relaxed/l3`.
- `persia-engine`: `CompiledClause::kind` (`ClauseKind`: `Word`, `Phrase`, `Field`) states each clause's form in the
  user text (SPEC §7.1.1).
- `persia-engine`: `Compiled::with_filter` joins a request's filter to a compiled query as its root `bool`'s filter
  clauses (ROADMAP 8.1.17; SPEC §7.1, §7.1.1). A query that is its one required part is wrapped,
  `bool { must: [query], filter }`. `Compiled::root` returns the `bool` around the clauses. `Compiled::parts` now
  returns a one-part compilation's own part even after a filter wrapped it, by hand or through `with_filter`. Before,
  it returned the whole root, filter included, and L1 and L2 read that as the clause.
- `persia-engine`: L1 `synonyms` (ROADMAP 8.2.1; SPEC §6.3.2, §7.6, ADR-0039). The query compiler finds the runs of
  required words that are a term of the collection's `synonyms` groups, in each default field's analysis, and records
  them in `Compiled::synonyms` (`CompiledSynonym`: the clauses and their alternatives). A run covers whole words only;
  excluded clauses, phrases and `field:` clauses are not expanded. Each alternative is the other term searched as a
  quoted phrase. Alternatives come in group order, then term order, at most 50 per run, and only as many in all as
  the step could hold. A query with fewer than `min_results` hits then relaxes to one step, `synonyms`, which matches
  each run or any of its alternatives, keeps excluded clauses and filters, and reports L0's text as `effective`.
  Programmatic queries skip the level. Benchmarks `search_relaxed/l1` and `compile/plain`, `compile/synonyms`.
- `persia-engine`: an L1 step over `QueryLimits` keeps fewer alternatives instead of being skipped (ROADMAP 8.1.13;
  SPEC §7.1.3). Each run keeps its first, the longest lists cut first and none below 1. `Relaxation::applied` lists
  it as `synonyms:cut`, or `synonyms:skipped` when one each does not fit. A step is also `synonyms:cut` when the
  compilation already left alternatives out (`CompiledSynonym::cut`), even if what is left fits.
- `persia-analysis`: `SynonymMap::alternative_sources` names where each alternative was given (its group, and its
  index there). `SynonymMap::find_between` finds matches that start and end only on given boundaries.
  `Analyzer::analyze_query_counted` returns a `QueryAnalysis`: whether a stopword was removed, and how many positions
  the text took.
- `persia-engine`: L2 `drop_terms` (ROADMAP 8.2.2; SPEC §7.6, ADR-0038). A query whose terms (its required clauses)
  find fewer than `min_results` hits relaxes to `minimum_should_match` steps: 75% of the terms, 50%, then 1
  (`max(1, ⌊p · n / 100⌋)`; a count that repeats the previous one, L0's first, is not built). Any of that many terms
  match, and excluded clauses and filters stay as they are. `Relaxation::applied` lists `drop_terms:75%`,
  `drop_terms:50%` and `drop_terms:1`, with `:cut` or `:skipped` when a step is held to the limits. Which terms a step
  reports keeping is decided by importance, least important dropped first: a stopword, then a lower IDF, then a later
  position. `effective` renders the kept terms and every excluded clause in the order the user wrote them. A query of
  one term skips the level. Benchmarks `search_relaxed/l2` and `l2_every_step`.
- `persia-engine`: `CompiledClause::stopword` is set when a default field analyzes the clause to no token because its
  analyzer's stopword filter removed one (SPEC §7.1.1), as the `en`, `es`, `pt`, `fr`, `de` and `it` analyzers do.
- `persia-analysis`: `Analyzer::analyze_query_stopwords` analyzes as `analyze_query` and reports whether a stopword
  filter removed a token. `TokenFilter::removes_stopwords` (default `false`, `true` for `StopwordFilter`) marks such
  a filter.
- `persia-engine`: relaxed queries stay within `QueryLimits` (ROADMAP 8.1.8; SPEC §7.1.3, §7.6). The limits are those
  of `RelaxPlan::with_limits` (`RelaxPlan::limits`), else the ones a `Compiled` query was compiled with (its new
  `limits` field), else the defaults. Each step after L0 is checked as the query it runs, with the earlier steps it
  excludes. A step over them has its `prefix` and `fuzzy` `max_expansions` cut to what is left, the largest first and
  none below 1, those under its own `must_not` counted but not cut (`applied`: `"prefix:cut"`); one no cut fits is not
  searched and excludes nothing from later steps (`"prefix:skipped"`, `Relaxation::CUT` and `Relaxation::SKIPPED`).
  `Relaxation::level` is now the level of the last step built and not skipped, and `Relaxation::relaxed` is false when
  every step after L0 was skipped. A step, or an L0, that is invalid for another reason fails the search
  (`SearchError::Query`).
- `persia-engine`: the relaxation response metadata (ROADMAP 8.1.5; SPEC §7.6). `db::Relaxation` states `level`,
  `applied`, `original`, `effective`, `corrected` (`db::Correction`) and `truncated`, with `Relaxation::relaxed()`;
  each `RelaxedHit` states its `level`, `step` and `rank_score`. `original` and `effective` were `None` until ROADMAP
  8.1.7 (clause spans) and `corrected` was empty until ROADMAP 8.2.4.3 (did you mean); this release fills all three.
- `persia-engine`: the relaxation budget (ROADMAP 8.1.4; SPEC §7.6; ADR-0037). `budget_ms` runs from the moment L0
  finishes, on the clock given by `Execution::budget_clock` (else the deadline's, else the system clock). It is checked
  before each level and step and inside each step's search, so a step it passes is dropped whole. The response then
  holds the completed steps' hits with `Relaxation::truncated` set. L0 is never cut by it; the request's own deadline and
  token remain errors.
- `persia-engine`: relaxed hits rank by step, then by the sort, and page across steps (ROADMAP 8.1.3; SPEC §7.4,
  §7.6; ADR-0037). Every hit of a stricter step ranks above every hit of a looser one, whatever their scores; each
  keeps its step's own score. `RelaxedHit::rank_score` (`relax::rank_score`) gives one number that never increases
  down a page sorted by score. `Cursor::relaxed` (`StepCursor`: the hit's step, the cascade's last step), set by
  the cursor of a relaxed hit (`RelaxedHit::cursor`, or its inner `SearchHit::cursor`), lets `search_relaxed` page after any hit; offset and cursor pages are slices of one ranking.
  A plain search given a cursor from a later step, or a cursor whose step is after its last, is
  `RequestError::CursorStep`.
- `persia-engine`: the relaxation cascade (ROADMAP 8.1.2; SPEC §7.6; ADR-0037). `CollectionViews::search_relaxed`
  plans and searches a query, then each step of a `RelaxPlan` in turn while the hits found from the top are fewer
  than `min_results` (with `fill`, until the page is full). Each step excludes the earlier steps' matches, so a
  document appears once, at its first step and that step's score. It returns `RelaxedResults`: each `RelaxedHit` with
  its step and level, the facets over every step run, and a `Relaxation` (`level`, `applied`). When L0 already has
  `min_results` hits (with `fill`, a full page as well) it costs what planning and `search_with` cost, with a window
  of `min_results` when that is larger than the page's (`search_relaxed/*`).
- `persia-engine`: the relaxation cascade's plan (ROADMAP 8.1.1; SPEC §7.6). `persia_engine::relax::RelaxPlan` lists
  the levels a search may run, L0 (`exact`) first, each with the transform that builds its queries (its steps). It is
  built from the collection's `relaxation` settings and a query's `RelaxOptions`, which override each setting they
  give (`RelaxOptions::disabled()` is `relax: false`, L0 only). An override out of range is `RelaxError`. In this
  change only L0 built a query; L1 to L5 build theirs since ROADMAP 8.2 (the entries above).
- `persia-blob`: the blob manifest, a blob's chunk list (ROADMAP 9.1.3; SPEC §9.1.1; ADR-0034, ADR-0035).
  `BlobManifest` (`blob_id`, size, chunk size, `UploadId`, chunk CRCs) with `encode`, `decode` (corrupt input is
  `Error::Corrupt`, a newer version or flag `UnsupportedVersion` / `UnsupportedFlags`) and `encoded_len_for`, which
  gives the version-1 length for a blob; `check_blob_id` and `check_ref` check a manifest against what it was looked up
  by (SPEC §9.3, §9.4). Fuzz target `blob_manifest`.
- `persia-blob`: the streaming chunker (ROADMAP 9.1.2; SPEC §9.2; ADR-0034). `Chunker` cuts the bytes of any `Read`
  into fixed-size `Chunk`s (index, offset, bytes, CRC32C) while hashing them, and once the reader ends `summary()` gives
  the `ChunkedBlob` (`blob_id`, size, chunk count); `chunk_all` drives it with a sink. The chunks do not depend on how
  the reader delivers its bytes, and a reader that returns more bytes after its end is not read again. Chunking runs
  at 1.31 GiB/s on one core (`cargo bench -p persia-blob --bench blob`).
- `persia-blob`: the content hash and chunking parameters of the blob store (ROADMAP 9.1.1; SPEC §9.1, §9.2; ADR-0002,
  ADR-0034). `ContentHasher` and `blob_id_of` compute a `BlobId` (SHA-256, `sha2` without default features, hardware
  backends detected at runtime); `ChunkSize` (`1..=64 MiB`, default 4 MiB) gives a blob's chunk count and each chunk's
  byte range (fixed-size chunks, ADR-0034). SHA-256 measured 1.87 GiB/s on one core with SHA extensions
  (`cargo bench -p persia-blob --bench blob`, `docs/benchmarks.md`).
- `persia inspect container <file> [--id <id>]` (ROADMAP 6.6.10): read-only, without the writer lock, prints the
  active superblock (`seq`, `wal_start`, `log_end`), every frame from `wal_start` (offset, length, `frame_seq`, kind,
  whether after `log_end`) with the `seq` of each Manifest frame, and with `--id` the WAL records that put or delete
  that document id.
- `persia-engine`: `Document::encoded_id` reads a document encoding's id without its schema (SPEC §6.4.2).
- `persia-engine`: the database compacts its container (ROADMAP 6.5.8, SPEC §4.6). `Database::compact` rewrites
  the file without its dead frames, keeping the obsolete ones a reader still holds; `Database::compact_if_due` and
  every `merge_step` compact when dead bytes reach `CompactionOptions::dead_space_percent` (40) of the file and
  `min_dead_bytes` (1 MiB); `DatabaseOptions::compaction` configures it (`automatic: false` turns it off).
  `Database::create_container` creates a database in a container created on a `Vfs` path.
- `persia-engine`: merges catch up with deletes (ROADMAP 6.5.9, SPEC §8.5). Documents deleted from a merge's inputs
  while it ran are deleted from the merged segment (its first sidecar) instead of the merge being discarded, so
  steady deletes no longer make the segment count grow. `MergeOutcome::Committed` has a `reapplied` count,
  `MergeStats` a `caught_up` count, and `merge::MergedSegment::docid_map` returns where each input document went
  (`merge::DocidMap`).
- `persia-engine`: `Database::compaction_stats` (`CompactionStats`) counts compactions and failures. A compaction
  `merge_step` starts on its own and that fails before its rename (without poisoning) is counted there and does not
  fail the step. `persia-storage`: `Relocation::wal_start` gives a compaction's manifest builder the `wal_start` the
  container decided, and `Container::is_poisoned` tells whether a failed write stopped the handle.
- `persia-format`: `widen::usize_from_u32` and `widen::u64_from_usize`, the lossless widenings `From` lacks, with
  a compile-time check that pointers are 32 or 64 bits. `persia-format`, `persia-storage` and `persia-engine` deny
  `clippy::as_conversions` outside tests: every numeric conversion is `From`, a `widen` helper, `try_from`, a
  same-width `cast_signed`/`cast_unsigned`, or an `as` with an annotated reason (intended truncation to low bits,
  int-to-float, a `repr(u8)` discriminant) (ROADMAP 0.6.5).
- `persia-engine`: `segment::scored_length(len)`, the length a field of `len` tokens is scored with (its norm,
  decoded; SPEC §5.3.4), as an explanation reports it. The differential suite checks it against the reference
  model's own statement of the rounding (ROADMAP 7.8.5).
- `persia-storage`: `Container::is_mapped` and `Container::mapping_failures` report a fallback from mapped reads to
  `pread` (ROADMAP 0.6.7).
- `persia-engine`: `Database::merge_stats` counts merges committed, discarded (an input changed meanwhile), failed
  and cancelled since open (`db::MergeStats`, ROADMAP 6.5.11).
- `persia-engine`: `Database::space_usage` reports a database file's live and dead bytes (SPEC §4.6, ROADMAP
  6.5.10); compaction reclaims the dead ones (`Database::compact`, ROADMAP 6.5.8).
- `persia-engine`: views of a collection search share a threshold merged over the views finished so far, once those
  are a prefix of the view order (ROADMAP 7.6.4, SPEC §7.3): on `Threads::Current` each view prunes from the `k`-th
  best of every earlier hit, as a single sequential search would, instead of the best single earlier view's.
- `persia-engine`: `SearchPlan::explain_all(view, docids)` explains many documents of a view in one pass (ROADMAP
  7.7.2, SPEC §7.7): the tree is built once and advanced in docid order, each `bool` selecting its filters once. A
  search with `explain: true` explains its page that way, one pass per view holding hits, and reads the deadline and
  the token before each view instead of before each hit.
- `persia-engine`: a deadline or a cancellation now also stops a search between two matches (ROADMAP 7.6.3, SPEC
  §7.3). The readers a collection search opens on a view (postings lists, term streams, column scans, column
  readers, live-document scans) share one count and read them every 1024 steps. So a phrase whose terms never line
  up, a conjunction or a pruning disjunction that skips, a filter scan, a facet count, a column sort and explaining
  a hit stop too. Explain selected a `bool`'s filters once more per view until ROADMAP 7.7.3 (under Changed). Not
  interrupted: one block decode, set operations on bitmaps, the memtable's copy of a field's terms or column keys,
  and reading the page's documents. `Execution::terms(&views)` gives the terms for
  `SearchPlan::with_terms` under the same deadline and token, so planning a `prefix` or `fuzzy` returns
  `SearchError::Interrupted`.
- `persia-engine`: per-hit score breakdowns (ROADMAP 7.7.1, SPEC §7.7). `SearchRequest::explain` makes each hit of
  the page return `SearchHit::explanation`, a `search::Explanation` tree; `SearchPlan::explain(view, docid)` explains
  one document. A word gives its `idf`, `k1`, `tf~` and, per field holding it, the term, frequency, norm byte, length,
  factor and contribution; a phrase its frequency; a `bool` its `must` clauses and the `should` clauses that matched;
  a `boost` its factor; a `constant_score` its score. The explanation's score is the hit's, bit for bit. A deadline or
  a cancellation is read before each hit is explained.
  `score::TermScorer::factor` returns a field's length-normalization factor for a norm byte.
- `persia-engine`: a collection search runs its views in parallel (ROADMAP 7.6.1, SPEC §7.3). `CollectionViews::top_k`
  and `search` run on rayon's global pool (or, called from a thread of another rayon pool, on that pool);
  `top_k_with` and `search_with` take a `db::Execution` with the pruning, the threads (`Threads::Current`,
  `Threads::Global`, or `Threads::Pool(SearchPool::new(n)?)`), a deadline and a `CancelToken` (ROADMAP 7.6.2). Hits,
  scores and facet counts are the same on any thread. On a pool, whether a search over a corrupt segment fails can
  depend on the timing: pruning may skip a corrupt block unread, by a threshold from another view. A cancelled or
  expired search returns `search::ExecError::Interrupted` (from `top_k_with`) or `RequestError::Interrupted` (from
  `search_with`) and no hits; it is checked before the search, as each view's collector starts, every 256 matches,
  before each facet of a view, and before the page's documents are read.
- `persia-engine`: `prefix` and `fuzzy` queries run (ROADMAP 7.4.12, SPEC §7.1). `SearchPlan::with_terms` expands
  each over the terms of the views it will run on (`search::TermSource`: a view, or `db::CollectionViews`), once, so
  every view scores the same terms. The prefix and the fuzzy term are raw bytes: the field analyzer is not run
  (`Run` does not match indexed `running`). A `fuzzy` takes the terms within its distance (optimal string alignment
  over characters: a swap of two adjacent characters is one edit). At most `max_expansions` terms are kept, the
  highest collection `df` first, then byte order. Every kept term scores with that largest `df` (one shared `idf`);
  a `fuzzy` term is then multiplied by `(distance + 1 − d) / (distance + 1)`. The scores add in byte order.
  `SearchPlan::new` still cannot expand and returns `SearchError::NeedsTerms` (was `SearchError::Unsupported`).
  An empty prefix or a distance other than 1 or 2 is `SearchError::Query`; an unreadable term dictionary is the new
  `SearchError::Read`.
- `persia-engine`: faster disjunctions with many clauses (ROADMAP 7.4.7): an OR of 50 terms takes 24 ms instead of
  55 ms on `search_top10/or50` (block-max WAND), with the same hits.
- `persia-engine`: search requests over a collection (ROADMAP 7.5, SPEC §7.4, §7.5, §7.5.1).
  `db::CollectionViews::search` takes a `SearchPlan` and a `db::SearchRequest` and returns `db::SearchResults`.
  - **Sort.** A `search::Sort` is the score or up to 16 `SortKey`s, each the score or a `keyword`, `i64`, `f64`,
    `datetime` or `bool` field, ascending or descending, missing values `Last` (the default) or `First`. A
    multi-valued keyword sorts by its smallest value ascending and its largest descending. Ties go by segment order,
    the memtable last, then docid.
  - **Pages.** A page is `offset` and `limit` (default 20), with `offset + limit` at most `MAX_WINDOW` (10 000). A
    `db::Cursor` from `SearchHit::cursor` starts the next page after a hit. It records the snapshot
    commit (`CursorOrigin::seq`), the collection and the memtable view version; a search on another
    one returns `RequestError::CursorView` instead of skipping or repeating a tied hit.
  - **Facets.** A `search::FacetRequest` counts the values of a `keyword` field with `facet: true` over every match,
    exactly. It returns the `size` most frequent values (1 to 1 000, default 10), then ascending bytes. A request has
    at most 16 facets (`MAX_FACETS`).
  - **Hits.** Each hit carries its location, score, sort values and document (id, blob reference, stored fields),
    projected by `search::Projection` (`All`, `None`, or named stored or extra fields).
  - **Errors and pruning.** Bad requests are `search::RequestError`s. Pruning still applies to a plain score sort
    without facets; every other request visits every match.
  - **Views.** `view::SearchView` gains `keys` and `keywords`, per-document readers of a column's keys and of a
    keyword field's ordinals (`view::KeyReader`, `view::KeywordReader`). `NumericColumn::into_keys` and
    `KeywordColumn::into_ords` own their column, and `Document::retain` drops fields.
  - **Benchmarks.** New `search_request` benchmarks.
- `persia-engine`: `bool` filters execute (ROADMAP 7.4.5, SPEC §7.1.2, §7.3). `SearchPlan::new` no longer rejects a
  `BoolQuery::filter`. It checks each filter against the schema (`Filter::validate`, size limits aside). Each view then
  evaluates the filters to a roaring bitmap of its live documents before any document is scored: `term` and
  `terms` on a `keyword` field from the postings, on other fields and for `range` from the column's order-preserving
  keys, `exists` from which documents have a value, `not` as the complement. Filters score 0 and leave scores
  unchanged; with a filter, `should` clauses are optional. A threshold still reaches a `bool`'s one `must` clause and,
  when there is no `must`, its `should` clauses (a filter scores 0). `should` beside `must` stays exhaustive.
  Pruned and exhaustive top-k stay identical. A `doc_count` above `2^31` is rejected before a filter builds the
  `0..doc_count` range. New `search_top10_filtered` benchmarks.
- `persia-engine`: term enumeration and column access on every search view (ROADMAP 6.1.5). `view::SearchView`
  gains `terms` (a field's terms between two bounds that an `fst::Automaton` accepts, in byte order, each with its
  `df`, as a `view::TermEnum`), `deleted`, `present` (the documents with a value in a field), `trues` (the documents
  whose `bool` field is true) and `column_keys` (each document's order-preserving key in an `i64`, `f64`, `datetime`
  or `bool` field). The memtable keeps its column values as it indexes, and lists the same terms and values as the
  segment its live documents flush to. `Segment` gains `present`, `trues` and `column_keys`; `NumericColumn` and
  `BoolColumn` gain `present`.
- `persia-engine`: search over a whole collection (ROADMAP 7.4.6, SPEC §7.3, §8.3). `db::CollectionSnapshot::views`
  gives a memtable view's `db::CollectionViews`: each segment without its tombstoned documents nor the copies of ids
  the memtable has a put or a delete of (not tombstoned until the commit that flushes it), then the memtable as one
  more segment. `CollectionViews::top_k` returns `db::CollectionHit`s (a `Located` and a score) by score, then segment
  order with the memtable last, then docid; each view starts from the threshold of the hits kept, and pruned and
  exhaustive results stay identical. `memtable::MemtableView::ids_first_named_after` lists the ids a view's
  operations first name.
- Roadmap only: TypeScript network client `@persiadb/client` (14.5, v1.0); term proximity (7.3.5), typo and exactness ranking (8.2.7), and a configurable tie-break (7.4.11); an nDCG@10 CI gate (7.8.4); ranking rules (M32, v1.1, with a v1.2 BM25+/BM25L leaf); search features (M33, v1.1); backup, export, and zero-result analytics (M34, v1.2); a read-only WASM build (16.6) for Persia Studio. M0–M15 stay the MVP. The progress percentage still counts only those leaves.
- `persia-engine`: top-k pruning with `MaxScore` and block-max WAND (ROADMAP 7.4.4, SPEC §7.3).
  `SearchPlan::top_k` now prunes with block-max WAND by default; `SearchPlan::top_k_with` and `matcher_with` take a
  `search::Pruning` (`Exhaustive`, `MaxScore`, `BlockMaxWand`). Every strategy returns the same hits as exhaustive
  evaluation, scores bit for bit: bounds are summed in query order, as scores are, so they hold exactly. `Matcher`
  gains `max_score`, `block_bound` and `set_min_competitive`; `TopK::threshold` gives the score a hit must beat, and
  `search::collect` passes it down. `view::PostingsIterator::term_bound` gives a list's `max_tf` and `min_norm`.
- `persia-engine`: query execution over a segment or the memtable (ROADMAP 7.4.1–7.4.3, SPEC §7.2, §7.3).
  `search::SearchPlan::new` builds a query's scorers once from the collection statistics; `SearchPlan::matcher`
  gives a `search::Matcher` per view: `term` and `combined` postings, AND (leapfrogging from the cheapest clause),
  OR, NOT, `should` beside `must`, `boost`, `constant_score` and `match_all`, all skipping with `advance`; `phrase`
  checks positions on the documents holding every term and scores the phrase frequency (its `idf` is the sum of its
  terms', as Lucene; a one-term phrase scores as a `term`). A `bool` adds its clauses' scores in query order.
  `search::TopK` keeps the best `k` hits by score descending, then docid ascending (`SearchPlan::top_k`). `prefix`,
  `fuzzy` and `bool` filters returned `SearchError::Unsupported` until ROADMAP 6.1.5 and 7.4.5; a phrase on a field
  without positions, decreasing phrase positions and an out-of-range boost or constant score are `SearchError::Query`. Checked
  differentially against a reference evaluator (`tests/reference/search.rs`).
- `persia-engine`: collection statistics and BM25F scoring (ROADMAP 7.2, 7.3, SPEC §7.2). `stats::StatisticsProvider`
  gives `N`, `df` and field totals (`avglen`); `SegmentStatistics` sums a snapshot's segments once
  (`CollectionSnapshot::statistics`, deleted documents counted until a merge drops them) and caches `df`;
  `SearchStatistics` adds a memtable view's live documents (`CollectionSnapshot::search_statistics`).
  `score::TermScorer` scores a `term` or `combined` query word per document from its frequency and norm byte in each
  field, with per-field weights, `k1` and `b` (a `combined` saturates with the weighted mean of its fields' `k1`; a
  `keyword` term scores its `idf`). Given a term's or a block's `max_tf` and `min_norm` it gives an exact upper
  bound for WAND. A match whose weight is tiny enough can score `0.0`; `TermScorer::matches` reports the hit, and
  a positive score is not how a match is detected. `score::static_rank` is the `log1p`/`linear` static rank
  contribution. Checked differentially against a reference scorer (`tests/reference`) within `1e-9` of the word's
  largest score.
- `persia-engine`: queries (ROADMAP 7.1, SPEC §7.1). `query::Query`, the programmatic AST (term, combined, phrase,
  prefix, fuzzy, bool, boost, constant score, match all), checked against a schema with `Query::validate`.
  `QueryCompiler::compile` turns user text into a query and never fails: default AND, `"phrases"`, `-` exclusion and
  `field:`, analyzed per field over `DefaultFields` (`"title^3"`); syntax that does not parse is plain text.
  `Filter::from_json` parses and validates the filter DSL (`term`, `terms`, `range`, `exists`, `and`, `or`, `not`).
  `QueryLimits` bounds terms, clauses, expansions, depth and text length, with explicit `QueryError`s (user text is cut
  instead, `Compiled::truncated`). A text cut stops at a clause boundary, so it does not keep a split word or a phrase
  that lost its closing quote. A single clause fits `max_depth` 1; the clause budget still counts a root bool.
  `DefaultFields` carries the schema it was built for (debug builds reject another schema's field ids). An empty range
  is rejected. An integer filter value that is not an `i64` reports a fraction or exponent, or a number out of `i64`
  range. Fuzz targets `query_text` and `filter_json`. Relaxed queries are held to these limits by ROADMAP
  8.1.8 (above).
- Roadmap: M31 Persia Studio (target v1.1), a read-only browser inspector. The core is a WASM build shared with the TypeScript SDK work (M16). M0–M15 stay the MVP. The progress percentage still counts only those leaves.
- `persia-engine`: a commit that deletes a segment's last live document removes the segment from the manifest
  instead of writing a sidecar that deletes every document (ROADMAP 6.4.6, SPEC §8.3, ADR-0030 item 8); the segment
  and its sidecar become obsolete objects. Golden database `emptied.persia`.
- `persia-engine`: `Database::evolve_collection` and `drop_collection` (ROADMAP 6.3.10, SPEC §8.2.1, §8.7.2). Both
  commit at once and flush every memtable in that commit, so no WAL record of an earlier schema or of a dropped
  collection is replayed; an evolved collection's segments are reopened with its new schema (`Segment::reopen`), and
  a dropped one's segments and sidecars become obsolete objects. `DatabaseError::Evolution`.
- `persia-engine`: the open sequence and read-only opens (ROADMAP 6.6, SPEC §8.4, §8.6, ADR-0033). A read-write open
  now flushes a replayed memtable that reaches its size threshold or runs out of docids, instead of failing the open.
  `db::ReadOnlyDatabase` opens a database beside its writer (no lock, no writes) at the snapshot it finds, and
  `verify` checks it whole: every segment's bytes, one live copy per id, the bytes after the last commit
  (`VerifyReport`, `Tail`; `DatabaseError::LiveTwice`, `CorruptTail`). `persia-storage`: `Recovery::stale_tail`.
- `persia-cli`: `persia verify <path>` checks a database read-only, also while its writer has it open. Every
  `persia` command exits with status 3 when it fails on corrupt stored bytes (`verify`, `inspect segment --verify`),
  4 when the file is not a Persia container, 1 on any other failure and 2 on a usage error.
- `persia-engine`: background merges (ROADMAP 6.5.3–6.5.5, SPEC §8.5, ADR-0032). `Database::merge_step`,
  `finish_merges`, `cancel_merges` and `merges_running` run the merge policy over every collection on a pool of
  `MergeOptions::threads` workers (default 1; 0 merges inline), which verify each merged segment before the writer
  commits it as a merge commit; a merge whose inputs lost documents meanwhile is discarded and replanned, a failed one
  is not retried until reopen. `MergeOutcome`. `DatabaseOptions::merge`; `DatabaseError::MergeThread`;
  `MergeError::Verify`, `Cancelled`, `Internal`; `merge::merge_until` (cancellable merge). Obsolete segments and
  sidecars are tracked until no reader holds them: `Database::obsolete`, `take_unreferenced`, `ObsoleteObject`,
  `ObsoleteKind`.
- `persia-engine`: tiered merge policy (ROADMAP 6.5.1, SPEC §8.5, ADR-0031). `merge::MergePolicy::plan` turns a
  collection's manifest entries into disjoint `MergePlan`s: drops of fully deleted segments, tier merges of the
  smallest segments of a size tier, and rewrites of segments with more than 20% deleted. Knobs `merge.*` (SPEC §14).
- `persia-engine`: segment merger (ROADMAP 6.5.2, SPEC §5.5, ADR-0031). `merge::merge` copies the live documents of
  several segments (postings, positions, columns, rows, ids, blob refs; docids remapped, nothing analyzed again) into a
  `MergedSegment`, whose `write` gives the segment a flush of the same documents would. `MergeSource`, `MergeError`
  (`DuplicateLiveId`, `SchemaMismatch`, `Unsupported`, `Corrupt`, `Read`, `Build`).
  Bench `segment_merge`; the `segment` fuzz target also merges what it opens.
- `persia-engine`: upserts and deletes across segments (ROADMAP 6.4, SPEC §8.3, ADR-0030). A flush commit tombstones
  every live copy, in every committed segment, of each id its memtables touched, by writing the next version of each
  affected segment's tombstone sidecar (`tombstone::TombstoneSidecar`, checked to keep every earlier deletion before
  it is committed). `delete` of a committed document now works, and replacing one hides the older copy; opening a
  database decodes and checks each sidecar. `CollectionSnapshot::lookup` (memtable first, then segments newest
  first, deleted documents left out), `get`, `segment_views` and `tombstones`; `Located`. Removed
  `DatabaseError::NeedsTombstones`; added `DatabaseError::ReadSegment`, `Sidecar`, `SidecarMismatch`. Fuzz target
  `tombstone_sidecar`; golden database `tombstones.persia`. Benches `commit_upserts` and `commit_inserts_{4,64}_segments`
  (internal snapshot in `docs/benchmarks.md`).
- `persia-engine`: the local write path (ROADMAP 6.3, SPEC §4.5, §8.2, §8.4, ADR-0029). `db::Database` creates or
  opens a database on a container, creates collections, and takes `put`, `put_batch` and `delete` with a
  `Durability`. `commit()` flushes every memtable into a `Segment` frame and commits a manifest naming them; `tick()`
  applies `CommitPolicy` (memtable size, 10 s idle, `commit_interval` 60 s from a memtable's first unflushed write;
  `MemtableState`) with an injected `Clock`; every flush commit flushes all collections. After each commit
  a `Snapshot` (segments plus a read handle on each memtable) is published atomically; `DatabaseReader` loads it from
  any thread. Opening checks the manifest against the superblock and every frame location (`Manifest::check_layout`,
  `Layout`), opens the segments and replays the WAL; `open_container` takes a container opened with
  `Repair::Quarantine`. `ContainerObjects` presents the committed manifest, segments, sidecars and WAL chunks as a
  read-only `Storage` under the remote layout's keys. `Memtable::put_logged`/`delete_logged` stage an operation, log
  it, then publish it, so a rejected operation is never logged (6.3.9); `Memtable::reader` gives a `MemtableReader`.
  Fuzz target `database_open`; bench `database` (internal snapshot in `docs/benchmarks.md`).
- `persia-format`: `Corruption::WrongFrame`, for a manifest location that names a frame of another kind or length.
- `persia-engine`: the write-ahead log (ROADMAP 6.2, SPEC §8.2.1, ADR-0028). `WalWriter` encodes `put` and `delete`
  records into chunks (`WalChunk` frames of the container), with per-call `Durability` (`Buffered`, `Async`, `Fsync`,
  the default): one sync covers every record written since the last (group commit), chunks rotate at 1 MiB, and a
  failed write or sync poisons the writer. It tracks `wal_start`, the oldest chunk holding a record of a collection not
  flushed since. `replay_container` (or `Replay`, chunk by chunk) applies the chunks from `wal_start` to the
  collections' memtables; replay is idempotent, and an invalid chunk or record fails it. Fuzz target `wal_replay`.
- `persia-engine`: the memtable (ROADMAP 6.1, SPEC §8.2–§8.4). `Memtable` indexes `put`s and `delete`s in memory
  with the segment builder's analysis, so it has the terms, positions and norms of the segment it will flush to. An
  upsert replaces the earlier version inside the memtable; a delete is recorded even for an id the memtable lacks
  (`IdState::Deleted`). `Memtable::view` gives a `MemtableView`: one writer, any number of readers, each view seeing
  exactly the writes before it (MVCC), never holding the lock across a search. `FlushPolicy` is the size/idle trigger
  (64 MiB / 10 s, SPEC §8.2) as a pure function of the size, the last write and an injected `now`. Bench:
  `memtable/put` 78.9 K documents/s, `memtable/postings_freq` 45.4 M postings/s (docs/benchmarks.md).
- `persia-engine`: the `view` module's `PostingsIterator` and `SearchView` traits (ROADMAP 6.1.2): postings, norms,
  field statistics, documents and id lookup over a `SegmentView` (a segment and its tombstones) or a `MemtableView`;
  norms come through a `NormReader` (a segment's `NormsCursor`, or the memtable's norms copied once per view),
  deleted documents left out, so the query engine treats the memtable as one more segment. `FieldStats` is `Default`.
- `persia-format`: `postings::block_len` and `postings::tail_len` give the length of a postings block's encoding
  without encoding it, and `BlockWriter::drain_output_into` moves the encoded blocks into a `Writer` without
  allocating a buffer per call (ROADMAP 5.1.7).
- `persia-engine`: `BlockCache` and `Segment::open_with_cache` (ROADMAP 5.3.11, SPEC §10.6). A segment reads every
  block-framed section through an LRU cache of decoded blocks, bounded in bytes, which several segments may share
  (`BlockCache::DEFAULT_CAPACITY`, 8 MiB, for all the segments opened with `Segment::open`, ROADMAP 5.3.15). Term
  lookups, posting lists and document fetches no longer decode and re-check the CRC of a block another reader
  decoded; `BlockCache::stats` reports hits and misses. A dropped segment's blocks leave the cache. When blocks are
  re-read (docs/benchmarks.md, rows measured together), `segment_read` runs postings with frequencies 6.4x, `advance` 4.4x, document fetches 2.6x and term lookups
  1.3x faster, and `segment_records/id_of_1000` 5.8x; positions 13.5x, together with the per-document decoding of
  ROADMAP 5.3.13 (the benchmark does not separate the two). The record cache it replaces kept 8 blocks per segment.
- `persia-format`: `BlockReader::validated` and `BlockReader::reopen` (ROADMAP 5.3.10): a reader keeps what `open`
  validated (a `Copy` `ValidatedTable`) and rebuilds the reader of the same, immutable section bytes in O(1), without
  checking the table CRC and block ends again (blocks are still checked when decoded, so other bytes cannot cause a
  panic). `Segment::open` validates every block table once; lookups no longer cost a pass over the table (record
  lookups in a 50k-document segment of 1 KiB blocks: 2x faster, bench `segment_records/id_of_1000`).
- `persia` CLI: `persia inspect segment <file> --schema <schema.json> [--verify]` prints a segment's footer, its
  sections with their sizes (on disk, uncompressed, blocks) and per-field statistics, and with `--verify` runs
  `Segment::verify` and fails if the segment is corrupt (see its entry for what it checks and its memory cost; ROADMAP
  5.4.2). `persia dump segment <file> --schema <schema.json> --field <f> [--term <t>]` lists a field's terms with
  `df`, `ttf` and `max_tf`, or one term's postings block by block: docid, id, frequency and positions (ROADMAP 5.4.3). The CLI now depends on `persia-engine` and `persia-format` (ADR-0020, amended).
- `persia-engine`: `Segment::verify` (ROADMAP 5.4.1) reads a whole segment and checks what no lookup can: every block
  and raw CRC; each term's `df`, `ttf`, `max_tf` and `min_norm` against its list and each Skip entry's bounds against
  its block; the `skip_off` chain and the end of the Skip section; minimal bit widths and FOR minimums; norms and field
  statistics against the term frequencies; keyword columns against the postings; stored values against the columns;
  the `IdList`, `IdMap`, `BlobRefs` and `DocStore` against each other; `min_id`/`max_id`; sections that hold nothing;
  and column values no document can hold (a NaN, infinite or `-0.0` `f64`, a `datetime` out of range, ROADMAP 5.4.4).
  Not checked: stored `text` values against the postings (that needs re-analysis). It decodes every block; it reads
  numeric keys from their FOR blocks as it checks them, and decodes each keyword column's starts and ords once (8
  bytes per document and per ord), so its memory grows with the segment size times the number of keyword fields.
  `Segment::sections` lists the section table with each block-framed section's stream size.
- `persia-engine`: the segment reader (SPEC §5, ROADMAP 5.3). `Segment::open` checks the footer, section table, padding,
  section presence, every block table and raw CRC, and the schema hash at the field count the segment records, so a
  segment written before fields were added opens with the evolved schema. `Segment::terms` gives a `TermIndex` (term
  lookup, `range`, `prefix` and automaton `search` enumeration); `Postings` iterates a term's documents with
  `next`, `advance` (skipping blocks through the Skip entries), `freq`, `positions`, `block_max` and
  `shallow_advance` (block-max WAND), and leaves out deleted documents when given the segment's `Tombstones`
  (`Segment::tombstones`, then `Postings::with_tombstones`). `norms`, `numeric_column`, `bool_column` and
  `keyword_column` are typed doc-value readers. `docid_of` finds a docid through the `IdMap` FST; `document`,
  `document_by_id`, `id_of` and `blob_ref` read records through a small block cache. Corrupt bytes are a `ReadError`, never a panic.
- `persia-engine`: segments (SPEC §5, ADR-0027). `SegmentBuilder` indexes documents in memory (interned terms, one
  posting log per field, columns, `DocStore` rows and ids; `size_in_bytes` for flush thresholds) and `SegmentWriter`
  writes a deterministic segment: term dictionary (FST), term info, postings, frequencies, skip entries, positions,
  norms, columns, `DocStore`, `IdMap`, `IdList`, `BlobRefs` and the footer. A Criterion benchmark (`segment`).
- `persia-analysis`: `TokenStream::size_in_bytes`, the heap bytes a stream keeps between uses (for memory accounting).
- `persia-analysis`: allocation-free analysis for every built-in analyzer once its `TokenStream` has grown: `Scratch`
  buffers lent by `TokenStream::rewrite_with_scratch`, and `Stemmer::stem_into`, which the built-in stemmers implement
  in them (its default goes through `stem`). A counting-allocator test checks it (ADR-0026). Still allocating: tokens
  longer than 1020 bytes (their strings are not kept), tokens holding `Σ` (lowercased with `str::to_lowercase`), long
  runs of combining marks (buffered by the normalization iterators), and char filters.
- `persia-analysis`: built-in `fr`, `de` and `it` analyzers at version 1 (SPEC §6.3.3): `ElisionFilter` (`FRENCH_ELISIONS`, `ITALIAN_ELISIONS`), `FrenchStemmer`, `GermanStemmer`
  and `ItalianStemmer` (Snowball 3.1.1, checked against the full Snowball vocabularies; French and Italian remove
  elisions such as `l'` and `nell'`) and `FRENCH_STOPWORDS`, `GERMAN_STOPWORDS`, `ITALIAN_STOPWORDS`. Schemas may name them.
- `persia-analysis`: `FoldingFilter` skips the allocation for non-ASCII tokens with nothing to fold (a pre-scan, about
  3× faster on such text, same output).
- `persia-analysis`: a Criterion benchmark of every built-in analyzer and of folding (tokens per second, baselines in
  `docs/benchmarks.md`), and an `analyzers` fuzz target over the built-ins and char filters.
- `persia-engine`: a stored schema naming an analyzer version this build lacks (written by a newer build, e.g.
  `es@2`) is `ManifestError::UnsupportedAnalyzer` (`SchemaError::UnsupportedAnalyzer`), not corruption (SPEC §6.2.2).
- `persia-analysis`: a Unicode version bump gives a new version to exactly the built-in analyzers whose output it
  changes, found by fingerprints of their output over every Unicode scalar value; superseded versions keep working
  (SPEC §6.3.1, ADR-0025).
- `persia-analysis`: char filters (`CharFilter`, `CharFilterOutput`, `AnalyzerBuilder::char_filter`; SPEC §6.3.1). A
  filter keeps or replaces pieces of the value, and the analyzer maps token spans back to the original value, so
  highlighting with them works whatever the filters did.
- Roadmap: post-MVP milestones M16–M30 (v1.1 through v3.0). M0–M15 stay the MVP and v1.0. The progress percentage and burn-up still count only those leaves.
- Docs: the first embedded binding release follows the v1.0 tag (M15, then M16). ROADMAP 10.5.2's `v0.1.0-alpha` tag stays the core's notice that the format is unstable.
- Website: `llms.txt` lists every documentation page for agents, and each HTML page links to it. `llms-full.txt` is those pages in Markdown. URLs include the `/persiaDB/` base.
- Website: looping hero video on the landing page, with a pause control. Visitors who prefer reduced motion, and browsers without JavaScript, see the poster still.
- `persia-analysis`: analyzers (SPEC §6.3). `Analyzer::builder` chains char filters, a tokenizer and token filters. `analyze` gives index-time tokens and
  `analyze_query` query-time tokens, without filters that stack tokens such as edge n-grams (§6.3.4), and
  `SynonymMap::analyzed` analyzes synonym terms the same way. The built-ins `standard`, `keyword`, `whitespace`,
  `en`, `es` and `pt` at version 1 (`builtin_analyzer`, `BUILTIN_ANALYZERS`; chains in
  §6.3.3), and `AnalyzerRegistry` to look analyzers up by name and version. `ApostropheFilter` maps `‘` and `’` to
  `'` for the English stemmer.
- `persia-engine`: an `analyzer` given without a version binds to the field's current version on schema evolution
  (SPEC §6.2.4); `AnalyzerRef::is_pinned` tells whether a definition named the version.
- `persia-analysis`: tokenizers (SPEC §6.3.1). `Token` carries its text, byte span and position; `StandardTokenizer`
  splits at Unicode word boundaries (UAX #29: numbers, apostrophes, emails and URLs as specified, one token per
  character for Han, Hiragana and Thai), `WhitespaceTokenizer` at Unicode white space, and `KeywordTokenizer` keeps
  the whole value. `TokenLengthGuard` truncates (default) or drops tokens longer than a limit (255 bytes by default).
- `persia-analysis`: token filters (SPEC §6.3.2) behind a `TokenFilter` trait: `NfkcFilter`, `LowercaseFilter`
  (Unicode default mapping, no Turkish tailoring), `FoldingFilter` (accents and diacritics, with a preserved set such
  as `ñ`), `StopwordFilter` with embedded English, Spanish and Portuguese lists, and `EdgeNgramFilter` for prefix
  indexing. `SynonymMap` finds the longest synonym terms in an analyzed query and lists their alternatives (§7.6 L1).
- `persia-analysis`: stemmers (SPEC §6.3.2) behind a `Stemmer` trait: `EnglishStemmer` (Porter2), `SpanishStemmer` and
  `PortugueseStemmer`, the Snowball 3 algorithms checked against the full Snowball test vocabularies, and
  `StemmerFilter` to stem a token stream, removing tokens whose stem is empty.
- `persia-engine`: the manifest (`manifest::Manifest`, SPEC §8.7; ADR-0024): per collection its schema and live
  segments with their tombstone sidecars, plus `seq`, `fence_token` and `wal_start`. A checksummed, versioned binary
  encoding (`encode`/`decode`, corrupt input is an error naming the offset) and `ManifestHash`. Commits are planned
  as diffs (`ManifestDiff`): `apply` checks the transition (no fence, WAL or tombstone regression, schema changes
  only through evolution, fresh segment ids) and `diff` recovers the diff between two manifests.
- `persia-engine`: documents (`document::Document`, SPEC §6.4; ADR-0023). Values per field type (strings or lists of
  strings for `text`/`keyword`, one value for numerics, `bool` and `datetime`, any JSON for `stored`), validation
  against a schema with precise errors (field and list index), and limits (id, keyword length, field and value counts, nesting,
  size). JSON input rejects duplicate keys; `datetime` takes integer microseconds or RFC 3339 and is written as RFC
  3339 UTC. Non-strict collections keep unknown keys as extra stored fields. `f64` values are finite and `-0.0` is
  stored as `0.0`, so range filters never miss zero.
- `persia-engine`: collection schemas (`schema::CollectionSchema`, SPEC §6.2; ADR-0022). Field types and per-type options
  (analyzer, boost, positions, `k1`, `b`, facet, stored), ranking (`static_rank`) and relaxation defaults, and synonyms.
  The JSON definition is parsed strictly: unknown or duplicate keys and options foreign to a field's type are errors.
  Names, limits and ranges are validated. A definition may give explicit field ids; missing ones are assigned in byte
  order of the field names, and evolution keeps existing ids and gives added fields the next ones. A schema hash (XXH3-128 of a canonical
  encoding of what is indexed) ignores query-time settings. Evolution accepts added fields and rejects changes to a
  field's type, analyzer, positions, facet or stored flag.
- Website: homepage title no longer repeats the site name; share image, JSON-LD, edit links, and last-updated dates; distinct titles for the feature, roadmap, and architecture pairs; longer meta descriptions.
- Development environment: `docker-compose.dev.yml` runs MinIO (the community `pgsty/minio` build), fake-gcs-server and Azurite on localhost, every image pinned by digest; `just dev-up` / `just dev-down`. CI checks the pins resolve.
- Design for embedded Go and TypeScript SDKs (ADR-0018, `docs/sdk/`). Nothing is implemented. Go links a future C ABI with cgo; TypeScript's first package is an N-API addon, with WASM for the browser and edge deferred. The network clients in SPEC §13.2 are unchanged.
- Workspace skeleton (stub crates).
- Apache-2.0 license.
- Project website under `website/` (Astro Starlight), for GitHub Pages at `https://tomiok.github.io/persiaDB/`.
- Website: a Getting started page (what works today versus the illustrative `Db` API) and a For AI agents page. `llms.txt` and `llms-full.txt` follow the llms.txt convention and are linked from the README and the site footer.
- `persia-format`: read-only memory mapping of immutable file ranges (`MmapFile`) and `ByteSource`, one buffer type for
  mapped, heap and cached remote bytes that keeps error offsets absolute (SPEC §4.7; ADR-0010).
- `persia-format`: `FrameEncoder` streams a frame whose payload is too large to buffer (declared length, incremental
  CRC, length verified on finish), and `FrameHeader` parses a frame's 24-byte header so range readers can size reads
  (SPEC §4.4).
- `persia-format`: `BlobId` (SHA-256, lowercase hex text form) and `BlobRef { blob_id, size, mime, chunk_size, user_meta }`
  with validated limits and a canonical binary encoding (SPEC §9.1; ADR-0011).
- `persia-storage`: the `Storage` trait with validated `Key`/`KeyPrefix`, `ObjectMeta`, `PutOutcome`, `Capabilities`,
  an error taxonomy (`ErrorKind`: not found, conflict, transient, corrupt, I/O, invalid input, unsupported), length-checked
  ranged reads returning `ByteSource` (`ByteSource::for_range`), and a retry policy for transient errors (exponential
  backoff with full jitter, injectable clock) (SPEC §10.1).
- `persia-storage`: `MemoryStorage`, the in-memory backend with atomic `put_if_absent`, and `FaultyStorage`, a wrapper
  that injects errors, latency, torn and dropped writes, lost responses and crashes (optionally losing unsynced writes,
  in order or per object) on a scripted or seeded schedule; a shared conformance
  suite checks every backend against SPEC §10.1.
- `persia-storage`: `LocalStorage`, the local filesystem backend (one file per object): atomic, durable `put` (temp file,
  fsync, rename, directory fsync) and `put_if_absent` (hard link), positioned reads, and file names encoded so every key
  round-trips on case-insensitive and normalizing filesystems and `a` and `a/b` can coexist (SPEC §10.1.1; ADR-0012).
- `persia-storage`: `Container`, the single-file container (SPEC §4): creation that never replaces a file, an
  exclusive writer lock, read-only opens, frame appends with group `fdatasync`, commits that write the inactive
  superblock slot, and recovery on open (superblock checks, validation of the committed WAL frames, torn-tail
  truncation; a corrupt tail is truncated, quarantined first, or refused, per ADR-0014 below). A failed write or sync poisons the handle.
  `SimFile` simulates crashes (lost, kept or sector-torn unsynced writes) for crash tests.
- `persia-storage`: container compaction (SPEC §4.6): `space_usage` reports live and dead bytes against the default
  40% dead-space ratio, and `compact` rewrites the live frames, the WAL range and the uncommitted tail into a new
  file (renumbered, payloads copied as stored, a new Manifest built from where the committed frames moved; the returned
  `Relocation` also covers the uncommitted tail) that is synced
  and renamed over the container; the old file is never written. `persia-format`: `Frame::reframe`.
- `persia-storage`: recovery reads the container in bounded 64 KiB chunks (`persia-format`: `StreamScanner`), so
  opening a container with a large uncommitted Segment frame or a long torn tail no longer needs that much memory.
- `persia-storage`: `LocalStorage::sweep_temporaries` removes the `@tmp.*` files that crashed `put`s left, skipping
  those a live `put` holds (each `put` now locks its temporary file); `temporaries` lists them. Never automatic
  (ADR-0019).
- `persia-storage`: `Container::side_files` lists a container's temporary and quarantine files by path, and
  `remove_quarantine_files` removes the quarantine copies through a read-write handle.
- `persia` CLI: `persia container files|sweep [--quarantine] <path>` and `persia store files|sweep [--force] <dir>`
  list and remove those files, one tab-separated line per file. `--quarantine` removes copies that may hold acknowledged
  writes, and `--force` (where locks cannot be checked, Windows) can make a racing `put` fail: inspect the listing first.
- `persia-storage`: compaction copies each frame in bounded 64 KiB chunks, validating it on the way, so compacting a
  container with a large Segment frame no longer needs that much memory, and a small frame is copied with one write
  (`benches/compaction.rs`). `persia-format`: `StreamScanner::reframe`.
- `persia-storage`: `Container::append_stream` appends a frame whose payload is written in chunks (`FrameWriter`).
- `persia-storage`: a read-write open whose frames after the last commit end in corruption no longer always fails
  (ADR-0014): zeros and stale frames are truncated, other bytes are copied to a `<name>.quarantine.*` file first, and
  only frames that may hold acknowledged writes still fail the open, unless `Container::open_with(.., Repair::Quarantine)`.
- `persia-storage`: `vfs::Vfs`, the file-system operations of `LocalStorage` and the container's path API, with
  `RealFs` and `SimFs`, a simulated file system that loses unsynced data and directory entries in a crash;
  `LocalStorage::open_in` and `Container::create_in` / `open_in` run on any of them.
- `persia-storage`: `Container::sweep_stale_files` removes the temporary files a crashed create or compaction left next
  to the container.
- `persia-storage`: opt-in mapped reads of a container's committed frames (`Container::enable_mapped_reads`, one
  window over `12288..log_end` remapped after each commit and compaction, `pread` for everything else), and
  `Container::read_frame_source`, which returns a payload as a `ByteSource`: without copying it for an uncompressed
  frame the mapping covers; read into a buffer for other uncompressed frames, decompressed into one for compressed
  frames (SPEC §4.7; ADR-0017).

### Changed
- The Unicode tables a build analyzes with are checked, and reported where they cannot be (ROADMAP 10.5.13;
  ADR-0025 decision 4, ADR-0075 amended; SPEC §6.3.1 is unchanged, and so is every analyzer's output).
  `unicode-segmentation` is now required as `~1.13.3` (`>=1.13.3, <1.14.0`) instead of `^1.13.3`: its 1.14.0 is on
  Unicode 18.0.0 and changes what seven of the nine built-in analyzers produce, and a fresh build resolved it. A
  project that needs `unicode-segmentation` 1.14 or later in the same build cannot use this release of `persia`.
  `persia-analysis` also fails to compile, with a message naming the crate, when `unicode-segmentation` or
  `unicode-normalization` states another Unicode version than `persia_analysis::UNICODE_VERSION` (a `[patch]`).
  The standard library's tables come with the compiler (Rust 1.100.0 and later carry Unicode 18.0.0; 1.99.0 carries
  17.0.0), so a build on such a Rust compiles and reports it: `persia-engine` logs one `tracing` warning per process
  the first time a database is created or opened, the `persia` command prints the same sentence to standard error,
  and the new `persia_analysis::UNICODE_TABLES` and `persia_analysis::unicode_tables_warning()` state it. For
  contributors, `cargo xtask unicode-tables` (in `just repo-checks` and CI) builds a probe against a copy of each
  crate with its version rewritten and requires the compile error, and `just repo-checks` runs the report's tests
  with the dated nightly, whose std is ahead.
- The MSRV policy for published releases (ROADMAP 10.5.10, ADR-0075; `docs/stability.md`, Supported Rust versions):
  the MSRV is `rust-version` (Rust 1.99.0 today) and no longer has to equal the pinned toolchain, which may be newer,
  never older. A release builds with every stable Rust from its MSRV on, its MSRV is never newer than the second-newest
  stable release when it is published, and only a minor release raises it, never a patch. The exact pins of `fst` and
  `unicode-normalization` stay, and the page says what they cost a downstream build. For contributors, CI's new `msrv`
  job runs `just msrv`, which checks every target and feature with the MSRV toolchain and runs the tests with it when it is not
  the pin; `cargo test -p xtask` fails a `rust-version` newer than the pin or other than the MSRV the page states
  (replacing the check that the two were equal), and CLAUDE.md "Toolchain" states the rule.
- **Breaking** (`persia-engine`, `persia`): cursor tokens are version 3 (SPEC §7.4, ADR-0074 decision 10, ROADMAP
  10.1.70): the layout is version 2's, but version 2's search read `OR` in `q` as a word, so its request
  fingerprint could accept a page whose query now groups the words. Version-1 and version-2 tokens are refused as an
  invalid argument that names the version; ask for the first page again. Text holding a bare `OR` that an earlier
  build searched as the word `or` now compiles it as an operator, or leaves it out where it joins no two clauses.
- The local read path asks the operating system to read ahead the blocks a search or an open is about to read
  (ROADMAP 15.2.49; SPEC §10.6 and §7.3, ADR-0021 and ADR-0073 amended): `posix_fadvise(WILLNEED)` on Linux and
  Android, nothing on other platforms. An open asks for every segment's frame header and footer, then for its block
  tables, FSTs and the record blocks it checks. A search asks, only after one of its own reads missed the block
  cache, for its terms' `TermInfo` in every segment whose term dictionary is already checked, the first blocks of
  the lists it opens, the norms it scores with and the `IdList` blocks of a page of ids; with a block cache of
  capacity 0 a search asks for nothing. A hint changes no result and no error, and its own failure is ignored.
  Measured on the 200k comparison index on one SATA SSD (internal, not a product claim;
  `docs/benchmarks/compare-2026-12-07-200k-after-15.2.49.md`, `docs/perf/2026-12-06-first-pass-reads.md` §9): a
  cold open 27.6 → 20.6 ms, the first query after it 31.4 → 25.4 ms, the first pass of term queries 0.92 / 6.0 →
  0.60 / 2.3 ms (p50 / p99). What it costs, accepted: the first pass of dense conjunctions is slower at its median
  (0.20 → 0.29 ms, p99 1.64 → 1.32), since a hinted read no longer starts the kernel's own readahead (ROADMAP
  15.2.53); the read-only mode's first pass loses its mapping's read-around (its three rows +29 % in total, its open
  45.1 → 24.1 ms); a first pass over a warm page cache with an empty block cache +7 %; a warm open +0.08 to +0.09 ms.
  Also slower: warm sorted searches, at their median by 2.4 to 2.8 % in the finding's driver and by 5 % in the
  comparison harness, on the same instructions: the block cache's lookup is inlined differently, and a change
  for it was measured and reverted (ROADMAP 15.2.56). The count that changed it has since left the lookup: a
  block read from a segment's source counts instead, outside the block cache. The driver's warm sorted row is
  level again as built; the comparison harness's is not (0.176 and 0.180 ms against 0.169 and 0.168 before the
  hints, in eligible runs): the lookup is still inlined differently there. The lookup's hit is now inlined into every
  caller and its miss is a function of its own (ROADMAP 15.2.56), with no change of behaviour: the comparison
  harness's warm sorted row reads 0.167 and 0.169 ms against 0.170 and 0.171 before the hints, in eligible runs
  (`docs/perf/2026-12-06-first-pass-reads.md` §9.10). Builds with every function aligned still read it slower in two
  of three binaries, so ROADMAP 15.2.56 stays open. No format change.
- A database's open reads each segment by ranges instead of reading its frame whole (ROADMAP 15.2.43, ADR-0073; SPEC
  §8.7.1 amended): the frame's 24-byte header, checked against the manifest entry (kind, length, `flags` 0), the
  footer, the block tables and the FSTs, each under its own checksum, and the record-array blocks the open checks;
  every other block is read from the file (or its mapping) when it is first decoded. A read-write open no longer keeps
  every segment's bytes in memory. The frame CRC, the frame's padding and `reserved` word, and the segment's padding
  between sections, which no read uses, are checked by `persia verify` (`Segment::verify` reads the whole frame); damage
  a read uses is found as before, at the open or at the first read of the damaged block or FST. A segment frame that
  sets `flags` is corrupt (`Corruption::RangedFrameFlags`); no writer sets one. After a compaction a writer's segments read the new file, so the old one leaves the disk. A writer whose locks belong to the process (NFS-style) reads frames whole. A merge that fails on an I/O error reading an input is planned again, up to three times. `persia-engine`: `Segment::open_ranged`
  and the `SegmentRanges` trait, `ReadError::Io` (a failed read of a segment's bytes, not kept); the generic database
  types now require `F: 'static`. `persia-storage`: `Container::frame_ranges` and `FrameRanges`. `persia-format`:
  `BlockTable::reopen` and `BlockTable::validated`. **Format**: no.
- The first-use check of a segment's FSTs (ROADMAP 15.2.44, ADR-0072) no longer streams a `TermDict`: whether its
  values are its terms' ranks is decided in the same bottom-up pass as its structure, which keeps 12 bytes per node
  instead of 24 when its counts fit. An `IdMap`'s walk tracks docids in a plain bitmap when the map holds at least
  `doc_count` keys and the bitmap is no larger than the segment. It accepts and rejects what it did before, with the
  same errors. `segment_open/large_dict_first_use` 86.85 → 51.03 ms; the first query after a cold open of the 200k
  comparison index 48.5 → 21.0 ms (`docs/benchmarks/compare-2026-12-05-200k-after-15.2.44.md`).
- A merge's commit publishes the segment instance its worker opened and verified (ROADMAP 15.2.47): the writer no
  longer opens the merged bytes a second time and walks their FSTs again on its commit path. The checks a merged
  segment passes before it becomes visible are unchanged.
- On Unix, a read-write open reads each segment frame with a `pread` straight into its reserved buffer instead of
  zero-filling the buffer first (ROADMAP 15.2.45, ADR-0021 amended): the cold read-write open of the 200k index
  193.6 → 172.1 ms in the finding's driver, the read-only open unchanged (`docs/perf/2026-12-05-first-use-check.md`).
  No file cursor moves. Other platforms keep the zero-fill.
- Opening a database no longer walks each segment's FSTs (its `TermDict`s and `IdMap`; ROADMAP 15.2.13, ADR-0072,
  SPEC §5.3, §8.6): the open checks their CRCs, and their structure and values are checked at each FST's first use:
  the first search that reads a field's dictionary, and for the `IdMap` the first `get`, commit, or search once the
  memtable holds an id written after the last commit.
  On the 200k comparison index this was 71.6 ms of a 244 ms cold open (`docs/perf/2026-12-05-cold-open.md`). That
  cost moves to those first uses. Segments a database publishes after its open (a flush's, a merge's, an
  incremental refresh's) are still checked when published, and a merge checks every FST of its inputs. A segment
  whose FST is damaged behind valid checksums now opens, and every read that uses that FST fails as `Corrupt`
  where before the open did; `persia verify` reports it as before.
- The views of a search under the default threads (`Threads::Global`, the only choice of the embedded API) run on
  a pool the engine owns, of four threads (fewer on a machine with less parallelism; `persia-search-N`), started on
  first use, instead of rayon's global pool of one thread per logical CPU (ROADMAP 15.2.23, ADR-0064 amended,
  SPEC §7.3): `RAYON_NUM_THREADS` no longer sizes searches; an engine caller that wants another size builds a
  `SearchPool`. A `Threads::Global` search started from a worker of another rayon pool (an own `SearchPool`, the
  embedding's) now runs on the shared pool too, where before it ran on that worker's pool. The hits are the same;
  what changes is the CPU a query costs.
- The default block cache of a `Db` (`OpenOptions::block_cache_bytes` unset, SPEC §10.6) is half the database
  file's length at the open, at least 64 MiB: a measured rule (ROADMAP 15.2.4 as revised by 15.2.25, ADR-0070);
  it was a fixed 8 MiB, the engine's first value. The cost is memory in proportion to the index: at most that many
  decoded bytes per open `Db`, nothing at the open. A set size is taken as it is: a `Db` that wants the old size
  sets `block_cache_bytes(8 << 20)`. The engine's own default and the per-process cache of segments opened outside
  a database (`BlockCache::shared`) are the floor, 64 MiB. The rule has no ceiling and was measured on the harness's
  200k and 500k indexes only: a `Db` on a container far larger than those, beside little memory, sets a size
  (ROADMAP 15.2.28 measures the large-index case and decides whether the rule gets a cap).
- New segments store their `IdList` and `BlobRefs` blocks uncompressed (ROADMAP 15.2.26, SPEC §5.3.6; the codec is
  the writer's choice per block, SPEC §5.2): a `projection: "none"` search on a block cache much smaller than the
  default, or none, no longer costs more than reading the rows did (measured in
  `docs/perf/2026-11-30-record-reads.md` §5). The `DocStore` keeps zstd blocks. Segments
  written before read as they did, and a merge rewrites them the new way. No format version change; a segment grows
  by the difference between the uncompressed and compressed sizes of its ids and blob references (2.7 % for the 200k index measured there).
- A hit with `projection: "none"` is read from its segment's `IdList` and `BlobRefs` records, not its `DocStore` row (SPEC §7.5.1, ROADMAP 15.2.20): the same ids, blob references, scores, sort values and cursors as before; a damaged row no longer fails such a search, and a damaged id or blob-reference record now does. With a block cache much smaller than the default, or none, such a search was slower than before this change, each id or blob-reference miss costing more than a row miss, until the entry above (ROADMAP 15.2.26) stored those records uncompressed. The block cache's default size is unchanged.
- A posting list reads its `Skip` entries a run at a time (up to 32 past the one a search needs, within one decoded
  block of the section), each still checked by the same rules in the same order, and the block cache hashes its
  keys with the engine's own hasher instead of the standard library's `SipHash` (ROADMAP 15.2.38). The same entries,
  bounds and hits; a corrupt entry fails exactly the reads that reach it, with the same error. On the comparison
  harness's 200k index a single-term search's `term` p99 reads 1.02x and 0.98x Tantivy's on two runs, against 2.14x
  and 2.06x for the code before in the same session: the row's tail was the cache's periodic compaction rehashing
  every queued key on one query (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.38.md`).
- A column reader keeps the FOR block it reads (the framed block from the cache, or a copy of one that spans two) and
  its checked header, reads a value alone from it, and decodes the block whole only once its reads are dense (past 8
  of them, closer than 16 positions apart on average); a keyword column's open reads its two starts alone (ROADMAP
  15.2.15). A sort or a facet over a query's matches reads about 20 of a block's 1 024 values, and every reader
  decoded each block whole for them: on the comparison harness's 200k index a `sorted` query decoded 170.6 blocks
  and a `facet` query 345.2, now 17.7 and 94.8. `persia-format` gains `ForHeader` (`ForBlock::header`,
  `ForHeader::block`), a checked block read again over its bytes without checking it again; the on-disk format is
  unchanged. The same bytes give the same values and the same corruption errors
  (`docs/perf/2026-12-04-column-decode.md`).
- A column reader keeps the framed blocks it reads a column's block ends and its FOR blocks from, and reads a block's
  bounds from the block it then holds, so a sort fetches each block once for its bounds and its keys (ROADMAP
  15.2.40, SPEC §10.6). The block cache is unchanged: its order, byte bound and counters. The same bytes give the same
  values and corruption errors, but for one case: a block's two ends are read together, so when they lie across two
  framed blocks that are both corrupt, the first one's error is reported (the second's was). On the comparison
  harness's 200k index a `sorted` query looks the cache up 108 times instead of 1 099 and a `facet` query 151
  instead of 1 165. With 15.2.15, `sorted` reads 1.71x / 2.48x and 1.73x / 2.50x Tantivy (p50 / p99) on two runs and
  `facet` 1.94x / 4.05x and 1.93x / 3.70x, against 4.84x / 2.54x, 4.81x / 2.70x and 5.09x / 3.76x, 5.02x / 4.02x for
  the code before in the same session; `facet` p99 is unchanged (ROADMAP 15.2.42), and so is `term`
  (`docs/benchmarks/compare-2026-12-04-200k-after-15.2.40.md`).
- A facet counts each view's matches as the search walks them, a run of up to 4 096 at a time, instead of collecting
  them into a bitmap and reading it again; the documents of a block of a keyword column that a run holds densely read
  their values from the decoded blocks, each document checked as before; and a full FOR block of a column (1 024
  values) is decoded 64 values at a time with its bit width fixed for the compiler (ROADMAP 15.2.42, 15.2.41). The
  same counts, values and corruption errors; the on-disk format is unchanged. A whole-block decode takes about a third
  of its time at the widths a keyword column's ords and starts use (`for_block/decode_into` −63 % at width 10). On
  the comparison harness's 200k index the heaviest `facet` queries take 38–44 % less time alone, and `facet` p99 reads
  2.48x and 2.35x Tantivy on two runs against 4.21x and 4.18x for the code before in the same session; `sorted` p99
  reads 1.89x and 1.99x against 2.76x and 2.74x (`docs/benchmarks/compare-2026-12-04-200k-after-15.2.42.md`).
- The block cache keeps its least-recently-used order as a list over its entries, so a read moves its block to the
  newest end in constant time and nothing is ever compacted (ROADMAP 15.2.39, SPEC §10.6). The order of eviction,
  the byte bound and the counters are unchanged. Before, a read about once in 1 500 to 1 900 rehashed every
  queued use at once (40–60 µs on one `term` query in 27 on the comparison harness's 200k index). With the list
  no read touches more than five entries of the order. That index's `term` p99 reads 0.89x and 0.91x Tantivy's on
  two runs, against 1.01x and 1.03x for the code before in the same session; `sorted` and `facet` p50 fall 11–12 %
  (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.39.md`).
- A full postings block's docids are decoded without a per-value overflow check when the block cannot overflow
  (`prev + 128 · 2^width ≤ 2^32`: every block of a segment under 2^24 documents), and a block's frequencies are
  checked against its `max_tf` and shifted in one pass (ROADMAP 15.2.35). The same bytes decode to the same values,
  and a block whose docids pass `u32::MAX` or whose frequencies pass `max_tf` fails with the same corruption error. On
  the comparison harness's 200k index a single-term search's `term` p99 reads 1.94x Tantivy's on two runs, against
  2.03–2.19x for the code before the same afternoon (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.35.md`).
- Block-max WAND bounds a postings block by its bounding pairs (the new `Skip` entry, **Format** below; ROADMAP
  15.2.33): a block whose best document cannot beat the threshold is skipped where the old bound, a document with
  both the block's largest frequency and its shortest field, let it through. On the comparison harness's 200k index a
  single-term search scores 64 % fewer documents (the `term` row, 900 124 to 322 361) and its p99 falls 6 to 8 %
  (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.33.md`); hits and scores are unchanged, and a document its
  block's pairs do not cover fails the search as corruption. Segments written before keep their one-pair bound until
  a merge rewrites them.
- A single-term search scores each decoded postings block in one pass over its docids, frequencies and norm bytes
  and offers the top-k heap every document of it (ROADMAP 15.2.19): a word over one field also scores without the
  per-field `Option`s and a block lookup per document. Only when the word is the root of the view's search under
  the score alone, with no facets, explain or per-candidate filter; the per-document path stays everywhere else.
  Scores bit for bit as before, hits unchanged; the block pass stops where the per-document path stops scoring a
  block (the threshold at the block's bound), so the same documents are scored and the same corrupt norm fails a
  search; the interrupt and deadline reads come at the same matches. Measured by `search_single_term_split`, `search_top10` and `search_fixed_cost`
  (`crates/persia-engine/benches/search.rs`).
- A search on the default shared thread pool runs on the calling thread when its estimated work (the postings its
  query's matchers walk at most, `SearchPlan::estimated_work`) is below an engine threshold (ROADMAP 15.2.10, SPEC
  §7.3): dispatching a task per segment cost more than a short search did. Hits and scores are unchanged; a caller
  that chose `Threads::Current` or its own pool is never redirected. Measured by `search_fixed_cost` and
  `search_fixed_cost_fit` (`crates/persia-engine/benches/search.rs`) and `facade_vs_engine`
  (`crates/persia/benches/search.rs`).
- Golden fixtures live in the crate whose tests own them (ROADMAP 10.1.55, ADR-0063 amended; SPEC §15):
  `crates/persia-format/tests/fixtures/format/`, `crates/persia-engine/tests/fixtures/{manifest,tombstones,wal,segment,database}/`,
  `crates/persia-blob/tests/fixtures/{blob-manifest,blob-pack,blob-lease}/` and `crates/persia-storage/tests/fixtures/local/`,
  moved from the repository root with no byte changed; `cargo xtask fixtures` writes the format directory there. The
  engine's two relaxation suites (`relax_zero_results`, `relax_quality`) run from the never-published
  `crates/persia-engine-tests`, so the published crates' tests build from their packages alone; two repo checks keep
  it so (no run-time read outside a published crate, no never-published dev-dependency).
- `persia`: `Db::backup` and SPEC §4.8 say how a relative `dest` resolves (ROADMAP 10.1.50): against the process's
  working directory at the call, a bare file name meaning the working directory itself, with `<dest>.blobs` and the
  temporary names in that same directory; `AsyncDb::backup` makes it absolute at the call. A `file://` URL has no
  relative form (`InvalidArgument`). No change to the code path; a test now covers it.
- `persia`: SPEC §10.6 now says what a call on a read-only `Db` observes beside a running `Db::refresh` (ROADMAP
  10.1.38, ADR-0064 amended; no change to the code path): the documents and the blob pack are swapped as one event, so
  a call sees the pair before it or the pair after it, never a mix, and one that arrives during the event waits for
  it, the pack refresh included. The wait is bounded by what the writer appended to the pack since the last refresh,
  except when the pack was created or rewritten since. The reopen of the documents, the longer part, runs before.
- `persia`: the block cache of a `Db` is specified (ROADMAP 10.2.5, ADR-0063 amended; SPEC §10.6, §14), with no change
  to the public API. `OpenOptions::block_cache_bytes` accepts every size, and the open reserves nothing for it: 0
  keeps nothing, so each read decodes and checks its block again (in `persia-engine`, a `BlockCache` of capacity 0 no
  longer keeps an item that costs no byte, such as an empty block, and its reads no longer take the cache's lock),
  and a size above what the database's segments decode to, `u64::MAX` included, never evicts. Each `Db` reads
  through a cache of its own; the API has no cache handle, so several `Db`s cannot share one (whether a server
  process needs that is left to ROADMAP 11.4.7). `BlockCacheStats` says what its numbers are: `hits` and `misses`
  count from the open and are never reset, also not by `Db::refresh`; `entries` and `bytes` are what the cache holds
  at the call, at most `capacity` bytes; the entries of a segment leave the cache when a merge or a refresh replaces
  it; and a `Db` opened again starts from an empty cache. A refresh keeps the cache and its counters. Today it
  replaces every segment, also when it finds nothing new, so the reads after it decode their blocks again: that is
  the implementation, not part of the contract (a refresh in place is ROADMAP 6.6.13). The default stays 8 MiB, the
  engine's first value, not one taken from measurements (ROADMAP 15.2.4).
- SPEC §7.5.2 and §7.7 and the rustdoc of `Explanation::StaticRank` now say what an explained L5 `fallback` hit states
  in a collection whose static rank has `weight` 0 (ROADMAP 10.1.65, ADR-0044 amended): no `value`, also for a
  document that has one, since L5 then ranks by recency and reads none. The behaviour is unchanged; the texts said
  "none when the document lacks it" and did not name a weight of 0.
- A collection's static rank (`ranking.static_rank`, SPEC §6.2.3, §7.2) is now added to the score of every hit of a
  query, not only to L5 `fallback` hits (ROADMAP 10.1.45, ADR-0044 amended): the query's score, then
  `weight · fn(v)`, saturated at `f64::MAX`, in a plain search and every relaxed step that scores words. Of two
  documents with equal text scores, the higher static rank now ranks first; `score` sort keys, cursors and
  `Hit::rank_score` see the total. Explained hits gain an `Explanation::WithStaticRank` node (`with_static_rank` in
  the response JSON: `score`, `query`, `static_rank` with its `score` and `value`). L5 hits still score the
  contribution alone. Pruning stays exact: a segment bounds the contribution by the largest key its column's FOR
  blocks allow, read once per segment and kept (0 for a column without values); a memtable view scores every match.
  Collections without a static rank (or with `weight` 0) rank and score exactly as before. A cursor issued before
  this change on a collection with a static rank resumes against the new scores (its fingerprint does not tell), so
  the pages after it may skip or repeat hits: start such a walk again.
- README: the quickstart runs in CI (ROADMAP 10.3.3). It is the getting-started guide's first sample, a doctest,
  with `app.persia` in place of a temporary directory, and a repo check (`xtask/src/repo_checks/samples.rs`) fails
  when the two differ. Its `main` now returns `Result<(), Box<dyn std::error::Error>>` and ends with
  `db.close()?; Ok(())`, as the guide's does; it still pastes into a fresh `cargo new` with `persia` as the only
  dependency.
- Docs site: the landing page's sample is the README quickstart and runs in CI (ROADMAP 10.1.51). The hero now
  shows the README's program (three documents, a ranked search, then the typo `helo` and its correction) instead of
  a shorter one, and the same repo check (`xtask/src/repo_checks/samples.rs`) holds it to the getting-started
  guide's first sample, a doctest, so the landing page, the README and that guide are one program.
- Docs site: the other guides are rewritten against the embedded API (ROADMAP 10.1.41): getting started, blob
  storage, durability, the embedded API, code, faceted, fuzzy, synonym and prefix search, ranking, text analysis,
  features, FAQ, comparison, embedded search, SDKs, for agents, architecture and file format no longer call the
  `persia::Db` facade planned or illustrative, nor present engine types (`Database`, `CollectionViews`, `RelaxPlan`,
  `QueryLimits`, `persia::internal`) as calls. Every Rust sample is a whole program that `cargo test` runs
  (`crates/persia-docs/src/guides.rs`), and a repo check fails when a guide names a `persia` item the public-API
  snapshot (`crates/persia/public-api.txt`) lacks or an engine type outside a part marked as engine internals. The
  site's status sentences name `Collection::search` and the facade's calls instead of the engine's.
- Docs site: the guides "Filtered full-text search" and "Typo-tolerant search" are rewritten against the embedded
  API (ROADMAP 10.1.34): search through `Collection::search` and `search_json`, filters by
  `SearchRequest::filter_json` or a typed `Filter` (no `Filter::from_json`), hard and soft filters, and only the
  `soft_filter` dropped by the last-resort step. Their Rust samples are whole programs that `cargo test` runs as
  doctests (`crates/persia-docs/src/guides.rs`, a crate that is never published, so `persia` ships no file from
  outside its directory; ROADMAP 10.1.42), so a sample that stops compiling fails CI. The L6
  descriptions of the feature reference, getting-started, fuzzy-search and faceted-search pages say the same.
- `persia::JobFuture<T>`'s auto traits are documented in public terms (ROADMAP 10.1.36, ADR-0064 amended), with no
  change of when they hold: `Send` and `Sync` exactly when `T: Send`, `Unpin` for every `T` (now an explicit impl),
  never `UnwindSafe`. The public-API snapshot no longer names the private slot type in their bounds, and
  `cargo xtask public-api` fails on a synthesized auto-trait impl whose bounds name a private type it has no stated
  bounds for.
- **Breaking** (`persia-engine`): `persia_engine::search::request::TypedSortValue::Datetime` holds the value's
  microseconds (`i64`) instead of its text (ROADMAP 10.1.30, ADR-0065 amended); `persia_engine::document::datetime_text`
  gives the text SPEC §6.4.1 writes. The response JSON is unchanged.
- A sorted search fails with the corruption of the column (`ReadError::Section` of `Columns` at the hit's docid;
  `ErrorCode::Corrupt` in `persia`) when it reaches a column key no document can hold: a `bool` other than 0 or 1, a
  `datetime` out of range, an `f64` that is NaN, infinite or `-0.0` (SPEC §5.2.1 amended; review of ROADMAP
  10.1.29–10.1.31). Before, only `verify` found such a key: a search returned it as a hit's sort value and in its
  cursor, and writing the response JSON failed for some of them (`Io` in `persia`).
- `SearchResponse::to_json` and `Document::to_json` write a document's JSON form once (ROADMAP 10.1.31, ADR-0065
  amended): the engine's new `persia_engine::document::DocumentJson`, a `serde::Serialize` view checked against the
  schema, is the one writer of SPEC §6.4.1's form, and the response JSON serializes it in place instead of writing a
  hit's document, parsing it back and writing it again. The text is unchanged, byte for byte (also checked against the
  former hand-written writer, kept as a test reference). On a page of 20 hits of about 64 KiB each (`cargo bench -p
  persia --bench response_json`; the bench was written first and run on the code before the change, then after it),
  `SearchResponse::to_json` took 1.06 ms instead of 3.77 ms, and `Document::to_json` of one such document 50.9 µs
  instead of 83.5 µs (criterion medians, one run each on one machine).
- **Breaking** (`persia`): the engine and format detail left on the re-exported types is hidden from the
  documentation (`#[doc(hidden)]`, no stability promise; ROADMAP 10.1.29, ADR-0063 amended): `BlobRef::new` (whose
  error is `persia_format`'s; build a reference with `persia::blob_ref`), `BlobRef::encode`, `decode`, `encoded_len`,
  `VERSION` and `MAX_ENCODED_LEN` (the binary encoding of SPEC §9.1), and `Filter::from_json` and `Filter::validate`,
  which take the engine's `QueryLimits` (a search checks its filters; `Collection::search_json` reads them from JSON).
  No public signature of `persia` names a `persia_format` type now.
- `persia gc` and `persia compact` on a database whose schema names an analyzer registered by its application
  (ROADMAP 10.4.8; SPEC §8.6, ADR-0068 and ADR-0069 amendments) now exit 1 whenever the WAL from `wal_start` still
  holds a record of such a collection (a *pending record*: left by an application that crashed or dropped its handle
  without a commit), wherever a flush would have been due; before, they ran unless the open's replay had to flush.
  The refusal comes from a pre-scan of the WAL before the replay, so a refused run writes nothing but the container's
  tail repair: no segment, no commit, and repeated refusals no longer add segments that the application's commit,
  merges and compaction had to reclaim. The hint says to open the database with its application and close it
  (closing a `persia::Db` commits), then retry. A damaged record after a pending one is reported as the corruption it
  is (status 3), as the application's open reports it. `DatabaseError::AnalysisSkipped`'s message says the same; the
  error and its embedded `Unsupported` code are unchanged. `CompactOnlyDatabase` and `MarkOnlyDatabase` refuse alike
  (one shared open); without such a record, or without a skipped field, their open is the writer's, unchanged.
- `persia`: a `BlobRef` the caller passes that names a stored blob with another `size` or `chunk_size` than the blob's
  now fails with `ErrorCode::InvalidArgument` instead of `ErrorCode::Corrupt` (ROADMAP 10.1.33; SPEC §9.6), on a put
  (`Collection::put`, `put_batch`, `put_with_blob` with `Blob::Stored`; nothing is logged, as before) and on a read
  (`Db::get_blob`, `get_blob_range`): a reference the caller passes is input, and the same `blob_id` can hold another
  chunk size in another database. A stored reference that disagrees with its manifest is still damage (`verify`).
  Underneath: the new `persia_blob::Error::BlobRefMismatch { blob_id, field, given, stored }` (with
  `persia_blob::BlobRefField`), reported by the new `BlobManifest::check_given_ref`, which `BlobStore::contains`,
  `read_range` and the put and read paths use; `BlobManifest::check_ref` is unchanged, and only `verify` uses it.
- `persia import` and `persia search` take their exit status from the embedded API's `ErrorCode` (ROADMAP 10.1.33):
  3 for `Corrupt` only, so a reference line with another `size` or `chunk_size` than its blob exits 1 (it exited 3),
  naming its line, and a damaged blob manifest frame a put reaches still exits 3. A segment's tombstone for a docid
  the segment lacks is `Corrupt` by that code, so those two commands now exit 3 on it (they exited 1).
- `persia`: for a plain search (`relax: false`), `SearchResponse::relaxation.effective` is now L0's text, as the response
  JSON states it, instead of `None` (ROADMAP 10.1.25). `Relaxation` has `corrected()`, `fallback()` and
  `filters_dropped()`, and `persia` re-exports `Correction` and `FallbackOrder`. **Breaking** (`persia-engine`):
  `relax::Correction` is `#[non_exhaustive]` (no struct literal outside the engine). `persia::Blob` is `#[non_exhaustive]`.
- `persia`: a read-only `Db` reads its blob pack as it reads its container (ROADMAP 10.1.23; SPEC §4.7; ADR-0017
  amended): through a memory mapping on a local disk by default (not on Windows), mapped again as the writer binds,
  and over the new file after a GC rewrite; `OpenOptions::mapped_reads` now chooses for both files (`false` reads
  both with `pread`). A read-write `Db` never maps its pack. Underneath: `persia_blob::PackStore::open_mapped_if_local`,
  the `unsafe` `persia_storage::container::MapPermit::read_only_if_local`, and
  `persia_engine::db::ReadOnlyOptions::mapped_reads_choice`.
- `persia`: the response JSON of SPEC §7.5.2 from the embedded API (ROADMAP 10.1.25, ADR-0065 amended):
  `SearchResponse::to_json()`, and `SearchResponse` implements `serde::Serialize` with the same output, the text the
  engine's `QueryResponse::to_json` writes for the same search. New in `persia-engine`:
  `search::request::TypedSortValue`, `search::request::base64url_text`, `CollectionSnapshot::shared_schema`, and
  `SearchHit::sort_keys` is public.
- **Breaking** (`persia`, `persia-engine`): the re-exported schema types are `#[non_exhaustive]` (ROADMAP 10.1.16,
  ADR-0063 amended): `TextOptions`, `KeywordOptions`, `RankingConfig`, `RelaxationConfig` and `StaticRank` are built
  from `default()` (or `StaticRank::new`) with one setter per field (`TextOptions::default().positions(true)`,
  `KeywordOptions::default().facet(true)`, `RelaxationConfig::default().min_results(5)`, `StaticRank::new("sales")
  .weight(0.5)`) instead of a struct literal; their fields stay public. A match on `FieldKind`, `FieldType`, `Level`,
  `Fallback`, `FilterRelaxation` or `RankFn` outside the engine needs a wildcard arm. `CollectionSchema::hash`,
  `hash_at`, `canonical_index_definition` and `from_json_in`, `AnalyzerRef::parse_in` and `Document::encode`,
  `decode` and `encoded_id` are hidden from the documentation (`#[doc(hidden)]`, engine detail with no stability
  promise); `Document::extra` and `insert_extra` stay, and make `serde_json` a public dependency of `persia`.
- **Breaking** (`persia`): `PutBlobOptions` is the facade's own `#[non_exhaustive]` builder (ROADMAP 10.1.15, ADR-0063
  amended): `PutBlobOptions::new().mime("text/plain").chunk_size(64 << 10)` instead of a struct literal; setters
  `mime`, `user_meta(key, value)`, `expected_id`, `expected_size`, `chunk_size(u32)`, `bind_budget` and `resume`. A
  chunk size outside 64 KiB..=64 MiB is `InvalidArgument` when the blob is stored. `persia::Blob` is the facade's own
  enum, with the same variants and constructors. New: `persia::ResumeToken` (`new(upload_id, chunk_size)`,
  `upload_id()`, `chunk_size()`) and `Error::resume_token()`, which returns it for an interrupted upload. No
  `persia-blob` type is needed to set any option.
- **Breaking** (`persia-engine`): cursor tokens are version 2 (ROADMAP 10.1.24, 8.1.34; SPEC §7.4; ADR-0062 item 11,
  amended), and version 1 tokens are refused as an invalid argument (pre-1.0: request the first page again). A token
  records a fingerprint of its request's `q`, fields, filters and query limits (`Cursor::request`, a new public field,
  and `QueryRequest::fingerprint`): given back with another `q`, `fields`, `filter`, `soft_filter` or limits it is
  `RequestError::CursorRequest` instead of paging another ranking; `limit`, `offset`, facets, the projection and
  `explain` may still change between pages. It also records whether its step is L5 `fallback`'s
  (`StepCursor::fallback`, a new public field), so the page after an L5 hit runs L5 at that step.
- **Breaking** (`persia-engine`): a relaxed search whose time budget passes before its page found a hit now runs L5
  `fallback` past the budget (ROADMAP 8.1.33; SPEC §7.6 "Budget"; ADR-0066), bounded by the request's deadline and
  cancellation: a truncated page that was empty now carries L5's hits, and stays `truncated: true`. A plan without L5
  (`fallback: "none"`) still answers the empty truncated page; a cursor of another level's step is not paged by L5.
- `persia-engine`: `QueryResponse` gains a private field (ROADMAP 10.1.13), so it cannot be built outside the crate
  (it was `#[non_exhaustive]` already).
- `persia bench` reports `empty` per kind of query: how many returned no hit (`--json` key `empty`, a text column).
- A request whose settings run L0 alone (`relax: false`) now counts in the relaxation metrics (ROADMAP 10.1.21; SPEC
  §7.6; ADR-0065 item 10): its page from the top is a query at level `exact` of `RelaxationStats`, in `empty` when it
  found no hit, so the zero-result rate covers every request. It still runs the plain search (its proximity bonus and
  explanations are unchanged); the engine's own `search_with` still counts nowhere.
- `persia-engine`: L3 `prefix` expands a query's last term only from 2 characters (ROADMAP 8.1.20; SPEC §7.6,
  ADR-0057), as every other term from 3. A one-letter last word stays exact, so it no longer walks its field's term
  dictionary in every view, and a query whose other words are all shorter than 3 characters builds no L3 step.
- `persia-engine`: a `QueryCompiler` compiles each synonym term's L1 alternative once per set of default fields (the
  last 4 sets it compiled over) and reuses it, instead of analyzing every alternative again at each compilation
  (ROADMAP 8.1.16, ADR-0058). Compilations return the same queries as before; a query whose L0 has enough hits pays
  much less for its synonyms.
- `persia-analysis` (breaking): `AnalyzerRegistry::register` accepts only names of the shape `[a-z][a-z0-9_-]*`
  (`RegisterError::InvalidName`).
- `persia-engine`: a stored schema naming a well-formed analyzer that is not a built-in name now decodes (it was
  `ManifestError::UnsupportedAnalyzer`); the open reports it as `UnregisteredAnalyzer` unless the registry has it.
  `UnsupportedAnalyzer` is now only a built-in name at a version this build lacks.
- `persia-engine` (breaking): `ReadOnlyDatabase::container` and `manifest` return `Arc`s of the current state, and
  `objects` a `ContainerObjects<'static, F>` (needs `F: 'static`).
- `persia-engine`: a relaxed response's `truncated` states whether the budget cut a step of the page only. When it
  passes in a step a `fill` page with facets searches only to count them, the page is whole (`truncated: false`) and
  its facet counts miss the later steps, with nothing flagging it yet (ROADMAP 8.1.31); such counts are not kept for
  later pages (SPEC §7.5, §7.6).
- A `fuzzy` query over more qualifying terms than its `max_expansions` keeps the ones with the fewest edits first,
  then the most frequent (SPEC §7.1), so L4's `fuzzy:1` tier step keeps only terms its `fuzzy` step keeps; L4's
  `corrected` for a word of 8 characters or more names the closest term rather than the most frequent within two
  edits (ROADMAP 8.2.12).
- A required clause a caller adds after a compiled query's clauses (`Compiled::with_query`) no longer detaches the
  compilation: every relaxation level keeps it, unchanged (`Compiled::extra_must`, SPEC §7.1.1, ROADMAP 8.2.15).
- **Changed (breaking, pre-1.0, no request version):** a request's `filter` is now hard: no relaxation level drops it,
  `relax.filters = "last_resort"` included. The request key `soft_filter` (same grammar and limits, SPEC §7.1.2) is
  specified to hold the filters `last_resort` may drop at the filter step; with `last_resort` and no `soft_filter`,
  no filter step is built, and without `last_resort` it applies as a filter. Its engine API is in place
  (`Compiled::with_soft_filter`, `Compiled::soft_filter`, and `RelaxedQuery::with_soft_filter` for a programmatic
  query's root filters, which are hard unless marked); parsing it from request JSON is ROADMAP 10.1.10. A filter the
  root of a query put in with `Compiled::with_query` holds itself is hard too, and L5 `fallback` keeps every filter
  L0 applies, or builds no step (SPEC §7.6, ROADMAP 8.2.13).
- Facets of a relaxed search count the steps a page holding every hit builds, so every page of one query counts the
  same, with or without `fill`, by offset or cursor (SPEC §7.5, ROADMAP 8.1.9).
- A relaxed query's facet counts are kept per snapshot once a page counted them, so deeper cursor pages no
  longer search earlier steps again only to count them (ROADMAP 8.1.11).
- `persia` (internal API, breaking): a resume needs `expected_id` or `expected_size`; neither fails with
  `Error::ResumeUnchecked` before anything is read (ROADMAP 9.3.7).
- `persia` (internal API, breaking): `BlobDatabase::gc` on the pack does not sweep while any reader lease is behind the
  committed seq (or opening, ahead, unreadable); every commit and compaction puts readers behind until they refresh.
  `with_pack_beside` / `with_pack_in` can fail with `OpenedBeforeLease`, and `with_pack_in` with `NoContainerPath`.
  `persia_blob::Error` gains `Container`, and `Error::is_corruption` is no longer `const`. `GcReport` is `#[non_exhaustive]`;
  `BlobReferences` gains `committed_seq` (ROADMAP 9.2.16).
- `persia verify` takes a reader lease before it opens the documents (ROADMAP 9.2.16).
- `persia-blob`: the blob pack's writer lock is `<name>.persia.blobs.lock` beside the pack on every platform, held from
  the first read-write open, so a second writer fails with `PackLocked` even before any blob is stored (ROADMAP
  9.2.15).
- `persia-blob`: `BlobStore::read_chunk_checked` is a provided trait method; the pack overrides it with one CRC pass
  (ROADMAP 9.2.11).
- `persia-blob` / `persia`: on the remote layout, `put_blob` failures after staging come wrapped in
  `Error::UploadInterrupted`, with the original error as `source` (ROADMAP 9.3.4). `Error::is_corruption` and
  `Error::corrupt_offset` are false / `None` for that wrapper, even when the source is corruption: the upload can be
  resumed, and the source carries the cause (SPEC §9.4).
- `persia`: a resume of an upload that is already fully staged (for example after a bind that failed with a known
  outcome) re-reads every chunk before its last window and uploads it again under a new upload id, and stages the last
  window there, so that GC's grace period counts from the new chunks (ROADMAP 9.3.6).
- `persia-blob`: `PackStore::open` / `open_in` open the pack read-only and take a `db_uuid`; only `open_writer` /
  `open_writer_in` open it read-write, with the container's `WriterProof` (ROADMAP 9.2.7, ADR-0053).
- `persia` (internal API): `put_blob` rejects a `bind_budget` above `MAX_BIND_BUDGET` (1 h) with
  `Error::BindBudgetAboveMax`, before reading any byte. GC's grace period must be at least `2 * MAX_BIND_BUDGET`:
  an attempt started just before the deadline can land its `put_if_absent` after the budget ends, and `gc`
  rejects a shorter grace (SPEC §9.4).
- `persia-engine`: the writer keeps weak references to the collection snapshots it replaced, so GC's mark sees what
  a reader of this process still holds (ROADMAP 9.5.1).
- `persia-blob`: pack chunk reads take one read and one CRC pass per chunk, with no copy: a 16 MiB read is 27.7 →
  5.1 ms, a 1 MiB range across two chunks 3.9 → 1.9 ms (`pack` bench, pread; ROADMAP 9.2.9). The read buffer is
  still zero-filled at most once per `get_blob` stream (once per `read_range` or `read_chunk_source` call).
- `persia-blob` (breaking): pack corruption errors from reads, the open and `refresh` are `Error::CorruptAt`
  (`is_corruption` still holds); code matching `Error::Corrupt { .. }` on them must match both (ROADMAP 9.2.8).
- `persia` (internal API): `put_blob` stops retrying a bind at once on a poisoned store (`Error::is_store_poisoned`),
  still as an unknown outcome (ROADMAP 9.4.7).
- `persia-storage` (breaking): `ObjectMeta` gained `last_modified` and `vfs::EntryKind::File` gained `modified`, so
  struct literals of either must name the new field (ROADMAP 9.5.5).
- `persia-engine` (breaking): `Compiled::query` is private, and a compiled query keeps the request filter beside it
  (ROADMAP 8.2.14; SPEC §7.1.1, §7.6; ADR-0048). Read the query with `Compiled::query()`, take it with
  `into_query()`, and replace it with the new `Compiled::with_query`, which joins the request filter (`Compiled::filter`)
  to the new query again. So `filters: "never"` holds whatever query a caller puts in: before, a query that did not
  hold the clauses' parts made L5 `fallback` search `match_all` without the filter. L5 now keeps the request filter
  beside the root `bool`'s `must_not` and `filter`; the filter step (`last_resort`) keeps a filter the caller's
  own root holds. Superseded by ROADMAP 8.2.13 (under Changed): the step drops only the request's soft filters, and a
  filter the caller's own root holds stays hard even when it equals one, in place or wrapped. A query put
  in place of a compilation of several parts keeps its clauses only while its root's `must` is theirs exactly and its
  `must_not` holds theirs at the same indexes, else `Compiled::parts` and `Compiled::root` are `None` from then on
  (before, any root `bool` was read as the clauses' root, and a required clause added beside them was relaxed away).
- `persia-engine` (breaking): every cursor records the relaxation settings of its search (ROADMAP 8.3.1; SPEC §7.4,
  §7.6; ADR-0045): levels, `min_results`, `fill` and `filters`, but not `budget_ms`. They are `None` for a plain
  search and for a search of L0 alone. A page under other settings is the new `RequestError::CursorRelax`, so a
  step-0 cursor from a cascade that relaxes no longer pages a plain search, nor the other way round. `db::Cursor` has
  a new public field, `relax`.
- `persia-engine` (breaking): typo and exactness tiers within a relaxation level (ROADMAP 8.2.7; SPEC §7.2, §7.6;
  ADR-0046). They are steps of the cascade, built strictest first, so they rank before BM25F and before the
  request's sort. Scores, pruning and cursors work as for any step. When a word has 8 characters or more, L4 first
  searches every word within one edit (`fuzzy:1`), then within its own distance (`fuzzy`). The tier is the most edits
  any one word needs. When another word is expanded beside the last one, L3 first searches the last word alone
  expanded and the others as typed (`prefix:last`), then all of them expanded (`prefix`). It skips that tier step
  only after L2's one-term rung, which already took those documents: plans without L2 (search as you type) and words
  the analyzer splits (`spider-ma`) get it. `applied` gains these entries, later step indices shift by one, and
  `fuzzy:1`'s corrections are within one edit. A tier step counts against `QueryLimits` like any step, and the step
  after it excludes it in full, so a query with many long words reaches `fuzzy:cut` or `fuzzy:skipped` sooner
  (ROADMAP 8.2.12). Stemmed matches are not tiered yet (ROADMAP 8.2.10). A typo suite beside the 7.8 relevance gate
  goes from a mean nDCG@10 of 0.6786 to 0.9835. The 7.8 queries all have hits at L0 and stay at 0.8824. Benchmarks
  `search_relaxed/l3/tiers` and `search_relaxed/l4/tiers`.
- `persia-engine` (breaking): `explain: true` on a relaxed search states which step matched each hit (ROADMAP 8.3.4;
  SPEC §7.7). Each explained hit's root is now `Explanation::Relaxed(RelaxedExplanation { level, step, applied,
  explanation })` around its step's tree, with the same score bit for bit: L5's `StaticRank` included, `applied`
  being the step's `applied` entry (`None` at L0). Code that matched a relaxed hit's root must look under it:
  `Explanation::scoring` returns the tree under the wrapper. A plain search's explanations are unchanged.
- `persia-engine` (breaking): a relaxed response states the `effective` and `corrected` of its *hit step*, the last
  step of the cascade that found a hit (L0 when none did), not of the last step built (ROADMAP 8.1.22; SPEC §7.6,
  ADR-0043). With the collection's levels, `red shoez` over `red shoes` now reads `effective: "red"` with no
  correction, as every hit is L2's, though L4 was built (`level` stays `fuzzy`). `db::StepCursor` has a new `hit`
  field that carries the hit step, so every page of a query states the same text though a page after a cursor may
  not search that step again; a cursor whose `hit` is before its `step` or after its `last` is
  `RequestError::CursorStep`.
- Docs (planned, ROADMAP 10.1.9 and 10.2.6; `persia` does not export `Db` yet): SPEC §8.1, §13.1, and §14
  now say `Db::open(path)` creates the container and any missing parent directories.
  `OpenOptions::create_if_missing(false)` requires the file to exist. Read-only opens an existing file and
  creates nothing. Read-only wins when creation is also requested, including the default: that combination
  is not an error, and a missing path fails. An existing container is never replaced; a read-write open's
  recovery may still truncate an uncommitted tail (SPEC §4.5.1). The same rule is the Go, TypeScript, and
  C open. `PERSIA_LIB` is a runtime variable of the Go embedded SDK only, not a server knob. Callers of
  `Db` never call `tick()` or `merge_step()`: the facade runs commits and merges on background threads,
  and `close` joins them.
- Docs: SPEC §7.6 now matches the engine's L3 clamp. The prefix's boost is the fields-weight / schema-boost
  ratio, clamped to `[f64::from_bits(1), 1000]`. A fields weight far above the schema boost gives that
  prefix a boost of 1000. A ratio of 0 would be an invalid boost.
- Docs (planned, ROADMAP 16.2.6; no Go module yet): ADR-0018 keeps cgo and the static `libpersia.a` as the
  default Go build and specifies an optional `persia_purego` tag. On Unix it `dlopen`s the shared library
  with `CGO_ENABLED=0`. On Windows it uses `LoadLibrary` and `GetProcAddress`, because `purego.Dlopen` is
  not built for Windows. The C ABI stays purego-friendly (opaque handles, pointer and length, no
  struct-by-value, no callbacks). wazero stays rejected.
- `persia-engine`: L2 `drop_terms` ranks a term no document holds (collection `df` 0) least important, below a
  stopword (ROADMAP 8.2.2.5; SPEC §7.6, ADR-0042 item 8): it is dropped first, so a step's `effective` no longer
  names a word none of its hits holds (`purple red shoes` reads `red shoes`, not `purple red`).
- `persia-engine`: the `fuzzy` automaton keeps only the band of `2 · distance + 1` cells of each row, with no
  allocation per byte (ROADMAP 8.2.4.1): a 1 KiB fuzzy term plans in 103 µs instead of 4.94 ms, a short one 20%
  faster. `db::Correction` is now defined in `relax` and still exported from `db`.
- `persia-blob` (breaking): `ChunkSize::new` (and `TryFrom<u32>`) rejects a chunk size below `ChunkSize::MIN`,
  64 KiB, with the new `Error::ChunkSizeBelowMin`, a caller's error (ROADMAP 9.4.4; SPEC §9.2; ADR-0041). The floor bounds a
  blob manifest at 4 bytes per 64 KiB of blob: a chunk size of 1 let a 4 GiB blob need a 16 GiB manifest. It is a
  writer's rule: the new `ChunkSize::from_encoding` keeps the encodings' `1..=64 MiB`, and `BlobManifest::decode`
  reads with it, so no stored manifest or `BlobRef` becomes invalid. Maximum (64 MiB) and default (4 MiB) unchanged.
- `persia-engine`: a step of the relaxation cascade excludes only the latest step built and not cut of a nested level
  (ROADMAP 8.2.2.4; SPEC §7.1.3, §7.6, ADR-0037 item 2), with every step of the other levels. L2's ladder is nested:
  each step matches what the one before matched. The hits are unchanged. An L2 step now counts L0, L1's step and one
  L2 step against `QueryLimits`, about 3·n terms instead of (j + 2)·n at step j, so a long query no longer loses its
  last steps to `max_terms`. A step cut to fit the limits does not replace the steps before it. Benchmark
  `search_relaxed/l2_every_step`: 12.9 ms → 11.5 ms.
- `persia-engine`: `CollectionViews::search_relaxed` can fail with `RelaxedSearchError::Plan` when a level cannot read
  the statistics it builds from, or when the request's deadline passes before a level builds its steps.
- `persia-engine` (breaking for struct literals without `..BoolQuery::default()`): `BoolQuery::minimum_should_match`,
  the fewest `should` clauses a match holds (ROADMAP 8.1.6; SPEC §7.1, §7.3), for L2 `drop_terms`. A count, 0 by
  default (the rule so far: one `should` only when there is neither `must` nor `filter`). With a count of 1 or more
  the `should` clauses are required beside `must` and filters too. A count above the number of `should` clauses
  matches nothing. It changes what matches, not the score. Without `must` it prunes as a plain disjunction does
  under every strategy (`search_top10_pruning/or4_msm2`, `or4_msm3`, `or50_msm2`); beside `must` it is one clause
  of the conjunction.
- `persia-engine` (breaking): `Compiled` records where its query came from (ROADMAP 8.1.7; SPEC §7.1.1, §7.6): `text`,
  the user text read, `clauses`, one `CompiledClause` per clause that compiled, with its byte span in that text,
  whether it excludes, and its parts, and `limits`. `Compiled::source` and `Compiled::parts` read a clause by its
  index in `clauses`. `Compiled::effective` joins the clauses' text. It is `#[non_exhaustive]` now, so a pattern names
  its fields with `..`. `CollectionViews::search_relaxed` takes a `Query` or a `Compiled` (`impl Into<RelaxedQuery>`):
  for a compiled one the response's `Relaxation::original` is the text read and `effective` the last step's text (at
  L0, the clauses that compiled); a programmatic query has neither. An argument that only deref-coerced to `&Query`
  (`&Box<Query>`, `&&Query`) now needs `&*` or `.as_ref()`.
- `persia-engine` (breaking): `Cursor` has a new field, `relaxed` (`None` for step 0 of a cascade that stopped at L0, as
  every cursor of a search that did not relax), and `SearchHit` a private one with the same value, so it can
  no longer be built outside the crate.
- `persia-engine`: a sort led by the score with further keys prunes (ROADMAP 7.4.11; SPEC §7.4). A tie-break such as
  `["score", {"field": "updated_at", "order": "desc"}]` used to visit every match; it now skips, like `"score"` alone,
  the matches scoring below the worst kept hit (ties are still compared on the later keys), and rejects such a match
  before reading its columns. `search_request/score_then_newest` 724 → 514 µs. Results are unchanged.
- `persia-engine`: the memtable's views share their copies of a field's column keys and `keyword` column (ROADMAP
  7.5.7; SPEC §10.6). A request takes a new memtable view, and views of the same documents now copy a column once
  between them instead of once each; the memtable keeps one copy per field (the one of the most documents) and counts
  it in `Memtable::size_in_bytes`. `search_keyword_columns/sort_sku` 2.16 → 1.01 ms on the calling thread and 1.82 →
  0.56 ms on rayon's pool; the pool slowdown 7.5.5 left (the view's copy freed on the calling thread after the
  search) is gone. Results are unchanged.
- `persia-engine`: top-k pruning reaches conjunctions and `should` clauses beside `must` (ROADMAP 7.4.8; SPEC §7.3).
  A `bool` with several `must` clauses skips the ranges where its clauses' block bounds together cannot beat the
  worst kept hit (block-max AND), and one with `should` beside `must` also scores only documents holding a `should`
  clause where the `must` side alone cannot beat it (as Lucene's ReqOpt). A disjunction's `Matcher::block_bound` is
  now its clauses' block bounds summed, not its whole-list bound. Results are unchanged.
- `persia-engine`: faster numeric and `datetime` filters and sorts (ROADMAP 7.4.13, 7.5.6; SPEC §7.3, §7.4). A filter scan
  skips the FOR blocks whose bounds (minimum, and minimum plus `2^width − 1`) rule it out and takes whole those they
  rule in; a `bool` whose filters all read column keys (no `keyword` value, no `exists` on `text` or `keyword`) checks
  them per candidate when its `must` clauses match at most a third of a view (beside a `keyword` filter, a fifth: see
  the ROADMAP 7.4.16 entry below); a sort led by a numeric or `datetime` field (`missing: "last"`, no facet) skips blocks
  that cannot beat its worst kept hit and scores only the hits it keeps. Results are unchanged. New in
  `persia_engine::segment`: `KeyBlock`, `Overlap`, `NumericKeys::block`, `NumericColumn::select`,
  `Segment::select_keys`; in `persia_engine::view`: `KeyReader::block` and `SearchView::select_keys` (default methods).
- `persia-storage` (breaking): the manifest builder of `Container::compact` and `compact_into` returns
  `Result<Vec<u8>>`; an error fails the compaction before anything is committed.
- `persia-engine` (breaking): `Database::merge_step`, `finish_merges` and the other merge methods need
  `F: 'static` (they may compact, which renames through the container's `Vfs`). `MergeOutcome::Conflict` now means
  an input is gone or the schema changed, not that an input gained deletions.
- `persia-storage`: a compaction of a container whose WAL range is empty sets `wal_start` to the new Manifest frame's
  offset, as any commit does, instead of its end (SPEC §4.6 step 3); both are valid, so files written either way open.
- `persia-storage` (breaking): `Container::enable_mapped_reads` and `enable_mapped_reads_if_local` are `unsafe fn`.
  Their soundness rests on a precondition the container cannot check, now stated in a `# Safety` section: nothing
  outside Persia writes, truncates or hole-punches the file below the mapped `log_end` while a mapping lives, and the
  caller also rules out the two cases where Persia itself would: a second read-write container on the file in the
  same process where the writer lock is per process (NFS), and recovery truncating below the mapped `log_end` after
  a superblock slot was damaged (ROADMAP 0.6.8, ADR-0017).
- `persia-storage`: a failed remap after a commit or compaction logs a `tracing` warning (ROADMAP 0.6.7).
- `persia-server` is a placeholder until M11: it prints `persia-server: not implemented (M11)` and exits with status
  1, instead of exiting 0 without doing anything (ROADMAP 0.6.4).
- README and docs site: status comes from `PROGRESS.md` and the tree (`cargo xtask progress` rewrites the README's
  progress blocks; the site's status sentences come from `website/src/status.mjs`), the quickstart creates a database
  and searches it, and relaxation is described as design intent (M8), not a feature (ROADMAP 0.6.1–0.6.3).
- `persia-engine`: `CollectionViews::top_k` returns `search::ExecError` instead of `ReadError` (ROADMAP 7.6.2);
  `ExecError::is_corruption` replaces `ReadError::is_corruption` for its callers.
- `persia-engine`: `SearchView::column_keys` is a provided method over the new required `try_column_keys`, whose
  callback can stop the scan with an error (`Segment::try_column_keys` too). `ReadError` has an `Interrupted` variant
  and `SearchError` an `Interrupted` one; `SearchView::next_live` is a new provided method, the scan `match_all`
  walks (ROADMAP 7.6.3).
- `persia-engine`: `SearchView::terms_stepped` is a new provided method, `terms` with a callback a view calls for
  each term it tries; the memtable copies its terms and column keys 1024 at a time, so a deadline or a
  cancellation stops an expansion or a column scan over a large memtable (ROADMAP 7.6.5).
- `persia-engine`: an explained page takes each `bool`'s filter selections from the search's own matchers rather than
  selecting them again (`search_suite/explain_filtered` 1.42 ms → 566 µs; ROADMAP 7.7.3).
- `persia-engine`: `SearchView::deleted` returns a `Result`; `deleted_stepped`, `present_stepped`, `trues_stepped`,
  `norms_stepped`, `keys_stepped` and `keywords_stepped` are new provided methods. The memtable copies each of them in
  chunks, so a deadline or a cancellation stops a filter, sort, facet or scoring copy over a large memtable
  (ROADMAP 7.6.6).
- `persia-engine`: `TermSource::each_term` calls back with the memtable view's own count of a term
  (`stats::MemtableDf`, `search::EachTerm`), and `StatisticsProvider` has provided `expansion_df` and
  `expansion_kept`; `SearchView::as_memtable` names a memtable view, so a term walk over one (bare or interruptible)
  passes its counts. A `prefix` or `fuzzy` reads each distinct term's `df` once (a per-expansion memo, since
  replaced by the merged walk of the ROADMAP 7.4.15 entry below), takes a matching memtable view's count instead of
  counting it again, and caches only the terms it keeps (`search_expansion_collection/prefix/plan` 3.59 ms → 826 µs; ROADMAP 7.4.14).
- `persia-engine` (breaking): `TermSource::each_term` merges the views' term walks and calls back once per term, in
  byte order, with `stats::TermCounts` (the memtable view's count and the segments' summed `df`, `stats::SegmentsDf`)
  instead of `Option<MemtableDf>`. A walk that lists a term twice or out of byte order is now an error
  (`ReadError::Section`, a `TermDict` corruption) instead of a term passed twice. `StatisticsProvider::expansion_df`
  takes those counts, and a `SegmentStatistics`
  of exactly the walked segments adds them instead of looking each term up in every segment. New
  `SearchView::as_segment` (default method). `search_expansion_collection/prefix/plan` 844 µs → 716 µs;
  `search_top10_expansion` 4–6 % faster in an A/B (ROADMAP 7.4.15). Results are unchanged.
- `persia-engine`: a `bool` with a `keyword` filter beside column filters (a `range`, numeric `term`s) selects the
  `keyword` one as a bitmap and checks the column ones per candidate when its `must` clauses match at most a fifth of
  a view; with column filters only the share is now a third (was a quarter). Both are fitted on the new
  `search_top10_filtered_sweep` benchmark (`docs/benchmarks.md`); `search_top10_filtered/term/keyword_range_10pct`
  677 µs → 412 µs (ROADMAP 7.4.16; SPEC §7.3). Results are unchanged.
- `persia-engine`: a segment's `keyword_column` dictionary is decoded and checked once while the block cache keeps
  it (an entry beside the decoded blocks, bounded by the same capacity and dropped with the segment, SPEC §10.6), and
  a `MemtableView` copies a field's keyword column and column keys once and shares the copy, as its norms. New
  benchmark `keyword_columns`: a sort and a facet over a 10 000-value `keyword` field in 4 segments and a memtable,
  7.67 ms → 5.84 ms on the calling thread (ROADMAP 7.5.5). Results are unchanged.
- `persia-engine`: `SegmentWriter::finish` writes every section straight into the segment buffer as it encodes it,
  instead of holding each section and copying it in (ROADMAP 5.1.6): postings are grouped by term as 4-byte indices,
  term lists are measured in one pass from their bit widths and varint lengths, without encoding them (writing the
  `TermInfo` records, ROADMAP 5.1.7), and encoded in one pass per stream that writes them, FOR columns and FSTs are
  generated into the output. Its documentation states the memory a flush needs beyond the builder, for the flush
  threshold of M6; on a 20 000-document segment of 9.6 MB the heap peak above the builder (counting both buffers of
  each reallocation) drops from 43.0 MB to 21.0 MB (`tests/flush_memory.rs`, a counting allocator, ADR-0026).
  `segment/finish`, single runs measured together: 99.0 K documents/s, against 100.3 K before 5.1.6 and 96.2 K when
  the lists were encoded twice. Output is byte for byte the same.
- `persia-format`: `Writer::clear` empties a writer and keeps its buffer.
- `persia-engine` (breaking: new `SegmentError::TermTooLong` variant): a `text` field's tokens are limited to
  `MAX_TERM_LEN` (32 KiB, the `keyword` value limit) whatever the analyzer (ROADMAP 5.4.5, SPEC §5.3.1):
  `SegmentBuilder::add` rejects a document whose analyzer yields a longer token with `SegmentError::TermTooLong`, and
  `Segment::open` treats a `TermDict` path longer than that as corruption in a `text` field as in a `keyword` one, so
  the cost of walking any term dictionary at open is bounded. The built-in analyzers cut tokens at 255 bytes, so no
  segment they wrote changes. ADR-0027 records the rule (decision 12).
- `persia-engine`: `Segment::open` reads through one process-wide cache, `BlockCache::shared` (8 MiB), instead of an
  8 MiB cache per segment, so however many segments a process opens, the cache keeps at most 8 MiB of decoded blocks
  for all of them (ROADMAP 5.3.15; a block a reader is reading outlives its eviction: up to four per posting list,
  one per norms cursor); `Segment::open_with_cache` still takes any cache, and `Segment::cache` returns the one in use.
- `persia-engine` (breaking): `Segment::norms` returns `Norms<'_>`, which reads the `Norms` section a framed block at a
  time through the segment's block cache (ROADMAP 5.3.14) instead of copying and re-checking all `doc_count` bytes on
  each call. `Norms::get` and `Norms::length` return a `Result`: a corrupt block is reported when a norm in it is read.
- `persia-engine`: `NumericColumn::cursor`, `KeywordColumn::cursor` and `Norms::cursor` (ROADMAP 5.3.16) return
  readers for scans (`NumericCursor`, `KeywordCursor`, `NormsCursor`) that keep the block they last decoded to
  themselves: no lock and no allocation per value, and `KeywordCursor::ords` returns a slice of a buffer it reuses.
  Scanning every document of `segment_columns` (docs/benchmarks.md): 214 M numeric keys/s (`NumericColumn::key`: 32 M)
  and 59.5 M keyword ord lists/s (`KeywordColumn::ords`: 10.8 M); `NormsCursor` 1.2 G norms/s, where `Norms::get`, one
  cache lookup per call, reads 9.8 M/s (`segment_read/norms_*`): scoring should read norms through a cursor.
- `persia-format`: `ForBlock::decode_into` unpacks a whole FOR block into a `Vec`, about twice as fast as `iter`
  (`for_block/decode_into`), and `read_for_block` checks a block whose values may overflow with the same unpacker.
- `persia-engine`: `Postings::positions` decodes only the current document's positions (ROADMAP 5.3.13), reading its
  block's positions run forward and skipping the packed groups of documents passed over by their width byte, instead
  of decoding the whole run. Memory now follows one document's term frequency, and the 2^26-positions-per-block limit
  (a resource error beyond it) is gone.
- `persia-engine` (breaking): `NumericColumn` and `KeywordColumn` borrow their segment (`NumericColumn<'s>`,
  `KeywordColumn<'s>`) and read numeric keys and keyword ords from their FOR blocks on demand, through the block cache,
  instead of decoding a whole column (8 bytes per document) when opened (ROADMAP 5.3.12). Opening one decodes its
  presence bitmap and, for a keyword column, its dictionary. So `NumericColumn::key`/`get` and `KeywordColumn::ords`/
  `values` return a `Result` (a corrupt FOR block is reported when one of its values is read), and `ords`/`values`
  return a `Vec`. Each FOR stream keeps its last decoded block (a numeric column has one stream, a keyword column
  two: starts and ords), so a scan decodes each block once; a full scan is still slower than indexing the old `Vec` (30 M against 491 M numeric keys/s, `segment_columns`; ROADMAP 5.3.16).
- `persia-analysis` (breaking): `Tokenizer::tokenize`, `TokenFilter::apply`, `Analyzer::analyze`/`analyze_query` and
  `TokenLengthGuard::apply` take a `TokenStream` instead of `Vec<Token>`, and `SynonymMap::new` takes any term that
  converts into `Vec<Token>`. `TokenStream` keeps the strings of dropped and rewritten tokens, within bounds (at most
  4096 spare strings of up to 1020 bytes, and 4096 token slots once cleared), so analyzing value after value stops
  growing its buffers once it has grown; values beyond those bounds allocate again.
- `persia-engine`: the built-in analyzer list now comes from `persia-analysis` (`BUILTIN_ANALYZERS` lists name and
  version). `fr@1`, `de@1` and `it@1` now name the analyzers of ROADMAP 4.4.10 (see Added); files an earlier
  development build wrote with those names meant other chains (nothing was released with them) and must be reindexed.

### Fixed
- `cargo test` builds and passes in `persia`'s package (ROADMAP 10.5.14, ADR-0076 amended). `cargo package` strips
  the dev-dependency through which the workspace turns on `test-hooks` and `async` for the crate's tests, so the 34
  suites that need `internal`, `test-hooks` or `async` (30 of them not gated until now), the unit test and the 18
  doctests of the hidden layer are gated on the feature, and the `search` bench requires `test-hooks`; before,
  `cargo test` in the unpacked crate did not build. The workspace's test runs are unchanged (the same 548 tests of
  `persia`). For contributors, `just package-tests` (CI's new `package-tests` job) packages `persia` and the crates
  it is built from, runs `cargo test` in the unpacked package and type-checks every target with each other set of
  its features without `slow`, and `cargo test -p xtask` fails when a gate names a feature the workspace's test runs
  leave off.
- An FST node that holds no keys (other than an empty map's root) is corruption (ROADMAP 15.2.48, SPEC §5.3,
  ADR-0072 amended). `fst`'s stream walks every path, keyless ones too, and the structure check did not bound them: a
  few hundred bytes of such nodes behind valid checksums made the first query of a field (or the first `get`),
  `persia verify`, and prefix, fuzzy or range queries over that dictionary run for 2^60 steps. They now report the
  corruption at the FST's first use. `fst`'s writer never writes such a node.
- `persia-storage`: a read-write open no longer refuses a container whose last commit was cut at its first sync
  with one of its frames torn and a later one whole (ROADMAP 15.2.27, ADR-0014 amended, SPEC §4.4 and §4.5): a
  Segment or TombstoneSidecar frame after the stop belongs to step 1 of a commit whose superblock slot was never
  written, so it is not itself an acknowledged write whatever its `frame_seq`, and the tail is copied to a
  quarantine file and truncated instead of failing with `CorruptTail` until a caller asks for `Repair::Quarantine`
  (the copy is kept because such a frame may hold the only copy of records a damaged WAL frame held). A WAL frame
  behind such a frame, synced and so possibly acknowledged, still refuses the open as before, and so does a
  Manifest frame, which is appended only after the frames in front of it were synced. Found by a crash test; the
  state is reachable by any commit whose first step appends two or more frames and crashes with their pages written
  out of order. One shape of media damage is no longer refused: a database whose synced WAL frame was damaged after
  its sync, with only such step 1 frames behind it, now opens, and that frame's records are then only in the
  quarantine file. The open logs a warning naming the quarantine file, and `Db::quarantined` returns it (Added).
- `persia`: a create whose blob pack fails to open removes the new container while it still holds the writer lock
  (ROADMAP 10.2.7), not after releasing it: an open or a create racing it can no longer open the file being removed,
  or have a database it just created there removed. The writer lock is what keeps them out: on Unix the lock on the
  container file, on Windows `<name>.persia.lock` beside it, which a racing open or create finds taken until the
  database is dropped, after the removal. The removal is then made durable (the directory is synced), so a retry
  after a crash does not find the container either; a failed sync is reported with the pack error.
- Scores that overflow (a `constant_score` near `f64::MAX` under a `boost`, a `bool` summing large ones) saturate at
  `f64::MAX` instead of becoming `+∞`, in hits, rank scores and explanations (SPEC §7.2, ROADMAP 8.1.12).
- A relaxation step no longer counts again, against `max_expansions`, an expansion of an earlier step it holds itself:
  queries with many long words are no longer cut or skipped at L4 sooner than before the typo tiers (SPEC §7.1.3,
  ROADMAP 8.2.12).
- `persia-blob`: the remote GC sweep lists an expired upload again under the pin set's lock and keeps it when that
  listing differs from the first (a resume that staged and bound meanwhile, or a listing without `strong_list` that
  missed a fresh chunk); counted in `SweepReport::changed` (breaking: a new field; `SweepReport` is now
  `#[non_exhaustive]`; ROADMAP 9.5.10).
- `persia-storage`: `Container::side_files` no longer creates `<name>.persia.blobs.lock` when that file is absent. On
  Windows the pack lock is taken with `Vfs::lock_beside`, which creates the file; a listing now skips that call unless
  a regular lock file is already there. `sweep_stale_files` still creates it (ROADMAP 9.2.10, 9.2.15).
- `persia-blob`: a crafted pack can no longer make its open allocate up to the file's length: the open bounds each
  frame by its kind before reading it (ROADMAP 9.2.14).
- `persia-engine` (breaking: a new `DatabaseError` variant): a `put_batch` (or `put`) that ends early (a rejected
  document or record, or a flush that fails without poisoning) and whose sync of the documents before it then fails too
  reports the first failure with the sync failure added (`DatabaseError::ThenFailed`, its `source` and
  `DatabaseError::primary`). Before, the sync error replaced it, so the cause was lost (the database was still
  poisoned).
- `persia-engine`: `QueryCompiler::compile` reports `Compiled::truncated` for text that `max_text_len` cut to nothing
  when the limits do not admit the root query either. Before, the flag was dropped and the cut text looked complete.
- `persia-storage`: a `LocalStorage::put` or `put_if_absent` that failed and could not remove its temporary file left
  it locked for a moment when another thread spawned a child meanwhile, so the next `sweep_temporaries` reported the
  stale file in use and kept it. A failed write now unlocks the temporary file it leaves before closing it (ROADMAP
  2.3.12, ADR-0019 decision 7). Its errors keep both failures: the write's own error stays in the `source` chain
  (with its kind and OS error code: `put_if_absent`'s no longer becomes `Other` beside a failed cleanup), and the failed
  removal, and an unlock failure after it, are added to the message, never swallowed. A sweep (`sweep_temporaries`,
  `sweep_stale_files`) whose removal and then directory sync both failed now reports both, not only one. No data was
  at risk.
- `persia-storage`: `LocalStorage::temporaries` and `Container::side_files` could leave a stale temporary file
  locked for a moment after returning, when another thread of the process spawned a child meanwhile (the child holds
  a copy of every descriptor until its `exec`): a `sweep_temporaries` or `sweep_stale_files` right after reported the
  file in use and kept it. A listing, and a sweep whose removal failed, now unlock a file they keep before closing it
  (ROADMAP 2.3.11, ADR-0019 decision 7). No data was at risk: the sweep kept a file it could have removed.
- `persia-engine`: a document upserted while a merge of its old copy ran read as absent once the merge committed
  (`CollectionSnapshot::get`, `lookup`, and a read-only open beside the writer): the merge, catching up with the
  upsert (ROADMAP 6.5.9), keeps the old copy deleted in the merged segment, which goes last, and the lookup stopped
  at the newest segment holding the id. It now passes deleted copies (ROADMAP 6.5.13, SPEC §8.3). The data was never
  lost: searches saw the document, and the fixed build reads it.
- `persia-engine`: `Database::put_batch` makes a batch visible only once it is durable at its level; before, the
  documents ahead of the last were visible once buffered, and a failed sync left readers seeing documents a reopen
  might not have (ROADMAP 6.3.12, SPEC §8.2.1).
- A search no longer drops a hit whose segment index is missing from the views
  (`RequestError::HitSegment`). A memtable keyword whose term has no ordinal is
  `ReadError::Section`, not ordinal 0. A keyword ordinal with no bytes is the same error, not an
  empty value. A memtable docid past the view is `ReadError::DocOutOfRange`, not a missing keyword.
  Sort values of a type the key did not produce are `RequestError::MismatchedSortValue`, not a tie.
  A `search_after` cursor from another snapshot, collection or memtable view is
  `RequestError::CursorView`.
- `persia-storage`: dropping a writer releases the container's writer lock before the file is closed (ROADMAP 6.6.11,
  SPEC §4.5.1). `flock` stays held after `close` while any duplicated or inherited descriptor is open, so a second
  `Database::open` in the same process could fail with `container is locked by another writer` for as long as
  another thread's `fork` (a test child, between `fork` and `exec`) still had a copy. Drop unlocks explicitly.
  Merge workers are joined first; they do not hold the container file.
- `persia-engine`: a postings block whose documents have a norm below its Skip `min_norm` no longer ranks or drops
  hits silently under pruning (ROADMAP 7.4.10, SPEC §7.3): scoring such a document is a `ReadError::Section` corruption
  of the field's `Norms`, whatever the strategy. (A frequency above the block's `max_tf` already was one, at block
  decode.) The `segment` fuzz target now searches every input under each strategy.
- `persia-engine`: acknowledged writes no longer get lost after two crashes in a row (ROADMAP 6.6.9, SPEC §8.6). A
  commit cut after its Manifest frame left that Manifest after `log_end`. Opens used to stop replay there, so the WAL a
  later writer logged behind it was dropped by the open after that writer's crash — a read-only open and `persia
  verify` included, with no error. A writer's open now replays past such a Manifest, then commits once, flushing
  nothing, so `log_end` moves past it. A read-only open replays past it too while a fresh read of the superblock
  still leaves it after `log_end`, and still stops when that read names the frame as the committed manifest (a
  writer committed during the scan). A file already in that state gets its records back at its next open.
- `persia-engine`: a read-only open (and `persia verify`) beside a live writer no longer fails with
  `ReplayError::UnknownCollection` when the writer creates a collection and logs to it while the reader's tail is
  scanned. Replay stops at the first Manifest frame after the loaded `log_end` whose `seq` is newer and which a fresh
  superblock read names as the committed manifest, so the snapshot stays the one the open loaded (SPEC §8.6, ADR-0033).
- `persia-storage`: a read-only open whose corrupt-tail classify races a writer's truncation no longer fails with an
  I/O error; `stale_tail` stays clear.
- `persia-engine`: `ReadOnlyDatabase::verify` on a container whose read-write open already quarantined and truncated
  a garbage tail reports `Tail::Clean` instead of `CorruptTail`.
- `persia-storage`: a read-only `Container::open` beside a writer in another process no longer fails spuriously: with an
  I/O error when the writer's recovery truncated a torn tail under its scan (and perhaps appended again), or with a
  false "superblock does not fit the container" when the writer committed between its look at the file length and its
  read of the slots (SPEC §4.5.1).
- `persia-storage`: directories are synced on Windows too (`FlushFileBuffers` on a directory handle), so an acknowledged
  local-backend write or container create survives a machine crash there (SPEC §4.5.2).
- `persia-storage`: on Windows the container writer lock is on `<name>.persia.lock` beside the container, so readers
  are no longer locked out while a writer is open (SPEC §4.5.1).
- `persia-storage`: a local-backend object whose path is longer than `PATH_MAX` allows (1023 bytes on macOS and the BSDs, 4095 on Linux) is `InvalidInput`
  (`KeyDefect::PathTooLong`) instead of an I/O error.
- `persia-engine`: `Segment::open` checks the structure of each `TermDict` and `IdMap` FST before the `fst` crate reads
  it, so a crafted FST behind a valid CRC is a corruption error instead of a panic or an endless stream (SPEC §5.3).
  An `IdMap` or `keyword` `TermDict` with a path longer than the longest id or keyword value is corruption too, so a
  small FST cannot make open stream for hours (SPEC §5.3.1, §5.3.6); a `text` field's `TermDict` too since its terms
  have a length bound (ROADMAP 5.4.5, see Changed).
- Website: the article column is centered between the left nav and the narrow "On this page" rail, at Starlight's 45rem reading width.
- Website: the "On this page" rail is a fixed width at the viewport edge, and long headings wrap inside it.

### Format
- **`0.1.0-alpha` writes format 1.0, which is unstable until Persia DB 1.0** (SPEC §15; `docs/stability.md`): the
  container header's `format_major` 1 and `format_minor` 0 (SPEC §4.2), segments of format 1.0 with the footer's
  `incompat_flags` bit 0, `skip_pairs`, set (SPEC §5.1), and version 1 of the manifest, the WAL chunk, the
  tombstone sidecar, the blob manifest, the blob pack file and the reader lease record. The entries below describe
  each layout; all of it is new in this release. No release before 1.0 promises to read a file another release
  wrote.
- Segment `Skip` entries carry the block's **bounding pairs** (SPEC §5.3.2, §7.2, §7.3; ADR-0071; ROADMAP 15.2.33):
  a 48-byte entry with up to four `(tf, norm)` pairs that together cover every document of the block (the frontier,
  merged when longer), in place of the 40-byte entry's one `max_tf`, `min_norm` pair taken from different documents.
  The largest of the pairs' scores is the block's bound for block-max WAND, exact under any statistics and tight
  (the score a document of the block has) where the old bound was not. The segment footer's `incompat_flags` gets
  its first bit, 0 `skip_pairs` (SPEC §5.1), set on every segment this build writes; builds before this one refuse
  such a segment as unsupported, and this build reads both layouts (the frozen `segment/v1.0/basic.pseg`,
  `multiblock.pseg` and the `database/v1.0` files written before are kept and opened; `basic-skip-pairs.pseg`,
  `multiblock-skip-pairs.pseg`, `blob-ref-skip-pairs.persia` and `emptied-skip-pairs.persia` pin today's writer).
  SPEC §7.3's corruption rule gains a check: a scored document above its block's pairs fails the search. The
  TermInfo record is unchanged. `persia segment inspect` prints `incompat_flags` and each block's pairs.
- Reader lease record (SPEC §9.3, ADR-0054): a new file kind `<name>.persia.blobs.leases/<id>.lease`, magic `PRLS`,
  version 1, 64 bytes with a CRC32C. Golden files in `tests/fixtures/blob-lease/v1/` (ROADMAP 9.2.16).
- Blob manifest (SPEC §9.1.1): `flags` bit 0, `INLINE`, is now set on an inline blob's manifest, which holds the
  one-chunk blob's bytes: `80 + size` bytes, `upload_id` 0 (ROADMAP 9.3.3, ADR-0050). Readers built before this
  change reject such a manifest with `UnsupportedFlags`.
- Blob pack file `<name>.persia.blobs` v1 (SPEC §9.3, ADR-0049): magic `"PERSIAB\x01"`, superblock slots with a pack
  `generation` and `pack_id`, and frame kinds 6 `BlobChunk` and 7 `BlobIndex` (SPEC §4.4), which container readers
  skip like unknown kinds. Golden files in `tests/fixtures/blob-pack/v1/`.
- Blob manifest encoding 1 (SPEC §9.1.1; ADR-0035): `PBLM` magic, encoding version, `flags` (reserved), `blob_id`,
  `size`, `chunk_size`, `upload_id`, one CRC32C per chunk, CRC32C trailer; `76 + 4·n` bytes. Golden files in
  `tests/fixtures/blob-manifest/v1/`.
- Tombstone sidecar encoding 1 (SPEC §8.3; ADR-0030): `PTMB` magic, encoding version, `segment_id`, sidecar version,
  `doc_count`, deleted count, the deleted docids as a portable roaring bitmap, CRC32C trailer. Golden files in
  `tests/fixtures/tombstones/v1/`.
- Segment format 1.0 (SPEC §5.1, §5.3; ADR-0027): footer with a `PSEG` locator (up to 1 MiB; statistics, section
  table, id range, CRC32C), section kinds 1–12 (all block-framed but the two FSTs, which carry a CRC32C trailer),
  56-byte TermInfo records (with per-term `max_tf` and `min_norm`), `tf − 1` frequencies aligned with postings blocks, 40-byte skip entries, per-block position
  runs with a gap of 100 between values, Lucene `SmallFloat` norms, tagged columns (FOR numeric, roaring bool,
  dictionary + ords keyword) and record arrays for rows, ids and blob references. Golden segment in
  `tests/fixtures/segment/v1.0/`.
- WAL chunk encoding version 1 (SPEC §8.2.1; ADR-0028): magic `PWAL`, `version`, `record_count`, then records of
  `body_len`, body (`op` put/delete, the collection name, the document encoding or the id) and a CRC32C each; at most
  64 MiB. Golden chunks in `tests/fixtures/wal/v1/`.
- Manifest encoding version 1 (SPEC §8.7; ADR-0024): magic `PMNF`, fixed-width little-endian scalar fields, and
  variable-length segment entries (id, doc count, size, object or frame location, optional tombstone sidecar),
  schemas as JSON with pinned ids and analyzer versions, CRC32C trailer. Golden files in `tests/fixtures/manifest/v1/`.
- Document encoding for `DocStore` rows (SPEC §6.4.2; ADR-0023): a deterministic CBOR subset (definite lengths,
  shortest arguments, 64-bit floats, sorted keys), `array(5)[version 1, id, blob reference, fields by id, extra
  fields]`. Decoders reject anything non-canonical. Pinned by golden vectors.
- Integer codecs for segment sections (SPEC §4.1, §5.2.1; ADR-0004): zigzag signed varints, delta coding of
  sorted docids, 128-value bit-packed blocks (SIMD-BP128 layout), postings full and tail blocks, and
  frame-of-reference blocks with order-preserving keys for numeric columns.
- Checksum and hash primitives (SPEC §4.1): CRC32C (one-shot and streaming), xxh3-64/128 (seed 0), and
  `Checksummed<T>` for fixed-size structures whose CRC32C field covers the rest of the region (SPEC §4.2, §4.3).
- Block codecs (SPEC §5.2; ADR-0005): codec byte `0 = None`, `1 = Zstd` (one zstd frame with declared content
  size), with a decompression-bomb guard on every decode.
- Block framing of segment sections (SPEC §5.2; ADR-0006): 16-byte block header (CRC32C, codec, lengths), fixed-size
  blocks over a byte stream, and a CRC-protected block table that records the block size (the bomb limit) and
  each block's end; corrupt blocks are reported with their index. The section table has no `codec` field.
  A block table can be opened from the section's tail alone and blocks decoded from separately fetched bytes
  (object storage). Decoding errors now separate corruption from caller errors and from running out of memory
  (an unallocatable decompression buffer is no longer reported as corrupt data).
- Container header and superblock (SPEC §4.2, §4.3; ADR-0007): `Header` (magic, format version, feature flags,
  database id, page size) and double-buffered `Superblock` slots with CRC32C, and selection of the active slot. An
  unknown `format_major` or `incompat_flags` bit is a new `Unsupported` error class rather than corruption; unknown
  `rocompat_flags` bits open the container read-only; reserved bytes must be zero; two valid slots with the same
  `seq` but different contents are corruption. Each slot is a full 4096-byte page (A at 4096, B at 8192, first frame
  at 12288) so one bad sector cannot lose both (ADR-0008); `page_size` is an advisory alignment hint; a writer never
  lowers `format_minor`.
- Frames (SPEC §4.4; ADR-0009): encode and validate the checksummed records after the superblock, with 8-byte
  padding, a kind registry whose unknown kinds are skipped, and optional zstd payloads that carry their uncompressed
  length and decode under a caller-supplied bomb limit. A frame scanner stops at the first invalid frame and reports a
  clean end, a torn tail (only zeros or nothing follow), corruption (non-zero bytes follow) or a frame with unknown
  flags, which is `Unsupported` and never truncated.
- `frame_seq` (SPEC §4.4; ADR-0013): numbers a container's frames contiguously from 1, continuing across rewrites;
  the superblock gains `next_frame_seq` at offset 48, and recovery treats a frame that breaks the run as corruption.
  The container reader checks the superblock's offsets against the file (SPEC §4.3).

<!--
Sections per release, in this order, only when non-empty:
### Added / ### Changed / ### Deprecated / ### Removed / ### Fixed / ### Security / ### Format
-->

[Unreleased]: https://github.com/tomiok/persiaDB/compare/v0.1.0-alpha...HEAD
[0.1.0-alpha]: https://github.com/tomiok/persiaDB/releases/tag/v0.1.0-alpha
