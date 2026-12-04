# Raw data of `docs/perf/2026-12-03-cache-order.md` (ROADMAP 15.2.39)

What backs the note's tables and `docs/benchmarks/compare-2026-12-03-200k-after-15.2.39.md`, taken from the session's
scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t39/`). Everything here is text; `scripts/` holds the
scripts that ran them (`scripts/collect.sh 39` copied this directory). Nothing in this directory is a product claim
(BENCHMARKS.md §1, §12). Base = `e18bd82` (`origin/main`), head = `a7ed4c2`.

| file | backs | content |
|---|---|---|
| `machine-state.log` | §1, the compare doc | every read of the profiling state with its time (governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures) and what it preceded or followed, from the session's first read; it runs on into 15.2.14's measurements, which came after |
| `prof/before-*.json`, `prof/after-*.json` | §2, §4.1, §4.2 | `adapter-persia profile` output of each row run (`<phase>-<row>-<capacity>-<binary>[-nocompact]-r<run>`): latency, the cache counters after the warm-up and after the timed passes |
| `prof/*-instr-*.passes` | §2 | the base instrumented build's passes: `pass,<lookup index>,<items before>,<after>,<ns>`, then `end,<lookups>,…` |
| `prof/*-instrhead-*.passes` | §4.1 | the head instrumented build's per-lookup summary: `lookups,<count>,<sum ns>,<max ns>,<max slots>,<≤100 ns>,<≤250>,<≤1000>,<≤10000>,<more>` |
| `passes-before.csv`, `passes-after.csv`, `lookups-after.csv` | §2, §4.1, §4.2 | the above summarized (`scripts/passes.sh`, `scripts/lookups.sh`): timed passes only, per run |
| `perf/*.summary`, `perf/*.fold`, `perf/*.json` | §2, §4.1 | per frame-pointer record: lookups, the row's cycles, `compact`, `touch`, `get_item` inclusive cycles and per lookup (`scripts/perf-rows.sh`, `scripts/fold39.sh`); each record's profile JSON |
| `criterion-before.log`, `criterion-after.log`, `criterion-compare.csv` | §4.3 | the base binary with `--save-baseline t39-before`, the head's with `--save-baseline t39-after`, their console output, and the means compared from the two baselines' estimates (µs, with their intervals) |
| `ab/`, `ab-align/` | §4.3 | the alternating A/B (base, head, base, head) of the rows that read slower: console logs and `table.csv` (means µs per run); `ab/nm-*.txt` the cache's and the rows' functions with their sizes in each bench binary; `ab-align/` the same A/B with every function 64-byte aligned in both binaries |
| `ab2/`, `ab2.out` | §4.3 | after the range review: the same alternating A/B of `search_relaxed/l3/two_letters` and `filters/last_resort`, which the first A/B left out |
| `regress/`, `regress.out` | §4.3 | after the range review: `perf record` of the base and head bench binaries on `search_relaxed/facets/fill` and `l1` (`scripts/regress.sh`; base, head, base, head), each record's self time over its last 7.5 s (`*.self.txt`, the window in `*.window`), the shares side by side (`*.diff.txt`, `scripts/regress-diff.sh`), and `nm-hot.txt`, the sizes and addresses of the hot functions and of the cache's in both binaries |
| `counters-*.txt` | §5 | `tests/search_counters.rs::counters_on_the_200k_index` twice at each head |
| `mutations/` | §5 | `summary.txt` (each mutant of `scripts/mutate.sh`, compiled or not, its test exit and the tests that failed), each mutant's diff and test log |
| `mutations2/` | §5 | after the range review, the two mutants of the strengthened tests (run inline with the same steps as `mutate.sh`): `summary.txt`, diffs and test logs |
| `binaries-*.sha256` | §1, the compare doc | SHA-256 of every binary that ran: the before-phase adapters (`before`), the after phase's bench, counters and adapters (`after`), the aligned bench binaries (`align`), and each side's compare binaries (`compare`, `compare-base`) |
| `compare-run-*.log`, `compare-base-run-*.log`, `compare-status*.txt`, `compare-rows.txt`, `sha256-<id>.txt` | the compare doc | the four compare runs' console output, `git status --porcelain` before the builds and after the last run, each run's row medians and ranges (from its results file), and the hash lists of each results file and its raw files |
| `build-*.out`, `before.out`, `after.out`, `ab.out`, `ab-align.out`, `compare.out` | §1 | each chain's own log: builds, runs and their exit statuses with times |
| `scripts/` | §1 | the scripts above, and `instr.patch` / `instr-head.patch`, the measurement hooks of the two instrumented builds (scratch worktrees, never committed) |

Left out: the `perf.data` records, criterion's baseline directories, the test and build logs, and the compare runs'
own files, git-ignored under `benches/compare/results-15.2.39-*` in the perf-batch1 checkout and listed by the
`sha256-*` files.
