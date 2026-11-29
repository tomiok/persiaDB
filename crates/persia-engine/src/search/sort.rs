//! Sorting hits by score or by columns (SPEC §7.4, ROADMAP 7.5.1): a [`Sort`] is a list of keys checked against the
//! schema, and a view's best `k` matches by it are kept in a bounded heap.
//!
//! In a view, a document's value for a key is its score, its column key (SPEC §5.2.1), or a keyword ordinal: the
//! view's dictionary is in byte order, so ordinals compare as values do there. Only the hits a view keeps get their
//! keyword bytes, which is what hits of different views compare by.

use core::cmp::Ordering;

use super::request::RequestError;
use super::{Hit, Interrupt, Matcher, Ticks, Watch};
use persia_format::for_codec::{key_to_f64, key_to_i64};

use crate::document::{MAX_DATETIME, MIN_DATETIME};
use crate::schema::{CollectionSchema, FieldId, FieldType};
use crate::segment::{KeyBlock, ReadError, SectionKind, SegmentCorruption};
use crate::view::{KeyReader, KeywordReader, SearchView};

/// The most keys a [`Sort`] has (SPEC §7.4).
pub const MAX_SORT_KEYS: usize = 16;

/// The direction of a sort key.
///
/// ```
/// use persia_engine::search::{Order, SortKey};
///
/// // The default sort is the score, largest first.
/// assert_eq!(SortKey::score(), SortKey::Score { order: Order::Desc });
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

/// Where documents without a value go, whatever the order (SPEC §7.4).
///
/// ```
/// use persia_engine::schema::{FieldKind, SchemaBuilder};
/// use persia_engine::search::{Missing, Order, SortKey};
///
/// let schema = SchemaBuilder::new("c").field("price", FieldKind::F64 { stored: true }).build()?;
/// let price = schema.field("price").ok_or("no field")?.id();
/// assert_eq!(Missing::default(), Missing::Last);
/// // `SortKey::field` puts them last; a struct literal puts them where asked.
/// let first = SortKey::Field { field: price, order: Order::Desc, missing: Missing::First };
/// assert_ne!(first, SortKey::field(price, Order::Desc));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Missing {
    /// After every document with a value.
    #[default]
    Last,
    /// Before every document with a value.
    First,
}

/// One key of a [`Sort`].
///
/// ```
/// use persia_engine::schema::{FieldKind, SchemaBuilder};
/// use persia_engine::search::{Missing, Order, Sort, SortKey};
///
/// let schema = SchemaBuilder::new("c").field("price", FieldKind::F64 { stored: true }).build()?;
/// let price = schema.field("price").ok_or("no field")?.id();
/// let by_price = SortKey::field(price, Order::Asc);
/// assert_eq!(by_price, SortKey::Field { field: price, order: Order::Asc, missing: Missing::Last });
/// let sort = Sort::new([by_price, SortKey::score()], &schema)?;
/// assert_eq!(sort.keys().collect::<Vec<_>>(), [by_price, SortKey::score()]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// The score (SPEC §7.2).
    Score {
        /// `Desc` ranks the best match first.
        order: Order,
    },
    /// A field's value: a `keyword`, `i64`, `f64`, `datetime` or `bool` field.
    Field {
        /// The field.
        field: FieldId,
        /// The direction.
        order: Order,
        /// Where documents without a value go.
        missing: Missing,
    },
}

impl SortKey {
    /// The score, best first: the default sort.
    ///
    /// ```
    /// use persia_engine::search::{Order, SortKey};
    ///
    /// assert_eq!(SortKey::score(), SortKey::Score { order: Order::Desc });
    /// ```
    pub const fn score() -> Self {
        Self::Score { order: Order::Desc }
    }

    /// `field` in `order`, documents without a value last.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    /// use persia_engine::search::{Missing, Order, SortKey};
    ///
    /// let schema = SchemaBuilder::new("c").field("year", FieldKind::I64 { stored: true }).build()?;
    /// let year = schema.field("year").ok_or("no field")?.id();
    /// let key = SortKey::field(year, Order::Desc);
    /// assert_eq!(key, SortKey::Field { field: year, order: Order::Desc, missing: Missing::Last });
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub const fn field(field: FieldId, order: Order) -> Self {
        Self::Field {
            field,
            order,
            missing: Missing::Last,
        }
    }

    fn order(self) -> Order {
        match self {
            Self::Score { order } | Self::Field { order, .. } => order,
        }
    }

    fn missing(self) -> Missing {
        match self {
            Self::Score { .. } => Missing::Last,
            Self::Field { missing, .. } => missing,
        }
    }
}

/// What a key reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Score,
    /// An `i64`, `f64`, `datetime` or `bool` column: its keys.
    Column(Column),
    Keyword,
}

/// The type of a column a key reads, which bounds the keys a document can hold in it (SPEC §5.2.1, §6.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    I64,
    F64,
    Datetime,
    Bool,
}

/// A hit's value for one sort key (SPEC §7.4): what it ranks by, and what a cursor holds.
#[derive(Debug, Clone, PartialEq)]
pub enum SortValue {
    /// The document has no value in the field.
    Missing,
    /// Its score; `-0.0` ranks as `0.0`.
    Score(f64),
    /// Its column key (SPEC §5.2.1; `bool`: 0 or 1): unsigned order is value order. It is what a cursor compares,
    /// not a display value: `persia_format::for_codec::key_to_i64` (`i64`, `datetime`) and `key_to_f64` decode it,
    /// and the hit's document holds the value as stored.
    Key(u64),
    /// Its keyword value: the smallest it holds for an ascending key, the largest for a descending one.
    Keyword(Vec<u8>),
}

