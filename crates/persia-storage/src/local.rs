//! The local filesystem backend (`file:///…`, SPEC §10.1.1): one file per object under a root directory.
//!
//! Writes go to a temporary file that is fsynced and then renamed (`put`) or hard-linked (`put_if_absent`) to the
//! object's name, and the directory is fsynced before the call returns, so an acknowledged write survives a crash
//! and readers never see a partial object. File names are encoded ([`name`]) so that every valid key round-trips
//! byte for byte, on case-insensitive and normalizing filesystems too.

pub(crate) mod fs;
mod name;

use core::ops::Range;
use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use bytes::Bytes;
use persia_format::ByteSource;

use crate::causes::Causes;
use crate::container::ContainerFile;
use crate::error::{Error, Op, Result};
use crate::key::{InvalidKey, Key, KeyPrefix};
use crate::meta::{Capabilities, ObjectMeta, PutOutcome};
use crate::side::{self, InUse, SideFile, SideFileKind};
use crate::storage::{Storage, check_range, range_source};
use crate::vfs::{EntryKind, FileType, RealFs, Vfs};
use fs::parent_or_cwd;

/// Distinguishes the temporary files of one process; [`temp_nonce`] distinguishes processes.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How many temporary names `put` tries before giving up. Names carry a random per-process nonce, so stale files of
/// crashed processes (often all pid 1 in containers) and live processes in other pid namespaces almost never collide.
const TEMP_ATTEMPTS: u32 = 64;

/// How often `put_if_absent` retries when the object it collided with is deleted before it can be read.
const LINK_ATTEMPTS: u32 = 8;

/// How often a read retries opening an object that a concurrent `put` is replacing on Windows (SPEC §10.1.1).
const WINDOWS_OPEN_ATTEMPTS: u32 = 10_000;

/// Objects stored as files under a root directory (SPEC §10.1.1, ADR-0012).
///
/// Every operation is atomic with respect to other operations, in this process and in others: `put` replaces the
/// file by `rename`, `put_if_absent` publishes it by `link`, which fails if the name exists. An acknowledged write has
/// been fsynced together with every directory on its path.
///
/// ```
/// use bytes::Bytes;
/// use persia_storage::local::LocalStorage;
/// use persia_storage::{Key, KeyPrefix, PutOutcome, Storage};
///
/// # let dir = tempfile::tempdir()?;
/// let storage = LocalStorage::open(dir.path().join("store"))?;
/// let key = Key::new("manifests/00000000000000000001.mf")?;
/// assert_eq!(storage.put_if_absent(&key, Bytes::from_static(b"m1"))?, PutOutcome::Created);
/// assert_eq!(storage.put_if_absent(&key, Bytes::from_static(b"m2"))?, PutOutcome::AlreadyExists);
/// assert_eq!(&*storage.get_range(&key, 1..2)?, b"1");
/// assert_eq!(storage.list(&KeyPrefix::new("manifests/")?)?.len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct LocalStorage<V: Vfs = RealFs> {
    vfs: V,
    root: PathBuf,
    /// Directories whose entry in their parent this store has fsynced (SPEC §10.1.1): writing into one needs no
    /// further directory sync on its path.
    synced_dirs: Mutex<HashSet<PathBuf>>,
    /// Directories a read found to be real directories all the way from the root (no symbolic link on the path).
    /// Only another program could change that later, which is outside the contract (SPEC §10.1.1).
    real_dirs: Mutex<HashSet<PathBuf>>,
}

impl LocalStorage {
    /// Opens the store rooted at `root` on the operating system's file system, creating the directory (and its
    /// missing parents, durably) if needed.
    ///
    /// # Errors
    /// The OS error if a directory cannot be created or synced, or if `root` exists and is not a directory.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        Self::open_in(RealFs, root)
    }
}

