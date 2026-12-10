//! L4's step (SPEC §7.6, ROADMAP 8.2.4), as built from a query: which terms it matches fuzzily, and at what distance.
//!
//! Invariants:
//! 1. The distance follows the analyzed term's length in characters (Unicode scalar values, not bytes): none below
//!    [`MIN_LEN`], 1 up to 7, 2 from [`TWO_EDITS_LEN`] (ROADMAP 8.2.4.4).
//! 2. Excluded clauses, phrases, `field:` clauses, filters and the terms of fields `expands` rejects (not `text`, or
//!    stacking tokens) stay exact; a step that rewrites nothing is not built. Unlike L3, the last term has no rule of
//!    its own.
//! 3. A rewritten `combined` matches its exact fields or a `fuzzy` per rewritten field, boosted by the ratio of the
//!    field's weight to its schema boost; every `fuzzy` keeps [`DEFAULT_MAX_EXPANSIONS`].
//! 4. A compiled query's step states L0's text; a programmatic one's none. Without the views' terms, the level reads
//!    no statistics.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // Tests: inputs are fixed.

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

/// A provider L4 never reads without the views' terms: planning expands its `fuzzy` queries.
struct NoStats;

impl StatisticsProvider for NoStats {
    fn doc_count(&self) -> u64 {
        panic!("L4 reads no statistics without the views' terms")
    }
    fn field(&self, _: FieldId) -> crate::stats::FieldTotals {
        panic!("L4 reads no statistics without the views' terms")
    }
    fn df(&self, _: FieldId, _: &[u8]) -> Result<u64, ReadError> {
        panic!("L4 reads no statistics without the views' terms")
    }
}

/// `text` fields and their schema boost: the ones the search lets L4 rewrite when no analyzer stacks tokens.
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
    let mut steps = Fuzzy.steps(&input).unwrap();
    // The tier step within one edit comes first when there is one (ROADMAP 8.2.7); the level's own step is last.
    assert!(steps.len() <= 2, "two steps at most: {steps:?}");
    if let [near, _] = steps.as_slice() {
        assert_eq!(near.applied, "fuzzy:1");
    }
    steps.pop()
}

fn step(schema: &CollectionSchema, text: &str) -> Option<Step> {
    let compiled = compile(schema, text);
    step_of(compiled.query(), Some(&compiled), &text_fields(schema))
}

fn fuzzy_of(field: FieldId, term: &str, distance: u8) -> Query {
    Query::Fuzzy(FuzzyQuery {
        field,
        term: term.into(),
        distance,
        max_expansions: DEFAULT_MAX_EXPANSIONS,
    })
}

fn exact(field: FieldId, term: &str, weight: f64) -> Query {
    Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field,
            term: term.into(),
            weight,
        }],
    })
}