/// How hits rank: keys in order, checked against the schema (SPEC §7.4). Ties after them go by location (§7.3).
///
/// ```
/// use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
/// use persia_engine::search::{Order, Sort, SortKey};
///
/// let schema = SchemaBuilder::new("c")
///     .field("body", FieldKind::Text(TextOptions::default()))
///     .field("price", FieldKind::F64 { stored: true })
///     .build()?;
/// let price = schema.field("price").map(|f| f.id()).ok_or("no field")?;
/// let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
/// let sort = Sort::new([SortKey::field(price, Order::Asc), SortKey::score()], &schema)?;
/// assert!(!sort.is_score());
/// assert!(Sort::new([SortKey::field(body, Order::Asc)], &schema).is_err()); // text has no column
/// assert!(Sort::new([], &schema)?.is_score());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Sort {
    keys: Vec<(SortKey, Kind)>,
}

impl Default for Sort {
    fn default() -> Self {
        Self::score()
    }
}

impl Sort {
    /// By score, best first.
    ///
    /// ```
    /// use persia_engine::search::{Sort, SortKey};
    ///
    /// let sort = Sort::score();
    /// assert!(sort.is_score());
    /// assert_eq!(sort.keys().collect::<Vec<_>>(), [SortKey::score()]);
    /// assert_eq!(Sort::default(), sort);
    /// ```
    pub fn score() -> Self {
        Self {
            keys: vec![(SortKey::score(), Kind::Score)],
        }
    }

    /// By `keys` in order; none is [`Self::score`].
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
    /// use persia_engine::search::{Order, RequestError, Sort, SortKey};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("brand", FieldKind::Keyword(KeywordOptions::default()))
    ///     .field("note", FieldKind::Stored)
    ///     .build()?;
    /// let (brand, note) = (schema.field("brand").ok_or("no field")?.id(), schema.field("note").ok_or("no field")?.id());
    /// let sort = Sort::new([SortKey::field(brand, Order::Asc)], &schema)?;
    /// assert_eq!(sort.keys().len(), 1);
    /// // A `stored` field has no column to sort by.
    /// let stored = Sort::new([SortKey::field(note, Order::Asc)], &schema);
    /// assert!(matches!(stored, Err(RequestError::SortField { .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`RequestError::TooManySortKeys`] above [`MAX_SORT_KEYS`]; [`RequestError::SortField`] for a field not in
    /// `schema` or without a column (`text`, `stored`).
    pub fn new(
        keys: impl IntoIterator<Item = SortKey>,
        schema: &CollectionSchema,
    ) -> Result<Self, RequestError> {
        let keys: Vec<SortKey> = keys.into_iter().collect();
        if keys.len() > MAX_SORT_KEYS {
            return Err(RequestError::TooManySortKeys {
                count: keys.len(),
                max: MAX_SORT_KEYS,
            });
        }
        if keys.is_empty() {
            return Ok(Self::score());
        }
        let keys = keys
            .into_iter()
            .map(|key| {
                let kind = match key {
                    SortKey::Score { .. } => Kind::Score,
                    SortKey::Field { field, .. } => {
                        let f = schema.field_by_id(field).ok_or(RequestError::SortField {
                            field,
                            reason: "no such field",
                        })?;
                        match f.field_type() {
                            FieldType::Keyword => Kind::Keyword,
                            FieldType::I64 => Kind::Column(Column::I64),
                            FieldType::F64 => Kind::Column(Column::F64),
                            FieldType::Datetime => Kind::Column(Column::Datetime),
                            FieldType::Bool => Kind::Column(Column::Bool),
                            FieldType::Text | FieldType::Stored => {
                                return Err(RequestError::SortField {
                                    field,
                                    reason: "the field has no column",
                                });
                            }
                        }
                    }
                };
                Ok((key, kind))
            })
            .collect::<Result<_, RequestError>>()?;
        Ok(Self { keys })
    }

