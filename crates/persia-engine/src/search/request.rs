//! What a search asks for (SPEC §7.1, §7.4, §7.5, §7.5.1): the whole request ([`QueryRequest`]), typed or parsed
//! from its JSON, and the function that runs it ([`QueryRequest::run`], ADR-0062); the cursor token `search_after`
//! takes ([`crate::db::Cursor::to_token`]); the errors of a sort, a page, a cursor, a facet or a projection that does
//! not fit the schema, and the projection itself.

use std::collections::BTreeSet;

use super::{ExecError, Interrupt};
use crate::document::Document;
use crate::relax::RelaxSettings;
use crate::schema::{CollectionSchema, FieldId};
use crate::segment::ReadError;

mod base64url;
mod cursor;
mod fingerprint;
mod json;
mod query;
mod response;

pub use cursor::{CURSOR_TOKEN_VERSION, CursorTokenError, MAX_CURSOR_TOKEN_LEN};
pub use json::MAX_REQUEST_JSON_LEN;
pub use query::{QueryRequest, QueryRequestError, QueryResponse, QueryResults, RunOptions};
pub use response::{ResponseJsonError, TypedSortValue, base64url_text};

/// The largest `offset + limit` of a page (SPEC §7.4): deeper pages use a cursor.
pub const MAX_WINDOW: usize = 10_000;

/// Why a search request cannot run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RequestError {
    /// A sort key on a field that is not in the schema or has no column (SPEC §7.4).
    #[error("cannot sort by field {field:?}: {reason}")]
    SortField {
        /// The field.
        field: FieldId,
        /// Why.
        reason: &'static str,
    },
    /// More sort keys than [`super::MAX_SORT_KEYS`].
    #[error("{count} sort keys, more than the {max} allowed")]
    TooManySortKeys {
        /// The keys given.
        count: usize,
        /// The most allowed.
        max: usize,
    },
    /// A page whose `offset + limit` is above [`MAX_WINDOW`] (SPEC §7.4).
    #[error(
        "offset {offset} + limit {limit} is above the window of {max}: page deeper with a cursor"
    )]
    Window {
        /// The offset asked for.
        offset: usize,
        /// The limit asked for.
        limit: usize,
        /// [`MAX_WINDOW`].
        max: usize,
    },
    /// The page's documents take more bytes as JSON than the caller asked for ([`crate::db::Execution::page_bytes`]).
    #[error("the JSON text is longer than the {max} bytes asked for")]
    PageTooLong {
        /// The bound.
        max: usize,
    },
    /// A cursor whose values do not match the sort's keys in number or type (SPEC §7.4).
    #[error("a cursor that does not match the sort: {reason}")]
    Cursor {
        /// Why.
        reason: &'static str,
    },
    /// A cursor from another snapshot, collection, or memtable view (SPEC §7.4). Locations are indices into the
    /// view that produced the cursor, so using it elsewhere can repeat a tied hit or pass one over.
    #[error(
        "cursor from collection {cursor_collection:?} at snapshot {cursor_seq}, memtable {cursor_version}; this search is collection {collection:?} at snapshot {seq}, memtable {version}"
    )]
    CursorView {
        /// [`crate::db::Snapshot::seq`] recorded on the cursor.
        cursor_seq: u64,
        /// [`crate::memtable::MemtableView::version`] recorded on the cursor.
        cursor_version: u64,
        /// Collection the cursor was taken from.
        cursor_collection: String,
        /// [`crate::db::Snapshot::seq`] of this search.
        seq: u64,
        /// [`crate::memtable::MemtableView::version`] of this search.
        version: u64,
        /// Collection being searched.
        collection: String,
    },
    /// A cursor from a plan with the other proximity setting (SPEC §7.2, §7.4): the bonus changes scores, so paging
    /// after the cursor under this plan could repeat a hit or pass one over.
    #[error("cursor from a plan with proximity {cursor}; this search's plan has proximity {plan}")]
    CursorProximity {
        /// Whether the cursor's plan scored the proximity bonus.
        cursor: bool,
        /// Whether this search's plan does.
        plan: bool,
    },
    /// A cursor from a search with other relaxation settings (SPEC §7.4, §7.6, ROADMAP 8.3.1): its levels, `min_results`,
    /// `fill` or `filters` differ, so this search would build other steps or stop elsewhere, and its page would not be a
    /// slice of the cursor's ranking. A plain search, and one that runs L0 alone, has none.
    #[error("cursor from a search with relaxation settings {}; this search has {}", show(cursor.as_ref()), show(search.as_ref()))]
    CursorRelax {
        /// The settings the cursor recorded.
        cursor: Option<RelaxSettings>,
        /// This search's.
        search: Option<RelaxSettings>,
    },
    /// A cursor from the search of another request (SPEC §7.4, ROADMAP 10.1.24): its `q`, `fields`, `filter`,
    /// `soft_filter` or limits differ, as its fingerprint ([`crate::db::Cursor::request`]) says, so this search ranks
    /// otherwise and its page would not be a slice of the cursor's ranking. A search run without a request has no
    /// fingerprint: its cursors page only such a search, and a request's page only a request's.
    #[error(
        "a cursor from another request: its query, fields, filters or limits are not this request's{}",
        match (cursor, search) {
            (true, false) => " (the cursor is a request's, this search is run without one)",
            (false, true) => " (the cursor is from a search run without a request)",
            _ => "",
        }
    )]
    CursorRequest {
        /// Whether the cursor records a request's fingerprint.
        cursor: bool,
        /// Whether this search is a request's.
        search: bool,
    },
    /// A cursor from a relaxation step this search cannot page after (SPEC §7.6, ROADMAP 8.1.3): a step after L0
    /// given to a search that does not relax (every hit it returns ranks before it), or a step after the last step
    /// of its own cascade.
    #[error("a cursor from relaxation step {step}, its cascade's last step {last}: {reason}")]
    CursorStep {
        /// The cursor's step.
        step: usize,
        /// The last step of its cascade.
        last: usize,
        /// Why.
        reason: &'static str,
    },
    /// Two values of types the sort key did not produce were compared (SPEC §7.4). `Sort::check` rejects
    /// such a cursor. They are not a tie: that would skip or repeat a hit.
    #[error("sort values of a type the key did not produce")]
    MismatchedSortValue,
    /// A hit names a segment index the views do not have. A search builds every location from those views, so this
    /// is an invariant break: the hit is not dropped.
    #[error("hit in segment {index}, and the search has {segments} segments")]
    HitSegment {
        /// The index the hit named.
        index: usize,
        /// How many segment views the search has.
        segments: usize,
    },
    /// A facet on a field that is not a `keyword` field with `facet: true` (SPEC §7.5).
    #[error("cannot facet on field {field:?}: {reason}")]
    FacetField {
        /// The field.
        field: FieldId,
        /// Why.
        reason: &'static str,
    },
    /// More facets than [`super::MAX_FACETS`].
    #[error("{count} facets, more than the {max} allowed")]
    TooManyFacets {
        /// The facets asked for.
        count: usize,
        /// The most allowed.
        max: usize,
    },
    /// A facet size outside `1..=`[`super::MAX_FACET_SIZE`].
    #[error("facet size {size} is outside 1..={max}")]
    FacetSize {
        /// The size asked for.
        size: usize,
        /// The largest allowed.
        max: usize,
    },
    /// A projected name that is neither a stored field nor, in a collection that is not `strict`, an extra field
    /// (SPEC §7.5.1). The message names a long one by its length.
    #[error("cannot return field {}: {reason}", crate::query::shown_name(name))]
    Projection {
        /// The name.
        name: String,
        /// Why.
        reason: &'static str,
    },
    /// A view could not be read.
    #[error(transparent)]
    Read(ReadError),
    /// The search was cancelled or ran past its deadline (ROADMAP 7.6.2).
    #[error(transparent)]
    Interrupted(#[from] Interrupt),
}

