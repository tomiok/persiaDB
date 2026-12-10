//! User text → [`Query`] (SPEC §7.1.1): analysis per field, default AND, `OR` groups, quoted phrases, `-` exclusion
//! and `field:` scoping. Never fails: syntax that does not parse is read as plain words.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use persia_analysis::{Analyzer, AnalyzerRegistry, QueryAnalysis, SynonymMap, TokenStream};

use crate::schema::{CollectionSchema, FieldId, FieldKind, SchemaHash};
use crate::segment::MAX_TERM_LEN;

use super::QueryError;
use super::ast::{
    BoolQuery, CombinedQuery, PhraseQuery, PhraseTerm, Query, TermQuery, WeightedTerm,
    boost_in_range, searchable,
};
use super::filter::Filter;
use super::limits::{QueryLimits, Usage};

mod synonyms;

pub use synonyms::CompiledSynonym;
use synonyms::{AlternativeCache, Captured, Scan};

/// The `text` fields plain words and phrases search, with their BM25F weights (the `fields` of SPEC §7.1).
///
/// Built for one schema ([`Self::all`], [`Self::parse`]). A field id is a position in that schema, so
/// [`QueryCompiler::compile`] debug-asserts the schema hash: fields built for another schema are a programming
/// error, not something to apply silently.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultFields {
    fields: Vec<(FieldId, f64)>,
    /// [`CollectionSchema::hash`] of the schema `fields` were taken from.
    schema: SchemaHash,
}

impl DefaultFields {
    /// Every `text` field of `schema`, weighted by its `boost`: the default of SPEC §7.1.
    pub fn all(schema: &CollectionSchema) -> Self {
        Self::new(
            schema,
            schema
                .fields()
                .iter()
                .filter_map(|f| match f.kind() {
                    FieldKind::Text(o) => Some((f.id(), o.boost)),
                    _ => None,
                })
                .collect(),
        )
    }

    /// Parses `fields` entries, `"name"` (weighted by the schema's `boost`) or `"name^weight"`.
    ///
    /// ```
    /// use persia_engine::query::DefaultFields;
    /// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("body", FieldKind::Text(TextOptions::default()))
    ///     .field("title", FieldKind::Text(TextOptions::default()))
    ///     .build()?;
    /// let fields = DefaultFields::parse(&schema, &["title^3", "body"])?;
    /// let weights: Vec<f64> = fields.fields().iter().map(|&(_, w)| w).collect();
    /// assert_eq!(weights, [3.0, 1.0]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`QueryError::InvalidFieldSpec`] for an empty list or a weight that is not a number,
    /// [`QueryError::UnknownField`], [`QueryError::WrongFieldType`] for a field that is not `text`,
    /// [`QueryError::DuplicateField`], [`QueryError::InvalidBoost`].
    pub fn parse<S: AsRef<str>>(
        schema: &CollectionSchema,
        specs: &[S],
    ) -> Result<Self, QueryError> {
        if specs.is_empty() {
            return Err(QueryError::InvalidFieldSpec {
                spec: String::new(),
            });
        }
        let mut fields: Vec<(FieldId, f64)> = Vec::with_capacity(specs.len());
        for spec in specs {
            let spec = spec.as_ref();
            let (name, weight) = match spec.split_once('^') {
                Some((name, weight)) => (
                    name,
                    Some(
                        weight
                            .parse::<f64>()
                            .map_err(|_| QueryError::InvalidFieldSpec {
                                spec: spec.to_owned(),
                            })?,
                    ),
                ),
                None => (spec, None),
            };
            let field = schema.field(name).ok_or_else(|| QueryError::UnknownField {
                field: name.to_owned(),
            })?;
            let FieldKind::Text(options) = field.kind() else {
                return Err(QueryError::WrongFieldType {
                    field: name.to_owned(),
                    field_type: field.field_type(),
                    what: "a default field",
                });
            };
            if fields.iter().any(|&(id, _)| id == field.id()) {
                return Err(QueryError::DuplicateField {
                    field: name.to_owned(),
                });
            }
            let weight = weight.unwrap_or(options.boost);
            boost_in_range(weight)?;
            fields.push((field.id(), weight));
        }
        Ok(Self::new(schema, fields))
    }

    /// The fields and their weights, in the order given.
    pub fn fields(&self) -> &[(FieldId, f64)] {
        &self.fields
    }

    /// Whether they were built for `schema` (its [`CollectionSchema::hash`]): [`QueryCompiler::compile`] takes only
    /// fields of its own schema.
    pub fn is_for(&self, schema: &CollectionSchema) -> bool {
        self.schema == schema.hash()
    }

    fn new(schema: &CollectionSchema, fields: Vec<(FieldId, f64)>) -> Self {
        Self {
            fields,
            schema: schema.hash(),
        }
    }
}

/// How a one-part compilation's query holds its part ([`Compiled::parts`]).
enum OnePart<'a> {
    /// The query is the part.
    Itself,
    /// The query is this `bool`, requiring the part.
    Wrapped(&'a BoolQuery),
}

/// The result of [`QueryCompiler::compile`]: the query, and where in the user text each of its clauses came from
/// (ROADMAP 8.1.7), for the relaxation response's `original` and `effective` (SPEC §7.6).
///
/// ```
/// use persia_analysis::AnalyzerRegistry;
/// use persia_engine::query::{DefaultFields, QueryCompiler, QueryLimits};
/// use persia_engine::schema::{AnalyzerRef, FieldKind, SchemaBuilder, TextOptions};
///
/// let en = TextOptions::default().analyzer(AnalyzerRef::builtin("en").ok_or("no en")?);
/// let schema = SchemaBuilder::new("c").field("title", FieldKind::Text(en)).build()?;
/// let compiler = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())?;
/// let compiled = compiler.compile("red  the -\"running shoes\"", &DefaultFields::all(&schema), &QueryLimits::default());
/// // `the` is a stopword: it compiles to nothing, so it is not a clause.
/// let clauses: Vec<&str> = (0..compiled.clauses.len()).filter_map(|i| compiled.source(i)).collect();
/// assert_eq!(clauses, ["red", "-\"running shoes\""]);
/// assert_eq!(compiled.clauses[1].span, 9..25);
/// assert!(compiled.clauses[1].negated);
/// assert_eq!(compiled.effective(), "red -\"running shoes\"");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Compiled {
    /// The query: as compiled, with the request filter joined ([`Self::with_filter`]), or the one a caller put in
    /// ([`Self::with_query`]), which holds that filter too. Private so that no caller can replace it without the filter
    /// (ROADMAP 8.2.14): [`Self::query`] reads it.
    query: Query,
    /// Whether part of the text was left out to stay within the [`QueryLimits`].
    pub truncated: bool,
    /// The user text as read: all of it, or the prefix [`QueryLimits::max_text_len`] keeps
    /// ([`text_within_limit`]). The response's `original` (SPEC §7.6).
    pub text: String,
    /// The clauses that compiled to part of [`Self::query`], in text order. A clause that analyzes to no token, or
    /// that the limits left out, is not one.
    pub clauses: Vec<CompiledClause>,
    /// The limits it was compiled with: a relaxed search holds its steps to them unless its plan sets others
    /// ([`crate::relax::RelaxPlan::with_limits`], SPEC §7.1.3).
    pub limits: QueryLimits,
    /// The runs of required words that are a term of the collection's synonym groups, in text order, each with what it
    /// expands to (SPEC §6.3.2, §7.6 L1). L0 does not search them: the relaxation cascade's L1 `synonyms` ORs each run
    /// with its alternatives. Empty when the collection has no synonyms or no run matches.
    pub synonyms: Vec<CompiledSynonym>,
    /// The one required part a compilation of one is (SPEC §7.1.1: that part is the query), kept apart from
    /// [`Self::query`] so that joining a filter to the query (ROADMAP 8.1.17, [`Self::with_filter`]) leaves the clause its
    /// part. `None` for any other compilation, whose parts are entries of the root `bool`.
    part: Option<Query>,
    /// The request filter joined to the query ([`Self::with_filter`]), in the order joined: kept beside it, so that a
    /// query put in its place ([`Self::with_query`]) is joined to it again and every relaxation level keeps it (SPEC
    /// §7.1.1, §7.6; ROADMAP 8.2.14).
    filter: Vec<Filter>,
    /// The request's soft filter joined to the query ([`Self::with_soft_filter`], ROADMAP 8.2.13), in the order joined,
    /// none of them a [`Self::filter`]: the filters L6 under `filters: "last_resort"` may drop, kept beside the query as
    /// the hard ones are.
    soft_filter: Vec<Filter>,
    /// The filters of the root `bool` of the query a caller put in ([`Self::with_query`]), as it held them before the
    /// request's filters joined it (of the `bool` the join wrapped, when it wrapped one): the caller's own, which no
    /// level drops (ROADMAP 8.2.13). One equal to a [`Self::soft_filter`] cannot be told apart from it in the joined
    /// root, so the filter step drops neither ([`Self::droppable`]). Empty until a query is put in.
    own_filter: Vec<Filter>,
    /// Whether a query put in place of a compilation of other than one part ([`Self::with_query`]) no longer holds
    /// its clauses' parts where they were: its root is then not the clauses' ([`Self::root`]). A one-part compilation
    /// checks its query against [`Self::part`] instead.
    detached: bool,
    /// Whether the last join of the request filter wrapped the query, `bool { must: [query], filter }`, rather than
    /// adding to its root ([`join`]): the query wrapped is then a root of its own (a caller's with `should` clauses, or a
    /// one-part compilation's part), whose own `must_not` and `filter` L5 `fallback` keeps too ([`Self::wrapped`]).
    wrapped: bool,
}

