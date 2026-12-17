//! Facet counts over `keyword` fields (SPEC §7.5, ROADMAP 7.5.3): per view, the matching documents' values are
//! counted by ordinal from the view's keyword column; the views' counts merge by value bytes, so they are exact, and
//! the values with the highest counts are returned.

use std::collections::HashMap;

use roaring::RoaringBitmap;

use super::request::RequestError;
use crate::schema::{CollectionSchema, Field, FieldId, FieldKind};
use crate::segment::{ReadError, SectionKind, SegmentCorruption};
use crate::view::{KeywordReader, SearchView};

/// The most values a facet returns (SPEC §7.5).
pub const MAX_FACET_SIZE: usize = 1_000;

/// The values a facet returns unless asked otherwise (SPEC §7.5).
pub const DEFAULT_FACET_SIZE: usize = 10;

/// The most facets a request counts (SPEC §7.5).
pub const MAX_FACETS: usize = 16;

/// A facet to count: a `keyword` field with `facet: true`, and how many values to return.
///
/// ```
/// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
/// use persia_engine::search::FacetRequest;
///
/// let schema = SchemaBuilder::new("c")
///     .field("brand", FieldKind::Keyword(KeywordOptions::default().facet(true)))
///     .field("sku", FieldKind::Keyword(KeywordOptions::default()))
///     .build()?;
/// let brand = schema.field("brand").map(|f| f.id()).ok_or("no field")?;
/// let sku = schema.field("sku").map(|f| f.id()).ok_or("no field")?;
/// assert_eq!(FacetRequest::new(brand, 5, &schema)?.size(), 5);
/// assert!(FacetRequest::new(sku, 5, &schema).is_err()); // not `facet: true`
/// assert!(FacetRequest::new(brand, 0, &schema).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FacetRequest {
    field: FieldId,
    size: usize,
}

impl FacetRequest {
    /// The `size` most frequent values of `field` among the matches.
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
    /// use persia_engine::search::{FacetRequest, MAX_FACET_SIZE, RequestError};
    ///
    /// let schema = SchemaBuilder::new("c")
    ///     .field("brand", FieldKind::Keyword(KeywordOptions::default().facet(true)))
    ///     .build()?;
    /// let brand = schema.field("brand").ok_or("no field")?.id();
    /// let facet = FacetRequest::new(brand, 3, &schema)?;
    /// assert_eq!((facet.field(), facet.size()), (brand, 3));
    /// let too_many = FacetRequest::new(brand, MAX_FACET_SIZE + 1, &schema);
    /// assert!(matches!(too_many, Err(RequestError::FacetSize { .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`RequestError::FacetField`] for a field that is not a `keyword` field with `facet: true`;
    /// [`RequestError::FacetSize`] for a size outside `1..=`[`MAX_FACET_SIZE`].
    pub fn new(
        field: FieldId,
        size: usize,
        schema: &CollectionSchema,
    ) -> Result<Self, RequestError> {
        match schema.field_by_id(field).map(Field::kind) {
            Some(FieldKind::Keyword(o)) if o.facet => {}
            Some(FieldKind::Keyword(_)) => {
                return Err(RequestError::FacetField {
                    field,
                    reason: "the field does not have `facet: true`",
                });
            }
            Some(_) => {
                return Err(RequestError::FacetField {
                    field,
                    reason: "not a keyword field",
                });
            }
            None => {
                return Err(RequestError::FacetField {
                    field,
                    reason: "no such field",
                });
            }
        }
        if !(1..=MAX_FACET_SIZE).contains(&size) {
            return Err(RequestError::FacetSize {
                size,
                max: MAX_FACET_SIZE,
            });
        }
        Ok(Self { field, size })
    }

    /// The field.
    pub fn field(&self) -> FieldId {
        self.field
    }

    /// How many values it returns at most.
    pub fn size(&self) -> usize {
        self.size
    }
}

