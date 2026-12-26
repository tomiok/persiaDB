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
    ///
    /// The second value is the length of a client's id that was replaced: all of it that is safe to log.
    fn read(headers: &HeaderMap) -> (Self, Option<usize>) {
        let Some(sent) = headers.get(KEY).map(HeaderValue::as_bytes) else {
            return (Self::generate(), None);
        };
        // The rule admits ASCII only, so an id that follows it is text.
        match std::str::from_utf8(sent).ok().filter(|_| is_valid(sent)) {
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

/// A service that gives each request its [`RequestId`] before `S` sees it, runs the call in a `tracing` span that
/// records the method and the id, and returns the id as `x-request-id` on the response `S` produces.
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
        let (id, replaced) = RequestId::read(request.headers());
        // An error-level span, so that it exists at every `--log-level`: a failure logged inside it names its call.
        // The path is the client's text, so it is recorded escaped (`?`): a quote, a brace or a control character
        // in it cannot forge a field or break the line. The id needs none: its rule leaves nothing to escape.
        let span = tracing::error_span!("rpc", method = ?request.uri().path(), request_id = %id);
        if let Some(len) = replaced {
            span.in_scope(|| tracing::debug!(len, "replaced an x-request-id that breaks the rule"));
        }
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
    use std::future::Future;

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
    /// The rule is the wire contract (SPEC §12.2), so every byte is tried: alone, and inside an id that is
    /// otherwise kept.
    #[test]
    fn exactly_the_bytes_of_the_rule_are_kept() {
        for byte in 0..=u8::MAX {
            let allowed = byte.is_ascii_uppercase()
                || byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || b"-_.:".contains(&byte);
            assert_eq!(is_valid(&[byte]), allowed, "{byte:#04x}");
            assert_eq!(is_valid(&[b'a', byte, b'z']), allowed, "{byte:#04x} inside");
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

    impl Service<Request<()>> for Logs {
        type Response = Response<()>;
        type Error = std::convert::Infallible;
        type Future = BoxFuture<Self::Response, Self::Error>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: Request<()>) -> Self::Future {
            let seen = request.extensions().get::<RequestId>().cloned();
            let failing = self.failing;
            Box::pin(async move {
                if failing {
                    tracing::error!("the stub fails");
                } else {
                    tracing::info!(seen = ?seen.map(|id| id.to_string()), "the stub answers");
                }
                Ok(Response::new(()))
            })
        }
    }

    fn called(path: &str, id: Option<&[u8]>) -> Response<()> {
        called_on(Logs { failing: false }, path, id)
    }

    fn called_on(service: Logs, path: &str, id: Option<&[u8]>) -> Response<()> {
        let mut request = Request::new(());
        *request.uri_mut() = path.parse().unwrap();
        if let Some(id) = id {
            request
                .headers_mut()
                .insert(KEY, HeaderValue::from_bytes(id).unwrap());
        }
        block_on(WithRequestId::new(service).call(request)).unwrap()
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

        let service = WithRequestId::new(PersiaServiceServer::new(Node::opening(1)));
        let answer = |path: &str, id: &str| {
            let request = Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/grpc")
                .header(KEY, id)
                .body(tonic::body::Body::default())
                .unwrap();
            block_on(service.clone().call(request)).unwrap()
        };
        let status = |response: &Response<tonic::body::Body>| {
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

        let service = WithRequestId::new(PersiaServiceServer::new(Node::opening(1)));
        let request = Request::builder()
            .method("POST")
            .uri("/persia.v1.PersiaService/Put")
            .header("content-type", "application/grpc")
            .header(KEY, "kept-put")
            .body(tonic::body::Body::default())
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
}
