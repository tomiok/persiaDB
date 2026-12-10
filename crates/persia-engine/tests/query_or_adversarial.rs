//! Explicit `OR` in user text against adversarial input (SPEC §7.1.1, ROADMAP 10.1.70, ADR-0074): `q` is untrusted, so
//! the compiler must read any text without failing and within the limits, and every edge of the `OR` rule must hold.
//!
//! Invariants:
//! 1. `OR` is the operator only as a whole clause split at Unicode whitespace (`char::is_whitespace`): quotes glued to
//!    it, a `field:` naming no searchable field, and separators that are not whitespace (U+200B) leave it text.
//! 2. There are no parentheses: `(` and `)` are characters of their words.
//! 3. A run of thousands of `OR`s is one operator; text of `OR`s and stopwords alone is `match_all`.
//! 4. A chain of operands is kept or left out whole at the boundary of `max_clauses` and `max_terms`, and every clause
//!    after a group left out is left out too; `max_depth` keeps a lone group at depth 2 and drops what a root would push
//!    past the limit.
//! 5. The `max_text_len` cut keeps a group only whole at every byte, inside a phrase operand and inside multi-byte
//!    characters, and its look-ahead finds `OR` past the cap only when whitespace follows it.
//! 6. A request filter joins the root beside a group (a lone group is wrapped), never inside the group's `bool`.
//! 7. For any text dense in `OR`s, quotes, dashes and Unicode whitespace, under any limits: the compiled query
//!    validates, every group is one `bool { should: operands, minimum_should_match: 1 }` part, the root keeps no
//!    `should` clause, and a filter join keeps every clause's parts.
//!
//! Every expected query below is written by hand from the SPEC.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    clippy::string_slice,
    missing_docs
)] // Tests: inputs are fixed.

use std::fmt::Write as _;

use persia_analysis::AnalyzerRegistry;
use persia_engine::query::{
    BoolQuery, ClauseKind, CombinedQuery, Compiled, DefaultFields, Filter, Query, QueryCompiler,
    QueryLimits, WeightedTerm, text_within_limit,
};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use proptest::prelude::*;

/// `title` (standard, positions, boost 3), `body` (en, no positions), `brand` (keyword), `price` (f64, not searchable
/// by `field:`).
fn schema() -> CollectionSchema {
    SchemaBuilder::new("products")
        .field(
            "title",
            FieldKind::Text(TextOptions::default().positions(true).boost(3.0)),
        )
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(AnalyzerRef::builtin("en").unwrap())),
        )
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .field("price", FieldKind::F64 { stored: true })
        .build()
        .unwrap()
}

fn id(schema: &CollectionSchema, name: &str) -> FieldId {
    schema.field(name).unwrap().id()
}

fn compiler(schema: &CollectionSchema) -> QueryCompiler {
    QueryCompiler::new(schema, &AnalyzerRegistry::builtin()).unwrap()
}

fn title_only(schema: &CollectionSchema) -> DefaultFields {
    DefaultFields::parse(schema, &["title"]).unwrap()
}

fn body_only(schema: &CollectionSchema) -> DefaultFields {
    DefaultFields::parse(schema, &["body"]).unwrap()
}

/// A word over `title` alone: `(title:x^3)`.
fn w(schema: &CollectionSchema, word: &str) -> Query {
    Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field: id(schema, "title"),
            term: word.into(),
            weight: 3.0,
        }],
    })
}

/// An OR group as SPEC §7.1.1 compiles it.
fn any_of(operands: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        should: operands,
        minimum_should_match: 1,
        ..BoolQuery::default()
    })
}

fn all_of(must: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        must,
        ..BoolQuery::default()
    })
}

fn with(f: impl FnOnce(&mut QueryLimits)) -> QueryLimits {
    let mut l = QueryLimits::default();
    f(&mut l);
    l
}

/// No text cap: what the clause limits do, alone.
fn uncapped() -> QueryLimits {
    with(|l| l.max_text_len = usize::MAX)
}

/// `t:x` term, `(t:x^3)` combined, `t:"a@0 b@1"` phrase, `{+must ?should -not #filter ~msm}`, `*` match all.
fn show(schema: &CollectionSchema, q: &Query) -> String {
    let name = |f: FieldId| schema.field_by_id(f).unwrap().name().to_owned();
    match q {
        Query::Term(t) => format!("{}:{}", name(t.field), t.term),
        Query::Combined(c) => {
            let parts: Vec<String> = c
                .fields
                .iter()
                .map(|w| format!("{}:{}^{}", name(w.field), w.term, w.weight))
                .collect();
            format!("({})", parts.join("|"))
        }
        Query::Phrase(p) => {
            let mut out = format!("{}:\"", name(p.field));
            for (i, t) in p.terms.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                write!(out, "{}@{}", t.term, t.position).unwrap();
            }
            out + "\""
        }
        Query::Bool(b) => {
            let mut parts = Vec::new();
            parts.extend(b.must.iter().map(|q| format!("+{}", show(schema, q))));
            parts.extend(b.should.iter().map(|q| format!("?{}", show(schema, q))));
            parts.extend(b.must_not.iter().map(|q| format!("-{}", show(schema, q))));
            parts.extend(b.filter.iter().map(|f| format!("#{f:?}")));
            if b.minimum_should_match != 0 {
                parts.push(format!("~{}", b.minimum_should_match));
            }
            format!("{{{}}}", parts.join(" "))
        }
        Query::MatchAll => "*".to_owned(),
        other => format!("{other:?}"),
    }
}

