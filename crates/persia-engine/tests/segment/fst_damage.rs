//! Damaged FSTs behind a valid CRC (SPEC §5.3.1, §5.3.6): the `fst` crate does not validate what it reads, so a
//! `TermDict` or `IdMap` payload with crafted bytes and a recomputed CRC used to make `Segment::open` panic (fuzz
//! crash `crash-5bac96d5`). The reader now checks the FST's structure first: such damage is a corruption `Err`. The open
//! checks the FST's CRC only; its structure and values are checked at its first use (ROADMAP 15.2.13, ADR-0072), so the
//! damage is reported there, and by every use after it.
//!
//! The first-use check itself: threads racing to the first use of one FST all get its one result (the corruption,
//! or the reads one reader alone gets); `Segment::reopen` checks again at its own first use; and random edits inside
//! an FST payload never fail the open, never panic, read the same at every call and in either order, leave the other
//! FSTs alone, and are a corruption wherever the check (or `verify`) can tell.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, Ordering};

use persia_engine::document::{Document, Value};
use persia_engine::schema::{CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder};
use persia_engine::segment::{ReadError, SectionKind, Segment, SegmentCorruption, WriteOptions};
use persia_format::ByteSource;
use persia_format::checksum::crc32c;
use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseError, TestRunner};

use super::read::read_back;
use super::{fixture_path, schema};
use crate::chain::chain;

/// A raw section: its kind, field and payload range (CRC excluded).
type RawSection = (SectionKind, u32, std::ops::Range<usize>);

/// The golden segment, and its raw sections (the FSTs).
fn golden() -> (Vec<u8>, Vec<RawSection>) {
    let bytes = std::fs::read(fixture_path()).unwrap();
    let segment = Segment::open(ByteSource::new(bytes.clone().into()), &schema()).unwrap();
    let raw = segment
        .sections()
        .unwrap()
        .into_iter()
        .filter(|s| s.stream.is_none())
        .map(|s| {
            let start = usize::try_from(s.offset).unwrap();
            let end = start + usize::try_from(s.len).unwrap() - 4;
            (s.kind, s.field, start..end)
        })
        .collect::<Vec<_>>();
    assert!(raw.iter().any(|(k, _, _)| *k == SectionKind::TermDict));
    assert!(raw.iter().any(|(k, _, _)| *k == SectionKind::IdMap));
    (bytes, raw)
}

/// `bytes` with the payload at `range` edited by `edit`, and its CRC recomputed.
fn damaged(bytes: &[u8], range: &std::ops::Range<usize>, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut b = bytes.to_vec();
    edit(&mut b[range.clone()]);
    let crc = crc32c(&b[range.clone()]);
    b[range.end..range.end + 4].copy_from_slice(&crc.to_le_bytes());
    b
}

fn open(bytes: &[u8]) -> Result<Segment, ReadError> {
    Segment::open(ByteSource::new(bytes.to_vec().into()), &schema())
}

/// The first use of the FST `(kind, field)`: a term lookup for a `TermDict`, an id lookup for the `IdMap`.
fn first_use(segment: &Segment, kind: SectionKind, field: u32) -> Result<(), ReadError> {
    if kind == SectionKind::IdMap {
        return segment.docid_of("d0001").map(drop);
    }
    let schema = schema();
    let id = schema
        .fields()
        .iter()
        .find(|f| f.id().get() == field)
        .unwrap()
        .id();
    segment.terms(id)?.get(b"a").map(drop)
}

/// `bytes` open (the open checks an FST's CRC only, ADR-0072), and the first use of the FST `(kind, field)` and
/// the one after it are both an FST corruption: a damaged FST is never used.
fn assert_fst_corruption(bytes: &[u8], kind: SectionKind, field: u32, what: &str) {
    let segment =
        open(bytes).unwrap_or_else(|e| panic!("{what}: expected the open to succeed, got {e:?}"));
    for attempt in ["first", "second"] {
        match first_use(&segment, kind, field) {
            Err(ReadError::Section {
                reason: SegmentCorruption::Fst,
                ..
            }) => {}
            other => {
                panic!("{what}: expected an FST corruption at the {attempt} use, got {other:?}")
            }
        }
    }
}

