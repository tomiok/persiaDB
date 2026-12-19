//! Why a document scores what it does (SPEC §7.7, ROADMAP 7.7.1): the plan's tree evaluated on one document, each
//! word with its BM25F parts per field (SPEC §7.2).
//!
//! An explanation reads the same postings and norms a matcher does and sums in the same order, so its score is the
//! hit's, bit for bit. The tree is built once per view, its leaves exhaustive matchers, and the documents asked are
//! walked in docid order, each `bool` selecting its filters once (ROADMAP 7.7.2): the hits of a page in a view cost
//! about one unpruned search of it.

use roaring::RoaringBitmap;

use crate::query::Filter;
use crate::relax::RelaxLevel;
use crate::schema::FieldId;
use crate::score::{TermScorer, saturate};
use crate::segment::{ReadError, norms};
use crate::view::{KeyReader, SearchView};

use super::boolean::Scale;
use super::check::Check;
use super::filter::{Selections, select};
use super::phrase::PhraseMatcher;
use super::plan::{Node, phrase_matcher, word_matcher};
use super::proximity::{Proximity, Words};
use super::word::WordMatcher;
use super::{Matcher, Pruning, sum_in_order};

/// How a document's score adds up (SPEC §7.7): a tree like the query's, with only the clauses that match it.
///
/// A request with `explain` carries one per hit; its [`score`](Self::score) is the hit's, bit for bit.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(TextOptions::default())).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("red").with_explain(true).with_relax(RelaxOptions::disabled());
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let hit = &results.hits[0];
/// let explanation = hit.explanation.as_ref().ok_or("no explanation")?;
/// assert_eq!(explanation.score(), hit.score);
/// assert!(matches!(explanation, Explanation::Word(word) if word.fields[0].field == title));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Explanation {
    /// A `term`, a `combined`, or a term a `prefix` or `fuzzy` kept.
    Word(WordExplanation),
    /// A `phrase`.
    Phrase(PhraseExplanation),
    /// A `bool`: the sum of its `must` clauses, then its proximity bonus, then the sum of its matching `should`
    /// clauses, each in query order. Filters and `must_not` clauses score nothing and are left out.
    Bool {
        /// The score.
        score: f64,
        /// Every `must` clause, in query order.
        must: Vec<Explanation>,
        /// The proximity bonus of its adjacent `must` words (SPEC §7.2), when it has a pair and the plan scores
        /// them.
        proximity: Option<ProximityExplanation>,
        /// The `should` clauses the document matches, in query order.
        should: Vec<Explanation>,
    },
    /// A `boost` (or a `fuzzy` term's edit-distance weight, SPEC §7.1): its query's score times `boost`.
    Boost {
        /// The score.
        score: f64,
        /// The factor.
        boost: f64,
        /// The query boosted.
        query: Box<Explanation>,
    },
    /// A `constant_score`: `score` whatever its query scores.
    Constant {
        /// The score.
        score: f64,
        /// The query, which only has to match.
        query: Box<Explanation>,
    },
    /// `match_all`, or a `bool` with neither `must` nor `should`: 0.
    All,
    /// A hit of the relaxation cascade's L5 `fallback` (SPEC §7.6, §7.7), which no query word scores: its score is the
    /// collection's static rank (SPEC §6.2.3), 0 without one or with one of `weight` 0.
    StaticRank {
        /// The score.
        score: f64,
        /// The static rank field's value as the static rank reads it (a `datetime` in microseconds); `None` when the
        /// document has no value, and when the collection has no static rank or one of `weight` 0: L5 then ranks by
        /// recency and reads no value (SPEC §7.6, §7.7), so none is stated, also for a document that has one.
        value: Option<f64>,
    },
    /// A hit of a query in a collection with a static rank (SPEC §6.2.3, §7.2, §7.7, ROADMAP 10.1.45): the query's tree,
    /// then the static rank's contribution added to it. Its score is `query`'s plus `static_rank`, saturated at
    /// `f64::MAX`. Around a relaxed step's tree (inside [`Explanation::Relaxed`]) too, but not an L5 hit's, which is
    /// [`Explanation::StaticRank`] alone.
    WithStaticRank {
        /// The score.
        score: f64,
        /// How the query scored the document.
        query: Box<Explanation>,
        /// The static rank's contribution (SPEC §6.2.3): `weight · fn(v)`, 0 when the document has no value.
        static_rank: f64,
        /// The static rank field's value as the static rank reads it (a `datetime` in microseconds); `None` when the
        /// document has none.
        value: Option<f64>,
    },
    /// A hit of the relaxation cascade (SPEC §7.6, §7.7, ROADMAP 8.3.4): the level and step that matched it, around how
    /// its step scored it. Only a relaxed search's hits have it, at the root, and only there.
    Relaxed(RelaxedExplanation),
}

