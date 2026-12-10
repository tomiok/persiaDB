//! L3's step (SPEC §7.6, ROADMAP 8.2.3), as built from a query: which terms it expands and how.
//!
//! Invariants:
//! 1. The last term is expanded from [`LAST_MIN_LEN`] characters (ROADMAP 8.1.20); every other term only from
//!    [`MIN_LEN`] characters, both counted on the analyzed term.
//! 2. Excluded clauses, phrases, `field:` clauses, filters and the terms of fields `expands` rejects (not `text`, or
//!    stacking tokens) stay exact; a step that expands nothing is not built.
//! 3. An expanded `combined` matches its exact fields or a prefix per expanded field, boosted by the field's weight;
//!    every prefix keeps [`DEFAULT_MAX_EXPANSIONS`].
//! 4. A compiled query's step states L0's text; a programmatic one's none. The level reads no statistics.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // Tests: inputs are fixed.

use std::ops::Bound;

use persia_analysis::AnalyzerRegistry;

use super::*;
use crate::query::{
    BoolQuery, BoostQuery, CombinedQuery, DefaultFields, Filter, FilterValue, QueryCompiler,
    QueryLimits, TermQuery, WeightedTerm,
};
use crate::schema::{
    AnalyzerRef, CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use crate::stats::StatisticsProvider;

/// `title` (standard, weight 2), `body` (`en`: `running` is `run`), `brand` (keyword), `n` (i64).
fn schema() -> CollectionSchema {
    SchemaBuilder::new("c")
        .field(
            "title",
            FieldKind::Text(TextOptions {
                boost: 2.0,
                ..TextOptions::default()
            }),
        )
        .field(
            "body",
            FieldKind::Text(TextOptions {
                analyzer: AnalyzerRef::builtin("en").unwrap(),
                ..TextOptions::default()
            }),
        )
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .field("n", FieldKind::I64 { stored: false })
        .build()
        .unwrap()
}

fn id(schema: &CollectionSchema, name: &str) -> FieldId {
    schema.field(name).unwrap().id()
}

fn compile(schema: &CollectionSchema, text: &str) -> Compiled {
    QueryCompiler::new(schema, &AnalyzerRegistry::builtin())
        .unwrap()
        .compile(text, &DefaultFields::all(schema), &QueryLimits::default())
}

/// A provider L3 never reads: planning expands its prefixes.
struct NoStats;

impl StatisticsProvider for NoStats {
    fn doc_count(&self) -> u64 {
        panic!("L3 reads no statistics")
    }
    fn field(&self, _: FieldId) -> crate::stats::FieldTotals {
        panic!("L3 reads no statistics")
    }
    fn df(&self, _: FieldId, _: &[u8]) -> Result<u64, ReadError> {
        panic!("L3 reads no statistics")
    }
}

/// `text` fields and their schema boost: the ones the search lets L3 expand when no analyzer stacks tokens.
fn text_fields(schema: &CollectionSchema) -> impl Fn(FieldId) -> Option<f64> + '_ {
    |f| match schema.field_by_id(f).map(crate::schema::Field::kind) {
        Some(FieldKind::Text(o)) => Some(o.boost),
        _ => None,
    }
}

fn step_of(
    query: &Query,
    compiled: Option<&Compiled>,
    expands: &dyn Fn(FieldId) -> Option<f64>,
) -> Option<Step> {
    let input = LevelInput::new(query, compiled, &NoStats).expanding(expands);
    let mut steps = Prefix.steps(&input).unwrap();
    assert!(steps.len() <= 1, "one step at most: {steps:?}");
    steps.pop()
}

fn step(schema: &CollectionSchema, text: &str) -> Option<Step> {
    let compiled = compile(schema, text);
    step_of(compiled.query(), Some(&compiled), &text_fields(schema))
}

fn prefix_of(field: FieldId, p: &str) -> Query {
    Query::Prefix(PrefixQuery {
        field,
        prefix: p.into(),
        max_expansions: DEFAULT_MAX_EXPANSIONS,
    })
}

fn boosted(query: Query, boost: f64) -> Query {
    Query::Boost(BoostQuery {
        query: Box::new(query),
        boost,
    })
}

