//! A search request over a collection (SPEC §7.4, §7.5, §7.5.1, ROADMAP 7.5): a sort, a page (`offset`/`limit` or
//! a cursor), facets and a projection, run over [`CollectionViews`].
//!
//! Each view keeps its best `offset + limit` hits by the sort, after the cursor when there is one; they merge into
//! the collection's by the sort, then location (segment order, the memtable last, docid). With facets every match is
//! visited, and counted for them as its view's walk meets it. The page's hits then get their documents, projected.

use std::sync::Arc;

use super::exec::{Execution, PageRoom, Thresholds, ViewWatch};
use super::snapshot::Located;
use super::views::CollectionViews;
use crate::document::Document;
use crate::relax::{RelaxLevel, RelaxSettings};
use crate::search::{
    Explanation, FacetCounter, FacetCounts, FacetRequest, FacetWalk, Interruptible, MAX_FACETS,
    MAX_WINDOW, Projection, Pruning, RequestError, SearchPlan, Selections, Sort, SortKey,
    SortValue, Steps, Ties, Watch, collect_where, top_sorted,
};
use crate::segment::{Segment, thread_source_reads};
use crate::view::{SearchView, SegmentView};

/// The hits a page returns unless asked otherwise (SPEC §7.4).
pub const DEFAULT_LIMIT: usize = 20;

/// What a search returns beside its query (SPEC §7.4, §7.5, §7.5.1). The default is the first 20 hits by score,
/// no facet, every stored field.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchRequest {
    /// How hits rank.
    pub sort: Sort,
    /// Hits skipped from the top (after the cursor, with one).
    pub offset: usize,
    /// Hits returned at most; `offset + limit` is at most [`MAX_WINDOW`].
    pub limit: usize,
    /// Only hits ranking after this one count: the cursor of the last hit of the page before.
    pub search_after: Option<Cursor>,
    /// Facets to count over every match.
    pub facets: Vec<FacetRequest>,
    /// The fields each hit returns.
    pub projection: Projection,
    /// Whether each hit returns how its score adds up ([`SearchHit::explanation`], SPEC §7.7). It costs about one
    /// unpruned search of each view holding hits of the page ([`SearchPlan::explain_all`]).
    pub explain: bool,
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            sort: Sort::score(),
            offset: 0,
            limit: DEFAULT_LIMIT,
            search_after: None,
            facets: Vec::new(),
            projection: Projection::All,
            explain: false,
        }
    }
}

/// The snapshot and memtable view a [`Cursor`] was taken from (SPEC §7.4). A search on another one returns
/// [`RequestError::CursorView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorOrigin {
    /// [`super::Snapshot::seq`] of that snapshot.
    pub seq: u64,
    /// [`crate::memtable::MemtableView::version`] of that view.
    pub version: u64,
    /// The collection the hit came from.
    pub collection: String,
}

/// Where a page starts (SPEC §7.4): a hit's sort values, location and [`CursorOrigin`], from [`SearchHit::cursor`].
/// Exact only for that snapshot, collection and memtable view, and under a plan with the same proximity setting
/// ([`RequestError::CursorProximity`]). Another view is [`RequestError::CursorView`]: locations are indices into the
/// view that returned the hit, so a cursor from elsewhere would repeat a tied hit or pass one over. It also records the
/// relaxation settings of its search ([`Self::relax`]), and a page under others is [`RequestError::CursorRelax`]
/// (ROADMAP 8.3.1). It records the sort's keys ([`Self::sort`]), and a page under another sort is
/// [`RequestError::Cursor`]. It records the fingerprint of its request ([`Self::request`]), and a page of another request is
/// [`RequestError::CursorRequest`] (ROADMAP 10.1.24).
#[derive(Debug, Clone, PartialEq)]
pub struct Cursor {
    /// The keys of the sort that ranked the hit, in order (SPEC §7.4): a page under other keys (another field, order
    /// or placement of missing values) would rank otherwise, and is [`RequestError::Cursor`].
    pub sort: Vec<SortKey>,
    /// One value per sort key.
    pub values: Vec<SortValue>,
    /// The hit's document.
    pub location: Located,
    /// The snapshot, collection and memtable view that produced the hit.
    pub origin: CursorOrigin,
    /// The relaxation step of the hit, the last step of its page's cascade and its hit step (SPEC §7.6), from
    /// [`super::RelaxedHit::cursor`]; `None` for a hit of a search that did not relax, which is step 0 of a cascade
    /// that stopped at L0.
    pub relaxed: Option<StepCursor>,
    /// Whether the plan that produced the hit scored the proximity bonus (SPEC §7.2, §7.4,
    /// [`SearchPlan::with_proximity`]). The bonus changes scores, so a page under a plan with the other setting would
    /// repeat or pass over hits: [`RequestError::CursorProximity`].
    pub proximity: bool,
    /// The relaxation settings of the search that produced the hit (SPEC §7.4, §7.6, ROADMAP 8.3.1): `None` from a plain
    /// search or a relaxed one that runs L0 alone (`relax: false`). A page under other settings would build other steps
    /// or stop elsewhere: [`RequestError::CursorRelax`].
    pub relax: Option<RelaxSettings>,
    /// The fingerprint of the request whose search produced the hit (SPEC §7.4, ROADMAP 10.1.24): a hash of its `q`,
    /// `fields`, `filter`, `soft_filter` and limits, recorded by [`crate::search::request::QueryRequest::run`]
    /// ([`crate::search::request::QueryRequest::fingerprint`]). `None` from a search run without a request
    /// ([`CollectionViews::search_with`], [`CollectionViews::search_relaxed`]). A page whose request has another
    /// fingerprint would rank otherwise: [`RequestError::CursorRequest`].
    pub request: Option<u64>,
}

