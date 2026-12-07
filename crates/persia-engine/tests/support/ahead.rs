//! Shared by the read-ahead tests (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended): a container file that records
//! every read and every hint a database makes and fails chosen reads, and where a collection's segments, their
//! sections and their stored blocks are in that file.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::missing_panics_doc
)]

use std::collections::BTreeMap;
use std::io;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use persia_engine::db::{
    Database, DatabaseOptions, Execution, Located, ManualClock, SearchPool, SearchRequest,
    SegmentIds, Snapshot, Threads,
};
use persia_engine::document::{Document, Value};
use persia_engine::manifest::Location;
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::query::{Query, TermQuery};
use persia_engine::schema::{
    CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::search::{
    Order, Projection, Pruning, RequestError, SearchPlan, Sort, SortKey, SortValue,
};
use persia_engine::segment::{BlockCache, SectionInfo, SectionKind, WriteOptions};
use persia_engine::wal::Durability;
use persia_format::block::BlockReader;
use persia_format::checksum::crc32c;
use persia_format::frame::FRAME_HEADER_LEN;
use persia_format::{BlobId, BlobRef};
use persia_storage::container::ContainerFile;
use persia_storage::container::sim::SimFile;

/// What a database did to its file: a positioned read that succeeded, or a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Read(Range<u64>),
    Advise(Range<u64>),
}

#[derive(Debug, Default)]
struct State {
    log: Mutex<Vec<Event>>,
    /// Every read that touches a byte of one of these ranges fails with an I/O error.
    failing: Mutex<Vec<Range<u64>>>,
    failed: AtomicU64,
}

/// A [`SimFile`] that records, in order, every read that succeeded and every hint, and fails the reads of a chosen
/// range while it is armed. Its clones and second handles share the record and the fault. A hint is recorded and
/// passed on to the simulated file (which reads nothing ahead), so `SimFile::take_advised` sees it too.
#[derive(Debug, Clone)]
pub struct Probe {
    inner: SimFile,
    state: Arc<State>,
}

impl Probe {
    pub fn new(inner: SimFile) -> Self {
        Self {
            inner,
            state: Arc::default(),
        }
    }

    /// The events since the last call, in order.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.state.log.lock().unwrap())
    }

    /// Fails every read touching one of `ranges` from now on (none: no read fails).
    pub fn fail(&self, ranges: &[Range<u64>]) {
        *self.state.failing.lock().unwrap() = ranges.to_vec();
    }

    /// How many reads failed so far.
    pub fn failed(&self) -> u64 {
        self.state.failed.load(Ordering::Relaxed)
    }
}

impl ContainerFile for Probe {
    fn try_clone_handle(&self) -> io::Result<Self> {
        Ok(self.clone())
    }

    fn file_len(&self) -> io::Result<u64> {
        self.inner.file_len()
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let range = offset..offset + buf.len() as u64;
        let fails = self
            .state
            .failing
            .lock()
            .unwrap()
            .iter()
            .any(|f| f.start < range.end && range.start < f.end);
        if fails {
            self.state.failed.fetch_add(1, Ordering::Relaxed);
            return Err(io::Error::other("an injected read failure"));
        }
        self.inner.read_exact_at(buf, offset)?;
        self.state.log.lock().unwrap().push(Event::Read(range));
        Ok(())
    }

    fn advise_willneed(&self, offset: u64, len: u64) {
        self.state
            .log
            .lock()
            .unwrap()
            .push(Event::Advise(offset..offset.saturating_add(len)));
        self.inner.advise_willneed(offset, len);
    }

    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        self.inner.write_all_at(buf, offset)
    }

    fn sync_data(&self) -> io::Result<()> {
        self.inner.sync_data()
    }

    fn sync_all(&self) -> io::Result<()> {
        self.inner.sync_all()
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.inner.set_len(len)
    }

    fn try_lock(&self) -> io::Result<bool> {
        self.inner.try_lock()
    }
}

/// The ranges `events` read, and those they asked for, each in order.
pub fn split(events: &[Event]) -> (Vec<Range<u64>>, Vec<Range<u64>>) {
    let mut reads = Vec::new();
    let mut hints = Vec::new();
    for e in events {
        match e {
            Event::Read(r) => reads.push(r.clone()),
            Event::Advise(r) => hints.push(r.clone()),
        }
    }
    (reads, hints)
}

/// One segment of a collection in its container file.
#[derive(Debug, Clone)]
pub struct SegmentLayout {
    /// Where the segment's bytes (its frame's payload) are in the file.
    pub payload: Range<u64>,
    /// Its section table, offsets relative to `payload.start`.
    pub sections: Vec<SectionInfo>,
}

