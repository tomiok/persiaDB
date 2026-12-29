//! The server's own listener (SPEC §12.2 "Load limits"; ROADMAP 13.0.12 and 13.0.24; ADR-0079 item 12).
//!
//! tonic's accept loop takes any stream of connections and, when the stream yields an error, asks again at once:
//! with tonic's own stream, a process out of file descriptors retried the failed accept with no pause and took a
//! whole core (ROADMAP 13.0.24). [`Incoming`] never yields an error. It waits [`ACCEPT_PAUSE`] after an accept the
//! operating system refused, and it accepts only while the server holds fewer connections than its limit: a
//! [`Conn`] holds a permit from its accept until the transport drops it. A [`Conn`] whose peer sends no byte within
//! the silent-peer bound fails its read, which makes the transport close it.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Sleep;
use tonic::codegen::tokio_stream::Stream;
use tonic::transport::server::{Connected, TcpConnectInfo};

/// How long the listener waits after an accept that the operating system refused (SPEC §12.2): long enough that a
/// process out of file descriptors is idle, short enough that a freed descriptor is used at once to a person.
pub(crate) const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// One accepted connection: its socket, the permit that counts it against `--max-connections`, and the timer of a
/// peer that has not spoken yet.
#[derive(Debug)]
pub(crate) struct Conn {
    stream: TcpStream,
    /// Set until the peer's first byte was read: past it a read fails, and the transport closes the connection.
    /// Boxed because a timer does not move once polled, and the transport moves a connection it has not polled.
    silent: Option<Pin<Box<Sleep>>>,
    /// Given back when the transport drops the connection, whatever ended it.
    _permit: OwnedSemaphorePermit,
}

impl Conn {
    fn new(stream: TcpStream, permit: OwnedSemaphorePermit, silent_bound: Duration) -> Self {
        Self {
            stream,
            silent: Some(Box::pin(tokio::time::sleep(silent_bound))),
            _permit: permit,
        }
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        match &read {
            // The peer spoke: from here on it may be idle for as long as it likes.
            Poll::Ready(Ok(())) if buf.filled().len() > before => self.silent = None,
            Poll::Pending => {
                if let Some(timer) = self.silent.as_mut()
                    && timer.as_mut().poll(cx).is_ready()
                {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the peer sent nothing after it connected",
                    )));
                }
            }
            // An end of the stream or a failure: the transport closes the connection for it.
            Poll::Ready(_) => {}
        }
        read
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

impl Connected for Conn {
    type ConnectInfo = TcpConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.stream.connect_info()
    }
}

