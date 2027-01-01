# ADR-0078: Cloud backends live in `persia-cloud`: object_store on a private tokio runtime behind a synchronous `Storage`, Persia's own HTTP client, outside the embedded stack

- Status: proposed
- Date: 2026-12-23
- Related: SPEC §3, §10.1, §10.1.2, §10.2, §10.3, §10.4, §17; ROADMAP 12.1.1–12.1.32, 12.3, 12.4, 12.5, 13.0; ADR-0001,
  ADR-0003, ADR-0012, ADR-0063, ADR-0064 (its "Cloud backends and 0.6.11" consequence, owner decision o)

## Context

ROADMAP 12.1.1 asked for an "async `Storage` implementation over `object_store` + sync bridge for the engine" in
`persia-storage`. ADR-0064 item 10 forbids an async runtime (tokio, async-std, smol, an executor) in the resolved
dependency graph of every embedded crate (`persia`, `persia-engine`, `persia-blob`, `persia-storage`, `persia-format`,
`persia-analysis`, `persia-cli`, `persia-docs`, `persia-engine-tests`), and `cargo xtask check-deps` enforces it
(ROADMAP 0.6.11).
`object_store` needs tokio. ADR-0064's consequences left the choice to M12's step 0.

A read-only investigation (an investigator of the repository, of `object_store` and of runtime-free alternatives; a
designer; a verifier of every claim; a critic) laid out the options on 2026-12-23:

| | a crate of its own over object_store + a private runtime | a runtime-free synchronous client with hand-written signing | cloud only in `persia-server` | a `Storage` hook only |
|---|---|---|---|---|
| ADR-0064 item 10 | kept now; one guarded edge later | kept | kept | kept |
| New crates (transitive) | ~135 (variant below) | ~26 | ~114, in the server | 0 |
| Code Persia writes | 1.5–2.5k lines | 5.5–8k+ lines (IMDSv2, STS XML, Azure MSI, GCS JWT, pagination, a pool, a security review) | ~1.5k | ~0.3k |
| Embedded `s3://` | after 12.3 | after 12.3 | never | the user brings a backend |
| 12.4 / 12.5 | HTTP/2, a request can be cancelled | blocking calls, no cancellation | poor | poor |

Two facts held for every option: **12.1.1 alone does not make `Db::open("s3://…")` work** (every engine open takes a
single-file `Path`; a database on a `Storage` is 12.3, a replica 12.5), and **shipping network code in a release
binary changes `scripts/dist.sh`** (its `WINDOWS_DLLS` allowed no `ws2_32` then; the server's TCP listener added it,
ROADMAP 13.0.4). Neither is needed in 12.1.

## Decision

The owner decided on 2026-12-23:

1. **A new crate `persia-cloud`** (`crates/persia-cloud`, `publish = false` until `persia` depends on it) holds the
   cloud backends. It depends on `persia-storage` and implements its synchronous `Storage` trait: `CloudStorage`.
   It is **not** an embedded crate: no embedded crate depends on it, so the no-async walk of `check-deps` is
   unchanged and ADR-0064 item 10 holds as written.
2. **Its public API names no `object_store`, tokio, reqwest or rustls type.** What a caller gives is a
   `persia_storage::CloudUrl` (SPEC §10.2, ROADMAP 12.1.2) and `CloudOptions`. A runtime-free backend (the second
   option above) can therefore replace it later behind the same `Storage` seam without a change to callers.
3. **How `persia` reaches it is decided at 12.3 or 12.5** (ROADMAP 12.1.13), when the facade first opens a database
   on a `Storage`: either an optional `cloud` feature of `persia` with a guarded barrier on exactly that edge in
   `no_async.rs` (the intended direction: `Db::open("s3://…")` keeps zero friction), or a facade hook that takes a
   `Storage`. Until then ADR-0064 item 10 is untouched and only its "Cloud backends and 0.6.11" consequence is
   resolved, by this ADR.
