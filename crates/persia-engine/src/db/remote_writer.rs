//! The writer of a database in an object store (SPEC §10.4, §11.3, ADR-0081; ROADMAP 12.3.1, 12.3.2, 12.3.6).
//!
//! It is the writer of [`super::Database`] with another end: a commit's segments and sidecars are objects of their own,
//! each made by a conditional create, and the commit is the conditional create of `manifests/<seq>.mf`. What keeps two
//! writers apart is that create and the `list` after it, neither of which trusts a clock. The lease only keeps them from
//! fighting.
//!
//! A create the store did not answer is repeated with the same bytes, for [`RemoteOptions::commit_budget`] at most.
//! Giving up on a commit leaves its outcome unknown: the create can still land. So the writer then stops and deletes
//! nothing.
//!
//! Between commits a write is durable once its object is in the log ([`log`]), which a fence object of each new writer
//! keeps apart from the writes of earlier ones.

mod log;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use persia_storage::retry::Clock;
use persia_storage::{Error as StorageError, ErrorKind, Key, Op, PutOutcome, Storage};
use roaring::RoaringBitmap;

use super::commit_log::CommitLog;
use super::read_only::{RemoteObjects, manifest_key};
use super::recovery::load_collections;
use super::{
    Collection, DatabaseError, DatabaseOptions, DatabaseWriter, Location, Manifest, ManifestDiff,
    SegmentId, check_analyzers, new_memtable, objects, unicode_tables,
};
use crate::lease::{LeaseError, LeaseOptions, WriterLease};
use crate::segment::BlockCache;
use crate::tombstone::{SidecarError, TombstoneSidecar};
use crate::wal::{Durability, WalWriteError, WalWriter};
use log::Upload;

/// Between two tries of a request the store did not answer. The backend waited between its own tries already.
const PAUSE: Duration = Duration::from_secs(1);

/// How a [`RemoteWriter`] is opened, besides what every writer is opened with ([`DatabaseOptions`]).
#[derive(Debug, Clone)]
pub struct RemoteOptions {
    /// The writer lease. Its clock also measures `commit_budget`.
    pub lease: LeaseOptions,
    /// For how long a create the store does not answer, a commit's or the log's, is repeated before the writer gives up
    /// and stops: 60 s by default, and [`Self::MAX_COMMIT_BUDGET`] at most, which a longer one counts as. The last try
    /// may begin just before its end, and then takes as long as the store's own timeouts let it.
    pub commit_budget: Duration,
}

impl RemoteOptions {
    /// The longest [`Self::commit_budget`]: 10 minutes.
    pub const MAX_COMMIT_BUDGET: Duration = Duration::from_mins(10);
}

impl Default for RemoteOptions {
    fn default() -> Self {
        Self {
            lease: LeaseOptions::default(),
            commit_budget: Duration::from_mins(1),
        }
    }
}

