//! The service of `persia.proto` over one database (SPEC §12.2; ROADMAP 13.0.4).
//!
//! The database is an [`AsyncDb`] (ADR-0064, amended for ROADMAP 13.0.4): its work runs on the database's own
//! threads, and a handler only queues a job and awaits it, so a call whose client went away drops its future,
//! which skips a queued job; a cancelled `Put` stream may read as ended instead, so the end of a stream writes
//! nothing. No handler uses `spawn_blocking`.

use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use persia::{AsyncDb, JobFuture, PutBlobOptions};
use persia_proto::v1 as proto;
use persia_proto::v1::persia_service_server::PersiaService;
use tokio::sync::{Semaphore, SemaphorePermit, watch};
use tonic::{Request, Response, Status};

use crate::call::Call;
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
    /// Whether the stop bound passed (SPEC §14; ROADMAP 13.0.10): from then on the request-id service answers a
    /// call that is still open, unless it queued a write. Set after the stop's signal, and never unset.
    bound: watch::Sender<bool>,
    /// How many calls the request-id service is serving: the stop tells the transport once it is none (SPEC §14).
    /// A health check is not a call, and is not counted.
    calls: watch::Sender<usize>,
    /// The write gate (SPEC §12.2 "Load"; ADR-0064, amended for ROADMAP 13.0.5): a write holds one of its permits
    /// from before its job is queued until the job returned and its handler has read the answer's `manifest_seq`
    /// (ROADMAP 13.0.50), so the server has at most that many writes submitted at a time. Never closed.
    gate: Semaphore,
    /// How many permits the gate has: the close takes them all, which is how it waits for the writes in flight
    /// (SPEC §14; ROADMAP 13.0.50).
    write_permits: u32,
    /// The message limits (SPEC §12.2 "Message sizes"): the response limit, which `Get` and `Search` check, and
    /// the blob cap that follows from it. The request limit is the transport's to enforce.
    limits: Limits,
    /// The request timeout (SPEC §12.2 "Load limits"): the longest a call waits for the write gate or for its
    /// stream's next message. Never a job's bound. `None` times nothing, and makes no timer: a unit test's runtime
    /// may have no clock.
    request_timeout: Option<Duration>,
    /// Whether the database was seen poisoned (SPEC §12.2 "Health"; ROADMAP 13.0.19, 13.0.46), by a health check that
    /// asked it or by a call that failed with `Poisoned`: a poisoned writer needs a restart, so from then on the
    /// node is not ready, and stays so, also once its close took the database. Never unset.
    poisoned: AtomicBool,
}

/// One call counted as in flight ([`Node::count_call`]), until it is dropped.
pub(crate) struct CountedCall(Arc<Node>);

