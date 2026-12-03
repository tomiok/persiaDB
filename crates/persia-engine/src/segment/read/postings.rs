//! Posting-list iteration (SPEC §5.2.1, §5.3.2, §5.3.3; ROADMAP 5.3.3, 5.3.4, 5.3.7): docids block by block, with
//! skipping through `Skip` entries, frequencies and positions decoded only when asked for, block-max data for
//! block-max WAND, and tombstoned documents left out.

use core::ops::Range;

use persia_format::Reader;
use persia_format::bitpack::{BLOCK_LEN, BitWidth};
use persia_format::delta;
use persia_format::postings::advance_to;
use roaring::RoaringBitmap;

use super::super::pairs::{BLOCK_PAIRS, BlockPair};
use super::error::{ReadError, SegmentCorruption};
use super::stream::{Cursor, Stream};
use super::terms::{Lists, SKIP_PAIRS_LEN, TermInfo, skip_entry_len};
use crate::search::counters::{Counter, bump};
use crate::view::BlockRest;

/// The deleted documents of one segment (SPEC §8.3): left out of every [`Postings`] they are applied to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tombstones {
    deleted: RoaringBitmap,
}

impl Tombstones {
    /// The tombstones `deleted` of a segment of `doc_count` documents.
    ///
    /// # Errors
    /// [`ReadError::Tombstone`] (corruption, SPEC §8.3) if a docid is at or above `doc_count`.
    pub fn new(deleted: RoaringBitmap, doc_count: u32) -> Result<Self, ReadError> {
        match deleted.max() {
            Some(docid) if docid >= doc_count => Err(ReadError::Tombstone { docid, doc_count }),
            _ => Ok(Self { deleted }),
        }
    }

    /// The deleted docids.
    pub fn docids(&self) -> &RoaringBitmap {
        &self.deleted
    }

    /// Whether `docid` is deleted.
    pub fn contains(&self, docid: u32) -> bool {
        self.deleted.contains(docid)
    }

    /// Number of deleted documents.
    pub fn len(&self) -> u64 {
        self.deleted.len()
    }

    /// Whether no document is deleted.
    pub fn is_empty(&self) -> bool {
        self.deleted.is_empty()
    }
}

/// Block-level score bounds of a postings block (SPEC §5.3.2), for block-max WAND (SPEC §7.3): its bounding pairs,
/// which together cover every document of the block, ordered by `tf` strictly decreasing and `norm` strictly
/// decreasing too. The largest of their scores bounds every score in the block exactly, under any statistics (SPEC §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockMax {
    /// The block's last docid: the bounds hold for documents up to it.
    pub last_docid: u32,
    /// How many of `pairs` are used.
    used: u8,
    /// The pairs, at least one, the unused slots [`BlockPair::NONE`] after the used ones.
    pairs: [BlockPair; BLOCK_PAIRS],
}

impl BlockMax {
    /// Bounds of one pair: `max_tf` and `min_norm` (a 40-byte entry, a list without entries, a memtable list).
    pub fn one(last_docid: u32, max_tf: u32, min_norm: u8) -> Self {
        let mut pairs = [BlockPair::NONE; BLOCK_PAIRS];
        pairs[0] = BlockPair {
            tf: max_tf,
            norm: min_norm,
        };
        Self {
            last_docid,
            used: 1,
            pairs,
        }
    }

    /// Bounds of `pairs` (the used ones first, as a reader validated them).
    pub(super) fn with_pairs(last_docid: u32, pairs: [BlockPair; BLOCK_PAIRS]) -> Self {
        let used = u8::try_from(pairs.iter().take_while(|p| p.tf != 0).count()).unwrap_or(0);
        Self {
            last_docid,
            used,
            pairs,
        }
    }

    /// The used pairs, in order.
    #[inline]
    pub fn pairs(&self) -> &[BlockPair] {
        self.pairs.get(..usize::from(self.used)).unwrap_or_default()
    }

    /// Largest frequency in the block: the first pair's.
    pub fn max_tf(&self) -> u32 {
        self.pairs().first().map_or(0, |p| p.tf)
    }

    /// Smallest norm byte of the block's documents (SPEC §5.3.4): the last pair's; 0 for a `keyword` field.
    #[inline]
    pub fn min_norm(&self) -> u8 {
        self.pairs().last().map_or(0, |p| p.norm)
    }
}

/// A `Skip` entry as read (SPEC §5.3.2), in either layout: the 40-byte one gives one pair.
#[derive(Debug, Clone, Copy)]
struct SkipEntry {
    entry: Entry,
    pairs: [BlockPair; BLOCK_PAIRS],
}

/// What [`Postings`] keeps of a `Skip` entry for the walk: its last docid and offsets. The bounding pairs are kept
/// beside it, in `Postings::bounds`, so this stays 32 bytes: `advance` and `shallow_advance` read an entry's
/// `last_docid` for every document they move to (ROADMAP 15.2.33's measurement: the pairs inline made the entry 64
/// bytes and the per-document walk slower).
#[derive(Debug, Clone, Copy)]
struct Entry {
    last_docid: u32,
    postings_off: u64,
    freqs_off: u64,
    positions_off: u64,
}

/// Where block `k` of a list lies, and what bounds it.
#[derive(Debug, Clone)]
struct Extent {
    postings: Range<u64>,
    freqs: Range<u64>,
    positions: Option<Range<u64>>,
    /// The previous block's last docid.
    prev: Option<u32>,
    /// The block's last docid, from its skip entry.
    last: Option<u32>,
    max_tf: u32,
}

#[derive(Debug)]
struct ListCursors<'s> {
    postings: Cursor<'s>,
    freqs: Cursor<'s>,
    skip: Option<Cursor<'s>>,
    positions: Option<Cursor<'s>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Unstarted,
    At,
    Done,
}

