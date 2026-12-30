//! A container moved, removed, replaced, cut or grown under its writer (ROADMAP 13.0.26; SPEC §4.5.3).
//!
//! Invariants:
//! 1. Every write that promises to last is refused: an `Fsync` put, batch or delete, every commit, a schema change, a
//!    merge round, a compaction. `Buffered` and `Async` writes are taken.
//! 2. A refusal writes nothing, to the open file or to one that took its path, and does not poison: reads go on.
//! 3. Once the path names the file again, writing goes on, and what was acknowledged before, between and after is there
//!    after a reopen, and, for what is durable, after a crash at the refusal.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::result_large_err,
    missing_docs
)] // Tests: inputs are fixed.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use persia_engine::db::{
    CompactionOptions, Database, DatabaseError, DatabaseOptions, ManualClock, SegmentIds,
};
use persia_engine::document::Document;
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder};
use persia_engine::wal::Durability;
use persia_storage::container::sim::CrashLoss;
use persia_storage::container::{Container, ContainerFile, Error, Mode};
use persia_storage::vfs::sim::{SimFs, SimFsFile};
use persia_storage::vfs::{DirEntry, EntryKind, Vfs};

const PATH: &str = "/db.persia";
const ASIDE: &str = "/aside.persia";

type Db = Database<SimFsFile>;

fn schema(name: &str) -> CollectionSchema {
    SchemaBuilder::new(name)
        .field("n", FieldKind::I64 { stored: true })
        .build()
        .unwrap()
}

fn evolved() -> CollectionSchema {
    SchemaBuilder::new("a")
        .field("n", FieldKind::I64 { stored: true })
        .field("m", FieldKind::I64 { stored: true })
        .build()
        .unwrap()
}

fn options(clock: &Arc<ManualClock>) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::clone(clock) as _,
        segment_ids: SegmentIds::seeded(26),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 2,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        compaction: CompactionOptions {
            automatic: false,
            ..CompactionOptions::default()
        },
        ..DatabaseOptions::default()
    }
}

fn clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_700_000_000_000_000))
}

fn vfs(fs: &SimFs) -> Arc<dyn Vfs<File = SimFsFile>> {
    Arc::new(fs.clone())
}

fn create_with(fs: &SimFs, options: DatabaseOptions) -> Db {
    let container = Container::create_in(vfs(fs), PATH).unwrap();
    let mut db = Database::create_container(container, options).unwrap();
    db.create_collection(schema("a")).unwrap();
    db
}

fn open(fs: &SimFs) -> Db {
    let container = Container::open_in(vfs(fs), PATH, Mode::ReadWrite).unwrap();
    Database::open_container(container, options(&clock())).unwrap()
}

fn has(db: &Db, id: &str) -> bool {
    let snapshot = db.snapshot();
    snapshot.collection("a").unwrap().get(id).unwrap().is_some()
}

fn put(db: &mut Db, id: &str, durability: Durability) -> Result<(), DatabaseError> {
    db.put("a", &Document::new(id), durability)
}

/// What is done to the file, and undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Moved,
    Replaced,
    Cut,
    Grown,
}

const CHANGES: [Change; 4] = [Change::Moved, Change::Replaced, Change::Cut, Change::Grown];

const STRANGER: &[u8] = b"another program's file";

impl Change {
    /// Makes the change; what undoes it.
    fn make(self, fs: &SimFs) -> Undo {
        let whole = fs.read(Path::new(PATH)).unwrap();
        match self {
            Self::Moved | Self::Replaced => {
                fs.rename(Path::new(PATH), Path::new(ASIDE)).unwrap();
                if self == Self::Replaced {
                    let file = fs.create_new(Path::new(PATH)).unwrap();
                    file.write_all_at(STRANGER, 0).unwrap();
                }
            }
            Self::Cut | Self::Grown => {
                let len = whole.len() as u64;
                let len = if self == Self::Cut { len - 1 } else { len + 1 };
                fs.open(Path::new(PATH), true)
                    .unwrap()
                    .set_len(len)
                    .unwrap();
            }
        }
        Undo {
            change: self,
            whole,
        }
    }

