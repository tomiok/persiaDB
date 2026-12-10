//! OR groups through the relaxation cascade (SPEC §7.1.1, §7.6, ROADMAP 10.1.70, ADR-0074): a group is one required
//! clause to every level.
//!
//! Invariants:
//! 1. L1 keeps a group as it is beside the runs it expands (a group ends a run).
//! 2. L2 keeps or drops a group whole, as one term whose IDF is the largest of its operands' that some document holds; a
//!    query whose one required clause is a group builds no L2 step.
//! 3. L3 and L4 rewrite a group's word operands in place; the last term is the last operand's, only when the group is
//!    the last clause. `prefix:last` and `fuzzy:1` tier a group as they tier word clauses.
//! 4. L4 corrects a word operand of one token, never a phrase or `field:` operand: `corrected` names it as written,
//!    `effective` replaces it inside its group.
//! 5. L5 of a query that is one group selects every document the request's filters and exclusions keep; L6 keeps the
//!    group and drops the soft filter alone.
//!
//! Every expected outcome below is worked out by hand from the SPEC for the documents given.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, missing_docs)] // Tests: inputs are fixed.

use std::sync::Arc;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{
    Database, DatabaseOptions, Execution, ManualClock, RelaxedResults, SearchRequest, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::query::{DefaultFields, Filter, QueryCompiler, QueryLimits};
use persia_engine::relax::{FallbackOrder, RelaxLevel, RelaxOptions, RelaxPlan};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, Fallback, FieldKind, FilterRelaxation, KeywordOptions, Level,
    Levels, RelaxationConfig, SchemaBuilder, TextOptions,
};
use persia_engine::search::{Projection, Pruning};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

/// `body` (text, under `analyzer`) and `tag` (keyword), with the collection's `synonyms`.
fn schema(analyzer: &str, synonyms: &[&[&str]]) -> CollectionSchema {
    SchemaBuilder::new("c")
        .field(
            "body",
            FieldKind::Text(
                TextOptions::default().analyzer(AnalyzerRef::builtin(analyzer).unwrap()),
            ),
        )
        .field("tag", FieldKind::Keyword(KeywordOptions::default()))
        .synonyms(
            synonyms
                .iter()
                .map(|g| g.iter().map(|&t| t.to_owned()).collect())
                .collect(),
        )
        .build()
        .unwrap()
}

/// `docs` as `d0`, `d1`, ... in that order, each a `body` and a `tag`; a commit after the first half, so the levels
/// read a segment and the memtable.
fn database(schema: CollectionSchema, docs: &[(&str, &str)]) -> Database<SimFile> {
    let (body, tag) = (
        schema.field("body").unwrap().id(),
        schema.field("tag").unwrap().id(),
    );
    let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default()).unwrap();
    db.create_collection(schema).unwrap();
    for (i, (text, t)) in docs.iter().enumerate() {
        let doc = Document::new(format!("d{i}"))
            .with(body, Value::String((*text).into()))
            .with(tag, Value::String((*t).into()));
        db.put("c", &doc, Durability::Buffered).unwrap();
        if i + 1 == docs.len() / 2 {
            db.commit().unwrap();
        }
    }
    db
}

/// A plan of L0, then `levels`, then L5 when `fallback`, then L6 when `last_resort`; every step runs (the most
/// `min_results` there is).
fn plan(levels: Vec<Level>, fallback: bool, last_resort: bool) -> RelaxPlan {
    let options = RelaxOptions {
        min_results: Some(*RelaxationConfig::MIN_RESULTS.end()),
        levels: Some(Levels::Custom(levels)),
        fallback: Some(if fallback {
            Fallback::StaticRank
        } else {
            Fallback::None
        }),
        filters: Some(if last_resort {
            FilterRelaxation::LastResort
        } else {
            FilterRelaxation::Never
        }),
        ..RelaxOptions::default()
    };
    RelaxPlan::new(&RelaxationConfig::default(), &options).unwrap()
}

fn exec() -> Execution {
    Execution::new(Pruning::default())
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)))
}

