//! Segments: the immutable unit of the index (SPEC §5).
//!
//! A [`SegmentBuilder`] accumulates documents in memory (ROADMAP 5.1); a [`SegmentWriter`] turns it into the bytes
//! of one segment: sections, then a footer (SPEC §5.1, §5.3, ROADMAP 5.2). The output is deterministic: the same
//! documents, in the same order, with the same [`SegmentMeta`] and [`WriteOptions`], give the same bytes.
//!
//! ```
//! use persia_analysis::AnalyzerRegistry;
//! use persia_engine::document::{Document, Value};
//! use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
//! use persia_engine::segment::{SegmentBuilder, SegmentMeta, SegmentWriter};
//!
//! let schema = SchemaBuilder::new("products")
//!     .field("brand", FieldKind::Keyword(KeywordOptions::default()))
//!     .build()?;
//! let brand = schema.field("brand").map(|f| f.id()).ok_or("no field")?;
//! let mut builder = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
//! builder.add(&Document::new("p1").with(brand, Value::String("acme".into())))?;
//!
//! let meta = SegmentMeta { segment_id: 7, created_at: 0, merge_generation: 0 };
//! let bytes = SegmentWriter::new(&builder, meta).finish()?;
//! assert_eq!(&bytes[bytes.len() - 4..], b"PSEG");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub(crate) mod arena;
pub(crate) mod builder;
mod kind;
pub(crate) mod norms;
pub(crate) mod pairs;
mod read;
pub(crate) use read::FIRST_READ_LEN;
pub(crate) use read::ListsAhead;
#[cfg(test)]
pub(crate) use read::ahead_testing;
pub(crate) use read::prefix_successor;
pub(crate) use read::thread_source_reads;
mod write;

pub use builder::{MAX_DOCS, MAX_TERM_LEN, POSITION_GAP, SegmentBuilder};
pub use kind::{SEGMENT_FIELD, SectionKind};
pub use pairs::{BLOCK_PAIRS, BlockPair, covered};
pub use read::{
    BlockCache, BlockMax, BoolColumn, CacheStats, FieldStats, KeyBlock, KeywordColumn,
    KeywordCursor, KeywordOrds, Norms, NormsCursor, NumericColumn, NumericCursor, NumericKeys,
    Overlap, Postings, ReadError, SectionInfo, Segment, SegmentCorruption, SegmentRanges,
    StreamInfo, TermIndex, TermInfo, TermStream, Tombstones, UnsupportedSegment,
};
pub use write::{
    FOOTER_MAGIC, FORMAT_MAJOR, FORMAT_MINOR, INCOMPAT_SKIP_PAIRS, MAX_FOOTER_LEN, SegmentMeta,
    SegmentWriter, WriteOptions,
};

use crate::document::DocumentError;
use crate::schema::FieldId;

/// The length a field of `len` tokens is scored with: its one-byte norm (SPEC §5.3.4), decoded. Exactly `len` below
/// 40; up to `2^31 − 1`, rounded down by less than an eighth. Longer lengths all share the last code, the score of
/// `2^31 − 1` rounded down (no document gets near them, SPEC §6.4.1). Never above `len`, and longer fields never
/// score as shorter ones.
///
/// ```
/// use persia_engine::segment::scored_length;
///
/// assert_eq!(scored_length(39), 39);
/// assert_eq!(scored_length(100), 96);
/// ```
pub fn scored_length(len: u32) -> u32 {
    norms::decode(norms::encode(len))
}

/// Why a segment could not be built or written.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SegmentError {
    /// A `text` field names an analyzer version the registry does not have.
    #[error("field {field}: unknown analyzer {analyzer}")]
    UnknownAnalyzer {
        /// The field.
        field: String,
        /// The analyzer, as `name@version`.
        analyzer: String,
    },
    /// The document breaks a rule of the schema (SPEC §6.4.1).
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// The segment already holds a document with this id.
    #[error("duplicate document id {id:?}")]
    DuplicateId {
        /// The id.
        id: String,
    },
    /// The segment holds as many documents as it may (SPEC §5.4).
    #[error("segment is full ({max_docs} documents)")]
    Full {
        /// The limit.
        max_docs: u32,
    },
    /// A segment needs at least one document.
    #[error("segment has no documents")]
    Empty,
    /// The analyzer of a `text` field produced a token longer than [`MAX_TERM_LEN`] bytes (SPEC §5.3.1); the document
    /// is rejected.
    #[error("field {field}: a token of {len} bytes, at most {MAX_TERM_LEN}")]
    TermTooLong {
        /// The field.
        field: FieldId,
        /// The token's length in bytes.
        len: usize,
    },
    /// An internal count or offset would overflow: the builder holds more than a segment can address.
    #[error("too many {what} for one segment")]
    TooLarge {
        /// What overflowed.
        what: &'static str,
    },
    /// An invariant of the builder did not hold while writing: a bug, reported rather than written as a corrupt
    /// segment.
    #[error("internal error: {what}")]
    Internal {
        /// What did not hold.
        what: &'static str,
    },
    /// A section encoder rejected its input: invalid [`WriteOptions`], or a bug.
    #[error(transparent)]
    Encode(#[from] persia_format::EncodeError),
}