/// Where the segments of one collection are in the container file, in the collection's segment order.
#[derive(Debug, Clone)]
pub struct Layout(pub Vec<SegmentLayout>);

impl Layout {
    /// The layout of `collection` in `snapshot`: every segment's frame as the manifest locates it.
    pub fn of(snapshot: &Snapshot, collection: &str) -> Self {
        let entries = snapshot
            .manifest()
            .collection(collection)
            .unwrap()
            .segments();
        let segments = snapshot.collection(collection).unwrap().segments();
        assert_eq!(entries.len(), segments.len());
        Self(
            entries
                .iter()
                .zip(segments)
                .map(|(entry, segment)| {
                    let Location::Frame { offset, .. } = entry.location else {
                        panic!("a local segment is a frame");
                    };
                    let start = offset + FRAME_HEADER_LEN as u64;
                    SegmentLayout {
                        payload: start..start + entry.size,
                        sections: segment.sections().unwrap(),
                    }
                })
                .collect(),
        )
    }

    /// The section `(kind, field)` of segment `segment`, where it is in the file; `None` if the segment lacks it.
    pub fn find(&self, segment: usize, kind: SectionKind, field: u32) -> Option<Range<u64>> {
        let s = &self.0[segment];
        s.sections
            .iter()
            .find(|i| i.kind == kind && i.field == field)
            .map(|i| s.payload.start + i.offset..s.payload.start + i.offset + i.len)
    }

    /// [`Self::find`] of a section the segment has.
    pub fn section(&self, segment: usize, kind: SectionKind, field: u32) -> Range<u64> {
        self.find(segment, kind, field)
            .unwrap_or_else(|| panic!("segment {segment} has no {kind:?} of field {field}"))
    }

    /// The segment and the section the file range `range` lies in: `None` when it is in no section of the
    /// collection's segments (the footer, padding, another frame).
    pub fn locate(&self, range: &Range<u64>) -> Option<(usize, SectionKind, u32)> {
        self.0.iter().enumerate().find_map(|(i, s)| {
            s.sections
                .iter()
                .find(|info| {
                    let start = s.payload.start + info.offset;
                    start <= range.start && range.end <= start + info.len
                })
                .map(|info| (i, info.kind, info.field))
        })
    }

    /// The segment whose bytes hold the file offset `offset`.
    pub fn segment_of(&self, offset: u64) -> Option<usize> {
        self.0.iter().position(|s| s.payload.contains(&offset))
    }

    /// Where stored block `index` of the block-framed section `(kind, field)` of segment `segment` is in the file
    /// whose bytes are `bytes` (SPEC §5.2), header included.
    pub fn block(
        &self,
        bytes: &[u8],
        segment: usize,
        (kind, field): (SectionKind, u32),
        index: u32,
    ) -> Range<u64> {
        let section = self.section(segment, kind, field);
        let reader = BlockReader::open(&bytes[section.start as usize..section.end as usize], 0)
            .unwrap_or_else(|e| panic!("{kind:?} of segment {segment}: {e}"));
        let block = reader
            .block_range(index)
            .unwrap_or_else(|e| panic!("{kind:?} block {index} of segment {segment}: {e}"));
        section.start + block.start..section.start + block.end
    }

    /// [`Self::block`] for the block that holds stream position `position` of the section.
    pub fn block_at(
        &self,
        bytes: &[u8],
        segment: usize,
        (kind, field): (SectionKind, u32),
        position: u64,
    ) -> Range<u64> {
        let info = self.0[segment]
            .sections
            .iter()
            .find(|i| i.kind == kind && i.field == field)
            .unwrap();
        let size = u64::from(info.stream.unwrap().block_size);
        self.block(
            bytes,
            segment,
            (kind, field),
            u32::try_from(position / size).unwrap(),
        )
    }
}

/// A new simulated file with the bytes of `file`: damage to one leaves the other as it was.
pub fn copy_of(file: &SimFile) -> SimFile {
    let copy = SimFile::new();
    copy.write_all_at(&file.bytes(), 0).unwrap();
    copy.sync_data().unwrap();
    copy
}

/// Flips one bit of the byte in the middle of `range` of `file`: inside the payload of a stored block longer than 32
/// bytes, so the block fails its CRC (SPEC §5.2).
pub fn flip(file: &SimFile, range: &Range<u64>) {
    let at = range.start + (range.end - range.start) / 2;
    let mut byte = [0_u8];
    file.read_exact_at(&mut byte, at).unwrap();
    byte[0] ^= 0x10;
    file.write_all_at(&byte, at).unwrap();
    file.sync_data().unwrap();
}