/// A filter on `tag` (SPEC §7.1.2).
fn tag_is(db: &Database<SimFile>, value: &str) -> Filter {
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    Filter::from_json(
        &format!(r#"{{"term": ["tag", "{value}"]}}"#),
        c.schema(),
        &QueryLimits::default(),
    )
    .unwrap()
}

/// `text` searched under `relax`, with a hard `filter` and a `soft` one when given.
fn search(
    db: &Database<SimFile>,
    text: &str,
    relax: &RelaxPlan,
    filter: Option<Filter>,
    soft: Option<Filter>,
) -> RelaxedResults {
    let snapshot = db.snapshot();
    let c = snapshot.collection("c").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let compiled = QueryCompiler::new(c.schema(), &AnalyzerRegistry::builtin())
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
        .with_filter(filter)
        .with_soft_filter(soft);
    let request = SearchRequest {
        limit: 1000,
        projection: Projection::None,
        ..SearchRequest::default()
    };
    views
        .search_relaxed(&compiled, &request, relax, &exec())
        .unwrap()
}

/// Each hit's step and id, in page order.
fn hits(out: &RelaxedResults) -> Vec<(usize, String)> {
    out.hits
        .iter()
        .map(|h| (h.step, h.hit.document.id().to_owned()))
        .collect()
}

/// The ids of the hits of `step`, sorted: for a step whose hits tie or whose order is not the point.
fn ids_of(out: &RelaxedResults, step: usize) -> Vec<String> {
    let mut ids: Vec<String> = hits(out)
        .into_iter()
        .filter(|(s, _)| *s == step)
        .map(|(_, id)| id)
        .collect();
    ids.sort();
    ids
}

/// The corrections of `out`, as `(original, corrected)` pairs.
fn corrected(out: &RelaxedResults) -> Vec<(&str, &str)> {
    out.relaxation
        .corrected
        .iter()
        .map(|c| (c.original.as_str(), c.corrected.as_str()))
        .collect()
}

/// SPEC §7.6 L1: a group ends a run and stays an ordinary required clause; a synonym term inside a group is not
/// expanded, so a query whose only such term is an operand skips L1.
#[test]
fn l1_keeps_a_group_beside_the_runs_it_expands() {
    let docs = [
        ("television red", "x"),
        ("television green", "x"),
        ("tv blue", "x"),
        ("television blue", "x"),
    ];
    let db = database(schema("standard", &[&["tv", "television"]]), &docs);
    let relax = plan(vec![Level::Synonyms], false, false);
    // L0 requires `tv` and one of `red`, `blue`: d2. L1 requires `tv` or `television`, and still the group: d0, d3,
    // never d1 (`green`).
    let out = search(&db, "tv red OR blue", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Synonyms);
    assert_eq!(r.applied, ["synonyms"]);
    assert_eq!(r.effective.as_deref(), Some("tv red OR blue"));
    assert_eq!(ids_of(&out, 0), ["d2"]);
    assert_eq!(ids_of(&out, 1), ["d0", "d3"]);
    assert_eq!(out.hits.len(), 3);
    // `tv` as an operand is in no run: no L1 step, L0's hits alone (d0 by `red`, d2 by `tv`).
    let out = search(&db, "red OR tv", &relax, None, None);
    assert_eq!(out.relaxation.level, RelaxLevel::Exact);
    assert_eq!(out.relaxation.applied, Vec::<String>::new());
    assert_eq!(ids_of(&out, 0), ["d0", "d2"]);
    assert_eq!(out.hits.len(), 2);
}

/// SPEC §7.6 L2: beside a word, a group is one of two terms, kept or dropped whole. `red` is in two documents, each
/// operand in one, so the group (IDF of a `df` 1 operand) is the more important: the one step's `effective` is the
/// group's whole span.
#[test]
fn l2_keeps_or_drops_a_group_whole() {
    let docs = [
        ("red hat", "x"),
        ("blue shoes", "x"),
        ("green boots", "x"),
        ("yellow sock", "x"),
        ("red cap", "x"),
    ];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::DropTerms], false, false);
    // No document holds `red` beside `shoes` or `boots`: L0 is empty. Two terms: one step, of count 1.
    let out = search(&db, "red shoes OR boots", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::DropTerms);
    assert_eq!(r.applied, ["drop_terms:75%"]);
    assert_eq!(r.effective.as_deref(), Some("shoes OR boots"));
    assert_eq!(ids_of(&out, 1), ["d0", "d1", "d2", "d4"]);
    assert_eq!(out.hits.len(), 4);
    // A query whose one required clause is a group has one term: L2 builds no step, also beside an exclusion.
    for (text, want) in [
        ("shoes OR boots", vec!["d1", "d2"]),
        ("shoes OR boots -blue", vec!["d2"]),
    ] {
        let out = search(&db, text, &relax, None, None);
        assert_eq!(out.relaxation.level, RelaxLevel::Exact, "{text}");
        assert_eq!(out.relaxation.applied, Vec::<String>::new(), "{text}");
        assert_eq!(ids_of(&out, 0), want, "{text}");
        assert_eq!(out.hits.len(), want.len(), "{text}");
    }
}