    /// The keys, in order.
    pub fn keys(&self) -> impl ExactSizeIterator<Item = SortKey> + '_ {
        self.keys.iter().map(|&(k, _)| k)
    }

    /// Whether it is [`Self::score`]: the order pruning ranks by (SPEC §7.3).
    pub fn is_score(&self) -> bool {
        matches!(*self.keys, [(SortKey::Score { order: Order::Desc }, _)])
    }

    /// Whether its first key is the score descending, with or without further keys: a match scoring below the `k`-th
    /// kept hit ranks after it whatever the later keys, so pruning applies (SPEC §7.4, ROADMAP 7.4.11).
    pub(crate) fn is_score_led(&self) -> bool {
        matches!(
            self.keys.first(),
            Some((SortKey::Score { order: Order::Desc }, _))
        )
    }

    /// Checks that `keys` (a cursor's: the sort that ranked its hit) are this sort's keys, in order (SPEC §7.4).
    ///
    /// # Errors
    /// [`RequestError::Cursor`] when they are not.
    pub(crate) fn check_keys(&self, keys: &[SortKey]) -> Result<(), RequestError> {
        if self.keys().eq(keys.iter().copied()) {
            Ok(())
        } else {
            Err(RequestError::Cursor {
                reason: "a cursor of another sort: other keys, orders or placements of missing values",
            })
        }
    }

    /// Checks that `values` (a cursor's) has one value per key, of the key's type.
    ///
    /// # Errors
    /// [`RequestError::Cursor`] when it does not.
    pub(crate) fn check(&self, values: &[SortValue]) -> Result<(), RequestError> {
        if values.len() != self.keys.len() {
            return Err(RequestError::Cursor {
                reason: "not one value per sort key",
            });
        }
        let fits = self.keys.iter().zip(values).all(|(&(_, kind), v)| {
            matches!(
                (kind, v),
                (Kind::Score, SortValue::Score(s)) if !s.is_nan()
            ) || matches!(
                (kind, v),
                (Kind::Column(_), SortValue::Key(_) | SortValue::Missing)
                    | (Kind::Keyword, SortValue::Keyword(_) | SortValue::Missing)
            )
        });
        if fits {
            Ok(())
        } else {
            Err(RequestError::Cursor {
                reason: "a value of another type than its sort key",
            })
        }
    }

    /// How `a` ranks against `b` by the keys: `Less` first.
    ///
    /// # Errors
    /// [`RequestError::MismatchedSortValue`] when both values are present and not of the key's type. [`Self::check`]
    /// rejects such a cursor, and a search does not produce one. They are not a tie: `Ordering::Equal` would skip or
    /// repeat a hit. `unreachable!` is denied on this crate, so every build returns the error.
    pub(crate) fn compare(
        &self,
        a: &[SortValue],
        b: &[SortValue],
    ) -> Result<Ordering, RequestError> {
        for ((key, _), (a, b)) in self.keys.iter().zip(a.iter().zip(b)) {
            let o = order_present(*key, a.present(), b.present(), || match (a, b) {
                (SortValue::Score(x), SortValue::Score(y)) => Ok((x + 0.0).total_cmp(&(y + 0.0))),
                (SortValue::Key(x), SortValue::Key(y)) => Ok(x.cmp(y)),
                (SortValue::Keyword(x), SortValue::Keyword(y)) => Ok(x.cmp(y)),
                _ => Err(RequestError::MismatchedSortValue),
            })?;
            if o != Ordering::Equal {
                return Ok(o);
            }
        }
        Ok(Ordering::Equal)
    }

    fn compare_local(&self, a: &[Local], b: &[Local]) -> Result<Ordering, RequestError> {
        for ((key, _), (a, b)) in self.keys.iter().zip(a.iter().zip(b)) {
            let o = order_present(*key, a.present(), b.present(), || match (a, b) {
                (Local::Score(x), Local::Score(y)) => Ok(x.total_cmp(y)),
                (Local::Num(x), Local::Num(y)) => Ok(x.cmp(y)),
                _ => Err(RequestError::MismatchedSortValue),
            })?;
            if o != Ordering::Equal {
                return Ok(o);
            }
        }
        Ok(Ordering::Equal)
    }
}

/// `key`'s order of two values. `present` runs only when both have a value, and may reject a pair whose types
/// the key did not produce.
fn order_present(
    key: SortKey,
    a_present: bool,
    b_present: bool,
    present: impl FnOnce() -> Result<Ordering, RequestError>,
) -> Result<Ordering, RequestError> {
    if a_present && b_present {
        let ordering = present()?;
        return Ok(by_key(key, true, true, || ordering));
    }
    Ok(by_key(key, a_present, b_present, || Ordering::Equal))
}

/// `key`'s order of two values: a missing one where `missing` puts it, two present ones by `present`.
fn by_key(
    key: SortKey,
    a_present: bool,
    b_present: bool,
    present: impl FnOnce() -> Ordering,
) -> Ordering {
    let missing_first = key.missing() == Missing::First;
    match (a_present, b_present) {
        (false, false) => Ordering::Equal,
        (false, true) if missing_first => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, false) if missing_first => Ordering::Greater,
        (true, false) => Ordering::Less,
        (true, true) => match key.order() {
            Order::Asc => present(),
            Order::Desc => present().reverse(),
        },
    }
}

impl SortValue {
    fn present(&self) -> bool {
        !matches!(self, Self::Missing)
    }
}

/// A document's value for a key within one view: its score (`-0.0` as `0.0`), or a column key or keyword ordinal.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Local {
    Missing,
    Score(f64),
    Num(u64),
}

impl Local {
    fn present(self) -> bool {
        self != Self::Missing
    }
}

/// A hit of one view, sorted: its docid, score and sort values.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SortedHit {
    pub(crate) docid: u32,
    pub(crate) score: f64,
    pub(crate) values: Vec<SortValue>,
}

/// Which matches tied with a cursor on every key rank after it, in one view: those of a view after the cursor's
/// location, none of one before it, and in its own the docids above its.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ties {
    All,
    None,
    Above(u32),
}

impl Ties {
    pub(crate) fn admit(self, docid: u32) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Above(d) => docid > d,
        }
    }
}

enum Reader<K, W> {
    Score,
    Keys(K),
    Keywords(W),
}

