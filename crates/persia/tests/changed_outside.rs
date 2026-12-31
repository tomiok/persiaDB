//! A database whose file is moved, removed, replaced or cut while a `Db` has it open (ROADMAP 13.0.26; SPEC §4.5.3): the
//! codes of the refusals, `Db::is_poisoned`, the background rounds and what the close reports. The engine's suite
//! (`database_changed_outside.rs`) has every write path. Rounds run on `maintain_now`, on a `ManualClock`: no sleeps.
#![cfg(feature = "test-hooks")]
#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use persia::{Blob, Collection, Db, Document, ErrorCode, OpenOptions, PutBlobOptions};
use persia_engine::db::{Clock, ManualClock};

fn clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_700_000_000_000_000))
}

fn open(path: &Path, clock: &Arc<ManualClock>) -> (Db, Collection) {
    let clock = Arc::clone(clock) as Arc<dyn Clock>;
    let options = OpenOptions::new().clock(clock).hold_maintenance(true);
    let db = options.open(path).unwrap();
    let c = db
        .create_collection_json(r#"{"name": "c", "fields": {}}"#)
        .unwrap();
    c.put(&Document::new("before")).unwrap();
    (db, c)
}

/// The writes of one `Db`, each refused with `code`, none of which stops it.
fn assert_refused(db: &Db, c: &Collection, code: ErrorCode) {
    let json = r#"{"name": "d", "fields": {}}"#;
    let refused = [
        c.put(&Document::new("refused")).unwrap_err(),
        c.delete("before").unwrap_err(),
        db.commit().map(drop).unwrap_err(),
        db.create_collection_json(json).map(drop).unwrap_err(),
    ];
    for e in refused {
        assert_eq!(e.code(), code, "{e}");
        assert!(e.message().contains("from outside"), "{e}");
    }
    assert!(!db.is_poisoned());
    assert!(c.get("before").unwrap().is_some());
    assert!(c.get("refused").unwrap().is_none());
}

/// Moved away and back: writes are a conflict meanwhile, a background commit too, and nothing of it is left: later
/// rounds commit, and the close is clean.
#[test]
fn a_file_moved_away_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let (path, aside) = (dir.path().join("app.persia"), dir.path().join("aside"));
    let clock = clock();
    let (db, c) = open(&path, &clock);
    let created = db.committed_seq().unwrap();
    std::fs::rename(&path, &aside).unwrap();
    assert_refused(&db, &c, ErrorCode::Conflict);
    clock.advance(Duration::from_secs(120));
    for _ in 0..3 {
        let e = db.maintain_now().unwrap_err();
        assert_eq!(e.code(), ErrorCode::Conflict, "{e}");
    }
    assert!(!db.is_poisoned());
    std::fs::rename(&aside, &path).unwrap();
    db.maintain_now().unwrap();
    assert_eq!(db.committed_seq().unwrap(), created + 1);
    c.put(&Document::new("after")).unwrap();
    db.close().unwrap();
    let db = Db::open(&path).unwrap();
    let c = db.collection("c").unwrap();
    assert!(c.get("before").unwrap().is_some() && c.get("after").unwrap().is_some());
    db.close().unwrap();
}

/// Back only just before the close, with no round between: the refused round is not the close's error.
#[test]
fn a_file_back_before_the_close_is_closed_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (path, aside) = (dir.path().join("app.persia"), dir.path().join("aside"));
    let clock = clock();
    let (db, _c) = open(&path, &clock);
    std::fs::rename(&path, &aside).unwrap();
    clock.advance(Duration::from_secs(120));
    assert!(db.maintain_now().is_err());
    std::fs::rename(&aside, &path).unwrap();
    db.close().unwrap();
}

/// The close reports a file that is gone, also with nothing left to commit.
#[test]
fn the_close_reports_a_file_that_is_away() {
    for committed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (path, aside) = (dir.path().join("app.persia"), dir.path().join("aside"));
        let (db, _c) = open(&path, &clock());
        if committed {
            db.commit().unwrap();
        }
        std::fs::rename(&path, &aside).unwrap();
        let e = db.close().unwrap_err();
        assert_eq!(e.code(), ErrorCode::Conflict, "{e}");
        // What was acknowledged is in the file that was moved, and the lock is released.
        let db = Db::open(&aside).unwrap();
        assert!(db.collection("c").unwrap().get("before").unwrap().is_some());
        db.close().unwrap();
    }
}

