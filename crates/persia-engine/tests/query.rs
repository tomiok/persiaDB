//! Queries: the AST and its validation, the user text compiler, the filter DSL and the limits (SPEC §7.1,
//! ROADMAP 7.1).

// Helpers outside #[test] functions are test code too.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::string_slice
)]

use std::fmt::Write as _;
use std::ops::Bound;

use persia_analysis::AnalyzerRegistry;
use persia_engine::query::{
    BoolQuery, BoostQuery, ClauseKind, CombinedQuery, Compiled, ConstantScoreQuery,
    DEFAULT_MAX_EXPANSIONS, DefaultFields, Filter, FilterValue, FuzzyQuery, MAX_FILTER_JSON_LEN,
    PhraseQuery, PhraseTerm, PrefixQuery, Query, QueryCompiler, QueryError, QueryLimits, TermQuery,
    WeightedTerm, text_within_limit,
};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldId, FieldKind, FieldType, KeywordOptions, SchemaBuilder,
    TextOptions,
};
use persia_engine::segment::MAX_TERM_LEN;
use proptest::prelude::*;

/// `title` (standard, positions, boost 3), `body` (en, no positions), `brand` keyword, and one field of every
/// other type.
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
        .field("stock", FieldKind::I64 { stored: true })
        .field("active", FieldKind::Bool { stored: true })
        .field("at", FieldKind::Datetime { stored: true })
        .field("notes", FieldKind::Stored)
        .build()
        .unwrap()
}

fn id(schema: &CollectionSchema, name: &str) -> FieldId {
    schema.field(name).unwrap().id()
}

fn compiler(schema: &CollectionSchema) -> QueryCompiler {
    QueryCompiler::new(schema, &AnalyzerRegistry::builtin()).unwrap()
}

/// A compact rendering: `t:x` term, `(t:x^3|b:x^1)` combined, `t:"a b@2"` phrase, `{+must ?should -not #filter ~msm}`
/// (`~msm` only when `minimum_should_match` is not 0).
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
        Query::Prefix(p) => format!("{}:{}*", name(p.field), p.prefix),
        Query::Fuzzy(f) => format!("{}:{}~{}", name(f.field), f.term, f.distance),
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
        Query::Boost(b) => format!("{}^{}", show(schema, &b.query), b.boost),
        Query::ConstantScore(c) => format!("const({})={}", show(schema, &c.query), c.score),
        Query::MatchAll => "*".to_owned(),
        other => format!("{other:?}"),
    }
}

fn compile_with(text: &str, fields: &DefaultFields, limits: &QueryLimits) -> (String, bool) {
    let schema = schema();
    let compiled = compiler(&schema).compile(text, fields, limits);
    let truncated = compiled.truncated;
    let query = compiled.into_query();
    // Whatever the text, the query is valid.
    query.validate(&schema, limits).unwrap();
    (show(&schema, &query), truncated)
}

fn compile(text: &str) -> String {
    let schema = schema();
    let (shown, truncated) =
        compile_with(text, &DefaultFields::all(&schema), &QueryLimits::default());
    assert!(!truncated, "{text:?}");
    shown
}

#[test]
fn user_text_compiles_as_specified() {
    // (user text, compiled query) — SPEC §7.1.1.
    let cases: &[(&str, &str)] = &[
        // Words: every one required, analyzed per field; `body` (en) stems and drops stopwords.
        ("", "*"),
        ("   \t\n ", "*"),
        ("Shoes", "(body:shoe^1|title:shoes^3)"),
        (
            "red shoes",
            "{+(body:red^1|title:red^3) +(body:shoe^1|title:shoes^3)}",
        ),
        ("the", "(title:the^3)"),
        (
            "e-mail",
            "{+(body:e^1|title:e^3) +(body:mail^1|title:mail^3)}",
        ),
        ("!!! ...", "*"),
        // Phrases: per field, one of which must match; `body` has no positions, so its terms are all required.
        (
            "\"running shoes\"",
            "{?{+body:run +body:shoe} ?title:\"running@0 shoes@1\"}",
        ),
        // A stopword leaves its gap in the phrase.
        (
            "\"shoes for kids\"",
            "{?{+body:shoe +body:kid} ?title:\"shoes@0 for@1 kids@2\"}",
        ),
        // At most one token per field: a word.
        ("\"shoes\"", "(body:shoe^1|title:shoes^3)"),
        ("\"\"", "*"),
        ("\"!!\"", "*"),
        // Exclusion.
        (
            "shoes -red",
            "{+(body:shoe^1|title:shoes^3) -(body:red^1|title:red^3)}",
        ),
        ("-red", "{-(body:red^1|title:red^3)}"),
        (
            "-e-mail",
            "{-{+(body:e^1|title:e^3) +(body:mail^1|title:mail^3)}}",
        ),
        (
            "-\"red shoes\"",
            "{-{?{+body:red +body:shoe} ?title:\"red@0 shoes@1\"}}",
        ),
        ("--red", "{-(body:red^1|title:red^3)}"),
        ("-the", "{-(title:the^3)}"),
        // `field:`: that field only, with terms; a keyword as is.
        ("title:Shoes", "title:shoes"),
        ("body:running", "body:run"),
        ("brand:Nike", "brand:Nike"),
        ("brand:\"New Balance\"", "brand:New Balance"),
        ("-brand:nike", "{-brand:nike}"),
        ("title:\"red shoes\"", "title:\"red@0 shoes@1\""),
        ("body:\"red shoes\"", "{+body:red +body:shoe}"),
        ("title:\"!!\"", "*"),
        ("body:the", "*"),
        // Degraded syntax: plain text.
        (
            "\"red shoes",
            "{+(body:red^1|title:red^3) +(body:shoe^1|title:shoes^3)}",
        ),
        (
            "red \"shoes",
            "{+(body:red^1|title:red^3) +(body:shoe^1|title:shoes^3)}",
        ),
        ("-", "*"),
        ("- red", "(body:red^1|title:red^3)"),
        ("title:", "(body:titl^1|title:title^3)"),
        (
            "title: red",
            "{+(body:titl^1|title:title^3) +(body:red^1|title:red^3)}",
        ),
        (
            "price:10",
            "{+(body:price^1|title:price^3) +(body:10^1|title:10^3)}",
        ),
        ("notes:x", "(body:notes:x^1|title:notes:x^3)"),
        ("color:red", "(body:color:r^1|title:color:red^3)"),
        ("Title:red", "(body:title:r^1|title:title:red^3)"),
        (
            "a\"b c\"",
            "{+(title:a^3) +(body:b^1|title:b^3) +(body:c^1|title:c^3)}",
        ),
        ("\"a\"\"b\"", "{+(title:a^3) +(body:b^1|title:b^3)}"),
    ];
    let mut failures = Vec::new();
    for &(text, expected) in cases {
        let got = compile(text);
        if got != expected {
            failures.push(format!(
                "{text:?}\n   expected {expected}\n        got {got}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn default_fields_choose_fields_and_weights() {
    let schema = schema();
    let limits = QueryLimits::default();
    let fields = DefaultFields::parse(&schema, &["body^2"]).unwrap();
    assert_eq!(compile_with("shoes", &fields, &limits).0, "(body:shoe^2)");
    let fields = DefaultFields::parse(&schema, &["body", "title"]).unwrap();
    assert_eq!(
        compile_with("shoes", &fields, &limits).0,
        "(body:shoe^1|title:shoes^3)"
    );
    // A phrase over a field without positions alone: every term required.
    let fields = DefaultFields::parse(&schema, &["body"]).unwrap();
    assert_eq!(
        compile_with("\"red shoes\"", &fields, &limits).0,
        "{+body:red +body:shoe}"
    );
    // A field outside them is still reachable with `field:`.
    assert_eq!(compile_with("title:red", &fields, &limits).0, "title:red");
    // No text field: words match nothing to require.
    let keywords = SchemaBuilder::new("k")
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let compiled =
        compiler(&keywords).compile("red brand:x", &DefaultFields::all(&keywords), &limits);
    assert_eq!(show(&keywords, compiled.query()), "brand:x");
}

#[test]
fn default_fields_reject_bad_entries() {
    let schema = schema();
    let err = |specs: &[&str]| DefaultFields::parse(&schema, specs).unwrap_err();
    assert_eq!(
        err(&[]),
        QueryError::InvalidFieldSpec {
            spec: String::new()
        }
    );
    assert_eq!(
        err(&["title^x"]),
        QueryError::InvalidFieldSpec {
            spec: "title^x".into()
        }
    );
    assert_eq!(
        err(&["nope"]),
        QueryError::UnknownField {
            field: "nope".into()
        }
    );
    assert_eq!(
        err(&["brand"]),
        QueryError::WrongFieldType {
            field: "brand".into(),
            field_type: FieldType::Keyword,
            what: "a default field"
        }
    );
    assert_eq!(
        err(&["title", "title^2"]),
        QueryError::DuplicateField {
            field: "title".into()
        }
    );
    for weight in ["0", "-1", "1000.5", "inf", "NaN"] {
        assert!(
            matches!(
                err(&[&format!("title^{weight}")]),
                QueryError::InvalidBoost { .. }
            ),
            "{weight}"
        );
    }
    assert_eq!(
        DefaultFields::parse(&schema, &["title^1000"])
            .unwrap()
            .fields(),
        [(id(&schema, "title"), 1000.0)]
    );
}

#[test]
fn compiler_needs_every_analyzer() {
    let schema = schema();
    let err = QueryCompiler::new(&schema, &AnalyzerRegistry::new()).unwrap_err();
    assert!(
        matches!(err, QueryError::UnknownAnalyzer { ref field, .. } if field == "body"),
        "{err:?}"
    );
}

#[test]
fn user_text_is_cut_to_the_limits() {
    let schema = schema();
    let fields = DefaultFields::parse(&schema, &["title"]).unwrap();
    let limits = |f: fn(&mut QueryLimits)| {
        let mut l = QueryLimits::default();
        f(&mut l);
        l
    };
    // Text: cut at a clause boundary, not inside a word (`s` from `shoes` would be a required term).
    let l = limits(|l| l.max_text_len = 5);
    assert_eq!(
        compile_with("red shoes", &fields, &l),
        ("(title:red^3)".into(), true)
    );
    assert_eq!(
        compile_with("red", &fields, &l),
        ("(title:red^3)".into(), false)
    );
    let l = limits(|l| l.max_text_len = 1);
    assert_eq!(compile_with("ñ", &fields, &l), ("*".into(), true));
    // Terms: the clause that passes the limit and every later one are left out.
    let l = limits(|l| l.max_terms = 2);
    assert_eq!(
        compile_with("a b c -d", &fields, &l),
        ("{+(title:a^3) +(title:b^3)}".into(), true)
    );
    assert_eq!(
        compile_with("a b", &fields, &l),
        ("{+(title:a^3) +(title:b^3)}".into(), false)
    );
    assert_eq!(compile_with("\"a b c\" d", &fields, &l), ("*".into(), true));
    // Clauses: the root counts as one.
    let l = limits(|l| l.max_clauses = 3);
    assert_eq!(
        compile_with("a b c", &fields, &l),
        ("{+(title:a^3) +(title:b^3)}".into(), true)
    );
    // Depth: a negated multi-token word nests a Bool at depth 2.
    let l = limits(|l| l.max_depth = 2);
    assert_eq!(
        compile_with("a -e-mail b", &fields, &l),
        ("(title:a^3)".into(), true)
    );
    // Limits that do not even admit the root.
    let l = limits(|l| l.max_clauses = 0);
    assert_eq!(
        compile_with(
            "",
            &fields,
            &QueryLimits {
                max_clauses: 1,
                ..l
            }
        )
        .0,
        "*"
    );
    let compiled = compiler(&schema).compile("red", &fields, &l);
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&Query::MatchAll, true)
    );
    // Text the text limit already cut to nothing stays truncated when the root does not fit either.
    let none = QueryLimits {
        max_text_len: 0,
        ..l
    };
    let compiled = compiler(&schema).compile("red", &fields, &none);
    assert_eq!(
        (compiled.query(), compiled.text.as_str(), compiled.truncated),
        (&Query::MatchAll, "", true)
    );
}

#[test]
fn a_deep_clause_stays_within_max_depth_when_another_follows() {
    // A first clause that only fits as the root (depth 1) must not be wrapped under a bool — one level
    // deeper — when a later clause is added, or the result exceeds max_depth.
    let schema = schema();
    let limits = QueryLimits {
        max_terms: 6,
        max_clauses: 7,
        max_depth: 3,
        max_text_len: 16,
        ..QueryLimits::default()
    };
    let text = "\"\u{10d6f}[\u{c0}\"\"title:";
    let compiled = compiler(&schema).compile(text, &DefaultFields::all(&schema), &limits);
    assert_eq!(compiled.query().validate(&schema, &limits), Ok(()));
}

#[test]
fn a_single_clause_fits_max_depth_one() {
    let schema = schema();
    let fields = DefaultFields::parse(&schema, &["title"]).unwrap();
    let limits = QueryLimits {
        max_depth: 1,
        ..QueryLimits::default()
    };
    // Term(foo) is depth 1. The bool the compiler counts exists only while a second clause is added.
    assert_eq!(
        compile_with("foo", &fields, &limits),
        ("(title:foo^3)".into(), false)
    );
    assert_eq!(
        compile_with("foo bar", &fields, &limits),
        ("(title:foo^3)".into(), true)
    );
    // A negation is a bool, so its term sits at depth 2.
    assert_eq!(compile_with("-foo", &fields, &limits), ("*".into(), true));
    // The clause budget still counts the root bool: one term needs two clauses.
    let tight = QueryLimits {
        max_clauses: 1,
        ..QueryLimits::default()
    };
    assert_eq!(compile_with("foo", &fields, &tight), ("*".into(), true));
}

#[test]
fn truncation_does_not_split_a_word_or_drop_a_phrases_quote() {
    let schema = schema();
    let fields = DefaultFields::parse(&schema, &["title"]).unwrap();
    let limits = |max_text_len| QueryLimits {
        max_text_len,
        ..QueryLimits::default()
    };
    // "running" is 7 bytes. A cap of 4 would keep "runn", a different required term.
    assert_eq!(
        compile_with("running", &fields, &limits(4)),
        ("*".into(), true)
    );
    // "red running": the cap falls inside "running" (r e d space r u n n = 8).
    assert_eq!(
        compile_with("red running", &fields, &limits(8)),
        ("(title:red^3)".into(), true)
    );
    // "go \"red shoes\" zz" is 17 bytes; index 13 is the phrase's closing quote.
    // Cap 13 removes that quote, so the phrase must not become required words.
    assert_eq!(
        compile_with("go \"red shoes\" zz", &fields, &limits(13)),
        ("(title:go^3)".into(), true)
    );
    // Cap 15 keeps the phrase (it ends at byte 14) and drops the split "zz".
    assert_eq!(
        compile_with("go \"red shoes\" zz", &fields, &limits(15)),
        ("{+(title:go^3) +title:\"red@0 shoes@1\"}".into(), true)
    );
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "different schema")]
fn default_fields_from_another_schema_are_rejected() {
    let schema = schema();
    let other = SchemaBuilder::new("o")
        .field("a", FieldKind::Text(TextOptions::default()))
        .field("b", FieldKind::Text(TextOptions::default()))
        .field("c", FieldKind::Text(TextOptions::default()))
        .field("d", FieldKind::Text(TextOptions::default()))
        .field("e", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let _ = compiler(&schema).compile("red", &DefaultFields::all(&other), &QueryLimits::default());
}

fn term(field: FieldId, t: &str) -> Query {
    Query::Term(TermQuery {
        field,
        term: t.into(),
    })
}

#[test]
fn hand_built_queries_validate() {
    let schema = schema();
    let limits = QueryLimits::default();
    let (title, body, brand, price) = (
        id(&schema, "title"),
        id(&schema, "body"),
        id(&schema, "brand"),
        id(&schema, "price"),
    );
    let valid = Query::Bool(BoolQuery {
        must: vec![
            term(brand, "nike"),
            Query::Combined(CombinedQuery {
                fields: vec![
                    WeightedTerm {
                        field: title,
                        term: "x".into(),
                        weight: 3.0,
                    },
                    WeightedTerm {
                        field: body,
                        term: "x".into(),
                        weight: 1.0,
                    },
                ],
            }),
            Query::Phrase(PhraseQuery {
                field: title,
                terms: vec![
                    PhraseTerm {
                        term: "a".into(),
                        position: 0,
                    },
                    PhraseTerm {
                        term: "b".into(),
                        position: 0,
                    },
                    PhraseTerm {
                        term: "c".into(),
                        position: 2,
                    },
                ],
            }),
        ],
        should: vec![
            Query::Prefix(PrefixQuery {
                field: brand,
                prefix: "ni".into(),
                max_expansions: DEFAULT_MAX_EXPANSIONS,
            }),
            Query::Fuzzy(FuzzyQuery {
                field: title,
                term: "shoe".into(),
                distance: 2,
                max_expansions: 1,
            }),
        ],
        must_not: vec![Query::Boost(BoostQuery {
            query: Box::new(Query::ConstantScore(ConstantScoreQuery {
                query: Box::new(Query::MatchAll),
                score: 0.0,
            })),
            boost: 1000.0,
        })],
        filter: vec![Filter::Exists { field: price }],
        minimum_should_match: 0,
    });
    valid.validate(&schema, &limits).unwrap();
    assert_eq!(Query::MatchAll.validate(&schema, &limits), Ok(()));
    assert_eq!(
        Query::Bool(BoolQuery::default()).validate(&schema, &limits),
        Ok(())
    );
    // Empty terms are fine (a keyword value may be ""), long ones are not.
    term(brand, "").validate(&schema, &limits).unwrap();
    term(brand, &"x".repeat(MAX_TERM_LEN))
        .validate(&schema, &limits)
        .unwrap();
}

#[test]
fn hand_built_queries_report_each_problem() {
    let schema = schema();
    let limits = QueryLimits::default();
    let (title, body, brand, price) = (
        id(&schema, "title"),
        id(&schema, "body"),
        id(&schema, "brand"),
        id(&schema, "price"),
    );
    let err = |q: Query| q.validate(&schema, &limits).unwrap_err();
    let wrong = |field: &str, field_type, what| QueryError::WrongFieldType {
        field: field.into(),
        field_type,
        what,
    };
    let combined = |fields: Vec<(FieldId, f64)>| {
        Query::Combined(CombinedQuery {
            fields: fields
                .into_iter()
                .map(|(field, weight)| WeightedTerm {
                    field,
                    term: "x".into(),
                    weight,
                })
                .collect(),
        })
    };
    let phrase = |field, positions: &[u32]| {
        Query::Phrase(PhraseQuery {
            field,
            terms: positions
                .iter()
                .map(|&position| PhraseTerm {
                    term: "x".into(),
                    position,
                })
                .collect(),
        })
    };
    let prefix = |field, p: &str, max_expansions| {
        Query::Prefix(PrefixQuery {
            field,
            prefix: p.into(),
            max_expansions,
        })
    };
    let fuzzy = |field, distance, max_expansions| {
        Query::Fuzzy(FuzzyQuery {
            field,
            term: "x".into(),
            distance,
            max_expansions,
        })
    };
    let boost = |boost| {
        Query::Boost(BoostQuery {
            query: Box::new(Query::MatchAll),
            boost,
        })
    };
    let constant = |score| {
        Query::ConstantScore(ConstantScoreQuery {
            query: Box::new(Query::MatchAll),
            score,
        })
    };

    // FieldIds come from a schema; one of a larger schema is unknown here.
    let wide = (0..10)
        .fold(SchemaBuilder::new("w"), |b, i| {
            b.field(
                format!("f{i}"),
                FieldKind::Keyword(KeywordOptions::default()),
            )
        })
        .build()
        .unwrap();
    let unknown = id(&wide, "f9");
    assert_eq!(
        err(term(unknown, "x")),
        QueryError::UnknownFieldId { field: unknown }
    );
    assert_eq!(
        err(term(price, "x")),
        wrong("price", FieldType::F64, "a term query")
    );
    assert_eq!(
        err(term(title, &"x".repeat(MAX_TERM_LEN + 1))),
        QueryError::TermTooLong {
            field: "title".into(),
            len: MAX_TERM_LEN + 1
        }
    );
    assert_eq!(err(combined(vec![])), QueryError::EmptyCombined);
    assert_eq!(
        err(combined(vec![(brand, 1.0)])),
        wrong("brand", FieldType::Keyword, "a combined query")
    );
    assert_eq!(
        err(combined(vec![(title, 1.0), (body, 1.0), (title, 2.0)])),
        QueryError::DuplicateField {
            field: "title".into()
        }
    );
    for weight in [0.0, -1.0, 1000.1, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            err(combined(vec![(title, weight)])),
            QueryError::InvalidBoost { .. }
        ));
        assert!(matches!(
            err(boost(weight)),
            QueryError::InvalidBoost { .. }
        ));
    }
    assert_eq!(
        err(phrase(body, &[0, 1])),
        QueryError::NoPositions {
            field: "body".into()
        }
    );
    assert_eq!(
        err(phrase(brand, &[0])),
        wrong("brand", FieldType::Keyword, "a phrase")
    );
    for positions in [&[][..], &[1, 0]] {
        assert_eq!(
            err(phrase(title, positions)),
            QueryError::InvalidPhrase {
                field: "title".into()
            }
        );
    }
    assert_eq!(
        err(prefix(title, "", 1)),
        QueryError::EmptyPrefix {
            field: "title".into()
        }
    );
    assert_eq!(err(prefix(title, "a", 0)), QueryError::NoExpansions);
    assert_eq!(
        err(prefix(price, "a", 1)),
        wrong("price", FieldType::F64, "a prefix query")
    );
    for distance in [0, 3, u8::MAX] {
        assert_eq!(
            err(fuzzy(title, distance, 1)),
            QueryError::InvalidDistance { distance }
        );
    }
    assert_eq!(err(fuzzy(title, 1, 0)), QueryError::NoExpansions);
    for score in [-0.5, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            err(constant(score)),
            QueryError::InvalidScore { .. }
        ));
    }
    // Problems are found inside Bool, Boost and ConstantScore, and in Bool filters.
    let nested = Query::Boost(BoostQuery {
        query: Box::new(Query::ConstantScore(ConstantScoreQuery {
            query: Box::new(Query::Bool(BoolQuery {
                must_not: vec![term(price, "x")],
                ..BoolQuery::default()
            })),
            score: 1.0,
        })),
        boost: 1.0,
    });
    assert_eq!(err(nested), wrong("price", FieldType::F64, "a term query"));
    let filtered = Query::Bool(BoolQuery {
        filter: vec![Filter::Term {
            field: title,
            value: FilterValue::Keyword("x".into()),
        }],
        ..BoolQuery::default()
    });
    assert_eq!(
        err(filtered),
        wrong("title", FieldType::Text, "a term filter")
    );
}