/// The best `k` matches of `matcher` in `view` by `sort`, best first, ties by docid; with `after`, only the matches
/// ranking after the cursor's values (ties per [`Ties`]). `seen`, if given, is called with every match, in docid order
/// (a facet counts them). Without it, a sort whose first key is a column's (`missing: last`) skips the FOR blocks whose
/// keys all rank after the worst of `k` kept hits (ROADMAP 7.5.6): their matches are not visited, and the score is read
/// only for a match that enters the heap, unless a key needs it first.
///
/// A [`Sort::is_score_led`] sort without `seen` prunes: the matcher may skip the matches scoring below the worst
/// of `k` kept hits, or below a threshold `watch` gives: such a match ranks after `k` hits whatever its later keys.
/// One scoring as much may still win on a later key, so every threshold is applied as the next float below it
/// (`set_min_competitive` skips at most its argument; ROADMAP 7.4.11). Rises are published to `watch`, and the kept
/// hits handed to it at the end, as [`super::collect_where`] does.
///
/// # Errors
/// A corruption of the view; a field `view` does not have with the key's type; a keyword ordinal with no bytes;
/// [`RequestError::MismatchedSortValue`] if a kept value is not of its key's type; [`RequestError::Interrupted`] when
/// `watch` reports the search cancelled or past its deadline.
pub(crate) fn top_sorted<V: SearchView>(
    sort: &Sort,
    view: &V,
    matcher: &mut (impl Matcher + ?Sized),
    k: usize,
    after: Option<(&[SortValue], Ties)>,
    mut seen: Option<impl FnMut(u32)>,
    watch: &mut impl Watch,
) -> Result<Vec<SortedHit>, RequestError> {
    // Without `seen` (a facet counts every match), a score-led sort prunes.
    let prune = seen.is_none() && sort.is_score_led();
    if prune && k == 0 {
        watch.check()?;
        return Ok(Vec::new());
    }
    let mut threshold: Option<f64> = None;
    look(watch, matcher, prune)?;
    let mut ticks = Ticks::default();
    let mut readers = readers(sort, view)?;
    let mut heap = Heap::new(k);
    let mut scratch: Vec<Local> = Vec::with_capacity(sort.keys.len());
    // A column sort reads the score only for a match that enters the heap; a key on the score needs it first.
    let scores_first = sort.keys.iter().any(|&(_, kind)| kind == Kind::Score);
    let lead = lead_column(sort).filter(|_| seen.is_none());
    let only = sort.keys.len() == 1;
    let mut bound: Option<KeyBlock> = None;
    let mut unbounded = false;
    let mut next = matcher.next()?;
    while let Some(docid) = next {
        if ticks.due() {
            look(watch, matcher, prune)?;
        }
        if let Some(seen) = seen.as_mut() {
            seen(docid);
        }
        if k == 0 {
            next = matcher.next()?;
            continue;
        }
        // A FOR block whose keys all lose to the worst kept hit is skipped (ROADMAP 7.5.6); its bounds are read once.
        if let Some(order) = lead
            && let Some(&Local::Num(worst)) = heap.worst().and_then(|w| w.locals().first())
            && let Some(Reader::Keys(keys)) = readers.first_mut()
        {
            if !unbounded && bound.is_none_or(|b| !(b.start..b.end).contains(&docid)) {
                bound = keys.block(docid)?;
                // A reader without bounds (the memtable, a `bool` column) has none for any document.
                unbounded = bound.is_none();
            }
            if let Some(block) = bound.filter(|b| (b.start..b.end).contains(&docid))
                && block_loses(order, only, block, worst)
            {
                next = matcher.advance(block.end)?;
                continue;
            }
        }
        consider(
            Considered {
                sort,
                docid,
                scores_first,
                after,
            },
            matcher,
            &mut readers,
            &mut scratch,
            &mut heap,
        )?;
        // A score-led sort's worst kept hit has its score first.
        if prune
            && let Some(&Local::Score(worst)) = heap.worst().and_then(|w| w.locals().first())
            && threshold.is_none_or(|old| worst > old)
        {
            threshold = Some(worst);
            matcher.set_min_competitive(worst.next_down());
            watch.publish(worst);
        }
        next = matcher.next()?;
    }
    let hits = finish(sort, heap, &readers)?;
    if prune {
        let kept: Vec<Hit> = hits
            .iter()
            .map(|h| Hit {
                docid: h.docid,
                score: h.score,
            })
            .collect();
        watch.finish(&kept);
    }
    Ok(hits)
}

/// Looks at `watch`, applying the threshold it gives, strictly ([`top_sorted`]), when the collector prunes. A later
/// view's watch may give a threshold already strict (the next float below an earlier view's); taking it down again
/// only lets through a match scoring exactly that float, which the heap then compares, so this rule need not know
/// what the watch did.
fn look(
    watch: &mut impl Watch,
    matcher: &mut (impl Matcher + ?Sized),
    prune: bool,
) -> Result<(), Interrupt> {
    if let Some(t) = watch.check()?
        && prune
    {
        matcher.set_min_competitive(t.next_down());
    }
    Ok(())
}

/// The order of the first key when it is a column's and puts missing values last: a FOR block's bounds
/// ([`KeyBlock`]) then bound every match of the block by it, those without a value ranking after every value.
fn lead_column(sort: &Sort) -> Option<Order> {
    match sort.keys.first() {
        Some(&(
            SortKey::Field {
                order,
                missing: Missing::Last,
                ..
            },
            Kind::Column(_),
        )) => Some(order),
        _ => None,
    }
}

/// Whether every match of `block` ranks after a kept hit whose first key is `worst`: its keys are all worse, or, when
/// the sort has `only` that key, no better (a tie ranks after it by docid, which ascends in a view). A match without a
/// value ranks last (`missing: last`).
fn block_loses(order: Order, only: bool, block: KeyBlock, worst: u64) -> bool {
    match order {
        Order::Asc => block.min > worst || (only && block.min == worst),
        Order::Desc => block.max < worst || (only && block.max == worst),
    }
}

/// One match of [`top_sorted`] and what it is ranked with.
#[derive(Clone, Copy)]
struct Considered<'s> {
    sort: &'s Sort,
    docid: u32,
    scores_first: bool,
    after: Option<(&'s [SortValue], Ties)>,
}

/// A sort key's reader of a view's columns and keywords.
type ViewReader<'v, V> = Reader<<V as SearchView>::Keys<'v>, <V as SearchView>::Keywords<'v>>;

/// One reader per key of `sort`, of `view`'s columns and keywords.
fn readers<'v, V: SearchView>(
    sort: &Sort,
    view: &'v V,
) -> Result<Vec<ViewReader<'v, V>>, ReadError> {
    sort.keys
        .iter()
        .map(|&(key, kind)| {
            Ok(match (key, kind) {
                (SortKey::Field { field, .. }, Kind::Column(_)) => Reader::Keys(view.keys(field)?),
                (SortKey::Field { field, .. }, Kind::Keyword) => {
                    Reader::Keywords(view.keywords(field)?)
                }
                _ => Reader::Score,
            })
        })
        .collect()
}

