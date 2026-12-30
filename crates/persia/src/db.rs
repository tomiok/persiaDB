//! The database handle (SPEC §8.1, §8.4; ROADMAP 10.1.1, 10.1.9, 10.2.3; ADR-0064).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use persia_blob::PackStore;
use persia_blob::pack::PackPoisoned;
use persia_engine::db::{DatabaseReader, ReadOnlyDatabase, Snapshot, create_parent_dirs};
use persia_engine::segment::BlockCache;
use persia_engine::wal::Durability;

use crate::error::Classified as _;
use crate::internal::blob::Blobs;
use crate::internal::documents::{BlobDatabase, Error as DocumentsError, ReadOnlyBlobDatabase};
use crate::maintenance::{Signals, Thread};
use crate::options::OpenOptions;
use crate::{Error, ErrorCode, Result};

/// The writer: the engine's database with its blob pack.
pub(crate) type Writer = BlobDatabase<PackStore>;

/// What reads of a read-write database use, so that they never take the writer's mutex.
struct ReadSide {
    /// Loads the latest published snapshot without a lock (SPEC §8.4).
    reader: DatabaseReader,
    /// The blob store and the writer's pin set, shared with the writer.
    blobs: Blobs<PackStore>,
}

/// How the database is open.
enum Mode {
    /// The single writer of the file (SPEC §8.4).
    ReadWrite {
        /// The writer mutex: one write at a time. `None` once closed.
        writer: Mutex<Option<Box<Writer>>>,
        /// `None` once closed.
        reads: RwLock<Option<ReadSide>>,
        /// Whether either file stopped being written, for who asks without a lock.
        stopped: Stopped,
        /// How writes and the close reach the maintenance thread (ADR-0064).
        signals: Signals,
        /// The maintenance thread; `None` before it starts and once the close took it.
        thread: Mutex<Option<Thread>>,
    },
    /// A reader beside whoever writes the file. `None` once closed; a refresh takes the write lock.
    ReadOnly(RwLock<Option<Box<ReadOnlyBlobDatabase>>>),
}

/// Whether a read-write database stopped writing (SPEC §8.4 "Whether the writer stopped"), read without the writer
/// mutex, which a commit holds for as long as it runs.
struct Stopped {
    /// The engine's database is poisoned: noted when a call that had the writer ends, before it gives the mutex back.
    database: AtomicBool,
    /// The blob pack is.
    pack: PackPoisoned,
}

impl Stopped {
    /// Notes the state `db` is in, after a call that may have written.
    fn note(&self, db: &Writer) {
        if db.log().is_poisoned() {
            self.database.store(true, Ordering::Release);
        }
    }
}

/// The state every handle of one open database shares.
pub(crate) struct Inner {
    path: PathBuf,
    /// The durability of writes through handles that did not choose their own.
    durability: Durability,
    /// The options of the open, for what a refresh opens again.
    pub(crate) options: OpenOptions,
    /// Set first by a close or a drop: later calls on any handle fail with [`ErrorCode::Closed`].
    closed: AtomicBool,
    /// One refresh at a time, from its reopen to its swap: two racing ones would otherwise swap in their reopens out of
    /// order, and the later swap would refuse the older one as `RefreshedOlder`. Reads never take it.
    refreshing: Mutex<()>,
    /// The database's own block cache (SPEC §10.6): every segment it opens, at the open, in a refresh, a flush or a merge,
    /// reads through it.
    block_cache: Arc<BlockCache>,
    /// The file a read-write open copied a corrupt tail of the container to before truncating it, if it did.
    quarantined: Option<PathBuf>,
    mode: Mode,
}

/// An open database: one `.persia` file (and its blob pack beside it), opened in this process.
///
/// `Db::open(path)` just works: it creates the file when it is missing (SPEC §8.1) and needs no configuration
/// and no server. A `Db` is `Send + Sync`: share it by reference or in an `Arc`. It is not `Clone`, because
/// closing it is one event: [`Db::close`] consumes it.
///
/// A database has one writer at a time, across processes (SPEC §8.4): a second read-write open fails at once.
/// Other processes, and other handles in this one, open it read-only ([`OpenOptions::read_only`]).
///
/// Reads take no lock and never wait for a write: each one loads the latest published state of the database (SPEC
/// §8.4), so it sees every write that returned before it started. A read-only `Db` shows one state, the one its
/// open found, until [`Db::refresh`].
///
/// **Read-your-writes** (SPEC §8.4): on a read-write `Db`, a read that starts after a write returned sees it, from
/// any handle and any thread, at every [`Durability`], committed or not. A [`Collection::put_batch`](crate::Collection::put_batch)
/// that returns `Ok` is seen whole from then on. Durability decides what survives a crash, not what reads see.
///
/// **Background work** (ADR-0064): a read-write `Db` commits and merges on its own maintenance thread, as the open's
/// [`OpenOptions`] say (`idle_flush`, `commit_interval`, `memtable_bytes`, `merge_threads`). A program only opens,
/// writes and closes; [`Db::close`] joins that thread.
///
/// ```
/// use persia::Db;
///
/// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
/// # let dir = tempfile::tempdir()?;
/// let path = dir.path().join("app.persia");
/// let db = Db::open(&path)?; // created: it did not exist
/// assert_eq!(db.path(), path);
/// db.close()?;
/// let db = Db::open(&path)?; // opened: it is never replaced
/// # drop(db);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Db {
    pub(crate) inner: Arc<Inner>,
}

impl fmt::Debug for Db {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Db")
            .field("path", &self.inner.path)
            .field("read_only", &self.is_read_only())
            .field("closed", &self.inner.closed.load(Ordering::SeqCst))
            .finish()
    }
}

