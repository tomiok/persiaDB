//! Reading the logical stream of a block-framed section (SPEC §5.2): a range, a block at a time through the segment's
//! [`BlockCache`] (ROADMAP 5.3.11), or a range at a time through a [`Cursor`] that keeps the last block it read, so
//! sequential reads (postings blocks, skip entries, runs that span blocks) look each block up once.

use core::ops::Range;
use std::any::Any;
use std::sync::Arc;

use persia_format::Reader;
use persia_format::block::{BlockReader, BlockTable, ValidatedTable};

use super::super::SectionKind;
use super::cache::{BlockCache, Item};
use super::error::{ReadError, SegmentCorruption};
use super::source::Source;

/// A block-framed section whose block table was validated when the segment was opened.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stream<'s> {
    pub(super) kind: SectionKind,
    pub(super) field: u32,
    blocks: Blocks<'s>,
    /// The cache its blocks go through, and the segment instance they are keyed by; `None` decodes every read.
    cache: Option<(&'s BlockCache, u64)>,
}

/// Where a stream's blocks are.
#[derive(Debug, Clone, Copy)]
enum Blocks<'s> {
    /// The whole section, in memory or mapped.
    Mem(BlockReader<'s>),
    /// The section's table, kept; each block read from `source` when it is decoded (ADR-0073).
    Ranged {
        table: BlockTable<'s>,
        source: &'s Source,
        /// Where the section starts and how long it is, relative to the segment.
        start: u64,
        len: u64,
    },
}

impl Blocks<'_> {
    fn validated(&self) -> ValidatedTable {
        match self {
            Self::Mem(r) => r.validated(),
            Self::Ranged { table, len, .. } => table.validated(*len),
        }
    }

    fn len(&self) -> u64 {
        match self {
            Self::Mem(r) => r.len(),
            Self::Ranged { table, .. } => table.len(),
        }
    }

    fn block_count(&self) -> u32 {
        match self {
            Self::Mem(r) => r.block_count(),
            Self::Ranged { table, .. } => table.block_count(),
        }
    }

    fn block_size(&self) -> u32 {
        match self {
            Self::Mem(r) => r.block_size(),
            Self::Ranged { table, .. } => table.block_size(),
        }
    }
}

impl<'s> Stream<'s> {
    /// Opens the section `bytes`, which starts at absolute offset `base`.
    pub(super) fn open(
        kind: SectionKind,
        field: u32,
        bytes: &'s [u8],
        base: u64,
    ) -> Result<Self, ReadError> {
        let blocks = BlockReader::open(bytes, base).map_err(|source| ReadError::Block {
            kind,
            field,
            source,
        })?;
        Ok(Self {
            kind,
            field,
            blocks: Blocks::Mem(blocks),
            cache: None,
        })
    }

    /// The section at `section` (relative to the segment start) of a segment read by ranges, whose last bytes `tail`
    /// hold its block table, starting at absolute offset `base`: the table validated in full when `table` is `None`,
    /// else rebuilt from what an earlier call validated, in O(1) (ROADMAP 5.3.10). Blocks are read from `source` when
    /// decoded (ADR-0073).
    pub(super) fn ranged(
        kind: SectionKind,
        field: u32,
        tail: &'s [u8],
        base: u64,
        source: &'s Source,
        section: Range<u64>,
        table: Option<ValidatedTable>,
    ) -> Result<Self, ReadError> {
        let len = section.end.saturating_sub(section.start);
        let table = match table {
            Some(v) => BlockTable::reopen(tail, base, v),
            None => BlockTable::open(tail, len, base),
        }
        .map_err(|source| ReadError::Block {
            kind,
            field,
            source,
        })?;
        Ok(Self {
            kind,
            field,
            blocks: Blocks::Ranged {
                table,
                source,
                start: section.start,
                len,
            },
            cache: None,
        })
    }

    /// Rebuilds the reader of `bytes`, whose block table [`Stream::open`] validated as `table` (ROADMAP 5.3.10).
    pub(super) fn reopen(
        kind: SectionKind,
        field: u32,
        bytes: &'s [u8],
        base: u64,
        table: ValidatedTable,
    ) -> Result<Self, ReadError> {
        let blocks =
            BlockReader::reopen(bytes, base, table).map_err(|source| ReadError::Block {
                kind,
                field,
                source,
            })?;
        Ok(Self {
            kind,
            field,
            blocks: Blocks::Mem(blocks),
            cache: None,
        })
    }

