//! `Db::refresh` on a read-only database beside the calls that read its state (ROADMAP 10.1.38; SPEC §10.6 "A refresh
//! and the lookups beside it"; ADR-0064 item 14 and its 2026-11-28 amendment).
//!
//! These tests pin outcome **(B)**: the pack refresh stays under the write side of the state lock. The pack is one
//! handle, shared by every blob read and caught up in place, so the documents and the pack can change only as one
//! event under that lock, and a fresh handle per refresh would re-read the whole pack (ADR-0064, 2026-11-28, items 1
//! and 2). What is pinned, with no sleep and no timing (hooks and channels only; a hang is the failure, every thread
//! is joined):
//! 1. A lookup started while a refresh is held inside its pack refresh does not complete before the refresh ends, and
//!    completes with the new pair (documents and pack) once it does.
//! 2. Two refreshes and a lookup racing a held refresh all complete, and the state at the end is the writer's.
//! 3. A lookup during the reopen of the documents, before the lock, completes while the refresh is held there and
//!    sees the old pair: the longer part of a refresh does not make lookups wait.
#![cfg(feature = "test-hooks")]
#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use persia::{BlobRef, Db, OpenOptions, PutBlobOptions, RefreshHook, RefreshStep};

/// Holds the first refresh that reaches `step`: reports it, then waits for a release. Later refreshes pass.
struct Gate {
    held: Receiver<()>,
    release: Sender<()>,
}

impl Gate {
    fn at(step: RefreshStep) -> (Self, RefreshHook) {
        let (held_tx, held) = channel();
        let (release, released) = channel::<()>();
        let armed = AtomicBool::new(true);
        let released = Mutex::new(released);
        let hook = RefreshHook(Arc::new(move |reached| {
            if reached == step && armed.swap(false, Ordering::SeqCst) {
                held_tx.send(()).unwrap();
                released.lock().unwrap().recv().unwrap();
            }
        }));
        (Self { held, release }, hook)
    }
}

/// What a lookup on another thread saw: the collection names and the bytes of `after` (an error as `None`).
type Seen = (Vec<String>, Option<Vec<u8>>);

/// A writer with the collection `notes` and one blob, and a reader opened on that state with `hook`; then the writer
/// adds the collection `later` and the blob `after`, which the reader's state does not have yet.
fn two_states(dir: &std::path::Path, hook: RefreshHook) -> (Db, Arc<Db>, BlobRef) {
    let path = dir.join("app.persia");
    let writer = Db::open(&path).unwrap();
    writer
        .create_collection_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)
        .unwrap();
    writer
        .put_blob(&b"before"[..], &PutBlobOptions::default())
        .unwrap();
    let reader = OpenOptions::new()
        .read_only(true)
        .refresh_hook(hook)
        .open(&path)
        .unwrap();
    writer
        .create_collection_json(r#"{"name": "later", "fields": {}}"#)
        .unwrap();
    let after = writer
        .put_blob(&b"after"[..], &PutBlobOptions::default())
        .unwrap();
    assert_eq!(reader.collection_names().unwrap(), ["notes"]);
    assert!(
        reader.get_blob_range(&after, 0..5).is_err(),
        "not in its pack"
    );
    (writer, Arc::new(reader), after)
}

fn lookup(reader: &Db, after: &BlobRef) -> Seen {
    (
        reader.collection_names().unwrap(),
        reader.get_blob_range(after, 0..5).ok(),
    )
}

fn spawn_lookup(reader: &Arc<Db>, after: &BlobRef) -> (Receiver<()>, Receiver<Seen>) {
    let (started_tx, started) = channel();
    let (seen_tx, seen) = channel();
    let (reader, after) = (Arc::clone(reader), after.clone());
    thread::spawn(move || {
        started_tx.send(()).unwrap();
        seen_tx.send(lookup(&reader, &after)).unwrap();
    });
    (started, seen)
}

#[test]
fn a_lookup_started_during_a_held_pack_refresh_completes_with_the_new_pair() {
    let dir = tempfile::tempdir().unwrap();
    let (gate, hook) = Gate::at(RefreshStep::RefreshingPack);
    let (_writer, reader, after) = two_states(dir.path(), hook);

    let refreshing = {
        let reader = Arc::clone(&reader);
        thread::spawn(move || reader.refresh())
    };
    gate.held.recv().unwrap(); // inside the pack refresh, under the write side
    let (started, seen) = spawn_lookup(&reader, &after);
    started.recv().unwrap();
    // (B): the write side is held until the hook returns, so the lookup cannot have completed. Deterministic under
    // (B); it would be a race under (A), which is why (A) would have to assert the opposite with the hook held.
    assert_eq!(seen.try_recv(), Err(TryRecvError::Empty));

    gate.release.send(()).unwrap();
    refreshing.join().unwrap().unwrap();
    let (names, bytes) = seen.recv().unwrap();
    assert_eq!(names, ["later", "notes"], "the new documents");
    assert_eq!(bytes.as_deref(), Some(&b"after"[..]), "with the new pack");
    assert_eq!(lookup(&reader, &after), (names, bytes));
}

#[test]
fn two_refreshes_and_a_lookup_racing_a_held_refresh_all_complete_with_the_writers_state() {
    let dir = tempfile::tempdir().unwrap();
    let (gate, hook) = Gate::at(RefreshStep::RefreshingPack);
    let (writer, reader, after) = two_states(dir.path(), hook);

    let first = {
        let reader = Arc::clone(&reader);
        thread::spawn(move || reader.refresh())
    };
    gate.held.recv().unwrap();
    // Meanwhile the writer moves on: the second refresh, queued behind the first, is the one to catch up with it.
    writer
        .create_collection_json(r#"{"name": "third", "fields": {}}"#)
        .unwrap();
    let second = {
        let reader = Arc::clone(&reader);
        thread::spawn(move || reader.refresh())
    };
    let (started, seen) = spawn_lookup(&reader, &after);
    started.recv().unwrap();

    gate.release.send(()).unwrap();
    first.join().unwrap().unwrap();
    second.join().unwrap().unwrap();
    let (names, bytes) = seen.recv().unwrap();
    assert!(names.contains(&"later".to_owned()), "{names:?}");
    assert_eq!(bytes.as_deref(), Some(&b"after"[..]));
    assert_eq!(
        reader.collection_names().unwrap(),
        writer.collection_names().unwrap()
    );
    assert_eq!(
        reader.collection_names().unwrap(),
        ["later", "notes", "third"]
    );
}

#[test]
fn a_lookup_during_the_reopen_before_the_lock_completes_with_the_old_pair() {
    let dir = tempfile::tempdir().unwrap();
    let (gate, hook) = Gate::at(RefreshStep::Reopened);
    let (_writer, reader, after) = two_states(dir.path(), hook);

    let refreshing = {
        let reader = Arc::clone(&reader);
        thread::spawn(move || reader.refresh())
    };
    gate.held.recv().unwrap(); // the documents are reopened; the lock is not taken yet
    let (_started, seen) = spawn_lookup(&reader, &after);
    // Joined while the refresh is still held: the reopen makes no lookup wait.
    let (names, bytes) = seen.recv().unwrap();
    assert_eq!(names, ["notes"], "the old documents");
    assert_eq!(bytes, None, "with the old pack");

    gate.release.send(()).unwrap();
    refreshing.join().unwrap().unwrap();
    assert_eq!(reader.collection_names().unwrap(), ["later", "notes"]);
    assert_eq!(reader.get_blob_range(&after, 0..5).unwrap(), b"after");
}