/// A clause of the user text that compiled to part of a [`Compiled::query`] (SPEC §7.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompiledClause {
    /// Its bytes in [`Compiled::text`], and so in the user text, of which that is a prefix: from its `-` or
    /// `field:` to its last character (a phrase's closing quote), without the whitespace around it. Always on
    /// character boundaries. An OR group's runs from its first operand's first character to its last operand's last,
    /// with its `OR`s and any operand left out (no token) inside it (ROADMAP 10.1.70), also when one operand is left.
    pub span: Range<usize>,
    /// Whether it excludes (`-`): its parts are the root's `must_not`, otherwise its `must`. An OR group never does.
    pub negated: bool,
    /// Its parts, as indexes into the root's `must` (or `must_not` when [`Self::negated`]); [`Compiled::parts`]
    /// reads them. A word that splits into several spans has several parts; an excluded clause has one, and so has an
    /// OR group of several operands left: its `bool { should: [operands], minimum_should_match: 1 }`.
    pub parts: Range<usize>,
    /// Whether it is a stopword of a field it searches (SPEC §7.6, L2 drops such terms first): a default field analyzes
    /// it to no token because its analyzer's stopword filter removed one (the language analyzers `en`, `es`, `pt`,
    /// `fr`, `de`, `it` have one, after normalizing: `The`, `the,`, `ｔｈｅ`). Text the tokenizer finds no word in
    /// (`—`) is not one, whatever the field.
    /// Another field keeps it in the clause's parts: `the` over a `standard` title and an `en` body is a stopword. A
    /// `field:` clause is never one: the field it names would leave nothing to compile. An OR group is one when each of
    /// its [`Self::operands`] is.
    pub stopword: bool,
    /// Its form in the user text (SPEC §7.1.1): a word, a `"phrase"`, either after `field:`, or an OR group of several
    /// operands left. The relaxation cascade's L3 `prefix` expands only words (SPEC §7.6): a phrase and a `field:`
    /// clause ask for that text exactly. A group with one operand left is of that operand's form.
    pub kind: ClauseKind,
    /// The operands of an OR group that compiled (SPEC §7.1.1, ROADMAP 10.1.70), in text order, which is the order of
    /// the group's `should` clauses. A group with one operand left (the others analyze to no token) is that operand's
    /// clause, of its form and with the group's span, and still lists it here with its own span. Empty for a clause
    /// that is no group.
    pub operands: Vec<CompiledOperand>,
}

/// An operand of an OR group that compiled to part of it (SPEC §7.1.1, ROADMAP 10.1.70): [`CompiledClause::operands`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompiledOperand {
    /// Its bytes in [`Compiled::text`]: from its field name or body to its last character (a phrase's closing quote).
    /// Inside its group's [`CompiledClause::span`], on character boundaries.
    pub span: Range<usize>,
    /// Its form: [`ClauseKind::Word`], [`ClauseKind::Phrase`] or [`ClauseKind::Field`], never [`ClauseKind::Or`].
    pub kind: ClauseKind,
    /// Whether it is a stopword of a field it searches, as [`CompiledClause::stopword`] states it for a clause.
    pub stopword: bool,
}

/// The form of a clause of the user text (SPEC §7.1.1), whether excluded (`-`) or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClauseKind {
    /// A word, over the default fields.
    Word,
    /// A `"phrase"` over the default fields, even one of a single token (compiled as a word).
    Phrase,
    /// A word or phrase after `field:`, in that field only.
    Field,
    /// An OR group of two or more operands that compiled, `a OR b` (SPEC §7.1.1, ROADMAP 10.1.70): one required
    /// `bool { should: [operands], minimum_should_match: 1 }`. Never excluded. Its operands are
    /// [`CompiledClause::operands`].
    Or,
}

impl ClauseKind {
    fn of(clause: &Clause<'_>) -> Self {
        match (clause.field, clause.phrase) {
            (Some(_), _) => Self::Field,
            (None, true) => Self::Phrase,
            (None, false) => Self::Word,
        }
    }
}

impl Compiled {
    /// The text of clause `index` of [`Self::clauses`], as the user wrote it: its [`CompiledClause::span`] of
    /// [`Self::text`]. `None` past the last clause. It takes an index, not a [`CompiledClause`], so a clause of
    /// another compilation cannot be read against this text.
    pub fn source(&self, index: usize) -> Option<&str> {
        self.text.get(self.clauses.get(index)?.span.clone())
    }

    /// The text of the query as compiled (SPEC §7.6 `effective` at L0): its clauses' text, separated by one space.
    /// What was left out (stopwords, text past a limit) is not in it, so recompiling it gives the same query.
    pub fn effective(&self) -> String {
        let mut effective = String::new();
        for index in 0..self.clauses.len() {
            if !effective.is_empty() {
                effective.push(' ');
            }
            effective.push_str(self.source(index).unwrap_or(""));
        }
        effective
    }

    /// The queries clause `index` of [`Self::clauses`] compiled to: entries of the root `bool`'s `must` (or
    /// `must_not`), or, for a compilation of one required part, that part (SPEC §7.1.1: a single required part is the
    /// query itself, until a filter joins it, ROADMAP 8.1.17). `None` past the last clause, and once
    /// [`Self::with_query`] put in a query that no longer holds them where they were: for a one-part compilation, one
    /// that is neither the part nor a `bool` requiring it; for any other, one whose root `bool` lacks some clause's
    /// parts at its indexes, or has `should` clauses or a `minimum_should_match` (its clauses no longer describe it).
    /// Like [`Self::source`], it takes an index so that it reads only this compilation's clauses.
    pub fn parts(&self, index: usize) -> Option<&[Query]> {
        let clause = self.clauses.get(index)?;
        if let Some(part) = &self.part {
            self.one_part()?;
            return (clause.parts == (0..1) && !clause.negated).then(|| std::slice::from_ref(part));
        }
        let root = self.root()?;
        let list = if clause.negated {
            &root.must_not
        } else {
            &root.must
        };
        list.get(clause.parts.clone())
    }

    /// The `bool` at the root of [`Self::query`] around the clauses' parts: its `must` and `must_not` hold them, and its
    /// `filter` a request's filter (SPEC §7.1, [`Self::with_filter`]). `None` when the query is not a `bool` around
    /// them: no clause compiled (`match_all`), the query is the one required part, joined to nothing, or
    /// [`Self::with_query`] put in one that does not hold the parts ([`Self::parts`]).
    pub fn root(&self) -> Option<&BoolQuery> {
        match (&self.part, &self.query) {
            (Some(_), _) => match self.one_part()? {
                OnePart::Itself => None,
                OnePart::Wrapped(root) => Some(root),
            },
            (None, Query::Bool(root)) if !self.detached => Some(root),
            (None, _) => None,
        }
    }

    /// The required clauses a caller added beside the clauses' parts (ROADMAP 8.2.15, ADR-0056): the entries of
    /// [`Self::root`]'s `must` after the clauses' own, which a query put in place ([`Self::with_query`]) may append.
    /// Every relaxation step carries them unchanged (SPEC §7.6): the word levels rebuild their steps from the clauses
    /// and add these after them, L5 `fallback` requires them, and the filter step keeps them. They have no source text,
    /// so no `effective` renders them. Empty for a query as compiled, and when the clauses describe no root. Empty for a
    /// compilation of no clause too (empty or stopword-only text): the `match_all` a filter's join puts in its root is
    /// the query as compiled, not a clause a caller added (and a query put in its place detaches, [`Self::with_query`]).
    pub fn extra_must(&self) -> &[Query] {
        if self.clauses.is_empty() {
            return &[];
        }
        let Some(root) = self.root() else {
            return &[];
        };
        let own = if self.part.is_some() {
            1
        } else {
            self.clause_must()
        };
        root.must.get(own..).unwrap_or(&[])
    }

    /// How many of the root's `must` entries are the clauses' parts: they come first, in text order (SPEC §7.1.1).
    fn clause_must(&self) -> usize {
        self.clauses
            .iter()
            .filter(|c| !c.negated)
            .map(|c| c.parts.end)
            .max()
            .unwrap_or(0)
    }

    /// The query a search runs: as compiled, with the request filter joined ([`Self::with_filter`]), or the one
    /// [`Self::with_query`] put in, joined to that filter again. It holds every filter of [`Self::filter`] at its root
    /// `bool`, so neither L0 nor a level built from it loses one (SPEC §7.6, ROADMAP 8.2.14).
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// [`Self::query`], taken out of the compilation: for a search that needs neither its text nor its clauses (a plain
    /// search without the relaxation cascade).
    #[must_use]
    pub fn into_query(self) -> Query {
        self.query
    }

