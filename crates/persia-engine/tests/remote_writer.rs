//! The writer of a database in an object store (SPEC §10.4, §11.3, ADR-0081, ADR-0082; ROADMAP 12.3.1, 12.3.2, 12.3.4,
//! 12.3.5, 12.3.6).
//!
//! Invariants:
//! 1. The same operations give the same documents and hits as a local database, for a reader and after a reopen.
//! 2. One writer at a time, each with a higher fence token, whose first write is a commit.
//! 3. A commit the store did not answer is repeated until it is, for the budget; then its outcome is unknown, the
//!    writer stops and nothing is deleted.
//! 4. `log`: a write is acknowledged once its object is in the log, and the next writer replays it.
//! 5. `model`: whatever request is lost, late or overtaken by another writer, no acknowledged write is lost, none that
//!    was reported as failed appears, and no manifest names a missing object.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)]
#![allow(clippy::result_large_err)] // Tests: `DatabaseError` is returned as the engine returns it.

#[path = "remote_writer/log.rs"]
mod log;
#[path = "remote_writer/model.rs"]
mod model;
#[path = "remote_writer/net.rs"]
mod net;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use net::{Fate, Net};
use persia_engine::db::{
    Database, DatabaseError, DatabaseOptions, MergeOutcome, ReadOnlyOptions, Refreshed,
    RemoteDatabase, RemoteOptions, RemoteWriter, SegmentIds, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::lease::{LEASE_KEY, LeaseError, LeaseOptions};
use persia_engine::manifest::{Manifest, ManifestDiff};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::QueryLimits;
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;
use persia_storage::retry::{Clock, ManualClock};
use persia_storage::{Key, Op, PutOutcome, Storage};

/// Longer than any test's clock moves but where it means to pass it.
const LEASE: Duration = Duration::from_hours(1);

fn schema(name: &str) -> CollectionSchema {
    SchemaBuilder::new(name)
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

fn doc(id: &str, text: &str) -> Document {
    let body = schema("c").field("body").unwrap().id();
    Document::new(id).with(body, Value::String(text.into()))
}

/// How much time the store's clock has passed since.
fn stopwatch(net: &Net) -> impl Fn() -> Duration + use<> {
    let clock = net.clock.clone();
    let started = clock.monotonic();
    move || clock.monotonic().saturating_sub(started)
}

fn manifest_key(seq: u64) -> String {
    format!("manifests/{seq:020}.mf")
}

/// Merges run inline, two segments at a time.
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

/// The lease is never renewed: its thread sleeps in real time, which no test takes that much of.
fn remote(net: &Net) -> RemoteOptions {
    remote_by(&net.clock)
}

fn remote_by(clock: &Arc<ManualClock>) -> RemoteOptions {
    RemoteOptions {
        lease: LeaseOptions {
            duration: LEASE,
            renew_every: LEASE / 2,
            clock: clock.clone(),
        },
        ..RemoteOptions::default()
    }
}

fn create(net: &Arc<Net>) -> RemoteWriter {
    RemoteWriter::create(net.clone(), options(), remote(net)).unwrap()
}

fn open(net: &Arc<Net>) -> Result<RemoteWriter, DatabaseError> {
    open_by(net, &net.clock)
}

fn open_by(net: &Arc<Net>, clock: &Arc<ManualClock>) -> Result<RemoteWriter, DatabaseError> {
    RemoteWriter::open(net.clone(), options(), remote_by(clock))
}

/// A database with an empty collection `c`.
fn with_collection(net: &Arc<Net>) -> RemoteWriter {
    let mut db = create(net);
    db.create_collection(schema("c")).unwrap();
    db
}

fn reader(net: &Arc<Net>) -> RemoteDatabase {
    RemoteDatabase::open(net.clone(), &ReadOnlyOptions::new()).unwrap()
}

fn put(db: &mut RemoteWriter, id: &str, text: &str) {
    db.put("c", &doc(id, text), Durability::Buffered).unwrap();
}

fn hits(snapshot: &Snapshot, collection: &str, word: &str) -> Vec<(String, f64)> {
    let c = snapshot.collection(collection).unwrap();
    let json = serde_json::json!({"q": word, "relax": false, "limit": 200}).to_string();
    let request = QueryRequest::from_json(&json, c.schema(), &QueryLimits::default()).unwrap();
    let options = RunOptions::new().threads(Threads::Current);
    match request.run(c, &options).unwrap().results {
        QueryResults::Plain(r) => r
            .hits
            .iter()
            .map(|h| (h.document.id().to_owned(), h.score))
            .collect(),
        other => panic!("{other:?}"),
    }
}

/// A collection's name, its documents among `a` to `h`, and its hits for two words.
type Shown = (String, Vec<Option<Document>>, Vec<Vec<(String, f64)>>);

fn shown(snapshot: &Snapshot) -> Vec<Shown> {
    snapshot
        .collections()
        .map(|(name, c)| {
            let docs = ["a", "b", "c", "d", "e", "f", "g", "h"];
            let docs = docs.iter().map(|id| c.get(id).unwrap()).collect();
            let hits = ["one", "two"].map(|word| hits(snapshot, name, word)).into();
            (name.to_owned(), docs, hits)
        })
        .collect()
}

/// Runs the same steps on a local and a remote database.
macro_rules! every_kind_of_commit {
    ($db:expr, $ty:ty, $check:expr) => {{
        let db: &mut $ty = $db;
        let mut check: Box<dyn FnMut(&mut $ty)> = Box::new($check);
        let write = |db: &mut $ty, docs: &[(&str, &str)]| {
            for (id, text) in docs {
                put_any!(db, id, text);
            }
            db.commit().unwrap();
        };
        db.create_collection(schema("c")).unwrap();
        db.create_collection(schema("other")).unwrap();
        check(db);
        db.hold_merges(true);
        write(db, &[("a", "one"), ("b", "one two"), ("c", "two two")]);
        write(db, &[("d", "one one"), ("e", "two")]);
        check(db);
        // A merge that catches up with a delete: its segment gets a sidecar at once.
        assert!(db.merge_step().unwrap().is_empty());
        db.delete("c", "a", Durability::Buffered).unwrap();
        db.commit().unwrap();
        check(db);
        let merged = db.release_merge().unwrap();
        assert!(
            matches!(
                merged,
                Some(MergeOutcome::Committed {
                    output: Some(_),
                    reapplied: 1,
                    ..
                })
            ),
            "{merged:?}"
        );
        check(db);
        // That sidecar's next version, and one of a segment that had none.
        write(db, &[("f", "one"), ("g", "two"), ("b", "now two")]);
        write(db, &[("f", "two"), ("d", "one more")]);
        check(db);
        // A segment's last document, and a merge with a write still in memory.
        write(db, &[("h", "one")]);
        db.delete("c", "h", Durability::Buffered).unwrap();
        db.commit().unwrap();
        db.hold_merges(false);
        put_any!(db, "h", "one in memory");
        assert!(!db.finish_merges().unwrap().is_empty());
        db.commit().unwrap();
        check(db);
        let evolved = SchemaBuilder::new("c")
            .field("body", FieldKind::Text(TextOptions::default()))
            .field("n", FieldKind::I64 { stored: true })
            .build()
            .unwrap();
        db.evolve_collection(&evolved).unwrap();
        db.drop_collection("other").unwrap();
        check(db);
    }};
}

macro_rules! put_any {
    ($db:expr, $id:expr, $text:expr) => {
        $db.put("c", &doc($id, $text), Durability::Buffered)
            .unwrap()
    };
}
#[test]
fn the_same_commits_as_a_local_database() {
    let mut expected = Vec::new();
    let mut local = Database::create_on(SimFile::new(), [7; 16], options()).unwrap();
    every_kind_of_commit!(&mut local, Database<SimFile>, |db: &mut Database<
        SimFile,
    >| {
        expected.push((db.seq(), shown(&db.snapshot())));
    });

    let net = Net::new();
    let mut db = create(&net);
    let follower = reader(&net);
    let mut expected = expected.into_iter();
    every_kind_of_commit!(&mut db, RemoteWriter, |db: &mut RemoteWriter| {
        let (seq, want) = expected.next().unwrap();
        assert_eq!(db.seq(), seq);
        assert_eq!(shown(&db.snapshot()), want, "the writer at {seq}");
        follower.refresh().unwrap();
        for reader in [&follower, &reader(&net)] {
            assert_eq!(reader.seq(), seq);
            assert_eq!(*reader.manifest(), *db.manifest());
            assert_eq!(shown(&reader.snapshot()), want, "a reader at {seq}");
        }
    });
    assert!(expected.next().is_none());

    let before = (db.seq(), shown(&db.snapshot()));
    db.close().unwrap();
    let mut db = open(&net).unwrap();
    assert_eq!((db.seq() - 1, shown(&db.snapshot())), before);
    // The next writer's sidecars follow the first one's, in keys of its own.
    put(&mut db, "b", "one again");
    db.commit().unwrap();
    assert_eq!(shown(&reader(&net).snapshot()), shown(&db.snapshot()));
    let mut tokens = Vec::new();
    for key in net.keys("tombstones/") {
        let version: u64 = key.rsplit('.').nth(1).unwrap().parse().unwrap();
        assert!(version & 0xffff_ffff > 0, "{key}");
        tokens.push(version >> 32);
    }
    tokens.sort_unstable();
    tokens.dedup();
    assert_eq!(tokens, [1, 2]);
}

#[test]
fn one_writer_at_a_time_each_with_its_own_token() {
    let net = Net::new();
    let none = open(&net);
    assert!(matches!(none, Err(DatabaseError::NoDatabase)), "{none:?}");
    assert_eq!(net.keys(""), [""; 0], "no lease for no database");
    let db = with_collection(&net);
    assert_eq!((db.fence_token(), db.manifest().fence_token()), (1, 1));
    let again = RemoteWriter::create(net.clone(), options(), remote(&net));
    assert!(
        matches!(again, Err(DatabaseError::DatabaseExists)),
        "{again:?}"
    );
    let held = open(&net).unwrap_err();
    assert!(
        matches!(held, DatabaseError::Lease(LeaseError::Held { expires_in }) if expires_in == LEASE),
        "{held:?}"
    );
    db.close().unwrap();
    let db = open(&net).unwrap();
    assert_eq!((db.seq(), db.manifest().fence_token()), (3, 2));
    // A crash: the lease has to end.
    drop(db);
    assert!(open(&net).is_err());
    net.clock.advance(LEASE);
    assert_eq!(open(&net).unwrap().fence_token(), 3);
}

/// Nothing is written between the lease and the first commit, and the lease is looked at again after it. The fence comes
/// next, between two listings of the log.
#[test]
fn a_new_writer_commits_first() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    db.commit().unwrap();
    db.close().unwrap();
    let before = net.log().len();
    let db = open(&net).unwrap();
    let writes: Vec<_> = net.log()[before..]
        .iter()
        .filter(|(op, key)| {
            matches!(op, Op::PutIfAbsent | Op::PutIfVersion | Op::List)
                || key == LEASE_KEY
                || key.starts_with("wal/")
        })
        .cloned()
        .collect();
    let list = (Op::List, "manifests/".to_owned());
    let lease = |op| (op, LEASE_KEY.to_owned());
    assert_eq!(
        writes,
        [
            list.clone(),
            lease(Op::GetVersioned),
            lease(Op::PutIfVersion),
            list.clone(),
            (Op::PutIfAbsent, manifest_key(4)),
            list,
            lease(Op::GetVersioned),
            (Op::List, "wal/".to_owned()),
            (Op::GetRange, log::key(1)),
            (Op::PutIfAbsent, log::key(2)),
            (Op::List, "wal/".to_owned()),
        ]
    );
    assert_eq!(db.manifest().wal_start(), 2, "nothing to replay");
}

/// The objects of a commit come before its manifest, its records in the log among them, and the listing after.
#[test]
fn a_commit_writes_its_manifest_last() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    put(&mut db, "b", "one");
    db.commit().unwrap();
    put(&mut db, "a", "two");
    let before = net.log().len();
    db.commit().unwrap();
    let sent = net.log()[before..].to_vec();
    let expected = [
        (Op::PutIfAbsent, "segments/c/"),
        (Op::PutIfAbsent, "tombstones/c/"),
        (Op::PutIfAbsent, "wal/00000000000000000002.wal"),
        (Op::PutIfAbsent, "manifests/00000000000000000004.mf"),
        (Op::List, "manifests/"),
    ];
    assert_eq!(sent.len(), expected.len(), "{sent:?}");
    for ((op, key), (want, prefix)) in sent.iter().zip(expected) {
        assert!(*op == want && key.starts_with(prefix), "{sent:?}");
    }
}

