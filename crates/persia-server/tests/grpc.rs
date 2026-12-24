//! The service over a tonic channel, served in this process by `persia_server::serve` on a loopback listener
//! (ROADMAP 13.0.4: `Commit`, `Stats`, the calls not served yet, and the stop).
//!
//! A stop waits for the calls in flight and for every connection to end: one test stops with a call in flight,
//! one with an idle client still connected. No wait here depends on the wall clock, and each has a bound.

#![allow(missing_docs, clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use persia::{AsyncCollection, AsyncDb, Db, Document, ErrorCode, OpenOptions, PutBlobOptions};
use persia_proto::v1 as proto;
use tonic::Code;

use support::{Client, Runtime};

/// How long a wait may take. Only a failure takes this long.
const LIMIT: Duration = Duration::from_secs(60);

/// Far enough away that the database never commits by its own clock in a test: only a call or the close does.
const NEVER: Duration = Duration::from_hours(24);

/// A server on a free loopback port, over the database at `path`.
struct Served {
    runtime: Runtime,
    addr: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<anyhow::Result<()>>,
    dir: tempfile::TempDir,
    path: PathBuf,
    /// A handle taken before the database went to the server: it writes documents while no call does (ROADMAP
    /// 13.0.5).
    notes: AsyncCollection,
}

impl Served {
    fn start(options: OpenOptions) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let runtime = Runtime::new();
        // No background commit: the tests say when the seq moves, whatever the machine's load.
        let options = options.idle_flush(NEVER).commit_interval(NEVER);
        let db = runtime
            .block_on(AsyncDb::open_with(options, &path))
            .unwrap();
        let notes = runtime
            .block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#))
            .unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = runtime.spawn(persia_server::serve(db, listener, async move {
            stopped.await.ok();
        }));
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

#[test]
fn the_calls_not_served_yet_answer_unimplemented_and_name_their_leaf() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let rt = &served.runtime;
    let stream = tonic::codegen::tokio_stream::iter([proto::PutRequest::default()]);
    let answers = [
        (
            "CreateCollection",
            "13.0.18",
            rt.block_on(client.create_collection(proto::CreateCollectionRequest::default()))
                .unwrap_err(),
        ),
        (
            "ListCollections",
            "13.0.18",
            rt.block_on(client.list_collections(proto::ListCollectionsRequest::default()))
                .unwrap_err(),
        ),
        (
            "DropCollection",
            "13.0.18",
            rt.block_on(client.drop_collection(proto::DropCollectionRequest::default()))
                .unwrap_err(),
        ),
        (
            "Put",
            "13.0.5",
            rt.block_on(client.put(stream)).unwrap_err(),
        ),
        (
            "Delete",
            "13.0.5",
            rt.block_on(client.delete(proto::DeleteRequest::default()))
                .unwrap_err(),
        ),
        (
            "Get",
            "13.0.5",
            rt.block_on(client.get(proto::GetRequest::default()))
                .unwrap_err(),
        ),
        (
            "Search",
            "13.0.6",
            rt.block_on(client.search(proto::SearchRequest::default()))
                .unwrap_err(),
        ),
        (
            "PutBlob",
            "13.0.7",
            rt.block_on(client.put_blob(proto::PutBlobRequest::default()))
                .unwrap_err(),
        ),
        (
            "GetBlob",
            "13.0.7",
            rt.block_on(client.get_blob(proto::GetBlobRequest::default()))
                .unwrap_err(),
        ),
    ];
    for (call, leaf, status) in answers {
        assert_eq!(status.code(), Code::Unimplemented, "{call}: {status}");
        assert_eq!(
            status.message(),
            format!("{call} is not served yet (ROADMAP {leaf})")
        );
    }

    drop(client);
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