/// Damages the FST in the raw section at `section` of `file` behind a valid section CRC: its version set to 99 (SPEC
/// §5.3 names version 3), the CRC recomputed. The segment opens; the FST's first use is a corruption (ADR-0072).
pub fn damage_fst(file: &SimFile, section: &Range<u64>) {
    let mut bytes = vec![0_u8; (section.end - section.start) as usize];
    file.read_exact_at(&mut bytes, section.start).unwrap();
    let end = bytes.len() - 4;
    bytes[..8].copy_from_slice(&99_u64.to_le_bytes());
    let crc = crc32c(&bytes[..end]);
    bytes[end..].copy_from_slice(&crc.to_le_bytes());
    file.write_all_at(&bytes, section.start).unwrap();
    file.sync_data().unwrap();
}

// ---- The collection ----

/// The schema of collection `a`.
pub fn schema() -> CollectionSchema {
    schema_named("a")
}

/// The schema of the collections here, under `name`: the same fields with the same ids.
pub fn schema_named(name: &str) -> CollectionSchema {
    let mut text = TextOptions::default();
    text.positions = true;
    SchemaBuilder::new(name)
        .field("title", FieldKind::Text(text.clone()))
        .field("body", FieldKind::Text(text))
        .field(
            "tag",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field("n", FieldKind::I64 { stored: true })
        .build()
        .unwrap()
}

#[derive(Debug, Clone, Copy)]
pub struct Fields {
    pub title: FieldId,
    pub body: FieldId,
    pub tag: FieldId,
    pub n: FieldId,
}

pub fn fields() -> Fields {
    let s = schema();
    let id = |name: &str| s.field(name).unwrap().id();
    Fields {
        title: id("title"),
        body: id("body"),
        tag: id("tag"),
        n: id("n"),
    }
}

/// No merge, so every commit stays a segment; segments in blocks of `block_size`; `cache`: the capacity of the
/// database's block cache (`None`: the default one).
pub fn options(block_size: u32, cache: Option<u64>) -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)) as _,
        segment_ids: SegmentIds::seeded(7),
        write_options: WriteOptions {
            block_size,
            ..WriteOptions::default()
        },
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: 100,
                ..MergePolicy::default()
            },
            threads: 0,
        },
        block_cache: cache.map(|c| Arc::new(BlockCache::new(c))),
        ..DatabaseOptions::default()
    }
}

pub fn pool() -> SearchPool {
    static POOL: OnceLock<SearchPool> = OnceLock::new();
    POOL.get_or_init(|| SearchPool::new(NonZeroUsize::new(3).unwrap()).unwrap())
        .clone()
}

pub fn exec(threads: Threads) -> Execution {
    Execution::new(Pruning::default())
        .threads(threads)
        // The relaxation budget never passes: no search reads the wall clock.
        .budget_clock(Arc::new(ManualClock::new(0)))
}

pub fn current() -> Execution {
    exec(Threads::Current)
}

/// Everything a hit states but the snapshot it came from (a reopened database numbers its memtable views anew).
#[derive(Debug, Clone, PartialEq)]
pub struct HitKey {
    pub id: String,
    pub score: u64,
    pub sort: Vec<SortValue>,
    pub location: Located,
    pub document: Document,
    pub explanation: String,
}

pub fn hit_key(h: &persia_engine::db::SearchHit) -> HitKey {
    HitKey {
        id: h.document.id().to_owned(),
        score: h.score.to_bits(),
        sort: h.sort.clone(),
        location: h.location,
        document: h.document.clone(),
        explanation: format!("{:?}", h.explanation),
    }
}

/// An error as it prints: what the errors of two runs are compared by (the request errors have no `PartialEq`).
pub fn debug<E: std::fmt::Debug>(e: E) -> String {
    format!("{e:?}")
}

// ---- Fixed databases ----

/// Document `i` of `docs` in segment `s` of `segments`, with id `s<s>-<i>`: `body` is `common w<i % 150> u<i>` (so
/// `common` has skip entries from 128 documents and `common w<n>` is a phrase), `title` is `head t<i % 7>`, `tag`
/// one of five, `n` scatters the documents (a sort by it interleaves the segments and spreads a page over the
/// `IdList` blocks). The field ids are those of any collection of [`schema_named`].
pub fn document(s: usize, i: usize, segments: usize, docs: usize) -> Document {
    let f = fields();
    Document::new(format!("s{s}-{i:04}"))
        .with(f.title, Value::String(format!("head t{}", i % 7)))
        .with(f.body, Value::String(format!("common w{} u{i}", i % 150)))
        .with(f.tag, Value::String(format!("t{}", i % 5)))
        .with(
            f.n,
            Value::I64(i64::try_from((i * 37) % docs * segments + s).unwrap()),
        )
}

