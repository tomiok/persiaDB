# Go SDK (embedded)

**Design only.** No Go module, no cgo wrapper, and no function you can call. Import paths below 404 until
the module exists. The network client planned at `sdk/go` (module `persia-go`, ROADMAP 14.3) is a
different library and is not this API.

The binding strategy is [ADR-0018](../adr/0018-embedded-sdk-bindings.md). The C functions this package
wraps are specified in [c-abi.md](./c-abi.md). Packaging, versions, and CI are in
[distribution.md](./distribution.md).

## Module

| | |
|---|---|
| Path | `sdk/persia` |
| Module | `github.com/tomiok/persiaDB/sdk/persia` |
| Package | `persia` |
| First import | `persia.Open` |

Application code never imports `C` and never calls `persia_bytes_free`. The package boundary is the
place cgo is allowed. The default build is that cgo link. The `persia_purego` tag (below) has no cgo
and loads the shared library instead.

A program that also talks to a remote cluster imports this package as `persia` and the future network
module under another name. ROADMAP 14.3 has not picked that package name. This design asks it to be
`client` (or any name other than `persia`) so the embedded call reads as `persia.Open`.

## What a caller writes

Illustrative. These Go methods are not in a repository. The Rust methods they wrap are the `persia`
facade's `Db` and `Collection` ([public-api.txt](../../crates/persia/public-api.txt), ROADMAP 10.1).
They follow SPEC §6.2, §7.1, §7.6, §8.1, and §9.6.

```go
package main

import (
    "context"
    "fmt"
    "log"

    "github.com/tomiok/persiaDB/sdk/persia"
)

func main() {
    ctx := context.Background()

    db, err := persia.Open(ctx, "app.persia")
    if err != nil {
        log.Fatal(err)
    }
    defer db.Close()

    products, err := db.CreateCollection(ctx, persia.Schema{
        Name: "products",
        Fields: map[string]persia.Field{
            "title": {Type: persia.Text, Analyzer: "en", Boost: 3},
            "body":  {Type: persia.Text, Analyzer: "en"},
            "brand": {Type: persia.Keyword, Facet: true},
            "price": {Type: persia.F64},
            "sales": {Type: persia.I64},
        },
        Relaxation: persia.RelaxationPolicy{Enabled: true, MinResults: 1},
    })
    if err != nil {
        log.Fatal(err)
    }
    defer products.Close()

    // Upsert by id (SPEC §8.3). A second Put with the same id is the update.
    err = products.Put(ctx, Product{
        ID: "sku-1", Title: "Running shoes", Brand: "nike", Price: 80, Sales: 12,
    })
    if err != nil {
        log.Fatal(err)
    }
    if err := products.Commit(ctx); err != nil {
        log.Fatal(err)
    }

    // The typo is the query. Relaxation is on by default (SPEC §7.6).
    results, err := products.Search(ctx, persia.Text("runing"))
    if err != nil {
        log.Fatal(err)
    }
    for _, hit := range results.Hits {
        var p Product
        if err := hit.Decode(&p); err != nil {
            log.Fatal(err)
        }
        fmt.Println(p.ID, hit.Score)
    }
    if results.Relaxation.Level != "exact" {
        fmt.Println(results.Relaxation.Level, results.Relaxation.Corrected)
    }
}
```

`Product` is the caller's struct. The package encodes it as the document JSON from the
[C ABI](./c-abi.md). The `ID` field is the document id; `json:"id"` works the same for a struct the
caller already has. There is no generated schema type and no `go generate` step in the first release.

## API

`context.Context` is the first argument after the receiver, on every call that crosses into C. `Close`
takes no context: it must run on the way out, including when the caller is already cancelled.

