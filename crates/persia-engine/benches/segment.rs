//! Indexing throughput: [`SegmentBuilder::add`] over synthetic documents, and [`SegmentWriter::finish`] (ROADMAP 5.1,
//! 5.2); reading the segment they build: open, term lookup, postings, skipping, positions, documents (ROADMAP 5.3);
//! merging segments (ROADMAP 6.5.2); opening a segment with a large term dictionary; the memtable: `put` and postings
//! through a view (ROADMAP 6.1), and a rejected `put` (ROADMAP 6.1.6); column reads, dense and sparse (ROADMAP 5.3.16,
//! 15.2.15).
//! Deterministic input (a fixed-seed generator), so runs compare; baselines in `docs/benchmarks.md`.
//! Run: `cargo bench -p persia-engine --bench segment`.

#![allow(missing_docs, clippy::unwrap_used)]

use std::hint::black_box;
use std::ops::Bound;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use persia_analysis::AnalyzerRegistry;
use persia_engine::document::{Document, Value};
use persia_engine::memtable::Memtable;
use persia_engine::merge::{MergeSource, merge};
use persia_engine::schema::{
    CollectionSchema, FieldId, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::segment::{
    BlockCache, Segment, SegmentBuilder, SegmentMeta, SegmentWriter, TermInfo, WriteOptions,
};
use persia_engine::view::{PostingsIterator, SearchView};
use persia_format::ByteSource;

const DOCS: u64 = 2_000;
const VOCABULARY: u64 = 5_000;
const META: SegmentMeta = SegmentMeta {
    segment_id: 1,
    created_at: 0,
    merge_generation: 0,
};

fn schema() -> CollectionSchema {
    SchemaBuilder::new("bench")
        .field(
            "title",
            FieldKind::Text(TextOptions::default().positions(true)),
        )
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("brand", FieldKind::Keyword(KeywordOptions::default()))
        .field("price", FieldKind::F64 { stored: true })
        .build()
        .unwrap()
}

/// xorshift64*: a fixed seed, so every run indexes the same documents.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A word with a skewed (roughly Zipfian) rank.
    fn word(&mut self) -> String {
        let a = self.next() % VOCABULARY + 1;
        let b = self.next() % a + 1;
        format!("w{b}")
    }
}

fn documents(schema: &CollectionSchema) -> Vec<Document> {
    let field = |name: &str| {
        schema
            .field(name)
            .map(persia_engine::schema::Field::id)
            .unwrap()
    };
    let (title, body, brand, price) = (
        field("title"),
        field("body"),
        field("brand"),
        field("price"),
    );
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    (0..DOCS)
        .map(|i| {
            let title_text: Vec<String> = (0..8).map(|_| rng.word()).collect();
            let body_text: Vec<String> = (0..120).map(|_| rng.word()).collect();
            #[allow(clippy::cast_precision_loss)]
            let p = (rng.next() % 100_000) as f64 / 100.0;
            Document::new(format!("doc-{i}"))
                .with(title, Value::String(title_text.join(" ")))
                .with(body, Value::String(body_text.join(" ")))
                .with(brand, Value::String(format!("brand-{}", rng.next() % 50)))
                .with(price, Value::F64(p))
        })
        .collect()
}

fn build(
    schema: &CollectionSchema,
    registry: &AnalyzerRegistry,
    docs: &[Document],
) -> SegmentBuilder {
    let mut b = SegmentBuilder::new(schema, registry).unwrap();
    for d in docs {
        b.add(d).unwrap();
    }
    b
}

fn bench(c: &mut Criterion) {
    let schema = schema();
    let registry = AnalyzerRegistry::builtin();
    let docs = documents(&schema);

    let mut group = c.benchmark_group("segment");
    group.throughput(Throughput::Elements(DOCS));
    group.bench_function("add", |b| {
        b.iter(|| black_box(build(&schema, &registry, &docs)));
    });
    let built = build(&schema, &registry, &docs);
    group.bench_function("finish", |b| {
        b.iter(|| black_box(SegmentWriter::new(&built, META).finish().unwrap()));
    });
    group.finish();
}

/// Terms of `field` with their `TermInfo`, in term order.
fn all_terms(seg: &Segment, field: FieldId) -> Vec<(Vec<u8>, TermInfo)> {
    let terms = seg.terms(field).unwrap();
    let mut stream = terms.range(Bound::Unbounded, Bound::Unbounded);
    let mut out = Vec::new();
    while let Some(next) = stream.next() {
        let (term, info) = next.unwrap();
        out.push((term.to_vec(), info));
    }
    out
}

