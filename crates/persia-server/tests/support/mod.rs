//! Shared by the test binaries: a runtime built by hand (no `#[tokio::test]`), the generated client over a tonic
//! `Channel` to a server on loopback, client streams for `Put` ([`sent`], [`fed`]), requests the generated client
//! would never send ([`raw`]), the seeded generator of the tests that draw numbers ([`Rng`], [`seed`]), and the
//! reading of JSON text through `serde_json` for the tests that assert on a response's fields ([`parsed`],
//! [`keys_as_written`]).

#![allow(dead_code, clippy::unwrap_used, clippy::panic)] // Each test binary uses its part; inputs are fixed.

pub mod tls;

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::time::Duration;

use persia_proto::v1::persia_service_client::PersiaServiceClient;
use serde_json::Value;
use tonic::Status;
use tonic::codegen::tokio_stream::wrappers::UnboundedReceiverStream;
use tonic::codegen::tokio_stream::{self, Stream};
use tonic::codegen::{Body as _, Service as _, http};
use tonic::transport::{Channel, Endpoint};

/// A TEST API key: 44 visible ASCII characters, a credential of nothing (SPEC §12.3).
pub const TEST_KEY: &str = "TEST-KEY-A-not-a-credential-0123456789abcdef";
/// The entry of [`TEST_KEY`] in a key file, as `printf %s "$KEY" | sha256sum` prints its digest.
pub const TEST_KEY_ENTRY: &str =
    "sha256:ca07550f1ef682f7437898d5b5cacd05761ae2b34b96b986117ea46a8cc16dcf";
/// A second TEST key, for a server that holds two.
pub const SECOND_TEST_KEY: &str = "TEST-KEY-B-not-a-credential-0123456789abcdef";
/// A TEST key that no server of the tests holds.
pub const UNKNOWN_TEST_KEY: &str = "TEST-KEY-C-not-a-credential-0123456789abcdef";

/// `message` as a request that carries `key` as its API key: `authorization: Bearer <key>` (SPEC §12.3).
pub fn with_key<T>(message: T, key: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    let value = format!("Bearer {key}").parse().unwrap();
    request.metadata_mut().insert("authorization", value);
    request
}

/// How long a wait may take. Only a failure takes this long.
pub const LIMIT: Duration = Duration::from_secs(60);

/// How long a connection of the health checks' reserve lives, from its accept (SPEC §12.2 "Load limits").
pub const RESERVE_LIFETIME: Duration = Duration::from_secs(1);

/// `attempt`, which connects to a server at its limit and is answered there: on a connection of the health checks'
/// reserve, which the server closes a second after its accept, whatever it is doing. A machine that stalls for that
/// second fails the attempt, not the server (ROADMAP 13.0.49), so an attempt that failed once its second had passed
/// is made again, twice at most. One that failed sooner fails the test, and so does the third.
#[track_caller]
pub fn on_the_reserve<T>(mut attempt: impl FnMut() -> T) -> T {
    for _ in 0..2 {
        let began = std::time::Instant::now();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut attempt)) {
            Ok(answered) => return answered,
            Err(failure) if began.elapsed() < RESERVE_LIFETIME => {
                std::panic::resume_unwind(failure);
            }
            Err(_) => println!(
                "an attempt on the reserve took {:?}, over the reserve's second: again",
                began.elapsed()
            ),
        }
    }
    attempt()
}

/// The generated client over a channel.
pub type Client = PersiaServiceClient<Channel>;

/// A single-thread runtime: a task spawned on it runs only inside [`Runtime::block_on`], so a test's steps are in
/// one order.
pub struct Runtime(tokio::runtime::Runtime);

impl Runtime {
    pub fn new() -> Self {
        Self(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        )
    }

