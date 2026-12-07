//! Reads a segment (SPEC §5, ROADMAP 5.3): [`Segment::open`] checks the footer, the section table and every block
//! table, then the accessors decode what they are asked for, checking it as they go. Nothing a segment holds can
//! make them panic: corrupt bytes are a [`ReadError`].

// Offsets and lengths come from disk: arithmetic must be checked or explicitly wrapping (ROADMAP 5.3.9).
#![deny(clippy::arithmetic_side_effects)]

mod advise;
mod cache;
mod columns;
mod error;
mod footer;
mod fst_check;
mod postings;
mod scan;
mod source;
mod store;
mod stream;
mod terms;
mod verify;

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use persia_format::checksum::crc32c;
use persia_format::widen::usize_from_u32;
use persia_format::{BlobRef, ByteSource, Reader};
use roaring::RoaringBitmap;

pub(crate) use advise::ListsAhead;
#[cfg(test)]
pub(crate) use advise::testing as ahead_testing;
pub use cache::{BlockCache, CacheStats};
pub use columns::{
    BoolColumn, KeyBlock, KeywordColumn, KeywordCursor, KeywordOrds, Norms, NormsCursor,
    NumericColumn, NumericCursor, NumericKeys, Overlap,
};
pub use error::{ReadError, SegmentCorruption, UnsupportedSegment};
pub use footer::FieldStats;
pub use postings::{BlockMax, Postings, Tombstones};
pub(crate) use source::FIRST_READ_LEN;
pub use source::SegmentRanges;
pub(crate) use source::thread_source_reads;
pub(crate) use terms::prefix_successor;
pub use terms::{TermIndex, TermInfo, TermStream};

use super::MAX_TERM_LEN;
use super::kind::{SEGMENT_FIELD, SectionKind};
use crate::document::{Document, MAX_DOCUMENT_LEN, MAX_ID_LEN};
use crate::schema::{CollectionSchema, Field, FieldId, FieldKind, FieldType};
use footer::{Footer, Section};
use source::Source;
use stream::Stream;
use terms::{Lists, TERM_INFO_LEN};

/// One entry of a segment's section table (SPEC §5.1), from [`Segment::sections`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionInfo {
    /// The section's kind.
    pub kind: SectionKind,
    /// Its field id ([`SEGMENT_FIELD`] for a segment-level section).
    pub field: u32,
    /// Where it starts, relative to the segment start.
    pub offset: u64,
    /// Its length on disk, block table or CRC included.
    pub len: u64,
    /// For a block-framed section, its logical stream (SPEC §5.2); `None` for a raw one.
    pub stream: Option<StreamInfo>,
}

/// The logical stream of a block-framed section (SPEC §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
    /// Uncompressed length.
    pub len: u64,
    /// Number of framed blocks.
    pub block_count: u32,
    /// Uncompressed bytes per block (the last may hold fewer).
    pub block_size: u32,
}

/// The next [`Segment::open`]'s instance token.
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);

/// An open segment (SPEC §5): immutable, so it can be shared by any number of readers (`Segment` is `Sync`).
///
/// ```
/// use persia_analysis::AnalyzerRegistry;
/// use persia_engine::document::{Document, Value};
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
/// use persia_format::ByteSource;
///
/// let schema = SchemaBuilder::new("notes")
///     .field("body", FieldKind::Text(TextOptions::default()))
///     .build()?;
/// let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
/// let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
/// builder.add(&Document::new("n1").with(body, Value::String("Hello, world".into())))?;
/// let meta = SegmentMeta { segment_id: 7, created_at: 0, merge_generation: 0 };
/// let bytes = SegmentWriter::new(&builder, meta).finish()?;
///
/// let segment = Segment::open(ByteSource::new(bytes.into()), &schema)?;
/// assert_eq!((segment.segment_id(), segment.doc_count()), (7, 1));
/// let info = segment.terms(body)?.get(b"hello")?.ok_or("no term")?;
/// assert_eq!(info.df(), 1);
/// assert_eq!(segment.docid_of("n1")?, Some(0));
/// assert_eq!(segment.document(0)?.get(body), Some(&Value::String("Hello, world".into())));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Segment {
    /// Its bytes: all of them, or read by ranges (ADR-0073).
    source: Source,
    schema: CollectionSchema,
    footer: Footer,
    /// Each `TermDict`, by ascending field id.
    term_dicts: Vec<LazyFst>,
    /// Always `Some` once opened (SPEC §5.3 "Presence").
    id_map: Option<LazyFst>,
    /// Decoded blocks of every block-framed section (ROADMAP 5.3.11).
    cache: Arc<BlockCache>,
    /// Unique per [`Segment::open`] in this process: tells this segment's [`TermInfo`]s from any other's, even
    /// one with the same segment id.
    instance: u64,
    /// The largest key of each numeric column, once read ([`Self::largest_key`]): the segment never changes, so a
    /// bound read from its column's FOR blocks holds for its lifetime (SPEC §7.3).
    largest_keys: Box<[(FieldId, OnceLock<u64>)]>,
}

/// A raw FST section, a `TermDict` or the `IdMap`. Its CRC is checked when the segment is opened; its structure and
/// values are checked at its first use, once, by whichever reader comes first (SPEC §5.3, ROADMAP 15.2.13,
/// ADR-0072).
#[derive(Debug)]
struct LazyFst {
    kind: SectionKind,
    field: u32,
    /// The payload, without its CRC, relative to the segment start.
    range: Range<u64>,
    /// Those bytes, whose CRC the open checked: kept for the FST (SPEC §10.6), read once by a segment read by ranges.
    payload: ByteSource,
    /// The FST once checked, or the corruption its check found: a damaged one is never used, and every use reports
    /// it.
    checked: OnceLock<Result<fst::Map<ByteSource>, ReadError>>,
}

