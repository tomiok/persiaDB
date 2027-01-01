---
title: "Server, cloud, and Kubernetes"
description: "The Persia DB gRPC server in development and its planned HTTP gateway, S3, GCS, and Azure Blob storage, Kubernetes sharding, and the Rust, Go, and TypeScript network SDKs."
head:
  - tag: title
    content: "gRPC server in development, object storage, Kubernetes | PersiaDB"
  - tag: meta
    attrs:
      property: og:title
      content: "gRPC server in development, object storage, Kubernetes | PersiaDB"
  - tag: meta
    attrs:
      name: twitter:title
      content: "gRPC server in development, object storage, Kubernetes | PersiaDB"
---

**In development.** The repository's `persia-server` is a gRPC server over the embedded engine (ROADMAP 13.0, in M13) that serves the eleven calls of the protocol: `CreateCollection`, `ListCollections`, `DropCollection`, `Put`, `Delete`, `Get`, `Search`, `PutBlob`, `GetBlob`, `Commit`, and `Stats`. A blob travels whole in one message, at most 16 MiB of data; it has TLS, API keys and client certificates (13.0.11); there is no blob streaming yet, and no client SDK exists. Nothing else on this page is running; the HTTP/JSON gateway, blob streaming, configuration, and metrics (M11) are part of v1.0 too.
Cloud backends (M12) do not need the server; distribution (M13) holds its gRPC core (13.0). The network SDKs (M14,
ROADMAP 14.2–14.5) follow the protocol, the TypeScript one (14.5) through the HTTP/JSON gateway (11.3.1); the embedded SDKs (ROADMAP 14.6) need only the embedded API (M10),
see [Embedded SDKs](/guide/sdks/).

## Server

gRPC is the primary API; HTTP/JSON mirrors it for tooling. Both follow `persia.proto` (SPEC §12.1–§12.2,
ADR-0079), package `persia.v1`. Schemas, documents, search requests and search responses travel as the SPEC's own JSON
inside `string` fields; only collection names, ids, sequence numbers and blob references are typed. The protocol and
its generated Rust code are in the tree (`persia-proto`, ROADMAP 13.0.1–13.0.3), committed so a build does not need
`protoc` (ADR-0003); the server serves all of it (13.0.4, 13.0.18, 13.0.5, 13.0.6, 13.0.7), as listed below. The
service:

```proto
service PersiaService {
  rpc CreateCollection(CreateCollectionRequest) returns (CreateCollectionResponse);
  rpc ListCollections(ListCollectionsRequest) returns (ListCollectionsResponse);
  rpc DropCollection(DropCollectionRequest) returns (DropCollectionResponse);
  rpc Put(stream PutRequest) returns (PutResponse);         // documents' JSON, never blob bytes
  rpc Delete(DeleteRequest) returns (DeleteResponse);
  rpc Get(GetRequest) returns (GetResponse);                // a missing document is an absent field
  rpc Search(SearchRequest) returns (SearchResponse);       // the SPEC's search request and response JSON
  rpc PutBlob(PutBlobRequest) returns (PutBlobResponse);    // whole blob, at most 16 MiB of data
  rpc GetBlob(GetBlobRequest) returns (GetBlobResponse);
  rpc Commit(CommitRequest) returns (CommitResponse);
  rpc Stats(StatsRequest) returns (StatsResponse);
}
```

The server in the repository serves all eleven calls: `Commit` and `Stats` (ROADMAP 13.0.4), the collection admin
calls `CreateCollection`, `ListCollections` and `DropCollection` (13.0.18), the document calls `Put`, `Delete` and
`Get` (13.0.5), `Search` (13.0.6), and the blob calls `PutBlob` and `GetBlob` (13.0.7), with gRPC error codes and
request ids (13.0.8). `Put` is a client stream: each message is one batch of at most 10 000 documents for one
collection. Two flags bound a message (13.0.12; SPEC §12.2 "Message sizes"): `--max-request-bytes`, the longest
request message the server reads (17 MiB by default), and `--max-response-bytes`, the longest `Get`, `Search` or
`GetBlob` response it sends (128 MiB by default). A message, a batch or a response over its limit is refused with
`RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`. `Search` takes a search request's JSON and answers the response's JSON, the
same text the embedded `search_json_text` writes, relaxation information included; a search request is at most 1 MiB,
and `limit` and `projection` are what keep a page small and its response under the limit.
The server reaches the database through `persia`'s `AsyncDb` (ADR-0064).

