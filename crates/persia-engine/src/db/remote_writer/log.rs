//! The log of a database in an object store (SPEC §10.4 "The log", ADR-0082; ROADMAP 12.3.4).
//!
//! `wal/<n>.wal` is one sequence of objects, each made by a conditional create, one at a time. A new writer puts a fence
//! object at its end before it replays it, so whatever an earlier writer still sends meets a key that is taken. No clock
//! is trusted for that, and an append needs no listing.

use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use bytes::Bytes;
use persia_storage::{Error as StorageError, Key, KeyPrefix, Storage};

use super::super::read_only::{RemoteObjects, numbered};
use super::super::recovery::for_each_record;
use super::super::{DatabaseError, DatabaseWriter, Manifest};
use super::{Patience, RemoteLog, fenced, try_create};
use crate::wal::{LogHeader, LogObject, LogObjectError, WalLog};

const WAL: &str = "wal/";

/// The log's objects that a listing found: each one's size, by its `n`.
pub(super) type Listed = BTreeMap<u64, u64>;

fn log_key(n: u64) -> String {
    format!("{WAL}{n:020}.wal")
}

fn key(n: u64) -> Result<Key, DatabaseError> {
    Ok(Key::new(log_key(n)).map_err(StorageError::from)?)
}

fn after(n: u64) -> Result<u64, DatabaseError> {
    n.checked_add(1).ok_or(DatabaseError::Internal {
        what: "the log has used every key",
    })
}

fn taken_by_another(n: u64) -> DatabaseError {
    DatabaseError::Fenced { object: log_key(n) }
}

impl RemoteObjects {
    /// Lists the log. Keys that are not a log object's are passed over.
    pub(super) fn logged(&self) -> Result<Listed, DatabaseError> {
        let prefix = KeyPrefix::new(WAL).map_err(StorageError::from)?;
        let listed = self.0.list(&prefix)?;
        Ok(listed
            .into_iter()
            .filter_map(|meta| Some((numbered(meta.key.as_str(), WAL, ".wal")?, meta.size)))
            .collect())
    }

    /// The header of log object `n`; `None` if it is not there.
    fn log_header(&self, n: u64) -> Result<Option<LogHeader>, DatabaseError> {
        let len = u64::try_from(LogHeader::LEN).unwrap_or(u64::MAX);
        let bytes = match self.0.get_range(&key(n)?, 0..len) {
            Ok(bytes) => bytes,
            Err(StorageError::NotFound { .. }) => return Ok(None),
            Err(StorageError::ShortRead { .. }) => {
                let what = "shorter than its header";
                return Err(invalid(n, LogObjectError::Corrupt { what }));
            }
            Err(error) => return Err(error.into()),
        };
        let header = LogHeader::decode(&bytes).map_err(|source| invalid(n, source))?;
        check_place(n, header.n())?;
        Ok(Some(header))
    }
}

fn invalid(n: u64, source: LogObjectError) -> DatabaseError {
    DatabaseError::LogObject {
        object: log_key(n),
        source,
    }
}

/// An object says which one it is, so one put under another's key is found.
fn check_place(key: u64, n: u64) -> Result<(), DatabaseError> {
    if key == n {
        return Ok(());
    }
    let what = "its n is not its key's";
    Err(invalid(key, LogObjectError::Corrupt { what }))
}

/// Whose object has a key of the log.
enum Owner {
    Earlier,
    /// Nobody's: a later writer deleted it meanwhile.
    Gone,
}