/// Removed, replaced by another database, and with the directory renamed. The directory on Unix only: Windows does not
/// rename a directory while a file in it is open.
#[test]
fn a_file_removed_or_replaced_or_in_a_renamed_directory() {
    type Change = fn(&Path);
    let changes: &[Change] = &[
        // The path's directory is a file now: the path names nothing, though no "no such file" says so.
        #[cfg(unix)]
        |path| {
            let dir = path.parent().unwrap();
            std::fs::rename(dir, dir.with_file_name("renamed")).unwrap();
            std::fs::write(dir, b"a file").unwrap();
        },
        |path| std::fs::remove_file(path).unwrap(),
        |path| {
            let other = path.with_extension("other");
            Db::open(&other).unwrap().close().unwrap();
            std::fs::rename(&other, path).unwrap();
        },
        #[cfg(unix)]
        |path| {
            let dir = path.parent().unwrap();
            std::fs::rename(dir, dir.with_file_name("renamed")).unwrap();
        },
    ];
    for change in changes {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("data");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("app.persia");
        let (db, c) = open(&path, &clock());
        change(&path);
        let at_the_path = std::fs::read(&path).ok();
        assert_refused(&db, &c, ErrorCode::Conflict);
        assert_eq!(db.close().unwrap_err().code(), ErrorCode::Conflict);
        assert_eq!(
            std::fs::read(&path).ok(),
            at_the_path,
            "not ours: not written"
        );
    }
}

/// Cut by its last byte. On Windows too: a database that writes does not map its file, and Windows refuses to cut a
/// mapped one.
#[test]
fn a_cut_file_is_corrupt_and_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (db, c) = open(&path, &clock());
    db.commit().unwrap();
    let cut = std::fs::metadata(&path).unwrap().len() - 1;
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(cut).unwrap();
    assert_refused(&db, &c, ErrorCode::Corrupt);
    assert_eq!(db.close().unwrap_err().code(), ErrorCode::Corrupt);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), cut);
}

/// The close answers for the file as it is: when the file, back since, is then cut, it says that and not the refusal that is
/// over, whether or not a round ran between.
#[test]
fn the_close_reports_the_change_that_is_there() {
    for round_between in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (path, aside) = (dir.path().join("app.persia"), dir.path().join("aside"));
        let clock = clock();
        let (db, _c) = open(&path, &clock);
        std::fs::rename(&path, &aside).unwrap();
        clock.advance(Duration::from_secs(120));
        assert!(db.maintain_now().is_err());
        std::fs::rename(&aside, &path).unwrap();
        if round_between {
            db.maintain_now().unwrap();
        }
        let len = std::fs::metadata(&path).unwrap().len();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(len - 1).unwrap();
        let e = db.close().unwrap_err();
        assert_eq!(e.code(), ErrorCode::Corrupt, "{round_between}: {e}");
    }
}

/// A file that grew by a byte and lost it again: the refused round is over like one of a moved file, though its code is
/// `Corrupt`, and the close is clean.
#[test]
fn a_length_that_is_right_again_is_forgotten() {
    for round_between in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let clock = clock();
        let (db, c) = open(&path, &clock);
        let len = std::fs::metadata(&path).unwrap().len();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(len + 1).unwrap();
        clock.advance(Duration::from_secs(120));
        let e = db.maintain_now().unwrap_err();
        assert_eq!(e.code(), ErrorCode::Corrupt, "{e}");
        file.set_len(len).unwrap();
        if round_between {
            db.maintain_now().unwrap();
        }
        c.put(&Document::new("after")).unwrap();
        db.close().unwrap();
        let db = Db::open(&path).unwrap();
        let c = db.collection("c").unwrap();
        assert!(c.get("before").unwrap().is_some() && c.get("after").unwrap().is_some());
    }
}

