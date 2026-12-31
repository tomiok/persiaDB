//! The binary as a process (SPEC §14): its version line (ROADMAP 10.5.3), its usage errors, its exit statuses, and
//! a start, one call and a stop on each signal. Every wait for the process has a bound.

#![allow(missing_docs, clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

mod support;

use std::io::{BufRead as _, BufReader, Read as _};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, ChildStderr, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use persia::{Db, ErrorCode, OpenOptions};
use persia_proto::v1 as proto;

use support::LIMIT;

fn server() -> Command {
    Command::new(env!("CARGO_BIN_EXE_persia-server"))
}

fn run(args: &[&str]) -> Output {
    exited(server().args(args))
}

/// The output of a run that must end by itself. A server that wrongly starts to serve would never exit, so the wait
/// is bounded.
fn exited(command: &mut Command) -> Output {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ended(&mut child);
    child.wait_with_output().unwrap()
}

/// Waits for `child` to end: the process is killed after [`LIMIT`] and the test fails. The poll only bounds a
/// failure; a passing run ends as soon as the process does.
fn ended(child: &mut Child) -> ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(exit) = child.try_wait().unwrap() {
            return exit;
        }
        if started.elapsed() > LIMIT {
            child.kill().unwrap();
            child.wait().unwrap();
            let mut log = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                stderr.read_to_string(&mut log).unwrap();
            }
            panic!("the server did not exit: {log}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The entries of `dir`, by name.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn prints_its_version_and_exits_zero() {
    for flag in ["--version", "-V"] {
        let out = run(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("persia-server {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
        assert_eq!(out.stderr, b"", "{flag}");
    }
}

#[test]
fn a_usage_error_exits_with_two_and_serves_nothing() {
    let out = run(&[]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout, b"");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("--db <PATH>"), "{stderr}");

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.persia");
    let db = db.to_str().unwrap();
    for args in [
        &["--db", db, "--read-only"][..],
        &["--db", db, "--listen", "localhost:7878"],
        &["--db", db, "--log-level", "loud"],
        &["--db", db, "serve"],
        &[db],
        &["--db"],
        // SPEC §14: the two TLS flags come together or not at all.
        &["--db", db, "--tls-cert", "tls.pem"],
        &["--db", db, "--tls-key", "tls.key"],
        // SPEC §12.3: the flag that waives authentication contradicts a key file.
        &[
            "--db",
            db,
            "--api-keys-file",
            "keys",
            "--allow-unauthenticated",
        ],
        // SPEC §12.3: client certificates are a part of TLS, and the same flag contradicts them too.
        &["--db", db, "--tls-client-ca", "ca.pem"],
        &[
            "--db",
            db,
            "--tls-cert",
            "tls.pem",
            "--tls-key",
            "tls.key",
            "--tls-client-ca",
            "ca.pem",
            "--allow-unauthenticated",
        ],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

#[test]
fn help_names_every_flag_and_exits_zero() {
    for flag in ["--help", "-h"] {
        let out = run(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert_eq!(out.stderr, b"", "{flag}");
        let help = String::from_utf8(out.stdout).unwrap();
        for part in [
            "--db <PATH>",
            "--must-exist",
            "--listen <IP:PORT>",
            "[default: 127.0.0.1:7878]",
            "--log-level <LEVEL>",
            "[default: info]",
            "--max-request-bytes <BYTES>",
            "[default: 17825792]",
            "--max-response-bytes <BYTES>",
            "[default: 134217728]",
            "--max-connections <COUNT>",
            "[default: 512]",
            "--max-concurrent-requests <COUNT>",
            "[default: 128]",
            "--request-timeout <SECONDS>",
            "[default: 300]",
            "--shutdown-timeout <SECONDS>",
            "[default: 5]",
            "--tls-cert <PATH>",
            "--tls-key <PATH>",
            "--tls-client-ca <PATH>",
            "--api-keys-file <PATH>",
            "--allow-unauthenticated",
            "--version",
        ] {
            assert!(help.contains(part), "{flag}: {part} in\n{help}");
        }
        // `--help` says what the binary is, as `-h` does, and neither prints the notes kept for maintainers.
        assert!(
            help.starts_with(
                "The Persia DB server: the gRPC service of persia.proto over one database\n"
            ),
            "{flag}:\n{help}"
        );
        assert!(!help.contains("docs/stability.md"), "{flag}:\n{help}");
    }
}

#[test]
fn an_open_that_fails_on_corrupt_bytes_exits_with_three() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"not a database\n").unwrap();
    let out = run(&["--db", path.to_str().unwrap(), "--listen", "127.0.0.1:0"]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(out.stdout, b"");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("persia-server: opening {}: ", path.display())),
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("not a Persia container").count(),
        1,
        "{stderr}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"not a database\n");
}

#[test]
fn any_other_failed_open_exits_with_one() {
    // A missing database that must exist: nothing is created.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let args = ["--db", path.to_str().unwrap(), "--listen", "127.0.0.1:0"];
    let out = exited(server().args(args).arg("--must-exist"));
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.starts_with("persia-server: no database at "),
        "{stderr}"
    );
    assert_eq!(entries(dir.path()), Vec::<String>::new());

    // A database another writer holds (SPEC §8.4): this test's own handle.
    let held = Db::open(&path).unwrap();
    let out = exited(server().args(args));
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.starts_with("persia-server: "), "{stderr}");
    assert_eq!(held.collection_names().unwrap(), Vec::<String>::new());
    held.close().unwrap();
}

