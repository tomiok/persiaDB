//! Collection statistics: the `N`, `df` and `avglen` BM25F scores with (SPEC §7.2, ROADMAP 7.2).
//!
//! They are collection-level: summed over every segment of a snapshot, deleted documents included until a merge
//! drops them (SPEC §5.5), plus the memtable's live documents. A [`StatisticsProvider`] gives them to the scorer
//! ([`crate::score`]); [`SegmentStatistics`] is the part of a snapshot's segments, computed once per snapshot
//! ([`crate::db::CollectionSnapshot::statistics`]), and [`SearchStatistics`] adds a memtable view to it. A provider
//! that sums them across shards (`global_stats`, SPEC §11.5, ROADMAP M13) implements the same trait.
//!
//! ```
//! use std::sync::Arc;
//! use persia_analysis::AnalyzerRegistry;
//! use persia_engine::document::{Document, Value};
//! use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
//! use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
//! use persia_engine::stats::{SegmentStatistics, StatisticsProvider};
//! use persia_format::ByteSource;
//!
//! let schema = SchemaBuilder::new("c").field("body", FieldKind::Text(TextOptions::default())).build()?;
//! let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
//! let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
//! b.add(&Document::new("a").with(body, Value::String("red shoes".into())))?;
//! b.add(&Document::new("b").with(body, Value::String("red red hat on sale".into())))?;
//! let meta = SegmentMeta { segment_id: 1, created_at: 0, merge_generation: 0 };
//! let segment = Segment::open(ByteSource::new(SegmentWriter::new(&b, meta).finish()?.into()), &schema)?;
//!
//! let stats = SegmentStatistics::new(&Arc::new(schema), &[Arc::new(segment)]);
//! assert_eq!(stats.doc_count(), 2);
//! assert_eq!(stats.field(body).avglen(), 3.5);
//! assert_eq!((stats.df(body, b"red")?, stats.df(body, b"blue")?), (2, 0));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use crate::memtable::MemtableView;
use crate::schema::{CollectionSchema, FieldId, FieldType};
use crate::segment::{FieldStats, ReadError, Segment, TermInfo, thread_source_reads};
use crate::view::SearchView;

/// Approximate bytes of memory the `df` cache of a [`SegmentStatistics`] holds at most; past it, `df` is summed on
/// each call.
const DF_CACHE_BYTES: usize = 4 << 20;
/// What an entry of the cache costs besides its term's bytes and its term infos: the boxed key's header, the `df`,
/// the infos' `Arc` header, and hash-table slack.
const DF_ENTRY_OVERHEAD: usize = 64;

/// What one segment's slot of an entry's term infos costs ([`TermInfos`]: the instance token and the info).
const INFO_SLOT_BYTES: usize = size_of::<(u64, Option<TermInfo>)>();

/// A term's [`TermInfo`] in each segment of a snapshot, read once when the statistics summed its `df` and carried
/// by the plan to the views, so a segment's view opens the term's postings without looking the term up again in
/// its dictionary (ROADMAP 15.2.24). One slot per segment, in the statistics' segment order: the segment's instance
/// token (`Segment::instance`, crate-private) and its info, `None` when the segment lacks the term. A view of a segment
/// that is not among them (another snapshot's) finds no slot and looks the term up itself.
#[derive(Debug, Clone)]
pub struct TermInfos(Arc<[(u64, Option<TermInfo>)]>);

impl TermInfos {
    /// The slot of the segment with instance token `instance`, if the infos cover it. A linear scan: a plan asks
    /// once per term per view, over as many slots as segments (six to thirteen on the benchmarks), which costs
    /// less than handing each view its index in the statistics' order would; worth revisiting past a few hundred
    /// segments.
    pub(crate) fn for_segment(&self, instance: u64) -> Option<&Option<TermInfo>> {
        self.0
            .iter()
            .find(|(owner, _)| *owner == instance)
            .map(|(_, info)| info)
    }

    /// The slots, in the statistics' segment order: each segment's instance token and its info, `None` where the
    /// segment lacks the term.
    pub fn slots(&self) -> &[(u64, Option<TermInfo>)] {
        &self.0
    }
}

/// The statistics of one `text` or `keyword` field over a collection (SPEC §5.1, §7.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldTotals {
    /// Documents with at least one token (`text`) or value (`keyword`) in the field.
    pub docs_with_field: u64,
    /// Sum of their field lengths (SPEC §5.3.4).
    pub sum_field_len: u64,
}