/// Each clause as (source, kind, excluded, operands' sources).
fn views(c: &Compiled) -> Vec<(String, ClauseKind, bool, Vec<String>)> {
    c.clauses
        .iter()
        .enumerate()
        .map(|(i, clause)| {
            (
                c.source(i).unwrap().to_owned(),
                clause.kind,
                clause.negated,
                clause
                    .operands
                    .iter()
                    .map(|o| c.text[o.span.clone()].to_owned())
                    .collect(),
            )
        })
        .collect()
}

fn view(
    source: &str,
    kind: ClauseKind,
    negated: bool,
    operands: &[&str],
) -> (String, ClauseKind, bool, Vec<String>) {
    (
        source.to_owned(),
        kind,
        negated,
        operands.iter().map(|&o| o.to_owned()).collect(),
    )
}

/// Compiles `text`, checks the query validates and that `effective` recompiles to the same query and clauses (SPEC
/// §7.1.1), and returns the compilation.
fn compiled(
    schema: &CollectionSchema,
    text: &str,
    fields: &DefaultFields,
    limits: &QueryLimits,
) -> Compiled {
    let engine = compiler(schema);
    let compiled = engine.compile(text, fields, limits);
    compiled.query().validate(schema, limits).unwrap();
    let again = engine.compile(
        &compiled.effective(),
        fields,
        &QueryLimits {
            max_text_len: usize::MAX,
            ..*limits
        },
    );
    assert_eq!(
        (again.query(), again.clauses.len()),
        (compiled.query(), compiled.clauses.len()),
        "{text:?}: effective {:?}",
        compiled.effective()
    );
    compiled
}

/// Invariant 1, SPEC §7.1.1 degradation: a `"` without its closing quote is a plain character, so `"b` is a word
/// operand and `"OR` / `OR"` / `OR"b"` are words holding `or`; a closed phrase ends its clause wherever its quote
/// closes, so `"a OR "b` is the phrase `a or` and the word `b`, and `OR` inside a phrase is a word of it.
#[test]
fn quotes_beside_or_close_a_phrase_or_stay_characters() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let required = "{+(title:a^3) +(title:or^3) +(title:b^3)}";
    let group = "{?(title:a^3) ?(title:b^3) ~1}";
    let cases: &[(&str, &str)] = &[
        ("a OR \"b", group),
        ("\"a OR b", group),
        ("a \"OR b", required),
        ("a OR\" b", required),
        ("a OR\"b\"", required),
        ("a \"OR\"b", "{+(title:a^3) +(title:or^3) +(title:b^3)}"),
        ("\"a OR \"b", "{+title:\"a@0 or@1\" +(title:b^3)}"),
        ("\"a OR b\"", "title:\"a@0 or@1 b@2\""),
        (
            "a OR \"b c\" OR d",
            "{?(title:a^3) ?title:\"b@0 c@1\" ?(title:d^3) ~1}",
        ),
        // `""` has no token: left out of its group.
        ("a OR \"\"", "(title:a^3)"),
        ("a OR \"\" OR b", group),
        ("\"\" OR \"\"", "*"),
        // A lone `"` is a word without a token.
        ("a OR \" OR b", group),
        ("\" OR a", "(title:a^3)"),
    ];
    for &(text, expected) in cases {
        let c = compiled(&schema, text, &fields, &limits);
        assert_eq!(
            (show(&schema, c.query()), c.truncated),
            (expected.to_owned(), false),
            "{text:?}"
        );
    }
    // The forms: an unclosed quote's operand is a word; the clause runs from the quote.
    let c = compiled(&schema, "a OR \"b", &fields, &limits);
    assert_eq!(
        views(&c),
        [view("a OR \"b", ClauseKind::Or, false, &["a", "\"b"])]
    );
    assert_eq!(
        c.clauses[0]
            .operands
            .iter()
            .map(|o| o.kind)
            .collect::<Vec<_>>(),
        [ClauseKind::Word, ClauseKind::Word]
    );
    let c = compiled(&schema, "\"a OR \"b", &fields, &limits);
    assert_eq!(
        views(&c),
        [
            view("\"a OR \"", ClauseKind::Phrase, false, &[]),
            view("b", ClauseKind::Word, false, &[])
        ]
    );
    // A group whose one operand left is `a`: the clause is `a`'s, with the group's span, `""` inside it.
    let c = compiled(&schema, "a OR \"\"", &fields, &limits);
    assert_eq!(
        views(&c),
        [view("a OR \"\"", ClauseKind::Word, false, &["a"])]
    );
}

