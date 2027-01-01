//! A database read from an object store (SPEC §10.4 step 4, ROADMAP 12.3.3, 12.3.7). No remote writer exists yet, so
//! [`Mirror`] publishes each commit of a local database as the objects and the manifest a remote writer would leave.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)]
#![allow(clippy::result_large_err)] // Tests: `DatabaseError` is returned as the engine returns it.

use core::ops::Range;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use persia_engine::db::{
    Database, DatabaseError, DatabaseOptions, ReadOnlyOptions, Refreshed, RemoteDatabase, Snapshot,
};
use persia_engine::document::{Document, Value};
use persia_engine::manifest::{CollectionDiff, Location, Manifest, ManifestDiff, SegmentEntry};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder, TextOptions};
use persia_engine::segment::ReadError;
use persia_engine::wal::Durability;
use persia_format::ByteSource;
use persia_storage::container::sim::SimFile;
use persia_storage::memory::MemoryStorage;
use persia_storage::retry::ManualClock;
use persia_storage::{
    Capabilities, Error as StorageError, ErrorKind, Key, KeyPrefix, ObjectMeta, Op, PutOutcome,
    Result as StorageResult, Storage,
};

const IDS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

fn schema(name: &str) -> CollectionSchema {
    SchemaBuilder::new(name)
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap()
}

fn key(key: &str) -> Key {
    Key::new(key).unwrap()
}

fn manifest_key(seq: u64) -> Key {
    key(&format!("manifests/{seq:020}.mf"))
}

fn object(mut entry: SegmentEntry) -> SegmentEntry {
    entry.location = Location::Object;
    if let Some(t) = &mut entry.tombstones {
        t.location = Location::Object;
    }
    entry
}

/// A local writer whose commits are published to a store.
struct Mirror {
    db: Database<SimFile>,
    local: Manifest,
    remote: Manifest,
    store: Arc<MemoryStorage>,
}

impl Mirror {
    fn new() -> Self {
        let db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default()).unwrap();
        let local = db.manifest().clone();
        Self {
            db,
            local,
            remote: Manifest::empty(),
            store: Arc::new(MemoryStorage::new()),
        }
    }

    fn with_collection() -> Self {
        let mut mirror = Self::new();
        mirror.db.create_collection(schema("c")).unwrap();
        mirror.publish(1);
        mirror
    }

    /// Publishes the local state, one commit after the last one published, under fence token `token`.
    fn publish(&mut self, token: u64) {
        self.upload();
        self.commit(token);
    }

    fn upload(&self) {
        let objects = self.db.objects();
        for meta in objects.list(&KeyPrefix::new("").unwrap()).unwrap() {
            let name = meta.key.as_str();
            if name.starts_with("segments/") || name.starts_with("tombstones/") {
                let bytes = objects.get(&meta.key).unwrap();
                let _ = self.store.put_if_absent(&meta.key, bytes).unwrap();
            }
        }
    }

    fn commit(&mut self, token: u64) {
        let next = self.db.manifest().clone();
        let mut diff = self.local.diff(&next).unwrap();
        diff.fence_token = Some(token);
        diff.wal_start = None;
        for change in diff.collections.values_mut() {
            match change {
                CollectionDiff::Create { segments, .. } => {
                    for entry in segments {
                        *entry = object(*entry);
                    }
                }
                CollectionDiff::Change(change) => {
                    for entry in change.added.iter_mut().chain(&mut change.updated) {
                        *entry = object(*entry);
                    }
                }
                CollectionDiff::Drop => {}
            }
        }
        self.remote = self.remote.apply(&diff).unwrap();
        self.local = next;
        let bytes = Bytes::from(self.remote.encode().unwrap());
        let put = self
            .store
            .put_if_absent(&manifest_key(self.remote.seq()), bytes);
        assert_eq!(put.unwrap(), PutOutcome::Created);
    }

    fn put(&mut self, id: &str, text: &str) {
        let schema = self.db.manifest().collection("c").unwrap().schema().clone();
        let body = schema.field("body").unwrap().id();
        let doc = Document::new(id).with(body, Value::String(text.into()));
        self.db.put("c", &doc, Durability::Buffered).unwrap();
    }

    fn flush(&mut self, token: u64) {
        self.db.commit().unwrap();
        self.publish(token);
    }

    fn open(&self) -> Result<RemoteDatabase, DatabaseError> {
        RemoteDatabase::open(self.store.clone(), &ReadOnlyOptions::new())
    }

    fn only_key(&self, prefix: &str) -> Key {
        let listed = self.store.list(&KeyPrefix::new(prefix).unwrap()).unwrap();
        assert_eq!(listed.len(), 1, "{prefix}: {listed:?}");
        listed[0].key.clone()
    }
}

