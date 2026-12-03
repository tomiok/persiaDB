# Raw data of `docs/perf/2026-12-03-skip-entries-cache.md` (ROADMAP 15.2.38)

What backs the note's tables and `docs/benchmarks/compare-2026-12-03-200k-after-15.2.38.md`, taken from the session's
scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t38/`). Everything here is text; the note's §1 names the
command line of each kind of file, and `scripts/` holds the scripts that ran them (`scripts/collect.sh` copied this
directory). Nothing in this directory is a product claim (BENCHMARKS.md §1, §12). Base = `17931c0` (`origin/main`),
head = `d96ded1`.

| file | backs | content |
|---|---|---|
| `counters-base-r1.txt`, `-r2.txt`, `counters-head-r1.txt`, `-r2.txt` | §1 | `tests/search_counters.rs::counters_on_the_200k_index` (release, `test-hooks`) twice at each head on `profile-persia-t33-after` (84 250 720 bytes); every count equal across the four and to 15.2.35's (the µs column masked) |
| `cycles-per-query.csv`, `classified.csv` | §4.1 | per `perf` record: samples, event count, passes, mean ms, sampled and timed seconds, the sampled fraction, cycles per query, per scored document (5 364) and per cost category (`scripts/classify.awk`, 15.2.34's), the `decode` column per decoded block (42) |
| `decode-whole.csv` | §4.1 | the `decode` column with the entry-path symbols `classify.awk` leaves in `other` added (`scripts/decode-whole.sh`) |
| `groups.csv` | §2, §4.2 | per record, the self shares of the skip-entry path and of the block cache, their cycles per query, and the cycles per cache lookup (`scripts/groups.sh`) |
| `lookups-transcribed.csv` | §2, §5 | the lookups per query of the base's two 5 000-pass records, whose JSON was overwritten (§5): read at 16:50 before it was |
| `self-time/` | §2, §4 | `perf report --no-children --sort sym -g none --percent-limit 0.25` of every record: `persia-base-term-00114-r1`, `-r2` (restored from `perf record`'s `.data.old`, §5), `persia-d96ded1-term-00114-r1`, `-r2`; context: `…-r1-p50000`, `-r2-p50000` at each head |
| `profile-json/` | §4.1 | each record's `adapter-persia profile` JSON (latency, the cache counters) and its sampled window; the base's two 5 000-pass records have their window only (§5) |
| `annotate/` | §2 | `load_entries` in the base's 50 000-pass record r1: its 40 hottest instructions, and its samples by source line |
| `callgraph/` | §1, §2 | the frame-pointer base adapter's two records folded (`persia-base-term-00114-fp-r1.fold.txt`, `-r2`: inclusive shares, and the frames that asked the cache; `scripts/fold.sh`) and their JSON; the head of the DWARF records' reports (`…-cg-r1.children.txt`, `-r2`), kept to show they did not unwind |
| `criterion/criterion-before.log`, `criterion-after.log` | §4.3 | the base binary with `--save-baseline t38-before`, the head binary with `--baseline t38-before`, over `search_single_term_split`, `search_fixed_cost/term/current/execute`, `search_top10/` and `search_relaxed/`: criterion's console output |
| `ab/`, `ab-align/` | §4.3 | the alternating A/B (base, head, base, head) on `search_top10/`, the `w3` walk and `search_fixed_cost/term/current/execute`; `ab-align/` the same with both binaries rebuilt with every function 64-byte aligned (context) |
| `or/base.self.txt`, `head.self.txt` | §4.3 | `perf record` of each bench binary on `search_top10/or$` with `--profile-time 8` |
| `termrow/` | §4.4, the compare doc | `adapter-persia profile` over the `term` row's 200 queries: 20 passes at each head alternating (`base-r1.json`, `head-r1.json`, `base-r2.json`, `head-r2.json`); a 100-pass record of each (`base.self.txt`, `head.self.txt`, with their JSON); the frame-pointer base adapter's 100-pass record folded (`base-fp.fold.txt`) |
| `mutations/` | §5 | `summary.txt` (each mutant of `scripts/mutate.sh`, its exit and the tests that failed) and per mutant its failing tests |
| `binaries-*.sha256` | §1, §4.3, the compare doc | SHA-256 of the bench, counters and `adapter-persia` binaries at each head (`base`, `head`), the aligned bench binaries (`align`), the frame-pointer adapter (`attribution`), and the four binaries each side's compare runs used (`compare`, `compare-base`) |
| `machine-state.log` | §1, the compare doc | every read of the profiling state with its time: governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures, and what the read preceded or followed (the first line is the session's first read by hand) |
| `compare-run-1.log`, `-2.log`, `compare-base-run-1.log`, `-2.log`, `compare-status.txt`, `compare-status-after.txt`, `sha256-<id>.txt` | the compare doc | the four compare runs' console output, the `git status --porcelain` before the builds and after the last run, the hash lists of each results file and its raw files |
| `before.out`, `after.out`, `attr.out`, `ab.out`, `ab-align.out`, `compare.out` | §1, §5 | each chain's own log: builds, counters, criterion, records and runs with their times (`after.out` shows the head's records run under the base's tag, §5) |
| `scripts/` | §1 | the scripts above |

Left out: the test and build logs, the profile index (built by 15.2.33's trial config,
`docs/perf/data/2026-12-02-skip-pairs/trials/`), criterion's baseline directories (`CRITERION_HOME`), the `perf.data`
records, and the compare runs' own raw files, git-ignored under `benches/compare/results/` in the perf-batch1 checkout
and listed by the `sha256-*` files.