    /// The request filter joined to the query ([`Self::with_filter`]), kept beside it (SPEC §7.1.1): empty when none
    /// was. It is hard (ROADMAP 8.2.13): no relaxation level drops it, the filter step included, whatever query
    /// [`Self::with_query`] put in; L5 `fallback` reads it here (SPEC §7.6, ROADMAP 8.2.14). The filters the filter step
    /// may drop are [`Self::soft_filter`].
    pub fn filter(&self) -> &[Filter] {
        &self.filter
    }

    /// The request's soft filter joined to the query ([`Self::with_soft_filter`], SPEC §7.1.2, ROADMAP 8.2.13): the
    /// filters the filter step under `filters: "last_resort"` drops, and the only ones (SPEC §7.6). Every other level
    /// keeps them, as it keeps [`Self::filter`]. None of them is a hard filter: one given as both is hard. Empty when
    /// none was given, and then no filter step is built. One that the root of a query a caller put in holds itself
    /// ([`Self::with_query`]) is the caller's filter too, and the filter step keeps it.
    pub fn soft_filter(&self) -> &[Filter] {
        &self.soft_filter
    }

    /// The soft filters the filter step drops (SPEC §7.6, ROADMAP 8.2.13): [`Self::soft_filter`], but those the root
    /// `bool` of a query a caller put in holds itself ([`Self::with_query`]), in place or where the join wrapped it. A
    /// caller's own filter is hard, and one equal to a soft filter cannot be told apart from it in the joined root, so
    /// neither is dropped.
    pub(crate) fn droppable(&self) -> impl Iterator<Item = &Filter> {
        self.soft_filter
            .iter()
            .filter(|f| !self.own_filter.contains(f))
    }

    /// The query the request filters' join wrapped (`bool { must: [query], filter }`), when it wrapped one: a root of
    /// its own below [`Self::query`]'s (a caller's with `should` clauses, or a one-part compilation's part), whose
    /// `must_not` and `filter` L5 `fallback` keeps beside the outer root's (SPEC §7.6, ROADMAP 8.2.13). Its filters are
    /// the caller's own, which the filter step keeps. `None` when the filters were added to the query's own root, or
    /// none joined.
    pub(crate) fn wrapped(&self) -> Option<&Query> {
        match &self.query {
            Query::Bool(root) if self.wrapped => root.must.first(),
            _ => None,
        }
    }

    /// How [`Self::query`] holds a one-part compilation's part: as itself, or as the first `must` clause of a `bool`
    /// without `should` clauses (a request's filter, an exclusion or a required clause a caller added beside it, ROADMAP
    /// 8.2.15). `None` for anything else, and for a compilation of other than one part.
    fn one_part(&self) -> Option<OnePart<'_>> {
        let part = self.part.as_ref()?;
        if *part == self.query {
            return Some(OnePart::Itself);
        }
        match &self.query {
            Query::Bool(root)
                if root.should.is_empty()
                    && root.minimum_should_match == 0
                    && root.must.first() == Some(part) =>
            {
                Some(OnePart::Wrapped(root))
            }
            _ => None,
        }
    }

    /// This compilation with `filter` joined as the filter clauses of its root `bool` (SPEC §7.1, §7.1.2; ROADMAP
    /// 8.1.17), as a request's `filter` joins `q`, and kept beside the query ([`Self::filter`], ROADMAP 8.2.14): added
    /// to the root's filters when the query is a `bool` without `should` clauses or a `minimum_should_match`, else the
    /// query wrapped as `bool { must: [query], filter }`. A one-part query that is itself a `bool` is wrapped too: a
    /// filter beside its `should` clauses would make them optional, and the part must stay whole. A filter the root
    /// holds already is not added again. The clauses keep their parts ([`Self::parts`]), so the relaxation levels read
    /// them as before. No filter, no change. The joined query is not checked against [`Self::limits`]: the filter adds
    /// its nodes and terms, and a level of depth (`bool` around the clauses, or the wrap), so it may exceed limits the
    /// compiled query was within, as any filter joined to a root does. A request holds the joined query to its own
    /// limits (SPEC §7.1.3: [`Query::validate`]).
    ///
    /// ```
    /// use persia_analysis::AnalyzerRegistry;
    /// use persia_engine::query::{DefaultFields, Filter, FilterValue, Query, QueryCompiler, QueryLimits};
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("title", FieldKind::Text(TextOptions::default()))
    ///     .field("brand", FieldKind::Keyword(KeywordOptions::default()))
    ///     .build()?;
    /// let brand = schema.field("brand").ok_or("no field")?.id();
    /// let compiler = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())?;
    /// let compiled = compiler.compile("shoes", &DefaultFields::all(&schema), &QueryLimits::default());
    /// let shoes = compiled.query().clone();
    /// let nike = Filter::Term { field: brand, value: FilterValue::Keyword("nike".into()) };
    /// let filtered = compiled.with_filter([nike.clone()]);
    /// let root = filtered.root().ok_or("no root")?;
    /// assert_eq!((root.must.as_slice(), root.filter.as_slice()), (std::slice::from_ref(&shoes), std::slice::from_ref(&nike)));
    /// // The clause is still its one part, without the filter, and the filter is kept beside the query.
    /// assert_eq!(filtered.parts(0), Some(std::slice::from_ref(&shoes)));
    /// assert_eq!(filtered.filter(), std::slice::from_ref(&nike));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_filter(mut self, filter: impl IntoIterator<Item = Filter>) -> Self {
        let filter: Vec<Filter> = filter.into_iter().collect();
        if filter.is_empty() {
            return self;
        }
        let query = std::mem::replace(&mut self.query, Query::MatchAll);
        let (query, wrapped) = join(query, &filter, self.part.as_ref());
        self.query = query;
        // Added to the root of an earlier wrap, the query is still that wrap.
        self.wrapped |= wrapped;
        for f in filter {
            if !self.filter.contains(&f) {
                self.filter.push(f);
            }
        }
        // A filter given as hard and soft is hard: it never relaxes (ROADMAP 8.2.13).
        let hard = &self.filter;
        self.soft_filter.retain(|f| !hard.contains(f));
        self
    }

    /// This compilation with `filter` joined as a request's `soft_filter` joins `q` (SPEC §7.1, §7.1.2; ROADMAP 8.2.13,
    /// ADR-0056): to the root `bool`, as [`Self::with_filter`] joins a filter, so every search applies it, and kept
    /// beside the query ([`Self::soft_filter`]) as the filters the filter step under `filters: "last_resort"` may drop.
    /// The request's `filter` ([`Self::with_filter`]) is hard: no level drops it. A soft filter equal to a hard one is
    /// the hard one, not added again. No filter, no change.
    ///
    /// ```
    /// use persia_analysis::AnalyzerRegistry;
    /// use persia_engine::query::{DefaultFields, Filter, FilterValue, QueryCompiler, QueryLimits};
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("title", FieldKind::Text(TextOptions::default()))
    ///     .field("tenant", FieldKind::Keyword(KeywordOptions::default()))
    ///     .field("brand", FieldKind::Keyword(KeywordOptions::default()))
    ///     .build()?;
    /// let keyword = |name: &str, value: &str| -> Result<Filter, Box<dyn std::error::Error>> {
    ///     let field = schema.field(name).ok_or("no field")?.id();
    ///     Ok(Filter::Term { field, value: FilterValue::Keyword(value.into()) })
    /// };
    /// let (tenant, nike) = (keyword("tenant", "t1")?, keyword("brand", "nike")?);
    /// let compiler = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())?;
    /// let compiled = compiler
    ///     .compile("red shoes", &DefaultFields::all(&schema), &QueryLimits::default())
    ///     .with_filter([tenant.clone()])
    ///     .with_soft_filter([nike.clone()]);
    /// // Both filter the query; only the soft one may be dropped by the filter step.
    /// let root = compiled.root().ok_or("no root")?;
    /// assert_eq!(root.filter, [tenant.clone(), nike.clone()]);
    /// assert_eq!((compiled.filter(), compiled.soft_filter()), (&[tenant][..], &[nike][..]));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_soft_filter(mut self, filter: impl IntoIterator<Item = Filter>) -> Self {
        let filter: Vec<Filter> = filter
            .into_iter()
            .filter(|f| !self.filter.contains(f))
            .collect();
        if filter.is_empty() {
            return self;
        }
        let query = std::mem::replace(&mut self.query, Query::MatchAll);
        let (query, wrapped) = join(query, &filter, self.part.as_ref());
        self.query = query;
        self.wrapped |= wrapped;
        for f in filter {
            if !self.soft_filter.contains(&f) {
                self.soft_filter.push(f);
            }
        }
        self
    }

    /// This compilation searching `query` in place of [`Self::query`], joined to the request filters ([`Self::filter`],
    /// then [`Self::soft_filter`]) as [`Self::with_filter`] joins them (SPEC §7.1.1, ROADMAP 8.2.13, 8.2.14): a caller
    /// cannot drop a request filter by replacing the query, so no relaxation level searches without the hard ones, and
    /// none before the filter step without the soft ones. Pass a query without the request filters: a filter its root
    /// `bool` holds is the caller's own, and hard (ROADMAP 8.2.13): one equal to a request filter is not added again,
    /// and the filter step keeps it even when it equals a soft one (`droppable`), so passing [`Self::query`]
    /// back pins its soft filters too.
    ///
    /// The clauses keep describing the new query only while it holds their parts where they were ([`Self::parts`]): a
    /// one-part compilation's part as itself or as the first `must` clause of a `bool` without `should` clauses, or, for
    /// any other compilation, a root without `should` clauses or a `minimum_should_match` whose `must` starts with the
    /// clauses' entries and whose `must_not` holds theirs at the same indexes. A caller may add exclusions after them,
    /// which every level keeps with the root's `must_not`, and required clauses after them ([`Self::extra_must`],
    /// ROADMAP 8.2.15), which every step carries unchanged beside the ones it rebuilds from the clauses. Otherwise
    /// [`Self::parts`] and [`Self::root`] are `None`, and the word levels of the cascade build no step from the clauses: a one-part
    /// compilation's again once a query holds its part, any other's from then on. L5 `fallback` keeps the request
    /// filters beside the new root `bool`'s `must_not` and `filter` (and the wrapped one's), and the filter step drops
    /// the soft ones alone, but those the caller's root holds (SPEC §7.6). The text, the clauses' spans and
    /// [`Self::effective`] still state what the user wrote. The new query is not checked against [`Self::limits`]: a
    /// search checks it as it checks any query (SPEC §7.1.3).
    ///
    /// ```
    /// use persia_analysis::AnalyzerRegistry;
    /// use persia_engine::query::{BoolQuery, DefaultFields, Filter, FilterValue, Query, QueryCompiler, QueryLimits, TermQuery};
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("title", FieldKind::Text(TextOptions::default()))
    ///     .field("brand", FieldKind::Keyword(KeywordOptions::default()))
    ///     .build()?;
    /// let (title, brand) = (schema.field("title").ok_or("no field")?.id(), schema.field("brand").ok_or("no field")?.id());
    /// let compiler = QueryCompiler::new(&schema, &AnalyzerRegistry::builtin())?;
    /// let nike = Filter::Term { field: brand, value: FilterValue::Keyword("nike".into()) };
    /// let compiled = compiler
    ///     .compile("red shoes", &DefaultFields::all(&schema), &QueryLimits::default())
    ///     .with_filter([nike.clone()]);
    /// // Put a query of the caller's own in place of the compiled one: the request filter is joined to it again.
    /// let boots = Query::Term(TermQuery { field: title, term: "boots".into() });
    /// let replaced = compiled.with_query(boots.clone());
    /// let want = Query::Bool(BoolQuery { must: vec![boots], filter: vec![nike.clone()], ..BoolQuery::default() });
    /// assert_eq!(replaced.query(), &want);
    /// // It no longer holds the clauses' parts, so they describe nothing; the filter is still kept beside it.
    /// assert_eq!((replaced.parts(0), replaced.root()), (None, None));
    /// assert_eq!(replaced.filter(), std::slice::from_ref(&nike));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_query(mut self, query: Query) -> Self {
        if self.part.is_none() && !self.holds_parts(&query) {
            self.detached = true;
        }
        // The caller's own root filters, before the join: hard, whatever they equal (ROADMAP 8.2.13).
        self.own_filter = match &query {
            Query::Bool(root) => root.filter.clone(),
            _ => Vec::new(),
        };
        // The hard filters, then the soft ones (ROADMAP 8.2.13), as they were joined.
        let filters: Vec<Filter> = self
            .filter
            .iter()
            .chain(&self.soft_filter)
            .cloned()
            .collect();
        (self.query, self.wrapped) = if filters.is_empty() {
            (query, false)
        } else {
            join(query, &filters, self.part.as_ref())
        };
        self
    }

    /// Whether `query`, put in place of a compilation of other than one part, holds every clause's parts where the
    /// current root holds them: a `bool` without `should` clauses or a `minimum_should_match` whose `must` starts with
    /// the clauses' parts (any entries after them are required clauses a caller added, [`Self::extra_must`], which
    /// every relaxation step carries, ROADMAP 8.2.15), and whose `must_not` holds the clauses' at the same indexes.
    /// False once the clauses describe no root, and for a compilation of no clause, which has nothing to describe.
    fn holds_parts(&self, query: &Query) -> bool {
        let (Some(old), Query::Bool(new)) = (self.root(), query) else {
            return false;
        };
        !self.clauses.is_empty()
            && new.should.is_empty()
            && new.minimum_should_match == 0
            && old
                .must
                .get(..self.clause_must())
                .is_some_and(|own| new.must.starts_with(own))
            && self.clauses.iter().filter(|c| c.negated).all(|clause| {
                old.must_not
                    .get(clause.parts.clone())
                    .is_some_and(|parts| new.must_not.get(clause.parts.clone()) == Some(parts))
            })
    }
}

