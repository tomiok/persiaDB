//! How a search over a collection runs (SPEC §7.3, ROADMAP 7.6): its views as tasks on a thread pool, the pruning
//! thresholds they share, and when it stops.
//!
//! Each view keeps its own best hits; they merge in view order, so the hits do not depend on which task finished
//! first. A view that keeps `k` hits publishes the worst one's score `t`. Another view may skip a document scoring at
//! most `t` when it is a later view (the published hits win its ties, SPEC §7.3), and only one scoring below `t`
//! when it is an earlier one (its tie would win). Once the views finished are a prefix of the view order, the `k`-th
//! best score of all their hits merged is shared too, and every view still running may skip at most that (ROADMAP
//! 7.6.4): on the calling thread each view starts from every earlier hit. Pruning never changes the hits, so neither
//! does the timing.

use core::ops::Bound;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::clock::{Clock, SystemClock};
use super::views::{CollectionViews, each_view_term};
use crate::document::Document;
use crate::schema::FieldId;
use crate::search::request::RequestError;
use crate::search::{
    EachTerm, Expansion, Hit, Interrupt, Interruptible, Interrupts, Pruning, Steps, TermSource,
    Watch,
};
use crate::segment::ReadError;
use crate::view::SegmentView;

/// Where the views of a search run.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum Threads {
    /// On the calling thread, one view after another.
    Current,
    /// On the engine's shared pool: `SHARED_POOL_THREADS` threads (4, or the machine's parallelism when that is
    /// less), started on first use and shared by every search of the process that chooses this (SPEC §7.3,
    /// ROADMAP 15.2.23: measured on the 200k tier, four threads read the best p99 and a p50 within range of the
    /// best, at under half the CPU per query and a quarter of the context switches of one thread per logical CPU,
    /// which rayon's global pool has; `docs/perf/2026-11-30-pool.md`). Until that leaf this was rayon's global
    /// pool; a caller that wants another size builds a [`SearchPool`] and picks [`Threads::Pool`]. A search whose
    /// estimated work ([`SearchPlan::estimated_work`](crate::search::SearchPlan::estimated_work)) is below the
    /// engine's threshold (`CALLING_THREAD_WORK`, 2 000 postings today) runs on the calling thread instead, as
    /// [`Threads::Current`] would (SPEC §7.3, ROADMAP 15.2.10): dispatching a view per task costs more than such a
    /// search does, and the hits are the same either way. [`Threads::Current`] and [`Threads::Pool`] are never
    /// redirected. Should the shared pool's threads fail to start (the operating system refused them), every
    /// search that chooses it runs on the calling thread.
    #[default]
    Global,
    /// On this pool.
    Pool(SearchPool),
}

/// Below this many postings of estimated work ([`SearchPlan::estimated_work`](crate::search::SearchPlan::estimated_work)),
/// a search on [`Threads::Global`] runs on the calling thread (SPEC §7.3, ROADMAP 15.2.10). Re-fitted on
/// `search_fixed_cost_fit` (`crates/persia-engine/benches/search.rs`: one term over 50 000 documents in 13
/// segments, the execution alone, calling thread against the shared pool of 4 with the first view on the calling
/// thread, the threshold disabled for the fit, 2026-11-30, AMD Ryzen 5 3600; ROADMAP 15.2.22,
/// `docs/perf/2026-11-30-calling-thread.md`): at `df` 27 the pool costs 58 µs against 28 on the calling thread,
/// at 731 71 against 59, at 974 73 against 59, at 1 417 75 against 70, at 2 391 84 against 89, at 4 603 95
/// against 136; the lines cross near 1 950 postings (about 24 ns per posting on the calling thread against about
/// 30 µs of dispatch and 8 ns per posting on the pool). The first fit, before 15.2.19's block scoring and
/// 15.2.23's pool, read 59 ns per posting against 60 µs of dispatch and crossed near 1 560. Not a knob: it is
/// what this fit says, and a caller that knows better picks [`Threads::Current`] or its own pool.
pub(crate) const CALLING_THREAD_WORK: u64 = 2_000;

/// The threads of the shared pool of [`Threads::Global`], at most (fewer on a machine with less parallelism): fitted
/// on the harness's 200k `term` and `and` rows (ROADMAP 15.2.23, `docs/perf/2026-11-30-pool.md`, AMD Ryzen 5 3600,
/// 6 cores and 12 threads): against rayon's global pool of 12, the same rows read a lower p50 and p99 with 4
/// threads, at 0.33 ms of CPU per `term` query against 0.74 and 4 context switches against 17, and 6 or 12 threads
/// bought nothing a single query could use (a query has as many views as segments, 6 there, and the calling
/// thread's own work is a third of its latency). Not a knob: a caller that knows its load builds a [`SearchPool`].
pub(crate) const SHARED_POOL_THREADS: usize = 4;

/// The shared pool, started on first use; `Err` when the operating system refused its threads, and every search
/// that chooses [`Threads::Global`] then runs on the calling thread (no panic in a library on an OS failure).
static SHARED_POOL: LazyLock<Result<rayon::ThreadPool, PoolError>> = LazyLock::new(|| {
    let threads = std::thread::available_parallelism()
        .map_or(SHARED_POOL_THREADS, |n| n.get().min(SHARED_POOL_THREADS));
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("persia-search-{i}"))
        .build()
        .map_err(|e| PoolError(e.to_string()))
});

