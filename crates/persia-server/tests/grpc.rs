//! The service over a tonic channel, served in this process by `persia_server::serve` on a loopback listener
//! (ROADMAP 13.0.4: `Commit`, `Stats`, a method the service does not have, and the stop; ROADMAP 13.0.8, in
//! `errors`: what a failure looks like to a client, and the request ids; ROADMAP 13.0.18, in `admin`: the collection
//! calls; ROADMAP 13.0.5, in `put`, `documents`, `sizes` and `differential`: the document calls and the message
//! size; ROADMAP 13.0.6, in `search`: `Search`; ROADMAP 13.0.7, in `blobs`: `PutBlob` and `GetBlob`; ROADMAP 13.0.12,
//! in `limits`: the message limits at lowered settings).
//!
//! A stop waits for the calls in flight and for every connection to end, up to its bound (SPEC §14). `Served`
//! passes a bound that never passes, so a stop that needed it fails its test; the tests of the bound pass their
//! own. No wait here depends on the wall clock but one client deadline, and each has a bound.

#![allow(missing_docs, clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

mod support;

#[path = "grpc/blobs.rs"]
mod blobs;
#[path = "grpc/differential.rs"]
mod differential;
#[path = "grpc/documents.rs"]
mod documents;
#[path = "grpc/limits.rs"]
mod limits;
#[path = "grpc/load.rs"]
mod load;
#[path = "grpc/put.rs"]
mod put;
#[path = "grpc/search.rs"]
mod search;
#[path = "grpc/security.rs"]
mod security;
#[path = "grpc/sizes.rs"]
mod sizes;
#[path = "grpc/stop.rs"]
mod stop;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use persia::{AsyncCollection, AsyncDb, Db, Document, ErrorCode, OpenOptions, PutBlobOptions};
use persia_proto::v1 as proto;
use persia_server::{DEFAULT_MAX_REQUEST_BYTES, DEFAULT_MAX_RESPONSE_BYTES, ServeOptions};
use tonic::Code;

use support::{Client, LIMIT, Runtime, parked};

/// Far enough away that the database never commits by its own clock in a test: only a call or the close does.
const NEVER: Duration = Duration::from_hours(24);

/// The write gate of every server here (SPEC §12.2 "Load"): three permits, what the binary gives a database of
/// four threads, whatever the threads of the test's database. No test here has more writes in flight at once, so
/// the gate holds none of them back: the gate's own tests are unit tests of `src/service.rs`.
const WRITE_PERMITS: usize = 3;

/// A server on a free loopback port, over the database at `path`.
struct Served {
    runtime: Runtime,
    addr: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<anyhow::Result<()>>,
    dir: tempfile::TempDir,
    path: PathBuf,
    /// A handle taken before the database went to the server: the tests put and read documents through it beside
    /// the calls. A `Put` stream has no acknowledgment inside it, so a test waits for a message by reading here.
    notes: AsyncCollection,
}

/// The limits on load a test server runs under (SPEC §12.2 "Load limits").
#[derive(Debug, Clone)]
struct Load {
    max_connections: usize,
    max_concurrent_requests: usize,
    request_timeout: Duration,
    /// How long a peer may send nothing after its accept: never, unless a test of that bound sets it.
    silent_peer_bound: Duration,
    /// TLS and authentication (SPEC §12.3): none, unless a test of them sets it.
    security: persia_server::Security,
}

impl Load {
    /// The defaults of the two counts, and a timeout that never passes: no test waits 300 seconds.
    const DEFAULT: Self = Self {
        max_connections: persia_server::DEFAULT_MAX_CONNECTIONS,
        max_concurrent_requests: persia_server::DEFAULT_MAX_CONCURRENT_REQUESTS,
        request_timeout: Duration::MAX,
        silent_peer_bound: Duration::MAX,
        security: persia_server::Security::NONE,
    };
}

impl Served {
    /// A server whose stop waits for its connections without a bound: a stop that needed one fails its test.
    fn start(options: OpenOptions) -> Self {
        Self::start_bounded(options, Duration::MAX)
    }

