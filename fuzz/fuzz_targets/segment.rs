//! Fuzz the segment reader (ROADMAP 5.3; SPEC §5.1–§5.3.6, §16.1): no input makes `Segment::open` or any read of
//! an opened segment panic. Damage must come back as an `Err` (CLAUDE.md "Safety & errors").
//!
//! Raw bytes almost never get past the footer and section CRCs, so the input picks a mode by its first byte (mod 4):
//! - 0: the rest is opened as a segment, as it is;
//! - 1: the rest is a list of edits to the decoded streams of the block-framed sections of one fixed, valid
//!   segment (built once). Each edited section is re-framed (`Compression::None`, same block size), the sections are
//!   laid out again and the footer is rewritten with their offsets and lengths, its CRC and the locator. So every
//!   CRC holds and only the semantic checks of SPEC §5.3 stand between the edits and the reader's decoders;
//! - 2: edits to the raw sections (the TermDict and IdMap FSTs): their entries (keys, values, entries added,
//!   removed or swapped), rebuilt as a valid FST, or their payload bytes; the payload CRC is recomputed;
//! - 3: edits to the footer body (bytes, small deltas to `u64` fields, insertions, truncation) after the layout,
//!   with its CRC and length recomputed: the footer rules of SPEC §5.1 alone stand between them and the reader.
//!
//! Every input is also opened by ranges (`Segment::open_ranged`, ADR-0073) through an in-memory `SegmentRanges` whose
//! first read is 32 to 543 bytes, so footers and block tables longer than it take a second read: the ranged open must
//! accept every input the whole open accepts, and more only where the whole open rejected the zero padding between
//! sections (left to `verify` by ranged readers); a segment the ranged open accepts is read completely too.
//!
//! In every mode an opened segment is read completely: every term with its postings, frequencies and positions,
//! `advance` and `shallow_advance` to a few targets, norms, columns (directly, through cursors, and by FOR block
//! bounds, ROADMAP 7.4.13, 7.5.6), every document, id and blob reference, then `Segment::verify`; then it is merged
//! (ROADMAP 6.5.2) alone and with every other document deleted, and each merged segment written; then it is searched
//! (ROADMAP 7.4.10) with a few queries (some with filters over every column kind, ROADMAP 7.4.5, one with a rare
//! `must` that checks its filters per candidate, 7.4.13) under each pruning strategy, alone and with every other
//! document deleted. Half the inputs are read through a 4 KiB block cache, and positions are also read for every 7th
//! document only. Errors are ignored, except that a segment that verifies must merge into one that opens and
//! verifies, and give the same hits under every pruning strategy; otherwise the only failure is a panic (or a hang).
#![no_main]

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::{Arc, OnceLock};

use libfuzzer_sys::fuzz_target;
use persia_analysis::AnalyzerRegistry;
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeError, MergeSource, merge};
use persia_engine::query::{
    BoolQuery, BoostQuery, Filter, FilterValue, FuzzyQuery, PhraseQuery, PhraseTerm, PrefixQuery,
    Query, TermQuery,
};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::search::{Pruning, SearchPlan};
use persia_engine::segment::{
    BlockCache, Overlap, ReadError, SectionKind, Segment, SegmentBuilder, SegmentCorruption,
    SegmentMeta, SegmentRanges, SegmentWriter, TermIndex, WriteOptions,
};
use persia_engine::stats::SegmentStatistics;
use persia_engine::view::SegmentView;
use persia_format::block::{BlockReader, BlockWriter, Compression};
use persia_format::checksum::crc32c;
use persia_format::{BlobId, BlobRef, ByteSource, Corruption};

#[path = "support/chain.rs"]
mod chain;
use chain::chain;

/// One edit record of modes 1–3 (see the module docs): mode 1 reads section selector, stream offset (`u24` LE),
/// operation, byte; mode 2 section selector, entry index (`u16` LE), operation, two bytes; mode 3 ignores the first
/// byte and reads footer offset (`u16` LE), operation, byte.
const EDIT_LEN: usize = 6;
/// Edits applied per input at most, so an execution stays fast.
const MAX_EDITS: usize = 64;
/// Postings read per term at most: a corrupted `df` must not turn one execution into a long one.
const MAX_POSTINGS: usize = 4096;