fn should(clauses: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        should: clauses,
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
fn the_distance_follows_the_length_in_characters() {
    for (term, want) in [
        ("", None),
        ("abc", None),
        ("abcd", Some(1)),
        ("abcdefg", Some(1)),
        ("abcdefgh", Some(2)),
        (&"x".repeat(32 * 1024), Some(2)),
        // Characters, not bytes: 3 characters in 5 bytes, 4 in 6, 7 in 11.
        ("ñuñ", None),
        ("ñuño", Some(1)),
        ("ñuñoñuñ", Some(1)),
        ("ñuñoñuño", Some(2)),
        ("😀😀😀", None),
        ("😀😀😀😀", Some(1)),
    ] {
        assert_eq!(distance(term), want, "{term:?}");
    }
}

#[test]
fn each_field_rewrites_its_own_analyzed_term() {
    let schema = schema();
    let (title, body) = (id(&schema, "title"), id(&schema, "body"));
    // `running` is 7 characters in `title` (distance 1); `en` stems it to `run` (3), which `body` keeps exact.
    // `connections` is 11 in `title` (2) and `connect` (7) in `body` (1). `red` (3) stays exact in both.
    let s = step(&schema, "running connections red").unwrap();
    let compiled = compile(&schema, "running connections red");
    let parts = must(&s.query);
    assert_eq!(parts.len(), 3);
    assert_eq!(
        parts[0],
        should(vec![exact(body, "run", 1.0), fuzzy_of(title, "running", 1)])
    );
    assert_eq!(
        parts[1],
        should(vec![
            fuzzy_of(body, "connect", 1),
            fuzzy_of(title, "connections", 2)
        ])
    );
    assert_eq!(parts[2], compiled.parts(2).unwrap()[0]);
    assert_eq!(s.applied, "fuzzy");
    assert_eq!(s.effective.as_deref(), Some("running connections red"));
    assert!(s.alternatives.is_none());
}

#[test]
fn short_words_alone_build_no_step() {
    let schema = schema();
    assert_eq!(step(&schema, "red tv"), None);
    // L3 expands a short last word; L4 does not.
    assert_eq!(step(&schema, "w"), None);
    assert_eq!(step(&schema, ""), None);
}

#[test]
fn excluded_clauses_phrases_and_field_clauses_stay_exact() {
    let schema = schema();
    let text = "-shoes \"leather boots\" title:sandals \"slippers\" sneakers";
    let compiled = compile(&schema, text);
    let s = step(&schema, text).unwrap();
    let root = match &s.query {
        Query::Bool(b) => b,
        other => panic!("not a bool: {other:?}"),
    };
    // Every part but the last word's is as compiled, the exclusion with them.
    let original = compiled.root().unwrap();
    assert_eq!(root.must_not, original.must_not);
    let n = root.must.len();
    assert_eq!(root.must[..n - 1], original.must[..n - 1]);
    assert_ne!(root.must[n - 1], original.must[n - 1]);
    // Without the word, nothing is rewritten.
    assert_eq!(
        step(
            &schema,
            "-shoes \"leather boots\" title:sandals \"slippers\""
        ),
        None
    );
}

#[test]
fn fields_it_may_not_rewrite_stay_exact() {
    let schema = schema();
    let (title, body) = (id(&schema, "title"), id(&schema, "body"));
    // Only `title` may be rewritten (as if `body` stacked tokens): `body` stays one exact `combined`.
    let only_title = |f: FieldId| (f == title).then_some(2.0);
    let compiled = compile(&schema, "sneakers");
    let s = step_of(compiled.query(), Some(&compiled), &only_title).unwrap();
    assert_eq!(
        s.query,
        should(vec![
            exact(body, "sneaker", 1.0),
            fuzzy_of(title, "sneakers", 2)
        ])
    );
    // No field may: no step.
    let none = |_: FieldId| None;
    assert_eq!(step_of(compiled.query(), Some(&compiled), &none), None);
    // A `keyword` term of a programmatic query is an identifier: exact.
    let brand = Query::Term(TermQuery {
        field: id(&schema, "brand"),
        term: "acme corp".into(),
    });
    assert_eq!(step_of(&brand, None, &text_fields(&schema)), None);
}

#[test]
fn a_filter_stays_on_the_step() {
    let schema = schema();
    let filter = Filter::Range {
        field: id(&schema, "n"),
        lower: Bound::Included(FilterValue::I64(1)),
        upper: Bound::Unbounded,
    };
    let compiled = compile(&schema, "sneakers").with_filter([filter.clone()]);
    let s = step_of(compiled.query(), Some(&compiled), &text_fields(&schema)).unwrap();
    match &s.query {
        Query::Bool(b) => {
            assert_eq!(b.filter, [filter]);
            assert_eq!(b.must.len(), 1);
        }
        other => panic!("not a bool: {other:?}"),
    }
}

#[test]
fn a_programmatic_query_rewrites_its_root_must_terms() {
    let schema = schema();
    let title = id(&schema, "title");
    let term = |t: &str| {
        Query::Term(TermQuery {
            field: title,
            term: t.into(),
        })
    };
    let expands = text_fields(&schema);
    // A term alone.
    let s = step_of(&term("sandals"), None, &expands).unwrap();
    assert_eq!(s.query, fuzzy_of(title, "sandals", 1));
    assert_eq!(s.effective, None);
    // A root `bool`'s `must`, its `must_not` as it is; the short term stays exact.
    let root = Query::Bool(BoolQuery {
        must: vec![term("sandals"), term("red")],
        must_not: vec![term("boots")],
        ..BoolQuery::default()
    });
    let s = step_of(&root, None, &expands).unwrap();
    assert_eq!(
        s.query,
        Query::Bool(BoolQuery {
            must: vec![fuzzy_of(title, "sandals", 1), term("red")],
            must_not: vec![term("boots")],
            ..BoolQuery::default()
        })
    );
    // A root with `should` clauses is not relaxed, as at L2 and L3.
    let optional = Query::Bool(BoolQuery {
        should: vec![term("sandals")],
        ..BoolQuery::default()
    });
    assert_eq!(step_of(&optional, None, &expands), None);
    // Under a `boost`, the boost stays.
    let boosted = Query::Boost(BoostQuery {
        query: Box::new(term("sandals")),
        boost: 3.0,
    });
    let s = step_of(&boosted, None, &expands).unwrap();
    assert_eq!(
        s.query,
        Query::Boost(BoostQuery {
            query: Box::new(fuzzy_of(title, "sandals", 1)),
            boost: 3.0,
        })
    );
}

#[test]
fn a_fields_weight_scales_a_fuzzy_by_its_ratio_to_the_schema_boost() {
    let schema = schema();
    let title = id(&schema, "title");
    let fields = DefaultFields::parse(&schema, &["title^6"]).unwrap();
    let compiled = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())
        .unwrap()
        .compile("sandals", &fields, &QueryLimits::default());
    let s = step_of(compiled.query(), Some(&compiled), &text_fields(&schema)).unwrap();
    // Weight 6 over the schema boost 2.
    assert_eq!(
        s.query,
        Query::Boost(BoostQuery {
            query: Box::new(fuzzy_of(title, "sandals", 1)),
            boost: 3.0,
        })
    );
}

