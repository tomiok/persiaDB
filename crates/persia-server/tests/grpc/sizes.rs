//! Message sizes over the channel at the default limits (SPEC §12.2 "Message sizes"; ROADMAP 13.0.5, 13.0.12): the
//! server reads a request message of at most 17 MiB, 17 825 792 bytes. A document that is too large has three
//! answers: the service's `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT` for a message over the request limit, which in
//! `Put` ends the stream with its count; the embedded `INVALID_ARGUMENT` for a text over 16 MiB; and the embedded
//! `PERSIA_LIMIT` for a text under 16 MiB whose stored encoding is over it. The lowered settings are in `limits`.
//!
//! The numbers are written out. A test that named the server's constant would follow a change of it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::documents::{assert_refused, delete, get};
use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::put::{bare, batch, put, put_count};
use super::support::{framed, message, raw, raw_with};
use super::*;

/// Held by each test here, and by the tests of `blobs` that send or read a blob of the cap, for its whole run, so
/// that one message of 16 to 19 MiB is resident at a time, with its copies in the client, the transport and the
/// server, whatever the number of test threads.
static ONE_LARGE_MESSAGE: Mutex<()> = Mutex::new(());

pub(super) fn one_large_message() -> MutexGuard<'static, ()> {
    // A test that failed while it held the lock left nothing behind it that the next one reads.
    ONE_LARGE_MESSAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// What a `DeleteRequest` or a `GetRequest` of the collection `notes` adds to its id, in bytes: 7 for the
/// collection (a tag, a length and `notes`), and a tag and a four-byte length for an id of 2 MiB to 256 MiB. A
/// `min_seq` of 0 is not written. The test below measures the messages it sends, which checks this number.
const AROUND_THE_ID: usize = 12;

/// The refusal of a request message over a request limit of `max` bytes (SPEC §12.2 "Message sizes"; ROADMAP
/// 13.0.12): `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, the call's request id, and the service's own text, which
/// names the limit and the flag and not the length the message declared.
#[track_caller]
pub(super) fn assert_oversize(status: &tonic::Status, max: u32, what: &str) {
    assert_eq!(status.code(), Code::ResourceExhausted, "{what}: {status}");
    assert_eq!(
        text(status.metadata(), ERROR_CODE),
        Some("PERSIA_LIMIT"),
        "{what}: {status:?}"
    );
    assert_eq!(
        status.message(),
        format!(
            "a request message longer than {max} bytes: the server reads at most that (--max-request-bytes)"
        ),
        "{what}"
    );
    assert!(
        !request_id(status.metadata()).is_empty(),
        "{what}: {status:?}"
    );
}

/// The limit is on the message's declared length, and tonic checks it before a handler runs: a message of
/// exactly 17 825 792 bytes reaches its handler, which answers as it does for any id of that size, and one byte
/// more is refused for its size, with the service's own status.
#[test]
fn an_oversize_unary_request_is_refused_before_the_service_runs() {
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;

    // A message of 17 825 792 bytes: the service answers. Such an id is far above an id's 512 bytes, which the
    // embedded `delete` refuses and for which `get` has no document.
    let mut id = "i".repeat(17_825_792 - AROUND_THE_ID);
    let measured = |id: &str| {
        persia_proto::encoded_len(&proto::DeleteRequest {
            collection: "notes".to_owned(),
            id: id.to_owned(),
        })
    };
    assert_eq!(measured(&id), 17_825_792);
    let refused = delete(&served, &mut client, "notes", &id).unwrap_err();
    assert_eq!(refused.code(), Code::ResourceExhausted, "{refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some("PERSIA_LIMIT"),
        "{refused:?}"
    );
    let got = get(&served, &mut client, "notes", &id, 0).unwrap();
    assert_eq!((got.document_json, got.manifest_seq), (None, seq));

    // One byte more, 17 825 793: the refusal of the message's size.
    id.push('i');
    assert_eq!(measured(&id), 17_825_793);
    let to_delete = delete(&served, &mut client, "notes", &id).unwrap_err();
    let to_get = get(&served, &mut client, "notes", &id, 0).unwrap_err();
    drop(id);
    for (call, status) in [("Delete", to_delete), ("Get", to_get)] {
        assert_oversize(&status, 17_825_792, call);
        assert!(
            is_generated(&request_id(status.metadata())),
            "{call}: {status:?}"
        );
        // The limit, and not the length the message declared.
        assert!(!status.message().contains("17825793"), "{call}: {status}");
    }
    // The server goes on, and nothing was written.
    assert_eq!(served.stats(&mut client).manifest_seq, seq);

    drop(client);
    served.stop();
}

