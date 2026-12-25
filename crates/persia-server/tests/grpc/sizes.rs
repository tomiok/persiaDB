//! Message sizes over the channel (SPEC §12.2 "Message sizes"; ROADMAP 13.0.5): the server reads a request message
//! of at most 17 MiB, 17 825 792 bytes, and does not bound what it sends.
//!
//! The numbers are written out. A test that named the server's constant would follow a change of it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::documents::{delete, get};
use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::*;

/// Held by each test here for its whole run, so that one message of 17 to 19 MiB is resident at a time, with its
/// copies in the client, the transport and the server, whatever the number of test threads.
static ONE_LARGE_MESSAGE: Mutex<()> = Mutex::new(());

fn one_large_message() -> MutexGuard<'static, ()> {
    // A test that failed while it held the lock left nothing behind it that the next one reads.
    ONE_LARGE_MESSAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// What a `DeleteRequest` or a `GetRequest` of the collection `notes` adds to its id, in bytes: 7 for the
/// collection (a tag, a length and `notes`), and a tag and a four-byte length for an id of 2 MiB to 256 MiB. A
/// `min_seq` of 0 is not written. The refusal below names the length it found, which checks this number.
const AROUND_THE_ID: usize = 12;

/// The limit is on the message's declared length, and tonic checks it before the service runs: a message of
/// exactly 17 825 792 bytes reaches the service, which answers as it does for any id of that size, and one byte
/// more is refused by the transport, with no embedded code.
#[test]
fn an_oversize_unary_request_is_refused_before_the_service_runs() {
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;

    // A message of 17 825 792 bytes: the service answers. Such an id is far above an id's 512 bytes, which the
    // embedded `delete` refuses and for which `get` has no document.
    let mut id = "i".repeat(17_825_792 - AROUND_THE_ID);
    let refused = delete(&served, &mut client, "notes", &id).unwrap_err();
    assert_eq!(refused.code(), Code::ResourceExhausted, "{refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some("PERSIA_LIMIT"),
        "{refused:?}"
    );
    let got = get(&served, &mut client, "notes", &id, 0).unwrap();
    assert_eq!((got.document_json, got.manifest_seq), (None, seq));

    // One byte more, 17 825 793: tonic's refusal.
    id.push('i');
    let to_delete = delete(&served, &mut client, "notes", &id).unwrap_err();
    let to_get = get(&served, &mut client, "notes", &id, 0).unwrap_err();
    drop(id);
    for (call, status) in [("Delete", to_delete), ("Get", to_get)] {
        assert_eq!(status.code(), Code::OutOfRange, "{call}: {status}");
        assert_eq!(
            text(status.metadata(), ERROR_CODE),
            None,
            "{call}: no embedded code, the service did not run"
        );
        assert!(
            is_generated(&request_id(status.metadata())),
            "{call}: {status:?}"
        );
        // The limit, and the length the message declared.
        assert!(status.message().contains("17825792"), "{call}: {status}");
        assert!(status.message().contains("17825793"), "{call}: {status}");
    }
    // The server goes on, and nothing was written.
    assert_eq!(served.stats(&mut client).manifest_seq, seq);

    drop(client);
    served.stop();
}

/// The server does not bound what it sends: `get` writes a number in its own form, so a text of 5 000 016 bytes
/// reads back as 19 000 016, above the 17 825 792 the server itself reads. The client's receive limit decides: a
/// default tonic client, at 4 MiB, refuses the response itself, and one that raised its limit reads it.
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