const WORDS: &[&str] = &[
    "alpha",
    "beta",
    "the",
    "running",
    "runs",
    "Ünïcode",
    "x",
    "of",
    "Gamma",
];
const TAGS: &[&str] = &["red", "green", "", "blue", "Red"];

fn schema() -> CollectionSchema {
    SchemaBuilder::new("fuzz")
        .field(
            "title",
            FieldKind::Text(TextOptions::default().positions(true)),
        )
        .field(
            "body",
            FieldKind::Text(
                TextOptions::default()
                    .analyzer(AnalyzerRef::builtin("en").expect("builtin analyzer"))
                    .stored(false),
            ),
        )
        .field(
            "tag",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field("price", FieldKind::F64 { stored: true })
        .field("qty", FieldKind::I64 { stored: false })
        .field("at", FieldKind::Datetime { stored: true })
        .field("flag", FieldKind::Bool { stored: true })
        .field("raw", FieldKind::Stored)
        .build()
        .expect("valid schema")
}

fn id(schema: &CollectionSchema, name: &str) -> FieldId {
    schema.field(name).expect("field exists").id()
}

/// 160 documents: `body` terms reach >128 docids (several postings blocks, so `Skip` entries), every field kind
/// has values and gaps, and some documents carry a blob reference.
fn documents(schema: &CollectionSchema) -> Vec<Document> {
    (0..160_u32)
        .map(|i| {
            let w = |k: u32| WORDS[((i + k) as usize) % WORDS.len()];
            let mut d = Document::new(format!("doc-{:03}", (i * 7) % 160));
            if i % 3 != 2 {
                let title = if i % 5 == 0 {
                    Value::Strings(vec![format!("{} {}", w(0), w(1)), w(2).to_owned()])
                } else {
                    Value::String(format!("the {} {} the", w(0), w(3)))
                };
                d.insert(id(schema, "title"), title);
            }
            d.insert(
                id(schema, "body"),
                Value::String(format!("running runs {}", WORDS[(i % 4) as usize])),
            );
            if i % 4 != 0 {
                d.insert(
                    id(schema, "tag"),
                    Value::Strings(vec![TAGS[(i % 5) as usize].to_owned(), "red".to_owned()]),
                );
            }
            if i % 2 == 0 {
                d.insert(id(schema, "price"), Value::F64(f64::from(i) * 1.5 - 100.0));
            }
            d.insert(id(schema, "qty"), Value::I64(i64::from(i) - 150));
            if i % 7 != 0 {
                d.insert(
                    id(schema, "at"),
                    Value::Datetime(1_600_000_000_000_000 + i64::from(i) * 1_000_000),
                );
            }
            if i % 3 == 0 {
                d.insert(id(schema, "flag"), Value::Bool(i % 2 == 0));
            }
            d.insert(
                id(schema, "raw"),
                Value::Json(serde_json::json!({ "i": i, "s": "x" })),
            );
            if i % 50 == 1 {
                let b = u8::try_from(i % 256).expect("fits");
                let meta = BTreeMap::from([("origin".to_owned(), format!("scan-{i}"))]);
                let blob = BlobRef::new(
                    BlobId::from_bytes([b; 32]),
                    1000 + u64::from(b),
                    "application/pdf",
                    4 << 20,
                    meta,
                )
                .expect("valid blob ref");
                d.set_blob_ref(Some(blob));
            }
            d
        })
        .collect()
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}
fn le_u64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}
fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().expect("2 bytes"))
}

/// The `(key, value)` entries of an FST, in key order.
type Entries = Vec<(Vec<u8>, u64)>;

/// The fixed segment, split into its footer body (without CRC and locator) and its sections in table order
/// (SPEC §5.1). Only the harness's own, valid bytes are parsed here.
struct Fixed {
    schema: Arc<CollectionSchema>,
    body: Vec<u8>,
    sections: Vec<Vec<u8>>,
    /// Indices into `sections` of the block-framed ones, with their decoded stream and block size.
    framed: Vec<(usize, Vec<u8>, u32)>,
    /// Indices into `sections` of the raw ones (the FSTs), with their entries.
    raw: Vec<(usize, Entries)>,
}

