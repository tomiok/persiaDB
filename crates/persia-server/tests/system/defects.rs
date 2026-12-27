//! The defects the scenarios found and this crate has not fixed yet, each as the test that fails until it is. They
//! are ignored, each with its ROADMAP leaf; `cargo test -p persia-server --test system defects:: -- --ignored` runs
//! them.

use std::os::unix::process::ExitStatusExt as _;

use super::*;

/// SPEC §14, "It stops on SIGINT or SIGTERM": a SIGTERM that arrives while the handlers are being installed is
/// lost. The process neither ends by the signal nor stops, and serves until a second signal. About one start in a
/// thousand when the signal lands evenly in the first 8 ms: 600 rounds failed in 5 of 12 runs. A failure is "the
/// server did not exit", with a log of one line, "listening on".
#[test]
#[ignore = "ROADMAP 13.0.25: a SIGTERM during the registration of the handlers is lost"]
fn sigterm_while_the_server_starts_ends_it_or_stops_it() {
    let rounds = count("PERSIA_SYSTEM_START_ROUNDS", 600);
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let (mut ended_by_signal, mut stopped) = (0, 0);
    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x57A7_0000 | round);
        // Half of the rounds find the database of the round before, half create one.
        let path = dir.path().join(format!("{}.persia", round / 2));
        let existed = path.exists();
        let (mut starting, _listening) = Process::spawn(command(&path));
        std::thread::sleep(Duration::from_micros(rng.below(8_000)));
        starting.signal("-TERM");
        let exit = starting.exit();
        let log = starting.log();
        match (exit.code(), exit.signal()) {
            (Some(0), _) => {
                stopped += 1;
                assert!(log.contains("stopped"), "{context}: {log}");
                assert!(
                    path.is_file(),
                    "{context}: a clean stop of a server that opened nothing"
                );
            }
            (None, Some(15)) => {
                ended_by_signal += 1;
                assert_eq!(log, "", "{context}: the signal came before the handlers");
                assert_eq!(
                    path.exists(),
                    existed,
                    "{context}: the open had not started"
                );
            }
            _ => panic!("{context}: {exit}: {log}"),
        }
        if path.exists() {
            verify(&path, &context);
            let db = Db::open(&path).unwrap_or_else(|err| panic!("{context}: {err}"));
            assert_eq!(
                db.collection_names().unwrap(),
                Vec::<String>::new(),
                "{context}"
            );
            db.close().unwrap();
        }
    }
    println!(
        "start: seed {seed}, {rounds} rounds, {ended_by_signal} ended by the signal, {stopped} stopped"
    );
}

/// The processor time the process has used, in clock ticks (100 a second on Linux).
fn cpu_ticks(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    // After the command's name, which may hold spaces: the state is field 3, utime 14, stime 15.
    let fields = stat.rsplit_once(") ").unwrap().1.split(' ');
    fields
        .skip(11)
        .take(2)
        .map(|ticks| ticks.parse::<u64>().unwrap())
        .sum()
}

/// A server with more pending connections than file descriptors retries the failed accept (`EMFILE`) with no pause
/// (tonic's accept loop), which takes a whole core until a descriptor is free: about 100 ticks in the second
/// measured here, against 0 for an idle server.
#[test]
#[ignore = "ROADMAP 13.0.24: the accept loop spins while the process is out of file descriptors"]
fn a_server_out_of_file_descriptors_does_not_spin() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::launch(command_with_descriptor_limit(&path, 40))
        .unwrap_or_else(|(exit, log)| panic!("{exit}: {log}"));
    let pid = server.process.child.id();
    let held: Vec<std::net::TcpStream> = (0..100)
        .map(|_| std::net::TcpStream::connect(server.addr).unwrap())
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    let before = cpu_ticks(pid);
    std::thread::sleep(Duration::from_secs(1));
    let used = cpu_ticks(pid) - before;
    drop(held);
    println!("out of descriptors: {used} ticks of processor time in one second");
    assert!(
        used < 10,
        "{used} ticks in one second, of 100: the accept loop spins"
    );
    server.stop_cleanly("descriptors");
}

/// SPEC §7.1.3 and §7.1.4, and the `Search` table of §12.2: a filter over a bound "is rejected with an error naming
/// it", and "a filter past a limit is `LIMIT`", so `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`. `max_depth` is 32. A
/// filter of nested `not`s answers that from 31 levels up to 125, with the message "nested deeper than 32 levels".
/// From 126 levels on, the same fault of the same valid JSON answers `INVALID_ARGUMENT` with
/// `PERSIA_INVALID_ARGUMENT` and "request: recursion limit exceeded at line 1 column 1036": the JSON reader's own
/// bound of 128 levels refuses the text before the filter's limits are looked at, a bound the SPEC does not state.
/// A client that branches on the code is told at 125 levels that its filter is past a limit and at 126 that its
/// request is malformed. The failure is at 126 levels: `left: InvalidArgument, right: ResourceExhausted`.
#[test]
#[ignore = "ROADMAP 13.0.32: a filter nested 126 levels or deeper answers INVALID_ARGUMENT, not PERSIA_LIMIT"]
fn a_filter_nested_past_max_depth_is_a_limit_at_every_depth() {
    let context = "nested filters";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let create = proto::CreateCollectionRequest {
            schema_json: r#"{"name": "notes", "fields": {"title": {"type": "text"}}}"#.to_owned(),
        };
        runtime
            .within(LIMIT, client.create_collection(create))
            .unwrap();
        // Each is valid JSON of at most about 879 KiB (100 000 levels of 9 bytes each), under the megabyte of a
        // request (§7.1.4).
        for depth in [31, 40, 100, 125, 126, 127, 128, 1000, 100_000] {
            let request = format!(
                r#"{{"relax": false, "filter": {}{{"exists": "title"}}{}}}"#,
                r#"{"not": "#.repeat(depth),
                "}".repeat(depth)
            );
            let refused = search(&runtime, &mut client, "notes", &request)
                .expect_err("a filter nested deeper than max_depth was run");
            println!(
                "nested filters: {depth} levels: {:?}, {:?}, {:?}",
                refused.code(),
                error_code(&refused),
                refused.message()
            );
            assert_eq!(
                refused.code(),
                Code::ResourceExhausted,
                "{context}: {depth} levels: {refused:?}"
            );
            assert_eq!(
                error_code(&refused),
                Some("PERSIA_LIMIT"),
                "{context}: {depth} levels: {refused:?}"
            );
        }
    }
    server.stop_cleanly(context);
}
