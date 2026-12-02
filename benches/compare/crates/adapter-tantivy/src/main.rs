//! Tantivy embedded adapter (BENCHMARKS.md §4.1). Tantivy is the program under test here; this binary links it
//! and nothing else of an engine besides persia's stopword list (the shared analyzer definition).

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use compare_core::corpus::Doc;
use compare_core::engine::{Engine, EngineInfo, EngineOptions, Knob, Outcome, Segments};
use compare_core::query::{Filter, Kind, Query, SortSpec, read_queries};
use compare_core::schema::{ANALYZER, K};
use tantivy::aggregation::agg_req::Aggregations;
use tantivy::aggregation::{AggContextParams, AggregationCollector};
use tantivy::collector::TopDocs;
use tantivy::fieldnorm::FieldNormReader;
use tantivy::merge_policy::NoMergePolicy;
use tantivy::postings::BlockSegmentPostings;
use tantivy::query::{
    Bm25Weight, BooleanQuery, ConstScoreQuery, FuzzyTermQuery, Occur, PhraseQuery, Query as TQuery,
    TermQuery,
};
use tantivy::schema::{
    FAST, Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing,
    TextOptions, Value,
};
use tantivy::tokenizer::{
    AsciiFoldingFilter, Language, LowerCaser, RemoveLongFilter, SimpleTokenizer, Stemmer,
    StopWordFilter, TextAnalyzer,
};
use tantivy::{
    DocAddress, Index, IndexReader, IndexWriter, Order, ReloadPolicy, Searcher, TantivyDocument,
    Term,
};

/// Must match the `tantivy` pin in Cargo.toml (checked by a test).
const VERSION: &str = "0.27.0";
const TOKENIZER: &str = "shared_en";
/// Total indexing heap over all writer threads.
const WRITER_HEAP: usize = 256 * 1024 * 1024;

/// The shared analyzer on Tantivy's filters: same order as persia `en@1` (lowercase, stopwords, stem, fold), with
/// persia's stopword list verbatim. Differences are in EQUIVALENCE.md (tokenizer; long tokens dropped, not cut).
fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(ANALYZER.max_token_bytes + 1))
        .filter(LowerCaser)
        .filter(StopWordFilter::remove(
            ANALYZER.stopwords.iter().map(|w| (*w).to_owned()),
        ))
        .filter(Stemmer::new(Language::English))
        .filter(AsciiFoldingFilter)
        .build()
}

#[derive(Clone, Copy)]
struct Fields {
    id: Field,
    body: Field,
    category: Field,
    year: Field,
    popularity: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let body_opts = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_stored();
    let id = b.add_text_field("id", STRING | STORED);
    let body = b.add_text_field("body", body_opts);
    let category = b.add_text_field("category", STRING | FAST);
    let year = b.add_i64_field("year", INDEXED | FAST);
    let popularity = b.add_i64_field("popularity", FAST);
    (
        b.build(),
        Fields {
            id,
            body,
            category,
            year,
            popularity,
        },
    )
}

fn fields_of(schema: &Schema) -> Result<Fields> {
    Ok(Fields {
        id: schema.get_field("id")?,
        body: schema.get_field("body")?,
        category: schema.get_field("category")?,
        year: schema.get_field("year")?,
        popularity: schema.get_field("popularity")?,
    })
}

struct Tantivy {
    index: Index,
    /// Built once: query analysis must not rebuild the stopword set and stemmer inside a timed search.
    analyzer: TextAnalyzer,
    writer: Option<IndexWriter>,
    reader: IndexReader,
    f: Fields,
}

fn reader(index: &Index) -> Result<IndexReader> {
    Ok(index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?)
}

impl Tantivy {
    fn searcher(&self) -> Searcher {
        self.reader.searcher()
    }

    /// The analyzed terms of one word, as the index holds them.
    fn terms(&mut self, word: &str) -> Vec<String> {
        let mut s = self.analyzer.token_stream(word);
        let mut out = Vec::new();
        while s.advance() {
            out.push(s.token().text.clone());
        }
        out
    }