impl Explanation {
    /// The score: the hit's, bit for bit.
    pub fn score(&self) -> f64 {
        match self {
            Self::Word(w) => w.score,
            Self::Phrase(p) => p.score,
            Self::Bool { score, .. }
            | Self::Boost { score, .. }
            | Self::Constant { score, .. }
            | Self::StaticRank { score, .. }
            | Self::WithStaticRank { score, .. } => *score,
            Self::All => 0.0,
            Self::Relaxed(r) => r.explanation.score(),
        }
    }
}

/// Which step of the relaxation cascade matched a hit (SPEC §7.6, §7.7, ROADMAP 8.3.4), around its step's explanation,
/// whose score it has, bit for bit.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxLevel;
/// # use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(TextOptions::default())).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// // No document holds "zebra": L0 finds nothing, L2 drops the term.
/// let request = QueryRequest::new("red zebra").with_explain(true);
/// # // The largest budget_ms, so a slow machine does not cut the cascade before L2 (ROADMAP 10.5.41).
/// # let request = request.with_relax(RelaxOptions::default().budget_ms(60_000));
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Relaxed(found) = &response.results else { return Err("not relaxed".into()) };
/// let hit = &found.hits[0];
/// let Some(Explanation::Relaxed(relaxed)) = &hit.hit.explanation else { return Err("not a relaxed hit".into()) };
/// assert_eq!((relaxed.level, relaxed.step), (RelaxLevel::DropTerms, hit.step));
/// assert_eq!(relaxed.applied.as_deref(), Some("drop_terms:75%")); // 1 of the 2 terms
/// assert_eq!(relaxed.explanation.score(), hit.hit.score);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RelaxedExplanation {
    /// The level of the step (`"level"`).
    pub level: RelaxLevel,
    /// The step's index in the cascade, 0 for L0 (`"step"`).
    pub step: usize,
    /// What the step applied, as the response's `applied` lists it (`"drop_terms:75%"`, `"prefix:cut"`, `"fallback"`);
    /// `None` for L0, which applies nothing.
    pub applied: Option<String>,
    /// How the step scored the hit: its query's tree (around its static rank, [`Explanation::WithStaticRank`], in a
    /// collection with one), or L5's [`Explanation::StaticRank`].
    pub explanation: Box<Explanation>,
}

impl Explanation {
    /// The tree that scores the hit: under [`Self::Relaxed`], its step's explanation; any other node as it is.
    pub fn scoring(&self) -> &Self {
        match self {
            Self::Relaxed(r) => r.explanation.scoring(),
            other => other,
        }
    }
}

/// A `bool`'s proximity bonus (SPEC §7.2, ADR-0036): its pairs' scores summed in pair order.
///
/// Only a search that does not relax scores the bonus, over the fields that index positions.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let text = TextOptions::default().positions(true);
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(text)).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("red sandals")
///     .with_proximity(true)
///     .with_relax(RelaxOptions::disabled())
///     .with_explain(true);
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let Some(Explanation::Bool { proximity: Some(bonus), must, .. }) = &results.hits[0].explanation else {
///     return Err("not a bool with a bonus".into());
/// };
/// assert_eq!((must.len(), bonus.pairs.len()), (2, 1));
/// assert_eq!(bonus.score, bonus.pairs[0].score);
/// assert!(bonus.score > 0.0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ProximityExplanation {
    /// The bonus.
    pub score: f64,
    /// Each pair of adjacent `must` words, in query order.
    pub pairs: Vec<PairExplanation>,
}