/// Every step L4 builds for `text`, in order.
fn steps(schema: &CollectionSchema, text: &str) -> Vec<Step> {
    let compiled = compile(schema, text);
    let expands = text_fields(schema);
    let input = LevelInput::new(compiled.query(), Some(&compiled), &NoStats).expanding(&expands);
    Fuzzy.steps(&input).unwrap()
}

/// The `(term, distance)` of every `fuzzy` in `query`, in query order.
fn fuzzies(query: &Query) -> Vec<(String, u8)> {
    match query {
        Query::Fuzzy(f) => vec![(f.term.clone(), f.distance)],
        Query::Bool(b) => b
            .must
            .iter()
            .chain(&b.should)
            .chain(&b.must_not)
            .flat_map(fuzzies)
            .collect(),
        Query::Boost(b) => fuzzies(&b.query),
        _ => Vec::new(),
    }
}

/// ROADMAP 8.2.7: a term long enough for two edits gets a tier step within one edit first, every other term at its
/// own distance; without such a term the level is its one step.
#[test]
fn a_term_of_two_edits_gets_a_tier_step_within_one_edit_first() {
    let s = schema();
    let built = steps(&s, "red zapatillas");
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["fuzzy:1", "fuzzy"]);
    // `red` stays exact in both; `zapatilla` (body, `en`) and `zapatillas` (title) are capped at 1 in the tier step.
    assert_eq!(
        fuzzies(&built[0].query),
        [("zapatilla".to_owned(), 1), ("zapatillas".to_owned(), 1)]
    );
    assert_eq!(
        fuzzies(&built[1].query),
        [("zapatilla".to_owned(), 2), ("zapatillas".to_owned(), 2)]
    );
    // Both state L0's text: without the views' terms nothing is corrected.
    assert!(
        built
            .iter()
            .all(|s| s.effective.as_deref() == Some("red zapatillas") && s.corrected.is_empty())
    );
    // Words of 4 to 7 characters take one edit already: one step.
    let built = steps(&s, "red shoes");
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].applied, "fuzzy");
    // A word that is long in one field only (`running` is 7 in `title`, `run` in `body`) is not capped either.
    assert_eq!(steps(&s, "running").len(), 1);
    // A word long only in a field L4 may not rewrite (`jumpings` is 8 in `title`, `jump` in `body`) stays exact
    // there, so capping changes nothing: one step.
    let body_only = |f: FieldId| (f == id(&s, "body")).then_some(1.0);
    let compiled = compile(&s, "jumpings");
    let input = LevelInput::new(compiled.query(), Some(&compiled), &NoStats).expanding(&body_only);
    let built = Fuzzy.steps(&input).unwrap();
    assert_eq!(built.len(), 1, "{built:?}");
    assert_eq!(built[0].applied, "fuzzy");
    assert_eq!(fuzzies(&built[0].query), [("jump".to_owned(), 1)]);
    // A `field:` clause stays exact at L4, so it alone builds no step.
    assert_eq!(steps(&s, "brand:zapatillas red").len(), 0);
}

