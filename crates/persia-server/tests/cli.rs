//! The binary as a process (SPEC §14): its version line (ROADMAP 10.5.3), its usage errors, its exit statuses, and
//! a start, one call and a stop.

#![allow(missing_docs, clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

mod support;

use std::io::{BufRead as _, BufReader, Read as _};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

use persia::{Db, ErrorCode, OpenOptions};
use persia_proto::v1 as proto;

fn server() -> Command {
    Command::new(env!("CARGO_BIN_EXE_persia-server"))
}

fn run(args: &[&str]) -> Output {
    exited(server().args(args))
}

/// The output of a run that must end by itself. A server that wrongly starts to serve would never exit, so the wait
/// is bounded: the process is killed after a minute and the test fails. The poll only bounds a failure; a passing
/// run ends as soon as the process does.
fn exited(command: &mut Command) -> Output {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > std::time::Duration::from_secs(60) {
            child.kill().unwrap();
            let out = child.wait_with_output().unwrap();
            panic!(
                "the server did not exit: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    child.wait_with_output().unwrap()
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

/// A started server: its process, and the address its "listening on" line names.
struct Started {
    child: Child,
    stderr: BufReader<std::process::ChildStderr>,
    addr: SocketAddr,
}

fn start(db: &Path) -> Started {
    let mut child = server()
        .args(["--db", db.to_str().unwrap(), "--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut seen = String::new();
    let addr = loop {
        let mut line = String::new();
        if stderr.read_line(&mut line).unwrap() == 0 {
            let exit = child.wait().unwrap();
            panic!("the server ended ({exit}) before it listened:\n{seen}");
        }
        if let Some((_, addr)) = line.trim_end().split_once("listening on ") {
            break addr.parse().unwrap();
        }
        seen.push_str(&line);
    };
    Started {
        child,
        stderr,
        addr,
    }
}

/// A missing database is created, a call is answered, and SIGTERM stops the server cleanly: status 0, the final
/// commit made, the lock released.
#[test]
fn starts_answers_and_stops_on_sigterm() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("app.persia");
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let mut started = start(&path);
    assert!(path.is_file(), "the open created the database");

    let runtime = support::Runtime::new();
    let mut client = runtime.client(started.addr);
    let stats = runtime
        .block_on(client.stats(proto::StatsRequest {}))
        .unwrap()
        .into_inner();
    assert_eq!(
        stats.manifest_seq,
        OpenOptions::new()
            .read_only(true)
            .open(&path)
            .unwrap()
            .committed_seq()
            .unwrap()
    );
    assert!(stats.block_cache.is_some());
    assert_eq!(
        Db::open(&path).unwrap_err().code(),
        ErrorCode::Conflict,
        "the server is the writer"
    );
    // Every connection is closed before the stop, which waits for them.
    drop(client);
    drop(runtime);

    if cfg!(unix) {
        let pid = started.child.id().to_string();
        let killed = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
        assert!(killed.success());
        let exit = started.child.wait().unwrap();
        let mut log = String::new();
        started.stderr.read_to_string(&mut log).unwrap();
        assert_eq!(exit.code(), Some(0), "{log}");
        assert!(log.contains("stopped"), "{log}");
    } else {
        // No SIGTERM to send: the process is ended, and the next open recovers what it left.
        started.child.kill().unwrap();
        started.child.wait().unwrap();
    }
    let mut stdout = String::new();
    started
        .child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert_eq!(stdout, "", "the log goes to standard error");
    Db::open(&path).unwrap().close().unwrap();
}