/// The single writer of a database in an object store (see [`RemoteWriter::open`]).
///
/// It works as [`Database`](super::Database) does. Nothing is ever deleted from the store yet (ROADMAP 12.3.8). What a
/// write's [`Durability`] gives, and costs (SPEC §10.4):
///
/// - `Fsync`: the call returns once the store has the write's log object. That is one request per call, so write in
///   batches ([`put_batch`](DatabaseWriter::put_batch)), which share one.
/// - `Async`: the call returns once that upload has started. It waits for the upload before it, if that one is still
///   under way: one is, at a time. The write is lost if the process dies before the answer, or if the upload fails,
///   which the next call reports. [`durable_mark`](DatabaseWriter::durable_mark) tells when it has arrived.
/// - `Buffered`: the write is in memory until the next upload or commit.
///
/// A write that fails with [`DatabaseError::WriteUnknown`] may be in the log all the same, and so may those that a
/// failed commit was to hold: the next open finds them there.
///
/// ```
/// use std::sync::Arc;
///
/// use persia_engine::db::{
///     DatabaseOptions, ReadOnlyOptions, RemoteDatabase, RemoteOptions, RemoteWriter, Snapshot,
/// };
/// use persia_engine::document::Document;
/// use persia_engine::schema::SchemaBuilder;
/// use persia_engine::segment::ReadError;
/// use persia_engine::wal::Durability;
/// use persia_storage::memory::MemoryStorage;
///
/// let store = Arc::new(MemoryStorage::new());
/// let (options, remote) = (DatabaseOptions::default(), RemoteOptions::default());
/// let mut db = RemoteWriter::create(store.clone(), options, remote)?;
/// db.create_collection(SchemaBuilder::new("notes").build()?)?;
/// db.put("notes", &Document::new("a"), Durability::Fsync)?; // durable from here on
/// db.close()?;
///
/// // The next writer replays the log. Readers see commits only.
/// let options = DatabaseOptions::default();
/// let mut db = RemoteWriter::open(store.clone(), options, RemoteOptions::default())?;
/// let reader = RemoteDatabase::open(store, &ReadOnlyOptions::new())?;
/// let found = |snapshot: &Snapshot| Ok::<_, ReadError>(
///     snapshot.collection("notes").map(|c| c.get("a")).transpose()?.flatten().is_some()
/// );
/// assert!(found(&db.snapshot())? && !found(&reader.snapshot())?);
/// db.commit()?;
/// reader.refresh()?;
/// assert!(found(&reader.snapshot())?);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub type RemoteWriter = DatabaseWriter<RemoteLog>;

/// Where a [`RemoteWriter`]'s log and commits go: the store, under this writer's lease.
#[derive(Debug)]
pub struct RemoteLog {
    objects: RemoteObjects,
    lease: WriterLease,
    patience: Patience,
    /// How many sidecar versions this writer gave out.
    sidecars: u64,
    /// The `n` of the next log object.
    next: u64,
    /// The log object sent last, until it is known to have arrived.
    upload: Option<Upload>,
}

/// For how long a request the store does not answer is repeated.
#[derive(Clone)]
struct Patience {
    clock: Arc<dyn Clock>,
    budget: Duration,
}

impl fmt::Debug for Patience {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Patience").field(&self.budget).finish()
    }
}

impl Patience {
    /// Asks until the store answers, for as long as the budget lasts.
    fn until_answered<T>(
        &self,
        mut ask: impl FnMut() -> Result<T, DatabaseError>,
    ) -> Result<T, DatabaseError> {
        let end = self.clock.monotonic().saturating_add(self.budget);
        loop {
            let error = match ask() {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            let left = end.saturating_sub(self.clock.monotonic());
            if left.is_zero() || !may_pass(&error) {
                return Err(error);
            }
            tracing::warn!(error = %error, "the store did not answer; asking again");
            self.clock.sleep(PAUSE.min(left));
        }
    }
}

/// What became of a manifest's create.
enum Published {
    /// It is the newest manifest.
    Newest,
    /// Another writer's manifest has its key.
    Taken,
}

impl RemoteWriter {
    /// Creates a database in `storage`, whose keys are those of SPEC §10.4, and commits its first, empty manifest.
    ///
    /// # Errors
    /// [`DatabaseError::DatabaseExists`] if it holds a manifest, also one that another writer made meanwhile, or the log
    /// of a database whose manifests are gone; otherwise as [`RemoteWriter::open`]. After any other error the store may
    /// hold the new, empty database: a create that is tried again then gives `DatabaseExists`, and an open works.
    pub fn create(
        storage: Arc<dyn Storage>,
        options: DatabaseOptions,
        remote: RemoteOptions,
    ) -> Result<Self, DatabaseError> {
        Self::start(storage, options, remote, true)
    }