    /// Runs `future` to its end, which must come within [`LIMIT`]: a call that would hang a test fails it instead.
    #[track_caller]
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.within(LIMIT, future)
    }

    pub fn spawn<F>(&self, future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.0.spawn(future)
    }

    /// A client connected to the server at `addr`.
    #[track_caller]
    pub fn client(&self, addr: SocketAddr) -> Client {
        self.connect(addr).unwrap()
    }

    /// A client connected to `addr`, or why nothing accepts there.
    #[track_caller]
    pub fn connect(&self, addr: SocketAddr) -> Result<Client, tonic::transport::Error> {
        let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
        Ok(PersiaServiceClient::new(self.block_on(endpoint.connect())?))
    }

    /// A connection to the server at `addr` with no client over it, for [`raw`].
    #[track_caller]
    pub fn channel(&self, addr: SocketAddr) -> Channel {
        let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
        self.block_on(endpoint.connect()).unwrap()
    }

    /// `future`, which must end within `limit`: a wait that would hang a test fails it instead, at the line that
    /// waited.
    #[track_caller]
    pub fn within<F: Future>(&self, limit: Duration, future: F) -> F::Output {
        let ended = self
            .0
            .block_on(async { tokio::time::timeout(limit, future).await });
        // Not a closure: it would report this line instead of the caller's.
        let Ok(output) = ended else {
            panic!("no answer within {limit:?}");
        };
        output
    }
}

/// Wakes the thread that polls.
struct Unpark(std::thread::Thread);

impl std::task::Wake for Unpark {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

/// `future`, run to its end on this thread without any runtime: the thread parks while it is pending. It is how a
/// test waits for a job of the database while the server makes no step: a [`Runtime`]'s tasks run only inside its
/// `block_on`, and this is not one. A wait past [`LIMIT`] fails the test at the line that waited.
#[track_caller]
pub fn parked<F: Future>(future: F) -> F::Output {
    let waker = std::task::Waker::from(std::sync::Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "no answer within {LIMIT:?}");
        std::thread::park_timeout(left);
    }
}

/// A client stream of `messages`, which then ends: what the generated client's `put` takes.
///
/// The `Stream` trait is reached through `tonic::codegen::tokio_stream`, the re-export that tonic's generated code
/// names: tokio-stream is not a dependency of this crate (ADR-0079 item 8).
pub fn sent<T: Send + 'static>(messages: Vec<T>) -> impl Stream<Item = T> + Send + 'static {
    tokio_stream::iter(messages)
}

/// A client stream that the test feeds message by message, and that stays open while its sender is kept: the call
/// has not ended its stream until the sender is dropped. Nothing bounds what is sent ahead: a test sends a few
/// messages.
pub fn fed<T: Send + 'static>() -> (
    tokio::sync::mpsc::UnboundedSender<T>,
    impl Stream<Item = T> + Send + 'static,
) {
    let (sender, messages) = tokio::sync::mpsc::unbounded_channel();
    (sender, UnboundedReceiverStream::new(messages))
}

/// The metadata key of a request id, which [`raw`] copies from a response's headers.
const REQUEST_ID: &str = "x-request-id";

/// One gRPC message as text: the compressed flag, the declared length, the payload. The body of [`raw`] is a
/// `String` (the one body type the test's dependencies let it send without the generated client), so each of the
/// five bytes before the payload must be below 0x80.
pub fn framed(compressed: u8, declared: u32, payload: &str) -> String {
    let mut bytes = vec![compressed];
    bytes.extend(declared.to_be_bytes());
    bytes.extend(payload.as_bytes());
    String::from_utf8(bytes).unwrap()
}

/// One message whose declared length is its payload's.
pub fn message(payload: &str) -> String {
    framed(0, u32::try_from(payload.len()).unwrap(), payload)
}

/// A request the generated client would never send: any path, any body. The answer is the call's gRPC status,
/// from the headers of a response that is only trailers, or from the trailers after the body.
pub async fn raw(channel: &mut Channel, path: &str, body: String) -> Status {
    raw_with(channel, path, &[], body).await
}

