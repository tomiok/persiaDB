//! What the binary is started with (SPEC §14): flags only until ROADMAP 11.4.1 adds the environment and a file.

use std::net::SocketAddr;
use std::path::PathBuf;

use crate::limits::{
    self, DEFAULT_MAX_CONCURRENT_REQUESTS, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_REQUEST_BYTES,
    DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_REQUEST_TIMEOUT_SECONDS, DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
};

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

    /// The address to listen on. The default is loopback: any other address needs authentication, or
    /// `--allow-unauthenticated`. Port 0 picks a free port, which the "listening on" log line names.
    #[arg(long, value_name = "IP:PORT", default_value = DEFAULT_LISTEN)]
    pub listen: SocketAddr,

    /// The least severe level that is logged, as plain text to standard error.
    #[arg(long, value_name = "LEVEL", value_enum, default_value_t = LogLevel::Info)]
    pub log_level: LogLevel,

    /// The longest request message the server reads, in bytes: a plain count from 1024 to 1073741824 (1 GiB). A
    /// longer message is refused (`RESOURCE_EXHAUSTED`, `PERSIA_LIMIT`). It bounds the memory one message can take.
    #[arg(
        long,
        value_name = "BYTES",
        default_value_t = DEFAULT_MAX_REQUEST_BYTES,
        value_parser = limits::parse_request_bytes
    )]
    pub max_request_bytes: u32,

    /// The longest `Get`, `Search` or `GetBlob` response the server sends, in bytes: a plain count from 1024 to
    /// 4294967295. A longer one is refused (`RESOURCE_EXHAUSTED`, `PERSIA_LIMIT`). One blob message carries at most
    /// 16 bytes less than this, and at most 16 MiB.
    #[arg(
        long,
        value_name = "BYTES",
        default_value_t = DEFAULT_MAX_RESPONSE_BYTES,
        value_parser = limits::parse_response_bytes
    )]
    pub max_response_bytes: u32,

    /// The most connections the server holds at a time: a plain count from 1 to 65536. At the limit a new connection
    /// waits to be accepted until one ends.
    #[arg(
        long,
        value_name = "COUNT",
        default_value_t = DEFAULT_MAX_CONNECTIONS,
        value_parser = limits::parse_connections
    )]
    pub max_connections: usize,

    /// The most calls the server serves at a time, over all connections, and the most streams of one connection: a
    /// plain count from 1 to 65536. A call over it is refused at once (`UNAVAILABLE`, `PERSIA_TRANSIENT`).
    #[arg(
        long,
        value_name = "COUNT",
        default_value_t = DEFAULT_MAX_CONCURRENT_REQUESTS,
        value_parser = limits::parse_concurrent_requests
    )]
    pub max_concurrent_requests: usize,

    /// The longest a call waits for its turn among the writes, or for the next message of its stream, in seconds: a
    /// plain count from 1 to 86400. Past it the call ends (`DEADLINE_EXCEEDED`, `PERSIA_CANCELLED`). A write or a
    /// read that has started is never cut by it. Also the longest a client may take to read a response: past it the
    /// connection is ended.
    #[arg(
        long = "request-timeout",
        value_name = "SECONDS",
        default_value_t = DEFAULT_REQUEST_TIMEOUT_SECONDS,
        value_parser = limits::parse_timeout_seconds
    )]
    pub request_timeout_seconds: u32,

    /// The longest a stop waits for the calls in flight and the connections to end, in seconds: a plain count from
    /// 1 to 86400. Past it the calls that are left are answered (`UNAVAILABLE`, `PERSIA_CLOSED`) and the database is
    /// closed. A write that has started is never cut by it.
    #[arg(
        long = "shutdown-timeout",
        value_name = "SECONDS",
        default_value_t = DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
        value_parser = limits::parse_timeout_seconds
    )]
    pub shutdown_timeout_seconds: u32,

    /// The server's certificate, then the rest of its chain: a PEM file, read once at the start. With `--tls-key`
    /// the port serves TLS only (1.2 and 1.3), the health checks included.
    #[arg(long, value_name = "PATH", requires = "tls_key")]
    pub tls_cert: Option<PathBuf>,

    /// The private key of `--tls-cert`: a PEM file, not encrypted, read once at the start.
    #[arg(long, value_name = "PATH", requires = "tls_cert")]
    pub tls_key: Option<PathBuf>,

    /// The SHA-256 digests of the API keys, one `sha256:<64 hex digits>` a line, read once at the start. With it
    /// every call carries `authorization: Bearer <key>`; the health checks need none.
    #[arg(long, value_name = "PATH")]
    pub api_keys_file: Option<PathBuf>,

    /// Start on an address that is not loopback with no authentication: whoever reaches it may call everything.
    /// Without this flag such a start is refused.
    #[arg(long, conflicts_with_all = ["api_keys_file", "tls_client_ca"])]
    pub allow_unauthenticated: bool,

    /// The CA certificates a client's certificate must chain to (mTLS): a PEM file, read once at the start, with
    /// `--tls-cert` and `--tls-key`. With it every call needs a client certificate; the health checks need none.
    #[arg(long, value_name = "PATH", requires = "tls_cert")]
    pub tls_client_ca: Option<PathBuf>,
}

