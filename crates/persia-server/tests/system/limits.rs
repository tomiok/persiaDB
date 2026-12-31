//! The message limits of the binary, started with its flags (SPEC §12.2 "Message sizes", "Calls", "Errors", §14;
//! ROADMAP 13.0.12), and the filter nesting bound through it (SPEC §7.1.2 to §7.1.4; ROADMAP 13.0.32).
//!
//! `tests/grpc/limits.rs` and `sizes.rs` hold each limit to the byte, in process; `tests/cli.rs` holds the flags'
//! values (a bad one exits 2) and both ends of their range. Here the process is the binary's, and the scenarios are
//! the ones a process has: a raw peer that declares a length and sends nothing ([`peer`](super::peer)), a kill
//! after a refusal, a restart under another limit, load beside a refusal, and the stop.
//!
//! Every refusal for a size is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, and every message is written out.

use std::sync::atomic::AtomicBool;

use super::peer::{Answer, Peer, of_a_collection_and_an_id, prefix, prefixed, put_request};
use super::resources::peak_resident_kb;
use super::*;

const REQUEST_FLAG: &str = "--max-request-bytes";
const RESPONSE_FLAG: &str = "--max-response-bytes";

/// A lowered limit: a message of it is built at no cost, and it is above the flags' floor.
const LOWERED: u32 = 4_096;

/// A `notes` whose documents hold one stored value, `s`: what fills a message or a response to a size.
const STORED: &str = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#;

/// The ten unary calls of the protocol: every call but `Put`.
const UNARY: [&str; 10] = [
    "CreateCollection",
    "ListCollections",
    "DropCollection",
    "Delete",
    "Get",
    "Search",
    "PutBlob",
    "GetBlob",
    "Commit",
    "Stats",
];

/// The binary over `db` with these size flags, each a flag and its bytes.
fn limited(db: &Path, flags: &[(&str, u32)], context: &str) -> Server {
    let mut command = command(db);
    for (flag, bytes) in flags {
        command.args([*flag, &bytes.to_string()]);
    }
    Server::launch(command).unwrap_or_else(|(exit, log)| {
        panic!("{context}: the server ended ({exit}) before it listened:\n{log}")
    })
}

/// The service's refusal of a request message over a request limit of `max` bytes (SPEC §12.2).
fn too_long(max: u32) -> String {
    format!(
        "a request message longer than {max} bytes: the server reads at most that (--max-request-bytes)"
    )
}

/// A limit of the service's own: `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, this whole message, and one request id.
#[track_caller]
fn assert_limit(status: &Status, message: &str, context: &str) {
    assert_eq!(
        status.code(),
        Code::ResourceExhausted,
        "{context}: {status:?}"
    );
    assert_eq!(
        error_code(status),
        Some("PERSIA_LIMIT"),
        "{context}: {status:?}"
    );
    assert_eq!(status.message(), message, "{context}");
    assert!(
        request_id(status.metadata()).is_some(),
        "{context}: no request id: {status:?}"
    );
}

/// `message` as a request that carries the client's own request id.
fn with_id<T>(message: T, id: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert(REQUEST_ID, id.parse().unwrap());
    request
}

/// The message `build` makes of a filler of some length, such that it encodes to exactly `target` bytes.
#[track_caller]
fn sized<M>(target: usize, build: impl Fn(usize) -> M, measure: impl Fn(&M) -> usize) -> M {
    let mut filler = target;
    for _ in 0..8 {
        let message = build(filler);
        let encoded = measure(&message);
        if encoded == target {
            return message;
        }
        filler = (filler + target).checked_sub(encoded).unwrap();
    }
    panic!("no message of exactly {target} bytes");
}

/// The text of the document `id` of [`STORED`] with a string of `filler` bytes: what `Get` returns for it too.
fn stored(id: &str, filler: usize) -> String {
    format!(r#"{{"id":"{id}","s":"{}"}}"#, "f".repeat(filler))
}

/// One `Put` message for `notes` of exactly `target` bytes: the document `id`, whose string fills the message.
fn put_of(target: usize, id: &str) -> proto::PutRequest {
    sized(
        target,
        |filler| putting("notes", vec![stored(id, filler)]),
        persia_proto::encoded_len,
    )
}

/// A `Get` of `notes` of exactly `target` bytes: its id fills the message, and no document has such an id.
fn get_of(target: usize) -> proto::GetRequest {
    sized(
        target,
        |filler| getting("notes", &"i".repeat(filler)),
        persia_proto::encoded_len,
    )
}

fn create(runtime: &support::Runtime, client: &mut Client, schema_json: &str, context: &str) {
    let request = proto::CreateCollectionRequest {
        schema_json: schema_json.to_owned(),
    };
    runtime
        .within(LIMIT, client.create_collection(request))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
}

/// A `Put` stream of `messages` with the request id `id`: the status of its refusal.
#[track_caller]
fn refused_put(
    runtime: &support::Runtime,
    client: &mut Client,
    messages: Vec<proto::PutRequest>,
    id: &str,
) -> Status {
    runtime
        .within(LIMIT, client.put(with_id(support::sent(messages), id)))
        .unwrap_err()
}

/// The lowered half of the flags' scenario: at `--max-request-bytes 4096` a unary message and a `Put` message of
/// 4 096 bytes are served, and one of 4 097 is refused, in a stream as its first message and as a later one.
fn lowered_flags_bound_a_unary_call_and_a_stream(server: &Server, context: &str) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    create(&runtime, &mut client, STORED, context);

    let got = runtime.within(LIMIT, client.get(get_of(4_096))).unwrap();
    assert_eq!(got.into_inner().document_json, None, "{context}");
    let refused = runtime
        .within(LIMIT, client.get(with_id(get_of(4_097), "flags-get")))
        .unwrap_err();
    assert_limit(&refused, &too_long(4_096), context);
    assert_eq!(request_id(refused.metadata()).as_deref(), Some("flags-get"));
    assert_eq!(put_count(&refused), None, "{context}: {refused:?}");

    // Exactly the limit, twice in one stream: put.
    let exact = vec![put_of(4_096, "exact1"), put_of(4_096, "exact2")];
    put(&runtime, &mut client, exact).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    // The first message is a byte over: a count of 0.
    let first = vec![put_of(4_097, "first"), putting("notes", vec![bare("next")])];
    let refused = refused_put(&runtime, &mut client, first, "flags-put-first");
    assert_limit(&refused, &too_long(4_096), context);
    assert_eq!(put_count(&refused), Some("0"), "{context}: {refused:?}");
    assert_eq!(
        request_id(refused.metadata()).as_deref(),
        Some("flags-put-first")
    );
    // A later message is a byte over: the count of the two documents before it.
    let later = vec![
        putting("notes", vec![bare("one")]),
        put_of(4_096, "two"),
        put_of(4_097, "over"),
        putting("notes", vec![bare("after")]),
    ];
    let refused = refused_put(&runtime, &mut client, later, "flags-put-later");
    assert_limit(&refused, &too_long(4_096), context);
    assert_eq!(put_count(&refused), Some("2"), "{context}: {refused:?}");
    assert_eq!(
        request_id(refused.metadata()).as_deref(),
        Some("flags-put-later")
    );
}

/// The raised half: at `--max-request-bytes 18874368` (18 MiB) a message over the default limit is served, one of
/// the raised limit too, and one a byte longer is refused with a message that names the raised limit.
fn raised_flags_serve_a_message_over_the_default(server: &Server, context: &str) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    for served in [17_825_793, 18_874_368] {
        let got = runtime
            .within(LIMIT, client.get(get_of(served)))
            .unwrap_or_else(|status| panic!("{context}: a message of {served} bytes: {status:?}"));
        assert_eq!(got.into_inner().document_json, None, "{context}");
    }
    let refused = runtime
        .within(LIMIT, client.get(get_of(18_874_369)))
        .unwrap_err();
    assert_limit(&refused, &too_long(18_874_368), context);
    assert!(!refused.message().contains("18874369"), "{refused}");
    // In a stream: the count of the message before it.
    let messages = vec![
        putting("notes", vec![bare("raised")]),
        put_of(18_874_369, "large"),
    ];
    let refused = refused_put(&runtime, &mut client, messages, "flags-put-raised");
    assert_limit(&refused, &too_long(18_874_368), context);
    assert_eq!(put_count(&refused), Some("1"), "{context}: {refused:?}");
}

/// SPEC §14 and §12.2 "Message sizes", the flags end to end: the binary started with `--max-request-bytes` lowered
/// serves a message of the limit and refuses one a byte longer, in a unary call and in a `Put` stream, as its first
/// message (`persia-put-count: 0`) and as a later one (the count of the documents before it), each time
/// `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, the client's `x-request-id` and a message that names the flag's value.
/// The same file under a raised flag serves a message the default would refuse. What the streams put before a
/// refusal is in the file after each stop, and nothing of a refused message is.
#[test]
fn the_size_flags_of_the_binary_bound_a_unary_call_and_a_put_stream() {
    let context = "flags";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");

    let flags = [(REQUEST_FLAG, LOWERED), (RESPONSE_FLAG, LOWERED)];
    let server = limited(&path, &flags, context);
    lowered_flags_bound_a_unary_call_and_a_stream(&server, context);
    server.stop_cleanly(context);

    let server = limited(&path, &[(REQUEST_FLAG, 18_874_368)], context);
    raised_flags_serve_a_message_over_the_default(&server, context);
    server.stop_cleanly(context);

    verify(&path, context);
    let found = on_disk(&path);
    let notes = found.collection("notes").unwrap();
    for id in ["exact1", "exact2", "one", "two", "raised"] {
        let text = notes.get_json(id).unwrap();
        assert!(text.is_some(), "{context}: {id:?} was put and is not there");
    }
    for id in ["first", "next", "over", "after", "large"] {
        let text = notes.get_json(id).unwrap();
        assert_eq!(text, None, "{context}: {id:?} of a refused stream");
    }
}

