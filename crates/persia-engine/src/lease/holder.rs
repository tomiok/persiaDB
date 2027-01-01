//! Taking, renewing and releasing the lease (SPEC §11.3).

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, UNIX_EPOCH};

use bytes::Bytes;
use persia_storage::retry::{Clock, SystemClock};
use persia_storage::{Error, Key, ObjectVersion, Op, PutOutcome, Storage};

use super::{LEASE_KEY, LeaseRecord, LeaseRecordError, TOKEN_LIMIT};
use crate::db::SegmentIds;

/// How often an open tries again after another open changed the lease under it. The winner then holds it, so the next
/// read answers; only a store whose lease changes at every read gets here.
const TAKE_ATTEMPTS: u32 = 8;

/// How long a lease lasts and how often it is renewed.
#[derive(Clone)]
pub struct LeaseOptions {
    /// How long the lease lasts from each renewal. After a crash, the next writer waits for as long.
    pub duration: Duration,
    /// How often the background thread renews it; less than `duration`. A renewal the store did not answer is repeated
    /// after a fifth of this.
    pub renew_every: Duration,
    /// Where the time comes from: the wall clock for the expiry others read, the monotonic one for the holder's own.
    pub clock: Arc<dyn Clock>,
}

impl Default for LeaseOptions {
    /// 30 s, renewed every 10 s, on the system's clocks.
    fn default() -> Self {
        Self {
            duration: Duration::from_secs(30),
            renew_every: Duration::from_secs(10),
            clock: Arc::new(SystemClock),
        }
    }
}

impl fmt::Debug for LeaseOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LeaseOptions")
            .field("duration", &self.duration)
            .field("renew_every", &self.renew_every)
            .finish_non_exhaustive()
    }
}