    /// The same stream, its blocks read through `cache` under segment instance `segment`.
    pub(super) fn cached(self, cache: &'s BlockCache, segment: u64) -> Self {
        Self {
            cache: Some((cache, segment)),
            ..self
        }
    }

    /// Item `item` of this section from the segment's cache, decoded by `decode` (with what it costs in bytes) on a
    /// miss, or on every call for a stream without a cache (ROADMAP 7.5.5).
    pub(super) fn cached_item<T: Any + Send + Sync>(
        &self,
        item: Item,
        decode: impl FnOnce() -> Result<(T, u64), ReadError>,
    ) -> Result<Arc<T>, ReadError> {
        match self.cache {
            Some((cache, segment)) => {
                cache.get_item(segment, (self.kind, self.field, item), decode)
            }
            None => decode().map(|(value, _)| Arc::new(value)),
        }
    }

    /// What [`Stream::open`] validated, for [`Stream::reopen`].
    pub(super) fn validated(&self) -> ValidatedTable {
        self.blocks.validated()
    }

    /// Length of the stream.
    pub(super) fn len(&self) -> u64 {
        self.blocks.len()
    }

    /// A corruption of this section at stream position `position`.
    pub(super) fn corrupt(&self, position: u64, reason: SegmentCorruption) -> ReadError {
        ReadError::Section {
            kind: self.kind,
            field: self.field,
            position,
            reason,
        }
    }

    /// Maps an error of a [`Reader`] over this stream's bytes (positions as offsets) or of its blocks.
    pub(super) fn error(&self, e: persia_format::Error) -> ReadError {
        match e {
            persia_format::Error::Corrupt { offset, reason } => self.corrupt(offset, reason.into()),
            source => ReadError::Block {
                kind: self.kind,
                field: self.field,
                source,
            },
        }
    }

    /// The bytes `start..end` of the stream appended to `out`; a range past the stream is corruption (positions
    /// come from the segment).
    pub(super) fn read_range(
        &self,
        start: u64,
        end: u64,
        out: &mut Vec<u8>,
    ) -> Result<(), ReadError> {
        let len = end
            .checked_sub(start)
            .filter(|_| end <= self.len())
            .ok_or_else(|| {
                self.corrupt(
                    start,
                    SegmentCorruption::Invalid {
                        what: "a range past the end of its stream",
                    },
                )
            })?;
        // The bytes are decoded into `out`: reserve first, so a large stream fails cleanly instead of aborting.
        let reserve = usize::try_from(len).unwrap_or(usize::MAX);
        out.try_reserve_exact(reserve)
            .map_err(|_| self.error(persia_format::Error::OutOfMemory { bytes: Some(len) }))?;
        match self.blocks {
            Blocks::Mem(r) => r.read_range(start, len, out).map_err(|e| self.error(e)),
            Blocks::Ranged { .. } => self.read_range_ranged(start, len, out),
        }
    }

    /// [`Stream::read_range`] of a ranged stream, block by block as [`BlockReader::read_range`] reads one in memory, but
    /// through the cache, so a block read from the file is decoded once; `out` keeps its length on error.
    fn read_range_ranged(&self, start: u64, len: u64, out: &mut Vec<u8>) -> Result<(), ReadError> {
        if len == 0 {
            return Ok(());
        }
        let end = start.saturating_add(len);
        let block_size = self.block_size();
        let first = start.checked_div(block_size).unwrap_or(0);
        let last = end.saturating_sub(1).checked_div(block_size).unwrap_or(0);
        let rollback = out.len();
        for index in first..=last {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            let scratch = match self.block(index) {
                Ok(block) => block,
                Err(e) => {
                    out.truncate(rollback);
                    return Err(e);
                }
            };
            let block_start = u64::from(index).saturating_mul(block_size);
            let lo = usize::try_from(start.saturating_sub(block_start)).unwrap_or(usize::MAX);
            let hi = usize::try_from(end.saturating_sub(block_start)).unwrap_or(usize::MAX);
            out.extend_from_slice(scratch.get(lo..hi.min(scratch.len())).unwrap_or_default());
        }
        Ok(())
    }

    /// Block `index`, decoded into `out` (cleared first), bypassing the cache. A ranged stream reads the block's bytes
    /// from its source first (ADR-0073).
    pub(super) fn read_block(&self, index: u32, out: &mut Vec<u8>) -> Result<(), ReadError> {
        self.read_block_from(index, out, false)
    }