impl Db {
    /// Opens the database at `location`, creating it if no file is there: [`OpenOptions::new`]`().open(location)`.
    ///
    /// `location` is a filesystem path, or a URL. It is a URL only when it starts with `scheme://`, so
    /// `C:\data\app.persia` is a path. The only scheme this build opens is `file://`, with an empty host or
    /// `localhost` and a percent-encoded absolute path: `file:///var/lib/app.persia`.
    ///
    /// The open is SQLite-like (SPEC §8.1): when no file is at the path it creates the missing parent directories,
    /// then the database; an existing database is opened, never replaced. Opens that race on a missing path agree:
    /// one creates the database, and each other one opens it or fails as a second writer.
    ///
    /// ```
    /// use persia::{Db, ErrorCode};
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let path = dir.path().join("data/2026/app.persia");
    /// let db = Db::open(&path)?; // creates data/ and data/2026/, then the database
    /// db.close()?;
    /// assert!(path.is_file());
    ///
    /// // Cloud schemes are named by SPEC §10.2 and have no backend in this build; nor does any other scheme.
    /// assert_eq!(Db::open("s3://bucket/app").unwrap_err().code(), ErrorCode::Unsupported);
    /// assert_eq!(Db::open("ftp://host/app").unwrap_err().code(), ErrorCode::Unsupported);
    /// // A malformed file:// or cloud URL is the caller's mistake (here, S3 bucket names are lowercase).
    /// assert_eq!(Db::open("file://host/app").unwrap_err().code(), ErrorCode::InvalidArgument);
    /// assert_eq!(Db::open("s3://My_Bucket/app").unwrap_err().code(), ErrorCode::InvalidArgument);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// - [`ErrorCode::InvalidArgument`]: an empty location, a malformed `file://` URL, an `s3://`, `gs://` or `az://`
    ///   URL whose names or prefix break SPEC §10.2's rules, a path under a file that is not a directory, a path with
    ///   no file name (`missing/..`) where the open would create the file;
    /// - [`ErrorCode::Unsupported`]: any scheme but `file://` (`s3://`, `gs://`, `az://` and `memory://` have no
    ///   backend in this build yet), or a file written by a newer format;
    /// - [`ErrorCode::NotFound`]: no file at the path, and the open does not create one;
    /// - [`ErrorCode::Conflict`]: another read-write handle has the database open, in this process or another;
    ///   or a blob pack (`<name>.persia.blobs`) is at the path of a database to create;
    /// - [`ErrorCode::Corrupt`]: the file is not a database, or is damaged;
    /// - [`ErrorCode::Io`]: the file system failed;
    /// - [`ErrorCode::Transient`]: the file kept appearing and vanishing while it was opened.
    pub fn open(location: impl AsRef<Path>) -> Result<Self> {
        OpenOptions::new().open(location)
    }

    /// Opens the database at the filesystem path `path` as `options` say, and starts its maintenance thread when it
    /// is read-write.
    pub(crate) fn open_at(path: PathBuf, options: &OpenOptions) -> Result<Self> {
        let block_cache = options.new_block_cache(container_len_of(&path));
        let mode = if options.read_only {
            open_read_only(&path, options, &block_cache)?
        } else {
            open_read_write(&path, options, &block_cache)?
        };
        let quarantined = quarantined_by(&mode);
        let db = Self {
            inner: Arc::new(Inner {
                path,
                durability: options.durability,
                options: options.clone(),
                closed: AtomicBool::new(false),
                refreshing: Mutex::new(()),
                block_cache,
                quarantined,
                mode,
            }),
        };
        if let Mode::ReadWrite { thread, .. } = &db.inner.mode {
            // On an error `db` drops here: with no thread to stop, the drop closes the database itself.
            let started = Thread::start(&db.inner)?;
            *lock(thread) = Some(started);
        }
        Ok(db)
    }