/// SPEC §7.6 L2 (ROADMAP 10.1.70): a group's IDF is the largest of its operands' that some document holds. `adidsa` is
/// in no document; by the largest IDF of all operands it would make the group the most important term and the rung's
/// `effective` would be `nike OR adidsa`. By `nike` (in four documents) the rare `shoes` is the more important.
#[test]
fn l2_weighs_a_group_by_the_operands_documents_hold() {
    let docs = [
        ("shoes red", "x"),
        ("nike cap", "x"),
        ("nike hat", "x"),
        ("nike sock", "x"),
        ("nike bag", "x"),
    ];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::DropTerms], false, false);
    let out = search(&db, "shoes nike OR adidsa", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.applied, ["drop_terms:75%"]);
    assert_eq!(r.effective.as_deref(), Some("shoes"));
    assert_eq!(ids_of(&out, 1), ["d0", "d1", "d2", "d3", "d4"]);
}

/// SPEC §7.6 L3 and its tier step (ROADMAP 8.2.7, 10.1.70): `red OR blu` completes `blu` (the last operand, from 2
/// characters) alone first, then `red` too (3 characters): a document holding `blue` ranks above one holding
/// `reddish`, as `prefix:last` took it first. L2 builds no step for a query that is one group, so the tier step is
/// built with L2 in the plan too; beside a word, L2's one-term rung comes first and the tier step is not built.
#[test]
fn l3_completes_the_last_operand_first() {
    let docs = [
        ("red", "x"),
        ("reddish", "x"),
        ("blue", "x"),
        ("green", "x"),
    ];
    let db = database(schema("standard", &[]), &docs);
    for levels in [vec![Level::Prefix], vec![Level::DropTerms, Level::Prefix]] {
        let relax = plan(levels.clone(), false, false);
        let out = search(&db, "red OR blu", &relax, None, None);
        let r = &out.relaxation;
        assert_eq!(r.level, RelaxLevel::Prefix, "{levels:?}");
        assert_eq!(r.applied, ["prefix:last", "prefix"], "{levels:?}");
        assert_eq!(r.effective.as_deref(), Some("red OR blu"), "{levels:?}");
        assert_eq!(
            hits(&out),
            [(0, "d0".into()), (1, "d2".into()), (2, "d1".into())],
            "{levels:?}"
        );
    }
    // L0 is empty (no `shoes`, no `blu`); L2's one rung takes d0 by `red`; L3 builds its one step, which adds nothing.
    let docs = [("red blue", "x"), ("blue", "x"), ("green", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::DropTerms, Level::Prefix], false, false);
    let out = search(&db, "red shoes OR blu", &relax, None, None);
    assert_eq!(out.relaxation.applied, ["drop_terms:75%", "prefix"]);
    assert_eq!(hits(&out), [(1, "d0".into())]);
}

/// SPEC §7.6 L3: a group before another clause holds no last term. `bl` (2 characters, not last) stays exact, so
/// `black` is never matched; `red` (3) is completed; `shoes`, the last word, is completed in both steps.
#[test]
fn l3_the_last_term_is_a_groups_only_when_it_is_the_last_clause() {
    let docs = [
        ("bl shoes", "x"),
        ("black shoes", "x"),
        ("reddish shoestring", "x"),
        ("red shoestring", "x"),
    ];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Prefix], false, false);
    let out = search(&db, "red OR bl shoes", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.applied, ["prefix:last", "prefix"]);
    assert_eq!(r.effective.as_deref(), Some("red OR bl shoes"));
    // L0: d0. `prefix:last` (`shoes` completed alone): d3. `prefix` (`red` too): d2.
    assert_eq!(
        hits(&out),
        [(0, "d0".into()), (1, "d3".into()), (2, "d2".into())]
    );
}

