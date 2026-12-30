//! `Delete` and `Get` over the channel (SPEC §12.2; ROADMAP 13.0.5): the embedded `delete` and `get_json` of a
//! collection, validated by the embedded API alone. The documents are put through the embedded handle `Served`
//! keeps.
//!
//! `Served` turns the background commits off, so "the seq did not move" is exact here as long as the memtable does
//! not fill (64 MiB by default: a write, also a refused one, checks it first and can commit). These tests write a
//! few small documents.

use tonic::Status;

use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::*;

/// A `notes` collection whose documents have fields.
const WITH_FIELDS: &str = concat!(
    r#"{"name": "notes", "fields": {"title": {"type": "text", "stored": true}, "#,
    r#""views": {"type": "i64", "stored": true}}}"#
);

/// `Delete` of `id` in `collection`: the response's `manifest_seq`.
pub(super) fn delete(
    served: &Served,
    client: &mut Client,
    collection: &str,
    id: &str,
) -> Result<u64, Status> {
    let request = proto::DeleteRequest {
        collection: collection.to_owned(),
        id: id.to_owned(),
    };
    served
        .runtime
        .block_on(client.delete(request))
        .map(|response| response.into_inner().manifest_seq)
}

/// `Get` of `id` in `collection`, from a commit at least `min_seq`.
pub(super) fn get(
    served: &Served,
    client: &mut Client,
    collection: &str,
    id: &str,
    min_seq: u64,
) -> Result<proto::GetResponse, Status> {
    let request = proto::GetRequest {
        collection: collection.to_owned(),
        id: id.to_owned(),
        min_seq,
    };
    served
        .runtime
        .block_on(client.get(request))
        .map(tonic::Response::into_inner)
}

/// `refused` is a status the service made for an embedded refusal: the gRPC code, the embedded code's name, the
/// embedded message, and a request id.
#[track_caller]
pub(super) fn assert_refused(
    refused: &Status,
    code: Code,
    name: &str,
    embedded: &persia::Error,
    what: &str,
) {
    assert_eq!(refused.code(), code, "{what}: {refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some(name),
        "{what}: {refused:?}"
    );
    assert_eq!(refused.message(), embedded.message(), "{what}");
    assert!(
        is_generated(&request_id(refused.metadata())),
        "{what}: {refused:?}"
    );
}