/// Each request of a commit in turn is lost, answered to nobody, or late: the commit succeeds all the same.
#[test]
fn an_unanswered_request_is_repeated() {
    for fate in [Fate::Dropped, Fate::AnswerLost, Fate::Late] {
        for n in 0..5 {
            let ctx = format!("{fate:?} {n}");
            let net = Net::new();
            let mut db = with_collection(&net);
            put(&mut db, "a", "one");
            put(&mut db, "b", "one");
            db.commit().unwrap();
            put(&mut db, "a", "two");
            net.fate(n, fate);
            assert_eq!(db.commit().unwrap(), 4, "{ctx}");
            put(&mut db, "c", "one");
            db.commit().unwrap();
            net.land();
            let reader = reader(&net);
            assert_eq!(reader.seq(), 5, "{ctx}");
            assert_eq!(shown(&reader.snapshot()), shown(&db.snapshot()), "{ctx}");
        }
    }
}

/// The budget ends first: the outcome is unknown, the writer stops, and the create lands afterwards. The documents are in
/// the log either way.
#[test]
fn a_commit_given_up_on_is_unknown_and_may_still_land() {
    for (budget, waits) in [(60, 60), (0, 0), (3600, 600)] {
        for lands in [false, true] {
            let ctx = format!("budget {budget}, lands {lands}");
            let net = Net::new();
            let mut options_ = remote(&net);
            options_.commit_budget = Duration::from_secs(budget);
            let mut db = RemoteWriter::create(net.clone(), options(), options_).unwrap();
            db.create_collection(schema("c")).unwrap();
            put(&mut db, "a", "one");
            net.down(2, if lands { Fate::Late } else { Fate::Dropped });
            let waited = stopwatch(&net);
            let error = db.commit().unwrap_err();
            assert!(
                matches!(&error, DatabaseError::CommitUnknown { seq: 3, source }
                    if matches!(**source, DatabaseError::Storage(_))),
                "{ctx}: {error:?}"
            );
            assert_eq!(waited(), Duration::from_secs(waits), "{ctx}");
            assert!(db.is_poisoned() && !error.is_corruption(), "{ctx}");
            net.up();
            let refused = db.put("c", &doc("b", "one"), Durability::Buffered);
            assert!(matches!(refused, Err(DatabaseError::Poisoned)), "{ctx}");
            assert_eq!(net.keys("segments/").len(), 1, "{ctx}: the upload is kept");
            db.close().unwrap();
            net.land();
            let db = open(&net).unwrap();
            let found = db.snapshot().collection("c").unwrap().get("a").unwrap();
            assert!(found.is_some(), "{ctx}");
            assert_eq!(db.seq(), if lands { 4 } else { 3 }, "{ctx}");
        }
    }
}