/// SPEC §7.6 L3: a group's phrase and `field:` operands ask for their text exactly and are not completed, a phrase of
/// one token too (compiled as a word, SPEC §7.1.1), which as the last operand holds no last term.
#[test]
fn l3_leaves_phrase_and_field_operands_exact() {
    let docs = [
        ("blue hats", "x"),
        ("acm", "x"),
        ("acmeish", "x"),
        ("sock", "x"),
        ("socks", "y"),
    ];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Prefix], false, false);
    // `"blue hat"` matches no `hats`, `body:acm` (3 characters) no `acmeish`; `soc` (last) completes to `sock` and
    // `socks`. Only the last term is expanded: one step.
    let out = search(&db, "\"blue hat\" OR body:acm OR soc", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Prefix);
    assert_eq!(r.applied, ["prefix"]);
    assert_eq!(ids_of(&out, 0), ["d1"]);
    assert_eq!(ids_of(&out, 1), ["d3", "d4"]);
    assert_eq!(out.hits.len(), 3);
    // `"blu"` is the last operand but a phrase: no last term, and `blue` is never matched; `red` (3) is completed.
    let docs = [("red", "x"), ("reddish", "x"), ("blue", "x")];
    let db = database(schema("standard", &[]), &docs);
    let out = search(&db, "red OR \"blu\"", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.applied, ["prefix"]);
    assert_eq!(hits(&out), [(0, "d0".into()), (1, "d1".into())]);
}

/// SPEC §7.6 L4 `corrected` and `effective` (ROADMAP 10.1.70): a word operand of one token no document holds is
/// corrected; `effective` replaces its bytes inside the group's text, the other operand as written.
#[test]
fn l4_corrects_an_operand_inside_its_group() {
    let docs = [("shoes", "x"), ("sandals", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Fuzzy], false, false);
    let out = search(&db, "shoez OR boots", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Fuzzy);
    assert_eq!(r.applied, ["fuzzy"]);
    assert_eq!(corrected(&out), [("shoez", "shoes")]);
    assert_eq!(r.effective.as_deref(), Some("shoes OR boots"));
    assert_eq!(hits(&out), [(1, "d0".into())]);
}

/// SPEC §7.6 L4 (ROADMAP 10.1.70): of a group with one operand left (`the` is an `en` stopword), `corrected` names
/// that operand's text, and `effective` replaces it inside the group's span. The correction is the term as the index
/// holds it: `shoes` stems to `shoe` under `en`.
#[test]
fn l4_corrects_the_one_operand_left_inside_the_groups_text() {
    let docs = [("shoes", "x"), ("sandals", "x")];
    let db = database(schema("en", &[]), &docs);
    let relax = plan(vec![Level::Fuzzy], false, false);
    let out = search(&db, "shoez OR the", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.applied, ["fuzzy"]);
    assert_eq!(corrected(&out), [("shoez", "shoe")]);
    assert_eq!(r.effective.as_deref(), Some("shoe OR the"));
    assert_eq!(hits(&out), [(1, "d0".into())]);
}

/// SPEC §7.6 L4 `corrected`: only a word operand is corrected. A phrase operand (of one token, compiled as a word) and
/// a `field:` operand stay exact and are not reported, though a term within their distance is held.
#[test]
fn l4_corrects_no_phrase_or_field_operand() {
    let docs = [("shoes", "x"), ("boots", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Fuzzy], false, false);
    for (text, effective) in [
        ("\"shoez\" OR bootz", "\"shoez\" OR boots"),
        ("body:shoez OR bootz", "body:shoez OR boots"),
    ] {
        let out = search(&db, text, &relax, None, None);
        let r = &out.relaxation;
        assert_eq!(r.applied, ["fuzzy"], "{text}");
        assert_eq!(corrected(&out), [("bootz", "boots")], "{text}");
        assert_eq!(r.effective.as_deref(), Some(effective), "{text}");
        assert_eq!(hits(&out), [(1, "d1".into())], "{text}");
    }
}

