//! A database written to real servers by the engine (SPEC §10.4, ROADMAP 12.3.2): the lease, commits with every kind of
//! object, a takeover and a reader. What faults do to it is modelled in `persia-engine` (`tests/remote_writer`).

#![allow(clippy::result_large_err)] // Tests: `DatabaseError` is returned as the engine returns it.

use std::sync::Arc;
use std::time::Duration;

use persia_engine::db::{
    DatabaseError, DatabaseOptions, MergeOutcome, ReadOnlyOptions, RemoteDatabase, RemoteOptions,
    RemoteWriter,
};
use persia_engine::document::{Document, Value};
use persia_engine::lease::{LeaseError, LeaseOptions};
use persia_engine::manifest::ManifestDiff;
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
use persia_engine::wal::Durability;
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

#[test]
fn a_database_is_written_taken_over_and_read() {
    for (name, store) in servers(&place()) {
        let store = Arc::new(store);
        // Renewed several times while this runs.
        let remote = || RemoteOptions {
            lease: LeaseOptions {
                duration: Duration::from_secs(20),
                renew_every: Duration::from_millis(200),
                ..LeaseOptions::default()
            },
            ..RemoteOptions::default()
        };
        let open = || RemoteWriter::open(store.clone(), options(), remote());
        let schema = SchemaBuilder::new("c")
            .field("body", FieldKind::Text(TextOptions::default()))
            .build()
            .unwrap();
        let body = schema.field("body").unwrap().id();
        let put = |db: &mut RemoteWriter, id: &str, text: &str| {
            let doc = Document::new(id).with(body, Value::String(text.into()));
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