/// The documents of one term, in docid order, with their frequencies and positions.
///
/// A new iterator is before its first document: [`Self::next`] or [`Self::advance`] moves it onto one. Docids are
/// checked as they are decoded (order, bounds, agreement with the skip entries); any violation is a
/// [`ReadError`], after which the iterator is exhausted.
///
/// ```
/// # use persia_analysis::AnalyzerRegistry;
/// # use persia_engine::document::{Document, Value};
/// # use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
/// # use persia_engine::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
/// # use persia_format::ByteSource;
/// # let schema = SchemaBuilder::new("c").field("tag", FieldKind::Keyword(KeywordOptions::default())).build()?;
/// # let tag = schema.field("tag").map(|f| f.id()).ok_or("no field")?;
/// # let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin())?;
/// for i in 0..300 {
///     let value = if i % 3 == 0 { "fizz" } else { "other" };
///     b.add(&Document::new(format!("d{i}")).with(tag, Value::String(value.into())))?;
/// }
/// # let meta = SegmentMeta { segment_id: 1, created_at: 0, merge_generation: 0 };
/// # let bytes = SegmentWriter::new(&b, meta).finish()?;
/// let segment = Segment::open(ByteSource::new(bytes.into()), &schema)?;
/// let mut terms = segment.terms(tag)?;
/// let info = terms.get(b"fizz")?.ok_or("no term")?;
/// let mut postings = terms.postings(&info)?;
/// assert_eq!(postings.next()?, Some(0));
/// assert_eq!(postings.advance(200)?, Some(201)); // skips whole blocks through the Skip entries
/// assert_eq!(postings.freq()?, 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Postings<'s> {
    info: TermInfo,
    doc_count: u32,
    keyword: bool,
    lists: Option<ListCursors<'s>>,
    block_count: u32,
    /// The term's skip entries read so far (a validated prefix), their bounding pairs and each block's `min_norm` (its
    /// last pair's norm, read per scored document), entry for entry.
    entries: Vec<Entry>,
    bounds: Vec<[BlockPair; BLOCK_PAIRS]>,
    min_norms: Vec<u8>,
    /// The decoded block, its docids and the current one.
    block: Option<u32>,
    docs: [u32; BLOCK_LEN],
    len: usize,
    cur: usize,
    state: State,
    /// The block whose frequencies `tfs` holds.
    tfs_of: Option<u32>,
    tfs: [u32; BLOCK_LEN],
    /// The current block's positions run, read as far as the documents asked for.
    run: PositionsRun,
    /// The positions of document `positions_at = (block, index)`.
    positions_at: Option<(u32, usize)>,
    positions: Vec<u32>,
    tombstones: Option<&'s Tombstones>,
    /// Also check what only [`super::Segment::verify`] checks: minimal bit widths (SPEC §5.2.1).
    strict: bool,
    /// The segment's `skip_pairs` flag: 48-byte entries with bounding pairs, or 40-byte ones (SPEC §5.3.2).
    pairs: bool,
}

impl<'s> Postings<'s> {
    pub(super) fn new(
        info: TermInfo,
        lists: Option<&Lists<'s>>,
        doc_count: u32,
        keyword: bool,
        pairs: bool,
    ) -> Self {
        let block_len = u32::try_from(BLOCK_LEN).unwrap_or(128);
        let block_count = info.df().div_ceil(block_len);
        let lists = lists.map(|l| ListCursors {
            postings: Cursor::new(l.postings),
            freqs: Cursor::new(l.freqs),
            skip: l.skip.map(Cursor::new),
            positions: l.positions.map(Cursor::new),
        });
        let state = if lists.is_some() {
            State::Unstarted
        } else {
            State::Done
        };
        Self {
            info,
            doc_count,
            keyword,
            lists,
            block_count,
            entries: Vec::new(),
            bounds: Vec::new(),
            min_norms: Vec::new(),
            block: None,
            docs: [0; BLOCK_LEN],
            len: 0,
            cur: 0,
            state,
            tfs_of: None,
            tfs: [0; BLOCK_LEN],
            run: PositionsRun::default(),
            positions_at: None,
            positions: Vec::new(),
            tombstones: None,
            strict: false,
            pairs,
        }
    }

    /// Leaves out the documents `tombstones` deletes (ROADMAP 5.3.7). They must be this segment's.
    #[must_use]
    pub fn with_tombstones(mut self, tombstones: &'s Tombstones) -> Self {
        self.tombstones = Some(tombstones);
        self
    }

    /// Also checks that every bit-packed group uses the minimal width (for [`super::Segment::verify`]).
    pub(super) fn strict(mut self) -> Self {
        self.strict = true;
        self
    }

    /// The term's document frequency: an upper bound on the documents this iterator yields.
    pub fn df(&self) -> u32 {
        self.info.df()
    }

    /// The term's record: its `max_tf` and `min_norm` bound every score in the list (SPEC §5.3.1).
    pub fn term_info(&self) -> &TermInfo {
        &self.info
    }

    /// The current document, `None` before the first and after the last.
    pub fn doc(&self) -> Option<u32> {
        match self.state {
            State::At => self.docs.get(self.cur).copied(),
            State::Unstarted | State::Done => None,
        }
    }