/// Invariant 2, SPEC §7.1.1: there are no parentheses; `(` and `)` are characters of their words, so `(a OR b) c` is
/// `a OR b c`, and `a OR (b c)` groups `a` with `(b` only.
#[test]
fn parentheses_do_not_group() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let expected = all_of(vec![
        any_of(vec![w(&schema, "a"), w(&schema, "b")]),
        w(&schema, "c"),
    ]);
    for text in ["(a OR b) c", "a OR (b c)", "a OR b c", "((a OR b)) c"] {
        let c = compiled(&schema, text, &fields, &limits);
        assert_eq!(c.query(), &expected, "{text:?}");
        assert_eq!(
            c.clauses.iter().map(|c| c.kind).collect::<Vec<_>>(),
            [ClauseKind::Or, ClauseKind::Word],
            "{text:?}"
        );
    }
    // `( OR )`: two operands without a token, so the group is left out.
    let c = compiled(&schema, "a ( OR ) b", &fields, &limits);
    assert_eq!(c.query(), &all_of(vec![w(&schema, "a"), w(&schema, "b")]));
    assert_eq!(c.effective(), "a b");
}

/// Invariant 1, SPEC §7.1.1: clauses are split at Unicode whitespace, so `OR` between any whitespace character is the
/// operator; between characters that are not whitespace (U+200B ZERO WIDTH SPACE) it is part of one word, which the
/// standard tokenizer splits into `a`, `or`, `b`, all required.
#[test]
fn or_between_any_unicode_whitespace_is_the_operator() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let group = any_of(vec![w(&schema, "a"), w(&schema, "b")]);
    for sep in [
        "\u{a0}",
        "\u{3000}",
        "\u{2028}",
        "\u{2029}",
        "\u{2003}",
        "\u{1680}",
        "\u{85}",
        "\n",
        "\r\n",
        "\u{b}",
        "\u{c}",
        " \u{a0}\t",
    ] {
        assert!(sep.chars().all(char::is_whitespace), "{sep:?}");
        let text = format!("a{sep}OR{sep}b");
        let c = compiled(&schema, &text, &fields, &limits);
        assert_eq!((c.query(), c.truncated), (&group, false), "{text:?}");
        let spans: Vec<_> = c.clauses[0]
            .operands
            .iter()
            .map(|o| o.span.clone())
            .collect();
        assert_eq!(
            (c.clauses.len(), c.clauses[0].span.clone(), spans),
            (1, 0..text.len(), vec![0..1, text.len() - 1..text.len()]),
            "{text:?}"
        );
    }
    for sep in ["\u{200b}", "\u{200b}\u{200b}"] {
        assert!(!sep.chars().any(char::is_whitespace));
        let text = format!("a{sep}OR{sep}b");
        let c = compiled(&schema, &text, &fields, &limits);
        assert_eq!(
            show(&schema, c.query()),
            "{+(title:a^3) +(title:or^3) +(title:b^3)}",
            "{text:?}"
        );
        assert_eq!(
            views(&c),
            [view(&text, ClauseKind::Word, false, &[])],
            "{text:?}"
        );
        assert_eq!(c.clauses[0].parts, 0..3);
    }
}

/// Invariant 1, SPEC §7.1.1 degradation: `field:` counts only for a searchable field and when text follows it, and `-`
/// only when text follows it. Otherwise they are characters of a word, and an `OR` beside them is read by the rule as
/// for any word: `title: OR b` groups the word `title:`, `a OR - b` has an operand `-` without a token.
#[test]
fn field_prefixes_and_dashes_beside_or() {
    // (text, query, clauses)
    type Case = (
        &'static str,
        &'static str,
        Vec<(String, ClauseKind, bool, Vec<String>)>,
    );
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let word = |s: &str| view(s, ClauseKind::Word, false, &[]);
    let cases: Vec<Case> = vec![
        (
            "a unknown:OR b",
            "{+(title:a^3) +(title:unknown:or^3) +(title:b^3)}",
            vec![word("a"), word("unknown:OR"), word("b")],
        ),
        (
            "a price:OR b",
            "{+(title:a^3) +(title:price:or^3) +(title:b^3)}",
            vec![word("a"), word("price:OR"), word("b")],
        ),
        (
            "a OR:b c",
            "{+(title:a^3) +(title:or:b^3) +(title:c^3)}",
            vec![word("a"), word("OR:b"), word("c")],
        ),
        (
            "a OR unknown:b",
            "{?(title:a^3) ?(title:unknown:b^3) ~1}",
            vec![view(
                "a OR unknown:b",
                ClauseKind::Or,
                false,
                &["a", "unknown:b"],
            )],
        ),
        (
            "a OR brand:OR",
            "{?(title:a^3) ?brand:OR ~1}",
            vec![view(
                "a OR brand:OR",
                ClauseKind::Or,
                false,
                &["a", "brand:OR"],
            )],
        ),
        (
            "a title: OR b",
            "{+(title:a^3) +{?(title:title^3) ?(title:b^3) ~1}}",
            vec![
                word("a"),
                view("title: OR b", ClauseKind::Or, false, &["title:", "b"]),
            ],
        ),
        (
            "a OR - b",
            "{+(title:a^3) +(title:b^3)}",
            vec![view("a OR -", ClauseKind::Word, false, &["a"]), word("b")],
        ),
        (
            "a - OR b",
            "{+(title:a^3) +(title:b^3)}",
            vec![word("a"), view("- OR b", ClauseKind::Word, false, &["b"])],
        ),
        (
            "-OR OR a",
            "{+(title:a^3) -(title:or^3)}",
            vec![view("-OR", ClauseKind::Word, true, &[]), word("a")],
        ),
        (
            "a OR -OR",
            "{+(title:a^3) -(title:or^3)}",
            vec![word("a"), view("-OR", ClauseKind::Word, true, &[])],
        ),
        // Between two excluded clauses `OR` joins nothing: the query is `-a -b`'s, exclusions alone.
        (
            "-a OR -b",
            "{-(title:a^3) -(title:b^3)}",
            vec![
                view("-a", ClauseKind::Word, true, &[]),
                view("-b", ClauseKind::Word, true, &[]),
            ],
        ),
    ];
    for (text, query, clauses) in cases {
        let c = compiled(&schema, text, &fields, &limits);
        assert_eq!(
            (show(&schema, c.query()), views(&c)),
            (query.to_owned(), clauses),
            "{text:?}"
        );
    }
    // `brand:OR` keeps its form inside the group: a `field:` operand.
    let c = compiled(&schema, "a OR brand:OR", &fields, &limits);
    assert_eq!(
        c.clauses[0]
            .operands
            .iter()
            .map(|o| o.kind)
            .collect::<Vec<_>>(),
        [ClauseKind::Word, ClauseKind::Field]
    );
}

