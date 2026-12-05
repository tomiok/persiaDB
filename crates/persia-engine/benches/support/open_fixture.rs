//! The database of the 13-segment open benches (ROADMAP 15.2.12): a synthetic image of 200 000 documents in 13
//! segments, about 77 MB, with the compare harness's schema (`body` text, `category` keyword, `year` and
//! `popularity` i64); the harness's own 13-segment shape is larger (135 MB), its text being real. Shared by
//! `database.rs` (`database/open_13_segments`) and `read_only.rs` (`read_only/reopen_13_segments`). A simulated
//! file, so the benches measure the engine's work at an open (copies, checksums; the FST walks until ROADMAP 15.2.13,
//! ADR-0072), not the disk's: the cold open's disk reads are in `docs/perf/2026-12-05-cold-open.md`.

use std::sync::Arc;

use persia_engine::db::{Database, DatabaseOptions, ManualClock, SegmentIds};
use persia_engine::document::{Document, Value};
use persia_engine::merge::{MergeOptions, MergePolicy};
use persia_engine::schema::{
    AnalyzerRef, CollectionSchema, FieldKind, KeywordOptions, SchemaBuilder, TextOptions,
};
use persia_engine::wal::Durability;
use persia_storage::container::sim::SimFile;

/// Segments in the image: the harness's index in its 13-segment shape.
pub const SEGMENTS: usize = 13;
/// Documents in the image, about 80 MB of them with these words.
pub const DOCS: usize = 200_000;
/// Distinct body words; [`Rng::word`] skews towards the small ones, as a natural vocabulary does.
const VOCABULARY: u64 = 60_000;

/// The collection's schema, the harness's (`benches/compare`, `adapter-persia`).
pub fn schema() -> CollectionSchema {
    SchemaBuilder::new("docs")
        .field(
            "body",
            FieldKind::Text(
                TextOptions::default()
                    .analyzer(AnalyzerRef::builtin("en").unwrap())
                    .positions(true)
                    .k1(1.2)
                    .b(0.75),
            ),
        )
        .field(
            "category",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field("year", FieldKind::I64 { stored: true })
        .field("popularity", FieldKind::I64 { stored: true })
        .build()
        .unwrap()
}

/// The options every open of the image uses: a fixed clock and ids, and a policy that never merges the 13 segments
/// (the default would merge 8 of a size, SPEC §8.5).
pub fn options() -> DatabaseOptions {
    DatabaseOptions {
        clock: Arc::new(ManualClock::new(1_700_000_000_000_000)),
        segment_ids: SegmentIds::seeded(1),
        merge: MergeOptions {
            policy: MergePolicy {
                segments_per_merge: SEGMENTS + 1,
                ..MergePolicy::default()
            },
            ..MergeOptions::default()
        },
        ..DatabaseOptions::default()
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A word id, the least of three draws: small ids are frequent, large ones rare.
    fn word(&mut self) -> u64 {
        let a = self.next() % VOCABULARY;
        let b = self.next() % VOCABULARY;
        let c = self.next() % VOCABULARY;
        a.min(b).min(c)
    }
}

/// A word of 2 to 8 letters for `id` (below 16^4), so the term dictionaries' keys have natural lengths.
fn spell(mut id: u64, out: &mut String) {
    const SYLLABLES: [&str; 16] = [
        "ka", "lo", "mi", "ne", "ru", "sa", "ti", "vo", "be", "da", "fe", "go", "hu", "ji", "po",
        "ze",
    ];
    loop {
        out.push_str(SYLLABLES[usize::try_from(id % 16).unwrap()]);
        id /= 16;
        if id == 0 {
            break;
        }
    }
}

/// The image: [`DOCS`] documents of 4 to 15 words committed in [`SEGMENTS`] segments, nothing in the WAL. Its
/// bytes, so each bench opens its own copy.
pub fn image() -> Vec<u8> {
    let file = SimFile::new();
    let schema = schema();
    let id = |name| schema.field(name).unwrap().id();
    let (body, category, year, popularity) =
        (id("body"), id("category"), id("year"), id("popularity"));
    let mut db = Database::create_on(file.clone(), [1; 16], options()).unwrap();
    db.create_collection(schema.clone()).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let per_segment = DOCS.div_ceil(SEGMENTS);
    let mut batch = Vec::with_capacity(per_segment);
    for i in 0..DOCS {
        let len = 4 + rng.next() % 12;
        let mut text = String::new();
        for w in 0..len {
            if w > 0 {
                text.push(' ');
            }
            spell(rng.word(), &mut text);
        }
        batch.push(
            Document::new(format!("{i}"))
                .with(body, Value::String(text))
                .with(category, Value::String(format!("c{}", rng.next() % 40)))
                .with(
                    year,
                    Value::I64(1990 + i64::try_from(rng.next() % 35).unwrap()),
                )
                .with(
                    popularity,
                    Value::I64(i64::try_from(rng.next() % 100_000).unwrap()),
                ),
        );
        if batch.len() == per_segment || i + 1 == DOCS {
            db.put_batch("docs", &batch, Durability::Buffered).unwrap();
            db.commit().unwrap();
            batch.clear();
        }
    }
    assert_eq!(
        db.snapshot().collection("docs").unwrap().segments().len(),
        SEGMENTS
    );
    drop(db);
    let bytes = file.bytes();
    eprintln!(
        "open_fixture: {SEGMENTS} segments, {DOCS} documents, {} bytes",
        bytes.len()
    );
    bytes
}