impl RemoteLog {
    /// Puts this writer's fence at the end of the log (ADR-0082 step 3a to 3c), after its first commit, `manifest`. Gives
    /// what the log holds from that manifest's `wal_start` on. Any other writer's object from now on goes after the
    /// fence, and only a later writer makes one there.
    pub(super) fn fence(&mut self, manifest: &Manifest) -> Result<Listed, DatabaseError> {
        'listed: loop {
            let mut next = match self.objects.logged()?.last_key_value() {
                None => 0,
                Some((&newest, _)) => match self.owner(newest)? {
                    Owner::Earlier => after(newest)?,
                    Owner::Gone => continue 'listed,
                },
            };
            // The newest object is never deleted, so the log reaches as far as any commit says. A fence below
            // `wal_start` would have records after it that no replay reads.
            if let Some(last) = manifest.wal_start().checked_sub(1)
                && next <= last
            {
                return Err(self.missing(manifest.seq(), last)?);
            }
            while !self.try_fence(next)? {
                next = match self.owner(next)? {
                    Owner::Earlier => after(next)?,
                    Owner::Gone => continue 'listed,
                };
            }
            let mut logged = self.objects.logged()?;
            // Its key had been freed: the end of the log is further on.
            if logged.last_key_value().is_some_and(|(n, _)| *n > next) {
                continue 'listed;
            }
            self.next = after(next)?;
            return Ok(logged.split_off(&manifest.wal_start()));
        }
    }

    /// Creates this writer's fence at `n`; `false` if the key is taken.
    fn try_fence(&self, n: u64) -> Result<bool, DatabaseError> {
        self.lease.check()?;
        let fence = LogObject::fence(self.lease.fence_token(), n).map_err(|e| invalid(n, e))?;
        let (key, bytes) = (key(n)?, Bytes::from(fence.encode()));
        self.patience
            .until_answered(|| try_create(&*self.objects.0, &key, &bytes))
    }

    /// Whose log object `n` is. A later writer's ends this one.
    fn owner(&self, n: u64) -> Result<Owner, DatabaseError> {
        match self.objects.log_header(n)? {
            None => Ok(Owner::Gone),
            Some(header) if header.fence_token() < self.lease.fence_token() => Ok(Owner::Earlier),
            Some(_) => Err(taken_by_another(n)),
        }
    }

    /// Why log object `n`, which commit `seq` still needs, is not there: a later writer deleted it, or it is lost
    /// (ADR-0082 step 3d). The log is never read past it.
    fn missing(&self, seq: u64, n: u64) -> Result<DatabaseError, DatabaseError> {
        if let Some(newest) = self.objects.newest()?
            && newest.seq > seq
        {
            return Ok(fenced(newest.seq));
        }
        // Past this writer's own fence, if it has one yet.
        if let Some((&newest, _)) = self.objects.logged()?.last_key_value()
            && newest >= self.next
            && let Owner::Gone = self.owner(newest)?
        {
            return Ok(taken_by_another(newest));
        }
        Ok(DatabaseError::MissingObject {
            seq,
            object: log_key(n),
        })
    }

    /// Log object `n`, whole. `size` is its listed size, `None` if the listing lacked it.
    fn read(&self, seq: u64, n: u64, size: Option<u64>) -> Result<Bytes, DatabaseError> {
        let Some(size) = size else {
            return Err(self.missing(seq, n)?);
        };
        if usize::try_from(size).unwrap_or(usize::MAX) > LogObject::MAX_LEN {
            // Before it is downloaded.
            let what = "longer than a log object can be";
            return Err(invalid(n, LogObjectError::Corrupt { what }));
        }
        match self.objects.0.get(&key(n)?) {
            Err(StorageError::NotFound { .. }) => Err(self.missing(seq, n)?),
            read => Ok(read?),
        }
    }

    /// Waits for the object on its way, if there is one.
    fn settle(&mut self) -> Result<(), DatabaseError> {
        if let Some(upload) = &mut self.upload {
            upload.wait()?;
            self.upload = None;
        }
        Ok(())
    }

    /// Ends the log: waits for the object on its way. A failure an earlier call reported is not given again.
    pub(super) fn finish(&mut self) -> Result<(), DatabaseError> {
        match self.settle() {
            Err(DatabaseError::Poisoned) => Ok(()),
            settled => settled,
        }
    }

    /// The failure of the object on its way, if it failed: the first call gets it, and each one after that
    /// [`DatabaseError::Poisoned`].
    pub(super) fn failure(&self) -> Option<DatabaseError> {
        self.upload.as_ref().and_then(Upload::failure)
    }

    pub(super) fn has_failed(&self) -> bool {
        let upload = self.upload.as_ref();
        upload.is_some_and(|u| matches!(*u.job.outcome(), Outcome::Failed(_)))
    }
}

impl DatabaseWriter<RemoteLog> {
    /// Applies the log from `wal_start` up to this writer's fence, flushing as a write would (ADR-0082 step 3d). `logged`
    /// is what [`RemoteLog::fence`] gave.
    pub(super) fn replay_log(&mut self, logged: &Listed) -> Result<(), DatabaseError> {
        let log = self.wal.log();
        let token = log.lease.fence_token();
        let fence = log.next.saturating_sub(1);
        for n in self.manifest.wal_start()..fence {
            let size = logged.get(&n).copied();
            let bytes = self.wal.log().read(self.manifest.seq(), n, size)?;
            let object = LogObject::decode(&bytes).map_err(|source| invalid(n, source))?;
            check_place(n, object.n())?;
            if object.fence_token() > token {
                return Err(taken_by_another(n));
            }
            let Some(chunk) = object.chunk() else {
                continue;
            };
            self.replaying = Some(n);
            let replayed = for_each_record(n, chunk, |offset, record| {
                self.replay_record(n, offset, record)
            });
            self.replaying = None;
            replayed?;
        }
        self.replayed_now();
        Ok(())
    }
}

/// The log as the engine's WAL writer uses it. An object's position is its `n`.
impl WalLog for RemoteLog {
    type Error = DatabaseError;

    const ONE_AT_A_TIME: bool = true;

