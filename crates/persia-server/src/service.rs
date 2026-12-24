//! The service of `persia.proto` over one database (SPEC §12.2; ROADMAP 13.0.4).
//!
//! The database is an [`AsyncDb`] (ADR-0064, amended for ROADMAP 13.0.4): its work runs on the database's own
//! threads, and a handler only queues a job and awaits it, so a call whose client went away drops its future,
//! which skips a queued job. No handler uses `spawn_blocking`.

use std::sync::{PoisonError, RwLock};

use persia::AsyncDb;
use persia_proto::v1 as proto;
use persia_proto::v1::persia_service_server::PersiaService;
use tonic::{Request, Response, Status};

use crate::status;

/// What a node's database is doing. The server holds the [`AsyncDb`] by value, never in an `Arc` it would have to
/// unwrap: `AsyncDb::close` takes it, and connection tasks can outlive the drain (ADR-0064 amendment, item 3).
enum Phase {
    /// The database is not open yet: calls answer that the server is starting.
    Opening,
    /// The database serves calls.
    Ready(AsyncDb),
    /// The stop took the database to close it: calls answer that the server is stopping.
    Closing,
}

/// One node: the handlers of [`PersiaService`] and the database they call.
pub(crate) struct Node {
    /// A std lock on purpose. A handler takes the read side, queues its job (an `AsyncDb` call queues at the call,
    /// ADR-0064 item 16) and releases it before it awaits: the guard is not `Send`, and the generated trait's
    /// futures are, so holding it across an `.await` does not compile. The write side is taken only to change the
    /// phase, so it waits for submits, never for a job.
    phase: RwLock<Phase>,
}

impl Node {
    /// A node whose database is not open yet.
    pub(crate) const fn opening() -> Self {
        Self {
            phase: RwLock::new(Phase::Opening),
        }
    }

    /// The database is open: calls are served from now on.
    pub(crate) fn ready(&self, db: AsyncDb) {
        *self.phase.write().unwrap_or_else(PoisonError::into_inner) = Phase::Ready(db);
    }

    /// Takes the database out, so that later calls answer that the server is stopping, and closes it: every job
    /// still queued completes with `Closed`, the pool's threads are joined, and the database makes its final commit
    /// and releases its lock (`AsyncDb::close`).
    ///
    /// Await it to its end. A close whose future is dropped finishes on a detached thread, which the process's
    /// exit would kill in the middle of the final commit.
    pub(crate) async fn close(&self) -> persia::Result<()> {
        let taken = {
            let mut phase = self.phase.write().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *phase, Phase::Closing)
        };
        match taken {
            Phase::Ready(db) => db.close().await,
            Phase::Opening | Phase::Closing => Ok(()),
        }
    }

    /// `f` on the open database, under the read side of the lock: it queues a job or reads the published state,
    /// and must not block.
    fn with_db<T>(&self, f: impl FnOnce(&AsyncDb) -> T) -> Result<T, Status> {
        match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(db) => Ok(f(db)),
            Phase::Opening => Err(status::not_serving("starting")),
            Phase::Closing => Err(status::not_serving("stopping")),
        }
    }

    /// The `manifest_seq` of a response (SPEC §12.2): the committed seq (§8.4), read once the call's own work has
    /// completed, so a call that commits returns a seq that includes its commit.
    fn manifest_seq(&self) -> Result<u64, Status> {
        self.with_db(AsyncDb::committed_seq)?
            .map_err(|err| status::from_error(&err))
    }
}

#[tonic::async_trait]
impl PersiaService for Node {
    async fn create_collection(
        &self,
        _request: Request<proto::CreateCollectionRequest>,
    ) -> Result<Response<proto::CreateCollectionResponse>, Status> {
        Err(status::unserved("CreateCollection", "13.0.18"))
    }

    async fn list_collections(
        &self,
        _request: Request<proto::ListCollectionsRequest>,
    ) -> Result<Response<proto::ListCollectionsResponse>, Status> {
        Err(status::unserved("ListCollections", "13.0.18"))
    }

    async fn drop_collection(
        &self,
        _request: Request<proto::DropCollectionRequest>,
    ) -> Result<Response<proto::DropCollectionResponse>, Status> {
        Err(status::unserved("DropCollection", "13.0.18"))
    }

    async fn put(
        &self,
        _request: Request<tonic::Streaming<proto::PutRequest>>,
    ) -> Result<Response<proto::PutResponse>, Status> {
        Err(status::unserved("Put", "13.0.5"))
    }

    async fn delete(
        &self,
        _request: Request<proto::DeleteRequest>,
    ) -> Result<Response<proto::DeleteResponse>, Status> {
        Err(status::unserved("Delete", "13.0.5"))
    }

    async fn get(
        &self,
        _request: Request<proto::GetRequest>,
    ) -> Result<Response<proto::GetResponse>, Status> {
        Err(status::unserved("Get", "13.0.5"))
    }

    async fn search(
        &self,
        _request: Request<proto::SearchRequest>,
    ) -> Result<Response<proto::SearchResponse>, Status> {
        Err(status::unserved("Search", "13.0.6"))
    }

