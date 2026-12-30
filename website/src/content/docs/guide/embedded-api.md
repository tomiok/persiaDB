---
title: "Embedded API"
description: "The persia crate's embedded Rust API: Db::open, OpenOptions, collections, documents, search, blobs, errors, and the async handles."
head:
  - tag: title
    content: "Embedded Rust API: Db::open, collections, and search | PersiaDB"
  - tag: meta
    attrs:
      property: og:title
      content: "Embedded Rust API: Db::open, collections, and search | PersiaDB"
  - tag: meta
    attrs:
      name: twitter:title
      content: "Embedded Rust API: Db::open, collections, and search | PersiaDB"
---

The `persia` crate is the embedded API: open a file with `Db::open`, and it works, with no daemon and no configuration file (SPEC §8, §9.6, §14). The usage walkthrough, including the quickstart, is [Getting started](/guide/getting-started/); the short answers are the [FAQ](/guide/faq/). %%M10_BLOCKED%% The first release is `0.1.0-alpha` on crates.io, a pre-release, which the requirement names: `persia = "=0.1.0-alpha"`. The API reference is `cargo doc -p persia --open`, in a project that depends on `persia` or in a clone.

## A whole program

The sample opens a database in a temporary directory (the `tempfile` crate); any path works.

```rust
use persia::{
    Db, Document, ErrorCode, FieldKind, OpenOptions, SchemaBuilder, SearchRequest, TextOptions, Value,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.persia");
    let db = Db::open(&path)?; // created: it did not exist

    // A schema built in code; `create_collection_json` takes the same schema as JSON (SPEC §6.2).
    let schema = SchemaBuilder::new("notes")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()?;
    let notes = db.create_collection(schema)?;
    let body = notes.schema()?.field("body").map(|f| f.id()).ok_or("no body field")?;

    // A write is visible to every later read, before any commit (read-your-writes, SPEC §8.4).
    notes.put(&Document::new("n1").with(body, Value::String("hello world".into())))?;
    assert!(notes.get("n1")?.is_some());
    let page = notes.search(&SearchRequest::new("hello").limit(10))?;
    assert_eq!(page.hits.len(), 1);

    // One writer per file: a second read-write open fails at once.
    let second = Db::open(&path).err().ok_or("a second writer opened")?;
    assert_eq!(second.code(), ErrorCode::Conflict);

    // A reader beside the writer shows what its open found, and the writer's later writes after `refresh`.
    let reader = OpenOptions::new().read_only(true).open(&path)?;
    notes.put(&Document::new("n2").with(body, Value::String("hello again".into())))?;
    assert!(reader.collection("notes")?.get("n2")?.is_none());
    reader.refresh()?;
    assert!(reader.collection("notes")?.get("n2")?.is_some());

    reader.close()?;
    db.close()?; // the final commit, then the writer lock is free
    Ok(())
}
```

Whole programs beyond this one are the crate's examples, [`crates/persia/examples/`](https://github.com/tomiok/persiaDB/tree/main/crates/persia/examples): `quickstart`, `products_search` (a catalog with a filter, a sort, facets and paging), `blobs` and `relaxation_demo`. Each asserts what it shows and runs in CI; in a clone, `cargo run -p persia --example products_search` runs one.

## Open and close

- `Db::open` takes a path or a `file://` URL. It creates the container and any missing parent directories when nothing is at the path, and opens an existing database without replacing it (SPEC §8.1). `s3://`, `gs://`, and `az://` return `ErrorCode::Unsupported` in this build: object storage is milestone M12.
- `OpenOptions::new()` (also its `Default`) sets how a database opens, and `OpenOptions::open` opens it: `create_if_missing` (on by default; `false` requires the file to exist and creates nothing), `read_only` (opens an existing file, creates nothing, takes no lock), `durability`, `memtable_bytes`, `idle_flush`, `commit_interval`, `merge_threads`, `block_cache_bytes`, `mapped_reads`, and with the `async` feature `async_threads`. Read-only wins when creation is also requested, including the default: that combination is not an error, nothing is created, and a missing path fails. Go, TypeScript, and the C ABI are specified to use that same rule (SPEC §13.1).
- A read-write `Db` commits and merges on its own maintenance thread, as its `OpenOptions` say. A program never schedules a commit or a merge itself (SPEC §8.2, ROADMAP 10.2.6). `Db::close` makes the final commit and joins that thread. Dropping a `Db` waits at most 5 seconds and cannot report an error, so prefer `close`.
- A read-only `Db` shows one fixed state until `Db::refresh`. `Db::backup` writes a copy of the database, and of its blob pack, to a new path (SPEC §4.8). `Db::path`, `Db::is_read_only`, and `Db::block_cache_stats` read the handle.

