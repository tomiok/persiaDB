//! The Persia DB server (SPEC §12): the gRPC service of `persia.proto` over one embedded database.
//!
//! In development (ROADMAP 13.0). The server serves the eleven calls of `persia.proto`: `Commit` and `Stats`
//! (ROADMAP 13.0.4), the collection calls, `CreateCollection`, `ListCollections` and `DropCollection` (ROADMAP
//! 13.0.18), the document calls, `Put`, `Delete` and `Get` (ROADMAP 13.0.5), `Search` (ROADMAP 13.0.6), and the
//! unary blob calls, `PutBlob` and `GetBlob`, whose blob is one message of at most [`MAX_BLOB_BYTES`] of data (ROADMAP
//! 13.0.7), or less where the response limit is set under it. A failure is a gRPC status whose code follows the
//! embedded `ErrorCode`, named under the metadata key `persia-error-code`; a `Put` status the service returns also
//! carries `persia-put-count`, the documents of the messages put before the failing one; and every response the
//! service produces carries the call's `x-request-id` (ROADMAP 13.0.8; SPEC §12.2 "Errors" and "Request ids"). Two
//! settings bound a message (ROADMAP 13.0.12; SPEC §12.2 "Message sizes"): a request message is at most
//! `--max-request-bytes` long, 17 MiB by default,
//! and a `Get`, `Search` or `GetBlob` response at most `--max-response-bytes`, 128 MiB by default; a `Put` message
//! holds at most [`MAX_PUT_DOCUMENTS`] documents. What is over one of them is `RESOURCE_EXHAUSTED` with
//! `PERSIA_LIMIT`. The binary's flags and exit statuses are SPEC §14's: [`Config`], [`Failure::exit_status`].
//!
//! The library target exists for the binary and for the crate's tests, which run a server in their own process
//! through [`serve`]. It is not a published API.
//!
//! # How the server reaches the database
//!
//! Through [`persia::AsyncDb`], never `spawn_blocking` on a `Db` (ADR-0064, amended for ROADMAP 13.0.4). The
//! engine's work runs on the database's own threads, which `AsyncDb::close` joins. The server's runtime only
//! drives connections. A unary call whose client went away is a dropped future, and a dropped future skips its
//! queued job and cancels a search or a get that has started; a `Put` stream whose client cancelled may instead
//! read as ended (tonic reports a cancel as the end of the stream), so the end of a stream writes nothing. The
//! server bounds the writes it submits at a time (ROADMAP 13.0.5: a `Put` stream has one batch in flight, and every
//! write takes a permit of one gate), its connections, the calls it serves at a time, and how long a call waits for
//! the gate or for its client's next message (ROADMAP 13.0.12, its half about load; SPEC §12.2 "Load limits"). A call
//! counts among them until its response is sent, and a client has that same time to read it (ROADMAP 13.0.47). The
//! database's queue itself is not bounded.
//!
//! # Start and stop
//!
//! [`run`] binds the address before it opens the database, so an address in use creates no file, and accepts while
//! the database opens: the health checks `/livez` and `/readyz` are answered on the same port from then on (SPEC
//! §12.2 "Health"; ROADMAP 13.0.9), and a call answers that the server is starting. It stops on the
//! first SIGINT or SIGTERM (Ctrl-C on Windows), in this order: stop accepting and refuse writes; tell the transport
//! once no call has been in flight for [`QUIET`]; wait for the connections to end, all of it for at most the stop
//! bound (`--shutdown-timeout`); at the bound, answer the calls that are left; close the database (its final
//! commit); after a bound that cut the wait, serve the connections for [`FLUSH_WAIT`] more, so that those answers
//! are written; then drop the runtime, and with it any connection that is still open ([`serve`]; SPEC §14, ROADMAP
//! 13.0.20 and 13.0.10).
#![forbid(unsafe_code)]

mod api_keys;
mod blobs;
mod call;
mod config;
mod headers;
mod health;
mod incoming;
mod limits;
mod peers;
mod request_id;
mod security;
mod service;
mod status;
#[cfg(test)]
mod test_hold;
#[cfg(test)]
mod test_log;
mod tls;
mod unsent;

use std::fmt;
use std::future::Future;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use persia::{AsyncDb, ErrorCode, OpenOptions};
use persia_proto::v1::persia_service_server::PersiaServiceServer;
use tokio::net::TcpListener;
use tonic::transport::Server;

pub use api_keys::{
    ApiKeys, KeyFileError, MAX_KEY_BYTES, MAX_KEY_FILE_BYTES, MAX_KEYS, MIN_KEY_BYTES,
};
pub use config::{Config, DEFAULT_LISTEN, LogLevel};
use incoming::Incoming;
use limits::Limits;
pub use limits::{
    DEFAULT_MAX_CONCURRENT_REQUESTS, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_REQUEST_BYTES,
    DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_REQUEST_TIMEOUT_SECONDS, DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
    MAX_PUT_DOCUMENTS, MIN_MESSAGE_BYTES,
};
use request_id::WithRequestId;
pub use security::Security;
use service::Node;
pub use tls::{Tls, TlsError, install_provider};

/// How long the server still serves its connections after the close of a stop that the bound cut (SPEC §14;
/// ROADMAP 13.0.10): 1 second, a constant. A call that reaches the service in that time is answered, an answer not
/// yet written is, and a connection whose peer acknowledges the shutdown ends in order; a connection that is still
/// open after it ends with the process.
pub const FLUSH_WAIT: Duration = Duration::from_secs(1);

/// How long no call may have been in flight before a stop tells the transport, which then sends every connection
/// its `GOAWAY` (SPEC §14; ROADMAP 13.0.10): 50 milliseconds, a constant.
///
/// A client's library fails a call that it starts on a connection which was told to go away, with a status of its
/// own, while a call that reaches the service is answered with the service's keys (SPEC §12.2 "Errors"). So the
/// stop first lets the clients read that the server is stopping, from the service, and tells the transport once
/// they have stopped calling. Measured over 100 stops under four client loops: with the transport told at the
/// signal 131 of 400 loops ended on the service's status and 36 on a status of the client's transport that is not
/// `UNAVAILABLE`; told at the first moment with no call in flight, 273 and 45; after 5 ms without one, 370 and 24;
/// after 50 ms, 400 and none.
pub const QUIET: Duration = Duration::from_millis(50);

/// How long a connection's peer may send nothing after its accept before the server closes it (SPEC §12.2 "Load
/// limits"): 10 seconds, a constant. Without it, peers that connect and say nothing would hold `--max-connections`.
/// A peer that has sent a byte is not timed again.
pub const SILENT_PEER_BOUND: Duration = Duration::from_secs(10);

/// The flow-control window of one HTTP/2 stream (SPEC §12.2 "Load"): what a call may send before the server read it.
/// 64 KiB, where hyper's default is 1 MiB: [`CONNECTION_WINDOW`] is 32 times this, so the smaller this is, the less a
/// connection holds unread. A longer message is sent in rounds of window updates.
const STREAM_WINDOW: u32 = 64 << 10;

/// The flow-control window of one HTTP/2 connection (SPEC §12.2 "Load"; ROADMAP 13.0.37; ADR-0079 item 8): 2 MiB.
///
/// Not for the bytes: the transport charges a connection for every DATA frame under 256 bytes that no call has read
/// yet, 256 bytes less its length, against half this window, and ends the connection past that (h2 0.4.21,
/// `too_many_data_frames`); no setting of hyper's or tonic's reaches that budget itself. At hyper's window of 1 MiB
/// some 2 300 one-document `Put` messages, each a frame of 25 bytes, ended their connection while a batch was
/// written. With 1 MiB to charge, one stream of frames of 16 bytes or more meets [`STREAM_WINDOW`] first, and its
/// client is held instead: the assertion below is that sum.
const CONNECTION_WINDOW: u32 = 2 << 20;

/// The shortest frame a stream may send, each alone, and be held by flow control and never ended (SPEC §12.2).
const SHORTEST_HELD_FRAME: u32 = 16;

// A stream's window full of the shortest such frames charges no more than half the connection's window, and one
// byte shorter charges more: 16 is the shortest, not a round number under it.
const _: () = assert!(
    (STREAM_WINDOW / SHORTEST_HELD_FRAME) * (256 - SHORTEST_HELD_FRAME) <= CONNECTION_WINDOW / 2
);
const _: () = assert!(
    (STREAM_WINDOW / (SHORTEST_HELD_FRAME - 1)) * (256 - (SHORTEST_HELD_FRAME - 1))
        > CONNECTION_WINDOW / 2
);

/// The longest header list of a request, in bytes (SPEC §12.2 "Load limits"): 16 384, the transport's default, set
/// explicitly so that a new version of the transport does not move it.
const MAX_HEADER_LIST_BYTES: u32 = 16 << 10;

/// The most streams of one connection the server may have to reset for its peer's protocol errors before the
/// connection is ended (SPEC §12.2 "Load limits"; ROADMAP 13.0.36): 1 024, hyper's own default, which tonic replaces
/// with "no limit" unless a server sets one.
const MAX_LOCAL_RESET_STREAMS: usize = 1024;