    /// The path the database was opened at: the one given, or the one a `file://` URL named.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let db = persia::Db::open(&path)?;
    /// assert_eq!(db.path(), path);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Whether the database was opened read-only ([`OpenOptions::read_only`]): its writes fail with
    /// [`ErrorCode::ReadOnly`].
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// assert!(!db.is_read_only());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.inner.is_read_only()
    }

    /// The file this open copied a corrupt tail of the database file to before truncating it (SPEC §4.4, ADR-0014),
    /// or `None` if it did not. A read-write open does that when the bytes after the last commit are damaged and no
    /// valid frame there may be an acknowledged write by itself, e.g. after a crash cut a commit whose frames reached
    /// the disk out of order. The file may still hold acknowledged records (a synced log frame damaged on the medium,
    /// whose records a cut commit's segment held), which is why it is kept:
    /// `<name>.persia.quarantine.<offset>.<nonce>.<n>` beside the database (its file name with the suffix appended),
    /// which no open reads or removes (`persia container sweep --quarantine` removes such files). The open also logs a
    /// warning naming it. A read-only open never quarantines.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// use std::io::Write as _;
    /// # let dir = tempfile::tempdir()?;
    /// let path = dir.path().join("app.persia");
    /// let db = persia::Db::open(&path)?;
    /// assert_eq!(db.quarantined(), None);
    /// db.close()?;
    ///
    /// // Damaged bytes after the last commit: copied aside, then truncated.
    /// std::fs::OpenOptions::new().append(true).open(&path)?.write_all(&[0xab; 64])?;
    /// let db = persia::Db::open(&path)?;
    /// let copy = db.quarantined().unwrap();
    /// assert_eq!(std::fs::read(copy)?, [0xab; 64]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn quarantined(&self) -> Option<&Path> {
        self.inner.quarantined()
    }

    /// Brings a read-only database up to what its writer has made durable since the open or the last refresh: its
    /// commits and its logged writes (SPEC §8.4, §8.6). A read-only `Db` shows one fixed state until then: calls made
    /// meanwhile, from any thread, read the same state, and a call that runs during the refresh reads the state before
    /// it or after it, never a mix: the documents and the blob pack are swapped as one event, and a call that arrives
    /// while that event runs waits for it, the pack refresh included (SPEC §10.6; ADR-0064 item 14). A read-write
    /// `Db` always reads its latest writes: there, `refresh` does nothing.
    ///
    /// ```
    /// use persia::OpenOptions;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let writer = persia::Db::open(&path)?;
    /// let reader = OpenOptions::new().read_only(true).open(&path)?;
    /// writer.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?;
    /// assert!(reader.collection("notes").is_err()); // the state the reader opened
    /// reader.refresh()?;
    /// assert!(reader.collection("notes").is_ok());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::Conflict`] if the file at the path is not this database any more (replaced, or an older copy
    /// restored); [`ErrorCode::Corrupt`] if it is damaged; [`ErrorCode::Io`]; [`ErrorCode::Closed`]. The database
    /// keeps the state it had on any error.
    pub fn refresh(&self) -> Result<()> {
        self.inner.refresh()
    }

    /// Closes the database: stops its maintenance thread, which makes the final commit, cancels the merges in
    /// flight and releases the writer lock, so the next open succeeds at once (ADR-0064). It waits for that without
    /// limit, behind a write another thread is making and behind a blob upload in flight (whose bytes are stored
    /// before its document takes the writer). Returns the first error: the first failure of a background
    /// commit or merge since the open, else the final commit's. One that was refused because the file was
    /// changed from outside does not count: the final commit asks about the file again (SPEC §4.5.3). The database is
    /// closed either way, and every
    /// handle on it fails with [`ErrorCode::Closed`] from then on.
    ///
    /// Dropping a `Db` makes the same request but waits at most 5 seconds and cannot report an error (it is
    /// logged). Past that bound the thread is left to finish on its own, and **it keeps the writer lock until it
    /// ends**, so an open right after such a drop can fail with [`ErrorCode::Conflict`]: prefer `close`.
    ///
    /// ```
    /// use persia::Db;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let db = Db::open(&path)?;
    /// db.close()?;
    /// let again = Db::open(&path)?; // the writer lock is free
    /// # drop(again);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::Poisoned`] if a write had failed and stopped the writer, or a thread panicked while it wrote
    /// (nothing more was committed); otherwise as a background commit or the final commit failed:
    /// [`ErrorCode::Io`], [`ErrorCode::Corrupt`], and [`ErrorCode::Conflict`] if the path no longer names the file that is
    /// open: what `Fsync` writes acknowledged is in that file, wherever it was moved, and lost if it was removed (SPEC
    /// §4.5.3).
    pub fn close(self) -> Result<()> {
        self.inner.shut_down(None)
    }

    /// Test hook: runs one maintenance round now (a `tick` and a `merge_step`, ADR-0064 item 9) and returns its
    /// outcome; nothing on a read-only database.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn maintain_now(&self) -> Result<()> {
        self.inner.check_open()?;
        match self.inner.signals() {
            Some(signals) => signals.round_now(),
            None => Ok(()),
        }
    }

    /// The `seq` of the newest commit the database shows (SPEC §8.4, §8.7): the `manifest_seq` a server returns
    /// (SPEC §12.2). Every commit publishes a higher one, so it only grows, also with no write of yours: a flush
    /// ([`Db::commit`], the background commits of [`OpenOptions`](crate::OpenOptions), the commit at close), a
    /// created or dropped collection, a background merge or container compaction. A write that is not committed
    /// yet does not move it, though reads already see the write, and a commit with nothing to flush leaves it as
    /// it is. It is 0 only before a database's first commit; creating a database commits an empty one.
    ///
    /// On a read-write database it is the writer's newest commit, shown once that commit is durable (SPEC §4.5), so
    /// a value read after a call that committed is at least that commit's. On a read-only one it is the commit its
    /// open or last [`Db::refresh`] found: it moves only at a refresh, and never down (a refresh that finds an older
    /// commit fails with [`ErrorCode::Conflict`]).
    ///
    /// The call reads the published state on the caller's thread: it reads no file and waits for no write. On a
    /// read-only database it can wait for a running refresh to swap its state in.
    ///
    /// ```
    /// use persia::Document;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let notes = db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?; // committed
    /// let created = db.committed_seq()?;
    /// notes.put(&Document::new("a"))?;
    /// db.commit()?; // flushes the put into a segment: a later commit
    /// assert!(db.committed_seq()? > created);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::Closed`].
    pub fn committed_seq(&self) -> Result<u64> {
        self.inner.committed_seq()
    }

    /// Whether the database stopped writing until it is opened again (SPEC §8.4): a write, sync or commit of the database
    /// or of its blob pack failed, or a write panicked. The call that failed said so with its own error (an
    /// [`ErrorCode::Io`], say); writes of the file that failed answer [`ErrorCode::Poisoned`] from then on, and reads go
    /// on. Close the database and open it again: recovery decides what survived. A write refused because the file was moved,
    /// removed, replaced or cut from outside (SPEC §4.5.3) failed nothing, and does not count.
    ///
    /// True before the call that failed returns, and also after a background commit or merge that failed, which no
    /// call reports before [`Db::close`]: a program that writes rarely, or a health check, can ask here. False on a
    /// read-only database. It takes no lock and does no I/O, so it never waits, also beside a commit that runs.
    ///
    /// ```
    /// use persia::Document;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let notes = db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?;
    /// notes.put(&Document::new("a"))?;
    /// assert!(!db.is_poisoned()); // every write so far was made
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn is_poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }

    /// Test hook: `f` on the writer (the engine's database with its pack) under the writer mutex, as a write runs:
    /// for what the facade does not offer, such as a blob GC (`BlobDatabase::gc`).
    ///
    /// # Errors
    /// As a write: [`ErrorCode::ReadOnly`], [`ErrorCode::Closed`], [`ErrorCode::Poisoned`].
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn with_writer<T>(&self, f: impl FnOnce(&mut Writer) -> T) -> Result<T> {
        self.inner.write("use the writer", |db| Ok(f(db)))
    }

    /// How the database's block cache is used (SPEC §10.6, ROADMAP 10.2.5), for metrics: every segment the `Db`
    /// opens reads through this one cache, sized by [`OpenOptions::block_cache_bytes`]. It is this `Db`'s own, on a
    /// read-write and on a read-only one: the reads of another `Db`, of the same file too, do not count here. See
    /// [`BlockCacheStats`] for what each number is and when it changes.
    ///
    /// The call reads the counters where they are, on the caller's thread: it reads no file and waits for no write.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let stats = db.block_cache_stats()?;
    /// assert_eq!((stats.capacity, stats.hits, stats.bytes), (64 << 20, 0, 0)); // nothing read yet
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::Closed`].
    pub fn block_cache_stats(&self) -> Result<BlockCacheStats> {
        self.inner.block_cache_stats()
    }

    /// Test hook: whether a read-only database reads its container through a memory mapping (SPEC §4.7).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn is_mapped(&self) -> Result<bool> {
        self.inner.check_open()?;
        match &self.inner.mode {
            Mode::ReadWrite { .. } => Ok(false),
            Mode::ReadOnly(state) => read_lock(state)
                .as_ref()
                .map(|db| db.database().container().is_mapped())
                .ok_or_else(Error::closed),
        }
    }

    /// Test hook: whether the database reads its blob pack through a memory mapping (SPEC §4.7, ROADMAP 10.1.23);
    /// `false` while it has no pack file.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn is_pack_mapped(&self) -> Result<bool> {
        self.inner
            .with_blobs(|blobs| Ok(blobs.store().mapped_range().is_some()))
    }
}

/// How a database's block cache is used ([`Db::block_cache_stats`], SPEC §10.6): two counters since the open, what
/// the cache holds now, and its size.
///
/// - **`hits` and `misses` only grow.** They count the reads of this `Db` since its open, the open's own included,
///   and nothing resets them: not a commit, a merge, or a [`Db::refresh`], which all keep the cache. Their sum is
///   the reads so far, and `hits` over that sum the hit ratio.
/// - **`entries` and `bytes` are what the cache holds at the call.** `bytes` never passes `capacity`. Both fall
///   when the cache evicts to stay within its size, and when a segment is dropped, whose entries leave with it: a
///   merge replaced it, or a [`Db::refresh`] did. Which segments a refresh replaces is not part of this contract.
///   Today it replaces every one, also when it finds nothing new, so the reads after a refresh decode their blocks
///   again. A refresh that keeps the segments that did not change, and their entries, is planned (SPEC §10.6,
///   ROADMAP 6.6.13) for the refreshes that need not load the whole database again: one that follows a commit
///   which flushed writes the reader had already read from the log would still replace every segment.
/// - **They are the open's own, in memory only.** Nothing of the cache is in the file. A `Db` opened again, after
///   a close or beside this one, starts with an empty cache and its counters at 0, and no other `Db` moves these.
///
/// ```
/// use persia::{Db, Document};
///
/// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
/// # let dir = tempfile::tempdir()?;
/// let db = Db::open(dir.path().join("app.persia"))?;
/// let notes = db.create_collection_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)?;
/// notes.put(&Document::new("a"))?;
/// db.commit()?; // into a segment, which reads go through the cache for
///
/// assert!(notes.get("a")?.is_some());
/// let first = db.block_cache_stats()?;
/// assert!(first.misses > 0 && first.bytes > 0 && first.bytes <= first.capacity);
///
/// assert!(notes.get("a")?.is_some()); // the same blocks again: served from the cache
/// let second = db.block_cache_stats()?;
/// assert!(second.hits > first.hits);
/// assert!(second.bytes <= second.capacity);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BlockCacheStats {
    /// Reads served from the cache, since the open.
    pub hits: u64,
    /// Reads that decoded what they read, since the open.
    pub misses: u64,
    /// Entries cached now: decoded blocks and `keyword` dictionaries.
    pub entries: u64,
    /// Decoded bytes cached now: at most `capacity`.
    pub bytes: u64,
    /// The most decoded bytes the cache keeps: the size of the open ([`OpenOptions::block_cache_bytes`], or its
    /// default from the container's length).
    pub capacity: u64,
}
impl Drop for Db {
    fn drop(&mut self) {
        let bound = self.inner.options.drop_wait;
        if let Err(error) = self.inner.shut_down(Some(bound)) {
            tracing::error!(path = %self.inner.path.display(), %error, "closing a dropped database failed");
        }
    }
}