impl<V: Vfs> LocalStorage<V> {
    /// Opens the store rooted at `root` on `vfs`, creating the directory (and its missing parents, durably) if
    /// needed.
    ///
    /// # Errors
    /// The OS error if a directory cannot be created or synced, or if `root` exists and is not a directory.
    pub fn open_in(vfs: V, root: impl Into<PathBuf>) -> io::Result<Self> {
        // Absolute, so a later change of the working directory cannot move the store (SPEC §10.1.1).
        let root = crate::vfs::create_dir_all_synced(&vfs, root)?;
        let synced_dirs = Mutex::new(HashSet::from([root.clone()]));
        let real_dirs = Mutex::new(HashSet::new());
        Ok(Self {
            vfs,
            root,
            synced_dirs,
            real_dirs,
        })
    }

    /// The root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The temporary files of `put`s under the root (`@tmp.*`, SPEC §10.1.1), each with whether a live `put` is
    /// writing it. Removes none: see [`LocalStorage::sweep_temporaries`]. It finds out by taking each file's lock for
    /// an instant; a `put` that meets the lock then removes its file and takes another name, so a listing never
    /// leaves a file behind or makes a `put` fail.
    ///
    /// # Errors
    /// The OS error listing a directory or opening or locking a file.
    pub fn temporaries(&self) -> io::Result<Vec<SideFile>> {
        self.walk_temporaries(None)
    }

    /// Removes the stale temporary files that crashed `put`s left under the root (ADR-0012), and returns every
    /// temporary file found, marking those it removed. They hold no acknowledged data, and `list` skips them.
    ///
    /// A `put` holds its temporary file's lock from before its first write until the name is gone, and a file is
    /// removed only while this holds its lock, so the file of a write in progress, in this process or another, is
    /// never removed. Where files cannot be locked (Windows) none is removed unless `force`: then call it only while
    /// no other process writes to the store, since a racing `put` would fail (it never loses data: nothing
    /// acknowledged lives in a temporary file).
    ///
    /// It walks the whole tree, so the store never runs it on its own: call it at a quiet time, or run
    /// `persia store sweep` (ROADMAP 2.3.8).
    ///
    /// ```
    /// use persia_storage::LocalStorage;
    ///
    /// # let dir = tempfile::tempdir()?;
    /// let storage = LocalStorage::open(dir.path())?;
    /// std::fs::write(dir.path().join("@tmp.0123456789abcdef.0"), b"a crashed put")?;
    /// let swept = storage.sweep_temporaries(false)?;
    /// # #[cfg(unix)]
    /// assert!(swept[0].removed);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// The OS error listing a directory, opening, locking or removing a file, or syncing a directory (files removed
    /// before the error stay removed).
    pub fn sweep_temporaries(&self, force: bool) -> io::Result<Vec<SideFile>> {
        self.walk_temporaries(Some(force))
    }