/// Where in the relaxation cascade a [`Cursor`]'s hit is (SPEC §7.6, ROADMAP 8.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepCursor {
    /// The step that found the hit: 0 is L0's query.
    pub step: usize,
    /// The last step its page's cascade built, at least `step`.
    pub last: usize,
    /// Its cascade's *hit step* (ROADMAP 8.1.22): the last step that found a hit, from `step` to `last`, whose text
    /// every page of the query states (`effective`, `corrected`), though a page after the cursor may not search it.
    pub hit: usize,
    /// Whether the step is L5 `fallback`'s (SPEC §7.6, ROADMAP 8.1.34): a page after the cursor runs L5 at `step`, also
    /// when its cascade would build another level there (L5 run past the budget took the step after those completed).
    pub fallback: bool,
}

/// A hit of a search (SPEC §7.5.1).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// Where its document is.
    pub location: Located,
    /// Its score (SPEC §7.2), sorted by it or not.
    pub score: f64,
    /// Its value for each sort key.
    pub sort: Vec<SortValue>,
    /// Its id, blob reference and projected stored fields.
    pub document: Document,
    /// How its score adds up, when the request set [`SearchRequest::explain`] (SPEC §7.7).
    pub explanation: Option<Explanation>,
    /// The snapshot, collection and memtable view. [`Self::cursor`] copies it.
    pub origin: CursorOrigin,
    /// Its relaxation step, its cascade's last step and hit step (SPEC §7.6), unless step 0 of a cascade that stopped
    /// at L0.
    /// [`Self::cursor`] copies it, so the cursor of any hit pages from where the hit is.
    pub(super) relaxed: Option<StepCursor>,
    /// Whether its plan scored the proximity bonus. [`Self::cursor`] copies it.
    pub(super) proximity: bool,
    /// Its search's relaxation settings. [`Self::cursor`] copies it.
    pub(super) relax: Option<RelaxSettings>,
    /// The keys of the sort that ranked it, shared by the hits of a page. [`Self::cursor`] copies them.
    pub(super) sort_keys: Arc<[SortKey]>,
    /// The fingerprint of its request, when a request ran it. [`Self::cursor`] copies it.
    pub(super) request: Option<u64>,
}

impl SearchHit {
    /// The keys of the sort that ranked it, one per sort value.
    pub fn sort_keys(&self) -> &[SortKey] {
        &self.sort_keys
    }

    /// The cursor of the page after this hit, including the view that produced it, and for a hit of
    /// `search_relaxed` its step, its cascade's last step, and its hit step (SPEC §7.6), as
    /// [`RelaxedHit::cursor`](crate::db::RelaxedHit::cursor) gives.
    pub fn cursor(&self) -> Cursor {
        Cursor {
            sort: self.sort_keys.to_vec(),
            values: self.sort.clone(),
            location: self.location,
            origin: self.origin.clone(),
            relaxed: self.relaxed,
            proximity: self.proximity,
            relax: self.relax,
            request: self.request,
        }
    }
}

/// What a search returns.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResults {
    /// The page, best first.
    pub hits: Vec<SearchHit>,
    /// One per requested facet, in request order.
    pub facets: Vec<FacetCounts>,
}

/// A hit before its document is read.
#[derive(Debug, Clone)]
pub(super) struct Ranked {
    pub(super) location: Located,
    pub(super) score: f64,
    pub(super) values: Vec<SortValue>,
}

