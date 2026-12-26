# Embedded SDKs for Go and TypeScript

**Design only. Nothing here is implemented, and nothing here opens a database.**

Persia DB is an alpha. The bindings are not started. The public Rust API they will wrap exists: the
`persia` crate has `Db`, `OpenOptions`, `Collection`, `SearchRequest`, blobs, and `Error` / `ErrorCode`. Its
whole surface is [`crates/persia/public-api.txt`](../../crates/persia/public-api.txt). The core's first release is
`v0.1.0-alpha`; no binding is published. Live status is [`PROGRESS.md`](../../PROGRESS.md).
When this directory and [`SPEC.md`](../../SPEC.md) disagree, the SPEC wins.

The decision this design follows is [ADR-0018](../adr/0018-embedded-sdk-bindings.md).

## Who this is for

Everyday Go and TypeScript developers who want the embedded database: open a file, index documents, get
ranked results. They are not expected to know Rust, the segment format, or cgo beyond what `go build` does
for them.

Two other audiences are explicitly secondary:

- Rust callers use the `persia` crate directly (ROADMAP M10). The bindings do not wrap that crate in a
  second Rust API.
- Operators of a cluster use the network clients (SPEC §13.2, ROADMAP M14): `sdk/rust` (`persia-client`)
  and `sdk/go` (`persia-go`). Those speak gRPC to `persia-server`. They are a different product, on
  different paths, and they are also not started.

## What exists today

| Piece | State | Where |
|---|---|---|
| Embedded facade `persia` | `Db` (open, close, collections, commit, refresh, backup, blobs), `OpenOptions`, `Collection` (put, `put_batch`, delete, get, search, JSON and `serde` forms), `SearchRequest`, `Error` / `ErrorCode`. With the cargo feature `async`: `AsyncDb`, `AsyncCollection` (ADR-0064). Released as `0.1.0-alpha` on crates.io. | [public-api.txt](../../crates/persia/public-api.txt), [src](../../crates/persia/src/) |
| Engine | Implemented in `persia-engine`: segments, WAL, commit and recovery, merges, query, scoring, relaxation. Synchronous; it reaches I/O only through `Storage`. | [persia-engine](../../crates/persia-engine/src/lib.rs) |
| Analysis | Implemented in `persia-analysis`: tokenizers, normalizers, stemmers, analyzers (SPEC §6.3). | [persia-analysis](../../crates/persia-analysis/src/lib.rs) |
| Blobs | Implemented in `persia-blob`: the content-addressed blob store, with upload staging (ADR-0034). The facade has `Db::put_blob`, `get_blob`, `get_blob_range` and `Collection::put_with_blob`. | [persia-blob](../../crates/persia-blob/src/lib.rs) |
| CLI | The `persia` binary (`persia-cli`): `verify`, `container`, `store`, `inspect`, `dump`, `compact`, `gc`, `import`, `search`, `stats`, `bench`. | [main.rs](../../crates/persia-cli/src/main.rs) |
| Proto, server | `persia-proto` has the protocol v1 (`persia.proto`, SPEC §12.2) and its committed generated code (ROADMAP 13.0.1–13.0.3). `persia-server` is a gRPC server in development (ROADMAP 13.0): it serves `Commit`, `Stats`, the collection admin calls, the document calls `Put`, `Delete` and `Get`, `Search`, and the unary blob calls `PutBlob` and `GetBlob`, at most 16 MiB of data each (13.0.4, 13.0.18, 13.0.5, 13.0.6, 13.0.7), and has no blob streaming (11.2.5), authentication or TLS yet (13.0.11). The `persia-server` in the `v0.1.0-alpha` archives is the earlier stub: it prints that it is not implemented and exits with status 1; it answers only `--version`. | [proto](../../crates/persia-proto/src/lib.rs), [server](../../crates/persia-server/src/main.rs) |
| On-disk codecs | Implemented in `persia-format`: header, frames, checksums, integer blocks, `BlobId` / `BlobRef`. | [persia-format](../../crates/persia-format/src/lib.rs) |
| Storage | `Storage` trait, memory and local backends, the single-file container, mapped reads. A read-only open maps its container and blob pack on a local disk by default, except on Windows; a read-write one maps neither (SPEC §4.7, ADR-0017 amended). | [persia-storage](../../crates/persia-storage/src/lib.rs), [`Storage`](../../crates/persia-storage/src/storage.rs) |
| `persia-ffi`, `sdk/` | Not created. | SPEC §13, ADR-0018 |

