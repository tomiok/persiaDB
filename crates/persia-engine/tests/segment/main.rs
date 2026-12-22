//! Segments (SPEC §5, ROADMAP 5.1–5.5). Writer: every segment written is decoded by a strict, independent decoder
//! (`decode`) and compared with a naive model of its documents (`model`); determinism; the golden segment.
//! Reader (`read`, `corrupt`): everything reads back as the model; iteration, enumeration, footer rules, damage.
//! Read by ranges (`ranged`, ROADMAP 15.2.43): the same answers and the same damage found as read whole.
//! Read-ahead hints (`advised`, ROADMAP 15.2.49): the same reads, errors and answers through a source that takes them.
//!
//! The golden files `tests/fixtures/segment/v1.0/basic.pseg` (every section in one block) and `multiblock.pseg`
//! (`golden`: sections over many blocks, two FOR blocks) pin the bytes of format 1.0 as written before ROADMAP
//! 15.2.33 (`incompat_flags` 0, 40-byte `Skip` entries): they are kept and only opened, never regenerated (SPEC §15,
//! ADR-0071). `basic-skip-pairs.pseg` and `multiblock-skip-pairs.pseg` pin today's writer (`skip_pairs`, 48-byte
//! entries with the blocks' bounding pairs) and are compared with it. `PERSIA_WRITE_SEGMENT_FIXTURES=1` writes one
//! when it is missing. All read with `basic.schema.json`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::single_match_else,
    clippy::explicit_iter_loop,
    clippy::doc_markdown,
    clippy::assert_is_empty,
    missing_docs
)]

mod advised;
#[path = "../support/chain.rs"]
mod chain;
mod corrupt;
mod decode;
mod edges;
mod fst_damage;
mod fst_values;
mod golden;
mod model;
mod ranged;
mod read;
mod scale;
mod sections;

use std::collections::BTreeMap;
use std::path::PathBuf;

use chain::chain;
use persia_analysis::AnalyzerRegistry;
use persia_engine::document::{Document, FieldSet, Value};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldKind, FieldType, KeywordOptions, SchemaBuilder, SchemaHash,
    TextOptions,
};
use persia_engine::segment::{
    MAX_DOCS, SegmentBuilder, SegmentError, SegmentMeta, SegmentWriter, WriteOptions,
};
use persia_format::{BlobId, BlobRef, Reader};
use proptest::prelude::*;

