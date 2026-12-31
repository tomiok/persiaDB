//! Persia's own `HttpService` over its `reqwest::Client` (ADR-0078 amendment of 2026-12-24): the idle timeout of SPEC
//! §10.1.2. reqwest has none: its read timeout runs from a request's start, the whole upload included, to the response
//! headers, and its `timeout` limits a whole request. Here a request fails only when it makes no progress, in either
//! direction, for the idle timeout: the HTTP stack taking the next piece of the request body, the response headers
//! arriving, or a piece of the response body arriving.
//!
//! Every error this module makes is Persia's own text (a [`Transport`]): no URL, header or library message, which
//! could hold a signature or a SAS token (SPEC §10.1.2, Secrets).

use std::fmt;
use std::future::Future;
use std::io;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use object_store::client::{
    HttpError, HttpErrorKind, HttpRequest, HttpRequestBody, HttpResponse, HttpResponseBody,
    HttpService,
};
use tokio::time::{Instant, Sleep};

use crate::listing;

/// The largest piece of a request body handed to the HTTP stack at once, so taking the next one is a sign of progress
/// at least every 64 KiB (SPEC §10.1.2).
pub(crate) const PIECE: usize = 64 * 1024;

/// The service: every request through `client`, each held to `idle`.
#[derive(Clone)]
pub(crate) struct IdleService {
    client: reqwest::Client,
    idle: Duration,
}

impl IdleService {
    pub(crate) fn new(client: reqwest::Client, idle: Duration) -> Self {
        Self { client, idle }
    }

    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let (parts, body) = request.into_parts();
        let lists =
            parts.method.as_str() == "GET" && parts.uri.query().is_some_and(listing::is_listing);
        let url = reqwest::Url::parse(&parts.uri.to_string()).map_err(|_| {
            Transport::error(
                HttpErrorKind::InvalidRequest,
                "the request URL does not parse",
                None,
            )
        })?;
        let progress = Progress::new();
        let mut outgoing = reqwest::Request::new(parts.method, url);
        *outgoing.headers_mut() = parts.headers;
        *outgoing.body_mut() = Some(reqwest::Body::wrap(Pieces {
            inner: body,
            pending: Bytes::new(),
            progress: progress.clone(),
        }));

        // Up to the response headers: the request's progress is the body's pieces being taken.
        let mut response = pin!(self.client.execute(outgoing));
        let response = loop {
            let last = progress.last();
            let Some(deadline) = last.checked_add(self.idle) else {
                // Past what the clock represents: nothing to wait for but the response itself.
                break response.await.map_err(|err| transport(&err))?;
            };
            match tokio::time::timeout_at(deadline, response.as_mut()).await {
                Ok(done) => break done.map_err(|err| transport(&err))?,
                // Progress came while this wait ran: wait again from it.
                Err(_) if progress.last() != last => {}
                Err(_) => return Err(Transport::idle()),
            }
        };

        let (status, version, headers) = (
            response.status(),
            response.version(),
            response.headers().clone(),
        );
        let body = IdleBody::new(response, self.idle)?;
        let mut out = HttpResponse::new(if lists && status.is_success() {
            HttpResponseBody::new(Page {
                inner: body,
                held: Vec::new(),
                done: false,
            })
        } else {
            HttpResponseBody::new(body)
        });
        *out.status_mut() = status;
        *out.version_mut() = version;
        *out.headers_mut() = headers;
        Ok(out)
    }
}

/// Leaves the client out: its `Debug` lists its proxies and their `NO_PROXY` hosts, which can come from the store's
/// environment (SPEC §10.1.2, Secrets).
impl fmt::Debug for IdleService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdleService")
            .field("idle", &self.idle)
            .finish_non_exhaustive()
    }
}

impl HttpService for IdleService {
    // `async_trait`'s expansion, written out: object_store's trait is declared with it, and this crate does not depend
    // on the macro.
    fn call<'life0, 'async_trait>(
        &'life0 self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, HttpError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(self.send(req))
    }
}

/// When a request last made progress, shared by its body and the wait for its response.
#[derive(Debug, Clone)]
struct Progress(Arc<Mutex<Instant>>);

impl Progress {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn last(&self) -> Instant {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }
}

/// The request body in pieces of at most [`PIECE`] bytes; each piece the HTTP stack takes is progress. The stack takes
/// the next one only once it has room for it, so a stalled connection takes none.
struct Pieces {
    inner: HttpRequestBody,
    pending: Bytes,
    progress: Progress,
}

