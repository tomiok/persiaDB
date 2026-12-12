//! `Db::backup` with a relative `dest` (ROADMAP 10.1.50; SPEC §4.8 step 1): it resolves against the process's working
//! directory at the call, a bare file name meaning the working directory itself, with `<dest>.blobs` beside it in
//! that same directory; the copy opens, by its absolute path and by the relative one, and finds its document and its
//! blob's bytes; a second backup to the same relative name is `AlreadyExists`; a `file://` URL has no relative form
//! (`InvalidArgument`); `AsyncDb::backup` resolves a relative `dest` the same way.
//!
//! **Exactly one `#[test]` lives in this file**, and no other may be added: it calls `std::env::set_current_dir`,
//! which is process-global, and the test harness runs a binary's tests on several threads. A guard restores the
//! working directory at the end, also when an assertion fails.
#![cfg(all(feature = "async", feature = "test-hooks"))]
#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::path::{Path, PathBuf};

use persia::{AsyncDb, Blob, BlobRef, Db, Document, ErrorCode, JobEvent, JobKind, OpenOptions};

#[path = "support/asyncs.rs"]
mod asyncs;

/// Restores the working directory it was made in when dropped (also on a panic).
struct CwdGuard(PathBuf);

impl CwdGuard {
    fn enter(dir: &Path) -> Self {
        let before = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Self(before)
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let restored = std::env::set_current_dir(&self.0);
        if std::thread::panicking() {
            // A second panic while unwinding from a failed assertion would abort the binary and lose the assertion's
            // message: report the failure to restore instead.
            if let Err(error) = restored {
                eprintln!(
                    "could not restore the working directory {}: {error}",
                    self.0.display()
                );
            }
        } else {
            restored.unwrap();
        }
    }
}

/// The copy at `location` opens and shows the document `d1` with the bytes of `blob`.
fn opens_with_document_and_blob(location: &Path, blob: &BlobRef, bytes: &[u8]) {
    let copy = OpenOptions::new().read_only(true).open(location).unwrap();
    let doc = copy.collection("files").unwrap().get("d1").unwrap();
    assert!(doc.is_some(), "{}: the document", location.display());
    assert_eq!(
        copy.get_blob_range(blob, 0..u64::try_from(bytes.len()).unwrap())
            .unwrap(),
        bytes,
        "{}: the blob's bytes",
        location.display()
    );
    copy.close().unwrap();
}

#[test]
fn a_relative_dest_resolves_against_the_working_directory_with_its_pack_beside_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let work_dir = work.path().canonicalize().unwrap();
    let path = home.path().join("app.persia");
    let bytes = b"the bytes behind d1's blob";

    let db = Db::open(&path).unwrap();
    let files = db
        .create_collection_json(r#"{"name": "files", "fields": {"title": {"type": "text"}}}"#)
        .unwrap();
    let blob = files
        .put_with_blob(&Document::new("d1"), Blob::from_reader(&bytes[..]))
        .unwrap();
    db.commit().unwrap(); // a read-only open below copies the last commit of the state it shows

    let _cwd = CwdGuard::enter(&work_dir);

    // A bare file name: the working directory itself, both files in it.
    db.backup("copy.persia").unwrap();
    let copy = work_dir.join("copy.persia");
    let copy_pack = work_dir.join("copy.persia.blobs");
    assert!(copy.is_file(), "{}", copy.display());
    assert!(copy_pack.is_file(), "{}", copy_pack.display());
    opens_with_document_and_blob(&copy, &blob, bytes);
    opens_with_document_and_blob(Path::new("copy.persia"), &blob, bytes);

    // A relative path with a directory: under the working directory; the directory is not created.
    std::fs::create_dir(work_dir.join("sub")).unwrap();
    db.backup("sub/copy.persia").unwrap();
    let in_sub = work_dir.join("sub").join("copy.persia");
    assert!(in_sub.is_file(), "{}", in_sub.display());
    assert!(
        work_dir.join("sub").join("copy.persia.blobs").is_file(),
        "the pack beside it"
    );
    opens_with_document_and_blob(&in_sub, &blob, bytes);
    opens_with_document_and_blob(Path::new("sub/copy.persia"), &blob, bytes);

    // The same relative name again: the file is there, and a backup never replaces one.
    assert_eq!(
        db.backup("copy.persia").unwrap_err().code(),
        ErrorCode::AlreadyExists
    );
    assert_eq!(
        db.backup("sub/copy.persia").unwrap_err().code(),
        ErrorCode::AlreadyExists
    );

    // A `file://` URL has no relative form (SPEC §10.2): neither a bare name nor one with a `.` host.
    for url in ["file://copy2.persia", "file://./copy2.persia"] {
        assert_eq!(
            db.backup(url).unwrap_err().code(),
            ErrorCode::InvalidArgument,
            "{url}"
        );
        assert!(
            !work_dir.join("copy2.persia").exists(),
            "{url}: nothing written"
        );
    }

    // No temporary name `<dest>.backup.<nonce>.<n>` or `<dest>.blobs.backup.<nonce>.<n>` was left in the working
    // directory (the read-only opens above left the copy's reader-lease directory, SPEC §9.3, which is not the
    // backup's).
    let mut names: Vec<String> = std::fs::read_dir(&work_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert!(names.iter().all(|n| !n.contains(".backup.")), "{names:?}");
    assert_eq!(
        names,
        [
            "copy.persia",
            "copy.persia.blobs",
            "copy.persia.blobs.leases",
            "sub"
        ]
    );

    // The async form, on a read-only handle beside the writer (the same process: the same working directory). A
    // relative `dest` is resolved at the call, not when the job runs (ADR-0064 item 11): the job is held where it
    // starts, the working directory moves to `sub` meanwhile, and the copy still lands where the call was made.
    let (probe, options) = asyncs::Probe::new();
    let reader = asyncs::block_on(AsyncDb::open_with(options.read_only(true), &path)).unwrap();
    probe.hold_next();
    let backup = reader.backup("async_copy.persia");
    assert!(matches!(
        probe.next(),
        JobEvent::Started {
            kind: JobKind::Backup,
            ..
        }
    ));
    std::env::set_current_dir(work_dir.join("sub")).unwrap();
    probe.release();
    asyncs::block_on(backup).unwrap();
    std::env::set_current_dir(&work_dir).unwrap();
    assert!(
        !work_dir.join("sub").join("async_copy.persia").exists(),
        "not where the job ran"
    );
    assert_eq!(
        asyncs::block_on(reader.backup("async_copy.persia"))
            .unwrap_err()
            .code(),
        ErrorCode::AlreadyExists
    );
    asyncs::block_on(reader.close()).unwrap();
    let async_copy = work_dir.join("async_copy.persia");
    assert!(async_copy.is_file(), "{}", async_copy.display());
    assert!(work_dir.join("async_copy.persia.blobs").is_file());
    opens_with_document_and_blob(&async_copy, &blob, bytes);

    db.close().unwrap();
}