/// The schema of the golden files, and of the tests here that write their own segments. Its analyzers name version 1,
/// not the current version: the golden files were written at version 1 (`basic.schema.json` says `standard@1` and
/// `en@1`), and a segment opens only with a schema of the hash it records, which covers each analyzer's version.
/// A build runs a superseded version on its own tables (SPEC §6.3.1, ADR-0025 decision 3), so this schema stays
/// buildable, and still opens the golden files, once a build ships a newer `standard` or `en`.
fn schema() -> CollectionSchema {
    SchemaBuilder::new("things")
        .field(
            "title",
            FieldKind::Text(
                TextOptions::default()
                    .analyzer(AnalyzerRef::new("standard", 1).unwrap())
                    .positions(true),
            ),
        )
        .field(
            "body",
            FieldKind::Text(
                TextOptions::default()
                    .analyzer(AnalyzerRef::new("en", 1).unwrap())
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
        .unwrap()
}

fn id(schema: &CollectionSchema, name: &str) -> persia_engine::schema::FieldId {
    schema.field(name).unwrap().id()
}

fn meta() -> SegmentMeta {
    SegmentMeta {
        segment_id: 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
        created_at: 1_700_000_000_000_000,
        merge_generation: 2,
    }
}

fn build(schema: &CollectionSchema, docs: &[Document], options: WriteOptions) -> Vec<u8> {
    let mut b = SegmentBuilder::new(schema, &AnalyzerRegistry::builtin()).unwrap();
    for (i, d) in docs.iter().enumerate() {
        assert_eq!(b.add(d).unwrap() as usize, i);
    }
    SegmentWriter::new(&b, meta())
        .with_options(options)
        .finish()
        .unwrap()
}

/// Decodes `bytes` completely and compares every section with the model of `docs`.
fn check(schema: &CollectionSchema, docs: &[Document], bytes: &[u8]) {
    let f = decode::parse(bytes);
    let n = u32::try_from(docs.len()).unwrap();
    assert_eq!(f.format, (1, 0));
    assert_eq!(f.segment_id, meta().segment_id);
    assert_eq!(f.schema_hash, schema.hash().get());
    assert_eq!(f.schema_encoding_version, SchemaHash::ENCODING_VERSION);
    assert_eq!(f.field_count as usize, schema.fields().len());
    assert_eq!(
        (f.doc_count, f.merge_generation, f.created_at),
        (n, 2, meta().created_at)
    );
    let mut ids: Vec<&str> = docs.iter().map(Document::id).collect();
    ids.sort_unstable();
    assert_eq!(
        (f.min_id.as_slice(), f.max_id.as_slice()),
        (ids[0].as_bytes(), ids[ids.len() - 1].as_bytes())
    );

    let registry = AnalyzerRegistry::builtin();
    let mut expected_stats = BTreeMap::new();
    for field in schema.fields() {
        let fid = field.id().get();
        let section = |kind: u16| f.sections.get(&(kind, fid));
        match field.kind() {
            FieldKind::Text(o) => {
                let analyzer = registry
                    .get(o.analyzer.name(), o.analyzer.version())
                    .unwrap();
                let (index, lengths) = model::index(docs, field.id(), Some(analyzer), o.positions);
                expected_stats.insert(
                    fid,
                    (
                        lengths.len() as u32,
                        lengths.values().map(|&l| u64::from(l)).sum(),
                    ),
                );
                let norms = section(7).map(|s| decode::stream(s));
                if let Some(norms) = &norms {
                    let expected: Vec<u8> = (0..n)
                        .map(|d| lengths.get(&d).map_or(0, |&l| model::norm(l)))
                        .collect();
                    assert_eq!(norms, &expected, "norms of {}", field.name());
                } else {
                    assert!(index.terms.is_empty());
                }
                assert_eq!(
                    decode::terms(&f, fid, norms.as_deref(), o.positions),
                    index,
                    "{}",
                    field.name()
                );
                assert!(section(8).is_none());
            }
            FieldKind::Keyword(_) => {
                let (index, lengths) = model::index(docs, field.id(), None, false);
                expected_stats.insert(
                    fid,
                    (
                        lengths.len() as u32,
                        lengths.values().map(|&l| u64::from(l)).sum(),
                    ),
                );
                assert!(section(7).is_none());
                assert_eq!(
                    decode::terms(&f, fid, None, false),
                    index,
                    "{}",
                    field.name()
                );
                let column =
                    section(8).map_or_default(|s| decode::keyword_column(&decode::stream(s), n));
                let mut expected: BTreeMap<u32, Vec<Vec<u8>>> = BTreeMap::new();
                for (term, occ) in &index.terms {
                    for o in occ {
                        expected.entry(o.doc).or_default().push(term.clone());
                    }
                }
                assert_eq!(column, expected, "column of {}", field.name());
            }
            FieldKind::Stored => assert!((1..=8).all(|k| section(k).is_none())),
            _ => {
                assert!((1..=7).all(|k| section(k).is_none()));
                let expected: BTreeMap<u32, u64> = (0_u32..)
                    .zip(docs)
                    .filter_map(|(d, doc)| {
                        let key = match *doc.get(field.id())? {
                            Value::I64(v) | Value::Datetime(v) => {
                                persia_format::for_codec::i64_to_key(v)
                            }
                            Value::F64(v) => persia_format::for_codec::f64_to_key(v),
                            Value::Bool(v) => u64::from(v),
                            _ => unreachable!(),
                        };
                        Some((d, key))
                    })
                    .collect();
                let column = section(8).map(|s| {
                    let s = decode::stream(s);
                    if field.field_type() == FieldType::Bool {
                        decode::bool_column(&s, n)
                    } else {
                        decode::numeric_column(&s, n)
                    }
                });
                assert_eq!(
                    column.unwrap_or_default(),
                    expected,
                    "column of {}",
                    field.name()
                );
            }
        }
    }
    assert_eq!(f.stats, expected_stats);

    let seg = decode::SEGMENT_FIELD;
    let rows = decode::records(&decode::stream(&f.sections[&(9, seg)]), docs.len());
    for (row, doc) in rows.iter().zip(docs) {
        assert_eq!(row, &doc.encode(schema, FieldSet::Stored).unwrap());
    }
    let id_map = fst::Map::new(decode::raw(&f.sections[&(10, seg)]).to_vec()).unwrap();
    assert_eq!(id_map.len(), docs.len());
    let id_list = decode::records(&decode::stream(&f.sections[&(11, seg)]), docs.len());
    for (d, doc) in (0_u64..).zip(docs) {
        assert_eq!(id_map.get(doc.id()), Some(d));
        assert_eq!(id_list[d as usize], doc.id().as_bytes());
    }
    match f.sections.get(&(12, seg)) {
        None => assert!(docs.iter().all(|d| d.blob_ref().is_none())),
        Some(s) => {
            let blobs = decode::records(&decode::stream(s), docs.len());
            for (rec, doc) in blobs.iter().zip(docs) {
                match doc.blob_ref() {
                    None => assert!(rec.is_empty()),
                    Some(b) => {
                        let mut r = Reader::new(rec);
                        assert_eq!(&BlobRef::decode(&mut r).unwrap(), b);
                        assert!(r.is_empty());
                    }
                }
            }
        }
    }
    // Framing rules of SPEC §5.3: each kind under a field of the right type, field ids below the count.
    for &(kind, field) in f.sections.keys() {
        if field == seg {
            assert!((9..=12).contains(&kind), "kind {kind} at segment level");
            continue;
        }
        assert!(field < f.field_count, "field {field}");
        let ty = schema.fields()[field as usize].field_type();
        let allowed: &[u16] = match ty {
            FieldType::Text => &[1, 2, 3, 4, 5, 6, 7],
            FieldType::Keyword => &[1, 2, 3, 4, 5, 8],
            FieldType::Stored => &[],
            _ => &[8],
        };
        assert!(allowed.contains(&kind), "kind {kind} under a {ty:?} field");
    }
    for kind in [9, 10, 11] {
        assert!(
            f.sections.contains_key(&(kind, seg)),
            "kind {kind} is always present"
        );
    }
    // No false positives: every segment the writer produces passes `verify` (ROADMAP 5.4.1), so every shape the
    // tests here build (edges included) is checked against the whole-segment rules too.
    read::open(schema, bytes).unwrap().verify().unwrap();
    // Read by ranges (ROADMAP 15.2.43, ADR-0073), every shape reads back as it reads whole, and verifies; the first read
    // size varies with the segment, so the shapes cover footers and tables longer and shorter than it.
    let first = [32, 97, 4096][bytes.len() % 3];
    let ranged = ranged::open_ranged(schema, bytes, first).unwrap();
    assert_eq!(
        read::read_segment(schema, &ranged),
        Ok(read::expected(schema, docs)),
        "first {first}"
    );
    ranged.verify().unwrap();
}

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

fn blob(i: u8) -> BlobRef {
    let meta = BTreeMap::from([
        ("origin".to_owned(), format!("scan-{i}")),
        ("lang".to_owned(), "es".to_owned()),
    ]);
    BlobRef::new(
        BlobId::from_bytes([i; 32]),
        1000 + u64::from(i),
        "application/pdf",
        4 << 20,
        meta,
    )
    .unwrap()
}

prop_compose! {
    fn arb_doc(schema: CollectionSchema)(
        title in proptest::option::of(prop::collection::vec(prop::collection::vec(prop::sample::select(WORDS), 0..6), 0..3)),
        body in proptest::option::of(prop::collection::vec(prop::sample::select(WORDS), 0..10)),
        tags in proptest::option::of(prop::collection::vec(prop::sample::select(TAGS), 0..4)),
        price in proptest::option::of(prop_oneof![Just(0.0), Just(-0.0), -1e6..1e6_f64]),
        qty in proptest::option::of(any::<i64>()),
        at in proptest::option::of(-62_000_000_000_000_000_i64..250_000_000_000_000_000),
        flag in proptest::option::of(any::<bool>()),
        raw in proptest::option::of(any::<u32>()),
        blob_seed in proptest::option::of(any::<u8>()),
        suffix in "[a-z]{0,3}",
    ) -> (Document, String) {
        let mut d = Document::new("");
        if let Some(t) = title {
            let values: Vec<String> = t.iter().map(|w| w.join(" ")).collect();
            d.insert(id(&schema, "title"), if values.len() == 1 { Value::String(values[0].clone()) } else { Value::Strings(values) });
        }
        if let Some(b) = body { d.insert(id(&schema, "body"), Value::String(b.join(" "))); }
        if let Some(t) = tags { d.insert(id(&schema, "tag"), Value::Strings(t.iter().map(|s| (*s).to_owned()).collect())); }
        if let Some(p) = price { d.insert(id(&schema, "price"), Value::F64(p)); }
        if let Some(q) = qty { d.insert(id(&schema, "qty"), Value::I64(q)); }
        if let Some(a) = at { d.insert(id(&schema, "at"), Value::Datetime(a)); }
        if let Some(f) = flag { d.insert(id(&schema, "flag"), Value::Bool(f)); }
        if let Some(r) = raw { d.insert(id(&schema, "raw"), Value::Json(serde_json::json!({ "n": r }))); }
        d.set_blob_ref(blob_seed.map(blob));
        (d, suffix)
    }
}

/// Gives each document a unique id; the suffix varies the id order against the docid order.
fn with_ids(docs: Vec<(Document, String)>) -> Vec<Document> {
    docs.into_iter()
        .enumerate()
        .map(|(i, (d, suffix))| {
            let mut out = Document::new(format!("{suffix}-{i}"));
            for (f, v) in d.fields() {
                out.insert(f, v.clone());
            }
            out.set_blob_ref(d.blob_ref().cloned());
            out
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: if cfg!(feature = "slow") { 256 } else { 24 }, ..ProptestConfig::default() })]

    /// Every section decodes to what the documents hold, at block sizes that make records span blocks.
    #[test]
    fn segment_matches_model(
        docs in prop::collection::vec(arb_doc(schema()), 1..400),
        block_size in prop::sample::select(vec![1_u32, 61, 4096, 16 * 1024]),
    ) {
        let schema = schema();
        let docs = with_ids(docs);
        let bytes = build(&schema, &docs, WriteOptions { block_size, ..WriteOptions::default() });
        check(&schema, &docs, &bytes);
    }
}

#[test]
fn identical_input_gives_identical_bytes() {
    let schema = schema();
    let docs = golden_docs(&schema);
    let a = build(&schema, &docs, WriteOptions::default());
    let b = build(&schema, &docs, WriteOptions::default());
    assert_eq!(a, b);
    let c = build(
        &schema,
        &docs,
        WriteOptions {
            block_size: 512,
            ..WriteOptions::default()
        },
    );
    assert_ne!(a, c);
    check(&schema, &docs, &c);
}

#[test]
fn builder_rejects_bad_documents_without_changing() {
    let schema = schema();
    let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
    assert_eq!(
        SegmentWriter::new(&b, meta()).finish(),
        Err(SegmentError::Empty)
    );
    let doc = Document::new("a").with(id(&schema, "tag"), Value::String("x".into()));
    assert_eq!(b.add(&doc), Ok(0));
    let size = b.size_in_bytes();
    assert_eq!(
        b.add(&doc),
        Err(SegmentError::DuplicateId { id: "a".into() })
    );
    let wrong = Document::new("b").with(id(&schema, "qty"), Value::String("x".into()));
    assert!(matches!(b.add(&wrong), Err(SegmentError::Document(_))));
    assert_eq!((b.doc_count(), b.size_in_bytes()), (1, size));
    assert_eq!(b.add(&Document::new("b")), Ok(1));
    let bytes = SegmentWriter::new(&b, meta()).finish().unwrap();
    check(&schema, &[doc, Document::new("b")], &bytes);
    assert_eq!(MAX_DOCS, 1 << 31);
}

#[test]
fn unknown_analyzer_is_an_error() {
    let schema = schema();
    let err = SegmentBuilder::new(&schema, &AnalyzerRegistry::new()).unwrap_err();
    assert!(
        matches!(err, SegmentError::UnknownAnalyzer { .. }),
        "{}",
        chain(&err)
    );
}

#[test]
fn invalid_block_size_is_an_error() {
    let schema = schema();
    let docs = golden_docs(&schema);
    let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
    b.add(&docs[0]).unwrap();
    let err = SegmentWriter::new(&b, meta())
        .with_options(WriteOptions {
            block_size: 0,
            ..WriteOptions::default()
        })
        .finish();
    assert!(matches!(err, Err(SegmentError::Encode(_))));
}

#[test]
fn size_in_bytes_grows_with_documents() {
    let schema = schema();
    let docs = golden_docs(&schema);
    let mut b = SegmentBuilder::new(&schema, &AnalyzerRegistry::builtin()).unwrap();
    let mut last = b.size_in_bytes();
    let mut grew = 0;
    for d in &docs {
        b.add(d).unwrap();
        let now = b.size_in_bytes();
        assert!(now >= last);
        grew += usize::from(now > last);
        last = now;
    }
    assert!(grew > 10);
    // At least the raw bytes it must hold: rows and ids.
    let rows: usize = docs
        .iter()
        .map(|d| d.encode(&schema, FieldSet::Stored).unwrap().len() + d.id().len())
        .sum();
    assert!(last >= rows, "{last} < {rows}");
}

/// 300 documents exercising every section: full and tail postings blocks (so Skip), positions across values,
/// every column type with gaps, and blob references with `user_meta` (ROADMAP 5.2.6).
fn golden_docs(schema: &CollectionSchema) -> Vec<Document> {
    (0..300_u32)
        .map(|i| {
            let mut d = Document::new(format!("doc-{:03}", (i * 7) % 300));
            if i % 3 != 2 {
                let w = |k: u32| WORDS[((i + k) % WORDS.len() as u32) as usize];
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
                d.set_blob_ref(Some(blob(u8::try_from(i % 256).unwrap())));
            }
            d
        })
        .collect()
}

/// The frozen `basic.pseg`: written before ROADMAP 15.2.33 (`incompat_flags` 0, 40-byte `Skip` entries), kept and
/// only opened (SPEC §15, ADR-0071 decision 7).
fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/segment/v1.0/basic.pseg")
}