```go
func Open(ctx context.Context, path string, opts ...Option) (*DB, error)
func (db *DB) Close() error
func (db *DB) CreateCollection(ctx context.Context, schema Schema) (*Collection, error)
func (db *DB) Collection(ctx context.Context, name string) (*Collection, error)
func (db *DB) DropCollection(ctx context.Context, name string) error
// Blob calls (PutBlob, Blob) are on the database too: see Blobs below.

func (c *Collection) Put(ctx context.Context, doc any) error
func (c *Collection) PutBatch(ctx context.Context, docs []any) error
func (c *Collection) Delete(ctx context.Context, id string) error
func (c *Collection) Get(ctx context.Context, id string, dest any) error
func (c *Collection) Commit(ctx context.Context) error
func (c *Collection) Search(ctx context.Context, q Query) (*Results, error)
func (c *Collection) Schema(ctx context.Context) (Schema, error)
func (c *Collection) Close() error
```

`Open` creates the container and any missing parent directories (SPEC §8.1). `WithCreate(false)` requires
the file to exist and creates nothing; omitting it, or `WithCreate(true)`, is that default, so
`WithCreate()` is not required. `WithReadOnly()` opens an existing container and does not create it or a
parent. `WithCreate(true)` together with `WithReadOnly()` is not an error: read-only wins, nothing is
created, and a missing path fails. `WithReadOnly()` alone is that combination, because create defaults to
true. Further `Option` values appear only once Rust `OpenOptions` has the knob (ROADMAP 10.1.1, SPEC
§14). A knob the core does not have is not added here first. The same rule is what Rust, TypeScript, and
the C ABI use (SPEC §13.1).

### Documents

`Put` and `Get` accept `any` that `encoding/json` can handle.

- A struct with `ID string` or `json:"id"`.
- `map[string]any`.
- `json.RawMessage`, passed through after a parse that checks it is an object and has a string `id`.

`Get` writes into `dest` the way `json.Unmarshal` does. A missing document returns `ErrNotFound` and
leaves `dest` untouched. A corrupt database returns `ErrCorrupt`, not a zero struct.

Field types follow SPEC §6.1. The schema is the authority: a Go `int` encoded as JSON for an `i64`
field is fine; a `float64` with a fraction for an `i64` field is `ErrInvalid`. A `datetime` value is
the JSON form of SPEC §6.4.1: integer microseconds, or an RFC 3339 string with at most 6 fractional
digits. `encoding/json` writes a `time.Time` with up to 9, so a value finer than a microsecond is
`ErrInvalid` unless it is truncated first.

`Put` of an existing id is the update. There is no separate `Update`, because the core's operation is
an upsert (SPEC §8.3) and a second method would imply a difference that does not exist.

`PutBatch` encodes one JSON array and one C call, the core's `Collection::put_batch`. It is not
atomic: a rejected document ends the batch and keeps the ones before it (a blob reference the store does
not hold, or holds with another size or chunk size, rejects the whole batch first, before anything is
logged), and a flush inside the batch publishes the prefix it made durable. A batch that returns nil is seen whole (SPEC §8.2.1, §8.4).
Callers who need a durable point call `Commit` after the batch.

The server's `Put` and Rust's `Collection::put_batch_json` follow another rule: every document's text is read
before any document is put, so one that is not valid refuses the whole batch. Which rule this method takes is open
until `persia-ffi` lands ([c-abi.md](./c-abi.md), "Documents").

### Search