/// Structural damage `fst::Map::new` lets through (it checks little more than the length and version) is rejected
/// at the FST's first use, after an open that succeeds.
#[test]
fn structural_damage_is_an_fst_corruption() {
    let (bytes, raw) = golden();
    for (kind, field, range) in &raw {
        let (kind, field) = (*kind, *field);
        let n = range.len();
        let (count_at, root_at) = (n - 20, n - 12);
        let root = u64::from_le_bytes(bytes[range.start + root_at..][..8].try_into().unwrap());
        let set = |at: usize, v: u64| {
            damaged(&bytes, range, |p| {
                p[at..at + 8].copy_from_slice(&v.to_le_bytes());
            })
        };
        // The fuzz crash: a root address `fst` accepts but that points into the middle of the nodes.
        for r in [root - 1, root - 2, 17, 16] {
            assert_fst_corruption(&set(root_at, r), kind, field, &format!("{kind:?} root {r}"));
        }
        assert_fst_corruption(
            &set(root_at, u64::MAX),
            kind,
            field,
            &format!("{kind:?} huge root"),
        );
        assert_fst_corruption(
            &set(count_at, 1 << 40),
            kind,
            field,
            &format!("{kind:?} key count"),
        );
        assert_fst_corruption(&set(0, 2), kind, field, &format!("{kind:?} version"));
        // The root's state byte: every encoding of a node, pointing anywhere its bytes say.
        for v in 0..=u8::MAX {
            // Whatever open does with it, neither it nor a full read panics, and what it rejects is a corruption.
            if let Err(e) = read_back(&schema(), &damaged(&bytes, range, |p| p[root_at - 1] = v)) {
                assert!(
                    e.is_corruption(),
                    "{kind:?} root state byte {v}: {}",
                    chain(&e)
                );
            }
        }
    }
}

/// Every byte of each FST payload, set to a few values with the CRC recomputed: open and a full read never panic,
/// and whatever open rejects is a corruption.
#[test]
fn damaged_fst_bytes_never_panic() {
    let (bytes, raw) = golden();
    for (kind, _, range) in &raw {
        for at in 0..range.len() {
            let old = bytes[range.start + at];
            for v in [0, u8::MAX, old ^ 0x01, old ^ 0x80, old.wrapping_sub(1)] {
                if v == old {
                    continue;
                }
                let b = damaged(&bytes, range, |p| p[at] = v);
                match read_back(&schema(), &b) {
                    Ok(_) => {}
                    Err(e) => assert!(e.is_corruption(), "{kind:?} byte {at} = {v}: {}", chain(&e)),
                }
            }
        }
    }
}

// ---- First use: concurrent readers, a reopen, random damage (ROADMAP 15.2.13, ADR-0072) ----

/// A term, its `TermInfo` numbers (ordinal, df, ttf, max_tf, min_norm) and its documents: what a reader gets for it,
/// without the segment instance that read it.
type TermRead = (Vec<u8>, [u64; 5], Vec<u32>);

/// Everything a reader gets from one FST through the public reader.
#[derive(Debug, Clone, PartialEq)]
enum FstRead {
    /// A `TermDict`: every term in order, then the ordinal each probe finds.
    Terms {
        terms: Vec<TermRead>,
        probes: Vec<Option<u64>>,
    },
    /// The `IdMap`: the docid of each probed id.
    Ids(Vec<Option<u32>>),
}

/// What [`read_fst`] looks up: every term (by field) and id of the sound golden segment, and some it does not hold.
struct Probes {
    terms: BTreeMap<u32, Vec<Vec<u8>>>,
    ids: Vec<String>,
}

fn field_id(field: u32) -> FieldId {
    schema()
        .fields()
        .iter()
        .find(|f| f.id().get() == field)
        .unwrap()
        .id()
}