/// `basic-skip-pairs.pseg`: the same documents by today's writer (`skip_pairs` set, 48-byte entries), byte-stable.
fn fixture_path_skip_pairs() -> PathBuf {
    fixture_path().with_file_name("basic-skip-pairs.pseg")
}

/// Reads the golden file at `path`, writing it first when `PERSIA_WRITE_SEGMENT_FIXTURES` is set and it is missing
/// (never regenerating an existing one, SPEC §15).
fn stored_fixture(path: &PathBuf, bytes: &[u8]) -> Vec<u8> {
    if std::env::var_os("PERSIA_WRITE_SEGMENT_FIXTURES").is_some() && !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    std::fs::read(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (PERSIA_WRITE_SEGMENT_FIXTURES=1 writes it)",
            path.display()
        )
    })
}

/// The frozen file reads as its documents through the strict decoder (in the layout its flag says) and through the
/// reader, and passes `verify`; it is not compared with today's writer, which writes the other `Skip` layout.
/// A frozen file of the writer before ROADMAP 15.2.33 (40-byte Skip entries, no flag): it reads and verifies as its
/// documents, and today's writer, `bytes`, writes the same segment but for the `Skip` entries and the flag: every other
/// section's content and every other footer field are equal, and each entry keeps its last docid and offsets, its
/// `max_tf` becoming the first pair's `tf` and its `min_norm` the last pair's `norm` (SPEC §5.3.2).
fn check_frozen(schema: &CollectionSchema, docs: &[Document], stored: &[u8], bytes: &[u8]) {
    let f = decode::parse(stored);
    assert_eq!(f.incompat_flags, 0, "a frozen file has no incompat flag");
    assert_same_content_but_skip(bytes, stored);
    check(schema, docs, stored);
    read::check_reads(schema, docs, stored);
    let segment = read::open(schema, stored).unwrap();
    assert!(!segment.skip_pairs());
    assert_eq!(segment.incompat_flags(), 0);
    segment.verify().unwrap();
}