impl FieldTotals {
    /// `avglen_f` of SPEC §7.2: the mean length of the field over the documents that have it; 1 when none has it
    /// (no document then holds one of its terms, so it only shapes score bounds).
    pub fn avglen(&self) -> f64 {
        // Int to float on purpose: counts far below 2^53 convert exactly, and a rounded mean is still a mean.
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
        let avg = self.sum_field_len as f64 / self.docs_with_field as f64;
        if avg.is_finite() && avg > 0.0 {
            avg
        } else {
            1.0
        }
    }

    fn add(self, stats: FieldStats) -> Self {
        Self {
            docs_with_field: self
                .docs_with_field
                .saturating_add(u64::from(stats.docs_with_field)),
            sum_field_len: self.sum_field_len.saturating_add(stats.sum_field_len),
        }
    }
}

/// The collection statistics BM25F scores with (SPEC §7.2): local to a snapshot, or global across shards (M13).
pub trait StatisticsProvider {
    /// `N`: the collection's documents, deleted ones included until a merge drops them (SPEC §7.2).
    fn doc_count(&self) -> u64;

    /// The totals of a `text` or `keyword` field; zero for another field or one no document has.
    fn field(&self, field: FieldId) -> FieldTotals;

    /// `df`: the documents holding `term` in `field`, counted as [`Self::doc_count`] counts them.
    ///
    /// # Errors
    /// [`ReadError::UnknownField`] or [`ReadError::FieldType`] for a field that is not a `text` or `keyword` field;
    /// a corruption of a source.
    fn df(&self, field: FieldId, term: &[u8]) -> Result<u64, ReadError>;

    /// As [`Self::df`], for a term a `prefix` or `fuzzy` ranks while it expands (SPEC §7.1, ROADMAP 7.4.14): most of
    /// them lose the `max_expansions` cap, so a cache does not keep the answer ([`Self::expansion_kept`] keeps the
    /// winners). `counts` are what the views' own term walks counted ([`TermCounts`]): a provider that sums the same
    /// views adds those counts instead of looking the term up in each view again (ROADMAP 7.4.15).
    ///
    /// # Errors
    /// As [`Self::df`].
    fn expansion_df(
        &self,
        field: FieldId,
        term: &[u8],
        _counts: TermCounts<'_>,
    ) -> Result<u64, ReadError> {
        self.df(field, term)
    }

    /// An expansion kept `term`: a provider with a cache may keep its `df` now, as [`Self::df`] would.
    ///
    /// # Errors
    /// As [`Self::df`].
    fn expansion_kept(&self, _field: FieldId, _term: &[u8]) -> Result<(), ReadError> {
        Ok(())
    }

    /// The term's [`TermInfo`] per segment of this provider, as [`Self::df`] read them (ROADMAP 15.2.24), for the
    /// plan to carry to the views; `None` from a provider that has no segments' infos at hand (the default), and
    /// the views look the term up themselves.
    ///
    /// # Errors
    /// As [`Self::df`].
    fn term_infos(&self, _field: FieldId, _term: &[u8]) -> Result<Option<TermInfos>, ReadError> {
        Ok(None)
    }

    /// [`Self::df`] and [`Self::term_infos`] of a term in one call: a provider that reads both from one lookup
    /// (the segment statistics) walks its segments once past its cache's cap, where two calls would walk twice.
    ///
    /// # Errors
    /// As [`Self::df`].
    fn term_entry(
        &self,
        field: FieldId,
        term: &[u8],
    ) -> Result<(u64, Option<TermInfos>), ReadError> {
        Ok((self.df(field, term)?, self.term_infos(field, term)?))
    }

    /// Whether a search of this provider's sources read a block from them (missed their block cache) since the last
    /// call, which the call then forgets (ROADMAP 15.2.49). A plan asks before it plans: when the searches before it
    /// were reading from the sources, its own search is about to, and asks for its blocks ahead (SPEC §10.6,
    /// ADR-0073 amended). A provider that says yes also asks for a term's records ahead in the lookups that follow.
    /// `false`, the default, from a provider that reads through no block cache: its plans ask only when their own
    /// planning misses.
    fn take_missed(&self) -> bool {
        false
    }
}

