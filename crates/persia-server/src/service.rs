//! The service of `persia.proto` over one database (SPEC §12.2; ROADMAP 13.0.4).
//!
//! The database is an [`AsyncDb`] (ADR-0064, amended for ROADMAP 13.0.4): its work runs on the database's own
//! threads, and a handler only queues a job and awaits it, so a call whose client went away drops its future,
//! which skips a queued job; a cancelled `Put` stream may read as ended instead, so the end of a stream writes
//! nothing. No handler uses `spawn_blocking`.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::pin;
use std::sync::{PoisonError, RwLock};

use persia::{AsyncDb, JobFuture, PutBlobOptions};
use persia_proto::v1 as proto;
use persia_proto::v1::persia_service_server::PersiaService;
use tokio::sync::{Semaphore, SemaphorePermit, watch};
use tonic::{Request, Response, Status};

use crate::limits::{self, Limits};
use crate::request_id::RequestId;
use crate::{blobs, status};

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
    /// The write gate (SPEC §12.2 "Load"; ADR-0064, amended for ROADMAP 13.0.5): a write holds one of its permits
    /// from before its job is queued until the job returned, so the server has at most that many writes submitted
    /// at a time. Never closed.
    gate: Semaphore,
    /// The message limits (SPEC §12.2 "Message sizes"): the response limit, which `Get` and `Search` check, and
    /// the blob cap that follows from it. The request limit is the transport's to enforce.
    limits: Limits,
}

/// What the refusal of a `Search` response over the response limit adds to its text: the client's levers on a page's
/// size (SPEC §12.2 "Message sizes").
const SEARCH_LEVERS: &str =
    "; a smaller limit or a projection in the request makes the page shorter";

/// Where the `Put` loop takes the next message of its stream from: tonic's stream in the handler, and a queue that
/// a unit test fills by hand, so the loop's order is tested with no network.
pub(crate) trait Messages {
    /// The next message; `None` once the stream ended; tonic's status for a stream that broke.
    fn next(&mut self) -> impl Future<Output = Result<Option<proto::PutRequest>, Status>> + Send;
}

impl Messages for tonic::Streaming<proto::PutRequest> {
    fn next(&mut self) -> impl Future<Output = Result<Option<proto::PutRequest>, Status>> + Send {
        self.message()
    }
}

impl Node {
    /// A node whose database is not open yet, which submits at most `write_permits` writes at a time, and at least
    /// one: a gate of none would hold every write until the stop. Its message limits are the defaults of SPEC §14
    /// until [`Node::limited`] sets others.
    pub(crate) fn opening(write_permits: usize) -> Self {
        Self {
            phase: RwLock::new(Phase::Opening),
            stopping: watch::Sender::new(false),
            gate: Semaphore::new(write_permits.clamp(1, Semaphore::MAX_PERMITS)),
            limits: Limits::DEFAULT,
        }
    }

    /// The node with these message limits (SPEC §12.2 "Message sizes"), set before it serves.
    pub(crate) fn limited(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The node's message limits: the transport and the request-id service are built from them.
    pub(crate) const fn limits(&self) -> Limits {
        self.limits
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
    /// of its client's next message and against its wait for the write gate, never against a job: a write that
    /// started runs to its end.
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

    /// `f`, which queues a write, on a database that serves: the phase's half of [`Node::write`], which is the one
    /// caller a write has. A stopping node refuses it under the read side of the lock that would queue it, so no
    /// write is queued once [`Node::stop`] has returned. The refusal says only that this call queued nothing: a
    /// write queued before the stop may still be applied during the close.
    fn for_write<T>(&self, id: &RequestId, f: impl FnOnce(&AsyncDb) -> T) -> Result<T, Status> {
        match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(db) => Ok(f(db)),
            Phase::Opening => Err(status::not_serving("starting", id)),
            Phase::Stopping(_) | Phase::Closing => Err(status::not_serving("stopping", id)),
        }
    }

    /// What a write is answered once the stop's signal is set: its phase's refusal, so a node that the stop found
    /// starting still answers that it is starting.
    fn refused_at_the_stop(&self, id: &RequestId) -> Status {
        match self.for_write(id, |_| ()) {
            Err(refused) => refused,
            // The signal without the phase: a `Node::ready` after a stop, an order `serve` never makes.
            Ok(()) => status::not_serving("stopping", id),
        }
    }

    /// A permit of the write gate, or the refusal of a write that was still waiting for one when the stop began.
    /// The permit first: a write that finds one free is answered by its phase, in [`Node::for_write`].
    async fn permit(&self, id: &RequestId) -> Result<SemaphorePermit<'_>, Status> {
        tokio::select! {
            biased;
            permit = self.gate.acquire() => match permit {
                Ok(permit) => Ok(permit),
                // The gate is never closed; a closed one would have no permit to give.
                Err(_) => Err(self.refused_at_the_stop(id)),
            },
            () = self.stopping() => Err(self.refused_at_the_stop(id)),
        }
    }

    /// One write, from the gate to its job's end: every write the server serves goes through here (SPEC §14,
    /// §12.2 "Load"). It takes a permit of the write gate, waiting for one while the server has as many writes
    /// submitted as the gate has permits; then `queue` queues the job, on a database that serves
    /// ([`Node::for_write`]); then the job is awaited, and the permit is given back once it returned.
    ///
    /// The wait for a permit ends when the stop begins, with the stop's refusal and nothing queued. The job is
    /// never raced against anything: a write that was queued is awaited to its end, never dropped, since a job
    /// dropped while it is queued is skipped and the answer would say that it ran.
    ///
    /// A handler that is dropped (its client reset the call) gives its permit back at once, while a job of its
    /// that had started runs on, no longer counted.
    async fn write<T>(
        &self,
        id: &RequestId,
        queue: impl FnOnce(&AsyncDb) -> persia::Result<JobFuture<T>>,
    ) -> Result<T, Status> {
        let _permit = self.permit(id).await?;
        let job = self
            .for_write(id, queue)?
            .map_err(|err| status::from_error(err, id))?;
        job.await.map_err(|err| status::from_error(err, id))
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

    /// The `Put` call over `messages` (ROADMAP 13.0.5; SPEC §12.2): [`Node::put_messages`], and on every status it
    /// returns, tonic's for a stream that broke included, the count of the documents the stream put
    /// (`persia-put-count`). A status keeps its code, its message and its other metadata.
    pub(crate) async fn put_stream<M: Messages>(
        &self,
        id: &RequestId,
        messages: M,
    ) -> Result<proto::PutResponse, Status> {
        let mut put = 0;
        match self.put_messages(id, messages, &mut put).await {
            Ok(manifest_seq) => Ok(proto::PutResponse { manifest_seq }),
            Err(status) => Err(status::with_put_count(status, put)),
        }
    }

    /// The loop of `Put`: the messages of one stream, put in order, one at a time. `put` counts the documents of the
    /// messages put so far: a message is counted once its batch returned, whole, and never before. Returns the
    /// `manifest_seq` of the answer, read after the last batch returned.
    ///
    /// - One message is one `AsyncCollection::put_batch_json` job, through [`Node::write`]; its collection is looked
    ///   up when the message is put, under the lock that queues the job. A message with no documents is refused,
    ///   and so is one with more than [`limits::MAX_PUT_DOCUMENTS`]: both by their count, when the message's turn
    ///   comes, so before the gate, the stop's refusal of a write and the collection's lookup, and after every
    ///   message before it was put and counted (SPEC §12.2).
    /// - A stream has one job at a time: the next batch is queued only once the batch in flight returned. While
    ///   that batch is put or waits its turn, the loop reads ahead ([`Node::put_reading_ahead`]), within the bound
    ///   of [`ReadAhead`]: a client's small frames must not wait unread in the transport, which ends a connection
    ///   that has too many of them (ROADMAP 13.0.37). At the bound the stream is not read, and the transport's flow
    ///   control holds its client.
    /// - The first failure ends the call at once, with the rest of the stream unread or dropped. That holds for
    ///   tonic's own status too (a message that does not decode or is over the request limit, a stream that ends
    ///   inside a message), which passes as it is: after it the decoder would read the refused body as the next
    ///   prefix, so nothing is read after it. A status that was read ahead is returned in its turn: once every
    ///   message read before it was put and counted. The status of a message over the request limit becomes the
    ///   service's own on its way out, with its count (`request_id::rewrite_oversize`).
    /// - The end of the stream writes nothing and asks for no commit: tonic reports a stream that its client
    ///   cancelled as one that ended. An end that was read ahead is acted on in its turn too.
    /// - Once the stop began no further message is read: with nothing waiting the read is raced against the stop's
    ///   signal, the stop first, and the read ahead ends at the signal. A message that was read is refused at the
    ///   gate or by its phase. A job is never raced against the stop: the batch in flight returns and is counted
    ///   before the stream is answered.
    async fn put_messages<M: Messages>(
        &self,
        id: &RequestId,
        mut messages: M,
        put: &mut u64,
    ) -> Result<u64, Status> {
        let mut ahead = ReadAhead::default();
        loop {
            let message = if let Some(message) = ahead.pop() {
                message
            } else if let Some(end) = ahead.end.take() {
                end?;
                break;
            } else {
                let read = tokio::select! {
                    biased;
                    () = self.stopping() => return Err(self.refused_at_the_stop(id)),
                    read = messages.next() => read,
                };
                let Some(message) = read? else { break };
                message
            };
            // Before the message waits at the gate: a stream never holds a batch over the cap while that batch
            // waits its turn (SPEC §12.2; ROADMAP 13.0.12).
            admit_count(&message)?;
            let in_flight = persia_proto::encoded_len(&message);
            let proto::PutRequest {
                collection,
                documents_json,
            } = message;
            let documents = u64::try_from(documents_json.len()).unwrap_or(u64::MAX);
            let job = self.write(id, move |db| {
                db.collection(&collection)
                    .map(|collection| collection.put_batch_json(documents_json))
            });
            self.put_reading_ahead(job, in_flight, &mut messages, &mut ahead)
                .await?;
            *put = put.saturating_add(documents);
        }
        self.manifest_seq(id)
    }

    /// Awaits `job`, the write of a `Put` message of `in_flight` encoded bytes, and reads its stream ahead
    /// meanwhile, into `ahead` and while `ahead` has room (SPEC §12.2 "Load"; ROADMAP 13.0.37).
    ///
    /// The job is polled first and is never dropped: it is awaited to its end whatever the stream does. What is
    /// dropped, when the job returns first, is the read of that round, and a dropped read loses nothing: tonic's
    /// `Streaming::message` is a `poll_fn` over the stream's `poll_next` (read in tonic 0.14.11,
    /// `src/codec/decode.rs`), so every byte it took is in the stream, not in the future. The loop's other read is
    /// dropped the same way when the stop wins its race.
    ///
    /// The stop ends the reading and nothing else: the job goes on, and what was read is refused in its turn.
    async fn put_reading_ahead<M: Messages, T>(
        &self,
        job: impl Future<Output = Result<T, Status>>,
        in_flight: usize,
        messages: &mut M,
        ahead: &mut ReadAhead,
    ) -> Result<T, Status> {
        let mut job = pin!(job);
        while ahead.has_room(in_flight) {
            tokio::select! {
                biased;
                done = &mut job => return done,
                () = self.stopping() => ahead.open = false,
                read = messages.next() => ahead.push(read),
            }
        }
        job.await
    }
}

/// Refuses a `Put` message by the count of its documents (SPEC §12.2): none, or more than
/// [`limits::MAX_PUT_DOCUMENTS`].
fn admit_count(message: &proto::PutRequest) -> Result<(), Status> {
    if message.documents_json.is_empty() {
        return Err(status::invalid("a Put message holds no document"));
    }
    limits::admit_documents(message.documents_json.len())
}

/// What a `Put` stream read ahead of its batch in flight (SPEC §12.2 "Load"; ROADMAP 13.0.37): the messages that
/// wait their turn, in the stream's order, and the read that ended the reading, if one did.
///
/// The bound: the stream is read while the encoded bytes of the message in flight and of the messages waiting are
/// under [`limits::PUT_READ_AHEAD_BYTES`], and the documents of the messages waiting are under
/// [`limits::MAX_PUT_DOCUMENTS`]. So a stream holds the message in flight, messages waiting of less than that many
/// bytes and documents, and the one message whose read reached the bound; a message of the bound's bytes or more
/// in flight has nothing read behind it.
///
/// The count of the messages waiting is bounded too, by the documents: every message read behind one that has no
/// document would be dropped unput, so such a message ends the reading, and each message waiting before it has a
/// document.
struct ReadAhead {
    waiting: VecDeque<proto::PutRequest>,
    /// The encoded bytes of the messages waiting.
    bytes: usize,
    /// The documents of the messages waiting.
    documents: usize,
    /// Whether the stream may be read further. Not after its end or tonic's status, not behind a message that its
    /// count refuses (what follows it is never put), and not once the stop began.
    open: bool,
    /// The read that ended the stream, once made: its end, or tonic's status. Acted on when nothing waits.
    end: Option<Result<(), Status>>,
}

impl Default for ReadAhead {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
            bytes: 0,
            documents: 0,
            open: true,
            end: None,
        }
    }
}