/// Today's byte-stable file: it reads as its documents, and today's writer still produces the same content (same
/// footer fields, same sections with the same decoded streams). Compressed bytes are not compared, so a zstd update
/// cannot break the fixture (ADR-0027).
fn check_byte_stable(
    schema: &CollectionSchema,
    docs: &[Document],
    bytes: &[u8],
    stored: &[u8],
    path: &std::path::Path,
) {
    let f = decode::parse(stored);
    assert_eq!(
        f.incompat_flags,
        decode::INCOMPAT_SKIP_PAIRS,
        "today's writer sets skip_pairs on every segment (SPEC §5.1)"
    );
    assert_eq!(
        decode::parse(bytes).incompat_flags,
        decode::INCOMPAT_SKIP_PAIRS
    );
    check(schema, docs, stored);
    assert_same_content(bytes, stored);
    if bytes != stored {
        eprintln!("note: {} differs only in compressed bytes", path.display());
    }
    read::check_reads(schema, docs, stored);
    let segment = read::open(schema, stored).unwrap();
    assert!(segment.skip_pairs());
    assert_eq!(
        segment.incompat_flags(),
        persia_engine::segment::INCOMPAT_SKIP_PAIRS
    );
    segment.verify().unwrap();
    assert!(
        stored.len() < 1 << 20,
        "fixtures stay under 1 MiB (CLAUDE.md)"
    );
}

