//! The values of a segment's FSTs at their first use (SPEC §5.3.1, §5.3.6; ADR-0072; ROADMAP 15.2.44): a `TermDict`
//! maps each term to its rank, an `IdMap` each id to a distinct docid below `doc_count`. Since 15.2.44 the first-use
//! check (`Segment::check_fst`) decides a `TermDict`'s values in its structure pass (bottom-up runs in 12-byte
//! records, or in the exact 40-byte ones when a count does not fit a `u32`) instead of streaming the FST, and walks an
//! `IdMap` with a plain bitmap when it holds at least `doc_count` keys (else a `RoaringBitmap`). What it accepts and
//! rejects, and the error it returns, must not change.
//!
//! Every FST below is built with `fst::MapBuilder` (so its structure is valid) and spliced into a real segment
//! behind a valid CRC with the section editor of `sections.rs` (which lays the segment out again, so the payload's
//! length is free). The expected outcome comes from a reference that is the check before 15.2.44: a stream over the
//! keys comparing each value with a counter (`TermDict`), or with a set of the docids met (`IdMap`).
//!
//! Invariants:
//! 1. A segment whose `TermDict` values are not ranks opens; its first use, every later one and `verify` are exactly
//!    `Section { kind: TermDict, field, position: 0, reason: Invalid { what: BAD_VALUE } }`, whatever the shape of the
//!    damage (shifted, swapped, repeated, gapped, past `u32`, at `u32::MAX`, near `u64::MAX`); values that are ranks
//!    read every term with its own record.
//! 2. The order of the checks did not change: a wrong `TermInfo` count is reported before bad values, and a broken
//!    structure before a wrong count.
//! 3. An `IdMap` repeating a docid or holding one at or past `doc_count` is `Invalid`; one holding fewer keys than
//!    `doc_count` is `Fst` when its values are fine and `Invalid` when they are not; around the bitmap's word
//!    boundaries (63, 64, 65 documents) too.
//! 4. Differential, on random dictionaries and id maps: the segment's first use returns exactly what the reference
//!    returns (the same `Ok` reads, or the same error).
//! 5. At scale (tens of thousands of terms and ids, the narrow pass end to end), every term reads its rank and record
//!    and every id its docid; one changed value makes the first use `Invalid`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::atomic::{AtomicU64, Ordering};

use persia_engine::document::{Document, Value};
use persia_engine::schema::{CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder};
use persia_engine::segment::{
    ReadError, SEGMENT_FIELD, SectionKind, Segment, SegmentCorruption, WriteOptions,
};
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseError, TestRunner};
use roaring::RoaringBitmap;

use super::read::open;
use super::sections::{Seg, fst_bytes, fst_entries};

/// The rule a value check reports (`read.rs`, `BAD_VALUE`): the same string before and after ROADMAP 15.2.44.
const BAD_VALUE: SegmentCorruption = SegmentCorruption::Invalid {
    what: "an FST value other than the term's rank or a distinct docid",
};

