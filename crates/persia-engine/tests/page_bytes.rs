//! `RunOptions::page_bytes`, the bound on a page's documents while they are read (ROADMAP 13.0.35; SPEC §12.2).
//!
//! Invariants:
//! 1. A page is refused, `RequestError::PageTooLong` with the bound, exactly from one bound down, and that bound is
//!    between the bytes of the page's strings and the bytes of its documents as JSON: over the whole page, whichever
//!    segments, memtable and relaxation steps its hits came from.
//! 2. Under every bound it is not refused at, the page is the one of a search without a bound.
//! 3. The projection comes first: a page of ids is held to the bytes of its ids.

#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::sync::Arc;

use persia_engine::db::{Database, DatabaseOptions, ManualClock, Threads};
use persia_engine::document::{Document, Value};
use persia_engine::query::QueryLimits;
use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
use persia_engine::search::RequestError;
use persia_engine::search::request::{QueryRequest, QueryRequestError, QueryResults, RunOptions};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

/// The bytes of a document's filler.
const FILLER: usize = 1_000;

/// Six documents, `a` to `f`: two segments of two, two in the memtable. The odd ones hold both words of `red shoes`,
/// the others one of them, so that a relaxed search finds them on different steps.
fn database() -> Database<SimFile> {
    let schema = SchemaBuilder::new("shoes")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field("filler", FieldKind::Stored)
        .build()
        .unwrap();
    let field = |name: &str| schema.field(name).unwrap().id();
    let (title, filler) = (field("title"), field("filler"));
    let options = DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        ..DatabaseOptions::default()
    };
    let mut db = Database::create_on(SimFile::new(), [35; 16], options).unwrap();
    db.create_collection(schema).unwrap();
    for (n, id) in ["a", "b", "c", "d", "e", "f"].into_iter().enumerate() {
        let text = if n % 2 == 0 { "red shoes" } else { "red hat" };
        let doc = Document::new(id)
            .with(title, Value::String(text.into()))
            .with(filler, Value::Json("x".repeat(FILLER).into()));
        db.put("shoes", &doc, Durability::Fsync).unwrap();
        if n == 1 || n == 3 {
            db.commit().unwrap();
        }
    }
    db
}

fn options() -> RunOptions {
    RunOptions::new()
        .threads(Threads::Current)
        .budget_clock(Arc::new(ManualClock::new(0)))
}

/// The ids of the page, and the bytes of its documents as JSON.
fn page(
    db: &Database<SimFile>,
    request: &str,
    run: &RunOptions,
) -> Result<(Vec<String>, usize), QueryRequestError> {
    let snapshot = db.snapshot();
    let c = snapshot.collection("shoes").unwrap();
    let parsed = QueryRequest::from_json(request, c.schema(), &QueryLimits::default()).unwrap();
    let response = parsed.run(c, run)?;
    let documents: Vec<&Document> = match &response.results {
        QueryResults::Plain(results) => results.hits.iter().map(|hit| &hit.document).collect(),
        QueryResults::Relaxed(results) => {
            results.hits.iter().map(|hit| &hit.hit.document).collect()
        }
        other => panic!("{other:?}"),
    };
    Ok((
        documents.iter().map(|doc| doc.id().to_owned()).collect(),
        documents
            .iter()
            .map(|doc| doc.to_json(c.schema()).unwrap().len())
            .sum(),
    ))
}

#[test]
fn a_page_is_refused_from_the_bytes_of_all_its_documents_down() {
    let db = database();
    for (request, hits, strings) in [
        (r#"{"q": "red", "relax": false}"#, 6, 6 * FILLER),
        (r#"{"q": "red", "relax": false, "limit": 2}"#, 2, 2 * FILLER),
        (
            r#"{"q": "red shoes", "relax": {"min_results": 6}}"#,
            6,
            6 * FILLER,
        ),
        (
            r#"{"q": "red shoes", "relax": {"min_results": 6}, "limit": 5}"#,
            5,
            5 * FILLER,
        ),
        (
            r#"{"q": "red shoes", "relax": {"min_results": 6}, "offset": 2}"#,
            4,
            4 * FILLER,
        ),
        (
            r#"{"q": "red shoes", "relax": {"min_results": 6}, "projection": "none"}"#,
            6,
            6,
        ),
        // Read whole, and held to what the projection leaves.
        (
            r#"{"q": "red", "relax": false, "projection": ["title"]}"#,
            6,
            6 * 7,
        ),
        (
            r#"{"q": "red", "relax": false, "projection": "none"}"#,
            6,
            6,
        ),
    ] {
        let (ids, bytes) = page(&db, request, &options()).unwrap();
        assert_eq!(ids.len(), hits, "{request}");
        // The largest bound the page is refused at.
        let (mut refused, mut answered) = (0, bytes);
        assert_eq!(
            page(&db, request, &options().page_bytes(bytes)).unwrap().0,
            ids,
            "{request}: at the bytes of its documents"
        );
        while answered - refused > 1 {
            let max = refused.midpoint(answered);
            match page(&db, request, &options().page_bytes(max)) {
                Ok((found, _)) => {
                    assert_eq!(found, ids, "{request}: at {max}");
                    answered = max;
                }
                Err(QueryRequestError::Request(RequestError::PageTooLong { max: named })) => {
                    assert_eq!(named, max, "{request}");
                    refused = max;
                }
                Err(e) => panic!("{request}: at {max}: {e:?}"),
            }
        }
        assert!(
            answered >= strings && answered <= bytes,
            "{request}: answered from {answered}, with {strings} bytes of strings and {bytes} of documents"
        );
    }
}

#[test]
fn an_empty_page_is_within_every_bound() {
    let db = database();
    for request in [
        r#"{"q": "red", "relax": false, "limit": 0}"#,
        r#"{"q": "nothing", "relax": false}"#,
    ] {
        let (ids, bytes) = page(&db, request, &options().page_bytes(0)).unwrap();
        assert!(ids.is_empty() && bytes == 0, "{request}: {ids:?}");
    }
}
