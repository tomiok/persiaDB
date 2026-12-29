//! The server's own listener (SPEC §12.2 "Load limits"; ROADMAP 13.0.12 and 13.0.24; ADR-0079 item 12).
//!
//! tonic's accept loop takes any stream of connections and, when the stream yields an error, asks again at once:
//! with tonic's own stream, a process out of file descriptors retried the failed accept with no pause and took a
//! whole core (ROADMAP 13.0.24). [`Incoming`] never yields an error. It waits [`ACCEPT_PAUSE`] after an accept the
//! operating system refused, and it accepts only while the server holds fewer connections than its limit: a
//! [`Conn`] holds a permit from its accept until the transport drops it. A [`Conn`] whose peer sends no byte within
//! the silent-peer bound fails its read, which makes the transport close it.
//!
//! At the limit it still accepts [`RESERVE`] connections more, for the health checks (SPEC §12.2 "Health"; ROADMAP
//! 13.0.44; ADR-0079 item 14): a [`Conn`] of the reserve says so in its [`ConnInfo`], which the transport gives each
//! of its requests, and fails its read [`RESERVE_LIFETIME`] after its accept, so that no peer holds the reserve.
//!
//! With TLS (SPEC §12.3; ROADMAP 13.0.11; ADR-0080 item 2) the listener also makes each connection's handshake, in
//! a task of its own, and yields the connection once the handshake has finished: an [`Io`] is the accepted socket
//! or a TLS stream over it. The handshake and the first byte of a request share the silent-peer bound, counted from
//! the accept, and a connection holds its place from the accept, its handshake included.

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
use tokio::task::JoinSet;
use tokio::time::Sleep;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tonic::codegen::tokio_stream::Stream;
use tonic::transport::server::Connected;

/// How long the listener waits after an accept that the operating system refused (SPEC §12.2): long enough that a
/// process out of file descriptors is idle, short enough that a freed descriptor is used at once to a person.
pub(crate) const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// The connections the server accepts beyond `--max-connections`, for the health checks alone (SPEC §12.2 "Load
/// limits" and "Health"; ROADMAP 13.0.44): a probe of a server at its limit is answered instead of waiting in the
/// listen queue.
pub(crate) const RESERVE: usize = 8;

/// How long a connection of the reserve lives, counted from its accept (SPEC §12.2 "Load limits"): long enough for
/// a probe and its answer, short enough that peers which keep their connections do not keep the reserve.
pub(crate) const RESERVE_LIFETIME: Duration = Duration::from_secs(1);

/// What the transport tells each request about its connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ConnInfo {
    /// Whether the connection is one of the reserve: it serves the health checks and nothing else.
    pub(crate) reserve: bool,
    /// Whether the peer presented a certificate in its handshake, which the handshake verified (SPEC §12.3
    /// "Client certificates"). Never over cleartext, and never when the server asks for none.
    pub(crate) client_cert: bool,
}

/// One accepted connection: its socket, the permit that counts it against `--max-connections` or against the
/// reserve, the timer of a peer that has not spoken yet, and the timer of a connection of the reserve.
#[derive(Debug)]
pub(crate) struct Conn {
    stream: TcpStream,
    /// Set until the peer's first byte was read: past it a read fails, and the transport closes the connection.
    /// Boxed because a timer does not move once polled, and the transport moves a connection it has not polled.
    silent: Option<Pin<Box<Sleep>>>,
    /// Set for a connection of the reserve: past it a read fails, whatever the peer has sent.
    reserve: Option<Pin<Box<Sleep>>>,
    /// Given back when the transport drops the connection, whatever ended it.
    _permit: OwnedSemaphorePermit,
}

impl Conn {
    /// A connection that holds `permit`. `reserve` is how long it lives when it is one of the reserve.
    fn new(
        stream: TcpStream,
        permit: OwnedSemaphorePermit,
        silent_bound: Duration,
        reserve: Option<Duration>,
    ) -> Self {
        Self {
            stream,
            silent: Some(Box::pin(tokio::time::sleep(silent_bound))),
            reserve: reserve.map(|lifetime| Box::pin(tokio::time::sleep(lifetime))),
            _permit: permit,
        }
    }

    /// When the silent-peer bound passes for a peer that has sent nothing yet: the time the listener gives a TLS
    /// handshake and the first byte of a request together (SPEC §12.3).
    fn silent_deadline(&self) -> Option<tokio::time::Instant> {
        self.silent.as_ref().map(|timer| timer.deadline())
    }