/// A server at `--max-request-bytes 4096` with the collection `notes` of `schema_json`.
fn lowered_with_notes(db: &Path, schema_json: &str, context: &str) -> Server {
    let server = limited(db, &[(REQUEST_FLAG, LOWERED)], context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    create(&runtime, &mut client, schema_json, context);
    server
}

/// The answer of a raw `Put` stream that the server refused for a message's size, with this count.
#[track_caller]
fn assert_put_refused(answer: &Answer, count: &str, context: &str) -> Status {
    let status = answer.status(context);
    assert_limit(&status, &too_long(LOWERED), context);
    assert_eq!(put_count(&status), Some(count), "{context}: {status:?}");
    assert!(answer.data.is_empty(), "{context}: a response message");
    status
}

/// The documents `present` are in `notes` and the documents `absent` are not, as `Get` reads them on a new
/// connection, which a `Put` and a `Stats` then use too: the server serves.
fn assert_serving_with(server: &Server, present: &[&str], absent: &[&str], context: &str) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    for id in present {
        let found = get(&runtime, &mut client, "notes", id).unwrap();
        assert!(
            found.is_some(),
            "{context}: {id:?} was put and is not there"
        );
    }
    for id in absent {
        let found = get(&runtime, &mut client, "notes", id).unwrap();
        assert_eq!(found, None, "{context}: {id:?} of a refused message");
    }
    let then = putting("notes", vec![bare("then")]);
    put(&runtime, &mut client, vec![then]).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    let found = get(&runtime, &mut client, "notes", "then").unwrap();
    assert_eq!(found, Some(bare("then")), "{context}");
    stats(&runtime, &mut client).unwrap_or_else(|status| panic!("{context}: {status:?}"));
}

/// SPEC §12.2 "Message sizes": "A request message over it is refused from its declared length, before its body is
/// read". A raw peer sends the five bytes of a prefix that declares more than `--max-request-bytes 4096` and then
/// nothing: no body, and no end of its stream. The server answers each call at once, every unary call and `Put`
/// alike, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, the peer's request id and the service's message; for 4 097
/// bytes declared and for 4 294 967 295. A `Put` answers with its count: 0 for a first message, and the documents
/// of the whole message before the prefix. The prefix may come in three frames.
#[test]
fn a_prefix_over_the_limit_is_refused_with_nothing_sent_after_it() {
    let context = "a prefix alone";
    let dir = tempfile::tempdir().unwrap();
    let server = lowered_with_notes(&dir.path().join("app.persia"), STORED, context);
    let mut peer = Peer::connect(server.addr, context);

    for method in UNARY {
        for declared in [4_097, u32::MAX] {
            let what = format!("{context}: {method}, {declared} bytes declared");
            let id = format!("prefix-{method}-{declared}");
            let stream = peer.open(method, Some(&id));
            peer.send(stream, &prefix(declared), false);
            let answer = peer.answer(stream);
            let status = answer.status(&what);
            assert_limit(&status, &too_long(LOWERED), &what);
            assert_eq!(request_id(status.metadata()).as_deref(), Some(id.as_str()));
            assert_eq!(put_count(&status), None, "{what}: {status:?}");
            assert!(answer.data.is_empty(), "{what}: a response message");
        }
    }

    // `Put`, the prefix as the stream's first bytes: a count of 0, and an id the server made.
    for declared in [4_097, u32::MAX] {
        let stream = peer.open("Put", None);
        peer.send(stream, &prefix(declared), false);
        let status = assert_put_refused(&peer.answer(stream), "0", context);
        assert!(is_generated(&request_id(status.metadata()).unwrap()));
    }
    // After a whole message of two documents: their count.
    let kept = [bare("kept1"), bare("kept2")];
    let stream = peer.open("Put", Some("prefix-put-later"));
    peer.send(stream, &prefixed(&put_request("notes", &kept)), false);
    peer.send(stream, &prefix(4_097), false);
    let status = assert_put_refused(&peer.answer(stream), "2", context);
    assert_eq!(
        request_id(status.metadata()).as_deref(),
        Some("prefix-put-later")
    );
    // The prefix of 4 097 bytes (00 00 00 10 01) in three frames.
    let stream = peer.open("Put", None);
    for piece in [&[0_u8][..], &[0, 0], &[0x10, 0x01]] {
        peer.send(stream, piece, false);
    }
    assert_put_refused(&peer.answer(stream), "0", context);

    // The connection that carried them serves a whole call, and so does a new one.
    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    assert_serving_with(&server, &["kept1", "kept2"], &[], context);
    drop(peer);
    server.stop_cleanly(context);
}

/// SPEC §12.2 "Message sizes" and "Calls" ("the server reads none after it. The status ... is sent at once, while
/// the client may still be sending"): a peer sends a `Put` message of 4 109 bytes, over `--max-request-bytes 4096`,
/// cut into DATA frames, and goes on sending after the refusal: the whole body, then the end of its stream. First
/// a whole small message, itself cut into frames of seven bytes, which is put. The stream is answered for the
/// message's size with the count of the first message, nothing of the oversize message is put, and the frames that
/// came after the answer close nothing: the same connection serves the next call.
#[test]
fn an_oversize_message_split_across_frames_is_refused_and_the_rest_of_it_is_ignored() {
    let context = "split";
    let dir = tempfile::tempdir().unwrap();
    let server = lowered_with_notes(&dir.path().join("app.persia"), STORED, context);
    let mut peer = Peer::connect(server.addr, context);

    let small = prefixed(&put_request("notes", &[bare("split-kept")]));
    let over = put_request("notes", &[stored("split-over", 4_073)]);
    assert_eq!(over.len(), 4_109, "{context}: the oversize message");
    let over = prefixed(&over);

    let stream = peer.open("Put", Some("split-put"));
    for piece in small.chunks(7) {
        peer.send(stream, piece, false);
    }
    let mut pieces = over.chunks(1_000).peekable();
    while let Some(piece) = pieces.next() {
        peer.send(stream, piece, pieces.peek().is_none());
    }
    let status = assert_put_refused(&peer.answer(stream), "1", context);
    assert_eq!(request_id(status.metadata()).as_deref(), Some("split-put"));

    // The same in a unary call: a `Get` whose message of 4 109 bytes comes in five frames.
    let get = prefixed(&of_a_collection_and_an_id("notes", &"i".repeat(4_099)));
    assert_eq!(get.len(), 5 + 4_109, "{context}: the oversize Get");
    let stream = peer.open("Get", None);
    let mut pieces = get.chunks(1_000).peekable();
    while let Some(piece) = pieces.next() {
        peer.send(stream, piece, pieces.peek().is_none());
    }
    let status = peer.answer(stream).status(context);
    assert_limit(&status, &too_long(LOWERED), context);

    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    assert_serving_with(&server, &["split-kept"], &["split-over"], context);
    drop(peer);
    server.stop_cleanly(context);
}

/// `whole` on a new stream of `method`, one byte in each DATA frame, the last of which ends the stream. After every
/// 32 frames the peer waits for the acknowledgement of a PING: the transport bounds the small DATA frames it holds
/// that no handler has read yet (h2's `too_many_data_frames`, some 4 100 frames of one byte on this server since ROADMAP 13.0.37, some 2 000
/// before), and a
/// peer that waits is never near it. The peer that does not wait is
/// `one_byte_frames_with_no_pause_end_their_connection_or_are_served`.
fn byte_by_byte(peer: &mut Peer, method: &str, id: &str, whole: &[u8]) -> Answer {
    let stream = peer.open(method, Some(id));
    let mut bytes = whole.iter().enumerate().peekable();
    while let Some((at, byte)) = bytes.next() {
        peer.send(stream, &[*byte], bytes.peek().is_none());
        if at % 32 == 31 {
            peer.round_trip();
        }
    }
    peer.answer(stream)
}