Format version is 1.0, frozen since `v0.1.0-alpha`, with no compatibility promise until the v1.0 release (SPEC §15).
[`FORMAT_MAJOR`](../../crates/persia-format/src/header.rs)
is `1`, `FORMAT_MINOR` is `0`. There is no compatibility promise across releases until then.

## Goals

1. A Go program and a TypeScript program open the same `.persia` file the Rust API opens, in-process,
   with no server and no config file (SPEC §14).
2. The call surface covers the embedded operations SPEC §8.1 and §9.6 name: create and open a collection,
   put, update (upsert by id), delete, get, commit, search, blobs. Plus the schema (SPEC §6.2) and the
   relaxation report (SPEC §7.6).
3. Behavior matches the Rust core. Ranking, relaxation, and crash recovery are not reimplemented in Go or
   TypeScript (ADR-0001, ADR-0018).
4. Errors are ordinary values in Go (`error`, `errors.Is`) and exceptions with a stable `code` in
   TypeScript. Corruption is an error, never a crash of the binding itself (SPEC §17). A mapped-page fault
   is the exception the core already documents (ADR-0010): it kills the process.
5. The packages install the way those languages expect: a Go module, an npm package with prebuilt
   binaries. A Rust toolchain is for people building Persia, not for people using the SDK.
6. One conformance suite, shared with the Rust API, so a binding cannot quietly score a query differently.

## Non-goals

- Replacing the Rust crate, or hiding it. Rust remains the native API.
- The network clients, connection pools, retries, or shard routing. That is M14, and it waits on the server
  (ROADMAP 13.0, and the HTTP/JSON gateway of M11 for TypeScript) and on sharding (M13).
- A pure-Go engine, a TypeScript engine, or a WASM engine as the first release (ADR-0018).
- SQL, joins, multi-document transactions, or cross-collection queries (SPEC §1.2).
- Vector or semantic search (SPEC §1.2, §18.6).
- Text extraction. Callers pass text. Blob bytes stay opaque (SPEC §1.2, §9.2).
- Authentication. Embedded mode has none (SPEC §12.3). Cloud credentials, when a URL open exists, are the
  core's provider chain (SPEC §10.3), not a new SDK login API.
- A stable ABI or a stable file format before v1.0 (SPEC §15).
- Binding every `persia-format` codec. Callers who want those link the Rust crate. The SDK opens a database.

## Recommendation

| Language | First release | Later | Rejected as the primary path |
|---|---|---|---|
| Go | cgo, statically linked to `libpersia.a`, C ABI in `persia-ffi`. Module `sdk/persia`. | Optional `persia_purego` tag: loads the shared library with `CGO_ENABLED=0` (Unix via purego `Dlopen`, Windows via `syscall.LoadLibrary` and `GetProcAddress`), same API (ADR-0018). The build does not fetch it. The caller places it beside the binary, or sets `PERSIA_LIB` (Go SDK only, read by `Open`) | Pure Go; wazero |
| TypeScript | N-API addon (`@persiadb/node`) for Node.js, Bun, and Deno, linking the same rlib | `@persiadb/wasm` for browser and edge, after a non-mmap storage backend | WASM as the only binding |

Both languages share `persia-ffi`: one safe Rust API, C exports for Go, N-API calling those Rust functions
for TypeScript. Documents cross as UTF-8 JSON. The reasons and the rejected options are in ADR-0018.

```
Go  --cgo (default)-->  persia.h / libpersia.a --+
Go  --persia_purego-->  libpersia.so/.dylib/dll -+--> persia-ffi (safe Rust) --> persia --> engine
Node --N-API--> @persiadb/node (rlib) ----------+
```

The `persia_purego` arrow is optional. A default `go build` is the cgo arrow. Node does not `dlopen`.

`persia-ffi` is not in the workspace. When it is added it depends only on `persia`, and that edge is added
to [`ALLOWED`](../../xtask/src/check_deps.rs). The Node package stays outside the Cargo workspace so its
build script does not fight ADR-0003.

## Documents