/// A word over `title` and `body`, both expanded. A `prefix` scores with its field's schema boost (`title`: 2), so
/// the default fields' weights, which are those boosts, add none.
fn both(schema: &CollectionSchema, title: &str, body: &str) -> Query {
    Query::Bool(BoolQuery {
        should: vec![
            prefix_of(id(schema, "body"), body),
            prefix_of(id(schema, "title"), title),
        ],
        ..BoolQuery::default()
    })
}

fn must(query: &Query) -> &[Query] {
    match query {
        Query::Bool(b) => &b.must,
        other => panic!("not a bool: {other:?}"),
    }
}

#[test]
fn the_last_term_is_expanded_from_two_characters_and_the_others_from_three() {
    let schema = schema();
    // `ab` is last: expanded at 2 characters. `tv` is not last: kept at 2. `red` is 3: expanded.
    let s = step(&schema, "tv red ab").unwrap();
    assert_eq!(s.applied, "prefix");
    assert_eq!(s.effective.as_deref(), Some("tv red ab"));
    let compiled = compile(&schema, "tv red ab");
    let parts = must(&s.query);
    assert_eq!(parts[0], compiled.parts(0).unwrap()[0]);
    assert_eq!(parts[1], both(&schema, "red", "red"));
    assert_eq!(parts[2], both(&schema, "ab", "ab"));
    // Only short terms, none last: nothing is expanded, so no step.
    assert_eq!(step(&schema, "tv \"ab cd\"").map(|s| s.query), None);
    // A one-character last term stays exact (ROADMAP 8.1.20): `red` alone is expanded, and with no other term of 3
    // characters there is no step.
    let s = step(&schema, "tv red a").unwrap();
    let compiled = compile(&schema, "tv red a");
    let parts = must(&s.query);
    assert_eq!(parts[1], both(&schema, "red", "red"));
    assert_eq!(parts[2], compiled.parts(2).unwrap()[0]);
    assert_eq!(step(&schema, "tv a").map(|s| s.query), None);
    assert_eq!(step(&schema, "a").map(|s| s.query), None);
    // Counted in characters: `ñ` is one character in 2 bytes, so it stays exact; `ñu` (2) is expanded.
    assert_eq!(step(&schema, "ñ").map(|s| s.query), None);
    assert_eq!(
        step(&schema, "ñu").unwrap().query,
        both(&schema, "ñu", "nu")
    );
}

#[test]
fn the_length_is_the_analyzed_terms_in_characters() {
    let schema = schema();
    // `Ñus` analyzes to `ñus` in `title`: 3 characters (4 bytes); `en` folds it to `nus`. Under `en`, `going` stems to
    // `go` (2): `body` keeps it exact while `title`, which keeps `going`, is expanded.
    let s = step(&schema, "Ñus going x").unwrap();
    let parts = must(&s.query);
    assert_eq!(parts[0], both(&schema, "ñus", "nus"));
    // `ñu` is 2 characters in 3 bytes: kept exact when it is not last.
    let compiled = compile(&schema, "ñu tv");
    let s = step(&schema, "ñu tv").unwrap();
    assert_eq!(must(&s.query)[0], compiled.parts(0).unwrap()[0]);
    assert_eq!(must(&s.query)[1], both(&schema, "tv", "tv"));
    let body = id(&schema, "body");
    let exact_body = Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field: body,
            term: "go".into(),
            weight: 1.0,
        }],
    });
    assert_eq!(
        parts[1],
        Query::Bool(BoolQuery {
            should: vec![exact_body, prefix_of(id(&schema, "title"), "going")],
            ..BoolQuery::default()
        })
    );
}

#[test]
fn excluded_clauses_phrases_and_field_clauses_stay_exact() {
    let schema = schema();
    let text = "running -shoes \"red hat\" title:boots brand:Acme";
    let compiled = compile(&schema, text);
    let s = step(&schema, text).unwrap();
    let Query::Bool(b) = &s.query else { panic!() };
    // `running` is expanded (`run` in `body`), and nothing else.
    assert_eq!(b.must[0], both(&schema, "running", "run"));
    assert_eq!(&b.must[1..], &must(compiled.query())[1..]);
    assert_eq!(b.must_not, compiled.root().unwrap().must_not);
    // A quoted single word compiles as a word, and stays exact as a phrase.
    assert_eq!(step(&schema, "tv \"sho\"").map(|s| s.query), None);
    // The last clause is a `field:` clause: no word is the last term, so a short word before it stays exact.
    assert_eq!(step(&schema, "ab title:boots").map(|s| s.query), None);
    // An excluded last clause is no term: the last required one is.
    let s = step(&schema, "ab -cd").unwrap();
    assert_eq!(must(&s.query)[0], both(&schema, "ab", "ab"));
}

