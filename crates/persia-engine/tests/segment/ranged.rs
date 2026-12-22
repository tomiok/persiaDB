//! Segments read by ranges (SPEC §8.7.1, §10.6, ROADMAP 15.2.43, ADR-0073): `Segment::open_ranged` through an
//! in-memory [`SegmentRanges`] against `Segment::open` of the same bytes.
//!
//! Invariants:
//! 1. Equivalence: for any segment and any `first_read_len` (32 and below, odd sizes, 4 096, past the segment's end),
//!    the ranged segment answers every accessor exactly as the whole one: metadata, sections, field statistics, term
//!    enumeration, postings, frequencies, positions, norms, columns, documents, ids, blob references, id lookups
//!    (found and missing), term lookups (found and missing), and `verify`. Also after a schema evolution's reopen.
//! 2. The read pattern the trait promises: the footer and each block table are read first as the last
//!    `max(first_read_len, 32)` bytes, then once more when the locator or the table trailer needs more; a segment no
//!    longer than the first read is read whole once. A reopen reads nothing it kept.
//! 3. Corruption parity: a flipped byte the whole open rejects is rejected by the ranged open, except zero padding
//!    between sections (no read uses it), which the ranged `verify` reports; a byte the whole open accepts the ranged
//!    open accepts; after both open, the lookups give the same result or the same error, and `verify` fails for both
//!    or neither. Every truncation and random damage is corruption through ranges too. Damage to the padding and to
//!    other bytes at once (ROADMAP 15.2.59): the ranged open may pass what the whole open rejects only if it did not
//!    read the segment whole, some padding byte differs, and, with the padding zeroed again, the whole open passes and
//!    reads as the ranged segment reads; the ranged `verify` reports corruption, and the bytes with the padding zeroed
//!    meet this invariant themselves.
//! 4. I/O errors are not kept: a read that fails with an I/O error fails the open, lookup or verify with
//!    `ReadError::Io` (never a corruption), and the same call succeeds once the reads do. An FST's first use reads
//!    nothing (its section was read and kept at the open), so it cannot meet an I/O error.

use std::collections::BTreeMap;
use std::ops::{Bound, Range};
use std::sync::{Arc, Mutex};

use persia_engine::schema::{CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder};
use persia_engine::segment::{
    BlockCache, ReadError, SectionKind, Segment, SegmentCorruption, SegmentRanges, WriteOptions,
};
use persia_format::ByteSource;
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestRunner};

use super::read::{ReadBack, expected, open, read_segment};
use super::{
    arb_doc, build, fixture_path, fixture_path_skip_pairs, golden_docs, id, schema, with_ids,
};
use crate::chain::chain;

/// What the next reads of a [`MemRanges`] do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Every read succeeds.
    None,
    /// `n` more reads succeed, then one fails with an I/O error and the fault disarms.
    After(usize),
    /// Every read fails with an I/O error.
    Always,
}

/// A segment's bytes in memory, handed out a range at a time, recording every read and failing reads on demand.
#[derive(Debug)]
pub struct MemRanges {
    bytes: ByteSource,
    first: u64,
    /// Every range read, in order (`read_whole` recorded as the whole segment).
    pub reads: Mutex<Vec<Range<u64>>>,
    fault: Mutex<Fault>,
}

impl MemRanges {
    /// `bytes` at absolute offset `base`, read first by `first` bytes.
    pub fn new(bytes: &[u8], base: u64, first: u64) -> Arc<Self> {
        Arc::new(Self {
            bytes: ByteSource::with_base_offset(bytes.to_vec().into(), base),
            first,
            reads: Mutex::new(Vec::new()),
            fault: Mutex::new(Fault::None),
        })
    }

    pub fn set_fault(&self, fault: Fault) {
        *self.fault.lock().unwrap() = fault;
    }

    pub fn fault(&self) -> Fault {
        *self.fault.lock().unwrap()
    }

    pub fn reads(&self) -> Vec<Range<u64>> {
        self.reads.lock().unwrap().clone()
    }

    /// Applies the armed fault to one read.
    fn io(&self, range: &Range<u64>) -> Result<(), ReadError> {
        let mut fault = self.fault.lock().unwrap();
        let fail = match *fault {
            Fault::None => false,
            Fault::Always => true,
            Fault::After(0) => {
                *fault = Fault::None;
                true
            }
            Fault::After(n) => {
                *fault = Fault::After(n - 1);
                false
            }
        };
        if fail {
            return Err(ReadError::Io {
                offset: self.bytes.base_offset() + range.start,
                len: range.end - range.start,
                kind: std::io::ErrorKind::Other,
                message: "injected read failure".into(),
            });
        }
        Ok(())
    }
}

impl SegmentRanges for MemRanges {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn base_offset(&self) -> u64 {
        self.bytes.base_offset()
    }

    fn first_read_len(&self) -> u64 {
        self.first
    }

    fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
        self.io(&range)?;
        self.reads.lock().unwrap().push(range.clone());
        assert!(
            range.start <= range.end && range.end <= self.len(),
            "a read outside the segment: {range:?} of {}",
            self.len()
        );
        let base = self.bytes.base_offset();
        self.bytes
            .slice(base + range.start..base + range.end)
            .map_err(ReadError::Format)
    }

    fn read_whole(&self) -> Result<ByteSource, ReadError> {
        let all = 0..self.len();
        self.io(&all)?;
        self.reads.lock().unwrap().push(all);
        Ok(self.bytes.clone())
    }
}

/// `bytes` opened by ranges at offset 0 (as [`open`] opens them whole), read first by `first` bytes.
pub fn open_ranged(
    schema: &CollectionSchema,
    bytes: &[u8],
    first: u64,
) -> Result<Segment, ReadError> {
    Segment::open_ranged(
        MemRanges::new(bytes, 0, first),
        schema,
        Arc::new(BlockCache::new(1 << 20)),
    )
}

/// The `first_read_len` values the parity tests run: below the floor, the floor, and the default.
pub const FIRSTS: [u64; 3] = [1, 32, 4096];

/// The fixed proptest seed of this module; `PROPTEST_RNG_SEED` overrides it.
const PROPTEST_SEED: u64 = 0x0015_0243_0001;

