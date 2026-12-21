//! Collection schemas: field types and options, ranking and relaxation settings, validation, the strict JSON form,
//! the schema hash and evolution rules (SPEC §6.2, ADR-0022).
//!
//! A [`CollectionSchema`] is valid by construction: it is only built by [`SchemaBuilder::build`],
//! [`CollectionSchema::from_json`] (or serde) and [`CollectionSchema::evolve`], which all validate.
//!
//! ```
//! use persia_engine::schema::{CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions};
//!
//! let schema = SchemaBuilder::new("products")
//!     .field("title", FieldKind::Text(TextOptions::default().boost(3.0)))
//!     .field("brand", FieldKind::Keyword(KeywordOptions::default().facet(true)))
//!     .build()?;
//! // Ids follow the names' byte order, not the order they were added in.
//! assert_eq!(schema.field("brand").map(|f| f.id().get()), Some(0));
//!
//! let same = CollectionSchema::from_json(&schema.to_json()?)?;
//! assert_eq!(same, schema);
//! assert_eq!(same.hash(), schema.hash());
//! # Ok::<(), persia_engine::schema::SchemaError>(())
//! ```

mod canonical;
mod config;
mod evolution;
mod field;
mod json;
pub(crate) use json::{RawRelaxation, relax_from_json, relax_from_value};
mod validate;

pub(crate) use validate::{collection_name_problem, field_name_problem};

use std::collections::BTreeMap;
use std::fmt;

use persia_analysis::AnalyzerRegistry;

pub use canonical::SchemaHash;
pub use config::{
    Fallback, FilterRelaxation, Level, Levels, RankFn, RankingConfig, RelaxationConfig, StaticRank,
};
pub use evolution::EvolutionError;
pub use field::{
    AnalyzerRef, BUILTIN_ANALYZERS, BuiltinAnalyzer, DEFAULT_ANALYZER, FieldKind, FieldType,
    KeywordOptions, TextOptions,
};

/// Most fields a collection may declare (SPEC §6.2.1).
pub const MAX_FIELDS: usize = 1024;
/// Longest collection or field name, in bytes (SPEC §6.2.1).
pub const MAX_NAME_LEN: usize = 64;
/// Most synonym groups per collection (SPEC §6.2.1).
pub const MAX_SYNONYM_GROUPS: usize = 10_000;
/// Most terms in one synonym group (SPEC §6.2.1).
pub const MAX_SYNONYM_GROUP_LEN: usize = 64;
/// Longest synonym term, in bytes (SPEC §6.2.1).
pub const MAX_SYNONYM_TERM_LEN: usize = 256;
/// Most bytes of synonym terms per collection, all groups together (SPEC §6.2.1).
pub const MAX_SYNONYM_BYTES: usize = 1 << 20;
/// Longest JSON definition [`CollectionSchema::from_json`] reads, in bytes (SPEC §6.2.1).
pub const MAX_SCHEMA_JSON_LEN: usize = 4 << 20;

/// The number segments use for a field (SPEC §6.2.1). Ids of a schema are exactly `0..field_count`.
///
/// ```
/// use persia_engine::schema::{FieldKind, SchemaBuilder};
///
/// let schema = SchemaBuilder::new("c")
///     .field("year", FieldKind::I64 { stored: true })
///     .field("brand", FieldKind::Stored)
///     .build()?;
/// // Ids follow the names' byte order: `brand` before `year`.
/// let (brand, year) = (schema.field("brand").ok_or("no field")?.id(), schema.field("year").ok_or("no field")?.id());
/// assert_eq!((brand.get(), year.get()), (0, 1));
/// assert!(brand < year);
/// assert_eq!(year.to_string(), "1");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FieldId(u32);

