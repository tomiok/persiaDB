//! The rest of the embedded API as async (ROADMAP 10.1.26; ADR-0064, amended 2026-11-27): collection management,
//! blobs, `refresh`, `backup` and the JSON and typed calls on the database's own pool, each driven by the `block_on`
//! of the tests' support (no runtime is a dev-dependency, ROADMAP 0.6.11), and what dropping each one's future does:
//! a queued job is skipped and leaves nothing, a started change runs to its end with its result discarded, a started
//! read has its token set.
//!
//! The pool has one thread, held where a job starts by the pool's test hook, so which job is queued and which runs is
//! decided by the test, not by timing. Each test ends by closing the database, which joins the pool, and opening the
//! file read-write again (the close released it); an owned blob reader holds a share of a counter, so a test sees that
//! no job kept one. No test sleeps.
#![cfg(all(feature = "async", feature = "test-hooks"))]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines // each test is one scenario over every call
)] // Tests: inputs are fixed.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use persia::{
    AsyncDb, BlobRef, Db, Document, ErrorCode, FieldKind, JobEvent, JobKind, OpenOptions,
    PutBlobOptions, SchemaBuilder, TextOptions,
};
use serde::{Deserialize, Serialize};

#[path = "support/asyncs.rs"]
mod asyncs;

use asyncs::{Probe, block_on, open, seeded};

/// The bytes the blob calls store.
const BYTES: &[u8] = b"the bytes of an async blob";

/// The reference [`BYTES`] gets with the default options. Blobs are content-addressed, so a scratch database gives it
/// without storing anything in the database under test.
fn reference_of_bytes(dir: &Path) -> BlobRef {
    let scratch = Db::open(dir.join("scratch.persia")).unwrap();
    let blob = scratch.put_blob(BYTES, &PutBlobOptions::new()).unwrap();
    scratch.close().unwrap();
    blob
}

/// An owned reader of [`BYTES`] that holds a share of a counter while it lives.
struct Tracked {
    bytes: &'static [u8],
    _alive: Arc<()>,
}

impl Tracked {
    fn new(alive: &Arc<()>) -> Self {
        Self {
            bytes: BYTES,
            _alive: Arc::clone(alive),
        }
    }
}

impl Read for Tracked {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.bytes.read(out)
    }
}

/// A typed document of the seeded `notes` collection.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Note {
    id: String,
    body: String,
}

fn note(id: &str, body: &str) -> Note {
    Note {
        id: id.to_owned(),
        body: body.to_owned(),
    }
}

/// The kind of the next job that ran to its end, and its error's code.
fn ran(probe: &Probe) -> (JobKind, Option<ErrorCode>) {
    let JobEvent::Started { kind, .. } = probe.next() else {
        panic!("a job starts");
    };
    let JobEvent::Finished {
        kind: finished,
        error,
        delivered: true,
    } = probe.next()
    else {
        panic!("the job {kind:?} finishes and its future takes the result");
    };
    assert_eq!(kind, finished);
    (kind, error)
}

/// A future of any output: what the loops hold and drop.
type AnyFuture = Box<dyn std::any::Any>;

/// What queues one job.
type Submit<'a> = Box<dyn Fn() -> AnyFuture + 'a>;

/// The read-write open of `path` that a close must allow: the pool joined, the file released.
fn released(path: &Path) {
    Db::open(path).unwrap().close().unwrap();
}