    /// Moves to the next document and returns it, or `None` at the end.
    ///
    /// # Errors
    /// [`ReadError::Section`] or [`ReadError::Block`] if the list is corrupt; the iterator is then exhausted.
    #[allow(
        clippy::should_implement_trait,
        reason = "fallible: an Iterator of Results would hide the end of a corrupt list"
    )]
    pub fn next(&mut self) -> Result<Option<u32>, ReadError> {
        let result = self.next_live();
        self.done_on_error(result)
    }

    /// Moves to the first document at or after `target` and returns it, or `None` if there is none. Never moves
    /// back: when the current document is already at or after `target`, it stays. Skips whole blocks through the
    /// `Skip` entries without decoding them.
    ///
    /// # Errors
    /// As [`Self::next`].
    pub fn advance(&mut self, target: u32) -> Result<Option<u32>, ReadError> {
        let result = self.advance_inner(target);
        self.done_on_error(result)
    }

    /// The current document's frequency (occurrences of the term in the field, at least 1); 0 when not on a
    /// document. Decodes the block's frequencies the first time one is asked for.
    ///
    /// # Errors
    /// As [`Self::next`].
    pub fn freq(&mut self) -> Result<u32, ReadError> {
        if self.state != State::At {
            return Ok(0);
        }
        let result = self
            .load_freqs()
            .map(|()| self.tfs.get(self.cur).copied().unwrap_or(0));
        self.done_on_error(result)
    }

    /// The current document's positions in the field (SPEC §5.3.3), ascending (stacked tokens may repeat one);
    /// empty when not on a document or when the field does not record positions.
    ///
    /// # Errors
    /// As [`Self::next`].
    pub fn positions(&mut self) -> Result<&[u32], ReadError> {
        if self.state != State::At || self.info.positions.is_none() {
            return Ok(&[]);
        }
        if let Err(e) = self.load_positions() {
            self.state = State::Done;
            return Err(e);
        }
        Ok(&self.positions)
    }

    /// The documents after the current one through its block's end, at most `n`, with their frequencies (decoded
    /// once per block, checked against `max_tf`), moving to the last of them (ROADMAP 15.2.19): the documents
    /// [`Self::next`] would yield next. `None` for `n = 0`, when not on a document, when the block has no document
    /// left, or when the list has tombstones (they are skipped by [`Self::next`], not here).
    ///
    /// # Errors
    /// As [`Self::freq`]; the iterator is then exhausted, as after any error.
    pub fn block_take(&mut self, n: usize) -> Result<Option<BlockRest<'_>>, ReadError> {
        if n == 0 || self.state != State::At || self.tombstones.is_some() {
            return Ok(None);
        }
        let from = self.cur.saturating_add(1);
        if from >= self.len {
            return Ok(None);
        }
        let to = from.saturating_add(n).min(self.len);
        let result = self.load_freqs();
        self.done_on_error(result)?;
        let (Some(docs), Some(tfs)) = (self.docs.get(from..to), self.tfs.get(from..to)) else {
            return Ok(None);
        };
        self.cur = to.saturating_sub(1);
        Ok(Some(BlockRest { docs, freqs: tfs }))
    }

    /// The smallest norm byte of the current document's block, `block_max().min_norm()` without building the bounds
    /// (read per scored document by the norm check, SPEC §7.3); `None` when not on a document.
    #[inline]
    pub fn block_min_norm(&self) -> Option<u8> {
        if self.state != State::At {
            return None;
        }
        if self.info.skip.is_some() {
            let k = usize::try_from(self.block?).ok()?;
            return self.min_norms.get(k).copied();
        }
        Some(self.info.min_norm())
    }

    /// The score bounds of the current document's block; `None` when not on a document.
    pub fn block_max(&self) -> Option<BlockMax> {
        if self.state != State::At {
            return None;
        }
        let k = usize::try_from(self.block?).ok()?;
        if self.info.skip.is_some() {
            return self.block_max_at(k);
        }
        Some(BlockMax::one(
            self.docs.get(self.len.checked_sub(1)?).copied()?,
            self.info.max_tf(),
            self.info.min_norm(),
        ))
    }

    /// The score bounds of the block that holds the list's first document at or after `target`, wherever the
    /// iterator is (an earlier block too), without moving it or decoding docids when the list has skip entries;
    /// `None` if no document is at or after `target`. For block-max WAND (SPEC §7.3):
    /// tombstones are not applied, so the bounds may cover deleted documents.
    ///
    /// # Errors
    /// As [`Self::next`].
    pub fn shallow_advance(&mut self, target: u32) -> Result<Option<BlockMax>, ReadError> {
        let result = self.shallow_inner(target);
        self.done_on_error(result)
    }

    fn done_on_error<T>(&mut self, result: Result<T, ReadError>) -> Result<T, ReadError> {
        if result.is_err() {
            self.state = State::Done;
        }
        result
    }

    fn deleted(&self, docid: u32) -> bool {
        self.tombstones.is_some_and(|t| t.contains(docid))
    }

    fn next_live(&mut self) -> Result<Option<u32>, ReadError> {
        loop {
            match self.step()? {
                Some(d) if self.deleted(d) => {}
                other => return Ok(other),
            }
        }
    }

    /// The next document, deleted or not.
    fn step(&mut self) -> Result<Option<u32>, ReadError> {
        match self.state {
            State::Done => Ok(None),
            State::Unstarted => self.enter(0, 0),
            State::At => {
                let next = self.cur.saturating_add(1);
                if next < self.len {
                    self.cur = next;
                    return Ok(self.doc());
                }
                let k = self.block.map_or(0, |b| b.saturating_add(1));
                if k < self.block_count {
                    self.enter(k, 0)
                } else {
                    self.state = State::Done;
                    Ok(None)
                }
            }
        }
    }

    /// Moves to document `i` of block `k`, decoding the block if needed.
    fn enter(&mut self, k: u32, i: usize) -> Result<Option<u32>, ReadError> {
        if self.block != Some(k) {
            self.load_block(k)?;
        }
        if i >= self.len {
            self.state = State::Done;
            return Ok(None);
        }
        self.cur = i;
        self.state = State::At;
        Ok(self.doc())
    }

    fn advance_inner(&mut self, target: u32) -> Result<Option<u32>, ReadError> {
        match self.state {
            State::Done => return Ok(None),
            State::At if self.doc().is_some_and(|d| d >= target) => return Ok(self.doc()),
            State::At | State::Unstarted => {}
        }
        let mut k = match self.state {
            State::At => self.block.unwrap_or(0),
            State::Unstarted | State::Done => 0,
        };
        if self.info.skip.is_some() {
            while k < self.block_count && self.last_of(k)? < target {
                k = k.saturating_add(1);
            }
            if k >= self.block_count {
                self.state = State::Done;
                return Ok(None);
            }
        }
        let from = if self.state == State::At && self.block == Some(k) {
            self.cur
        } else {
            0
        };
        if self.block != Some(k) {
            self.load_block(k)?;
        }
        let docs = self.docs.get(..self.len).unwrap_or_default();
        let i = advance_to(docs, from, target);
        match self.enter(k, i)? {
            Some(d) if self.deleted(d) => self.next_live(),
            other => Ok(other),
        }
    }

    fn shallow_inner(&mut self, target: u32) -> Result<Option<BlockMax>, ReadError> {
        if self.lists.is_none() {
            return Ok(None);
        }
        if self.info.skip.is_none() {
            if self.block != Some(0) {
                self.load_block(0)?;
            }
            let last = self
                .docs
                .get(self.len.saturating_sub(1))
                .copied()
                .unwrap_or(0);
            return Ok((last >= target).then_some(BlockMax::one(
                last,
                self.info.max_tf(),
                self.info.min_norm(),
            )));
        }
        // Position-independent: the entries read so far are a prefix from block 0, so binary-search them, and read
        // further ones only past it.
        let cached = self.entries.partition_point(|e| e.last_docid < target);
        let mut k = u32::try_from(cached).unwrap_or(u32::MAX);
        while k < self.block_count {
            if self.last_of(k)? >= target {
                return Ok(usize::try_from(k).ok().and_then(|k| self.block_max_at(k)));
            }
            k = k.saturating_add(1);
        }
        Ok(None)
    }

    /// Documents in block `k`: 128, but the last block holds the rest.
    fn count_in(&self, k: u32) -> usize {
        let before = u64::from(k).saturating_mul(128);
        let left = u64::from(self.info.df()).saturating_sub(before);
        usize::try_from(left.min(128)).unwrap_or(BLOCK_LEN)
    }

    /// A failed allocation while reading `kind`: a resource error, not corruption.
    fn out_of_memory(&self, kind: Which) -> ReadError {
        let source = persia_format::Error::OutOfMemory { bytes: None };
        let stream = self.lists.as_ref().map(|l| match kind {
            Which::Skip => l.skip.as_ref().map_or(l.postings.stream, |s| s.stream),
            Which::Postings | Which::Freqs | Which::Positions => l.postings.stream,
        });
        match stream {
            Some(s) => s.error(source),
            None => ReadError::Format(source),
        }
    }

    fn corrupt(&self, kind: Which, position: u64, what: &'static str) -> ReadError {
        let reason = SegmentCorruption::Invalid { what };
        match (&self.lists, kind) {
            (Some(l), Which::Postings) => l.postings.stream.corrupt(position, reason),
            (Some(l), Which::Freqs) => l.freqs.stream.corrupt(position, reason),
            (Some(l), Which::Skip) => match &l.skip {
                Some(s) => s.stream.corrupt(position, reason),
                None => l.postings.stream.corrupt(position, reason),
            },
            (Some(l), Which::Positions) => match &l.positions {
                Some(p) => p.stream.corrupt(position, reason),
                None => l.postings.stream.corrupt(position, reason),
            },
            (None, _) => ReadError::Section {
                kind: super::super::SectionKind::Postings,
                field: u32::MAX,
                position,
                reason,
            },
        }
    }

    /// Reads and validates the skip entries through entry `k`, keeping each one's walk data and its pairs.
    ///
    /// A run of entries at a time where it can (ROADMAP 15.2.38, [`Self::load_run`]), one entry at a time otherwise.
    /// Either way an entry is validated by [`Self::check_entry`], in order, and an invalid entry fails only a read
    /// that needs it: a run that meets one past `k` stops before it, and the read that reaches it fails as before.
    fn load_entries(&mut self, k: usize) -> Result<(), ReadError> {
        while self.entries.len() <= k {
            if !self.load_run(k)? {
                let e = self.read_entry(self.entries.len())?;
                // At most one entry per 128 docids, but a long list can still need more than the allocator has.
                if self.entries.try_reserve(1).is_err()
                    || self.bounds.try_reserve(1).is_err()
                    || self.min_norms.try_reserve(1).is_err()
                {
                    return Err(self.out_of_memory(Which::Skip));
                }
                self.push_entry(&e);
            }
        }
        Ok(())
    }

    /// Keeps a validated entry: its walk data, its pairs and its block's `min_norm` (its last used pair's norm).
    fn push_entry(&mut self, e: &SkipEntry) {
        let min_norm = e
            .pairs
            .iter()
            .take_while(|p| p.tf != 0)
            .last()
            .map_or(0, |p| p.norm);
        self.entries.push(e.entry);
        self.bounds.push(e.pairs);
        self.min_norms.push(min_norm);
    }

    /// Reads the entries from the next unread one as a run (ROADMAP 15.2.38): through entry `k` and up to
    /// [`RUN_AHEAD`] past it, as many as lie whole in the decoded block of the `Skip` stream that holds the first, with
    /// one look at that block and one reservation, each entry's fields taken from its fixed bytes and validated by
    /// [`Self::check_entry`] as [`Self::read_entry`] validates them. A mostly skipped list reads every entry it
    /// passes (the bounds are what skip its blocks), and one at a time that cost about 300 cycles per entry, most of
    /// it the reader's calls and their results, not the checks (`docs/perf/2026-12-03-skip-entries-cache.md` §2).
    ///
    /// `Ok(false)` when it read nothing, and the next entry is read alone: the segment has 40-byte entries (written
    /// before `skip_pairs`), the entry straddles two blocks or ends past the stream, or the reservation fails; each of
    /// those reads the entry, or fails, exactly as before. A Skip block that does not read is that error, the one
    /// [`Self::read_entry`] would return: a run loads its block only when the first entry lies whole in it, where the
    /// entry alone would load the same block. An entry that fails its checks
    /// is that error if it is at or before `k` (the read needs it, and [`Self::read_entry`] would fail the same
    /// way), and otherwise ends the run before it: entries are only kept validated, in order.
    fn load_run(&mut self, k: usize) -> Result<bool, ReadError> {
        let first = self.entries.len();
        let (Some(skip_off), true) = (self.info.skip, self.pairs) else {
            return Ok(false);
        };
        let block_count = usize::try_from(self.block_count).unwrap_or(usize::MAX);
        let wanted = block_count
            .min(k.saturating_add(1).saturating_add(RUN_AHEAD))
            .saturating_sub(first);
        let Some(start) = u64::try_from(first)
            .ok()
            .and_then(|j| j.checked_mul(skip_entry_len(true)))
            .and_then(|o| o.checked_add(skip_off))
        else {
            return Ok(false);
        };
        let Some(cursor) = self.lists.as_mut().and_then(|l| l.skip.as_mut()) else {
            return Ok(false);
        };
        let Some((block, bytes)) = cursor.shared_run(start, skip_entry_len(true), wanted)? else {
            return Ok(false);
        };
        let Some(run) = block.get(bytes) else {
            return Ok(false);
        };
        let n = run.len() / SKIP_PAIRS_LEN;
        if n == 0
            || self.entries.try_reserve(n).is_err()
            || self.bounds.try_reserve(n).is_err()
            || self.min_norms.try_reserve(n).is_err()
        {
            return Ok(false);
        }
        let (entries, _) = run.as_chunks::<SKIP_PAIRS_LEN>();
        let mut at = start;
        for (i, bytes) in entries.iter().enumerate() {
            let j = first.saturating_add(i);
            bump(Counter::SkipEntriesRead);
            let e = entry_of(bytes);
            if let Err(err) = self.check_entry(j, at, &e) {
                return if j <= k { Err(err) } else { Ok(true) };
            }
            self.push_entry(&e);
            at = at.saturating_add(skip_entry_len(true));
        }
        Ok(true)
    }

    /// Skip entry `k`'s walk data, reading and validating the entries before it first.
    fn entry(&mut self, k: u32) -> Result<Entry, ReadError> {
        let k = usize::try_from(k).unwrap_or(usize::MAX);
        self.load_entries(k)?;
        self.entries
            .get(k)
            .copied()
            .ok_or_else(|| self.corrupt(Which::Skip, 0, "a missing skip entry"))
    }

    /// Skip entry `k`'s last docid, as [`Self::entry`] reads it, without copying the entry.
    #[inline]
    fn last_of(&mut self, k: u32) -> Result<u32, ReadError> {
        let k = usize::try_from(k).unwrap_or(usize::MAX);
        if let Some(e) = self.entries.get(k) {
            return Ok(e.last_docid);
        }
        self.last_of_unread(k)
    }

    /// [`Self::last_of`] of an entry not read yet: kept out of line, so the walk's loop stays small.
    #[cold]
    #[inline(never)]
    fn last_of_unread(&mut self, k: usize) -> Result<u32, ReadError> {
        self.load_entries(k)?;
        self.entries
            .get(k)
            .map(|e| e.last_docid)
            .ok_or_else(|| self.corrupt(Which::Skip, 0, "a missing skip entry"))
    }

    /// The bounds of block `k`, from its entry and its pairs, once read.
    fn block_max_at(&self, k: usize) -> Option<BlockMax> {
        let e = self.entries.get(k)?;
        let pairs = self.bounds.get(k)?;
        Some(BlockMax::with_pairs(e.last_docid, *pairs))
    }

    /// Block `k`'s largest frequency, once its entry is read: its first pair's `tf` (SPEC §5.3.2).
    fn max_tf_at(&self, k: u32) -> u32 {
        usize::try_from(k)
            .ok()
            .and_then(|k| self.bounds.get(k))
            .and_then(|p| p.first())
            .map_or(0, |p| p.tf)
    }

    fn read_entry(&mut self, j: usize) -> Result<SkipEntry, ReadError> {
        bump(Counter::SkipEntriesRead);
        let skip_off = self
            .info
            .skip
            .ok_or_else(|| self.corrupt(Which::Skip, 0, "a missing skip entry"))?;
        let j_u32 = u32::try_from(j).unwrap_or(u32::MAX);
        if j_u32 >= self.block_count {
            return Err(self.corrupt(Which::Skip, skip_off, "a skip entry past the list"));
        }
        let len = skip_entry_len(self.pairs);
        let at = u64::try_from(j)
            .ok()
            .and_then(|j| j.checked_mul(len))
            .and_then(|o| o.checked_add(skip_off))
            .ok_or_else(|| self.corrupt(Which::Skip, skip_off, "skip_off"))?;
        let cursor = self
            .lists
            .as_mut()
            .and_then(|l| l.skip.as_mut())
            .ok_or_else(|| missing(Which::Skip))?;
        let stream = cursor.stream;
        let mut r = cursor.reader(at, at.saturating_add(len))?;
        let read = parse_entry(&mut r, self.pairs).map_err(|e| stream.error(e))?;
        self.check_entry(j, at, &read)?;
        Ok(read)
    }

    /// The rules of skip entry `j`, read at stream position `at`, given the entries before it (SPEC §5.3.2): its
    /// pairs, its offsets against the term's lists and the previous entry's, its last docid against the previous
    /// one's and `doc_count`. The one validation of [`Self::read_entry`] and [`Self::load_run`].
    #[inline]
    fn check_entry(&self, j: usize, at: u64, read: &SkipEntry) -> Result<(), ReadError> {
        let j_u32 = u32::try_from(j).unwrap_or(u32::MAX);
        self.check_pairs(read, at)?;
        let e = &read.entry;

        let bad = |what| Err(self.corrupt(Which::Skip, at, what));
        let info = &self.info;
        let positions_start = info.positions.as_ref().map_or(0, |p| p.start);
        let positions_end = info.positions.as_ref().map_or(1, |p| p.end);
        match self.entries.last() {
            None => {
                if (e.postings_off, e.freqs_off, e.positions_off)
                    != (info.postings.start, info.freqs.start, positions_start)
                {
                    return bad("the first skip entry's offsets differ from the term info's");
                }
            }
            Some(p) => {
                let positions_grow = info.positions.is_none() || e.positions_off > p.positions_off;
                if e.postings_off <= p.postings_off || e.freqs_off <= p.freqs_off || !positions_grow
                {
                    return bad("skip entry offsets that do not increase");
                }
            }
        }
        if info.positions.is_none() && e.positions_off != 0 {
            return bad("a positions_off without Positions");
        }
        if e.postings_off >= info.postings.end
            || e.freqs_off >= info.freqs.end
            || e.positions_off >= positions_end
        {
            return bad("skip entry offsets past the term's lists");
        }
        // The block's `n` docids follow the previous block's last: its last is at least `prev + n`.
        let n = u64::try_from(self.count_in(j_u32)).unwrap_or(128);
        let min_last = self
            .entries
            .last()
            .map_or(0, |p| u64::from(p.last_docid).saturating_add(1))
            .saturating_add(n.saturating_sub(1));
        if u64::from(e.last_docid) < min_last || e.last_docid >= self.doc_count {
            return bad("a skip entry's last_docid");
        }
        Ok(())
    }

    /// The rules of an entry's bounding pairs (SPEC §5.3.2): at least one, the unused slots zero after the used
    /// ones, `tf` strictly decreasing and `norm` strictly decreasing too (so none covers another), each within the
    /// term's bounds, and every norm 0 in a `keyword` field. Whether they cover the block is `Segment::verify`'s
    /// check and, per document scored, the matcher's (SPEC §7.3).
    fn check_pairs(&self, e: &SkipEntry, at: u64) -> Result<(), ReadError> {
        let bad = |what| Err(self.corrupt(Which::Skip, at, what));
        let used = e.pairs.iter().take_while(|p| p.tf != 0).count();
        if used == 0 {
            return bad("a skip entry without a bounding pair");
        }
        if e.pairs
            .get(used..)
            .unwrap_or_default()
            .iter()
            .any(|p| *p != BlockPair::NONE)
        {
            return bad("a used pair slot after an unused one");
        }
        let pairs = e.pairs.get(..used).unwrap_or_default();
        for pair in pairs.windows(2) {
            if let [a, b] = pair
                && (b.tf >= a.tf || b.norm >= a.norm)
            {
                return bad("bounding pairs out of order");
            }
        }
        for p in pairs {
            if p.tf > self.info.max_tf() || p.norm < self.info.min_norm() {
                return bad("skip entry bounds outside the term's");
            }
            if self.keyword && p.norm != 0 {
                return bad("a min_norm in a keyword field");
            }
        }
        Ok(())
    }

    fn extent(&mut self, k: u32) -> Result<Extent, ReadError> {
        if self.info.skip.is_none() {
            return Ok(Extent {
                postings: self.info.postings.clone(),
                freqs: self.info.freqs.clone(),
                positions: self.info.positions.clone(),
                prev: None,
                last: None,
                max_tf: self.info.max_tf(),
            });
        }
        let e = self.entry(k)?;
        let next_k = k.saturating_add(1);
        let next = if next_k < self.block_count {
            Some(self.entry(next_k)?)
        } else {
            None
        };
        let prev = match k.checked_sub(1) {
            Some(p) => Some(self.last_of(p)?),
            None => None,
        };
        let max_tf = self.max_tf_at(k);
        let info = &self.info;
        Ok(Extent {
            postings: e.postings_off..next.map_or(info.postings.end, |n| n.postings_off),
            freqs: e.freqs_off..next.map_or(info.freqs.end, |n| n.freqs_off),
            positions: info
                .positions
                .as_ref()
                .map(|p| e.positions_off..next.map_or(p.end, |n| n.positions_off)),
            prev,
            last: Some(e.last_docid),
            max_tf,
        })
    }

    /// Decodes block `k`'s docids.
    fn load_block(&mut self, k: u32) -> Result<(), ReadError> {
        self.block = None;
        self.tfs_of = None;
        self.positions_at = None;
        let ext = self.extent(k)?;
        let n = self.count_in(k);
        let lists = self
            .lists
            .as_mut()
            .ok_or_else(|| missing(Which::Postings))?;
        let stream = lists.postings.stream;
        // The largest a block can be (SPEC §5.2.1), checked before anything is read: a crafted extent must not make
        // the reader decode more.
        let max = if n == BLOCK_LEN {
            1 + 4 + 16 * 32
        } else {
            1 + 5 * MAX_TAIL
        };
        if ext.postings.end.saturating_sub(ext.postings.start) > max {
            return Err(stream.corrupt(
                ext.postings.start,
                SegmentCorruption::Invalid {
                    what: "a postings block longer than any block can be",
                },
            ));
        }
        let mut r = lists
            .postings
            .reader(ext.postings.start, ext.postings.end)?;
        if n == BLOCK_LEN {
            let header = r
                .read_postings_block(ext.prev, &mut self.docs)
                .map_err(|e| stream.error(e))?;
            if self.strict
                && gaps(&self.docs, ext.prev).is_none_or(|g| header.width != BitWidth::of(&g))
            {
                return Err(not_minimal(stream, ext.postings.start));
            }
        } else {
            let got = r
                .read_postings_tail(ext.prev, &mut self.docs)
                .map_err(|e| stream.error(e))?;
            if got != n {
                return Err(stream.corrupt(
                    ext.postings.start,
                    SegmentCorruption::Invalid {
                        what: "a tail count other than df mod 128",
                    },
                ));
            }
        }
        if !r.is_empty() {
            return Err(stream.corrupt(r.offset(), SegmentCorruption::TrailingBytes));
        }
        let last = self.docs.get(n.saturating_sub(1)).copied().unwrap_or(0);
        if last >= self.doc_count {
            return Err(stream.corrupt(
                ext.postings.start,
                SegmentCorruption::Invalid {
                    what: "a docid at or above doc_count",
                },
            ));
        }
        if ext.last.is_some_and(|l| l != last) {
            return Err(stream.corrupt(
                ext.postings.start,
                SegmentCorruption::Invalid {
                    what: "a block whose last docid differs from its skip entry",
                },
            ));
        }
        bump(Counter::BlocksDecoded);
        self.len = n;
        self.block = Some(k);
        Ok(())
    }

    /// Decodes the current block's frequencies.
    fn load_freqs(&mut self) -> Result<(), ReadError> {
        let Some(k) = self.block else {
            return Ok(());
        };
        if self.tfs_of == Some(k) {
            return Ok(());
        }
        let ext = self.extent(k)?;
        let n = self.len;
        let lists = self.lists.as_mut().ok_or_else(|| missing(Which::Freqs))?;
        let stream = lists.freqs.stream;
        let n_u64 = u64::try_from(n).unwrap_or(128);
        if ext.freqs.end.saturating_sub(ext.freqs.start) > max_run_len(n_u64) {
            return Err(stream.corrupt(
                ext.freqs.start,
                SegmentCorruption::Invalid {
                    what: "a frequency run longer than any run of its length can be",
                },
            ));
        }
        let mut r = lists.freqs.reader(ext.freqs.start, ext.freqs.end)?;
        let tfs = self.tfs.get_mut(..n).unwrap_or_default();
        if let Some(at) = read_run_into(&mut r, tfs, self.strict).map_err(|e| stream.error(e))? {
            return Err(not_minimal(stream, at));
        }
        if !r.is_empty() {
            return Err(stream.corrupt(r.offset(), SegmentCorruption::TrailingBytes));
        }
        // One pass over the slice (ROADMAP 15.2.35; two before, an unsigned maximum the baseline x86-64 target has
        // no instruction for, then the shift): each value shifted by one, and flagged when it is at or above
        // `max_tf` (`tf + 1 > max_tf`, `u32::MAX` included). The error is the block's, whichever value is over, as
        // before; the values are then left shifted, which nothing reads (`tfs_of` is not set and the iterator ends).
        let mut over = false;
        for tf in &mut *tfs {
            over |= *tf >= ext.max_tf;
            *tf = tf.wrapping_add(1);
        }
        if over {
            return Err(stream.corrupt(
                ext.freqs.start,
                SegmentCorruption::Invalid {
                    what: "a frequency above its block's max_tf",
                },
            ));
        }
        bump(Counter::FreqBlocksDecoded);
        self.tfs_of = Some(k);
        Ok(())
    }

    /// Decodes the current document's positions (SPEC §5.3.3), reading its block's run only as far as that
    /// document's (ROADMAP 5.3.13).
    fn load_positions(&mut self) -> Result<(), ReadError> {
        let Some(k) = self.block else {
            return Ok(());
        };
        if self.positions_at == Some((k, self.cur)) {
            return Ok(());
        }
        self.positions_at = None;
        self.positions.clear();
        self.load_freqs()?;
        if self.run.block != Some(k) {
            let ext = self.extent(k)?;
            let Some(range) = ext.positions else {
                return Ok(());
            };
            let tfs = self.tfs.get(..self.len).unwrap_or_default();
            let total = tfs
                .iter()
                .fold(0_u64, |s, &t| s.saturating_add(u64::from(t)));
            let stream = self
                .lists
                .as_ref()
                .and_then(|l| l.positions.as_ref())
                .ok_or_else(|| missing(Which::Positions))?
                .stream;
            // Every value costs at least one byte per 128 (a packed group of width 0): a bound before reading.
            let bytes = range.end.saturating_sub(range.start);
            if total > bytes.saturating_mul(128)
                || total > self.info.ttf()
                || bytes > max_run_len(total)
            {
                return Err(stream.corrupt(
                    range.start,
                    SegmentCorruption::Invalid {
                        what: "a positions run whose length does not fit its frequencies",
                    },
                ));
            }
            self.run.start(k, range, total);
        }
        let tfs = self.tfs.get(..self.len).unwrap_or_default();
        let start = tfs
            .get(..self.cur)
            .unwrap_or_default()
            .iter()
            .fold(0_u64, |s, &t| s.saturating_add(u64::from(t)));
        let tf = tfs.get(self.cur).copied().unwrap_or(0);
        let cursor = self
            .lists
            .as_mut()
            .and_then(|l| l.positions.as_mut())
            .ok_or_else(|| missing(Which::Positions))?;
        self.run
            .read_doc(cursor, start, tf, self.strict, &mut self.positions)?;
        self.positions_at = Some((k, self.cur));
        Ok(())
    }
}

