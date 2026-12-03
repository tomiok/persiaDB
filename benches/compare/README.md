# Comparison harness: persia, Tantivy, Meilisearch

> **Internal, single desktop, not publishable.** This harness feeds one internal decision
> ([DECISION.md](./DECISION.md)). Nothing it produces is a claim. BENCHMARKS.md §1 and §12 forbid publishing
> search benchmarks before M0–M15 are complete, and MS MARCO's terms add their own limit
> ([datasets/MANIFEST.md](./datasets/MANIFEST.md)). Every results file and every report carries this label.

It builds the tooling of ROADMAP 15.1.1–15.1.4 for that decision: datasets, workloads, an embedded runner, and the
equivalence configuration, with adapters for three engines. The methodology is [BENCHMARKS.md](../../BENCHMARKS.md).
This README is the internal protocol derived from it, and says where it is lighter (below).

## Layout

```text
benches/compare/            its own Cargo workspace, like fuzz/ (Tantivy is a program under test, never a product dependency)
  DECISION.md               go / no-go rules, written before any measurement; `compare verdict` reads its toml block
  EQUIVALENCE.md            shared analyzer, durability and segment parity, row mapping, the knob table
  datasets/                 MANIFEST.md (sources, licenses, pins), fetch.sh, checksums/<tier>.sha256
  docker-compose.meilisearch.yml
  crates/compare-core       adapter trait, corpus/query formats, generator, correctness pass, stats, env, verdict
  crates/compare            the driver: prepare, gen-queries, run, verdict, report, env, smoke
  crates/adapter-persia     persia embedded (path dependency on this checkout)
  crates/adapter-tantivy    tantivy =0.27.0
  crates/adapter-meilisearch  Meilisearch v1.58.0 over HTTP (pinned image digest)
  data/  results/  target/  git-ignored: corpora, indexes, results
```

Each engine is its own binary (`adapter-<engine>`). The driver starts them one at a time, so no process links two
engines and each process's peak RSS is that engine's. The adapter trait (`compare_core::engine::Engine`) has
`index`, `commit`, `search`, `size_on_disk` and `open_cold`, plus what the correctness pass needs (`doc_count`,
`fetch_body`) and the segment-parity step (`prepare_queries`).

## One command

From the repository root:

```sh
just compare-data --accept-msmarco-terms   # once: fetch, verify SHA-256, split into tiers, generate queries, check pins
just compare 200k                          # build, run the protocol on a tier (persia, tantivy), print the verdict
```

`just compare 500k` is the decision tier. `just compare 1m "persia,tantivy" --rss-from results/<500k run>.json`
runs only if the RAM gate passes (below). Add Meilisearch with
`docker compose -f benches/compare/docker-compose.meilisearch.yml up -d`, then
`just compare 500k persia,tantivy,meilisearch`.

The steps by hand, from `benches/compare/`:

```sh
cargo build --release --workspace && (cd ../.. && cargo build --release -p persia-cli)
./datasets/fetch.sh --accept-msmarco-terms
./target/release/compare prepare --tiers 200k,500k,1m
./target/release/compare gen-queries --corpus data/msmarco/200k/corpus.jsonl --out data/msmarco/200k/queries-1.jsonl
./target/release/compare run --tier 200k                # writes results/<run-id>.json and results/raw/<run-id>/
./target/release/compare verdict results/<run-id>.json  # go / no-go / in-between per DECISION.md, with the numbers
./target/release/compare report results/<run-id>.json   # every row as markdown, losses included
./target/release/compare env                            # the environment block alone
./target/release/compare smoke persia                   # one adapter on the built-in tiny corpus (also: tantivy, meilisearch)
```

`compare smoke-tier` writes the tiny corpus as a tier, so the whole driver can be exercised in seconds
(`compare run --tier smoke --data data --checksums data/smoke/checksums.sha256 --allow-noisy`). Its numbers mean
nothing.

## Run protocol

What `compare run` enforces, in order:

1. **Pins.** The tier's `corpus.jsonl`, `relevance.jsonl` and query file must match
   `datasets/checksums/<tier>.sha256`, or the run refuses to start (BENCHMARKS.md §6.5). Engine pins: persia's git
   SHA (with `-dirty` when a tracked file differs, docs included, and the differing paths in `env.dirty_paths`, so a
   docs edit reads apart from a code change), Tantivy `=0.27.0` in `Cargo.toml`, the Meilisearch image digest.
2. **Quiet machine.** Before the tier and before every repetition set, the 1-minute load average must be below
   1.0 (`--max-load`) and no `cargo`, `rustc`, `clippy-driver`, `rust-analyzer` or other adapter may be running.
   The driver waits up to `--quiet-wait` seconds, then refuses. `--allow-noisy` runs anyway and marks the results
   ineligible.
3. **Performance governor.** Set it yourself before a run. The harness needs no root and never changes it:
   `sudo cpupower frequency-set -g performance`. The governor of every CPU is recorded as found. Anything but
   `performance` makes the results ineligible for a verdict. Turbo is recorded (`cpufreq/boost`) and the same for
   every engine, because one session runs them all.
4. **Correctness pass first** (BENCHMARKS.md §3.2 layer 2). Each engine indexes the tier and must report every
   document, return each of the 64 planted documents as the only hit of its token, and give back 100 sampled
   stored bodies byte for byte. A failure stops the run before any timing. The same check repeats on every
   repetition's index before its queries are timed. This pass also reads persia's segment count, the target of
   Tantivy's parity merge (EQUIVALENCE.md).