    /// [`Stream::read_block`]; `counted` when the read stands for a block a keeping cache did not hold
    /// ([`Source::read`](super::source::Source::read)).
    fn read_block_from(
        &self,
        index: u32,
        out: &mut Vec<u8>,
        counted: bool,
    ) -> Result<(), ReadError> {
        out.clear();
        match self.blocks {
            Blocks::Mem(r) => r.read_block(index, out).map_err(|e| self.error(e)),
            Blocks::Ranged {
                table,
                source,
                start,
                ..
            } => {
                let range = table.block_range(index).map_err(|e| self.error(e))?;
                let bytes = source.read(
                    start.saturating_add(range.start)..start.saturating_add(range.end),
                    counted,
                )?;
                table
                    .decode_block(index, &bytes, out)
                    .map_err(|e| self.error(e))
            }
        }
    }

    /// Asks the source for blocks `first..=last` ahead of the reads that will decode them, as one range (SPEC §10.6,
    /// ROADMAP 15.2.49, ADR-0073 amended), without the blocks the cache holds at either end: nothing when it holds
    /// them all, when the stream's blocks are in memory, or when `first..=last` names no block of the stream. A
    /// hint: it reads nothing, decodes nothing, checks nothing and never fails.
    pub(super) fn advise_blocks(&self, first: u32, last: u32) {
        let Blocks::Ranged {
            table,
            source,
            start,
            ..
        } = self.blocks
        else {
            return;
        };
        let Some(end) = self.block_count().checked_sub(1) else {
            return;
        };
        let (mut first, mut last) = (first, last.min(end));
        if let Some((cache, segment)) = self.cache {
            while first <= last && cache.contains(segment, (self.kind, self.field, first)) {
                first = first.saturating_add(1);
            }
            while first < last && cache.contains(segment, (self.kind, self.field, last)) {
                last = last.saturating_sub(1);
            }
        }
        if first > last {
            return;
        }
        if let (Ok(a), Ok(b)) = (table.block_range(first), table.block_range(last)) {
            source.advise(start.saturating_add(a.start)..start.saturating_add(b.end));
        }
    }

    /// [`Self::advise_blocks`] for the blocks holding stream bytes `from..to`: nothing for an empty range or one that
    /// starts at or past the stream's end; a range that ends past it is cut to the stream.
    pub(super) fn advise_bytes(&self, from: u64, to: u64) {
        if let Some((first, last)) = self.blocks_of(from, to) {
            self.advise_blocks(first, last);
        }
    }

    /// The first and the last block holding stream bytes `from..to`, cut to the stream: `None` for an empty range or
    /// one that starts at or past the stream's end.
    pub(super) fn blocks_of(&self, from: u64, to: u64) -> Option<(u32, u32)> {
        let to = to.min(self.len());
        if from >= to {
            return None;
        }
        let size = self.block_size();
        let block = |position: u64| {
            position
                .checked_div(size)
                .map(|b| u32::try_from(b).unwrap_or(u32::MAX))
        };
        block(from).zip(block(to.saturating_sub(1)))
    }

    /// Block `index`, from the cache when it holds it.
    pub(super) fn block(&self, index: u32) -> Result<Arc<Vec<u8>>, ReadError> {
        let decode = || {
            let mut buf = Vec::new();
            // Read on a miss only: whether the cache that missed keeps blocks, so that the miss tells of the source.
            let counted = self.cache.is_some_and(|(cache, _)| cache.capacity() != 0);
            self.read_block_from(index, &mut buf, counted)?;
            Ok(buf)
        };
        match self.cache {
            Some((cache, segment)) => cache.get(segment, (self.kind, self.field, index), decode),
            None => decode().map(Arc::new),
        }
    }

    /// Fills `out` with the stream bytes from `start`, block by block through the cache.
    pub(super) fn read_into(&self, start: u64, out: &mut [u8]) -> Result<(), ReadError> {
        let end = start
            .checked_add(u64::try_from(out.len()).unwrap_or(u64::MAX))
            .filter(|&e| e <= self.len())
            .ok_or_else(|| {
                self.corrupt(
                    start,
                    SegmentCorruption::Invalid {
                        what: "a range past the end of its stream",
                    },
                )
            })?;
        let block_size = self.block_size();
        let mut pos = start;
        let mut written = 0_usize;
        while pos < end {
            let index = pos.checked_div(block_size).unwrap_or(0);
            let block_start = index.saturating_mul(block_size);
            let block = self.block(u32::try_from(index).unwrap_or(u32::MAX))?;
            let to_pos = end.min(block_start.saturating_add(block_size));
            let bytes =
                slice_of(&block, block_start, pos, to_pos).ok_or_else(|| short(self, pos))?;
            let next = written.saturating_add(bytes.len());
            out.get_mut(written..next)
                .ok_or_else(|| short(self, pos))?
                .copy_from_slice(bytes);
            written = next;
            pos = to_pos;
        }
        Ok(())
    }