impl FieldId {
    /// The id as a number.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    ///
    /// let schema = SchemaBuilder::new("c").field("title", FieldKind::Stored).build()?;
    /// assert_eq!(schema.field("title").map(|f| f.id().get()), Some(0));
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Field id `id`, for code that reads ids without a schema: a cursor token's sort (SPEC §7.4), which the search
    /// checks against its own sort, and tests.
    pub(crate) const fn new(id: u32) -> Self {
        Self(id)
    }
}

impl fmt::Display for FieldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One field of a [`CollectionSchema`].
///
/// ```
/// use persia_engine::schema::{FieldKind, FieldType, SchemaBuilder, TextOptions};
///
/// let schema = SchemaBuilder::new("c").field("title", FieldKind::Text(TextOptions::default().boost(2.0))).build()?;
/// let title = schema.field("title").ok_or("no field")?;
/// assert_eq!((title.id().get(), title.name(), title.field_type()), (0, "title", FieldType::Text));
/// assert_eq!(title.kind(), &FieldKind::Text(TextOptions::default().boost(2.0)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    id: FieldId,
    name: String,
    kind: FieldKind,
}

impl Field {
    /// The field's id.
    pub fn id(&self) -> FieldId {
        self.id
    }

    /// The field's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The field's type and options.
    pub fn kind(&self) -> &FieldKind {
        &self.kind
    }

    /// The field's type.
    pub fn field_type(&self) -> FieldType {
        self.kind.field_type()
    }
}

/// A validated collection schema (SPEC §6.2): built by [`SchemaBuilder::build`] or parsed from its JSON definition
/// ([`Self::from_json`]), with the same result.
///
/// ```
/// use persia_engine::schema::{CollectionSchema, FieldKind, FieldType, SchemaBuilder};
///
/// let built = SchemaBuilder::new("events").field("at", FieldKind::Datetime { stored: true }).build()?;
/// let parsed = CollectionSchema::from_json(r#"{"name": "events", "fields": {"at": {"type": "datetime"}}}"#)?;
/// assert_eq!(built, parsed);
/// assert_eq!((built.name(), built.fields().len(), built.strict()), ("events", 1, true));
/// assert_eq!(built.field("at").map(|f| f.field_type()), Some(FieldType::Datetime));
/// # Ok::<(), persia_engine::schema::SchemaError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionSchema {
    name: String,
    /// Indexed by field id.
    fields: Vec<Field>,
    by_name: BTreeMap<String, FieldId>,
    ranking: RankingConfig,
    relaxation: RelaxationConfig,
    synonyms: Vec<Vec<String>>,
    strict: bool,
}

impl CollectionSchema {
    /// Parses and validates a JSON collection definition (SPEC §6.2), rejecting unknown and duplicate keys.
    ///
    /// The entry point for untrusted input: it rejects text over [`MAX_SCHEMA_JSON_LEN`] before parsing. The serde
    /// `Deserialize` impl is for trusted, already-bounded sources: it cannot see the input size, and a
    /// `serde_json::Value` has already merged duplicate keys.
    ///
    /// ```
    /// use persia_engine::schema::{CollectionSchema, SchemaError};
    ///
    /// let schema = CollectionSchema::from_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)?;
    /// assert_eq!(schema.name(), "notes");
    /// let unknown = CollectionSchema::from_json(r#"{"name": "notes", "fields": {}, "colour": "red"}"#);
    /// assert!(matches!(unknown, Err(SchemaError::Json(_))));
    /// # Ok::<(), SchemaError>(())
    /// ```
    ///
    /// # Errors
    /// [`SchemaError::Json`] for malformed or non-conforming JSON, another variant for a rule of SPEC §6.2.1–§6.2.3.
    pub fn from_json(json: &str) -> Result<Self, SchemaError> {
        json::from_json(json)
    }

