# Data: ROADMAP 15.2.46, 15.2.48, 15.2.44, 15.2.47, 15.2.45 (2026-12-05)

Internal, single desktop (the 15.2.8 machine: AMD Ryzen 5 3600, Linux 7.0.0-31-generic), not publishable
(BENCHMARKS.md §1, §12). Scripts are committed as they ran (`.rs` ones as `.rs.txt`).

## 15.2.46: the tight-bounds property (`pruning/`, `mut46/`)

- `pruning/scratch_sweep.rs.txt`: the scratch tests (appended to `crates/persia-engine/tests/pruning.rs` while they
  ran, then removed): `scratch_repro_15_2_46` reproduced the shrunk case (stretch 408, first style 1, largest body
  `df` 116, 0 tight of 0 blocks); `scratch_sweep_15_2_46` builds `COUNT` corpora with `n` in `LO..HI` from a fixed
  seed and counts those with no block and with no tight block.
- `pruning/sweep-400-1200.txt`, `sweep-600-700.txt`, `sweep-600-1200.txt`: its output (release build,
  `pruning/sweep-binary.sha256`). Every corpus with no tight block had `n` at most 482.
- `pruning/styles-bound.txt`: the fewest documents of styles 0 and 2 any corpus from 600 documents holds (151), by
  enumerating `n`, the stretch and the style offset (awk).
- `mut46/`: the mutation and determinism check (`scripts/mut46.sh`): `m1` a looser term block bound (both tests
  fail); `m2a`, `m2b` a guard no corpus meets, run twice (the same seed and minimal input).

## 15.2.48: keyless FST nodes (`keyless/`, `mut48/`)

- `keyless/stream-times.txt`: fst's stream over FSTs of one key and `2^depth` keyless paths, which the structure check
  passed before 15.2.48 (context: one run).
- `mut48/`: the mutation check (`scripts/mut48.sh`).

## 15.2.44: the first-use FST check (`perf/`, `proto/`, `fuzz/`, `mut44/`)

- `perf/<tag>.incl.txt`: inclusive and self shares by function of frame-pointer call-graph records of
  `segment_open/large_dict_first_use` (`scripts/rec44.sh`, criterion `--profile-time 15`, `perf record -F 4000
  --call-graph fp`; `scripts/incl.sh` folds `perf script`). Context, not timings. The `.data` files (15–17 MB each)
  are not committed.
  - `base-r1`: `origin/main` `8ae11ee` (the code before 15.2.44), 19:19.
  - `v1b-r1`: the first prototype, the `TermDict` values checked bottom-up in 40-byte records, 19:27.
  - `v2-r1`: 12-byte narrow records first, 19:53.
  - `v2d-r1`: the same with line tables (`CARGO_PROFILE_BENCH_DEBUG=line-tables-only`), so inlined frames show.
- `proto/*.txt`: short criterion runs of `large_dict_first_use` (warm-up 1 s, measurement 4 s), alternating the
  base binary and a prototype, each line criterion's `[low mid high]`. Context only: `v1` and `v1b` were built in the
  main checkout's target directory like the base, `v2` and `v2bm` in a scratch worktree's. `v1`: the run computed
  but the walk still on (its cost alone); `v1b`: the walk off; `v2`: narrow records; `v2bm`: `v2` against `v2` with a
  plain bitmap for the `IdMap`.
- `fuzz/`: `just fuzz segment 180` and `just fuzz database_open 180` on the 15.2.44 tree (`tree.txt`), libFuzzer's
  progress lines dropped.
- `mut44/`: the mutation check (`scripts/mut44.sh`).

## 15.2.47: a merge's output checked once (`mut47/`)