/// SPEC §12.2 "Message sizes": "A message of exactly the limit passes", however it arrives. A `Put` message of
/// exactly 4 096 bytes at `--max-request-bytes 4096`, sent in 4 101 DATA frames of one byte each, is put, and its
/// document reads back; a `Get` of 4 096 bytes sent the same way is answered. A message of 4 097 bytes sent the
/// same way is refused when its fifth byte arrives: the peer sends the five bytes of the prefix, one in each
/// frame, and reads the refusal before it sends a byte of the body.
#[test]
fn a_message_of_exactly_the_limit_sent_byte_by_byte_is_served() {
    let context = "byte by byte";
    let dir = tempfile::tempdir().unwrap();
    let server = lowered_with_notes(&dir.path().join("app.persia"), STORED, context);
    let mut peer = Peer::connect(server.addr, context);

    // The message the generated client would send, as bytes made by hand: the two encodings agree.
    let exact = put_of(4_096, "bytewise");
    let text = exact.documents_json.first().unwrap().clone();
    let exact = put_request("notes", &exact.documents_json);
    assert_eq!(exact.len(), 4_096, "{context}");
    let answer = byte_by_byte(&mut peer, "Put", "bytewise-put", &prefixed(&exact));
    let status = answer.status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
    assert_eq!(
        request_id(status.metadata()).as_deref(),
        Some("bytewise-put")
    );
    // A `PutResponse`: a prefix that declares what follows it.
    let declared = usize::from(*answer.data.get(4).unwrap());
    assert_eq!(answer.data.len(), 5 + declared, "{context}: {answer:?}");

    let get = of_a_collection_and_an_id("notes", &"i".repeat(4_086));
    assert_eq!(get.len(), 4_096, "{context}");
    let answer = byte_by_byte(&mut peer, "Get", "bytewise-get", &prefixed(&get));
    let status = answer.status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");

    // One byte more: refused at the fifth byte, with the body unsent and the stream open.
    let stream = peer.open("Put", Some("bytewise-over"));
    for byte in prefix(4_097) {
        peer.send(stream, &[byte], false);
    }
    assert_put_refused(&peer.answer(stream), "0", context);

    drop(peer);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let found = get_text(&runtime, &mut client, "bytewise", context);
    assert!(found == text, "{context}: not the text that was sent");
    drop((client, runtime));
    server.stop_cleanly(context);
}

/// A characterisation, not a pass-or-fail of one outcome: either outcome passes, and each is held to what it means.
/// The transport's own bound, and what holds on both sides of it (SPEC §12.2 "Load"; ROADMAP 13.0.37). A peer sends a
/// `Put` message of exactly `--max-request-bytes 4096` in 4 101 DATA frames of one byte with no pause. h2 (0.4.21)
/// charges a connection for each DATA frame under 256 bytes that no handler has read yet, and when the charge is
/// over its budget it ends the connection: GOAWAY with `ENHANCE_YOUR_CALM` (11) and the debug data
/// `too_many_data_frames`. So a round ends one of two ways, by how fast the handler read, and the test takes both
/// and prints which:
///
/// - the call is answered, `OK`, and its document is there;
/// - the connection is ended before the message is whole, and nothing of the document is there.
///
/// Either way the server serves the next connection, and stops cleanly at the end. On 2026-12-27, at a connection
/// window of 1 MiB (a budget of 524 288), the four rounds of one run ended both ways: two answered, two cut (one
/// read the GOAWAY, one a reset that overtook it), and the same bound cut a well-formed `Put` stream of small
/// messages (`defects`, `a_put_stream_of_small_messages_sent_faster_than_they_are_written_is_put`). Since ROADMAP
/// 13.0.37 the window is 2 MiB and the budget 1 048 576: these 4 101 frames charge at most 1 045 755 of it, so every
/// round is answered, and the branches for a connection that was ended stay for a transport whose rule moves. A
/// test that still reaches the bound (more than 4 112 unread frames of one byte) is ROADMAP 13.0.39.
#[test]
fn one_byte_frames_with_no_pause_end_their_connection_or_are_served() {
    /// `ENHANCE_YOUR_CALM` (RFC 9113 §7).
    const ENHANCE_YOUR_CALM: u32 = 11;
    let context = "one-byte frames";
    let dir = tempfile::tempdir().unwrap();
    let mut server = lowered_with_notes(&dir.path().join("app.persia"), STORED, context);
    let mut endings: BTreeMap<String, usize> = BTreeMap::new();
    for round in 0..4 {
        let id = format!("flood{round}");
        let message = put_of(4_096, &id);
        let whole = prefixed(&put_request("notes", &message.documents_json));
        let mut peer = Peer::connect(server.addr, context);
        let stream = peer.open("Put", None);
        let mut bytes = whole.iter().peekable();
        while let Some(byte) = bytes.next() {
            // A failed write is the connection's end, which the read below finds.
            if peer
                .try_send(stream, &[*byte], bytes.peek().is_none())
                .is_err()
            {
                break;
            }
        }
        let answer = peer.answer_or_the_end(stream);
        let put = answer.is_some();
        let ending = if let Some(answer) = answer {
            let status = answer.status(context);
            assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
            "answered OK".to_owned()
        } else if let Some((_, code, debug)) = peer.goaways.last() {
            assert_eq!(*code, ENHANCE_YOUR_CALM, "{context}: GOAWAY {debug:?}");
            format!("GOAWAY 11 {debug:?}")
        } else {
            // The server closed a socket that held frames it had not read: the reset overtook its GOAWAY.
            "a reset before a GOAWAY was read".to_owned()
        };
        *endings.entry(ending).or_default() += 1;
        drop(peer);
        assert!(server.is_running(), "{context}: {}", server.log());
        let id = [id.as_str()];
        let (present, absent): (&[&str], &[&str]) = if put { (&id, &[]) } else { (&[], &id) };
        assert_serving_with(&server, present, absent, context);
    }
    println!(
        "limits: {context}: 4 rounds of 4101 DATA frames of one byte with no pause: {endings:?}"
    );
    server.stop_cleanly(context);
}

/// The text of the document `id` of `notes`, which must be there.
#[track_caller]
fn get_text(runtime: &support::Runtime, client: &mut Client, id: &str, context: &str) -> String {
    get(runtime, client, "notes", id)
        .unwrap_or_else(|status| panic!("{context}: Get of {id:?}: {status:?}"))
        .unwrap_or_else(|| panic!("{context}: no document {id:?}"))
}

/// A line of `/proc/<pid>/status` that holds kB: `VmSize`, the address space the process has mapped.
fn mapped_kb(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let mapped = status.lines().find_map(|line| line.strip_prefix("VmSize:"));
    let mapped = mapped.unwrap().trim().trim_end_matches("kB").trim();
    mapped.parse().unwrap()
}

/// Why this machine cannot run the test of the 1 GiB reservations, if it cannot: the kernel must be on its default
/// overcommit (`vm.overcommit_memory` 0), under which one reservation is refused only when it is larger than memory
/// and swap together. Anywhere else the reservation may fail, which ends the server (SPEC §12.2 "Message sizes").
fn cannot_reserve_1_gib() -> Option<String> {
    /// One reservation is 1 GiB; the room above it is for what the machine already uses.
    const NEEDED_KB: u64 = 3 << 20;
    let overcommit = std::fs::read_to_string("/proc/sys/vm/overcommit_memory").unwrap();
    if overcommit.trim() != "0" {
        return Some(format!(
            "vm.overcommit_memory is {}, not 0",
            overcommit.trim()
        ));
    }
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap();
    let kb = |name: &str| -> u64 {
        let line = meminfo.lines().find_map(|line| line.strip_prefix(name));
        line.unwrap()
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .unwrap()
    };
    let total = kb("MemTotal:") + kb("SwapTotal:");
    (total < NEEDED_KB).then(|| format!("memory and swap are {total} kB, under {NEEDED_KB} kB"))
}

/// SPEC §12.2 "Message sizes" and "Load": refusals for size cost the server nothing that lasts. At
/// `--max-request-bytes 4096`, prefixes that declare 4 294 967 295 bytes with nothing after them, on streams that
/// never end: 300 in a row on one connection, a unary call and a `Put` in turn; then 64 open at once on that
/// connection; then one on each of 64 more connections, all open at once. Every one is answered with the
/// service's refusal. Afterwards each of the 65 connections serves a whole call, a new connection serves a write,
/// and the server's peak resident memory (`VmHWM`, as `resources` reads it) is within 64 MiB of what it was
/// before them: a loose ceiling, against a server that keeps something of each refused message, where 428
/// messages of the declared length would be 1.7 TiB.
#[test]
fn many_prefixes_over_the_limit_in_a_row_and_at_once_cost_nothing_that_lasts() {
    const CEILING_KB: u64 = 64 << 10;
    let context = "many prefixes";
    let dir = tempfile::tempdir().unwrap();
    let server = lowered_with_notes(&dir.path().join("app.persia"), STORED, context);
    let pid = server.process.child.id();
    let mut peer = Peer::connect(server.addr, context);
    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    let idle = peak_resident_kb(pid);

    let refused = |peer: &mut Peer, stream: u32, put: bool, what: &str| {
        let answer = peer.answer(stream);
        if put {
            assert_put_refused(&answer, "0", what);
        } else {
            assert_limit(&answer.status(what), &too_long(LOWERED), what);
        }
    };
    let declare = |peer: &mut Peer, put: bool| {
        let stream = peer.open(if put { "Put" } else { "Delete" }, None);
        peer.send(stream, &prefix(u32::MAX), false);
        stream
    };
    for n in 0..300 {
        let stream = declare(&mut peer, n % 2 == 0);
        refused(
            &mut peer,
            stream,
            n % 2 == 0,
            &format!("{context}: in a row, {n}"),
        );
    }
    let open: Vec<u32> = (0..64).map(|n| declare(&mut peer, n % 2 == 0)).collect();
    for (n, stream) in open.into_iter().enumerate() {
        refused(
            &mut peer,
            stream,
            n % 2 == 0,
            &format!("{context}: at once, {n}"),
        );
    }
    let mut peers: Vec<(Peer, u32)> = (0..64)
        .map(|n| {
            let mut peer = Peer::connect(server.addr, context);
            let stream = declare(&mut peer, n % 2 == 0);
            (peer, stream)
        })
        .collect();
    for (n, (peer, stream)) in peers.iter_mut().enumerate() {
        refused(
            peer,
            *stream,
            n % 2 == 0,
            &format!("{context}: connection {n}"),
        );
    }

    for (peer, _) in &mut peers {
        let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
        assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    }
    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    assert_serving_with(&server, &[], &[], context);
    let peak = peak_resident_kb(pid);
    println!(
        "limits: {context}: 428 prefixes of 4294967295 bytes declared at --max-request-bytes 4096, 65 connections: \
         the server's peak resident memory (VmHWM) is {peak} kB, {idle} kB before them"
    );
    assert!(
        peak < idle + CEILING_KB,
        "{context}: a peak of {peak} kB, {idle} kB before the prefixes"
    );
    drop((peer, peers));
    server.stop_cleanly(context);
}