/// The hits of a search for `word` in collection `c`: ids and scores, best first.
fn hits(snapshot: &Snapshot, word: &str) -> Vec<(String, f64)> {
    use persia_engine::db::Threads;
    use persia_engine::query::QueryLimits;
    use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
    let c = snapshot.collection("c").unwrap();
    let json = serde_json::json!({"q": word, "relax": false}).to_string();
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

/// Every document of every collection.
fn contents(snapshot: &Snapshot) -> Vec<(String, Vec<Option<Document>>)> {
    snapshot
        .collections()
        .map(|(name, c)| {
            let docs = IDS.iter().map(|id| c.get(id).unwrap()).collect();
            (name.to_owned(), docs)
        })
        .collect()
}

#[track_caller]
fn assert_same(mirror: &Mirror, reader: &RemoteDatabase) {
    assert_eq!(reader.seq(), mirror.remote.seq());
    assert_eq!(*reader.manifest(), mirror.remote);
    assert_eq!(
        contents(&reader.snapshot()),
        contents(&mirror.db.snapshot())
    );
    for word in ["one", "uno", "three", "four", "text"] {
        let found = hits(&reader.snapshot(), word);
        assert_eq!(found, hits(&mirror.db.snapshot(), word), "{word}");
    }
}

#[test]
fn an_empty_store_is_no_database() {
    let mirror = Mirror::new();
    assert!(matches!(mirror.open(), Err(DatabaseError::NoDatabase)));
    // Nor is one with uploads and no commit, or with keys that are no manifest's.
    mirror
        .store
        .put(&key("manifests/readme.txt"), Bytes::from_static(b"x"))
        .unwrap();
    let error = mirror.open().unwrap_err();
    assert!(matches!(error, DatabaseError::NoDatabase) && !error.is_corruption());
}

#[test]
fn a_reader_follows_every_kind_of_commit() {
    let mut m = Mirror::with_collection();
    let follower = m.open().unwrap();
    assert_same(&m, &follower);
    assert_eq!(follower.refresh().unwrap(), Refreshed::Unchanged);

    let step = |m: &Mirror, expected: fn(u64) -> Refreshed| {
        let before = follower.snapshot();
        let held = contents(&before);
        assert_eq!(follower.refresh().unwrap(), expected(m.remote.seq()));
        assert_same(m, &follower);
        // A fresh open shows the same, and a snapshot taken before keeps what it held.
        assert_same(m, &m.open().unwrap());
        assert_eq!(contents(&before), held);
    };
    let incremental = |seq| Refreshed::Incremental { seq, records: 0 };
    let reloaded = |seq| Refreshed::Reloaded { seq };

    for (id, text) in [("a", "one"), ("b", "two"), ("c", "three")] {
        m.put(id, text);
    }
    m.flush(1);
    step(&m, incremental);
    // An update and a delete: a second segment, and a sidecar for the first.
    m.put("a", "uno");
    m.db.delete("c", "b", Durability::Buffered).unwrap();
    m.flush(1);
    step(&m, incremental);
    // The sidecar's next version, under a later writer's token.
    m.db.delete("c", "c", Durability::Buffered).unwrap();
    m.put("d", "four");
    m.flush(5);
    step(&m, incremental);
    // A new collection, then a new field, then a drop.
    m.db.create_collection(schema("other")).unwrap();
    m.publish(5);
    step(&m, incremental);
    let evolved = SchemaBuilder::new("c")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("note", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    m.db.evolve_collection(&evolved).unwrap();
    m.publish(5);
    step(&m, reloaded);
    m.put("e", "five");
    m.flush(5);
    step(&m, incremental);
    m.db.drop_collection("other").unwrap();
    m.publish(5);
    step(&m, reloaded);
}

#[test]
fn commits_missed_in_between_are_skipped() {
    let mut m = Mirror::with_collection();
    let reader = m.open().unwrap();
    for id in IDS {
        m.put(id, "text");
        m.flush(1);
    }
    let seq = m.remote.seq();
    assert_eq!(
        reader.refresh().unwrap(),
        Refreshed::Incremental { seq, records: 0 }
    );
    assert_eq!(hits(&reader.snapshot(), "text").len(), IDS.len());
    assert_same(&m, &reader);
}

/// A log object is not read: what was acknowledged after the last commit is not shown (ROADMAP 12.3.4).
#[test]
fn only_commits_are_shown() {
    let mut m = Mirror::with_collection();
    m.put("a", "one");
    m.flush(1);
    m.store
        .put(
            &key("wal/00000000000000000001.wal"),
            Bytes::from_static(b"?"),
        )
        .unwrap();
    assert_same(&m, &m.open().unwrap());
}

#[test]
fn a_reader_never_goes_back() {
    let mut m = Mirror::with_collection();
    m.flush(3);
    m.put("a", "one");
    m.flush(3);
    let reader = m.open().unwrap();
    let shown = (m.remote.seq(), 3);
    let newest = manifest_key(shown.0);
    let bytes = m.store.get(&newest).unwrap();

    // A lower seq under the same token, then no manifest at all.
    m.store.delete(&newest).unwrap();
    for (found_seq, found_token) in [(shown.0 - 1, 3), (0, 0)] {
        match reader.refresh().unwrap_err() {
            DatabaseError::WentBack {
                current_seq,
                current_token,
                found_seq: seq,
                found_token: token,
            } => {
                assert_eq!((current_seq, current_token), shown);
                assert_eq!((seq, token), (found_seq, found_token));
            }
            error => panic!("{error:?}"),
        }
        assert_eq!(reader.seq(), shown.0);
        for seq in 1..shown.0 {
            m.store.delete(&manifest_key(seq)).unwrap();
        }
    }

    // A higher seq under a lower token.
    m.store.put(&newest, bytes).unwrap();
    m.put("b", "two");
    m.db.commit().unwrap();
    m.upload();
    let (local, remote) = (m.local.clone(), m.remote.clone());
    let mut stale = Manifest::empty();
    while stale.seq() <= remote.seq() {
        let diff = ManifestDiff {
            fence_token: Some(2),
            ..Default::default()
        };
        stale = stale.apply(&diff).unwrap();
    }
    let stale_key = manifest_key(stale.seq());
    m.store
        .put(&stale_key, stale.encode().unwrap().into())
        .unwrap();
    let error = reader.refresh().unwrap_err();
    assert!(
        matches!(error, DatabaseError::WentBack { found_token: 2, .. }),
        "{error:?}"
    );
    assert!(!error.is_corruption());

    // The reader goes on once the store is right again.
    m.store.delete(&stale_key).unwrap();
    (m.local, m.remote) = (local, remote);
    m.commit(3);
    reader.refresh().unwrap();
    assert_same(&m, &reader);
}

#[test]
fn a_damaged_or_misplaced_manifest_is_corruption() {
    let mut m = Mirror::with_collection();
    m.put("a", "one");
    m.flush(1);
    let reader = m.open().unwrap();
    let good = m.remote.encode().unwrap();
    let seq = m.remote.seq();

    let mut damaged = good.clone();
    damaged[20] ^= 1;
    let local = m.db.manifest().clone().encode().unwrap();
    for (at, bytes) in [
        (seq + 1, damaged),
        (seq + 1, good),                          // its seq is not the key's
        (m.db.manifest().seq(), local),           // frame locations
        (seq + 1, vec![0; 64 * 1024 * 1024 + 1]), // over the limit
        (seq + 1, Vec::new()),
    ] {
        let at = manifest_key(at);
        let before = m.store.get(&at).ok();
        m.store.put(&at, bytes.into()).unwrap();
        for error in [m.open().unwrap_err(), reader.refresh().unwrap_err()] {
            assert!(error.is_corruption(), "{error:?}");
        }
        assert_eq!(reader.seq(), seq);
        m.store.delete(&at).unwrap();
        if let Some(before) = before {
            m.store.put(&at, before).unwrap();
        }
    }
}

#[test]
fn a_lost_object_is_corruption() {
    let mut m = Mirror::with_collection();
    m.put("a", "one");
    m.put("b", "two");
    m.flush(1);
    m.db.delete("c", "b", Durability::Buffered).unwrap();
    m.flush(1);
    for prefix in ["segments/", "tombstones/"] {
        let lost = m.only_key(prefix);
        let bytes = m.store.get(&lost).unwrap();
        m.store.delete(&lost).unwrap();
        let error = m.open().unwrap_err();
        assert!(error.is_corruption());
        assert!(
            matches!(&error, DatabaseError::MissingObject { seq, object }
                if *seq == m.remote.seq() && object.contains(lost.as_str())),
            "{error:?}"
        );
        // Cut short, it is corrupt too.
        m.store.put(&lost, bytes.slice(..bytes.len() / 2)).unwrap();
        let error = m.open().unwrap_err();
        assert!(error.is_corruption(), "{error:?}");
        m.store.put(&lost, bytes).unwrap();
    }
    assert_same(&m, &m.open().unwrap());
}

type Hook = Box<dyn FnOnce() -> StorageResult<()> + Send>;

/// A store that runs each hook in turn, before the next read of a key with its prefix; a hook's error is the read's.
struct Hooked {
    store: Arc<MemoryStorage>,
    hooks: Mutex<VecDeque<(&'static str, Hook)>>,
}

impl Hooked {
    fn over(m: &Mirror) -> Arc<Self> {
        Arc::new(Self {
            store: m.store.clone(),
            hooks: Mutex::default(),
        })
    }

    fn on(&self, prefix: &'static str, hook: impl FnOnce() -> StorageResult<()> + Send + 'static) {
        self.hooks
            .lock()
            .unwrap()
            .push_back((prefix, Box::new(hook)));
    }

    /// Whether every hook ran.
    fn done(&self) -> bool {
        self.hooks.lock().unwrap().is_empty()
    }

    fn reading(&self, key: &Key) -> StorageResult<()> {
        let hook = {
            let mut hooks = self.hooks.lock().unwrap();
            match hooks.front() {
                Some((prefix, _)) if key.as_str().starts_with(prefix) => hooks.pop_front(),
                _ => None,
            }
        };
        hook.map_or(Ok(()), |(_, run)| run())
    }
}

impl Storage for Hooked {
    fn get_range(&self, key: &Key, range: Range<u64>) -> StorageResult<ByteSource> {
        self.reading(key)?;
        self.store.get_range(key, range)
    }
    fn get(&self, key: &Key) -> StorageResult<Bytes> {
        self.reading(key)?;
        self.store.get(key)
    }
    fn put(&self, _: &Key, _: Bytes) -> StorageResult<()> {
        panic!("a reader never writes")
    }
    fn put_if_absent(&self, _: &Key, _: Bytes) -> StorageResult<PutOutcome> {
        panic!("a reader never writes")
    }
    fn list(&self, prefix: &KeyPrefix) -> StorageResult<Vec<ObjectMeta>> {
        self.store.list(prefix)
    }
    fn delete(&self, _: &Key) -> StorageResult<()> {
        panic!("a reader never deletes")
    }
    fn capabilities(&self) -> Capabilities {
        self.store.capabilities()
    }
}

/// A commit that replaces every document, then the deletion of all that only older manifests name.
fn overtake(m: &mut Mirror, text: &str) {
    let old: Vec<Key> = ["manifests/", "segments/", "tombstones/"]
        .iter()
        .flat_map(|p| m.store.list(&KeyPrefix::new(*p).unwrap()).unwrap())
        .map(|meta| meta.key)
        .collect();
    m.put("a", text);
    m.flush(1);
    for key in old {
        m.store.delete(&key).unwrap();
    }
}

/// The reader lists, then a writer commits and deletes what the listed manifest named: the reader takes the newer one,
/// whichever read finds it out, and again if that one is overtaken too.
#[test]
fn a_reader_overtaken_by_a_deletion_takes_the_newer_manifest() {
    for prefixes in [
        &["manifests/"][..],
        &["segments/"],
        &["tombstones/"],
        &["segments/", "manifests/", "segments/"],
    ] {
        for refresh in [false, true] {
            let mut m = Mirror::with_collection();
            let store = Hooked::over(&m);
            let early = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
            m.put("a", "one");
            m.put("b", "two");
            m.flush(1);
            m.db.delete("c", "b", Durability::Buffered).unwrap();
            m.flush(1);
            let shared = Arc::new(Mutex::new(m));
            for (i, prefix) in prefixes.iter().enumerate() {
                let writer = shared.clone();
                store.on(prefix, move || {
                    overtake(&mut writer.lock().unwrap(), &format!("text {i}"));
                    Ok(())
                });
            }
            let reader = if refresh {
                early.refresh().unwrap();
                early
            } else {
                RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap()
            };
            assert!(store.done(), "{prefixes:?}");
            assert_same(&shared.lock().unwrap(), &reader);
        }
    }
}

/// A store that fails is not a damaged database, and the class of its error survives wherever it struck.
#[test]
fn a_failing_store_keeps_its_error_class() {
    let mut m = Mirror::with_collection();
    let store = Hooked::over(&m);
    let early = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
    m.put("a", "one");
    m.put("b", "two");
    m.flush(1);
    m.db.delete("c", "b", Durability::Buffered).unwrap();
    m.flush(1);
    for prefix in ["manifests/", "segments/", "tombstones/"] {
        let fail = || {
            store.on(prefix, || {
                Err(StorageError::Transient {
                    op: Op::GetRange,
                    target: "x".into(),
                    source: "503".into(),
                })
            });
        };
        fail();
        let opened = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap_err();
        fail();
        for error in [opened, early.refresh().unwrap_err()] {
            let kind = match &error {
                DatabaseError::Storage(e) => e.kind(),
                DatabaseError::OpenSegment {
                    source: ReadError::Store { kind, .. },
                    ..
                } => *kind,
                error => panic!("{prefix}: {error:?}"),
            };
            assert_eq!(kind, ErrorKind::Transient);
            assert!(!error.is_corruption());
        }
    }
    early.refresh().unwrap();
    assert_same(&m, &early);
}

/// A refresh that stops part-way, by an error or a panic, changes nothing readers see, and the next one is right.
#[test]
fn a_refresh_that_stops_part_way_shows_nothing_of_it() {
    for panics in [false, true] {
        let mut m = Mirror::with_collection();
        m.put("a", "one");
        m.flush(1);
        let store = Hooked::over(&m);
        let reader = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
        let (seq, before) = (reader.seq(), contents(&reader.snapshot()));
        // Two new segments; the last one fails, after the other was opened.
        for (id, text) in [("a", "uno"), ("b", "two")] {
            m.put(id, text);
            m.flush(1);
        }
        let last = m.remote.collection("c").unwrap().segments().last().copied();
        let last = m
            .store
            .list(&KeyPrefix::new("segments/c/").unwrap())
            .unwrap()
            .into_iter()
            .find(|meta| meta.key.as_str().contains(&last.unwrap().id.to_string()))
            .unwrap()
            .key;
        let bytes = m.store.get(&last).unwrap();
        if panics {
            let name: &'static str = Box::leak(last.as_str().to_owned().into_boxed_str());
            store.on(name, || panic!("injected"));
            let refresh = std::panic::AssertUnwindSafe(|| reader.refresh());
            assert!(std::panic::catch_unwind(refresh).is_err());
        } else {
            m.store.put(&last, bytes.slice(..8)).unwrap();
            assert!(reader.refresh().unwrap_err().is_corruption());
            m.store.put(&last, bytes).unwrap();
        }
        assert_eq!(reader.seq(), seq);
        assert_eq!(contents(&reader.snapshot()), before);
        let seq = m.remote.seq();
        let expected = if panics {
            Refreshed::Reloaded { seq }
        } else {
            Refreshed::Incremental { seq, records: 0 }
        };
        assert_eq!(reader.refresh().unwrap(), expected);
        assert_same(&m, &reader);
    }
}

/// An idle refresh reads no object; another manifest put under the `seq` shown is taken.
#[test]
fn an_idle_refresh_only_lists_and_a_replaced_manifest_is_seen() {
    let clock = Arc::new(ManualClock::new(std::time::SystemTime::UNIX_EPOCH));
    let mut m = Mirror::with_collection();
    m.store = Arc::new(MemoryStorage::with_clock(clock.clone()));
    (m.local, m.remote) = (Manifest::empty(), Manifest::empty());
    m.put("a", "one");
    m.db.commit().unwrap();
    m.publish(1);
    let store = Hooked::over(&m);
    let reader = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
    let idle = || {
        store.on("", || panic!("an idle refresh read an object"));
        assert_eq!(reader.refresh().unwrap(), Refreshed::Unchanged);
        store.hooks.lock().unwrap().clear();
    };
    idle();
    // Also after a refresh that took a commit.
    m.put("b", "two");
    m.flush(1);
    reader.refresh().unwrap();
    idle();

    clock.advance(Duration::from_secs(1));
    let newest = manifest_key(m.remote.seq());
    // The same bytes again: another copy, whose other objects may differ. Then idle again.
    m.store.put(&newest, m.store.get(&newest).unwrap()).unwrap();
    let seq = m.remote.seq();
    assert_eq!(reader.refresh().unwrap(), Refreshed::Reloaded { seq });
    assert_same(&m, &reader);
    idle();
    let mut empty = Manifest::empty();
    while empty.seq() < m.remote.seq() {
        let diff = ManifestDiff {
            fence_token: Some(1),
            ..ManifestDiff::default()
        };
        empty = empty.apply(&diff).unwrap();
    }
    m.store
        .put(&newest, empty.encode().unwrap().into())
        .unwrap();
    clock.advance(Duration::from_secs(1));
    assert_eq!(
        reader.refresh().unwrap(),
        Refreshed::Reloaded { seq: empty.seq() }
    );
    assert_eq!(*reader.manifest(), empty);
}

/// A manifest over the size limit is refused from its listed size: it is never downloaded.
#[test]
fn an_oversized_manifest_is_not_downloaded() {
    let m = Mirror::with_collection();
    let huge = manifest_key(m.remote.seq() + 1);
    m.store.put(&huge, vec![0; (64 << 20) + 1].into()).unwrap();
    let store = Hooked::over(&m);
    store.on("manifests/", || panic!("the manifest was read"));
    let error = RemoteDatabase::open(store, &ReadOnlyOptions::new()).unwrap_err();
    assert!(error.is_corruption(), "{error:?}");
}

/// Verification reads a segment's whole object, which has to be as long as its manifest entry says.
#[test]
fn verification_reads_the_whole_object() {
    let mut m = Mirror::with_collection();
    m.put("a", "one");
    m.flush(1);
    let verify = |m: &Mirror| {
        let snapshot = m.open().unwrap().snapshot();
        snapshot.collection("c").unwrap().segments()[0].verify()
    };
    verify(&m).unwrap();
    let segment = m.only_key("segments/");
    let mut longer = m.store.get(&segment).unwrap().to_vec();
    longer.push(0);
    m.store.put(&segment, longer.into()).unwrap();
    assert!(verify(&m).unwrap_err().is_corruption());
}

/// Two copies of a database can have equal manifests and different tombstones (a restore, then another delete).
#[test]
fn a_restored_copy_with_an_equal_manifest_is_reloaded() {
    let clock = Arc::new(ManualClock::new(std::time::SystemTime::UNIX_EPOCH));
    let history = |deleted: &str| {
        let mut m = Mirror::with_collection();
        m.put("a", "one");
        m.put("b", "two");
        m.flush(1);
        m.db.delete("c", deleted, Durability::Buffered).unwrap();
        m.flush(1);
        m
    };
    let (first, second) = (history("a"), history("b"));
    let store = Arc::new(MemoryStorage::with_clock(clock.clone()));
    let restore = |from: &Mirror| {
        for meta in from.store.list(&KeyPrefix::new("").unwrap()).unwrap() {
            let bytes = from.store.get(&meta.key).unwrap();
            store.put(&meta.key, bytes).unwrap();
        }
        clock.advance(Duration::from_secs(1));
    };
    restore(&first);
    let reader = RemoteDatabase::open(store.clone(), &ReadOnlyOptions::new()).unwrap();
    assert_same(&first, &reader);
    restore(&second);
    reader.refresh().unwrap();
    assert_same(&second, &reader);
}

/// Without times in the listing an idle refresh reads the manifest, and nothing else.
#[test]
fn a_store_without_times_refreshes_too() {
    let mut m = Mirror::with_collection();
    m.put("a", "one");
    m.flush(1);
    let store = Arc::new(Timeless(m.store.clone()));
    let reader = RemoteDatabase::open(store, &ReadOnlyOptions::new()).unwrap();
    assert_eq!(reader.refresh().unwrap(), Refreshed::Unchanged);
    m.put("b", "two");
    m.flush(1);
    reader.refresh().unwrap();
    assert_same(&m, &reader);
}

/// A store whose listings have no times.
struct Timeless(Arc<MemoryStorage>);

impl Storage for Timeless {
    fn get_range(&self, key: &Key, range: Range<u64>) -> StorageResult<ByteSource> {
        self.0.get_range(key, range)
    }
    fn get(&self, key: &Key) -> StorageResult<Bytes> {
        self.0.get(key)
    }
    fn put(&self, key: &Key, data: Bytes) -> StorageResult<()> {
        self.0.put(key, data)
    }
    fn put_if_absent(&self, key: &Key, data: Bytes) -> StorageResult<PutOutcome> {
        self.0.put_if_absent(key, data)
    }
    fn list(&self, prefix: &KeyPrefix) -> StorageResult<Vec<ObjectMeta>> {
        let mut listed = self.0.list(prefix)?;
        for meta in &mut listed {
            meta.last_modified = None;
        }
        Ok(listed)
    }
    fn delete(&self, key: &Key) -> StorageResult<()> {
        self.0.delete(key)
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
}
