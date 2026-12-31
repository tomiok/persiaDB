//! Request ids (SPEC §12.2 "Request ids"; ROADMAP 13.0.8).
//!
//! [`WithRequestId`] wraps the generated service, so every response the service produces carries the id: a
//! success, a failed embedded call, the server's own refusals, and the generated code's answers to a message that
//! does not decode or to an unknown method. It sits inside what tonic adds around a service, so a status tonic
//! makes itself (a client deadline that passed) has no id.
//!
//! The same service turns the transport's refusal of a request message over the request limit into the service's
//! own (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12): [`rewrite_oversize`].
//!
//! It takes in and drops the message of a call it refused at its headers (SPEC §12.2 "Load"; ROADMAP 13.0.54):
//! [`take_in`].
//!
//! It also holds the limit on the calls served at a time (SPEC §12.2 "Load limits") and answers the health checks
//! (SPEC §12.2 "Health"), since it is the one place every request of every connection passes. A call's place goes
//! with its response, whose bytes keep it until they are sent ([`Answer`]; ROADMAP 13.0.47).

use std::fmt;
use std::future::poll_fn;
use std::hash::{BuildHasher as _, RandomState};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::time::{Instant, Sleep};
use tonic::codegen::http::header::{AUTHORIZATION, CONNECTION, CONTENT_TYPE};
use tonic::codegen::http::{HeaderMap, HeaderValue, Request, Response, StatusCode, Version};
use tonic::codegen::{Body, BoxFuture, Bytes, Context, Poll, Service};
use tracing::Instrument as _;

use crate::call::Call;
use crate::incoming::ConnInfo;
use crate::limits::Limits;
use crate::peers::REFUSAL_WAIT;
use crate::security::Auth;
use crate::service::Node;
use crate::unsent::{Answer, Held};
use crate::{headers, health, status};

/// The metadata key of a request id, on a request and on its response.
pub(crate) const KEY: &str = "x-request-id";

/// The most of a refused call's request that is taken in and dropped, in bytes ([`take_in`]).
const REFUSED_BYTES: usize = 64 << 10;

/// How long the request of a refused call may take to arrive before the rest of it is left ([`take_in`]).
const REFUSED_TIME: Duration = Duration::from_secs(1);

/// The id of one call: the client's when it follows the rule, or else one the server made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestId(Arc<str>);

impl RequestId {
    /// The id of the request with these headers: its first `x-request-id` when that is 1 to 128 bytes of
    /// `A`–`Z`, `a`–`z`, `0`–`9`, `-`, `_`, `.` and `:`, and a generated one otherwise. An id that breaks the rule
    /// is replaced, never refused: a call does not fail over a diagnostic. The rule leaves no room for a line
    /// break, a space or a quote, so an id is safe in a log line and in a status message.
    ///
    /// The second value is the length of a client's id that was replaced: all of it that is safe to log.
    fn read(headers: &HeaderMap) -> (Self, Option<usize>) {
        let Some(sent) = headers.get(KEY).map(HeaderValue::as_bytes) else {
            return (Self::generate(), None);
        };
        match headers::request_id(sent) {
            Some(id) => (Self(Arc::from(id)), None),
            None => (Self::generate(), Some(sent.len())),
        }
    }

    /// [`RequestId::read`]'s id, for the tests that need an id of a given text.
    #[cfg(test)]
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        Self::read(headers).0
    }

    /// The id the wrapper put on `request`. A request that did not come through the wrapper (a handler called
    /// directly) gets a generated one.
    ///
    /// Every handler starts with this call, which is why it also marks the call as entered: the request has
    /// arrived, and the wrapper stops timing its arrival (SPEC §12.2 "Load limits"; ROADMAP 13.0.41). A handler
    /// that did not start with it would be cut at the request timeout while it runs.
    pub(crate) fn of<T>(request: &tonic::Request<T>) -> Self {
        Call::entered();
        request
            .extensions()
            .get::<Self>()
            .cloned()
            .unwrap_or_else(Self::generate)
    }

    /// A new id: 32 lowercase hex digits, a nonce of this process and a counter. Unique within the process, and
    /// across processes as far as the nonce is; not secret, and not meant to be.
    pub(crate) fn generate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let count = NEXT.fetch_add(1, Ordering::Relaxed);
        Self(Arc::from(format!("{:016x}{count:016x}", nonce())))
    }

    /// The id's text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// This process's nonce, made once.
fn nonce() -> u64 {
    static NONCE: OnceLock<u64> = OnceLock::new();
    *NONCE.get_or_init(fresh_nonce)
}

/// A nonce: std gives every `RandomState` keys of its own, random per process, so two servers do not make the same
/// ids.
fn fresh_nonce() -> u64 {
    RandomState::new().hash_one(std::process::id())
}

/// The header that carries a call's gRPC code: in a response's headers only when the response is nothing else
/// (Trailers-Only), which is how a status leaves when no response message was sent.
const GRPC_STATUS: &str = "grpc-status";

/// `OUT_OF_RANGE` as `grpc-status` writes it: the code tonic gives a message over its receive limit.
const OUT_OF_RANGE: &[u8] = b"11";

/// Turns the transport's refusal of a request message over the request limit into the service's own (SPEC §12.2
/// "Message sizes"; ADR-0079 item 11): `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and a message that names the limit
/// and its flag. Every other header stays: the `persia-put-count` a `Put` handler added, the content type.
///
/// The condition is the code alone, `OUT_OF_RANGE` in the headers of a response with no `persia-error-code`; the
/// transport's text is never read. That is enough because the receive limit is the one source of that code in this
/// server: no row of the status table has it, and the transport's other source, its send limit, is never set
/// (`serve`). A status the service made has `persia-error-code` and passes as it is, and so does a response that
/// has a body, whose headers hold no status.
pub(crate) fn rewrite_oversize<T>(response: &mut Response<T>, limits: Limits) {
    let headers = response.headers_mut();
    let oversize = headers
        .get(GRPC_STATUS)
        .is_some_and(|code| code.as_bytes() == OUT_OF_RANGE);
    if !oversize || headers.contains_key(status::ERROR_CODE_KEY) {
        return;
    }
    let refusal = limits.request_too_long();
    // The status's own headers replace the transport's code and message. It cannot fail: the message is ASCII.
    if refusal.add_header(headers).is_err() {
        tracing::error!("the refusal of an oversize message did not fit its headers");
        return;
    }
    // tonic leaves its status beside the headers for the layers around a service: they read the same refusal.
    response.extensions_mut().insert(refusal);
}

/// A service that gives each request its [`RequestId`] before `S` sees it, runs the call in a `tracing` span that
/// records the method and the id, and returns the id as `x-request-id` on the response `S` produces. On the way
/// back it also makes the refusal of an oversize request message the service's own ([`rewrite_oversize`]).
#[derive(Clone)]
pub(crate) struct WithRequestId<S> {
    inner: S,
    /// For the request limit, which the refusal of an oversize message names.
    limits: Limits,
    /// The calls the server serves at a time, over all connections (SPEC §12.2 "Load limits"): one permit a call,
    /// tried and never waited for. Shared by every clone, and the transport makes one for each connection.
    calls: Arc<Semaphore>,
    /// The size of `calls`, which the refusal of a call over it names.
    max_calls: usize,
    /// The node whose readiness `/readyz` reports (SPEC §12.2 "Health"); without one the service answers no health
    /// check, and the two paths are the inner service's, as any other.
    node: Option<Arc<Node>>,
    /// What a call must carry (SPEC §12.3): nothing, until [`WithRequestId::authenticated`] says what.
    auth: Auth,
}

impl<S> WithRequestId<S> {
    /// The service around `inner`, with no bound on its calls until [`WithRequestId::at_most`] sets one.
    pub(crate) fn new(inner: S, limits: Limits) -> Self {
        Self {
            inner,
            limits,
            calls: Arc::new(Semaphore::new(Semaphore::MAX_PERMITS)),
            max_calls: Semaphore::MAX_PERMITS,
            node: None,
            auth: Auth::default(),
        }
    }

    /// The service that refuses a call without what `auth` asks for (SPEC §12.3): at its headers, after the health
    /// checks and before anything of the call is read or a place is taken.
    pub(crate) fn authenticated(mut self, auth: Auth) -> Self {
        self.auth = auth;
        self
    }

    /// The service that also answers the health checks, `/livez` and `/readyz`, for `node` (SPEC §12.2 "Health").
    pub(crate) fn probed(mut self, node: Arc<Node>) -> Self {
        self.node = Some(node);
        self
    }

    /// The service that serves at most `max_calls` calls at a time, at least one: `--max-concurrent-requests`.
    pub(crate) fn at_most(mut self, max_calls: usize) -> Self {
        let max_calls = max_calls.clamp(1, Semaphore::MAX_PERMITS);
        self.calls = Arc::new(Semaphore::new(max_calls));
        self.max_calls = max_calls;
        self
    }
}

impl<S> WithRequestId<S> {
    /// The future of a call that is refused at its headers: `refusal`, at once, and what the call still sends is
    /// taken in behind it ([`take_in`]) until the server stops.
    fn refused<ReqBody, ResBody, E>(
        &self,
        request: Request<ReqBody>,
        refusal: Response<ResBody>,
    ) -> BoxFuture<Response<ResBody>, E>
    where
        ReqBody: Body<Data = Bytes> + Send + 'static,
        ReqBody::Error: Send,
        ResBody: Send + 'static,
        E: Send + 'static,
    {
        self.refused_after(None, request, refusal)
    }