#[test]
fn golden_segment() {
    let schema = schema();
    let docs = golden_docs(&schema);
    // A pinned zstd level: the default may change, the fixture may not.
    let bytes = build(&schema, &docs, GOLDEN_OPTIONS);
    check(&schema, &docs, &bytes);

    // The frozen file of the writer before ROADMAP 15.2.33 (SPEC §15): read, never compared with today's writer.
    let frozen_path = fixture_path();
    let frozen = stored_fixture(&frozen_path, &bytes);
    check_frozen(&schema, &docs, &frozen, &bytes);
    // Today's writer: the same documents, the `skip_pairs` layout, byte-stable.
    let path = fixture_path_skip_pairs();
    let stored = stored_fixture(&path, &bytes);
    check_byte_stable(&schema, &docs, &bytes, &stored, &path);
    // Both have skip entries and blob references; today's are the 48-byte entries, the frozen file's 40-byte ones.
    let title = id(&schema, "title").get();
    for (name, file, entry_len) in [("frozen", &frozen, 40), ("skip-pairs", &stored, 48)] {
        let f = decode::parse(file);
        let skip = f
            .sections
            .get(&(5, title))
            .unwrap_or_else(|| panic!("{name}: the golden segment has skip entries"));
        let stream = decode::stream(skip);
        assert!(
            !stream.is_empty() && stream.len().is_multiple_of(entry_len),
            "{name}: {}",
            stream.len()
        );
        assert!(
            f.sections.contains_key(&(12, decode::SEGMENT_FIELD)),
            "{name}: and blob references"
        );
    }
    // The frozen file's Skip stream is 40-byte entries, today's 48-byte ones, of the same blocks: 6 entries each.
    let entries = |file: &[u8], len: usize| {
        decode::stream(&decode::parse(file).sections[&(5, title)]).len() / len
    };
    assert_eq!(entries(&frozen, 40), entries(&stored, 48));

    // Their schema, for tools that open a fixture without this test's code (the `persia` CLI tests).
    for path in [&frozen_path, &path] {
        let schema_path = path.with_extension("schema.json");
        if std::env::var_os("PERSIA_WRITE_SEGMENT_FIXTURES").is_some() && !schema_path.exists() {
            std::fs::write(&schema_path, schema.to_json().unwrap() + "\n").unwrap();
        }
        let json = std::fs::read_to_string(&schema_path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (PERSIA_WRITE_SEGMENT_FIXTURES=1 writes it)",
                schema_path.display()
            )
        });
        assert_eq!(
            CollectionSchema::from_json(&json).unwrap().hash(),
            schema.hash()
        );
    }
}