impl Fixed {
    fn build() -> Self {
        let schema = schema();
        let registry = AnalyzerRegistry::builtin();
        let mut builder = SegmentBuilder::new(&schema, &registry).expect("builder");
        for d in documents(&schema) {
            builder.add(&d).expect("valid document");
        }
        let meta = SegmentMeta {
            segment_id: 7,
            created_at: 1_700_000_000_000_000,
            merge_generation: 1,
        };
        // Small blocks: streams span many blocks, so edits reach block boundaries.
        let options = WriteOptions {
            block_size: 512,
            ..WriteOptions::default()
        };
        let bytes = SegmentWriter::new(&builder, meta)
            .with_options(options)
            .finish()
            .expect("segment");
        assert!(Segment::open(ByteSource::new(bytes.clone().into()), &schema).is_ok());

        let n = bytes.len();
        let footer_len = le_u32(&bytes, n - 8) as usize;
        let body = bytes[n - 8 - footer_len..n - 12].to_vec();
        let mut sections = Vec::new();
        let mut framed = Vec::new();
        let mut raw = Vec::new();
        for i in 0..le_u32(&body, 84) as usize {
            let e = entry(&body, i);
            let kind = SectionKind::from_code(le_u16(&body, e)).expect("known kind");
            let off = usize::try_from(le_u64(&body, e + 8)).expect("offset");
            let len = usize::try_from(le_u64(&body, e + 16)).expect("length");
            let section = bytes[off..off + len].to_vec();
            if kind.is_block_framed() {
                let r = BlockReader::open(&section, 0).expect("valid section");
                let mut stream = Vec::new();
                r.read_range(0, r.len(), &mut stream).expect("readable");
                framed.push((i, stream, r.block_size()));
            } else {
                let payload = section[..section.len() - 4].to_vec();
                let map = fst::Map::new(payload).expect("valid FST");
                let mut entries = Vec::new();
                let mut s = fst::IntoStreamer::into_stream(&map);
                while let Some((k, v)) = fst::Streamer::next(&mut s) {
                    entries.push((k.to_vec(), v));
                }
                raw.push((i, entries));
            }
            sections.push(section);
        }
        Self {
            schema: Arc::new(schema),
            body,
            sections,
            framed,
            raw,
        }
    }

    /// The segment with its raw sections (TermDict and IdMap FSTs) edited, each payload CRC recomputed: as FST
    /// entries (key bytes, values, entries added or removed, rebuilt as a valid FST), or as payload bytes. `None` if
    /// no edit changed anything.
    fn edited_raw(&self, edits: &[u8]) -> Option<Vec<u8>> {
        let mut maps: BTreeMap<usize, BTreeMap<Vec<u8>, u64>> = BTreeMap::new();
        let mut bytes: BTreeMap<usize, Vec<(usize, u8)>> = BTreeMap::new();
        for e in edits.as_chunks::<EDIT_LEN>().0.iter().take(MAX_EDITS) {
            let which = usize::from(e[0]) % self.raw.len();
            let entries = maps
                .entry(which)
                .or_insert_with(|| self.raw[which].1.iter().cloned().collect());
            let index = usize::from(e[1]) | usize::from(e[2]) << 8;
            let value = e[5];
            let key = entries.keys().nth(index % entries.len().max(1)).cloned();
            match (e[3] % 6, key) {
                // A value: small (a near-valid ordinal or docid) or with high bits.
                (0, Some(k)) => {
                    entries.insert(k, u64::from(value) | u64::from(e[4]) << 32);
                }
                (1, Some(k)) => {
                    entries.remove(&k);
                }
                // A new key next to an existing one.
                (2, Some(mut k)) => {
                    k.push(value);
                    entries.insert(k, u64::from(e[4]));
                }
                (3, Some(k)) if !k.is_empty() => {
                    let v = entries.remove(&k).unwrap_or(0);
                    let mut k = k;
                    let at = usize::from(e[4]) % k.len();
                    k[at] = value;
                    entries.insert(k, v);
                }
                // Two keys swap values (an IdMap mapping two ids to each other's docids).
                (4, Some(k)) => {
                    let other = entries
                        .keys()
                        .nth(usize::from(e[4]) % entries.len())
                        .cloned();
                    if let Some(o) = other {
                        let (a, b) = (entries[&k], entries[&o]);
                        entries.insert(k, b);
                        entries.insert(o, a);
                    }
                }
                // A payload byte, on top of the rebuilt FST: the FST decoder sees damage behind a valid CRC.
                _ => bytes
                    .entry(which)
                    .or_default()
                    .push((index | usize::from(e[4]) << 16, value)),
            }
        }
        let mut sections = self.sections.clone();
        let mut changed = false;
        for (which, (index, original)) in self.raw.iter().enumerate() {
            let entries = maps.remove(&which);
            let patches = bytes.remove(&which).unwrap_or_default();
            let rebuilt = entries.as_ref().is_some_and(|m| {
                !m.iter()
                    .map(|(k, v)| (k.clone(), *v))
                    .eq(original.iter().cloned())
            });
            if !rebuilt && patches.is_empty() {
                continue;
            }
            let mut payload = match &entries {
                Some(m) if rebuilt => fst::Map::from_iter(m.iter().map(|(k, v)| (k.clone(), *v)))
                    .expect("sorted keys")
                    .into_fst()
                    .into_inner(),
                _ => sections[*index][..sections[*index].len() - 4].to_vec(),
            };
            for (at, value) in patches {
                if !payload.is_empty() {
                    let at = at % payload.len();
                    payload[at] ^= value.max(1);
                }
            }
            let crc = crc32c(&payload);
            payload.extend_from_slice(&crc.to_le_bytes());
            changed |= payload != sections[*index];
            sections[*index] = payload;
        }
        changed.then(|| self.layout(&sections, &[]))
    }