impl Segment {
    /// Opens the segment `source` (its whole bytes, at the offset they have in their file or object) of a
    /// collection whose current schema is `schema` (SPEC §5.1).
    ///
    /// Checks the locator, the footer (its CRC first), the schema hash against `schema` at the field count the
    /// segment records (SPEC §6.2.5), the section table, padding, which sections are present (SPEC §5.3), the
    /// block table of every block-framed section, the CRC of the raw ones, and the shape of the record arrays.
    /// Blocks are checked when they are decoded, and an FST's structure and values at its first use (SPEC §5.3,
    /// ADR-0072): [`Self::terms`] for a `TermDict`, [`Self::docid_of`] for the `IdMap`, and [`Self::verify`] for
    /// all of them.
    ///
    /// The segment reads its blocks through the process-wide [`BlockCache::shared`] (64 MiB for all the segments opened
    /// this way, ROADMAP 5.3.15); [`Self::open_with_cache`] takes another, as a database does for every segment it
    /// opens ([`crate::db::DatabaseOptions::block_cache`]).
    ///
    /// # Errors
    /// [`ReadError::Unsupported`] for another format major version, unknown `incompat_flags` or schema encoding
    /// version; a corruption ([`ReadError::is_corruption`]) for anything else that breaks a rule of SPEC §5.1 or
    /// §5.3, including a schema hash other than `schema`'s.
    pub fn open(source: ByteSource, schema: &CollectionSchema) -> Result<Self, ReadError> {
        Self::open_with_cache(source, schema, BlockCache::shared())
    }