    fn term(&self, text: &str) -> Term {
        Term::from_field_text(self.f.body, text)
    }

    fn term_query(&self, text: &str) -> Box<dyn TQuery> {
        Box::new(TermQuery::new(
            self.term(text),
            IndexRecordOption::WithFreqs,
        ))
    }

    /// Fuzzy distance as persia's L4 sets it (SPEC §7.6): 1 for 4–7 characters, 2 for 8 or more, none below 4.
    fn fuzzy_query(&self, text: &str) -> Box<dyn TQuery> {
        match text.chars().count() {
            0..=3 => self.term_query(text),
            4..=7 => Box::new(FuzzyTermQuery::new(self.term(text), 1, true)),
            _ => Box::new(FuzzyTermQuery::new(self.term(text), 2, true)),
        }
    }

    fn text_query(&mut self, q: &Query, variant: &str) -> Result<Option<Box<dyn TQuery>>> {
        let mut terms: Vec<String> = Vec::new();
        for w in &q.words {
            terms.extend(self.terms(w));
        }
        if terms.is_empty() {
            return Ok(None);
        }
        let occur_all = |qs: Vec<Box<dyn TQuery>>, o: Occur| -> Box<dyn TQuery> {
            if qs.len() == 1 {
                qs.into_iter()
                    .next()
                    .unwrap_or_else(|| Box::new(BooleanQuery::new(vec![])))
            } else {
                Box::new(BooleanQuery::new(qs.into_iter().map(|x| (o, x)).collect()))
            }
        };
        let tq = |t: &String| self.term_query(t);
        let query = match (q.kind, variant) {
            (Kind::Phrase, "exact") if terms.len() > 1 => Box::new(PhraseQuery::new(
                terms.iter().map(|t| self.term(t)).collect(),
            )) as Box<dyn TQuery>,
            (Kind::Or, "exact") | (Kind::Relevance, "or") => {
                occur_all(terms.iter().map(tq).collect(), Occur::Should)
            }
            (Kind::Relevance, "and") | (_, "exact" | "plain") => {
                occur_all(terms.iter().map(tq).collect(), Occur::Must)
            }
            (_, "fuzzy") => occur_all(
                terms.iter().map(|t| self.fuzzy_query(t)).collect(),
                Occur::Must,
            ),
            (_, other) => bail!("unknown variant {other}"),
        };
        Ok(Some(match &q.filter {
            Some(Filter::Category(c)) => {
                let filter = TermQuery::new(
                    Term::from_field_text(self.f.category, c),
                    IndexRecordOption::Basic,
                );
                Box::new(BooleanQuery::new(vec![
                    (Occur::Must, query),
                    (
                        Occur::Must,
                        Box::new(ConstScoreQuery::new(Box::new(filter), 0.0)),
                    ),
                ]))
            }
            None => query,
        }))
    }

    fn ids(
        &self,
        searcher: &Searcher,
        addrs: impl IntoIterator<Item = DocAddress>,
    ) -> Result<Vec<String>> {
        addrs
            .into_iter()
            .map(|a| {
                let d: TantivyDocument = searcher.doc(a)?;
                d.get_first(self.f.id)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .context("hit without id")
            })
            .collect()
    }
}