/// One pair of adjacent `must` words: `score = weight · closeness`.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let text = TextOptions::default().positions(true);
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(text)).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red leather sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("red sandals")
///     .with_proximity(true)
///     .with_relax(RelaxOptions::disabled())
///     .with_explain(true);
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let Some(Explanation::Bool { proximity: Some(bonus), .. }) = &results.hits[0].explanation else {
///     return Err("not a bool with a bonus".into());
/// };
/// let pair = &bonus.pairs[0];
/// // "red" and "sandals" are two positions apart in `title`: closeness is 1 / 2².
/// assert_eq!((pair.first, pair.field, pair.distance, pair.closeness), (0, Some(title), Some(2), 0.25));
/// assert_eq!(pair.score, pair.weight * pair.closeness);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PairExplanation {
    /// The first word's index among the `bool`'s `must` clauses; the second is the next one.
    pub first: usize,
    /// `λ · min(idf)` of the two words.
    pub weight: f64,
    /// The field the closeness came from; `None` when no field holds both within the window.
    pub field: Option<FieldId>,
    /// The least distance there, within the window; `None` when no field has one.
    pub distance: Option<u32>,
    /// `1 / distance²`, or 0.
    pub closeness: f64,
    /// `weight · closeness`.
    pub score: f64,
}

/// One query word scored as a BM25F term (SPEC §7.2): `score = idf · tf~ · (k1 + 1) / (k1 + tf~)`, with `tf~` the
/// sum of its fields' contributions.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(TextOptions::default())).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("red").with_explain(true).with_relax(RelaxOptions::disabled());
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let Some(Explanation::Word(word)) = &results.hits[0].explanation else { return Err("not a word".into()) };
/// assert_eq!((word.k1, word.fields.len()), (1.2, 1)); // the schema's default `k1`; one field holds the word
/// assert_eq!(word.tf, word.fields[0].contribution);
/// let bm25 = word.idf * word.tf * (word.k1 + 1.0) / (word.k1 + word.tf);
/// assert!((word.score - bm25).abs() < 1e-9);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct WordExplanation {
    /// The score.
    pub score: f64,
    /// `idf(t)`, from the collection `df` (for an expansion, the largest kept term's, SPEC §7.1).
    pub idf: f64,
    /// The `k1` the word saturates with.
    pub k1: f64,
    /// `tf~(t, d)`: the fields' contributions summed in query order.
    pub tf: f64,
    /// The fields that hold the word in the document, in query order.
    pub fields: Vec<FieldExplanation>,
}

/// One field's part of a word's `tf~` (SPEC §7.2): `contribution = tf · factor`.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(TextOptions::default())).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals, red laces".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("red").with_explain(true).with_relax(RelaxOptions::disabled());
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let Some(Explanation::Word(word)) = &results.hits[0].explanation else { return Err("not a word".into()) };
/// let field = &word.fields[0];
/// // "red" twice in a four-token field.
/// assert_eq!((field.field, field.term.as_slice(), field.tf, field.length), (title, &b"red"[..], 2, Some(4)));
/// assert_eq!(field.contribution, f64::from(field.tf) * field.factor);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FieldExplanation {
    /// The field.
    pub field: FieldId,
    /// The field's analyzed term.
    pub term: Vec<u8>,
    /// Its frequency in the document's field.
    pub tf: u32,
    /// The document's norm byte in the field (SPEC §5.3.4); 0 for a `keyword` field.
    pub norm: u8,
    /// The length the norm byte stands for; `None` for a `keyword` field, which has no norms.
    pub length: Option<u32>,
    /// `w_f / (1 − b_f + b_f · len_f(d)/avglen_f)`.
    pub factor: f64,
    /// `tf · factor`.
    pub contribution: f64,
}

