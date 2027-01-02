//! A database written to real servers by the engine (SPEC §10.4, ROADMAP 12.3.2, 12.3.4): the lease, commits with every
//! kind of object, the log, a takeover and a reader. What faults do to it is modelled in `persia-engine`
//! (`tests/remote_writer`).

#![allow(clippy::result_large_err)] // Tests: `DatabaseError` is returned as the engine returns it.

use std::sync::Arc;
use std::time::Duration;

use persia_engine::db::{
    DatabaseError, DatabaseOptions, MergeOutcome, ReadOnlyOptions, RemoteDatabase, RemoteOptions,
    RemoteWriter, Snapshot,
};
use persia_engine::document::{Document, Value};
use persia_engine::lease::{LeaseError, LeaseOptions};
use persia_engine::manifest::ManifestDiff;
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::wal::{Durability, LogObject};
use persia_storage::{PutOutcome, Storage};

use super::{key, listed, place, servers};

fn options() -> DatabaseOptions {
    DatabaseOptions {
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 2,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        ..DatabaseOptions::default()
    }
}

/// A lease that is renewed several times while a test runs.
fn remote() -> RemoteOptions {
    RemoteOptions {
        lease: LeaseOptions {
            duration: Duration::from_secs(20),
            renew_every: Duration::from_millis(200),
            ..LeaseOptions::default()
        },
        ..RemoteOptions::default()
    }
}