impl Engine for Tantivy {
    fn info(_opts: &EngineOptions) -> Result<EngineInfo> {
        Ok(EngineInfo {
            name: "tantivy".to_owned(),
            version: format!("tantivy {VERSION} (crates.io, exact pin)"),
            category: "embedded".to_owned(),
            knobs: vec![
                Knob::new(
                    "IndexWriter::commit",
                    "after every batch",
                    "fsyncs segment files and meta.json before it returns",
                ),
                Knob::new(
                    "Index::writer heap",
                    format!("{WRITER_HEAP} bytes"),
                    "split over min(cores, 8) indexing threads",
                ),
                Knob::new(
                    "merge policy",
                    "LogMergePolicy (default)",
                    "during the load",
                ),
                Knob::new(
                    "segment parity",
                    "wait_merging_threads, then merge to the persia segment count (EngineOptions::target_segments)",
                    "NoMergePolicy afterwards; BENCHMARKS.md §3.1",
                ),
                Knob::new(
                    "body tokenizer",
                    "SimpleTokenizer, RemoveLongFilter(256), LowerCaser, StopWordFilter(persia en list), \
                     Stemmer(English), AsciiFoldingFilter",
                    "closest chain to persia en@1; SimpleTokenizer splits on non-alphanumerics, not UAX#29",
                ),
                Knob::new(
                    "body index option",
                    "WithFreqsAndPositions, stored",
                    "phrase rows; stored for the round-trip check",
                ),
                Knob::new(
                    "BM25",
                    "k1 1.2, b 0.75",
                    "Tantivy's fixed constants; BM25, not BM25F",
                ),
                Knob::new(
                    "category",
                    "STRING | FAST",
                    "filter (const score 0) and terms aggregation for facets",
                ),
                Knob::new(
                    "year / popularity",
                    "i64 INDEXED|FAST / FAST",
                    "range filter / sort by fast field",
                ),
                Knob::new(
                    "typo (fuzzy variant)",
                    "FuzzyTermQuery per term, distance 1 (4–7 chars) / 2 (≥ 8), transposition 1",
                    "persia L4's distances",
                ),
                Knob::new("typo (plain variant)", "no tolerance", "exact terms"),
                Knob::new(
                    "relevance or / and",
                    "BooleanQuery Should / Must of TermQuery",
                    "or = the query parser's default",
                ),
                Knob::new(
                    "reader reload",
                    "Manual, after prepare",
                    "every query sees the whole committed corpus",
                ),
            ],
        })
    }

    fn create(dir: &Path, _opts: &EngineOptions) -> Result<Self> {
        let (schema, f) = schema();
        let index = Index::create_in_dir(dir, schema)?;
        index.tokenizers().register(TOKENIZER, analyzer());
        let writer = index.writer(WRITER_HEAP)?;
        let reader = reader(&index)?;
        Ok(Self {
            index,
            analyzer: analyzer(),
            writer: Some(writer),
            reader,
            f,
        })
    }

    fn index(&mut self, docs: &[Doc]) -> Result<()> {
        let w = self.writer.as_ref().context("writer closed")?;
        for d in docs {
            let mut td = TantivyDocument::default();
            td.add_text(self.f.id, &d.id);
            td.add_text(self.f.body, &d.fields.body);
            td.add_text(self.f.category, &d.fields.category);
            td.add_i64(self.f.year, d.fields.year);
            td.add_i64(self.f.popularity, d.fields.popularity);
            w.add_document(td)?;
        }
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.writer.as_mut().context("writer closed")?.commit()?;
        Ok(())
    }

    fn prepare_queries(&mut self, opts: &EngineOptions) -> Result<Segments> {
        if let Some(w) = self.writer.take() {
            w.wait_merging_threads()?;
        }
        let after_load = self.index.searchable_segment_ids()?.len() as u64;
        if let Some(target) = opts.target_segments.filter(|&t| t > 0 && t < after_load) {
            let mut w: IndexWriter = self.index.writer(WRITER_HEAP)?;
            w.set_merge_policy(Box::new(NoMergePolicy));
            // Merge the smallest segments together until `target` remain, as one merge of the
            // `after_load - target + 1` smallest: the larger segments stay as the load left them.
            let metas = self.index.searchable_segment_metas()?;
            let mut by_size: Vec<_> = metas.iter().map(|m| (m.num_docs(), m.id())).collect();
            by_size.sort_by_key(|(n, _)| *n);
            let take = usize::try_from(after_load - target + 1)?;
            let ids: Vec<_> = by_size.iter().take(take).map(|(_, id)| *id).collect();
            w.merge(&ids).wait()?;
            w.wait_merging_threads()?;
        }
        self.reader.reload()?;
        let at_query = self.index.searchable_segment_ids()?.len() as u64;
        Ok(Segments {
            after_load: Some(after_load),
            at_query: Some(at_query),
        })
    }