/// `query` with `filter` joined as the filter clauses of its root `bool` ([`Compiled::with_filter`]): added to the
/// root's filters, but for one it holds already, when the root is a `bool` without `should` clauses or a
/// `minimum_should_match` and not a one-part compilation's `part` itself; else `bool { must: [query], filter }`. Also
/// whether it wrapped.
fn join(query: Query, filter: &[Filter], part: Option<&Query>) -> (Query, bool) {
    match query {
        Query::Bool(mut root)
            if root.should.is_empty()
                && root.minimum_should_match == 0
                && part.is_none_or(|part| !matches!(part, Query::Bool(p) if *p == root)) =>
        {
            for f in filter {
                if !root.filter.contains(f) {
                    root.filter.push(f.clone());
                }
            }
            (Query::Bool(root), false)
        }
        query => {
            let mut joined = Vec::with_capacity(filter.len());
            for f in filter {
                if !joined.contains(f) {
                    joined.push(f.clone());
                }
            }
            (
                Query::Bool(BoolQuery {
                    must: vec![query],
                    filter: joined,
                    ..BoolQuery::default()
                }),
                true,
            )
        }
    }
}

/// Compiles user text into queries over one collection (SPEC §7.1.1). Holds the analyzer of every `text` field.
pub struct QueryCompiler {
    schema: CollectionSchema,
    /// By field id; `None` for fields that are not `text`.
    analyzers: Vec<Option<Arc<Analyzer>>>,
    /// By field id: the collection's synonym groups analyzed by the field's query-time analysis (SPEC §6.3.2), built
    /// the first time a query searches the field by default. Unused for fields that are not `text`.
    synonyms: Vec<OnceLock<SynonymMap>>,
    /// The synonym terms compiled as alternatives over the default fields runs were last compiled over, each once
    /// (ROADMAP 8.1.16, ADR-0058).
    alternatives: AlternativeCache,
}

impl std::fmt::Debug for QueryCompiler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryCompiler")
            .field("collection", &self.schema.name())
            .finish_non_exhaustive()
    }
}

/// One clause of the user text: `[-][field:](word | "phrase")`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Clause<'t> {
    negated: bool,
    field: Option<FieldId>,
    phrase: bool,
    text: &'t str,
}

impl Clause<'_> {
    /// Whether it is the operator `OR` (SPEC §7.1.1): exactly the two ASCII capitals, without `-`, `field:` or quotes.
    fn is_or(&self) -> bool {
        !self.negated && self.field.is_none() && !self.phrase && self.text == "OR"
    }
}

/// What the compiler reads as one clause of the text (SPEC §7.1.1): a clause, or an OR group of operands.
#[derive(Debug)]
enum Unit<'t> {
    /// A clause outside any group, with its bytes in the text.
    One(Clause<'t>, Range<usize>),
    /// An OR group: two or more operands (clauses neither excluded nor `OR`), each with its bytes, and the group's bytes,
    /// from its first operand's first to its last operand's last.
    Group {
        operands: Vec<(Clause<'t>, Range<usize>)>,
        span: Range<usize>,
    },
}

impl Unit<'_> {
    /// Whether it excludes (`-`): a group never does.
    fn negated(&self) -> bool {
        matches!(self, Self::One(clause, _) if clause.negated)
    }

    /// Its bytes in the text.
    fn bytes(&self) -> Range<usize> {
        match self {
            Self::One(_, span) | Self::Group { span, .. } => span.clone(),
        }
    }

    /// Whether it is a required word outside any group: what joins the synonym scan's run (SPEC §6.3.2).
    fn is_word(&self) -> bool {
        matches!(self, Self::One(c, _) if !c.negated && c.field.is_none() && !c.phrase)
    }
}

/// A clause, or an OR group, compiled ([`QueryCompiler::unit`]).
struct Piece {
    parts: Vec<Query>,
    stopword: bool,
    kind: ClauseKind,
    operands: Vec<CompiledOperand>,
    captured: Captured,
}