/// One value of a facet and the matches holding it.
///
/// ```
/// use persia_engine::search::FacetValue;
///
/// let acme = FacetValue::new(b"acme", 2);
/// assert_eq!(String::from_utf8(acme.value.clone())?, "acme");
/// assert_eq!(acme.count, 2);
/// assert_eq!(acme, FacetValue::new("acme", 2));
/// # Ok::<(), std::string::FromUtf8Error>(())
/// ```
///
/// It is `#[non_exhaustive]`, so a facet's value may carry more without breaking a caller (ROADMAP 10.5.35): outside
/// `persia-engine` it is built with [`Self::new`], not a struct literal.
///
/// ```compile_fail,E0639
/// use persia_engine::search::FacetValue;
///
/// let acme = FacetValue { value: b"acme".to_vec(), count: 2 };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FacetValue {
    /// The keyword value.
    pub value: Vec<u8>,
    /// The live matching documents that hold it.
    pub count: u64,
}

impl FacetValue {
    /// `value`, held by `count` live matching documents: for a caller that builds the values it expects of a search.
    ///
    /// ```
    /// use persia_engine::search::FacetValue;
    ///
    /// let acme = FacetValue::new("acme", 2);
    /// assert_eq!((acme.value.as_slice(), acme.count), (&b"acme"[..], 2));
    /// assert_eq!(FacetValue::new(b"acme".to_vec(), 2), acme);
    /// ```
    pub fn new(value: impl Into<Vec<u8>>, count: u64) -> Self {
        Self {
            value: value.into(),
            count,
        }
    }
}

/// A facet's counts: its values with the highest counts, then ascending bytes (SPEC §7.5).
///
/// ```
/// use persia_engine::db::{Database, DatabaseOptions};
/// use persia_engine::document::{Document, Value};
/// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
/// use persia_engine::search::request::{QueryRequest, QueryResults, RunOptions};
/// use persia_engine::search::{FacetCounts, FacetRequest, FacetValue};
/// use persia_engine::wal::Durability;
/// use persia_storage::container::sim::SimFile;
///
/// let schema = SchemaBuilder::new("shoes")
///     .field("brand", FieldKind::Keyword(KeywordOptions::default().facet(true)))
///     .build()?;
/// let brand = schema.field("brand").ok_or("no field")?.id();
/// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
/// db.create_collection(schema.clone())?;
/// for (id, by) in [("a", "acme"), ("b", "zeta"), ("c", "acme")] {
///     db.put("shoes", &Document::new(id).with(brand, Value::String(by.into())), Durability::Fsync)?;
/// }
/// let snapshot = db.snapshot();
/// let shoes = snapshot.collection("shoes").ok_or("no collection")?;
///
/// // An empty `q` matches every document; the facet counts them by brand, most frequent first.
/// let request = QueryRequest::new("").with_facets([FacetRequest::new(brand, 10, &schema)?]);
/// let response = request.run(shoes, &RunOptions::default())?;
/// let QueryResults::Relaxed(found) = &response.results else { return Err("not relaxed".into()) };
/// let expected = FacetCounts::new(brand, [FacetValue::new("acme", 2), FacetValue::new("zeta", 1)]);
/// assert_eq!((expected.field, expected.values.len()), (brand, 2));
/// assert_eq!(found.facets, [expected]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// It is `#[non_exhaustive]`, so a facet's results may grow (range facets, a count of the other values, a truncation
/// flag) without breaking a caller (ROADMAP 10.5.35): outside `persia-engine` it is built with [`Self::new`], not a
/// struct literal.
///
/// ```compile_fail,E0639
/// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
/// use persia_engine::search::FacetCounts;
///
/// let schema = SchemaBuilder::new("shoes").field("brand", FieldKind::Keyword(KeywordOptions::default())).build()?;
/// let brand = schema.field("brand").ok_or("no field")?.id();
/// let none = FacetCounts { field: brand, values: Vec::new() };
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FacetCounts {
    /// The field.
    pub field: FieldId,
    /// At most the request's `size` values, every count above 0.
    pub values: Vec<FacetValue>,
}