fn sku_schema() -> CollectionSchema {
    SchemaBuilder::new("values")
        .field("sku", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap()
}

fn sku(schema: &CollectionSchema) -> FieldId {
    schema.field("sku").unwrap().id()
}

/// The id of document `i`: zero-padded, so ids sort as their docids.
fn doc_id(i: usize) -> String {
    format!("d{i:06}")
}

/// A segment of one document per term (document `i` holds `terms[i]` in `sku`).
fn segment_of(schema: &CollectionSchema, terms: &[String]) -> Vec<u8> {
    let sku = sku(schema);
    let docs: Vec<Document> = terms
        .iter()
        .enumerate()
        .map(|(i, t)| Document::new(doc_id(i)).with(sku, Value::String(t.clone())))
        .collect();
    super::build(schema, &docs, WriteOptions::default())
}

/// `bytes` with the raw section `(kind, field)` replaced by the FST of `entries`, its CRC recomputed, laid out again.
fn with_fst(
    bytes: &[u8],
    kind: SectionKind,
    field: u32,
    entries: &BTreeMap<Vec<u8>, u64>,
) -> Vec<u8> {
    let mut seg = Seg::parse(bytes);
    let payload = fst_bytes(entries);
    if seg.raw(kind, field) == payload {
        return bytes.to_vec();
    }
    seg.edit_raw(kind, field, |p| *p = payload);
    seg.to_bytes()
}

/// The entries of the raw section `(kind, field)` of `bytes`.
fn entries_of(bytes: &[u8], kind: SectionKind, field: u32) -> BTreeMap<Vec<u8>, u64> {
    fst_entries(Seg::parse(bytes).raw(kind, field))
}

fn section_error(kind: SectionKind, field: u32, reason: SegmentCorruption) -> ReadError {
    ReadError::Section {
        kind,
        field,
        position: 0,
        reason,
    }
}

// ---- The reference: the check before ROADMAP 15.2.44 ----

/// What the old `TermDict` check found, given the FST's structure and key count are fine: a stream over the keys
/// comparing each value with a counter.
fn reference_ranks(entries: &BTreeMap<Vec<u8>, u64>) -> bool {
    // A `BTreeMap` iterates in byte order, the order an FST stream yields its keys.
    entries.values().zip(0_u64..).all(|(&v, rank)| v == rank)
}

/// What the old `IdMap` check returned for a structurally valid map: the stream's first value that is not a new docid
/// below `doc_count` is `BAD_VALUE`; else a key count other than `doc_count` is `Fst`.
fn reference_ids(
    entries: &BTreeMap<Vec<u8>, u64>,
    doc_count: u32,
) -> Result<(), SegmentCorruption> {
    let mut seen = RoaringBitmap::new();
    for &v in entries.values() {
        if !u32::try_from(v).is_ok_and(|d| d < doc_count && seen.insert(d)) {
            return Err(BAD_VALUE);
        }
    }
    if entries.len() != doc_count as usize {
        return Err(SegmentCorruption::Fst);
    }
    Ok(())
}

// ---- What a reader gets ----

/// A term, its ordinal and df, and its documents.
type TermRead = (Vec<u8>, u64, u32, Vec<u32>);

/// Everything the `TermDict` of `field` gives through the public reader: every term in order with its record and
/// documents, then the ordinal a lookup of each term (and of a few absent ones) finds.
fn read_terms(
    segment: &Segment,
    field: FieldId,
) -> Result<(Vec<TermRead>, Vec<Option<u64>>), ReadError> {
    let mut index = segment.terms(field)?;
    let mut terms = Vec::new();
    let mut stream = index.range(Bound::Unbounded, Bound::Unbounded);
    while let Some(next) = stream.next() {
        let (term, info) = next?;
        let mut postings = index.postings(&info)?;
        let mut docs = Vec::new();
        while let Some(d) = postings.next()? {
            docs.push(d);
        }
        terms.push((term.to_vec(), info.ordinal(), info.df(), docs));
    }
    let mut probes: Vec<Vec<u8>> = terms.iter().map(|t| t.0.clone()).collect();
    probes.extend([Vec::new(), b"~absent".to_vec(), vec![0xff; 2]]);
    let mut found = Vec::new();
    for p in &probes {
        found.push(index.get(p)?.map(|i| i.ordinal()));
    }
    Ok((terms, found))
}

/// The first use of the `TermDict` of `field`, then a second one: both give `want`; `verify` too when it is an error.
fn assert_dict_use(
    bytes: &[u8],
    schema: &CollectionSchema,
    want: &Result<(), ReadError>,
    what: &str,
) {
    let field = sku(schema);
    let segment = open(schema, bytes).unwrap_or_else(|e| panic!("{what}: the open failed: {e:?}"));
    for attempt in ["first", "second"] {
        let got = segment.terms(field).map(drop);
        assert_eq!(&got, want, "{what}: the {attempt} use");
    }
    if let Err(e) = want {
        assert_eq!(segment.verify().as_ref(), Err(e), "{what}: verify");
        assert!(e.is_corruption(), "{what}: {e:?}");
        // The other FST is not touched by the damage.
        assert_eq!(
            segment.docid_of(&doc_id(0)),
            Ok(Some(0)),
            "{what}: the IdMap"
        );
    }
}

/// The ranks of `keys`, as the writer stores them.
fn ranks(keys: &BTreeSet<Vec<u8>>) -> BTreeMap<Vec<u8>, u64> {
    keys.iter().cloned().zip(0_u64..).collect()
}

/// Terms whose FST has nodes at several depths: final nodes with transitions, shared prefixes and suffixes, a single
/// letter, and a transition count past the FST's index threshold (`p00`..`p39` under `p`).
fn deep_terms() -> Vec<String> {
    let mut t: Vec<String> = [
        "a", "ab", "abc", "abd", "b", "bcd", "bce", "c", "zebra", "zebras",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    t.extend((0..40).map(|i| format!("p{i:02}")));
    t.extend((0..20).map(|i| format!("q{}s", char::from(b'a' + i))));
    t
}

/// A value pattern over `n` keys in byte order.
#[derive(Debug, Clone)]
enum Values {
    Ranks,
    /// Every rank plus a constant.
    Shift(u64),
    /// Ranks with two swapped.
    Swap(usize, usize),
    /// Ranks with one value set.
    Set(usize, u64),
    /// Ranks counting down.
    Reversed,
    /// Every key the same value.
    All(u64),
    /// Anything (from a seed).
    Random(u64),
}

impl Values {
    fn apply(&self, keys: &BTreeSet<Vec<u8>>) -> BTreeMap<Vec<u8>, u64> {
        let n = keys.len();
        let mut values: Vec<u64> = (0..n as u64).collect();
        match *self {
            Self::Ranks => {}
            Self::Shift(c) => values.iter_mut().for_each(|v| *v = v.wrapping_add(c)),
            Self::Swap(i, j) => values.swap(i % n, j % n),
            Self::Set(i, v) => values[i % n] = v,
            Self::Reversed => values.reverse(),
            Self::All(v) => values.iter_mut().for_each(|x| *x = v),
            Self::Random(seed) => {
                let mut x = seed;
                for v in &mut values {
                    x = x
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    // Mostly small values (so some runs hold), sometimes anything.
                    *v = if x >> 62 == 0 {
                        x
                    } else {
                        (x >> 33) % (n as u64 + 2)
                    };
                }
            }
        }
        keys.iter().cloned().zip(values).collect()
    }
}

// ---- Invariant 1: a TermDict whose values are not ranks ----

/// The writer's `TermDict` is what `fst::MapBuilder` builds of the terms and their ranks (so the rebuilds below change
/// the values only), and it reads every term with its own record.
#[test]
fn a_rebuilt_dictionary_of_ranks_is_the_writers_and_reads_back() {
    let schema = sku_schema();
    let terms = deep_terms();
    let bytes = segment_of(&schema, &terms);
    let field = sku(&schema).get();
    let entries = entries_of(&bytes, SectionKind::TermDict, field);
    let keys: BTreeSet<Vec<u8>> = entries.keys().cloned().collect();
    assert_eq!(keys.len(), terms.len());
    assert_eq!(entries, ranks(&keys));
    assert_eq!(
        with_fst(&bytes, SectionKind::TermDict, field, &ranks(&keys)),
        bytes
    );
    let segment = open(&schema, &bytes).unwrap();
    let (read, found) = read_terms(&segment, sku(&schema)).unwrap();
    for (rank, (term, ordinal, df, docs)) in read.iter().enumerate() {
        assert_eq!((*ordinal, *df), (rank as u64, 1), "{term:?}");
        let doc = terms.iter().position(|t| t.as_bytes() == term).unwrap();
        assert_eq!(docs, &[doc as u32], "{term:?}");
    }
    let n = read.len();
    assert_eq!(found[..n], (0..n as u64).map(Some).collect::<Vec<_>>()[..]);
    assert_eq!(found[n..], [None, None, None]);
}

/// Every shape of values that are not ranks, behind a valid CRC and a valid structure, with the `TermInfo` count
/// right: the open succeeds, the first use and every later one and `verify` are exactly the `Invalid` error of the
/// `TermDict` (SPEC §5.3.1). Shapes past `u32` make the narrow pass give up and the exact one decide.
#[test]
fn dictionary_values_that_are_not_ranks_are_invalid_at_every_use() {
    let schema = sku_schema();
    let field = sku(&schema).get();
    let want = Err(section_error(SectionKind::TermDict, field, BAD_VALUE));
    for terms in [
        deep_terms(),
        vec!["a".into(), "b".into()],
        vec!["x".into(), "xy".into(), "xyz".into()],
    ] {
        let bytes = segment_of(&schema, &terms);
        let keys: BTreeSet<Vec<u8>> = entries_of(&bytes, SectionKind::TermDict, field)
            .into_keys()
            .collect();
        let n = keys.len() as u64;
        let last = keys.len() - 1;
        let mut shapes = vec![
            ("shifted by one", Values::Shift(1)),
            ("shifted by 2^32", Values::Shift(1 << 32)),
            ("starting at u32::MAX", Values::Shift(u64::from(u32::MAX))),
            (
                "starting at u32::MAX - 1",
                Values::Shift(u64::from(u32::MAX) - 1),
            ),
            ("ending at u64::MAX", Values::Shift(u64::MAX - (n - 1))),
            ("the first and last swapped", Values::Swap(0, last)),
            ("the last two swapped", Values::Swap(last - 1, last)),
            ("the first repeated", Values::Set(1, 0)),
            ("the last repeated", Values::Set(last, n - 2)),
            ("a gap at the end", Values::Set(last, n)),
            ("the first one 1", Values::Set(0, 1)),
            ("the last one u64::MAX", Values::Set(last, u64::MAX)),
            (
                "the last one 2^32 + its rank",
                Values::Set(last, (1 << 32) + n - 1),
            ),
            ("descending", Values::Reversed),
            ("all zero", Values::All(0)),
            ("all u32::MAX", Values::All(u64::from(u32::MAX))),
        ];
        if keys.len() > 4 {
            shapes.extend([
                ("two in the middle swapped", Values::Swap(2, 3)),
                ("one in the middle repeated", Values::Set(3, 2)),
                ("one in the middle skipped", Values::Set(3, 4)),
            ]);
        }
        for (name, shape) in shapes {
            let entries = shape.apply(&keys);
            assert!(
                !reference_ranks(&entries),
                "{name}: the case must break the rule"
            );
            let edited = with_fst(&bytes, SectionKind::TermDict, field, &entries);
            assert_dict_use(
                &edited,
                &schema,
                &want,
                &format!("{} keys, {name}", keys.len()),
            );
        }
    }
}

/// Inside the deep dictionary, values that are consecutive within every subtree but whose subtrees are out of order
/// (a node's runs each sound, joined wrongly): `ab..` before `a`, or `p` before `b`.
#[test]
fn consecutive_runs_joined_in_the_wrong_order_are_invalid() {
    let schema = sku_schema();
    let field = sku(&schema).get();
    let bytes = segment_of(&schema, &deep_terms());
    let entries = entries_of(&bytes, SectionKind::TermDict, field);
    let keys: Vec<Vec<u8>> = entries.keys().cloned().collect();
    let n = keys.len() as u64;
    let rotate = |prefix: &[u8], by: u64| -> BTreeMap<Vec<u8>, u64> {
        // The keys under `prefix` keep their order among themselves but start `by` later; the keys after them move
        // back to fill the hole: a permutation of the ranks, the subtrees moved as runs.
        let under: Vec<usize> = (0..keys.len())
            .filter(|&i| keys[i].starts_with(prefix))
            .collect();
        let (lo, hi) = (under[0] as u64, *under.last().unwrap() as u64 + 1);
        let len = hi - lo;
        keys.iter()
            .cloned()
            .zip(0_u64..)
            .map(|(k, r)| {
                let v = if (lo..hi).contains(&r) {
                    r + by
                } else if (hi..hi + by).contains(&r) {
                    r - len
                } else {
                    r
                };
                (k, v)
            })
            .collect()
    };
    let want = Err(section_error(SectionKind::TermDict, field, BAD_VALUE));
    for (prefix, by) in [
        (&b"ab"[..], 1),
        (&b"b"[..], 2),
        (&b"p"[..], 20),
        (&b"q"[..], 0),
    ] {
        let edited = rotate(prefix, by);
        assert_eq!(edited.len() as u64, n);
        let values: BTreeSet<u64> = edited.values().copied().collect();
        // A permutation of the ranks: no repeat, no gap; only the order is wrong (or right, for `by` 0).
        assert_eq!(values, (0..n).collect(), "{prefix:?}");
        let want = if by == 0 { Ok(()) } else { want.clone() };
        assert_eq!(reference_ranks(&edited), want.is_ok());
        let bytes = with_fst(&bytes, SectionKind::TermDict, field, &edited);
        assert_dict_use(&bytes, &schema, &want, &format!("{prefix:?} by {by}"));
    }
}

// ---- Invariant 2: the order of the checks ----

/// A `TermDict` whose values are not ranks and whose key count is not the `TermInfo` count: the count is checked
/// first, with the error the `TermInfo` check gives (`Section { kind: TermInfo, reason: Fst }`); with the structure
/// broken too, the structure is checked first (`Section { kind: TermDict, reason: Fst }`).
#[test]
fn a_wrong_term_info_count_comes_before_bad_values_and_a_broken_structure_before_both() {
    let schema = sku_schema();
    let field = sku(&schema).get();
    let bytes = segment_of(&schema, &deep_terms());
    let keys: BTreeSet<Vec<u8>> = entries_of(&bytes, SectionKind::TermDict, field)
        .into_keys()
        .collect();
    let count = Err(section_error(
        SectionKind::TermInfo,
        field,
        SegmentCorruption::Fst,
    ));
    let fewer: BTreeSet<Vec<u8>> = keys.iter().skip(1).cloned().collect();
    let more: BTreeSet<Vec<u8>> = keys.iter().cloned().chain([b"zzz".to_vec()]).collect();
    for (name, keys) in [("one key less", &fewer), ("one key more", &more)] {
        for shape in [
            Values::Ranks,
            Values::Shift(1),
            Values::Swap(0, 1),
            Values::Shift(1 << 32),
            Values::All(7),
        ] {
            let edited = with_fst(&bytes, SectionKind::TermDict, field, &shape.apply(keys));
            assert_dict_use(&edited, &schema, &count, &format!("{name}, {shape:?}"));
        }
    }
    // The structure broken as well: the root address of the shorter, shifted map moved one byte down.
    let mut seg = Seg::parse(&bytes);
    seg.edit_raw(SectionKind::TermDict, field, |p| {
        *p = fst_bytes(&Values::Shift(1).apply(&fewer));
        let at = p.len() - 12;
        let root = u64::from_le_bytes(p[at..at + 8].try_into().unwrap());
        p[at..at + 8].copy_from_slice(&(root - 1).to_le_bytes());
    });
    let segment = open(&schema, &seg.to_bytes()).unwrap();
    for attempt in ["first", "second"] {
        match segment.terms(sku(&schema)).map(drop) {
            Err(ReadError::Section {
                kind: SectionKind::TermDict,
                field: f,
                reason: SegmentCorruption::Fst,
                ..
            }) if f == field => {}
            other => {
                panic!("the {attempt} use: expected the TermDict's structure error, got {other:?}")
            }
        }
    }
}

// ---- Invariant 3: IdMap values ----

/// `bytes` (a segment of `doc_count` documents) with an `IdMap` of `entries`; its first use, a second one and
/// `verify` (when the first use fails) give `want`.
fn assert_id_use(
    bytes: &[u8],
    entries: &BTreeMap<Vec<u8>, u64>,
    want: &Result<(), SegmentCorruption>,
    what: &str,
) {
    let schema = sku_schema();
    let doc_count = open(&schema, bytes).unwrap().doc_count();
    assert_eq!(
        &reference_ids(entries, doc_count),
        want,
        "{what}: the reference"
    );
    let edited = with_fst(bytes, SectionKind::IdMap, SEGMENT_FIELD, entries);
    let segment =
        open(&schema, &edited).unwrap_or_else(|e| panic!("{what}: the open failed: {e:?}"));
    let want = want.map_err(|r| section_error(SectionKind::IdMap, SEGMENT_FIELD, r));
    for (attempt, id) in [("first", doc_id(0)), ("second", "absent".to_owned())] {
        let got = segment.docid_of(&id).map(drop);
        assert_eq!(got, want, "{what}: the {attempt} use");
    }
    if let Err(e) = &want {
        assert_eq!(segment.verify().as_ref(), Err(e), "{what}: verify");
        // The TermDict is not touched by the damage.
        segment.terms(sku(&schema)).unwrap();
    }
}

/// A named `IdMap` and the outcome of its first use.
type IdCase = (
    &'static str,
    BTreeMap<Vec<u8>, u64>,
    Result<(), SegmentCorruption>,
);

/// Ids `d000000`.. of `doc_count` documents, each mapped to its docid.
fn identity_ids(doc_count: usize) -> BTreeMap<Vec<u8>, u64> {
    (0..doc_count)
        .map(|i| (doc_id(i).into_bytes(), i as u64))
        .collect()
}

/// An `IdMap` with a docid repeated, or at or past `doc_count`, or past `u32`, is `Invalid` at its first use, with
/// as many keys as documents (the plain bitmap), more (pigeonhole), or fewer (the `RoaringBitmap`); with fewer keys
/// and sound values it is `Fst`. At 63, 64 and 65 documents (a bitmap word's edges) and a few others.
#[test]
fn id_map_values_are_checked_whatever_its_key_count() {
    for n in [1_usize, 2, 63, 64, 65, 130] {
        let terms: Vec<String> = (0..n).map(|i| format!("t{i}")).collect();
        let bytes = segment_of(&sku_schema(), &terms);
        let ids = identity_ids(n);
        let key = |i: usize| doc_id(i).into_bytes();
        let last = n - 1;
        let set = |edits: &[(usize, u64)]| {
            let mut e = ids.clone();
            for &(i, v) in edits {
                e.insert(key(i), v);
            }
            e
        };
        let without = |gone: &[usize], edits: &[(usize, u64)]| {
            let mut e = set(edits);
            for &i in gone {
                e.remove(&key(i));
            }
            e
        };
        let n64 = n as u64;
        let mut cases: Vec<IdCase> = vec![
            ("sound", ids.clone(), Ok(())),
            ("the last at doc_count", set(&[(last, n64)]), Err(BAD_VALUE)),
            ("the first at doc_count", set(&[(0, n64)]), Err(BAD_VALUE)),
            (
                "the last at doc_count rounded up to 64",
                set(&[(last, n64.next_multiple_of(64))]),
                Err(BAD_VALUE),
            ),
            (
                "the last at u32::MAX",
                set(&[(last, u64::from(u32::MAX))]),
                Err(BAD_VALUE),
            ),
            ("the last at 2^32", set(&[(last, 1 << 32)]), Err(BAD_VALUE)),
            (
                "the first at u64::MAX",
                set(&[(0, u64::MAX)]),
                Err(BAD_VALUE),
            ),
            (
                "one id more, a repeat",
                {
                    let mut e = ids.clone();
                    e.insert(b"zzz".to_vec(), 0);
                    e
                },
                Err(BAD_VALUE),
            ),
            ("no ids", BTreeMap::new(), Err(SegmentCorruption::Fst)),
            (
                "one id less",
                without(&[last], &[]),
                Err(SegmentCorruption::Fst),
            ),
            (
                "one id less, the first",
                without(&[0], &[]),
                Err(SegmentCorruption::Fst),
            ),
        ];
        if n >= 2 {
            cases.extend([
                ("a permutation", set(&[(0, n64 - 1), (last, 0)]), Ok(())),
                (
                    "one id less, at doc_count",
                    without(&[0], &[(last, n64)]),
                    Err(BAD_VALUE),
                ),
                (
                    "the last repeats the first",
                    set(&[(last, 0)]),
                    Err(BAD_VALUE),
                ),
                (
                    "the first repeats the last",
                    set(&[(0, n64 - 1)]),
                    Err(BAD_VALUE),
                ),
                ("the first two repeat", set(&[(1, 0)]), Err(BAD_VALUE)),
            ]);
        }
        if n >= 3 {
            cases.push((
                "one id less, a repeat",
                without(&[0], &[(last, 1)]),
                Err(BAD_VALUE),
            ));
            cases.push((
                "one id less, docid doc_count - 1 repeated",
                without(&[0], &[(1, n64 - 1)]),
                Err(BAD_VALUE),
            ));
            cases.push((
                "half the ids, sound values",
                ids.iter()
                    .step_by(2)
                    .map(|(k, &v)| (k.clone(), v))
                    .collect(),
                Err(SegmentCorruption::Fst),
            ));
            cases.push((
                "half the ids, all docid 1",
                ids.keys().step_by(2).map(|k| (k.clone(), 1)).collect(),
                Err(BAD_VALUE),
            ));
        }
        for (name, entries, want) in cases {
            assert_id_use(&bytes, &entries, &want, &format!("{n} documents, {name}"));
        }
    }
}

// ---- Invariant 4: differential, against the check before ROADMAP 15.2.44 ----

/// Runs `test` over `strategy` with a fixed seed (`PROPTEST_RNG_SEED`, `PROPTEST_CASES`), printed on failure.
fn run<S: Strategy>(
    name: &'static str,
    seed: u64,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S::Value: std::fmt::Debug,
{
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(seed);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(if cfg!(feature = "slow") { 2048 } else { 128 });
    let mut runner = TestRunner::new(ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        test_name: Some(name),
        ..ProptestConfig::default()
    });
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

fn arb_values() -> impl Strategy<Value = Values> {
    prop_oneof![
        2 => Just(Values::Ranks),
        1 => prop_oneof![Just(1_u64), Just(1 << 32), Just(u64::from(u32::MAX)), any::<u64>()].prop_map(Values::Shift),
        2 => (any::<usize>(), any::<usize>()).prop_map(|(i, j)| Values::Swap(i, j)),
        2 => (any::<usize>(), prop_oneof![0_u64..80, any::<u64>()]).prop_map(|(i, v)| Values::Set(i, v)),
        1 => Just(Values::Reversed),
        1 => prop_oneof![0_u64..3, any::<u64>()].prop_map(Values::All),
        2 => any::<u64>().prop_map(Values::Random),
    ]
}

/// Cases of each differential test by expected outcome: `Ok`, the first `Section` error kind (`TermInfo` count or
/// `IdMap` key count: `Fst`), the values (`Invalid`). Each test asserts it reached all three.
static DICT_SEEN: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static ID_SEEN: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn class(want: &Result<(), ReadError>) -> usize {
    match want {
        Ok(()) => 0,
        Err(ReadError::Section {
            reason: SegmentCorruption::Fst,
            ..
        }) => 1,
        Err(_) => 2,
    }
}

fn assert_all_seen(seen: &[AtomicU64; 3], what: &str) {
    let counts = seen.each_ref().map(|n| n.load(Ordering::Relaxed));
    eprintln!(
        "{what}: ok {}, count {}, values {}",
        counts[0], counts[1], counts[2]
    );
    assert!(counts.iter().all(|&c| c > 0), "{what}: {counts:?}");
}

/// Random keyword dictionaries (terms over a small alphabet: deep shared prefixes) with random values, and sometimes
/// a key dropped or added: the first use returns exactly what the old check returned. The `TermInfo` count first
/// (`TermInfo`/`Fst`), then the values (`TermDict`/`Invalid`); values that pass read every term with its record.
#[test]
fn dictionary_first_use_matches_the_stream_check() {
    let schema = sku_schema();
    let field = sku(&schema);
    let strategy = (
        prop::collection::btree_set("[abc]{1,6}", 1..60),
        arb_values(),
        prop_oneof![4 => Just(0_i8), 1 => Just(-1_i8), 1 => Just(1_i8)],
    );
    run(
        "dictionary_first_use_matches_the_stream_check",
        0x1521_5244_d1c7,
        strategy,
        |(terms, values, count)| {
            let terms: Vec<String> = terms.into_iter().collect();
            let bytes = segment_of(&schema, &terms);
            let mut keys: BTreeSet<Vec<u8>> =
                entries_of(&bytes, SectionKind::TermDict, field.get())
                    .into_keys()
                    .collect();
            prop_assert_eq!(keys.len(), terms.len());
            match count {
                -1 if keys.len() > 1 => {
                    keys.pop_first();
                }
                1 => {
                    keys.insert(b"zz".to_vec());
                }
                _ => {}
            }
            let entries = values.apply(&keys);
            let edited = with_fst(&bytes, SectionKind::TermDict, field.get(), &entries);
            let want = if keys.len() != terms.len() {
                Err(section_error(
                    SectionKind::TermInfo,
                    field.get(),
                    SegmentCorruption::Fst,
                ))
            } else if reference_ranks(&entries) {
                Ok(())
            } else {
                Err(section_error(SectionKind::TermDict, field.get(), BAD_VALUE))
            };
            let segment =
                open(&schema, &edited).map_err(|e| TestCaseError::fail(format!("open: {e:?}")))?;
            DICT_SEEN[class(&want)].fetch_add(1, Ordering::Relaxed);
            prop_assert_eq!(&segment.terms(field).map(drop), &want);
            prop_assert_eq!(&segment.terms(field).map(drop), &want, "the second use");
            match &want {
                Ok(()) => {
                    let (read, _) = read_terms(&segment, field)
                        .map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
                    for (rank, (term, ordinal, df, docs)) in read.iter().enumerate() {
                        let doc = terms.iter().position(|t| t.as_bytes() == term).unwrap();
                        prop_assert_eq!(
                            (*ordinal, *df, docs.as_slice()),
                            (rank as u64, 1, &[doc as u32][..])
                        );
                    }
                    prop_assert_eq!(segment.verify(), Ok(()));
                }
                Err(e) => prop_assert_eq!(segment.verify(), Err(e.clone())),
            }
            Ok(())
        },
    );
    assert_all_seen(&DICT_SEEN, "dictionaries");
}

/// How a random `IdMap` assigns docids.
#[derive(Debug, Clone)]
enum Docids {
    /// Distinct docids from a shuffle of `0..max(n, keys)`: every key sound when `keys <= n` and the shuffle stays
    /// below `n`.
    Distinct(u64),
    /// Each docid drawn from `0..n + 2`: repeats and values at or past `doc_count`.
    Drawn(Vec<u64>),
    /// Distinct, with one key's docid then set to `v`.
    DistinctThen(u64, prop::sample::Index, u64),
}

/// Random `IdMap`s of segments of 1 to 140 documents: ids from a pool twice the document count, a key count from 0
/// to `n + 2`, docids distinct, drawn or edited. The first use returns exactly what the old walk returned: its first
/// bad docid (`Invalid`), else a key count other than `doc_count` (`Fst`), else `Ok` and every id its docid.
#[test]
fn id_map_first_use_matches_the_old_walk() {
    let schema = sku_schema();
    let strategy = (1_usize..140).prop_flat_map(|n| {
        let keys = prop_oneof![3 => Just(n), 1 => 0..=n + 2];
        (
            Just(n),
            keys,
            any::<u64>(),
            prop_oneof![
                any::<u64>().prop_map(Docids::Distinct),
                prop::collection::vec(0..n as u64 + 2, n + 2).prop_map(Docids::Drawn),
                (
                    any::<u64>(),
                    any::<prop::sample::Index>(),
                    prop_oneof![0..n as u64 + 1, Just(u64::from(u32::MAX)), any::<u64>()]
                )
                    .prop_map(|(s, i, v)| Docids::DistinctThen(s, i, v)),
            ],
        )
    });
    let mut built: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    for n in 1..140 {
        built.insert(
            n,
            segment_of(
                &schema,
                &(0..n).map(|i| format!("t{i}")).collect::<Vec<_>>(),
            ),
        );
    }
    run(
        "id_map_first_use_matches_the_old_walk",
        0x1521_5244_1d4a,
        strategy,
        |(n, k, pick, docids)| {
            let bytes = &built[&n];
            // `k` ids from the pool `d000000`..`d{2n}`, chosen by `pick`.
            let mut pool: Vec<usize> = (0..2 * n + 2).collect();
            shuffle(&mut pool, pick);
            let mut ids: Vec<usize> = pool[..k].to_vec();
            ids.sort_unstable();
            let shuffled = |seed: u64| {
                let mut d: Vec<u64> = (0..n.max(k) as u64).collect();
                shuffle(&mut d, seed);
                d
            };
            let values: Vec<u64> = match &docids {
                Docids::Distinct(seed) => shuffled(*seed),
                Docids::Drawn(v) => v.clone(),
                Docids::DistinctThen(seed, i, v) => {
                    let mut d = shuffled(*seed);
                    if k > 0 {
                        d[i.index(k)] = *v;
                    }
                    d
                }
            };
            let entries: BTreeMap<Vec<u8>, u64> = ids
                .iter()
                .zip(&values)
                .map(|(&i, &v)| (doc_id(i).into_bytes(), v))
                .collect();
            let want = reference_ids(&entries, n as u32)
                .map_err(|r| section_error(SectionKind::IdMap, SEGMENT_FIELD, r));
            let edited = with_fst(bytes, SectionKind::IdMap, SEGMENT_FIELD, &entries);
            let segment =
                open(&schema, &edited).map_err(|e| TestCaseError::fail(format!("open: {e:?}")))?;
            ID_SEEN[class(&want)].fetch_add(1, Ordering::Relaxed);
            prop_assert_eq!(&segment.docid_of("absent").map(drop), &want);
            prop_assert_eq!(
                &segment.docid_of(&doc_id(0)).map(drop),
                &want,
                "the second use"
            );
            match &want {
                Ok(()) => {
                    for (id, &v) in &entries {
                        let id = std::str::from_utf8(id).unwrap();
                        prop_assert_eq!(segment.docid_of(id), Ok(Some(v as u32)));
                    }
                }
                Err(e) => prop_assert_eq!(segment.verify(), Err(e.clone())),
            }
            Ok(())
        },
    );
    assert_all_seen(&ID_SEEN, "id maps");
}

/// A Fisher-Yates shuffle from a seed.
fn shuffle<T>(v: &mut [T], seed: u64) {
    let mut x = seed | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

// ---- Invariant 5: at scale ----

/// Distinct terms of a large dictionary (as `bench_open_large_dict`, smaller): two pseudo-words and the index.
fn large_terms(n: usize) -> Vec<String> {
    const SYLLABLES: [&str; 16] = [
        "ka", "lo", "mi", "nu", "pe", "ra", "si", "to", "va", "xe", "zo", "bi", "du", "fa", "gi",
        "ho",
    ];
    let mut x = 0x5EED_D1C7_u64;
    let mut word = || {
        let mut w = String::new();
        for _ in 0..3 {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            w.push_str(SYLLABLES[(x >> 60) as usize]);
        }
        w
    };
    (0..n)
        .map(|i| format!("{}-{}-{i}", word(), word()))
        .collect()
}

const LARGE: usize = 30_000;

/// A segment of 30 000 documents with a distinct `sku` each: a `TermDict` of 30 000 terms and an `IdMap` of as many
/// ids, both checked at their first use by the narrow pass end to end. Every term reads its rank, a df of 1 and its
/// one document; every id its docid. Then one value changed (or the ranks shifted past `u32`, which the narrow pass
/// leaves to the exact one) makes the `TermDict`'s first use `Invalid`; a repeated docid makes the `IdMap`'s
/// `Invalid` (plain bitmap), one id less `Fst` (`RoaringBitmap`), one id less and a repeat `Invalid`.
#[test]
fn a_large_dictionary_and_id_map_read_back_and_one_bad_value_is_found() {
    let schema = sku_schema();
    let field = sku(&schema);
    let terms = large_terms(LARGE);
    let bytes = segment_of(&schema, &terms);
    let segment = open(&schema, &bytes).unwrap();
    let mut sorted: Vec<(&String, usize)> = terms.iter().zip(0..).collect();
    sorted.sort_unstable();
    {
        let mut index = segment.terms(field).unwrap();
        assert_eq!(index.len(), LARGE as u64);
        for (rank, &(term, doc)) in sorted.iter().enumerate() {
            let info = index.get(term.as_bytes()).unwrap().unwrap();
            assert_eq!((info.ordinal(), info.df()), (rank as u64, 1), "{term}");
            let mut postings = index.postings(&info).unwrap();
            assert_eq!(postings.next().unwrap(), Some(doc as u32), "{term}");
            assert_eq!(postings.next().unwrap(), None, "{term}");
        }
        assert_eq!(index.get(b"absent").unwrap(), None);
    }
    for i in 0..LARGE {
        assert_eq!(segment.docid_of(&doc_id(i)), Ok(Some(i as u32)));
    }
    assert_eq!(segment.docid_of(&doc_id(LARGE)), Ok(None));
    drop(segment);

    let dict = entries_of(&bytes, SectionKind::TermDict, field.get());
    let keys: BTreeSet<Vec<u8>> = dict.keys().cloned().collect();
    assert_eq!(dict, ranks(&keys));
    let mid = LARGE / 2;
    let bad_dict = Err(section_error(SectionKind::TermDict, field.get(), BAD_VALUE));
    for (name, shape) in [
        ("two in the middle swapped", Values::Swap(mid, mid + 1)),
        (
            "one in the middle repeated",
            Values::Set(mid, mid as u64 - 1),
        ),
        (
            "the last one past the end",
            Values::Set(LARGE - 1, LARGE as u64),
        ),
        ("the first one 1", Values::Set(0, 1)),
        ("shifted past u32", Values::Shift(1 << 32)),
    ] {
        let edited = with_fst(
            &bytes,
            SectionKind::TermDict,
            field.get(),
            &shape.apply(&keys),
        );
        assert_dict_use(&edited, &schema, &bad_dict, &format!("large, {name}"));
    }

    let ids = identity_ids(LARGE);
    let key = |i: usize| doc_id(i).into_bytes();
    let mut repeated = ids.clone();
    repeated.insert(key(LARGE - 1), mid as u64);
    let mut fewer = ids.clone();
    fewer.remove(&key(mid));
    let mut fewer_repeated = fewer.clone();
    fewer_repeated.insert(key(LARGE - 1), 0);
    let mut past = ids.clone();
    past.insert(key(mid), LARGE as u64);
    for (name, entries, want) in [
        ("a docid repeated", repeated, Err(BAD_VALUE)),
        ("a docid at doc_count", past, Err(BAD_VALUE)),
        ("one id less", fewer, Err(SegmentCorruption::Fst)),
        ("one id less and a repeat", fewer_repeated, Err(BAD_VALUE)),
    ] {
        assert_id_use(&bytes, &entries, &want, &format!("large, {name}"));
    }
}