    /// [`Self::from_json`] for a definition that may also name the analyzers `registry` holds besides the built-ins,
    /// as `"name"` (its highest registered version) or `"name@version"` (SPEC §6.2.2). A database must be opened with
    /// a registry holding them ([`crate::db::DatabaseOptions::registry`]).
    ///
    /// ```
    /// use persia_analysis::{Analyzer, AnalyzerRegistry, WhitespaceTokenizer};
    /// use persia_engine::schema::{CollectionSchema, FieldKind, SchemaError};
    ///
    /// let mut registry = AnalyzerRegistry::builtin();
    /// registry.register("tags", 1, Analyzer::builder(WhitespaceTokenizer).build())?;
    /// let json = r#"{"name": "notes", "fields": {"tags": {"type": "text", "analyzer": "tags"}}}"#;
    /// let schema = CollectionSchema::from_json_in(json, &registry)?;
    /// let Some(FieldKind::Text(tags)) = schema.field("tags").map(|f| f.kind()) else { panic!() };
    /// assert_eq!(tags.analyzer.to_string(), "tags@1");
    /// // Without the registry, the analyzer is unknown.
    /// assert!(matches!(CollectionSchema::from_json(json), Err(SchemaError::UnknownAnalyzer { .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`Self::from_json`].
    // Engine detail, hidden from the public API of `persia`, which re-exports this type (ROADMAP 10.1.16, ADR-0063).
    #[doc(hidden)]
    pub fn from_json_in(json: &str, registry: &AnalyzerRegistry) -> Result<Self, SchemaError> {
        json::from_json_in(json, registry)
    }

    /// [`Self::from_json`] for a schema the engine stored (SPEC §8.7): every option must be given, and a well-formed
    /// analyzer version this build lacks is [`SchemaError::UnsupportedAnalyzer`] rather than unknown.
    pub(crate) fn from_stored_json(json: &str) -> Result<Self, SchemaError> {
        json::from_stored_json(json)
    }

    /// The schema as JSON with every option written out, ids and analyzer versions included (ADR-0022).
    ///
    /// ```
    /// use persia_engine::schema::{CollectionSchema, FieldKind, SchemaBuilder};
    ///
    /// let schema = SchemaBuilder::new("c").field("title", FieldKind::Stored).build()?;
    /// let json: serde_json::Value = serde_json::from_str(&schema.to_json()?)?;
    /// assert_eq!(json["fields"]["title"]["type"], "stored");
    /// assert_eq!(json["relaxation"]["min_results"], 1); // every option written out, the defaults included
    /// assert_eq!(CollectionSchema::from_json(&schema.to_json()?)?, schema);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`SchemaError::Json`] if serialization fails, which a valid schema does not cause.
    pub fn to_json(&self) -> Result<String, SchemaError> {
        json::to_json(self)
    }

