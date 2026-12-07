//! Read-ahead hints of a segment read by ranges (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended).
//!
//! A segment of a local database reads each block from its file when it is first decoded (ADR-0073). After a cold
//! open that is one positioned read after another, each waiting for the disk, although every stage of a search knows
//! its blocks before it reads the first: a term's `TermInfo` block in each segment from the FSTs, the first blocks of
//! its lists from the infos, the `IdList` blocks of a page from its hits. The methods here ask the segment's source
//! for such blocks ahead ([`SegmentRanges::advise`](super::SegmentRanges::advise)), so the device works on them
//! together and the reads that follow find them in the page cache.
//!
//! They are hints. None reads a block the cache does not hold except where its caller is about to read that very
//! block ([`Segment::advise_ids`]), none returns an error, and none runs a check the search would not run at that
//! point: a term's `TermInfo` block is found through the `TermDict` only once that FST is checked (ADR-0072), so the
//! order in which errors are reported is the one it was (SPEC §7.3). A segment held in memory asks for nothing.

use persia_format::bitpack::BLOCK_LEN;

use super::super::kind::{SEGMENT_FIELD, SectionKind};
use super::store;
use super::stream::Stream;
use super::terms::{TERM_INFO_LEN, skip_entry_len};
use super::{Segment, TermInfo};
use crate::document::MAX_ID_LEN;
use crate::schema::FieldId;

/// The most bytes of a term's `Skip` entries asked for ahead: a walk reads them from the first as far as it goes, and
/// a pruning one seldom far.
const SKIP_AHEAD: u64 = 16 * 1024;

/// The largest `Norms` section asked for whole, in blocks: 1 MiB, a segment of about a million documents. A scored
/// document's norm may be in any block of it; a larger section is left to the reads.
const NORMS_AHEAD_BLOCKS: u32 = 64;

/// Which of a term's lists the matcher about to run reads first, as the plan knows it (ADR-0073 amended).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListsAhead {
    /// A scored list walked from its start (a lone word, a disjunction's clause): `Skip`, `Postings`, `Freqs`.
    Scored,
    /// The list a conjunction leads with, walked from its start; frequencies are read at the matches, wherever they
    /// are: `Skip`, `Postings`.
    Lead,
    /// A list moved to the candidates of another: its `Skip` entries, or its one `Postings` block when it is too
    /// short to have any.
    Probe,
    /// A phrase's term: `Skip`, `Postings`, `Freqs` and `Positions`.
    Phrase,
}

impl Segment {
    /// Asks for the `TermInfo` block that holds `term`'s record in `field`, if the field's `TermDict` is checked
    /// and has the term: what [`Self::terms`]`.get(term)` is about to read. An FST not checked yet is left alone:
    /// its first use checks it, and a hint is not a use.
    pub(crate) fn advise_term_info(&self, field: FieldId, term: &[u8]) {
        if !self.is_ranged() {
            return;
        }
        let id = field.get();
        let Some(Some(Ok(dict))) = self
            .term_dicts
            .binary_search_by_key(&id, |d| d.field)
            .ok()
            .and_then(|i| self.term_dicts.get(i))
            .map(|lazy| lazy.checked.get())
        else {
            return;
        };
        let (Some(ordinal), Some(infos)) =
            (dict.get(term), self.hint_stream(SectionKind::TermInfo, id))
        else {
            return;
        };
        // The record and its successor, whose offsets end this one's lists (SPEC §5.3.1).
        let at = ordinal.saturating_mul(TERM_INFO_LEN);
        infos.advise_bytes(at, at.saturating_add(TERM_INFO_LEN.saturating_mul(2)));
    }

    /// Asks for the first blocks of the lists of `info`, a term of `field` in this segment, that a matcher reading
    /// them as `lists` says is about to read. Nothing for an info of another segment or field.
    pub(crate) fn advise_lists(&self, field: FieldId, info: &TermInfo, lists: ListsAhead) {
        let id = field.get();
        if !self.is_ranged() || !info.is_of(self.instance, id) {
            return;
        }
        let first = |kind, at: u64| {
            if let Some(stream) = self.hint_stream(kind, id) {
                stream.advise_bytes(at, at.saturating_add(1));
            }
        };
        let skip = || {
            if let (Some(at), Some(stream)) = (info.skip, self.hint_stream(SectionKind::Skip, id)) {
                let blocks = u64::from(info.df()).div_ceil(u64::try_from(BLOCK_LEN).unwrap_or(128));
                let len = blocks
                    .saturating_mul(skip_entry_len(self.skip_pairs()))
                    .min(SKIP_AHEAD);
                stream.advise_bytes(at, at.saturating_add(len));
            }
        };
        let postings = || first(SectionKind::Postings, info.postings.start);
        let freqs = || first(SectionKind::Freqs, info.freqs.start);
        match lists {
            ListsAhead::Scored => {
                skip();
                postings();
                freqs();
            }
            ListsAhead::Lead => {
                skip();
                postings();
            }
            ListsAhead::Probe if info.skip.is_some() => skip(),
            ListsAhead::Probe => postings(),
            ListsAhead::Phrase => {
                skip();
                postings();
                freqs();
                if let Some(positions) = &info.positions {
                    first(SectionKind::Positions, positions.start);
                }
            }
        }
    }