fn schema() -> CollectionSchema {
    SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

fn document(schema: &CollectionSchema, id: &str, text: &str) -> Document {
    let body = schema.field("body").unwrap().id();
    Document::new(id).with(body, Value::String(text.into()))
}

#[test]
fn a_database_is_written_taken_over_and_read() {
    for (name, store) in servers(&place()) {
        let store = Arc::new(store);
        let open = || RemoteWriter::open(store.clone(), options(), remote());
        let schema = schema();
        let put = |db: &mut RemoteWriter, id: &str, text: &str| {
            let doc = document(&schema, id, text);
            db.put("c", &doc, Durability::Buffered).unwrap();
        };

        let mut db = RemoteWriter::create(store.clone(), options(), remote()).unwrap();
        db.create_collection(schema.clone()).unwrap();
        for id in ["a", "b"] {
            put(&mut db, id, "one");
            put(&mut db, "shared", id);
            db.commit().unwrap();
        }
        let merged = db.merge_step().unwrap();
        assert!(
            matches!(merged[..], [MergeOutcome::Committed { .. }]),
            "{name}: {merged:?}"
        );
        let held = open().unwrap_err();
        assert!(
            matches!(held, DatabaseError::Lease(LeaseError::Held { .. })),
            "{name}: {held:?}"
        );
        db.close().unwrap();

        let mut db = open().unwrap();
        assert_eq!((db.seq(), db.fence_token()), (6, 2), "{name}");
        put(&mut db, "a", "two");
        db.commit().unwrap();
        let reader = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
        assert_eq!(*reader.manifest(), *db.manifest(), "{name}");
        let (read, written) = (reader.snapshot(), db.snapshot());
        for id in ["a", "b", "shared"] {
            let doc = read.collection("c").unwrap().get(id).unwrap();
            assert!(doc.is_some(), "{name}: {id}");
            let own = written.collection("c").unwrap().get(id).unwrap();
            assert_eq!(doc, own, "{name}: {id}");
        }
        let sidecars = listed(&store, "tombstones/");
        let of_second = format!(".{}.tomb", (2_u64 << 32) | 1);
        assert!(
            sidecars.iter().any(|k| k.ends_with(&of_second)),
            "{name}: {sidecars:?}"
        );

        // Another writer's manifest at the next key.
        let other = db.manifest().apply(&ManifestDiff {
            fence_token: Some(3),
            ..ManifestDiff::default()
        });
        let taken = key(&format!("manifests/{:020}.mf", db.seq() + 1));
        let made = store.put_if_absent(&taken, other.unwrap().encode().unwrap().into());
        assert_eq!(made.unwrap(), PutOutcome::Created, "{name}");
        put(&mut db, "b", "two");
        let fenced = db.commit().unwrap_err();
        assert!(
            matches!(fenced, DatabaseError::Fenced { .. }),
            "{name}: {fenced:?}"
        );
        db.close().unwrap();
    }
}

/// The log of ADR-0082 on real servers: each level of durability, a reopen that replays, and a key taken by another
/// writer.
#[test]
fn a_log_is_written_replayed_and_fenced() {
    for (name, store) in servers(&place()) {
        let store = Arc::new(store);
        let schema = schema();
        let doc = |id: &str, text: &str| document(&schema, id, text);
        let has = |snapshot: &Snapshot, id: &str| {
            let c = snapshot.collection("c").unwrap();
            c.get(id).unwrap().is_some()
        };

        let mut db = RemoteWriter::create(store.clone(), options(), remote()).unwrap();
        db.create_collection(schema.clone()).unwrap();
        db.put("c", &doc("a", "one"), Durability::Fsync).unwrap();
        assert_eq!(db.durable_mark(), db.wal_mark(), "{name}");
        // A document over the chunk target (1 MiB) closes its object, so this batch makes two, the second sent while the
        // first may still be on its way.
        let long = "word ".repeat(300_000);
        db.put_batch("c", &[doc("b", &long), doc("c", "one")], Durability::Async)
            .unwrap();
        db.put("c", &doc("a", "two"), Durability::Async).unwrap();
        db.delete("c", "c", Durability::Async).unwrap();
        db.put("c", &doc("lost", "one"), Durability::Buffered)
            .unwrap();
        db.close().unwrap();
        let logged = |n: u64| format!("wal/{n:020}.wal");
        let first: Vec<_> = (0..6).map(logged).collect();
        assert_eq!(listed(&store, "wal/"), first, "{name}");

        let reader = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
        let mut db = RemoteWriter::open(store.clone(), options(), remote()).unwrap();
        let snapshot = db.snapshot();
        let there = ["a", "b", "c", "lost"].map(|id| has(&snapshot, id));
        assert_eq!(there, [true, true, false, false], "{name}");
        let newest = snapshot.collection("c").unwrap().get("a").unwrap();
        assert_eq!(newest, Some(doc("a", "two")), "{name}");
        reader.refresh().unwrap();
        assert!(!has(&reader.snapshot(), "a"), "{name}: no commit has it");
        db.commit().unwrap();
        reader.refresh().unwrap();
        assert!(has(&reader.snapshot(), "b"), "{name}");
        assert_eq!(reader.manifest().wal_start(), 7, "{name}: past the fence");

        // A later writer's fence at the next key.
        let fence = LogObject::fence(3, 7).unwrap().encode();
        let made = store.put_if_absent(&key(&logged(7)), fence.into());
        assert_eq!(made.unwrap(), PutOutcome::Created, "{name}");
        let refused = db.put("c", &doc("d", "one"), Durability::Fsync);
        let fenced = refused.unwrap_err();
        assert!(
            matches!(&fenced, DatabaseError::Fenced { object } if *object == logged(7)),
            "{name}: {fenced:?}"
        );
        assert!(db.is_poisoned(), "{name}");
        db.close().unwrap();
        let fenced = RemoteWriter::open(store.clone(), options(), remote());
        let fenced = fenced.map(drop);
        assert!(
            matches!(fenced, Err(DatabaseError::Fenced { .. })),
            "{name}: its token is 3 too: {fenced:?}"
        );
        let db = RemoteWriter::open(store.clone(), options(), remote()).unwrap();
        assert_eq!(db.fence_token(), 4, "{name}");
        assert!(!has(&db.snapshot(), "d"), "{name}");
        db.close().unwrap();
    }
}
