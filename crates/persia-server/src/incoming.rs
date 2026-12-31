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
//! On a server that authenticates, a connection that has authenticated nothing gives its place to a new one when the
//! limit is held (SPEC §12.3 "What authentication bounds"; ROADMAP 13.0.53; ADR-0080 item 12): [`make_room`].
//!
//! A connection whose peer does not read a response in the request timeout ends too (SPEC §12.2 "Load limits"; ROADMAP
//! 13.0.47; ADR-0079 item 16): the request-id service lists the responses in the connection's [`Unsent`].
//!
//! With TLS (SPEC §12.3; ROADMAP 13.0.11; ADR-0080 item 2) the listener also makes each connection's handshake, in
//! a task of its own, and yields the connection once the handshake has finished: an [`Io`] is the accepted socket
//! or a TLS stream over it. The handshake and the first byte of a request share the silent-peer bound, counted from
//! the accept, and a connection holds its place from the accept, its handshake included.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::JoinSet;
use tokio::time::Sleep;
use tokio_rustls::server::TlsStream;
use tonic::codegen::tokio_stream::Stream;
use tonic::transport::server::Connected;

use crate::peers::{Peer, Room, Seat, Strangers};
use crate::security::Security;
use crate::tls::Tls;
use crate::unsent::Unsent;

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

/// How long a new connection waits for the place of the one that was ended for it (SPEC §12.3): that one ends at its
/// next poll, so this is for a server whose threads are all busy. Past it the new one is of the reserve.
const ROOM_WAIT: Duration = Duration::from_millis(100);

/// What the transport tells each request about its connection.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnInfo {
    /// Whether the connection is one of the reserve: it serves the health checks and nothing else.
    pub(crate) reserve: bool,
    /// Whether the peer presented a certificate in its handshake, which the handshake verified (SPEC §12.3
    /// "Client certificates"). Never over cleartext, and never when the server asks for none.
    pub(crate) client_cert: bool,
    /// The connection's peer, on a server that authenticates.
    pub(crate) peer: Option<Arc<Peer>>,
    /// The connection's responses that are not sent yet, where the service lists each one it answers.
    pub(crate) unsent: Arc<Unsent>,
}

/// One accepted connection: its socket, the permit that counts it against `--max-connections` or against the
/// reserve, the timer of a peer that has not spoken yet, the timer of a connection of the reserve, and that of the
/// responses the peer has not read.
#[derive(Debug)]
pub(crate) struct Conn {
    stream: TcpStream,
    /// Set until the peer's first byte was read: past it a read fails, and the transport closes the connection.
    /// Boxed because a timer does not move once polled, and the transport moves a connection it has not polled.
    silent: Option<Pin<Box<Sleep>>>,
    /// Set for a connection of the reserve: past it a read fails, whatever the peer has sent.
    reserve: Option<Pin<Box<Sleep>>>,
    /// The responses that are not sent yet, each with the time it is late at: past the first of them a read, a write
    /// and a flush fail.
    unsent: Arc<Unsent>,
    /// The timer of `unsent`, made at its first response.
    late: Option<Pin<Box<Sleep>>>,
    /// The connection's peer, on a server that authenticates. Its place among those that have authenticated nothing
    /// goes with the connection.
    peer: Option<Seat>,
    /// Whether another connection takes this one's place.
    replaced: Replaced,
    /// Given back when the transport drops the connection, whatever ended it. On a server that authenticates the
    /// [`Seat`] has it.
    permit: Option<OwnedSemaphorePermit>,
}

