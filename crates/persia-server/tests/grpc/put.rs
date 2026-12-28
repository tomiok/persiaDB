//! `Put` over the channel (SPEC §12.2; ROADMAP 13.0.5): a client stream whose messages are each one batch for one
//! collection, put in order; what its answer means; and what a stream that fails, is cancelled or meets the stop
//! leaves and says.
//!
//! A `Put` stream acknowledges no message alone. A test that must know that a message was put reads one of its
//! documents through an embedded handle ([`seen`]), in a loop with the tests' limit; a stream that must stay open
//! is [`fed`], with its sender kept. The order of a stream against another call is never taken from the channel's
//! timing: the unit tests of `src/service.rs` poll the handler by hand.
//!
//! `Served` turns the background commits off, so "the seq did not move" is exact here as long as the memtable does
//! not fill (64 MiB by default: a write checks it first and can commit). These tests keep that default and write a
//! few small documents; the one test of a memtable that fills sets its own size.

use std::time::Instant;

use tonic::Status;

use super::documents::assert_refused;
use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::support::{fed, sent};
use super::*;

/// The metadata key of a `Put` status's count. Written out: the key's name is the wire contract.
pub(super) const PUT_COUNT: &str = "persia-put-count";

/// A `notes` collection whose documents have a title.
pub(super) const TITLED: &str =
    r#"{"name": "notes", "fields": {"title": {"type": "text", "stored": true}}}"#;

/// One message of a `Put` stream: these documents' JSON texts, for `collection`.
pub(super) fn batch<S: AsRef<str>>(collection: &str, documents: &[S]) -> proto::PutRequest {
    proto::PutRequest {
        collection: collection.to_owned(),
        documents_json: documents
            .iter()
            .map(|text| text.as_ref().to_owned())
            .collect(),
    }
}