/// A memtable view's live `df` of a term, as its [`SearchView::terms`] counted it while an expansion walked it
/// ([`StatisticsProvider::expansion_df`]). Only the engine's own walk makes one, so a provider can trust the count it
/// carries for its view.
#[derive(Debug, Clone, Copy)]
pub struct MemtableDf<'a> {
    view: &'a MemtableView,
    df: u32,
}

impl<'a> MemtableDf<'a> {
    /// `df`, as `view`'s term walk counted it.
    pub(crate) fn new(view: &'a MemtableView, df: u32) -> Self {
        Self { view, df }
    }

    /// The view that counted it.
    pub fn view(&self) -> &'a MemtableView {
        self.view
    }

    /// Its live documents holding the term.
    pub fn df(&self) -> u32 {
        self.df
    }
}

/// The `df` of a term summed over the segments a merged term walk listed it in, and those segments: each segment's
/// count from its own walk ([`SearchView::terms`]: every document holding it, deleted ones included, as [`Self::df`]
/// of a [`SegmentStatistics`] counts). A walked segment that does not list a term in range holds none of it. It is the
/// count of the field the expansion walks; only the engine's walk makes one, for the term it passes it with.
#[derive(Debug, Clone, Copy)]
pub struct SegmentsDf<'a> {
    segments: &'a [&'a Segment],
    df: u64,
}

impl<'a> SegmentsDf<'a> {
    /// `df` over `segments`, as their walks counted it.
    pub(crate) fn new(segments: &'a [&'a Segment], df: u64) -> Self {
        Self { segments, df }
    }

    /// The segments walked, in walk order.
    #[cfg(test)]
    pub(crate) fn segments(&self) -> &'a [&'a Segment] {
        self.segments
    }

    /// The documents holding the term in the segments the walk listed it in.
    pub fn df(&self) -> u64 {
        self.df
    }

    /// Whether the walk covered exactly `segments`, in that order: its count is then their `df`.
    fn covers(&self, segments: &[Arc<Segment>]) -> bool {
        self.segments.len() == segments.len()
            && self
                .segments
                .iter()
                .zip(segments)
                .all(|(walked, ours)| core::ptr::eq(*walked, Arc::as_ptr(ours)))
    }
}

/// What the views' own term walks counted of a term an expansion ranks ([`StatisticsProvider::expansion_df`],
/// ROADMAP 7.4.14, 7.4.15): the memtable view's live documents holding it, and the segments' documents. Only the
/// engine's merged walk makes counts, so a provider can trust them for the views they name; the default names none.
#[derive(Debug, Clone, Copy, Default)]
pub struct TermCounts<'a> {
    memtable: Option<MemtableDf<'a>>,
    segments: Option<SegmentsDf<'a>>,
}

impl<'a> TermCounts<'a> {
    /// The counts of a walk of `memtable` and `segments`.
    pub(crate) fn new(memtable: Option<MemtableDf<'a>>, segments: Option<SegmentsDf<'a>>) -> Self {
        Self { memtable, segments }
    }

    /// The memtable view's count, when one was walked.
    pub fn memtable(&self) -> Option<MemtableDf<'a>> {
        self.memtable
    }

    /// The segments' count, when the walk knows which segments it covered.
    pub fn segments(&self) -> Option<SegmentsDf<'a>> {
        self.segments
    }
}

/// The statistics of a snapshot's segments: `N` and the field totals summed once, `df` summed on demand and cached
/// (ROADMAP 7.2.1). Segments are immutable, so they stay valid as long as the snapshot.
#[derive(Debug)]
pub struct SegmentStatistics {
    schema: Arc<CollectionSchema>,
    segments: Vec<Arc<Segment>>,
    doc_count: u64,
    fields: BTreeMap<FieldId, FieldTotals>,
    df: RwLock<DfCache>,
    /// Whether a search of these segments read a block from its source (missed the block cache) since the last
    /// [`StatisticsProvider::take_missed`] ([`Self::note_missed`], ROADMAP 15.2.49).
    missed: AtomicBool,
    /// Whether the last [`StatisticsProvider::take_missed`] heard of a miss: the lookups that follow ask for the
    /// term's record in every segment before they read the first. Searches planning at once may flip either flag
    /// under each other: a hint more or less.
    ahead: AtomicBool,
}