    /// Finds every temporary file under the root, removing the stale ones if `remove` is set (with `Some(true)`, also
    /// those whose use cannot be checked).
    fn walk_temporaries(&self, remove: Option<bool>) -> io::Result<Vec<SideFile>> {
        let mut found = Vec::new();
        let mut dirs = vec![self.root.clone()];
        while let Some(dir) = dirs.pop() {
            let mut removed_here = false;
            let walked = self.walk_dir(&dir, remove, &mut dirs, &mut found, &mut removed_here);
            // Even after an error: what was removed stays removed across a crash.
            let synced = if removed_here {
                self.vfs.sync_dir(&dir).map_err(|err| with_path(err, &dir))
            } else {
                Ok(())
            };
            match (walked, synced) {
                // The walk's error is the one to report, the failed sync is added to it.
                (Err(err), Err(sync)) => {
                    return Err(side::then_failed(err, "syncing the directory", sync));
                }
                (walked, synced) => walked.and(synced)?,
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }

    /// One directory of [`LocalStorage::walk_temporaries`]: queues its subdirectories, checks its temporary files.
    fn walk_dir(
        &self,
        dir: &Path,
        remove: Option<bool>,
        dirs: &mut Vec<PathBuf>,
        found: &mut Vec<SideFile>,
        removed_here: &mut bool,
    ) -> io::Result<()> {
        for entry in self.vfs.read_dir(dir).map_err(|err| with_path(err, dir))? {
            let path = dir.join(&entry.name);
            match entry.kind {
                // Listed without following links: a directory here is a real one.
                FileType::Dir => dirs.push(path),
                FileType::File if entry.name.to_str().is_some_and(is_temp_name) => {
                    if let Some(file) = self.check_temp(path, remove)? {
                        *removed_here |= file.removed;
                        found.push(file);
                    }
                }
                FileType::File | FileType::Other => {}
            }
        }
        Ok(())
    }

    /// Whether the temporary file at `path` is in use, removing it if `remove` allows; `None` if it is gone.
    fn check_temp(&self, path: PathBuf, remove: Option<bool>) -> io::Result<Option<SideFile>> {
        let file = match self.vfs.open(&path, false) {
            Ok(file) => file,
            // Renamed or removed by its `put` meanwhile; on Windows, being removed (pending deletion refuses opens).
            Err(err)
                if err.kind() == io::ErrorKind::NotFound
                    || (cfg!(windows) && err.kind() == io::ErrorKind::PermissionDenied) =>
            {
                return Ok(None);
            }
            Err(err) => return Err(with_path(err, &path)),
        };
        let (in_use, locked) = side::in_use(&file).map_err(|err| with_path(err, &path))?;
        let removable = match in_use {
            InUse::No => remove.is_some(),
            InUse::Unknown => remove == Some(true),
            InUse::Yes => false,
        };
        let kept = if removable {
            // While the lock is held: a `put` that created the file but has not locked it yet finds it gone, and
            // takes another name.
            match self.vfs.remove_file(&path) {
                Ok(()) => None,
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(err) => Some(Err(err)),
            }
        } else {
            Some(Ok(()))
        };
        let removed = kept.is_none();
        if let Some(kept) = kept {
            let kept = if locked {
                side::unlock_kept(&file, kept)
            } else {
                kept
            };
            kept.map_err(|err| with_path(err, &path))?;
        }
        drop(file);
        Ok(Some(SideFile {
            path,
            kind: SideFileKind::Temporary,
            in_use,
            removed,
        }))
    }

    /// The directory holding `key`'s file, and the file's path.
    fn object_path(&self, key: &Key) -> Result<(PathBuf, PathBuf)> {
        let invalid = |defect| {
            Error::InvalidKey(InvalidKey {
                key: key.as_str().to_owned(),
                defect,
            })
        };
        let mut dir = self.root.clone();
        let mut segments = key.segments().peekable();
        while let Some(segment) = segments.next() {
            if segments.peek().is_none() {
                let file = dir.join(name::file_name(segment).map_err(invalid)?);
                check_path_len(&dir, &file).map_err(invalid)?;
                return Ok((dir, file));
            }
            dir.push(name::dir_name(segment).map_err(invalid)?);
        }
        // A key has at least one segment.
        Err(invalid(crate::key::KeyDefect::Empty))
    }

    /// Creates `dir` (below the root) if needed and makes its entry, and every entry on its path, durable.
    fn ensure_dir(&self, dir: &Path) -> io::Result<()> {
        if self.is_synced(dir) {
            return Ok(());
        }
        let relative = dir
            .strip_prefix(&self.root)
            .map_err(|_| io::Error::other("object directory outside the store root"))?;
        let mut path = self.root.clone();
        for component in relative.components() {
            path.push(component);
            if self.is_synced(&path) {
                continue;
            }
            match self.vfs.create_dir(&path) {
                Ok(()) => {}
                // Not followed if it is a symbolic link: writes never leave the root through a planted link.
                Err(err)
                    if err.kind() == io::ErrorKind::AlreadyExists
                        && self.vfs.entry_kind(&path)? == EntryKind::Dir => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(io::Error::other(format!(
                        "{} exists and is not a directory",
                        path.display()
                    )));
                }
                Err(err) => return Err(err),
            }
            // Synced whoever created it: another writer may not have synced it yet (SPEC §10.1.1).
            self.vfs.sync_dir(parent_or_cwd(&path))?;
            self.synced_dirs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(path.clone());
        }
        Ok(())
    }

    fn is_synced(&self, dir: &Path) -> bool {
        // A set insert cannot be left half-done by a panic, so a poisoned lock is safe to keep using.
        self.synced_dirs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(dir)
    }

    /// Whether `dir` (below the root) and every directory between it and the root is a real directory: reads do not
    /// follow a symbolic link planted on the path, as `list` does not (SPEC §10.1.1). Missing is `false`.
    fn is_real_dir(&self, dir: &Path) -> io::Result<bool> {
        let known = |dir: &Path| {
            self.is_synced(dir)
                || self
                    .real_dirs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains(dir)
        };
        if known(dir) {
            return Ok(true);
        }
        let relative = dir
            .strip_prefix(&self.root)
            .map_err(|_| io::Error::other("object directory outside the store root"))?;
        let mut path = self.root.clone();
        for component in relative.components() {
            path.push(component);
            if known(&path) {
                continue;
            }
            match self.vfs.entry_kind(&path) {
                Ok(EntryKind::Dir) => {}
                Ok(_) => return Ok(false),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Ok(false);
                }
                Err(err) => return Err(err),
            }
        }
        self.real_dirs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(dir.to_path_buf());
        Ok(true)
    }