/// Invariant 3, SPEC §7.1.1: text of nothing but `OR`s and stopwords (under `en`) has no clause left: `match_all`, not
/// truncated, empty `effective`. `OR` is never read as the word `or`.
#[test]
fn text_of_only_ors_and_stopwords_is_match_all() {
    let schema = schema();
    let fields = body_only(&schema);
    let limits = QueryLimits::default();
    for text in [
        "OR",
        "  OR  ",
        "OR OR",
        "OR the OR",
        "the OR an OR a",
        "OR OR OR the",
        "the OR OR",
        "OR\u{3000}OR\u{a0}OR",
        "\tOR\nthe\u{2028}OR ",
    ] {
        let c = compiled(&schema, text, &fields, &limits);
        assert_eq!(
            (
                c.query(),
                c.clauses.len(),
                c.truncated,
                c.effective().as_str()
            ),
            (&Query::MatchAll, 0, false, ""),
            "{text:?}"
        );
    }
}

/// Invariant 3, SPEC §7.1.1: several `OR`s in a row between two operands are one operator, however many. Under the
/// default 8 KiB cap the run is cut: the group does not end inside the cut, so it is left out whole.
#[test]
fn a_run_of_thousands_of_ors_is_one_operator() {
    let schema = schema();
    let fields = title_only(&schema);
    let ors = " OR".repeat(5000);
    let text = format!("a{ors} b");
    let c = compiled(&schema, &text, &fields, &uncapped());
    assert_eq!(
        (c.query(), c.truncated),
        (&any_of(vec![w(&schema, "a"), w(&schema, "b")]), false)
    );
    let spans: Vec<_> = c.clauses[0]
        .operands
        .iter()
        .map(|o| o.span.clone())
        .collect();
    assert_eq!(
        (c.clauses.len(), c.clauses[0].span.clone(), spans),
        (1, 0..text.len(), vec![0..1, text.len() - 1..text.len()])
    );
    // 15 003 bytes: past the cap.
    let c = compiled(&schema, &text, &fields, &QueryLimits::default());
    assert_eq!(
        (c.query(), c.truncated, c.text.as_str(), c.clauses.len()),
        (&Query::MatchAll, true, "", 0)
    );
    let c = compiled(
        &schema,
        &format!("x {text}"),
        &fields,
        &QueryLimits::default(),
    );
    assert_eq!(
        (c.query(), c.truncated, c.text.as_str()),
        (&w(&schema, "x"), true, "x")
    );
    // Stray at the start and alone.
    let c = compiled(&schema, &format!("{ors} a"), &fields, &uncapped());
    assert_eq!((c.query(), c.effective().as_str()), (&w(&schema, "a"), "a"));
    let c = compiled(&schema, &ors, &fields, &uncapped());
    assert_eq!((c.query(), c.truncated), (&Query::MatchAll, false));
}

/// `n` operands `a` joined by `OR`.
fn chain(n: usize) -> String {
    vec!["a"; n].join(" OR ")
}