    async fn put_blob(
        &self,
        _request: Request<proto::PutBlobRequest>,
    ) -> Result<Response<proto::PutBlobResponse>, Status> {
        Err(status::unserved("PutBlob", "13.0.7"))
    }

    async fn get_blob(
        &self,
        _request: Request<proto::GetBlobRequest>,
    ) -> Result<Response<proto::GetBlobResponse>, Status> {
        Err(status::unserved("GetBlob", "13.0.7"))
    }

    async fn commit(
        &self,
        _request: Request<proto::CommitRequest>,
    ) -> Result<Response<proto::CommitResponse>, Status> {
        let job = self.with_db(AsyncDb::commit)?;
        job.await.map_err(|err| status::from_error(&err))?;
        let manifest_seq = self.manifest_seq()?;
        Ok(Response::new(proto::CommitResponse { manifest_seq }))
    }

    async fn stats(
        &self,
        _request: Request<proto::StatsRequest>,
    ) -> Result<Response<proto::StatsResponse>, Status> {
        let cache = self
            .with_db(AsyncDb::block_cache_stats)?
            .map_err(|err| status::from_error(&err))?;
        let manifest_seq = self.manifest_seq()?;
        Ok(Response::new(proto::StatsResponse {
            manifest_seq,
            block_cache: Some(proto::BlockCacheStats {
                hits: cache.hits,
                misses: cache.misses,
                entries: cache.entries,
                bytes: cache.bytes,
                capacity: cache.capacity,
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use std::future::Future;

    use persia::{Document, OpenOptions};
    use tonic::Code;

    use super::*;

    /// The handlers need no network and no particular runtime: `AsyncDb`'s futures are polled by any executor.
    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn a_node_serves_only_while_its_database_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let node = Node::opening();
        let starting = block_on(node.commit(Request::new(proto::CommitRequest {}))).unwrap_err();
        assert_eq!(starting.code(), Code::Unavailable);
        assert_eq!(starting.message(), "the server is starting");
        let starting = block_on(node.stats(Request::new(proto::StatsRequest {}))).unwrap_err();
        assert_eq!(starting.code(), Code::Unavailable);

        node.ready(block_on(AsyncDb::open(&path)).unwrap());
        let seq = block_on(node.commit(Request::new(proto::CommitRequest {})))
            .unwrap()
            .into_inner()
            .manifest_seq;
        assert!(seq > 0);

        block_on(node.close()).unwrap();
        let stopping = block_on(node.commit(Request::new(proto::CommitRequest {}))).unwrap_err();
        assert_eq!(stopping.code(), Code::Unavailable);
        assert_eq!(stopping.message(), "the server is stopping");
        let stopping = block_on(node.stats(Request::new(proto::StatsRequest {}))).unwrap_err();
        assert_eq!(stopping.code(), Code::Unavailable);
        // The close released the database, and a second close has nothing to do.
        persia::Db::open(&path).unwrap().close().unwrap();
        block_on(node.close()).unwrap();
    }

    /// `Stats` is `AsyncDb::block_cache_stats` field by field, and the committed seq.
    #[test]
    fn stats_are_the_databases_counters_field_by_field() {
        let dir = tempfile::tempdir().unwrap();
        // A cache too small for two segments' blocks: the second segment's reads evict the first's, so the reads
        // that decoded (misses) outnumber the entries kept.
        let options = OpenOptions::new().block_cache_bytes(32);
        let db = block_on(AsyncDb::open_with(options, dir.path().join("app.persia"))).unwrap();
        let notes =
            block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)).unwrap();
        for id in ["a", "b"] {
            block_on(notes.put(Document::new(id))).unwrap();
            block_on(db.commit()).unwrap();
        }
        for _ in 0..7 {
            assert!(block_on(notes.get("b")).unwrap().is_some());
        }
        assert!(block_on(notes.get("a")).unwrap().is_some());
        let node = Node::opening();
        node.ready(db);

        let stats = block_on(node.stats(Request::new(proto::StatsRequest {})))
            .unwrap()
            .into_inner();
        let cache = stats.block_cache.unwrap();
        let expected = node.with_db(AsyncDb::block_cache_stats).unwrap().unwrap();
        // Five different values, so a field read from another would show.
        let mut values = [
            expected.hits,
            expected.misses,
            expected.entries,
            expected.bytes,
            expected.capacity,
        ];
        values.sort_unstable();
        assert!(
            values.windows(2).all(|pair| pair[0] < pair[1]),
            "{expected:?}"
        );
        assert_eq!(
            (
                cache.hits,
                cache.misses,
                cache.entries,
                cache.bytes,
                cache.capacity
            ),
            (
                expected.hits,
                expected.misses,
                expected.entries,
                expected.bytes,
                expected.capacity
            )
        );
        assert_eq!(
            stats.manifest_seq,
            node.with_db(AsyncDb::committed_seq).unwrap().unwrap()
        );
        block_on(node.close()).unwrap();
    }
}