fn probes(bytes: &[u8], raw: &[RawSection]) -> Probes {
    let segment = open(bytes).unwrap();
    let mut terms = BTreeMap::new();
    for (kind, field, _) in raw {
        if *kind != SectionKind::TermDict {
            continue;
        }
        let index = segment.terms(field_id(*field)).unwrap();
        let mut stream = index.range(Bound::Unbounded, Bound::Unbounded);
        let mut held = vec![Vec::new(), b"zzzz".to_vec(), vec![0xff; 3]];
        while let Some(next) = stream.next() {
            held.push(next.unwrap().0.to_vec());
        }
        terms.insert(*field, held);
    }
    let mut ids: Vec<String> = (0..segment.doc_count())
        .map(|d| segment.id_of(d).unwrap())
        .collect();
    ids.extend(["absent".to_owned(), String::new()]);
    Probes { terms, ids }
}

/// The FST `(kind, field)` of `segment` read whole: every term with its record and documents and a lookup of each
/// probe (a `TermDict`), or a lookup of each probed id (the `IdMap`).
fn read_fst(
    segment: &Segment,
    kind: SectionKind,
    field: u32,
    probes: &Probes,
) -> Result<FstRead, ReadError> {
    if kind == SectionKind::IdMap {
        let ids = probes.ids.iter().map(|id| segment.docid_of(id));
        return ids.collect::<Result<_, _>>().map(FstRead::Ids);
    }
    let mut index = segment.terms(field_id(field))?;
    let mut terms = Vec::new();
    let mut stream = index.range(Bound::Unbounded, Bound::Unbounded);
    while let Some(next) = stream.next() {
        let (term, info) = next?;
        let term = term.to_vec();
        let mut postings = index.postings(&info)?;
        let mut docs = Vec::new();
        while let Some(doc) = postings.next()? {
            docs.push(doc);
        }
        let numbers = [
            info.ordinal(),
            u64::from(info.df()),
            info.ttf(),
            u64::from(info.max_tf()),
            u64::from(info.min_norm()),
        ];
        terms.push((term, numbers, docs));
    }
    let mut found = Vec::new();
    for probe in &probes.terms[&field] {
        found.push(index.get(probe)?.map(|i| i.ordinal()));
    }
    Ok(FstRead::Terms {
        terms,
        probes: found,
    })
}

/// The FST's version set to 99 (SPEC §5.3: "header version 3"), its CRC recomputed.
fn version_99(bytes: &[u8], range: &std::ops::Range<usize>) -> Vec<u8> {
    damaged(bytes, range, |p| {
        p[..8].copy_from_slice(&99_u64.to_le_bytes());
    })
}

/// `err` is the corruption the check of the FST `(kind, field)` reports for [`version_99`].
fn assert_version_error(err: &ReadError, kind: SectionKind, field: u32, what: &str) {
    assert!(
        matches!(
            err,
            ReadError::Section { kind: k, field: f, reason: SegmentCorruption::Fst, .. }
                if *k == kind && *f == field
        ),
        "{what}: expected an FST corruption of {kind:?} {field}, got {err:?}"
    );
    assert!(err.is_corruption(), "{what}: {err:?}");
}

const THREADS: usize = 8;

