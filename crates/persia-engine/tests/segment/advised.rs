//! Read-ahead hints of segments read by ranges (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended), through an in-memory
//! [`SegmentRanges`] that takes them, against [`MemRanges`], which takes none (the trait's default).
//!
//! Invariants:
//! 1. Corruption parity of the open: for a flipped byte anywhere in a segment and every first-read size, the open
//!    through a source that takes hints fails with the error of the open through one that takes none, or opens when
//!    that one opens, after the same reads in the same order; what then reads back, or fails, is the same. So a
//!    damaged footer, block table or raw section is reported as it was.
//! 2. Every hint of an open names a non-empty range inside the segment, also of a damaged one; reading a segment
//!    through its accessors gives no hint (a search's hints are its plan's and its statistics').
//! 3. The statistics' lookups (`SegmentStatistics::df`): the same `df` and, per segment, the same reads in the same
//!    order as over sources that take no hint; a hint names a range of the looked-up field's `TermInfo`, is given
//!    before that segment's own read, and never for the first segment a lookup reads nor before a field's
//!    `TermDict`s are checked (its first lookup).

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use persia_engine::schema::CollectionSchema;
use persia_engine::segment::{
    BlockCache, ReadError, SectionKind, Segment, SegmentRanges, WriteOptions,
};
use persia_engine::stats::{SegmentStatistics, StatisticsProvider};
use persia_format::ByteSource;
use proptest::prelude::*;

use super::ranged::{FIRSTS, MemRanges, cases, check};
use super::read::{expected, open, read_segment};
use super::{
    TAGS, WORDS, arb_doc, build, fixture_path, fixture_path_skip_pairs, id, schema, with_ids,
};

/// What a segment did to a [`Hinted`] source.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Read(Range<u64>),
    Hint(Range<u64>),
}

/// A [`MemRanges`] that takes hints: it records each one, in order with the reads that succeeded.
#[derive(Debug)]
struct Hinted {
    inner: Arc<MemRanges>,
    log: Mutex<Vec<Event>>,
}

impl Hinted {
    fn new(bytes: &[u8], base: u64, first: u64) -> Arc<Self> {
        Arc::new(Self {
            inner: MemRanges::new(bytes, base, first),
            log: Mutex::new(Vec::new()),
        })
    }

    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
}

impl SegmentRanges for Hinted {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn base_offset(&self) -> u64 {
        self.inner.base_offset()
    }

    fn first_read_len(&self) -> u64 {
        self.inner.first_read_len()
    }

    fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
        let bytes = self.inner.read(range.clone())?;
        self.log.lock().unwrap().push(Event::Read(range));
        Ok(bytes)
    }

    fn advise(&self, range: Range<u64>) {
        self.log.lock().unwrap().push(Event::Hint(range));
    }

    fn read_whole(&self) -> Result<ByteSource, ReadError> {
        let bytes = self.inner.read_whole()?;
        self.log.lock().unwrap().push(Event::Read(0..self.len()));
        Ok(bytes)
    }
}

fn split(events: &[Event]) -> (Vec<Range<u64>>, Vec<Range<u64>>) {
    let mut reads = Vec::new();
    let mut hints = Vec::new();
    for e in events {
        match e {
            Event::Read(r) => reads.push(r.clone()),
            Event::Hint(r) => hints.push(r.clone()),
        }
    }
    (reads, hints)
}

fn cache() -> Arc<BlockCache> {
    Arc::new(BlockCache::new(1 << 20))
}