## Collections and documents

- `Db::create_collection` (a `CollectionSchema` from `SchemaBuilder`), `Db::create_collection_json`, `Db::create_collection_json_stored` (which also returns the stored schema's JSON), `Db::collection`, `Db::collection_names`, and `Db::drop_collection`. `Collection::schema` reads the schema back, and `Collection::schema_json` reads it as JSON. Creating and dropping a collection are committed before the call returns.
- `Collection::put` (a `Document`), `put_batch`, `put_json`, `put_batch_json` (every text is read before any document is put), `put_struct` (any `serde::Serialize`), `get`, `get_json`, `get_struct`, `to_struct`, and `delete`. `put` is an upsert by id. A `put_batch` that returns `Ok` is seen whole from then on, and none of it before, except when one of its documents finds the memtable full (`OpenOptions::memtable_bytes`): the batch flushes it first, which syncs and publishes the documents before that one, and readers see them from then on.
- `Collection::commit` (or `Db::commit`) flushes every collection's writes into segments. A write is durable at its `Durability` whether or not it is committed. `Collection::with_durability` gives a handle its own level. [Durability and crash recovery](/guide/durability/) is what each level keeps.

## Search

`Collection::search` takes a `SearchRequest` (`SearchRequest::new(q)` and its builders), and `Collection::search_json` takes the request JSON (SPEC §7.1). A `SearchResponse` holds `hits`, `facets`, `relaxation`, and `query_truncated`, and `SearchResponse::to_json` writes the response JSON (SPEC §7.5.2). %%QUERY_CELL%%

When a query finds fewer than `min_results` hits, the search walks the relaxation cascade (SPEC §7.6). L4 fuzzy rewrites a typo and reports the correction when that step found the hits; L5 fallback ranks by static rank, then index-location recency, ignores the request's `sort`, and flags that order (`Relaxation::fallback`). With `relax.filters: "last_resort"`, one last step (L6) drops the request's `soft_filter` (the hard `filter` stays) when every earlier level found fewer than `min_results` hits. A query that searches no word does not plan it, and `Relaxation::filters_dropped` is true only when that step supplies the hits (ROADMAP 8.2.6). %%RELAXATION_CELL%% See [Synonym and prefix search](/guide/synonym-and-prefix-search/), [Typo-tolerant search](/guide/typo-tolerant-search/), [Filtered search](/guide/filtered-search/), and [Faceted search](/guide/faceted-search/).

## Blobs

`Db::put_blob` stores bytes from any `std::io::Read` and returns a `BlobRef` once the blob is durable. `Db::get_blob` returns a `BlobReader`, and `Db::get_blob_range` reads one byte range. `Collection::put_with_blob` stores the blob first, then logs the document that references it. [Blob storage](/guide/blobs/) is that API and its write order.

## Errors

Every call returns `persia::Result`. Its `Error` is opaque: `Error::code` returns a stable `ErrorCode` (`NotFound`, `AlreadyExists`, `Conflict`, `InvalidArgument`, `Corrupt`, `Unsupported`, `Io`, `Transient`, `Closed`, `Limit`, `ReadOnly`, `Poisoned`, `Cancelled`, and `Busy` and `Panic`, which are reserved for the planned C ABI and never returned from Rust), `Error::message` the text, and `std::error::Error::source` the lower layer's error. Corrupted bytes are `ErrorCode::Corrupt`, never a panic. The codes are the numbers of the [C ABI's table](https://github.com/tomiok/persiaDB/blob/main/docs/sdk/c-abi.md) (`ErrorCode::number`, `ErrorCode::as_str`).

A failed write, sync or commit stops the database, or its blob pack, from writing until it is opened again; later writes answer `Poisoned`, and reads go on. `Db::is_poisoned` says so without a write, also after a background commit that failed. Close the database and open it again.

## Threads and async

`Db` is `Send` and `Sync`: share it by reference or in an `Arc`. A `Collection` owns a share of the database and is `Clone`. Reads take no lock and never wait for a write. A second writer fails immediately, in this process or another (SPEC §8.4).

With the cargo feature `async`, `AsyncDb` and `AsyncCollection` offer every call of `Db` and `Collection` but `get_blob` (below): those that do I/O return futures (`JobFuture`), and those that do none (`AsyncDb::path`, `is_read_only`, `quarantined`, `block_cache_stats`, `committed_seq`, `is_poisoned`, `collection`, `collection_names`, and `AsyncCollection::name`, `schema`, `schema_json`, `durability`, `with_durability`, `to_struct`) are synchronous. `AsyncDb::open`, `open_with` and `close` each run on a thread of their own; the other calls that do I/O run on a small pool of the database's own threads (`OpenOptions::async_threads`, `min(4, cores)` by default). There is no async `get_blob`, because a `BlobReader` reads on the caller's thread: an async program reads a blob in ranges with `AsyncDb::get_blob_range`. The futures need no async runtime: any executor, or a short `block_on`, polls them. The synchronous API is the core (ADR-0064).

## Block cache

A `Db` keeps the blocks it has decoded from its segments in a cache, so a later read of one does not decompress and check it again (SPEC §10.6). `OpenOptions::block_cache_bytes` sets the size of that cache in decoded bytes, and `Db::block_cache_stats` reads how it is used.

- **Size.** Unset, the size is half the database file's length at the open, at least 64 MiB: a measured rule (ROADMAP 15.2.4 as revised by 15.2.25, ADR-0070). On the comparison harness's 200k-document and 500k-document indexes that holds everything a warm `term` or `and` query decodes, with every projection; the engine started at a fixed 8 MiB, which was not measured, and a fixed 64 MiB held the larger index's rows only without the stored fields. The length is read once, at the open: a `Db` that grows afterwards keeps its size until it is opened again, and a file the open creates starts at 64 MiB. The cost is memory in proportion to the index, at most that many decoded bytes per `Db` once the cache is full, and nothing at the open; a process with many `Db`s, or little memory beside a large index, sets a size, which is taken as it is. Every size opens, and the open reserves nothing. `0` keeps nothing, so every read decodes its block again and returns the same results. A size larger than what the database decodes to never evicts.
- **One cache per `Db`.** Two `Db`s of one process never share a cache, also when they open the same file: each has the size its own open asked for, and their sizes add up. A read-only `Db` uses its cache at the open and at every `Db::refresh`.
- **Counters.** `BlockCacheStats` holds `hits` and `misses`, which count from the open and are never reset, and `entries`, `bytes`, and `capacity`: what the cache holds now, and its size. A refresh keeps the cache and its counters. Today it also opens every segment again, even when nothing changed, so the blocks cached before it are decoded again when they are next read. That is how the refresh is built now, not something to rely on. ROADMAP 6.6.13 plans a refresh that keeps the unchanged segments and their cached blocks whenever it does not have to load the whole database again. It would still open every segment again after a commit that flushed writes the reader had already read from the log. A `Db` opened again starts from an empty cache.

```rust
use persia::{Db, OpenOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.persia");
    let db = OpenOptions::new().block_cache_bytes(32 << 20).open(&path)?;
    let notes = db.create_collection_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)?;
    notes.put_json(r#"{"id": "a", "body": "quick brown fox"}"#)?;
    db.commit()?; // into a segment: reads of it go through the cache

    assert!(notes.get("a")?.is_some()); // decodes the blocks it reads
    assert!(notes.get("a")?.is_some()); // the same blocks, from the cache
    let stats = db.block_cache_stats()?;
    assert_eq!(stats.capacity, 32 << 20);
    assert!(stats.misses > 0 && stats.hits > 0 && stats.bytes <= stats.capacity);
    println!("{} of {} reads were hits", stats.hits, stats.hits + stats.misses);

    // Another `Db` of the same file has a cache of its own, of the size its own open asked for: unset, half
    // the file's length at the open, at least 64 MiB (this small file gets the floor).
    let reader = OpenOptions::new().read_only(true).open(&path)?;
    assert_eq!(reader.block_cache_stats()?.capacity, 64 << 20);
    reader.close()?;
    db.close()?;
    let reopened = Db::open(&path)?; // opened again: an empty cache, and its own counters
    assert_eq!(reopened.block_cache_stats()?.hits, 0);
    reopened.close()?;
    Ok(())
}
```

## Configuration

Embedded mode has no authentication and no config file. Knobs are `OpenOptions` builders with defaults (SPEC §14): a 64 MiB memtable with a 10 second idle flush, a 60 second commit interval, `Fsync` durability, one merge thread, and a block cache of half the file's length, at least 64 MiB (see [Block cache](#block-cache)). Blob options are per call (`PutBlobOptions`), and relaxation settings are per collection (the schema's `relaxation`) or per request (`SearchRequest::relax`).

## Command line

The `persia` binary (`persia-cli`) works on the same files: `stats`, `verify`, `compact`, `gc`, `import`, `search`, `dump documents`, `bench`, and the `inspect` and file-sweep commands. [Getting started](/guide/getting-started/#command-line) lists them. The `v0.1.0-alpha` release says, at the top of its notes, that the format is still unstable (ROADMAP 10.5.2).