impl CollectionViews<'_> {
    /// Runs `plan` with `request` over the collection, pruning with `pruning` where the sort allows it (SPEC §7.3,
    /// §7.4): the page of hits by `request.sort`, each with its projected document, and the facet counts over every
    /// match. `plan` should be planned with [`super::CollectionSnapshot::search_statistics`] of the same memtable
    /// view.
    ///
    /// ```
    /// use persia_engine::db::{Database, DatabaseOptions, SearchRequest};
    /// use persia_engine::document::{Document, Value};
    /// use persia_engine::query::Query;
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    /// use persia_engine::search::{Order, Pruning, SearchPlan, Sort, SortKey};
    /// use persia_engine::wal::Durability;
    /// use persia_storage::container::sim::SimFile;
    ///
    /// let schema = SchemaBuilder::new("items").field("price", FieldKind::I64 { stored: true }).build()?;
    /// let price = schema.field("price").map(|f| f.id()).ok_or("no field")?;
    /// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
    /// db.create_collection(schema)?;
    /// for (id, p) in [("a", 30), ("b", 10), ("c", 20)] {
    ///     db.put("items", &Document::new(id).with(price, Value::I64(p)), Durability::Fsync)?;
    /// }
    /// let snapshot = db.snapshot();
    /// let items = snapshot.collection("items").ok_or("no collection")?;
    /// let memtable = items.memtable();
    /// let plan = SearchPlan::new(&Query::MatchAll, items.schema(), &items.search_statistics(&memtable))?;
    /// let request = SearchRequest {
    ///     sort: Sort::new([SortKey::field(price, Order::Asc)], items.schema())?,
    ///     limit: 2,
    ///     ..SearchRequest::default()
    /// };
    /// let views = items.views(&memtable)?;
    /// let page = views.search(&plan, &request, Pruning::default())?;
    /// assert_eq!(page.hits.iter().map(|h| h.document.id()).collect::<Vec<_>>(), ["b", "c"]);
    /// // The next page starts after the last hit.
    /// let next = SearchRequest { search_after: page.hits.last().map(|h| h.cursor()), ..request };
    /// let page = views.search(&plan, &next, Pruning::default())?;
    /// assert_eq!(page.hits.iter().map(|h| h.document.id()).collect::<Vec<_>>(), ["a"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`RequestError::Window`] when `offset + limit` is above [`MAX_WINDOW`]; [`RequestError::Cursor`] for a
    /// cursor that does not fit the sort; [`RequestError::CursorView`] for a cursor from another snapshot,
    /// collection or memtable view; [`RequestError::CursorProximity`] for a cursor from a plan with the other
    /// proximity setting; [`RequestError::CursorStep`] for a cursor from a relaxation step after L0
    /// ([`super::RelaxedHit::cursor`]); [`RequestError::CursorRelax`] for a cursor of a relaxing cascade (a plain search
    /// runs L0 alone, as `relax: false` does); [`RequestError::CursorRequest`] for a cursor from a request's search
    /// ([`Cursor::request`]); [`RequestError::TooManyFacets`] above [`MAX_FACETS`];
    /// [`RequestError::MismatchedSortValue`] if two sort values are not of the key's type;
    /// [`RequestError::HitSegment`] if a hit names a segment the views do not have (the hit is not skipped);
    /// [`RequestError::Read`] as [`SearchPlan::matcher`], or for a document that cannot be read.
    pub fn search(
        &self,
        plan: &SearchPlan,
        request: &SearchRequest,
        pruning: Pruning,
    ) -> Result<SearchResults, RequestError> {
        self.search_with(plan, request, &Execution::new(pruning))
    }

    /// As [`Self::search`], run as `exec` says (SPEC §7.3, ROADMAP 7.6): each view a task on its threads, keeping
    /// its own best `offset + limit` hits and counting its own facets. They merge in view order, so the page and the
    /// counts are the same whatever the threads or the timing.
    ///
    /// # Errors
    /// As [`Self::search`], for the first view in order that fails; [`RequestError::Interrupted`] once `exec`'s token
    /// is cancelled or its deadline passes, before the page's documents are read.
    pub fn search_with(
        &self,
        plan: &SearchPlan,
        request: &SearchRequest,
        exec: &Execution,
    ) -> Result<SearchResults, RequestError> {
        self.search_for(plan, request, exec, None)
    }

    /// [`Self::search_with`] for the request of `fingerprint` (`None` for none, ROADMAP 10.1.24): a cursor must have
    /// it, and every hit's cursor records it. A request's page from the top counts in the collection's relaxation metrics
    /// (ROADMAP 10.1.21): a query at level `exact`, `empty` when L0 found no hit.
    pub(crate) fn search_for(
        &self,
        plan: &SearchPlan,
        request: &SearchRequest,
        exec: &Execution,
        fingerprint: Option<u64>,
    ) -> Result<SearchResults, RequestError> {
        // A plain search runs L0 alone, as `relax: false` does (ROADMAP 8.3.1).
        let window = self.check_request(request, plan.proximity(), None, fingerprint)?;
        // A request's page from the top counts as a query in the relaxation metrics (SPEC §7.6, ROADMAP 10.1.21). It
        // collects one hit at least, so a page of `limit` 0 still tells whether L0 found one.
        let counts = fingerprint.is_some() && request.search_after.is_none();
        let collected = self.collect(
            plan,
            &Part {
                sort: &request.sort,
                after: request.search_after.as_ref(),
                facets: &request.facets,
                explain: request.explain,
                window: if counts { window.max(1) } else { window },
            },
            exec,
        )?;
        let found = !collected.ranked.is_empty();
        // Reading the page's documents is the last stage a deadline stops.
        exec.interrupt()?;
        let segments: Vec<_> = self.segments().collect();
        let page: Vec<Ranked> = collected
            .ranked
            .into_iter()
            .skip(request.offset)
            .take(request.limit)
            .collect();
        let explanations = if request.explain {
            self.explain_page(plan, &segments, &page, collected.kept, exec)?
        } else {
            Vec::new()
        };
        let mut hits = self.page_hits(
            &segments,
            page,
            explanations,
            &request.sort,
            &request.projection,
            (
                plan.proximity(),
                collected.read_ahead,
                &mut exec.page_room(),
            ),
        )?;
        for hit in &mut hits {
            hit.request = fingerprint;
        }
        if counts {
            // Level `exact`, never relaxed; empty when L0 found no hit, the zero-result queries.
            let hit = found.then_some(RelaxLevel::Exact);
            self.collection().relaxation.record(false, hit);
        }
        Ok(SearchResults {
            hits,
            facets: collected
                .facets
                .into_iter()
                .map(FacetCounter::finish)
                .collect(),
        })
    }

    /// The window of `request` (`offset + limit`), once its page, cursor and facets are checked (SPEC §7.4, §7.5).
    /// `proximity`: whether the plan the page runs scores the proximity bonus, which the cursor must match. `relax`: the
    /// settings of its relaxation cascade, which the cursor must match too (ROADMAP 8.3.1); `None` for a search that
    /// runs L0 alone, which no cursor from a step after L0 can page. `fingerprint`: the request's ([`Cursor::request`]),
    /// `None` for a search run without one, which the cursor must match too (ROADMAP 10.1.24).
    pub(super) fn check_request(
        &self,
        request: &SearchRequest,
        proximity: bool,
        relax: Option<RelaxSettings>,
        fingerprint: Option<u64>,
    ) -> Result<usize, RequestError> {
        let window = request
            .offset
            .checked_add(request.limit)
            .filter(|&w| w <= MAX_WINDOW)
            .ok_or(RequestError::Window {
                offset: request.offset,
                limit: request.limit,
                max: MAX_WINDOW,
            })?;
        if let Some(cursor) = &request.search_after {
            request.sort.check(&cursor.values)?;
            if let Some(StepCursor {
                step, last, hit, ..
            }) = cursor.relaxed
            {
                if step > last {
                    return Err(RequestError::CursorStep {
                        step,
                        last,
                        reason: "its step is after the last step of its cascade",
                    });
                }
                if hit < step || hit > last {
                    return Err(RequestError::CursorStep {
                        step,
                        last,
                        reason: "its hit step is before its step or after the last step of its cascade",
                    });
                }
                if step > 0 && relax.is_none() {
                    return Err(RequestError::CursorStep {
                        step,
                        last,
                        reason: "a search that does not relax returns L0's hits only, which rank before it",
                    });
                }
            }
            let origin = self.cursor_origin();
            if cursor.origin != origin {
                return Err(RequestError::CursorView {
                    cursor_seq: cursor.origin.seq,
                    cursor_version: cursor.origin.version,
                    cursor_collection: cursor.origin.collection.clone(),
                    seq: origin.seq,
                    version: origin.version,
                    collection: origin.collection,
                });
            }
            // After the origin: a cursor of another collection is reported as that, though its keys name other ids.
            request.sort.check_keys(&cursor.sort)?;
            // A token is not authenticated (SPEC §7.4): one forged with the right origin may still name a segment the
            // view does not have.
            if let Located::Segment { index, .. } = cursor.location
                && index >= self.segments().len()
            {
                return Err(RequestError::Cursor {
                    reason: "its segment is not one of the view's",
                });
            }
            if cursor.proximity != proximity {
                return Err(RequestError::CursorProximity {
                    cursor: cursor.proximity,
                    plan: proximity,
                });
            }
            if cursor.relax != relax {
                return Err(RequestError::CursorRelax {
                    cursor: cursor.relax,
                    search: relax,
                });
            }
            // Last: a cursor of another view, sort or setting is reported as that, though its request differs too.
            if cursor.request != fingerprint {
                return Err(RequestError::CursorRequest {
                    cursor: cursor.request.is_some(),
                    search: fingerprint.is_some(),
                });
            }
        }
        if request.facets.len() > MAX_FACETS {
            return Err(RequestError::TooManyFacets {
                count: request.facets.len(),
                max: MAX_FACETS,
            });
        }
        Ok(window)
    }

    /// The best `part.window` hits of `plan` over every view by `part.sort`, after `part.after` when given, with
    /// each view's matches counted for `part.facets` and, when `part.explain`, what its `bool`s selected.
    pub(super) fn collect(
        &self,
        plan: &SearchPlan,
        part: &Part<'_>,
        exec: &Execution,
    ) -> Result<Collected, RequestError> {
        let search = Search {
            plan,
            part: *part,
            exec,
        };
        // Read once before any view: a search with no view to run stops too.
        exec.interrupt()?;
        let segments: Vec<_> = self.segments().collect();
        // A plan made while its sources were being read from (its own lookups missed the block cache, or the
        // searches before it did) is about to read its lists from them too, a view at a time: ask for every view's
        // first blocks before the first view runs (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended). Hints: they
        // read nothing, fail nothing, and the views run as they would have. The pass is one stretch between two
        // looks at the deadline: system calls that do not wait, a few per term and segment.
        let (read_ahead, planned_miss) = plan.take_read_ahead();
        if read_ahead {
            for segment in segments.iter().filter_map(SearchView::as_segment) {
                plan.advise(segment);
            }
        }
        let run = self.with_documents(&segments);
        let thresholds = Thresholds::new(segments.len().saturating_add(1), &run, part.window);
        let found = exec.run(&run, plan.estimated_work(), |index| {
            let mut watch = thresholds.watch(exec, index);
            // This view's own misses: a view runs on one thread, and other threads' misses are not counted there.
            let misses = thread_source_reads();
            let searched = match segments.get(index) {
                Some(view) => search.view(view, index, &mut watch, |docid| Located::Segment {
                    index,
                    docid,
                }),
                None => search.view(self.memtable(), usize::MAX, &mut watch, Located::Memtable),
            };
            searched.map(|searched| (searched, thread_source_reads() != misses))
        });
        // In view order: every hit of a view is placed after the earlier views' on a full tie.
        let mut ranked = Vec::new();
        let mut facets: Vec<FacetCounter> =
            part.facets.iter().copied().map(FacetCounter::new).collect();
        let mut kept = Vec::new();
        let mut missed = false;
        for (
            Searched {
                hits,
                facets: counted,
                kept: selections,
            },
            view_missed,
        ) in found?
        {
            missed |= view_missed;
            ranked = merge(part.sort, ranked, hits, part.window)?;
            for (facet, counted) in facets.iter_mut().zip(counted) {
                facet.merge(counted);
            }
            kept.push(selections);
        }
        if planned_miss || missed {
            // The next plan of this snapshot asks before its first read.
            self.collection().statistics().note_missed();
        }
        Ok(Collected {
            ranked,
            facets,
            kept,
            read_ahead: read_ahead || missed,
        })
    }

    /// The hits of `page` with their documents read and projected, each with its explanation in `explanations`
    /// (none when it is shorter). `read_ahead`: the search that found the page read blocks from the disk
    /// ([`Collected::read_ahead`]), so the page's ids are asked for before the first is read. `room` is what is left
    /// for the page's documents.
    pub(super) fn page_hits(
        &self,
        segments: &[SegmentView<'_>],
        page: Vec<Ranked>,
        explanations: Vec<Option<Explanation>>,
        sort: &Sort,
        projection: &Projection,
        (proximity, read_ahead, room): (bool, bool, &mut PageRoom),
    ) -> Result<Vec<SearchHit>, RequestError> {
        let mut explanations = explanations.into_iter();
        let sort_keys: Arc<[SortKey]> = sort.keys().collect();
        let origin = self.cursor_origin();
        let mut hits = Vec::with_capacity(page.len());
        // The page's own misses: its documents are read on this thread.
        let misses = thread_source_reads();
        if read_ahead && matches!(projection, Projection::None) {
            advise_ids(segments, &page);
        }
        for hit in page {
            // `none` reads the id and the blob reference alone (`SearchView::identity`): a segment then never
            // decodes the hit's `DocStore` row, the largest cost of the harness's `term` and `and` rows
            // (ROADMAP 15.2.20, `docs/perf/2026-11-30-root-profile.md`). The other projections read the row.
            let identity_only = matches!(projection, Projection::None);
            let mut document = match (hit.location, identity_only) {
                (Located::Segment { index, docid }, true) => {
                    segment_view(segments, index)?.identity(docid)?
                }
                (Located::Segment { index, docid }, false) => {
                    segment_view(segments, index)?.document(docid)?
                }
                (Located::Memtable(docid), true) => self.memtable().identity(docid)?,
                (Located::Memtable(docid), false) => self.memtable().document(docid)?,
            };
            projection.apply(&mut document);
            room.take(&document)?;
            hits.push(SearchHit {
                location: hit.location,
                score: hit.score,
                sort: hit.values,
                document,
                explanation: explanations.next().flatten(),
                origin: origin.clone(),
                relaxed: None,
                proximity,
                relax: None,
                sort_keys: Arc::clone(&sort_keys),
                request: None,
            });
        }
        if thread_source_reads() != misses {
            // The next plan of this snapshot asks before its first read.
            self.collection().statistics().note_missed();
        }
        Ok(hits)
    }

    /// The explanation of each hit of `page`, in page order (SPEC §7.7): one pass per view holding hits, in view
    /// order, each stoppable before it starts and while it reads (SPEC §7.3).
    pub(super) fn explain_page(
        &self,
        plan: &SearchPlan,
        segments: &[SegmentView<'_>],
        page: &[Ranked],
        kept: Vec<(usize, Selections)>,
        exec: &Execution,
    ) -> Result<Vec<Option<Explanation>>, RequestError> {
        // (view order, docid, page index), so each view's hits are together and in docid order.
        let mut by_view: Vec<(usize, u32, usize)> = page
            .iter()
            .enumerate()
            .map(|(i, hit)| {
                let (view, docid) = order(hit.location);
                (view, docid, i)
            })
            .collect();
        by_view.sort_unstable();
        // Index selections by view rank once. A linear search of `kept` per group is quadratic in the
        // views a page spans. The memtable's rank is `usize::MAX` ([`order`]); it sits after the segments.
        // A view with no hit on the page has nothing to explain, so its bitmaps are dropped here.
        let segments_len = segments.len();
        let slots = segments_len.saturating_add(1);
        let mut on_page = vec![false; slots];
        for &(view, ..) in &by_view {
            if let Some(slot) = selection_slot(view, segments_len)
                && let Some(flag) = on_page.get_mut(slot)
            {
                *flag = true;
            }
        }
        let mut by_rank = Vec::with_capacity(slots);
        by_rank.resize_with(slots, || None);
        for (rank, selections) in kept {
            let Some(slot) = selection_slot(rank, segments_len) else {
                continue;
            };
            if on_page.get(slot).copied() != Some(true) {
                continue;
            }
            if let Some(entry @ None) = by_rank.get_mut(slot) {
                *entry = Some(selections);
            }
        }
        let mut out = vec![None; page.len()];
        for group in by_view.chunk_by(|a, b| a.0 == b.0) {
            exec.interrupt()?;
            let docids: Vec<u32> = group.iter().map(|&(_, docid, _)| docid).collect();
            let Some(rank) = group.first().map(|&(view, ..)| view) else {
                continue;
            };
            // What the view's matcher selected; every view holding a hit ran one.
            let empty = Selections::default();
            let selections = selection_slot(rank, segments_len)
                .and_then(|slot| by_rank.get(slot).and_then(Option::as_ref))
                .unwrap_or(&empty);
            let steps = Steps::new(exec);
            let explained = if rank == usize::MAX {
                let view = Interruptible::new(self.memtable(), &steps);
                plan.explain_kept(&view, &docids, selections)?
            } else {
                let view = Interruptible::new(segment_view(segments, rank)?, &steps);
                plan.explain_kept(&view, &docids, selections)?
            };
            for (&(.., i), explanation) in group.iter().zip(explained) {
                // Every hit matched the plan in its view, so it has one.
                debug_assert!(explanation.is_some(), "a hit the plan does not explain");
                if let Some(slot) = out.get_mut(i) {
                    *slot = explanation;
                }
            }
        }
        Ok(out)
    }

    fn cursor_origin(&self) -> CursorOrigin {
        CursorOrigin {
            seq: self.snapshot_seq(),
            version: self.memtable().version(),
            collection: self.collection_name().to_owned(),
        }
    }
}

/// What a search found in one view.
struct Searched {
    /// Its best hits.
    hits: Vec<Ranked>,
    /// Its matches counted, per facet asked.
    facets: Vec<FacetCounter>,
    /// Its rank in collection order ([`order`]), and what its `bool`s selected when the page is explained.
    kept: (usize, Selections),
}

/// What one plan of a search collects: a sort, a cursor, facets, whether the page is explained, and how many hits.
#[derive(Debug, Clone, Copy)]
pub(super) struct Part<'r> {
    pub(super) sort: &'r Sort,
    pub(super) after: Option<&'r Cursor>,
    pub(super) facets: &'r [FacetRequest],
    pub(super) explain: bool,
    pub(super) window: usize,
}