    fn variants() -> &'static [&'static str] {
        &["plain", "fuzzy"]
    }

    fn relevance_variants() -> &'static [&'static str] {
        &["or", "and"]
    }

    fn unsupported(_kind: Kind) -> Option<&'static str> {
        None
    }

    fn search(&mut self, q: &Query, variant: &str, k: usize) -> Result<Outcome> {
        let searcher = self.searcher();
        let Some(query) = self.text_query(q, variant)? else {
            return Ok(Outcome::default());
        };
        let top = TopDocs::with_limit(k);
        let (addrs, facet_values): (Vec<DocAddress>, usize) = match (q.sort, &q.facet) {
            (Some(SortSpec::PopularityDesc), _) => {
                let hits = searcher.search(
                    &query,
                    &top.order_by_fast_field::<i64>("popularity", Order::Desc),
                )?;
                (hits.into_iter().map(|(_, a)| a).collect(), 0)
            }
            (None, Some(facet)) => {
                let aggs: Aggregations = serde_json::from_value(
                    serde_json::json!({"f": {"terms": {"field": facet, "size": 10}}}),
                )?;
                let agg = AggregationCollector::from_aggs(aggs, AggContextParams::default());
                let (hits, res) = searcher.search(&query, &(top.order_by_score(), agg))?;
                let v = serde_json::to_value(&res)?;
                let n = v["f"]["buckets"].as_array().map_or(0, Vec::len);
                (hits.into_iter().map(|(_, a)| a).collect(), n)
            }
            (None, None) => {
                let hits = searcher.search(&query, &top.order_by_score())?;
                (hits.into_iter().map(|(_, a)| a).collect(), 0)
            }
        };
        Ok(Outcome {
            ids: self.ids(&searcher, addrs)?,
            level: (variant != "exact").then(|| variant.to_owned()),
            truncated: false,
            facet_values,
        })
    }

    fn doc_count(&mut self) -> Result<u64> {
        Ok(self.searcher().num_docs())
    }

    fn fetch_body(&mut self, id: &str) -> Result<Option<String>> {
        let searcher = self.searcher();
        let q = TermQuery::new(
            Term::from_field_text(self.f.id, id),
            IndexRecordOption::Basic,
        );
        let hits = searcher.search(&q, &TopDocs::with_limit(2).order_by_score())?;
        let Some((_, addr)) = hits.first() else {
            return Ok(None);
        };
        let d: TantivyDocument = searcher.doc(*addr)?;
        Ok(d.get_first(self.f.body)
            .and_then(|v| v.as_str())
            .map(str::to_owned))
    }

    fn close(mut self) -> Result<()> {
        if let Some(w) = self.writer.take() {
            w.wait_merging_threads()?;
        }
        Ok(())
    }

    fn open_cold(dir: &Path, _opts: &EngineOptions) -> Result<Self> {
        let index = Index::open_in_dir(dir)?;
        index.tokenizers().register(TOKENIZER, analyzer());
        let f = fields_of(&index.schema())?;
        let reader = reader(&index)?;
        Ok(Self {
            index,
            analyzer: analyzer(),
            writer: None,
            reader,
            f,
        })
    }
}

/// Tantivy's postings block: 128 documents, the last block of a list shorter (`COMPRESSION_BLOCK_SIZE`, not exported).
const BLOCK: u32 = 128;

/// What one segment's walk of a term counted (the columns of `crates/persia-engine/tests/search_counters.rs` that
/// have a Tantivy counterpart).
#[derive(Debug, Default, Clone, Copy)]
struct TermCounts {
    df: u64,
    blocks: u64,
    decoded: u64,
    skipped: u64,
    ideal: u64,
    scored: u64,
    kept: u64,
    threshold_updates: u64,
}

impl TermCounts {
    fn add(&mut self, o: &Self) {
        self.df += o.df;
        self.blocks += o.blocks;
        self.decoded += o.decoded;
        self.skipped += o.skipped;
        self.ideal += o.ideal;
        self.scored += o.scored;
        self.kept += o.kept;
        self.threshold_updates += o.threshold_updates;
    }
}