/// The clauses of the text with its `OR`s read (SPEC §7.1.1): one or more `OR`s in a row between two operands (clauses
/// neither excluded nor `OR`) are one operator, and a chain of operands joined by operators is one group. An `OR` that
/// joins no two operands (at the start or end, beside an excluded clause, or alone) is left out. Text without an `OR`
/// gives one [`Unit::One`] per clause.
fn units(clauses: Vec<(Clause<'_>, Range<usize>)>) -> Vec<Unit<'_>> {
    let mut units: Vec<Unit<'_>> = Vec::with_capacity(clauses.len());
    // Whether `OR`s follow the last unit, an operand or a group: the next operand joins it.
    let mut joins = false;
    for (clause, span) in clauses {
        if clause.is_or() {
            joins = match units.last() {
                Some(Unit::One(last, _)) => !last.negated,
                Some(Unit::Group { .. }) => true,
                None => false,
            };
            continue;
        }
        if joins && !clause.negated {
            match units.pop() {
                Some(Unit::One(first, first_span)) => units.push(Unit::Group {
                    span: first_span.start..span.end,
                    operands: vec![(first, first_span), (clause, span)],
                }),
                Some(Unit::Group {
                    mut operands,
                    span: group,
                }) => {
                    let span_end = span.end;
                    operands.push((clause, span));
                    units.push(Unit::Group {
                        operands,
                        span: group.start..span_end,
                    });
                }
                None => units.push(Unit::One(clause, span)),
            }
        } else {
            units.push(Unit::One(clause, span));
        }
        joins = false;
    }
    units
}

impl QueryCompiler {
    /// A compiler for `schema`, analyzing `text` fields with the analyzers `registry` has for them. Build one per
    /// schema and reuse it: the first compilation that searches a field by default analyzes the collection's synonym
    /// groups for it (SPEC §6.3.2), up to 1 MiB of terms, and later ones reuse them. So do the alternatives a run
    /// compiles to (ROADMAP 8.1.16), over each of the last 4 sets of default fields they were compiled over.
    ///
    /// # Errors
    /// [`QueryError::UnknownAnalyzer`] if `registry` lacks the analyzer (name and version) of a `text` field.
    pub fn new(schema: &CollectionSchema, registry: &AnalyzerRegistry) -> Result<Self, QueryError> {
        let analyzers = schema
            .fields()
            .iter()
            .map(|field| match field.kind() {
                FieldKind::Text(options) => registry
                    .get(options.analyzer.name(), options.analyzer.version())
                    .map(|a| Some(Arc::clone(a)))
                    .ok_or_else(|| QueryError::UnknownAnalyzer {
                        field: field.name().to_owned(),
                        analyzer: options.analyzer.to_string(),
                    }),
                _ => Ok(None),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::with_analyzers(schema, analyzers))
    }

    /// A compiler for `schema` with `analyzers`, one per field in field id order (`None` for a field that is not
    /// `text`): how a collection's compiler takes the analyzers its memtable indexes with
    /// ([`crate::db::CollectionSnapshot::compiler`]), so a query is analyzed as the documents were.
    pub(crate) fn with_analyzers(
        schema: &CollectionSchema,
        analyzers: Vec<Option<Arc<Analyzer>>>,
    ) -> Self {
        Self {
            schema: schema.clone(),
            synonyms: analyzers.iter().map(|_| OnceLock::new()).collect(),
            alternatives: AlternativeCache::default(),
            analyzers,
        }
    }

    /// The synonym groups of the schema as `text` field `id` analyzes them at query time; `None` for another field.
    fn synonym_map(&self, id: FieldId) -> Option<&SynonymMap> {
        let analyzer = self.analyzer(id)?;
        let index = usize::try_from(id.get()).ok()?;
        Some(
            self.synonyms
                .get(index)?
                .get_or_init(|| SynonymMap::analyzed(self.schema.synonyms(), analyzer)),
        )
    }

    /// Compiles `text` (SPEC §7.1.1). Clauses are separated by whitespace and all required (default AND):
    /// - a word is analyzed with each of `fields`' analyzers. When they all split it into the same spans, each
    ///   span becomes one [`Query::Combined`] over the fields (a word may give several, as `e-mail` does);
    ///   otherwise each field requires its own tokens, and one of the fields must match;
    /// - `"a phrase"` becomes, per field, a [`Query::Phrase`] (fields without positions: every term required),
    ///   one of which must match; a phrase of at most one token per field is a word. Phrases score with the
    ///   schema `boost`: the weights of `fields` apply to words;
    /// - `field:word` and `field:"a phrase"` search that `text` or `keyword` field only, with [`Query::Term`]s
    ///   (a `keyword` field takes the text as is);
    /// - `-` before a clause excludes the documents it matches;
    /// - `OR` (exactly the two capitals, a clause of its own) between two clauses that are not excluded joins them into
    ///   an OR group, one required [`Query::Bool`] that requires any of its operands: `a b OR c` requires `a` and one of
    ///   `b`, `c`; `a OR b OR c` is one group, and `a OR OR b` is `a OR b`. Each operand compiles as it would alone, and
    ///   one without a token is left out of its group (`shoes OR the` under `en` is `shoes`). An `OR` that joins no
    ///   two operands is left out; `or`, `"OR"` and `title:OR` are text.
    ///
    /// Nothing fails: a `field:` naming no `text` or `keyword` field, a `"` without its closing quote and a lone `-`
    /// are plain text. Clauses that analyze to no token (stopwords) are left out, as are tokens longer than
    /// [`MAX_TERM_LEN`] (no document holds one); without any clause left the query is [`Query::MatchAll`]. Text
    /// beyond [`QueryLimits::max_text_len`] is cut at a character boundary and then back to the last clause that
    /// lies entirely inside the cut, so a split word or a phrase whose closing quote was cut off is left out, and an
    /// OR group is kept only whole ([`text_within_limit`]). The clauses from the first one that would exceed `limits`
    /// are left out too (an OR group whole), with [`Compiled::truncated`] set. A single required clause is that
    /// clause, checked at depth 1, so a term fits `max_depth` 1 (a lone OR group, its `bool`, needs 2); the clause
    /// count still includes a root bool. The query then validates against the schema
    /// and `limits` ([`Query::validate`]) whenever [`Query::MatchAll`] does. `fields` must be built for this
    /// compiler's schema; debug builds assert that.
    pub fn compile(&self, text: &str, fields: &DefaultFields, limits: &QueryLimits) -> Compiled {
        // Field ids are positions in the schema that assigned them (SPEC §6.2.1). Another schema's fields
        // would search this one's by coincidence of id.
        debug_assert!(
            fields.schema == self.schema.hash(),
            "DefaultFields were built for a different schema than this compiler"
        );
        let (text, mut truncated) = cut(text, limits.max_text_len, &self.schema);
        let mut tokens = TokenStream::new();
        let mut query = BoolQuery::default();
        let mut usage = Usage::default();
        // Set when the only accepted clause was checked at depth 1, because it is the query. Adding another
        // clause puts it under a bool, one level deeper, so it has to be checked again.
        let mut shallow = false;
        // The root Bool; a query that holds one clause is that clause, so this only over-counts clauses.
        let mut clauses: Vec<CompiledClause> = Vec::new();
        if usage.add(limits, 1, 0, 0).is_err() {
            return finish(
                BoolQuery::default(),
                truncated || !text.trim().is_empty(),
                text,
                limits,
                clauses,
                Vec::new(),
            );
        }
        // The runs of required words L1 scans for synonyms (SPEC §6.3.2), when the collection has any.
        let mut scan = Scan::new(self, fields);
        for unit in units(clause_spans(text, &self.schema)) {
            let (negated, bytes) = (unit.negated(), unit.bytes());
            // An OR group, also one with one operand left, ends the run and joins none (SPEC §6.3.2).
            let eligible = scan.scans() && unit.is_word();
            let piece = self.unit(unit, fields, &mut tokens, eligible);
            let part = match (negated, piece.parts.len()) {
                (_, 0) => {
                    scan.dropped(eligible, &piece.captured);
                    continue;
                }
                (false, _) | (true, 1) => piece.parts,
                (true, _) => vec![Query::Bool(BoolQuery {
                    must: piece.parts,
                    ..BoolQuery::default()
                })],
            };
            if shallow {
                let Some(promoted) = self.promote(&query, &part, limits) else {
                    truncated = true;
                    break;
                };
                shallow = false;
                usage = promoted;
            } else {
                let mut trial = usage;
                let fits = part
                    .iter()
                    .try_for_each(|q| q.check(&self.schema, limits, &mut trial, 2));
                if let Err(err) = fits {
                    // A single required clause is the query, so a depth failure under the bool is retried
                    // at depth 1 before giving up (SPEC §7.1.1).
                    let alone = query.must.is_empty()
                        && query.must_not.is_empty()
                        && !negated
                        && part.len() == 1
                        && matches!(err, QueryError::TooDeep { .. });
                    if alone && let Some(only) = part.first() {
                        let mut retry = Usage::default();
                        if retry.add(limits, 1, 0, 0).is_ok()
                            && only.check(&self.schema, limits, &mut retry, 1).is_ok()
                        {
                            shallow = true;
                            usage = retry;
                            clauses.push(CompiledClause {
                                span: bytes,
                                negated: false,
                                parts: 0..part.len(),
                                stopword: piece.stopword,
                                kind: piece.kind,
                                operands: piece.operands,
                            });
                            let index = clauses.len().saturating_sub(1);
                            scan.clause(eligible, index, piece.captured);
                            query.must.extend(part);
                            continue;
                        }
                    }
                    truncated = true;
                    break;
                }
                usage = trial;
            }
            let list = if negated {
                &mut query.must_not
            } else {
                &mut query.must
            };
            clauses.push(CompiledClause {
                span: bytes,
                negated,
                parts: list.len()..list.len().saturating_add(part.len()),
                stopword: piece.stopword,
                kind: piece.kind,
                operands: piece.operands,
            });
            scan.clause(eligible, clauses.len().saturating_sub(1), piece.captured);
            list.extend(part);
        }
        let synonyms = scan.finish(&query, &clauses, limits, usage.terms);
        finish(query, truncated, text, limits, clauses, synonyms)
    }

    /// The usage of `query`'s one clause, checked at depth 1 as the whole query, promoted under a root bool with `part`
    /// beside it, or `None` when they do not fit `limits` together.
    fn promote(&self, query: &BoolQuery, part: &[Query], limits: &QueryLimits) -> Option<Usage> {
        let mut trial = Usage::default();
        trial.add(limits, 1, 0, 0).ok()?;
        query
            .must
            .iter()
            .chain(&query.must_not)
            .chain(part)
            .try_for_each(|q| q.check(&self.schema, limits, &mut trial, 2))
            .ok()?;
        Some(trial)
    }

    /// What a clause of the text, or an OR group, compiles to (SPEC §7.1.1). A clause's tokens are captured for the
    /// synonym scan when `capture` is set; a group's never are (it ends the run, SPEC §6.3.2).
    fn unit(
        &self,
        unit: Unit<'_>,
        fields: &DefaultFields,
        tokens: &mut TokenStream,
        capture: bool,
    ) -> Piece {
        match unit {
            Unit::One(clause, _) => {
                let (parts, stopword, captured) = self.clause(clause, fields, tokens, capture);
                Piece {
                    parts,
                    stopword,
                    kind: ClauseKind::of(&clause),
                    operands: Vec::new(),
                    captured,
                }
            }
            Unit::Group { operands, .. } => self.group(&operands, fields, tokens),
        }
    }

    /// An OR group (SPEC §7.1.1): each operand compiled as it would be alone, those without a token left out. Two or
    /// more left are one required part, `bool { should: [operands], minimum_should_match: 1 }`, each operand's parts as
    /// one `should` clause (a `bool` requiring them when it has several), in text order. One left is that operand's
    /// clause (its parts, form and stopword flag); none left, no part.
    fn group(
        &self,
        operands: &[(Clause<'_>, Range<usize>)],
        fields: &DefaultFields,
        tokens: &mut TokenStream,
    ) -> Piece {
        let mut kept: Vec<(Vec<Query>, CompiledOperand)> = Vec::with_capacity(operands.len());
        for (clause, span) in operands {
            let (parts, stopword, _) = self.clause(*clause, fields, tokens, false);
            if !parts.is_empty() {
                let operand = CompiledOperand {
                    span: span.clone(),
                    kind: ClauseKind::of(clause),
                    stopword,
                };
                kept.push((parts, operand));
            }
        }
        if kept.len() <= 1 {
            let Some((parts, operand)) = kept.pop() else {
                return Piece {
                    parts: Vec::new(),
                    stopword: false,
                    kind: ClauseKind::Or,
                    operands: Vec::new(),
                    captured: Captured::default(),
                };
            };
            return Piece {
                parts,
                stopword: operand.stopword,
                kind: operand.kind,
                operands: vec![operand],
                captured: Captured::default(),
            };
        }
        let stopword = kept.iter().all(|(_, operand)| operand.stopword);
        let (should, operands): (Vec<Query>, Vec<CompiledOperand>) = kept
            .into_iter()
            .map(|(parts, operand)| {
                let query = match <[Query; 1]>::try_from(parts) {
                    Ok([part]) => part,
                    Err(parts) => Query::Bool(BoolQuery {
                        must: parts,
                        ..BoolQuery::default()
                    }),
                };
                (query, operand)
            })
            .unzip();
        Piece {
            parts: vec![Query::Bool(BoolQuery {
                should,
                minimum_should_match: 1,
                ..BoolQuery::default()
            })],
            stopword,
            kind: ClauseKind::Or,
            operands,
            captured: Captured::default(),
        }
    }

    /// The queries a clause requires (all of them), or none when it analyzes to no token, whether it is a stopword
    /// ([`CompiledClause::stopword`]), and, when `capture` is set, each default field's tokens of it for the synonym
    /// scan (SPEC §6.3.2).
    fn clause(
        &self,
        clause: Clause<'_>,
        fields: &DefaultFields,
        tokens: &mut TokenStream,
        capture: bool,
    ) -> (Vec<Query>, bool, Captured) {
        let mut captured = Captured::default();
        if let Some(field) = clause.field {
            let parts = self.field_clause(field, clause.text, tokens);
            return (parts.into_iter().collect(), false, captured);
        }
        let mut stopword = false;
        let mut per_field: Vec<FieldTokens> = Vec::with_capacity(fields.fields().len());
        for &(id, weight) in fields.fields() {
            let Some((tokens, analysis)) = self.analyzed(id, clause.text, tokens) else {
                if capture {
                    captured.push(&[], 0);
                }
                continue;
            };
            if capture {
                captured.push(&tokens, analysis.positions);
            }
            if tokens.is_empty() {
                stopword |= analysis.stopword;
                continue;
            }
            per_field.push(FieldTokens { id, weight, tokens });
        }
        if !clause.phrase || per_field.iter().all(|f| f.tokens.len() <= 1) {
            return (word(per_field), stopword, captured);
        }
        let should: Vec<Query> = per_field
            .into_iter()
            .filter_map(|f| self.text_query(f.id, f.tokens))
            .collect();
        (one_of(should).into_iter().collect(), stopword, captured)
    }

    /// `text` in one field: a `keyword` field's term as is, or a `text` field's terms ([`Self::text_query`]).
    /// `None` for no term.
    fn field_clause(&self, id: FieldId, text: &str, tokens: &mut TokenStream) -> Option<Query> {
        match self.schema.field_by_id(id)?.kind() {
            FieldKind::Keyword(_) => (!text.is_empty() && fits(text)).then(|| {
                Query::Term(TermQuery {
                    field: id,
                    term: text.to_owned(),
                })
            }),
            FieldKind::Text(_) => {
                let (analyzed, _) = self.analyzed(id, text, tokens)?;
                self.text_query(id, analyzed)
            }
            _ => None,
        }
    }

    /// The query of a `text` field's tokens: one is a term; more are a phrase, or every term required in a field
    /// without positions. `None` for no token.
    fn text_query(&self, id: FieldId, mut analyzed: Vec<QueryToken>) -> Option<Query> {
        let term = |term: String| Query::Term(TermQuery { field: id, term });
        analyzed.sort_by_key(|t| t.position);
        let first = analyzed.first()?.position;
        if analyzed.len() == 1 {
            return analyzed.pop().map(|t| term(t.term));
        }
        let positions = matches!(
            self.schema.field_by_id(id)?.kind(),
            FieldKind::Text(o) if o.positions
        );
        Some(if positions {
            Query::Phrase(PhraseQuery {
                field: id,
                terms: analyzed
                    .into_iter()
                    .map(|t| PhraseTerm {
                        term: t.term,
                        position: t.position.saturating_sub(first),
                    })
                    .collect(),
            })
        } else {
            Query::Bool(BoolQuery {
                must: analyzed.into_iter().map(|t| term(t.term)).collect(),
                ..BoolQuery::default()
            })
        })
    }

    /// The query-time tokens of `text` in `text` field `id` that may be in the index, in text order, and what else
    /// the analysis reports (a stopword removed, the positions taken); `None` if it is not a `text` field.
    fn analyzed(
        &self,
        id: FieldId,
        text: &str,
        tokens: &mut TokenStream,
    ) -> Option<(Vec<QueryToken>, QueryAnalysis)> {
        let analysis = self.analyzer(id)?.analyze_query_counted(text, tokens);
        Some((
            tokens
                .iter()
                .filter(|t| fits(&t.text))
                .map(|t| QueryToken {
                    span: (t.start, t.end),
                    position: t.position,
                    term: t.text.clone(),
                })
                .collect(),
            analysis,
        ))
    }

    fn analyzer(&self, id: FieldId) -> Option<&Analyzer> {
        let index = usize::try_from(id.get()).ok()?;
        self.analyzers.get(index)?.as_deref()
    }
}

/// The compilation of `text` whose clauses built `root`: no clause is [`Query::MatchAll`], and a single required
/// part is the query itself (SPEC §7.1.1).
fn finish(
    mut root: BoolQuery,
    truncated: bool,
    text: &str,
    limits: &QueryLimits,
    clauses: Vec<CompiledClause>,
    synonyms: Vec<CompiledSynonym>,
) -> Compiled {
    let query = match (root.must.len(), root.must_not.len()) {
        (0, 0) => Query::MatchAll,
        (1, 0) => root.must.pop().unwrap_or(Query::MatchAll),
        _ => Query::Bool(root),
    };
    let one = clauses.iter().map(|c| c.parts.len()).sum::<usize>() == 1
        && clauses.iter().all(|c| !c.negated);
    Compiled {
        part: one.then(|| query.clone()),
        query,
        truncated,
        text: text.to_owned(),
        clauses,
        limits: *limits,
        synonyms,
        filter: Vec::new(),
        soft_filter: Vec::new(),
        own_filter: Vec::new(),
        detached: false,
        wrapped: false,
    }
}

/// One query-time token of a word or phrase.
#[derive(Debug)]
struct QueryToken {
    span: (usize, usize),
    position: u32,
    term: String,
}

/// The tokens a default field gives a word or phrase, and the field's weight.
#[derive(Debug)]
struct FieldTokens {
    id: FieldId,
    weight: f64,
    tokens: Vec<QueryToken>,
}

/// A word over the default fields that have tokens for it (SPEC §7.1.1). When the fields agree on how to split it
/// (no two of their token spans overlap unless equal; a field may lack a span, as for a stopword), each span is one
/// required [`Query::Combined`] over the fields that have it (`e-mail`: two). Otherwise one field's split must not
/// add requirements on another, so each field requires its own tokens and one of the fields must match.
fn word(per_field: Vec<FieldTokens>) -> Vec<Query> {
    let combined = |fields: Vec<WeightedTerm>| Query::Combined(CombinedQuery { fields });
    if agree(&per_field) {
        let mut groups: BTreeMap<(usize, usize), Vec<WeightedTerm>> = BTreeMap::new();
        for f in per_field {
            for token in f.tokens {
                groups.entry(token.span).or_default().push(WeightedTerm {
                    field: f.id,
                    term: token.term,
                    weight: f.weight,
                });
            }
        }
        return groups.into_values().map(combined).collect();
    }
    let should = per_field.into_iter().map(|f| {
        let mut must: Vec<Query> = f
            .tokens
            .into_iter()
            .map(|t| {
                combined(vec![WeightedTerm {
                    field: f.id,
                    term: t.term,
                    weight: f.weight,
                }])
            })
            .collect();
        match must.len() {
            1 => must.pop().unwrap_or(Query::MatchAll),
            _ => Query::Bool(BoolQuery {
                must,
                ..BoolQuery::default()
            }),
        }
    });
    one_of(should.collect()).into_iter().collect()
}

/// Whether the fields split a word the same way: within a field spans are distinct (so a group holds a field once),
/// and across fields no two spans overlap unless they are equal. Linear after the sort.
fn agree(per_field: &[FieldTokens]) -> bool {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for f in per_field {
        let own: Vec<(usize, usize)> = f.tokens.iter().map(|t| t.span).collect();
        // SPEC §6.3.1: one analysis has non-decreasing span starts and ends (tokenizers are strictly
        // increasing; a char filter may map several tokens onto one span). Equal spans are then adjacent,
        // but a field still must not be grouped twice, so duplicates are rejected whatever their order.
        debug_assert!(
            own.windows(2).all(|w| match w {
                [a, b] => a.0 <= b.0 && a.1 <= b.1,
                _ => true,
            }),
            "SPEC §6.3.1: span starts and ends of one analysis do not decrease"
        );
        let mut ordered = own.clone();
        ordered.sort_unstable();
        if ordered.windows(2).any(|w| match w {
            [a, b] => a == b,
            _ => false,
        }) {
            return false;
        }
        spans.extend(own);
    }
    spans.sort_unstable();
    spans.dedup();
    spans.windows(2).all(|w| match w {
        [a, b] => a.1 <= b.0,
        _ => true,
    })
}

/// A query matching any of `alternatives`: itself when there is one, `None` when there is none.
fn one_of(mut alternatives: Vec<Query>) -> Option<Query> {
    match alternatives.len() {
        0 | 1 => alternatives.pop(),
        _ => Some(Query::Bool(BoolQuery {
            should: alternatives,
            ..BoolQuery::default()
        })),
    }
}

/// Whether a term may be in a term dictionary (SPEC §5.3.1).
fn fits(term: &str) -> bool {
    !term.is_empty() && term.len() <= MAX_TERM_LEN
}

/// `text` cut to at most `max` bytes without splitting a word or a phrase (SPEC §7.1.1), and whether it was cut.
///
/// The cut is a character boundary, then the last clause that is not wholly inside it is dropped: a word the cut
/// divides, and a phrase whose closing quote lies past it (that quote is what would have closed it; without the
/// quote the words become required terms). An OR group is kept only whole ([`whole_groups`]). Only `text[..max]` is read,
/// plus one character to see if a word goes on and, after the last clause kept, the whitespace, `OR` and the character
/// that tell whether an `OR` follows it.
fn cut<'t>(text: &'t str, max: usize, schema: &CollectionSchema) -> (&'t str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    let prefix = text.get(..end).unwrap_or("");
    let continues = text
        .get(end..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| !c.is_whitespace());
    let spans = clause_spans(prefix, schema);
    let mut keep = 0;
    for (clause, span) in &spans {
        // A closed phrase ends on its quote. A word that runs to the cap and into the next character was split.
        let split_word = continues && span.end == end && !clause.phrase;
        if split_word {
            break;
        }
        keep = span.end;
    }
    // A `"` opened inside the cap and never closed there: the closing quote was cut off (or the quoted text
    // runs past the cap). Drop from that clause, same as dropping the split word it contains.
    if let Some(open) = unclosed_quote(prefix, schema) {
        keep = spans
            .iter()
            .map(|(_, span)| span.end)
            .filter(|clause_end| *clause_end <= open)
            .max()
            .unwrap_or(0);
    }
    let keep = whole_groups(text, &spans, keep);
    (text.get(..keep).unwrap_or(""), true)
}

/// Where a cut that keeps `text[..keep]` ends once an OR group is kept only whole (SPEC §7.1.1): `keep` is the end of a
/// clause of `spans` (those of the capped prefix), or 0. The last clause kept that is not `OR` is left out, with the
/// group it is the last operand of, when it is not excluded and the clause after it in the full `text` is `OR`: a group
/// cut short would require more than the text asked. Read past the cap, that `OR` may be followed by an excluded clause
/// or nothing, which a full read would not group; leaving the clause out then only loosens the query. The text then
/// ends on the clause before it. An `OR` that ends the kept text is a clause wholly inside the cut and stays: it can
/// only follow an excluded clause or start the text, so it joins nothing there either way (`a -b OR| c` keeps
/// `a -b OR`). Text without an `OR` keeps `keep`.
fn whole_groups(text: &str, spans: &[(Clause<'_>, Range<usize>)], keep: usize) -> usize {
    let count = spans
        .iter()
        .take_while(|(_, span)| span.end <= keep)
        .count();
    let kept = spans.get(..count).unwrap_or(&[]);
    let Some(last) = kept.iter().rposition(|(c, _)| !c.is_or()) else {
        return keep;
    };
    let Some((clause, span)) = kept.get(last) else {
        return keep;
    };
    if clause.negated || !or_follows(text, span.end) {
        return keep;
    }
    // Back to the group's first operand: an operand that `OR`s join to the one after it.
    let mut first = last;
    loop {
        let before = kept.get(..first).unwrap_or(&[]);
        let ors = before.iter().rev().take_while(|(c, _)| c.is_or()).count();
        let Some(previous) = first.checked_sub(ors).and_then(|i| i.checked_sub(1)) else {
            break;
        };
        if ors == 0 || kept.get(previous).is_none_or(|(c, _)| c.negated) {
            break;
        }
        first = previous;
    }
    // The end of the clause before the group: an excluded clause, a stray `OR`, or a clause outside any group.
    first
        .checked_sub(1)
        .and_then(|i| kept.get(i))
        .map_or(0, |(_, span)| span.end)
}

/// Whether the clause after byte `at` of `text` is the operator `OR` (SPEC §7.1.1): past the whitespace at `at`, the
/// two bytes `OR`, then whitespace or the end of the text. Reads no further, whatever the cap.
fn or_follows(text: &str, at: usize) -> bool {
    text.get(at..)
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix("OR"))
        .is_some_and(|after| after.chars().next().is_none_or(char::is_whitespace))
}

/// The prefix of `text` [`QueryCompiler::compile`] reads when the text limit is `max_text_len` bytes (SPEC §7.1.1).
///
/// Clause limits may drop more. `schema` decides which `field:` prefixes are real clauses.
#[doc(hidden)]
pub fn text_within_limit<'a>(
    text: &'a str,
    max_text_len: usize,
    schema: &CollectionSchema,
) -> &'a str {
    cut(text, max_text_len, schema).0
}

/// Splits user text into clauses: `[-][field:](word | "phrase")`, separated by whitespace. Each comes with its bytes
/// in `text`: from its first byte (a `-`, a field name or its body) to the first byte after it, not counting the
/// whitespace around it. Both ends are character boundaries, as whitespace and the ASCII `"` are whole characters.
fn clause_spans<'t>(text: &'t str, schema: &CollectionSchema) -> Vec<(Clause<'t>, Range<usize>)> {
    let mut clauses = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let start = suffix_offset(text, rest);
        let (negated, field, body) = clause_head(rest, schema);
        if let Some(inner) = body.strip_prefix('"')
            && let Some((phrase, after)) = inner.split_once('"')
        {
            clauses.push((
                Clause {
                    negated,
                    field,
                    phrase: true,
                    text: phrase,
                },
                start..suffix_offset(text, after),
            ));
            rest = after.trim_start();
            continue;
        }
        let word_end = body.find(char::is_whitespace).unwrap_or(body.len());
        let (word, after) = body.split_at_checked(word_end).unwrap_or((body, ""));
        clauses.push((
            Clause {
                negated,
                field,
                phrase: false,
                text: word,
            },
            start..suffix_offset(text, after),
        ));
        rest = after.trim_start();
    }
    clauses
}

/// Where a clause-opening `"` in `text` is left without its closing quote. `None` when every such quote closes.
fn unclosed_quote(text: &str, schema: &CollectionSchema) -> Option<usize> {
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let clause_at = suffix_offset(text, rest);
        let (_, _, body) = clause_head(rest, schema);
        if let Some(inner) = body.strip_prefix('"') {
            if let Some((_, after)) = inner.split_once('"') {
                rest = after.trim_start();
                continue;
            }
            return Some(clause_at);
        }
        let word_end = body.find(char::is_whitespace).unwrap_or(body.len());
        let after = body.get(word_end..).unwrap_or("");
        rest = after.trim_start();
    }
    None
}