#[derive(Debug)]
struct DfCache {
    terms: HashMap<FieldId, HashMap<Box<[u8]>, Cached>>,
    /// Approximate memory held: per entry, its term's bytes, [`DF_ENTRY_OVERHEAD`] and [`INFO_SLOT_BYTES`] per
    /// segment.
    bytes: usize,
    cap: usize,
}

/// One entry of the cache: a term's `df` over the segments, and the infos it was summed from (ROADMAP 15.2.24).
#[derive(Debug, Clone)]
struct Cached {
    df: u64,
    infos: TermInfos,
}

impl SegmentStatistics {
    /// The statistics of `segments`, opened with `schema` (a collection snapshot's segments and schema).
    pub fn new(schema: &Arc<CollectionSchema>, segments: &[Arc<Segment>]) -> Self {
        Self::with_cache_cap(schema, segments, DF_CACHE_BYTES)
    }

    fn with_cache_cap(
        schema: &Arc<CollectionSchema>,
        segments: &[Arc<Segment>],
        cap: usize,
    ) -> Self {
        let mut doc_count = 0_u64;
        let mut fields = BTreeMap::<FieldId, FieldTotals>::new();
        for segment in segments {
            debug_assert!(
                segment.schema().hash() == schema.hash(),
                "a segment opened with another schema"
            );
            doc_count = doc_count.saturating_add(u64::from(segment.doc_count()));
            for field in schema.fields() {
                if let Some(stats) = segment.field_stats(field.id()) {
                    let totals = fields.entry(field.id()).or_default();
                    *totals = totals.add(stats);
                }
            }
        }
        Self {
            schema: Arc::clone(schema),
            segments: segments.to_vec(),
            doc_count,
            fields,
            df: RwLock::new(DfCache {
                terms: HashMap::new(),
                bytes: 0,
                cap,
            }),
            missed: AtomicBool::new(false),
            ahead: AtomicBool::new(false),
        }
    }

    /// Tells the statistics that a search of these segments read a block from its source: one of its own reads, on
    /// its own threads, missed the block cache (ROADMAP 15.2.49, ADR-0073 amended). The next plan made from these
    /// statistics hears of it ([`StatisticsProvider::take_missed`]) and asks for its blocks before its first read.
    /// A merge, a document read and a search of another collection tell nothing.
    pub(crate) fn note_missed(&self) {
        // No write when it is told already: searches of one snapshot share the line.
        if !self.missed.load(Ordering::Relaxed) {
            self.missed.store(true, Ordering::Relaxed);
        }
    }

    /// Checks `field` is a `text` or `keyword` field of the schema, as a segment's `terms` does, so the answer does
    /// not depend on how many segments there are.
    fn check_field(&self, field: FieldId) -> Result<(), ReadError> {
        let f = self
            .schema
            .field_by_id(field)
            .ok_or(ReadError::UnknownField { field })?;
        match f.field_type() {
            FieldType::Text | FieldType::Keyword => Ok(()),
            field_type => Err(ReadError::FieldType {
                field,
                field_type,
                what: "terms",
            }),
        }
    }

    /// The cached entry of `term` in `field`, if any.
    fn cached(&self, field: FieldId, term: &[u8]) -> Option<Cached> {
        // A poisoned lock only means another reader panicked mid-insert; the map itself is consistent.
        self.df
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .terms
            .get(&field)
            .and_then(|terms| terms.get(term).cloned())
    }

    /// The term's `df` summed over the segments, keeping nothing: for an expansion's candidates, which the cache
    /// does not take ([`StatisticsProvider::expansion_df`]) and which [`Self::lookup`]'s slots would allocate for.
    fn sum_df(&self, field: FieldId, term: &[u8]) -> Result<u64, ReadError> {
        let mut df = 0_u64;
        for segment in &self.segments {
            if let Some(info) = segment.terms(field)?.get(term)? {
                df = df.saturating_add(u64::from(info.df()));
            }
        }
        Ok(df)
    }