/// A phrase scored as one term over its field (SPEC §7.2), from its phrase frequency.
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::relax::RelaxOptions;
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::Explanation;
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let text = TextOptions::default().positions(true); // a phrase needs positions
/// let schema = SchemaBuilder::new("shoes").field("title", FieldKind::Text(text)).build()?;
/// let title = schema.field("title").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema)?;
/// db.put("shoes", &Document::new("a").with(title, Value::String("red sandals".into())), Durability::Fsync)?;
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// let request = QueryRequest::new("\"red sandals\"").with_explain(true).with_relax(RelaxOptions::disabled());
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Plain(results) = &response.results else { return Err("relaxed".into()) };
/// let Some(Explanation::Phrase(phrase)) = &results.hits[0].explanation else { return Err("not a phrase".into()) };
/// assert_eq!((phrase.field, phrase.freq, phrase.length), (title, 1, 2));
/// assert_eq!(phrase.terms, [b"red".to_vec(), b"sandals".to_vec()]);
/// assert_eq!(phrase.tf, f64::from(phrase.freq) * phrase.factor);
/// assert_eq!(phrase.score, results.hits[0].score);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PhraseExplanation {
    /// The score.
    pub score: f64,
    /// The field.
    pub field: FieldId,
    /// Its terms, in query order.
    pub terms: Vec<Vec<u8>>,
    /// The sum of its terms' `idf`s.
    pub idf: f64,
    /// The field's `k1`.
    pub k1: f64,
    /// How many distinct starts hold the phrase.
    pub freq: u32,
    /// The document's norm byte in the field.
    pub norm: u8,
    /// The length the norm byte stands for.
    pub length: u32,
    /// `w_f / (1 − b_f + b_f · len_f(d)/avglen_f)`.
    pub factor: f64,
    /// `tf~ = freq · factor`.
    pub tf: f64,
}

/// The explanations of `docids` in `view` under `node`, in the order given; `None` for a document `node` does not
/// match. The tree is built once and walked in docid order (ROADMAP 7.7.2).
pub(super) fn explain_all<V: SearchView>(
    node: &Node,
    view: &V,
    docids: &[u32],
    kept: Option<&Selections>,
    proximity: bool,
) -> Result<Vec<Option<Explanation>>, ReadError> {
    let mut order: Vec<usize> = (0..docids.len()).collect();
    order.sort_by_key(|&i| docids.get(i).copied());
    let mut tree = Explainer::new(node, view, kept, proximity)?;
    let mut out = vec![None; docids.len()];
    for i in order {
        if let (Some(&docid), Some(slot)) = (docids.get(i), out.get_mut(i)) {
            *slot = tree.explain(view, docid)?;
        }
    }
    Ok(out)
}

/// A plan's tree over one view, for documents asked in ascending docid order: each leaf's matcher only advances,
/// and a `bool` selects its filters once, the first time it needs them.
enum Explainer<'a, V: SearchView> {
    Word {
        terms: &'a [(FieldId, Vec<u8>, bool)],
        scorer: &'a TermScorer,
        matcher: Option<WordMatcher<'a, V>>,
    },
    Phrase {
        field: FieldId,
        terms: &'a [(Vec<u8>, u32)],
        scorer: &'a TermScorer,
        matcher: Option<PhraseMatcher<'a, V>>,
    },
    Bool {
        must: Vec<Explainer<'a, V>>,
        should: Vec<Explainer<'a, V>>,
        must_not: Vec<Explainer<'a, V>>,
        filter: &'a [Filter],
        split: usize,
        /// What the filters select: every one, or those before `split` when the others are checked.
        selected: Option<RoaringBitmap>,
        /// The column filters (`filter[split..]`) checked per document, unless a selection of every filter was
        /// kept (ROADMAP 7.4.13, 7.4.16): an explanation reads a page's hits, not the whole column. Built the first
        /// time a hit reaches the `bool`, from `checker`.
        check: Option<Check<V::Keys<'a>>>,
        checker: Option<&'a V>,
        /// As [`Node::Bool`]'s.
        minimum_should_match: usize,
        /// Its proximity pairs over the view, when the plan scores them.
        proximity: Option<Proximity<'a>>,
    },
    Scaled(Box<Explainer<'a, V>>, Scale),
    All,
    Nothing,
}