    /// As [`Self::open`], reading blocks through `cache` (SPEC §10.6, ROADMAP 5.3.11), which may be shared with other
    /// segments: it then keeps at most its capacity, in decoded bytes, for all of them. The segment's blocks leave it
    /// when the segment is dropped.
    ///
    /// ```
    /// # use persia_analysis::AnalyzerRegistry;
    /// # use persia_engine::document::{Document, Value};
    /// # use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
    /// # use persia_engine::segment::{BlockCache, Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
    /// # use persia_format::ByteSource;
    /// # use std::sync::Arc;
    /// # let schema = SchemaBuilder::new("notes").field("body", FieldKind::Text(TextOptions::default())).build()?;
    /// # let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
    /// # let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
    /// # builder.add(&Document::new("n1").with(body, Value::String("Hello, world".into())))?;
    /// # let meta = SegmentMeta { segment_id: 7, created_at: 0, merge_generation: 0 };
    /// # let bytes = SegmentWriter::new(&builder, meta).finish()?;
    /// let cache = Arc::new(BlockCache::new(64 << 20));
    /// let segment = Segment::open_with_cache(ByteSource::new(bytes.into()), &schema, Arc::clone(&cache))?;
    /// segment.terms(body)?.get(b"hello")?.ok_or("no term")?;
    /// let misses = cache.stats().misses;
    /// segment.terms(body)?.get(b"hello")?; // its TermInfo block is cached now
    /// assert_eq!(cache.stats().misses, misses);
    /// drop(segment);
    /// assert_eq!(cache.stats().blocks, 0);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn open_with_cache(
        source: ByteSource,
        schema: &CollectionSchema,
        cache: Arc<BlockCache>,
    ) -> Result<Self, ReadError> {
        Self::open_source(Source::Whole(source), schema, cache)
    }

    /// As [`Self::open_with_cache`], for a segment read by ranges (SPEC §8.7.1, §10.6, ROADMAP 15.2.43, ADR-0073):
    /// the open reads the footer (the segment's last 4 096 bytes, more when the footer is longer), each block-framed
    /// section's table (its last 4 096 bytes, more when the table is longer), each raw section whole, and the blocks
    /// the record-array check reads, and runs every check [`Self::open`] runs but the zero padding between sections,
    /// which no read uses and which [`Self::verify`] checks (a segment of at most 4 096 bytes is read whole for its
    /// footer, so its padding is checked at the open too). The footer, the tables and the raw sections are kept for
    /// the segment's lifetime; every other block is read from `ranges` when it is first decoded, then kept by `cache`.
    /// [`Self::verify`] reads the whole segment through [`SegmentRanges::read_whole`].
    ///
    /// # Errors
    /// As [`Self::open`]; [`ReadError::Io`] if a range cannot be read.
    pub fn open_ranged(
        ranges: Arc<dyn SegmentRanges>,
        schema: &CollectionSchema,
        cache: Arc<BlockCache>,
    ) -> Result<Self, ReadError> {
        Self::open_source(Source::ranged(ranges), schema, cache)
    }

    /// The footer's bytes: the segment's last 4 096 (all of a short segment's), then the rest of the footer if the
    /// locator says it is longer (SPEC §5.1). The whole segment when it is at hand, so the padding is checked.
    fn footer_tail(source: &Source) -> Result<ByteSource, ReadError> {
        let len = source.len();
        if source.is_whole() {
            return source.kept(0..len);
        }
        let probe = len.min(source.first_read_len());
        let tail = source.kept(len.saturating_sub(probe)..len)?;
        match footer::tail_len(tail.as_slice()) {
            Some(needed) if needed > probe && needed <= len => {
                source.kept(len.saturating_sub(needed)..len)
            }
            _ => Ok(tail),
        }
    }

    fn open_source(
        source: Source,
        schema: &CollectionSchema,
        cache: Arc<BlockCache>,
    ) -> Result<Self, ReadError> {
        // A segment read by ranges that keeps nothing yet reads everything below from its source: it asks for it
        // ahead (ROADMAP 15.2.49). An evolution's reopen holds its footer, tables and raw sections, and asks for
        // nothing; nor does a segment so short that the footer's read below is the whole of it.
        let read_ahead = source.keeps_nothing() && source.len() > source.first_read_len();
        let tail = Self::footer_tail(&source)?;
        let footer = footer::parse(tail.as_slice(), source.len(), source.base_offset(), schema)?;
        let mut segment = Self {
            id_map: None,
            source,
            schema: schema.clone(),
            footer,
            term_dicts: Vec::new(),
            cache,
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            largest_keys: schema
                .fields()
                .iter()
                .filter(|f| {
                    matches!(
                        f.field_type(),
                        FieldType::I64 | FieldType::F64 | FieldType::Datetime
                    )
                })
                .map(|f| (f.id(), OnceLock::new()))
                .collect(),
        };
        segment.check_presence()?;
        // Hints (SPEC §10.6, ADR-0073 amended): the checks below read what they read, in their order.
        if read_ahead {
            segment.advise_tables_and_raw_sections();
        }
        segment.validate_tables()?;
        if read_ahead {
            segment.advise_checked_records();
        }
        segment.check_sections()?;
        Ok(segment)
    }

    /// The same bytes opened again for `schema`, the collection's schema after an evolution (SPEC §6.2.4,
    /// ROADMAP 6.3.10), through the same cache. Fields added since read as empty instead of unknown, and documents
    /// decode with `schema`. `self` is unchanged: readers holding it keep the schema it was opened with.
    /// The two instances cache their blocks separately while both are alive.
    /// The FSTs keep the checks `self` ran (SPEC §5.3, ADR-0072): a check depends on the bytes alone, never on the
    /// schema (an evolution never changes a field's type), so an FST `self` checked is not checked again, and one
    /// it found damaged stays a corruption. An FST `self` has not used yet is checked at its first use.
    ///
    /// # Errors
    /// As [`Self::open`]: a corruption if `schema` is not an evolution of the schema the segment was indexed with
    /// (its hash over the segment's field count differs).
    pub fn reopen(&self, schema: &CollectionSchema) -> Result<Self, ReadError> {
        let reopened = Self::open_source(self.source.clone(), schema, Arc::clone(&self.cache))?;
        let pairs = reopened
            .term_dicts
            .iter()
            .zip(&self.term_dicts)
            .chain(reopened.id_map.iter().zip(&self.id_map));
        for (new, old) in pairs {
            if let Some(checked) = old.checked.get()
                && (new.kind, new.field, &new.range) == (old.kind, old.field, &old.range)
            {
                new.checked.get_or_init(|| checked.clone());
            }
        }
        Ok(reopened)
    }

    /// Whether the segment reads its bytes by ranges ([`Self::open_ranged`]).
    pub(crate) fn is_ranged(&self) -> bool {
        !self.source.is_whole()
    }

    /// Reads the same bytes through `ranges` from now on: a compaction copied the segment's frame, unchanged, to a new
    /// file (SPEC §4.6, ADR-0073), and this lets the old file go. Instances reopened from this one move too (they share
    /// the source). A segment held whole is unchanged.
    ///
    /// # Errors
    /// A corruption if `ranges` is not as long as the segment.
    pub(crate) fn relocate(&self, ranges: Arc<dyn SegmentRanges>) -> Result<(), ReadError> {
        self.source.relocate(ranges)
    }

    /// The cache the segment reads its blocks through.
    pub fn cache(&self) -> &Arc<BlockCache> {
        &self.cache
    }

    /// The segment's id (SPEC §5.1).
    pub fn segment_id(&self) -> u128 {
        self.footer.segment_id
    }

    /// This open segment's instance token: distinct for every [`Segment::open`] of this process, what its block
    /// cache entries and the statistics' term infos (`stats::TermInfos`) are keyed by.
    pub(crate) fn instance(&self) -> u64 {
        self.instance
    }

    /// Number of documents; docids are `0..doc_count` (SPEC §5.4).
    pub fn doc_count(&self) -> u32 {
        self.footer.doc_count
    }

    /// 0 for a flushed segment, one more than its highest input for a merged one (SPEC §5.5).
    pub fn merge_generation(&self) -> u32 {
        self.footer.merge_generation
    }

    /// When the segment was written: microseconds since the Unix epoch, UTC.
    pub fn created_at(&self) -> i64 {
        self.footer.created_at
    }

    /// The format minor version that wrote the segment (readers never branch on it, SPEC §5.1).
    pub fn format_minor(&self) -> u16 {
        self.footer.format_minor
    }

    /// Read-only compatible feature flags: a segment with bits this build does not know may be read, but a merge
    /// must not rewrite it (SPEC §5.1).
    pub fn rocompat_flags(&self) -> u64 {
        self.footer.rocompat_flags
    }

    /// Incompatible feature flags (SPEC §5.1): every bit set is one this build knows, or the open would have failed.
    /// Today's only bit is [`INCOMPAT_SKIP_PAIRS`](super::INCOMPAT_SKIP_PAIRS).
    pub fn incompat_flags(&self) -> u64 {
        self.footer.incompat_flags
    }

    /// Whether the segment's `Skip` entries carry the block's bounding pairs (48-byte entries, SPEC §5.3.2); without
    /// it they are the 40-byte entries written before ROADMAP 15.2.33, each one `(max_tf, min_norm)` pair.
    pub fn skip_pairs(&self) -> bool {
        self.footer.incompat_flags & super::INCOMPAT_SKIP_PAIRS != 0
    }

    /// The number of schema fields the segment was indexed with (SPEC §6.2.5); later fields have no data in it.
    pub fn schema_field_count(&self) -> u32 {
        self.footer.schema_field_count
    }

    /// The smallest and largest document id in the segment (byte order), for routing and pruning.
    pub fn id_range(&self) -> (&[u8], &[u8]) {
        (&self.footer.min_id, &self.footer.max_id)
    }

    /// The section table (SPEC §5.1), in segment order, with each block-framed section's stream size: for tools
    /// such as `persia inspect segment`.
    ///
    /// ```
    /// # use persia_analysis::AnalyzerRegistry;
    /// # use persia_engine::document::Document;
    /// # use persia_engine::schema::SchemaBuilder;
    /// # use persia_engine::segment::{SEGMENT_FIELD, SectionKind, Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
    /// # use persia_format::ByteSource;
    /// # let schema = SchemaBuilder::new("c").build()?;
    /// # let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
    /// # builder.add(&Document::new("d1"))?;
    /// # let meta = SegmentMeta { segment_id: 1, created_at: 0, merge_generation: 0 };
    /// # let bytes = SegmentWriter::new(&builder, meta).finish()?;
    /// let segment = Segment::open(ByteSource::new(bytes.into()), &schema)?;
    /// let kinds: Vec<_> = segment.sections()?.iter().map(|s| (s.kind, s.field, s.stream.is_some())).collect();
    /// assert_eq!(kinds, [
    ///     (SectionKind::DocStore, SEGMENT_FIELD, true),
    ///     (SectionKind::IdMap, SEGMENT_FIELD, false), // raw: an FST
    ///     (SectionKind::IdList, SEGMENT_FIELD, true),
    /// ]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// A corruption if a block table no longer reads (it was checked at open).
    pub fn sections(&self) -> Result<Vec<SectionInfo>, ReadError> {
        self.footer
            .sections
            .iter()
            .map(|s| {
                let stream = if s.kind.is_block_framed() {
                    self.stream(s.kind, s.field)?.map(|st| StreamInfo {
                        len: st.len(),
                        block_count: st.block_count(),
                        // At most 1 MiB (SPEC §5.2), checked when the table was opened.
                        block_size: u32::try_from(st.block_size()).unwrap_or(u32::MAX),
                    })
                } else {
                    None
                };
                Ok(SectionInfo {
                    kind: s.kind,
                    field: s.field,
                    offset: s.range.start,
                    len: s.range.end.saturating_sub(s.range.start),
                    stream,
                })
            })
            .collect()
    }

    /// The statistics of a `text` or `keyword` field (SPEC §5.1); `None` for another type or a field added after
    /// the segment was written.
    pub fn field_stats(&self, field: FieldId) -> Option<FieldStats> {
        let id = field.get();
        self.footer
            .stats
            .binary_search_by_key(&id, |&(f, _)| f)
            .ok()
            .and_then(|i| self.footer.stats.get(i))
            .map(|&(_, s)| s)
    }

    /// `deleted` as this segment's tombstones (SPEC §8.3), to apply with [`Postings::with_tombstones`].
    ///
    /// # Errors
    /// [`ReadError::Tombstone`] if a docid is at or above [`Self::doc_count`].
    pub fn tombstones(&self, deleted: RoaringBitmap) -> Result<Tombstones, ReadError> {
        Tombstones::new(deleted, self.doc_count())
    }

    /// The term dictionary and posting lists of a `text` or `keyword` field (ROADMAP 5.3.2); empty when no
    /// document of the segment has the field.
    ///
    /// # Errors
    /// [`ReadError::UnknownField`] or [`ReadError::FieldType`] for a field that is not a `text` or `keyword`
    /// field of the schema; a corruption if the field's `TermDict` breaks SPEC §5.3 or §5.3.1 (its structure and
    /// values are checked on the first call, ADR-0072) or its `TermInfo` does not hold one record per term.
    pub fn terms(&self, field: FieldId) -> Result<TermIndex<'_>, ReadError> {
        let f = self.field(field)?;
        let keyword = match f.field_type() {
            FieldType::Text => false,
            FieldType::Keyword => true,
            other => return Err(type_error(field, other, "terms")),
        };
        let id = field.get();
        let Some(lazy) = self
            .term_dicts
            .binary_search_by_key(&id, |d| d.field)
            .ok()
            .and_then(|i| self.term_dicts.get(i))
        else {
            return Ok(TermIndex::empty());
        };
        let dict = self.fst(lazy)?;
        let need = |kind| {
            self.stream(kind, id)?
                .ok_or_else(|| self.presence_error(kind, id, false))
        };
        let lists = Lists {
            postings: need(SectionKind::Postings)?,
            freqs: need(SectionKind::Freqs)?,
            skip: self.stream(SectionKind::Skip, id)?,
            positions: self.stream(SectionKind::Positions, id)?,
        };
        Ok(TermIndex::new(
            dict,
            need(SectionKind::TermInfo)?,
            &lists,
            self.doc_count(),
            keyword,
            self.skip_pairs(),
            (self.instance, id),
        ))
    }

    /// The norms of a `text` field (ROADMAP 5.3.5): all 0 when no document has a token in it.
    ///
    /// # Errors
    /// As [`Self::terms`], for a field that is not `text`; a corruption if the section is.
    pub fn norms(&self, field: FieldId) -> Result<Norms<'_>, ReadError> {
        let f = self.field(field)?;
        if f.field_type() != FieldType::Text {
            return Err(type_error(field, f.field_type(), "norms"));
        }
        Norms::read(
            self.stream(SectionKind::Norms, field.get())?,
            self.doc_count(),
        )
    }

    /// The doc values of an `i64`, `f64` or `datetime` field (ROADMAP 5.3.5).
    ///
    /// # Errors
    /// As [`Self::norms`].
    pub fn numeric_column(&self, field: FieldId) -> Result<NumericColumn<'_>, ReadError> {
        let f = self.field(field)?;
        let ty = f.field_type();
        if !matches!(ty, FieldType::I64 | FieldType::F64 | FieldType::Datetime) {
            return Err(type_error(field, ty, "numeric column"));
        }
        NumericColumn::read(
            self.stream(SectionKind::Columns, field.get())?,
            ty,
            self.doc_count(),
            false,
        )
    }

    /// A key no document's key in `field`'s numeric column is above, as `read` finds it from the column's FOR blocks:
    /// read once per segment, since a segment never changes (SPEC §7.3, the static rank's bound). A failed read is
    /// returned and not kept, so the next call reads again and fails the same way on a corrupt block.
    ///
    /// # Errors
    /// What `read` returns.
    pub(crate) fn largest_key(
        &self,
        field: FieldId,
        read: impl FnOnce() -> Result<u64, ReadError>,
    ) -> Result<u64, ReadError> {
        let Some((_, slot)) = self.largest_keys.iter().find(|(f, _)| *f == field) else {
            // Not a numeric field of the segment's schema: nothing to keep it in.
            return read();
        };
        if let Some(&key) = slot.get() {
            return Ok(key);
        }
        let key = read()?;
        // A search on another thread may have read it first: the same bytes give the same key.
        Ok(*slot.get_or_init(|| key))
    }

    /// The doc values of a `bool` field (ROADMAP 5.3.5).
    ///
    /// # Errors
    /// As [`Self::norms`].
    pub fn bool_column(&self, field: FieldId) -> Result<BoolColumn, ReadError> {
        let f = self.field(field)?;
        if f.field_type() != FieldType::Bool {
            return Err(type_error(field, f.field_type(), "bool column"));
        }
        BoolColumn::read(
            self.stream(SectionKind::Columns, field.get())?,
            self.doc_count(),
        )
    }

    /// The doc values of a `keyword` field (ROADMAP 5.3.5).
    ///
    /// # Errors
    /// As [`Self::norms`].
    pub fn keyword_column(&self, field: FieldId) -> Result<KeywordColumn<'_>, ReadError> {
        let f = self.field(field)?;
        if f.field_type() != FieldType::Keyword {
            return Err(type_error(field, f.field_type(), "keyword column"));
        }
        KeywordColumn::read(
            self.stream(SectionKind::Columns, field.get())?,
            self.doc_count(),
            false,
        )
    }

    /// Document `docid` as stored: its id, blob reference and stored fields (SPEC §6.4.2, ROADMAP 5.3.6).
    ///
    /// # Errors
    /// [`ReadError::DocOutOfRange`] for a docid at or above [`Self::doc_count`]; [`ReadError::Document`] if its
    /// row does not decode; a corruption if the `DocStore` section is.
    pub fn document(&self, docid: u32) -> Result<Document, ReadError> {
        let row = self.record(SectionKind::DocStore, docid)?;
        Document::decode(&row, &self.schema).map_err(|source| ReadError::Document { docid, source })
    }

    /// Document `docid`'s row as stored, and the document it decodes to: a merge copies the bytes (ADR-0023: rows
    /// are kept as they are) after checking them.
    ///
    /// # Errors
    /// As [`Self::document`].
    pub(crate) fn row(&self, docid: u32) -> Result<(Vec<u8>, Document), ReadError> {
        let row = self.record(SectionKind::DocStore, docid)?;
        let doc = Document::decode(&row, &self.schema)
            .map_err(|source| ReadError::Document { docid, source })?;
        Ok((row, doc))
    }

    /// The document with id `id`, and its docid, if the segment has it (via the `IdMap`).
    ///
    /// # Errors
    /// As [`Self::document`] and [`Self::docid_of`].
    pub fn document_by_id(&self, id: &str) -> Result<Option<(u32, Document)>, ReadError> {
        match self.docid_of(id)? {
            Some(docid) => Ok(Some((docid, self.document(docid)?))),
            None => Ok(None),
        }
    }

    /// The docid of the document with id `id`, if the segment has it (SPEC §5.3.6).
    ///
    /// # Errors
    /// A corruption if the `IdMap` maps `id` to a docid at or above [`Self::doc_count`], or breaks SPEC §5.3 (its
    /// structure and values are checked on the first call, ADR-0072).
    pub fn docid_of(&self, id: &str) -> Result<Option<u32>, ReadError> {
        let Some(lazy) = self.id_map.as_ref() else {
            return Ok(None);
        };
        let Some(value) = self.fst(lazy)?.get(id) else {
            return Ok(None);
        };
        u32::try_from(value)
            .ok()
            .filter(|&d| d < self.doc_count())
            .map(Some)
            .ok_or(ReadError::Section {
                kind: SectionKind::IdMap,
                field: SEGMENT_FIELD,
                position: 0,
                reason: SegmentCorruption::Invalid {
                    what: "an id mapped to a docid at or above doc_count",
                },
            })
    }

    /// The schema the segment was opened with.
    pub(crate) fn schema(&self) -> &CollectionSchema {
        &self.schema
    }

    /// The id of document `docid` (from the `IdList`).
    ///
    /// # Errors
    /// As [`Self::document`]; an empty or non-UTF-8 id is a corruption.
    pub fn id_of(&self, docid: u32) -> Result<String, ReadError> {
        let bytes = self.record(SectionKind::IdList, docid)?;
        let bad = || ReadError::Section {
            kind: SectionKind::IdList,
            field: SEGMENT_FIELD,
            position: u64::from(docid).saturating_mul(8),
            reason: SegmentCorruption::Invalid {
                what: "an empty or non-UTF-8 document id",
            },
        };
        if bytes.is_empty() {
            return Err(bad());
        }
        String::from_utf8(bytes).map_err(|_| bad())
    }

    /// The blob reference of document `docid`, if it has one (from `BlobRefs`, SPEC §9.1).
    ///
    /// # Errors
    /// As [`Self::document`]; a record that is not exactly one `BlobRef` encoding is a corruption.
    pub fn blob_ref(&self, docid: u32) -> Result<Option<BlobRef>, ReadError> {
        self.check_docid(docid)?;
        if self.section(SectionKind::BlobRefs, SEGMENT_FIELD).is_none() {
            return Ok(None);
        }
        let bytes = self.record(SectionKind::BlobRefs, docid)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let bad = |reason| ReadError::Section {
            kind: SectionKind::BlobRefs,
            field: SEGMENT_FIELD,
            position: u64::from(docid).saturating_mul(8),
            reason,
        };
        let mut r = Reader::new(&bytes);
        let blob = BlobRef::decode(&mut r).map_err(|e| match e.corruption() {
            Some((_, reason)) => bad(reason.into()),
            None => ReadError::Block {
                kind: SectionKind::BlobRefs,
                field: SEGMENT_FIELD,
                source: e,
            },
        })?;
        if !r.is_empty() {
            return Err(bad(SegmentCorruption::TrailingBytes));
        }
        Ok(Some(blob))
    }

    /// A section SPEC §5.3 "Presence" requires is missing, or one it rules out is there; reported at the segment start.
    fn presence_error(&self, kind: SectionKind, field: u32, present: bool) -> ReadError {
        ReadError::Corrupt {
            offset: self.source.base_offset(),
            reason: SegmentCorruption::Presence {
                kind: kind.code(),
                field,
                present,
            },
        }
    }

    fn check_docid(&self, docid: u32) -> Result<(), ReadError> {
        if docid < self.doc_count() {
            Ok(())
        } else {
            Err(ReadError::DocOutOfRange {
                docid,
                doc_count: self.doc_count(),
            })
        }
    }

    fn record(&self, kind: SectionKind, docid: u32) -> Result<Vec<u8>, ReadError> {
        self.check_docid(docid)?;
        let stream = self
            .stream(kind, SEGMENT_FIELD)?
            .ok_or_else(|| self.presence_error(kind, SEGMENT_FIELD, false))?;
        // The longest record any valid segment holds (SPEC §6.4.1, §9.1).
        let max = match kind {
            SectionKind::IdList => MAX_ID_LEN,
            SectionKind::BlobRefs => BlobRef::MAX_ENCODED_LEN,
            _ => MAX_DOCUMENT_LEN,
        };
        let max = u64::try_from(max).unwrap_or(u64::MAX);
        store::record(&stream, self.doc_count(), docid, max)
    }

    /// A field of the schema.
    fn field(&self, field: FieldId) -> Result<&Field, ReadError> {
        self.schema
            .field_by_id(field)
            .ok_or(ReadError::UnknownField { field })
    }

    fn section(&self, kind: SectionKind, field: u32) -> Option<&Section> {
        let sections = &self.footer.sections;
        sections
            .binary_search_by_key(&(field, kind), |s| (s.field, s.kind))
            .ok()
            .and_then(|i| sections.get(i))
    }

    /// The block-framed section `(kind, field)`, if present.
    fn stream(&self, kind: SectionKind, field: u32) -> Result<Option<Stream<'_>>, ReadError> {
        let Some(section) = self.section(kind, field) else {
            return Ok(None);
        };
        let stream = self.section_stream(section, section.table)?;
        Ok(Some(stream.cached(&self.cache, self.instance)))
    }

    /// The block-framed `section`, its block table validated in full (whatever [`Section::table`] holds).
    fn open_stream<'s>(&'s self, section: &'s Section) -> Result<Stream<'s>, ReadError> {
        self.section_stream(section, None)
    }

    /// The block-framed `section`: its table rebuilt from `table` in O(1), or validated in full when `None`. A segment
    /// read by ranges reads it from the table's bytes the open kept ([`Section::tail`]), its blocks from the source.
    fn section_stream<'s>(
        &'s self,
        section: &'s Section,
        table: Option<persia_format::block::ValidatedTable>,
    ) -> Result<Stream<'s>, ReadError> {
        let (kind, field) = (section.kind, section.field);
        let base = self
            .source
            .base_offset()
            .saturating_add(section.range.start);
        match (&self.source, &section.tail) {
            (Source::Whole(bytes), _) => {
                let bytes = section_slice(bytes.as_slice(), section);
                match table {
                    Some(table) => Stream::reopen(kind, field, bytes, base, table),
                    None => Stream::open(kind, field, bytes, base),
                }
            }
            (Source::Ranged(_), Some(tail)) => Stream::ranged(
                kind,
                field,
                tail.as_slice(),
                base,
                &self.source,
                section.range.clone(),
                table,
            ),
            // `validate_tables` keeps every block-framed section's table before any stream is made.
            (Source::Ranged(_), None) => Err(ReadError::Section {
                kind,
                field,
                position: 0,
                reason: SegmentCorruption::Invalid {
                    what: "a block table the open did not read",
                },
            }),
        }
    }

    /// The bytes holding the block table of `section` for a segment read by ranges: its last 4 096 bytes (all of a
    /// shorter section's), more when its trailer says the table is longer (SPEC §5.2), kept for the segment's lifetime
    /// (ADR-0073). `None` when the whole segment is at hand.
    fn table_tail(source: &Source, section: &Section) -> Result<Option<ByteSource>, ReadError> {
        if source.is_whole() {
            return Ok(None);
        }
        let Range { start, end } = section.range;
        let len = end.saturating_sub(start);
        let probe = len.min(source.first_read_len());
        let tail = source.kept(end.saturating_sub(probe)..end)?;
        let needed = tail
            .as_slice()
            .last_chunk::<{ persia_format::block::TABLE_TRAILER_LEN }>()
            .map(persia_format::block::BlockTable::required_len);
        Ok(Some(match needed {
            Some(needed) if needed > probe && needed <= len => {
                source.kept(end.saturating_sub(needed)..end)?
            }
            _ => tail,
        }))
    }

    /// Validates every block table once (ROADMAP 5.3.10) and keeps what it found, so every later [`Self::stream`]
    /// costs O(1) instead of a CRC over the whole table. A segment read by ranges reads and keeps each table first.
    fn validate_tables(&mut self) -> Result<(), ReadError> {
        for i in 0..self.footer.sections.len() {
            let tail = match self.footer.sections.get(i) {
                Some(section) if section.kind.is_block_framed() => {
                    Self::table_tail(&self.source, section)?
                }
                _ => None,
            };
            if let Some(section) = self.footer.sections.get_mut(i) {
                section.tail = tail;
            }
        }
        let mut tables = Vec::with_capacity(self.footer.sections.len());
        for section in &self.footer.sections {
            tables.push(if section.kind.is_block_framed() {
                Some(self.open_stream(section)?.validated())
            } else {
                None
            });
        }
        for (section, table) in self.footer.sections.iter_mut().zip(tables) {
            section.table = table;
        }
        Ok(())
    }

    /// SPEC §5.3 "Presence", and the field statistics against it.
    fn check_presence(&self) -> Result<(), ReadError> {
        let count = usize::try_from(self.footer.schema_field_count).unwrap_or(usize::MAX);
        for f in self.schema.fields().get(..count).unwrap_or_default() {
            let id = f.id().get();
            let has = |kind| self.section(kind, id).is_some();
            let any = SectionKind::ALL.into_iter().any(has);
            let required: &[SectionKind] = match f.kind() {
                FieldKind::Text(o) => {
                    if any && has(SectionKind::Positions) != o.positions {
                        return Err(self.presence_error(SectionKind::Positions, id, !o.positions));
                    }
                    &[
                        SectionKind::TermDict,
                        SectionKind::TermInfo,
                        SectionKind::Postings,
                        SectionKind::Freqs,
                        SectionKind::Norms,
                    ]
                }
                FieldKind::Keyword(_) => &[
                    SectionKind::TermDict,
                    SectionKind::TermInfo,
                    SectionKind::Postings,
                    SectionKind::Freqs,
                    SectionKind::Columns,
                ],
                _ => &[],
            };
            if any && let Some(&kind) = required.iter().find(|&&k| !has(k)) {
                return Err(self.presence_error(kind, id, false));
            }
            if let Some(stats) = self.field_stats(f.id())
                && any != (stats.docs_with_field > 0)
            {
                return Err(ReadError::Corrupt {
                    offset: self.source.base_offset(),
                    reason: SegmentCorruption::FieldStats { field: id },
                });
            }
        }
        for kind in [
            SectionKind::DocStore,
            SectionKind::IdMap,
            SectionKind::IdList,
        ] {
            if self.section(kind, SEGMENT_FIELD).is_none() {
                return Err(self.presence_error(kind, SEGMENT_FIELD, false));
            }
        }
        Ok(())
    }

    /// The longest key the FST of `(kind, field)` can hold, which bounds its longest path (SPEC §5.3.1, §5.3.6):
    /// an id's length for the `IdMap`, [`MAX_TERM_LEN`] for a `TermDict`, whether its field is `keyword` (its terms
    /// are its values) or `text` (the builder rejects longer tokens, ROADMAP 5.4.5).
    fn max_key_len(kind: SectionKind) -> u64 {
        let len = if kind == SectionKind::IdMap {
            MAX_ID_LEN
        } else {
            MAX_TERM_LEN
        };
        u64::try_from(len).unwrap_or(u64::MAX)
    }

    /// Every block table and raw CRC; the record arrays' shape. Each FST is kept unchecked beyond its CRC: its
    /// structure and values are checked at its first use ([`Self::fst`], ADR-0072).
    fn check_sections(&mut self) -> Result<(), ReadError> {
        let doc_count = self.doc_count();
        for section in &self.footer.sections {
            let (kind, field) = (section.kind, section.field);
            if kind.is_block_framed() {
                let stream = self
                    .stream(kind, field)?
                    .ok_or_else(|| self.presence_error(kind, field, false))?;
                match kind {
                    // One record per term: the count against the FST's keys is checked with the FST
                    // ([`Self::check_fst`]); here, that the field has a `TermDict` and whole records.
                    SectionKind::TermInfo => {
                        let has_dict = self.term_dicts.last().is_some_and(|d| d.field == field);
                        if !has_dict || stream.len().checked_rem(TERM_INFO_LEN) != Some(0) {
                            return Err(ReadError::Section {
                                kind,
                                field,
                                position: 0,
                                reason: SegmentCorruption::Fst,
                            });
                        }
                    }
                    SectionKind::DocStore | SectionKind::IdList | SectionKind::BlobRefs => {
                        store::check_records(&stream, doc_count)?;
                    }
                    _ => {}
                }
                continue;
            }
            // The whole section, kept for the FST (read once by a segment read by ranges), its CRC checked.
            let bytes = self.source.kept(section.range.clone())?;
            let payload_len = raw_payload(bytes.as_slice(), section)?.len();
            let range = section.range.start..section.range.end.saturating_sub(4);
            let payload = bytes
                .slice(
                    bytes.base_offset()
                        ..bytes
                            .base_offset()
                            .saturating_add(u64::try_from(payload_len).unwrap_or(u64::MAX)),
                )
                .map_err(ReadError::Format)?;
            let fst = LazyFst {
                kind,
                field,
                range,
                payload,
                checked: OnceLock::new(),
            };
            if kind == SectionKind::IdMap {
                self.id_map = Some(fst);
            } else {
                self.term_dicts.push(fst);
            }
        }
        Ok(())
    }

    /// The FST `lazy` holds, its structure and values checked on the first call (SPEC §5.3: "a reader checks an
    /// FST's structure before using it"; ADR-0072). A damaged one is never used: every call returns the corruption
    /// its check found.
    ///
    /// [`Self::check_fst`] must never call this (a re-entrant `OnceLock` initialisation would deadlock), and must fail
    /// only for what the bytes are: its result is kept for the segment's lifetime, so a transient error (a remote read,
    /// M12) must not be cached here. Today its reads are of bytes the segment already holds.
    fn fst<'a>(&self, lazy: &'a LazyFst) -> Result<&'a fst::Map<ByteSource>, ReadError> {
        lazy.checked
            .get_or_init(|| self.check_fst(lazy))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Checks every FST of the segment now, as [`Self::fst`] does at its first use: [`Self::verify`], a merge's inputs,
    /// and the segments a database publishes or takes in after its open (ADR-0072).
    ///
    /// # Errors
    /// The corruption of the first FST whose check fails, as [`Self::terms`] and [`Self::docid_of`] report it.
    pub(crate) fn check_fsts(&self) -> Result<(), ReadError> {
        for lazy in self.term_dicts.iter().chain(&self.id_map) {
            self.fst(lazy)?;
        }
        Ok(())
    }

    /// The structure and values of the FST `lazy` holds, whose CRC the open checked (SPEC §5.3, §5.3.1, §5.3.6).
    fn check_fst(&self, lazy: &LazyFst) -> Result<fst::Map<ByteSource>, ReadError> {
        crate::search::counters::bump(crate::search::counters::Counter::FstChecks);
        let (kind, field) = (lazy.kind, lazy.field);
        let fst_error = |what| ReadError::Section {
            kind,
            field,
            position: 0,
            reason: what,
        };
        let doc_count = self.doc_count();
        let raw = lazy.payload.as_slice();
        // `fst` does not validate what it reads: check the structure first (SPEC §5.3 "Framing", `fst_check`),
        // and bound the key length, which bounds what a stream over the keys costs (SPEC §5.3.1, §5.3.6).
        let shape =
            fst_check::check(raw, Self::max_key_len(kind)).map_err(|d| ReadError::Section {
                kind,
                field,
                position: u64::try_from(d.at).unwrap_or(u64::MAX),
                reason: SegmentCorruption::Fst,
            })?;
        // Bound the key count too: a small DAG can hold astronomically many keys. An `IdMap` stream stops by
        // itself after `doc_count + 1` keys (its values are distinct and below `doc_count`); a `TermDict` must
        // have one `TermInfo` record per key, checked now with the error the `TermInfo` check would give.
        if kind != SectionKind::IdMap {
            let infos = self.stream(SectionKind::TermInfo, field)?.map(|s| s.len());
            if shape.keys.checked_mul(TERM_INFO_LEN) != infos {
                return Err(ReadError::Section {
                    kind: SectionKind::TermInfo,
                    field,
                    position: 0,
                    reason: SegmentCorruption::Fst,
                });
            }
        }
        let map =
            fst::Map::new(lazy.payload.clone()).map_err(|_| fst_error(SegmentCorruption::Fst))?;
        if kind == SectionKind::IdMap {
            check_id_values(
                &map,
                doc_count,
                shape.keys,
                usize::try_from(self.source.len()).unwrap_or(usize::MAX),
            )
            .map_err(fst_error)?;
            if shape.keys != u64::from(doc_count) {
                return Err(fst_error(SegmentCorruption::Fst));
            }
        } else if !shape.ranks {
            // A `TermDict`'s values are checked by `fst_check` itself, without a walk (ROADMAP 15.2.44).
            return Err(fst_error(BAD_VALUE));
        }
        Ok(map)
    }
}

