//! Opening packs in tests (ROADMAP 9.2.7, ADR-0053): a read-write open takes a real [`WriterProof`], minted by a real
//! read-write [`Container`] on a simulated file, never a test-only constructor.
#![allow(dead_code, clippy::unwrap_used, missing_docs)] // Each test binary uses part of it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use persia_blob::{PackMode, PackStore, WriterProof};
use persia_storage::container::sim::SimFile;
use persia_storage::container::{Container, ContainerFile};
use persia_storage::vfs::sim::{SimFs, SimFsFile};
use persia_storage::vfs::{DirEntry, EntryKind, Vfs};

/// The writer proof of a read-write container with `db_uuid`. The container lives for the whole test binary (one per
/// `db_uuid`, kept in a static), so it outlives every pack opened with its proof, as the proof's contract asks.
pub fn writer_proof(db_uuid: [u8; 16]) -> WriterProof<'static> {
    static WRITERS: Mutex<Vec<&'static Container<SimFile>>> = Mutex::new(Vec::new());
    let mut writers = WRITERS.lock().unwrap_or_else(PoisonError::into_inner);
    let container = if let Some(c) = writers.iter().find(|c| c.header().db_uuid == db_uuid) {
        *c
    } else {
        let c: &'static Container<SimFile> = Box::leak(Box::new(
            Container::create_on(SimFile::new(), db_uuid).unwrap(),
        ));
        writers.push(c);
        c
    };
    container.writer_proof().unwrap()
}

/// The pack at `path` on `vfs` in `mode`: read-write with [`writer_proof`] of `db_uuid`, read-only with `db_uuid`.
pub fn open_pack<F: ContainerFile + 'static>(
    vfs: Arc<dyn Vfs<File = F>>,
    path: impl AsRef<Path>,
    mode: PackMode,
    db_uuid: [u8; 16],
) -> persia_blob::Result<PackStore<F>> {
    match mode {
        PackMode::ReadWrite => PackStore::open_writer_in(vfs, path, &writer_proof(db_uuid)),
        PackMode::ReadOnly => PackStore::open_in(vfs, path, db_uuid),
    }
}

/// A `SimFs` that loses an answer or cannot look a name up, as a network file system may.
#[derive(Debug, Clone)]
pub struct Lossy {
    pub fs: SimFs,
    /// `hard_link` makes the link and then reports this error.
    pub link: Option<io::ErrorKind>,
    /// Every look-up of the file a name is of fails.
    pub blind: Arc<AtomicBool>,
}

impl Vfs for Lossy {
    type File = SimFsFile;
    fn open(&self, path: &Path, write: bool) -> io::Result<SimFsFile> {
        self.fs.open(path, write)
    }
    fn create_new(&self, path: &Path) -> io::Result<SimFsFile> {
        self.fs.create_new(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.fs.create_dir(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.rename(from, to)
    }
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.hard_link(from, to)?;
        self.link.map_or(Ok(()), |kind| Err(kind.into()))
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
        if self.blind.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.fs.same_file(file, path)
    }
    fn lock_beside(&self, path: &Path) -> io::Result<Option<SimFsFile>> {
        self.fs.lock_beside(path)
    }
}