    /// Calls `f` on a [`Reader`] over stream bytes `start..end` (its offsets are stream positions): borrowed from the
    /// cached block when they lie in one, copied otherwise.
    pub(super) fn with_reader<T>(
        &self,
        start: u64,
        end: u64,
        f: impl FnOnce(&mut Reader<'_>) -> Result<T, ReadError>,
    ) -> Result<T, ReadError> {
        let block_size = self.block_size();
        let index = start.checked_div(block_size).unwrap_or(0);
        let block_start = index.saturating_mul(block_size);
        let in_one_block =
            start < end && end <= self.len() && end.saturating_sub(block_start) <= block_size;
        if in_one_block {
            let block = self.block(u32::try_from(index).unwrap_or(u32::MAX))?;
            let bytes =
                slice_of(&block, block_start, start, end).ok_or_else(|| short(self, start))?;
            return f(&mut Reader::with_base_offset(bytes, start));
        }
        // Across blocks: copied block by block through the cache, so each block is still decoded once.
        let len = end
            .checked_sub(start)
            .filter(|_| end <= self.len())
            .ok_or_else(|| {
                self.corrupt(
                    start,
                    SegmentCorruption::Invalid {
                        what: "a range past the end of its stream",
                    },
                )
            })?;
        let len_usize = usize::try_from(len).unwrap_or(usize::MAX);
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len_usize)
            .map_err(|_| self.error(persia_format::Error::OutOfMemory { bytes: Some(len) }))?;
        bytes.resize(len_usize, 0);
        self.read_into(start, &mut bytes)?;
        f(&mut Reader::with_base_offset(&bytes, start))
    }

