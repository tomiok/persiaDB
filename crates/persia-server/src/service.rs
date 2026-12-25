//! The service of `persia.proto` over one database (SPEC §12.2; ROADMAP 13.0.4).
//!
//! The database is an [`AsyncDb`] (ADR-0064, amended for ROADMAP 13.0.4): its work runs on the database's own
//! threads, and a handler only queues a job and awaits it, so a call whose client went away drops its future,
//! which skips a queued job. No handler uses `spawn_blocking`.

use std::sync::{PoisonError, RwLock};

use persia::AsyncDb;
use persia_proto::v1 as proto;
use persia_proto::v1::persia_service_server::PersiaService;
use tokio::sync::watch;
use tonic::{Request, Response, Status};

use crate::request_id::RequestId;
use crate::status;

/// What a node's database is doing. The server holds the [`AsyncDb`] by value, never in an `Arc` it would have to
/// unwrap: `AsyncDb::close` takes it, and connection tasks can outlive the stop's wait (ADR-0064, the amendments of
/// ROADMAP 13.0.4 and 13.0.20).
enum Phase {
    /// The database is not open yet: calls answer that the server is starting.
    Opening,
    /// The database serves calls.
    Ready(AsyncDb),
    /// The stop began: reads and the calls in flight are served, a write answers that the server is stopping.
    Stopping(AsyncDb),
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
    /// Whether the stop began (SPEC §14), for a handler that waits on its client and not on a job: while it waits
    /// it reads no phase. Set after the phase has turned (a node that is starting has none to turn: see
    /// [`Node::ready`]), and never unset.
    stopping: watch::Sender<bool>,
}

impl Node {
    /// A node whose database is not open yet.
    pub(crate) fn opening() -> Self {
        Self {
            phase: RwLock::new(Phase::Opening),
            stopping: watch::Sender::new(false),
        }
    }

    /// The database is open: calls are served from now on.
    ///
    /// To be called before any [`Node::stop`], as `serve` does: it accepts nothing before this call. A stop that
    /// found the node starting set only the signal, and this call would then serve writes on a node whose signal
    /// says that it stops. A server that accepts before its open ends can make that order, and has to settle it
    /// (ROADMAP 13.0.9).
    pub(crate) fn ready(&self, db: AsyncDb) {
        *self.phase.write().unwrap_or_else(PoisonError::into_inner) = Phase::Ready(db);
    }

    /// The stop began (SPEC §14): from now on a write is refused, while reads and the calls in flight are served
    /// until [`Node::close`]. Only a node that serves turns: one that is starting, stopping or closing keeps its
    /// phase. In every phase [`Node::stopping`] is ready afterwards.
    pub(crate) fn stop(&self) {
        {
            let mut phase = self.phase.write().unwrap_or_else(PoisonError::into_inner);
            *phase = match std::mem::replace(&mut *phase, Phase::Closing) {
                Phase::Ready(db) => Phase::Stopping(db),
                other => other,
            };
        }
        // After the phase: whoever sees the signal finds its next write refused.
        self.stopping.send_replace(true);
    }