    /// Asks for the `Norms` of `field`, whole, when the section is at most [`NORMS_AHEAD_BLOCKS`] blocks: a scorer
    /// reads the norm of every document it scores.
    pub(crate) fn advise_norms(&self, field: FieldId) {
        if !self.is_ranged() {
            return;
        }
        let Some(norms) = self.hint_stream(SectionKind::Norms, field.get()) else {
            return;
        };
        if let Some(last) = norms.block_count().checked_sub(1)
            && last < NORMS_AHEAD_BLOCKS
        {
            norms.advise_blocks(0, last);
        }
    }

    /// Asks for the `IdList` blocks that hold the record ends of `docids` (SPEC §5.3.6): what [`Self::id_of`] reads
    /// first for each of them.
    pub(crate) fn advise_id_ends(&self, docids: &[u32]) {
        if !self.is_ranged() {
            return;
        }
        let Some(ids) = self.hint_stream(SectionKind::IdList, SEGMENT_FIELD) else {
            return;
        };
        let blocks = docids
            .iter()
            .filter(|&&d| d < self.doc_count())
            .filter_map(|&d| {
                let end_at = u64::from(d).saturating_mul(8);
                ids.blocks_of(end_at.saturating_sub(8), end_at.saturating_add(8))
            })
            .collect();
        advise_runs(&ids, blocks);
    }

    /// Asks for the `IdList` blocks that hold the ids of `docids`, reading their record ends to find them: the
    /// blocks [`Self::id_of`] reads next for each of them. The ends are the ones the page's read is about to read
    /// anyway (and [`Self::advise_id_ends`] asked for), read and checked as that read checks them
    /// ([`store::record_range`]); ends that cannot be read, or that name no valid id, are skipped here and
    /// reported by that read, so no hint is ever wider than an id.
    pub(crate) fn advise_ids(&self, docids: &[u32]) {
        if !self.is_ranged() {
            return;
        }
        let Some(ids) = self.hint_stream(SectionKind::IdList, SEGMENT_FIELD) else {
            return;
        };
        let (count, max) = (
            self.doc_count(),
            u64::try_from(MAX_ID_LEN).unwrap_or(u64::MAX),
        );
        let blocks = docids
            .iter()
            .filter(|&&d| d < count)
            .filter_map(|&d| {
                let id = store::record_range(&ids, count, d, max).ok()?;
                ids.blocks_of(id.start, id.end)
            })
            .collect();
        advise_runs(&ids, blocks);
    }

    /// Asks for what the open of this segment reads once its footer is parsed (ADR-0073 amended, an open's hints):
    /// the tail of every block-framed section, where its block table is (as many bytes as the open reads of it
    /// first, [`SegmentRanges::first_read_len`](super::SegmentRanges::first_read_len)), and every raw section whole
    /// (the FSTs, which the open keeps). The open then reads them one after another, as it did.
    pub(super) fn advise_tables_and_raw_sections(&self) {
        let probe = self.source.first_read_len();
        for section in &self.footer.sections {
            let (start, end) = (section.range.start, section.range.end);
            let from = if section.kind.is_block_framed() {
                end.saturating_sub(probe).max(start)
            } else {
                start
            };
            self.source.advise(from..end);
        }
    }

    /// Asks for the blocks the open's record-array check reads once the block tables are read (SPEC §8.7.1): the
    /// block holding the last record end of `DocStore`, `IdList` and `BlobRefs`.
    pub(super) fn advise_checked_records(&self) {
        let last_at = u64::from(self.doc_count())
            .saturating_mul(8)
            .saturating_sub(8);
        for kind in [
            SectionKind::DocStore,
            SectionKind::IdList,
            SectionKind::BlobRefs,
        ] {
            if let Some(records) = self.hint_stream(kind, SEGMENT_FIELD) {
                records.advise_bytes(last_at, last_at.saturating_add(8));
            }
        }
    }

    /// The block-framed section `(kind, field)` for a hint: `None` when it is absent or cannot be opened, which the
    /// read that follows reports.
    fn hint_stream(&self, kind: SectionKind, field: u32) -> Option<Stream<'_>> {
        self.stream(kind, field).ok().flatten()
    }
}

/// Asks for the blocks of `ranges` (first and last block of each), every run of neighbours as one range.
fn advise_runs(stream: &Stream<'_>, mut ranges: Vec<(u32, u32)>) {
    ranges.sort_unstable();
    let mut run: Option<(u32, u32)> = None;
    for (first, last) in ranges {
        run = match run {
            Some((a, b)) if first <= b.saturating_add(1) => Some((a, b.max(last))),
            Some((a, b)) => {
                stream.advise_blocks(a, b);
                Some((first, last))
            }
            None => Some((first, last)),
        };
    }
    if let Some((a, b)) = run {
        stream.advise_blocks(a, b);
    }
}