    /// The collection's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Fields in id order.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The field named `name`.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    ///
    /// let schema = SchemaBuilder::new("c").field("price", FieldKind::F64 { stored: true }).build()?;
    /// assert_eq!(schema.field("price").map(|f| f.name()), Some("price"));
    /// assert!(schema.field("cost").is_none());
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.by_name.get(name).and_then(|id| self.field_by_id(*id))
    }

    /// The field with id `id`.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    ///
    /// let schema = SchemaBuilder::new("c").field("price", FieldKind::F64 { stored: true }).build()?;
    /// let price = schema.field("price").ok_or("no field")?;
    /// assert_eq!(schema.field_by_id(price.id()), Some(price));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn field_by_id(&self, id: FieldId) -> Option<&Field> {
        self.fields.get(usize::try_from(id.get()).ok()?)
    }

    /// Ranking settings.
    pub fn ranking(&self) -> &RankingConfig {
        &self.ranking
    }

    /// Default relaxation settings for queries on this collection.
    pub fn relaxation(&self) -> &RelaxationConfig {
        &self.relaxation
    }

    /// Synonym groups, as declared.
    pub fn synonyms(&self) -> &[Vec<String>] {
        &self.synonyms
    }

    /// Whether documents with fields outside the schema are rejected (SPEC §6.4).
    pub fn strict(&self) -> bool {
        self.strict
    }

    /// The schema hash segments record (SPEC §6.2.5).
    // Engine detail, hidden from the public API of `persia`, which re-exports this type (ROADMAP 10.1.16, ADR-0063).
    #[doc(hidden)]
    pub fn hash(&self) -> SchemaHash {
        canonical::hash(&self.name, &self.fields)
    }

    /// The hash of this schema as it was when it had its first `field_count` fields, or `None` if it has fewer.
    ///
    /// Evolution only appends fields and never changes what the hash covers (SPEC §6.2.4), so this is the hash
    /// of every earlier version: a segment indexed before fields were added verifies against the current schema
    /// and the field count it records (SPEC §6.2.5).
    // Engine detail, hidden from the public API of `persia`, which re-exports this type (ROADMAP 10.1.16, ADR-0063).
    #[doc(hidden)]
    pub fn hash_at(&self, field_count: usize) -> Option<SchemaHash> {
        Some(canonical::hash(&self.name, self.fields.get(..field_count)?))
    }

    /// The canonical encoding of the index definition that [`Self::hash`] covers (SPEC §6.2.5).
    // Engine detail, hidden from the public API of `persia`, which re-exports this type (ROADMAP 10.1.16, ADR-0063).
    #[doc(hidden)]
    pub fn canonical_index_definition(&self) -> Vec<u8> {
        canonical::encode(&self.name, &self.fields)
    }

    /// Assembles a schema from parts that already satisfy every rule; ids must be the positions.
    fn assemble(parts: Parts, fields: Vec<Field>) -> Self {
        let by_name = fields.iter().map(|f| (f.name.clone(), f.id)).collect();
        Self {
            name: parts.name,
            fields,
            by_name,
            ranking: parts.ranking,
            relaxation: parts.relaxation,
            synonyms: parts.synonyms,
            strict: parts.strict,
        }
    }
}

/// The collection-level settings of a schema, before validation.
#[derive(Debug, Clone, PartialEq)]
struct Parts {
    name: String,
    ranking: RankingConfig,
    relaxation: RelaxationConfig,
    synonyms: Vec<Vec<String>>,
    strict: bool,
}

/// Builds a [`CollectionSchema`] in code; field ids are assigned from the names (SPEC §6.2.1).
///
/// ```
/// use persia_engine::schema::{FieldKind, KeywordOptions, RelaxationConfig, SchemaBuilder, TextOptions};
///
/// let schema = SchemaBuilder::new("products")
///     .field("title", FieldKind::Text(TextOptions::default().positions(true)))
///     .field("brand", FieldKind::Keyword(KeywordOptions::default().facet(true)))
///     .field("price", FieldKind::F64 { stored: true })
///     .relaxation(RelaxationConfig::default().min_results(3))
///     .synonyms(vec![vec!["sneaker".into(), "trainer".into()]])
///     .strict(false)
///     .build()?;
/// assert_eq!(schema.fields().len(), 3);
/// assert_eq!((schema.relaxation().min_results, schema.synonyms().len(), schema.strict()), (3, 1, false));
/// # Ok::<(), persia_engine::schema::SchemaError>(())
/// ```
#[derive(Debug, Clone)]
pub struct SchemaBuilder {
    parts: Parts,
    fields: Vec<(String, FieldKind)>,
}