/// The most the blob cap is (SPEC §12.2; ROADMAP 13.0.7): 16 MiB (16 777 216 bytes) of blob data in one message, one
/// number for both unary blob calls. The cap of a running server is the smaller of this and its response limit less
/// 16 bytes (ROADMAP 13.0.12), so this at the default limits. `PutBlob` refuses data over the cap and `GetBlob` a
/// reference whose `size` is over it, each with `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`. So every blob `PutBlob`
/// took fits a `GetBlob` answer, at any setting.
///
/// It is a cap of the data, not of the message, so that it does not move with a request's `mime` and `user_meta`:
/// the largest request under it, 16 814 697 bytes, still fits the default request limit of 17 MiB (a constant
/// assertion below). A message over the request limit never reaches a handler: it is refused by its size, with the
/// same code. A server whose request limit is set under the cap takes the blobs that fit a message.
pub const MAX_BLOB_BYTES: usize = 16 << 20;

/// The longest `PutBlobRequest` the service does not refuse for a size, in bytes, as protobuf encodes it: data of
/// [`MAX_BLOB_BYTES`], the longest `mime`, the most `user_meta` entries with the longest keys and values (SPEC
/// §9.1), and an expected id. Each field is a one-byte tag, its length as a varint (four bytes for the data, two for
/// a length of 128 to 16 383, one below that) and its bytes; a `user_meta` entry is such a field around its key's
/// and its value's.
const LARGEST_PUT_BLOB_REQUEST: usize = {
    let data = 1 + 4 + MAX_BLOB_BYTES;
    let mime = 1 + 2 + persia::BlobRef::MAX_MIME_LEN;
    let key = 1 + 2 + persia::BlobRef::MAX_META_KEY_LEN;
    let value = 1 + 2 + persia::BlobRef::MAX_META_VALUE_LEN;
    let user_meta = persia::BlobRef::MAX_META_ENTRIES * (1 + 2 + key + value);
    let expected_blob_id = 1 + 1 + persia::BlobId::HEX_LEN;
    data + mime + user_meta + expected_blob_id
};

// At the default limits the blob cap is reachable: no request it allows is refused by the request limit first (SPEC
// §12.2). A `u32` widens to a length here, where a constant cannot call `try_from`.
const _: () = assert!(LARGEST_PUT_BLOB_REQUEST <= DEFAULT_MAX_REQUEST_BYTES as usize);

// The count of `user_meta` entries is refused by the codec before a message is decoded, and by the handler after: one cap
// (SPEC §12.2; ROADMAP 13.0.34).
const _: () = assert!(persia_proto::MAX_USER_META_ENTRIES == persia::BlobRef::MAX_META_ENTRIES);

/// What [`serve`] is told beside the database, the listener and the stop.
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// The stop bound (SPEC §14): how long the stop waits for the calls in flight and for the connections to end,
    /// counted from the completion of `stop`. The binary passes `--shutdown-timeout`. It bounds the waits only: the
    /// close that follows, with its final commit, is never cut. A value, not a clock the tests could pause: the
    /// database's jobs run on its own threads, in real time, so a paused clock would run ahead of every one of them.
    pub stop_bound: Duration,
    /// How many writes the server submits to the database at a time, at least one (SPEC §12.2 "Load"): the size of
    /// the write gate. The binary passes [`write_permits`] of the `async_threads` it opens its database with. A
    /// value of the caller's because a database has no public call for the size of its pool, and a test opens its
    /// own.
    pub write_permits: usize,
    /// The longest request message the server reads, in bytes (SPEC §12.2 "Message sizes"): `--max-request-bytes`,
    /// whose default is [`DEFAULT_MAX_REQUEST_BYTES`]. The binary's flag holds it to 1 024 through 1 073 741 824; a caller
    /// of the library may pass any value, and a test passes less.
    pub max_request_bytes: u32,
    /// The longest `Get`, `Search` or `GetBlob` response the server sends, in bytes (SPEC §12.2 "Message sizes"):
    /// `--max-response-bytes`, whose default is [`DEFAULT_MAX_RESPONSE_BYTES`]. The blob cap follows from it.
    pub max_response_bytes: u32,
    /// The most connections the server holds at a time, at least one (SPEC §12.2 "Load limits"): `--max-connections`,
    /// whose default is [`DEFAULT_MAX_CONNECTIONS`]. At the limit the server accepts nothing until one ends.
    pub max_connections: usize,
    /// How long a connection's peer may send nothing after its accept: the binary passes [`SILENT_PEER_BOUND`]. A
    /// value for the reason `stop_bound` is one.
    pub silent_peer_bound: Duration,
    /// The most calls the server serves at a time over all connections, at least one, and the most streams of one
    /// connection (SPEC §12.2 "Load limits"): `--max-concurrent-requests`, whose default is
    /// [`DEFAULT_MAX_CONCURRENT_REQUESTS`].
    pub max_concurrent_requests: usize,
    /// The longest a call waits for the write gate or for its stream's next message (SPEC §12.2 "Load limits"):
    /// `--request-timeout`, whose default is [`DEFAULT_REQUEST_TIMEOUT_SECONDS`]. A value for the reason
    /// `stop_bound` is one; a job is never timed.
    pub request_timeout: Duration,
    /// How long the connections are still served after the close of a stop that the bound cut (SPEC §14). The
    /// binary passes [`FLUSH_WAIT`]. A value of the caller's so that a test of it waits for events, not for a
    /// second of real time.
    pub flush_wait: Duration,
    /// TLS and authentication (SPEC §12.3). The binary passes what its flags ask for ([`Security::from_config`]);
    /// the default asks for nothing.
    pub security: Security,
}

/// The size of the write gate for a database opened with `async_threads` threads (SPEC §14): one fewer than the
/// threads, and at least one. With fewer writes submitted than the pool has threads, a thread is left for a read
/// while the writes wait for the writer; with one thread the gate is the pool's size, and a read waits.
#[must_use]
pub const fn write_permits(async_threads: usize) -> usize {
    let spared = async_threads.saturating_sub(1);
    if spared == 0 { 1 } else { spared }
}

/// The async threads the server opens its database with (SPEC §14): `min(4, cores)`, the value
/// `OpenOptions::async_threads` has by default, until ROADMAP 11.4.1 makes it a setting. The server sets it itself
/// because it sizes its write gate from it ([`write_permits`]).
fn async_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(4)
}

/// Why [`run`] failed.
#[derive(Debug)]
pub enum Failure {
    /// The flags together ask for a start the server refuses (SPEC §12.3: the listen rule): a usage error, as
    /// one flag that clap refuses is.
    Usage(String),
    /// The database did not open.
    Open(persia::Error),
    /// Any other failure: the address is in use, a signal handler was refused, the serving or the close failed.
    Other(anyhow::Error),
}

impl Failure {
    /// The process's exit status (SPEC §14): 2 for a usage error, 3 when the open failed on corrupt bytes (a file
    /// that is not a Persia database is one), 1 for any other failure. A usage error of one flag is clap's, with
    /// the same status, and never reaches [`run`].
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        match self {
            Self::Usage(_) => 2,
            Self::Open(err) if err.code() == ErrorCode::Corrupt => 3,
            Self::Open(_) | Self::Other(_) => 1,
        }
    }
}