/// The address is bound before the database is opened: a server that cannot listen creates no database.
#[test]
fn an_address_in_use_exits_with_one_and_creates_no_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = held.local_addr().unwrap().to_string();
    let out = run(&["--db", path.to_str().unwrap(), "--listen", &addr]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("persia-server: listening on {addr}: ")),
        "{stderr}"
    );
    assert_eq!(entries(dir.path()), Vec::<String>::new());
}

/// A failure that cannot be printed still exits with its own status: standard error is a pipe nobody reads, as
/// after `persia-server ... 2>&1 | head -1`.
#[test]
fn a_failure_with_a_closed_standard_error_keeps_its_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = held.local_addr().unwrap().to_string();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut child = server()
        .args(["--db", path.to_str().unwrap(), "--listen", &addr])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(writer)
        .spawn()
        .unwrap();
    let exit = ended(&mut child);
    assert_eq!(exit.code(), Some(1), "{exit}");
    assert_eq!(entries(dir.path()), Vec::<String>::new());
}

/// A started server: its process, the address its "listening on" line names, and the rest of its log. A test that
/// fails leaves no server behind: the drop ends the process.
struct Started {
    child: Child,
    stderr: Option<BufReader<ChildStderr>>,
    addr: SocketAddr,
}

impl Drop for Started {
    fn drop(&mut self) {
        // Already ended in a passing test; a failure of either call changes nothing.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts a server on a free port. The wait for its "listening on" line is bounded: the line is read on a thread,
/// so a server that never prints it fails the test instead of hanging it.
fn start(db: &Path) -> Started {
    start_with(db, &[])
}

/// [`start`], with more flags.
fn start_with(db: &Path, flags: &[&str]) -> Started {
    start_on("127.0.0.1:0", db, flags)
}

/// [`start_with`], on this `--listen`.
fn start_on(listen: &str, db: &Path, flags: &[&str]) -> Started {
    let mut child = server()
        .args(["--db", db.to_str().unwrap(), "--listen", listen])
        .args(flags)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let (found, listening) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut seen = String::new();
        loop {
            let mut line = String::new();
            if !matches!(stderr.read_line(&mut line), Ok(read) if read > 0) {
                return found.send(Err(seen));
            }
            if let Some((_, addr)) = line.trim_end().split_once("listening on ") {
                return found.send(Ok((addr.parse::<SocketAddr>().unwrap(), stderr)));
            }
            seen.push_str(&line);
        }
    });
    match listening.recv_timeout(LIMIT) {
        Ok(Ok((addr, stderr))) => Started {
            child,
            stderr: Some(stderr),
            addr,
        },
        Ok(Err(seen)) => {
            let exit = child.wait().unwrap();
            panic!("the server ended ({exit}) before it listened:\n{seen}");
        }
        Err(_) => {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the server did not say where it listens");
        }
    }
}

impl Started {
    /// One call, which shows the server serves the database at `path` as its writer. Every connection is closed
    /// before this returns: a stop waits for them.
    fn answers(&self, path: &Path) {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(self.addr);
        let stats = runtime
            .block_on(client.stats(proto::StatsRequest {}))
            .unwrap()
            .into_inner();
        assert_eq!(
            stats.manifest_seq,
            OpenOptions::new()
                .read_only(true)
                .open(path)
                .unwrap()
                .committed_seq()
                .unwrap()
        );
        assert!(stats.block_cache.is_some());
        assert_eq!(
            Db::open(path).unwrap_err().code(),
            ErrorCode::Conflict,
            "the server is the writer"
        );
    }

    /// Sends `signal` (`-TERM`, `-INT`) and waits, with a bound, for the process to end.
    #[cfg(unix)]
    fn signalled(&mut self, signal: &str) -> ExitStatus {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(sent.success());
        ended(&mut self.child)
    }

    /// What the process wrote to standard error after its "listening on" line, and to standard output. Call it
    /// once the process has ended.
    fn output(&mut self) -> (String, String) {
        let mut log = String::new();
        if let Some(mut stderr) = self.stderr.take() {
            stderr.read_to_string(&mut log).unwrap();
        }
        let mut stdout = String::new();
        if let Some(mut out) = self.child.stdout.take() {
            out.read_to_string(&mut stdout).unwrap();
        }
        (log, stdout)
    }
}

/// A missing database is created, a call is answered, and SIGTERM or SIGINT stops the server cleanly: status 0,
/// the final commit made, the lock released. The log goes to standard error only.
#[test]
fn starts_answers_and_stops_on_sigterm_and_on_sigint() {
    let dir = tempfile::tempdir().unwrap();
    for (name, signal) in [("term", "-TERM"), ("int", "-INT")] {
        let path = dir.path().join(name).join("app.persia");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let mut started = start(&path);
        assert!(path.is_file(), "the open created the database");
        started.answers(&path);

        #[cfg(unix)]
        {
            let exit = started.signalled(signal);
            let (log, stdout) = started.output();
            assert_eq!(exit.code(), Some(0), "{signal}: {log}");
            assert!(
                log.contains(&format!("SIG{}", name.to_uppercase())),
                "{log}"
            );
            assert!(log.contains("stopped"), "{signal}: {log}");
            assert!(!log.contains("DEBUG"), "the default level is info: {log}");
            assert_eq!(stdout, "", "the log goes to standard error");
        }
        #[cfg(not(unix))]
        {
            // No signal to send: the process is ended, and the next open recovers what it left.
            started.child.kill().unwrap();
            started.child.wait().unwrap();
            let (log, stdout) = started.output();
            assert!(!log.contains("SIG"), "no {signal} was sent: {log}");
            assert!(!log.contains("DEBUG"), "the default level is info: {log}");
            assert_eq!(stdout, "", "the log goes to standard error");
        }
        Db::open(&path).unwrap().close().unwrap();
    }
}

