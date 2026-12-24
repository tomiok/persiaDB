//! The service over a tonic channel, served in this process by `persia_server::serve` on a loopback listener
//! (ROADMAP 13.0.4: `Commit`, `Stats`, the calls not served yet, and the stop).
//!
//! A stop waits for the calls in flight, not for idle connections: one test keeps its client connected through it.

#![allow(missing_docs, clippy::unwrap_used)] // Tests: inputs are fixed.

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use persia::{AsyncCollection, AsyncDb, Db, Document, ErrorCode, OpenOptions};
use persia_proto::v1 as proto;
use tonic::Code;

use support::{Client, Runtime};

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
        self.runtime.block_on(self.serving).unwrap().unwrap();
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

/// The stop order of SPEC §14: the calls end, the database makes its final commit and releases its lock, and only
/// then does `serve` return.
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
    // The client stays connected: an idle connection does not hold the stop, which closes it.
    let runtime = Runtime::new();
    let (path, notes, _dir) = served.stop();
    assert!(
        runtime
            .block_on(client.stats(proto::StatsRequest {}))
            .is_err(),
        "the connection is gone"
    );

    // The handle outlives its database, which is closed: not dropped, not still closing.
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