/// The database never stored a blob, so the first one would create the pack: not beside a file that is not the
/// database's any more, where it would keep the next open from its own. Nothing is created, the refusal poisons
/// nothing, and the blob is taken once the file is back. Unix only: each change renames the directory.
#[cfg(unix)]
#[test]
fn the_first_blob_creates_no_pack_beside_another_file() {
    type Change = fn(&Path, &Path);
    let changes: [(Change, ErrorCode); 4] = [
        (|_, _| {}, ErrorCode::Conflict),
        (
            // Another database takes the path.
            |path, _| Db::open(path).unwrap().close().unwrap(),
            ErrorCode::Conflict,
        ),
        (
            // Another database with its blobs, as a restore puts it there.
            |path, _| {
                let db = Db::open(path).unwrap();
                db.put_blob(&b"theirs"[..], &PutBlobOptions::new()).unwrap();
                db.close().unwrap();
            },
            ErrorCode::Conflict,
        ),
        (
            // The file is there and cut.
            |path, aside| {
                std::fs::rename(aside, path).unwrap();
                let file = std::fs::File::options().write(true).open(path).unwrap();
                file.set_len(file.metadata().unwrap().len() - 1).unwrap();
            },
            ErrorCode::Corrupt,
        ),
    ];
    for (i, (change, code)) in changes.into_iter().enumerate() {
        let root = tempfile::tempdir().unwrap();
        let (dir, renamed) = (root.path().join("data"), root.path().join("renamed"));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("app.persia");
        let (db, c) = open(&path, &clock());
        // The directory, with the locks of this database, is not where it was: another one can be opened there.
        std::fs::rename(&dir, &renamed).unwrap();
        std::fs::create_dir(&dir).unwrap();
        change(&path, &renamed.join("app.persia"));
        let pack = dir.join("app.persia.blobs");
        let theirs = std::fs::read(&pack).ok();
        let options = PutBlobOptions::new();
        let refused = [
            db.put_blob(&b"refused"[..], &options).unwrap_err(),
            c.put_with_blob(
                &Document::new("refused"),
                Blob::from_reader(&b"refused"[..]),
            )
            .unwrap_err(),
        ];
        for e in refused {
            assert_eq!(e.code(), code, "change {i}: {e}");
        }
        assert!(!db.is_poisoned(), "change {i}");
        assert_eq!(std::fs::read(&pack).ok(), theirs, "change {i}");
        if code == ErrorCode::Conflict {
            std::fs::remove_dir_all(&dir).unwrap();
            std::fs::rename(&renamed, &dir).unwrap();
            let stored = db.put_blob(&b"taken"[..], &options).unwrap();
            assert_eq!(db.get_blob_range(&stored, 0..5).unwrap(), b"taken");
            db.close().unwrap();
        } else {
            assert_eq!(db.close().unwrap_err().code(), code);
        }
    }
}

/// The bytes of a blob, during which the test does something to the files.
#[cfg(unix)]
struct Meanwhile<'a> {
    then: Option<Box<dyn FnOnce() + 'a>>,
    bytes: &'static [u8],
}

#[cfg(unix)]
impl std::io::Read for Meanwhile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(then) = self.then.take() {
            then();
        }
        self.bytes.read(buf)
    }
}

/// The directory of the database is replaced while the first blob is read, however long that takes: the blob is
/// refused, and there is no pack beside the database that took the place. Unix only: it renames the directory.
#[cfg(unix)]
#[test]
fn a_file_replaced_while_the_first_blob_is_read() {
    let root = tempfile::tempdir().unwrap();
    let (dir, renamed) = (root.path().join("data"), root.path().join("renamed"));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("app.persia");
    let (db, _c) = open(&path, &clock());
    let reader = Meanwhile {
        then: Some(Box::new(|| {
            std::fs::rename(&dir, &renamed).unwrap();
            std::fs::create_dir(&dir).unwrap();
            Db::open(&path).unwrap().close().unwrap();
        })),
        bytes: b"refused",
    };
    let e = db.put_blob(reader, &PutBlobOptions::new()).unwrap_err();
    assert_eq!(e.code(), ErrorCode::Conflict, "{e}");
    assert!(!db.is_poisoned());
    assert!(!dir.join("app.persia.blobs").exists());
    Db::open(&path).unwrap().close().unwrap();
    assert_eq!(db.close().unwrap_err().code(), ErrorCode::Conflict);
}

