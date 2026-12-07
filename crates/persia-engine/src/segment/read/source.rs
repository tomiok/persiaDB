//! Where an open segment's bytes come from: all of them in memory, or read by ranges (ROADMAP 15.2.43, ADR-0073).
//!
//! A segment of a local container is read by ranges ([`SegmentRanges`]): its open reads the footer (the last 4 096
//! bytes, more when the footer is longer), each block-framed section's table and each raw section, which it keeps;
//! every other block is read when it is first decoded, then kept by the block cache like any decoded block. Each range
//! a read interprets is covered by an inner checksum (SPEC §8.7.1): the frame CRC, which needs the whole frame, is
//! checked by [`Segment::verify`](super::Segment::verify) through [`SegmentRanges::read_whole`].

use core::fmt::Debug;
use core::ops::Range;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use persia_format::ByteSource;

use super::error::ReadError;

/// The default of [`SegmentRanges::first_read_len`]: the bytes an open reads first for a footer or a block table,
/// and so the tail of a segment frame a database asks for before it opens the segment (ROADMAP 15.2.49).
pub(crate) const FIRST_READ_LEN: u64 = 4096;

/// The bytes of one segment, read by ranges: what [`Segment::open_ranged`](super::Segment::open_ranged) reads through.
///
/// Implemented by the database for a committed segment frame of its container
/// ([`persia_storage::container::FrameRanges`]); a test or a remote reader may implement it too.
///
/// ```
/// use std::ops::Range;
/// use std::sync::Arc;
/// # use persia_analysis::AnalyzerRegistry;
/// # use persia_engine::document::{Document, Value};
/// # use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::segment::{BlockCache, ReadError, Segment, SegmentRanges};
/// # use persia_engine::segment::{SegmentBuilder, SegmentMeta, SegmentWriter};
/// use persia_format::ByteSource;
///
/// /// Bytes in memory, handed out a range at a time.
/// #[derive(Debug)]
/// struct InMemory(ByteSource);
///
/// impl SegmentRanges for InMemory {
///     fn len(&self) -> u64 {
///         self.0.len() as u64
///     }
///     fn base_offset(&self) -> u64 {
///         self.0.base_offset()
///     }
///     fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
///         self.0.slice(range.start..range.end).map_err(ReadError::Format)
///     }
///     fn read_whole(&self) -> Result<ByteSource, ReadError> {
///         Ok(self.0.clone())
///     }
/// }
///
/// # let schema = SchemaBuilder::new("notes").field("body", FieldKind::Text(TextOptions::default())).build()?;
/// # let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
/// # let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
/// # builder.add(&Document::new("n1").with(body, Value::String("Hello, world".into())))?;
/// # let meta = SegmentMeta { segment_id: 7, created_at: 0, merge_generation: 0 };
/// let bytes = SegmentWriter::new(&builder, meta).finish()?;
/// let ranges = Arc::new(InMemory(ByteSource::new(bytes.into())));
/// let segment = Segment::open_ranged(ranges, &schema, Arc::new(BlockCache::new(1 << 20)))?;
/// assert_eq!(segment.docid_of("n1")?, Some(0));
/// segment.verify()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait SegmentRanges: Send + Sync + Debug {
    /// The segment's length in bytes.
    fn len(&self) -> u64;

    /// Whether the segment is empty (never, for a valid one).
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The absolute offset of the segment's first byte in its file or object, for error reports (SPEC §4.1).
    fn base_offset(&self) -> u64;

    /// How many bytes the open reads first at the end of the segment for its footer, and at the end of each
    /// block-framed section for its table, before reading more when the locator or the table trailer says it needs
    /// more: 4 096 by default (SPEC §5.1). At least 32 (the locator and a table trailer); a smaller value counts as 32.
    fn first_read_len(&self) -> u64 {
        FIRST_READ_LEN
    }

    /// The segment's bytes `range` (relative to its first byte, within `0..len`), whose [`ByteSource::base_offset`] is
    /// `base_offset() + range.start`.
    ///
    /// # Errors
    /// A corruption ([`ReadError::is_corruption`]) if the bytes cannot be there (the file was cut below them);
    /// [`ReadError::Io`] if reading failed, which is not kept: a later read tries again.
    fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError>;

    /// Asks for the segment's bytes `range` to be read ahead of the [`SegmentRanges::read`]s that will want them,
    /// without waiting for them (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended): a search and an open ask for the
    /// blocks they are about to read, so the device works on them together. A hint: it reads nothing into the
    /// process, changes no read's result and never fails. The default gives none, which suits bytes already in
    /// memory; the database's implementation asks the operating system where the platform can.
    fn advise(&self, _range: Range<u64>) {}

    /// All of the segment's bytes, after checking whatever covers them beyond the segment's own checksums (for a
    /// container frame: the frame CRC, its padding and `reserved` word, SPEC §4.4): what verification reads
    /// (SPEC §8.6, ADR-0073).
    ///
    /// # Errors
    /// As [`SegmentRanges::read`], and a corruption for a frame that fails its validation.
    fn read_whole(&self) -> Result<ByteSource, ReadError>;
}

