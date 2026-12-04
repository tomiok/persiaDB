# Raw data of `docs/perf/2026-12-04-column-lookups.md` (ROADMAP 15.2.40) and of the records and benches in `docs/benchmarks/compare-2026-12-04-200k-after-15.2.40.md`

Taken from the session's scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t40/out/`). Everything here is
text; `scripts/` holds the scripts that ran them and the scratch patches (none committed to the engine). Nothing here
is a product claim (BENCHMARKS.md §1, §12).

| file | backs | content |
|---|---|---|
| `machine-state.log` | all | every read of the profiling state with its time and what it preceded or followed, the whole session (11:36 to the end); the first records of the base (11:43–11:46) ran beside read-only agents, the first after-15.2.15 records and benches (13:08–13:29) beside cargo builds: both were taken again in the quiet session (13:36–14:07) and only those are cited |
| `binaries-*.sha256` | all | the bench binaries of the base (`bench-*-base`), 15.2.15 (`-h15`) and 15.2.40 (`-h40`), and the adapters of 15.2.40 (plain, frame-pointer, counting) |
| `count/after15-*.log` | lookups §1 | the counting adapter over `a0ae952` (`scripts/instr40-h15.patch`), 1 and 3 passes of each row, r1 and r2: per call site, FOR blocks fetched, bounds, decodes, values read, values read alone, cache lookups (all, inside `block_range`, items) |
| `count/after40-*.log` | lookups §3 | the same over `ea15c42` (`scripts/instr40-h40.patch`) |
| `perf/<phase>-<row>-<self\|fp>-r<run>.*` | report, last table | the quiet session's records (`before-q`: the base, `after15`, `after40`; 100 passes, `cycles:u`): self time (`.self.txt`, `.classified.txt` by `scripts/classify14.awk`) and the frame-pointer records folded by `scripts/incl40.sh` (`.incl.txt`) |
| `prof/<phase>-<row>-warm-r<run>.json` | report, last table | the warm profiles (20 passes after 1 warm-up) of the same session |
| `compare/` | report | `rows.txt` (`scripts/rows.sh` over the four results files), each run's verdict lines (`*.verdict.txt`), the chain's log (`compare.out`), the binaries' SHA-256, `git status` before and after |
| `bench/` | report, benches | criterion's console output per bench binary and baseline, and `bench-table.txt`: the means of `before`, `after15`, `after40` (µs, `scripts/ab-table.sh`) |
| `ab/` | report, benches | the A/B of the rows that read +3 % or more, base and head alternating, twice (`ab-table.txt`: base r1, head r1, base r2, head r2), and `nm-sizes.txt` (function sizes of both `keyword_columns` binaries) |
| `ab-align/` | report, benches | the same A/B with every function 64-byte aligned in both builds (`scripts/ab-align.sh`) |
| `abperf/` | report, benches | the last 7.5 s of `perf record` of `sort_sku_facet_sku` (plain builds) and `sort_sku` (aligned builds), base and head, twice |
| `knob40/` | report, benches | `sort_sku` and the two `sku` facet rows with the rule's sample from the environment (`scripts/sweep3-h40.patch`): the base, the committed rule, no sample, a sample of 4 |
| `scripts/` | all | `build-h.sh`, `build-bench.sh`, `m40.sh`, `bench40.sh`, `final.sh`, `compare40.sh`, `rows.sh`, `ab.sh`, `ab-align.sh`, `incl40.sh`, `classify14.awk`, `ab-table.sh`, the counting patches, `sweep3-h40.patch` |

Left out: the `perf.data` records, criterion's baseline directories, the results files (named with their SHA-256 in
the report, under the pinned harness's `results-15.2.40-*`).