/// Invariant 4, SPEC §7.1.1, §7.1.3: a group of `n` one-term operands takes `n + 1` clauses (its `bool` and the
/// operands) beside the root the count always includes, and `n` terms. At the boundary of each limit it is kept whole,
/// one past it left out whole, and every clause after it with it.
#[test]
fn a_long_chain_is_kept_or_left_out_whole_at_the_clause_and_term_limits() {
    let schema = schema();
    let fields = title_only(&schema);
    let a = w(&schema, "a");
    let group = |n: usize| any_of(vec![a.clone(); n]);
    // max_clauses 1024 (default): root + bool + 1022 operands.
    let limits = QueryLimits::default();
    let c = compiled(&schema, &chain(1022), &fields, &limits);
    assert_eq!((c.query(), c.truncated), (&group(1022), false));
    let c = compiled(&schema, &chain(1023), &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated, c.clauses.len()),
        (&Query::MatchAll, true, 0)
    );
    // A word after it: root + bool + 1021 + `y` is 1024.
    let y = w(&schema, "y");
    let c = compiled(&schema, &format!("{} y", chain(1021)), &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated),
        (&all_of(vec![group(1021), y.clone()]), false)
    );
    let c = compiled(&schema, &format!("{} y", chain(1022)), &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated, c.effective()),
        (&group(1022), true, chain(1022))
    );
    // A word before it fits, the group does not, and `y` after it would fit but is left out too.
    let c = compiled(&schema, &format!("x {} y", chain(1022)), &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated, c.effective().as_str()),
        (&w(&schema, "x"), true, "x")
    );
    // A chain of 3000 (14 996 bytes) is cut by the 8 KiB text cap inside it: the group does not end inside the cut, so
    // none of its operands is kept, whatever the clause limits.
    let long = chain(3000);
    let unbound = with(|l| {
        l.max_clauses = usize::MAX;
        l.max_terms = usize::MAX;
    });
    let c = compiled(&schema, &long, &fields, &unbound);
    assert_eq!(
        (c.query(), c.truncated, c.text.as_str()),
        (&Query::MatchAll, true, "")
    );
    let c = compiled(&schema, &format!("x y {long}"), &fields, &unbound);
    assert_eq!(
        (c.query(), c.truncated, c.text.as_str()),
        (&all_of(vec![w(&schema, "x"), w(&schema, "y")]), true, "x y")
    );
    // Uncapped, it is one group of 3000.
    let c = compiled(
        &schema,
        &long,
        &fields,
        &QueryLimits {
            max_text_len: usize::MAX,
            ..unbound
        },
    );
    assert_eq!((c.query(), c.truncated), (&group(3000), false));
    // max_terms 1024 with no clause limit: 1024 operands are kept, 1025 left out.
    let limits = with(|l| l.max_clauses = usize::MAX);
    let c = compiled(&schema, &chain(1024), &fields, &limits);
    assert_eq!((c.query(), c.truncated), (&group(1024), false));
    let c = compiled(&schema, &chain(1025), &fields, &limits);
    assert_eq!((c.query(), c.truncated), (&Query::MatchAll, true));
    let c = compiled(&schema, &format!("x {} y", chain(1025)), &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated, c.effective().as_str()),
        (&w(&schema, "x"), true, "x")
    );
    // Small limits, where an operand would fit: max_terms 3 keeps `x` and leaves out `a OR b OR c` (3 more).
    let limits = with(|l| l.max_terms = 3);
    let c = compiled(&schema, "x a OR b OR c", &fields, &limits);
    assert_eq!((c.query(), c.truncated), (&w(&schema, "x"), true));
    let limits = with(|l| l.max_terms = 4);
    let c = compiled(&schema, "x a OR b OR c", &fields, &limits);
    assert_eq!(
        (c.query(), c.truncated),
        (
            &all_of(vec![
                w(&schema, "x"),
                any_of(vec![w(&schema, "a"), w(&schema, "b"), w(&schema, "c")])
            ]),
            false
        )
    );
}

/// Invariant 4, SPEC §7.1.1: a query that is one group is the group's `bool`, checked at depth 1 (`a OR b` needs 2);
/// a clause beside it puts it under the root, one deeper. A group first that fits only alone is kept, and what follows
/// left out; a group after a clause that needs the root past the limit is left out.
#[test]
fn max_depth_keeps_a_lone_group_and_drops_what_a_root_pushes_too_deep() {
    let schema = schema();
    let fields = title_only(&schema);
    let depth = |d: usize| with(|l| l.max_depth = d);
    let (a, b, x) = (w(&schema, "a"), w(&schema, "b"), w(&schema, "x"));
    let group = any_of(vec![a.clone(), b.clone()]);
    // (text, max_depth, query, truncated)
    let cases: Vec<(&str, usize, Query, bool)> = vec![
        ("x a OR b", 2, x.clone(), true),
        ("x a OR b", 3, all_of(vec![x.clone(), group.clone()]), false),
        ("a OR b x", 1, Query::MatchAll, true),
        ("a OR b x", 2, group.clone(), true),
        ("a OR b x", 3, all_of(vec![group.clone(), x.clone()]), false),
        ("a OR b -x", 2, group.clone(), true),
        (
            "a OR b -x",
            3,
            Query::Bool(BoolQuery {
                must: vec![group.clone()],
                must_not: vec![x.clone()],
                ..BoolQuery::default()
            }),
            false,
        ),
        // `e-mail` is a `bool` of two words inside the group: a lone group needs 3, beside `x` 4.
        (
            "e-mail OR b x",
            3,
            any_of(vec![
                all_of(vec![w(&schema, "e"), w(&schema, "mail")]),
                b.clone(),
            ]),
            true,
        ),
        (
            "e-mail OR b x",
            4,
            all_of(vec![
                any_of(vec![
                    all_of(vec![w(&schema, "e"), w(&schema, "mail")]),
                    b.clone(),
                ]),
                x.clone(),
            ]),
            false,
        ),
        ("x e-mail OR b", 3, x.clone(), true),
    ];
    for (text, d, query, truncated) in cases {
        let c = compiled(&schema, text, &fields, &depth(d));
        assert_eq!(
            (c.query(), c.truncated),
            (&query, truncated),
            "{text:?} at depth {d}"
        );
    }
    // A phrase operand over a field with positions and one without: group > per-field `bool` > `body`'s `bool` > term
    // is depth 4 alone.
    let all = DefaultFields::all(&schema);
    let text = "\"new york\" OR boston";
    let c = compiled(&schema, text, &all, &depth(3));
    assert_eq!((c.query(), c.truncated), (&Query::MatchAll, true));
    let c = compiled(&schema, text, &all, &depth(4));
    assert_eq!(
        (show(&schema, c.query()), c.truncated),
        (
            "{?{?{+body:new +body:york} ?title:\"new@0 york@1\"} ?(body:boston^1|title:boston^3) ~1}"
                .to_owned(),
            false
        )
    );
}