impl SchemaBuilder {
    /// A builder for collection `name` with no fields and default settings.
    ///
    /// ```
    /// use persia_engine::schema::{RankingConfig, RelaxationConfig, SchemaBuilder};
    ///
    /// let schema = SchemaBuilder::new("notes").build()?;
    /// assert_eq!((schema.name(), schema.fields().len(), schema.strict()), ("notes", 0, true));
    /// assert_eq!((schema.ranking(), schema.relaxation()), (&RankingConfig::default(), &RelaxationConfig::default()));
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            parts: Parts {
                name: name.into(),
                ranking: RankingConfig::default(),
                relaxation: RelaxationConfig::default(),
                synonyms: Vec::new(),
                strict: true,
            },
            fields: Vec::new(),
        }
    }

    /// Adds a field.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, SchemaBuilder, SchemaError};
    ///
    /// let schema = SchemaBuilder::new("c").field("stock", FieldKind::I64 { stored: false }).build()?;
    /// assert!(schema.field("stock").is_some());
    /// // Two fields of one name do not build.
    /// let twice = SchemaBuilder::new("c")
    ///     .field("stock", FieldKind::I64 { stored: false })
    ///     .field("stock", FieldKind::Stored)
    ///     .build();
    /// assert!(matches!(twice, Err(SchemaError::DuplicateField { .. })));
    /// # Ok::<(), SchemaError>(())
    /// ```
    #[must_use]
    pub fn field(mut self, name: impl Into<String>, kind: FieldKind) -> Self {
        self.fields.push((name.into(), kind));
        self
    }

    /// Sets the ranking settings.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, RankingConfig, SchemaBuilder, StaticRank};
    ///
    /// let ranking = RankingConfig::default().static_rank(Some(StaticRank::new("sales").weight(0.5)));
    /// let schema = SchemaBuilder::new("c")
    ///     .field("sales", FieldKind::I64 { stored: true })
    ///     .ranking(ranking.clone())
    ///     .build()?;
    /// assert_eq!(schema.ranking(), &ranking);
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    #[must_use]
    pub fn ranking(mut self, ranking: RankingConfig) -> Self {
        self.parts.ranking = ranking;
        self
    }

    /// Sets the default relaxation settings.
    ///
    /// ```
    /// use persia_engine::schema::{RelaxationConfig, SchemaBuilder};
    ///
    /// let exact_only = RelaxationConfig::default().enabled(false);
    /// let schema = SchemaBuilder::new("c").relaxation(exact_only.clone()).build()?;
    /// assert_eq!(schema.relaxation(), &exact_only);
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    #[must_use]
    pub fn relaxation(mut self, relaxation: RelaxationConfig) -> Self {
        self.parts.relaxation = relaxation;
        self
    }

    /// Sets the synonym groups.
    ///
    /// ```
    /// use persia_engine::schema::SchemaBuilder;
    ///
    /// let groups = vec![vec!["sofa".to_owned(), "couch".to_owned()]];
    /// let schema = SchemaBuilder::new("c").synonyms(groups.clone()).build()?;
    /// assert_eq!(schema.synonyms(), groups);
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    #[must_use]
    pub fn synonyms(mut self, synonyms: Vec<Vec<String>>) -> Self {
        self.parts.synonyms = synonyms;
        self
    }

    /// Sets whether unknown document fields are rejected (default `true`, SPEC §6.4).
    ///
    /// ```
    /// use persia_engine::schema::SchemaBuilder;
    ///
    /// assert!(SchemaBuilder::new("c").build()?.strict());
    /// assert!(!SchemaBuilder::new("c").strict(false).build()?.strict());
    /// # Ok::<(), persia_engine::schema::SchemaError>(())
    /// ```
    #[must_use]
    pub fn strict(mut self, strict: bool) -> Self {
        self.parts.strict = strict;
        self
    }

    /// Validates and builds the schema.
    ///
    /// ```
    /// use persia_engine::schema::{SchemaBuilder, SchemaError};
    ///
    /// assert_eq!(SchemaBuilder::new("notes").build()?.name(), "notes");
    /// // A name that breaks SPEC §6.2.1's rule does not build.
    /// assert!(matches!(SchemaBuilder::new("Bad Name").build(), Err(SchemaError::CollectionName { .. })));
    /// # Ok::<(), SchemaError>(())
    /// ```
    ///
    /// # Errors
    /// The first rule of SPEC §6.2.1–§6.2.3 the definition breaks.
    pub fn build(self) -> Result<CollectionSchema, SchemaError> {
        validate::build(
            self.parts,
            self.fields.into_iter().map(|(n, k)| (n, None, k)),
        )
    }
}