impl<'a, V: SearchView> Explainer<'a, V> {
    fn new(
        node: &'a Node,
        view: &'a V,
        kept: Option<&Selections>,
        proximity: bool,
    ) -> Result<Self, ReadError> {
        let all = |nodes: &'a [Node]| -> Result<Vec<Self>, ReadError> {
            nodes
                .iter()
                .map(|n| Self::new(n, view, kept, proximity))
                .collect()
        };
        Ok(match node {
            Node::Word {
                terms,
                known,
                scorer,
                ..
            } => Self::Word {
                terms,
                scorer,
                matcher: word_matcher(terms, known, scorer, view, Pruning::Exhaustive)?,
            },
            Node::Phrase {
                field,
                terms,
                scorer,
                ..
            } => Self::Phrase {
                field: *field,
                terms,
                scorer,
                matcher: phrase_matcher(*field, terms, scorer, view)?,
            },
            Node::Bool {
                must,
                should,
                must_not,
                filter,
                split,
                slot,
                minimum_should_match,
                proximity: pairs,
            } => {
                let has_column = *split < filter.len();
                // As the search read them: a kept selection of every filter, or of the postings ones beside a check
                // of the column ones; with none kept, the column ones are checked whenever there are some.
                let (selected, checker) = match kept.and_then(|k| k.take(*slot)) {
                    Some((docs, checked)) => (Some(docs), (checked && has_column).then_some(view)),
                    None => (None, has_column.then_some(view)),
                };
                Self::Bool {
                    must: all(must)?,
                    should: all(should)?,
                    must_not: all(must_not)?,
                    filter,
                    split: *split,
                    selected,
                    check: None,
                    checker,
                    minimum_should_match: *minimum_should_match,
                    proximity: match pairs {
                        Some(pairs) if proximity => Some(Proximity::new(pairs)),
                        _ => None,
                    },
                }
            }
            Node::Scaled(inner, scale) => {
                Self::Scaled(Box::new(Self::new(inner, view, kept, proximity)?), *scale)
            }
            Node::All => Self::All,
            Node::Nothing => Self::Nothing,
        })
    }

    /// The explanation of `docid`, at or after every document asked before; `None` when the tree does not match it.
    fn explain(&mut self, view: &V, docid: u32) -> Result<Option<Explanation>, ReadError> {
        Ok(match self {
            Self::Word {
                terms,
                scorer,
                matcher,
            } => match matcher {
                Some(m) => word(terms, scorer, m, docid)?,
                None => None,
            },
            Self::Phrase {
                field,
                terms,
                scorer,
                matcher,
            } => match matcher {
                Some(m) => phrase(*field, terms, scorer, m, docid)?,
                None => None,
            },
            Self::Bool {
                must,
                should,
                must_not,
                filter,
                split,
                selected,
                check,
                checker,
                minimum_should_match,
                proximity,
            } => {
                if let Some(v) = checker.take() {
                    *check = Some(Check::new(filter.get(*split..).unwrap_or_default(), v)?);
                }
                boolean(
                    BoolClauses {
                        must,
                        should,
                        must_not,
                        minimum_should_match: *minimum_should_match,
                    },
                    Filters {
                        filter,
                        split: *split,
                        selected,
                        check: check.as_mut(),
                    },
                    proximity.as_mut(),
                    view,
                    docid,
                )?
            }
            Self::Scaled(inner, scale) => {
                let Some(query) = inner.explain(view, docid)? else {
                    return Ok(None);
                };
                Some(match *scale {
                    Scale::Boost(boost) => Explanation::Boost {
                        score: saturate(query.score() * boost),
                        boost,
                        query: Box::new(query),
                    },
                    Scale::Constant(score) => Explanation::Constant {
                        score,
                        query: Box::new(query),
                    },
                })
            }
            Self::All => view.is_live(docid).then_some(Explanation::All),
            Self::Nothing => None,
        })
    }
}

/// Whether `m` matches `docid`: moved onto it, or left after it (no match) for the next, larger docid.
fn reaches(m: &mut impl Matcher, docid: u32) -> Result<bool, ReadError> {
    Ok(m.advance(docid)? == Some(docid))
}

fn word<V: SearchView>(
    terms: &[(FieldId, Vec<u8>, bool)],
    scorer: &TermScorer,
    m: &mut WordMatcher<'_, V>,
    docid: u32,
) -> Result<Option<Explanation>, ReadError> {
    if !reaches(m, docid)? {
        return Ok(None);
    }
    let hits = m.field_hits()?;
    let mut fields = Vec::new();
    for (slot, ((field, term, text), hit)) in terms.iter().zip(hits).enumerate() {
        let Some(hit) = hit.filter(|h| h.tf > 0) else {
            continue;
        };
        let factor = field_factor(scorer, slot, hit.norm);
        fields.push(FieldExplanation {
            field: *field,
            term: term.clone(),
            tf: hit.tf,
            norm: hit.norm,
            length: text.then(|| norms::decode(hit.norm)),
            factor,
            contribution: f64::from(hit.tf) * factor,
        });
    }
    Ok(Some(Explanation::Word(WordExplanation {
        score: scorer.score(hits),
        idf: scorer.idf(),
        k1: scorer.k1(),
        tf: scorer.tf(hits),
        fields,
    })))
}