    /// A server whose stop waits for its connections for at most `stop_bound`.
    fn start_bounded(options: OpenOptions, stop_bound: Duration) -> Self {
        Self::start_with(options, r#"{"name": "notes", "fields": {}}"#, stop_bound)
    }

    /// [`Served::start`], with a `notes` collection of the schema `schema_json`, which names it `notes`: for the
    /// tests whose documents have fields.
    fn start_schema(options: OpenOptions, schema_json: &str) -> Self {
        Self::start_with(options, schema_json, Duration::MAX)
    }

    /// A server over a new database whose one collection, `notes`, has the schema `schema_json`.
    fn start_with(options: OpenOptions, schema_json: &str, stop_bound: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let runtime = Runtime::new();
        // No background commit: the tests say when the seq moves, whatever the machine's load.
        let options = options.idle_flush(NEVER).commit_interval(NEVER);
        let db = runtime
            .block_on(AsyncDb::open_with(options, &path))
            .unwrap();
        let notes = runtime
            .block_on(db.create_collection_json(schema_json))
            .unwrap();
        assert_eq!(notes.name(), "notes");
        Self::serve(runtime, db, notes, dir, path, stop_bound)
    }

    /// A server over a new database with an empty `notes`, which reads a request message of at most
    /// `max_request_bytes` and sends a `Get`, `Search` or `GetBlob` response of at most `max_response_bytes` (SPEC
    /// §12.2 "Message sizes"): what the binary's two size flags set. Every other server here has the defaults.
    fn start_limited(max_request_bytes: u32, max_response_bytes: u32) -> Self {
        Self::start_limited_schema(
            r#"{"name": "notes", "fields": {}}"#,
            max_request_bytes,
            max_response_bytes,
        )
    }

    /// [`Served::start_limited`], with a `notes` of the schema `schema_json`.
    fn start_limited_schema(
        schema_json: &str,
        max_request_bytes: u32,
        max_response_bytes: u32,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let runtime = Runtime::new();
        let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
        let db = runtime
            .block_on(AsyncDb::open_with(options, &path))
            .unwrap();
        let notes = runtime
            .block_on(db.create_collection_json(schema_json))
            .unwrap();
        let limits = (max_request_bytes, max_response_bytes);
        Self::serve_limited(runtime, db, notes, dir, path, Duration::MAX, limits)
    }

    fn serve(
        runtime: Runtime,
        db: AsyncDb,
        notes: AsyncCollection,
        dir: tempfile::TempDir,
        path: PathBuf,
        stop_bound: Duration,
    ) -> Self {
        let limits = (DEFAULT_MAX_REQUEST_BYTES, DEFAULT_MAX_RESPONSE_BYTES);
        Self::serve_limited(runtime, db, notes, dir, path, stop_bound, limits)
    }

    /// A server over a new database with an empty `notes`, under these limits on load (SPEC §12.2 "Load limits"):
    /// what the binary's three load flags set. Every other server here has the defaults, and no request timeout.
    fn start_loaded(load: Load) -> Self {
        Self::start_loaded_bounded(load, Duration::MAX)
    }

    /// [`Served::start_loaded`], with a stop that waits for its connections for at most `stop_bound`.
    fn start_loaded_bounded(load: Load, stop_bound: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let runtime = Runtime::new();
        let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
        let db = runtime
            .block_on(AsyncDb::open_with(options, &path))
            .unwrap();
        let notes = runtime
            .block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#))
            .unwrap();
        let limits = (DEFAULT_MAX_REQUEST_BYTES, DEFAULT_MAX_RESPONSE_BYTES);
        Self::serve_loaded(runtime, db, notes, dir, path, stop_bound, limits, load)
    }

    /// [`Served::serve`], with the request limit and the response limit, in that order.
    fn serve_limited(
        runtime: Runtime,
        db: AsyncDb,
        notes: AsyncCollection,
        dir: tempfile::TempDir,
        path: PathBuf,
        stop_bound: Duration,
        limits: (u32, u32),
    ) -> Self {
        Self::serve_loaded(
            runtime,
            db,
            notes,
            dir,
            path,
            stop_bound,
            limits,
            Load::DEFAULT,
        )
    }

    /// [`Served::serve_limited`], with the limits on load.
    #[allow(clippy::too_many_arguments)] // The harness's one constructor: every other one names fewer.
    fn serve_loaded(
        runtime: Runtime,
        db: AsyncDb,
        notes: AsyncCollection,
        dir: tempfile::TempDir,
        path: PathBuf,
        stop_bound: Duration,
        (max_request_bytes, max_response_bytes): (u32, u32),
        load: Load,
    ) -> Self {
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let stopped = async move {
            stopped.await.ok();
        };
        let options = ServeOptions {
            stop_bound,
            write_permits: WRITE_PERMITS,
            max_request_bytes,
            max_response_bytes,
            max_connections: load.max_connections,
            silent_peer_bound: load.silent_peer_bound,
            max_concurrent_requests: load.max_concurrent_requests,
            request_timeout: load.request_timeout,
            flush_wait: persia_server::FLUSH_WAIT,
            security: load.security,
        };
        let serving = runtime.spawn(persia_server::serve(db, listener, stopped, options));
        Self {
            runtime,
            addr,
            stop,
            serving,
            dir,
            path,
            notes,
        }
    }

    /// A server over a read-only open of a database that has the `notes` collection, and in it the document
    /// `stored`, put and committed before the open.
    fn start_read_only() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let db = Db::open(&path).unwrap();
        let notes = db
            .create_collection_json(r#"{"name": "notes", "fields": {}}"#)
            .unwrap();
        notes.put(&Document::new("stored")).unwrap();
        db.close().unwrap();
        let runtime = Runtime::new();
        let db = runtime
            .block_on(AsyncDb::open_with(
                OpenOptions::new().read_only(true),
                &path,
            ))
            .unwrap();
        let notes = db.collection("notes").unwrap();
        Self::serve(runtime, db, notes, dir, path, Duration::MAX)
    }

    fn client(&self) -> Client {
        self.runtime.client(self.addr)
    }

    fn stats(&self, client: &mut Client) -> proto::StatsResponse {
        self.runtime
            .block_on(client.stats(proto::StatsRequest {}))
            .unwrap()
            .into_inner()
    }

    fn commit(&self, client: &mut Client) -> u64 {
        self.runtime
            .block_on(client.commit(proto::CommitRequest {}))
            .unwrap()
            .into_inner()
            .manifest_seq
    }

    fn put(&self, id: &str) {
        self.runtime
            .block_on(self.notes.put(Document::new(id)))
            .unwrap();
    }

    /// Stops the server and waits for `serve` to return: the database is closed then.
    fn stop(self) -> (PathBuf, AsyncCollection, tempfile::TempDir) {
        self.stop.send(()).unwrap();
        self.runtime.within(LIMIT, self.serving).unwrap().unwrap();
        (self.path, self.notes, self.dir)
    }
}

/// What a read-only open of the file finds: the newest commit on disk.
fn on_disk(path: &Path) -> Db {
    OpenOptions::new().read_only(true).open(path).unwrap()
}

#[test]
fn commit_returns_a_seq_that_includes_its_commit() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;
    assert_eq!(before, on_disk(&served.path).committed_seq().unwrap());

    served.put("a");
    assert_eq!(
        served.stats(&mut client).manifest_seq,
        before,
        "a write that is not committed does not move the seq"
    );
    assert_eq!(
        on_disk(&served.path).committed_seq().unwrap(),
        before,
        "nor the newest commit on disk"
    );