```go
type Query struct {
    Q            string
    Fields       []string          // "title^3"; empty means the schema boosts (SPEC §7.1)
    Filter       Filter            // omitted means no filter
    Sort         Sort              // default score
    Limit        int               // default 20
    Offset       int
    SearchAfter  *Cursor
    Facets       []string
    Relax        *Relax            // nil means the collection default; RelaxOff() disables
    Explain      bool
}

func Text(q string) Query

// The response JSON of SPEC §7.5.2, the text the C ABI returns (c-abi.md). The comment names a
// field's JSON key where it is two words.
type Results struct {
    Hits           []Hit
    Facets         []Facet    // in request order (SPEC §7.5)
    Relaxation     Relaxation // present on every response (SPEC §7.6)
    QueryTruncated bool       // "query_truncated" (SPEC §7.1.1)
}

type Hit struct {
    Document    json.RawMessage   // SPEC §6.4.1's output form: id, then blob when it has one, then the projected fields
    Score       float64
    Sort        []json.RawMessage // one per sort key (SPEC §7.4), typed as SPEC §7.5.2 writes it; null without a value
    Cursor      Cursor            // the cursor token of the page after this hit
    Explanation json.RawMessage   // only with Explain (SPEC §7.7); its Go type is not designed yet
    Level       string            // Level, Step and RankScore: a relaxed search's hits only (SPEC §7.6)
    Step        *int
    RankScore   *float64          // "rank_score"
}

// Decode reads the hit's document into dest the way Get does (json.Unmarshal).
func (h Hit) Decode(dest any) error

type Cursor string // a cursor token: opaque base64url text (SPEC §7.4)

// A keyword's bytes. The JSON is a string when they are UTF-8, else {"base64url": "..."} (SPEC §7.5.2);
// both decode to the bytes.
type KeywordValue []byte

// UnmarshalJSON takes a string as its UTF-8 bytes, and {"base64url": "..."} as base64url without
// padding (RFC 4648 §5, base64.RawURLEncoding). encoding/json's own []byte form (padded standard
// base64) is neither form, so the type needs this method.
func (k *KeywordValue) UnmarshalJSON(b []byte) error

type Facet struct {
    Field  string
    Values []FacetValue
}

type FacetValue struct {
    Value KeywordValue
    Count int64
}

type Relaxation struct {
    Level          string       // "exact" | "synonyms" | "drop_terms" | "prefix" | "fuzzy" | "fallback" | "filters"
    Applied        []string
    Original       *string      // Original and Effective: when the query was compiled from Q
    Effective      *string
    Corrected      []Correction // the JSON object's entries, in query order
    Truncated      bool
    Fallback       string       // "static_rank" | "recency" when L5 found the hits, "" otherwise
    FiltersDropped bool         // "filters_dropped"
}

// UnmarshalJSON reads "corrected", a JSON object, with json.Decoder tokens, so Corrected keeps the
// object's order: encoding/json cannot fill a slice from an object, and a map would lose the order.
func (r *Relaxation) UnmarshalJSON(b []byte) error

type Correction struct {
    Original  string // the word as the user wrote it: "Zapatilas"
    Corrected string // the term the fuzzy level searched for it, as the index holds it: "zapatillas"
}
```

`Text("runing")` is the common case. The package sends `{"q":"runing"}`. The cascade (SPEC §7.6) is
the core's job: exact, then synonyms, then dropping terms, then prefix, then edit distance, then the
collection fallback. The `Relaxation` value is how the caller sees what changed. Stricter levels rank
above looser ones. Filters are not relaxed unless `Relax.Filters` is `"last_resort"`.

`Relaxation` is on every response. A search that stopped at L0, and a plain one (`RelaxOff()`), state
`Level: "exact"` and no `Applied`. `Level` is the level of the last step the cascade built and did not
skip, and each hit's own `Level` says which step found it. `Original` is the query text as read.
`Effective` and `Corrected` describe the hit step, the last step that found a hit: its query text, and
the words the fuzzy level replaced in it (SPEC §7.6). `Fallback`, how L5 ranked its hits, is set when
L5 is the hit step, and `FiltersDropped` is true when the filter step (L6) is. `Truncated` means the
time budget (`relax.budget_ms`, default 50 ms) stopped the cascade and the response is the best so far.

A hit's `Document` and `Sort` stay JSON text until the caller reads them: `Decode` into the caller's
struct, as `Get` does, or a `json.Decoder` with `UseNumber` for a map, so an `i64` beyond 2^53 is not
rounded through a `float64`.