/// The top-`k` scores of one segment, as `TopNHeap` keeps them: a push only when the score beats the threshold,
/// the threshold the k-th best once `k` are kept (`Score::MIN` before).
struct TopScores {
    k: usize,
    kept: Vec<f32>,
}

impl TopScores {
    fn threshold(&self) -> f32 {
        if self.kept.len() == self.k {
            self.kept.first().copied().unwrap_or(f32::MIN)
        } else {
            f32::MIN
        }
    }

    /// Keeps `score`; `true` when it changed the threshold (the heap was full).
    fn push(&mut self, score: f32) -> bool {
        let pos = self.kept.partition_point(|s| *s < score);
        self.kept.insert(pos, score);
        if self.kept.len() > self.k {
            self.kept.remove(0);
            true
        } else {
            false
        }
    }
}

/// One segment's walk of a term, mirroring `block_wand_single_scorer` (`tantivy/src/query/boolean_query/
/// block_wand_union.rs`) through the public API: a block whose bound is at most the current threshold is skipped
/// without decoding it; any other block is decoded and every document in it scored (the scorer never stops inside a
/// block). The bound of a full block is the skip list's block max; the last, partial block has none in the skip
/// list, so the scorer reads the term's max score for it (`BlockSegmentPostings::block_max_score` when the block is
/// not loaded), which never skips it. `ideal` is the blocks whose bound is at most the segment's final threshold.
fn walk_term(
    postings: &mut BlockSegmentPostings,
    norms: &FieldNormReader,
    weight: &Bm25Weight,
) -> TermCounts {
    let df = postings.doc_freq();
    let full = u64::from(df / BLOCK);
    let blocks = u64::from(df.div_ceil(BLOCK));
    let mut c = TermCounts {
        df: u64::from(df),
        blocks,
        ..TermCounts::default()
    };
    let mut top = TopScores {
        k: K,
        kept: Vec::with_capacity(K + 1),
    };
    let mut bounds = Vec::with_capacity(usize::try_from(blocks).unwrap_or(0));
    for b in 0..blocks {
        // `read_block_postings` and `advance` load every block this tool visits: the count of what the scorer
        // would decode is `decoded`, not what this walk decodes.
        let bound = if b < full {
            postings.block_max_score(norms, weight)
        } else {
            weight.max_score()
        };
        bounds.push(bound);
        if bound <= top.threshold() {
            c.skipped += 1;
        } else {
            c.decoded += 1;
            let docs = postings.docs();
            let freqs = postings.freqs();
            for (doc, tf) in docs.iter().zip(freqs) {
                c.scored += 1;
                let score = weight.score(norms.fieldnorm_id(*doc), *tf);
                if score > top.threshold() {
                    c.kept += 1;
                    if top.push(score) {
                        c.threshold_updates += 1;
                    }
                }
            }
        }
        if b + 1 < blocks {
            postings.advance();
        }
    }
    if top.kept.len() == K {
        let final_threshold = top.threshold();
        c.ideal = bounds.iter().filter(|b| **b <= final_threshold).count() as u64;
    }
    c
}