    let committed = served.commit(&mut client);
    assert!(committed > before, "{before} -> {committed}");
    let reader = on_disk(&served.path);
    assert_eq!(
        reader.committed_seq().unwrap(),
        committed,
        "the response's seq is the commit a reader finds"
    );
    assert!(
        reader
            .collection("notes")
            .unwrap()
            .get("a")
            .unwrap()
            .is_some()
    );
    assert_eq!(served.stats(&mut client).manifest_seq, committed);
    assert_eq!(
        served.commit(&mut client),
        committed,
        "a commit with nothing to flush"
    );

    drop(client);
    served.stop();
}

#[test]
fn stats_carry_the_block_cache_counters() {
    let served = Served::start(OpenOptions::new().block_cache_bytes(1 << 20));
    let mut client = served.client();
    let empty = served.stats(&mut client).block_cache.unwrap();
    assert_eq!(empty.capacity, 1 << 20);
    assert_eq!(
        (empty.hits, empty.misses, empty.entries, empty.bytes),
        (0, 0, 0, 0)
    );

    served.put("a");
    served.commit(&mut client);
    let get = |id: &'static str| {
        served
            .runtime
            .block_on(served.notes.get(id))
            .unwrap()
            .unwrap()
    };
    get("a");
    let read = served.stats(&mut client).block_cache.unwrap();
    assert!(read.misses > 0, "the get decoded what it read: {read:?}");
    assert!(read.entries > 0 && read.bytes > read.entries, "{read:?}");
    assert!(read.bytes <= read.capacity, "{read:?}");
    get("a");
    let again = served.stats(&mut client).block_cache.unwrap();
    assert!(
        again.hits > read.hits,
        "the second get was served from the cache: {read:?} -> {again:?}"
    );
    assert_eq!(
        (again.misses, again.entries, again.bytes, again.capacity),
        (read.misses, read.entries, read.bytes, read.capacity)
    );

    drop(client);
    served.stop();
}

/// The path of a method `persia.proto` does not have: what a client built from a later protocol would call.
const NO_SUCH_CALL: &str = "/persia.v1.PersiaService/NoSuchCall";

/// A call to [`NO_SUCH_CALL`] with an empty message, and with the request id `id` if there is one: the status the
/// server answers.
fn no_such_call(
    served: &Served,
    channel: &mut tonic::transport::Channel,
    id: Option<&str>,
) -> tonic::Status {
    let headers: Vec<(&str, &str)> = id.map(|id| ("x-request-id", id)).into_iter().collect();
    let body = support::message("");
    served
        .runtime
        .block_on(support::raw_with(channel, NO_SUCH_CALL, &headers, body))
}

/// Every call of `persia.proto` is served (ROADMAP 13.0.7 wired the last two), so the service itself never answers
/// `UNIMPLEMENTED`. What still does is tonic's generated code, for a method the service does not have (SPEC §12.2
/// "Errors"): `UNIMPLEMENTED` with no `persia-error-code`, since no embedded code means "no such call". The eleven
/// calls of the protocol, sent empty, each get an answer of the service's instead: `OK`, or a status with an
/// embedded code.
#[test]
fn only_a_method_the_service_does_not_have_answers_unimplemented() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let rt = &served.runtime;
    let mut channel = rt.channel(served.addr);

    let unknown = no_such_call(&served, &mut channel, None);
    assert_eq!(unknown.code(), Code::Unimplemented, "{unknown}");
    assert_eq!(
        errors::text(unknown.metadata(), errors::ERROR_CODE),
        None,
        "{unknown:?}"
    );
    // The same connection goes on: the refusal was of one call.
    let other = rt.block_on(support::raw(
        &mut channel,
        "/persia.v1.OtherService/Commit",
        support::message(""),
    ));
    assert_eq!(other.code(), Code::Unimplemented, "{other}");

    // The eleven calls, each with the message that has nothing set. None is `UNIMPLEMENTED`, and a refusal names
    // an embedded code: the request's fault, as the service or the embedded API found it.
    let empty_stream = support::sent(Vec::<proto::PutRequest>::new());
    let answers: [(&str, Result<(), tonic::Status>); 11] = [
        (
            "CreateCollection",
            rt.block_on(client.create_collection(proto::CreateCollectionRequest::default()))
                .map(drop),
        ),
        (
            "ListCollections",
            rt.block_on(client.list_collections(proto::ListCollectionsRequest::default()))
                .map(drop),
        ),
        (
            "DropCollection",
            rt.block_on(client.drop_collection(proto::DropCollectionRequest::default()))
                .map(drop),
        ),
        ("Put", rt.block_on(client.put(empty_stream)).map(drop)),
        (
            "Delete",
            rt.block_on(client.delete(proto::DeleteRequest::default()))
                .map(drop),
        ),
        (
            "Get",
            rt.block_on(client.get(proto::GetRequest::default()))
                .map(drop),
        ),
        (
            "Search",
            rt.block_on(client.search(proto::SearchRequest::default()))
                .map(drop),
        ),
        (
            "PutBlob",
            rt.block_on(client.put_blob(proto::PutBlobRequest::default()))
                .map(drop),
        ),
        (
            "GetBlob",
            rt.block_on(client.get_blob(proto::GetBlobRequest::default()))
                .map(drop),
        ),
        (
            "Commit",
            rt.block_on(client.commit(proto::CommitRequest {}))
                .map(drop),
        ),
        (
            "Stats",
            rt.block_on(client.stats(proto::StatsRequest {})).map(drop),
        ),
    ];
    for (call, answer) in answers {
        let code = match &answer {
            Ok(()) => None,
            Err(status) => {
                assert_ne!(status.code(), Code::Unimplemented, "{call}: {status}");
                let code = errors::text(status.metadata(), errors::ERROR_CODE);
                assert!(code.is_some(), "{call}: no embedded code: {status:?}");
                code
            }
        };
        // What each answers to nothing: a schema that is no JSON, a name no collection has, an absent reference;
        // an empty `Put` stream, an empty blob and the calls that take nothing succeed.
        let expected = match call {
            "CreateCollection" | "GetBlob" => Some("PERSIA_INVALID_ARGUMENT"),
            "DropCollection" | "Delete" | "Get" | "Search" => Some("PERSIA_NOT_FOUND"),
            _ => None,
        };
        assert_eq!(code, expected, "{call}: {answer:?}");
    }

    drop((client, channel));
    served.stop();
}