/// Waits until the server has mapped `more_kb` above `before_kb` (`VmSize`): the event of a reservation, which
/// no answer reports. A server that ended, or a wait past [`LIMIT`], fails the test.
fn wait_until_mapped(server: &mut Server, before_kb: u64, more_kb: u64, context: &str) -> u64 {
    let pid = server.process.child.id();
    let started = Instant::now();
    loop {
        assert!(
            server.is_running(),
            "{context}: the server ended:\n{}",
            server.log()
        );
        let mapped = mapped_kb(pid);
        if mapped >= before_kb + more_kb {
            return mapped;
        }
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the server mapped {mapped} kB, {before_kb} kB before the prefixes: the transport did not \
             reserve the declared lengths (SPEC §12.2 says it does)"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// SPEC §12.2 "Message sizes", on the limit at its largest value: "the transport reserves a message's declared
/// length when its five-byte prefix arrives, before any byte of the body. On Linux that reservation took no memory
/// until the bytes came". At `--max-request-bytes 1073741824` a raw peer declares 1 073 741 824 bytes on a `Get` and
/// on a `Put` stream and sends nothing after either prefix. The test waits for the reservations themselves, 2 GiB
/// of address space (`VmSize`; the wait is on at least 1.9 GiB, and is the one way to know that the server read
/// the prefixes: nothing answers them), and then holds the server's peak resident memory (`VmHWM`, as `resources`
/// reads it) to 64 MiB above what it was before them. The bound is loose and stated: the two messages declared
/// are 2 GiB, so a server that touched what it reserved would be over it 32 times. Meanwhile another connection
/// is served, a write among its calls, and the server stops cleanly once the peer is gone.
///
/// Linux, with the kernel's default overcommit: the SPEC's other cases (an allocator that commits what it
/// reserves, a system that refuses the reservation) are not run here either, and on a machine where the
/// reservation could fail the test prints why and runs nothing ([`cannot_reserve_1_gib`]).
#[test]
fn a_declared_1_gib_message_that_never_comes_takes_no_resident_memory() {
    const CEILING_KB: u64 = 64 << 10;
    /// The flag at its largest value (SPEC §14), which is also what each prefix declares.
    const LARGEST: u32 = 1 << 30;
    /// Two reservations of 1 GiB, with room for what the server unmapped meanwhile.
    const RESERVED_KB: u64 = 2_000_000;
    let context = "1 GiB declared";
    if let Some(reason) = cannot_reserve_1_gib() {
        println!("limits: {context}: not run on this machine: {reason}");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = limited(&path, &[(REQUEST_FLAG, LARGEST)], context);
    let pid = server.process.child.id();
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        create(&runtime, &mut client, STORED, context);
    }
    let mut peer = Peer::connect(server.addr, context);
    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    let (idle, mapped_before) = (peak_resident_kb(pid), mapped_kb(pid));

    for method in ["Get", "Put"] {
        let stream = peer.open(method, None);
        peer.send(stream, &prefix(LARGEST), false);
    }
    let mapped = wait_until_mapped(&mut server, mapped_before, RESERVED_KB, context);
    let peak = peak_resident_kb(pid);
    println!(
        "limits: {context}: two prefixes of 1073741824 bytes at --max-request-bytes 1073741824, nothing sent after \
         them: the server mapped {mapped} kB (VmSize), {mapped_before} kB before; its peak resident memory (VmHWM) \
         is {peak} kB, {idle} kB before"
    );
    assert!(
        peak < idle + CEILING_KB,
        "{context}: a peak of {peak} kB, {idle} kB before the prefixes"
    );
    // With both streams open and their lengths reserved, the server serves.
    assert_serving_with(&server, &[], &[], context);
    let answered = peer.call("Stats", None, &prefixed(&[])).status(context);
    assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
    assert!(peak_resident_kb(pid) < idle + CEILING_KB, "{context}");
    drop(peer);
    server.stop_cleanly(context);
}

/// One round of the kill scenario: what its stream sends, in order.
struct RefusedStream {
    /// The messages before the refused one, and their documents: an id and its text.
    before: Vec<Vec<(String, String)>>,
    /// The documents of the message over the limit, and of the one after it.
    refused: Vec<(String, String)>,
}

impl RefusedStream {
    /// A stream of 0 to 4 messages of 1 to 3 documents, then a message over 4 096 bytes of 1 or 2 documents, then
    /// a message of one document.
    fn drawn(rng: &mut Rng, round: u64) -> Self {
        let document = |id: String, filler: u64| {
            let text = stored(&id, usize::try_from(filler).unwrap());
            (id, text)
        };
        let before = (0..rng.below(5))
            .map(|m| {
                (0..=rng.below(3))
                    .map(|d| document(format!("r{round}m{m}d{d}"), rng.below(200)))
                    .collect()
            })
            .collect();
        // The first document alone is over the limit.
        let mut refused = vec![document(format!("r{round}over0"), 4_097 + rng.below(2_000))];
        if rng.below(2) == 0 {
            refused.push(document(format!("r{round}over1"), rng.below(200)));
        }
        let after = document(format!("r{round}after"), rng.below(200));
        Self {
            before,
            refused: [refused, vec![after]].concat(),
        }
    }

    fn messages(&self) -> Vec<proto::PutRequest> {
        let texts = |documents: &[(String, String)]| {
            let texts = documents.iter().map(|(_, text)| text.clone());
            putting("notes", texts.collect())
        };
        let (after, over) = self.refused.split_last().unwrap();
        let mut messages: Vec<_> = self.before.iter().map(|message| texts(message)).collect();
        messages.push(texts(over));
        messages.push(texts(std::slice::from_ref(after)));
        messages
    }
}

/// SPEC §12.2 "Calls": "A failure ends the call at the failing message: the messages before it stay put", and a
/// document is put as `put_batch` puts it, durable when the batch returns (§8.2.1). So after a `Put` stream that
/// was refused for a message's size at `--max-request-bytes 4096`, a `kill -9` right behind the refusal, with no
/// `Commit` and no stop, loses none of the documents its count names and keeps none of the refused message or of
/// the message after it. Seeded rounds on one file: each starts the server on what the kills before it left,
/// sends one stream (0 to 4 messages, then one over the limit, then one more) and kills the server when the
/// refusal is read. The file is read after every kill through a read-only open, and at the end through a server
/// at the default limits, whose `Search` finds every document of every count and no other.
#[test]
fn what_a_stream_put_before_a_message_refused_for_its_size_survives_a_kill() {
    let rounds = if cfg!(feature = "slow") { 40 } else { 4 };
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut kept: BTreeMap<String, String> = BTreeMap::new();
    let mut never: Vec<String> = Vec::new();
    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let stream = RefusedStream::drawn(&mut Rng::new(seed, 0x11B1_7000 | round), round);
        let server = limited(&path, &[(REQUEST_FLAG, LOWERED)], &context);
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        if round == 0 {
            create(&runtime, &mut client, STORED, &context);
        }
        let refused = put(&runtime, &mut client, stream.messages())
            .expect_err("a stream with a message over the limit was answered with a response");
        server.kill();
        assert_limit(&refused, &too_long(LOWERED), &context);
        let count: usize = stream.before.iter().map(Vec::len).sum();
        assert_eq!(
            put_count(&refused),
            Some(count.to_string().as_str()),
            "{context}: {refused:?}"
        );
        kept.extend(stream.before.into_iter().flatten());
        never.extend(stream.refused.into_iter().map(|(id, _)| id));

        verify(&path, &context);
        let found = on_disk(&path);
        let notes = found.collection("notes").unwrap();
        for (id, text) in &kept {
            let read = notes.get_json(id).unwrap();
            assert_eq!(read.as_ref(), Some(text), "{context}: {id:?} was counted");
        }
        for id in &never {
            let read = notes.get_json(id).unwrap();
            assert_eq!(read, None, "{context}: {id:?} of a refused message");
        }
    }

    let context = format!("seed {seed}, after {rounds} kills");
    let server = Server::start(&path, &context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let found = search(&runtime, &mut client, "notes", EVERY_DOCUMENT).unwrap();
        let ids: Vec<String> = kept.keys().cloned().collect();
        assert_eq!(hit_ids(&found), ids, "{context}");
    }
    server.stop_cleanly(&context);
    println!(
        "limits: kill after a refusal: seed {seed}, {rounds} rounds: {} documents counted and kept, {} of refused \
         messages and after them, none there",
        kept.len(),
        never.len()
    );
}

/// The refusal of a `Search` page over a response limit of 4 096 bytes (SPEC §12.2).
#[track_caller]
fn assert_page_too_long(refused: &Status, context: &str) {
    assert_limit(
        refused,
        "a Search response longer than 4096 bytes: the server sends at most that (--max-response-bytes); a \
         smaller limit or a projection in the request makes the page shorter",
        context,
    );
}

/// One client of the search scenario: `rounds` times, the whole page (refused), then the two levers (answered).
async fn search_over_and_under(addr: SocketAddr, rounds: usize, me: usize) {
    const WHOLE: &str = r#"{"relax": false, "limit": 20}"#;
    const FEWER: &str = r#"{"relax": false, "limit": 3}"#;
    const IDS_ONLY: &str = r#"{"relax": false, "limit": 20, "projection": "none"}"#;
    let mut client = connect(addr).await.unwrap();
    for round in 0..rounds {
        let context = format!("search under load: client {me}, round {round}");
        let whole = client.search(searching("notes", WHOLE, 0));
        let refused = tokio::time::timeout(LIMIT, whole)
            .await
            .unwrap()
            .unwrap_err();
        assert_page_too_long(&refused, &context);
        for (request, hits) in [(FEWER, 3), (IDS_ONLY, 20)] {
            let found = client.search(searching("notes", request, 0));
            let found = tokio::time::timeout(LIMIT, found)
                .await
                .unwrap()
                .unwrap_or_else(|status| panic!("{context}: {request}: {status:?}"))
                .into_inner();
            assert_eq!(hit_ids(&found.response_json).len(), hits, "{context}");
            let encoded = persia_proto::encoded_len(&found);
            assert!(encoded <= 4_096, "{context}: a page of {encoded} bytes");
        }
    }
}

/// SPEC §12.2 "Message sizes" and the `Search` table ("A response over `--max-response-bytes`", checked last):
/// under `--max-response-bytes 4096` a search whose page of 20 documents is over the limit is refused,
/// `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and a message that names the limit, the flag and the
/// client's levers; and the levers work: the same search with `"limit": 3`, and with `"projection": "none"`, is
/// answered in at most 4 096 bytes. Under load: four clients ask the three searches fifteen times each while two
/// more put streams into another collection, and every answer is the same.
#[test]
fn a_search_page_over_a_lowered_response_limit_is_refused_under_load_and_its_levers_answer() {
    const SEARCHERS: usize = 4;
    const ROUNDS: usize = 15;
    let context = "search under load";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = limited(&path, &[(RESPONSE_FLAG, LOWERED)], context);
    let addr = server.addr;
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(addr);
        create(&runtime, &mut client, STORED, context);
        runtime
            .within(LIMIT, client.create_collection(named("other")))
            .unwrap();
        let documents = (0..20).map(|n| stored(&format!("d{n:02}"), 400));
        let message = putting("notes", documents.collect());
        put(&runtime, &mut client, vec![message]).unwrap();
    }

    let clients = clients_runtime();
    let done = Arc::new(AtomicBool::new(false));
    let writers: Vec<_> = (0..2)
        .map(|me| {
            let done = Arc::clone(&done);
            clients.spawn(async move {
                let mut client = connect(addr).await.unwrap();
                let mut streams = 0_u64;
                while !done.load(Ordering::Relaxed) {
                    let message = |m| {
                        let documents = (0..20).map(|d| bare(&format!("w{me}m{m}d{d}")));
                        putting("other", documents.collect())
                    };
                    let stream = support::sent((0..3).map(message).collect());
                    let put = tokio::time::timeout(LIMIT, client.put(stream)).await;
                    put.unwrap()
                        .unwrap_or_else(|status| panic!("writer {me}: {status:?}"));
                    streams += 1;
                }
                streams
            })
        })
        .collect();
    let searchers: Vec<_> = (0..SEARCHERS)
        .map(|me| clients.spawn(search_over_and_under(addr, ROUNDS, me)))
        .collect();
    for searcher in searchers {
        clients.block_on(searcher).unwrap();
    }
    done.store(true, Ordering::Relaxed);
    let streams: u64 = writers
        .into_iter()
        .map(|writer| clients.block_on(writer).unwrap())
        .sum();
    drop(clients);
    println!(
        "limits: {context}: {SEARCHERS} clients, {ROUNDS} rounds each: every page of 20 documents refused, \
         every search with a smaller limit or no documents answered, beside {streams} Put streams of 60 documents"
    );
    server.stop_cleanly(context);
}