/// A log line that cannot be written is dropped: the stop still closes the database and exits 0. Standard error
/// is a pipe nobody reads any more, as after `persia-server ... 2>&1 | tee log` and Ctrl-C, which ends `tee` too.
#[cfg(unix)]
#[test]
fn a_closed_standard_error_does_not_break_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut started = start(&path);
    started.answers(&path);
    // The read end is closed: every later log line fails with a broken pipe.
    drop(started.stderr.take());

    let exit = started.signalled("-TERM");
    assert_eq!(exit.code(), Some(0), "{exit}");
    Db::open(&path).unwrap().close().unwrap();
}

/// `--log-level` sets what is logged: at `debug` the transport's events of a call are in the log, which the
/// default level leaves out (the test above).
#[cfg(unix)]
#[test]
fn the_log_level_flag_sets_what_is_logged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut started = start_with(&path, &["--log-level", "debug"]);
    started.answers(&path);
    let exit = started.signalled("-TERM");
    let (log, stdout) = started.output();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("DEBUG"), "{log}");
    assert!(log.contains("stopped"), "{log}");
    assert_eq!(stdout, "");
}

/// SPEC §14 (ROADMAP 13.0.12): each size flag takes a plain count of bytes from 1 024 to its own largest value,
/// 1 073 741 824 for `--max-request-bytes` and 4 294 967 295 for `--max-response-bytes`. A value one outside either
/// end, or of any other form, is a usage error: exit status 2, a line that names the flag and its range, and
/// nothing opened.
#[test]
fn a_size_flag_outside_its_range_or_of_another_form_exits_with_two() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.persia");
    let db = db.to_str().unwrap();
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
            "4294967296",
            "0",
            "",
            "-1",
            "+1024",
            "17MiB",
            "17m",
            "1e6",
            "0x1000",
            "1_048_576",
            "16777216.0",
            "many",
        ];
        for value in outside.iter().chain(above) {
            let given = format!("{flag}={value}");
            let out = run(&["--db", db, &given]);
            assert_eq!(out.status.code(), Some(2), "{given}");
            assert_eq!(out.stdout, b"", "{given}");
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(stderr.contains(flag), "{given}: {stderr}");
            assert!(stderr.contains(range), "{given}: {stderr}");
        }
        // The flag with no value.
        let out = run(&["--db", db, flag]);
        assert_eq!(out.status.code(), Some(2), "{flag} alone");
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

