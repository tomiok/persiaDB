//! The defects the scenarios found and this crate has not fixed yet, each as the test that fails until it is. They
//! are ignored, each with its ROADMAP leaf; `cargo test -p persia-server --test system defects:: -- --ignored` runs
//! them. The test of a defect fixed since stays here under the name its leaf gives it, no longer ignored.

use std::os::unix::process::ExitStatusExt as _;

use super::in_flight::started_with;
use super::load::{ATTEMPTS, refused_within};
use super::peer::{Peer, prefixed, put_request};
use super::security::key_file;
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

/// Fixed (ROADMAP 13.0.24), so it runs. A server with more pending connections than file descriptors retried the
/// failed accept (`EMFILE`) with no pause (tonic's accept loop), which took a whole core until a descriptor was free:
/// about 100 ticks in the second measured here, against 0 for an idle server. The server now accepts on a listener of
/// its own, which waits 100 ms after an accept the system refused (SPEC §12.2 "Load limits").
#[test]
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
/// waits its turn, so the transport's flow control holds a client that sends faster than the server writes." It
/// did not hold this client: the transport ended its connection. Found by the raw peer of `limits`
/// (`one_byte_frames_with_no_pause_end_their_connection_or_are_served`), and reproduced here with the generated
/// client and well-formed messages.
///
/// A `Put` stream of 3 000 messages of one small document each, every message a DATA frame of its own (25 bytes:
/// the prefix and a `PutRequest` of `notes` and `{"id":"d0"}`), as a client sends them that makes its messages one
/// by one. The server puts one message at a time, a sync each (1.2 ms here), and does not read the stream
/// meanwhile, so the frames wait in the transport. h2 (0.4.21, under tonic 0.14.11 and hyper 1.13.1) charges a
/// connection 256 bytes less its length for every DATA frame under 256 bytes that no handler has read, against a
/// budget of half the connection window (524 288 of hyper's 1 MiB), and past it ends the connection: GOAWAY with
/// `ENHANCE_YOUR_CALM` (11) and the debug data `too_many_data_frames`. The window of 1 MiB is never near: 2 300
/// frames of 25 bytes are 57 KiB.
///
/// Measured on 2026-12-27 (Linux x86-64, a debug build): the call fails after 20 to 74 ms with tonic's `Unknown`,
/// "transport error" (a broken pipe), no `persia-put-count` and no request id; every other call of the connection
/// goes with it. A raw peer that sends the same frames is cut after 2 321 to 2 325 of them (three runs), with 14
/// to 17 documents put; the server logs nothing at `info`. The same stream of 2 000 messages is put, in 2.3 s; of
/// 2 600, cut. The same messages handed to the client all at once ([`support::sent`]) are coalesced into frames
/// of 32 KiB and put, which is why no other scenario met it.
///
/// The paragraphs above are the server at hyper's connection window of 1 MiB. The fix (2026-12-28) is the window:
/// 64 KiB for a stream and 2 MiB for a connection, so the budget is 1 MiB and one stream of frames of 16 bytes or
/// more meets its own window first (`CONNECTION_WINDOW` in `src/lib.rs`; ADR-0079 item 8 names the two fixes tried before
/// it). This stream is longer than its window (3 000 frames of 25 bytes or more), so flow control holds its client, and
/// what waits unread charges at most 605 451 (2 621 frames of 25 bytes, 231 each). The stream is put, all of it.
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

/// How many `Stats` in a row the tests below have refused on one connection. The message of a `Stats` is one DATA
/// frame of 5 bytes, which the transport charges 251 bytes, and its budget of 1 MiB (half of `CONNECTION_WINDOW` in
/// `src/lib.rs`) holds 4 177 of them.
const REFUSED_IN_A_ROW: u64 = 4_500;

