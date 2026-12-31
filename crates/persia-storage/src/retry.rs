//! Retrying transient failures: exponential backoff with full jitter (SPEC §10.1).
//!
//! Sleeping goes through a [`Clock`] and the jitter through a seeded [`Jitter`] generator, so tests replay the exact
//! schedule without waiting. A call may bound its retries by a request budget ([`deadline`],
//! [`RetryPolicy::run_within`]) on the clock's monotonic time. Each retry, and a loop the budget ended, is a `debug`
//! event of target `persia_storage::retry` that holds the error's kind and never its causes (SPEC §10.1 "Tracing").

use core::time::Duration;
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime};

use bytes::Bytes;

use crate::error::{Error, ErrorKind, Op, Result};
use crate::meta::PutOutcome;

impl Error {
    /// Whether repeating the operation may succeed: only [`ErrorKind::Transient`] errors (SPEC §10.1).
    pub fn is_retryable(&self) -> bool {
        self.kind() == ErrorKind::Transient
    }
}

/// Where a retry loop sleeps, and what a backend that keeps its own times reads them from (the memory backend's
/// [`ObjectMeta::last_modified`](crate::ObjectMeta::last_modified)). Tests inject one that records the delays or that
/// a test moves by hand ([`ManualClock`]).
pub trait Clock: Send + Sync {
    /// Blocks the calling thread for `duration`.
    fn sleep(&self, duration: Duration);

    /// The current wall-clock time. The default is [`SystemTime::now`], so a clock given to
    /// [`MemoryStorage::with_clock`](crate::MemoryStorage::with_clock) to control its objects' times must implement
    /// `now` itself (as [`ManualClock`] does): one that only implements `sleep` stamps objects with the system time.
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    /// Time since a fixed, arbitrary origin; never goes backward, and a change of the wall clock does not move it.
    /// What a request budget ([`deadline`], [`RetryPolicy::run_within`]) and a call's duration are measured on.
    ///
    /// The default is the time elapsed on [`Instant`] since an origin the process takes the first time any clock is
    /// asked, so a clock that only implements `sleep` (one that records the delays) still measures real time; a
    /// test clock that must see its own sleeps implements `monotonic` too (as [`ManualClock`] does).
    fn monotonic(&self) -> Duration {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed()
    }
}

/// The deadline of a request budget of `budget` that starts now, as a value of `clock`'s
/// [`monotonic`](Clock::monotonic) time, for [`RetryPolicy::run_within`] (SPEC §10.1). `None` is unlimited: no budget,
/// or one so large that the deadline would overflow.
///
/// ```
/// use std::time::{Duration, UNIX_EPOCH};
/// use persia_storage::retry::{Clock, ManualClock, deadline};
///
/// let clock = ManualClock::new(UNIX_EPOCH);
/// clock.advance(Duration::from_secs(5));
/// assert_eq!(deadline(&clock, Some(Duration::from_secs(2))), Some(Duration::from_secs(7)));
/// assert_eq!(deadline(&clock, None), None);
/// ```
pub fn deadline(clock: &dyn Clock, budget: Option<Duration>) -> Option<Duration> {
    budget.and_then(|budget| clock.monotonic().checked_add(budget))
}

/// The real clock: [`std::thread::sleep`] and [`SystemTime::now`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// A clock that only moves when told to: [`Clock::sleep`] and [`ManualClock::advance`] add to its time, so a test of
/// anything that reads [`Clock::now`] or [`Clock::monotonic`] is deterministic.
///
/// Its monotonic time starts at zero and moves with `advance` and `sleep` only: [`set`](Self::set) changes the wall
/// clock alone, as a change of the system time does not move a real monotonic clock.
///
/// ```
/// use std::time::{Duration, UNIX_EPOCH};
/// use persia_storage::retry::{Clock, ManualClock};
///
/// let clock = ManualClock::new(UNIX_EPOCH);
/// clock.advance(Duration::from_secs(60));
/// clock.sleep(Duration::from_secs(1));
/// assert_eq!(clock.now(), UNIX_EPOCH + Duration::from_secs(61));
/// clock.set(UNIX_EPOCH);
/// assert_eq!(clock.monotonic(), Duration::from_secs(61));
/// ```
#[derive(Debug)]
pub struct ManualClock {
    now: std::sync::Mutex<SystemTime>,
    // Its own field, not derived from `now`: `set` may move `now` back, and this must never go backward.
    monotonic: std::sync::Mutex<Duration>,
}