/// A Bool of `n` term queries.
fn terms_query(field: FieldId, n: usize) -> Query {
    Query::Bool(BoolQuery {
        should: (0..n).map(|i| term(field, &i.to_string())).collect(),
        ..BoolQuery::default()
    })
}

/// `depth` levels: Bools nested around a `MatchAll`.
fn nested(depth: usize) -> Query {
    (1..depth).fold(Query::MatchAll, |q, _| {
        Query::Bool(BoolQuery {
            must: vec![q],
            ..BoolQuery::default()
        })
    })
}

#[test]
fn limits_are_explicit_errors_at_their_bound() {
    let schema = schema();
    let title = id(&schema, "title");
    let limits = QueryLimits {
        max_terms: 4,
        max_clauses: 6,
        max_expansions: 100,
        max_depth: 3,
        max_text_len: 0,
    };
    let check = |q: &Query| q.validate(&schema, &limits);
    // Terms: 4 fit, 5 do not (and need 6 clauses, within the limit).
    assert_eq!(check(&terms_query(title, 4)), Ok(()));
    assert_eq!(
        check(&terms_query(title, 5)),
        Err(QueryError::TooManyTerms { limit: 4 })
    );
    // Clauses: 6 nodes fit, 7 do not.
    let clauses = |n: usize| {
        Query::Bool(BoolQuery {
            must: vec![Query::MatchAll; n - 1],
            ..BoolQuery::default()
        })
    };
    assert_eq!(check(&clauses(6)), Ok(()));
    assert_eq!(
        check(&clauses(7)),
        Err(QueryError::TooManyClauses { limit: 6 })
    );
    // Depth.
    assert_eq!(check(&nested(3)), Ok(()));
    assert_eq!(check(&nested(4)), Err(QueryError::TooDeep { limit: 3 }));
    let boosted = Query::Boost(BoostQuery {
        query: Box::new(nested(3)),
        boost: 1.0,
    });
    assert_eq!(check(&boosted), Err(QueryError::TooDeep { limit: 3 }));
    // Expansions add up over prefix and fuzzy queries.
    let expanding = |a, b| {
        Query::Bool(BoolQuery {
            should: vec![
                Query::Prefix(PrefixQuery {
                    field: title,
                    prefix: "a".into(),
                    max_expansions: a,
                }),
                Query::Fuzzy(FuzzyQuery {
                    field: title,
                    term: "abc".into(),
                    distance: 1,
                    max_expansions: b,
                }),
            ],
            ..BoolQuery::default()
        })
    };
    assert_eq!(check(&expanding(50, 50)), Ok(()));
    assert_eq!(
        check(&expanding(50, 51)),
        Err(QueryError::TooManyExpansions { limit: 100 })
    );
    assert_eq!(
        check(&expanding(u32::MAX, 1)),
        Err(QueryError::TooManyExpansions { limit: 100 })
    );
    // Filter values count as terms; filter nodes as clauses.
    let filtered = |n: usize| {
        Query::Bool(BoolQuery {
            filter: vec![Filter::Terms {
                field: id(&schema, "stock"),
                values: (0..n)
                    .map(|i| FilterValue::I64(i64::try_from(i).unwrap()))
                    .collect(),
            }],
            ..BoolQuery::default()
        })
    };
    assert_eq!(check(&filtered(4)), Ok(()));
    assert_eq!(
        check(&filtered(5)),
        Err(QueryError::TooManyTerms { limit: 4 })
    );
}

#[test]
fn default_limits() {
    let l = QueryLimits::default();
    assert_eq!(
        (
            l.max_terms,
            l.max_clauses,
            l.max_expansions,
            l.max_depth,
            l.max_text_len
        ),
        (1024, 1024, 1024, 32, 8192)
    );
    assert_eq!(DEFAULT_MAX_EXPANSIONS, 50);
}

fn filter(json: &str) -> Result<Filter, QueryError> {
    Filter::from_json(json, &schema(), &QueryLimits::default())
}