/// An upload that fails is no unknown commit: no manifest was sent.
#[test]
fn a_failed_upload_ends_the_writer_and_commits_nothing() {
    for (fate, waits) in [(Fate::Dropped, 60), (Fate::Denied, 0), (Fate::Broken, 0)] {
        let net = Net::new();
        let mut db = with_collection(&net);
        put(&mut db, "a", "one");
        net.down(0, fate);
        let waited = stopwatch(&net);
        let error = db.commit().unwrap_err();
        assert!(matches!(error, DatabaseError::Storage(_)), "{error:?}");
        assert_eq!(waited(), Duration::from_secs(waits));
        assert!(db.is_poisoned());
        assert_eq!(net.keys("manifests/").len(), 2);
    }
    // A refusal of the manifest's create ends the writer at once. An earlier try inside the store's client may have
    // landed, so it is unknown.
    for fate in [Fate::Denied, Fate::Broken] {
        let net = Net::new();
        let mut db = with_collection(&net);
        put(&mut db, "a", "one");
        net.down(2, fate);
        let waited = stopwatch(&net);
        let error = db.commit().unwrap_err();
        assert!(
            matches!(error, DatabaseError::CommitUnknown { .. }),
            "{error:?}"
        );
        assert_eq!(waited(), Duration::ZERO);
    }
}

