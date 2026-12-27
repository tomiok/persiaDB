---
title: "Getting started with PersiaDB"
description: "Getting started with PersiaDB, an alpha embedded search database for Rust: add the dependency, open a .persia file, index documents, search them, and use the persia CLI."
head:
  - tag: title
    content: "Getting started with PersiaDB: a Rust search library"
  - tag: meta
    attrs:
      property: og:title
      content: "Getting started with PersiaDB: a Rust search library"
---

PersiaDB is embedded full-text search in Rust: a library in your process, one `.persia` file, ranked results, and no search daemon.
This page shows the public API of the `persia` crate as it is on `main`, and the `persia` command-line tool.

Persia DB's first release, `v0.1.0-alpha`, is an alpha: the on-disk format is unstable until v1.0, with no compatibility promise (SPEC §15).
%%M10_BLOCKED%%
Live status is [PROGRESS.md](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md): %%PROGRESS_SUMMARY%%.
The same snapshot, by milestone, is the [roadmap](/roadmap/).

[What is an embedded search database?](/guide/embedded-search/) defines the in-process shape.
The [comparison](/guide/comparison/) places the design next to SQLite FTS5, Tantivy, and Meilisearch, and it is not a benchmark.
The [FAQ](/guide/faq/) has the short answers.
When this page and the [SPEC](https://github.com/tomiok/persiaDB/blob/main/SPEC.md) disagree, the SPEC wins.

## Add Persia to a Rust project

The first release is `0.1.0-alpha` on crates.io, a pre-release. Cargo selects a pre-release only when the requirement names it, so write the version out:

```toml
[dependencies]
persia = "=0.1.0-alpha"
```

## Open a database, index, and search

This is the [README quickstart](https://github.com/tomiok/persiaDB#quickstart), with the database in a temporary directory (the `tempfile` crate) instead of `app.persia` in the working directory; any path works:

```rust
use persia::{Db, SearchRequest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(dir.path().join("app.persia"))?; // creates app.persia if it is missing
    let notes = db.create_collection_json(
        r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#,
    )?;
    notes.put_json(r#"{"id": "n1", "body": "Hello, world"}"#)?;
    notes.put_json(r#"{"id": "n2", "body": "hello, hello again"}"#)?;
    notes.put_json(r#"{"id": "n3", "body": "goodbye"}"#)?;
    notes.commit()?;

    // Ranked with BM25F: "n2" says hello twice, so it ranks first. "goodbye" does not match.
    let page = notes.search(&SearchRequest::new("hello"))?;
    let ids: Vec<_> = page.hits.iter().map(|h| h.document.id()).collect();
    assert_eq!(ids, ["n2", "n1"]);

    // A typo still returns hits, and the response says how the query was relaxed.
    let page = notes.search(&SearchRequest::new("helo"))?;
    assert!(!page.hits.is_empty());
    println!("{:?} {:?}", page.relaxation.level, page.relaxation.corrected());
    // Fuzzy [Correction { original: "helo", corrected: "hello" }]
    // (when the fuzzy step ran within the relaxation budget, 50 ms by default; else: Fallback [])

    db.close()?;
    Ok(())
}
```

`Db::open` creates the file and any missing parent directories, and opens an existing database without replacing it (SPEC §8.1). No daemon and no configuration file are involved. With a fixed path, as in the README, a second run fails at `create_collection_json` with `ErrorCode::AlreadyExists`: use `db.collection("notes")` on an existing database, or delete `app.persia` first.

`OpenOptions` sets how a database opens: `read_only`, `create_if_missing`, `durability` (`Fsync` by default), `memtable_bytes`, `block_cache_bytes`, and more. `Db::open` accepts a path or a `file://` URL. `s3://`, `gs://`, and `az://` return `ErrorCode::Unsupported` in this build: object storage is planned (M12).

Every call returns `persia::Result`. Its `Error` carries a stable `ErrorCode` (`NotFound`, `AlreadyExists`, `Conflict`, `InvalidArgument`, `Corrupt`, `Unsupported`, `ReadOnly`, and others). The API reference is `cargo doc -p persia --open`, in a project that depends on `persia` or in a clone of the repository.

## Collections and schemas

`Db::create_collection` takes a `CollectionSchema`, built with `SchemaBuilder`. `Db::create_collection_json` takes the same schema as JSON (SPEC §6.2):

```json
{
  "name": "products",
  "fields": {
    "title": { "type": "text", "analyzer": "en", "boost": 3.0 },
    "body": { "type": "text", "analyzer": "en" },
    "brand": { "type": "keyword", "facet": true },
    "price": { "type": "f64" },
    "sales": { "type": "i64" }
  },
  "ranking": { "static_rank": { "field": "sales", "weight": 0.1, "fn": "log1p" } },
  "relaxation": { "enabled": true, "min_results": 1, "levels": "default", "fallback": "static_rank" }
}
```

Field types are `text`, `keyword`, `i64`, `f64`, `bool`, `datetime`, and `stored` (SPEC §6.1). A `text` field's `analyzer` is a built-in pipeline: `en` stems and drops stopwords. The names and what each one emits are [Text analysis](/guide/text-analysis/). Every document has a string `id` (at most 512 bytes, unique in the collection). `db.collection(name)` returns a handle on an existing collection, `collection_names` lists them, and `drop_collection` removes one.

## Documents and commits

A `Collection` takes documents as a `persia::Document` (`put`, `put_batch`), as JSON (`put_json`, `put_batch_json`), or as any `serde` type (`put_struct`). It reads them back with `get`, `get_json`, and `get_struct`, and removes one with `delete`. Documents are stored as CBOR (SPEC §6.4).

`put` is an upsert by id, and `delete` writes a tombstone. A write that returned is visible to every later read on that database, committed or not (read-your-writes, SPEC §8.4). `commit` flushes every collection's writes into segments and publishes them. The database also commits in the background on its own thread, and at `Db::close`, which joins that thread.

A database has one writer at a time, across processes: a second read-write open fails at once with `ErrorCode::Conflict`. Other handles open it read-only with `OpenOptions::new().read_only(true)` and see new commits after `Db::refresh`. A `Db` is `Send + Sync`: share it by reference or in an `Arc`.

Large payloads go into the blob pack beside the file (`<name>.persia.blobs`): `Db::put_blob`, `Db::get_blob`, `Db::get_blob_range`, and `Collection::put_with_blob`. [Blob storage](/guide/blobs/) is that API and its write order. With the cargo feature `async`, `AsyncDb` and `AsyncCollection` return futures that need no runtime.

## Search

`Collection::search` takes a `SearchRequest`: `SearchRequest::new(q)` and the builders `fields`, `filter` (or `filter_json`), `soft_filter` (or `soft_filter_json`), `sort`, `limit`, `offset`, `after` (a cursor), `facets`, `explain`, `relax`, `proximity`, and `timeout` (a deadline). `Collection::search_json` takes the same request as JSON (SPEC §7.1):

```rust
use persia::Db;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(dir.path().join("app.persia"))?;
    let notes = db.create_collection_json(
        r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#,
    )?;
    notes.put_json(r#"{"id": "n1", "body": "Hello, world"}"#)?;

    // Relaxation off: nothing is spelled "helo", so the page is empty.
    let page = notes.search_json(r#"{"q": "helo", "limit": 5, "relax": false}"#)?;
    assert!(page.hits.is_empty());

    // Relaxation on (the default): the typo still finds n1.
    let page = notes.search_json(r#"{"q": "helo", "limit": 5}"#)?;
    let ids: Vec<_> = page.hits.iter().map(|h| h.document.id()).collect();
    assert_eq!(ids, ["n1"]);

    db.close()?;
    Ok(())
}
```

A `SearchResponse` has `hits` (each with `document`, `score`, the relaxation `level` that found it, and a `cursor`), `facets`, `relaxation`, and `next_cursor()`. Scoring is BM25F plus an optional static rank (SPEC §7.2). %%MATCHING_CELL%% How a hit is scored is [BM25F ranking](/guide/ranking/). Facets, sort, cursors, deadlines, and explain are [Faceted search](/guide/faceted-search/).

### Relaxation

%%RELAXATION_NOW%% If a query has fewer than `min_results` hits (default 1), the engine walks a cascade and stops at the first level that has enough hits (SPEC §7.6). The cascade is [Typo-tolerant search](/guide/typo-tolerant-search/). Edit distance, the correction, and the fallback are [Fuzzy search](/guide/fuzzy-search/). Synonym groups and prefix expansion are [Synonym and prefix search](/guide/synonym-and-prefix-search/).

| Level | Name | What changes |
|---|---|---|
| L0 | `exact` | Every analyzed term is required; an [`OR` group](/guide/typo-tolerant-search/#or) is satisfied by any one of its operands |
| L1 | `synonyms` | Collection synonyms, OR within a group |
| L2 | `drop_terms` | Require fewer terms. A term no document holds is least important, then a stopword, then a lower IDF |
| L3 | `prefix` | Prefix-expand the last term if it has at least 2 characters, and other analyzed terms of at least 3 |
| L4 | `fuzzy` | Edit distance 1 (length 4–7) or 2 (length 8 or more). Report a correction when this step found the hits |
| L5 | `fallback` | Static rank, then index-location recency, flagged with `fallback`. `none` builds no step |
| L6 | `filters` | Only with `relax.filters: "last_resort"`, after every enabled earlier level: L0's words without the request's `soft_filter` (the hard `filter` stays). A query that has no `soft_filter`, or that searches no word, does not build it. `"filters_dropped": true` only when this step found the hits |

The request's `filter` is never relaxed; its `soft_filter` is dropped only by L6, when `relax.filters` is `"last_resort"`. `relax: false` on a request turns the cascade off.

The response says what happened. In Rust, `SearchResponse::relaxation` has `level`, `applied`, `original`, `effective`, and `truncated`, and the accessors `corrected()`, `fallback()`, and `filters_dropped()`. In the response JSON (SPEC §7.5.2) the same object reads, for the query `helo` above, when the fuzzy step ran within the relaxation budget:

```json
{
  "level": "fuzzy",
  "applied": ["prefix", "fuzzy"],
  "original": "helo",
  "effective": "hello",
  "corrected": { "helo": "hello" },
  "truncated": false,
  "filters_dropped": false
}
```

The relaxation budget (`budget_ms`, 50 ms by default) starts after the exact level. On a machine that stalls past it before the fuzzy step finishes, L5 `fallback` fills the page instead: the object reads `"level": "fallback"`, `"fallback": "recency"`, an empty `"effective"` and `"corrected"`, and `"truncated": true`, and `"applied"` lists the steps that finished before the budget passed, then `"fallback"` (`["fallback"]`, or `["prefix", "fallback"]`).

## Command line

The binary is `persia`, in the `persia-cli` crate. `cargo install persia-cli --version 0.1.0-alpha` builds it from crates.io (Cargo installs a pre-release only when the version names it), and the [`v0.1.0-alpha` release](https://github.com/tomiok/persiaDB/releases/tag/v0.1.0-alpha) has prebuilt archives of it. On Linux and macOS, the install script installs the archive of your machine from the newest Release, after checking the release's signature with [cosign](https://docs.sigstore.dev/cosign/system_config/installation/) and the archive's checksum (without cosign, `--no-signature` installs with the checksum alone; `--version X.Y.Z` picks a release, `--to <dir>` the directory, `~/.local/bin` by default). Read it before you run it:

```bash
curl --proto '=https' --tlsv1.2 -fsSLO https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.sh
sh install.sh
```

On Windows (x86_64), the PowerShell install script does the same with the `.zip` of the Release, in Windows PowerShell 5.1 or PowerShell 7 (`-NoSignature`, `-Version X.Y.Z`, `-To <dir>`, `~\.local\bin` by default; it does not change the PATH). Read it before you run it:

```powershell
Invoke-WebRequest -UseBasicParsing -OutFile install.ps1 https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

With [Homebrew](https://brew.sh), on macOS and Linux, the tap [`tomiok/homebrew-persia`](https://github.com/tomiok/homebrew-persia) installs the archive the install script installs, of the Release the tap was last updated to (by hand, after each Release), checked against the `sha256` its formula took from the release's signed checksum file (Homebrew itself checks no signature):

```bash
brew install tomiok/persia/persia
```

The full name taps the repository and trusts that one formula of the tap, and in a terminal Homebrew asks you to confirm it; after it the short name works too (`brew upgrade persia`). To install by the short name, `brew install persia`, tap and trust the tap first: `brew tap tomiok/persia`, then `brew trust tomiok/persia`.

From the release after `0.1.0-alpha` on, `cargo binstall persia-cli@X.Y.Z` also installs the prebuilt binary (name the version: like Cargo, binstall picks a pre-release only then), but by default checks no signature and no checksum.

From a clone of the repository, run it as `cargo run -p persia-cli -- <command>`. Import a JSON Lines file into a new database, search it, and print its statistics:

```bash
echo '{"name": "notes", "fields": {"body": {"type": "text"}}}' > notes.schema.json
echo '{"id": "n1", "body": "hello, world"}' > notes.jsonl
persia import app.persia --collection notes --schema notes.schema.json --input notes.jsonl
persia search app.persia --collection notes --query helo
persia stats app.persia
```

| Command | What it does |
|---|---|
| `persia import <file> --collection <name> [--schema <schema.json>] [--input <jsonl>] [--json]` | Puts one document per JSON Lines line (standard input by default) and commits at the end. `--schema` names a file holding the collection's schema JSON; it creates the database and the collection if they are missing. The first bad line stops the import. |
| `persia search <file> --collection <name> (--query <text> \| --request <json>) [--json]` | Runs one search, read-only. `--query` uses every default, relaxation included. `--request` takes a request JSON. `--json` prints the response JSON. |
| `persia stats <file> [--json]` | What a read-only open reports: the last commit, live and dead space, the WAL, the blob pack, and each collection's schema, documents, and segments, with each `text` field's analyzer version and a mark on a superseded one. |
| `persia dump documents <file> --collection <name>` | Writes a collection's live documents as JSON Lines, the form `import` reads. |
| `persia verify <file> [--quick \| --deep]` | Checks a whole database read-only, including its blob pack. |
| `persia compact <file> [--json]` | Rewrites the container without its dead frames. |
| `persia gc <file> [--grace <age>] [--json]` | Collects the blob pack: deletes the blobs no document references. |
| `persia bench [--dir <dir>] [--docs <n>] [--queries <n>] [--seed <n>] [--json]` | A quick micro-benchmark of this build in a scratch directory (created under `--dir`, or the system temporary directory) that is removed afterwards. Its numbers are local guidance only, not a published benchmark. |
| `persia inspect container <file> [--id <id>]` | The superblock and the frames after it. |
| `persia inspect segment <file> --schema <schema.json> [--verify]`, `persia dump segment <file> --schema <schema.json> --field <name> [--term <term>]` | One segment file: its structure, or a field's terms and postings. `--schema` names the schema file the segment was written with. |
| `persia container files <file>`, `persia container sweep <file> [--quarantine]` | Lists or removes the temporary and quarantine files next to a database. |
| `persia store files <root>`, `persia store sweep <root> [--force]` | The same for a local object store directory. |

`persia --help` and `persia <command> --help` print every option. Exit status is 0 on success, 2 on a usage error, 3 on corrupt data or a missing referenced blob, 4 when the file is not a Persia container, and 1 on any other failure.

## What is not there yet

- **Server.** The `persia-server` in the `v0.1.0-alpha` release is a placeholder binary: it prints "not implemented" and exits with status 1, whatever it is asked except `--version`. On `main` it is a gRPC server in development that serves `Commit`, `Stats`, the collection admin calls (`CreateCollection`, `ListCollections`, `DropCollection`), the document calls (`Put`, `Delete`, `Get`), `Search`, and the unary blob calls (`PutBlob`, `GetBlob`; at most 16 MiB of data each, ROADMAP 13.0.7). It has no authentication or TLS (13.0.11), and no HTTP server runs. See [Server, cloud, and Kubernetes](/guide/server/).
- **Object storage.** S3, GCS, and Azure Blob backends are M12. Kubernetes sharding and stateless query nodes are M13.
- **SDKs.** Rust, Go, and TypeScript network clients follow the server (the TypeScript one speaks its HTTP/JSON gateway). Embedded Go, TypeScript, and Python bindings that open a file in-process are planned for v1.0 ([Embedded SDKs](/guide/sdks/)).
- **A stable release.** `0.1.0-alpha` is a pre-release, and the on-disk format can change before v1.0.

## The crates underneath

`persia` is the crate an application calls. The engine crates below it are in the same repository and are published at the same version; they are not stable APIs. `persia-format` holds the on-disk codecs, `persia-storage` the `Storage` trait and the single-file container, `persia-analysis` the tokenizers and analyzers, `persia-engine` segments, the WAL, query execution, and relaxation, and `persia-blob` the blob pack. [Crate architecture](/guide/architecture/) shows the layers, and the [code](/guide/code/) page quotes their exports.

## Common questions

The [FAQ](/guide/faq/) answers the same kind of question for status, how this differs from SQLite FTS5, Tantivy, and Meilisearch, the file format, crash safety, SDKs, and the license.

### Can I add Persia to a Rust project today?

Yes, as `persia = "=0.1.0-alpha"`, with the alpha's caveats above: no compatibility promise, and a format that can still change. See [Add Persia to a Rust project](#add-persia-to-a-rust-project).

### How do I read which relaxation was applied?

From `SearchResponse::relaxation` (SPEC §7.6): `level`, `applied`, `original`, `effective`, `corrected()`, `fallback()` when L5 found the hits, and `filters_dropped()`. Each hit also carries the `level` that found it, and stricter levels rank above looser ones. See [Typo-tolerant search](/guide/typo-tolerant-search/) and [Fuzzy search](/guide/fuzzy-search/).

### Is the on-disk format stable?

No. Format version 1.0 is a draft until the v1.0 release (SPEC §15). There is no compatibility promise. A change to the bytes requires a SPEC edit, a version or feature-flag bump, an ADR, and a golden fixture.

### Is there a server, a cloud backend, or a client SDK?

Not one to build on yet. The gRPC server (ROADMAP 13.0, in M13) is in development: on `main` it serves `Commit`, `Stats`, the collection admin calls, the document calls, `Search`, and the unary blob calls (13.0.7), with no authentication or TLS (13.0.11) and no client SDK; the HTTP/JSON gateway and blob streaming are M11. S3, GCS, and Azure Blob are M12. Kubernetes sharding is M13. Rust and Go network clients are 14.2 and 14.3, compatibility is 14.4, and the TypeScript network client is 14.5, after M13 and the HTTP/JSON gateway (ROADMAP 11.3.1). Embedded Go, TypeScript, and Python bindings are scheduled for v1.0 as ROADMAP 14.6 ([Embedded SDKs](/guide/sdks/)). Embedded mode has no authentication (SPEC §12.3) and no config file (SPEC §14).

### Why is a query supposed to avoid empty results?

That is a product rule (SPEC §7.6), not an optional plugin. A query that matches nothing is relaxed step by step, and the response says what changed. %%RELAXATION_CELL%% [Typo-tolerant search](/guide/typo-tolerant-search/) is the cascade. [Fuzzy search](/guide/fuzzy-search/) is the edit-distance step. [Faceted search](/guide/faceted-search/) is the request that search runs.

### Where is the source of truth?

[SPEC.md](https://github.com/tomiok/persiaDB/blob/main/SPEC.md) for behavior. [ROADMAP.md](https://github.com/tomiok/persiaDB/blob/main/ROADMAP.md) for planned work. [PROGRESS.md](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md) for what is done. This site is a reading of those files. [For AI agents](/guide/for-agents/) is the short version of the same constraints.