/// What [`CollectionViews::collect`] found: the best hits, the facets counted, and each view's selections.
pub(super) struct Collected {
    pub(super) ranked: Vec<Ranked>,
    pub(super) facets: Vec<FacetCounter>,
    pub(super) kept: Vec<(usize, Selections)>,
    /// Whether the search read a block the block cache did not hold, at planning or in its views: its page then
    /// asks for its documents' blocks ahead (ROADMAP 15.2.49).
    pub(super) read_ahead: bool,
}

/// Asks for the `IdList` blocks of the hits of `page` before [`CollectionViews::page_hits`] reads the first id (SPEC
/// §10.6, ROADMAP 15.2.49, ADR-0073 amended): the blocks holding every hit's record ends, in every segment, then,
/// those read, the blocks holding the ids. Hints: a hit of a segment the views do not have, and an end that cannot
/// be read, are left to the page's read, which reports them as it would have.
fn advise_ids(segments: &[SegmentView<'_>], page: &[Ranked]) {
    let mut by_segment: Vec<(&Segment, Vec<u32>)> = Vec::new();
    for hit in page {
        let Located::Segment { index, docid } = hit.location else {
            continue;
        };
        let Some(segment) = segments.get(index).and_then(SearchView::as_segment) else {
            continue;
        };
        match by_segment
            .iter_mut()
            .find(|(s, _)| core::ptr::eq(*s, segment))
        {
            Some((_, docids)) => docids.push(docid),
            None => by_segment.push((segment, vec![docid])),
        }
    }
    for (segment, docids) in &by_segment {
        segment.advise_id_ends(docids);
    }
    for (segment, docids) in &by_segment {
        segment.advise_ids(docids);
    }
}

/// A search's part, run over one view at a time.
struct Search<'r> {
    plan: &'r SearchPlan,
    part: Part<'r>,
    exec: &'r Execution,
}

