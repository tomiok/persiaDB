//! L4 `fuzzy` (SPEC §7.6, ROADMAP 8.2.4): the query with its words also matching the terms within a few edits.
//!
//! One step, listed as `fuzzy`, built from L0's query (after a tier step `fuzzy:1` within one edit when a term may
//! take two, ROADMAP 8.2.7): every term of at least [`MIN_LEN`] characters becomes a `fuzzy`
//! query of [`DEFAULT_MAX_EXPANSIONS`] terms at the distance its length allows ([`distance`]), which planning expands
//! over the views' terms (each segment's FST intersected with the automaton, SPEC §7.1) and keeps the fewest edits
//! first, then by collection `df`.
//! The terms rewritten are L3's ([`super::words`]): words of the user text (word operands of an OR group included,
//! ROADMAP 10.1.70), in `text` fields whose analyzer does not stack tokens. Excluded clauses, phrases and `field:`
//! clauses stay exact, as they ask for their text exactly; so do a stacking field's terms, whose grams would add their
//! scores together.

use core::cmp::Reverse;
use core::ops::{Bound, Range};

use super::words::Words;
use super::{Correction, LevelInput, LevelTransform, Step};
use crate::query::{ClauseKind, Compiled, DEFAULT_MAX_EXPANSIONS, FuzzyQuery, Query};
use crate::schema::FieldId;
use crate::search::{Expansion, expand};
use crate::segment::ReadError;

/// The fewest characters (Unicode scalar values of the analyzed term) L4 matches fuzzily (SPEC §7.6): a shorter term
/// is one edit from too many others to say much.
pub(crate) const MIN_LEN: usize = 4;

/// The fewest characters of a term L4 matches within two edits; shorter ones from [`MIN_LEN`] get one (SPEC §7.6).
pub(crate) const TWO_EDITS_LEN: usize = 8;

/// The edit distance L4 matches `term` within (SPEC §7.6): none below [`MIN_LEN`] characters, 1 up to 7, and 2 from
/// [`TWO_EDITS_LEN`]. Characters are Unicode scalar values of the analyzed term, as L3 counts them: `café` is 4.
pub(crate) fn distance(term: &str) -> Option<u8> {
    match term.chars().take(TWO_EDITS_LEN).count() {
        TWO_EDITS_LEN => Some(2),
        n if n >= MIN_LEN => Some(1),
        _ => None,
    }
}

/// L4 `fuzzy` (SPEC §7.6, ROADMAP 8.2.4, ADR-0042).
///
/// A term is a field's analyzed term of a word, as at L3 ([`super::words`]). One of a `text` field whose analyzer does
/// not stack tokens, and of at least [`MIN_LEN`] characters, becomes a `fuzzy` of [`DEFAULT_MAX_EXPANSIONS`] at its
/// [`distance`]; the query's other clauses, exclusions and filters stay as they are. A rewritten `combined` becomes a
/// `bool` of `should` clauses, its exact fields as one `combined` and a `fuzzy` per rewritten field, each boosted by
/// its `fields` weight's ratio to the schema boost when they differ. A step that rewrites nothing is not built.
#[derive(Debug)]
pub(crate) struct Fuzzy;

impl LevelTransform for Fuzzy {
    /// The tier step within one edit (`fuzzy:1`, ROADMAP 8.2.7, ADR-0046), when a term is long enough for two edits
    /// and capping it changes the query, then the step at each term's own distance (`fuzzy`). The queries are compared
    /// before either step's corrections are looked for, so a query without such a term walks the terms once.
    fn steps(&self, input: &LevelInput<'_>) -> Result<Vec<Step>, ReadError> {
        let Some(full) = query(input, TWO_EDITS) else {
            return Ok(Vec::new());
        };
        let mut steps = Vec::with_capacity(2);
        if let Some(near) = query(input, 1).filter(|near| *near != full) {
            steps.push(step(input, near, 1)?);
        }
        steps.push(step(input, full, TWO_EDITS)?);
        Ok(steps)
    }

    /// The tier steps are nested (ROADMAP 8.2.12): `fuzzy:1` is `fuzzy` with every distance capped at 1, and a `fuzzy`
    /// keeps its terms fewest edits first (SPEC §7.1), so each capped `fuzzy` keeps only terms the uncapped one keeps.
    /// Every other clause, `must_not` and `filter` is the same in both, so `fuzzy` matches every document `fuzzy:1`
    /// matches, and the later steps exclude only `fuzzy`. Both count alike against the limits: one `fuzzy` of
    /// [`DEFAULT_MAX_EXPANSIONS`] per rewritten term, at distance 1 or 2 alike.
    fn nested(&self) -> bool {
        true
    }
}

