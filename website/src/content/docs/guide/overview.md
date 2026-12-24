---
title: "Overview"
description: "What Persia DB is: an embedded, single-file search database written in Rust, what already works in the alpha, and why it is built this way."
head:
  - tag: title
    content: "Embedded single-file search database in Rust | PersiaDB"
  - tag: meta
    attrs:
      property: og:title
      content: "Embedded single-file search database in Rust | PersiaDB"
  - tag: meta
    attrs:
      name: twitter:title
      content: "Embedded single-file search database in Rust | PersiaDB"
---

> **Status: alpha.** The embedded Rust API (`persia::Db`, `persia::Collection`) opens a local file, indexes, commits, and searches.
> The server is in development and does not serve documents or search yet; the cloud storage backends and the SDKs are not built yet, and the on-disk format is unstable until v1.0.
> There is no compatibility promise. Counts on the [milestones page](/guide/roadmap/) are read from
> [PROGRESS.md](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md) when the site is built:
> %%PROGRESS_SUMMARY%%.

[SPEC.md](https://github.com/tomiok/persiaDB/blob/main/SPEC.md) is the design contract (draft v0.1, format version 1.0, frozen since `v0.1.0-alpha`, with no compatibility promise until v1.0).
When these pages and the SPEC disagree, the SPEC wins.
[docs/architecture.md](https://github.com/tomiok/persiaDB/blob/main/docs/architecture.md) is the map of the code for contributors.

Persia DB is an embedded, single-file, cloud-native search database, written in Rust.
Think "SQLite for search": open a file, index documents, and get ranked results that, by default,
never come back empty. The same segment bytes can live in a local file or in object storage
(S3, GCS, Azure Blob) and can be served by stateless query nodes on Kubernetes.

A longer definition of the embedded library — in your process, one file, no search server — is
[What is an embedded search database?](/guide/embedded-search/).
Where the design sits next to SQLite FTS5, Tantivy, and Meilisearch is
[Comparison](/guide/comparison/). That page is not a benchmark. Searches run through `Collection::search` (or `search_json`), on a `Collection` from `Db::create_collection` or `Db::collection`; the embedded API milestone (M10) is still in progress.
How a query with too few hits is loosened is [Typo-tolerant search](/guide/typo-tolerant-search/). Edit distance, the correction, and the fallback are [Fuzzy search](/guide/fuzzy-search/). Synonym groups and prefix expansion are [Synonym and prefix search](/guide/synonym-and-prefix-search/).
Filters, facets, sort, and paging are [Faceted search](/guide/faceted-search/).
Short answers on status, the file format, crash safety, SDKs, and the license are on the [FAQ](/guide/faq/).

A local database is one file, or two once it stores a blob (SPEC §4, §9):

- `<name>.persia` — the index container (header and checksummed frames).
- `<name>.persia.blobs` — a content-addressed pack of client files (PDF, images, video), referenced from documents. It is created by the first blob stored: a database without blobs is the one `.persia` file.

The engine (index format, analysis, scoring, query execution) is written in this repository.
[ADR-0001](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0001-own-engine-and-allowed-dependencies.md) records that decision and the closed list of
allowed libraries.

## What works today

The workspace exists and CI runs (ROADMAP M0, the project bootstrap, done), and
`persia-format` implements the byte-level primitives that later layers build on (ROADMAP M1, done):

- Bounds-checked little-endian readers and writers, canonical LEB128 varints, zigzag signed integers,
  and checked offset and length types (SPEC §4.1).
- Integer codecs used inside segment sections: delta coding, 128-value bit-packing, postings
  blocks, and frame-of-reference blocks for numeric columns (SPEC §5.2.1, [ADR-0004](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0004-integer-block-codecs.md)).
- CRC32C, xxh3-64/128, and a helper for CRC-protected fixed-size structures (SPEC §4.1–§4.3).
- Block compression codecs `None` and `Zstd`, with a decompression-bomb guard on every decode
  (SPEC §5.2, [ADR-0005](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0005-block-compression-codecs.md), ROADMAP 1.4).
- Block framing of segment sections: per-block CRC and codec, and a block table that locates every
  block, so one block can be fetched and decoded on its own (SPEC §5.2, [ADR-0006](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0006-block-framing.md), ROADMAP 1.5).
- The container header (magic, versions, feature flags, page size) and the two superblock slots, with
  the rules for picking the active slot (SPEC §4.2–§4.3, [ADR-0007](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0007-container-header-and-superblock.md), ROADMAP 1.6).
- Frames: encode, decode, scan, and the streaming encoder, including a zstd payload flag and the classes of scan end
  (SPEC §4.4, [ADR-0009](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0009-frame-validation-and-scan-end.md), ROADMAP 1.7).
  The memory-map reader and `BlobId` / `BlobRef` are in the same crate.

Those pieces are library code. %%LIBRARY_NOW%%
See [Getting started](/guide/getting-started/) and [Milestones](/guide/roadmap/).

The first release, `v0.1.0-alpha`, is ROADMAP M10. Its format, 1.0, is frozen: a file a later layout change writes
cannot be misread by an older release, and the promise to keep reading old files starts at `v1.0` (M15).

## Why

Five properties the design does not trade away:

1. **Zero friction.** `Db::open("app.persia")` just works. No daemon and no config file for the embedded
   library. The open creates the container and any missing parent directories; `OpenOptions` can require the
   file to exist or open it read-only (SPEC §8.1, §14; ROADMAP 10.1.9). Server configuration is flags today
   (SPEC §14); `PERSIA_*` environment variables and an optional TOML file, with production-safe defaults,
   are planned: M11 (ROADMAP 11.4.1).
2. **Own engine.** Index format, analysis, BM25F scoring, and query execution live in this repository,
   behind a small allowed-dependency list (ADR-0001).
3. **Never zero results by default.** A query that matches nothing is relaxed step by step, and the
   response says exactly what changed (SPEC §7.6). %%RELAXATION_CELL%% The query compiler
   and the BM25F scorer are library code. See [BM25F ranking](/guide/ranking/),
   [Typo-tolerant search](/guide/typo-tolerant-search/),
   [Fuzzy search](/guide/fuzzy-search/),
   [Faceted search](/guide/faceted-search/), and
   [Feature reference](/guide/features/).
4. **Cloud-native.** Segments are immutable. A local commit and an object-storage commit publish the
   same segment bytes. Query nodes are stateless. Planned: M12, M13.
5. **Correctness, then speed.** Checksums, crash-safe commits, and fuzzed parsers come before
   performance claims. SPEC §16.2 lists benchmark targets and labels them as targets, not promises.
   Internal baselines recorded so far (among them integer codecs, analyzers, segment build/read/merge, memtable, WAL and write path, query execution, relevance, blob hashing and chunking, block cache) live in [`docs/benchmarks.md`](https://github.com/tomiok/persiaDB/blob/main/docs/benchmarks.md); they are single-machine snapshots, not product claims.

## Goals and non-goals

Goals (SPEC §1.1): embedded search with an optional server; BM25F plus filters, facets, and
zero-results avoidance; the same segment bytes locally or in object storage; horizontal scale by
shard; content-addressed blobs; the embedded Rust API, embedded Go and TypeScript bindings, and Rust, Go, and TypeScript network clients; a power loss at any point leaves committed data intact.

Out of scope for v1 (SPEC §1.2):

- Text extraction, OCR, and transcription. Clients supply text; blob bytes stay opaque.
- Vector or semantic search. The format reserves a feature flag for a later layout (SPEC §18.6).
- SQL, joins, multi-document transactions, and cross-collection queries.
- More than one writer on the same shard. A lease enforces a single writer (SPEC §11.3).
- Encryption at rest inside the file format. That stays with the disk or the storage service.

The types that already exist are quoted on the [Code](/guide/code/) page.