/// The JSON text of a document with this id and no fields.
pub(super) fn bare(id: &str) -> String {
    format!(r#"{{"id":"{id}"}}"#)
}

/// `Put` of a stream of `messages` that then ends: the response's `manifest_seq`.
pub(super) fn put(
    served: &Served,
    client: &mut Client,
    messages: Vec<proto::PutRequest>,
) -> Result<u64, Status> {
    served
        .runtime
        .block_on(client.put(sent(messages)))
        .map(|response| response.into_inner().manifest_seq)
}

/// The `persia-put-count` of a status: absent means that the count is unknown, never zero.
pub(super) fn put_count(status: &Status) -> Option<&str> {
    text(status.metadata(), PUT_COUNT)
}

/// Whether `collection` has the document `id`, read through the embedded handle.
fn has(served: &Served, collection: &AsyncCollection, id: &str) -> bool {
    served
        .runtime
        .block_on(collection.get(id))
        .unwrap()
        .is_some()
}

/// Waits until the document `id` reads back through the embedded handle: the one way a test knows that the server
/// put a message of a stream that is still open. Each read drives the runtime, so the server's tasks run meanwhile.
#[track_caller]
pub(super) fn seen(served: &Served, collection: &AsyncCollection, id: &str) {
    let started = Instant::now();
    while !has(served, collection, id) {
        assert!(
            started.elapsed() < LIMIT,
            "the server never put the document {id:?}"
        );
        served.runtime.block_on(tokio::task::yield_now());
    }
}

/// `refused` is a status the `Put` handler returned for a refusal of its own or of the embedded API's: the gRPC
/// code, the embedded code's name, the count and a request id.
#[track_caller]
fn assert_counted(refused: &Status, code: Code, name: &str, count: &str) {
    assert_eq!(refused.code(), code, "{refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some(name),
        "{refused:?}"
    );
    assert_eq!(put_count(refused), Some(count), "{refused:?}");
    assert!(is_generated(&request_id(refused.metadata())), "{refused:?}");
}

/// A server over a new database with the collections `notes` and `other`, both of documents with a title, and a
/// handle on `other` taken as `Served` takes its handle on `notes`: before the database went to the server.
pub(super) fn start_two() -> (Served, AsyncCollection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = Runtime::new();
    let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
    let db = runtime
        .block_on(AsyncDb::open_with(options, &path))
        .unwrap();
    let notes = runtime.block_on(db.create_collection_json(TITLED)).unwrap();
    let other = runtime
        .block_on(db.create_collection_json(TITLED.replace("notes", "other")))
        .unwrap();
    assert_eq!(other.name(), "other");
    let served = Served::serve(runtime, db, notes, dir, path, Duration::MAX);
    (served, other)
}

#[test]
fn a_stream_puts_its_messages_in_order_and_its_answer_means_all_of_them() {
    let (served, other) = start_two();
    let mut client = served.client();
    let rt = &served.runtime;
    let before = served.stats(&mut client).manifest_seq;

    // Three messages to two collections; the id `a` is in the first and in the last.
    let messages = vec![
        batch(
            "notes",
            &[
                r#"{"id": "a", "title": "first"}"#,
                r#"{"id": "b", "title": "kept"}"#,
            ],
        ),
        batch("other", &[r#"{"id": "x", "title": "elsewhere"}"#]),
        batch("notes", &[r#"{"id": "a", "title": "last"}"#]),
    ];
    let seq = put(&served, &mut client, messages).unwrap();

    // The answer arrived: every document reads back, before any commit, each in its message's collection.
    let read =
        |collection: &AsyncCollection, id: &str| rt.block_on(collection.get_json(id)).unwrap();
    assert_eq!(
        read(&served.notes, "a").as_deref(),
        Some(r#"{"id":"a","title":"last"}"#),
        "the messages are put in order: the later value stays"
    );
    assert_eq!(
        read(&served.notes, "b").as_deref(),
        Some(r#"{"id":"b","title":"kept"}"#)
    );
    assert_eq!(
        read(&other, "x").as_deref(),
        Some(r#"{"id":"x","title":"elsewhere"}"#)
    );
    assert_eq!(read(&served.notes, "x"), None);
    assert_eq!(read(&other, "a"), None);

    // Put, not committed: the call asked for no commit, and the end of the stream made none.
    assert_eq!(seq, before, "a Put asks for no commit");
    assert_eq!(served.stats(&mut client).manifest_seq, before);
    assert_eq!(on_disk(&served.path).committed_seq().unwrap(), before);

    // The documents were writes: a `Commit` has something to commit, and a reader of the file finds them.
    let committed = served.commit(&mut client);
    assert!(committed > before, "{before} -> {committed}");
    let reader = on_disk(&served.path);
    let found = reader.collection("notes").unwrap();
    assert_eq!(
        found.get_json("a").unwrap().as_deref(),
        Some(r#"{"id":"a","title":"last"}"#)
    );
    let found = reader.collection("other").unwrap();
    assert!(found.get("x").unwrap().is_some());

    drop(client);
    served.stop();
}

/// The other side of "the seq did not move": a memtable that fills commits (SPEC §8.2 step 3), so a stream with
/// no `Commit` can return a `manifest_seq` that includes some of its documents.
#[test]
fn a_memtable_that_fills_commits_inside_a_put() {
    let served = Served::start_schema(OpenOptions::new().memtable_bytes(16 << 10), TITLED);
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    // 64 documents of 1 KiB in four messages: several times the memtable's 16 KiB.
    let title = "t".repeat(1024);
    let ids: Vec<String> = (0..64).map(|n| format!("d{n:02}")).collect();
    let messages = ids
        .chunks(16)
        .map(|ids| {
            let documents: Vec<String> = ids
                .iter()
                .map(|id| format!(r#"{{"id": "{id}", "title": "{title}"}}"#))
                .collect();
            batch("notes", &documents)
        })
        .collect();
    let seq = put(&served, &mut client, messages).unwrap();
    assert!(
        seq > before,
        "no commit inside the stream: {before} -> {seq}"
    );
    assert_eq!(served.stats(&mut client).manifest_seq, seq);
    for id in &ids {
        assert!(has(&served, &served.notes, id), "{id}");
    }

    drop(client);
    served.stop();
}

#[test]
fn a_failed_message_keeps_the_ones_before_it_and_reads_none_after() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    // Two documents; then a message whose second text is not JSON; then one more document.
    let messages = vec![
        batch("notes", &[bare("a"), bare("b")]),
        batch("notes", &[bare("c"), "not json".to_owned(), bare("d")]),
        batch("notes", &[bare("e")]),
    ];
    let status = put(&served, &mut client, messages).unwrap_err();
    // The count is the documents of the messages before the failing one: 2, neither the messages (1) nor the
    // documents read so far (5).
    assert_counted(
        &status,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "2",
    );
    // The position in its message, counted from 0, as the embedded `put_batch_json` says it.
    assert!(
        status.message().starts_with("document 1 of the batch: "),
        "{status}"
    );

    for id in ["a", "b"] {
        assert!(
            has(&served, &served.notes, id),
            "{id}: the message before stays"
        );
    }
    for id in ["c", "d"] {
        assert!(
            !has(&served, &served.notes, id),
            "{id}: the failing message is refused whole"
        );
    }
    assert!(
        !has(&served, &served.notes, "e"),
        "a message after the failing one was read"
    );
    assert_eq!(served.stats(&mut client).manifest_seq, before);

    drop(client);
    served.stop();
}

#[test]
fn an_empty_message_is_refused_and_an_empty_stream_is_not() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    let none: [&str; 0] = [];
    let messages = vec![batch("notes", &[bare("a")]), batch("notes", &none)];
    let status = put(&served, &mut client, messages).unwrap_err();
    assert_counted(
        &status,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "1",
    );
    assert_eq!(status.message(), "a Put message holds no document");
    assert!(has(&served, &served.notes, "a"));

    // A message that names no collection either: it is refused for its documents, before any lookup.
    let status = put(&served, &mut client, vec![proto::PutRequest::default()]).unwrap_err();
    assert_counted(
        &status,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "0",
    );

    // A stream of no message puts nothing and succeeds.
    assert_eq!(put(&served, &mut client, Vec::new()).unwrap(), before);
    assert_eq!(served.stats(&mut client).manifest_seq, before);

    drop(client);
    served.stop();
}

/// Every refusal of a message is the embedded one: the code and the message that `put_batch_json` gives the same
/// text on a database of its own, with the count of a stream that put nothing. The hostile texts are the ones a
/// probe of part 33 read on the pool's threads: none ends the process.
#[test]
fn every_refusal_of_a_message_maps_to_its_code() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    // What the embedded API says to the same texts, on a database of its own.
    let dir = tempfile::tempdir().unwrap();
    let embedded = Db::open(dir.path().join("app.persia")).unwrap();
    let notes = embedded
        .create_collection_json(r#"{"name": "notes", "fields": {}}"#)
        .unwrap();

    let invalid = (Code::InvalidArgument, "PERSIA_INVALID_ARGUMENT");
    let limit = (Code::ResourceExhausted, "PERSIA_LIMIT");
    let missing = (Code::NotFound, "PERSIA_NOT_FOUND");
    let dangling = format!(
        r#"{{"id": "a", "blob": {{"blob_id": "{}", "size": 3, "mime": "text/plain", "chunk_size": 4194304}}}}"#,
        "ab".repeat(32)
    );
    let unclosed = format!(r#"{{"id": "deep", "f": {}"#, r#"{"a": "#.repeat(500_000));
    let objects = format!(
        r#"{{"id": "deep", "f": {}1{}}}"#,
        r#"{"a": "#.repeat(100_000),
        "}".repeat(100_000)
    );
    let arrays = format!(
        r#"{{"id": "arr", "f": {}{}}}"#,
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    let twice = format!(
        r#"{{"id": "twice", {}}}"#,
        vec![r#""f": 1"#; 10_000].join(", ")
    );
    let rows = [
        (
            "an unknown field",
            r#"{"id": "a", "nope": 1}"#.to_owned(),
            invalid,
        ),
        (
            "an id of 513 bytes",
            format!(r#"{{"id": "{}"}}"#, "i".repeat(513)),
            limit,
        ),
        // The blob store answers its absence itself: no storage error reaches the classifier.
        ("a blob this database does not hold", dangling, missing),
        ("3 MiB that is not JSON", "x".repeat(3 << 20), invalid),
        ("2 MiB of open brackets", "[".repeat(2 << 20), invalid),
        ("500 000 nested objects, unclosed", unclosed, invalid),
        ("100 000 nested objects, closed", objects, invalid),
        ("100 000 nested arrays, closed", arrays, invalid),
        ("a NUL after the document", bare("nul") + "\0", invalid),
        ("the same key 10 000 times", twice, invalid),
    ];
    for (what, document, (code, name)) in rows {
        let same = notes.put_batch_json(&[&document]).unwrap_err();
        assert_eq!(same.code().as_str(), name, "{what}: {same}");
        let status = put(&served, &mut client, vec![batch("notes", &[document])]).unwrap_err();
        assert_refused(&status, code, name, &same, what);
        assert_eq!(put_count(&status), Some("0"), "{what}: {status:?}");
    }

    // A name no collection has: the embedded lookup's answer.
    let absent = embedded.collection("absent").unwrap_err();
    let status = put(&served, &mut client, vec![batch("absent", &[bare("a")])]).unwrap_err();
    assert_refused(
        &status,
        Code::NotFound,
        "PERSIA_NOT_FOUND",
        &absent,
        "a missing collection",
    );
    assert_eq!(put_count(&status), Some("0"), "{status:?}");

    // A refused message wrote nothing and committed nothing.
    assert_eq!(served.stats(&mut client).manifest_seq, before);
    assert!(!has(&served, &served.notes, "a"));
    embedded.close().unwrap();
    drop(client);
    served.stop();

    // A read-only node refuses the write before it reads a text: bad JSON is not an invalid argument there.
    let served = Served::start_read_only();
    let mut client = served.client();
    let same = on_disk(&served.path)
        .collection("notes")
        .unwrap()
        .put_batch_json(&["not json"])
        .unwrap_err();
    assert_eq!(same.code(), ErrorCode::ReadOnly);
    let status = put(&served, &mut client, vec![batch("notes", &["not json"])]).unwrap_err();
    assert_refused(
        &status,
        Code::FailedPrecondition,
        "PERSIA_READ_ONLY",
        &same,
        "bad JSON on a read-only node",
    );
    assert_eq!(put_count(&status), Some("0"), "{status:?}");
    drop(client);
    served.stop();
}

/// The collection is looked up when its message is put (SPEC §12.2): one dropped while the stream is open is
/// `NOT_FOUND` at the stream's next message, with the count of the messages put before the drop.
#[test]
fn a_collection_dropped_under_a_stream_is_not_found_at_its_next_message() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let rt = &served.runtime;

    let (sender, stream) = fed();
    let mut putting = client.clone();
    let call = rt.spawn(async move { putting.put(stream).await });
    sender
        .send(batch("notes", &[bare("a"), bare("b")]))
        .unwrap();
    seen(&served, &served.notes, "b");

    // Another call drops the collection under the open stream.
    let dropping = proto::DropCollectionRequest {
        name: "notes".to_owned(),
    };
    rt.block_on(client.drop_collection(dropping)).unwrap();
    sender.send(batch("notes", &[bare("c")])).unwrap();
    let status = rt.within(LIMIT, call).unwrap().unwrap_err();

    // The embedded lookup's answer for a name no collection has, on a database of its own.
    let dir = tempfile::tempdir().unwrap();
    let embedded = Db::open(dir.path().join("app.persia")).unwrap();
    let missing = embedded.collection("notes").unwrap_err();
    assert_refused(
        &status,
        Code::NotFound,
        "PERSIA_NOT_FOUND",
        &missing,
        "a dropped collection",
    );
    assert_eq!(
        put_count(&status),
        Some("2"),
        "the documents of the first message: {status:?}"
    );
    embedded.close().unwrap();

    drop((sender, client));
    served.stop();
}

/// A put replaces the document of its id (SPEC §8.3), so a stream sent again leaves the same documents: a client
/// that got no answer sends its stream again.
#[test]
fn a_stream_sent_twice_leaves_the_same_documents() {
    let served = Served::start_schema(OpenOptions::new(), TITLED);
    let mut client = served.client();
    let rt = &served.runtime;
    let stream = || {
        vec![
            batch(
                "notes",
                &[
                    r#"{"id": "a", "title": "first"}"#,
                    r#"{"id": "b", "title": "b"}"#,
                ],
            ),
            batch(
                "notes",
                &[
                    r#"{"id": "c", "title": "c"}"#,
                    r#"{"id": "a", "title": "last"}"#,
                ],
            ),
        ]
    };
    let texts = || ["a", "b", "c", "d"].map(|id| rt.block_on(served.notes.get_json(id)).unwrap());

    put(&served, &mut client, stream()).unwrap();
    let once = texts();
    assert_eq!(
        once,
        [
            Some(r#"{"id":"a","title":"last"}"#.to_owned()),
            Some(r#"{"id":"b","title":"b"}"#.to_owned()),
            Some(r#"{"id":"c","title":"c"}"#.to_owned()),
            None,
        ]
    );
    put(&served, &mut client, stream()).unwrap();
    assert_eq!(texts(), once);

    drop(client);
    served.stop();
}

/// A failed stream is answered at once (SPEC §12.2): the status arrives while the client has not ended its stream,
/// with the count of the messages put before the failing one.
#[test]
fn a_failed_stream_is_answered_while_the_client_still_sends() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();

    let (sender, stream) = fed();
    sender.send(batch("notes", &[bare("a")])).unwrap();
    sender.send(batch("notes", &["not json"])).unwrap();
    // The sender is kept: the stream has not ended when the status arrives.
    let status = served.runtime.block_on(client.put(stream)).unwrap_err();
    assert_counted(
        &status,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "1",
    );
    assert!(has(&served, &served.notes, "a"));

    drop((sender, client));
    served.stop();
}

/// A failed stream ends its call, not its connection: after 100 streams that failed while they were still open,
/// the same connection serves a `Commit` and a `Put`.
#[test]
fn a_failed_stream_leaves_its_connection_serving() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let before = served.stats(&mut client).manifest_seq;

    // Each stream's sender is kept to the end: no stream was ended by its client.
    let mut open = Vec::new();
    for n in 0..100 {
        let (sender, stream) = fed();
        sender
            .send(batch("notes", &[bare(&format!("d{n}"))]))
            .unwrap();
        sender.send(batch("notes", &["not json"])).unwrap();
        let status = served.runtime.block_on(client.put(stream)).unwrap_err();
        assert_eq!(status.code(), Code::InvalidArgument, "stream {n}: {status}");
        assert_eq!(put_count(&status), Some("1"), "stream {n}: {status:?}");
        open.push(sender);
    }

    let committed = served.commit(&mut client);
    assert!(committed > before, "{before} -> {committed}");
    let seq = put(&served, &mut client, vec![batch("notes", &[bare("after")])]).unwrap();
    assert_eq!(seq, committed);
    for id in ["d0", "d99", "after"] {
        assert!(has(&served, &served.notes, id), "{id}");
    }

    drop((open, client));
    served.stop();
}

/// The end of a stream writes nothing and asks for no commit (SPEC §12.2): tonic gives the handler the same end
/// for a stream its client cancelled as for one that ended, so a stream that is cancelled leaves the messages the
/// server put and nothing more.
///
/// A cancel has no acknowledgment to wait for. What is asserted holds whenever the server sees it: the seq is the
/// one of before, and both documents are there.
#[test]
fn a_cancelled_stream_keeps_what_it_put_and_its_end_writes_nothing() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let rt = &served.runtime;
    let before = served.stats(&mut client).manifest_seq;

    let (sender, stream) = fed();
    let mut putting = client.clone();
    let call = rt.spawn(async move { putting.put(stream).await });
    sender.send(batch("notes", &[bare("a")])).unwrap();
    sender.send(batch("notes", &[bare("b")])).unwrap();
    seen(&served, &served.notes, "a");
    seen(&served, &served.notes, "b");

    // The client cancels: its call is dropped, which resets the stream.
    call.abort();
    assert!(rt.within(LIMIT, call).unwrap_err().is_cancelled());
    drop(sender);
    // On the connection of the cancelled call: the server read the reset before these.
    for _ in 0..3 {
        assert_eq!(
            served.stats(&mut client).manifest_seq,
            before,
            "the end of a stream committed"
        );
    }
    assert_eq!(on_disk(&served.path).committed_seq().unwrap(), before);
    for id in ["a", "b"] {
        assert!(has(&served, &served.notes, id), "{id}");
    }

    drop(client);
    served.stop();
}

/// A client deadline that passes is tonic's status, made around the service: `CANCELLED`, with none of the
/// service's three keys, so no count (SPEC §12.2 "Errors").
///
/// The one wait of this file on the wall clock: the stream sends nothing, and its deadline of 50 ms passes.
#[test]
fn a_client_deadline_ends_a_silent_stream_with_tonics_status_and_no_count() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();

    let (sender, stream) = fed::<proto::PutRequest>();
    let mut request = tonic::Request::new(stream);
    request.set_timeout(Duration::from_millis(50));
    let status = served.runtime.block_on(client.put(request)).unwrap_err();
    assert_eq!(status.code(), Code::Cancelled, "{status}");
    for key in [ERROR_CODE, PUT_COUNT, "x-request-id"] {
        assert_eq!(text(status.metadata(), key), None, "{key}: {status:?}");
    }
    // The server goes on.
    served.stats(&mut client);

    drop((sender, client));
    served.stop();
}

/// SPEC §12.2 "The stop" and §14, over the channel: a stream that is open and idle when the stop begins is
/// answered `PERSIA_CLOSED` with its count, and does not hold the stop: `serve` returns under a bound that never
/// passes, with the stream's document in the final commit.
///
/// The stream is small and idle. A client that is still sending large messages at the stop may read a transport
/// error in place of this answer: no test asserts the answer there.
#[test]
fn the_stop_ends_a_stream_between_two_messages() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();

    let (sender, stream) = fed();
    let mut putting = client.clone();
    let call = served
        .runtime
        .spawn(async move { putting.put(stream).await });
    sender.send(batch("notes", &[bare("a")])).unwrap();
    seen(&served, &served.notes, "a");
    let before = served.stats(&mut client).manifest_seq;

    // The stop: the client neither sends nor ends its stream.
    served.stop.send(()).unwrap();
    let status = served.runtime.within(LIMIT, call).unwrap().unwrap_err();
    assert_counted(&status, Code::Unavailable, "PERSIA_CLOSED", "1");
    let id = request_id(status.metadata());
    assert_eq!(
        status.message(),
        format!("PERSIA_CLOSED: the server is stopping (request id {id})")
    );

    // The call is answered, so the connection ends with its client, and the stop without its bound.
    drop((sender, client));
    served
        .runtime
        .within(LIMIT, served.serving)
        .unwrap()
        .unwrap();
    let found = on_disk(&served.path);
    let after = found.committed_seq().unwrap();
    assert!(after > before, "the final commit: {before} -> {after}");
    let notes = found.collection("notes").unwrap();
    assert!(notes.get("a").unwrap().is_some());
}