    /// The segment with `edits` applied (see the module docs); `None` if no edit changed anything.
    fn edited(&self, edits: &[u8]) -> Option<Vec<u8>> {
        let mut streams: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        for e in edits.as_chunks::<EDIT_LEN>().0.iter().take(MAX_EDITS) {
            let which = usize::from(e[0]) % self.framed.len();
            let stream = streams
                .entry(which)
                .or_insert_with(|| self.framed[which].1.clone());
            let offset = usize::from(e[1]) | usize::from(e[2]) << 8 | usize::from(e[3]) << 16;
            let at = offset % (stream.len() + 1);
            let value = e[5];
            match e[4] % 4 {
                0 if at < stream.len() => stream[at] = value,
                1 if at < stream.len() => stream[at] ^= value.max(1),
                2 => stream.truncate(at),
                _ => stream.insert(at, value),
            }
        }
        let mut sections = self.sections.clone();
        let mut changed = false;
        for (which, stream) in streams {
            let (index, original, block_size) = &self.framed[which];
            if stream == *original {
                continue;
            }
            changed = true;
            let mut w = BlockWriter::new(*block_size, Compression::None).expect("block size");
            w.write(&stream).expect("write");
            sections[*index] = w.finish().expect("finish");
        }
        changed.then(|| self.layout(&sections, &[]))
    }

    /// Lays `sections` out (8-aligned, zero padding), then the footer with their offsets and lengths, its CRC and
    /// the locator (SPEC §5.1). `footer_edits` (records of [`EDIT_LEN`] bytes: footer offset `u16` LE, operation,
    /// byte) then change the footer body, offsets and statistics included, before its CRC is computed: every footer
    /// rule of SPEC §5.1 stands alone between them and the reader.
    fn layout(&self, sections: &[Vec<u8>], footer_edits: &[u8]) -> Vec<u8> {
        let pad = |out: &mut Vec<u8>| out.resize(out.len().next_multiple_of(8), 0);
        let mut body = self.body.clone();
        let mut out = Vec::new();
        for (i, s) in sections.iter().enumerate() {
            pad(&mut out);
            let e = entry(&body, i);
            body[e + 8..e + 16].copy_from_slice(&(out.len() as u64).to_le_bytes());
            body[e + 16..e + 24].copy_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s);
        }
        for e in footer_edits
            .as_chunks::<EDIT_LEN>()
            .0
            .iter()
            .take(MAX_EDITS)
        {
            let at = (usize::from(e[1]) | usize::from(e[2]) << 8) % (body.len() + 1);
            let value = e[4];
            match e[3] % 5 {
                0 if at < body.len() => body[at] = value,
                1 if at < body.len() => body[at] ^= value.max(1),
                // A small signed delta at a u64 field: offsets, lengths and sums stay near-valid.
                2 if at + 8 <= body.len() => {
                    let v = u64::from_le_bytes(body[at..at + 8].try_into().expect("8 bytes"));
                    let v = v.wrapping_add(i64::from(value as i8) as u64);
                    body[at..at + 8].copy_from_slice(&v.to_le_bytes());
                }
                3 => body.truncate(at),
                _ => body.insert(at, value),
            }
        }
        pad(&mut out);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32c(&body).to_le_bytes());
        let footer_len = u32::try_from(body.len() + 4).expect("footer fits");
        out.extend_from_slice(&footer_len.to_le_bytes());
        out.extend_from_slice(b"PSEG");
        out
    }
}