/// What a connection knows of being replaced (SPEC §12.3 "What authentication bounds").
#[derive(Debug)]
enum Replaced {
    /// It never is: the server authenticates nobody, or its peer has authenticated.
    Never,
    /// It may be: this completes when it is, and fails once its peer has authenticated.
    When(oneshot::Receiver<()>),
    /// It was.
    Now,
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
            unsent: Arc::default(),
            late: None,
            peer: None,
            replaced: Replaced::Never,
            permit: Some(permit),
        }
    }

    /// The same connection, of a server that authenticates, accepted from `address`: one of the limit has a place
    /// among `strangers` until its peer authenticates, and one of the reserve has none, since it ends by itself.
    fn of_a_stranger(mut self, strangers: &Arc<Strangers>, address: IpAddr) -> Self {
        let peer = if self.reserve.is_some() {
            Arc::new(Peer::default())
        } else {
            let (peer, ended) = strangers.admit(address);
            self.replaced = Replaced::When(ended);
            peer
        };
        self.peer = Some(Seat::new(peer, self.permit.take()));
        self
    }

    /// The connection's peer, on a server that authenticates.
    fn peer(&self) -> Option<&Arc<Peer>> {
        self.peer.as_ref().map(Seat::peer)
    }

    /// When the silent-peer bound passes for a peer that has sent nothing yet: the time the listener gives a TLS
    /// handshake and the first byte of a request together (SPEC §12.3).
    fn silent_deadline(&self) -> Option<tokio::time::Instant> {
        self.silent.as_ref().map(|timer| timer.deadline())
    }

    /// The failure of a connection that was replaced (SPEC §12.3 "What authentication bounds"), of one whose peer has
    /// not read a response in its time, and of a connection of the reserve that has reached its time, whatever it has
    /// read or has to write (SPEC §12.2 "Load limits"). Asked at every read, write and flush, which also wakes the
    /// transport when it happens: at the reads alone, a peer that reads nothing would keep its connection, since a transport with
    /// an answer it cannot write does not read (found in the review of part 39, by a run).
    fn is_over(&mut self, cx: &mut Context<'_>) -> Option<io::Error> {
        if let Replaced::When(ended) = &mut self.replaced
            && let Poll::Ready(told) = Pin::new(ended).poll(cx)
        {
            self.replaced = match told {
                Ok(()) => Replaced::Now,
                Err(_) => Replaced::Never,
            };
        }
        if matches!(self.replaced, Replaced::Now) {
            return Some(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "a connection that had authenticated nothing gave its place to a new one",
            ));
        }
        if self.is_late(cx) {
            return Some(io::Error::new(
                io::ErrorKind::TimedOut,
                "the peer did not read a response within the request timeout",
            ));
        }
        let timer = self.reserve.as_mut()?;
        timer.as_mut().poll(cx).is_ready().then(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "a connection of the health checks' reserve reached its time",
            )
        })
    }

    /// Whether a response is late (SPEC §12.2 "Load limits"; ROADMAP 13.0.47). A response is listed before the
    /// transport has it, so the write of its headers is what arms the timer.
    fn is_late(&mut self, cx: &mut Context<'_>) -> bool {
        let Some(due) = self.unsent.due() else {
            return false;
        };
        let timer = self
            .late
            .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(due)));
        if timer.deadline() != due {
            timer.as_mut().reset(due);
        }
        timer.as_mut().poll(cx).is_ready()
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(err) = self.is_over(cx) {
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
        if let Some(err) = self.is_over(cx) {
            return Poll::Ready(Err(err));
        }
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(err) = self.is_over(cx) {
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
        if let Some(err) = self.is_over(cx) {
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
            peer: self.peer().cloned(),
            unsent: Arc::clone(&self.unsent),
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
/// there too, and so does the
/// handshake of one that is replaced.
///
/// `proves` says that a client's certificate is all the server asks for: a peer that presented one has then
/// authenticated (SPEC §12.3 "What authentication bounds").
async fn handshake(tls: Tls, conn: Conn, proves: bool) -> io::Result<Io> {
    let deadline = conn.silent_deadline();
    let stream = match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, tls.accept(conn))
            .await
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the TLS handshake did not finish in time",
                )
            })??,
        None => tls.accept(conn).await?,
    };
    let (conn, session) = stream.get_ref();
    if proves
        && session.peer_certificates().is_some()
        && let Some(peer) = conn.peer()
    {
        // `false` is a connection that was replaced a moment before: its next read says so.
        peer.prove();
    }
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
    /// The connections of the limit that have authenticated nothing: `None` when the server authenticates nobody.
    strangers: Option<Arc<Strangers>>,
}