/// A segment's bytes read by ranges through a source that records every read and every hint, for the tests of what
/// is asked for ahead (here and in `search::ahead`).
#[cfg(test)]
pub(crate) mod testing {
    // Test helpers: fixed inputs, and offsets of a segment built here.
    #![allow(clippy::unwrap_used, clippy::panic, clippy::arithmetic_side_effects)]

    use std::collections::BTreeSet;
    use std::ops::Range;
    use std::sync::{Arc, Mutex, PoisonError};

    use persia_analysis::AnalyzerRegistry;
    use persia_format::ByteSource;

    use crate::document::{Document, Value};
    use crate::schema::{CollectionSchema, FieldId, FieldKind, SchemaBuilder, TextOptions};
    use crate::segment::{
        BlockCache, ReadError, SectionKind, Segment, SegmentBuilder, SegmentMeta, SegmentRanges,
        SegmentWriter, WriteOptions,
    };

    /// What a segment did to its source.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Event {
        Read(Range<u64>),
        Advise(Range<u64>),
    }

    /// Bytes in memory, handed out a range at a time, every call recorded in order.
    #[derive(Debug)]
    pub(crate) struct Recording {
        bytes: ByteSource,
        log: Mutex<Vec<Event>>,
    }

    impl Recording {
        /// The calls since the last `take`, in order.
        pub(crate) fn take(&self) -> Vec<Event> {
            std::mem::take(&mut *self.log.lock().unwrap_or_else(PoisonError::into_inner))
        }

        fn push(&self, event: Event) {
            self.log
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event);
        }
    }

    impl SegmentRanges for Recording {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn base_offset(&self) -> u64 {
            self.bytes.base_offset()
        }
        fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
            self.push(Event::Read(range.clone()));
            self.bytes
                .slice(range.start..range.end)
                .map_err(ReadError::Format)
        }
        fn advise(&self, range: Range<u64>) {
            self.push(Event::Advise(range));
        }
        fn read_whole(&self) -> Result<ByteSource, ReadError> {
            Ok(self.bytes.clone())
        }
    }

    pub(crate) fn schema() -> CollectionSchema {
        SchemaBuilder::new("c")
            .field(
                "body",
                FieldKind::Text(TextOptions {
                    positions: true,
                    ..TextOptions::default()
                }),
            )
            .field("title", FieldKind::Text(TextOptions::default()))
            .build()
            .unwrap()
    }

    pub(crate) fn body(schema: &CollectionSchema) -> FieldId {
        schema.field("body").unwrap().id()
    }

    /// A segment of `docs` documents `d<i>` (ids `<prefix><i>`) in 512-byte blocks, so every section spans several:
    /// `body` is `common w<i % 150> u<i>` plus `extra`, so `common` has skip entries from 128 documents, a `w` term a
    /// short list, and `common w<n>` is a phrase. Read by ranges through the `Recording` returned with it, its open's
    /// calls already taken.
    pub(crate) fn segment(
        schema: &CollectionSchema,
        id: u128,
        prefix: &str,
        docs: usize,
        extra: &str,
    ) -> (Arc<Segment>, Arc<Recording>) {
        let mut b = SegmentBuilder::new(schema, &AnalyzerRegistry::builtin()).unwrap();
        for i in 0..docs {
            let text = format!("common w{} u{i} {extra}", i % 150);
            b.add(
                &Document::new(format!("{prefix}{i:04}")).with(body(schema), Value::String(text)),
            )
            .unwrap();
        }
        let meta = SegmentMeta {
            segment_id: id,
            created_at: 0,
            merge_generation: 0,
        };
        let bytes = SegmentWriter::new(&b, meta)
            .with_options(WriteOptions {
                block_size: 512,
                ..WriteOptions::default()
            })
            .finish()
            .unwrap();
        let (segment, recording) = open(schema, ByteSource::new(bytes.into()));
        recording.take();
        (segment, recording)
    }

    /// The segment `bytes` opened by ranges through a new `Recording`, which holds the open's calls.
    pub(crate) fn open(
        schema: &CollectionSchema,
        bytes: ByteSource,
    ) -> (Arc<Segment>, Arc<Recording>) {
        let recording = Arc::new(Recording {
            bytes,
            log: Mutex::default(),
        });
        let ranges: Arc<dyn SegmentRanges> = recording.clone();
        let segment =
            Segment::open_ranged(ranges, schema, Arc::new(BlockCache::new(64 << 20))).unwrap();
        (Arc::new(segment), recording)
    }

    /// The ranges `events` read, and those they asked for.
    pub(crate) fn split(events: &[Event]) -> (Vec<Range<u64>>, Vec<Range<u64>>) {
        let mut reads = Vec::new();
        let mut hints = Vec::new();
        for e in events {
            match e {
                Event::Read(r) => reads.push(r.clone()),
                Event::Advise(r) => hints.push(r.clone()),
            }
        }
        (reads, hints)
    }

    /// The kinds of the sections of `segment` the ranges lie in (each must lie in one section of `field`).
    pub(crate) fn kinds(segment: &Segment, field: u32, ranges: &[Range<u64>]) -> BTreeSet<String> {
        let sections = segment.sections().unwrap();
        ranges
            .iter()
            .map(|r| {
                let s = sections
                    .iter()
                    .find(|s| s.offset <= r.start && r.end <= s.offset + s.len)
                    .unwrap_or_else(|| panic!("{r:?} is in no section"));
                assert!(r.start < r.end, "an empty range {r:?}");
                assert!(
                    s.field == field || s.field == crate::segment::SEGMENT_FIELD,
                    "{r:?} is in {:?} of field {}",
                    s.kind,
                    s.field
                );
                format!("{:?}", s.kind)
            })
            .collect()
    }

    /// Whether every byte of `ranges` lies in one of `within`.
    pub(crate) fn covered(ranges: &[Range<u64>], within: &[Range<u64>]) -> bool {
        ranges
            .iter()
            .all(|r| within.iter().any(|w| w.start <= r.start && r.end <= w.end))
    }

    pub(crate) fn set(kinds: &[SectionKind]) -> BTreeSet<String> {
        kinds.iter().map(|k| format!("{k:?}")).collect()
    }
}