fn total_df(terms: &[(Vec<u8>, TermInfo)]) -> u64 {
    terms.iter().map(|(_, i)| u64::from(i.df())).sum()
}

/// Reading the segment the indexing benchmarks build (ROADMAP 5.3): open, term lookup, postings iteration,
/// skipping, positions and document fetch.
fn bench_read(c: &mut Criterion) {
    let schema = schema();
    let registry = AnalyzerRegistry::builtin();
    let docs = documents(&schema);
    let built = build(&schema, &registry, &docs);
    let bytes = SegmentWriter::new(&built, META).finish().unwrap();
    let source = ByteSource::new(bytes.into());
    let seg = Segment::open(source.clone(), &schema).unwrap();
    let field = |name: &str| schema.field(name).unwrap().id();
    let (title, body) = (field("title"), field("body"));
    let body_terms = all_terms(&seg, body);
    let title_terms = all_terms(&seg, title);
    // The frequent terms (df >= 200 of 2 000): lists of two or more 128-blocks, so `advance` skips blocks.
    let frequent: Vec<TermInfo> = body_terms
        .iter()
        .filter(|(_, i)| i.df() >= 200)
        .map(|(_, i)| i.clone())
        .collect();
    assert!(frequent.len() >= 4, "too few long postings lists");

    let mut group = c.benchmark_group("segment_read");
    group.throughput(Throughput::Elements(1));
    group.bench_function("open", |b| {
        b.iter(|| black_box(Segment::open(source.clone(), &schema).unwrap()));
    });

    group.throughput(Throughput::Elements(body_terms.len() as u64));
    group.bench_function("term_get", |b| {
        let mut terms = seg.terms(body).unwrap();
        b.iter(|| {
            for (term, _) in &body_terms {
                black_box(terms.get(term).unwrap());
            }
        });
    });

    // Every posting of every body term, with its frequency.
    group.throughput(Throughput::Elements(total_df(&body_terms)));
    group.bench_function("postings_freq", |b| {
        let terms = seg.terms(body).unwrap();
        b.iter(|| {
            let mut sum = 0_u64;
            for (_, info) in &body_terms {
                let mut p = terms.postings(info).unwrap();
                while let Some(doc) = p.next().unwrap() {
                    sum += u64::from(doc) + u64::from(p.freq().unwrap());
                }
            }
            black_box(sum)
        });
    });

    // `advance` to every 64th docid on the frequent terms; a target past the current block skips by its `Skip` entries.
    let targets: Vec<u32> = (0..u32::try_from(DOCS).unwrap()).step_by(64).collect();
    group.throughput(Throughput::Elements(
        (frequent.len() * targets.len()) as u64,
    ));
    group.bench_function("advance", |b| {
        let terms = seg.terms(body).unwrap();
        b.iter(|| {
            let mut sum = 0_u64;
            for info in &frequent {
                let mut p = terms.postings(info).unwrap();
                for &t in &targets {
                    match p.advance(t).unwrap() {
                        Some(doc) => sum += u64::from(doc),
                        None => break,
                    }
                }
            }
            black_box(sum)
        });
    });

    // Every posting of every title term, with its positions.
    group.throughput(Throughput::Elements(total_df(&title_terms)));
    group.bench_function("positions", |b| {
        let terms = seg.terms(title).unwrap();
        b.iter(|| {
            let mut sum = 0_u64;
            for (_, info) in &title_terms {
                let mut p = terms.postings(info).unwrap();
                while p.next().unwrap().is_some() {
                    sum += p
                        .positions()
                        .unwrap()
                        .iter()
                        .map(|&x| u64::from(x))
                        .sum::<u64>();
                }
            }
            black_box(sum)
        });
    });

    group.throughput(Throughput::Elements(DOCS));
    group.bench_function("document", |b| {
        b.iter(|| {
            for d in 0..u32::try_from(DOCS).unwrap() {
                black_box(seg.document(d).unwrap());
            }
        });
    });
    group.finish();
}

/// Distinct keyword values in the large-dictionary segment.
const LARGE_TERMS: u64 = 200_000;