/// The stop order of SPEC §14 on an idle server: the database makes its final commit and releases its lock, and
/// only then does `serve` return. The client stays connected through the stop: a connection with no call in
/// flight, whose peer answers the shutdown, does not hold it (the evidence is that `stop` returns).
#[test]
fn the_stop_closes_the_database_before_serve_returns() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;
    served.put("unflushed");
    assert_eq!(
        Db::open(&served.path).unwrap_err().code(),
        ErrorCode::Conflict,
        "the server holds the writer's lock"
    );
    let (path, notes, _dir) = served.stop();
    drop(client);

    // The handle outlives its database, which no longer serves it. (A database that was only dropped answers the
    // same: that the close is awaited is `the_node_is_closed_when_the_serving_ends`, a unit test.)
    let runtime = Runtime::new();
    assert_eq!(
        runtime.block_on(notes.get("unflushed")).unwrap_err().code(),
        ErrorCode::Closed
    );
    // The close committed the write: a read-only open, which commits nothing itself, finds a later commit than
    // the last one seen. And the lock is released.
    assert!(
        on_disk(&path).committed_seq().unwrap() > before,
        "the final commit of the close"
    );
    let db = Db::open(&path).unwrap();
    assert!(
        db.collection("notes")
            .unwrap()
            .get("unflushed")
            .unwrap()
            .is_some()
    );
    db.close().unwrap();
}

/// A reader that tells when its first read starts and then waits to be released: it holds the job that reads it.
struct Held {
    started: Option<mpsc::Sender<()>>,
    released: mpsc::Receiver<()>,
}

impl std::io::Read for Held {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        if let Some(started) = self.started.take() {
            started.send(()).ok();
            self.released.recv().ok();
        }
        Ok(0)
    }
}

/// The stop order of SPEC §14 with a call in flight: the server stops accepting, the call ends with its answer,
/// and only then is the database closed. A database closed first would answer the call `Closed`.
#[test]
fn a_call_in_flight_ends_before_the_database_closes() {
    // One thread runs the database's jobs, so a job that is held holds every job queued behind it.
    let served = Served::start(OpenOptions::new().async_threads(1));
    let rt = &served.runtime;
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    let (started, reading) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let reader = Held {
        started: Some(started),
        released,
    };
    let held = served
        .notes
        .put_with_blob(Document::new("held"), reader, PutBlobOptions::new());
    reading.recv_timeout(LIMIT).unwrap();

    // A Commit, whose job waits behind the held one: a call in flight.
    let mut committing = client.clone();
    let commit = rt.spawn(async move { committing.commit(proto::CommitRequest {}).await });
    // `Stats` queues no job. Its answers show that the server has read what this connection sent before them,
    // the Commit, and started it.
    for _ in 0..3 {
        assert_eq!(served.stats(&mut client).manifest_seq, before);
    }
    assert!(!commit.is_finished(), "the commit waits for the held job");

    // The stop: the server stops accepting, and waits for the call.
    served.stop.send(()).unwrap();
    let refused = (0..1000).any(|_| rt.connect(served.addr).is_err());
    assert!(refused, "the server still accepts connections");
    for _ in 0..3 {
        rt.block_on(tokio::task::yield_now());
    }
    assert!(!commit.is_finished(), "the call is still in flight");
    assert!(!served.serving.is_finished(), "the stop waits for it");

    release.send(()).unwrap();
    let committed = rt
        .within(LIMIT, commit)
        .unwrap()
        .unwrap()
        .into_inner()
        .manifest_seq;
    assert!(committed > before, "{before} -> {committed}");
    drop(client);
    rt.within(LIMIT, served.serving).unwrap().unwrap();
    rt.within(LIMIT, held).unwrap();

    let found = on_disk(&served.path);
    assert_eq!(
        found.committed_seq().unwrap(),
        committed,
        "the call's commit is the last: the close had nothing left to commit"
    );
    assert!(
        found
            .collection("notes")
            .unwrap()
            .get("held")
            .unwrap()
            .is_some()
    );
}

/// What a failure looks like to a client, and the request ids (SPEC §12.2 "Errors" and "Request ids"; ROADMAP
/// 13.0.8). The table itself, row by row, is `status.rs`'s unit tests: only some codes can be caused over the
/// channel.
mod errors {
    use tonic::metadata::MetadataMap;

    use super::*;

    const REQUEST_ID: &str = "x-request-id";
    pub(super) const ERROR_CODE: &str = "persia-error-code";