/// `docid`'s value for `key` from its `reader`: `score` for a score key, the column key, or the keyword ordinal (the
/// smallest for an ascending key, the largest for a descending one), or missing.
///
/// # Errors
/// A corruption of the view, or a keyword ordinal with no bytes: it fails before a heap keeps it, and materializing
/// the hit checks again.
fn local<K: KeyReader, W: KeywordReader>(
    reader: &mut Reader<K, W>,
    key: SortKey,
    docid: u32,
    score: f64,
) -> Result<Local, RequestError> {
    Ok(match reader {
        Reader::Score => Local::Score(score),
        Reader::Keys(keys) => keys.key(docid)?.map_or(Local::Missing, Local::Num),
        Reader::Keywords(words) => {
            let ords = words.ords(docid)?;
            let ord = match key.order() {
                Order::Asc => ords.first(),
                Order::Desc => ords.last(),
            };
            match ord.copied() {
                Some(ord) => {
                    keyword_bytes(words, ord, key, docid)?;
                    Local::Num(ord)
                }
                None => Local::Missing,
            }
        }
    })
}

/// Keeps the match `matcher` is on in `heap` if it ranks before the worst kept one (and after the cursor).
fn consider<K: KeyReader, W: KeywordReader>(
    c: Considered<'_>,
    matcher: &mut (impl Matcher + ?Sized),
    readers: &mut [Reader<K, W>],
    scratch: &mut Vec<Local>,
    heap: &mut Heap,
) -> Result<(), RequestError> {
    let Considered {
        sort,
        docid,
        scores_first,
        after,
    } = c;
    let score = if scores_first {
        Some(matcher.score()? + 0.0)
    } else {
        None
    };
    // Led by the score, a match scoring below the worst kept hit loses on the first key: read no column for it.
    if let Some(s) = score
        && sort.is_score_led()
        && let Some(&Local::Score(worst)) = heap.worst().and_then(|w| w.locals().first())
        && s < worst
    {
        return Ok(());
    }
    scratch.clear();
    for (&(key, _), reader) in sort.keys.iter().zip(readers.iter_mut()) {
        scratch.push(local(reader, key, docid, score.unwrap_or(0.0))?);
    }
    if let Some((cursor, ties)) = after {
        match compare_to_cursor(sort, scratch, cursor, readers, docid)? {
            Ordering::Less => return Ok(()),
            Ordering::Equal if !ties.admit(docid) => return Ok(()),
            Ordering::Equal | Ordering::Greater => {}
        }
    }
    // Docids ascend: a match tied with the worst kept one ranks after it.
    if let Some(worst) = heap.worst()
        && sort.compare_local(scratch, worst.locals())? != Ordering::Less
    {
        return Ok(());
    }
    let score = match score {
        Some(s) => s,
        None => matcher.score()? + 0.0,
    };
    // The values are copied into the entry. A push does not allocate a `Box<[Local]>`.
    let entry = Entry::new(scratch, docid, score);
    heap.push(&entry, |a, b| rank(sort, a, b))
}

/// The hits of `heap`, best first, with their sort values.
fn finish<K, W: KeywordReader>(
    sort: &Sort,
    heap: Heap,
    readers: &[Reader<K, W>],
) -> Result<Vec<SortedHit>, RequestError> {
    let entries = heap.into_sorted(sort)?;
    let mut hits = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut values = Vec::with_capacity(usize::from(entry.len));
        for ((local, reader), &key) in entry.locals().iter().zip(readers).zip(&sort.keys) {
            values.push(to_sort_value(*local, reader, key, entry.docid)?);
        }
        hits.push(SortedHit {
            docid: entry.docid,
            score: entry.score,
            values,
        });
    }
    Ok(hits)
}

/// `docid`'s value in `view` for each key of `sort`, as a hit states them (SPEC §7.4), read as [`top_sorted`] reads
/// them. For hits ranked by another order than `sort` (L5 `fallback`, SPEC §7.6), whose values are still their
/// cursor's.
///
/// # Errors
/// A corruption of the view; a field `view` does not have with the key's type; a keyword ordinal with no bytes.
pub(crate) fn sort_values<V: SearchView>(
    sort: &Sort,
    view: &V,
    docid: u32,
    score: f64,
) -> Result<Vec<SortValue>, RequestError> {
    let mut readers = readers(sort, view)?;
    let mut values = Vec::with_capacity(sort.keys.len());
    for (&(key, kind), reader) in sort.keys.iter().zip(readers.iter_mut()) {
        let local = local(reader, key, docid, score + 0.0)?;
        values.push(to_sort_value(local, reader, (key, kind), docid)?);
    }
    Ok(values)
}

/// The bytes of keyword ordinal `ord`. `None` is corruption, never an empty value that sorts first.
fn keyword_bytes<W: KeywordReader>(
    words: &W,
    ord: u64,
    key: SortKey,
    docid: u32,
) -> Result<&[u8], ReadError> {
    words.value(ord).ok_or_else(|| past_dictionary(key, docid))
}

/// `local` as a sort value, for the sort key `key` of kind `kind`. A keyword ordinal with no bytes, and a column key
/// no document can hold ([`column_key`]), are [`ReadError::Section`]: the column is damaged, and its value is never
/// stated as a hit's.
fn to_sort_value<K, W: KeywordReader>(
    local: Local,
    reader: &Reader<K, W>,
    (key, kind): (SortKey, Kind),
    docid: u32,
) -> Result<SortValue, RequestError> {
    Ok(match (local, reader, kind) {
        (Local::Missing, _, _) => SortValue::Missing,
        (Local::Score(score), Reader::Score, _) => SortValue::Score(score),
        (Local::Num(ord), Reader::Keywords(words), _) => {
            SortValue::Keyword(keyword_bytes(words, ord, key, docid)?.to_vec())
        }
        (Local::Num(value), Reader::Keys(_), Kind::Column(column)) => {
            SortValue::Key(column_key(column, value, key, docid)?)
        }
        (Local::Score(_) | Local::Num(_), _, _) => return Err(RequestError::MismatchedSortValue),
    })
}