/// The shared pool of [`Threads::Global`], if its threads started.
pub(crate) fn shared_pool() -> Option<&'static rayon::ThreadPool> {
    SHARED_POOL.as_ref().ok()
}

/// A thread pool searches run on ([`Threads::Pool`]). Clones share the threads.
#[derive(Debug, Clone)]
pub struct SearchPool(Arc<rayon::ThreadPool>);

/// The threads of a [`SearchPool`] could not be started.
#[derive(Debug, thiserror::Error)]
#[error("cannot start the search threads: {0}")]
pub struct PoolError(String);

impl SearchPool {
    /// A pool of `threads` threads.
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    /// use persia_engine::db::{Execution, SearchPool, Threads};
    ///
    /// let pool = SearchPool::new(NonZeroUsize::new(2).ok_or("zero")?)?;
    /// assert_eq!(pool.threads(), 2);
    /// // Clones share the threads: one pool for every search.
    /// let exec = Execution::default().threads(Threads::Pool(pool.clone()));
    /// # let _ = exec;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// The operating system did not start the threads.
    pub fn new(threads: NonZeroUsize) -> Result<Self, PoolError> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.get())
            .thread_name(|i| format!("persia-search-{i}"))
            .build()
            .map_err(|e| PoolError(e.to_string()))?;
        Ok(Self(Arc::new(pool)))
    }

    /// Its threads.
    pub fn threads(&self) -> usize {
        self.0.current_num_threads()
    }
}