impl FacetCounts {
    /// `field`'s `values`, in the order given: for a caller that builds the counts it expects of a search, which
    /// returns at most the request's `size` values, every count above 0, highest counts first, then ascending bytes
    /// (SPEC §7.5).
    ///
    /// ```
    /// use persia_engine::schema::{FieldKind, KeywordOptions, SchemaBuilder};
    /// use persia_engine::search::{FacetCounts, FacetValue};
    ///
    /// let schema = SchemaBuilder::new("shoes").field("brand", FieldKind::Keyword(KeywordOptions::default())).build()?;
    /// let brand = schema.field("brand").ok_or("no field")?.id();
    /// let counts = FacetCounts::new(brand, vec![FacetValue::new("zeta", 1), FacetValue::new("acme", 2)]);
    /// assert_eq!(counts.field, brand);
    /// assert_eq!(counts.values, [FacetValue::new("zeta", 1), FacetValue::new("acme", 2)]); // as given
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(field: FieldId, values: impl IntoIterator<Item = FacetValue>) -> Self {
        Self {
            field,
            values: values.into_iter().collect(),
        }
    }
}

/// One facet's counts, summed over the views added so far.
#[derive(Debug, Clone)]
pub(crate) struct FacetCounter {
    request: FacetRequest,
    totals: HashMap<Vec<u8>, u64>,
}

impl FacetCounter {
    pub(crate) fn new(request: FacetRequest) -> Self {
        Self {
            request,
            totals: HashMap::new(),
        }
    }

    /// Adds the values of the documents `docs` of `view` (its live matches).
    ///
    /// # Errors
    /// A corruption of the view; a field `view` does not have as a `keyword` field.
    pub(crate) fn add<V: SearchView>(
        &mut self,
        view: &V,
        docs: &RoaringBitmap,
    ) -> Result<(), ReadError> {
        if docs.is_empty() {
            return Ok(());
        }
        let mut words = view.keywords(self.request.field)?;
        let mut counts = OrdCounts::default();
        counts.expect(words.len(), docs.len());
        // A run of the matches at a time, so a reader reads a block's documents together (ROADMAP 15.2.42).
        let mut run = Vec::with_capacity(usize::try_from(docs.len()).unwrap_or(CHUNK).min(CHUNK));
        let mut docids = docs.iter();
        loop {
            run.clear();
            run.extend(docids.by_ref().take(CHUNK));
            if run.is_empty() {
                break;
            }
            words.count_ords(&run, |ord| counts.add(ord))?;
        }
        self.absorb(&words, counts)
    }

    /// Adds the values of the ords `counts` counted, read from `words`.
    ///
    /// # Errors
    /// An ord past the dictionary of `words`.
    fn absorb(&mut self, words: &impl KeywordReader, counts: OrdCounts) -> Result<(), ReadError> {
        let OrdCounts { by_ord, sparse, .. } = counts;
        let counted = (0_u64..).zip(by_ord).filter(|&(_, n)| n > 0).chain(sparse);
        for (ord, n) in counted {
            let Some(value) = words.value(ord) else {
                return Err(ReadError::Section {
                    kind: SectionKind::Columns,
                    field: self.request.field.get(),
                    position: ord,
                    reason: SegmentCorruption::Invalid {
                        what: "a keyword ord past its dictionary",
                    },
                });
            };
            match self.totals.get_mut(value) {
                Some(total) => *total = total.saturating_add(n),
                None => {
                    self.totals.insert(value.to_vec(), n);
                }
            }
        }
        Ok(())
    }

    /// Adds the counts of `other`, a counter of the same request over other views.
    pub(crate) fn merge(&mut self, other: Self) {
        for (value, n) in other.totals {
            let total = self.totals.entry(value).or_default();
            *total = total.saturating_add(n);
        }
    }