/// SPEC §7.6 L4 (ROADMAP 10.1.70): a group stays a group (`minimum_should_match` 1), each word operand rewritten in
/// place at its own distance, its phrase and `field:` operands exact; a word too short for a `fuzzy` stays exact too.
#[test]
fn a_groups_word_operands_are_rewritten_in_place() {
    let schema = schema();
    let (title, body) = (id(&schema, "title"), id(&schema, "body"));
    let text = "shoez OR red OR \"blue hat\" OR title:bootz";
    let compiled = compile(&schema, text);
    let Query::Bool(l0) = compiled.query() else {
        panic!("a group alone is its bool")
    };
    assert_eq!(l0.should.len(), 4);
    let s = step(&schema, text).unwrap();
    assert_eq!(
        s.query,
        Query::Bool(BoolQuery {
            should: vec![
                should(vec![
                    fuzzy_of(body, "shoez", 1),
                    fuzzy_of(title, "shoez", 1)
                ]),
                l0.should[1].clone(),
                l0.should[2].clone(),
                l0.should[3].clone(),
            ],
            minimum_should_match: 1,
            ..BoolQuery::default()
        })
    );
    assert_eq!(s.effective.as_deref(), Some(text));
    // No word operand of 4 characters or more: no step.
    assert_eq!(step(&schema, "red OR title:bootz").map(|s| s.query), None);
}

/// SPEC §7.6 tier step `fuzzy:1` (ROADMAP 8.2.7, 10.1.70): an operand of 8 characters or more is capped at one edit in
/// the tier step, as a word clause is; the group is kept in both steps.
#[test]
fn a_long_operand_gets_the_tier_step_within_one_edit() {
    let s = schema();
    // Neither `keyboarx` nor `notebokk` is changed by `en`: each is 8 characters in both fields.
    let built = steps(&s, "keyboarx OR notebokk");
    let applied: Vec<&str> = built.iter().map(|s| s.applied.as_str()).collect();
    assert_eq!(applied, ["fuzzy:1", "fuzzy"]);
    let (title, body) = (id(&s, "title"), id(&s, "body"));
    let at = |d: u8| {
        Query::Bool(BoolQuery {
            should: vec![
                should(vec![
                    fuzzy_of(body, "keyboarx", d),
                    fuzzy_of(title, "keyboarx", d),
                ]),
                should(vec![
                    fuzzy_of(body, "notebokk", d),
                    fuzzy_of(title, "notebokk", d),
                ]),
            ],
            minimum_should_match: 1,
            ..BoolQuery::default()
        })
    };
    assert_eq!(built[0].query, at(1));
    assert_eq!(built[1].query, at(2));
}

/// SPEC §7.6 `effective` (ROADMAP 10.1.70): an operand's correction replaces its bytes inside its group's text, every
/// other byte of the group as written; a correction that is exactly `OR` is written `"OR"`, so it reads as the word.
#[test]
fn a_correction_replaces_its_operand_inside_the_group_and_or_is_quoted() {
    let schema = schema();
    let compiled = compile(&schema, "red shoez  OR  bootz -blue");
    let fix = |original: &str, corrected: &str| Correction {
        original: original.into(),
        corrected: corrected.into(),
    };
    // Clause 1 is the group `shoez  OR  bootz` (bytes 4..20): `shoez` at 4..9, `bootz` at 15..20.
    assert_eq!(compiled.clauses[1].span, 4..20);
    let found = [
        (1, 4..9, fix("shoez", "shoes")),
        (1, 15..20, fix("bootz", "boots")),
    ];
    assert_eq!(effective(&compiled, &found), "red shoes  OR  boots -blue");
    // A word clause's correction replaces the clause; `OR` is quoted there too.
    let found = [(0, 0..3, fix("red", "OR")), (1, 15..20, fix("bootz", "OR"))];
    assert_eq!(
        effective(&compiled, &found),
        "\"OR\" shoez  OR  \"OR\" -blue"
    );
}