#[test]
fn fields_it_may_not_expand_stay_exact() {
    let schema = schema();
    let title = id(&schema, "title");
    let compiled = compile(&schema, "red shoes");
    // As for a field whose analyzer stacks tokens: `title` stays exact, `body` is expanded.
    let not_title = |f: FieldId| text_fields(&schema)(f).filter(|_| f != title);
    let s = step_of(compiled.query(), Some(&compiled), &not_title).unwrap();
    let exact = |t: &str| {
        Query::Combined(CombinedQuery {
            fields: vec![WeightedTerm {
                field: title,
                term: t.into(),
                weight: 2.0,
            }],
        })
    };
    let open = |b: &str, t: &str| {
        Query::Bool(BoolQuery {
            should: vec![exact(t), prefix_of(id(&schema, "body"), b)],
            ..BoolQuery::default()
        })
    };
    assert_eq!(must(&s.query), [open("red", "red"), open("shoe", "shoes")]);
    // No field it may expand: no step.
    assert_eq!(step_of(compiled.query(), Some(&compiled), &|_| None), None);
}

#[test]
fn a_filter_stays_on_the_step() {
    let schema = schema();
    let filter = Filter::Range {
        field: id(&schema, "n"),
        lower: Bound::Included(FilterValue::I64(1)),
        upper: Bound::Unbounded,
    };
    // One word: the compiled query is its one part, wrapped by the filter (ROADMAP 8.1.17).
    let compiled = compile(&schema, "sho").with_filter([filter.clone()]);
    let s = step_of(compiled.query(), Some(&compiled), &text_fields(&schema)).unwrap();
    let Query::Bool(b) = &s.query else { panic!() };
    assert_eq!(b.must, [both(&schema, "sho", "sho")]);
    assert_eq!(b.filter, [filter]);
    // Without a filter, the step is the expanded word itself.
    assert_eq!(
        step(&schema, "sho").unwrap().query,
        both(&schema, "sho", "sho")
    );
}

#[test]
fn a_programmatic_query_expands_its_root_must_terms_the_last_one_last() {
    let schema = schema();
    let (title, brand) = (id(&schema, "title"), id(&schema, "brand"));
    let term = |field: FieldId, t: &str| {
        Query::Term(TermQuery {
            field,
            term: t.into(),
        })
    };
    let excluded = term(title, "used");
    let query = Query::Bool(BoolQuery {
        must: vec![
            term(title, "ab"),
            term(brand, "acme"),
            term(title, "red"),
            term(title, "xy"),
        ],
        must_not: vec![excluded.clone()],
        ..BoolQuery::default()
    });
    let s = step_of(&query, None, &text_fields(&schema)).unwrap();
    assert_eq!(s.effective, None);
    let Query::Bool(b) = &s.query else { panic!() };
    // `ab` is short and not last; `acme` is a keyword; `red` is 3; `xy` is last, of 2.
    assert_eq!(
        b.must,
        [
            term(title, "ab"),
            term(brand, "acme"),
            prefix_of(title, "red"),
            prefix_of(title, "xy")
        ]
    );
    assert_eq!(b.must_not, [excluded]);
    // A term alone is its own last term, expanded from 2 characters; a root with `should` clauses is not relaxed.
    assert_eq!(
        step_of(&term(title, "xy"), None, &text_fields(&schema))
            .unwrap()
            .query,
        prefix_of(title, "xy")
    );
    assert_eq!(
        step_of(&term(title, "x"), None, &text_fields(&schema)),
        None
    );
    let any = Query::Bool(BoolQuery {
        should: vec![term(title, "red")],
        must: vec![term(title, "red")],
        ..BoolQuery::default()
    });
    assert_eq!(step_of(&any, None, &text_fields(&schema)), None);
    // A boost keeps its weight around what it expands.
    let boosted_red = boosted(term(title, "red"), 3.0);
    assert_eq!(
        step_of(&boosted_red, None, &text_fields(&schema))
            .unwrap()
            .query,
        boosted(prefix_of(title, "red"), 3.0)
    );
}