/// The lock of a mutex whose value stays whole if a holder panicked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    /// Closes the database once; later calls do nothing. `bound` is how long to wait for the maintenance thread:
    /// without limit for `close`, a while for `Drop`, past which the thread is detached.
    fn shut_down(&self, bound: Option<Duration>) -> Result<()> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let Mode::ReadWrite {
            signals, thread, ..
        } = &self.mode
        else {
            return self.finish();
        };
        signals.stop();
        let Some(running) = lock(thread).take() else {
            // It never started (a failed open): nobody else drops the database.
            return self.finish();
        };
        let joined = match bound {
            None => running.join(),
            Some(bound) => match running.join_within(bound) {
                Ok(joined) => joined,
                Err(running) => {
                    let handle = running.detach();
                    tracing::error!(
                        path = %self.path.display(),
                        waited = ?bound,
                        "a dropped database's maintenance thread is still running: it makes the final commit and \
                         releases the writer lock when the call holding the writer returns; prefer close()"
                    );
                    if let Some(slot) = &self.options.detached {
                        *lock(slot) = Some(handle);
                    }
                    return Ok(());
                }
            },
        };
        if let Some(result) = joined {
            return result;
        }
        // The thread panicked before its last step: drop the database here, with no final commit.
        if let Err(error) = self.finish() {
            tracing::error!(path = %self.path.display(), %error, "closing after the maintenance thread panicked");
        }
        Err(Error::writer_panicked())
    }

    /// The last step of a close: the final commit (none if a thread panicked holding the writer), the merges in flight
    /// cancelled, then the database dropped, which releases the writer lock. Idempotent.
    pub(crate) fn finish(&self) -> Result<()> {
        match &self.mode {
            Mode::ReadOnly(db) => {
                let closed = db.write().unwrap_or_else(PoisonError::into_inner).take();
                drop(closed);
                Ok(())
            }
            Mode::ReadWrite {
                writer,
                reads,
                stopped,
                ..
            } => {
                let (mut writer, panicked) = match writer.lock() {
                    Ok(guard) => (guard, false),
                    Err(poisoned) => (poisoned.into_inner(), true),
                };
                let result = match (writer.as_mut(), panicked) {
                    (None, _) => Ok(()),
                    // A write panicked half-way: what the memtables hold is unknown, so nothing more is committed.
                    (Some(_), true) => Err(Error::writer_panicked()),
                    (Some(db), false) => {
                        let committed = db.commit().map(drop).map_err(Error::wrap);
                        stopped.note(db);
                        // Nothing a merge in flight did is committed after this (SPEC §8.5).
                        db.log_mut().cancel_merges();
                        committed
                    }
                };
                // The reads' share of the pack first, then the writer, whose pack drops before its container
                // (ADR-0053 item 2): the pack never outlives the container whose lock its proof stood for.
                let closed = reads.write().unwrap_or_else(PoisonError::into_inner).take();
                drop(closed);
                drop(writer.take());
                result
            }
        }
    }

    /// The maintenance thread's signals; `None` on a read-only database.
    pub(crate) fn signals(&self) -> Option<&Signals> {
        match &self.mode {
            Mode::ReadWrite { signals, .. } => Some(signals),
            Mode::ReadOnly(_) => None,
        }
    }

    /// `f` on the writer under the writer mutex, for the maintenance thread: it runs after the close too (its last
    /// round), so the closed flag is not checked.
    pub(crate) fn with_writer<T>(&self, f: impl FnOnce(&mut Writer) -> Result<T>) -> Result<T> {
        let Mode::ReadWrite {
            writer, stopped, ..
        } = &self.mode
        else {
            return Err(Error::read_only("maintain"));
        };
        let mut guard = writer.lock().map_err(|_| Error::writer_panicked())?;
        let db = guard.as_mut().ok_or_else(Error::closed)?;
        let result = f(db);
        stopped.note(db);
        result
    }
}