/// A create overtaken by another one that lived its whole life: it never takes that database for its own.
#[test]
fn a_create_never_takes_over_a_database() {
    // Its calls: two lists, two of the lease to create it and one to read it back, list, its first commit, list, the
    // lease, then list the log, its fence, list it again.
    for n in 0..12 {
        let net = Net::new();
        let other = net.clone();
        net.stall(n, move || {
            other.clock.advance(LEASE);
            let Ok(mut db) = RemoteWriter::create(other.clone(), options(), remote(&other)) else {
                // The first one's manifest is there.
                return;
            };
            db.create_collection(schema("c")).unwrap();
            put(&mut db, "a", "one");
            db.commit().unwrap();
            db.close().unwrap();
        });
        let created = RemoteWriter::create(net.clone(), options(), remote(&net));
        let overtaken = net.keys("segments/").len() == 1;
        assert_eq!(overtaken, n <= 6, "call {n}");
        match created {
            // It was done, and the other one found its database.
            Ok(db) => assert!(n >= 10 && db.seq() == 1, "call {n}: {}", db.seq()),
            Err(DatabaseError::DatabaseExists) => assert!(n <= 6, "call {n}"),
            // Its lease was the other one's, or had ended.
            Err(DatabaseError::Lease(_) | DatabaseError::Fenced { .. }) => {
                assert!(n > 1, "call {n}");
            }
            other => panic!("call {n}: {other:?}"),
        }
        if overtaken {
            assert_eq!(hits(&reader(&net).snapshot(), "c", "one").len(), 1);
        }
    }
}