impl Drop for Segment {
    fn drop(&mut self) {
        self.cache.evict_segment(self.instance);
    }
}

fn section_slice<'a>(segment: &'a [u8], section: &Section) -> &'a [u8] {
    // The footer parser checked every range against the segment.
    usize::try_from(section.range.start)
        .ok()
        .zip(usize::try_from(section.range.end).ok())
        .and_then(|(s, e)| segment.get(s..e))
        .unwrap_or_default()
}

/// The payload of the raw `section`, whose bytes are `bytes`, after checking its CRC (SPEC §5.3 "Framing").
fn raw_payload<'a>(bytes: &'a [u8], section: &Section) -> Result<&'a [u8], ReadError> {
    let (kind, field) = (section.kind, section.field);
    let Some((payload, stored)) = bytes.split_last_chunk::<4>() else {
        return Err(ReadError::Section {
            kind,
            field,
            position: 0,
            reason: SegmentCorruption::Invalid {
                what: "a raw section shorter than its CRC",
            },
        });
    };
    let stored = u32::from_le_bytes(*stored);
    let computed = crc32c(payload);
    if stored != computed {
        return Err(ReadError::Section {
            kind,
            field,
            position: u64::try_from(payload.len()).unwrap_or(u64::MAX),
            reason: SegmentCorruption::RawChecksum { stored, computed },
        });
    }
    Ok(payload)
}