/// The most edits L4 allows: [`distance`] of a term of [`TWO_EDITS_LEN`] characters or more.
const TWO_EDITS: u8 = 2;

/// L4's query with every term's distance capped at `max` (SPEC §7.6, ROADMAP 8.2.7); `None` when it rewrites no term.
fn query(input: &LevelInput<'_>, max: u8) -> Option<Query> {
    let leaf = |field: FieldId, term: &str, _last: bool| {
        capped(term, max).map(|distance| fuzzy(field, term, distance))
    };
    let words = Words {
        expands: input.expands,
        leaf: &leaf,
    };
    match input.compiled {
        Some(compiled) => words.of_compiled(compiled),
        None => words.of_query(input.original),
    }
}

/// The step of `query`, L4's [`query`] at `max`: listed as `fuzzy` at [`TWO_EDITS`], which caps nothing, and as
/// `fuzzy:1` at 1, its corrections found within the capped distances too.
fn step(input: &LevelInput<'_>, query: Query, max: u8) -> Result<Step, ReadError> {
    let (effective, corrected) = match input.compiled {
        Some(compiled) => {
            let found = corrections(compiled, input, max)?;
            let text = effective(compiled, &found);
            (Some(text), found.into_iter().map(|(_, _, c)| c).collect())
        }
        None => (None, Vec::new()),
    };
    let applied = if max < TWO_EDITS {
        format!("fuzzy:{max}")
    } else {
        "fuzzy".to_owned()
    };
    Ok(Step {
        query,
        applied,
        effective,
        alternatives: None,
        corrected,
    })
}

/// [`distance`] of `term`, at most `max`.
fn capped(term: &str, max: u8) -> Option<u8> {
    distance(term).map(|d| d.min(max))
}

/// A word L4 may correct (SPEC §7.6, ROADMAP 8.2.4.3, 10.1.70): the index of its clause, its bytes in L0's text, and
/// its one part.
struct Candidate<'a> {
    clause: usize,
    /// The clause's span for a word clause; an operand's for a word operand of an OR group, also of a group with one
    /// operand left ([`crate::query::CompiledClause::operands`]), whose clause's span is the group's.
    span: Range<usize>,
    part: &'a Query,
}