impl fmt::Display for Failure {
    /// One line for people. A `persia::Error`'s message already holds every cause below it, so the chain is
    /// printed down to the first one and no further (as `persia-cli` prints it, ROADMAP 10.5.58).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(why) => f.write_str(why),
            Self::Open(err) => write!(f, "{err}"),
            Self::Other(err) => {
                for (index, cause) in err.chain().enumerate() {
                    if index > 0 {
                        f.write_str(": ")?;
                    }
                    write!(f, "{cause}")?;
                    if cause.is::<persia::Error>() {
                        break;
                    }
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Failure {}

impl From<anyhow::Error> for Failure {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err)
    }
}

/// Runs the server until SIGINT or SIGTERM (Ctrl-C on Windows), on a multi-thread runtime of its own (SPEC §14).
///
/// The order is part of the contract: bind `config.listen`, then open `config.db` (so an address in use creates
/// no database) while the health checks are already answered ([`serve_opening`]), then serve; at the signal,
/// [`serve`]'s stop order under the bound of `config.shutdown_timeout_seconds`, then the runtime is dropped.
/// `Ok` is a clean stop: the database made its final commit and released its lock.
///
/// # Errors
/// [`Failure::Open`] when the database did not open; [`Failure::Other`] for the runtime, the bind, the signal
/// handlers, the serving and the close.
pub fn run(config: &Config) -> Result<(), Failure> {
    // First of all, so that nothing in the process makes a TLS configuration on another provider (SPEC §12.3).
    install_provider();
    // The listen rule (SPEC §12.3), from the flags alone and before any file is read.
    config.check_listen().map_err(Failure::Usage)?;
    // The files of SPEC §12.3 before the bind: a file the server refuses binds nothing and creates no database.
    let security = Security::from_config(config)?;
    say_what_is_asked(config, &security);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the runtime")?;
    let served = runtime.block_on(async {
        // Kept until the close has ended: see `Stop`.
        let mut stop = Stop::register().context("installing the signal handlers")?;
        let listener = TcpListener::bind(config.listen)
            .await
            .with_context(|| format!("listening on {}", config.listen))?;
        // The threads are set, not left to the default, so that the gate below is sized for the pool that runs.
        let threads = async_threads();
        let options = OpenOptions::new()
            .create_if_missing(!config.must_exist)
            .async_threads(threads);
        let bounded = ServeOptions {
            stop_bound: Duration::from_secs(u64::from(config.shutdown_timeout_seconds)),
            write_permits: write_permits(threads),
            max_request_bytes: config.max_request_bytes,
            max_response_bytes: config.max_response_bytes,
            max_connections: config.max_connections,
            silent_peer_bound: SILENT_PEER_BOUND,
            max_concurrent_requests: config.max_concurrent_requests,
            request_timeout: Duration::from_secs(u64::from(config.request_timeout_seconds)),
            flush_wait: FLUSH_WAIT,
            security,
        };
        // The open runs beside the serving: the health checks are answered while it lasts (SPEC §12.2 "Health").
        let open = AsyncDb::open_with(options, &config.db);
        // The first signal stops the server, the second passes the stop bound at once (SPEC §14). One future reads
        // both, beside the serving and in its task: the server spawns none.
        let (first, second) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
        let signals = async {
            stop.received().await;
            first.notify_one();
            stop.received().await;
            second.notify_one();
            // Later signals find their handlers and nobody who reads them: they change nothing.
            std::future::pending::<std::convert::Infallible>().await
        };
        let serving = serve_opening(open, listener, first.notified(), second.notified(), bounded);
        tokio::select! {
            served = serving => served,
            never = signals => match never {},
        }
    });
    // The server uses no `spawn_blocking`, and spawns two kinds of task of its own: a connection's TLS handshake
    // (`incoming`), which ends with the handshake or is dropped at the stop, and the read of a refused call's
    // request (`request_id`), which ends at the stop. The transport's tasks, one for each
    // connection and each call, ended with their connections in the wait; one that did not (a call whose client
    // reset it, a connection the bound left) is dropped here, after the database is closed.
    drop(runtime);
    served
}

/// The lines of the start about TLS and authentication (SPEC §12.3): what the server asks of a peer, and the two
/// warnings, for keys that travel in cleartext beyond loopback and for an address beyond loopback that authenticates
/// nobody. Nothing of a key or a certificate.
fn say_what_is_asked(config: &Config, security: &Security) {
    let beyond = config.listens_beyond_loopback();
    if security.tls.is_some() {
        tracing::info!("TLS: the port serves TLS only (--tls-cert, --tls-key)");
    }
    if security.asks_client_certificate() {
        tracing::info!(
            "authentication: every call needs a client certificate of the CAs in --tls-client-ca"
        );
    }
    if let Some(keys) = &security.api_keys {
        tracing::info!(
            "authentication: every call needs an API key ({} in --api-keys-file)",
            keys.len()
        );
        if beyond && security.tls.is_none() {
            tracing::warn!(
                "--listen {} is not a loopback address and the server has no TLS: the API keys travel in \
                 cleartext",
                config.listen
            );
        }
    }
    if beyond && !security.authenticates() {
        tracing::warn!(
            "--allow-unauthenticated: the server authenticates no call, and whoever reaches {} may call \
             everything",
            config.listen
        );
    }
}

/// Serves `db` on `listener` until `stop` completes, waits for the connections for at most `options.stop_bound`,
/// then closes `db`. Meanwhile it submits at most `options.write_permits` writes to `db` at a time (SPEC §12.2
/// "Load"), reads a request message of at most `options.max_request_bytes`, and sends a `Get`, `Search` or `GetBlob`
/// response of at most `options.max_response_bytes` (SPEC §12.2 "Message sizes").
///
/// When `stop` completes the server closes its listener and refuses writes; it tells the transport once no call
/// has been in flight for [`QUIET`]; it waits for every connection to end; and it closes the database: its final
/// commit, its threads joined, its lock released. The close also runs when the serving failed. Await the returned
/// future to its end: a close that is dropped finishes on a detached thread.
///
/// The waits end at the bound, `options.stop_bound`, counted from `stop`'s completion (SPEC §14). A connection with
/// no call in flight ends once its peer acknowledges the shutdown (HTTP/2's `GOAWAY` and the `PING` after it). At
/// the bound the transport is told if it was not, and a call that is still open is answered `UNAVAILABLE` with
/// `PERSIA_CLOSED` by the server: a search or a get that is running is cancelled by that, and a call that queued a
/// write is awaited instead, since its job runs to its end. Then the close, which is never cut: a write that is
/// running holds it. After such a cut the connections are served for `options.flush_wait` more, in which a call that
/// still arrives is answered; a connection that is still open then ends when the caller drops the runtime.
///
/// The runtime that drives the returned future needs its time driver (`enable_time`), not only its I/O driver:
/// the bound is a tokio timer, whatever the bound is. The timer is made when the serving starts and set when `stop`
/// completes, so a runtime without the driver panics at the future's first poll, before a connection is accepted,
/// and not at the stop, where the panic would skip the close.
///
/// # Errors
/// The transport's failure, or else the close's.
pub async fn serve<F>(
    db: AsyncDb,
    listener: TcpListener,
    stop: F,
    options: ServeOptions,
) -> anyhow::Result<()>
where
    F: Future<Output = ()>,
{
    let node = Arc::new(node_of(&options));
    // No early return from here on: every path below closes the database.
    let addr = listener.local_addr().ok();
    // A new node takes its database: nothing stopped or closed it yet.
    if let Some(refused) = node.ready(db) {
        refused.close().await.context("closing the database")?;
    }
    log_listening(addr);
    serve_node(node, listener, stop, std::future::pending(), options).await
}

/// The line that says the server answers calls, with its address where the system gives one.
fn log_listening(addr: Option<std::net::SocketAddr>) {
    if let Some(addr) = addr {
        tracing::info!("listening on {addr}");
    } else {
        tracing::info!("listening");
    }
}

/// A node that is starting, with the limits of `options`.
fn node_of(options: &ServeOptions) -> Node {
    let limits = Limits::new(options.max_request_bytes, options.max_response_bytes);
    Node::opening(options.write_permits)
        .limited(limits)
        .timed(options.request_timeout)
}

/// [`serve`] for a database that is still opening: it accepts at once, and `open` runs beside the serving (SPEC
/// §12.2 "Health"; ROADMAP 13.0.9). Until `open` ends a call answers that the server is starting (`UNAVAILABLE`
/// with `PERSIA_CLOSED`), `/livez` answers 200 and `/readyz` 503. The "listening on" line is logged once the
/// database serves, so whoever waits for it finds a server that answers calls.
///
/// A stop that comes while `open` runs stays a stop: the serving ends, `open` is awaited to its end, never dropped,
/// and the database it returns is closed without having served a write. When `open` fails the serving ends too,
/// and the failure is the open's.
///
/// `hurry` is a second signal (SPEC §14): once the stop has begun, its completion passes the stop bound at once, so
/// the calls still open are answered and the database is closed, and the stop does not serve on after its close.
/// The close itself is never cut. [`serve`] has no such signal.
///
/// # Errors
/// [`Failure::Open`] when `open` failed; [`Failure::Other`] for the serving and the close, as [`serve`].
pub async fn serve_opening<O, F, H>(
    open: O,
    listener: TcpListener,
    stop: F,
    hurry: H,
    options: ServeOptions,
) -> Result<(), Failure>
where
    O: Future<Output = persia::Result<AsyncDb>>,
    F: Future<Output = ()>,
    H: Future<Output = ()>,
{
    let node = Arc::new(node_of(&options));
    // No early return from here on: `open` may already run, and is awaited to its end below.
    let addr = listener.local_addr().ok();
    tracing::debug!("accepting while the database opens");
    let (fail, failed) = tokio::sync::oneshot::channel::<()>();
    // The serving stops at the caller's stop, or when the open failed: nothing is left to serve then. An open
    // that succeeded drops its sender, which is not a stop: only a sent value matches.
    let stop = async move {
        tokio::select! {
            () = stop => {}
            Ok(()) = failed => {}
        }
    };
    let opener = Arc::clone(&node);
    let opening = async move {
        let db = match open.await {
            Ok(db) => db,
            Err(err) => {
                // The receiver is gone only when the serving has already ended.
                fail.send(()).ok();
                return Err(Failure::Open(err));
            }
        };
        match opener.ready(db) {
            // The node took it. It serves, unless the stop came during the open: then its close closes it.
            None => {
                if opener.is_ready() {
                    log_listening(addr);
                }
                Ok(())
            }
            // The node's close has run, at a stop or after a serving that failed: the database is closed here.
            Some(late) => {
                tracing::info!("stopping: closing the database");
                late.close().await.map_err(|err| {
                    Failure::Other(anyhow::Error::new(err).context("closing the database"))
                })?;
                tracing::info!("stopped");
                Ok(())
            }
        }
    };
    let serving = serve_node(Arc::clone(&node), listener, stop, hurry, options);
    let (served, open_ended) = tokio::join!(serving, opening);
    // The open's failure first: it is why the serving ended. A failure of the serving beside it is logged, not lost.
    if let Err(failure) = open_ended {
        if let Err(err) = served {
            tracing::error!("serving while the open failed: {err:#}");
        }
        return Err(failure);
    }
    served.map_err(Failure::Other)
}

/// The transport over `listener`, serving `node` until `told` completes: tonic, with the server's own listener and
/// the request-id service around the gRPC service. `told` is the transport's shutdown signal, which the stop gives
/// later than it closes the listener (SPEC §14).
fn transport(
    node: &Arc<Node>,
    listener: TcpListener,
    options: &ServeOptions,
    told: tokio::sync::oneshot::Receiver<()>,
) -> impl Future<Output = Result<(), tonic::transport::Error>> + use<> {
    // The server's own listener, not tonic's: it holds the limit on connections, waits after an accept the system
    // refused, times a peer that never speaks (SPEC §12.2 "Load limits"; ROADMAP 13.0.24), and closes at the stop,
    // which the transport hears of later.
    let stopped = Arc::clone(node);
    let incoming = Incoming::new(
        listener,
        options.max_connections,
        options.silent_peer_bound,
        async move { stopped.stopping().await },
    )
    .secured(&options.security);
    // One receive limit for the whole service: tonic's generated server has no limit per method. tonic refuses a
    // longer message from its five-byte prefix, and the request-id service turns that refusal into the service's
    // own (SPEC §12.2 "Message sizes"). tonic's send limit (`max_encoding_message_size`) is never set: its refusal
    // has the receive limit's code, which would make that rewrite ambiguous, and it fires only after the whole
    // message was encoded (ADR-0079 item 11). The handlers of `Get`, `Search` and `GetBlob` bound what is sent.
    let limits = node.limits();
    let service = PersiaServiceServer::from_arc(Arc::clone(node))
        .max_decoding_message_size(limits.max_request_bytes());
    Server::builder()
        .initial_connection_window_size(CONNECTION_WINDOW)
        .initial_stream_window_size(STREAM_WINDOW)
        // The streams of one connection: the same number as the calls of the whole server, so one connection can
        // take every place and no more (SPEC §12.2 "Load limits"). A count over a `u32` is the protocol's largest.
        .max_concurrent_streams(u32::try_from(options.max_concurrent_requests).unwrap_or(u32::MAX))
        .http2_max_header_list_size(MAX_HEADER_LIST_BYTES)
        .http2_max_local_error_reset_streams(Some(MAX_LOCAL_RESET_STREAMS))
        // Plain HTTP/1 beside HTTP/2, for the health checks alone: a probe is an HTTP/1 `GET` (SPEC §12.2
        // "Health"). Every other request over HTTP/1 is refused by the request-id service: tonic would serve it.
        .accept_http1(true)
        .serve_with_incoming_shutdown(
            WithRequestId::new(service, limits)
                .at_most(options.max_concurrent_requests)
                .probed(Arc::clone(node))
                .authenticated(security::Auth::of(&options.security)),
            incoming,
            // A sender that was dropped tells nothing: the serving had ended by itself.
            async move {
                told.await.ok();
            },
        )
}

/// [`serve`], on a node that holds the database or waits for it: the serving, then the stop order of SPEC §14.
/// Every path closes the node: none returns with the database open.
///
/// The stop, once `stop` completes:
/// 1. The node is stopped: a write is refused from here on, and the listener is closed.
/// 2. The transport is told once no call is in flight, and no later than the bound: only then are its connections
///    sent their `GOAWAY`. Told at the signal instead, a client's library fails the next call it starts on a
///    connection that a call in flight still holds open, with a status of its own; while the transport is not told,
///    that call reaches the service and is answered with the service's keys (SPEC §12.2 "Errors"; ROADMAP 13.0.10).
/// 3. The wait for every connection to end, up to the bound, which counts from the stop.
/// 4. At the bound the calls still open are answered by the request-id service (`Node::pass_bound`).
/// 5. The close, outside every race: the bound covers the waits only. A close that is cut finishes on a detached
///    thread, which the process's exit would kill in its final commit.
/// 6. After a bound that cut the wait, the connections are served for `options.flush_wait` more, or until the last has
///    ended: a call that arrives then is refused, and an answer that was not written yet is.
async fn serve_node<F, H>(
    node: Arc<Node>,
    listener: TcpListener,
    stop: F,
    hurry: H,
    options: ServeOptions,
) -> anyhow::Result<()>
where
    F: Future<Output = ()>,
    H: Future<Output = ()>,
{
    let bound = options.stop_bound;
    // The stop's two timers, made before anything is served although each counts only from its own moment: tokio
    // panics where a timer is made on a runtime without its time driver, and at the stop that panic would unwind
    // past the close, with the final commit due. Their deadline here is tokio's farthest, and nothing polls them
    // before the stop.
    let timer = tokio::time::sleep(Duration::MAX);
    let flush = tokio::time::sleep(Duration::MAX);
    tokio::pin!(timer, flush);
    let (tell, told) = tokio::sync::oneshot::channel::<()>();
    let serving = transport(&node, listener, &options, told);
    tokio::pin!(serving, stop, hurry);

    // The serving's own end, once it has one: a failure, since the listener never ends. Never polled again then.
    let mut served = tokio::select! {
        served = &mut serving => Some(served),
        () = &mut stop => None,
    };
    let mut cut = false;
    // A second signal (SPEC §14): the bound passes at once, and the stop does not serve on after its close.
    let mut hurried = false;
    if served.is_none() {
        // The phase turns first, so no write is queued once the transport has been told, and the bound is counted
        // from the stop, not from when the serving starts. A bound too long for the clock keeps the farthest
        // deadline.
        node.stop();
        if let Some(deadline) = tokio::time::Instant::now().checked_add(bound) {
            timer.as_mut().reset(deadline);
        }
        tokio::select! {
            biased;
            ended = &mut serving => served = Some(ended),
            () = node.quiet_for(QUIET) => {}
            () = &mut timer => cut = true,
            () = &mut hurry => hurried = true,
        }
        // The receiver is gone only when the serving has already ended.
        tell.send(()).ok();
        if served.is_none() && !cut && !hurried {
            tokio::select! {
                ended = &mut serving => served = Some(ended),
                () = &mut timer => cut = true,
                () = &mut hurry => hurried = true,
            }
        }
    }
    if hurried {
        if node.has_database() {
            tracing::warn!(
                "stopping: a second signal; answering the calls still open and closing the database"
            );
        }
        node.pass_bound();
    } else if cut {
        // No count: the transport keeps none of its connections. Not for a node with no database, whose open
        // failed: it has none to close, and its failure is reported by the open.
        if node.has_database() {
            tracing::warn!(
                "stopping: connections are still open after {bound:?}; answering their calls and closing the database"
            );
        }
        node.pass_bound();
    }
    // A node that never got its database (its open failed, or has not ended) has none to close, and says nothing:
    // the lines of a stop are for a database that was served.
    let open = node.has_database();
    if open {
        tracing::info!("stopping: closing the database");
    }
    // The close is not raced: a second signal that comes during it is only noted, for what follows. The serving is
    // polled beside it, since the transport hears what it was told only there: a stop that was cut sends its
    // connections their `GOAWAY` now, at the bound, and not once the close has returned.
    let closed = {
        let close = node.close();
        tokio::pin!(close);
        loop {
            tokio::select! {
                biased;
                closed = &mut close => break closed,
                ended = &mut serving, if served.is_none() => served = Some(ended),
                () = &mut hurry, if !hurried => hurried = true,
            }
        }
    };
    if cut && !hurried && served.is_none() {
        // Counted from here: the close has no bound. A call that arrives meanwhile is answered (SPEC §14).
        if let Some(deadline) = tokio::time::Instant::now().checked_add(options.flush_wait) {
            flush.as_mut().reset(deadline);
        }
        tokio::select! {
            ended = &mut serving => served = Some(ended),
            () = &mut flush => {}
            () = &mut hurry => {}
        }
    }
    match (served, closed) {
        (Some(Err(err)), closed) => {
            if let Err(close) = closed {
                tracing::error!("closing the database after the serving failed: {close}");
            }
            Err(anyhow::Error::new(err).context("serving"))
        }
        // Also when the bound cut the wait: the database is closed, so the stop is a clean one (SPEC §14).
        (_, Ok(())) => {
            if open {
                tracing::info!("stopped");
            }
            Ok(())
        }
        (_, Err(err)) => Err(anyhow::Error::new(err).context("closing the database")),
    }
}

/// The signals that stop the server: SIGINT and SIGTERM, or Ctrl-C where there are no Unix signals. The handlers
/// are installed by [`Stop::register`], so a signal that arrives while the database opens is kept, and stops the
/// server as soon as it serves.
///
/// A second signal passes the stop bound at once (SPEC §14; ROADMAP 13.0.10), and the signals after it do nothing,
/// as long as the `Stop` lives, so [`run`] keeps it until the close has ended. On Unix a handler stays installed for
/// the process's life either way. On Windows a Ctrl-C that finds no listener falls to the default handler, which
/// ends the process: in the middle of the final commit, if the `Stop` were dropped at the first one.
struct Stop {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(windows)]
    ctrl_c: tokio::signal::windows::CtrlC,
}