    /// The values with the highest counts, then ascending bytes.
    pub(crate) fn finish(self) -> FacetCounts {
        let mut values: Vec<FacetValue> = self
            .totals
            .into_iter()
            .map(|(value, count)| FacetValue { value, count })
            .collect();
        let by_rank = |a: &FacetValue, b: &FacetValue| {
            b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value))
        };
        if values.len() > self.request.size {
            values.select_nth_unstable_by(self.request.size, by_rank);
            values.truncate(self.request.size);
        }
        values.sort_unstable_by(by_rank);
        FacetCounts {
            field: self.request.field,
            values,
        }
    }
}

/// Matches counted at a time: a run of a view's matches in docid order, which a reader reads by block of its column
/// (ROADMAP 15.2.42).
const CHUNK: usize = 4096;

/// One facet's counts by ordinal over one view: a dense array when the dictionary is small beside the matches, else
/// a map (and the ords the array does not hold, past the dictionary, which [`FacetCounter::absorb`] refuses).
#[derive(Debug, Default)]
struct OrdCounts {
    by_ord: Vec<u64>,
    sparse: HashMap<u64, u64>,
    /// The documents counted and to be counted, as [`Self::expect`] was told.
    matches: u64,
}

impl OrdCounts {
    /// Before `more` documents more of a dictionary of `len` values: the dense array once the dictionary is at most 4
    /// values per match (or 1 024), the counts so far moved into it. The counts do not depend on it.
    fn expect(&mut self, len: u64, more: u64) {
        self.matches = self.matches.saturating_add(more);
        if !self.by_ord.is_empty() || len == 0 || len > self.matches.saturating_mul(4).max(1024) {
            return;
        }
        self.by_ord = vec![0; usize::try_from(len).unwrap_or(0)];
        let mut past = HashMap::new();
        for (ord, n) in self.sparse.drain() {
            match self
                .by_ord
                .get_mut(usize::try_from(ord).unwrap_or(usize::MAX))
            {
                Some(slot) => *slot = slot.saturating_add(n),
                None => {
                    past.insert(ord, n);
                }
            }
        }
        self.sparse = past;
    }

    /// One document holds `ord`.
    #[inline]
    fn add(&mut self, ord: u64) {
        let n = match self
            .by_ord
            .get_mut(usize::try_from(ord).unwrap_or(usize::MAX))
        {
            Some(n) => n,
            None => self.sparse.entry(ord).or_default(),
        };
        *n = n.saturating_add(1);
    }
}

/// A view's facets counted while its matches are walked (ROADMAP 15.2.41, 15.2.42): each match is kept in a run,
/// and a full run is counted for every facet, so no set of the view's matches is built and walked again. What
/// [`FacetCounter::add`] counts over the same matches. Each facet keeps its reader and counts until [`Self::finish`]
/// (up to 16 at once, SPEC §7.5, where `add` holds one at a time): its two decoded blocks and, for a dictionary small
/// beside the matches, a count per value.
pub(crate) struct FacetWalk<'v, V: SearchView> {
    view: &'v V,
    facets: Vec<WalkedFacet<V::Keywords<'v>>>,
    /// The run: [`CHUNK`] places, allocated once when there is a facet, its first `len` filled.
    run: Vec<u32>,
    len: usize,
    /// The first error counting a run met: the walk cannot stop on it, so [`Self::finish`] returns it.
    failed: Option<ReadError>,
}

/// One facet of a [`FacetWalk`]: its counter, and its reader and counts once a match is counted.
struct WalkedFacet<K> {
    counter: FacetCounter,
    words: Option<K>,
    counts: OrdCounts,
}