    /// Completes once the stop began, also for a waiter that starts later. For a handler to race against the read
    /// of its client's next message, never against a job: a write that started runs to its end.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "its first user is the `Put` stream of ROADMAP 13.0.5; until then only the tests call it"
        )
    )]
    pub(crate) async fn stopping(&self) {
        let mut seen = self.stopping.subscribe();
        // The sender is this node's, which the borrow keeps alive: the wait ends only by the signal.
        seen.wait_for(|began| *began).await.ok();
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
        // A serving that failed closes without a stop: whoever waits for the signal is told here.
        self.stopping.send_replace(true);
        match taken {
            Phase::Ready(db) | Phase::Stopping(db) => db.close().await,
            Phase::Opening | Phase::Closing => Ok(()),
        }
    }

    /// `f` on the database, which a stopping node still has (reads, and the `manifest_seq` of a call in flight),
    /// under the read side of the lock: it queues a job or reads the published state, and must not block.
    fn with_db<T>(&self, id: &RequestId, f: impl FnOnce(&AsyncDb) -> T) -> Result<T, Status> {
        match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(db) | Phase::Stopping(db) => Ok(f(db)),
            Phase::Opening => Err(status::not_serving("starting", id)),
            Phase::Closing => Err(status::not_serving("stopping", id)),
        }
    }

    /// `f`, which queues a write, on a database that serves: every write the server serves is submitted through
    /// here (SPEC §14). A stopping node refuses it under the read side of the lock that would queue it, so no
    /// write is queued once [`Node::stop`] has returned. The refusal says only that this call queued nothing: a
    /// write queued before the stop may still be applied during the close.
    fn for_write<T>(&self, id: &RequestId, f: impl FnOnce(&AsyncDb) -> T) -> Result<T, Status> {
        match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(db) => Ok(f(db)),
            Phase::Opening => Err(status::not_serving("starting", id)),
            Phase::Stopping(_) | Phase::Closing => Err(status::not_serving("stopping", id)),
        }
    }

    /// The `manifest_seq` of a response (SPEC §12.2): the committed seq (§8.4), read once the call's own work has
    /// completed, so a call that commits returns a seq that includes its commit.
    fn manifest_seq(&self, id: &RequestId) -> Result<u64, Status> {
        self.with_db(id, AsyncDb::committed_seq)?
            .map_err(|err| status::from_error(err, id))
    }

    /// Refuses a read whose `min_seq` this node cannot serve (SPEC §12.2): the node answers from its newest commit,
    /// so the read is served when that commit is at least `min_seq`. `0` asks for nothing, as it is never above.
    fn at_least(&self, min_seq: u64, id: &RequestId) -> Result<(), Status> {
        let committed = self.manifest_seq(id)?;
        if min_seq > committed {
            return Err(status::ahead(min_seq, committed, id));
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl PersiaService for Node {
    /// `Db::create_collection_json_stored` (ROADMAP 13.0.18, 13.0.23). The response's schema is the one this call
    /// stored, as the create's own job returned it: a drop of the collection, or another create of its name, that
    /// lands before the response is built changes nothing in it. Only `manifest_seq` is read after the job.
    async fn create_collection(
        &self,
        request: Request<proto::CreateCollectionRequest>,
    ) -> Result<Response<proto::CreateCollectionResponse>, Status> {
        let id = RequestId::of(&request);
        let schema_json = request.into_inner().schema_json;
        let job = self.for_write(&id, |db| db.create_collection_json_stored(schema_json))?;
        let (_, schema_json) = job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::CreateCollectionResponse {
            schema_json,
            manifest_seq,
        }))
    }

    /// `Db::collection_names` (ROADMAP 13.0.18): every name, in byte order.
    async fn list_collections(
        &self,
        request: Request<proto::ListCollectionsRequest>,
    ) -> Result<Response<proto::ListCollectionsResponse>, Status> {
        let id = RequestId::of(&request);
        self.at_least(request.into_inner().min_seq, &id)?;
        let names = self
            .with_db(&id, AsyncDb::collection_names)?
            .map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::ListCollectionsResponse {
            names,
            manifest_seq,
        }))
    }

    /// `Db::drop_collection` (ROADMAP 13.0.18).
    async fn drop_collection(
        &self,
        request: Request<proto::DropCollectionRequest>,
    ) -> Result<Response<proto::DropCollectionResponse>, Status> {
        let id = RequestId::of(&request);
        let name = request.into_inner().name;
        let job = self.for_write(&id, |db| db.drop_collection(name))?;
        job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::DropCollectionResponse {
            manifest_seq,
        }))
    }

    async fn put(
        &self,
        _request: Request<tonic::Streaming<proto::PutRequest>>,
    ) -> Result<Response<proto::PutResponse>, Status> {
        Err(status::unserved("Put", "13.0.5"))
    }

    /// `AsyncCollection::delete` (ROADMAP 13.0.5; SPEC §12.2), with no check of the server's own on the name or the
    /// id: the embedded call validates, so the delete of an id that has no document succeeds. A write: a stopping
    /// node refuses it before the collection is looked up. The handle is looked up at this call, under the lock that
    /// queues the job; the call asks for no commit, and `manifest_seq` is read after the job.
    async fn delete(
        &self,
        request: Request<proto::DeleteRequest>,
    ) -> Result<Response<proto::DeleteResponse>, Status> {
        let id = RequestId::of(&request);
        let named = request.into_inner();
        let job = self
            .for_write(&id, |db| {
                db.collection(&named.collection)
                    .map(|collection| collection.delete(named.id))
            })?
            .map_err(|err| status::from_error(err, &id))?;
        // Awaited, never dropped: a job dropped while it is queued is skipped, and the answer would say it ran.
        job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::DeleteResponse { manifest_seq }))
    }

    /// `AsyncCollection::get_json` (ROADMAP 13.0.5; SPEC §12.2), its text sent unchanged, with no check of the
    /// server's own on the name or the id. The order is the contract's: `min_seq` first, so one above the newest
    /// commit is refused also when the collection does not exist; then the collection, looked up at this call; then
    /// the read; `manifest_seq` last. A document that is not there is an absent field, never an empty text.
    async fn get(
        &self,
        request: Request<proto::GetRequest>,
    ) -> Result<Response<proto::GetResponse>, Status> {
        let id = RequestId::of(&request);
        let named = request.into_inner();
        self.at_least(named.min_seq, &id)?;
        let job = self
            .with_db(&id, |db| {
                db.collection(&named.collection)
                    .map(|collection| collection.get_json(named.id))
            })?
            .map_err(|err| status::from_error(err, &id))?;
        let document_json = job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::GetResponse {
            document_json,
            manifest_seq,
        }))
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
        request: Request<proto::CommitRequest>,
    ) -> Result<Response<proto::CommitResponse>, Status> {
        let id = RequestId::of(&request);
        let job = self.for_write(&id, AsyncDb::commit)?;
        job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::CommitResponse { manifest_seq }))
    }

    async fn stats(
        &self,
        request: Request<proto::StatsRequest>,
    ) -> Result<Response<proto::StatsResponse>, Status> {
        let id = RequestId::of(&request);
        let cache = self
            .with_db(&id, AsyncDb::block_cache_stats)?
            .map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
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
    use std::task::{Context, Waker};

    use persia::{Document, OpenOptions};
    use tonic::Code;

    use super::*;
    use crate::test_hold::{Hold, within};

    /// The handlers need no network and no particular runtime: `AsyncDb`'s futures are polled by any executor.
    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn error_code(status: &Status) -> &str {
        status
            .metadata()
            .get(status::ERROR_CODE_KEY)
            .unwrap()
            .to_str()
            .unwrap()
    }

    /// What each served call answers: its `manifest_seq`, or its status. `Delete` and `Get` name the document
    /// `unflushed` of the collection `kept`, which the test of the stopping node has.
    fn answers(node: &Node) -> Vec<(&'static str, Result<u64, Status>)> {
        let schema_json = r#"{"name": "made", "fields": {}}"#.to_owned();
        let create = proto::CreateCollectionRequest { schema_json };
        let list = proto::ListCollectionsRequest { min_seq: 0 };
        let drop = proto::DropCollectionRequest {
            name: "kept".to_owned(),
        };
        let delete = proto::DeleteRequest {
            collection: "kept".to_owned(),
            id: "unflushed".to_owned(),
        };
        let get = proto::GetRequest {
            collection: "kept".to_owned(),
            id: "unflushed".to_owned(),
            min_seq: 0,
        };
        vec![
            (
                "Commit",
                block_on(node.commit(Request::new(proto::CommitRequest {})))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "Stats",
                block_on(node.stats(Request::new(proto::StatsRequest {})))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "CreateCollection",
                block_on(node.create_collection(Request::new(create)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "ListCollections",
                block_on(node.list_collections(Request::new(list)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "Delete",
                block_on(node.delete(Request::new(delete)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "Get",
                block_on(node.get(Request::new(get)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "DropCollection",
                block_on(node.drop_collection(Request::new(drop)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
        ]
    }

    /// What each served call answers on a node that refuses it.
    fn refusals(node: &Node) -> Vec<(&'static str, Status)> {
        answers(node)
            .into_iter()
            .map(|(call, answer)| (call, answer.unwrap_err()))
            .collect()
    }

    /// `refused` is the refusal of a node that is `doing` ("starting" or "stopping").
    #[track_caller]
    fn assert_not_serving(call: &str, refused: &Status, doing: &str) {
        assert_eq!(refused.code(), Code::Unavailable, "{call}");
        assert_eq!(error_code(refused), "PERSIA_CLOSED", "{call}");
        let text = format!("PERSIA_CLOSED: the server is {doing} (request id ");
        assert!(refused.message().starts_with(&text), "{call}: {refused:?}");
    }

    #[test]
    fn a_node_serves_only_while_its_database_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let node = Node::opening();
        for (call, starting) in refusals(&node) {
            assert_not_serving(call, &starting, "starting");
        }

        node.ready(block_on(AsyncDb::open(&path)).unwrap());
        let seq = block_on(node.commit(Request::new(proto::CommitRequest {})))
            .unwrap()
            .into_inner()
            .manifest_seq;
        assert!(seq > 0);

        block_on(node.close()).unwrap();
        for (call, stopping) in refusals(&node) {
            assert_not_serving(call, &stopping, "stopping");
        }
        // The close released the database, a refused create made nothing, and a second close has nothing to do.
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), Vec::<String>::new());
        db.close().unwrap();
        block_on(node.close()).unwrap();
    }

    /// Whether the node's stop signal is set, as a waiter that starts now sees it at its first poll.
    fn is_stopping(node: &Node) -> bool {
        let mut cx = Context::from_waker(Waker::noop());
        std::pin::pin!(node.stopping()).poll(&mut cx).is_ready()
    }

    /// SPEC §14, on the handlers (ROADMAP 13.0.20): once the stop began, a write is refused and not applied, a read
    /// is answered, and whoever waits for the stop is told.
    #[test]
    fn a_stopping_node_refuses_writes_and_answers_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        // No background commit: the seq moves only by a call that is served, and by the close.
        let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
        let db = block_on(AsyncDb::open_with(options, &path)).unwrap();
        let kept =
            block_on(db.create_collection_json(r#"{"name": "kept", "fields": {}}"#)).unwrap();
        // Something to commit: a `Commit` that was served would move the seq.
        block_on(kept.put(Document::new("unflushed"))).unwrap();
        let before = db.committed_seq().unwrap();
        let node = Node::opening();
        node.ready(db);

        let mut cx = Context::from_waker(Waker::noop());
        let mut early = std::pin::pin!(node.stopping());
        assert!(early.as_mut().poll(&mut cx).is_pending());
        assert!(!is_stopping(&node));

        node.stop();
        assert!(
            early.as_mut().poll(&mut cx).is_ready(),
            "a waiter from before the stop"
        );
        assert!(is_stopping(&node), "a waiter that starts after the stop");

        // Twice: a second stop leaves the node as the first one put it.
        for _ in 0..2 {
            for (call, answer) in answers(&node) {
                match call {
                    "Commit" | "CreateCollection" | "DropCollection" | "Delete" => {
                        assert_not_serving(call, &answer.unwrap_err(), "stopping");
                    }
                    // A read is answered, and no refused write moved the seq it carries.
                    _ => assert_eq!(answer.unwrap(), before, "{call}"),
                }
            }
            let list = proto::ListCollectionsRequest { min_seq: before };
            let listed = block_on(node.list_collections(Request::new(list)))
                .unwrap()
                .into_inner();
            assert_eq!(listed.names, ["kept"]);
            // The document the refused `Delete` named is still read, uncommitted as it is.
            let get = proto::GetRequest {
                collection: "kept".to_owned(),
                id: "unflushed".to_owned(),
                min_seq: before,
            };
            let got = block_on(node.get(Request::new(get))).unwrap().into_inner();
            assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"unflushed"}"#));
            node.stop();
        }

        block_on(node.close()).unwrap();
        // The file holds nothing the refused create named, still has what the refused drop named and the document
        // the refused delete named, and the put that no call committed is in the close's final commit.
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["kept"]);
        assert!(db.committed_seq().unwrap() > before);
        let kept = db.collection("kept").unwrap();
        assert!(kept.get("unflushed").unwrap().is_some());
        db.close().unwrap();
    }

    /// `stop` turns only a node that serves. A node that is starting or closing keeps its phase, which its answers
    /// show (a stopping node would answer the reads), and only the signal is set; the close sets it too.
    #[test]
    fn a_stop_changes_no_other_phase() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");

        let starting = Node::opening();
        assert!(!is_stopping(&starting));
        starting.stop();
        assert!(is_stopping(&starting));
        for (call, refused) in refusals(&starting) {
            assert_not_serving(call, &refused, "starting");
        }

        let closing = Node::opening();
        closing.ready(block_on(AsyncDb::open(&path)).unwrap());
        assert!(!is_stopping(&closing));
        block_on(closing.close()).unwrap();
        assert!(is_stopping(&closing), "a close without a stop");
        closing.stop();
        assert!(is_stopping(&closing));
        for (call, refused) in refusals(&closing) {
            assert_not_serving(call, &refused, "stopping");
        }
        // The database stayed closed: its lock is free.
        persia::Db::open(&path).unwrap().close().unwrap();
    }

    /// A node over a database with the collection `notes`, and a handle on that collection. One pool thread and no
    /// background commit: while a job holds the thread, what a handler queues waits behind it, and only the calls
    /// and the close write.
    fn node_with_one_thread(path: &std::path::Path) -> (Node, persia::AsyncCollection) {
        let options = OpenOptions::new()
            .async_threads(1)
            .idle_flush(NEVER)
            .commit_interval(NEVER);
        let db = block_on(AsyncDb::open_with(options, path)).unwrap();
        let notes =
            block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)).unwrap();
        let node = Node::opening();
        node.ready(db);
        (node, notes)
    }

    /// A `CreateCollection` of the collection `made`.
    fn creating_made() -> Request<proto::CreateCollectionRequest> {
        Request::new(proto::CreateCollectionRequest {
            schema_json: r#"{"name": "made", "fields": {}}"#.to_owned(),
        })
    }

    /// SPEC §14 and §12.2 "Errors", on the handlers: a write whose job is still queued when the database closes is
    /// refused with `PERSIA_CLOSED` and is not applied, while the job that was running runs to its end. A client
    /// reaches this on a connection the stop's bound left.
    ///
    /// The order is forced, not raced: the pool's one thread is held, the handler is polled once, which queues its
    /// job behind the held one, and the close is polled once, which closes the pool while the held job still runs.
    #[test]
    fn a_write_still_queued_at_the_close_is_refused_and_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = node_with_one_thread(&path);

        let hold = Hold::start(&notes);
        // A waker that does nothing: these polls only start the create and the close, in this order.
        let mut cx = Context::from_waker(Waker::noop());
        // Queued before the stop, so the stop's refusal of new writes does not reach it.
        let mut create = node.create_collection(creating_made());
        assert!(create.as_mut().poll(&mut cx).is_pending());
        node.stop();
        let mut close = std::pin::pin!(node.close());
        assert!(
            close.as_mut().poll(&mut cx).is_pending(),
            "the close waits for the job that is running"
        );

        // Answered while the held job still runs: the close refused the queued job, it did not run it.
        let refused = within(create).unwrap_err();
        assert_eq!(refused.code(), Code::Unavailable, "{refused:?}");
        assert_eq!(error_code(&refused), "PERSIA_CLOSED", "{refused:?}");

        let put = hold.release();
        within(close).unwrap();
        within(put).unwrap();
        // The file holds nothing the refused create named, and the job that was running is in the final commit.
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["notes"]);
        let notes = db.collection("notes").unwrap();
        assert!(notes.get("held").unwrap().is_some());
        db.close().unwrap();
    }

    /// SPEC §14, on the handlers: a write in flight whose job has ended by the time the database is closed is
    /// applied, and what its client reads is `PERSIA_CLOSED`. The status alone does not say that a write was not
    /// applied.
    ///
    /// The order is forced, not raced: the handler is polled once, which queues its job; the job runs to its end,
    /// and a marker job queued behind it tells when; the node is stopped and closed; only then is the handler
    /// polled again. Its job succeeded, and the node has no database left to read the answer's `manifest_seq` from.
    #[test]
    fn a_write_applied_before_the_close_and_answered_after_it_reads_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = node_with_one_thread(&path);

        // Held, so that the handler's first poll finds its job queued and is pending, whatever the machine's load.
        let hold = Hold::start(&notes);
        let mut cx = Context::from_waker(Waker::noop());
        let mut create = node.create_collection(creating_made());
        assert!(create.as_mut().poll(&mut cx).is_pending());
        let marker = notes.get("held");
        within(hold.release()).unwrap();
        assert!(within(marker).unwrap().is_some());

        // The create's job has run, and its handler has not been polled since.
        node.stop();
        within(node.close()).unwrap();
        let refused = within(create).unwrap_err();
        assert_not_serving("CreateCollection", &refused, "stopping");

        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["made", "notes"]);
        db.close().unwrap();
    }

    /// A `Delete` awaits its job (ROADMAP 13.0.5): its answer says that the delete ran. So a call whose client went
    /// away before the job started applies nothing: the handler's future is dropped, and a queued job whose future
    /// is dropped is skipped (ADR-0064).
    ///
    /// The order is forced, not raced: the pool's one thread is held, the handler is polled once, which queues its
    /// job behind the held one, and it is dropped while the job is still queued. A handler that answered without
    /// awaiting its job would be ready at that poll.
    #[test]
    fn a_delete_dropped_before_its_job_starts_is_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = node_with_one_thread(&path);
        block_on(notes.put(Document::new("kept"))).unwrap();
        let deleting = || {
            Request::new(proto::DeleteRequest {
                collection: "notes".to_owned(),
                id: "kept".to_owned(),
            })
        };

        let hold = Hold::start(&notes);
        let mut cx = Context::from_waker(Waker::noop());
        let mut delete = node.delete(deleting());
        assert!(
            delete.as_mut().poll(&mut cx).is_pending(),
            "the handler awaits its job"
        );
        drop(delete);
        // Queued behind the dropped delete: once it has run, the pool is past the delete's place in its queue.
        let marker = notes.get("kept");
        within(hold.release()).unwrap();
        assert!(
            within(marker).unwrap().is_some(),
            "the dropped delete was applied"
        );

        // The same call, awaited to its end, deletes the document: the dropped one named a document that is there.
        within(node.delete(deleting())).unwrap();
        assert!(within(notes.get("kept")).unwrap().is_none());
        block_on(node.close()).unwrap();
    }

    /// The id a handler puts in a status message is the one the response carries as `x-request-id`: the wrapper's,
    /// through tonic, to the handler. Over a real connection, to a node that never opens a database, since no
    /// served call can be made to fail with a code of the server's own state.
    #[test]
    fn a_status_names_the_request_id_its_response_carries() {
        use persia_proto::v1::persia_service_client::PersiaServiceClient;
        use persia_proto::v1::persia_service_server::PersiaServiceServer;
        use tonic::transport::server::TcpIncoming;
        use tonic::transport::{Endpoint, Server};

        use crate::request_id::{KEY, WithRequestId};

        /// `message` as a request, with the client's id if it sends one.
        fn request<T>(message: T, id: Option<&str>) -> Request<T> {
            let mut request = Request::new(message);
            if let Some(id) = id {
                request.metadata_mut().insert(KEY, id.parse().unwrap());
            }
            request
        }

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // Real connections and a drain with no deadline: the whole test is bounded, so a hang fails it.
        let test = async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let service = WithRequestId::new(PersiaServiceServer::new(Node::opening()));
            let serving = tokio::spawn(Server::builder().serve_with_incoming_shutdown(
                service,
                TcpIncoming::from(listener),
                async move {
                    stopped.await.ok();
                },
            ));
            let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
            let mut client = PersiaServiceClient::new(endpoint.connect().await.unwrap());

            // Every call served before the document calls, with an id the server makes and with one the client
            // sends. The ids of `Delete` and `Get` are asserted over the channel, in `tests/grpc/documents.rs`.
            for id in [None, Some("client-7")] {
                let create = proto::CreateCollectionRequest {
                    schema_json: r#"{"name": "made", "fields": {}}"#.to_owned(),
                };
                let list = proto::ListCollectionsRequest { min_seq: 0 };
                let drop_made = proto::DropCollectionRequest {
                    name: "made".to_owned(),
                };
                let refused = [
                    (
                        "Stats",
                        client
                            .stats(request(proto::StatsRequest {}, id))
                            .await
                            .unwrap_err(),
                    ),
                    (
                        "Commit",
                        client
                            .commit(request(proto::CommitRequest {}, id))
                            .await
                            .unwrap_err(),
                    ),
                    (
                        "CreateCollection",
                        client
                            .create_collection(request(create, id))
                            .await
                            .unwrap_err(),
                    ),
                    (
                        "ListCollections",
                        client
                            .list_collections(request(list, id))
                            .await
                            .unwrap_err(),
                    ),
                    (
                        "DropCollection",
                        client
                            .drop_collection(request(drop_made, id))
                            .await
                            .unwrap_err(),
                    ),
                ];
                for (call, status) in refused {
                    assert_eq!(status.code(), Code::Unavailable, "{call}");
                    assert_eq!(error_code(&status), "PERSIA_CLOSED", "{call}");
                    let carried = status.metadata().get(KEY).unwrap().to_str().unwrap();
                    match id {
                        Some(id) => assert_eq!(carried, id, "{call}"),
                        None => assert_eq!(carried.len(), 32, "{call}: {carried}"),
                    }
                    assert_eq!(
                        status.message(),
                        format!("PERSIA_CLOSED: the server is starting (request id {carried})"),
                        "{call}"
                    );
                }
            }

            drop(client);
            stop.send(()).unwrap();
            serving.await.unwrap().unwrap();
        };
        let limit = std::time::Duration::from_secs(60);
        runtime
            .block_on(async { tokio::time::timeout(limit, test).await })
            .unwrap();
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
        let expected = node
            .with_db(&RequestId::generate(), AsyncDb::block_cache_stats)
            .unwrap()
            .unwrap();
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
            node.with_db(&RequestId::generate(), AsyncDb::committed_seq)
                .unwrap()
                .unwrap()
        );
        block_on(node.close()).unwrap();
    }

    /// The schema of the first create of the race tests, and the one a later create puts under the same name.
    const FIRST: &str = r#"{"name": "raced", "fields": {"title": {"type": "text"}}}"#;
    const SECOND: &str = r#"{"name": "raced", "fields": {"views": {"type": "i64"}}}"#;

    /// Far enough away that the database never commits by its own clock in a test: only a call or the close does.
    const NEVER: std::time::Duration = std::time::Duration::from_hours(24);

    /// The text the database stores for the schema `json`, read on a database of its own through a handle: what
    /// `CreateCollection` must answer for it, taken without the call the handler makes.
    fn stored_text(json: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let db = persia::Db::open(dir.path().join("app.persia")).unwrap();
        let text = db
            .create_collection_json(json)
            .unwrap()
            .schema_json()
            .unwrap();
        db.close().unwrap();
        text
    }

    /// ROADMAP 13.0.23's [T], on the handlers: a `CreateCollection` whose collection is dropped (and, with
    /// `recreated`, created again under the name with another schema) before its answer is built answers `OK`
    /// with the schema its own call stored.
    ///
    /// The order is forced, not raced. The pool has one thread, held by a job; each handler is polled once, which
    /// queues its job behind the held one; then the pool runs them all, and a marker job queued last tells when.
    /// Only then is the first handler polled again: whatever it reads after its job, it reads after the drop and
    /// the second create. A handler that read the schema back through the handle answered `NOT_FOUND` here, or
    /// the other collection's schema.
    fn a_create_answers_its_own_schema_after(recreated: Option<&str>) {
        let first_text = stored_text(FIRST);
        let dir = tempfile::tempdir().unwrap();
        // No background commit: the held job's document stays in the memtable, and the test compares seqs for
        // equality across waits of up to a minute. Only the calls below move the seq, whatever the machine's load.
        let options = OpenOptions::new()
            .async_threads(1)
            .idle_flush(NEVER)
            .commit_interval(NEVER);
        let db = block_on(AsyncDb::open_with(options, dir.path().join("app.persia"))).unwrap();
        let notes =
            block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)).unwrap();
        let node = Node::opening();
        node.ready(db);
        let committed = || {
            node.with_db(&RequestId::generate(), AsyncDb::committed_seq)
                .unwrap()
                .unwrap()
        };
        let before = committed();
        let creating = |schema: &str| {
            Request::new(proto::CreateCollectionRequest {
                schema_json: schema.to_owned(),
            })
        };

        let hold = Hold::start(&notes);
        // A waker that does nothing: these polls only queue the jobs, in this order.
        let mut cx = Context::from_waker(Waker::noop());
        let mut create = node.create_collection(creating(FIRST));
        assert!(create.as_mut().poll(&mut cx).is_pending());
        let mut dropping = node.drop_collection(Request::new(proto::DropCollectionRequest {
            name: "raced".to_owned(),
        }));
        assert!(dropping.as_mut().poll(&mut cx).is_pending());
        let mut again = recreated.map(|schema| node.create_collection(creating(schema)));
        if let Some(again) = &mut again {
            assert!(again.as_mut().poll(&mut cx).is_pending());
        }
        let marker = notes.get("held");
        assert_eq!(committed(), before, "nothing ran behind the held job");

        within(hold.release()).unwrap();
        assert!(within(marker).unwrap().is_some());
        // Every job has run, and the drop and the second create are committed; no handler was polled since.
        let after = committed();
        assert!(after > before, "{before} -> {after}");
        let raced = node
            .with_db(&RequestId::generate(), |db| db.collection("raced"))
            .unwrap();
        match (&raced, recreated) {
            (Ok(raced), Some(schema)) => {
                assert_eq!(raced.schema_json().unwrap(), stored_text(schema));
            }
            (Err(gone), None) => assert_eq!(gone.code(), persia::ErrorCode::NotFound),
            other => panic!("the later calls did not land before the answer: {other:?}"),
        }

        let created = within(create).unwrap().into_inner();
        assert_eq!(created.schema_json, first_text);
        // The seq is read after the job: it includes the commits that landed since.
        assert_eq!(created.manifest_seq, after);
        // The calls ran in the order they were queued: a drop ahead of the create would have found nothing.
        assert_eq!(within(dropping).unwrap().into_inner().manifest_seq, after);
        if let (Some(again), Some(schema)) = (again, recreated) {
            let again = within(again).unwrap().into_inner();
            assert_eq!(again.schema_json, stored_text(schema));
            assert_ne!(again.schema_json, first_text);
            assert_eq!(again.manifest_seq, after);
        }
        block_on(node.close()).unwrap();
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