/// Stops the searches it is given to once [`Self::cancel`] is called (ROADMAP 7.6.2). Clones share the state, so one
/// thread can cancel a search another runs.
///
/// ```
/// use persia_engine::db::CancelToken;
///
/// let token = CancelToken::new();
/// let other = token.clone();
/// std::thread::spawn(move || other.cancel()).join().map_err(|_| "panicked")?;
/// assert!(token.is_cancelled());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A token not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels every search given this token or a clone: each stops with [`Interrupt::Cancelled`] within 256
    /// matches of a view, or 1024 steps of the readers of one (postings, terms, columns; ROADMAP 7.6.3).
    pub fn cancel(&self) {
        // Relaxed: nothing is published through the flag, a search only has to see it soon.
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// How a search over a collection runs: pruning, threads, a deadline, a cancellation token, and the clock of the relaxation
/// budget (SPEC §7.3, §7.6, ROADMAP 7.6, 8.1.4). The default prunes with [`Pruning::default`] on [`Threads::Global`], with
/// neither a deadline nor a token, and reads the budget on the system clock.
///
/// ```
/// use std::sync::Arc;
/// use std::time::Duration;
/// use persia_engine::db::{CancelToken, Clock, Execution, ManualClock, Threads};
/// use persia_engine::search::Pruning;
///
/// let clock = Arc::new(ManualClock::new(0));
/// let at = clock.now() + Duration::from_millis(50);
/// let token = CancelToken::new();
/// let exec = Execution::new(Pruning::default())
///     .threads(Threads::Current)
///     .deadline(clock, at)
///     .cancel(token.clone());
/// assert!(!token.is_cancelled());
/// # let _ = exec;
/// ```
#[derive(Debug, Clone, Default)]
pub struct Execution {
    pub(super) pruning: Pruning,
    pub(super) threads: Threads,
    deadline: Option<(Arc<dyn Clock>, Instant)>,
    /// The end of a request's `timeout` (SPEC §7.1.4), on [`Self::relax_clock`] from when the request started to run:
    /// read as a deadline, beside [`Self::deadline`]'s ([`Self::with_timeout`]).
    timeout: Option<(Arc<dyn Clock>, Instant)>,
    cancel: Option<CancelToken>,
    /// What the relaxation budget reads (SPEC §7.6); [`SystemClock`] when `None`.
    clock: Option<Arc<dyn Clock>>,
    /// The end of a relaxation step's budget: read as a deadline, set only on the steps after L0.
    budget: Option<(Arc<dyn Clock>, Instant)>,
    /// The most bytes of JSON the page's documents may take ([`Self::page_bytes`]).
    page_bytes: Option<usize>,
    /// Runs the views on the calling thread, the last first, so later views publish before earlier ones search.
    #[cfg(test)]
    pub(super) last_first: bool,
    /// Records the thread each view ran on, for the tests of where a search runs (ROADMAP 15.2.10).
    #[cfg(test)]
    pub(super) ran_on: Option<Arc<Mutex<Vec<std::thread::ThreadId>>>>,
}

/// What the documents of one page take of [`Execution::page_bytes`], over every step of a relaxed search.
#[derive(Debug)]
pub(super) struct PageRoom {
    max: Option<usize>,
    taken: usize,
}

impl PageRoom {
    /// Takes the room of `document`.
    pub(super) fn take(&mut self, document: &Document) -> Result<(), RequestError> {
        let Some(max) = self.max else {
            return Ok(());
        };
        self.taken = self.taken.saturating_add(document.least_json_len());
        if self.taken > max {
            return Err(RequestError::PageTooLong { max });
        }
        Ok(())
    }
}

impl Execution {
    /// Pruning with `pruning`, on [`Threads::Global`], with neither a deadline nor a token.
    pub fn new(pruning: Pruning) -> Self {
        Self {
            pruning,
            ..Self::default()
        }
    }

    /// Runs the views on `threads`.
    #[must_use]
    pub fn threads(mut self, threads: Threads) -> Self {
        self.threads = threads;
        self
    }

    /// Stops the search with [`Interrupt::DeadlineExceeded`] once `clock` reads `at` or later. The clock is read
    /// before each view, every 256 matches of one, and every 1024 steps of its readers together (postings, terms,
    /// columns, a scan for live documents; SPEC §7.3).
    #[must_use]
    pub fn deadline(mut self, clock: Arc<dyn Clock>, at: Instant) -> Self {
        self.deadline = Some((clock, at));
        self
    }

    /// Stops the search with [`Interrupt::Cancelled`] once `token` is cancelled.
    #[must_use]
    pub fn cancel(mut self, token: CancelToken) -> Self {
        self.cancel = Some(token);
        self
    }

    /// Reads the relaxation cascade's time budget (`budget_ms`, SPEC §7.6) on `clock`: a test's
    /// [`super::ManualClock`], or the database's own clock. Without one, the budget reads [`Self::deadline`]'s clock,
    /// or else [`SystemClock`]. A request's `timeout` (SPEC §7.1.4) is read on the same clock.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use persia_engine::db::{Execution, ManualClock};
    ///
    /// // A test moves the clock itself, so no search reads the wall clock.
    /// let clock = Arc::new(ManualClock::new(0));
    /// let exec = Execution::default().budget_clock(clock);
    /// # let _ = exec;
    /// ```
    #[must_use]
    pub fn budget_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Stops the search with [`RequestError::PageTooLong`] once the documents of its page are known to take more than
    /// `max` bytes as JSON, while they are read: the document that passes the bound is the last one in memory (ROADMAP
    /// 13.0.35). For a caller that writes the page as one text of at most `max` bytes: the bound is on the documents
    /// alone, from their values, so a page that passes it can still be longer as text, and the writer has the last word.
    ///
    /// ```
    /// use persia_engine::db::Execution;
    ///
    /// let exec = Execution::default().page_bytes(1 << 20);
    /// # let _ = exec;
    /// ```
    #[must_use]
    pub fn page_bytes(mut self, max: usize) -> Self {
        self.page_bytes = Some(max);
        self
    }

    /// The room of a page under [`Self::page_bytes`].
    pub(super) fn page_room(&self) -> PageRoom {
        PageRoom {
            max: self.page_bytes,
            taken: 0,
        }
    }

    /// The clock the relaxation budget and a request's timeout read: [`Self::budget_clock`]'s, else the deadline's,
    /// else the system's.
    pub(super) fn relax_clock(&self) -> Arc<dyn Clock> {
        static SYSTEM: LazyLock<Arc<dyn Clock>> = LazyLock::new(|| Arc::new(SystemClock));
        self.clock
            .as_ref()
            .or(self.deadline.as_ref().map(|(clock, _)| clock))
            .unwrap_or(&SYSTEM)
            .clone()
    }

    /// This execution, also stopping with [`Interrupt::DeadlineExceeded`] once [`Self::relax_clock`] reads `end`:
    /// how a relaxation step after L0 keeps to the cascade's budget. Whether the budget or this execution's own
    /// deadline stopped it is told by [`Self::interrupt`] of this execution, which reads no budget.
    pub(super) fn within_budget(&self, end: Instant) -> Self {
        Self {
            budget: Some((self.relax_clock(), end)),
            ..self.clone()
        }
    }

    /// This execution, also stopping with [`Interrupt::DeadlineExceeded`] once [`Self::relax_clock`] reads `timeout`
    /// after now (a request's `timeout`, SPEC §7.1.4): the clock is read once here, when the request starts to run.
    /// [`Self::deadline`], if any, still applies: the first of the two to pass stops the search. An end the clock
    /// cannot represent (a timeout of centuries) is no end: it would never pass.
    pub(crate) fn with_timeout(&self, timeout: Duration) -> Self {
        let clock = self.relax_clock();
        let end = clock.now().checked_add(timeout);
        Self {
            timeout: end.map(|at| (clock, at)),
            ..self.clone()
        }
    }

    /// The interrupt in force, if any: a cancellation first, then the deadline and the request's timeout, then a
    /// relaxation step's budget.
    pub(super) fn interrupt(&self) -> Result<(), Interrupt> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(Interrupt::Cancelled);
        }
        if let Some((clock, at)) = &self.deadline
            && clock.now() >= *at
        {
            return Err(Interrupt::DeadlineExceeded);
        }
        if let Some((clock, at)) = &self.timeout
            && clock.now() >= *at
        {
            return Err(Interrupt::DeadlineExceeded);
        }
        if let Some((clock, end)) = &self.budget
            && clock.now() >= *end
        {
            return Err(Interrupt::DeadlineExceeded);
        }
        Ok(())
    }

    /// The terms of `views` for [`crate::search::SearchPlan::with_terms`], walked under this execution's deadline
    /// and token (ROADMAP 7.6.3): planning a `prefix` or `fuzzy` then stops with
    /// [`crate::search::SearchError::Interrupted`] too.
    ///
    /// ```
    /// use persia_engine::db::{CancelToken, Database, DatabaseOptions, Execution};
    /// use persia_engine::query::{PrefixQuery, Query};
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
    /// use persia_engine::search::{Interrupt, SearchError, SearchPlan};
    /// use persia_storage::container::sim::SimFile;
    ///
    /// let schema = SchemaBuilder::new("c").field("tag", FieldKind::Keyword(KeywordOptions::default())).build()?;
    /// let tag = schema.field("tag").map(|f| f.id()).ok_or("no field")?;
    /// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
    /// db.create_collection(schema)?;
    /// let snapshot = db.snapshot();
    /// let c = snapshot.collection("c").ok_or("no collection")?;
    /// let memtable = c.memtable();
    /// let views = c.views(&memtable)?;
    /// let token = CancelToken::new();
    /// token.cancel();
    /// let exec = Execution::default().cancel(token);
    /// let query = Query::Prefix(PrefixQuery { field: tag, prefix: "a".into(), max_expansions: 50 });
    /// let planned = SearchPlan::with_terms(&query, c.schema(), &c.search_statistics(&memtable), &exec.terms(&views));
    /// assert!(matches!(planned, Err(SearchError::Interrupted(Interrupt::Cancelled))));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn terms<'a>(&'a self, views: &'a CollectionViews<'a>) -> ExecTerms<'a> {
        ExecTerms { exec: self, views }
    }

    /// Runs `task` for each of `views` (view indices, ascending), on [`Self::threads`], and returns their results in
    /// that order, or the error of the first view in that order that fails. Whether a view fails can depend on the
    /// timing (a pruned view does not read the blocks a threshold from another view skips, SPEC §7.3); hits returned
    /// without an error do not. On the calling thread (always for a single view, and on [`Threads::Global`] when
    /// `work`, the search's estimated postings, is below `CALLING_THREAD_WORK`) no view starts after one fails.
    pub(super) fn run<T: Send, E: Send>(
        &self,
        views: &[usize],
        work: Option<u64>,
        task: impl Fn(usize) -> Result<T, E> + Sync + Send,
    ) -> Result<Vec<T>, E> {
        use rayon::prelude::*;
        #[cfg(test)]
        let task = |index| {
            if let Some(seen) = &self.ran_on {
                seen.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(std::thread::current().id());
            }
            task(index)
        };
        #[cfg(test)]
        if self.last_first {
            let mut found = views
                .iter()
                .rev()
                .copied()
                .map(task)
                .collect::<Result<Vec<T>, E>>()?;
            found.reverse();
            return Ok(found);
        }
        // Only the shared pool is redirected: a caller that chose its thread or its pool keeps it (SPEC §7.3).
        let cheap = matches!(self.threads, Threads::Global)
            && work.is_some_and(|postings| postings < CALLING_THREAD_WORK);
        let all: Vec<Result<T, E>> = match &self.threads {
            _ if views.len() <= 1 || cheap => return views.iter().copied().map(task).collect(),
            Threads::Current => return views.iter().copied().map(task).collect(),
            Threads::Global => match shared_pool() {
                // The calling thread takes the first view itself while the pool runs the rest (ROADMAP 15.2.22):
                // it is not a worker, so it would otherwise park on rayon's latch until the last view finished,
                // one wake-up pair and one worker per query for nothing. `in_place_scope` runs its body here, not
                // on the pool, and waits for what it spawned; the rest of the views are one job on the pool, split
                // among its workers by `par_iter` from the worker that takes it. The results keep view order, so
                // the hits are the same as when every view ran on the pool (a shared threshold depends on which
                // views finished, never on which thread ran them).
                Some(pool) => {
                    // Not reached with fewer than two views (returned above); kept total rather than indexed.
                    let Some((&first, rest)) = views.split_first() else {
                        return Ok(Vec::new());
                    };
                    let mut others: Vec<Result<T, E>> = Vec::new();
                    let mine = pool.in_place_scope(|scope| {
                        scope.spawn(|_| others = rest.par_iter().copied().map(&task).collect());
                        task(first)
                    });
                    let mut all = Vec::with_capacity(views.len());
                    all.push(mine);
                    all.append(&mut others);
                    all
                }
                // The operating system refused the pool's threads: the calling thread it is.
                None => return views.iter().copied().map(task).collect(),
            },
            Threads::Pool(pool) => pool
                .0
                .install(|| views.par_iter().copied().map(task).collect()),
        };
        all.into_iter().collect()
    }
}