#[test]
fn every_new_call_runs_on_the_pool_as_its_sync_form_does() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (probe, options) = Probe::new();
    let db = block_on(AsyncDb::open_with(options, &path)).unwrap();

    let schema = SchemaBuilder::new("notes")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let notes = block_on(db.create_collection(schema)).unwrap();
    assert_eq!(ran(&probe), (JobKind::CreateCollection, None));
    let files = block_on(db.create_collection_json(r#"{"name": "files", "fields": {}}"#)).unwrap();
    assert_eq!(ran(&probe), (JobKind::CreateCollection, None));
    let err =
        block_on(db.create_collection_json(r#"{"name": "files", "fields": {}}"#)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);
    assert_eq!(
        ran(&probe),
        (JobKind::CreateCollection, Some(ErrorCode::AlreadyExists))
    );
    // The create that also resolves to its stored schema's text (ROADMAP 13.0.23) is a create job like the others.
    let stored_json = r#"{"name": "stored", "fields": {"body": {"type": "text"}}}"#;
    let (stored, text) = block_on(db.create_collection_json_stored(stored_json)).unwrap();
    assert_eq!(ran(&probe), (JobKind::CreateCollection, None));
    assert_eq!(text, stored.schema_json().unwrap());
    assert_ne!(text, stored_json);
    let err = block_on(db.create_collection_json_stored(stored_json)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);
    assert_eq!(
        ran(&probe),
        (JobKind::CreateCollection, Some(ErrorCode::AlreadyExists))
    );
    // A lookup of the published state, on the caller's thread: no job.
    assert_eq!(db.collection_names().unwrap(), ["files", "notes", "stored"]);
    assert!(probe.quiet(), "collection_names queued no job");
    // The committed seq is read from the published state too (ROADMAP 13.0.4): no job, and each commit raised it.
    let seq = db.committed_seq().unwrap();
    assert!(seq >= 3, "the create's commit and two collections: {seq}");
    assert!(probe.quiet(), "committed_seq queued no job");

    block_on(notes.put_json(r#"{"id": "n1", "body": "hello async json"}"#)).unwrap();
    assert_eq!(ran(&probe), (JobKind::PutJson, None));
    assert_eq!(
        block_on(notes.get_json("n1")).unwrap().as_deref(),
        Some(r#"{"id":"n1","body":"hello async json"}"#)
    );
    assert_eq!(ran(&probe), (JobKind::GetJson, None));
    block_on(notes.put_struct(&note("n2", "typed words"))).unwrap();
    assert_eq!(ran(&probe), (JobKind::PutJson, None));
    assert_eq!(
        block_on(notes.get_struct::<Note>("n2")).unwrap(),
        Some(note("n2", "typed words"))
    );
    assert_eq!(ran(&probe), (JobKind::GetJson, None));
    assert_eq!(block_on(notes.get_struct::<Note>("missing")).unwrap(), None);
    assert_eq!(ran(&probe), (JobKind::GetJson, None));
    // A batch of JSON texts (ROADMAP 13.0.5) is one job, a write: its texts are read on the pool, all of them before
    // any document is put, so a text that does not read fails the job and puts nothing.
    let batch = vec![
        r#"{"id": "b1", "body": "first of a batch"}"#.to_owned(),
        r#"{"id": "b2", "body": "second of a batch"}"#.to_owned(),
    ];
    block_on(notes.put_batch_json(batch)).unwrap();
    assert_eq!(ran(&probe), (JobKind::PutBatchJson, None));
    assert!(probe.quiet(), "one job for the whole batch");
    for (id, body) in [("b1", "first of a batch"), ("b2", "second of a batch")] {
        assert_eq!(
            block_on(notes.get_struct::<Note>(id)).unwrap(),
            Some(note(id, body))
        );
        assert_eq!(ran(&probe), (JobKind::GetJson, None));
    }
    let refused = vec![r#"{"id": "b3"}"#.to_owned(), "not json".to_owned()];
    let err = block_on(notes.put_batch_json(refused)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert!(
        err.message().starts_with("document 1 of the batch: "),
        "{err}"
    );
    assert_eq!(
        ran(&probe),
        (JobKind::PutBatchJson, Some(ErrorCode::InvalidArgument))
    );
    assert!(block_on(notes.get("b3")).unwrap().is_none());
    assert_eq!(ran(&probe), (JobKind::Get, None));
    let response = block_on(notes.search_json(r#"{"q": "typed", "relax": false}"#)).unwrap();
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].document.id(), "n2");
    assert_eq!(ran(&probe), (JobKind::SearchJson, None));
    let err = block_on(notes.search_json(r#"{"query": "typed"}"#)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(
        ran(&probe),
        (JobKind::SearchJson, Some(ErrorCode::InvalidArgument))
    );
    // The search that resolves to its response's text (ROADMAP 13.0.6) is one search job, the text written inside
    // it: the text `to_json` writes for the response the same request just resolved to (no write in between, so the
    // hits' cursors are the same), and for a request that is not one, `search_json`'s error.
    let text = block_on(notes.search_json_text(r#"{"q": "typed", "relax": false}"#)).unwrap();
    assert_eq!(ran(&probe), (JobKind::SearchJson, None));
    assert!(probe.quiet(), "one job for the search and its text");
    assert_eq!(text, response.to_json().unwrap());
    let same = block_on(notes.search_json_text(r#"{"query": "typed"}"#)).unwrap_err();
    assert_eq!(
        (same.code(), same.message()),
        (ErrorCode::InvalidArgument, err.message())
    );
    assert_eq!(
        ran(&probe),
        (JobKind::SearchJson, Some(ErrorCode::InvalidArgument))
    );
    // A value that cannot be written as JSON (a key that is not a string) is refused on the caller's thread.
    let unwritable = BTreeMap::from([((1, 2), 3)]);
    let err = block_on(notes.put_struct(&unwritable)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert!(
        probe.quiet(),
        "a value that cannot be written queued no job"
    );

    let blob = block_on(db.put_blob(BYTES, PutBlobOptions::new().mime("text/plain"))).unwrap();
    assert_eq!((blob.size(), blob.mime()), (26, "text/plain"));
    assert_eq!(ran(&probe), (JobKind::PutBlob, None));
    assert_eq!(
        block_on(db.get_blob_range(blob.clone(), 4..9)).unwrap(),
        b"bytes"
    );
    assert_eq!(ran(&probe), (JobKind::GetBlobRange, None));
    let err = block_on(db.get_blob_range(blob.clone(), 0..1_000)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(
        ran(&probe),
        (JobKind::GetBlobRange, Some(ErrorCode::InvalidArgument))
    );
    let attached =
        block_on(files.put_with_blob(Document::new("f1"), BYTES, PutBlobOptions::new())).unwrap();
    assert_eq!(ran(&probe), (JobKind::PutWithBlob, None));
    let f1 = block_on(files.get("f1")).unwrap().unwrap();
    assert_eq!(f1.blob_ref(), Some(&attached));
    assert_eq!(ran(&probe), (JobKind::Get, None));
    // A blob already stored goes with a document through `put`, as its reference.
    let mut f2 = Document::new("f2");
    f2.set_blob_ref(Some(blob.clone()));
    block_on(files.put(f2)).unwrap();
    assert_eq!(ran(&probe), (JobKind::Put, None));
    let f2 = block_on(files.get("f2")).unwrap().unwrap();
    assert_eq!(f2.blob_ref(), Some(&blob));
    assert_eq!(ran(&probe), (JobKind::Get, None));

    let dest = dir.path().join("backup.persia");
    block_on(db.backup(&dest)).unwrap();
    assert_eq!(ran(&probe), (JobKind::Backup, None));
    let err = block_on(db.backup(&dest)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);
    assert_eq!(
        ran(&probe),
        (JobKind::Backup, Some(ErrorCode::AlreadyExists))
    );
    // A read-write database has nothing to refresh.
    block_on(db.refresh()).unwrap();
    assert_eq!(ran(&probe), (JobKind::Refresh, None));

    block_on(db.drop_collection("files")).unwrap();
    assert_eq!(ran(&probe), (JobKind::DropCollection, None));
    assert_eq!(db.collection_names().unwrap(), ["notes", "stored"]);
    assert_eq!(
        block_on(files.get("f1")).unwrap_err().code(),
        ErrorCode::NotFound
    );
    let err = block_on(db.drop_collection("files")).unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound);

    block_on(db.close()).unwrap();
    released(&path);
    // The backup holds what was there when it ran, the dropped collection and its blob included.
    let copy = OpenOptions::new().read_only(true).open(&dest).unwrap();
    let notes = copy.collection("notes").unwrap();
    assert!(notes.get("n1").unwrap().is_some() && notes.get("n2").unwrap().is_some());
    let f1 = copy
        .collection("files")
        .unwrap()
        .get("f1")
        .unwrap()
        .unwrap();
    assert_eq!(
        copy.get_blob_range(f1.blob_ref().unwrap(), 0..26).unwrap(),
        BYTES
    );
}

#[test]
fn jobs_dropped_before_they_start_are_skipped_and_leave_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let expected = reference_of_bytes(dir.path());
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    let alive = Arc::new(());
    let dest = dir.path().join("backup.persia");

    probe.hold_next();
    let holder = notes.get("seed");
    assert!(matches!(
        probe.next(),
        JobEvent::Started {
            kind: JobKind::Get,
            ..
        }
    ));
    // The pool's one thread is held in `holder`: every job below is queued behind it, then its future dropped.
    let typed = SchemaBuilder::new("typed").build().unwrap();
    let queued: Vec<(JobKind, AnyFuture)> = vec![
        (
            JobKind::CreateCollection,
            Box::new(db.create_collection_json(r#"{"name": "made", "fields": {}}"#)),
        ),
        (
            JobKind::CreateCollection,
            Box::new(db.create_collection(typed)),
        ),
        (
            JobKind::CreateCollection,
            Box::new(db.create_collection_json_stored(r#"{"name": "stored", "fields": {}}"#)),
        ),
        (
            JobKind::DropCollection,
            Box::new(db.drop_collection("notes")),
        ),
        (JobKind::PutJson, Box::new(notes.put_json(r#"{"id": "j"}"#))),
        (
            JobKind::PutJson,
            Box::new(notes.put_struct(&note("s", "typed"))),
        ),
        (
            JobKind::PutBatchJson,
            Box::new(notes.put_batch_json(vec![
                r#"{"id": "b1"}"#.to_owned(),
                r#"{"id": "b2"}"#.to_owned(),
            ])),
        ),
        (
            JobKind::PutBlob,
            Box::new(db.put_blob(Tracked::new(&alive), PutBlobOptions::new())),
        ),
        (
            JobKind::PutWithBlob,
            Box::new(notes.put_with_blob(
                Document::new("w"),
                Tracked::new(&alive),
                PutBlobOptions::new(),
            )),
        ),
        (JobKind::Backup, Box::new(db.backup(&dest))),
        (JobKind::Refresh, Box::new(db.refresh())),
        (JobKind::GetJson, Box::new(notes.get_json("seed"))),
        (JobKind::GetJson, Box::new(notes.get_struct::<Note>("seed"))),
        (
            JobKind::SearchJson,
            Box::new(notes.search_json(r#"{"q": "fox"}"#)),
        ),
        (
            JobKind::SearchJson,
            Box::new(notes.search_json_text(r#"{"q": "fox"}"#)),
        ),
        (
            JobKind::GetBlobRange,
            Box::new(db.get_blob_range(expected.clone(), 0..1)),
        ),
    ];
    let kinds: Vec<JobKind> = queued.iter().map(|(kind, _)| *kind).collect();
    drop(queued);
    probe.release();
    assert!(matches!(
        probe.next(),
        JobEvent::Finished {
            kind: JobKind::Get,
            error: None,
            delivered: true
        }
    ));
    for kind in kinds {
        let skipped = probe.next();
        assert!(
            matches!(&skipped, JobEvent::Skipped { kind: k } if *k == kind),
            "{kind:?}: {skipped:?}"
        );
    }
    assert!(block_on(holder).unwrap().is_some());

    // None of them left anything.
    assert_eq!(db.collection_names().unwrap(), ["notes"]);
    for id in ["j", "s", "w", "b1", "b2"] {
        assert!(block_on(notes.get(id)).unwrap().is_none(), "{id}");
    }
    assert_eq!(
        block_on(db.get_blob_range(expected, 0..1))
            .unwrap_err()
            .code(),
        ErrorCode::NotFound,
        "no blob was stored"
    );
    assert!(!dest.exists() && !persia_blob::pack_path(&dest).exists());
    // The database still works, and closes cleanly.
    block_on(notes.put_json(r#"{"id": "after"}"#)).unwrap();
    block_on(db.close()).unwrap();
    assert_eq!(
        Arc::strong_count(&alive),
        1,
        "the skipped jobs dropped their readers"
    );
    released(&path);
    assert!(asyncs::has(&path, "after"));
}

#[test]
fn a_started_change_runs_to_its_end_and_its_result_is_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let expected = reference_of_bytes(dir.path());
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    block_on(db.create_collection_json(r#"{"name": "gone", "fields": {}}"#)).unwrap();
    assert_eq!(ran(&probe), (JobKind::CreateCollection, None));
    let alive = Arc::new(());
    let dest = dir.path().join("backup.persia");

    let changes: Vec<(JobKind, Submit<'_>)> = vec![
        (
            JobKind::CreateCollection,
            Box::new(|| Box::new(db.create_collection_json(r#"{"name": "made", "fields": {}}"#))),
        ),
        (
            JobKind::CreateCollection,
            Box::new(|| {
                Box::new(db.create_collection(SchemaBuilder::new("typed").build().unwrap()))
            }),
        ),
        (
            JobKind::CreateCollection,
            Box::new(|| {
                Box::new(db.create_collection_json_stored(r#"{"name": "stored", "fields": {}}"#))
            }),
        ),
        (
            JobKind::DropCollection,
            Box::new(|| Box::new(db.drop_collection("gone"))),
        ),
        (
            JobKind::PutJson,
            Box::new(|| Box::new(notes.put_json(r#"{"id": "j"}"#))),
        ),
        (
            JobKind::PutJson,
            Box::new(|| Box::new(notes.put_struct(&note("s", "typed")))),
        ),
        (
            JobKind::PutBatchJson,
            Box::new(|| {
                Box::new(notes.put_batch_json(vec![
                    r#"{"id": "b1"}"#.to_owned(),
                    r#"{"id": "b2"}"#.to_owned(),
                ]))
            }),
        ),
        (
            JobKind::PutBlob,
            Box::new(|| Box::new(db.put_blob(Tracked::new(&alive), PutBlobOptions::new()))),
        ),
        (
            JobKind::PutWithBlob,
            Box::new(|| {
                Box::new(notes.put_with_blob(
                    Document::new("w"),
                    Tracked::new(&alive),
                    PutBlobOptions::new(),
                ))
            }),
        ),
        (JobKind::Backup, Box::new(|| Box::new(db.backup(&dest)))),
        (JobKind::Refresh, Box::new(|| Box::new(db.refresh()))),
    ];
    for (kind, submit) in changes {
        probe.hold_next();
        let future = submit();
        let started = probe.next();
        assert!(
            matches!(&started, JobEvent::Started { kind: k, token: None } if *k == kind),
            "{started:?}"
        );
        drop(future);
        probe.release();
        let finished = probe.next();
        assert!(
            matches!(&finished, JobEvent::Finished { kind: k, error: None, delivered: false } if *k == kind),
            "{finished:?}"
        );
    }

    // Each change happened whole.
    assert_eq!(
        db.collection_names().unwrap(),
        ["made", "notes", "stored", "typed"]
    );
    for id in ["j", "s", "b1", "b2"] {
        assert!(block_on(notes.get(id)).unwrap().is_some(), "{id}");
    }
    let w = block_on(notes.get("w")).unwrap().unwrap();
    assert_eq!(w.blob_ref(), Some(&expected));
    assert_eq!(block_on(db.get_blob_range(expected, 0..26)).unwrap(), BYTES);
    block_on(db.close()).unwrap();
    assert_eq!(
        Arc::strong_count(&alive),
        1,
        "the uploads dropped their readers"
    );
    released(&path);
    let copy = OpenOptions::new().read_only(true).open(&dest).unwrap();
    let w = copy.collection("notes").unwrap().get("w").unwrap().unwrap();
    assert_eq!(
        copy.get_blob_range(w.blob_ref().unwrap(), 0..26).unwrap(),
        BYTES,
        "the backup is whole"
    );
}

#[test]
fn a_started_read_has_its_token_set_when_its_future_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    let blob = block_on(db.put_blob(BYTES, PutBlobOptions::new())).unwrap();
    assert_eq!(ran(&probe), (JobKind::PutBlob, None));

    let reads: Vec<(JobKind, Submit<'_>)> = vec![
        (
            JobKind::GetJson,
            Box::new(|| Box::new(notes.get_json("seed"))),
        ),
        (
            JobKind::GetJson,
            Box::new(|| Box::new(notes.get_struct::<Note>("seed"))),
        ),
        (
            JobKind::SearchJson,
            Box::new(|| Box::new(notes.search_json(r#"{"q": "fox"}"#))),
        ),
        (
            JobKind::SearchJson,
            Box::new(|| Box::new(notes.search_json_text(r#"{"q": "fox"}"#))),
        ),
        (
            JobKind::GetBlobRange,
            Box::new(|| Box::new(db.get_blob_range(blob.clone(), 0..1))),
        ),
    ];
    for (kind, submit) in reads {
        probe.hold_next();
        let future = submit();
        let JobEvent::Started {
            kind: started,
            token: Some(token),
        } = probe.next()
        else {
            panic!("a read starts with a token");
        };
        assert_eq!(started, kind);
        assert!(!token.is_cancelled());
        drop(future);
        assert!(token.is_cancelled(), "dropping the future set the token");
        probe.release();
        let finished = probe.next();
        assert!(
            matches!(
                &finished,
                JobEvent::Finished { kind: k, error: Some(ErrorCode::Cancelled), delivered: false } if *k == kind
            ),
            "the read saw the token: {finished:?}"
        );
    }
    // The database still works.
    assert!(block_on(notes.get_json("seed")).unwrap().is_some());
    block_on(db.close()).unwrap();
    released(&path);
}

#[test]
fn jobs_still_queued_at_close_complete_with_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    let alive = Arc::new(());
    let dest = dir.path().join("backup.persia");

    probe.hold_next();
    let running = notes.put_json(r#"{"id": "running"}"#);
    assert!(matches!(probe.next(), JobEvent::Started { .. }));
    let backup = db.backup(&dest);
    let upload = db.put_blob(Tracked::new(&alive), PutBlobOptions::new());
    let created = db.create_collection_json(r#"{"name": "made", "fields": {}}"#);
    let stored = db.create_collection_json_stored(r#"{"name": "stored", "fields": {}}"#);
    let batch = notes.put_batch_json(vec![r#"{"id": "queued"}"#.to_owned()]);
    let search = notes.search_json(r#"{"q": "fox"}"#);
    let search_text = notes.search_json_text(r#"{"q": "fox"}"#);
    let closing = db.close();
    // Completed by the close itself, while the running job is still held.
    assert_eq!(block_on(backup).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(upload).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(created).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(stored).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(batch).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(search).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(block_on(search_text).unwrap_err().code(), ErrorCode::Closed);
    // A call after the close is refused at once, and drops what it was given.
    let late = notes.put_with_blob(
        Document::new("late"),
        Tracked::new(&alive),
        PutBlobOptions::new(),
    );
    assert_eq!(block_on(late).unwrap_err().code(), ErrorCode::Closed);
    // A batch of JSON texts too, whatever its texts hold: the close is checked before a text is read.
    let late = notes.put_batch_json(vec!["not json".to_owned()]);
    assert_eq!(block_on(late).unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(
        block_on(notes.get_struct::<Note>("seed"))
            .unwrap_err()
            .code(),
        ErrorCode::Closed
    );
    probe.release();
    block_on(closing).unwrap();
    block_on(running).unwrap();
    assert_eq!(Arc::strong_count(&alive), 1);
    assert!(!dest.exists());
    let reopened = Db::open(&path).unwrap();
    assert_eq!(reopened.collection_names().unwrap(), ["notes"]);
    let reopened_notes = reopened.collection("notes").unwrap();
    assert!(reopened_notes.get("running").unwrap().is_some());
    assert!(
        reopened_notes.get("queued").unwrap().is_none(),
        "the batch still queued at the close put nothing"
    );
    reopened.close().unwrap();
}

/// `refresh` on a read-only database: a queued one dropped is skipped (the reader keeps its state), a started one
/// dropped runs to its end (the reader shows the new state), and one awaited shows what the writer made durable.
#[test]
fn a_read_only_database_refreshes_on_the_pool() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let writer = Db::open(&path).unwrap();
    let (probe, options) = Probe::new();
    let (reader, notes) = open(&path, options.read_only(true));

    writer
        .create_collection_json(r#"{"name": "first", "fields": {}}"#)
        .unwrap();
    probe.hold_next();
    let holder = notes.get("seed");
    assert!(matches!(probe.next(), JobEvent::Started { .. }));
    drop(reader.refresh());
    probe.release();
    assert!(matches!(probe.next(), JobEvent::Finished { .. }));
    assert!(matches!(
        probe.next(),
        JobEvent::Skipped {
            kind: JobKind::Refresh
        }
    ));
    assert!(block_on(holder).unwrap().is_some());
    assert_eq!(
        reader.collection("first").unwrap_err().code(),
        ErrorCode::NotFound
    );

    probe.hold_next();
    let refresh = reader.refresh();
    assert!(matches!(
        probe.next(),
        JobEvent::Started {
            kind: JobKind::Refresh,
            token: None
        }
    ));
    drop(refresh);
    probe.release();
    assert!(matches!(
        probe.next(),
        JobEvent::Finished {
            kind: JobKind::Refresh,
            error: None,
            delivered: false
        }
    ));
    assert!(
        reader.collection("first").is_ok(),
        "the dropped refresh ran"
    );

    writer
        .create_collection_json(r#"{"name": "second", "fields": {}}"#)
        .unwrap();
    block_on(reader.refresh()).unwrap();
    assert_eq!(
        reader.collection_names().unwrap(),
        ["first", "notes", "second"]
    );
    block_on(reader.close()).unwrap();
    writer.close().unwrap();
    released(&path);
}

/// An owned reader of [`BYTES`] that then fails, holding a share of a counter while it lives.
struct Failing {
    bytes: &'static [u8],
    _alive: Arc<()>,
}

impl Read for Failing {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.bytes.is_empty() {
            return Err(io::Error::other("the reader broke"));
        }
        self.bytes.read(out)
    }
}

#[test]
fn an_upload_whose_reader_fails_is_io_and_stores_no_blob() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let expected = reference_of_bytes(dir.path());
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    let alive = Arc::new(());
    let failing = || Failing {
        bytes: BYTES,
        _alive: Arc::clone(&alive),
    };

    let err = block_on(db.put_blob(failing(), PutBlobOptions::new())).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Io, "{err}");
    assert_eq!(ran(&probe), (JobKind::PutBlob, Some(ErrorCode::Io)));
    let err = block_on(notes.put_with_blob(Document::new("w"), failing(), PutBlobOptions::new()))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Io, "{err}");
    assert_eq!(ran(&probe), (JobKind::PutWithBlob, Some(ErrorCode::Io)));

    // Neither the blob nor the document is there.
    assert_eq!(
        block_on(db.get_blob_range(expected, 0..1))
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
    assert!(block_on(notes.get("w")).unwrap().is_none());
    block_on(db.close()).unwrap();
    assert_eq!(
        Arc::strong_count(&alive),
        1,
        "the failed uploads dropped their readers"
    );
    released(&path);
}

#[test]
fn a_read_only_database_refuses_every_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let alive = Arc::new(());
    let (db, notes) = open(&path, OpenOptions::new().read_only(true));
    assert!(db.is_read_only());
    let refused: Vec<(&str, AnyFuture)> = vec![
        (
            "create_collection",
            Box::new(db.create_collection(SchemaBuilder::new("made").build().unwrap())),
        ),
        (
            "create_collection_json",
            Box::new(db.create_collection_json(r#"{"name": "made", "fields": {}}"#)),
        ),
        (
            "create_collection_json_stored",
            Box::new(db.create_collection_json_stored(r#"{"name": "made", "fields": {}}"#)),
        ),
        ("drop_collection", Box::new(db.drop_collection("notes"))),
        (
            "put_blob",
            Box::new(db.put_blob(Tracked::new(&alive), PutBlobOptions::new())),
        ),
        (
            "put_with_blob",
            Box::new(notes.put_with_blob(
                Document::new("w"),
                Tracked::new(&alive),
                PutBlobOptions::new(),
            )),
        ),
        ("put_json", Box::new(notes.put_json(r#"{"id": "j"}"#))),
        // Whatever its texts hold: whether the database can be written is checked before a text is read.
        (
            "put_batch_json",
            Box::new(notes.put_batch_json(vec!["not json".to_owned()])),
        ),
        (
            "put_struct",
            Box::new(notes.put_struct(&note("s", "typed"))),
        ),
    ];
    for (call, future) in refused {
        let code = code_of(future);
        assert_eq!(code, ErrorCode::ReadOnly, "{call}");
    }
    // What does not write still works: a read, a refresh, a backup of the state it shows.
    assert!(block_on(notes.get_json("seed")).unwrap().is_some());
    block_on(db.refresh()).unwrap();
    let dest = dir.path().join("backup.persia");
    block_on(db.backup(&dest)).unwrap();
    assert_eq!(db.collection_names().unwrap(), ["notes"]);
    block_on(db.close()).unwrap();
    assert_eq!(Arc::strong_count(&alive), 1);
    released(&path);
    assert!(asyncs::has(&dest, "seed"));
}

/// The error code a future of any of the calls above resolves to; it panics if the call succeeded.
fn code_of(future: AnyFuture) -> ErrorCode {
    let future = match future.downcast::<persia::JobFuture<persia::AsyncCollection>>() {
        Ok(f) => return block_on(*f).unwrap_err().code(),
        Err(other) => other,
    };
    let future = match future.downcast::<persia::JobFuture<(persia::AsyncCollection, String)>>() {
        Ok(f) => return block_on(*f).unwrap_err().code(),
        Err(other) => other,
    };
    let future = match future.downcast::<persia::JobFuture<()>>() {
        Ok(f) => return block_on(*f).unwrap_err().code(),
        Err(other) => other,
    };
    let Ok(future) = future.downcast::<persia::JobFuture<BlobRef>>() else {
        panic!("a future of another type");
    };
    block_on(*future).unwrap_err().code()
}

/// The calls that do no I/O answer on the caller's thread (no job), as their synchronous forms do.
#[test]
fn the_calls_that_do_no_io_answer_on_the_callers_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options.block_cache_bytes(1 << 20));
    let seed = block_on(notes.get("seed")).unwrap().unwrap();
    assert_eq!(ran(&probe), (JobKind::Get, None));

    assert_eq!(db.path(), path);
    assert!(!db.is_read_only());
    // The handle reads the database's own cache (ROADMAP 10.2.5): its size, and the reads of its pool's jobs.
    let cache = db.block_cache_stats().unwrap();
    assert_eq!(cache.capacity, 1 << 20);
    assert!(cache.misses > 0, "the get read its segment: {cache:?}");
    assert!(block_on(notes.get("seed")).unwrap().is_some());
    assert_eq!(ran(&probe), (JobKind::Get, None));
    let again = db.block_cache_stats().unwrap();
    assert!(again.hits > cache.hits, "{cache:?} -> {again:?}");
    assert_eq!(notes.name(), "notes");
    assert!(notes.schema().unwrap().field("body").is_some());
    assert_eq!(
        notes.schema_json().unwrap(),
        notes.schema().unwrap().to_json().unwrap()
    );
    assert_eq!(notes.durability(), persia::Durability::Fsync);
    let read: BTreeMap<String, String> = notes.to_struct(&seed).unwrap();
    assert_eq!(read["body"], "quick brown fox");
    let fast = notes.clone().with_durability(persia::Durability::Buffered);
    assert_eq!(fast.durability(), persia::Durability::Buffered);
    assert_eq!(
        notes.durability(),
        persia::Durability::Fsync,
        "the other handle keeps its own"
    );
    // A `backup` whose `dest` cannot be a backup's is refused at the call.
    let empty = block_on(db.backup("")).unwrap_err();
    assert_eq!(empty.code(), ErrorCode::InvalidArgument, "{empty}");
    let remote = block_on(db.backup("s3://bucket/app.persia")).unwrap_err();
    assert_eq!(remote.code(), ErrorCode::Unsupported, "{remote}");
    assert!(probe.quiet(), "none of these queued a job");

    // The handle built by `with_durability` writes on the pool.
    block_on(fast.put(Document::new("fast"))).unwrap();
    assert_eq!(ran(&probe), (JobKind::Put, None));
    block_on(db.close()).unwrap();
    assert_eq!(
        notes.schema().unwrap_err().code(),
        ErrorCode::Closed,
        "a handle outlives its database"
    );
    released(&path);
    assert!(asyncs::has(&path, "fast"));
}

/// The text `Db::create_collection_json` stores for `json`, read through a database of its own with the handle's
/// `schema_json`: what a create of the same text must resolve to, taken without the call under test.
fn stored_text(json: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let scratch = Db::open(dir.path().join("scratch.persia")).unwrap();
    let text = scratch
        .create_collection_json(json)
        .unwrap()
        .schema_json()
        .unwrap();
    scratch.close().unwrap();
    text
}

/// `create_collection_json_stored` resolves to the text of the schema its own job stored (ROADMAP 13.0.23), whatever
/// ran after that job: a drop of the collection, or a drop and a create of another schema under the name. The handle
/// it resolves to is a name, and reads what the name reaches when it is asked.
///
/// The three jobs are queued behind a held one, so they run in that order with nothing in between. That order does
/// not show where the text is built: it would pass with a text built right after the create's write returned
/// (ADR-0063, amended for the leaf, item 6).
#[test]
fn a_create_resolves_to_its_own_schema_whatever_ran_after_it() {
    const FIRST: &str = r#"{"name": "raced", "fields": {"title": {"type": "text"}}}"#;
    const SECOND: &str = r#"{"name": "raced", "fields": {"views": {"type": "i64"}}}"#;
    let (first_text, second_text) = (stored_text(FIRST), stored_text(SECOND));
    assert_ne!(first_text, second_text);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    seeded(&path);
    let (probe, options) = Probe::new();
    let (db, notes) = open(&path, options);
    // Holds the pool's one thread in a `get`, until the returned future is released and awaited.
    let hold = || {
        probe.hold_next();
        let holder = notes.get("seed");
        assert!(matches!(
            probe.next(),
            JobEvent::Started {
                kind: JobKind::Get,
                ..
            }
        ));
        holder
    };
    let let_go = |holder: persia::JobFuture<Option<Document>>| {
        probe.release();
        assert!(block_on(holder).unwrap().is_some());
        assert!(matches!(
            probe.next(),
            JobEvent::Finished {
                kind: JobKind::Get,
                ..
            }
        ));
    };

    // A create, a drop and a create of another schema, queued in that order behind the held job.
    let holder = hold();
    let first = db.create_collection_json_stored(FIRST);
    let dropped = db.drop_collection("raced");
    let second = db.create_collection_json_stored(SECOND);
    let_go(holder);
    for kind in [
        JobKind::CreateCollection,
        JobKind::DropCollection,
        JobKind::CreateCollection,
    ] {
        assert_eq!(ran(&probe), (kind, None));
    }
    // Every job has run by now: the first future is read after the drop and the second create.
    let (first_handle, first) = block_on(first).unwrap();
    block_on(dropped).unwrap();
    let (second_handle, second) = block_on(second).unwrap();
    assert_eq!(first, first_text, "the first create's own text");
    assert_eq!(second, second_text);
    for handle in [&first_handle, &second_handle] {
        assert_eq!(handle.name(), "raced");
        assert_eq!(
            handle.schema_json().unwrap(),
            second_text,
            "a handle is a name: it reads the collection that is there now"
        );
    }

    // With a drop only: the text all the same, and nothing behind the handle.
    block_on(db.drop_collection("raced")).unwrap();
    assert_eq!(ran(&probe), (JobKind::DropCollection, None));
    let holder = hold();
    let only = db.create_collection_json_stored(FIRST);
    let dropped = db.drop_collection("raced");
    let_go(holder);
    assert_eq!(ran(&probe), (JobKind::CreateCollection, None));
    assert_eq!(ran(&probe), (JobKind::DropCollection, None));
    let (handle, only) = block_on(only).unwrap();
    block_on(dropped).unwrap();
    assert_eq!(only, first_text);
    assert_eq!(
        handle.schema_json().unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(db.collection_names().unwrap(), ["notes"]);

    block_on(db.close()).unwrap();
    released(&path);
}

/// ROADMAP 13.0.6 (ADR-0064, amended 2026-12-26): `AsyncCollection::search_json_text` resolves to what
/// `Collection::search_json_text` returns, the same text for the same search and the same error, each from one
/// search job of the pool.
///
/// Both sides are read-only opens of one closed file: they search the same snapshot with an empty memtable, so a
/// hit's cursor, which holds the snapshot's seq and the memtable view's version (SPEC §7.4), is the same text on
/// both. Both read a clock that does not move, so the relaxation budget (§7.6) cuts neither run of a request that
/// relaxes.
#[test]
fn search_json_text_resolves_to_what_its_sync_form_returns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let notes = db
        .create_collection_json(
            r#"{"name": "notes", "fields": {"body": {"type": "text"},
                "kind": {"type": "keyword", "facet": true, "stored": true},
                "rank": {"type": "i64", "stored": true}}}"#,
        )
        .unwrap();
    for i in 0..14 {
        let kind = if i % 3 == 0 { "wild" } else { "tame" };
        notes
            .put_json(&format!(
                r#"{{"id": "n{i:02}", "body": "quick brown fox number {i}", "kind": "{kind}", "rank": {i}}}"#
            ))
            .unwrap();
    }
    // A cursor of this session, taken before the close's commit: stale for every later open of the file.
    let stale = notes
        .search_json(r#"{"q": "fox", "relax": false, "limit": 2}"#)
        .unwrap()
        .next_cursor()
        .unwrap()
        .to_owned();
    db.close().unwrap();

    let still = || -> Arc<dyn persia_engine::db::Clock> {
        Arc::new(persia_engine::db::ManualClock::new(1_700_000_000_000_000))
    };
    let sync_db = OpenOptions::new()
        .read_only(true)
        .clock(still())
        .open(&path)
        .unwrap();
    let sync_notes = sync_db.collection("notes").unwrap();
    let (probe, options) = Probe::new();
    let (async_db, async_notes) = open(&path, options.read_only(true).clock(still()));

    let top = r#"{"q": "fox", "relax": false, "limit": 2}"#;
    let cursor = sync_notes
        .search_json(top)
        .unwrap()
        .next_cursor()
        .unwrap()
        .to_owned();
    let paged =
        format!(r#"{{"q": "fox", "relax": false, "limit": 2, "search_after": "{cursor}"}}"#);
    let requests = [
        "{}",
        top,
        paged.as_str(),
        r#"{"q": "quick fox"}"#,
        // Matches only relaxed: no document holds "foks".
        r#"{"q": "quick foks"}"#,
        r#"{"q": "fox", "relax": false, "filter": {"term": ["kind", "wild"]}, "facets": ["kind"]}"#,
        r#"{"q": "fox", "relax": false, "sort": [{"field": "rank", "order": "desc"}], "limit": 3}"#,
        r#"{"q": "fox", "relax": false, "explain": true, "projection": "none", "limit": 1}"#,
        r#"{"q": "fox", "relax": false, "limit": 0}"#,
        r#"{"q": "no such word", "relax": false}"#,
    ];
    let mut relaxed = 0;
    for request in requests {
        let expected = sync_notes.search_json_text(request).unwrap();
        let text = block_on(async_notes.search_json_text(request)).unwrap();
        assert_eq!(ran(&probe), (JobKind::SearchJson, None), "{request}");
        assert!(probe.quiet(), "one job: {request}");
        assert_eq!(text, expected, "{request}");
        // The same text within its own length, and the same refusal one byte below it (13.0.35).
        let within = block_on(async_notes.search_json_text_within(request, expected.len()));
        assert_eq!(ran(&probe), (JobKind::SearchJson, None), "{request}");
        assert_eq!(within.unwrap(), expected, "{request}");
        let less = expected.len() - 1;
        let refused = sync_notes
            .search_json_text_within(request, less)
            .unwrap_err();
        assert_eq!(refused.code(), ErrorCode::Limit, "{request}: {refused}");
        assert_eq!(
            refused.message(),
            format!("the JSON text is longer than the {less} bytes asked for")
        );
        let err = block_on(async_notes.search_json_text_within(request, less)).unwrap_err();
        assert_eq!(
            (ran(&probe), err.code(), err.message()),
            (
                (JobKind::SearchJson, Some(ErrorCode::Limit)),
                refused.code(),
                refused.message()
            ),
            "{request}"
        );
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        relaxed += usize::from(json["relaxation"]["level"] != "exact");
    }
    assert_eq!(relaxed, 1, "one request matched only relaxed");

    let stale = format!(r#"{{"q": "fox", "relax": false, "limit": 2, "search_after": "{stale}"}}"#);
    for (bad, code) in [
        (r#"{"query": "fox"}"#, ErrorCode::InvalidArgument),
        ("", ErrorCode::InvalidArgument),
        (stale.as_str(), ErrorCode::InvalidArgument),
        (
            r#"{"q": "fox", "limit": 10000, "offset": 1}"#,
            ErrorCode::Limit,
        ),
        (r#"{"q": "fox", "timeout_ms": 0}"#, ErrorCode::Cancelled),
    ] {
        let expected = sync_notes.search_json_text(bad).unwrap_err();
        assert_eq!(expected.code(), code, "{bad}: {expected}");
        let err = block_on(async_notes.search_json_text(bad)).unwrap_err();
        assert_eq!(ran(&probe), (JobKind::SearchJson, Some(code)), "{bad}");
        assert_eq!(
            (err.code(), err.message()),
            (expected.code(), expected.message()),
            "{bad}"
        );
    }

    let whole = sync_notes.get_json("n01").unwrap().unwrap();
    for (id, max, expected) in [
        ("n01", whole.len(), Some(whole.as_str())),
        ("n01", usize::MAX, Some(whole.as_str())),
        ("gone", 0, None),
    ] {
        assert_eq!(
            sync_notes.get_json_within(id, max).unwrap().as_deref(),
            expected
        );
        let text = block_on(async_notes.get_json_within(id, max)).unwrap();
        assert_eq!(
            (ran(&probe), text.as_deref()),
            ((JobKind::GetJson, None), expected)
        );
    }
    let less = whole.len() - 1;
    let refused = sync_notes.get_json_within("n01", less).unwrap_err();
    let err = block_on(async_notes.get_json_within("n01", less)).unwrap_err();
    assert_eq!(ran(&probe), (JobKind::GetJson, Some(ErrorCode::Limit)));
    for err in [refused, err] {
        assert_eq!(err.code(), ErrorCode::Limit);
        assert_eq!(
            err.message(),
            format!("the JSON text is longer than the {less} bytes asked for")
        );
    }

    block_on(async_db.close()).unwrap();
    sync_db.close().unwrap();
    released(&path);
}
