# Raw data of `docs/perf/2026-12-02-term-p99.md` (ROADMAP 15.2.30, the measurement half)

What backs the finding's tables, taken from the session's scratch directory on the 15.2.8 machine
(`/tmp/persia-wave8/t30/out/`). Everything here is text; the finding names the command line of each kind of file in
its §1, and `scripts/` holds the scripts that ran them. Nothing in this directory is a product claim (BENCHMARKS.md
§1, §12). Two runs of every measurement: `-r1` and `-r2` (`-r3` for the counters, the run with the tight-bound
column).

| file | backs | content |
|---|---|---|
| `counters-persia-r1.txt`, `counters-persia-r3.txt`, `counters-persia-r4.txt` | §2, §5 | the output of `tests/search_counters.rs::counters_on_the_200k_index` (release, `test-hooks`) on the persia profile index: one line per query of the `term` and `and` rows (id, words, analyzed terms, `df` per view, `df`, blocks, decoded, skipped actual, skipped ideal, docs scored, heap kept, threshold updates, bounds taken, norm misses, µs; r3 adds the last column, the blocks a tight bound would let the final threshold skip), then each row's sums. r1, r3 and r4 agree on every count (the µs column is context: calling thread, no governor control of its own); r4 is the run of the test as committed, after its last refactor (its binary's SHA-256 is the last line of `binaries.sha256`) |
| `counters-tantivy-r1.txt` | §2, §5 | `adapter-tantivy term-counters` on the Tantivy profile index: per `term` query, id, words, analyzed terms, `df` per segment, `df`, blocks, decoded, skipped actual, skipped ideal, docs scored, heap kept, threshold updates. A second run was byte-identical |
| `counters-joined-r1.csv` | §2 | the two above joined by query id (persia's columns, then Tantivy's), what the bucket table was summed from |
| `latency-<engine>-r<n>.csv` | §3 | one line per `term` query: id, word, samples, p50, p95, p99, p99.9, max, mean (ms), queries/s, from one `adapter-<engine> profile` process per query (200 timed passes after 5 of warm-up) |
| `latency-joined.csv` | §3 | the four latency files joined by id (persia r1, persia r2, Tantivy r1, Tantivy r2) |
| `p90-persia-r1.txt`, `above-p90-ids.txt` | §1, §3 | the row's p90 as read here (the 180th of the 200 sorted per-query p50s of persia run 1) and the 20 query ids above it, the ones profiled |
| `profile-json/row-<engine>-r<n>.json` | §3 | the whole `term` row in one `profile` process (200 queries × 20 passes): the subcommand's JSON, latencies and persia's block cache counters |
| `profile-json/perf-<engine>-<id>-r<n>.json`, `perf-<engine>-row-r<n>.json` | §4 | the `profile` JSON of each process `perf record` ran (its latencies under the profiler) |
| `profile-json/trial-<engine>-t30.json`, `trial-<engine>-t30.config.json` | §1 | the `trial --config` that built each profile index (`correctness_only: true`) and its report (correctness pass, segments, size) |
| `self-time/<engine>-<id or row>-r<n>.txt` | §4 | `perf report --no-children --sort sym -g none --percent-limit 0.25` of each record, header dropped (the sample and event count of each record: `samples.txt`) |
| `threads/…`, `dso/…` | §4 | the same records by thread name (`--sort comm`; persia's records and the Tantivy row records: Tantivy's per-query records are one thread, `adapter-tantivy` 100 %, and are not kept) and by shared object (`--sort dso`; kept for the row records and `from`, term-00114, the other records' splits are alike) |
| `samples.txt` | §4 | record name, samples, event count (cycles:u) of every record; the "cycles per query" of §4 is the event count over the record's timed queries (persia 5 000, Tantivy 100 000 per query; the row records 200 × 100 for persia and 200 × 500 for Tantivy) |
| `cycles-per-query.csv` | §4 | per record: the sampled window (first to last sample, `perf script -F time`) against the timed passes' time (queries × mean latency from the process's JSON), the sampled fraction, the cycles per query (events over the sampled queries), the query's documents scored and blocks decoded (from the counters; the row records' per-document columns are not meaningful and read 0) and the cycles per scored document in all and per category |
| `classified.csv` | §4 | every record's self time summed by cost category with `scripts/classify.awk` (the regexes are the categories' definition): label, samples, events, the listed share (symbols at or above 0.25 %), then score, heap, collect, decode, bound, dict, exec, page, alloc, other |
| `machine-state.log` | §1 | every read of the profiling state with its time: governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures, and what the read preceded or followed (the 15.2.32 compare run's reads are here too) |
| `binaries.sha256` | §1 | SHA-256 of the head's `adapter-persia`, `adapter-tantivy` and the counters test binary, and of the `560ff74` worktree's `persia`, `compare`, `adapter-persia`, `adapter-tantivy` (15.2.32) |
| `scripts/` | §1 | `latency.sh`, `perf.sh` (Tantivy's per-query passes and delay as finally run: 100 000 and `-D 200`), `classify.awk`, `machine-state.sh` |

Left out: the `perf.data` files (84, about 110 MB; the lists above are their `perf report`), the two profile indexes
(170 MB; they rebuild from the pinned corpus with the configs here), the per-query query files (`q/term-NNNNN.jsonl`,
each one line of the pinned `queries-1.jsonl`, SHA-256 `f2dea26d7accf3116fa13287d3f1d8025ce2bfd41c08bc2467ce21e20f86b2b4`),
the first Tantivy per-query records (10 000 passes, `-D 500`: 9–875 samples each, discarded), the build logs and the
binaries themselves. The 15.2.32 compare run's own raw files are git-ignored under `benches/compare/results/` and
listed by SHA-256 in `docs/benchmarks/compare-2026-12-02-200k-before-15.2.10.md`.
