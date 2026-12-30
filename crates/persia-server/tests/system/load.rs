//! The limits on load and the health checks, on the binary (SPEC §12.2 "Load limits" and "Health", §14; ROADMAP
//! 13.0.9, 13.0.12, 13.0.19, 13.0.24, 13.0.36): what `tests/grpc/load.rs` shows in process, shown once more through
//! the flags of a real process and real sockets, and what only real time or raw frames show: the ten seconds of a
//! peer that never speaks, the 1 024 streams a connection may make the server reset, a header list over the
//! transport's limit, and the health checks over HTTP/1.1 and during a stop.
//!
//! Two tests wait in real time by design, since what they test is a timeout: the silent peer (10 s) and the request
//! timeout (1 s, twice). One more waits 300 ms for something that must not come (a connection over the limit is
//! sent nothing), which no event can tell. Every other step waits for an event.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;

use super::peer::{Peer, prefixed, put_request};
use super::support::on_the_reserve;
use super::*;

/// A server over a new database, started with `flags` after the ones every scenario gives. The directory is
/// returned with it: the database lives as long as the test holds it.
fn started(flags: &[&str], context: &str) -> (tempfile::TempDir, Server) {
    let dir = tempfile::tempdir().unwrap();
    let mut command = command(&dir.path().join("app.persia"));
    command.args(flags);
    let server = Server::launch(command).unwrap_or_else(|(exit, log)| {
        panic!("{context}: the server ended ({exit}) before it listened:\n{log}")
    });
    (dir, server)
}

/// A `Stats` on a raw peer, which must be served.
#[track_caller]
fn served(peer: &mut Peer, context: &str) {
    let status = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
}

/// The status of the first line of an HTTP/1.1 answer.
#[track_caller]
fn status_of(answer: &str, context: &str) -> u16 {
    let line = answer
        .strip_prefix("HTTP/1.1 ")
        .unwrap_or_else(|| panic!("{context}: not an HTTP/1.1 answer: {answer:?}"));
    line.split(' ').next().unwrap().parse().unwrap()
}

/// One health check over HTTP/1.1 on a connection of its own, which the server closes after its answer
/// (`connection: close`): the status and the whole answer. An answer is a head and no body, and it is the health
/// check's, not the gRPC service's: a probe is not a call, so it has neither a gRPC status nor a request id
/// (SPEC §12.2 "Health").
#[track_caller]
pub(super) fn probe(addr: SocketAddr, method: &str, path: &str, context: &str) -> (u16, String) {
    let context = format!("{context}: {method} {path}");
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    let request = format!("{method} {path} HTTP/1.1\r\nhost: persia\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .unwrap_or_else(|err| panic!("{context}: {err} after {answer:?}"));
    let status = status_of(&answer, &context);
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("{context}: a head that does not end: {answer:?}"));
    assert_eq!(body, "", "{context}: a body: {answer:?}");
    let head = head.to_ascii_lowercase();
    assert!(!head.contains("grpc-status"), "{context}: {answer:?}");
    assert!(!head.contains(REQUEST_ID), "{context}: {answer:?}");
    (status, answer)
}

/// The status of a `GET` health check over HTTP/1.1.
#[track_caller]
pub(super) fn health(addr: SocketAddr, path: &str, context: &str) -> u16 {
    probe(addr, "GET", path, context).0
}

/// A header block (RFC 7541) by hand, as [`Peer::open`] writes one: `method` and `:scheme http` from the static
/// table (0x82 is `:method GET`, 0x83 `:method POST`), `:path` and `:authority` as literals, then each of `fields`
/// as a literal with a new name that the dynamic table does not take. No Huffman coding.
fn block(method: u8, path: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    fn text(block: &mut Vec<u8>, text: &str) {
        let length = u8::try_from(text.len()).unwrap();
        assert!(length < 0x7f, "{text:?}");
        block.push(length);
        block.extend_from_slice(text.as_bytes());
    }
    let mut block = vec![method, 0x86, 0x04];
    text(&mut block, path);
    block.push(0x01);
    text(&mut block, "localhost");
    for (name, value) in fields {
        block.push(0x00);
        text(&mut block, name);
        text(&mut block, value);
    }
    block
}

const GET: u8 = 0x82;
const POST: u8 = 0x83;

/// The `:status` of a health check over HTTP/2 on `peer`: a `GET` of `path` on a new stream, answered by a header
/// block that ends the stream, or by one and an empty DATA frame.
#[track_caller]
pub(super) fn health_over_http2(peer: &mut Peer, path: &str, context: &str) -> String {
    let stream = peer.request(&block(GET, path, &[]), true);
    let answer = peer.answer(stream);
    assert!(answer.data.is_empty(), "{context}: a body: {answer:?}");
    let statuses: Vec<&str> = answer
        .fields
        .iter()
        .filter(|(name, _)| name == ":status")
        .map(|(_, value)| value.as_str())
        .collect();
    let [status] = statuses.as_slice() else {
        panic!("{context}: not one :status: {answer:?}");
    };
    (*status).to_owned()
}

/// The status of a `Stats` on a connection of the health checks' reserve (SPEC §12.2 "Load limits"; ROADMAP
/// 13.0.44): refused by the service, `UNAVAILABLE` with `PERSIA_TRANSIENT` and a request id, for the limit on
/// connections.
#[track_caller]
pub(super) fn assert_refused_for_the_reserve(status: &Status, context: &str) {
    assert!(answered(status), "{context}: {status:?}");
    assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
    assert_eq!(
        error_code(status),
        Some("PERSIA_TRANSIENT"),
        "{context}: {status:?}"
    );
    assert!(
        is_generated(&request_id(status.metadata()).unwrap()),
        "{context}: {status:?}"
    );
    assert!(
        status.message().contains("(--max-connections)"),
        "{context}: {status:?}"
    );
}