    /// Starts the upload of the next object, once the one before it is answered, and does not wait for it.
    fn append_chunk(&mut self, chunk: &[u8]) -> Result<u64, DatabaseError> {
        self.settle()?;
        // Once, before the create: see `publish`.
        self.lease.check()?;
        let n = self.next;
        let next = after(n)?;
        let object = LogObject::records(self.lease.fence_token(), n, chunk)
            .map_err(|source| invalid(n, source))?;
        self.upload = Some(Upload::start(Job {
            storage: Arc::clone(&self.objects.0),
            patience: self.patience.clone(),
            key: key(n)?,
            bytes: object.encode().into(),
            stop: AtomicBool::new(false),
            outcome: Mutex::new(Outcome::Pending),
        }));
        self.next = next;
        Ok(n)
    }

    fn sync(&mut self) -> Result<(), DatabaseError> {
        self.settle()
    }

    fn is_synced(&self) -> bool {
        let upload = self.upload.as_ref();
        upload.is_none_or(|u| matches!(*u.job.outcome(), Outcome::Made))
    }

    fn end(&self) -> u64 {
        self.next
    }

    fn holds_chunks(&self) -> bool {
        self.next > 0
    }
}

/// One log object on its way. A thread of its own makes it, so that an `Async` write need not wait for the answer.
///
/// A drop tells the thread not to ask again and waits for the request under way: nothing of a writer outlives it.
pub(super) struct Upload {
    job: Arc<Job>,
    thread: Option<JoinHandle<()>>,
}

struct Job {
    storage: Arc<dyn Storage>,
    patience: Patience,
    key: Key,
    bytes: Bytes,
    stop: AtomicBool,
    outcome: Mutex<Outcome>,
}

enum Outcome {
    Pending,
    Made,
    /// `None` once a call was given the error.
    Failed(Option<DatabaseError>),
}

impl Job {
    fn outcome(&self) -> MutexGuard<'_, Outcome> {
        // Replaced whole, so a panic elsewhere leaves it usable.
        self.outcome.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// [`Self::run`], with an outcome also when the store's code panics: a caller may be waiting for one.
    fn run_to_an_outcome(&self) {
        if catch_unwind(AssertUnwindSafe(|| self.run())).is_err() {
            let what = "a log upload panicked";
            *self.outcome() = Outcome::Failed(Some(DatabaseError::WriteUnknown {
                object: self.key.as_str().to_owned(),
                source: Box::new(DatabaseError::Internal { what }),
            }));
        }
    }

    /// Creates the object, asking again for as long as the store does not answer. That goes on if the lease ends
    /// meanwhile: it asks what became of a request already sent (ADR-0081 rule 3).
    fn run(&self) {
        let mut unclear = false;
        let made = self.patience.until_answered(|| {
            if self.stop.load(Ordering::Relaxed) {
                return Err(DatabaseError::Poisoned);
            }
            let made = try_create(&*self.storage, &self.key, &self.bytes);
            unclear |= made.is_err();
            made
        });
        let object = || self.key.as_str().to_owned();
        let source = match made {
            Ok(true) => {
                *self.outcome() = Outcome::Made;
                return;
            }
            Ok(false) => DatabaseError::Fenced { object: object() },
            // Also of a refusal: a try before it inside the store's client may have landed.
            Err(error) => {
                unclear = true;
                error
            }
        };
        // An earlier try may have landed, and its object been replayed and deleted before another took the key.
        *self.outcome() = Outcome::Failed(Some(if unclear {
            DatabaseError::WriteUnknown {
                object: object(),
                source: Box::new(source),
            }
        } else {
            source
        }));
    }
}

impl Upload {
    fn start(job: Job) -> Self {
        let job = Arc::new(job);
        let own = Arc::clone(&job);
        let thread = std::thread::Builder::new()
            .name("persia-log".into())
            .spawn(move || own.run_to_an_outcome());
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::debug!(error = %error, "no thread for a log upload; the caller waits for it");
                job.run_to_an_outcome();
                None
            }
        };
        Self { job, thread }
    }

    /// Waits for the answer.
    fn wait(&mut self) -> Result<(), DatabaseError> {
        self.join();
        self.failure().map_or(Ok(()), Err)
    }

    fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            // It catches its panics, and its outcome says what became of it.
            drop(thread.join());
        }
    }

    fn failure(&self) -> Option<DatabaseError> {
        match &mut *self.job.outcome() {
            Outcome::Failed(error) => Some(error.take().unwrap_or(DatabaseError::Poisoned)),
            Outcome::Pending | Outcome::Made => None,
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        self.job.stop.store(true, Ordering::Relaxed);
        self.join();
        if let Outcome::Failed(Some(error)) = &*self.job.outcome() {
            tracing::warn!(error = %error, "a log upload failed, and no call was left to report it");
        }
    }
}

impl fmt::Debug for Upload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upload")
            .field("key", &self.job.key)
            .finish_non_exhaustive()
    }
}