/// SPEC §14 (ROADMAP 13.0.12): each load flag takes a plain count from 1 to its own largest value, 65 536 for
/// `--max-connections` and `--max-concurrent-requests` and 86 400 for `--request-timeout` and `--shutdown-timeout` (ROADMAP 13.0.10). A value one outside
/// either end, or of any other form, is a usage error: exit status 2, a line that names the flag and its range, and
/// nothing opened. Each end of a range is accepted by the parser's own tests (`src/limits.rs`).
#[test]
fn a_load_flag_outside_its_range_or_of_another_form_exits_with_two() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.persia");
    let db = db.to_str().unwrap();
    let flags = [
        (
            "--max-connections",
            "a count of connections from 1 to 65536",
            "65537",
        ),
        (
            "--max-concurrent-requests",
            "a count of calls from 1 to 65536",
            "65537",
        ),
        (
            "--request-timeout",
            "a count of seconds from 1 to 86400",
            "86401",
        ),
        (
            "--shutdown-timeout",
            "a count of seconds from 1 to 86400",
            "86401",
        ),
    ];
    for (flag, range, above) in flags {
        for value in [
            "0",
            above,
            "4294967296",
            "",
            "-1",
            "+1",
            "5m",
            "30s",
            "1e3",
            "0x10",
            "1_000",
            "1.0",
            "many",
        ] {
            let given = format!("{flag}={value}");
            let out = run(&["--db", db, &given]);
            assert_eq!(out.status.code(), Some(2), "{given}");
            assert_eq!(out.stdout, b"", "{given}");
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(stderr.contains(flag), "{given}: {stderr}");
            assert!(stderr.contains(range), "{given}: {stderr}");
        }
        // The flag with no value.
        let out = run(&["--db", db, flag]);
        assert_eq!(out.status.code(), Some(2), "{flag} alone");
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

/// What a started server answers a `Get` whose id is `id_len` bytes, in a collection it does not have, and a
/// `PutBlob` of `blob_len` bytes: the code, the `persia-error-code` and the message of each refusal, `None` for an
/// answer.
#[cfg(unix)]
fn probed(
    started: &Started,
    id_len: usize,
    blob_len: usize,
) -> [Option<(tonic::Code, String, String)>; 2] {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(started.addr);
    let refusal = |status: tonic::Status| {
        let name = status.metadata().get("persia-error-code").unwrap();
        let name = name.to_str().unwrap().to_owned();
        (status.code(), name, status.message().to_owned())
    };
    let get = runtime.block_on(client.get(proto::GetRequest {
        collection: "none".to_owned(),
        id: "i".repeat(id_len),
        min_seq: 0,
    }));
    let put_blob = runtime.block_on(client.put_blob(proto::PutBlobRequest {
        data: vec![7; blob_len],
        ..proto::PutBlobRequest::default()
    }));
    [get.err().map(refusal), put_blob.err().map(refusal)]
}

/// SPEC §14 (ROADMAP 13.0.12): the two size flags reach the server, at both ends of their ranges (1 073 741 824 is
/// the request limit's largest value, 4 294 967 295 the response limit's), and their defaults are 17 MiB and
/// 128 MiB. With `--max-request-bytes 1024` a request message of more than 1 024 bytes is refused for its size; with
/// `--max-response-bytes 1024` the blob cap is 1 008 bytes; with neither flag both requests are served.
#[cfg(unix)]
#[test]
fn the_size_flags_set_the_message_limits_and_default_to_17_and_128_mib() {
    let not_found = |refused: &Option<(tonic::Code, String, String)>| {
        let (code, name, _) = refused.as_ref().unwrap();
        assert_eq!(
            (*code, name.as_str()),
            (tonic::Code::NotFound, "PERSIA_NOT_FOUND")
        );
    };
    let limit = |refused: &Option<(tonic::Code, String, String)>, message: &str| {
        let (code, name, said) = refused.as_ref().unwrap();
        assert_eq!(
            (*code, name.as_str()),
            (tonic::Code::ResourceExhausted, "PERSIA_LIMIT")
        );
        assert_eq!(said, message);
    };
    let stopped = |mut started: Started| {
        let exit = started.signalled("-TERM");
        let (log, _) = started.output();
        assert_eq!(exit.code(), Some(0), "{log}");
    };
    let dir = tempfile::tempdir().unwrap();

    // The smallest request limit and the largest response limit.
    let path = dir.path().join("request.persia");
    let flags = [
        "--max-request-bytes",
        "1024",
        "--max-response-bytes",
        "4294967295",
    ];
    let started = start_with(&path, &flags);
    started.answers(&path);
    // A `GetRequest` of the collection `none` is its id and nine bytes: 1 024 bytes, then 1 025.
    let [get, put_blob] = probed(&started, 1_015, 1_009);
    not_found(&get);
    assert_eq!(
        put_blob, None,
        "a blob of 1 009 bytes, in a message of 1 012"
    );
    let [get, put_blob] = probed(&started, 1_016, 1_022);
    for refused in [&get, &put_blob] {
        limit(
            refused,
            "a request message longer than 1024 bytes: the server reads at most that (--max-request-bytes)",
        );
    }
    stopped(started);

    // The largest request limit and the smallest response limit: a blob cap of 1 008 bytes.
    let path = dir.path().join("response.persia");
    let flags = [
        "--max-request-bytes",
        "1073741824",
        "--max-response-bytes",
        "1024",
    ];
    let started = start_with(&path, &flags);
    let [get, put_blob] = probed(&started, 1_016, 1_008);
    not_found(&get);
    assert_eq!(put_blob, None, "a blob of the cap");
    let [_, put_blob] = probed(&started, 1, 1_009);
    limit(
        &put_blob,
        "blob data of 1009 bytes: a PutBlob message carries at most 1008 (16 bytes under \
         --max-response-bytes)",
    );
    stopped(started);

    // Neither flag: both are served, and the limits are the defaults, 17 825 792 and 134 217 728 bytes. A blob of
    // 16 MiB is within the cap only with a response limit of at least 16 MiB and 16 bytes, and a message that
    // holds it only with a request limit above it.
    let path = dir.path().join("default.persia");
    let started = start(&path);
    let [get, put_blob] = probed(&started, 1_016, 16_777_216);
    not_found(&get);
    assert_eq!(put_blob, None, "a blob of 16 MiB at the defaults");
    let [_, put_blob] = probed(&started, 1, 16_777_217);
    limit(
        &put_blob,
        "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
    );
    stopped(started);
}

/// SPEC §12.3, §14 (ROADMAP 13.0.11): with `--tls-cert` and `--tls-key` the binary serves TLS only. A client that
/// trusts the certificate's CA is answered, a cleartext client is not, and the stop is the same. The files are the
/// TEST certificate and key of `tests/fixtures/tls`.
#[cfg(unix)]
#[test]
fn the_tls_flags_make_the_port_serve_tls_only() {
    use support::tls;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let flags = [
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
    ];
    let mut started = start_with(&path, &flags);
    {
        let runtime = support::Runtime::new();
        let mut client = tls::client(&runtime, started.addr);
        let stats = runtime
            .block_on(client.stats(proto::StatsRequest {}))
            .unwrap()
            .into_inner();
        assert!(stats.block_cache.is_some());
        // Cleartext: the connection fails, or the call on it does.
        if let Ok(mut cleartext) = runtime.connect(started.addr) {
            let refused = runtime.block_on(cleartext.stats(proto::StatsRequest {}));
            assert!(refused.is_err(), "a cleartext call was served: {refused:?}");
        }
    }
    let exit = started.signalled("-TERM");
    let (log, _) = started.output();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("stopped"), "{log}");
    // SPEC §12.3: a handshake that fails is logged at `debug` and no higher, and this log is at `info`: the
    // cleartext client's failed handshake is not in it.
    assert!(!log.contains("handshake"), "{log}");
}

/// SPEC §12.3: a handshake that fails is logged at `debug`, with the library's reason.
#[cfg(unix)]
#[test]
fn a_failed_handshake_is_logged_at_debug() {
    use std::io::Write as _;
    use support::tls;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let flags = [
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
        "--log-level",
        "debug",
    ];
    let mut started = start_with(&path, &flags);
    {
        // Cleartext to the TLS port: the server reads no handshake in it, and closes.
        let mut stream = std::net::TcpStream::connect(started.addr).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream
            .write_all(b"GET /livez HTTP/1.1\r\nhost: persia\r\n\r\n")
            .unwrap();
        let mut answer = Vec::new();
        // The end of the connection, in order or not: the server has given up on the handshake by then.
        let _ = stream.read_to_end(&mut answer);
        assert!(!answer.starts_with(b"HTTP/"), "{answer:?}");
    }
    let exit = started.signalled("-TERM");
    let (log, _) = started.output();
    assert_eq!(exit.code(), Some(0), "{log}");
    let line = log
        .lines()
        .find(|line| line.contains("a TLS handshake failed"))
        .unwrap_or_else(|| panic!("no line for the failed handshake:\n{log}"));
    assert!(line.contains("DEBUG"), "{line}");
}