impl Interrupts for Execution {
    fn check(&self) -> Result<(), Interrupt> {
        self.interrupt()
    }
}

/// The terms of a collection's views, walked under an [`Execution`]'s interrupts ([`Execution::terms`]).
#[derive(Debug, Clone, Copy)]
pub struct ExecTerms<'a> {
    exec: &'a Execution,
    views: &'a CollectionViews<'a>,
}

impl TermSource for ExecTerms<'_> {
    fn each_term(
        &self,
        field: FieldId,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        expansion: &Expansion,
        each: &mut EachTerm<'_>,
    ) -> Result<(), ReadError> {
        // Read once first: a walk shorter than one look stops too.
        self.exec.interrupt().map_err(ReadError::Interrupted)?;
        // One count over every view: many views of few terms each still look. Merged as `CollectionViews` merges.
        let steps = Steps::new(self.exec);
        let segments: Vec<SegmentView<'_>> = self.views.segments().collect();
        let memtable = Interruptible::new(self.views.memtable(), &steps);
        let watched: Vec<_> = segments
            .iter()
            .map(|s| Interruptible::new(s, &steps))
            .collect();
        each_view_term(&memtable, &watched, field, (lower, upper), expansion, each)
    }
}

/// The thresholds the views of a search share. Each view's own: the worst score it keeps once it keeps `k`. And
/// one merged over the views finished so far when they are a prefix of the view order (ROADMAP 7.6.4): the `k`-th
/// best score of all their hits together, which a later view may skip at most (those hits win its ties; a sort led by
/// the score with further keys skips only below it, `top_sorted` passing the next float down, ROADMAP 7.4.11). On the
/// calling thread the views finish in order, so each starts from every earlier hit, as one sequential search would.
///
/// A score is stored as `bits + 1` of its (non-negative) `f64`, 0 before one is: the bits of non-negative floats
/// order as the floats do, so `fetch_max` keeps the highest.
#[derive(Debug)]
pub(super) struct Thresholds {
    views: Vec<AtomicU64>,
    merged: AtomicU64,
    finished: Mutex<Finished>,
}