/// `adapter-tantivy term-counters <index dir> <queries.jsonl>` (ROADMAP 15.2.30): what Tantivy's block-max WAND
/// does on each `term` query of the file, per segment and summed, counted through the public API (`walk_term`).
/// The same request as the harness's `term` row (one term, top `K` by score); the index is one a `trial` left in
/// place. Context, never a measured row.
fn term_counters(dir: &Path, queries: &Path) -> Result<()> {
    let index = Index::open_in_dir(dir)?;
    index.tokenizers().register(TOKENIZER, analyzer());
    let f = fields_of(&index.schema())?;
    let searcher = reader(&index)?.searcher();
    let mut analyzer = analyzer();
    let queries = read_queries(queries)?;
    println!(
        "index {}: {} segments, {} documents",
        dir.display(),
        searcher.segment_readers().len(),
        searcher.num_docs()
    );
    println!(
        "| query | words | terms | df per segment | df | blocks | decoded | skipped actual | skipped ideal | docs scored | heap kept | threshold updates |"
    );
    for q in queries.iter().filter(|q| q.kind == Kind::Term) {
        let mut tokens = Vec::new();
        for w in &q.words {
            let mut s = analyzer.token_stream(w);
            while s.advance() {
                tokens.push(s.token().text.clone());
            }
        }
        let terms: Vec<Term> = tokens
            .iter()
            .map(|t| Term::from_field_text(f.body, t))
            .collect();
        let [term] = terms.as_slice() else {
            println!(
                "| {} | {} | {} | not one term: skipped | | | | | | | | |",
                q.id,
                q.words.join(" "),
                tokens.join(" ")
            );
            continue;
        };
        let weight = Bm25Weight::for_terms(&searcher, &terms)?;
        let mut sum = TermCounts::default();
        let mut dfs = Vec::new();
        for reader in searcher.segment_readers() {
            let inverted = reader.inverted_index(f.body)?;
            let Some(mut postings) =
                inverted.read_block_postings(term, IndexRecordOption::WithFreqs)?
            else {
                dfs.push(0);
                continue;
            };
            let norms = reader.get_fieldnorms_reader(f.body)?;
            let c = walk_term(&mut postings, &norms, &weight);
            dfs.push(c.df);
            sum.add(&c);
        }
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            q.id,
            q.words.join(" "),
            tokens.join(" "),
            dfs.iter().map(u64::to_string).collect::<Vec<_>>().join("+"),
            sum.df,
            sum.blocks,
            sum.decoded,
            sum.skipped,
            sum.ideal,
            sum.scored,
            sum.kept,
            sum.threshold_updates
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    // A side tool of ROADMAP 15.2.30, outside the harness's subcommands: `term-counters <index dir> <queries>`.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("term-counters") {
        let (Some(dir), Some(queries)) = (args.get(2), args.get(3)) else {
            eprintln!("usage: adapter-tantivy term-counters <index dir> <queries.jsonl>");
            return ExitCode::FAILURE;
        };
        return match term_counters(Path::new(dir), Path::new(queries)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("term-counters: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    compare_core::adapter_main::main::<Tantivy>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_the_pin() {
        let manifest = include_str!("../../../Cargo.toml");
        assert!(
            manifest.contains(&format!("tantivy = \"={VERSION}\"")),
            "update VERSION with the pin"
        );
    }

    #[test]
    fn analyzer_follows_the_shared_definition() {
        let mut a = analyzer();
        let mut s = a.token_stream("The Running Foxes in Zürich");
        let mut out = Vec::new();
        while s.advance() {
            out.push(s.token().text.clone());
        }
        // `the` and `in` are on persia's list; stemmed, then folded.
        assert_eq!(out, ["run", "fox", "zurich"]);
    }

    #[test]
    fn smoke_on_the_tiny_corpus() {
        let dir = tempfile::tempdir().unwrap();
        let opts = EngineOptions {
            target_segments: Some(2),
            ..EngineOptions::default()
        };
        let r = compare_core::adapter_main::smoke_in::<Tantivy>(dir.path(), opts).unwrap();
        assert!(r.correctness.passed, "{:?}", r.correctness.failures);
        assert!(r.segments.at_query.unwrap() <= 2, "{:?}", r.segments);
        for kind in [
            "term",
            "and",
            "or",
            "phrase",
            "filtered",
            "sorted",
            "facet",
            "typo/plain",
            "typo/fuzzy",
        ] {
            let row = r
                .rows
                .get(kind)
                .unwrap_or_else(|| panic!("no row {kind}: {:?}", r.rows.keys()));
            assert!(row.failed.is_none(), "{kind}: {:?}", row.failed);
        }
        assert_eq!(r.rows["term"].zero_results, 0);
        assert_eq!(r.rows["phrase"].zero_results, 0);
        assert_eq!(
            r.relaxation["typo/plain"].zero_result_rate, 1.0,
            "{:?}",
            r.relaxation
        );
        assert!(r.relaxation["typo/fuzzy"].zero_result_rate < 1.0);
        assert!(r.unsupported.is_empty());
    }
}