/// A place of the limit for a new connection, when there was none before its accept: one that came free meanwhile, or
/// on a server that authenticates (SPEC §12.3 "What authentication bounds"; ROADMAP 13.0.53) the place of a connection
/// that has authenticated nothing, which is ended, and its place waited for, so the server never holds more than the
/// limit. `None` when every connection has authenticated or the server authenticates nobody.
async fn make_room(places: &Places) -> Option<OwnedSemaphorePermit> {
    let Some(strangers) = &places.strangers else {
        return Arc::clone(&places.gate).try_acquire_owned().ok();
    };
    match strangers.make_room(&places.gate) {
        Room::Free(place) => return Some(place),
        Room::Coming => {}
        Room::Full => return None,
    }
    let place = Arc::clone(&places.gate).acquire_owned();
    let place = tokio::time::timeout(ROOM_WAIT, place).await.ok()?.ok();
    tracing::debug!("a connection that had authenticated nothing gave its place to a new one");
    place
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
            Ok((stream, address)) => {
                if let Err(err) = stream.set_nodelay(true) {
                    tracing::debug!("setting TCP_NODELAY on a connection: {err}");
                }
                // Which kind it is, is decided here, at the accept: a place of the limit that came free while
                // this accept waited is taken, and the reserve's given back.
                // With none free, a connection that has authenticated nothing may have to give it one.
                if reserved && let Some(place) = make_room(&places).await {
                    permit = place;
                    reserved = false;
                }
                let lifetime = reserved.then_some(places.reserve_lifetime);
                let conn = Conn::new(stream, permit, places.silent_bound, lifetime);
                return match &places.strangers {
                    Some(strangers) => conn.of_a_stranger(strangers, address.ip()),
                    None => conn,
                };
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
    tls: Option<Tls>,
    /// Whether a client's certificate is all the server asks for.
    certificate_proves: bool,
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
            strangers: None,
        };
        let next = Box::pin(next_conn(Arc::clone(&listener), places.clone()));
        Self {
            listener: Some(listener),
            places,
            next,
            stopped: Some(Box::pin(stopped)),
            tls: None,
            certificate_proves: false,
            handshakes: JoinSet::new(),
        }
    }

    /// The same stream, as `security` asks (SPEC §12.3). With TLS each connection is yielded once its handshake has
    /// finished, and one whose handshake fails is dropped and logged at `debug`. When a call must authenticate, a
    /// connection that has authenticated nothing gives its place to a new one at the limit.
    pub(crate) fn secured(mut self, security: &Security) -> Self {
        self.tls.clone_from(&security.tls);
        self.certificate_proves = security.asks_client_certificate() && security.api_keys.is_none();
        self.places.strangers = security.authenticates().then(Arc::default);
        self.accept_anew()
    }

    /// The same stream after a change of its places, which the accept that waits had copied: nothing polled it yet.
    fn accept_anew(mut self) -> Self {
        if let Some(listener) = &self.listener {
            self.next = Box::pin(next_conn(Arc::clone(listener), self.places.clone()));
        }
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
        self.accept_anew()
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
            let Some(tls) = self.tls.clone() else {
                return Poll::Ready(Some(Ok(Io::Plain(conn))));
            };
            // Polled at the top of the loop, which also registers this task for the handshake's end.
            let proves = self.certificate_proves;
            self.handshakes.spawn(handshake(tls, conn, proves));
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

    /// SPEC §12.2 "Load limits" (ROADMAP 13.0.47): a response that its peer does not read ends the connection at its
    /// time, though the transport waits in a write; one that was sent in its time does not, and then the next one's
    /// time counts.
    #[test]
    fn a_connection_ends_at_the_time_of_its_oldest_unsent_response() {
        runtime().block_on(async {
            let (mut incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let _deaf = TcpStream::connect(addr).await.unwrap();
            let mut conn = accepted(&mut incoming).await;
            let unsent = conn.connect_info().unsent;
            let place = || Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap();
            let after = |millis| tokio::time::Instant::now() + Duration::from_millis(millis);

            // The first is due before the second, arms the timer, and is sent.
            let first = crate::unsent::Held::new(place(), Some((Arc::clone(&unsent), after(50))));
            conn.write_all(b"headers").await.unwrap();
            let due = after(400);
            let second = crate::unsent::Held::new(place(), Some((Arc::clone(&unsent), due)));
            conn.flush().await.unwrap();
            drop(first);

            let chunk = vec![0_u8; 1 << 16];
            let writes = async {
                loop {
                    if let Err(cut) = conn.write_all(&chunk).await {
                        break cut;
                    }
                }
            };
            let cut = tokio::time::timeout(Duration::from_secs(10), writes)
                .await
                .expect("the write ends at the response's time");
            assert_eq!(cut.kind(), io::ErrorKind::TimedOut);
            assert!(tokio::time::Instant::now() >= due, "cut early");
            let flushed = std::future::poll_fn(|cx| Pin::new(&mut conn).poll_flush(cx)).await;
            assert_eq!(flushed.unwrap_err().kind(), io::ErrorKind::TimedOut);
            drop(second);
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
            let (stop, stopped) = oneshot::channel::<()>();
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

    fn asks_for_a_key() -> Security {
        Security {
            api_keys: Some(crate::api_keys::ApiKeys::of_keys(&[
                "TEST-KEY-not-a-credential-0123456789",
            ])),
            ..Security::NONE
        }
    }

    /// Reads `conn` as the transport does, in a task, until a read fails; then the connection is dropped.
    fn served(mut conn: Io) -> tokio::task::JoinHandle<io::ErrorKind> {
        tokio::spawn(async move {
            let mut byte = [0_u8; 1];
            loop {
                if let Err(err) = conn.read(&mut byte).await {
                    return err.kind();
                }
            }
        })
    }

    /// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.53): on a server that authenticates, a new connection
    /// at the limit takes the place of the oldest one that has authenticated nothing, and is of the limit, not of
    /// the reserve. The server never holds more than the limit meanwhile. One that has authenticated is kept, and
    /// once all have, a new one is of the reserve.
    #[test]
    fn a_new_connection_takes_the_place_of_one_that_authenticated_nothing() {
        runtime().block_on(async {
            let (incoming, addr) = listening(2, Duration::from_secs(3600)).await;
            let mut incoming = incoming.secured(&asks_for_a_key());
            let (gate, reserve) = (incoming.gate(), incoming.reserve());
            let strangers = incoming.places.strangers.clone().unwrap();
            let mut peers = Vec::new();
            let mut open = Vec::new();
            for _ in 0..2 {
                peers.push(TcpStream::connect(addr).await.unwrap());
                let conn = accepted(&mut incoming).await;
                let peer = conn.connect_info().peer.unwrap();
                open.push((peer, served(conn)));
            }
            assert_eq!(strangers.count(), 2);
            // The older one authenticates: the other is the one that goes, and then each newcomer in its turn.
            assert!(open[0].0.prove());
            for _ in 0..3 {
                peers.push(TcpStream::connect(addr).await.unwrap());
                let conn = accepted(&mut incoming).await;
                assert!(!conn.connect_info().reserve);
                assert_eq!(gate.available_permits(), 0);
                assert_eq!(reserve.available_permits(), RESERVE);
                assert_eq!(strangers.count(), 1);
                let peer = conn.connect_info().peer.unwrap();
                let (replaced, ended) = open.pop().unwrap();
                assert_eq!(ended.await.unwrap(), io::ErrorKind::ConnectionAborted);
                assert!(!replaced.prove(), "it has no connection to authenticate");
                open.push((peer, served(conn)));
            }
            assert!(!open[0].1.is_finished(), "one that authenticated was ended");

            // Everyone has authenticated: the limit refuses, as on a server that authenticates nobody.
            assert!(open[1].0.prove());
            peers.push(TcpStream::connect(addr).await.unwrap());
            let conn = accepted(&mut incoming).await;
            assert!(conn.connect_info().reserve);
            // One of the reserve has no place to lose, and its peer is counted all the same.
            assert_eq!(strangers.count(), 0);
            assert!(conn.connect_info().peer.unwrap().prove());
            assert!(!open[0].1.is_finished() && !open[1].1.is_finished());
        });
    }

    /// The same for a connection whose peer reads nothing, which the transport only writes to, and for one that
    /// nothing polls: that one keeps its place, and the new connection is of the reserve after [`ROOM_WAIT`].
    #[test]
    fn a_connection_that_is_replaced_fails_its_writes_and_one_that_is_stuck_keeps_its_place() {
        runtime().block_on(async {
            let (incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let mut incoming = incoming.secured(&asks_for_a_key());
            let _deaf = TcpStream::connect(addr).await.unwrap();
            let mut conn = accepted(&mut incoming).await;
            let writes = tokio::spawn(async move {
                let chunk = vec![0_u8; 1 << 16];
                loop {
                    if let Err(err) = conn.write_all(&chunk).await {
                        return err.kind();
                    }
                }
            });
            let _second = TcpStream::connect(addr).await.unwrap();
            let mut stuck = accepted(&mut incoming).await;
            assert!(!stuck.connect_info().reserve);
            assert_eq!(writes.await.unwrap(), io::ErrorKind::ConnectionAborted);

            // Nothing polls `stuck`, so its place does not come free in time.
            let _third = TcpStream::connect(addr).await.unwrap();
            let third = accepted(&mut incoming).await;
            assert!(third.connect_info().reserve);
            // It ends all the same, whenever it is polled, at a read, a write and a flush.
            let read = stuck.read(&mut [0_u8; 1]).await.unwrap_err();
            let written = stuck.write(b"x").await.unwrap_err();
            let flushed = stuck.flush().await.unwrap_err();
            for err in [read, written, flushed] {
                assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
            }
        });
    }

    /// A server that authenticates nobody replaces no connection: the limit refuses a new one, as it did.
    #[test]
    fn a_server_that_authenticates_nobody_replaces_no_connection() {
        runtime().block_on(async {
            let (incoming, addr) = listening(1, Duration::from_secs(3600)).await;
            let mut incoming = incoming.secured(&Security::NONE);
            let _first = TcpStream::connect(addr).await.unwrap();
            let first = accepted(&mut incoming).await;
            assert!(first.connect_info().peer.is_none());
            let first = served(first);
            let _second = TcpStream::connect(addr).await.unwrap();
            let second = accepted(&mut incoming).await;
            assert!(second.connect_info().reserve);
            assert!(second.connect_info().peer.is_none());
            assert!(!first.is_finished());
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