- `mut47/`: the mutation check (`scripts/mut47.sh`): `m1.pl` hands the commit a fresh, unchecked open of the merged
  bytes, as before 15.2.47; the merge step then counts 4 FST checks where the tests expect 2, and 5 tests fail.
  Skipping `check_now` or `check_entry` in `publish_verified` is an equivalent mutant: the worker's verify already ran
  both kinds of check on the same instance and bytes, so no test can tell (the test-writer's report says the same).

## 15.2.45: the frame buffer's zero-fill (`cold/`, `mut45/`)

- `scripts/cold_open45.rs.txt`: the driver, #165's `cold_open` plus the process's minor and major page faults
  (`/proc/self/stat`) around the open and the first query; built as an untracked example (`scripts/build45.sh`, in a
  worktree at `ec4cada5` plus the 15.2.47 change, one target directory for all three binaries, SHA-256 in
  `cold/binaries-t45.sha256`).
- `cold/t45.jsonl`: run `t45` (`scripts/run-cold45.sh t45 15 head calloc readbuf`, 20:49:22 to 20:50:00), 15
  iterations rotating three binaries, each a cold read-write and a cold read-only open after an eviction
  (`posix_fadvise` DONTNEED, no sudo, #165's `pcache`) that `mincore` verified (`resident_before` 0, else the script
  stops), then 5 warm opens each. `head` reads `read_at` as before; `calloc` takes its buffer from `vec![0; len]`
  (`scripts/edit-calloc.pl`); `readbuf` seeks and `read_to_end`s a `Take` (`scripts/edit-readbuf-*.pl`): the read
  path of `ef52e898` without its lock. The range review replaced that path by a `pread` into the spare capacity
  (`sys::pread_append`), measured in `cold/t45b.jsonl`. `cold/t45-table.txt`: medians by `scripts/table45.jq`.
- `mut45/`: the mutation check of `ef52e898`'s seek (`scripts/mut45.sh`); `mut45b/`: of the review fix-up's `pread`
  (`scripts/mut45b.sh`: no truncation on error, no end-of-file check (it loops until the 120 s timeout), end of file
  reported as `InvalidInput`; mutants that would make `set_len` cover unwritten bytes are undefined behaviour, not
  run).
- `cold/t45b.jsonl`: run `t45b` (`scripts/run-cold45.sh t45b 15 base head impl`, 21:46:34 to 21:47:01), the same
  protocol: `base` is `8ae11ee` (built in the base worktree's target directory), `head` the batch before 15.2.45
  (`43680ac0`'s code, `t45`'s `head`), `impl` the final `677ceed6` (`scripts/build45b.sh`; SHA-256 in
  `cold/binaries-t45b.sha256`). `cold/t45b-table.txt`: its medians.

## Engine benches (`bench/`, `perf/sorted-*`, `perf/reopen-*`)

- `bench/before-after.txt`: criterion medians (95 % CI) of run `after44` (`scripts/bench44.sh`, 21:47 to 21:53): the
  base binaries (`a8981e15`, `bench/binaries-base.sha256`) save `before`, the head's (`677ceed6`,
  `bench/binaries-head.sha256`), built in the same target directory, save `after`, base then head for each binary;
  `scripts/medians.sh` reads `bench/estimates/` (the `estimates.json` files). `bench/after44-*.log`: criterion's
  output, trimmed to its result lines.
- `bench/ab-open.txt`, `ab-reopen.txt`, `ab-search.txt`: alternating base, head, base, head on the same binaries
  (`search_suite` with warm-up 1 s, measurement 3 s), criterion medians.
- `bench/ab-align-table.txt`: `search_suite` and `open_13_segments` rebuilt with every function 64-byte aligned
  (`-C llvm-args=-align-all-functions=6`), base and head each in its own target directory
  (`bench/binaries-align.sha256`), run base, head, head, base (`scripts/ab-align.sh`, to 22:09); µs.
- `perf/sorted-{base,head}-align.self.txt`: self-time records (`perf record -g`, `--profile-time 10`) of
  `search_suite/sorted` on the two aligned binaries, top 16 symbols. `perf/reopen-{base,head}.self.txt`: of
  `read_only/reopen_13_segments` on the plain binaries (no call graphs, the fixture's build included).

## Compare harness (`compare/`)

- `scripts/compare44.sh` (derived from #165's `compare13.sh`), its output `compare/compare44.out`, the runs' driver
  logs `compare-*run-*.log`, run ids `compare-*run-*.id`, the builds' SHA-256 (`binaries-compare*.sha256`), `git
  status` before and after (`compare-status*.txt`), each run's `compare report` (`report-*.md`), the results files'
  SHA-256 (`results.sha256`; the files stay git-ignored under the pinned worktree), and each persia repetition's index
  shape, cold open and first query (`shapes.txt`, from the raw `rep*-try0-persia.json`; repetition 0 is the warm-up).
- `machine-state.log`: every read of the governor, `perf_event_paranoid` and `kptr_restrict` this session
  (`scripts/state.sh`), before and after each run.