fn phrase<V: SearchView>(
    field: FieldId,
    terms: &[(Vec<u8>, u32)],
    scorer: &TermScorer,
    m: &mut PhraseMatcher<'_, V>,
    docid: u32,
) -> Result<Option<Explanation>, ReadError> {
    if !reaches(m, docid)? {
        return Ok(None);
    }
    let Some(hit) = m.field_hit()? else {
        return Ok(None);
    };
    let factor = field_factor(scorer, 0, hit.norm);
    Ok(Some(Explanation::Phrase(PhraseExplanation {
        score: scorer.score(&[Some(hit)]),
        field,
        terms: terms.iter().map(|(t, _)| t.clone()).collect(),
        idf: scorer.idf(),
        k1: scorer.k1(),
        freq: hit.tf,
        norm: hit.norm,
        length: norms::decode(hit.norm),
        factor,
        tf: scorer.tf(&[Some(hit)]),
    })))
}

/// A `bool`'s filters, as an explanation reads them: from the kept selection, selected once now, or the column ones
/// (`filter[split..]`) by a check beside either for the others.
struct Filters<'f, K> {
    filter: &'f [Filter],
    split: usize,
    selected: &'f mut Option<RoaringBitmap>,
    check: Option<&'f mut Check<K>>,
}

/// A `bool`'s scored and excluded clauses, and how many `should` clauses a match needs (as [`Node::Bool`]'s).
struct BoolClauses<'c, 'a, V: SearchView> {
    must: &'c mut [Explainer<'a, V>],
    should: &'c mut [Explainer<'a, V>],
    must_not: &'c mut [Explainer<'a, V>],
    minimum_should_match: usize,
}

fn boolean<V: SearchView, K: KeyReader>(
    clauses: BoolClauses<'_, '_, V>,
    filters: Filters<'_, K>,
    proximity: Option<&mut Proximity<'_>>,
    view: &V,
    docid: u32,
) -> Result<Option<Explanation>, ReadError> {
    let BoolClauses {
        must,
        should,
        must_not,
        minimum_should_match,
    } = clauses;
    let Filters {
        filter,
        split,
        selected,
        check,
    } = filters;
    for clause in must_not.iter_mut() {
        if clause.explain(view, docid)?.is_some() {
            return Ok(None);
        }
    }
    let mut musts = Vec::with_capacity(must.len());
    for clause in must.iter_mut() {
        let Some(e) = clause.explain(view, docid)? else {
            return Ok(None);
        };
        musts.push(e);
    }
    if !filter.is_empty() {
        let passes = match check {
            Some(check) => {
                // The postings filters from their selection, then the column ones by their keys.
                let postings = filter.get(..split).unwrap_or_default();
                let selected = match selected.as_ref() {
                    Some(docs) => docs.contains(docid),
                    // A selection holds live documents only; a check reads keys, which deleted documents keep.
                    None if postings.is_empty() => view.is_live(docid),
                    None => selected.insert(select(postings, view)?).contains(docid),
                };
                selected && check.passes(docid)?
            }
            None => match selected.as_ref() {
                Some(docs) => docs.contains(docid),
                None => selected.insert(select(filter, view)?).contains(docid),
            },
        };
        if !passes {
            return Ok(None);
        }
    }
    let mut shoulds = Vec::new();
    for clause in should.iter_mut() {
        if let Some(e) = clause.explain(view, docid)? {
            shoulds.push(e);
        }
    }
    // `minimum_should_match` of the `should` clauses, or one when there is neither `must` nor `filter`.
    let at_least = match minimum_should_match {
        0 if must.is_empty() && filter.is_empty() && !should.is_empty() => 1,
        m => m,
    };
    if shoulds.len() < at_least {
        return Ok(None);
    }
    if musts.is_empty() && shoulds.is_empty() {
        // Every live document of the view, or those the filters select (already live).
        let live = !filter.is_empty() || view.is_live(docid);
        return Ok(live.then_some(Explanation::All));
    }
    // As the matchers add: the conjunction's sum and its bonus, then the optional disjunction's when it matches.
    let mut required = sum_in_order(musts.iter().map(Explanation::score));
    let proximity = match proximity {
        Some(p) => {
            let e = bonus(p, must)?;
            required += e.score;
            Some(e)
        }
        None => None,
    };
    let optional = sum_in_order(shoulds.iter().map(Explanation::score));
    // Saturated as the matchers saturate each node (ROADMAP 8.1.12): the conjunction, the disjunction and their sum.
    let (required, optional) = (saturate(required), saturate(optional));
    let score = match (musts.is_empty(), shoulds.is_empty()) {
        (false, false) => saturate(required + optional),
        (false, true) => required,
        (true, _) => optional,
    };
    Ok(Some(Explanation::Bool {
        score,
        must: musts,
        proximity,
        should: shoulds,
    }))
}