/// `value`, a key of a column of type `column`, when a document can hold it (SPEC §5.2.1, §6.4.1, as `verify` checks
/// a segment's columns): `0` or `1` for a `bool`, a `datetime` in its range, a finite `f64` other than `-0.0`, any
/// `i64`. Another is corruption at `docid`'s key, never a value a hit or a cursor states.
fn column_key(column: Column, value: u64, key: SortKey, docid: u32) -> Result<u64, ReadError> {
    let what = match column {
        Column::I64 => return Ok(value),
        Column::Bool if value <= 1 => return Ok(value),
        Column::Bool => "a bool column key other than 0 or 1",
        Column::Datetime if (MIN_DATETIME..=MAX_DATETIME).contains(&key_to_i64(value)) => {
            return Ok(value);
        }
        Column::Datetime => "a datetime column key out of range",
        Column::F64 => {
            let v = key_to_f64(value);
            if v.is_finite() && !(v == 0.0 && v.is_sign_negative()) {
                return Ok(value);
            }
            "an f64 column key that is not a finite number other than -0.0"
        }
    };
    Err(column_corruption(key, docid, what))
}

/// How a view's values rank against a cursor's: `Greater` after it.
///
/// # Errors
/// A keyword ordinal with no bytes, or a present value of a type the key did not produce.
fn compare_to_cursor<K, W: KeywordReader>(
    sort: &Sort,
    values: &[Local],
    cursor: &[SortValue],
    readers: &[Reader<K, W>],
    docid: u32,
) -> Result<Ordering, RequestError> {
    for (((key, _), reader), (a, b)) in sort.keys.iter().zip(readers).zip(values.iter().zip(cursor))
    {
        let o = order_present(*key, a.present(), b.present(), || match (a, b, reader) {
            (Local::Score(x), SortValue::Score(y), Reader::Score) => Ok(x.total_cmp(&(y + 0.0))),
            (Local::Num(ord), SortValue::Keyword(y), Reader::Keywords(words)) => {
                Ok(keyword_bytes(words, *ord, *key, docid)?.cmp(y.as_slice()))
            }
            (Local::Num(x), SortValue::Key(y), Reader::Keys(_)) => Ok(x.cmp(y)),
            _ => Err(RequestError::MismatchedSortValue),
        })?;
        if o != Ordering::Equal {
            return Ok(o);
        }
    }
    Ok(Ordering::Equal)
}

/// One kept hit. Sort values sit in the entry (`len` of them): a push copies the array and does not allocate.
/// Column-sort pruning (ROADMAP 7.5.6) skips whole FOR blocks before an entry is built.
#[derive(Debug, Clone, Copy)]
struct Entry {
    values: [Local; MAX_SORT_KEYS],
    len: u8,
    docid: u32,
    score: f64,
}

impl Entry {
    fn new(values: &[Local], docid: u32, score: f64) -> Self {
        let mut stored = [Local::Missing; MAX_SORT_KEYS];
        let n = values.len().min(stored.len());
        debug_assert_eq!(n, values.len(), "a sort has more keys than MAX_SORT_KEYS");
        if let (Some(dst), Some(src)) = (stored.get_mut(..n), values.get(..n)) {
            dst.copy_from_slice(src);
        }
        Self {
            values: stored,
            len: u8::try_from(n).unwrap_or(u8::MAX),
            docid,
            score,
        }
    }

    fn locals(&self) -> &[Local] {
        let n = usize::from(self.len).min(self.values.len());
        self.values.get(..n).unwrap_or(&[])
    }
}

fn rank(sort: &Sort, a: &Entry, b: &Entry) -> Result<Ordering, RequestError> {
    Ok(sort
        .compare_local(a.locals(), b.locals())?
        .then(a.docid.cmp(&b.docid)))
}

/// At most `k` entries, the one that ranks last on top: a binary heap ordered by a comparator that needs the sort.
#[derive(Debug)]
struct Heap {
    k: usize,
    items: Vec<Entry>,
}

impl Heap {
    fn new(k: usize) -> Self {
        Self {
            k,
            // A deep page should not reserve memory for hits that never come.
            items: Vec::with_capacity(k.min(1024)),
        }
    }

    /// The entry a better one replaces, once `k` are kept.
    fn worst(&self) -> Option<&Entry> {
        if self.items.len() < self.k {
            return None;
        }
        self.items.first()
    }

    /// Keeps `entry`, dropping the worst when `k` are kept; the caller checked it ranks before the worst.
    fn push(
        &mut self,
        entry: &Entry,
        rank: impl Fn(&Entry, &Entry) -> Result<Ordering, RequestError>,
    ) -> Result<(), RequestError> {
        if self.k == 0 {
            return Ok(());
        }
        if self.items.len() < self.k {
            self.items.push(*entry);
            let mut i = self.items.len().saturating_sub(1);
            while i > 0 {
                let parent = i.saturating_sub(1) / 2;
                if !self.later(i, parent, &rank)? {
                    break;
                }
                self.items.swap(i, parent);
                i = parent;
            }
            return Ok(());
        }
        if let Some(top) = self.items.first_mut() {
            *top = *entry;
        }
        let mut i = 0;
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut largest = i;
            if l < self.items.len() && self.later(l, largest, &rank)? {
                largest = l;
            }
            if r < self.items.len() && self.later(r, largest, &rank)? {
                largest = r;
            }
            if largest == i {
                break;
            }
            self.items.swap(i, largest);
            i = largest;
        }
        Ok(())
    }

    /// Whether item `a` ranks after item `b`.
    fn later(
        &self,
        a: usize,
        b: usize,
        rank: &impl Fn(&Entry, &Entry) -> Result<Ordering, RequestError>,
    ) -> Result<bool, RequestError> {
        match (self.items.get(a), self.items.get(b)) {
            (Some(a), Some(b)) => Ok(rank(a, b)? == Ordering::Greater),
            _ => Ok(false),
        }
    }

    /// Best first. Present values at one key must share a type: `sort_by` cannot report an error, and a comparator
    /// that sometimes fails is not a total order.
    fn into_sorted(self, sort: &Sort) -> Result<Vec<Entry>, RequestError> {
        if !locals_agree(&self.items) {
            return Err(RequestError::MismatchedSortValue);
        }
        let mut items = self.items;
        items.sort_by(|a, b| match rank(sort, a, b) {
            Ok(ordering) => ordering,
            Err(_) => a.docid.cmp(&b.docid),
        });
        Ok(items)
    }
}