/// `-` and `field:` only count when the clause continues after them. `body` is what remains to lex.
fn clause_head<'a>(
    mut body: &'a str,
    schema: &CollectionSchema,
) -> (bool, Option<FieldId>, &'a str) {
    let negated = match body.strip_prefix('-') {
        Some(after) if starts_clause(after) => {
            body = after;
            true
        }
        _ => false,
    };
    let mut field = None;
    // Only the clause's first word can name a field, so the search stops at whitespace or a quote.
    if let Some(colon) = body.find(|c: char| c == ':' || c == '"' || c.is_whitespace())
        && let Some((name, after_colon)) = body.split_at_checked(colon)
        && let Some(after) = after_colon.strip_prefix(':')
        && starts_clause(after)
        && let Some(f) = schema.field(name)
        && searchable(f.field_type())
    {
        field = Some(f.id());
        body = after;
    }
    (negated, field, body)
}

/// Byte index of `suffix` in `text` when `suffix` is a suffix of `text` (or of a prefix `text` was cut from,
/// which is still a suffix of that prefix). Empty `suffix` is the end.
fn suffix_offset(text: &str, suffix: &str) -> usize {
    text.len().saturating_sub(suffix.len())
}

/// Whether `text` starts a clause: not empty, not whitespace.
fn starts_clause(text: &str) -> bool {
    text.chars().next().is_some_and(|c| !c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use persia_analysis::Tokenizer;

    use crate::schema::{FieldKind, SchemaBuilder, TextOptions};

    use super::*;

    fn schema() -> CollectionSchema {
        SchemaBuilder::new("c")
            .field("title", FieldKind::Text(TextOptions::default()))
            .build()
            .unwrap()
    }

    fn cut_at(text: &str, max: usize) -> (&str, bool) {
        cut(text, max, &schema())
    }

    #[test]
    fn cut_keeps_whole_characters_and_whole_clauses() {
        // A cut inside `ñ` must not keep a partial character, and a cut inside a word drops the word.
        assert_eq!(cut_at("añb", 2), ("", true));
        assert_eq!(cut_at("añb", 3), ("", true));
        assert_eq!(cut_at("añb", 4), ("añb", false));
        assert_eq!(cut_at("ñ", 0), ("", true));
        // The word before the cut character is kept.
        assert_eq!(cut_at("a ñb", 2), ("a", true));
        // A word that ends on the cap is kept; the next word is not in the prefix.
        assert_eq!(cut_at("red shoes", 3), ("red", true));
        assert_eq!(cut_at("red shoes", 4), ("red", true));
    }

    /// The prefix the cut keeps at every cap from 0 to the text's length (SPEC §7.1.1).
    fn kept_at_every_cap(text: &str) -> Vec<&str> {
        (0..=text.len()).map(|max| cut_at(text, max).0).collect()
    }

    #[test]
    fn cut_without_or_is_unchanged() {
        // No `OR`: clauses wholly inside the cut are kept, a split word is not.
        assert_eq!(
            kept_at_every_cap("x a b"),
            ["", "x", "x", "x a", "x a", "x a b"]
        );
        // Text that holds `OR` only inside a word, in another case or after `-` or `field:` has no operator.
        for (text, max, kept) in [
            ("x a ORb", 3, "x a"),
            ("x a or b", 3, "x a"),
            ("x a OR:b", 3, "x a"),
            ("x a -OR b", 3, "x a"),
            ("x a title:OR b", 3, "x a"),
            ("x a \"OR\" b", 3, "x a"),
        ] {
            assert_eq!(cut_at(text, max), (kept, true), "{text:?} at {max}");
        }
    }

    #[test]
    fn cut_keeps_an_or_group_only_whole() {
        // Byte by byte: `x a OR b` keeps `x` until the whole group fits (SPEC §7.1.1: `x a| OR b`, `x a O|R b`,
        // `x a OR| b`).
        assert_eq!(
            kept_at_every_cap("x a OR b"),
            ["", "x", "x", "x", "x", "x", "x", "x", "x a OR b"]
        );
        assert_eq!(
            kept_at_every_cap("x a OR b c"),
            [
                "",
                "x",
                "x",
                "x",
                "x",
                "x",
                "x",
                "x",
                "x a OR b",
                "x a OR b",
                "x a OR b c"
            ]
        );
        for (text, max, kept) in [
            // A split last operand (`x a OR b|b`).
            ("x a OR bb", 8, "x"),
            // The look-ahead does not see what follows `OR`: an excluded clause, or the end, also leaves `a` out.
            ("x a OR -b", 3, "x"),
            ("x a OR", 3, "x"),
            // The last operand of a group followed by `OR`: the whole group is left out.
            ("x a OR b OR c", 8, "x"),
            ("x a OR b OR c", 9, "x"),
            // An `OR` right after a phrase's closing quote is a clause of its own.
            ("a \"b\"OR c", 5, "a"),
            // Whitespace of any kind before `OR`, and after it.
            ("x a\u{3000}OR\tb", 3, "x"),
            // An excluded clause is kept. So is an `OR` wholly inside the cut that the kept text ends with: it follows
            // an excluded clause or starts the text, and joins nothing (SPEC §7.1.1: back to the end of the last clause
            // wholly inside the cut).
            ("a -b OR c", 4, "a -b"),
            ("a -b OR c", 7, "a -b OR"),
            ("-y OR a OR b OR c", 12, "-y OR"),
            ("OR a b", 2, "OR"),
            ("OR a b", 4, "OR a"),
            // Several `OR`s in a row between two operands: the walk back to the group's first operand crosses them all.
            ("x a OR OR b OR c", 11, "x"),
        ] {
            assert_eq!(cut_at(text, max), (kept, true), "{text:?} at {max}");
        }
    }

    #[test]
    fn equal_spans_are_not_one_field_twice() {
        /// Two tokens, one span: starts do not decrease (SPEC §6.3.1 after a mapping), so the debug assert holds,
        /// and the field must still appear once.
        struct SameSpan;
        impl Tokenizer for SameSpan {
            fn tokenize(&self, text: &str, out: &mut TokenStream) {
                let end = text.len();
                out.push("one", 0, end, 0);
                out.push("two", 0, end, 1);
            }
        }
        let analyzer = Analyzer::builder(SameSpan).build();
        let mut stream = TokenStream::new();
        analyzer.analyze_query("ab", &mut stream);
        let tokens: Vec<QueryToken> = stream
            .iter()
            .map(|t| QueryToken {
                span: (t.start, t.end),
                position: t.position,
                term: t.text.clone(),
            })
            .collect();
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].span, tokens[1].span);

        let schema = schema();
        let id = schema.field("title").unwrap().id();
        let queries = word(vec![FieldTokens {
            id,
            weight: 1.0,
            tokens,
        }]);
        let query = match queries.len() {
            1 => queries.into_iter().next().unwrap_or(Query::MatchAll),
            _ => Query::Bool(BoolQuery {
                must: queries,
                ..BoolQuery::default()
            }),
        };
        assert_eq!(query.validate(&schema, &QueryLimits::default()), Ok(()));
        assert!(
            no_repeated_field(&query),
            "equal spans put a field in one combined twice: {query:?}"
        );
    }

    fn no_repeated_field(query: &Query) -> bool {
        match query {
            Query::Combined(combined) => {
                let mut ids: Vec<FieldId> = combined.fields.iter().map(|f| f.field).collect();
                let count = ids.len();
                ids.sort_unstable();
                ids.dedup();
                ids.len() == count
            }
            Query::Bool(bool) => bool
                .must
                .iter()
                .chain(&bool.should)
                .chain(&bool.must_not)
                .all(no_repeated_field),
            Query::Boost(boost) => no_repeated_field(&boost.query),
            Query::ConstantScore(score) => no_repeated_field(&score.query),
            _ => true,
        }
    }
}
