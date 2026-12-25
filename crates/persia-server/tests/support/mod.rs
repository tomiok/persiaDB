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