impl From<ReadError> for RequestError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Interrupted(i) => Self::Interrupted(i),
            e => Self::Read(e),
        }
    }
}

impl From<ExecError> for RequestError {
    fn from(e: ExecError) -> Self {
        match e {
            ExecError::Read(e) => e.into(),
            ExecError::Interrupted(i) => Self::Interrupted(i),
        }
    }
}

/// Which stored fields a hit returns (SPEC §7.5.1); its id and blob reference always come back.
///
/// ```
/// use persia_engine::schema::{FieldKind, SchemaBuilder};
/// use persia_engine::search::Projection;
///
/// let schema = SchemaBuilder::new("c").field("n", FieldKind::I64 { stored: false }).build()?;
/// assert!(Projection::fields(["n"], &schema).is_err()); // not stored
/// assert!(Projection::fields(["other"], &schema).is_err()); // a strict collection has no extra fields
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Projection {
    /// Every stored field and extra field.
    #[default]
    All,
    /// None: the id and the blob reference only.
    None,
    /// These fields and extra fields.
    Fields {
        /// Fields of the schema, all stored.
        fields: BTreeSet<FieldId>,
        /// Names of extra fields.
        extra: BTreeSet<String>,
    },
}

impl Projection {
    /// The fields named `names`, each a field of `schema` with `stored: true` or, when `schema` is not `strict`, any
    /// other name, an extra field.
    ///
    /// # Errors
    /// [`RequestError::Projection`] for a field that is not stored, or a name outside a `strict` schema.
    pub fn fields<S: AsRef<str>>(
        names: impl IntoIterator<Item = S>,
        schema: &CollectionSchema,
    ) -> Result<Self, RequestError> {
        let (mut fields, mut extra) = (BTreeSet::new(), BTreeSet::new());
        for name in names {
            let name = name.as_ref();
            match schema.field(name) {
                Some(field) if field.kind().stored() => {
                    fields.insert(field.id());
                }
                Some(_) => {
                    return Err(RequestError::Projection {
                        name: name.into(),
                        reason: "the field is not stored",
                    });
                }
                None if schema.strict() => {
                    return Err(RequestError::Projection {
                        name: name.into(),
                        reason: "no such field in a strict collection",
                    });
                }
                None => {
                    extra.insert(name.to_owned());
                }
            }
        }
        Ok(Self::Fields { fields, extra })
    }

    /// `document` with only the projected fields.
    pub(crate) fn apply(&self, document: &mut Document) {
        match self {
            Self::All => {}
            Self::None => document.retain(|_| false, |_| false),
            Self::Fields { fields, extra } => {
                document.retain(|f| fields.contains(&f), |name| extra.contains(name));
            }
        }
    }
}

/// Relaxation settings as [`RequestError::CursorRelax`] names them: `none` for a search that runs L0 alone.
fn show(settings: Option<&RelaxSettings>) -> String {
    settings.map_or_else(|| "none (L0 only)".to_owned(), ToString::to_string)
}