/// The positions run of one postings block (SPEC §5.3.3), read a document at a time (ROADMAP 5.3.13). Documents come
/// in docid order, so the run is read forward: a packed group no asked-for document needs is skipped by its width
/// byte, unpacked only with `strict`. Memory holds one group and one document's positions.
#[derive(Debug)]
struct PositionsRun {
    /// The block whose run this is.
    block: Option<u32>,
    range: Range<u64>,
    /// Values in the run (the block's `Σ tf`).
    total: u64,
    /// The next value to read, and where it (or its group) starts once `group` is used up.
    next: u64,
    at: u64,
    /// The unpacked group `values` holds.
    group: Option<u64>,
    values: [u32; BLOCK_LEN],
}

impl Default for PositionsRun {
    fn default() -> Self {
        Self {
            block: None,
            range: 0..0,
            total: 0,
            next: 0,
            at: 0,
            group: None,
            values: [0; BLOCK_LEN],
        }
    }
}

/// Values per packed group, as a `u64`.
const GROUP: u64 = 128;

impl PositionsRun {
    /// Starts reading block `block`'s run of `total` values, at `range`.
    fn start(&mut self, block: u32, range: Range<u64>, total: u64) {
        self.block = Some(block);
        self.at = range.start;
        self.range = range;
        self.total = total;
        self.next = 0;
        self.group = None;
    }

