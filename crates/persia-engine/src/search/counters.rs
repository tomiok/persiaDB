//! Counters of what a search does, for the per-posting cost finding (ROADMAP 15.2.18): blocks decoded and skipped,
//! documents scored, heap offers, threshold updates. They exist only under `cfg(any(test, feature = "test-hooks"))`;
//! otherwise `bump` has an empty body and every counting point compiles to nothing, so the normal build pays no
//! atomic, no branch and no load for them. The counters are thread-local: a search on [`Threads::Current`](crate::db::Threads::Current)
//! counts on the thread that reads them, one on a pool counts on the pool's threads, which a reader on the calling
//! thread does not see. Not a stable API: hidden, for the tests and benches of this crate.

#[cfg(any(test, feature = "test-hooks"))]
use std::cell::Cell;

/// What one search did, since the last `reset`.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Counters {
    /// Postings blocks whose docids were decoded (`Postings::load_block`).
    pub blocks_decoded: u64,
    /// Postings blocks whose frequencies were decoded (`Postings::load_freqs`): at most one per decoded block.
    pub freq_blocks_decoded: u64,
    /// Skip entries read from the segment and validated, a run's read-ahead included (ROADMAP 15.2.38): once per
    /// postings cursor, but for an entry a run meets invalid past the one asked for, which counts again when a read
    /// reaches it.
    pub skip_entries_read: u64,
    /// Block bounds a word took (`Matcher::block_bound` of a word: one `shallow_advance` per field).
    pub bounds_taken: u64,
    /// Regions a word passed over because their bound was at most the threshold (block-max WAND): for a single
    /// term, one per block skipped without decoding it.
    pub blocks_skipped_by_bound: u64,
    /// Documents a collector scored (every document a matcher yielded).
    pub docs_scored: u64,
    /// Documents offered to the top-k heap (`TopK::push` called): every document scored in `collect`; in
    /// `collect_where`, every document `keep` accepted, and on its block path only those not below the heap's
    /// threshold (ROADMAP 15.2.34).
    pub heap_offers: u64,
    /// Documents the top-k heap kept (pushed in, or replacing the worst kept hit).
    pub heap_kept: u64,
    /// Times a collector raised the matcher's threshold (`set_min_competitive`).
    pub threshold_updates: u64,
    /// Norm lookups that left the kept norms block (`NormsCursor::get_slow`).
    pub norm_block_misses: u64,
    /// Runs of the block path whose norms came from the held norms block as a slice, one document at least
    /// (`NormReader::held_prefix`, ROADMAP 15.2.34).
    pub norm_runs_held: u64,
    /// FOR blocks of a column a reader decoded whole (`ForBuf`, past its single reads, and `ForColumn::get`'s memo;
    /// ROADMAP 15.2.15).
    pub column_blocks_decoded: u64,
    /// Column values a reader read alone from the FOR block it holds, without decoding the block (ROADMAP 15.2.15).
    pub column_values_read_alone: u64,
    /// Block-cache lookups (`BlockCache::get_item`, hits and misses; ROADMAP 15.2.40).
    pub block_cache_lookups: u64,
    /// FST checks run (`Segment::check_fst`, the structure and value walk of one `TermDict` or `IdMap`; ROADMAP
    /// 15.2.13, ADR-0072): once per FST of an opened segment, at its first use or when the segment is published.
    pub fst_checks: u64,
}

/// A counter of [`Counters`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counter {
    BlocksDecoded,
    FreqBlocksDecoded,
    SkipEntriesRead,
    BoundsTaken,
    BlocksSkippedByBound,
    DocsScored,
    HeapOffers,
    HeapKept,
    ThresholdUpdates,
    NormBlockMisses,
    NormRunsHeld,
    ColumnBlocksDecoded,
    ColumnValuesReadAlone,
    BlockCacheLookups,
    FstChecks,
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// `const`-initialized, so reading it never allocates.
    static COUNTERS: Cell<Counters> = const { Cell::new(Counters::ZERO) };
}

#[cfg(any(test, feature = "test-hooks"))]
impl Counters {
    /// Every counter at 0.
    pub const ZERO: Self = Self {
        blocks_decoded: 0,
        freq_blocks_decoded: 0,
        skip_entries_read: 0,
        bounds_taken: 0,
        blocks_skipped_by_bound: 0,
        docs_scored: 0,
        heap_offers: 0,
        heap_kept: 0,
        threshold_updates: 0,
        norm_block_misses: 0,
        norm_runs_held: 0,
        column_blocks_decoded: 0,
        column_values_read_alone: 0,
        block_cache_lookups: 0,
        fst_checks: 0,
    };

    #[cfg(any(test, feature = "test-hooks"))]
    fn bump(mut self, counter: Counter) -> Self {
        let slot = match counter {
            Counter::BlocksDecoded => &mut self.blocks_decoded,
            Counter::FreqBlocksDecoded => &mut self.freq_blocks_decoded,
            Counter::SkipEntriesRead => &mut self.skip_entries_read,
            Counter::BoundsTaken => &mut self.bounds_taken,
            Counter::BlocksSkippedByBound => &mut self.blocks_skipped_by_bound,
            Counter::DocsScored => &mut self.docs_scored,
            Counter::HeapOffers => &mut self.heap_offers,
            Counter::HeapKept => &mut self.heap_kept,
            Counter::ThresholdUpdates => &mut self.threshold_updates,
            Counter::NormBlockMisses => &mut self.norm_block_misses,
            Counter::NormRunsHeld => &mut self.norm_runs_held,
            Counter::ColumnBlocksDecoded => &mut self.column_blocks_decoded,
            Counter::ColumnValuesReadAlone => &mut self.column_values_read_alone,
            Counter::BlockCacheLookups => &mut self.block_cache_lookups,
            Counter::FstChecks => &mut self.fst_checks,
        };
        *slot = slot.saturating_add(1);
        self
    }
}

/// Adds one to `counter` on this thread; nothing at all without `test` or `test-hooks`.
#[inline]
pub(crate) fn bump(counter: Counter) {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        // `try_with`: a thread tearing down keeps no count.
        let _ignored = COUNTERS.try_with(|c| c.set(c.get().bump(counter)));
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    {
        let _ = counter;
    }
}

/// This thread's counters since the last `reset`.
#[cfg(any(test, feature = "test-hooks"))]
#[must_use]
pub fn snapshot() -> Counters {
    COUNTERS.with(Cell::get)
}

/// Zeroes this thread's counters.
#[cfg(any(test, feature = "test-hooks"))]
pub fn reset() {
    COUNTERS.with(|c| c.set(Counters::ZERO));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_count_on_their_thread_and_reset() {
        reset();
        bump(Counter::DocsScored);
        bump(Counter::DocsScored);
        bump(Counter::BlocksDecoded);
        let seen = snapshot();
        assert_eq!((seen.docs_scored, seen.blocks_decoded), (2, 1));
        let other = std::thread::spawn(snapshot)
            .join()
            .unwrap_or(Counters::ZERO);
        assert_eq!(other, Counters::ZERO);
        reset();
        assert_eq!(snapshot(), Counters::ZERO);
    }
}