/// [`REFUSED_IN_A_ROW`] calls of `Stats` on the connection of `peer`, each after the one before: the service
/// refuses every one of them with `code`, and the server does not say that it ends the connection. A call that
/// reads anything else fails the test, with how many were refused before it. With `key`, a value of `authorization`,
/// a call that carries it is served before every sixteen of them.
///
/// Each call is the frames of the generated client: its headers, its message in a DATA frame that does not end the
/// stream, and an empty DATA frame that does. The peer reads the refusal before it sends the two DATA frames: the
/// refusal is made at the headers and waits for no message, and that is the order in which the client's writes
/// reach a server with nothing else to do, made certain here. The transport then takes the message in after the
/// service dropped the call, and keeps its charge for good. What was tried on this peer, 4 500 calls each (one run
/// each, 2026-12-29): the two DATA frames after the refusal, or the first of them alone, end the connection after
/// 4 178 calls (1 048 576 / 251 = 4 177.6); the same two frames before the refusal is read, or the message in a
/// frame that ends the stream, before or after it, do not.
fn assert_each_is_refused(peer: &mut Peer, code: &str, key: Option<&str>, context: &str) {
    let began = Instant::now();
    let message = prefixed(&[]);
    for n in 0..REFUSED_IN_A_ROW {
        // A connection is slowed after sixteen refusals for credentials in a row (SPEC §12.3), and a call with the
        // key ends the row. It gives no charge back (measured, below).
        if let Some(bearer) = key
            && n % 16 == 0
        {
            let stream = peer.open_with("Stats", None, &[("authorization", bearer)]);
            peer.send(stream, &message, true);
            let served = peer.answer(stream).status(context);
            assert_eq!(served.code(), Code::Ok, "{context}: call {n}: {served:?}");
        }
        let ended = |peer: &Peer, read: &str| {
            format!(
                "{context}: after {n} calls on one connection that the service refused with {code}, in {:?}, the \
                 next of {REFUSED_IN_A_ROW} read {read}; the server's GOAWAYs: {:?}",
                began.elapsed(),
                peer.goaways
            )
        };
        let stream = peer.open("Stats", None);
        let Some(answer) = peer.answer_or_the_end(stream) else {
            panic!("{}", ended(peer, "the end of its connection"));
        };
        let status = answer.status(context);
        assert!(
            error_code(&status) == Some(code) && peer.goaways.is_empty(),
            "{}",
            ended(peer, &format!("{status:?}"))
        );
        // The message of the refused call and the end of its stream. A write that fails is the connection's end,
        // which the next call reads.
        let sent = peer
            .try_send(stream, &message, false)
            .and_then(|()| peer.try_send(stream, &[], true));
        if let Err(err) = sent {
            println!("{context}: call {n}: the write of its message failed: {err}");
        }
    }
}

/// Fixed (ROADMAP 13.0.54), so it runs. SPEC §12.3: "A call with no such header [...] is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED` [...]
/// The refusal is made at the call's headers: before any message of the call is read". Every such call, however
/// many came before it on its connection; and the connection is whole afterwards: a client that then calls with
/// the key, or again without, is answered by the service.
///
/// A server with a key file, in cleartext on the loopback. A raw peer with no key calls `Stats` 4 500 times on one
/// connection, each call after the answer to the one before, and once more. A `Put` stream with the key is open on
/// the same connection all the while: it is served, and answered when its client ends it.
///
/// The defect: the server's transport ended the connection after 4 178 of them, every run. No call reads the message
/// of a call that was refused at its headers, and when that message reaches the transport after the refusal, in a
/// DATA frame that does not end its stream ([`assert_each_is_refused`]), h2 (0.4.21) keeps the frame's charge, 256
/// bytes less its length, against the connection for as long as the connection lives (SPEC §12.2 "Load" states
/// that charge for a stream that is read slowly, where the stream's window bounds it). At 1 MiB the connection
/// got GOAWAY with `ENHANCE_YOUR_CALM` and `too_many_data_frames`, and its client read a status of its transport
/// with nothing of the service's in it. The server now reads that message itself, after its refusal, and drops it
/// (`take_in` in `src/request_id.rs`).
///
/// Measured on 2026-12-29 at d13a6da7 (Linux x86-64, a debug build) with the generated client over TLS, whose two
/// writes race the refusal, each run alone and one run each unless said:
///
/// - `Stats` with no key: 4 180 and 4 181 calls refused `PERSIA_UNAUTHENTICATED` (two runs, 2.4 s and 2.9 s), then
///   tonic's `ResourceExhausted`, "h2 protocol error", from that GOAWAY (1 048 576 / 251 = 4 177.6). A `Put` of one
///   small document: 4 786. The seven kinds of call of `security`'s load in turn: 4 509.
/// - The server's log at `debug`: `h2::proto::streams::streams: too many small DATA frames`, the GOAWAY with
///   `last_stream_id: StreamId(8359)`, and `tonic::transport::server: failed serving connection`. At `info`,
///   nothing.
/// - A call with the key, served, after every 1, 10, 100 or 1 000 refused calls gives nothing back: the connection
///   ended after 4 181, 4 182, 4 181 and 4 180 refused calls. In the first of these the call that failed was the
///   one with the key: tonic's `Unknown`, "transport error" (a broken pipe).
/// - Two tasks that call at once on one connection, one with the key and one without: not ended in 20 000 refused
///   calls beside 19 237 served ones.
/// - `security`'s load, in one whole-suite run of 28, while the disk stalled and the load lasted tens of seconds:
///   its three clients with no valid key read a broken pipe at their calls 19 624, 21 354 and 21 430.
#[test]
fn calls_refused_for_their_key_do_not_end_their_connection() {
    let context = "calls refused for their key";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let keys = key_file(dir.path());
    let flags = ["--api-keys-file", keys.to_str().unwrap()];
    let server = started_with(&path, &flags, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    runtime
        .within(
            LIMIT,
            client.create_collection(support::with_key(named("notes"), support::TEST_KEY)),
        )
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));

    let mut peer = Peer::connect(server.addr, context);
    let bearer = format!("Bearer {}", support::TEST_KEY);
    let stream = peer.open_with("Put", None, &[("authorization", &bearer)]);
    peer.send(
        stream,
        &prefixed(&put_request("notes", &[bare("a")])),
        false,
    );
    assert_each_is_refused(&mut peer, "PERSIA_UNAUTHENTICATED", Some(&bearer), context);

    // The call that was served beside them is whole: its client ends it, and it is answered.
    peer.send(stream, &[], true);
    let put = peer.answer(stream).status(context);
    assert_eq!(put.code(), Code::Ok, "{context}: {put:?}");

    // The connection is whole: one more call on it is answered by the service.
    let status = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(
        error_code(&status),
        Some("PERSIA_UNAUTHENTICATED"),
        "{context}: {status:?}"
    );
    drop((peer, client, runtime));
    server.stop_cleanly(context);
}