/// SPEC §12.3, §14: a TLS file the server cannot read, or that breaks its rule, ends the start with exit status 1
/// and one line that names the flag and the path, and nothing of what the file holds. The files are read before
/// the database is opened, so no database is created.
#[test]
fn a_tls_file_the_server_refuses_exits_with_one_and_creates_no_database() {
    use support::tls;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let other_key = tls::fixture_path(tls::CLIENT.1);
    let missing = dir.path().join("missing.pem");
    let (cert, key, other_key, missing) = (
        cert.to_str().unwrap(),
        key.to_str().unwrap(),
        other_key.to_str().unwrap(),
        missing.to_str().unwrap(),
    );
    // What the private key file holds, which no message may quote: its base64 lines.
    let secret: Vec<String> = std::fs::read_to_string(key)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with("-----"))
        .map(str::to_owned)
        .collect();
    assert_ne!(secret, Vec::<String>::new());
    for (cert_flag, key_flag, starts) in [
        (
            missing,
            key,
            format!("persia-server: --tls-cert {missing}: "),
        ),
        (
            cert,
            missing,
            format!("persia-server: --tls-key {missing}: "),
        ),
        // A key where the certificate should be, and the reverse.
        (
            key,
            key,
            format!("persia-server: --tls-cert {key}: the certificate chain holds no certificate"),
        ),
        (
            cert,
            cert,
            format!("persia-server: --tls-key {cert}: the private key holds no private key"),
        ),
        // A key that is not the certificate's.
        (
            cert,
            other_key,
            format!("persia-server: --tls-cert {cert} and --tls-key {other_key}: "),
        ),
    ] {
        let out = run(&[
            "--db",
            path.to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--tls-cert",
            cert_flag,
            "--tls-key",
            key_flag,
        ]);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{stderr}");
        assert!(stderr.starts_with(&starts), "{stderr}\nexpected: {starts}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        for line in &secret {
            assert!(!stderr.contains(line.as_str()), "{stderr}");
        }
        assert_eq!(out.stdout, b"");
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

/// A key file in `dir` that holds the entry of the TEST key, a comment and an empty line.
#[cfg(unix)] // Every test with a key file ends its server by a signal.
fn test_key_file(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("test-api-keys");
    let text = format!(
        "# TEST: the digest of a key of the tests, a credential of nothing\n\n{}\n",
        support::TEST_KEY_ENTRY
    );
    std::fs::write(&path, text).unwrap();
    path
}

/// The status line's code of `GET path` over HTTP/1.1 with these headers, on a connection of its own.
#[cfg(unix)] // As `test_key_file`.
fn http1_get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> u16 {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    let mut request = format!("GET {path} HTTP/1.1\r\nhost: persia\r\nconnection: close\r\n");
    for (name, value) in headers {
        write!(request, "{name}: {value}\r\n").unwrap();
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.strip_prefix("HTTP/1.1 ").unwrap();
    status.split(' ').next().unwrap().parse().unwrap()
}

/// SPEC §12.3, §14 (ROADMAP 13.0.11): with `--api-keys-file` the binary asks every call for a key whose digest the
/// file holds. The file is what an operator writes: the output of `sha256sum`, a comment, an empty line. A call
/// with the key is served, one without and one with another key are refused, a health check needs none, and the
/// start says how many keys it read. On loopback no warning is logged.
#[cfg(unix)]
#[test]
fn the_api_keys_file_flag_asks_every_call_for_a_key() {
    use support::{TEST_KEY, UNKNOWN_TEST_KEY, with_key};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let keys = test_key_file(dir.path());
    let mut started = start_with(&path, &["--api-keys-file", keys.to_str().unwrap()]);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(started.addr);
        let stats = runtime
            .within(
                LIMIT,
                client.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
            )
            .unwrap()
            .into_inner();
        assert!(stats.block_cache.is_some());
        for refused in [
            tonic::Request::new(proto::StatsRequest {}),
            with_key(proto::StatsRequest {}, UNKNOWN_TEST_KEY),
        ] {
            let refused = runtime.within(LIMIT, client.stats(refused)).unwrap_err();
            assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused}");
            assert_eq!(
                refused.metadata().get("persia-error-code").unwrap(),
                "PERSIA_UNAUTHENTICATED"
            );
        }
    }
    assert_eq!(http1_get(started.addr, "/livez", &[]), 200);
    assert_eq!(http1_get(started.addr, "/readyz", &[]), 200);
    let exit = started.signalled("-TERM");
    let (log, _) = started.output();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("stopped"), "{log}");
    assert!(!log.contains("WARN"), "{log}");
}

/// What the start logs before its "listening on" line is not kept by [`start_with`], so the tests of those lines
/// run the binary to its end: started, stopped by SIGTERM once it listens, and its whole standard error returned
/// with its exit status.
#[cfg(unix)]
fn started_and_stopped(listen: &str, db: &Path, flags: &[&str]) -> (Option<i32>, String) {
    let mut child = server()
        .args(["--db", db.to_str().unwrap(), "--listen", listen])
        .args(flags)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let pid = child.id().to_string();
    let (done, whole) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut log = String::new();
        let mut told = false;
        loop {
            let mut line = String::new();
            if !matches!(stderr.read_line(&mut line), Ok(read) if read > 0) {
                return done.send(log);
            }
            if !told && line.contains("listening on ") {
                told = true;
                let sent = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
                assert!(sent.success());
            }
            log.push_str(&line);
        }
    });
    let Ok(log) = whole.recv_timeout(LIMIT) else {
        child.kill().unwrap();
        child.wait().unwrap();
        panic!("the server did not end");
    };
    (ended(&mut child).code(), log)
}