/// SPEC §12.2 "Message sizes" (ROADMAP 13.0.35): a refused page costs what the limit allows, not what the page would
/// have been. A database of 1 024 documents of 64 KiB each is opened by a new server with `--max-response-bytes
/// 1048576` (the peak of a process, `VmHWM`, is of its whole life, so the one that wrote them is not measured), and a
/// search for all of them, plain and relaxed, is refused as one longer than the limit: the page is 64 times the limit,
/// and its hits alone were more than 64 MiB in memory when the job read them all. The peak stays within 16 MiB of
/// what it was after a search of one document, which reads and answers the same way.
#[test]
fn a_refused_page_of_many_times_the_response_limit_takes_no_memory_of_its_size() {
    const DOCUMENTS: usize = 1_024;
    const CEILING_KB: u64 = 16 << 10;
    let context = "refused page";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    {
        let server = limited(&path, &[], context);
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        create(&runtime, &mut client, STORED, context);
        let document = |n: usize| stored(&format!("d{n:04}"), 64 << 10);
        let messages = (0..DOCUMENTS / 64)
            .map(|m| putting("notes", (0..64).map(|d| document(m * 64 + d)).collect()));
        put(&runtime, &mut client, messages.collect()).unwrap();
        drop((client, runtime));
        server.stop_cleanly(context);
    }

    let server = limited(&path, &[(RESPONSE_FLAG, 1 << 20)], context);
    let pid = server.process.child.id();
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    search(&runtime, &mut client, "notes", r#"{"limit": 1}"#).unwrap();
    let before = peak_resident_kb(pid);
    for request in [r#"{"relax": false, "limit": 1024}"#, r#"{"limit": 1024}"#] {
        let refused = search(&runtime, &mut client, "notes", request).unwrap_err();
        assert_limit(
            &refused,
            "a Search response longer than 1048576 bytes: the server sends at most that (--max-response-bytes); \
             a smaller limit or a projection in the request makes the page shorter",
            &format!("{context}: {request}"),
        );
    }
    let peak = peak_resident_kb(pid);
    println!(
        "limits: {context}: {DOCUMENTS} documents of 65536 bytes asked for at --max-response-bytes 1048576: the \
         server's peak resident memory (VmHWM) is {peak} kB, {before} kB before"
    );
    assert!(
        peak < before + CEILING_KB,
        "{context}: a peak of {peak} kB, {before} kB before the refused pages"
    );
    drop((client, runtime));
    server.stop_cleanly(context);
}

/// What the restart scenario stored under the default limits.
struct Stored {
    /// The text of the document `large`, as `Get` answered it.
    large: String,
    /// A blob of 8 192 bytes, and one of 4 080: the blob cap under `--max-response-bytes 4096`.
    blob: (proto::BlobRef, Vec<u8>),
    at_the_cap: (proto::BlobRef, Vec<u8>),
}

/// Under the default limits: a document of some 6 KiB and a small one, and two blobs; each is read back.
fn store_under_the_defaults(path: &Path, context: &str) -> Stored {
    let server = Server::start(path, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    create(&runtime, &mut client, STORED, context);
    let documents = vec![stored("large", 6_000), stored("small", 10)];
    put(&runtime, &mut client, vec![putting("notes", documents)]).unwrap();
    let large = get_text(&runtime, &mut client, "large", context);
    let mut rng = Rng::new(seed(), 0xB10B_0036);
    let mut blob = |len: usize| {
        let data = drawn_bytes(&mut rng, len);
        let answer = put_blob(&runtime, &mut client, blob_of(data.clone())).unwrap();
        let reference = stored_reference(answer, &data, context);
        let read = get_blob(&runtime, &mut client, &reference).unwrap();
        assert!(read == data, "{context}: not the blob that was put");
        (reference, data)
    };
    let kept = Stored {
        large,
        blob: blob(8_192),
        at_the_cap: blob(4_080),
    };
    drop((client, runtime));
    server.stop_cleanly(context);
    kept
}

/// Under `--max-response-bytes 4096`: the large document is refused with the message that names the limit, and
/// the large blob with the one that names its size; the small document and the blob of the cap are answered.
fn read_under_a_lowered_limit(path: &Path, kept: &Stored, context: &str) {
    let server = limited(path, &[(RESPONSE_FLAG, LOWERED)], context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    for _ in 0..3 {
        let refused = runtime
            .within(
                LIMIT,
                client.get(with_id(getting("notes", "large"), "restart-get")),
            )
            .unwrap_err();
        let message = "a Get response longer than 4096 bytes: the server sends at most that (--max-response-bytes)";
        assert_limit(&refused, message, context);
        assert_eq!(
            request_id(refused.metadata()).as_deref(),
            Some("restart-get")
        );
        let refused = get_blob(&runtime, &mut client, &kept.blob.0).unwrap_err();
        assert_limit(
            &refused,
            "a blob of 8192 bytes: a GetBlob message carries at most 4080 (16 bytes under \
             --max-response-bytes)",
            context,
        );
    }
    let small = get_text(&runtime, &mut client, "small", context);
    assert_eq!(small, stored("small", 10), "{context}");
    let read = get_blob(&runtime, &mut client, &kept.at_the_cap.0).unwrap();
    assert!(read == kept.at_the_cap.1, "{context}: the blob of the cap");
    drop((client, runtime));
    server.stop_cleanly(context);
}

/// SPEC §12.2 "Message sizes" and "The blob cap": the response limit is a setting of the process, and refuses an
/// answer, never what is stored. A document and a blob stored under the default limits are refused under
/// `--max-response-bytes 4096`, `Get` with the limit and `GetBlob` with the blob's size against the cap of 4 080 bytes, both `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`,
/// while a small document and a blob of exactly the cap are answered. After a restart under
/// `--max-response-bytes 1048576` both read back byte for byte, and the embedded API reads the same from the file.
#[test]
fn a_document_and_a_blob_over_a_lowered_response_limit_read_back_under_a_larger_one() {
    let context = "restart";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let kept = store_under_the_defaults(&path, context);
    read_under_a_lowered_limit(&path, &kept, context);

    let server = limited(&path, &[(RESPONSE_FLAG, 1_048_576)], context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let large = get_text(&runtime, &mut client, "large", context);
        assert!(large == kept.large, "{context}: not the document");
        for (reference, data) in [&kept.blob, &kept.at_the_cap] {
            let read = get_blob(&runtime, &mut client, reference).unwrap();
            assert!(read == *data, "{context}: not the blob of {reference:?}");
        }
    }
    server.stop_cleanly(context);

    verify(&path, context);
    let found = on_disk(&path);
    let notes = found.collection("notes").unwrap();
    let large = notes.get_json("large").unwrap();
    assert!(large.as_ref() == Some(&kept.large), "{context}: the file");
    for (reference, data) in [&kept.blob, &kept.at_the_cap] {
        let read = blob_in(&found, reference).unwrap();
        assert!(read == *data, "{context}: the file's blob of {reference:?}");
    }
}

/// A schema of 40 stored text fields: its stored text is over 1 024 bytes.
fn wide_schema() -> String {
    let fields: Vec<String> = (0..40)
        .map(|n| format!(r#""field_number_{n}": {{"type": "stored"}}"#))
        .collect();
    format!(r#"{{"name": "wide", "fields": {{{}}}}}"#, fields.join(", "))
}

/// The writes of the floor scenario, each answered: a create whose answer is over 1 024 bytes, a `Put` of a
/// document over them, a `PutBlob` whose reference is over them, a `Delete`, a `DropCollection` and a `Commit`.
/// Returns the reference of the blob.
fn writes_at_the_floor(
    runtime: &support::Runtime,
    client: &mut Client,
    context: &str,
) -> proto::BlobRef {
    let wide = proto::CreateCollectionRequest {
        schema_json: wide_schema(),
    };
    let created = runtime
        .within(LIMIT, client.create_collection(wide))
        .unwrap_or_else(|status| panic!("{context}: CreateCollection: {status:?}"))
        .into_inner();
    assert!(persia_proto::encoded_len(&created) > 1_024, "{context}");
    create(runtime, client, STORED, context);
    runtime
        .within(LIMIT, client.create_collection(named("dropped")))
        .unwrap_or_else(|status| panic!("{context}: CreateCollection: {status:?}"));

    let documents = vec![stored("long", 3_000), stored("deleted", 3_000)];
    put(runtime, client, vec![putting("notes", documents)])
        .unwrap_or_else(|status| panic!("{context}: Put: {status:?}"));
    let annotation = |key: &str| proto::MetaEntry {
        key: key.to_owned(),
        value: "v".repeat(1_000),
    };
    let annotated = proto::PutBlobRequest {
        data: b"small".to_vec(),
        user_meta: vec![annotation("first"), annotation("second")],
        ..proto::PutBlobRequest::default()
    };
    let answer = put_blob(runtime, client, annotated)
        .unwrap_or_else(|status| panic!("{context}: PutBlob: {status:?}"));
    assert!(persia_proto::encoded_len(&answer) > 1_024, "{context}");
    let reference = stored_reference(answer, b"small", context);
    runtime
        .within(LIMIT, client.delete(deleting("notes", "deleted")))
        .unwrap_or_else(|status| panic!("{context}: Delete: {status:?}"));
    runtime
        .within(LIMIT, client.drop_collection(dropping("dropped")))
        .unwrap_or_else(|status| panic!("{context}: DropCollection: {status:?}"));
    runtime
        .within(LIMIT, client.commit(proto::CommitRequest {}))
        .unwrap_or_else(|status| panic!("{context}: Commit: {status:?}"));
    reference
}

/// SPEC §12.2 "Message sizes": "only `Get`, `Search` and `GetBlob` are held to the response limit", so no write is
/// refused for its answer after it was applied. The binary at the flags' floor, `--max-response-bytes 1024`:
/// `CreateCollection` answers a schema longer than the limit, `PutBlob` a reference longer than it, and `Put`,
/// `Delete`, `DropCollection` and `Commit` answer too. The reads are held to the limit on the same server: the
/// document that `Put` took is refused by `Get` and by `Search`, and its search with `"projection": "none"` is
/// answered. Then the server is killed, and the file holds every write that was answered.
#[test]
fn no_write_of_the_binary_is_refused_for_its_answer_at_the_smallest_response_limit() {
    let context = "the floor";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = limited(&path, &[(RESPONSE_FLAG, 1_024)], context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let reference = writes_at_the_floor(&runtime, &mut client, context);

    let refused = get(&runtime, &mut client, "notes", "long")
        .expect_err("a document over the response limit was answered");
    assert_eq!(error_code(&refused), Some("PERSIA_LIMIT"), "{refused:?}");
    assert!(
        refused.message()
            == "a Get response longer than 1024 bytes: the server sends at most that (--max-response-bytes)",
        "{context}: {refused:?}"
    );
    let refused = search(&runtime, &mut client, "notes", r#"{"relax": false}"#)
        .expect_err("a page over the response limit was answered");
    assert_eq!(error_code(&refused), Some("PERSIA_LIMIT"), "{refused:?}");
    let ids_only = r#"{"relax": false, "projection": "none"}"#;
    let found = search(&runtime, &mut client, "notes", ids_only).unwrap();
    assert_eq!(hit_ids(&found), ["long"], "{context}");
    drop((client, runtime));
    server.kill();

    verify(&path, context);
    let found = on_disk(&path);
    assert_eq!(found.collection_names().unwrap(), ["notes", "wide"]);
    let notes = found.collection("notes").unwrap();
    let long = notes.get_json("long").unwrap();
    assert!(long == Some(stored("long", 3_000)), "{context}: the file");
    assert_eq!(notes.get_json("deleted").unwrap(), None, "{context}");
    assert_eq!(blob_in(&found, &reference).unwrap(), b"small", "{context}");
}

/// The texts of `count` documents with no fields, whose ids start with `prefix`.
fn bare_documents(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|n| bare(&format!("{prefix}{n}"))).collect()
}

/// A writer of the load scenario: `Put` streams of one message of 2 000 documents into `load`, one after the
/// other, until `done`. Returns how many it sent.
async fn write_until(addr: SocketAddr, done: Arc<AtomicBool>, me: usize) -> u64 {
    let mut client = connect(addr).await.unwrap();
    let mut streams = 0;
    while !done.load(Ordering::Relaxed) {
        let message = putting("load", bare_documents(&format!("w{me}d"), 2_000));
        let put = client.put(support::sent(vec![message]));
        let put = tokio::time::timeout(LIMIT, put).await;
        put.unwrap()
            .unwrap_or_else(|status| panic!("writer {me}: {status:?}"));
        streams += 1;
    }
    streams
}

/// SPEC §12.2 "Calls": "A message with more than 10 000 documents is refused ... before the message waits its turn
/// among the writes". On the binary, while six clients keep the write gate busy (each sends `Put` streams of 2 000
/// documents one after the other: six writers for a gate of three permits on a machine of four cores or more): a
/// message of 10 001 documents is refused by its count, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, as a stream's
/// first message (a count of 0) and after a message of one document (a count of 1), and none of its documents is
/// put; a message of 10 000 documents is put under the same load.
///
/// That the refusal does not wait at the gate is a unit test of `src/service.rs`, where the gate can be held: the
/// binary has no way to hold it. Here the answers are asserted, and the times are printed: the slowest refusal,
/// and beside it a `Put` of one document, which does wait its turn.
#[test]
fn a_put_message_of_10_001_documents_is_refused_while_writes_are_in_flight() {
    const OVER: &str = "a Put message of 10001 documents: a message holds at most 10000";
    let context = "10 001 documents";
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(&dir.path().join("app.persia"), context);
    let addr = server.addr;
    let runtime = support::Runtime::new();
    let mut client = runtime.client(addr);
    for name in ["notes", "load"] {
        runtime
            .within(LIMIT, client.create_collection(named(name)))
            .unwrap();
    }
    let clients = clients_runtime();
    let done = Arc::new(AtomicBool::new(false));
    let writers: Vec<_> = (0..6)
        .map(|me| clients.spawn(write_until(addr, Arc::clone(&done), me)))
        .collect();

    let (mut refusal, mut one) = (Duration::ZERO, Duration::ZERO);
    for round in 0..5 {
        let over = putting("notes", bare_documents(&format!("r{round}over"), 10_001));
        let asked = Instant::now();
        let refused = refused_put(&runtime, &mut client, vec![over.clone()], "over-first");
        refusal = refusal.max(asked.elapsed());
        assert_limit(&refused, OVER, context);
        assert_eq!(put_count(&refused), Some("0"), "{context}: {refused:?}");

        let asked = Instant::now();
        let before = putting("notes", vec![bare(&format!("r{round}before"))]);
        put(&runtime, &mut client, vec![before.clone()]).unwrap();
        one = one.max(asked.elapsed());
        let refused = refused_put(&runtime, &mut client, vec![before, over], "over-later");
        assert_limit(&refused, OVER, context);
        assert_eq!(put_count(&refused), Some("1"), "{context}: {refused:?}");
        assert_eq!(
            request_id(refused.metadata()).as_deref(),
            Some("over-later")
        );
    }
    let at = putting("notes", bare_documents("at", 10_000));
    put(&runtime, &mut client, vec![at]).unwrap_or_else(|status| panic!("{context}: {status:?}"));

    done.store(true, Ordering::Relaxed);
    let streams: u64 = writers
        .into_iter()
        .map(|writer| clients.block_on(writer).unwrap())
        .sum();
    for id in ["at0", "at9999", "r0before", "r4before"] {
        let found = get(&runtime, &mut client, "notes", id).unwrap();
        assert!(
            found.is_some(),
            "{context}: {id:?} was put and is not there"
        );
    }
    for id in ["r0over0", "r0over10000", "r4over0", "r4over10000"] {
        let found = get(&runtime, &mut client, "notes", id).unwrap();
        assert_eq!(found, None, "{context}: {id:?} of a refused message");
    }
    println!(
        "limits: {context}: 10 refusals beside 6 writers ({streams} streams of 2000 documents answered meanwhile): \
         the slowest refusal of a first message took {refusal:?}, the slowest Put of one document {one:?}"
    );
    drop((client, runtime, clients));
    server.stop_cleanly(context);
}

/// One level of filter nesting as text: what opens it and what closes it.
type Level = (&'static str, &'static str);

const NOT: Level = (r#"{"not": "#, "}");
const AND: Level = (r#"{"and": ["#, "]}");
const OR: Level = (r#"{"or": ["#, "]}");
/// An `and` whose list has a leaf before the nested filter.
const AND_AFTER_A_LEAF: Level = (r#"{"and": [{"exists": "title"}, "#, "]}");

/// The chains of the nesting scenario: the levels each repeats, in turn.
const CHAINS: [(&str, &[Level]); 6] = [
    ("not", &[NOT]),
    ("and", &[AND]),
    ("or", &[OR]),
    ("not, and, or in turn", &[NOT, AND, OR]),
    ("or, and in turn", &[OR, AND]),
    ("and, after a leaf", &[AND_AFTER_A_LEAF]),
];

/// How a nested text ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Valid JSON: the leaf, then every level closed, then the request.
    Closed,
    /// The leaf, and nothing closed after it.
    AfterTheLeaf,
    /// Nothing after the last level opened.
    AfterTheLastLevel,
}

/// A request whose `key` (`filter` or `soft_filter`) holds `depth` levels of `levels` in turn around one leaf.
fn nested(key: &str, levels: &[Level], depth: usize, ending: Ending) -> String {
    let chain: Vec<&Level> = levels.iter().cycle().take(depth).collect();
    let mut text = format!(r#"{{"relax": false, "{key}": "#);
    for (open, _) in &chain {
        text.push_str(open);
    }
    if ending != Ending::AfterTheLastLevel {
        text.push_str(r#"{"exists": "title"}"#);
    }
    if ending == Ending::Closed {
        for (_, close) in chain.iter().rev() {
            text.push_str(close);
        }
        text.push('}');
    }
    text
}

/// The most arrays and objects `text` has open at once. No string of these texts holds a bracket.
fn open_at_once(text: &str) -> usize {
    let (mut open, mut most) = (0_usize, 0);
    for byte in text.bytes() {
        match byte {
            b'{' | b'[' => {
                open += 1;
                most = most.max(open);
            }
            b'}' | b']' => open -= 1,
            _ => {}
        }
    }
    most
}

/// A server with a collection `notes` of one text field and one number, and a connection to it.
fn searched(dir: &Path, context: &str) -> (Server, support::Runtime, Client) {
    const SCHEMA: &str =
        r#"{"name": "notes", "fields": {"title": {"type": "text"}, "rank": {"type": "i64"}}}"#;
    let server = Server::start(&dir.join("app.persia"), context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    create(&runtime, &mut client, SCHEMA, context);
    (server, runtime, client)
}

/// The depths of the nesting scenario: past `max_depth`, around the 62 to 64 levels where a chain of `and` or
/// `or` (an object and an array each) meets the reader's 126, around the 125 to 128 where a chain of `not` does,
/// and far past both.
const DEPTHS: [usize; 24] = [
    33, 40, 60, 61, 62, 63, 64, 65, 66, 100, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130,
    200, 1_000, 20_000,
];

/// SPEC §7.1.2 to §7.1.4 and the `Search` table of §12.2 (ROADMAP 13.0.32), through the binary, beyond the chain of
/// `not` in `filter` that `defects` has: `and`, `or`, mixed chains and an `and` after a leaf, in `filter` and in
/// `soft_filter`, at 24 depths from 33 to 20 000 levels.
///
/// - Valid JSON: one answer at every depth, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` and a message that names
///   `max_depth`, 32: "a client that branches on the code is told the same at 33 levels and at 100 000".
/// - Never closed (cut after the leaf, and cut after the last level opened): the reader "stops at the first fault it
///   meets, in text order". So text whose 127th array or object opens, on this path of filter nesting, is the same
///   limit; and text that ends with at most 126 open is malformed before that point, `INVALID_ARGUMENT`. The test
///   counts what each text has open at once and expects by that count alone, so the boundary is held for every
///   chain: 126 `not`s, 63 `and`s.
#[test]
fn filters_nested_past_the_readers_bound_answer_one_code_in_every_shape() {
    let context = "nested chains";
    let dir = tempfile::tempdir().unwrap();
    let (server, runtime, mut client) = searched(dir.path(), context);
    let (mut limits, mut malformed) = (0, 0);
    for (name, levels) in CHAINS {
        for key in ["filter", "soft_filter"] {
            for depth in DEPTHS {
                for ending in [
                    Ending::Closed,
                    Ending::AfterTheLeaf,
                    Ending::AfterTheLastLevel,
                ] {
                    let request = nested(key, levels, depth, ending);
                    let open = open_at_once(&request);
                    let what = format!(
                        "{context}: {key}, {name}, {depth} levels, {ending:?} ({open} open at once)"
                    );
                    let refused = search(&runtime, &mut client, "notes", &request).expect_err(
                        "a filter nested past max_depth, or text never closed, was run",
                    );
                    if ending == Ending::Closed || open > 126 {
                        assert_limit(&refused, "nested deeper than 32 levels", &what);
                        limits += 1;
                    } else {
                        assert_invalid(&refused, &what);
                        malformed += 1;
                    }
                }
            }
        }
    }
    println!(
        "limits: {context}: {limits} requests answered PERSIA_LIMIT, {malformed} never closed under the bound \
         answered PERSIA_INVALID_ARGUMENT"
    );
    drop((client, runtime));
    server.stop_cleanly(context);
}

/// `INVALID_ARGUMENT` with `PERSIA_INVALID_ARGUMENT`, a request id and a message of at most 1 024 bytes.
#[track_caller]
fn assert_invalid(refused: &Status, context: &str) {
    assert_eq!(
        refused.code(),
        Code::InvalidArgument,
        "{context}: {refused:?}"
    );
    assert_eq!(
        error_code(refused),
        Some("PERSIA_INVALID_ARGUMENT"),
        "{context}: {refused:?}"
    );
    assert!(request_id(refused.metadata()).is_some(), "{context}");
    assert!(refused.message().len() <= 1_024, "{context}: {refused:?}");
}

/// Deep text that is not filter nesting: what comes before the nesting, one unit of nesting (what opens it, what
/// closes it), and what closes the text after it.
struct Deep {
    what: &'static str,
    before: String,
    unit: Level,
    after: String,
}

const ARRAYS: Level = ("[", "]");
const OBJECTS: Level = (r#"{"a": "#, "}");

/// The places of a request that are no filter nesting (SPEC §7.1.2: "Anything else leaves the path for good";
/// §7.1.4: "a deep `q`, `sort`, `facets` or `relax`, the value of an unknown key, a deep value inside a `term`").
fn deep_places() -> Vec<Deep> {
    let place = |what, before: &str, unit, after: &str| Deep {
        what,
        before: before.to_owned(),
        unit,
        after: after.to_owned(),
    };
    let nots = r#"{"not": "#.repeat(20);
    let under_nots = format!(r#"{{"relax": false, "filter": {nots}{{"term": ["title", "#);
    let closes_nots = format!("]}}{}}}", "}".repeat(20));
    vec![
        place("q", r#"{"relax": false, "q": "#, ARRAYS, "}"),
        place("q, objects", r#"{"relax": false, "q": "#, OBJECTS, "}"),
        place("sort", r#"{"relax": false, "sort": "#, ARRAYS, "}"),
        place("facets", r#"{"relax": false, "facets": "#, ARRAYS, "}"),
        place("relax", r#"{"relax": "#, OBJECTS, "}"),
        place(
            "an unknown key",
            r#"{"relax": false, "nope": "#,
            ARRAYS,
            "}",
        ),
        place(
            "the value of a term",
            r#"{"relax": false, "filter": {"term": ["title", "#,
            ARRAYS,
            "]}}",
        ),
        place(
            "the value of a term, objects",
            r#"{"relax": false, "soft_filter": {"term": ["title", "#,
            OBJECTS,
            "]}}",
        ),
        place(
            "a value of terms",
            r#"{"relax": false, "filter": {"terms": ["title", ["#,
            ARRAYS,
            "]]}}",
        ),
        place(
            "a bound of a range",
            r#"{"relax": false, "filter": {"range": ["rank", {"gte": "#,
            ARRAYS,
            "}]}}",
        ),
        place(
            "an array in the list of an and",
            r#"{"relax": false, "filter": {"and": ["#,
            ARRAYS,
            "]}}",
        ),
        place(
            "an object where the list of an and is expected",
            r#"{"relax": false, "filter": {"and": "#,
            (r#"{"and": "#, "}"),
            "}}",
        ),
        place(
            "the value of a term under 20 nots",
            &under_nots,
            ARRAYS,
            &closes_nots,
        ),
    ]
}

/// SPEC §7.1.2 and §7.1.4, the other answer of the reader's bound (ROADMAP 13.0.32): nesting that is not a
/// filter's "is what such text is at every depth, text that is not a filter (`INVALID_ARGUMENT`)". Thirteen places
/// (a deep `q`, `sort`, `facets`, `relax`, an unknown key, the value of a `term`, a value of `terms`, a bound of a
/// `range`, an array in an `and`'s list, an object where the list is expected, a `term`'s value under 20 `not`s),
/// each nested 100 to 20 000 deep, as valid JSON and never closed: every one is `INVALID_ARGUMENT` with
/// `PERSIA_INVALID_ARGUMENT`, never the filter's `PERSIA_LIMIT`. Where the text has more than 126 arrays and
/// objects open at once, the message is the reader's own and states the bound.
#[test]
fn deep_text_that_is_no_filter_nesting_stays_an_invalid_argument() {
    let context = "deep text";
    let dir = tempfile::tempdir().unwrap();
    let (server, runtime, mut client) = searched(dir.path(), context);
    let mut past_the_bound = 0;
    for place in deep_places() {
        for depth in [
            100, 120, 121, 122, 123, 124, 125, 126, 127, 128, 200, 20_000,
        ] {
            for closed in [true, false] {
                let mut request = place.before.clone() + &place.unit.0.repeat(depth);
                if closed {
                    request += "1";
                    request += &place.unit.1.repeat(depth);
                    request += &place.after;
                }
                let open = open_at_once(&request);
                let what = format!(
                    "{context}: {}, {depth} deep, closed: {closed} ({open} open at once)",
                    place.what
                );
                let refused = search(&runtime, &mut client, "notes", &request)
                    .expect_err("deep text that is no request was run");
                assert_invalid(&refused, &what);
                if open > 126 {
                    assert!(
                        refused
                            .message()
                            .contains("nested deeper than 126 arrays and objects"),
                        "{what}: {refused:?}"
                    );
                    past_the_bound += 1;
                }
            }
        }
    }
    println!(
        "limits: {context}: 13 places, 12 depths, closed and not: {past_the_bound} texts past the bound, each \
         PERSIA_INVALID_ARGUMENT with the reader's message"
    );
    drop((client, runtime));
    server.stop_cleanly(context);
}

/// `UNAVAILABLE` with `PERSIA_CLOSED`: the refusal of a write during the stop (SPEC §14).
#[track_caller]
fn assert_closed(status: &Status, context: &str) {
    assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
    assert_eq!(
        error_code(status),
        Some("PERSIA_CLOSED"),
        "{context}: {status:?}"
    );
}

/// The calls of the stop scenario that a peer makes once the stop began, on a connection the server still reads.
fn calls_during_the_stop(peer: &mut Peer, context: &str) {
    // A unary write whose message is over the request limit: refused for its size first.
    for method in [
        "Delete",
        "PutBlob",
        "Commit",
        "CreateCollection",
        "DropCollection",
    ] {
        let what = format!("{context}: {method}, a prefix over the limit");
        let stream = peer.open(method, Some("stop-over"));
        peer.send(stream, &prefix(4_097), false);
        let status = peer.answer(stream).status(&what);
        assert_limit(&status, &too_long(LOWERED), &what);
        assert_eq!(request_id(status.metadata()).as_deref(), Some("stop-over"));
    }
    // The same write within the limit: the stop's refusal, and it is not applied.
    let delete = prefixed(&of_a_collection_and_an_id("notes", "before"));
    let status = peer.call("Delete", None, &delete).status(context);
    assert_closed(&status, &format!("{context}: Delete"));
    // A read is served, also of a message at the limit; one over it is refused for its size.
    let get = prefixed(&of_a_collection_and_an_id("notes", "before"));
    let answer = peer.call("Get", None, &get);
    let status = answer.status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: Get: {status:?}");
    let text = bare("before");
    assert!(
        answer
            .data
            .windows(text.len())
            .any(|at| at == text.as_bytes()),
        "{context}: Get did not answer the document: {answer:?}"
    );
    let stream = peer.open("Get", None);
    peer.send(stream, &prefix(4_097), false);
    let status = peer.answer(stream).status(context);
    assert_limit(&status, &too_long(LOWERED), &format!("{context}: Get"));
    // A `Put` stream that starts now is not read: the stop's answer, with a count of 0, also for a prefix over
    // the limit.
    let stream = peer.open("Put", Some("stop-put-new"));
    peer.send(stream, &prefix(4_097), false);
    let status = peer.answer(stream).status(context);
    assert_closed(&status, &format!("{context}: a new Put stream"));
    assert_eq!(put_count(&status), Some("0"), "{context}: {status:?}");
}

/// SPEC §14 and §12.2 "The stop", for a message over the request limit: "a request message of a unary call over
/// `--max-request-bytes` is refused for its size first", and "Once the stop begins the server reads no further
/// message of an open stream". At `--max-request-bytes 4096` a raw peer has a `Put` stream open that put one
/// document, and does not acknowledge the stop's PING, so the server still takes its calls after SIGTERM. Once the
/// peer has read the stop's GOAWAY (the phase turned before the transport was told):
///
/// - a unary write whose prefix declares 4 097 bytes is `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, for each of the
///   five unary writes, and the same write within the limit is `UNAVAILABLE` with `PERSIA_CLOSED`;
/// - a read is served, and a read over the limit is refused for its size;
/// - a `Put` stream opened now with such a prefix is `PERSIA_CLOSED` with a count of 0: its message is not read;
/// - the stream that was open, to which the peer sends such a prefix now, is `PERSIA_CLOSED` with the count of
///   the document it put, and the peer's request id: not the refusal of a message the server no longer reads.
///
/// The peer then closes its connection, and the server exits 0 with no warning; the document is in the file, and
/// the refused delete left it there.
#[test]
fn an_oversize_message_during_the_stop_is_answered_as_the_spec_says() {
    let context = "oversize at the stop";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = lowered_with_notes(&path, r#"{"name": "notes", "fields": {}}"#, context);
    let mut peer = Peer::connect(server.addr, context);
    peer.acknowledges_pings = false;
    let open = peer.open("Put", Some("stop-put-open"));
    let before = prefixed(&put_request("notes", &[bare("before")]));
    peer.send(open, &before, false);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        wait_for_the_document(&runtime, &mut client, "notes", "before", context);
    }

    server.signal("-TERM");
    peer.until_goaway();
    calls_during_the_stop(&mut peer, context);
    peer.send(open, &prefix(4_097), false);
    let status = peer.answer(open).status(context);
    assert_closed(&status, &format!("{context}: the open Put stream"));
    assert_eq!(put_count(&status), Some("1"), "{context}: {status:?}");
    assert_eq!(
        request_id(status.metadata()).as_deref(),
        Some("stop-put-open")
    );
    drop(peer);

    let exit = server.exit();
    let log = server.log();
    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(log.contains("stopped"), "{context}: {log}");
    assert!(!log.contains("panicked"), "{context}: {log}");
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    verify(&path, context);
    let found = on_disk(&path);
    let notes = found.collection("notes").unwrap();
    assert_eq!(
        notes.get_json("before").unwrap(),
        Some(bare("before")),
        "{context}: the document of the open stream, which the refused delete left"
    );
}