    /// Values held in packed groups; the rest are varints.
    fn packed(&self) -> u64 {
        (self.total / GROUP).saturating_mul(GROUP)
    }

    /// The run ends before the value it is asked for.
    fn short(&self, stream: &Stream<'_>) -> ReadError {
        stream.corrupt(
            self.at,
            SegmentCorruption::Invalid {
                what: "a positions run shorter than its frequencies",
            },
        )
    }

    /// The width and end of the packed group at `at`, which must lie in the run.
    fn group_at(&self, cursor: &mut Cursor<'_>) -> Result<(BitWidth, u64), ReadError> {
        let stream = cursor.stream;
        if self.at >= self.range.end {
            return Err(self.short(&stream));
        }
        let width = cursor
            .reader(self.at, self.at.saturating_add(1))?
            .read_bit_width()
            .map_err(|e| stream.error(e))?;
        let len = u64::try_from(width.packed_len()).unwrap_or(u64::MAX);
        let end = self.at.saturating_add(1).saturating_add(len);
        if end > self.range.end {
            return Err(self.short(&stream));
        }
        Ok((width, end))
    }

    /// Moves past the packed group at `at` without unpacking it.
    fn skip_group(&mut self, cursor: &mut Cursor<'_>) -> Result<(), ReadError> {
        let (_, end) = self.group_at(cursor)?;
        self.at = end;
        self.next = self.next.saturating_add(GROUP);
        Ok(())
    }

