---
title: "Milestones and dependencies"
description: "What each Persia DB milestone from M0 to v1.0 delivers, which milestones it depends on, and the post-MVP milestones through v3.0."
head:
  - tag: title
    content: "Milestones M0-M15 and later releases to v3.0 | PersiaDB"
  - tag: meta
    attrs:
      property: og:title
      content: "Milestones M0-M15 and later releases to v3.0 | PersiaDB"
  - tag: meta
    attrs:
      name: twitter:title
      content: "Milestones M0-M15 and later releases to v3.0 | PersiaDB"
---

Work is a tree: milestone, then section, then leaf. Every leaf is one issue and one pull request.
Status lives on the leaves only (`[ ]` todo, `[~]` in progress, `[x]` done). [`PROGRESS.md`](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md)
derives the rest, and it is the live status. The table below is that file, read when the site is built:
%%PROGRESS_SUMMARY%%.

A milestone is **done** when every leaf is done, and **in progress** when some of its leaves are
done or marked `[~]`, even while a dependency is unfinished (M15's benchmarks started early). A
milestone none of whose leaves have started is **ready** when its dependencies are done and
**blocked** while one is unfinished. The paragraphs under each heading say what the milestone is for.
The Snapshot column is the status.

%%MILESTONE_TABLE%%

The generated ready-next list is in [`PROGRESS.md`](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md).
That percentage is M0–M15 only. Milestones after M15 (including M40 and M42, which target v1.0) are at the end of this page.

## M0 — Project bootstrap

%%STATE_M0%% The Cargo workspace and its crates, the pinned toolchain, CI (fmt, clippy, tests, `cargo
deny`, Miri on `persia-format` and the pure parsers of `persia-engine`), the `justfile`, repo
tooling in Rust (`cargo xtask`, ADR-0003), issue templates, and the documentation scaffolding:
this repository's rules, the ADR process, ADR-0001 and
ADR-0002, and [`docs/architecture.md`](https://github.com/tomiok/persiaDB/blob/main/docs/architecture.md). No dependencies.

## M1 — Format primitives

%%STATE_M1%% Depends on M0. Pure functions in `persia-format`, no I/O, which is why the
bar for corruption handling is high: hostile bytes return an error.

It covers little-endian cursors, varints, zigzag, checked offsets, integer codecs, CRC32C, xxh3,
checksummed structs, the `None` / `Zstd` codecs, block framing, the container header and
double-buffered superblock, frames (including the streaming encoder), the memory-map reader,
golden container fixtures, and `BlobId` / `BlobRef`. The leaf list is
[`ROADMAP.md`](https://github.com/tomiok/persiaDB/blob/main/ROADMAP.md).

## M2 — Storage abstraction and local backends

%%STATE_M2%% Depends on M1. The `Storage` trait and its error types, an in-memory backend, a deterministic
failure injector for crash tests, a local object-per-file backend, and the single-file container
adapter: create, append, the three-step commit, recovery, and compaction, each with crash tests.
Also the first docker-compose file for later cloud emulators.

## M3 — Schema, documents, collections

%%STATE_M3%% Depends on M1. Field types and collection schema (including a stable schema hash and evolution
rules), document validation, JSON and CBOR, and the manifest model. Segment writing (M5) needs this and M4.

## M4 — Text analysis

%%STATE_M4%% Depends on M0. `persia-analysis` implements Unicode and whitespace
tokenizers, NFKC, lowercasing, accent folding, English, Spanish, Portuguese, French, German, and Italian stopword lists and
stemmers, synonyms, edge n-grams, and the named analyzer pipelines (`standard`, `keyword`,
`whitespace`, `en`, `es`, `pt`, `fr`, `de`, `it`). Segment writing (M5) needs this milestone.

## M5 — Segment writer and reader

Depends on M1, M3, and M4. Its state is the table above. The in-memory index builder and every section writer and reader: term
dictionary, postings, positions, norms, columns, stored documents, ids, blob references, and the
footer. Includes `verify`, inspect and dump commands, property tests against a model, golden
segments, and fuzz targets. This is the heart of the index format. Query (M7) can start from a
reader; the full write path (M6) also needs storage.

## M6 — Write path, durability, merging

Depends on M2 and M5. The memtable, the WAL and its replay, flush and the local commit protocol,
upserts and deletes via tombstone sidecars, tiered compaction, and open/recovery. Crash-loop tests
(kill the process and reopen) land here. The embedded API waits on this milestone.
Its state is the table above.

%%WRITE_PATH_NOW%%

## M7 — Query engine and ranking

Depends on M5. End-to-end tests also need M6. The query AST and a parser that does not fail on
messy user text, collection statistics, BM25F checked against hand-computed examples and the
reference scorer, boolean and phrase matching, top-k with block-max WAND, filters, sort,
pagination, facets, parallel segment search, and explain. Benchmarks of this milestone may start
the v1 performance work early (M15).

In the tree today: the query AST and compiler, the filter DSL, query limits, collection statistics,
the BM25F scorer (ROADMAP 7.1–7.3), matching with score top-k and block-max WAND (ROADMAP 7.4), and
parallel search over every segment and the memtable with a shared threshold (ROADMAP 7.6). %%MATCHING_CELL%%
[Faceted search](/guide/faceted-search/) is that request.
[Typo-tolerant search](/guide/typo-tolerant-search/) is the split between a ranked search and a typo.
%%RELAXATION_NOW%%

## M8 — Zero-results avoidance

Depends on M7. The cascade in [Feature reference](/guide/features/): orchestration, per-level rank order, the
time budget, synonyms, dropping terms, prefix, fuzzy (a banded optimal-string-alignment automaton over the term
dictionary, with a transposition counting as one edit), the fallback, typo tiers, per-query relax options, and the response metadata. Plus a synthetic typo suite and a regression
gate on the zero-result rate. %%RELAXATION_NOW%% Which levels build a query is [Typo-tolerant search](/guide/typo-tolerant-search/). Edit distance and the correction are [Fuzzy search](/guide/fuzzy-search/). Synonym groups and prefix expansion are [Synonym and prefix search](/guide/synonym-and-prefix-search/). M10, the embedded API, depends on this milestone.

## M9 — Blob store

Depends on M1 and M2. An ADR for upload staging first (SPEC §18.8), then hashing and chunking,
the local pack file, the remote key layout, ordering a blob write before the document commit, and
garbage collection that never deletes a blob a live snapshot still references. %%BLOB_NOW%%
The calls, the pack file, and the remote keys are [Blob storage](/guide/blobs/).

## M10 — Embedded API

Depends on M6, M7, M8, and M9. The first user-facing release. Public `Db` and `Collection`,
concurrency and shutdown semantics, rustdoc and examples, a README quickstart that CI actually
runs, the `persia` CLI, and a `v0.1.0-alpha` tag that states the format is unstable.
CI compares the API of `persia` with its release on crates.io in two ways: cargo-semver-checks, and the committed
snapshot `crates/persia/public-api.txt`, which also shows which structs a caller can build by their fields. A break
must be declared in the changelog. A snapshot change that breaks nothing, such as a renamed parameter, goes in a
reviewed list of accepted changes instead ([Stability](https://github.com/tomiok/persiaDB/blob/main/docs/stability.md#the-rust-api)).
`RelaxOptions`, `FacetCounts` and `FacetValue` are `#[non_exhaustive]`, built with setters and constructors, so
they can grow after 1.0 without a breaking change.
See [Embedded API](/guide/embedded-api/).

## M11 — Server

Depends on M10. The HTTP/JSON gateway and its OpenAPI spec, blob
streaming, configuration, metrics and tracing, and a docker-compose example. The gRPC service the query nodes run, with
`persia.proto`, committed generated code, unary blob calls with a size cap, collection admin calls,
health checks, authentication and TLS, limits and the container image, is ROADMAP 13.0 in M13. See [Server, cloud, and Kubernetes](/guide/server/).

## M12 — Cloud storage backends

Depends on M2, M6, and M9. S3, GCS, and Azure through one synchronous storage layer (the persia-cloud crate), the remote commit
protocol, a block cache, replicated mode, and conformance tests against MinIO, fake-gcs-server,
and Azurite. Documentation of IAM and request cost is part of the milestone.

## M13 — Distribution and Kubernetes

Depends on M10 and M12. The server the query nodes run (13.0, moved from M11), writer leases and fencing, reader refresh, hash sharding and the router,
role flags and discovery, the Helm chart, and a `kind` end-to-end test (ingest, query, kill the
writer, fail over, roll). Resharding is a design record only for v1, with an optional prototype
behind a flag.

## M14 — SDKs

Depends on M11 and M13: the stable protocol is 13.0, shard-aware routing is 13.3, and the HTTP/JSON gateway is 11.3.1.
A language-neutral conformance suite, then the Rust client and the Go client, then a compatibility matrix and release
automation. Rust and Go network clients are 14.2 and 14.3, compatibility is 14.4, and the TypeScript network client is 14.5. Those still depend on M13, and the TypeScript one also on the HTTP/JSON gateway it speaks (11.3.1). The in-process bindings are 14.6 (v1.0): they depend on M10, not on the server
([Embedded SDKs](/guide/sdks/)). The same leaves stay listed under M16. 16.4.1 and 16.6 stay v1.1. The Python HTTP client (21.2) stays v1.2.

## M15 — Benchmarks, hardening, v1.0

Depends on M1 through M14 as a release, with room to benchmark after M7. A reproducible harness and
a regression gate, SIMD and other work driven by profiles, soak and chaos tests, a security review,
and the format 1.0 freeze: open questions closed as ADRs, golden fixtures for every released
version, a documentation site (embedded, server, cloud, Kubernetes, relaxation tuning, operations),
and the `v1.0.0` release. This guide is source material for that later site (ROADMAP 15.5.4).

M0–M15 are the MVP. The live percentage in [PROGRESS.md](https://github.com/tomiok/persiaDB/blob/main/PROGRESS.md) counts only those leaves. Milestones after M15 are post-MVP and are not in the snapshot table above.

## After v1.0

| Target | Milestones | Depends on |
|---|---|---|
| v1.0 (outside M0–M15) | **M40** Embedded observability, **M42** Community and governance | M40 on the embedded API (M10); M42 on M0 |
| v1.1 | **M16** Embedded SDKs, **M17** Highlighting and snippets, **M18** Autocomplete, **M19** Import, **M31** Persia Studio, **M32** Ranking rules, **M33** Search features, **M35** Formal verification, **M36** Search aggregations and derived fields, **M38** Static browser search, **M39** Partial updates, conditional writes and expiry, **M41** RAG and framework integrations | M15, plus the feature's own deps; M31 and M38 need only M16, M35 only M1, M36 only M5 and M7, M41 only M14 |
| v1.2 | **M20** Encryption at rest, **M21** Python SDK, **M34** Backup, export, and query analytics, **M37** Bring-your-own vectors and hybrid search | M20 on storage (M2, M12) and v1.0 (M15); M21 on the network clients (M14) and the C ABI (M16); M34 on M8, M10, and M15; M37 on M7 and M15 |
| v2.0 | **M22** Multi-tenant, **M23** Persia Cloud, **M24** CDC connectors, **M25** Web dashboard | M22 before M23; M23 also needs Kubernetes (M13) and encryption (M20) |
| v2.1 | **M26** UI components | Server HTTP, highlighting, autocomplete |
| v2.2 | **M27** AI search | Format 1.0, blobs, snippets |
| v2.3 | **M28** On-device | The storage trait (M2) and the C ABI (M16); M28 itself builds the backend without mmap (28.1) |
| v3.0 | **M29** Geo, **M30** Enterprise | M29 needs query (M7) and the format freeze (M15); M30 needs Kubernetes (M13), encryption (M20), tenancy (M22), and the dashboard (M25) |

Multi-tenant is numbered before Persia Cloud because the hosted service is one file per tenant. v2.1, v2.2, and v2.3 are separate targets so a UI kit does not wait on embeddings, and embeddings do not wait on phones. Geo has no dependency on those three; it stays on v3.0 with the enterprise format work. The leaf list is [ROADMAP.md](https://github.com/tomiok/persiaDB/blob/main/ROADMAP.md).

The embedded SDKs core moved to v1.0 via 14.6 (inside M14): `persia-ffi` and `persia.h`, the embedded Go SDK, `@persiadb/node`, the embedded Python package, and their prebuilt libraries. The rows above are unchanged. Still later: 16.4.1 and 16.6 on v1.1, and the Python HTTP client (21.2) on v1.2.

M32 to M42 are described in [ROADMAP.md](https://github.com/tomiok/persiaDB/blob/main/ROADMAP.md), and this page does not repeat them. In short: M32 is ranking rules; its BM25+/BM25L leaf (32.3.1) is v1.2. M33 is CJK segmentation and pluggable tokenizers, reindex with an alias swap, delete-by-query, numeric and range facets, and distinct/group-by. M34 is backup, export, and analytics of zero-result queries. M37 is vector search over embeddings the caller supplies, and hybrid retrieval; it ships no model (the bundled model stays in M27). M38 is search in the browser over a prebuilt index. M39 is document patches and conditional writes; document expiry is v1.2. M40 is spans and a metrics hook; a slow-query log is v1.1. M41 is retrievers for RAG frameworks and a read-only lexical MCP server. M42 is community and governance; continuous fuzzing is v1.1. The v1.0 leaves of M40 and M42 are meant for the v1.0 release but sit outside M0–M15, so they do not move the MVP percentage.

## M16 — Embedded SDKs (v1.1)

The in-process core of this milestone is scheduled for v1.0 as 14.6, so those leaves are not done twice. What stays here is 16.4.1 (publish only after the v1.0 tag) and 16.6 (read-only WASM). The design is [ADR-0018](https://github.com/tomiok/persiaDB/blob/main/docs/adr/0018-embedded-sdk-bindings.md) and [`docs/sdk/`](https://github.com/tomiok/persiaDB/blob/main/docs/sdk/README.md). This page does not repeat that design. Rust and Go network clients are 14.2 and 14.3, compatibility is 14.4, and the TypeScript network client is 14.5. The browser build is M28.

## M17 — Highlighting and snippets (v1.1)

Blocked on M7 and M15. SPEC §7.7 already plans `explain` inside M7. Highlights are the post-v1 half: fragments sliced from the stored field, off unless the query asks.

## M18 — Autocomplete (v1.1)

Blocked on analysis (M4), the prefix walk (M8), the embedded API (M10), and v1.0. A `suggest` call returns completions from edge n-grams or from the term dictionary. It is not a search, and it does not run relaxation.

## M19 — Import (v1.1)

Blocked on the CLI (M10) and v1.0. `persia import` gains Elasticsearch, Meilisearch, and a SQLite FTS5 dump. JSONL import is already leaf 10.4.2. The SQLite path does not link `rusqlite`.

## M20 — Encryption at rest (v1.2)

Blocked on local and cloud storage and on v1.0. SPEC §1.2 leaves encryption to the disk for v1. This milestone encrypts bytes Persia writes, behind an incompatible format flag, including objects in the bucket. The key is not in the file.

## M21 — Python SDK (v1.2)

The embedded package is 14.6 (v1.0): it calls `persia.h`, and SPEC §13 names it in 14.6.11. The HTTP client (21.2) stays v1.2 and speaks the server's JSON. Neither one reimplements the engine.

## M22 — Multi-tenant mode (v2.0)

Blocked on cloud storage and v1.0. One `.persia` file per tenant, backups to S3, and a server route that cannot see another tenant's file. Per-document principals are M30.

## M23 — Persia Cloud (v2.0)

Blocked on Kubernetes (M13), encryption (M20), and multi-tenant files (M22). A hosted control plane with a free tier. Local reads stay local. The cloud project is the source of truth after sync. The operator UI is the M25 dashboard, not a second app.

## M24 — CDC connectors (v2.0)

Blocked on the server and v1.0. A separate process tails Postgres, MySQL, or Supabase (Supabase is the Postgres connector) and writes through the public API. Nothing in the query path talks to the database.

## M25 — Web dashboard (v2.0)

Blocked on the server and v1.0. An index explorer, a query playground, editors for boosts, synonyms, and pin/hide rules, and a list of queries that stayed empty. Auth is the server's API keys.

## M26 — UI components (v2.1)

Blocked on the HTTP API, highlighting, and autocomplete. Search box, suggestions, hits, and facets for React, Vue, and Svelte, sharing one HTTP client. These packages do not embed the engine.

## M27 — AI search (v2.2)

Blocked on blobs, v1.0, and snippets. A vector field (SPEC §18.6), hybrid ranking, an embedding model shipped in the repo, a read-only MCP server, and retrieval of passages from one file. Writing the answer stays outside the process.

## M28 — On-device (v2.3)

Blocked on the storage trait and the C ABI. iOS and Android link `libpersia`. WASM waits on a storage backend with no mmap and no POSIX fsync, which ADR-0018 already requires and which this milestone builds.

## M29 — Geo filters and sorting (v3.0)

Blocked on query and v1.0. A `geo_point` field, a bounding box, a circle, and sort by distance. Nothing here depends on M26–M28. The filters are not relaxed.

## M30 — Enterprise (v3.0)

Blocked on Kubernetes (M13), encryption (M20), multi-tenant mode (M22), and the dashboard (M25). Per-document allow and deny rules, an audit log, OpenID Connect login, and an on-premises bundle that boots without calling Persia Cloud.

## M31 — Persia Studio (v1.1)

Blocked on M16, the embedded SDKs, which include the read-only WASM build (16.6) the page loads. A read-only client that runs in the browser and does not talk to a server. The core is that WASM build. The user picks the database's `<name>.persia` file, and its `<name>.persia.blobs` pack if it has one (or the directory that holds them), with the File System Access API, which Chromium-based browsers provide. Firefox and Safari do not, and this version does not add a server for them. The page browses segments and the manifest, shows documents and tombstones, runs queries with the BM25 score breakdown, and shows WAL state. Write mode and a local `persia studio` server are out of scope. It is the seed of the v2.0 dashboard (M25).