/// Offset of section-table entry `i` in the footer body (SPEC §5.1).
fn entry(body: &[u8], i: usize) -> usize {
    88 + 16 * le_u32(body, 80) as usize + 24 * i
}

fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(Fixed::build)
}

/// Every term of `terms`, with all its postings, then `advance` / `shallow_advance` to a few targets.
fn read_terms(terms: &mut TermIndex<'_>, doc_count: u32) -> Result<(), ReadError> {
    let _ = terms.len();
    let mut found = Vec::new();
    let mut stream = terms.range(Bound::Unbounded, Bound::Unbounded);
    while let Some(next) = stream.next() {
        let (term, info) = next?;
        found.push((term.to_vec(), info));
    }
    let mut prefix = terms.prefix(b"r");
    while let Some(next) = prefix.next() {
        next?;
    }
    for (term, info) in &found {
        let _ = (info.df(), info.ttf(), info.max_tf(), info.min_norm());
        let _ = terms.get(term);
        let _ = terms.info(info.ordinal());
        let mut postings = terms.postings(info)?;
        let mut read = 0;
        while postings.next()?.is_some() && read < MAX_POSTINGS {
            postings.freq()?;
            let _ = postings.positions()?.len();
            let _ = postings.block_max();
            read += 1;
        }
        // Positions of every 7th document only: the run is skipped group by group (ROADMAP 5.3.13).
        let mut postings = terms.postings(info)?;
        let mut read = 0_usize;
        while postings.next()?.is_some() && read < MAX_POSTINGS {
            if read % 7 == 6 {
                let _ = postings.positions()?.len();
            }
            read += 1;
        }
        let mut postings = terms.postings(info)?;
        for target in [
            0,
            1,
            129,
            doc_count / 2,
            doc_count.saturating_sub(1),
            doc_count,
            u32::MAX,
        ] {
            let _ = postings.shallow_advance(target)?;
            let _ = postings.block_max();
            if postings.advance(target)?.is_some() {
                postings.freq()?;
                let _ = postings.positions()?.len();
            }
        }
    }
    let _ = terms.get(b"no such term");
    let _ = terms.info(terms.len());
    Ok(())
}