    /// Opens the database in `storage` as its one writer: takes the lease, loads the newest manifest and commits it
    /// again under its own fence token, before anything else is written (SPEC §10.4 step 3). From then on no commit of
    /// an earlier writer can become part of the history. Then it puts a fence object in the log and replays what is
    /// before it.
    ///
    /// It fails at once while another writer holds the lease. After a crash that lasts until the lease ends (30 s by
    /// default).
    ///
    /// # Errors
    /// [`DatabaseError::NoDatabase`] without a manifest; [`DatabaseError::Lease`] of [`LeaseError::Held`], or of
    /// [`LeaseError::Unsupported`] on a store that can have no writer; [`DatabaseError::Fenced`] if another writer
    /// took over meanwhile; [`DatabaseError::CommitUnknown`]; a corruption of the log, which [`DatabaseError::LogObject`]
    /// and [`DatabaseError::Replay`] name, or a [`DatabaseError::MissingObject`] of it; or as
    /// [`RemoteDatabase::open`](super::RemoteDatabase::open).
    pub fn open(
        storage: Arc<dyn Storage>,
        options: DatabaseOptions,
        remote: RemoteOptions,
    ) -> Result<Self, DatabaseError> {
        Self::start(storage, options, remote, false)
    }

    fn start(
        storage: Arc<dyn Storage>,
        options: DatabaseOptions,
        remote: RemoteOptions,
        create: bool,
    ) -> Result<Self, DatabaseError> {
        unicode_tables::report_once();
        if !storage.capabilities().strong_list {
            return Err(LeaseError::Unsupported {
                op: Op::List,
                reason: "a writer needs a listing that shows every object already made".into(),
            }
            .into());
        }
        let options = options.with_builtins();
        let cache = options.cache();
        let objects = RemoteObjects(Arc::clone(&storage));
        let newest =
            objects.with_newest(|newest| newest.map(|f| objects.manifest(f)).transpose())?;
        match &newest {
            None if !create => return Err(DatabaseError::NoDatabase),
            Some(_) if create => return Err(DatabaseError::DatabaseExists),
            // Its records are of a database that lost its manifests: a new one would replay them, or hide them.
            None if !objects.logged()?.is_empty() => return Err(DatabaseError::DatabaseExists),
            _ => {}
        }
        let newest_token = newest.map_or(0, |manifest| manifest.fence_token());
        let patience = Patience {
            clock: Arc::clone(&remote.lease.clock),
            budget: remote.commit_budget.min(RemoteOptions::MAX_COMMIT_BUDGET),
        };
        let mut log = RemoteLog {
            objects,
            lease: WriterLease::take(storage, newest_token, remote.lease)?,
            patience,
            sidecars: 0,
            next: 0,
            upload: None,
        };
        let taken = log.take_over(&options, &cache, create);
        let fenced = taken.and_then(|(manifest, collections)| {
            let logged = log.fence(&manifest)?;
            Ok((manifest, collections, logged))
        });
        let (manifest, collections, logged) = match fenced {
            Ok(fenced) => fenced,
            Err(error) => return Err(log.give_up(error)),
        };
        let wal =
            WalWriter::resume(log, BTreeMap::new()).with_chunk_target(options.wal_chunk_target);
        let mut db = Self::assemble(wal, manifest, collections, options, cache);
        match db.replay_log(&logged) {
            Ok(()) => Ok(db),
            Err(error) => Err(db.wal.into_log().give_up(error)),
        }
    }

    /// This writer's fence token: above every earlier writer's.
    pub fn fence_token(&self) -> u64 {
        self.wal.log().lease.fence_token()
    }

