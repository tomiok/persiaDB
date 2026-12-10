//! persia embedded adapter: `Db::open` on a local file, the request JSON of SPEC §7.1.4, production defaults
//! (SPEC §14) except where the knob table says.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use compare_core::corpus::Doc;
use compare_core::engine::{Engine, EngineInfo, EngineOptions, Knob, Outcome, Segments};
use compare_core::query::{Filter, Kind, Query, SortSpec};
use persia::{Collection, CollectionSchema, Db, Document, Durability, OpenOptions};
use serde_json::{Value, json};

const COLLECTION: &str = "docs";
const FILE: &str = "bench.persia";

/// The collection: the shared schema (`compare_core::schema`) on persia's types. `en` is the shared analyzer.
fn schema_json() -> Value {
    json!({
        "name": COLLECTION,
        "fields": {
            "body": {"type": "text", "analyzer": "en", "positions": true, "k1": 1.2, "b": 0.75},
            "category": {"type": "keyword", "facet": true},
            "year": {"type": "i64"},
            "popularity": {"type": "i64"}
        }
    })
}

/// The `or` row's user text: the words as one OR group, `a OR b OR c` (SPEC §7.1.1), each as written. A word that is
/// itself the bare `OR` would be read as the operator, so it is quoted: `"OR"` searches the word.
fn or_text(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if w == "OR" {
                "\"OR\"".to_owned()
            } else {
                w.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

struct Persia {
    db: Option<Db>,
    docs: Collection,
    schema: CollectionSchema,
    path: PathBuf,
    /// The projection of every timed request: `none` unless the options say `all` (ROADMAP 15.2.21).
    projection: &'static str,
}

/// The projection the options ask for: `none` (the default, the id alone as on every engine) or `all`.
fn projection_of(opts: &EngineOptions) -> Result<&'static str> {
    match opts.projection.as_deref() {
        None | Some("none") => Ok("none"),
        Some("all") => Ok("all"),
        Some(other) => bail!("options.projection must be \"none\" or \"all\", not {other:?}"),
    }
}

fn open(path: &Path, block_cache_bytes: Option<u64>) -> Result<Db> {
    // Fsync is the default; set explicitly so a default change cannot move a number (BENCHMARKS.md §3.7).
    let mut options = OpenOptions::new().durability(Durability::Fsync);
    if let Some(bytes) = block_cache_bytes {
        options = options.block_cache_bytes(bytes);
    }
    options
        .open(path)
        .with_context(|| format!("open {}", path.display()))
}

impl Persia {
    fn from_db(db: Db, path: PathBuf, opts: &EngineOptions) -> Result<Self> {
        let docs = db.collection(COLLECTION)?;
        let schema = docs.schema()?;
        Ok(Self {
            db: Some(db),
            docs,
            schema,
            path,
            projection: projection_of(opts)?,
        })
    }

    fn db(&self) -> Result<&Db> {
        self.db.as_ref().context("database closed")
    }

    fn request(&self, query: &Query, variant: &str, k: usize) -> Result<Value> {
        let text = match query.kind {
            Kind::Phrase => format!("\"{}\"", query.text()),
            Kind::Or => or_text(&query.words),
            _ => query.text(),
        };
        let mut r = json!({"q": text, "limit": k, "projection": self.projection});
        let relax = match (query.kind, variant) {
            (Kind::Relevance, "default") | (_, "relaxed") => None,
            (Kind::Relevance, "fill10") => Some(json!({"min_results": 10, "fill": true})),
            (Kind::Relevance, other) => bail!("unknown relevance variant {other}"),
            (_, "exact") => Some(json!(false)),
            (_, other) => bail!("unknown variant {other}"),
        };
        if let Some(relax) = relax {
            r["relax"] = relax;
        }
        if let Some(Filter::Category(c)) = &query.filter {
            r["filter"] = json!({"term": ["category", c]});
        }
        if let Some(SortSpec::PopularityDesc) = query.sort {
            r["sort"] = json!([{"field": "popularity", "order": "desc"}]);
        }
        if let Some(f) = &query.facet {
            r["facets"] = json!([{"field": f, "size": 10}]);
        }
        Ok(r)
    }

    /// Segment count from `persia stats --json` (the CLI of this repository): the public API does not expose it.
    fn segments(cli: Option<&PathBuf>, path: &Path) -> Result<Option<u64>> {
        let Some(cli) = cli else { return Ok(None) };
        let out = Command::new(cli)
            .arg("stats")
            .arg(path)
            .arg("--json")
            .output()?;
        if !out.status.success() {
            bail!(
                "persia stats failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let v: Value = serde_json::from_slice(&out.stdout)?;
        let n = v["collections"]
            .as_array()
            .and_then(|c| c.iter().find(|c| c["name"] == COLLECTION))
            .and_then(|c| c["segments"].as_array())
            .map(|s| s.len() as u64);
        Ok(n)
    }
}

impl Engine for Persia {
    fn info(opts: &EngineOptions) -> Result<EngineInfo> {
        let sha = std::env::var("PERSIA_COMPARE_GIT_SHA")
            .unwrap_or_else(|_| "see env.git_sha".to_owned());
        Ok(EngineInfo {
            name: "persia".to_owned(),
            version: format!("git {sha} (path dependency, this checkout)"),
            category: "embedded".to_owned(),
            knobs: vec![
                Knob::new(
                    "OpenOptions::durability",
                    "Fsync",
                    "acknowledged write survives power loss (SPEC §8.2.1)",
                ),
                Knob::new(
                    "write path",
                    "put_batch(batch) then Db::commit() per batch",
                    "put_batch syncs the WAL once per batch; commit flushes the memtable to a segment and syncs, \
                     the analogue of Tantivy's commit per batch",
                ),
                Knob::new("body.analyzer", "en@1", "the shared analyzer (SPEC §6.3.3)"),
                Knob::new("body.positions", "true", "phrase rows (BENCHMARKS.md §3.1)"),
                Knob::new(
                    "body.k1 / body.b",
                    "1.2 / 0.75",
                    "SPEC §6.2 defaults, set explicitly",
                ),
                Knob::new("body.boost", "1.0", "default"),
                Knob::new("category", "keyword, facet: true", "filter and facet rows"),
                Knob::new("year / popularity", "i64", "range filter / sort"),
                Knob::new(
                    "or row",
                    "q: the words joined by ` OR `, relax: false",
                    "one OR group, any word matches, BM25F sum over the words held (SPEC §7.1.1, ADR-0074)",
                ),
                Knob::new(
                    "relax (exact rows)",
                    "false",
                    "typo tolerance off on exact rows (BENCHMARKS.md §7.4)",
                ),
                Knob::new(
                    "relax (relaxed variant)",
                    "collection defaults",
                    "enabled, min_results 1, levels default, fallback static_rank (recency without a static rank), \
                     budget_ms 50, expansion cap 50 (SPEC §7.6)",
                ),
                Knob::new(
                    "relax (relevance fill10)",
                    "{min_results: 10, fill: true}",
                    "DECISION.md rule 3",
                ),
                Knob::new("proximity", "false", "default (ADR-0036)"),
                Knob::new(
                    "projection",
                    projection_of(opts)?,
                    "`none`: id only, as on every engine; `all` only as a sweep knob of `profile` (ROADMAP 15.2.21)",
                ),
                Knob::new(
                    "block cache",
                    opts.block_cache_bytes.map_or_else(
                        || "default (SPEC §10.6)".to_owned(),
                        |b| format!("{b} bytes (sweep knob of `profile`, ROADMAP 15.2.21)"),
                    ),
                    "OpenOptions::block_cache_bytes",
                ),
                Knob::new("memtable / merges", "defaults", "SPEC §8.2, §8.5"),
            ],
        })
    }

    fn create(dir: &Path, opts: &EngineOptions) -> Result<Self> {
        let path = dir.join(FILE);
        let db = open(&path, opts.block_cache_bytes)?;
        db.create_collection_json(&schema_json().to_string())?;
        Self::from_db(db, path, opts)
    }

    fn index(&mut self, docs: &[Doc]) -> Result<()> {
        let batch = docs
            .iter()
            .map(|d| {
                let j = json!({
                    "id": d.id,
                    "body": d.fields.body,
                    "category": d.fields.category,
                    "year": d.fields.year,
                    "popularity": d.fields.popularity,
                });
                Document::from_json(&j.to_string(), &self.schema).map_err(anyhow::Error::from)
            })
            .collect::<Result<Vec<_>>>()?;
        self.docs.put_batch(&batch)?;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.db()?.commit()?;
        Ok(())
    }

    fn prepare_queries(&mut self, opts: &EngineOptions) -> Result<Segments> {
        // Close (joining merges and maintenance), read the segment count, reopen: persia's own policy decides the
        // count (SPEC §8.5); it is the target the Tantivy adapter is merged to.
        self.db.take().context("database closed")?.close()?;
        let n = Self::segments(opts.persia_cli.as_ref(), &self.path)?;
        *self = Self::from_db(
            open(&self.path, opts.block_cache_bytes)?,
            self.path.clone(),
            opts,
        )?;
        Ok(Segments {
            after_load: n,
            at_query: n,
        })
    }

    fn variants() -> &'static [&'static str] {
        &["exact", "relaxed"]
    }

    fn relevance_variants() -> &'static [&'static str] {
        &["fill10", "default"]
    }

    fn unsupported(_: Kind) -> Option<&'static str> {
        None
    }

    fn counters(&self) -> Option<std::collections::BTreeMap<String, u64>> {
        // A failure is printed, never swallowed: a sweep must not print null counters without saying why.
        let stats = match self.db.as_ref()?.block_cache_stats() {
            Ok(stats) => stats,
            Err(e) => {
                eprintln!("block_cache_stats failed; the counters are null: {e:#}");
                return None;
            }
        };
        Some(
            [
                ("block_cache.hits", stats.hits),
                ("block_cache.misses", stats.misses),
                ("block_cache.entries", stats.entries),
                ("block_cache.bytes", stats.bytes),
                ("block_cache.capacity", stats.capacity),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
        )
    }

    fn search(&mut self, query: &Query, variant: &str, k: usize) -> Result<Outcome> {
        let resp = self
            .docs
            .search_json(&self.request(query, variant, k)?.to_string())?;
        Ok(Outcome {
            ids: resp
                .hits
                .iter()
                .map(|h| h.document.id().to_owned())
                .collect(),
            level: (variant != "exact").then(|| resp.relaxation.level.to_string()),
            truncated: resp.relaxation.truncated,
            facet_values: resp.facets.first().map_or(0, |f| f.values.len()),
        })
    }

    fn doc_count(&mut self) -> Result<u64> {
        // Every document has exactly one category, so the facet over all documents counts them as a search sees
        // them (there is no count call in the public API).
        let req = json!({"q": "", "limit": 0, "relax": false, "facets": [{"field": "category", "size": 64}]});
        let resp = self.docs.search_json(&req.to_string())?;
        Ok(resp
            .facets
            .first()
            .map_or(0, |f| f.values.iter().map(|v| v.count).sum()))
    }

    fn fetch_body(&mut self, id: &str) -> Result<Option<String>> {
        let Some(json) = self.docs.get_json(id)? else {
            return Ok(None);
        };
        let v: Value = serde_json::from_str(&json)?;
        Ok(v["body"].as_str().map(str::to_owned))
    }

    fn close(mut self) -> Result<()> {
        if let Some(db) = self.db.take() {
            db.close()?;
        }
        Ok(())
    }

    fn open_cold(dir: &Path, opts: &EngineOptions) -> Result<Self> {
        let path = dir.join(FILE);
        Self::from_db(open(&path, opts.block_cache_bytes)?, path, opts)
    }
}

fn main() -> ExitCode {
    compare_core::adapter_main::main::<Persia>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_on_the_tiny_corpus() {
        let dir = tempfile::tempdir().unwrap();
        let r =
            compare_core::adapter_main::smoke_in::<Persia>(dir.path(), EngineOptions::default())
                .unwrap();
        assert!(r.correctness.passed, "{:?}", r.correctness.failures);
        assert_eq!(r.correctness.planted_found, r.correctness.planted_total);
        assert!(r.size_bytes > 0);
        for kind in [
            "term",
            "and",
            "phrase",
            "filtered",
            "sorted",
            "facet",
            "typo/exact",
            "typo/relaxed",
        ] {
            let row = r
                .rows
                .get(kind)
                .unwrap_or_else(|| panic!("no row {kind}: {:?}", r.rows.keys()));
            assert!(row.failed.is_none(), "{kind}: {:?}", row.failed);
            assert!(row.queries > 0, "{kind}");
        }
        // Exact rows find their source documents; the typo row needs relaxation.
        assert_eq!(r.rows["term"].zero_results, 0);
        assert_eq!(r.rows["phrase"].zero_results, 0);
        assert_eq!(
            r.relaxation["typo/exact"].zero_result_rate, 1.0,
            "{:?}",
            r.relaxation
        );
        assert!(r.relaxation["typo/relaxed"].zero_result_rate < 1.0);
        // The `or` row runs as one OR group (SPEC §7.1.1): every query holds words of its source document, so a
        // disjunction of them always finds it, and nothing is unsupported.
        let or = r
            .rows
            .get("or")
            .unwrap_or_else(|| panic!("no row or: {:?}", r.rows.keys()));
        assert!(or.failed.is_none(), "or: {:?}", or.failed);
        assert!(or.queries > 0);
        assert_eq!(or.zero_results, 0);
        assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
        assert_eq!(r.relevance.len(), 2);
    }

    fn or_query(words: &[&str]) -> Query {
        Query {
            id: "or-0".to_owned(),
            kind: Kind::Or,
            words: words.iter().map(|w| (*w).to_owned()).collect(),
            filter: None,
            sort: None,
            facet: None,
            source_doc: None,
            typo: None,
            qrels: Vec::new(),
        }
    }

    #[test]
    fn the_or_text_joins_the_words_and_quotes_a_bare_or() {
        assert_eq!(or_text(&["red".into(), "blue".into()]), "red OR blue");
        assert_eq!(
            or_text(&["red".into(), "OR".into(), "or".into()]),
            "red OR \"OR\" OR or"
        );
    }

    #[test]
    fn the_or_row_is_one_or_group_searched_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Persia::create(dir.path(), &EngineOptions::default()).unwrap();
        let query = or_query(&["red", "blue", "green"]);
        assert_eq!(
            engine.request(&query, "exact", 10).unwrap(),
            json!({"q": "red OR blue OR green", "limit": 10, "projection": "none", "relax": false})
        );
        engine
            .index(&[
                Doc::new("d1", "red shoes"),
                Doc::new("d2", "blue shoes"),
                Doc::new("d3", "red and blue scarf"),
                Doc::new("d4", "yellow hat"),
            ])
            .unwrap();
        engine.commit().unwrap();
        let mut ids = engine
            .search(&or_query(&["red", "blue"]), "exact", 10)
            .unwrap()
            .ids;
        // A group scores the sum of the operands a document holds (SPEC §7.1.1), as Tantivy's Should clauses do:
        // d3 holds both words and ranks first (BM25 by hand: about 1.11 against 0.76 for d1 and d2). A group
        // scored as its best operand would rank d3 last, its longer title lowering each term's score.
        assert_eq!(ids.first().map(String::as_str), Some("d3"));
        ids.sort();
        assert_eq!(ids, ["d1", "d2", "d3"]);
        engine.close().unwrap();
    }
}
