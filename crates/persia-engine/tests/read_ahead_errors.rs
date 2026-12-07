//! Read-ahead hints change no error, run no check and read no block of their own (SPEC §7.3: "the hints ignore their
//! own failures and never run a check the search would not run at that point, so the order of reported errors is
//! unchanged"; SPEC §10.6; ROADMAP 15.2.49, ADR-0073 amended), at database level.
//!
//! Every database here reads its segments by ranges through a [`Probe`]: a simulated file that records each read
//! and each hint and fails chosen reads. What a search must report is computed without any hint: from the segments'
//! own accessors (`terms(field).get(term)`, `id_of`, `blob_ref`), from a segment opened through a source that takes
//! no hint, or from the same search run with a plan that holds no hint (the second of two plans of the query, made
//! before any search ran: `attempt`), which therefore asks for no list.
//!
//! Invariants:
//! 1. A term's lookup reports the error of the first segment, in segment order, that has one (a damaged `TermInfo`
//!    block or a damaged `TermDict`), whatever the later segments hold and whichever FSTs are checked already; it
//!    runs exactly the FST checks an unhinted walk of the segments runs, reads exactly what that walk reads, and
//!    asks only for records of segments whose FST was checked before it started.
//! 2. A page of ids reports the error of its earliest hit that has one, whatever damage the hints met in later
//!    hits' blocks first.
//! 3. A search over segments with damaged `Skip`, `Postings`, `Freqs`, `Positions` or `Norms` blocks returns what
//!    the same search returns when its plan asks for no list: the same error (so the same segment), or the same
//!    hits; on the calling thread with the default pruning and exhaustively, and exhaustively on a pool (with pruning,
//!    which damaged block a pool's views meet depends on how far the earlier views' thresholds had got, hints or not).
//! 4. A database's open of a segment with a damaged byte fails with the error an open of that segment through a
//!    source that takes no hint fails with, read-write and read-only, or opens when that one opens.
//! 5. A cold search with hints reads from its file exactly the blocks the same search reads when its plan asks for
//!    no list (the same reads in the same order when the page reads documents; the same set, each block once, when
//!    the page reads ids, against the blocks `id_of` and `blob_ref` read for its hits), misses the block cache as
//!    often, and runs the same FST checks: one per `TermDict` of a searched field per segment, at that field's first
//!    search, also when the search before it told its snapshot that it read from the file.
//! 6. A read that fails with an I/O error is reported by the read that owns it and by no hint: the hint that met
//!    it first says nothing, nothing of the failure is kept, and the same search succeeds once the reads do.
//! 7. A block cache that keeps nothing counts no miss: its searches ask for nothing, and read their pages' ids
//!    exactly as `id_of` and `blob_ref` read them (no hint path reads the record ends a second time).
//! 8. An open asks for the block holding the last record end of `DocStore`, `IdList` and `BlobRefs` before it checks
//!    it, and reads nothing of a segment's frame that it did not ask for first.
//! 9. A record end that names no valid id (below the end before it, past the data, a record longer than
//!    `MAX_ID_LEN`) is the corruption `id_of` reports, and no block is asked for because of it.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    missing_docs
)] // Tests: inputs are fixed.

#[path = "support/ahead.rs"]
mod ahead;
#[path = "support/split.rs"]
mod split_segment;

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    Database, DatabaseError, Execution, Located, ReadOnlyDatabase, ReadOnlyOptions, SearchRequest,
    Snapshot, Threads,
};
use persia_engine::document::MAX_ID_LEN;
use persia_engine::manifest::{
    CollectionDiff, Location, Manifest, ManifestDiff, SegmentEntry, SegmentId,
};
use persia_engine::query::{BoolQuery, PhraseQuery, PhraseTerm, Query, TermQuery};
use persia_engine::schema::FieldId;
use persia_engine::search::{Projection, Pruning, RequestError, SearchError, SearchPlan};
use persia_engine::segment::{
    BlockCache, ReadError, SEGMENT_FIELD, SectionKind, Segment, SegmentBuilder, SegmentCorruption,
    SegmentMeta, SegmentRanges, SegmentWriter, WriteOptions,
};
use persia_format::ByteSource;
use persia_format::block::Compression;
use persia_format::frame::FrameKind;
use persia_storage::container::sim::SimFile;
use persia_storage::container::{Commit, Container, ContainerFile};

use ahead::{
    Event, HitKey, Layout, Probe, body_term, built, copy_of, current, damage_fst, document, exec,
    fields, fill, fill_into, flip, hit_key, ids_by_n, options, pool, schema, split,
};

/// Documents per segment of the databases here: sections of several 512-byte blocks, `common` with skip entries.
const DOCS: usize = 600;

fn registry() -> AnalyzerRegistry {
    AnalyzerRegistry::builtin()
}

/// Where the segments of the database in `file` are.
fn layout(file: &SimFile) -> Layout {
    let db = ReadOnlyDatabase::open_on(file.clone(), &registry()).unwrap();
    Layout::of(&db.snapshot(), "a")
}

/// A read-write database on a probe over `file`, the events of its open dropped.
fn open(file: &SimFile) -> (Database<Probe>, Probe) {
    let probe = Probe::new(file.clone());
    let db = Database::open_on(probe.clone(), options(512, None)).unwrap();
    probe.take();
    (db, probe)
}

/// A read-only database on a probe over `file`, the events of its open dropped.
fn open_read_only(file: &SimFile) -> (ReadOnlyDatabase<Probe>, Probe) {
    let probe = Probe::new(file.clone());
    let db = ReadOnlyDatabase::open_on(probe.clone(), &registry()).unwrap();
    probe.take();
    (db, probe)
}

fn plan_error(e: SearchError) -> ReadError {
    match e {
        SearchError::Read(e) => e,
        other => panic!("not a read error: {other:?}"),
    }
}

fn request_error(e: RequestError) -> ReadError {
    match e {
        RequestError::Read(e) => e,
        other => panic!("not a read error: {other:?}"),
    }
}

/// `query` planned and run with `request` on `snapshot`: its hits, or the read error of whichever step failed.
///
/// `hints`: whether the search is one that asks for its lists. A plan asks when a search of its snapshot told of a
/// miss since the plan before it, or when its own lookups missed the block cache (`SearchPlan::planned`); here the
/// snapshot is fresh, so the plan asks because its lookups read their records from the file. Without `hints` the
/// query is planned twice and the second plan runs: the first plan's lookups read the records and the statistics
/// keep them, so the second's miss nothing, no search has run to tell of a miss, and the first plan (which holds
/// the hint) is dropped without running. That search gives no hint from its plan. What is left is what a search
/// gives without one: the later segments' records once a lookup's read missed, and a page's ids once a view's did.
fn attempt(
    snapshot: &Snapshot,
    query: &Query,
    request: &SearchRequest,
    exec: &Execution,
    hints: bool,
) -> Result<Vec<HitKey>, ReadError> {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    let statistics = c.search_statistics(&memtable);
    let mut plan = SearchPlan::new(query, c.schema(), &statistics).map_err(plan_error)?;
    if !hints {
        plan = SearchPlan::new(query, c.schema(), &statistics).map_err(plan_error)?;
    }
    c.views(&memtable)?
        .search_with(&plan, request, exec)
        .map(|found| found.hits.iter().map(hit_key).collect())
        .map_err(request_error)
}

/// What `f` returned and the FST checks it ran on this thread (0 without the `test-hooks` feature, which has no
/// counter: two runs then compare equal, and the tests of exact counts are not compiled).
fn counting<T>(f: impl FnOnce() -> T) -> (T, u64) {
    #[cfg(feature = "test-hooks")]
    {
        persia_engine::search::test_hooks::reset();
        let out = f();
        (
            out,
            persia_engine::search::test_hooks::snapshot().fst_checks,
        )
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        (f(), 0)
    }
}

/// Where in the file the error says the damage is: a block's or a failed read's absolute offset.
fn error_offset(e: &ReadError) -> Option<u64> {
    match e {
        ReadError::Block {
            source:
                persia_format::Error::CorruptBlock { offset, .. }
                | persia_format::Error::Corrupt { offset, .. },
            ..
        }
        | ReadError::Io { offset, .. }
        | ReadError::Corrupt { offset, .. } => Some(*offset),
        _ => None,
    }
}

fn phrase(a: &str, b: &str) -> Query {
    Query::Phrase(PhraseQuery {
        field: fields().body,
        terms: vec![
            PhraseTerm {
                term: a.into(),
                position: 0,
            },
            PhraseTerm {
                term: b.into(),
                position: 1,
            },
        ],
    })
}

fn all_of(terms: &[&str]) -> Query {
    Query::Bool(BoolQuery {
        must: terms.iter().map(|t| body_term(t)).collect(),
        ..BoolQuery::default()
    })
}

fn any_of(terms: &[&str]) -> Query {
    Query::Bool(BoolQuery {
        should: terms.iter().map(|t| body_term(t)).collect(),
        ..BoolQuery::default()
    })
}

fn by_score(limit: usize, projection: Projection) -> SearchRequest {
    SearchRequest {
        limit,
        projection,
        ..SearchRequest::default()
    }
}

// ---- Invariant 1: a term's lookup ----