/// A new connection whose `Stats` is served: one that took a place of the limit. A place comes free when the
/// transport has dropped the connection that held it, which no peer sees, so a connection made before that is one
/// of the reserve, is refused, and the next one is tried: until [`LIMIT`], and only that refusal is waited over.
#[track_caller]
fn served_on_a_new_connection(addr: SocketAddr, context: &str) -> Peer {
    let began = Instant::now();
    loop {
        let mut peer = Peer::connect(addr, context);
        let status = peer.call("Stats", None, &prefixed(&[])).status(context);
        if status.code() == Code::Ok {
            return peer;
        }
        assert_refused_for_the_reserve(&status, context);
        assert!(
            began.elapsed() < LIMIT,
            "{context}: no place of the limit came free"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `--max-connections 2` on the binary (SPEC §12.2 "Load limits" and "Health"; ROADMAP 13.0.12, 13.0.24, and
/// 13.0.44 with its [T]): two connections are served at once, and a server that holds both still answers its
/// health checks, on a connection of the reserve. A call on such a connection is refused by the service, and the
/// connection is closed about a second after its accept, whatever it sent. Eight peers that hold the reserve hold
/// it for that second and no longer: the health check behind them is answered. When a connection of the limit
/// ends, a new one is served.
///
/// Real time, by design: the reserve's second, twice. Each clock starts before its connect and the server's timer
/// at the accept, so a close cannot seem early; 15 s is the ceiling for a loaded machine.
#[test]
fn a_server_at_its_connection_limit_answers_its_health_checks_and_refuses_calls() {
    let context = "--max-connections 2";
    let (_dir, server) = started(&["--max-connections", "2"], context);
    let lifetime = Duration::from_secs(1);
    let ceiling = Duration::from_secs(15);

    let mut first = Peer::connect(server.addr, "the first connection");
    let mut second = Peer::connect(server.addr, "the second connection");
    // Both hold a place at once: each is served while the other is open.
    served(&mut first, context);
    served(&mut second, context);
    served(&mut first, context);

    // The [T] of 13.0.44: at its limit the server answers both checks.
    for path in ["/livez", "/readyz"] {
        on_the_reserve(|| {
            assert_eq!(health(server.addr, path, context), 200, "{context}: {path}");
        });
    }

    // A third connection is one of the reserve: its checks are answered, its call is refused, and it is closed.
    let (connected, mut third) = on_the_reserve(|| {
        let connected = Instant::now();
        let mut third = Peer::connect(server.addr, "the third connection");
        assert_eq!(
            health_over_http2(&mut third, "/livez", context),
            "200",
            "{context}"
        );
        let refused = third.call("Stats", None, &prefixed(&[])).status(context);
        assert_refused_for_the_reserve(&refused, context);
        (connected, third)
    });
    let ending = third.until_closed();
    let closed = connected.elapsed();
    assert!(
        (lifetime..ceiling).contains(&closed),
        "{context}: the connection of the reserve was closed after {closed:?}"
    );
    // The two it holds are served meanwhile.
    served(&mut second, context);

    // Eight peers that say nothing take the whole reserve. The health check behind them waits in the listen
    // queue for the first of them to reach its time, and is answered: a silent peer of the reserve is closed after
    // that second, not after the ten of a silent peer.
    let held = Instant::now();
    let mut silent: Vec<TcpStream> = (0..8)
        .map(|_| TcpStream::connect(server.addr).unwrap())
        .collect();
    on_the_reserve(|| assert_eq!(health(server.addr, "/livez", context), 200, "{context}"));
    let probed = held.elapsed();
    // It waited for a place of the reserve: eight hold all of it, and no ninth is accepted beside them.
    assert!(
        (lifetime..ceiling).contains(&probed),
        "{context}: probed after {probed:?}"
    );
    let mut sent = Vec::new();
    silent[0].set_read_timeout(Some(LIMIT)).unwrap();
    match silent[0].read_to_end(&mut sent) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
        Err(err) => panic!("{context}: a silent peer of the reserve was not closed: {err}"),
    }
    let freed = held.elapsed();
    assert!(sent.is_empty(), "{context}: the server sent {sent:?}");
    assert!(
        (lifetime..ceiling).contains(&freed),
        "{context}: a silent peer of the reserve was closed after {freed:?}"
    );
    drop(silent);

    // A connection of the limit ends: a new connection takes its place, and is served.
    drop(first);
    let mut next = served_on_a_new_connection(server.addr, context);
    served(&mut next, context);
    served(&mut second, context);

    drop((second, next));
    let log = server.log();
    server.stop_cleanly(context);
    println!(
        "load: {context}: the third connection read {ending} after {closed:?}; a check behind eight silent peers \
         was answered after {probed:?}, and the first of them was closed after {freed:?}; the log before the \
         stop:\n{log}"
    );
}

/// The silent-peer bound on the binary (SPEC §12.2 "Load limits": 10 seconds, a constant). A peer that connects and
/// sends nothing is closed by the server after 10 s; a peer that sent the HTTP/2 preface and its settings is still
/// open then, and served. And what the bound is for: under `--max-connections 2` the two hold both places, so a
/// third connection is one of the reserve and its call is refused, and a new connection is served once the silent
/// one was closed.
///
/// This test waits 10 seconds of real time, by design. Both clocks start before the connect, and the server's
/// timer starts at the accept, so the close can never seem early: at least 10 s, and 20 s is this test's ceiling
/// for a loaded machine.
#[test]
fn a_peer_that_sends_nothing_is_closed_after_ten_seconds_and_frees_its_place() {
    let context = "the silent peer";
    let (_dir, server) = started(&["--max-connections", "2"], context);

    let connected = Instant::now();
    let mut silent = TcpStream::connect(server.addr).unwrap();
    silent.set_read_timeout(Some(LIMIT)).unwrap();
    let mut speaking = Peer::connect(server.addr, "the peer that spoke");
    // Its handshake was taken in: it has spoken, and it is one of the two.
    speaking.round_trip();
    // The two hold both places: a third connection is one of the reserve, and its call is refused.
    on_the_reserve(|| {
        let mut third = Peer::connect(server.addr, "the third connection");
        let refused = third.call("Stats", None, &prefixed(&[])).status(context);
        assert_refused_for_the_reserve(&refused, context);
    });

    // The server sends a peer that never spoke nothing, and then closes it.
    let mut sent = Vec::new();
    let ending = match silent.read_to_end(&mut sent) {
        Ok(_) => "the end of its stream",
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => "a reset",
        Err(err) => panic!("{context}: the silent peer was not closed: {err}"),
    };
    let closed = connected.elapsed();
    assert!(sent.is_empty(), "{context}: the server sent {sent:?}");
    assert!(
        closed >= Duration::from_secs(10),
        "{context}: closed after {closed:?}, before the bound"
    );
    assert!(
        closed < Duration::from_secs(20),
        "{context}: closed after {closed:?}"
    );

    // Its place is free: a new connection is served.
    let third = served_on_a_new_connection(server.addr, context);
    let third_served = connected.elapsed();

    // The peer that spoke and then sent nothing of a call is still open, and served.
    speaking.round_trip();
    served(&mut speaking, context);
    assert!(speaking.goaways.is_empty(), "{:?}", speaking.goaways);

    drop((speaking, third));
    let log = server.log();
    server.stop_cleanly(context);
    println!(
        "load: {context}: read {ending} after {closed:?}; a new connection was served after {third_served:?}; \
         the log before the stop:\n{log}"
    );
}

/// Calls `Stats` on `other` until one fails, for at most `wait`: its status, or `None` when every one was served.
/// At a limit of one call, the first refusal is the event that the call another connection opened holds the place.
///
/// A peer cannot see that event on its own connection. The acknowledgement of a PING it sent after the call's
/// headers does not show it, nor does that of a second one sent once the first was read: the transport
/// acknowledges every PING it finds while it reads, and hands the headers it read before them to the service only
/// afterwards (seen as a `Stats` that was served, once in some 40 runs of this suite).
///
/// `None` has two causes, and the caller opens its call again for both. Each `Stats` holds the place for its
/// moment, so an open call whose headers the service gets in such a moment is refused itself (seen once in some
/// 10 runs); and a machine that stalls for `wait` shows nothing. [`ATTEMPTS`] bounds them: a server whose open
/// call holds no place fails the test instead of hanging it.
pub(super) fn refused_within(
    runtime: &support::Runtime,
    other: &mut Client,
    wait: Duration,
) -> Option<Status> {
    let began = Instant::now();
    loop {
        match stats(runtime, other) {
            Err(refused) => return Some(refused),
            Ok(_) if began.elapsed() >= wait => return None,
            Ok(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// How often a test opens the call that is to hold the one place ([`refused_within`]).
pub(super) const ATTEMPTS: usize = 5;

/// `--max-concurrent-requests 1` on the binary (SPEC §12.2 "Load limits"): while a `Put` stream is open on one
/// connection, a call on another is `UNAVAILABLE` with `PERSIA_TRANSIENT` and a request id, and the health checks
/// are answered; once the stream ended, the same connection is served.
///
/// The stream's place is taken when the service is called with its headers. The stream acknowledges nothing, so
/// the event is the first refusal of a call on the other connection, which the test waits for ([`refused_within`]);
/// from then on every call is refused, for as long as the stream is open.
#[test]
fn a_call_beside_an_open_put_stream_at_a_limit_of_one_is_unavailable_until_the_stream_ends() {
    let context = "--max-concurrent-requests 1";
    let (_dir, server) = started(&["--max-concurrent-requests", "1"], context);
    let runtime = support::Runtime::new();
    let mut other = runtime.client(server.addr);
    runtime
        .within(LIMIT, other.create_collection(named("notes")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));

    let mut holder = Peer::connect(server.addr, "the connection of the stream");
    let message = prefixed(&put_request("notes", &[bare("a")]));
    // An attempt that showed no refusal is a stream that was refused itself, and is made again.
    let mut attempt = 0;
    let stream = loop {
        let stream = holder.open("Put", None);
        holder.send(stream, &message, false);
        if refused_within(&runtime, &mut other, Duration::from_secs(2)).is_some() {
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

    // Refused, each time, for as long as the stream is open: with the server's own id, and with the client's.
    for n in 0..20 {
        let refused = stats(&runtime, &mut other).unwrap_err();
        let what = format!("{context}: call {n}: {refused:?}");
        assert!(answered(&refused), "{what}");
        assert_eq!(refused.code(), Code::Unavailable, "{what}");
        assert_eq!(error_code(&refused), Some("PERSIA_TRANSIENT"), "{what}");
        assert!(
            is_generated(&request_id(refused.metadata()).unwrap()),
            "{what}"
        );
        assert!(
            refused
                .message()
                .contains("concurrent calls, 1 (--max-concurrent-requests)"),
            "{what}"
        );
    }
    let mut named_call = tonic::Request::new(proto::StatsRequest {});
    let id = "load-refused-1".parse().unwrap();
    named_call.metadata_mut().insert(REQUEST_ID, id);
    let refused = runtime.within(LIMIT, other.stats(named_call)).unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable, "{context}: {refused:?}");
    assert_eq!(
        request_id(refused.metadata()).as_deref(),
        Some("load-refused-1"),
        "{context}: {refused:?}"
    );

    // A health check is not a call: the server at its limit answers both.
    assert_eq!(health(server.addr, "/livez", context), 200, "{context}");
    assert_eq!(health(server.addr, "/readyz", context), 200, "{context}");

    // The stream ends and is answered: its place was given back before the answer, so the next call is served.
    holder.send(stream, &[], true);
    let put = holder.answer(stream).status(context);
    assert_eq!(put.code(), Code::Ok, "{context}: {put:?}");
    stats(&runtime, &mut other).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    let kept = get(&runtime, &mut other, "notes", "a")
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    assert_eq!(kept, Some(bare("a")), "{context}");

    drop((holder, other, runtime));
    server.stop_cleanly(context);
}

/// The status of a `Put` stream that waited `--request-timeout 1` for its client: `DEADLINE_EXCEEDED` as
/// `PERSIA_CANCELLED`, the service's own answer with a request id, and the count `count`.
#[track_caller]
fn assert_timed_out(status: &Status, count: &str, context: &str) {
    assert!(answered(status), "{context}: {status:?}");
    assert_eq!(
        status.code(),
        Code::DeadlineExceeded,
        "{context}: {status:?}"
    );
    assert_eq!(
        error_code(status),
        Some("PERSIA_CANCELLED"),
        "{context}: {status:?}"
    );
    assert_eq!(put_count(status), Some(count), "{context}: {status:?}");
    assert!(
        is_generated(&request_id(status.metadata()).unwrap()),
        "{context}: {status:?}"
    );
    assert_eq!(
        status.message(),
        "waited more than 1 s for the stream's next message (--request-timeout)",
        "{context}"
    );
}

/// `--request-timeout 1` on the binary (SPEC §12.2 "Load limits"): a `Put` stream whose client sent two documents
/// and then nothing is ended about a second later, `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED` and
/// `persia-put-count: 2`; the documents it put stay, and its connection serves the next call. A stream whose client
/// never sent a first message is ended the same way, with a count of 0. A stream whose client keeps sending is
/// timed per message and never as a whole: one that is open for more than two timeouts is answered.
///
/// Real time, by design: about a second for each of the two timeouts, and 2.4 s for the stream that lives. The
/// clocks start before the client sends, so a stream cannot seem to end early; 15 s is the ceiling for a loaded
/// machine. The stream that lives sends every 400 ms against a timeout of 1 000 ms: a machine that stalls the
/// client for 600 ms fails it, which is the documented margin.
#[test]
fn a_put_stream_whose_client_stops_sending_is_ended_at_the_request_timeout_with_its_count() {
    let context = "--request-timeout 1";
    let (_dir, server) = started(&["--request-timeout", "1"], context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    runtime
        .within(LIMIT, client.create_collection(named("notes")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    let ceiling = Duration::from_secs(15);
    let timeout = Duration::from_secs(1);

    // One message, then nothing. The sender is kept: the client neither sends nor ends its stream.
    let (sender, stream) = support::fed();
    let began = Instant::now();
    sender
        .send(putting("notes", vec![bare("a"), bare("b")]))
        .unwrap();
    let ended = runtime.within(LIMIT, client.put(stream)).unwrap_err();
    let after_a_message = began.elapsed();
    assert_timed_out(&ended, "2", context);
    assert!(
        (timeout..ceiling).contains(&after_a_message),
        "{context}: ended after {after_a_message:?}"
    );
    drop(sender);
    for id in ["a", "b"] {
        let kept = get(&runtime, &mut client, "notes", id)
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        assert_eq!(kept, Some(bare(id)), "{context}: what the stream put stays");
    }

    // No message at all: the wait for the first is timed too.
    let (sender, stream) = support::fed::<proto::PutRequest>();
    let began = Instant::now();
    let ended = runtime.within(LIMIT, client.put(stream)).unwrap_err();
    let with_no_message = began.elapsed();
    assert_timed_out(&ended, "0", context);
    assert!(
        (timeout..ceiling).contains(&with_no_message),
        "{context}: ended after {with_no_message:?}"
    );
    drop(sender);

    // Twelve messages, 200 ms apart, then the end: open for 2.4 s, more than two timeouts, and answered. A stall
    // of 800 ms between two of them still passes.
    let (sender, stream) = support::fed();
    let began = Instant::now();
    let feeding = runtime.spawn(async move {
        for n in 0..12 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            sender
                .send(putting("notes", vec![bare(&format!("slow{n}"))]))
                .unwrap();
        }
    });
    runtime
        .within(LIMIT, client.put(stream))
        .unwrap_or_else(|status| {
            panic!("{context}: a stream whose client kept sending: {status:?}")
        });
    let alive = began.elapsed();
    runtime.within(LIMIT, feeding).unwrap();
    assert!(
        alive >= Duration::from_millis(2_400),
        "{context}: the stream was answered after {alive:?}"
    );
    let kept = get(&runtime, &mut client, "notes", "slow11")
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    assert_eq!(kept, Some(bare("slow11")), "{context}");

    drop((client, runtime));
    server.stop_cleanly(context);
    println!(
        "load: {context}: a stream that stopped after a message ended after {after_a_message:?}, one with no \
         message after {with_no_message:?}; one that kept sending was answered after {alive:?}"
    );
}

/// HTTP/2's `PROTOCOL_ERROR` and `ENHANCE_YOUR_CALM` (RFC 9113 §7).
const PROTOCOL_ERROR: u32 = 0x1;
const ENHANCE_YOUR_CALM: u32 = 0xb;

/// ROADMAP 13.0.36's [T], on the binary (SPEC §12.2 "Load limits": "a connection on which the server had to reset
/// more than 1 024 streams for the peer's protocol errors is ended"). A raw peer opens streams whose header block
/// is no request (`:method POST` and nothing else: no `:scheme`, no `:path`), a stream error that the transport
/// answers with `RST_STREAM(PROTOCOL_ERROR)`. The server resets 1 024 of them, one by one, and still serves a call
/// on that connection after the last; the next one ends the connection, with a GOAWAY that says why. A client on
/// another connection is served before, between and after.
#[test]
fn a_connection_that_makes_the_server_reset_more_than_1024_streams_is_ended() {
    let context = "locally reset streams";
    let (_dir, server) = started(&[], context);
    let runtime = support::Runtime::new();
    let mut other = runtime.client(server.addr);
    stats(&runtime, &mut other).unwrap_or_else(|status| panic!("{context}: {status:?}"));

    let mut peer = Peer::connect(server.addr, context);
    served(&mut peer, context);
    let malformed = [POST];
    for n in 0..1_024 {
        let stream = peer.request(&malformed, true);
        // Each reset is read before the next stream is opened: the server holds none of them unsent.
        assert_eq!(
            peer.reset_of(stream),
            PROTOCOL_ERROR,
            "{context}: stream {stream}, the reset {n}"
        );
        assert!(
            peer.goaways.is_empty(),
            "{context}: ended after {n} resets: {:?}",
            peer.goaways
        );
    }
    // 1 024 resets are within the limit: the connection is whole, and served.
    served(&mut peer, context);
    assert!(peer.goaways.is_empty(), "{context}: {:?}", peer.goaways);
    stats(&runtime, &mut other).unwrap_or_else(|status| panic!("{context}: {status:?}"));

    // One more is over it.
    let over = peer.request(&malformed, true);
    peer.until_goaway();
    let ending = peer.until_closed();
    let [(last, code, debug)] = peer.goaways.as_slice() else {
        panic!("{context}: not one GOAWAY: {:?}", peer.goaways);
    };
    assert_eq!(*code, ENHANCE_YOUR_CALM, "{context}: {:?}", peer.goaways);
    assert_eq!(
        debug, "too_many_internal_resets",
        "{context}: {:?}",
        peer.goaways
    );

    // The server is whole: the other connection is served, and so is a new one.
    stats(&runtime, &mut other).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    let mut later = Peer::connect(server.addr, "a connection after the ended one");
    served(&mut later, context);

    drop((later, other, runtime));
    let log = server.log();
    server.stop_cleanly(context);
    println!(
        "load: {context}: 1 024 resets, a served call, then on stream {over} a GOAWAY (last stream {last}, code \
         {code:#x}, {debug:?}) and {ending}; the log before the stop:\n{log}"
    );
}

/// A gRPC `Stats` whose header block carries `fillers` more fields `a: b`, each 34 bytes of header list (RFC 9113
/// §6.5.2: the name, the value, and 32) and five bytes of the block, so a list over the limit fits one frame.
fn stats_with_fillers(peer: &mut Peer, fillers: usize) -> u32 {
    let mut fields = vec![("content-type", "application/grpc"), ("te", "trailers")];
    fields.extend(std::iter::repeat_n(("a", "b"), fillers));
    let block = block(POST, "/persia.v1.PersiaService/Stats", &fields);
    let stream = peer.request(&block, false);
    peer.send(stream, &prefixed(&[]), true);
    stream
}

/// A request whose header list is over 16 384 bytes (SPEC §12.2 "Load limits": "a call over it fails with no
/// status of the service"). On the wire, read by a raw peer: the transport answers the stream itself, HTTP 431
/// with no gRPC status and no request id, and the connection stays and serves the next call. A list under the
/// limit, 400 such fields, is served. And what a client of the generated code reads for a 20 000-byte metadata
/// value is recorded: a status its own transport made, not one the service answered. The server serves on.
#[test]
fn a_header_list_over_the_limit_fails_the_call_with_no_status_of_the_service() {
    let context = "a header list over 16 384 bytes";
    let (_dir, server) = started(&[], context);

    let mut peer = Peer::connect(server.addr, context);
    // 400 fields are 13 600 bytes of list beside the call's own headers: under the limit.
    let under = stats_with_fillers(&mut peer, 400);
    let status = peer.answer(under).status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
    // 500 fields are 17 000 bytes: over it.
    let over = stats_with_fillers(&mut peer, 500);
    let answer = peer.answer(over);
    let names: Vec<&str> = answer
        .fields
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        answer.fields.first(),
        Some(&(":status".to_owned(), "431".to_owned())),
        "{context}: {answer:?}"
    );
    assert!(
        !names.contains(&"grpc-status") && !names.contains(&REQUEST_ID),
        "{context}: {answer:?}"
    );
    assert!(answer.data.is_empty(), "{context}: {answer:?}");
    // The call failed, not its connection.
    served(&mut peer, context);
    assert!(peer.goaways.is_empty(), "{context}: {:?}", peer.goaways);

    // The generated client, with one metadata value of 20 000 bytes.
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let mut call = tonic::Request::new(proto::StatsRequest {});
    let filler = "a".repeat(20_000).parse().unwrap();
    call.metadata_mut().insert("x-filler", filler);
    let failed = runtime.within(LIMIT, client.stats(call)).unwrap_err();
    assert!(!answered(&failed), "{context}: {failed:?}");
    assert_eq!(error_code(&failed), None, "{context}: {failed:?}");
    assert_eq!(request_id(failed.metadata()), None, "{context}: {failed:?}");
    // The same client is served next, and so is the raw peer.
    stats(&runtime, &mut client).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    served(&mut peer, context);

    drop((peer, client, runtime));
    server.stop_cleanly(context);
    println!(
        "load: {context}: the raw peer read {:?}; the generated client read {:?}: {:?}",
        answer.fields,
        failed.code(),
        failed.message()
    );
}

/// The health checks on the binary, over HTTP/1.1 (SPEC §12.2 "Health"; ROADMAP 13.0.9): a serving server answers
/// `GET` and `HEAD` of `/livez` and of `/readyz` with 200 and no body, any other method with 405 and
/// `allow: GET, HEAD`, and the gRPC service beside them serves on. Over HTTP/2 the same two paths answer 200.
#[test]
fn the_health_checks_of_a_serving_server_answer_over_http1() {
    let context = "health";
    let (_dir, server) = started(&[], context);
    let addr = server.addr;

    for path in ["/livez", "/readyz"] {
        for method in ["GET", "HEAD"] {
            let (status, answer) = probe(addr, method, path, context);
            assert_eq!(status, 200, "{context}: {method} {path}: {answer:?}");
        }
        for method in ["POST", "PUT", "DELETE"] {
            let (status, answer) = probe(addr, method, path, context);
            assert_eq!(status, 405, "{context}: {method} {path}: {answer:?}");
            assert!(
                answer
                    .to_ascii_lowercase()
                    .contains("\r\nallow: get, head\r\n"),
                "{context}: {method} {path}: {answer:?}"
            );
        }
    }

    let mut peer = Peer::connect(addr, context);
    served(&mut peer, context);
    for path in ["/livez", "/readyz"] {
        assert_eq!(health_over_http2(&mut peer, path, context), "200", "{path}");
    }
    served(&mut peer, context);

    drop(peer);
    server.stop_cleanly(context);
}

/// The head of the next answer on an HTTP/1.1 connection that stays open, up to its empty line; or how the
/// connection ended before a whole head came.
fn next_head(stream: &mut TcpStream) -> Result<String, &'static str> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) => return Err("the end of its stream"),
            Ok(_) => head.extend_from_slice(&byte),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
                ) =>
            {
                return Err("a reset");
            }
            Err(err) => panic!("no answer and no end: {err}"),
        }
    }
    Ok(String::from_utf8(head).unwrap())
}

const KEPT_ALIVE: &[u8] = b"GET /readyz HTTP/1.1\r\nhost: persia\r\n\r\n";

/// Readiness during a stop (SPEC §12.2 "Health": 503 "once the stop began (§14; the listener is closed then, so
/// only a connection that is already open can ask)"). A raw HTTP/2 peer that never acknowledges the shutdown's
/// PING holds the stop and may still open streams: after the server's GOAWAY, its `/readyz` answers 503 and its
/// `/livez` 200. An HTTP/1.1 connection that was kept alive since before the signal is asked too: it never reads
/// a 200; whether it reads a 503 or its end (the transport closes an idle HTTP/1 connection at the stop) is
/// printed, not asserted, since the signal reaches each connection's task by itself.
///
/// The peers end their connections within the stop's bound of 5 s, so the server exits 0; the warning of the
/// bound is not asserted, since a machine that stalls this test for 5 s would get it.
#[test]
fn readiness_is_503_once_the_stop_began_on_a_connection_that_was_open() {
    let context = "health during the stop";
    let (_dir, mut server) = started(&[], context);
    let addr = server.addr;

    let mut kept = TcpStream::connect(addr).unwrap();
    kept.set_read_timeout(Some(LIMIT)).unwrap();
    kept.write_all(KEPT_ALIVE).unwrap();
    let head = next_head(&mut kept).unwrap_or_else(|ending| panic!("{context}: {ending}"));
    assert_eq!(status_of(&head, context), 200, "{context}: {head:?}");

    let mut holder = Peer::connect(addr, context);
    holder.acknowledges_pings = false;
    served(&mut holder, context);
    assert_eq!(health_over_http2(&mut holder, "/readyz", context), "200");

    server.signal("-TERM");
    holder.until_goaway();

    // The connection that was kept alive: a write to a connection the server closed may fail, and then the read
    // tells how it ended.
    let wrote = kept.write_all(KEPT_ALIVE);
    let over_http1 = match next_head(&mut kept) {
        Ok(head) => {
            assert_eq!(
                status_of(&head, context),
                503,
                "{context}: after the stop began: {head:?}"
            );
            "503".to_owned()
        }
        Err(ending) => format!("no answer, {ending} (the write: {wrote:?})"),
    };

    for _ in 0..3 {
        assert_eq!(
            health_over_http2(&mut holder, "/readyz", context),
            "503",
            "{context}"
        );
        assert_eq!(
            health_over_http2(&mut holder, "/livez", context),
            "200",
            "{context}"
        );
    }

    drop((holder, kept));
    let exit = server.exit();
    let log = server.log();
    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(
        log.contains("stopped") && !log.contains("panicked"),
        "{context}: {log}"
    );
    println!(
        "load: {context}: /readyz over HTTP/2 answered 503 and /livez 200; the kept-alive HTTP/1.1 connection \
         read: {over_http1}"
    );
}

/// SPEC §12.2 "Health": over HTTP/1.1 the server answers its two health checks and nothing else. A well-formed
/// `CreateCollection` posted over HTTP/1.1, with gRPC's content type or with one a web page may send, is refused
/// with 505 and creates nothing: the transport's library would run it, since it checks neither the version nor the
/// content type (found in the review of part 38).
#[test]
fn a_call_over_http1_is_refused_and_writes_nothing() {
    let context = "a call over HTTP/1.1";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);

    // One gRPC message: the five-byte prefix, then field 1 (`schema_json`) of a `CreateCollectionRequest`.
    let schema = r#"{"name": "posted", "fields": {}}"#;
    let mut message = vec![0x0a, u8::try_from(schema.len()).unwrap()];
    message.extend_from_slice(schema.as_bytes());
    let mut body = vec![0];
    body.extend_from_slice(&u32::try_from(message.len()).unwrap().to_be_bytes());
    body.extend_from_slice(&message);

    for content_type in ["application/grpc", "text/plain"] {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let head = format!(
            "POST /persia.v1.PersiaService/CreateCollection HTTP/1.1\r\nhost: persia\r\n\
             content-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
        let mut answer = String::new();
        // The server may close before it read the body: what it sent first is the answer.
        let _ = stream.read_to_string(&mut answer);
        assert_eq!(
            status_of(&answer, context),
            505,
            "{context}, {content_type}: {answer:?}"
        );
        assert!(
            !answer.to_ascii_lowercase().contains("grpc-status"),
            "{context}, {content_type}: the service answered: {answer:?}"
        );
    }
    // A `GET` of a call's path, and of any path that is no health check.
    for target in ["/persia.v1.PersiaService/Stats", "/"] {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let head = format!("GET {target} HTTP/1.1\r\nhost: persia\r\nconnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert_eq!(
            status_of(&answer, context),
            505,
            "{context}, {target}: {answer:?}"
        );
    }

    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let listed = runtime
            .within(
                LIMIT,
                client.list_collections(proto::ListCollectionsRequest { min_seq: 0 }),
            )
            .unwrap()
            .into_inner();
        assert_eq!(
            listed.names,
            Vec::<String>::new(),
            "{context}: a collection was created"
        );
    }
    server.stop_cleanly(context);
}

/// `--request-timeout 1` on the binary, for a unary call (SPEC §12.2 "Load limits"; ROADMAP 13.0.41's [T]): a call
/// whose message never comes is ended about a second after its headers, `DEADLINE_EXCEEDED` with
/// `PERSIA_CANCELLED` and a request id, and gives its place back. With `--max-concurrent-requests 1` that place is
/// the only one: a call on another connection is refused while the first is open, and served once it was ended. A
/// call whose message came and whose stream never ends is ended the same way, and the connection of both serves
/// the next call.
///
/// Real time, by design: about a second for each of the two timeouts. The clocks start before the headers are
/// sent, so a call cannot seem to end early; 15 s is the ceiling for a loaded machine.
#[test]
fn a_unary_call_whose_request_never_arrives_is_ended_at_the_request_timeout() {
    let context = "--request-timeout 1, a unary call";
    let flags = ["--request-timeout", "1", "--max-concurrent-requests", "1"];
    let (_dir, server) = started(&flags, context);
    let runtime = support::Runtime::new();
    let mut other = runtime.client(server.addr);
    let ceiling = Duration::from_secs(15);
    let timeout = Duration::from_secs(1);
    let mut peer = Peer::connect(server.addr, context);
    let empty_message = prefixed(&[]);

    for (what, message) in [
        ("headers and no message", None),
        ("a message and no end of the stream", Some(&empty_message)),
    ] {
        let what = format!("{context}: {what}");
        // The call holds the one place once the service was called with its headers: another call is refused.
        // An attempt that showed no refusal is ended by the server, refused or timed out, and made again.
        let mut attempt = 0;
        let (began, stream, refused) = loop {
            let began = Instant::now();
            let stream = peer.open("Commit", None);
            if let Some(message) = message {
                peer.send(stream, message, false);
            }
            if let Some(refused) = refused_within(&runtime, &mut other, timeout / 2) {
                break (began, stream, refused);
            }
            attempt += 1;
            assert!(
                attempt < ATTEMPTS,
                "{what}: the open call never held its place"
            );
            let lost = peer.answer(stream).status(&what);
            assert!(
                matches!(
                    error_code(&lost),
                    Some("PERSIA_TRANSIENT" | "PERSIA_CANCELLED")
                ),
                "{what}: {lost:?}"
            );
            peer.end_refused(stream);
        };
        assert_eq!(
            error_code(&refused),
            Some("PERSIA_TRANSIENT"),
            "{what}: the open call holds no place: {refused:?}"
        );

        let ended = peer.answer(stream).status(&what);
        let took = began.elapsed();
        assert_eq!(ended.code(), Code::DeadlineExceeded, "{what}: {ended:?}");
        assert_eq!(
            error_code(&ended),
            Some("PERSIA_CANCELLED"),
            "{what}: {ended:?}"
        );
        assert!(
            is_generated(&request_id(ended.metadata()).unwrap()),
            "{what}: {ended:?}"
        );
        assert_eq!(
            ended.message(),
            "waited more than 1 s for the call's request (--request-timeout)",
            "{what}"
        );
        assert!(
            (timeout..ceiling).contains(&took),
            "{what}: ended after {took:?}"
        );
        // The place is given back.
        stats(&runtime, &mut other).unwrap_or_else(|status| panic!("{what}: {status:?}"));
    }

    // The connection of the two calls still serves: a whole call is answered.
    let whole = peer.call("Commit", None, &empty_message).status(context);
    assert_eq!(whole.code(), Code::Ok, "{context}: {whole:?}");
    drop((peer, other, runtime));
    server.stop_cleanly(context);
}

/// The open descriptors of the process `pid`: the entries of `/proc/<pid>/fd`.
pub(super) fn descriptors(pid: u32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .count()
}

/// One peer that connects and calls in a loop until `stop`: each connection sends one `Stats`, reads its answer and
/// is dropped. Every place of the limit is held, so each of its connections is one of the reserve, and its call is
/// refused for the limit. Returns the calls refused, and the connections that ended with no answer (the reserve
/// closes a connection a second after its accept, whatever it is doing).
fn connecting_in_a_loop(
    addr: SocketAddr,
    me: usize,
    stop: &std::sync::atomic::AtomicBool,
    calls: &AtomicUsize,
) -> (usize, usize) {
    let context = format!("the peer {me} that connects in a loop");
    let (mut refused, mut unanswered) = (0, 0);
    while !stop.load(Ordering::SeqCst) {
        let mut peer = Peer::connect(addr, &context);
        let stream = peer.open("Stats", None);
        peer.send(stream, &prefixed(&[]), true);
        match peer.answer_or_the_end(stream) {
            Some(answer) => {
                assert_refused_for_the_reserve(&answer.status(&context), &context);
                refused += 1;
            }
            None => unanswered += 1,
        }
        calls.fetch_add(1, Ordering::SeqCst);
    }
    (refused, unanswered)
}

/// `checks` rounds of both health checks over HTTP/1.1 at `addr`, each answered 200 within 15 s (the ceiling of
/// the scenario that calls this), with a `Stats` served on one of the `held` connections after each round, and
/// `sample` called after each check: the slowest check.
fn checked_beside(
    addr: SocketAddr,
    held: &mut [Peer],
    checks: usize,
    sample: &dyn Fn(),
    context: &str,
) -> Duration {
    let mut slowest = Duration::ZERO;
    for check in 0..checks {
        for path in ["/livez", "/readyz"] {
            let began = Instant::now();
            let status = health(addr, path, context);
            let took = began.elapsed();
            assert_eq!(status, 200, "{context}: check {check} of {path}");
            assert!(
                took < Duration::from_secs(15),
                "{context}: check {check} of {path} took {took:?}"
            );
            slowest = slowest.max(took);
            sample();
        }
        let peer = check % held.len();
        served(held.get_mut(peer).unwrap(), context);
    }
    slowest
}

/// The health checks' reserve under churn, on the binary (SPEC §12.2 "Load limits" and "Health"; ROADMAP 13.0.44):
/// `--max-connections 4` with all four places held by clients that stay, and 24 peers that connect, call and
/// leave in a loop, so the reserve of 8 is taken again as fast as it comes free. Twenty times over, `/livez` and
/// `/readyz` over HTTP/1.1 are each answered 200, within 15 s (this test's ceiling: a check waits in the listen
/// queue behind the peers, for a place of the reserve); the four held connections are served between the checks;
/// every call of the churning peers is refused for the limit, none served; and the server never holds more
/// descriptors than it did with its four connections alone, plus the 8 of the reserve (§12.2: "the server holds
/// at most `--max-connections` plus 8 connections"), counted in `/proc/<pid>/fd` by a thread that samples
/// throughout and after every check.
#[test]
fn the_reserve_answers_the_health_checks_under_peers_that_connect_and_call_in_a_loop() {
    const HELD: usize = 4;
    const CHURNING: usize = 24;
    const CHECKS: usize = 20;
    const RESERVE: usize = 8;
    let context = "--max-connections 4 under churn";
    let (_dir, server) = started(&["--max-connections", "4"], context);
    let pid = server.process.child.id();
    let addr = server.addr;

    let mut held: Vec<Peer> = (0..HELD)
        .map(|n| Peer::connect(addr, &format!("the held connection {n}")))
        .collect();
    for peer in &mut held {
        served(peer, context);
    }
    // At the limit, and no connection of the reserve has existed yet, so none is on its way out: the count that
    // the ceiling is from. Then one check on the reserve, alone.
    let at_the_limit = descriptors(pid);
    assert_eq!(health(addr, "/livez", context), 200, "{context}");
    let ceiling = at_the_limit + RESERVE;

    let stop = std::sync::atomic::AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let most = AtomicUsize::new(at_the_limit);
    let sample = || {
        most.fetch_max(descriptors(pid), Ordering::SeqCst);
    };
    let mut slowest = Duration::ZERO;
    let (refused, unanswered, sampled) = std::thread::scope(|scope| {
        let churning: Vec<_> = (0..CHURNING)
            .map(|me| {
                let (stop, calls) = (&stop, &calls);
                scope.spawn(move || connecting_in_a_loop(addr, me, stop, calls))
            })
            .collect();
        let counting = scope.spawn(|| {
            let mut taken = 0_usize;
            while !stop.load(Ordering::SeqCst) {
                sample();
                taken += 1;
                // The pace of the samples, not a wait for anything.
                std::thread::sleep(Duration::from_micros(500));
            }
            taken
        });
        // The checks begin under churn: every peer has made a call.
        let began = Instant::now();
        while calls.load(Ordering::SeqCst) < 2 * CHURNING && began.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(1));
        }
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert!(
                calls.load(Ordering::SeqCst) >= 2 * CHURNING,
                "{context}: the peers made {} calls",
                calls.load(Ordering::SeqCst)
            );
            slowest = checked_beside(addr, &mut held, CHECKS, &sample, context);
        }));
        // The peers end also when a check failed: the scope joins them.
        stop.store(true, Ordering::SeqCst);
        let (mut refused, mut unanswered) = (0, 0);
        for peer in churning {
            let (r, u) = peer
                .join()
                .unwrap_or_else(|_| panic!("{context}: a peer that connects in a loop failed"));
            refused += r;
            unanswered += u;
        }
        let sampled = counting.join().unwrap();
        if let Err(panic) = checked {
            std::panic::resume_unwind(panic);
        }
        (refused, unanswered, sampled)
    });

    let most = most.load(Ordering::SeqCst);
    assert!(
        most <= ceiling,
        "{context}: {most} descriptors, over the {at_the_limit} of the limit's connections plus the reserve's \
         {RESERVE}"
    );
    assert!(
        refused >= CHURNING,
        "{context}: {refused} calls refused, {unanswered} connections ended unanswered"
    );
    for peer in &mut held {
        served(peer, context);
    }
    drop(held);
    server.stop_cleanly(context);
    println!(
        "load: {context}: {CHECKS} checks of each path answered 200, the slowest in {slowest:?}; {refused} calls \
         of {CHURNING} peers refused, {unanswered} connections ended unanswered; at most {most} descriptors in \
         {sampled} samples, {at_the_limit} at the limit alone (ceiling {ceiling})"
    );
}