    /// Calls `f` as [`Self::with_reader`] does, reading the bytes through `held` when they lie in one block (ROADMAP
    /// 15.2.40): from the block it holds when that is theirs, without a lookup, otherwise from the cache, and that
    /// block is held then.
    pub(super) fn with_reader_held<T>(
        &self,
        start: u64,
        end: u64,
        held: &mut HeldBlock,
        f: impl FnOnce(&mut Reader<'_>) -> Result<T, ReadError>,
    ) -> Result<T, ReadError> {
        let Some((index, block_start)) = self.one_block(start, end) else {
            return self.with_reader(start, end, f);
        };
        let block = self.block_held(index, held)?;
        let bytes = slice_of(block, block_start, start, end).ok_or_else(|| short(self, start))?;
        f(&mut Reader::with_base_offset(bytes, start))
    }

    /// Fills `out` with the stream bytes from `start` as [`Self::read_into`] does, through `held` as
    /// [`Self::with_reader_held`] reads them.
    pub(super) fn read_held(
        &self,
        start: u64,
        out: &mut [u8],
        held: &mut HeldBlock,
    ) -> Result<(), ReadError> {
        let end = start.saturating_add(u64::try_from(out.len()).unwrap_or(u64::MAX));
        let Some((index, block_start)) = self.one_block(start, end) else {
            return self.read_into(start, out);
        };
        let block = self.block_held(index, held)?;
        let bytes = slice_of(block, block_start, start, end).ok_or_else(|| short(self, start))?;
        out.copy_from_slice(bytes);
        Ok(())
    }

    /// The `u64` at stream position `at`, through `held` as [`Self::read_held`] reads it.
    pub(super) fn u64_held(&self, at: u64, held: &mut HeldBlock) -> Result<u64, ReadError> {
        let mut bytes = [0_u8; 8];
        self.read_held(at, &mut bytes, held)?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// Stream bytes `start..end` kept for later reads, as [`Self::with_reader`] reads them (ROADMAP 15.2.15): when they
    /// lie in one block, that block in `held` (looked up only when it is not the block `held` holds already, ROADMAP
    /// 15.2.40) and their range in it; otherwise `None`, and they are copied into `spill` (cleared first) block by
    /// block through the cache, `held` left as it was.
    pub(super) fn hold(
        &self,
        start: u64,
        end: u64,
        held: &mut HeldBlock,
        spill: &mut Vec<u8>,
    ) -> Result<Option<Range<usize>>, ReadError> {
        if let Some((index, block_start)) = self.one_block(start, end) {
            let block = self.block_held(index, held)?;
            let from = usize::try_from(start.saturating_sub(block_start)).ok();
            let to = usize::try_from(end.saturating_sub(block_start)).ok();
            let range = from
                .zip(to)
                .map(|(from, to)| from..to)
                .filter(|r| r.end <= block.len())
                .ok_or_else(|| short(self, start))?;
            return Ok(Some(range));
        }
        let len = end
            .checked_sub(start)
            .filter(|_| end <= self.len())
            .ok_or_else(|| {
                self.corrupt(
                    start,
                    SegmentCorruption::Invalid {
                        what: "a range past the end of its stream",
                    },
                )
            })?;
        let len_usize = usize::try_from(len).unwrap_or(usize::MAX);
        spill.clear();
        spill
            .try_reserve_exact(len_usize)
            .map_err(|_| self.error(persia_format::Error::OutOfMemory { bytes: Some(len) }))?;
        spill.resize(len_usize, 0);
        self.read_into(start, spill)?;
        Ok(None)
    }

    /// The block that holds all of stream bytes `start..end`, and where it starts: `None` when they are empty, pass the
    /// stream, or span two blocks.
    fn one_block(&self, start: u64, end: u64) -> Option<(u32, u64)> {
        let block_size = self.block_size();
        let index = start.checked_div(block_size).unwrap_or(0);
        let block_start = index.saturating_mul(block_size);
        let in_one_block =
            start < end && end <= self.len() && end.saturating_sub(block_start) <= block_size;
        in_one_block.then(|| (u32::try_from(index).unwrap_or(u32::MAX), block_start))
    }

    /// Block `index`, from `held` when it holds that block, otherwise from the cache, and then held.
    fn block_held<'h>(&self, index: u32, held: &'h mut HeldBlock) -> Result<&'h [u8], ReadError> {
        if held.as_ref().is_none_or(|(i, _)| *i != index) {
            *held = None;
            *held = Some((index, self.block(index)?));
        }
        Ok(held.as_ref().map_or(&[][..], |(_, block)| block.as_slice()))
    }

    /// The `u64` at stream position `at`.
    pub(super) fn u64_at(&self, at: u64) -> Result<u64, ReadError> {
        let mut bytes = [0_u8; 8];
        self.read_into(at, &mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// Number of framed blocks.
    pub(super) fn block_count(&self) -> u32 {
        self.blocks.block_count()
    }

    /// Uncompressed bytes per block.
    pub(super) fn block_size(&self) -> u64 {
        u64::from(self.blocks.block_size())
    }
}

/// Stream bytes `from..to` of a decoded block that starts at stream position `block_start`.
fn slice_of(block: &[u8], block_start: u64, from: u64, to: u64) -> Option<&[u8]> {
    let from = usize::try_from(from.checked_sub(block_start)?).ok()?;
    let to = usize::try_from(to.checked_sub(block_start)?).ok()?;
    block.get(from..to)
}

fn short(stream: &Stream<'_>, position: u64) -> ReadError {
    stream.corrupt(
        position,
        SegmentCorruption::Invalid {
            what: "a block shorter than its table says",
        },
    )
}

/// A decoded block of a stream and a range of its bytes ([`Cursor::shared_run`]).
pub(super) type SharedRun = (Arc<Vec<u8>>, Range<usize>);

/// A decoded block of a stream a reader keeps, and its index, to read it again without a lookup (ROADMAP 15.2.40).
pub(super) type HeldBlock = Option<(u32, Arc<Vec<u8>>)>;

/// Reads ranges of one stream, keeping the last block it read.
#[derive(Debug, Clone)]
pub(super) struct Cursor<'s> {
    pub(super) stream: Stream<'s>,
    block: Option<(u32, Arc<Vec<u8>>)>,
    spill: Vec<u8>,
}

impl<'s> Cursor<'s> {
    pub(super) fn new(stream: Stream<'s>) -> Self {
        Self {
            stream,
            block: None,
            spill: Vec::new(),
        }
    }