impl Body for Pieces {
    type Data = Bytes;
    type Error = HttpError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, HttpError>>> {
        let this = &mut *self;
        loop {
            if !this.pending.is_empty() {
                let len = this.pending.len().min(PIECE);
                let piece = this.pending.split_to(len);
                this.progress.now();
                return Poll::Ready(Some(Ok(Frame::data(piece))));
            }
            match Pin::new(&mut this.inner).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => match frame.into_data() {
                    Ok(data) => this.pending = data,
                    // Not data (trailers): passed on as it is.
                    Err(frame) => return Poll::Ready(Some(Ok(frame))),
                },
                other => return other,
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.pending.is_empty() && self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let pending = u64::try_from(self.pending.len()).unwrap_or(u64::MAX);
        let inner = self.inner.size_hint();
        let mut hint = SizeHint::new();
        hint.set_lower(inner.lower().saturating_add(pending));
        if let Some(upper) = inner.upper() {
            hint.set_upper(upper.saturating_add(pending));
        }
        hint
    }
}

/// The response body, each piece of it held to the idle timeout from the one before (the first from the headers).
///
/// The timer runs whether or not the body is polled: a caller that polls late is taken for a stalled server. Safe
/// while every response body is collected at once on the store's I/O thread, as every `Storage` call does; a
/// streaming read that hands the body to a slower caller would have to pause the timer between its polls.
struct IdleBody {
    inner: reqwest::Body,
    idle: Duration,
    sleep: Pin<Box<Sleep>>,
    done: bool,
}

impl IdleBody {
    fn new(response: reqwest::Response, idle: Duration) -> Result<Self, HttpError> {
        let deadline = Instant::now()
            .checked_add(idle)
            .ok_or_else(Transport::internal)?;
        Ok(Self {
            inner: reqwest::Body::from(response),
            idle,
            sleep: Box::pin(tokio::time::sleep_until(deadline)),
            done: false,
        })
    }
}

impl Body for IdleBody {
    type Data = Bytes;
    type Error = HttpError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, HttpError>>> {
        let this = &mut *self;
        if this.done {
            return Poll::Ready(None);
        }
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(next) = Instant::now().checked_add(this.idle) {
                    this.sleep.as_mut().reset(next);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(err))) => {
                this.done = true;
                Poll::Ready(Some(Err(transport(&err))))
            }
            Poll::Ready(None) => {
                this.done = true;
                Poll::Ready(None)
            }
            Poll::Pending => match this.sleep.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    this.done = true;
                    Poll::Ready(Some(Err(Transport::idle())))
                }
                Poll::Pending => Poll::Pending,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        self.done || self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// A page of a listing, held until it is whole and then given without the names Persia does not list ([`listing`]).
/// The library holds a page whole too before it parses it, so this is a second copy of at most one page.
struct Page {
    inner: IdleBody,
    held: Vec<u8>,
    done: bool,
}

impl Body for Page {
    type Data = Bytes;
    type Error = HttpError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, HttpError>>> {
        let this = &mut *self;
        while !this.done {
            match Pin::new(&mut this.inner).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    // Anything but data (trailers) is nothing the library reads of a listing.
                    if let Ok(data) = frame.into_data() {
                        this.held.extend_from_slice(&data);
                    }
                }
                Poll::Ready(None) => {
                    this.done = true;
                    let page = std::mem::take(&mut this.held);
                    let page = listing::without_foreign_names(&page)
                        .map_or_else(|| Bytes::from(page), Bytes::from);
                    return Poll::Ready(Some(Ok(Frame::data(page))));
                }
                Poll::Ready(Some(Err(err))) => {
                    this.done = true;
                    return Poll::Ready(Some(Err(err)));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
        Poll::Ready(None)
    }

    // The default size hint: how long the page is without the names is known at its end.
    fn is_end_stream(&self) -> bool {
        self.done
    }
}

/// A transport failure in Persia's words: what failed and, when the operating system said, its error kind. Never a
/// URL or a library's message (SPEC §10.1.2, Secrets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Transport {
    what: &'static str,
    io: Option<io::ErrorKind>,
}

impl Transport {
    /// What failed, in Persia's words.
    pub(crate) fn what(&self) -> &'static str {
        self.what
    }

    /// The operating system's error kind, when it said one.
    pub(crate) fn io(&self) -> Option<io::ErrorKind> {
        self.io
    }