    /// Stops this writer and releases its lease, so the next one opens at once. It waits for an `Async` write still on
    /// its way. `Buffered` writes that neither a commit nor an upload took along are lost. A drop without it leaves the
    /// lease to run out, as a crash does, and asks the store no more about such an upload.
    ///
    /// # Errors
    /// The failure of an `Async` write that no call reported yet. [`DatabaseError::Lease`]: nothing durable is lost, but
    /// the next writer may have to wait for the lease to end.
    pub fn close(self) -> Result<(), DatabaseError> {
        let Self { merges, wal, .. } = self;
        // Joins its workers, which read from the store.
        drop(merges);
        let mut log = wal.into_log();
        match log.finish() {
            Ok(()) => Ok(log.lease.release()?),
            Err(error) => Err(log.give_up(error)),
        }
    }
}

impl RemoteLog {
    /// Ends an open or a close that failed with `error`. It releases the lease, so the next open need not wait. What this
    /// one sent can still land: that open's first commit and its fence are there for it.
    fn give_up(self, error: DatabaseError) -> DatabaseError {
        if let Err(later) = self.lease.release() {
            tracing::warn!(error = %later, "the writer lease was not released");
        }
        error
    }

    /// The first commit of a writer (SPEC §10.4 step 3): the newest state again, under this writer's token. Gives the
    /// manifest it committed and the collections it names.
    fn take_over(
        &self,
        options: &DatabaseOptions,
        cache: &Arc<BlockCache>,
        create: bool,
    ) -> Result<(Manifest, BTreeMap<String, Collection>), DatabaseError> {
        let token = self.lease.fence_token();
        let mut late: Option<u64> = None;
        loop {
            let (base, collections) = self.objects.with_newest(|newest| {
                let base = match newest {
                    // Made since the create looked, before it had the lease or by an earlier writer's late request.
                    Some(_) if create => return Err(DatabaseError::DatabaseExists),
                    Some(found) => self.objects.manifest(found)?,
                    None if create => Manifest::empty(),
                    None => return Err(DatabaseError::NoDatabase),
                };
                if base.fence_token() >= token {
                    return Err(fenced(base.seq()));
                }
                let memtable = |name: &str, schema: &_| {
                    check_analyzers(name, schema, &options.registry)?;
                    Ok(new_memtable(schema, options)?)
                };
                let collections = load_collections(&base, &self.objects, cache, memtable, || {})?;
                Ok((base, collections))
            })?;
            if let Some(seq) = late
                && base.seq() < seq
            {
                // Its key was taken, and no listing shows it.
                return Err(DatabaseError::MissingObject {
                    seq,
                    object: manifest_key(seq),
                });
            }
            let next = base.apply(&ManifestDiff {
                fence_token: Some(token),
                ..ManifestDiff::default()
            })?;
            match self.publish(&next, &next.encode()?.into())? {
                Published::Newest => {
                    self.patience.until_answered(|| Ok(self.lease.confirm()?))?;
                    return Ok((next, collections));
                }
                // The late commit of an earlier writer, which is valid: go on from it. A later writer's has a higher
                // token, which ends this one above.
                Published::Taken => late = Some(next.seq()),
            }
        }
    }

    /// Creates the object of a commit that is not its manifest. No manifest names it yet, so giving up is harmless.
    fn upload(&self, key: String, bytes: &Bytes) -> Result<Location, DatabaseError> {
        let key = Key::new(key).map_err(StorageError::from)?;
        let made = self.patience.until_answered(|| {
            self.lease.check()?;
            try_create(&*self.objects.0, &key, bytes)
        })?;
        if made {
            Ok(Location::Object)
        } else {
            Err(DatabaseError::Fenced {
                object: key.as_str().to_owned(),
            })
        }
    }

