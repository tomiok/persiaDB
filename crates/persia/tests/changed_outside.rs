//! A database whose file is moved, removed, replaced or cut while a `Db` has it open (ROADMAP 13.0.26; SPEC §4.5.3): the
//! codes of the refusals, `Db::is_poisoned`, the background rounds and what the close reports. The engine's suite
//! (`database_changed_outside.rs`) has every write path. Rounds run on `maintain_now`, on a `ManualClock`: no sleeps.
#![cfg(feature = "test-hooks")]
#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use persia::{Collection, Db, Document, ErrorCode, OpenOptions, PutBlobOptions};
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

/// Removed, replaced by another database, and with the directory renamed. Unix only: Windows may refuse to remove or
/// rename what is open.
#[cfg(unix)]
#[test]
fn a_file_removed_or_replaced_or_in_a_renamed_directory() {
    type Change = fn(&Path);
    let changes: [Change; 3] = [
        |path| std::fs::remove_file(path).unwrap(),
        |path| {
            let other = path.with_extension("other");
            Db::open(&other).unwrap().close().unwrap();
            std::fs::rename(&other, path).unwrap();
        },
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

/// Cut by its last byte. Unix only: whether Windows lets a file be cut under an open database is not known.
#[cfg(unix)]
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

/// A refusal that is over is forgotten: when the file, back since, is then cut, the close says that, not the conflict.
/// Unix only, as above.
#[cfg(unix)]
#[test]
fn the_close_reports_the_change_that_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let (path, aside) = (dir.path().join("app.persia"), dir.path().join("aside"));
    let clock = clock();
    let (db, _c) = open(&path, &clock);
    std::fs::rename(&path, &aside).unwrap();
    clock.advance(Duration::from_secs(120));
    assert!(db.maintain_now().is_err());
    std::fs::rename(&aside, &path).unwrap();
    db.maintain_now().unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(len - 1).unwrap();
    assert_eq!(db.close().unwrap_err().code(), ErrorCode::Corrupt);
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