/// Why the lease could not be taken, or is no longer held.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LeaseError {
    /// Another writer holds it. By this machine's clock it ends in `expires_in` unless its holder renews it.
    #[error(
        "another writer has the database open (its lease ends in {expires_in:?} unless it is renewed)"
    )]
    Held {
        /// How much of it is left.
        expires_in: Duration,
    },
    /// This writer's lease lapsed before it could be renewed, or another writer took it. It must stop writing.
    #[error("the writer lease was lost: {why}")]
    Lost {
        /// How.
        why: &'static str,
    },
    /// The store lacks a conditional create or a compare-and-swap, so it can have no writer.
    #[error("no writer on this store: {op} is not supported: {reason}")]
    Unsupported {
        /// What it lacks.
        op: Op,
        /// Why, in the store's words.
        reason: String,
    },
    /// The options break their rule.
    #[error("a lease is renewed more often than it lasts, and lasts at most one day")]
    Options,
    /// The database has manifests and no lease. The lease is never deleted, so something else removed it, and a writer
    /// that still holds it could take the same fence token as this one.
    #[error("the database has manifests but its writer lease is missing: {LEASE_KEY} was deleted")]
    Missing,
    /// The stored lease does not decode.
    #[error(transparent)]
    Record(#[from] LeaseRecordError),
    /// Every fence token was given out.
    #[error("the database has used every fence token")]
    NoTokenLeft,
    /// The store failed.
    #[error(transparent)]
    Storage(Error),
    /// The thread that renews the lease could not be started.
    #[error("cannot start the thread that renews the writer lease")]
    Thread(#[source] std::io::Error),
}

impl From<Error> for LeaseError {
    fn from(err: Error) -> Self {
        match err {
            // An endpoint can answer so to the first request that needs it, after claiming the capability.
            Error::Unsupported { op, reason } => Self::Unsupported {
                op,
                reason: reason.into_owned(),
            },
            err => Self::Storage(err),
        }
    }
}

/// The writer lease, held: a background thread renews it until [`release`](Self::release) or the drop.
///
/// A drop stops the thread and leaves the lease as it is, as a crash would: the next writer waits for its end. Both
/// wait for a renewal that is under way, for as long as the store takes to give up on it (`persia-cloud`: about 20 s
/// at most).
///
/// ```
/// use std::sync::Arc;
/// use persia_engine::lease::{LeaseError, LeaseOptions, WriterLease};
/// use persia_storage::{MemoryStorage, Storage};
///
/// let store: Arc<dyn Storage> = Arc::new(MemoryStorage::new());
/// // A new database: no manifest, so no fence token yet.
/// let first = WriterLease::take(Arc::clone(&store), 0, LeaseOptions::default())?;
/// assert_eq!(first.fence_token(), 1);
/// let second = WriterLease::take(Arc::clone(&store), 0, LeaseOptions::default());
/// assert!(matches!(second, Err(LeaseError::Held { .. })));
/// first.release()?;
/// // The newest manifest's fence token is 4 by now: the next writer's is above it.
/// assert_eq!(WriterLease::take(store, 4, LeaseOptions::default())?.fence_token(), 5);
/// # Ok::<(), LeaseError>(())
/// ```
pub struct WriterLease {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// What the holder and its thread share.
struct Shared {
    lease: Lease,
    stop: Mutex<bool>,
    wake: Condvar,
}

/// The lease without its thread.
struct Lease {
    storage: Arc<dyn Storage>,
    key: Key,
    options: LeaseOptions,
    fence_token: u64,
    /// The object as this holder last wrote it. Locked over the store's calls: one change is in flight at a time.
    object: Mutex<Object>,
    /// Apart from `object`, so a writer that asks whether it may write never waits for the store.
    standing: Mutex<Standing>,
}

struct Object {
    record: LeaseRecord,
    version: ObjectVersion,
    /// A change the store did not answer: it may have been made, so it is repeated as it is before any other.
    unanswered: Option<Change>,
}

#[derive(Clone)]
struct Change {
    record: LeaseRecord,
    /// The monotonic time by which the lease it makes has lapsed.
    until: Duration,
}

/// Whether the holder may write.
#[derive(Clone, Copy)]
enum Standing {
    Until(Duration),
    Lost(&'static str),
}

const LAPSED: &str = "it was not renewed in time";
const TAKEN: &str = "another writer took it";
const REFUSED: &str = "the store no longer supports a compare-and-swap";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every guarded value is replaced whole, so a panic elsewhere leaves it usable.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// The wall clock since the Unix epoch (0 before it).
fn wall(clock: &dyn Clock) -> Duration {
    clock.now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

impl Change {
    /// A lease from now on. The time is read before the request is sent, so what the request takes is not added to it.
    fn from_now(
        options: &LeaseOptions,
        holder_id: u128,
        fence_token: u64,
        renewal: u64,
    ) -> Result<Self, LeaseError> {
        let until = options.clock.monotonic().saturating_add(options.duration);
        // Rounded up: others must not see it end before its holder does.
        let end = wall(&*options.clock).saturating_add(options.duration);
        let expires_at = millis(end.saturating_add(Duration::from_nanos(999_999)));
        Ok(Self {
            record: LeaseRecord::new(holder_id, fence_token, renewal, expires_at)?,
            until,
        })
    }

    fn bytes(&self) -> Bytes {
        Bytes::from(self.record.encode())
    }
}

impl Lease {
    /// Takes the lease (SPEC §11.3): creates it, or swaps one that ended for its own.
    fn take(
        storage: Arc<dyn Storage>,
        newest_token: u64,
        holder_id: u128,
        options: LeaseOptions,
    ) -> Result<Self, LeaseError> {
        if options.renew_every.is_zero()
            || options.renew_every >= options.duration
            || options.duration > Duration::from_hours(24)
        {
            return Err(LeaseError::Options);
        }
        let capabilities = storage.capabilities();
        for (has, op) in [
            (capabilities.conditional_put, Op::PutIfAbsent),
            (capabilities.compare_and_swap, Op::PutIfVersion),
        ] {
            if !has {
                return Err(LeaseError::Unsupported {
                    op,
                    reason: storage.unsupported_reason(op).into_owned(),
                });
            }
        }
        let key = Key::new(LEASE_KEY).map_err(Error::from)?;
        for _ in 0..TAKE_ATTEMPTS {
            let found = match storage.get_versioned(&key) {
                Ok((bytes, version)) => Some((LeaseRecord::decode(&bytes)?, version)),
                Err(Error::NotFound { .. }) => None,
                Err(err) => return Err(err.into()),
            };
            if let Some((record, _)) = &found {
                let now = millis(wall(&*options.clock));
                let left = record.expires_at().saturating_sub(now);
                if left > 0 {
                    return Err(LeaseError::Held {
                        expires_in: Duration::from_millis(left),
                    });
                }
            } else if newest_token > 0 {
                return Err(LeaseError::Missing);
            }
            let (last_token, last_renewal) = found
                .as_ref()
                .map_or((0, 0), |(r, _)| (r.fence_token(), r.renewal()));
            let fence_token = last_token
                .max(newest_token)
                .checked_add(1)
                .filter(|token| *token < TOKEN_LIMIT)
                .ok_or(LeaseError::NoTokenLeft)?;
            let renewal = last_renewal.saturating_add(1);
            let change = Change::from_now(&options, holder_id, fence_token, renewal)?;
            let version = if let Some((_, version)) = &found {
                match storage.put_if_version(&key, change.bytes(), version) {
                    Ok(version) => version,
                    Err(Error::Conflict { .. } | Error::NotFound { .. }) => continue,
                    Err(err) => return Err(err.into()),
                }
            } else {
                if storage.put_if_absent(&key, change.bytes())? == PutOutcome::AlreadyExists {
                    continue;
                }
                // A create names no version. Another open may have taken the lease before this read, if this one was
                // stalled for as long as it lasts.
                let (bytes, version) = storage.get_versioned(&key)?;
                if bytes != change.bytes() {
                    continue;
                }
                version
            };
            let lease = Self {
                storage,
                key,
                options,
                fence_token,
                object: Mutex::new(Object {
                    record: change.record,
                    version,
                    unanswered: None,
                }),
                standing: Mutex::new(Standing::Until(change.until)),
            };
            // Taking it may have needed longer than it lasts.
            lease.check()?;
            return Ok(lease);
        }
        Err(Error::Conflict { key }.into())
    }

    /// Whether the holder may still write. Once lost, a lease stays lost: the writer may have acted on the answer.
    fn check(&self) -> Result<(), LeaseError> {
        let mut standing = lock(&self.standing);
        if let Standing::Until(until) = *standing
            && self.options.clock.monotonic() >= until
        {
            *standing = Standing::Lost(LAPSED);
        }
        match *standing {
            Standing::Until(_) => Ok(()),
            Standing::Lost(why) => Err(LeaseError::Lost { why }),
        }
    }

    /// Reads the lease and checks that it is still this holder's. It is lost if not.
    fn confirm(&self) -> Result<(), LeaseError> {
        self.check()?;
        let holder_id = lock(&self.object).record.holder_id();
        let record = match self.storage.get_versioned(&self.key) {
            Ok((bytes, _)) => LeaseRecord::decode(&bytes)?,
            Err(Error::NotFound { .. }) => return Err(self.lose(TAKEN)),
            Err(err) => return Err(err.into()),
        };
        if (record.holder_id(), record.fence_token()) == (holder_id, self.fence_token) {
            Ok(())
        } else {
            Err(self.lose(TAKEN))
        }
    }

    fn lose(&self, why: &'static str) -> LeaseError {
        let mut standing = lock(&self.standing);
        if let Standing::Until(_) = *standing {
            *standing = Standing::Lost(why);
        }
        match *standing {
            Standing::Lost(why) => LeaseError::Lost { why },
            Standing::Until(_) => LeaseError::Lost { why: TAKEN },
        }
    }

    /// Makes `change`, or repeats the one still unanswered instead; gives the one it made.
    fn swap(&self, object: &mut Object, change: Change) -> Result<Change, LeaseError> {
        let change = object.unanswered.take().unwrap_or(change);
        match self
            .storage
            .put_if_version(&self.key, change.bytes(), &object.version)
        {
            Ok(version) => {
                object.record = change.record;
                object.version = version;
                Ok(change)
            }
            // The lease is never deleted (ADR-0081): one that is gone is not this writer's any more either.
            Err(Error::Conflict { .. } | Error::NotFound { .. }) => Err(self.lose(TAKEN)),
            // No later renewal can work either.
            Err(Error::Unsupported { .. }) => Err(self.lose(REFUSED)),
            Err(err) => {
                object.unanswered = Some(change);
                Err(err.into())
            }
        }
    }

    /// Extends the lease by its whole duration from now. A lapsed one is not renewed, even if nobody took it.
    fn renew(&self) -> Result<(), LeaseError> {
        let mut object = lock(&self.object);
        // Two at most: an unanswered renewal goes first. It lasts from when it was first sent, so one from now follows
        // at once: waiting for the next turn could be too late.
        loop {
            self.check()?;
            let settles = object.unanswered.is_some();
            let next = Change::from_now(
                &self.options,
                object.record.holder_id(),
                self.fence_token,
                object.record.renewal().saturating_add(1),
            )?;
            let made = self.swap(&mut object, next)?;
            // The time it took may have been longer than what was left.
            self.check()?;
            let mut standing = lock(&self.standing);
            if let Standing::Until(until) = *standing {
                *standing = Standing::Until(until.max(made.until));
            }
            if !settles {
                return Ok(());
            }
        }
    }

    /// Ends the lease, so the next writer need not wait.
    fn release(&self) -> Result<(), LeaseError> {
        let mut object = lock(&self.object);
        self.check()?;
        // Two at most: an unanswered renewal goes first, and the release after it.
        loop {
            let released = Change {
                record: LeaseRecord::new(
                    object.record.holder_id(),
                    self.fence_token,
                    object.record.renewal().saturating_add(1),
                    0,
                )?,
                until: Duration::ZERO,
            };
            if self.swap(&mut object, released)?.record.expires_at() == 0 {
                break;
            }
        }
        *lock(&self.standing) = Standing::Lost("it was released");
        Ok(())
    }
}

impl Shared {
    /// The renewing thread: until told to stop, or the lease is lost.
    fn keep(&self) {
        let every = self.lease.options.renew_every;
        let mut wait = every;
        while !self.stopped_within(wait) {
            wait = match self.lease.renew() {
                Ok(()) => every,
                Err(error @ LeaseError::Lost { .. }) => {
                    tracing::warn!(error = %error, "the writer stops");
                    return;
                }
                Err(error) => {
                    // Its message only: a store's error can hold a request's URL (SPEC §10.1 "Tracing").
                    tracing::warn!(error = %error, "the writer lease could not be renewed yet");
                    (every / 5).max(Duration::from_millis(1))
                }
            };
        }
    }

    /// Waits for `wait` and says whether the thread was told to stop.
    fn stopped_within(&self, wait: Duration) -> bool {
        let stop = lock(&self.stop);
        let (stop, _) = self
            .wake
            .wait_timeout_while(stop, wait, |stop| !*stop)
            .unwrap_or_else(PoisonError::into_inner);
        *stop
    }
}

impl WriterLease {
    /// Takes the lease of the database in `storage` and starts renewing it. `newest_token` is the newest manifest's
    /// fence token (0 without one).
    ///
    /// # Errors
    /// [`LeaseError::Held`] while another writer has it; [`LeaseError::Unsupported`] on a store that can have no
    /// writer; [`LeaseError::Missing`] when `newest_token` is not 0 and there is no lease; or as the variants say.
    /// After a [`LeaseError::Storage`] the lease may have been taken all the same: the
    /// next open then waits for its end.
    pub fn take(
        storage: Arc<dyn Storage>,
        newest_token: u64,
        options: LeaseOptions,
    ) -> Result<Self, LeaseError> {
        // Random for each open, so no two writers' leases have equal bytes.
        let holder_id = SegmentIds::random().next_id();
        let shared = Arc::new(Shared {
            lease: Lease::take(storage, newest_token, holder_id, options)?,
            stop: Mutex::new(false),
            wake: Condvar::new(),
        });
        let keeper = Arc::clone(&shared);
        match std::thread::Builder::new()
            .name("persia-lease".to_owned())
            .spawn(move || keeper.keep())
        {
            Ok(thread) => Ok(Self {
                shared,
                thread: Some(thread),
            }),
            Err(err) => {
                // Nobody will renew it. If this fails as well it ends by itself.
                if let Err(error) = shared.lease.release() {
                    tracing::warn!(error = %error, "the writer lease was not released");
                }
                Err(LeaseError::Thread(err))
            }
        }
    }

    /// This open's fence token: above every earlier writer's.
    pub fn fence_token(&self) -> u64 {
        self.shared.lease.fence_token
    }

    /// Whether this writer may still write, without asking the store: what it checks before each request that writes.
    /// Once this has failed it always does.
    ///
    /// # Errors
    /// [`LeaseError::Lost`].
    pub fn check(&self) -> Result<(), LeaseError> {
        self.shared.lease.check()
    }

    /// Asks the store whether the lease is still this writer's. A writer does once, after its first commit: if the
    /// lease was deleted and made again meanwhile, another writer may have the same fence token, and no commit would
    /// tell them apart.
    ///
    /// # Errors
    /// [`LeaseError::Lost`] if it is another's or gone; [`LeaseError::Storage`] if the store did not say.
    pub fn confirm(&self) -> Result<(), LeaseError> {
        self.shared.lease.confirm()
    }

    /// Stops renewing and ends the lease, so the next writer opens at once.
    ///
    /// # Errors
    /// [`LeaseError::Lost`] if it was lost before, [`LeaseError::Storage`] if the store failed: the lease then ends by
    /// itself.
    pub fn release(mut self) -> Result<(), LeaseError> {
        self.stop();
        self.shared.lease.release()
    }

    fn stop(&mut self) {
        *lock(&self.shared.stop) = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the thread that renews the writer lease panicked");
        }
    }
}

impl Drop for WriterLease {
    fn drop(&mut self) {
        self.stop();
    }
}

impl fmt::Debug for WriterLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriterLease")
            .field("fence_token", &self.fence_token())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