impl Search<'_> {
    /// The best `part.window` hits of `view`, at `rank` in collection order ([`order`]), and its matches counted for each
    /// facet, and what its `bool`s selected when the page is explained.
    fn view<V: SearchView>(
        &self,
        view: &V,
        rank: usize,
        watch: &mut ViewWatch<'_>,
        location: impl Fn(u32) -> Located,
    ) -> Result<Searched, RequestError> {
        let sort = self.part.sort;
        let steps = Steps::new(self.exec);
        let view = &Interruptible::new(view, &steps);
        let counting = !self.part.facets.is_empty();
        // A facet counts every match, and only a sort led by the score has bounds to prune by (SPEC §7.4): with
        // further keys, strictly below the worst kept hit (ROADMAP 7.4.11).
        let prune = sort.is_score_led() && !counting;
        let pruning = if prune {
            self.exec.pruning
        } else {
            Pruning::Exhaustive
        };
        // An explained page takes its filters' selections from these rather than selecting again (SPEC §7.7).
        let kept = Selections::default();
        let mut matcher = if self.part.explain {
            self.plan.matcher_keeping(view, pruning, &kept)?
        } else {
            self.plan.matcher_with(view, pruning)?
        };
        let after = self
            .part
            .after
            .map(|c| (c.values.as_slice(), ties(rank, c.location)));
        // Each match counted for the facets as the walk meets it, a run at a time (ROADMAP 15.2.41, 15.2.42).
        let mut facets = FacetWalk::new(view, self.part.facets);
        let mut seen = |docid| {
            if counting {
                facets.push(docid);
            }
        };
        let hits: Vec<Ranked> = if sort.is_score() {
            let cursor = after.and_then(|(values, ties)| match values.first() {
                Some(SortValue::Score(s)) => Some((s + 0.0, ties)),
                _ => None,
            });
            let keep = |docid, score: f64| {
                seen(docid);
                // A score ranks after the cursor below its score, or tied and placed after it.
                cursor.is_none_or(|(c, ties)| match (score + 0.0).total_cmp(&c) {
                    core::cmp::Ordering::Less => true,
                    core::cmp::Ordering::Equal => ties.admit(docid),
                    core::cmp::Ordering::Greater => false,
                })
            };
            // The block path (ROADMAP 15.2.19) only when nothing but the score decides: no explain (SPEC §7.7).
            collect_where(
                &mut matcher,
                self.part.window,
                prune,
                prune && !self.part.explain,
                keep,
                watch,
            )?
            .into_iter()
            .map(|h| Ranked {
                location: location(h.docid),
                score: h.score,
                values: vec![SortValue::Score(h.score)],
            })
            .collect()
        } else {
            // Without a facet, no match must be seen: a column sort may skip those that cannot rank (ROADMAP 7.5.6).
            let seen = counting.then_some(seen);
            top_sorted(
                sort,
                view,
                &mut matcher,
                self.part.window,
                after,
                seen,
                watch,
            )?
            .into_iter()
            .map(|h| Ranked {
                location: location(h.docid),
                score: h.score,
                values: h.values,
            })
            .collect()
        };
        // A view without a hit has none on the page to explain.
        let kept = if hits.is_empty() {
            Selections::default()
        } else {
            kept
        };
        let facets = if counting {
            watch.check()?;
            facets.finish()?
        } else {
            Vec::new()
        };
        Ok(Searched {
            hits,
            facets,
            kept: (rank, kept),
        })
    }
}