/// Fixed (ROADMAP 13.0.54), so it runs. SPEC §12.2 "Load limits": "A call over that is answered at once, `UNAVAILABLE` with `PERSIA_TRANSIENT`, before
/// its request message is read, and waits nowhere: it is worth retrying with backoff". Every such call, however
/// many were refused before it on its connection; and once a place is free the same connection is served.
///
/// A server with `--max-concurrent-requests 1`, no TLS and no key, and a `Put` stream that stays open on one
/// connection (as `load`'s `a_call_beside_an_open_put_stream_at_a_limit_of_one_is_unavailable_until_the_stream_ends`
/// holds the place). On another, a raw peer calls `Stats` 4 500 times, each call after the answer to the one
/// before; then the stream ends, and the peer is served.
///
/// The defect was the one of [`calls_refused_for_their_key_do_not_end_their_connection`], and not of the keys: this
/// refusal too is made before the call's message is read. Measured on 2026-12-29 at d13a6da7 with the generated
/// client, alone (two runs): 4 180 and 4 178 calls refused `PERSIA_TRANSIENT` in 2.0 s and 1.8 s, then tonic's
/// `Cancelled`, "operation was canceled", for a connection that was closed.
#[test]
fn calls_refused_for_the_limit_on_calls_do_not_end_their_connection() {
    let context = "calls refused at --max-concurrent-requests 1";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = started_with(&path, &["--max-concurrent-requests", "1"], context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    runtime
        .within(LIMIT, client.create_collection(named("notes")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));

    // The stream that holds the one place. An attempt that showed no refusal is a stream that was refused itself,
    // and is made again.
    let mut holder = Peer::connect(server.addr, "the connection of the stream");
    let message = prefixed(&put_request("notes", &[bare("a")]));
    let mut attempt = 0;
    let stream = loop {
        let stream = holder.open("Put", None);
        holder.send(stream, &message, false);
        if refused_within(&runtime, &mut client, Duration::from_secs(2)).is_some() {
            break stream;
        }
        attempt += 1;
        assert!(
            attempt < ATTEMPTS,
            "{context}: the open stream never held its place"
        );
        let lost = holder.answer(stream).status(context);
        assert_eq!(
            error_code(&lost),
            Some("PERSIA_TRANSIENT"),
            "{context}: {lost:?}"
        );
        holder.end_refused(stream);
    };

    let mut peer = Peer::connect(server.addr, context);
    assert_each_is_refused(&mut peer, "PERSIA_TRANSIENT", None, context);

    // The stream ends and gives its place back: the connection of the refused calls is served.
    holder.send(stream, &[], true);
    let put = holder.answer(stream).status(context);
    assert_eq!(put.code(), Code::Ok, "{context}: {put:?}");
    let after = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(after.code(), Code::Ok, "{context}: {after:?}");
    drop((holder, peer, client, runtime));
    server.stop_cleanly(context);
}