/// SPEC §12.2 "Errors" (ROADMAP 13.0.42): a client's own deadline, `grpc-timeout`, is timed by the server's
/// transport, tonic, around every call. When it passes, the transport drops the call and answers `CANCELLED`,
/// "Timeout expired", with none of the service's keys: no `persia-error-code`, no `x-request-id` although the call
/// named one, and for a `Put` stream no `persia-put-count`.
///
/// On the binary, by a raw peer. The generated client times the same header itself and makes the same status for
/// its caller, so what it reads does not show what the server sent (the tests of `grpc`'s `load` are of the
/// server's side effects: the place given back, the write that started and is applied). This peer keeps no timer
/// and resets nothing: it sends the header and reads the server's frames.
///
/// Two calls that cannot end by themselves: a `Put` stream with one message that is never ended, and a `Stats`
/// whose message never comes. Each is answered no sooner than its deadline of 300 ms. Afterwards the connection is
/// whole, and a call with no deadline on it is answered by the service, with its id.
#[test]
fn a_passed_grpc_timeout_is_answered_by_the_servers_transport_with_none_of_the_services_keys() {
    let context = "a passed grpc-timeout";
    let deadline = Duration::from_millis(300);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    runtime
        .within(LIMIT, client.create_collection(named("notes")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));

    let mut peer = Peer::connect(server.addr, context);
    let message = prefixed(&put_request("notes", &[bare("a")]));
    let mut waited = Vec::new();
    for (method, id, message) in [
        ("Put", "timed-put", Some(&message)),
        ("Stats", "timed-stats", None),
    ] {
        let context = format!("{context}: {method}");
        let began = Instant::now();
        let stream = peer.open_with(method, Some(id), &[("grpc-timeout", "300m")]);
        if let Some(message) = message {
            peer.send(stream, message, false);
        }
        let status = peer.answer(stream).status(&context);
        let after = began.elapsed();
        assert_eq!(status.code(), Code::Cancelled, "{context}: {status:?}");
        assert_eq!(status.message(), "Timeout expired", "{context}: {status:?}");
        for key in [ERROR_CODE, REQUEST_ID, PUT_COUNT] {
            assert!(
                status.metadata().get(key).is_none(),
                "{context}: the transport's answer has {key}: {status:?}"
            );
        }
        assert!(
            after >= deadline,
            "{context}: answered {after:?} after its headers, before its deadline"
        );
        waited.push(after);
    }

    // The connection is whole, and the service answers on it: a call with no deadline has its id.
    let next = peer
        .call("Stats", Some("after"), &prefixed(&[]))
        .status(context);
    assert_eq!(next.code(), Code::Ok, "{context}: {next:?}");
    assert_eq!(
        next.metadata()
            .get(REQUEST_ID)
            .map(|id| id.to_str().unwrap()),
        Some("after"),
        "{context}: {next:?}"
    );
    println!(
        "load: {context}: the transport answered CANCELLED after {waited:?} (deadline {deadline:?})"
    );
    drop((peer, client, runtime));
    server.stop_cleanly(context);
}