/// The words of `compiled` L4 may correct, in text order: each required word clause of one part, and each word operand
/// of one part of an OR group (SPEC §7.6). An operand's `should` clause is its one part unless it is a `bool` (one
/// requiring its parts, or a word the fields split apart), which [`corrections`] does not correct anyway.
fn candidates(compiled: &Compiled) -> Vec<Candidate<'_>> {
    let mut out = Vec::new();
    for (index, clause) in compiled.clauses.iter().enumerate() {
        if clause.negated {
            continue;
        }
        match (clause.kind, compiled.parts(index)) {
            (ClauseKind::Word, Some([part])) => {
                // A group with one operand left is that operand's clause, under the group's span: the word is the
                // operand's text alone.
                let span = match clause.operands.as_slice() {
                    [operand] => operand.span.clone(),
                    _ => clause.span.clone(),
                };
                out.push(Candidate {
                    clause: index,
                    span,
                    part,
                });
            }
            (ClauseKind::Or, Some([Query::Bool(group)]))
                if group.should.len() == clause.operands.len() =>
            {
                for (part, operand) in group.should.iter().zip(&clause.operands) {
                    if operand.kind == ClauseKind::Word {
                        out.push(Candidate {
                            clause: index,
                            span: operand.span.clone(),
                            part,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A correction of `compiled`'s text: the index of the corrected word's clause, the word's bytes in the text, and
/// what is reported.
type Found = (usize, Range<usize>, Correction);

/// The corrections of `compiled`'s words, each with its clause's index and the word's bytes, in text order (SPEC §7.6
/// `corrected`, ROADMAP 8.2.4.3, ADR-0042).
///
/// A word is corrected when it is a required word clause of one part (a `term`, or a `combined` over the default
/// fields: one token), or such a word operand of an OR group (ROADMAP 10.1.70), no field of it holds its term
/// (collection `df` 0, so no document does), and some field L4 rewrites has a term within the word's distance that a
/// document holds. Its correction is the term a field's `fuzzy` keeps first (SPEC §7.1: the fewest edits, then the
/// highest collection `df`, ties by bytes, ROADMAP 8.2.12), the first by that order over the fields, ties to the
/// earlier field: it is searched by the step under any cut (§7.1.3 keeps each query's first terms). A word's distance
/// is capped at `max`, as the step's `fuzzy` is (`fuzzy:1` corrects within one edit, ROADMAP 8.2.7). Each such field
/// is walked as planning walks it ([`expand`], keeping one term). Without the views' terms
/// ([`LevelInput::terms`]), nothing is corrected.
///
/// # Errors
/// A `df` or a term walk that cannot be read; an interrupt of the walk.
fn corrections(
    compiled: &Compiled,
    input: &LevelInput<'_>,
    max: u8,
) -> Result<Vec<Found>, ReadError> {
    let Some(terms) = input.terms else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for candidate in candidates(compiled) {
        let fields: Vec<(FieldId, &str)> = match candidate.part {
            Query::Term(t) => vec![(t.field, t.term.as_str())],
            Query::Combined(c) => c
                .fields
                .iter()
                .map(|f| (f.field, f.term.as_str()))
                .collect(),
            _ => continue,
        };
        // A word a document holds matched as typed: L4 widens it, but does not report it replaced.
        let mut held = false;
        for &(field, term) in &fields {
            if input.stats.df(field, term.as_bytes())? > 0 {
                held = true;
                break;
            }
        }
        if held {
            continue;
        }
        // The first by the order a `fuzzy` keeps its terms in (SPEC §7.1): the fewest edits, then the highest `df`.
        let mut best: Option<(u8, Reverse<u64>, Vec<u8>)> = None;
        for &(field, term) in &fields {
            if (input.expands)(field).is_none() || term.is_empty() {
                continue;
            }
            let Some(d) = capped(term, max) else {
                continue;
            };
            let automaton = Expansion::fuzzy(term, d);
            let all = (Bound::Unbounded, Bound::Unbounded);
            let kept = expand(field, all, &automaton, 1, terms, input.stats)?;
            if let Some((found, df)) = kept.into_iter().next()
                && df > 0
            {
                let edits = automaton.distance(&found).unwrap_or(u8::MAX);
                if best
                    .as_ref()
                    .is_none_or(|(e, top, _)| (edits, Reverse(df)) < (*e, *top))
                {
                    best = Some((edits, Reverse(df), found));
                }
            }
        }
        // Index terms of `text` fields are UTF-8; one that is not is not reported.
        if let Some((_, _, found)) = best
            && let Ok(corrected) = String::from_utf8(found)
            && let Some(original) = compiled.text.get(candidate.span.clone())
        {
            out.push((
                candidate.clause,
                candidate.span,
                Correction {
                    original: original.to_owned(),
                    corrected,
                },
            ));
        }
    }
    Ok(out)
}

/// L0's text with each corrected word replaced by its correction (SPEC §7.6 `effective`): every clause, excluded ones
/// included, in text order, one space apart, as [`Compiled::effective`] renders them. A word clause's correction
/// replaces the clause; an OR group operand's replaces the operand's bytes inside its group's text (`shoez OR boots`
/// gives `shoes OR boots`). A correction that is exactly `OR` (a field whose analyzer keeps case) is written `"OR"`, so
/// it reads as the word, not the operator (ROADMAP 10.1.70).
fn effective(compiled: &Compiled, corrections: &[Found]) -> String {
    let mut text = String::new();
    for (index, clause) in compiled.clauses.iter().enumerate() {
        if !text.is_empty() {
            text.push(' ');
        }
        let mut at = clause.span.start;
        for (_, span, c) in corrections.iter().filter(|(i, _, _)| *i == index) {
            text.push_str(compiled.text.get(at..span.start).unwrap_or(""));
            if c.corrected == "OR" {
                text.push_str("\"OR\"");
            } else {
                text.push_str(&c.corrected);
            }
            at = span.end;
        }
        text.push_str(compiled.text.get(at..clause.span.end).unwrap_or(""));
    }
    text
}

/// A `fuzzy` of `term` at `distance`, keeping [`DEFAULT_MAX_EXPANSIONS`].
fn fuzzy(field: FieldId, term: &str, distance: u8) -> Query {
    Query::Fuzzy(FuzzyQuery {
        field,
        term: term.to_owned(),
        distance,
        max_expansions: DEFAULT_MAX_EXPANSIONS,
    })
}

#[cfg(test)]
mod tests;