/// An address that is not loopback by the listen rule and that no other machine can reach: `127.0.0.1` mapped into
/// IPv6 (SPEC §12.3). The tests that start a server beyond loopback bind this one, so no test opens a port to the
/// network.
#[cfg(unix)]
const MAPPED_LOOPBACK: &str = "[::ffff:127.0.0.1]:0";

/// SPEC §12.3, §14 (ROADMAP 13.0.11; ADR-0080 item 7), the listen rule: on an address that is not loopback the
/// server does not start with no authentication. The refusal is a usage error: exit status 2, one line that names
/// the address and the two flags, nothing bound and no database created. TLS alone authenticates no client, so it
/// does not satisfy the rule.
#[test]
fn an_address_beyond_loopback_with_no_authentication_exits_with_two() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key) = (
        support::tls::fixture_path(support::tls::SERVER.0),
        support::tls::fixture_path(support::tls::SERVER.1),
    );
    let tls = [
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
    ];
    let (no_cert, no_key) = (
        dir.path().join("no-cert.pem"),
        dir.path().join("no-key.pem"),
    );
    let no_files = [
        "--tls-cert",
        no_cert.to_str().unwrap(),
        "--tls-key",
        no_key.to_str().unwrap(),
    ];
    for listen in [
        "0.0.0.0:0",
        "[::]:0",
        "192.0.2.1:7878",
        "[::ffff:127.0.0.1]:0",
    ] {
        // The rule is checked before any file of a flag is read: TLS files that do not exist change nothing.
        for flags in [&[][..], &tls[..], &no_files[..]] {
            let mut args = vec!["--db", path.to_str().unwrap(), "--listen", listen];
            args.extend_from_slice(flags);
            let out = run(&args);
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert_eq!(out.status.code(), Some(2), "{listen}: {stderr}");
            assert_eq!(out.stdout, b"", "{listen}");
            assert_eq!(
                stderr,
                format!(
                    "persia-server: --listen {listen} is not a loopback address and the server would \
                     authenticate no call: give --api-keys-file or --tls-client-ca, or \
                     --allow-unauthenticated to serve everyone who reaches the address\n"
                ),
                "{listen}"
            );
        }
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

/// SPEC §12.3: beyond loopback the server starts with a key file, or with `--allow-unauthenticated`, and each
/// start says what it leaves open, as a warning: keys without TLS travel in cleartext; the flag that waives
/// authentication lets whoever reaches the address call everything. Keys with TLS warn of nothing.
#[cfg(unix)]
#[test]
fn a_start_beyond_loopback_warns_of_what_it_leaves_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let keys = test_key_file(dir.path());
    let keys = ["--api-keys-file", keys.to_str().unwrap()];
    let (cert, key) = (
        support::tls::fixture_path(support::tls::SERVER.0),
        support::tls::fixture_path(support::tls::SERVER.1),
    );
    let tls = [
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
    ];
    let warnings = |log: &str| -> Vec<String> {
        log.lines()
            .filter(|line| line.contains("WARN"))
            .map(str::to_owned)
            .collect()
    };

    let (exit, log) = started_and_stopped(MAPPED_LOOPBACK, &path, &["--allow-unauthenticated"]);
    assert_eq!(exit, Some(0), "{log}");
    let warned = warnings(&log);
    assert_eq!(warned.len(), 1, "{log}");
    assert!(
        warned[0].contains(
            "--allow-unauthenticated: the server authenticates no call, and whoever reaches \
             [::ffff:127.0.0.1]:0 may call everything"
        ),
        "{log}"
    );

    let (exit, log) = started_and_stopped(MAPPED_LOOPBACK, &path, &keys);
    assert_eq!(exit, Some(0), "{log}");
    let warned = warnings(&log);
    assert_eq!(warned.len(), 1, "{log}");
    assert!(
        warned[0].contains(
            "--listen [::ffff:127.0.0.1]:0 is not a loopback address and the server has no TLS: the API \
             keys travel in cleartext"
        ),
        "{log}"
    );
    assert!(
        log.contains("authentication: every call needs an API key (1 in --api-keys-file)"),
        "{log}"
    );

    let both: Vec<&str> = keys.iter().chain(&tls).copied().collect();
    let (exit, log) = started_and_stopped(MAPPED_LOOPBACK, &path, &both);
    assert_eq!(exit, Some(0), "{log}");
    assert_eq!(warnings(&log), Vec::<String>::new(), "{log}");
    assert!(log.contains("TLS: the port serves TLS only"), "{log}");

    // On loopback the flag that waives authentication waives nothing, and warns of nothing; and keys without TLS
    // cross no network there.
    for flags in [&["--allow-unauthenticated"][..], &keys] {
        let (exit, log) = started_and_stopped("127.0.0.1:0", &path, flags);
        assert_eq!(exit, Some(0), "{log}");
        assert_eq!(warnings(&log), Vec::<String>::new(), "{flags:?}: {log}");
    }
}