    /// The same with `refusal` sent after `wait`, or when the stop begins: a refusal holds no stop (SPEC §14).
    fn refused_after<ReqBody, ResBody, E>(
        &self,
        wait: Option<Duration>,
        request: Request<ReqBody>,
        refusal: Response<ResBody>,
    ) -> BoxFuture<Response<ResBody>, E>
    where
        ReqBody: Body<Data = Bytes> + Send + 'static,
        ReqBody::Error: Send,
        ResBody: Send + 'static,
        E: Send + 'static,
    {
        let body = request.into_body();
        // With nothing more to come, the call ended with its headers.
        let ended = body.is_end_stream();
        if ended && wait.is_none() {
            return Box::pin(std::future::ready(Ok(refusal)));
        }
        let node = self.node.clone();
        Box::pin(async move {
            if !ended {
                // While the refusal waits too: a message left unread holds the connection's window from its other calls.
                let time = wait.unwrap_or_default().saturating_add(REFUSED_TIME);
                tokio::spawn(take_in(body, time, node.clone()));
            }
            if let Some(wait) = wait {
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = stopping(node.as_ref()) => {}
                }
            }
            Ok(refusal)
        })
    }

    /// Authentication (SPEC §12.3; ADR-0080 item 4): the answer of a call that is refused for its credentials,
    /// with its id, and nothing for a call that may run. A call that may run proves its connection's peer, so
    /// nothing replaces the connection from here on (ADR-0080 item 12); on one that was replaced a moment before, the
    /// call is refused as one at the limit on connections is, rather than started on a connection that is ending.
    /// With the answer comes how long it waits: a refusal after many in a row on its connection does (ROADMAP
    /// 13.0.52; ADR-0080 item 13).
    /// The `authorization` header leaves the request here, whatever it held: no handler and nothing after this sees
    /// a key. The cause is logged by its kind.
    fn unauthenticated<ReqBody, ResBody: Default>(
        &self,
        request: &mut Request<ReqBody>,
        span: &tracing::Span,
        id: &RequestId,
    ) -> Option<(Response<ResBody>, Option<Duration>)> {
        let conn = request.extensions().get::<ConnInfo>();
        let certified = conn.is_some_and(|conn| conn.client_cert);
        let peer = conn.and_then(|conn| conn.peer.clone());
        let checked = self.auth.check(request.headers(), certified);
        request.headers_mut().remove(AUTHORIZATION);
        let Err(refused) = checked else {
            if peer.as_ref().is_none_or(|peer| peer.prove()) {
                return None;
            }
            span.in_scope(|| {
                tracing::debug!("refused: the connection gave its place to a new one");
            });
            let refusal = status::reserved(id).into_http();
            return Some((answered(refusal, self.limits, id), None));
        };
        span.in_scope(|| tracing::debug!(cause = refused.kind(), "refused: not authenticated"));
        let refusal = status::unauthenticated(id).into_http();
        let waits = peer.is_some_and(|peer| peer.refuse());
        Some((
            answered(refusal, self.limits, id),
            waits.then_some(REFUSAL_WAIT),
        ))
    }

    /// The answer of a call that nothing serves, whatever it asks, with its id: before it takes a place among the
    /// calls, and before anything of it is read. `reserve` says that its connection is one of the reserve.
    fn not_served<ResBody: Default>(
        &self,
        reserve: bool,
        span: &tracing::Span,
        id: &RequestId,
    ) -> Option<Response<ResBody>> {
        // After the stop bound nothing starts (SPEC §14): the database may still be open, for as long as its close
        // waits for a write in flight, and a call that arrives in that time reads what one a moment later would.
        let refusal = if self.node.as_ref().is_some_and(|node| node.is_past_bound()) {
            span.in_scope(|| tracing::debug!("refused: the stop bound has passed"));
            status::not_serving("stopping", id)
        } else if reserve {
            span.in_scope(|| {
                tracing::debug!("refused: the connection is one of the health checks' reserve");
            });
            status::reserved(id)
        } else {
            return None;
        };
        Some(answered(refusal.into_http(), self.limits, id))
    }
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for WithRequestId<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>>,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
    ReqBody: Body<Data = Bytes> + Send + 'static,
    ReqBody::Error: Send,
    ResBody: Body<Data = Bytes> + Default + Send + Unpin + 'static,
{
    type Response = Response<Answer<ResBody>>;
    type Error = S::Error;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request<ReqBody>) -> Self::Future {
        // A health check first: before the limit on calls, which a probe must not count against or be refused by,
        // and with no span and no id, since a probe is not a call of the service (SPEC §12.2 "Health").
        // A connection of the reserve serves the health checks and nothing else (SPEC §12.2 "Load limits"; ROADMAP
        // 13.0.44): the listener marked it at its accept, and the transport gives the mark to each request.
        let reserve = request
            .extensions()
            .get::<ConnInfo>()
            .is_some_and(|conn| conn.reserve);
        if let Some(node) = &self.node {
            let (method, path) = (request.method(), request.uri().path());
            // Over HTTP/1.1 a connection of the reserve ends with each answer: the next probe makes its own.
            let last = reserve && request.version() != Version::HTTP_2;
            if let Some(answer) =
                health::answer(method, path, || node.is_alive(), || node.is_ready())
            {
                return Box::pin(std::future::ready(Ok(closing(answer, last))));
            }
            // Nothing else is served over HTTP/1: the transport accepts it for the health checks alone, and tonic
            // would run a call over it whatever its content type, so a web page could post one to a server on
            // loopback. A call needs HTTP/2, which no browser speaks in cleartext (SPEC §12.2 "Health").
            if request.version() != Version::HTTP_2 {
                let mut refused = Response::new(Answer::default());
                *refused.status_mut() = StatusCode::HTTP_VERSION_NOT_SUPPORTED;
                return Box::pin(std::future::ready(Ok(closing(refused, last))));
            }
            // And a call has gRPC's content type (SPEC §12.2 "Health"; ADR-0080 item 8). tonic checks none, and a
            // browser speaks HTTP/2 over TLS: it posts a form's content types across origins without asking, with
            // the client certificate it holds, and asks first (a preflight, refused here too) only for a content
            // type like gRPC's. The refusal is plain HTTP, as the one above: no call, no id.
            if !is_grpc(request.headers()) {
                let mut refused = Response::new(Answer::default());
                *refused.status_mut() = StatusCode::UNSUPPORTED_MEDIA_TYPE;
                return self.refused(request, refused);
            }
        }
        let (id, replaced) = RequestId::read(request.headers());
        // An error-level span, so that it exists at every `--log-level`: a failure logged inside it names its call.
        // The path is the client's text, so it is recorded escaped (`?`): a quote, a brace or a control character
        // in it cannot forge a field or break the line. The id needs none: its rule leaves nothing to escape.
        let span = tracing::error_span!("rpc", method = ?request.uri().path(), request_id = %id);
        if let Some(len) = replaced {
            span.in_scope(|| tracing::debug!(len, "replaced an x-request-id that breaks the rule"));
        }
        // Authentication (SPEC §12.3; ADR-0080 item 4): before the two refusals about load below, so that a peer
        // with no key reads the same answer whatever the server's load, and before anything of the call is read.
        if let Some((refusal, wait)) = self.unauthenticated(&mut request, &span, &id) {
            return self.refused_after(wait, request, refusal);
        }
        if let Some(refusal) = self.not_served(reserve, &span, &id) {
            return self.refused(request, refusal);
        }
        // A place among the calls first, tried and never waited for: a call over the limit is answered here, before
        // the service reads anything of it (SPEC §12.2 "Load limits"). Its answer has the id, as every answer has.
        let Ok(place) = Arc::clone(&self.calls).try_acquire_owned() else {
            let refusal = status::overloaded(self.max_calls, &id);
            span.in_scope(|| tracing::debug!("refused: the server is at its limit of calls"));
            let refusal = answered(refusal.into_http(), self.limits, &id);
            return self.refused(request, refusal);
        };
        request.extensions_mut().insert(id.clone());
        let conn = request.extensions().get::<ConnInfo>();
        let unsent = conn.map(|conn| Arc::clone(&conn.unsent));
        let call = self.inner.call(request);
        let limits = self.limits;
        let node = self.node.clone();
        // The response takes the place with it (SPEC §12.2 "Load limits"; ROADMAP 13.0.47), and is late a request
        // timeout from now. A time no clock reaches is none.
        let sent = move |response: Response<ResBody>, timeout: Option<Duration>| {
            let due = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
            let held = Held::new(place, unsent.zip(due));
            response.map(|body| Answer::holding(body, held))
        };
        Box::pin(
            async move {
                // Without a node the service has no stop to race: the call is the inner service's alone.
                let Some(node) = node else {
                    return Ok(sent(answered(call.await?, limits, &id), None));
                };
                let _counted = node.count_call();
                let marks = Arc::new(Call::default());
                let call = marks.scope(call);
                let bound = node.bound_passed();
                tokio::pin!(call, bound);
                // The timer of the request's arrival (SPEC §12.2 "Load limits"; ROADMAP 13.0.41): the transport
                // reads a unary call's message inside `call`, before the handler starts, and nothing else times
                // that read. Made only for a call whose handler has not started at a poll: most have by the
                // first, and need none.
                let timeout = node.request_timeout();
                let mut arrival: Option<Pin<Box<Sleep>>> = None;
                // The call first: one that can answer does, also when the bound passed since it arrived.
                let ended = poll_fn(|cx| {
                    if let Poll::Ready(response) = call.as_mut().poll(cx) {
                        return Poll::Ready(Ended::Answered(response));
                    }
                    if bound.as_mut().poll(cx).is_ready() {
                        return Poll::Ready(Ended::AtTheBound);
                    }
                    if let Some(timeout) = timeout
                        && !marks.has_entered()
                    {
                        let timer =
                            arrival.get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)));
                        if timer.as_mut().poll(cx).is_ready() {
                            return Poll::Ready(Ended::Late(timeout));
                        }
                    }
                    Poll::Pending
                })
                .await;
                let response = match ended {
                    Ended::Answered(response) => response?,
                    // The stop bound passed with the call still open (SPEC §14; ROADMAP 13.0.10). A call that
                    // queued a write is awaited: its job runs to its end, and its own handler answers.
                    Ended::AtTheBound if marks.has_written() => call.await?,
                    // Any other is answered here, and its future dropped: a read that is running is cancelled
                    // by that (ADR-0064 item 13), a wait for the client ends.
                    Ended::AtTheBound => {
                        tracing::debug!("answered at the stop bound: the server is stopping");
                        status::not_serving("stopping", &id).into_http()
                    }
                    // The handler never started, so nothing of the call was submitted.
                    Ended::Late(timeout) => {
                        tracing::debug!(
                            "answered at the request timeout: the request has not arrived"
                        );
                        status::waited_too_long("the call's request", timeout).into_http()
                    }
                };
                Ok(sent(answered(response, limits, &id), timeout))
            }
            .instrument(span),
        )
    }
}

/// Reads the request of a call that was refused at its headers and drops what it reads: at most [`REFUSED_BYTES`],
/// for at most `time`, which ends [`REFUSED_TIME`] after the refusal, and never past the start of the stop, which waits
/// for the call's stream.
///
/// The transport charges a connection for every small DATA frame, and gives the charge back when the frame is read.
/// The message of a refused call often arrives after the refusal, when nothing would read it: h2 (0.4.21) then keeps
/// its charge for as long as the connection lives, and ends the connection at its budget, after some 4 178 refused
/// calls (SPEC §12.2 "Load"; ADR-0079 item 8). It is fixed in h2 and in no release of it yet: this goes when one
/// holds the fix (ROADMAP 13.0.55).
///
/// In a task of its own, beside the answer: the client reads its refusal without sending its message first.
async fn take_in<B: Body<Data = Bytes>>(body: B, time: Duration, node: Option<Arc<Node>>) {
    let mut body = std::pin::pin!(body);
    let read = async {
        let mut left = REFUSED_BYTES;
        // Trailers are the end of a request, and a failure is the end of its stream or of its connection.
        while let Some(Ok(frame)) = poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            let Some(rest) = left.checked_sub(frame.data_ref().map_or(0, Bytes::len)) else {
                break;
            };
            left = rest;
        }
    };
    tokio::select! {
        () = read => {}
        () = tokio::time::sleep(time) => {}
        () = stopping(node.as_ref()) => {}
    }
}

/// Completes once the stop of `node` began; never without a node, which has no stop.
async fn stopping(node: Option<&Arc<Node>>) {
    match node {
        Some(node) => node.stopping().await,
        None => std::future::pending().await,
    }
}

/// gRPC's content type, without what may follow it.
const GRPC_CONTENT_TYPE: &[u8] = b"application/grpc";

/// Whether a request has gRPC's content type (SPEC §12.2 "Health"): `application/grpc` in any case, alone or
/// followed by `+` (a message format, `+proto`) or `;` (a parameter). `application/grpc-web` is another protocol,
/// which this server does not speak. A request with several content types is judged by its first.
fn is_grpc(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(CONTENT_TYPE).map(HeaderValue::as_bytes) else {
        return false;
    };
    let (Some(name), rest) = (
        value.get(..GRPC_CONTENT_TYPE.len()),
        value.get(GRPC_CONTENT_TYPE.len()),
    ) else {
        return false;
    };
    name.eq_ignore_ascii_case(GRPC_CONTENT_TYPE) && matches!(rest, None | Some(b'+' | b';'))
}