/// Lists of 127, 128, 129 and 256 documents: the boundaries between a tail block, full blocks and Skip entries.
#[test]
fn block_boundaries() {
    let schema = schema();
    let tag = id(&schema, "tag");
    for n in [1_u32, 127, 128, 129, 256, 257] {
        let docs: Vec<Document> = (0..n)
            .map(|i| Document::new(format!("{i}")).with(tag, Value::String("same".into())))
            .collect();
        let bytes = build(&schema, &docs, WriteOptions::default());
        check(&schema, &docs, &bytes);
        let f = decode::parse(&bytes);
        assert_eq!(
            f.sections.contains_key(&(5, tag.get())),
            n >= 128,
            "{n} docs"
        );
    }
}

/// Options of the golden segment: the default block size, zstd level 3 (pinned).
const GOLDEN_OPTIONS: WriteOptions = WriteOptions {
    block_size: 16 * 1024,
    zstd_level: 3,
};

/// Two segments hold the same format-level content: footer fields, the same sections, each with the same raw bytes
/// (FSTs) or the same decoded stream and block size (block-framed ones).
fn assert_same_content(a: &[u8], b: &[u8]) {
    let (fa, fb) = (decode::parse(a), decode::parse(b));
    assert_eq!(
        (
            fa.format,
            fa.segment_id,
            fa.schema_hash,
            fa.schema_encoding_version,
            fa.field_count
        ),
        (
            fb.format,
            fb.segment_id,
            fb.schema_hash,
            fb.schema_encoding_version,
            fb.field_count
        )
    );
    assert_eq!(
        (
            fa.doc_count,
            fa.merge_generation,
            fa.created_at,
            &fa.stats,
            &fa.min_id,
            &fa.max_id
        ),
        (
            fb.doc_count,
            fb.merge_generation,
            fb.created_at,
            &fb.stats,
            &fb.min_id,
            &fb.max_id
        )
    );
    assert_eq!(
        fa.sections.keys().collect::<Vec<_>>(),
        fb.sections.keys().collect::<Vec<_>>()
    );
    for ((kind, field), sa) in &fa.sections {
        let sb = &fb.sections[&(*kind, *field)];
        if matches!(kind, 1 | 10) {
            assert_eq!(sa, sb, "raw section {kind} of field {field}");
        } else {
            let (ra, rb) = (
                persia_format::block::BlockReader::open(sa, 0).unwrap(),
                persia_format::block::BlockReader::open(sb, 0).unwrap(),
            );
            assert_eq!(
                ra.block_size(),
                rb.block_size(),
                "block size of section {kind}"
            );
            assert_eq!(
                decode::stream(sa),
                decode::stream(sb),
                "section {kind} of field {field}"
            );
        }
    }
}

