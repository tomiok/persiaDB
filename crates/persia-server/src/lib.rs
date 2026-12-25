//! The Persia DB server (SPEC §12): the gRPC service of `persia.proto` over one embedded database.
//!
//! In development (ROADMAP 13.0). The server serves `Commit` and `Stats` (ROADMAP 13.0.4) and the collection calls,
//! `CreateCollection`, `ListCollections` and `DropCollection` (ROADMAP 13.0.18); the document, search and blob calls
//! answer `UNIMPLEMENTED` and name the ROADMAP leaf that wires them. A failure is a gRPC status whose
//! code follows the embedded `ErrorCode`, named under the metadata key `persia-error-code`, and every response the
//! service produces carries the call's `x-request-id` (ROADMAP 13.0.8; SPEC §12.2 "Errors" and "Request ids"). The
//! binary's flags and exit statuses are SPEC §14's: [`Config`], [`Failure::exit_status`].
//!
//! The library target exists for the binary and for the crate's tests, which run a server in their own process
//! through [`serve`]. It is not a published API.
//!
//! # How the server reaches the database
//!
//! Through [`persia::AsyncDb`], never `spawn_blocking` on a `Db` (ADR-0064, amended for ROADMAP 13.0.4). The
//! engine's work runs on the database's own threads, which `AsyncDb::close` joins. The server's runtime only
//! drives connections, so a call whose client went away is a dropped future, and a dropped future skips its
//! queued job. Nothing bounds what is queued yet (ROADMAP 13.0.12).
//!
//! # Start and stop
//!
//! [`run`] binds the address before it opens the database, so an address in use creates no file. It stops on the
//! first SIGINT or SIGTERM (Ctrl-C on Windows), in this order: stop accepting, let the calls in flight end and
//! every connection end, close the database (its final commit), then drop the runtime. That wait has no deadline
//! yet (ROADMAP 13.0.10): a connected peer that does not answer the shutdown holds the stop ([`serve`]).
#![forbid(unsafe_code)]

mod config;
mod request_id;
mod service;
mod status;
#[cfg(test)]
mod test_hold;
#[cfg(test)]
mod test_log;

use std::fmt;
use std::future::Future;
use std::io;
use std::sync::Arc;

use anyhow::Context as _;
use persia::{AsyncDb, ErrorCode, OpenOptions};
use persia_proto::v1::persia_service_server::PersiaServiceServer;
use tokio::net::TcpListener;
use tonic::transport::Server;
use tonic::transport::server::TcpIncoming;

pub use config::{Config, DEFAULT_LISTEN, LogLevel};
use request_id::WithRequestId;
use service::Node;

/// Why [`run`] failed.
#[derive(Debug)]
pub enum Failure {
    /// The database did not open.
    Open(persia::Error),
    /// Any other failure: the address is in use, a signal handler was refused, the serving or the close failed.
    Other(anyhow::Error),
}

impl Failure {
    /// The process's exit status (SPEC §14): 3 when the open failed on corrupt bytes (a file that is not a Persia
    /// database is one), 1 for any other failure. A usage error is clap's 2, and never reaches [`run`].
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        match self {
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
/// no database), then serve; at the signal, [`serve`]'s stop order, then the runtime is dropped. `Ok` is a clean
/// stop: the database made its final commit and released its lock.
///
/// # Errors
/// [`Failure::Open`] when the database did not open; [`Failure::Other`] for the runtime, the bind, the signal
/// handlers, the serving and the close.
pub fn run(config: &Config) -> Result<(), Failure> {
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
        let options = OpenOptions::new().create_if_missing(!config.must_exist);
        let db = AsyncDb::open_with(options, &config.db)
            .await
            .map_err(Failure::Open)?;
        serve(db, listener, stop.received())
            .await
            .map_err(Failure::Other)
    });
    // The server spawns no task of its own and uses no `spawn_blocking`. The transport's tasks, one for each
    // connection and each call, ended with their connections in the drain; one that did not (a call whose client
    // reset it) is dropped here, after the database is closed.
    drop(runtime);
    served
}

