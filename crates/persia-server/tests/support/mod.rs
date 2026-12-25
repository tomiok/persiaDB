//! Shared by the test binaries: a runtime built by hand (no `#[tokio::test]`), and the generated client over a
//! tonic `Channel` to a server on loopback.

#![allow(dead_code, clippy::unwrap_used)] // Each test binary uses its part; inputs are fixed.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use persia_proto::v1::persia_service_client::PersiaServiceClient;
use tonic::transport::{Channel, Endpoint};

/// How long a wait may take. Only a failure takes this long.
pub const LIMIT: Duration = Duration::from_secs(60);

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
