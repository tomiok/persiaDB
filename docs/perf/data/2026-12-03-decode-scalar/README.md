# Raw data of `docs/perf/2026-12-03-decode-scalar.md` (ROADMAP 15.2.35)

What backs the note's tables and `docs/benchmarks/compare-2026-12-03-200k-after-15.2.35.md`, taken from the session's
scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t35/`). Everything here is text; the note's §1 names the
command line of each kind of file, and `scripts/` holds the scripts that ran them. Nothing in this directory is a
product claim (BENCHMARKS.md §1, §12). Base = `105750a` (`origin/main`), head = `c7270de`.

| file | backs | content |
|---|---|---|
| `counters-base-r1.txt`, `-r2.txt`, `counters-c7270de-r1.txt`, `-r2.txt` | §1 | `tests/search_counters.rs::counters_on_the_200k_index` (release, `test-hooks`) twice at each head on `profile-persia-t33-after` (84 250 720 bytes): one line per `term` and `and` query, then the rows' sums; every count equal across the four (the µs column is context) |
| `cycles-per-query.csv`, `classified.csv` | §4.1 | per `perf` record: samples, event count, passes, mean ms, sampled and timed seconds, the sampled fraction, cycles per query, per scored document (5 364) and per cost category (`scripts/classify.awk`, 15.2.34's), the `decode` column per decoded block (42); `classified.csv` the category shares |
| `changed-functions.csv` | §4.2 | per record: the self shares of `read_postings_block`, `load_freqs`, `read_run_into`, `read_packed_block` and `extent`, and the changed functions' cycles per decoded block and per scored document (`scripts/symcost.sh`) |
| `self-time/` | §2, §4 | `perf report --no-children --sort sym -g none --percent-limit 0.25` of every record: `persia-base-term-00114-r1`, `-r2` and the head's `persia-c7270de-term-00114-r1`, `-r2` (15.2.34's method, 5 000 passes); context: `…-r1-p50000`, `-r2-p50000` (50 000 passes), the alternating `persia-base-ab1-…`, `persia-c7270de-ab1-…`, `-ab2-…`, and the head's `-prebench-r1`, `-r2` (taken right after its builds) |
| `profile-json/` | §4.1 | each record's `adapter-persia profile` JSON (the timed passes' latency, `mean_ms` the derivation uses) and its sampled window (`perf script -F time`, first and last sample) |
| `annotate/` | §2, §3 | the 40 hottest instructions of `read_postings_block` and `load_freqs` (`perf annotate`) in a base record (`base-r1-p50000-*`) and a head record (`c7270de-r1-*`) |
| `criterion/criterion-before.log`, `criterion-after.log` | §4.3 | the base binary with `--save-baseline t35-before` over `search_single_term_split`, `search_fixed_cost/term/current/execute`, `search_top10/` and `search_relaxed/`; the head binary over the same set with `--baseline t35-before`: criterion's console output |
| `ab/base-r1.log`, `c7270de-r1.log`, `base-r2.log`, `c7270de-r2.log` | §4.3 | the alternating A/B, base, head, base, head, on the flagged and named rows (`scripts/ab.sh`), each binary with its own `CRITERION_HOME` |
| `mutations/` | §5 | `summary.txt` (each mutant of `scripts/mutate.sh`, its exit and the tests that failed) and, per mutant, its failing tests and test results |
| `binaries-base.sha256`, `binaries-c7270de.sha256`, `binaries-compare.sha256`, `binaries-compare-base.sha256` | §1, the compare doc | SHA-256 of the bench, counters and `adapter-persia` binaries at each head, and of the four binaries each compare pair used (`persia`, `compare`, `adapter-persia`, `adapter-tantivy`) |
| `machine-state.log` | §1, the compare doc | every read of the profiling state with its time: governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures, and what the read preceded or followed (the first line is the session's first read by hand) |
| `compare-run-1.log`, `-2.log`, `compare-base-run-1.log`, `-2.log`, `compare-status.txt`, `compare-status-after.txt`, `sha256-<id>.txt` | the compare doc | the four compare runs' console output, the `git status --porcelain` before the head's builds and after its run 2, the hash lists of each results file and its raw files |
| `before.out`, `after.out`, `after2.out`, `ab.out`, `compare.out`, `compare-base.out` | §1, §5 | each chain's own log: builds, counters, criterion, records and runs with their times (`after.out` holds the failed binary copies, §5) |
| `scripts/` | §1 | `before.sh`, `after.sh`, `after2.sh`, `ab.sh`, `compare.sh`, `compare-base.sh`, `mutate.sh`, `perf-from.sh`, `derive.sh`, `symcost.sh`, `machine-state.sh`, `classify.awk` |

Left out: the test and build logs, the profile index (built by 15.2.33's trial config,
`docs/perf/data/2026-12-02-skip-pairs/trials/`), criterion's baseline directories (`CRITERION_HOME`), the `perf.data`
records, and the compare runs' own raw files, git-ignored under `benches/compare/results/` in the perf-batch1 checkout
and listed by the `sha256-*` files.