impl Inner {
    /// The path the database was opened at.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// [`Db::is_read_only`].
    pub(crate) fn is_read_only(&self) -> bool {
        matches!(self.mode, Mode::ReadOnly(_))
    }

    /// [`Db::quarantined`]: set by the open, so it reads no file.
    pub(crate) fn quarantined(&self) -> Option<&Path> {
        self.quarantined.as_deref()
    }

    /// [`Db::committed_seq`]: the `seq` of the published snapshot's manifest (SPEC §8.4). No writer mutex, no I/O.
    pub(crate) fn committed_seq(&self) -> Result<u64> {
        Ok(self.snapshot()?.seq())
    }

    /// [`Db::is_poisoned`]. A write that panicked poisoned the mutex itself, which `is_poisoned` of it tells without
    /// taking it.
    pub(crate) fn is_poisoned(&self) -> bool {
        match &self.mode {
            Mode::ReadWrite {
                writer, stopped, ..
            } => {
                stopped.database.load(Ordering::Acquire)
                    || stopped.pack.get()
                    || writer.is_poisoned()
            }
            Mode::ReadOnly(_) => false,
        }
    }

    /// [`Db::block_cache_stats`].
    pub(crate) fn block_cache_stats(&self) -> Result<BlockCacheStats> {
        self.check_open()?;
        let cache = &self.block_cache;
        let stats = cache.stats();
        Ok(BlockCacheStats {
            hits: stats.hits,
            misses: stats.misses,
            entries: stats.blocks,
            bytes: stats.bytes,
            capacity: cache.capacity(),
        })
    }