    fn error(kind: HttpErrorKind, what: &'static str, io: Option<io::ErrorKind>) -> HttpError {
        HttpError::new(kind, Self { what, io })
    }

    /// The idle timeout passed with no progress.
    fn idle() -> HttpError {
        Self::error(
            HttpErrorKind::Timeout,
            "no progress within the idle timeout",
            Some(io::ErrorKind::TimedOut),
        )
    }

    /// A state this module never reaches (a deadline past the clock's range): an error, never a panic.
    fn internal() -> HttpError {
        Self::error(
            HttpErrorKind::Unknown,
            "the HTTP service reached an unexpected state",
            None,
        )
    }
}

impl fmt::Display for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.io {
            Some(io) => write!(f, "{} ({io})", self.what),
            None => f.write_str(self.what),
        }
    }
}

impl std::error::Error for Transport {}

/// A reqwest error as `object_store`'s kinds (the table its own service uses, from reqwest's predicates), with Persia's
/// text only. A response that does not parse (`Request`) and an HTTP/2 reset are `Transient` once mapped (SPEC
/// §10.1.2).
pub(crate) fn transport(err: &reqwest::Error) -> HttpError {
    let io = io_kind(err);
    // A connect timeout is both `is_timeout` and `is_connect`: a timeout first.
    let (kind, what) = if err.is_builder() {
        (HttpErrorKind::InvalidRequest, "the request is not valid")
    } else if err.is_timeout() {
        (HttpErrorKind::Timeout, "timed out")
    } else if err.is_connect() {
        (HttpErrorKind::Connect, "the connection failed")
    } else if err.is_decode() {
        (HttpErrorKind::Decode, "the response body does not decode")
    } else if matches!(
        io,
        Some(
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
        )
    ) {
        (HttpErrorKind::Interrupted, "the connection was interrupted")
    } else {
        (HttpErrorKind::Request, "the request failed")
    };
    Transport::error(kind, what, io)
}

/// The operating system's error kind in `err`'s causes, if any.
fn io_kind(err: &(dyn std::error::Error + 'static)) -> Option<io::ErrorKind> {
    let mut next: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(err) = next {
        if let Some(io) = err.downcast_ref::<io::Error>() {
            return Some(io.kind());
        }
        next = err.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transport_error_says_what_and_the_os_kind_only() {
        let err = Transport::idle();
        assert_eq!(err.kind(), HttpErrorKind::Timeout);
        assert_eq!(
            std::error::Error::source(&err).map(ToString::to_string),
            Some("no progress within the idle timeout (timed out)".to_owned())
        );
    }

    #[test]
    fn a_builder_error_carries_no_url() {
        // A URL with a query (a SAS token) and user information: neither may reach the text.
        crate::http::install_ring_provider();
        let client = reqwest::Client::builder().https_only(true).build().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = runtime
            .block_on(
                client
                    .get("http://user:FAKE-PASSWORD@127.0.0.1:1/b/o?sig=FAKE-SECRET")
                    .send(),
            )
            .unwrap_err();
        let mapped = transport(&err);
        assert_eq!(mapped.kind(), HttpErrorKind::InvalidRequest);
        let mut text = mapped.to_string();
        let mut next = std::error::Error::source(&mapped);
        while let Some(cause) = next {
            text.push_str(&cause.to_string());
            next = cause.source();
        }
        assert!(
            !text.contains("FAKE-SECRET") && !text.contains("FAKE-PASSWORD"),
            "{text}"
        );
    }

    #[test]
    fn pieces_are_at_most_64_kib_and_count_as_progress() {
        // Progress set an hour back, so a piece that stamps it is seen to move it.
        let old = Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap_or_else(Instant::now);
        let progress = Progress(Arc::new(Mutex::new(old)));
        let mut body = Pieces {
            inner: HttpRequestBody::from(Bytes::from(vec![7u8; PIECE * 2 + 1])),
            pending: Bytes::new(),
            progress: progress.clone(),
        };
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut sizes = Vec::new();
        while let Poll::Ready(Some(frame)) = Pin::new(&mut body).poll_frame(&mut cx) {
            sizes.push(frame.unwrap().into_data().unwrap().len());
        }
        assert_eq!(sizes, [PIECE, PIECE, 1]);
        assert!(body.is_end_stream());
        assert!(progress.last() > old, "taking a piece is progress");
    }
}