/// A `bool`'s `must` explainers as [`Words`], once each has reached the document: a word's matcher is on it.
struct Musts<'m, 'a, V: SearchView>(&'m mut [Explainer<'a, V>]);

impl<V: SearchView> Words for Musts<'_, '_, V> {
    fn positions(
        &mut self,
        clause: usize,
        field: FieldId,
        out: &mut Vec<u32>,
    ) -> Result<(), ReadError> {
        if let Some(Explainer::Word {
            matcher: Some(m), ..
        }) = self.0.get_mut(clause)
        {
            out.extend_from_slice(m.field_positions(field)?);
        }
        Ok(())
    }
}

/// The proximity bonus of the document `must` is on, pair by pair, summed in pair order as [`Proximity`] adds it.
fn bonus<V: SearchView>(
    p: &mut Proximity<'_>,
    must: &mut [Explainer<'_, V>],
) -> Result<ProximityExplanation, ReadError> {
    let mut score = 0.0;
    let mut pairs = Vec::new();
    for (first, weight, c) in p.explain(&mut Musts(must))? {
        let part = weight * c.closeness;
        score += part;
        pairs.push(PairExplanation {
            first,
            weight,
            field: c.field,
            distance: c.distance,
            closeness: c.closeness,
            score: part,
        });
    }
    Ok(ProximityExplanation { score, pairs })
}

/// The factor of `slot` for `norm`. A word's terms and its scorer's fields are planned together, so every slot is
/// one of the scorer's; were it not, the scorer would not have scored that field either (0).
fn field_factor(scorer: &TermScorer, slot: usize, norm: u8) -> f64 {
    scorer.factor(slot, norm).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use core::ops::Bound;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use persia_analysis::AnalyzerRegistry;
    use persia_format::ByteSource;

    use super::*;
    use crate::document::{Document, Value};
    use crate::query::{BoolQuery, FilterValue, Query, TermQuery};
    use crate::schema::{FieldKind, SchemaBuilder, TextOptions};
    use crate::search::{Interrupt, Interruptible, Interrupts, SearchPlan, Steps};
    use crate::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
    use crate::stats::SegmentStatistics;
    use crate::view::SegmentView;

    const DOCS: u32 = 3_000;

    /// Never stops; counts its looks.
    #[derive(Default)]
    struct Looks(AtomicU32);

    impl Interrupts for Looks {
        fn check(&self) -> Result<(), Interrupt> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    /// `DOCS` documents with `n` = their docid; every second holds "red". The query: "red" with `n >= 1000`, and an
    /// optional nested `bool` "blue" with `n >= 0` that no document matches. "red" matches half the documents, too
    /// many to check `n` per candidate (ROADMAP 7.4.13): a search selects the filter's bitmap, and keeps it.
    fn fixture() -> (Arc<Segment>, SearchPlan) {
        let schema = SchemaBuilder::new("c")
            .field("body", FieldKind::Text(TextOptions::default()))
            .field("n", FieldKind::I64 { stored: false })
            .build()
            .unwrap();
        let body = schema.field("body").unwrap().id();
        let n = schema.field("n").unwrap().id();
        let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
        for i in 0..DOCS {
            let text = if i % 2 == 0 { "red hat" } else { "green hat" };
            let doc = Document::new(format!("d{i}"))
                .with(body, Value::String(text.into()))
                .with(n, Value::I64(i64::from(i)));
            b.add(&doc).unwrap();
        }
        let meta = SegmentMeta {
            segment_id: 1,
            created_at: 0,
            merge_generation: 0,
        };
        let bytes = SegmentWriter::new(&b, meta).finish().unwrap();
        let segment = Arc::new(Segment::open(ByteSource::new(bytes.into()), &schema).unwrap());
        let at_least = |v| Filter::Range {
            field: n,
            lower: Bound::Included(FilterValue::I64(v)),
            upper: Bound::Unbounded,
        };
        let term = |t: &str| {
            Query::Term(TermQuery {
                field: body,
                term: t.into(),
            })
        };
        let query = Query::Bool(BoolQuery {
            must: vec![term("red")],
            should: vec![Query::Bool(BoolQuery {
                must: vec![term("blue")],
                filter: vec![at_least(0)],
                ..BoolQuery::default()
            })],
            filter: vec![at_least(1_000)],
            ..BoolQuery::default()
        });
        let schema = Arc::new(schema);
        let stats = SegmentStatistics::new(&schema, &[Arc::clone(&segment)]);
        let plan = SearchPlan::new(&query, &schema, &stats).unwrap();
        (segment, plan)
    }

    #[test]
    fn kept_selections_explain_as_selecting_again() {
        let (segment, plan) = fixture();
        let view = SegmentView::new(&segment, None);
        let kept = Selections::default();
        let hits = crate::search::collect(
            &mut plan
                .matcher_keeping(&view, Pruning::Exhaustive, &kept)
                .unwrap(),
            100,
        )
        .unwrap();
        assert_eq!(hits.len(), 100);
        let docids: Vec<u32> = hits.iter().map(|h| h.docid).collect();
        let again = plan.explain_all(&view, &docids).unwrap();
        let explained = plan.explain_kept(&view, &docids, &kept).unwrap();
        assert_eq!(explained, again);
        for (hit, e) in hits.iter().zip(&explained) {
            assert_eq!(e.as_ref().unwrap().score().to_bits(), hit.score.to_bits());
        }
        // The nested `bool`'s `must` matches nothing, so its filters were never selected: nothing kept to take.
        assert_eq!(kept.take(0), None);
        assert_eq!(kept.take(1), None);
    }

    #[test]
    fn an_explanation_reads_the_kept_selection_and_not_the_columns() {
        let (segment, plan) = fixture();
        let view = SegmentView::new(&segment, None);
        let kept = Selections::default();
        drop(
            plan.matcher_keeping(&view, Pruning::Exhaustive, &kept)
                .unwrap(),
        );
        // Without a selection, `n >= 1000` reads only the hit's key, not the column (ROADMAP 7.4.13).
        let looks = Looks::default();
        let explained = plan
            .explain_all(&Interruptible::new(&view, &Steps::new(&looks)), &[1_000])
            .unwrap();
        assert!(explained[0].is_some());
        // A scan of every one of the column's 3 000 keys would look at least twice.
        assert!(looks.0.load(Ordering::Relaxed) < 2);
        // From the kept selection, a hit reads a few postings and no column.
        let looks = Looks::default();
        let kept_explained = plan
            .explain_kept(
                &Interruptible::new(&view, &Steps::new(&looks)),
                &[1_000],
                &kept,
            )
            .unwrap();
        assert_eq!(kept_explained, explained);
        assert_eq!(looks.0.load(Ordering::Relaxed), 0);
        // And it is that selection it reads: one without the document explains nothing. The root is planned after
        // the nested `bool`, so its slot is 1.
        let kept = Selections::default();
        kept.keep(1, &RoaringBitmap::new(), false);
        assert_eq!(plan.explain_kept(&view, &[1_000], &kept).unwrap(), [None]);
    }

    #[test]
    fn a_relaxed_node_scores_as_the_tree_it_wraps() {
        let tree = Explanation::Constant {
            score: 0.1 + 0.2,
            query: Box::new(Explanation::All),
        };
        let wrapped = Explanation::Relaxed(RelaxedExplanation {
            level: RelaxLevel::Fuzzy,
            step: 4,
            applied: Some("fuzzy".into()),
            explanation: Box::new(tree.clone()),
        });
        assert_eq!(wrapped.score().to_bits(), tree.score().to_bits());
        assert_eq!(wrapped.scoring(), &tree);
        assert_eq!(tree.scoring(), &tree);
        let l5 = Explanation::StaticRank {
            score: 7.5,
            value: Some(7.5),
        };
        assert_eq!(l5.scoring(), &l5);
    }
}
