# TypeScript SDK (embedded)

**Design only.** No npm package, no addon, and no function you can import. The snippets below are the
API [ADR-0018](../adr/0018-embedded-sdk-bindings.md) reserves. They follow SPEC §6.2, §7.1, §7.6, §8.1,
and §9.6, and the Rust facade, `persia` (`Db`, `Collection`, and `AsyncDb` behind the `async` feature):
[`crates/persia/src/lib.rs`](https://github.com/tomiok/persiaDB/blob/main/crates/persia/src/lib.rs#L1-L4).

The first package is a native addon for Node.js, Bun, and Deno. A WASM build for the browser and for
edge isolates is a later package, specified at the bottom, and it is not started with the addon.

## Packages

| Package | Directory | Runtime | When |
|---|---|---|---|
| `@persiadb/node` | `sdk/node` (outside the Cargo workspace) | Node.js 20 and 22, Bun, Deno | First release, after ROADMAP M10 |
| `@persiadb/node-<platform>` | built by CI, not hand-written | one OS/arch each | Published as optional dependencies of `@persiadb/node` |
| `@persiadb/wasm` | `sdk/wasm` | browsers, edge isolates | After a `Storage` backend that does not need mmap or POSIX fsync. No milestone for that backend today. |

`sdk/node` is a napi-rs crate that depends on the `persia-ffi` rlib by path. It is not a Cargo workspace
member, so its `build.rs` does not violate ADR-0003, which covers the workspace. It calls the safe Rust
API inside `persia-ffi`, the same functions the C exports call. It does not `dlopen` `libpersia.so`.
Error codes and JSON documents are the ones in [c-abi.md](./c-abi.md), so the addon and the Go module
cannot drift.

The npm scope is a proposal. Confirm it is available before the first publish (open question in the
[index](./README.md)).

## What a caller writes

```ts
import { open } from "@persiadb/node";

const db = await open("app.persia");
try {
  const products = await db.createCollection({
    name: "products",
    fields: {
      title: { type: "text", analyzer: "en", boost: 3 },
      body: { type: "text", analyzer: "en" },
      brand: { type: "keyword", facet: true },
      price: { type: "f64" },
      sales: { type: "i64" },
    },
    relaxation: { enabled: true, minResults: 1 },
  });

  // Upsert by id (SPEC §8.3). Putting the same id again is the update.
  await products.put({
    id: "sku-1",
    title: "Running shoes",
    brand: "nike",
    price: 80,
    sales: 12,
  });
  await products.commit();

  // The typo is the query. Relaxation is on by default (SPEC §7.6).
  const results = await products.search("runing");
  for (const hit of results.hits) {
    console.log(hit.document.id, hit.score);
  }
  if (results.relaxation.level !== "exact") {
    console.log(results.relaxation.level, results.relaxation.corrected);
  }
} finally {
  await db.close();
}
```

Collection handles are closed with the database when `db.close()` runs, if the caller has not closed
them already. Closing a database that still has a blob reader open fails with `PersiaError` code
`"busy"`, matching the C ABI. `Explicit Resource Management` (`await using`) is supported on the
classes once the package ships, as a convenience over `close()`, not as a second lifetime.

## API

Every method that does work returns a `Promise`. The native call runs on the N-API async thread pool
(`napi::AsyncTask` or the equivalent napi-rs async work), so a search does not block the JavaScript
event loop. `close()` is also async because it waits for in-flight native calls and for the core's
background threads (ROADMAP 10.2.3).

```ts
export function open(path: string, options?: OpenOptions): Promise<Database>;

export interface CallOptions {
  signal?: AbortSignal;
}

export interface OpenOptions extends CallOptions {
  // Default true: create the container and any missing parent directories (SPEC §8.1).
  // false requires the file to exist and creates nothing. `{ create: true }` is not required.
  create?: boolean;
  // Open an existing container read-only. Does not create the file or a parent.
  // `{ create: true, readOnly: true }` is not an error: readOnly wins, nothing is created,
  // and a missing path fails. `{ readOnly: true }` alone is that combination, because create defaults on.
  readOnly?: boolean;
  // Further fields appear only when Rust OpenOptions has the SPEC §14 knob.
}

export class Database {
  createCollection(schema: CollectionSchema, options?: CallOptions): Promise<Collection>;
  collection(name: string, options?: CallOptions): Promise<Collection>;
  dropCollection(name: string, options?: CallOptions): Promise<void>;
  // Blob calls (putBlob, getBlob, openBlob) are on the database too: see Blobs below.
  close(): Promise<void>;
}

export class Collection {
  put(doc: DocumentInput, options?: CallOptions): Promise<void>;
  putBatch(docs: readonly DocumentInput[], options?: CallOptions): Promise<void>;
  delete(id: string, options?: CallOptions): Promise<void>;
  get<T extends Document = Document>(id: string, options?: CallOptions): Promise<T | null>;
  commit(options?: CallOptions): Promise<void>;
  search(query: string | SearchRequest, options?: CallOptions): Promise<SearchResponse>;
  schema(): Promise<CollectionSchema>;
  close(): Promise<void>;
}
```

A synchronous twin, `@persiadb/node/sync`, is reserved for one-shot scripts and is not the default
export. Its methods block the event loop on purpose and are named `openSync`, `putSync`, `searchSync`.
Servers use the promises. The sync entry point is the same rlib, called on the JavaScript thread.

### Documents and types

```ts
// SPEC §6.4.1's output form, what `get` returns and a hit's `document` holds: `id`, then `blob` when
// the document has a blob reference, then its fields. An `i64` field reads back as a `bigint`
// (Integers, below); a `datetime` as RFC 3339 text.
export interface Document {
  id: string;
  blob?: BlobRef;
  [field: string]: unknown;
}

// A blob reference (SPEC §9.1), its keys as the document JSON writes them (SPEC §6.4.1).
export interface BlobRef {
  blob_id: string;                   // SHA-256 of the bytes, 64 lowercase hex characters (ADR-0002)
  chunk_size: number;                // u32, 1..=64 MiB
  mime: string;
  size: bigint;                      // u64 bytes, a bigint as blob offsets and lengths are
  user_meta?: Record<string, string>; // absent when empty
}

export type DocumentInput = { id: string } & Record<string, unknown>;
```

`put` accepts a plain object. The addon JSON-encodes it (the same UTF-8 the C ABI takes) and the core
stores CBOR (SPEC §6.4). Class instances are not a supported input: methods and prototypes do not
survive `JSON.stringify`, and the package rejects a value whose `toJSON` would hide `id`. The addon
writes the JSON itself rather than calling `JSON.stringify`, which throws on a `bigint`: an `i64` field
(and a `BlobRef`'s `size`) may be given as a `bigint` or as a `number` that is a safe integer, and either
is written as a JSON integer.

TypeScript generics stop at the boundary. `get<Product>` checks nothing at runtime beyond the JSON the
core returned. The schema is the authority (SPEC §6.2). A future codegen that emits an interface from a
schema is out of the first release; hand-written interfaces are enough, and a generator that drifted
from the core would be worse than `unknown` fields.

Field types are the SPEC §6.1 set: `text`, `keyword`, `i64`, `f64`, `bool`, `datetime`, `stored`. An
`i64` field rejects a JSON number that is not an integer (`"invalid"`). A `datetime` is an
integer of microseconds since the Unix epoch or an RFC 3339 string, and reads back as RFC 3339 in UTC
(SPEC §6.4.1).

`put` of an existing id is the update. There is no `update` method.

`putBatch` sends one JSON array and one native call, the core's `Collection::put_batch`. A batch that
resolves is seen whole, and none of it before, except a prefix that a flush inside it publishes once it
is durable. A rejected document ends the batch: the ones before it stay, it and the ones after do not.
A blob reference the store does not hold (`"not_found"`), or holds with another size or chunk size
(`"invalid"`), rejects the whole batch before anything is logged (SPEC §9.6, `Collection::put_batch`).
The visibility rules above are SPEC §8.2.1 and §8.4.

The server's `Put` and Rust's `Collection::put_batch_json` follow another rule: every document's text is read
before any document is put, so one that is not valid refuses the whole batch. Which rule this method takes is open
until `persia-ffi` lands ([c-abi.md](./c-abi.md), "Documents").

`get` returns `null` when the id is absent. That is the normal outcome, and throwing would make every
lookup a `try`. Corruption, I/O, `"poisoned"` and `"panic"` still throw. Go uses a sentinel instead
([go.md](./go.md)); both map to `PERSIA_NOT_FOUND`. If the Rust API picks a different split, both
bindings follow it.

Unknown document fields are rejected when the collection is strict, the default (SPEC §6.4). The error
code is `"invalid"`.

### Search, ranking, relaxation

```ts
export interface SearchRequest {
  q?: string;
  fields?: string[];             // "title^3"; omitted means schema boosts
  filter?: Filter;
  sort?: "score" | SortField[];
  limit?: number;                // default 20
  offset?: number;
  searchAfter?: Cursor;
  facets?: string[];
  relax?: RelaxOptions | false;  // false turns the cascade off
  explain?: boolean;
  timeoutMs?: number;            // proposed name; JSON "timeout_ms" (SPEC §7.1.4); past it: "cancelled", no hits
  signal?: AbortSignal;
}

// The response JSON of SPEC §7.5.2, the text the C ABI returns (c-abi.md). A key in two words is
// camelCase here, as the request's are; the comment names its JSON spelling.
export interface SearchResponse {
  hits: Hit[];
  facets: Facet[];               // in request order (SPEC §7.5)
  relaxation: Relaxation;        // present on every response (SPEC §7.6)
  queryTruncated: boolean;       // "query_truncated" (SPEC §7.1.1)
}

export interface Hit {
  document: Document;            // SPEC §6.4.1's output form: id, then blob when it has one, then the projected fields
  score: number;
  sort: SortValue[];             // one per sort key (SPEC §7.4)
  cursor: Cursor;                // the cursor token of the page after this hit
  explanation?: unknown;         // only with explain: true (SPEC §7.7); its type is not designed here
  level?: RelaxLevel;            // level, step and rankScore: a relaxed search's hits only (SPEC §7.6)
  step?: number;
  rankScore?: number;            // "rank_score"
}

export type Cursor = string;     // a cursor token: opaque base64url text (SPEC §7.4)

// A keyword's bytes: a string when they are UTF-8, else this object (SPEC §7.5.2).
export type KeywordValue = string | { base64url: string };

// Typed by its key: the score and an f64 as numbers, an i64 as a bigint (Integers, below), a datetime
// as RFC 3339 text, a bool, a keyword, and null for a document without a value.
export type SortValue = number | bigint | string | boolean | KeywordValue | null;

export interface Facet {
  field: string;
  values: { value: KeywordValue; count: number }[];
}

export type RelaxLevel =
  "exact" | "synonyms" | "drop_terms" | "prefix" | "fuzzy" | "fallback" | "filters";

export interface Relaxation {
  level: RelaxLevel;
  applied: string[];
  original?: string;             // original and effective: when the query was compiled from q
  effective?: string;
  corrected: Record<string, string>;
  truncated: boolean;
  fallback?: "static_rank" | "recency";  // when L5 found the hits
  filtersDropped: boolean;       // "filters_dropped"
}
```

`search("runing")` is `search({ q: "runing" })`. Ranking is BM25F plus the collection's static rank
(SPEC §7.2), computed in the core. The addon does not rescore.

`relaxation` is on every response. A search that stopped at L0, and a plain one (`relax: false`), state
`level: "exact"` and `applied: []`. `level` is the level of the last step the cascade built and did
not skip, and each hit's own `level` says which step found it. `original` is the query text as read.
`effective` and `corrected` describe the hit step, the last step that found a hit: its query text,
and the words the fuzzy level replaced in it (SPEC §7.6). `fallback`, how L5 ranked its hits, is
present when L5 is the hit step, and `filtersDropped` is true when the filter step (L6) is. Results
from a stricter level rank above results from a looser one. `truncated` means the time budget
(`relax.budget_ms`, default 50 ms) stopped the cascade and the response is the best so far.

`search({ relax: false })` disables that. Filters stay strict unless `relax.filters` is
`"last_resort"`.

`explain: true` asks the core for each hit's score breakdown (SPEC §7.7, `SearchRequest::explain`).
The TypeScript type of that breakdown on `Hit` is not designed here yet.

An empty `hits` array is a successful response, not an exception.

### Pagination

`search` returns one page. There is no object that streams hits off the native heap.

```ts
let after: Cursor | undefined;
for (;;) {
  const page = await products.search({ q: "shoes", limit: 20, searchAfter: after });
  if (page.hits.length === 0) break;
  for (const hit of page.hits) {
    // ...
  }
  after = page.hits[page.hits.length - 1].cursor;
}
```

`cursor` is the SPEC §7.4 cursor token: the hit's sort values, its location, and the snapshot,
collection and memtable view that produced it. Each iteration is a new call. A cursor used on another
snapshot or memtable view than the one that produced it, including one a merge has invalidated, rejects
with the core's error. `offset` is for a shallow page, not for walking the collection.

### Integers

A value that comes from an `i64` field is a `bigint`: the field in a `document`, and its `SortValue`
when the field is a sort key. So is a blob reference's `size`, a u64 (SPEC §9.1). A `number` holds
integers exactly only up to 2^53, and an `i64` goes to 2^63 − 1. The score, an `f64` value, and counts
(a facet's `count`, a hit's `step`) stay `number`. Every `i64` value is a `bigint`, small or large, so
a field's type does not depend on its value. An integer inside a `stored` or extra value is not
converted: SPEC §6.4.1 keeps it exactly, but it reads back as a `number`, as `JSON.parse` gives it, so
one past 2^53 loses precision. Store such a value as a string, or give it an `i64` field.

The wire does not change: the response JSON writes an `i64` as a plain JSON integer
([`crates/persia/src/search/json.rs`](https://github.com/tomiok/persiaDB/blob/main/crates/persia/src/search/json.rs)),
as SPEC §7.5.2 says, and the Go and Rust SDKs read it as they do today. Each client produces the
`bigint` on its own side, from the same rule: the integers to convert are the values of the fields the
collection's schema types as `i64` (in a `document` and in `sort`) and the `size` of a document's
`blob` (SPEC §6.4.1), so a `number` field is not turned into a `bigint`.

- The embedded addon (ADR-0018) receives the response JSON `persia-ffi` returns ([c-abi.md](./c-abi.md))
  and parses it on the Rust side of the addon, where the integers are exact, and builds each `bigint`
  directly through N-API. No JavaScript `JSON.parse` is involved.
- A network client of the server (SPEC §13.2, not designed here) parses the response JSON with each
  integer's source text kept: a `JSON.parse` reviver reading its third argument's `context.source`
  (the JSON source-text-access proposal; present in Node.js 24, where it was checked), or, on a
  runtime without it, a source-preserving JSON parser.


Two consequences for callers. `JSON.stringify` throws a `TypeError` on a `bigint`, so a document or
response logged or sent on as JSON needs a replacer (for example one that writes `value.toString()`).
And `bigint` and `number` do not mix in arithmetic (`1n + 1` throws): convert with `Number(value)`
where 2^53 is enough, or `BigInt(value)` the other way.

Paging never depends on this. The cursor token is opaque text (SPEC §7.4) that the core decodes, so a
`searchAfter` carries the hit's `i64` sort values exactly, whatever JavaScript makes of them.

### Blobs

The core has them (SPEC §9.6, ADR-0034): `Db::put_blob`, `Db::get_blob`, `Db::get_blob_range`, and
`Collection::put_with_blob`. Blobs belong to the database, not to a collection, and a read takes the
`BlobRef`, not the bare id (SPEC §9.6: a read checks the reference it is given). The methods follow
that split:

```ts
const ref = await db.putBlob(bytes, { mime: "application/pdf" });
await products.put({ id: "sku-1", title: "Manual", blob: ref });
await products.commit();

const chunk = await db.getBlob(ref, { offset: 0n, length: 1024n * 1024n });
```

`bytes` is a `Uint8Array`. `getBlob` returns a `Uint8Array` for a range that fits a single buffer, and
`openBlob` returns an async iterator of `Uint8Array` chunks for a longer read. The iterator pulls into
a buffer the addon allocated for that call; it is not a JavaScript callback invoked from Rust. That is
the pull reader in the [C ABI](./c-abi.md).

`put` of the document happens after `putBlob` resolves; the core checks that the reference
is bound in this database before it logs the document (SPEC §9.6). `putWithBlob` is
a package helper that runs those two steps in the SPEC §9.5 order, blob durable then
the document, as Rust's `Collection::put_with_blob` does in one call (the addon shares
the C ABI's shapes, which add no third write path for it, [c-abi.md](./c-abi.md)). The
id on `BlobRef` is the SHA-256 of the bytes (ADR-0002), 64 lowercase hex characters
([`BlobId`](https://github.com/tomiok/persiaDB/blob/main/crates/persia-format/src/blob.rs#L19-L43)).
The application does not hash the file.

### Transactions and commits

No `begin` and no `rollback`. SPEC §1.2 excludes multi-document transactions.

`commit` publishes a manifest and, by default, fsyncs (SPEC §8.2, §4.5). `put` is visible to a later
`search` on that database before `commit` returns (read-your-writes). Durability across a crash waits
for `commit`. The package does not change that default and does not buffer writes in JavaScript.

`close` waits for in-flight searches, then asks the core to stop flush and merge threads and drop the
writer lock.

## Errors

Failures throw `PersiaError`, a subclass of `Error`.

```ts
export type PersiaErrorCode =
  | "not_found"
  | "already_exists"
  | "conflict"
  | "invalid"
  | "corrupt"
  | "unsupported"
  | "io"
  | "transient"
  | "busy"
  | "panic"
  | "closed"
  | "limit"
  | "read_only"
  | "poisoned"
  | "cancelled";

export class PersiaError extends Error {
  readonly code: PersiaErrorCode;
  readonly status: number; // the persia_status integer
}
```

`get` is the exception to throwing: absence is `null`. `search` that relaxes a typo is a normal
response. `code === "conflict"` is the second writer (SPEC §8.4) and it fails immediately.

`code === "panic"` means Rust unwound: later calls on that handle reject with `"panic"` and `close()`
is the only useful call ([c-abi.md](./c-abi.md#panics)). The process stays up. `code === "poisoned"`
is different: an earlier write, sync or commit failed and stopped the writer (SPEC §4.5, §8.2). Close
and open again. A mapped-page fault does not throw: it kills the process (ADR-0010,
[mmap.rs L1–L8](https://github.com/tomiok/persiaDB/blob/main/crates/persia-format/src/mmap.rs#L1-L8)).
In the core, a read-only open maps its container and its blob pack when the file is on a local disk,
by default, except on Windows; a read-write open never maps; `mapped_reads(false)` always uses
ordinary reads (SPEC §4.7, ADR-0017 amended 2026-11-23 and 2026-11-26). The addon does not take that
default: a read-only open passes `mapped_reads(false)`, and an option to map is offered only after
mapping has been tested under Node on each OS.

The package does not retry `"transient"`. The core already retries the storage operations that have a
defined retry (SPEC §10.1).

Result types (`Result<T, PersiaError>` as a return value) were considered and rejected for this
package. The surrounding ecosystem uses exceptions (`fs/promises`, database clients). A `code` field
keeps matching exhaustive in the call sites that care. Go's sentinel errors are the other language's
idiom, over the same codes.

## Promises, AbortSignal, and workers

The native call is synchronous Rust on a libuv worker thread (or Bun/Deno's equivalent of the N-API
async pool). The JavaScript caller `await`s it. `OpenOptions` extends `CallOptions`, so `open` takes
the same `signal` as every other call.

`signal` is also a field of `CallOptions`, the optional last argument of `put`, `putBatch`, `delete`,
`get`, `commit`, and `search`, and a field of `SearchRequest`. Passing both is the same signal; if
they disagree, the call rejects with `"invalid"` before any native work.

The signal is observed before the native call is queued. If it has already aborted, the promise
rejects with `PersiaError` code `"invalid"` and `cause` set to the abort reason, and the native call
does not start. Once the call is running, abort does not preempt it. The same limit as Go's context:
the synchronous Rust API takes no cancel flag a running call could observe (the async API's tokens are
not exposed to the bindings, ADR-0064). The promise resolves or rejects with the operation's outcome.

A deadline on a search is the core's `SearchRequest::timeout`, `"timeout_ms"` in the request JSON
(SPEC §7.1.4, §7.3), and `timeoutMs` here (proposed). It runs from when the native search
starts, not while the call is queued. Past it the search stops at its next check and rejects
with code `"cancelled"`, with no hits: never a partial or relaxed page. A caller who would write
`AbortSignal.timeout(ms)` passes `ms` as `timeoutMs`: a signal does not tell the addon its deadline,
so the addon cannot derive one from it. `relax.budget_ms` is a separate, softer bound: it truncates
the cascade and returns the best page so far (SPEC §7.6).

When the Rust API can observe a cancel flag, the addon will pass one through and this section changes.

### Worker threads

A `Database` cannot be transferred with `worker_threads` or structured clone. The handle is a pointer
held by the addon. Each worker that needs the file calls `open` itself.

Several workers may open the same path read-only. One may open it read-write. A second read-write open,
in another worker or another process, rejects with `"conflict"` (SPEC §8.4). The addon does not install
a process-wide lock in JavaScript on top of the core's lock.

Closing in one worker does not affect another worker's handle. They are different opens.

Bun and Deno load N-API addons. The first release CI smoke-tests the three runtimes on the conformance
adapter (open, put, search, close) and treats a runtime that cannot load the addon as a documented gap,
not as a silent skip. If Deno's Node-API compatibility cannot host the addon on a given release, the
package readme says so and Deno waits. The API does not fork into a Deno-specific WASM build to paper
over that.

## WASM, later

`@persiadb/wasm` is the same TypeScript surface, with these differences written down now so the addon
API does not grow features WASM could never offer:

| Topic | Addon | WASM package |
|---|---|---|
| File open | A filesystem path. The core's container, fsync, and writer lock. | Not a POSIX path. The host supplies bytes or a storage interface the core does not have yet. |
| Durability | `commit` fsyncs (SPEC §4.5). | Whatever the future backend can promise. It must not claim the local commit protocol if it cannot fsync. |
| Mapped reads | Read-only opens only, and off in the addon until tested under Node (the core maps them on a local disk by default, except on Windows, SPEC §4.7). A fault kills the process (ADR-0010). | Unavailable. |
| Threads | N-API async pool, many readers. | The host's WASM threads, if any. A single-threaded fallback must still honor the one-writer rule. |
| Panics | Caught, thrown as `PersiaError`. | Caught at the wasm-bindgen / napi boundary the package actually uses. An abort still kills the isolate. |
| Distribution | optionalDependencies, one `.node` per platform | One `.wasm` plus a JS loader. No node-gyp. |

The package is not a compilation of today's `persia-storage` container to `wasm32-unknown-unknown`.
That container uses file locks, `fdatasync`, and, for a read-only open, `mmap`
([mapped reads, ADR-0017](../adr/0017-mapped-container-reads.md)). Those calls are the database. A WASM
port starts with a `Storage` implementation whose contract is honest about the host, then the engine on
top, which is storage-agnostic: all its I/O goes through the `Storage` trait
([persia-engine lib.rs](https://github.com/tomiok/persiaDB/blob/main/crates/persia-engine/src/lib.rs)).

Browser callers who need search before that exists run against the server's HTTP/JSON gateway (M11) through a small fetch
client. That client is not this package, and it is not designed here. It would be a third, thin, HTTP
wrapper over SPEC §12, closer to the M14 network clients than to an embedded binding.

## Packaging sketch

The meta package depends on the platform packages the way napi-rs projects do:

```json
{
  "name": "@persiadb/node",
  "optionalDependencies": {
    "@persiadb/node-linux-x64-gnu": "0.1.0-alpha.0",
    "@persiadb/node-linux-arm64-gnu": "0.1.0-alpha.0",
    "@persiadb/node-linux-x64-musl": "0.1.0-alpha.0",
    "@persiadb/node-darwin-x64": "0.1.0-alpha.0",
    "@persiadb/node-darwin-arm64": "0.1.0-alpha.0",
    "@persiadb/node-win32-x64-msvc": "0.1.0-alpha.0"
  }
}
```

npm installs the one package whose `os` and `cpu` match the machine. The others are optional, so a
platform that does not match does not fail the install. The JavaScript entry loads that `.node` file.
Users do not run `node-gyp` and do not install Rust.

The CI matrix, the release order, and the relationship to the Go static libraries are in
[distribution.md](./distribution.md).
