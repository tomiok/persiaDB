//! The defects the scenarios found and this crate has not fixed yet, each as the test that fails until it is. They
//! are ignored, each with its ROADMAP leaf; `cargo test -p persia-server --test system defects:: -- --ignored` runs
//! them. The test of a defect fixed since stays here under the name its leaf gives it, no longer ignored.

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

/// Fixed (ROADMAP 13.0.32), so it runs. SPEC §7.1.3 and §7.1.4, and the `Search` table of §12.2: a filter over a
/// bound "is rejected with an error naming it", and "a filter past a limit is `LIMIT`", so `RESOURCE_EXHAUSTED` with
/// `PERSIA_LIMIT`. `max_depth` is 32. A filter of nested `not`s answered that from 31 levels up to 125, with the
/// message "nested deeper than 32 levels", and from 126 levels on the same fault of the same valid JSON answered
/// `INVALID_ARGUMENT`: the JSON reader's own bound of 128 levels refused the text before the filter's limits were
/// looked at, so a client that branches on the code was told at 125 levels that its filter is past a limit and at
/// 126 that its request is malformed. The request reader now counts the nesting itself (SPEC §7.1.2: 126 arrays and
/// objects) and answers a filter nested past it as past `max_depth`.
#[test]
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

/// A client stream that hands the generated client one message at a time: after each message it is pending once,
/// and wakes itself. tonic's encoder sends what it has when its source is pending, so every message leaves as a
/// DATA frame of its own, as the messages of a client that makes them one by one do (documents read from a queue,
/// say). A stream that has all its messages ready ([`support::sent`]) is coalesced into frames of 32 KiB.
struct OneAtATime<T> {
    messages: std::vec::IntoIter<T>,
    /// Whether the next poll hands out a message.
    ready: bool,
}

impl<T: Unpin> tonic::codegen::tokio_stream::Stream for OneAtATime<T> {
    type Item = T;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<T>> {
        if self.ready {
            self.ready = false;
            return std::task::Poll::Ready(self.messages.next());
        }
        self.ready = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

/// Fixed (ROADMAP 13.0.37), so it runs. SPEC §12.2 "Load" said: "A stream is not read while its batch is put or
/// waits its turn, so the transport's flow control holds a client that sends faster than the server writes." It did
/// not hold this client: the transport ended its connection. Found by the raw peer of `limits`
/// (`one_byte_frames_with_no_pause_end_their_connection_or_are_served`), and reproduced here with the generated
/// client and well-formed messages.
///
/// A `Put` stream of 3 000 messages of one small document each, every message a DATA frame of its own (25 bytes:
/// the prefix and a `PutRequest` of `notes` and `{"id":"d0"}`), as a client sends them that makes its messages one
/// by one. The server put one message at a time, a sync each (1.2 ms here), and did not read the stream
/// meanwhile, so the frames waited in the transport. h2 (0.4.21, under tonic 0.14.11 and hyper 1.13.1) charges a
/// connection 256 bytes less its length for every DATA frame under 256 bytes that no handler has read, against a
/// budget of half the connection window (524 288 of hyper's 1 MiB), and past it ends the connection: GOAWAY with
/// `ENHANCE_YOUR_CALM` (11) and the debug data `too_many_data_frames`. The window of 1 MiB was never near: 2 300
/// frames of 25 bytes are 57 KiB.
///
/// Measured on 2026-12-27 (Linux x86-64, a debug build): the call failed after 20 to 74 ms with tonic's `Unknown`,
/// "transport error" (a broken pipe), no `persia-put-count` and no request id; every other call of the connection
/// went with it. A raw peer that sent the same frames was cut after 2 321 to 2 325 of them (three runs), with 14
/// to 17 documents put; the server logged nothing at `info`. The same stream of 2 000 messages was put, in 2.3 s;
/// of 2 600, cut. The same messages handed to the client all at once ([`support::sent`]) are coalesced into frames
/// of 32 KiB and put, which is why no other scenario met it.
///
/// Two changes together fixed it (2026-12-28), and neither alone did (5 runs of 5 cut with the first only, 2 of 2
/// with the second only). The server reads a stream ahead of its batch in flight, within a bound (SPEC §12.2
/// "Load": under 1 MiB of messages held and under 10 000 documents waiting; the 3 000 messages are 75 KiB and
/// 3 000 documents, under both). And each connection gives way to its calls after a read (`src/give_way.rs`): in a
/// run logged at `trace` with the first change only, the handler read no frame before the transport had taken in
/// the 2 297 that ended the connection. The stream is put, all of it. Past the bound the
/// transport's own bound still cuts a client that keeps sending frames under 256 bytes, which the SPEC states.
#[test]
fn a_put_stream_of_small_messages_sent_faster_than_they_are_written_is_put() {
    const MESSAGES: usize = 3_000;
    let context = "small messages";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    runtime
        .within(LIMIT, client.create_collection(named("notes")))
        .unwrap();
    let messages: Vec<_> = (0..MESSAGES)
        .map(|n| putting("notes", vec![bare(&format!("d{n}"))]))
        .collect();
    let stream = OneAtATime {
        messages: messages.into_iter(),
        ready: false,
    };
    let started = Instant::now();
    let answer = runtime.within(LIMIT, client.put(stream));
    let took = started.elapsed();
    // On a connection of its own: the stream's may be gone.
    let mut other = runtime.client(server.addr);
    let found = search(&runtime, &mut other, "notes", EVERY_DOCUMENT).unwrap();
    let there = hit_ids(&found).len();
    if let Err(status) = answer {
        panic!(
            "{context}: a stream of {MESSAGES} messages of one document each was not put: after {took:?}, with \
             {there} documents there, the client read {status:?} (persia-put-count: {:?})",
            put_count(&status)
        );
    }
    assert_eq!(
        there, MESSAGES,
        "{context}: the documents of an answered stream"
    );
    drop((client, other, runtime));
    server.stop_cleanly(context);
}