#[test]
fn of_a_word_the_fields_split_apart_each_fields_last_token_is_last() {
    let schema = SchemaBuilder::new("c")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field(
            "sku",
            FieldKind::Text(TextOptions {
                analyzer: AnalyzerRef::builtin("whitespace").unwrap(),
                ..TextOptions::default()
            }),
        )
        .build()
        .unwrap();
    let (title, sku) = (id(&schema, "title"), id(&schema, "sku"));
    // `e-ma`: `sku` keeps `e-ma` (its one token, last), `title` gives `e` (short, not last) and `ma` (last).
    let s = step(&schema, "e-ma").unwrap();
    let combined = |field: FieldId, t: &str| {
        Query::Combined(CombinedQuery {
            fields: vec![WeightedTerm {
                field,
                term: t.into(),
                weight: 1.0,
            }],
        })
    };
    assert_eq!(
        s.query,
        Query::Bool(BoolQuery {
            should: vec![
                prefix_of(sku, "e-ma"),
                Query::Bool(BoolQuery {
                    must: vec![combined(title, "e"), prefix_of(title, "ma")],
                    ..BoolQuery::default()
                }),
            ],
            ..BoolQuery::default()
        })
    );
}

#[test]
fn a_fields_weight_scales_a_prefix_by_its_ratio_to_the_schema_boost() {
    // A `prefix` scores with the schema boost as its field weight (SPEC §7.2): `title^5` over `title`'s boost 2 is a
    // ratio of 2.5, and `body` keeps its boost, so no boost. Ratios cap at a boost's 1000 (`title^1000` over 0.5).
    let schema = schema();
    let fields = DefaultFields::parse(&schema, &["title^5", "body"]).unwrap();
    let compiled = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())
        .unwrap()
        .compile("sho", &fields, &QueryLimits::default());
    let s = step_of(compiled.query(), Some(&compiled), &text_fields(&schema)).unwrap();
    assert_eq!(
        s.query,
        Query::Bool(BoolQuery {
            // In the order `fields` gives them.
            should: vec![
                boosted(prefix_of(id(&schema, "title"), "sho"), 2.5),
                prefix_of(id(&schema, "body"), "sho"),
            ],
            ..BoolQuery::default()
        })
    );
    let half = |f: FieldId| text_fields(&schema)(f).map(|_| 0.5);
    let fields = DefaultFields::parse(&schema, &["title^1000"]).unwrap();
    let compiled = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())
        .unwrap()
        .compile("sho", &fields, &QueryLimits::default());
    let s = step_of(compiled.query(), Some(&compiled), &half).unwrap();
    assert_eq!(
        s.query,
        boosted(prefix_of(id(&schema, "title"), "sho"), 1000.0)
    );
    // A boost in range is a valid query.
    s.query.validate(&schema, &QueryLimits::default()).unwrap();
}

#[test]
fn a_ratio_that_rounds_to_zero_keeps_the_smallest_boost() {
    // The least positive weight over `title`'s boost 2 underflows the ratio to 0. A boost of 0 is invalid
    // (SPEC §7.1: `0 < w ≤ 1000`), not the full schema boost, so the ratio is clamped to the least positive
    // `f64` (`f64::from_bits(1)`) and the prefix keeps that boost.
    let schema = schema();
    let tiny = f64::from_bits(1);
    assert_eq!(tiny / 2.0, 0.0, "the ratio this test is about");
    let query = Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field: id(&schema, "title"),
            term: "sho".into(),
            weight: tiny,
        }],
    });
    query.validate(&schema, &QueryLimits::default()).unwrap();
    let s = step_of(&query, None, &text_fields(&schema)).unwrap();
    assert_eq!(
        s.query,
        boosted(prefix_of(id(&schema, "title"), "sho"), tiny)
    );
    s.query.validate(&schema, &QueryLimits::default()).unwrap();
}

