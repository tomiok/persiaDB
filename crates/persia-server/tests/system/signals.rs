//! Signals at another moment than a quiet server (SPEC §14).

use std::io::{Read as _, Write as _};

use super::*;

/// A second signal ends the wait of a stop, and the signals after it change nothing (SPEC §14; ROADMAP 13.0.10).
/// A peer that never acknowledges the shutdown holds the stop, up to a bound of 30 seconds here, so that a second
/// signal that a slow machine delivers late still finds the stop waiting: the second signal passes that bound at
/// once, so the server closes its database and exits 0 with the peer still connected, and its
/// log names the second signal and not the bound. The process is never ended by a signal in the middle of its
/// stop: the exit status and the reopened file are what fail then.
#[test]
fn a_second_signal_ends_the_wait_and_more_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut command = command(&path);
    command.args(["--shutdown-timeout", "30"]);
    let mut server = Server::launch(command).unwrap_or_else(|(exit, log)| {
        panic!("signals: the server ended ({exit}) before it listened:\n{log}")
    });
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        runtime
            .within(LIMIT, client.create_collection(named("kept")))
            .unwrap();
    }
    // The connection is accepted before the signal: the peer opens HTTP/2 (the preface and an empty SETTINGS
    // frame) and reads the transport's settings frame (a 9-byte header first), then says nothing more, so it never
    // acknowledges the shutdown and holds the stop. A peer that sent nothing would be dropped at the stop, and a
    // connection still in the listen backlog would be reset by it: neither holds anything.
    let mut silent = std::net::TcpStream::connect(server.addr).unwrap();
    silent.set_read_timeout(Some(LIMIT)).unwrap();
    silent.write_all(stop::PREFACE).unwrap();
    silent
        .write_all(&stop::frame(stop::SETTINGS, 0, 0, &[]))
        .unwrap();
    silent.read_exact(&mut [0; 9]).unwrap();
    server.signal("-TERM");
    let started = Instant::now();
    while !server.log().contains("SIGTERM") {
        assert!(
            started.elapsed() < LIMIT,
            "the signal was not seen: {}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    // Still in its stop: the peer holds it. One-sided: a stop that had ended by itself would pass the rest too,
    // but for its log, which would not name a second signal.
    assert!(server.is_running(), "{}", server.log());
    // The second signal, of the other kind, and two more that find a stop already hurried.
    for signal in ["-INT", "-TERM", "-INT"] {
        server.signal(signal);
    }
    let exit = server.exit();
    let log = server.log();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("stopping: a second signal"), "{log}");
    assert!(log.contains("stopped"), "{log}");
    // The peer never freed the stop, and the bound did not end it either: the second signal did.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{log}");
    assert!(!log.contains("panicked"), "{log}");
    assert_eq!(on_disk(&path).collection_names().unwrap(), ["kept"]);
    drop(silent);
}