    /// Opens `key`'s file for reading. A missing file, or an entry `list` would skip (not a regular file, a symbolic
    /// link on the path, a foreign file where a directory of the path should be), is [`Error::NotFound`].
    fn open_object(&self, op: Op, key: &Key, dir: &Path, path: &Path) -> Result<V::File> {
        match self.is_real_dir(dir) {
            Ok(true) => {}
            Ok(false) => return Err(Error::NotFound { key: key.clone() }),
            Err(err) => return Err(io_error(op, key, err)),
        }
        self.open_regular(path).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
                Error::NotFound { key: key.clone() }
            }
            _ => io_error(op, key, err),
        })
    }

    /// Forgets every synced directory but the root, after one turned out to be missing (removed by an operator):
    /// the next write recreates and resyncs its path.
    fn forget_synced_dirs(&self) {
        let mut dirs = self
            .synced_dirs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        dirs.retain(|dir| *dir == self.root);
    }

    /// Writes `data` to a new temporary file in `dir` and fsyncs it. The returned handle holds the file's lock, so
    /// [`LocalStorage::sweep_temporaries`] leaves it alone: keep it until the file is renamed or removed. `None` where
    /// files cannot be locked (Windows): the file is closed, as a rename of an open file may fail there.
    fn write_temp(&self, dir: &Path, data: &[u8]) -> io::Result<(PathBuf, Option<V::File>)> {
        for _ in 0..TEMP_ATTEMPTS {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            // Starts with `@`, which no encoded segment contains, so `list` never decodes it (SPEC §10.1.1).
            let path = dir.join(format!("@tmp.{:016x}.{n}", temp_nonce()));
            let file = match self.vfs.create_new(&path) {
                Ok(file) => file,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            // A sweep removes a temporary file only while holding its lock, and a listing takes it for an instant.
            // One that locked this file between its creation and here has removed it (the name is no longer this
            // file), or holds it now: then this `put` removes it itself, as a listing would leave it, and either way
            // takes another name.
            // A name this `put` leaves behind after an error is unlocked first, if it holds the lock (ADR-0019 decision
            // 7): a child forked meanwhile would keep it past the close.
            let locked = match side::try_lock(&file) {
                Ok(Some(true)) => match self.vfs.same_file(&file, &path) {
                    Ok(true) => true,
                    // The name is gone or another file's: no one can meet this file's lock.
                    Ok(false) => continue,
                    Err(err) => return Err(self.discard_temp(&path, Some(file), err)),
                },
                // Only where files lock (Unix), where removing an open file is fine.
                Ok(Some(false)) => match self.vfs.remove_file(&path) {
                    Err(err) if err.kind() != io::ErrorKind::NotFound => {
                        // Closed first, as on every path that holds no lock.
                        drop(file);
                        return Err(self.discard_temp(&path, None, err));
                    }
                    _ => continue,
                },
                Ok(None) => false,
                Err(err) => {
                    drop(file);
                    return Err(self.discard_temp(&path, None, err));
                }
            };
            if let Err(err) = file.write_all_at(data, 0).and_then(|()| file.sync_all()) {
                return Err(self.discard_temp(&path, locked.then_some(file), err));
            }
            return Ok((path, locked.then_some(file)));
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("no free temporary file name in {}", dir.display()),
        ))
    }

    /// Writes a synced temporary file for `key`, after creating its directory: the directory, the object path, the
    /// temporary path and its locked handle ([`LocalStorage::write_temp`]).
    fn prepare(
        &self,
        op: Op,
        key: &Key,
        data: &[u8],
    ) -> Result<(PathBuf, PathBuf, PathBuf, Option<V::File>)> {
        let (dir, path) = self.object_path(key)?;
        let write = || {
            self.ensure_dir(&dir)
                .and_then(|()| self.write_temp(&dir, data))
        };
        let (temp, file) = match write() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                self.forget_synced_dirs();
                write()
            }
            written => written,
        }
        .map_err(|err| io_error(op, key, err))?;
        Ok((dir, path, temp, file))
    }

    /// `put_if_absent` after the temporary file is written; the caller removes it.
    fn link_or_resolve(&self, data: &Bytes, path: &Path, temp: &Path) -> io::Result<PutOutcome> {
        for _ in 0..LINK_ATTEMPTS {
            match self.vfs.hard_link(temp, path) {
                Ok(()) => return Ok(PutOutcome::Created),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
            // SPEC §10.1: the object found may be this caller's own earlier attempt.
            match self.read_file(path) {
                Ok(existing) if existing == *data => return Ok(PutOutcome::Created),
                Ok(_) => return Ok(PutOutcome::AlreadyExists),
                // Deleted since the link failed: the name is free again.
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::other(
            "the object was replaced and deleted on every attempt",
        ))
    }

    /// Appends every object below `dir` (whose keys start with `base`) to `out`; with `filter`, only names whose
    /// segment starts with it.
    fn collect(
        &self,
        dir: &Path,
        base: &str,
        filter: Option<&str>,
        out: &mut Vec<ObjectMeta>,
    ) -> io::Result<()> {
        // A deeper tree holds no valid key; stopping here bounds the recursion (one open directory per level, at
        // most ~512) on a hostile tree.
        if base.len() > Key::MAX_LEN {
            return Ok(());
        }
        let entries = match self.vfs.read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        for entry in entries {
            let file_name = &entry.name;
            // A name that is not even UTF-8 was not written by Persia.
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let (encoded, is_dir) = match file_name.strip_suffix(name::DIR_MARKER) {
                Some(encoded) => (encoded, true),
                None => (file_name, false),
            };
            let Some(segment) = name::decode(encoded) else {
                continue;
            };
            if filter.is_some_and(|f| !segment.starts_with(f)) {
                continue;
            }
            // Symbolic links and other entries Persia never creates are skipped, never followed.
            match (is_dir, entry.kind) {
                (true, FileType::Dir) => {
                    self.collect(
                        &dir.join(&entry.name),
                        &format!("{base}{segment}/"),
                        None,
                        out,
                    )?;
                }
                (false, FileType::File) => {
                    let Ok(key) = Key::new(format!("{base}{segment}")) else {
                        continue;
                    };
                    // Only matching names reach a `stat`: temporary files and other prefixes never do.
                    let (size, last_modified) = match self.vfs.entry_kind(&dir.join(&entry.name)) {
                        Ok(EntryKind::File { len, modified }) => (len, modified),
                        // Deleted, or replaced by something else, since the directory was read.
                        Ok(_) => continue,
                        Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                        Err(err) => return Err(err),
                    };
                    out.push(ObjectMeta {
                        key,
                        size,
                        last_modified,
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl<V: Vfs> Storage for LocalStorage<V> {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource> {
        check_range(key, &range)?;
        let (dir, path) = self.object_path(key)?;
        let io = |err| io_error(Op::GetRange, key, err);
        let file = self.open_object(Op::GetRange, key, &dir, &path)?;
        let len = file.file_len().map_err(io)?;
        // Checked before allocating: the range comes from metadata that may be corrupt.
        if range.end > len {
            return Err(Error::ShortRead {
                key: key.clone(),
                returned: len.saturating_sub(range.start),
                requested: range,
            });
        }
        let want = usize::try_from(range.end.saturating_sub(range.start)).map_err(|_| {
            io(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "range larger than the address space",
            ))
        })?;
        let mut buf = vec![0; want];
        match file.read_exact_at(&mut buf, range.start) {
            Ok(()) => range_source(key, range, Bytes::from(buf)),
            // Truncated since the length check, by something other than Persia (objects are never rewritten).
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                let len = file.file_len().map_err(io)?;
                Err(Error::ShortRead {
                    key: key.clone(),
                    returned: len.saturating_sub(range.start),
                    requested: range,
                })
            }
            Err(err) => Err(io(err)),
        }
    }

    fn get(&self, key: &Key) -> Result<Bytes> {
        let (dir, path) = self.object_path(key)?;
        let file = self.open_object(Op::Get, key, &dir, &path)?;
        read_all(&file)
            .map(Bytes::from)
            .map_err(|err| io_error(Op::Get, key, err))
    }

    fn put(&self, key: &Key, data: Bytes) -> Result<()> {
        let (dir, path, temp, lock) = self.prepare(Op::Put, key, &data)?;
        let io = |err| io_error(Op::Put, key, err);
        // The lock is held until the temporary name is gone, so a sweep never takes the file (ADR-0012). After a
        // rename it follows the file to the object's name, where nothing takes locks: the close releases it, or a
        // forked copy of the descriptor does at its `exec`, and no one waits for it meanwhile. So only a failed
        // `put` unlocks, and an unlock never turns a durable `put` into an error.
        match self.vfs.rename(&temp, &path) {
            Ok(()) => drop(lock),
            Err(err) => return Err(io(self.discard_temp(&temp, lock, err))),
        }
        self.vfs.sync_dir(&dir).map_err(io)
    }

    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome> {
        let (dir, path, temp, lock) = self.prepare(Op::PutIfAbsent, key, &data)?;
        let io = |err| io_error(Op::PutIfAbsent, key, err);
        let linked = self.link_or_resolve(&data, &path, &temp);
        // As in `put`: once the temporary name is gone the lock is left to the close; while it stays, the lock is
        // released first, so a forked copy of the descriptor cannot keep it (ADR-0019 decision 7).
        let removed = match (self.vfs.remove_file(&temp), &lock) {
            (Err(err), Some(file)) => Err(side::unlock_after(file, err)),
            (removed, _) => removed,
        };
        drop(lock);
        let outcome = match (linked, removed) {
            (Ok(outcome), Ok(())) => outcome,
            // The link error is the one to report; a failed cleanup only leaves a skipped temporary file.
            (Err(err), Err(cleanup)) => {
                return Err(io(side::then_failed(
                    err,
                    format!("removing temporary file {}", temp.display()),
                    cleanup,
                )));
            }
            (Err(err), Ok(())) | (Ok(_), Err(err)) => return Err(io(err)),
        };
        // For every outcome: an object found may be this caller's earlier attempt or another writer's, linked but not
        // yet synced. What this call reports is durable.
        self.vfs.sync_dir(&dir).map_err(io)?;
        Ok(outcome)
    }

    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
        // SPEC §10.1: the directory part names a directory; the last part only filters names, never a path.
        let (dir_part, last) = match prefix.as_str().rsplit_once('/') {
            Some((dir_part, last)) => (Some(dir_part), last),
            None => (None, prefix.as_str()),
        };
        let io = |source| Error::Io {
            op: Op::List,
            target: prefix.as_str().to_owned(),
            source,
        };
        // A missing root is an error, not an empty store: an unmounted volume must not look like "no manifests".
        if !self.vfs.is_dir(&self.root).map_err(io)? {
            return Err(io(io::Error::other("the store root is not a directory")));
        }
        let mut dir = self.root.clone();
        let mut base = String::new();
        if let Some(dir_part) = dir_part {
            for segment in dir_part.split('/') {
                // No object can live under a directory that cannot exist.
                let Ok(name) = name::dir_name(segment) else {
                    return Ok(Vec::new());
                };
                dir.push(name);
                // A file, a symbolic link or nothing where the directory should be: `list("")` skips it, so nothing
                // matches here either (and a link never leads outside the root).
                match self.vfs.entry_kind(&dir) {
                    Ok(EntryKind::Dir) => {}
                    Ok(_) => return Ok(Vec::new()),
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) =>
                    {
                        return Ok(Vec::new());
                    }
                    Err(err) => return Err(io(err)),
                }
            }
            base = format!("{dir_part}/");
        }
        let mut out = Vec::new();
        self.collect(&dir, &base, Some(last), &mut out)
            .map_err(io)?;
        out.sort_unstable_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    fn delete(&self, key: &Key) -> Result<()> {
        let (dir, path) = self.object_path(key)?;
        let io = |err| io_error(Op::Delete, key, err);
        // Never through a symbolic link on the path: that would remove a file outside the root.
        if !self.is_real_dir(&dir).map_err(io)? {
            return Ok(());
        }
        match self.vfs.remove_file(&path) {
            Ok(()) => self.vfs.sync_dir(&dir).map_err(io),
            // Missing, or a file where a directory of the path should be: no such object.
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(())
            }
            Err(err) => Err(io(err)),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            conditional_put: true,
            // No file system offers a rename or a link on the condition of a version; its container has a file lock.
            compare_and_swap: false,
            strong_list: true,
            append: false,
        }
    }
}

/// Rejects an object whose file, or its temporary file in `dir`, would have a path over the platform limit.
fn check_path_len(dir: &Path, file: &Path) -> core::result::Result<(), crate::key::KeyDefect> {
    let Some(max) = name::MAX_PATH_LEN else {
        return Ok(());
    };
    let temp = dir
        .as_os_str()
        .len()
        .saturating_add(1)
        .saturating_add(name::MAX_TEMP_NAME_LEN);
    let len = file.as_os_str().len().max(temp);
    if len > max {
        return Err(crate::key::KeyDefect::PathTooLong { len, max });
    }
    Ok(())
}

fn io_error(op: Op, key: &Key, source: io::Error) -> Error {
    Error::Io {
        op,
        target: key.as_str().to_owned(),
        source,
    }
}

/// The whole of an object's file. Objects are never rewritten in place (`put` renames a new file over the name), so
/// the length read first is the length of the file.
fn read_all<F: ContainerFile>(file: &F) -> io::Result<Vec<u8>> {
    let oom = || {
        io::Error::new(
            io::ErrorKind::OutOfMemory,
            "cannot allocate a buffer for the whole file",
        )
    };
    let len = usize::try_from(file.file_len()?).map_err(|_| oom())?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|_| oom())?;
    buf.resize(len, 0);
    file.read_exact_at(&mut buf, 0)?;
    Ok(buf)
}

impl<V: Vfs> LocalStorage<V> {
    /// Opens `path` if it is a regular file. Symbolic links and FIFOs are neither followed nor opened (a FIFO would
    /// block): Persia never creates them, and `list` skips them (SPEC §10.1.1).
    fn open_regular(&self, path: &Path) -> io::Result<V::File> {
        // On Windows, a name that a concurrent `put` is replacing can briefly refuse to open (`ERROR_ACCESS_DENIED`
        // while the replaced file is pending deletion); the replace completes in microseconds, so retry a little.
        // Elsewhere a refusal is a real permission error.
        let attempts = if cfg!(windows) {
            WINDOWS_OPEN_ATTEMPTS
        } else {
            1
        };
        let mut result = self.try_open_regular(path);
        for _ in 1..attempts {
            match &result {
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    std::thread::yield_now();
                    result = self.try_open_regular(path);
                }
                _ => break,
            }
        }
        result
    }

    fn try_open_regular(&self, path: &Path) -> io::Result<V::File> {
        if !matches!(self.vfs.entry_kind(path)?, EntryKind::File { .. }) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "not a regular file",
            ));
        }
        self.vfs.open(path, false)
    }

    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        read_all(&self.open_regular(path)?)
    }

    /// Removes a temporary file after `err`, and returns `err`, adding a failed removal to it: a leftover temporary
    /// file is skipped by `list` and holds no acknowledged data, so the write's own error is the one to report.
    ///
    /// `lock` is the file's handle if it holds the file's lock. If the name stays, the lock is released before the
    /// handle is closed: a child forked meanwhile keeps a copy of the descriptor until its `exec`, and with it the
    /// lock, so the next sweep would find the stale file in use (ADR-0019 decision 7). A removed name needs no unlock:
    /// no one can meet the lock.
    fn discard_temp(&self, temp: &Path, lock: Option<V::File>, err: io::Error) -> io::Error {
        let removed = self.vfs.remove_file(temp);
        let removed = match (removed, &lock) {
            (Err(cleanup), Some(file)) => Err(side::unlock_after(file, cleanup)),
            (removed, _) => removed,
        };
        // Closed here, after the unlock and before the caller reports the error.
        drop(lock);
        match removed {
            Ok(()) => err,
            Err(cleanup) => side::then_failed(
                err,
                format!("removing temporary file {}", temp.display()),
                cleanup,
            ),
        }
    }
}

