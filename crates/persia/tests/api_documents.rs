//! Documents and blobs through the embedded API: `put`, `put_batch`, `put_batch_json`, `delete`, `get`, `commit`,
//! blobs (ROADMAP 10.1.3, 13.0.5; SPEC §6.4, §8.1, §8.2, §9.6).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // Tests: inputs are fixed.

use std::io::Read as _;

use persia::{
    Blob, BlobRef, Collection, Db, Document, Durability, ErrorCode, FieldKind, OpenOptions,
    PutBlobOptions, SchemaBuilder, TextOptions, Value,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

fn notes(db: &Db) -> Collection {
    let schema = SchemaBuilder::new("notes")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    db.create_collection(schema).unwrap()
}

fn note(c: &Collection, id: &str, body: &str) -> Document {
    let field = c.schema().unwrap().field("body").unwrap().id();
    Document::new(id).with(field, Value::String(body.to_owned()))
}

fn body(c: &Collection, id: &str) -> Option<String> {
    let field = c.schema().unwrap().field("body").unwrap().id();
    c.get(id).unwrap().map(|d| match d.get(field) {
        Some(Value::String(s)) => s.clone(),
        other => panic!("{other:?}"),
    })
}

#[test]
fn put_get_replace_delete_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let c = notes(&db);
    c.put(&note(&c, "a", "first")).unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("first"));
    c.put(&note(&c, "a", "second")).unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("second"));
    c.put_batch(&[note(&c, "b", "bee"), note(&c, "c", "sea")])
        .unwrap();
    c.delete("c").unwrap();
    c.delete("never").unwrap();
    assert_eq!(body(&c, "c"), None);
    db.commit().unwrap();
    c.put(&note(&c, "d", "after the commit")).unwrap();
    c.commit().unwrap();
    db.close().unwrap();

    let db = Db::open(&path).unwrap();
    let c = db.collection("notes").unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("second"));
    assert_eq!(body(&c, "b").as_deref(), Some("bee"));
    assert_eq!(body(&c, "c"), None);
    assert_eq!(body(&c, "d").as_deref(), Some("after the commit"));
}

#[test]
fn writes_that_were_not_committed_survive_a_reopen() {
    // Fsync by default: a put that returned is in the log, and the next open replays it.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let c = notes(&db);
    c.put(&note(&c, "a", "logged")).unwrap();
    c.clone()
        .with_durability(Durability::Buffered)
        .put(&note(&c, "b", "buffered"))
        .unwrap();
    db.close().unwrap();
    let db = Db::open(&path).unwrap();
    let c = db.collection("notes").unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("logged"));
    assert_eq!(
        body(&c, "b").as_deref(),
        Some("buffered"),
        "the close committed it"
    );
}