/// The segment view at `index`. A hit that names another index is an error, not a skipped hit: skipping it would
/// return a short page.
fn segment_view<'a>(
    segments: &'a [SegmentView<'a>],
    index: usize,
) -> Result<&'a SegmentView<'a>, RequestError> {
    segments.get(index).ok_or(RequestError::HitSegment {
        index,
        segments: segments.len(),
    })
}

/// Where the selections of the view at `rank` sit: its segment index, or `segments` for the memtable
/// (`usize::MAX` in [`order`]). A rank that is neither is not a view of this search.
fn selection_slot(rank: usize, segments: usize) -> Option<usize> {
    if rank == usize::MAX {
        Some(segments)
    } else if rank < segments {
        Some(rank)
    } else {
        None
    }
}

/// Collection order of a location (SPEC §7.3): segment order with the memtable last, then docid.
fn order(location: Located) -> (usize, u32) {
    match location {
        Located::Segment { index, docid } => (index, docid),
        Located::Memtable(docid) => (usize::MAX, docid),
    }
}

/// Which matches of the view at `rank` (its [`order`]: a segment's index, the memtable `usize::MAX`) tied with a
/// cursor at `cursor` rank after it.
fn ties(rank: usize, cursor: Located) -> Ties {
    let (at, docid) = order(cursor);
    match rank.cmp(&at) {
        core::cmp::Ordering::Greater => Ties::All,
        core::cmp::Ordering::Less => Ties::None,
        core::cmp::Ordering::Equal => Ties::Above(docid),
    }
}

/// The first `window` of `a` and `b`, both sorted, by `sort` then location ([`order`]).
fn merge(
    sort: &Sort,
    a: Vec<Ranked>,
    b: Vec<Ranked>,
    window: usize,
) -> Result<Vec<Ranked>, RequestError> {
    let mut out = Vec::with_capacity(a.len().saturating_add(b.len()).min(window));
    let (mut a, mut b) = (a.into_iter().peekable(), b.into_iter().peekable());
    while out.len() < window {
        let take_a = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) => {
                sort.compare(&x.values, &y.values)?
                    .then_with(|| order(x.location).cmp(&order(y.location)))
                    != core::cmp::Ordering::Greater
            }
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        out.extend(if take_a { a.next() } else { b.next() });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::segment_view;
    use crate::search::RequestError;
    use crate::view::SegmentView;

    #[test]
    fn a_hit_whose_segment_index_has_no_view_is_an_error() {
        let segments: &[SegmentView<'_>] = &[];
        let err = segment_view(segments, 4).unwrap_err();
        assert!(matches!(
            err,
            RequestError::HitSegment {
                index: 4,
                segments: 0
            }
        ));
    }
}
