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

## Phase 2 (§9 of the finding), after the 2026-12-06 power loss

- `phase2/machine-state.log`: the state read back before and after every phase-2 run (governor `schedutil`,
  `perf_event_paranoid` 4, `kptr_restrict` 1 throughout; measured as the user chose), from 15:04 on. Phase 1's reads
  are in `machine-state.log` (the session's log was in `/tmp`, which the power loss wiped; phase 2 started a new one).
- `phase2/build/`: `binaries-ab.sha256` (the driver at the base `9c0dfa1` and at the head, `scripts/build-ab.sh`),
  `impl.head` (the head commit built).
- `phase2/runs/t43d.jsonl` (`scripts/run-cold43.sh t43d 15 base-rw base-ro impl-rw impl-ro`, 16:24:45 to 16:24:57) and
  `t43d-table.json` (`scripts/table43.jq`).
- `phase2/compare/`: `compare43.out` (`scripts/compare43.sh f3b3e04`, builds and the four runs, 16:30:56 to 17:04:12),
  the binaries' SHA-256, the results files' SHA-256 (the files stay in the pinned worktree,
  `perf-batch1/benches/compare/results-15.2.43-*`), and each run's `compare report` (`report-*.md`).
- `phase2/bench/`: `before-after.txt` (`scripts/medians.sh` over run `after43`, `scripts/bench43.sh`: builds done by 17:06:58, after the compare runs; runs 17:06:59 to 17:13:37),
  criterion's estimates under `estimates/` (`before` = base, `after` = head), the logs trimmed to their result lines
  (`after43-*.log`), `binaries-after43.sha256`; the A/B run `ab1` (`scripts/ab43.sh`, `ab1-table.txt`, columns base 1,
  head 1, base 2, head 2) and the aligned rebuilds (`scripts/ab-align43.sh`, `align-table.txt`, columns base, head,
  head, base; `binaries-align.sha256`).
- `mut43/`: the mutation check (`scripts/mut43.sh`): `mutants.txt` (file, line, original, mutant, tests), one
  `<id>.result` each (`killed` with the failing tests, or why it did not run: m4a's original line holds a `|`, the
  script's separator, so it ran by hand), `reruns.txt` (m4a and m4b after their new tests).
- `phase2/fuzz/`: the four fuzz targets that touch the open, 180 s each, on the tree in `tree.txt`, libFuzzer's
  progress lines dropped.