/// Invariants 1 and 2 for one sequence of bytes, sound or not; `Err` says what differed. How many hints the open
/// gave.
fn parity(schema: &CollectionSchema, bytes: &[u8], base: u64, first: u64) -> Result<usize, String> {
    let plain = MemRanges::new(bytes, base, first);
    let hinted = Hinted::new(bytes, base, first);
    let without = Segment::open_ranged(Arc::clone(&plain) as _, schema, cache());
    let with = Segment::open_ranged(Arc::clone(&hinted) as _, schema, cache());
    let (reads, hints) = split(&hinted.take());
    if reads != plain.reads() {
        return Err(format!(
            "the opens read differently: {reads:?} with hints, {:?} without",
            plain.reads()
        ));
    }
    let len = bytes.len() as u64;
    if let Some(hint) = hints.iter().find(|h| h.start >= h.end || h.end > len) {
        return Err(format!("a hint for {hint:?} of a segment of {len} bytes"));
    }
    let (without, with) = match (without, with) {
        (Err(a), Err(b)) if a == b => return Ok(hints.len()),
        (Ok(a), Ok(b)) => (a, b),
        (a, b) => {
            return Err(format!(
                "the opens differ: {:?} with hints, {:?} without",
                b.err(),
                a.err()
            ));
        }
    };
    let (a, b) = (read_segment(schema, &without), read_segment(schema, &with));
    if a != b {
        return Err(format!(
            "the segments read differently: {:?} with hints, {:?} without",
            b.err(),
            a.err()
        ));
    }
    let (reads, later) = split(&hinted.take());
    if !later.is_empty() {
        return Err(format!("the accessors asked for {later:?}"));
    }
    let all = plain.reads();
    if all.len() < reads.len() || reads != all[all.len() - reads.len()..] {
        return Err("the accessors read differently".into());
    }
    Ok(hints.len())
}

