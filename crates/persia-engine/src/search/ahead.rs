//! What a plan's matchers are about to read in one segment, asked for ahead (SPEC §10.6, ROADMAP 15.2.49, ADR-0073
//! amended).
//!
//! A search runs its plan over one view after another (or several at once on the pool), and each view's matcher
//! reads the first blocks of its terms' lists when it starts. Planning already holds every term's info in every
//! segment ([`TermInfos`](crate::stats::TermInfos)), so before the views run, a search whose planning read from the
//! disk walks its plan once per segment and asks for those blocks ([`Segment::advise_lists`]): the device then works
//! on all of them while the first view starts. Only what the matcher will open is asked for: an advice for a block
//! that is not read costs a system call and a request for nothing.
//!
//! The walk follows the matchers `plan::build` makes. A lone word, a disjunction's clause and a lone required clause
//! (alone or with optional clauses beside it) are walked from their start and scored ([`ListsAhead::Scored`]). A
//! conjunction leads with its cheapest required clause in the segment ([`ListsAhead::Lead`]) and moves the others,
//! its optional clauses and its exclusions to that one's candidates ([`ListsAhead::Probe`]); it reads nothing in a
//! segment that lacks a required word. A phrase reads its terms' positions ([`ListsAhead::Phrase`]). Filters, the
//! proximity bonus and `match_all` are not asked for: what they read depends on the candidates.

use super::plan::{Node, SearchPlan};
use crate::schema::FieldId;
use crate::segment::{ListsAhead, Segment, TermInfo};
use crate::stats::TermInfos;

impl SearchPlan {
    /// Asks `segment` for the first blocks of the lists this plan's matcher over it is about to read, as hints:
    /// nothing is read, nothing fails, and a segment the plan's infos do not cover (another snapshot's) or one held
    /// in memory is asked for nothing. The norms of each scored `text` field are asked for once, whatever the number
    /// of words that score with them.
    pub(crate) fn advise(&self, segment: &Segment) {
        let mut norms = Vec::new();
        walk(self.root(), segment, ListsAhead::Scored, &mut norms);
        norms.sort_unstable();
        norms.dedup();
        for field in norms {
            segment.advise_norms(field);
        }
    }
}

/// The hint for `node` read as `lists`: how the clause above it walks it. The `text` fields whose norms its scorers
/// read are added to `norms`.
fn walk(node: &Node, segment: &Segment, lists: ListsAhead, norms: &mut Vec<FieldId>) {
    match node {
        Node::Word { terms, known, .. } => {
            for ((field, _, text), known) in terms.iter().zip(known) {
                let Some(info) = info_in(known.as_ref(), segment) else {
                    continue;
                };
                segment.advise_lists(*field, info, lists);
                // By the clause that is walked from its start: a conjunction's words mostly share a field.
                if *text && lists != ListsAhead::Probe {
                    norms.push(*field);
                }
            }
        }
        Node::Phrase { field, known, .. } => {
            // A phrase matches where all of its terms are: a segment that lacks one reads none.
            let Some(infos) = known
                .iter()
                .map(|k| info_in(k.as_ref(), segment))
                .collect::<Option<Vec<_>>>()
            else {
                return;
            };
            for info in infos {
                segment.advise_lists(*field, info, ListsAhead::Phrase);
            }
            norms.push(*field);
        }
        Node::Bool {
            must,
            should,
            must_not,
            minimum_should_match,
            ..
        } => {
            if must.iter().any(|clause| df_in(clause, segment) == Some(0)) {
                return;
            }
            // A candidate of something else is probed, whatever the clause is by itself.
            let probed = lists == ListsAhead::Probe;
            // With a `minimum_should_match` the `should` clauses are one more required clause (`plan::build_bool`).
            let optional = *minimum_should_match == 0;
            match must.as_slice() {
                [] => {
                    let each = if probed {
                        ListsAhead::Probe
                    } else {
                        ListsAhead::Scored
                    };
                    for clause in should {
                        walk(clause, segment, each, norms);
                    }
                }
                // One required clause is walked from its start and scored, alone or with optional clauses moved to
                // its matches.
                [only] if !probed && (should.is_empty() || optional) => {
                    walk(only, segment, ListsAhead::Scored, norms);
                    for clause in should {
                        walk(clause, segment, ListsAhead::Probe, norms);
                    }
                }
                required => {
                    let lead = (!probed)
                        .then(|| {
                            required
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, clause)| {
                                    df_in(clause, segment).unwrap_or(u64::MAX)
                                })
                                .map(|(i, _)| i)
                        })
                        .flatten();
                    for (i, clause) in required.iter().enumerate() {
                        let how = if Some(i) == lead {
                            ListsAhead::Lead
                        } else {
                            ListsAhead::Probe
                        };
                        walk(clause, segment, how, norms);
                    }
                    for clause in should {
                        walk(clause, segment, ListsAhead::Probe, norms);
                    }
                }
            }
            for clause in must_not {
                walk(clause, segment, ListsAhead::Probe, norms);
            }
        }
        Node::Scaled(inner, _) => walk(inner, segment, lists, norms),
        Node::All | Node::Nothing => {}
    }
}