impl ReadAhead {
    /// Whether the stream is read now, behind a message of `in_flight` encoded bytes.
    fn has_room(&self, in_flight: usize) -> bool {
        self.open
            && in_flight.saturating_add(self.bytes) < limits::PUT_READ_AHEAD_BYTES
            && self.documents < limits::MAX_PUT_DOCUMENTS
    }

    /// Takes in one read of the stream.
    fn push(&mut self, read: Result<Option<proto::PutRequest>, Status>) {
        match read {
            Ok(Some(message)) => {
                if admit_count(&message).is_err() {
                    self.open = false;
                }
                // Saturating: a sum that fits no `usize` is over the bound.
                self.bytes = self
                    .bytes
                    .saturating_add(persia_proto::encoded_len(&message));
                self.documents = self.documents.saturating_add(message.documents_json.len());
                self.waiting.push_back(message);
            }
            Ok(None) => {
                self.open = false;
                self.end = Some(Ok(()));
            }
            Err(status) => {
                self.open = false;
                self.end = Some(Err(status));
            }
        }
    }

    /// The message whose turn it is, if one waits.
    fn pop(&mut self) -> Option<proto::PutRequest> {
        let message = self.waiting.pop_front()?;
        self.bytes = self
            .bytes
            .saturating_sub(persia_proto::encoded_len(&message));
        self.documents = self.documents.saturating_sub(message.documents_json.len());
        Some(message)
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
        let (_, schema_json) = self
            .write(&id, |db| Ok(db.create_collection_json_stored(schema_json)))
            .await?;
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
        self.write(&id, |db| Ok(db.drop_collection(name))).await?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::DropCollectionResponse {
            manifest_seq,
        }))
    }

    /// The `Put` stream (ROADMAP 13.0.5; SPEC §12.2): [`Node::put_stream`] over tonic's stream.
    async fn put(
        &self,
        request: Request<tonic::Streaming<proto::PutRequest>>,
    ) -> Result<Response<proto::PutResponse>, Status> {
        let id = RequestId::of(&request);
        let answer = self.put_stream(&id, request.into_inner()).await?;
        Ok(Response::new(answer))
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
        self.write(&id, |db| {
            db.collection(&named.collection)
                .map(|collection| collection.delete(named.id))
        })
        .await?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::DeleteResponse { manifest_seq }))
    }

    /// `AsyncCollection::get_json` (ROADMAP 13.0.5; SPEC §12.2), its text sent unchanged, with no check of the
    /// server's own on the name or the id. The order is the contract's: `min_seq` first, so one above the newest
    /// commit is refused also when the collection does not exist; then the collection, looked up at this call; then
    /// the read; then `manifest_seq`. A document that is not there is an absent field, never an empty text.
    ///
    /// Last, the response's length against the response limit (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12): the
    /// exact length of the encoded response, measured once the text is built. The limit bounds what is sent, not
    /// what the read built (ROADMAP 13.0.35).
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
        let response = proto::GetResponse {
            document_json,
            manifest_seq,
        };
        self.limits
            .admit_response("Get", persia_proto::encoded_len(&response), "")?;
        Ok(Response::new(response))
    }

    /// `AsyncCollection::search_json_text` (ROADMAP 13.0.6; SPEC §12.2), its text sent unchanged, with no check of
    /// the server's own on the name or the request. The order is the contract's, as `Get`'s: `min_seq` first, so one
    /// above the newest commit is refused also when the collection does not exist or the request is not one; then
    /// the collection, looked up at this call; then the search, whose request JSON is read and whose response is
    /// written on the database's thread, never on the runtime's; then `manifest_seq`; last, the response's length
    /// against the response limit, as `Get` checks it, with the client's levers in the refusal (SPEC §12.2 "Message
    /// sizes"; ROADMAP 13.0.12).
    ///
    /// A client that went away drops this future, and with it the job's: a search still queued never runs, and one
    /// that started has its token set (ADR-0064 item 13). A search is a read: a stopping node serves it (SPEC §14).
    async fn search(
        &self,
        request: Request<proto::SearchRequest>,
    ) -> Result<Response<proto::SearchResponse>, Status> {
        let id = RequestId::of(&request);
        let asked = request.into_inner();
        self.at_least(asked.min_seq, &id)?;
        let job = self
            .with_db(&id, |db| {
                db.collection(&asked.collection)
                    .map(|collection| collection.search_json_text(asked.request_json))
            })?
            .map_err(|err| status::from_error(err, &id))?;
        let response_json = job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        let response = proto::SearchResponse {
            response_json,
            manifest_seq,
        };
        self.limits.admit_response(
            "Search",
            persia_proto::encoded_len(&response),
            SEARCH_LEVERS,
        )?;
        Ok(Response::new(response))
    }

    /// `AsyncDb::put_blob` of the message's bytes (ROADMAP 13.0.7; SPEC §12.2). The order is the contract's. The
    /// request's own faults come first, before anything waits or is queued: data over the blob cap
    /// ([`Limits::blob_cap`]), an `expected_blob_id` that is not an id, more `user_meta` entries than a blob may have,
    /// a `user_meta` key given twice ([`blobs::user_meta`]). Then the write gate and the stop, as for every write
    /// ([`Node::write`]), so data over the cap is a limit also on a stopping node. Then the store's checks, on the
    /// database's thread: the `mime`, the lengths of the keys and values of `user_meta`, and the expected id against
    /// the bytes; a blob refused there is not stored. `manifest_seq` is read last, and a blob does not move it.
    ///
    /// An empty `mime` sets no option, so the blob gets the embedded default: the builder would store the empty
    /// text, which the store refuses. The answer is given once the blob is durable (SPEC §9.3), with no commit. It
    /// echoes the expected id only when it gave one to the store, which checked it (SPEC §12.2 "Evolution").
    ///
    /// A handler dropped after its job started lets the upload run to its end (ADR-0064, the blob amendment): the
    /// blob is stored, and no document names it.
    async fn put_blob(
        &self,
        request: Request<proto::PutBlobRequest>,
    ) -> Result<Response<proto::PutBlobResponse>, Status> {
        let id = RequestId::of(&request);
        let proto::PutBlobRequest {
            data,
            mime,
            user_meta,
            expected_blob_id,
        } = request.into_inner();
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        self.limits
            .admit_blob("blob data", "PutBlob", size, Some(data.len()))?;
        let expected = expected_blob_id
            .as_deref()
            .map(|text| blobs::blob_id("expected_blob_id", text))
            .transpose()?;
        let mut options = PutBlobOptions::new();
        for (key, value) in blobs::user_meta(user_meta)? {
            options = options.user_meta(key, value);
        }
        if !mime.is_empty() {
            options = options.mime(mime);
        }
        if let Some(expected) = expected {
            options = options.expected_id(expected);
        }
        let stored = self
            .write(&id, |db| Ok(db.put_blob(io::Cursor::new(data), options)))
            .await?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::PutBlobResponse {
            blob_ref: Some(blobs::to_proto(&stored)),
            manifest_seq,
            expected_blob_id: expected.map(|checked| checked.to_string()),
        }))
    }

    /// `AsyncDb::get_blob_range` of the whole blob (ROADMAP 13.0.7; SPEC §12.2). The order is the contract's:
    /// `min_seq` first, as for `Get`, so one above the newest commit is refused also when the reference is absent
    /// or broken; then an absent reference; then the reference's own form and values ([`blobs::from_proto`]); then
    /// the blob cap, on the `size` the reference gives, before anything is queued, so also for a blob the database
    /// does not hold; then the read of `0..size`; `manifest_seq` last.
    ///
    /// The size is the caller's value, and it cannot make the server read more than the cap: the read checks the
    /// reference against the stored blob before it reserves or reads anything (SPEC §9.6), so a `size` that is not
    /// the stored one is refused there. A read takes no permit of the write gate, and a stopping node serves it.
    async fn get_blob(
        &self,
        request: Request<proto::GetBlobRequest>,
    ) -> Result<Response<proto::GetBlobResponse>, Status> {
        let id = RequestId::of(&request);
        let proto::GetBlobRequest { blob_ref, min_seq } = request.into_inner();
        self.at_least(min_seq, &id)?;
        let Some(given) = blob_ref else {
            return Err(status::invalid("a GetBlob request holds no blob_ref"));
        };
        let blob_ref = blobs::from_proto(given, &id)?;
        let size = blob_ref.size();
        // Compared as a length of this target: a size that does not fit one is over any cap. The cap is how this
        // call keeps the response limit: an answer whose data is within it is within the limit (SPEC §12.2).
        self.limits
            .admit_blob("a blob", "GetBlob", size, usize::try_from(size).ok())?;
        let job = self.with_db(&id, |db| db.get_blob_range(blob_ref, 0..size))?;
        let data = job.await.map_err(|err| status::from_error(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::GetBlobResponse { data, manifest_seq }))
    }

    async fn commit(
        &self,
        request: Request<proto::CommitRequest>,
    ) -> Result<Response<proto::CommitResponse>, Status> {
        let id = RequestId::of(&request);
        self.write(&id, |db| Ok(db.commit())).await?;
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

    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};

    use persia::{BlobRef, Document, OpenOptions};
    use tonic::Code;

    use super::*;
    use crate::test_hold::{Hold, within};

    /// The write gate of the tests that are not about its size: three permits, as many as writes any of them has
    /// in flight at once, and more than one, so that the gate is not what orders two writes.
    const GATE: usize = 3;

    /// One message of a `Put` stream: documents with these ids and no fields, for `collection`.
    fn message(collection: &str, ids: &[&str]) -> proto::PutRequest {
        proto::PutRequest {
            collection: collection.to_owned(),
            documents_json: ids
                .iter()
                .map(|id| format!(r#"{{"id": "{id}"}}"#))
                .collect(),
        }
    }

    /// What a [`Queue`] holds: the messages not read yet, and what the stream does after them: it breaks with
    /// `broken`, as tonic's stream does with its own status, or it ends, or neither.
    #[derive(Default)]
    struct Queued {
        messages: VecDeque<proto::PutRequest>,
        broken: Option<Status>,
        ended: bool,
        /// Whether the handler was given the stream's last read: its status, or its end.
        finished: bool,
    }

    /// A `Put` stream that a test hands over by hand, in place of tonic's: the source of the `Put` loop. A stream
    /// that holds no message and has not ended is pending and wakes nobody: a test polls its handler by hand, or
    /// waits for what does wake it (a job, the stop).
    #[derive(Clone, Default)]
    struct Queue(Arc<Mutex<Queued>>);

    impl Queue {
        /// A stream of `messages` that then ends.
        fn ended(messages: impl IntoIterator<Item = proto::PutRequest>) -> Self {
            let stream = Self::open(messages);
            stream.0.lock().unwrap().ended = true;
            stream
        }

        /// A stream of `messages` that then breaks with `status`, and ends after it as tonic's does.
        fn broken(messages: impl IntoIterator<Item = proto::PutRequest>, status: Status) -> Self {
            let stream = Self::ended(messages);
            stream.0.lock().unwrap().broken = Some(status);
            stream
        }

        /// A stream of `messages` whose client then neither sends nor ends.
        fn open(messages: impl IntoIterator<Item = proto::PutRequest>) -> Self {
            let stream = Self::default();
            stream.0.lock().unwrap().messages.extend(messages);
            stream
        }

        /// One more message, as a client that sends it now.
        fn send(&self, message: proto::PutRequest) {
            self.0.lock().unwrap().messages.push_back(message);
        }

        /// How many messages the handler has not asked for yet.
        fn unread(&self) -> usize {
            self.0.lock().unwrap().messages.len()
        }

        /// Whether the handler has read the stream to its last read: its status, or its end.
        fn finished(&self) -> bool {
            self.0.lock().unwrap().finished
        }
    }

    impl Messages for Queue {
        fn next(
            &mut self,
        ) -> impl Future<Output = Result<Option<proto::PutRequest>, Status>> + Send {
            let stream = Arc::clone(&self.0);
            std::future::poll_fn(move |_| {
                let mut queued = stream.lock().unwrap();
                if let Some(message) = queued.messages.pop_front() {
                    return Poll::Ready(Ok(Some(message)));
                }
                if let Some(status) = queued.broken.take() {
                    queued.finished = true;
                    return Poll::Ready(Err(status));
                }
                if queued.ended {
                    queued.finished = true;
                    return Poll::Ready(Ok(None));
                }
                Poll::Pending
            })
        }
    }

    /// The `persia-put-count` of a status, if it carries one.
    fn put_count(status: &Status) -> Option<&str> {
        status
            .metadata()
            .get(status::PUT_COUNT_KEY)
            .map(|count| count.to_str().unwrap())
    }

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

    /// A search request that does not relax and matches every document: no `q`.
    const EVERY_DOCUMENT: &str = r#"{"relax": false}"#;

    /// A `Search` of every document of `collection`.
    fn searching(collection: &str) -> Request<proto::SearchRequest> {
        Request::new(proto::SearchRequest {
            collection: collection.to_owned(),
            request_json: EVERY_DOCUMENT.to_owned(),
            min_seq: 0,
        })
    }

    /// The bytes of the blob the test of the stopping node has, which `GetBlob` reads, and of the one `PutBlob`
    /// sends, which no node of these tests has before the call.
    const KEPT_BLOB: &[u8] = b"a blob the database holds";
    const SENT_BLOB: &[u8] = b"a blob a PutBlob sends";

    /// The reference the embedded API gives `bytes` with the default options, taken on a database of its own: what
    /// a `PutBlob` of those bytes answers, and what a `GetBlob` of them is asked with, without the calls under test.
    fn reference_of(bytes: &[u8]) -> BlobRef {
        let dir = tempfile::tempdir().unwrap();
        let db = persia::Db::open(dir.path().join("app.persia")).unwrap();
        let stored = db.put_blob(bytes, &PutBlobOptions::new()).unwrap();
        db.close().unwrap();
        stored
    }

    /// A `PutBlob` of `bytes` with nothing else set.
    fn putting_blob(bytes: &[u8]) -> Request<proto::PutBlobRequest> {
        Request::new(proto::PutBlobRequest {
            data: bytes.to_vec(),
            ..proto::PutBlobRequest::default()
        })
    }

    /// A `GetBlob` of the blob `bytes` are, by the reference [`reference_of`] gives them.
    fn getting_blob(bytes: &[u8]) -> Request<proto::GetBlobRequest> {
        Request::new(proto::GetBlobRequest {
            blob_ref: Some(blobs::to_proto(&reference_of(bytes))),
            min_seq: 0,
        })
    }

    /// What each served call answers: its `manifest_seq`, or its status. `Delete` and `Get` name the document
    /// `unflushed` of the collection `kept`, which the test of the stopping node has, `Search` is a plain search of
    /// every document of that collection, `Put` is a stream of one message, the document `streamed` for it,
    /// `GetBlob` reads the blob [`KEPT_BLOB`], which that test has too, and `PutBlob` sends [`SENT_BLOB`].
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
                "Search",
                block_on(node.search(searching("kept")))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "Put",
                block_on(node.put_stream(
                    &RequestId::generate(),
                    Queue::ended([message("kept", &["streamed"])]),
                ))
                .map(|answer| answer.manifest_seq),
            ),
            (
                "GetBlob",
                block_on(node.get_blob(getting_blob(KEPT_BLOB)))
                    .map(|answer| answer.into_inner().manifest_seq),
            ),
            (
                "PutBlob",
                block_on(node.put_blob(putting_blob(SENT_BLOB)))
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

    /// `refused` says that the node is `doing` ("starting" or "stopping"): `UNAVAILABLE` as `PERSIA_CLOSED`.
    #[track_caller]
    fn assert_closed(call: &str, refused: &Status, doing: &str) {
        assert_eq!(refused.code(), Code::Unavailable, "{call}");
        assert_eq!(error_code(refused), "PERSIA_CLOSED", "{call}");
        let text = format!("PERSIA_CLOSED: the server is {doing} (request id ");
        assert!(refused.message().starts_with(&text), "{call}: {refused:?}");
    }

    /// `refused` is the refusal of a node that is `doing` ("starting" or "stopping") to a call that did nothing:
    /// a `Put` carries the count of a stream that put nothing, and no other call carries a count.
    #[track_caller]
    fn assert_not_serving(call: &str, refused: &Status, doing: &str) {
        assert_closed(call, refused, doing);
        let count = (call == "Put").then_some("0");
        assert_eq!(put_count(refused), count, "{call}: {refused:?}");
    }

    #[test]
    fn a_node_serves_only_while_its_database_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let node = Node::opening(GATE);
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
        // A blob to read: the reference a database of its own gives the same bytes names it here too.
        let held = block_on(db.put_blob(KEPT_BLOB, PutBlobOptions::new())).unwrap();
        assert_eq!(held, reference_of(KEPT_BLOB));
        let before = db.committed_seq().unwrap();
        let node = Node::opening(GATE);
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
                    "Commit" | "CreateCollection" | "DropCollection" | "Delete" | "Put"
                    | "PutBlob" => {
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
            // A `Search` is a read (ROADMAP 13.0.6): it is answered, finds that document, and its text is the one
            // the embedded handle writes for the same search, with no write between the two.
            let mut search = searching("kept");
            search.get_mut().min_seq = before;
            let found = block_on(node.search(search)).unwrap().into_inner();
            let embedded = block_on(kept.search_json(EVERY_DOCUMENT)).unwrap();
            let hits: Vec<&str> = embedded.hits.iter().map(|hit| hit.document.id()).collect();
            assert_eq!(hits, ["unflushed"]);
            assert_eq!(found.response_json, embedded.to_json().unwrap());
            assert_eq!(found.manifest_seq, before);
            // A `GetBlob` is a read (ROADMAP 13.0.7): it is answered with the blob's bytes, the ones the database's
            // own handle reads for the same reference.
            let mut blob = getting_blob(KEPT_BLOB);
            blob.get_mut().min_seq = before;
            let read = block_on(node.get_blob(blob)).unwrap().into_inner();
            assert_eq!(read.data, KEPT_BLOB);
            let whole = 0..held.size();
            let embedded = node
                .with_db(&RequestId::generate(), |db| {
                    db.get_blob_range(held.clone(), whole)
                })
                .unwrap();
            assert_eq!(read.data, block_on(embedded).unwrap());
            assert_eq!(read.manifest_seq, before);
            node.stop();
        }

        block_on(node.close()).unwrap();
        // The file holds nothing the refused create named, still has what the refused drop named and the document
        // the refused delete named, has no document of the refused `Put`, and the put that no call committed is in
        // the close's final commit.
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["kept"]);
        assert!(db.committed_seq().unwrap() > before);
        let kept = db.collection("kept").unwrap();
        assert!(kept.get("unflushed").unwrap().is_some());
        assert!(kept.get("streamed").unwrap().is_none());
        // Nor the blob of the refused `PutBlob`; the blob put before the stop is read whole.
        let refused = reference_of(SENT_BLOB);
        let not_stored = db.get_blob_range(&refused, 0..refused.size()).unwrap_err();
        assert_eq!(
            not_stored.code(),
            persia::ErrorCode::NotFound,
            "{not_stored}"
        );
        assert_eq!(db.get_blob_range(&held, 0..held.size()).unwrap(), KEPT_BLOB);
        db.close().unwrap();
    }

    /// `stop` turns only a node that serves. A node that is starting or closing keeps its phase, which its answers
    /// show (a stopping node would answer the reads), and only the signal is set; the close sets it too.
    #[test]
    fn a_stop_changes_no_other_phase() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");

        let starting = Node::opening(GATE);
        assert!(!is_stopping(&starting));
        starting.stop();
        assert!(is_stopping(&starting));
        for (call, refused) in refusals(&starting) {
            assert_not_serving(call, &refused, "starting");
        }

        let closing = Node::opening(GATE);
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
        let node = Node::opening(GATE);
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

    /// What the block cache has served so far, hits and misses together: any read of a segment's blocks moves it.
    fn cache_reads(node: &Node) -> u64 {
        let cache = node
            .with_db(&RequestId::generate(), AsyncDb::block_cache_stats)
            .unwrap()
            .unwrap();
        cache.hits + cache.misses
    }

    /// A `Search` awaits its job (ROADMAP 13.0.6; SPEC §12.2): a call whose client went away while its search was
    /// still queued runs no search. The handler's future is dropped, its job's future with it, and a queued job
    /// whose future is dropped is skipped (ADR-0064 item 13).
    ///
    /// The order is forced, not raced: the pool's one thread is held, the handler is polled once, which queues its
    /// job behind the held one, and it is dropped while the job is still queued. A marker job queued behind it
    /// tells when the pool is past the search's place.
    ///
    /// What shows that the search did not run is the block cache: its hits plus its misses, which a search of a
    /// segment moves and nothing else here does. The documents are committed, since the cache is the segments' and
    /// a search of the memtable alone reads none of it; the node commits and merges nothing by itself; the held job
    /// (a put with a blob) and the marker (a refresh, which a read-write database answers at once) read no segment,
    /// which the test checks first; and the same search, awaited, moves the counters: the control.
    ///
    /// Not shown here: that a search which has *started* stops when its client goes away. That needs the pool's
    /// test hook, which the server does not turn on; it is `persia`'s test (`tests/async_calls.rs`).
    #[test]
    fn a_search_dropped_before_its_job_starts_never_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        for id in ["a", "b", "c"] {
            block_on(notes.put(Document::new(id))).unwrap();
        }
        block_on(node.commit(Request::new(proto::CommitRequest {}))).unwrap();
        let marker = || {
            node.with_db(&RequestId::generate(), AsyncDb::refresh)
                .unwrap()
        };
        let mut cx = Context::from_waker(Waker::noop());
        let before = cache_reads(&node);

        // The scaffolding alone, with no search: it reads nothing through the cache.
        let hold = Hold::start(&notes);
        let passed = marker();
        within(hold.release()).unwrap();
        within(passed).unwrap();
        assert_eq!(
            cache_reads(&node),
            before,
            "the held job or the marker read a segment: the counters prove nothing"
        );

        // The same, with a search queued behind the held job and dropped there.
        let hold = Hold::start(&notes);
        let mut search = node.search(searching("notes"));
        assert!(
            search.as_mut().poll(&mut cx).is_pending(),
            "the handler awaits its job"
        );
        drop(search);
        let passed = marker();
        within(hold.release()).unwrap();
        within(passed).unwrap();
        assert_eq!(cache_reads(&node), before, "the dropped search ran");

        // The control: the same search, awaited to its end, reads the segment.
        let found = within(node.search(searching("notes")))
            .unwrap()
            .into_inner();
        let after = cache_reads(&node);
        assert!(
            after > before,
            "a search that ran moves the counters: {before} -> {after}"
        );
        let embedded = block_on(notes.search_json(EVERY_DOCUMENT)).unwrap();
        assert_eq!(
            embedded.hits.len(),
            4,
            "a, b, c and the held job's document"
        );
        assert_eq!(found.response_json, embedded.to_json().unwrap());
        block_on(node.close()).unwrap();
    }

    /// SPEC §14 and §12.2 "Errors", on the handlers (ROADMAP 13.0.6): a stopping node queues a `Search`, as it
    /// serves any read, and a search whose job is still queued when the database closes is answered
    /// `PERSIA_CLOSED`; so is one that reaches the node once it is closing. Nothing in the stop cancels a search.
    ///
    /// The order is forced, not raced: the pool's one thread is held, the handler is polled once, which queues its
    /// job behind the held one, and the close is polled once, which closes the pool while the held job still runs.
    #[test]
    fn a_search_still_queued_at_the_close_reads_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = node_with_one_thread(&path);
        block_on(notes.put(Document::new("a"))).unwrap();

        let hold = Hold::start(&notes);
        let mut cx = Context::from_waker(Waker::noop());
        // After the stop began: a write would be refused here, a read is queued.
        node.stop();
        let mut search = node.search(searching("notes"));
        assert!(
            search.as_mut().poll(&mut cx).is_pending(),
            "a stopping node queues a search"
        );
        let mut close = std::pin::pin!(node.close());
        assert!(
            close.as_mut().poll(&mut cx).is_pending(),
            "the close waits for the job that is running"
        );

        // Answered while the held job still runs: the close refused the queued search, it did not run it.
        let refused = within(search).unwrap_err();
        assert_eq!(refused.code(), Code::Unavailable, "{refused:?}");
        assert_eq!(error_code(&refused), "PERSIA_CLOSED", "{refused:?}");
        // A search that reaches the node now finds no database to queue on.
        let late = block_on(node.search(searching("notes"))).unwrap_err();
        assert_not_serving("Search", &late, "stopping");

        let put = hold.release();
        within(close).unwrap();
        within(put).unwrap();
        let db = persia::Db::open(&path).unwrap();
        let notes = db.collection("notes").unwrap();
        assert!(notes.get("a").unwrap().is_some() && notes.get("held").unwrap().is_some());
        db.close().unwrap();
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
            let node = PersiaServiceServer::new(Node::opening(GATE));
            let service = WithRequestId::new(node, Limits::DEFAULT);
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
        let node = Node::opening(GATE);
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
        let node = Node::opening(GATE);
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

    /// ROADMAP 13.0.5 and 13.0.37, on the `Put` loop (SPEC §12.2): a stream has one batch in flight, the next is
    /// queued only once that batch returned, and the answer is given only after the last batch returned. The
    /// stream is read meanwhile: small messages, and the end behind them, are read while the first batch is held.
    ///
    /// The order is forced, not raced: the pool's one thread is held, and the handler is polled by hand over a
    /// queue. The gate has three permits, so it is not the gate that holds the second batch back.
    #[test]
    fn a_put_stream_reads_ahead_of_its_batch_and_queues_one_batch_at_a_time() {
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        // Five messages: all are read while the first is put, and none of the four is queued.
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        assert!(node.gate.available_permits() >= 2);
        let hold = Hold::start(&notes);
        let stream = Queue::ended(["d1", "d2", "d3", "d4", "d5"].map(|d| message("notes", &[d])));
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!(stream.unread(), 0, "the stream is read while a batch waits");
        assert!(stream.finished(), "and its end behind the messages");
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "answered at the end that was read ahead, before the batches returned"
        );
        // Queued behind the first batch. Each later batch is queued only once the one before it returned, so
        // behind these deletes: a handler that had queued the batches it read would lose the documents to them.
        let deletes = ["d2", "d3", "d4", "d5"].map(|document| notes.delete(document));
        within(hold.release()).unwrap();
        let answer = within(put).unwrap();
        for delete in deletes {
            within(delete).unwrap();
        }
        for document in ["d1", "d2", "d3", "d4", "d5"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        // Read last, and the call asked for no commit: the seq is the one a read finds now.
        let committed = node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap();
        assert_eq!(answer.manifest_seq, committed);
        block_on(node.close()).unwrap();

        // One message: the answer waits for its batch, which is queued behind the held job.
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let hold = Hold::start(&notes);
        let stream = Queue::ended([message("notes", &["d1"])]);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!(stream.unread(), 0, "the batch is queued");
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "answered before the last batch returned"
        );
        within(hold.release()).unwrap();
        within(put).unwrap();
        assert!(within(notes.get("d1")).unwrap().is_some());
        block_on(node.close()).unwrap();
    }

    /// One message of a `Put` stream for `notes` whose encoding is exactly `bytes` long: one document, `id`, its
    /// text padded with spaces, which JSON allows.
    fn message_of_bytes(id: &str, bytes: usize) -> proto::PutRequest {
        let padded = |pad: usize| proto::PutRequest {
            collection: "notes".to_owned(),
            documents_json: vec![format!(r#"{{"id": "{id}"{}}}"#, " ".repeat(pad))],
        };
        // The length's own varint grows with the pad, so the pad is found, not computed.
        let bare = persia_proto::encoded_len(&padded(0));
        let message = (bytes.saturating_sub(bare + 4)..=bytes)
            .map(padded)
            .find(|message| persia_proto::encoded_len(message) == bytes);
        message.unwrap_or_else(|| panic!("no message of {bytes} bytes"))
    }

    /// How many messages of `stream` the `Put` loop leaves unread while its first batch is held, and whether it
    /// read the stream's end. Then the batch is released, and the whole stream is put: the bound holds a read back,
    /// it refuses nothing.
    fn unread_behind_a_held_batch(stream: Vec<proto::PutRequest>) -> (usize, bool) {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());
        let hold = Hold::start(&notes);
        let stream = Queue::ended(stream);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        let unread = (stream.unread(), stream.finished());
        // A later poll reads no further: the bound is the same while the same batch is in flight.
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!((stream.unread(), stream.finished()), unread);
        within(hold.release()).unwrap();
        within(put).unwrap();
        assert!(stream.finished());
        block_on(node.close()).unwrap();
        unread
    }

    /// ROADMAP 13.0.37 (SPEC §12.2 "Load"): the stream is read ahead while the encoded bytes of the message in
    /// flight and of the messages waiting are under 1 MiB (1 048 576). At exactly 1 MiB it is not read; one byte
    /// under, one more message is read, the one that reaches the bound. A message of 1 MiB in flight has nothing
    /// read behind it.
    #[test]
    fn a_put_stream_is_read_ahead_while_under_1_mib_is_held() {
        const MIB: usize = 1_048_576;
        assert_eq!(limits::PUT_READ_AHEAD_BYTES, MIB);
        let small = |id: &str| message("notes", &[id]);
        // (the bytes of the first message, of the second), and how many of the four messages stay unread.
        let cases = [
            // In flight alone is at the bound: nothing is read ahead.
            (MIB, 100, 3),
            (MIB + 1, 100, 3),
            // One byte under: the second message is read, and with it the bound is reached.
            (MIB - 1, 100, 2),
            // In flight and waiting together, at the bound and one byte under it.
            (100, MIB - 100, 2),
            (100, MIB - 101, 1),
        ];
        for (first, second, unread) in cases {
            let stream = vec![
                message_of_bytes("a", first),
                message_of_bytes("b", second),
                small("c"),
                small("d"),
            ];
            assert_eq!(persia_proto::encoded_len(&stream[0]), first);
            assert_eq!(persia_proto::encoded_len(&stream[1]), second);
            assert_eq!(
                unread_behind_a_held_batch(stream),
                (unread, false),
                "{first} bytes in flight, then {second}"
            );
        }
    }

    /// ROADMAP 13.0.37 (SPEC §12.2 "Load"): the stream is read ahead while the documents of the messages waiting
    /// are under 10 000. At exactly 10 000 it is not read; at 9 999, one more message is read. The documents of
    /// the message in flight do not count.
    #[test]
    fn a_put_stream_is_read_ahead_while_under_10_000_documents_wait() {
        let small = |id: &str| message("notes", &[id]);
        let stream = |first: usize, second: usize| {
            vec![
                message_of("notes", first),
                message_of("notes", second),
                small("c"),
                small("d"),
            ]
        };
        assert_eq!(
            unread_behind_a_held_batch(stream(1, 10_000)),
            (2, false),
            "10 000 documents wait"
        );
        assert_eq!(
            unread_behind_a_held_batch(stream(1, 9_999)),
            (1, false),
            "9 999 documents wait, then 10 000"
        );
        assert_eq!(
            unread_behind_a_held_batch(stream(10_000, 9_997)),
            (0, true),
            "10 000 documents in flight, 9 997 and then 9 999 waiting, then the end"
        );
    }

    /// ROADMAP 13.0.37 (SPEC §12.2): a status of tonic's that was read ahead is returned in its turn, once every
    /// message read before it was put, with their count.
    #[test]
    fn a_broken_put_stream_read_ahead_is_answered_after_the_messages_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        let hold = Hold::start(&notes);
        let stream = Queue::broken(
            [message("notes", &["a"]), message("notes", &["b", "c"])],
            Status::internal("the stream broke"),
        );
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert!(stream.finished(), "the status was read ahead");
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "answered with the status before the messages read before it were put"
        );
        within(hold.release()).unwrap();
        let broke = within(put).unwrap_err();
        assert_eq!(broke.code(), Code::Internal, "{broke:?}");
        assert_eq!(broke.message(), "the stream broke");
        assert_eq!(put_count(&broke), Some("3"), "{broke:?}");
        for document in ["a", "b", "c"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        block_on(node.close()).unwrap();
    }

    /// ROADMAP 13.0.37 (SPEC §12.2 "A message"): a message with no document that was read ahead is refused when
    /// its turn comes, after the messages before it were put, with their count; nothing is read behind it.
    #[test]
    fn a_put_message_with_no_document_read_ahead_is_refused_in_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        let hold = Hold::start(&notes);
        let stream = Queue::ended([
            message("notes", &["a"]),
            message("notes", &["b", "c"]),
            message("notes", &[]),
            message("notes", &["after"]),
        ]);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!(stream.unread(), 1, "nothing is read behind the refused one");
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "refused before the messages read before it were put"
        );
        within(hold.release()).unwrap();
        let refused = within(put).unwrap_err();
        assert_fault(
            "no document",
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            "a Put message holds no document",
        );
        assert_eq!(put_count(&refused), Some("3"), "{refused:?}");
        assert_eq!(stream.unread(), 1);
        for document in ["a", "b", "c"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        assert!(within(notes.get("after")).unwrap().is_none());
        block_on(node.close()).unwrap();
    }

    /// SPEC §12.2 "The stop" and §14, on the `Put` loop: a stream whose client neither sends nor ends is answered
    /// when the stop begins, `PERSIA_CLOSED` with the count of what it put.
    #[test]
    fn the_stop_ends_a_put_stream_between_two_messages() {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        let stream = Queue::open([message("notes", &["a"])]);
        let mut put = pin!(node.put_stream(&id, stream));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        // One thread: this read ran behind the batch, which has returned by now.
        assert!(within(notes.get("a")).unwrap().is_some());
        // The handler counts the batch and waits for its client, which never sends.
        assert!(put.as_mut().poll(&mut cx).is_pending());

        node.stop();
        let refused = within(put).unwrap_err();
        assert_closed("Put", &refused, "stopping");
        assert_eq!(put_count(&refused), Some("1"), "{refused:?}");
        block_on(node.close()).unwrap();
    }

    /// SPEC §12.2 "The stop" (ROADMAP 13.0.37): once the stop began the stream is not read, also while a batch is
    /// in flight. That batch returns and is counted; a message that was read ahead before the stop is refused in
    /// its turn and is not applied.
    #[test]
    fn the_stop_ends_the_read_ahead_and_refuses_what_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = node_with_one_thread(&path);
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        let hold = Hold::start(&notes);
        let stream = Queue::open([message("notes", &["a", "b"])]);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        stream.send(message("notes", &["ahead"]));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!(stream.unread(), 0, "read ahead, before the stop");

        node.stop();
        stream.send(message("notes", &["late"]));
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "the stop cut a job that was queued"
        );
        assert_eq!(stream.unread(), 1, "read after the stop began");
        within(hold.release()).unwrap();
        let refused = within(put).unwrap_err();
        assert_closed("Put", &refused, "stopping");
        assert_eq!(
            put_count(&refused),
            Some("2"),
            "the batch in flight is counted: {refused:?}"
        );
        assert_eq!(stream.unread(), 1);
        block_on(node.close()).unwrap();
        let db = persia::Db::open(&path).unwrap();
        let found = db.collection("notes").unwrap();
        for document in ["a", "b"] {
            assert!(found.get(document).unwrap().is_some(), "{document}");
        }
        for document in ["ahead", "late"] {
            assert!(found.get(document).unwrap().is_none(), "{document}");
        }
        db.close().unwrap();
    }

    /// A gate of `PERMITS` over a database with one pool thread, no background commit, the collections `notes` and
    /// `dropped`, and in `notes` the documents `unflushed` and `deleted`, put and not committed: something for a
    /// `Commit` to commit, and something for a `Delete` to delete.
    const PERMITS: usize = 2;

    fn gated_node(path: &std::path::Path) -> (Node, persia::AsyncCollection) {
        let options = OpenOptions::new()
            .async_threads(1)
            .idle_flush(NEVER)
            .commit_interval(NEVER);
        let db = block_on(AsyncDb::open_with(options, path)).unwrap();
        let notes =
            block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)).unwrap();
        block_on(db.create_collection_json(r#"{"name": "dropped", "fields": {}}"#)).unwrap();
        for id in ["unflushed", "deleted"] {
            block_on(notes.put(Document::new(id))).unwrap();
        }
        let node = Node::opening(PERMITS);
        node.ready(db);
        (node, notes)
    }

    /// A `DropCollection` of the collection `dropped`, and a `Delete` of the document `deleted` of `notes`.
    fn dropping_dropped() -> Request<proto::DropCollectionRequest> {
        Request::new(proto::DropCollectionRequest {
            name: "dropped".to_owned(),
        })
    }

    fn deleting_deleted() -> Request<proto::DeleteRequest> {
        Request::new(proto::DeleteRequest {
            collection: "notes".to_owned(),
            id: "deleted".to_owned(),
        })
    }

    /// SPEC §12.2 "Load" (ROADMAP 13.0.5): every write takes a permit of the gate before it queues its job, and a
    /// read takes none. Permits and effects only: the server cannot count queued jobs.
    ///
    /// The order is forced, not raced. The test holds every permit and polls one handler of each write once. A
    /// write that skipped the gate queued its job at that poll, so a marker job queued afterwards, on a pool of one
    /// thread, has run behind it: once the marker returned, the write shows.
    #[test]
    fn every_write_takes_the_gate_and_a_read_takes_none() {
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = gated_node(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let committed = || node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap();
        let names = || {
            node.with_db(&id, AsyncDb::collection_names)
                .unwrap()
                .unwrap()
        };
        let before = committed();
        assert_eq!(names(), ["dropped", "notes"]);

        let held = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        assert_eq!(node.gate.available_permits(), 0);

        let mut cx = Context::from_waker(Waker::noop());
        let mut commit = node.commit(Request::new(proto::CommitRequest {}));
        let mut create = node.create_collection(creating_made());
        let mut dropping = node.drop_collection(dropping_dropped());
        let mut delete = node.delete(deleting_deleted());
        let mut put = pin!(node.put_stream(&id, Queue::ended([message("notes", &["streamed"])])));
        let mut put_blob = node.put_blob(putting_blob(SENT_BLOB));
        // In this order: the gate serves its waiters in the order they came.
        assert!(commit.as_mut().poll(&mut cx).is_pending(), "Commit");
        assert!(
            create.as_mut().poll(&mut cx).is_pending(),
            "CreateCollection"
        );
        assert!(
            dropping.as_mut().poll(&mut cx).is_pending(),
            "DropCollection"
        );
        assert!(delete.as_mut().poll(&mut cx).is_pending(), "Delete");
        assert!(put.as_mut().poll(&mut cx).is_pending(), "Put");
        assert!(put_blob.as_mut().poll(&mut cx).is_pending(), "PutBlob");

        // The marker, behind whatever a handler queued. None of the six writes is applied.
        assert!(within(notes.get("unflushed")).unwrap().is_some());
        assert_eq!(committed(), before, "a Commit, a create or a drop ran");
        assert_eq!(names(), ["dropped", "notes"]);
        assert!(within(notes.get("deleted")).unwrap().is_some());
        assert!(within(notes.get("streamed")).unwrap().is_none());
        // `GetBlob` is a read too: it is answered while the gate has no permit, and what it answers is that the
        // database does not hold the blob the waiting `PutBlob` sends.
        let not_stored = block_on(node.get_blob(getting_blob(SENT_BLOB))).unwrap_err();
        assert_eq!(not_stored.code(), Code::NotFound, "{not_stored:?}");
        assert_eq!(error_code(&not_stored), "PERSIA_NOT_FOUND");

        // A read takes no permit: it is answered while the gate has none to give.
        let get = proto::GetRequest {
            collection: "notes".to_owned(),
            id: "deleted".to_owned(),
            min_seq: 0,
        };
        let got = block_on(node.get(Request::new(get))).unwrap().into_inner();
        assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"deleted"}"#));
        let stats = block_on(node.stats(Request::new(proto::StatsRequest {}))).unwrap();
        assert_eq!(stats.into_inner().manifest_seq, before);
        assert_eq!(node.gate.available_permits(), 0);

        // The permits are back: each handler runs to its end, in the order it waited, and its write is applied.
        // With two permits for six writes, the third gets its permit when the first has ended.
        drop(held);
        let after = within(commit).unwrap().into_inner().manifest_seq;
        assert!(after > before, "the Commit: {before} -> {after}");
        within(create).unwrap();
        assert_eq!(names(), ["dropped", "made", "notes"]);
        within(dropping).unwrap();
        assert_eq!(names(), ["made", "notes"]);
        within(delete).unwrap();
        assert!(within(notes.get("deleted")).unwrap().is_none());
        within(put).unwrap();
        assert!(within(notes.get("streamed")).unwrap().is_some());
        // The blob's reference is the one the embedded API gives those bytes, and the blob is read back.
        let stored = within(put_blob).unwrap().into_inner();
        assert_eq!(
            stored.blob_ref,
            Some(blobs::to_proto(&reference_of(SENT_BLOB)))
        );
        let read = block_on(node.get_blob(getting_blob(SENT_BLOB))).unwrap();
        assert_eq!(read.into_inner().data, SENT_BLOB);
        // Every write gave its permit back.
        assert_eq!(node.gate.available_permits(), PERMITS);
        block_on(node.close()).unwrap();
    }

    /// One `PutBlob` request with a fault of its own: what it is, and the code, the name and the message of its
    /// refusal.
    type PutBlobFault = (
        &'static str,
        proto::PutBlobRequest,
        Code,
        &'static str,
        &'static str,
    );

    /// The faults `PutBlob` finds in a request by itself (SPEC §12.2), alone and together: together they answer
    /// the first of the order, the cap, then the expected id, then the count of the annotations, then the repeated
    /// key.
    #[allow(clippy::too_many_lines)] // one table: a request for each fault and for each order between two of them
    fn put_blob_faults() -> [PutBlobFault; 8] {
        let over = || vec![0_u8; 16_777_217];
        // 33 annotations, one more than a blob may have (SPEC §9.1): under keys that differ, or all under one key.
        let many = |shared: bool| -> Vec<proto::MetaEntry> {
            let entry = |n: usize| proto::MetaEntry {
                key: if shared {
                    "k".to_owned()
                } else {
                    format!("k{n}")
                },
                value: "v".to_owned(),
            };
            (0..33).map(entry).collect()
        };
        let twice = || {
            ["1", "2"]
                .map(|value| proto::MetaEntry {
                    key: "k".to_owned(),
                    value: value.to_owned(),
                })
                .to_vec()
        };
        [
            (
                "data over the cap",
                proto::PutBlobRequest {
                    data: over(),
                    ..proto::PutBlobRequest::default()
                },
                Code::ResourceExhausted,
                "PERSIA_LIMIT",
                "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
            ),
            (
                "an expected id that is not one",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    expected_blob_id: Some(String::new()),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                "invalid expected_blob_id: blob id must be 64 hex characters, got 0 bytes",
            ),
            (
                "a key twice",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    user_meta: twice(),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                r#"user_meta has the key "k" twice"#,
            ),
            (
                "33 annotations",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    user_meta: many(false),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                "33 user_meta entries, at most 32 allowed",
            ),
            (
                "one key 33 times",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    user_meta: many(true),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                "33 user_meta entries, at most 32 allowed",
            ),
            (
                "an id that is not one, with 33 annotations",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    user_meta: many(false),
                    expected_blob_id: Some("nope".to_owned()),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                "invalid expected_blob_id: blob id must be 64 hex characters, got 4 bytes",
            ),
            (
                "an id that is not one, with a key twice",
                proto::PutBlobRequest {
                    data: SENT_BLOB.to_vec(),
                    user_meta: twice(),
                    expected_blob_id: Some("nope".to_owned()),
                    ..proto::PutBlobRequest::default()
                },
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                "invalid expected_blob_id: blob id must be 64 hex characters, got 4 bytes",
            ),
            (
                "every fault at once",
                proto::PutBlobRequest {
                    data: over(),
                    mime: "\n".to_owned(),
                    user_meta: twice(),
                    expected_blob_id: Some("nope".to_owned()),
                },
                Code::ResourceExhausted,
                "PERSIA_LIMIT",
                "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
            ),
        ]
    }

    #[track_caller]
    fn assert_fault(what: &str, refused: &Status, code: Code, name: &str, message: &str) {
        assert_eq!(refused.code(), code, "{what}: {refused:?}");
        assert_eq!(error_code(refused), name, "{what}");
        assert_eq!(refused.message(), message, "{what}");
    }

    /// SPEC §12.2 (ROADMAP 13.0.7): `PutBlob` refuses a request for its own faults before the write gate and before
    /// the phase. Data of the blob cap and one byte, an expected id that is not one, 33 `user_meta` entries and a
    /// `user_meta` key given twice are each answered at the handler's first poll while the gate has no permit to
    /// give, and answered the same on a stopping node, where a well-formed `PutBlob` is refused as the write it is.
    /// Together they answer the first of the order: the cap, the expected id, the count of the entries, the key.
    #[test]
    fn put_blob_refuses_its_own_faults_before_the_gate_and_the_stop() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _notes) = gated_node(&dir.path().join("app.persia"));
        let faults = put_blob_faults;

        // No permit to give: a handler that went to the gate first would be pending.
        let held = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        for (what, request, code, name, message) in faults() {
            let mut call = node.put_blob(Request::new(request));
            let Poll::Ready(answer) = call.as_mut().poll(&mut cx) else {
                panic!("{what}: the handler waits for the gate");
            };
            assert_fault(what, &answer.unwrap_err(), code, name, message);
        }
        // The control: a well-formed `PutBlob` does wait there.
        let mut waiting = node.put_blob(putting_blob(SENT_BLOB));
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        drop(waiting);
        drop(held);

        // A stopping node: the same answers, where a well-formed `PutBlob` is refused as a write.
        node.stop();
        for (what, request, code, name, message) in faults() {
            let refused = block_on(node.put_blob(Request::new(request))).unwrap_err();
            assert_fault(what, &refused, code, name, message);
        }
        let refused = block_on(node.put_blob(putting_blob(SENT_BLOB))).unwrap_err();
        assert_not_serving("PutBlob", &refused, "stopping");

        // A closing node has no database to ask, and the request's own faults are still answered first.
        block_on(node.close()).unwrap();
        for (what, request, code, name, message) in faults() {
            let refused = block_on(node.put_blob(Request::new(request))).unwrap_err();
            assert_fault(what, &refused, code, name, message);
        }
        let refused = block_on(node.put_blob(putting_blob(SENT_BLOB))).unwrap_err();
        assert_not_serving("PutBlob", &refused, "stopping");
    }

    /// SPEC §12.2 (ROADMAP 13.0.7): `GetBlob` checks `min_seq` first, then the reference, then the cap, then reads;
    /// a stopping node serves it, and a closing one answers `PERSIA_CLOSED` whatever the reference, since the
    /// `min_seq` check asks the database first.
    #[test]
    fn get_blob_checks_in_the_specs_order_and_is_served_while_stopping() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _notes) = gated_node(&dir.path().join("app.persia"));
        let stored = block_on(node.put_blob(putting_blob(SENT_BLOB)))
            .unwrap()
            .into_inner();
        let held = stored.blob_ref.unwrap();
        let committed = stored.manifest_seq;
        let asking = |blob_ref: Option<proto::BlobRef>, min_seq: u64| {
            block_on(node.get_blob(Request::new(proto::GetBlobRequest { blob_ref, min_seq })))
        };
        let broken = proto::BlobRef {
            blob_id: "nope".to_owned(),
            size: u64::MAX,
            chunk_size: 0,
            ..proto::BlobRef::default()
        };
        let mut over = held.clone();
        over.size = 16_777_217;

        for _ in 0..2 {
            // `min_seq` above the newest commit, whatever the reference.
            for blob_ref in [None, Some(broken.clone()), Some(held.clone())] {
                let ahead = asking(blob_ref, committed + 1).unwrap_err();
                assert_eq!(ahead.code(), Code::Aborted, "{ahead:?}");
                assert_eq!(error_code(&ahead), "PERSIA_CONFLICT");
            }
            let absent = asking(None, committed).unwrap_err();
            assert_eq!(absent.code(), Code::InvalidArgument, "{absent:?}");
            assert_eq!(absent.message(), "a GetBlob request holds no blob_ref");
            // The id's form before the size: a broken reference over the cap is invalid, not a limit.
            let invalid = asking(Some(broken.clone()), committed).unwrap_err();
            assert_eq!(invalid.code(), Code::InvalidArgument, "{invalid:?}");
            assert_eq!(error_code(&invalid), "PERSIA_INVALID_ARGUMENT");
            // The cap before the read: the database holds this id, with another size.
            let limit = asking(Some(over.clone()), committed).unwrap_err();
            assert_eq!(limit.code(), Code::ResourceExhausted, "{limit:?}");
            assert_eq!(error_code(&limit), "PERSIA_LIMIT");
            assert_eq!(
                limit.message(),
                "a blob of 16777217 bytes: a GetBlob message carries at most 16777216"
            );
            let read = asking(Some(held.clone()), committed).unwrap().into_inner();
            assert_eq!(
                (read.data.as_slice(), read.manifest_seq),
                (SENT_BLOB, committed)
            );
            // The second round is on a stopping node: the same answers.
            node.stop();
        }

        block_on(node.close()).unwrap();
        for blob_ref in [None, Some(broken), Some(over), Some(held)] {
            let closed = asking(blob_ref, 0).unwrap_err();
            assert_not_serving("GetBlob", &closed, "stopping");
        }
    }

    /// SPEC §14 and §12.2 "The stop": the stop ends a write's wait for the gate, with `PERSIA_CLOSED` and nothing
    /// queued, and it never cuts a job: a batch in flight returns and is counted before its stream is answered.
    #[test]
    fn a_wait_for_the_gate_ends_at_the_stop_and_a_job_is_never_cut() {
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        // (a) Writes waiting for a permit when the stop begins. The `Put` stream put one message first, while the
        // gate had permits, so its count shows that the count is the stream's and not a constant.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, notes) = gated_node(&path);
        let stream = Queue::open([message("notes", &["first"])]);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert!(within(notes.get("first")).unwrap().is_some());
        // The handler counts its batch, gives its permit back, and waits for its client.
        assert!(put.as_mut().poll(&mut cx).is_pending());
        let permits = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        stream.send(message("notes", &["second"]));
        let mut commit = node.commit(Request::new(proto::CommitRequest {}));
        let mut create = node.create_collection(creating_made());
        let mut dropping = node.drop_collection(dropping_dropped());
        let mut delete = node.delete(deleting_deleted());
        let mut put_blob = node.put_blob(putting_blob(SENT_BLOB));
        assert!(put.as_mut().poll(&mut cx).is_pending(), "Put");
        assert_eq!(stream.unread(), 0, "the second message waits at the gate");
        assert!(commit.as_mut().poll(&mut cx).is_pending(), "Commit");
        assert!(
            create.as_mut().poll(&mut cx).is_pending(),
            "CreateCollection"
        );
        assert!(
            dropping.as_mut().poll(&mut cx).is_pending(),
            "DropCollection"
        );
        assert!(delete.as_mut().poll(&mut cx).is_pending(), "Delete");
        assert!(put_blob.as_mut().poll(&mut cx).is_pending(), "PutBlob");
        let before = node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap();

        node.stop();
        // The permits are still held: it is the stop that ends each wait.
        let refused = within(put).unwrap_err();
        assert_closed("Put", &refused, "stopping");
        assert_eq!(put_count(&refused), Some("1"), "{refused:?}");
        assert_not_serving("Commit", &within(commit).unwrap_err(), "stopping");
        assert_not_serving("CreateCollection", &within(create).unwrap_err(), "stopping");
        assert_not_serving("DropCollection", &within(dropping).unwrap_err(), "stopping");
        assert_not_serving("Delete", &within(delete).unwrap_err(), "stopping");
        assert_not_serving("PutBlob", &within(put_blob).unwrap_err(), "stopping");
        assert_eq!(node.gate.available_permits(), 0);
        drop(permits);
        // No refused write was queued: the seq, the collections and the documents are as before the stop.
        assert_eq!(
            node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap(),
            before
        );
        block_on(node.close()).unwrap();
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["dropped", "notes"]);
        let found = db.collection("notes").unwrap();
        assert!(found.get("first").unwrap().is_some());
        assert!(found.get("second").unwrap().is_none());
        assert!(found.get("deleted").unwrap().is_some());
        // Nor the blob of the refused `PutBlob`.
        let refused = reference_of(SENT_BLOB);
        let not_stored = db.get_blob_range(&refused, 0..refused.size()).unwrap_err();
        assert_eq!(
            not_stored.code(),
            persia::ErrorCode::NotFound,
            "{not_stored}"
        );
        db.close().unwrap();

        // (b) A batch queued behind a held job when the stop begins: the stop does not end the wait for it.
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let hold = Hold::start(&notes);
        let stream = Queue::open([message("notes", &["a", "b"])]);
        let mut put = pin!(node.put_stream(&id, stream));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        node.stop();
        assert!(
            put.as_mut().poll(&mut cx).is_pending(),
            "the stop cut a job that was queued"
        );
        within(hold.release()).unwrap();
        let refused = within(put).unwrap_err();
        assert_closed("Put", &refused, "stopping");
        assert_eq!(
            put_count(&refused),
            Some("2"),
            "the batch in flight is counted: {refused:?}"
        );
        // The stopping node still has its database: the batch is there.
        for document in ["a", "b"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        block_on(node.close()).unwrap();
    }

    /// A gate has at least one permit: one of none would hold every write until the stop.
    #[test]
    fn a_gate_has_at_least_one_permit() {
        assert_eq!(Node::opening(0).gate.available_permits(), 1);
        assert_eq!(Node::opening(1).gate.available_permits(), 1);
        assert_eq!(Node::opening(3).gate.available_permits(), 3);
    }
    /// One message of a `Put` stream with `count` documents for `collection`, each with an id of its own.
    fn message_of(collection: &str, count: usize) -> proto::PutRequest {
        proto::PutRequest {
            collection: collection.to_owned(),
            documents_json: (0..count).map(|n| format!(r#"{{"id": "n{n}"}}"#)).collect(),
        }
    }

    /// SPEC §12.2 (ROADMAP 13.0.12): a `Put` message holds at most 10 000 documents. 10 001 are refused by their
    /// count, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and the stream's count, at the handler's first poll while
    /// the gate has no permit to give: before the message waits its turn among the writes, and before the
    /// collection is looked up, so also for a name no collection has. 10 000 are a write like any other: they wait
    /// at the gate, and are put once it has a permit.
    #[test]
    fn a_put_message_over_10_000_documents_is_refused_before_the_gate() {
        const SAID: &str = "a Put message of 10001 documents: a message holds at most 10000";
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = gated_node(&dir.path().join("app.persia"));
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        // No permit to give: a handler that went to the gate first would be pending.
        let held = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        for collection in ["notes", "no-such-collection"] {
            let stream = Queue::ended([message_of(collection, 10_001)]);
            let mut put = pin!(node.put_stream(&id, stream));
            let Poll::Ready(answer) = put.as_mut().poll(&mut cx) else {
                panic!("{collection}: the handler waits for the gate");
            };
            let refused = answer.unwrap_err();
            assert_fault(
                collection,
                &refused,
                Code::ResourceExhausted,
                "PERSIA_LIMIT",
                SAID,
            );
            assert_eq!(put_count(&refused), Some("0"), "{refused:?}");
        }
        // The control, and the other side of the cap: 10 000 documents do wait there.
        let stream = Queue::ended([message_of("notes", 10_000)]);
        let mut put = pin!(node.put_stream(&id, stream));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert!(within(notes.get("n0")).unwrap().is_none());
        drop(held);
        within(put).unwrap();
        for document in ["n0", "n9999"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        assert!(within(notes.get("n10000")).unwrap().is_none());

        // In a later message: the stream ends there, with the count of the messages before it, and the rest of
        // the stream is not read.
        let stream = Queue::ended([
            message("notes", &["first", "second"]),
            message_of("notes", 10_001),
            message("notes", &["after"]),
        ]);
        let refused = within(node.put_stream(&id, stream.clone())).unwrap_err();
        assert_fault(
            "a later message",
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            SAID,
        );
        assert_eq!(put_count(&refused), Some("2"), "{refused:?}");
        assert_eq!(
            stream.unread(),
            1,
            "the stream is not read past the refusal"
        );
        assert!(within(notes.get("second")).unwrap().is_some());
        assert!(within(notes.get("n10000")).unwrap().is_none());
        assert!(within(notes.get("after")).unwrap().is_none());
        assert_eq!(node.gate.available_permits(), PERMITS);
        block_on(node.close()).unwrap();
    }

    /// SPEC §12.2 "Message sizes" (ROADMAP 13.0.12): `Get` and `Search` check their response's encoded length
    /// against the response limit, last. A response of exactly the limit is answered, and one a byte over it is
    /// refused, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`: the message names the length, the limit and the flag, and
    /// for `Search` the client's levers. An absent document, and a refusal that comes earlier in the order, are
    /// not held to it.
    #[test]
    fn get_and_search_hold_their_responses_to_the_response_limit() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _notes) = gated_node(&dir.path().join("app.persia"));
        let getting = |id: &str| {
            Request::new(proto::GetRequest {
                collection: "notes".to_owned(),
                id: id.to_owned(),
                min_seq: 0,
            })
        };
        let got = block_on(node.get(getting("unflushed")))
            .unwrap()
            .into_inner();
        let get_len = persia_proto::encoded_len(&got);
        let found = block_on(node.search(searching("notes")))
            .unwrap()
            .into_inner();
        let search_len = persia_proto::encoded_len(&found);
        assert!(got.document_json.is_some() && get_len < search_len);
        let limit = |bytes: usize| Limits::new(1_024, u32::try_from(bytes).unwrap());

        // `Get`: exactly the limit, then one byte over it.
        let node = node.limited(limit(get_len));
        let exact = block_on(node.get(getting("unflushed")))
            .unwrap()
            .into_inner();
        assert_eq!(exact, got);
        let node = node.limited(limit(get_len - 1));
        let refused = block_on(node.get(getting("unflushed"))).unwrap_err();
        assert_fault(
            "Get",
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            &format!(
                "a Get response of {get_len} bytes: the server sends at most {} (--max-response-bytes)",
                get_len - 1
            ),
        );
        // A document that is not there is a response of the seq alone, and an earlier refusal keeps its code.
        let absent = block_on(node.get(getting("absent"))).unwrap().into_inner();
        assert_eq!(absent.document_json, None);
        let mut ahead = getting("unflushed");
        ahead.get_mut().min_seq = u64::MAX;
        let conflict = block_on(node.get(ahead)).unwrap_err();
        assert_eq!(error_code(&conflict), "PERSIA_CONFLICT");

        // `Search`: the same two sides, and the levers in the text.
        let node = node.limited(limit(search_len));
        let exact = block_on(node.search(searching("notes")))
            .unwrap()
            .into_inner();
        assert_eq!(exact, found);
        let node = node.limited(limit(search_len - 1));
        let refused = block_on(node.search(searching("notes"))).unwrap_err();
        assert_fault(
            "Search",
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            &format!(
                "a Search response of {search_len} bytes: the server sends at most {} \
                 (--max-response-bytes); a smaller limit or a projection in the request makes the page shorter",
                search_len - 1
            ),
        );
        let missing = block_on(node.search(searching("no-such-collection"))).unwrap_err();
        assert_eq!(error_code(&missing), "PERSIA_NOT_FOUND");
        block_on(node.close()).unwrap();
    }

    /// SPEC §12.2 (ROADMAP 13.0.12): the blob cap follows from the response limit, 16 bytes under it where that is
    /// under 16 MiB. `PutBlob` takes data of the cap and refuses one byte more, before the gate, and stores
    /// nothing; `GetBlob` reads a reference of the cap and refuses one whose `size` is a byte over it, before it
    /// reads; both name `--max-response-bytes`. The answer of the largest blob fits the response limit.
    #[test]
    fn the_blob_cap_follows_from_a_lowered_response_limit() {
        const LIMIT: u32 = 4_096;
        const CAP: usize = 4_080;
        let dir = tempfile::tempdir().unwrap();
        let (node, _notes) = gated_node(&dir.path().join("app.persia"));
        let node = node.limited(Limits::new(1_024, LIMIT));
        let at_the_cap = vec![7_u8; CAP];
        let over = vec![7_u8; CAP + 1];

        // Over the cap: refused with no permit to give, so before the gate.
        let held = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let mut call = node.put_blob(putting_blob(&over));
        let Poll::Ready(answer) = call.as_mut().poll(&mut cx) else {
            panic!("the handler waits for the gate");
        };
        assert_fault(
            "PutBlob",
            &answer.unwrap_err(),
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            "blob data of 4081 bytes: a PutBlob message carries at most 4080 (16 bytes under \
             --max-response-bytes)",
        );
        drop(call);
        drop(held);

        // At the cap: stored, and read back in a response within the limit.
        let stored = block_on(node.put_blob(putting_blob(&at_the_cap)))
            .unwrap()
            .into_inner();
        let held = stored.blob_ref.unwrap();
        assert_eq!(held.size, 4_080);
        let asking = |blob_ref: proto::BlobRef| {
            block_on(node.get_blob(Request::new(proto::GetBlobRequest {
                blob_ref: Some(blob_ref),
                min_seq: 0,
            })))
        };
        let read = asking(held.clone()).unwrap().into_inner();
        assert_eq!(read.data, at_the_cap);
        assert!(persia_proto::encoded_len(&read) <= 4_096);

        // A reference a byte over the cap, of a blob the database does not hold: the cap, not the read.
        let mut larger = blobs::to_proto(&reference_of(&over));
        assert_eq!(larger.size, 4_081);
        let refused = asking(larger.clone()).unwrap_err();
        assert_fault(
            "GetBlob",
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            "a blob of 4081 bytes: a GetBlob message carries at most 4080 (16 bytes under \
             --max-response-bytes)",
        );
        // The same reference within the cap is the read's to refuse: the database has no such blob.
        larger.size = 4_080;
        assert_ne!(asking(larger).unwrap_err().code(), Code::ResourceExhausted);
        block_on(node.close()).unwrap();

        // A blob that a server with a larger limit stored is over the cap of one with a smaller: `PERSIA_LIMIT`.
        let options = OpenOptions::new().async_threads(1);
        let db = block_on(AsyncDb::open_with(options, dir.path().join("app.persia"))).unwrap();
        let smaller = Node::opening(PERMITS).limited(Limits::new(1_024, LIMIT - 1));
        smaller.ready(db);
        let refused = block_on(smaller.get_blob(Request::new(proto::GetBlobRequest {
            blob_ref: Some(held),
            min_seq: 0,
        })))
        .unwrap_err();
        assert_fault(
            "GetBlob of a stored blob",
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            "a blob of 4080 bytes: a GetBlob message carries at most 4079 (16 bytes under \
             --max-response-bytes)",
        );
        block_on(smaller.close()).unwrap();
    }
}