/// [`raw`], with these request headers beside the ones every gRPC request has: a request id, for a call to a
/// method the generated client has no function for.
pub async fn raw_with(
    channel: &mut Channel,
    path: &str,
    headers: &[(&str, &str)],
    body: String,
) -> Status {
    std::future::poll_fn(|cx| channel.poll_ready(cx))
        .await
        .unwrap();
    let mut request = http::Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/grpc")
        .header("te", "trailers");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(tonic::body::Body::new(body)).unwrap();
    let (head, mut body) = channel.call(request).await.unwrap().into_parts();
    assert_eq!(head.status, http::StatusCode::OK, "{path}");
    if let Some(status) = Status::from_header_map(&head.headers) {
        return status;
    }
    loop {
        let frame = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx))
            .await
            .unwrap_or_else(|| panic!("{path}: the response ended without a status"))
            .unwrap();
        if let Some(trailers) = frame.trailers_ref() {
            let mut status = Status::from_header_map(trailers).unwrap();
            // The request id of a response with a body is in its headers.
            if let Some(id) = head.headers.get(REQUEST_ID) {
                let id = id.to_str().unwrap().parse().unwrap();
                status.metadata_mut().insert(REQUEST_ID, id);
            }
            return status;
        }
    }
}

/// The JSON value `text` holds, read by `serde_json`. Text that is not one JSON value fails the test that reads it.
#[track_caller]
pub fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("not JSON ({error}): {text}"))
}

/// Where the first JSON object in `text` writes its key `key`: the byte offset of the key's opening quote. Only the
/// keys of that object itself count, not those of a value nested in it, and the search ends where the object does:
/// an object without the key fails the test. The text from this offset on starts with the key, so the first object
/// in it is the key's value, or the first item of an array that is its value.
#[track_caller]
pub fn key_offset(text: &str, key: &str) -> usize {
    let quoted = format!("\"{key}\"");
    let start = text.find('{').unwrap();
    let mut depth = 0_usize;
    let mut bytes = text.bytes().enumerate().skip(start);
    while let Some((at, byte)) = bytes.next() {
        match byte {
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth == 1 => break,
            b'}' | b']' => depth -= 1,
            b'"' => {
                // Of the object's own strings, a key is the one a colon follows.
                let named = text.get(at..).unwrap().strip_prefix(quoted.as_str());
                if depth == 1 && named.is_some_and(|rest| rest.trim_start().starts_with(':')) {
                    return at;
                }
                // The rest of the string: a quote inside it is escaped.
                while let Some((_, byte)) = bytes.next() {
                    match byte {
                        b'\\' => {
                            bytes.next();
                        }
                        b'"' => break,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    panic!("no key {key:?} in the first object of {text}");
}

/// The keys of `object` in the order in which the first JSON object in `text`, the text `object` was read from,
/// writes them: by the byte offset of each ([`key_offset`]). `serde_json`'s `Value` sorts an object's keys (the
/// workspace does not turn `preserve_order` on), so a test that checks the order of a response's keys reads it from
/// the response's text. Every key of `object` has to be in the text, and a key the test does not expect is in the
/// answer.
#[track_caller]
pub fn keys_as_written<'a>(text: &str, object: &'a Value) -> Vec<&'a str> {
    let mut keys: Vec<&str> = object
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_by_key(|key| key_offset(text, key));
    keys
}

/// The seed of a run: `PERSIA_SYSTEM_SEED`, or a fixed one. One variable for every seeded test of the crate, the
/// system scenarios and the differential test of `tests/grpc`: a failure prints the seed that replays it.
pub fn seed() -> u64 {
    std::env::var("PERSIA_SYSTEM_SEED").map_or(0x5EED_2026_1224, |seed| seed.parse().unwrap())
}

/// xorshift64*: seeded, and no dependency.
pub struct Rng(u64);

impl Rng {
    /// A generator for one `stream` of a seed: each client and each round has its own.
    pub fn new(seed: u64, stream: u64) -> Self {
        let mixed =
            (seed ^ stream.wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        Self(mixed | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number below `bound`.
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}