#[test]
fn an_exclusion_added_to_the_root_stays_excluded() {
    // As at L2: the root's `must_not` is kept whole, an exclusion a caller added beside the excluded clauses too.
    let schema = schema();
    let added = Query::Term(TermQuery {
        field: id(&schema, "brand"),
        term: "acme".into(),
    });
    let compiled = crate::relax::tests::with_root(compile(&schema, "red sho -blue"), |root| {
        root.must_not.push(added.clone());
    });
    let Query::Bool(root) = compiled.query() else {
        panic!()
    };
    let want = root.must_not.clone();
    let s = step_of(compiled.query(), Some(&compiled), &text_fields(&schema)).unwrap();
    let Query::Bool(b) = &s.query else { panic!() };
    assert_eq!(b.must_not, want);
    assert_eq!(b.must_not.last(), Some(&added));
}

/// Every step L3 builds for `text`, with or without L2 before it.
fn steps(schema: &CollectionSchema, text: &str, drops_terms: bool) -> Vec<Step> {
    let compiled = compile(schema, text);
    let expands = text_fields(schema);
    let input = LevelInput::new(compiled.query(), Some(&compiled), &NoStats)
        .expanding(&expands)
        .dropping(drops_terms);
    Prefix.steps(&input).unwrap()
}

/// The prefixes of every `prefix` in `query`, in query order.
fn prefixes(query: &Query) -> Vec<String> {
    match query {
        Query::Prefix(p) => vec![p.prefix.clone()],
        Query::Bool(b) => b
            .must
            .iter()
            .chain(&b.should)
            .chain(&b.must_not)
            .flat_map(prefixes)
            .collect(),
        Query::Boost(b) => prefixes(&b.query),
        _ => Vec::new(),
    }
}

/// ROADMAP 8.2.7: without L2 before it, L3 expands the last term alone first when another term is expanded too; after
/// L2, whose one-term rung takes every match of that step, it builds its one step.
#[test]
fn without_l2_the_last_term_alone_is_expanded_first() {
    let s = schema();
    let built = steps(&s, "running sho", false);
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["prefix:last", "prefix"]);
    // `body` (`en`) holds `run`, `title` keeps `running`: exact in the tier step, expanded in the next.
    assert_eq!(prefixes(&built[0].query), ["sho", "sho"]);
    assert_eq!(prefixes(&built[1].query), ["run", "running", "sho", "sho"]);
    assert!(
        built
            .iter()
            .all(|s| s.effective.as_deref() == Some("running sho"))
    );
    // After L2: one step.
    let after = steps(&s, "running sho", true);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0], built[1]);
    // Only the last term is expanded (`sh` has 2 characters): the two steps would be equal, so one.
    assert_eq!(steps(&s, "sh ru", false).len(), 1);
    // One word is the last term: one step.
    assert_eq!(steps(&s, "sho", false).len(), 1);
}

/// An OR group's part as the compiler builds it (SPEC §7.1.1): `bool { should: [operands], minimum_should_match: 1 }`.
fn group(should: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        should,
        minimum_should_match: 1,
        ..BoolQuery::default()
    })
}

/// The `should` clauses of L0's OR group at the root's `must` position `index` (the query itself when it is the group).
fn operands(compiled: &Compiled, index: usize) -> Vec<Query> {
    match &compiled.parts(index).unwrap()[0] {
        Query::Bool(b) => b.should.clone(),
        other => panic!("not a group: {other:?}"),
    }
}