/// A random value per process for temporary names: `RandomState` seeds its keys from the OS in each process.
pub(crate) fn temp_nonce() -> u64 {
    static NONCE: OnceLock<u64> = OnceLock::new();
    *NONCE.get_or_init(|| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.finish()
    })
}

/// Whether `name` is a temporary file name of [`LocalStorage::write_temp`]: `@tmp.<16 hex digits>.<n>`.
fn is_temp_name(name: &str) -> bool {
    let Some((nonce, n)) = name.strip_prefix("@tmp.").and_then(|r| r.split_once('.')) else {
        return false;
    };
    nonce.len() == 16
        && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// `err` with `path` in its message, keeping its kind.
#[allow(clippy::needless_pass_by_value)] // Used as `map_err(|err| with_path(err, ..))`: the error is replaced.
fn with_path(err: io::Error, path: &Path) -> io::Error {
    io::Error::new(err.kind(), format!("{}: {}", path.display(), Causes(&err)))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use super::{is_temp_name, with_path};
    use crate::side::then_failed;

    /// The path goes in front of the error's text with its causes: a double failure keeps its first failure, which
    /// is its source and not in its own text (ROADMAP 10.5.58).
    #[test]
    fn with_path_keeps_the_causes() {
        let err = then_failed(
            io::Error::new(io::ErrorKind::PermissionDenied, "remove failed"),
            "unlocking the file",
            io::Error::other("unlock failed"),
        );
        let err = with_path(err, Path::new("/db/app.persia.lock"));
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            err.to_string(),
            "/db/app.persia.lock: unlocking the file then failed (unlock failed), after the first error: remove failed"
        );
    }

    #[test]
    fn only_put_temporary_names_are_temporaries() {
        assert!(is_temp_name("@tmp.0123456789abcdef.0"));
        assert!(is_temp_name("@tmp.0123456789ABCDEF.42"));
        for name in [
            "@tmp.0123456789abcdef",
            "@tmp.0123456789abcdef.",
            "@tmp.0123456789abcde.1",
            "@tmp.0123456789abcdeg.1",
            "@tmp.0123456789abcdef.1x",
            "tmp.0123456789abcdef.1",
            "a@",
            "app.persia.tmp.0123456789abcdef.1",
        ] {
            assert!(!is_temp_name(name), "{name}");
        }
    }
}