/// The unhinted lookup of `term` in `field`: each segment in turn, its `TermDict` then the term's record, as the
/// statistics read them before ROADMAP 15.2.49. The `df`, or the first error.
fn lookup_walk(snapshot: &Snapshot, field: FieldId, term: &[u8]) -> Result<u64, ReadError> {
    let mut df = 0;
    for segment in snapshot.collection("a").unwrap().segments() {
        if let Some(info) = segment.terms(field)?.get(term)? {
            df += u64::from(info.df());
        }
    }
    Ok(df)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Damage {
    /// The `TermInfo` block holding the record of `w77` in this segment's `body`.
    Record(usize),
    /// This segment's `TermDict` of `body`, behind a valid CRC: its first use is a corruption.
    Dict(usize),
}

/// What happened to a database before the lookup under test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Before {
    /// Nothing: no FST is checked.
    Opened,
    /// The `TermDict` of `body` of the first `n` segments was checked (by a use of it that reads no block).
    Checked(usize),
    /// `n` searches of another term ran: every `TermDict` is checked. After one, the snapshot was told that a search
    /// read from the file, and the next plan hears of it; after three it was not (the third read nothing).
    Searched(usize),
}

impl Before {
    /// Whether the state can be reached with `damage`: the FSTs it checks are sound.
    fn fits(self, damage: &[Damage]) -> bool {
        let first_dict = damage
            .iter()
            .filter_map(|d| match d {
                Damage::Dict(s) => Some(*s),
                Damage::Record(_) => None,
            })
            .min();
        match self {
            Self::Opened => true,
            Self::Checked(n) => first_dict.is_none_or(|s| n <= s),
            Self::Searched(_) => first_dict.is_none(),
        }
    }

    fn apply(self, snapshot: &Snapshot) {
        let body = fields().body;
        match self {
            Self::Opened => {}
            Self::Checked(n) => {
                for segment in &snapshot.collection("a").unwrap().segments()[..n] {
                    segment.terms(body).unwrap();
                }
            }
            Self::Searched(n) => {
                for _ in 0..n {
                    let found = attempt(
                        snapshot,
                        &body_term("common"),
                        &by_score(10, Projection::None),
                        &current(),
                        true,
                    );
                    assert_eq!(found.unwrap().len(), 10);
                }
            }
        }
    }

    /// The segments whose `TermDict` of `body` is checked once the state is reached (of three).
    fn checked(self) -> usize {
        match self {
            Self::Opened => 0,
            Self::Checked(n) => n,
            Self::Searched(_) => 3,
        }
    }
}

/// Invariant 1, for every combination of damage and state: the plan of a term reports what the unhinted walk
/// reports, checks the FSTs it checks, reads what it reads, and asks only where an FST was checked before it.
#[test]
fn a_lookup_reports_the_first_segments_error_and_checks_no_fst_early() {
    use Damage::{Dict, Record};
    let healthy = built(3, DOCS);
    let at = layout(&healthy);
    let body = fields().body;
    // The block(s) of each segment's `TermInfo` the record of `w77` is read from.
    let record_blocks: Vec<Range<u64>> = (0..3)
        .map(|s| {
            let (db, probe) = open_read_only(&healthy);
            let snapshot = db.snapshot();
            let segment = &snapshot.collection("a").unwrap().segments()[s];
            assert!(segment.terms(body).unwrap().get(b"w77").unwrap().is_some());
            let (reads, _) = split(&probe.take());
            assert!(!reads.is_empty(), "the lookup read nothing");
            for r in &reads {
                assert_eq!(at.locate(r), Some((s, SectionKind::TermInfo, body.get())));
            }
            reads[0].clone()
        })
        .collect();
    let damages: [&[Damage]; 14] = [
        &[],
        &[Record(0)],
        &[Record(1)],
        &[Record(2)],
        &[Dict(2)],
        &[Record(0), Dict(2)],
        &[Record(1), Dict(2)],
        &[Record(2), Dict(2)],
        &[Record(0), Record(1)],
        &[Record(0), Record(1), Dict(2)],
        &[Dict(1), Record(0)],
        &[Dict(1), Record(2)],
        &[Dict(0), Record(0)],
        &[Dict(1), Dict(2)],
    ];
    let states = [
        Before::Opened,
        Before::Checked(1),
        Before::Checked(2),
        Before::Checked(3),
        Before::Searched(1),
        Before::Searched(3),
    ];
    let mut failed_in = BTreeSet::new();
    let mut asked_ahead = 0;
    for damage in damages {
        let file = copy_of(&healthy);
        for d in damage {
            match d {
                Record(s) => flip(&file, &record_blocks[*s]),
                Dict(s) => damage_fst(&file, &at.section(*s, SectionKind::TermDict, body.get())),
            }
        }
        for before in states.into_iter().filter(|b| b.fits(damage)) {
            let what = format!("{damage:?}, {before:?}");
            // Without hints: the segments' own accessors, on a handle in the same state.
            let (reference, reference_probe) = open_read_only(&file);
            before.apply(&reference.snapshot());
            reference_probe.take();
            let (expected, expected_checks) =
                counting(|| lookup_walk(&reference.snapshot(), body, b"w77"));
            let (expected_reads, none) = split(&reference_probe.take());
            assert!(none.is_empty(), "{what}: the accessors asked for {none:?}");
            // The first damage in segment order is what the walk meets.
            let first = damage.iter().map(|d| match d {
                Record(s) => (*s, 1),
                Dict(s) => (*s, 0),
            });
            match (&expected, first.min()) {
                (Ok(df), None) => assert_eq!(*df, 12, "{what}"),
                (Err(e), Some((s, 0))) => assert!(
                    matches!(
                        e,
                        ReadError::Section {
                            kind: SectionKind::TermDict,
                            ..
                        }
                    ) && e.is_corruption(),
                    "{what}: segment {s}'s TermDict, not {e:?}"
                ),
                (Err(e), Some((s, _))) => {
                    assert!(e.is_corruption(), "{what}: {e:?}");
                    assert!(
                        record_blocks[s].contains(&error_offset(e).unwrap()),
                        "{what}: segment {s}'s record block, not {e:?}"
                    );
                    failed_in.insert(s);
                }
                other => panic!("{what}: the walk gave {other:?}"),
            }

            for read_only in [false, true] {
                let what = format!("{what}, read_only {read_only}");
                let (snapshot, probe) = if read_only {
                    let (db, probe) = open_read_only(&file);
                    (db.snapshot(), probe)
                } else {
                    let (db, probe) = open(&file);
                    (db.snapshot(), probe)
                };
                before.apply(&snapshot);
                probe.take();
                let c = snapshot.collection("a").unwrap();
                let memtable = c.memtable();
                let statistics = c.search_statistics(&memtable);
                let (planned, checks) = counting(|| {
                    SearchPlan::new(&body_term("w77"), c.schema(), &statistics)
                        .map(drop)
                        .map_err(plan_error)
                });
                assert_eq!(planned.as_ref().err(), expected.as_ref().err(), "{what}");
                assert_eq!(checks, expected_checks, "{what}: FST checks");
                let events = probe.take();
                let (reads, hints) = split(&events);
                assert_eq!(reads, expected_reads, "{what}: the reads and their order");
                for hint in &hints {
                    let Some((segment, SectionKind::TermInfo, field)) = at.locate(hint) else {
                        panic!("{what}: asked for {hint:?}, which is no TermInfo range");
                    };
                    assert_eq!(field, body.get(), "{what}");
                    assert!(
                        segment < before.checked(),
                        "{what}: asked segment {segment} for a record before its FST was checked"
                    );
                    // The first segment is asked only when a search of the snapshot told of a miss since the plan
                    // before: the open, the FST checks and a search that read nothing tell none.
                    assert!(
                        segment > 0 || before == Before::Searched(1),
                        "{what}: asked the first segment for a record, though no search told of a miss"
                    );
                }
                asked_ahead += hints.len();
                // Planned again on the same handle, where the lookup that failed left its FSTs checked (or found
                // damaged): the same error, with no check left to run before it.
                if let Err(e) = &expected {
                    let (again, checks) = counting(|| {
                        SearchPlan::new(&body_term("w77"), c.schema(), &statistics)
                            .map(drop)
                            .map_err(plan_error)
                    });
                    assert_eq!(again.as_ref().err(), Some(e), "{what}, planned again");
                    assert_eq!(checks, 0, "{what}, planned again: FST checks");
                }
                if damage.is_empty() {
                    // The hints were given where the gate says (rule: `SegmentStatistics::lookup`). Told of a
                    // search's miss since the plan before (one search ran, and read from the file): every segment's
                    // record before the first read. Not told (no search yet, whatever the open and the FST checks
                    // read; or a third search that read nothing): the first segment is read with no hint, and the
                    // later ones whose FST is checked are asked once that read missed.
                    let first_is_read = matches!(events[0], Event::Read(_));
                    match before {
                        Before::Searched(1) => {
                            assert_eq!(hints.len(), 3, "{what}: {events:?}");
                            assert!(
                                events[..3].iter().all(|e| matches!(e, Event::Advise(_))),
                                "{what}: {events:?}"
                            );
                        }
                        Before::Opened => assert!(hints.is_empty(), "{what}: {events:?}"),
                        Before::Checked(n) => {
                            assert!(first_is_read, "{what}: {events:?}");
                            assert_eq!(hints.len(), n - 1, "{what}: {events:?}");
                        }
                        Before::Searched(_) => {
                            assert!(first_is_read, "{what}: {events:?}");
                            assert_eq!(hints.len(), 2, "{what}: {events:?}");
                        }
                    }
                    // And the search answers.
                    let found = attempt(
                        &snapshot,
                        &body_term("w77"),
                        &by_score(100, Projection::None),
                        &current(),
                        true,
                    );
                    assert_eq!(found.unwrap().len(), 12, "{what}");
                }
            }
        }
    }
    assert_eq!(failed_in, BTreeSet::from([0, 1, 2]));
    assert!(asked_ahead > 50, "{asked_ahead} records asked for in all");
}