4. **Threads.** Each `CloudStorage` owns one tokio `current_thread` runtime, **built, driven and dropped only on its
   own thread**, named `persia-cloud-io`, started at open. tokio panics when a runtime is dropped on a thread that
   runs another runtime's tasks, and a `Storage` can be dropped anywhere (in a user's `async fn`, in the server), so
   no other thread ever owns or drops it. Its blocking pool, which runs only name resolution, is capped at 2 threads
   named `persia-cloud-blocking`.
   - **A call** runs its future with `Handle::spawn` and waits on a std channel. The caller's thread never calls
     `block_on`, so a synchronous call made from inside another runtime's task does not panic: it blocks that thread,
     as the local backend's file I/O does.
   - **A dead driver never hangs a caller.** If the runtime is gone (closed, or its thread panicked), the task and
     its sender are dropped, and the call fails at once with an `Io` error naming the stopped thread.
   - **`Drop`** sends a stop signal and waits for the thread up to 5 s (a channel and `recv_timeout`, as ADR-0064
     item 6), then joins it; past the bound it detaches the thread and logs with `tracing::error!`. It never panics.
     Name resolution stuck in `getaddrinfo` can outlive the bound: those are the pool's threads, which hold no handle
     to a store (the 2026-11-30 amendment of ADR-0064 is the precedent for threads a close does not join).
   - **After `fork`** the child has no driver thread: every call of a store opened before the fork fails with an `Io`
     error (the process id is kept at open and compared), never a hang.
   - One runtime per store: a process with many open stores has as many parked threads (ADR-0064's consequence for
     the maintenance thread). A shared runtime would be a later change behind the same API.
5. **Persia owns the HTTP client (variant "h").** `object_store` is built with its `aws-base`, `gcp-base`,
   `azure-base` and `ring` features plus `reqwest` (for its `HttpService` over `reqwest::Client`), and Persia's own
   `HttpConnector` builds the `reqwest::Client`: rustls on the **ring** provider (`rustls-no-provider` in reqwest,
   ring installed as the process default when none is), HTTP/2, **retries off** (`reqwest::retry::never()`), and
   Persia's timeouts. So:
   - no `aws-lc-sys` and no `cmake` build (a scratch `cargo tree` on 2026-12-23 found neither; ring is the one C
     build);
   - object_store's own retries are off too (`RetryConfig` with no retries), so **Persia's `RetryPolicy` is the only
     retry loop** (SPEC §10.1: injectable clock, seeded full jitter). One transport attempt can still be applied and
     reported as failed: the ambiguity rule of `put_if_absent` (SPEC §10.1) stays.
   - S3 and GCS delete with one request per key (their bulk calls are off: a per-key failure in a 200 body would
     never be retried); Azure's library has no such switch, ROADMAP 12.1.17;
   - the connector reads `allow_http` from the options object_store hands it, so the libraries' credential clients
     reach the instance metadata endpoint (`http://169.254.169.254`) while the store's own client keeps its setting;
   - ring is installed as the process's default rustls provider when none is (reqwest needs one), with the effects
     on a host process SPEC §10.1.2 states;
   - one rustls crypto provider across the workspace: ring. `deny.toml` bans `aws-lc-rs` and `aws-lc-sys`, and
     `openssl`, `openssl-sys` and `native-tls`. 13.0 (tonic) keeps to ring.
6. **Dependencies.** `[workspace.dependencies]`: `object_store = "=0.14.3"` (exact: 0.14.3 raised its MSRV in a
   patch release; revisited when the crate is published), `tokio` (`rt`, `net`, `time`, and `sync` for the reply
   channel of a call), `reqwest` (`0.13.5`, `rustls-no-provider`, `http2`), `rustls` (`ring`, `std`, `tls12`, `logging`), `ring`. `check-deps`: `ALLOWED`
   gains `("persia-cloud", &["persia-storage"])`; a `CLOUD_ONLY` tier allows `object_store`, `reqwest` and `ring` in
   `persia-cloud` only, `rustls` in `persia-cloud` and the binaries (`persia-server`, `persia-cli`), and tokio in
   `persia-cloud` and `persia-server`. The no-async walk is unchanged.
7. **Errors** (SPEC §10.1.2 has the table). object_store's errors map to the kinds of SPEC §10.1; a 5xx, a 429, a
   timeout and a connection failure are `Transient`; a 409 on a plain `put` is `Transient`; an `AlreadyExists` whose
   read-back finds nothing is `Transient` (the conditional write conflicted with one in flight, S3's
   `ConditionalRequestConflict`), so no response body is parsed for it. 401 and 403 are `Io` errors of kind
   `PermissionDenied` until ROADMAP 12.1.7 adds a kind of their own.
8. **Capabilities.** `conditional_put` is claimed for the providers' own endpoints. With an overridden endpoint
   (MinIO, a gateway, an emulator), a store that ignores `If-None-Match` would let two writers both see `Created`, a
   double commit: it is claimed only when the options say so (`CloudOptions::conditional_put(true)`); ROADMAP 12.1.4
   adds detection (a probe at a writer's open). `strong_list`: yes for S3, GCS and Azure (all list read-after-write
   today); `append`: no.