/// SPEC §7.6 L4: an operand of several tokens is matched fuzzily per token, but neither corrected nor rewritten in
/// `effective`.
#[test]
fn l4_fuzzes_but_does_not_correct_an_operand_of_several_tokens() {
    let docs = [("e mail", "x"), ("sandals", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Fuzzy], false, false);
    // `mial` is one transposition from `mail`; `e` (1 character) stays exact.
    let out = search(&db, "e-mial OR boots", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.applied, ["fuzzy"]);
    assert_eq!(corrected(&out), []);
    assert_eq!(r.effective.as_deref(), Some("e-mial OR boots"));
    assert_eq!(hits(&out), [(1, "d0".into())]);
}

/// SPEC §7.6 tier step `fuzzy:1` (ROADMAP 8.2.7, 10.1.70): operands of 8 characters take two edits, so L4 first
/// searches them within one. `keyboard` is one edit from `keyboarx`, `notebuuk` two from `notebokk`: the first is
/// `fuzzy:1`'s, the second `fuzzy`'s, which is the hit step and names both corrections.
#[test]
fn l4_tiers_a_groups_long_operands_within_one_edit_first() {
    let docs = [("keyboard", "x"), ("notebuuk", "x"), ("laptop", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(vec![Level::Fuzzy], false, false);
    let out = search(&db, "keyboarx OR notebokk", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Fuzzy);
    assert_eq!(r.applied, ["fuzzy:1", "fuzzy"]);
    assert_eq!(hits(&out), [(1, "d0".into()), (2, "d1".into())]);
    assert_eq!(
        corrected(&out),
        [("keyboarx", "keyboard"), ("notebokk", "notebuuk")]
    );
    assert_eq!(r.effective.as_deref(), Some("keyboard OR notebuuk"));
}

/// SPEC §7.6 L5 (ROADMAP 10.1.70): a query that is one group is the group's `bool`, so L5 selects every document the
/// request's filters and exclusions keep, newest first without a static rank.
#[test]
fn l5_of_a_lone_group_selects_what_the_filters_keep() {
    let docs = [("a1", "x"), ("b1", "y"), ("c1", "x"), ("d1", "x")];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(Vec::new(), true, false);
    let out = search(&db, "zzz OR qqq", &relax, None, None);
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Fallback);
    assert_eq!(r.applied, ["fallback"]);
    assert_eq!(r.effective.as_deref(), Some(""));
    assert_eq!(r.fallback, Some(FallbackOrder::Recency));
    assert_eq!(
        hits(&out),
        [
            (1, "d3".into()),
            (1, "d2".into()),
            (1, "d1".into()),
            (1, "d0".into())
        ]
    );
    // Under a filter, beside an exclusion.
    let filter = tag_is(&db, "x");
    let out = search(&db, "zzz OR qqq -c1", &relax, Some(filter), None);
    assert_eq!(out.relaxation.effective.as_deref(), Some("-c1"));
    assert_eq!(hits(&out), [(1, "d3".into()), (1, "d0".into())]);
}

/// SPEC §7.6 L6 (ROADMAP 10.1.70): the filter step drops the soft filter and keeps the group.
#[test]
fn l6_keeps_the_group_and_drops_the_soft_filter() {
    let docs = [
        ("red", "y"),
        ("blue", "x"),
        ("green", "x"),
        ("red blue", "z"),
    ];
    let db = database(schema("standard", &[]), &docs);
    let relax = plan(Vec::new(), false, true);
    let soft = tag_is(&db, "x");
    // L0: the group under `tag: x`, d1. L6: the group alone, d0 and d3; never d2 (`green`).
    let out = search(&db, "red OR blue", &relax, None, Some(soft));
    let r = &out.relaxation;
    assert_eq!(r.level, RelaxLevel::Filters);
    assert_eq!(r.applied, ["filters"]);
    assert_eq!(ids_of(&out, 0), ["d1"]);
    assert_eq!(ids_of(&out, 1), ["d0", "d3"]);
    assert_eq!(out.hits.len(), 3);
}
