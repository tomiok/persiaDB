# Root profile of `term` and `and` at the 200k tier (ROADMAP 15.2.9, performance batch 1 root session)

Status: finding with a profiler, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12).
Every number names its run id or bench id; nothing here is a product claim. Measure and profile only: no engine
code was changed in this session.

The eligible comparison run of this head is `2026-11-30-200k-7f3fdd271b5b` (`docs/benchmarks/compare-2026-11-30-200k.md`,
results SHA-256 `07fec6906c613b61782668bcd17d812004fb637e7b320611ab848544105af342`); persia at
`7f3fdd271b5b3ef9fb02e0a6a020f26d862bddd3` (`origin/main`), which carries 15.2.10's calling-thread threshold and
15.2.19's block scoring. The profile is of the harness's persia adapter on that run's own trial configuration.
Machine: AMD Ryzen 5 3600 (6 cores, 12 threads), governor `performance`, `kernel.perf_event_paranoid = 1`, rustc
1.99.0, Linux 7.0.0-31, perf 7.0.14, inferno (`inferno-collapse-perf`, `inferno-flamegraph`).

## 1. The rows against Tantivy (run `2026-11-30-200k-7f3fdd271b5b`, warm, median of 5 measured repetitions, range in parentheses)

| Row | persia p50 ms | Tantivy p50 ms | p50 ratio | persia p99 ms | Tantivy p99 ms | p99 ratio | area 1 exit (3x p50 and p99) |
|---|---|---|---|---|---|---|---|
| `term` | 0.445 (0.443–0.456) | 0.085 (0.084–0.087) | **5.2x** | 0.712 (0.696–0.730) | 0.124 (0.123–0.125) | **5.7x** | not met |
| `and` | 0.361 (0.359–0.378) | 0.078 (0.078–0.080) | **4.6x** | 0.822 (0.807–0.867) | 0.227 (0.222–0.252) | **3.6x** | not met |

Area 1's exit is not met on any of the four numbers. DECISION.md's 2x go line is untouched (its verdict on this
run, provisional at the 200k tier: `term` no-go at 5.74x, `and` in-between at 3.62x). Against the ineligible
context run of the day before (`2026-11-29-200k-a73e04e38fef`, governor `schedutil`, persia before 15.2.10 and
15.2.19: `term` 0.729 / 2.345, `and` 0.502 / 1.329), this head reads `term` p50 −39 %, p99 −70 %, `and` p50 −28 %,
p99 −38 %; a cross-run reading with one ineligible side, so a direction, not a measurement.

## 2. Method and the perf command lines