#[test]
fn filters_parse_every_form() {
    let schema = schema();
    let f = |name| id(&schema, name);
    let cases: Vec<(&str, Filter)> = vec![
        (
            r#"{"term": ["brand", "nike"]}"#,
            Filter::Term {
                field: f("brand"),
                value: FilterValue::Keyword("nike".into()),
            },
        ),
        (
            r#"{"term": ["price", 10]}"#,
            Filter::Term {
                field: f("price"),
                value: FilterValue::F64(10.0),
            },
        ),
        (
            r#"{"term": ["stock", -3]}"#,
            Filter::Term {
                field: f("stock"),
                value: FilterValue::I64(-3),
            },
        ),
        (
            r#"{"term": ["active", true]}"#,
            Filter::Term {
                field: f("active"),
                value: FilterValue::Bool(true),
            },
        ),
        (
            r#"{"term": ["at", "1970-01-01T00:00:01+01:00"]}"#,
            Filter::Term {
                field: f("at"),
                value: FilterValue::Datetime(-3_599_000_000),
            },
        ),
        (
            r#"{"terms": ["brand", ["a", "b"]]}"#,
            Filter::Terms {
                field: f("brand"),
                values: vec![
                    FilterValue::Keyword("a".into()),
                    FilterValue::Keyword("b".into()),
                ],
            },
        ),
        (
            r#"{"terms": ["stock", []]}"#,
            Filter::Terms {
                field: f("stock"),
                values: vec![],
            },
        ),
        (
            r#"{"range": ["price", {"gt": 1.5, "lte": 100}]}"#,
            Filter::Range {
                field: f("price"),
                lower: Bound::Excluded(FilterValue::F64(1.5)),
                upper: Bound::Included(FilterValue::F64(100.0)),
            },
        ),
        (
            r#"{"range": ["stock", {"gte": 0}]}"#,
            Filter::Range {
                field: f("stock"),
                lower: Bound::Included(FilterValue::I64(0)),
                upper: Bound::Unbounded,
            },
        ),
        (
            r#"{"range": ["at", {"lt": 5}]}"#,
            Filter::Range {
                field: f("at"),
                lower: Bound::Unbounded,
                upper: Bound::Excluded(FilterValue::Datetime(5)),
            },
        ),
        (
            r#"{"exists": "title"}"#,
            Filter::Exists { field: f("title") },
        ),
        (r#"{"and": []}"#, Filter::And(vec![])),
        (
            r#"{"or": [{"exists": "brand"}, {"not": {"term": ["active", false]}}]}"#,
            Filter::Or(vec![
                Filter::Exists { field: f("brand") },
                Filter::Not(Box::new(Filter::Term {
                    field: f("active"),
                    value: FilterValue::Bool(false),
                })),
            ]),
        ),
    ];
    for (json, expected) in cases {
        assert_eq!(filter(json), Ok(expected), "{json}");
    }
}

#[test]
fn filters_reject_bad_input_explicitly() {
    let syntax = |json: &str| match filter(json) {
        Err(QueryError::FilterSyntax(m)) => m,
        other => panic!("{json}: {other:?}"),
    };
    // Not JSON, duplicate keys, not of the DSL's shape.
    for json in [
        "",
        "{",
        "[]",
        "null",
        "{}",
        r#"{"term": ["brand", "a"], "exists": "brand"}"#,
        r#"{"exists": "brand", "exists": "price"}"#,
        r#"{"and": [{"exists": "brand"}], "and": []}"#,
        r#"{"match": "x"}"#,
        r#"{"term": "brand"}"#,
        r#"{"term": ["brand"]}"#,
        r#"{"term": ["brand", "a", "b"]}"#,
        r#"{"term": [1, "a"]}"#,
        r#"{"terms": ["brand", "a"]}"#,
        r#"{"range": ["price", 5]}"#,
        r#"{"range": ["price", {"eq": 5}]}"#,
        r#"{"range": ["price", {"lt": 1, "lt": 2}]}"#,
        r#"{"exists": ["brand"]}"#,
        r#"{"and": {"exists": "brand"}}"#,
        r#"{"not": [{"exists": "brand"}]}"#,
        r#"{"term": ["brand", "a"]} x"#,
    ] {
        syntax(json);
    }
    assert!(syntax(r#"{"exists": "a", "exists": "b"}"#).contains("duplicate key"));
    let long = format!("{{\"exists\": \"{}\"}}", " ".repeat(MAX_FILTER_JSON_LEN));
    assert!(syntax(&long).contains("at most"));
    // Fields.
    assert_eq!(
        filter(r#"{"exists": "nope"}"#),
        Err(QueryError::UnknownField {
            field: "nope".into()
        })
    );
    let wrong = |json: &str| match filter(json) {
        Err(QueryError::WrongFieldType { field, .. }) => field,
        other => panic!("{json}: {other:?}"),
    };
    assert_eq!(wrong(r#"{"term": ["title", "x"]}"#), "title");
    assert_eq!(wrong(r#"{"terms": ["notes", ["x"]]}"#), "notes");
    assert_eq!(wrong(r#"{"range": ["brand", {"gt": "a"}]}"#), "brand");
    assert_eq!(wrong(r#"{"range": ["active", {"gt": true}]}"#), "active");
    assert_eq!(wrong(r#"{"exists": "notes"}"#), "notes");
    // Values of the wrong type or out of range.
    for json in [
        r#"{"term": ["brand", 1]}"#,
        r#"{"term": ["stock", 1.5]}"#,
        r#"{"term": ["stock", 9223372036854775808]}"#,
        r#"{"term": ["stock", "1"]}"#,
        r#"{"term": ["price", "1"]}"#,
        r#"{"term": ["active", 1]}"#,
        r#"{"term": ["at", "2026-01-01"]}"#,
        r#"{"term": ["at", "10000-01-01T00:00:00Z"]}"#,
        r#"{"term": ["at", 253402300800000000]}"#,
        r#"{"term": ["at", 1.0]}"#,
        r#"{"terms": ["brand", ["a", null]]}"#,
        r#"{"range": ["stock", {"gt": 0.5}]}"#,
    ] {
        assert!(
            matches!(filter(json), Err(QueryError::FilterValue { .. })),
            "{json}"
        );
    }
    let too_long = format!(r#"{{"term": ["brand", "{}"]}}"#, "x".repeat(32 * 1024 + 1));
    assert!(matches!(
        filter(&too_long),
        Err(QueryError::FilterValue { .. })
    ));
    // Ranges.
    for (json, field, problem) in [
        (r#"{"range": ["price", {}]}"#, "price", "needs a bound"),
        (
            r#"{"range": ["price", {"gt": 1, "gte": 2}]}"#,
            "price",
            "two bounds on one side",
        ),
        (
            r#"{"range": ["price", {"lte": 1, "lt": 2}]}"#,
            "price",
            "two bounds on one side",
        ),
        (
            r#"{"range": ["price", {"gt": 5, "lt": 5}]}"#,
            "price",
            "empty range",
        ),
        (
            r#"{"range": ["price", {"gte": 5, "lt": 5}]}"#,
            "price",
            "empty range",
        ),
        (
            r#"{"range": ["price", {"gt": 5, "lte": 5}]}"#,
            "price",
            "empty range",
        ),
        (
            r#"{"range": ["stock", {"gt": 5, "lt": 4}]}"#,
            "stock",
            "empty range",
        ),
        (
            r#"{"range": ["at", {"gte": 1, "lte": 0}]}"#,
            "at",
            "empty range",
        ),
    ] {
        assert_eq!(
            filter(json),
            Err(QueryError::InvalidRange {
                field: field.into(),
                problem
            }),
            "{json}"
        );
    }
}

#[test]
fn filters_are_within_the_limits() {
    let schema = schema();
    let limits = QueryLimits {
        max_terms: 3,
        max_depth: 3,
        max_clauses: 5,
        ..QueryLimits::default()
    };
    let parse = |json: &str| Filter::from_json(json, &schema, &limits);
    assert!(parse(r#"{"terms": ["stock", [1, 2, 3]]}"#).is_ok());
    assert_eq!(
        parse(r#"{"terms": ["stock", [1, 2, 3, 4]]}"#),
        Err(QueryError::TooManyTerms { limit: 3 })
    );
    assert!(parse(r#"{"range": ["stock", {"gt": 1, "lt": 2}]}"#).is_ok());
    assert!(parse(r#"{"not": {"not": {"exists": "brand"}}}"#).is_ok());
    assert_eq!(
        parse(r#"{"not": {"not": {"not": {"exists": "brand"}}}}"#),
        Err(QueryError::TooDeep { limit: 3 })
    );
    assert_eq!(
        parse(
            r#"{"or": [{"exists": "brand"}, {"exists": "brand"}, {"exists": "brand"}, {"exists": "brand"}, {"exists": "brand"}]}"#
        ),
        Err(QueryError::TooManyClauses { limit: 5 })
    );
    // A filter nested past the bound of the JSON reader (SPEC §7.1.2: 126 arrays and objects) is past `max_depth`
    // too, and answers so (ROADMAP 13.0.32): the limit, not a syntax error, and not a stack overflow.
    let deep = format!(
        "{}{{\"exists\": \"brand\"}}{}",
        "{\"not\": ".repeat(10_000),
        "}".repeat(10_000)
    );
    assert_eq!(
        Filter::from_json(&deep, &schema, &QueryLimits::default()),
        Err(QueryError::TooDeep { limit: 32 })
    );
}

#[test]
fn hand_built_filters_validate() {
    let schema = schema();
    let limits = QueryLimits::default();
    let price = id(&schema, "price");
    let check = |f: Filter| f.validate(&schema, &limits);
    assert_eq!(
        check(Filter::Range {
            field: price,
            lower: Bound::Unbounded,
            upper: Bound::Unbounded
        }),
        Err(QueryError::InvalidRange {
            field: "price".into(),
            problem: "needs a bound"
        })
    );
    for value in [FilterValue::F64(f64::NAN), FilterValue::I64(1)] {
        assert!(matches!(
            check(Filter::Term {
                field: price,
                value
            }),
            Err(QueryError::FilterValue { .. })
        ));
    }
    assert!(matches!(
        check(Filter::Term {
            field: id(&schema, "at"),
            value: FilterValue::Datetime(i64::MAX)
        }),
        Err(QueryError::FilterValue { .. })
    ));
    assert_eq!(
        check(Filter::Range {
            field: price,
            lower: Bound::Included(FilterValue::F64(-0.0)),
            upper: Bound::Excluded(FilterValue::F64(f64::INFINITY))
        }),
        Ok(())
    );
    // Inclusive on both sides of one value is that value. Exclusive on either side of it is empty.
    let stock = id(&schema, "stock");
    assert_eq!(
        check(Filter::Range {
            field: stock,
            lower: Bound::Included(FilterValue::I64(5)),
            upper: Bound::Included(FilterValue::I64(5))
        }),
        Ok(())
    );
    assert_eq!(
        check(Filter::Range {
            field: stock,
            lower: Bound::Excluded(FilterValue::I64(5)),
            upper: Bound::Included(FilterValue::I64(5))
        }),
        Err(QueryError::InvalidRange {
            field: "stock".into(),
            problem: "empty range"
        })
    );
    assert_eq!(
        check(Filter::Range {
            field: price,
            lower: Bound::Included(FilterValue::F64(2.0)),
            upper: Bound::Excluded(FilterValue::F64(1.0))
        }),
        Err(QueryError::InvalidRange {
            field: "price".into(),
            problem: "empty range"
        })
    );
}

/// User-ish text: words, quotes, dashes, colons, field names, whitespace and some non-ASCII, and `OR` (SPEC §7.1.1,
/// ROADMAP 10.1.70): the operator between words (also doubled), stray at either end or beside `-`, and its decoys `or`,
/// `Or`, `"OR"`, `-OR`, `title:OR`, `ORb`.
fn user_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just(" OR ".to_owned()),
        Just("OR".to_owned()),
        Just(" OR OR ".to_owned()),
        Just(" or ".to_owned()),
        Just(" Or ".to_owned()),
        Just(" \"OR\" ".to_owned()),
        Just(" -OR ".to_owned()),
        Just(" title:OR ".to_owned()),
        Just(" ORb ".to_owned()),
        Just("\"".to_owned()),
        Just("-".to_owned()),
        Just(":".to_owned()),
        Just(" ".to_owned()),
        Just("\t".to_owned()),
        Just("title:".to_owned()),
        Just("body:".to_owned()),
        Just("brand:".to_owned()),
        Just("price:".to_owned()),
        Just("the".to_owned()),
        "[a-zA-Z0-9]{1,8}",
        "\\PC{1,4}",
    ];
    prop::collection::vec(piece, 0..40).prop_map(|p| p.concat())
}

proptest! {
    /// SPEC §7.1.1: user text never fails, and its query always validates within the limits.
    #[test]
    fn user_text_always_compiles_to_a_valid_query(
        text in prop_oneof![user_text(), any::<String>()],
        max_terms in 1_usize..20,
        max_clauses in 1_usize..20,
        max_depth in 1_usize..6,
        max_text_len in 0_usize..300,
        all_fields in any::<bool>(),
    ) {
        let schema = schema();
        let limits = QueryLimits { max_terms, max_clauses, max_depth, max_text_len, ..QueryLimits::default() };
        let fields = if all_fields {
            DefaultFields::all(&schema)
        } else {
            DefaultFields::parse(&schema, &["body^2"]).unwrap()
        };
        let compiled = compiler(&schema).compile(&text, &fields, &limits);
        prop_assert_eq!(compiled.query().validate(&schema, &limits), Ok(()));
        // Nothing is cut when the limits are generous.
        let generous = compiler(&schema).compile(&text, &fields, &QueryLimits::default());
        prop_assert!(!generous.truncated || text.len() > QueryLimits::default().max_text_len);
        if !compiled.truncated {
            prop_assert_eq!(compiled.query(), generous.query());
        }
        // A text cut is the same query as compiling that prefix with generous limits, then applying the
        // other limits: the result keeps a prefix of the prefix's clauses. When the reference collapsed
        // to nothing, the compiled query is MatchAll — not an arbitrary rewrite.
        let cut_text = text_within_limit(&text, max_text_len, &schema);
        prop_assert!(text.starts_with(cut_text));
        prop_assert!(cut_text.len() <= max_text_len || text.len() <= max_text_len);
        if text.len() <= max_text_len {
            prop_assert_eq!(cut_text, text.as_str());
        }
        let reference = if text.len() > max_text_len {
            compiler(&schema).compile(cut_text, &fields, &QueryLimits::default())
        } else {
            generous
        };
        let ((must, not), (all_must, all_not)) = (clauses(compiled.query()), clauses(reference.query()));
        if all_must.is_empty() && all_not.is_empty() {
            // The old check treated an empty reference as a free pass (`collapsed`). No clause in
            // the reference means the compilation is MatchAll.
            prop_assert_eq!(compiled.query(), &Query::MatchAll);
        } else {
            // A single kept clause is stored unwrapped, so it equals the reference's first must
            // clause rather than a one-element prefix of the flattened list. Later clauses,
            // including exclusions, may have been cut.
            let unwrapped_first = all_must.first() == Some(compiled.query());
            let prefix = all_must.starts_with(&must) && all_not.starts_with(&not);
            prop_assert!(
                unwrapped_first || prefix,
                "{must:?} {not:?} not a prefix of {all_must:?} {all_not:?} ({})",
                text_within_limit(&text, max_text_len, &schema)
            );
        }
    }
}

/// The seeds of the `query_text` fuzz target (`fuzz/corpus/query_text`, copied under `tests/fixtures/fuzz_seeds/` and
/// kept equal by a repo check, ROADMAP 10.1.53), without the knob byte that picks limits: the clause syntax, a cut, and `OR`
/// (ROADMAP 10.1.70) between words, stray and doubled, in a long chain and across the text cap.
fn fuzz_seeds() -> [String; 6] {
    let seed = |bytes: &[u8]| String::from_utf8_lossy(bytes.get(1..).unwrap_or(&[])).into_owned();
    [
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/syntax")),
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/limits")),
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/or")),
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/or_stray")),
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/or_chain")),
        seed(include_bytes!("fixtures/fuzz_seeds/query_text/or_cut")),
    ]
}

/// The schema of `fuzz/fuzz_targets/query_text.rs`, as it builds it: the OR seeds are written for it.
fn fuzz_schema() -> CollectionSchema {
    let groups: [&[&str]; 4] = [
        &["a", "b", "c d"],
        &["a b", "e-mail", "la casa"],
        &["the a", "año", "x y z"],
        &["b", "a"],
    ];
    SchemaBuilder::new("c")
        .field(
            "title",
            FieldKind::Text(TextOptions::default().positions(true).boost(3.0)),
        )
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(AnalyzerRef::builtin("es").unwrap())),
        )
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .field("price", FieldKind::F64 { stored: true })
        .synonyms(
            groups
                .iter()
                .map(|g| g.iter().map(|&t| t.to_owned()).collect())
                .collect(),
        )
        .build()
        .unwrap()
}

/// The limits `fuzz/fuzz_targets/query_text.rs` reads from a seed's first byte: the defaults when it is even.
fn fuzz_limits(knobs: u8) -> QueryLimits {
    let knob = |shift: u8| usize::from((knobs >> shift) & 0b11) + 1;
    if knobs & 1 == 0 {
        return QueryLimits::default();
    }
    QueryLimits {
        max_terms: knob(1) * 2,
        max_clauses: knob(3) * 2,
        max_depth: knob(5),
        max_text_len: usize::from(knobs) * 4,
        ..QueryLimits::default()
    }
}

/// ROADMAP 10.1.70: each OR seed of the `query_text` fuzz target, at the limits its first byte picks over the target's
/// schema, compiles to the groups it is named for, so the fuzzer starts from them (a seed whose group a limit leaves
/// out would start from `match_all`). Each clause as (source, kind, excluded, operands' sources), written by hand.
#[test]
fn the_or_fuzz_seeds_reach_what_they_are_named_for() {
    type View = (String, ClauseKind, bool, Vec<String>);
    let schema = fuzz_schema();
    let engine = compiler(&schema);
    let fields = DefaultFields::all(&schema);
    let compile = |bytes: &[u8]| {
        let (&knobs, text) = bytes.split_first().unwrap();
        let text = std::str::from_utf8(text).unwrap();
        let compiled = engine.compile(text, &fields, &fuzz_limits(knobs));
        let views: Vec<View> = compiled
            .clauses
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let operands = c.operands.iter();
                (
                    compiled.source(i).unwrap().to_owned(),
                    c.kind,
                    c.negated,
                    operands
                        .map(|o| compiled.text[o.span.clone()].to_owned())
                        .collect(),
                )
            })
            .collect();
        (views, compiled.effective(), compiled.truncated)
    };
    let view = |source: &str, kind, negated, operands: &[&str]| -> View {
        let operands = operands.iter().map(|&o| o.to_owned()).collect();
        (source.to_owned(), kind, negated, operands)
    };
    let word = |w: &str| view(w, ClauseKind::Word, false, &[]);
    // A group, an excluded `"OR"`, and `or` joined to `shoes` by a doubled `OR`.
    assert_eq!(
        compile(include_bytes!("fixtures/fuzz_seeds/query_text/or")),
        (
            vec![
                view("red OR blue", ClauseKind::Or, false, &["red", "blue"]),
                view("-\"OR\"", ClauseKind::Phrase, true, &[]),
                view("or OR OR shoes", ClauseKind::Or, false, &["or", "shoes"]),
            ],
            "red OR blue -\"OR\" or OR OR shoes".to_owned(),
            false
        )
    );
    // Stray `OR`s at both ends and beside excluded clauses (`-—` has no token and is left out).
    assert_eq!(
        compile(include_bytes!("fixtures/fuzz_seeds/query_text/or_stray")),
        (
            vec![
                view("-a", ClauseKind::Word, true, &[]),
                view("b OR OR c", ClauseKind::Or, false, &["b", "c"]),
                word("d"),
            ],
            "-a b OR OR c d".to_owned(),
            false
        )
    );
    // Two long chains at the default limits, operands of every form.
    assert_eq!(
        compile(include_bytes!("fixtures/fuzz_seeds/query_text/or_chain")),
        (
            vec![
                view(
                    "a OR b OR \"c d\" OR title:e OR brand:f OR the",
                    ClauseKind::Or,
                    false,
                    &["a", "b", "\"c d\"", "title:e", "brand:f", "the"]
                ),
                word("x"),
                view(
                    "y OR z OR w OR v OR u OR t OR s OR r",
                    ClauseKind::Or,
                    false,
                    &["y", "z", "w", "v", "u", "t", "s", "r"]
                ),
            ],
            "a OR b OR \"c d\" OR title:e OR brand:f OR the x y OR z OR w OR v OR u OR t OR s OR r"
                .to_owned(),
            false
        )
    );
    // `0x5f`: 8 terms, 8 clauses, depth 3, 380 bytes. The cap falls right after the `OR` of `c OR d`, so the cut keeps
    // the group `a OR b` whole and leaves out `c`, the first operand of a group it does not hold whole.
    let x = "x".repeat(368);
    assert_eq!(
        compile(include_bytes!("fixtures/fuzz_seeds/query_text/or_cut")),
        (
            vec![word(&x), view("a OR b", ClauseKind::Or, false, &["a", "b"]),],
            format!("{x} a OR b"),
            true
        )
    );
}

/// The fuzz target's shapes: a seed with user text spliced in at a character boundary, or bytes read as the target
/// reads them (lossy UTF-8).
fn fuzz_text() -> impl Strategy<Value = String> {
    let spliced =
        (0_usize..6, any::<prop::sample::Index>(), user_text()).prop_map(|(seed, at, piece)| {
            let seed = &fuzz_seeds()[seed];
            let bounds: Vec<usize> = (0..=seed.len())
                .filter(|&i| seed.is_char_boundary(i))
                .collect();
            let at = bounds[at.index(bounds.len())];
            format!("{}{piece}{}", &seed[..at], &seed[at..])
        });
    let bytes = prop::collection::vec(any::<u8>(), 0..64)
        .prop_map(|b| String::from_utf8_lossy(&b).into_owned());
    prop_oneof![spliced, bytes]
}

proptest! {
    /// ROADMAP 8.1.7: each compiled clause's span indexes the user text by byte, on character boundaries, in text
    /// order and without overlap, from its first character to its last; its text compiled alone gives the same
    /// parts; the parts are the query; and the clauses' text (`effective`) compiles to the same query.
    #[test]
    fn compiled_clauses_index_the_user_text(
        text in prop_oneof![user_text(), any::<String>(), fuzz_text()],
        max_terms in 1_usize..20,
        max_clauses in 1_usize..20,
        max_depth in 1_usize..6,
        max_text_len in 0_usize..300,
        all_fields in any::<bool>(),
    ) {
        let schema = schema();
        let compiler = compiler(&schema);
        let limits = QueryLimits { max_terms, max_clauses, max_depth, max_text_len, ..QueryLimits::default() };
        let fields = if all_fields {
            DefaultFields::all(&schema)
        } else {
            DefaultFields::parse(&schema, &["body^2"]).unwrap()
        };
        let compiled = compiler.compile(&text, &fields, &limits);
        prop_assert_eq!(compiled.text.as_str(), text_within_limit(&text, max_text_len, &schema));
        let mut end = 0;
        let (mut must, mut must_not) = (Vec::new(), Vec::new());
        for (i, clause) in compiled.clauses.iter().enumerate() {
            let span = clause.span.clone();
            prop_assert!(end <= span.start && span.start < span.end && span.end <= compiled.text.len(), "{span:?}");
            prop_assert!(text.is_char_boundary(span.start) && text.is_char_boundary(span.end));
            end = span.end;
            let source = &text[span];
            prop_assert_eq!(compiled.source(i), Some(source));
            prop_assert!(!source.starts_with(char::is_whitespace) && !source.ends_with(char::is_whitespace));
            prop_assert!(!clause.parts.is_empty());
            // ROADMAP 10.1.70, SPEC §7.1.1: a group's operands lie inside its span, in order and apart, each a clause of
            // its own form when compiled alone, never excluded; a group is never excluded and has two or more; a clause of
            // another kind lists at most one operand, of its own form (a group of one operand left).
            let (mut at, span) = (clause.span.start, &clause.span);
            for o in &clause.operands {
                let inner = o.span.clone();
                prop_assert!(at <= inner.start && inner.start < inner.end && inner.end <= span.end, "{:?}: {:?} in {:?}", text, inner, span);
                at = inner.end;
                let operand = compiler.compile(&text[inner], &fields, &QueryLimits::default());
                prop_assert_eq!(operand.clauses.len(), 1, "{:?}", text);
                prop_assert_eq!((operand.clauses[0].kind, operand.clauses[0].negated), (o.kind, false), "{:?}", text);
            }
            if clause.kind == ClauseKind::Or {
                prop_assert!(!clause.negated && clause.operands.len() >= 2, "{:?}: {:?}", text, clause);
            } else {
                prop_assert!(clause.operands.len() <= 1 && clause.operands.iter().all(|o| o.kind == clause.kind), "{:?}: {:?}", text, clause);
            }
            let alone = compiler.compile(source, &fields, &QueryLimits::default());
            prop_assert_eq!(alone.clauses.len(), 1, "{:?}", source);
            let form = |c: &persia_engine::query::CompiledClause| (c.negated, c.kind, c.operands.len());
            prop_assert_eq!(form(&alone.clauses[0]), form(clause), "{:?}", source);
            prop_assert_eq!(alone.parts(0), compiled.parts(i), "{:?}", source);
            if clause.negated { &mut must_not } else { &mut must }.extend_from_slice(compiled.parts(i).unwrap_or(&[]));
        }
        let rebuilt = match (must.len(), must_not.len()) {
            (0, 0) => Query::MatchAll,
            (1, 0) => must[0].clone(),
            _ => Query::Bool(BoolQuery { must, must_not, ..BoolQuery::default() }),
        };
        prop_assert_eq!(&rebuilt, compiled.query());
        let effective = compiler.compile(&compiled.effective(), &fields, &QueryLimits::default());
        prop_assert_eq!(effective.query(), compiled.query(), "{:?}", compiled.effective());
        prop_assert_eq!(effective.clauses.len(), compiled.clauses.len());
    }
}

#[test]
fn compiled_clauses_by_hand() {
    let schema = schema();
    let compiled = compiler(&schema).compile(
        "  red\t-brand:nike  \"running shoes\" the ñandú",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    let spans: Vec<_> = compiled
        .clauses
        .iter()
        .map(|c| (c.span.clone(), c.negated, c.parts.clone()))
        .collect();
    // `the` is a stopword of `body` and kept by `title`'s standard analyzer, so it compiles; parts count per list.
    assert_eq!(
        spans,
        [
            (2..5, false, 0..1),
            (6..17, true, 0..1),
            (19..34, false, 1..2),
            (35..38, false, 2..3),
            (39..46, false, 3..4)
        ]
    );
    assert_eq!(
        compiled.effective(),
        "red -brand:nike \"running shoes\" the ñandú"
    );
    // One required clause is the query itself, and its parts are all of it.
    let one = compiler(&schema).compile(
        " body:\"a b\" ",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    assert_eq!(one.clauses.len(), 1);
    assert_eq!(one.clauses[0].span, 1..11);
    assert_eq!(one.parts(0), Some(std::slice::from_ref(one.query())));
    assert_eq!((one.source(1), one.parts(1)), (None, None));
    // Text that compiles to nothing has no clause, and its effective text is empty.
    let none = compiler(&schema).compile(
        "the - \"",
        &DefaultFields::parse(&schema, &["body"]).unwrap(),
        &QueryLimits::default(),
    );
    assert_eq!(none.query(), &Query::MatchAll);
    assert_eq!(none.clauses, []);
    assert_eq!(none.effective(), "");
    // Past `max_text_len` the text is the prefix read, and a clause the limits cut is not one.
    let limits = QueryLimits {
        max_text_len: 9,
        ..QueryLimits::default()
    };
    let cut = compiler(&schema).compile("red shoes boots", &DefaultFields::all(&schema), &limits);
    assert_eq!(
        (cut.text.as_str(), cut.effective().as_str(), cut.truncated),
        ("red shoes", "red shoes", true)
    );
    let limits = QueryLimits {
        max_clauses: 2,
        ..QueryLimits::default()
    };
    let cut = compiler(&schema).compile(
        "red shoes",
        &DefaultFields::parse(&schema, &["body"]).unwrap(),
        &limits,
    );
    assert_eq!(
        (cut.text.as_str(), cut.effective().as_str(), cut.truncated),
        ("red shoes", "red", true)
    );
}

/// ROADMAP 8.1.17, SPEC §7.1: a request's `filter` is the root `bool`'s filter clauses. A compilation of one required
/// part is that part, so joining a filter wraps it, `bool { must: [part], filter }`, and the clause's parts are still
/// the part alone, not the root with its filter.
#[test]
fn a_filter_joined_to_a_one_part_compilation_leaves_the_clause_its_part() {
    let schema = schema();
    let brand = schema.field("brand").unwrap().id();
    let nike = Filter::Term {
        field: brand,
        value: FilterValue::Keyword("nike".into()),
    };
    // A word over the default fields (one `combined`) and a phrase in one field.
    for text in ["shoes", "body:\"a b\""] {
        let compiled =
            compiler(&schema).compile(text, &DefaultFields::all(&schema), &QueryLimits::default());
        let part = compiled.query().clone();
        assert_eq!(
            compiled.parts(0),
            Some(std::slice::from_ref(&part)),
            "{text}"
        );
        // As SPEC §7.1 describes it: the part wrapped, the filter beside it.
        let by_hand = Query::Bool(BoolQuery {
            must: vec![part.clone()],
            filter: vec![nike.clone()],
            ..BoolQuery::default()
        });
        let joined_by_api = compiled.with_filter([nike.clone()]);
        assert_eq!(joined_by_api.query(), &by_hand, "{text}");
        assert_eq!(
            joined_by_api.parts(0),
            Some(std::slice::from_ref(&part)),
            "{text}"
        );
        assert_eq!(
            joined_by_api.root().unwrap().filter,
            std::slice::from_ref(&nike)
        );
        assert_eq!(joined_by_api.filter(), std::slice::from_ref(&nike));
    }
    // Two parts (`e-mail` splits in two): the root is already a `bool`, which takes the filter as it is.
    let compiled = compiler(&schema).compile(
        "e-mail",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    let parts = compiled.parts(0).unwrap().to_vec();
    assert_eq!(parts.len(), 2);
    let joined = compiled.with_filter([nike.clone()]);
    assert_eq!(joined.parts(0), Some(parts.as_slice()));
    let root = joined.root().unwrap();
    assert_eq!(
        (root.must.as_slice(), root.filter.as_slice()),
        (parts.as_slice(), [nike].as_slice())
    );
}

/// The required and excluded clauses of a compiled query, in text order; a root that is not a plain Bool is one.
fn clauses(q: &Query) -> (Vec<Query>, Vec<Query>) {
    match q {
        Query::MatchAll => (Vec::new(), Vec::new()),
        Query::Bool(b) if b.should.is_empty() && b.filter.is_empty() => {
            (b.must.clone(), b.must_not.clone())
        }
        other => (vec![other.clone()], Vec::new()),
    }
}

#[test]
fn fields_that_split_a_word_differently_do_not_constrain_each_other() {
    let schema = SchemaBuilder::new("c")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field(
            "sku",
            FieldKind::Text(
                TextOptions::default().analyzer(AnalyzerRef::builtin("whitespace").unwrap()),
            ),
        )
        .build()
        .unwrap();
    let limits = QueryLimits::default();
    let compile = |text: &str| {
        let compiled = compiler(&schema).compile(text, &DefaultFields::all(&schema), &limits);
        compiled.query().validate(&schema, &limits).unwrap();
        show(&schema, compiled.query())
    };
    // Same split: one combined per span.
    assert_eq!(compile("shoes"), "(sku:shoes^1|title:shoes^1)");
    // Different splits: each field requires its own tokens, one field must match.
    assert_eq!(
        compile("e-mail"),
        "{?(sku:e-mail^1) ?{+(title:e^1) +(title:mail^1)}}"
    );
    assert_eq!(
        compile("Red e-mail"),
        "{+(sku:Red^1|title:red^1) +{?(sku:e-mail^1) ?{+(title:e^1) +(title:mail^1)}}}"
    );
    // A field without tokens for the word does not count.
    assert_eq!(compile("!!"), "(sku:!!^1)");
    // A one-part query that is a `bool` of `should` clauses is not a root around its clause (ROADMAP 8.1.17): a filter
    // wraps it, as one joined to its `should` clauses would make them optional.
    let one = compiler(&schema).compile("e-mail", &DefaultFields::all(&schema), &limits);
    let part = one.query().clone();
    assert!(matches!(&part, Query::Bool(b) if !b.should.is_empty()));
    assert_eq!(one.root(), None);
    let any = Filter::Exists {
        field: schema.field("sku").unwrap().id(),
    };
    let joined = one.with_filter([any.clone()]);
    let root = joined.root().unwrap();
    assert_eq!(
        (root.must.as_slice(), root.filter.as_slice()),
        (std::slice::from_ref(&part), std::slice::from_ref(&any))
    );
    assert_eq!(joined.parts(0), Some(std::slice::from_ref(&part)));
}

#[test]
fn phrases_score_with_the_schema_boost() {
    let schema = schema();
    let fields = DefaultFields::parse(&schema, &["title^5"]).unwrap();
    let limits = QueryLimits::default();
    assert_eq!(
        compile_with("\"red shoes\" red", &fields, &limits).0,
        "{+title:\"red@0 shoes@1\" +(title:red^5)}"
    );
}

#[test]
fn one_long_word_compiles_quickly_and_is_cut() {
    // 4096 tokens per field: grouping is linear, and the clause is over max_terms.
    let schema = schema();
    let text = "a-".repeat(4096);
    let limits = QueryLimits::default();
    let started = std::time::Instant::now();
    let compiled = compiler(&schema).compile(&text, &DefaultFields::all(&schema), &limits);
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&Query::MatchAll, true)
    );
    // Generous for debug builds; the quadratic grouping took far longer.
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn filter_numbers_follow_the_document_forms() {
    let schema = schema();
    let f = |name| id(&schema, name);
    assert_eq!(
        filter(r#"{"term": ["at", -0.0]}"#),
        Ok(Filter::Term {
            field: f("at"),
            value: FilterValue::Datetime(0)
        })
    );
    let found = |json: &str| match filter(json) {
        Err(QueryError::FilterValue { found, .. }) => found,
        other => panic!("{json}: {other:?}"),
    };
    // A fraction and an exponent are not integers; an integer past i64 is not "an integer" either.
    assert_eq!(
        found(r#"{"term": ["stock", 1.5]}"#),
        "a number with a fraction or exponent"
    );
    assert_eq!(
        found(r#"{"term": ["stock", 0e0]}"#),
        "a number with a fraction or exponent"
    );
    assert_eq!(
        found(r#"{"term": ["stock", 0.0]}"#),
        "a number with a fraction or exponent"
    );
    assert_eq!(
        found(r#"{"term": ["stock", 9223372036854775808]}"#),
        "a number out of i64 range"
    );
    assert_eq!(
        found(r#"{"term": ["at", 1.5]}"#),
        "a number with a fraction or exponent"
    );
    assert_eq!(
        found(r#"{"range": ["at", {"gt": 9223372036854775808}]}"#),
        "a number out of i64 range"
    );
    // Equal inclusive bounds are that one value. A gap of one integer is not an empty range.
    assert!(filter(r#"{"range": ["stock", {"gte": 5, "lte": 5}]}"#).is_ok());
    assert!(filter(r#"{"range": ["stock", {"gt": 5, "lt": 6}]}"#).is_ok());
    // The field's type is checked before the value's.
    for json in [
        r#"{"range": ["brand", {"gt": 1}]}"#,
        r#"{"term": ["title", 1]}"#,
        r#"{"terms": ["notes", [1]]}"#,
    ] {
        assert!(
            matches!(filter(json), Err(QueryError::WrongFieldType { .. })),
            "{json}"
        );
    }
}

/// SPEC §7.6, ROADMAP 8.2.2.1: a clause is a stopword when its word, lowercased, is in the stopword list of the
/// language of a field it searches, even where another field's analyzer keeps it.
#[test]
fn compiled_clauses_flag_stopwords_of_the_fields_they_search() {
    let schema = schema();
    let flags = |text: &str, fields: &DefaultFields| {
        let compiled = compiler(&schema).compile(text, fields, &QueryLimits::default());
        (0..compiled.clauses.len())
            .map(|i| {
                (
                    compiled.source(i).unwrap().to_owned(),
                    compiled.clauses[i].stopword,
                )
            })
            .collect::<Vec<_>>()
    };
    let owned = |pairs: &[(&str, bool)]| -> Vec<(String, bool)> {
        pairs.iter().map(|&(s, f)| (s.to_owned(), f)).collect()
    };
    let all = DefaultFields::all(&schema);
    // `body` is `en`: `the` and `The` are its stopwords, which `title` (standard, no language) keeps.
    assert_eq!(
        flags("The red -the \"the\" shoes", &all),
        owned(&[
            ("The", true),
            ("red", false),
            ("-the", true),
            ("\"the\"", true),
            ("shoes", false)
        ])
    );
    // `title` alone has no language, and `title:` scopes the clause to it: nothing is a stopword.
    let title = DefaultFields::parse(&schema, &["title"]).unwrap();
    assert_eq!(
        flags("the red", &title),
        owned(&[("the", false), ("red", false)])
    );
    assert_eq!(
        flags("title:the red", &all),
        owned(&[("title:the", false), ("red", false)])
    );
    // The analyzer normalizes before it removes a stopword: punctuation, compatibility forms and case do not hide one.
    assert_eq!(
        flags("the, ｔｈｅ THE.", &all),
        owned(&[("the,", true), ("ｔｈｅ", true), ("THE.", true)])
    );
    // A keyword field has no analyzer; a phrase of several words is not one stopword; other languages' lists do not
    // apply (`con` is Spanish).
    assert_eq!(
        flags("brand:the \"the end\" con", &all),
        owned(&[("brand:the", false), ("\"the end\"", false), ("con", false)])
    );
}

/// SPEC §7.1.1: only a field with a language makes a clause a stopword. A `standard` field also analyzes `—` to no
/// token, but `—` is not a stopword: a `whitespace` field keeps it, and neither field has a language.
#[test]
fn a_field_without_a_language_flags_no_stopword() {
    let schema = SchemaBuilder::new("c")
        .field(
            "raw",
            FieldKind::Text(
                TextOptions::default().analyzer(AnalyzerRef::builtin("whitespace").unwrap()),
            ),
        )
        .field("title", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let compiled = compiler(&schema).compile(
        "— red",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    let flags: Vec<(&str, bool)> = (0..compiled.clauses.len())
        .map(|i| (compiled.source(i).unwrap(), compiled.clauses[i].stopword))
        .collect();
    assert_eq!(flags, [("—", false), ("red", false)]);
}

/// SPEC §7.1.1: a language field that finds no word in a clause does not make it a stopword. Only its stopword filter
/// does. `—` over an `en` and a `whitespace` field is kept by `whitespace` and is no stopword; `the` is one.
#[test]
fn a_language_field_without_a_word_flags_no_stopword() {
    let schema = SchemaBuilder::new("c")
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(AnalyzerRef::builtin("en").unwrap())),
        )
        .field(
            "raw",
            FieldKind::Text(
                TextOptions::default().analyzer(AnalyzerRef::builtin("whitespace").unwrap()),
            ),
        )
        .build()
        .unwrap();
    let compiled = compiler(&schema).compile(
        "— the red",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    let flags: Vec<(&str, bool)> = (0..compiled.clauses.len())
        .map(|i| (compiled.source(i).unwrap(), compiled.clauses[i].stopword))
        .collect();
    assert_eq!(flags, [("—", false), ("the", true), ("red", false)]);
}

/// ROADMAP 8.1.17: a one-part compilation keeps its part apart from `query`. Replaced by hand with a query that neither
/// is that part nor a `bool` requiring it, the clauses no longer describe `query`, so `parts` and `root` say nothing
/// (and the relaxation levels, which read them, build no step from text L0 does not search).
#[test]
fn a_replaced_one_part_query_has_no_parts() {
    let schema = schema();
    let mut compiled = compiler(&schema).compile(
        "shoes",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    let part = compiled.query().clone();
    compiled = compiled.with_query(Query::Term(TermQuery {
        field: schema.field("brand").unwrap().id(),
        term: "nike".into(),
    }));
    assert_eq!((compiled.parts(0), compiled.root()), (None, None));
    // Wrapped with an exclusion beside it, the part is still the clause's, and the wrapper the root.
    compiled = compiled.with_query(Query::Bool(BoolQuery {
        must: vec![part.clone()],
        must_not: vec![Query::MatchAll],
        ..BoolQuery::default()
    }));
    assert_eq!(compiled.parts(0), Some(std::slice::from_ref(&part)));
    assert_eq!(compiled.root().unwrap().must_not, [Query::MatchAll]);
    // A `bool` that also has `should` clauses is not the clause's.
    compiled = compiled.with_query(Query::Bool(BoolQuery {
        must: vec![part.clone()],
        should: vec![Query::MatchAll],
        ..BoolQuery::default()
    }));
    assert_eq!(compiled.parts(0), None);
}

/// ROADMAP 8.2.14: the request filter is kept beside the compilation, and a query put in its place is joined to it
/// again, as `with_filter` joins it: added to a root `bool` without `should` clauses or a `minimum_should_match`, once,
/// else around the query.
#[test]
fn a_query_put_in_place_keeps_the_request_filter() {
    let schema = schema();
    let brand = |v: &str| Filter::Term {
        field: schema.field("brand").unwrap().id(),
        value: FilterValue::Keyword(v.into()),
    };
    let title = |t: &str| {
        Query::Term(TermQuery {
            field: schema.field("title").unwrap().id(),
            term: t.into(),
        })
    };
    let (nike, own) = (brand("nike"), brand("own"));
    let compiled = compiler(&schema)
        .compile(
            "red shoes",
            &DefaultFields::all(&schema),
            &QueryLimits::default(),
        )
        .with_filter([nike.clone()]);
    assert_eq!(compiled.filter(), std::slice::from_ref(&nike));
    let wrapped = |q: Query| {
        Query::Bool(BoolQuery {
            must: vec![q],
            filter: vec![nike.clone()],
            ..BoolQuery::default()
        })
    };
    // A query of another kind, and a `bool` with `should` clauses or a `minimum_should_match` (a filter beside them
    // would make them optional), are wrapped.
    let should = Query::Bool(BoolQuery {
        should: vec![title("a"), title("b")],
        ..BoolQuery::default()
    });
    let at_least = Query::Bool(BoolQuery {
        must: vec![title("a")],
        should: vec![title("b")],
        minimum_should_match: 1,
        ..BoolQuery::default()
    });
    for caller in [title("a"), Query::MatchAll, should, at_least] {
        let replaced = compiled.clone().with_query(caller.clone());
        assert_eq!(replaced.query(), &wrapped(caller.clone()));
        assert_eq!(replaced.filter(), std::slice::from_ref(&nike));
        assert_eq!((replaced.root(), replaced.parts(0)), (None, None));
    }
    // A root `bool` without them takes it beside its own filters, once.
    for (own_filters, joined) in [
        (vec![own.clone()], vec![own.clone(), nike.clone()]),
        (
            vec![nike.clone(), own.clone()],
            vec![nike.clone(), own.clone()],
        ),
    ] {
        let replaced = compiled.clone().with_query(Query::Bool(BoolQuery {
            must: vec![title("a")],
            filter: own_filters,
            ..BoolQuery::default()
        }));
        let Query::Bool(root) = replaced.query() else {
            panic!()
        };
        assert_eq!(root.filter, joined);
    }
    // Without a request filter, the query put in is searched as it is.
    let plain = compiler(&schema).compile(
        "red shoes",
        &DefaultFields::all(&schema),
        &QueryLimits::default(),
    );
    assert_eq!(plain.filter(), []);
    assert_eq!(plain.with_query(title("a")).query(), &title("a"));
    // A filter joined after the replacement is kept beside the first.
    let both = compiled.with_query(title("a")).with_filter([own.clone()]);
    assert_eq!(both.filter(), [nike.clone(), own.clone()]);
    // Each filter is kept once, as the root holds it once.
    let again = both.clone().with_filter([nike.clone()]);
    assert_eq!(again.filter(), [nike.clone(), own.clone()]);
    let Query::Bool(root) = again.query() else {
        panic!()
    };
    assert_eq!(root.filter, [nike.clone(), own.clone()]);
    // A compilation of no clause has nothing to describe: any query put in detaches it.
    let empty = compiler(&schema)
        .compile("", &DefaultFields::all(&schema), &QueryLimits::default())
        .with_filter([nike.clone()])
        .with_query(Query::Bool(BoolQuery {
            must: vec![title("a")],
            ..BoolQuery::default()
        }));
    assert_eq!(empty.root(), None);
    let Query::Bool(root) = both.query() else {
        panic!()
    };
    assert_eq!(root.filter, [nike, own]);
}

/// ROADMAP 8.2.14, 8.2.15: a query put in place of a compilation of several parts keeps its clauses while it holds their
/// parts where they were, required clauses a caller added after them included; once it does not, the clauses describe
/// no query from then on.
#[test]
fn a_query_put_in_place_keeps_the_clauses_only_while_it_holds_their_parts() {
    let schema = schema();
    let nike = Filter::Term {
        field: schema.field("brand").unwrap().id(),
        value: FilterValue::Keyword("nike".into()),
    };
    let compiled = compiler(&schema)
        .compile(
            "red shoes -blue",
            &DefaultFields::all(&schema),
            &QueryLimits::default(),
        )
        .with_filter([nike.clone()]);
    let Query::Bool(root) = compiled.query().clone() else {
        panic!()
    };
    let parts: Vec<Vec<Query>> = (0..3)
        .map(|i| compiled.parts(i).unwrap().to_vec())
        .collect();
    // Exclusions added after the parts: still the clauses' root, the request filter once.
    let mut more = root.clone();
    more.must_not.push(Query::MatchAll);
    let kept = compiled.clone().with_query(Query::Bool(more.clone()));
    for (i, p) in parts.iter().enumerate() {
        assert_eq!(kept.parts(i), Some(p.as_slice()));
    }
    assert_eq!(kept.root(), Some(&more));
    assert_eq!(kept.extra_must(), []);
    // A required clause added after the parts (ROADMAP 8.2.15): still the clauses' root, the clause one every relaxation
    // step carries unchanged.
    let mut required = more.clone();
    required.must.push(Query::MatchAll);
    let kept = kept.with_query(Query::Bool(required.clone()));
    for (i, p) in parts.iter().enumerate() {
        assert_eq!(kept.parts(i), Some(p.as_slice()));
    }
    assert_eq!(kept.root(), Some(&required));
    assert_eq!(kept.extra_must(), [Query::MatchAll]);
    // Parts moved, an exclusion lost, a required clause put before the parts, `should` clauses or a
    // `minimum_should_match` added: detached.
    let mut moved = root.clone();
    moved.must.reverse();
    let mut lost = root.clone();
    lost.must_not.clear();
    let mut should = root.clone();
    should.should.push(Query::MatchAll);
    let mut at_least = root.clone();
    at_least.minimum_should_match = 1;
    let mut before = root.clone();
    before.must.insert(0, Query::MatchAll);
    for changed in [moved, lost, before, should, at_least] {
        let detached = compiled.clone().with_query(Query::Bool(changed.clone()));
        assert_eq!(
            (detached.root(), detached.parts(0), detached.parts(2)),
            (None, None, None),
            "{changed:?}"
        );
        assert_eq!(detached.filter(), std::slice::from_ref(&nike));
        // From then on, even the compiled root put back describes nothing: the compilation cannot tell.
        let back = detached.with_query(Query::Bool(root.clone()));
        assert_eq!((back.root(), back.parts(0)), (None, None));
        assert_eq!(back.query(), compiled.query());
    }
}

/// ROADMAP 8.2.15 (batch review): a compilation of no clause (empty or stopword-only text) has no required clause a
/// caller added: the `match_all` a filter's join puts beside its filters is the query as compiled.
#[test]
fn a_compilation_of_no_clause_has_no_added_required_clause() {
    let schema = SchemaBuilder::new("c")
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(AnalyzerRef::builtin("en").unwrap())),
        )
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let nike = Filter::Term {
        field: schema.field("brand").unwrap().id(),
        value: FilterValue::Keyword("nike".into()),
    };
    for text in ["", "the", "the a"] {
        let compiled = compiler(&schema)
            .compile(text, &DefaultFields::all(&schema), &QueryLimits::default())
            .with_filter([nike.clone()]);
        assert!(compiled.clauses.is_empty(), "{text:?}");
        let Query::Bool(root) = compiled.query() else {
            panic!("{text:?}")
        };
        assert_eq!(root.must, [Query::MatchAll], "{text:?}");
        assert_eq!(compiled.extra_must(), [], "{text:?}");
    }
}

// Explicit OR in user text (SPEC §7.1.1, ROADMAP 10.1.70, ADR-0074).

/// `title` alone (standard, weight 3): a word `x` compiles to `(title:x^3)`.
fn title_only(schema: &CollectionSchema) -> DefaultFields {
    DefaultFields::parse(schema, &["title"]).unwrap()
}

/// A word over `title` alone, as [`title_only`] compiles it.
fn title_word(schema: &CollectionSchema, word: &str) -> Query {
    Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field: id(schema, "title"),
            term: word.into(),
            weight: 3.0,
        }],
    })
}

/// An OR group as SPEC §7.1.1 compiles it: `bool { should: operands, minimum_should_match: 1 }`.
fn any_of(operands: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        should: operands,
        minimum_should_match: 1,
        ..BoolQuery::default()
    })
}

/// A root `bool` requiring `must`.
fn all_of(must: Vec<Query>) -> Query {
    Query::Bool(BoolQuery {
        must,
        ..BoolQuery::default()
    })
}

/// The clauses of a compilation as (source, kind, operands as (source, kind, stopword)), for assertions by hand.
type ClauseView = (String, ClauseKind, Vec<(String, ClauseKind, bool)>);

fn clause_views(compiled: &Compiled) -> Vec<ClauseView> {
    compiled
        .clauses
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let operands = c
                .operands
                .iter()
                .map(|o| (compiled.text[o.span.clone()].to_owned(), o.kind, o.stopword))
                .collect();
            (compiled.source(i).unwrap().to_owned(), c.kind, operands)
        })
        .collect()
}

/// SPEC §7.1.1: `OR` is the operator only as a clause of exactly the two ASCII capitals, with no `-`, `field:` or
/// quotes. Every other spelling is text, read as before: under a `standard` field each requires (or excludes) `or`.
#[test]
fn or_is_an_operator_only_as_the_two_capitals_alone() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let required = "{+(title:a^3) +(title:or^3) +(title:b^3)}";
    let cases: &[(&str, &str)] = &[
        ("a or b", required),
        ("a Or b", required),
        ("a oR b", required),
        ("a ＯＲ b", required),
        ("a OR, b", required),
        ("a \"OR\" b", required),
        ("a title:OR b", "{+(title:a^3) +title:or +(title:b^3)}"),
        ("a -OR b", "{+(title:a^3) +(title:b^3) -(title:or^3)}"),
        // Part of a word, `OR` is a character of it.
        ("a ORb", "{+(title:a^3) +(title:orb^3)}"),
        // The operator.
        ("a OR b", "{?(title:a^3) ?(title:b^3) ~1}"),
        // A phrase's closing quote ends its clause, so `OR` right after it is a clause of its own.
        ("\"a\"OR b", "{?(title:a^3) ?(title:b^3) ~1}"),
    ];
    for &(text, expected) in cases {
        assert_eq!(
            compile_with(text, &fields, &limits),
            (expected.to_owned(), false),
            "{text:?}"
        );
    }
    // Each spelling's form between two words, written by hand: a clause of its own, never a group, no operand.
    let forms: &[(&str, ClauseKind, bool)] = &[
        ("\"OR\"", ClauseKind::Phrase, false),
        ("title:OR", ClauseKind::Field, false),
        ("brand:OR", ClauseKind::Field, false),
        ("-OR", ClauseKind::Word, true),
        ("or", ClauseKind::Word, false),
        ("Or", ClauseKind::Word, false),
        ("ORb", ClauseKind::Word, false),
        ("OR,", ClauseKind::Word, false),
        ("ＯＲ", ClauseKind::Word, false),
    ];
    for &(decoy, kind, negated) in forms {
        let text = format!("a {decoy} b");
        let compiled = compiler(&schema).compile(&text, &fields, &limits);
        let found: Vec<(&str, ClauseKind, bool, usize)> = compiled
            .clauses
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    compiled.source(i).unwrap(),
                    c.kind,
                    c.negated,
                    c.operands.len(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("a", ClauseKind::Word, false, 0),
                (decoy, kind, negated, 0),
                ("b", ClauseKind::Word, false, 0)
            ],
            "{text:?}"
        );
    }
}

/// SPEC §7.1.1: `OR` binds tighter than the default AND, a chain is one group, and each group is one required entry
/// of the root `must`, `bool { should: [operands], minimum_should_match: 1 }`; the root keeps no `should` clauses.
#[test]
fn or_groups_bind_tighter_than_and() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    let w = |t: &str| title_word(&schema, t);
    let compile = |text: &str| compiler(&schema).compile(text, &fields, &limits);
    let cases: Vec<(&str, Query)> = vec![
        (
            "a b OR c",
            all_of(vec![w("a"), any_of(vec![w("b"), w("c")])]),
        ),
        (
            "a OR b c",
            all_of(vec![any_of(vec![w("a"), w("b")]), w("c")]),
        ),
        ("a OR b OR c", any_of(vec![w("a"), w("b"), w("c")])),
        (
            "a OR b c OR d",
            all_of(vec![
                any_of(vec![w("a"), w("b")]),
                any_of(vec![w("c"), w("d")]),
            ]),
        ),
        // An operand is one clause.
        (
            "new york OR boston",
            all_of(vec![w("new"), any_of(vec![w("york"), w("boston")])]),
        ),
        // An operand given twice counts twice.
        ("a OR a", any_of(vec![w("a"), w("a")])),
        // An excluded clause beside a group stays in the root's `must_not`.
        (
            "a OR b -c",
            Query::Bool(BoolQuery {
                must: vec![any_of(vec![w("a"), w("b")])],
                must_not: vec![w("c")],
                ..BoolQuery::default()
            }),
        ),
    ];
    for (text, expected) in cases {
        let compiled = compile(text);
        assert_eq!(compiled.query(), &expected, "{text:?}");
        assert!(!compiled.truncated, "{text:?}");
    }
    // Spans and parts: `a b OR c` is two clauses, the group one part of the root `must`.
    let compiled = compile("a b OR c");
    let shape: Vec<_> = compiled
        .clauses
        .iter()
        .map(|c| (c.span.clone(), c.negated, c.parts.clone(), c.kind))
        .collect();
    assert_eq!(
        shape,
        [
            (0..1, false, 0..1, ClauseKind::Word),
            (2..8, false, 1..2, ClauseKind::Or)
        ]
    );
    assert_eq!(compiled.parts(1), Some(&[any_of(vec![w("b"), w("c")])][..]));
    assert_eq!(compiled.effective(), "a b OR c");
}

/// SPEC §7.1.1: an operand is a word, a phrase or a `field:` clause, compiled as it would be alone; `field:` scopes
/// its own operand only, and an operand of several parts is a `bool` requiring them.
#[test]
fn or_operands_compile_as_they_would_alone() {
    let schema = schema();
    let all = DefaultFields::all(&schema);
    let limits = QueryLimits::default();
    let cases: &[(&str, &str)] = &[
        // `title:` scopes `a`; `b` is over the default fields.
        ("title:a OR b", "{?title:a ?(body:b^1|title:b^3) ~1}"),
        (
            "\"new york\" OR boston",
            "{?{?{+body:new +body:york} ?title:\"new@0 york@1\"} ?(body:boston^1|title:boston^3) ~1}",
        ),
        // `e-mail` gives two required parts: one `should` clause requiring both.
        (
            "e-mail OR post",
            "{?{+(body:e^1|title:e^3) +(body:mail^1|title:mail^3)} ?(body:post^1|title:post^3) ~1}",
        ),
        ("brand:Nike OR brand:Puma", "{?brand:Nike ?brand:Puma ~1}"),
    ];
    for &(text, expected) in cases {
        assert_eq!(
            compile_with(text, &all, &limits),
            (expected.to_owned(), false),
            "{text:?}"
        );
    }
    // The clause lists its operands in text order, each with its span, form and stopword flag: `the` is a stopword
    // of `body` (en), kept by `title`.
    let compiled = compiler(&schema).compile("\"red shoes\" OR title:boots OR the", &all, &limits);
    let owned = |s: &str| s.to_owned();
    assert_eq!(
        clause_views(&compiled),
        [(
            owned("\"red shoes\" OR title:boots OR the"),
            ClauseKind::Or,
            vec![
                (owned("\"red shoes\""), ClauseKind::Phrase, false),
                (owned("title:boots"), ClauseKind::Field, false),
                (owned("the"), ClauseKind::Word, true),
            ]
        )]
    );
    let operand_spans: Vec<_> = compiled.clauses[0]
        .operands
        .iter()
        .map(|o| o.span.clone())
        .collect();
    assert_eq!(operand_spans, [0..11, 15..26, 30..33]);
    assert_eq!(
        (
            compiled.clauses[0].span.clone(),
            compiled.clauses[0].stopword
        ),
        (0..33, false)
    );
    // A clause outside any group lists no operand, whatever its form.
    let forms = |text: &str| {
        compiler(&schema)
            .compile(text, &all, &limits)
            .clauses
            .iter()
            .map(|c| (c.kind, c.operands.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        forms("red -shoes"),
        [(ClauseKind::Word, 0), (ClauseKind::Word, 0)]
    );
    assert_eq!(
        forms("\"red shoes\" title:x"),
        [(ClauseKind::Phrase, 0), (ClauseKind::Field, 0)]
    );
}

/// SPEC §7.1.1 degradation: several `OR`s in a row are one operator, and an `OR` that joins no two operands (at the
/// start or end, beside an excluded clause, alone) is left out, not read as the word `or`. So `effective` names no
/// such `OR` that a recompile could turn into an operator, and it recompiles to the same query.
#[test]
fn a_stray_or_is_left_out_and_effective_recompiles_to_the_same_query() {
    let schema = schema();
    let fields = title_only(&schema);
    let limits = QueryLimits::default();
    // (text, compiled query, effective)
    let cases: &[(&str, &str, &str)] = &[
        ("a OR OR b", "{?(title:a^3) ?(title:b^3) ~1}", "a OR OR b"),
        ("OR a", "(title:a^3)", "a"),
        ("a OR", "(title:a^3)", "a"),
        ("OR", "*", ""),
        ("OR OR", "*", ""),
        ("a OR OR", "(title:a^3)", "a"),
        ("a OR b OR", "{?(title:a^3) ?(title:b^3) ~1}", "a OR b"),
        ("OR a OR b", "{?(title:a^3) ?(title:b^3) ~1}", "a OR b"),
        ("a OR -b", "{+(title:a^3) -(title:b^3)}", "a -b"),
        ("-a OR b", "{+(title:b^3) -(title:a^3)}", "-a b"),
        (
            "a OR -b OR c",
            "{+(title:a^3) +(title:c^3) -(title:b^3)}",
            "a -b c",
        ),
        (
            "-a OR OR b OR c",
            "{+{?(title:b^3) ?(title:c^3) ~1} -(title:a^3)}",
            "-a b OR c",
        ),
        // `-—` is excluded and has no token: the `OR` beside it joins nothing, and is not the term `or`.
        ("a OR -— b", "{+(title:a^3) +(title:b^3)}", "a b"),
    ];
    for &(text, query, effective) in cases {
        let compiled = compiler(&schema).compile(text, &fields, &limits);
        assert_eq!(
            (show(&schema, compiled.query()), compiled.effective()),
            (query.to_owned(), effective.to_owned()),
            "{text:?}"
        );
        let again = compiler(&schema).compile(&compiled.effective(), &fields, &limits);
        assert_eq!(
            (again.query(), again.clauses.len()),
            (compiled.query(), compiled.clauses.len()),
            "{text:?}: effective {effective:?}"
        );
    }
}

/// SPEC §7.1.1: an operand that analyzes to no token is left out of its group. A group with one operand left is that
/// operand's clause (its parts, form and stopword flag) with the group's span, and still lists the operand with its
/// own span; a group with none left is left out.
#[test]
fn an_operand_without_a_token_is_left_out_of_its_group() {
    let schema = schema();
    let body = DefaultFields::parse(&schema, &["body"]).unwrap();
    let limits = QueryLimits::default();
    let shoe = Query::Combined(CombinedQuery {
        fields: vec![WeightedTerm {
            field: id(&schema, "body"),
            term: "shoe".into(),
            weight: 1.0,
        }],
    });
    let owned = |s: &str| s.to_owned();
    for (text, operand) in [("shoes OR the", 0..5), ("the OR shoes OR the", 7..12)] {
        let compiled = compiler(&schema).compile(text, &body, &limits);
        assert_eq!(compiled.query(), &shoe, "{text:?}");
        assert_eq!(compiled.parts(0), Some(std::slice::from_ref(&shoe)));
        let clause = &compiled.clauses[0];
        assert_eq!(
            (
                compiled.clauses.len(),
                clause.span.clone(),
                clause.kind,
                clause.stopword
            ),
            (1, 0..text.len(), ClauseKind::Word, false),
            "{text:?}"
        );
        assert_eq!(
            clause_views(&compiled)[0].2,
            [(owned("shoes"), ClauseKind::Word, false)]
        );
        assert_eq!(clause.operands[0].span, operand);
        assert_eq!(compiled.effective(), text);
        let again = compiler(&schema).compile(&compiled.effective(), &body, &limits);
        assert_eq!(again.query(), compiled.query());
    }
    // One operand left keeps its own form: a phrase over `body` (no positions) requires its terms.
    let compiled = compiler(&schema).compile("\"red shoes\" OR the", &body, &limits);
    assert_eq!(show(&schema, compiled.query()), "{+body:red +body:shoe}");
    assert_eq!(
        (compiled.clauses[0].kind, compiled.clauses[0].parts.clone()),
        (ClauseKind::Phrase, 0..1)
    );
    // One operand left of several parts: those parts as they are, two entries of the root `must`, not one `bool`.
    let compiled = compiler(&schema).compile("e-mail OR the", &body, &limits);
    assert_eq!(
        show(&schema, compiled.query()),
        "{+(body:e^1) +(body:mail^1)}"
    );
    let clause = &compiled.clauses[0];
    assert_eq!(
        (
            compiled.clauses.len(),
            clause.parts.clone(),
            clause.kind,
            clause.span.clone()
        ),
        (1, 0..2, ClauseKind::Word, 0..13)
    );
    assert_eq!(
        clause_views(&compiled)[0].2,
        [(owned("e-mail"), ClauseKind::Word, false)]
    );
    assert_eq!(clause.operands[0].span, 0..6);
    let again = compiler(&schema).compile(&compiled.effective(), &body, &limits);
    assert_eq!(again.query(), compiled.query());
    // One operand left that is a stopword (`title` keeps `the`, `body` removes it): the clause is one too. `—` has no
    // token in any field and is not a stopword; it is left out.
    let all = DefaultFields::all(&schema);
    let compiled = compiler(&schema).compile("the OR —", &all, &limits);
    assert_eq!(show(&schema, compiled.query()), "(title:the^3)");
    let clause = &compiled.clauses[0];
    assert_eq!(
        (
            compiled.clauses.len(),
            clause.kind,
            clause.stopword,
            clause.span.clone()
        ),
        (1, ClauseKind::Word, true, 0..10)
    );
    assert_eq!(
        clause_views(&compiled)[0].2,
        [(owned("the"), ClauseKind::Word, true)]
    );
    assert_eq!(clause.operands[0].span, 0..3);
    // Of several operands, the one left out is not listed, though the group's span still covers it; the rest keep
    // their own spans, in the order of the `should` clauses.
    let compiled = compiler(&schema).compile("shoes OR the OR boots", &body, &limits);
    assert_eq!(
        show(&schema, compiled.query()),
        "{?(body:shoe^1) ?(body:boot^1) ~1}"
    );
    let clause = &compiled.clauses[0];
    assert_eq!(
        (clause.kind, clause.span.clone(), clause.stopword),
        (ClauseKind::Or, 0..21, false)
    );
    assert_eq!(
        clause_views(&compiled)[0].2,
        [
            (owned("shoes"), ClauseKind::Word, false),
            (owned("boots"), ClauseKind::Word, false)
        ]
    );
    let spans: Vec<_> = clause.operands.iter().map(|o| o.span.clone()).collect();
    assert_eq!(spans, [0..5, 16..21]);
    // Every operand a stopword: the group is left out, the clauses around it stay.
    let compiled = compiler(&schema).compile("boots the OR an", &body, &limits);
    assert_eq!(show(&schema, compiled.query()), "(body:boot^1)");
    assert_eq!(compiled.effective(), "boots");
    let compiled = compiler(&schema).compile("the OR an", &body, &limits);
    assert_eq!(
        (compiled.query(), compiled.clauses.len()),
        (&Query::MatchAll, 0)
    );
}

/// SPEC §7.1.1: a group of several operands is a stopword when each of them is one, which `title` (standard) keeps
/// and `body` (en) removes.
#[test]
fn an_or_group_is_a_stopword_when_each_operand_is_one() {
    let schema = schema();
    let all = DefaultFields::all(&schema);
    let limits = QueryLimits::default();
    let flags = |text: &str| {
        let compiled = compiler(&schema).compile(text, &all, &limits);
        compiled
            .clauses
            .iter()
            .map(|c| (c.kind, c.stopword))
            .collect::<Vec<_>>()
    };
    assert_eq!(flags("the OR an"), [(ClauseKind::Or, true)]);
    assert_eq!(flags("the OR shoes"), [(ClauseKind::Or, false)]);
    assert_eq!(flags("shoes OR an OR the"), [(ClauseKind::Or, false)]);
    assert_eq!(flags("the OR title:an"), [(ClauseKind::Or, false)]);
    // Each operand that compiled: `—`, left out (no token, not a stopword), does not count.
    assert_eq!(flags("the OR an OR —"), [(ClauseKind::Or, true)]);
}

/// SPEC §7.1.1: a query that is one group is the group's `bool`, one level deeper than its deepest operand, and a
/// limit keeps a group whole or leaves it out whole, with every later clause.
#[test]
fn an_or_group_is_kept_whole_or_left_out_whole_by_the_limits() {
    let schema = schema();
    let fields = title_only(&schema);
    let w = |t: &str| title_word(&schema, t);
    let with = |f: fn(&mut QueryLimits)| {
        let mut l = QueryLimits::default();
        f(&mut l);
        l
    };
    // A lone group is the query: no root `bool` around it.
    let compiled = compiler(&schema).compile("a OR b", &fields, &QueryLimits::default());
    let group = any_of(vec![w("a"), w("b")]);
    assert_eq!(compiled.query(), &group);
    assert_eq!(compiled.root(), None);
    assert_eq!(compiled.parts(0), Some(std::slice::from_ref(&group)));
    // Depth: `a OR b` needs 2, and 3 when an operand has several parts.
    let depth = |d: usize| with_depth(d);
    let compiled = compiler(&schema).compile("a OR b", &fields, &depth(1));
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&Query::MatchAll, true)
    );
    assert_eq!(compiled.clauses.len(), 0);
    let compiled = compiler(&schema).compile("a OR b", &fields, &depth(2));
    assert_eq!((compiled.query(), compiled.truncated), (&group, false));
    let email = any_of(vec![all_of(vec![w("e"), w("mail")]), w("b")]);
    let compiled = compiler(&schema).compile("e-mail OR b", &fields, &depth(2));
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&Query::MatchAll, true)
    );
    let compiled = compiler(&schema).compile("e-mail OR b", &fields, &depth(3));
    assert_eq!((compiled.query(), compiled.truncated), (&email, false));
    // Terms: `x` takes one, the group two. Its first operand would fit, but the group is left out whole, and so is
    // `y` after it, which would fit too.
    let l = with(|l| l.max_terms = 2);
    let compiled = compiler(&schema).compile("x a OR b y", &fields, &l);
    assert_eq!((compiled.query(), compiled.truncated), (&w("x"), true));
    assert_eq!(compiled.effective(), "x");
    let l = with(|l| l.max_terms = 3);
    let compiled = compiler(&schema).compile("x a OR b y", &fields, &l);
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&all_of(vec![w("x"), any_of(vec![w("a"), w("b")])]), true)
    );
    assert_eq!(compiled.effective(), "x a OR b");
    // Clauses: the root, `x`, the group's `bool` and its two operands are 5.
    let l = with(|l| l.max_clauses = 4);
    let compiled = compiler(&schema).compile("x a OR b", &fields, &l);
    assert_eq!((compiled.query(), compiled.truncated), (&w("x"), true));
    let l = with(|l| l.max_clauses = 5);
    let compiled = compiler(&schema).compile("x a OR b", &fields, &l);
    assert_eq!(
        (compiled.query(), compiled.truncated),
        (&all_of(vec![w("x"), any_of(vec![w("a"), w("b")])]), false)
    );
}

fn with_depth(max_depth: usize) -> QueryLimits {
    QueryLimits {
        max_depth,
        ..QueryLimits::default()
    }
}

/// SPEC §7.1.1: `max_text_len` keeps a group only whole, and leaves out a clause that is not excluded when the clause
/// after it in the full text is `OR`: the compilation then requires no operand alone.
#[test]
fn the_text_cut_leaves_out_a_group_it_does_not_hold_whole() {
    let schema = schema();
    let fields = title_only(&schema);
    let w = |t: &str| title_word(&schema, t);
    let cut = |text: &str, max_text_len: usize| {
        let limits = QueryLimits {
            max_text_len,
            ..QueryLimits::default()
        };
        compiler(&schema).compile(text, &fields, &limits)
    };
    // `x a| OR b`: without the look-ahead `a` would be required.
    let compiled = cut("x a OR b", 3);
    assert_eq!(
        (compiled.text.as_str(), compiled.query(), compiled.truncated),
        ("x", &w("x"), true)
    );
    // `x a OR b| c`: the group ends inside the cut.
    let compiled = cut("x a OR b c", 8);
    assert_eq!(
        (compiled.text.as_str(), compiled.query()),
        (
            "x a OR b",
            &all_of(vec![w("x"), any_of(vec![w("a"), w("b")])])
        )
    );
    // `x a OR b| OR c`: the group's last operand kept is followed by `OR`, so the group is left out.
    let compiled = cut("x a OR b OR c", 8);
    assert_eq!((compiled.text.as_str(), compiled.query()), ("x", &w("x")));
    // `a -b OR| c`: the `OR` after an excluded clause lies wholly inside the cut and stays in the text read; it joins
    // nothing, so the query is `a -b`.
    let compiled = cut("a -b OR c", 7);
    assert_eq!(
        (
            compiled.text.as_str(),
            show(&schema, compiled.query()),
            compiled.effective()
        ),
        (
            "a -b OR",
            "{+(title:a^3) -(title:b^3)}".to_owned(),
            "a -b".to_owned()
        )
    );
    // Under the cap, nothing is cut.
    let compiled = cut("x a OR b", 8);
    assert_eq!(
        (compiled.text.as_str(), compiled.truncated),
        ("x a OR b", false)
    );
}

/// SPEC §6.3.2: an OR group ends the synonym scan's run, also one with one operand left, and its operands join no
/// run: `new york OR boston` has no run `new york`.
#[test]
fn an_or_group_ends_the_synonym_run() {
    let schema = SchemaBuilder::new("c")
        .field(
            "body",
            FieldKind::Text(TextOptions::default().analyzer(AnalyzerRef::builtin("en").unwrap())),
        )
        .synonyms(vec![vec!["new york".into(), "nyc".into()]])
        .build()
        .unwrap();
    let fields = DefaultFields::all(&schema);
    let limits = QueryLimits::default();
    let runs = |text: &str| {
        compiler(&schema)
            .compile(text, &fields, &limits)
            .synonyms
            .iter()
            .map(|s| (s.clauses.start, s.clauses.end))
            .collect::<Vec<_>>()
    };
    // Without `OR`, the run matches.
    assert_eq!(runs("new york boston"), [(0, 2)]);
    // `york` is an operand: the run `new york` does not cross into the group.
    assert_eq!(runs("new york OR boston"), Vec::<(usize, usize)>::new());
    // A group between two words ends the run: `new` and `york` are not one run across it.
    assert_eq!(runs("new big OR small york"), Vec::<(usize, usize)>::new());
    // A group with one operand left (`the` is an `en` stopword) is still a group for the scan.
    assert_eq!(runs("new york OR the"), Vec::<(usize, usize)>::new());
    // So is a group with none left: `new` and `york` are clauses 0 and 1, but not one run across it. A stopword
    // outside a group keeps its position, so `new the york` has no run either.
    assert_eq!(runs("new the OR an york"), Vec::<(usize, usize)>::new());
    assert_eq!(runs("new the york"), Vec::<(usize, usize)>::new());
    // A run after a group matches: the group is clause 0.
    assert_eq!(runs("boston OR la new york"), [(1, 3)]);
}

// Generated OR texts (SPEC §7.1.1, ROADMAP 10.1.70): properties over clauses written one by one, so the test knows each
// clause, whether it is excluded and which bare `OR`s join two operands, without reading the compiler's grouping.

/// Words of the generated texts and of the documents (`the` an `en` stopword of `body`, `or` text in both).
const OR_WORDS: [&str; 8] = [
    "red", "blue", "shoes", "boots", "running", "runs", "the", "or",
];
/// `brand` values of the documents: `OR` is a keyword `brand:OR` finds.
const OR_BRANDS: [&str; 3] = ["nike", "OR", "acme"];
/// The seed of the generated OR properties, unless `PROPTEST_RNG_SEED` gives one.
const OR_SEED: u64 = 0x1017_0000_0070;

/// `test` over `cases` draws of `strategy` from [`OR_SEED`] (or `PROPTEST_RNG_SEED`; `PROPTEST_CASES` overrides the
/// count), the seed printed on failure.
fn run_seeded<S: Strategy>(
    name: &'static str,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S::Value: std::fmt::Debug,
{
    let seed = std::env::var("PROPTEST_RNG_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(OR_SEED);
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(cases);
    let config = ProptestConfig {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(seed),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let mut runner = proptest::test_runner::TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, test) {
        panic!("{name} failed with PROPTEST_RNG_SEED={seed}: {e}\n{runner}");
    }
}

/// A clause that is never the operator: a word of [`OR_WORDS`], excluded at times; text that spells `OR` otherwise
/// (`or`, `Or`, `"OR"`, `-OR`, `title:OR`, `brand:OR`, `ORb`, `OR,`, `ＯＲ`); a phrase, `""` (no token), a `title:` or
/// `brand:` clause; and `-—`, an excluded clause with no token.
fn or_free_clause() -> impl Strategy<Value = String> {
    let word = || prop::sample::select(&OR_WORDS[..]).prop_map(str::to_owned);
    let decoys = [
        "or", "Or", "\"OR\"", "-OR", "title:OR", "brand:OR", "ORb", "OR,", "ＯＲ",
    ];
    prop_oneof![
        8 => word(),
        2 => word().prop_map(|w| format!("-{w}")),
        3 => prop::sample::select(decoys.to_vec()).prop_map(str::to_owned),
        1 => (word(), word()).prop_map(|(a, b)| format!("\"{a} {b}\"")),
        1 => Just("\"\"".to_owned()),
        1 => word().prop_map(|w| format!("title:{w}")),
        1 => prop::sample::select(&OR_BRANDS[..]).prop_map(|b| format!("brand:{b}")),
        1 => Just("-—".to_owned()),
    ]
}

/// Clauses with the operator `OR` among them: between operands, doubled, at either end and beside excluded clauses.
fn or_clauses() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop_oneof![3 => or_free_clause(), 2 => Just("OR".to_owned())],
        0..14,
    )
}

/// `clauses` joined by Unicode whitespace of the kinds `seps` picks (a space, two, a tab, an ideographic space).
fn joined(clauses: &[String], seps: &[u8]) -> String {
    let mut text = String::new();
    for (i, c) in clauses.iter().enumerate() {
        if i > 0 {
            text.push_str(match seps.get(i).copied().unwrap_or(0) % 4 {
                0 => " ",
                1 => "  ",
                2 => "\t",
                _ => "\u{3000}",
            });
        }
        text.push_str(c);
    }
    text
}

/// Whether bare `OR` at `k` of `clauses` joins two operands (SPEC §7.1.1): the nearest clause before it and the nearest
/// after it, past other `OR`s, both exist and neither is excluded (`-` followed by more text).
fn joins(clauses: &[String], k: usize) -> bool {
    let excluded = |c: &&String| c.starts_with('-') && c.len() > 1;
    let before = clauses[..k].iter().rev().find(|c| *c != "OR");
    let after = clauses[k + 1..].iter().find(|c| *c != "OR");
    matches!((before, after), (Some(b), Some(a)) if !excluded(&b) && !excluded(&a))
}

/// Whether `q` holds a `bool` that requires one of its `should` clauses (`minimum_should_match` 1): an OR group.
fn holds_group(q: &Query) -> bool {
    match q {
        Query::Bool(b) => {
            b.minimum_should_match == 1
                || b.must
                    .iter()
                    .chain(&b.should)
                    .chain(&b.must_not)
                    .any(holds_group)
        }
        Query::Boost(b) => holds_group(&b.query),
        Query::ConstantScore(c) => holds_group(&c.query),
        _ => false,
    }
}

/// SPEC §7.1.1: text in which no clause is exactly `OR` compiles as it would without the rule. Each clause, `or`,
/// `Or`, `"OR"`, `-OR`, `title:OR`, `ORb`, `OR,` and `ＯＲ` included, is a clause of its own, in text order (those
/// without a token left out), with the parts it compiles to alone, and none is a group: no clause of kind `Or`, no
/// operands, and no `bool` requiring one of its `should` clauses anywhere in the query.
#[test]
fn text_without_the_operator_compiles_clause_by_clause() {
    let schema = schema();
    let engine = compiler(&schema);
    let fields = DefaultFields::all(&schema);
    let limits = QueryLimits::default();
    let strategy = (
        prop::collection::vec(or_free_clause(), 0..12),
        prop::collection::vec(any::<u8>(), 12),
    );
    run_seeded(
        "text_without_the_operator_compiles_clause_by_clause",
        256,
        strategy,
        |(clauses, seps)| {
            let text = joined(&clauses, &seps);
            let compiled = engine.compile(&text, &fields, &limits);
            prop_assert!(!holds_group(compiled.query()), "{text:?}");
            let mut want: Vec<(String, Vec<Query>)> = Vec::new();
            for c in &clauses {
                let alone = engine.compile(c, &fields, &limits);
                if let Some(parts) = alone.parts(0) {
                    want.push((c.clone(), parts.to_vec()));
                }
            }
            prop_assert!(
                compiled
                    .clauses
                    .iter()
                    .all(|c| c.kind != ClauseKind::Or && c.operands.is_empty()),
                "{:?}: {:?}",
                text,
                compiled.clauses
            );
            let found: Vec<(String, Vec<Query>)> = (0..compiled.clauses.len())
                .map(|i| {
                    let parts = compiled.parts(i).unwrap_or(&[]).to_vec();
                    (compiled.source(i).unwrap_or("").to_owned(), parts)
                })
                .collect();
            prop_assert_eq!(found, want, "{:?}", text);
            Ok(())
        },
    );
}

/// SPEC §7.1.1: an `OR` that joins no two operands (at the start or end, beside an excluded clause, `-—` too) is left
/// out, and several `OR`s in a row between two operands are one operator. So the text with every such `OR` removed,
/// and each row of `OR`s between operands made one, compiles to the same query and clauses. Whether an `OR` joins is
/// read from the clauses written ([`joins`]), not from the compiler.
#[test]
fn stray_and_doubled_ors_change_nothing() {
    let schema = schema();
    let engine = compiler(&schema);
    let fields = DefaultFields::all(&schema);
    let limits = QueryLimits::default();
    let strategy = (or_clauses(), prop::collection::vec(any::<u8>(), 14));
    let (stray, doubled) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    run_seeded(
        "stray_and_doubled_ors_change_nothing",
        512,
        strategy,
        |(clauses, seps)| {
            let text = joined(&clauses, &seps);
            let mut kept: Vec<String> = Vec::new();
            for (k, c) in clauses.iter().enumerate() {
                if c != "OR" {
                    kept.push(c.clone());
                } else if !joins(&clauses, k) {
                    stray.set(stray.get() + 1);
                } else if kept.last().is_some_and(|c| c == "OR") {
                    doubled.set(doubled.get() + 1);
                } else {
                    kept.push(c.clone());
                }
            }
            let plain = joined(&kept, &seps);
            let (a, b) = (
                engine.compile(&text, &fields, &limits),
                engine.compile(&plain, &fields, &limits),
            );
            prop_assert_eq!(a.query(), b.query(), "{:?} vs {:?}", text, plain);
            let kinds = |c: &Compiled| {
                c.clauses
                    .iter()
                    .map(|c| (c.kind, c.negated, c.operands.len()))
                    .collect::<Vec<_>>()
            };
            prop_assert_eq!(kinds(&a), kinds(&b), "{:?} vs {:?}", text, plain);
            Ok(())
        },
    );
    eprintln!(
        "stray `OR`s removed: {}, doubled: {}",
        stray.get(),
        doubled.get()
    );
    // Both kinds of `OR` were removed in some case, so the property is not met by texts without them.
    assert!(
        stray.get() > 0 && doubled.get() > 0,
        "{stray:?} {doubled:?}"
    );
}

/// The documents of [`a_cut_only_loosens`]: every pair of [`OR_WORDS`] in `title`, another in `body`, a brand of
/// [`OR_BRANDS`]; in a segment and the memtable.
fn or_database(
    schema: &CollectionSchema,
) -> persia_engine::db::Database<persia_storage::container::sim::SimFile> {
    use persia_engine::db::{Database, DatabaseOptions};
    use persia_engine::document::{Document, Value};
    use persia_engine::wal::Durability;
    let mut db = Database::create_on(
        persia_storage::container::sim::SimFile::new(),
        [9; 16],
        DatabaseOptions::default(),
    )
    .unwrap();
    db.create_collection(schema.clone()).unwrap();
    let n = OR_WORDS.len();
    for i in 0..n * n {
        let title = format!("{} {}", OR_WORDS[i % n], OR_WORDS[i / n]);
        let body = format!(
            "{} {}",
            OR_WORDS[(3 * i + 1) % n],
            OR_WORDS[(5 * i + 2) % n]
        );
        let doc = Document::new(format!("d{i}"))
            .with(id(schema, "title"), Value::String(title))
            .with(id(schema, "body"), Value::String(body))
            .with(
                id(schema, "brand"),
                Value::String(OR_BRANDS[i % OR_BRANDS.len()].to_owned()),
            );
        db.put("products", &doc, Durability::Buffered).unwrap();
        if i == n * n / 2 {
            db.commit().unwrap();
        }
    }
    db
}

/// SPEC §7.1.1: a cut only ever leaves out requirements. For any text and any limits (`max_text_len`, `max_terms`,
/// `max_clauses`, `max_depth`), every document the text's query at the default limits matches is matched by its query
/// at those limits: the text cap keeps a group whole or leaves it out whole, and so does a limit of §7.1.3, so no
/// group is cut short to require more than the text asked. Searched over a collection that holds the generated words.
#[test]
fn a_cut_only_loosens() {
    use persia_engine::db::SearchRequest;
    use persia_engine::search::{Pruning, SearchPlan};
    use std::collections::BTreeSet;
    let schema = schema();
    let engine = compiler(&schema);
    let fields = DefaultFields::all(&schema);
    let db = or_database(&schema);
    let snapshot = db.snapshot();
    let c = snapshot.collection("products").unwrap();
    let memtable = c.memtable();
    let views = c.views(&memtable).unwrap();
    let stats = c.search_statistics(&memtable);
    let matched = |q: &Query| -> BTreeSet<String> {
        let plan = SearchPlan::with_terms(q, c.schema(), &stats, &views).unwrap();
        let request = SearchRequest {
            limit: 1000,
            ..SearchRequest::default()
        };
        let page = views.search(&plan, &request, Pruning::Exhaustive).unwrap();
        page.hits
            .into_iter()
            .map(|h| h.document.id().to_owned())
            .collect()
    };
    let strategy = (
        or_clauses(),
        prop::collection::vec(any::<u8>(), 14),
        any::<prop::sample::Index>(),
        (1_usize..12, 1_usize..12, 1_usize..5),
    );
    // Cases where the cut left out a group the full text has, and found more than it; and cases where the text was cut
    // (`truncated`), left out a group, and the full text matched some document, so the subset check held over a
    // non-empty set.
    let (loosened, strict) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    run_seeded(
        "a_cut_only_loosens",
        256,
        strategy,
        |(clauses, seps, cap, (max_terms, max_clauses, max_depth))| {
            let text = joined(&clauses, &seps);
            let full = engine.compile(&text, &fields, &QueryLimits::default());
            let limits = QueryLimits {
                max_text_len: cap.index(text.len() + 1),
                max_terms,
                max_clauses,
                max_depth,
                ..QueryLimits::default()
            };
            let cut = engine.compile(&text, &fields, &limits);
            let (all, kept) = (matched(full.query()), matched(cut.query()));
            prop_assert!(
                all.is_subset(&kept),
                "{:?} at {:?}: {:?} not within {:?}",
                text,
                limits,
                all,
                kept
            );
            let groups = |c: &Compiled| {
                c.clauses
                    .iter()
                    .filter(|c| c.kind == ClauseKind::Or)
                    .count()
            };
            if groups(&cut) < groups(&full) && kept.len() > all.len() {
                loosened.set(loosened.get() + 1);
            }
            if cut.truncated && groups(&cut) < groups(&full) && !all.is_empty() {
                strict.set(strict.get() + 1);
            }
            Ok(())
        },
    );
    eprintln!(
        "cuts that left out a group and matched more: {}; truncated, a group left out, the full text matching: {}",
        loosened.get(),
        strict.get()
    );
    assert!(loosened.get() > 0, "no cut left out a group");
    assert!(
        strict.get() > 0,
        "no cut left out a group of a text that matched"
    );
}