`Explain: true` is the request's `explain` (SPEC §7.7, `SearchRequest::explain`): each hit carries how
its score adds up. The Go type of that explanation on `Hit` is not designed yet.

An empty `Hits` with a nil error is a real answer. It happens when relaxation is off, the fallback is
`none`, or the budget stops the cascade (`Truncated: true`) where L5 cannot run past it: once L5 was
already built, or on a cursor's page before the cursor's step is searched again. Otherwise a budget
that would leave the page empty still runs L5 (SPEC §7.6 "Budget").

### Pagination

There is no iterator that holds a snapshot open across the C boundary
([c-abi.md](./c-abi.md)). `Results` is one page.

```go
q := persia.Text("shoes")
q.Limit = 20
for {
    page, err := products.Search(ctx, q)
    if err != nil {
        return err
    }
    if len(page.Hits) == 0 {
        return nil
    }
    // ... use page.Hits ...
    last := page.Hits[len(page.Hits)-1]
    q.SearchAfter = &last.Cursor
}
```

`Hit.Cursor` is the SPEC §7.4 cursor token, the `search_after` value: opaque text holding the hit's
sort values, its location, and the snapshot, collection and memtable view that produced it. The loop
above reissues the query. A cursor from another snapshot or memtable view, including one a merge has
invalidated, returns the core's error. `Offset` exists for shallow pages and is the wrong tool for a
deep walk, which is why the SPEC prefers the cursor.

`Search` does not return a total hit count. The engine collects top-k (SPEC §7.3). A count API waits
until the Rust API has one.

### Blobs

The core has blobs (SPEC §9.6): `Db::put_blob`, `Db::get_blob`, `Db::get_blob_range`, and
`Collection::put_with_blob`. The Go shape on top of them:

```go
ref, err := db.PutBlob(ctx, bytes.NewReader(file), persia.BlobMeta{MIME: "application/pdf"})
doc.Blob = ref
err = products.Put(ctx, doc)

r, err := db.Blob(ctx, ref, persia.Range{Offset: 0, Length: 1 << 20})
defer r.Close()
_, err = io.Copy(dst, r) // r is an io.ReadCloser; Read fills a caller buffer
```

Blobs belong to the database, not to a collection, as in Rust, so the calls are on `DB`.
`BlobMeta` carries five of the seven options of the core's `PutBlobOptions` (SPEC §9.6): the MIME type,
user metadata, chunk size, and the optional expected id and expected size. `bind_budget` and `resume`
have no Go form yet. The first C call of [c-abi.md](./c-abi.md) takes the MIME type only, so the other
fields need a C form it does not have yet. A knob the core does not have is not added here.

The core's `put_blob` takes a reader. It stages chunks under an upload id and binds the blob to its id
once the last byte is hashed (ADR-0034), so the id need not be known before the upload ends. The
first C call of [c-abi.md](./c-abi.md) takes one buffer, so with it `PutBlob` reads the `io.Reader` to
completion on the Go side and makes one C call. The signature stays `io.Reader` so a C call that
streams chunks can replace that without an API change. Until it exists, callers with multi-gigabyte
files hold the whole file in memory. The download side is a pull reader: `Read` fills a caller buffer
(SPEC §9.2 range reads). The core streams a whole blob from its start (`Db::get_blob`); any other
`Range` is `Db::get_blob_range`, which returns that range in one buffer that `Read` then copies out.

A read takes the whole `BlobRef`, not only its id: the core checks the reference's size and chunk size
against the stored blob (SPEC §9.6). One that does not match is `ErrInvalid`; a blob this database
does not hold is `ErrNotFound`.

The package helper `PutDocumentWithBlob` performs the two steps in the SPEC §9.5 order: blob durable,
then the document, as Rust's `Collection::put_with_blob` does in one call (the ABI does not add a third
write path for it, [c-abi.md](./c-abi.md)). A crash between them leaves an orphan blob, which the core
treats as harmless. A `Put` of a document that carries a `BlobRef` is logged only after the core checks
that this database's store has the blob; otherwise it logs nothing and fails (SPEC §9.6, no dangling
references).