/// The first manifest of a create that gave up lands late: the next create finds a database.
#[test]
fn a_late_create_of_the_database_is_found() {
    let net = Net::new();
    net.down(6, Fate::Late);
    let error = RemoteWriter::create(net.clone(), options(), remote(&net)).unwrap_err();
    assert!(
        matches!(error, DatabaseError::CommitUnknown { seq: 1, .. }),
        "{error:?}"
    );
    net.up();
    net.clock.advance(LEASE);
    // After its second listing of the manifests, so its own create finds the key taken.
    let landing = net.clone();
    net.stall(5, move || landing.land());
    let error = RemoteWriter::create(net.clone(), options(), remote(&net)).unwrap_err();
    assert!(matches!(error, DatabaseError::DatabaseExists), "{error:?}");
    assert_eq!(open(&net).unwrap().seq(), 2, "and the lease was released");
}

/// The lease ends while a commit waits for its answer: the commit is finished, and nothing after it.
#[test]
fn a_lease_that_ends_during_a_commit_ends_the_writer_after_it() {
    let short = Duration::from_secs(30);
    let writer = |net: &Arc<Net>| {
        let mut options_ = remote(net);
        options_.lease.duration = short;
        options_.lease.renew_every = short / 2;
        let mut db = RemoteWriter::create(net.clone(), options(), options_).unwrap();
        db.create_collection(schema("c")).unwrap();
        db
    };
    let net = Net::new();
    let mut db = writer(&net);
    put(&mut db, "a", "one");
    let clock = net.clock.clone();
    net.stall(2, move || clock.advance(short));
    net.fate(2, Fate::AnswerLost);
    assert_eq!(db.commit().unwrap(), 3);
    let lost = |e: DatabaseError| matches!(e, DatabaseError::Lease(LeaseError::Lost { .. }));
    let calls = net.calls();
    assert!(lost(
        db.put("c", &doc("b", "one"), Durability::Buffered)
            .unwrap_err()
    ));
    assert!(lost(db.delete("c", "a", Durability::Buffered).unwrap_err()));
    assert!(lost(db.commit().unwrap_err()));
    assert!(lost(db.create_collection(schema("d")).unwrap_err()));
    assert!(lost(db.drop_collection("c").unwrap_err()));
    assert!(lost(db.merge_step().unwrap_err()));
    assert_eq!(net.calls(), calls, "nothing was sent");
    assert!(lost(db.close().unwrap_err()));
    assert!(
        reader(&net)
            .snapshot()
            .collection("c")
            .unwrap()
            .get("a")
            .unwrap()
            .is_some()
    );

    // It ends while the log's object waits for its answer: what became of that is asked, and no manifest is sent.
    let net = Net::new();
    let mut db = writer(&net);
    put(&mut db, "a", "one");
    let clock = net.clock.clone();
    net.stall(1, move || clock.advance(short));
    net.fate(1, Fate::AnswerLost);
    assert!(lost(db.commit().unwrap_err()));
    assert_eq!(net.keys("wal/").len(), 2);
    assert_eq!(net.keys("manifests/").len(), 2);

    // It ends while an upload waits for its answer: that is not sent again, and no manifest is.
    let net = Net::new();
    let mut db = writer(&net);
    put(&mut db, "a", "one");
    let clock = net.clock.clone();
    net.stall(0, move || clock.advance(short));
    net.fate(0, Fate::Dropped);
    assert!(lost(db.commit().unwrap_err()));
    assert_eq!(net.keys("segments/").len(), 0);
    assert_eq!(net.keys("manifests/").len(), 2);
}