// ---- Invariant 2: a page of ids ----

/// The blocks of segment `segment`'s `IdList` that hold the record end(s) `id_of(docid)` reads, and the block that
/// holds the first byte of the id (SPEC §5.3.6: one `u64` end per document, then the ids' bytes; here every id is 7
/// bytes long).
fn id_blocks_of(at: &Layout, bytes: &[u8], segment: usize, docid: u32) -> (Range<u64>, Range<u64>) {
    let ids = (SectionKind::IdList, SEGMENT_FIELD);
    let end_at = u64::from(docid) * 8;
    let header = DOCS as u64 * 8;
    (
        at.block_at(bytes, segment, ids, end_at),
        at.block_at(bytes, segment, ids, header + 7 * u64::from(docid)),
    )
}

/// Invariant 2: two hits of a page with damaged `IdList` blocks, one block each, in every arrangement (the earlier
/// hit's id bytes and the later hit's record ends, the reverse, and the later hit's alone). The hints read the
/// record ends of every hit before the page reads its first id; the page reports its earliest hit's error.
#[test]
fn a_page_reports_its_earliest_hits_error_whatever_the_hints_met() {
    let healthy = built(2, DOCS);
    let at = layout(&healthy);
    let bytes = healthy.bytes();
    let request = ids_by_n(8);
    let page: Vec<(usize, u32)> = {
        let (db, _) = open(&healthy);
        attempt(
            &db.snapshot(),
            &body_term("common"),
            &request,
            &current(),
            true,
        )
        .unwrap()
        .iter()
        .map(|h| match h.location {
            Located::Segment { index, docid } => (index, docid),
            Located::Memtable(_) => panic!("no memtable here"),
        })
        .collect()
    };
    assert_eq!(page.len(), 8);
    // The page takes its hits from both segments in turn, from distant blocks.
    assert_eq!(page.iter().map(|h| h.0).collect::<BTreeSet<_>>().len(), 2);
    assert!(page.iter().map(|h| h.1 / 64).collect::<BTreeSet<_>>().len() >= 4);
    let blocks: Vec<_> = page
        .iter()
        .map(|&(segment, docid)| id_blocks_of(&at, &bytes, segment, docid))
        .collect();

    let (mut ran, mut earlier_won, mut hint_met_it) = (0, 0, 0);
    for a in 0..page.len() {
        for b in a + 1..page.len() {
            let (a_ends, a_id) = blocks[a].clone();
            let (b_ends, b_id) = blocks[b].clone();
            let arrangements = [
                vec![a_id.clone(), b_ends.clone()],
                vec![a_ends, b_id.clone()],
                vec![b_ends.clone()],
                vec![b_id],
            ];
            for (i, damaged) in arrangements.iter().enumerate() {
                let what = format!("hits {a} and {b}, arrangement {i}");
                let file = copy_of(&healthy);
                for block in damaged {
                    flip(&file, block);
                }
                // A block the open itself checks (the one holding the last record end) fails the open: not a page.
                if ReadOnlyDatabase::open_on(file.clone(), &registry()).is_err() {
                    continue;
                }
                ran += 1;
                // Without hints: the hits' ids and blob references, read in page order.
                let expected = {
                    let (db, _) = open_read_only(&file);
                    let snapshot = db.snapshot();
                    let segments = snapshot.collection("a").unwrap().segments();
                    page.iter()
                        .enumerate()
                        .find_map(|(i, &(segment, docid))| {
                            let segment = &segments[segment];
                            segment
                                .id_of(docid)
                                .and_then(|_| segment.blob_ref(docid))
                                .err()
                                .map(|e| (i, e))
                        })
                        .unwrap_or_else(|| panic!("{what}: no hit of the page fails"))
                };
                assert!(expected.1.is_corruption(), "{what}: {:?}", expected.1);
                assert!(expected.0 <= b, "{what}: hit {} fails first", expected.0);

                for threads in [Threads::Current, Threads::Pool(pool())] {
                    let (db, probe) = open(&file);
                    let got = attempt(
                        &db.snapshot(),
                        &body_term("common"),
                        &request,
                        &exec(threads),
                        true,
                    );
                    assert_eq!(got.as_ref().err(), Some(&expected.1), "{what}");
                    let (reads, hints) = split(&probe.take());
                    assert!(
                        hints
                            .iter()
                            .any(|h| at.locate(h).is_some_and(|l| l.1 == SectionKind::IdList)),
                        "{what}: the page's ids were not asked for"
                    );
                    if i == 0 && expected.0 == a {
                        earlier_won += 1;
                        // The hint read the later hit's damaged record ends, which the page never reached, and
                        // said nothing.
                        let page_needs_it = blocks[..=a].iter().any(|(ends, _)| *ends == b_ends);
                        if !page_needs_it {
                            assert!(reads.contains(&b_ends), "{what}: {b_ends:?} not read");
                            hint_met_it += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(ran >= 80, "{ran} arrangements ran");
    assert!(
        earlier_won >= 20 && hint_met_it >= 10,
        "{earlier_won} {hint_met_it}"
    );
}

// ---- Invariant 3: a damaged list ----

/// The first block of each of `term`'s lists in segment `segment`, as the matcher's first reads find them: what
/// reading the first posting, its frequency and its positions reads from the file.
fn first_list_blocks(
    file: &SimFile,
    at: &Layout,
    segment: usize,
    term: &[u8],
) -> Vec<(SectionKind, Range<u64>)> {
    let (db, probe) = open_read_only(file);
    let snapshot = db.snapshot();
    let segment = &snapshot.collection("a").unwrap().segments()[segment];
    let mut terms = segment.terms(fields().body).unwrap();
    let info = terms.get(term).unwrap().unwrap();
    probe.take();
    let mut postings = terms.postings(&info).unwrap();
    assert!(postings.next().unwrap().is_some());
    postings.freq().unwrap();
    postings.positions().unwrap();
    let (reads, _) = split(&probe.take());
    let mut blocks: Vec<(SectionKind, Range<u64>)> = Vec::new();
    for read in reads {
        let (_, kind, _) = at.locate(&read).unwrap();
        if !blocks.iter().any(|(k, _)| *k == kind) {
            blocks.push((kind, read));
        }
    }
    blocks
}

/// Invariant 3: every first block of a list a plan asks for, damaged in each segment in turn, and pairs of them in
/// different segments: the search with hints returns what the search whose plan asks for nothing returns.
#[test]
fn a_damaged_list_block_is_reported_as_without_hints() {
    let healthy = built(3, DOCS);
    let at = layout(&healthy);
    let bytes = healthy.bytes();
    let body = fields().body.get();
    // (the section, the segment, the block)
    let mut targets: Vec<(SectionKind, usize, Range<u64>)> = Vec::new();
    for segment in 0..3 {
        for term in [&b"common"[..], b"w77"] {
            for (kind, block) in first_list_blocks(&healthy, &at, segment, term) {
                if !targets.iter().any(|(_, _, b)| *b == block) {
                    targets.push((kind, segment, block));
                }
            }
        }
        for kind in [SectionKind::Skip, SectionKind::Norms] {
            targets.push((kind, segment, at.block(&bytes, segment, (kind, body), 0)));
        }
    }
    let kinds: BTreeSet<String> = targets.iter().map(|t| format!("{:?}", t.0)).collect();
    assert_eq!(
        kinds,
        ["Freqs", "Norms", "Positions", "Postings", "Skip"]
            .map(String::from)
            .into()
    );
    let find = |kind: SectionKind, segment: usize| {
        targets
            .iter()
            .find(|t| t.0 == kind && t.1 == segment)
            .unwrap()
            .clone()
    };
    let mut cases: Vec<Vec<(SectionKind, usize, Range<u64>)>> =
        targets.iter().map(|t| vec![t.clone()]).collect();
    // Two segments damaged, the later one in a list the views read first: the earlier segment's error is the one.
    for (first, second) in [
        (SectionKind::Freqs, SectionKind::Postings),
        (SectionKind::Norms, SectionKind::Skip),
        (SectionKind::Positions, SectionKind::Postings),
        (SectionKind::Postings, SectionKind::Norms),
    ] {
        cases.push(vec![find(first, 0), find(second, 1)]);
        cases.push(vec![find(first, 1), find(second, 2)]);
    }
    let searches = [
        (
            "a word",
            body_term("common"),
            by_score(10, Projection::None),
        ),
        (
            "a short list",
            body_term("w77"),
            by_score(10, Projection::All),
        ),
        (
            "a conjunction",
            all_of(&["common", "w77"]),
            by_score(10, Projection::None),
        ),
        (
            "a disjunction",
            any_of(&["common", "w77"]),
            by_score(10, Projection::None),
        ),
        (
            "a phrase",
            phrase("common", "w77"),
            by_score(10, Projection::None),
        ),
        ("a sorted page", body_term("common"), ids_by_n(10)),
    ];
    let (mut errors, mut answers) = (0, 0);
    let mut failed: BTreeSet<(String, usize)> = BTreeSet::new();
    for damage in &cases {
        let file = copy_of(&healthy);
        for (_, _, block) in damage {
            flip(&file, block);
        }
        for (name, query, request) in &searches {
            // With the default pruning a view never reads a list that an earlier view's threshold rules out, so
            // which damaged block a search meets depends on the order its views run in: compared on the calling
            // thread alone. Exhaustive, every view reads its lists whatever the others found, and the first view
            // in order that fails is the search's error on a pool too.
            for pruning in [Pruning::default(), Pruning::Exhaustive] {
                let what = format!(
                    "{name}, {pruning:?}, damage {:?}",
                    damage.iter().map(|d| (d.0, d.1)).collect::<Vec<_>>()
                );
                let on = |threads: Threads| Execution::new(pruning).threads(threads);
                // The plan asks for no list.
                let expected = {
                    let (db, probe) = open(&file);
                    let out = attempt(&db.snapshot(), query, request, &on(Threads::Current), false);
                    let (_, hints) = split(&probe.take());
                    for hint in &hints {
                        let kind = at.locate(hint).unwrap().1;
                        assert!(
                            matches!(kind, SectionKind::TermInfo | SectionKind::IdList),
                            "{what}: the reference asked for a {kind:?} range"
                        );
                    }
                    out
                };
                match &expected {
                    Ok(_) => answers += 1,
                    Err(e) => {
                        errors += 1;
                        assert!(e.is_corruption(), "{what}: {e:?}");
                        // It names a damaged block, of the first damaged segment the views reach.
                        let offset = error_offset(e).unwrap_or_else(|| panic!("{what}: {e:?}"));
                        let (kind, segment, _) = damage
                            .iter()
                            .find(|d| d.2.contains(&offset))
                            .unwrap_or_else(|| panic!("{what}: {e:?} names no damaged block"));
                        failed.insert((format!("{kind:?}"), *segment));
                    }
                }
                let mut runs = vec![Threads::Current];
                if pruning == Pruning::Exhaustive {
                    runs.push(Threads::Pool(pool()));
                }
                for threads in runs {
                    let (db, probe) = open(&file);
                    let got = attempt(&db.snapshot(), query, request, &on(threads.clone()), true);
                    assert_eq!(got, expected, "{what}, {threads:?}");
                    // The plan did ask for lists.
                    let (_, hints) = split(&probe.take());
                    assert!(
                        hints.iter().any(|h| matches!(
                            at.locate(h).unwrap().1,
                            SectionKind::Postings | SectionKind::Skip
                        )),
                        "{what}, {threads:?}: no list was asked for"
                    );
                }
            }
        }
    }
    assert!(
        errors >= 60 && answers >= 20,
        "{errors} errors, {answers} answers"
    );
    // Every kind of list failed a search in every segment.
    for kind in &kinds {
        for segment in 0..3 {
            assert!(
                failed.contains(&(kind.clone(), segment)),
                "no search failed on {kind} of segment {segment}: {failed:?}"
            );
        }
    }
}

// ---- Invariant 4: the open ----

/// A segment's bytes at their place in the file, read by ranges through a source that takes no hint (the trait's
/// default).
#[derive(Debug)]
struct NoHint(ByteSource);

impl SegmentRanges for NoHint {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn base_offset(&self) -> u64 {
        self.0.base_offset()
    }

    fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
        let base = self.0.base_offset();
        self.0
            .slice(base + range.start..base + range.end)
            .map_err(ReadError::Format)
    }

    fn read_whole(&self) -> Result<ByteSource, ReadError> {
        Ok(self.0.clone())
    }
}

/// Invariant 4: one bit flipped at a time through a segment of a database (every 23rd byte, every byte with the
/// `slow` feature, and the last 48 bytes of every section: the block tables' trailers and the raw sections' CRCs).
/// The database's open, which asks for the segment's ranges ahead, fails with the error of the segment's own open
/// through a source that takes no hint, or opens when that one opens; and what it asked for stays inside the file's
/// frames.
#[test]
fn a_damaged_segment_fails_the_open_as_without_hints() {
    let healthy = built(3, 200);
    let at = layout(&healthy);
    let bytes = healthy.bytes();
    let end = bytes.len() as u64;
    let segment = &at.0[1];
    let stride = if cfg!(feature = "slow") { 1 } else { 23 };
    let mut positions: BTreeSet<u64> = segment.payload.clone().step_by(stride).collect();
    for section in &segment.sections {
        let section_end = segment.payload.start + section.offset + section.len;
        positions.extend(section_end.saturating_sub(48).max(segment.payload.start)..section_end);
    }
    positions.extend(segment.payload.end - 64..segment.payload.end);
    let (mut failed, mut opened) = (0, 0);
    let mut kinds = std::collections::HashSet::new();
    for position in positions {
        let file = copy_of(&healthy);
        flip(&file, &(position..position + 1));
        let what = format!(
            "byte {position} ({:?})",
            at.locate(&(position..position + 1))
        );
        let payload = &file.bytes()[segment.payload.start as usize..segment.payload.end as usize];
        let expected = Segment::open_ranged(
            Arc::new(NoHint(ByteSource::with_base_offset(
                payload.to_vec().into(),
                segment.payload.start,
            ))),
            &schema(),
            Arc::new(BlockCache::new(1 << 20)),
        )
        .err();
        let probe = Probe::new(file.clone());
        let read_write = Database::open_on(probe.clone(), options(512, None)).map(drop);
        let (_, hints) = split(&probe.take());
        for hint in &hints {
            assert!(
                hint.start < hint.end && hint.start >= 12_288 && hint.end <= end,
                "{what}: asked for {hint:?} of {end} bytes"
            );
        }
        let read_only = ReadOnlyDatabase::open_on(file.clone(), &registry()).map(drop);
        for (how, result) in [("read-write", read_write), ("read-only", read_only)] {
            match (&expected, result) {
                (None, Ok(())) => {}
                (Some(e), Err(DatabaseError::OpenSegment { source, .. })) => {
                    assert_eq!(&source, e, "{what}, {how}");
                    assert!(e.is_corruption(), "{what}: {e:?}");
                }
                (e, other) => panic!("{what}, {how}: {other:?}, without hints {e:?}"),
            }
        }
        if let Some(e) = &expected {
            failed += 1;
            kinds.insert(std::mem::discriminant(e));
        } else {
            opened += 1;
        }
    }
    // The footer, the block tables and the raw sections fail the open; the blocks it does not read do not.
    assert!(
        failed >= 200 && opened >= 100,
        "{failed} failed, {opened} opened"
    );
    assert!(kinds.len() >= 2, "one kind of error only");
}

// ---- Invariant 5: no read and no check of the hints' own ----

/// The reads, the hints, the block-cache misses and the FST checks of `query` on a fresh read-write open of `file`.
struct Cold {
    out: Result<Vec<HitKey>, ReadError>,
    reads: Vec<Range<u64>>,
    hints: Vec<Range<u64>>,
    misses: u64,
    fst_checks: u64,
}

fn cold(file: &SimFile, query: &Query, request: &SearchRequest, hints: bool) -> Cold {
    let (db, probe) = open(file);
    let snapshot = db.snapshot();
    let misses = db.block_cache_stats().misses;
    let (out, fst_checks) = counting(|| attempt(&snapshot, query, request, &current(), hints));
    let (reads, hints) = split(&probe.take());
    Cold {
        out,
        reads,
        hints,
        misses: db.block_cache_stats().misses - misses,
        fst_checks,
    }
}

/// What `query` returns, and its block-cache misses, on a database that has just written the segments of
/// `built(3, DOCS)`: they are in its memory, where no hint is possible, and its block cache holds what a fresh open's
/// holds (the record blocks each segment's open checked). Its FSTs were checked when it published them.
fn cold_in_memory(query: &Query, request: &SearchRequest) -> (Result<Vec<HitKey>, ReadError>, u64) {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options(512, None)).unwrap();
    db.create_collection(schema()).unwrap();
    fill(&mut db, 3, DOCS);
    let cached = db.block_cache_stats();
    assert_eq!(
        (cached.blocks, cached.misses),
        {
            let reopened = open(&copy_of(&file)).0.block_cache_stats();
            (reopened.blocks, reopened.misses)
        },
        "the writer's cache is not a fresh open's"
    );
    file.record_advice();
    let out = attempt(&db.snapshot(), query, request, &current(), true);
    assert!(file.take_advised().is_empty(), "segments in memory asked");
    (out, db.block_cache_stats().misses - cached.misses)
}

fn list_hints(at: &Layout, hints: &[Range<u64>]) -> usize {
    hints
        .iter()
        .filter(|h| {
            matches!(
                at.locate(h).unwrap().1,
                SectionKind::Skip
                    | SectionKind::Postings
                    | SectionKind::Freqs
                    | SectionKind::Positions
                    | SectionKind::Norms
            )
        })
        .count()
}

/// Invariant 5, for the reads: a cold search with hints against the same search whose plan asks for nothing, and,
/// for a page of ids, against what `id_of` and `blob_ref` read for its hits.
#[test]
fn a_cold_search_with_hints_reads_what_it_reads_without() {
    let file = built(3, DOCS);
    let at = layout(&file);
    let searches = [
        ("a word", body_term("common")),
        ("a short list", body_term("w77")),
        ("a conjunction", all_of(&["common", "w77"])),
        ("a disjunction", any_of(&["common", "w77", "w3"])),
        ("a phrase", phrase("common", "w77")),
        (
            "an exclusion",
            Query::Bool(BoolQuery {
                must: vec![body_term("common")],
                must_not: vec![body_term("w77")],
                ..BoolQuery::default()
            }),
        ),
        (
            "two fields",
            Query::Bool(BoolQuery {
                should: vec![
                    body_term("w77"),
                    Query::Term(TermQuery {
                        field: fields().title,
                        term: "t3".into(),
                    }),
                ],
                ..BoolQuery::default()
            }),
        ),
    ];
    let page_sections = [
        SectionKind::DocStore,
        SectionKind::IdList,
        SectionKind::BlobRefs,
    ];
    let in_page = |r: &Range<u64>| page_sections.contains(&at.locate(r).unwrap().1);
    for (name, query) in &searches {
        for sorted in [false, true] {
            let request = |projection: Projection| SearchRequest {
                projection,
                ..if sorted {
                    ids_by_n(10)
                } else {
                    by_score(10, Projection::All)
                }
            };
            let what = format!("{name}, sorted {sorted}");
            let fields_checked = if *name == "two fields" { 6 } else { 3 };

            // The page reads documents: no hint is given for it, so the hints are the plan's alone.
            let with = cold(&file, query, &request(Projection::All), true);
            let without = cold(&file, query, &request(Projection::All), false);
            assert_eq!(
                list_hints(&at, &without.hints),
                0,
                "{what}: the reference asked for lists"
            );
            assert!(
                list_hints(&at, &with.hints) >= 3,
                "{what}: {:?}",
                with.hints
            );
            assert_eq!(with.out, without.out, "{what}");
            assert!(!with.out.as_ref().unwrap().is_empty(), "{what}");
            assert_eq!(
                with.reads, without.reads,
                "{what}: the reads and their order"
            );
            assert_eq!(with.misses, without.misses, "{what}: block-cache misses");
            let in_memory = cold_in_memory(query, &request(Projection::All));
            assert_eq!(in_memory.0, with.out, "{what}");
            assert_eq!(
                with.misses, in_memory.1,
                "{what}: misses, against segments in memory"
            );
            assert_eq!(with.fst_checks, without.fst_checks, "{what}: FST checks");
            if cfg!(feature = "test-hooks") {
                assert_eq!(
                    with.fst_checks, fields_checked,
                    "{what}: one per TermDict searched"
                );
            }

            // The page reads ids: the hints read the hits' record ends before the page does. The same blocks,
            // each once.
            let ids = cold(&file, query, &request(Projection::None), true);
            let hits = ids.out.as_ref().unwrap();
            assert_eq!(
                hits.iter().map(|h| (&h.id, h.score)).collect::<Vec<_>>(),
                with.out
                    .as_ref()
                    .unwrap()
                    .iter()
                    .map(|h| (&h.id, h.score))
                    .collect::<Vec<_>>(),
                "{what}"
            );
            assert!(
                ids.hints
                    .iter()
                    .any(|h| at.locate(h).unwrap().1 == SectionKind::IdList),
                "{what}: the page's ids were not asked for"
            );
            let searching: Vec<_> = ids.reads.iter().filter(|r| !in_page(r)).cloned().collect();
            let reference: Vec<_> = without
                .reads
                .iter()
                .filter(|r| !in_page(r))
                .cloned()
                .collect();
            assert_eq!(
                searching, reference,
                "{what}: the search's reads and their order"
            );
            let page: Vec<_> = ids.reads.iter().filter(|r| in_page(r)).cloned().collect();
            let page_set: BTreeSet<(u64, u64)> = page.iter().map(|r| (r.start, r.end)).collect();
            assert_eq!(
                page_set.len(),
                page.len(),
                "{what}: a block read twice: {page:?}"
            );
            let expected: BTreeSet<(u64, u64)> = {
                let (db, probe) = open(&file);
                let snapshot = db.snapshot();
                let segments = snapshot.collection("a").unwrap().segments();
                for hit in hits {
                    let Located::Segment { index, docid } = hit.location else {
                        panic!("no memtable here");
                    };
                    assert_eq!(segments[index].id_of(docid).unwrap(), hit.id);
                    assert_eq!(segments[index].blob_ref(docid).unwrap(), None);
                }
                split(&probe.take())
                    .0
                    .iter()
                    .map(|r| (r.start, r.end))
                    .collect()
            };
            assert_eq!(page_set, expected, "{what}: the page's blocks");
            assert_eq!(ids.fst_checks, with.fst_checks, "{what}: FST checks");
            // As many blocks decoded as the search and those accessors decode, and as the same search decodes
            // where no hint is possible.
            assert_eq!(
                ids.misses,
                (searching.len() + page.len()) as u64,
                "{what}: one miss per block read"
            );
            let in_memory = cold_in_memory(query, &request(Projection::None));
            assert_eq!(in_memory.0.as_ref(), Ok(hits), "{what}");
            assert_eq!(
                ids.misses, in_memory.1,
                "{what}: misses, against segments in memory"
            );
        }
    }
}

/// Invariant 5, for the checks (the rules of `tests/fst_checks_counted.rs`, with hints active): an open checks no
/// FST; a field's first search checks its `TermDict` once per segment and no other field's; a second field searched
/// right after a search that told its snapshot of a miss (so its terms' records would be asked for in every segment
/// before the first is read, were their FSTs checked) is checked segment by segment as the lookup reaches each, never
/// ahead: a lookup that stops at the first segment has checked that one alone.
#[cfg(feature = "test-hooks")]
#[test]
fn hints_run_no_fst_check() {
    let healthy = built(3, DOCS);
    let f = fields();
    let title = |t: &str| {
        Query::Term(TermQuery {
            field: f.title,
            term: t.into(),
        })
    };
    let request = by_score(10, Projection::None);
    let search = |snapshot: &Snapshot, query: &Query| {
        counting(|| attempt(snapshot, query, &request, &current(), true))
    };

    let (opened, checks) = counting(|| open(&healthy));
    assert_eq!(checks, 0, "the open");
    let (db, probe) = opened;
    let snapshot = db.snapshot();
    assert_eq!(
        search(&snapshot, &body_term("common")).1,
        3,
        "body, first search"
    );
    // Cold blocks, checked FSTs: hints are given, and nothing is checked.
    probe.take();
    assert_eq!(
        search(&snapshot, &body_term("w77")).1,
        0,
        "body, another term"
    );
    let (_, hints) = split(&probe.take());
    assert!(!hints.is_empty(), "the second search asked for nothing");
    // The title's FSTs are unchecked, and the search before told the snapshot that it read from the file.
    probe.take();
    let (found, checks) = search(&snapshot, &title("t3"));
    assert_eq!(found.unwrap().len(), 10);
    assert_eq!(checks, 3, "title, first search");
    let events = probe.take();
    // No record of the title was asked for before the lookup read the first: no FST was checked yet.
    let first_read = events
        .iter()
        .position(|e| matches!(e, Event::Read(_)))
        .unwrap();
    assert!(
        first_read == 0,
        "asked for {:?} before any title FST was checked",
        split(&events[..first_read]).1
    );
    assert_eq!(search(&snapshot, &title("t5")).1, 0, "title, another term");
    assert_eq!(search(&snapshot, &body_term("u5")).1, 0, "body again");

    // The title's record block of `t3` in segment 0 damaged: its lookup stops there. Told of a miss and with three
    // unchecked title FSTs, exactly one is checked: segment 0's, by the lookup. The later segments' are not.
    let record = {
        let (db, probe) = open_read_only(&healthy);
        let snapshot = db.snapshot();
        let segment = &snapshot.collection("a").unwrap().segments()[0];
        assert!(
            segment
                .terms(f.title)
                .unwrap()
                .get(b"t3")
                .unwrap()
                .is_some()
        );
        split(&probe.take()).0[0].clone()
    };
    let file = copy_of(&healthy);
    flip(&file, &record);
    for read_only in [false, true] {
        let snapshot = if read_only {
            open_read_only(&file).0.snapshot()
        } else {
            open(&file).0.snapshot()
        };
        assert_eq!(search(&snapshot, &body_term("common")).1, 3);
        let (found, checks) = search(&snapshot, &title("t3"));
        let e = found.unwrap_err();
        assert!(
            e.is_corruption() && record.contains(&error_offset(&e).unwrap()),
            "{e:?}"
        );
        assert_eq!(
            checks, 1,
            "read_only {read_only}: segment 0's title FST alone"
        );
        // The other segments' are checked when a lookup does reach them: by their own accessor here.
        let segments = snapshot.collection("a").unwrap().segments();
        assert_eq!(counting(|| segments[0].terms(f.title).map(drop)).1, 0);
        assert_eq!(counting(|| segments[1].terms(f.title).map(drop)).1, 1);
        assert_eq!(counting(|| segments[2].terms(f.title).map(drop)).1, 1);
    }
}

// ---- Invariant 6: I/O errors ----

/// The `IdList` block the open of `segment` reads and keeps in the block cache: the one that holds the last record
/// end (SPEC §8.7.1). Unreadable after the open, no read notices.
fn kept_by_open(at: &Layout, bytes: &[u8], segment: usize) -> Range<u64> {
    at.block_at(
        bytes,
        segment,
        (SectionKind::IdList, SEGMENT_FIELD),
        (DOCS as u64 - 1) * 8,
    )
}

fn is_io(e: &ReadError, block: &Range<u64>) -> bool {
    matches!(e, ReadError::Io { offset, len, .. } if *offset == block.start && offset + len == block.end)
        && !e.is_corruption()
}

/// The hits of a page of ids by `n` over `common`, and where they are.
fn healthy_page(file: &SimFile, limit: usize) -> Vec<HitKey> {
    healthy_page_of(file, &ids_by_n(limit))
}

/// The hits of `common` with `request` on a fresh open of `file`.
fn healthy_page_of(file: &SimFile, request: &SearchRequest) -> Vec<HitKey> {
    let (db, _) = open(file);
    attempt(
        &db.snapshot(),
        &body_term("common"),
        request,
        &current(),
        true,
    )
    .unwrap()
}

fn location(hit: &HitKey) -> (usize, u32) {
    match hit.location {
        Located::Segment { index, docid } => (index, docid),
        Located::Memtable(_) => panic!("no memtable here"),
    }
}

/// Invariant 6 for a page: the block of a later hit's record ends cannot be read. The hint reads the ends of every
/// hit first, meets the failure and says nothing; the page reads its hits in order and reports the failure at the
/// hit that owns it; nothing of it is kept, and the same plan and a new one then return the page.
#[test]
fn an_io_error_in_a_pages_ids_is_reported_by_the_page_and_not_kept() {
    let file = built(2, DOCS);
    let at = layout(&file);
    let bytes = file.bytes();
    let expected = healthy_page(&file, 8);
    let blocks: Vec<_> = expected
        .iter()
        .map(|h| {
            let (segment, docid) = location(h);
            id_blocks_of(&at, &bytes, segment, docid)
        })
        .collect();
    let request = ids_by_n(8);
    let mut ran = 0;
    for later in 1..expected.len() {
        let (ends, _) = blocks[later].clone();
        // Not a block an earlier hit reads too, nor the one the open keeps (no later read of it reaches the file).
        if blocks[..later]
            .iter()
            .any(|(e, i)| *e == ends || *i == ends)
            || ends == kept_by_open(&at, &bytes, location(&expected[later]).0)
        {
            continue;
        }
        let (db, probe) = open(&file);
        let snapshot = db.snapshot();
        let c = snapshot.collection("a").unwrap();
        let memtable = c.memtable();
        let views = c.views(&memtable).unwrap();
        let plan = SearchPlan::new(
            &body_term("common"),
            c.schema(),
            &c.search_statistics(&memtable),
        )
        .unwrap();
        probe.fail(std::slice::from_ref(&ends));
        let e = request_error(views.search_with(&plan, &request, &current()).unwrap_err());
        assert!(
            is_io(&e, &ends),
            "hit {later}: {e:?}, not the read of {ends:?}"
        );
        // Twice: the hint's read of the ends, which said nothing, then the page's.
        assert_eq!(probe.failed(), 2, "hit {later}");
        let (reads, hints) = split(&probe.take());
        assert!(!reads.contains(&ends));
        assert!(
            hints
                .iter()
                .any(|h| h.start <= ends.start && ends.end <= h.end),
            "hit {later}: {ends:?} was not asked for"
        );
        // Still failing: the same error again, from the page (the plan's hint is spent, the views' reads are
        // cached, so no hint is given at all).
        let e = request_error(views.search_with(&plan, &request, &current()).unwrap_err());
        assert!(is_io(&e, &ends), "hit {later}, again: {e:?}");

        probe.fail(&[]);
        let failed = probe.failed();
        probe.take();
        let found = views.search_with(&plan, &request, &current()).unwrap();
        assert_eq!(
            found.hits.iter().map(hit_key).collect::<Vec<_>>(),
            expected,
            "hit {later}"
        );
        // The block was read now, once: nothing of the failures stood in for it.
        let (reads, _) = split(&probe.take());
        assert_eq!(
            reads.iter().filter(|r| **r == ends).count(),
            1,
            "hit {later}"
        );
        assert_eq!(probe.failed(), failed);
        assert_eq!(
            attempt(&snapshot, &body_term("common"), &request, &current(), true).unwrap(),
            expected
        );
        ran += 1;
    }
    assert!(ran >= 3, "{ran} hits had a block of their own");
}

/// Invariant 6 with two failing blocks: an earlier hit's id bytes and a later hit's record ends. The hint meets
/// the later one first; the page reports the earlier hit's.
#[test]
fn an_io_error_of_an_earlier_hit_is_reported_before_a_later_hits() {
    let file = built(2, DOCS);
    let at = layout(&file);
    let bytes = file.bytes();
    let expected = healthy_page(&file, 8);
    let blocks: Vec<_> = expected
        .iter()
        .map(|h| {
            let (segment, docid) = location(h);
            id_blocks_of(&at, &bytes, segment, docid)
        })
        .collect();
    let request = ids_by_n(8);
    let mut ran = 0;
    for earlier in 0..expected.len() {
        for later in earlier + 1..expected.len() {
            let (_, id) = blocks[earlier].clone();
            let (ends, _) = blocks[later].clone();
            // Blocks of their own: no hit up to the earlier one reads either otherwise.
            let shared = blocks[..=earlier].iter().enumerate().any(|(i, (e, d))| {
                *e == ends || *d == ends || *e == id || (i < earlier && *d == id)
            });
            // Nor a block the open keeps: no later read of it reaches the file.
            let kept = |hit: usize| kept_by_open(&at, &bytes, location(&expected[hit]).0);
            if shared || id == ends || id == kept(earlier) || ends == kept(later) {
                continue;
            }
            let (db, probe) = open(&file);
            let snapshot = db.snapshot();
            probe.fail(&[id.clone(), ends.clone()]);
            let e =
                attempt(&snapshot, &body_term("common"), &request, &current(), true).unwrap_err();
            assert!(
                is_io(&e, &id),
                "hits {earlier} and {later}: {e:?}, not the read of {id:?} (the later hit's is {ends:?})"
            );
            // The hint failed on the later hit's record ends and said nothing; the page failed on the earlier
            // hit's id, where it stopped.
            assert_eq!(probe.failed(), 2, "hits {earlier} and {later}");
            probe.fail(&[]);
            assert_eq!(
                attempt(&snapshot, &body_term("common"), &request, &current(), true).unwrap(),
                expected,
                "hits {earlier} and {later}"
            );
            ran += 1;
        }
    }
    assert!(ran >= 8, "{ran} pairs ran");
}

/// Invariant 6 for the lists and the records: a block a hint asked for cannot be read. The hint did not read it
/// (one failed read, the search's own); the search reports it; the retry succeeds.
#[test]
fn an_io_error_in_a_list_or_a_record_is_reported_by_its_read_alone() {
    let file = built(3, DOCS);
    let at = layout(&file);
    let bytes = file.bytes();
    let body = fields().body;
    let request = by_score(10, Projection::None);
    // Exhaustive: every view reads its lists, whatever the views before it found (with the default pruning the
    // first segment's hits rule the later segments' blocks out, and they are never read).
    let exhaustive = Execution::new(Pruning::Exhaustive).threads(Threads::Current);
    let expected = {
        let (db, _) = open(&file);
        attempt(
            &db.snapshot(),
            &body_term("common"),
            &request,
            &exhaustive,
            true,
        )
        .unwrap()
    };
    for segment in 0..3 {
        for kind in [
            SectionKind::Postings,
            SectionKind::Freqs,
            SectionKind::Norms,
        ] {
            let what = format!("{kind:?} of segment {segment}");
            let block = at.block(&bytes, segment, (kind, body.get()), 0);
            let (db, probe) = open(&file);
            let snapshot = db.snapshot();
            probe.fail(std::slice::from_ref(&block));
            let e =
                attempt(&snapshot, &body_term("common"), &request, &exhaustive, true).unwrap_err();
            assert!(is_io(&e, &block), "{what}: {e:?}");
            assert_eq!(probe.failed(), 1, "{what}: a hint read the block");
            let (_, hints) = split(&probe.take());
            assert!(
                hints
                    .iter()
                    .any(|h| h.start <= block.start && block.end <= h.end),
                "{what}: the block was not asked for"
            );
            probe.fail(&[]);
            assert_eq!(
                attempt(&snapshot, &body_term("common"), &request, &exhaustive, true).unwrap(),
                expected,
                "{what}"
            );
            assert_eq!(probe.failed(), 1, "{what}");
        }
    }

    // A term's record, its FSTs checked. When a search of the snapshot told of a miss, the record is asked for in
    // every segment before the first is read; when none did, the first segment is read with no hint and the later
    // ones are asked once that read missed. Either way the hint does not read it, and its failure is the lookup's.
    for told in [false, true] {
        for segment in 0..3 {
            let what = format!("the record in segment {segment}, told of a miss: {told}");
            let (db, probe) = open(&file);
            let snapshot = db.snapshot();
            let segments = snapshot.collection("a").unwrap().segments();
            // The record's block, found by reading it; a new open then has it uncached.
            assert!(
                segments[segment]
                    .terms(body)
                    .unwrap()
                    .get(b"w77")
                    .unwrap()
                    .is_some()
            );
            let block = split(&probe.take()).0[0].clone();
            drop((db, snapshot));
            let (db, probe) = open(&file);
            let snapshot = db.snapshot();
            if told {
                // A search that reads from the file (and checks every FST).
                attempt(&snapshot, &body_term("common"), &request, &current(), true).unwrap();
            } else {
                for s in snapshot.collection("a").unwrap().segments() {
                    s.terms(body).unwrap();
                }
            }
            probe.take();
            probe.fail(std::slice::from_ref(&block));
            let e = attempt(&snapshot, &body_term("w77"), &request, &current(), true).unwrap_err();
            assert!(is_io(&e, &block), "{what}: {e:?}");
            assert_eq!(probe.failed(), 1, "{what}: a hint read the block");
            let events = probe.take();
            let asked = events.iter().any(
                |e| matches!(e, Event::Advise(h) if h.start <= block.start && block.end <= h.end),
            );
            assert_eq!(asked, told || segment > 0, "{what}: {events:?}");
            if told {
                assert!(matches!(events[0], Event::Advise(_)), "{what}: {events:?}");
            } else if segment == 0 {
                // The lookup stopped at its first read: nothing was asked for at all.
                assert_eq!(events, [], "{what}");
            } else {
                assert!(matches!(events[0], Event::Read(_)), "{what}: {events:?}");
            }
            probe.fail(&[]);
            assert_eq!(
                attempt(&snapshot, &body_term("w77"), &request, &current(), true)
                    .unwrap()
                    .len(),
                10,
                "{what}"
            );
        }
    }
}

/// The trait's default is to read nothing ahead, whatever the file: a wrapper that does not forward the hint (as
/// the test files of other suites do) changes nothing a database returns.
#[test]
fn a_file_that_takes_no_hint_reads_as_one_that_records_them() {
    /// A simulated file whose `advise_willneed` is the trait's default.
    #[derive(Debug, Clone)]
    struct Deaf(SimFile);
    impl ContainerFile for Deaf {
        fn try_clone_handle(&self) -> std::io::Result<Self> {
            Ok(self.clone())
        }
        fn file_len(&self) -> std::io::Result<u64> {
            self.0.file_len()
        }
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
            self.0.read_exact_at(buf, offset)
        }
        fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()> {
            self.0.write_all_at(buf, offset)
        }
        fn sync_data(&self) -> std::io::Result<()> {
            self.0.sync_data()
        }
        fn sync_all(&self) -> std::io::Result<()> {
            self.0.sync_all()
        }
        fn set_len(&self, len: u64) -> std::io::Result<()> {
            self.0.set_len(len)
        }
        fn try_lock(&self) -> std::io::Result<bool> {
            self.0.try_lock()
        }
    }
    let file = built(3, DOCS);
    file.record_advice();
    let deaf = Database::open_on(Deaf(file.clone()), options(512, None)).unwrap();
    let (hearing, probe) = open(&file);
    file.take_advised();
    for (query, request) in [
        (body_term("common"), ids_by_n(10)),
        (phrase("common", "w77"), by_score(10, Projection::All)),
        (all_of(&["common", "w3"]), by_score(10, Projection::None)),
    ] {
        let expected = attempt(&deaf.snapshot(), &query, &request, &current(), true).unwrap();
        assert!(
            file.take_advised().is_empty(),
            "the default forwarded a hint"
        );
        let got = attempt(&hearing.snapshot(), &query, &request, &current(), true).unwrap();
        assert_eq!(got, expected);
        assert!(!expected.is_empty(), "the search found nothing");
        // The probe forwards what it records: the simulated file saw the same hints.
        let (_, hints) = split(&probe.take());
        let seen: Vec<_> = file
            .take_advised()
            .into_iter()
            .map(|(offset, len)| offset..offset + len)
            .collect();
        assert!(!hints.is_empty(), "the search asked for nothing");
        assert_eq!(seen, hints);
    }
}

// ---- Invariant 7: a cache that keeps nothing ----

/// Invariant 7: at capacity 0 every read misses by construction, which tells nothing about the file, so no miss is
/// counted and a search asks for nothing; and nothing of the hint path runs, which would read every record end
/// twice there: the page's reads of the `IdList` are, block for block and in order, those `id_of` and `blob_ref`
/// make for its hits, and every search reads what the one before it read.
#[test]
fn at_capacity_0_a_search_asks_for_nothing_and_its_page_reads_as_the_accessors_do() {
    let file = built(2, DOCS);
    let at = layout(&file);
    let expected = healthy_page(&file, 8);
    let in_page = |r: &Range<u64>| {
        matches!(
            at.locate(r).unwrap().1,
            SectionKind::IdList | SectionKind::BlobRefs | SectionKind::DocStore
        )
    };
    for read_only in [false, true] {
        let probe = Probe::new(file.clone());
        let none = Arc::new(BlockCache::new(0));
        let snapshot = if read_only {
            let options = ReadOnlyOptions::new().block_cache(Arc::clone(&none));
            ReadOnlyDatabase::open_on_with_options(probe.clone(), &options)
                .unwrap()
                .snapshot()
        } else {
            Database::open_on(probe.clone(), options(512, Some(0)))
                .unwrap()
                .snapshot()
        };
        probe.take();
        let mut first = None;
        for round in 0..3 {
            let what = format!("read_only {read_only}, round {round}");
            let found = attempt(
                &snapshot,
                &body_term("common"),
                &ids_by_n(8),
                &current(),
                true,
            );
            assert_eq!(found.unwrap(), expected, "{what}");
            let (reads, hints) = split(&probe.take());
            assert_eq!(hints, [], "{what}: asked ahead");
            let page: Vec<_> = reads.iter().filter(|r| in_page(r)).cloned().collect();
            // Nothing is ever cached: the accessors read the same blocks again, on the same handle.
            let segments = snapshot.collection("a").unwrap().segments();
            for hit in &expected {
                let (segment, docid) = location(hit);
                assert_eq!(segments[segment].id_of(docid).unwrap(), hit.id);
                assert_eq!(segments[segment].blob_ref(docid).unwrap(), None);
            }
            let (accessors, none_asked) = split(&probe.take());
            assert_eq!(none_asked, [], "{what}");
            assert!(
                accessors.len() >= 2 * expected.len(),
                "{what}: {accessors:?}"
            );
            assert_eq!(page, accessors, "{what}: the page's reads and their order");
            // And the search before it read the same, but for the term's records, which the statistics keep from
            // the first lookup on.
            let views: Vec<_> = reads
                .into_iter()
                .filter(|r| at.locate(r).unwrap().1 != SectionKind::TermInfo)
                .collect();
            assert_eq!(*first.get_or_insert_with(|| views.clone()), views, "{what}");
        }
        assert_eq!(none.stats().blocks, 0);
    }
}

// ---- Invariant 8: the open's record blocks ----

/// Invariant 8: a database whose documents carry blob references has three record arrays per segment. Its open asks
/// for the block holding the last record end of each (`DocStore`, `IdList`, `BlobRefs`) before its check reads it,
/// and every read it makes inside a segment's frame (the header, the footer, the block tables, the raw sections,
/// those blocks) lies in a range it asked for before. A page of ids then reads the blob references the writer
/// returned, with hints.
#[test]
fn an_open_asks_for_the_last_record_end_of_blob_refs_too() {
    const PER_SEGMENT: usize = 300;
    let file = SimFile::new();
    let expected = {
        let mut db = Database::create_on(file.clone(), [1; 16], options(512, None)).unwrap();
        db.create_collection(schema()).unwrap();
        fill_into(&mut db, "a", (2, PER_SEGMENT), true);
        attempt(
            &db.snapshot(),
            &body_term("common"),
            &ids_by_n(10),
            &current(),
            true,
        )
        .unwrap()
    };
    assert!(expected.iter().all(|h| h.document.blob_ref().is_some()));
    let bytes = file.bytes();
    let last_end = (PER_SEGMENT as u64 - 1) * 8;
    for read_only in [false, true] {
        let probe = Probe::new(file.clone());
        let snapshot = if read_only {
            ReadOnlyDatabase::open_on(probe.clone(), &registry())
                .unwrap()
                .snapshot()
        } else {
            Database::open_on(probe.clone(), options(512, None))
                .unwrap()
                .snapshot()
        };
        let events = probe.take();
        let at = Layout::of(&snapshot, "a");
        assert_eq!(at.0.len(), 2);
        assert_eq!(probe.take(), [], "the layout read from the file");
        for (s, segment) in at.0.iter().enumerate() {
            let what = format!("read_only {read_only}, segment {s}");
            for kind in [
                SectionKind::DocStore,
                SectionKind::IdList,
                SectionKind::BlobRefs,
            ] {
                let block = at.block_at(&bytes, s, (kind, SEGMENT_FIELD), last_end);
                let asked = events.iter().position(
                    |e| matches!(e, Event::Advise(h) if h.start <= block.start && block.end <= h.end),
                );
                let read = events.iter().position(|e| *e == Event::Read(block.clone()));
                assert!(
                    asked.is_some() && read.is_some() && asked < read,
                    "{what}: the last record end of {kind:?} asked at {asked:?}, read at {read:?}"
                );
            }
            // The frame: its 24-byte header, then the segment's bytes.
            let frame = segment.payload.start - 24..segment.payload.end;
            let mut asked: Vec<&Range<u64>> = Vec::new();
            let mut reads = 0;
            for event in &events {
                match event {
                    Event::Advise(h) => asked.push(h),
                    Event::Read(r) if frame.start <= r.start && r.end <= frame.end => {
                        reads += 1;
                        assert!(
                            asked.iter().any(|h| h.start <= r.start && r.end <= h.end),
                            "{what}: {r:?} ({:?}) was read before it was asked for",
                            at.locate(r)
                        );
                    }
                    Event::Read(_) => {}
                }
            }
            assert!(reads >= 10, "{what}: {reads} reads");
        }
        let found = attempt(
            &snapshot,
            &body_term("common"),
            &ids_by_n(10),
            &current(),
            true,
        );
        assert_eq!(found.unwrap(), expected, "read_only {read_only}");
        let (_, hints) = split(&probe.take());
        assert!(
            hints
                .iter()
                .any(|h| at.locate(h).unwrap().1 == SectionKind::IdList),
            "read_only {read_only}: the page's ids were not asked for"
        );
    }
}

// ---- Invariant 9: record ends that name no valid id ----

/// A segment of `docs` documents ([`document`]) in 512-byte blocks, with segment id 1.
fn segment_bytes(docs: usize) -> Vec<u8> {
    let mut builder = SegmentBuilder::new(&schema(), &registry()).unwrap();
    for i in 0..docs {
        builder.add(&document(0, i, 1, docs)).unwrap();
    }
    let meta = SegmentMeta {
        segment_id: 1,
        created_at: 0,
        merge_generation: 0,
    };
    SegmentWriter::new(&builder, meta)
        .with_options(WriteOptions {
            block_size: 512,
            ..WriteOptions::default()
        })
        .finish()
        .unwrap()
}

/// A database file whose collection `a` is the one segment `bytes`, of `docs` documents.
fn crafted(bytes: &[u8], docs: usize) -> SimFile {
    let file = SimFile::new();
    let mut c = Container::create_on(file.clone(), [8; 16]).unwrap();
    let frame = c
        .append(FrameKind::Segment, bytes, Compression::None)
        .unwrap();
    c.sync().unwrap();
    let entry = SegmentEntry {
        id: SegmentId::new(1),
        doc_count: u32::try_from(docs).unwrap(),
        size: bytes.len() as u64,
        location: Location::Frame {
            offset: frame.offset,
            len: frame.len,
        },
        tombstones: None,
    };
    let wal_start = c.end();
    let mut diff = ManifestDiff {
        wal_start: Some(wal_start),
        ..ManifestDiff::default()
    };
    diff.collections.insert(
        "a".into(),
        CollectionDiff::Create {
            schema: schema(),
            segments: vec![entry],
        },
    );
    let next = Manifest::empty().apply(&diff).unwrap();
    let manifest = c
        .append(
            FrameKind::Manifest,
            &next.encode().unwrap(),
            Compression::None,
        )
        .unwrap();
    c.commit(Commit {
        manifest,
        wal_start,
        fence_token: next.fence_token(),
    })
    .unwrap();
    file
}

/// The stored blocks of the `IdList` of segment 0 that the file range `range` is made of; `None` unless it starts
/// and ends where blocks do.
fn id_list_blocks(at: &Layout, bytes: &[u8], range: &Range<u64>) -> Option<Vec<u64>> {
    let ids = (SectionKind::IdList, SEGMENT_FIELD);
    let info = at.0[0]
        .sections
        .iter()
        .find(|s| s.kind == ids.0 && s.field == ids.1)?;
    let inside: Vec<(u64, Range<u64>)> = (0..info.stream?.block_count)
        .map(|i| (u64::from(i), at.block(bytes, 0, ids, i)))
        .filter(|(_, b)| range.start <= b.start && b.end <= range.end)
        .collect();
    (inside.first()?.1.start == range.start && inside.last()?.1.end == range.end)
        .then(|| inside.into_iter().map(|(i, _)| i).collect())
}

/// Invariant 9: one record end of a page's hit rewritten under valid block CRCs, three ways: below the end before
/// it, past the data, and more than `MAX_ID_LEN` after the end before it. The page reports the corruption `id_of`
/// reports for that hit. The hints, which read the ends first, ask for the blocks of the valid ids of the page and
/// for none because of the bad record: a hint is never wider than a valid id.
#[test]
fn a_record_end_that_names_no_valid_id_fails_as_id_of_and_is_asked_for_nothing() {
    const N: usize = 600;
    let sound = segment_bytes(N);
    let parts = split_segment::Split::new(&sound);
    let which = parts
        .framed
        .iter()
        .position(|f| f.1 == SectionKind::IdList)
        .unwrap();
    let stream = parts.framed[which].2.clone();
    let header = N as u64 * 8;
    // Every id is 7 bytes long (`s0-0146`).
    assert_eq!(stream.len() as u64, header + 7 * N as u64);
    let request = ids_by_n(10);
    let page: Vec<u64> = healthy_page_of(&crafted(&sound, N), &request)
        .iter()
        .map(|h| u64::from(location(h).1))
        .collect();
    assert_eq!(page.len(), 10);
    // The third hit: valid ids before it and after it.
    let bad = page[2];
    let end_at = usize::try_from(bad * 8).unwrap();
    let before = 7 * bad;
    let too_long = before + MAX_ID_LEN as u64 + 1;
    assert!(bad > 0 && !page.contains(&(bad + 1)) && too_long <= 7 * N as u64);
    let decrease = "record ends that decrease or pass the data";
    let cases = [
        ("an end below the one before it", before - 3, decrease),
        ("an end past the data", 7 * N as u64 + 1_000, decrease),
        (
            "a record longer than any id",
            too_long,
            "a record longer than any valid one",
        ),
    ];
    for (name, end, rule) in cases {
        let mut edited = stream.clone();
        edited[end_at..end_at + 8].copy_from_slice(&end.to_le_bytes());
        let file = crafted(&parts.with_stream(which, &edited), N);
        let at = layout(&file);
        let bytes = file.bytes();
        // Without hints: the segment's own accessor.
        let expected = {
            let (db, _) = open_read_only(&file);
            let snapshot = db.snapshot();
            let segment = &snapshot.collection("a").unwrap().segments()[0];
            for &docid in &page[..2] {
                segment.id_of(u32::try_from(docid).unwrap()).unwrap();
            }
            segment.id_of(u32::try_from(bad).unwrap()).unwrap_err()
        };
        assert!(
            matches!(
                &expected,
                ReadError::Section {
                    kind: SectionKind::IdList,
                    reason: SegmentCorruption::Invalid { what },
                    ..
                } if *what == rule
            ) && expected.is_corruption(),
            "{name}: {expected:?}"
        );

        let (db, probe) = open(&file);
        let got = attempt(
            &db.snapshot(),
            &body_term("common"),
            &request,
            &current(),
            true,
        );
        assert_eq!(got.err(), Some(expected), "{name}");
        let (_, hints) = split(&probe.take());

        // The blocks a hint may name: those of the page's record ends, and of its valid ids.
        let block_of = |position: u64| position / 512;
        let mut allowed = BTreeSet::new();
        let mut valid_ids = BTreeSet::new();
        for &docid in &page {
            allowed.insert(block_of((docid * 8).saturating_sub(8)));
            allowed.insert(block_of(docid * 8 + 7));
            if docid != bad {
                for position in [header + 7 * docid, header + 7 * docid + 6] {
                    allowed.insert(block_of(position));
                    valid_ids.insert(block_of(position));
                }
            }
        }
        // The bad record's own blocks are none of them: what a hint as wide as its ends say would add.
        assert!(!allowed.contains(&block_of(header + before)), "{name}");
        let mut asked = BTreeSet::new();
        for hint in &hints {
            if at.locate(hint).unwrap().1 != SectionKind::IdList {
                continue;
            }
            let blocks = id_list_blocks(&at, &bytes, hint)
                .unwrap_or_else(|| panic!("{name}: {hint:?} is not a run of whole blocks"));
            for block in blocks {
                assert!(
                    allowed.contains(&block),
                    "{name}: asked for block {block} of the IdList, which holds no record end and no valid id \
                     of the page (allowed: {allowed:?})"
                );
                asked.insert(block);
            }
        }
        // The valid ids were asked for, after the bad one's ends were read: all but the block the open keeps.
        let kept = block_of((N as u64 - 1) * 8);
        for block in valid_ids {
            assert!(
                block == kept || asked.contains(&block),
                "{name}: block {block}, of a valid id, was not asked for ({asked:?})"
            );
        }
    }
}