/// What the server sends is not bound by what it reads: `get` writes a number in its own form, so a text of
/// 5 000 016 bytes reads back as 19 000 016, above the 17 825 792 the server itself reads and under the default
/// response limit of 128 MiB. The client's receive limit decides: a default tonic client, at 4 MiB, refuses the
/// response itself, with its own `OUT_OF_RANGE`, and one that raised its limit reads it.
#[test]
fn a_document_whose_text_grew_is_read_back() {
    let _one = one_large_message();
    let schema = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#;
    let served = Served::start_schema(OpenOptions::new(), schema);
    let rt = &served.runtime;
    // A million numbers of four bytes each, which `get` writes in eighteen.
    let numbers = vec!["1e15"; 1_000_000].join(",");
    let put = format!(r#"{{"id":"n","s":[{numbers}]}}"#);
    drop(numbers);
    assert_eq!(put.len(), 5_000_016);
    rt.block_on(served.notes.put_json(put)).unwrap();
    let request = || proto::GetRequest {
        collection: "notes".to_owned(),
        id: "n".to_owned(),
        min_seq: 0,
    };

    // A default client. The refusal is its own: it names the limit of 4 MiB, which is the client's and no limit
    // of the server's, and the response it refused arrived, with its headers.
    let mut client = served.client();
    let refused = rt.block_on(client.get(request())).unwrap_err();
    assert_eq!(refused.code(), Code::OutOfRange, "{refused}");
    assert!(refused.message().contains("4194304"), "{refused}");
    assert_eq!(text(refused.metadata(), ERROR_CODE), None, "{refused:?}");

    let mut raised = served.client().max_decoding_message_size(usize::MAX);
    let answer = rt.block_on(raised.get(request())).unwrap();
    assert!(is_generated(&request_id(answer.metadata())));
    let read = answer.into_inner().document_json.unwrap();
    assert_eq!(read.len(), 19_000_016);
    assert!(
        read.starts_with(r#"{"id":"n","s":[1000000000000000.0,1000000000000000.0,"#),
        "{:?}",
        read.get(..60)
    );
    assert!(read.ends_with(",1000000000000000.0]}"));
    // The text of the embedded handle, unchanged. Not `assert_eq!`: a failure would print both texts.
    let embedded = rt.block_on(served.notes.get_json("n")).unwrap();
    assert!(
        embedded.as_deref() == Some(read.as_str()),
        "not the embedded text"
    );

    drop((client, raised));
    served.stop();
}

/// A `notes` whose documents hold one stored value, `s`: what the texts below are made of.
const STORED: &str = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#;

/// The JSON text of a document of exactly `len` bytes: its id, and a string that fills the rest.
fn document(id: &str, len: usize) -> String {
    let around = format!(r#"{{"id":"{id}","s":""}}"#).len();
    let text = format!(r#"{{"id":"{id}","s":"{}"}}"#, "x".repeat(len - around));
    assert_eq!(text.len(), len);
    text
}

/// What a `PutRequest` of the collection `notes` adds to a document of 16 MiB and a second one of 16 KiB to
/// 2 MiB, in bytes: 7 for the collection, a tag and a four-byte length for the first text, a tag and a
/// three-byte length for the second. `of_two_documents` measures the message it builds, which checks this number.
const AROUND_TWO_DOCUMENTS: usize = 16;

/// A `PutRequest` of exactly `len` bytes: a document of 16 MiB, the largest text a document may have, and a
/// second document sized to the byte. One document cannot fill such a message: its text would be over 16 MiB.
fn of_two_documents(len: usize, large: &str, filler: &str) -> proto::PutRequest {
    let rest = len - AROUND_TWO_DOCUMENTS - 16_777_216;
    let message = proto::PutRequest {
        collection: "notes".to_owned(),
        documents_json: vec![document(large, 16_777_216), document(filler, rest)],
    };
    assert_eq!(persia_proto::encoded_len(&message), len);
    message
}

/// Whether `notes` has the document `id`, read through the embedded handle.
fn has(served: &Served, id: &str) -> bool {
    served
        .runtime
        .block_on(served.notes.get(id))
        .unwrap()
        .is_some()
}

/// A database of its own with the same `notes`: what the embedded API says to a text.
fn twin() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    db.create_collection_json(STORED).unwrap();
    (dir, db)
}

/// A document's text may have 16 MiB, 16 777 216 bytes: `Put` takes it, and `Get` returns it byte for byte to a
/// client that raised its own receive limit.
#[test]
fn a_document_of_16_mib_round_trips() {
    let _one = one_large_message();
    let served = Served::start_schema(OpenOptions::new(), STORED);
    let mut client = served.client();

    let text = document("large", 16_777_216);
    put(&served, &mut client, vec![batch("notes", &[&text])]).unwrap();

    let mut raised = served.client().max_decoding_message_size(usize::MAX);
    let got = served
        .runtime
        .block_on(raised.get(proto::GetRequest {
            collection: "notes".to_owned(),
            id: "large".to_owned(),
            min_seq: 0,
        }))
        .unwrap()
        .into_inner();
    let read = got.document_json.unwrap();
    assert_eq!(read.len(), 16_777_216);
    // Not `assert_eq!`: a failure would print both texts.
    assert!(read == text, "not the text that was put");

    drop((client, raised));
    served.stop();
}

/// The limit is on the message: one of exactly 17 825 792 bytes is applied, and so is one of a byte less. Each
/// holds a document of 16 MiB and a second one that fills it to the byte, and both documents are there.
#[test]
fn a_message_of_exactly_the_maximum_is_applied() {
    let _one = one_large_message();
    let served = Served::start_schema(OpenOptions::new(), STORED);
    let mut client = served.client();

    for (len, large, filler) in [
        (17_825_792, "large", "filler"),
        (17_825_791, "larg2", "fille2"),
    ] {
        let message = of_two_documents(len, large, filler);
        put(&served, &mut client, vec![message]).unwrap_or_else(|status| panic!("{len}: {status}"));
        assert!(has(&served, large), "{len}: the document of 16 MiB");
        assert!(has(&served, filler), "{len}: the second document");
    }

    drop(client);
    served.stop();
}

/// One byte more, 17 825 793, and the message is refused before the handler reads it: the stream ends with the
/// service's refusal of the message's size, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, and with the count of the
/// message before it. Nothing of the refused message is put.
#[test]
fn a_message_one_byte_over_the_maximum_ends_the_stream_with_its_count() {
    let _one = one_large_message();
    let served = Served::start_schema(OpenOptions::new(), STORED);
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;

    let messages = vec![
        batch("notes", &[bare("ok")]),
        of_two_documents(17_825_793, "large", "filler"),
    ];
    let status = put(&served, &mut client, messages).unwrap_err();
    assert_oversize(&status, 17_825_792, "a later message");
    // The limit, and not the length the message declared.
    assert!(!status.message().contains("17825793"), "{status}");
    assert_eq!(put_count(&status), Some("1"), "{status:?}");
    assert!(is_generated(&request_id(status.metadata())), "{status:?}");

    assert!(has(&served, "ok"));
    assert!(!has(&served, "large") && !has(&served, "filler"));
    // The server goes on, and the stream committed nothing.
    assert_eq!(served.stats(&mut client).manifest_seq, seq);

    drop(client);
    served.stop();
}

/// A document's text of 16 777 217 bytes, in a message under the limit: the refusal is the embedded API's, with
/// the code `put_json` answers such a text and the message of `put_batch_json`, which starts with the document's
/// position.
#[test]
fn a_document_over_16_mib_under_the_cap_gets_the_embedded_refusal() {
    let _one = one_large_message();
    let served = Served::start_schema(OpenOptions::new(), STORED);
    let mut client = served.client();
    let text = document("over", 16_777_217);

    let (_dir, embedded) = twin();
    let notes = embedded.collection("notes").unwrap();
    let alone = notes.put_json(&text).unwrap_err();
    assert_eq!(alone.code(), ErrorCode::InvalidArgument, "{alone}");
    let same = notes.put_batch_json(&[&text]).unwrap_err();
    assert_eq!(
        same.message(),
        "document 0 of the batch: invalid document JSON: 16777217 bytes, at most 16777216"
    );

    let status = put(&served, &mut client, vec![batch("notes", &[&text])]).unwrap_err();
    assert_refused(
        &status,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        &same,
        "a text of 16 777 217 bytes",
    );
    assert_eq!(put_count(&status), Some("0"), "{status:?}");
    assert!(!has(&served, "over"));

    embedded.close().unwrap();
    drop(client);
    served.stop();
}

/// A request the generated client would not send: a first message that declares 17 825 793 bytes, and after its
/// five bytes a well-formed small message. The stream ends at the declared length, and nothing after it is read:
/// the small message's document is not there.
#[test]
fn an_oversize_message_ends_the_stream_and_nothing_inside_it_is_read() {
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut channel = served.runtime.channel(served.addr);

    // A `PutRequest` by hand: the collection `notes` and one document, `{"id":"z"}`, each a tag, a length and
    // the text.
    let small = "\u{0a}\u{05}notes\u{12}\u{0a}{\"id\":\"z\"}";
    // 00 01 10 00 01: not compressed, 0x0110_0001 bytes.
    let body = framed(0, 17_825_793, "") + &message(small);
    assert_eq!(
        body.as_bytes().first_chunk(),
        Some(&[0x00, 0x01, 0x10, 0x00, 0x01])
    );
    let status = served
        .runtime
        .block_on(raw(&mut channel, "/persia.v1.PersiaService/Put", body));
    assert_oversize(&status, 17_825_792, "a first message");
    assert!(!status.message().contains("17825793"), "{status}");
    assert_eq!(put_count(&status), Some("0"), "{status:?}");
    assert!(is_generated(&request_id(status.metadata())), "{status:?}");
    assert!(!has(&served, "z"));

    // The same small message alone, on the same connection, is one the server reads: the document was well formed.
    let status = served.runtime.block_on(raw(
        &mut channel,
        "/persia.v1.PersiaService/Put",
        message(small),
    ));
    assert_eq!(status.code(), Code::Ok, "{status}");
    assert!(has(&served, "z"));

    drop(channel);
    served.stop();
}

/// The second refusal of a document that is too large: a text under 16 MiB whose stored encoding is over it. A
/// number is stored in eight bytes however short its text, so 1 000 000 numbers of three bytes and a string of
/// 12 000 000 bytes, a text of 16 000 021 bytes, encode to more than a document may have. That is a limit, not
/// an invalid text: `RESOURCE_EXHAUSTED` and `PERSIA_LIMIT`, with the embedded message.
#[test]
fn a_text_under_16_mib_whose_encoding_is_over_is_a_limit() {
    let _one = one_large_message();
    let served = Served::start_schema(OpenOptions::new(), STORED);
    let mut client = served.client();

    let numbers = vec!["1e1"; 1_000_000].join(",");
    let text = format!(
        r#"{{"id":"a","s":[[{numbers}],"{}"]}}"#,
        "x".repeat(12_000_000)
    );
    drop(numbers);
    assert_eq!(text.len(), 16_000_021);

    let (_dir, embedded) = twin();
    let same = embedded
        .collection("notes")
        .unwrap()
        .put_batch_json(&[&text])
        .unwrap_err();
    assert_eq!(same.code(), ErrorCode::Limit, "{same}");
    assert!(
        same.message()
            .contains("document encodes to 21000019 bytes, at most 16777216"),
        "{same}"
    );

    let status = put(&served, &mut client, vec![batch("notes", &[&text])]).unwrap_err();
    assert_refused(
        &status,
        Code::ResourceExhausted,
        "PERSIA_LIMIT",
        &same,
        "a text whose encoding is over 16 MiB",
    );
    assert_eq!(put_count(&status), Some("0"), "{status:?}");
    assert!(!has(&served, "a"));

    embedded.close().unwrap();
    drop(client);
    served.stop();
}

/// SPEC §12.2 "Message sizes" and "Errors": a message whose prefix sets the compressed flag is the transport's to
/// refuse, before its length is looked at: `INTERNAL`, also for a declared length over the limit, where the same
/// prefix without the flag is the service's refusal. A `grpc-encoding` the server does not take is `UNIMPLEMENTED`.
/// Neither has a `persia-error-code`. In `Put` the first reaches the handler, which adds the stream's count, and the
/// second does not.
#[test]
fn a_compressed_message_is_the_transports_to_refuse_at_any_length() {
    let served = Served::start(OpenOptions::new());
    let mut channel = served.runtime.channel(served.addr);
    for (call, count) in [("Stats", None), ("Put", Some("0"))] {
        let path = format!("/persia.v1.PersiaService/{call}");
        for declared in [0, 17_825_793, 0x7f7f_7f7f] {
            let what = format!("{call}, {declared} bytes declared");
            let status = served
                .runtime
                .block_on(raw(&mut channel, &path, framed(1, declared, "")));
            assert_eq!(status.code(), Code::Internal, "{what}: {status}");
            assert_eq!(text(status.metadata(), ERROR_CODE), None, "{what}");
            assert_eq!(put_count(&status), count, "{what}");

            let gzip = [("grpc-encoding", "gzip")];
            let status = served.runtime.block_on(raw_with(
                &mut channel,
                &path,
                &gzip,
                framed(1, declared, ""),
            ));
            assert_eq!(status.code(), Code::Unimplemented, "{what}: {status}");
            assert_eq!(text(status.metadata(), ERROR_CODE), None, "{what}");
            assert_eq!(put_count(&status), None, "{what}");
            assert!(is_generated(&request_id(status.metadata())), "{what}");
        }
        let status = served
            .runtime
            .block_on(raw(&mut channel, &path, framed(0, 17_825_793, "")));
        assert_oversize(&status, 17_825_792, call);
    }
    drop(channel);
    served.stop();
}