impl<'v, V: SearchView> FacetWalk<'v, V> {
    /// Counts `requests` over the matches of `view` given to [`Self::push`].
    pub(crate) fn new(view: &'v V, requests: &[FacetRequest]) -> Self {
        Self {
            view,
            facets: requests
                .iter()
                .map(|&request| WalkedFacet {
                    counter: FacetCounter::new(request),
                    words: None,
                    counts: OrdCounts::default(),
                })
                .collect(),
            run: if requests.is_empty() {
                Vec::new()
            } else {
                vec![0; CHUNK]
            },
            len: 0,
            failed: None,
        }
    }

    /// Counts `docid`, a live match of the view above every one given before.
    // A store into the run's places: no growth path in every match walk this is inlined into, a column sort's too
    // even without a facet (ROADMAP 15.2.42: with one, `top_sorted` no longer inlined its key reads).
    #[inline]
    pub(crate) fn push(&mut self, docid: u32) {
        // A reader reads a run block by block, in docid order: a match out of order would count another document.
        debug_assert!(
            self.len
                .checked_sub(1)
                .and_then(|l| self.run.get(l))
                .is_none_or(|&last| last < docid),
            "matches pushed out of docid order"
        );
        if let Some(place) = self.run.get_mut(self.len) {
            *place = docid;
            self.len = self.len.saturating_add(1);
            if self.len == CHUNK {
                self.count_run();
            }
        }
    }

    /// The facets' counts over every match pushed.
    ///
    /// # Errors
    /// The first error counting met: a corruption of the view, or a field it does not have as a `keyword` field.
    pub(crate) fn finish(mut self) -> Result<Vec<FacetCounter>, ReadError> {
        self.count_run();
        if let Some(e) = self.failed {
            return Err(e);
        }
        self.facets
            .into_iter()
            .map(|f| {
                let mut counter = f.counter;
                if let Some(words) = f.words {
                    counter.absorb(&words, f.counts)?;
                }
                Ok(counter)
            })
            .collect()
    }