impl ManualClock {
    /// A clock that reads `start` until it is moved, with its monotonic time at zero.
    pub const fn new(start: SystemTime) -> Self {
        Self {
            now: std::sync::Mutex::new(start),
            monotonic: std::sync::Mutex::new(Duration::ZERO),
        }
    }

    /// Moves the clock, and its monotonic time, forward by `by`; a move past the latest time the platform represents
    /// leaves the wall clock where it is, and a move past [`Duration::MAX`] leaves the monotonic time where it is (so
    /// does a `sleep` that long).
    pub fn advance(&self, by: Duration) {
        {
            let mut now = self
                .now
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(later) = now.checked_add(by) {
                *now = later;
            }
        }
        let mut monotonic = self
            .monotonic
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(later) = monotonic.checked_add(by) {
            *monotonic = later;
        }
    }

    /// Sets the wall clock to `to`, forward or back. The monotonic time does not move.
    pub fn set(&self, to: SystemTime) {
        *self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = to;
    }
}

impl Clock for ManualClock {
    fn sleep(&self, duration: Duration) {
        self.advance(duration);
    }

    fn now(&self) -> SystemTime {
        *self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn monotonic(&self) -> Duration {
        *self
            .monotonic
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The random source for backoff jitter: `SplitMix64`, seeded, so a schedule is reproducible from its seed.
///
/// Shared by `&self` (backends are `Sync`); concurrent callers each get a distinct value. Not for anything
/// security-relevant.
#[derive(Debug)]
pub struct Jitter {
    state: AtomicU64,
}

impl Jitter {
    const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

    /// A generator that always yields the same sequence for `seed`.
    pub const fn new(seed: u64) -> Self {
        Self {
            state: AtomicU64::new(seed),
        }
    }

    /// A generator seeded from the process's hash randomness, for production use (so that many clients do not
    /// retry in lockstep).
    pub fn from_entropy() -> Self {
        Self::new(RandomState::new().hash_one(0u8))
    }

    /// The next 64 random bits.
    pub fn next_u64(&self) -> u64 {
        // SplitMix64 (Steele, Lea, Flood 2014): the state is a counter, so one atomic add advances it; wrapping
        // arithmetic is the algorithm.
        let mut z = self
            .state
            .fetch_add(Self::GAMMA, Ordering::Relaxed)
            .wrapping_add(Self::GAMMA);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// How often and how long to retry [`ErrorKind::Transient`] errors (SPEC §10.1).
///
/// Before retry `n` (counted from 0) the caller waits a uniformly random duration in
/// `0..=min(max_delay, base_delay · 2ⁿ)` ("full jitter"), which spreads out clients that failed together.
///
/// ```
/// use std::time::Duration;
/// use persia_storage::retry::{Jitter, RetryPolicy, SystemClock};
/// use persia_storage::{Error, Op};
///
/// let policy = RetryPolicy { base_delay: Duration::ZERO, ..RetryPolicy::default() };
/// let mut calls = 0;
/// let out = policy.run(&SystemClock, &Jitter::new(1), || {
///     calls += 1;
///     if calls < 3 {
///         return Err(Error::Transient { op: Op::Get, target: "k".into(), source: "503".into() });
///     }
///     Ok(calls)
/// });
/// assert_eq!(out?, 3);
/// # Ok::<(), Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Attempts in total, the first included; `0` is treated as `1` (no retries).
    pub max_attempts: u32,
    /// Upper bound of the first delay; doubles with every retry.
    pub base_delay: Duration,
    /// Upper bound of any delay.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    /// 5 attempts, 50 ms base, 5 s cap (SPEC §10.1).
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay: Duration::from_millis(50),
            max_delay: Duration::from_secs(5),
        }
    }
}

impl RetryPolicy {
    /// Never retry.
    pub const NONE: Self = Self {
        max_attempts: 1,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
    };

    /// The longest wait before retry `retry` (from 0): `min(max_delay, base_delay · 2^retry)`, at most
    /// `u64::MAX` nanoseconds.
    pub fn delay_cap(&self, retry: u32) -> Duration {
        let max = nanos(self.max_delay);
        let exp = 1u64.checked_shl(retry).unwrap_or(u64::MAX);
        Duration::from_nanos(nanos(self.base_delay).saturating_mul(exp).min(max))
    }

    /// The wait before retry `retry` (from 0) given 64 random bits: uniform in `0..=delay_cap(retry)`.
    pub fn delay(&self, retry: u32, random: u64) -> Duration {
        let cap = u128::from(nanos(self.delay_cap(retry)));
        // Multiply-shift maps `random` onto 0..=cap (bias at most (cap+1)/2^64, negligible). The product is
        // < 2^64 · 2^64, so it cannot saturate, and a shift by 64 of a u128 cannot fail.
        let scaled = u128::from(random)
            .saturating_mul(cap.saturating_add(1))
            .checked_shr(64)
            .unwrap_or(0);
        Duration::from_nanos(u64::try_from(scaled).unwrap_or(u64::MAX))
    }

    /// Runs `op` until it succeeds, fails with a non-retryable error, or `max_attempts` are used up; sleeps
    /// [`delay`](Self::delay) on `clock` between attempts: [`run_within`](Self::run_within) with no request budget.
    ///
    /// # Errors
    /// The first non-retryable error, or the last retryable one.
    pub fn run<T>(
        &self,
        clock: &dyn Clock,
        jitter: &Jitter,
        op: impl FnMut() -> Result<T>,
    ) -> Result<T> {
        self.run_within(clock, jitter, None, op)
    }

    /// Runs `op` as [`run`](Self::run) does, within a request budget that ends at `deadline`, a value of `clock`'s
    /// [`monotonic`](Clock::monotonic) time ([`deadline()`] computes it; `None` is unlimited). SPEC §10.1.
    ///
    /// A retry starts only if its delay ends by the deadline; otherwise the loop stops, without sleeping, and returns
    /// the last error as it is. The first attempt always runs, even past the deadline, and an attempt in progress is
    /// never cut, so a loop lasts at most its deadline plus one attempt. One deadline may be shared by every loop a
    /// call runs; such a call can then last its budget plus one attempt of each loop.
    ///
    /// ```
    /// use std::time::{Duration, UNIX_EPOCH};
    /// use persia_storage::retry::{ManualClock, Jitter, RetryPolicy, deadline};
    /// use persia_storage::{Error, ErrorKind, Op};
    ///
    /// let clock = ManualClock::new(UNIX_EPOCH);
    /// let policy = RetryPolicy { max_attempts: 100, ..RetryPolicy::default() };
    /// let budget = deadline(&clock, Some(Duration::from_secs(1)));
    /// let mut calls = 0;
    /// let out: Result<(), Error> = policy.run_within(&clock, &Jitter::new(1), budget, || {
    ///     calls += 1;
    ///     Err(Error::Transient { op: Op::Get, target: "k".into(), source: "503".into() })
    /// });
    /// assert_eq!(out.unwrap_err().kind(), ErrorKind::Transient);
    /// assert!(calls < 100, "the budget ended the retries");
    /// ```
    ///
    /// # Errors
    /// The first non-retryable error, or the last retryable one.
    pub fn run_within<T>(
        &self,
        clock: &dyn Clock,
        jitter: &Jitter,
        deadline: Option<Duration>,
        mut op: impl FnMut() -> Result<T>,
    ) -> Result<T> {
        let mut retry = 0u32;
        loop {
            match op() {
                Err(err) if err.is_retryable() && retry.saturating_add(1) < self.max_attempts => {
                    let delay = self.delay(retry, jitter.next_u64());
                    let (op_name, key) = transient_subject(&err);
                    if let Some(deadline) = deadline {
                        // An end past what a `Duration` holds is past any deadline.
                        let in_budget = clock
                            .monotonic()
                            .checked_add(delay)
                            .is_some_and(|end| end <= deadline);
                        if !in_budget {
                            tracing::debug!(
                                op = op_name.map(tracing::field::display),
                                key,
                                retries = retry,
                                kind = ?err.kind(),
                                "storage request budget spent"
                            );
                            return Err(err);
                        }
                    }
                    tracing::debug!(
                        op = op_name.map(tracing::field::display),
                        key,
                        retry,
                        delay_ms = millis(delay),
                        kind = ?err.kind(),
                        "storage retry"
                    );
                    clock.sleep(delay);
                    retry = retry.saturating_add(1);
                }
                out => return out,
            }
        }
    }

    /// Retries a backend's raw `put_if_absent` (`put`) and resolves the ambiguity of `AlreadyExists` (SPEC §10.1):
    /// an attempt that failed, here or in a retry inside the backend's SDK, may still have been applied, so the
    /// object found may be this caller's own write. On every `AlreadyExists` the object is read back (`get`, retried
    /// too): equal to `data` ⇒ [`PutOutcome::Created`].
    ///
    /// Plain [`run`](Self::run) must not be used for `put_if_absent`: it would report a won commit as lost.
    ///
    /// A read-back that finds no object (the one the create found was deleted, or the create conflicted with a write
    /// still in flight, S3's 409 `ConditionalRequestConflict`) leaves nothing to resolve against: the create is
    /// repeated, after the policy's delay, within the same number of attempts; past it the error is `Transient`,
    /// never `NotFound`, which would read as "absent".
    ///
    /// # Errors
    /// As [`run`](Self::run), for either operation. An error leaves the outcome unknown: the write may have been
    /// applied (SPEC §10.4).
    pub fn run_put_if_absent(
        &self,
        clock: &dyn Clock,
        jitter: &Jitter,
        data: &[u8],
        mut put: impl FnMut() -> Result<PutOutcome>,
        mut get: impl FnMut() -> Result<Bytes>,
    ) -> Result<PutOutcome> {
        let mut repeat = 0u32;
        loop {
            let outcome = self.run(clock, jitter, &mut put)?;
            if outcome != PutOutcome::AlreadyExists {
                return Ok(outcome);
            }
            match self.run(clock, jitter, &mut get) {
                Ok(found) if found == data => return Ok(PutOutcome::Created),
                Ok(_) => return Ok(PutOutcome::AlreadyExists),
                Err(Error::NotFound { key }) => {
                    if repeat.saturating_add(1) >= self.max_attempts {
                        return Err(Error::Transient {
                            op: Op::PutIfAbsent,
                            target: key.as_str().to_owned(),
                            source:
                                "the conditional create kept finding an object that a read did not"
                                    .into(),
                        });
                    }
                    clock.sleep(self.delay(repeat, jitter.next_u64()));
                    repeat = repeat.saturating_add(1);
                }
                Err(err) => return Err(err),
            }
        }
    }
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// Whole milliseconds, at most `u64::MAX`.
pub(crate) fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The operation and key (or prefix) a retried error names. Only [`Error::Transient`] is retried; the error's source
/// is left out on purpose: a backend's error can hold a request's URL or a credential (SPEC §10.1 "Tracing").
fn transient_subject(err: &Error) -> (Option<Op>, &str) {
    match err {
        Error::Transient { op, target, .. } => (Some(*op), target),
        _ => (None, ""),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::causes::Causes;
    use crate::error::Op;
    use crate::key::Key;

    #[derive(Debug, Default)]
    struct RecordingClock(Mutex<Vec<Duration>>);

    impl Clock for RecordingClock {
        fn sleep(&self, duration: Duration) {
            self.0.lock().unwrap().push(duration);
        }

        // Only sleeping moves it, so a deadline test sees exactly the delays the loop slept.
        fn monotonic(&self) -> Duration {
            self.0.lock().unwrap().iter().sum()
        }
    }

    fn transient() -> Error {
        Error::Transient {
            op: Op::Get,
            target: "k".into(),
            source: "503".into(),
        }
    }

    fn policy() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(250),
        }
    }

    #[test]
    fn only_transient_errors_are_retryable() {
        assert!(transient().is_retryable());
        let not_found = Error::NotFound {
            key: Key::new("k").unwrap(),
        };
        assert!(!not_found.is_retryable());
        let io = Error::Io {
            op: Op::Put,
            target: "k".into(),
            source: std::io::Error::from(std::io::ErrorKind::TimedOut),
        };
        assert!(!io.is_retryable(), "backends classify; Io is never retried");
    }

    #[test]
    fn caps_double_up_to_the_maximum() {
        let p = policy();
        let caps: Vec<u64> = (0..4)
            .map(|n| u64::try_from(p.delay_cap(n).as_millis()).unwrap())
            .collect();
        assert_eq!(caps, [100, 200, 250, 250]);
        assert_eq!(p.delay_cap(u32::MAX), p.max_delay);
        let huge = RetryPolicy {
            max_attempts: 2,
            base_delay: Duration::MAX,
            max_delay: Duration::MAX,
        };
        assert_eq!(huge.delay_cap(63), Duration::from_nanos(u64::MAX));
    }

    #[test]
    fn delay_spans_zero_to_the_cap() {
        let p = policy();
        assert_eq!(p.delay(1, 0), Duration::ZERO);
        assert_eq!(p.delay(1, u64::MAX), p.delay_cap(1));
        assert_eq!(p.delay(1, 1 << 63), p.delay_cap(1) / 2);
        assert_eq!(RetryPolicy::NONE.delay(3, u64::MAX), Duration::ZERO);
    }

    #[test]
    fn retries_transient_errors_with_the_seeded_schedule() {
        let clock = RecordingClock::default();
        let mut calls = 0;
        let out = policy().run(&clock, &Jitter::new(42), || {
            calls += 1;
            if calls < 3 {
                Err(transient())
            } else {
                Ok(calls)
            }
        });
        assert_eq!(out.unwrap(), 3);
        let jitter = Jitter::new(42);
        let expected: Vec<Duration> = (0..2)
            .map(|n| policy().delay(n, jitter.next_u64()))
            .collect();
        assert_eq!(*clock.0.lock().unwrap(), expected);
    }

    #[test]
    fn gives_up_after_max_attempts_with_the_last_error() {
        let clock = RecordingClock::default();
        let mut calls = 0;
        let out: Result<()> = policy().run(&clock, &Jitter::new(7), || {
            calls += 1;
            Err(transient())
        });
        assert!(out.unwrap_err().is_retryable());
        assert_eq!(calls, 4);
        let sleeps = clock.0.lock().unwrap().clone();
        assert_eq!(sleeps.len(), 3);
        for (n, d) in (0..).zip(sleeps) {
            assert!(d <= policy().delay_cap(n));
        }
    }

    #[test]
    fn non_retryable_errors_and_zero_attempts_stop_at_once() {
        for max_attempts in [0, 1, 5] {
            let clock = RecordingClock::default();
            let p = RetryPolicy {
                max_attempts,
                ..policy()
            };
            let mut calls = 0;
            let err = p
                .run(&clock, &Jitter::new(1), || -> Result<()> {
                    calls += 1;
                    if max_attempts == 5 {
                        Err(Error::Unsupported {
                            op: Op::PutIfAbsent,
                            reason: "not here".into(),
                        })
                    } else {
                        Err(transient())
                    }
                })
                .unwrap_err();
            assert_eq!(calls, 1, "{}", Causes(&err));
            assert!(clock.0.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn jitter_is_reproducible_from_its_seed() {
        let a: Vec<u64> = {
            let j = Jitter::new(3);
            (0..4).map(|_| j.next_u64()).collect()
        };
        let j = Jitter::new(3);
        assert_eq!(a, (0..4).map(|_| j.next_u64()).collect::<Vec<_>>());
        // SplitMix64 reference value for seed 0.
        assert_eq!(Jitter::new(0).next_u64(), 0xe220_a839_7b1d_cdaf);
    }

    /// A put whose first attempt is applied but answered with a transient error; `stored` is what the server holds.
    fn lost_response_put(
        stored: &Mutex<Option<Bytes>>,
        data: &Bytes,
        calls: &mut u32,
    ) -> Result<PutOutcome> {
        *calls += 1;
        let mut s = stored.lock().unwrap();
        if s.is_some() {
            return Ok(PutOutcome::AlreadyExists);
        }
        *s = Some(data.clone());
        if *calls == 1 {
            Err(transient())
        } else {
            Ok(PutOutcome::Created)
        }
    }

    #[test]
    fn retried_put_if_absent_that_finds_its_own_write_is_created() {
        let clock = RecordingClock::default();
        let stored = Mutex::new(None);
        let data = Bytes::from_static(b"manifest by writer A");
        let mut calls = 0;
        let out = policy()
            .run_put_if_absent(
                &clock,
                &Jitter::new(1),
                &data,
                || lost_response_put(&stored, &data, &mut calls),
                || Ok(stored.lock().unwrap().clone().unwrap()),
            )
            .unwrap();
        assert_eq!(out, PutOutcome::Created);
        assert_eq!(calls, 2);
        // Plain `run` would have reported the won commit as lost.
        let stored = Mutex::new(None);
        let mut calls = 0;
        let naive = policy().run(&clock, &Jitter::new(1), || {
            lost_response_put(&stored, &data, &mut calls)
        });
        assert_eq!(naive.unwrap(), PutOutcome::AlreadyExists);
    }

    #[test]
    fn retried_put_if_absent_that_finds_another_write_already_exists() {
        let clock = RecordingClock::default();
        let theirs = Bytes::from_static(b"manifest by writer B");
        let mut calls = 0;
        let mut gets = 0;
        let out = policy()
            .run_put_if_absent(
                &clock,
                &Jitter::new(1),
                b"manifest by writer A",
                || {
                    calls += 1;
                    if calls == 1 {
                        Err(transient())
                    } else {
                        Ok(PutOutcome::AlreadyExists)
                    }
                },
                || {
                    gets += 1;
                    Ok(theirs.clone())
                },
            )
            .unwrap();
        assert_eq!((out, gets), (PutOutcome::AlreadyExists, 1));
    }

    #[test]
    fn a_read_back_that_finds_nothing_repeats_the_create() {
        let clock = RecordingClock::default();
        let data = Bytes::from_static(b"manifest by writer A");
        let k = Key::new("manifests/00000001").unwrap();
        let mut puts = 0;
        let out = policy()
            .run_put_if_absent(
                &clock,
                &Jitter::new(1),
                &data,
                || {
                    puts += 1;
                    // A conflict with a write in flight first, then the create goes through.
                    Ok(if puts == 1 {
                        PutOutcome::AlreadyExists
                    } else {
                        PutOutcome::Created
                    })
                },
                || Err(Error::NotFound { key: k.clone() }),
            )
            .unwrap();
        assert_eq!((out, puts), (PutOutcome::Created, 2));
        assert_eq!(
            clock.0.lock().unwrap().len(),
            1,
            "one delay before the repeat"
        );
    }

    #[test]
    fn a_read_back_that_never_finds_the_object_is_transient_not_not_found() {
        let clock = RecordingClock::default();
        let k = Key::new("manifests/00000001").unwrap();
        let mut puts = 0;
        let err = policy()
            .run_put_if_absent(
                &clock,
                &Jitter::new(1),
                b"manifest by writer A",
                || {
                    puts += 1;
                    Ok(PutOutcome::AlreadyExists)
                },
                || Err(Error::NotFound { key: k.clone() }),
            )
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
        assert_eq!(puts, policy().max_attempts);
    }

    #[test]
    fn already_exists_is_always_read_back() {
        let clock = RecordingClock::default();
        // Created needs no read-back; AlreadyExists is resolved even without a retry here, since the SDK may have
        // retried internally.
        let out = policy()
            .run_put_if_absent(
                &clock,
                &Jitter::new(1),
                b"x",
                || Ok(PutOutcome::Created),
                || panic!("Created needs no read-back"),
            )
            .unwrap();
        assert_eq!(out, PutOutcome::Created);
        for (stored, expected) in [
            (&b"x"[..], PutOutcome::Created),
            (b"y", PutOutcome::AlreadyExists),
        ] {
            let mut gets = 0;
            let out = policy()
                .run_put_if_absent(
                    &clock,
                    &Jitter::new(1),
                    b"x",
                    || Ok(PutOutcome::AlreadyExists),
                    || {
                        gets += 1;
                        Ok(Bytes::from_static(stored))
                    },
                )
                .unwrap();
            assert_eq!((out, gets), (expected, 1));
        }
    }

    #[test]
    fn manual_clock_monotonic_time_moves_with_advance_and_sleep_not_with_set() {
        let clock = ManualClock::new(SystemTime::UNIX_EPOCH);
        assert_eq!(clock.monotonic(), Duration::ZERO);
        clock.advance(Duration::from_secs(60));
        clock.sleep(Duration::from_secs(1));
        assert_eq!(clock.monotonic(), Duration::from_secs(61));
        // A change of the wall clock, back or forward, does not move it.
        clock.set(SystemTime::UNIX_EPOCH);
        assert_eq!(clock.monotonic(), Duration::from_secs(61));
        clock.set(SystemTime::UNIX_EPOCH + Duration::from_secs(3600));
        assert_eq!(clock.monotonic(), Duration::from_secs(61));
        assert_eq!(
            clock.now(),
            SystemTime::UNIX_EPOCH + Duration::from_secs(3600)
        );
        // Past the largest duration it stays where it is, as the wall clock does.
        clock.advance(Duration::MAX);
        assert_eq!(clock.monotonic(), Duration::from_secs(61));
    }

    #[test]
    fn the_system_clock_monotonic_time_never_goes_backward() {
        let first = SystemClock.monotonic();
        SystemClock.sleep(Duration::from_millis(1));
        let second = SystemClock.monotonic();
        assert!(second >= first.saturating_add(Duration::from_millis(1)));
    }

    /// Fails with a transient error naming the attempt (`attempt-1`, ...) until attempt `succeed_at`, if any.
    fn attempts(calls: &mut u32, succeed_at: Option<u32>) -> Result<u32> {
        *calls += 1;
        if Some(*calls) == succeed_at {
            return Ok(*calls);
        }
        Err(Error::Transient {
            op: Op::Get,
            target: format!("attempt-{calls}"),
            source: "503".into(),
        })
    }

    fn target(err: &Error) -> &str {
        match err {
            Error::Transient { target, .. } => target,
            other => panic!("not transient: {}", Causes(other)),
        }
    }

    #[test]
    fn run_within_without_a_deadline_is_run() {
        for succeed_at in [Some(1), Some(3), None] {
            let (a, b) = (RecordingClock::default(), RecordingClock::default());
            let (mut calls_a, mut calls_b) = (0, 0);
            let out_a = policy().run(&a, &Jitter::new(5), || attempts(&mut calls_a, succeed_at));
            let out_b = policy().run_within(&b, &Jitter::new(5), None, || {
                attempts(&mut calls_b, succeed_at)
            });
            assert_eq!(calls_a, calls_b);
            assert_eq!(*a.0.lock().unwrap(), *b.0.lock().unwrap());
            match (out_a, out_b) {
                (Ok(x), Ok(y)) => assert_eq!(x, y),
                (Err(x), Err(y)) => assert_eq!(target(&x), target(&y)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_deadline_ends_the_loop_with_the_last_error_before_a_sleep_past_it() {
        let p = RetryPolicy {
            max_attempts: 10,
            ..policy()
        };
        let jitter = Jitter::new(11);
        let schedule: Vec<Duration> = (0..3).map(|n| p.delay(n, jitter.next_u64())).collect();
        assert!(schedule.iter().all(|d| !d.is_zero()), "{schedule:?}");
        // Retry 1's delay ends exactly at the deadline, so it runs; retry 2's would end past it.
        let deadline = schedule[0] + schedule[1];
        let clock = RecordingClock::default();
        let mut calls = 0;
        let err = p
            .run_within(&clock, &Jitter::new(11), Some(deadline), || {
                attempts(&mut calls, None)
            })
            .unwrap_err();
        assert_eq!(calls, 3);
        assert_eq!(target(&err), "attempt-3", "the last error, as it is");
        assert_eq!(err.kind(), ErrorKind::Transient);
        assert_eq!(*clock.0.lock().unwrap(), schedule[..2]);
        assert!(clock.monotonic() <= deadline);
    }

    #[test]
    fn the_first_attempt_runs_when_the_deadline_has_passed() {
        let clock = ManualClock::new(SystemTime::UNIX_EPOCH);
        clock.advance(Duration::from_secs(10));
        let past = Some(Duration::from_secs(1));
        let mut calls = 0;
        let out = policy().run_within(&clock, &Jitter::new(1), past, || {
            attempts(&mut calls, Some(1))
        });
        assert_eq!((out.unwrap(), calls), (1, 1));
        let mut calls = 0;
        let err = policy()
            .run_within(&clock, &Jitter::new(1), past, || attempts(&mut calls, None))
            .unwrap_err();
        assert_eq!((target(&err), calls), ("attempt-1", 1));
        assert_eq!(clock.monotonic(), Duration::from_secs(10), "no sleep");
    }

    #[test]
    fn a_delay_that_overflows_the_monotonic_time_is_past_the_deadline() {
        let clock = ManualClock::new(SystemTime::UNIX_EPOCH);
        clock.advance(Duration::MAX);
        let mut calls = 0;
        let err = policy()
            .run_within(&clock, &Jitter::new(11), Some(Duration::MAX), || {
                attempts(&mut calls, None)
            })
            .unwrap_err();
        assert_eq!((target(&err), calls), ("attempt-1", 1));
    }

    #[test]
    fn deadline_is_the_budget_from_now_and_unlimited_when_it_overflows() {
        let clock = ManualClock::new(SystemTime::UNIX_EPOCH);
        clock.advance(Duration::from_secs(5));
        assert_eq!(deadline(&clock, None), None);
        assert_eq!(
            deadline(&clock, Some(Duration::from_secs(2))),
            Some(Duration::from_secs(7))
        );
        assert_eq!(deadline(&clock, Some(Duration::MAX)), None);
    }

    fn transient_with_secret() -> Error {
        Error::Transient {
            op: Op::GetRange,
            target: "segments/c/1.seg".into(),
            source: "FAKE-SECRET-123".into(),
        }
    }

    #[test]
    fn every_retry_is_a_debug_event_with_its_fields() {
        let clock = RecordingClock::default();
        let mut calls = 0;
        let (out, events) = crate::traced::capture::capture(|| {
            policy().run(&clock, &Jitter::new(42), || {
                calls += 1;
                if calls < 3 {
                    Err(transient_with_secret())
                } else {
                    Ok(calls)
                }
            })
        });
        assert_eq!(out.unwrap(), 3);
        let sleeps = clock.0.lock().unwrap().clone();
        assert_eq!(events.len(), 2, "{events:?}");
        for ((n, event), slept) in (0u32..).zip(&events).zip(&sleeps) {
            assert_eq!(event.target, "persia_storage::retry");
            assert_eq!(event.level, tracing::Level::DEBUG);
            assert_eq!(event.field("message"), Some("storage retry"));
            assert_eq!(event.field("op"), Some("get_range"));
            assert_eq!(event.field("key"), Some("segments/c/1.seg"));
            assert_eq!(event.field("retry"), Some(n.to_string().as_str()));
            assert_eq!(
                event.field("delay_ms"),
                Some(slept.as_millis().to_string().as_str())
            );
            assert_eq!(event.field("kind"), Some("Transient"));
            assert!(!event.holds("FAKE-SECRET-123"), "{event:?}");
        }
    }

    #[test]
    fn a_loop_the_budget_ended_is_one_more_event() {
        let clock = ManualClock::new(SystemTime::UNIX_EPOCH);
        let p = RetryPolicy {
            max_attempts: 10,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(1),
        };
        // A budget of exactly retry 0's delay: retry 0 fits, retry 1 (a delay above zero) does not.
        let jitter = Jitter::new(3);
        let first = p.delay(0, jitter.next_u64());
        let second = p.delay(1, jitter.next_u64());
        assert!(!second.is_zero(), "{second:?}");
        let budget = deadline(&clock, Some(first));
        let (err, events) = crate::traced::capture::capture(|| {
            p.run_within(&clock, &Jitter::new(3), budget, || -> Result<()> {
                Err(transient_with_secret())
            })
            .unwrap_err()
        });
        assert_eq!(err.kind(), ErrorKind::Transient);
        assert_eq!(events.len(), 2, "{events:?}");
        let spent = &events[1];
        assert_eq!(spent.target, "persia_storage::retry");
        assert_eq!(spent.level, tracing::Level::DEBUG);
        assert_eq!(spent.field("message"), Some("storage request budget spent"));
        assert_eq!(spent.field("op"), Some("get_range"));
        assert_eq!(spent.field("key"), Some("segments/c/1.seg"));
        assert_eq!(spent.field("retries"), Some("1"));
        assert_eq!(spent.field("kind"), Some("Transient"));
        for event in &events {
            assert!(!event.holds("FAKE-SECRET-123"), "{event:?}");
        }
    }

    #[test]
    fn jitter_is_shared_across_threads_without_repeats() {
        let jitter = Jitter::new(9);
        let mut all: Vec<u64> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..4)
                .map(|_| s.spawn(|| (0..100).map(|_| jitter.next_u64()).collect::<Vec<_>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect()
        });
        let sequential = Jitter::new(9);
        let mut expected: Vec<u64> = (0..400).map(|_| sequential.next_u64()).collect();
        all.sort_unstable();
        expected.sort_unstable();
        assert_eq!(all, expected);
    }
}