    fn is(self, e: &DatabaseError) -> bool {
        match self {
            Self::Moved | Self::Replaced => {
                matches!(e, DatabaseError::Container(Error::Moved { path }) if path == Path::new(PATH))
            }
            Self::Cut | Self::Grown => {
                e.is_corruption()
                    && matches!(e, DatabaseError::Container(Error::LengthChanged { end, len })
                        if if self == Self::Cut { len + 1 == *end } else { *len == end + 1 })
            }
        }
    }
}

struct Undo {
    change: Change,
    whole: Vec<u8>,
}

impl Undo {
    fn undo(self, fs: &SimFs) {
        if matches!(self.change, Change::Moved | Change::Replaced) {
            fs.rename(Path::new(ASIDE), Path::new(PATH)).unwrap();
        } else {
            let file = fs.open(Path::new(PATH), true).unwrap();
            file.set_len(self.whole.len() as u64).unwrap();
            file.write_all_at(&self.whole, 0).unwrap();
        }
    }
}

/// Invariants 1 and 2 over every write, for every change; then 3.
#[test]
fn every_write_that_lasts_is_refused_and_nothing_is_written() {
    type Write = (&'static str, fn(&mut Db) -> Result<(), DatabaseError>);
    let writes: [Write; 10] = [
        ("put", |db| put(db, "refused", Durability::Fsync)),
        ("put_batch", |db| {
            let docs = [Document::new("refused"), Document::new("refused2")];
            db.put_batch("a", &docs, Durability::Fsync)
        }),
        ("delete", |db| db.delete("a", "kept", Durability::Fsync)),
        ("commit", |db| db.commit().map(drop)),
        ("create", |db| db.create_collection(schema("b")).map(drop)),
        ("evolve", |db| db.evolve_collection(&evolved()).map(drop)),
        ("drop", |db| db.drop_collection("a").map(drop)),
        ("merge", |db| db.merge_step().map(drop)),
        ("compact", |db| db.compact().map(drop)),
        ("finish_merges", |db| db.finish_merges().map(drop)),
    ];
    for change in CHANGES {
        // With an operation to flush, and with none: a commit with nothing to do is refused too.
        for pending in [true, false] {
            let fs = SimFs::new();
            let mut db = create_with(&fs, options(&clock()));
            put(&mut db, "kept", Durability::Fsync).unwrap();
            db.commit().unwrap();
            put(&mut db, "kept2", Durability::Fsync).unwrap();
            if !pending {
                db.commit().unwrap();
            }
            let seq = db.snapshot().seq();
            let undo = change.make(&fs);
            let (files, mutations) = (fs.files(), fs.mutations());
            for (name, write) in &writes {
                let what = format!("{change:?}, pending {pending}: {name}");
                let e = write(&mut db).unwrap_err();
                assert!(change.is(&e), "{what}: {e:?}");
                assert!(!db.is_poisoned(), "{what}");
                assert_eq!(fs.mutations(), mutations, "{what}: the disk was touched");
                assert!(fs.files() == files, "{what}: a file changed");
                assert_eq!(db.snapshot().seq(), seq, "{what}");
                assert!(has(&db, "kept") && has(&db, "kept2"), "{what}");
                assert!(!has(&db, "refused") && !has(&db, "refused2"), "{what}");
            }
            assert_eq!(db.compaction_stats().failed, 0, "no copy was begun");
            // An unknown collection and a taken name are still what they are.
            let e = db.delete("nope", "x", Durability::Fsync).unwrap_err();
            assert!(matches!(e, DatabaseError::NoSuchCollection { .. }), "{e:?}");
            let e = db.create_collection(schema("a")).unwrap_err();
            assert!(matches!(e, DatabaseError::CollectionExists { .. }), "{e:?}");

            undo.undo(&fs);
            put(&mut db, "after", Durability::Fsync).unwrap();
            assert!(db.commit().unwrap() > seq);
            drop(db);
            let db = open(&fs);
            for id in ["kept", "kept2", "after"] {
                assert!(has(&db, id), "{change:?}: {id}");
            }
            assert!(!has(&db, "refused"));
        }
    }
}

/// `Buffered` and `Async` writes do not promise to last, so they are taken while the file is away, and a commit after
/// it is back keeps them.
#[test]
fn writes_that_do_not_promise_to_last_are_taken() {
    let fs = SimFs::new();
    let mut db = create_with(&fs, options(&clock()));
    let undo = Change::Moved.make(&fs);
    put(&mut db, "buffered", Durability::Buffered).unwrap();
    put(&mut db, "async", Durability::Async).unwrap();
    db.put_batch("a", &[], Durability::Fsync).unwrap();
    assert!(has(&db, "buffered") && has(&db, "async"));
    assert!(Change::Moved.is(&db.commit().unwrap_err()));
    undo.undo(&fs);
    db.commit().unwrap();
    drop(db);
    let db = open(&fs);
    assert!(has(&db, "buffered") && has(&db, "async"));
}

/// A tick is refused once a commit is due, and only then; the next one after the file is back commits.
#[test]
fn a_due_tick_is_refused_until_the_file_is_back() {
    let fs = SimFs::new();
    let clock = clock();
    let mut db = create_with(&fs, options(&clock));
    put(&mut db, "x", Durability::Fsync).unwrap();
    let undo = Change::Moved.make(&fs);
    assert_eq!(db.tick().unwrap(), None);
    clock.advance(Duration::from_secs(120));
    for _ in 0..3 {
        assert!(Change::Moved.is(&db.tick().unwrap_err()));
        assert!(!db.is_poisoned());
    }
    undo.undo(&fs);
    assert!(db.tick().unwrap().is_some());
}

/// A batch refused by a flush inside it (its memtable fills, whatever its durability): the documents before stay as
/// `Buffered` ones do, visible and not written, and the next commit makes them durable.
#[test]
fn a_flush_inside_a_batch_is_refused_and_keeps_the_documents_before() {
    for durability in [Durability::Buffered, Durability::Async] {
        for change in CHANGES {
            let fs = SimFs::new();
            let mut options = options(&clock());
            options.policy.flush.memtable_bytes = 16 << 10;
            let mut db = create_with(&fs, options);
            let undo = change.make(&fs);
            let mutations = fs.mutations();
            let docs: Vec<Document> = (0..5000)
                .map(|i| Document::new(format!("d{i:04}")))
                .collect();
            let e = db.put_batch("a", &docs, durability).unwrap_err();
            assert!(change.is(&e), "{change:?}: {e:?}");
            assert!(!db.is_poisoned());
            assert_eq!(fs.mutations(), mutations, "{change:?}: nothing was written");
            let kept = docs.iter().take_while(|d| has(&db, d.id())).count();
            assert!((1..docs.len()).contains(&kept), "{kept}");
            assert!(docs.iter().skip(kept).all(|d| !has(&db, d.id())));
            // Full, so every further write asks for the flush.
            assert!(change.is(&put(&mut db, "more", durability).unwrap_err()));
            let e = db.delete("a", "d0000", durability).unwrap_err();
            assert!(change.is(&e));
            undo.undo(&fs);
            db.commit().unwrap();
            drop(db);
            let db = open(&fs);
            assert!(docs.iter().take(kept).all(|d| has(&db, d.id())));
        }
    }
}

/// A finished merge is not lost to a refused round: it is committed by the round after the file is back.
#[test]
fn a_merge_in_flight_waits_for_the_file() {
    let fs = SimFs::new();
    let mut db = create_with(&fs, options(&clock()));
    for id in ["x", "y"] {
        put(&mut db, id, Durability::Fsync).unwrap();
        db.commit().unwrap();
    }
    let segments = |db: &Db| db.snapshot().collection("a").unwrap().segments().len();
    assert_eq!(segments(&db), 2);
    db.hold_merges(true);
    db.merge_step().unwrap();
    assert_eq!(db.merges_running(), 1);
    db.hold_merges(false);
    let undo = Change::Moved.make(&fs);
    for _ in 0..2 {
        assert!(Change::Moved.is(&db.merge_step().unwrap_err()));
        assert_eq!((db.merges_running(), segments(&db)), (1, 2));
    }
    undo.undo(&fs);
    assert_eq!(db.merge_step().unwrap().len(), 1);
    assert_eq!(segments(&db), 1);
    assert!(has(&db, "x") && has(&db, "y"));
}

/// Invariant 3 across a crash: right after a refused put, commit and batch, everything acknowledged with `Fsync` before
/// the change is in the file, wherever it is, and nothing refused is.
#[test]
fn a_crash_after_a_refusal_keeps_what_was_acknowledged() {
    let losses = [CrashLoss::All, CrashLoss::Nothing]
        .into_iter()
        .chain((0..16).map(CrashLoss::Seeded));
    for loss in losses {
        for change in CHANGES {
            let fs = SimFs::new();
            let mut db = create_with(&fs, options(&clock()));
            put(&mut db, "committed", Durability::Fsync).unwrap();
            db.commit().unwrap();
            put(&mut db, "logged", Durability::Fsync).unwrap();
            put(&mut db, "buffered", Durability::Buffered).unwrap();
            let undo = change.make(&fs);
            fs.sync_dir(Path::new("/")).unwrap();
            assert!(put(&mut db, "refused", Durability::Fsync).is_err());
            assert!(db.commit().is_err());
            let after = fs.crash(loss);
            // The operator puts the file back; what was cut is given back too.
            undo.undo(&after);
            let db = open(&after);
            let what = format!("{change:?}, {loss:?}");
            assert!(has(&db, "committed") && has(&db, "logged"), "{what}");
            assert!(!has(&db, "refused") && !has(&db, "buffered"), "{what}");
        }
    }
}

/// How the [`Scripted`] file system behaves from now on.
#[derive(Debug, Default)]
struct Script {
    /// The next rename reports an error: after it happened (`Some(true)`), or without it.
    rename: Mutex<Option<bool>>,
    /// After this many more answers, no path names the file asked about.
    away_after: Mutex<Option<u32>>,
    /// After this many more answers, no path can be looked up.
    blind_after: Mutex<Option<u32>>,
}

/// A [`SimFs`] with one lie at a time.
#[derive(Debug, Clone)]
struct Scripted {
    fs: SimFs,
    script: Arc<Script>,
}

impl Vfs for Scripted {
    type File = SimFsFile;
    fn open(&self, path: &Path, write: bool) -> io::Result<SimFsFile> {
        Vfs::open(&self.fs, path, write)
    }
    fn create_new(&self, path: &Path) -> io::Result<SimFsFile> {
        self.fs.create_new(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.fs.create_dir(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        match self.script.rename.lock().unwrap().take() {
            None => self.fs.rename(from, to),
            Some(happens) => {
                if happens {
                    self.fs.rename(from, to)?;
                }
                Err(io::Error::other("the rename's answer was lost"))
            }
        }
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.hard_link(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.fs.remove_file(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.fs.sync_dir(dir)
    }
    fn entry_kind(&self, path: &Path) -> io::Result<EntryKind> {
        self.fs.entry_kind(path)
    }
    fn is_dir(&self, path: &Path) -> io::Result<bool> {
        self.fs.is_dir(path)
    }
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.fs.read_dir(dir)
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.fs.canonicalize(path)
    }
    fn same_file(&self, file: &SimFsFile, path: &Path) -> io::Result<bool> {
        match self.script.away_after.lock().unwrap().as_mut() {
            Some(0) => return Ok(false),
            Some(more) => *more -= 1,
            None => {}
        }
        match self.script.blind_after.lock().unwrap().as_mut() {
            Some(0) => return Err(io::ErrorKind::PermissionDenied.into()),
            Some(more) => *more -= 1,
            None => {}
        }
        self.fs.same_file(file, path)
    }
    fn lock_beside(&self, path: &Path) -> io::Result<Option<SimFsFile>> {
        self.fs.lock_beside(path)
    }
}

fn scripted(options: DatabaseOptions) -> (Scripted, Db) {
    let vfs = Scripted {
        fs: SimFs::new(),
        script: Arc::default(),
    };
    let container = Container::create_in(Arc::new(vfs.clone()), PATH).unwrap();
    let mut db = Database::create_container(container, options).unwrap();
    db.create_collection(schema("a")).unwrap();
    (vfs, db)
}

/// A compaction that cannot look its path up before the rename makes none (SPEC §4.6): nothing is in doubt, so its copy is
/// removed and the database writes on.
#[test]
fn a_compaction_that_cannot_look_its_path_up_changes_nothing() {
    for answers in [0, 1] {
        let (vfs, mut db) = scripted(options(&clock()));
        for _ in 0..3 {
            put(&mut db, "x", Durability::Fsync).unwrap();
            db.commit().unwrap();
        }
        *vfs.script.blind_after.lock().unwrap() = Some(answers);
        let e = db.compact().unwrap_err();
        assert!(
            matches!(&e, DatabaseError::Container(Error::Io { op: "stat", .. })),
            "{answers}: {e:?}"
        );
        assert!(!db.is_poisoned());
        assert_eq!(vfs.fs.files().len(), 1, "{answers}: no copy is left");
        // A look-up that fails is no answer: writes go on (SPEC §4.5.3).
        put(&mut db, "y", Durability::Fsync).unwrap();
        *vfs.script.blind_after.lock().unwrap() = None;
        db.compact().unwrap();
        assert!(has(&db, "x") && has(&db, "y"));
    }
}

/// A compaction's rename that reports an error (SPEC §4.6): if it happened, the database is on a file that no path names
/// any more and never will be, so it is poisoned and says so, rather than refuse every write as if someone had moved
/// the file. If it did not happen, the database writes on.
#[test]
fn a_compaction_whose_rename_reports_an_error() {
    for happened in [false, true] {
        let (vfs, mut db) = scripted(options(&clock()));
        for _ in 0..3 {
            put(&mut db, "x", Durability::Fsync).unwrap();
            db.commit().unwrap();
        }
        *vfs.script.rename.lock().unwrap() = Some(happened);
        let e = db.compact().unwrap_err();
        assert!(
            matches!(&e, DatabaseError::Container(Error::Io { op: "rename", .. })),
            "{happened}: {e:?}"
        );
        assert_eq!(db.is_poisoned(), happened);
        let next = put(&mut db, "y", Durability::Fsync);
        if happened {
            assert!(matches!(next, Err(DatabaseError::Poisoned)), "{next:?}");
        } else {
            next.unwrap();
        }
        assert_eq!(vfs.fs.files().len(), 1, "{happened}: no copy is left");
        drop(db);
        let container = Container::open_in(Arc::new(vfs), PATH, Mode::ReadWrite).unwrap();
        let db = Database::open_container(container, options(&clock())).unwrap();
        assert!(has(&db, "x"), "{happened}: whichever file the path names");
        assert_eq!(has(&db, "y"), !happened);
    }
}

/// The file goes away while a merge runs or is waited for, after the round's first look at it: the finished merge is not
/// committed and not lost, by each call that commits merges.
#[test]
fn a_merge_that_finishes_after_the_file_went_away_waits() {
    type Step = fn(&mut Db) -> Result<usize, DatabaseError>;
    let steps: [(&str, usize, bool, u32, Step); 3] = [
        // The merge runs inline, inside the step.
        ("merge_step", 0, false, 1, |db| {
            db.merge_step().map(|o| o.len())
        }),
        // Held, so that only the wait of `finish_merges` finds it.
        ("finish_merges", 1, true, 1, |db| {
            db.finish_merges().map(|o| o.len())
        }),
        ("release_merge", 1, true, 0, |db| {
            db.release_merge().map(|o| usize::from(o.is_some()))
        }),
    ];
    for (name, threads, held, looks, step) in steps {
        let mut options = options(&clock());
        options.merge.threads = threads;
        let (vfs, mut db) = scripted(options);
        for id in ["x", "y"] {
            put(&mut db, id, Durability::Fsync).unwrap();
            db.commit().unwrap();
        }
        db.hold_merges(held);
        if held {
            db.merge_step().unwrap();
            assert_eq!(db.merges_running(), 1, "{name}");
        }
        let segments = |db: &Db| db.snapshot().collection("a").unwrap().segments().len();
        for _ in 0..2 {
            *vfs.script.away_after.lock().unwrap() = Some(looks);
            let mutations = vfs.fs.mutations();
            let e = step(&mut db).unwrap_err();
            assert!(Change::Moved.is(&e), "{name}: {e:?}");
            assert!(!db.is_poisoned(), "{name}");
            assert_eq!(vfs.fs.mutations(), mutations, "{name}: nothing written");
            assert_eq!((db.merges_running(), segments(&db)), (1, 2), "{name}");
        }
        *vfs.script.away_after.lock().unwrap() = None;
        assert_eq!(step(&mut db).unwrap(), 1, "{name}");
        assert_eq!((db.merges_running(), segments(&db)), (0, 1), "{name}");
        assert!(has(&db, "x") && has(&db, "y"), "{name}");
    }
}
