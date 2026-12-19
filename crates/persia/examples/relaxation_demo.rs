//! Zero-results avoidance (ROADMAP 10.3.2; SPEC §7.6): queries that match nothing as typed, and what the relaxation
//! cascade did to answer them anyway. A typo is corrected (L4 `fuzzy`), a word no document holds is dropped (L2
//! `drop_terms`), a query with no match at any level falls back to the collection's ranking (L5 `fallback`), and the
//! same queries with relaxation off return nothing, so the contrast is visible.
//!
//! ```sh
//! cargo run -p persia --example relaxation_demo
//! ```

use persia::{Db, FallbackOrder, RelaxLevel, RelaxOptions, SearchRequest, SearchResponse};

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(dir.path().join("notes.persia"))?;
    // `budget_ms` is the relaxation time budget, raised from its default (50 ms) to the largest it allows, so a slow
    // or busy machine does not cut the cascade short of the steps this program checks. An application keeps the
    // default, or what its latency allows: past the budget the cascade stops (L5 `fallback` still fills a page that
    // would be empty), and `Relaxation::truncated` is true.
    let notes = db.create_collection_json(
        r#"{"name": "notes", "fields": {"body": {"type": "text"}}, "relaxation": {"budget_ms": 60000}}"#,
    )?;
    notes.put_json(r#"{"id": "n1", "body": "hello world"}"#)?;
    notes.put_json(r#"{"id": "n2", "body": "hello again"}"#)?;
    notes.put_json(r#"{"id": "n3", "body": "goodbye"}"#)?;
    notes.commit()?;

    // L0 (`exact`) answers a query that matches: nothing applied.
    let page = notes.search(&SearchRequest::new("hello"))?;
    report("hello", &page);
    anyhow::ensure!(
        page.relaxation.level == RelaxLevel::Exact && page.relaxation.applied.is_empty()
    );
    anyhow::ensure!(ids(&page) == ["n1", "n2"] || ids(&page) == ["n2", "n1"]);

    // A typo: L0 finds nothing. L3 `prefix` builds a step too ("helo" is the last term and 2+ characters long,
    // SPEC §7.6), which finds nothing: no term starts with "helo". L4 `fuzzy` then corrects it to "hello" and says
    // so; `applied` lists both steps, in the order they were built.
    let page = notes.search(&SearchRequest::new("helo"))?;
    report("helo", &page);
    anyhow::ensure!(
        page.relaxation.level == RelaxLevel::Fuzzy,
        "{:?}",
        page.relaxation
    );
    anyhow::ensure!(
        page.relaxation.applied == ["prefix", "fuzzy"],
        "{:?}",
        page.relaxation.applied
    );
    let corrected = page.relaxation.corrected();
    anyhow::ensure!(
        matches!(corrected, [c] if c.original == "helo" && c.corrected == "hello"),
        "{corrected:?}"
    );
    anyhow::ensure!(page.relaxation.effective.as_deref() == Some("hello"));
    anyhow::ensure!(page.hits.iter().all(|h| h.level == RelaxLevel::Fuzzy));

    // A word no document holds: L2 `drop_terms` requires one of the two terms.
    let page = notes.search(&SearchRequest::new("hello zebra"))?;
    report("hello zebra", &page);
    anyhow::ensure!(
        page.relaxation.level == RelaxLevel::DropTerms,
        "{:?}",
        page.relaxation
    );
    anyhow::ensure!(
        page.relaxation.applied == ["drop_terms:75%"],
        "{:?}",
        page.relaxation.applied
    );
    anyhow::ensure!(page.relaxation.original.as_deref() == Some("hello zebra"));
    anyhow::ensure!(page.relaxation.effective.as_deref() == Some("hello"));
    anyhow::ensure!(page.hits.len() == 2);

    // Nothing matches at any level: L5 `fallback` ranks the collection by recency (no static rank), flagged as such.
    let page = notes.search(&SearchRequest::new("xyzzy"))?;
    report("xyzzy", &page);
    anyhow::ensure!(
        page.relaxation.level == RelaxLevel::Fallback,
        "{:?}",
        page.relaxation
    );
    anyhow::ensure!(page.relaxation.fallback() == Some(FallbackOrder::Recency));
    anyhow::ensure!(
        page.hits.len() == 3 && page.hits.iter().all(|h| h.level == RelaxLevel::Fallback)
    );

    // The contrast: with relaxation off, the same queries return nothing, and the response says L0 ran alone.
    for q in ["helo", "hello zebra", "xyzzy"] {
        let page = notes.search(&SearchRequest::new(q).relax(RelaxOptions::disabled()))?;
        println!("\"{q}\" with relax: false -> {} hits", page.hits.len());
        anyhow::ensure!(page.hits.is_empty(), "{q}: {:?}", ids(&page));
        anyhow::ensure!(
            page.relaxation.level == RelaxLevel::Exact && page.relaxation.applied.is_empty()
        );
    }

    db.close()?;
    Ok(())
}

fn ids(page: &SearchResponse) -> Vec<&str> {
    page.hits.iter().map(|h| h.document.id()).collect()
}

fn report(q: &str, page: &SearchResponse) {
    println!(
        "\"{q}\" -> {:?} at level {} (applied {:?}, effective {:?}, corrected {:?}, fallback {:?})",
        ids(page),
        page.relaxation.level,
        page.relaxation.applied,
        page.relaxation.effective,
        page.relaxation.corrected(),
        page.relaxation.fallback(),
    );
}
