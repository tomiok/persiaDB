//! What the binary is started with (SPEC §14): flags only until ROADMAP 11.4.1 adds the environment and a file.

use std::net::SocketAddr;
use std::path::PathBuf;

/// The server's flags (SPEC §14). Every flag is a promise (`docs/stability.md`): a new one states its default here
/// and in the SPEC first.
///
/// A usage error exits with status 2, as `--help` and `--version` exit with 0 (clap's own statuses).
#[derive(Debug, Clone, PartialEq, Eq, clap::Parser)]
#[command(
    name = "persia-server",
    version,
    about = "The Persia DB server: the gRPC service of persia.proto over one database",
    // The doc comment above is for maintainers: without a long about, `--help` prints `about`, as `-h` does.
    long_about = None
)]
pub struct Config {
    /// The database to serve. A missing one is created (the open rule of SPEC §8.1) unless `--must-exist` is given.
    #[arg(long, value_name = "PATH")]
    pub db: PathBuf,

    /// Create nothing: fail when the database is missing.
    #[arg(long)]
    pub must_exist: bool,

    /// The address to listen on. The default is loopback, since the server has no authentication yet (ROADMAP
    /// 13.0.11); port 0 picks a free port, which the "listening on" log line names.
    #[arg(long, value_name = "IP:PORT", default_value = DEFAULT_LISTEN)]
    pub listen: SocketAddr,

    /// The least severe level that is logged, as plain text to standard error.
    #[arg(long, value_name = "LEVEL", value_enum, default_value_t = LogLevel::Info)]
    pub log_level: LogLevel,
}

/// The default of `--listen` (SPEC §14).
pub const DEFAULT_LISTEN: &str = "127.0.0.1:7878";

/// The values of `--log-level`, most severe first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LogLevel {
    /// Failures only.
    Error,
    /// And what an operator should look at.
    Warn,
    /// And the server's own events: listening, stopping. The default.
    Info,
    /// And what the transport reports of each connection and call.
    Debug,
    /// Everything.
    Trace,
}

impl LogLevel {
    /// The `tracing` level of the same name.
    #[must_use]
    pub const fn tracing(self) -> tracing::Level {
        match self {
            Self::Error => tracing::Level::ERROR,
            Self::Warn => tracing::Level::WARN,
            Self::Info => tracing::Level::INFO,
            Self::Debug => tracing::Level::DEBUG,
            Self::Trace => tracing::Level::TRACE,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use clap::Parser as _;
    use clap::error::ErrorKind;

    use super::*;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("persia-server").chain(args.iter().copied()))
    }

    #[test]
    fn the_defaults_are_those_of_the_spec() {
        let config = parse(&["--db", "app.persia"]).unwrap();
        assert_eq!(
            config,
            Config {
                db: PathBuf::from("app.persia"),
                must_exist: false,
                listen: "127.0.0.1:7878".parse().unwrap(),
                log_level: LogLevel::Info,
            }
        );
        assert!(config.listen.ip().is_loopback());
    }

    #[test]
    fn every_flag_is_read() {
        let config = parse(&[
            "--db",
            "/data/app.persia",
            "--must-exist",
            "--listen",
            "[::1]:0",
            "--log-level",
            "trace",
        ])
        .unwrap();
        assert_eq!(config.db, PathBuf::from("/data/app.persia"));
        assert!(config.must_exist);
        assert_eq!(config.listen, "[::1]:0".parse().unwrap());
        assert_eq!(config.log_level, LogLevel::Trace);
        for (name, level) in [
            ("error", tracing::Level::ERROR),
            ("warn", tracing::Level::WARN),
            ("info", tracing::Level::INFO),
            ("debug", tracing::Level::DEBUG),
            ("trace", tracing::Level::TRACE),
        ] {
            let config = parse(&["--db", "x", "--log-level", name]).unwrap();
            assert_eq!(config.log_level.tracing(), level, "{name}");
        }
    }

    #[test]
    fn what_the_spec_does_not_name_is_a_usage_error() {
        for (args, kind) in [
            (&[][..], ErrorKind::MissingRequiredArgument),
            (
                &["--listen", "127.0.0.1:1"],
                ErrorKind::MissingRequiredArgument,
            ),
            (&["--db", "x", "--read-only"], ErrorKind::UnknownArgument),
            (
                &["--db", "x", "--listen", "localhost:1"],
                ErrorKind::ValueValidation,
            ),
            (
                &["--db", "x", "--listen", "127.0.0.1"],
                ErrorKind::ValueValidation,
            ),
            (
                &["--db", "x", "--log-level", "loud"],
                ErrorKind::InvalidValue,
            ),
            (&["--db", "x", "serve"], ErrorKind::UnknownArgument),
            (&["x"], ErrorKind::UnknownArgument),
        ] {
            let err = parse(args).unwrap_err();
            assert_eq!(err.kind(), kind, "{args:?}");
            assert_eq!(err.exit_code(), 2, "{args:?}");
        }
    }
}