/// Runs `f(thread index)` on [`THREADS`] threads released together by a barrier, so that their first uses of a
/// segment's FSTs race; what each returned, in thread order. A panic in any thread fails the test.
fn race<T: Send>(f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let barrier = Barrier::new(THREADS);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..THREADS)
            .map(|i| {
                let (f, barrier) = (&f, &barrier);
                s.spawn(move || {
                    barrier.wait();
                    f(i)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a reader thread panicked"))
            .collect()
    })
}

/// Concurrent first uses of one damaged FST (ADR-0072 decision 1: "whichever reader thread comes first"; decision
/// 2: the result is kept and returned by every use): every thread gets the same corruption, at every use, whether
/// its first call is the read or `verify`.
#[test]
fn concurrent_first_uses_of_a_damaged_fst_all_get_the_same_corruption() {
    let (bytes, raw) = golden();
    let probes = probes(&bytes, &raw);
    for (kind, field, range) in &raw {
        let (kind, field) = (*kind, *field);
        let edited = version_99(&bytes, range);
        for round in 0..4 {
            let segment = open(&edited).unwrap();
            let outcomes = race(|i| {
                let read = || read_fst(&segment, kind, field, &probes).err();
                let verify = || segment.verify().err();
                if i % 2 == 0 {
                    [read(), verify(), read()]
                } else {
                    [verify(), read(), verify()]
                }
            });
            let what = format!("{kind:?} {field} round {round}");
            let first = outcomes[0][0].clone().unwrap();
            assert_version_error(&first, kind, field, &what);
            for (thread, errors) in outcomes.iter().enumerate() {
                for (call, error) in errors.iter().enumerate() {
                    assert_eq!(
                        error.as_ref(),
                        Some(&first),
                        "{what}: thread {thread}, call {call}"
                    );
                }
            }
        }
    }
}

/// Concurrent first uses of sound FSTs: every thread reads exactly what one reader alone reads, and `verify`
/// passes. Each thread starts at another FST, so the first uses of different FSTs race as well.
#[test]
fn concurrent_first_uses_of_sound_fsts_all_read_what_one_reader_reads() {
    let (bytes, raw) = golden();
    let probes = probes(&bytes, &raw);
    let alone = open(&bytes).unwrap();
    let expected: Vec<FstRead> = raw
        .iter()
        .map(|(k, f, _)| read_fst(&alone, *k, *f, &probes).unwrap())
        .collect();
    let n = raw.len();
    for round in 0..4 {
        let segment = open(&bytes).unwrap();
        let outcomes = race(|i| {
            let mut reads: Vec<Option<Result<FstRead, ReadError>>> = vec![None; n];
            for j in 0..n {
                let at = (i + j) % n;
                reads[at] = Some(read_fst(&segment, raw[at].0, raw[at].1, &probes));
            }
            (reads, segment.verify())
        });
        for (thread, (reads, verify)) in outcomes.into_iter().enumerate() {
            assert_eq!(verify, Ok(()), "round {round}, thread {thread}");
            for (at, read) in reads.into_iter().enumerate() {
                assert_eq!(
                    read,
                    Some(Ok(expected[at].clone())),
                    "round {round}, thread {thread}, {:?} {}",
                    raw[at].0,
                    raw[at].1
                );
            }
        }
    }
}

/// [`schema`] evolved with one more field (SPEC §6.2.4): ids of the existing fields stay.
fn evolved() -> CollectionSchema {
    let schema = schema();
    let mut proposed = SchemaBuilder::new(schema.name());
    for f in schema.fields() {
        proposed = proposed.field(f.name(), f.kind().clone());
    }
    let proposed = proposed
        .field("added", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    schema.evolve(&proposed).unwrap()
}

/// `Segment::reopen` (a schema evolution, SPEC §6.2.4) opens the same bytes again, so it leaves the FSTs to their
/// first use too: a reopen of a segment with a damaged FST succeeds, with the same schema or an evolved one, and the
/// reopened segment's first use (and `verify`) is the corruption, whether the original used the FST first or not.
/// A sound segment reopened after its original read every FST reads the same.
#[test]
fn a_reopened_segment_checks_a_damaged_fst_at_its_own_first_use() {
    let (bytes, raw) = golden();
    let probes = probes(&bytes, &raw);
    let schemas = [schema(), evolved()];
    for (kind, field, range) in &raw {
        let (kind, field) = (*kind, *field);
        let edited = version_99(&bytes, range);
        let original = open(&edited).unwrap();
        let mut reopened = Vec::new();
        for (s, name) in schemas.iter().zip(["same schema", "evolved schema"]) {
            let what = format!("{kind:?} {field}, {name}");
            let r = original
                .reopen(s)
                .unwrap_or_else(|e| panic!("{what}: the reopen failed: {e:?}"));
            for attempt in ["first", "second"] {
                let err = read_fst(&r, kind, field, &probes).unwrap_err();
                assert_version_error(&err, kind, field, &format!("{what}, {attempt} use"));
            }
            let err = r.verify().unwrap_err();
            assert_version_error(&err, kind, field, &format!("{what}, verify"));
            reopened.push(r);
        }
        // The original was never used: its first use fails on its own, and so does a reopen made after it.
        let err = first_use(&original, kind, field).unwrap_err();
        assert_version_error(&err, kind, field, &format!("{kind:?} {field}, original"));
        let late = original.reopen(&schemas[1]).unwrap();
        let err = first_use(&late, kind, field).unwrap_err();
        assert_version_error(&err, kind, field, &format!("{kind:?} {field}, late reopen"));
        // FSTs that are not damaged read as in the sound segment, in every instance.
        let sound = open(&bytes).unwrap();
        for (k, f, _) in raw.iter().filter(|(k, f, _)| (*k, *f) != (kind, field)) {
            let want = read_fst(&sound, *k, *f, &probes).unwrap();
            for s in reopened.iter().chain([&original, &late]) {
                assert_eq!(
                    read_fst(s, *k, *f, &probes).as_ref(),
                    Ok(&want),
                    "{k:?} {f}"
                );
            }
        }
    }

    let sound = open(&bytes).unwrap();
    let reads: Vec<FstRead> = raw
        .iter()
        .map(|(k, f, _)| read_fst(&sound, *k, *f, &probes).unwrap())
        .collect();
    for s in &schemas {
        let r = sound.reopen(s).unwrap();
        r.verify().unwrap();
        for ((k, f, _), want) in raw.iter().zip(&reads) {
            assert_eq!(
                read_fst(&r, *k, *f, &probes).as_ref(),
                Ok(want),
                "{k:?} {f}"
            );
        }
    }
}

/// A byte edit of an FST payload.
#[derive(Debug, Clone)]
enum Edit {
    Set(u8),
    Xor(u8),
    Add(u8),
}

/// Where an edit lands: anywhere in the payload, or among its last 32 bytes (the key count, root address and
/// checksum, SPEC §5.3), which decide how the rest is read.
#[derive(Debug, Clone)]
enum At {
    Anywhere(prop::sample::Index),
    FromEnd(usize),
}

/// Edits of one FST payload, and whether the first call on the segment is `verify` rather than a read.
#[derive(Debug, Clone)]
struct Damage {
    section: prop::sample::Index,
    edits: Vec<(At, Edit)>,
    verify_first: bool,
}

fn arb_damage() -> impl Strategy<Value = Damage> {
    let at = prop_oneof![
        any::<prop::sample::Index>().prop_map(At::Anywhere),
        (0_usize..32).prop_map(At::FromEnd),
    ];
    let edit = prop_oneof![
        any::<u8>().prop_map(Edit::Set),
        (1_u8..=u8::MAX).prop_map(Edit::Xor),
        (1_u8..=u8::MAX).prop_map(Edit::Add),
    ];
    (
        any::<prop::sample::Index>(),
        prop::collection::vec((at, edit), 1..=4),
        any::<bool>(),
    )
        .prop_map(|(section, edits, verify_first)| Damage {
            section,
            edits,
            verify_first,
        })
}

/// What a segment gives: each FST's read (in [`golden`]'s order) and `verify`.
type Outcome = (Vec<Result<FstRead, ReadError>>, Result<(), ReadError>);

/// Opens `edited` and reads every FST and verifies, `verify` first or last; each call made twice gives the same.
fn outcome(
    edited: &[u8],
    raw: &[RawSection],
    probes: &Probes,
    verify_first: bool,
) -> Result<Outcome, TestCaseError> {
    // ADR-0072 decision 3: the open checks a raw section's CRC, not what the FST holds.
    let segment =
        open(edited).map_err(|e| TestCaseError::fail(format!("the open failed: {e:?}")))?;
    let early = verify_first.then(|| segment.verify());
    let mut reads = Vec::new();
    for (kind, field, _) in raw {
        let read = read_fst(&segment, *kind, *field, probes);
        let again = read_fst(&segment, *kind, *field, probes);
        prop_assert_eq!(&read, &again, "{:?} {} read twice", kind, field);
        reads.push(read);
    }
    let verify = segment.verify();
    if let Some(early) = early {
        prop_assert_eq!(&early, &verify, "verify before and after the reads");
    }
    prop_assert_eq!(&verify, &segment.verify(), "verify twice");
    Ok((reads, verify))
}

/// Cases by what became of the damaged FST: its read failed; it read but `verify` failed; both passed.
static SEEN: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn check_damage(
    bytes: &[u8],
    raw: &[RawSection],
    probes: &Probes,
    sound: &[FstRead],
    damage: &Damage,
) -> Result<(), TestCaseError> {
    let which = damage.section.index(raw.len());
    let (kind, field, range) = &raw[which];
    let (kind, field) = (*kind, *field);
    let edited = damaged(bytes, range, |p| {
        for (at, edit) in &damage.edits {
            let at = match at {
                At::Anywhere(i) => i.index(p.len()),
                At::FromEnd(k) => p.len() - 1 - (*k).min(p.len() - 1),
            };
            p[at] = match edit {
                Edit::Set(v) => *v,
                Edit::Xor(v) => p[at] ^ v,
                Edit::Add(v) => p[at].wrapping_add(*v),
            };
        }
    });
    let (reads, verify) = outcome(&edited, raw, probes, damage.verify_first)?;
    // Whichever call runs the check first, each gives the same.
    prop_assert_eq!(
        outcome(&edited, raw, probes, !damage.verify_first)?,
        (reads.clone(), verify.clone()),
        "the other order"
    );
    if let Err(e) = &verify {
        prop_assert!(e.is_corruption(), "verify: {:?}", e);
    }
    let class = match (&reads[which], &verify) {
        (Err(_), _) => 0,
        (Ok(_), Err(_)) => 1,
        (Ok(_), Ok(())) => 2,
    };
    SEEN[class].fetch_add(1, Ordering::Relaxed);
    let tag = schema().field("tag").unwrap().id().get();
    for (i, (read, want)) in reads.iter().zip(sound).enumerate() {
        if i != which {
            // Damage to one FST never changes what another reads.
            prop_assert_eq!(
                read,
                &Ok(want.clone()),
                "{:?} {}, undamaged",
                raw[i].0,
                raw[i].1
            );
            continue;
        }
        match read {
            Err(e) => {
                prop_assert!(e.is_corruption(), "{:?}", e);
                prop_assert!(
                    verify.is_err(),
                    "the read failed ({:?}) but verify passed",
                    e
                );
                // The FST's own check failed: `verify` checks every FST first and finds the same.
                if matches!(
                    e,
                    ReadError::Section {
                        kind: SectionKind::TermDict | SectionKind::IdMap | SectionKind::TermInfo,
                        ..
                    }
                ) {
                    prop_assert_eq!(&verify, &Err(e.clone()));
                }
            }
            Ok(got) => {
                if let (FstRead::Terms { terms: got, .. }, FstRead::Terms { terms: want, .. }) =
                    (got, want)
                {
                    // A checked `TermDict` holds one value per record, each its rank (SPEC §5.3.1): whatever its
                    // keys, its terms read their own records and documents.
                    prop_assert_eq!(got.len(), want.len());
                    for (g, w) in got.iter().zip(want) {
                        prop_assert_eq!((&g.1, &g.2), (&w.1, &w.2));
                    }
                }
                // `verify` ties the `IdMap` to the `IdList` and a keyword dictionary to its column: what passes it
                // reads as the sound segment does.
                if verify.is_ok() && (kind == SectionKind::IdMap || field == tag) {
                    prop_assert_eq!(got, want);
                }
            }
        }
    }
    Ok(())
}

/// Random byte edits inside one FST payload, its CRC recomputed: the open succeeds (it checks the CRC only,
/// ADR-0072); every read of every FST and `verify` either succeed or are a corruption, never a panic; each call
/// made twice, and in either order, gives the same; the other FSTs read as before; what `verify` accepts reads
/// correctly where `verify` can tell. Seeded (`PROPTEST_RNG_SEED`, `PROPTEST_CASES`); the seed is printed on failure.
#[test]
fn random_damage_inside_an_fst_is_found_at_first_use_or_reads_consistently() {
    const SEED: u64 = 0x15_2013_0072;
    let (bytes, raw) = golden();
    let probes = probes(&bytes, &raw);
    let segment = open(&bytes).unwrap();
    let sound: Vec<FstRead> = raw
        .iter()
        .map(|(k, f, _)| read_fst(&segment, *k, *f, &probes).unwrap())
        .collect();
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(if cfg!(feature = "slow") { 4096 } else { 256 });
    let mut runner = TestRunner::new(ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        source_file: Some(file!()),
        test_name: Some("random_damage_inside_an_fst"),
        ..ProptestConfig::default()
    });
    if let Err(e) = runner.run(&arb_damage(), |d| {
        check_damage(&bytes, &raw, &probes, &sound, &d)
    }) {
        panic!("failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
    let counts = SEEN.each_ref().map(|n| n.load(Ordering::Relaxed));
    eprintln!(
        "damaged FST: read failed {}, verify failed {}, both passed {}",
        counts[0], counts[1], counts[2]
    );
    // The edits reach both sides of the check, not only the rejections.
    assert!(counts[0] > 0 && counts[1] + counts[2] > 0, "{counts:?}");
}

/// A `TermDict` payload of one key, the empty term (rank 0, as its one `TermInfo` record says): `header` (the 16 bytes
/// of a real one), then a non-final node with no transitions, then `depth` layers of two transitions each to the
/// layer below, the last one the final root. It holds `2^depth` paths that end in no key, in `3 + 6 * depth` bytes of
/// nodes.
fn keyless_dict(header: &[u8], depth: usize) -> Vec<u8> {
    let mut p = header.to_vec();
    p.extend_from_slice(&[0, 0, 0]); // sizes, a transition count of 0, the state of a non-final node
    for layer in 1..=depth {
        // Address deltas 1 (the node below), inputs `b` and `a`, sizes (1-byte deltas, no outputs), the state: two
        // transitions, final on the root.
        let state = if layer == depth { 0x42 } else { 0x02 };
        p.extend_from_slice(&[1, 1, b'b', b'a', 0x10, state]);
    }
    let root = p.len() - 1;
    p.extend_from_slice(&1_u64.to_le_bytes());
    p.extend_from_slice(&(root as u64).to_le_bytes());
    p.extend_from_slice(&0_u32.to_le_bytes());
    p
}

/// ROADMAP 15.2.48: an FST's nodes all hold a key, but an empty map's root. A `TermDict` of one key over 2^60 paths
/// that end in none, behind a valid CRC, used to pass the structure check, and its first use streamed every path (a
/// stream walks keyless paths too): a hang. Its first use, and every one after, is now an FST corruption.
#[test]
fn a_dictionary_with_paths_that_end_in_no_key_is_corrupt_at_its_first_use() {
    let schema = SchemaBuilder::new("keyless")
        .field("sku", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let sku = schema.field("sku").unwrap().id();
    // One term, of a length whose `TermDict` the layers fill exactly (the check wants nodes back to back).
    for len in 380..400 {
        let doc = Document::new("d0").with(sku, Value::String("x".repeat(len)));
        let bytes = super::build(&schema, &[doc], WriteOptions::default());
        let segment = Segment::open(ByteSource::new(bytes.clone().into()), &schema).unwrap();
        let section = segment
            .sections()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SectionKind::TermDict)
            .unwrap();
        let start = usize::try_from(section.offset).unwrap();
        let range = start..start + usize::try_from(section.len).unwrap() - 4;
        let Some(nodes) = range.len().checked_sub(16 + 20 + 3) else {
            continue;
        };
        if nodes % 6 != 0 || nodes / 6 < 60 {
            continue;
        }
        let payload = keyless_dict(&bytes[range.clone()][..16], nodes / 6);
        assert_eq!(payload.len(), range.len());
        let bytes = damaged(&bytes, &range, |p| p.copy_from_slice(&payload));
        let segment = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();
        for attempt in ["first", "second"] {
            match segment.terms(sku).map(drop) {
                Err(ReadError::Section {
                    kind: SectionKind::TermDict,
                    reason: SegmentCorruption::Fst,
                    ..
                }) => {}
                other => panic!("the {attempt} use: expected an FST corruption, got {other:?}"),
            }
        }
        assert!(segment.verify().unwrap_err().is_corruption());
        return;
    }
    panic!("no term length gives a TermDict the layers fill");
}