/// Invariants 1 and 2 on the golden segments, sound and with one bit flipped at every `stride`-th byte (every byte
/// with the `slow` feature), at every first-read size.
#[test]
fn a_damaged_segment_opens_or_fails_through_hints_as_without() {
    let schema = schema();
    for path in [fixture_path(), fixture_path_skip_pairs()] {
        let bytes = std::fs::read(&path).unwrap();
        for first in FIRSTS {
            let hints = parity(&schema, &bytes, 0, first).unwrap();
            // A segment longer than its first read is read by ranges, and asks for them.
            if first.max(32) < bytes.len() as u64 {
                assert!(hints >= 10, "{}: {hints} hints", path.display());
            }
        }
        let stride = if cfg!(feature = "slow") { 1 } else { 61 };
        let mut failures = Vec::new();
        let mut asked = 0;
        for i in (0..bytes.len()).step_by(stride) {
            let mut b = bytes.clone();
            b[i] ^= 1 << (i % 8);
            for first in FIRSTS {
                match parity(&schema, &b, 12_312, first) {
                    Ok(hints) => asked += hints,
                    Err(e) => failures.push(format!("byte {i}, first {first}: {e}")),
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{}: {} failures:\n  {}",
            path.display(),
            failures.len(),
            failures.join("\n  ")
        );
        assert!(asked > 1_000, "{}: {asked} hints in all", path.display());
    }
}

#[derive(Debug, Clone)]
struct Case {
    docs: Vec<persia_engine::document::Document>,
    block_size: u32,
    first: u64,
    base: u64,
}

fn case() -> impl Strategy<Value = Case> {
    (
        prop::collection::vec(arb_doc(schema()), 1..120),
        prop::sample::select(vec![61_u32, 512, 4096]),
        prop::sample::select(vec![0_u64, 32, 100, 4096, 1 << 30]),
        prop::sample::select(vec![0_u64, 12_312, 1 << 40]),
    )
        .prop_map(|(docs, block_size, first, base)| Case {
            docs: with_ids(docs),
            block_size,
            first,
            base,
        })
}

/// Invariants 1 and 2 on random sound segments, block sizes, first reads and base offsets: what the hinted segment
/// reads back is what was written.
#[test]
fn a_segment_opened_through_hints_reads_as_written() {
    check(
        "a_segment_opened_through_hints_reads_as_written",
        cases(24, 512),
        case(),
        |c| {
            let schema = schema();
            let bytes = build(
                &schema,
                &c.docs,
                WriteOptions {
                    block_size: c.block_size,
                    ..WriteOptions::default()
                },
            );
            let parity = parity(&schema, &bytes, c.base, c.first);
            prop_assert!(parity.is_ok(), "{:?}", parity);
            let hinted = Hinted::new(&bytes, c.base, c.first);
            let segment = Segment::open_ranged(Arc::clone(&hinted) as _, &schema, cache()).unwrap();
            prop_assert_eq!(
                read_segment(&schema, &segment),
                Ok(expected(&schema, &c.docs))
            );
            Ok(())
        },
    );
}

/// Three open segments of the same bytes, each through its own source, and their statistics.
fn three<S: SegmentRanges + 'static>(
    schema: &Arc<CollectionSchema>,
    source: impl Fn() -> Arc<S>,
) -> (Vec<Arc<S>>, Vec<Arc<Segment>>, SegmentStatistics) {
    let sources: Vec<_> = (0..3).map(|_| source()).collect();
    let segments: Vec<_> = sources
        .iter()
        .map(|s| Arc::new(Segment::open_ranged(Arc::clone(s) as _, schema, cache()).unwrap()))
        .collect();
    let stats = SegmentStatistics::new(schema, &segments);
    (sources, segments, stats)
}

/// Invariant 3 for one segment's bytes, as three segments of a snapshot. `asked` counts the hints, over the run.
fn lookups(c: &Case, asked: &AtomicU64) -> Result<(), TestCaseError> {
    let schema = Arc::new(schema());
    let bytes = build(
        &schema,
        &c.docs,
        WriteOptions {
            block_size: c.block_size,
            ..WriteOptions::default()
        },
    );
    let whole = open(&schema, &bytes).unwrap();
    let (hinted, segments, with) = three(&schema, || Hinted::new(&bytes, c.base, c.first));
    let (plain, _plain_segments, without) =
        three(&schema, || MemRanges::new(&bytes, c.base, c.first));
    for h in &hinted {
        h.take();
    }
    let mut seen: Vec<usize> = plain.iter().map(|p| p.reads().len()).collect();
    let sections = segments[0].sections().unwrap();
    for name in ["title", "body", "tag"] {
        let field = id(&schema, name);
        let Some(infos) = sections
            .iter()
            .find(|s| s.kind == SectionKind::TermInfo && s.field == field.get())
        else {
            continue;
        };
        let terms = WORDS.iter().chain(TAGS).chain(&["zzz-missing", ""]);
        for (n, term) in terms.enumerate() {
            let term = term.as_bytes();
            let one = whole
                .terms(field)
                .unwrap()
                .get(term)
                .unwrap()
                .map_or(0, |i| u64::from(i.df()));
            prop_assert_eq!(with.df(field, term), Ok(3 * one), "{} {:?}", name, term);
            prop_assert_eq!(without.df(field, term), Ok(3 * one), "{} {:?}", name, term);
            for (i, (h, p)) in hinted.iter().zip(&plain).enumerate() {
                let events = h.take();
                let (reads, hints) = split(&events);
                let all = p.reads();
                prop_assert_eq!(
                    &reads[..],
                    &all[seen[i]..],
                    "segment {}: the reads of {} {:?}",
                    i,
                    name,
                    term
                );
                seen[i] = all.len();
                for hint in &hints {
                    prop_assert!(
                        infos.offset <= hint.start
                            && hint.start < hint.end
                            && hint.end <= infos.offset + infos.len,
                        "segment {}: {:?} is not in the TermInfo of {} ({}+{})",
                        i,
                        hint,
                        name,
                        infos.offset,
                        infos.len
                    );
                }
                // A hint is for a segment the lookup has not read yet: none for the first, none after a read.
                let last_hint = events.iter().rposition(|e| matches!(e, Event::Hint(_)));
                let first_read = events.iter().position(|e| matches!(e, Event::Read(_)));
                prop_assert!(i > 0 || hints.is_empty(), "the first segment was asked");
                prop_assert!(
                    last_hint.is_none_or(|h| first_read.is_none_or(|r| h < r)),
                    "segment {}: asked after it was read: {:?}",
                    i,
                    events
                );
                // The field's first lookup is what checks its `TermDict`s: no hint can be given before.
                prop_assert!(
                    n > 0 || hints.is_empty(),
                    "asked before the FSTs were checked"
                );
                asked.fetch_add(hints.len() as u64, Ordering::Relaxed);
            }
        }
    }
    Ok(())
}

/// Invariant 3, on random segments, block sizes, first reads and base offsets.
#[test]
fn lookups_through_hints_read_and_count_as_without() {
    let asked = AtomicU64::new(0);
    check(
        "lookups_through_hints_read_and_count_as_without",
        cases(24, 512),
        case(),
        |c| lookups(&c, &asked),
    );
    let asked = asked.load(Ordering::Relaxed);
    assert!(asked > 50, "the lookups asked for {asked} records in all");
}