`BlobRef.ID` is 64 lowercase hex characters, the text form of SHA-256
([`BlobId`](https://github.com/tomiok/persiaDB/blob/main/crates/persia-format/src/blob.rs#L19-L43)).
The caller does not compute it. If the caller passes an expected id or size and the bytes disagree,
the core binds nothing and returns `ErrInvalid`, a caller error, not corruption (SPEC §9.6, ADR-0034
item 5). The resume token the core returns for an interrupted remote upload (`Error::resume_token`,
SPEC §9.4) has no Go form yet; an upload to a local pack never resumes.

### Transactions and commits

There is no `Begin` and no `Rollback`. Multi-document transactions are out of scope (SPEC §1.2).

`Commit` makes the write durable and publishes a manifest (SPEC §8.2, local protocol SPEC §4.5). A
`Put` that has returned is already visible to `Search` on that database before `Commit`
(read-your-writes, SPEC §8.2–§8.4). Losing the process before `Commit` loses the uncommitted WAL tail
the core has not synced. The default durability of `Commit` is `Fsync` (SPEC §8.2). The SDK does not
weaken that default.

`commit_interval` and the other SPEC §14 knobs the core's `OpenOptions` has are passed through as
`Option` values. They are not hardcoded in Go.

`Close` on the database asks the core to stop background threads (ROADMAP 10.2.3) and drops the writer
lock. `Close` on a database that still has open collections returns `ErrBusy`. `defer` in the reverse
order of acquisition: collections, then the database.

## Errors

```go
var (
    ErrNotFound       = errors.New("persia: not found")
    ErrAlreadyExists  = errors.New("persia: already exists")
    ErrConflict       = errors.New("persia: writer conflict")
    ErrInvalid        = errors.New("persia: invalid argument")
    ErrCorrupt        = errors.New("persia: corrupt")
    ErrUnsupported    = errors.New("persia: unsupported format")
    ErrIO             = errors.New("persia: io")
    ErrTransient      = errors.New("persia: transient")
    ErrBusy           = errors.New("persia: busy")
    ErrPanic          = errors.New("persia: panic")
    ErrClosed         = errors.New("persia: closed")
    ErrLimit          = errors.New("persia: limit")
    ErrReadOnly       = errors.New("persia: read-only")
    ErrPoisoned       = errors.New("persia: poisoned")
    ErrCancelled      = errors.New("persia: cancelled")
)

type Error struct {
    Code Code   // the persia_status value
    Msg  string // not stable
    Err  error  // the sentinel above
}

func (e *Error) Error() string
func (e *Error) Unwrap() error
```

Callers use `errors.Is(err, persia.ErrNotFound)`. The message can change. The sentinel cannot, within
an ABI major. Codes match the table in [c-abi.md](./c-abi.md).

`ErrPanic` means the Rust stack unwound: further calls on that handle fail with `ErrPanic` until
`Close` ([c-abi.md](./c-abi.md#panics)). `Close` still releases the lock. This is a bug in the core or
the binding, not a corrupt file. Corrupt files are `ErrCorrupt`. `ErrPoisoned` is different: an earlier
write, sync or commit failed and stopped the writer (SPEC §4.5, §8.2); close and open again.

`ErrConflict` is the second writer (SPEC §8.4). The call fails immediately; it does not wait for the
other process.

The package does not retry `ErrTransient`. Search is safe to retry. Put is not, unless the caller
knows the id's new contents are the same as the attempt (upserts of the same bytes are the closest
thing to idempotent, and even that is the core's upsert, not a retry loop in Go).

## context.Context

The engine is synchronous. The storage trait's own comment says asynchronous backends block inside the
call
([storage.rs L12–L14](https://github.com/tomiok/persiaDB/blob/main/crates/persia-storage/src/storage.rs#L12-L14)).
The Rust async API (`AsyncDb`, cargo feature `async`) runs each call on the database's own small
thread pool, with no async runtime (ADR-0064). It is not this package's path: the bindings of ADR-0018
do not expose it (ADR-0064, 2026-11-27 amendment for ROADMAP 10.1.26, item 10). The synchronous API this package wraps
takes no cancel flag.

So:

- If `ctx.Err()` is already non-nil, the package returns it and does not cross into C.
- Proposed: a context deadline on `Search` is passed to the core as the request's timeout
  (`SearchRequest::timeout`, request JSON `"timeout_ms"`, SPEC §7.1.4, §7.3): the time left when the
  call starts. Past it the core stops the search at its next check and fails it with
  `PERSIA_CANCELLED`, with no hits, never a partial or relaxed page. The package returns it as an
  `*Error` whose `Err` is `ErrCancelled` (code 15). Whether that error also matches
  `context.DeadlineExceeded` under `errors.Is` is open.
- Once the C call has started, a cancel does not stop it, `Search` included: only its deadline does.
  The call runs to completion, and the package returns the operation's error if it failed, or
  `ctx.Err()` if the context ended and the operation succeeded. The operation has still happened. A
  cancelled `Put` may have been applied. Callers who need to know call `Get`.
- For every call but `Search`, `context.WithTimeout` is therefore a deadline on *starting* and on
  *observing* the result, not a preemption. The relaxation budget is `relax.budget_ms` (SPEC §7.6,
  default 50 ms), set on the query, a separate, softer limit: the core stops the cascade and sets
  `Truncated` instead of failing.
- The package does not start the C call on another goroutine in order to select on `ctx.Done`. That
  would leak a goroutine blocked in cgo for the rest of the call and invite a use of the handle after
  the caller gave up.

When the synchronous Rust API grows a real cancel flag, `Open` and `Search` will pass it through and
this section changes. Until then the limitation is part of the godoc on `Open`, not a footnote.

Deadlines and retries for a **remote server** belong to the network client (ROADMAP 14.3.5), which has
an RPC to cancel. Importing this package does not bring them.

## cgo, threads, and the process

The package is safe for concurrent use from many goroutines. The ABI serializes writers and allows
concurrent readers ([c-abi.md](./c-abi.md)). A cgo call occupies an OS thread for the duration; a long
search holds one thread. That is acceptable because the call is coarse (a query, not a posting).

`GOMAXPROCS` goroutines blocked in cgo can stall the Go scheduler if every thread is inside a search.
The core runs a search's views on its own shared pool of four threads, fewer on a machine with less
parallelism (SPEC §7.3, ADR-0064 amended 2026-11-30), which callers do not size. The package documents
that callers should not fan out unbounded goroutines into `Search`.

The writer lock is per database path, across processes. Two `Open` calls for write on the same path
fail the second with `ErrConflict`, whether they are two processes or two `DB` values.

### What can kill the process

A panic in Rust becomes `ErrPanic`. A fault on a mapped page does not: it raises `SIGBUS` (Unix) or
`EXCEPTION_IN_PAGE_ERROR` (Windows) and the process ends
([mmap.rs L1–L8](https://github.com/tomiok/persiaDB/blob/main/crates/persia-format/src/mmap.rs#L1-L8),
ADR-0010). In the core, a read-only open maps its container and its blob pack by default when the
file is on a local disk, except on Windows; `mapped_reads(false)` always uses ordinary reads, and a
read-write open maps neither (`OpenOptions::mapped_reads`, SPEC §4.7, ADR-0017 amended). The Go
package does not take that default: it opens with `mapped_reads(false)` unless the caller passes
`WithMappedReads()`.

Go and Rust in one process both have opinions about `SIGSEGV` / `SIGBUS`. Before `WithMappedReads` is
documented as supported, the binding is tested on linux, darwin, and windows with the option on, under
`go test` and under a fault injected in a child process. If Go's signal handler swallows the fault or
deadlocks, the option stays unavailable in the Go SDK and the godoc says so. The database still works
through `pread`.

## Build

Everyday install, once a release exists. The module is ROADMAP 14.6 (v1.0). Its tag follows the core `v1.0.0` tag (M15); 16.4.1 says it is not published before that tag,
not `v0.1.0-alpha` (ROADMAP 10.5.2, the core's notice that the format is still unstable):

```bash
go get github.com/tomiok/persiaDB/sdk/persia@v1.0.0
```

The default `go build` needs cgo (`CGO_ENABLED=1`) and a C linker. It does not need Rust, because the
module downloads a checksummed `libpersia.a` for the current `GOOS`/`GOARCH` into the build cache. The
first matrix is linux amd64, linux arm64, darwin amd64, darwin arm64, and windows amd64 (mingw, which is
the toolchain Go's cgo uses on Windows). musl is not in that first matrix. Details, the source-build tag,
and `PERSIA_LIB_DIR` are in [distribution.md](./distribution.md).

### Without cgo (`persia_purego`)

cgo and the static library stay the default (ADR-0018). An optional build tag loads the same API through
[`github.com/ebitengine/purego`](https://github.com/ebitengine/purego) with `CGO_ENABLED=0`. On Unix that
is `purego.Dlopen`. On Windows amd64 `purego.Dlopen` and `purego.Dlsym` are not compiled, so the tag
loads `persia.dll` with `syscall.LoadLibrary` and `syscall.GetProcAddress`, then `purego.RegisterLibFunc`.

```bash
CGO_ENABLED=0 go build -tags persia_purego
```

`persia.Open` and the rest of this page do not change. `go build -tags persia_purego` does not fetch the
shared library and does not link it in. A cgo build with `PERSIA_LIB_DIR` unset downloads `libpersia.a`;
`PERSIA_LIB_DIR` uses a library already on disk and does not fetch it. This tag does not download
`libpersia.so` on either path. The caller places the file before `Open`: beside the executable
(`libpersia.so`, `libpersia.dylib`, or `persia.dll`), or `PERSIA_LIB` set to that file's path. `Open` is
what loads it. The process starts without the library. A missing file is an error from `Open`, not a
linker error at `go build` and not a failure before `main`. `PERSIA_LIB` is a runtime variable of this
package only. It is not a SPEC §14 server knob: `persia-server` does not read it, and a future server
`PERSIA_*` knob must not take the name. The cgo build does not read it. `PERSIA_LIB_DIR` is the other
variable, a build-time directory for the static library. The platform matrix is the same five targets as
the static library. wazero is not a build mode: the tag still calls the native library. Application code
still does not import `C`. Details are in [distribution.md](./distribution.md).

`go test -race` is part of CI for this module. The race detector does not see inside the Rust static
library. Data races on the Go side of the wrapper are what it catches; races inside the engine stay the
Rust tests' job (ROADMAP 10.2).

## Small example: delete, reopen, read-your-writes

```go
if err := products.Delete(ctx, "sku-1"); err != nil {
    return err
}
// Visible to Search now, before Commit (SPEC §8.2).
// Not durable across a crash until Commit returns.
if err := products.Commit(ctx); err != nil {
    return err
}

var got Product
err := products.Get(ctx, "sku-1", &got)
if errors.Is(err, persia.ErrNotFound) {
    // deleted
}
```

Reopening the path in another process sees the committed manifest and does not see an uncommitted put.
That is the core's recovery (SPEC §8.6), tested in Rust. The Go conformance adapter checks it by
committing, closing, reopening, and searching. It does not reimplement crash injection; the core's
`FaultyStorage` and container tests already do that.