#[test]
fn json_in_and_out() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let c = db
        .create_collection_json(
            r#"{"name": "products", "fields": {"title": {"type": "text"}, "price": {"type": "f64", "stored": true}}}"#,
        )
        .unwrap();
    c.put_json(r#"{"id": "p1", "title": "Lamp", "price": 19.5}"#)
        .unwrap();
    assert_eq!(
        c.get_json("p1").unwrap().as_deref(),
        Some(r#"{"id":"p1","price":19.5,"title":"Lamp"}"#)
    );
    assert_eq!(c.get_json("p2").unwrap(), None);
    for bad in [
        "not json",
        r#"{"title": "no id"}"#,
        r#"{"id": "p1", "price": "free"}"#,
        r#"{"id": "p1", "unknown": 1}"#,
        r#"{"id": ""}"#,
    ] {
        let err = c.put_json(bad).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{bad}: {err}");
    }
    let long_id = format!(r#"{{"id": "{}"}}"#, "x".repeat(513));
    assert_eq!(c.put_json(&long_id).unwrap_err().code(), ErrorCode::Limit);
}

#[test]
fn a_rejected_document_ends_a_batch_and_keeps_the_ones_before() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let c = notes(&db);
    let bad = Document::new("");
    let err = c
        .put_batch(&[note(&c, "a", "kept"), bad, note(&c, "z", "never")])
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
    assert_eq!(body(&c, "a").as_deref(), Some("kept"));
    assert_eq!(body(&c, "z"), None);
    // The writer is not poisoned by a rejection.
    c.put(&note(&c, "b", "fine")).unwrap();
}

/// `put_batch_json` reads every text before it puts any document (ROADMAP 13.0.5; ADR-0063, amended): a text that is
/// not a valid document of the schema refuses the whole call, and nothing is put or logged. Its message starts with
/// the text's position counted from zero, the convention of the document `put_batch` rejects: the second of a batch
/// is `document 1 of the batch`.
#[test]
fn put_batch_json_reads_every_text_before_it_puts_any() {
    const FIRST: &str = r#"{"id": "a", "body": "first"}"#;
    const LAST: &str = r#"{"id": "z", "body": "last"}"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let c = notes(&db);

    // The convention, as `put_batch` states it for the document it rejects (an empty id), in a collection of its own.
    let other = SchemaBuilder::new("other").build().unwrap();
    let other = db.create_collection(other).unwrap();
    let rejected = other
        .put_batch(&[Document::new("a"), Document::new(""), Document::new("z")])
        .unwrap_err();
    assert_eq!(rejected.code(), ErrorCode::InvalidArgument, "{rejected}");
    assert!(
        rejected.message().starts_with("document 1 of the batch: "),
        "{rejected}"
    );

    let seq = db.committed_seq().unwrap();
    // A text that is not JSON, and a document the schema's rules refuse: an id of 513 bytes is past a limit.
    let long_id = format!(r#"{{"id": "{}"}}"#, "x".repeat(513));
    for (bad, code) in [
        ("not json", ErrorCode::InvalidArgument),
        (long_id.as_str(), ErrorCode::Limit),
    ] {
        let err = c.put_batch_json(&[FIRST, bad, LAST]).unwrap_err();
        assert_eq!(err.code(), code, "{err}");
        assert!(
            err.message().starts_with("document 1 of the batch: "),
            "the second text, counted from zero: {err}"
        );
        // The first text of a batch is `document 0`.
        let err = c.put_batch_json(&[bad, FIRST, LAST]).unwrap_err();
        assert_eq!(err.code(), code, "{err}");
        assert!(
            err.message().starts_with("document 0 of the batch: "),
            "{err}"
        );
        // Nothing was put: neither the text before the bad one nor the one after it.
        assert_eq!(body(&c, "a"), None, "{bad:.20}");
        assert_eq!(body(&c, "z"), None, "{bad:.20}");
        // And no commit ran. `committed_seq` moves at a commit only, so this line does not tell a put from none: the
        // two lines above do.
        assert_eq!(db.committed_seq().unwrap(), seq, "{bad:.20}");
    }
    // No text: nothing to read, nothing put, as `put_batch` of no document.
    c.put_batch_json::<&str>(&[]).unwrap();
    c.put_batch(&[]).unwrap();
    assert_eq!(body(&c, "a"), None);

    // A refused call left the writer as it was: the same texts without the bad one are put, as owned strings too.
    c.put_batch_json(&[FIRST, LAST]).unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("first"));
    assert_eq!(body(&c, "z").as_deref(), Some("last"));
    c.put_batch_json(&[r#"{"id": "m", "body": "owned"}"#.to_owned()])
        .unwrap();
    assert_eq!(body(&c, "m").as_deref(), Some("owned"));
    // The texts are put in their order: an id named twice keeps its last text.
    c.put_batch_json(&[
        r#"{"id": "r", "body": "one"}"#,
        r#"{"id": "r", "body": "two"}"#,
        r#"{"id": "s", "body": "after"}"#,
    ])
    .unwrap();
    assert_eq!(body(&c, "r").as_deref(), Some("two"));
    assert_eq!(body(&c, "s").as_deref(), Some("after"));
    db.close().unwrap();

    // Nothing of a refused call was logged either: a reopen replays the log and finds what was put, no more.
    let db = Db::open(&path).unwrap();
    let c = db.collection("notes").unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("first"));
    assert_eq!(body(&c, "z").as_deref(), Some("last"));
    assert_eq!(body(&c, "m").as_deref(), Some("owned"));
    assert_eq!(body(&c, "r").as_deref(), Some("two"));
    assert!(c.get(&"x".repeat(513)).unwrap().is_none());
}

/// `put_batch_json` reserves nothing from the number of texts it is given (ROADMAP 13.0.5): through the server that
/// number is a peer's, and a text with nothing in it is 2 bytes of a message. The texts here have no size, so the
/// slice names more of them than any allocation holds: a call that sized its documents from `docs.len()` before it
/// read a text panics on that capacity, where this one refuses the first text.
#[test]
fn put_batch_json_reserves_nothing_from_the_number_of_texts() {
    const EMPTY: &str = "";
    #[derive(Clone, Copy)]
    struct NoText;
    impl AsRef<str> for NoText {
        fn as_ref(&self) -> &str {
            EMPTY
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let c = notes(&db);

    let err = c.put_batch_json(&[NoText; usize::MAX]).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
    assert!(
        err.message().starts_with("document 0 of the batch: "),
        "{err}"
    );
    // The writer is as it was.
    c.put_batch_json(&[r#"{"id": "a", "body": "after"}"#])
        .unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("after"));
}

/// Whether the database can be written is checked before any text is read (ADR-0063, amended for ROADMAP 13.0.5,
/// item 4): a read-only database answers `ReadOnly` whatever the texts hold, also for a collection that was dropped.
#[test]
fn put_batch_json_on_a_read_only_database_is_read_only_whatever_the_texts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = Db::open(&path).unwrap();
    let c = notes(&writer);
    c.put(&note(&c, "a", "x")).unwrap();
    writer.commit().unwrap();

    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    let c = reader.collection("notes").unwrap();
    let long_id = format!(r#"{{"id": "{}"}}"#, "x".repeat(513));
    let texts: [&[&str]; 5] = [
        &["not json"],
        &[r#"{"id": "b", "body": "valid"}"#, "not json"],
        &[long_id.as_str()],
        &[r#"{"id": "b", "body": "valid"}"#],
        &[],
    ];
    for docs in texts {
        let err = c.put_batch_json(docs).unwrap_err();
        assert_eq!(err.code(), ErrorCode::ReadOnly, "{docs:?}: {err}");
    }
    assert_eq!(body(&c, "b"), None);

    // The same check comes before the collection's lookup: the reader sees the drop, and still answers `ReadOnly`.
    writer.drop_collection("notes").unwrap();
    reader.refresh().unwrap();
    assert_eq!(c.get("a").unwrap_err().code(), ErrorCode::NotFound);
    for docs in texts {
        let err = c.put_batch_json(docs).unwrap_err();
        assert_eq!(err.code(), ErrorCode::ReadOnly, "{docs:?}: {err}");
    }
    reader.close().unwrap();
    writer.close().unwrap();
}

/// A dropped collection answers `NotFound` before a text is read (ADR-0063, amended for ROADMAP 13.0.5, item 4):
/// whatever the texts hold, and for no text at all.
#[test]
fn put_batch_json_on_a_dropped_collection_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let c = notes(&db);
    db.drop_collection("notes").unwrap();
    let long_id = format!(r#"{{"id": "{}"}}"#, "x".repeat(513));
    let texts: [&[&str]; 5] = [
        &["not json"],
        &[r#"{"id": "b", "body": "valid"}"#, "not json"],
        &[long_id.as_str()],
        &[r#"{"id": "b", "body": "valid"}"#],
        &[],
    ];
    for docs in texts {
        let err = c.put_batch_json(docs).unwrap_err();
        assert_eq!(err.code(), ErrorCode::NotFound, "{docs:?}: {err}");
    }
    // The name is free again: a collection created under it holds none of the refused documents.
    let c = notes(&db);
    assert_eq!(body(&c, "b"), None);
}

#[test]
fn writes_to_a_missing_collection_or_a_read_only_database_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let c = notes(&db);
    c.put(&note(&c, "a", "x")).unwrap();
    db.drop_collection("notes").unwrap();
    for err in [
        c.put(&Document::new("a")).unwrap_err(),
        c.put_batch(&[Document::new("a")]).unwrap_err(),
        c.delete("a").unwrap_err(),
        c.get("a").unwrap_err(),
        c.put_json(r#"{"id": "a"}"#).unwrap_err(),
        c.put_batch_json(&[r#"{"id": "a"}"#]).unwrap_err(),
    ] {
        assert_eq!(err.code(), ErrorCode::NotFound, "{err}");
    }
    let c = notes(&db);
    c.put(&note(&c, "a", "x")).unwrap();
    db.close().unwrap();

    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    let c = reader.collection("notes").unwrap();
    assert_eq!(body(&c, "a").as_deref(), Some("x"));
    let blob = Blob::from_reader(&b"bytes"[..]);
    for err in [
        c.put(&Document::new("b")).unwrap_err(),
        c.put_batch(&[Document::new("b")]).unwrap_err(),
        c.put_batch_json(&[r#"{"id": "b"}"#]).unwrap_err(),
        c.delete("a").unwrap_err(),
        c.put_with_blob(&Document::new("b"), blob).unwrap_err(),
        c.commit().unwrap_err(),
        reader.commit().unwrap_err(),
        reader
            .put_blob(&b"x"[..], &PutBlobOptions::default())
            .unwrap_err(),
    ] {
        assert_eq!(err.code(), ErrorCode::ReadOnly, "{err}");
    }
}

#[test]
fn every_call_fails_closed_after_close() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let c = notes(&db);
    let blob = db
        .put_blob(&b"hello"[..], &PutBlobOptions::default())
        .unwrap();
    let mut reader = db.get_blob(&blob).unwrap();
    db.close().unwrap();
    for err in [
        c.put(&Document::new("a")).unwrap_err(),
        c.put_batch(&[Document::new("a")]).unwrap_err(),
        c.delete("a").unwrap_err(),
        c.get("a").unwrap_err(),
        c.get_json("a").unwrap_err(),
        c.put_json(r#"{"id": "a"}"#).unwrap_err(),
        c.put_batch_json(&["not json"]).unwrap_err(),
        c.commit().unwrap_err(),
        c.put_with_blob(&Document::new("a"), Blob::Stored(blob.clone()))
            .unwrap_err(),
    ] {
        assert_eq!(err.code(), ErrorCode::Closed, "{err}");
    }
    let mut out = Vec::new();
    let io = reader.read_to_end(&mut out).unwrap_err();
    let inner = io
        .get_ref()
        .unwrap()
        .downcast_ref::<persia::Error>()
        .unwrap();
    assert_eq!(inner.code(), ErrorCode::Closed);
}

#[test]
fn blobs_stored_read_and_referenced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let files = db
        .create_collection_json(r#"{"name": "files", "fields": {}}"#)
        .unwrap();
    let bytes: Vec<u8> = (0..(9u32 << 20))
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();

    // Bytes with the document: stored, then the document logged with the reference.
    let attached = files
        .put_with_blob(&Document::new("big"), Blob::from_reader(&bytes[..]))
        .unwrap();
    assert_eq!(attached.size(), u64::try_from(bytes.len()).unwrap());
    let got = files.get("big").unwrap().unwrap();
    assert_eq!(got.blob_ref(), Some(&attached));
    // Streamed in windows: more than one of them here.
    let debug = format!("{:?}", db.get_blob(&attached).unwrap());
    assert!(
        debug.starts_with("BlobReader") && debug.contains("offset: 0"),
        "{debug}"
    );
    let mut streamed = Vec::new();
    db.get_blob(&attached)
        .unwrap()
        .read_to_end(&mut streamed)
        .unwrap();
    assert_eq!(streamed, bytes);
    assert_eq!(
        db.get_blob_range(&attached, 5..10).unwrap(),
        bytes[5..10].to_vec()
    );

    // From a file.
    let on_disk = dir.path().join("upload.bin");
    std::fs::write(&on_disk, b"from a file").unwrap();
    let from_path = files
        .put_with_blob(&Document::new("file"), Blob::from_path(&on_disk))
        .unwrap();
    assert_eq!(db.get_blob_range(&from_path, 0..4).unwrap(), b"from");
    let missing = files
        .put_with_blob(
            &Document::new("nofile"),
            Blob::from_path(dir.path().join("missing.bin")),
        )
        .unwrap_err();
    assert_eq!(missing.code(), ErrorCode::NotFound, "{missing}");
    assert!(files.get("nofile").unwrap().is_none());

    // Stored on its own, then referenced: by `Blob::Stored`, or carried by the document.
    let alone = db
        .put_blob(&b"alone"[..], &PutBlobOptions::default())
        .unwrap();
    files
        .put_with_blob(&Document::new("ref"), Blob::Stored(alone.clone()))
        .unwrap();
    let mut carried = Document::new("carried");
    carried.set_blob_ref(Some(alone.clone()));
    files.put(&carried).unwrap();
    files
        .put_batch(&[carried.clone(), Document::new("plain")])
        .unwrap();
    assert_eq!(
        files.get("carried").unwrap().unwrap().blob_ref(),
        Some(&alone)
    );
    db.close().unwrap();

    // Read back after a reopen, and by a read-only handle.
    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    let mut back = Vec::new();
    reader
        .get_blob(&attached)
        .unwrap()
        .read_to_end(&mut back)
        .unwrap();
    assert_eq!(back, bytes);
    assert_eq!(reader.get_blob_range(&alone, 0..5).unwrap(), b"alone");
}

#[test]
fn a_reference_the_store_lacks_is_not_found_and_logs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("a.persia")).unwrap();
    let other = Db::open(dir.path().join("b.persia")).unwrap();
    let foreign: BlobRef = other
        .put_blob(&b"elsewhere"[..], &PutBlobOptions::default())
        .unwrap();
    let files = db
        .create_collection_json(r#"{"name": "files", "fields": {}}"#)
        .unwrap();

    let err = files
        .put_with_blob(&Document::new("x"), Blob::Stored(foreign.clone()))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound, "{err}");
    let mut doc = Document::new("y");
    doc.set_blob_ref(Some(foreign.clone()));
    assert_eq!(files.put(&doc).unwrap_err().code(), ErrorCode::NotFound);
    let err = files.put_batch(&[Document::new("first"), doc]).unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound);
    for id in ["x", "y", "first"] {
        assert!(files.get(id).unwrap().is_none(), "{id} was logged");
    }
    assert_eq!(
        db.get_blob(&foreign).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        db.get_blob_range(&foreign, 0..1).unwrap_err().code(),
        ErrorCode::NotFound
    );
}

/// ROADMAP 10.1.33, SPEC §9.6: a reference given to a put that names a stored blob with another size or chunk size
/// is the caller's error (`InvalidArgument`), not damage, and logs nothing, on every put path. A read given the
/// same hand-built reference is refused the same way: the reference is the caller's input (SPEC §9.6).
#[test]
fn a_reference_of_another_size_or_chunk_size_is_an_invalid_argument_and_logs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("a.persia")).unwrap();
    let files = db
        .create_collection_json(r#"{"name": "files", "fields": {}}"#)
        .unwrap();
    let ours = db
        .put_blob(&b"0123456789"[..], &PutBlobOptions::default())
        .unwrap();
    for (size, chunk) in [
        (ours.size() + 1, ours.chunk_size()),
        (ours.size(), ours.chunk_size() + 1),
    ] {
        let wrong = persia::blob_ref(
            ours.blob_id(),
            size,
            ours.mime(),
            chunk,
            ours.user_meta().clone(),
        )
        .unwrap();
        let err = files
            .put_with_blob(&Document::new("x"), Blob::Stored(wrong.clone()))
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
        let mut doc = Document::new("y");
        doc.set_blob_ref(Some(wrong.clone()));
        assert_eq!(
            files.put(&doc).unwrap_err().code(),
            ErrorCode::InvalidArgument
        );
        let err = files.put_batch(&[Document::new("first"), doc]).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
        for id in ["x", "y", "first"] {
            assert!(files.get(id).unwrap().is_none(), "{id} was logged");
        }
        let err = db.get_blob(&wrong).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
        let err = db.get_blob_range(&wrong, 0..1).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
    }
    // The reference the store returned is taken.
    files
        .put_with_blob(&Document::new("ok"), Blob::Stored(ours))
        .unwrap();
    assert!(files.get("ok").unwrap().is_some());
}

#[test]
fn blob_options_are_checked() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let bad_mime = PutBlobOptions::new().mime("");
    let err = db.put_blob(&b"x"[..], &bad_mime).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
    let wrong_size = PutBlobOptions::new().expected_size(2);
    let err = db.put_blob(&b"xyz"[..], &wrong_size).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
    let blob = db
        .put_blob(&b"xyz"[..], &PutBlobOptions::default())
        .unwrap();
    assert_eq!(
        db.get_blob_range(&blob, 2..4).unwrap_err().code(),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn a_handle_writes_at_the_database_durability_unless_it_chose_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let db = OpenOptions::new()
        .durability(Durability::Async)
        .open(dir.path().join("app.persia"))
        .unwrap();
    let c = notes(&db);
    assert_eq!(c.durability(), Durability::Async);
    assert_eq!(
        db.collection("notes").unwrap().durability(),
        Durability::Async
    );
    let own = c.clone().with_durability(Durability::Buffered);
    assert_eq!(own.durability(), Durability::Buffered);
    assert_eq!(
        c.durability(),
        Durability::Async,
        "a clone chose, not the handle"
    );
}

#[test]
fn a_read_only_database_reads_no_blob_bytes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Counting(Arc<AtomicUsize>);
    impl std::io::Read for Counting {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    notes(&db);
    db.close().unwrap();
    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    let c = reader.collection("notes").unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let err = c
        .put_with_blob(
            &Document::new("a"),
            Blob::from_reader(Counting(Arc::clone(&reads))),
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::ReadOnly, "{err}");
    let err = reader
        .put_blob(Counting(Arc::clone(&reads)), &PutBlobOptions::default())
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::ReadOnly, "{err}");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "refused before reading");
}

#[test]
fn a_blob_reader_serves_nothing_once_closed_even_from_its_window() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let blob = db
        .put_blob(&b"0123456789"[..], &PutBlobOptions::default())
        .unwrap();
    let mut reader = db.get_blob(&blob).unwrap();
    let mut first = [0u8; 1];
    reader.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"0", "the window now holds the other nine bytes");
    db.close().unwrap();
    let io = reader.read(&mut [0u8; 4]).unwrap_err();
    let inner = io
        .get_ref()
        .unwrap()
        .downcast_ref::<persia::Error>()
        .unwrap();
    assert_eq!(inner.code(), ErrorCode::Closed);
}

/// ROADMAP 10.1.29, SPEC §9.6: `persia::blob_ref` builds again the reference `put_blob` returned from its fields,
/// which a put then takes as the stored one; one it builds to a blob this database does not hold is refused by a put
/// as any other (`NotFound`) and logs nothing.
#[test]
fn blob_ref_rebuilds_a_stored_reference_that_a_put_takes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("a.persia")).unwrap();
    let files = db
        .create_collection_json(r#"{"name": "files", "fields": {}}"#)
        .unwrap();
    let options = PutBlobOptions::new()
        .mime("text/plain")
        .user_meta("filename", "a.txt");
    let ours = db.put_blob(&b"0123456789"[..], &options).unwrap();
    let rebuilt = persia::blob_ref(
        ours.blob_id(),
        ours.size(),
        ours.mime(),
        ours.chunk_size(),
        ours.user_meta().clone(),
    )
    .unwrap();
    assert_eq!(rebuilt, ours);
    files
        .put_with_blob(&Document::new("ok"), Blob::Stored(rebuilt))
        .unwrap();
    assert_eq!(
        files.get("ok").unwrap().unwrap().blob_ref(),
        Some(&ours),
        "the rebuilt reference is the stored one"
    );
    let missing = persia::blob_ref(
        persia::BlobId::from_bytes([0x42; 32]),
        5,
        "text/plain",
        64 << 10,
        std::collections::BTreeMap::new(),
    )
    .unwrap();
    let err = files
        .put_with_blob(&Document::new("x"), Blob::Stored(missing))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound, "{err}");
    assert!(files.get("x").unwrap().is_none());
}

/// ROADMAP 10.1.29, SPEC §9.1: each value rule `persia::blob_ref` checks is `InvalidArgument` one past its bound, with
/// the format layer's error as the source, and holds at the bound.
#[test]
#[allow(clippy::too_many_lines)] // one table of cases, each rule one past its bound and at it
fn blob_ref_checks_each_value_rule_at_its_bound() {
    use std::collections::BTreeMap;

    let id = persia::BlobId::from_bytes([7; 32]);
    let s = |n: usize| "k".repeat(n);
    let meta = |k: String, v: String| BTreeMap::from([(k, v)]);
    let entries = |n: usize| -> BTreeMap<String, String> {
        (0..n).map(|i| (format!("k{i}"), String::new())).collect()
    };
    let none = BTreeMap::new;
    let max_chunk = BlobRef::MAX_CHUNK_SIZE;
    // (what, size, mime, chunk size, user_meta) one past a bound.
    let refused = [
        ("chunk size 0", 1, s(1), 0, none()),
        (
            "chunk size above the maximum",
            1,
            s(1),
            max_chunk + 1,
            none(),
        ),
        (
            "more than u32::MAX chunks",
            u64::from(u32::MAX) + 1,
            s(1),
            1,
            none(),
        ),
        ("an empty mime", 1, String::new(), 1, none()),
        (
            "a mime too long",
            1,
            s(BlobRef::MAX_MIME_LEN + 1),
            1,
            none(),
        ),
        ("a mime byte not printable", 1, "a\nb".to_owned(), 1, none()),
        (
            "too many annotations",
            1,
            s(1),
            1,
            entries(BlobRef::MAX_META_ENTRIES + 1),
        ),
        ("an empty key", 1, s(1), 1, meta(String::new(), s(1))),
        (
            "a key too long",
            1,
            s(1),
            1,
            meta(s(BlobRef::MAX_META_KEY_LEN + 1), s(1)),
        ),
        (
            "a value too long",
            1,
            s(1),
            1,
            meta(s(1), s(BlobRef::MAX_META_VALUE_LEN + 1)),
        ),
    ];
    for (what, size, mime, chunk_size, user_meta) in refused {
        let err = persia::blob_ref(id, size, mime, chunk_size, user_meta).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{what}: {err}");
        assert!(
            std::error::Error::source(&err).is_some(),
            "{what}: the format layer's error is the source"
        );
    }
    // At each bound, the rule holds.
    let held = [
        (
            "chunk size 1, u32::MAX chunks",
            u64::from(u32::MAX),
            s(1),
            1,
            none(),
        ),
        (
            "the largest chunk size and mime",
            0,
            s(BlobRef::MAX_MIME_LEN),
            max_chunk,
            none(),
        ),
        (
            "the most annotations",
            1,
            s(1),
            1,
            entries(BlobRef::MAX_META_ENTRIES),
        ),
        (
            "the longest key and value",
            1,
            s(1),
            1,
            meta(s(BlobRef::MAX_META_KEY_LEN), s(BlobRef::MAX_META_VALUE_LEN)),
        ),
    ];
    for (what, size, mime, chunk_size, user_meta) in held {
        let built = persia::blob_ref(id, size, mime.clone(), chunk_size, user_meta.clone());
        let built = built.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(
            (
                built.size(),
                built.mime(),
                built.chunk_size(),
                built.user_meta()
            ),
            (size, mime.as_str(), chunk_size, &user_meta),
            "{what}"
        );
    }
}

/// The ids the texts of a random batch draw from: few, so that a batch names an id more than once.
const BATCH_IDS: [&str; 4] = ["a", "b", "c", "d"];

/// One text of a random batch for `notes`, and the code `put_batch_json` refuses it with (`None`: a valid document).
type BatchText = (String, Option<ErrorCode>);

/// A valid document of `notes` under one of [`BATCH_IDS`].
fn arb_valid_text() -> impl Strategy<Value = BatchText> {
    (proptest::sample::select(&BATCH_IDS[..]), "[a-z]{0,6}")
        .prop_map(|(id, body)| (format!(r#"{{"id": "{id}", "body": "{body}"}}"#), None))
}

/// A text that is not a valid document of `notes`: not JSON, or a document one of SPEC §6.4.1's rules refuses.
fn arb_invalid_text() -> impl Strategy<Value = BatchText> {
    (proptest::sample::select(&BATCH_IDS[..]), 0..6_u8).prop_map(|(id, kind)| {
        let invalid = |text: String| (text, Some(ErrorCode::InvalidArgument));
        match kind {
            0 => invalid("not json".to_owned()),
            1 => invalid(r#"{"body": "no id"}"#.to_owned()),
            2 => invalid(format!(r#"{{"id": "{id}", "unknown": 1}}"#)),
            3 => invalid(format!(r#"{{"id": "{id}", "body": 7}}"#)),
            4 => invalid(r#"{"id": ""}"#.to_owned()),
            _ => (
                format!(r#"{{"id": "{}"}}"#, "x".repeat(513)),
                Some(ErrorCode::Limit),
            ),
        }
    })
}

/// The texts alone, as `put_batch_json` takes them.
fn texts(batch: &[BatchText]) -> Vec<&str> {
    batch.iter().map(|(text, _)| text.as_str()).collect()
}

proptest::proptest! {
    #![proptest_config(ProptestConfig {
        cases: if cfg!(feature = "slow") { 512 } else { 32 },
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x5045_5253_4941_1305),
        ..ProptestConfig::default()
    })]

    /// `put_batch_json` against `put_batch` on a twin database (ROADMAP 13.0.5; ADR-0063, amended), over texts drawn
    /// from valid and invalid documents with ids that repeat. Every text valid: the call succeeds and each id reads
    /// back as on the twin, where `put_batch` put the documents the texts parse to (a repeated id keeps its last
    /// value, so the order is the texts'). Any text invalid: the call fails with the code of a text it names by its
    /// position, counted from zero, and nothing changed: each id reads back as before the call, and no commit ran.
    /// No text is the first case: the call succeeds, as `put_batch` of no document.
    #[test]
    fn put_batch_json_equals_put_batch_of_the_parsed_documents(
        before in proptest::collection::vec(arb_valid_text(), 0..4),
        batch in proptest::collection::vec(
            prop_oneof![6 => arb_valid_text(), 1 => arb_invalid_text()],
            0..9,
        ),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("app.persia")).unwrap();
        let twin_db = Db::open(dir.path().join("twin.persia")).unwrap();
        let (c, twin) = (notes(&db), notes(&twin_db));
        let schema = twin.schema().unwrap();
        let parsed = |batch: &[BatchText]| -> Vec<Document> {
            batch
                .iter()
                .map(|(text, _)| Document::from_json(text, &schema).unwrap())
                .collect()
        };
        // What both hold before the batch, so that "nothing changed" has something to change.
        c.put_batch_json(&texts(&before)).unwrap();
        twin.put_batch(&parsed(&before)).unwrap();
        let seq = db.committed_seq().unwrap();

        let result = c.put_batch_json(&texts(&batch));
        if batch.iter().all(|(_, refused)| refused.is_none()) {
            prop_assert!(result.is_ok(), "every text is valid: {:?}", result);
            twin.put_batch(&parsed(&batch)).unwrap();
        } else {
            let Err(err) = result else {
                return Err(TestCaseError::fail("a batch with an invalid text was put"));
            };
            let position = err
                .message()
                .strip_prefix("document ")
                .and_then(|rest| rest.split_once(" of the batch: "))
                .and_then(|(position, _)| position.parse::<usize>().ok());
            let named = position.and_then(|position| batch.get(position));
            prop_assert_eq!(
                named.and_then(|(_, refused)| *refused),
                Some(err.code()),
                "the error names an invalid text by its position, with that text's code: {}",
                err
            );
            prop_assert_eq!(db.committed_seq().unwrap(), seq);
        }
        for id in BATCH_IDS {
            prop_assert_eq!(c.get(id).unwrap(), twin.get(id).unwrap(), "{}", id);
        }
        prop_assert!(c.get(&"x".repeat(513)).unwrap().is_none());
    }
}