Also decided, in SPEC first and in leaves of their own (ROADMAP 12.1.4–12.1.21):

- a bucket or container that does not exist is never `NotFound` or an empty listing (12.1.6), the cloud form of
  SPEC §10.1.1's "a missing root is `Io`";
- 401/403 get the kind `Denied`, and `persia-storage`'s `ErrorKind` becomes `#[non_exhaustive]` in the same change, a
  breaking change of that crate (12.1.7);
- an idle (read) timeout, not object_store's 30 s for a whole request, which fails every large object on a slow
  link; the request budget is defined in SPEC before 12.1.5 is written. The interim client (reqwest's read timeout)
  still limits an upload to 30 s until its response headers: SPEC §10.1.2 says so, and 12.1.5 replaces it;
- credentials: object_store's chains with an injected environment; a Persia reader of the AWS shared config and
  credentials files (12.1.8); SSO, `credential_process` and GCP `external_account` after v1.0 (12.1.9).

## Amendment (2026-12-24, ROADMAP 12.1.3–12.1.5)

The owner accepted a read-only design (a designer and an adversarial verifier per area: credentials, secrets,
conditional create, timeouts, budget and tracing; a synthesizer) on 2026-12-24. It changes decisions 5, 7 and 8 and
the "also decided" list; SPEC §10.1, §10.1.2, §10.2 and §10.3 have the rules.

- **Decision 5: Persia also owns the HTTP service.** reqwest has no idle timeout: its `read_timeout` runs from a
  request's start, the upload included, to its response headers, and its `timeout` limits a whole request. Persia
  therefore implements `object_store`'s `HttpService` over its `reqwest::Client`: the request body goes out in pieces
  of at most 64 KiB, a watchdog fails a request that makes no progress in either direction for the idle timeout, and
  each piece of the response body is timed. `http-body` (already in the graph through reqwest and hyper) becomes a
  direct dependency of `persia-cloud`, approved by the owner. The client also follows no redirect and sends no
  `Referer`, so no signature or SAS query reaches another host. Options: `connect_timeout` (5 s) and `idle_timeout`
  (30 s), never a whole-request limit; the credential clients' 1 s for the instance metadata endpoints is kept as the
  smaller of 1 s and the connect timeout.
- **Decision 7: errors.** A 501 to a conditional create is `Unsupported`; any other 501 stays `Io`. A response the
  HTTP stack cannot parse and an HTTP/2 reset are `Transient`. An error's text never holds library text (a response
  body, a URL, a header): Persia classifies the library's error, then keeps the operation, key, status and transport
  cause only.
- **Decision 8: detection is deferred.** No writer open exists yet (a database on a `Storage` is ROADMAP 12.3.7), and
  the engine sees only `dyn Storage`, so a probe has nothing to hook into. An explicit `conditional_put(true)` is
  trusted; the probe and its hook are ROADMAP 12.1.29.
- **Credentials** (12.1.3): Persia reads an injected `Environment` (by default a snapshot of the process's), only the
  variables SPEC §10.3 lists, and gives the library explicit settings, never its `from_env` readers; the reads the
  libraries still make from the process are listed in SPEC §10.3 (ROADMAP 12.1.22, 12.1.24). Persia selects the proxy
  itself. The Azure CLI credential is never used.
- **The request budget** is a deadline on one call's retries (`RetryPolicy::run_within`, `Clock::monotonic`, both
  additive in `persia-storage`), unlimited unless `CloudOptions::request_budget` sets it. It is not a wrapper over
  `Storage`: the retry loop runs inside `CloudStorage`, where a wrapper cannot reach it. The wrapper,
  `persia_storage::TracedStorage`, traces each call; the retry loop traces each retry.
- **No breaking change to `persia-storage` in 12.1.3–12.1.5** (owner, 2026-12-24): a reason on `Error::Unsupported`
  (naming the provider and `CloudOptions::conditional_put`) moves into ROADMAP 12.1.7, which already breaks that
  crate; a `warn` event names them until then.

## Amendment (2026-12-31, ROADMAP 12.1.6, 12.1.7, 12.1.18)

The breaking change of `persia-storage` the amendment above put off, approved by the owner on 2026-12-31 (part 44):