/// An earlier writer's commit lands between a new writer's listing and its first commit: it is part of the history.
#[test]
fn a_late_commit_of_the_earlier_writer_is_taken_in() {
    let net = Net::new();
    let mut first = with_collection(&net);
    put(&mut first, "a", "one");
    let mut options_ = remote(&net);
    options_.commit_budget = Duration::ZERO;
    net.down(2, Fate::Late);
    // With the default budget; it gives up after a minute.
    assert!(first.commit().is_err());
    net.up();
    first.close().unwrap();
    // The calls of an open: list, get (the manifest), two of the lease, list, get, and then the create.
    let landing = net.clone();
    net.stall(6, move || landing.land());
    let second = RemoteWriter::open(net.clone(), options(), options_).unwrap();
    assert_eq!((second.seq(), second.fence_token()), (4, 2));
    let found = second.snapshot().collection("c").unwrap().get("a").unwrap();
    assert!(found.is_some());
    assert_eq!(reader(&net).manifest().fence_token(), 2);
}

/// A writer that stalled in its open finds that a later one has the database.
#[test]
fn an_open_overtaken_by_a_later_writer_is_fenced() {
    let calls = {
        let net = Net::new();
        with_collection(&net).close().unwrap();
        let before = net.calls();
        open(&net).unwrap();
        net.calls() - before
    };
    for n in 0..calls {
        let net = Net::new();
        with_collection(&net).close().unwrap();
        let other = net.clone();
        net.stall(n, move || {
            other.clock.advance(LEASE);
            let mut db = open(&other).unwrap();
            put(&mut db, "b", "one");
            db.commit().unwrap();
            db.close().unwrap();
        });
        match open(&net) {
            // It stalled before it had the lease, or was not overtaken in what it had.
            Ok(db) => assert!(n <= 3, "call {n}: {}", db.fence_token()),
            Err(
                DatabaseError::Fenced { .. }
                | DatabaseError::CommitUnknown { .. }
                | DatabaseError::Lease(_),
            ) => {}
            Err(e) => panic!("call {n}: {e:?}"),
        }
        let found = reader(&net).snapshot().collection("c").unwrap().get("b");
        assert!(found.unwrap().is_some(), "call {n}");
    }
}

/// The lease is deleted from outside and made again, so two opens have the same fence token: the one whose lease it is
/// not stops after its first commit.
#[test]
fn a_lease_made_again_ends_the_writer_it_was_taken_from() {
    let net = Net::new();
    let other = net.clone();
    // A create's calls: two lists, two of the lease to create it and one to read it back, list, then its first commit.
    net.stall(6, move || {
        let key = Key::new(LEASE_KEY).unwrap();
        other.store.delete(&key).unwrap();
        let stolen =
            persia_engine::lease::WriterLease::take(other.store.clone(), 0, remote(&other).lease);
        assert_eq!(stolen.unwrap().fence_token(), 1);
    });
    let error = RemoteWriter::create(net.clone(), options(), remote(&net)).unwrap_err();
    assert!(
        matches!(error, DatabaseError::Lease(LeaseError::Lost { .. })),
        "{error:?}"
    );
}

/// A database whose lease is gone is damaged: no fence token can be trusted.
#[test]
fn a_database_without_its_lease_has_no_writer() {
    let net = Net::new();
    with_collection(&net).close().unwrap();
    net.store.delete(&Key::new(LEASE_KEY).unwrap()).unwrap();
    let error = open(&net).unwrap_err();
    assert!(matches!(error, DatabaseError::Lease(LeaseError::Missing)));
    assert!(error.is_corruption());
}