/// `Segment::open` of a segment whose cost is its two FSTs: one `keyword` field with a distinct value per document, so a
/// `TermDict` of 200 000 terms and an `IdMap` of as many ids (every segment has one, SPEC §5.3.6). A reader checks
/// each FST node by node before using it (`fst_check`, SPEC §5.3 "Framing"), then walks it once for its values: since
/// ROADMAP 15.2.13 (ADR-0072) at its first use, not at the open. `large_dict` is the open alone (the CRCs, footer and
/// tables; before 15.2.13 it included both walks, so its recorded series breaks there); `large_dict_first_use` is the
/// open, then one term lookup and one id lookup, which check both FSTs: the old `large_dict`'s work.
fn bench_open_large_dict(c: &mut Criterion) {
    let schema = SchemaBuilder::new("dict")
        .field("sku", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let sku = schema.field("sku").unwrap().id();
    let registry = AnalyzerRegistry::builtin();
    let mut rng = Rng(0x5EED_D1C7);
    let docs: Vec<Document> = (0..LARGE_TERMS)
        .map(|i| {
            let value = format!("{}-{}-{i}", rng.word(), rng.word());
            Document::new(format!("d{i}")).with(sku, Value::String(value))
        })
        .collect();
    let built = build(&schema, &registry, &docs);
    let source = ByteSource::new(SegmentWriter::new(&built, META).finish().unwrap().into());
    let seg = Segment::open(source.clone(), &schema).unwrap();
    assert_eq!(seg.terms(sku).unwrap().len(), LARGE_TERMS);

    let mut group = c.benchmark_group("segment_open");
    // Time per open: since ADR-0072 the open no longer walks the terms, so a rate per term would not compare.
    group.bench_function("large_dict", |b| {
        b.iter(|| black_box(Segment::open(source.clone(), &schema).unwrap()));
    });
    group.throughput(Throughput::Elements(LARGE_TERMS));
    group.bench_function("large_dict_first_use", |b| {
        b.iter(|| {
            let seg = Segment::open(source.clone(), &schema).unwrap();
            black_box(seg.terms(sku).unwrap().get(b"absent").unwrap());
            black_box(seg.docid_of("d7").unwrap());
            seg
        });
    });
    group.finish();
}
/// Documents in [`bench_records_over_many_blocks`]: at 1 KiB blocks, record arrays of thousands of blocks.
const MANY_BLOCK_DOCS: u32 = 50_000;
/// Every 50th document: 1000 lookups spread over the whole section.
const STEP: usize = 50;

/// Record lookups in sections of many blocks (ROADMAP 5.3.10): each `id_of` reads one record, so its cost must not
/// grow with the section's block count (it did while every lookup re-validated the whole block table).
fn bench_records_over_many_blocks(c: &mut Criterion) {
    let schema = SchemaBuilder::new("ids")
        .field("sku", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let sku = schema.field("sku").unwrap().id();
    let registry = AnalyzerRegistry::builtin();
    let docs: Vec<Document> = (0..MANY_BLOCK_DOCS)
        .map(|i| {
            Document::new(format!("doc-{i:08}")).with(sku, Value::String(format!("s{}", i % 97)))
        })
        .collect();
    let built = build(&schema, &registry, &docs);
    let options = WriteOptions {
        block_size: 1024,
        ..WriteOptions::default()
    };
    let bytes = SegmentWriter::new(&built, META)
        .with_options(options)
        .finish()
        .unwrap();
    let seg = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();

    let mut group = c.benchmark_group("segment_records");
    group.throughput(Throughput::Elements(1000));
    group.bench_function("id_of_1000", |b| {
        b.iter(|| {
            for d in (0..MANY_BLOCK_DOCS).step_by(STEP) {
                black_box(seg.id_of(d).unwrap());
            }
        });
    });
    group.finish();
}

/// Documents of the record-read benchmark: enough that the `DocStore` spans hundreds of 16 KiB blocks and the
/// `IdList` dozens, as the 200k tier's segments do in proportion.
const RECORD_DOCS: u32 = 50_000;

/// A hit's record reads at three cache sizes (ROADMAP 15.2.26): its id (`id_of`, the `IdList` record array of
/// SPEC §5.3.6) against its row (`document`, the `DocStore`), 1 000 documents spread over the segment. With no
/// cache a record read decodes its two ends' block twice and its bytes' block once; with a cache of one block the
/// ends' block is decoded once (the second end hits) and the bytes' block evicts it; with a cache holding every
/// block nothing is decoded. The differences between the three columns are the cost of one ends' block decode
/// and of one bytes' block decode, per section.
fn bench_record_reads(c: &mut Criterion) {
    let schema = SchemaBuilder::new("records")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    let registry = AnalyzerRegistry::builtin();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    // Ids like the MS MARCO corpus's (7 digits, not in order), rows of about 60 words.
    let docs: Vec<Document> = (0..RECORD_DOCS)
        .map(|i| {
            let id = 1_000_000 + (u64::from(i).wrapping_mul(7_919) % 9_000_000);
            let text: Vec<String> = (0..60).map(|_| rng.word()).collect();
            Document::new(id.to_string()).with(body, Value::String(text.join(" ")))
        })
        .collect();
    let built = build(&schema, &registry, &docs);
    let bytes = SegmentWriter::new(&built, META).finish().unwrap();
    let source = ByteSource::new(bytes.into());
    let step = usize::try_from(RECORD_DOCS / 1_000).unwrap();

    let mut group = c.benchmark_group("segment_record_reads");
    group.throughput(Throughput::Elements(1_000));
    for (cache, capacity) in [("no_cache", 0), ("one_block", 20 << 10), ("all", 64 << 20)] {
        let seg = Segment::open_with_cache(
            source.clone(),
            &schema,
            std::sync::Arc::new(BlockCache::new(capacity)),
        )
        .unwrap();
        group.bench_function(format!("id_of/{cache}"), |b| {
            b.iter(|| {
                for d in (0..RECORD_DOCS).step_by(step) {
                    black_box(seg.id_of(d).unwrap());
                }
            });
        });
        group.bench_function(format!("document/{cache}"), |b| {
            b.iter(|| {
                for d in (0..RECORD_DOCS).step_by(step) {
                    black_box(seg.document(d).unwrap());
                }
            });
        });
    }
    group.finish();
}
/// Documents of the column benchmark: f64 keys span the whole key range, so FOR blocks are wide (64 bits) and many
/// cross a framed block.
const COLUMN_DOCS: u32 = 50_000;

/// Every document's numeric key, then its keyword ords, read through the lazy column readers (ROADMAP 5.3.12), by
/// docid and through a cursor (ROADMAP 5.3.16).
fn bench_columns(c: &mut Criterion) {
    let schema = schema();
    let price = schema.field("price").unwrap().id();
    let brand = schema.field("brand").unwrap().id();
    let registry = AnalyzerRegistry::builtin();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let docs: Vec<Document> = (0..COLUMN_DOCS)
        .map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let p = (rng.next() % 1_000_000_007) as f64 / 7.0 - 7e7;
            Document::new(format!("doc-{i:08}"))
                .with(price, Value::F64(p))
                .with(brand, Value::String(format!("brand-{}", rng.next() % 500)))
        })
        .collect();
    let built = build(&schema, &registry, &docs);
    let bytes = SegmentWriter::new(&built, META).finish().unwrap();
    let seg = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();

    let mut group = c.benchmark_group("segment_columns");
    group.throughput(Throughput::Elements(u64::from(COLUMN_DOCS)));
    group.bench_function("numeric_key_scan", |b| {
        let col = seg.numeric_column(price).unwrap();
        b.iter(|| {
            for d in 0..COLUMN_DOCS {
                black_box(col.key(d).unwrap());
            }
        });
    });
    group.bench_function("keyword_ords_scan", |b| {
        let col = seg.keyword_column(brand).unwrap();
        b.iter(|| {
            for d in 0..COLUMN_DOCS {
                black_box(col.ords(d).unwrap());
            }
        });
    });
    group.bench_function("numeric_key_cursor", |b| {
        let col = seg.numeric_column(price).unwrap();
        b.iter(|| {
            let mut cursor = col.cursor();
            for d in 0..COLUMN_DOCS {
                black_box(cursor.key(d).unwrap());
            }
        });
    });
    group.bench_function("keyword_ords_cursor", |b| {
        let col = seg.keyword_column(brand).unwrap();
        b.iter(|| {
            let mut cursor = col.cursor();
            for d in 0..COLUMN_DOCS {
                black_box(cursor.ords(d).unwrap());
            }
        });
    });
    group.finish();
}

