//! The container by path: create, open and compact through a [`Vfs`] (SPEC §4.5.1, §4.6), so crash tests can run
//! them on a simulated file system (ROADMAP 2.4.11).

use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use persia_format::block::Compression;

use super::{
    Container, ContainerFile, Error, LockedBy, Mode, Relocation, Repair, Result, TailPolicy,
    new_db_uuid, take_lock,
};
use crate::local::fs::parent_or_cwd;
use crate::local::temp_nonce;
use crate::vfs::{RealFs, Vfs};

/// Distinguishes the temporary files of one process's creates and compactions.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How often [`Container::open`] reopens a path that a compaction renamed over while it was taking the lock.
const OPEN_ATTEMPTS: u32 = 8;

/// Where a container opened by path lives, and the file system it lives on.
#[derive(Debug)]
pub(super) struct Location<F> {
    pub(super) vfs: Arc<dyn Vfs<File = F>>,
    /// The canonical path found at create or open; compaction renames over it.
    pub(super) path: PathBuf,
    /// The writer lock held beside the container ([`Vfs::lock_beside`], Windows), if any.
    pub(super) lock: Option<F>,
    /// Persia opened the file itself on the operating system's file system ([`Container::open`],
    /// [`Container::create`], and the reopens and compactions of those): no handle of it came from a caller or from a
    /// caller's [`Vfs`]. Only such a read-only container maps by default (SPEC §4.7,
    /// [`Container::map_read_only_if_local`]).
    pub(super) own_file: bool,
}

/// `<dir>/<name><suffix>.<nonce>.<n>`, a fresh temporary name next to `path`.
pub(super) fn temp_path(path: &Path, suffix: &str) -> Result<PathBuf> {
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::InvalidInput(format!("{} has no file name", path.display())))?
        .to_owned();
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    name.push(format!("{suffix}.{:016x}.{n}", temp_nonce()));
    Ok(parent_or_cwd(path).join(name))
}

/// The writer lock beside `path`, if the platform uses one.
fn lock_beside<F: ContainerFile>(vfs: &dyn Vfs<File = F>, path: &Path) -> Result<Option<F>> {
    vfs.lock_beside(path).map_err(|err| match err.kind() {
        io::ErrorKind::WouldBlock => Error::Locked,
        _ => Error::io("lock")(err),
    })
}

impl Container<File> {
    /// [`Container::create_in`] on the operating system's file system.
    ///
    /// # Errors
    /// See [`Container::create_in`].
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        Self::create_located(Arc::new(RealFs), path.as_ref(), true)
    }

    /// [`Container::open_in`] on the operating system's file system.
    ///
    /// # Errors
    /// See [`Container::open_in`].
    pub fn open(path: impl AsRef<Path>, mode: Mode) -> Result<Self> {
        Self::open_located(Arc::new(RealFs), path.as_ref(), mode, Repair::Safe, true)
    }

    /// [`Container::open_in_with`] on the operating system's file system.
    ///
    /// # Errors
    /// See [`Container::open_in_with`].
    pub fn open_with(path: impl AsRef<Path>, mode: Mode, repair: Repair) -> Result<Self> {
        Self::open_located(Arc::new(RealFs), path.as_ref(), mode, repair, true)
    }
}