| Doc | What it decides |
|---|---|
| [ADR-0018](../adr/0018-embedded-sdk-bindings.md) | The binding strategy |
| [C ABI](./c-abi.md) | Handles, ownership, errors, threads, panics, the function list |
| [Go](./go.md) | The Go API, `context.Context`, errors, cgo packaging |
| [TypeScript](./typescript.md) | The TypeScript API, Promises, workers, N-API and WASM |
| [Distribution and testing](./distribution.md) | Versions, the file format, npm and Go modules, Python wheels, CI, conformance |
| Python | No separate page. 14.6.8 binds `persia.h` with cffi or ctypes (the C ABI page). 14.6.10 ships the wheels. 14.6.11 names the package in SPEC §13 |

The website summary is the guide page "Embedded SDKs", which links here.

## Phased roadmap

The phases below are the design. The checkboxes that implement the in-process core are ROADMAP 14.6 (v1.0):
the C ABI, the Go module (cgo and `persia_purego`), `@persiadb/node`, the embedded Python package, and the
prebuilt libraries. They depend on M10, not on the server (13.0). The same leaves stay listed under M16 and 21.1 and are
not implemented twice. 16.4.1 and 16.6 stay v1.1. The Python HTTP client (21.2) stays v1.2. Phase 7, the WASM
package, is M28 (target v2.3), which starts with the portable storage backend this table asks for. Rust and Go
network clients are 14.2 and 14.3, compatibility is 14.4, and the TypeScript network client is 14.5.

ROADMAP 10.1.1–10.1.5, 10.2.3, M7, and M9 are done, and `Collection::search` relaxes queries (M8's open leaves
are in [`PROGRESS.md`](../../PROGRESS.md)). So the Rust side of phases 1 to 3 exists, and phase 4 binds the knobs
`OpenOptions` has. The "Blocked on" column records what each phase waited for.

| Phase | When it can start | What the bindings gain | Blocked on |
|---|---|---|---|
| 0. This design | Now | Docs and ADR-0018 only | — |
| 1. ABI skeleton | After ROADMAP 10.1.1, 10.1.2, 10.1.5 | `open` / `close`, create and open a collection, error codes, poison-on-panic. Still no search. | `Db` and a stable Rust error type. Schema creation also needs M3 (collections), which M10 already depends on. |
| 2. Documents and search | After 10.1.3, 10.1.4, and M7–M8 | `put`, upsert, `delete`, `get`, `put_batch`, `commit`, `search` with the relaxation object (SPEC §7.6). M10 depends on M8, so the first core release already relaxes queries. The SDK reports that from its first search release. | The engine. Analyzers are M4. |
| 3. Blobs | After 10.1.3's blob methods and M9 | `put_blob`, ranged reads, the pull reader in the [C ABI](./c-abi.md). The facade has `Db::put_blob`, `get_blob`, `get_blob_range` and `Collection::put_with_blob`, so this can ship in the same binding release as phase 2 or as the release after it. | Blob store, done in M9. Upload staging is ADR-0034: chunks are staged under an upload id and bound by a blob manifest, so the id (the SHA-256 of the bytes) need not be known before the last byte. |
| 4. Options and shutdown | After 10.2.3 and SPEC §14 knobs existing on `OpenOptions` | Memtable size, fsync policy, thread counts, `relax.*`, clean shutdown of flush and merge threads. Until a knob exists in Rust, the SDK does not invent one. | The Rust builders. |
| 5. URL open | After 10.1.1 accepts a URL and M12 has a backend | Pass `s3://`, `gs://`, `az://` through. Credentials stay the core's chain (SPEC §10.3). | Cloud backends. |
| 6. Publish | 14.6.10 builds the prebuilt libraries and CI in v1.0, including Python wheels. 16.4.1 publishes only after the v1.0 tag (M15). | Go and Python packages, the npm package, prebuilt binaries, and the compatibility table. File format, C ABI, and package versions stay distinct (ADR-0018). | The v1.0 format freeze, and 14.6.1–14.6.10. |
| 7. WASM package | ROADMAP M28 (target v2.3), after 28.1 | `@persiadb/wasm` for browser and edge. | A `Storage` that does not need mmap or POSIX fsync (M28.1). Do not start it by compiling `persia-ffi` to `wasm32` and hoping the container works. |
| — | M11, 13.0, M13, M14 | Not this SDK. Network clients, retries, shard-aware writes. | Server and distribution. |

Phase 1 can be a crate and a header whose tests open a database, create a collection, and close it. The
facade has those types (`Db`, `Collection`, `Error`), so the tests reach the real core, not only the panic
boundary.

## Open questions

Collected here. The language docs repeat one only when the answer changes that language's API.