`PutBlob` and `GetBlob` are unary: one message carries a whole blob, at most 16 MiB (16 777 216 bytes) of data, with
no ranges and no resumed uploads. A server whose `--max-response-bytes` is set under that carries 16 bytes less than
that limit. `PutBlob` data over that cap is refused with `RESOURCE_EXHAUSTED` and
`PERSIA_LIMIT`, and so is a `GetBlob` of a reference whose `size` is over it; a larger blob is stored and read
through the embedded API. `PutBlob` returns the blob's `BlobRef` once the blob is durable, with no `Commit`. Its
optional `expected_blob_id` (64 lowercase hex digits) makes the server refuse bytes that do not have that id, and the
response echoes the id the server checked. The same bytes put twice are one blob, though the second put still writes
the blob's bytes to the pack file again. The server never collects blobs: one that no document names stays until
`persia gc` runs, on a database no server holds, so put the document that names a blob before anyone runs it. A
client reads a blob over 4 MiB only with its own receive limit raised (tonic's default is 4 MiB). Streamed blob calls
with ranges are ROADMAP 11.2.5.

It takes flags only (SPEC §14): `--db <PATH>` (required; a missing database is created), `--must-exist`,
`--listen <IP:PORT>` (default `127.0.0.1:7878`), `--log-level`, `--max-request-bytes <BYTES>` (default `17825792`,
17 MiB), `--max-response-bytes <BYTES>` (default `134217728`, 128 MiB), and `--version`. The two sizes are plain
counts of bytes with no unit suffix, from 1 024 to 1 073 741 824 (1 GiB) for requests and from 1 024 to
4 294 967 295 for responses; any other value is a usage error. Three more flags bound the load (13.0.12; SPEC §12.2
"Load limits"), each a plain count: `--max-connections <COUNT>` (default `512`; at the limit a new connection serves
the health checks only, its calls are refused `UNAVAILABLE` with `PERSIA_TRANSIENT`, and it is closed after a
second; 8 such connections are kept beside the limit, 13.0.44; with authentication it first takes the place of a
connection that has authenticated nothing, below), `--max-concurrent-requests <COUNT>` (default `128`; a call over it is refused at once,
`UNAVAILABLE` with `PERSIA_TRANSIENT`, worth retrying with backoff) and `--request-timeout <SECONDS>` (default
`300`; the longest a call waits for its turn among the writes, for the next message of its `Put` stream or for the
request of a unary call, then `DEADLINE_EXCEEDED`; a write or a read that has started is never cut by it; also the
longest a client may take to read a response, which counts among the concurrent requests until it is sent: past it the
connection is ended, 13.0.47). Two health checks are answered on the same port
as plain HTTP (13.0.9; SPEC §12.2 "Health"): `GET /livez` is 200 while the process serves and 503 once the database or its blob pack is
poisoned (13.0.43, 13.0.46: the server needs a restart; where a full or broken disk is the cause, the
restarted server is poisoned again), and `GET /readyz` is 200 while the server serves calls and 503 while the
database opens, once the stop began, and once the database is poisoned. It stops on
SIGINT or SIGTERM (Ctrl-C on Windows): it waits for its connections for at most `--shutdown-timeout <SECONDS>`
(default `5`), answers the calls still open then with `UNAVAILABLE` and `PERSIA_CLOSED`, closes the database, and
exits with status 0 (SPEC §14). A second signal ends that wait at once.
A database file that is moved, removed or replaced under the server is not written: writes are refused with `ABORTED` and
`PERSIA_CONFLICT` until it is back, reads go on, both checks stay 200, and a stop meanwhile exits with status 1 (13.0.26;
SPEC §4.5.3).

TLS and authentication are off until their flags are given (13.0.11; SPEC §12.3), and each file is read once, at
the start: a change needs a restart. `--tls-cert <PATH>` and `--tls-key <PATH>` (PEM, both or neither) make the port
serve TLS only, versions 1.2 and 1.3; the health checks are answered over TLS on the same port.
`--api-keys-file <PATH>` names a file of the keys' SHA-256 digests, one `sha256:<64 lowercase hex digits>` a line,
so the file is not a list of credentials:

```bash
KEY=$(openssl rand -hex 32)                                  # the key: 32 to 512 visible ASCII characters
printf 'sha256:%s\n' "$(printf %s "$KEY" | sha256sum | cut -d' ' -f1)" >> api-keys
persia-server --db app.persia --api-keys-file api-keys       # a call then sends "authorization: Bearer $KEY"
```

With the file every call needs a key, `Stats` included, and every key may call everything; a call without one of
them is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED` before any of it is read. `--tls-client-ca <PATH>`
(with the two TLS flags) asks for client certificates of those CAs (mTLS): a call on a connection that presented
none is refused the same way, and with a key file too a call needs both. `/livez` and `/readyz` need neither. The
server does not start on an address that is not loopback with neither keys nor a client CA, unless
`--allow-unauthenticated` says so by name; TLS alone authenticates no client. A key sent without TLS travels in
cleartext, and the server warns of that start beyond loopback. At `--max-connections`
a new connection takes the place of one that has authenticated nothing (13.0.53). After 16 refusals for credentials
in a row on one connection, each further one is sent after 1 second (13.0.52).

A published container image (13.0.15), the HTTP/JSON gateway (11.3.1), and reader nodes (13.2) are not there yet.
The paragraph below on observability is the design; the `Dockerfile` it is followed by exists.

The `persia-server` binary in the released v0.1.0-alpha archives is the earlier placeholder: it answers only
`--version`, and otherwise prints a line that starts "persia-server: not implemented" and exits with status 1.
`persia-server` and `persia-proto` stay off crates.io until authentication and limits land (13.0.11, 13.0.12).

Every response carries `manifest_seq`, the newest committed manifest the node had published. After a `Commit`, a read
whose `min_seq` is the commit's `manifest_seq` sees everything that commit covers (read-your-writes). A failed call
returns a gRPC status whose code follows the embedded error code; the metadata key `persia-error-code` holds that
code's name (`PERSIA_NOT_FOUND`, ...), and every response the service
produces carries the call's `x-request-id` (ROADMAP 13.0.8).
A failed `Put` the service answered also carries `persia-put-count`: the number of documents of the messages put
before the failing one (ROADMAP 13.0.5).

TLS is optional and on by configuration, with API keys sent as bearer tokens, and optional mutual TLS
(SPEC §12.3; the flags are above). Embedded mode stays unauthenticated. Health checks are `/livez` and `/readyz`
(ready means recovery has finished). Shutdown drains, flushes, and drops the writer lock or lease.

Observability is `tracing` spans, OpenTelemetry export, and a Prometheus `/metrics` endpoint:
query latency by relaxation level, cache hit ratio, segment counts, merge backlog, WAL bytes,
replica lag, and blob throughput (SPEC §12.4). Logs are structured JSON, and secrets are not logged
(SPEC §17).

The repository's `Dockerfile` builds the container image (ROADMAP 13.0.14, SPEC §14 "The image"): distroless, the
user `65532`, the database on the volume `/data`, so the root filesystem can be read-only. A new named volume of
Docker takes that user as its owner; a bind mount or a Kubernetes volume at `/data` must be writable by uid 65532
itself (`fsGroup: 65532`). `just image` builds
and tests it, and `docker-compose.yml` is a one-node example with a volume and a mounted key file (ROADMAP
11.5.2). No image is published yet: building it in CI for amd64 and arm64 with an SBOM is ROADMAP 13.0.15 (SPEC
§11.6).

## Cloud

Opening `s3://…`, `gs://…`, or `az://…` selects the backend (SPEC §10.2). The remote layout under
a prefix is immutable manifests, segments, tombstone sidecars, WAL chunks, blobs, and a `LEASE`
object (SPEC §10.4). Commit is put-if-absent of the next manifest. Each provider's conditional
create is part of the work (MinIO `If-None-Match`, GCS generation match, Azure `If-None-Match`),
and a backend that cannot do it fails clearly (ROADMAP 12.1.4).

Provider quickstarts and a note on request cost are ROADMAP 12.6, written when the backends exist.
`docker-compose.dev.yml` starts the development emulators (MinIO, fake-gcs-server, Azurite) with
`just dev-up` and stops them with `just dev-down` (ROADMAP 2.5.1). `just integration` runs the cloud
backends against them, as CI does on every pull request (ROADMAP 12.2.4). No test reaches a real
provider: what only one can show, such as Google Cloud Storage honoring its conditional create, is
listed in SPEC §10.1.2.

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