    /// The failure of a connection of the reserve that has reached its time, whatever it has read or has to write
    /// (SPEC §12.2 "Load limits"). Asked at every read, write and flush, which also wakes the transport when the
    /// time passes: at the reads alone, a peer that reads nothing would keep its connection, since a transport with
    /// an answer it cannot write does not read (found in the review of part 39, by a run).
    fn past_its_time(&mut self, cx: &mut Context<'_>) -> Option<io::Error> {
        let timer = self.reserve.as_mut()?;
        timer.as_mut().poll(cx).is_ready().then(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "a connection of the health checks' reserve reached its time",
            )
        })
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(err) = self.past_its_time(cx) {
            return Poll::Ready(Err(err));
        }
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
        if let Some(err) = self.past_its_time(cx) {
            return Poll::Ready(Err(err));
        }
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(err) = self.past_its_time(cx) {
            return Poll::Ready(Err(err));
        }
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
        if let Some(err) = self.past_its_time(cx) {
            return Poll::Ready(Err(err));
        }
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

impl Connected for Conn {
    type ConnectInfo = ConnInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        ConnInfo {
            reserve: self.reserve.is_some(),
            client_cert: false,
        }
    }
}

/// A connection as the transport gets it (SPEC §12.3): the accepted socket, or a TLS stream over it whose handshake
/// the listener made. Either gives its requests the same [`ConnInfo`].
pub(crate) enum Io {
    /// Cleartext: the server has no TLS.
    Plain(Conn),
    /// TLS, after its handshake.
    Tls {
        /// Boxed: a TLS session is some kilobytes, and the transport moves a connection it has not polled.
        stream: Box<TlsStream<Conn>>,
        /// Set until the first byte of a request was read: past it a read fails, as a silent peer's does over
        /// cleartext. The socket's own timer ended at the handshake's first byte, so it cannot be the one.
        silent: Option<Pin<Box<Sleep>>>,
    },
}

impl std::fmt::Debug for Io {
    /// The kind alone: nothing of a TLS session.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Plain(_) => "Io::Plain",
            Self::Tls { .. } => "Io::Tls",
        })
    }
}

impl AsyncRead for Io {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(conn) => Pin::new(conn).poll_read(cx, buf),
            Self::Tls { stream, silent } => {
                let before = buf.filled().len();
                let read = Pin::new(&mut **stream).poll_read(cx, buf);
                match &read {
                    // The peer sent a byte of a request: from here on it may be idle for as long as it likes.
                    Poll::Ready(Ok(())) if buf.filled().len() > before => *silent = None,
                    Poll::Pending => {
                        if let Some(timer) = silent.as_mut()
                            && timer.as_mut().poll(cx).is_ready()
                        {
                            return Poll::Ready(Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "the peer sent nothing after its TLS handshake",
                            )));
                        }
                    }
                    Poll::Ready(_) => {}
                }
                read
            }
        }
    }
}

impl AsyncWrite for Io {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Plain(conn) => Pin::new(conn).poll_write(cx, buf),
            Self::Tls { stream, .. } => Pin::new(&mut **stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(conn) => Pin::new(conn).poll_flush(cx),
            Self::Tls { stream, .. } => Pin::new(&mut **stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(conn) => Pin::new(conn).poll_shutdown(cx),
            Self::Tls { stream, .. } => Pin::new(&mut **stream).poll_shutdown(cx),
        }
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Plain(conn) => Pin::new(conn).poll_write_vectored(cx, bufs),
            Self::Tls { stream, .. } => Pin::new(&mut **stream).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Plain(conn) => conn.is_write_vectored(),
            Self::Tls { stream, .. } => stream.is_write_vectored(),
        }
    }
}

impl Connected for Io {
    type ConnectInfo = ConnInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        match self {
            Self::Plain(conn) => conn.connect_info(),
            // After the handshake, which is where an `Io` over TLS is made: the session then holds the
            // certificate the peer presented and the handshake verified, or none.
            Self::Tls { stream, .. } => {
                let (conn, session) = stream.get_ref();
                ConnInfo {
                    client_cert: session.peer_certificates().is_some(),
                    ..conn.connect_info()
                }
            }
        }
    }
}

/// The TLS handshake of one accepted connection (SPEC §12.3): the connection as the transport gets it, or why the
/// handshake failed. It has the time that is left of the silent-peer bound, which then also bounds the first byte
/// of a request. A connection of the reserve fails its reads and writes at its own time, so its handshake ends
/// there too.
async fn handshake(acceptor: TlsAcceptor, conn: Conn) -> io::Result<Io> {
    let deadline = conn.silent_deadline();
    let stream = match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, acceptor.accept(conn))
            .await
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the TLS handshake did not finish in time",
                )
            })??,
        None => acceptor.accept(conn).await?,
    };
    Ok(Io::Tls {
        stream: Box::new(stream),
        silent: deadline.map(|deadline| Box::pin(tokio::time::sleep_until(deadline))),
    })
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