/// How the wait for a call ended.
enum Ended<R> {
    /// The call answered: its handler, or the transport before it.
    Answered(R),
    /// The stop bound passed first (SPEC §14).
    AtTheBound,
    /// The request had not arrived when this timeout passed, counted from the call's first poll (SPEC §12.2 "Load
    /// limits").
    Late(Duration),
}

/// `response`, which ends its connection when `last`: an answer over HTTP/1.1 on a connection of the health checks'
/// reserve (SPEC §12.2 "Load limits").
fn closing<B>(mut response: Response<B>, last: bool) -> Response<B> {
    if last {
        response
            .headers_mut()
            .insert(CONNECTION, HeaderValue::from_static("close"));
    }
    response
}

/// `response` as the service sends it: the refusal of an oversize request message made the service's own
/// ([`rewrite_oversize`]), and the call's id as `x-request-id`.
fn answered<B>(mut response: Response<B>, limits: Limits, id: &RequestId) -> Response<B> {
    rewrite_oversize(&mut response, limits);
    // An id is ASCII by its rule, so it is always a header value.
    if let Ok(value) = HeaderValue::from_str(id.as_str()) {
        response.headers_mut().insert(KEY, value);
    }
    response
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use std::collections::HashSet;
    use std::future::Future;

    use tonic::body::Body;

    use super::*;
    use crate::api_keys::ApiKeys;
    use crate::security::Security;

    fn sent(value: &[u8]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(KEY, HeaderValue::from_bytes(value).unwrap());
        headers
    }

    fn is_generated(id: &RequestId) -> bool {
        id.as_str().len() == 32
            && id
                .as_str()
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }

    #[test]
    fn a_clients_id_is_kept_when_it_follows_the_rule() {
        let longest = "x".repeat(128);
        for id in [
            "a",
            "Z",
            "0",
            "-",
            "_",
            ".",
            ":",
            "req-1",
            "4bf92f3577b34da6a3ce929d0e0e4736",
            "550e8400-e29b-41d4-a716-446655440000",
            "tenant_7:job.42",
            longest.as_str(),
        ] {
            let kept = RequestId::from_headers(&sent(id.as_bytes()));
            assert_eq!(kept.as_str(), id);
            assert_eq!(kept.to_string(), id);
        }
    }

    #[test]
    fn an_id_that_breaks_the_rule_is_replaced_not_refused() {
        let too_long = "x".repeat(129);
        for id in [
            &b""[..],
            too_long.as_bytes(),
            b"has space",
            b"tab\there",
            b"quote\"",
            b"semi;colon",
            b"slash/",
            b"plus+",
            b"equals=",
            b"comma,",
            b"percent%0a",
            b"at@",
            b"brace{}",
            b"caf\xc3\xa9",
            b"\xff\xfe",
        ] {
            let made = RequestId::from_headers(&sent(id));
            assert!(is_generated(&made), "{id:?} -> {made}");
        }
        // No id at all, and only the first of several is read.
        assert!(is_generated(&RequestId::from_headers(&HeaderMap::new())));
        let mut headers = sent(b"first");
        headers.append(KEY, HeaderValue::from_static("second"));
        assert_eq!(RequestId::from_headers(&headers).as_str(), "first");
        let mut headers = sent(b"not valid");
        headers.append(KEY, HeaderValue::from_static("second"));
        assert!(is_generated(&RequestId::from_headers(&headers)));
    }

    #[test]
    fn generated_ids_are_32_hex_digits_and_never_repeat() {
        let ids: Vec<RequestId> = (0..10_000).map(|_| RequestId::generate()).collect();
        assert!(ids.iter().all(is_generated));
        let distinct: HashSet<&str> = ids.iter().map(RequestId::as_str).collect();
        assert_eq!(distinct.len(), ids.len());
        // One process, one nonce: the ids differ in their counter half only.
        let nonces: HashSet<&str> = ids.iter().map(|id| id.as_str().split_at(16).0).collect();
        assert_eq!(nonces.len(), 1);
        // A generated id follows the rule a client's must.
        assert!(
            ids.iter()
                .all(|id| headers::request_id(id.as_str().as_bytes()).is_some())
        );
    }

    #[test]
    fn a_request_outside_the_wrapper_still_has_an_id() {
        let mut request = tonic::Request::new(());
        assert!(is_generated(&RequestId::of(&request)));
        request
            .extensions_mut()
            .insert(RequestId(Arc::from("mine")));
        assert_eq!(RequestId::of(&request).as_str(), "mine");
    }
    /// The rule is the wire contract (SPEC §12.2), so every byte is tried: alone, and inside an id that is
    /// otherwise kept.
    #[test]
    fn exactly_the_bytes_of_the_rule_are_kept() {
        for byte in 0..=u8::MAX {
            let allowed = byte.is_ascii_uppercase()
                || byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || b"-_.:".contains(&byte);
            assert_eq!(
                headers::request_id(&[byte]).is_some(),
                allowed,
                "{byte:#04x}"
            );
            assert_eq!(
                headers::request_id(&[b'a', byte, b'z']).is_some(),
                allowed,
                "{byte:#04x} inside"
            );
            // Through the headers too, for every byte a header value can hold.
            let Ok(value) = HeaderValue::from_bytes(&[b'a', byte, b'z']) else {
                assert!(!allowed, "{byte:#04x}");
                continue;
            };
            let mut headers = HeaderMap::new();
            headers.insert(KEY, value);
            let (id, replaced) = RequestId::read(&headers);
            if allowed {
                assert_eq!(id.as_str().as_bytes(), [b'a', byte, b'z']);
                assert_eq!(replaced, None);
            } else {
                assert!(is_generated(&id), "{byte:#04x} -> {id}");
                assert_eq!(replaced, Some(3), "{byte:#04x}");
            }
        }
        assert_eq!(
            RequestId::read(&HeaderMap::new()).1,
            None,
            "no id is not a replaced id"
        );
        assert_eq!(RequestId::read(&sent(b"")).1, Some(0));
    }

    /// Two processes do not make the same ids: a nonce is new each time it is made, and `nonce` keeps one.
    #[test]
    fn a_nonce_is_random_and_made_once() {
        assert_ne!(fresh_nonce(), fresh_nonce());
        assert_eq!(nonce(), nonce());
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// A service that logs one line while it answers, as a handler does: an error when it is `failing`.
    #[derive(Clone)]
    struct Logs {
        failing: bool,
    }

    impl Service<Request<Body>> for Logs {
        type Response = Response<Body>;
        type Error = std::convert::Infallible;
        type Future = BoxFuture<Self::Response, Self::Error>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: Request<Body>) -> Self::Future {
            let seen = request.extensions().get::<RequestId>().cloned();
            let failing = self.failing;
            Box::pin(async move {
                if failing {
                    tracing::error!("the stub fails");
                } else {
                    tracing::info!(seen = ?seen.map(|id| id.to_string()), "the stub answers");
                }
                Ok(Response::new(Body::default()))
            })
        }
    }

    fn called(path: &str, id: Option<&[u8]>) -> Response<Answer<Body>> {
        called_on(Logs { failing: false }, path, id)
    }

    fn called_on(service: Logs, path: &str, id: Option<&[u8]>) -> Response<Answer<Body>> {
        let mut request = Request::new(Body::default());
        *request.uri_mut() = path.parse().unwrap();
        if let Some(id) = id {
            request
                .headers_mut()
                .insert(KEY, HeaderValue::from_bytes(id).unwrap());
        }
        block_on(WithRequestId::new(service, Limits::DEFAULT).call(request)).unwrap()
    }

    fn id_of<T>(response: &Response<T>) -> String {
        let mut ids = response.headers().get_all(KEY).iter();
        let id = ids.next().unwrap().to_str().unwrap().to_owned();
        assert!(ids.next().is_none(), "one id");
        id
    }

    /// SPEC §12.2: the call's span records the id, so every line logged while the call runs names its method and
    /// its id, and the response carries the same id.
    #[test]
    fn a_call_runs_in_a_span_that_records_its_method_and_its_id() {
        crate::test_log::capture();
        let response = called("/persia.v1.PersiaService/Stats", Some(b"span-test-kept"));
        assert_eq!(id_of(&response), "span-test-kept");
        let lines = crate::test_log::lines("span-test-kept");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].contains(
                r#"rpc{method="/persia.v1.PersiaService/Stats" request_id=span-test-kept}"#
            ),
            "{lines:#?}"
        );
        assert!(lines[0].contains("the stub answers"), "{lines:#?}");
        assert!(
            lines[0].contains(r#"seen=Some("span-test-kept")"#),
            "the service saw the id: {lines:#?}"
        );
    }

    /// The span exists at every log level: under `--log-level error` a failure's line still names the method and
    /// the id (SPEC §12.2).
    #[test]
    fn the_span_is_there_when_only_errors_are_logged() {
        let (response, log) = crate::test_log::at_error_level(|| {
            called_on(
                Logs { failing: true },
                "/persia.v1.PersiaService/Commit",
                Some(b"span-test-errors"),
            )
        });
        assert_eq!(id_of(&response), "span-test-errors");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 1, "{lines:#?}");
        let line = lines.first().unwrap();
        assert!(line.contains("ERROR"), "{line}");
        assert!(
            line.contains(
                r#"rpc{method="/persia.v1.PersiaService/Commit" request_id=span-test-errors}: "#
            ),
            "{line}"
        );
        assert!(line.contains("the stub fails"), "{line}");
    }

    /// A replaced id is said once, at debug, inside the call's span: with the id that replaced it and the length
    /// of the client's, never its text.
    #[test]
    fn a_replaced_id_is_logged_with_its_length_under_the_new_id() {
        crate::test_log::capture();
        let response = called(
            "/persia.v1.PersiaService/Commit",
            Some(b"not valid: {only-here}"),
        );
        let id = id_of(&response);
        assert!(is_generated(&RequestId(Arc::from(id.as_str()))), "{id}");
        let lines = crate::test_log::lines(&id);
        assert_eq!(lines.len(), 2, "{lines:#?}");
        assert!(lines[0].contains("DEBUG"), "{lines:#?}");
        assert!(
            lines[0].contains("replaced an x-request-id that breaks the rule len=22"),
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .all(|line| line.contains(&format!("request_id={id}}}")))
        );
        assert!(
            crate::test_log::lines("only-here").is_empty(),
            "the client's text is not logged"
        );
    }

    /// The path is the client's text: it is logged escaped, so it cannot close the span's fields or forge one.
    #[test]
    fn a_hostile_path_cannot_forge_a_log_field() {
        crate::test_log::capture();
        let response = called(
            "/x\"}:%20ERROR%20forged{request_id=\"evil",
            Some(b"span-test-hostile"),
        );
        assert_eq!(id_of(&response), "span-test-hostile");
        let lines = crate::test_log::lines("span-test-hostile");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].contains(
                r#"rpc{method="/x\"}:%20ERROR%20forged{request_id=\"evil" request_id=span-test-hostile}"#
            ),
            "{lines:#?}"
        );
    }

    /// The generated service answers some requests itself, before any handler: an unknown method, a request with
    /// no message. Those answers carry the id too, which a handler's helper could not give them.
    #[test]
    fn the_generated_services_own_answers_carry_the_id() {
        use persia_proto::v1::persia_service_server::PersiaServiceServer;

        use crate::service::Node;

        let service =
            WithRequestId::new(PersiaServiceServer::new(Node::opening(1)), Limits::DEFAULT);
        let answer = |path: &str, id: &str| {
            let request = Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/grpc")
                .header(KEY, id)
                .body(Body::default())
                .unwrap();
            block_on(service.clone().call(request)).unwrap()
        };
        let status = |response: &Response<Answer<Body>>| {
            response
                .headers()
                .get("grpc-status")
                .map(|code| code.to_str().unwrap().to_owned())
        };

        let unknown = answer("/persia.v1.PersiaService/NoSuchCall", "own-unknown");
        assert_eq!(status(&unknown).as_deref(), Some("12"), "UNIMPLEMENTED");
        assert_eq!(id_of(&unknown), "own-unknown");
        assert!(unknown.headers().get("persia-error-code").is_none());

        let other = answer("/another.Service/Stats", "own-other");
        assert_eq!(status(&other).as_deref(), Some("12"), "UNIMPLEMENTED");
        assert_eq!(id_of(&other), "own-other");

        let empty = answer("/persia.v1.PersiaService/Stats", "own-empty");
        assert_eq!(
            status(&empty).as_deref(),
            Some("13"),
            "INTERNAL: no message"
        );
        assert_eq!(id_of(&empty), "own-empty");
        assert!(empty.headers().get("persia-error-code").is_none());
    }

    /// The wrapper adds the id to a response and takes nothing from it: a status keeps its code, its embedded code
    /// and the count of a `Put` (SPEC §12.2; ROADMAP 13.0.5) beside the id. A `Put` stream of no message, to a
    /// node that is starting: the handler's refusal, with the count of a stream that put nothing.
    #[test]
    fn the_wrapper_keeps_a_statuss_metadata() {
        use persia_proto::v1::persia_service_server::PersiaServiceServer;

        use crate::service::Node;

        let service =
            WithRequestId::new(PersiaServiceServer::new(Node::opening(1)), Limits::DEFAULT);
        let request = Request::builder()
            .method("POST")
            .uri("/persia.v1.PersiaService/Put")
            .header("content-type", "application/grpc")
            .header(KEY, "kept-put")
            .body(Body::default())
            .unwrap();
        let response = block_on(service.clone().call(request)).unwrap();
        let header = |name: &str| {
            let mut values = response.headers().get_all(name).iter();
            let value = values
                .next()
                .map(|value| value.to_str().unwrap().to_owned());
            assert!(values.next().is_none(), "{name} twice");
            value
        };
        assert_eq!(header("grpc-status").as_deref(), Some("14"), "UNAVAILABLE");
        assert_eq!(
            header("persia-error-code").as_deref(),
            Some("PERSIA_CLOSED")
        );
        assert_eq!(header("persia-put-count").as_deref(), Some("0"));
        assert_eq!(id_of(&response), "kept-put");
        // The message as it travels, percent-encoded: it names the id the response carries.
        assert_eq!(
            header("grpc-message").as_deref(),
            Some("PERSIA_CLOSED:%20the%20server%20is%20starting%20(request%20id%20kept-put)")
        );
    }
    /// A response that is only a status, as tonic sends a refusal made before any response message: the status in
    /// the headers, with these other headers beside it.
    fn refused(status: &tonic::Status, others: &[(&'static str, &'static str)]) -> Response<()> {
        let mut response = status.clone().into_http::<()>();
        for (name, value) in others {
            response
                .headers_mut()
                .insert(*name, HeaderValue::from_static(value));
        }
        response
    }

    /// Every header of `response` as text, in name order: what a rewrite may or may not have touched.
    fn headers_of<T>(response: &Response<T>) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect();
        headers.sort();
        headers
    }

    /// The text tonic 0.14 gives a message over its receive limit. The rewrite never reads it: the tests pass it so
    /// that a status is the one the transport makes.
    const TONICS: &str = "Error, decoded message length too large: found 17825793 bytes, the limit is: 17825792 bytes";

    /// SPEC §12.2 "Message sizes" (ROADMAP 13.0.12): the transport's refusal of a message over the request limit,
    /// `OUT_OF_RANGE` with no `persia-error-code`, leaves as the service's own: `RESOURCE_EXHAUSTED` with
    /// `PERSIA_LIMIT` and a message that names the limit and the flag, not the length the message declared. The
    /// other headers stay, a `Put` status's count among them.
    #[test]
    fn an_oversize_refusal_becomes_the_services_own_and_keeps_its_other_headers() {
        let limits = Limits::new(2_048, 4_096);
        let mut response = refused(
            &tonic::Status::out_of_range(TONICS),
            &[("persia-put-count", "12"), (KEY, "kept-id")],
        );
        rewrite_oversize(&mut response, limits);

        let said = "a request message longer than 2048 bytes: the server reads at most that \
                    (--max-request-bytes)";
        assert_eq!(
            headers_of(&response),
            [
                ("content-type".to_owned(), "application/grpc".to_owned()),
                (
                    "grpc-message".to_owned(),
                    "a%20request%20message%20longer%20than%202048%20bytes:%20the%20server%20reads%20at%20most\
                     %20that%20(--max-request-bytes)"
                        .to_owned()
                ),
                ("grpc-status".to_owned(), "8".to_owned()),
                ("persia-error-code".to_owned(), "PERSIA_LIMIT".to_owned()),
                ("persia-put-count".to_owned(), "12".to_owned()),
                (KEY.to_owned(), "kept-id".to_owned()),
            ]
        );
        // As a client reads it, and as a layer around the service finds it beside the headers.
        let read = tonic::Status::from_header_map(response.headers()).unwrap();
        assert_eq!(read.code(), tonic::Code::ResourceExhausted);
        assert_eq!(read.message(), said);
        assert!(!read.message().contains("17825793"), "{read:?}");
        let beside = response.extensions().get::<tonic::Status>().unwrap();
        assert_eq!(beside.code(), tonic::Code::ResourceExhausted);
        assert_eq!(beside.message(), said);

        // The message names the limit of the server that refused.
        let mut default = refused(&tonic::Status::out_of_range(TONICS), &[]);
        rewrite_oversize(&mut default, Limits::DEFAULT);
        let read = tonic::Status::from_header_map(default.headers()).unwrap();
        assert_eq!(
            read.message(),
            "a request message longer than 17825792 bytes: the server reads at most that \
             (--max-request-bytes)"
        );

        // By the code alone: whatever the transport's text is, or with none.
        for text in ["", "another wording"] {
            let mut response = refused(&tonic::Status::out_of_range(text), &[]);
            rewrite_oversize(&mut response, limits);
            let read = tonic::Status::from_header_map(response.headers()).unwrap();
            assert_eq!(read.code(), tonic::Code::ResourceExhausted, "{text:?}");
            assert_eq!(read.message(), said, "{text:?}");
        }
    }

    /// The rewrite's condition is exact: `OUT_OF_RANGE` with a `persia-error-code` passes unchanged (a status the
    /// service made, should it ever make one of that code), and so does every other code, with or without the key.
    #[test]
    fn only_an_out_of_range_without_an_error_code_is_rewritten() {
        let limits = Limits::new(2_048, 4_096);
        let unchanged = |response: Response<()>, what: &str| {
            let before = headers_of(&response);
            let mut response = response;
            rewrite_oversize(&mut response, limits);
            assert_eq!(headers_of(&response), before, "{what}");
        };

        let keyed = refused(
            &tonic::Status::out_of_range(TONICS),
            &[
                ("persia-error-code", "PERSIA_INVALID_ARGUMENT"),
                ("persia-put-count", "3"),
            ],
        );
        unchanged(keyed, "OUT_OF_RANGE with a persia-error-code");

        for code in 0..=16 {
            let code = tonic::Code::from_i32(code);
            if code == tonic::Code::OutOfRange {
                continue;
            }
            let plain = tonic::Status::new(code, TONICS);
            unchanged(refused(&plain, &[]), &format!("{code:?}"));
            let keyed = refused(&plain, &[("persia-error-code", "PERSIA_LIMIT")]);
            unchanged(keyed, &format!("{code:?} with a persia-error-code"));
        }

        // A `grpc-status` that only starts or ends like 11, or is not a number at all.
        for code in ["1", "110", "011", "11 ", "eleven", ""] {
            let mut response = Response::new(());
            response
                .headers_mut()
                .insert(GRPC_STATUS, HeaderValue::from_str(code).unwrap());
            unchanged(response, code);
        }
    }

    /// A response with a message has no status in its headers: nothing of it is touched, whatever its headers say
    /// otherwise.
    #[test]
    fn a_response_with_no_status_in_its_headers_is_untouched() {
        let limits = Limits::new(2_048, 4_096);
        let mut response = Response::new(());
        response
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/grpc"));
        response
            .headers_mut()
            .insert("persia-put-count", HeaderValue::from_static("11"));
        let before = headers_of(&response);
        rewrite_oversize(&mut response, limits);
        assert_eq!(headers_of(&response), before);
        assert!(response.extensions().get::<tonic::Status>().is_none());

        let mut empty = Response::new(());
        rewrite_oversize(&mut empty, limits);
        assert!(empty.headers().is_empty());
    }

    /// Through the service, as a call leaves it: a refusal of an oversize message gets the call's id and the
    /// service's code, in one response.
    #[test]
    fn the_wrapper_rewrites_an_oversize_refusal_and_adds_the_id() {
        #[derive(Clone)]
        struct Oversize;

        impl Service<Request<Body>> for Oversize {
            type Response = Response<Body>;
            type Error = std::convert::Infallible;
            type Future = BoxFuture<Self::Response, Self::Error>;

            fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
                Poll::Ready(Ok(()))
            }

            fn call(&mut self, _: Request<Body>) -> Self::Future {
                Box::pin(async { Ok(tonic::Status::out_of_range(TONICS).into_http::<Body>()) })
            }
        }

        let mut request = Request::new(Body::default());
        request
            .headers_mut()
            .insert(KEY, HeaderValue::from_static("oversize-7"));
        let limits = Limits::new(1_024, 1_024);
        let response = block_on(WithRequestId::new(Oversize, limits).call(request)).unwrap();
        assert_eq!(id_of(&response), "oversize-7");
        let read = tonic::Status::from_header_map(response.headers()).unwrap();
        assert_eq!(read.code(), tonic::Code::ResourceExhausted);
        assert_eq!(
            read.metadata()
                .get("persia-error-code")
                .unwrap()
                .to_str()
                .unwrap(),
            "PERSIA_LIMIT"
        );
        assert_eq!(
            read.message(),
            "a request message longer than 1024 bytes: the server reads at most that (--max-request-bytes)"
        );
    }
    /// SPEC §12.2 "Load limits": a call over the limit is answered at once, `UNAVAILABLE` with `PERSIA_TRANSIENT`
    /// and its request id, and never reaches the service; a call that ended gives its place back; and the limit is
    /// one for every clone, as the transport makes a clone for each connection.
    #[test]
    fn a_call_over_the_limit_is_refused_at_once_and_never_reaches_the_service() {
        /// A service that counts its calls and never answers one.
        #[derive(Clone)]
        struct Never(Arc<AtomicU64>);

        impl Service<Request<Body>> for Never {
            type Response = Response<Body>;
            type Error = std::convert::Infallible;
            type Future = BoxFuture<Self::Response, Self::Error>;

            fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
                Poll::Ready(Ok(()))
            }

            fn call(&mut self, _: Request<Body>) -> Self::Future {
                self.0.fetch_add(1, Ordering::Relaxed);
                Box::pin(std::future::pending())
            }
        }

        let reached = Arc::new(AtomicU64::new(0));
        let mut service =
            WithRequestId::new(Never(Arc::clone(&reached)), Limits::DEFAULT).at_most(2);
        let mut another_connection = service.clone();
        let request = |id: &'static str| {
            let mut request = Request::new(Body::default());
            *request.uri_mut() = "/persia.v1.PersiaService/Commit".parse().unwrap();
            request
                .headers_mut()
                .insert(KEY, HeaderValue::from_static(id));
            request
        };
        let first = service.call(request("first"));
        let second = another_connection.call(request("second"));
        assert_eq!(reached.load(Ordering::Relaxed), 2);

        for _ in 0..3 {
            let refused = block_on(service.call(request("third"))).unwrap();
            let header = |name: &str| refused.headers().get(name).unwrap().to_str().unwrap();
            assert_eq!(header(GRPC_STATUS), "14", "UNAVAILABLE");
            assert_eq!(header(status::ERROR_CODE_KEY), "PERSIA_TRANSIENT");
            assert_eq!(id_of(&refused), "third");
            assert!(
                header("grpc-message").contains("concurrent%20calls,%202%20")
                    || header("grpc-message").contains("concurrent calls, 2 "),
                "{}",
                header("grpc-message")
            );
        }
        assert_eq!(
            reached.load(Ordering::Relaxed),
            2,
            "a refused call was served"
        );

        // A call that ended, here one whose client went away, gives its place back.
        drop(first);
        let third = another_connection.call(request("third"));
        assert_eq!(reached.load(Ordering::Relaxed), 3);
        drop((second, third));

        // A limit of none would refuse every call: it is one.
        let mut one = WithRequestId::new(Never(Arc::clone(&reached)), Limits::DEFAULT).at_most(0);
        let held = one.call(request("held"));
        assert_eq!(reached.load(Ordering::Relaxed), 4);
        let refused = block_on(one.call(request("over"))).unwrap();
        assert_eq!(refused.headers().get(GRPC_STATUS).unwrap(), "14");
        drop(held);
    }

    /// A service whose call waits until it is released, and then answers with a header of its own. When `writes`,
    /// the call marks itself as one that queued a write first, as `Node::write` does. `dropped` counts the calls
    /// whose future was dropped, answered or not.
    #[derive(Clone)]
    struct Waits {
        writes: bool,
        /// When set, the call's handler starts once this is notified: until then the stub is the transport that
        /// still reads the request. When not, the handler never starts.
        enters: Option<Arc<tokio::sync::Notify>>,
        released: Arc<tokio::sync::Notify>,
        dropped: Arc<AtomicU64>,
    }

    struct CountsItsDrop(Arc<AtomicU64>);

    impl Drop for CountsItsDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    impl Waits {
        fn new(writes: bool) -> Self {
            Self {
                writes,
                enters: None,
                released: Arc::new(tokio::sync::Notify::new()),
                dropped: Arc::new(AtomicU64::new(0)),
            }
        }
    }

    impl Service<Request<Body>> for Waits {
        type Response = Response<Body>;
        type Error = std::convert::Infallible;
        type Future = BoxFuture<Self::Response, Self::Error>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, _: Request<Body>) -> Self::Future {
            let (writes, released) = (self.writes, Arc::clone(&self.released));
            let enters = self.enters.clone();
            let dropped = CountsItsDrop(Arc::clone(&self.dropped));
            Box::pin(async move {
                let _dropped = dropped;
                if let Some(enters) = enters {
                    enters.notified().await;
                    Call::entered();
                }
                if writes {
                    Call::wrote();
                }
                released.notified().await;
                let mut response = Response::new(Body::default());
                response
                    .headers_mut()
                    .insert("its-own", HeaderValue::from_static("answer"));
                Ok(response)
            })
        }
    }

    fn commit_request(id: &'static str) -> Request<Body> {
        let mut request = Request::new(Body::default());
        // A call is HTTP/2: the service refuses any other version before it is one (SPEC §12.2 "Health").
        *request.version_mut() = Version::HTTP_2;
        *request.uri_mut() = "/persia.v1.PersiaService/Commit".parse().unwrap();
        // And has gRPC's content type: the service refuses any other (SPEC §12.2 "Health").
        request
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/grpc"));
        request
            .headers_mut()
            .insert(KEY, HeaderValue::from_static(id));
        request
    }

    /// The answer of `call`, which must be ready within a few polls: a test never awaits a call that a defect could
    /// leave pending, since that would hang the test binary instead of failing the test.
    #[track_caller]
    fn now<F: Future + Unpin>(call: &mut F) -> F::Output {
        let mut cx = Context::from_waker(std::task::Waker::noop());
        for _ in 0..3 {
            if let Poll::Ready(answer) = Pin::new(&mut *call).poll(&mut cx) {
                return answer;
            }
        }
        panic!("the call did not answer");
    }

    /// Polls `call` a few times with a waker that wakes nobody: whether it is still pending.
    fn is_pending<F: Future + Unpin>(call: &mut F) -> bool {
        let mut cx = Context::from_waker(std::task::Waker::noop());
        (0..3).all(|_| Pin::new(&mut *call).poll(&mut cx).is_pending())
    }

    /// SPEC §14 (ROADMAP 13.0.10): at the stop bound, and not at the stop, the service answers a call that is still
    /// open and queued no write: `UNAVAILABLE` as `PERSIA_CLOSED` with the call's id. The call's future is dropped,
    /// which is what cancels a read that is running. A call that arrives after the bound is answered the same way, and
    /// never reaches the service.
    #[test]
    fn a_call_left_at_the_bound_is_answered_closed_and_dropped() {
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(false);
        let dropped = Arc::clone(&waits.dropped);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT).probed(Arc::clone(&node));
        block_on(async {
            let mut call = service.call(commit_request("left"));
            assert!(is_pending(&mut call));
            node.stop();
            assert!(is_pending(&mut call), "the stop alone cuts no call");
            assert_eq!(dropped.load(Ordering::Relaxed), 0);

            node.pass_bound();
            for (mut call, id) in [
                (call, "left"),
                (service.call(commit_request("late")), "late"),
            ] {
                let answered = now(&mut call).unwrap();
                let header = |name: &str| answered.headers().get(name).unwrap().to_str().unwrap();
                assert_eq!(header(GRPC_STATUS), "14", "UNAVAILABLE");
                assert_eq!(header(status::ERROR_CODE_KEY), "PERSIA_CLOSED");
                assert_eq!(id_of(&answered), id);
                assert!(answered.headers().get("its-own").is_none());
            }
            assert_eq!(
                dropped.load(Ordering::Relaxed),
                1,
                "the call in flight was dropped, and the late one never began"
            );
        });
    }

    /// SPEC §14, ADR-0064 item 13: a call that queued a write is not cut at the bound. Its job runs to its end, so
    /// the service awaits the call, however long that takes, and sends the call's own answer.
    #[test]
    fn a_call_that_queued_a_write_is_awaited_past_the_bound() {
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(true);
        let (released, dropped) = (Arc::clone(&waits.released), Arc::clone(&waits.dropped));
        let mut service = WithRequestId::new(waits, Limits::DEFAULT).probed(Arc::clone(&node));
        block_on(async {
            let mut call = service.call(commit_request("writing"));
            assert!(is_pending(&mut call));
            node.stop();
            node.pass_bound();
            assert!(
                is_pending(&mut call),
                "a write that started was cut at the bound"
            );
            assert_eq!(dropped.load(Ordering::Relaxed), 0);

            released.notify_one();
            let answered = now(&mut call).unwrap();
            assert_eq!(answered.headers().get("its-own").unwrap(), "answer");
            assert!(answered.headers().get(GRPC_STATUS).is_none());
            assert_eq!(id_of(&answered), "writing");
        });
    }

    /// A call in flight that can answer when the bound passes does: the service polls the call before it looks at
    /// the bound, so the handler's own answer (a refusal with a `Put` stream's count, a read served from memory) is
    /// the one that is sent.
    #[test]
    fn a_call_that_can_answer_is_not_cut_at_the_bound() {
        for _ in 0..100 {
            let node = Arc::new(Node::opening(1));
            let mut service = WithRequestId::new(Logs { failing: false }, Limits::DEFAULT)
                .probed(Arc::clone(&node));
            let call = service.call(commit_request("answers"));
            node.stop();
            node.pass_bound();
            let answered = block_on(call).unwrap();
            assert!(answered.headers().get(GRPC_STATUS).is_none());
            assert_eq!(id_of(&answered), "answers");
        }
    }

    /// SPEC §14: a call that arrives after the bound is refused at its headers, also one its handler could answer
    /// at once and also at the limit on calls. The stop alone refuses none here: that is the handlers' part.
    #[test]
    fn a_call_that_arrives_after_the_bound_never_reaches_the_service() {
        let node = Arc::new(Node::opening(1));
        let stub = SeesHeaders::default();
        let seen = Arc::clone(&stub.0);
        let mut service = WithRequestId::new(stub, Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::clone(&node))
            .at_most(1);
        let bearer = format!("Bearer {TEST_KEY}");
        let mut answer = |id: &'static str, values: &[&str]| {
            let request = with_authorization(commit_request(id), values);
            let answer = block_on(service.call(request)).unwrap();
            assert_eq!(id_of(&answer), id);
            let code = answer.headers().get(status::ERROR_CODE_KEY)?;
            Some(code.to_str().unwrap().to_owned())
        };
        node.stop();
        assert_eq!(answer("during-the-stop", &[&bearer]), None, "served");
        node.pass_bound();
        for _ in 0..3 {
            let code = answer("after-the-bound", &[&bearer]);
            assert_eq!(code.as_deref(), Some("PERSIA_CLOSED"));
        }
        // A peer with no key is told of the key, as at any other time.
        let code = answer("after-with-no-key", &[]);
        assert_eq!(code.as_deref(), Some("PERSIA_UNAUTHENTICATED"));
        assert_eq!(
            seen.lock().unwrap().len(),
            1,
            "one call reached the service"
        );
    }

    /// The request timeout of the tests that need a clock: short, and several of it is still short.
    const ARRIVAL: Duration = Duration::from_millis(50);

    fn with_a_clock<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// SPEC §12.2 "Load limits" (ROADMAP 13.0.41): a call whose handler has not started when the request timeout
    /// has passed, because the transport is still reading its request, is answered `DEADLINE_EXCEEDED` as
    /// `PERSIA_CANCELLED` with its id. Its future is dropped and its place among the calls is given back.
    #[test]
    fn a_call_whose_request_never_arrives_is_answered_at_the_request_timeout() {
        let node = Arc::new(Node::opening(1).timed(ARRIVAL));
        let waits = Waits::new(false);
        let dropped = Arc::clone(&waits.dropped);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT)
            .at_most(1)
            .probed(Arc::clone(&node));
        with_a_clock(async {
            let started = std::time::Instant::now();
            let call = service.call(commit_request("late"));
            let answered = tokio::time::timeout(crate::test_hold::LIMIT, call)
                .await
                .expect("the request timeout did not end the call")
                .unwrap();
            assert!(started.elapsed() >= ARRIVAL, "answered early");
            let header = |name: &str| answered.headers().get(name).unwrap().to_str().unwrap();
            assert_eq!(header(GRPC_STATUS), "4", "DEADLINE_EXCEEDED");
            assert_eq!(header(status::ERROR_CODE_KEY), "PERSIA_CANCELLED");
            assert_eq!(id_of(&answered), "late");
            assert!(answered.headers().get("its-own").is_none());
            assert_eq!(dropped.load(Ordering::Relaxed), 1, "the call was dropped");
            // The one place is free again: the next call is taken, not refused.
            let mut next = service.call(commit_request("next"));
            assert!(is_pending(&mut next), "the place was not given back");
        });
    }

    /// The timeout bounds the arrival of the request and nothing after it: a call whose handler started is never
    /// cut by it, whether the handler started before the timer was made or while it ran. A job is never timed
    /// (ADR-0064).
    #[test]
    fn a_call_whose_handler_started_is_not_cut_by_the_request_timeout() {
        // Started at the first poll: no timer is made, which a runtime without a clock shows, since making one
        // there panics.
        let node = Arc::new(Node::opening(1).timed(Duration::from_millis(1)));
        let mut waits = Waits::new(false);
        let enters = Arc::new(tokio::sync::Notify::new());
        enters.notify_one();
        waits.enters = Some(enters);
        let released = Arc::clone(&waits.released);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT).probed(Arc::clone(&node));
        block_on(async {
            let mut call = service.call(commit_request("at once"));
            assert!(is_pending(&mut call));
            released.notify_one();
            let answered = now(&mut call).unwrap();
            assert_eq!(answered.headers().get("its-own").unwrap(), "answer");
        });

        // Started while the timer ran: the timer passes, and the call goes on.
        let node = Arc::new(Node::opening(1).timed(ARRIVAL));
        let mut waits = Waits::new(false);
        let enters = Arc::new(tokio::sync::Notify::new());
        waits.enters = Some(Arc::clone(&enters));
        let (released, dropped) = (Arc::clone(&waits.released), Arc::clone(&waits.dropped));
        let mut service = WithRequestId::new(waits, Limits::DEFAULT).probed(Arc::clone(&node));
        with_a_clock(async {
            let mut call = service.call(commit_request("meanwhile"));
            assert!(is_pending(&mut call));
            enters.notify_one();
            let waited = tokio::time::timeout(ARRIVAL * 6, &mut call).await;
            assert!(
                waited.is_err(),
                "the timeout ended a call whose handler runs"
            );
            assert_eq!(dropped.load(Ordering::Relaxed), 0);
            released.notify_one();
            let answered = now(&mut call).unwrap();
            assert_eq!(answered.headers().get("its-own").unwrap(), "answer");
            assert!(answered.headers().get(GRPC_STATUS).is_none());
        });
    }

    /// The calls in flight are counted for the stop (SPEC §14), from the call to its answer or its drop, and a
    /// health check is not one.
    #[test]
    fn a_call_is_counted_until_it_is_answered_or_dropped() {
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(false);
        let released = Arc::clone(&waits.released);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT).probed(Arc::clone(&node));
        block_on(async {
            assert_eq!(node.calls_in_flight(), 0);
            // A call is counted once it is polled: the transport polls it as soon as it has it.
            let mut answered = service.call(commit_request("answered"));
            let mut dropped = service.call(commit_request("dropped"));
            assert!(is_pending(&mut answered) && is_pending(&mut dropped));
            assert_eq!(node.calls_in_flight(), 2);
            let mut probe = Request::new(Body::default());
            *probe.uri_mut() = "/livez".parse().unwrap();
            let mut probed = service.call(probe);
            assert_eq!(node.calls_in_flight(), 2, "a health check is no call");
            now(&mut probed).unwrap();
            assert_eq!(node.calls_in_flight(), 2);
            drop(dropped);
            assert_eq!(node.calls_in_flight(), 1, "a dropped call is still counted");
            released.notify_one();
            now(&mut answered).unwrap();
            assert_eq!(
                node.calls_in_flight(),
                0,
                "an answered call is still counted"
            );
        });
        // With timers: once the calls have ended the server is quiet. Bounded: a count that leaked never is.
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let quiet = node.quiet_for(Duration::from_millis(1));
                tokio::time::timeout(Duration::from_secs(10), quiet)
                    .await
                    .expect("a server with no call is quiet");
            });
    }

    /// `request`, as one that arrived on a connection of the health checks' reserve.
    fn of_the_reserve(mut request: Request<Body>) -> Request<Body> {
        request.extensions_mut().insert(ConnInfo {
            reserve: true,
            ..ConnInfo::default()
        });
        request
    }

    /// SPEC §12.2 "Load limits" and "Health" (ROADMAP 13.0.44): a connection of the reserve serves the health
    /// checks and nothing else. A check over HTTP/1.1 ends its connection (`connection: close`), so the next probe
    /// makes its own; one over HTTP/2 or on a connection of the limit does not. A call is refused with its id,
    /// `UNAVAILABLE` as `PERSIA_TRANSIENT`, before it takes a place among the calls, and never reaches the service.
    #[test]
    fn a_connection_of_the_reserve_serves_the_health_checks_and_refuses_a_call() {
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(false);
        let dropped = Arc::clone(&waits.dropped);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT)
            .probed(Arc::clone(&node))
            .at_most(1);
        let probe = |version: Version| {
            let mut request = Request::new(Body::default());
            *request.version_mut() = version;
            *request.uri_mut() = "/livez".parse().unwrap();
            request
        };

        block_on(async {
            let closes = |answer: &Response<Answer<Body>>| {
                assert_eq!(answer.status(), StatusCode::OK);
                answer.headers().get(CONNECTION).cloned()
            };
            let answer = service
                .call(of_the_reserve(probe(Version::HTTP_11)))
                .await
                .unwrap();
            assert_eq!(closes(&answer).unwrap(), "close");
            let answer = service
                .call(of_the_reserve(probe(Version::HTTP_2)))
                .await
                .unwrap();
            assert_eq!(closes(&answer), None, "HTTP/2 has no such header");
            let answer = service.call(probe(Version::HTTP_11)).await.unwrap();
            assert_eq!(closes(&answer), None, "a connection of the limit is kept");
            // Any other request over HTTP/1.1 is refused as on every connection, and ends this one too.
            let other = |reserve: bool| {
                let mut request = Request::new(Body::default());
                *request.uri_mut() = "/x".parse().unwrap();
                if reserve {
                    of_the_reserve(request)
                } else {
                    request
                }
            };
            let refused = service.call(other(true)).await.unwrap();
            assert_eq!(refused.status(), StatusCode::HTTP_VERSION_NOT_SUPPORTED);
            assert_eq!(refused.headers().get(CONNECTION).unwrap(), "close");
            let refused = service.call(other(false)).await.unwrap();
            assert_eq!(refused.status(), StatusCode::HTTP_VERSION_NOT_SUPPORTED);
            assert_eq!(refused.headers().get(CONNECTION), None);

            // A call of the limit holds the one place among the calls. The call of the reserve is refused for
            // the connections, not for the calls: before it asks for a place.
            let mut held = service.call(commit_request("held"));
            assert!(is_pending(&mut held));
            let mut refused = service.call(of_the_reserve(commit_request("of-the-reserve")));
            let refused = now(&mut refused).unwrap();
            let header = |name: &str| refused.headers().get(name).unwrap().to_str().unwrap();
            assert_eq!(header(GRPC_STATUS), "14", "UNAVAILABLE");
            assert_eq!(header(status::ERROR_CODE_KEY), "PERSIA_TRANSIENT");
            assert_eq!(id_of(&refused), "of-the-reserve");
            assert!(
                header("grpc-message").contains("--max-connections"),
                "{}",
                header("grpc-message")
            );
            // It did not reach the service: the only call whose future is dropped is the held one.
            assert_eq!(dropped.load(Ordering::Relaxed), 0);
            drop(held);
            assert_eq!(dropped.load(Ordering::Relaxed), 1);
        });
    }

    /// SPEC §12.2 "Health" (ROADMAP 13.0.11; ADR-0080 item 8): gRPC's content type is `application/grpc`, in any
    /// case, alone or followed by `+` or `;`. Anything else is not: a form's types, gRPC-Web, a prefix, nothing.
    #[test]
    fn grpcs_content_type_is_told_from_every_other() {
        let of = |value: Option<&'static str>| {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert(CONTENT_TYPE, HeaderValue::from_static(value));
            }
            is_grpc(&headers)
        };
        for grpc in [
            "application/grpc",
            "application/grpc+proto",
            "application/grpc+json",
            "application/grpc;charset=utf-8",
            "Application/GRPC",
            "APPLICATION/gRPC+proto",
        ] {
            assert!(of(Some(grpc)), "{grpc}");
        }
        for other in [
            "text/plain",
            "application/x-www-form-urlencoded",
            "multipart/form-data",
            "application/json",
            "application/grpc-web",
            "application/grpc-web+proto",
            "application/grpcx",
            "application/grpc ",
            "application/grp",
            " application/grpc",
            "text/plain; application/grpc",
            "",
        ] {
            assert!(!of(Some(other)), "{other:?}");
        }
        assert!(!of(None), "no content type");
    }

    /// SPEC §12.2 "Health": over HTTP/2 a request that is no health check and has not gRPC's content type is
    /// refused 415, as plain HTTP: no status of the service, no request id, no place taken, and it never reaches
    /// the service. tonic would run it (ADR-0079 item 13), and a browser can post it to a server that serves TLS.
    /// A health check needs no content type.
    #[test]
    fn a_request_over_http2_without_grpcs_content_type_is_refused_415_and_reaches_no_call() {
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(false);
        let dropped = Arc::clone(&waits.dropped);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT)
            .probed(Arc::clone(&node))
            .at_most(1);
        let typed = |content_type: Option<&'static str>| {
            let mut request = commit_request("typed");
            request.headers_mut().remove(CONTENT_TYPE);
            if let Some(content_type) = content_type {
                request
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            }
            request
        };
        block_on(async {
            // Each answer is there at the first poll: a refusal that reached the service instead would wait for
            // it, and `now` fails a call that does not answer.
            for refused in [None, Some("text/plain"), Some("application/grpc-web")] {
                let answer = now(&mut service.call(typed(refused))).unwrap();
                assert_eq!(
                    answer.status(),
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "{refused:?}"
                );
                assert_eq!(answer.headers().get(GRPC_STATUS), None, "{refused:?}");
                assert_eq!(answer.headers().get(KEY), None, "{refused:?}");
            }
            // A browser's preflight is refused the same way: it has no such content type.
            let mut preflight = typed(None);
            *preflight.method_mut() = tonic::codegen::http::Method::OPTIONS;
            let answer = now(&mut service.call(preflight)).unwrap();
            assert_eq!(answer.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
            // None of them took the one place or reached the service: a call still does.
            let mut held = service.call(typed(Some("application/grpc+proto")));
            assert!(is_pending(&mut held));
            assert_eq!(dropped.load(Ordering::Relaxed), 0);
            drop(held);
            assert_eq!(dropped.load(Ordering::Relaxed), 1);
            // A health check has no content type, and is answered.
            let mut probe = Request::new(Body::default());
            *probe.version_mut() = Version::HTTP_2;
            *probe.uri_mut() = "/livez".parse().unwrap();
            let answer = now(&mut service.call(probe)).unwrap();
            assert_eq!(answer.status(), StatusCode::OK);
        });
    }

    /// Writes nothing for a message, which leaves its prefix: five bytes a message.
    struct Empty;

    impl tonic::codec::Encoder for Empty {
        type Item = ();
        type Error = tonic::Status;

        fn encode(
            &mut self,
            (): (),
            _: &mut tonic::codec::EncodeBuf<'_>,
        ) -> Result<(), tonic::Status> {
            Ok(())
        }
    }

    /// A request of `messages` empty messages and then its end, or nothing more for ever; and how many of them
    /// have been read.
    fn request_of(messages: usize, ends: bool) -> (Body, Arc<std::sync::atomic::AtomicUsize>) {
        use tonic::codegen::tokio_stream::{self, StreamExt as _};

        let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&read);
        let sent = tokio_stream::iter(0..messages).map(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            Ok(())
        });
        let body = if ends {
            Body::new(tonic::codec::EncodeBody::new_client(
                Empty, sent, None, None,
            ))
        } else {
            // The part that never comes holds the count too, so the count says how long the body is kept.
            let held = Arc::clone(&read);
            let never = tokio_stream::pending().map(move |message| {
                held.fetch_add(1, Ordering::Relaxed);
                message
            });
            let sent = sent.chain(never);
            Body::new(tonic::codec::EncodeBody::new_client(
                Empty, sent, None, None,
            ))
        };
        (body, read)
    }

    /// SPEC §12.2 "Load" (ROADMAP 13.0.54): what is read of a refused call's request ends at its end, at 64 KiB,
    /// at one second, or when the stop begins, whichever is first.
    #[test]
    fn what_a_refused_call_still_sends_is_read_within_its_bounds() {
        // The two constants the SPEC states.
        assert_eq!(
            (REFUSED_BYTES, REFUSED_TIME),
            (65_536, Duration::from_secs(1))
        );
        with_a_clock(async {
            let (body, read) = request_of(3, true);
            now(&mut Box::pin(take_in(body, REFUSED_TIME, None)));
            assert_eq!(read.load(Ordering::Relaxed), 3);

            // More than the bound, all of it there: the reading ends with the frame that passes 64 KiB, and a
            // frame of these is at most some 40 KiB.
            let (body, read) = request_of(1 << 20, true);
            now(&mut Box::pin(take_in(body, REFUSED_TIME, None)));
            let read = read.load(Ordering::Relaxed) * 5;
            assert!((65_536..2 * 65_536).contains(&read), "{read} bytes");

            // A request that never ends: until the stop, and until the time.
            let node = Arc::new(Node::opening(1));
            let (body, read) = request_of(1, false);
            let mut unfinished = Box::pin(take_in(body, REFUSED_TIME, Some(Arc::clone(&node))));
            assert!(is_pending(&mut unfinished));
            assert_eq!(read.load(Ordering::Relaxed), 1);
            node.stop();
            now(&mut unfinished);

            let (body, _) = request_of(1, false);
            let began = std::time::Instant::now();
            tokio::time::timeout(Duration::from_secs(10), take_in(body, REFUSED_TIME, None))
                .await
                .expect("the request of a refused call is read for ever");
            assert!(began.elapsed() >= REFUSED_TIME);
        });
    }

    /// A call that is refused at its headers is answered before its request has come, whichever refusal it is, and
    /// what it sends is read behind the answer.
    #[test]
    fn a_refusal_waits_for_no_message_and_reads_what_comes() {
        let node = Arc::new(Node::opening(1));
        let mut service = WithRequestId::new(Waits::new(false), Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::clone(&node))
            .at_most(1);
        let bearer = format!("Bearer {TEST_KEY}");
        with_a_clock(async {
            let mut held = service.call(with_authorization(
                commit_request("held"),
                &[bearer.as_str()],
            ));
            assert!(is_pending(&mut held));
            let mut untyped = commit_request("untyped");
            untyped.headers_mut().remove(CONTENT_TYPE);
            for refused in [
                untyped,
                commit_request("no-key"),
                of_the_reserve(with_authorization(commit_request("reserve"), &[&bearer])),
                with_authorization(commit_request("limit"), &[&bearer]),
            ] {
                let (body, read) = request_of(7, false);
                let (parts, _) = refused.into_parts();
                let mut call = service.call(Request::from_parts(parts, body));
                now(&mut call).unwrap();
                assert_eq!(
                    read.load(Ordering::Relaxed),
                    0,
                    "it was read before the answer"
                );
                let came = async {
                    while read.load(Ordering::Relaxed) < 7 {
                        tokio::task::yield_now().await;
                    }
                };
                tokio::time::timeout(Duration::from_secs(10), came)
                    .await
                    .expect("what the refused call sent was never read");
            }
            node.stop();
        });
    }

    /// A TEST key, a credential of nothing, and one no file holds.
    const TEST_KEY: &str = "TEST-KEY-unit-not-a-credential-0123456789";
    const OTHER_TEST_KEY: &str = "TEST-KEY-other-not-a-credential-012345678";

    fn with_authorization(mut request: Request<Body>, values: &[&str]) -> Request<Body> {
        for value in values {
            request
                .headers_mut()
                .append(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        }
        request
    }

    fn keyed(security: &Security) -> Auth {
        Auth::of(security)
    }

    fn asks_for_the_test_key() -> Auth {
        keyed(&Security {
            api_keys: Some(ApiKeys::of_keys(&[TEST_KEY])),
            ..Security::NONE
        })
    }

    /// SPEC §12.3 (ROADMAP 13.0.11; ADR-0080 item 4): with API keys, a call that carries none of them is refused
    /// `UNAUTHENTICATED` as `PERSIA_UNAUTHENTICATED`, with its id and one text for every cause. It is refused
    /// before the two refusals about load, takes no place among the calls and never reaches the service. The
    /// cause is logged at `debug` by its kind; the key is in no line.
    #[test]
    fn a_call_without_one_of_the_servers_keys_is_refused_before_anything_about_load() {
        crate::test_log::capture();
        let node = Arc::new(Node::opening(1));
        let waits = Waits::new(false);
        let dropped = Arc::clone(&waits.dropped);
        let mut service = WithRequestId::new(waits, Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::clone(&node))
            .at_most(1);
        let bearer = format!("Bearer {TEST_KEY}");
        let unknown = format!("Bearer {OTHER_TEST_KEY}");
        let basic = format!("Basic {TEST_KEY}");
        let causes: [(&'static str, Vec<&str>, &str); 5] = [
            ("auth-none", vec![], "no authorization header"),
            ("auth-unknown", vec![&unknown], "an unknown key"),
            (
                "auth-basic",
                vec![&basic],
                "a malformed authorization header",
            ),
            (
                "auth-bare",
                vec![TEST_KEY],
                "a malformed authorization header",
            ),
            (
                "auth-twice",
                vec![&bearer, &bearer],
                "a malformed authorization header",
            ),
        ];
        let header = |answer: &Response<Answer<Body>>, name: &str| {
            answer
                .headers()
                .get(name)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        };
        let is_unauthenticated = |answer: &Response<Answer<Body>>, id: &str| {
            assert_eq!(header(answer, GRPC_STATUS), "16", "{id}: UNAUTHENTICATED");
            assert_eq!(
                header(answer, status::ERROR_CODE_KEY),
                "PERSIA_UNAUTHENTICATED",
                "{id}"
            );
            assert_eq!(id_of(answer), id);
            // One text, whatever the cause: only the id differs.
            assert_eq!(
                header(answer, "grpc-message").replace(id, "ID"),
                "PERSIA_UNAUTHENTICATED: the call does not carry the credentials this server asks for \
                 (request id ID)"
                    .replace(' ', "%20"),
                "{id}"
            );
        };
        block_on(async {
            for (id, values, cause) in &causes {
                let request = with_authorization(commit_request(id), values);
                let answer = now(&mut service.call(request)).unwrap();
                is_unauthenticated(&answer, id);
                let lines = crate::test_log::lines(&format!("request_id={id}}}"));
                assert_eq!(lines.len(), 1, "{lines:#?}");
                let line = lines.first().unwrap();
                assert!(line.contains("DEBUG"), "{line}");
                assert!(
                    line.contains(&format!("refused: not authenticated cause=\"{cause}\"")),
                    "{line}"
                );
            }

            // A call with the key holds the one place among the calls. A call with no key is still refused for
            // its key, not for the load; one with the key is refused for the load.
            let with_key =
                |id: &'static str| with_authorization(commit_request(id), &[bearer.as_str()]);
            let mut held = service.call(with_key("auth-held"));
            assert!(is_pending(&mut held));
            let answer = now(&mut service.call(commit_request("auth-at-the-limit"))).unwrap();
            is_unauthenticated(&answer, "auth-at-the-limit");
            let answer = now(&mut service.call(with_key("auth-over"))).unwrap();
            assert_eq!(header(&answer, GRPC_STATUS), "14", "UNAVAILABLE");
            assert_eq!(header(&answer, status::ERROR_CODE_KEY), "PERSIA_TRANSIENT");

            // The same on a connection of the health checks' reserve, which refuses every call.
            let request = of_the_reserve(commit_request("auth-reserve"));
            let answer = now(&mut service.call(request)).unwrap();
            is_unauthenticated(&answer, "auth-reserve");
            let request = of_the_reserve(with_key("auth-reserve-key"));
            let answer = now(&mut service.call(request)).unwrap();
            assert_eq!(header(&answer, GRPC_STATUS), "14", "UNAVAILABLE");
            assert!(header(&answer, "grpc-message").contains("--max-connections"));

            // None of the refused calls reached the service: the only future dropped is the held call's.
            assert_eq!(dropped.load(Ordering::Relaxed), 0);
            drop(held);
            assert_eq!(dropped.load(Ordering::Relaxed), 1);
        });
        // No line of the log holds a key, a whole one or its start.
        for key in [TEST_KEY, OTHER_TEST_KEY, "TEST-KEY-"] {
            assert!(
                crate::test_log::lines(key).is_empty(),
                "{:#?}",
                crate::test_log::lines(key)
            );
        }
    }

    /// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.53): a call that is admitted proves its connection's
    /// peer, so nothing replaces the connection from then on; a refused call and a health check do not. A call with
    /// the key on a connection that was replaced a moment before is refused as at the limit, and never reaches the
    /// service.
    #[test]
    fn an_admitted_call_keeps_its_connection_and_one_on_a_replaced_connection_is_refused() {
        let seen = SeesHeaders::default();
        let mut service = WithRequestId::new(seen.clone(), Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::new(Node::opening(1)));
        let strangers = Arc::new(crate::peers::Strangers::default());
        let bearer = format!("Bearer {TEST_KEY}");
        let on = |peer: &Arc<crate::peers::Peer>, mut request: Request<Body>| {
            request.extensions_mut().insert(ConnInfo {
                peer: Some(Arc::clone(peer)),
                ..ConnInfo::default()
            });
            request
        };
        let keyed = || with_authorization(commit_request("a"), &[&bearer]);
        block_on(async {
            let (kept, _ended) = strangers.admit([192, 0, 2, 1].into());
            let mut probe = Request::new(Body::default());
            *probe.uri_mut() = "/livez".parse().unwrap();
            let answer = service.call(on(&kept, probe)).await.unwrap();
            assert_eq!(answer.status(), StatusCode::OK);
            let refused = service.call(on(&kept, commit_request("a"))).await.unwrap();
            assert_eq!(refused.headers().get(GRPC_STATUS).unwrap(), "16");
            assert_eq!(strangers.count(), 1, "nothing of it authenticated the peer");
            for _ in 0..2 {
                let served = service.call(on(&kept, keyed())).await.unwrap();
                assert_eq!(served.headers().get(GRPC_STATUS), None);
                assert_eq!(strangers.count(), 0);
            }
            assert_eq!(seen.0.lock().unwrap().len(), 2);

            let (replaced, _ended) = strangers.admit([192, 0, 2, 1].into());
            let held = Arc::new(Semaphore::new(0));
            assert!(matches!(
                strangers.make_room(&held),
                crate::peers::Room::Coming
            ));
            let refused = service.call(on(&replaced, keyed())).await.unwrap();
            assert_eq!(refused.headers().get(GRPC_STATUS).unwrap(), "14");
            assert_eq!(seen.0.lock().unwrap().len(), 2, "it reached the service");
        });
    }

    /// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.52): after sixteen calls in a row refused for their
    /// credentials on one connection, each further refusal on it waits. A call with the key is served at once
    /// meanwhile, and the refusals after it are again. Another connection's are not counted with these. The stop
    /// ends the wait.
    #[test]
    fn a_connection_refused_sixteen_times_in_a_row_waits_for_each_further_refusal() {
        let node = Arc::new(Node::opening(1));
        let mut service = WithRequestId::new(SeesHeaders::default(), Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::clone(&node));
        let bearer = format!("Bearer {TEST_KEY}");
        let of = |peer: &Arc<crate::peers::Peer>, values: &[&str]| {
            let mut request = with_authorization(commit_request("waits"), values);
            request.extensions_mut().insert(ConnInfo {
                peer: Some(Arc::clone(peer)),
                ..ConnInfo::default()
            });
            request
        };
        let code = |answer: Result<Response<Answer<Body>>, _>| {
            let answer: Response<Answer<Body>> =
                answer.unwrap_or_else(|never: std::convert::Infallible| match never {});
            answer.headers().get(GRPC_STATUS).cloned()
        };
        let (peer, other) = (Arc::default(), Arc::default());
        with_a_clock(async {
            for _ in 0..2 {
                for _ in 0..16 {
                    let refused = now(&mut service.call(of(&peer, &[])));
                    assert_eq!(code(refused).unwrap(), "16");
                }
                let began = std::time::Instant::now();
                let mut waiting = service.call(of(&peer, &[]));
                assert!(is_pending(&mut waiting));
                assert_eq!(code(now(&mut service.call(of(&other, &[])))).unwrap(), "16");
                // The key is served beside the call that waits, and ends the row.
                assert_eq!(code(now(&mut service.call(of(&peer, &[&bearer])))), None);
                assert!(is_pending(&mut waiting));
                assert_eq!(code(waiting.await).unwrap(), "16");
                assert!(began.elapsed() >= REFUSAL_WAIT);
            }
            for _ in 0..16 {
                now(&mut service.call(of(&peer, &[]))).unwrap();
            }
            let mut waiting = service.call(of(&peer, &[]));
            assert!(is_pending(&mut waiting));
            node.stop();
            assert_eq!(code(now(&mut waiting)).unwrap(), "16", "it held the stop");
        });
    }

    /// SPEC §12.2 "Load", §12.3: what a slowed call sends is read while its refusal waits, so that it holds no window
    /// from the other calls of its connection, and for a second after the refusal, as of every refused call.
    #[test]
    fn the_message_of_a_slowed_call_is_read_during_the_wait_and_after_the_refusal() {
        let mut service = WithRequestId::new(SeesHeaders::default(), Limits::DEFAULT)
            .authenticated(asks_for_the_test_key());
        let peer = Arc::new(crate::peers::Peer::default());
        with_a_clock(async {
            while !peer.refuse() {}
            let (body, read) = request_of(7, false);
            let (mut parts, _) = commit_request("slowed").into_parts();
            parts.extensions.insert(ConnInfo {
                peer: Some(peer),
                ..ConnInfo::default()
            });
            let began = std::time::Instant::now();
            let mut call = service.call(Request::from_parts(parts, body));
            assert!(is_pending(&mut call));
            tokio::task::yield_now().await;
            assert_eq!(read.load(Ordering::Relaxed), 7, "read during the wait");
            call.await.unwrap();
            // The body holds the other count: it is still being read, until a second after the refusal.
            tokio::time::sleep(REFUSED_TIME / 4).await;
            assert_eq!(Arc::strong_count(&read), 2, "the reading ended too early");
            let ended = async {
                while Arc::strong_count(&read) == 2 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(10), ended)
                .await
                .expect("the reading never ends");
            assert!(began.elapsed() >= REFUSAL_WAIT + REFUSED_TIME);
        });
    }

    /// SPEC §12.2 "Health", §12.3: a health check needs no key, over either version of HTTP. It is not a call.
    #[test]
    fn a_health_check_needs_no_key() {
        let mut service = WithRequestId::new(Waits::new(false), Limits::DEFAULT)
            .authenticated(asks_for_the_test_key())
            .probed(Arc::new(Node::opening(1)));
        for version in [Version::HTTP_11, Version::HTTP_2] {
            for (path, status) in [
                ("/livez", StatusCode::OK),
                ("/readyz", StatusCode::SERVICE_UNAVAILABLE),
            ] {
                let mut probe = Request::new(Body::default());
                *probe.version_mut() = version;
                *probe.uri_mut() = path.parse().unwrap();
                let answer = block_on(async { now(&mut service.call(probe)).unwrap() });
                assert_eq!(answer.status(), status, "{path}, the node is opening");
                assert_eq!(answer.headers().get(GRPC_STATUS), None, "{path}");
            }
        }
    }

    /// A service that says which of its request's headers it saw, and answers at once.
    #[derive(Clone, Default)]
    struct SeesHeaders(Arc<std::sync::Mutex<Vec<Vec<String>>>>);

    impl Service<Request<Body>> for SeesHeaders {
        type Response = Response<Body>;
        type Error = std::convert::Infallible;
        type Future = BoxFuture<Self::Response, Self::Error>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: Request<Body>) -> Self::Future {
            let names = request.headers().keys().map(ToString::to_string).collect();
            self.0.lock().unwrap().push(names);
            Box::pin(std::future::ready(Ok(Response::new(Body::default()))))
        }
    }

    /// SPEC §12.3: the `authorization` header leaves the request before the service has it, so no handler and no
    /// code under it can log or keep a key. Also on a server that asks for none: what a client sends there is a
    /// credential of something.
    #[test]
    fn the_authorization_header_never_reaches_the_service() {
        let bearer = format!("Bearer {TEST_KEY}");
        for auth in [asks_for_the_test_key(), Auth::default()] {
            let stub = SeesHeaders::default();
            let seen = Arc::clone(&stub.0);
            let mut service = WithRequestId::new(stub, Limits::DEFAULT)
                .authenticated(auth)
                .probed(Arc::new(Node::opening(1)));
            let request = with_authorization(commit_request("auth-served"), &[bearer.as_str()]);
            let answer = block_on(async { now(&mut service.call(request)).unwrap() });
            assert_eq!(answer.headers().get(GRPC_STATUS), None, "it was served");
            assert_eq!(id_of(&answer), "auth-served");
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "the service was called once");
            let names = seen.first().unwrap();
            assert!(names.iter().any(|name| name == "content-type"), "{names:?}");
            assert!(
                !names.iter().any(|name| name == "authorization"),
                "{names:?}"
            );
        }
    }

    /// Without `--api-keys-file` no call needs a key, and a call that carries anything in `authorization` is
    /// served: the header is not read.
    #[test]
    fn a_server_without_keys_asks_for_none_and_reads_no_header() {
        for values in [vec![], vec!["Bearer x"], vec!["anything", "at all"]] {
            let stub = SeesHeaders::default();
            let seen = Arc::clone(&stub.0);
            let mut service = WithRequestId::new(stub, Limits::DEFAULT)
                .authenticated(keyed(&Security::NONE))
                .probed(Arc::new(Node::opening(1)));
            let request = with_authorization(commit_request("auth-not-asked"), &values);
            let answer = block_on(async { now(&mut service.call(request)).unwrap() });
            assert_eq!(answer.headers().get(GRPC_STATUS), None, "{values:?}");
            assert_eq!(seen.lock().unwrap().len(), 1, "{values:?}");
        }
    }

    /// TEST certificates (`tests/fixtures/tls`): public, never a real credential.
    const SERVER_CERT: &[u8] = include_bytes!("../tests/fixtures/tls/test-server.pem");
    const SERVER_KEY: &[u8] = include_bytes!("../tests/fixtures/tls/test-server.key");
    const CA_CERT: &[u8] = include_bytes!("../tests/fixtures/tls/test-ca.pem");

    /// SPEC §12.3 "Client certificates" (ROADMAP 13.0.11): with the clients' CAs, a call on a connection whose peer
    /// presented no certificate is refused as a call with no key is, and never reaches the service; on a
    /// connection whose peer presented one it is served. With a key file too a call needs both, and the
    /// certificate is asked first. A connection the listener said nothing of presented none.
    #[test]
    fn a_call_on_a_connection_without_a_client_certificate_is_refused() {
        crate::test_log::capture();
        let tls = crate::Tls::with_client_ca(SERVER_CERT, SERVER_KEY, CA_CERT).unwrap();
        let bearer = format!("Bearer {TEST_KEY}");
        // The id, whether the server has keys, what the connection says of a certificate, whether the call
        // carries the key; and the cause of the refusal, or none for a call that is served.
        let cases = [
            (
                "cert-0",
                false,
                Some(false),
                false,
                Some("no client certificate"),
            ),
            ("cert-1", false, None, false, Some("no client certificate")),
            ("cert-2", false, Some(true), false, None),
            (
                "cert-3",
                true,
                Some(false),
                false,
                Some("no client certificate"),
            ),
            (
                "cert-4",
                true,
                Some(false),
                true,
                Some("no client certificate"),
            ),
            ("cert-5", true, None, true, Some("no client certificate")),
            (
                "cert-6",
                true,
                Some(true),
                false,
                Some("no authorization header"),
            ),
            ("cert-7", true, Some(true), true, None),
        ];
        for (id, keys, conn, key, cause) in cases {
            let stub = SeesHeaders::default();
            let seen = Arc::clone(&stub.0);
            let auth = Auth::of(&Security {
                tls: Some(tls.clone()),
                api_keys: keys.then(|| ApiKeys::of_keys(&[TEST_KEY])),
            });
            let mut service = WithRequestId::new(stub, Limits::DEFAULT)
                .authenticated(auth)
                .probed(Arc::new(Node::opening(1)));
            let mut request = commit_request(id);
            if key {
                request = with_authorization(request, &[bearer.as_str()]);
            }
            if let Some(client_cert) = conn {
                request.extensions_mut().insert(ConnInfo {
                    client_cert,
                    ..ConnInfo::default()
                });
            }
            let answer = block_on(async { now(&mut service.call(request)).unwrap() });
            let reached = seen.lock().unwrap().len();
            let Some(cause) = cause else {
                assert_eq!(answer.headers().get(GRPC_STATUS), None, "{id}: served");
                assert_eq!(reached, 1, "{id}");
                continue;
            };
            assert_eq!(answer.headers().get(GRPC_STATUS).unwrap(), "16", "{id}");
            assert_eq!(
                answer.headers().get(status::ERROR_CODE_KEY).unwrap(),
                "PERSIA_UNAUTHENTICATED",
                "{id}"
            );
            assert_eq!(id_of(&answer), id);
            assert_eq!(reached, 0, "{id}: the call never reached the service");
            let lines = crate::test_log::lines(&format!("request_id={id}}}"));
            assert_eq!(lines.len(), 1, "{lines:#?}");
            let expected = format!("refused: not authenticated cause=\"{cause}\"");
            assert!(lines.first().unwrap().contains(&expected), "{lines:#?}");
        }

        // A health check needs no certificate: a probe has none (SPEC §12.2 "Health").
        let auth = Auth::of(&Security {
            tls: Some(tls),
            api_keys: None,
        });
        let mut service = WithRequestId::new(Waits::new(false), Limits::DEFAULT)
            .authenticated(auth)
            .probed(Arc::new(Node::opening(1)));
        let mut probe = Request::new(Body::default());
        *probe.uri_mut() = "/livez".parse().unwrap();
        let answer = block_on(async { now(&mut service.call(probe)).unwrap() });
        assert_eq!(answer.status(), StatusCode::OK);
    }
}