/// Why a collection or field name is invalid (SPEC §6.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameProblem {
    /// The name is empty.
    #[error("empty")]
    Empty,
    /// The name is longer than [`MAX_NAME_LEN`] bytes.
    #[error("{len} bytes, at most {MAX_NAME_LEN}")]
    TooLong {
        /// Its length in bytes.
        len: usize,
    },
    /// The name has a character outside the allowed set, or starts with one not allowed first.
    #[error("must match {pattern}")]
    InvalidChars {
        /// The pattern names must match.
        pattern: &'static str,
    },
    /// The name is reserved for the engine.
    #[error("reserved (`id`, `blob` and names starting with `_`)")]
    Reserved,
}

/// A collection definition that breaks a rule of SPEC §6.2.1–§6.2.3.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SchemaError {
    /// Malformed JSON, a wrong value type, an unknown or duplicate key, or a missing required key.
    #[error("invalid schema JSON: {0}")]
    Json(String),
    /// The collection name breaks the naming rule.
    #[error("invalid collection name {name:?}: {problem}")]
    CollectionName {
        /// The name given.
        name: String,
        /// What is wrong with it.
        problem: NameProblem,
    },
    /// A field name breaks the naming rule.
    #[error("invalid field name {name:?}: {problem}")]
    FieldName {
        /// The name given.
        name: String,
        /// What is wrong with it.
        problem: NameProblem,
    },
    /// Two fields have the same name.
    #[error("field {name:?} is declared twice")]
    DuplicateField {
        /// The repeated name.
        name: String,
    },
    /// More than [`MAX_FIELDS`] fields.
    #[error("{count} fields, at most {MAX_FIELDS}")]
    TooManyFields {
        /// How many were declared.
        count: usize,
    },
    /// Some fields have an `id` and others do not, or the ids are not exactly `0..field_count`.
    #[error("field ids must be absent or exactly 0..{field_count}: {problem}")]
    FieldIds {
        /// How many fields there are.
        field_count: usize,
        /// What is wrong.
        problem: String,
    },
    /// A numeric option outside its range, or not finite.
    #[error("{option} = {value} is outside {allowed}")]
    OutOfRange {
        /// Where the option is, e.g. `fields.title.boost`.
        option: String,
        /// The value given.
        value: String,
        /// The valid range.
        allowed: &'static str,
    },
    /// A text field names an analyzer that is neither built in nor in the registry the definition was read with, or a
    /// version of it that does not exist.
    #[error("field {field:?}: unknown analyzer {analyzer:?}")]
    UnknownAnalyzer {
        /// The field.
        field: String,
        /// The analyzer as given.
        analyzer: String,
    },
    /// A stored schema (SPEC §8.7) names a version this build does not have of a built-in analyzer (`es@2` in a build
    /// that only has `es@1`): a newer build wrote it. (Another name it lacks is a registered analyzer, checked when
    /// the database opens.) Like an unknown format feature, it is not corruption (SPEC §15).
    #[error(
        "field {field:?}: analyzer {analyzer:?} is not supported by this build (written by a newer one)"
    )]
    UnsupportedAnalyzer {
        /// The field.
        field: String,
        /// The analyzer as stored, `name@version`.
        analyzer: String,
    },
    /// `ranking.static_rank.field` is not a field of the schema, or not an `i64`, `f64` or `datetime` field.
    #[error("ranking.static_rank.field {field:?}: {problem}")]
    StaticRankField {
        /// The field named.
        field: String,
        /// What is wrong.
        problem: &'static str,
    },
    /// `relaxation.levels` repeats a level or lists them out of cascade order.
    #[error("relaxation.levels: {problem}")]
    Levels {
        /// What is wrong.
        problem: &'static str,
    },
    /// A synonym group breaks a limit.
    #[error("synonyms[{group}]: {problem}")]
    Synonyms {
        /// Index of the group (or the group count, for too many groups).
        group: usize,
        /// What is wrong.
        problem: String,
    },
}