/// The term's info in `segment`, when the infos cover the segment and it holds the term.
fn info_in<'a>(known: Option<&'a TermInfos>, segment: &Segment) -> Option<&'a TermInfo> {
    known?.for_segment(segment.instance())?.as_ref()
}

/// The documents of `segment` a word or a phrase can match at most, from the infos planning read: `Some(0)` when the
/// segment lacks the word in every field, or one of the phrase's terms; `None` when that is not known (another kind
/// of clause, a provider without infos, a segment the infos do not cover).
fn df_in(node: &Node, segment: &Segment) -> Option<u64> {
    let slot = |known: &Option<TermInfos>| {
        known
            .as_ref()?
            .for_segment(segment.instance())
            .map(|info| info.as_ref().map_or(0, |i| u64::from(i.df())))
    };
    match node {
        Node::Word { known, .. } => known
            .iter()
            .map(slot)
            .try_fold(0_u64, |sum, df| Some(sum.saturating_add(df?))),
        Node::Phrase { known, .. } => known
            .iter()
            .map(slot)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .min(),
        Node::Scaled(inner, _) => df_in(inner, segment),
        Node::Bool { .. } | Node::All | Node::Nothing => None,
    }
}

#[cfg(test)]
mod tests {
    // Tests: fixed inputs.
    #![allow(
        clippy::unwrap_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::assert_is_empty,
        clippy::items_after_statements,
        clippy::too_many_lines
    )]

    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::*;
    use crate::query::{BoolQuery, PhraseQuery, PhraseTerm, Query, TermQuery};
    use crate::schema::{CollectionSchema, FieldId};
    use crate::segment::SectionKind::{Freqs, Norms, Positions, Postings, Skip, TermInfo as Infos};
    use crate::segment::ahead_testing::{
        Event, Recording, body, kinds, schema, segment, set, split,
    };
    use crate::segment::{SectionKind, Segment};
    use crate::stats::{SegmentStatistics, StatisticsProvider};

    /// Two segments read by ranges, the first with a word (`onlya`) the second lacks, and their statistics. Every
    /// FST is checked when `checked`, as after a first search.
    struct Fixture {
        schema: Arc<CollectionSchema>,
        field: FieldId,
        segments: Vec<(Arc<Segment>, Arc<Recording>)>,
        stats: SegmentStatistics,
    }

    fn fixture(checked: bool) -> Fixture {
        let schema = Arc::new(schema());
        let field = body(&schema);
        let segments = vec![
            segment(&schema, 1, "a", 600, "onlya"),
            segment(&schema, 2, "b", 600, ""),
            segment(&schema, 3, "c", 600, ""),
        ];
        let handles: Vec<_> = segments.iter().map(|(s, _)| Arc::clone(s)).collect();
        if checked {
            for (s, rec) in &segments {
                s.terms(field).unwrap();
                assert_eq!(rec.take(), []);
            }
        }
        Fixture {
            stats: SegmentStatistics::new(&schema, &handles),
            schema,
            field,
            segments,
        }
    }

    impl Fixture {
        fn term(&self, t: &str) -> Query {
            Query::Term(TermQuery {
                field: self.field,
                term: t.into(),
            })
        }

        fn plan(&self, query: &Query) -> SearchPlan {
            SearchPlan::new(query, &self.schema, &self.stats).unwrap()
        }

        /// Drops what the segments recorded so far.
        fn forget(&self) {
            for (_, rec) in &self.segments {
                rec.take();
            }
        }

        /// The sections the plan asks segment `i` for, and how many ranges.
        fn asked(&self, plan: &SearchPlan, i: usize) -> (BTreeSet<String>, usize) {
            let (segment, rec) = &self.segments[i];
            rec.take();
            plan.advise(segment);
            let (reads, hints) = split(&rec.take());
            assert!(reads.is_empty(), "a hint read {reads:?}");
            (kinds(segment, self.field.get(), &hints), hints.len())
        }
    }

    /// The statistics' lookup reads a term's record in each segment in turn. Once one of those reads misses the block
    /// cache, the later segments' records are asked for before they are read; the reads and their order are the same.
    #[test]
    fn a_lookup_that_misses_asks_for_the_later_segments_records() {
        let f = fixture(true);
        assert_eq!(f.stats.df(f.field, b"w77").unwrap(), 12);
        let logs: Vec<_> = f.segments.iter().map(|(_, rec)| rec.take()).collect();
        // The first segment was read with no hint: nothing had missed yet.
        assert!(
            logs[0].iter().all(|e| matches!(e, Event::Read(_))),
            "{:?}",
            logs[0]
        );
        assert!(!logs[0].is_empty());
        for (i, log) in logs.iter().enumerate().skip(1) {
            let (reads, hints) = split(log);
            assert_eq!(hints.len(), 1, "segment {i}: {log:?}");
            assert!(
                matches!(log[0], Event::Advise(_)),
                "segment {i}: asked before it is read"
            );
            assert_eq!(
                kinds(&f.segments[i].0, f.field.get(), &hints),
                set(&[Infos])
            );
            assert_eq!(hints[0].start, reads.iter().map(|r| r.start).min().unwrap());
            assert_eq!(hints[0].end, reads.iter().map(|r| r.end).max().unwrap());
        }
        // The same reads as a lookup with no hint makes: a segment's own log, without its hint, is segment 0's shape.
        assert_eq!(split(&logs[1]).0.len(), logs[0].len());

        // The term again: the statistics kept it. A neighbour in the same block: no read misses, so no hint.
        assert_eq!(f.stats.df(f.field, b"w77").unwrap(), 12);
        for (_, rec) in &f.segments {
            assert_eq!(rec.take(), []);
        }
    }

    /// A segment that lacks the term reads nothing and misses nothing: the hints start at the first segment that
    /// reads.
    #[test]
    fn the_hints_start_at_the_first_segment_that_reads() {
        let f = fixture(true);
        // `onlyb` is nowhere; `onlya` only in the first segment: nothing later to ask for.
        assert_eq!(f.stats.df(f.field, b"onlyb").unwrap(), 0);
        assert_eq!(f.stats.df(f.field, b"onlya").unwrap(), 600);
        let logs: Vec<_> = f.segments.iter().map(|(_, rec)| rec.take()).collect();
        assert!(logs[0].iter().all(|e| matches!(e, Event::Read(_))) && !logs[0].is_empty());
        // The later segments lack the term: their FSTs say so, and a hint for them names no block.
        assert_eq!(logs[1], []);
        assert_eq!(logs[2], []);
    }

    /// Before a segment's FST is checked no hint is given for it: the lookup checks and reads each segment in turn, as
    /// it did, so a damaged FST is reported where it was.
    #[test]
    fn no_hint_is_given_for_a_segment_whose_fst_is_not_checked() {
        let f = fixture(false);
        crate::search::counters::reset();
        assert_eq!(f.stats.df(f.field, b"w77").unwrap(), 12);
        assert_eq!(crate::search::counters::snapshot().fst_checks, 3);
        for (i, (_, rec)) in f.segments.iter().enumerate() {
            let log = rec.take();
            assert!(
                log.iter().all(|e| matches!(e, Event::Read(_))),
                "segment {i}: {log:?}"
            );
            assert!(!log.is_empty());
        }
    }

    /// A plan tells its first search, once, whether to ask ahead and whether its own lookups read from their sources.
    /// A plan made while every read finds its block cached, a clone taken after, and a provider without a block cache
    /// say no to both.
    #[test]
    fn a_plan_tells_once_whether_reads_were_missing() {
        let f = fixture(true);
        let plan = f.plan(&f.term("w77"));
        let before = plan.clone();
        assert_eq!(plan.take_read_ahead(), (true, true), "its lookups missed");
        assert_eq!(plan.take_read_ahead(), (false, false), "told once");
        assert_eq!(plan.clone().take_read_ahead(), (false, false));
        assert_eq!(
            before.take_read_ahead(),
            (true, true),
            "a clone made before has its own"
        );
        assert_eq!(
            f.plan(&f.term("w77")).take_read_ahead(),
            (false, false),
            "kept by the statistics"
        );
        // A term the statistics have not met, whose record is in a block the cache holds: nothing missed.
        f.forget();
        assert_eq!(f.plan(&f.term("w78")).take_read_ahead(), (false, false));
        assert!(f.segments.iter().all(|(_, rec)| rec.take().is_empty()));
        // Told that a search of the snapshot read from its sources, the next plan asks, though its own lookups do
        // not miss; the one after it does not.
        f.stats.note_missed();
        assert_eq!(f.plan(&f.term("w77")).take_read_ahead(), (true, false));
        assert_eq!(f.plan(&f.term("w77")).take_read_ahead(), (false, false));
        // A provider that reads no block cache is never told of a miss: its plans ask when their planning misses.
        struct Fixed;
        impl StatisticsProvider for Fixed {
            fn doc_count(&self) -> u64 {
                10
            }
            fn field(&self, _: FieldId) -> crate::stats::FieldTotals {
                crate::stats::FieldTotals::default()
            }
            fn df(&self, _: FieldId, _: &[u8]) -> Result<u64, crate::segment::ReadError> {
                Ok(1)
            }
        }
        assert!(!Fixed.take_missed());
        let plan = SearchPlan::new(&f.term("w77"), &f.schema, &Fixed).unwrap();
        assert_eq!(plan.take_read_ahead(), (false, false));
        // And its plan, which carries no infos, asks a segment for nothing.
        f.forget();
        plan.advise(&f.segments[0].0);
        assert_eq!(f.segments[0].1.take(), []);
    }

    /// A plan made after a search of its snapshot read from the disk asks for its terms' records in every segment
    /// before it reads the first; one made while nothing misses asks for none until a read of its own lookup misses.
    /// Only a search tells: the open's reads, a document read on this thread and reads of other threads do not.
    #[test]
    fn a_plan_made_after_a_search_that_missed_asks_before_its_first_read() {
        let f = fixture(true);
        // Nothing told yet (the open's own misses are not a search's): the lookup asks once one of its reads
        // misses, so its first segment is read with no hint and the later ones are asked for.
        assert_eq!(f.plan(&f.term("w77")).take_read_ahead(), (true, true));
        let logs: Vec<_> = f.segments.iter().map(|(_, rec)| rec.take()).collect();
        assert!(
            logs[0].iter().all(|e| matches!(e, Event::Read(_))) && !logs[0].is_empty(),
            "{:?}",
            logs[0]
        );
        assert!(matches!(logs[1][0], Event::Advise(_)) && matches!(logs[2][0], Event::Advise(_)));

        // A search of the snapshot read from the disk: the next plan's lookup asks for every segment's record
        // before it reads the first, and names exactly what it then reads.
        f.stats.note_missed();
        assert_eq!(f.plan(&f.term("w10")).take_read_ahead(), (true, true));
        for (i, (segment, rec)) in f.segments.iter().enumerate() {
            let log = rec.take();
            let (reads, hints) = split(&log);
            assert!(
                matches!(log[0], Event::Advise(_)),
                "segment {i}: asked before its first read: {log:?}"
            );
            assert_eq!(hints.len(), 1, "segment {i}");
            assert_eq!(kinds(segment, f.field.get(), &hints), set(&[Infos]));
            assert_eq!(hints[0].start, reads.iter().map(|r| r.start).min().unwrap());
            assert_eq!(hints[0].end, reads.iter().map(|r| r.end).max().unwrap());
        }
        // Told once: the plan after it is on its own again.
        assert_eq!(f.plan(&f.term("w140")).take_read_ahead(), (true, true));
        assert!(matches!(f.segments[0].1.take()[0], Event::Read(_)));

        // A miss that is no search's does not tell: a document's id read on this thread, a read on another thread.
        f.forget();
        assert_eq!(f.segments[0].0.id_of(5).unwrap(), "a0005");
        let other = Arc::clone(&f.segments[1].0);
        std::thread::spawn(move || other.id_of(7).unwrap())
            .join()
            .unwrap();
        f.forget();
        assert!(!f.stats.take_missed());
        assert_eq!(f.plan(&f.term("w33")).take_read_ahead(), (true, true));
        assert!(
            matches!(f.segments[0].1.take()[0], Event::Read(_)),
            "no hint before the first read"
        );
        // The statistics ask for nothing outside a plan: a lookup reads as before, and keeps what it read.
        f.forget();
        assert_eq!(f.stats.df(f.field, b"w77").unwrap(), 12);
        assert!(
            f.segments.iter().all(|(_, rec)| rec.take().is_empty()),
            "kept by the statistics"
        );
    }

    /// A segment's statistics are told of a miss once, and tell it once.
    #[test]
    fn the_statistics_tell_of_a_miss_once() {
        let f = fixture(true);
        assert!(!f.stats.take_missed());
        f.stats.note_missed();
        f.stats.note_missed();
        assert!(f.stats.take_missed());
        assert!(!f.stats.take_missed());
    }

    /// What a plan asks a segment for follows the matcher it builds there.
    #[test]
    fn the_walk_asks_for_what_each_clause_reads() {
        // (what, the query, the sections asked of segment 1, how many ranges)
        type Case = (
            &'static str,
            fn(&Fixture) -> Query,
            &'static [SectionKind],
            usize,
        );
        let cases: [Case; 9] = [
            (
                "a lone word is scored from its start",
                |f| f.term("common"),
                &[Skip, Postings, Freqs, Norms],
                4,
            ),
            (
                "a short list has no skip entries",
                |f| f.term("w77"),
                &[Postings, Freqs, Norms],
                3,
            ),
            (
                "one required clause is that clause alone",
                |f| {
                    Query::Bool(BoolQuery {
                        must: vec![f.term("common")],
                        ..BoolQuery::default()
                    })
                },
                &[Skip, Postings, Freqs, Norms],
                4,
            ),
            (
                // `w77` (4 documents) leads: its postings; `common` is moved to its candidates: its skip entries.
                "a conjunction leads with its cheapest word",
                |f| {
                    Query::Bool(BoolQuery {
                        must: vec![f.term("common"), f.term("w77")],
                        ..BoolQuery::default()
                    })
                },
                &[Postings, Skip, Norms],
                3,
            ),
            (
                "a disjunction scores every clause from its start",
                |f| {
                    Query::Bool(BoolQuery {
                        should: vec![f.term("common"), f.term("w77")],
                        ..BoolQuery::default()
                    })
                },
                &[Skip, Postings, Freqs, Norms],
                // skip, postings and freqs of `common`; postings and freqs of `w77`; the field's norms once.
                6,
            ),
            (
                "a phrase reads its terms' positions",
                |f| {
                    Query::Phrase(PhraseQuery {
                        field: f.field,
                        terms: vec![
                            PhraseTerm {
                                term: "common".into(),
                                position: 0,
                            },
                            PhraseTerm {
                                term: "w77".into(),
                                position: 1,
                            },
                        ],
                    })
                },
                &[Skip, Postings, Freqs, Positions, Norms],
                // `common`: skip, postings, freqs, positions; `w77`: postings, freqs, positions; the norms once.
                8,
            ),
            (
                "an exclusion is moved to the candidates",
                |f| {
                    Query::Bool(BoolQuery {
                        must: vec![f.term("common")],
                        must_not: vec![f.term("w77")],
                        ..BoolQuery::default()
                    })
                },
                &[Skip, Postings, Freqs, Norms],
                // `common` alone and scored; `w77`'s one postings block.
                5,
            ),
            (
                "a segment that lacks a required word is asked for nothing",
                |f| {
                    Query::Bool(BoolQuery {
                        must: vec![f.term("common"), f.term("onlya")],
                        ..BoolQuery::default()
                    })
                },
                &[],
                0,
            ),
            (
                "a word the segment lacks is asked for nothing",
                |f| f.term("onlya"),
                &[],
                0,
            ),
        ];
        for (what, query, expected, ranges) in cases {
            let f = fixture(true);
            let plan = f.plan(&query(&f));
            let (asked, n) = f.asked(&plan, 1);
            assert_eq!(asked, set(expected), "{what}");
            assert_eq!(n, ranges, "{what}");
        }
        // The first segment has `onlya` in every document: there both words are present, `w77` leads, and something
        // is asked for.
        let f = fixture(true);
        let plan = f.plan(&Query::Bool(BoolQuery {
            must: vec![f.term("w77"), f.term("onlya")],
            ..BoolQuery::default()
        }));
        assert_eq!(f.asked(&plan, 0).0, set(&[Postings, Skip, Norms]));
        assert_eq!(f.asked(&plan, 1), (BTreeSet::new(), 0));
    }

    /// The clauses beside a required one, nested `bool`s, a boost and an expansion: what the relaxation steps and the
    /// request's filters build (a step after L0 is its query `must` and the earlier steps `must_not`).
    #[test]
    fn the_walk_follows_optional_nested_and_scaled_clauses() {
        let bool_of =
            |must: Vec<Query>, should: Vec<Query>, must_not: Vec<Query>, at_least: u32| {
                Query::Bool(BoolQuery {
                    must,
                    should,
                    must_not,
                    minimum_should_match: at_least,
                    ..BoolQuery::default()
                })
            };
        // (what, the query, the sections asked of segment 1, how many ranges)
        type Case<'a> = (
            &'static str,
            &'a dyn Fn(&Fixture) -> Query,
            &'static [SectionKind],
            usize,
        );
        let cases: [Case<'_>; 7] = [
            (
                // `common` is walked from its start and scored: skip, postings, freqs; `w77` is moved to its
                // matches: its one postings block; the norms once.
                "one required clause with an optional one is scored from its start",
                &|f| bool_of(vec![f.term("common")], vec![f.term("w77")], vec![], 0),
                &[Skip, Postings, Freqs, Norms],
                5,
            ),
            (
                // `w77` leads (postings); `common` (skip) and the optional `w3` (postings) are moved to it.
                "the optional clauses of a conjunction are moved to its candidates",
                &|f| {
                    bool_of(
                        vec![f.term("common"), f.term("w77")],
                        vec![f.term("w3")],
                        vec![],
                        0,
                    )
                },
                &[Skip, Postings, Norms],
                4,
            ),
            (
                // With a `minimum_should_match` the optional clauses are a required one: `common` leads a
                // conjunction (skip, postings), and nothing scores from its start.
                "a minimum_should_match makes the optional clauses required",
                &|f| {
                    bool_of(
                        vec![f.term("common")],
                        vec![f.term("w77"), f.term("w3")],
                        vec![],
                        1,
                    )
                },
                &[Skip, Postings, Norms],
                5,
            ),
            (
                // A relaxation step: the earlier step, a conjunction, excluded. Its words are all moved.
                "an excluded conjunction is moved to the candidates, every word of it",
                &|f| {
                    let earlier = bool_of(vec![f.term("w77"), f.term("w3")], vec![], vec![], 0);
                    bool_of(vec![f.term("common")], vec![], vec![earlier], 0)
                },
                &[Skip, Postings, Freqs, Norms],
                6,
            ),
            (
                "an excluded disjunction too",
                &|f| {
                    let earlier = bool_of(vec![], vec![f.term("w77"), f.term("w3")], vec![], 0);
                    bool_of(vec![f.term("common")], vec![], vec![earlier], 0)
                },
                &[Skip, Postings, Freqs, Norms],
                6,
            ),
            (
                "a conjunction nested in a conjunction is moved, not led",
                &|f| {
                    let inner = bool_of(vec![f.term("common"), f.term("w3")], vec![], vec![], 0);
                    bool_of(vec![f.term("w77"), inner], vec![], vec![], 0)
                },
                // `w77` leads (postings, norms); inside, `common` (skip) and `w3` (postings) are both moved.
                &[Skip, Postings, Norms],
                4,
            ),
            (
                "a boosted word is the word",
                &|f| {
                    Query::Boost(crate::query::BoostQuery {
                        query: Box::new(f.term("common")),
                        boost: 2.0,
                    })
                },
                &[Skip, Postings, Freqs, Norms],
                4,
            ),
        ];
        for (what, query, expected, ranges) in cases {
            let f = fixture(true);
            let plan = f.plan(&query(&f));
            let (asked, n) = f.asked(&plan, 1);
            assert_eq!(asked, set(expected), "{what}");
            assert_eq!(n, ranges, "{what}");
        }
        // A prefix expanded over the views' terms: every kept term is a scored clause of a disjunction, found by the
        // infos its lookup read, and the field's norms are asked for once however many terms were kept.
        let f = fixture(true);
        let view = crate::view::SegmentView::new(&f.segments[1].0, None);
        let prefix = Query::Prefix(crate::query::PrefixQuery {
            field: f.field,
            prefix: "w7".into(),
            max_expansions: 50,
        });
        let plan = SearchPlan::with_terms(&prefix, &f.schema, &f.stats, &view).unwrap();
        let (segment, rec) = &f.segments[1];
        rec.take();
        plan.advise(segment);
        let (_, hints) = split(&rec.take());
        assert_eq!(
            kinds(segment, f.field.get(), &hints),
            set(&[Postings, Freqs, Norms])
        );
        let norms = segment
            .sections()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == Norms)
            .unwrap();
        let in_norms =
            |r: &std::ops::Range<u64>| norms.offset <= r.start && r.end <= norms.offset + norms.len;
        assert_eq!(
            hints.iter().filter(|r| in_norms(r)).count(),
            1,
            "the norms once"
        );
        // `w7` and `w70`..`w79`: eleven terms, a postings and a freqs block each.
        assert_eq!(hints.len(), 11 * 2 + 1);
    }

    /// A segment the plan's infos do not cover (another snapshot's, or another open of the same bytes) is asked for
    /// nothing: its offsets are not the plan's to name.
    #[test]
    fn a_segment_the_plan_does_not_cover_is_asked_for_nothing() {
        let f = fixture(true);
        let plan = f.plan(&f.term("common"));
        let (other, rec) = segment(&f.schema, 9, "z", 600, "");
        other.terms(f.field).unwrap();
        plan.advise(&other);
        assert_eq!(rec.take(), []);
    }
}