    /// The term's info in each segment, once, and its `df` summed from them.
    fn lookup(&self, field: FieldId, term: &[u8]) -> Result<Cached, ReadError> {
        let mut df = 0_u64;
        let mut slots = Vec::with_capacity(self.segments.len());
        // The term's record is read in each segment in turn, each read waiting for its source when the block cache
        // does not hold the record's block. Once a read has missed, the records are asked for ahead, all at once
        // (ROADMAP 15.2.49, ADR-0073 amended): every segment's before the first read when the searches before this
        // one were missing ([`StatisticsProvider::take_missed`]), else the later segments' at the first read of this
        // lookup that misses. Hints only: this loop reads and reports as it did.
        let mut ahead = self.ahead.load(Ordering::Relaxed);
        if ahead {
            for segment in &self.segments {
                segment.advise_term_info(field, term);
            }
        }
        for (i, segment) in self.segments.iter().enumerate() {
            // This thread's misses: the lookup's own read, whatever other threads read meanwhile.
            let misses = thread_source_reads();
            let info = segment.terms(field)?.get(term)?;
            if !ahead && thread_source_reads() != misses {
                ahead = true;
                for later in self.segments.iter().skip(i.saturating_add(1)) {
                    later.advise_term_info(field, term);
                }
            }
            if let Some(info) = &info {
                df = df.saturating_add(u64::from(info.df()));
            }
            slots.push((segment.instance(), info));
        }
        Ok(Cached {
            df,
            infos: TermInfos(slots.into()),
        })
    }

    /// Looks `term` up and keeps the entry under the cap, as [`StatisticsProvider::df`] does.
    fn lookup_and_keep(&self, field: FieldId, term: &[u8]) -> Result<Cached, ReadError> {
        let entry = self.lookup(field, term)?;
        let mut cache = self.df.write().unwrap_or_else(PoisonError::into_inner);
        let bytes = cache
            .bytes
            .saturating_add(term.len())
            .saturating_add(DF_ENTRY_OVERHEAD)
            .saturating_add(self.segments.len().saturating_mul(INFO_SLOT_BYTES));
        if bytes <= cache.cap
            && cache
                .terms
                .entry(field)
                .or_default()
                .insert(term.into(), entry.clone())
                .is_none()
        {
            cache.bytes = bytes;
        }
        Ok(entry)
    }
}

impl StatisticsProvider for SegmentStatistics {
    fn doc_count(&self) -> u64 {
        self.doc_count
    }

    fn field(&self, field: FieldId) -> FieldTotals {
        self.fields.get(&field).copied().unwrap_or_default()
    }

    fn df(&self, field: FieldId, term: &[u8]) -> Result<u64, ReadError> {
        self.check_field(field)?;
        if let Some(entry) = self.cached(field, term) {
            return Ok(entry.df);
        }
        Ok(self.lookup_and_keep(field, term)?.df)
    }

    fn term_infos(&self, field: FieldId, term: &[u8]) -> Result<Option<TermInfos>, ReadError> {
        self.check_field(field)?;
        if let Some(entry) = self.cached(field, term) {
            return Ok(Some(entry.infos));
        }
        Ok(Some(self.lookup_and_keep(field, term)?.infos))
    }

    fn term_entry(
        &self,
        field: FieldId,
        term: &[u8],
    ) -> Result<(u64, Option<TermInfos>), ReadError> {
        self.check_field(field)?;
        let entry = match self.cached(field, term) {
            Some(entry) => entry,
            None => self.lookup_and_keep(field, term)?,
        };
        Ok((entry.df, Some(entry.infos)))
    }

    fn expansion_df(
        &self,
        field: FieldId,
        term: &[u8],
        counts: TermCounts<'_>,
    ) -> Result<u64, ReadError> {
        self.check_field(field)?;
        // The walk counted every one of these segments: its sum is the answer, with no lookup (ROADMAP 7.4.15).
        if let Some(walked) = counts.segments
            && walked.covers(&self.segments)
        {
            return Ok(walked.df);
        }
        // Read from the cache, never added to it: a term that loses the cap would take the place of one a later
        // search asks again.
        match self.cached(field, term) {
            Some(entry) => Ok(entry.df),
            None => self.sum_df(field, term),
        }
    }

    fn expansion_kept(&self, field: FieldId, term: &[u8]) -> Result<(), ReadError> {
        self.df(field, term).map(drop)
    }

    /// Whether a search of these segments read from its source since the last call
    /// (`SegmentStatistics::note_missed`). Loads only when nothing was told and nothing changes: a search whose
    /// blocks are cached writes to no shared line.
    fn take_missed(&self) -> bool {
        let missed = self.missed.load(Ordering::Relaxed);
        if missed {
            self.missed.store(false, Ordering::Relaxed);
        }
        if self.ahead.load(Ordering::Relaxed) != missed {
            self.ahead.store(missed, Ordering::Relaxed);
        }
        missed
    }
}

