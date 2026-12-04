# Raw data of `docs/perf/2026-12-03-sorted-facet-profile.md` (ROADMAP 15.2.14)

What backs the finding's tables, taken from the session's scratch directory on the 15.2.8 machine
(`/tmp/persia-wave8/t39/out/p14/`). Everything here is text; `scripts/` holds the scripts that ran them
(`scripts/collect.sh 14` copied this directory; `count.sh` and `perf-bench.sh` hold commands run inline in the
session). Measured at `a7ed4c2`. Nothing in this directory is a product claim (BENCHMARKS.md §1, §12).

| file | backs | content |
|---|---|---|
| `machine-state.log` | §1 | every read of the profiling state with its time and what it preceded or followed, the whole session (15.2.39's measurements first; 15.2.14's from `p14 start`, 22:24:24) |
| `prof/<row>-cold-r<run>.json`, `prof/<row>-warm-r<run>.json` | §2 | `adapter-persia profile` of `sorted` and `facet`: one cold pass from a fresh open (the counters after the open, then after the row) and 20 warm passes after one warm-up |
| `perf/<row>-self-r<run>.self.txt`, `.classified.txt` | §3.1 | `perf report --no-children --sort sym --percent-limit 0.2` of each plain-build record (100 passes), and its symbols grouped by `scripts/classify14.awk` |
| `perf/<row>-fp-r<run>.incl2.txt` | §3.2 | the frame-pointer records' period-weighted inclusive shares of groups of function names, each frame's own name taken alone (`scripts/incl14b.sh`, after the range review) |
| `perf/<row>-fp-r<run>.incl.txt`, `.self.txt` | §1 | the first fold (`scripts/incl14.sh`), which matched substrings of whole frames, generic parameters included, so some shares are wrong (kept for the record, not cited); and the frame-pointer records' self time |
| `perf/merge.txt` | §3.2, §4 | the per-view merge and the page: their inclusive share in the first frame-pointer record of each row, and their symbols' self shares in the four plain records (`scripts/merge14.sh`, after the range review) |
| `perf/<row>-fp-r1.unpack-stacks.txt` | §3.2 | three raw call chains through `decode_into` from each row's first frame-pointer record |
| `perf/*.json` | §3 | each record's profile JSON |
| `perf/bench-*-r<run>.*` | §5 | the records of the 13-segment `facets/fill` and of `segment_columns/keyword_ords_cursor`: the whole record (`.self.txt`, `.classified.txt`) and its last 7.5 s, the profiled iterations (`.window`, the times; `.window.self.txt`, `.window.classified.txt`) |
| `count/` | §3.3 | the counting build over 1 and 3 passes of each row, twice: `summary.txt`, each run's counter line (`.log`) and profile JSON |
| `bench/` | §5 | criterion's console output per bench binary and run (`segment`, `keyword_columns`, `search-std`: the committed `search` bench, `search-13seg`: the scratch build on 13 segments), and `bench-table.txt`, the means of `p14-r1` and `p14-r2` from each `CRITERION_HOME` (`scripts/ab-table.sh`) |
| `binaries.sha256` | §1 | the binaries that ran: the bench binaries, the counting adapter, the plain and frame-pointer adapters and the `search` bench of 15.2.39's after phase |
| `p14.out`, `build-14.out` | §1 | the chain's log and the builds' |
| `scripts/` | §1 | the scripts, `13seg.patch` (the scratch fixture) and `instr14.patch` (the counting hooks); neither patch is committed to the engine |

The bench logs were written under names counted by the load wait (`p14.sh`'s `quiet` reused `n`), so each was named by
how many 10 s waits preceded it; none was overwritten (eight distinct names), and each was renamed after its content and
the chain's order (the 13-segment logs hold only `search_relaxed/facets/*`; the committed `search` logs start with
`search_suite`). The numbers come from each bench's `CRITERION_HOME` baselines, which the names did not touch.

Left out: the `perf.data` records, the `perf script` dumps (6 GB), and criterion's baseline directories.
