# Raw data of `docs/perf/2026-12-02-block-path-cost.md` (ROADMAP 15.2.34)

What backs the fix's tables, taken from the session's scratch directory on the 15.2.8 machine
(`/tmp/persia-wave8/t34/out/`). Everything here is text; the document names the command line of each kind of file in
its §1, and `scripts/` holds the scripts that ran them. Nothing in this directory is a product claim (BENCHMARKS.md
§1, §12). Two runs of every profile (`-r1`, `-r2`); one criterion run per step.

| file | backs | content |
|---|---|---|
| `criterion/criterion-before.log` | §2, §4.2 | the bench binary built at `1a295c5` (`binaries.sha256`, first block) run with `--save-baseline before` over `search_single_term_split`, `search_fixed_cost/term/current/execute`, `search_top10/` and `search_relaxed/`: criterion's console output, one `time:` line per bench |
| `criterion/criterion-a.log`, `-b.log`, `-c.log`, `-d.log` | §2 | each step's `cargo bench -p persia-engine --bench search -- --baseline before search_single_term_split/w3/collect` (a rebuild at the step's working tree, then the one bench against the saved baseline) |
| `criterion/criterion-after.log` | §4.2 | the whole set again at `21b9522` (`binaries.sha256`, second block), `--baseline before`: criterion's mean and its change estimate per bench |
| `criterion/criterion-bitpack-before.log`, `-bitpack-d.log` | §4.3 | `cargo bench -p persia-format --bench bitpack -- --save-baseline before unpack` at `b122c43` (the format crate untouched until step d) and `--baseline before unpack` at step d |
| `profile-json/persia-<before\|after>-term-00114-r<n>.json` | §4.1 | the `adapter-persia profile` JSON of each process `perf record` ran (its latencies under the profiler, the block cache counters); `mean_ms` is the timed passes' mean the sampled fraction is read against |
| `profile-json/*.window` | §4.1 | first and last sample time of each record (`perf script -F time`) |
| `profile-json/perf-record-after-r1.err` | §1 | one record's stderr: perf's sample count and the `profile` subcommand's "not a measured run" notice |
| `self-time/persia-<before\|after>-term-00114-r<n>.txt` | §4.1, §6 | `perf report --no-children --sort sym -g none --percent-limit 0.25` of each record (the sample and event count in its header) |
| `threads/…` | §1 | the same records by thread name (`--sort comm`) |
| `classified.csv` | §4.1 | every record's self time summed by cost category with `scripts/classify.awk` (the finding's categories, the new symbols added to `score`): label, samples, events, the listed share, then score, heap, collect, decode, bound, dict, exec, page, alloc, other |
| `cycles-per-query.csv` | §4.1 | per record: the sampled window against the timed passes' time, the sampled fraction, the cycles per query (events over the sampled queries), `from`'s 39 734 documents scored and 312 blocks decoded (from the counters), the cycles per scored document in all and per category. Rows 3 and 4 (`persia-after-…` with 55.6 and 55.2 cycles) are the earlier after run at `fbfdf0c`, before the review's fix-up: their raw files were overwritten by the final run's, which wrote the same names; the lines stay as context |
| `counters-persia-after-r1.txt` | §1 | `tests/search_counters.rs::counters_on_the_200k_index` (release, `test-hooks`) at `21b9522` on the finding's profile index: one line per query of the `term` and `and` rows, then each row's sums; every count equals `docs/perf/data/2026-12-02-term-p99/counters-persia-r4.txt`'s; the µs column is context |
| `mutations/mutate.out`, `mutate2.out`, `mutate-d.out`, `mutate-fixup.out` | §5 | each mutant, the files it changed, the test command's exit and the tests that failed (`cargo test` stops at the first failing binary unless `--no-fail-fast`, so a list may be shorter than the tests that would fail); `mutate2.out` is the step-a mutant under `--features test-hooks`, the feature `tests/search_counters.rs` needs |
| `binaries.sha256` | §1 | SHA-256 of the bench binary, `adapter-persia` and the counters test binary at `1a295c5` (first block) and at `21b9522` (second) |
| `machine-state.log` | §1 | every read of the profiling state with its time: governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures, and what the read preceded or followed; the compare runs' reads are here too |
| `compare-run-1.log`, `compare-run-2.log`, `compare-status.txt`, `binaries-compare.sha256`, `sha256-run1.txt`, `sha256-run2.txt` | the compare doc | the two compare runs' console output (`docs/benchmarks/compare-2026-12-02-200k-after-15.2.34.md`), the `git status --porcelain` and commit read before the builds, the SHA-256 of the four binaries the runs used, and the hash lists of both runs' results and raw files (the same lists are in the compare doc) |
| `scripts/` | §1 | `before.sh` and `after.sh` (builds, the criterion runs, the profiles, the 200k counters), `step.sh` and `step-d.sh` (a step's tests and `w3/collect`), `perf-from.sh` and `derive.sh` (one record and its derived numbers), `machine-state.sh`, `classify.awk`, `mutate.sh`, `mutate2.sh`, `mutate-d.sh`, `fixup3.sh` (the fix-up's lint, tests and mutant), `compare.sh` and `final.sh` (the two compare runs) |

Left out: the `perf.data` files (their lists above are their `perf report`), the test and build logs, the profile
index (`docs/perf/data/2026-12-02-term-p99/README.md` says how it was built; the format is unchanged, so the after head
reads the same file), and the compare runs' own raw files, git-ignored under `benches/compare/results/` and listed by
SHA-256 in `docs/benchmarks/compare-2026-12-02-200k-after-15.2.34.md`.