/// Every 50th document of the column benchmark's count: a sort or a facet over a query's matches reads a few values
/// of each FOR block, about 20 of 1 024 at the 200k tier (ROADMAP 15.2.14,
/// `docs/perf/2026-12-03-sorted-facet-profile.md` §3.3), where the dense benchmarks above read all of them.
const SPARSE_STRIDE: u32 = 50;

/// A sort's keys and a facet's ords of every [`SPARSE_STRIDE`]th document, through the readers a view hands a search
/// (`into_keys`, `into_ords`), each opened per iteration as a view opens it per query (ROADMAP 15.2.15): an `i64`
/// column of narrow blocks (keys below 100 000: 17 bits) and a `keyword` column of 30 values.
fn bench_columns_sparse(c: &mut Criterion) {
    let schema = SchemaBuilder::new("sparse")
        .field("popularity", FieldKind::I64 { stored: false })
        .field("category", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap();
    let popularity = schema.field("popularity").unwrap().id();
    let category = schema.field("category").unwrap().id();
    let registry = AnalyzerRegistry::builtin();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let docs: Vec<Document> = (0..COLUMN_DOCS)
        .map(|i| {
            let p = i64::try_from(rng.next() % 100_000).unwrap();
            Document::new(format!("doc-{i:08}"))
                .with(popularity, Value::I64(p))
                .with(category, Value::String(format!("cat-{}", rng.next() % 30)))
        })
        .collect();
    let built = build(&schema, &registry, &docs);
    let bytes = SegmentWriter::new(&built, META).finish().unwrap();
    let seg = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();

    let mut group = c.benchmark_group("segment_columns_sparse");
    group.throughput(Throughput::Elements(u64::from(COLUMN_DOCS / SPARSE_STRIDE)));
    group.bench_function("numeric_keys", |b| {
        b.iter(|| {
            let mut keys = seg.numeric_column(popularity).unwrap().into_keys();
            for d in (0..COLUMN_DOCS).step_by(SPARSE_STRIDE as usize) {
                black_box(keys.key(d).unwrap());
            }
        });
    });
    group.bench_function("keyword_ords", |b| {
        b.iter(|| {
            let mut ords = seg.keyword_column(category).unwrap().into_ords();
            for d in (0..COLUMN_DOCS).step_by(SPARSE_STRIDE as usize) {
                black_box(ords.ords(d).unwrap());
            }
        });
    });
    group.finish();
}

/// Every document's `body` norm, as scoring reads them (ROADMAP 5.3.14, 5.3.16).
fn bench_norms(c: &mut Criterion) {
    let schema = schema();
    let registry = AnalyzerRegistry::builtin();
    let built = build(&schema, &registry, &documents(&schema));
    let bytes = SegmentWriter::new(&built, META).finish().unwrap();
    let seg = Segment::open(ByteSource::new(bytes.into()), &schema).unwrap();
    let body = schema.field("body").unwrap().id();
    let n = seg.doc_count();
    let mut group = c.benchmark_group("segment_read");
    group.throughput(Throughput::Elements(u64::from(n)));
    group.bench_function("norms_get", |b| {
        let norms = seg.norms(body).unwrap();
        b.iter(|| {
            for d in 0..n {
                black_box(norms.get(d).unwrap());
            }
        });
    });
    group.bench_function("norms_cursor", |b| {
        let norms = seg.norms(body).unwrap();
        b.iter(|| {
            let mut cursor = norms.cursor();
            for d in 0..n {
                black_box(cursor.get(d).unwrap());
            }
        });
    });
    group.finish();
}

/// The memtable over the same documents (ROADMAP 6.1): `put` for all of them (as `segment/add`, plus the per-term
/// chains and the full document encoding), and every `body` term's postings read through a view (copied out under
/// the read lock, then iterated with frequencies).
fn bench_memtable(c: &mut Criterion) {
    let schema = schema();
    let registry = AnalyzerRegistry::builtin();
    let docs = documents(&schema);
    let fill = || {
        let mut mem = Memtable::new(&schema, &registry).unwrap();
        for d in &docs {
            mem.put(d).unwrap();
        }
        mem
    };

    let mut group = c.benchmark_group("memtable");
    group.throughput(Throughput::Elements(DOCS));
    group.bench_function("put", |b| b.iter(|| black_box(fill())));

    let seg = Segment::open(
        ByteSource::new(
            SegmentWriter::new(&build(&schema, &registry, &docs), META)
                .finish()
                .unwrap()
                .into(),
        ),
        &schema,
    )
    .unwrap();
    let body = schema.field("body").unwrap().id();
    let terms = all_terms(&seg, body);
    let view = fill().view();
    group.throughput(Throughput::Elements(total_df(&terms)));
    group.bench_function("postings_freq", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for (term, _) in &terms {
                let mut p = view.postings(body, term).unwrap().unwrap();
                while p.next().unwrap().is_some() {
                    sum += u64::from(p.freq().unwrap());
                }
            }
            black_box(sum)
        });
    });
    group.finish();
}