impl Config {
    /// Whether `--listen` is an address other machines can reach: any but `127.0.0.0/8` and `::1` (SPEC §12.3).
    /// The unspecified addresses and an IPv4 address mapped into IPv6 are not loopback.
    #[must_use]
    pub fn listens_beyond_loopback(&self) -> bool {
        !self.listen.ip().is_loopback()
    }

    /// The listen rule (SPEC §12.3; ADR-0080 item 7): on an address that is not loopback the server authenticates
    /// its calls, or `--allow-unauthenticated` says by name that it does not.
    ///
    /// # Errors
    /// The usage error's text, when the rule refuses the start.
    pub fn check_listen(&self) -> Result<(), String> {
        if self.listens_beyond_loopback()
            && self.api_keys_file.is_none()
            && self.tls_client_ca.is_none()
            && !self.allow_unauthenticated
        {
            return Err(format!(
                "--listen {} is not a loopback address and the server would authenticate no call: give \
                 --api-keys-file or --tls-client-ca, or --allow-unauthenticated to serve everyone who reaches \
                 the address",
                self.listen
            ));
        }
        Ok(())
    }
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
                max_request_bytes: 17_825_792,
                max_response_bytes: 134_217_728,
                max_connections: 512,
                max_concurrent_requests: 128,
                request_timeout_seconds: 300,
                shutdown_timeout_seconds: 5,
                tls_cert: None,
                tls_key: None,
                api_keys_file: None,
                allow_unauthenticated: false,
                tls_client_ca: None,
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
            "--max-request-bytes",
            "1048576",
            "--max-response-bytes",
            "2097152",
            "--max-connections",
            "7",
            "--max-concurrent-requests",
            "9",
            "--request-timeout",
            "11",
            "--shutdown-timeout",
            "13",
            "--tls-cert",
            "/etc/persia/tls.pem",
            "--tls-key",
            "/etc/persia/tls.key",
            "--tls-client-ca",
            "/etc/persia/clients.pem",
        ])
        .unwrap();
        assert_eq!(
            config.tls_client_ca,
            Some(PathBuf::from("/etc/persia/clients.pem"))
        );
        assert_eq!(config.tls_cert, Some(PathBuf::from("/etc/persia/tls.pem")));
        assert_eq!(config.tls_key, Some(PathBuf::from("/etc/persia/tls.key")));
        assert_eq!(config.api_keys_file, None);
        assert!(!config.allow_unauthenticated);
        let keyed = parse(&["--db", "x", "--api-keys-file", "/etc/persia/keys"]).unwrap();
        assert_eq!(keyed.api_keys_file, Some(PathBuf::from("/etc/persia/keys")));
        assert!(!keyed.allow_unauthenticated);
        let open = parse(&["--db", "x", "--allow-unauthenticated"]).unwrap();
        assert!(open.allow_unauthenticated);
        assert_eq!(config.max_request_bytes, 1_048_576);
        assert_eq!(config.max_response_bytes, 2_097_152);
        assert_eq!(config.max_connections, 7);
        assert_eq!(config.max_concurrent_requests, 9);
        assert_eq!(config.request_timeout_seconds, 11);
        assert_eq!(config.shutdown_timeout_seconds, 13);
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
            // SPEC §14: the two TLS flags come together or not at all.
            (
                &["--db", "x", "--tls-cert", "tls.pem"],
                ErrorKind::MissingRequiredArgument,
            ),
            (
                &["--db", "x", "--tls-key", "tls.key"],
                ErrorKind::MissingRequiredArgument,
            ),
            // SPEC §12.3: the flag that waives authentication contradicts a key file.
            (
                &[
                    "--db",
                    "x",
                    "--api-keys-file",
                    "keys",
                    "--allow-unauthenticated",
                ],
                ErrorKind::ArgumentConflict,
            ),
            // SPEC §12.3: client certificates are a part of TLS, and the same flag contradicts them too.
            (
                &["--db", "x", "--tls-client-ca", "ca.pem"],
                ErrorKind::MissingRequiredArgument,
            ),
            (
                &[
                    "--db",
                    "x",
                    "--tls-cert",
                    "tls.pem",
                    "--tls-key",
                    "tls.key",
                    "--tls-client-ca",
                    "ca.pem",
                    "--allow-unauthenticated",
                ],
                ErrorKind::ArgumentConflict,
            ),
        ] {
            let err = parse(args).unwrap_err();
            assert_eq!(err.kind(), kind, "{args:?}");
            assert_eq!(err.exit_code(), 2, "{args:?}");
        }
    }

    /// SPEC §14 (ROADMAP 13.0.12): each size flag takes a plain count of bytes from 1 024 to its own largest
    /// value, 1 073 741 824 for the request limit and 4 294 967 295 for the response limit, both ends included,
    /// and one flag does not move the other.
    #[test]
    fn a_size_flag_takes_both_ends_of_its_range() {
        for (text, bytes) in [
            ("1024", 1_024),
            ("1073741824", 1_073_741_824),
            ("1073741823", 1_073_741_823),
            ("65536", 65_536),
        ] {
            let config = parse(&["--db", "x", "--max-request-bytes", text]).unwrap();
            assert_eq!(config.max_request_bytes, bytes, "{text}");
            assert_eq!(config.max_response_bytes, 134_217_728, "{text}");
        }
        for (text, bytes) in [
            ("1024", 1_024),
            ("4294967295", u32::MAX),
            ("1073741825", 1_073_741_825),
            ("65536", 65_536),
        ] {
            let config = parse(&["--db", "x", "--max-response-bytes", text]).unwrap();
            assert_eq!(config.max_response_bytes, bytes, "{text}");
            assert_eq!(config.max_request_bytes, 17_825_792, "{text}");
        }
    }

    /// SPEC §14: a value outside the flag's own range, or of any other form than decimal digits, is a usage error
    /// (exit status 2) that names the flag and its range, and so is a flag with no value. The request limit ends
    /// at 1 073 741 824: one byte more is refused, and so is the response limit's largest value.
    #[test]
    fn a_size_flag_outside_its_range_or_of_another_form_is_a_usage_error() {
        let flags: [(&str, &str, &[&str]); 2] = [
            (
                "--max-request-bytes",
                "a count of bytes from 1024 to 1073741824",
                &["1073741825", "4294967295"],
            ),
            (
                "--max-response-bytes",
                "a count of bytes from 1024 to 4294967295",
                &[],
            ),
        ];
        for (flag, range, above) in flags {
            let outside = [
                "1023",
                "0",
                "4294967296",
                "99999999999999999999",
                "",
                "-1",
                "+1024",
                "1024.5",
                "1e6",
                "0x1000",
                "17MiB",
                "17m",
                "1_048_576",
                "1,048,576",
                "many",
            ];
            for text in outside.iter().chain(above) {
                let err = parse(&["--db", "x", &format!("{flag}={text}")]).unwrap_err();
                assert_eq!(err.kind(), ErrorKind::ValueValidation, "{flag}={text}");
                assert_eq!(err.exit_code(), 2, "{flag}={text}");
                let said = err.to_string();
                assert!(said.contains(flag), "{said}");
                assert!(said.contains(range), "{flag}={text}: {said}");
            }
            let err = parse(&["--db", "x", flag]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidValue, "{flag} alone");
            assert_eq!(err.exit_code(), 2, "{flag} alone");
        }
    }

    /// SPEC §12.3 (ROADMAP 13.0.11; ADR-0080 item 7): the server does not start on an address other machines can
    /// reach with no authentication, unless `--allow-unauthenticated` says so. Loopback is `127.0.0.0/8` and `::1`
    /// and nothing else: not the unspecified addresses, not an IPv4 address mapped into IPv6. TLS alone
    /// authenticates no client, so it does not satisfy the rule.
    #[test]
    fn an_address_beyond_loopback_needs_authentication_or_the_flag_that_waives_it() {
        let with = |listen: &str, flags: &[&str]| {
            let mut args = vec!["--db", "x", "--listen", listen];
            args.extend_from_slice(flags);
            parse(&args).unwrap()
        };
        for loopback in ["127.0.0.1:1", "127.9.8.7:1", "[::1]:1"] {
            let config = with(loopback, &[]);
            assert!(!config.listens_beyond_loopback(), "{loopback}");
            assert_eq!(config.check_listen(), Ok(()), "{loopback}");
        }
        for beyond in [
            "0.0.0.0:1",
            "[::]:1",
            "192.168.1.9:1",
            "10.0.0.1:1",
            "203.0.113.5:1",
            "[2001:db8::1]:1",
            "[::ffff:127.0.0.1]:1",
            "128.0.0.1:1",
        ] {
            let config = with(beyond, &[]);
            assert!(config.listens_beyond_loopback(), "{beyond}");
            let refused = config.check_listen().unwrap_err();
            assert!(
                refused.starts_with(&format!("--listen {beyond} is not a loopback address")),
                "{refused}"
            );
            assert!(
                refused.ends_with(
                    "give --api-keys-file or --tls-client-ca, or --allow-unauthenticated to serve everyone \
                     who reaches the address"
                ),
                "{refused}"
            );
            // TLS alone is not authentication; with the clients' CAs it is.
            let tls = ["--tls-cert", "tls.pem", "--tls-key", "tls.key"];
            assert!(with(beyond, &tls).check_listen().is_err(), "{beyond}");
            let mtls = [&tls[..], &["--tls-client-ca", "ca.pem"]].concat();
            for satisfied in [
                &["--api-keys-file", "keys"][..],
                &["--allow-unauthenticated"],
                &mtls,
            ] {
                assert_eq!(
                    with(beyond, satisfied).check_listen(),
                    Ok(()),
                    "{beyond} {satisfied:?}"
                );
            }
        }
    }
}
