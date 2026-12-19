//! The README quickstart as a whole program (ROADMAP 10.3.2): open a database, create a collection, put three
//! documents, commit, run a ranked search and a search with a typo, and check what came back. The README opens
//! `app.persia` in the working directory; this program opens it in a temporary directory, so it leaves nothing behind,
//! and sets the collection's relaxation budget (below), which the README leaves at its default.
//!
//! ```sh
//! cargo run -p persia --example quickstart
//! ```

use persia::{Db, RelaxLevel, SearchRequest};

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.persia");
    let db = Db::open(&path)?; // creates app.persia: it did not exist
    println!("opened {}", path.display());

    // `budget_ms` is the relaxation time budget, raised from its default (50 ms) to the largest it allows, so a slow
    // or busy machine does not cut the typo search below short of the fuzzy step it checks. An application keeps the
    // default, or what its latency allows: past the budget the cascade stops (L5 `fallback` still fills a page that
    // would be empty), and `Relaxation::truncated` is true.
    let notes = db.create_collection_json(
        r#"{"name": "notes", "fields": {"body": {"type": "text"}}, "relaxation": {"budget_ms": 60000}}"#,
    )?;
    notes.put_json(r#"{"id": "n1", "body": "Hello, world"}"#)?;
    notes.put_json(r#"{"id": "n2", "body": "hello, hello again"}"#)?;
    notes.put_json(r#"{"id": "n3", "body": "goodbye"}"#)?;
    notes.commit()?;
    println!("put 3 documents into {:?} and committed", notes.name());

    // Ranked with BM25F: "n2" says hello twice, so it ranks first. "goodbye" does not match.
    let page = notes.search(&SearchRequest::new("hello"))?;
    let ids: Vec<&str> = page.hits.iter().map(|h| h.document.id()).collect();
    println!("search \"hello\": {ids:?}");
    anyhow::ensure!(ids == ["n2", "n1"], "ranked {ids:?}, expected [n2, n1]");
    anyhow::ensure!(
        page.relaxation.level == RelaxLevel::Exact,
        "the exact query had hits, no relaxation needed"
    );

    // A typo still returns hits, and the response says how the query was relaxed.
    let page = notes.search(&SearchRequest::new("helo"))?;
    let ids: Vec<&str> = page.hits.iter().map(|h| h.document.id()).collect();
    println!(
        "search \"helo\": {ids:?}, relaxed to level {} with corrections {:?}",
        page.relaxation.level,
        page.relaxation.corrected()
    );
    anyhow::ensure!(
        !page.hits.is_empty(),
        "a typo must not return an empty page"
    );
    anyhow::ensure!(page.relaxation.level == RelaxLevel::Fuzzy);
    let corrected = page.relaxation.corrected();
    anyhow::ensure!(
        matches!(corrected, [c] if c.original == "helo" && c.corrected == "hello"),
        "unexpected corrections {corrected:?}"
    );

    db.close()?; // the final commit, then the writer lock is free
    println!("closed");
    Ok(())
}