/// A snapshot's [`SegmentStatistics`] plus a view of its memtable: what a search over both scores with (SPEC §7.2,
/// §7.3). The memtable counts its live documents, as the segment it flushes to will.
#[derive(Debug, Clone, Copy)]
pub struct SearchStatistics<'a> {
    segments: &'a SegmentStatistics,
    memtable: &'a MemtableView,
}

impl<'a> SearchStatistics<'a> {
    /// `segments`' statistics with `memtable`'s added.
    pub fn new(segments: &'a SegmentStatistics, memtable: &'a MemtableView) -> Self {
        Self { segments, memtable }
    }
}

impl StatisticsProvider for SearchStatistics<'_> {
    fn doc_count(&self) -> u64 {
        self.segments
            .doc_count()
            .saturating_add(u64::from(self.memtable.live_count()))
    }

    fn field(&self, field: FieldId) -> FieldTotals {
        let totals = self.segments.field(field);
        match self.memtable.field_stats(field) {
            Some(stats) => totals.add(stats),
            None => totals,
        }
    }

    fn df(&self, field: FieldId, term: &[u8]) -> Result<u64, ReadError> {
        let segments = self.segments.df(field, term)?;
        // Its live documents only, as its postings.
        let memtable = u64::from(self.memtable.df(field, term)?);
        Ok(segments.saturating_add(memtable))
    }

    fn expansion_df(
        &self,
        field: FieldId,
        term: &[u8],
        counts: TermCounts<'_>,
    ) -> Result<u64, ReadError> {
        let segments =
            self.segments
                .expansion_df(field, term, TermCounts::new(None, counts.segments))?;
        // The walk's count, when it is this view's: the same live documents `MemtableView::df` would walk again.
        let memtable = match counts.memtable {
            Some(m) if m.view.is_same_view(self.memtable) => m.df,
            _ => self.memtable.df(field, term)?,
        };
        Ok(segments.saturating_add(u64::from(memtable)))
    }

    fn expansion_kept(&self, field: FieldId, term: &[u8]) -> Result<(), ReadError> {
        self.segments.expansion_kept(field, term)
    }

    /// The segments' infos; the memtable view looks its own terms up (its index is in memory).
    fn term_infos(&self, field: FieldId, term: &[u8]) -> Result<Option<TermInfos>, ReadError> {
        self.segments.term_infos(field, term)
    }

    fn term_entry(
        &self,
        field: FieldId,
        term: &[u8],
    ) -> Result<(u64, Option<TermInfos>), ReadError> {
        let (segments, infos) = self.segments.term_entry(field, term)?;
        let memtable = u64::from(self.memtable.df(field, term)?);
        Ok((segments.saturating_add(memtable), infos))
    }

    /// The segments': the memtable reads no block.
    fn take_missed(&self) -> bool {
        self.segments.take_missed()
    }
}

#[cfg(test)]
mod tests {
    use persia_analysis::AnalyzerRegistry;
    use persia_format::ByteSource;