    /// [`ErrorCode::Closed`] once the database is closed or dropped.
    pub(crate) fn check_open(&self) -> Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            Err(Error::closed())
        } else {
            Ok(())
        }
    }

    /// The durability of writes through handles that did not choose their own.
    pub(crate) fn durability(&self) -> Durability {
        self.durability
    }

    /// `f` on the blob store reads use: the writer's pack (shared, without the writer mutex) or the read-only pack.
    pub(crate) fn with_blobs<T>(
        &self,
        f: impl FnOnce(&Blobs<PackStore>) -> Result<T>,
    ) -> Result<T> {
        self.check_open()?;
        match &self.mode {
            Mode::ReadWrite { reads, .. } => match read_lock(reads).as_ref() {
                Some(r) => f(&r.blobs),
                None => Err(Error::closed()),
            },
            Mode::ReadOnly(db) => match read_lock(db).as_ref() {
                Some(db) => f(db.blobs()),
                None => Err(Error::closed()),
            },
        }
    }

    /// [`Db::refresh`]: a new read-only open of the documents, taken without the state's lock so reads go on meanwhile
    /// (only another refresh waits), then paired with the pack and swapped in under the write lock
    /// ([`ReadOnlyBlobDatabase::refresh`], ADR-0060). The pack refresh runs under that lock too (SPEC §10.6; ADR-0064
    /// item 14 and its 2026-11-28 amendment): the pack is one handle, shared with every blob read, and it is caught
    /// up in place, so the documents and the pack can change only as one event under the write side. A lookup sees
    /// the pair before that event or the pair after it, never a mix, and waits while the event runs.
    pub(crate) fn refresh(&self) -> Result<()> {
        self.check_open()?;
        let Mode::ReadOnly(state) = &self.mode else {
            return Ok(());
        };
        let _one_at_a_time = lock(&self.refreshing);
        let reopened = ReadOnlyDatabase::open_with_options(
            &self.path,
            &self.options.read_only_options(&self.block_cache),
        )
        .map_err(|e| Error::wrap(e).context(format_args!("refreshing {}", self.path.display())))?;
        #[cfg(feature = "test-hooks")]
        if let Some(hook) = &self.options.refresh_hook {
            (hook.0)(crate::RefreshStep::Reopened);
        }
        let mut guard = state.write().unwrap_or_else(PoisonError::into_inner);
        let db = guard.as_mut().ok_or_else(Error::closed)?;
        #[cfg(feature = "test-hooks")]
        let refreshed = db.refresh_hooked(reopened, || {
            if let Some(hook) = &self.options.refresh_hook {
                (hook.0)(crate::RefreshStep::RefreshingPack);
            }
        });
        #[cfg(not(feature = "test-hooks"))]
        let refreshed = db.refresh(reopened);
        refreshed
            .map(drop)
            .map_err(|e| Error::wrap(e).context(format_args!("refreshing {}", self.path.display())))
    }

    /// [`Db::commit`]: every collection's unflushed writes flushed and committed, under the writer mutex.
    pub(crate) fn commit(&self) -> Result<()> {
        self.write("commit", |db| db.commit().map(drop).map_err(Error::wrap))
    }

    /// What [`Db::backup`](crate::Db::backup) copies (SPEC §4.8): on a read-write database, under the writer mutex, a
    /// commit, then the holds on compaction and GC, then the container's image, then the pack's; on a read-only one,
    /// the images of the state it shows. The mutex is released when this returns: the copy does not hold it.
    pub(crate) fn committed_images(&self) -> Result<crate::backup::Images> {
        let pack_image = |store: &PackStore| store.committed_image().map_err(Error::wrap);
        match &self.mode {
            Mode::ReadWrite { .. } => self.write("back up", |db| {
                db.commit().map_err(Error::wrap)?;
                // The holds first: from here on no compaction or GC replaces a file the images read.
                let holds = crate::backup::Holds::new(db.log().hold_compaction(), db.hold_gc());
                // The container first, then the pack: every blob the commit references was bound before it was
                // logged, so the pack's committed state, taken after, holds it (SPEC §4.8, §9.5).
                let container = db.log().committed_image().map_err(Error::wrap)?;
                let pack = pack_image(db.blobs().store())?;
                Ok(crate::backup::Images::new(
                    container,
                    pack,
                    db.log().container().superblock().seq,
                    Some(holds),
                ))
            }),
            Mode::ReadOnly(state) => {
                self.check_open()?;
                let guard = read_lock(state);
                let db = guard.as_ref().ok_or_else(Error::closed)?;
                let container = db.database().committed_image().map_err(Error::wrap)?;
                let pack = pack_image(db.blobs().store())?;
                Ok(crate::backup::Images::new(
                    container,
                    pack,
                    db.database().container().superblock().seq,
                    None,
                ))
            }
        }
    }

    /// [`ErrorCode::Closed`] once closed, [`ErrorCode::ReadOnly`] (naming `what`) on a read-only database.
    pub(crate) fn check_writable(&self, what: &str) -> Result<()> {
        self.check_open()?;
        match self.mode {
            Mode::ReadWrite { .. } => Ok(()),
            Mode::ReadOnly(_) => Err(Error::read_only(what)),
        }
    }

    /// The latest published snapshot (SPEC §8.4): a read-write database's latest commit plus its memtables, a
    /// read-only one's state as of its open or last refresh. No writer lock is taken.
    pub(crate) fn snapshot(&self) -> Result<Arc<Snapshot>> {
        self.check_open()?;
        match &self.mode {
            Mode::ReadWrite { reads, .. } => read_lock(reads)
                .as_ref()
                .map(|r| r.reader.snapshot())
                .ok_or_else(Error::closed),
            Mode::ReadOnly(db) => read_lock(db)
                .as_ref()
                .map(|db| db.database().snapshot())
                .ok_or_else(Error::closed),
        }
    }

    /// `f` on the writer, under the writer mutex: one write at a time (ADR-0064 item 1). `what` names the write for
    /// the error of a read-only database.
    pub(crate) fn write<T>(
        &self,
        what: &str,
        f: impl FnOnce(&mut Writer) -> Result<T>,
    ) -> Result<T> {
        self.check_open()?;
        let Mode::ReadWrite {
            writer,
            signals,
            stopped,
            ..
        } = &self.mode
        else {
            return Err(Error::read_only(what));
        };
        let mut guard = writer.lock().map_err(|_| Error::writer_panicked())?;
        let db = guard.as_mut().ok_or_else(Error::closed)?;
        let result = f(db);
        stopped.note(db);
        drop(guard);
        // Even a write that failed may have logged something: the next rounds look.
        signals.wrote();
        result
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    // A panic while it was held for writing (a close, a refresh) left its value whole: `Option::take` or a swap.
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a file (or anything else) is at `path`.
fn exists(path: &Path) -> Result<bool> {
    path.try_exists().map_err(|source| {
        Error::with_source(
            ErrorCode::Io,
            format_args!("looking for {}", path.display()),
            source,
        )
    })
}

fn not_found(path: &Path) -> Error {
    Error::new(
        ErrorCode::NotFound,
        format!(
            "no database at {}, and this open does not create one",
            path.display()
        ),
    )
}

/// A path that ends in no file name (`missing/..`) where a database file would be created: the one argument of
/// the container that is the caller's, so the facade refuses it itself, with the caller's code and before anything
/// is created (ROADMAP 13.0.22; ADR-0063, amended). A container's own `InvalidInput` is `Io`.
pub(crate) fn no_file_name(path: &Path) -> Error {
    Error::new(
        ErrorCode::InvalidArgument,
        format!(
            "{} cannot name a database: it has no file name",
            path.display()
        ),
    )
}

/// The engine's or the pack's failure to open the database at `path`, with the path in front.
fn opening(path: &Path, error: DocumentsError) -> Error {
    Error::wrap(error).context(format_args!("opening {}", path.display()))
}

/// The container file's length at `path`, which sizes the default block cache (SPEC §10.6: half of it, at least
/// 64 MiB): a `metadata` call, no read of the file. A file not there yet (a create) or not readable counts 0, so
/// the cache gets the floor, and the open itself reports what is wrong with the path.
fn container_len_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn open_read_only(path: &Path, options: &OpenOptions, cache: &Arc<BlockCache>) -> Result<Mode> {
    check_parents(path)?;
    if !exists(path)? {
        return Err(not_found(path));
    }
    let db = ReadOnlyBlobDatabase::open_with_options(path, &options.read_only_options(cache))
        .map_err(|e| opening(path, e))?;
    Ok(Mode::ReadOnly(RwLock::new(Some(Box::new(db)))))
}

/// How many times an open starts over when the file appears or vanishes under it (SPEC §8.1, "Racing opens").
const OPEN_ATTEMPTS: usize = 8;

/// The pause before the first new start of an open; it doubles before each next one, up to [`MAX_OPEN_BACKOFF`], so the
/// starts of racing opens spread out instead of meeting again (at most about a quarter of a second in all).
const FIRST_OPEN_BACKOFF: Duration = Duration::from_millis(1);
const MAX_OPEN_BACKOFF: Duration = Duration::from_millis(128);

/// Fails with [`ErrorCode::InvalidArgument`] when the nearest ancestor of `path` that exists is not a directory: the
/// path cannot name a file (SPEC §8.1), whatever the mode. Nothing is created.
fn check_parents(path: &Path) -> Result<()> {
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            return Ok(()); // a relative path: the current directory
        }
        match std::fs::metadata(ancestor) {
            Ok(meta) if meta.is_dir() => return Ok(()),
            Ok(_) => {
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "{} cannot name a database: {} is not a directory",
                        path.display(),
                        ancestor.display()
                    ),
                ));
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(source) => {
                return Err(Error::with_source(
                    ErrorCode::Io,
                    format_args!("looking for {}", ancestor.display()),
                    source,
                ));
            }
        }
    }
    Ok(())
}

