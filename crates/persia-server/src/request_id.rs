//! Request ids (SPEC §12.2 "Request ids"; ROADMAP 13.0.8).
//!
//! [`WithRequestId`] wraps the generated service, so every response the service produces carries the id: a
//! success, a failed embedded call, the server's own refusals, and the generated code's answers to a message that
//! does not decode or to an unknown method. It sits inside what tonic adds around a service, so a status tonic
//! makes itself (a client deadline that passed) has no id.

use std::fmt;
use std::hash::{BuildHasher as _, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use tonic::codegen::http::{HeaderMap, HeaderValue, Request, Response};
use tonic::codegen::{BoxFuture, Context, Poll, Service};
use tracing::Instrument as _;

/// The metadata key of a request id, on a request and on its response.
pub(crate) const KEY: &str = "x-request-id";

/// The longest id a client may send, in bytes.
const MAX_LEN: usize = 128;

/// The id of one call: the client's when it follows the rule, or else one the server made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestId(Arc<str>);

impl RequestId {
    /// The id of the request with these headers: its first `x-request-id` when that is 1 to 128 bytes of
    /// `A`–`Z`, `a`–`z`, `0`–`9`, `-`, `_`, `.` and `:`, and a generated one otherwise. An id that breaks the rule
    /// is replaced, never refused: a call does not fail over a diagnostic. The rule leaves no room for a line
    /// break, a space or a quote, so an id is safe in a log line and in a status message.
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        match headers.get(KEY).map(HeaderValue::as_bytes) {
            Some(sent) if is_valid(sent) => match std::str::from_utf8(sent) {
                Ok(id) => Self(Arc::from(id)),
                Err(_) => Self::generate(),
            },
            Some(sent) => {
                // Only its length: the value is not safe to log.
                tracing::debug!(len = sent.len(), "replacing an invalid x-request-id");
                Self::generate()
            }
            None => Self::generate(),
        }
    }

    /// The id the wrapper put on `request`. A request that did not come through the wrapper (a handler called
    /// directly) gets a generated one.
    pub(crate) fn of<T>(request: &tonic::Request<T>) -> Self {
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

/// Whether a client's id follows the rule of SPEC §12.2.
fn is_valid(id: &[u8]) -> bool {
    (1..=MAX_LEN).contains(&id.len())
        && id
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

/// This process's nonce: std's hasher keys are random per process, so two servers do not make the same ids.
fn nonce() -> u64 {
    static NONCE: OnceLock<u64> = OnceLock::new();
    *NONCE.get_or_init(|| RandomState::new().hash_one(std::process::id()))
}

/// A service that gives each request its [`RequestId`] before `S` sees it, runs the call in a `tracing` span that
/// records the id, and returns the id as `x-request-id` on the response `S` produces.
#[derive(Debug, Clone)]
pub(crate) struct WithRequestId<S> {
    inner: S,
}

impl<S> WithRequestId<S> {
    pub(crate) const fn new(inner: S) -> Self {
        Self { inner }
    }
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for WithRequestId<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>>,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request<ReqBody>) -> Self::Future {
        let id = RequestId::from_headers(request.headers());
        let span = tracing::info_span!("rpc", method = %request.uri().path(), request_id = %id);
        request.extensions_mut().insert(id.clone());
        let call = self.inner.call(request);
        Box::pin(
            async move {
                let mut response = call.await?;
                // An id is ASCII by its rule, so it is always a header value.
                if let Ok(value) = HeaderValue::from_str(id.as_str()) {
                    response.headers_mut().insert(KEY, value);
                }
                Ok(response)
            }
            .instrument(span),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use std::collections::HashSet;

    use super::*;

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
        assert!(ids.iter().all(|id| is_valid(id.as_str().as_bytes())));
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
}