1. **npm scope.** `@persiadb/node` assumes the scope is available. Confirm before the first publish. The
   directory `sdk/node` does not depend on the answer.
2. **Where `commit` sits.** Resolved by the facade: Rust has both `Db::commit` and `Collection::commit`,
   and the second commits every collection of the database, since the manifest is a database snapshot
   (SPEC §2, §8.2). The bindings follow Rust: `Collection.Commit` publishes the database manifest.
3. **Is `put_batch` atomic?** Resolved: no. A batch that returns `Ok` is seen whole from then on, and none
   of it before, except a prefix that a flush commit inside it publishes once it is durable; one that fails
   keeps the documents before the rejected one (SPEC §8.2.1, §8.4). A blob reference the store does not hold
   (`NotFound`), or holds with another size or chunk size (`InvalidArgument`), rejects the whole batch before
   anything is logged (SPEC §9.6, the `Collection::put_batch` rustdoc). The SDK methods state the same.
   `Collection::put_batch_json` (ROADMAP 13.0.5) is a second rule, for a batch given as JSON texts: a text that is
   not a valid document refuses the whole call. Which rule the bindings' JSON array takes is open
   ([c-abi.md](./c-abi.md), "Documents").
4. **JSON spelling of `datetime`.** Resolved by SPEC §6.4.1: JSON reads an integer of microseconds or an
   RFC 3339 string with an offset, and writes RFC 3339 in UTC. The SDK keeps no private spelling.
5. **Missing `get`.** Rust's `Collection::get` returns `Result<Option<Document>>`: a missing id is
   `Ok(None)`, a corrupt file an error. Go returns a sentinel `ErrNotFound` (the ABI's `PERSIA_NOT_FOUND`);
   TypeScript `get` returns `null`.
6. **Empty document id.** SPEC §6.1 says `id` is a string of at most 512 bytes. It does not forbid empty.
   The SDK passes the id through and surfaces the core's error.
7. **Cursor across a merge.** SPEC §7.4's `search_after` cursor carries the hit's sort values, its
   location, and the snapshot commit, collection and memtable view that produced it. A search on
   another snapshot, collection or memtable view — including after a merge publishes a new commit —
   returns an error. The SDK returns that error as-is.
8. **Cancellation.** The engine and the facade are synchronous (SPEC §3 principle 3). A search takes a
   deadline: `SearchRequest::timeout` (`"timeout_ms"` in the request JSON, SPEC §7.1.4, §7.3),
   timed from when the search starts to run. Past it the search stops at its next check and fails with
   `PERSIA_CANCELLED` (15), with no hits, never a partial or relaxed page. Proposed: a binding passes
   the host's deadline through as that timeout, the time left of a `context.Context` deadline in Go,
   `timeoutMs` in TypeScript (an `AbortSignal` does not carry its deadline); whether the Go error for it
   also matches `context.DeadlineExceeded` is open. A cancel that is not a deadline is checked before
   the native call. One that arrives during the call does not stop it: the synchronous API takes no
   cancel flag. The Rust async API (ADR-0064) is not what the bindings wrap. See the Go and TypeScript docs.
9. **Mapped reads in the host.** In the core, a read-only open maps its container and blob pack when the
   file is on a local disk, by default, except on Windows; `OpenOptions::mapped_reads(false)` always uses
   ordinary reads (`pread`); a read-write `Db` maps neither (SPEC §4.7, ADR-0017 amended). The bindings
   expose that option and do not take the core's default: a binding opens with `mapped_reads(false)`
   unless the caller asks for mapping, and mapping is tested in each host on each OS before that option is
   documented as supported. A fault on a mapped page ends the host process, Go runtime and Node included
   (ADR-0010).
10. **In-process sharing.** Several readers, one writer (SPEC §8.4). Two runtimes in one process (a Go
    program that also embeds Node, or two Node worker threads) each opening the path read-write will trip
    the writer lock. The SDK documents that. It does not add a process-wide singleton.
11. **Conformance file format.** ROADMAP 14.1.1 will pick a YAML shape for the network clients. The
    embedded suite should be that shape plus a `transport` field, so scenarios are written once. Settle it
    when 14.1.1 is written, not before.
12. **Windows cgo CRT and Linux musl** for the Go static library. The first Go matrix is gnu Linux, macOS,
    and mingw Windows. musl is a fast follow. Details in [distribution](./distribution.md).
