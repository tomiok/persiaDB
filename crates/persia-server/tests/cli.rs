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
    let mut child = server()
        .args(["--db", db.to_str().unwrap(), "--listen", "127.0.0.1:0"])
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
            let _ = signal;
            started.child.kill().unwrap();
            started.child.wait().unwrap();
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