/// A `put` the memtable rejects after indexing part of it (ROADMAP 6.1.6), into a memtable holding the 2 000 documents:
/// `body` (120 words, none indexed before) and `brand` are indexed, then `raw` fails on a token over 32 KiB (an analyzer
/// without the length guard, registered), and the put is undone. The undo forgets the terms the put added to each
/// field's arena: before 6.1.6 it rehashed each whole table (about 5 000 terms in `body`), now it removes only them.
/// Rejected puts per second.
fn bench_rejected_put(c: &mut Criterion) {
    let mut registry = AnalyzerRegistry::builtin();
    let raw = persia_analysis::Analyzer::builder(persia_analysis::WhitespaceTokenizer).build();
    registry.register("raw", 1, raw).unwrap();
    let json = r#"{"name": "bench", "fields": {
        "title": {"type": "text", "positions": true}, "body": {"type": "text"},
        "brand": {"type": "keyword"}, "price": {"type": "f64"}, "raw": {"type": "text", "analyzer": "raw"}
    }}"#;
    let schema = CollectionSchema::from_json_in(json, &registry).unwrap();
    let field = |name: &str| schema.field(name).unwrap().id();
    let mut mem = Memtable::new(&schema, &registry).unwrap();
    for d in documents(&schema) {
        mem.put(&d).unwrap();
    }
    let words: Vec<String> = (0..120).map(|i| format!("unseen{i}")).collect();
    let rejected = Document::new("rejected")
        .with(field("body"), Value::String(words.join(" ")))
        .with(field("brand"), Value::String("brand-new".into()))
        .with(field("raw"), Value::String("x".repeat(40_000)));
    assert!(mem.put(&rejected).is_err());
    let mut group = c.benchmark_group("memtable");
    group.throughput(Throughput::Elements(1));
    group.bench_function("put_rejected", |b| {
        b.iter(|| black_box(mem.put(&rejected).is_err()));
    });
    group.finish();
}