/// The prefix the cut keeps at each cap from 0 to the text's length, by [`text_within_limit`].
fn kept_at_every_cap<'t>(text: &'t str, schema: &CollectionSchema) -> Vec<&'t str> {
    (0..=text.len())
        .map(|max| text_within_limit(text, max, schema))
        .collect()
}

/// `n` copies of `s`.
fn times(n: usize, s: &str) -> Vec<&str> {
    vec![s; n]
}

/// Invariant 5, SPEC §7.1.1: a cut inside a phrase operand leaves its phrase out, and with it the group it is an
/// operand of; a phrase whose closing quote lies inside the cut but which `OR` follows leaves its group out too.
#[test]
fn the_cut_inside_a_phrase_operand_leaves_its_group_out() {
    let schema = schema();
    // x a OR "b c" y: the phrase closes at byte 12.
    let text = "x a OR \"b c\" y";
    let mut want = vec!["", "x", "x"];
    want.extend(times(9, "x"));
    want.extend(times(2, "x a OR \"b c\""));
    want.push(text);
    assert_eq!(kept_at_every_cap(text, &schema), want);
    // x "b c" OR a y: the phrase is whole at 7, but `OR` follows it.
    let text = "x \"b c\" OR a y";
    let mut want = vec!["", "x", "x"];
    want.extend(times(9, "x"));
    want.extend(times(2, "x \"b c\" OR a"));
    want.push(text);
    assert_eq!(kept_at_every_cap(text, &schema), want);
    // The compiled query of each cut is that prefix's.
    let fields = title_only(&schema);
    for max in 0..=text.len() {
        let c = compiled(&schema, text, &fields, &with(|l| l.max_text_len = max));
        let kept = text_within_limit(text, max, &schema);
        let alone = compiler(&schema).compile(kept, &fields, &QueryLimits::default());
        assert_eq!(
            (c.query(), c.truncated),
            (alone.query(), max < text.len()),
            "{max}"
        );
    }
}

/// Invariant 5, SPEC §7.1.1: the cut lands on a character boundary at every byte inside multi-byte operands (2 bytes
/// `ñ`, `ú`; 3 bytes `語`) and keeps the group only once it ends inside the cut.
#[test]
fn the_cut_at_every_byte_of_multi_byte_operands_keeps_the_group_only_whole() {
    let schema = schema();
    let fields = title_only(&schema);
    // x0 _1 ñ2-3 a4 n5 d6 ú7-8 _9 O10 R11 _12 語13-15 _16 y17
    let text = "x ñandú OR 語 y";
    assert_eq!(text.len(), 18);
    let mut want = vec![""];
    want.extend(times(15, "x"));
    want.extend(times(2, "x ñandú OR 語"));
    want.push(text);
    assert_eq!(kept_at_every_cap(text, &schema), want);
    for max in 0..=text.len() {
        let c = compiled(&schema, text, &fields, &with(|l| l.max_text_len = max));
        let shown = show(&schema, c.query());
        let expected = match max {
            0 => "*",
            1..=15 => "(title:x^3)",
            16 | 17 => "{+(title:x^3) +{?(title:ñandú^3) ?(title:語^3) ~1}}",
            _ => "{+(title:x^3) +{?(title:ñandú^3) ?(title:語^3) ~1} +(title:y^3)}",
        };
        assert_eq!(
            (shown.as_str(), c.truncated),
            (expected, max < text.len()),
            "{max}"
        );
    }
    // A 4-byte operand last in a longer chain: `x a OR 😀b OR c|` with the cap inside `c` or the emoji.
    let text = "x a OR 😀b OR cc";
    for max in 0..text.len() {
        let kept = text_within_limit(text, max, &schema);
        assert!(
            ["", "x"].contains(&kept),
            "{max}: {kept:?} holds part of a group"
        );
    }
    assert_eq!(text_within_limit(text, text.len(), &schema), text);
}

