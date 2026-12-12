//! The facade's search against the engine's calls on the same snapshot (ROADMAP 15.2.9): one `term` and one `and`
//! query, top 10, over a collection of 50 000 synthetic documents committed in 13 segments (the segment count the
//! comparison harness's persia index had at the 200k tier). `Collection::search` and `Collection::search_json` (the
//! harness's exact request, `projection: "none"`, `relax: false`, and the same relaxed) are the whole calls; the
//! stages a whole call is made of are timed one by one on one held snapshot: taking the snapshot, lowering the
//! request, the engine's run of the lowered request (on the default pool and on the calling thread, relaxed and
//! not), the response assembly and its JSON; and the engine's own `search_with` (statistics, plan, execution) and
//! `search_relaxed` on that snapshot. Deterministic input (a fixed-seed generator), so runs compare. The test hooks
//! `with_snapshot`, `lower_for`, `engine_run_options` and `from_engine` exist for this bench.
//! Run: `cargo bench -p persia --bench search` (from the crate's package, outside the workspace: `--features test-hooks`).

// A bench: inputs are fixed. ADR-0026 (amended for ROADMAP 15.2.9): the counting allocator.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    unsafe_code
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};

use criterion::measurement::WallTime;
use criterion::{BatchSize, BenchmarkGroup, Criterion, criterion_group, criterion_main};
use persia::{
    Collection, Db, Document, Durability, FieldKind, KeywordOptions, OpenOptions, RelaxOptions,
    SchemaBuilder, SearchRequest, SearchResponse, TextOptions, Value,
};
use persia_engine::db::{CollectionSnapshot, Execution, SearchRequest as EngineRequest, Threads};
use persia_engine::query::{DefaultFields, QueryLimits};
use persia_engine::relax::RelaxPlan;
use persia_engine::search::{Projection, SearchPlan};

/// Documents, and the segments they are committed in (the engine bench's `search_fixed_cost` uses the same).
const DOCS: u64 = 50_000;
const SEGMENTS: u64 = 13;
/// Words `w0`.. `w199`, drawn skewed toward low numbers so lists range from long to short.
const VOCABULARY: u64 = 200;
/// The rows: the harness's `term` (one word) and `and` (two words, both required). `w3` is in about a third of
/// the documents and `w40` in a tenth (the skewed draw), so those two walk long lists; `w100` is in about 0.5% and
/// `w199` in about 20 documents of the 50 000, so `term_mid`, `term_rare` and `and_rare` leave the cost that does
/// not depend on the postings walked.
const ROWS: [(&str, &str); 5] = [
    ("term", "w3"),
    ("and", "w3 w40"),
    ("term_mid", "w100"),
    ("term_rare", "w199"),
    ("and_rare", "w3 w199"),
];

/// Allocations (and reallocations) by every thread of this process: a search on `Threads::Global` allocates on the
/// pool's threads too, so the count is process-wide, not per thread as in the allocation tests.
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

/// The system allocator, counting each allocation and reallocation (ADR-0026).
struct Counting;

// SAFETY: every method forwards to `System` with the caller's arguments, so `Counting` upholds `GlobalAlloc`'s
// contract exactly when `System` does; the counter is a static atomic, which never allocates or unwinds.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's `layout` is forwarded unchanged (non-zero size, per `GlobalAlloc::alloc`).
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as in `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator, that is from `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `ptr` came from `System` with `layout`; `new_size` is the caller's, valid per `GlobalAlloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations one call of `f` makes (the mean over `ROUNDS` calls after one warm-up call), printed as a line of
/// the bench output: criterion measures time alone. Its value is what the call allocates on every thread.
fn allocations_per_call(name: &str, mut f: impl FnMut()) {
    const ROUNDS: u64 = 200;
    f();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..ROUNDS {
        f();
    }
    let per_call = ALLOCATIONS.load(Ordering::Relaxed).saturating_sub(before) / ROUNDS;
    println!("allocations/call {name}: {per_call}");
}

/// xorshift64*: a fixed seed, so every run writes the same documents (the engine bench's generator).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn word(&mut self) -> u64 {
        let a = self.next() % VOCABULARY;
        let b = self.next() % VOCABULARY;
        a.min(b)
    }
}

/// Document `i`'s `at`: one second apart, from late 2023 (microseconds).
fn time(i: u64) -> i64 {
    1_700_000_000_000_000 + i64::try_from(i).unwrap() * 1_000_000
}

/// A database in a temporary directory holding the collection `bench` in [`SEGMENTS`] segments: the maintenance
/// thread is held (a test hook), so no merge changes the count, and the writes are buffered (the load is not what
/// is timed). The block cache is the default one.
fn fixture() -> (tempfile::TempDir, Db, Collection) {
    fixture_with(None)
}