fn type_error(field: FieldId, field_type: FieldType, what: &'static str) -> ReadError {
    ReadError::FieldType {
        field,
        field_type,
        what,
    }
}

/// What a value check finds wrong, in a `TermDict` (a value other than its key's rank) or an `IdMap` (a docid
/// repeated or not below `doc_count`).
const BAD_VALUE: SegmentCorruption = SegmentCorruption::Invalid {
    what: "an FST value other than the term's rank or a distinct docid",
};

/// Walks an `IdMap` of `keys` keys, in a segment of `segment_len` bytes, once (SPEC §5.3, §5.3.6): it maps each id to
/// a distinct docid below `doc_count`.
/// `fst_check` has validated its structure (every node holds a key, ROADMAP 15.2.48), so the walk cannot panic and
/// ends, after at most `doc_count + 1` keys: its values are distinct and below `doc_count`.
fn check_id_values(
    map: &fst::Map<ByteSource>,
    doc_count: u32,
    keys: u64,
    segment_len: usize,
) -> Result<(), SegmentCorruption> {
    let mut seen = Docids::new(doc_count, keys, segment_len);
    let mut stream = map.stream();
    while let Some((_, value)) = fst::Streamer::next(&mut stream) {
        if !u32::try_from(value).is_ok_and(|d| d < doc_count && seen.insert(d)) {
            return Err(BAD_VALUE);
        }
    }
    Ok(())
}