The index: `benches/compare/data/work/profile-persia`, built by `adapter-persia trial` from the run's own
`results/raw/2026-11-30-200k-7f3fdd271b5b/rep5-try0-persia.config.json` with `correctness_only: true` (6 segments,
81 739 400 bytes, the size every repetition of the run reports; correctness pass green). The process profiled:
`adapter-persia profile --dir data/work/profile-persia --queries data/msmarco/200k/queries-1.jsonl --kinds <row>
--passes 100 --warmup-passes 2`: the harness's exact request (`{"q", "limit": 10, "projection": "none", "relax":
false}`) over the row's 200 queries, warm, 20 000 timed queries per row. Its latencies are context (the subcommand
says so), and they reproduce the run's rows: under `perf stat` (no record) `term` p50 0.470 / p99 0.788 ms, `and`
0.367 / 0.865; under `perf record` of the frame-pointer build `term` 0.458 / 0.766, `and` 0.368 / 0.860.

1. **First attempt, the run's own binary (discarded for stacks, kept as a cross-check).**
   `perf record -F 2000 -g --call-graph dwarf,16384 -D 1000 -o perf-term.data -- ./target/release/adapter-persia profile … --kinds term`
   (and `and`). perf's libdw unwinder returned stacks of 2–3 frames for this binary (`benches/compare`'s release
   profile is `debug = "line-tables-only"`, no frame pointers), so the inclusive view was unusable; its **self**
   list agrees with the frame-pointer build's below (`ZSTD_decompressSequences` 15.2 % / 16.6 %, `score_block`
   3.6 %, `crc32c` 3.3 % / 7.0 %, rayon's `steal` and `find_work` 2.4 % / 1.6 %).
2. **`perf stat`, the run's own binary, no record.**
   `perf stat -e task-clock,context-switches,cpu-migrations,instructions,cycles -- ./target/release/adapter-persia profile … --kinds <row>` (§3).
3. **Frame-pointer build of the adapter, same source, separate target directory** (a profiling build, not the
   run's binary; its rows above are within the record's overhead of the run's):
   `RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=benches/compare/target-fp cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia`.
4. **The profiles this finding reads.**
   `perf record -F 2000 -g -D 1000 -o perf-term-fp.data -- ./target-fp/release/adapter-persia profile … --kinds term --passes 100 --warmup-passes 2`
   (61 491 samples, 77.4 G cycles) and the same for `and` (33 028 samples, 52.0 G cycles). `-D 1000` skips the
   first second (the open and the two warm-up passes), so about 18 700 of the 20 000 timed queries are sampled.
   A `--call-graph dwarf` record of the same build was taken too and discarded for the same reason as attempt 1.
5. **Collapse and flamegraphs.** `perf script -i perf-<row>-fp.data --no-inline | inferno-collapse-perf > <row>-fp.collapsed`;
   `inferno-flamegraph --countname cycles --minwidth 0.2 <row>-fp.collapsed > docs/perf/2026-11-30-root-profile-<row>.svg`
   (`docs/perf/2026-11-30-root-profile-term.svg`, `docs/perf/2026-11-30-root-profile-and.svg`).
6. **Numbers.** Inclusive share of a frame = the samples of every collapsed stack containing it, over all samples
   (an `awk` over the collapsed file); per thread: `perf script -F tid,period`; self time: `perf report
   --no-children --sort sym -g none`.

**Symbol resolution.** User-space symbols come from the adapter binary (Rust names demangled by perf) and the
system libc; `--no-inline`, so an inlined callee is counted in the frame it was inlined into (`decompress_block`,
`decode_block` and `read_block` appear where they were not inlined, under `Stream::block`'s closure). Kernel
addresses are unresolved (`kptr_restrict = 1`, no root): they print as `[unknown]` and all sit under `syscall`, so
they are counted here as "kernel". zstd's C code has no frame pointer, so a sample inside `ZSTD_*` can lose its
chain: 4.5 % (`term`) / 3.4 % (`and`) of the samples have a root other than the main thread's `_start` or a worker's
`clone3`; the inclusive shares that contain zstd (the block decodes of §4) are therefore lower bounds by up to that
much. Shares are of **CPU samples of the whole process** (the calling thread and rayon's 12 workers), which is why
§4 converts the calling thread's share to the row's latency separately.

## 3. What `perf stat` says before any stack (the run's own binary, 20 400 queries each)

| Row | elapsed s | task-clock s (user / sys) | cycles | instructions | context switches | migrations | CPU per query | context switches per query |
|---|---|---|---|---|---|---|---|---|
| `term` | 9.73 | 24.24 (14.43 / **9.97**) | 90.4 G | 136.2 G | **664 840** | 12 476 | 1.19 ms for a 0.467 ms mean latency (2.5 cores) | **32.6** |
| `and` | 8.46 | 16.69 (11.43 / **5.38**) | 62.8 G | 102.7 G | 388 763 | 5 707 | 0.82 ms for a 0.406 ms mean latency (2.0 cores) | 19.1 |

41 % (`term`) / 32 % (`and`) of the CPU time is in the kernel, and a query costs 33 / 19 context switches: the
shared pool's wake-ups and sleeps (§4 cost 2). `cycles / task-clock` gives 3.73 / 3.76 GHz, the rate used below to
turn the calling thread's cycles into milliseconds.

## 4. The top five inclusive costs

Per thread, `term`: the calling thread holds 32.5 % of the cycles, the 12 workers 66.6 % (one 9.8 %, five 6.6–6.7 %,
six 3.2–5.8 %), the maintenance thread 0.05 %; `and`: 45.7 % / 54.0 % / 0.06 %. The calling thread's cycles per
sampled query (25.2 G / 18 700 for `term`, 23.8 G / 18 700 for `and`) are **1.35 M / 1.27 M**, i.e. about 0.36 /
0.34 ms of CPU at 3.7 GHz for a 0.46 / 0.41 ms query: the calling thread is busy for roughly three quarters of a
query's latency and waits for the pool for the rest (less in `and`, where the cheapest clause's `df` keeps most
queries on the calling thread).

| # | Cost | `term` (% of all CPU samples) | `and` | Where it falls | What is inside |
|---|---|---|---|---|---|
| 1 | **The page's document rows**: `CollectionViews::page_hits` → `Segment::document` → `Segment::record` → `store::record` → `Stream::block` → `BlockCache::get_item` (a miss) → `BlockReader::read_block` → zstd + CRC32C | **22.3 %** (81 % of the calling thread's time inside `search_json`; about **0.22–0.25 ms of the 0.46 ms**, half the row's latency) | **24.7 %** (about 0.16–0.18 ms of 0.41 ms, 40 %) | `crates/persia-engine/src/db/search.rs` (`page_hits`), `crates/persia-engine/src/segment/read.rs` (`document`, `record`), `segment/read/store.rs`, `segment/read/stream.rs`, `segment/read/cache.rs`, `crates/persia-format/src/block.rs` (`BlockReader::read_block`), `crates/persia-format/src/compress.rs` | The request says `projection: "none"`, which returns the id and the blob reference only (SPEC §7.5.1), yet every hit of the page reads its whole `DocStore` row (`Segment::document`, then `Projection::apply` drops the fields): a 16 KiB zstd block decoded and CRC-checked per hit, 10 hits per query, serial, on the calling thread, after the views finished. 96.9 % of `page_hits` is `Segment::record`, 1.9 % the CBOR decode. The 8 MiB block cache cannot hold the 81 MB index's store, so a warm run misses (the first attempt's self list: `ZSTD_decompressSequences` alone is 15 % of all samples) |
| 2 | **The pool's idle loop and its syscalls**: rayon's `WorkerThread::wait_until_cold` outside any view's work (`find_work` and `steal` spinning, `Sleep::sleep` → `futex`), plus the calling thread's `in_worker_cold` latch | **40.2 %** (kernel 22.8 %, spinning 7.2 %, `Sleep::sleep` 3.9 %, the rest crossbeam's epoch and deque) | **27.2 %** (kernel 15.4 %, spinning 4.7 %, sleep 2.5 %) | `rayon_core` (a dependency), driven from `crates/persia-engine/src/db/exec.rs` (`Execution::run`: `views.par_iter().map(task).collect()` on `Threads::Global`) and `db/views.rs` (`CollectionViews::collect`) | CPU, not latency: 12 workers for 6 views, each query wakes the pool and puts it back to sleep (33 context switches per query, 41 % of the CPU time in the kernel, §3). The calling thread, a non-worker, blocks on a latch while the workers run (its own `CollectionViews::collect` share is 3.8 % in `term`: the injection, the merge of 6 view results, the wake-up). The latency it costs is the wake-up of the last view and the calling thread's own wake, bounded by the ~60 µs dispatch cost 15.2.9 measured; the CPU it burns is what a loaded server would pay |
| 3 | **Matching and scoring inside the views**: `collect_where` (under the `ViewWatch` wrapper) | **17.2 %** (`WordMatcher::next` 4.8 %, of which `Postings::load_block` 3.5 %; `score_block` 8.1 %; `load_freqs` 2.7 %; `bounded_norm` / `NormsCursor` 1.6 %; `TopK::push` 1.8 %) | **23.8 %** (`Conjunction::next` 17.9 %: `Postings::advance` 13.1 %, `load_block` 7.8 %, skip `entry` 3.6 %, `read_postings_block` 1.9 %; `Conjunction::score` 5.3 %, of which `load_freqs` 4.0 %) | `crates/persia-engine/src/search.rs` (`collect_where`), `search/word.rs`, `search/boolean.rs`, `segment/read/postings.rs`, `search/top_k.rs`, `segment/read/columns.rs` | The engine's own work, on the workers (`term`) or the calling thread (`and`). `term` after 15.2.19: scoring is 8 % of the process, the postings walk 5 %. `and`: the leapfrog decodes 70 % of its terms' blocks to score 0.6 % of the postings (15.2.18's counters), so `advance` and `load_block` lead; the matched documents' frequency runs (`load_freqs`) are a further 4 % |
| 4 | **Block decodes of the postings and term-info sections** (zstd + CRC32C of framed blocks a warm cache should hold): the decode owner is `postings::` or `terms::` | **6.1 %** (postings 3.8 %, term info 2.3 %; `crc32c` 2.8 % in all) | **14.4 %** (postings 8.2 %, term info 6.2 %; `crc32c` 6.1 % in all) | `segment/read/postings.rs` (`load_block`, `load_freqs`), `segment/read/terms.rs` (`InfoReader::info`), `view.rs` (`SegmentView::postings`), `segment/read/cache.rs` (`DEFAULT_CAPACITY` 8 MiB), `crates/persia-format/src/block.rs` | 200 queries touch a bounded set of frames, and a 100-pass run is warm, yet they decode again: the store's blocks (cost 1) and the postings' evict each other in 8 MiB. The term-info decode is paid per term per view at matcher build (`SearchPlan::matcher_with` → `build` → `word_matcher` → `SegmentView::postings` → `InfoReader::info`: 68 % / 73 % of `word_matcher`, which is 3.8 % / 9.4 % of all; `FstRef::get` 0.3 % / 1.0 %) |
| 5 | **The rest of a call**: matcher build minus its decodes, plan and compile, the block cache's bookkeeping, allocation, the facade | **about 6 %** (`word_matcher` minus `info` 1.2 %; `with_terms` + `QueryCompiler` 0.5 %; cache `Key` hashing 1.1 % + `lock_contended` 0.7 %; `malloc` 1.4 %; `memset` of decode buffers 0.9 %; `persia::search::response` 0.7 %, `from_json` 0.1 %, drop glue 0.4 %) | **about 10 %** (2.5 %; 1.2 %; 1.8 % + 1.2 %; 1.8 %; 1.0 %; 0.6 %, 0.1 %, 0.6 %) | `search/plan.rs`, `query/compile.rs`, `segment/read/cache.rs`, `crates/persia/src/search.rs` | The facade's per-call work, cost #3 of `docs/perf/2026-11-29-term-and.md`, is 1.2 % / 1.3 % of the process here: nothing to do. The cache's SipHash key and its one mutex are 1.8 % / 3.0 %, worth a look only after costs 1 and 4 change what the cache is asked |

Read together: costs 1 and 4 are the same mechanism, framed blocks decoded again on a warm index because the request
reads a section it does not need (the store) through a cache sized far below the index; cost 2 is the pool's CPU
price of running one query at a time with 12 workers; cost 3 is the engine's real work, 17–24 % of the process.
The relaxation orchestration (`relaxed` 0.02 % / 0.06 %), snapshot acquisition and statistics (0.07 %) and the
request parse (0.1 %) are not costs of these rows; the fixed cost 15.2.9 named (the dispatch of short views on
the pool) is gone from `and` (most of its queries run on the calling thread now) and bounded on `term`.

## 5. Actionables, ranked

1. **`projection: "none"` reads the id and the blob reference, not the `DocStore` row** (cost 1: 22.3 % / 24.7 % of
   the CPU samples, about half of `term`'s latency and 40 % of `and`'s, all on the calling thread). `page_hits`
   takes a reader of the `IdList` and `BlobRefs` record arrays (SPEC §5.3.6: `doc_count` records each, in docid
   order, tiny beside the store and cacheable) when the projection is `none`, and the memtable view the same;
   `Segment::document` and `Projection::apply` stay for `all` and a list. Hits, scores and the response are
   unchanged (SPEC §7.5.1 already defines `none` as the id and the blob reference). **Expected gain** (run
   `2026-11-30-200k-7f3fdd271b5b` as the before): `term` p50 0.445 → about 0.22–0.25 ms (5.2x → about 2.7–2.9x),
   p99 0.712 → about 0.47–0.50 (5.7x → about 3.8–4.0x; the fixed ~0.22 ms leaves a long-list query's walk); `and`
   p50 0.361 → about 0.19–0.21 (4.6x → about 2.5–2.7x), p99 0.822 → about 0.64–0.66 (3.6x → about 2.8–2.9x). Not
   enough alone for `term`'s p99 within 3x. Files: `crates/persia-engine/src/db/search.rs` (`page_hits`),
   `segment/read.rs` (a sibling of `document` reading `IdList` and `BlobRefs`), `memtable/view.rs`, `view.rs`,
   `search/request/response.rs`; tests beside them, the differential suite unchanged. ROADMAP 15.2.20.
2. **The block cache's default from measurements** (cost 4, and what is left of cost 1 for a projection that does
   read rows: 6.1 % / 14.4 % of the samples plus `crc32c`): measure the hit rate against the capacity with
   `Db::block_cache_stats` on the 200k index over the harness's rows (8, 32, 64, 128 MiB, and the index size), the
   same on the 500k tier, and pick the default 15.2.4 owns (SPEC §10.6 says the 8 MiB is "not a measured one").
   **Expected gain**: the postings and term-info decodes gone from a warm run: about 5 % (`term`) / 12–15 % (`and`)
   of CPU, and for `and` up to ~0.03 ms of the calling thread's time per query (the 6.9 % of term-info decodes at
   matcher build run there). Files: `crates/persia-engine/src/segment/read/cache.rs` (`DEFAULT_CAPACITY`),
   `crates/persia/src/options.rs` (`block_cache_bytes`), SPEC §10.6, `docs/benchmarks.md`. ROADMAP 15.2.21 (its
   measurement), 15.2.4 (the default).
3. **Re-fit `CALLING_THREAD_WORK` after 15.2.19, and let the calling thread run a view** (cost 2's latency part):
   the 1 500-posting threshold was fitted at 59 ns per posting; block scoring reads 19 ns, so the crossing moved
   (the median `term` query, `df` about 2 000–5 000 over 6 views, likely sits below it now and pays the ~60 µs
   dispatch for nothing). Re-fit on `search_fixed_cost_fit` with the shipped scorer; and when the pool is used,
   run one view on the calling thread instead of sleeping on rayon's latch (one wake-up pair fewer per query).
   **Expected gain**: up to ~60 µs on the median `term` query (about 10–15 % of p50 after actionable 1), nothing
   on p99; fewer context switches. Files: `crates/persia-engine/src/db/exec.rs` (`CALLING_THREAD_WORK`,
   `Execution::run`), `search/plan.rs` (the estimate), `benches/search.rs`. SPEC §7.3's sentence names no
   number, so no SPEC change for the re-fit; running a view on the caller under `Threads::Global` is within its
   "the engine's threshold" wording. ROADMAP 15.2.22.
4. **The pool's idle CPU under load** (cost 2's CPU part: 40 % / 27 % of the process's samples, 41 % / 32 % of the
   CPU time in the kernel, 33 / 19 context switches per query): one query at a time wakes 12 workers for 6 views.
   Measure queries/s and CPU per query at concurrency 1, 4, 12 on the 200k index with the pool at 2, 4, 6
   (physical cores) and 12 threads, and decide the default of `Threads::Global`'s pool size (today rayon's
   global pool, one thread per logical CPU) and whether a view's job should spin at all. **Expected gain**: none on
   the latency rows; the CPU per query (1.19 ms for a 0.47 ms `term` query) is what a server's throughput pays,
   so the number is the server's. Files: `crates/persia-engine/src/db/exec.rs` (`Threads`, `Pool`),
   `crates/persia/src/options.rs`. ROADMAP 15.2.23.
5. **One term-info lookup per term per view** (part of cost 4 and 5: `InfoReader::info` 2.6 % / 6.9 %, `word_matcher`
   3.8 % / 9.4 %): a term's `df` is read at plan time from the statistics and its info again at matcher build in
   each view (`SegmentView::postings` → `InfoReader::info`, plus an `FstRef::get`), and the matcher build allocates
   per view; carry the per-view term info from the plan's lookup (or the statistics' cache) into the matcher.
   **Expected gain**: 2–5 % of `and`'s CPU, less of `term`'s, most of it on the calling thread for `and`. Files:
   `crates/persia-engine/src/search/plan.rs`, `view.rs`, `segment/read/terms.rs`, `stats.rs`. ROADMAP 15.2.24.

Not proposed: the facade's per-call work (1.2 % / 1.3 %); SIMD unpacking (`read_postings_block` 0.9 % / 1.9 % self,
15.2.1); a change to the leapfrog's block decodes in `and` (13 % of its samples: a block must be decoded to test
membership, and the skip entry is already read first; 15.2.18 found the same); the relaxation orchestration
(0.02 % / 0.06 %).

## 6. What stays open

- 15.2.7 (`search_relaxed/l0` against `plain`, 1–2 %): not taken in this session (no microbench ran); one `perf stat`
  instruction count of the two benches decides it.
- The 500k tier of 15.2.8 did not run in this session (the root profile's scope was the 200k row and this
  profile); it is a session of its own on the same pins.
- The `and` row's p99 (0.822 ms, 3.6x) against its p50 (0.361): the long-list conjunctions; the counters of
  15.2.18 on the 200k index attribute them to decoded blocks, and actionables 1 and 2 cut the fixed part only.