/// `segments` segments of `docs` documents ([`document`]) committed to `collection`; with `blobs`, every document
/// carries a blob reference (so its segment has a `BlobRefs` section).
pub fn fill_into(
    db: &mut Database<impl ContainerFile + 'static>,
    collection: &str,
    (segments, docs): (usize, usize),
    blobs: bool,
) {
    for s in 0..segments {
        for i in 0..docs {
            let mut doc = document(s, i, segments, docs);
            if blobs {
                let seed = u8::try_from(i % 251).unwrap();
                let meta = BTreeMap::from([("filename".to_owned(), format!("f{i}.bin"))]);
                let blob = BlobRef::new(
                    BlobId::from_bytes([seed; 32]),
                    u64::from(seed) * 1000,
                    "application/pdf",
                    64 << 10,
                    meta,
                )
                .unwrap();
                doc.set_blob_ref(Some(blob));
            }
            db.put(collection, &doc, Durability::Buffered).unwrap();
        }
        db.commit().unwrap();
    }
}

/// [`fill_into`] collection `a`, without blob references.
pub fn fill(db: &mut Database<impl ContainerFile + 'static>, segments: usize, docs: usize) {
    fill_into(db, "a", (segments, docs), false);
}

/// [`fill`] on a new simulated file, in blocks of 512 bytes: the file, closed.
pub fn built(segments: usize, docs: usize) -> SimFile {
    let file = SimFile::new();
    let mut db = Database::create_on(file.clone(), [1; 16], options(512, None)).unwrap();
    db.create_collection(schema()).unwrap();
    fill(&mut db, segments, docs);
    drop(db);
    file
}

pub fn body_term(t: &str) -> Query {
    Query::Term(TermQuery {
        field: fields().body,
        term: t.into(),
    })
}

/// A page of ids alone, by `n`: its hits come from every segment in turn and from distant `IdList` blocks.
pub fn ids_by_n(limit: usize) -> SearchRequest {
    SearchRequest {
        sort: Sort::new(
            [SortKey::field(fields().n, Order::Asc), SortKey::score()],
            &schema(),
        )
        .unwrap(),
        limit,
        projection: Projection::None,
        ..SearchRequest::default()
    }
}

/// The hits of `plan` run with `request` on `snapshot`.
pub fn hits(
    snapshot: &Snapshot,
    plan: &SearchPlan,
    request: &SearchRequest,
    exec: &Execution,
) -> Result<Vec<HitKey>, RequestError> {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    Ok(c.views(&memtable)
        .unwrap()
        .search_with(plan, request, exec)?
        .hits
        .iter()
        .map(hit_key)
        .collect())
}

pub fn plan(snapshot: &Snapshot, query: &Query) -> SearchPlan {
    let c = snapshot.collection("a").unwrap();
    let memtable = c.memtable();
    SearchPlan::new(query, c.schema(), &c.search_statistics(&memtable)).unwrap()
}

/// Plans `query` and runs it with `request` on `snapshot`.
pub fn search(snapshot: &Snapshot, query: &Query, request: &SearchRequest) -> Vec<HitKey> {
    hits(snapshot, &plan(snapshot, query), request, &current()).unwrap()
}

/// The sections the ranges `file` was asked for since the last call lie in, as `(segment, kind)`; every one must lie
/// in a section of a segment of `layout`.
pub fn asked_sections(file: &SimFile, layout: &Layout) -> Vec<(usize, SectionKind)> {
    file.take_advised()
        .into_iter()
        .map(|(offset, len)| {
            let (segment, kind, _) = layout
                .locate(&(offset..offset + len))
                .unwrap_or_else(|| panic!("{offset}+{len} is in no section"));
            (segment, kind)
        })
        .collect()
}

pub fn lists(asked: &[(usize, SectionKind)]) -> usize {
    asked
        .iter()
        .filter(|(_, kind)| {
            matches!(
                kind,
                SectionKind::Skip | SectionKind::Postings | SectionKind::Freqs | SectionKind::Norms
            )
        })
        .count()
}

pub fn id_blocks(asked: &[(usize, SectionKind)]) -> usize {
    asked
        .iter()
        .filter(|(_, kind)| *kind == SectionKind::IdList)
        .count()
}
