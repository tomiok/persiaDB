//! A create that finds the writer lock beside the path taken (Windows, SPEC §4.5.1; ROADMAP 10.2.9).
//!
//! Invariants:
//! 1. While the path does not exist, the lock is held by a create in progress: the create fails with
//!    `Locked` (a second writer, SPEC §8.4), not `AlreadyExists`, so a caller that opens the file on `AlreadyExists`
//!    (the facade's racing opens, SPEC §8.1) does not look for a file that is not there yet.
//! 2. Once the path exists, the create fails with `AlreadyExists`, as with no lock beside it.
//! 3. On Windows a lookup the file system refuses (`PermissionDenied`: a file that waits to be deleted, ROADMAP
//!    10.2.7) counts as no file; elsewhere it is an I/O error.
//! 4. No failure writes anything: no file at the path, no temporary file.

// Tests: inputs are fixed.
#![allow(clippy::unwrap_used)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use persia_storage::container::{Container, Error};
use persia_storage::vfs::sim::{SimFs, SimFsFile};
use persia_storage::vfs::{DirEntry, EntryKind, Vfs};

/// A `SimFs` with a writer lock beside every path, as on Windows, that another handle holds; with a kind, its path
/// lookups fail with it (`PermissionDenied`: a Windows file that waits to be deleted).
#[derive(Debug)]
struct BusyBeside(SimFs, Option<io::ErrorKind>);

impl Vfs for BusyBeside {
    type File = SimFsFile;

    fn open(&self, path: &Path, write: bool) -> io::Result<SimFsFile> {
        self.0.open(path, write)
    }
    fn create_new(&self, path: &Path) -> io::Result<SimFsFile> {
        self.0.create_new(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.0.create_dir(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.0.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.0.hard_link(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.0.remove_file(path)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.0.sync_dir(dir)
    }
    fn entry_kind(&self, path: &Path) -> io::Result<EntryKind> {
        match self.1 {
            Some(kind) => Err(kind.into()),
            None => self.0.entry_kind(path),
        }
    }
    fn is_dir(&self, path: &Path) -> io::Result<bool> {
        self.0.is_dir(path)
    }
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.0.read_dir(dir)
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.0.canonicalize(path)
    }
    fn same_file(&self, file: &SimFsFile, path: &Path) -> io::Result<bool> {
        self.0.same_file(file, path)
    }
    fn lock_beside(&self, _path: &Path) -> io::Result<Option<SimFsFile>> {
        Err(io::ErrorKind::WouldBlock.into())
    }
}

const DB: &str = "/d/app.persia";

fn base() -> SimFs {
    let fs = SimFs::new();
    fs.create_dir(Path::new("/d")).unwrap();
    fs.sync_dir(Path::new("/")).unwrap();
    fs
}

fn vfs<V: Vfs<File = SimFsFile> + 'static>(v: V) -> Arc<dyn Vfs<File = SimFsFile>> {
    Arc::new(v)
}

fn names(fs: &SimFs) -> Vec<PathBuf> {
    fs.files().into_iter().map(|(p, _)| p).collect()
}

#[test]
fn a_create_in_progress_is_a_second_writer() {
    let fs = base();
    let err = Container::create_in(vfs(BusyBeside(fs.clone(), None)), DB).unwrap_err();
    assert!(matches!(err, Error::Locked), "{err:?}");
    assert_eq!(names(&fs), Vec::<PathBuf>::new());
}

#[test]
fn a_held_database_already_exists() {
    let fs = base();
    drop(Container::create_in(vfs(fs.clone()), DB).unwrap());
    let before = names(&fs);
    let err = Container::create_in(vfs(BusyBeside(fs.clone(), None)), DB).unwrap_err();
    assert!(
        matches!(&err, Error::AlreadyExists { path } if path == Path::new(DB)),
        "{err:?}"
    );
    assert_eq!(names(&fs), before);
}

#[test]
fn a_name_that_waits_to_be_deleted_is_no_file_on_windows() {
    let fs = base();
    let refused = BusyBeside(fs.clone(), Some(io::ErrorKind::PermissionDenied));
    let err = Container::create_in(vfs(refused), DB).unwrap_err();
    if cfg!(windows) {
        assert!(matches!(err, Error::Locked), "{err:?}");
    } else {
        assert!(
            matches!(&err, Error::Io { op: "look for the container", source }
                if source.kind() == io::ErrorKind::PermissionDenied),
            "{err:?}"
        );
    }
    assert_eq!(names(&fs), Vec::<PathBuf>::new());
}