/// Reads `seg` completely through the public reader; every error is ignored.
fn read_all(seg: &Segment, schema: &CollectionSchema) {
    // A raw input with valid CRCs may claim any doc count; bound the per-document loops.
    let n = seg.doc_count().min(4096);
    let _ = (seg.segment_id(), seg.id_range(), seg.schema_field_count());
    for field in schema.fields() {
        let fid = field.id();
        let _ = seg.field_stats(fid);
        // The whole-field scans filters run (ROADMAP 6.1.5).
        let _ = seg.present(fid).map(|p| p.len());
        let _ = seg.column_keys(fid, |_, _| ());
        // Every accessor on every field: the wrong-kind ones are caller errors, also never panics.
        if let Ok(mut terms) = seg.terms(fid) {
            let _ = read_terms(&mut terms, n);
        }
        // Each reader also through a cursor, in reverse so it moves back across blocks.
        if let Ok(norms) = seg.norms(fid) {
            let mut cursor = norms.cursor();
            for d in 0..=n {
                let _ = (norms.get(d), norms.length(d), cursor.length(n - d));
            }
        }
        if let Ok(col) = seg.numeric_column(fid) {
            let mut cursor = col.cursor();
            for d in 0..=n {
                let _ = (col.has_value(d), col.key(d), col.get(d), cursor.get(n - d));
            }
            // Scans that skip FOR blocks by their bounds, or take them whole (ROADMAP 7.4.13): around the middle of the
            // key space, everything, nothing.
            let mid = 1_u64 << 63;
            for (low, high) in [(mid - 1_000, mid + 1_000), (0, u64::MAX), (u64::MAX, 0)] {
                let cover = |min: u64, max: u64| {
                    if max < low || min > high {
                        Overlap::Disjoint
                    } else if low <= min && max <= high {
                        Overlap::Within
                    } else {
                        Overlap::Partial
                    }
                };
                let _ = col.select(cover, |k| (low..=high).contains(&k), || Ok(()));
            }
            // The owning reader a sort gets (ROADMAP 7.5.1), alternating ends so it jumps between blocks, and its
            // block bounds (7.5.6).
            let mut keys = col.into_keys();
            for d in 0..=n {
                let at = if d % 2 == 0 { d } else { n - d };
                let _ = (keys.block(at), keys.key(at));
            }
        }
        if let Ok(col) = seg.bool_column(fid) {
            let _ = col.trues().len();
            for d in 0..=n {
                let _ = col.get(d);
            }
        }
        if let Ok(col) = seg.keyword_column(fid) {
            for ord in 0..=col.len().min(u64::from(u16::MAX)) {
                if let Some(v) = col.value(ord) {
                    let _ = col.ord(v);
                }
            }
            let mut cursor = col.cursor();
            for d in 0..=n {
                let _ = col.ords(d).map(|o| o.len());
                let _ = cursor.ords(n - d).map(<[u64]>::len);
                let _ = col.values(d).map(|v| v.len());
            }
            // A facet's runs of documents (ROADMAP 15.2.42): every ord each document's read gives, in order, and an
            // error where one of them fails; every document, then every third.
            for step in [1, 3] {
                let docs: Vec<u32> = (0..=n).step_by(step).collect();
                let each: Result<Vec<u64>, _> = docs.iter().try_fold(Vec::new(), |mut all, &d| {
                    all.extend(col.ords(d)?);
                    Ok::<_, persia_engine::segment::ReadError>(all)
                });
                let mut counted = Vec::new();
                let run = col
                    .clone()
                    .into_ords()
                    .count_ords(&docs, |o| counted.push(o));
                match each {
                    Ok(each) => {
                        assert!(run.is_ok(), "count_ords failed where ords did not: {run:?}");
                        assert_eq!(counted, each, "count_ords disagrees with ords");
                    }
                    Err(_) => assert!(run.is_err(), "count_ords read what ords refused"),
                }
            }
            // The owning reader a sort or facet gets (ROADMAP 7.5.1, 7.5.3).
            let mut ords = col.into_ords();
            for d in 0..=n {
                let _ = ords
                    .ords(if d % 2 == 0 { d } else { n - d })
                    .map(<[u64]>::len);
            }
        }
    }
    for d in 0..=n {
        let _ = seg.document(d);
        if let Ok(doc_id) = seg.id_of(d) {
            let _ = seg.docid_of(&doc_id);
        }
        let _ = seg.blob_ref(d);
    }
    let _ = seg.docid_of("no-such-doc");
    // Every whole-segment rule (ROADMAP 5.4.1). Its memory is bounded by the input: open checked that the record
    // arrays hold 8 bytes per document.
    let _ = seg.verify();
    let _ = seg.sections();
}

/// Merges `seg` alone, then with every other document deleted, and writes each result. Errors are ignored, except
/// for an input that passes `Segment::verify`: its merge must succeed (unless it sets rocompat flags) and the merged
/// segment must open and verify too.
fn merge_all(seg: &Segment, schema: &CollectionSchema) {
    static REGISTRY: OnceLock<AnalyzerRegistry> = OnceLock::new();
    let registry = REGISTRY.get_or_init(AnalyzerRegistry::builtin);
    let valid = seg.verify().is_ok();
    let odd = seg.tombstones((1..seg.doc_count()).step_by(2).collect());
    for tombstones in [None, odd.as_ref().ok()] {
        let source = MergeSource {
            segment: seg,
            tombstones,
        };
        match merge(schema, registry, &[source]) {
            Ok(Some(merged)) => {
                let written = merged.write(8, 0, WriteOptions::default());
                if valid {
                    let bytes = written.expect("a valid input merges to a writable segment");
                    let out = Segment::open(ByteSource::new(bytes.into()), schema)
                        .expect("the merge of a valid input opens");
                    out.verify().expect("the merge of a valid input verifies");
                }
            }
            Err(MergeError::Unsupported { .. }) | Ok(None) => {}
            Err(e) => assert!(!valid, "a valid input failed to merge: {}", chain(&e)),
        }
    }
}