/// Serves `db` on `listener` until `stop` completes, then closes `db`.
///
/// When `stop` completes the server stops accepting, lets the calls in flight end, waits for every connection to
/// end, and closes the database: its final commit, its threads joined, its lock released. The close also runs
/// when the serving failed. Await the returned future to its end: a close that is dropped finishes on a detached
/// thread.
///
/// The wait has no deadline yet (ROADMAP 13.0.10), and it is for connections, not only for calls. A connection
/// with no call in flight ends once its peer acknowledges the shutdown (HTTP/2's `GOAWAY` and the `PING` after
/// it). A peer that never answers, or one that connected and has not sent the HTTP/2 preface, holds the stop, and
/// with it the close, until that peer goes away.
///
/// # Errors
/// The transport's failure, or else the close's.
pub async fn serve<F>(db: AsyncDb, listener: TcpListener, stop: F) -> anyhow::Result<()>
where
    F: Future<Output = ()>,
{
    let node = Arc::new(Node::opening());
    node.ready(db);
    serve_node(node, listener, stop).await
}

/// [`serve`], on a node that holds the database. Every path closes the node: none returns with the database open.
async fn serve_node<F>(node: Arc<Node>, listener: TcpListener, stop: F) -> anyhow::Result<()>
where
    F: Future<Output = ()>,
{
    let served = accept(&node, listener, stop).await;
    tracing::info!("stopping: closing the database");
    let closed = node.close().await;
    match (served, closed) {
        (Ok(()), Ok(())) => {
            tracing::info!("stopped");
            Ok(())
        }
        (Ok(()), Err(err)) => Err(anyhow::Error::new(err).context("closing the database")),
        (Err(err), closed) => {
            if let Err(close) = closed {
                tracing::error!("closing the database after the serving failed: {close}");
            }
            Err(err.context("serving"))
        }
    }
}

/// Accepts connections for `node` until `stop` completes and every connection has ended.
async fn accept<F>(node: &Arc<Node>, listener: TcpListener, stop: F) -> anyhow::Result<()>
where
    F: Future<Output = ()>,
{
    let addr = listener
        .local_addr()
        .context("reading the listener's address")?;
    tracing::info!("listening on {addr}");
    let incoming = TcpIncoming::from(listener).with_nodelay(Some(true));
    Server::builder()
        .serve_with_incoming_shutdown(
            WithRequestId::new(PersiaServiceServer::from_arc(Arc::clone(node))),
            incoming,
            stop,
        )
        .await?;
    Ok(())
}

/// The signals that stop the server: SIGINT and SIGTERM, or Ctrl-C where there are no Unix signals. The handlers
/// are installed by [`Stop::register`], so a signal that arrives while the database opens is kept, and stops the
/// server as soon as it serves.
///
/// A second signal does nothing more (ROADMAP 13.0.10), as long as the `Stop` lives, so [`run`] keeps it until the
/// close has ended. On Unix a handler stays installed for the process's life either way. On Windows a Ctrl-C that
/// finds no listener falls to the default handler, which ends the process: in the middle of the final commit, if
/// the `Stop` were dropped at the first one.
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

    /// Completes at the first signal.
    #[cfg(unix)]
    async fn received(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => tracing::info!("SIGINT"),
            _ = self.terminate.recv() => tracing::info!("SIGTERM"),
        }
    }

    /// Completes at the first Ctrl-C.
    #[cfg(windows)]
    async fn received(&mut self) {
        self.ctrl_c.recv().await;
        tracing::info!("Ctrl-C");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use persia::Db;
    use persia_proto::v1 as proto;
    use persia_proto::v1::persia_service_server::PersiaService as _;

    use super::*;

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// The close is `Node::close`, awaited before `serve` returns, not what dropping the database would do: seen
    /// from a second reference to the node, which a drop would leave serving.
    #[test]
    fn the_node_is_closed_when_the_serving_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        block_on(async {
            let node = Arc::new(Node::opening());
            node.ready(AsyncDb::open(&path).await.unwrap());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            // A stop that has already completed: nothing connects.
            serve_node(Arc::clone(&node), listener, async {})
                .await
                .unwrap();

            let refused = node
                .stats(tonic::Request::new(proto::StatsRequest {}))
                .await
                .unwrap_err();
            assert_eq!(refused.code(), tonic::Code::Unavailable, "{refused}");
            assert!(refused.message().contains("stopping"), "{refused}");
        });
        // The lock is released although the node is still referenced.
        Db::open(&path).unwrap().close().unwrap();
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
}