    pub(super) fn text<'a>(metadata: &'a MetadataMap, key: &str) -> Option<&'a str> {
        metadata.get(key).map(|value| value.to_str().unwrap())
    }

    /// The response's id, which is exactly one value.
    pub(super) fn request_id(metadata: &MetadataMap) -> String {
        let mut ids = metadata.get_all(REQUEST_ID).iter();
        let id = ids.next().unwrap().to_str().unwrap().to_owned();
        assert!(ids.next().is_none(), "{metadata:?}");
        id
    }

    pub(super) fn is_generated(id: &str) -> bool {
        id.len() == 32
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }

    pub(super) fn with_id<T>(message: T, id: &str) -> tonic::Request<T> {
        let mut request = tonic::Request::new(message);
        request
            .metadata_mut()
            .insert(REQUEST_ID, id.parse().unwrap());
        request
    }

    /// A read-only database refuses `Commit`: the one embedded failure `Commit` and `Stats` can be made to return.
    #[test]
    fn a_failed_embedded_call_carries_its_code_and_its_message() {
        let served = Served::start_read_only();
        let mut client = served.client();
        // What the embedded API says to the same call.
        let embedded = {
            let db = served
                .runtime
                .block_on(AsyncDb::open_with(
                    OpenOptions::new().read_only(true),
                    &served.path,
                ))
                .unwrap();
            let err = served.runtime.block_on(db.commit()).unwrap_err();
            served.runtime.block_on(db.close()).unwrap();
            err
        };
        assert_eq!(embedded.code(), ErrorCode::ReadOnly);

        let status = served
            .runtime
            .block_on(client.commit(proto::CommitRequest {}))
            .unwrap_err();
        assert_eq!(status.code(), Code::FailedPrecondition, "{status}");
        assert_eq!(
            text(status.metadata(), ERROR_CODE),
            Some("PERSIA_READ_ONLY")
        );
        assert_eq!(
            status.message(),
            embedded.message(),
            "a request-caused code carries the embedded message"
        );
        assert!(is_generated(&request_id(status.metadata())), "{status:?}");

        // A read still works on the same server, and an answer has no error code.
        let answer = served
            .runtime
            .block_on(client.stats(proto::StatsRequest {}))
            .unwrap();
        assert_eq!(text(answer.metadata(), ERROR_CODE), None);

        drop(client);
        served.stop();
    }

    #[test]
    fn every_response_carries_a_request_id_and_no_two_calls_share_one() {
        let served = Served::start_read_only();
        let mut client = served.client();
        let rt = &served.runtime;

        let ok = rt.block_on(client.stats(proto::StatsRequest {})).unwrap();
        let failed = rt
            .block_on(client.commit(proto::CommitRequest {}))
            .unwrap_err();
        // A method the service does not have: the generated code's own answer carries an id too.
        let mut channel = rt.channel(served.addr);
        let unknown = no_such_call(&served, &mut channel, None);
        assert_eq!(unknown.code(), Code::Unimplemented);
        assert_eq!(
            text(unknown.metadata(), ERROR_CODE),
            None,
            "no embedded code means \"no such call\""
        );
        // A call the service refuses for the request's own fault (ROADMAP 13.0.7: a `GetBlob` with no reference).
        let invalid = rt
            .block_on(client.get_blob(proto::GetBlobRequest::default()))
            .unwrap_err();
        assert_eq!(invalid.code(), Code::InvalidArgument);

        let mut ids = vec![
            request_id(ok.metadata()),
            request_id(failed.metadata()),
            request_id(unknown.metadata()),
            request_id(invalid.metadata()),
        ];
        for _ in 0..20 {
            let again = rt.block_on(client.stats(proto::StatsRequest {})).unwrap();
            ids.push(request_id(again.metadata()));
        }
        assert!(ids.iter().all(|id| is_generated(id)), "{ids:?}");
        let calls = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), calls, "an id is one call's");

        drop((client, channel));
        served.stop();
    }

    #[test]
    fn a_clients_request_id_is_echoed_and_an_invalid_one_is_replaced() {
        let served = Served::start_read_only();
        let mut client = served.client();
        let rt = &served.runtime;
        let mut channel = rt.channel(served.addr);
        let longest = "L".repeat(128);
        for sent in [
            "req-1",
            "550e8400-e29b-41d4-a716-446655440000",
            "tenant_7:job.42",
            longest.as_str(),
        ] {
            let ok = rt
                .block_on(client.stats(with_id(proto::StatsRequest {}, sent)))
                .unwrap();
            assert_eq!(request_id(ok.metadata()), sent);
            let failed = rt
                .block_on(client.commit(with_id(proto::CommitRequest {}, sent)))
                .unwrap_err();
            assert_eq!(request_id(failed.metadata()), sent);
            // The generated code's own answer, for a method the service does not have, echoes it too.
            let unknown = no_such_call(&served, &mut channel, Some(sent));
            assert_eq!(unknown.code(), Code::Unimplemented);
            assert_eq!(request_id(unknown.metadata()), sent);
            // And so does a refusal the service makes itself (ROADMAP 13.0.7: a `GetBlob` with no reference).
            let invalid = rt
                .block_on(client.get_blob(with_id(proto::GetBlobRequest::default(), sent)))
                .unwrap_err();
            assert_eq!(invalid.code(), Code::InvalidArgument);
            assert_eq!(request_id(invalid.metadata()), sent);
        }

        let too_long = "L".repeat(129);
        for sent in ["has space", "semi;colon", "", too_long.as_str()] {
            // Replaced, not refused: the call is served.
            let ok = rt
                .block_on(client.stats(with_id(proto::StatsRequest {}, sent)))
                .unwrap();
            let id = request_id(ok.metadata());
            assert!(is_generated(&id), "{sent:?} -> {id:?}");
            let failed = rt
                .block_on(client.commit(with_id(proto::CommitRequest {}, sent)))
                .unwrap_err();
            assert_eq!(failed.code(), Code::FailedPrecondition);
            let id = request_id(failed.metadata());
            assert!(is_generated(&id), "{sent:?} -> {id:?}");
        }

        drop((client, channel));
        served.stop();
    }
}

/// The collection calls (ROADMAP 13.0.18; SPEC §12.2): `CreateCollection`, `ListCollections` and `DropCollection`
/// over the channel, and what a read-only embedded open of the served file finds afterwards. `Search` over the
/// channel of a collection made by `CreateCollection` is in `grpc/search.rs` (ROADMAP 13.0.6).
mod admin {
    use persia::CollectionSchema;

    use super::*;

    const ARTICLES: &str =
        r#"{"name": "articles", "fields": {"title": {"type": "text"}, "views": {"type": "i64"}}}"#;