/// The docids an `IdMap` walk has met.
enum Docids {
    /// A bit per docid below `doc_count`: a set and a test per key, cheaper than a `RoaringBitmap` (ROADMAP 15.2.44).
    Plain(Vec<u64>),
    /// Otherwise: a damaged footer's `doc_count` could ask a plain bitmap for 512 MiB, and a small graph can hold more
    /// keys than that while the walk stops at its second (a repeated docid).
    Roaring(RoaringBitmap),
}

impl Docids {
    /// The set for a walk over `keys` keys whose docids are below `doc_count`, in a segment of `segment_len` bytes:
    /// plain when the map holds at least `doc_count` keys (else it is damaged, and its check fails either way) and
    /// the bitmap, `doc_count / 8` bytes, is no larger than the segment, whose bytes the process already holds.
    // `vec![0; words]` would abort the process when the allocation fails; a reservation that fails falls back instead.
    #[allow(clippy::slow_vector_initialization)]
    fn new(doc_count: u32, keys: u64, segment_len: usize) -> Self {
        let words = usize_from_u32(doc_count.div_ceil(64));
        let fits = words
            .checked_mul(8)
            .is_some_and(|bytes| bytes <= segment_len);
        let mut plain = Vec::new();
        if u64::from(doc_count) <= keys && fits && plain.try_reserve_exact(words).is_ok() {
            plain.resize(words, 0_u64);
            Self::Plain(plain)
        } else {
            Self::Roaring(RoaringBitmap::new())
        }
    }