5. **Warm-up repetition discarded.** Repetition 0 runs every engine once. It is kept in the record and left out of
   the summary.
6. **At least 5 measured repetitions** (`--reps`, default 5), the **engine order rotated** each time (persia,
   tantivy; then tantivy, persia; …). Each repetition is a new process per engine:
   - bulk load in batches of `--batch` (10,000) documents, one durable commit per batch, timed inside the engine
     calls only;
   - segment parity, then the correctness check;
   - close, index size, OS page-cache eviction of the index files, **cold open** (timed) and first query;
   - the **cold rows**: the first pass over the query set after the cold open (BENCHMARKS.md §3.8);
   - `--warmup-passes` (1) untimed passes, then `--passes` (5) timed passes: the **warm rows**;
   - relaxation quality on the typo and over-constrained rows, and relevance on the 6,980 judged queries;
   - peak RSS (`VmHWM`) over the load and over the queries; for Meilisearch, the container's cgroup `memory.peak`.
7. **Disturbed repetition sets are discarded whole and logged.** A set is disturbed when, during any of its
   trials, other processes used more than `--max-other-cores` (0.5) cores on average, or a CPU sensor read above
   `--max-temp` (90 °C). The CPU count is system busy time minus the adapter's own CPU and the container's. This
   machine exposes no throttle counters (AMD, no `thermal_throttle` in sysfs), so temperature is the heat signal.
   The set is run again, up to `--max-retries` (3) times, then the run stops. Kernel writeback threads serving an
   engine's fsyncs count as "other", which only matters on very short trials. The discarded sets stay in the
   results file (`discards`). The best run is never picked.
8. **Median and range.** Every metric is summarized over the measured repetitions as the median with min–max. The
   verdict compares medians. `compare report` prints every row, losses and `unsupported` rows included.

**Cold condition.** Page-cache eviction is `dd iflag=nocache count=0` per index file, which is
`posix_fadvise(DONTNEED)`: no root needed, clean pages only, and the files are closed first.
`/proc/sys/vm/drop_caches` needs root and is not used. Residency after the eviction is not verified, and the
results say so (`open_cold.cache_drop.verified: false`). Meilisearch's cold open restarts its container.

**RAM gate for 1M.** The 1m tier runs only with `--rss-from <500k results>`, and only when twice the largest 500k
peak RSS (Meilisearch container included) stays under 70% of RAM. Otherwise it stops with "skipped: RAM" and the
numbers.

### Where this is lighter than BENCHMARKS.md

The internal protocol differs from the publication protocol in ways that make it unpublishable even after M15.
Each one is stated here, so nobody reads a result as more than it is:

- 5 repetitions × 5 passes, median and range, not ≥ 30 trials with a 95% bootstrap interval (§3.10).
- One desktop, page-cache eviction without verification, no isolation beyond the quiet check (§9).
- No vendor ask (§3.7): defaults plus the equivalence settings of EQUIVALENCE.md.
- Embedded only for the decision. Persia's server mode is not covered (ROADMAP 15.1.3 names it). Meilisearch is
  server-against-embedded and appears only under the §4.3 caption.
- A subset of the §7.1 catalog: `index.bulk`, `query.term` / `bool` (AND, OR) / `phrase` / `filtered` / `sorted`
  / `facet` / `typo` / `relax` (over-constrained), `open.cold`, `size.bytes`, `mem.rss`, relevance.

## Results

`results/<run-id>.json` is a `RunResults` (schema version 1, `crates/compare-core/src/results.rs`). It holds the
label, the pins, the protocol as run, the environment block, eligibility, each engine's knobs and correctness
pass, every repetition (warm-up included) with its machine checks, the discards, and the per-engine summary.
The run id is the start minute (UTC), the tier and the commit, `<YYYY-MM-DD>T<HHMM>-<tier>-<sha12>`, with `-2`,
`-3`... for a second and third run started the same minute at one commit. An id whose results file or raw
directory exists is never reused, and a results file is never overwritten: the results are the record of an
eligible run (ROADMAP 15.2.36). `results/raw/<run-id>/` keeps each adapter's config and report. Both directories
are git-ignored. Commit the SHA-256 list (`compare sha256 results/<run-id>.json results/raw/<run-id>/*`) beside any
report, so the report can be checked against the raw files.

## `adapter-<engine> profile`: warm passes a profiler can attach to (ROADMAP 15.2.9, 15.2.21)

`adapter-persia profile --dir <index of an earlier trial> --queries <tier>/queries-1.jsonl --kinds term,and
--passes 20 --warmup-passes 2 [--options '{"block_cache_bytes": 33554432, "projection": "all"}']` runs the rows
named warm on an index a `trial` with `correctness_only: true` left in place, and prints the rows' latencies with
the engine's counters (persia: its block cache's hits, misses, entries, bytes and capacity) read after the warm-up
passes and after the timed passes. Its numbers are context, never a measured row. The two `--options` knobs are
persia's sweep knobs (`OpenOptions::block_cache_bytes`; the projection of every request, `none` by default, `all`
to read the rows): `compare run` never sets them, so a run's rows and knob table keep the engine's defaults.