- **`Error::Denied`** (`ErrorKind::Denied`) for a 401 and a 403: a caller can tell credentials to fix from a disk to
  look at, by kind alone. A local file's permission error stays `Io`. `persia` maps it to a code of its own (ADR-0063,
  amended the same day).
- **`Error::Unsupported` carries a reason**, in the backend's words, and `Storage::unsupported_reason` gives it to a
  caller that sees the capability missing and makes no call, as persia-blob does. It is a provided method, so a backend
  without anything to say compiles unchanged; the wrappers of the published crates forward it (some
  test-only ones do not). The `warn` event stays.
- **`ErrorKind` is `#[non_exhaustive]`**, so the next kind breaks no one. What that costs, the compile error a mapping
  got for a kind it does not know, a test over `ErrorKind::ALL` gives back.

Two places where Persia reads a provider's answer itself, both checked against real servers (ROADMAP 12.2.4):

- **The error code** (12.1.6; decision 7 above kept only the status). The library keeps a failed response's body, and
  Persia takes the first `<Code>` from it, only if it is on a fixed list: the text shown is Persia's own, so the rule that
  no body text reaches an error stands. Matching the library's message instead would tie the mapping to its wording. Where
  the library keeps no body (a HEAD, Azure's Blob Batch), one read of the object asks again, after a 404 only.
- **A listing's foreign names** (12.1.18) are cut out of the XML in Persia's `HttpService`, before the library parses the
  page: the library has no hook for a name it refuses, and one such name failed the whole listing. The filter cuts whole
  entries, only when it has read a name that is no `Key`, and leaves everything else for the library to parse or refuse.
  Listing without the library was the alternative: signing, paging and three formats of its own.

## Consequences

- No embedded crate gains a runtime, and `persia`'s build, MSRV job and release binaries are unchanged in 12.1.
- `cargo test --workspace` and `clippy --workspace --all-features` (so `just check`) now compile reqwest, hyper,
  rustls and ring: a longer cold build on the machines that run them, no new tool (no cmake).
- `CloudStorage::open` makes no request but builds two HTTP clients (the store's and the library's credential
  client), each loading the platform's certificates: about 33 ms in a debug build (measured in the 12.1.1
  integration pass). A process opens few stores; one that opens many would want a shared client.
- The production transport (TLS, the platform verifier) is not exercised by an emulator, which speaks plain HTTP:
  ROADMAP 12.1.10 adds a localhost TLS smoke test or a nightly real-cloud job.
- The synchronous `Storage` has no cancellation and no batched reads, which 12.4's hedging and 12.5's bounded close
  need: ROADMAP 12.1.11.
- The conformance suite of `persia-storage` (`tests/conformance/`) is included by path in `persia-cloud`'s tests,
  which works only inside the workspace; where it lives once `persia-cloud` is published is part of 12.1.13.
- Cloud backends in the `persia` CLI and the server binary change `scripts/dist.sh` (`crypt32` at least, beside the
  `ws2_32` the server's listener added in ROADMAP 13.0.4 and the `bcrypt` and `advapi32` its TLS added through
  ring's random source in ROADMAP 13.0.11; the real set from a Windows build): decided
  with 12.5.4 and 13.0 (ROADMAP 12.1.14), not here.

## Alternatives considered

- **A runtime-free synchronous client in `persia-storage`** with hand-written S3 SigV4, Azure SharedKey and GCS
  OAuth (a JWT signed with RS256), and every credential chain of SPEC §10.3. No runtime, the fewest crates, the best
  determinism, but 5.5–8k lines or more of security-sensitive code before the first provider, and blocking calls
  that 12.4's hedging cannot cancel. Kept as the replacement behind the same seam (decision 2) if the dependency
  cost ever outweighs it.
- **object_store with its default `aws`, `gcp` and `azure` features.** Fewer lines of Persia's, but `aws-lc-sys`
  (a `cmake` build on every cold `just check`) and transport retries inside reqwest and hyper that no injectable
  clock reaches.
- **Cloud only in `persia-server`.** Embedded `s3://` would never work, against SPEC §10.2 and §10.5.
- **A `Storage` hook only, no built-in backend.** Every user would write a backend; against zero friction.
- **Changing ADR-0064's rule wholesale** (tokio behind a `persia/cloud` feature). The walk cannot express a feature
  carve-out today (it reads unified `--all-features` metadata), and the rule would be gone for every crate.
- **`block_on` on the caller's thread** instead of a thread of the store's own: it panics inside another runtime.