/// The views finished so far and the best scores of the prefix of them.
#[derive(Debug)]
struct Finished {
    k: usize,
    /// Per view, its kept scores once it finished (none for a view that does not run).
    scores: Vec<Option<Vec<f64>>>,
    /// Views `0..prefix` have finished.
    prefix: usize,
    /// The best `k` scores of views `0..prefix`, descending.
    best: Vec<f64>,
}

impl Thresholds {
    /// The thresholds of `views` views, of which `run` (ascending) run, each keeping at most `k` hits.
    pub(super) fn new(views: usize, run: &[usize], k: usize) -> Self {
        let mut scores = vec![Some(Vec::new()); views];
        for &view in run {
            if let Some(slot) = scores.get_mut(view) {
                *slot = None;
            }
        }
        let mut finished = Finished {
            k,
            scores,
            prefix: 0,
            best: Vec::new(),
        };
        let merged = AtomicU64::new(0);
        finished.extend(&merged);
        Self {
            views: (0..views).map(|_| AtomicU64::new(0)).collect(),
            merged,
            finished: Mutex::new(finished),
        }
    }

    /// The watch of view `view`.
    pub(super) fn watch<'a>(&'a self, exec: &'a Execution, view: usize) -> ViewWatch<'a> {
        ViewWatch {
            exec,
            thresholds: self,
            view,
        }
    }

    fn get(slot: &AtomicU64) -> Option<f64> {
        slot.load(Ordering::Relaxed)
            .checked_sub(1)
            .map(f64::from_bits)
    }
}

impl Finished {
    /// Takes in the views finished right after the prefix, and publishes the prefix's `k`-th best score to `merged`.
    fn extend(&mut self, merged: &AtomicU64) {
        let start = self.prefix;
        while let Some(Some(scores)) = self.scores.get_mut(self.prefix) {
            let scores = core::mem::take(scores);
            self.best.extend(scores);
            self.prefix += 1;
        }
        if self.prefix == start {
            return;
        }
        self.best.sort_by(|a, b| b.total_cmp(a));
        self.best.truncate(self.k);
        if self.k > 0
            && self.best.len() == self.k
            && let Some(&t) = self.best.last()
        {
            store_max(merged, t);
        }
    }
}

