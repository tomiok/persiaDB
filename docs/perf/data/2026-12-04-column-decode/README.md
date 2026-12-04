# Raw data of `docs/perf/2026-12-04-column-decode.md` (ROADMAP 15.2.15)

Taken from the session's scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t40/out/`). Everything here is
text; `scripts/` holds the scripts that ran them and the scratch patches (none of them committed to the engine).
Nothing in this directory is a product claim (BENCHMARKS.md §1, §12).

| file | backs | content |
|---|---|---|
| `machine-state.log` | all | every read of the profiling state (governor, `perf_event_paranoid`, `kptr_restrict`, load, temperatures) with its time and what it preceded or followed |
| `binaries-*.sha256` | all | the binaries that ran: the base adapters (plain, frame-pointer), the counting adapter, the base bench binaries |
| `count/before-<row>-p<passes>-r<run>.log` | §1 | the counting adapter (`scripts/instr40.patch` over `9702683`) over 1 and 3 passes of each row from a cold open, r1 and r2: per call site, `with_block` calls, bounds, `ForBuf` and memo decodes, values read, cache lookups (all, inside `block_range`, items), and the values each decoded `ForBuf` block served (buckets 0, 1, 2–4, 5–16, 17–64, 65–256, 257–1 024, more) |
| `perf/before-<row>-self-r<run>.self.txt`, `.classified.txt` | §2 | `perf report --no-children --sort sym` of each plain record (100 passes) and its symbols grouped by `scripts/classify14.awk` |
| `perf/before-<row>-fp-r<run>.incl.txt` | §2 | the frame-pointer records folded by `scripts/incl40.sh` (inclusive shares of groups of function names) |
| `prof/before-<row>-warm-r<run>.json` | §4 | the base adapter's warm profile of each row (20 passes after 1 warm-up) |
| `bench/blocks-before.log` | §3 | `persia-format`'s `for_block` bench at `9702683`: `decode_into` against `get_random` per width |
| `sweep/` | §4 | the first sweep (`scripts/sweep.sh`, `sweep.patch`): a fixed count of single reads per block, 0 to 1 025; `sweep.out` (its `p50`/`p99` columns were printed with the key's digits in front: `500.217` is 0.217 ms, `990.894` 0.894 ms; the JSON files are right) |
| `sweep2/` | §4 | the second sweep (`scripts/sweep2.sh`, `sweep2.patch`): the density rule, sample / gap / cap; `sweep2.out` and each run's JSON |
| `sweep3/` | §4 | the third (`scripts/sweep3.sh`): gaps 8, 16, 32 against the control, with the five heaviest `facet` queries alone |
| `perq/` | §4 | each `facet` query alone, control against a gap of 4 (`perq.txt`: file, word, p50 control, p50 rule), and the heaviest against the base (`heavy-base.txt`) |
| `check15/` | §5 | the change as committed against the base, alternating, twice: the rows and the heaviest queries (`rows.txt`), the `segment_columns` benches (`bench.txt`: base r1, change r1, base r2, change r2, µs) |
| `scripts/` | all | `build-*.sh`, `m40.sh` (counts, profiles, records), `bench40.sh` (criterion), `before.sh`, the sweeps, `perq.sh`, `incl40.sh`, `classify14.awk`, `ab-table.sh`, `instr40.patch`, `sparse-bench.patch` (the new sparse bench applied to the base for its before baseline) |

Left out: the `perf.data` records and criterion's baseline directories.