/// [`fixture`] with a block cache of `cache` bytes (`None`: the default, SPEC §10.6).
fn fixture_with(cache: Option<u64>) -> (tempfile::TempDir, Db, Collection) {
    let dir = tempfile::tempdir().unwrap();
    let mut options = OpenOptions::new()
        .durability(Durability::Buffered)
        .hold_maintenance(true);
    if let Some(bytes) = cache {
        options = options.block_cache_bytes(bytes);
    }
    let db = options.open(dir.path().join("bench.persia")).unwrap();
    let schema = SchemaBuilder::new("bench")
        .field("body", FieldKind::Text(TextOptions::default()))
        .field("price", FieldKind::I64 { stored: true })
        .field("at", FieldKind::Datetime { stored: false })
        .field(
            "tag",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .build()
        .unwrap();
    let id = |name| schema.field(name).unwrap().id();
    let (body, price, tag, at) = (id("body"), id("price"), id("tag"), id("at"));
    let coll = db.create_collection(schema).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let per_segment = DOCS.div_ceil(SEGMENTS);
    let mut batch = Vec::new();
    for i in 0..DOCS {
        let len = 5 + rng.next() % 30;
        let text: Vec<String> = (0..len).map(|_| format!("w{}", rng.word())).collect();
        batch.push(
            Document::new(format!("d{i}"))
                .with(body, Value::String(text.join(" ")))
                .with(price, Value::I64(i64::try_from(rng.next() % 1000).unwrap()))
                .with(tag, Value::String(format!("t{}", rng.next() % 10)))
                .with(at, Value::Datetime(time(i))),
        );
        if (i + 1) % per_segment == 0 {
            coll.put_batch(&batch).unwrap();
            batch.clear();
            db.commit().unwrap();
        }
    }
    if !batch.is_empty() {
        coll.put_batch(&batch).unwrap();
        db.commit().unwrap();
    }
    (dir, db, coll)
}

/// The harness's request for `text` (`adapter-persia`, EQUIVALENCE.md): the id alone, `relax: false` for the exact
/// rows; `relaxed` leaves the collection's cascade on.
fn harness_json(text: &str, relaxed: bool) -> String {
    let relax = if relaxed { "" } else { r#", "relax": false"# };
    format!(r#"{{"q": "{text}", "limit": 10, "projection": "none"{relax}}}"#)
}

/// The group every bench of this file is in.
type Group<'a> = BenchmarkGroup<'a, WallTime>;

/// The whole calls of `row`: `Collection::search` of `relaxed` and `exact` (the Rust request, which has no
/// projection: it reads the 10 documents) and `Collection::search_json` of the harness's exact request.
fn whole_calls(
    group: &mut Group<'_>,
    coll: &Collection,
    row: &str,
    text: &str,
    relaxed: &SearchRequest,
    exact: &SearchRequest,
) {
    for (name, request) in [("relaxed", relaxed), ("off", exact)] {
        let id = format!("facade_vs_engine/{row}/collection_search/{name}");
        allocations_per_call(&id, || {
            black_box(coll.search(request).unwrap());
        });
        group.bench_function(format!("{row}/collection_search/{name}"), |b| {
            b.iter(|| black_box(coll.search(request).unwrap()));
        });
        let json = harness_json(text, name == "relaxed");
        let id = format!("facade_vs_engine/{row}/collection_search_json/{name}");
        allocations_per_call(&id, || {
            black_box(coll.search_json(&json).unwrap());
        });
        group.bench_function(format!("{row}/collection_search_json/{name}"), |b| {
            b.iter(|| black_box(coll.search_json(&json).unwrap()));
        });
    }
}

/// The stages of a whole call on one held `snapshot`: lowering the request, the engine's run of the lowered
/// request (on the default pool and on the calling thread, relaxed and not), the response assembly and its JSON.
fn stages(
    group: &mut Group<'_>,
    coll: &Collection,
    snapshot: &CollectionSnapshot,
    row: &str,
    relaxed: &SearchRequest,
    exact: &SearchRequest,
) {
    let schema = snapshot.schema();
    group.bench_function(format!("{row}/stage/lower"), |b| {
        b.iter(|| black_box(exact.lower_for(schema).unwrap()));
    });
    let lowered_off = exact.lower_for(schema).unwrap();
    let lowered_relaxed = relaxed.lower_for(schema).unwrap();
    let global = coll.engine_run_options();
    let current = coll.engine_run_options().threads(Threads::Current);
    for (threads, run) in [("global", &global), ("current", &current)] {
        for (name, lowered) in [("relaxed", &lowered_relaxed), ("off", &lowered_off)] {
            group.bench_function(format!("{row}/stage/engine_run/{threads}/{name}"), |b| {
                b.iter(|| black_box(lowered.run(snapshot, run).unwrap()));
            });
        }
    }
    group.bench_function(format!("{row}/stage/response"), |b| {
        b.iter_batched(
            || lowered_off.run(snapshot, &global).unwrap(),
            |ran| black_box(SearchResponse::from_engine(ran, snapshot.shared_schema()).unwrap()),
            BatchSize::SmallInput,
        );
    });
    let response = SearchResponse::from_engine(
        lowered_off.run(snapshot, &global).unwrap(),
        snapshot.shared_schema(),
    )
    .unwrap();
    group.bench_function(format!("{row}/stage/to_json"), |b| {
        b.iter(|| black_box(response.to_json().unwrap()));
    });
}

/// The engine's own calls on `snapshot`, what `stage/engine_run` is made of: `search_with` with the statistics
/// and the plan built per call (a `relax: false` request), and `search_relaxed`, on the pool and on the calling
/// thread.
fn engine_calls(group: &mut Group<'_>, snapshot: &CollectionSnapshot, row: &str, text: &str) {
    let schema = snapshot.schema();
    let memtable = snapshot.memtable();
    let views = snapshot.views(&memtable).unwrap();
    let compiled =
        snapshot
            .compiler()
            .compile(text, &DefaultFields::all(schema), &QueryLimits::default());
    let request = EngineRequest {
        limit: 10,
        projection: Projection::None,
        ..EngineRequest::default()
    };
    let relax = RelaxPlan::new(schema.relaxation(), &RelaxOptions::default()).unwrap();
    let relax_off = RelaxPlan::new(schema.relaxation(), &RelaxOptions::disabled()).unwrap();
    for (threads, t) in [("current", Threads::Current), ("global", Threads::Global)] {
        let exec = Execution::default().threads(t);
        let search_with = || {
            let stats = snapshot.search_statistics(&memtable);
            let plan =
                SearchPlan::with_terms(compiled.query(), schema, &stats, &exec.terms(&views))
                    .unwrap();
            black_box(views.search_with(&plan, &request, &exec).unwrap())
        };
        let id = format!("facade_vs_engine/{row}/engine_search_with/{threads}");
        allocations_per_call(&id, || {
            search_with();
        });
        group.bench_function(format!("{row}/engine_search_with/{threads}"), |b| {
            b.iter(search_with);
        });
        for (name, plan) in [("relaxed", &relax), ("off", &relax_off)] {
            let search_relaxed = || {
                black_box(
                    views
                        .search_relaxed(&compiled, &request, plan, &exec)
                        .unwrap(),
                )
            };
            let id = format!("facade_vs_engine/{row}/engine_search_relaxed/{threads}/{name}");
            allocations_per_call(&id, || {
                search_relaxed();
            });
            group.bench_function(
                format!("{row}/engine_search_relaxed/{threads}/{name}"),
                |b| {
                    b.iter(search_relaxed);
                },
            );
        }
    }
}

fn facade_vs_engine(c: &mut Criterion) {
    let (_dir, _db, coll) = fixture();
    let segments = coll.with_snapshot(|s| s.segments().len()).unwrap();
    assert_eq!(segments, usize::try_from(SEGMENTS).unwrap());
    let off = RelaxOptions {
        enabled: Some(false),
        ..RelaxOptions::default()
    };
    let mut group = c.benchmark_group("facade_vs_engine");
    for (row, text) in ROWS {
        let relaxed = SearchRequest::new(text).limit(10);
        let exact = SearchRequest::new(text).limit(10).relax(off.clone());
        whole_calls(&mut group, &coll, row, text, &relaxed, &exact);
        // Taking the snapshot is the first stage, timed on its own; the others run on one held snapshot.
        group.bench_function(format!("{row}/stage/snapshot"), |b| {
            b.iter(|| black_box(coll.with_snapshot(|s| s.segments().len()).unwrap()));
        });
        coll.with_snapshot(|snapshot| {
            stages(&mut group, &coll, snapshot, row, &relaxed, &exact);
            engine_calls(&mut group, snapshot, row, text);
        })
        .unwrap();
    }
    group.finish();
}

/// The harness's exact request with `projection` in place of `none`.
fn projection_json(text: &str, projection: &str) -> String {
    format!(r#"{{"q": "{text}", "limit": 10, "projection": "{projection}", "relax": false}}"#)
}

/// ROADMAP 15.2.20: the whole call of the harness's exact request with the projection `none` against `all`, on the
/// default block cache and on none (`block_cache_bytes(0)`: every read decodes its block, which is what a store
/// larger than the cache pays on the 200k tier, `docs/perf/2026-11-30-root-profile.md`).
fn facade_projection(c: &mut Criterion) {
    let mut group = c.benchmark_group("facade_projection");
    for (cache, bytes) in [("cache", None), ("no_cache", Some(0))] {
        let (_dir, _db, coll) = fixture_with(bytes);
        for (row, text) in ROWS {
            for projection in ["none", "all"] {
                let json = projection_json(text, projection);
                group.bench_function(format!("{cache}/{row}/{projection}"), |b| {
                    b.iter(|| black_box(coll.search_json(&json).unwrap()));
                });
            }
        }
    }
    group.finish();
}

criterion_group!(benches, facade_vs_engine, facade_projection);
criterion_main!(benches);