/// `today`, a segment of today's writer (`skip_pairs`), is `frozen`, one written before ROADMAP 15.2.33, but for the
/// flag and the `Skip` entries' layout (SPEC §5.3.2): the same footer fields, the same sections with the same content
/// (decoded streams; raw ones byte for byte), and per Skip entry the same last docid and offsets, the old `max_tf`
/// the first pair's `tf` and the old `min_norm` the last used pair's `norm`.
fn assert_same_content_but_skip(today: &[u8], frozen: &[u8]) {
    let (ft, ff) = (decode::parse(today), decode::parse(frozen));
    assert_eq!(
        (ft.incompat_flags, ff.incompat_flags),
        (decode::INCOMPAT_SKIP_PAIRS, 0)
    );
    assert_eq!(
        (
            ft.format,
            ft.segment_id,
            ft.schema_hash,
            ft.schema_encoding_version,
            ft.field_count
        ),
        (
            ff.format,
            ff.segment_id,
            ff.schema_hash,
            ff.schema_encoding_version,
            ff.field_count
        )
    );
    assert_eq!(
        (
            ft.doc_count,
            ft.merge_generation,
            ft.created_at,
            &ft.stats,
            &ft.min_id,
            &ft.max_id
        ),
        (
            ff.doc_count,
            ff.merge_generation,
            ff.created_at,
            &ff.stats,
            &ff.min_id,
            &ff.max_id
        )
    );
    assert_eq!(
        ft.sections.keys().collect::<Vec<_>>(),
        ff.sections.keys().collect::<Vec<_>>()
    );
    let mut skip_sections = 0;
    for ((kind, field), st) in &ft.sections {
        let sf = &ff.sections[&(*kind, *field)];
        if matches!(kind, 1 | 10) {
            assert_eq!(st, sf, "raw section {kind} of field {field}");
            continue;
        }
        let (dt, df) = (decode::stream(st), decode::stream(sf));
        if *kind == 2 {
            // TermInfo: equal records but `skip_off` (bytes 16..24), an offset into the Skip entries, which grew
            // from 40 to 48 bytes each.
            assert_eq!(dt.len(), df.len(), "TermInfo of field {field}");
            for (r, (t, f)) in dt
                .as_chunks::<56>()
                .0
                .iter()
                .zip(df.as_chunks::<56>().0)
                .enumerate()
            {
                assert_eq!(
                    (&t[..16], &t[24..]),
                    (&f[..16], &f[24..]),
                    "TermInfo record {r} of field {field}"
                );
                let off = |b: &[u8]| u64::from_le_bytes(b[16..24].try_into().unwrap());
                assert_eq!(off(f) % 40, 0);
                assert_eq!(
                    off(t),
                    off(f) / 40 * 48,
                    "skip_off of record {r} of field {field}"
                );
            }
            continue;
        }
        if *kind != 5 {
            assert_eq!(dt, df, "section {kind} of field {field}");
            continue;
        }
        skip_sections += 1;
        assert_eq!(dt.len() / 48, df.len() / 40, "entries of field {field}");
        assert!(dt.len().is_multiple_of(48) && df.len().is_multiple_of(40));
        let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let u64_at = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        for (k, (t, f)) in dt
            .as_chunks::<48>()
            .0
            .iter()
            .zip(df.as_chunks::<40>().0)
            .enumerate()
        {
            let at = format!("field {field}, entry {k}");
            assert_eq!(u32_at(t, 0), u32_at(f, 0), "last_docid, {at}");
            for (new, old) in [(4, 8), (12, 16), (20, 24)] {
                assert_eq!(u64_at(t, new), u64_at(f, old), "offset, {at}");
            }
            let pairs: Vec<(u32, u8)> = (0..4)
                .map(|i| (u32_at(t, 28 + 5 * i), t[28 + 5 * i + 4]))
                .take_while(|p| p.0 != 0)
                .collect();
            assert_eq!(
                pairs.first().map(|p| p.0),
                Some(u32_at(f, 4)),
                "max_tf, {at}"
            );
            assert_eq!(pairs.last().map(|p| p.1), Some(f[32]), "min_norm, {at}");
        }
    }
    assert!(skip_sections > 0, "the fixture has Skip entries to compare");
}