/// SPEC §12.3, §14: a key file the server cannot read, or that breaks its rule, ends the start with exit status 1
/// and one line that names the flag, the path and, for a line, its number: never what the file holds, since a line
/// that is no entry may be a key written there by mistake. The file is read before the database is opened, so no
/// database is created.
#[test]
fn a_key_file_the_server_refuses_exits_with_one_and_creates_no_database() {
    use support::{TEST_KEY, TEST_KEY_ENTRY};
    let dir = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("app.persia");
    let file = dir.path().join("test-api-keys");
    let name = file.to_str().unwrap();
    let cases: [(Option<String>, String); 6] = [
        (None, format!("persia-server: --api-keys-file {name}: ")),
        (
            Some(String::new()),
            format!("persia-server: --api-keys-file {name}: holds no key\n"),
        ),
        (
            Some("# no entry\n\n".to_owned()),
            format!("persia-server: --api-keys-file {name}: holds no key\n"),
        ),
        // The key itself where its digest should be.
        (
            Some(format!("{TEST_KEY_ENTRY}\n{TEST_KEY}\n")),
            format!("persia-server: --api-keys-file {name}: line 2 is not an entry"),
        ),
        (
            Some(format!("# keys\n{}\n", TEST_KEY_ENTRY.to_uppercase())),
            format!("persia-server: --api-keys-file {name}: line 2 is not an entry"),
        ),
        (
            Some(format!("{TEST_KEY_ENTRY}\n").repeat(1025)),
            format!("persia-server: --api-keys-file {name}: holds more than 1024 keys\n"),
        ),
    ];
    for (text, starts) in &cases {
        match text {
            Some(text) => std::fs::write(&file, text).unwrap(),
            None => assert!(!file.exists()),
        }
        let out = run(&[
            "--db",
            path.to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--api-keys-file",
            name,
        ]);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{stderr}");
        assert_eq!(out.stdout, b"", "{stderr}");
        assert!(stderr.starts_with(starts.as_str()), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        let hex = TEST_KEY_ENTRY.strip_prefix("sha256:").unwrap();
        for held in [TEST_KEY, hex, &hex.to_uppercase()] {
            assert!(!stderr.contains(held), "{stderr}");
        }
    }
    assert_eq!(entries(data.path()), Vec::<String>::new(), "nothing opened");
}

/// SPEC §12.3, §17: a key is in no line of the log, at any level. A server at `--log-level trace`, where the
/// transport logs what it reads, serves calls with a key, refuses a call with another key, and answers HTTP/1.1
/// requests that carry a key; its whole log holds neither key, and not the digest of the file either.
#[cfg(unix)]
#[test]
fn a_key_is_in_no_line_of_the_log_at_trace() {
    use support::{TEST_KEY, TEST_KEY_ENTRY, UNKNOWN_TEST_KEY, with_key};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let keys = test_key_file(dir.path());
    let flags = [
        "--api-keys-file",
        keys.to_str().unwrap(),
        "--log-level",
        "trace",
    ];
    let mut started = start_with(&path, &flags);
    // Read while the server runs: at `trace` the log is longer than a pipe holds, and a server whose standard
    // error nobody reads waits in its next line.
    let mut stderr = started.stderr.take().unwrap();
    let reading = std::thread::spawn(move || {
        let mut log = String::new();
        stderr.read_to_string(&mut log).map(|_| log)
    });
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(started.addr);
        runtime
            .within(
                LIMIT,
                client.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
            )
            .unwrap();
        runtime
            .within(
                LIMIT,
                client.commit(with_key(proto::CommitRequest {}, TEST_KEY)),
            )
            .unwrap();
        let request = with_key(proto::StatsRequest {}, UNKNOWN_TEST_KEY);
        let refused = runtime.within(LIMIT, client.stats(request)).unwrap_err();
        assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused}");
        // A failed embedded call, whose error is logged: its message has nothing of the key either.
        let request = proto::GetRequest {
            collection: "no-such-collection".to_owned(),
            ..proto::GetRequest::default()
        };
        let failed = runtime.within(LIMIT, client.get(with_key(request, TEST_KEY)));
        assert!(failed.is_err(), "{failed:?}");
    }
    let bearer = format!("Bearer {TEST_KEY}");
    let authorization = [("authorization", bearer.as_str())];
    assert_eq!(http1_get(started.addr, "/livez", &authorization), 200);
    let call = "/persia.v1.PersiaService/Stats";
    assert_eq!(http1_get(started.addr, call, &authorization), 505);
    let exit = started.signalled("-TERM");
    let log = reading.join().unwrap().unwrap();
    assert_eq!(exit.code(), Some(0), "{log}");
    // The log is the one the test means: at `trace`, with the calls and the refusal in it.
    assert!(log.contains("TRACE"), "{log}");
    assert!(log.contains("refused: not authenticated"), "{log}");
    assert!(log.contains("an unknown key"), "{log}");
    let hex = TEST_KEY_ENTRY.strip_prefix("sha256:").unwrap();
    for held in [
        TEST_KEY,
        UNKNOWN_TEST_KEY,
        "TEST-KEY",
        "not-a-credential",
        hex,
    ] {
        let lines: Vec<&str> = log.lines().filter(|line| line.contains(held)).collect();
        assert_eq!(lines, Vec::<&str>::new(), "{held} is in the log");
    }
}