/// A freed key: an old manifest was deleted, and a writer that stalled long ago takes its key.
#[test]
fn a_create_under_a_deleted_manifests_key_is_found_out() {
    let net = Net::new();
    let mut first = with_collection(&net);
    put(&mut first, "a", "one");
    let other = net.clone();
    net.stall(2, move || {
        other.clock.advance(LEASE);
        let mut second = open(&other).unwrap();
        for id in ["b", "c"] {
            put(&mut second, id, "one");
            second.commit().unwrap();
        }
        for seq in 1..5 {
            let key = Key::new(manifest_key(seq)).unwrap();
            other.store.delete(&key).unwrap();
        }
    });
    let error = first.commit().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::CommitUnknown { seq: 3, source }
            if matches!(&**source, DatabaseError::Fenced { object } if *object == manifest_key(5))),
        "{error:?}"
    );
    let reader = reader(&net);
    assert_eq!(reader.seq(), 5);
    let found = hits(&reader.snapshot(), "c", "one");
    assert_eq!(found.len(), 3, "the second one replayed a: {found:?}");
}

/// Another writer's manifest at the key of this one's commit: a known failure, not an unknown outcome.
#[test]
fn a_commit_whose_key_is_taken_is_fenced() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    let other = net.clone();
    let base: Manifest = db.manifest().clone();
    net.stall(2, move || {
        let taken = base.apply(&ManifestDiff {
            fence_token: Some(2),
            ..ManifestDiff::default()
        });
        let bytes = Bytes::from(taken.unwrap().encode().unwrap());
        let key = Key::new(manifest_key(3)).unwrap();
        let made = other.store.put_if_absent(&key, bytes).unwrap();
        assert_eq!(made, PutOutcome::Created);
    });
    let error = db.commit().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::Fenced { object } if *object == manifest_key(3)),
        "{error:?}"
    );
    assert!(db.is_poisoned());
}

#[test]
fn a_store_without_a_strong_listing_has_no_writer() {
    let net = Net::new();
    net.without_strong_list();
    let error = RemoteWriter::create(net.clone(), options(), remote(&net)).unwrap_err();
    assert!(
        matches!(
            error,
            DatabaseError::Lease(LeaseError::Unsupported { op: Op::List, .. })
        ),
        "{error:?}"
    );
    assert_eq!(net.calls(), 0);
}

/// An open that fails gives its lease back, so the next one need not wait, and has committed nothing.
#[test]
fn a_failed_open_releases_the_lease() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    db.commit().unwrap();
    db.close().unwrap();
    let segment = Key::new(net.keys("segments/")[0].clone()).unwrap();
    let bytes = net.store.get(&segment).unwrap();
    net.store.delete(&segment).unwrap();
    let error = open(&net).unwrap_err();
    assert!(
        matches!(error, DatabaseError::MissingObject { seq: 3, .. }),
        "{error:?}"
    );
    assert_eq!(net.keys("manifests/").len(), 3);
    let _ = net.store.put_if_absent(&segment, bytes).unwrap();
    assert_eq!(open(&net).unwrap().fence_token(), 3);
}

/// A merge whose input the store does not answer for is planned again; the third time it is given up.
#[test]
fn a_merge_whose_read_fails_is_tried_again() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    db.commit().unwrap();
    db.close().unwrap();
    // Opened from the store, so its blocks are read from there.
    let mut db = open(&net).unwrap();
    put(&mut db, "b", "one");
    db.commit().unwrap();
    for _ in 0..3 {
        net.fate(0, Fate::Dropped);
        let failed = db.merge_step().unwrap();
        assert!(
            matches!(failed[..], [MergeOutcome::Failed { .. }]),
            "{failed:?}"
        );
    }
    let calls = net.calls();
    assert!(db.merge_step().unwrap().is_empty(), "given up");
    assert_eq!(net.calls(), calls);
    // A new writer plans it again, and two failures are not too many.
    db.close().unwrap();
    let mut db = open(&net).unwrap();
    for _ in 0..2 {
        net.fate(0, Fate::Dropped);
        let failed = db.merge_step().unwrap();
        assert!(
            matches!(failed[..], [MergeOutcome::Failed { .. }]),
            "{failed:?}"
        );
    }
    let merged = db.merge_step().unwrap();
    assert!(
        matches!(merged[..], [MergeOutcome::Committed { .. }]),
        "{merged:?}"
    );
    assert_eq!(hits(&reader(&net).snapshot(), "c", "one").len(), 2);
}