/// SPEC §7.6 L3 (ROADMAP 10.1.70): a group stays a group, each word operand expanded in place as a word clause is, and
/// only the last operand of a group that is the last clause holds the last term (`red OR blu` completes `blu`).
#[test]
fn a_groups_word_operands_are_expanded_in_place_the_last_operand_last() {
    let schema = schema();
    // `red` (3) and `blu` (3) are both expanded; the step is the group itself, still `minimum_should_match` 1.
    let s = step(&schema, "red OR blu").unwrap();
    assert_eq!(
        s.query,
        group(vec![
            both(&schema, "red", "red"),
            both(&schema, "blu", "blu")
        ])
    );
    assert_eq!(s.effective.as_deref(), Some("red OR blu"));
    // `cd` (2) is the last operand: the last term. `ab` (2) is not, though the group is the last clause: its `should`
    // clauses are other words, not one word's readings over the fields, so it stays exact.
    let compiled = compile(&schema, "ab OR cd");
    let exact = operands(&compiled, 0);
    assert_eq!(
        step(&schema, "ab OR cd").unwrap().query,
        group(vec![exact[0].clone(), both(&schema, "cd", "cd")])
    );
    // A group before another clause holds no last term: `bl` (2) stays exact, `red` (3) is expanded, and `shoes` is
    // the last term (`shoe` under `en`).
    let compiled = compile(&schema, "red OR bl shoes");
    let exact = operands(&compiled, 0);
    let s = step(&schema, "red OR bl shoes").unwrap();
    assert_eq!(
        must(&s.query),
        [
            group(vec![both(&schema, "red", "red"), exact[1].clone()]),
            both(&schema, "shoes", "shoe"),
        ]
    );
    // The last operand's last part is the last term: `e-ma` is `e` and `ma`, a `bool` requiring both; `ma` (2) is
    // expanded and `e` (1) stays exact.
    let compiled = compile(&schema, "red OR e-ma");
    let Query::Bool(split) = &operands(&compiled, 0)[1] else {
        panic!("a split operand is a bool requiring its parts")
    };
    assert_eq!(split.must.len(), 2);
    assert_eq!(
        step(&schema, "red OR e-ma").unwrap().query,
        group(vec![
            both(&schema, "red", "red"),
            Query::Bool(BoolQuery {
                must: vec![split.must[0].clone(), both(&schema, "ma", "ma")],
                ..BoolQuery::default()
            }),
        ])
    );
}

/// SPEC §7.6 L3: a group's phrase and `field:` operands ask for their text exactly and stay exact; a `field:` last
/// operand holds no last term.
#[test]
fn a_groups_phrase_and_field_operands_stay_exact() {
    let schema = schema();
    let text = "\"red hat\" OR title:blue OR sho";
    let compiled = compile(&schema, text);
    let exact = operands(&compiled, 0);
    assert_eq!(exact.len(), 3);
    assert_eq!(
        step(&schema, text).unwrap().query,
        group(vec![
            exact[0].clone(),
            exact[1].clone(),
            both(&schema, "sho", "sho")
        ])
    );
    // No word operand: no step.
    assert_eq!(
        step(&schema, "\"red hat\" OR title:blue").map(|s| s.query),
        None
    );
    // The last operand is a `field:` clause: `ab` (2) is not the last term and stays exact, so nothing is expanded.
    assert_eq!(step(&schema, "ab OR title:blue").map(|s| s.query), None);
}

/// SPEC §7.6 tier step `prefix:last` (ROADMAP 8.2.7, 10.1.70): of a query that is one group, L2 builds no step, so L3
/// expands the last operand alone first, then every operand it may.
#[test]
fn a_group_gets_the_tier_step_expanding_its_last_operand_alone() {
    let s = schema();
    let compiled = compile(&s, "red OR blu");
    let exact = operands(&compiled, 0);
    let built = steps(&s, "red OR blu", false);
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["prefix:last", "prefix"]);
    assert_eq!(
        built[0].query,
        group(vec![exact[0].clone(), both(&s, "blu", "blu")])
    );
    assert_eq!(
        built[1].query,
        group(vec![both(&s, "red", "red"), both(&s, "blu", "blu")])
    );
}

/// SPEC §7.6 L3: a phrase operand of one token compiles as a word (SPEC §7.1.1, a `combined`), yet it asks for its text
/// exactly and stays exact, also as the last operand, which then holds no last term.
#[test]
fn a_groups_phrase_operand_of_one_token_stays_exact() {
    let s = schema();
    // `"blu"` is the last operand but a phrase: no last term; `red` (3) alone is expanded, so there is no tier step.
    let compiled = compile(&s, "red OR \"blu\"");
    let exact = operands(&compiled, 0);
    assert!(matches!(exact[1], Query::Combined(_)), "{:?}", exact[1]);
    let built = steps(&s, "red OR \"blu\"", false);
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["prefix"]);
    assert_eq!(
        built[0].query,
        group(vec![both(&s, "red", "red"), exact[1].clone()])
    );
    // As the first operand it stays exact too: `red` alone is expanded, as the last term.
    let compiled = compile(&s, "\"blu\" OR red");
    let exact = operands(&compiled, 0);
    let built = steps(&s, "\"blu\" OR red", false);
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["prefix"]);
    assert_eq!(
        built[0].query,
        group(vec![exact[0].clone(), both(&s, "red", "red")])
    );
}