impl Stop {
    /// Installs the handlers. Must run inside the runtime.
    #[cfg(unix)]
    fn register() -> io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
        })
    }

    /// Installs the handler. Must run inside the runtime.
    #[cfg(windows)]
    fn register() -> io::Result<Self> {
        Ok(Self {
            ctrl_c: tokio::signal::windows::ctrl_c()?,
        })
    }

    /// Completes at the next signal: the first, and when awaited again the second.
    #[cfg(unix)]
    async fn received(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => tracing::info!("SIGINT"),
            _ = self.terminate.recv() => tracing::info!("SIGTERM"),
        }
    }

    /// Completes at the next Ctrl-C: the first, and when awaited again the second.
    #[cfg(windows)]
    async fn received(&mut self) {
        self.ctrl_c.recv().await;
        tracing::info!("Ctrl-C");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use persia::{AsyncCollection, Db, Document};
    use persia_proto::v1 as proto;
    use persia_proto::v1::persia_service_server::PersiaService as _;
    use tokio::net::TcpStream;
    use tokio::sync::oneshot;

    use super::*;
    use crate::test_hold::{Hold, LIMIT};
    use crate::test_log;

    /// Runs `future` to its end, which must come within [`LIMIT`]: a stop that never ends fails its test instead of
    /// holding the test binary.
    #[track_caller]
    fn block_on<F: Future>(future: F) -> F::Output {
        let ended = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async { tokio::time::timeout(LIMIT, future).await });
        // Not a closure: it would report this line instead of the caller's.
        let Ok(output) = ended else {
            panic!("no end within {LIMIT:?}");
        };
        output
    }

    /// No second signal: the stop of these tests is hurried by nothing.
    fn never() -> std::future::Pending<()> {
        std::future::pending()
    }

    /// The write gate of these tests: as many permits as writes any of them has in flight at once.
    const GATE: usize = 3;

    /// A bound that never passes: a stop that needed it fails its test.
    const UNBOUNDED: ServeOptions = ServeOptions {
        stop_bound: Duration::MAX,
        write_permits: GATE,
        max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
        max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        max_connections: DEFAULT_MAX_CONNECTIONS,
        silent_peer_bound: Duration::MAX,
        max_concurrent_requests: DEFAULT_MAX_CONCURRENT_REQUESTS,
        request_timeout: Duration::MAX,
        flush_wait: Duration::ZERO,
        security: Security::NONE,
    };

    /// A bound that passes about a millisecond after the stop. It orders nothing: it is for a stop beside a peer
    /// that can never end, which only the bound ends.
    const AT_ONCE: ServeOptions = ServeOptions {
        stop_bound: Duration::ZERO,
        write_permits: GATE,
        max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
        max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        max_connections: DEFAULT_MAX_CONNECTIONS,
        silent_peer_bound: Duration::MAX,
        max_concurrent_requests: DEFAULT_MAX_CONCURRENT_REQUESTS,
        request_timeout: Duration::MAX,
        flush_wait: Duration::ZERO,
        security: Security::NONE,
    };

    /// Far enough away that the database never commits by its own clock in a test: only a call or the close does.
    const NEVER: Duration = Duration::from_hours(24);

    /// A database with the collection `notes`, a handle on it taken before a node gets the database, and a pool
    /// of `threads`. No background commit: the seq moves only when the test or the close says so.
    async fn database(path: &std::path::Path, threads: usize) -> (AsyncDb, AsyncCollection) {
        let options = OpenOptions::new()
            .async_threads(threads)
            .idle_flush(NEVER)
            .commit_interval(NEVER);
        let db = AsyncDb::open_with(options, path).await.unwrap();
        let notes = db
            .create_collection_json(r#"{"name": "notes", "fields": {}}"#)
            .await
            .unwrap();
        (db, notes)
    }

    /// A connection that opens HTTP/2 and then says nothing, ever: it sends the client's preface and an empty
    /// SETTINGS frame, and never answers the shutdown the stop sends it, so only the bound ends the wait for it.
    /// It is returned once the server has accepted it and answered with its own SETTINGS frame (a 9-byte header
    /// first). A connection still in the listen backlog would be reset by the stop and hold nothing.
    ///
    /// A peer that sends nothing at all no longer holds a stop: the transport reads before it writes, to tell
    /// HTTP/1 from HTTP/2 (SPEC §12.2 "Health"), and drops a connection that has not spoken when it is told to
    /// stop (`a_peer_that_never_spoke_does_not_hold_the_stop`).
    async fn silent_connection(addr: std::net::SocketAddr) -> TcpStream {
        use tokio::io::AsyncWriteExt as _;
        let mut silent = TcpStream::connect(addr).await.unwrap();
        silent
            .write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0")
            .await
            .unwrap();
        let mut header = [0_u8; 9];
        let mut read = 0;
        while read < header.len() {
            silent.readable().await.unwrap();
            match silent.try_read(&mut header[read..]) {
                Ok(0) => panic!("the server closed the connection"),
                Ok(n) => read += n,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) => panic!("{err}"),
            }
        }
        silent
    }

    /// A connection that opens HTTP/2 and starts a `Commit` whose message never comes: the preface, an empty
    /// SETTINGS frame and the call's HEADERS frame, which does not end its stream. It never acknowledges the
    /// shutdown either, so only a bound ends the wait for it.
    async fn connection_with_an_open_call(addr: std::net::SocketAddr) -> TcpStream {
        use tokio::io::AsyncWriteExt as _;
        let mut bytes = PREFACE_AND_SETTINGS.to_vec();
        bytes.extend_from_slice(&headers_of("Commit"));
        let mut peer = TcpStream::connect(addr).await.unwrap();
        peer.write_all(&bytes).await.unwrap();
        peer
    }

    /// What opens HTTP/2: the client's preface and an empty SETTINGS frame.
    const PREFACE_AND_SETTINGS: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";

    /// The HEADERS frame that starts a call of `method` on stream 1 and does not end it. The header block is HPACK by hand
    /// (RFC 7541), with no Huffman coding and nothing for the dynamic table: `:method POST` and `:scheme http` from
    /// the static table, then `:path`, `:authority`, `content-type` and `te` as literals.
    fn headers_of(method: &str) -> Vec<u8> {
        let mut block = vec![0x83, 0x86];
        let text = |block: &mut Vec<u8>, text: &[u8]| {
            block.push(u8::try_from(text.len()).unwrap());
            block.extend_from_slice(text);
        };
        block.push(0x04);
        text(
            &mut block,
            format!("/persia.v1.PersiaService/{method}").as_bytes(),
        );
        block.push(0x01);
        text(&mut block, b"localhost");
        block.extend_from_slice(&[0x0f, 0x10]);
        text(&mut block, b"application/grpc");
        block.push(0x00);
        text(&mut block, b"te");
        text(&mut block, b"trailers");
        // A HEADERS frame (type 1) with END_HEADERS (0x4) and no END_STREAM, on stream 1.
        let length = u8::try_from(block.len()).unwrap();
        let mut frame = vec![0, 0, length, 1, 0x4, 0, 0, 0, 1];
        frame.extend_from_slice(&block);
        frame
    }

    /// The type, the flags and the stream of the next frame the server sends `peer`, whose payload is read and
    /// dropped.
    async fn read_frame(peer: &mut TcpStream) -> (u8, u8, u32) {
        use tokio::io::AsyncReadExt as _;
        let mut head = [0_u8; 9];
        peer.read_exact(&mut head).await.unwrap();
        let [high, middle, low, kind, flags, stream @ ..] = head;
        let length = usize::from(high) << 16 | usize::from(middle) << 8 | usize::from(low);
        let mut payload = vec![0; length];
        peer.read_exact(&mut payload).await.unwrap();
        (kind, flags, u32::from_be_bytes(stream) & 0x7fff_ffff)
    }

    /// Reads the frames the server sends `peer` up to the one that answers the call on stream 1: a HEADERS frame
    /// that ends the stream, which is a status with no body.
    async fn read_the_answer(peer: &mut TcpStream) {
        loop {
            let (kind, flags, stream) = read_frame(peer).await;
            if kind == 1 && stream == 1 {
                assert_eq!(flags & 0x1, 0x1, "the answer does not end the stream");
                return;
            }
        }
    }

    /// The status of a health check over HTTP/1, as an orchestrator's probe makes it: one request on a connection
    /// of its own, which the server closes after the answer. The answer has no body.
    async fn probe(addr: std::net::SocketAddr, method: &str, path: &str) -> u16 {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request =
            format!("{method} {path} HTTP/1.1\r\nhost: persia\r\nconnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        let answer = String::from_utf8(answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, "", "{answer}");
        let status = head.strip_prefix("HTTP/1.1 ").unwrap();
        status.split(' ').next().unwrap().parse().unwrap()
    }

    /// What a read-only open of the file finds: the newest commit on disk. It commits nothing itself.
    fn on_disk(path: &std::path::Path) -> Db {
        OpenOptions::new().read_only(true).open(path).unwrap()
    }

    fn stats() -> tonic::Request<proto::StatsRequest> {
        tonic::Request::new(proto::StatsRequest {})
    }

    /// The close is `Node::close`, awaited before `serve` returns, not what dropping the database would do: seen
    /// from a second reference to the node, which a drop would leave serving.
    #[test]
    fn the_node_is_closed_when_the_serving_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let node = Arc::new(Node::opening(GATE));
            node.ready(AsyncDb::open(&path).await.unwrap());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            // A stop that has already completed: nothing connects.
            serve_node(Arc::clone(&node), listener, async {}, never(), UNBOUNDED)
                .await
                .unwrap();

            let refused = node.stats(stats()).await.unwrap_err();
            assert_eq!(refused.code(), tonic::Code::Unavailable, "{refused}");
            assert!(refused.message().contains("stopping"), "{refused}");
        });
        // The lock is released although the node is still referenced.
        Db::open(&path).unwrap().close().unwrap();
    }

    /// SPEC §14 (ROADMAP 13.0.20): the stop itself turns the node's phase, before the close does. Between the
    /// two, a time a connection that never ends holds open here, a write that reaches the service is refused and a
    /// read is served. The tests of `service.rs` call `Node::stop` themselves, and every other test here looks at
    /// the node after the close, which refuses writes too: this one fails if the serving does not turn the phase.
    #[test]
    fn a_stop_refuses_writes_while_the_database_is_still_open() {
        let commit = || tonic::Request::new(proto::CommitRequest {});
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let (db, _notes) = database(&path, 2).await;
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_node(
                Arc::clone(&node),
                listener,
                async move {
                    stopped.await.ok();
                },
                never(),
                UNBOUNDED,
            ));
            // It holds the wait and no bound ends it: the database stays open until the test drops the peer.
            let silent = silent_connection(addr).await;
            // A write is served until the stop.
            node.commit(commit()).await.unwrap();

            stop.send(()).unwrap();
            // An event, not a time: the transport closes its listener as soon as it is told to stop, and the
            // phase turns before it is told. A connection made before that ends when it is dropped here.
            while TcpStream::connect(addr).await.is_ok() {
                tokio::task::yield_now().await;
            }

            let refused = node.commit(commit()).await.unwrap_err();
            assert_eq!(refused.code(), tonic::Code::Unavailable, "{refused}");
            assert!(
                refused.message().contains("the server is stopping"),
                "{refused}"
            );
            node.stats(stats()).await.unwrap();
            assert!(
                !serving.is_finished(),
                "the serving ended beside a connection that has not"
            );

            // The peer goes away, so the wait ends by itself, under a bound that never passes.
            drop(silent);
            serving.await.unwrap().unwrap();
        });
        Db::open(&path).unwrap().close().unwrap();
    }

    /// SPEC §14 (ROADMAP 13.0.20): a peer that never answers holds the stop to the bound and no longer. At the
    /// bound the database is closed, with its final commit, and its lock is released when `serve` returns.
    #[test]
    fn a_stop_closes_the_database_at_the_bound_with_a_silent_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let (db, notes) = database(&path, 2).await;
            // Put and not committed: only the close's final commit can move the seq past `before`.
            notes.put(Document::new("unflushed")).await.unwrap();
            let before = db.committed_seq().unwrap();
            assert_eq!(on_disk(&path).committed_seq().unwrap(), before);
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_node(
                Arc::clone(&node),
                listener,
                async move {
                    stopped.await.ok();
                },
                never(),
                AT_ONCE,
            ));
            let silent = silent_connection(addr).await;

            stop.send(()).unwrap();
            serving.await.unwrap().unwrap();

            // A read-only open replays the log, so the document alone would prove no commit: the seq does.
            let found = on_disk(&path);
            let after = found.committed_seq().unwrap();
            assert!(after > before, "the final commit: {before} -> {after}");
            let held = found.collection("notes").unwrap().get("unflushed").unwrap();
            assert!(held.is_some());
            drop(found);
            // The lock is released: the open does not wait and is not refused.
            Db::open(&path).unwrap().close().unwrap();
            let refused = node.stats(stats()).await.unwrap_err();
            assert_eq!(refused.code(), tonic::Code::Unavailable, "{refused}");
            assert!(refused.message().contains("stopping"), "{refused}");
            // The peer was there for the whole stop.
            drop(silent);
        });
    }

    /// The bound covers the wait for the connections, never the close (SPEC §14): a job that is running when the
    /// bound passes runs to its end, the close waits for it, and `serve` does not return before the close has. A
    /// second signal during the close changes none of that.
    #[test]
    fn the_bound_does_not_cut_the_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            // One thread runs the database's jobs, and the held job has it.
            let (db, notes) = database(&path, 1).await;
            let before = db.committed_seq().unwrap();
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let (hurry, hurried) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_node(
                Arc::clone(&node),
                listener,
                async move {
                    stopped.await.ok();
                },
                async move {
                    hurried.await.ok();
                },
                AT_ONCE,
            ));
            // A peer that opens HTTP/2 and never acknowledges a shutdown, read from its first frame on: the
            // transport's SETTINGS (frame type 4), which it sends once it has read the peer's preface.
            let mut silent = TcpStream::connect(addr).await.unwrap();
            tokio::io::AsyncWriteExt::write_all(&mut silent, PREFACE_AND_SETTINGS)
                .await
                .unwrap();
            assert_eq!(read_frame(&mut silent).await.0, 4);
            let hold = Hold::start(&notes);

            stop.send(()).unwrap();
            // An event, not a time: once a read is refused, the bound has passed and the close has begun.
            while node.stats(stats()).await.is_ok() {
                tokio::task::yield_now().await;
            }
            // The transport was told at the bound, and its connection reads so while the close still waits: the
            // shutdown's GOAWAY (frame type 7), not one sent once the close has returned.
            while read_frame(&mut silent).await.0 != 7 {}
            // Nor does a second signal that comes while the close waits (SPEC §14).
            hurry.send(()).unwrap();
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            assert!(
                !serving.is_finished(),
                "the serving ended while a job of the database was still running"
            );

            let put = hold.release();
            serving.await.unwrap().unwrap();
            // The job ran to its end, and its document is in the final commit.
            put.await.unwrap();
            let found = on_disk(&path);
            let after = found.committed_seq().unwrap();
            assert!(after > before, "the final commit: {before} -> {after}");
            let kept = found.collection("notes").unwrap().get("held").unwrap();
            assert!(kept.is_some());
            drop(found);
            Db::open(&path).unwrap().close().unwrap();
            drop(silent);
        });
    }

    /// SPEC §14: after the bound a call that arrives is refused, also a read, and also while the database is still
    /// open because its close waits for a write in flight. The node itself would answer the read then.
    #[test]
    fn a_read_that_arrives_after_the_bound_is_refused_while_the_close_waits_for_a_write() {
        use tokio::io::AsyncWriteExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            // One thread runs the database's jobs, and the held job has it: the commit waits behind it.
            let (db, notes) = database(&path, 1).await;
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_node(
                Arc::clone(&node),
                listener,
                async move {
                    stopped.await.ok();
                },
                never(),
                AT_ONCE,
            ));
            // It never acknowledges the shutdown, so the server still takes calls on it after its `GOAWAY`.
            let mut peer = TcpStream::connect(addr).await.unwrap();
            peer.write_all(PREFACE_AND_SETTINGS).await.unwrap();
            assert_eq!(read_frame(&mut peer).await.0, 4, "SETTINGS");
            let hold = Hold::start(&notes);
            let writing = Arc::clone(&node);
            let write = tokio::spawn(async move {
                let commit = tonic::Request::new(proto::CommitRequest {});
                writing.commit(commit).await
            });
            // An event, not a time: the write holds its permit from before its job is queued.
            while node.free_write_permits() == GATE {
                tokio::task::yield_now().await;
            }

            stop.send(()).unwrap();
            // An event, not a time: the close has begun, which is after the bound, once it holds every permit of
            // the gate but the write's.
            while node.free_write_permits() > 0 {
                tokio::task::yield_now().await;
            }
            node.stats(stats()).await.unwrap();

            // A `Stats` with its message, which is empty: five bytes in a DATA frame that ends the stream.
            let mut call = headers_of("Stats");
            call.extend_from_slice(&[0, 0, 5, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0]);
            peer.write_all(&call).await.unwrap();
            // A status with no message: a read that is served has one.
            read_the_answer(&mut peer).await;
            assert!(!write.is_finished() && !serving.is_finished());

            let put = hold.release();
            write.await.unwrap().unwrap();
            put.await.unwrap();
            serving.await.unwrap().unwrap();
            drop(peer);
        });
    }

    /// The client of a write that is queued when the bound passes reads its handler's answer before the server's
    /// runtime ends (SPEC §14; ROADMAP 13.0.50): the close waits for the write, so its job runs, and the answer
    /// says so. Here a `Put` stream: its one message is put and counted, and the stream, which reads no further
    /// message once the stop began, is answered with the stop's refusal and that count, which only the handler's
    /// answer has. The server has a runtime of its own, of one thread, which is dropped as soon as the serving
    /// returns, as the binary's is: the answer is written before that.
    ///
    /// The job ends long after the bound, so this also shows that the bound awaits a call that queued a write:
    /// the bound's own answer has no count.
    #[test]
    fn a_write_queued_at_the_bound_runs_and_reads_its_handlers_answer_before_the_runtime_ends() {
        use persia_proto::v1::persia_service_client::PersiaServiceClient;
        use tonic::transport::Endpoint;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        block_on(async {
            // One thread runs the database's jobs, and the held job has it: the client's write waits behind it.
            let (db, notes) = database(&path, 1).await;
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = Arc::clone(&node);
            let server = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let served = runtime.block_on(async move {
                    let listener = TcpListener::from_std(listener).unwrap();
                    let options = ServeOptions {
                        stop_bound: Duration::from_millis(20),
                        ..UNBOUNDED
                    };
                    let stop = async move {
                        stopped.await.ok();
                    };
                    serve_node(serving, listener, stop, never(), options).await
                });
                // What `run` does: the connections' tasks end here, whatever they still had to write.
                drop(runtime);
                served
            });
            let hold = Hold::start(&notes);
            let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
            let mut client = PersiaServiceClient::new(endpoint.connect().await.unwrap());
            let message = proto::PutRequest {
                collection: "notes".to_owned(),
                documents_json: vec![r#"{"id": "queued"}"#.to_owned()],
            };
            let put_stream = tokio::spawn(async move {
                client
                    .put(tonic::codegen::tokio_stream::once(message))
                    .await
            });
            // An event, not a time: the write holds its permit from before its job is queued.
            while node.free_write_permits() == GATE {
                tokio::task::yield_now().await;
            }
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }

            stop.send(()).unwrap();
            // An event, not a time: the close has begun, which is after the bound, once it holds every permit of
            // the gate but the write's. It waits for that one, and a read is still served meanwhile.
            while node.free_write_permits() > 0 {
                tokio::task::yield_now().await;
            }
            node.stats(stats()).await.unwrap();
            assert!(
                !put_stream.is_finished(),
                "the write was answered before it ran"
            );
            let put = hold.release();
            // The stream's own answer, from its handler: its message was put, and the stream ends at the stop.
            let status = put_stream.await.unwrap().unwrap_err();
            let text = |key: &str| status.metadata().get(key).and_then(|v| v.to_str().ok());
            assert_eq!(
                text(status::ERROR_CODE_KEY),
                Some("PERSIA_CLOSED"),
                "{status:?}"
            );
            assert_eq!(text(status::PUT_COUNT_KEY), Some("1"), "{status:?}");
            put.await.unwrap();
            // The thread ends with its serving: waited for here, where `block_on`'s limit sees a stop that never
            // returns. The answer above came first.
            while !server.is_finished() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            server.join().unwrap().unwrap();
            // The document the stream counted is in the file.
            let found = on_disk(&path);
            let queued = found.collection("notes").unwrap().get("queued").unwrap();
            assert!(queued.is_some());
        });
    }

    /// A second signal passes the stop bound at once and does not cut the close (SPEC §14). The bound here never
    /// passes and a peer never ends its call, so the stop waits: the second signal ends that wait, the call left
    /// open is answered, a job that is running still runs to its end, and the serving returns after the close,
    /// without the second it serves on after a bound.
    #[test]
    fn a_second_signal_passes_the_bound_at_once_and_does_not_cut_the_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            // One thread runs the database's jobs, and the held job has it.
            let (db, notes) = database(&path, 1).await;
            let before = db.committed_seq().unwrap();
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let (hurry, hurried) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_node(
                Arc::clone(&node),
                listener,
                async move {
                    stopped.await.ok();
                },
                async move {
                    hurried.await.ok();
                },
                // A stop that served on after its close would never end here: the peer stays.
                ServeOptions {
                    flush_wait: Duration::MAX,
                    ..UNBOUNDED
                },
            ));
            // A call that is open, with no job: the bound answers it, and nothing else would.
            let mut peer = connection_with_an_open_call(addr).await;
            while node.calls_in_flight() == 0 {
                tokio::task::yield_now().await;
            }
            let hold = Hold::start(&notes);

            stop.send(()).unwrap();
            while node.is_ready() {
                tokio::task::yield_now().await;
            }
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            // The stop waits for the peer, with no bound: reads are still served.
            assert!(
                node.stats(stats()).await.is_ok(),
                "the wait ended by itself"
            );
            assert!(!serving.is_finished());

            hurry.send(()).unwrap();
            // The call left open is answered now, while the job still runs: by the bound that the signal passed.
            read_the_answer(&mut peer).await;
            // An event, not a time: once a read is refused, the bound has passed and the close has begun.
            while node.stats(stats()).await.is_ok() {
                tokio::task::yield_now().await;
            }
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            assert!(
                !serving.is_finished(),
                "the second signal cut the close while a job was still running"
            );

            let put = hold.release();
            // The peer is still connected, and a stop that the bound cut would serve it on: this one returns.
            serving.await.unwrap().unwrap();
            put.await.unwrap();
            let found = on_disk(&path);
            assert!(found.committed_seq().unwrap() > before, "the final commit");
            let kept = found.collection("notes").unwrap().get("held").unwrap();
            assert!(kept.is_some());
            drop(found);
            drop(peer);
        });
    }

    /// After a stop that reached its bound the connections are still served, for `flush_wait` (SPEC §14): a call
    /// that a peer starts after the close is answered by the service, and the serving returns once the last
    /// connection has ended, before that time is up. The server has a runtime of its own, of one thread, which is
    /// dropped as soon as the serving returns, as the binary's is: a server that returned at the end of its close
    /// would leave the peer a closed connection. No real time: the close is seen by its lock, which a second open
    /// of the file takes only once the database is closed.
    #[test]
    fn a_call_started_after_the_close_is_answered_while_the_connections_are_still_served() {
        use tokio::io::AsyncWriteExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        block_on(async {
            let (db, _notes) = database(&path, 1).await;
            let node = Arc::new(Node::opening(GATE));
            node.ready(db);
            let (stop, stopped) = oneshot::channel::<()>();
            let (report, reported) = oneshot::channel();
            let thread = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let served = runtime.block_on(async move {
                    let listener = TcpListener::from_std(listener).unwrap();
                    // The bound is for the peer below, which never acknowledges the shutdown. The time after
                    // the close is the test's limit: only the peer's end ends it earlier.
                    let options = ServeOptions {
                        stop_bound: Duration::from_millis(20),
                        flush_wait: LIMIT,
                        ..UNBOUNDED
                    };
                    let stop = async move {
                        stopped.await.ok();
                    };
                    serve_node(node, listener, stop, never(), options).await
                });
                // What `run` does: the connections' tasks end here.
                drop(runtime);
                report.send(served).ok();
            });
            // Accepted before the stop: the server's SETTINGS frame is its first answer.
            let mut peer = TcpStream::connect(addr).await.unwrap();
            peer.write_all(PREFACE_AND_SETTINGS).await.unwrap();
            assert_eq!(read_frame(&mut peer).await.0, 4, "SETTINGS");

            stop.send(()).unwrap();
            // The close has ended once its lock is free.
            loop {
                if let Ok(reopened) = Db::open(&path) {
                    reopened.close().unwrap();
                    break;
                }
                tokio::task::yield_now().await;
            }
            peer.write_all(&headers_of("Commit")).await.unwrap();
            read_the_answer(&mut peer).await;
            // The last connection ends, and the serving with it.
            drop(peer);
            reported.await.unwrap().unwrap();
            thread.join().unwrap();
        });
    }

    /// One warning, and only when the bound cut the wait (SPEC §14). The line prints its bound, and each case
    /// passes a bound no other test passes, so each finds its own lines in the log the test process shares.
    #[test]
    fn the_warning_is_logged_only_when_the_bound_cut_the_wait() {
        test_log::capture();
        let dir = tempfile::tempdir().unwrap();
        // What the serving logged for a stop under `bound`, with or without a peer that never acknowledges.
        let stopped = |name: &str, bound: Duration, with_peer: bool| {
            let path = dir.path().join(name);
            block_on(async {
                let node = Arc::new(Node::opening(GATE));
                node.ready(AsyncDb::open(&path).await.unwrap());
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let (stop, stopped) = oneshot::channel::<()>();
                let accepting = Arc::clone(&node);
                let serving = tokio::spawn(async move {
                    let stop = async move {
                        stopped.await.ok();
                    };
                    let options = ServeOptions {
                        stop_bound: bound,
                        ..UNBOUNDED
                    };
                    serve_node(accepting, listener, stop, never(), options).await
                });
                let peer = if with_peer {
                    Some(silent_connection(addr).await)
                } else {
                    None
                };
                stop.send(()).unwrap();
                serving.await.unwrap().unwrap();
                assert!(!node.has_database(), "the serving closes the database");
                drop(peer);
            });
            test_log::lines(&format!("still open after {bound:?}"))
        };

        let warnings = stopped("cut.persia", Duration::from_nanos(1_000_033), true);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let warning = warnings.first().unwrap();
        assert!(warning.contains("WARN"), "{warning}");
        assert!(
            warning.contains(
                "stopping: connections are still open after 1.000033ms; answering their calls and closing the database"
            ),
            "{warning}"
        );

        // No connection was left, so the wait ended by itself, long before this bound.
        let warnings = stopped("ended.persia", Duration::from_secs(86_433), false);
        assert_eq!(warnings, Vec::<String>::new());
    }

    /// The bound's timer is made when the serving starts, not at the stop. A runtime without its time driver
    /// therefore fails the serving at its first poll, before the address is logged or a connection accepted. A
    /// timer first made at the stop panicked there instead, past the close, with the final commit due: the serving
    /// here is given a stop that never comes, so such a timer leaves the first poll pending and the test fails.
    #[test]
    fn a_runtime_without_timers_fails_the_serving_before_it_accepts() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::task::{Context, Waker};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        // The I/O driver, for the listener, and no timers.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .unwrap();
        let first_poll = runtime.block_on(async {
            let node = Arc::new(Node::opening(GATE));
            node.ready(AsyncDb::open(&path).await.unwrap());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let stop = std::future::pending::<()>();
            let mut serving = Box::pin(serve_node(
                Arc::clone(&node),
                listener,
                stop,
                never(),
                UNBOUNDED,
            ));
            let first_poll = catch_unwind(AssertUnwindSafe(|| {
                let mut cx = Context::from_waker(Waker::noop());
                serving.as_mut().poll(&mut cx).is_pending()
            }));
            // The panic unwound past the serving's own close: the test closes the database it opened.
            drop(serving);
            node.close().await.unwrap();
            first_poll
        });
        let Err(panic) = first_poll else {
            panic!("the serving started on a runtime that cannot count its stop's bound");
        };
        // tokio's own words for a timer made without the driver; a `String` or a `&str`, as tokio builds it.
        let said = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(said.contains("timers are disabled"), "{said}");
        Db::open(&path).unwrap().close().unwrap();
    }

    /// SPEC §14 (ROADMAP 13.0.5): the server bounds the writes it submits at a time to one fewer than its
    /// database's async threads, and at least one; the threads it sets itself are `min(4, cores)`. The numbers are
    /// written out.
    #[test]
    fn the_write_gate_is_one_fewer_than_the_threads_and_at_least_one() {
        assert_eq!(write_permits(1), 1);
        assert_eq!(write_permits(2), 1);
        assert_eq!(write_permits(4), 3);
        assert_eq!(write_permits(3), 2);
        // No database has a pool of no thread (`OpenOptions` refuses it); the gate has a permit all the same.
        assert_eq!(write_permits(0), 1);

        let threads = async_threads();
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        assert_eq!(threads, cores.min(4));
        assert!((1..=4).contains(&threads), "{threads}");
    }

    /// SPEC §12.2 (ROADMAP 13.0.7): the blob cap is 16 MiB of data, under a default request limit of 17 MiB, and the
    /// longest `PutBlobRequest` the cap allows is 16 814 697 bytes, 1 011 095 under that limit. The numbers are written out:
    /// they are the wire contract. That such a request encodes to that length is `persia-proto`'s test
    /// (`the_largest_put_blob_request_fits_the_receive_limit`), which has the encoder.
    #[test]
    fn the_blob_cap_is_reachable_under_the_receive_limit() {
        assert_eq!(MAX_BLOB_BYTES, 16_777_216);
        assert_eq!(DEFAULT_MAX_REQUEST_BYTES, 17_825_792);
        assert_eq!(LARGEST_PUT_BLOB_REQUEST, 16_814_697);
        assert_eq!(17_825_792 - LARGEST_PUT_BLOB_REQUEST, 1_011_095);
    }

    /// One line for people: the chain is printed down to the first `persia::Error`, whose message already holds
    /// its own causes.
    #[test]
    fn a_failure_prints_each_cause_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        std::fs::write(&path, b"not a Persia database").unwrap();
        let corrupt = || Db::open(&path).unwrap_err();
        let message = corrupt().to_string();
        assert!(
            std::error::Error::source(&corrupt()).is_some(),
            "the error has causes below it"
        );

        let closing = Failure::Other(anyhow::Error::new(corrupt()).context("closing the database"));
        assert_eq!(
            closing.to_string(),
            format!("closing the database: {message}")
        );
        assert_eq!(
            closing.exit_status(),
            1,
            "corrupt bytes exit 3 only at the open"
        );

        let opening = Failure::Open(corrupt());
        assert_eq!(opening.to_string(), message);
        assert_eq!(opening.exit_status(), 3);
        assert_eq!(
            Failure::Open(Db::open("s3://bucket/app").unwrap_err()).exit_status(),
            1
        );

        let plain = Failure::from(anyhow::anyhow!("in use").context("listening on 127.0.0.1:7878"));
        assert_eq!(plain.to_string(), "listening on 127.0.0.1:7878: in use");
        assert_eq!(plain.exit_status(), 1);
    }

    /// SPEC §12.2 "Health" (ROADMAP 13.0.9): the server accepts before its database is open. Meanwhile `/livez`
    /// is 200 and `/readyz` 503; once the open ended `/readyz` is 200; another method is 405, and another path is
    /// not a health check.
    #[test]
    fn the_health_checks_are_answered_while_the_database_opens_and_follow_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (opened, open) = oneshot::channel::<AsyncDb>();
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve_opening(
                async move { Ok(open.await.unwrap()) },
                listener,
                async move {
                    stopped.await.ok();
                },
                never(),
                UNBOUNDED,
            ));

            // The open has not ended: the test holds its result.
            for _ in 0..3 {
                assert_eq!(probe(addr, "GET", "/livez").await, 200);
                assert_eq!(probe(addr, "GET", "/readyz").await, 503);
                assert_eq!(probe(addr, "HEAD", "/readyz").await, 503);
            }
            assert_eq!(probe(addr, "POST", "/livez").await, 405);
            assert_eq!(probe(addr, "POST", "/readyz").await, 405);

            let (db, _notes) = database(&path, 2).await;
            assert!(opened.send(db).is_ok());
            // An event, not a time: the node turns ready when the serving's task takes the database.
            while probe(addr, "GET", "/readyz").await != 200 {
                tokio::task::yield_now().await;
            }
            assert_eq!(probe(addr, "HEAD", "/readyz").await, 200);
            assert_eq!(probe(addr, "GET", "/livez").await, 200);

            stop.send(()).unwrap();
            serving.await.unwrap().unwrap();
        });
        Db::open(&path).unwrap().close().unwrap();
    }

    /// ROADMAP 13.0.9: a stop that comes while the database opens stays a stop. The serving ends, the open is
    /// awaited to its end, and the database it returns is closed: the function returns with its lock free.
    #[test]
    fn a_stop_during_the_open_stays_a_stop_and_closes_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (opened, open) = oneshot::channel::<AsyncDb>();
            let (stop, stopped) = oneshot::channel::<()>();
            let mut serving = tokio::spawn(serve_opening(
                async move { Ok(open.await.unwrap()) },
                listener,
                async move {
                    stopped.await.ok();
                },
                never(),
                UNBOUNDED,
            ));
            assert_eq!(probe(addr, "GET", "/readyz").await, 503);

            stop.send(()).unwrap();
            // The listener closes at the stop; the function does not return before the open has ended.
            while TcpStream::connect(addr).await.is_ok() {
                tokio::task::yield_now().await;
            }
            let early = tokio::time::timeout(Duration::from_millis(100), &mut serving).await;
            assert!(
                early.is_err(),
                "the serving returned with the open still running"
            );

            let (db, notes) = database(&path, 2).await;
            notes.put(Document::new("unflushed")).await.unwrap();
            assert!(opened.send(db).is_ok());
            serving.await.unwrap().unwrap();
        });
        // Closed, with its final commit: the lock is free and the document is on disk.
        let db = Db::open(&path).unwrap();
        assert!(
            db.collection("notes")
                .unwrap()
                .get("unflushed")
                .unwrap()
                .is_some()
        );
        db.close().unwrap();
    }

    /// An open that fails ends the serving, and the failure is the open's, with its exit status (SPEC §14).
    #[test]
    fn a_failed_open_ends_the_serving_with_the_opens_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not-a-database");
        std::fs::write(&path, b"these bytes are no Persia container").unwrap();
        let failure = block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            // A stop that never comes: only the failed open ends the serving.
            serve_opening(
                AsyncDb::open(&path),
                listener,
                std::future::pending(),
                never(),
                UNBOUNDED,
            )
            .await
            .unwrap_err()
        });
        assert!(matches!(failure, Failure::Open(_)), "{failure:?}");
        assert_eq!(failure.exit_status(), 3, "{failure}");
    }

    /// A peer that connected and never sent a byte does not hold the stop any more: the transport, which reads
    /// before it writes since it accepts HTTP/1, drops a connection that has not spoken when it is told to stop.
    #[test]
    fn a_peer_that_never_spoke_does_not_hold_the_stop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let (db, _notes) = database(&path, 2).await;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let serving = tokio::spawn(serve(
                db,
                listener,
                async move {
                    stopped.await.ok();
                },
                UNBOUNDED,
            ));
            let silent = TcpStream::connect(addr).await.unwrap();
            // Accepted: the listener takes connections in order, and a later one was answered.
            assert_eq!(probe(addr, "GET", "/livez").await, 200);
            stop.send(()).unwrap();
            // Under a bound that never passes, and with the peer still connected.
            serving.await.unwrap().unwrap();
            drop(silent);
        });
        Db::open(&path).unwrap().close().unwrap();
    }
}