    /// Block `index`, kept until another is read.
    fn load(&mut self, index: u32) -> Result<&[u8], ReadError> {
        if self.block.as_ref().is_none_or(|(i, _)| *i != index) {
            self.block = None;
            self.block = Some((index, self.stream.block(index)?));
        }
        Ok(self.block.as_ref().map_or(&[][..], |(_, b)| b.as_slice()))
    }

    /// Stream bytes `start..end`, from the kept block when they lie in one block.
    pub(super) fn read(&mut self, start: u64, end: u64) -> Result<&[u8], ReadError> {
        let block_size = self.stream.block_size();
        let index = start.checked_div(block_size).unwrap_or(0);
        let block_start = index.saturating_mul(block_size);
        let in_one_block = start < end
            && end <= self.stream.len()
            && end.saturating_sub(block_start) <= block_size;
        if !in_one_block {
            self.spill.clear();
            if start < end && end <= self.stream.len() {
                self.read_spanning(start, end)?;
            } else {
                // Empty, or past the stream: `read_range` reports which.
                self.stream.read_range(start, end, &mut self.spill)?;
            }
            return Ok(&self.spill);
        }
        let stream = self.stream;
        let block = self.load(u32::try_from(index).unwrap_or(u32::MAX))?;
        // start..end lies in the block, which holds block_size bytes (or the stream's rest).
        slice_of(block, block_start, start, end).ok_or_else(|| short(&stream, start))
    }

    /// Copies stream bytes `start..end` (several blocks) into `spill` block by block through the kept block, which
    /// ends up holding the last one: a sequential reader looks every block up once.
    fn read_spanning(&mut self, start: u64, end: u64) -> Result<(), ReadError> {
        let block_size = self.stream.block_size();
        let len = usize::try_from(end.saturating_sub(start)).unwrap_or(usize::MAX);
        self.spill.try_reserve_exact(len).map_err(|_| {
            self.stream.error(persia_format::Error::OutOfMemory {
                bytes: end.checked_sub(start),
            })
        })?;
        let stream = self.stream;
        let mut pos = start;
        while pos < end {
            let index = pos.checked_div(block_size).unwrap_or(0);
            let block_start = index.saturating_mul(block_size);
            let to_pos = end.min(block_start.saturating_add(block_size));
            self.load(u32::try_from(index).unwrap_or(u32::MAX))?;
            let block = self.block.as_ref().map_or(&[][..], |(_, b)| b.as_slice());
            let bytes =
                slice_of(block, block_start, pos, to_pos).ok_or_else(|| short(&stream, pos))?;
            self.spill.extend_from_slice(bytes);
            pos = to_pos;
        }
        Ok(())
    }

    /// The decoded block that holds stream position `start`, kept as [`Self::read`] keeps it, and the range of it
    /// that holds the most of `count` records of `len` bytes from `start` that lie whole in it (ROADMAP 15.2.38: a
    /// run of `Skip` entries read with one look at their block). `None` when not even one does, `start` included
    /// past the stream: the caller reads that record alone.
    pub(super) fn shared_run(
        &mut self,
        start: u64,
        len: u64,
        count: usize,
    ) -> Result<Option<SharedRun>, ReadError> {
        let block_size = self.stream.block_size();
        let index = start.checked_div(block_size).unwrap_or(0);
        let block_start = index.saturating_mul(block_size);
        let block_end = block_start
            .saturating_add(block_size)
            .min(self.stream.len());
        let room = block_end
            .saturating_sub(start)
            .checked_div(len)
            .unwrap_or(0);
        let n = room.min(u64::try_from(count).unwrap_or(u64::MAX));
        if n == 0 {
            return Ok(None);
        }
        self.load(u32::try_from(index).unwrap_or(u32::MAX))?;
        let Some((_, block)) = &self.block else {
            return Ok(None);
        };
        let from = usize::try_from(start.saturating_sub(block_start)).unwrap_or(usize::MAX);
        let to = usize::try_from(n.saturating_mul(len))
            .ok()
            .and_then(|l| from.checked_add(l))
            .filter(|&to| to <= block.len());
        Ok(to.map(|to| (Arc::clone(block), from..to)))
    }

    /// A [`Reader`] over stream bytes `start..end`, whose offsets are stream positions.
    pub(super) fn reader(&mut self, start: u64, end: u64) -> Result<Reader<'_>, ReadError> {
        let bytes = self.read(start, end)?;
        Ok(Reader::with_base_offset(bytes, start))
    }
}