/// Runs `test` on `cases` values of `strategy` (or `PROPTEST_CASES`) with a fixed seed, and panics with the seed and
/// the minimal failing input. No failure file is written: a failure prints the seed that reproduces it.
pub fn check<S>(
    name: &'static str,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S: Strategy,
    S::Value: std::fmt::Debug,
{
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(PROPTEST_SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(cases);
    let config = ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let mut runner = TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

pub fn cases(normal: u32, slow: u32) -> u32 {
    if cfg!(feature = "slow") { slow } else { normal }
}

/// A segment's metadata: id, document count, merge generation, creation time, format minor, the two flag words, the
/// schema field count, and the id range.
type Meta = (u128, u32, u32, i64, u16, u64, u64, u32, Vec<u8>, Vec<u8>);

/// Term lookups by `(field, term)`: `(ordinal, df, ttf)` when found.
type Terms = BTreeMap<(u32, Vec<u8>), Option<(u64, u32, u64)>>;

/// Everything about `seg` that is not in a [`ReadBack`]: metadata, sections, statistics, and lookups of present and
/// missing ids and terms (each term's `(ordinal, df, ttf)`).
#[derive(Debug, PartialEq)]
struct Shape {
    meta: Meta,
    sections: Vec<persia_engine::segment::SectionInfo>,
    stats: Vec<Option<persia_engine::segment::FieldStats>>,
    ids: Vec<Option<u32>>,
    terms: Terms,
}

const PROBES: &[&str] = &[
    "alpha",
    "the",
    "run",
    "red",
    "Red",
    "",
    "zzz-missing",
    "unicod",
];

fn shape(schema: &CollectionSchema, seg: &Segment, ids: &[String]) -> Result<Shape, ReadError> {
    let (lo, hi) = seg.id_range();
    let mut terms = BTreeMap::new();
    for f in schema.fields() {
        if !matches!(
            f.field_type(),
            persia_engine::schema::FieldType::Text | persia_engine::schema::FieldType::Keyword
        ) {
            continue;
        }
        let mut index = seg.terms(f.id())?;
        for probe in PROBES {
            let info = index.get(probe.as_bytes())?;
            terms.insert(
                (f.id().get(), probe.as_bytes().to_vec()),
                info.map(|i| (i.ordinal(), i.df(), i.ttf())),
            );
        }
        // A bounded range, enumerated.
        let mut stream = index.range(Bound::Included(b"b"), Bound::Excluded(b"s"));
        while let Some(next) = stream.next() {
            let (term, info) = next?;
            terms.insert(
                (f.id().get(), term.to_vec()),
                Some((info.ordinal(), info.df(), info.ttf())),
            );
        }
    }
    let mut lookups: Vec<Option<u32>> = Vec::new();
    for id in ids
        .iter()
        .map(String::as_str)
        .chain(["no such id", "", "~"])
    {
        lookups.push(seg.docid_of(id)?);
        if let Some((d, doc)) = seg.document_by_id(id)? {
            assert_eq!(doc.id(), id);
            assert_eq!(Some(d), lookups.last().copied().flatten());
        }
    }
    Ok(Shape {
        meta: (
            seg.segment_id(),
            seg.doc_count(),
            seg.merge_generation(),
            seg.created_at(),
            seg.format_minor(),
            seg.rocompat_flags(),
            seg.incompat_flags(),
            seg.schema_field_count(),
            lo.to_vec(),
            hi.to_vec(),
        ),
        sections: seg.sections()?,
        stats: schema
            .fields()
            .iter()
            .map(|f| seg.field_stats(f.id()))
            .collect(),
        ids: lookups,
        terms,
    })
}

/// Everything readable: what [`read_segment`] reads and the [`Shape`].
fn everything(
    schema: &CollectionSchema,
    seg: &Segment,
    ids: &[String],
) -> Result<(ReadBack, Shape), ReadError> {
    Ok((read_segment(schema, seg)?, shape(schema, seg, ids)?))
}

/// [`schema`] evolved with one more field (SPEC §6.2.4), as `fst_damage` evolves it.
fn evolved() -> CollectionSchema {
    let schema = schema();
    let mut proposed = SchemaBuilder::new(schema.name());
    for f in schema.fields() {
        proposed = proposed.field(f.name(), f.kind().clone());
    }
    let proposed = proposed
        .field("extra", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    schema.evolve(&proposed).unwrap()
}

// ---- Invariant 1: equivalence ----

#[derive(Debug, Clone)]
struct Case {
    docs: Vec<persia_engine::document::Document>,
    block_size: u32,
    first: u64,
    base: u64,
    cache: u64,
}

fn case() -> impl Strategy<Value = Case> {
    (
        prop::collection::vec(arb_doc(schema()), 1..160),
        prop::sample::select(vec![1_u32, 61, 512, 4096, 16 * 1024]),
        prop::sample::select(vec![0_u64, 1, 31, 32, 33, 100, 1000, 4096, 1 << 30]),
        prop::sample::select(vec![0_u64, 12_312, 1 << 40]),
        prop::sample::select(vec![0_u64, 1 << 20]),
    )
        .prop_map(|(docs, block_size, first, base, cache)| Case {
            docs: with_ids(docs),
            block_size,
            first,
            base,
            cache,
        })
}

fn equivalence(c: &Case) -> Result<(), TestCaseError> {
    let schema = schema();
    let bytes = build(
        &schema,
        &c.docs,
        WriteOptions {
            block_size: c.block_size,
            ..WriteOptions::default()
        },
    );
    let ids: Vec<String> = c.docs.iter().map(|d| d.id().to_owned()).collect();
    let whole = Segment::open_with_cache(
        ByteSource::with_base_offset(bytes.clone().into(), c.base),
        &schema,
        Arc::new(BlockCache::new(1 << 20)),
    )
    .unwrap();
    let mem = MemRanges::new(&bytes, c.base, c.first);
    let ranged = Segment::open_ranged(
        Arc::clone(&mem) as _,
        &schema,
        Arc::new(BlockCache::new(c.cache)),
    )
    .unwrap();
    let opened = mem.reads();
    let want = everything(&schema, &whole, &ids).unwrap();
    prop_assert_eq!(&want.0, &expected(&schema, &c.docs));
    // Twice: the second pass reads through what the first kept (and, with a cache, what it cached).
    for pass in 0..2 {
        let got = everything(&schema, &ranged, &ids);
        prop_assert_eq!(got.as_ref(), Ok(&want), "pass {}", pass);
    }
    whole.verify().unwrap();
    prop_assert_eq!(ranged.verify(), Ok(()));
    // Every read stayed inside the segment (`MemRanges::read` asserts it) and verify read it whole once.
    prop_assert_eq!(
        mem.reads()
            .iter()
            .filter(|r| **r == (0..bytes.len() as u64))
            .count(),
        usize::from(c.first.max(32) >= bytes.len() as u64) + 1,
        "reads: {:?}",
        mem.reads()
    );

    // A schema evolution's reopen reads no kept range again (the footer, a block table, a raw section: each ends where
    // the segment or a section ends), only the record arrays' blocks its own checks decode (a new instance caches its
    // blocks apart), each one the first open read too; and it answers as the whole segment's reopen.
    let reads = mem.reads().len();
    let evolved = evolved();
    let whole_again = whole.reopen(&evolved).unwrap();
    let ranged_again = ranged.reopen(&evolved).unwrap();
    let len = bytes.len() as u64;
    let sections = whole.sections().unwrap();
    let again = mem.reads()[reads..].to_vec();
    for r in &again {
        let kept = r.end == len || sections.iter().any(|s| r.end == s.offset + s.len);
        prop_assert!(
            !kept,
            "the reopen read a kept range again: {:?} of {:?}",
            r,
            again
        );
        prop_assert!(
            opened.contains(r),
            "the reopen read {:?}, which the open did not",
            r
        );
    }
    let want = everything(&evolved, &whole_again, &ids).unwrap();
    prop_assert_eq!(everything(&evolved, &ranged_again, &ids), Ok(want));
    Ok(())
}

/// Invariant 1, on random segments, block sizes, first reads, base offsets and cache sizes.
#[test]
fn a_ranged_segment_reads_as_the_whole_one() {
    check(
        "a_ranged_segment_reads_as_the_whole_one",
        cases(24, 512),
        case(),
        |c| equivalence(&c),
    );
}

// ---- Invariant 2: the read pattern ----

/// A segment with many blocks per section: tables longer than 32 bytes, a footer longer than 32.
fn many_blocks() -> (
    CollectionSchema,
    Vec<persia_engine::document::Document>,
    Vec<u8>,
) {
    let schema = schema();
    let docs = golden_docs(&schema);
    let bytes = build(
        &schema,
        &docs,
        WriteOptions {
            block_size: 61,
            ..WriteOptions::default()
        },
    );
    (schema, docs, bytes)
}

#[test]
fn a_footer_longer_than_the_first_read_is_read_again_whole() {
    let (schema, docs, bytes) = many_blocks();
    let len = bytes.len() as u64;
    let footer_len = u64::from(u32::from_le_bytes(
        bytes[bytes.len() - 8..bytes.len() - 4].try_into().unwrap(),
    ));
    for first in [0, 1, 31, 32, 33, 64] {
        let mem = MemRanges::new(&bytes, 0, first);
        let seg =
            Segment::open_ranged(Arc::clone(&mem) as _, &schema, Arc::new(BlockCache::new(0)))
                .unwrap();
        let probe = first.max(32);
        let reads = mem.reads();
        assert_eq!(reads[0], len - probe..len, "first {first}");
        assert!(footer_len + 8 > probe);
        assert_eq!(reads[1], len - footer_len - 8..len, "first {first}");
        assert_eq!(read_segment(&schema, &seg), Ok(expected(&schema, &docs)));
    }
}

#[test]
fn a_block_table_longer_than_the_first_read_is_read_again_whole() {
    let (schema, docs, bytes) = many_blocks();
    let whole = open(&schema, &bytes).unwrap();
    let framed: Vec<_> = whole
        .sections()
        .unwrap()
        .into_iter()
        .filter(|s| s.stream.is_some())
        .collect();
    for first in [32, 100] {
        let mem = MemRanges::new(&bytes, 0, first);
        let seg =
            Segment::open_ranged(Arc::clone(&mem) as _, &schema, Arc::new(BlockCache::new(0)))
                .unwrap();
        let reads = mem.reads();
        let mut longer = 0;
        for s in &framed {
            let end = s.offset + s.len;
            let tail: Vec<_> = reads.iter().filter(|r| r.end == end).collect();
            // The first read of the table is its section's last `first` bytes (or all of a shorter section).
            assert_eq!(
                *tail[0],
                end - first.min(s.len)..end,
                "{:?} {}: {reads:?}",
                s.kind,
                s.field
            );
            if tail.len() > 1 && tail[1].start < tail[0].start {
                longer += 1;
                assert!(tail[1].start >= s.offset, "{:?}", s.kind);
            }
        }
        assert!(longer > 0, "no table longer than {first} bytes: {reads:?}");
        assert_eq!(read_segment(&schema, &seg), Ok(expected(&schema, &docs)));
        seg.verify().unwrap();
    }
}

#[test]
fn a_segment_no_longer_than_the_first_read_is_read_whole_once_and_its_padding_checked() {
    let schema = schema();
    let docs = &golden_docs(&schema)[..3];
    let bytes = build(&schema, docs, WriteOptions::default());
    let len = bytes.len() as u64;
    assert!(len < 4096, "{len}");
    for first in [len, len + 1, 4096] {
        let mem = MemRanges::new(&bytes, 0, first);
        let seg = Segment::open_ranged(
            Arc::clone(&mem) as _,
            &schema,
            Arc::new(BlockCache::new(1 << 20)),
        )
        .unwrap();
        // The footer's read is the whole segment; every table and raw section is a slice of it.
        let reads = mem.reads();
        assert_eq!(reads[0], 0..len, "first {first}");
        assert!(!reads[1..].contains(&(0..len)), "{reads:?}");
        assert_eq!(read_segment(&schema, &seg), Ok(expected(&schema, docs)));
    }
    // Read whole, its padding is checked at the open, as `Segment::open` checks it.
    if let Some(at) = padding(&schema, &bytes).first().copied() {
        let mut damaged = bytes.clone();
        damaged[at] = 1;
        let whole = open(&schema, &damaged).unwrap_err();
        assert!(whole.is_corruption(), "{}", chain(&whole));
        let ranged = open_ranged(&schema, &damaged, len).unwrap_err();
        assert_eq!(ranged, whole);
    } else {
        panic!("the segment has no padding to damage");
    }
}

// ---- Invariant 3: corruption parity ----

/// The positions of `bytes` (a sound segment) that are zero padding between sections or before the footer: no
/// section holds them, and no read but verification (or a whole open) looks at them (SPEC §5.1).
pub fn padding(schema: &CollectionSchema, bytes: &[u8]) -> Vec<usize> {
    let seg = open(schema, bytes).unwrap();
    let len = bytes.len();
    let footer_len = u32::from_le_bytes(bytes[len - 8..len - 4].try_into().unwrap()) as usize;
    let footer_start = len - 8 - footer_len;
    let sections = seg.sections().unwrap();
    (0..footer_start)
        .filter(|&i| {
            let i = i as u64;
            !sections
                .iter()
                .any(|s| s.offset <= i && i < s.offset + s.len)
        })
        .inspect(|&i| assert_eq!(bytes[i], 0, "padding at {i} is not zero"))
        .collect()
}

/// One damaged segment through the whole and the ranged reader (Invariant 3); `Err` says what differed. `in_padding`
/// says that the damage is padding only: [`every_flipped_byte_is_detected_by_a_ranged_reader_as_by_a_whole_one`]
/// damages one byte. Damage of several bytes, padding and others at once, goes through [`damage_parity`].
fn parity(
    schema: &CollectionSchema,
    damaged: &[u8],
    in_padding: bool,
    first: u64,
) -> Result<(), String> {
    let whole = open(schema, damaged);
    let ranged = open_ranged(schema, damaged, first);
    match (&whole, &ranged) {
        (Ok(_), Err(e)) => return Err(format!("only the ranged open failed: {}", chain(e))),
        (Err(w), Err(r)) => {
            if !r.is_corruption() || !w.is_corruption() {
                return Err(format!(
                    "not corruption: whole {}, ranged {}",
                    chain(w),
                    chain(r)
                ));
            }
            return Ok(());
        }
        (Err(w), Ok(seg)) => {
            // Only padding is left to verification, and only when the open did not read the segment whole.
            if !in_padding || first.max(32) >= damaged.len() as u64 {
                return Err(format!(
                    "the ranged open missed what the whole open found: {}",
                    chain(w)
                ));
            }
            return match seg.verify() {
                Err(e) if e.is_corruption() => Ok(()),
                other => Err(format!(
                    "padding damage not reported by the ranged verify: {other:?}"
                )),
            };
        }
        (Ok(_), Ok(_)) => {}
    }
    same_answers(schema, &whole.unwrap(), &ranged.unwrap())
}

/// Both opens passed: the lookups give the same result or the same error, `verify` fails for both or neither, every
/// error is corruption, and something noticed the damage.
fn same_answers(
    schema: &CollectionSchema,
    whole: &Segment,
    ranged: &Segment,
) -> Result<(), String> {
    let w = read_segment(schema, whole);
    let r = read_segment(schema, ranged);
    if w != r {
        return Err(format!(
            "the lookups differ: whole {:?}, ranged {:?}",
            w.err(),
            r.err()
        ));
    }
    let (wv, rv) = (whole.verify(), ranged.verify());
    if wv.is_err() != rv.is_err() {
        return Err(format!("verify differs: whole {wv:?}, ranged {rv:?}"));
    }
    let unnoticed = r.is_ok() && rv.is_ok();
    for e in [w.err(), wv.err(), rv.err()].into_iter().flatten() {
        if !e.is_corruption() {
            return Err(format!("not corruption: {e:?}"));
        }
    }
    if unnoticed {
        return Err("the damage went unnoticed".into());
    }
    Ok(())
}

/// `damaged`, the bytes `sound` with damage anywhere, through the whole and the ranged reader (Invariant 3); `Err` says
/// what differed. `pad` is the padding of `sound` ([`padding`]), all zero there.
fn damage_parity(
    schema: &CollectionSchema,
    damaged: &[u8],
    sound: &[u8],
    pad: &[usize],
    first: u64,
) -> Result<(), String> {
    judge(
        schema,
        damaged,
        sound,
        pad,
        first,
        open(schema, damaged),
        open_ranged(schema, damaged, first),
    )
}

/// [`damage_parity`]'s verdict on `whole` and `ranged`, the opens of `damaged`. A test may hand it a `ranged` opened
/// over other bytes, to stand in for a ranged open that misses damage.
fn judge(
    schema: &CollectionSchema,
    damaged: &[u8],
    sound: &[u8],
    pad: &[usize],
    first: u64,
    whole: Result<Segment, ReadError>,
    ranged: Result<Segment, ReadError>,
) -> Result<(), String> {
    match (whole, ranged) {
        (Ok(_), Err(e)) => Err(format!("only the ranged open failed: {}", chain(&e))),
        (Err(w), Err(r)) if !r.is_corruption() || !w.is_corruption() => Err(format!(
            "not corruption: whole {}, ranged {}",
            chain(&w),
            chain(&r)
        )),
        (Err(_), Err(_)) => Ok(()),
        (Err(w), Ok(ranged)) => {
            // Only padding is left to verification (SPEC §5.1, ADR-0073), and only by an open that did not read the
            // segment whole: some padding byte must differ from its sound zero.
            let missed = "the ranged open missed what the whole open found";
            let padding_damaged = pad.iter().any(|&p| damaged[p] != 0);
            if !padding_damaged || first.max(32) >= damaged.len() as u64 {
                return Err(format!("{missed}: {}", chain(&w)));
            }
            // Not "the whole open's error is in the padding": that error may hide others. The rest of the damage, the
            // padding taken away, must open whole as it opened by ranges, and read as the ranged segment reads.
            let mut zeroed = damaged.to_vec();
            for &p in pad {
                zeroed[p] = 0;
            }
            let whole = open(schema, &zeroed).map_err(|z| {
                format!(
                    "{missed} past the padding: {} (with the padding: {})",
                    chain(&z),
                    chain(&w)
                )
            })?;
            let (wr, rr) = (read_segment(schema, &whole), read_segment(schema, &ranged));
            if wr != rr {
                return Err(format!(
                    "the lookups differ past the padding: whole {:?}, ranged {:?}",
                    wr.err(),
                    rr.err()
                ));
            }
            if let Err(e) = &rr
                && !e.is_corruption()
            {
                return Err(format!("not corruption: {}", chain(e)));
            }
            match ranged.verify() {
                Err(e) if e.is_corruption() => {}
                other => {
                    return Err(format!(
                        "padding damage not reported by the ranged verify: {other:?}"
                    ));
                }
            }
            // The ranged `verify` stops at the padding, so the rest of the damage meets the invariant on its own. One
            // level deep: `zeroed` has no padding damage, so the call cannot come back to this arm's excuse.
            if zeroed == sound {
                Ok(())
            } else {
                damage_parity(schema, &zeroed, sound, pad, first)
            }
        }
        (Ok(whole), Ok(ranged)) => same_answers(schema, &whole, &ranged),
    }
}

/// Bit flips at every `stride`-th byte (every byte with the `slow` feature) of the golden segments, each read whole and
/// by ranges at every first read size: the same damage is found (Invariant 3).
#[test]
fn every_flipped_byte_is_detected_by_a_ranged_reader_as_by_a_whole_one() {
    let schema = schema();
    for path in [fixture_path(), fixture_path_skip_pairs()] {
        let bytes = std::fs::read(&path).unwrap();
        let pad = padding(&schema, &bytes);
        assert!(!pad.is_empty(), "{}: no padding", path.display());
        let stride = if cfg!(feature = "slow") { 1 } else { 61 };
        let positions = (0..bytes.len()).step_by(stride).chain(pad.iter().copied());
        let mut failures = Vec::new();
        for i in positions {
            let mut b = bytes.clone();
            b[i] ^= 1 << (i % 8);
            for first in FIRSTS {
                if let Err(e) = parity(&schema, &b, pad.binary_search(&i).is_ok(), first) {
                    failures.push(format!("byte {i}, first {first}: {e}"));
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
    }
}

/// Every truncation is corruption by ranges too, at the open, a lookup or verification.
#[test]
fn every_truncation_is_detected_by_a_ranged_reader() {
    let schema = schema();
    let bytes = build(
        &schema,
        &golden_docs(&schema)[..40],
        WriteOptions {
            block_size: 512,
            ..WriteOptions::default()
        },
    );
    for len in 0..bytes.len() {
        for first in FIRSTS {
            let cut = &bytes[..len];
            let err = open_ranged(&schema, cut, first)
                .and_then(|seg| read_segment(&schema, &seg).and_then(|_| seg.verify()))
                .unwrap_err();
            assert!(
                err.is_corruption(),
                "truncated to {len}, first {first}: {}",
                chain(&err)
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: if cfg!(feature = "slow") { 2048 } else { 96 },
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    /// Random overwrites of a small segment, read by ranges: corruption or the bytes are unchanged, never a panic, and
    /// the outcome [`damage_parity`] holds the two readers to.
    #[test]
    fn random_damage_through_ranges_is_corruption_as_through_whole_bytes(
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8),
        first in prop::sample::select(FIRSTS.to_vec()),
    ) {
        let len = damage_target(&schema()).0.len();
        let edits: Vec<(usize, u8)> = edits.into_iter().map(|(at, v)| (at.index(len), v)).collect();
        let r = random_damage(&edits, first);
        prop_assert!(r.is_ok(), "{:?}", r);
    }
}

/// The segment the random damage test overwrites, and its padding: built once.
fn damage_target(schema: &CollectionSchema) -> &'static (Vec<u8>, Vec<usize>) {
    static BYTES: std::sync::OnceLock<(Vec<u8>, Vec<usize>)> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let b = build(
            schema,
            &golden_docs(schema)[..60],
            WriteOptions {
                block_size: 256,
                ..WriteOptions::default()
            },
        );
        let p = padding(schema, &b);
        (b, p)
    })
}

/// [`damage_target`] with `edits` (position, value) written in order, through [`damage_parity`]: the random damage
/// test's verdict on them. The verdict reads the bytes, not the edits: an edit that writes a byte's own value is none.
fn random_damage(edits: &[(usize, u8)], first: u64) -> Result<(), String> {
    let schema = schema();
    let (bytes, pad) = damage_target(&schema);
    let mut b = bytes.clone();
    for &(i, v) in edits {
        b[i] = v;
    }
    if &b == bytes {
        return Ok(());
    }
    damage_parity(&schema, &b, bytes, pad, first)
}

/// The padding byte of [`damage_target`] the nightly's shrunk input of the random damage test set to 1 (ROADMAP
/// 15.2.59): `edits = [(Index(881711079499292860), 1), (Index(0), 0)], first = 1`.
const PAD_AT: usize = 497;

/// What a whole open reports for a padding byte set to 1 at `offset` (SPEC §5.1).
fn non_zero_padding(offset: usize) -> ReadError {
    ReadError::Corrupt {
        offset: offset as u64,
        reason: SegmentCorruption::Format(persia_format::Corruption::NonZeroReserved { value: 1 }),
    }
}

/// The nightly's shrunk input of the random damage test (ROADMAP 15.2.59): padding byte 497 set to 1, then byte 0
/// set to 0. Byte 0 is the low byte of the CRC of block 0 of field 0's (`at`'s) `Columns`, which no open reads. The
/// whole open stops at the padding; the ranged open passes, its lookups find the block and its `verify` the padding:
/// parity, not a miss.
#[test]
fn padding_damage_beside_damage_no_open_reads_is_found_by_ranges_as_whole() {
    let schema = schema();
    let (bytes, pad) = damage_target(&schema);
    assert!(
        pad.binary_search(&PAD_AT).is_ok(),
        "{PAD_AT} is not padding"
    );
    assert_ne!(
        bytes[0], 0,
        "byte 0 is zero already: setting it to 0 changes nothing, and this test would be the next one"
    );
    let mut b = bytes.clone();
    b[PAD_AT] = 1;
    b[0] = 0;
    assert_eq!(open(&schema, &b).unwrap_err(), non_zero_padding(PAD_AT));
    let ranged = open_ranged(&schema, &b, 1).unwrap();
    let e = read_segment(&schema, &ranged).unwrap_err();
    assert!(
        e.is_corruption()
            && matches!(
                e,
                ReadError::Block {
                    kind: SectionKind::Columns,
                    field: 0,
                    ..
                }
            ),
        "{}",
        chain(&e)
    );
    // The ranged verify opens the bytes whole: it stops where the whole open stopped.
    assert_eq!(ranged.verify().unwrap_err(), non_zero_padding(PAD_AT));
    for first in FIRSTS {
        assert_eq!(
            random_damage(&[(PAD_AT, 1), (0, 0)], first),
            Ok(()),
            "first {first}"
        );
    }
}

/// The same padding damage, the second edit writing byte 0's own value: the bytes differ from the sound segment only
/// in the padding, which the oracle refused once because an edit had landed outside it.
#[test]
fn padding_damage_beside_an_edit_that_changes_nothing_is_found_by_ranges_as_whole() {
    let schema = schema();
    let (bytes, _) = damage_target(&schema);
    let mut b = bytes.clone();
    b[PAD_AT] = 1;
    assert_eq!(open(&schema, &b).unwrap_err(), non_zero_padding(PAD_AT));
    let ranged = open_ranged(&schema, &b, 1).unwrap();
    assert_eq!(
        read_segment(&schema, &ranged),
        Ok(expected(&schema, &golden_docs(&schema)[..60]))
    );
    assert_eq!(ranged.verify().unwrap_err(), non_zero_padding(PAD_AT));
    for first in FIRSTS {
        assert_eq!(
            random_damage(&[(PAD_AT, 1), (0, bytes[0])], first),
            Ok(()),
            "first {first}"
        );
    }
}

/// `bytes` with the footer's CRC damaged (SPEC §5.1: the 4 bytes before `footer_len` and the magic): every open
/// rejects them.
fn footer_crc_damaged(bytes: &[u8]) -> Vec<u8> {
    let mut b = bytes.to_vec();
    let at = b.len() - 12;
    b[at] ^= 1;
    b
}

/// The oracle (ROADMAP 15.2.59): a ranged open that passes what the whole open rejects, no padding damaged, is a
/// miss. The ranged segment stands in for such an open: it is opened over the sound bytes.
#[test]
fn the_oracle_refuses_a_ranged_open_that_misses_damage_outside_the_padding() {
    let schema = schema();
    let (bytes, pad) = damage_target(&schema);
    let damaged = footer_crc_damaged(bytes);
    for first in FIRSTS {
        let verdict = judge(
            &schema,
            &damaged,
            bytes,
            pad,
            first,
            open(&schema, &damaged),
            open_ranged(&schema, bytes, first),
        );
        assert!(
            verdict
                .as_ref()
                .is_err_and(|e| e.starts_with("the ranged open missed what the whole open found: ")),
            "first {first}: {verdict:?}"
        );
    }
}

/// Padding damage excuses no miss beside it: with the footer's CRC damaged too, a ranged open that passes (a stand-in
/// over the bytes with only the padding damaged, whose `verify` reports the padding) is a miss.
#[test]
fn the_oracle_refuses_a_miss_beside_padding_damage() {
    let schema = schema();
    let (bytes, pad) = damage_target(&schema);
    let mut padding_only = bytes.clone();
    padding_only[PAD_AT] = 1;
    let damaged = footer_crc_damaged(&padding_only);
    for first in FIRSTS {
        let verdict = judge(
            &schema,
            &damaged,
            bytes,
            pad,
            first,
            open(&schema, &damaged),
            open_ranged(&schema, &padding_only, first),
        );
        assert!(
            verdict.as_ref().is_err_and(|e| e.starts_with(
                "the ranged open missed what the whole open found past the padding: "
            )),
            "first {first}: {verdict:?}"
        );
    }
}

/// Nor lookups that differ: with block 0 of `at`'s `Columns` damaged beside the padding, a ranged segment that reads it
/// as sound (a stand-in over the bytes with only the padding damaged) is refused.
#[test]
fn the_oracle_refuses_lookups_that_differ_beside_padding_damage() {
    let schema = schema();
    let (bytes, pad) = damage_target(&schema);
    let mut padding_only = bytes.clone();
    padding_only[PAD_AT] = 1;
    let mut damaged = padding_only.clone();
    damaged[0] ^= 0xff;
    for first in FIRSTS {
        let verdict = judge(
            &schema,
            &damaged,
            bytes,
            pad,
            first,
            open(&schema, &damaged),
            open_ranged(&schema, &padding_only, first),
        );
        assert!(
            verdict
                .as_ref()
                .is_err_and(|e| e.starts_with("the lookups differ past the padding: ")),
            "first {first}: {verdict:?}"
        );
    }
}

// ---- Invariant 4: I/O errors are not kept ----

fn io_error(e: &ReadError) -> bool {
    matches!(e, ReadError::Io { .. }) && !e.is_corruption()
}

fn small() -> (
    CollectionSchema,
    Vec<persia_engine::document::Document>,
    Vec<u8>,
) {
    let schema = schema();
    let docs = golden_docs(&schema)[..40].to_vec();
    let bytes = build(
        &schema,
        &docs,
        WriteOptions {
            block_size: 512,
            ..WriteOptions::default()
        },
    );
    (schema, docs, bytes)
}

/// An I/O error at any read of the open fails the open with it; the open on the same ranges then succeeds.
#[test]
fn an_io_error_at_any_read_of_the_open_fails_it_and_a_retry_opens() {
    let (schema, docs, bytes) = small();
    for first in [32, 4096] {
        let mut failed = 0;
        for k in 0.. {
            let mem = MemRanges::new(&bytes, 7_000, first);
            mem.set_fault(Fault::After(k));
            let cache = Arc::new(BlockCache::new(1 << 20));
            match Segment::open_ranged(Arc::clone(&mem) as _, &schema, Arc::clone(&cache)) {
                Ok(_) => {
                    assert_ne!(
                        mem.fault(),
                        Fault::None,
                        "read {k} failed, yet the open succeeded"
                    );
                    break;
                }
                Err(e) => {
                    assert!(io_error(&e), "read {k}, first {first}: {e:?}");
                    failed += 1;
                }
            }
            let seg = Segment::open_ranged(Arc::clone(&mem) as _, &schema, cache).unwrap();
            assert_eq!(read_segment(&schema, &seg), Ok(expected(&schema, &docs)));
        }
        assert!(failed >= 3, "the open made {failed} reads");
    }
}

/// An I/O error at any read of a lookup is that lookup's error, not a corruption, and nothing of it is kept: the same
/// lookups on the same segment then read everything back.
#[test]
fn an_io_error_at_any_read_of_a_lookup_is_returned_and_the_retry_reads() {
    let (schema, docs, bytes) = small();
    let want = expected(&schema, &docs);
    for cache in [0, 1 << 20] {
        let mut failed = 0;
        for k in 0.. {
            let mem = MemRanges::new(&bytes, 0, 32);
            let seg = Segment::open_ranged(
                Arc::clone(&mem) as _,
                &schema,
                Arc::new(BlockCache::new(cache)),
            )
            .unwrap();
            mem.set_fault(Fault::After(k));
            match read_segment(&schema, &seg) {
                Ok(got) => {
                    assert_eq!(got, want);
                    break;
                }
                Err(e) => {
                    assert!(io_error(&e), "read {k}: {e:?}");
                    failed += 1;
                }
            }
            assert_eq!(read_segment(&schema, &seg).as_ref(), Ok(&want), "read {k}");
            seg.verify().unwrap();
        }
        assert!(failed > 10, "the lookups made {failed} reads");
    }
}

/// An I/O error while verify reads the whole segment is not a corruption, and verify then passes.
#[test]
fn an_io_error_during_verify_is_not_corruption_and_verify_then_passes() {
    let (schema, _, bytes) = small();
    let mem = MemRanges::new(&bytes, 0, 32);
    let seg = Segment::open_ranged(
        Arc::clone(&mem) as _,
        &schema,
        Arc::new(BlockCache::new(1 << 20)),
    )
    .unwrap();
    mem.set_fault(Fault::Always);
    let e = seg.verify().unwrap_err();
    assert!(io_error(&e), "{e:?}");
    mem.set_fault(Fault::None);
    seg.verify().unwrap();
}

/// An FST's first use reads nothing: the open read and kept its raw section. So id lookups and opening every term
/// index work while every read fails, and the FSTs' checks pass then.
#[test]
fn an_fsts_first_use_reads_nothing() {
    let (schema, docs, bytes) = small();
    let mem = MemRanges::new(&bytes, 0, 32);
    let seg = Segment::open_ranged(
        Arc::clone(&mem) as _,
        &schema,
        Arc::new(BlockCache::new(1 << 20)),
    )
    .unwrap();
    let reads = mem.reads().len();
    mem.set_fault(Fault::Always);
    for (d, doc) in docs.iter().enumerate() {
        assert_eq!(seg.docid_of(doc.id()), Ok(Some(d as u32)));
    }
    assert_eq!(seg.docid_of("no such id"), Ok(None));
    for name in ["title", "body", "tag"] {
        let index = seg.terms(id(&schema, name)).unwrap();
        assert!(!index.is_empty(), "{name}");
    }
    assert_eq!(mem.reads().len(), reads);
    // A term's TermInfo is a block: that read fails, as an I/O error.
    let e = seg
        .terms(id(&schema, "title"))
        .unwrap()
        .get(b"alpha")
        .unwrap_err();
    assert!(io_error(&e), "{e:?}");
    mem.set_fault(Fault::None);
    assert!(
        seg.terms(id(&schema, "title"))
            .unwrap()
            .get(b"alpha")
            .unwrap()
            .is_some()
    );
}
