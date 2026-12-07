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
//! The walk follows the matchers `plan::build` makes. A lone word and a disjunction's clause are walked from their
//! start and scored ([`ListsAhead::Scored`]). A conjunction leads with its cheapest required clause in the segment
//! ([`ListsAhead::Lead`]) and moves the others, its optional clauses and its exclusions to that one's candidates
//! ([`ListsAhead::Probe`]); it reads nothing in a segment that lacks a required word. A phrase reads its terms'
//! positions ([`ListsAhead::Phrase`]). Filters, the proximity bonus and `match_all` are not asked for: what they
//! read depends on the candidates.

use super::plan::{Node, SearchPlan};
use crate::segment::{ListsAhead, Segment, TermInfo};
use crate::stats::TermInfos;

impl SearchPlan {
    /// Asks `segment` for the first blocks of the lists this plan's matcher over it is about to read, as hints:
    /// nothing is read, nothing fails, and a segment the plan's infos do not cover (another snapshot's) or one held
    /// in memory is asked for nothing.
    pub(crate) fn advise(&self, segment: &Segment) {
        walk(self.root(), segment, ListsAhead::Scored);
    }
}

/// The hint for `node` read as `lists`: how the clause above it walks it.
fn walk(node: &Node, segment: &Segment, lists: ListsAhead) {
    match node {
        Node::Word { terms, known, .. } => {
            for ((field, _, text), known) in terms.iter().zip(known) {
                let Some(info) = info_in(known.as_ref(), segment) else {
                    continue;
                };
                segment.advise_lists(*field, info, lists);
                // Once per conjunction, by the clause that leads it: its words mostly share a field.
                if *text && lists != ListsAhead::Probe {
                    segment.advise_norms(*field);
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
            segment.advise_norms(*field);
        }
        Node::Bool {
            must,
            should,
            must_not,
            ..
        } => {
            if must.iter().any(|clause| df_in(clause, segment) == Some(0)) {
                return;
            }
            // A candidate of something else is probed, whatever the clause is by itself.
            let probed = lists == ListsAhead::Probe;
            match must.as_slice() {
                [] => {
                    let each = if probed {
                        ListsAhead::Probe
                    } else {
                        ListsAhead::Scored
                    };
                    for clause in should {
                        walk(clause, segment, each);
                    }
                }
                // One required clause and nothing beside it is that clause alone.
                [only] if should.is_empty() && !probed => walk(only, segment, ListsAhead::Scored),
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
                        walk(clause, segment, how);
                    }
                    for clause in should {
                        walk(clause, segment, ListsAhead::Probe);
                    }
                }
            }
            for clause in must_not {
                walk(clause, segment, ListsAhead::Probe);
            }
        }
        Node::Scaled(inner, _) => walk(inner, segment, lists),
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

    /// A plan tells once whether a read missed the block cache while it was made or since the plan before it: the
    /// first search takes it. A plan made while every read finds its block cached, a clone taken after, and a
    /// provider without a block cache say no.
    #[test]
    fn a_plan_tells_once_whether_reads_were_missing() {
        let f = fixture(true);
        let plan = f.plan(&f.term("w77"));
        let before = plan.clone();
        assert!(plan.take_read_ahead());
        assert!(!plan.take_read_ahead());
        assert!(!plan.clone().take_read_ahead());
        assert!(before.take_read_ahead(), "a clone made before has its own");
        assert!(!f.plan(&f.term("w77")).take_read_ahead(), "cached lookups");
        // A term the statistics have not met, whose record is in a block the cache holds: nothing missed.
        f.forget();
        assert!(!f.plan(&f.term("w78")).take_read_ahead());
        assert!(f.segments.iter().all(|(_, rec)| rec.take().is_empty()));
        // A provider that reads no block cache never asks.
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
        assert!(!plan.take_read_ahead());
        // And its plan, which carries no infos, asks a segment for nothing.
        f.forget();
        plan.advise(&f.segments[0].0);
        assert_eq!(f.segments[0].1.take(), []);
    }

    /// A plan made after a read missed the block cache (the searches before it were reading from the disk) asks for
    /// its terms' records in every segment before it reads the first; one made while nothing misses asks for none
    /// until a read of its own lookup misses.
    #[test]
    fn a_plan_made_after_a_miss_asks_for_its_records_before_its_first_read() {
        let f = fixture(true);
        // The open's own reads (the record blocks it checks) missed: the first plan hears of them.
        assert!(f.plan(&f.term("w77")).take_read_ahead());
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
        // Nothing has missed since that plan was made: the next one's lookup asks only once one of its reads
        // misses, so its first segment is read with no hint and the later ones are asked for.
        assert!(
            f.plan(&f.term("w10")).take_read_ahead(),
            "its planning missed"
        );
        let logs: Vec<_> = f.segments.iter().map(|(_, rec)| rec.take()).collect();
        assert!(
            logs[0].iter().all(|e| matches!(e, Event::Read(_))) && !logs[0].is_empty(),
            "{:?}",
            logs[0]
        );
        assert!(matches!(logs[1][0], Event::Advise(_)) && matches!(logs[2][0], Event::Advise(_)));
        // That plan's search then reads from the disk (here, a hit's id): the plan after it hears of it, and asks
        // before it reads anything.
        assert_eq!(f.segments[0].0.id_of(5).unwrap(), "a0005");
        f.forget();
        assert!(f.plan(&f.term("w140")).take_read_ahead());
        assert!(matches!(f.segments[0].1.take()[0], Event::Advise(_)));
        // The statistics ask for nothing when they are not told of a miss: a lookup outside a plan reads as before.
        f.forget();
        assert!(!f.stats.take_missed() && !f.stats.take_missed());
        assert_eq!(f.stats.df(f.field, b"w77").unwrap(), 12);
        assert!(
            f.segments.iter().all(|(_, rec)| rec.take().is_empty()),
            "kept by the statistics"
        );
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
                // skip, postings, freqs and norms of `common`; postings, freqs and norms again of `w77`.
                7,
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
