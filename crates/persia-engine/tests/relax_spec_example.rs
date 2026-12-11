//! SPEC §7.6's response example, run (ROADMAP 10.1.81): `zapatilas rojs` over a collection with one `standard` text
//! field whose only document holds `zapatillas rojas`, no synonyms, and the schema's default relaxation (the default
//! levels, `min_results` 1, `fallback` `static_rank`, no `fill`).
//!
//! Invariant: the request's response states, as JSON (SPEC §7.5.2), the `relaxation` object SPEC §7.6 shows, key for
//! key and in its order, and the hit is the document. SPEC, `Relaxation::applied`'s rustdoc and the guide pages that
//! copy the example take their `applied` list from this test; the typo-tolerant search page's variant without L3 is
//! checked too.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs
)] // Tests: inputs are fixed.

use std::sync::Arc;

use persia_engine::db::{Database, DatabaseOptions, ManualClock, Threads};
use persia_engine::document::{Document, Value};
use persia_engine::query::QueryLimits;
use persia_engine::schema::{FieldKind, RelaxationConfig, SchemaBuilder, TextOptions};
use persia_engine::search::request::{QueryRequest, RunOptions};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;
use serde_json::Value as J;

/// What SPEC §7.6 shows for the scenario of the module docs, as the response writes it (no spaces).
const SPEC_EXAMPLE: &str = concat!(
    r#"{"level":"fuzzy","applied":["drop_terms:75%","prefix","fuzzy:1"],"#,
    r#""original":"zapatilas rojs","effective":"zapatillas rojas","#,
    r#""corrected":{"zapatilas":"zapatillas","rojs":"rojas"},"truncated":false,"filters_dropped":false}"#,
);

/// The text of the `"relaxation"` object in `json`, as written: its keys in their order. No string in these responses
/// holds a brace, so the object ends at the brace that balances its first.
fn relaxation_text(json: &str) -> &str {
    let start = json.find(r#""relaxation":"#).unwrap() + r#""relaxation":"#.len();
    let mut depth = 0_usize;
    for (i, b) in json.bytes().enumerate().skip(start) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return json.get(start..=i).unwrap();
                }
            }
            _ => {}
        }
    }
    panic!("no relaxation object in {json}")
}

#[test]
fn the_spec_example_is_what_the_default_cascade_states() {
    let text = run(r#"{"q": "zapatilas rojs"}"#);
    assert_eq!(relaxation_text(&text), SPEC_EXAMPLE);
}

/// The guide's typo-tolerant search page shows the same query with `levels` set to `["drop_terms", "fuzzy"]`: no
/// `prefix` step, the rest as above.
#[test]
fn without_l3_the_cascade_states_the_guide_s_list() {
    let text = run(r#"{"q": "zapatilas rojs", "relax": {"levels": ["drop_terms", "fuzzy"]}}"#);
    assert_eq!(
        relaxation_text(&text),
        SPEC_EXAMPLE.replace(r#""prefix","#, "")
    );
}

/// Runs `request` over the scenario of the module docs and returns the response's JSON, after checking that the one
/// hit is the document.
fn run(request: &str) -> String {
    let schema = SchemaBuilder::new("products")
        .field("title", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    // The scenario's settings are the defaults: SPEC states them, so a change of a default fails here.
    let relax = schema.relaxation();
    assert_eq!(relax, &RelaxationConfig::default());
    assert_eq!(relax.min_results, 1);
    assert_eq!(schema.synonyms(), &[] as &[Vec<String>]);
    let title = schema.field("title").unwrap().id();
    let mut db = Database::create_on(SimFile::new(), [8; 16], DatabaseOptions::default()).unwrap();
    db.create_collection(schema).unwrap();
    let doc = Document::new("p1").with(title, Value::String("zapatillas rojas".into()));
    db.put("products", &doc, Durability::Fsync).unwrap();
    db.commit().unwrap();

    let snapshot = db.snapshot();
    let c = snapshot.collection("products").unwrap();
    let request = QueryRequest::from_json(request, c.schema(), &QueryLimits::default()).unwrap();
    // A clock that does not move: the cascade's time budget never cuts it.
    let options = RunOptions::new()
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)));
    let response = request.run(c, &options).unwrap();
    let text = response.to_json(c.schema()).unwrap();
    let json: J = serde_json::from_str(&text).unwrap();
    assert_eq!(json["hits"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(json["hits"][0]["document"]["id"], "p1");
    text
}