/// A first blob that is not stored leaves no pack: a bad option, a file that is missing, a reader that fails, bytes of
/// another id.
#[test]
fn a_first_blob_that_fails_leaves_no_pack() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let pack = dir.path().join("app.persia.blobs");
    let (db, c) = open(&path, &clock());
    let options = PutBlobOptions::new();
    let e = db
        .put_blob(&b"x"[..], &PutBlobOptions::new().mime(""))
        .unwrap_err();
    assert_eq!(e.code(), ErrorCode::InvalidArgument, "{e}");
    let missing = Blob::from_path(dir.path().join("missing"));
    let e = c.put_with_blob(&Document::new("d"), missing).unwrap_err();
    assert_eq!(e.code(), ErrorCode::NotFound, "{e}");
    let e = db.put_blob(FailingReader, &options).unwrap_err();
    assert_eq!(e.code(), ErrorCode::Io, "{e}");
    let other = PutBlobOptions::new().expected_size(3);
    let e = db.put_blob(&b"four"[..], &other).unwrap_err();
    assert_eq!(e.code(), ErrorCode::InvalidArgument, "{e}");
    assert!(!pack.exists() && !db.is_poisoned());
    // Longer than one window of these chunks (64 of 64 KiB): it is stored whole.
    let long: Vec<u8> = (0_u32..1_300_000).flat_map(u32::to_le_bytes).collect();
    let small_chunks = PutBlobOptions::new().chunk_size(64 << 10);
    let stored = db.put_blob(&long[..], &small_chunks).unwrap();
    assert!(db.get_blob_range(&stored, 0..stored.size()).unwrap() == long);
    let stored = db.put_blob(&b"taken"[..], &options).unwrap();
    assert_eq!(db.get_blob_range(&stored, 0..5).unwrap(), b"taken");
    db.close().unwrap();
}

struct FailingReader;

impl std::io::Read for FailingReader {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the peer went away"))
    }
}

/// The blob pack alone moved away: a `put_blob` is a conflict, a stored blob still reads, and documents are written.
#[test]
fn a_pack_moved_away_refuses_blobs_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (db, c) = open(&path, &clock());
    let options = PutBlobOptions::new();
    let stored = db.put_blob(&b"stored"[..], &options).unwrap();
    let pack = dir.path().join("app.persia.blobs");
    let aside = dir.path().join("aside");
    std::fs::rename(&pack, &aside).unwrap();
    let e = db.put_blob(&b"refused"[..], &options).unwrap_err();
    assert_eq!(e.code(), ErrorCode::Conflict, "{e}");
    assert!(!db.is_poisoned());
    let mut read = Vec::new();
    std::io::Read::read_to_end(&mut db.get_blob(&stored).unwrap(), &mut read).unwrap();
    assert_eq!(read, b"stored");
    c.put(&Document::new("after")).unwrap();
    db.commit().unwrap();
    std::fs::rename(&aside, &pack).unwrap();
    db.put_blob(&b"taken"[..], &options).unwrap();
    db.close().unwrap();
}

/// TEMPORARY (13.0.21): the cost of the look-up, printed past the capture. Removed before the merge.
#[test]
fn temporary_cost_of_the_check() {
    use persia_storage::vfs::{RealFs, Vfs as _};
    use std::io::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    std::fs::write(&path, vec![1_u8; 1 << 20]).unwrap();
    let mut file = std::fs::File::options()
        .read(true)
        .append(true)
        .open(&path)
        .unwrap();
    let mut costs = [Vec::new(), Vec::new(), Vec::new()];
    for _ in 0..300 {
        let t = std::time::Instant::now();
        assert!(RealFs.same_file(&file, &path).unwrap());
        costs[0].push(t.elapsed());
        let t = std::time::Instant::now();
        assert!(file.metadata().unwrap().len() > 0);
        costs[1].push(t.elapsed());
        file.write_all(&[7; 4096]).unwrap();
        let t = std::time::Instant::now();
        file.sync_all().unwrap();
        costs[2].push(t.elapsed());
    }
    let mut out = String::from("COST");
    for (what, cost) in ["same_file", "length", "sync"].iter().zip(&mut costs) {
        cost.sort();
        std::fmt::Write::write_fmt(
            &mut out,
            format_args!(" {what}: median {:?}, p90 {:?};", cost[150], cost[270]),
        )
        .unwrap();
    }
    writeln!(std::io::stderr(), "{out}").unwrap();
}
