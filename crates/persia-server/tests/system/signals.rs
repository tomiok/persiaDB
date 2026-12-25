//! Signals at another moment than a quiet server (SPEC §14).

use std::io::Read as _;

use super::*;

/// More signals while the stop waits change nothing: the process is not ended in the middle of its stop, and
/// exits 0 once the stop is free to end. A connection that never sent a byte holds the stop meanwhile, up to the
/// bound (SPEC §14; ROADMAP 13.0.20), which keeps the server in its stop long enough to be signalled: the test
/// frees it within milliseconds.
#[test]
fn more_signals_do_not_cut_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = Server::start(&path, "signals");
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        runtime
            .within(LIMIT, client.create_collection(named("kept")))
            .unwrap();
    }
    // The connection is accepted before the signal: the transport sends its settings frame (a 9-byte header first)
    // before it reads anything, so a peer that sent nothing can read it. A connection still in the listen backlog
    // would be reset by the stop and hold nothing.
    let mut silent = std::net::TcpStream::connect(server.addr).unwrap();
    silent.set_read_timeout(Some(LIMIT)).unwrap();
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
    for signal in ["-TERM", "-INT", "-TERM"] {
        server.signal(signal);
    }
    // Still in its stop: the connection holds it. One-sided: a signal sent and not yet handled passes this too; the
    // exit status below is what fails when a signal ends the process.
    assert!(server.is_running(), "{}", server.log());
    drop(silent);
    let exit = server.exit();
    let log = server.log();
    assert_eq!(exit.code(), Some(0), "{log}");
    assert!(log.contains("stopped"), "{log}");
    // The dropped peer freed the stop. A stop that it did not free would exit 0 as well, at the bound.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{log}");
    assert_eq!(on_disk(&path).collection_names().unwrap(), ["kept"]);
}