/// An open segment's bytes.
#[derive(Debug, Clone)]
pub(super) enum Source {
    /// All of them, in memory or mapped.
    Whole(ByteSource),
    /// Read by ranges.
    Ranged(Arc<Ranged>),
}

/// A [`SegmentRanges`] and the ranges the segment keeps: shared by every instance opened on these bytes
/// ([`Segment::reopen`](super::Segment::reopen)), so an evolution's reopen reads nothing it already holds.
#[derive(Debug)]
pub(super) struct Ranged {
    /// Where the bytes are read from: replaced when a compaction moves the frame to a new file ([`Source::relocate`]).
    ranges: RwLock<Arc<dyn SegmentRanges>>,
    /// The kept ranges, by their range relative to the segment start. Each keeps the absolute offsets it was read at.
    kept: Mutex<Vec<(Range<u64>, ByteSource)>>,
}

impl Ranged {
    /// The current reader; reads go through a clone, so a relocation never waits for one.
    fn ranges(&self) -> Arc<dyn SegmentRanges> {
        Arc::clone(&self.ranges.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The bytes `range`, read for a block ([`Source::read`]). `counted` says that the read's cache keeps what it
    /// decodes, so that the read went to the source because the block was not there: the calling thread counts
    /// it once it has the bytes ([`thread_source_reads`]). A read that fails fetched no block and counts nothing:
    /// the read that tries again counts, if it succeeds.
    ///
    /// Never inlined: the count stays out of the block cache's lookup, whose callers the compiler lays out around
    /// it. Counted in the lookup's miss path, the warm `sorted` row, which looks the cache up about 1 100 times
    /// per query, read 2.4 to 2.8 % slower on the same instructions (ROADMAP 15.2.56,
    /// `docs/perf/2026-12-06-first-pass-reads.md` §9.2, §9.7, §9.8).
    #[inline(never)]
    fn read_block(&self, range: Range<u64>, counted: bool) -> Result<ByteSource, ReadError> {
        let bytes = self.ranges().read(range)?;
        if counted {
            THREAD_SOURCE_READS.with(|n| n.set(n.get().wrapping_add(1)));
        }
        Ok(bytes)
    }
}

impl Source {
    pub(super) fn ranged(ranges: Arc<dyn SegmentRanges>) -> Self {
        Self::Ranged(Arc::new(Ranged {
            ranges: RwLock::new(ranges),
            kept: Mutex::new(Vec::new()),
        }))
    }

    /// The segment's length.
    pub(super) fn len(&self) -> u64 {
        match self {
            Self::Whole(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            Self::Ranged(r) => r.ranges().len(),
        }
    }

    /// The absolute offset of the segment's first byte.
    pub(super) fn base_offset(&self) -> u64 {
        match self {
            Self::Whole(bytes) => bytes.base_offset(),
            Self::Ranged(r) => r.ranges().base_offset(),
        }
    }

    /// Reads the same bytes from `ranges` from now on: a compaction copied the segment's frame, unchanged, to a new
    /// file (SPEC §4.6), so the old one can be released. The kept ranges stay (the bytes are the same). A segment held
    /// whole ignores it.
    ///
    /// # Errors
    /// A corruption if `ranges` is not as long as the segment (not the same frame).
    pub(super) fn relocate(&self, ranges: Arc<dyn SegmentRanges>) -> Result<(), ReadError> {
        let Self::Ranged(r) = self else {
            return Ok(());
        };
        let mut current = r.ranges.write().unwrap_or_else(PoisonError::into_inner);
        if ranges.len() != current.len() {
            return Err(ReadError::Corrupt {
                offset: ranges.base_offset(),
                reason: super::SegmentCorruption::Invalid {
                    what: "a relocated segment frame of another length",
                },
            });
        }
        *current = ranges;
        Ok(())
    }

    /// How many bytes a ranged open reads first for a footer or a table ([`SegmentRanges::first_read_len`]).
    pub(super) fn first_read_len(&self) -> u64 {
        match self {
            Self::Whole(_) => u64::MAX,
            Self::Ranged(r) => r.ranges().first_read_len().max(32),
        }
    }

    /// Whether every byte is at hand, so checks of bytes no read uses (padding) can run at the open.
    pub(super) fn is_whole(&self) -> bool {
        matches!(self, Self::Whole(_))
    }

    /// Whether the source is read by ranges and keeps no range yet: a segment's first open, whose footer, tables and
    /// raw sections are all to be read (an evolution's reopen holds them, and reads none).
    pub(super) fn keeps_nothing(&self) -> bool {
        match self {
            Self::Whole(_) => false,
            Self::Ranged(r) => r
                .kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
        }
    }

    /// The bytes `range` (relative to the segment start, which the caller checked against its length), kept for the
    /// segment's lifetime: the footer, the block tables and the raw sections (SPEC §10.6). A range inside one kept
    /// before is a slice of it; a range read replaces the kept ranges it contains (bytes shared with a range it only overlaps are kept twice). A failed
    /// read keeps nothing.
    pub(super) fn kept(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
        let r = match self {
            Self::Whole(bytes) => return slice(bytes, range),
            Self::Ranged(r) => r,
        };
        let held = |kept: &[(Range<u64>, ByteSource)]| {
            kept.iter()
                .find(|(k, _)| k.start <= range.start && range.end <= k.end)
                .map(|(k, b)| {
                    let at = b
                        .base_offset()
                        .saturating_add(range.start.saturating_sub(k.start));
                    b.slice(at..at.saturating_add(range.end.saturating_sub(range.start)))
                        .map_err(ReadError::Format)
                })
        };
        if let Some(bytes) = held(&r.kept.lock().unwrap_or_else(PoisonError::into_inner)) {
            return bytes;
        }
        // Read without the lock: an evolution's reopen of another instance does not wait on this I/O.
        let bytes = r.ranges().read(range.clone())?;
        let mut kept = r.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(raced) = held(&kept) {
            return raced;
        }
        kept.retain(|(k, _)| !(range.start <= k.start && k.end <= range.end));
        kept.push((range, bytes.clone()));
        Ok(bytes)
    }

    /// The bytes `range`, read for a block and not kept here (the block cache keeps what it decodes). `counted`:
    /// whether a cache that keeps blocks stands before this read, so that it tells of a block that was not cached
    /// ([`thread_source_reads`]); a read that bypasses the cache, or goes through a cache of capacity 0, tells
    /// nothing.
    pub(super) fn read(&self, range: Range<u64>, counted: bool) -> Result<ByteSource, ReadError> {
        match self {
            Self::Whole(bytes) => slice(bytes, range),
            Self::Ranged(r) => r.read_block(range, counted),
        }
    }

    /// Asks for the bytes `range` (relative to the segment start) to be read ahead ([`SegmentRanges::advise`]):
    /// nothing for a segment held whole.
    pub(super) fn advise(&self, range: Range<u64>) {
        if let Self::Ranged(r) = self {
            r.ranges().advise(range);
        }
    }

    /// Every byte, validated as [`SegmentRanges::read_whole`] says (verification).
    pub(super) fn whole(&self) -> Result<ByteSource, ReadError> {
        match self {
            Self::Whole(bytes) => Ok(bytes.clone()),
            Self::Ranged(r) => r.ranges().read_whole(),
        }
    }
}

thread_local! {
    /// How many blocks this thread read from a segment's source behind a cache that keeps them
    /// ([`thread_source_reads`]).
    static THREAD_SOURCE_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many blocks the calling thread has read from the source of a segment read by ranges because its block
/// cache did not hold them, counting only caches that keep what they decode (ROADMAP 15.2.49, 15.2.56, ADR-0073
/// amended). A search compares two readings on one thread to tell whether a read of its own went to its source,
/// which is when it asks for its next blocks ahead: the reads of a merge, of a document read or of another search,
/// on other threads or outside the two readings, are not its own and do not count. A cache of capacity 0 reads
/// its source at every block by construction, which says nothing about the source: those reads are not counted,
/// so its searches ask for nothing. A segment held whole reads no source.
pub(crate) fn thread_source_reads() -> u64 {
    THREAD_SOURCE_READS.with(std::cell::Cell::get)
}

fn slice(bytes: &ByteSource, range: Range<u64>) -> Result<ByteSource, ReadError> {
    let base = bytes.base_offset();
    bytes
        .slice(base.saturating_add(range.start)..base.saturating_add(range.end))
        .map_err(ReadError::Format)
}
