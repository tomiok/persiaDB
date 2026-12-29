//! The `persia-server` binary (SPEC §12, §14): the flags, the log, and the exit status of [`persia_server::run`].
//!
//! ```text
//! persia-server --db <PATH> [--must-exist] [--listen <IP:PORT>] [--log-level <LEVEL>]
//!               [--max-request-bytes <BYTES>] [--max-response-bytes <BYTES>]
//!               [--max-connections <COUNT>] [--max-concurrent-requests <COUNT>]
//!               [--request-timeout <SECONDS>] [--shutdown-timeout <SECONDS>]
//!               [--tls-cert <PATH> --tls-key <PATH> [--tls-client-ca <PATH>]]
//!               [--api-keys-file <PATH>] [--allow-unauthenticated]
//! persia-server --version
//! ```
//!
//! Exit status: 0 after a stop on SIGINT or SIGTERM (Ctrl-C on Windows), 2 for a usage error, 3 when the open
//! fails on corrupt bytes, 1 for any other failure. `persia-server --version` prints `persia-server <version>`,
//! the line the release workflow compares with the release's version (ROADMAP 10.5.3).
#![forbid(unsafe_code)]

use std::io::{IsTerminal as _, Write as _};
use std::process::ExitCode;

use clap::Parser as _;
use persia_server::{Config, Failure};

fn main() -> ExitCode {
    // A usage error exits with 2 here, `--help` and `--version` with 0.
    let config = Config::parse();
    match logging(&config).and_then(|()| persia_server::run(&config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // Not `eprintln!`, which panics when standard error is a closed pipe: the process would exit with a
            // panic's status instead of the failure's.
            if writeln!(std::io::stderr(), "persia-server: {failure}").is_err() {
                // Nobody reads standard error any more: the exit status is all that is left to say.
            }
            ExitCode::from(failure.exit_status())
        }
    }
}

/// Plain text to standard error, at `--log-level` and above; colors only on a terminal.
///
/// The log holds what is logged with `tracing`: the server's own lines and, at `debug` and `trace`, its
/// transport's. Records made with the `log` crate are not bridged into it, at any level (SPEC §12.3): rustls logs
/// that way, and at `warn` it logs what a peer with no credentials sent, an alert or a server name that is not
/// one, with the peer's bytes. The server logs a failed handshake itself, at `debug`. So the subscriber is set as
/// the default directly: `try_init` would also install the bridge.
fn logging(config: &Config) -> Result<(), Failure> {
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(config.log_level.tracing())
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        // A log line that cannot be written is dropped. The default reports the failure with `eprintln!`, which
        // panics when standard error is the stream that failed (a closed pipe: `2>&1 | tee` and Ctrl-C), and a
        // panic in the stop skips the close.
        .log_internal_errors(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|err| Failure::Other(anyhow::anyhow!("starting the log: {err}")))
}