/// SPEC §12.3 "Client certificates", §14 (ROADMAP 13.0.11): with `--tls-client-ca` beside the two TLS flags the
/// binary asks every call for a client certificate of those CAs. A client that presents the TEST client's
/// certificate is served, one that presents none is refused, and the start says what it asks for. The CA file alone
/// satisfies the listen rule, with no warning: the address here is not loopback by that rule.
#[cfg(unix)]
#[test]
fn the_tls_client_ca_flag_asks_every_call_for_a_client_certificate() {
    use support::tls;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key, ca) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
        tls::fixture_path(tls::CA),
    );
    let flags = [
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
        "--tls-client-ca",
        ca.to_str().unwrap(),
    ];
    let mut started = start_with(&path, &flags);
    {
        let runtime = support::Runtime::new();
        let channel = tls::channel(&runtime, started.addr, Some(tls::CLIENT)).unwrap();
        let mut certified = support::Client::new(channel);
        let stats = runtime
            .within(LIMIT, certified.stats(proto::StatsRequest {}))
            .unwrap()
            .into_inner();
        assert!(stats.block_cache.is_some());
        let mut bare = tls::client(&runtime, started.addr);
        let refused = runtime
            .within(LIMIT, bare.stats(proto::StatsRequest {}))
            .unwrap_err();
        assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused}");
        assert_eq!(
            refused.metadata().get("persia-error-code").unwrap(),
            "PERSIA_UNAUTHENTICATED"
        );
    }
    let exit = started.signalled("-TERM");
    let (log, _) = started.output();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("stopped"), "{log}");

    let (exit, log) = started_and_stopped(MAPPED_LOOPBACK, &path, &flags);
    assert_eq!(exit, Some(0), "{log}");
    assert!(!log.contains("WARN"), "{log}");
    assert!(
        log.contains(
            "authentication: every call needs a client certificate of the CAs in --tls-client-ca"
        ),
        "{log}"
    );
}

/// SPEC §12.3, §14: a client CA file the server cannot read, or that holds no certificate, ends the start with exit
/// status 1 and one line that names the flag and the path. No database is created.
#[test]
fn a_client_ca_file_the_server_refuses_exits_with_one_and_creates_no_database() {
    use support::tls;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let (cert, key) = (cert.to_str().unwrap(), key.to_str().unwrap());
    let missing = dir.path().join("missing.pem");
    let missing = missing.to_str().unwrap();
    for (ca, starts) in [
        (
            missing,
            format!("persia-server: --tls-client-ca {missing}: "),
        ),
        // A private key where the CA certificates should be.
        (
            key,
            format!(
                "persia-server: --tls-client-ca {key}: the client CA file holds no certificate\n"
            ),
        ),
    ] {
        let out = run(&[
            "--db",
            path.to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--tls-cert",
            cert,
            "--tls-key",
            key,
            "--tls-client-ca",
            ca,
        ]);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{stderr}");
        assert!(stderr.starts_with(&starts), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
    }
    assert_eq!(entries(dir.path()), Vec::<String>::new(), "nothing opened");
}

/// SPEC §12.3 (found by the security review of part 40): the log holds no record of the TLS library's own, at any
/// level. rustls logs with the `log` crate, at `warn` what a peer sent before it authenticated anything (an alert,
/// a server name that is not one, with the peer's bytes), and the server does not bridge those records into its
/// log: a peer with no credentials makes a server at the default level log nothing, and at `trace` the failed
/// handshake is the server's own line. A call with a key over TLS leaves no key in either log.
#[cfg(unix)]
#[test]
fn the_tls_librarys_own_records_are_in_no_log() {
    use std::io::Write as _;
    use support::{TEST_KEY, tls, with_key};
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let keys = test_key_file(dir.path());
    for level in ["info", "trace"] {
        let path = dir.path().join(format!("{level}.persia"));
        let flags = [
            "--tls-cert",
            cert.to_str().unwrap(),
            "--tls-key",
            key.to_str().unwrap(),
            "--api-keys-file",
            keys.to_str().unwrap(),
            "--log-level",
            level,
        ];
        let mut started = start_with(&path, &flags);
        // Read while the server runs: at `trace` the log is longer than a pipe holds.
        let mut stderr = started.stderr.take().unwrap();
        let reading = std::thread::spawn(move || {
            let mut log = String::new();
            stderr.read_to_string(&mut log).map(|_| log)
        });
        {
            // One TLS record before any handshake: an alert of level `warning` (`bad_certificate`), which rustls
            // logs at `warn`. Then the end of the stream: the handshake fails, and the server closes.
            let mut stream = std::net::TcpStream::connect(started.addr).unwrap();
            stream.set_read_timeout(Some(LIMIT)).unwrap();
            stream
                .write_all(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x01, 0x2a])
                .unwrap();
            stream.shutdown(std::net::Shutdown::Write).unwrap();
            let mut answer = Vec::new();
            let _ = stream.read_to_end(&mut answer);
        }
        {
            let runtime = support::Runtime::new();
            let mut client = tls::client(&runtime, started.addr);
            let request = with_key(proto::StatsRequest {}, TEST_KEY);
            runtime.within(LIMIT, client.stats(request)).unwrap();
        }
        let exit = started.signalled("-TERM");
        let log = reading.join().unwrap().unwrap();
        assert_eq!(exit.code(), Some(0), "{level}: {log}");
        for held in ["rustls", "alert", TEST_KEY] {
            let lines: Vec<&str> = log.lines().filter(|line| line.contains(held)).collect();
            assert_eq!(lines, Vec::<&str>::new(), "{level}: {held} is in the log");
        }
        if level == "info" {
            // What a peer with no credentials sent is in no line: every line is the server's own, at `info`.
            let above: Vec<&str> = log
                .lines()
                .filter(|line| !line.contains(" INFO "))
                .collect();
            assert_eq!(above, Vec::<&str>::new(), "{level}");
        } else {
            // The log is the one the test means: the failed handshake is there, as the server's line.
            let line = log
                .lines()
                .find(|line| line.contains("a TLS handshake failed"))
                .unwrap_or_else(|| panic!("no line for the failed handshake:\n{log}"));
            assert!(line.contains("DEBUG persia_server::"), "{line}");
            assert!(log.contains("TRACE"), "{log}");
        }
    }
}