#[test]
fn get_returns_the_embedded_text_and_no_field_for_a_missing_id() {
    let served = Served::start_schema(OpenOptions::new(), WITH_FIELDS);
    let mut client = served.client();
    let rt = &served.runtime;
    // The keys in another order than `get` writes them: the text sent is the one `get_json` writes, not the one
    // that was put.
    rt.block_on(
        served
            .notes
            .put_json(r#"{"views": 7, "title": "first", "id": "a"}"#),
    )
    .unwrap();
    let seq = served.stats(&mut client).manifest_seq;

    let got = get(&served, &mut client, "notes", "a", 0).unwrap();
    assert_eq!(
        got.document_json.as_deref(),
        Some(r#"{"id":"a","title":"first","views":7}"#)
    );
    assert_eq!(
        got.document_json,
        rt.block_on(served.notes.get_json("a")).unwrap(),
        "the text of the embedded handle, unchanged"
    );
    assert_eq!(got.manifest_seq, seq);

    let missing = get(&served, &mut client, "notes", "b", 0).unwrap();
    assert_eq!(
        missing.document_json, None,
        "a document that is not there is an absent field, not an empty text"
    );
    assert_eq!(missing.manifest_seq, seq);

    // Committed, the document reads as the same text, and the seq is the one `Stats` has.
    let committed = served.commit(&mut client);
    assert!(committed > seq, "{seq} -> {committed}");
    let got = get(&served, &mut client, "notes", "a", committed).unwrap();
    assert_eq!(
        got.document_json.as_deref(),
        Some(r#"{"id":"a","title":"first","views":7}"#)
    );
    assert_eq!(got.manifest_seq, committed);
    assert_eq!(served.stats(&mut client).manifest_seq, committed);
    let missing = get(&served, &mut client, "notes", "b", committed).unwrap();
    assert_eq!(
        (missing.document_json, missing.manifest_seq),
        (None, committed)
    );

    drop(client);
    served.stop();
}

#[test]
fn delete_removes_the_document_and_succeeds_again() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let rt = &served.runtime;
    served.put("a");
    served.put("b");
    // Two puts that no call committed: a `Delete` that committed would move the seq.
    let seq = served.stats(&mut client).manifest_seq;

    assert_eq!(
        delete(&served, &mut client, "notes", "a").unwrap(),
        seq,
        "a delete asks for no commit"
    );
    let gone = get(&served, &mut client, "notes", "a", 0).unwrap();
    assert_eq!(gone.document_json, None);
    let kept = get(&served, &mut client, "notes", "b", 0).unwrap();
    assert_eq!(kept.document_json.as_deref(), Some(r#"{"id":"b"}"#));
    assert!(rt.block_on(served.notes.get("a")).unwrap().is_none());

    // Again, and an id that was never put: an id that has no document is not an error.
    assert_eq!(delete(&served, &mut client, "notes", "a").unwrap(), seq);
    assert_eq!(delete(&served, &mut client, "notes", "never").unwrap(), seq);
    assert_eq!(served.stats(&mut client).manifest_seq, seq);
    assert_eq!(on_disk(&served.path).committed_seq().unwrap(), seq);

    // The deletes were writes: a commit has something to commit, and a reader of the file finds them.
    let committed = served.commit(&mut client);
    assert!(committed > seq, "{seq} -> {committed}");
    let reader = on_disk(&served.path);
    let notes = reader.collection("notes").unwrap();
    assert!(notes.get("a").unwrap().is_none());
    assert!(notes.get("b").unwrap().is_some());

    drop(client);
    served.stop();
}

#[test]
fn delete_and_get_refusals_map_to_their_codes() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    served.put("a");
    served.put("b");
    // Two puts that no call committed: a call below that committed would move the seq.
    let seq = served.stats(&mut client).manifest_seq;

    // What the embedded API says to the same calls, on a database of its own.
    let dir = tempfile::tempdir().unwrap();
    let embedded = Db::open(dir.path().join("app.persia")).unwrap();
    let notes = embedded
        .create_collection_json(r#"{"name": "notes", "fields": {}}"#)
        .unwrap();
    let longest = "i".repeat(512);
    let too_long = "i".repeat(513);

    let empty = notes.delete("").unwrap_err();
    assert_eq!(empty.code(), ErrorCode::InvalidArgument);
    let refused = delete(&served, &mut client, "notes", "").unwrap_err();
    assert_refused(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        &empty,
        "Delete of an empty id",
    );

    let limit = notes.delete(&too_long).unwrap_err();
    assert_eq!(limit.code(), ErrorCode::Limit);
    let refused = delete(&served, &mut client, "notes", &too_long).unwrap_err();
    assert_refused(
        &refused,
        Code::ResourceExhausted,
        "PERSIA_LIMIT",
        &limit,
        "Delete of an id of 513 bytes",
    );
    // The longest id is deleted like any other, and like any other id that has no document.
    notes.delete(&longest).unwrap();
    assert_eq!(
        delete(&served, &mut client, "notes", &longest).unwrap(),
        seq
    );

    // `Get` has no refusal for an id: one that no document can have has no document.
    for id in ["", too_long.as_str()] {
        assert!(notes.get_json(id).unwrap().is_none());
        let got = get(&served, &mut client, "notes", id, 0).unwrap();
        assert_eq!(got.document_json, None, "an id of {} bytes", id.len());
        assert_eq!(got.manifest_seq, seq);
    }

    // A name no collection has, whatever its form: the embedded lookup's answer, for both calls.
    for name in ["absent", "", "Not A Name/"] {
        let missing = embedded.collection(name).unwrap_err();
        assert_eq!(missing.code(), ErrorCode::NotFound, "{name:?}");
        let refused = delete(&served, &mut client, name, "a").unwrap_err();
        assert_refused(
            &refused,
            Code::NotFound,
            "PERSIA_NOT_FOUND",
            &missing,
            "Delete",
        );
        let refused = get(&served, &mut client, name, "a", 0).unwrap_err();
        assert_refused(
            &refused,
            Code::NotFound,
            "PERSIA_NOT_FOUND",
            &missing,
            "Get",
        );
    }

    // A refused call wrote nothing and committed nothing.
    assert_eq!(served.stats(&mut client).manifest_seq, seq);
    for id in ["a", "b"] {
        let got = get(&served, &mut client, "notes", id, 0).unwrap();
        assert!(got.document_json.is_some(), "{id}");
    }

    embedded.close().unwrap();
    drop(client);
    served.stop();
}

#[test]
fn get_min_seq_is_a_floor_and_a_larger_one_is_a_conflict() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    served.put("a");
    let seq = served.commit(&mut client);

    // At the newest commit: served.
    let got = get(&served, &mut client, "notes", "a", seq).unwrap();
    assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"a"}"#));
    assert_eq!(got.manifest_seq, seq);
    // At the seq a collection that does not exist is NOT_FOUND: the control for the order below.
    assert_eq!(
        get(&served, &mut client, "absent", "a", seq)
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    // Above it: refused, and before the collection is looked up, so also for a collection that does not exist.
    for min_seq in [seq + 1, u64::MAX] {
        for collection in ["notes", "absent"] {
            let status = get(&served, &mut client, collection, "a", min_seq).unwrap_err();
            assert_eq!(status.code(), Code::Aborted, "{collection}: {status}");
            assert_eq!(
                text(status.metadata(), ERROR_CODE),
                Some("PERSIA_CONFLICT"),
                "{collection}: {status:?}"
            );
            let id = request_id(status.metadata());
            assert_eq!(
                status.message(),
                format!(
                    "PERSIA_CONFLICT: min_seq {min_seq} is above the newest commit of this node, {seq} \
                     (request id {id})"
                )
            );
        }
    }

    // A floor, not a snapshot: on the writer a put that is not committed is returned at `min_seq = seq`, with the
    // seq it is not in yet. The same `min_seq` above is still refused until a commit.
    served.put("b");
    let got = get(&served, &mut client, "notes", "b", seq).unwrap();
    assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"b"}"#));
    assert_eq!(got.manifest_seq, seq);
    assert_eq!(
        get(&served, &mut client, "notes", "b", seq + 1)
            .unwrap_err()
            .code(),
        Code::Aborted
    );
    let committed = served.commit(&mut client);
    assert!(committed > seq, "{seq} -> {committed}");
    let got = get(&served, &mut client, "notes", "b", committed).unwrap();
    assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"b"}"#));
    assert_eq!(got.manifest_seq, committed);

    drop(client);
    served.stop();
}

#[test]
fn a_read_only_node_gets_and_refuses_delete() {
    let served = Served::start_read_only();
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;

    let got = get(&served, &mut client, "notes", "stored", seq).unwrap();
    assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"stored"}"#));
    assert_eq!(got.manifest_seq, seq);

    // A read-only node refuses the write before it looks at the id.
    for id in ["stored", ""] {
        let status = delete(&served, &mut client, "notes", id).unwrap_err();
        assert_eq!(status.code(), Code::FailedPrecondition, "{id:?}: {status}");
        assert_eq!(
            text(status.metadata(), ERROR_CODE),
            Some("PERSIA_READ_ONLY"),
            "{id:?}: {status:?}"
        );
    }
    let got = get(&served, &mut client, "notes", "stored", 0).unwrap();
    assert_eq!(got.document_json.as_deref(), Some(r#"{"id":"stored"}"#));
    assert_eq!(got.manifest_seq, seq);

    drop(client);
    served.stop();
}

/// A `Get` that finds stored bytes gone, over the channel (ROADMAP 13.0.22's case in its local form, as the unit
/// test `a_read_of_missing_bytes_is_the_servers_and_its_cause_is_logged` of `src/status.rs`, whose file this is):
/// a file closed, opened again read-write, served, and cut under the server. The call answers `DATA_LOSS` with the
/// fixed text and the request id, and nothing of the file.
///
/// The file is built and closed before the server opens it: the process that wrote a file still reads what it
/// wrote. No block cache, so that the read goes to the file. Unix only: whether Windows lets a file be cut under a
/// database that holds it open is not known.
///
/// The close makes a commit, which finds the file cut and is refused, so `serve` returns its error (SPEC §4.5.3; ROADMAP
/// 13.0.26).
#[cfg(unix)]
#[test]
fn a_get_whose_segment_bytes_are_gone_answers_data_loss() {
    const DOCUMENTS: u32 = 2000;
    const CUT: u64 = 16384;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let notes = db
        .create_collection_json(
            r#"{"name": "notes", "fields": {"body": {"type": "text", "stored": true}}}"#,
        )
        .unwrap();
    let schema = notes.schema().unwrap();
    // Bodies that differ, drawn from 256 words: the file is several times the cut whatever the compression makes
    // of them, and its index stays small.
    let mut drawn = 0x9e37_79b9_u32;
    let docs: Vec<Document> = (0..DOCUMENTS)
        .map(|n| {
            let body: Vec<String> = (0..12)
                .map(|_| {
                    drawn = drawn.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    format!("w{:02x}", drawn >> 24)
                })
                .collect();
            let json = format!(r#"{{"id": "n{n:04}", "body": "{}"}}"#, body.join(" "));
            Document::from_json(&json, &schema).unwrap()
        })
        .collect();
    // One batch: one sync, where a put for each document would sync 2000 times.
    notes.put_batch(&docs).unwrap();
    db.close().unwrap();
    // Under 1 MiB, so no compaction is ever due (SPEC §4.6) and nothing replaces the file while it is cut.
    let len = std::fs::metadata(&path).unwrap().len();
    assert!((4 * CUT..1 << 20).contains(&len), "{len} bytes");

    let runtime = Runtime::new();
    let options = OpenOptions::new()
        .block_cache_bytes(0)
        .idle_flush(NEVER)
        .commit_interval(NEVER);
    let db = runtime
        .block_on(AsyncDb::open_with(options, &path))
        .unwrap();
    let notes = db.collection("notes").unwrap();
    let served = Served::serve(runtime, db, notes, dir, path, Duration::MAX);
    let mut client = served.client();
    // The last document put: the cut leaves the first bytes of the file.
    let last = format!("n{:04}", DOCUMENTS - 1);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&served.path)
        .unwrap()
        .set_len(CUT)
        .unwrap();

    let request = proto::GetRequest {
        collection: "notes".to_owned(),
        id: last,
        min_seq: 0,
    };
    let status = served
        .runtime
        .block_on(client.get(errors::with_id(request, "cut-7")))
        .unwrap_err();
    assert_eq!(status.code(), Code::DataLoss, "{status}");
    assert_eq!(
        text(status.metadata(), ERROR_CODE),
        Some("PERSIA_CORRUPT"),
        "{status:?}"
    );
    assert_eq!(request_id(status.metadata()), "cut-7");
    assert_eq!(
        status.message(),
        "PERSIA_CORRUPT: the server could not complete the call; its log has the details (request id cut-7)"
    );
    let directory = served.dir.path().display().to_string();
    assert!(!status.message().contains(&directory), "{status}");

    drop(client);
    served.stop.send(()).unwrap();
    let closed: anyhow::Result<()> = served.runtime.within(LIMIT, served.serving).unwrap();
    let closed = format!("{:#}", closed.unwrap_err());
    assert!(closed.contains("cut or grown from outside"), "{closed}");
}