    /// Adds `docid`, below `doc_count`; whether it was new.
    fn insert(&mut self, docid: u32) -> bool {
        match self {
            Self::Plain(words) => {
                let Some(word) = words.get_mut(usize_from_u32(docid / 64)) else {
                    return false;
                };
                let bit = 1_u64.wrapping_shl(docid % 64);
                let new = *word & bit == 0;
                *word |= bit;
                new
            }
            Self::Roaring(set) => set.insert(docid),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod docids_tests {
    use super::Docids;

    /// ROADMAP 15.2.44: a plain bitmap only when the map holds at least `doc_count` keys and the bitmap is no larger
    /// than the segment; a footer claiming `u32::MAX` documents over a map of astronomically many keys (a small graph
    /// can hold them) in a 4 KiB segment gets the `RoaringBitmap`, which allocates as docids arrive.
    #[test]
    fn a_plain_bitmap_only_when_the_map_and_the_segment_can_back_it() {
        let plain = |d: &Docids| matches!(d, Docids::Plain(_));
        assert!(plain(&Docids::new(1000, 1000, 1 << 20)));
        assert!(plain(&Docids::new(1000, 5000, 128)));
        assert!(!plain(&Docids::new(1000, 999, 1 << 20)), "fewer keys");
        assert!(
            !plain(&Docids::new(1000, 1000, 127)),
            "a bitmap larger than the segment"
        );
        assert!(
            !plain(&Docids::new(u32::MAX, u64::MAX, 4096)),
            "a damaged footer's doc_count"
        );
        assert!(plain(&Docids::new(0, 0, 0)));
        for mut set in [Docids::new(130, 130, 1 << 20), Docids::new(130, 0, 0)] {
            assert!(set.insert(0) && set.insert(64) && set.insert(129));
            assert!(!set.insert(64) && !set.insert(0) && !set.insert(129));
            assert!(set.insert(63));
        }
    }
}