/// Runs a few queries over `seg`, alone and with every other document deleted, under each pruning strategy
/// (ROADMAP 7.4.10): an `Err` or hits, never a panic or a hang. A segment that verifies gives the same hits, scores
/// bit for bit, whatever the strategy (SPEC §7.3).
fn search_all(seg: Segment, schema: &Arc<CollectionSchema>) {
    let valid = seg.verify().is_ok();
    let seg = Arc::new(seg);
    let stats = SegmentStatistics::new(schema, &[Arc::clone(&seg)]);
    let odd = seg
        .tombstones((1..seg.doc_count()).step_by(2).collect())
        .ok();
    for tombstones in [None, odd.as_ref()] {
        let view = SegmentView::new(&seg, tombstones);
        for query in queries(schema) {
            // Expansions walk the view's term dictionary, damaged or not (ROADMAP 7.4.12).
            let Ok(plan) = SearchPlan::with_terms(&query, schema, &stats, &view) else {
                continue;
            };
            for k in [1, 3, 10] {
                let hits = [
                    Pruning::Exhaustive,
                    Pruning::MaxScore,
                    Pruning::BlockMaxWand,
                ]
                .map(|p| {
                    plan.top_k_with(&view, k, p).map(|hits| {
                        hits.iter()
                            .map(|h| (h.docid, h.score.to_bits()))
                            .collect::<Vec<_>>()
                    })
                });
                if valid {
                    let [exhaustive, max_score, wand] =
                        hits.map(|h| h.expect("a valid segment searches"));
                    assert_eq!(exhaustive, max_score, "{query:?} k={k}: MaxScore");
                    assert_eq!(exhaustive, wand, "{query:?} k={k}: block-max WAND");
                }
            }
        }
    }
}