/// Whether a failed accept is the fault of the connection that was being accepted, which its peer reset or aborted
/// before the server took it: the next accept is another connection, so it is tried at once. Every other failure
/// (no file descriptor, no memory, anything this list does not name) is the process's or the system's, and an accept
/// tried at once would fail the same way.
fn is_the_peers(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// The next connection: a permit first, so that nothing is accepted at the limit, then accepts until one succeeds.
async fn next_conn(
    listener: Arc<TcpListener>,
    gate: Arc<Semaphore>,
    silent_bound: Duration,
) -> Conn {
    let permit = match gate.acquire_owned().await {
        Ok(permit) => permit,
        // The gate is never closed. A closed one admits nothing: wait for the stop.
        Err(_) => std::future::pending().await,
    };
    // One warning for a run of failures, not one for each: ten a second would bury the log.
    let mut failing = false;
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                if let Err(err) = stream.set_nodelay(true) {
                    tracing::debug!("setting TCP_NODELAY on a connection: {err}");
                }
                return Conn::new(stream, permit, silent_bound);
            }
            Err(err) if is_the_peers(&err) => {
                tracing::debug!("a connection ended before it was accepted: {err}");
            }
            Err(err) => {
                if failing {
                    tracing::debug!("accepting a connection: {err}");
                } else {
                    failing = true;
                    tracing::warn!(
                        "accepting a connection: {err}; trying again every {ACCEPT_PAUSE:?}"
                    );
                }
                tokio::time::sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

/// The stream of connections the transport serves: at most `max_connections` at a time, and never an error.
pub(crate) struct Incoming {
    /// `None` once the stop began: the listener is closed then, and nothing more is accepted.
    listener: Option<Arc<TcpListener>>,
    gate: Arc<Semaphore>,
    silent_bound: Duration,
    next: Pin<Box<dyn Future<Output = Conn> + Send>>,
    /// Completes when the stop begins (SPEC §14), until it has.
    stopped: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl Incoming {
    /// Accepts on `listener`, holding at most `max_connections` connections, at least one, and closing one whose
    /// peer sent nothing for `silent_bound`. It closes the listener when `stopped` completes, and yields nothing
    /// from then on: the stop closes the listener first, and tells the transport later (SPEC §14), so the transport
    /// must not be the one that drops it. Dropping it closes the listener too.
    pub(crate) fn new(
        listener: TcpListener,
        max_connections: usize,
        silent_bound: Duration,
        stopped: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        let listener = Arc::new(listener);
        let gate = Arc::new(Semaphore::new(
            max_connections.clamp(1, Semaphore::MAX_PERMITS),
        ));
        let next = Box::pin(next_conn(
            Arc::clone(&listener),
            Arc::clone(&gate),
            silent_bound,
        ));
        Self {
            listener: Some(listener),
            gate,
            silent_bound,
            next,
            stopped: Some(Box::pin(stopped)),
        }
    }

    /// The gate of the connections, for a test to read how many the server holds.
    #[cfg(test)]
    pub(crate) fn gate(&self) -> Arc<Semaphore> {
        Arc::clone(&self.gate)
    }
}

impl Stream for Incoming {
    type Item = Result<Conn, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(stopped) = self.stopped.as_mut()
            && stopped.as_mut().poll(cx).is_ready()
        {
            // The accept that was waiting holds the other reference to the listener: both go, and it is closed.
            self.stopped = None;
            self.listener = None;
            self.next = Box::pin(std::future::pending());
        }
        // Never woken again, and never `None`: the transport takes the end of this stream for its own stop.
        let Some(listener) = self.listener.clone() else {
            return Poll::Pending;
        };
        let conn = ready!(self.next.as_mut().poll(cx));
        self.next = Box::pin(next_conn(
            listener,
            Arc::clone(&self.gate),
            self.silent_bound,
        ));
        Poll::Ready(Some(Ok(conn)))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tonic::codegen::tokio_stream::StreamExt as _;

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    async fn listening(
        max_connections: usize,
        silent_bound: Duration,
    ) -> (Incoming, std::net::SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        (
            Incoming::new(
                listener,
                max_connections,
                silent_bound,
                std::future::pending(),
            ),
            addr,
        )
    }

    /// SPEC §12.2: at the limit nothing is accepted, and a connection that ends makes room for the next.
    #[test]
    fn nothing_is_accepted_at_the_limit_until_a_connection_ends() {
        runtime().block_on(async {
            let (mut incoming, addr) = listening(2, Duration::from_secs(3600)).await;
            let gate = incoming.gate();
            let _a = TcpStream::connect(addr).await.unwrap();
            let _b = TcpStream::connect(addr).await.unwrap();
            // The third connects to the listen queue: the operating system answers it, the server does not take it.
            let _c = TcpStream::connect(addr).await.unwrap();
            let first = incoming.next().await.unwrap().unwrap();
            let second = incoming.next().await.unwrap().unwrap();
            assert_eq!(gate.available_permits(), 0);
            let waited = tokio::time::timeout(Duration::from_millis(200), incoming.next()).await;
            assert!(
                waited.is_err(),
                "a third connection was accepted at a limit of two"
            );
            drop(first);
            let third = tokio::time::timeout(Duration::from_secs(10), incoming.next())
                .await
                .expect("the third connection is accepted once one ended")
                .unwrap()
                .unwrap();
            assert_eq!(gate.available_permits(), 0);
            drop((second, third));
            assert_eq!(gate.available_permits(), 2);
        });
    }

    /// SPEC §14: the listener is closed when the stop begins, by this stream and not by the transport, which hears
    /// of the stop later. A connect is refused from then on; the stream yields nothing more and does not end,
    /// since the transport takes its end for a stop of its own; a connection it had accepted is untouched.
    #[test]
    fn the_listener_is_closed_when_the_stop_begins() {
        runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let mut incoming = Incoming::new(listener, 2, Duration::from_secs(3600), async move {
                stopped.await.ok();
            });
            let gate = incoming.gate();
            let _peer = TcpStream::connect(addr).await.unwrap();
            let accepted = incoming.next().await.unwrap().unwrap();
            assert!(TcpStream::connect(addr).await.is_ok(), "it listens");

            stop.send(()).unwrap();
            let waited = tokio::time::timeout(Duration::from_millis(50), incoming.next()).await;
            assert!(
                waited.is_err(),
                "the stream yielded or ended after the stop"
            );
            let refused = TcpStream::connect(addr).await;
            assert!(refused.is_err(), "the listener is still open");
            assert_eq!(
                gate.available_permits(),
                1,
                "the accepted connection is kept"
            );
            drop(accepted);
        });
    }

    /// SPEC §12.2: a peer that sent nothing is cut at the bound; one that spoke is not, however long it is idle
    /// afterwards.
    #[test]
    fn a_peer_that_never_speaks_fails_its_read_and_one_that_spoke_does_not() {
        runtime().block_on(async {
            let bound = Duration::from_millis(100);
            let (mut incoming, addr) = listening(4, bound).await;
            let _silent = TcpStream::connect(addr).await.unwrap();
            let mut speaking = TcpStream::connect(addr).await.unwrap();
            let mut silent_conn = incoming.next().await.unwrap().unwrap();
            let mut speaking_conn = incoming.next().await.unwrap().unwrap();
            speaking.write_all(b"x").await.unwrap();

            let mut byte = [0_u8; 1];
            let cut = tokio::time::timeout(Duration::from_secs(10), silent_conn.read(&mut byte))
                .await
                .expect("the silent peer's read ends at the bound")
                .unwrap_err();
            assert_eq!(cut.kind(), io::ErrorKind::TimedOut);

            assert_eq!(speaking_conn.read(&mut byte).await.unwrap(), 1);
            // Three bounds later the peer that spoke is still only waited for.
            let idle = tokio::time::timeout(bound * 3, speaking_conn.read(&mut byte)).await;
            assert!(idle.is_err(), "a peer that spoke was cut: {idle:?}");
        });
    }

    #[test]
    fn only_a_failure_of_the_connection_itself_is_retried_at_once() {
        for kind in [
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::ConnectionReset,
        ] {
            assert!(is_the_peers(&io::Error::from(kind)), "{kind:?}");
        }
        // EMFILE (24), ENFILE (23), ENOBUFS (105) and ENOMEM (12) as Linux numbers them, and a kind nothing names.
        for errno in [24, 23, 105, 12] {
            assert!(
                !is_the_peers(&io::Error::from_raw_os_error(errno)),
                "{errno}"
            );
        }
        assert!(!is_the_peers(&io::Error::other("unknown")));
    }
}