/// Invariant 5, SPEC §7.1.1: the cut's look-ahead past the cap finds `OR` only as a clause, whitespace or the end of
/// the text after it; any Unicode whitespace before it counts.
#[test]
fn the_cut_look_ahead_reads_or_only_as_a_whole_clause() {
    let schema = schema();
    for (text, max, kept) in [
        // `OR` glued to a character that is not whitespace is a word: `a` is a clause of its own.
        ("x a OR\u{200b} b", 3, "x a"),
        ("x a OR\"b\"", 3, "x a"),
        ("x a ORR b", 3, "x a"),
        ("x a OR- b", 3, "x a"),
        // Whitespace of any kind on either side.
        ("x a\u{a0}OR\u{a0}b", 3, "x"),
        ("x a\u{3000}OR\u{2028}b", 3, "x"),
        ("x a\nOR", 3, "x"),
        // The cap inside a run of whitespace before `OR`.
        ("x a   OR b", 5, "x"),
        // `OR` at the very end of the text, after the cap.
        ("x a OR", 4, "x"),
    ] {
        assert_eq!(
            text_within_limit(text, max, &schema),
            kept,
            "{text:?} at {max}"
        );
    }
}

fn nike(schema: &CollectionSchema) -> Filter {
    Filter::from_json(
        r#"{"term": ["brand", "nike"]}"#,
        schema,
        &QueryLimits::default(),
    )
    .unwrap()
}

/// Invariant 6, SPEC §7.1.1 sources (ADR-0074 choice 5): a group is one `must` entry of the root, which keeps no
/// `should` and `minimum_should_match` 0, so a filter joins the root beside it; a query that is one group is wrapped,
/// the filter never added to the group's own `bool` (it would make its operands optional). The clauses keep their parts.
#[test]
fn a_filter_joins_beside_a_group_never_into_it() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let nike = nike(&schema);
    let (a, b, x) = (w(&schema, "a"), w(&schema, "b"), w(&schema, "x"));
    let group = any_of(vec![a, b]);
    // A lone group, as a hard and as a soft filter.
    for soft in [false, true] {
        let c = compiler(&schema).compile("a OR b", &fields, &limits);
        let c = if soft {
            c.with_soft_filter([nike.clone()])
        } else {
            c.with_filter([nike.clone()])
        };
        let root = BoolQuery {
            must: vec![group.clone()],
            filter: vec![nike.clone()],
            ..BoolQuery::default()
        };
        assert_eq!(c.query(), &Query::Bool(root.clone()), "soft {soft}");
        assert_eq!(c.root(), Some(&root), "soft {soft}");
        assert_eq!(c.parts(0), Some(std::slice::from_ref(&group)));
        assert_eq!(c.extra_must(), []);
        // Put back as it is, the query keeps the clauses' parts.
        let back = c.clone().with_query(c.query().clone());
        assert_eq!(back.parts(0), Some(std::slice::from_ref(&group)));
        assert_eq!(back.extra_must(), []);
    }
    // Beside a word and an exclusion: added to the root.
    let c = compiler(&schema)
        .compile("x a OR b -x", &fields, &limits)
        .with_filter([nike.clone()]);
    let root = BoolQuery {
        must: vec![x.clone(), group.clone()],
        must_not: vec![x.clone()],
        filter: vec![nike.clone()],
        ..BoolQuery::default()
    };
    assert_eq!(c.query(), &Query::Bool(root.clone()));
    assert_eq!(
        (c.parts(0), c.parts(1), c.parts(2)),
        (
            Some(std::slice::from_ref(&x)),
            Some(std::slice::from_ref(&group)),
            Some(std::slice::from_ref(&x))
        )
    );
    assert!(root.should.is_empty() && root.minimum_should_match == 0);
}

// Invariant 7: generated text dense in `OR`s.

/// Pieces of adversarial text: the operator and its decoys, quotes glued or loose, dashes, `field:` prefixes real and
/// not, stopwords, words, multi-byte text.
fn piece() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => Just("OR".to_owned()),
        1 => Just("or".to_owned()),
        1 => Just("ＯＲ".to_owned()),
        1 => Just("\"OR\"".to_owned()),
        1 => Just("-OR".to_owned()),
        1 => Just("OR\"".to_owned()),
        1 => Just("\"OR".to_owned()),
        1 => Just("title:OR".to_owned()),
        1 => Just("unknown:OR".to_owned()),
        1 => Just("brand:".to_owned()),
        1 => Just("title:".to_owned()),
        1 => Just("\"".to_owned()),
        1 => Just("\"\"".to_owned()),
        1 => Just("-".to_owned()),
        1 => Just("-—".to_owned()),
        1 => Just("(".to_owned()),
        2 => Just("the".to_owned()),
        1 => Just("e-mail".to_owned()),
        3 => "[a-d]{1,3}",
        1 => "[ñú語😀]{1,2}",
        1 => "\\PC{1,3}",
    ]
}

/// What separates two pieces: nothing (glued), or whitespace of several kinds, or U+200B, which is not whitespace.
fn separator() -> impl Strategy<Value = &'static str> {
    prop::sample::select(
        &[
            " ", " ", " ", "", "  ", "\t", "\u{a0}", "\u{3000}", "\n", "\u{200b}",
        ][..],
    )
}

fn or_dense_text() -> impl Strategy<Value = String> {
    prop::collection::vec((separator(), piece()), 0..60).prop_map(|v| {
        v.into_iter().fold(String::new(), |mut text, (s, p)| {
            text.push_str(s);
            text.push_str(&p);
            text
        })
    })
}