    /// Counts the run for every facet, then empties it; nothing more once counting failed.
    // Out of line, as `push` is kept small: a run is counted once per 4 096 matches.
    #[inline(never)]
    fn count_run(&mut self) {
        if self.len > 0 && self.failed.is_none() {
            let Self {
                view,
                facets,
                run,
                len,
                ..
            } = self;
            let run = run.get(..*len).unwrap_or_default();
            let counted = facets.iter_mut().try_for_each(|f| {
                let words = match &mut f.words {
                    Some(words) => words,
                    None => f.words.insert(view.keywords(f.counter.request.field)?),
                };
                f.counts
                    .expect(words.len(), u64::try_from(run.len()).unwrap_or(u64::MAX));
                let counts = &mut f.counts;
                words.count_ords(run, |ord| counts.add(ord))
            });
            if let Err(e) = counted {
                self.failed = Some(e);
            }
        }
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    //! The two ways a view's matches are counted (ROADMAP 15.2.41, 15.2.42): after the walk from their bitmap
    //! ([`FacetCounter::add`], the relaxation's fallback) and during it ([`FacetWalk`]), against the documents.
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::collections::{BTreeMap, BTreeSet};

    use persia_analysis::AnalyzerRegistry;
    use persia_format::ByteSource;

    use super::*;
    use crate::document::{Document, Value};
    use crate::schema::{KeywordOptions, SchemaBuilder};
    use crate::segment::{Segment, SegmentBuilder, SegmentMeta, SegmentWriter};
    use crate::view::SegmentView;

    const DOCS: u32 = 5_000;

    /// Document `i`'s values: none for one in 9, else one to three (a repeat among them), from a range that moves with
    /// its block of 1 024, so a block's ords read for another's change the counts.
    fn values(i: u32) -> Vec<String> {
        if i.is_multiple_of(9) {
            return Vec::new();
        }
        let base = i / 1024 * 5;
        let mut v = vec![format!("v{:02}", base + i % 4)];
        if i.is_multiple_of(3) {
            v.push(format!("v{:02}", base + (i / 3) % 7));
        }
        if i.is_multiple_of(5) {
            v.push(v[0].clone());
        }
        v
    }

    #[test]
    fn counted_from_the_bitmap_or_during_the_walk_the_counts_are_the_documents() {
        // An interrupt always in force: a deadline passed.
        struct Passed;
        impl crate::search::Interrupts for Passed {
            fn check(&self) -> Result<(), crate::search::Interrupt> {
                Err(crate::search::Interrupt::DeadlineExceeded)
            }
        }
        let schema = SchemaBuilder::new("c")
            .field(
                "tag",
                FieldKind::Keyword(KeywordOptions::default().facet(true)),
            )
            .build()
            .unwrap();
        let tag = schema.field("tag").unwrap().id();
        let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
        for i in 0..DOCS {
            let mut doc = Document::new(format!("d{i}"));
            if !values(i).is_empty() {
                doc = doc.with(tag, Value::Strings(values(i)));
            }
            b.add(&doc).unwrap();
        }
        let meta = SegmentMeta {
            segment_id: 1,
            created_at: 0,
            merge_generation: 0,
        };
        let bytes = SegmentWriter::new(&b, meta).finish().unwrap();
        let segment = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();
        let view = SegmentView::new(&segment, None);
        let request = FacetRequest::new(tag, MAX_FACET_SIZE, &schema).unwrap();
        let mut state = 5_u64;
        let mut lcg = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            state >> 33
        };
        let sets: Vec<(&str, Vec<u32>)> = vec![
            ("every document", (0..DOCS).collect()),
            ("every other", (0..DOCS).step_by(2).collect()),
            ("one in 40", (0..DOCS).step_by(40).collect()),
            (
                "two in three",
                (0..DOCS).filter(|_| lcg() % 3 < 2).collect(),
            ),
            ("each block's last", (1023..DOCS).step_by(1024).collect()),
            (
                "a run longer than a chunk",
                (0..DOCS).filter(|d| d % 1024 != 7).collect(),
            ),
        ];
        for (name, docs) in sets {
            let mut model = BTreeMap::<Vec<u8>, u64>::new();
            for &d in &docs {
                let distinct: BTreeSet<String> = values(d).into_iter().collect();
                for v in distinct {
                    *model.entry(v.into_bytes()).or_default() += 1;
                }
            }
            let mut model: Vec<FacetValue> = model
                .into_iter()
                .map(|(value, count)| FacetValue { value, count })
                .collect();
            model.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));

            let bitmap: RoaringBitmap = docs.iter().copied().collect();
            let mut added = FacetCounter::new(request);
            added.add(&view, &bitmap).unwrap();
            assert_eq!(added.finish().values, model, "{name}: from the bitmap");

            let mut walk = FacetWalk::new(&view, &[request, request]);
            for &d in &docs {
                walk.push(d);
            }
            let walked = walk.finish().unwrap();
            assert_eq!(walked.len(), 2);
            for counter in walked {
                assert_eq!(counter.finish().values, model, "{name}: during the walk");
            }
        }
        // No match: nothing read, nothing counted.
        let walked = FacetWalk::new(&view, &[request]).finish().unwrap();
        assert_eq!(walked[0].clone().finish().values, []);

        // A deadline passed while a run is counted: the walk cannot stop on it, so `finish` returns it; with no
        // match, nothing is read, so nothing looks at the deadline.
        let steps = crate::search::Steps::new(&Passed);
        let stopped = crate::search::Interruptible::new(&view, &steps);
        let mut walk = FacetWalk::new(&stopped, &[request]);
        for d in 0..DOCS {
            walk.push(d);
        }
        assert!(matches!(
            walk.finish(),
            Err(ReadError::Interrupted(
                crate::search::Interrupt::DeadlineExceeded
            ))
        ));
        let steps = crate::search::Steps::new(&Passed);
        let stopped = crate::search::Interruptible::new(&view, &steps);
        assert!(FacetWalk::new(&stopped, &[request]).finish().is_ok());
    }
}