#[cfg(test)]
mod tests {
    // Tests: fixed inputs, and offsets of a segment built here.
    #![allow(
        clippy::unwrap_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::assert_is_empty,
        clippy::items_after_statements
    )]

    use super::testing::{
        Event, Recording, body, covered, kinds, open, schema, segment, set, split,
    };
    use super::*;
    use crate::segment::SegmentRanges;

    /// A `TermInfo` hint waits for the FST's check (it never runs it), then names exactly the blocks the lookup reads;
    /// a block the cache holds, a term the field lacks and a field without terms ask for nothing.
    #[test]
    fn a_term_info_hint_waits_for_the_fst_check_and_names_what_the_lookup_reads() {
        let schema = schema();
        let field = body(&schema);
        let (seg, rec) = segment(&schema, 1, "d", 600, "");
        seg.advise_term_info(field, b"w77");
        assert_eq!(rec.take(), [], "before the FST is checked");
        seg.terms(field).unwrap();
        assert_eq!(rec.take(), [], "the check reads nothing: the FST is kept");
        crate::search::counters::reset();

        seg.advise_term_info(field, b"w77");
        let (reads, hints) = split(&rec.take());
        assert!(reads.is_empty());
        assert_eq!(hints.len(), 1);
        assert_eq!(
            kinds(&seg, field.get(), &hints),
            set(&[SectionKind::TermInfo])
        );
        assert!(seg.terms(field).unwrap().get(b"w77").unwrap().is_some());
        let (reads, more) = split(&rec.take());
        assert!(more.is_empty(), "a read asks for nothing");
        assert!(!reads.is_empty());
        assert!(covered(&reads, &hints), "{reads:?} not in {hints:?}");
        // Nothing but what the lookup read was asked for: the hint is those blocks, end to end.
        let read_start = reads.iter().map(|r| r.start).min().unwrap();
        let read_end = reads.iter().map(|r| r.end).max().unwrap();
        assert_eq!(hints[0], read_start..read_end);

        // Cached now; a term the field lacks; a field with no terms in the segment; a field that is not there.
        seg.advise_term_info(field, b"w77");
        seg.advise_term_info(field, b"absent");
        seg.advise_term_info(schema.field("title").unwrap().id(), b"w77");
        assert_eq!(rec.take(), []);
        // No check ran for any hint: only `terms` above checked the one FST it used.
        assert_eq!(crate::search::counters::snapshot().fst_checks, 0);
    }

    /// What is asked for a term's lists follows how its matcher reads them, and the matcher's first reads were all
    /// asked for.
    #[test]
    fn the_lists_asked_for_follow_the_matcher() {
        use SectionKind::{Freqs, Positions, Postings, Skip};
        let schema = schema();
        let field = body(&schema);
        // (term, how it is read, the sections asked for)
        let cases: [(&[u8], ListsAhead, &[SectionKind]); 8] = [
            (b"common", ListsAhead::Scored, &[Skip, Postings, Freqs]),
            (b"common", ListsAhead::Lead, &[Skip, Postings]),
            (b"common", ListsAhead::Probe, &[Skip]),
            (
                b"common",
                ListsAhead::Phrase,
                &[Skip, Postings, Freqs, Positions],
            ),
            // A list of 4 documents has no skip entries: its one postings block stands for them.
            (b"w77", ListsAhead::Scored, &[Postings, Freqs]),
            (b"w77", ListsAhead::Lead, &[Postings]),
            (b"w77", ListsAhead::Probe, &[Postings]),
            (b"w77", ListsAhead::Phrase, &[Postings, Freqs, Positions]),
        ];
        for (term, lists, expected) in cases {
            let (seg, rec) = segment(&schema, 1, "d", 600, "");
            let mut terms = seg.terms(field).unwrap();
            let info = terms.get(term).unwrap().unwrap();
            rec.take();
            seg.advise_lists(field, &info, lists);
            let (reads, hints) = split(&rec.take());
            let what = format!("{} as {lists:?}", String::from_utf8_lossy(term));
            assert!(reads.is_empty(), "{what}: a hint read {reads:?}");
            assert_eq!(kinds(&seg, field.get(), &hints), set(expected), "{what}");
            assert_eq!(hints.len(), expected.len(), "{what}: one range per list");

            // The matcher's first reads: the first document, its frequency, and for a phrase its positions.
            let mut postings = terms.postings(&info).unwrap();
            assert_eq!(
                postings.next().unwrap(),
                Some(if term == b"common" { 0 } else { 77 })
            );
            if matches!(lists, ListsAhead::Scored | ListsAhead::Phrase) {
                postings.freq().unwrap();
            }
            if lists == ListsAhead::Phrase {
                postings.positions().unwrap();
            }
            let (reads, more) = split(&rec.take());
            assert!(more.is_empty(), "{what}");
            if lists != ListsAhead::Probe || term == b"w77" {
                assert!(!reads.is_empty(), "{what}");
                assert!(
                    covered(&reads, &hints),
                    "{what}: {reads:?} not in {hints:?}"
                );
            }
            // Asked again once read: nothing for the blocks the cache holds.
            if matches!(lists, ListsAhead::Phrase) {
                seg.advise_lists(field, &info, lists);
                assert_eq!(rec.take(), [], "{what}: cached");
            }
        }
    }

    /// A long list's skip entries are asked for up to `SKIP_AHEAD` bytes, never past the term's own.
    #[test]
    fn skip_entries_are_asked_for_up_to_a_bound() {
        let schema = schema();
        let field = body(&schema);
        // 60 000 documents: 469 blocks of `common`, 22 512 bytes of skip entries, 44 blocks of 512 bytes.
        let (seg, rec) = segment(&schema, 1, "d", 60_000, "");
        let info = seg.terms(field).unwrap().get(b"common").unwrap().unwrap();
        rec.take();
        seg.advise_lists(field, &info, ListsAhead::Probe);
        let (_, hints) = split(&rec.take());
        assert_eq!(kinds(&seg, field.get(), &hints), set(&[SectionKind::Skip]));
        let asked = hints[0].end - hints[0].start;
        // 16 KiB of entries are 32 blocks of 512 bytes, each stored with its 16-byte header, and one more when the
        // term's entries start inside a block.
        assert!((32 * 528..=33 * 528).contains(&asked), "{asked}");
    }

    /// An info of another segment, or of another field, is not this segment's to read by: nothing is asked for.
    #[test]
    fn a_foreign_info_asks_for_nothing() {
        let schema = schema();
        let field = body(&schema);
        let (a, rec_a) = segment(&schema, 1, "a", 300, "");
        let (b, rec_b) = segment(&schema, 2, "b", 300, "");
        let info = a.terms(field).unwrap().get(b"common").unwrap().unwrap();
        rec_a.take();
        b.terms(field).unwrap();
        rec_b.take();
        b.advise_lists(field, &info, ListsAhead::Scored);
        a.advise_lists(
            schema.field("title").unwrap().id(),
            &info,
            ListsAhead::Scored,
        );
        assert_eq!(rec_b.take(), []);
        assert_eq!(rec_a.take(), []);
    }

    /// The norms are asked for whole, once, and a section of more than 64 blocks is left to the reads.
    #[test]
    fn norms_are_asked_for_whole_up_to_a_bound() {
        let schema = schema();
        let field = body(&schema);
        let (seg, rec) = segment(&schema, 1, "d", 600, "");
        seg.advise_norms(field);
        let (reads, hints) = split(&rec.take());
        assert!(reads.is_empty());
        assert_eq!(kinds(&seg, field.get(), &hints), set(&[SectionKind::Norms]));
        assert_eq!(hints.len(), 1);
        let norms = seg.norms(field).unwrap();
        for docid in [0, 511, 512, 599] {
            norms.get(docid).unwrap();
        }
        let (reads, _) = split(&rec.take());
        assert_eq!(reads.len(), 2, "600 norms are two blocks of 512");
        assert!(covered(&reads, &hints));
        // Every block read: the whole section was asked for, and nothing else.
        assert_eq!(
            hints[0],
            reads[0].start.min(reads[1].start)..reads[0].end.max(reads[1].end)
        );
        seg.advise_norms(field);
        assert_eq!(rec.take(), [], "cached");
        // A field without tokens has no norms; a field of another type is not asked about.
        seg.advise_norms(schema.field("title").unwrap().id());
        assert_eq!(rec.take(), []);

        // 64 blocks of 512 norms are asked for; 65 are not.
        for (docs, asked) in [(64 * 512, true), (64 * 512 + 1, false)] {
            let (seg, rec) = segment(&schema, 1, "d", docs, "");
            seg.advise_norms(field);
            assert_eq!(!rec.take().is_empty(), asked, "{docs} documents");
        }
    }

    /// The page's ids: the blocks of the record ends first, then, those read, the blocks of the ids; reading the ids
    /// then reads nothing that was not asked for, and neighbours are asked for as one range.
    #[test]
    fn the_ids_of_a_page_are_asked_for_in_two_steps() {
        let schema = schema();
        let (seg, rec) = segment(&schema, 1, "doc-", 600, "");
        // 600 ends are 4 800 bytes: blocks 0..=9 of 512. Documents 5 and 6 share a block of ends, 300 is in another,
        // and 599's is the block the open checked and the cache holds.
        let docids = [300, 5, 6, 599, 600, u32::MAX];
        seg.advise_id_ends(&docids);
        let (reads, ends) = split(&rec.take());
        assert!(reads.is_empty());
        assert_eq!(ends.len(), 2, "two runs of blocks: {ends:?}");
        assert_eq!(kinds(&seg, u32::MAX, &ends), set(&[SectionKind::IdList]));

        seg.advise_ids(&docids);
        let events = rec.take();
        let (reads, ids) = split(&events);
        assert!(
            covered(&reads, &ends),
            "the ends it read were asked for: {reads:?} {ends:?}"
        );
        assert!(!ids.is_empty());
        assert_eq!(kinds(&seg, u32::MAX, &ids), set(&[SectionKind::IdList]));
        // Every read of the ends comes before the first hint for the ids.
        let first_hint = events
            .iter()
            .position(|e| matches!(e, Event::Advise(_)))
            .unwrap();
        assert!(
            events[first_hint..]
                .iter()
                .all(|e| matches!(e, Event::Advise(_)))
        );

        for (docid, id) in [
            (300, "doc-0300"),
            (5, "doc-0005"),
            (6, "doc-0006"),
            (599, "doc-0599"),
        ] {
            assert_eq!(seg.id_of(docid).unwrap(), id);
        }
        let (reads, more) = split(&rec.take());
        assert!(more.is_empty());
        assert!(
            !reads.is_empty(),
            "the ids' blocks were not read by the hint"
        );
        assert!(covered(&reads, &ids), "{reads:?} not in {ids:?}");

        // All cached now.
        seg.advise_id_ends(&docids);
        seg.advise_ids(&docids);
        assert_eq!(rec.take(), []);
        // Nothing to ask for.
        seg.advise_id_ends(&[]);
        seg.advise_ids(&[600]);
        assert_eq!(rec.take(), []);
    }

    /// An open by ranges reads its footer, then asks for every block table's tail and every raw section before it
    /// reads the first, then for the record blocks its check reads: everything it reads after the footer was asked
    /// for first, and it reads what it read without the hints.
    #[test]
    fn an_open_asks_for_its_tables_raw_sections_and_record_blocks() {
        let schema = schema();
        let (first, rec) = segment(&schema, 1, "d", 600, "");
        let (seg, rec) = open(&schema, rec.read_whole().unwrap());
        let events = rec.take();
        let sections = seg.sections().unwrap();
        // The footer first, with no hint of the segment's own: where it is, only the caller knew before.
        assert!(matches!(events[0], Event::Read(_)), "{:?}", events[0]);
        let footer_reads = events
            .iter()
            .take_while(|e| matches!(e, Event::Read(_)))
            .count();
        // One hint per section, in table order: a block-framed section's last 4 096 bytes (all of a shorter one), a
        // raw section whole.
        let tails: Vec<_> = sections
            .iter()
            .map(|s| {
                let end = s.offset + s.len;
                let from = if s.stream.is_some() {
                    end.saturating_sub(4096).max(s.offset)
                } else {
                    s.offset
                };
                Event::Advise(from..end)
            })
            .collect();
        assert_eq!(events[footer_reads..footer_reads + tails.len()], tails[..]);
        // Then the tables are read, then the record blocks asked for (`DocStore` and `IdList`; no `BlobRefs` here).
        let rest = &events[footer_reads + tails.len()..];
        let records: Vec<_> = rest
            .iter()
            .filter(|e| matches!(e, Event::Advise(_)))
            .cloned()
            .collect();
        let (_, record_hints) = split(&records);
        assert_eq!(
            kinds(&seg, u32::MAX, &record_hints),
            set(&[SectionKind::DocStore, SectionKind::IdList])
        );
        assert_eq!(record_hints.len(), 2);
        // Every read after the footer's lies in a range asked for before it.
        let mut asked = Vec::new();
        for event in &events[footer_reads..] {
            match event {
                Event::Advise(r) => asked.push(r.clone()),
                Event::Read(r) => assert!(
                    covered(std::slice::from_ref(r), &asked),
                    "{r:?} was not asked for"
                ),
            }
        }
        // The hints change no read: the same reads, in the same order, as an open that gets none through its source.
        #[derive(Debug)]
        struct Deaf(std::sync::Arc<Recording>);
        impl SegmentRanges for Deaf {
            fn len(&self) -> u64 {
                self.0.len()
            }
            fn base_offset(&self) -> u64 {
                self.0.base_offset()
            }
            fn read(
                &self,
                range: std::ops::Range<u64>,
            ) -> Result<persia_format::ByteSource, crate::segment::ReadError> {
                self.0.read(range)
            }
            fn read_whole(&self) -> Result<persia_format::ByteSource, crate::segment::ReadError> {
                self.0.read_whole()
            }
        }
        rec.take();
        let deaf: std::sync::Arc<dyn SegmentRanges> =
            std::sync::Arc::new(Deaf(std::sync::Arc::clone(&rec)));
        Segment::open_ranged(
            deaf,
            &schema,
            std::sync::Arc::new(crate::segment::BlockCache::new(64 << 20)),
        )
        .unwrap();
        let (plain_reads, none) = split(&rec.take());
        assert!(none.is_empty());
        assert_eq!(plain_reads, split(&events).0);
        drop(first);
    }

    /// An evolution's reopen holds the footer, the tables and the raw sections: it reads nothing and asks for
    /// nothing.
    #[test]
    fn a_reopen_asks_for_nothing() {
        let schema = schema();
        let (seg, rec) = segment(&schema, 1, "d", 600, "");
        let again = seg.reopen(&schema).unwrap();
        let events = rec.take();
        let (reads, hints) = split(&events);
        assert!(hints.is_empty(), "{hints:?}");
        // Its record check reads through its own cache entries: the blocks, not the kept ranges.
        assert_eq!(
            kinds(&again, u32::MAX, &reads),
            set(&[SectionKind::DocStore, SectionKind::IdList])
        );
    }

    /// A segment no longer than the open's first read (4 096 bytes) is read whole for its footer: there is nothing
    /// left to ask for. One byte more, and its sections are asked for.
    #[test]
    fn an_open_whose_first_read_is_the_whole_segment_asks_for_nothing() {
        let schema = schema();
        let (short, rec) = segment(&schema, 1, "d", 3, "");
        let bytes = rec.read_whole().unwrap();
        assert!(bytes.len() <= 4096, "{} bytes", bytes.len());
        let (_, rec) = open(&schema, bytes);
        let (reads, hints) = split(&rec.take());
        assert_eq!(hints, [], "the footer's read was the whole segment");
        assert_eq!(
            reads[0],
            0..short.source.len(),
            "its first read is all of it"
        );
        // The smallest segment of the fixture that passes 4 096 bytes asks for its sections.
        let docs = (4..200)
            .find(|&n| segment(&schema, 1, "d", n, "").0.source.len() > 4096)
            .unwrap();
        let (_, rec) = segment(&schema, 1, "d", docs, "");
        let (_, rec) = open(&schema, rec.read_whole().unwrap());
        assert!(!split(&rec.take()).1.is_empty(), "{docs} documents");
    }

    /// After a compaction moved the segment's frame (`Segment::relocate`), hints and reads go to the new source:
    /// the old file is asked for nothing.
    #[test]
    fn hints_follow_a_relocated_segment() {
        let schema = schema();
        let field = body(&schema);
        let (seg, old) = segment(&schema, 1, "d", 600, "");
        let (_, new) = open(&schema, old.read_whole().unwrap());
        new.take();
        let moved: std::sync::Arc<dyn SegmentRanges> = new.clone();
        seg.relocate(moved).unwrap();
        seg.advise_norms(field);
        seg.advise_id_ends(&[5]);
        let (reads, hints) = split(&new.take());
        assert!(reads.is_empty());
        assert_eq!(
            kinds(&seg, field.get(), &hints),
            set(&[SectionKind::Norms, SectionKind::IdList])
        );
        assert_eq!(seg.id_of(5).unwrap(), "d0005");
        assert!(!new.take().is_empty(), "read from the new source");
        assert_eq!(old.take(), [], "the old source is left alone");
    }

    /// A segment held in memory asks for nothing, and reads as it did.
    #[test]
    fn a_segment_in_memory_asks_for_nothing() {
        let schema = schema();
        let field = body(&schema);
        let (ranged, rec) = segment(&schema, 1, "d", 300, "");
        let whole = Segment::open(rec.read_whole().unwrap(), &schema).unwrap();
        assert!(!whole.is_ranged() && ranged.is_ranged());
        let info = whole.terms(field).unwrap().get(b"common").unwrap().unwrap();
        whole.advise_term_info(field, b"common");
        whole.advise_lists(field, &info, ListsAhead::Phrase);
        whole.advise_norms(field);
        whole.advise_id_ends(&[1, 2]);
        whole.advise_ids(&[1, 2]);
        assert_eq!(whole.id_of(2).unwrap(), "d0002");
        assert_eq!(rec.take(), []);
    }

    /// ROADMAP 15.2.56: a thread counts the blocks it reads from a ranged segment's source because a cache that
    /// keeps blocks did not hold them, and nothing else: not a block the cache holds, not another thread's read, not
    /// a read behind a cache of capacity 0, not a segment held in memory, not what verification reads.
    #[test]
    fn a_thread_counts_its_own_reads_of_blocks_a_keeping_cache_missed() {
        use std::sync::Arc;

        use super::super::source::thread_source_reads;
        use crate::segment::BlockCache;
        let since = |start: u64| thread_source_reads().wrapping_sub(start);
        let schema = schema();
        let (seg, rec) = segment(&schema, 1, "d", 600, "");
        let start = thread_source_reads();
        assert_eq!(seg.id_of(5).unwrap(), "d0005");
        let (reads, _) = split(&rec.take());
        let read = u64::try_from(reads.len()).unwrap();
        assert!(read > 0, "the id's blocks were not cached");
        assert_eq!(since(start), read, "one per block read from the source");
        assert_eq!(seg.id_of(5).unwrap(), "d0005");
        assert_eq!(rec.take(), [], "cached");
        assert_eq!(since(start), read, "a block the cache holds reads nothing");

        // Another thread's reads are its own (a merge, a document read, another search).
        let other = Arc::clone(&seg);
        let theirs = std::thread::spawn(move || {
            let start = thread_source_reads();
            assert_eq!(other.id_of(590).unwrap(), "d0590");
            thread_source_reads().wrapping_sub(start)
        })
        .join()
        .unwrap();
        assert!(theirs > 0);
        assert!(!rec.take().is_empty());
        assert_eq!(since(start), read);

        // A read that goes past the cache (a caller decoding a block for itself) tells nothing of the cache.
        let ids = seg
            .stream(SectionKind::IdList, SEGMENT_FIELD)
            .unwrap()
            .unwrap();
        let (mut block, at) = (Vec::new(), thread_source_reads());
        ids.read_block(0, &mut block).unwrap();
        assert!(!split(&rec.take()).0.is_empty(), "read from the source");
        assert_eq!(since(at), 0);

        // A cache that keeps nothing reads its source at every block, which tells nothing: not counted.
        let ranges: Arc<dyn SegmentRanges> = rec.clone();
        let none = Segment::open_ranged(ranges, &schema, Arc::new(BlockCache::new(0))).unwrap();
        rec.take();
        let at = thread_source_reads();
        assert_eq!(none.id_of(5).unwrap(), "d0005");
        assert!(!split(&rec.take()).0.is_empty(), "read from the source");
        assert_eq!(since(at), 0);

        // Nor is a segment held in memory, nor what verification reads past the cache.
        let whole = Segment::open(rec.read_whole().unwrap(), &schema).unwrap();
        assert_eq!(whole.id_of(5).unwrap(), "d0005");
        seg.verify().unwrap();
        assert_eq!(since(at), 0);
        assert_eq!(since(start), read);
    }

    /// ROADMAP 15.2.56: a read of the source that fails fetched no block, so it is not counted; the read that tries
    /// again is, once it has its bytes.
    #[test]
    fn a_read_that_fails_is_not_counted() {
        use core::ops::Range;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use persia_format::ByteSource;

        use super::super::source::thread_source_reads;
        use crate::segment::ReadError;

        /// A source whose reads fail while `failing` is set.
        #[derive(Debug)]
        struct Failing {
            inner: Arc<Recording>,
            failing: AtomicBool,
        }
        impl SegmentRanges for Failing {
            fn len(&self) -> u64 {
                self.inner.len()
            }
            fn base_offset(&self) -> u64 {
                self.inner.base_offset()
            }
            fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
                if self.failing.load(Ordering::Relaxed) {
                    return Err(ReadError::Io {
                        offset: range.start,
                        len: range.end.saturating_sub(range.start),
                        kind: std::io::ErrorKind::Other,
                        message: "injected".into(),
                    });
                }
                self.inner.read(range)
            }
            fn read_whole(&self) -> Result<ByteSource, ReadError> {
                self.inner.read_whole()
            }
        }

        let schema = schema();
        let (_, rec) = segment(&schema, 1, "d", 600, "");
        let source = Arc::new(Failing {
            inner: rec,
            failing: AtomicBool::new(false),
        });
        let ranges: Arc<dyn SegmentRanges> = source.clone();
        let seg = Segment::open_ranged(
            ranges,
            &schema,
            Arc::new(crate::segment::BlockCache::new(64 << 20)),
        )
        .unwrap();
        let start = thread_source_reads();
        source.failing.store(true, Ordering::Relaxed);
        assert!(matches!(seg.id_of(5), Err(ReadError::Io { .. })));
        assert_eq!(
            thread_source_reads(),
            start,
            "a failed read fetched nothing"
        );
        source.failing.store(false, Ordering::Relaxed);
        assert_eq!(seg.id_of(5).unwrap(), "d0005");
        assert!(thread_source_reads() != start, "the retry read its blocks");
    }
}