/// Whether `q` is an OR group's `bool`: `should` clauses only, at least two, `minimum_should_match` 1.
fn is_group(q: &Query) -> bool {
    matches!(q, Query::Bool(b) if b.minimum_should_match == 1
        && b.should.len() >= 2
        && b.must.is_empty()
        && b.must_not.is_empty()
        && b.filter.is_empty())
}

/// [`QueryLimits`] small enough to bind, or none at all.
fn limits() -> impl Strategy<Value = QueryLimits> {
    (
        1_usize..40,
        1_usize..60,
        1_usize..7,
        prop_oneof![0_usize..400, Just(usize::MAX)],
    )
        .prop_map(
            |(max_terms, max_clauses, max_depth, max_text_len)| QueryLimits {
                max_terms,
                max_clauses,
                max_depth,
                max_text_len,
                ..QueryLimits::default()
            },
        )
}

/// The seed of [`or_dense_text_compiles_to_well_formed_groups`] unless `PROPTEST_RNG_SEED` gives one.
const SEED: u64 = 0x1017_0070_0ad5;

/// Invariant 7, SPEC §7.1.1: compile never fails or panics; the query validates against the limits; each group clause
/// is one part, a `bool { should: [one per operand], minimum_should_match: 1 }`, never excluded and of two or more
/// operands; no other part is such a `bool` at the top; the root keeps no `should` clause and `minimum_should_match`
/// 0; a filter join keeps every clause's parts and adds the filter to the root; `effective` recompiles to the same
/// query.
#[test]
fn or_dense_text_compiles_to_well_formed_groups() {
    let schema = schema();
    let engine = compiler(&schema);
    let nike = nike(&schema);
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(512);
    let config = ProptestConfig {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(seed),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let groups_seen = std::cell::Cell::new(0_usize);
    let mut runner = proptest::test_runner::TestRunner::new(config);
    let strategy = (or_dense_text(), limits(), any::<bool>());
    let result = runner.run(&strategy, |(text, limits, all)| {
        let fields = if all {
            DefaultFields::all(&schema)
        } else {
            title_only(&schema)
        };
        let c = engine.compile(&text, &fields, &limits);
        prop_assert_eq!(c.query().validate(&schema, &limits), Ok(()), "{:?}", text);
        prop_assert!(text.starts_with(c.text.as_str()));
        prop_assert_eq!(
            c.text.as_str(),
            text_within_limit(&text, limits.max_text_len, &schema)
        );
        let mut top_groups = 0;
        for (i, clause) in c.clauses.iter().enumerate() {
            let parts = c.parts(i);
            prop_assert!(parts.is_some(), "{:?}: clause {} has no parts", text, i);
            let parts = parts.unwrap_or(&[]);
            if clause.kind == ClauseKind::Or {
                top_groups += 1;
                prop_assert!(
                    !clause.negated && clause.operands.len() >= 2,
                    "{:?}: {:?}",
                    text,
                    clause
                );
                prop_assert_eq!(parts.len(), 1, "{:?}", text);
                prop_assert!(is_group(&parts[0]), "{:?}: {:?}", text, parts);
                let should = match &parts[0] {
                    Query::Bool(g) => g.should.len(),
                    _ => 0,
                };
                prop_assert_eq!(should, clause.operands.len(), "{:?}", text);
            } else {
                prop_assert!(clause.operands.len() <= 1, "{:?}: {:?}", text, clause);
                prop_assert!(!parts.iter().any(is_group), "{:?}: {:?}", text, parts);
            }
        }
        groups_seen.set(groups_seen.get() + top_groups);
        if let Some(root) = c.root() {
            prop_assert!(
                root.should.is_empty() && root.minimum_should_match == 0,
                "{:?}: {:?}",
                text,
                root
            );
        }
        let all_parts: Vec<Option<Vec<Query>>> = (0..c.clauses.len())
            .map(|i| c.parts(i).map(<[Query]>::to_vec))
            .collect();
        let joined = c.clone().with_filter([nike.clone()]);
        let joined_parts: Vec<Option<Vec<Query>>> = (0..joined.clauses.len())
            .map(|i| joined.parts(i).map(<[Query]>::to_vec))
            .collect();
        prop_assert_eq!(&joined_parts, &all_parts, "{:?}", text);
        if !c.clauses.is_empty() {
            let root = joined.root();
            prop_assert!(root.is_some(), "{:?}", text);
            if let Some(root) = root {
                prop_assert!(root.should.is_empty() && root.minimum_should_match == 0);
                prop_assert_eq!(&root.filter, &vec![nike.clone()]);
            }
        }
        let again = engine.compile(
            &c.effective(),
            &fields,
            &QueryLimits {
                max_text_len: usize::MAX,
                ..limits
            },
        );
        prop_assert_eq!(
            again.query(),
            c.query(),
            "{:?}: effective {:?}",
            text,
            c.effective()
        );
        prop_assert_eq!(again.clauses.len(), c.clauses.len());
        Ok(())
    });
    if let Err(e) = result {
        panic!(
            "or_dense_text_compiles_to_well_formed_groups failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}"
        );
    }
    eprintln!("groups seen: {}", groups_seen.get());
    // The generator reaches groups, so the group checks are not vacuous.
    assert!(
        groups_seen.get() > cases as usize / 8,
        "{}",
        groups_seen.get()
    );
}