    use super::*;
    use crate::document::{Document, Value};
    use crate::schema::{FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
    use crate::segment::{SegmentBuilder, SegmentMeta, SegmentWriter};

    fn collection() -> (Arc<CollectionSchema>, Arc<Segment>) {
        let schema = SchemaBuilder::new("c")
            .field("body", FieldKind::Text(TextOptions::default()))
            .field("tag", FieldKind::Keyword(KeywordOptions::default()))
            .field("n", FieldKind::I64 { stored: false })
            .build()
            .unwrap();
        let body = schema.field("body").unwrap().id();
        let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
        for (id, text) in [("a", "aa bb"), ("b", "bb cc"), ("c", "cc dd")] {
            b.add(&Document::new(id).with(body, Value::String(text.into())))
                .unwrap();
        }
        let meta = SegmentMeta {
            segment_id: 1,
            created_at: 0,
            merge_generation: 0,
        };
        let bytes = SegmentWriter::new(&b, meta).finish().unwrap();
        let segment = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();
        (Arc::new(schema), Arc::new(segment))
    }

    #[test]
    fn the_cache_stops_at_its_cap_and_answers_stay_right() {
        let (schema, segment) = collection();
        let body = schema.field("body").unwrap().id();
        // Room for two entries of two-byte terms, each with one segment's info slot.
        let cap = 2 * (2 + DF_ENTRY_OVERHEAD + INFO_SLOT_BYTES);
        let stats = SegmentStatistics::with_cache_cap(&schema, &[segment], cap);
        let expected = [("aa", 1), ("bb", 2), ("cc", 2), ("dd", 1), ("ee", 0)];
        for _ in 0..2 {
            for (term, df) in expected {
                assert_eq!(stats.df(body, term.as_bytes()).unwrap(), df, "{term}");
                // Past the cap too, the infos are the segment's own (ROADMAP 15.2.24), with the same `df`.
                let infos = stats.term_infos(body, term.as_bytes()).unwrap().unwrap();
                let slots = infos.slots();
                assert_eq!(slots.len(), 1, "{term}");
                assert_eq!(
                    slots[0].1.as_ref().map_or(0, |i| u64::from(i.df())),
                    df,
                    "{term}"
                );
                let (entry_df, entry_infos) = stats.term_entry(body, term.as_bytes()).unwrap();
                assert_eq!(entry_df, df, "{term}");
                assert_eq!(entry_infos.unwrap().slots().len(), 1, "{term}");
            }
        }
        let cache = stats.df.read().unwrap();
        let entries: usize = cache.terms.values().map(HashMap::len).sum();
        assert_eq!((entries, cache.bytes), (2, cap));
    }

    fn cached_terms(stats: &SegmentStatistics) -> Vec<Vec<u8>> {
        let cache = stats.df.read().unwrap();
        let mut terms: Vec<Vec<u8>> = cache
            .terms
            .values()
            .flat_map(|t| t.keys().map(|k| k.to_vec()))
            .collect();
        terms.sort();
        terms
    }

    /// ROADMAP 7.4.14: an expansion's `df` reads the cache but does not fill it; a kept term does.
    #[test]
    fn an_expansion_fills_the_cache_with_kept_terms_only() {
        let (schema, segment) = collection();
        let body = schema.field("body").unwrap().id();
        let stats = SegmentStatistics::new(&schema, &[segment]);
        assert_eq!(
            stats
                .expansion_df(body, b"bb", TermCounts::default())
                .unwrap(),
            2
        );
        assert_eq!(
            stats
                .expansion_df(body, b"aa", TermCounts::default())
                .unwrap(),
            1
        );
        assert_eq!(cached_terms(&stats), Vec::<Vec<u8>>::new());
        stats.expansion_kept(body, b"bb").unwrap();
        assert_eq!(cached_terms(&stats), [b"bb".to_vec()]);
        // Read from the cache once there.
        assert_eq!(
            stats
                .expansion_df(body, b"bb", TermCounts::default())
                .unwrap(),
            2
        );
        // The field is checked as `df` checks it.
        let n = schema.field("n").unwrap().id();
        assert!(matches!(
            stats.expansion_df(n, b"x", TermCounts::default()),
            Err(ReadError::FieldType { .. })
        ));
        assert!(matches!(
            stats.expansion_kept(n, b"x"),
            Err(ReadError::FieldType { .. })
        ));
    }

    /// The memtable's count from its own walk is added, not counted again, but only for this statistics' view.
    #[test]
    fn an_expansion_adds_the_memtable_count_of_the_same_view_only() {
        let (schema, segment) = collection();
        let body = schema.field("body").unwrap().id();
        let segments = SegmentStatistics::new(&schema, &[segment]);
        let mut mem =
            crate::memtable::Memtable::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
        mem.put(&Document::new("m").with(body, Value::String("bb".into())))
            .unwrap();
        let view = mem.view();
        let stats = SearchStatistics::new(&segments, &view);
        assert_eq!(
            stats
                .expansion_df(body, b"bb", TermCounts::default())
                .unwrap(),
            3
        );
        let cloned = view.clone();
        // A count the walk gave this view is taken as it is (here a made-up 7, to see it used).
        let given = |view| TermCounts::new(Some(MemtableDf::new(view, 7)), None);
        assert_eq!(stats.expansion_df(body, b"bb", given(&view)).unwrap(), 9);
        assert_eq!(stats.expansion_df(body, b"bb", given(&cloned)).unwrap(), 9);
        // Another view (a later cutoff, or another memtable) is counted here.
        mem.put(&Document::new("m2").with(body, Value::String("bb".into())))
            .unwrap();
        let later = mem.view();
        assert_eq!(stats.expansion_df(body, b"bb", given(&later)).unwrap(), 3);
        let other = crate::memtable::Memtable::new(&schema, &AnalyzerRegistry::builtin())
            .unwrap()
            .view();
        assert_eq!(stats.expansion_df(body, b"bb", given(&other)).unwrap(), 3);
        stats.expansion_kept(body, b"bb").unwrap();
        assert_eq!(cached_terms(&segments), [b"bb".to_vec()]);
    }

    /// ROADMAP 7.4.15: a walk's segment count is the answer when it covered exactly these segments, in order; any
    /// other walk is looked up here. The made-up 7 shows which was used.
    #[test]
    fn an_expansion_takes_the_segments_count_of_the_same_segments_only() {
        let (schema, a) = collection();
        let (_, b) = collection();
        let body = schema.field("body").unwrap().id();
        let stats = SegmentStatistics::new(&schema, &[Arc::clone(&a), Arc::clone(&b)]);
        let walked = |segments: &[&Segment]| {
            stats.expansion_df(
                body,
                b"bb",
                TermCounts::new(None, Some(SegmentsDf::new(segments, 7))),
            )
        };
        assert_eq!(walked(&[&a, &b]).unwrap(), 7);
        // Fewer, other or reordered segments: summed here (bb is in two documents of each).
        assert_eq!(walked(&[&a]).unwrap(), 4);
        assert_eq!(walked(&[&b, &a]).unwrap(), 4);
        assert_eq!(walked(&[&a, &a]).unwrap(), 4);
        assert_eq!(walked(&[]).unwrap(), 4);
        // Still the field is checked first, and nothing enters the cache.
        let n = schema.field("n").unwrap().id();
        let ab: [&Segment; 2] = [&a, &b];
        let counts = TermCounts::new(None, Some(SegmentsDf::new(&ab, 7)));
        assert!(matches!(
            stats.expansion_df(n, b"bb", counts),
            Err(ReadError::FieldType { .. })
        ));
        assert_eq!(cached_terms(&stats), Vec::<Vec<u8>>::new());
        // A search over the segments and a memtable passes the segment part on.
        let mem = crate::memtable::Memtable::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
        let view = mem.view();
        let search = SearchStatistics::new(&stats, &view);
        let both = TermCounts::new(
            Some(MemtableDf::new(&view, 1)),
            Some(SegmentsDf::new(&ab, 7)),
        );
        assert_eq!(search.expansion_df(body, b"bb", both).unwrap(), 8);
    }

    #[test]
    fn df_checks_the_field_with_or_without_segments() {
        let (schema, segment) = collection();
        let id = |n| schema.field(n).unwrap().id();
        for segments in [vec![], vec![segment]] {
            let stats = SegmentStatistics::new(&schema, &segments);
            assert!(matches!(
                stats.df(id("n"), b"x"),
                Err(ReadError::FieldType { .. })
            ));
            assert!(matches!(
                stats.df(FieldId::new(9), b"x"),
                Err(ReadError::UnknownField { .. })
            ));
            assert_eq!(stats.df(id("tag"), b"x").unwrap(), 0);
        }
    }

    #[test]
    fn avglen_of_an_absent_field_is_one() {
        assert_eq!(FieldTotals::default().avglen(), 1.0);
        let t = FieldTotals {
            docs_with_field: 4,
            sum_field_len: 10,
        };
        assert_eq!(t.avglen(), 2.5);
        // Corrupt totals (lengths without documents) never give a non-finite or zero mean.
        let t = FieldTotals {
            docs_with_field: 0,
            sum_field_len: 10,
        };
        assert_eq!(t.avglen(), 1.0);
        let t = FieldTotals {
            docs_with_field: 3,
            sum_field_len: 0,
        };
        assert_eq!(t.avglen(), 1.0);
    }

    #[test]
    fn totals_saturate() {
        let t = FieldTotals {
            docs_with_field: u64::MAX,
            sum_field_len: u64::MAX,
        }
        .add(FieldStats {
            docs_with_field: 1,
            sum_field_len: 1,
        });
        assert_eq!((t.docs_with_field, t.sum_field_len), (u64::MAX, u64::MAX));
    }
}
