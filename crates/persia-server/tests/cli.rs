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