/// Merging 8 segments of the same documents, every 10th deleted (ROADMAP 6.5.2): compare with `segment/add` + `finish`,
/// which re-index them.
fn bench_merge(c: &mut Criterion) {
    let schema = schema();
    let registry = AnalyzerRegistry::builtin();
    let docs = documents(&schema);
    let inputs: Vec<Segment> = docs
        .chunks(docs.len().div_ceil(8))
        .zip(1_u128..)
        .map(|(chunk, id)| {
            let meta = SegmentMeta {
                segment_id: id,
                ..META
            };
            let bytes = SegmentWriter::new(&build(&schema, &registry, chunk), meta)
                .finish()
                .unwrap();
            Segment::open(ByteSource::new(bytes.into()), &schema).unwrap()
        })
        .collect();
    let tombstones: Vec<_> = inputs
        .iter()
        .map(|s| {
            s.tombstones((0..s.doc_count()).step_by(10).collect())
                .unwrap()
        })
        .collect();
    let sources: Vec<_> = inputs
        .iter()
        .zip(&tombstones)
        .map(|(segment, t)| MergeSource {
            segment,
            tombstones: Some(t),
        })
        .collect();
    let live: u64 = tombstones
        .iter()
        .zip(&inputs)
        .map(|(t, s)| u64::from(s.doc_count()) - t.len())
        .sum();

    let mut group = c.benchmark_group("segment_merge");
    group.throughput(Throughput::Elements(live));
    group.bench_function("copy_8", |b| {
        b.iter(|| black_box(merge(&schema, &registry, &sources).unwrap()));
    });
    group.bench_function("copy_and_write_8", |b| {
        b.iter(|| {
            let merged = merge(&schema, &registry, &sources).unwrap().unwrap();
            black_box(merged.write(99, 0, WriteOptions::default()).unwrap())
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench,
    bench_merge,
    bench_read,
    bench_norms,
    bench_open_large_dict,
    bench_records_over_many_blocks,
    bench_record_reads,
    bench_columns,
    bench_columns_sparse,
    bench_memtable,
    bench_rejected_put
);
criterion_main!(benches);