    /// Creates `manifest`'s object, and makes sure that it is the newest (SPEC §10.4 step 2).
    fn publish(&self, manifest: &Manifest, bytes: &Bytes) -> Result<Published, DatabaseError> {
        let seq = manifest.seq();
        let key = Key::new(manifest_key(seq)).map_err(StorageError::from)?;
        let unknown = |source| DatabaseError::CommitUnknown {
            seq,
            source: Box::new(source),
        };
        // Once, before the create: its repeats go on if the lease ends meanwhile. They ask what became of a request
        // already sent, and no other writer is harmed by them (ADR-0081).
        self.lease.check()?;
        if !self
            .patience
            .until_answered(|| try_create(&*self.objects.0, &key, bytes))
            .map_err(unknown)?
        {
            return Ok(Published::Taken);
        }
        let newest = self
            .patience
            .until_answered(|| self.objects.newest())
            .map_err(unknown)?;
        match newest {
            Some(found) if found.seq == seq => Ok(Published::Newest),
            // Another writer took over, after this commit, or so long before it that this key had been freed.
            Some(found) if found.seq > seq => Err(unknown(fenced(found.seq))),
            _ => Err(unknown(DatabaseError::MissingObject {
                seq,
                object: manifest_key(seq),
            })),
        }
    }
}

/// One try of the conditional create of `key`. `false`: it holds other bytes. When an earlier try, whose answer was
/// lost, made it, the store says `Created` (the contract of [`Storage::put_if_absent`]). No two writers' objects are
/// equal: a manifest, a log object and a sidecar's version hold the fence token, and a segment's id is random.
fn try_create(storage: &dyn Storage, key: &Key, bytes: &Bytes) -> Result<bool, DatabaseError> {
    Ok(storage.put_if_absent(key, bytes.clone())? == PutOutcome::Created)
}

fn fenced(seq: u64) -> DatabaseError {
    DatabaseError::Fenced {
        object: manifest_key(seq),
    }
}

/// Whether asking again can give another answer: the store did not answer. Any other failure is one of those a
/// [`Storage`] says are not worth repeating.
fn may_pass(error: &DatabaseError) -> bool {
    let (DatabaseError::Storage(error) | DatabaseError::Lease(LeaseError::Storage(error))) = error
    else {
        return false;
    };
    error.kind() == ErrorKind::Transient
}

impl CommitLog for RemoteLog {
    fn wal_error(error: WalWriteError<DatabaseError>) -> DatabaseError {
        match error {
            WalWriteError::Log(error) => error,
            WalWriteError::Poisoned => DatabaseError::Poisoned,
            WalWriteError::ChunkFull(full) => DatabaseError::Wal(full.into()),
        }
    }

    /// No log object failed after the call that sent it returned.
    fn usable(&self) -> Result<(), DatabaseError> {
        self.failure().map_or(Ok(()), Err)
    }

    /// The lease is held.
    fn check(&self) -> Result<(), DatabaseError> {
        Ok(self.lease.check()?)
    }

    fn check_write(&self, _: Durability) -> Result<(), DatabaseError> {
        self.check()
    }

    fn is_poisoned(&self) -> bool {
        self.has_failed()
    }

    fn write_segment(
        &mut self,
        collection: &str,
        id: SegmentId,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError> {
        self.upload(objects::segment_key(collection, id), bytes)
    }

    fn write_sidecar(
        &mut self,
        collection: &str,
        sidecar: &TombstoneSidecar,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError> {
        let (id, version) = (sidecar.segment_id(), sidecar.version());
        self.upload(objects::sidecar_key(collection, id, version), bytes)
    }

    /// `token * 2^32 + n`, `n` rising over this writer's life: no key is used twice (ADR-0081 rule 5).
    fn next_sidecar(&mut self, current: u64) -> Option<u64> {
        self.sidecars = self
            .sidecars
            .checked_add(1)
            .filter(|n| u32::try_from(*n).is_ok())?;
        let version = (self.lease.fence_token() << 32) | self.sidecars;
        (version > current).then_some(version)
    }

    fn check_follows(
        sidecar: &TombstoneSidecar,
        current: u64,
        deleted: &RoaringBitmap,
    ) -> Result<(), SidecarError> {
        sidecar.check_rises(current, deleted)
    }

    /// Every create was answered: the store keeps what it acknowledged.
    fn sync_objects(&mut self) -> Result<(), DatabaseError> {
        Ok(())
    }

    fn commit_manifest(&mut self, manifest: &Manifest, bytes: Bytes) -> Result<(), DatabaseError> {
        match self.publish(manifest, &bytes)? {
            Published::Newest => Ok(()),
            Published::Taken => Err(fenced(manifest.seq())),
        }
    }
}
