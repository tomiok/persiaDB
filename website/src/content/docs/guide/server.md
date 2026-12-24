---
title: "Server, cloud, and Kubernetes"
description: "The planned Persia DB gRPC and HTTP server, S3, GCS, and Azure Blob storage, Kubernetes sharding, and the Rust, Go, and TypeScript network SDKs."
head:
  - tag: title
    content: "Planned gRPC server, object storage, Kubernetes | PersiaDB"
  - tag: meta
    attrs:
      property: og:title
      content: "Planned gRPC server, object storage, Kubernetes | PersiaDB"
  - tag: meta
    attrs:
      name: twitter:title
      content: "Planned gRPC server, object storage, Kubernetes | PersiaDB"
---

**Planned.** Nothing here is running. The server the query nodes run (ROADMAP 13.0, in M13) starts after the embedded API; the HTTP/JSON gateway, configuration, and metrics (M11) are part of v1.0 too.
Cloud backends (M12) do not need the server; distribution (M13) holds its gRPC core (13.0). The network SDKs (M14,
ROADMAP 14.2–14.5) follow the protocol, the TypeScript one (14.5) through the HTTP/JSON gateway (11.3.1); the embedded SDKs (ROADMAP 14.6) need only the embedded API (M10),
see [Embedded SDKs](/guide/sdks/).

## Server

gRPC is the primary API; HTTP/JSON mirrors it for tooling. Both follow `persia.proto` (SPEC §12.1–§12.2,
ADR-0079), package `persia.v1`. Schemas, documents, search requests and search responses travel as the SPEC's own JSON
inside `string` fields; only collection names, ids, sequence numbers and blob references are typed. The protocol and
its generated Rust code are in the tree (`persia-proto`, ROADMAP 13.0.1–13.0.3), committed so a build does not need
`protoc` (ADR-0003); the server that serves it is not yet (13.0.4). The service:

```proto
service PersiaService {
  rpc CreateCollection(CreateCollectionRequest) returns (CreateCollectionResponse);
  rpc ListCollections(ListCollectionsRequest) returns (ListCollectionsResponse);
  rpc DropCollection(DropCollectionRequest) returns (DropCollectionResponse);
  rpc Put(stream PutRequest) returns (PutResponse);         // documents' JSON, never blob bytes
  rpc Delete(DeleteRequest) returns (DeleteResponse);
  rpc Get(GetRequest) returns (GetResponse);                // a missing document is an absent field
  rpc Search(SearchRequest) returns (SearchResponse);       // the SPEC's search request and response JSON
  rpc PutBlob(PutBlobRequest) returns (PutBlobResponse);    // whole blob, capped at the max message size
  rpc GetBlob(GetBlobRequest) returns (GetBlobResponse);
  rpc Commit(CommitRequest) returns (CommitResponse);
  rpc Stats(StatsRequest) returns (StatsResponse);
}
```

Every response carries `manifest_seq`, the newest committed manifest the node had published. After a `Commit`, a read
whose `min_seq` is the commit's `manifest_seq` sees everything that commit covers (read-your-writes). Errors map to
canonical gRPC codes (ROADMAP 13.0.8).

TLS is optional and on by configuration, with API keys or bearer tokens, and optional mutual TLS
(SPEC §12.3). Embedded mode stays unauthenticated. Health checks are `/livez` and `/readyz`
(ready means recovery has finished). Shutdown drains, flushes, and drops the writer lock or lease.

Observability is `tracing` spans, OpenTelemetry export, and a Prometheus `/metrics` endpoint:
query latency by relaxation level, cache hit ratio, segment counts, merge backlog, WAL bytes,
replica lag, and blob throughput (SPEC §12.4). Logs are structured JSON, and secrets are not logged
(SPEC §17).

The container image is planned as distroless, non-root, with a read-only root filesystem, built in
CI for amd64 and arm64 with an SBOM (ROADMAP 13.0.14 and 13.0.15, SPEC §11.6).

## Cloud

Opening `s3://…`, `gs://…`, or `az://…` selects the backend (SPEC §10.2). The remote layout under
a prefix is immutable manifests, segments, tombstone sidecars, WAL chunks, blobs, and a `LEASE`
object (SPEC §10.4). Commit is put-if-absent of the next manifest. Each provider's conditional
create is part of the work (MinIO `If-None-Match`, GCS generation match, Azure `If-None-Match`),
and a backend that cannot do it fails clearly (ROADMAP 12.1.4).

Provider quickstarts and a note on request cost are ROADMAP 12.6, written when the backends exist.
Since M2, a skeleton `docker-compose.dev.yml` starts the development emulators (MinIO,
fake-gcs-server, Azurite) with `just dev-up` and stops them with `just dev-down` (ROADMAP 2.5.1).
Their buckets and containers, and the integration tests that run against them, land with M12
(ROADMAP 12.2.4).

## Kubernetes and sharding

A cluster is a set of shards. Each shard is its own database under `<prefix>/shard-<n>/`.
Documents route by `hash(id) mod shard_count` using xxh3. The shard count is fixed when the
collection set is created; splitting shards is a post-v1 design that takes advantage of immutable
segments (SPEC §11.1, §18.5, ROADMAP 13.6).

Roles, all in `persia-server` (SPEC §11.2):

- **Writer** — holds one shard's lease, accepts writes, compacts, uploads segments.
- **Reader** — serves queries from committed manifests, holds no shard lease, scales horizontally.
- **Router** — scatters a query, merges top-k and facets. It may run in the same process.

The lease carries a fencing token. Every manifest embeds that token. A writer whose lease has
lapsed stops writing, and readers reject a manifest whose token went backwards (SPEC §11.3).
Readers poll for the next manifest (default 1 second, with jitter) and swap snapshots
atomically. Lag is `persia_replica_lag_seconds` (SPEC §11.4).

Cross-shard scoring uses each shard's own statistics by default. `global_stats: true` makes the
router collect statistics before scoring (SPEC §11.5).

The Helm chart planned in SPEC §11.6: a StatefulSet for writers (one pod per shard, a volume for
cache and WAL), a Deployment plus HPA for readers, a headless Service for discovery, pod disruption
budgets, readiness and liveness probes, and a ServiceMonitor. Workload-identity examples for AWS,
GCP, and Azure are part of that milestone (ROADMAP 13.5).

## SDKs

These are the **network** clients. Embedded Go and TypeScript, which open a file in-process, are a
different design: [Embedded SDKs](/guide/sdks/) (ADR-0018). Neither family is implemented.

Rust (`sdk/rust`, crate `persia-client`) and Go (`sdk/go`, module `persia-go`) sit on the same
protocol (SPEC §13.2). Each adds connection pooling, retries with backoff on idempotent calls,
deadlines, batching, blob streaming, and shard-aware writes. A third network client, TypeScript
`@persiadb/client`, speaks the HTTP/JSON API (SPEC §12) instead of gRPC and gets a 14.1
conformance-suite adapter (SPEC §13.2; ROADMAP 14.5, v1.0, over the gateway of 11.3.1). A shared,
language-neutral conformance suite runs against the SDKs and the server (ROADMAP 14.1). A
compatibility matrix is part of the SDK milestone (ROADMAP 14.4). All three clients are part of
that milestone (Rust 14.2, Go 14.3, TypeScript 14.5), after the server (ROADMAP 13.0) and sharding (M13);
TypeScript also after the HTTP/JSON gateway (11.3.1).