impl<F: ContainerFile + 'static> Container<F> {
    /// Creates a new container at `path` on `vfs` and opens it read-write, holding the writer lock.
    ///
    /// Never truncates or replaces a file (SPEC §4.7): the container is written to a temporary file in the same
    /// directory, synced, and hard-linked to `path`, which fails if the name exists; then the temporary name is
    /// removed and the directory synced. A crash leaves no container, or a complete one, at `path` (and possibly a
    /// stale temporary file, `<name>.persia.tmp.<nonce>.<n>`). The file system must support hard links.
    ///
    /// # Errors
    /// [`Error::AlreadyExists`] if `path` exists; [`Error::Locked`] if another handle holds the writer lock beside
    /// `path` (Windows, SPEC §4.5.1) while nothing is at `path`, or only a file that waits to be deleted: another writer
    /// is there, a create that has not linked its container yet or one that removed it (ROADMAP 10.2.7), and an open
    /// would not find a file; or [`Error::Io`]. An `Io` error from removing the temporary name, syncing the directory
    /// or canonicalizing `path` comes after the link: the container then exists at `path`, unlocked, and a retry gets
    /// `AlreadyExists`.
    pub fn create_in(vfs: Arc<dyn Vfs<File = F>>, path: impl AsRef<Path>) -> Result<Self> {
        Self::create_located(vfs, path.as_ref(), false)
    }

    /// [`Container::create_in`]; `own_file` marks a file Persia creates on the operating system's file system.
    fn create_located(vfs: Arc<dyn Vfs<File = F>>, path: &Path, own_file: bool) -> Result<Self> {
        let dir = parent_or_cwd(path);
        let mut beside = super::UnlockOnDrop::new(match lock_beside(&*vfs, path) {
            // A writer holds the lock beside the path: a container is open there (the name is taken), or another
            // create has not linked its container yet or removed it (a second writer, ROADMAP 10.2.9). On Windows a
            // file that waits to be deleted refuses the lookup, as in `LocalStorage`'s temporary-file check.
            Err(Error::Locked) => {
                return Err(match vfs.entry_kind(path) {
                    Err(err)
                        if err.kind() == io::ErrorKind::NotFound
                            || (cfg!(windows) && err.kind() == io::ErrorKind::PermissionDenied) =>
                    {
                        Error::Locked
                    }
                    Err(err) => Error::io("look for the container")(err),
                    Ok(_) => Error::AlreadyExists {
                        path: path.to_owned(),
                    },
                });
            }
            other => other?,
        });
        let lock_held = beside.file.is_some();
        let temp = temp_path(path, ".tmp")?;
        let file = vfs.create_new(&temp).map_err(Error::io("create"))?;
        let locked_by = if lock_held {
            LockedBy::Beside
        } else {
            LockedBy::File
        };
        let result =
            Self::create_locked_by(file, new_db_uuid(), locked_by).and_then(|container| match vfs
                .hard_link(&temp, path)
            {
                Ok(()) => Ok(container),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    Err(Error::AlreadyExists {
                        path: path.to_owned(),
                    })
                }
                Err(err) => Err(Error::io("link")(err)),
            });
        // The temporary name goes whatever happened. One directory sync then covers the link and the removal, and
        // runs even if the removal failed, so a container reported or not is durable either way.
        let removed = vfs
            .remove_file(&temp)
            .map_err(Error::io("remove temporary file"));
        let synced = vfs.sync_dir(dir).map_err(Error::io("sync directory"));
        let mut container = result?;
        removed?;
        synced?;
        let canon = vfs.canonicalize(path).map_err(Error::io("canonicalize"))?;
        container.location = Some(Location {
            vfs,
            path: canon,
            lock: beside.take(),
            own_file,
        });
        Ok(container)
    }

    /// Opens the container at `path` on `vfs` and recovers it (SPEC §4.4, §8.6). [`Mode::ReadWrite`] takes the
    /// writer lock: on the container file (`flock`, Unix), or on `<name>.persia.lock` beside it (Windows,
    /// SPEC §4.5.1).
    ///
    /// # Errors
    /// [`Error::Locked`] if another handle holds the writer lock, and the errors of [`Container::open_on`].
    pub fn open_in(
        vfs: Arc<dyn Vfs<File = F>>,
        path: impl AsRef<Path>,
        mode: Mode,
    ) -> Result<Self> {
        Self::open_in_with(vfs, path, mode, Repair::Safe)
    }

    /// [`Container::open_in`], choosing what a read-write open may do when the frames after the last commit end in
    /// corruption (SPEC §4.5.1, ADR-0014): with [`Repair::Safe`] (what `open_in` does), zeros and stale frames are
    /// truncated, other bytes are first copied to `<name>.persia.quarantine.<offset>.<nonce>.<n>` next to the
    /// container ([`Recovery::quarantined`](super::Recovery::quarantined)), and frames that may hold acknowledged writes
    /// make the open fail with [`Error::CorruptTail`]; [`Repair::Quarantine`] quarantines those too.
    ///
    /// # Errors
    /// As [`Container::open_in`].
    pub fn open_in_with(
        vfs: Arc<dyn Vfs<File = F>>,
        path: impl AsRef<Path>,
        mode: Mode,
        repair: Repair,
    ) -> Result<Self> {
        Self::open_located(vfs, path.as_ref(), mode, repair, false)
    }

    /// [`Container::open_in_with`]; `own_file` marks a file Persia opens on the operating system's file system.
    fn open_located(
        vfs: Arc<dyn Vfs<File = F>>,
        path: &Path,
        mode: Mode,
        repair: Repair,
        own_file: bool,
    ) -> Result<Self> {
        // Canonical, so compaction renames over the real file, not over a symbolic link to it.
        let path = vfs.canonicalize(path).map_err(Error::io("open"))?;
        let mut beside = super::UnlockOnDrop::new(match mode {
            Mode::ReadWrite => lock_beside(&*vfs, &path)?,
            Mode::ReadOnly => None,
        });
        for _ in 0..OPEN_ATTEMPTS {
            let file = vfs
                .open(&path, mode == Mode::ReadWrite)
                .map_err(Error::io("open"))?;
            // With a lock beside the container (Windows), the path cannot change under it: it is never renamed.
            let locks_file = mode == Mode::ReadWrite && beside.file.is_none();
            if locks_file {
                take_lock(&file)?;
            }
            let mut guard = super::UnlockGuard {
                file: &file,
                armed: locks_file,
            };
            // A compaction may have renamed a new file over the path between our open and our lock; the lock
            // we got is then on the old, unlinked file, which its writer has just released. Open again.
            if locks_file && !vfs.same_file(&file, &path).map_err(Error::io("stat"))? {
                continue;
            }
            guard.armed = false;
            drop(guard);
            let policy = TailPolicy {
                quarantine: Some((&*vfs, &path)),
                repair,
            };
            let mut container = Self::recover(file, mode, policy, locks_file)?;
            container.location = Some(Location {
                vfs,
                path,
                lock: beside.take(),
                own_file,
            });
            return Ok(container);
        }
        // The path changed under every attempt: a writer is busy compacting.
        Err(Error::Locked)
    }

    /// The path this container was created or opened at, if it was.
    pub fn path(&self) -> Option<&Path> {
        self.location.as_ref().map(|l| l.path.as_path())
    }

    /// Checks, before a write, that nothing outside Persia took the file away or changed its length (SPEC §4.5.3): the
    /// path still names this file, if the container was opened by path, and the file ends at [`Container::end`].
    /// Nothing is written and the handle stays as it is, so a writer refused here may ask again.
    ///
    /// Not part of [`Container::append`] or [`Container::commit`]: the writer asks once, before the first of the writes
    /// that belong together, since a refusal between them would leave part of a commit.
    ///
    /// ```
    /// use persia_storage::container::{Container, Error};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let writer = Container::create(&path)?;
    /// writer.check_unchanged()?;
    /// std::fs::rename(&path, path.with_extension("moved"))?;
    /// assert!(matches!(writer.check_unchanged(), Err(Error::Moved { .. })));
    /// std::fs::rename(path.with_extension("moved"), &path)?;
    /// writer.check_unchanged()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`Error::Moved`] or [`Error::LengthChanged`]. An error of the check itself (the path cannot be looked up for
    /// another reason than that it names nothing) is no answer, and no error: the write that follows meets the file
    /// system itself.
    pub fn check_unchanged(&self) -> Result<()> {
        if let Some(Location { vfs, path, .. }) = &self.location
            && matches!(vfs.same_file(&self.file, path), Ok(false))
        {
            return Err(Error::Moved { path: path.clone() });
        }
        match self.file.file_len() {
            Ok(len) if len != self.end => Err(Error::LengthChanged { end: self.end, len }),
            _ => Ok(()),
        }
    }

    /// Opens the same container again, read-only and recovered anew (SPEC §4.5.1): what a later read-only open would
    /// find, for a reader that follows a writer's commits (ROADMAP 6.6.6). A container opened by path is reopened at
    /// that path on the same file system, so it follows a compaction that renamed a new file over it (SPEC §4.6); the
    /// reopened container may then be another file, or even another database: compare its `db_uuid`. One opened on a
    /// file is reopened on another handle of that file ([`ContainerFile::try_clone_handle`]). This handle is unchanged.
    ///
    /// ```
    /// use persia_format::block::Compression;
    /// use persia_format::frame::FrameKind;
    /// use persia_storage::container::{Commit, Container, Mode};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let mut writer = Container::create(&path)?;
    /// let reader = Container::open(&path, Mode::ReadOnly)?;
    /// let manifest = writer.append(FrameKind::Manifest, b"manifest 1", Compression::None)?;
    /// writer.commit(Commit { manifest, wal_start: writer.end(), fence_token: 0 })?;
    /// assert_eq!(reader.superblock().seq, 0);
    /// assert_eq!(reader.reopen_read_only()?.superblock().seq, 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`Container::open_in`] or [`Container::open_on`] with [`Mode::ReadOnly`], or the error of
    /// [`ContainerFile::try_clone_handle`].
    pub fn reopen_read_only(&self) -> Result<Self> {
        if let Some(location) = &self.location {
            return Self::open_located(
                Arc::clone(&location.vfs),
                &location.path,
                Mode::ReadOnly,
                Repair::Safe,
                location.own_file,
            );
        }
        let file = self
            .file
            .try_clone_handle()
            .map_err(Error::io("clone the file handle"))?;
        Self::open_on(file, Mode::ReadOnly)
    }

    /// Compacts the container in place (SPEC §4.6): [`Container::compact_into`] a temporary file
    /// `<name>.persia.compact.<nonce>.<n>` next to it, then renames that over the container and syncs the directory.
    /// This handle then works on the new file; frame offsets the caller held are replaced by the returned
    /// [`Relocation`]. Handles that opened the old file keep reading it.
    ///
    /// The path names a complete old or new container at every instant. On an error before the rename, the
    /// temporary file is removed and this handle is as [`Container::compact_into`] left it. A rename that reports an
    /// error may have happened: if the path is not seen to name this handle's file then, the handle is poisoned. The
    /// rename goes to the
    /// canonical path found at open (a symbolic link to the container keeps pointing at it; other hard links to the
    /// file are not supported: they keep the old contents), and is refused if that path no longer names this file
    /// (same device and inode on Unix, same volume and file id on Windows; ADR-0021). If the directory
    /// sync fails after the rename, [`Error::CompactedNotDurable`] carries the [`Relocation`] and this handle moves
    /// to the new file, poisoned.
    ///
    /// # Errors
    /// [`Error::InvalidInput`] if the container was not opened from a path, [`Error::Moved`] if the path names another
    /// file or none, [`Error::CompactedNotDurable`], and the errors of [`Container::compact_into`].
    pub fn compact(
        &mut self,
        live: &[Range<u64>],
        manifest: impl FnOnce(&Relocation) -> Result<Vec<u8>>,
        compression: Compression,
    ) -> Result<Relocation> {
        let (vfs, path) = match &self.location {
            Some(l) => (Arc::clone(&l.vfs), l.path.clone()),
            None => {
                return Err(Error::InvalidInput(
                    "the container was not opened from a path".into(),
                ));
            }
        };
        self.writable()?;
        let dir = parent_or_cwd(&path).to_owned();
        let temp = temp_path(&path, ".compact")?;
        let file = vfs
            .create_new(&temp)
            .map_err(Error::io("create compaction file"))?;
        let discard = |err: Error| match vfs.remove_file(&temp) {
            Ok(()) => err,
            Err(cleanup) => err.removal_also_failed("compact", &temp, &cleanup),
        };
        let locked_by = match self.location.as_ref().and_then(|l| l.lock.as_ref()) {
            Some(_) => LockedBy::Beside,
            None => LockedBy::File,
        };
        let (mut new, relocation) =
            match self.compact_locked_by(file, live, manifest, compression, locked_by) {
                Ok(done) => done,
                Err(err) => return Err(discard(err)),
            };
        // Never rename over a path that no longer names this file (replaced from outside): that file is not ours.
        let refused = match vfs.same_file(&self.file, &path) {
            Ok(true) => None,
            Ok(false) => Some(Error::Moved { path: path.clone() }),
            Err(err) => Some(Error::io("stat")(err)),
        };
        if let Some(refused) = refused {
            drop(new);
            return Err(discard(refused));
        }
        if let Err(err) = vfs.rename(&temp, &path).map_err(Error::io("rename")) {
            drop(new);
            if matches!(vfs.same_file(&self.file, &path), Ok(true)) {
                return Err(discard(err));
            }
            // A rename that reported an error may still have happened: what this handle writes may be in a file that no
            // path names, and never will again. Only a reopen tells (SPEC §4.6).
            self.poisoned = true;
            return Err(err);
        }
        let synced = vfs.sync_dir(&dir);
        new.location = Some(Location {
            vfs,
            path,
            lock: self.location.as_mut().and_then(|l| l.lock.take()),
            own_file: self.location.as_ref().is_some_and(|l| l.own_file),
        });
        new.poisoned = synced.is_err();
        new.mapped = self.mapped.take().map(|mut mapped| {
            mapped.moved_to(&new.file, &new.active.superblock);
            mapped
        });
        *self = new;
        match synced {
            Ok(()) => Ok(relocation),
            Err(source) => Err(Error::CompactedNotDurable { relocation, source }),
        }
    }
}