/// The places of the connections: those of the limit, those of the reserve beyond it, and the two times of a
/// connection.
#[derive(Clone)]
struct Places {
    /// One permit a connection, up to `--max-connections`.
    gate: Arc<Semaphore>,
    /// One permit a connection of the reserve, up to [`RESERVE`].
    reserve: Arc<Semaphore>,
    silent_bound: Duration,
    reserve_lifetime: Duration,
}

/// The next connection: a permit first, so that nothing is accepted when the limit and the reserve are both held,
/// then accepts until one succeeds. A permit of the reserve is taken only when the limit has none.
async fn next_conn(listener: Arc<TcpListener>, places: Places) -> Conn {
    let (permit, mut reserved) = tokio::select! {
        biased;
        permit = Arc::clone(&places.gate).acquire_owned() => (permit, false),
        permit = Arc::clone(&places.reserve).acquire_owned() => (permit, true),
    };
    let mut permit = match permit {
        Ok(permit) => permit,
        // Neither is ever closed. A closed one admits nothing: wait for the stop.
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
                // Which kind it is, is decided here, at the accept: a place of the limit that came free while
                // this accept waited is taken, and the reserve's given back.
                if reserved && let Ok(place) = Arc::clone(&places.gate).try_acquire_owned() {
                    permit = place;
                    reserved = false;
                }
                let lifetime = reserved.then_some(places.reserve_lifetime);
                return Conn::new(stream, permit, places.silent_bound, lifetime);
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

/// The stream of connections the transport serves: at most `max_connections` at a time and [`RESERVE`] more for
/// the health checks, and never an error.
pub(crate) struct Incoming {
    /// `None` once the stop began: the listener is closed then, and nothing more is accepted.
    listener: Option<Arc<TcpListener>>,
    places: Places,
    next: Pin<Box<dyn Future<Output = Conn> + Send>>,
    /// Completes when the stop begins (SPEC §14), until it has.
    stopped: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    /// What makes a connection's TLS handshake; `None` serves cleartext (SPEC §12.3).
    tls: Option<TlsAcceptor>,
    /// The handshakes in progress, one task a connection, so that a slow peer delays no other. At most the limit
    /// and the reserve together: each holds its connection, and with it the connection's place. Dropped at the
    /// stop, with their connections.
    handshakes: JoinSet<io::Result<Io>>,
}

impl Incoming {
    /// Accepts on `listener`, holding at most `max_connections` connections, at least one, with [`RESERVE`] more
    /// for the health checks, and closing one whose peer sent nothing for `silent_bound`. It closes the listener
    /// when `stopped` completes, and yields nothing from then on: the stop closes the listener first, and tells the
    /// transport later (SPEC §14), so the transport must not be the one that drops it. Dropping it closes the
    /// listener too.
    pub(crate) fn new(
        listener: TcpListener,
        max_connections: usize,
        silent_bound: Duration,
        stopped: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        let listener = Arc::new(listener);
        let places = Places {
            gate: Arc::new(Semaphore::new(
                max_connections.clamp(1, Semaphore::MAX_PERMITS),
            )),
            reserve: Arc::new(Semaphore::new(RESERVE)),
            silent_bound,
            reserve_lifetime: RESERVE_LIFETIME,
        };
        let next = Box::pin(next_conn(Arc::clone(&listener), places.clone()));
        Self {
            listener: Some(listener),
            places,
            next,
            stopped: Some(Box::pin(stopped)),
            tls: None,
            handshakes: JoinSet::new(),
        }
    }

    /// The same stream, whose connections are TLS when `tls` is given (SPEC §12.3): each is yielded once its
    /// handshake has finished, and a connection whose handshake fails is dropped and logged at `debug`.
    pub(crate) fn secured(mut self, tls: Option<&crate::tls::Tls>) -> Self {
        self.tls = tls.map(|tls| tls.acceptor().clone());
        self
    }

    /// The gate of the connections, for a test to read how many the server holds.
    #[cfg(test)]
    pub(crate) fn gate(&self) -> Arc<Semaphore> {
        Arc::clone(&self.places.gate)
    }

    /// The reserve, for a test to read how many of its connections the server holds.
    #[cfg(test)]
    fn reserve(&self) -> Arc<Semaphore> {
        Arc::clone(&self.places.reserve)
    }

    /// The same stream with connections of the reserve that live for `lifetime`: a test does not wait a second.
    #[cfg(test)]
    fn living(mut self, lifetime: Duration) -> Self {
        self.places.reserve_lifetime = lifetime;
        if let Some(listener) = &self.listener {
            self.next = Box::pin(next_conn(Arc::clone(listener), self.places.clone()));
        }
        self
    }
}

impl Stream for Incoming {
    type Item = Result<Io, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(stopped) = self.stopped.as_mut()
            && stopped.as_mut().poll(cx).is_ready()
        {
            // The accept that was waiting holds the other reference to the listener: both go, and it is closed.
            self.stopped = None;
            self.listener = None;
            self.next = Box::pin(std::future::pending());
            // A handshake in progress goes with its connection (SPEC §14): dropping the set ends its tasks.
            self.handshakes = JoinSet::new();
        }
        // Never woken again, and never `None`: the transport takes the end of this stream for its own stop.
        let Some(listener) = self.listener.clone() else {
            return Poll::Pending;
        };
        loop {
            // A handshake that has finished first: its connection is ready to be served. An empty set is ready
            // with nothing, and wakes nobody: the accept below does.
            match self.handshakes.poll_join_next(cx) {
                Poll::Ready(Some(Ok(Ok(io)))) => return Poll::Ready(Some(Ok(io))),
                Poll::Ready(Some(Ok(Err(err)))) => {
                    // At `debug` and no higher: a peer must not be able to fill the log (SPEC §12.3).
                    tracing::debug!("a TLS handshake failed: {err}");
                    continue;
                }
                Poll::Ready(Some(Err(err))) => {
                    // The task panicked: its connection is gone, and the listener goes on.
                    tracing::error!("a TLS handshake ended abnormally: {err}");
                    continue;
                }
                Poll::Ready(None) | Poll::Pending => {}
            }
            let conn = ready!(self.next.as_mut().poll(cx));
            self.next = Box::pin(next_conn(Arc::clone(&listener), self.places.clone()));
            let Some(acceptor) = self.tls.clone() else {
                return Poll::Ready(Some(Ok(Io::Plain(conn))));
            };
            // Polled at the top of the loop, which also registers this task for the handshake's end.
            self.handshakes.spawn(handshake(acceptor, conn));
        }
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

    async fn accepted(incoming: &mut Incoming) -> Io {
        tokio::time::timeout(Duration::from_secs(10), incoming.next())
            .await
            .expect("a connection is accepted")
            .unwrap()
            .unwrap()
    }

    /// SPEC §12.2 "Load limits" (ROADMAP 13.0.44): at the limit the server accepts for the reserve only,
    /// [`RESERVE`] connections that say what they are, and with the reserve held too it accepts nothing, until a
    /// connection ends. A connection that takes a place of the limit is never one of the reserve.
    #[test]
    fn at_the_limit_only_the_reserve_is_accepted_and_past_it_nothing() {
        // The two constants the SPEC states.
        assert_eq!((RESERVE, RESERVE_LIFETIME), (8, Duration::from_secs(1)));
        runtime().block_on(async {
            let (incoming, addr) = listening(2, Duration::from_secs(3600)).await;
            let mut incoming = incoming.living(Duration::from_secs(3600));
            let (gate, reserve) = (incoming.gate(), incoming.reserve());
            // One peer more than the server takes: the last connects to the listen queue, where the operating
            // system answers it and the server does not take it.
            let mut peers = Vec::new();
            for _ in 0..=(2 + RESERVE) {
                peers.push(TcpStream::connect(addr).await.unwrap());
            }
            let first = accepted(&mut incoming).await;
            let second = accepted(&mut incoming).await;
            assert!(!first.connect_info().reserve && !second.connect_info().reserve);
            assert_eq!(gate.available_permits(), 0);
            let mut reserved = Vec::new();
            for _ in 0..RESERVE {
                let conn = accepted(&mut incoming).await;
                assert!(conn.connect_info().reserve, "accepted at the limit");
                reserved.push(conn);
            }
            assert_eq!(reserve.available_permits(), 0);
            let waited = tokio::time::timeout(Duration::from_millis(200), incoming.next()).await;
            assert!(
                waited.is_err(),
                "a connection was accepted past the reserve"
            );

            // A place of the limit comes free: the peer that waited takes it.
            drop(first);
            let last = accepted(&mut incoming).await;
            assert!(!last.connect_info().reserve);
            assert_eq!(gate.available_permits(), 0);
            // A place of the reserve comes free: a new peer takes that, the limit being held.
            reserved.pop();
            peers.push(TcpStream::connect(addr).await.unwrap());
            let again = accepted(&mut incoming).await;
            assert!(again.connect_info().reserve);
            drop((second, last, again, reserved));
            assert_eq!(gate.available_permits(), 2);
            assert_eq!(reserve.available_permits(), RESERVE);
        });
    }

    /// Which kind a connection is, is decided at its accept: the listener that waited for a peer with a place of
    /// the reserve, the limit being held then, gives the peer a place of the limit that came free meanwhile.
    #[test]
    fn a_place_that_came_free_before_the_accept_is_taken_instead_of_the_reserves() {
        runtime().block_on(async {
            let (incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let mut incoming = incoming.living(Duration::from_secs(3600));
            let (gate, reserve) = (incoming.gate(), incoming.reserve());
            let _first_peer = TcpStream::connect(addr).await.unwrap();
            let first = accepted(&mut incoming).await;
            // No peer: the listener takes a place of the reserve and waits for one.
            let waited = tokio::time::timeout(Duration::from_millis(50), incoming.next()).await;
            assert!(waited.is_err());
            assert_eq!(reserve.available_permits(), RESERVE - 1);
            drop(first);
            let _second_peer = TcpStream::connect(addr).await.unwrap();
            let second = accepted(&mut incoming).await;
            assert!(!second.connect_info().reserve);
            assert_eq!(gate.available_permits(), 0);
            assert_eq!(reserve.available_permits(), RESERVE);
        });
    }

    /// SPEC §12.2 "Load limits": a connection of the reserve fails its read at its time, whatever its peer sent,
    /// so that the transport closes it and no peer holds the reserve. A connection of the limit has no such time.
    /// The byte the peer sent may be read before the time or not: no read succeeds after it.
    #[test]
    fn a_connection_of_the_reserve_ends_at_its_time_whatever_its_peer_sent() {
        runtime().block_on(async {
            let lifetime = Duration::from_millis(100);
            let (incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let mut incoming = incoming.living(lifetime);
            let reserve = incoming.reserve();
            let mut speaking = TcpStream::connect(addr).await.unwrap();
            let mut held = accepted(&mut incoming).await;
            let mut probing = TcpStream::connect(addr).await.unwrap();
            let mut reserved = accepted(&mut incoming).await;
            assert!(reserved.connect_info().reserve);

            let mut byte = [0_u8; 1];
            probing.write_all(b"x").await.unwrap();
            let reads = async {
                loop {
                    if let Err(cut) = reserved.read(&mut byte).await {
                        break cut;
                    }
                }
            };
            let cut = tokio::time::timeout(Duration::from_secs(10), reads)
                .await
                .expect("the read of a connection of the reserve ends at its time");
            assert_eq!(cut.kind(), io::ErrorKind::TimedOut);
            drop(reserved);
            assert_eq!(reserve.available_permits(), RESERVE);

            speaking.write_all(b"x").await.unwrap();
            assert_eq!(held.read(&mut byte).await.unwrap(), 1);
            let idle = tokio::time::timeout(lifetime * 3, held.read(&mut byte)).await;
            assert!(idle.is_err(), "a connection of the limit was cut: {idle:?}");
        });
    }

    /// SPEC §12.2 "Load limits": a peer that reads nothing does not keep its connection of the reserve. The
    /// transport that has an answer it cannot write stops reading, so the time fails the writes and the flushes
    /// too.
    #[test]
    fn a_connection_of_the_reserve_ends_at_its_time_though_its_peer_reads_nothing() {
        runtime().block_on(async {
            let (incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let mut incoming = incoming.living(Duration::from_millis(100));
            let _held_peer = TcpStream::connect(addr).await.unwrap();
            let _held = accepted(&mut incoming).await;
            let _deaf = TcpStream::connect(addr).await.unwrap();
            let mut reserved = accepted(&mut incoming).await;
            assert!(reserved.connect_info().reserve);

            // More than the two sockets buffer: the writes fill them and wait, and the time ends the wait. A
            // write that came after the time fails at once.
            let chunk = vec![0_u8; 1 << 16];
            let writes = async {
                loop {
                    if let Err(cut) = reserved.write_all(&chunk).await {
                        break cut;
                    }
                }
            };
            let cut = tokio::time::timeout(Duration::from_secs(10), writes)
                .await
                .expect("the write of a connection of the reserve ends at its time");
            assert_eq!(cut.kind(), io::ErrorKind::TimedOut);
            let flushed = std::future::poll_fn(|cx| Pin::new(&mut reserved).poll_flush(cx)).await;
            assert_eq!(flushed.unwrap_err().kind(), io::ErrorKind::TimedOut);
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
            let accepted = accepted(&mut incoming).await;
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