/// A store that fails for good is not asked again: a missing bucket stays missing.
#[test]
fn a_merge_that_meets_a_permanent_error_is_given_up_at_once() {
    for fate in [Fate::Broken, Fate::Denied] {
        let net = Net::new();
        let mut db = with_collection(&net);
        put(&mut db, "a", "one");
        db.commit().unwrap();
        db.close().unwrap();
        let mut db = open(&net).unwrap();
        put(&mut db, "b", "one");
        db.commit().unwrap();
        net.fate(0, fate);
        let failed = db.merge_step().unwrap();
        assert!(
            matches!(failed[..], [MergeOutcome::Failed { .. }]),
            "{failed:?}"
        );
        let calls = net.calls();
        assert!(db.merge_step().unwrap().is_empty(), "{fate:?}: given up");
        assert_eq!(net.calls(), calls, "{fate:?}");
    }
}

/// A merged segment that got a sidecar when its merge was committed can be merged again at once.
#[test]
fn a_merged_segment_with_a_sidecar_is_merged_again() {
    let net = Net::new();
    let mut db = with_collection(&net);
    for (id, other) in [("a", "b"), ("c", "d")] {
        put(&mut db, id, "one");
        put(&mut db, other, "one");
        db.commit().unwrap();
    }
    db.hold_merges(true);
    assert!(db.merge_step().unwrap().is_empty());
    db.delete("c", "a", Durability::Buffered).unwrap();
    db.commit().unwrap();
    let merged = db.release_merge().unwrap();
    assert!(
        matches!(merged, Some(MergeOutcome::Committed { reapplied: 1, .. })),
        "{merged:?}"
    );
    db.hold_merges(false);
    put(&mut db, "e", "one");
    db.commit().unwrap();
    let merged = db.finish_merges().unwrap();
    assert!(
        matches!(merged[..], [MergeOutcome::Committed { .. }]),
        "{merged:?}"
    );
    assert_eq!(hits(&reader(&net).snapshot(), "c", "one").len(), 4);
}

/// A segment id drawn twice never overwrites: the second writer of the key stops.
#[test]
fn an_upload_never_replaces_another_object() {
    let net = Net::new();
    let seeded = || DatabaseOptions {
        segment_ids: SegmentIds::seeded(5),
        ..options()
    };
    let mut db = RemoteWriter::create(net.clone(), seeded(), remote(&net)).unwrap();
    db.create_collection(schema("c")).unwrap();
    put(&mut db, "a", "one");
    net.down(1, Fate::Dropped);
    assert!(db.commit().is_err());
    net.up();
    db.close().unwrap();
    let before = net
        .store
        .get(&Key::new(net.keys("segments/")[0].clone()).unwrap());
    let mut db = RemoteWriter::open(net.clone(), seeded(), remote(&net)).unwrap();
    put(&mut db, "b", "two");
    let error = db.commit().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::Fenced { object } if object.starts_with("segments/c/")),
        "{error:?}"
    );
    let after = net
        .store
        .get(&Key::new(net.keys("segments/")[0].clone()).unwrap());
    assert_eq!(before.unwrap(), after.unwrap());
}

/// A reader that follows sees each commit, whichever writer made it, and never goes back.
#[test]
fn a_reader_follows_from_one_writer_to_the_next() {
    let net = Net::new();
    let mut db = with_collection(&net);
    let reader = reader(&net);
    put(&mut db, "a", "one");
    db.commit().unwrap();
    assert!(matches!(
        reader.refresh().unwrap(),
        Refreshed::Incremental { seq: 3, .. }
    ));
    db.close().unwrap();
    let db = open(&net).unwrap();
    assert!(matches!(
        reader.refresh().unwrap(),
        Refreshed::Incremental { seq: 4, .. }
    ));
    assert_eq!(*reader.manifest(), *db.manifest());
}