    fn named(name: &str) -> String {
        format!(r#"{{"name": "{name}", "fields": {{}}}}"#)
    }

    fn create(
        served: &Served,
        client: &mut Client,
        schema_json: &str,
    ) -> Result<proto::CreateCollectionResponse, tonic::Status> {
        let request = proto::CreateCollectionRequest {
            schema_json: schema_json.to_owned(),
        };
        served
            .runtime
            .block_on(client.create_collection(request))
            .map(tonic::Response::into_inner)
    }

    fn list(
        served: &Served,
        client: &mut Client,
        min_seq: u64,
    ) -> Result<proto::ListCollectionsResponse, tonic::Status> {
        served
            .runtime
            .block_on(client.list_collections(proto::ListCollectionsRequest { min_seq }))
            .map(tonic::Response::into_inner)
    }

    fn drop_collection(
        served: &Served,
        client: &mut Client,
        name: &str,
    ) -> Result<u64, tonic::Status> {
        let request = proto::DropCollectionRequest {
            name: name.to_owned(),
        };
        served
            .runtime
            .block_on(client.drop_collection(request))
            .map(|response| response.into_inner().manifest_seq)
    }

    fn error_code(status: &tonic::Status) -> &str {
        status
            .metadata()
            .get("persia-error-code")
            .unwrap_or_else(|| panic!("no persia-error-code: {status:?}"))
            .to_str()
            .unwrap()
    }

    #[test]
    fn create_returns_the_stored_schema_and_a_seq_that_includes_the_collection() {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let before = served.stats(&mut client).manifest_seq;

        let created = create(&served, &mut client, ARTICLES).unwrap();
        assert!(created.manifest_seq > before, "the create is a commit");
        let reader = on_disk(&served.path);
        assert_eq!(
            created.manifest_seq,
            reader.committed_seq().unwrap(),
            "the response's seq is the commit a reader finds"
        );
        assert_eq!(served.stats(&mut client).manifest_seq, created.manifest_seq);

        // The stored schema, not the request's text: the one a reader of the file has, with the field ids the
        // database gave, in the form `to_json` writes.
        let articles = reader.collection("articles").unwrap();
        assert_eq!(
            created.schema_json,
            articles.schema().unwrap().to_json().unwrap()
        );
        assert_ne!(created.schema_json, ARTICLES);
        let stored = CollectionSchema::from_json(&created.schema_json).unwrap();
        assert_eq!(stored.to_json().unwrap(), created.schema_json);
        assert_eq!(stored.name(), "articles");
        let requested = CollectionSchema::from_json(ARTICLES).unwrap();
        for name in ["title", "views"] {
            let field = stored.field(name).unwrap();
            assert_eq!(stored.field_by_id(field.id()).unwrap().name(), name);
            assert_eq!(
                field.field_type(),
                requested.field(name).unwrap().field_type()
            );
        }
        assert_ne!(
            stored.field("title").unwrap().id(),
            stored.field("views").unwrap().id()
        );

        // A read-only embedded open of the served file searches the collection the call made.
        let found = articles.search_json(r#"{"q": "anything"}"#).unwrap();
        assert!(found.hits.is_empty());

        drop(client);
        served.stop();
    }

    #[test]
    fn list_returns_every_name_in_byte_order() {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let mut seq = served.stats(&mut client).manifest_seq;
        // Not the order they were made in, nor a letters-first one: `-` sorts before a digit, a digit before `_`,
        // and `_` before a letter.
        for name in ["b_1", "b", "ab", "b-2", "a0", "a"] {
            let created = create(&served, &mut client, &named(name)).unwrap();
            assert!(created.manifest_seq > seq, "{name}");
            seq = created.manifest_seq;
        }
        // `min_seq` at the newest commit is served, and so is 0, which asks for nothing.
        for min_seq in [0, 1, seq] {
            let listed = list(&served, &mut client, min_seq).unwrap();
            assert_eq!(
                listed.names,
                ["a", "a0", "ab", "b", "b-2", "b_1", "notes"],
                "{min_seq}"
            );
            assert_eq!(listed.manifest_seq, seq);
        }
        assert_eq!(
            on_disk(&served.path).collection_names().unwrap(),
            ["a", "a0", "ab", "b", "b-2", "b_1", "notes"]
        );

        drop(client);
        served.stop();
    }

    #[test]
    fn a_database_with_no_collection_lists_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let runtime = Runtime::new();
        let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
        let db = runtime
            .block_on(AsyncDb::open_with(options, &path))
            .unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let stopped = async move {
            stopped.await.ok();
        };
        // A bound that never passes, as `Served`'s: the stop below must not need it.
        let options = ServeOptions {
            stop_bound: Duration::MAX,
            write_permits: WRITE_PERMITS,
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            max_connections: persia_server::DEFAULT_MAX_CONNECTIONS,
            silent_peer_bound: Duration::MAX,
            max_concurrent_requests: persia_server::DEFAULT_MAX_CONCURRENT_REQUESTS,
            request_timeout: Duration::MAX,
            flush_wait: persia_server::FLUSH_WAIT,
            security: persia_server::Security::NONE,
        };
        let serving = runtime.spawn(persia_server::serve(db, listener, stopped, options));
        let mut client = runtime.client(addr);

        let listed = runtime
            .block_on(client.list_collections(proto::ListCollectionsRequest { min_seq: 0 }))
            .unwrap()
            .into_inner();
        assert!(listed.names.is_empty(), "{:?}", listed.names);
        assert_eq!(listed.manifest_seq, on_disk(&path).committed_seq().unwrap());

        drop(client);
        stop.send(()).unwrap();
        runtime.within(LIMIT, serving).unwrap().unwrap();
    }

    /// SPEC §12.2 "Errors": a read-write node publishes every commit it makes, so a `min_seq` above its newest
    /// commit is not one of this database's.
    #[test]
    fn a_min_seq_above_the_newest_commit_is_a_conflict() {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let seq = served.stats(&mut client).manifest_seq;
        assert!(list(&served, &mut client, seq).is_ok());

        for min_seq in [seq + 1, u64::MAX] {
            let status = list(&served, &mut client, min_seq).unwrap_err();
            assert_eq!(status.code(), Code::Aborted, "{status}");
            assert_eq!(error_code(&status), "PERSIA_CONFLICT");
            let id = status
                .metadata()
                .get("x-request-id")
                .unwrap()
                .to_str()
                .unwrap();
            assert_eq!(
                status.message(),
                format!(
                    "PERSIA_CONFLICT: min_seq {min_seq} is above the newest commit of this node, {seq} \
                     (request id {id})"
                )
            );
        }

        // An uncommitted write does not move the seq, so the same `min_seq` is still refused; a commit serves it.
        served.put("a");
        assert_eq!(
            list(&served, &mut client, seq + 1).unwrap_err().code(),
            Code::Aborted
        );
        let committed = served.commit(&mut client);
        assert!(committed > seq);
        assert_eq!(
            list(&served, &mut client, committed).unwrap().manifest_seq,
            committed
        );

        drop(client);
        served.stop();
    }

    #[test]
    fn a_create_the_database_refuses_maps_to_its_code() {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let seq = served.stats(&mut client).manifest_seq;

        // What the embedded API says to the same calls, on a database of its own.
        let dir = tempfile::tempdir().unwrap();
        let embedded = Db::open(dir.path().join("app.persia")).unwrap();
        embedded.create_collection_json(&named("notes")).unwrap();

        let exists = create(&served, &mut client, &named("notes")).unwrap_err();
        assert_eq!(exists.code(), Code::AlreadyExists, "{exists}");
        assert_eq!(error_code(&exists), "PERSIA_ALREADY_EXISTS");
        let same = embedded
            .create_collection_json(&named("notes"))
            .unwrap_err();
        assert_eq!(same.code(), ErrorCode::AlreadyExists);
        assert_eq!(exists.message(), same.message());

        for bad in [
            "",
            "not json",
            r#"{"fields": {}}"#,
            r#"{"name": "x", "fields": {}, "surprise": 1}"#,
            r#"{"name": "x", "fields": {"f": {"type": "no-such-type"}}}"#,
        ] {
            let refused = create(&served, &mut client, bad).unwrap_err();
            assert_eq!(refused.code(), Code::InvalidArgument, "{bad}: {refused}");
            assert_eq!(error_code(&refused), "PERSIA_INVALID_ARGUMENT");
            let same = embedded.create_collection_json(bad).unwrap_err();
            assert_eq!(same.code(), ErrorCode::InvalidArgument, "{bad}");
            assert_eq!(refused.message(), same.message(), "{bad}");
        }

        // A refused create made nothing and committed nothing.
        let listed = list(&served, &mut client, 0).unwrap();
        assert_eq!(listed.names, ["notes"]);
        assert_eq!(listed.manifest_seq, seq);

        drop(client);
        served.stop();
    }

    #[test]
    fn drop_removes_the_collection_and_returns_a_seq_that_includes_the_drop() {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let created = create(&served, &mut client, ARTICLES).unwrap();
        assert!(on_disk(&served.path).collection("articles").is_ok());

        let dropped = drop_collection(&served, &mut client, "articles").unwrap();
        assert!(dropped > created.manifest_seq, "the drop is a commit");
        let reader = on_disk(&served.path);
        assert_eq!(dropped, reader.committed_seq().unwrap());
        assert_eq!(
            reader.collection("articles").unwrap_err().code(),
            ErrorCode::NotFound,
            "a read-only embedded open no longer finds it"
        );
        let listed = list(&served, &mut client, dropped).unwrap();
        assert_eq!(listed.names, ["notes"]);
        assert_eq!(listed.manifest_seq, dropped);

        // Dropping it again, or a name that never was: the embedded `NotFound`, and nothing is committed.
        for missing in ["articles", "never", ""] {
            let status = drop_collection(&served, &mut client, missing).unwrap_err();
            assert_eq!(status.code(), Code::NotFound, "{missing:?}: {status}");
            assert_eq!(error_code(&status), "PERSIA_NOT_FOUND");
        }
        assert_eq!(served.stats(&mut client).manifest_seq, dropped);

        // The name is free again.
        let again = create(&served, &mut client, ARTICLES).unwrap();
        assert!(again.manifest_seq > dropped);

        drop(client);
        served.stop();
    }

    #[test]
    fn a_read_only_database_lists_and_refuses_create_and_drop() {
        let served = Served::start_read_only();
        let mut client = served.client();
        let seq = served.stats(&mut client).manifest_seq;

        let listed = list(&served, &mut client, seq).unwrap();
        assert_eq!(listed.names, ["notes"]);
        assert_eq!(listed.manifest_seq, seq);

        let create = create(&served, &mut client, ARTICLES).unwrap_err();
        let drop_notes = drop_collection(&served, &mut client, "notes").unwrap_err();
        for status in [create, drop_notes] {
            assert_eq!(status.code(), Code::FailedPrecondition, "{status}");
            assert_eq!(error_code(&status), "PERSIA_READ_ONLY");
        }
        let listed = list(&served, &mut client, 0).unwrap();
        assert_eq!(listed.names, ["notes"]);
        assert_eq!(listed.manifest_seq, seq);

        drop(client);
        served.stop();
    }

    /// Two creates of one name at once: the database makes one collection, and the other call is told so.
    #[test]
    fn of_two_concurrent_creates_of_one_name_exactly_one_succeeds() {
        let served = Served::start(OpenOptions::new());
        let (mut first, mut second) = (served.client(), served.client());
        let request = || proto::CreateCollectionRequest {
            schema_json: ARTICLES.to_owned(),
        };
        let (a, b) = served.runtime.block_on(async {
            tokio::join!(
                first.create_collection(request()),
                second.create_collection(request())
            )
        });
        let (made, refused) = match (a, b) {
            (Ok(made), Err(refused)) | (Err(refused), Ok(made)) => (made.into_inner(), refused),
            other => panic!("exactly one create succeeds: {other:?}"),
        };
        assert_eq!(refused.code(), Code::AlreadyExists, "{refused}");
        assert_eq!(error_code(&refused), "PERSIA_ALREADY_EXISTS");
        assert_eq!(
            CollectionSchema::from_json(&made.schema_json)
                .unwrap()
                .name(),
            "articles"
        );
        let listed = list(&served, &mut first, made.manifest_seq).unwrap();
        assert_eq!(listed.names, ["articles", "notes"]);

        drop((first, second));
        served.stop();
    }

    const FIRST: &str = r#"{"name": "raced", "fields": {"title": {"type": "text"}}}"#;
    const SECOND: &str = r#"{"name": "raced", "fields": {"views": {"type": "i64"}}}"#;

    /// The text the database stores for the schema `json`, read on a database of its own through a handle: what
    /// `CreateCollection` must answer for it, taken without the call the server makes.
    fn stored_text(json: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("app.persia")).unwrap();
        let text = db
            .create_collection_json(json)
            .unwrap()
            .schema_json()
            .unwrap();
        db.close().unwrap();
        text
    }