impl Drop for CountedCall {
    fn drop(&mut self) {
        // Every guard was counted once, so the count is at least one here.
        self.0
            .calls
            .send_modify(|calls| *calls = calls.saturating_sub(1));
    }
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
        // As many as one `acquire_many` takes: the close takes them all at once.
        let most = usize::try_from(u32::MAX).map_or(Semaphore::MAX_PERMITS, |most| {
            most.min(Semaphore::MAX_PERMITS)
        });
        let permits = write_permits.clamp(1, most);
        Self {
            phase: RwLock::new(Phase::Opening),
            stopping: watch::Sender::new(false),
            bound: watch::Sender::new(false),
            calls: watch::Sender::new(0),
            gate: Semaphore::new(permits),
            write_permits: u32::try_from(permits).unwrap_or(u32::MAX),
            limits: Limits::DEFAULT,
            request_timeout: None,
            poisoned: AtomicBool::new(false),
        }
    }

    /// The node with these message limits (SPEC §12.2 "Message sizes"), set before it serves.
    pub(crate) fn limited(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The node with this request timeout (SPEC §12.2 "Load limits"), set before it serves. The runtime that drives
    /// its calls then needs its time driver.
    pub(crate) fn timed(mut self, request_timeout: Duration) -> Self {
        self.request_timeout = Some(request_timeout);
        self
    }

    /// The request timeout, if the node has one (SPEC §12.2 "Load limits"): the request-id service times the
    /// arrival of a unary call's request with it.
    pub(crate) const fn request_timeout(&self) -> Option<Duration> {
        self.request_timeout
    }

    /// Completes once a wait that began at the first poll has lasted the request timeout: never, on a node that has
    /// none. For a handler to race against the two waits the stop's signal ends, and never against a job.
    async fn timed_out(&self) -> Duration {
        match self.request_timeout {
            Some(timeout) => {
                tokio::time::sleep(timeout).await;
                timeout
            }
            None => std::future::pending().await,
        }
    }

    /// The node's message limits: the transport and the request-id service are built from them.
    pub(crate) const fn limits(&self) -> Limits {
        self.limits
    }

    /// The database is open: calls are served from now on, unless the stop came first.
    ///
    /// A server accepts before its open ends (SPEC §12.2 "Health"; ROADMAP 13.0.9), so a stop can find the node
    /// starting, and the open's end must not undo it:
    /// - a node that is starting and was not stopped serves, and `None` is returned;
    /// - a node that was stopped while it was starting takes the database as a stopping node does, so reads are
    ///   served, writes are refused, and [`Node::close`] closes it: `None`;
    /// - a node that already has a database, or whose close has run, does not take this one: it is returned, for
    ///   the caller to close.
    ///
    /// The signal is read under the lock that [`Node::stop`] sets it under, so no stop falls between the check
    /// and the phase.
    pub(crate) fn ready(&self, db: AsyncDb) -> Option<AsyncDb> {
        let mut phase = self.phase.write().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*phase, Phase::Opening) {
            return Some(db);
        }
        *phase = if *self.stopping.borrow() {
            Phase::Stopping(db)
        } else {
            Phase::Ready(db)
        };
        None
    }

    /// Whether the node holds a database, serving or stopping: what its close will close.
    pub(crate) fn has_database(&self) -> bool {
        matches!(
            *self.phase.read().unwrap_or_else(PoisonError::into_inner),
            Phase::Ready(_) | Phase::Stopping(_)
        )
    }

    /// How many calls the request-id service is serving, for a test to see that a call was taken.
    #[cfg(test)]
    pub(crate) fn calls_in_flight(&self) -> usize {
        *self.calls.borrow()
    }

    /// The permits of the write gate that no write holds, for a test to see that a write was submitted.
    #[cfg(test)]
    pub(crate) fn free_write_permits(&self) -> usize {
        self.gate.available_permits()
    }

    /// Whether the process is worth keeping (SPEC §12.2 "Health"; ROADMAP 13.0.43): the database is not poisoned. A
    /// poisoned writer needs a restart, which an orchestrator makes on a failed liveness check. What
    /// `/livez` reports: a node that is starting or stopping is alive.
    pub(crate) fn is_alive(&self) -> bool {
        !self.is_poisoned()
    }

    /// Asks the database whether it is poisoned, and keeps a yes. A write that failed answers with its own code and a
    /// background commit answers nobody, so the node cannot learn it from its calls alone (ROADMAP 13.0.46). The
    /// question waits for no write (`AsyncDb::is_poisoned`), and the phase's lock for no job.
    fn is_poisoned(&self) -> bool {
        let poisoned = match &*self.phase.read().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(db) | Phase::Stopping(db) => db.is_poisoned(),
            Phase::Opening | Phase::Closing => false,
        };
        if poisoned {
            self.note(persia::ErrorCode::Poisoned);
        }
        self.poisoned.load(Ordering::Relaxed)
    }

    /// Whether the node serves calls (SPEC §12.2 "Health"): its database is open, the stop has not begun, and
    /// the database is not poisoned. What `/readyz` reports.
    pub(crate) fn is_ready(&self) -> bool {
        let serving = matches!(
            *self.phase.read().unwrap_or_else(PoisonError::into_inner),
            Phase::Ready(_)
        );
        serving && !self.is_poisoned()
    }

    /// The status of a failed embedded call ([`status::from_error`]), which also notes a `Poisoned` failure: the
    /// node is not ready from then on (ROADMAP 13.0.19). Every embedded failure of a handler goes through here.
    fn failed(&self, err: persia::Error, id: &RequestId) -> Status {
        self.note(err.code());
        status::from_error(err, id)
    }

    /// The status of a `Get` or a `Search` (`call`) whose job failed: the service's own refusal when the text would have
    /// passed the response limit, with the client's `levers`, and otherwise as [`Node::failed`].
    fn unanswered(&self, err: persia::Error, call: &str, levers: &str, id: &RequestId) -> Status {
        if self.limits.is_text_too_long(&err) {
            return self.limits.response_too_long(call, levers);
        }
        self.failed(err, id)
    }

    /// Notes the code of a failed embedded call: the first `Poisoned` makes the node not ready, for good.
    fn note(&self, code: persia::ErrorCode) {
        if code == persia::ErrorCode::Poisoned && !self.poisoned.swap(true, Ordering::Relaxed) {
            tracing::error!(
                "the database is poisoned: the server is neither ready nor alive until it is restarted"
            );
        }
    }

    /// The stop began (SPEC §14): from now on a write is refused, while reads and the calls in flight are served
    /// until [`Node::close`]. Only a node that serves turns: one that is starting, stopping or closing keeps its
    /// phase. In every phase [`Node::stopping`] is ready afterwards.
    pub(crate) fn stop(&self) {
        let mut phase = self.phase.write().unwrap_or_else(PoisonError::into_inner);
        *phase = match std::mem::replace(&mut *phase, Phase::Closing) {
            Phase::Ready(db) => Phase::Stopping(db),
            other => other,
        };
        // After the phase: whoever sees the signal finds its next write refused. Under the lock: a database that
        // arrives now ([`Node::ready`]) either came before this stop or sees its signal.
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

    /// The stop bound passed (SPEC §14): whoever waits in [`Node::bound_passed`] is told. The caller has stopped the
    /// node first, so no write is queued from here on: a call that has queued none never will.
    pub(crate) fn pass_bound(&self) {
        self.bound.send_replace(true);
    }

    /// Completes once the stop bound passed, also for a waiter that starts later. For the request-id service to race
    /// a whole call against: it answers the call itself then, unless the call queued a write.
    pub(crate) async fn bound_passed(&self) {
        let mut seen = self.bound.subscribe();
        // The sender is this node's, which the borrow keeps alive: the wait ends only by the signal.
        seen.wait_for(|passed| *passed).await.ok();
    }

    /// Whether the stop bound passed: a call that arrives now is refused (SPEC §14).
    pub(crate) fn is_past_bound(&self) -> bool {
        *self.bound.borrow()
    }

    /// Counts one call as in flight until the returned guard is dropped.
    pub(crate) fn count_call(self: &Arc<Self>) -> CountedCall {
        self.calls.send_modify(|calls| *calls += 1);
        CountedCall(Arc::clone(self))
    }

    /// Completes once no call has been in flight for `quiet`: at the first moment at which none is, and none has
    /// started or ended for that long. A server with no call waits `quiet` once.
    pub(crate) async fn quiet_for(&self, quiet: Duration) {
        let mut calls = self.calls.subscribe();
        loop {
            // The sender is this node's, so neither wait fails. Every start and every end of a call is a change,
            // also a call that came and went between two polls: the wait below is cut by it, and starts again.
            if calls.wait_for(|calls| *calls == 0).await.is_err() {
                return;
            }
            if tokio::time::timeout(quiet, calls.changed()).await.is_err() {
                return;
            }
        }
    }

    /// Waits for the writes in flight, then takes the database out, so that later calls answer that the server is
    /// stopping, and closes it: the pool's threads are joined, and the database makes its final commit and
    /// releases its lock (`AsyncDb::close`).
    ///
    /// The writes first (SPEC §14; ROADMAP 13.0.50): a write holds a permit of the gate from before its job is
    /// queued until it has read its answer's `manifest_seq`, which needs the database. The close takes every
    /// permit, so it has the database only once each write in flight has its answer: a write that was applied is
    /// answered with its result, and not with the stop's refusal. No new write holds it: the node is stopping, so a
    /// write that waits for a permit is refused, and one that gets a permit queues nothing. A write whose handler
    /// was dropped gave its permit back; its job, if it had started, ends inside `AsyncDb::close`.
    ///
    /// Await it to its end, and poll the calls beside it: a write's handler gives its permit back when it is
    /// polled or dropped. A close whose future is dropped after it took the database finishes on a detached thread,
    /// which the process's exit would kill in the middle of the final commit.
    pub(crate) async fn close(&self) -> persia::Result<()> {
        // A serving that failed closes without a stop: its writes are refused from here on, and whoever waits for
        // the signal is told.
        self.stop();
        // The gate is never closed, so the permits are had; without them the close goes on as it did.
        let idle = self.gate.acquire_many(self.write_permits).await;
        // Before the database goes: what it says now is the node's answer until the process ends.
        self.is_poisoned();
        let taken = {
            let mut phase = self.phase.write().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *phase, Phase::Closing)
        };
        drop(idle);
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
            // The signal without the phase: only a waiter whose gate was closed, which no path does.
            Ok(()) => status::not_serving("stopping", id),
        }
    }

    /// A permit of the write gate, or the refusal of a write that was still waiting for one when the stop began.
    /// A write that waited for one longer than the request timeout is refused too (SPEC §12.2 "Load limits").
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
            timeout = self.timed_out() => {
                Err(status::waited_too_long("its turn among the writes", timeout))
            }
        }
    }

    /// One write, from the gate to its job's end: every write the server serves goes through here (SPEC §14,
    /// §12.2 "Load"). It takes a permit of the write gate, waiting for one while the server has as many writes
    /// submitted as the gate has permits; then `queue` queues the job, on a database that serves
    /// ([`Node::for_write`]); then the job is awaited; then the answer's `manifest_seq` is read, the committed seq
    /// (§8.4) once the job has completed, so a call that commits returns a seq that includes its commit; and the
    /// permit is given back. The seq is read while the permit is held, which holds the close ([`Node::close`];
    /// ROADMAP 13.0.50): a write that was applied always has a database to read its answer from.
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
    ) -> Result<(T, u64), Status> {
        let _permit = self.permit(id).await?;
        let job = self
            .for_write(id, queue)?
            .map_err(|err| self.failed(err, id))?;
        // Queued: from here on the call is awaited, also past the stop bound, and its handler answers it (SPEC §14).
        Call::wrote();
        let done = job.await.map_err(|err| self.failed(err, id))?;
        let manifest_seq = self.manifest_seq(id)?;
        Ok((done, manifest_seq))
    }

    /// The `manifest_seq` of a response (SPEC §12.2): the committed seq (§8.4), read once the call's own work has
    /// completed, so a call that commits returns a seq that includes its commit.
    fn manifest_seq(&self, id: &RequestId) -> Result<u64, Status> {
        self.with_db(id, AsyncDb::committed_seq)?
            .map_err(|err| self.failed(err, id))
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
    ///   and so is one with more than [`limits::MAX_PUT_DOCUMENTS`]: both by their count, as soon as the message is
    ///   read, so before the gate, the stop's refusal of a write and the collection's lookup (SPEC §12.2).
    /// - The next message is read only once the batch returned, so a stream has one job and one decoded message at
    ///   a time, and the transport's flow control holds its client meanwhile.
    /// - The first failure ends the call at once, with the rest of the stream unread. That holds for tonic's own
    ///   status too (a message that does not decode or is over the request limit, a stream that ends inside a
    ///   message), which passes as it is: after it the decoder would read the refused body as the next prefix. The
    ///   status of a message over the request limit becomes the service's own on its way out, with its count
    ///   (`request_id::rewrite_oversize`).
    /// - The end of the stream writes nothing and asks for no commit: tonic reports a stream that its client
    ///   cancelled as one that ended.
    /// - Once the stop began no further message is read: the read is raced against the stop's signal, the stop
    ///   first, and a message that was read is refused at the gate or by its phase. A job is never raced: the batch
    ///   in flight returns and is counted before the stream is answered.
    /// - The read of each message, the first included, is also raced against the request timeout (SPEC §12.2 "Load
    ///   limits"), which counts from when that read began: a stream is timed per message, never as a whole.
    async fn put_messages<M: Messages>(
        &self,
        id: &RequestId,
        mut messages: M,
        put: &mut u64,
    ) -> Result<u64, Status> {
        loop {
            let read = tokio::select! {
                biased;
                () = self.stopping() => return Err(self.refused_at_the_stop(id)),
                read = messages.next() => read,
                timeout = self.timed_out() => {
                    return Err(status::waited_too_long("the stream's next message", timeout));
                }
            };
            let Some(message) = read? else { break };
            let proto::PutRequest {
                collection,
                documents_json,
            } = message;
            if documents_json.is_empty() {
                return Err(status::invalid("a Put message holds no document"));
            }
            // Beside the other count, before the message waits at the gate: a stream never holds more than the
            // cap's documents while its batch waits its turn (SPEC §12.2; ROADMAP 13.0.12).
            limits::admit_documents(documents_json.len())?;
            let documents = u64::try_from(documents_json.len()).unwrap_or(u64::MAX);
            self.write(id, move |db| {
                db.collection(&collection)
                    .map(|collection| collection.put_batch_json(documents_json))
            })
            .await?;
            *put = put.saturating_add(documents);
        }
        self.manifest_seq(id)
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
        let ((_, schema_json), manifest_seq) = self
            .write(&id, |db| Ok(db.create_collection_json_stored(schema_json)))
            .await?;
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
            .map_err(|err| self.failed(err, &id))?;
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
        let ((), manifest_seq) = self.write(&id, |db| Ok(db.drop_collection(name))).await?;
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
        let ((), manifest_seq) = self
            .write(&id, |db| {
                db.collection(&named.collection)
                    .map(|collection| collection.delete(named.id))
            })
            .await?;
        Ok(Response::new(proto::DeleteResponse { manifest_seq }))
    }

    /// `AsyncCollection::get_json` (ROADMAP 13.0.5; SPEC §12.2), its text sent unchanged, with no check of the
    /// server's own on the name or the id. The order is the contract's: `min_seq` first, so one above the newest
    /// commit is refused also when the collection does not exist; then the collection, looked up at this call; then
    /// the read; then `manifest_seq`. A document that is not there is an absent field, never an empty text.
    ///
    /// Last, the response's length against the response limit (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12): the
    /// exact length of the encoded response. The job stopped at a text that no response within the limit holds (ROADMAP
    /// 13.0.35).
    async fn get(
        &self,
        request: Request<proto::GetRequest>,
    ) -> Result<Response<proto::GetResponse>, Status> {
        let id = RequestId::of(&request);
        let named = request.into_inner();
        self.at_least(named.min_seq, &id)?;
        let job = self
            .with_db(&id, |db| {
                db.collection(&named.collection).map(|collection| {
                    collection.get_json_within(named.id, self.limits.max_response_text())
                })
            })?
            .map_err(|err| self.failed(err, &id))?;
        let document_json = job
            .await
            .map_err(|err| self.unanswered(err, "Get", "", &id))?;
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
                db.collection(&asked.collection).map(|collection| {
                    collection.search_json_text_within(
                        asked.request_json,
                        self.limits.max_response_text(),
                    )
                })
            })?
            .map_err(|err| self.failed(err, &id))?;
        let response_json = job
            .await
            .map_err(|err| self.unanswered(err, "Search", SEARCH_LEVERS, &id))?;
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
    /// ([`Limits::blob_cap`]), an `expected_blob_id` that is not an id, a `user_meta` key given twice
    /// ([`blobs::user_meta`]); more `user_meta` entries than a blob may have were refused before the message was decoded
    /// (ROADMAP 13.0.34). Then the write gate and the stop, as for every write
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
        let (stored, manifest_seq) = self
            .write(&id, |db| Ok(db.put_blob(io::Cursor::new(data), options)))
            .await?;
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
        let data = job.await.map_err(|err| self.failed(err, &id))?;
        let manifest_seq = self.manifest_seq(&id)?;
        Ok(Response::new(proto::GetBlobResponse { data, manifest_seq }))
    }

    async fn commit(
        &self,
        request: Request<proto::CommitRequest>,
    ) -> Result<Response<proto::CommitResponse>, Status> {
        let id = RequestId::of(&request);
        let ((), manifest_seq) = self.write(&id, |db| Ok(db.commit())).await?;
        Ok(Response::new(proto::CommitResponse { manifest_seq }))
    }

    async fn stats(
        &self,
        request: Request<proto::StatsRequest>,
    ) -> Result<Response<proto::StatsResponse>, Status> {
        let id = RequestId::of(&request);
        let cache = self
            .with_db(&id, AsyncDb::block_cache_stats)?
            .map_err(|err| self.failed(err, &id))?;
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
    use crate::test_hold::{Hold, LIMIT, within};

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

    /// What a [`Queue`] holds: the messages not read yet, and whether the stream ends after them.
    #[derive(Default)]
    struct Queued {
        messages: VecDeque<proto::PutRequest>,
        ended: bool,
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
    }

    impl Messages for Queue {
        fn next(
            &mut self,
        ) -> impl Future<Output = Result<Option<proto::PutRequest>, Status>> + Send {
            let stream = Arc::clone(&self.0);
            std::future::poll_fn(move |_| {
                let mut queued = stream.lock().unwrap();
                match queued.messages.pop_front() {
                    Some(message) => Poll::Ready(Ok(Some(message))),
                    None if queued.ended => Poll::Ready(Ok(None)),
                    None => Poll::Pending,
                }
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

        within(node.close()).unwrap();
        for (call, stopping) in refusals(&node) {
            assert_not_serving(call, &stopping, "stopping");
        }
        // The close released the database, a refused create made nothing, and a second close has nothing to do:
        // it takes the gate again, which the first gave back (a close that kept it would wait here for ever).
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), Vec::<String>::new());
        db.close().unwrap();
        within(node.close()).unwrap();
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

    /// SPEC §14 (ROADMAP 13.0.50), on the handlers: a write whose job is still queued when the stop reaches its
    /// close is not refused. The close waits for the write gate, so the job runs and its handler answers with the
    /// write's own result, read from a database that is still there; only then is the database closed.
    ///
    /// The order is forced, not raced: the pool's one thread is held, the handler is polled once, which queues its
    /// job behind the held one, and the close is polled, which waits for the handler's permit.
    #[test]
    fn a_write_queued_at_the_close_runs_and_is_answered_with_its_result() {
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
        assert!(close.as_mut().poll(&mut cx).is_pending());
        // The close took the permits no write holds, and waits for the create's: the database is not closed yet,
        // so the create is not answered with a refusal, and a read is still served.
        assert_eq!(node.free_write_permits(), 0);
        assert!(create.as_mut().poll(&mut cx).is_pending());
        within(node.stats(Request::new(proto::StatsRequest {}))).unwrap();
        // A write that comes now is refused: the node is stopping, and the wait for a permit ends at the stop.
        let refused = within(node.commit(Request::new(proto::CommitRequest {}))).unwrap_err();
        assert_not_serving("Commit", &refused, "stopping");

        let put = hold.release();
        let made = within(create).unwrap().into_inner();
        assert!(made.schema_json.contains("made"), "{made:?}");
        within(put).unwrap();
        within(close).unwrap();
        // Closed: nothing is served any more.
        let refused = within(node.stats(Request::new(proto::StatsRequest {}))).unwrap_err();
        assert_not_serving("Stats", &refused, "stopping");
        // The file holds what the create was answered, and the job that was running.
        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["made", "notes"]);
        assert!(db.committed_seq().unwrap() >= made.manifest_seq);
        let notes = db.collection("notes").unwrap();
        assert!(notes.get("held").unwrap().is_some());
        db.close().unwrap();
    }

    /// SPEC §14 (ROADMAP 13.0.50), on the handlers: a write whose job has ended by the time the stop reaches its
    /// close is answered with its result, never with `PERSIA_CLOSED`. The handler reads its answer's
    /// `manifest_seq` while it holds its permit of the write gate, and the close waits for that permit: until the
    /// handler has its answer the database is not closed.
    ///
    /// The order is forced, not raced: the handler is polled once, which queues its job; the job runs to its end,
    /// and a marker job queued behind it tells when; the node is stopped and its close is polled, which cannot end
    /// while the handler has not been polled again.
    #[test]
    fn a_write_applied_before_the_close_is_answered_with_its_result() {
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

        // The create's job has run, and its handler has not been polled since: it holds its permit.
        node.stop();
        let mut close = std::pin::pin!(node.close());
        for _ in 0..3 {
            assert!(
                close.as_mut().poll(&mut cx).is_pending(),
                "the close did not wait for the write's answer"
            );
        }
        let made = within(create).unwrap().into_inner();
        assert!(made.schema_json.contains("made"), "{made:?}");
        within(close).unwrap();

        let db = persia::Db::open(&path).unwrap();
        assert_eq!(db.collection_names().unwrap(), ["made", "notes"]);
        // The seq the create was answered is one the file has: the close's final commit is at least that.
        assert!(db.committed_seq().unwrap() >= made.manifest_seq);
        db.close().unwrap();
    }

    /// The close waits for the handlers that hold a permit, and for those only (ROADMAP 13.0.50): a write whose
    /// handler was dropped, as when its client reset the call, gave its permit back, so it does not hold the stop.
    #[test]
    fn a_write_whose_handler_was_dropped_does_not_hold_the_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, _notes) = node_with_one_thread(&path);

        let mut cx = Context::from_waker(Waker::noop());
        let mut create = node.create_collection(creating_made());
        // Whether the job has ended by this poll or not, the handler holds its permit until it is polled again.
        let first = create.as_mut().poll(&mut cx);
        assert_eq!(
            node.free_write_permits(),
            if first.is_pending() { GATE - 1 } else { GATE }
        );
        drop(create);
        assert_eq!(node.free_write_permits(), GATE);
        within(node.close()).unwrap();
        persia::Db::open(&path).unwrap().close().unwrap();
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
        let limit = Duration::from_secs(60);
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
    const NEVER: Duration = Duration::from_hours(24);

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

    /// ROADMAP 13.0.5, on the `Put` loop (SPEC §12.2): a stream has one batch in flight, its next message is read
    /// only once that batch returned, and its answer is given only after the last batch returned.
    ///
    /// The order is forced, not raced: the pool's one thread is held, and the handler is polled by hand over a
    /// queue. The gate has three permits, so it is not the gate that holds the second message back.
    #[test]
    fn a_put_stream_queues_one_batch_at_a_time_and_answers_after_the_last() {
        let id = RequestId::generate();
        let mut cx = Context::from_waker(Waker::noop());

        // Two messages: the second is not read while the first is put.
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        assert!(node.gate.available_permits() >= 2);
        let hold = Hold::start(&notes);
        let stream = Queue::ended([message("notes", &["d1"]), message("notes", &["d2"])]);
        let mut put = pin!(node.put_stream(&id, stream.clone()));
        assert!(put.as_mut().poll(&mut cx).is_pending());
        assert_eq!(stream.unread(), 1, "the handler asked for one message only");
        // Queued behind the first batch. The second batch is queued only once the first returned, so behind this
        // delete: a handler that had queued both batches would lose `d2` to it.
        let delete = notes.delete("d2");
        within(hold.release()).unwrap();
        let answer = within(put).unwrap();
        within(delete).unwrap();
        assert_eq!(stream.unread(), 0);
        for document in ["d1", "d2"] {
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

    /// SPEC §14 (ROADMAP 13.0.10), ADR-0064 item 13: a call is marked as one that wrote at the moment its write is
    /// queued, and not before, since the stop bound cuts a call that has no such mark: a write that still waits at
    /// the gate has queued nothing, and neither has one that the stop refused. A read never marks its call.
    #[test]
    fn a_call_is_marked_when_its_write_is_queued_and_a_read_never_marks_it() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _notes) = gated_node(&dir.path().join("app.persia"));
        let mut cx = Context::from_waker(Waker::noop());

        // A write at the gate: no mark while it waits, and one from the poll that queues its job.
        let permits = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        let waiting = Arc::new(Call::default());
        let mut commit = pin!(waiting.scope(node.commit(Request::new(proto::CommitRequest {}))));
        assert!(commit.as_mut().poll(&mut cx).is_pending());
        assert!(
            !waiting.has_written(),
            "a write that waits at the gate queued nothing"
        );
        drop(permits);
        // The job is queued in this poll, whether or not it has ended by then.
        let _ = commit.as_mut().poll(&mut cx);
        assert!(waiting.has_written(), "a queued write is not marked");
        within(commit).unwrap();

        // Every write marks its call, and no read does.
        let marked = |call: &Arc<Call>| call.has_written();
        let call = Arc::new(Call::default());
        within(call.scope(node.create_collection(creating_made()))).unwrap();
        assert!(marked(&call), "CreateCollection");
        let call = Arc::new(Call::default());
        within(call.scope(node.drop_collection(dropping_dropped()))).unwrap();
        assert!(marked(&call), "DropCollection");
        let call = Arc::new(Call::default());
        within(call.scope(node.delete(deleting_deleted()))).unwrap();
        assert!(marked(&call), "Delete");
        let call = Arc::new(Call::default());
        within(call.scope(node.put_blob(putting_blob(SENT_BLOB)))).unwrap();
        assert!(marked(&call), "PutBlob");
        let call = Arc::new(Call::default());
        let id = RequestId::generate();
        let stream = Queue::ended([message("notes", &["streamed"])]);
        within(call.scope(node.put_stream(&id, stream))).unwrap();
        assert!(marked(&call), "Put");

        let call = Arc::new(Call::default());
        within(call.scope(node.stats(Request::new(proto::StatsRequest {})))).unwrap();
        within(call.scope(node.search(searching("notes")))).unwrap();
        let listing = Request::new(proto::ListCollectionsRequest { min_seq: 0 });
        within(call.scope(node.list_collections(listing))).unwrap();
        let getting = Request::new(proto::GetRequest {
            collection: "notes".to_owned(),
            id: "unflushed".to_owned(),
            min_seq: 0,
        });
        within(call.scope(node.get(getting))).unwrap();
        assert!(!marked(&call), "a read marked its call");

        // A write that the stop refuses queued nothing.
        node.stop();
        let call = Arc::new(Call::default());
        within(call.scope(node.commit(Request::new(proto::CommitRequest {})))).unwrap_err();
        assert!(!marked(&call), "a refused write is marked");
        within(node.close()).unwrap();
    }

    /// SPEC §12.2 "Load limits" (ROADMAP 13.0.41): every unary handler marks its call as entered when it starts,
    /// which is what ends the request-id service's timing of the request's arrival: a handler that did not would
    /// be cut at the request timeout while its job runs. On a node with no database, so that each handler ends at
    /// once, refused. `Put` takes its stream, which only the transport makes: a system test has a `Put` stream that
    /// outlives the timeout.
    #[test]
    fn every_unary_handler_marks_its_call_as_entered() {
        macro_rules! assert_entered {
            ($node:ident . $handler:ident, $request:ty) => {{
                let call = Arc::new(Call::default());
                let request = Request::new(<$request>::default());
                within(call.scope($node.$handler(request))).unwrap_err();
                assert!(call.has_entered(), stringify!($handler));
            }};
        }
        let node = Node::opening(1);
        assert_entered!(node.create_collection, proto::CreateCollectionRequest);
        assert_entered!(node.list_collections, proto::ListCollectionsRequest);
        assert_entered!(node.drop_collection, proto::DropCollectionRequest);
        assert_entered!(node.delete, proto::DeleteRequest);
        assert_entered!(node.get, proto::GetRequest);
        assert_entered!(node.search, proto::SearchRequest);
        assert_entered!(node.put_blob, proto::PutBlobRequest);
        assert_entered!(node.get_blob, proto::GetBlobRequest);
        assert_entered!(node.commit, proto::CommitRequest);
        assert_entered!(node.stats, proto::StatsRequest);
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
                "a Get response longer than {} bytes: the server sends at most that (--max-response-bytes)",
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
                "a Search response longer than {} bytes: the server sends at most that \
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
    /// SPEC §12.2 "Load limits": the request timeout ends a wait for the write gate and a wait for a stream's next
    /// message, each `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED` and nothing submitted, a `Put` stream's with its
    /// count; and it never ends a job, however long the job takes.
    #[test]
    fn the_request_timeout_ends_a_wait_and_never_a_job() {
        // A wait that the timeout did not end fails its case here, where it would otherwise hang the test.
        async fn soon<F: Future>(waiting: F) -> F::Output {
            tokio::time::timeout(LIMIT, waiting)
                .await
                .expect("the wait did not end at the request timeout")
        }
        #[track_caller]
        fn assert_timed_out(call: &str, refused: &Status, waiting_for: &str) {
            assert_eq!(
                refused.code(),
                Code::DeadlineExceeded,
                "{call}: {refused:?}"
            );
            assert_eq!(error_code(refused), "PERSIA_CANCELLED", "{call}");
            assert_eq!(
                refused.message(),
                format!("waited more than 0 s for {waiting_for} (--request-timeout)"),
                "{call}"
            );
        }
        const TIMEOUT: Duration = Duration::from_millis(50);
        // The timeout is a tokio timer, so these calls run on a runtime with a clock.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let id = RequestId::generate();

        // (a) Writes that wait for the gate: every permit is held for the whole case.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (node, _notes) = gated_node(&path);
        let node = node.timed(TIMEOUT);
        let permits = node
            .gate
            .try_acquire_many(u32::try_from(PERMITS).unwrap())
            .unwrap();
        let before = node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap();
        runtime.block_on(async {
            let refused = soon(node.commit(Request::new(proto::CommitRequest {})))
                .await
                .unwrap_err();
            assert_timed_out("Commit", &refused, "its turn among the writes");
            let refused = soon(node.delete(deleting_deleted())).await.unwrap_err();
            assert_timed_out("Delete", &refused, "its turn among the writes");
            let stream = Queue::open([message("notes", &["second"])]);
            let refused = soon(node.put_stream(&id, stream)).await.unwrap_err();
            assert_timed_out("Put", &refused, "its turn among the writes");
            assert_eq!(put_count(&refused), Some("0"), "{refused:?}");
        });
        drop(permits);
        // Nothing of a wait that timed out was submitted.
        assert_eq!(
            node.with_db(&id, AsyncDb::committed_seq).unwrap().unwrap(),
            before
        );
        block_on(node.close()).unwrap();
        let db = persia::Db::open(&path).unwrap();
        let found = db.collection("notes").unwrap();
        assert!(found.get("second").unwrap().is_none());
        assert!(found.get("deleted").unwrap().is_some());
        db.close().unwrap();

        // (b) A stream whose client sent one message and then nothing: timed from the read of the second.
        let dir = tempfile::tempdir().unwrap();
        let (node, notes) = node_with_one_thread(&dir.path().join("app.persia"));
        let node = node.timed(TIMEOUT);
        let refused = runtime.block_on(async {
            let stream = Queue::open([message("notes", &["a"])]);
            soon(node.put_stream(&id, stream)).await.unwrap_err()
        });
        assert_timed_out("Put", &refused, "the stream's next message");
        assert_eq!(put_count(&refused), Some("1"), "{refused:?}");
        assert!(within(notes.get("a")).unwrap().is_some());

        // (c) A batch queued behind a held job for several timeouts: the job is not timed, and it is answered.
        let hold = Hold::start(&notes);
        runtime.block_on(async {
            let stream = Queue::ended([message("notes", &["b", "c"])]);
            let mut put = pin!(node.put_stream(&id, stream));
            let waited = tokio::time::timeout(TIMEOUT * 6, put.as_mut()).await;
            assert!(waited.is_err(), "the timeout ended a job: {waited:?}");
            within(hold.release()).unwrap();
            soon(put).await.unwrap();
        });
        for document in ["b", "c"] {
            assert!(within(notes.get(document)).unwrap().is_some(), "{document}");
        }
        block_on(node.close()).unwrap();

        // A node with no timeout makes no timer: the other tests here run with no clock.
        assert_eq!(Node::opening(1).request_timeout, None);
    }
    /// SPEC §12.2 "Health" (ROADMAP 13.0.9, 13.0.19): a node is ready only while its database is open, the stop
    /// has not begun, and no call was answered `Poisoned`; a poisoned node stays not ready. That it asks its database
    /// is the system tests' (`resources`), on a database that a real fault poisoned.
    #[test]
    fn a_node_is_ready_only_while_it_serves_and_was_never_poisoned() {
        use persia::ErrorCode;
        let dir = tempfile::tempdir().unwrap();

        let node = Node::opening(GATE);
        assert!(!node.is_ready(), "starting");
        assert!(node.is_alive(), "starting");
        let db = block_on(AsyncDb::open(dir.path().join("a.persia"))).unwrap();
        assert!(node.ready(db).is_none());
        assert!(node.is_ready(), "serving");
        // No other failure makes a node not ready: a request's fault, a fault of the storage, a transient one.
        for code in [
            ErrorCode::NotFound,
            ErrorCode::InvalidArgument,
            ErrorCode::Limit,
            ErrorCode::Io,
            ErrorCode::Corrupt,
            ErrorCode::Transient,
            ErrorCode::Closed,
            ErrorCode::Cancelled,
        ] {
            node.note(code);
            assert!(node.is_ready() && node.is_alive(), "{code:?}");
        }
        // SPEC §12.2 "Health" (ROADMAP 13.0.43): a poisoned node is neither ready nor alive, for as long as it
        // lives.
        node.note(ErrorCode::Poisoned);
        assert!(!node.is_ready() && !node.is_alive(), "poisoned");
        node.note(ErrorCode::NotFound);
        assert!(
            !node.is_ready() && !node.is_alive(),
            "a poisoned node stays so"
        );
        block_on(node.close()).unwrap();
        assert!(!node.is_ready() && !node.is_alive(), "closed");

        let node = Node::opening(GATE);
        let db = block_on(AsyncDb::open(dir.path().join("b.persia"))).unwrap();
        assert!(node.ready(db).is_none());
        node.stop();
        assert!(!node.is_ready(), "stopping");
        // A node that stops, or has stopped, is alive: liveness is about the poison alone.
        assert!(node.is_alive(), "stopping");
        block_on(node.close()).unwrap();
        assert!(node.is_alive(), "closed");
    }

    /// ROADMAP 13.0.9: a server accepts before its open ends, so a stop can come first, and the open's end must not
    /// undo it. A node stopped while it was starting takes its database as a stopping node: reads are served,
    /// writes are refused, and the close closes it. A node whose close has run, or that has a database, takes none.
    #[test]
    fn a_database_that_arrives_after_the_stop_does_not_undo_the_stop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");

        // The stop, then the database.
        let node = Node::opening(GATE);
        node.stop();
        assert!(
            node.ready(block_on(AsyncDb::open(&path)).unwrap())
                .is_none()
        );
        assert!(!node.is_ready());
        let refused = within(node.commit(Request::new(proto::CommitRequest {}))).unwrap_err();
        assert_closed("Commit", &refused, "stopping");
        within(node.stats(Request::new(proto::StatsRequest {}))).unwrap();
        block_on(node.close()).unwrap();
        // The close closed it: its lock is free.
        persia::Db::open(&path).unwrap().close().unwrap();

        // The close, then the database: the node does not take it.
        let node = Node::opening(GATE);
        block_on(node.close()).unwrap();
        let refused = node
            .ready(block_on(AsyncDb::open(&path)).unwrap())
            .expect("a closed node takes no database");
        block_on(refused.close()).unwrap();
        for (call, refused) in refusals(&node) {
            assert_not_serving(call, &refused, "stopping");
        }

        // A second database: the node keeps its first.
        let node = Node::opening(GATE);
        assert!(
            node.ready(block_on(AsyncDb::open(&path)).unwrap())
                .is_none()
        );
        let other = block_on(AsyncDb::open(dir.path().join("other.persia"))).unwrap();
        let refused = node
            .ready(other)
            .expect("a serving node takes no second database");
        block_on(refused.close()).unwrap();
        assert!(node.is_ready());
        block_on(node.close()).unwrap();
    }
}