/// Raises `slot` to `score`. Scores are at least 0; a NaN or a negative one is not stored (it would order wrongly as
/// bits).
fn store_max(slot: &AtomicU64, score: f64) {
    let score = score + 0.0;
    if score >= 0.0 {
        slot.fetch_max(score.to_bits().saturating_add(1), Ordering::Relaxed);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A view's scores are moved in whole under the lock, so a panic elsewhere cannot leave them half written.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A view's [`Watch`]: the interrupts of its [`Execution`] and the thresholds of the other views.
#[derive(Debug)]
pub(super) struct ViewWatch<'a> {
    exec: &'a Execution,
    thresholds: &'a Thresholds,
    view: usize,
}

impl Watch for ViewWatch<'_> {
    fn check(&mut self) -> Result<Option<f64>, Interrupt> {
        self.exec.interrupt()?;
        // A running view is not in the finished prefix, so it comes after it: skip at most the merged threshold.
        let mut best = Thresholds::get(&self.thresholds.merged);
        for (i, slot) in self.thresholds.views.iter().enumerate() {
            let Some(t) = Thresholds::get(slot) else {
                continue;
            };
            // An earlier view's hits win a tie with this view's: skip only below them.
            let t = match i.cmp(&self.view) {
                core::cmp::Ordering::Less => t,
                core::cmp::Ordering::Greater => t.next_down(),
                core::cmp::Ordering::Equal => continue,
            };
            best = Some(best.map_or(t, |b| b.max(t)));
        }
        Ok(best)
    }

    fn publish(&mut self, score: f64) {
        if let Some(slot) = self.thresholds.views.get(self.view) {
            store_max(slot, score);
        }
    }

    fn finish(&mut self, hits: &[Hit]) {
        let mut finished = lock(&self.thresholds.finished);
        if let Some(slot @ None) = finished.scores.get_mut(self.view) {
            *slot = Some(hits.iter().map(|h| h.score).collect());
            finished.extend(&self.thresholds.merged);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(scores: &[f64]) -> Vec<Hit> {
        (0..)
            .zip(scores)
            .map(|(docid, &score)| Hit { docid, score })
            .collect()
    }

    /// The thread each of three views ran on.
    fn threads_of(exec: &Execution, work: Option<u64>) -> Vec<std::thread::ThreadId> {
        exec.run(&[0, 1, 2], work, |_| {
            Ok::<_, core::convert::Infallible>(std::thread::current().id())
        })
        .unwrap_or_default()
    }

    /// SPEC §7.3, ROADMAP 15.2.10: under the shared pool, a search whose estimated work is below the threshold runs
    /// on the calling thread; at or above it, or with no estimate, its views are dispatched to the pool, whose
    /// threads the caller is never one of (the engine's own pool since ROADMAP 15.2.23; before, rayon's global
    /// pool could run a dispatched job on a calling thread that was one of its workers), as on an own pool.
    #[test]
    fn cheap_work_runs_on_the_calling_thread_under_the_global_pool() {
        let caller = std::thread::current().id();
        let exec = Execution::default();
        assert!(matches!(exec.threads, Threads::Global));
        let cheap = threads_of(&exec, Some(CALLING_THREAD_WORK - 1));
        assert_eq!(cheap, vec![caller; 3]);
        // Dispatched under the shared pool, the first view runs on the calling thread and the rest on the pool's
        // threads (ROADMAP 15.2.22); on an own pool every view runs on the pool.
        for work in [Some(CALLING_THREAD_WORK), None] {
            let ran = threads_of(&exec, work);
            assert_eq!(ran.len(), 3, "{work:?}");
            assert_eq!(ran[0], caller, "{work:?}: {ran:?}");
            assert!(ran[1..].iter().all(|t| *t != caller), "{work:?}: {ran:?}");
        }
        let pool = SearchPool::new(NonZeroUsize::new(2).unwrap()).unwrap();
        let own = Execution::default().threads(Threads::Pool(pool));
        for work in [Some(CALLING_THREAD_WORK), None] {
            let ran = threads_of(&own, work);
            assert_eq!(ran.len(), 3, "{work:?}");
            assert!(ran.iter().all(|t| *t != caller), "{work:?}: {ran:?}");
        }
    }

    /// A failing view's error is the one returned, in view order, whether it ran on the calling thread (view 0 under
    /// the shared pool, ROADMAP 15.2.22) or on the pool, and whatever the threads: the first failing view in order
    /// wins when two fail.
    #[test]
    fn the_first_failing_view_in_order_gives_the_error_wherever_it_ran() {
        let pool = SearchPool::new(NonZeroUsize::new(2).unwrap()).unwrap();
        for threads in [Threads::Current, Threads::Global, Threads::Pool(pool)] {
            let exec = Execution::default().threads(threads.clone());
            for work in [
                Some(CALLING_THREAD_WORK - 1),
                Some(CALLING_THREAD_WORK),
                None,
            ] {
                let fails_at = |bad: &'static [usize]| {
                    exec.run(&[0, 1, 2, 3], work, |i| {
                        if bad.contains(&i) { Err(i) } else { Ok(i) }
                    })
                };
                assert_eq!(fails_at(&[0]), Err(0), "{threads:?} {work:?}");
                assert_eq!(fails_at(&[2]), Err(2), "{threads:?} {work:?}");
                assert_eq!(fails_at(&[3, 1]), Err(1), "{threads:?} {work:?}");
                assert_eq!(fails_at(&[]), Ok(vec![0, 1, 2, 3]), "{threads:?} {work:?}");
            }
        }
    }

    /// ROADMAP 15.2.23: the shared pool has `SHARED_POOL_THREADS` threads (the machine's parallelism when that is
    /// less), named after the engine, and a dispatched search's views run on them and nowhere else.
    #[test]
    fn the_shared_pool_has_four_threads_named_after_the_engine() {
        let pool = shared_pool().expect("the shared pool's threads start");
        let expected = std::thread::available_parallelism()
            .map_or(SHARED_POOL_THREADS, |n| n.get().min(SHARED_POOL_THREADS));
        assert_eq!(SHARED_POOL_THREADS, 4);
        assert_eq!(pool.current_num_threads(), expected);
        let names = Mutex::new(Vec::new());
        Execution::default()
            .run(&[0, 1, 2, 3, 4, 5], None, |_| {
                let name = std::thread::current().name().map(str::to_owned);
                lock(&names).push(name);
                Ok::<_, core::convert::Infallible>(())
            })
            .unwrap();
        let names = lock(&names).clone();
        assert_eq!(names.len(), 6);
        // The first view ran here (ROADMAP 15.2.22), the other five on the pool's threads.
        let mine = std::thread::current().name().map(str::to_owned);
        assert_eq!(names.iter().filter(|n| *n == &mine).count(), 1, "{names:?}");
        for name in names.into_iter().filter(|n| *n != mine) {
            let name = name.expect("a pool thread is named");
            let index: usize = name
                .strip_prefix("persia-search-")
                .unwrap_or_else(|| panic!("{name}"))
                .parse()
                .unwrap();
            assert!(index < expected, "{name}");
        }
    }

    /// The glue (ROADMAP 15.2.10): a search over two segments passes its plan's estimate to the dispatch, so a
    /// term in two documents runs both views on the calling thread and a term in 1 600 documents has them
    /// dispatched. Both searches return the same hits either way; this checks only where the views ran.
    #[test]
    fn a_cheap_search_runs_its_views_on_the_calling_thread_and_a_long_one_on_the_pool() {
        use crate::db::{Database, DatabaseOptions, SearchRequest};
        use crate::document::{Document, Value};
        use crate::query::{Query, TermQuery};
        use crate::schema::{FieldKind, SchemaBuilder, TextOptions};
        use crate::search::{Projection, SearchPlan};
        use crate::wal::Durability;
        use persia_storage::container::sim::SimFile;

        let schema = SchemaBuilder::new("c")
            .field("body", FieldKind::Text(TextOptions::default()))
            .build()
            .unwrap();
        let body = schema.field("body").unwrap().id();
        let mut db =
            Database::create_on(SimFile::new(), [3; 16], DatabaseOptions::default()).unwrap();
        db.create_collection(schema).unwrap();
        // Two segments of 1 100 documents: `common` in every one (df 2 200, above the threshold), `rare` in two.
        for segment in 0..2 {
            for i in 0..1_100 {
                let text = if i == 0 { "common rare" } else { "common" };
                let doc =
                    Document::new(format!("d{segment}-{i}")).with(body, Value::String(text.into()));
                db.put("c", &doc, Durability::Buffered).unwrap();
            }
            db.commit().unwrap();
        }
        let snapshot = db.snapshot();
        let coll = snapshot.collection("c").unwrap();
        assert_eq!(coll.segments().len(), 2);
        let memtable = coll.memtable();
        let views = coll.views(&memtable).unwrap();
        let stats = coll.search_statistics(&memtable);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let request = SearchRequest {
            limit: 10,
            projection: Projection::None,
            ..SearchRequest::default()
        };
        let caller = std::thread::current().id();
        let pool = SearchPool::new(NonZeroUsize::new(2).unwrap()).unwrap();
        // `rare` under the shared pool runs on the caller. `common` is dispatched: under the shared pool the
        // calling thread takes the first view and the pool's threads the other (ROADMAP 15.2.22, 15.2.23); on an
        // own pool, which the caller is never a worker of, every view runs on the pool.
        let cases = [
            ("rare", Threads::Global, 2),
            ("common", Threads::Global, 1),
            ("common", Threads::Pool(pool), 0),
        ];
        for (term, threads, on_caller) in cases {
            lock(&seen).clear();
            let exec = Execution {
                ran_on: Some(Arc::clone(&seen)),
                ..Execution::default().threads(threads)
            };
            let query = Query::Term(TermQuery {
                field: body,
                term: term.into(),
            });
            let plan =
                SearchPlan::with_terms(&query, coll.schema(), &stats, &exec.terms(&views)).unwrap();
            let hits = views.search_with(&plan, &request, &exec).unwrap().hits;
            assert_eq!(hits.len(), if term == "rare" { 2 } else { 10 });
            let ran = lock(&seen).clone();
            assert_eq!(ran.len(), 2, "{term}: one task per segment");
            assert_eq!(
                ran.iter().filter(|t| **t == caller).count(),
                on_caller,
                "{term} ran on {ran:?}, caller {caller:?}"
            );
        }
    }

    /// The caller's own choice is never redirected: `Current` stays on the calling thread however much work, a
    /// pool of its own runs even a cheap search.
    #[test]
    fn current_and_an_own_pool_are_never_redirected() {
        let caller = std::thread::current().id();
        let current = Execution::default().threads(Threads::Current);
        assert_eq!(threads_of(&current, Some(u64::MAX)), vec![caller; 3]);
        assert_eq!(threads_of(&current, None), vec![caller; 3]);
        let pool = SearchPool::new(NonZeroUsize::new(2).unwrap()).unwrap();
        let own = Execution::default().threads(Threads::Pool(pool));
        let on_pool = threads_of(&own, Some(0));
        assert!(on_pool.iter().all(|t| *t != caller), "{on_pool:?}");
    }

    #[test]
    fn the_finished_prefix_merges_its_hits() {
        let exec = Execution::default();
        // Views 0 to 3, k = 2; view 2 has no document and does not run.
        let thresholds = Thresholds::new(4, &[0, 1, 3], 2);
        // View 1 finishes first: not a prefix yet, so nothing is merged.
        thresholds.watch(&exec, 1).finish(&hits(&[4.0, 3.0]));
        assert_eq!(thresholds.watch(&exec, 3).check(), Ok(None));
        // View 0 finishes: views 0 to 2 are the prefix; their 2nd best score of all is 4.0, above either view's.
        thresholds.watch(&exec, 0).finish(&hits(&[5.0, 1.0]));
        assert_eq!(thresholds.watch(&exec, 3).check(), Ok(Some(4.0)));
        // A view's own published threshold still counts where it is higher.
        thresholds.watch(&exec, 0).publish(4.5);
        assert_eq!(thresholds.watch(&exec, 3).check(), Ok(Some(4.5)));
    }

    #[test]
    fn a_prefix_with_fewer_than_k_hits_merges_nothing() {
        let exec = Execution::default();
        let thresholds = Thresholds::new(3, &[0, 1, 2], 3);
        thresholds.watch(&exec, 0).finish(&hits(&[5.0]));
        thresholds.watch(&exec, 1).finish(&hits(&[4.0]));
        assert_eq!(thresholds.watch(&exec, 2).check(), Ok(None));
        // A second finish of a view is ignored.
        thresholds.watch(&exec, 1).finish(&hits(&[9.0, 9.0, 9.0]));
        assert_eq!(thresholds.watch(&exec, 2).check(), Ok(None));
    }

    #[test]
    fn views_that_do_not_run_are_finished_from_the_start() {
        let exec = Execution::default();
        let thresholds = Thresholds::new(3, &[1], 1);
        assert_eq!(thresholds.watch(&exec, 1).check(), Ok(None));
        thresholds.watch(&exec, 1).finish(&hits(&[2.0]));
        // Views 0 to 2 are all finished.
        assert_eq!(lock(&thresholds.finished).prefix, 3);
    }

    #[test]
    fn a_view_skips_at_most_an_earlier_views_threshold_and_below_a_later_ones() {
        let exec = Execution::default();
        let thresholds = Thresholds::new(3, &[0, 1, 2], 1);
        thresholds.watch(&exec, 0).publish(2.0);
        thresholds.watch(&exec, 2).publish(5.0);
        // View 1: at most 2.0 from view 0, below 5.0 from view 2.
        assert_eq!(
            thresholds.watch(&exec, 1).check(),
            Ok(Some(5.0_f64.next_down()))
        );
        // A lower publish does not lower the threshold.
        thresholds.watch(&exec, 2).publish(1.0);
        assert_eq!(
            thresholds.watch(&exec, 1).check(),
            Ok(Some(5.0_f64.next_down()))
        );
        // View 2 skips at most view 0's; its own is not counted.
        assert_eq!(thresholds.watch(&exec, 2).check(), Ok(Some(2.0)));
        // View 0 skips only below the others.
        assert_eq!(
            thresholds.watch(&exec, 0).check(),
            Ok(Some(5.0_f64.next_down()))
        );
    }

    #[test]
    fn zero_is_a_threshold_and_nan_is_not_published() {
        let exec = Execution::default();
        let thresholds = Thresholds::new(2, &[0, 1], 1);
        assert_eq!(thresholds.watch(&exec, 1).check(), Ok(None));
        thresholds.watch(&exec, 0).publish(f64::NAN);
        thresholds.watch(&exec, 0).publish(-1.0);
        assert_eq!(thresholds.watch(&exec, 1).check(), Ok(None));
        thresholds.watch(&exec, 0).publish(-0.0);
        assert_eq!(thresholds.watch(&exec, 1).check(), Ok(Some(0.0)));
        // An earlier view skips only below 0: nothing a score can be.
        thresholds.watch(&exec, 1).publish(0.0);
        let t = thresholds.watch(&exec, 0).check().unwrap().unwrap();
        assert!(t < 0.0);
    }

    #[test]
    fn a_cancellation_wins_over_a_passed_deadline() {
        let clock = Arc::new(super::super::ManualClock::new(0));
        let token = CancelToken::new();
        let exec = Execution::default()
            .deadline(clock.clone(), clock.now())
            .cancel(token.clone());
        assert_eq!(exec.interrupt(), Err(Interrupt::DeadlineExceeded));
        token.cancel();
        assert_eq!(exec.interrupt(), Err(Interrupt::Cancelled));
    }

    #[test]
    fn the_deadline_is_read_from_the_clock() {
        let clock = Arc::new(super::super::ManualClock::new(0));
        let at = clock.now() + Duration::from_millis(5);
        let exec = Execution::default().deadline(clock.clone(), at);
        assert_eq!(exec.interrupt(), Ok(()));
        clock.advance(Duration::from_millis(4));
        assert_eq!(exec.interrupt(), Ok(()));
        clock.advance(Duration::from_millis(1));
        assert_eq!(exec.interrupt(), Err(Interrupt::DeadlineExceeded));
    }

    /// A request's timeout (SPEC §7.1.4) runs from the call, on the budget clock, beside the deadline: the first to
    /// pass stops the search, and an end the clock cannot represent never passes.
    #[test]
    fn a_timeout_runs_on_the_budget_clock_from_the_call() {
        let clock = Arc::new(super::super::ManualClock::new(0));
        let ms = Duration::from_millis;
        let exec = Execution::default().budget_clock(clock.clone());
        clock.advance(ms(10));
        // Timed from the call, not from when the clock started.
        let timed = exec.with_timeout(ms(5));
        clock.advance(ms(4));
        assert_eq!(timed.interrupt(), Ok(()));
        // Nor does it change the execution it was made from.
        clock.advance(ms(1));
        assert_eq!(timed.interrupt(), Err(Interrupt::DeadlineExceeded));
        assert_eq!(exec.interrupt(), Ok(()));
        // A timeout of 0 has passed at the first read.
        assert_eq!(
            exec.with_timeout(Duration::ZERO).interrupt(),
            Err(Interrupt::DeadlineExceeded)
        );
        // Past what an `Instant` holds: no end, and no panic.
        assert_eq!(exec.with_timeout(Duration::MAX).interrupt(), Ok(()));
        // An earlier deadline still stops it, and so does a later timeout's end before a later deadline.
        let both = exec
            .clone()
            .deadline(clock.clone(), clock.now() + ms(1))
            .with_timeout(ms(3));
        clock.advance(ms(1));
        assert_eq!(both.interrupt(), Err(Interrupt::DeadlineExceeded));
        let both = exec
            .clone()
            .deadline(clock.clone(), clock.now() + ms(9))
            .with_timeout(ms(3));
        clock.advance(ms(3));
        assert_eq!(both.interrupt(), Err(Interrupt::DeadlineExceeded));
        // A cancellation still wins.
        let token = CancelToken::new();
        token.cancel();
        let cancelled = exec.clone().cancel(token).with_timeout(Duration::ZERO);
        assert_eq!(cancelled.interrupt(), Err(Interrupt::Cancelled));
    }
}