/// Terms, disjunctions (the pruned ones), a conjunction with an optional clause, a phrase, a boost, filtered
/// `bool`s that read every column kind (ROADMAP 7.4.5), and prefix and fuzzy expansions (7.4.12) over the
/// `documents` vocabulary.
fn queries(schema: &CollectionSchema) -> Vec<Query> {
    let term = |field: &str, t: &str| {
        Query::Term(TermQuery {
            field: id(schema, field),
            term: t.into(),
        })
    };
    let should = |should: Vec<Query>| {
        Query::Bool(BoolQuery {
            should,
            ..BoolQuery::default()
        })
    };
    let filtered = |must: Vec<Query>, should: Vec<Query>, filter: Vec<Filter>| {
        Query::Bool(BoolQuery {
            must,
            should,
            filter,
            ..BoolQuery::default()
        })
    };
    let exists = |field: &str| Filter::Exists {
        field: id(schema, field),
    };
    vec![
        // A rare `must` checks column filters per candidate (ROADMAP 7.4.13).
        filtered(
            vec![term("title", "alpha")],
            vec![],
            vec![
                Filter::Range {
                    field: id(schema, "qty"),
                    lower: Bound::Included(FilterValue::I64(-120)),
                    upper: Bound::Unbounded,
                },
                Filter::Not(Box::new(exists("at"))),
            ],
        ),
        filtered(
            vec![term("title", "the")],
            vec![],
            vec![Filter::Range {
                field: id(schema, "price"),
                lower: Bound::Excluded(FilterValue::F64(-0.0)),
                upper: Bound::Unbounded,
            }],
        ),
        filtered(
            vec![],
            vec![term("title", "alpha"), term("body", "run")],
            vec![Filter::Or(vec![
                Filter::Terms {
                    field: id(schema, "tag"),
                    values: vec![
                        FilterValue::Keyword("green".into()),
                        FilterValue::Keyword("blue".into()),
                    ],
                },
                Filter::Not(Box::new(exists("flag"))),
            ])],
        ),
        filtered(
            vec![],
            vec![],
            vec![
                Filter::Terms {
                    field: id(schema, "qty"),
                    values: (-150..-100).map(FilterValue::I64).collect(),
                },
                Filter::Term {
                    field: id(schema, "flag"),
                    value: FilterValue::Bool(true),
                },
                Filter::Range {
                    field: id(schema, "at"),
                    lower: Bound::Unbounded,
                    upper: Bound::Excluded(FilterValue::Datetime(1_600_000_100_000_000)),
                },
                exists("title"),
                exists("tag"),
            ],
        ),
        should(vec![
            filtered(vec![term("body", "run")], vec![], vec![exists("price")]),
            term("title", "beta"),
        ]),
        term("title", "alpha"),
        term("body", "run"),
        should(vec![
            term("title", "the"),
            term("title", "alpha"),
            term("body", "run"),
            term("title", "beta"),
            term("tag", "red"),
        ]),
        should(vec![
            Query::Boost(BoostQuery {
                query: Box::new(term("title", "x")),
                boost: 2.5,
            }),
            term("title", "gamma"),
            term("body", "of"),
        ]),
        Query::Bool(BoolQuery {
            must: vec![term("title", "the")],
            should: vec![term("title", "alpha")],
            must_not: vec![term("tag", "green")],
            ..BoolQuery::default()
        }),
        Query::Prefix(PrefixQuery {
            field: id(schema, "title"),
            prefix: "al".into(),
            max_expansions: 50,
        }),
        should(vec![
            Query::Fuzzy(FuzzyQuery {
                field: id(schema, "body"),
                term: "rum".into(),
                distance: 1,
                max_expansions: 50,
            }),
            Query::Fuzzy(FuzzyQuery {
                field: id(schema, "title"),
                term: "betta".into(),
                distance: 2,
                max_expansions: 3,
            }),
            Query::Prefix(PrefixQuery {
                field: id(schema, "tag"),
                prefix: "g".into(),
                max_expansions: 1,
            }),
        ]),
        Query::Phrase(PhraseQuery {
            field: id(schema, "title"),
            terms: vec![
                PhraseTerm {
                    term: "the".into(),
                    position: 0,
                },
                PhraseTerm {
                    term: "alpha".into(),
                    position: 1,
                },
            ],
        }),
    ]
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let fixed = fixed();
    let bytes = match mode % 4 {
        0 => rest.to_vec(),
        1 => match fixed.edited(rest) {
            Some(bytes) => bytes,
            None => return,
        },
        2 => match fixed.edited_raw(rest) {
            Some(bytes) => bytes,
            None => return,
        },
        _ => fixed.layout(&fixed.sections, rest),
    };
    // The same bytes read by ranges (ADR-0073), with a first read of 32 to 543 bytes so footers and tables longer than
    // it take the second read: the open must accept what the whole open accepts, and may accept more only when the
    // whole open rejected the zero padding between sections, which a ranged open leaves to `verify`.
    let probe = 32 + (data.len() as u64 % 512);
    let ranges = Arc::new(InMemory {
        bytes: ByteSource::new(bytes.clone().into()),
        probe,
    });
    let ranged = Segment::open_ranged(ranges, &fixed.schema, Arc::new(BlockCache::new(4096)));
    // Half the inputs read through a tiny cache, so blocks are evicted and decoded again (ROADMAP 5.3.11).
    let opened = if bytes.len() % 2 == 0 {
        Segment::open(ByteSource::new(bytes.into()), &fixed.schema)
    } else {
        let cache = Arc::new(BlockCache::new(4096));
        Segment::open_with_cache(ByteSource::new(bytes.into()), &fixed.schema, cache)
    };
    match (&opened, &ranged) {
        (Ok(_), Err(e)) => panic!("the whole open accepts what the ranged open rejects: {e:?}"),
        (Err(e), Ok(_)) => assert!(
            matches!(
                e,
                ReadError::Corrupt {
                    reason: SegmentCorruption::Format(Corruption::NonZeroReserved { .. }),
                    ..
                }
            ),
            "the ranged open accepts what the whole open rejects: {e:?}"
        ),
        _ => {}
    }
    if let Ok(seg) = ranged {
        read_all(&seg, &fixed.schema);
    }
    if let Ok(seg) = opened {
        read_all(&seg, &fixed.schema);
        merge_all(&seg, &fixed.schema);
        search_all(seg, &fixed.schema);
    }
});

/// A segment's bytes in memory, handed out a range at a time (`SegmentRanges`), with a chosen first read.
#[derive(Debug)]
struct InMemory {
    bytes: ByteSource,
    probe: u64,
}

impl SegmentRanges for InMemory {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn base_offset(&self) -> u64 {
        self.bytes.base_offset()
    }

    fn first_read_len(&self) -> u64 {
        self.probe
    }

    fn read(&self, range: std::ops::Range<u64>) -> Result<ByteSource, ReadError> {
        self.bytes.slice(range).map_err(ReadError::Format)
    }

    fn read_whole(&self) -> Result<ByteSource, ReadError> {
        Ok(self.bytes.clone())
    }
}