/// A keyword ord of `docid` with no value in its view's dictionary: corruption, never an empty value ranked.
fn past_dictionary(key: SortKey, docid: u32) -> ReadError {
    column_corruption(key, docid, "a keyword ord past its dictionary")
}

/// The corruption `what` of the column `key` reads, at `docid`.
fn column_corruption(key: SortKey, docid: u32, what: &'static str) -> ReadError {
    let field = match key {
        SortKey::Field { field, .. } => field.get(),
        SortKey::Score { .. } => 0,
    };
    ReadError::Section {
        kind: SectionKind::Columns,
        field,
        position: u64::from(docid),
        reason: SegmentCorruption::Invalid { what },
    }
}

/// Whether every entry has the same number of values, and each key is at most one present type (`Score` or `Num`).
/// A missing value may sit beside either; two present types at one key must not be sorted as a tie.
fn locals_agree(entries: &[Entry]) -> bool {
    let Some(width) = entries.first().map(|entry| entry.locals().len()) else {
        return true;
    };
    if entries.iter().any(|entry| entry.locals().len() != width) {
        return false;
    }
    for key in 0..width {
        let mut score = false;
        let mut num = false;
        for entry in entries {
            match entry.locals().get(key) {
                Some(Local::Score(_)) => score = true,
                Some(Local::Num(_)) => num = true,
                _ => {}
            }
        }
        if score && num {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{FieldKind, KeywordOptions, SchemaBuilder};

    /// A block loses when every key in it ranks after the worst kept one; with one key, a tie loses too (ROADMAP 7.5.6).
    #[test]
    fn a_block_loses_only_when_no_key_in_it_can_rank_before_the_worst() {
        let block = |min, max| KeyBlock {
            start: 0,
            end: 1024,
            min,
            max,
        };
        for (order, only, b, worst, loses) in [
            (Order::Asc, true, block(10, 20), 9, true),
            (Order::Asc, true, block(10, 20), 10, true),
            (Order::Asc, false, block(10, 20), 10, false),
            (Order::Asc, true, block(10, 20), 11, false),
            (Order::Asc, true, block(0, u64::MAX), 0, true),
            (Order::Asc, false, block(0, u64::MAX), 0, false),
            (Order::Desc, true, block(10, 20), 21, true),
            (Order::Desc, true, block(10, 20), 20, true),
            (Order::Desc, false, block(10, 20), 20, false),
            (Order::Desc, true, block(10, 20), 19, false),
            (Order::Desc, true, block(0, u64::MAX), u64::MAX, true),
            (Order::Desc, false, block(0, u64::MAX), u64::MAX, false),
            (Order::Desc, true, block(0, u64::MAX), 5, false),
        ] {
            assert_eq!(
                block_loses(order, only, b, worst),
                loses,
                "{order:?}, only {only}, {b:?}, worst {worst}"
            );
        }
    }

    fn keyword_sort() -> (Sort, SortKey) {
        let schema = SchemaBuilder::new("c")
            .field("tag", FieldKind::Keyword(KeywordOptions::default()))
            .build()
            .unwrap();
        let tag = schema.field("tag").unwrap().id();
        let key = SortKey::field(tag, Order::Asc);
        let sort = Sort::new([key], &schema).unwrap();
        (sort, key)
    }

    /// A dictionary that reports ordinals and then has no bytes for them.
    struct NoBytes;

    impl KeywordReader for NoBytes {
        fn ords(&mut self, _: u32) -> Result<&[u64], ReadError> {
            Ok(&[0])
        }

        fn value(&self, _: u64) -> Option<&[u8]> {
            None
        }

        fn len(&self) -> u64 {
            0
        }
    }

    struct Bytes(&'static [u8]);

    impl KeywordReader for Bytes {
        fn ords(&mut self, _: u32) -> Result<&[u64], ReadError> {
            Ok(&[0])
        }

        fn value(&self, ord: u64) -> Option<&[u8]> {
            (ord == 0).then_some(self.0)
        }

        fn len(&self) -> u64 {
            1
        }
    }

    #[test]
    fn compare_orders_missing_and_rejects_a_mismatched_type() {
        let schema = SchemaBuilder::new("c")
            .field("n", FieldKind::I64 { stored: true })
            .build()
            .unwrap();
        let n = schema.field("n").unwrap().id();
        let sort = Sort::new([SortKey::field(n, Order::Asc)], &schema).unwrap();
        assert_eq!(
            sort.compare(&[SortValue::Missing], &[SortValue::Key(1)])
                .unwrap(),
            Ordering::Greater
        );
        assert_eq!(
            sort.compare(&[SortValue::Key(1)], &[SortValue::Key(2)])
                .unwrap(),
            Ordering::Less
        );
        assert!(matches!(
            sort.compare(&[SortValue::Key(1)], &[SortValue::Keyword(b"a".to_vec())]),
            Err(RequestError::MismatchedSortValue)
        ));

        let scores = Sort::score();
        assert_eq!(
            scores
                .compare(&[SortValue::Score(1.0)], &[SortValue::Score(2.0)])
                .unwrap(),
            Ordering::Greater
        );
        assert!(matches!(
            scores.compare(&[SortValue::Score(1.0)], &[SortValue::Key(1)]),
            Err(RequestError::MismatchedSortValue)
        ));
        assert!(matches!(
            scores.compare_local(&[Local::Score(1.0)], &[Local::Num(1)]),
            Err(RequestError::MismatchedSortValue)
        ));
        assert_eq!(
            scores
                .compare_local(&[Local::Missing], &[Local::Score(1.0)])
                .unwrap(),
            Ordering::Greater
        );
    }

    #[test]
    fn a_keyword_ord_with_no_bytes_is_an_error() {
        let (sort, key) = keyword_sort();
        let err = keyword_bytes(&NoBytes, 0, key, 4).unwrap_err();
        assert!(matches!(
            err,
            ReadError::Section {
                reason: SegmentCorruption::Invalid { what },
                ..
            } if what == "a keyword ord past its dictionary"
        ));

        let readers: [Reader<(), NoBytes>; 1] = [Reader::Keywords(NoBytes)];
        let err = compare_to_cursor(
            &sort,
            &[Local::Num(0)],
            &[SortValue::Keyword(b"a".to_vec())],
            &readers,
            4,
        )
        .unwrap_err();
        assert!(matches!(err, RequestError::Read(ReadError::Section { .. })));

        let err = to_sort_value(
            Local::Num(0),
            &Reader::<(), NoBytes>::Keywords(NoBytes),
            (key, Kind::Keyword),
            4,
        )
        .unwrap_err();
        assert!(matches!(err, RequestError::Read(ReadError::Section { .. })));

        let readers: [Reader<(), Bytes>; 1] = [Reader::Keywords(Bytes(b"m"))];
        assert_eq!(
            compare_to_cursor(
                &sort,
                &[Local::Num(0)],
                &[SortValue::Keyword(b"a".to_vec())],
                &readers,
                4,
            )
            .unwrap(),
            Ordering::Greater
        );
        assert_eq!(
            to_sort_value(
                Local::Num(0),
                &Reader::<(), Bytes>::Keywords(Bytes(b"m")),
                (key, Kind::Keyword),
                4
            )
            .unwrap(),
            SortValue::Keyword(b"m".to_vec())
        );
    }

    #[test]
    fn compare_to_cursor_rejects_a_value_of_the_wrong_type() {
        let (sort, _) = keyword_sort();
        let readers: [Reader<(), Bytes>; 1] = [Reader::Keywords(Bytes(b"m"))];
        let err = compare_to_cursor(&sort, &[Local::Num(0)], &[SortValue::Key(1)], &readers, 0)
            .unwrap_err();
        assert!(matches!(err, RequestError::MismatchedSortValue));
    }

    /// ROADMAP 10.1.31 review: a column key no document can hold is corruption of the column at the hit's docid,
    /// before a hit or a cursor states it (SPEC §5.2.1, §6.4.1); every key a document can hold passes, at the bounds.
    #[test]
    fn a_column_key_no_document_can_hold_is_corruption() {
        use persia_format::for_codec::{f64_to_key, i64_to_key};

        let key = SortKey::field(FieldId::new(3), Order::Asc);
        let refused = [
            (Column::Bool, 2, "a bool column key other than 0 or 1"),
            (
                Column::Bool,
                u64::MAX,
                "a bool column key other than 0 or 1",
            ),
            (
                Column::Datetime,
                i64_to_key(MAX_DATETIME + 1),
                "a datetime column key out of range",
            ),
            (
                Column::Datetime,
                i64_to_key(MIN_DATETIME - 1),
                "a datetime column key out of range",
            ),
            (
                Column::F64,
                f64_to_key(f64::NAN),
                "an f64 column key that is not a finite number other than -0.0",
            ),
            (
                Column::F64,
                f64_to_key(f64::INFINITY),
                "an f64 column key that is not a finite number other than -0.0",
            ),
            (
                Column::F64,
                f64_to_key(f64::NEG_INFINITY),
                "an f64 column key that is not a finite number other than -0.0",
            ),
            (
                Column::F64,
                f64_to_key(-0.0),
                "an f64 column key that is not a finite number other than -0.0",
            ),
        ];
        for (column, value, expected) in refused {
            let err = to_sort_value(
                Local::Num(value),
                &Reader::<(), NoBytes>::Keys(()),
                (key, Kind::Column(column)),
                9,
            )
            .unwrap_err();
            assert!(
                matches!(
                    err,
                    RequestError::Read(ReadError::Section {
                        kind: SectionKind::Columns,
                        field: 3,
                        position: 9,
                        reason: SegmentCorruption::Invalid { what },
                    }) if what == expected
                ),
                "{column:?} {value:#x}: {err:?}"
            );
        }
        let held = [
            (Column::Bool, 0),
            (Column::Bool, 1),
            (Column::Datetime, i64_to_key(MAX_DATETIME)),
            (Column::Datetime, i64_to_key(MIN_DATETIME)),
            (Column::F64, f64_to_key(0.0)),
            (Column::F64, f64_to_key(f64::MAX)),
            (Column::F64, f64_to_key(-f64::MAX)),
            (Column::I64, 0),
            (Column::I64, u64::MAX),
        ];
        for (column, value) in held {
            let got = to_sort_value(
                Local::Num(value),
                &Reader::<(), NoBytes>::Keys(()),
                (key, Kind::Column(column)),
                9,
            );
            assert_eq!(got.unwrap(), SortValue::Key(value), "{column:?} {value:#x}");
        }
    }
}
