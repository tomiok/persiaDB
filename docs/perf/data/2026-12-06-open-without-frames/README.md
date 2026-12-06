# Data: ROADMAP 15.2.43, phase 1 (2026-12-06)

Internal, single desktop (the 15.2.8 machine: AMD Ryzen 5 3600, Linux 7.0.0-31-generic), not publishable
(BENCHMARKS.md §1, §12). Scripts are committed as they ran (`.rs` ones as `.rs.txt`). The finding is
`docs/perf/2026-12-06-open-without-frames.md`.

- `machine-state.log`: governor, `perf_event_paranoid`, `kptr_restrict` and the 1-minute load, read back (never changed)
  before and after every run and record (`scripts/state.sh`).
- `build/`: `binaries.sha256` (the drivers, the prototypes, `pcache`); `head.head`, `instr.head` (both `9c0dfa1`).
- `scripts/`:
  - `cold_open43.rs.txt`: the driver (an untracked example of `persia`); `cold_open43-stats.rs.txt`: its variant that
    prints the block-cache counters after the first query.
  - `instr43.diff`: the instrumented worktree's diff against `9c0dfa1` (#165's `instr-after.diff`, its conflicts in
    `segment/read.rs` and `container.rs` resolved for 15.2.45; `persia-format/src/steptime.rs` is #165's
    `steptime.rs.txt`).
  - `lazy_open.rs.txt`: the prototype as run in `t43a` and `t43b` (`lazy-*` sides); `lazy_open2.rs.txt`: the same with
    `--willneed` (`lazy2-*` sides). Untracked examples of `persia-engine`.
  - `build-drivers.sh`: the driver, its instrumented copy and the frame-pointer build (the prototypes and the stats
    variant were built the same way in the head worktree's target directory, `cargo build --release -p persia-engine
    --example lazy_open` / `lazy_open2`, `-p persia --example cold_open_stats`).
  - `run-cold43.sh`: the timed runs (eviction verified by `mincore`, else it stops; index size and SHA-256 checked before
    and after). `table43.jq`: medians by side; `steps43.jq`: per-step medians of the instrumented side.
  - `rec43.sh`, `split43.awk`: the perf records and their split. `#165`'s `pcache` is
    `docs/perf/data/2026-12-05-cold-open/scripts/pcache.rs.txt`.
- `runs/`:
  - `t43a.jsonl` (02:20:22 to 02:20:53) and `t43a-table.json`; `steps-instr-{rw,ro}-{cold,warm}.tsv` (name, median ms,
    calls, opens that recorded it).
  - `t43b.jsonl` (02:23:17 to 02:23:35) and `t43b-table.json`.
  - `t43c-stats.jsonl` (02:23:54 to 02:23:56, context): the block-cache counters after the first query.
  - In every line, `open_disk` / `disk` is `[requests, merged, sectors, ms reading]` of `/sys/block/sda/sda2/stat`
    around the open (other processes' reads count too; none ran).
- `perf/`: `cold-{rw,ro}-r{1,2}`: `.split.txt` (the shares of §2), `.self.txt` (`perf report --no-children`),
  `.jsonl` (the driver's output for each recorded open), `.resident` (the `mincore` check before each), `.record.err`,
  `loop-*.sh`. The `.data` files and the folded stacks (3.4–4.0 MB each) are not committed.
- `audit/coverage-workflow.json`: the byte-coverage audit of §4 as the readers returned it: per region, its rows
  (bytes, checksum, check site, when, used by reads), its gaps and each independent check's verdict; then the
  completeness pass (`critic`).