    /// Value `next`, then moves past it.
    fn value(&mut self, cursor: &mut Cursor<'_>, strict: bool) -> Result<u32, ReadError> {
        let stream = cursor.stream;
        let i = self.next;
        if i < self.packed() {
            let g = i / GROUP;
            if self.group != Some(g) {
                let (width, end) = self.group_at(cursor)?;
                let mut r = cursor.reader(self.at.saturating_add(1), end)?;
                r.read_packed_block(width, &mut self.values)
                    .map_err(|e| stream.error(e))?;
                if strict && width != BitWidth::of(&self.values) {
                    return Err(not_minimal(stream, self.at));
                }
                self.at = end;
                self.group = Some(g);
            }
            self.next = i.saturating_add(1);
            let slot = usize::try_from(i % GROUP).unwrap_or(BLOCK_LEN);
            return Ok(self.values.get(slot).copied().unwrap_or(0));
        }
        if self.at >= self.range.end {
            return Err(self.short(&stream));
        }
        let end = self.range.end.min(self.at.saturating_add(5));
        let mut r = cursor.reader(self.at, end)?;
        let v = r.read_varint_u32().map_err(|e| stream.error(e))?;
        self.at = r.offset();
        self.next = i.saturating_add(1);
        Ok(v)
    }

    /// The `tf` positions of the document whose values start at `start` into `out`: the first as is, then deltas.
    fn read_doc(
        &mut self,
        cursor: &mut Cursor<'_>,
        start: u64,
        tf: u32,
        strict: bool,
        out: &mut Vec<u32>,
    ) -> Result<(), ReadError> {
        let stream = cursor.stream;
        if start < self.next {
            // Defensive: `Postings` only moves forward within a block, so this does not happen today. If it did, the
            // run would be read again from its start.
            let (block, range, total) = (self.block, self.range.clone(), self.total);
            self.start(block.unwrap_or(0), range, total);
        }
        while self.next < start {
            let whole_group = self.next < self.packed()
                && self.next.is_multiple_of(GROUP)
                && start >= self.next.saturating_add(GROUP);
            if whole_group && !strict {
                self.skip_group(cursor)?;
            } else {
                self.value(cursor, strict)?;
            }
        }
        out.clear();
        let mut position = 0_u32;
        for _ in 0..tf {
            let delta = self.value(cursor, strict)?;
            position = position.checked_add(delta).ok_or_else(|| {
                stream.corrupt(
                    self.range.start,
                    SegmentCorruption::Invalid {
                        what: "a position above u32::MAX",
                    },
                )
            })?;
            // Grown as values are decoded, so memory follows what the run holds, not what `tf` claims.
            if out.len() == out.capacity() && out.try_reserve(BLOCK_LEN).is_err() {
                return Err(stream.error(persia_format::Error::OutOfMemory {
                    bytes: u64::from(tf).checked_mul(4),
                }));
            }
            out.push(position);
        }
        if self.next == self.total && self.at != self.range.end {
            return Err(stream.corrupt(self.at, SegmentCorruption::TrailingBytes));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum Which {
    Postings,
    Freqs,
    Skip,
    Positions,
}

/// Most entries past the one asked for that [`Postings::load_run`] reads in a run (ROADMAP 15.2.38): 32 entries,
/// 4 096 documents, 1 536 bytes. Enough that a list walked to its end reads its entries in few runs; few enough that a
/// walk that stops early validates little it does not use.
const RUN_AHEAD: usize = 32;

/// The fields of one 48-byte `Skip` entry (SPEC §5.3.2, the `skip_pairs` layout): what [`parse_entry`] reads from
/// the same bytes, from fixed offsets of an array that cannot be short.
#[inline]
fn entry_of(b: &[u8; SKIP_PAIRS_LEN]) -> SkipEntry {
    let u32_at = |at: usize| {
        let mut v = [0_u8; 4];
        if let Some(s) = b.get(at..at.saturating_add(4)) {
            v.copy_from_slice(s);
        }
        u32::from_le_bytes(v)
    };
    let u64_at = |at: usize| {
        let mut v = [0_u8; 8];
        if let Some(s) = b.get(at..at.saturating_add(8)) {
            v.copy_from_slice(s);
        }
        u64::from_le_bytes(v)
    };
    let mut pairs = [BlockPair::NONE; BLOCK_PAIRS];
    for (slot, at) in pairs.iter_mut().zip([28_usize, 33, 38, 43]) {
        *slot = BlockPair {
            tf: u32_at(at),
            norm: b.get(at.saturating_add(4)).copied().unwrap_or(0),
        };
    }
    SkipEntry {
        entry: Entry {
            last_docid: u32_at(0),
            postings_off: u64_at(4),
            freqs_off: u64_at(12),
            positions_off: u64_at(20),
        },
        pairs,
    }
}

/// Reads one `Skip` entry's bytes (SPEC §5.3.2): the 48-byte layout with four pair slots when `with_pairs`, else
/// the 40-byte layout written before ROADMAP 15.2.33, whose `max_tf` and `min_norm` are the block's one pair.
fn parse_entry(r: &mut Reader<'_>, with_pairs: bool) -> Result<SkipEntry, persia_format::Error> {
    let last_docid = r.read_u32()?;
    let mut pairs = [BlockPair::NONE; BLOCK_PAIRS];
    if with_pairs {
        let postings_off = r.read_u64()?;
        let freqs_off = r.read_u64()?;
        let positions_off = r.read_u64()?;
        for slot in &mut pairs {
            let tf = r.read_u32()?;
            let norm = r.read_u8()?;
            *slot = BlockPair { tf, norm };
        }
        return Ok(SkipEntry {
            entry: Entry {
                last_docid,
                postings_off,
                freqs_off,
                positions_off,
            },
            pairs,
        });
    }
    let max_tf = r.read_u32()?;
    let postings_off = r.read_u64()?;
    let freqs_off = r.read_u64()?;
    let positions_off = r.read_u64()?;
    let min_norm = r.read_u8()?;
    r.expect_zeros(7)?;
    pairs[0] = BlockPair {
        tf: max_tf,
        norm: min_norm,
    };
    Ok(SkipEntry {
        entry: Entry {
            last_docid,
            postings_off,
            freqs_off,
            positions_off,
        },
        pairs,
    })
}

/// Reads a run of `out.len()` values (SPEC §5.3.2): bit-packed 128-groups, then the rest as varints. With `strict`,
/// returns the position of the first group packed wider than its values need.
fn read_run_into(
    r: &mut Reader<'_>,
    out: &mut [u32],
    strict: bool,
) -> persia_format::Result<Option<u64>> {
    let (groups, rest) = out.as_chunks_mut::<BLOCK_LEN>();
    let mut wide = None;
    for group in groups {
        let at = r.offset();
        let width = r.read_bit_width()?;
        r.read_packed_block(width, group)?;
        if strict && wide.is_none() && width != BitWidth::of(group) {
            wide = Some(at);
        }
    }
    for v in rest {
        *v = r.read_varint_u32()?;
    }
    Ok(wide)
}

/// The delta-coding gaps of a full postings block that follows `prev` (SPEC §5.2.1), as the writer computes them;
/// `None` if the docids do not increase (the block decoded, so they do).
fn gaps(docs: &[u32; BLOCK_LEN], prev: Option<u32>) -> Option<[u32; BLOCK_LEN]> {
    let mut out = *docs;
    delta::encode_in_place(&mut out, prev).ok()?;
    Some(out)
}

/// A writer packs every group at the bit length of its largest value (SPEC §5.2.1).
fn not_minimal(stream: Stream<'_>, position: u64) -> ReadError {
    stream.corrupt(
        position,
        SegmentCorruption::Invalid {
            what: "a bit width other than the minimal",
        },
    )
}

/// A posting list without the section it needs: only an iterator of an empty index has none.
fn missing(which: Which) -> ReadError {
    let kind = match which {
        Which::Postings => super::super::SectionKind::Postings,
        Which::Freqs => super::super::SectionKind::Freqs,
        Which::Skip => super::super::SectionKind::Skip,
        Which::Positions => super::super::SectionKind::Positions,
    };
    ReadError::Section {
        kind,
        field: u32::MAX,
        position: 0,
        reason: SegmentCorruption::Invalid {
            what: "a posting list without its section",
        },
    }
}

/// Most docids in a tail block.
const MAX_TAIL: u64 = 127;

/// The longest a run of `n` values can be (SPEC §5.3.2): a width byte and 512 bytes per 128-group, then a varint of
/// at most 5 bytes per value.
fn max_run_len(n: u64) -> u64 {
    (n / 128)
        .saturating_mul(1 + 16 * 32)
        .saturating_add((n % 128).saturating_mul(5))
}