/// Creates the missing parent directories of `path` durably (SPEC §8.1: the facade's step, not the container's;
/// §4.5.2: each new directory's parent is synced, so a power loss after the first commit cannot lose the file's
/// directory entry), with the engine's [`create_parent_dirs`].
fn create_parents(path: &Path) -> Result<()> {
    create_parents_with(path, |p: &Path| create_parent_dirs(p))
}

/// [`create_parents`] with `create` as the engine's walk: [`create_parent_dirs`] on the operating system's file
/// system, or its `create_parent_dirs_in` on a simulated one in the crash tests below.
fn create_parents_with(path: &Path, create: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    create(path).map_err(|source| {
        let code = if source.kind() == io::ErrorKind::InvalidInput {
            // An ancestor that is not a directory, created in between by someone else: `check_parents` refused
            // the ones it saw.
            ErrorCode::InvalidArgument
        } else {
            ErrorCode::Io
        };
        Error::with_source(
            code,
            format_args!("creating the directory {}", parent.display()),
            source,
        )
    })
}

fn open_read_write(path: &Path, options: &OpenOptions, cache: &Arc<BlockCache>) -> Result<Mode> {
    check_parents(path)?;
    let mut backoff = FIRST_OPEN_BACKOFF;
    for attempt in 0..OPEN_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(backoff);
            backoff = backoff.saturating_mul(2).min(MAX_OPEN_BACKOFF);
        }
        let db = if exists(path)? {
            match BlobDatabase::open(path, options.database_options(cache)) {
                Ok(db) => db,
                // The file vanished between the look and the open: decide again.
                Err(_) if !exists(path)? => continue,
                Err(e) => return Err(opening(path, e)),
            }
        } else if options.create_if_missing {
            // Before any directory is created: the container would refuse the path only after them.
            if path.file_name().is_none() {
                return Err(no_file_name(path));
            }
            create_parents(path)?;
            match BlobDatabase::create(path, options.database_options(cache)) {
                Ok(db) => db,
                Err(DocumentsError::PackExists { path: pack }) => {
                    return Err(Error::new(
                        ErrorCode::Conflict,
                        format!(
                            "cannot create {}: a blob pack is at {} with no database beside it, and a new \
                             database could not use it",
                            path.display(),
                            pack.display()
                        ),
                    ));
                }
                // A link to a file that does not exist: `exists` follows it, the create refuses the taken name.
                Err(e) if e.code() == ErrorCode::AlreadyExists && is_dangling_link(path)? => {
                    return Err(dangling(path));
                }
                // Another open created the file first: open it.
                Err(e) if e.code() == ErrorCode::AlreadyExists => continue,
                Err(e) => return Err(opening(path, e)),
            }
        } else {
            return Err(not_found(path));
        };
        return Ok(read_write(db, options));
    }
    Err(Error::new(
        ErrorCode::Transient,
        format!(
            "opening {}: the file appeared or vanished {OPEN_ATTEMPTS} times while it was opened",
            path.display()
        ),
    ))
}