    /// `Stats` queues no job. Its answers show that the server has read what this connection sent before them, and
    /// started it, as in `a_call_in_flight_ends_before_the_database_closes`. tonic promises no such order, but calls
    /// started in another order fail the tests that rely on it: a drop ahead of its create finds nothing.
    fn seen(served: &Served, client: &mut Client, seq: u64) {
        for _ in 0..3 {
            assert_eq!(served.stats(client).manifest_seq, seq);
        }
    }

    /// ROADMAP 13.0.23's [T], over the channel: a `CreateCollection` whose collection is dropped (and, with
    /// `recreated`, created again under the name with another schema) before its answer is built answers `OK`
    /// with the schema its own call stored.
    ///
    /// The order is forced, not raced. One thread runs the database's jobs and a held job holds it, so the three
    /// calls queue behind it in the order the server read them. Once the held job is released, the test waits for
    /// a marker job queued after them with [`parked`], outside the runtime: the server makes no step meanwhile,
    /// so the create's handler goes on only after the drop and the second create have run. A handler that read
    /// the schema back through the handle answered `NOT_FOUND` here, or the other collection's schema.
    fn a_create_answers_its_own_schema_after(recreated: Option<&str>) {
        let first_text = stored_text(FIRST);
        let served = Served::start(OpenOptions::new().async_threads(1));
        let rt = &served.runtime;
        let mut client = served.client();
        let before = served.stats(&mut client).manifest_seq;

        let (started, reading) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let reader = Held {
            started: Some(started),
            released,
        };
        let held = served
            .notes
            .put_with_blob(Document::new("held"), reader, PutBlobOptions::new());
        reading.recv_timeout(LIMIT).unwrap();

        // The three calls go out on one connection, each followed by `seen`: its job is queued before the next
        // call is sent.
        let creating = |mut client: Client, schema: &str| {
            let request = proto::CreateCollectionRequest {
                schema_json: schema.to_owned(),
            };
            rt.spawn(async move { client.create_collection(request).await })
        };
        let create = creating(client.clone(), FIRST);
        seen(&served, &mut client, before);
        let mut other = client.clone();
        let dropping = rt.spawn(async move {
            let name = "raced".to_owned();
            other
                .drop_collection(proto::DropCollectionRequest { name })
                .await
        });
        seen(&served, &mut client, before);
        let again = recreated.map(|schema| creating(client.clone(), schema));
        seen(&served, &mut client, before);
        assert!(!create.is_finished() && !dropping.is_finished());

        // The marker is queued last. The pool runs the held job, the three calls' jobs and the marker while this
        // thread is parked: the server's tasks are not polled until the runtime is driven again.
        let marker = served.notes.get("held");
        release.send(()).unwrap();
        assert!(parked(marker).unwrap().is_some());
        parked(held).unwrap();
        assert!(!create.is_finished(), "the server made no step meanwhile");

        let created = rt.within(LIMIT, create).unwrap().unwrap().into_inner();
        assert_eq!(created.schema_json, first_text);
        let dropped = rt.within(LIMIT, dropping).unwrap().unwrap().into_inner();
        let after = served.stats(&mut client).manifest_seq;
        assert!(after > before, "{before} -> {after}");
        // Both were read after every job: the seq includes the commits that landed after the create's own.
        assert_eq!((created.manifest_seq, dropped.manifest_seq), (after, after));
        let reader = on_disk(&served.path);
        match (again, recreated) {
            (Some(again), Some(schema)) => {
                let again = rt.within(LIMIT, again).unwrap().unwrap().into_inner();
                let second_text = stored_text(schema);
                assert_ne!(second_text, first_text);
                assert_eq!(again.schema_json, second_text);
                assert_eq!(again.manifest_seq, after);
                let raced = reader.collection("raced").unwrap();
                assert_eq!(raced.schema_json().unwrap(), second_text);
            }
            _ => assert_eq!(
                reader.collection("raced").unwrap_err().code(),
                ErrorCode::NotFound,
                "the drop landed"
            ),
        }

        drop(client);
        served.stop();
    }

    #[test]
    fn a_create_answers_its_own_schema_after_a_drop() {
        a_create_answers_its_own_schema_after(None);
    }

    #[test]
    fn a_create_answers_its_own_schema_after_a_drop_and_another_create() {
        a_create_answers_its_own_schema_after(Some(SECOND));
    }
}

/// The bound of the test runtime itself: a wait that does not end fails the test that waits, instead of hanging it.
#[test]
#[should_panic(expected = "no answer within 1ms")]
fn a_wait_past_its_limit_fails_the_test() {
    Runtime::new().within(Duration::from_millis(1), std::future::pending::<()>());
}