/// The file a read-write open in `mode` quarantined a corrupt tail of the container to, if it did.
fn quarantined_by(mode: &Mode) -> Option<PathBuf> {
    match mode {
        Mode::ReadWrite { writer, .. } => lock(writer)
            .as_ref()
            .and_then(|w| w.log().container().recovery().quarantined.clone()),
        Mode::ReadOnly(_) => None,
    }
}

fn read_write(db: Writer, options: &OpenOptions) -> Mode {
    let reads = ReadSide {
        reader: db.log().reader(),
        blobs: db.blobs().clone(),
    };
    let stopped = Stopped {
        database: AtomicBool::new(false),
        pack: db.blobs().store().poisoned(),
    };
    Mode::ReadWrite {
        writer: Mutex::new(Some(Box::new(db))),
        stopped,
        reads: RwLock::new(Some(reads)),
        signals: Signals::new(options.hold_maintenance),
        thread: Mutex::new(None),
    }
}

/// Whether `path` is a symbolic link whose target does not exist.
fn is_dangling_link(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Ok(!exists(path)?),
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::with_source(
            ErrorCode::Io,
            format_args!("looking at {}", path.display()),
            source,
        )),
    }
}

/// The error of an open at a link to nothing: the database is not there, and the link is not replaced by one.
fn dangling(path: &Path) -> Error {
    let target = std::fs::read_link(path).map_or_else(
        |_| "a missing file".to_owned(),
        |target| target.display().to_string(),
    );
    Error::new(
        ErrorCode::NotFound,
        format!(
            "{} is a link to {target}, which does not exist: no database is created through it",
            path.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    use persia_engine::db::create_parent_dirs_in;
    use persia_storage::container::sim::CrashLoss;
    use persia_storage::vfs::Vfs as _;
    use persia_storage::vfs::sim::SimFs;

    use super::*;

    /// The facade's parent step, on a simulated file system: every directory it creates survives a crash that drops
    /// whatever was not synced (SPEC §4.5.2).
    #[test]
    fn the_parents_an_open_creates_survive_a_crash() {
        let fs = SimFs::new();
        fs.create_dir(Path::new("/data")).unwrap();
        fs.sync_dir(Path::new("/")).unwrap();
        let path = Path::new("/data/2026/11/app.persia");
        create_parents_with(path, |p| create_parent_dirs_in(&fs, p)).unwrap();
        let crashed = fs.crash(CrashLoss::All);
        for dir in ["/data", "/data/2026", "/data/2026/11"] {
            assert!(crashed.is_dir(Path::new(dir)).unwrap(), "{dir}");
        }
        // A bare file name has no parent to create: the walk is not even called.
        create_parents_with(Path::new("app.persia"), |_| Err(io::Error::other("called"))).unwrap();
    }

    #[test]
    fn a_failed_parent_step_names_the_directory_and_its_cause() {
        let fs = SimFs::new();
        fs.create_dir(Path::new("/data")).unwrap();
        fs.sync_dir(Path::new("/")).unwrap();
        // An ancestor that became a file after `check_parents` looked: the engine's walk refuses it.
        let file = fs.create_new(Path::new("/data/notes")).unwrap();
        drop(file);
        let err = create_parents_with(Path::new("/data/notes/app.persia"), |p| {
            create_parent_dirs_in(&fs, p)
        })
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{err}");
        assert!(err.message().contains("/data/notes"), "{err}");
        let io = create_parents_with(Path::new("/x/app.persia"), |_| {
            Err(io::Error::other("disk on fire"))
        })
        .unwrap_err();
        assert_eq!(io.code(), ErrorCode::Io);
        assert!(std::error::Error::source(&io).is_some());
    }
}

#[cfg(test)]
mod container_len_tests {
    use super::*;

    /// SPEC §10.6 (ROADMAP 15.2.4 as revised by 15.2.25): the open sizes the default cache by the file's length,
    /// read with `metadata`: a sparse file of 300 MiB reads as 300 MiB (nothing is read), a missing path as 0.
    #[test]
    fn the_container_length_is_the_files_metadata_length_or_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.persia");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(300 << 20).unwrap();
        drop(file);
        assert_eq!(container_len_of(&path), 300 << 20);
        assert_eq!(
            OpenOptions::new()
                .new_block_cache(container_len_of(&path))
                .capacity(),
            150 << 20
        );
        assert_eq!(container_len_of(&dir.path().join("missing.persia")), 0);
        assert_eq!(
            container_len_of(dir.path()),
            std::fs::metadata(dir.path()).unwrap().len()
        );
    }
}

#[cfg(test)]
mod committed_seq_tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    /// `Db::close` and `AsyncDb::close` consume their handle, so only the state they share with the collection
    /// handles (and a binding's handle, `docs/sdk/c-abi.md`) can be asked after a close: it answers `Closed`, as
    /// every other call does, read-write and read-only.
    #[test]
    fn the_shared_state_answers_closed_after_a_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let db = Db::open(&path).unwrap();
        let shared = Arc::clone(&db.inner);
        assert!(shared.committed_seq().unwrap() > 0, "the create committed");
        db.close().unwrap();
        assert_eq!(
            shared.committed_seq().unwrap_err().code(),
            ErrorCode::Closed
        );

        let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
        let shared = Arc::clone(&reader.inner);
        assert!(shared.committed_seq().unwrap() > 0);
        reader.close().unwrap();
        assert_eq!(
            shared.committed_seq().unwrap_err().code(),
            ErrorCode::Closed
        );
    }
}
